//! 每条命令一个 handler；handler 只做「参数 → 动作」的翻译，业务在 core/store。

pub mod compile;
pub mod doc;
pub mod export;
pub mod fmt;
pub mod gui;
pub mod health;
pub mod mentions;
pub mod meta;
pub mod node;
pub mod proj;
pub mod replace;
pub mod saved;
pub mod search;
pub mod snapshot;
pub mod stats;
pub mod trash;
pub mod watch;

use std::path::{Path, PathBuf};

use orditex_core::CommandId;

use crate::args::Args;
use crate::ctx::{self, Doc, Session};
use crate::out::{Fail, Outcome, Res};

/// 统一分发。命令清单来自 `CommandId`，这里只做路由。
pub fn dispatch(id: CommandId, args: &Args) -> Res<Outcome> {
    match id.spec().id {
        "doc.read" => doc::read(id, args),
        "doc.stat" => doc::stat(id, args),
        "doc.patch" => doc::patch(id, args),
        "doc.insert" => doc::insert(id, args),
        "doc.delete" => doc::delete(id, args),
        "doc.write" => doc::write(id, args),
        "doc.save" => doc::save(id, args),
        "doc.save_as" => doc::save_as(id, args),
        "doc.close" => doc::close(id, args),

        "fmt.bold" => fmt::run(id, args, fmt::Kind::Bold),
        "fmt.italic" => fmt::run(id, args, fmt::Kind::Italic),
        "fmt.strike" => fmt::run(id, args, fmt::Kind::Strike),
        "fmt.inline_code" => fmt::run(id, args, fmt::Kind::InlineCode),
        "fmt.heading" => fmt::run(id, args, fmt::Kind::Heading),
        "fmt.list_bullet" => fmt::run(id, args, fmt::Kind::ListBullet),
        "fmt.list_ordered" => fmt::run(id, args, fmt::Kind::ListOrdered),
        "fmt.quote" => fmt::run(id, args, fmt::Kind::Quote),
        "fmt.code_block" => fmt::run(id, args, fmt::Kind::CodeBlock),
        "fmt.link" => fmt::run(id, args, fmt::Kind::Link),
        "fmt.table" => fmt::run(id, args, fmt::Kind::Table),
        "fmt.clear" => fmt::run(id, args, fmt::Kind::Clear),

        "proj.new" => proj::new(id, args),
        "proj.open" => proj::open(id, args),
        "proj.info" => proj::info(id, args),
        "node.create" => node::create(id, args),
        "node.rename" => node::rename(id, args),
        "node.move" => node::move_node(id, args),
        "node.reorder" => node::reorder(id, args),
        "node.delete" => node::delete(id, args),
        "node.meta.get" => node::meta_get(id, args),
        "node.meta.set" => node::meta_set(id, args),
        "node.favorite" => node::favorite(id, args),

        "search" => search::search(id, args),
        "replace" => search::replace(id, args),

        "snapshot.create" => snapshot::create(id, args),
        "snapshot.list" => snapshot::list(id, args),
        "snapshot.diff" => snapshot::diff(id, args),
        "snapshot.restore" => snapshot::restore(id, args),

        "export" => export::export(id, args),

        "gui.open" => gui::open(id, args),
        "gui.status" => gui::status(id, args),
        "watch" => watch::watch(id, args),

        other => Err(Fail::not_found(format!("命令未接线（命令表与 CLI 不一致）: {other}"))),
    }
}

/// 位置参数里的路径（缺省用 `--path`）。
pub fn path_arg(args: &Args) -> Res<String> {
    args.positional(0)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .or_else(|| args.get("path").filter(|s| !s.trim().is_empty()).map(|s| s.to_string()))
        .ok_or_else(|| Fail::general(format!("缺少 <path> 参数（{} --help 看用法）", args.cmd)))
}

/// 由文档路径定位工程根，并建会话 + 文档。
pub fn session_for_path(id: CommandId, args: &Args) -> Res<(Session, Doc)> {
    let raw = path_arg(args)?;
    let abs = ctx::absolute(Path::new(&raw));
    let start = abs.parent().map(|p| p.to_path_buf()).unwrap_or_else(ctx::cwd);
    let root = ctx::find_root(&start);

    // F-05：路径不得逃出工程根。没有 `--allow-outside` 一律拒绝。
    let allow_outside = args.bool_of("allow-outside").unwrap_or(false);
    if !allow_outside && ctx::rel_of(&root, &abs).is_none() {
        return Err(Fail::permission(format!(
            "路径 {} 在工程根 {} 之外；确实要改请加 --allow-outside",
            abs.display(),
            root.display()
        )));
    }

    // F-17：写命令必须有工程根（`.orditex/project.json`），否则审计/快照/WAL 无处安放。
    //       读命令不限制，随便读哪个文件都行。
    let is_write = !matches!(
        id.spec().danger,
        orditex_core::Danger::Read
    );
    if is_write && !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是工程目录（缺 .orditex/project.json）；先 `orditex-cli proj.new --dir {}`，\
             或把文档放进已有工程里",
            root.display(),
            root.display()
        )));
    }

    let s = Session::new(root, id, args)?;
    let d = s.doc_abs(abs)?;
    Ok((s, d))
}

/// 目录参数（`proj.*`）：位置参数 → `--dir` → 当前目录。
pub fn dir_arg(args: &Args) -> Res<PathBuf> {
    match args.positional(0).or_else(|| args.get("dir")) {
        Some(raw) => Ok(ctx::absolute(Path::new(raw))),
        None => Ok(ctx::cwd()),
    }
}

/// 目录参数（必填）。
pub fn require_dir_arg(args: &Args) -> Res<PathBuf> {
    match args.positional(0).or_else(|| args.get("dir")) {
        Some(raw) => Ok(ctx::absolute(Path::new(raw))),
        None => Err(Fail::general(format!("缺少 <dir> 参数（{} --help 看用法）", args.cmd))),
    }
}

/// `--range`：区间锚点 → 字节区间；单锚点时取该行整行。没有 `--range` 返回 None。
pub fn range_of(args: &Args, buf: &orditex_core::StringBuffer) -> Res<Option<(usize, usize)>> {
    let Some(raw) = args.get("range") else { return Ok(None) };
    if raw.contains('-') {
        let (a, b) = ctx::resolve_range(buf, raw)?;
        return Ok(Some((a, b)));
    }
    let a = ctx::resolve_anchor(buf, raw)?;
    let (ls, le) = ctx::expand_lines(buf, a, a, false)?;
    Ok(Some((ls, le)))
}

/// `--at`（必填锚点）→ 字节偏移。
pub fn require_at(args: &Args, buf: &orditex_core::StringBuffer) -> Res<usize> {
    let raw = args
        .get("at")
        .ok_or_else(|| Fail::general(format!("缺少 --at 锚点（{} --help 看用法）", args.cmd)))?;
    ctx::resolve_anchor(buf, raw)
}