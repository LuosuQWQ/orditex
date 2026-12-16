//! 表外 CLI 命令：回收站（trash.*）与归档还原（archive.*）—— F-24。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`）；和 `commands` / `audit` 一样由
//! `lib::run_inner` 直接路由。业务全部在 `orditex_store`：
//! - `trash.list` / `trash.delete` / `trash.empty` 只面向 `.orditex/trash/`；
//! - `trash.restore` / `archive.restore` 需要打开 manifest 并重新登记节点，成功后落盘；
//! - 永久删除必须 `--yes`（或 `--force`）显式确认，否则退出码 1 且一个文件都不动；
//! - 目标已存在等冲突走 `Conflict(7)`，找不到走 `NotFound(2)`，与既有退出码表一致。

use std::path::{Path, PathBuf};

use orditex_store::{Project, RestoreOptions, TrashStore};
use serde_json::json;

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名）。
pub const EXTRA_COMMANDS: &[&str] = &[
    "trash.list",
    "trash.restore",
    "trash.delete",
    "trash.empty",
    "archive.list",
    "archive.restore",
];

/// 把 `<cmd>`（允许 `trash_list` 写法）映射到规范名；不是表外命令返回 None。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    EXTRA_COMMANDS.iter().copied().find(|c| *c == dotted)
}

/// 定位工程根：`--dir` 或当前目录往上找 `.orditex/project.json`；必须真有工程。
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

fn confirmed(args: &Args) -> bool {
    args.bool_of("yes").unwrap_or(false) || args.bool_of("force").unwrap_or(false)
}

fn require_positional(args: &Args, alt_flag: &str, what: &str) -> Res<String> {
    args.positional(0)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| args.get(alt_flag).filter(|s| !s.trim().is_empty()))
        .map(|s| s.to_string())
        .ok_or_else(|| Fail::general(format!("缺少{what}（{} --help 看用法）", args.cmd)))
}

pub fn dispatch(cmd: &str, args: &Args) -> Res<Outcome> {
    match cmd {
        "trash.list" => trash_list(args),
        "trash.restore" => trash_restore(args),
        "trash.delete" => trash_delete(args),
        "trash.empty" => trash_empty(args),
        "archive.list" => archive_list(args),
        "archive.restore" => archive_restore(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

// ---------------------------------------------------------------- trash.*

fn trash_list(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let store = TrashStore::new(&root);
    let entries = store.list()?;
    let data = json!({
        "root": root.display().to_string(),
        "trash_dir": store.trash_dir().display().to_string(),
        "count": entries.len(),
        "entries": &entries,
    });
    let mut human = format!(
        "回收站  共 {} 条（{}）\n",
        entries.len(),
        store.trash_dir().display()
    );
    if entries.is_empty() {
        human.push_str("  （空）\n");
    }
    for e in &entries {
        let when = if e.deleted_at.is_empty() { "-" } else { e.deleted_at.as_str() };
        let path = if e.original_path.is_empty() { "（原路径不明）" } else { e.original_path.as_str() };
        human.push_str(&format!("  {}  {}  {} 字节  [{}]  {}\n", e.id, when, e.bytes, e.kind.as_str(), path));
        if let Some(problem) = &e.problem {
            let reason = e.reason.as_deref().map(|r| format!("；原因：{r}")).unwrap_or_default();
            human.push_str(&format!("      注意：{problem}{reason}\n"));
        } else if let Some(reason) = &e.reason {
            human.push_str(&format!("      原因：{reason}\n"));
        }
    }
    Ok(Outcome::new(data).human(human))
}

fn trash_restore(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let id = require_positional(args, "id", "回收站条目 <id>")?;
    let opts = RestoreOptions { as_new_name: args.bool_of("as-new-name").unwrap_or(false) };
    let mut project = Project::open(&root)?;
    let report = project.restore_trashed(&id, &opts)?;
    // 与 GUI 的 rescan_project 一致：先与磁盘合并（例如冲突时用户新写的同名文件要补登记），再落盘
    project.rescan()?;
    project.save_if_dirty()?;
    let data = json!({
        "id": report.id,
        "path": report.path,
        "original_path": report.original_path,
        "title": report.title,
        "renamed": report.renamed,
        "applied": report.applied,
        "registered": report.manifest_registered,
        "bytes": report.bytes,
    });
    let human = if report.applied {
        let renamed = if report.renamed { "（原名被占用，已换名）" } else { "" };
        format!("trash.restore  {}  →  {}  {} 字节{renamed}\n", report.id, report.path, report.bytes)
    } else {
        format!(
            "trash.restore  {}  未搬动文件：删除当时没有完成，原件仍在 {}（已清理未完成的条目）\n",
            report.id, report.path
        )
    };
    Ok(Outcome::new(data).human(human))
}

fn trash_delete(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let id = require_positional(args, "id", "回收站条目 <id>")?;
    if !confirmed(args) {
        return Err(Fail::general(format!(
            "trash.delete 永久删除回收站条目 {id}，不可恢复：必须加 --yes（或 --force）确认；未删除任何东西"
        )));
    }
    let store = TrashStore::new(&root);
    let entry = store.purge(&id, true)?;
    let data = json!({
        "id": entry.id,
        "deleted": true,
        "permanent": true,
        "bytes": entry.bytes,
        "original_path": entry.original_path,
        "title": entry.title,
    });
    Ok(Outcome::new(data).human(format!(
        "trash.delete  {}  已永久删除（{} 字节，原路径 {}）\n",
        entry.id,
        entry.bytes,
        if entry.original_path.is_empty() { "不明" } else { entry.original_path.as_str() }
    )))
}

fn trash_empty(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    if !confirmed(args) {
        return Err(Fail::general(
            "trash.empty 清空回收站不可恢复：必须加 --yes（或 --force）确认；未删除任何东西",
        ));
    }
    let store = TrashStore::new(&root);
    let report = store.empty(true)?;
    let data = json!({
        "emptied": true,
        "removed": report.removed,
        "bytes": report.bytes,
    });
    Ok(Outcome::new(data).human(format!(
        "trash.empty  回收站已清空（{} 条，{} 字节）\n",
        report.removed, report.bytes
    )))
}

// ---------------------------------------------------------------- archive.*

fn archive_list(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let project = Project::open(&root)?;
    let docs = project.archived_docs();
    let mut items: Vec<serde_json::Value> = Vec::new();
    for rel in &docs {
        let title = project.node(rel).map(|n| n.title.clone()).unwrap_or_default();
        let original = project.archive_origin(rel).unwrap_or_default();
        let bytes = project
            .doc_path(rel)
            .ok()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        items.push(json!({
            "archived_path": rel,
            "original_path": original,
            "title": title,
            "bytes": bytes,
        }));
    }
    let data = json!({ "count": items.len(), "entries": &items });
    let mut human = format!("归档区  共 {} 篇（{}）\n", items.len(), orditex_store::project::ARCHIVE_DIR);
    if items.is_empty() {
        human.push_str("  （空）\n");
    }
    for it in &items {
        human.push_str(&format!(
            "  {}  ←  {}  {} 字节  {}\n",
            it["archived_path"].as_str().unwrap_or("-"),
            it["original_path"].as_str().unwrap_or("-"),
            it["bytes"],
            it["title"].as_str().unwrap_or("-")
        ));
    }
    Ok(Outcome::new(data).human(human))
}

fn archive_restore(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let rel = require_positional(args, "path", "归档文档路径 <archived_path>（archive.list 查）")?;
    let mut project = Project::open(&root)?;
    let report = project.restore_archived(&rel)?;
    project.rescan()?;
    project.save_if_dirty()?;
    let data = json!({
        "from": report.from,
        "path": report.path,
        "title": report.title,
        "restored": true,
    });
    Ok(Outcome::new(data).human(format!(
        "archive.restore  {}  →  {}  「{}」\n",
        report.from, report.path, report.title
    )))
}

// ---------------------------------------------------------------- help

pub fn help(cmd: &str) -> String {
    let common = "通用旗标：--json 机器可读 / --dir <工程目录> 指定工程（缺省从当前目录往上找）\n";
    let body = match cmd {
        "trash.list" => concat!(
            "trash.list  回收站列表 / List trash\n",
            "用法：orditex-cli trash.list [--dir <工程目录>] [--json]\n",
            "说明：列出 .orditex/trash/ 里的条目：id、原相对路径、删除时间（UTC）、原大小、标题、可选原因。\n",
            "      回收站为空或目录不存在时返回空列表（退出码 0）。\n",
        ),
        "trash.restore" => concat!(
            "trash.restore  从回收站恢复 / Restore from trash\n",
            "用法：orditex-cli trash.restore <id> [--as-new-name] [--dir <工程目录>] [--json]\n",
            "说明：把原件搬回原相对路径（父目录自动补），并重新登记进 manifest（标题/标签/原顺序尽量还原）。\n",
            "      目标已存在：默认拒绝并返回冲突（退出码 7），绝不覆盖；加 --as-new-name 自动换成\n",
            "      不冲突的名字（如 第一卷/第一章-2.md）恢复，实际路径看输出里的 path。\n",
            "      删除当时中途中断、原件仍在原处的半成品条目：只清理条目，不搬文件（applied=false）。\n",
        ),
        "trash.delete" => concat!(
            "trash.delete  永久删除回收站单条 / Purge one trashed item\n",
            "用法：orditex-cli trash.delete <id> --yes [--dir <工程目录>] [--json]\n",
            "说明：永久删除一条（不可恢复）。必须显式加 --yes（或 --force）；不加则报错（退出码 1），\n",
            "      条目与文件原封不动。损坏/旧版条目也可用它清理（只删 .orditex/trash/<id>/ 这一目录）。\n",
        ),
        "trash.empty" => concat!(
            "trash.empty  清空回收站 / Empty trash\n",
            "用法：orditex-cli trash.empty --yes [--dir <工程目录>] [--json]\n",
            "说明：永久清空 .orditex/trash/ 下全部条目（不可恢复）。必须显式加 --yes（或 --force）；\n",
            "      不加则报错（退出码 1），一个文件都不删。清空后保留空的 .orditex/trash/ 目录。\n",
        ),
        "archive.list" => concat!(
            "archive.list  归档区列表 / List archived docs\n",
            "用法：orditex-cli archive.list [--dir <工程目录>] [--json]\n",
            "说明：列出 manifest 里处于归档状态的文档：归档路径（.orditex/archive/...）、原相对路径、标题、大小。\n",
        ),
        "archive.restore" => concat!(
            "archive.restore  归档还原 / Restore archived doc\n",
            "用法：orditex-cli archive.restore <archived_path> [--dir <工程目录>] [--json]\n",
            "说明：<archived_path> 是 archive.list 给出的归档路径（形如 .orditex/archive/第一卷/第一章.md）。\n",
            "      把文件移回原相对路径并清掉 manifest 的 archived 标记，节点回到原位置。\n",
            "      目标已存在：拒绝覆盖，退出码 7；归档文件不在磁盘上：退出码 2 并说明原位置情况。\n",
        ),
        _ => "",
    };
    format!("{body}{common}")
}
