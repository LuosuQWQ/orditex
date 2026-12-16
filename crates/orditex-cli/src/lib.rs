//! # orditex-cli — 命令表 → 命令行（P6）
//!
//! 设计要点（docs/10-CLI设计.md、agents/P6-CLI.md）：
//! - **一张命令表**：`orditex-cli commands` / `--help` 全部由 `CommandId::ALL` 生成，不手写维护；
//! - **错误码 = 退出码**（契约 04）：`out::Fail` 一路带到 `std::process::exit`；
//! - **危险分级**：L2 必须 `--expect-hash` + `--yes`，缺 hash 直接退出码 3；
//! - **stdout 只放结果**，诊断走 stderr；`--json` 给程序看，默认给人看；
//! - 文本读写全部走 `orditex-store`，位置解析全部走 `orditex-core::Anchor`。
//!
//! 表外的 CLI 专用命令（不属于 42 条，不改契约）：`commands` / `audit` / `version` / `help`。

pub mod args;
pub mod audit;
pub mod cmds;
pub mod ctx;
pub mod out;
pub mod regex_lite;
pub mod spec;

use serde_json::json;

use args::Args;
use orditex_core::{CommandId, Danger, ErrCode};
use out::{Fail, Outcome, Res};

pub const BIN: &str = "orditex-cli";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 进程入口：返回退出码（= 错误码）。
pub fn run(argv: Vec<String>) -> i32 {
    let want_json = argv
        .iter()
        .any(|a| a == "--json" || a == "--json=true" || a == "--json=1");
    match run_inner(argv) {
        Ok(code) => code,
        Err(f) => {
            if want_json {
                match serde_json::to_string(&out::err_envelope(&f)) {
                    Ok(s) => out::out(&format!("{s}\n")),
                    Err(_) => out::diag(&out::human_error(&f)),
                }
            } else {
                out::diag(&out::human_error(&f));
            }
            f.exit_code()
        }
    }
}

fn run_inner(argv: Vec<String>) -> Res<i32> {
    let args = Args::parse(&argv)?;

    if args.version || args.cmd == "version" {
        out::out(&format!("{BIN} {VERSION}\n"));
        return Ok(0);
    }
    if args.cmd.is_empty() || args.cmd == "help" {
        if let Some(extra) = args.positional(0).and_then(cmds::trash::canonical) {
            out::out(&cmds::trash::help(extra));
            return Ok(0);
        }
        // F-25：`help stats.show` / `help stats_goal` 也认
        if let Some(extra) = args.positional(0).and_then(cmds::stats::canonical) {
            out::out(&cmds::stats::help(extra));
            return Ok(0);
        }
        // F-21：`help compile` / `help book.compile` 也认
        if args.positional(0).and_then(cmds::compile::canonical).is_some() {
            out::out(&cmds::compile::help());
            return Ok(0);
        }
        // F-26：`help replace.preview` / `help replace.apply` / `help replace.rollback` 也认
        if let Some(extra) = args.positional(0).and_then(cmds::replace::canonical) {
            out::out(&cmds::replace::help(extra));
            return Ok(0);
        }
        // F-27：`help mentions.find` / `help mentions.terms` 也认
        if let Some(extra) = args.positional(0).and_then(cmds::mentions::canonical) {
            out::out(&cmds::mentions::help(extra));
            return Ok(0);
        }        // F-28：`help health.check` / `health.fix` / `backup.zip` / `project.import` 也认
        if let Some(extra) = args.positional(0).and_then(cmds::health::canonical) {
            out::out(&cmds::health::help(extra));
            return Ok(0);
        }
        // F-30：`help saved` / `help saved.add` / `help saved.favorite.toggle` 也认
        if let Some(extra) = args.positional(0).and_then(cmds::saved::canonical) {
            out::out(&cmds::saved::help(extra));
            return Ok(0);
        }
        out::out(&spec::global_help());
        return Ok(0);
    }
    match args.cmd.as_str() {
        "commands" => return cmds::meta::run_commands(&args),
        "audit" => return cmds::meta::run_audit(&args),
        _ => {}
    }
    // F-24：表外命令（回收站 / 归档还原），不属于 42 条动作，不进 CommandId 表
    if let Some(extra) = cmds::trash::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::trash::help(extra));
            return Ok(0);
        }
        let outcome = cmds::trash::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }
    // F-25：表外命令 `stats.*`（写作目标与统计），不属于 42 条动作，不进 CommandId 表
    if let Some(extra) = cmds::stats::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::stats::help(extra));
            return Ok(0);
        }
        let outcome = cmds::stats::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }
    // F-21：表外命令 `compile`（成稿 Compile），不属于 42 条动作，不进 CommandId 表
    if cmds::compile::canonical(&args.cmd).is_some() {
        if args.help {
            out::out(&cmds::compile::help());
            return Ok(0);
        }
        let outcome = cmds::compile::run(&args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }

    // F-26：表外命令 replace.*（全库替换：预览 / 应用 / 回滚），不属于 42 条动作，不进 CommandId 表
    if let Some(extra) = cmds::replace::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::replace::help(extra));
            return Ok(0);
        }
        let outcome = cmds::replace::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }

    // F-27：表外命令 mentions.*（人物与设定提及表），不属于 42 条动作，不进 CommandId 表
    if let Some(extra) = cmds::mentions::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::mentions::help(extra));
            return Ok(0);
        }
        let outcome = cmds::mentions::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }
    // F-28：表外命令 health.* / backup.zip / project.import（工程体检/修复、备份、导入），
    // 不属于 42 条动作，不进 CommandId 表；退出码由 handler 给出（见 cmds::health::dispatch）
    if let Some(extra) = cmds::health::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::health::help(extra));
            return Ok(0);
        }
        let (outcome, code) = cmds::health::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(code);
    }
    // F-30：表外命令 saved.* / saved.favorite.*（保存的搜索与收藏文档），不属于 42 条动作，不进 CommandId 表
    if let Some(extra) = cmds::saved::canonical(&args.cmd) {
        if args.help {
            out::out(&cmds::saved::help(extra));
            return Ok(0);
        }
        let outcome = cmds::saved::dispatch(extra, &args)?;
        emit(&outcome, args.json);
        return Ok(0);
    }

    let Some(id) = find_command(&args.cmd) else {
        return Err(Fail::not_found(format!(
            "命令不存在: {}（用 `{BIN} commands` 看全部 {} 条）",
            args.cmd,
            CommandId::ALL.len()
        )));
    };
    if args.help {
        out::out(&spec::command_help(id));
        return Ok(0);
    }
    guard(id, &args)?;
    let outcome = cmds::dispatch(id, &args)?;
    emit(&outcome, args.json);
    Ok(0)
}

/// 命令 id（`doc.patch`）→ `CommandId`；同时接受 `doc_patch` 写法。
pub fn find_command(raw: &str) -> Option<CommandId> {
    let want = raw.trim();
    let want_dotted = want.replace('_', ".");
    let want_flat = want.replace('.', "_");
    CommandId::ALL.iter().copied().find(|id| {
        let s = id.spec().id;
        s == want || s == want_dotted || s.replace('.', "_") == want_flat
    })
}

/// 危险级守卫：L2 缺 `--expect-hash` → 退出码 3（不是 1）；缺 `--yes` → 拒绝。
fn guard(id: CommandId, args: &Args) -> Res<()> {
    if id.danger() != Danger::Irreversible {
        return Ok(());
    }
    let dry_run = args.bool_of("dry-run").unwrap_or(false);
    if spec::requires_hash(id) && !args.has("expect-hash") {
        return Err(Fail::with_data(
            ErrCode::HashMismatch,
            format!(
                "{} 是不可逆命令（L2），必须用 --expect-hash <hash> 声明当前内容；拒绝执行（未写盘）",
                id.spec().id
            ),
            json!({ "command": id.spec().id, "missing": ["expect-hash"] }),
        ));
    }
    if !dry_run && !args.bool_of("yes").unwrap_or(false) {
        return Err(Fail::with_data(
            ErrCode::General,
            format!("{} 是不可逆命令（L2），必须加 --yes 确认；拒绝执行（未写盘）", id.spec().id),
            json!({ "command": id.spec().id, "missing": ["yes"] }),
        ));
    }
    Ok(())
}

/// 输出：`--json` 给信封，否则给人读一行 / 原文。
fn emit(outcome: &Outcome, json_mode: bool) {
    if json_mode {
        let env = out::ok_envelope(outcome.data.clone(), outcome.audit.clone());
        match serde_json::to_string(&env) {
            Ok(s) => out::out(&format!("{s}\n")),
            Err(e) => out::diag(&format!("信封序列化失败: {e}\n")),
        }
        return;
    }
    if let Some(raw) = &outcome.raw {
        out::out(raw);
        return;
    }
    let mut s = outcome.human.clone();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    out::out(&s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_resolves_by_id() {
        for id in CommandId::ALL {
            assert_eq!(find_command(id.spec().id), Some(*id), "{} 找不到", id.spec().id);
        }
    }

    #[test]
    fn underscore_alias_works() {
        assert_eq!(find_command("doc_patch"), Some(CommandId::DocPatch));
        assert_eq!(find_command("doc.save_as"), Some(CommandId::DocSaveAs));
        assert_eq!(find_command("fmt.inline_code"), Some(CommandId::FmtInlineCode));
    }

    #[test]
    fn unknown_command_is_not_found() {
        assert!(find_command("doc.nope").is_none());
        let code = run(vec!["doc.nope".to_string()]);
        assert_eq!(code, 2);
    }

    #[test]
    fn l2_without_hash_exits_3() {
        let code = run(vec![
            "doc.write".to_string(),
            "no-such-file.md".to_string(),
            "--from".to_string(),
            "-".to_string(),
            "--yes".to_string(),
        ]);
        assert_eq!(code, 3, "L2 缺 --expect-hash 必须退出码 3");
    }

    #[test]
    fn l2_with_hash_without_yes_is_refused() {
        let code = run(vec![
            "doc.write".to_string(),
            "no-such-file.md".to_string(),
            "--from".to_string(),
            "-".to_string(),
            "--expect-hash".to_string(),
            "0000000000000000".to_string(),
        ]);
        assert_eq!(code, 1, "匹配 hash 但缺 --yes 应拒绝（退出码 1）");
    }

    #[test]
    fn help_is_zero() {
        assert_eq!(run(vec!["--help".to_string()]), 0);
        assert_eq!(run(vec!["doc.patch".to_string(), "--help".to_string()]), 0);
        assert_eq!(run(vec!["commands".to_string()]), 0);
    }
}