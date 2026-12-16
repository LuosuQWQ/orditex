//! 回收站（F-24）：`.orditex/trash/<条目id>/meta.json` + `payload/<原相对路径>`。
//!
//! 设计取舍：
//! - **一个条目一个目录**：`meta.json` 记原相对路径 / 删除时间 / 原大小 / 原因 / 标题 /
//!   被删节点的 manifest 快照 / 原顺序；`payload/` 下按原相对路径存原件，恢复时直接搬回。
//! - **先写元数据再挪文件**：meta 先落成 `pending`，文件挪到位后再改 `ready`。
//!   中途断电：只有 pending 没有 payload、原件还在原处 → 删除其实没发生，`restore` 清掉空条目即可；
//!   payload 已就位但状态没来得及改 → 按 ready 处理，照常可恢复。原件任何时候都不会先丢。
//! - 元数据坏了 / 旧版 CLI 留下的无 meta 目录 → 列表里降级为 `Damaged`（不 panic、不丢文件），
//!   不自动猜路径去搬运，只能手工取回或用 `purge` 清掉。
//! - 快照是历史，**不清理**；WAL 是未落盘的编辑日志，删除时顺手清掉（见 [`TrashStore::stash`]）。
//! - 永久删除（`purge` / `empty`）必须显式传 `confirmed = true`，否则返回错误且一个文件都不动。

use std::path::{Path, PathBuf};

use orditex_core::layout::{ManifestNode, NodeKind, NodeMeta};
use orditex_core::{OrditexError, Result};
use serde::{Deserialize, Serialize};

use crate::atomic::{write_atomic_str};
use crate::clock;
use crate::project::{title_of, Project};
use crate::util::{ensure_dir, io_error, join_rel, normalize_rel, remove_dir_all_force};

/// 回收站相对工程根的目录（`/` 分隔）。
pub const TRASH_DIR_REL: &str = ".orditex/trash";
/// 条目元数据文件名（位于 `.orditex/trash/<id>/` 下）。
pub const TRASH_META_FILE: &str = "meta.json";
/// 条目原件目录名（位于 `.orditex/trash/<id>/` 下）。
pub const TRASH_PAYLOAD_DIR: &str = "payload";
/// meta.json 的格式版本。
const META_VERSION: u32 = 1;

/// 被删节点的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrashKind {
    #[default]
    Doc,
    External,
    Folder,
    Unknown,
}

impl TrashKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TrashKind::Doc => "doc",
            TrashKind::External => "external",
            TrashKind::Folder => "folder",
            TrashKind::Unknown => "unknown",
        }
    }
}

/// 条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrashState {
    /// 正常：原件在回收站里，可恢复。
    #[default]
    Ready,
    /// 删除只做了一半（元数据已写、文件还没挪走，原件仍在原位置）。`restore` 只清理该条目。
    Pending,
    /// 元数据损坏 / 缺失（旧版删除或外部破坏）：只可查看与永久删除，不可自动恢复。
    Damaged,
}

/// 回收站里的一条（给列表 / GUI 用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrashEntry {
    /// 条目 id（等于 `.orditex/trash/` 下的目录名）。
    pub id: String,
    /// 原相对路径（`/` 分隔）；`Damaged` 且无从推断时为空串。
    pub original_path: String,
    /// 原节点标题（manifest 里被删节点的 title；推断不来时取文件名去扩展名）。
    pub title: String,
    /// 删除时间（UTC RFC3339，秒精度）；旧条目推断不出来时为空串。
    pub deleted_at: String,
    /// 原大小（字节；文件夹为子树内所有文件之和）。
    pub bytes: u64,
    /// 可选原因 / 标签。
    pub reason: Option<String>,
    pub kind: TrashKind,
    pub state: TrashState,
    /// 降级说明（为什么是 Pending / Damaged，或副本不见了）；正常条目为 None。
    pub problem: Option<String>,
}

/// 恢复选项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreOptions {
    /// 目标已存在时：false（默认）拒绝并返回 `Conflict(7)`；true 自动取不冲突的新名字。
    pub as_new_name: bool,
}

impl RestoreOptions {
    /// 默认：原路径恢复，冲突则拒绝。
    pub fn keep_path() -> Self {
        Self { as_new_name: false }
    }
    /// 冲突时自动换名（`第一章-2.md`）。
    pub fn renamed() -> Self {
        Self { as_new_name: true }
    }
}

/// 一次回收站恢复的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrashRestoreReport {
    pub id: String,
    /// 实际恢复到（或确认仍在）的相对路径。
    pub path: String,
    /// 条目记录的原相对路径。
    pub original_path: String,
    pub title: String,
    /// 是否因为冲突改了名（`as_new_name`）。
    pub renamed: bool,
    /// 是否真的搬了文件。false 表示删除当时没完成、原件一直在原处，只清理了半成品条目。
    pub applied: bool,
    /// 是否重新登记进了 manifest。
    pub manifest_registered: bool,
    pub bytes: u64,
}

/// 清空回收站的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct EmptyReport {
    /// 清掉的条目目录数。
    pub removed: usize,
    /// 释放的字节数（按可识别条目的原大小累计）。
    pub bytes: u64,
}

/// 条目元数据（`<id>/meta.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TrashMeta {
    version: u32,
    id: String,
    original_path: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    deleted_at: String,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    kind: TrashKind,
    /// 原节点在父 children 里的位置（0 起），恢复时尽量放回原位。
    #[serde(default)]
    order: Option<usize>,
    /// 被删节点的 manifest 快照（标题 / 标签 / 状态 / 收藏 / 字数 / 子树）。
    #[serde(default)]
    node: Option<ManifestNode>,
    #[serde(default)]
    state: MetaState,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum MetaState {
    #[default]
    Ready,
    Pending,
}

/// 扫描一个条目目录的结果：对外条目 + （可解析时的）原始元数据。
struct Scanned {
    entry: TrashEntry,
    meta: Option<TrashMeta>,
}

/// 回收站存储：直接面向工程根目录，不要求先打开 manifest（列表 / 清空不需要）。
#[derive(Debug, Clone)]
pub struct TrashStore {
    root: PathBuf,
}

impl TrashStore {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self { root: project_root.as_ref().to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/.orditex/trash`
    pub fn trash_dir(&self) -> PathBuf {
        self.root.join(".orditex").join("trash")
    }

    /// 条目目录 `<root>/.orditex/trash/<id>`
    fn entry_dir(&self, id: &str) -> PathBuf {
        self.trash_dir().join(id)
    }

    /// 条目的原件路径 `<root>/.orditex/trash/<id>/payload/<original_path>`。
    pub fn payload_path(&self, id: &str, original_path: &str) -> Result<PathBuf> {
        check_id(id)?;
        let base = self.entry_dir(id).join(TRASH_PAYLOAD_DIR);
        join_rel(&base, original_path)
    }

    fn payload_in(&self, dir: &Path, original_path: &str) -> PathBuf {
        dir.join(TRASH_PAYLOAD_DIR)
            .join(original_path.replace('/', std::path::MAIN_SEPARATOR_STR))
    }

    fn abs_of(&self, rel: &str) -> PathBuf {
        self.root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
    }

    // ------------------------------------------------------------ 查询

    /// 列出回收站条目（新删的在前）。回收站目录不存在 → 空列表，不报错。
    pub fn list(&self) -> Result<Vec<TrashEntry>> {
        let dir = self.trash_dir();
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let rd = std::fs::read_dir(&dir).map_err(|e| io_error(&dir, e))?;
        let mut out = Vec::new();
        for ent in rd.flatten() {
            let path = ent.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if !valid_id(name) {
                continue;
            }
            if let Some(sc) = self.scan_entry(name, &path) {
                out.push(sc.entry);
            }
        }
        out.sort_by(|a, b| {
            b.deleted_at
                .cmp(&a.deleted_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(out)
    }

    /// 按 id 查一条；id 不存在返回 `Ok(None)`，id 非法返回 `OutOfRange(8)`。
    pub fn get(&self, id: &str) -> Result<Option<TrashEntry>> {
        check_id(id)?;
        let dir = self.entry_dir(id);
        if !dir.is_dir() {
            return Ok(None);
        }
        Ok(self.scan_entry(id, &dir).map(|s| s.entry))
    }

    /// 扫描一个条目目录，容错解析。
    fn scan_entry(&self, id: &str, dir: &Path) -> Option<Scanned> {
        let meta_path = dir.join(TRASH_META_FILE);
        let mut meta_problem: Option<String> = None;
        let mut meta: Option<TrashMeta> = None;
        if meta_path.is_file() {
            match std::fs::read(&meta_path) {
                Ok(bytes) => match serde_json::from_slice::<TrashMeta>(&bytes) {
                    Ok(m) if m.version == META_VERSION && valid_original(&m.original_path) => meta = Some(m),
                    Ok(_) => meta_problem = Some("meta.json 版本不认识或原路径非法".to_string()),
                    Err(_) => meta_problem = Some("meta.json 解析失败（内容损坏或被截断）".to_string()),
                },
                Err(_) => meta_problem = Some("meta.json 读不出来".to_string()),
            }
        }
        if let Some(m) = meta {
            let original = m.original_path.clone();
            let payload = self.payload_in(dir, &original);
            let orig_abs = self.abs_of(&original);
            let title = if m.title.is_empty() { title_of(&original) } else { m.title.clone() };
            let base = TrashEntry {
                id: id.to_string(),
                original_path: original.clone(),
                title,
                deleted_at: m.deleted_at.clone(),
                bytes: m.bytes,
                reason: m.reason.clone(),
                kind: m.kind,
                state: TrashState::Ready,
                problem: None,
            };
            if m.state == MetaState::Pending && !payload.exists() {
                if orig_abs.exists() {
                    // 删除没做成：原件一直在原位置
                    return Some(Scanned {
                        entry: TrashEntry {
                            state: TrashState::Pending,
                            problem: Some("删除未完成：原件仍在原位置".to_string()),
                            ..base
                        },
                        meta: Some(m),
                    });
                }
                return Some(Scanned {
                    entry: TrashEntry {
                        state: TrashState::Damaged,
                        problem: Some("删除中断：回收站和原位置都找不到文件".to_string()),
                        ..base
                    },
                    meta: Some(m),
                });
            }
            // pending 但 payload 已就位 = 只差最后一步写状态，按正常条目处理
            let problem = if payload.exists() {
                None
            } else {
                Some("回收站里的文件副本不见了".to_string())
            };
            return Some(Scanned { entry: TrashEntry { problem, ..base }, meta: Some(m) });
        }
        let problem = meta_problem.unwrap_or_else(|| "缺少 meta.json（旧版删除或中途中断）".to_string());
        self.salvage(id, dir, problem)
    }

    /// 元数据不可用时的降级展示：只读扫描，不搬任何文件，状态一律 `Damaged`。
    fn salvage(&self, id: &str, dir: &Path, problem: String) -> Option<Scanned> {
        let had_meta = dir.join(TRASH_META_FILE).is_file();
        let has_payload_dir = dir.join(TRASH_PAYLOAD_DIR).is_dir();
        let base = if has_payload_dir { dir.join(TRASH_PAYLOAD_DIR) } else { dir.to_path_buf() };
        let mut tops: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&base) {
            for e in rd.flatten() {
                if !has_payload_dir && e.file_name() == std::ffi::OsStr::new(TRASH_META_FILE) {
                    continue;
                }
                tops.push(e.path());
            }
        }
        tops.sort();
        if tops.is_empty() && !had_meta {
            // 完全空的目录：中断在创建目录之后，不算一条
            return None;
        }
        let mut bytes = 0u64;
        for t in &tops {
            bytes += path_bytes(t);
        }
        let (original, leaf_is_file) = if tops.len() == 1 {
            display_chain(&base, &tops[0])
        } else {
            (String::new(), false)
        };
        let kind = if original.is_empty() {
            TrashKind::Unknown
        } else if leaf_is_file {
            match ext_lower(&original).as_str() {
                "md" | "markdown" | "txt" => TrashKind::Doc,
                _ => TrashKind::External,
            }
        } else {
            TrashKind::Folder
        };
        let title = if original.is_empty() { id.to_string() } else { title_of(&original) };
        let note = format!(
            "{problem}；无法自动恢复，文件在 {}，可手工取回或用 trash.delete 清理",
            dir.display()
        );
        Some(Scanned {
            entry: TrashEntry {
                id: id.to_string(),
                original_path: original,
                title,
                deleted_at: timestamp_from_id(id),
                bytes,
                reason: None,
                kind,
                state: TrashState::Damaged,
                problem: Some(note),
            },
            meta: None,
        })
    }

    // ------------------------------------------------------------ 永久删除

    /// 永久删除单条。`confirmed` 必须显式为 true，否则报错且文件原封不动。
    /// 只删 `.orditex/trash/<id>/` 目录；半成品条目（原件仍在工程里）绝不会碰原件。
    pub fn purge(&self, id: &str, confirmed: bool) -> Result<TrashEntry> {
        if !confirmed {
            return Err(OrditexError::general(format!(
                "永久删除回收站条目 {id} 不可撤销：必须显式确认（confirmed=true；CLI 用 --yes 或 --force）"
            )));
        }
        check_id(id)?;
        let dir = self.entry_dir(id);
        if !dir.is_dir() {
            return Err(OrditexError::not_found(format!("回收站里没有这个条目: {id}")));
        }
        let entry = self.scan_entry(id, &dir).map(|s| s.entry).unwrap_or(TrashEntry {
            id: id.to_string(),
            original_path: String::new(),
            title: id.to_string(),
            deleted_at: String::new(),
            bytes: 0,
            reason: None,
            kind: TrashKind::Unknown,
            state: TrashState::Damaged,
            problem: Some("空条目目录".to_string()),
        });
        remove_dir_all_force(&dir);
        if dir.exists() {
            return Err(OrditexError::general(format!("删不掉回收站条目目录：{}", dir.display())));
        }
        Ok(entry)
    }

    /// 清空回收站。`confirmed` 必须显式为 true，否则报错且文件原封不动。
    /// 回收站目录不存在时返回 `Ok(默认值)`；清空后保留一个空的 `.orditex/trash/`。
    /// 旧版 / 损坏 / 无人认领的目录与杂项文件一并清掉（都在 `.orditex/trash/` 之下）。
    pub fn empty(&self, confirmed: bool) -> Result<EmptyReport> {
        if !confirmed {
            return Err(OrditexError::general(
                "清空回收站不可撤销：必须显式确认（confirmed=true；CLI 用 --yes 或 --force）".to_string(),
            ));
        }
        let dir = self.trash_dir();
        if !dir.exists() {
            return Ok(EmptyReport::default());
        }
        let entries = self.list().unwrap_or_default();
        let bytes: u64 = entries.iter().map(|e| e.bytes).sum();
        let mut removed = 0usize;
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    removed += 1;
                }
            }
        }
        remove_dir_all_force(&dir);
        if dir.exists() {
            return Err(OrditexError::general(format!("清空回收站失败：{} 删不掉", dir.display())));
        }
        ensure_dir(&dir)?;
        Ok(EmptyReport { removed, bytes })
    }

    // ------------------------------------------------------------ 移入回收站（由 Project 调用）

    /// 把工程里的节点移进回收站。步骤：取 manifest 快照 → 写 pending 元数据 → 挪原件
    /// → 状态改 ready → manifest 摘节点 → 清 WAL。任何一步失败都不会先丢原件。
    pub(crate) fn stash(&self, project: &mut Project, rel: &str, reason: Option<&str>) -> Result<TrashEntry> {
        let rel = normalize_rel(rel);
        if rel.is_empty() {
            return Err(OrditexError::general("回收站：缺少要删除的路径"));
        }
        let (node, order) = project
            .trash_node_snapshot(&rel)
            .ok_or_else(|| OrditexError::not_found(format!("manifest 里没有这一项: {rel}")))?;
        if node.meta.archived || crate::project::is_archived_path(&rel) {
            return Err(OrditexError::general(format!(
                "归档区里的文档不进回收站：{rel}（先还原为正文文档再删除）"
            )));
        }
        if node.meta.locked {
            return Err(OrditexError::general(format!("这份文档已锁定，先解锁才能删除：{rel}")));
        }
        let src = join_rel(&self.root, &rel)?;
        if !src.exists() {
            return Err(OrditexError::not_found(format!(
                "文件不在了，无法移入回收站：{}（manifest 里的缺失节点请用工程体检处理）",
                src.display()
            )));
        }
        let md = std::fs::metadata(&src).map_err(|e| io_error(&src, e))?;
        let (bytes, kind) = if md.is_dir() {
            (path_bytes(&src), TrashKind::Folder)
        } else if node.kind == NodeKind::External {
            (md.len(), TrashKind::External)
        } else {
            (md.len(), TrashKind::Doc)
        };
        let now = clock::now();
        let deleted_at = clock::rfc3339(now);
        let id = self.unique_id(now);
        let title = if node.title.is_empty() { title_of(&rel) } else { node.title.clone() };
        let mut snapshot = node.clone();
        snapshot.path = rel.clone();
        snapshot.meta.archived = false;
        let reason = reason.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let pending = TrashMeta {
            version: META_VERSION,
            id: id.clone(),
            original_path: rel.clone(),
            title: title.clone(),
            deleted_at: deleted_at.clone(),
            bytes,
            reason: reason.clone(),
            kind,
            order,
            node: Some(snapshot),
            state: MetaState::Pending,
        };
        let entry_dir = self.entry_dir(&id);
        let meta_path = entry_dir.join(TRASH_META_FILE);
        let payload = self.payload_in(&entry_dir, &rel);

        // 1) 先写元数据（pending）
        ensure_dir(&entry_dir)?;
        let text = meta_text(&pending)?;
        if let Err(e) = write_atomic_str(&meta_path, &text) {
            let _ = std::fs::remove_dir_all(&entry_dir);
            return Err(e);
        }
        // 2) 再挪原件
        if let Some(parent) = payload.parent() {
            if let Err(e) = ensure_dir(parent) {
                let _ = remove_dir_all_force(&entry_dir);
                return Err(e);
            }
        }
        if let Err(e) = move_path(&src, &payload) {
            // move_path 失败时原件仍在原处；把半成品条目清掉
            let _ = remove_dir_all_force(&entry_dir);
            return Err(e);
        }
        // 3) 状态改 ready。写失败不回滚：payload 已就位，读的时候按实际文件判定为 ready。
        let mut ready = pending;
        ready.state = MetaState::Ready;
        if let Ok(t) = meta_text(&ready) {
            let _ = write_atomic_str(&meta_path, &t);
        }
        // 4) manifest 摘节点（内存；调用方 save 落盘）
        project.trash_take_node(&rel);
        // 5) 关联 WAL 清掉（未落盘的编辑日志对新位置没意义）；快照是历史，保留。
        let wal = crate::wal::Wal::new(&self.root);
        let mut docs = Vec::new();
        collect_docs(&node, &mut docs);
        for d in docs {
            let _ = wal.cleanup(&d);
        }
        Ok(TrashEntry {
            id,
            original_path: rel,
            title,
            deleted_at,
            bytes,
            reason,
            kind,
            state: TrashState::Ready,
            problem: None,
        })
    }

    // ------------------------------------------------------------ 恢复（由 Project 调用）

    /// 恢复一条：搬文件回原路径 + manifest 重新登记。冲突 / 缺文件 / 坏条目的语义见各分支。
    pub(crate) fn restore(&self, project: &mut Project, id: &str, opts: &RestoreOptions) -> Result<TrashRestoreReport> {
        check_id(id)?;
        let dir = self.entry_dir(id);
        if !dir.is_dir() {
            return Err(OrditexError::not_found(format!("回收站里没有这个条目: {id}")));
        }
        let scanned = self
            .scan_entry(id, &dir)
            .ok_or_else(|| OrditexError::not_found(format!("回收站里没有这个条目: {id}")))?;
        let entry = scanned.entry;
        match entry.state {
            TrashState::Damaged => {
                return Err(OrditexError::general(format!(
                    "回收站条目 {id} 无法自动恢复：{}",
                    entry.problem.unwrap_or_else(|| "元数据损坏或缺失".to_string())
                )));
            }
            TrashState::Pending => {
                // 删除没做成：原件一直在原位置。只清掉半成品条目，不碰原件。
                remove_dir_all_force(&dir);
                let registered = project.node(&entry.original_path).is_some();
                return Ok(TrashRestoreReport {
                    id: id.to_string(),
                    path: entry.original_path.clone(),
                    original_path: entry.original_path.clone(),
                    title: entry.title.clone(),
                    renamed: false,
                    applied: false,
                    manifest_registered: registered,
                    bytes: entry.bytes,
                });
            }
            TrashState::Ready => {}
        }
        let meta = scanned
            .meta
            .ok_or_else(|| OrditexError::general(format!("回收站条目 {id} 缺少可用元数据")))?;
        let original = entry.original_path.clone();
        let payload = self.payload_in(&dir, &original);
        let original_abs = join_rel(&self.root, &original)?;
        if !payload.exists() {
            if original_abs.exists() {
                return Err(OrditexError::conflict(format!(
                    "回收站条目 {id} 的副本不在了（{}），而原位置 {original} 已被占用；不自动覆盖或合并",
                    payload.display()
                )));
            }
            return Err(OrditexError::not_found(format!(
                "回收站条目 {id} 的文件不在了：{}；原位置 {original} 也没有",
                payload.display()
            )));
        }
        let (dest_rel, renamed) = if opts.as_new_name && original_abs.exists() {
            (self.unique_restore_rel(&original)?, true)
        } else {
            (original.clone(), false)
        };
        let dest = join_rel(&self.root, &dest_rel)?;
        if dest.exists() {
            return Err(OrditexError::conflict(format!(
                "恢复目标已存在，拒绝覆盖：{dest_rel}（回收站条目 {id} 仍在；可加 --as-new-name 换名恢复）"
            )));
        }
        if let Some(parent) = dest.parent() {
            ensure_dir(parent)?;
        }
        move_path(&payload, &dest)?;
        // 条目已搬空：删掉 meta 等残留
        remove_dir_all_force(&dir);

        // manifest 重新登记
        let mut node = match meta.node.clone() {
            Some(n) => n,
            None => synthesize_node(&self.root, &dest_rel),
        };
        node.path = original.clone();
        rewrite_prefix(&mut node, &original, &dest_rel);
        node.meta.archived = false;
        if node.title.is_empty() {
            node.title = title_of(&dest_rel);
        }
        if node.kind == NodeKind::Doc && node.meta.words == 0 {
            if let Ok(m) = std::fs::metadata(&dest) {
                if m.len() <= crate::project::COUNT_WORDS_LIMIT {
                    if let Ok(bytes) = std::fs::read(&dest) {
                        node.meta.words = crate::util::count_words(&crate::encoding::decode(&bytes).text);
                    }
                }
            }
        }
        project.reinstate_node(node, meta.order);
        Ok(TrashRestoreReport {
            id: id.to_string(),
            path: dest_rel,
            original_path: original,
            title: entry.title,
            renamed,
            applied: true,
            manifest_registered: true,
            bytes: entry.bytes,
        })
    }

    /// 换名恢复的候选：`卷/第一章.md` → `卷/第一章-2.md`、`卷/第一章-3.md` ...
    fn unique_restore_rel(&self, original: &str) -> Result<String> {
        let (dir, name) = match original.rsplit_once('/') {
            Some((d, n)) => (format!("{d}/"), n.to_string()),
            None => (String::new(), original.to_string()),
        };
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (name[..i].to_string(), format!(".{}", &name[i + 1..])),
            _ => (name.clone(), String::new()),
        };
        for n in 2u32..=999 {
            let cand = format!("{dir}{stem}-{n}{ext}");
            if !self.abs_of(&cand).exists() {
                return Ok(cand);
            }
        }
        Err(OrditexError::conflict(format!("{original} 的同名候选都被占用（-2 .. -999），无法换名恢复")))
    }

    fn unique_id(&self, now: std::time::SystemTime) -> String {
        let base = clock::snapshot_id(now);
        let mut cand = base.clone();
        let mut n = 1u32;
        while self.entry_dir(&cand).exists() {
            n += 1;
            cand = format!("{base}-{n}");
        }
        cand
    }
}

// ---------------------------------------------------------------- 小工具

/// 条目 id 只允许 ASCII 字母数字 / `-` / `_`，首字符必须是字母数字。
/// （新版是 `YYYYMMDD-HHMMSS[-n]`；旧版 CLI 留下的目录名带 `T` `Z` 也认得。）
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn check_id(id: &str) -> Result<()> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(OrditexError::out_of_range(format!("回收站条目 id 不合法：{id:?}")))
    }
}

/// 回收站里记录的原路径必须是工程内的普通相对路径（不能指向 `.orditex` 内部）。
fn valid_original(p: &str) -> bool {
    !p.is_empty()
        && normalize_rel(p) == p
        && !p.starts_with('/')
        && !p.starts_with('\\')
        && p != ".orditex"
        && !p.starts_with(".orditex/")
        && join_rel(Path::new("."), p).is_ok()
}

fn meta_text(m: &TrashMeta) -> Result<String> {
    let mut s = serde_json::to_string_pretty(m)
        .map_err(|e| OrditexError::general(format!("回收站元数据序列化失败: {e}")))?;
    s.push('\n');
    Ok(s)
}

fn collect_docs(node: &ManifestNode, out: &mut Vec<String>) {
    if node.kind == NodeKind::Doc {
        out.push(node.path.clone());
    }
    for c in &node.children {
        collect_docs(c, out);
    }
}

fn ext_lower(rel: &str) -> String {
    Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn synthesize_node(root: &Path, rel: &str) -> ManifestNode {
    let ext = ext_lower(rel);
    let kind = if crate::project::DOC_EXTS.contains(&ext.as_str()) {
        NodeKind::Doc
    } else if crate::project::EXTERNAL_EXTS.contains(&ext.as_str()) {
        NodeKind::External
    } else {
        NodeKind::Doc
    };
    let mut meta = NodeMeta::default();
    if kind == NodeKind::Doc {
        let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Ok(m) = std::fs::metadata(&abs) {
            if m.len() <= crate::project::COUNT_WORDS_LIMIT {
                if let Ok(bytes) = std::fs::read(&abs) {
                    meta.words = crate::util::count_words(&crate::encoding::decode(&bytes).text);
                }
            }
        }
    }
    ManifestNode { path: rel.to_string(), title: title_of(rel), kind, meta, children: Vec::new() }
}

fn rewrite_prefix(node: &mut ManifestNode, old: &str, new: &str) {
    if old == new {
        return;
    }
    if let Some(rest) = node.path.strip_prefix(old) {
        if rest.is_empty() || rest.starts_with('/') {
            node.path = format!("{new}{rest}");
        }
    }
    for c in node.children.iter_mut() {
        rewrite_prefix(c, old, new);
    }
}

fn path_bytes(path: &Path) -> u64 {
    let Ok(md) = std::fs::metadata(path) else { return 0 };
    if md.is_file() {
        return md.len();
    }
    let mut sum = 0u64;
    if let Ok(rd) = std::fs::read_dir(path) {
        for e in rd.flatten() {
            sum += path_bytes(&e.path());
        }
    }
    sum
}

/// 降级展示用：沿「每层只有一个子项」往下走到头，返回相对 `base` 的路径 + 末端是否文件。
fn display_chain(base: &Path, first: &Path) -> (String, bool) {
    let mut cur = first.to_path_buf();
    let mut rel = normalize_rel(&cur.strip_prefix(base).unwrap_or(&cur).to_string_lossy());
    loop {
        let Ok(md) = std::fs::metadata(&cur) else { return (rel, false) };
        if md.is_file() {
            return (rel, true);
        }
        let Ok(rd) = std::fs::read_dir(&cur) else { return (rel, false) };
        let kids: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        if kids.len() != 1 {
            return (rel, false);
        }
        cur = kids[0].clone();
        rel = normalize_rel(&cur.strip_prefix(base).unwrap_or(&cur).to_string_lossy());
    }
}

/// 从条目 id 推断删除时间（旧版 / 降级条目展示用）：`YYYYMMDD-HHMMSS...` 或 `YYYYMMDDTHHMMSSZ`。
fn timestamp_from_id(id: &str) -> String {
    let b = id.as_bytes();
    if b.len() >= 15
        && b[..8].iter().all(|c| c.is_ascii_digit())
        && (b[8] == b'-' || b[8] == b'T')
        && b[9..15].iter().all(|c| c.is_ascii_digit())
    {
        return format!(
            "{}-{}-{}T{}:{}:{}Z",
            &id[0..4],
            &id[4..6],
            &id[6..8],
            &id[9..11],
            &id[11..13],
            &id[13..15]
        );
    }
    String::new()
}

/// 搬文件或整个目录：先 rename（同卷原子且快）；跨卷 / 被占时退回复制后删。
/// 复制失败时原件保持不动；删除原件前先去掉只读属性。
fn move_path(src: &Path, dest: &Path) -> Result<()> {
    if !src.exists() {
        return Err(OrditexError::not_found(format!("文件不在了：{}", src.display())));
    }
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    let md = std::fs::symlink_metadata(src).map_err(|e| io_error(src, e))?;
    if md.is_dir() {
        copy_tree(src, dest)?;
        crate::util::clear_readonly(src);
        std::fs::remove_dir_all(src).map_err(|e| io_error(src, e))?;
    } else {
        std::fs::copy(src, dest).map_err(|e| io_error(dest, e))?;
        crate::util::clear_readonly(src);
        std::fs::remove_file(src).map_err(|e| io_error(src, e))?;
    }
    Ok(())
}

fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    ensure_dir(dest)?;
    let rd = std::fs::read_dir(src).map_err(|e| io_error(src, e))?;
    for e in rd {
        let e = e.map_err(|err| io_error(src, err))?;
        let p = e.path();
        let to = dest.join(e.file_name());
        let md = std::fs::symlink_metadata(&p).map_err(|err| io_error(&p, err))?;
        if md.is_dir() {
            copy_tree(&p, &to)?;
        } else {
            std::fs::copy(&p, &to).map_err(|err| io_error(&to, err))?;
        }
    }
    Ok(())
}
