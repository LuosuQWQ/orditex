//! 工程 manifest：`.orditex/project.json` 的读写与磁盘合并（契约 03 §1–§2）。
//!
//! 合并规则（不做静默改）：
//! - 磁盘有、manifest 没有 → **补登记**（`ScanReport::added`），不报错；
//! - manifest 有、磁盘没有 → **保留节点** + `ScanReport::missing` 提示，绝不静默删除；
//! - OneDrive 冲突副本（`xxx (1).md` / `xxx-副本.md`）→ 不登记为普通文档，汇总成一条提示；
//! - `assets/` 是图片资源目录，不登记进侧栏（否则 manifest 会被图片名淹没）。
//! - F-21：顶层 `out/`（成稿默认产物目录）与 `.orditex/compile.json` 里登记的 `artifact_dirs`
//!   是产物目录，整棵不参与扫描登记（既不当文档也不当文件夹节点）；manifest 里已有的旧节点
//!   保留不动，只是不再当成「磁盘缺失」提示。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use orditex_core::layout::{parse_keywords, DocStatus, LAYOUT_VERSION, ManifestNode, NodeKind, NodeMeta, ProjectManifest};
use orditex_core::{OrditexError, Result};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::atomic::{write_atomic, write_atomic_str};
use crate::clock;
use crate::encoding::{self, TextEncoding};
use crate::newline::{self, NewlineStyle};
use crate::onedrive::{self, OneDriveConflict};
use crate::util::{count_words, ensure_dir, is_readonly, join_rel, normalize_rel, read_bytes, readonly_error};

pub const ORDITEX_DIR: &str = ".orditex";
/// 结构真相源：`<root>/.orditex/project.json`。
pub const MANIFEST_FILE: &str = "project.json";
pub const GITIGNORE_FILE: &str = ".gitignore";
/// 归档区（相对工程根）。选型理由见 docs/32 §二：
/// 1) `scan_entries` 本来就不进点开头的目录（`SKIP_DIRS` 含 `.orditex`），
///    归档件不会被 rescan 当成普通文档重新登记；
/// 2) 不会和用户自己写的 `归档/` 目录撞名；
/// 3) `Project::create` 本来就建 `.orditex/`，再加一层就是"新建/保存为工程后自然存在"；
/// 4) `.gitignore` 只忽略 `.orditex/` 的运行期子目录（index/session/locks/wal/…），
///    归档的稿子照旧进版本库 —— 归档是"不再出现在大纲里"，不是"从历史里抹掉"。
pub const ARCHIVE_DIR: &str = ".orditex/archive";
/// 归档区在 manifest 里的显示标题（新工程的默认值）
pub const ARCHIVE_TITLE: &str = "归档";
/// 归档来源记录（原相对路径 / 原顺序）。放在 `.orditex/` 下、不进 manifest：
/// manifest 结构由 `orditex-core` 的磁盘格式契约定义，不为还原单独加字段；
/// 老 manifest 没有新字段照常读。撞名归档（`第一章-2.md`）靠它才能还原回原名。
const ARCHIVE_ORIGINS_FILE: &str = "archive-origins.json";

/// 一次归档还原的结果（F-24）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArchiveRestore {
    /// 还原前在归档区里的相对路径（`.orditex/archive/...`）
    pub from: String,
    /// 还原后的相对路径（原相对路径）
    pub path: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ArchiveOrigins {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, ArchiveOrigin>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ArchiveOrigin {
    original_path: String,
    #[serde(default)]
    order: Option<usize>,
    #[serde(default)]
    archived_at: String,
}

/// 工程内默认 `.gitignore`（契约 03 §7）。
pub const GITIGNORE_LINES: &[&str] = &[
    ".orditex/index/",
    ".orditex/session.json",
    ".orditex/locks/",
    ".orditex/wal/",
    ".orditex/chunks/",
    ".orditex/snapshots/",
];

/// 扫描时跳过的目录名（除 `.orditex` 外都是工具目录；`assets` 是图片资源）。
pub const SKIP_DIRS: &[&str] = &[ORDITEX_DIR, ".git", ".obsidian", ".vscode", "node_modules", "target", "assets"];

/// F-21：成稿 Compile 的默认产物目录（只看工程根下正这一层）。
/// 它和 `.orditex` / `.git` 一样不是源稿区：`out/` 里的 md / docx / 子目录永远不参与扫描登记。
pub const OUT_DIR: &str = "out";
/// F-21：自定义产物目录的登记文件（相对 `.orditex/`，由 `orditex compile --out <工程内目录>` 写）。
/// 存储层只读不写：`artifact_dirs` 里的目录在扫描时整棵跳过。
pub const COMPILE_REGISTRY_FILE: &str = "compile.json";

/// 正文扩展名。
pub const DOC_EXTS: &[&str] = &["md", "markdown", "txt"];
/// 外部资源扩展名（交系统程序打开）。
pub const EXTERNAL_EXTS: &[&str] = &[
    "pdf", "epub", "docx", "doc", "rtf", "odt", "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg",
    "mp3", "m4a", "wav", "flac", "mp4", "mov",
];
/// 打开工程时为**新登记**的文档统计字数的文件大小上限（大文件不读）。
pub const COUNT_WORDS_LIMIT: u64 = 4 << 20;

pub fn orditex_dir(root: &Path) -> PathBuf {
    root.join(ORDITEX_DIR)
}


/// 按旧 manifest 里的顺序重排；旧顺序里没有的（新文件）按路径排在后面。
///
/// Binder 的顺序是用户拖出来的，**必须**以 manifest 为准；早期实现对所有节点
/// `sort_by(path)`，导致每次打开工程都会把用户排序抹平。
fn order_like<T>(items: Vec<T>, old_order: &[String], path_of: impl Fn(&T) -> &str) -> Vec<T> {
    let mut pos: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, p) in old_order.iter().enumerate() {
        pos.entry(p.as_str()).or_insert(i);
    }
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by_key(|&i| {
        let p = path_of(&items[i]);
        match pos.get(p) {
            Some(k) => (*k, String::new()),
            None => (usize::MAX, p.to_string()),
        }
    });
    let mut out: Vec<Option<T>> = items.into_iter().map(Some).collect();
    idx.into_iter().filter_map(|i| out[i].take()).collect()
}

pub fn manifest_path(root: &Path) -> PathBuf {
    orditex_dir(root).join(MANIFEST_FILE)
}

fn ext_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn classify(path: &Path) -> Option<NodeKind> {
    let ext = ext_of(path);
    if DOC_EXTS.contains(&ext.as_str()) {
        Some(NodeKind::Doc)
    } else if EXTERNAL_EXTS.contains(&ext.as_str()) {
        Some(NodeKind::External)
    } else {
        None
    }
}

/// `第一卷/第一章.md` → `第一章`。
pub fn title_of(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

fn parent_of(rel: &str) -> &str {
    match rel.rsplit_once('/') {
        Some((d, _)) => d,
        None => "",
    }
}

/// 打开工程时的一致性报告（全部是**提示**，不是错误）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// 磁盘上存在、manifest 里没有 → 已补登记。
    pub added: Vec<String>,
    /// manifest 里有、磁盘上没有 → 保留节点，仅提示。
    pub missing: Vec<String>,
    /// OneDrive 冲突副本分组。
    pub conflicts: Vec<OneDriveConflict>,
    pub docs: usize,
    pub folders: usize,
    pub externals: usize,
}

impl ScanReport {
    pub fn is_clean(&self) -> bool {
        self.added.is_empty() && self.missing.is_empty() && self.conflicts.is_empty()
    }

    pub fn conflict_count(&self) -> usize {
        self.conflicts.iter().map(|c| c.copies.len()).sum()
    }

    pub fn conflict_summary(&self) -> Option<String> {
        onedrive::summary(&self.conflicts)
    }

    /// 一句人话，直接给 GUI 状态栏 / CLI 用。
    pub fn summary(&self) -> String {
        if self.is_clean() {
            return format!(
                "结构正常：{} 章、{} 个文件夹、{} 个外部资源",
                self.docs, self.folders, self.externals
            );
        }
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!("补登记 {} 个", self.added.len()));
        }
        if !self.missing.is_empty() {
            parts.push(format!("磁盘缺失 {} 个（已保留大纲）", self.missing.len()));
        }
        let conflicts = self.conflict_count();
        if conflicts > 0 {
            parts.push(format!("OneDrive 冲突副本 {conflicts} 个（未登记）"));
        }
        parts.join("；")
    }
}

/// 已解码的正文 + 落盘所需的元信息（编码 / BOM / 换行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocText {
    pub rel: String,
    pub path: PathBuf,
    pub text: String,
    pub encoding: TextEncoding,
    pub had_bom: bool,
    pub newline: NewlineStyle,
    /// 解码时出现过替换字符（原文损坏 / 编码误判）。
    pub had_errors: bool,
}

/// F-22：一次文档元数据修改（`Project::set_meta` 的入参）。
///
/// 每一项 `None` = 不动；要清空就显式给空值：
/// - `synopsis`：`Some("")` 或全空白 → 清空
/// - `status`：`Some(Some(s))` 设置（写规范小写串）；`Some(None)` 清空；`None` 不动
/// - `label`：`Some("")` → 清空（首尾空白去掉）
/// - `keywords`：`Some(vec![])` → 清空；否则规范化（去空白、去重、保序）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetaPatch {
    pub synopsis: Option<String>,
    pub status: Option<Option<DocStatus>>,
    pub label: Option<String>,
    pub keywords: Option<Vec<String>>,
}

impl MetaPatch {
    pub fn new() -> Self {
        Self::default()
    }
    /// 设置摘要；传空串等于清空。
    pub fn synopsis(mut self, text: impl Into<String>) -> Self {
        self.synopsis = Some(text.into());
        self
    }
    /// 设置状态（写规范小写串 draft / revising / final）。
    pub fn status(mut self, s: DocStatus) -> Self {
        self.status = Some(Some(s));
        self
    }
    /// 清空状态。
    pub fn clear_status(mut self) -> Self {
        self.status = Some(None);
        self
    }
    /// 设置卷 / 线标签；传空串等于清空。
    pub fn label(mut self, text: impl Into<String>) -> Self {
        self.label = Some(text.into());
        self
    }
    /// 设置关键词（会规范化）；传空表等于清空。
    pub fn keywords(mut self, list: &[String]) -> Self {
        self.keywords = Some(list.to_vec());
        self
    }
    /// 从一行输入（逗号 / 顿号 / 空格分隔）设置关键词；全空等于清空。
    pub fn keywords_text(mut self, raw: &str) -> Self {
        self.keywords = Some(parse_keywords(raw));
        self
    }
    /// 一项都不改（`set_meta` 会直接返回 `Ok(false)`）。
    pub fn is_empty(&self) -> bool {
        self.synopsis.is_none() && self.status.is_none() && self.label.is_none() && self.keywords.is_none()
    }
}

/// 一个打开的工程：manifest + 磁盘合并结果。
#[derive(Debug, Clone)]
pub struct Project {
    root: PathBuf,
    manifest: ProjectManifest,
    report: ScanReport,
    dirty: bool,
    /// 打开时结构有变化（补登记 / 缺失），`open` 不自动落盘，由调用方 `save`。
    synced: bool,
}

impl Project {
    /// 打开工程目录。`project.json` 不存在时按磁盘扫描生成内存 manifest（不落盘）。
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        if !root.is_dir() {
            return Err(OrditexError::not_found(format!("工程目录不存在: {}", root.display())));
        }
        let root = root.to_path_buf();
        let path = manifest_path(&root);
        let manifest = if path.exists() {
            let bytes = read_bytes(&path)?;
            let text = String::from_utf8(bytes).map_err(|e| {
                OrditexError::general(format!("{} 不是 UTF-8: {e}", path.display()))
            })?;
            let m: ProjectManifest = serde_json::from_str(&text).map_err(|e| {
                OrditexError::general(format!("{} 解析失败（不自动重置，请人工检查）: {e}", path.display()))
            })?;
            if m.version > LAYOUT_VERSION {
                return Err(OrditexError::unsupported(format!(
                    "{} 版本 {} 高于本程序支持的 {}",
                    path.display(),
                    m.version,
                    LAYOUT_VERSION
                )));
            }
            m
        } else {
            let title = root
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "未命名工程".to_string());
            ProjectManifest::new(title, clock::rfc3339(clock::now()))
        };
        // 旧 manifest 可能残留归档节点的 locked=true：记下是否需要自愈落盘（只有这种情况 open 才写盘，干净工程保持字节不变）。
        let legacy_archive_lock = manifest_has_archived_lock(&manifest.roots);
        let mut project = Self {
            root,
            manifest,
            report: ScanReport::default(),
            dirty: false,
            synced: false,
        };
        project.rescan()?;
        if legacy_archive_lock && project.dirty {
            let _ = project.save_if_dirty();
        }
        Ok(project)
    }

    /// 严格打开**已经存在的工程**：manifest 不存在返回 NotFound；损坏/非 UTF-8/版本过高/权限拒绝原样返回错误，
    /// 不把异常伪装成「没有工程」。调用方只有在 `code == NotFound` 时才可走新建流程。
    pub fn open_existing(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        if !root.is_dir() {
            return Err(OrditexError::not_found(format!("工程目录不存在: {}", root.display())));
        }
        let path = manifest_path(root);
        if !path.exists() {
            return Err(OrditexError::not_found(format!("工程清单不存在: {}", path.display())));
        }
        Self::open(root)
    }

    /// 新建工程：建 `.orditex/`、写 `project.json` 与 `.gitignore`。
    /// PROJ-M01：目标目录已有任何 `project.json`（合法/损坏/未来版本）都拒绝新建，绝不覆盖重建。
    pub fn create(root: impl AsRef<Path>, title: &str) -> Result<Self> {
        let root = root.as_ref();
        let existing = manifest_path(root);
        if existing.exists() {
            return Err(OrditexError::conflict(format!(
                "目标已经是工程（已有 {}），拒绝覆盖重建；请用打开工程，若清单损坏请先备份再人工恢复",
                existing.display()
            )));
        }
        ensure_dir(root)?;
        ensure_dir(&orditex_dir(root))?;
        let manifest = ProjectManifest::new(title, clock::rfc3339(clock::now()));
        let mut project = Self {
            root: root.to_path_buf(),
            manifest,
            report: ScanReport::default(),
            dirty: false,
            synced: false,
        };
        project.rescan()?;
        // 归档区"自然存在"：新建工程就有 `.orditex/archive/` 和 manifest 里的归档根节点
        project.ensure_archive()?;
        project.ensure_gitignore()?;
        project.save()?;
        Ok(project)
    }

    /// 打开工程并把补登记结果立即落盘（GUI 启动 / CLI 入口用）。
    /// 返回是否真的写了盘。
    pub fn open_and_sync(root: impl AsRef<Path>) -> Result<(Self, bool)> {
        let mut project = Self::open(root)?;
        let wrote = project.save_if_dirty()?;
        Ok((project, wrote))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &ProjectManifest {
        &self.manifest
    }

    pub fn manifest_mut(&mut self) -> &mut ProjectManifest {
        self.dirty = true;
        &mut self.manifest
    }

    pub fn report(&self) -> &ScanReport {
        &self.report
    }

    // ------------------------------------------------------------ 归档区（docs/32）

    /// 归档区在磁盘上的绝对路径（`<root>/.orditex/archive`）。
    pub fn archive_dir(&self) -> PathBuf {
        orditex_dir(&self.root).join("archive")
    }

    /// 归档区在 manifest 里的相对路径（`.orditex/archive`）。
    pub fn archive_root() -> &'static str {
        ARCHIVE_DIR
    }

    /// 这个相对路径是不是归档区里的东西。
    pub fn is_archived(&self, rel: &str) -> bool {
        is_archived_path(rel)
    }

    /// 节点存在且被用户锁了（docs/32 §四）。
    /// R3 归档新规：归档区/归档文档没有锁定概念——即使旧 manifest 残留 locked=true 也视为未锁。
    pub fn is_locked(&self, rel: &str) -> bool {
        let rel = normalize_rel(rel);
        if is_archived_path(&rel) {
            return false;
        }
        self.node(&rel).map(|n| n.meta.locked && !n.meta.archived).unwrap_or(false)
    }

    /// 归档区里的文档（`/` 分隔的相对路径，升序）。
    pub fn archived_docs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.manifest.roots {
            if is_archive_path(&r.path) {
                collect_all_docs(&r.children, &mut out);
            }
        }
        out.sort();
        out
    }

    /// 建归档区（磁盘 + manifest 节点）。已存在就只补节点。
    /// 返回 manifest 是否被改了（调用方据此决定要不要落盘）。
    pub fn ensure_archive(&mut self) -> Result<bool> {
        let dir = self.archive_dir();
        ensure_dir(&dir)?;
        Ok(self.ensure_archive_node())
    }

    /// 只补 manifest 节点（不碰磁盘）。
    fn ensure_archive_node(&mut self) -> bool {
        if self.manifest.roots.iter().any(|r| is_archive_path(&r.path)) {
            return false;
        }
        self.manifest.roots.push(ManifestNode {
            path: ARCHIVE_DIR.to_string(),
            title: ARCHIVE_TITLE.to_string(),
            kind: NodeKind::Folder,
            meta: NodeMeta::default(),
            children: Vec::new(),
        });
        self.dirty = true;
        true
    }

    /// 归档区自愈：`archived` 标记按路径重算 + 磁盘有目录就补节点。
    fn normalize_archive(&mut self) -> bool {
        let mut changed = normalize_archive_flags(&mut self.manifest.roots);
        changed |= normalize_archive_kinds(&mut self.manifest.roots);
        if !self.manifest.roots.iter().any(|r| is_archive_path(&r.path)) && self.archive_dir().is_dir() {
            changed |= self.ensure_archive_node();
        }
        if changed {
            self.dirty = true;
        }
        changed
    }

    /// 节点在它父节点 children 里的位置（0 起）；找不到返回 None。
    fn child_index_of(&self, rel: &str) -> Option<usize> {
        let parent = parent_of(rel);
        let list: &[ManifestNode] = if parent.is_empty() {
            &self.manifest.roots
        } else {
            &find_node(&self.manifest.roots, parent)?.children
        };
        list.iter().position(|n| n.path == rel)
    }

    /// 归档一份文档：磁盘 `<rel>` → `<root>/.orditex/archive/<rel>`，节点挪进归档区。
    ///
    /// 保留原相对路径，所以：同名文件不打架（两章的 `第一章.md` 各在各的目录里）、
    /// 想还原时能原地放回、manifest 里的 path 就是磁盘真实相对路径。
    /// 返回归档后的新相对路径。`locked` 的文档拒绝归档（docs/32 §四 / 用户 #8）。
    pub fn archive(&mut self, rel: &str) -> Result<String> {
        let rel = normalize_rel(rel);
        if is_archived_path(&rel) {
            return Ok(rel);
        }
        let node = self
            .node(&rel)
            .ok_or_else(|| OrditexError::not_found(format!("manifest 里没有这一项: {rel}")))?
            .clone();
        let is_folder = node.kind == NodeKind::Folder;
        if !matches!(node.kind, NodeKind::Doc | NodeKind::Folder) {
            return Err(OrditexError::general(format!("只有文档或普通文件夹能归档：{rel}")));
        }
        fn subtree_locked(nodes: &[ManifestNode]) -> bool { nodes.iter().any(|n| n.meta.locked || subtree_locked(&n.children)) }
        if node.meta.locked || (is_folder && subtree_locked(&node.children)) {
            return Err(OrditexError::general(format!("已锁定的文档或包含锁定文档的文件夹，先解锁才能归档：{rel}")));
        }
        let src = self.doc_path(&rel)?;
        if !src.exists() {
            return Err(OrditexError::not_found(format!("文件不在了：{}", src.display())));
        }
        let dest_rel = self.unique_archive_rel(&rel, is_folder);
        let dest = self.doc_path(&dest_rel)?;
        // 记下原路径与原顺序：撞名时归档名带 -2 后缀，光靠归档路径推不回原名。
        // 先写 origins 再挪文件：写失败时磁盘和 manifest 都还没动。
        let order = self.child_index_of(&rel);
        let mut origins = load_origins(&self.root);
        origins.version = 1;
        origins.entries.insert(
            dest_rel.clone(),
            ArchiveOrigin {
                original_path: rel.clone(),
                order,
                archived_at: clock::rfc3339(clock::now()),
            },
        );
        save_origins(&self.root, &origins)?;
        let moved_ok = match dest.parent() {
            Some(parent) => ensure_dir(parent).and_then(|_| move_file(&src, &dest)),
            None => move_file(&src, &dest),
        };
        if let Err(e) = moved_ok {
            // 文件没动成：把刚记下的 origins 撤掉，别留假记录
            origins.entries.remove(&dest_rel);
            let _ = save_origins(&self.root, &origins);
            return Err(e);
        }
        // manifest：从原来的父节点摘下来，挂到归档区
        let mut moved = take_node(&mut self.manifest.roots, &rel)
            .ok_or_else(|| OrditexError::general(format!("manifest 里没有这一项: {rel}")))?;
        moved.path = dest_rel.clone();
        moved.meta.archived = true;
        // 归档没有锁定概念：归档动作明确清掉 locked，绝不让归档稿带着锁进归档区。
        moved.meta.locked = false;
        if is_folder {
            // Rebase the whole manifest subtree to the archive path; otherwise rescan would treat archived
            // children as missing original paths and restore would detach them from their folder.
            fn rebase(ns: &mut [ManifestNode], old_prefix: &str, dest_rel: &str) {
                for n in ns.iter_mut() {
                    if let Some(rest) = n.path.strip_prefix(old_prefix) { n.path = format!("{dest_rel}/{rest}"); }
                    n.meta.archived = true;
                    n.meta.locked = false;
                    rebase(&mut n.children, old_prefix, dest_rel);
                }
            }
            let old_prefix = format!("{rel}/");
            rebase(&mut moved.children, &old_prefix, &dest_rel);
        }
        self.ensure_archive_node();
        if let Some(root) = self.manifest.roots.iter_mut().find(|r| is_archive_path(&r.path)) {
            root.children.push(moved);
            root.children.sort_by(|a, b| a.path.cmp(&b.path));
        }
        self.dirty = true;
        Ok(dest_rel)
    }

    /// 归档区里不重名的落点（`章节/第一章.md` → 已有就 `第一章-2.md`）。
    fn unique_archive_rel(&self, rel: &str, is_folder: bool) -> String {
        let dir = self.archive_dir();
        let mut candidate = rel.to_string();
        let mut n = 1u32;
        while dir.join(candidate.replace('/', std::path::MAIN_SEPARATOR_STR)).exists() {
            n += 1;
            candidate = if is_folder {
                format!("{rel}-{n}")
            } else {
                match rel.rsplit_once('.') {
                    Some((stem, ext)) if !stem.is_empty() => format!("{stem}-{n}.{ext}"),
                    _ => format!("{rel}-{n}"),
                }
            };
            if n > 999 {
                break;
            }
        }
        format!("{ARCHIVE_DIR}/{candidate}")
    }

    /// Persist the cached word count of a managed document after its body was saved. Only updates metadata
    /// (no file scan, no body rewrite); marks the manifest dirty when the cached value changed.
    pub fn set_word_count(&mut self, rel: &str, words: u32) -> bool {
        let rel = normalize_rel(rel);
        let Some(node) = find_node_mut(&mut self.manifest.roots, &rel) else { return false; };
        if node.kind != NodeKind::Doc || node.meta.words == words { return false; }
        node.meta.words = words;
        self.dirty = true;
        true
    }

    /// 从磁盘重算并刷新所有已登记正文节点的字数缓存（显式刷新/重开工程时用，不在逐帧路径调用）。
    ///
    /// 只改元数据、不写正文、不建快照；缺失文件与超过计字上限的文件保留原值，表示未知而非零。
    /// 返回字数实际发生变化的节点数；调用方按需 `save_if_dirty()` 落盘清单。
    pub fn refresh_word_counts(&mut self) -> usize {
        let mut all = HashMap::new();
        flatten(&self.manifest.roots, &mut all);
        let mut paths: Vec<String> = all.values()
            .filter(|n| n.kind == NodeKind::Doc)
            .map(|n| n.path.clone())
            .collect();
        paths.sort();
        let mut changed = 0usize;
        for rel in paths {
            let Ok(abs) = self.doc_path(&rel) else { continue };
            let Ok(md) = std::fs::metadata(&abs) else { continue };
            if !md.is_file() || md.len() > COUNT_WORDS_LIMIT { continue; }
            let Ok(bytes) = read_bytes(&abs) else { continue };
            let text = encoding::decode(&bytes).text;
            let words = count_words(&text);
            if self.set_word_count(&rel, words) { changed += 1; }
        }
        changed
    }

    /// 锁 / 解锁一份文档（写进 manifest，重开工程仍然有效）。
    pub fn set_locked(&mut self, rel: &str, locked: bool) -> Result<()> {
        let rel = normalize_rel(rel);
        // 归档根、归档内部任何节点（文档/目录）都禁止锁定/解锁写入；不改 manifest、不置 dirty。
        if is_archived_path(&rel) {
            return Err(OrditexError::general(format!("归档没有锁定状态，不能锁定或解锁：{rel}")));
        }
        let node = find_node_mut(&mut self.manifest.roots, &rel)
            .ok_or_else(|| OrditexError::not_found(format!("manifest 里没有这一项: {rel}")))?;
        if node.meta.archived {
            return Err(OrditexError::general(format!("归档没有锁定状态，不能锁定或解锁：{rel}")));
        }
        if node.meta.locked == locked {
            return Ok(());
        }
        node.meta.locked = locked;
        self.dirty = true;
        Ok(())
    }

    /// 清空归档：删掉归档区里的**文件**、留下空目录和空节点（用户 #7「清空归档」）。
    /// 返回删掉了几份文档。
    pub fn clear_archive(&mut self) -> Result<usize> {
        let docs = self.archived_docs();
        // 先删磁盘（删不掉的保留在 manifest 里，别让用户以为已经没了）
        let mut removed = Vec::new();
        for rel in &docs {
            let path = self.doc_path(rel)?;
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| {
                    OrditexError::new(crate::util::io_error_code(&e), format!("删不掉 {}：{e}", path.display()))
                })?;
            }
            removed.push(rel.clone());
        }
        if let Some(root) = self.manifest.roots.iter_mut().find(|r| is_archive_path(&r.path)) {
            root.children.clear();
        }
        // 归档目录里的空子目录也清掉（保留 archive 本身）
        prune_empty_dirs(&self.archive_dir());
        // origins 记录随归档内容一起作废（残留也无害，清掉更干净）
        let mut origins = load_origins(&self.root);
        if !origins.entries.is_empty() {
            origins.entries.clear();
            let _ = save_origins(&self.root, &origins);
        }
        if !removed.is_empty() {
            self.dirty = true;
        }
        Ok(removed.len())
    }

    /// 删除归档区：整个目录连内容一起删，manifest 里的节点也摘掉（用户 #7「删除」）。
    /// 返回删掉了几份文档。
    pub fn delete_archive(&mut self) -> Result<usize> {
        let count = self.archived_docs().len();
        let dir = self.archive_dir();
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| {
                OrditexError::new(crate::util::io_error_code(&e), format!("删不掉 {}：{e}", dir.display()))
            })?;
        }
        if let Some(i) = self.manifest.roots.iter().position(|r| is_archive_path(&r.path)) {
            self.manifest.roots.remove(i);
            self.dirty = true;
        }
        let _ = crate::atomic::remove_file(&origins_path(&self.root));
        Ok(count)
    }

    // ------------------------------------------------------------ 归档还原（F-24）

    /// 归档文档的原相对路径：优先查 `.orditex/archive-origins.json`，没有记录时按归档区
    /// 保留的目录结构推导（`.orditex/archive/<原相对路径>`）。不是归档区里的文档返回 None。
    pub fn archive_origin(&self, archived_rel: &str) -> Option<String> {
        let rel = normalize_rel(archived_rel);
        if !is_archived_path(&rel) || is_archive_path(&rel) {
            return None;
        }
        let origins = load_origins(&self.root);
        if let Some(o) = origins.entries.get(&rel) {
            let orig = normalize_rel(&o.original_path);
            if valid_archive_original(&orig) {
                return Some(orig);
            }
        }
        derived_archive_original(&rel)
    }

    /// 归档文档拖出还原到**指定目录**（`None` 或 `Some("")` = 工程根；其它为工程内普通目录相对路径）。
    ///
    /// 与右键「还原到原位置」分开：保留归档区里的实际文件名，移动到目标文件夹并追加到 manifest 对应父节点末尾；
    /// `archived=false / locked=false`，清掉 origins 里这条记录并收掉归档里的空目录。目标已存在同名（磁盘或 manifest）
    /// 时返回 Conflict，磁盘、归档、origins、manifest 全部保持原样。成功后 `self.dirty = true`，调用方保存。
    pub fn restore_archived_to(&mut self, archived_rel: &str, dest_dir_rel: Option<&str>) -> Result<ArchiveRestore> {
        let rel = normalize_rel(archived_rel);
        if is_archive_path(&rel) {
            return Err(OrditexError::general("归档区本身不是文档，不能还原"));
        }
        if !is_archived_path(&rel) {
            return Err(OrditexError::general(format!(
                "这份文档不在归档区里：{rel}（归档文档的路径形如 {ARCHIVE_DIR}/...）"
            )));
        }
        let node = self
            .node(&rel)
            .cloned()
            .ok_or_else(|| OrditexError::not_found(format!("manifest 里没有这一项: {rel}")))?;
        if !matches!(node.kind, NodeKind::Doc | NodeKind::Folder) {
            return Err(OrditexError::general(format!("只有文档或普通文件夹能还原：{rel}")));
        }
        let dest_dir: Option<String> = match dest_dir_rel {
            None => None,
            Some(d) => {
                let d = normalize_rel(d);
                if d.is_empty() {
                    None
                } else {
                    if is_archived_path(&d) {
                        return Err(OrditexError::general(format!("不能把归档文档还原进归档区：{d}")));
                    }
                    let tn = self.node(&d).ok_or_else(|| OrditexError::not_found(format!("目标文件夹不在工程清单里：{d}")))?;
                    if tn.kind != NodeKind::Folder || tn.meta.archived {
                        return Err(OrditexError::general(format!("还原目标不是普通文件夹：{d}")));
                    }
                    Some(d)
                }
            }
        };
        let fname = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_string();
        if fname.is_empty() {
            return Err(OrditexError::general(format!("无法确定归档文件名：{rel}")));
        }
        let new_rel = match &dest_dir {
            Some(d) => format!("{d}/{fname}"),
            None => fname,
        };
        let src = self.doc_path(&rel)?;
        let dest = self.doc_path(&new_rel)?;
        if dest.exists() {
            return Err(OrditexError::conflict(format!(
                "目标位置已有同名文件：{new_rel}，拒绝覆盖（归档里的 {rel} 未动）"
            )));
        }
        if self.node(&new_rel).is_some() {
            return Err(OrditexError::conflict(format!("目标位置清单里已有同名节点：{new_rel}，未做任何改动")));
        }
        if !src.exists() {
            return Err(OrditexError::not_found(format!("归档文件不在了：{}", src.display())));
        }
        let backup = self.clone();
        let created_parent = match dest.parent() {
            Some(parent) if !parent.exists() => {
                ensure_dir(parent)?;
                true
            }
            _ => false,
        };
        if let Err(e) = move_file(&src, &dest) {
            if created_parent {
                if let Some(parent) = dest.parent() { let _ = std::fs::remove_dir(parent); }
            }
            return Err(e);
        }
        let Some(mut moved) = take_node(&mut self.manifest.roots, &rel) else {
            let _ = move_file(&dest, &src);
            return Err(OrditexError::general(format!("manifest 里没有这一项: {rel}")));
        };
        moved.path = new_rel.clone();
        moved.meta.archived = false; moved.meta.locked = false;
        fn clear_flags(ns: &mut [ManifestNode], old_prefix: &str, new_prefix: &str) {
            for n in ns.iter_mut() {
                if let Some(rest) = n.path.strip_prefix(old_prefix) { n.path = format!("{new_prefix}/{rest}"); }
                n.meta.archived = false; n.meta.locked = false;
                clear_flags(&mut n.children, old_prefix, new_prefix);
            }
        }
        let old_prefix = format!("{rel}/");
        clear_flags(&mut moved.children, &old_prefix, &new_rel);
        if moved.title.is_empty() {
            moved.title = Path::new(&new_rel).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| new_rel.clone());
        }
        let title = moved.title.clone();
        let placed = match &dest_dir {
            Some(d) => {
                if let Some(list) = children_list_mut(&mut self.manifest.roots, d) {
                    list.push(moved);
                    true
                } else {
                    false
                }
            }
            None => {
                self.manifest.roots.push(moved);
                true
            }
        };
        if !placed {
            *self = backup;
            let _ = move_file(&dest, &src);
            return Err(OrditexError::general("还原目标父节点无效，已回滚"));
        }
        let mut rest = load_origins(&self.root);
        if rest.entries.remove(&rel).is_some() {
            if let Err(e) = save_origins(&self.root, &rest) {
                *self = backup;
                let _ = move_file(&dest, &src);
                return Err(e);
            }
        }
        self.dirty = true;
        prune_empty_dirs(&self.archive_dir());
        Ok(ArchiveRestore { from: rel, path: new_rel, title })
    }
    /// 归档还原（F-24）：把归档区里的文档移回原相对路径，并清掉 manifest 里的 `archived` 标记。
    ///
    /// `archived_rel` 是 manifest 里的归档路径（形如 `.orditex/archive/第一卷/第一章.md`）。
    /// - 目标路径已存在：拒绝，返回 `Conflict(7)`，归档文件与磁盘上已有文件都不动；
    /// - 归档文件不在磁盘上：返回 `NotFound(2)` 并说明原位置情况，manifest 保持原样；
    /// - 成功后节点回到原父节点的原位置（归档时记下的顺序），`self.dirty = true`，
    ///   调用方负责 [`Project::save`]（CLI 已保存；GUI 走自己的保存节奏）。
    pub fn restore_archived(&mut self, archived_rel: &str) -> Result<ArchiveRestore> {
        let rel = normalize_rel(archived_rel);
        if is_archive_path(&rel) {
            return Err(OrditexError::general("归档区本身不是文档，不能还原"));
        }
        if !is_archived_path(&rel) {
            return Err(OrditexError::general(format!(
                "这份文档不在归档区里：{rel}（归档文档的路径形如 {ARCHIVE_DIR}/...）"
            )));
        }
        let node = self
            .node(&rel)
            .cloned()
            .ok_or_else(|| OrditexError::not_found(format!("manifest 里没有这一项: {rel}")))?;
        if !matches!(node.kind, NodeKind::Doc | NodeKind::Folder) {
            return Err(OrditexError::general(format!("只有文档或普通文件夹能还原：{rel}")));
        }
        let origins = load_origins(&self.root);
        let recorded = origins.entries.get(&rel).cloned();
        let original = recorded
            .as_ref()
            .map(|o| normalize_rel(&o.original_path))
            .filter(|p| valid_archive_original(p))
            .or_else(|| derived_archive_original(&rel))
            .ok_or_else(|| {
                OrditexError::general(format!(
                    "无法确定 {rel} 的原相对路径（归档记录损坏或缺失，路径也推不出来）"
                ))
            })?;
        let src = self.doc_path(&rel)?;
        let dest = self.doc_path(&original)?;
        let src_ok = src.exists();
        let dest_ok = dest.exists();
        if dest_ok && !src_ok {
            // 两种情况同时出现：归档文件被手工搬走了，原位置却有东西。不猜、不覆盖、不自动合并。
            return Err(OrditexError::conflict(format!(
                "还原目标已存在：{original}；同时归档文件也不在了：{}。可能文件已被手工搬回原处，未做任何改动，请核对后处理",
                src.display()
            )));
        }
        if dest_ok {
            return Err(OrditexError::conflict(format!(
                "还原目标已存在，拒绝覆盖：{original}（归档里的 {rel} 仍在，未做任何改动）"
            )));
        }
        if !src_ok {
            return Err(OrditexError::not_found(format!(
                "归档文件不在了：{}；原位置 {original} 也没有。文件可能被手工移走，请放回归档区后再还原",
                src.display()
            )));
        }
        if let Some(parent) = dest.parent() {
            ensure_dir(parent)?;
        }
        move_file(&src, &dest)?;
        // 磁盘已还原：manifest 里从归档区摘下来，按记下的原顺序放回原父节点
        let mut moved = take_node(&mut self.manifest.roots, &rel)
            .ok_or_else(|| OrditexError::general(format!("manifest 里没有这一项: {rel}")))?;
        let title = moved.title.clone();
        moved.path = original.clone();
moved.meta.archived = false; moved.meta.locked = false;
        fn clear_restored(ns: &mut [ManifestNode], old_prefix: &str, new_prefix: &str) {
            for n in ns.iter_mut() {
                if let Some(rest) = n.path.strip_prefix(old_prefix) { n.path = format!("{new_prefix}/{rest}"); }
                n.meta.archived = false; n.meta.locked = false;
                clear_restored(&mut n.children, old_prefix, new_prefix);
            }
        }
        let old_prefix = format!("{rel}/");
        clear_restored(&mut moved.children, &old_prefix, &original);
        self.reinstate_node(moved, recorded.as_ref().and_then(|o| o.order));
        if recorded.is_some() {
            let mut rest = load_origins(&self.root);
            if rest.entries.remove(&rel).is_some() {
                let _ = save_origins(&self.root, &rest);
            }
        }
        prune_empty_dirs(&self.archive_dir());
        Ok(ArchiveRestore { from: rel, path: original, title })
    }

    /// 把节点按 `order` 放回它 `path` 所在的父节点下（缺的祖先目录节点补出来）。
    /// 同路径的旧节点（例如删除/归档后 manifest 没来得及保存留下的幽灵）被替换掉。
    /// 只改内存 manifest 并置 dirty，不写盘、不搬文件。
    pub(crate) fn reinstate_node(&mut self, node: ManifestNode, order: Option<usize>) {
        let rel = node.path.clone();
        let _ = take_node(&mut self.manifest.roots, &rel);
        ensure_folder_chain(&mut self.manifest.roots, &rel);
        let parent = parent_of(&rel).to_string();
        if parent.is_empty() {
            let at = order.unwrap_or(self.manifest.roots.len()).min(self.manifest.roots.len());
            self.manifest.roots.insert(at, node);
        } else if let Some(list) = children_list_mut(&mut self.manifest.roots, &parent) {
            let at = order.unwrap_or(list.len()).min(list.len());
            list.insert(at, node);
        } else {
            // 理论上 ensure_folder_chain 已补出父目录；兜底放根上，节点不丢
            self.manifest.roots.push(node);
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------ 回收站（F-24）

    /// 把工程里的一个节点（文档 / 外部资源 / 文件夹）移进回收站：原件挪到
    /// `.orditex/trash/<条目id>/payload/<原相对路径>`，manifest 摘掉该节点，关联 WAL 清掉。
    /// 快照历史保留不动。`locked` 的文档与归档区里的文档拒绝删除（先解锁 / 先还原）。
    /// 成功后 `self.dirty = true`，调用方负责 [`Project::save`]。
    pub fn move_to_trash(&mut self, rel: &str, reason: Option<&str>) -> Result<crate::trash::TrashEntry> {
        let store = crate::trash::TrashStore::new(&self.root);
        store.stash(self, rel, reason)
    }

    /// 从回收站恢复一条：原件搬回原相对路径（父目录自动补），manifest 重新登记原节点
    /// （标题 / 标签等元数据与原来的顺序尽量还原）。默认目标已存在时拒绝（`Conflict(7)`）；
    /// `opts.as_new_name = true` 时自动换一个不冲突的名字（`第一章-2.md`）恢复。
    /// 成功后 `self.dirty = true`，调用方负责 [`Project::save`]。
    pub fn restore_trashed(
        &mut self,
        id: &str,
        opts: &crate::trash::RestoreOptions,
    ) -> Result<crate::trash::TrashRestoreReport> {
        let store = crate::trash::TrashStore::new(&self.root);
        store.restore(self, id, opts)
    }

    /// 回收站内部用：取节点的 manifest 快照 + 它在父 children 里的位置。
    pub(crate) fn trash_node_snapshot(&self, rel: &str) -> Option<(ManifestNode, Option<usize>)> {
        let node = find_node(&self.manifest.roots, rel)?.clone();
        Some((node, self.child_index_of(rel)))
    }

    /// 回收站内部用：从 manifest 摘掉节点（连同子树）。
    pub(crate) fn trash_take_node(&mut self, rel: &str) -> Option<ManifestNode> {
        let taken = take_node(&mut self.manifest.roots, rel);
        if taken.is_some() {
            self.dirty = true;
        }
        taken
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// 重新与磁盘合并（不写盘）。会重置 `report`。
    pub fn rescan(&mut self) -> Result<()> {
        let mut report = ScanReport::default();
        let rules = SkipRules::load(&self.root);
        let entries = scan_entries(&self.root, &rules, &mut report)?;
        let index = build_index(&entries);
        let scanned_roots = build_children("", &index, &self.root, &mut report);

        let mut old: HashMap<String, ManifestNode> = HashMap::new();
        flatten(&self.manifest.roots, &mut old);

        let mut ctx = MergeCtx { old: &old, seen: BTreeSet::new(), report: &mut report };
        let mut roots = merge_tree(scanned_roots, &mut ctx);
        let seen = ctx.seen;

        // manifest 有、磁盘没有：保留 + 提示（只报最上层，子节点跟着父节点算一处）
        let mut missing: Vec<String> = old.keys().filter(|p| !seen.contains(*p)).cloned().collect();
        missing.sort();
        missing.retain(|p| {
            // 归档区整棵子树在磁盘扫描里**看不见**（`.orditex` 不进扫描），
            // 但它既不是"磁盘新增"也不是"磁盘缺失" —— 它是 manifest 显式声明的区域。
            if is_archive_path(p) || is_archived_path(p) {
                return false;
            }
            // F-21：产物目录（顶层 out/ 与 compile.json 登记的 artifact_dirs）不进扫描，
            // 旧 manifest 里被污染的产物节点也一样看不见；但它们是保留的旧数据，
            // 既不是「磁盘新增」也不是「磁盘缺失」，不反复提示用户。
            if rules.is_excluded_node(p) {
                return false;
            }
            let parent = parent_of(p);
            parent.is_empty() || seen.contains(parent)
        });
        report.missing = missing;

        // 整棵根节点都不在磁盘上的，也保留。
        for old_root in &self.manifest.roots {
            if !seen.contains(&old_root.path) && !roots.iter().any(|r| r.path == old_root.path) {
                roots.push(old_root.clone());
            }
        }
        // 以旧 manifest 的顺序为准（用户拖出来的顺序），新节点排后面
        let old_order: Vec<String> = self.manifest.roots.iter().map(|n| n.path.clone()).collect();
        let roots = order_like(roots, &old_order, |n| n.path.as_str());

        let changed = roots != self.manifest.roots;
        self.manifest.roots = roots;
        // 归档区自愈：节点上的 `archived` 标记按"路径是否在归档区里"重算（手工改过
        // manifest 也能修回来）；磁盘上已经有 `.orditex/archive/` 却没有节点的，补一个。
        let archive_changed = self.normalize_archive();
        let changed = changed || archive_changed;
        self.report = report;
        self.synced = !self.report.is_clean();
        if changed || self.synced {
            self.dirty = true;
        }
        Ok(())
    }

    /// Explicit refresh: forget manifest Folder nodes whose directory has disappeared from disk (with their
    /// subtree). Missing individual documents are deliberately retained as visible warnings. Paths containing a
    /// protected open dirty document are kept. Returns number of manifest nodes removed.
    pub fn forget_missing_folders_except(&mut self, protected: &[String]) -> usize {
        fn protected_hit(missing: &str, protected: &[String]) -> bool {
            let prefix = format!("{missing}/");
            protected.iter().any(|p| p == missing || p.starts_with(&prefix))
        }
        fn count(n: &ManifestNode) -> usize { 1 + n.children.iter().map(count).sum::<usize>() }
        fn collect(nodes: &[ManifestNode], root: &std::path::Path, rules: &SkipRules, protected: &[String], out: &mut Vec<String>) {
            for n in nodes {
                if n.kind == NodeKind::Folder && !is_archive_path(&n.path) && !is_archived_path(&n.path) && !rules.is_excluded_node(&n.path)
                    && !root.join(&n.path).is_dir() && !protected_hit(&n.path, protected) {
                    out.push(n.path.clone());
                    continue;
                }
                collect(&n.children, root, rules, protected, out);
            }
        }
        let rules = SkipRules::load(&self.root);
        let mut targets = Vec::new();
        collect(&self.manifest.roots, &self.root, &rules, protected, &mut targets);
        if targets.is_empty() { return 0; }
        fn prune(nodes: &mut Vec<ManifestNode>, targets: &[String], removed: &mut usize) {
            nodes.retain(|n| { if targets.iter().any(|t| t == &n.path) { *removed += count(n); false } else { true } });
            for n in nodes.iter_mut() { prune(&mut n.children, targets, removed); }
        }
        let mut removed = 0;
        prune(&mut self.manifest.roots, &targets, &mut removed);
        self.report.missing.retain(|m| !targets.iter().any(|t| t == m || m.starts_with(&format!("{t}/"))));
        if removed > 0 { self.dirty = true; }
        removed
    }

    /// 原子写 `project.json`（tmp → fsync → rename）。只读时返回 `PermissionDenied(5)`。
    pub fn save(&mut self) -> Result<()> {
        let path = manifest_path(&self.root);
        if path.exists() && is_readonly(&path) {
            return Err(readonly_error(&path));
        }
        ensure_dir(&orditex_dir(&self.root))?;
        let mut text = serde_json::to_string_pretty(&self.manifest)
            .map_err(|e| OrditexError::general(format!("project.json 序列化失败: {e}")))?;
        text.push('\n');
        write_atomic_str(&path, &text)?;
        self.dirty = false;
        Ok(())
    }

    /// Mark manifest as needing persistence after callers reorder nodes through `manifest_mut`.
    pub fn note_manifest_changed(&mut self) { self.dirty = true; }

    pub fn save_if_dirty(&mut self) -> Result<bool> {
        if self.dirty {
            self.save()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// 确保 `.gitignore` 里有契约 03 §7 的六行；返回是否改动。
    pub fn ensure_gitignore(&self) -> Result<bool> {
        let path = self.root.join(GITIGNORE_FILE);
        let existing = if path.exists() {
            String::from_utf8_lossy(&read_bytes(&path)?).into_owned()
        } else {
            String::new()
        };
        let mut out = existing.clone();
        let mut changed = false;
        for line in GITIGNORE_LINES {
            if !existing.lines().any(|l| l.trim() == *line) {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(line);
                out.push('\n');
                changed = true;
            }
        }
        if !changed {
            return Ok(false);
        }
        write_atomic_str(&path, &out)?;
        Ok(true)
    }

    /// 相对路径 → 绝对路径（拒绝 `..` / 绝对路径）。
    pub fn doc_path(&self, rel: &str) -> Result<PathBuf> {
        join_rel(&self.root, rel)
    }

    /// 在 manifest 里查节点（任意层级）。
    pub fn node(&self, rel: &str) -> Option<&ManifestNode> {
        let rel = normalize_rel(rel);
        find_node(&self.manifest.roots, &rel)
    }

    /// 所有已登记的正文路径（`/` 分隔，升序）。
    pub fn docs(&self) -> Vec<String> {
        let mut out = Vec::new();
        collect_docs(&self.manifest.roots, &mut out);
        out.sort();
        out
    }

    /// 读正文：解码 + 报告编码 / BOM / 换行风格。
    pub fn read_doc(&self, rel: &str) -> Result<DocText> {
        let rel = normalize_rel(rel);
        let path = self.doc_path(&rel)?;
        let bytes = read_bytes(&path)?;
        let decoded = encoding::decode(&bytes);
        Ok(DocText {
            newline: newline::detect(&decoded.text).style,
            rel,
            path,
            text: decoded.text,
            encoding: decoded.encoding,
            had_bom: decoded.had_bom,
            had_errors: decoded.had_errors,
        })
    }

    /// 保存正文：**保持原文件编码 / BOM / 换行多数派**，一律原子写。
    ///
    /// 新文件（磁盘上还没有）用 UTF-8 + CRLF（契约 & P3 任务 7）。
    pub fn save_doc(&self, rel: &str, text: &str) -> Result<DocText> {
        let rel = normalize_rel(rel);
        let path = self.doc_path(&rel)?;
        let (encoding, had_bom, newline_style) = if path.exists() {
            if is_readonly(&path) {
                return Err(readonly_error(&path));
            }
            let existing = encoding::decode(&read_bytes(&path)?);
            let style = newline::detect(&existing.text).style;
            (existing.encoding, existing.had_bom, style)
        } else {
            (TextEncoding::Utf8, false, newline::DEFAULT_NEWLINE)
        };
        let text = newline::apply_if_needed(text, newline_style);
        let bytes = encoding::encode(&text, encoding, had_bom)?;
        write_atomic(&path, &bytes)?;
        Ok(DocText {
            rel,
            path,
            text,
            encoding,
            had_bom,
            newline: newline_style,
            had_errors: false,
        })
    }

    /// F-22：改一份**文档**的元数据（摘要 / 状态 / 卷线标签 / 关键词）。
    ///
    /// - 只认工程里登记过的 `NodeKind::Doc`：文件夹、外部资源、不存在的路径都返回错误（不静默丢弃）；
    /// - 只动 `patch` 里给出的项；其余字段（标题 / 字数 / 收藏 / 锁定 / 归档标记）原样保留；
    /// - 返回 `Ok(true)` = 确实有字段变了（置脏）；`Ok(false)` = 值本来就一样（不置脏）；
    /// - 不直接写盘：调用方随后 `save_if_dirty()` / `save()`（和 `set_locked` 同一套路），
    ///   写失败（只读等）由 `save` 返回错误，内存里的修改不会假装已保存。
    pub fn set_meta(&mut self, rel: &str, patch: &MetaPatch) -> Result<bool> {
        let rel = normalize_rel(rel);
        let Some(node) = find_node_mut(&mut self.manifest.roots, &rel) else {
            return Err(OrditexError::not_found(format!("节点不在工程里: {rel}")));
        };
        if node.kind != NodeKind::Doc {
            return Err(OrditexError::general(format!(
                "只有文档能带摘要、状态、标签和关键词：{rel} 不是文档"
            )));
        }
        let before = node.meta.clone();
        if let Some(v) = &patch.synopsis {
            node.meta.set_synopsis(v);
        }
        if let Some(v) = &patch.status {
            match v {
                Some(s) => node.meta.set_doc_status(*s),
                None => node.meta.clear_doc_status(),
            }
        }
        if let Some(v) = &patch.label {
            node.meta.set_label(v);
        }
        if let Some(v) = &patch.keywords {
            node.meta.set_keywords(v);
        }
        let changed = node.meta != before;
        if changed {
            self.dirty = true;
        }
        Ok(changed)
    }
}

// ---------------------------------------------------------------- 磁盘扫描

#[derive(Debug, Clone)]
struct Entry {
    rel: String,
    kind: NodeKind,
    is_dir: bool,
}

/// 读 `.orditex/compile.json` 的 `artifact_dirs`（F-21），返回规范化后的相对目录列表。
///
/// - 只读不写；文件不存在 / 读不了 / 坏 JSON / 字段类型不对一律当成「没登记」，绝不报错；
/// - 条目必须是工程内的相对目录：绝对路径（`/x`、`C:/x`、UNC）、带 `:` 的、带 `..` / `.` /
///   空段的整条忽略，不做猜测性修正 —— 伪造条目既不能越界跳过工程外路径，也不能让我们
///   跳过别的无关目录；`.orditex` 数据区本来就不参与扫描，也一并忽略；
/// - 输出统一为 `/` 分隔、小写、无首尾 `/`（与 compile 侧 `path_key` 的归一化口径一致）。
pub(crate) fn load_artifact_dirs(root: &Path) -> Vec<String> {
    let path = orditex_dir(root).join(COMPILE_REGISTRY_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(arr) = v.get("artifact_dirs").and_then(|a| a.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in arr {
        let Some(raw) = item.as_str() else { continue };
        if let Some(dir) = parse_artifact_dir(raw) {
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out.sort();
    out
}

/// 单条 `artifact_dirs` → 规范化的相对目录（`/` 分隔、小写、无尾 `/`）。非法条目返回 `None`。
fn parse_artifact_dir(raw: &str) -> Option<String> {
    let mut s = raw.trim().replace('\\', "/");
    // 绝对路径 / UNC（`/x`、`\\server\\share`）/ 盘符（`C:/x`）/ NTFS 流（`a:b`）/ NUL
    if s.is_empty() || s.starts_with('/') || s.contains(':') || s.contains('\0') {
        return None;
    }
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    // 约定写法带尾 `/`；手写漏了尾 `/` 也按目录认。多个尾 `/` 一并去掉。
    let body = s.trim_end_matches('/');
    if body.is_empty() {
        return None;
    }
    for seg in body.split('/') {
        // `..` 越界、`.` / 空段（`a//b`）不规范：整条忽略
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    let dir = body.to_lowercase();
    if dir == ORDITEX_DIR || dir.starts_with(&format!("{ORDITEX_DIR}/")) {
        return None;
    }
    Some(dir)
}

/// F-21：扫描时整棵跳过的产物目录规则。
///
/// - 工程根下的顶层 `out/` 永远跳过（与 `.orditex` / `.git` 同等对待，但只认顶层：
///   `第一卷/out/番外.md`、`outline.md`、`outline/` 都是正常源稿）；
/// - `.orditex/compile.json` 的 `artifact_dirs`（顶层或嵌套，如 `dist/`、`build/out/`）同样整棵跳过。
///
/// 只作用于「扫描登记」：manifest 里已有的旧节点不删、不动（被旧版本产物污染过的工程），
/// 只是不再当成「磁盘缺失」来提示。
#[derive(Debug, Clone, Default)]
struct SkipRules {
    /// 规范化后的产物目录（`/` 分隔、小写、无尾 `/`），来自 compile.json
    artifact_dirs: Vec<String>,
}

impl SkipRules {
    fn load(root: &Path) -> Self {
        Self { artifact_dirs: load_artifact_dirs(root) }
    }

    /// 目录（相对工程根）是否整棵不扫描。`rel` 是 `/` 分隔的相对路径。
    fn skips_dir(&self, rel: &str) -> bool {
        let key = rel.replace('\\', "/").to_lowercase();
        let key = key.trim_matches('/');
        if key.is_empty() {
            return false;
        }
        if key == OUT_DIR {
            return true;
        }
        self.artifact_dirs.iter().any(|d| key == d.as_str())
    }

    /// manifest 里的相对路径是否属于「按约定不扫描的区域」（顶层 `out/` 或某个产物目录的子树）。
    fn is_excluded_node(&self, rel: &str) -> bool {
        let key = rel.replace('\\', "/").to_lowercase();
        let key = key.trim_matches('/');
        if key.is_empty() {
            return false;
        }
        let under = |d: &str| key == d || key.strip_prefix(d).map_or(false, |rest| rest.starts_with('/'));
        if under(OUT_DIR) {
            return true;
        }
        self.artifact_dirs.iter().any(|d| under(d.as_str()))
    }
}

fn scan_entries(root: &Path, rules: &SkipRules, report: &mut ScanReport) -> Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut conflict_paths: Vec<String> = Vec::new();

    let walker = WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().is_dir() {
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                return false;
            }
            // F-21：成稿产物目录（顶层 out/ 与 compile.json 登记的 artifact_dirs）整棵不进扫描：
            // 不登记新文档、不建文件夹节点、不读字数、不计入 report 的 docs/folders/externals。
            if rules.skips_dir(&rel_path(root, e.path())) {
                return false;
            }
        } else if name.starts_with('.') {
            return false;
        }
        true
    });

    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            // 单个不可读项不挡整个工程（权限 / 独占），跳过。
            Err(e) => {
                if e.depth() == 0 {
                    // 根目录读不了多半是**权限**问题：按契约给 5，而不是笼统的 1；
                    // 而且「扫描失败」把因果说反了 —— 是打不开目录，不是扫描算法坏了（LB-04）。
                    let code = e
                        .io_error()
                        .map(crate::util::io_error_code)
                        .unwrap_or(orditex_core::ErrCode::General);
                    return Err(OrditexError::new(
                        code,
                        format!("{}: 打不开这个目录（没有读权限？）：{e}", root.display()),
                    ));
                }
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let rel = rel_path(root, entry.path());
        if rel.is_empty() {
            continue;
        }
        if entry.file_type().is_dir() {
            entries.push(Entry { rel, kind: NodeKind::Folder, is_dir: true });
            report.folders += 1;
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(kind) = classify(entry.path()) else { continue };
        if onedrive::is_conflict(&rel) {
            conflict_paths.push(rel);
            continue;
        }
        match kind {
            NodeKind::Doc => report.docs += 1,
            NodeKind::External => report.externals += 1,
            NodeKind::Folder => {}
        }
        entries.push(Entry { rel, kind, is_dir: false });
    }

    entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    report.conflicts = onedrive::group_conflicts(&conflict_paths);
    Ok(entries)
}

fn rel_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    normalize_rel(&rel.to_string_lossy())
}

fn build_index(entries: &[Entry]) -> BTreeMap<String, Vec<Entry>> {
    let mut index: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for e in entries {
        index.entry(parent_of(&e.rel).to_string()).or_default().push(e.clone());
    }
    index
}

fn build_children(
    dir: &str,
    index: &BTreeMap<String, Vec<Entry>>,
    root: &Path,
    report: &mut ScanReport,
) -> Vec<ManifestNode> {
    let Some(list) = index.get(dir) else { return Vec::new() };
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        if e.is_dir {
            let children = build_children(&e.rel, index, root, report);
            out.push(ManifestNode {
                path: e.rel.clone(),
                title: title_of(&e.rel),
                kind: NodeKind::Folder,
                meta: NodeMeta::default(),
                children,
            });
        } else {
            out.push(ManifestNode {
                path: e.rel.clone(),
                title: title_of(&e.rel),
                kind: e.kind,
                meta: new_doc_meta(root, &e.rel, e.kind),
                children: Vec::new(),
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    let _ = report;
    out
}

fn new_doc_meta(root: &Path, rel: &str, kind: NodeKind) -> NodeMeta {
    let mut meta = NodeMeta::default();
    if kind != NodeKind::Doc {
        return meta;
    }
    let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let Ok(md) = std::fs::metadata(&abs) else { return meta };
    if md.len() > COUNT_WORDS_LIMIT {
        return meta;
    }
    if let Ok(bytes) = std::fs::read(&abs) {
        meta.words = count_words(&encoding::decode(&bytes).text);
    }
    meta
}

// ---------------------------------------------------------------- 合并

fn flatten(nodes: &[ManifestNode], out: &mut HashMap<String, ManifestNode>) {
    for n in nodes {
        out.insert(n.path.clone(), n.clone());
        flatten(&n.children, out);
    }
}

struct MergeCtx<'a> {
    old: &'a HashMap<String, ManifestNode>,
    seen: BTreeSet<String>,
    report: &'a mut ScanReport,
}

fn merge_tree(nodes: Vec<ManifestNode>, ctx: &mut MergeCtx<'_>) -> Vec<ManifestNode> {
    let old = ctx.old;
    let mut out = Vec::with_capacity(nodes.len());
    for mut node in nodes {
        let rel = node.path.clone();
        ctx.seen.insert(rel.clone());
        match old.get(&rel) {
            Some(o) => {
                // 用户改过的展示标题、标签、状态、字数全部保留。
                node.meta = o.meta.clone();
                if !o.title.is_empty() {
                    node.title = o.title.clone();
                }
            }
            None => ctx.report.added.push(rel.clone()),
        }
        if node.is_folder_like() {
            let children = std::mem::take(&mut node.children);
            node.children = merge_tree(children, ctx);
            if let Some(o) = old.get(&rel) {
                let existing: BTreeSet<String> =
                    node.children.iter().map(|c| c.path.clone()).collect();
                for child in &o.children {
                    if !existing.contains(&child.path) {
                        node.children.push(child.clone());
                    }
                }
                let old_child_order: Vec<String> = o.children.iter().map(|c| c.path.clone()).collect();
                node.children = order_like(std::mem::take(&mut node.children), &old_child_order, |c| c.path.as_str());
            }
        }
        out.push(node);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn find_node<'a>(nodes: &'a [ManifestNode], rel: &str) -> Option<&'a ManifestNode> {
    for n in nodes {
        if n.path == rel {
            return Some(n);
        }
        if let Some(found) = find_node(&n.children, rel) {
            return Some(found);
        }
    }
    None
}

fn collect_docs(nodes: &[ManifestNode], out: &mut Vec<String>) {
    for n in nodes {
        // 归档件不参与导出/索引/搜索：它还是这份工程的一部分（随时能翻出来），
        // 但已经不是"正在写的稿子"了（docs/32 §二）。
        if n.kind == NodeKind::Doc && !n.meta.archived {
            out.push(n.path.clone());
        }
        collect_docs(&n.children, out);
    }
}

/// 归档区路径判定（`.orditex/archive` 本身）
pub fn is_archive_path(rel: &str) -> bool {
    normalize_rel(rel) == ARCHIVE_DIR
}

/// 归档区里的东西判定（`.orditex/archive/…`）
pub fn is_archived_path(rel: &str) -> bool {
    let rel = normalize_rel(rel);
    rel == ARCHIVE_DIR || rel.starts_with(&format!("{ARCHIVE_DIR}/"))
}

fn find_node_mut<'a>(nodes: &'a mut Vec<ManifestNode>, rel: &str) -> Option<&'a mut ManifestNode> {
    for n in nodes.iter_mut() {
        if n.path == rel {
            return Some(n);
        }
        if let Some(f) = find_node_mut(&mut n.children, rel) {
            return Some(f);
        }
    }
    None
}

fn take_node(nodes: &mut Vec<ManifestNode>, rel: &str) -> Option<ManifestNode> {
    if let Some(i) = nodes.iter().position(|n| n.path == rel) {
        return Some(nodes.remove(i));
    }
    for n in nodes.iter_mut() {
        if let Some(f) = take_node(&mut n.children, rel) {
            return Some(f);
        }
    }
    None
}

/// 旧 manifest 是否在归档区/归档文档上残留 locked=true（用于 open 时只针对这类自愈落盘）。
fn manifest_has_archived_lock(nodes: &[ManifestNode]) -> bool {
    nodes.iter().any(|n| {
        ((is_archived_path(&n.path) || n.meta.archived) && n.meta.locked) || manifest_has_archived_lock(&n.children)
    })
}

/// 把 `archived` 标记按路径重算（归归档区的置真，其余置假）。
fn normalize_archive_flags(nodes: &mut [ManifestNode]) -> bool {
    let mut changed = false;
    for n in nodes.iter_mut() {
        let want = is_archived_path(&n.path);
        if n.meta.archived != want {
            n.meta.archived = want;
            changed = true;
        }
        // 归档没有锁定概念：旧 manifest 里残留的 locked=true 在加载/规范化时清为 false（置 dirty 待保存）。
        if want && n.meta.locked {
            n.meta.locked = false;
            changed = true;
        }
        changed |= normalize_archive_flags(&mut n.children);
    }
    changed
}

/// 归档区里的空壳节点（`path` 指向归档区、`kind` 却是目录外的普通节点）一律当文件夹。
fn normalize_archive_kinds(nodes: &mut [ManifestNode]) -> bool {
    let mut changed = false;
    for n in nodes.iter_mut() {
        if is_archive_path(&n.path) {
            if n.kind != NodeKind::Folder {
                n.kind = NodeKind::Folder;
                changed = true;
            }
            if n.title.is_empty() {
                n.title = ARCHIVE_TITLE.to_string();
                changed = true;
            }
        }
        changed |= normalize_archive_kinds(&mut n.children);
    }
    changed
}

trait NodeFolderLike {
    fn is_folder_like(&self) -> bool;
}

impl NodeFolderLike for ManifestNode {
    fn is_folder_like(&self) -> bool {
        self.kind == NodeKind::Folder || !self.children.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::remove_dir_all_force;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("project-{tag}-{}", std::process::id()));
        remove_dir_all_force(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed(dir: &Path) {
        std::fs::create_dir_all(dir.join("第一卷")).unwrap();
        std::fs::create_dir_all(dir.join("研究资料")).unwrap();
        std::fs::write(dir.join("第一卷/第一章.md"), "海风很咸。\r\n").unwrap();
        std::fs::write(dir.join("第一卷/第二章.md"), "潮水退了。\r\n").unwrap();
        std::fs::write(dir.join("研究资料/设定.pdf"), b"%PDF-1.4").unwrap();
        // 冲突副本 + 隐藏文件 + 工具目录：都不该登记
        std::fs::write(dir.join("第一卷/第一章 (1).md"), "副本").unwrap();
        std::fs::write(dir.join(".DS_Store"), "").unwrap();
    }

    #[test]
    fn create_registers_disk_files_and_gitignore() {
        let dir = tmpdir("create");
        seed(&dir);
        let p = Project::create(&dir, "我的小说").unwrap();
        assert!(manifest_path(&dir).exists());
        assert!(dir.join(".gitignore").exists());
        let docs = p.docs();
        assert_eq!(docs, vec!["第一卷/第一章.md", "第一卷/第二章.md"]);
        assert_eq!(p.report().folders, 2);
        assert_eq!(p.report().externals, 1);
        assert_eq!(p.report().conflict_count(), 1);
        assert!(p.node("研究资料/设定.pdf").is_some());
        assert!(p.node("第一卷/第一章 (1).md").is_none());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn manifest_roundtrips_and_keeps_user_meta() {
        let dir = tmpdir("roundtrip");
        seed(&dir);
        let mut p = Project::create(&dir, "我的小说").unwrap();
        // 用户改标题 / 标签
        {
            let m = p.manifest_mut();
            let vol = m.roots.iter_mut().find(|n| n.path == "第一卷").unwrap();
            vol.title = "卷一·起风".into();
            vol.children[0].meta.label = Some("进行中".into());
            vol.children[0].meta.status = Some("草稿".into());
        }
        assert!(p.is_dirty());
        p.save().unwrap();
        assert!(!p.is_dirty());

        let mut again = Project::open(&dir).unwrap();
        let vol = again.manifest().roots.iter().find(|n| n.path == "第一卷").unwrap();
        assert_eq!(vol.title, "卷一·起风");
        assert_eq!(vol.children[0].meta.label.as_deref(), Some("进行中"));
        assert!(again.report().added.is_empty(), "重新打开不该再补登记");
        assert!(again.report().missing.is_empty());
        again.save_if_dirty().unwrap();
        remove_dir_all_force(&dir);
    }

    #[test]
    fn adds_new_file_and_reports_missing_without_deleting() {
        let dir = tmpdir("merge");
        seed(&dir);
        let mut p = Project::create(&dir, "我的小说").unwrap();
        p.save().unwrap();

        // 磁盘上新出现一个文件、同时删掉一个已登记的
        std::fs::write(dir.join("第一卷/第三章.md"), "新章").unwrap();
        std::fs::remove_file(dir.join("第一卷/第二章.md")).unwrap();

        let mut p = Project::open(&dir).unwrap();
        assert_eq!(p.report().added, vec!["第一卷/第三章.md"]);
        assert_eq!(p.report().missing, vec!["第一卷/第二章.md"]);
        // 缺失的节点仍在大纲里（不静默删除）
        assert!(p.node("第一卷/第二章.md").is_some());
        assert!(p.docs().contains(&"第一卷/第三章.md".to_string()));
        let summary = p.report().summary();
        assert!(summary.contains("补登记 1 个"), "{summary}");
        assert!(summary.contains("磁盘缺失 1 个"), "{summary}");
        p.save().unwrap();
        remove_dir_all_force(&dir);
    }

    #[test]
    fn read_save_doc_preserves_encoding_and_newline() {
        let dir = tmpdir("save-doc");
        seed(&dir);
        let p = Project::create(&dir, "我的小说").unwrap();

        // CRLF UTF-8：保存后仍是 CRLF
        let doc = p.read_doc("第一卷/第一章.md").unwrap();
        assert_eq!(doc.text, "海风很咸。\r\n");
        assert_eq!(doc.newline, NewlineStyle::Crlf);
        let saved = p.save_doc("第一卷/第一章.md", "海风很咸。\n第二行\n").unwrap();
        assert_eq!(saved.newline, NewlineStyle::Crlf);
        let raw = std::fs::read(dir.join("第一卷/第一章.md")).unwrap();
        assert_eq!(std::str::from_utf8(&raw).unwrap(), "海风很咸。\r\n第二行\r\n");

        // GBK 文件：保存后仍是 GBK，字节可被 GBK 解回
        let gbk = encoding::encode("第一章\r\n", TextEncoding::Gbk, false).unwrap();
        std::fs::write(dir.join("第一卷/第三章.md"), &gbk).unwrap();
        let doc = p.read_doc("第一卷/第三章.md").unwrap();
        assert_eq!(doc.encoding, TextEncoding::Gbk);
        let saved = p.save_doc("第一卷/第三章.md", "第一章\r\n改了一字\r\n").unwrap();
        assert_eq!(saved.encoding, TextEncoding::Gbk);
        let raw = std::fs::read(dir.join("第一卷/第三章.md")).unwrap();
        assert_eq!(encoding::decode(&raw).text, "第一章\r\n改了一字\r\n");

        // 新文件：UTF-8 + CRLF
        let fresh = p.save_doc("第一卷/第四章.md", "新的一章\n").unwrap();
        assert_eq!(fresh.encoding, TextEncoding::Utf8);
        assert_eq!(fresh.newline, NewlineStyle::Crlf);
        let raw = std::fs::read(dir.join("第一卷/第四章.md")).unwrap();
        assert_eq!(std::str::from_utf8(&raw).unwrap(), "新的一章\r\n");
        remove_dir_all_force(&dir);
    }

    #[test]
    fn rejects_path_escape() {
        let dir = tmpdir("escape");
        let p = Project::create(&dir, "x").unwrap();
        assert!(p.doc_path("../evil.md").is_err());
        assert!(p.doc_path("D:/evil.md").is_err());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn readonly_manifest_save_is_permission_denied() {
        let dir = tmpdir("ro-manifest");
        let mut p = Project::create(&dir, "x").unwrap();
        let path = manifest_path(&dir);
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms.clone()).unwrap();
        p.manifest_mut().title = "改标题".into();
        let err = p.save().unwrap_err();
        assert_eq!(err.code, orditex_core::ErrCode::PermissionDenied);
        perms.set_readonly(false);
        std::fs::set_permissions(&path, perms).unwrap();
        remove_dir_all_force(&dir);
    }

    /// PROJ-M01：损坏/未来版本 manifest 必须明确报错，Project::create 绝不把它们当「没有工程」覆盖重建。
    #[test]
    fn corrupt_or_future_manifest_is_never_treated_as_absent_or_overwritten_by_create() {
        let dir = tmpdir("proj-m01");
        let _p = Project::create(&dir, "保真").unwrap();
        let mf = manifest_path(&dir);
        let original_valid = std::fs::read(&mf).unwrap();

        // 1) 非法 JSON：open/open_existing 明确解析错误；create 拒绝且字节不变。
        let corrupt = b"{ this is not json\n\x00";
        std::fs::write(&mf, corrupt).unwrap();
        let e_open = Project::open(&dir).err().expect("损坏 manifest 不能打开成功");
        assert!(e_open.message.contains("解析失败") || e_open.message.contains("UTF-8"), "{e_open}");
        let e_existing = Project::open_existing(&dir).err().expect("严格打开必须报错");
        assert_ne!(e_existing.code, orditex_core::ErrCode::NotFound, "损坏不能伪装成不存在");
        let e_create = Project::create(&dir, "攻击者新标题").err().expect("已有损坏 manifest 时 create 必须拒绝");
        assert_eq!(e_create.code, orditex_core::ErrCode::Conflict, "{e_create}");
        assert_eq!(std::fs::read(&mf).unwrap(), corrupt, "损坏 manifest 原字节完整保留，未被重建覆盖");

        // 2) 非 UTF-8 字节同样保留。
        let bad_utf8 = [0xFFu8, 0xFE, 0x00, 0x80, b'\n'];
        std::fs::write(&mf, &bad_utf8).unwrap();
        assert!(Project::open(&dir).is_err());
        assert!(Project::create(&dir, "x").is_err());
        assert_eq!(std::fs::read(&mf).unwrap(), bad_utf8);

        // 3) 合法 JSON 但未来版本：明确 UnsupportedFormat；create 拒绝且版本/原始字节不变。
        let mut v: serde_json::Value = serde_json::from_slice(&original_valid).unwrap();
        v["version"] = serde_json::json!(999_999u64);
        let future = serde_json::to_vec_pretty(&v).unwrap();
        std::fs::write(&mf, &future).unwrap();
        let e_future = Project::open(&dir).err().expect("未来版本不能打开");
        assert_eq!(e_future.code, orditex_core::ErrCode::UnsupportedFormat, "{e_future}");
        assert!(e_future.message.contains("999999") || e_future.message.contains("高于"));
        let e_future_create = Project::create(&dir, "x").err().expect("未来版本 manifest 时 create 必须拒绝");
        assert_eq!(e_future_create.code, orditex_core::ErrCode::Conflict, "{e_future_create}");
        assert_eq!(std::fs::read(&mf).unwrap(), future, "未来版本 manifest 未被 version:1 覆盖");

        // 4) 真正不存在：open_existing 才是 NotFound；新目录 create 正常。
        let fresh = tmpdir("proj-m01-fresh");
        let e_absent = Project::open_existing(&fresh).err().unwrap();
        assert_eq!(e_absent.code, orditex_core::ErrCode::NotFound, "仅确认不存在才允许新建");
        let created = Project::create(&fresh, "新工程").unwrap();
        assert_eq!(created.manifest().title, "新工程");
        remove_dir_all_force(&fresh);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn io_error_maps_to_orditex_error() {
        let e = crate::util::io_error(Path::new("x"), std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(e.code, orditex_core::ErrCode::NotFound);
    }
}

/// 取某父节点下的 children（可变）。`parent` 为空表示工程根（`roots` 本身）。
fn children_list_mut<'a>(nodes: &'a mut Vec<ManifestNode>, parent: &str) -> Option<&'a mut Vec<ManifestNode>> {
    if parent.is_empty() {
        return Some(nodes);
    }
    if let Some(i) = nodes.iter().position(|n| n.path == parent) {
        return Some(&mut nodes[i].children);
    }
    for n in nodes.iter_mut() {
        if let Some(found) = children_list_mut(&mut n.children, parent) {
            return Some(found);
        }
    }
    None
}

/// 把 `rel` 的所有祖先目录节点补进 manifest（没有才补，已有的不动）。
fn ensure_folder_chain(roots: &mut Vec<ManifestNode>, rel: &str) {
    let parent = parent_of(rel);
    if parent.is_empty() {
        return;
    }
    let mut prefix = String::new();
    for part in parent.split('/') {
        if part.is_empty() {
            continue;
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        if find_node(roots, &prefix).is_some() {
            continue;
        }
        let node = ManifestNode {
            path: prefix.clone(),
            title: part.to_string(),
            kind: NodeKind::Folder,
            meta: NodeMeta::default(),
            children: Vec::new(),
        };
        let up = parent_of(&prefix).to_string();
        if up.is_empty() {
            roots.push(node);
        } else if let Some(list) = children_list_mut(roots, &up) {
            list.push(node);
        } else {
            roots.push(node);
        }
    }
}

fn origins_path(root: &Path) -> PathBuf {
    orditex_dir(root).join(ARCHIVE_ORIGINS_FILE)
}

/// 读归档来源记录。文件不存在 / 损坏都当作空表（老工程、手工删过都照常工作；
/// 没有记录时按归档区保留的路径推导原路径）。
fn load_origins(root: &Path) -> ArchiveOrigins {
    let Ok(bytes) = std::fs::read(origins_path(root)) else {
        return ArchiveOrigins::default();
    };
    serde_json::from_slice::<ArchiveOrigins>(&bytes).unwrap_or_default()
}

fn save_origins(root: &Path, origins: &ArchiveOrigins) -> Result<()> {
    ensure_dir(&orditex_dir(root))?;
    let mut text = serde_json::to_string_pretty(origins)
        .map_err(|e| OrditexError::general(format!("归档来源记录序列化失败: {e}")))?;
    text.push('\n');
    write_atomic_str(&origins_path(root), &text)
}

/// 还原目标路径必须像工程内普通文档的相对路径：非空、规范、不指向 `.orditex` 内部、无越界。
fn valid_archive_original(orig: &str) -> bool {
    !orig.is_empty()
        && normalize_rel(orig) == orig
        && !orig.starts_with('/')
        && !orig.starts_with('\\')
        && orig != ORDITEX_DIR
        && !orig.starts_with(".orditex/")
        && join_rel(Path::new("."), orig).is_ok()
}

/// 没有 origins 记录时的兜底：归档区保留了原相对路径，剥掉前缀即可。
fn derived_archive_original(rel: &str) -> Option<String> {
    let prefix = format!("{ARCHIVE_DIR}/");
    let rest = normalize_rel(rel).strip_prefix(&prefix).map(|s| s.to_string())?;
    if valid_archive_original(&rest) {
        Some(rest)
    } else {
        None
    }
}

/// 归档区里所有文档节点（含子节点）。
fn collect_all_docs(nodes: &[ManifestNode], out: &mut Vec<String>) {
    for n in nodes {
        if n.kind == NodeKind::Doc {
            out.push(n.path.clone());
        }
        collect_all_docs(&n.children, out);
    }
}

/// 移动文件：同盘 rename，跨盘 / 被占时退回 copy + remove。
fn move_file(src: &Path, dest: &Path) -> Result<()> {
    if !src.exists() {
        return Err(OrditexError::not_found(format!("文件不在了：{}", src.display())));
    }
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest).map_err(|e| {
        OrditexError::new(crate::util::io_error_code(&e), format!("移动失败：复制 {} 出错：{e}", src.display()))
    })?;
    crate::util::clear_readonly(src);
    std::fs::remove_file(src).map_err(|e| {
        OrditexError::new(crate::util::io_error_code(&e), format!("移动后删原文件失败 {}：{e}", src.display()))
    })?;
    Ok(())
}

/// 递归删掉空目录（保留 `keep` 本身）。
fn prune_empty_dirs(keep: &Path) {
    let Ok(rd) = std::fs::read_dir(keep) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            prune_empty_dirs(&p);
            let _ = std::fs::remove_dir(&p);
        }
    }
}
