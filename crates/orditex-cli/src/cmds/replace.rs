//! 表外 CLI 命令：全库替换（replace.*）—— F-26。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`）；和 `trash.*` / `compile` 一样由
//! `lib::run_inner` 直接路由。业务全部在 `orditex_store::replace`：
//! - `replace.preview`：只读预览（不写盘、不拍快照），按文件分组列出命中与上下文；
//! - `replace.apply`：按 `--all` 或 `--files` 选择命中；写前先给每个将改文件拍「替换前自动」快照，
//!   再一次事务落盘（任何写失败回滚已写文件为原始字节）；必须 `--yes`（或先 `--dry-run`）；
//! - `replace.rollback`：读 `replace.apply --json` / `--report-out` 的报告，按替换前快照恢复原始字节。
//!
//! 退出码：0 成功 / 无命中；1 参数错（含正则语法错、缺 --yes）；2 非工程；7 冲突 / 写失败回滚 / 锁定。

use std::path::{Path, PathBuf};

use orditex_core::{ErrCode, OrditexError};
use orditex_store::replace::{
    apply_replace, preview_replace, rollback_replace, FileSelection, ReplacePreview, ReplaceQuery,
    ReplaceReport,
};
use orditex_store::Project;
use serde_json::{json, Value};

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名）。
pub const EXTRA_COMMANDS: &[&str] = &["replace.preview", "replace.apply", "replace.rollback"];

/// 把 `<cmd>`（允许 `replace_preview` 写法）映射到规范名；不是表外命令返回 None。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    EXTRA_COMMANDS.iter().copied().find(|c| *c == dotted)
}

/// 定位工程根：`--dir` 或当前目录往上找 `.orditex/project.json`；必须真有工程（非工程退出码 2）。
fn project_root(args: &Args) -> Res<PathBuf> {
    let root = match args.get("dir") {
        Some(d) => ctx::find_root(&ctx::absolute(Path::new(d))),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json）；先用 `orditex-cli proj.new --dir <目录>` 建工程，或用 --dir 指定",
            root.display()
        )));
    }
    Ok(root)
}

fn query_of(args: &Args) -> Res<ReplaceQuery> {
    let pattern = args
        .get("pattern")
        .ok_or_else(|| Fail::general("缺少 --pattern <查找内容>（replace.preview --help 看用法）"))?;
    if pattern.is_empty() {
        return Err(Fail::general("--pattern 不能为空"));
    }
    let replacement = args
        .get("replace")
        .ok_or_else(|| Fail::general("缺少 --replace <替换为>（要删掉命中就写 --replace \"\"）"))?;
    Ok(ReplaceQuery {
        pattern: pattern.to_string(),
        replacement: replacement.to_string(),
        regex: args.bool_of("regex").unwrap_or(false),
        case_sensitive: !args.bool_of("ignore-case").unwrap_or(false),
    })
}

/// 预览阶段的错误：非工程 2、参数 / 正则为 1、其它原样。
fn map_err(e: OrditexError) -> Fail {
    if e.code == ErrCode::OutOfRange {
        Fail::general(e.message)
    } else {
        Fail::from(e)
    }
}

/// 应用 / 回滚阶段的错误：写失败（只读 / 占用 / 权限）统一折成 7「冲突 / 写失败已回滚」。
fn map_apply_err(e: OrditexError) -> Fail {
    match e.code {
        ErrCode::General | ErrCode::Conflict | ErrCode::NotFound | ErrCode::OutOfRange | ErrCode::HashMismatch => map_err(e),
        _ => Fail::conflict(e.message),
    }
}

fn flags_label(q: &ReplaceQuery) -> &'static str {
    match (q.regex, q.case_sensitive) {
        (true, true) => "正则 · 区分大小写",
        (true, false) => "正则 · 忽略大小写",
        (false, true) => "字面量 · 区分大小写",
        (false, false) => "字面量 · 忽略大小写",
    }
}

fn signed(n: i64) -> String {
    format!("{n:+}")
}

fn preview_json(p: &ReplacePreview, root: &Path) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
    if let Value::Object(m) = &mut v {
        m.insert("root".into(), json!(root.display().to_string()));
        m.insert("dry_run".into(), json!(true));
        m.insert("applied".into(), json!(false));
    }
    v
}

fn format_preview_human(p: &ReplacePreview) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "replace.preview  「{}」 → 「{}」  [{}]\n",
        p.query.pattern,
        p.query.replacement,
        flags_label(&p.query)
    ));
    if p.total_hits == 0 {
        s.push_str(&format!(
            "  没有找到匹配（扫描 {} 篇文稿）。未改动任何东西；换个关键词，或检查正则 / 区分大小写开关。\n",
            p.scanned_files
        ));
    } else {
        s.push_str(&format!(
            "  命中 {} 处 · {} 个文件（扫描 {} 篇）\n",
            p.total_hits, p.file_count, p.scanned_files
        ));
        for f in &p.files {
            let title = if f.title.trim().is_empty() || f.title == f.rel {
                String::new()
            } else {
                format!("（{}）", f.title)
            };
            s.push_str(&format!(
                "  {}{}  {} 处 · {} · {}\n",
                f.rel,
                title,
                f.hits.len(),
                f.encoding,
                f.newline
            ));
            for h in &f.hits {
                s.push_str(&format!(
                    "    #{}  第 {} 行第 {} 列  {}【{}】{}  [Δ {} 字节]\n",
                    h.index + 1,
                    h.line,
                    h.col,
                    h.before,
                    h.matched,
                    h.after,
                    signed(h.delta_bytes)
                ));
            }
        }
        s.push_str("  只读预览：未写盘、未拍快照。确认后运行 replace.apply --all --yes 或 replace.apply --files <列表> --yes 执行。\n");
    }
    for w in &p.warnings {
        s.push_str(&format!("  跳过 {}：{}\n", w.rel, w.message));
    }
    s
}

fn format_report_human(r: &ReplaceReport) -> String {
    if r.total_replaced == 0 {
        return format!(
            "replace.apply  「{}」没有命中：未改动任何文件，也未拍快照。\n",
            r.query.pattern
        );
    }
    let mut s = format!(
        "replace.apply  已替换 {} 处，涉及 {} 个文件，已创建 {} 份安全快照（标签「{}」）。\n",
        r.total_replaced, r.file_count, r.snapshot_count, orditex_store::REPLACE_LABEL
    );
    for f in &r.files {
        s.push_str(&format!(
            "  {}  {} 处 · {} → {} 字节（Δ {}）· 快照 {}\n",
            f.rel,
            f.replaced,
            f.old_bytes,
            f.new_bytes,
            signed(f.delta_bytes),
            f.snapshot_id
        ));
    }
    s.push_str("  回滚：把 --json 输出的报告存成文件后运行 replace.rollback <report.json>；或用 snapshot.restore <文件> <快照id> 逐篇恢复（GUI 版本历史里也看得到这些快照）。\n");
    s
}

// ---------------------------------------------------------------- handlers

fn preview(args: &Args) -> Res<Outcome> {
    let q = query_of(args)?;
    let root = project_root(args)?;
    let p = preview_replace(&root, &q).map_err(map_err)?;
    let data = preview_json(&p, &root);
    let human = format_preview_human(&p);
    Ok(Outcome::new(data).human(human))
}

fn apply(args: &Args) -> Res<Outcome> {
    let q = query_of(args)?;
    let all = args.bool_of("all").unwrap_or(false);
    let files_raw = args.get("files").filter(|s| !s.trim().is_empty());
    if args.has("files") && files_raw.is_none() {
        return Err(Fail::general("--files 需要一个逗号分隔的工程相对路径列表，例如 --files 第一卷/第一章.md,封面.md；未写入任何文件"));
    }
    match (all, files_raw.is_some()) {
        (true, true) => return Err(Fail::general("--all 与 --files 只能二选一；未写入任何文件")),
        (false, false) => {
            return Err(Fail::general(
                "必须用 --all（替换全部命中）或 --files <a.md,b.md>（只替换这些文件里的全部命中）指定范围；先用 replace.preview 预览；未写入任何文件",
            ));
        }
        _ => {}
    }
    let dry = args.bool_of("dry-run").unwrap_or(false);
    let yes = args.bool_of("yes").unwrap_or(false) || args.bool_of("force").unwrap_or(false);
    if !dry && !yes {
        return Err(Fail::general(
            "replace.apply 会批量改写文稿（写前自动快照）：先 replace.preview 确认命中，再加 --yes 执行；未写入任何文件",
        ));
    }
    let root = project_root(args)?;
    let preview = preview_replace(&root, &q).map_err(map_err)?;

    let selection: Vec<FileSelection> = if all {
        preview.select_all()
    } else {
        let raw = files_raw.unwrap_or("");
        let mut names: Vec<String> = Vec::new();
        for part in raw.split(',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            let rel = orditex_store::normalize_rel(p);
            if !names.contains(&rel) {
                names.push(rel);
            }
        }
        if names.is_empty() {
            return Err(Fail::general("--files 里没有文件名；未写入任何文件"));
        }
        let project = Project::open(&root).map_err(map_err)?;
        let docs: Vec<String> = project.docs().into_iter().map(|d| orditex_store::normalize_rel(&d)).collect();
        let mut out: Vec<FileSelection> = Vec::new();
        for name in &names {
            if let Some(f) = preview.select_file(name) {
                out.push(f);
            } else if let Some(w) = preview.warnings.iter().find(|w| w.rel == *name) {
                return Err(Fail::conflict(format!("{name} 不能替换：{}；未写入任何文件", w.message)));
            } else if docs.iter().any(|d| d == name) {
                // 工程里的文稿，但这次没有命中：跳过、不改它
            } else {
                return Err(Fail::general(format!(
                    "{name} 不是工程内可编辑的文本文档（用工程相对路径，如 第一卷/第一章.md；归档 / 外部资源 / out 产物目录不参与替换）；未写入任何文件"
                )));
            }
        }
        out
    };

    if dry {
        let mut files_json: Vec<Value> = Vec::new();
        let mut total = 0usize;
        let mut delta_total = 0i64;
        for s in &selection {
            if s.hits.is_empty() {
                continue;
            }
            let Some(f) = preview.files.iter().find(|f| f.rel == s.rel) else { continue };
            total += s.hits.len();
            let delta: i64 = s.hits.iter().filter_map(|&i| f.hits.get(i)).map(|h| h.delta_bytes).sum();
            delta_total += delta;
            files_json.push(json!({
                "rel": f.rel,
                "title": f.title,
                "replaced": s.hits.len(),
                "hits": s.hits,
                "delta_bytes": delta,
                "encoding": f.encoding,
                "newline": f.newline,
            }));
        }
        let data = json!({
            "dry_run": true,
            "applied": false,
            "root": root.display().to_string(),
            "query": q,
            "total_hits": preview.total_hits,
            "selected_files": files_json.len(),
            "selected_hits": total,
            "delta_bytes": delta_total,
            "files": files_json,
            "warnings": preview.warnings,
        });
        let human = if total == 0 {
            format!("replace.apply [dry-run]  「{}」没有可替换的命中：未改动任何文件。\n", q.pattern)
        } else {
            let mut s = format!(
                "replace.apply [dry-run]  将替换 {} 处，涉及 {} 个文件（Δ {} 字节）；未写盘、未拍快照。去掉 --dry-run 并加 --yes 才会执行。\n",
                total,
                files_json.len(),
                signed(delta_total)
            );
            for f in &files_json {
                s.push_str(&format!(
                    "  {}  {} 处（Δ {} 字节）\n",
                    f["rel"].as_str().unwrap_or("?"),
                    f["replaced"],
                    signed(f["delta_bytes"].as_i64().unwrap_or(0))
                ));
            }
            s
        };
        return Ok(Outcome::new(data).human(human));
    }

    let report = apply_replace(&root, &q, &selection).map_err(map_apply_err)?;
    if let Some(out_path) = args.get("report-out").filter(|s| !s.trim().is_empty()) {
        let pretty = serde_json::to_string_pretty(&report).map_err(|e| Fail::general(e.to_string()))?;
        let p = ctx::absolute(Path::new(out_path));
        if let Err(e) = orditex_store::write_atomic(&p, format!("{pretty}\n").as_bytes()) {
            return Err(Fail::general(format!(
                "文稿已替换成功（{} 处，报告见 --json），但报告文件 {} 写入失败：{}；回滚可直接用 snapshot.restore <文件> <快照id>",
                report.total_replaced,
                p.display(),
                e.message
            )));
        }
    }
    let mut data = serde_json::to_value(&report).map_err(|e| Fail::general(e.to_string()))?;
    if let Value::Object(m) = &mut data {
        m.insert("root".into(), json!(root.display().to_string()));
        m.insert("dry_run".into(), json!(false));
        m.insert("applied".into(), json!(true));
    }
    let human = format_report_human(&report);
    Ok(Outcome::new(data).human(human))
}

fn rollback(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let raw_path = args
        .positional(0)
        .or_else(|| args.get("report"))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Fail::general("缺少 <report.json>（replace.apply --json 的输出，或 --report-out 写出的文件）；replace.rollback --help 看用法"))?;
    let text = if raw_path == "-" {
        crate::args::read_stdin()?
    } else {
        let abs = ctx::absolute(Path::new(raw_path));
        std::fs::read_to_string(&abs)
            .map_err(|e| Fail::not_found(format!("读不了报告文件 {}：{e}", abs.display())))?
    };
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| Fail::general(format!("报告不是合法 JSON：{e}")))?;
    let inner = if v.get("ok").is_some() {
        if v.get("ok") != Some(&Value::Bool(true)) {
            return Err(Fail::general("这不是一份成功的 replace.apply 报告（ok=false），无法据它回滚"));
        }
        v.get("data").cloned().unwrap_or(Value::Null)
    } else {
        v
    };
    let report: ReplaceReport = serde_json::from_value(inner)
        .map_err(|e| Fail::general(format!("报告里缺少回滚需要的字段（需要 replace.apply 的报告）：{e}")))?;
    let rb = rollback_replace(&root, &report).map_err(map_apply_err)?;
    let data = json!({
        "root": root.display().to_string(),
        "restored": rb.restored,
        "files": rb.files,
        "failed": rb.failed,
        "safety": rb.safety,
        "all_ok": rb.all_ok,
    });
    if !rb.all_ok {
        let names = rb
            .failed
            .iter()
            .map(|f| format!("{}（{}）", f.rel, f.message))
            .collect::<Vec<_>>()
            .join("；");
        return Err(Fail::with_data(
            ErrCode::Conflict,
            format!("回滚未全部成功：已恢复 {} 个文件，{} 个失败：{names}", rb.restored, rb.failed.len()),
            data,
        ));
    }
    let mut human = if rb.restored == 0 {
        "replace.rollback  报告里没有需要回滚的文件。\n".to_string()
    } else {
        format!("replace.rollback  已按替换前快照写回原始字节：{} 个文件。\n", rb.restored)
    };
    for f in &rb.files {
        human.push_str(&format!("  {f}  已恢复\n"));
    }
    for s in &rb.safety {
        human.push_str(&format!("  {}  回滚前安全快照 {}\n", s.rel, s.snapshot_id));
    }
    Ok(Outcome::new(data).human(human))
}

pub fn dispatch(cmd: &str, args: &Args) -> Res<Outcome> {
    match cmd {
        "replace.preview" => preview(args),
        "replace.apply" => apply(args),
        "replace.rollback" => rollback(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

// ---------------------------------------------------------------- help

pub fn help(cmd: &str) -> String {
    let common = concat!(
        "共同旗标：--pattern <p> 查找内容（必填，非空）  --replace <r> 替换为（必填，可为空串 = 删除命中）\n",
        "          --regex 按正则匹配（默认字面量）  --ignore-case 忽略大小写（默认区分）\n",
        "          --dir <工程目录> 指定工程（缺省从当前目录往上找 .orditex/project.json）  --json 统一信封输出\n",
        "退出码：0 成功 / 无命中    1 参数错（含正则语法错、缺 --yes）    2 非工程    7 冲突 / 写失败已回滚 / 锁定文稿\n",
    );
    let body = match cmd {
        "replace.preview" => concat!(
            "replace.preview  全库替换预览（只读）/ Preview replace in project\n",
            "用法：orditex-cli replace.preview --pattern <p> --replace <r> [--regex] [--ignore-case] [--dir <工程目录>] [--json]\n",
            "说明：扫描工程内非归档的可编辑文本稿（manifest 里登记的 md/markdown/txt），按文件分组列出每处命中的\n",
            "      行/列、上下文片段与替换后字节变化。只读：不写盘、不拍快照。\n",
            "      跳过：归档文档、外部资源、out/ 与 compile.json 登记的产物目录、锁定文稿、坏编码或读失败的文件\n",
            "      （后三类在输出末尾列出原因，不中断其它文件）。\n",
            "      字面量模式按纯文本匹配，替换文本原样写入（$1、$$ 不当捕获）；正则模式支持 $1 / ${name} / $$，\n",
            "      零长度匹配一律跳过。没有命中时退出码 0 并说明。\n",
            "示例：orditex-cli replace.preview --pattern 老周 --replace 林晚\n",
            "      orditex-cli replace.preview --pattern \"(张|李)三\" --replace \"${1}先生\" --regex --json\n",
        ),
        "replace.apply" => concat!(
            "replace.apply  全库替换执行（先快照，一次事务落盘）/ Apply replace in project\n",
            "用法：orditex-cli replace.apply --pattern <p> --replace <r> [--regex] [--ignore-case]\n",
            "            (--all | --files <a.md,b.md>) --yes [--dry-run] [--report-out <report.json>] [--dir <工程目录>] [--json]\n",
            "说明：范围二选一：--all = 全部命中的文件全部命中；--files = 只替换这些工程相对路径文件里的全部命中\n",
            "      （其它文件不动；所选文件里没有命中的会跳过）。\n",
            "      确认：真正写盘必须加 --yes（或 --force）；不加则报错退出码 1，一个文件都不动。\n",
            "      --dry-run：只按当前命中演示将替换多少处（不写盘、不拍快照、不要求 --yes）。\n",
            "      顺序：先算好所有新内容 → 给每个将改的文件拍「替换前自动」快照 → 再逐个原子写。\n",
            "      任何一步失败：已写文件回滚为原始字节（含 BOM / 原编码），退出码 7；快照创建失败则不写任何文稿。\n",
            "      保留原编码 / BOM / 已有行尾（UTF-8、UTF-8 BOM、UTF-16 LE/BE、GBK）；替换文本里新带入的换行跟随目标\n",
            "      文件的换行风格。manifest 不增删。被替换文本在原编码里表示不了（如 GBK 写 emoji）→ 写前报错，不写任何文件。\n",
            "      成功后输出每文件替换数 / 字节变化 / 快照 id。加 --json 的报告可直接喂给 replace.rollback；\n",
            "      --report-out <file> 把纯报告另存一份（便于人读模式也能回滚）。\n",
            "示例：orditex-cli replace.apply --pattern 老周 --replace 林晚 --files 第一卷/第一章.md,封面.md --yes\n",
            "      orditex-cli replace.apply --pattern 老周 --replace 林晚 --all --yes --json > replace-report.json\n",
        ),
        "replace.rollback" => concat!(
            "replace.rollback  按替换报告回滚原始字节 / Roll back a replace report\n",
            "用法：orditex-cli replace.rollback <report.json | -> [--dir <工程目录>] [--json]\n",
            "说明：<report.json> 是 replace.apply --json 的输出（整份信封即可）或 --report-out 写出的纯报告；\n",
            "      `-` 从 stdin 读。按报告里每个文件的「替换前自动」快照，以原编码 / BOM 重新编码并校验原始字节哈希后\n",
            "      写回原路径（包含原有混合行尾，逐字节恢复）；写回前先给当前内容拍一份「替换回滚前自动」安全快照。\n",
            "      只回滚整份报告里的文件；部分文件失败（快照缺失、只读…）其它文件照常恢复，退出码 7 并列出失败原因。\n",
            "      与快照恢复的关系：快照就是普通快照，也可以逐篇 `orditex-cli snapshot.restore <文件> <快照id>`\n",
            "      或进 GUI 版本历史点恢复；区别是 snapshot.restore 会把混合行尾规整为多数派，replace.rollback 逐字节还原。\n",
        ),
        _ => "",
    };
    format!("{body}{common}")
}
