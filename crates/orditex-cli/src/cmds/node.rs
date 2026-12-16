//! 工程结构组（8 条）：create / rename / move / reorder / delete / meta.get / meta.set / favorite。
//!
//! 结构真相源是 `.orditex/project.json` + 磁盘扫描合并（`orditex_store::Project`）。
//! CLI 只做三件事：改磁盘（rename/mkdir）→ 改 manifest → `rescan` + `save`。

use std::path::{Path, PathBuf};

use orditex_core::layout::{DocStatus, ManifestNode, NodeKind, NodeMeta};
use orditex_core::CommandId;
use orditex_store::{fnv1a64, parse_keywords, MetaPatch, Project, TrashStore};
use serde_json::json;

use crate::args::Args;
use crate::audit::AuditRec;
use crate::cmds::path_arg;
use crate::ctx::{self, Session, WriteReport};
use crate::out::{Fail, Outcome, Res};

// ---------------------------------------------------------------- manifest 小工具


fn find_node_mut<'a>(nodes: &'a mut [ManifestNode], path: &str) -> Option<&'a mut ManifestNode> {
    let idx = nodes.iter().position(|n| n.path == path);
    if let Some(i) = idx {
        return Some(&mut nodes[i]);
    }
    for n in nodes.iter_mut() {
        if let Some(x) = find_node_mut(&mut n.children, path) {
            return Some(x);
        }
    }
    None
}

fn take_node(nodes: &mut Vec<ManifestNode>, path: &str) -> Option<ManifestNode> {
    if let Some(i) = nodes.iter().position(|n| n.path == path) {
        return Some(nodes.remove(i));
    }
    for n in nodes.iter_mut() {
        if let Some(x) = take_node(&mut n.children, path) {
            return Some(x);
        }
    }
    None
}

fn children_mut<'a>(
    nodes: &'a mut Vec<ManifestNode>,
    parent: &str,
) -> Option<&'a mut Vec<ManifestNode>> {
    if parent.is_empty() {
        return Some(nodes);
    }
    let idx = nodes.iter().position(|n| n.path == parent);
    if let Some(i) = idx {
        return Some(&mut nodes[i].children);
    }
    for n in nodes.iter_mut() {
        if let Some(v) = children_mut(&mut n.children, parent) {
            return Some(v);
        }
    }
    None
}

fn insert_child(nodes: &mut Vec<ManifestNode>, parent: &str, node: ManifestNode) {
    let mut node = node;
    node.children.sort_by(|a, b| a.path.cmp(&b.path));
    if let Some(list) = children_mut(nodes, parent) {
        list.push(node);
        list.sort_by(|a, b| a.path.cmp(&b.path));
    } else {
        nodes.push(node);
        nodes.sort_by(|a, b| a.path.cmp(&b.path));
    }
}

fn rewrite_prefix(node: &mut ManifestNode, old: &str, new: &str) {
    if let Some(rest) = node.path.strip_prefix(old) {
        node.path = format!("{new}{rest}");
    }
    for c in node.children.iter_mut() {
        rewrite_prefix(c, old, new);
    }
}

fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn file_name_of(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(_, f)| f).unwrap_or(rel)
}

fn join_abs(root: &Path, rel: &str) -> PathBuf {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

/// 结构类命令要求「已经在工程里」：没有 `project.json` 就明确拒绝，绝不在随机目录造 manifest。
fn project_root(args: &Args) -> Res<PathBuf> {
    let root = match args.get("dir").or_else(|| args.get("root")) {
        Some(r) => ctx::absolute(Path::new(r)),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是 orditex 工程（找不到 .orditex/project.json）；用 --dir 指定工程目录，或先 `orditex-cli proj.new`",
            root.display()
        )));
    }
    Ok(root)
}

/// 目标节点：返回会话 + manifest 里的相对路径。
fn node_target(id: CommandId, args: &Args) -> Res<(Session, String)> {
    let raw = path_arg(args)?;
    let abs = ctx::absolute(Path::new(&raw));
    let root = if Path::new(&raw).is_absolute() {
        let r = ctx::find_root(&abs);
        if !r.join(".orditex").join("project.json").is_file() {
            return Err(Fail::not_found(format!(
                "{} 不在 orditex 工程里（找不到 .orditex/project.json）",
                abs.display()
            )));
        }
        r
    } else {
        project_root(args)?
    };
    let s = Session::new(root, id, args)?;
    let rel = ctx::rel_of(&s.root, &abs).unwrap_or_else(|| raw.replace('\\', "/"));
    Ok((s, rel))
}

// ---------------------------------------------------------------- 命令

pub fn create(id: CommandId, args: &Args) -> Res<Outcome> {
    let parent = args
        .positional(0)
        .or_else(|| args.get("parent"))
        .unwrap_or("")
        .trim()
        .trim_matches('/')
        .replace('\\', "/");
    let title = args.require("title")?.to_string();
    if title.contains('/') || title.contains('\\') || title.contains("..") {
        return Err(Fail::general("--title 不能包含路径分隔符或 .."));
    }
    let kind_raw = args.get("kind").unwrap_or("doc");
    let kind = match kind_raw {
        "doc" => NodeKind::Doc,
        "folder" => NodeKind::Folder,
        other => {
            return Err(Fail::general(format!("--kind 只接受 doc / folder，收到 {other}")));
        }
    };
    let root = project_root(args)?;
    let s = Session::new(root, id, args)?;
    let name = match kind {
        NodeKind::Folder => title.clone(),
        _ => {
            if title.ends_with(".md") || title.ends_with(".txt") {
                title.clone()
            } else {
                format!("{title}.md")
            }
        }
    };
    let rel = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
    let abs = join_abs(&s.root, &rel);
    if abs.exists() {
        return Err(Fail::conflict(format!("目标已存在: {}", abs.display())));
    }
    if !parent.is_empty() {
        let parent_abs = join_abs(&s.root, &parent);
        if !parent_abs.is_dir() {
            return Err(Fail::not_found(format!("父节点不存在: {parent}")));
        }
    }
    match kind {
        NodeKind::Folder => orditex_store::util::ensure_dir(&abs)?,
        _ => {
            let heading = name
                .rsplit_once('.')
                .map(|(n, _)| n.to_string())
                .unwrap_or_else(|| name.clone());
            let body = format!("# {heading}\n\n");
            s.write_new(&abs, &body)?;
        }
    }
    let mut project = Project::open(&s.root)?;
    project.rescan()?;
    project.save()?;

    let after = if abs.is_file() {
        ctx::hash_text(&orditex_store::util::read_text(&abs).unwrap_or_default())
    } else {
        0
    };
    let report = WriteReport { before: 0, after, snapshot: None, changed: true, dry_run: s.dry_run, bytes: 0 };
    s.record(&report, &s.doc_abs(abs.clone())?, None);
    let data = json!({
        "path": rel,
        "abs": abs.display().to_string(),
        "kind": match kind { NodeKind::Folder => "folder", _ => "doc" },
        "title": title,
        "created": true,
    });
    Ok(Outcome::new(data).human(format!(
        "node.create  {rel}  （{}）\n",
        match kind {
            NodeKind::Folder => "目录",
            _ => "文档",
        }
    )))
}

pub fn rename(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let title = args.require("title")?.to_string();
    let project = Project::open(&s.root)?;
    let node = project
        .node(&rel)
        .ok_or_else(|| Fail::not_found(format!("节点不在工程里: {rel}")))?;
    let is_folder = node.kind == NodeKind::Folder;
    let path = join_abs(&s.root, &rel);
    let new_name = if is_folder {
        title.clone()
    } else {
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if !title.ends_with(&format!(".{ext}")) => format!("{title}.{ext}"),
            _ => title.clone(),
        }
    };
    let parent = parent_of(&rel);
    let new_rel = if parent.is_empty() { new_name.clone() } else { format!("{parent}/{new_name}") };
    let new_abs = join_abs(&s.root, &new_rel);
    if new_abs.exists() || new_rel == rel {
        return Err(Fail::conflict(format!("目标已存在或与原名相同: {new_rel}")));
    }
    std::fs::rename(&path, &new_abs)?;

    let mut project = Project::open(&s.root)?;
    {
        let manifest = project.manifest_mut();
        if let Some(mut taken) = take_node(&mut manifest.roots, &rel) {
            rewrite_prefix(&mut taken, &rel, &new_rel);
            taken.title = title.clone();
            insert_child(&mut manifest.roots, parent, taken);
        }
    }
    project.rescan()?;
    project.save()?;

    let report = WriteReport {
        before: fnv1a64(rel.as_bytes()),
        after: fnv1a64(new_rel.as_bytes()),
        snapshot: None,
        changed: true,
        dry_run: s.dry_run,
        bytes: 0,
    };
    s.record_raw(
        AuditRec::new(id.spec().id, &new_rel)
            .hashes(report.before, report.after)
            .range(Some(&rel)),
    );
    let data = json!({
        "path": rel,
        "to": new_rel,
        "abs": new_abs.display().to_string(),
        "title": title,
    });
    Ok(Outcome::new(data).human(format!("node.rename  {rel} → {new_rel}\n")))
}

pub fn move_node(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let to_raw = args.require("to")?.to_string();
    let project = Project::open(&s.root)?;
    if project.node(&rel).is_none() {
        return Err(Fail::not_found(format!("节点不在工程里: {rel}")));
    }
    let to_abs = ctx::absolute(Path::new(&to_raw));
    let dir_rel = ctx::rel_of(&s.root, &to_abs).unwrap_or_else(|| to_raw.trim_matches('/').to_string());
    if !to_abs.is_dir() {
        return Err(Fail::not_found(format!("目标目录不存在: {}", to_abs.display())));
    }
    let name = file_name_of(&rel).to_string();
    let new_rel = if dir_rel.is_empty() { name.clone() } else { format!("{dir_rel}/{name}") };
    if new_rel == rel {
        return Err(Fail::conflict("源与目标相同"));
    }
    let new_abs = join_abs(&s.root, &new_rel);
    if new_abs.exists() {
        return Err(Fail::conflict(format!("目标已存在: {}", new_abs.display())));
    }
    std::fs::rename(join_abs(&s.root, &rel), &new_abs)?;

    let mut project = Project::open(&s.root)?;
    {
        let manifest = project.manifest_mut();
        if let Some(mut taken) = take_node(&mut manifest.roots, &rel) {
            rewrite_prefix(&mut taken, &rel, &new_rel);
            insert_child(&mut manifest.roots, &dir_rel, taken);
        }
    }
    project.rescan()?;
    project.save()?;

    s.record_raw(
        AuditRec::new(id.spec().id, &new_rel)
            .hashes(fnv1a64(rel.as_bytes()), fnv1a64(new_rel.as_bytes()))
            .range(Some(&rel)),
    );
    let data = json!({ "path": rel, "to": new_rel, "abs": new_abs.display().to_string() });
    Ok(Outcome::new(data).human(format!("node.move  {rel} → {new_rel}\n")))
}

pub fn reorder(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let index = args.require_usize("index")?;
    let parent = parent_of(&rel).to_string();
    let mut project = Project::open(&s.root)?;
    let mut moved = false;
    {
        let manifest = project.manifest_mut();
        if let Some(list) = children_mut(&mut manifest.roots, &parent) {
            if let Some(pos) = list.iter().position(|n| n.path == rel) {
                let node = list.remove(pos);
                let at = index.min(list.len());
                list.insert(at, node);
                moved = true;
            }
        }
    }
    if !moved {
        return Err(Fail::not_found(format!("节点不在工程里: {rel}")));
    }
    project.save()?;
    let data = json!({
        "path": rel,
        "index": index,
        "persisted": false,
        "note": "manifest 里的顺序已写盘，但 project.json 的 children 由磁盘路径扫描重建；持久化顺序要等 P3 加 order 字段",
    });
    Ok(Outcome::new(data).human(format!(
        "node.reorder  {rel} → 第 {index} 位（manifest 已写，扫描会按路径重排）\n"
    )))
}

pub fn delete(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let mut project = Project::open(&s.root)?;
    let node = project
        .node(&rel)
        .ok_or_else(|| Fail::not_found(format!("节点不在工程里: {rel}")))?
        .clone();
    let abs = join_abs(&s.root, &rel);
    let is_doc = node.kind == NodeKind::Doc;
    let before = if is_doc {
        match s.read_text(&s.doc_abs(abs.clone())?) {
            Ok(t) => ctx::hash_text(&t),
            Err(e) if e.exit_code() == 2 => 0,
            Err(e) => return Err(e),
        }
    } else {
        let listing: Vec<String> = node.children.iter().map(|c| c.path.clone()).collect();
        fnv1a64(listing.join("\n").as_bytes())
    };
    s.check_expect(before)?;
    if s.dry_run {
        let report = WriteReport { before, after: 0, snapshot: None, changed: true, dry_run: true, bytes: 0 };
        let d = s.doc_abs(abs.clone())?;
        s.record(&report, &d, None);
        return Ok(Outcome::new(json!({
            "path": rel, "dry_run": true, "would_trash": true, "hash_before": ctx::hex(before)
        }))
        .human(format!("[dry-run] node.delete {rel}  （hash {}）\n", ctx::hex(before))));
    }
    // F-24：删除进回收站统一走 orditex_store 的回收站（写元数据、可列出、可恢复）。
    // 这里不再手写 .orditex/trash/<stamp>/ 路径：那种旧目录没有 meta，只能算降级条目。
    let reason = args.get("reason").map(|s| s.to_string());
    let entry = project.move_to_trash(&rel, reason.as_deref())?;
    project.rescan()?;
    project.save()?;
    let trash = TrashStore::new(&s.root).payload_path(&entry.id, &entry.original_path)?;
    s.record_raw(AuditRec::new(id.spec().id, &rel).hashes(before, 0));
    let data = json!({
        "path": rel,
        "deleted": true,
        "trash": trash.display().to_string(),
        "trash_id": entry.id,
        "original_path": entry.original_path,
        "deleted_at": entry.deleted_at,
        "bytes": entry.bytes,
        "hash_before": ctx::hex(before),
    });
    Ok(Outcome::new(data).human(format!(
        "node.delete  {rel}  → 回收站 {}（id {}，{} 字节）\n",
        trash.display(),
        entry.id,
        entry.bytes
    )))
}

/// F-22：给程序看的完整元数据视图（`node.meta.get` / `node.meta.set` 的 `--json` 共用）。
///
/// 和 manifest 里的原始存储不同，这里**每一项都出现**：旧文档没写过的字段给出默认值
/// （摘要空串、关键词空数组、标签空串、状态 null），调用方不用猜缺键是什么意思。
/// 状态：三态写成稳定小写串（draft / revising / final）；认不出的旧自由文本原样给出。
fn meta_view(meta: &NodeMeta) -> serde_json::Value {
    let status = match meta.status.as_deref() {
        None => serde_json::Value::Null,
        Some(raw) => match DocStatus::parse(raw) {
            Some(s) => json!(s.as_str()),
            None => json!(raw),
        },
    };
    json!({
        "label": meta.label_text(),
        "status": status,
        "synopsis": meta.synopsis_text(),
        "keywords": meta.keywords.clone(),
        "include_in_export": meta.include_in_export,
        "favorite": meta.favorite,
        "words": meta.words,
        "archived": meta.archived,
        "locked": meta.locked,
    })
}

/// 人读输出里的状态：三态给「小写串（中文名）」，旧自由文本原样，没有写 `-`。
fn status_human(meta: &NodeMeta) -> String {
    match meta.doc_status() {
        Some(st) => format!("{}（{}）", st.as_str(), st.label(true)),
        None => meta.status.clone().unwrap_or_else(|| "-".to_string()),
    }
}

pub fn meta_get(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let project = Project::open(&s.root)?;
    let node = project
        .node(&rel)
        .ok_or_else(|| Fail::not_found(format!("节点不在工程里: {rel}")))?;
    let data = json!({
        "path": rel,
        "title": node.title,
        "kind": match node.kind { NodeKind::Folder => "folder", NodeKind::External => "external", _ => "doc" },
        "meta": meta_view(&node.meta),
    });
    let synopsis = if node.meta.synopsis_text().is_empty() { "-" } else { node.meta.synopsis_text() };
    let keywords = if node.meta.keywords.is_empty() { "-".to_string() } else { node.meta.keywords_text() };
    Ok(Outcome::new(data).human(format!(
        "node.meta.get  {rel}  label={}  status={}  favorite={}  字数={}\n  摘要：{synopsis}\n  关键词：{keywords}\n",
        node.meta.label.as_deref().unwrap_or("-"),
        status_human(&node.meta),
        node.meta.favorite,
        node.meta.words
    )))
}

pub fn meta_set(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let mut project = Project::open(&s.root)?;

    // 先把所有参数校验完、拼成 patch，再动 manifest：任何一个旗标不合法都不写盘。
    let mut patch = MetaPatch::new();
    // --synopsis：多行文本；取 `-` 读 stdin；空串（或全空白）清空。
    if let Some(text) = args.text_of("synopsis")? {
        patch = patch.synopsis(text);
    }
    // --label：卷 / 线标签；空串清空。
    if let Some(v) = args.get("label") {
        patch = patch.label(v.to_string());
    }
    // --status：draft / revising / final，也认中文别名 草稿 / 修订 / 定稿；空串（或 none）清空。
    // 认不出的值 → 报错退出（非零），不写盘。
    if let Some(raw) = args.get("status") {
        let t = raw.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("none") {
            patch = patch.clear_status();
        } else if let Some(st) = DocStatus::parse(t) {
            patch = patch.status(st);
        } else {
            return Err(Fail::general(format!(
                "--status 只接受 draft / revising / final（或 草稿 / 修订 / 定稿）；收到 {raw:?}。清空请传空串：--status \"\""
            )));
        }
    }
    // --keywords：可重复，如 `--keywords 伏笔,雨夜 --keywords 重逢`；每次的值都按逗号 / 顿号 / 分号 / 空白
    // 分词后合并去重；全空（如 `--keywords ""`）清空。
    if let Some(vals) = args.flags.get("keywords") {
        let mut all: Vec<String> = Vec::new();
        for v in vals {
            all.extend(parse_keywords(v));
        }
        patch = patch.keywords(&all);
    }

    // 走存储层：只认工程里登记过的文档；文件夹 / 外部资源 / 不存在的路径报错（非零退出，不写盘）。
    project.set_meta(&rel, &patch)?;
    // 和以前一样每次成功调用都落一次清单（把 open 时补登记的变化也一并写实）。
    project.save()?;
    s.record_raw(AuditRec::new(id.spec().id, &rel));

    let project = Project::open(&s.root)?;
    let node = project.node(&rel).cloned();
    let data = json!({
        "path": rel,
        "meta": node.map(|n| meta_view(&n.meta)).unwrap_or_default(),
    });
    Ok(Outcome::new(data).human(format!("node.meta.set  {rel}  已更新\n")))
}

pub fn favorite(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, rel) = node_target(id, args)?;
    let mut project = Project::open(&s.root)?;
    let on_arg = args.bool_of("on");
    let now: bool;
    {
        let manifest = project.manifest_mut();
        let node = find_node_mut(&mut manifest.roots, &rel)
            .ok_or_else(|| Fail::not_found(format!("节点不在工程里: {rel}")))?;
        node.meta.favorite = match on_arg {
            Some(v) => v,
            None => !node.meta.favorite,
        };
        now = node.meta.favorite;
    }
    project.save()?;
    s.record_raw(AuditRec::new(id.spec().id, &rel));
    let data = json!({ "path": rel, "favorite": now });
    Ok(Outcome::new(data).human(format!(
        "node.favorite  {rel}  收藏={}\n",
        if now { "是" } else { "否" }
    )))
}