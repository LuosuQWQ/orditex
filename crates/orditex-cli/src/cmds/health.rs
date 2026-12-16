//! F-28 表外 CLI 命令：工程体检 / 安全修复 / 备份 zip / 导入工程 zip。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`），与 `trash.*` / `stats.*` / `replace.*` / `mentions.*`
//! 一样由 `lib::run_inner` 直接路由。业务全部在 `orditex-store::{health, backup}`：
//! - `health.check`：只读体检；`--json` / `--strict`；有 error 级发现时退出码 1（否则 0）。
//! - `health.fix`：一键修复可证明安全的项；`--dry-run` 预演；有失败项时退出码 1。
//! - `backup.zip`：输出到工程目录之外，默认不覆盖既有备份（`--out` / `--include-orditex` / `--force`）。
//! - `project.import`：`<zip> --to <空目录或新目录>`；不覆盖既有数据，失败自动回滚。

use std::path::{Path, PathBuf};

use orditex_store::backup::{backup_zip, import_project, BackupOptions, ImportOptions};
use orditex_store::health::{check_project, fix_project_with, FixOptions};

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名）。
pub const EXTRA_COMMANDS: &[&str] = &["health.check", "health.fix", "backup.zip", "project.import"];

/// `<cmd>`（允许下划线写法；`proj.import` 是 `project.import` 的别名）→ 规范名。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    if let Some(c) = EXTRA_COMMANDS.iter().copied().find(|c| *c == dotted) {
        return Some(c);
    }
    match dotted.as_str() {
        "proj.import" => Some("project.import"),
        _ => None,
    }
}

pub fn help(cmd: &str) -> String {
    let body = match cmd {
        "health.check" => concat!(
            "health.check  工程体检（只读）/ Project health check\n",
            "用法：orditex-cli health.check [--dir <工程目录>] [--strict] [--json]\n",
            "说明：只读扫描，不改任何稿件。检查：\n",
            "      · manifest 指向但磁盘缺失的文档（doc.missing）、清单损坏/不安全路径、未登记文档；\n",
            "      · OneDrive 冲突副本（conflict.copy，只报告，不删）；\n",
            "      · 孤儿/待重放/空 WAL、没有 WAL 的水印（wal.*）；\n",
            "      · 失效锁（lock.stale，可安全清理）/ 仍由活进程持有的超时锁（lock.overdue，只报告）/ 过期接管令牌；\n",
            "      · 孤儿、损坏、缺正文、归属不符的快照（snapshot.*，只报告不删）；\n",
            "      · 原子写残留临时文件（.orditex 内且写入进程已退出 → 可安全清理；稿件旁的只报告）；\n",
            "      · stats/mentions/compile 等辅助 JSON 损坏（cache.corrupt）。\n",
            "     每项给出 severity（error/warning/info）、code、人话说明、相对路径、fixable、fix_action、advice。\n",
            "退出码：0 = 没有 error 级发现；1 = 有 error 级发现（或 --strict 下有任何 warning）；\n",
            "        2 = 工程目录不存在；--json 时仍输出 ok:true 信封，结果在 data 里。\n",
        ),
        "health.fix" => concat!(
            "health.fix  一键安全修复 / Safe auto-fix\n",
            "用法：orditex-cli health.fix [--dir <工程目录>] [--dry-run] [--json]\n",
            "说明：只修可证明安全的项：失效文件锁、过期接管令牌、空 WAL、无对应 WAL 的水印、\n",
            "      .orditex 里由已退出进程留下的原子写临时文件。缺失文档、冲突副本、有内容的孤儿 WAL、\n",
            "      活进程持有的锁、任何快照问题一律只报告，不自动处理。\n",
            "      每项动手前按当前磁盘状态重新判定（状态变了 → skipped，不删）；逐项回执（applied/\n",
            "      would_apply/skipped/failed + bytes_freed）；失败不静默，其余项继续；可重复执行（幂等）。\n",
            "      --dry-run 只预演，不删任何东西。退出码：0 = 无失败项；1 = 有失败项；2 = 工程目录不存在。\n",
        ),
        "backup.zip" => concat!(
            "backup.zip  备份工程为 zip / Back up project\n",
            "用法：orditex-cli backup.zip [<工程目录>] [--out <输出.zip>] [--include-orditex] [--force] [--json]\n",
            "说明：默认输出到工程目录旁的 <工程名>-backup-<UTC时间>.zip；--out 不得落在工程目录内部；\n",
            "      默认不覆盖既有备份（明确 --force 才覆盖）。先写 .part → 重新打开逐条解压校验 → 再改名到位，\n",
            "      失败不会留下半个 zip。\n",
            "      始终包含：.orditex/project.json + 工程内稿件/附件（md/txt/图片等）与 .gitignore。\n",
            "      --include-orditex：额外包含 .orditex 的 snapshots / archive / trash / chunks 与 stats.json、\n",
            "      mentions.json、compile.json、archive-origins.json。\n",
            "      始终排除：locks、wal、index（全文索引缓存）、audit、.git、node_modules、target、顶层 out、\n",
            "      compile.json 登记的产物目录、*.tmp/*.lock/~$*/.DS_Store/Thumbs.db、符号链接（不跟随）。\n",
        ),
        "project.import" => concat!(
            "project.import  导入工程 zip / Import project backup\n",
            "用法：orditex-cli project.import <备份.zip> --to <目标目录> [--json]\n",
            "说明：目标目录必须不存在或为空；不覆盖任何既有数据。先整包校验再解压：拒绝符号链接、加密条目、\n",
            "      绝对路径、..、盘符/冒号、反斜杠、Windows 保留名、重复/大小写冲突路径、文件目录冲突，\n",
            "      以及条目数/单条/总大小/压缩比超限的异常炸弹。\n",
            "      包内若混入易变条目（.orditex/locks|wal|index|audit、.git、node_modules、target、临时/锁文件）\n",
            "      会被忽略、不解压（列在 ignored_volatile）。解压后校验 .orditex/project.json 可解析、版本受支持、\n",
            "      节点路径安全，并用工程层实际打开一次；任何失败都回滚清理本次解出的全部内容。\n",
            "退出码：0 成功；6 不是有效/受支持的工程 zip 或被判为异常炸弹；7 目标非空/包内路径冲突/路径穿越；\n",
            "        2 zip 不存在；1 参数或其它错误。\n",
        ),
        _ => "",
    };
    format!("{body}通用旗标：--json 机器可读 / --dir <工程目录> 指定工程（缺省从当前目录往上找）\n")
}

pub fn dispatch(cmd: &str, args: &Args) -> Res<(Outcome, i32)> {
    match cmd {
        "health.check" => health_check(args),
        "health.fix" => health_fix(args),
        "backup.zip" => backup_cmd(args),
        "project.import" => import_cmd(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

/// 体检的工程目录：`--dir` 显式指定（若它没清单会尝试往上找工程根）；缺省从当前目录往上找。
fn health_root(args: &Args) -> PathBuf {
    match args.get("dir") {
        Some(raw) => {
            let d = ctx::absolute(Path::new(raw));
            if d.is_dir() && !d.join(".orditex").join("project.json").is_file() {
                let up = ctx::find_root(&d);
                if up.join(".orditex").join("project.json").is_file() {
                    return up;
                }
            }
            d
        }
        None => ctx::find_root(&ctx::cwd()),
    }
}

/// backup / 其它需要真工程的命令：定位并确认 `.orditex/project.json` 存在。
fn project_root(args: &Args) -> Res<PathBuf> {
    let root = match args.positional(0).or_else(|| args.get("dir")) {
        Some(raw) => ctx::find_root(&ctx::absolute(Path::new(raw))),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json）；用 --dir <工程目录> 或把工程目录作为第一个参数",
            root.display()
        )));
    }
    Ok(root)
}

// ---------------------------------------------------------------- health.check

fn health_check(args: &Args) -> Res<(Outcome, i32)> {
    let root = health_root(args);
    let report = check_project(&root).map_err(Fail::from)?;
    let strict = args.bool_of("strict").unwrap_or(false);
    let exit = if report.error_count > 0 || (strict && report.warning_count > 0) { 1 } else { 0 };
    let mut human = String::new();
    human.push_str(&format!("工程体检：{}\n", report.root));
    human.push_str(&format!("  {}\n", report.summary));
    for it in &report.items {
        human.push_str(&format!("[{}] {}  {}\n", it.severity.label_cn(), it.code, if it.path.is_empty() { "-" } else { &it.path }));
        human.push_str(&format!("    说明：{}\n", it.message));
        if it.fixable {
            human.push_str(&format!("    可安全修复：是（{}）\n", it.fix_action.unwrap_or("")));
        }
        if !it.advice.is_empty() {
            human.push_str(&format!("    建议：{}\n", it.advice));
        }
    }
    if report.clean {
        human.push_str("结论：一切正常，无需处理\n");
    } else {
        if report.fixable_count > 0 {
            human.push_str(&format!(
                "结论：{} 项可一键安全修复 → orditex-cli health.fix --dir \"<工程目录>\"（先 --dry-run 可预演）\n",
                report.fixable_count
            ));
        } else {
            human.push_str("结论：发现的问题都需要人工确认，体检不会自动处理\n");
        }
    }
    let data = to_value(&report);
    Ok((Outcome::new(data).human(human), exit))
}

// ---------------------------------------------------------------- health.fix

fn health_fix(args: &Args) -> Res<(Outcome, i32)> {
    let root = health_root(args);
    let dry_run = args.bool_of("dry-run").unwrap_or(false);
    let report = fix_project_with(&root, &FixOptions { dry_run }).map_err(Fail::from)?;
    let exit = if report.failed > 0 { 1 } else { 0 };
    let mut human = String::new();
    human.push_str(&format!("工程体检修复：{}\n", report.root));
    if report.receipts.is_empty() {
        human.push_str("  没有可安全修复的项（其余问题只报告，不自动处理）\n");
    } else {
        for r in &report.receipts {
            human.push_str(&format!(
                "  [{}] {}  {}  （{} 字节）\n",
                r.status.label_cn(),
                r.action,
                r.path,
                r.bytes_freed
            ));
            human.push_str(&format!("      {}\n", r.message));
        }
    }
    human.push_str(&format!("  {}\n", report.summary));
    if report.failed > 0 {
        human.push_str("  注意：有修复项失败，文件仍在原处；修复后体检里仍会列出它们。\n");
    }
    let data = to_value(&report);
    Ok((Outcome::new(data).human(human), exit))
}

// ---------------------------------------------------------------- backup.zip

fn backup_cmd(args: &Args) -> Res<(Outcome, i32)> {
    let root = project_root(args)?;
    let opts = BackupOptions {
        out: args.get("out").filter(|s| !s.trim().is_empty()).map(PathBuf::from),
        include_orditex: args.bool_of("include-orditex").unwrap_or(false),
        force: args.bool_of("force").unwrap_or(false),
    };
    let report = backup_zip(&root, &opts).map_err(Fail::from)?;
    let mut human = String::new();
    human.push_str(&format!("已备份工程「{}」\n", report.title));
    human.push_str(&format!("  归档：{}\n", report.zip_path.display()));
    human.push_str(&format!(
        "  内容：{} 个文件，原始 {} 字节 → zip {} 字节\n",
        report.files, report.bytes_uncompressed, report.bytes_zip
    ));
    human.push_str(&format!("  校验：通过（{} 个条目逐条解压校验）\n", report.entries.len()));
    human.push_str(&format!(
        "  含 .orditex：{}\n",
        if report.includes_orditex { "是（快照/归档/回收站/分片/元数据）" } else { "否（仅 project.json；归档/回收站/快照不在包内，如需完整备份加 --include-orditex）" }
    ));
    for w in &report.warnings {
        human.push_str(&format!("  注意：{w}\n"));
    }
    if !report.skipped.is_empty() {
        human.push_str(&format!("  已跳过 {} 项易变/临时文件或符号链接：\n", report.skipped.len()));
        for s in report.skipped.iter().take(10) {
            human.push_str(&format!("    · {s}\n"));
        }
        if report.skipped.len() > 10 {
            human.push_str(&format!("    · …另有 {} 项（看 --json）\n", report.skipped.len() - 10));
        }
    }
    let data = to_value(&report);
    Ok((Outcome::new(data).human(human), 0))
}

// ---------------------------------------------------------------- project.import

fn import_cmd(args: &Args) -> Res<(Outcome, i32)> {
    let zip_raw = args
        .positional(0)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Fail::general(format!("缺少 <备份.zip> 参数（{} --help 看用法）", args.cmd)))?;
    let to_raw = args
        .get("to")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Fail::general("缺少 --to <目标目录>：导入只写到不存在或为空的目录，不覆盖既有数据".to_string()))?;
    let zip_path = ctx::absolute(Path::new(&zip_raw));
    let dest = ctx::absolute(Path::new(&to_raw));
    let report = import_project(&zip_path, &dest, &ImportOptions::default()).map_err(Fail::from)?;
    let mut human = String::new();
    human.push_str(&format!("已导入工程「{}」\n", report.title));
    human.push_str(&format!("  来源：{}\n", report.zip_path.display()));
    human.push_str(&format!("  目标：{}\n", report.dest.display()));
    human.push_str(&format!(
        "  内容：{} 个文件，{} 字节，{} 篇文档（清单版本 {}）\n",
        report.files, report.bytes, report.docs, report.manifest_version
    ));
    human.push_str(&format!(
        "  含 .orditex 历史/元数据：{}\n",
        if report.included_orditex { "是" } else { "否（仅清单）" }
    ));
    if !report.ignored_volatile.is_empty() {
        human.push_str(&format!("  已忽略 {} 个易变条目（锁/WAL/索引/临时文件，未解压）：\n", report.ignored_volatile.len()));
        for s in report.ignored_volatile.iter().take(10) {
            human.push_str(&format!("    · {s}\n"));
        }
        if report.ignored_volatile.len() > 10 {
            human.push_str(&format!("    · …另有 {} 项（看 --json）\n", report.ignored_volatile.len() - 10));
        }
    }
    for w in &report.warnings {
        human.push_str(&format!("  注意：{w}\n"));
    }
    let data = to_value(&report);
    Ok((Outcome::new(data).human(human), 0))
}
