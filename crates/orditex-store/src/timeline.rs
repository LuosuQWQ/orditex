//! Project timeline: immutable content-addressed chunks + logical project manifests.
//!
//! One [`HistoryStore`] owns every project-wide version: automatic revisions, automatic major
//! checkpoints, manual snapshots and restore safety points. A version is a logical manifest
//! listing each managed text document and the immutable blocks it references; unchanged
//! documents and paragraphs therefore cost no extra content bytes between versions.
//!
//! Layout: `.orditex/history/{index.json, versions/<id>.json, objects/<2hex>/<sha256>}`.
//! Transient large-file edit chunks (`ChunkBuffer`) are a different, mutable workload; they
//! reuse the split/compression primitives from [`crate::content`] but never enter this store.
use crate::content::ContentStore;
use crate::{
    atomic::write_atomic,
    util::{ensure_dir, join_rel, normalize_rel},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = orditex_core::Result<T>;

/// Compatibility name: a manifest block reference is a content blob reference.
pub type ChunkRef = crate::content::BlobRef;

/// Default automatic-major window: 5 minutes. A manual snapshot also restarts this window.
pub const DEFAULT_MAJOR_WINDOW_SECS: u64 = 300;
/// Label stored on the protective version created before restoring or before a destructive rollback.
pub const SAFETY_LABEL: &str = "恢复前自动";
/// Default policy for cleaning history.
pub const DEFAULT_MAX_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_KEEP_DAYS: u64 = 30;
pub const DEFAULT_KEEP_RECENT: usize = 24;
const INDEX_FORMAT: u32 = 1;
const MAX_ID_LEN: usize = 24;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DocBlob {
    pub path: String,
    /// Whole-document FNV-1a fingerprint used only for cheap equality; integrity is the blocks' SHA-256.
    pub hash: String,
    pub raw_len: u64,
    pub chunks: Vec<ChunkRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VersionMeta {
    pub id: String,
    pub ts_ms: u64,
    pub manual: bool,
    pub major: bool,
    pub label: Option<String>,
    pub parent: Option<String>,
    pub docs_changed: u32,
    /// Estimated inserted/removed bytes by common prefix/suffix comparison against the parent.
    pub bytes_added: u64,
    pub bytes_removed: u64,
    /// `Some(rel)` marks a per-document compatibility snapshot written through the legacy
    /// `SnapshotStore` API (old history panel, CLI snapshot.*, replace rollback). Its manifest
    /// holds only that document, so it can preview/overwrite that file but is not a whole-project
    /// state and is never used as the base for project captures or project restore.
    /// Absent in older manifests means `None` (project-wide version).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_doc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TimelineIndex {
    pub format: u32,
    pub next: u64,
    pub entries: Vec<VersionMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VersionManifest {
    meta: VersionMeta,
    docs: Vec<DocBlob>,
}

/// Cleanup policy.
///
/// * automatic revisions older than `keep_days` are deleted, but the newest `keep_recent`
///   automatic revisions are always kept regardless of age;
/// * `keep_days == 0` means automatic revisions expire as soon as they fall outside `keep_recent`;
/// * manual/safety versions are never age-pruned and, while `protect_manual` is true, are never
///   deleted by the size cap either;
/// * after age pruning, the oldest removable versions are deleted until `total_bytes <= max_bytes`.
///   `max_bytes == 0` disables the cap. At least one version always survives.
#[derive(Debug, Clone)]
pub struct TimelinePolicy {
    pub max_bytes: u64,
    pub keep_days: u64,
    pub keep_recent: usize,
    pub protect_manual: bool,
}
impl Default for TimelinePolicy {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            keep_days: DEFAULT_KEEP_DAYS,
            keep_recent: DEFAULT_KEEP_RECENT,
            protect_manual: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TimelineUsage {
    pub versions: usize,
    pub manual: usize,
    pub chunks: usize,
    pub object_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PruneTimeline {
    pub removed_versions: usize,
    pub removed_chunks: usize,
    pub freed_bytes: u64,
    pub remaining_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreTimeline {
    pub version: String,
    pub written: Vec<String>,
    pub removed: Vec<String>,
    pub safety_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HistoryStore {
    root: PathBuf,
    content: ContentStore,
}
/// Compatibility name for the first increment; one store now owns history semantics.
pub type TimelineStore = HistoryStore;

fn ioe(p: &Path, e: std::io::Error) -> orditex_core::OrditexError {
    orditex_core::OrditexError::general(format!("{}: {e}", p.display()))
}
fn err(msg: impl Into<String>) -> orditex_core::OrditexError {
    orditex_core::OrditexError::general(msg.into())
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
fn managed_ext(p: &Path) -> bool {
    p.extension()
        .and_then(|x| x.to_str())
        .map(|x| matches!(x.to_ascii_lowercase().as_str(), "md" | "markdown" | "txt"))
        .unwrap_or(false)
}
fn valid_id(id: &str) -> bool {
    // Numeric history ids plus timestamp style document-snapshot ids (`20261214-101500-2`).
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
fn skip_dir(entry: &walkdir::DirEntry) -> bool {
    let n = entry.file_name().to_string_lossy();
    !(entry.file_type().is_dir() && (n.starts_with('.') || n == "target" || n == "node_modules"))
}

impl HistoryStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let content = ContentStore::new(&root);
        Self { root, content }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn dir(&self) -> PathBuf {
        self.root.join(".orditex").join("history")
    }
    fn index_path(&self) -> PathBuf {
        self.dir().join("index.json")
    }
    fn versions_dir(&self) -> PathBuf {
        self.dir().join("versions")
    }
    fn manifest_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(err(format!("timeline: invalid version id {id:?}")));
        }
        Ok(self.versions_dir().join(format!("{id}.json")))
    }
    fn read_index(&self) -> Result<TimelineIndex> {
        let p = self.index_path();
        if !p.exists() {
            return Ok(TimelineIndex {
                format: INDEX_FORMAT,
                next: 1,
                entries: vec![],
            });
        }
        let s = std::fs::read_to_string(&p).map_err(|e| ioe(&p, e))?;
        let mut idx: TimelineIndex =
            serde_json::from_str(&s).map_err(|e| err(format!("timeline index: {e}")))?;
        // Hand-edited or future indexes must never hand out ids that already exist.
        let max_seen = idx
            .entries
            .iter()
            .filter_map(|e| e.id.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        idx.next = idx.next.max(max_seen + 1).max(1);
        Ok(idx)
    }
    fn write_index(&self, idx: &TimelineIndex) -> Result<()> {
        ensure_dir(&self.dir())?;
        let s = serde_json::to_string(idx).map_err(|e| err(format!("timeline index: {e}")))?;
        write_atomic(&self.index_path(), s.as_bytes())
    }
    fn read_manifest(&self, id: &str) -> Result<VersionManifest> {
        let p = self.manifest_path(id)?;
        let s = std::fs::read_to_string(&p).map_err(|e| ioe(&p, e))?;
        serde_json::from_str(&s).map_err(|e| err(format!("timeline manifest {id}: {e}")))
    }

    /// All versions, oldest first.
    pub fn list(&self) -> Result<Vec<VersionMeta>> {
        Ok(self.read_index()?.entries)
    }
    /// Metadata of one version.
    pub fn meta(&self, id: &str) -> Result<VersionMeta> {
        Ok(self.read_manifest(id)?.meta)
    }
    /// Whether a manifest file with this id exists on disk (listed or orphaned).
    pub fn has_version_file(&self, id: &str) -> bool {
        self.manifest_path(id).map(|p| p.exists()).unwrap_or(false)
    }
    /// Raw bytes of a document as of `id`, or `None` when the document was not part of that version.
    pub fn read_doc(&self, id: &str, rel: &str) -> Result<Option<Vec<u8>>> {
        let m = self.read_manifest(id)?;
        let rel = normalize_rel(rel);
        let Some(doc) = m.docs.into_iter().find(|d| d.path == rel) else {
            return Ok(None);
        };
        Ok(Some(self.content.read_joined(&doc.chunks)?))
    }
    fn store_blob(&self, data: &[u8]) -> Result<DocBlob> {
        let chunks = self.content.put(data)?;
        Ok(DocBlob {
            path: String::new(),
            hash: crate::util::fnv1a64(data).to_string(),
            raw_len: data.len() as u64,
            chunks,
        })
    }
    fn scan_docs(&self) -> Result<Vec<DocBlob>> {
        let mut out = Vec::new();
        for ent in walkdir::WalkDir::new(&self.root)
            .into_iter()
            .filter_entry(skip_dir)
            .flatten()
        {
            if !ent.file_type().is_file() || !managed_ext(ent.path()) {
                continue;
            }
            let rel = ent
                .path()
                .strip_prefix(&self.root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel.starts_with(".orditex/") {
                continue;
            }
            let data = std::fs::read(ent.path()).map_err(|e| ioe(ent.path(), e))?;
            let mut b = self.store_blob(&data)?;
            b.path = rel;
            out.push(b);
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Append a logical version. Automatic calls are no-ops when nothing changed; manual snapshots
    /// are always recorded as a new pinned major version, even if the content is unchanged.
    fn append_version(
        &self,
        mut docs: Vec<DocBlob>,
        manual: bool,
        label: Option<String>,
        reason: &str,
        major_window_secs: u64,
        now: u64,
    ) -> Result<VersionMeta> {
        docs.sort_by(|a, b| a.path.cmp(&b.path));
        let mut idx = self.read_index()?;
        let prev = idx.entries.last().cloned();
        let old = self.version_docs(prev.as_ref())?;
        let oldmap: HashMap<&str, &DocBlob> = old.iter().map(|d| (d.path.as_str(), d)).collect();
        let newmap: HashMap<&str, &DocBlob> = docs.iter().map(|d| (d.path.as_str(), d)).collect();
        let mut changed = Vec::new();
        let (mut added, mut removed) = (0u64, 0u64);
        for p in newmap
            .keys()
            .chain(oldmap.keys())
            .copied()
            .collect::<BTreeSet<_>>()
        {
            let a = oldmap.get(p).copied();
            let b = newmap.get(p).copied();
            if a.map(|x| &x.hash) == b.map(|x| &x.hash) {
                continue;
            }
            changed.push(p.to_string());
            if let (Some(a), Some(b)) = (a, b) {
                // Deterministic common prefix/suffix byte delta against the parent version.
                let ab = self.content.read_joined(&a.chunks)?;
                let bb = self.content.read_joined(&b.chunks)?;
                let pre = ab.iter().zip(&bb).take_while(|(x, y)| x == y).count();
                let suf = ab[pre..]
                    .iter()
                    .rev()
                    .zip(bb[pre..].iter().rev())
                    .take_while(|(x, y)| x == y)
                    .count();
                removed += ab.len().saturating_sub(pre + suf) as u64;
                added += bb.len().saturating_sub(pre + suf) as u64;
            } else if let Some(b) = b {
                added += b.raw_len;
            } else if let Some(a) = a {
                removed += a.raw_len;
            }
        }
        if changed.is_empty() && !manual {
            return prev.ok_or_else(|| err("timeline: no documents to capture"));
        }
        let id = format!("{:012}", idx.next);
        idx.next += 1;
        let last_major = idx
            .entries
            .iter()
            .rev()
            .find(|e| e.major)
            .map(|e| e.ts_ms)
            .unwrap_or(0);
        let major = manual
            || last_major == 0
            || now.saturating_sub(last_major) >= major_window_secs.saturating_mul(1000);
        let meta = VersionMeta {
            id: id.clone(),
            ts_ms: now,
            manual,
            major,
            label: label.or_else(|| (!manual).then(|| reason.to_string())),
            parent: prev.map(|p| p.id),
            docs_changed: changed.len() as u32,
            bytes_added: added,
            bytes_removed: removed,
            snapshot_doc: None,
        };
        ensure_dir(&self.versions_dir())?;
        let json = serde_json::to_string(&VersionManifest {
            meta: meta.clone(),
            docs,
        })
        .map_err(|e| err(format!("timeline manifest: {e}")))?;
        // Manifest first, index second: the index is the commit point. A crash in between leaves
        // an unreferenced manifest which the next prune/GC pass can clean up.
        write_atomic(
            &self.versions_dir().join(format!("{id}.json")),
            json.as_bytes(),
        )?;
        idx.entries.push(meta.clone());
        self.write_index(&idx)?;
        Ok(meta)
    }
    fn version_docs(&self, prev: Option<&VersionMeta>) -> Result<Vec<DocBlob>> {
        match prev {
            Some(v) => Ok(self.read_manifest(&v.id)?.docs),
            None => Ok(vec![]),
        }
    }

    /// Append a per-document compatibility snapshot (legacy `SnapshotStore` API) to the same
    /// version index and content store. `explicit_id` comes from the old timestamp scheme;
    /// `ts_ms` is supplied by the caller so old `create_at` behaviour stays deterministic.
    pub fn append_document_snapshot(
        &self,
        rel: &str,
        data: &[u8],
        label: Option<String>,
        manual: bool,
        explicit_id: Option<String>,
        ts_ms: u64,
    ) -> Result<VersionMeta> {
        let rel = normalize_rel(rel);
        if rel.is_empty() {
            return Err(err("timeline: snapshot lacks a document path"));
        }
        if self.dir().exists() && !self.dir().is_dir() {
            return Err(err(format!(
                "{} 不是目录（历史库路径被同名文件占用）",
                self.dir().display()
            )));
        }
        let _ = join_rel(&self.root, &rel)?;
        let mut blob = self.store_blob(data)?;
        blob.path = rel.clone();
        let mut idx = self.read_index()?;
        let id = match explicit_id {
            Some(id) => {
                if !valid_id(&id) {
                    return Err(err(format!("timeline: invalid snapshot id {id:?}")));
                }
                if idx.entries.iter().any(|e| e.id == id)
                    || self.versions_dir().join(format!("{id}.json")).exists()
                {
                    return Err(orditex_core::OrditexError::conflict(format!(
                        "snapshot id already exists: {id}"
                    )));
                }
                id
            }
            None => {
                let id = format!("{:012}", idx.next);
                idx.next += 1;
                id
            }
        };
        let meta = VersionMeta {
            id: id.clone(),
            ts_ms,
            manual,
            major: manual,
            label,
            parent: idx.entries.last().map(|e| e.id.clone()),
            docs_changed: 1,
            bytes_added: data.len() as u64,
            bytes_removed: 0,
            snapshot_doc: Some(rel),
        };
        ensure_dir(&self.versions_dir())?;
        let json = serde_json::to_string(&VersionManifest {
            meta: meta.clone(),
            docs: vec![blob],
        })
        .map_err(|e| err(format!("timeline manifest: {e}")))?;
        write_atomic(
            &self.versions_dir().join(format!("{id}.json")),
            json.as_bytes(),
        )?;
        idx.entries.push(meta.clone());
        self.write_index(&idx)?;
        Ok(meta)
    }

    /// Metadata blob (path, raw length, FNV fingerprint, chunk refs) of one document in a version.
    pub fn doc_blob(&self, id: &str, rel: &str) -> Result<Option<DocBlob>> {
        let m = self.read_manifest(id)?;
        let rel = normalize_rel(rel);
        Ok(m.docs.into_iter().find(|d| d.path == rel))
    }

    /// Managed text documents currently on disk, relative to the project root, sorted.
    pub fn managed_docs(&self) -> Result<Vec<String>> {
        let mut v = self.collect_managed()?;
        v.sort();
        Ok(v)
    }

    /// All snapshots belonging to one document, oldest first.
    ///
    /// Per-file snapshots (`snapshot_doc == Some(rel)`) are included directly. Legacy project-wide
    /// versions are projected onto this file only when its content changed relative to the previous
    /// version (or the version was manual), so unrelated saves by other documents do not clutter it.
    pub fn file_snapshots(&self, rel: &str) -> Result<Vec<VersionMeta>> {
        let rel = normalize_rel(rel);
        let idx = self.read_index()?;
        let mut out = Vec::new();
        let mut last_hash: Option<String> = None;
        for e in idx.entries {
            match e.snapshot_doc.as_deref() {
                Some(d) if d == rel => {
                    let m = self.read_manifest(&e.id)?;
                    if let Some(blob) = m.docs.into_iter().find(|d| d.path == rel) {
                        last_hash = Some(blob.hash);
                    }
                    out.push(e);
                }
                Some(_) => {}
                None => {
                    let m = self.read_manifest(&e.id)?;
                    if let Some(blob) = m.docs.into_iter().find(|d| d.path == rel) {
                        let changed = last_hash.as_deref() != Some(blob.hash.as_str());
                        if changed || e.manual {
                            last_hash = Some(blob.hash);
                            out.push(e);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Create a snapshot for ONE document from the supplied bytes (current editor buffer for manual
    /// snapshots, or bytes just written to disk for automatic captures). Content is stored in the
    /// shared content-addressed chunk pool, so unchanged chunks cost nothing.
    ///
    /// Auto captures return `Ok(None)` when the content hash equals the latest snapshot of this file.
    /// Manual captures are always recorded (minor metadata only; identical chunks are shared).
    /// New snapshots never set the legacy `major` flag.
    pub fn create_file_snapshot(
        &self,
        rel: &str,
        data: &[u8],
        manual: bool,
        label: Option<String>,
    ) -> Result<Option<VersionMeta>> {
        #[cfg(debug_assertions)]
        if std::env::var_os("ORDITEX_TEST_TIMELINE_SNAPSHOT_FAIL").is_some() {
            return Err(err("timeline: injected snapshot failure"));
        }
        let rel = normalize_rel(rel);
        if rel.is_empty() {
            return Err(err("timeline: snapshot lacks a document path"));
        }
        let _ = join_rel(&self.root, &rel)?;
        let hash = crate::util::fnv1a64(data).to_string();
        let mut idx = self.read_index()?;
        let prev_meta = idx.entries.iter().rev().find(|e| e.snapshot_doc.as_deref() == Some(rel.as_str())).cloned();
        let prev_doc = prev_meta.as_ref().and_then(|p| self.doc_blob(&p.id, &rel).ok().flatten());
        if !manual {
            // 常见路径：索引里已经有该文件的最近逐文件快照，直接复用它判断内容是否变化。
            // 旧实现再调 file_snapshots()，会重新读一遍索引并逐个读历史 manifest，纯属每键保存的额外开销。
            if let Some(pm) = prev_meta.as_ref() {
                if let Some(blob) = prev_doc.as_ref() {
                    if blob.hash == hash {
                        return Ok(None);
                    }
                } else if let Some(last) = self.file_snapshots(&rel)?.last() {
                    // prev_meta 存在但 doc_blob 暂不可读时保持旧的保守检查路径。
                    if let Some(blob) = self.doc_blob(&last.id, &rel)? {
                        if blob.hash == hash {
                            return Ok(None);
                        }
                    }
                }
            } else if let Some(last) = self.file_snapshots(&rel)?.last() {
                // 旧工程没有 snapshot_doc 标记时，仍按旧逻辑查找包含该文件的最近版本。
                if let Some(blob) = self.doc_blob(&last.id, &rel)? {
                    if blob.hash == hash {
                        return Ok(None);
                    }
                }
            }
        }
        let (mut added, mut removed) = (0u64, 0u64);
        if let Some(pd) = &prev_doc {
            if pd.hash != hash {
                if let Ok(old) = self.content.read_joined(&pd.chunks) {
                    let pre = old.iter().zip(data).take_while(|(a, b)| a == b).count();
                    let suf = old[pre..].iter().rev().zip(data[pre..].iter().rev()).take_while(|(a, b)| a == b).count();
                    removed = old.len().saturating_sub(pre + suf) as u64;
                    added = data.len().saturating_sub(pre + suf) as u64;
                }
            }
        } else {
            added = data.len() as u64;
        }
        let mut blob = self.store_blob(data)?;
        blob.path = rel.clone();
        let id = format!("{:012}", idx.next);
        idx.next += 1;
        let meta = VersionMeta {
            id: id.clone(),
            ts_ms: now_ms(),
            manual,
            major: false,
            label,
            parent: prev_meta.map(|p| p.id).or_else(|| idx.entries.last().map(|e| e.id.clone())),
            docs_changed: 1,
            bytes_added: added,
            bytes_removed: removed,
            snapshot_doc: Some(rel),
        };
        ensure_dir(&self.versions_dir())?;
        let json = serde_json::to_string(&VersionManifest { meta: meta.clone(), docs: vec![blob] })
            .map_err(|e| err(format!("timeline manifest: {e}")))?;
        write_atomic(&self.versions_dir().join(format!("{id}.json")), json.as_bytes())?;
        idx.entries.push(meta.clone());
        self.write_index(&idx)?;
        Ok(Some(meta))
    }

    /// Restore ONE document from snapshot `id`: writes the historical bytes atomically to `rel`.
    /// If the current file on disk differs, a pinned pre-restore safety snapshot of this file is
    /// recorded first. Other files and project structure are untouched.
    pub fn restore_file(&self, rel: &str, id: &str) -> Result<RestoreTimeline> {
        let rel = normalize_rel(rel);
        let target = self
            .read_doc(id, &rel)?
            .ok_or_else(|| err(format!("timeline: version {id} does not contain {rel}")))?;
        let p = join_rel(&self.root, &rel)?;
        let current = std::fs::read(&p).ok();
        let safety = match current.as_deref() {
            Some(cur) if cur != target.as_slice() => self
                .create_file_snapshot(&rel, cur, true, Some(SAFETY_LABEL.into()))?
                .map(|m| m.id),
            _ => None,
        };
        write_atomic(&p, &target)?;
        Ok(RestoreTimeline {
            version: id.to_string(),
            written: vec![rel],
            removed: Vec::new(),
            safety_version: safety,
        })
    }
    /// Restore snapshot `id` of `rel` as a NEW file beside the original (original file untouched).
    /// `tag` is the localized word used in the generated name, e.g. `快照` / `snapshot`.
    /// Returns `(new_relative_path, absolute_path)`.
    pub fn restore_file_as_new(&self, rel: &str, id: &str, tag: &str) -> Result<(String, PathBuf)> {
        let rel = normalize_rel(rel);
        let data = self
            .read_doc(id, &rel)?
            .ok_or_else(|| err(format!("timeline: version {id} does not contain {rel}")))?;
        let p = join_rel(&self.root, &rel)?;
        let parent = p.parent().unwrap_or(&self.root).to_path_buf();
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("snapshot").to_string();
        let ext = p.extension().and_then(|s| s.to_str()).map(|s| s.to_string());
        let short = id.trim_start_matches('0');
        let short = if short.is_empty() { id } else { short };
        for n in 1..=9999u32 {
            let suffix = if n == 1 { format!("({tag} {short})") } else { format!("({tag} {short} {n})") };
            let name = match &ext {
                Some(e) => format!("{stem} {suffix}.{e}"),
                None => format!("{stem} {suffix}"),
            };
            let cand = parent.join(&name);
            if cand.exists() { continue; }
            write_atomic(&cand, &data)?;
            let new_rel = cand
                .strip_prefix(&self.root)
                .map(|q| q.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            return Ok((new_rel, cand));
        }
        Err(err("timeline: could not find a free snapshot filename"))
    }
    /// Capture the whole project from disk as a pinned, named manual major snapshot.
    pub fn create_major(&self, label: Option<String>) -> Result<VersionMeta> {
        let docs = self.scan_docs()?;
        if docs.is_empty() && self.list()?.is_empty() {
            return Err(err("timeline: no documents to capture"));
        }
        self.append_version(
            docs,
            true,
            label,
            "manual",
            DEFAULT_MAJOR_WINDOW_SECS,
            now_ms(),
        )
    }

    /// Capture one saved document with the default 5-minute automatic-major window.
    pub fn capture_doc(&self, rel: &str) -> Result<Option<VersionMeta>> {
        self.capture_doc_with(rel, DEFAULT_MAJOR_WINDOW_SECS)
    }

    /// Automatic save capture.
    ///
    /// Only the changed file is read; every other document reuses the latest manifest's block
    /// references. Documents that disappeared from disk are dropped from the new logical state
    /// (older versions still retain them). Returns `None` when nothing changed or when the
    /// latest version is still unchanged. When `major_window_secs` has elapsed since the last
    /// major version (manual snapshots count as majors and therefore reset the timer), the
    /// appended revision is promoted to an automatic major.
    pub fn capture_doc_with(
        &self,
        rel: &str,
        major_window_secs: u64,
    ) -> Result<Option<VersionMeta>> {
        let rel = normalize_rel(rel);
        let p = join_rel(&self.root, &rel)?;
        if !p.is_file() || !managed_ext(&p) {
            return Ok(None);
        }
        let idx = self.read_index()?;
        // Per-document compatibility snapshots are not project states: always build on the
        // latest project-wide version (or scan disk when history starts with document snapshots).
        let mut docs = match idx.entries.iter().rev().find(|e| e.snapshot_doc.is_none()) {
            Some(v) => self.read_manifest(&v.id)?.docs,
            None => self.scan_docs()?,
        };
        // Keep the live project state honest when a document was removed/renamed since last save.
        docs.retain(|d| {
            d.path == rel
                || join_rel(&self.root, &d.path)
                    .map(|q| q.is_file())
                    .unwrap_or(false)
        });
        let data = std::fs::read(&p).map_err(|e| ioe(&p, e))?;
        let mut blob = self.store_blob(&data)?;
        blob.path = rel.clone();
        if let Some(d) = docs.iter_mut().find(|d| d.path == rel) {
            *d = blob;
        } else {
            docs.push(blob);
        }
        let parent = idx.entries.last().map(|x| x.id.clone());
        let m = self.append_version(docs, false, None, "auto-save", major_window_secs, now_ms())?;
        Ok((Some(m.id.clone()) != parent).then_some(m))
    }

    /// Accounted bytes: index + all manifests + unique referenced objects. Never counts orphans.
    pub fn usage(&self) -> Result<TimelineUsage> {
        let idx = self.read_index()?;
        let mut hashes = HashSet::new();
        let mut total = std::fs::metadata(self.index_path())
            .map(|m| m.len())
            .unwrap_or(0);
        for e in &idx.entries {
            let p = self.versions_dir().join(format!("{}.json", e.id));
            total += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            for d in self.read_manifest(&e.id)?.docs {
                for c in d.chunks {
                    hashes.insert(c.hash);
                }
            }
        }
        let ob = self.content.object_bytes(&hashes);
        Ok(TimelineUsage {
            versions: idx.entries.len(),
            manual: idx.entries.iter().filter(|e| e.manual).count(),
            chunks: hashes.len(),
            object_bytes: ob,
            total_bytes: total + ob,
        })
    }

    /// Collect content blocks and manifest files not referenced by the index.
    /// Returns `(removed_objects, freed_bytes)`.
    pub fn gc(&self) -> Result<(usize, u64)> {
        let idx = self.read_index()?;
        let mut used = HashSet::new();
        let mut freed = 0u64;
        for e in &idx.entries {
            for d in self.read_manifest(&e.id)?.docs {
                for c in d.chunks {
                    used.insert(c.hash);
                }
            }
        }
        // Remove orphan manifests left by an interrupted append or manual tampering.
        if let Ok(rd) = std::fs::read_dir(self.versions_dir()) {
            let listed: HashSet<&str> = idx.entries.iter().map(|e| e.id.as_str()).collect();
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if let Some(id) = name.strip_suffix(".json") {
                    if valid_id(id) && !listed.contains(id) {
                        freed += ent.metadata().map(|m| m.len()).unwrap_or(0);
                        let _ = std::fs::remove_file(ent.path());
                    }
                }
            }
        }
        let (removed, freed_objects) = self.content.gc(&used)?;
        Ok((removed, freed + freed_objects))
    }

    fn drop_manifest(&self, id: &str) -> Result<u64> {
        let path = self.manifest_path(id)?;
        match std::fs::metadata(&path) {
            Ok(m) => {
                let len = m.len();
                match std::fs::remove_file(&path) {
                    Ok(()) => Ok(len),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
                    Err(e) => Err(ioe(&path, e)),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(ioe(&path, e)),
        }
    }

    /// Apply the cleanup policy described on [`TimelinePolicy`].
    ///
    /// Age pruning always runs first. The size cap then removes the oldest removable versions
    /// (automatic ones, plus unprotected manual ones) one at a time until the accounted total
    /// fits or only one version remains. Byte/chunk counters describe the real accounted
    /// difference measured before and after the operation.
    pub fn prune(&self, policy: &TimelinePolicy) -> Result<PruneTimeline> {
        #[cfg(debug_assertions)]
        if std::env::var_os("ORDITEX_TEST_TIMELINE_PRUNE_FAIL").is_some() {
            return Err(err("timeline: injected prune failure"));
        }
        let before = self.usage()?;
        let mut idx = self.read_index()?;
        let now = now_ms();
        let max_age = policy.keep_days.saturating_mul(86_400_000);
        let autos_total = idx.entries.iter().filter(|e| !e.manual).count();
        let mut autos_seen = 0usize;
        let mut keep: Vec<VersionMeta> = Vec::with_capacity(idx.entries.len());
        for e in &idx.entries {
            if e.manual {
                // Manual snapshots and restore safety points never age out.
                keep.push(e.clone());
                continue;
            }
            autos_seen += 1;
            let newer_autos = autos_total - autos_seen;
            let too_old = policy.keep_days == 0 || now.saturating_sub(e.ts_ms) > max_age;
            if too_old && newer_autos >= policy.keep_recent {
                continue;
            }
            keep.push(e.clone());
        }
        let mut removed_versions = idx.entries.len() - keep.len();
        if removed_versions > 0 {
            // Index first (commit point), then drop the manifests that are no longer listed.
            let dropped: Vec<String> = idx
                .entries
                .iter()
                .filter(|e| keep.iter().all(|k| k.id != e.id))
                .map(|e| e.id.clone())
                .collect();
            idx.entries = keep;
            self.write_index(&idx)?;
            for id in dropped {
                self.drop_manifest(&id)?;
            }
        }
        let mut cur = self.usage()?;
        if policy.max_bytes > 0 && cur.total_bytes > policy.max_bytes {
            loop {
                let mut idx = self.read_index()?;
                if idx.entries.len() <= 1 {
                    break;
                }
                // Oldest removable version: automatic always, manual only when unprotected.
                let pos = idx
                    .entries
                    .iter()
                    .position(|e| !e.manual || !policy.protect_manual);
                let Some(pos) = pos else { break };
                let id = idx.entries[pos].id.clone();
                idx.entries.remove(pos);
                self.write_index(&idx)?;
                self.drop_manifest(&id)?;
                removed_versions += 1;
                cur = self.usage()?;
                if cur.total_bytes <= policy.max_bytes {
                    break;
                }
            }
        }
        let (_, orphan_freed) = self.gc()?;
        let _ = orphan_freed;
        let after = self.usage()?;
        Ok(PruneTimeline {
            removed_versions,
            removed_chunks: before.chunks.saturating_sub(after.chunks),
            freed_bytes: before.total_bytes.saturating_sub(after.total_bytes),
            remaining_bytes: after.total_bytes,
        })
    }

    pub fn docs_at(&self, id: &str) -> Result<Vec<String>> {
        Ok(self
            .read_manifest(id)?
            .docs
            .into_iter()
            .map(|d| d.path)
            .collect())
    }

    /// Delete one version and immediately collect unreachable content blocks.
    pub fn delete_version(&self, id: &str) -> Result<bool> {
        let mut idx = self.read_index()?;
        let before = idx.entries.len();
        idx.entries.retain(|e| e.id != id);
        if idx.entries.len() == before {
            return Ok(false);
        }
        self.write_index(&idx)?;
        self.drop_manifest(id)?;
        let _ = self.gc()?;
        Ok(true)
    }

    /// Historical text of one document for overwriting the current draft. Rejects non-UTF-8
    /// history instead of silently replacing bytes with U+FFFD.
    pub fn overwrite_text(&self, id: &str, rel: &str) -> Result<Option<String>> {
        match self.read_doc(id, rel)? {
            None => Ok(None),
            Some(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|e| err(format!("timeline: {rel} at {id} is not UTF-8 text: {e}"))),
        }
    }

    fn collect_managed(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for ent in walkdir::WalkDir::new(&self.root)
            .into_iter()
            .filter_entry(skip_dir)
            .flatten()
        {
            if !ent.file_type().is_file() || !managed_ext(ent.path()) {
                continue;
            }
            let rel = ent
                .path()
                .strip_prefix(&self.root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !rel.starts_with(".orditex/") {
                out.push(rel);
            }
        }
        Ok(out)
    }

    /// Restore the whole project to `id`.
    ///
    /// Steps: (1) verify and load every target block before touching disk; (2) write a protective
    /// manual snapshot of the current disk state; (3) atomically write target documents;
    /// (4) remove managed text documents absent from the target manifest. If any write in (3)
    /// fails, documents already overwritten are rolled back from the safety version. Extras are
    /// only removed after every target write succeeded, so a failure never loses a file.
    pub fn restore_project(&self, id: &str) -> Result<RestoreTimeline> {
        let manifest = self.read_manifest(id)?;
        if let Some(doc) = manifest.meta.snapshot_doc.as_deref() {
            return Err(err(format!(
                "timeline: version {id} is a single-document snapshot of {doc}, not a project state; use document restore/overwrite instead"
            )));
        }
        let mut target: Vec<(String, Vec<u8>)> = Vec::with_capacity(manifest.docs.len());
        for d in &manifest.docs {
            let p = join_rel(&self.root, &d.path)?;
            let data = self.content.read_joined(&d.chunks).map_err(|e| {
                err(format!(
                    "timeline: version {id} document {} cannot be read: {e}",
                    d.path
                ))
            })?;
            // Stored raw bytes may be any encoding; keep them byte-exact.
            let _ = p;
            target.push((d.path.clone(), data));
        }
        let safety = self.create_major(Some(SAFETY_LABEL.into()))?;
        let safety_docs: Vec<(String, Vec<u8>)> = self
            .read_manifest(&safety.id)?
            .docs
            .iter()
            .map(|d| Ok((d.path.clone(), self.content.read_joined(&d.chunks)?)))
            .collect::<Result<_>>()?;

        let mut written = Vec::new();
        let mut failure: Option<orditex_core::OrditexError> = None;
        for (rel, data) in &target {
            let p = join_rel(&self.root, rel)?;
            match write_atomic(&p, data) {
                Ok(()) => written.push(rel.clone()),
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failure {
            let mut rollback_failures = 0usize;
            for (rel, data) in &safety_docs {
                if let Ok(p) = join_rel(&self.root, rel) {
                    if write_atomic(&p, data).is_err() {
                        rollback_failures += 1;
                    }
                }
            }
            return Err(err(format!(
                "timeline restore failed while writing; rolled back {} document(s), {rollback_failures} rollback failure(s); protective version {} kept; original error: {e}",
                safety_docs.len().saturating_sub(rollback_failures),
                safety.id
            )));
        }
        let wanted: HashSet<&str> = target.iter().map(|(p, _)| p.as_str()).collect();
        let mut removed = Vec::new();
        for rel in self.collect_managed()? {
            if !wanted.contains(rel.as_str()) {
                let p = join_rel(&self.root, &rel)?;
                std::fs::remove_file(&p).map_err(|e| ioe(&p, e))?;
                removed.push(rel);
            }
        }
        // Files created by an older version that no longer exists leave empty directories behind;
        // they are harmless and left alone (never delete user directories).
        Ok(RestoreTimeline {
            version: id.into(),
            written,
            removed,
            safety_version: Some(safety.id),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let base =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/verify/timeline-tests");
        std::fs::create_dir_all(&base).unwrap();
        let d = base.join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn long_text(seed: &str, n: usize) -> String {
        (0..n)
            .map(|i| {
                format!(
                    "{seed}第{i}段。这是一段用来测试内容寻址和去重的小说正文，{}。\n",
                    "春天".repeat(i % 9 + 1)
                )
            })
            .collect()
    }
    /// Append an automatic version with an explicit timestamp (deterministic clock).
    fn auto_at(s: &HistoryStore, now: u64, window: u64) -> VersionMeta {
        let docs = s.scan_docs().unwrap();
        s.append_version(docs, false, None, "auto-save", window, now)
            .unwrap()
    }
    fn manual_at(s: &HistoryStore, now: u64, label: &str) -> VersionMeta {
        let docs = s.scan_docs().unwrap();
        s.append_version(
            docs,
            true,
            Some(label.into()),
            "manual",
            DEFAULT_MAJOR_WINDOW_SECS,
            now,
        )
        .unwrap()
    }

    #[test]
    fn chunked_versions_dedup_unchanged_content_and_restore_exactly() {
        let root = tmp("dedup");
        let text = long_text("", 900);
        std::fs::write(root.join("长篇.md"), &text).unwrap();
        std::fs::write(root.join("大纲.txt"), "旧大纲").unwrap();
        let s = TimelineStore::new(&root);
        let a = s.create_major(Some("手动一".into())).unwrap();
        assert!(a.major && a.manual);
        let ob1 = s.usage().unwrap().object_bytes;
        let chunks1 = s.usage().unwrap().chunks;
        let changed = text.replacen("第300段。", "第300段（改）。", 1);
        std::fs::write(root.join("长篇.md"), &changed).unwrap();
        let b = s.create_major(Some("手动二".into())).unwrap();
        assert!(b.bytes_added > 0 && b.bytes_removed == 0);
        let u = s.usage().unwrap();
        assert!(
            u.chunks <= chunks1 + 3,
            "only changed CDC chunks are added, got {} -> {}",
            chunks1,
            u.chunks
        );
        assert!(u.object_bytes < ob1 * 2);
        assert_eq!(
            String::from_utf8(s.read_doc(&a.id, "长篇.md").unwrap().unwrap()).unwrap(),
            text
        );
        assert_eq!(
            String::from_utf8(s.read_doc(&b.id, "长篇.md").unwrap().unwrap()).unwrap(),
            changed
        );
        std::fs::write(root.join("新增.md"), "误建文件").unwrap();
        let rep = s.restore_project(&a.id).unwrap();
        assert!(rep.written.contains(&"长篇.md".into()));
        assert!(rep.removed.contains(&"新增.md".into()));
        assert!(!root.join("新增.md").exists());
        assert_eq!(std::fs::read_to_string(root.join("长篇.md")).unwrap(), text);
        assert!(rep.safety_version.is_some());
        // The safety version holds the state right before restore, including the extra file.
        let sid = rep.safety_version.unwrap();
        assert_eq!(
            s.read_doc(&sid, "新增.md").unwrap().unwrap(),
            "误建文件".as_bytes()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn autosave_reads_only_the_changed_doc_and_prunes_old_auto_but_keeps_manual() {
        let root = tmp("auto");
        std::fs::write(root.join("a.md"), "A0").unwrap();
        std::fs::write(root.join("b.md"), "B0").unwrap();
        let s = TimelineStore::new(&root);
        let first = s.capture_doc("a.md").unwrap().unwrap();
        assert!(first.parent.is_none());
        assert!(
            s.capture_doc("a.md").unwrap().is_none(),
            "unchanged save must not add a version"
        );
        std::fs::write(root.join("a.md"), "A1").unwrap();
        let second = s.capture_doc("a.md").unwrap().unwrap();
        assert_eq!(second.parent.as_deref(), Some(first.id.as_str()));
        assert_eq!(second.docs_changed, 1);
        let m = s.create_major(Some("保留".into())).unwrap();
        let policy = TimelinePolicy {
            max_bytes: 1024 * 1024,
            keep_days: 0,
            keep_recent: 1,
            protect_manual: true,
        };
        let c = s.prune(&policy).unwrap();
        assert!(c.removed_versions >= 1);
        let list = s.list().unwrap();
        assert!(list.iter().any(|e| e.id == m.id));
        assert!(
            list.iter().any(|e| e.id == second.id),
            "newest automatic revision is always kept"
        );
        assert!(
            list.iter().all(|e| e.id != first.id),
            "old auto revision expired"
        );
        assert_eq!(
            String::from_utf8(s.read_doc(&m.id, "b.md").unwrap().unwrap()).unwrap(),
            "B0"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn manual_snapshot_without_changes_still_creates_a_pinned_major() {
        let root = tmp("manual-nochange");
        std::fs::write(root.join("a.md"), "same").unwrap();
        let s = HistoryStore::new(&root);
        let a = s.create_major(Some("one".into())).unwrap();
        let b = s.create_major(Some("two".into())).unwrap();
        assert_ne!(a.id, b.id);
        assert!(a.major && b.major && b.manual);
        assert_eq!(b.docs_changed, 0);
        assert_eq!(b.parent.as_deref(), Some(a.id.as_str()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_major_window_promotes_and_manual_snapshot_resets_timer() {
        let root = tmp("window");
        std::fs::write(root.join("a.md"), "v0").unwrap();
        let s = HistoryStore::new(&root);
        let t0 = 1_000_000_000u64;
        let a = auto_at(&s, t0, 300);
        assert!(a.major, "first automatic revision is a major checkpoint");
        assert!(!a.manual);
        std::fs::write(root.join("a.md"), "v1").unwrap();
        let r1 = auto_at(&s, t0 + 100_000, 300);
        assert!(!r1.major && !r1.manual && r1.docs_changed == 1);
        std::fs::write(root.join("a.md"), "v2").unwrap();
        let m = manual_at(&s, t0 + 200_000, "手动");
        assert!(m.major && m.manual);
        std::fs::write(root.join("a.md"), "v3").unwrap();
        let r2 = auto_at(&s, t0 + 200_000 + 299_000, 300);
        assert!(!r2.major, "manual snapshot restarted the major window");
        assert_eq!(r2.parent.as_deref(), Some(m.id.as_str()));
        std::fs::write(root.join("a.md"), "v4").unwrap();
        let r3 = auto_at(&s, t0 + 200_000 + 300_000, 300);
        assert!(
            r3.major,
            "window elapsed since manual snapshot -> automatic major"
        );
        // Configurable window: 60 seconds instead of 300.
        std::fs::write(root.join("a.md"), "v5").unwrap();
        let short = auto_at(&s, t0 + 200_000 + 300_000 + 60_000, 60);
        assert!(short.major);
        // Unchanged automatic append is a no-op.
        let docs = s.scan_docs().unwrap();
        let same = s
            .append_version(docs, false, None, "auto-save", 60, t0 + 999_999_999)
            .unwrap();
        assert_eq!(same.id, short.id);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn age_pruning_keeps_recent_autos_and_all_manual_versions() {
        let root = tmp("age");
        std::fs::write(root.join("a.md"), "0").unwrap();
        let s = HistoryStore::new(&root);
        let now = now_ms();
        let day = 86_400_000u64;
        let mut autos = Vec::new();
        for i in 0..6u64 {
            std::fs::write(root.join("a.md"), format!("auto{i}")).unwrap();
            autos.push(auto_at(&s, now - 40 * day + i * 1000, 300));
        }
        let manual_old = manual_at(&s, now - 50 * day, "旧手动");
        let policy = TimelinePolicy {
            max_bytes: 0,
            keep_days: 30,
            keep_recent: 2,
            protect_manual: true,
        };
        let out = s.prune(&policy).unwrap();
        assert_eq!(out.removed_versions, 4);
        let list = s.list().unwrap();
        for (i, a) in autos.iter().enumerate() {
            assert_eq!(
                list.iter().any(|e| e.id == a.id),
                i >= 4,
                "auto {i} retention"
            );
        }
        assert!(
            list.iter().any(|e| e.id == manual_old.id),
            "manual older than keep_days survives"
        );
        assert_eq!(list.len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cap_prunes_oldest_autos_but_respects_manual_protection() {
        let root = tmp("cap");
        std::fs::write(root.join("a.md"), &long_text("M", 60)).unwrap();
        let s = HistoryStore::new(&root);
        let m = s.create_major(Some("手动".into())).unwrap();
        let mut autos = Vec::new();
        for i in 0..5 {
            // Each revision is a sizeable, mostly unrelated document so it costs real bytes.
            std::fs::write(root.join("a.md"), long_text(&format!("版本{i}"), 60)).unwrap();
            autos.push(auto_at(&s, now_ms() + i, 300));
        }
        let before = s.usage().unwrap();
        assert!(
            before.total_bytes > 2_000,
            "accounted history has real size: {}",
            before.total_bytes
        );
        let policy = TimelinePolicy {
            max_bytes: 1,
            keep_days: 3650,
            keep_recent: 0,
            protect_manual: true,
        };
        let out = s.prune(&policy).unwrap();
        let list = s.list().unwrap();
        assert_eq!(
            list.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            vec![m.id.clone()],
            "protected manual remains, autos yielded to cap"
        );
        assert_eq!(out.removed_versions, 5);
        assert!(out.freed_bytes > 0);
        assert_eq!(out.remaining_bytes, s.usage().unwrap().total_bytes);
        assert!(out.remaining_bytes <= before.total_bytes);
        // Unprotected manual versions are eligible for the size cap as well.
        let policy2 = TimelinePolicy {
            max_bytes: 1,
            keep_days: 3650,
            keep_recent: 0,
            protect_manual: false,
        };
        let out2 = s.prune(&policy2).unwrap();
        assert_eq!(
            out2.removed_versions, 0,
            "the last remaining version is never deleted"
        );
        assert_eq!(s.list().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
        let _ = autos;
    }

    #[test]
    fn cap_removes_oldest_first_and_unprotected_manual_can_go() {
        let root = tmp("cap-order");
        std::fs::write(root.join("a.md"), &long_text("A", 40)).unwrap();
        let s = HistoryStore::new(&root);
        let first = s.create_major(Some("old".into())).unwrap();
        std::fs::write(root.join("a.md"), &long_text("B", 40)).unwrap();
        let second = auto_at(&s, now_ms() + 10, 300);
        let policy = TimelinePolicy {
            max_bytes: 1,
            keep_days: 3650,
            keep_recent: 10,
            protect_manual: false,
        };
        let out = s.prune(&policy).unwrap();
        let left = s.list().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, second.id);
        assert_eq!(out.removed_versions, 1);
        assert!(s.read_doc(&first.id, "a.md").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_version_collects_unreferenced_blocks() {
        let root = tmp("delete");
        std::fs::write(root.join("a.md"), &long_text("一", 120)).unwrap();
        let s = HistoryStore::new(&root);
        let a = s.create_major(Some("a".into())).unwrap();
        std::fs::write(root.join("a.md"), &long_text("二", 120)).unwrap();
        let b = s.create_major(Some("b".into())).unwrap();
        let both = s.usage().unwrap();
        assert!(s.delete_version(&b.id).unwrap());
        let left = s.usage().unwrap();
        assert!(left.chunks < both.chunks && left.object_bytes < both.object_bytes);
        assert!(!s.delete_version(&b.id).unwrap());
        assert!(s.read_doc("../evil", "a.md").is_err());
        assert!(s.read_doc(&a.id, "a.md").is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn object_files(root: &Path) -> Vec<PathBuf> {
        let mut v = Vec::new();
        for e in walkdir::WalkDir::new(root.join(".orditex/history/objects"))
            .into_iter()
            .flatten()
        {
            if e.file_type().is_file() {
                v.push(e.path().to_path_buf());
            }
        }
        v
    }

    #[test]
    fn corrupted_block_aborts_restore_before_creating_safety_or_touching_disk() {
        let root = tmp("corrupt");
        std::fs::write(root.join("a.md"), &long_text("原始", 80)).unwrap();
        let s = HistoryStore::new(&root);
        let a = s.create_major(Some("good".into())).unwrap();
        // Corrupt every object of the only version; reading it must fail integrity verification.
        let objects = object_files(&root);
        assert!(!objects.is_empty());
        for p in &objects {
            let mut b = std::fs::read(p).unwrap();
            let last = b.len() - 1;
            b[last] ^= 0xff;
            std::fs::write(p, b).unwrap();
        }
        std::fs::write(root.join("a.md"), "当前稿不能丢").unwrap();
        let err = s.restore_project(&a.id).unwrap_err().to_string();
        assert!(
            err.contains(&a.id),
            "error names the damaged version: {err}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("a.md")).unwrap(),
            "当前稿不能丢"
        );
        assert_eq!(
            s.list().unwrap().len(),
            1,
            "no safety version is written when target blocks are unreadable"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_restore_write_rolls_back_already_written_documents() {
        let root = tmp("rollback");
        std::fs::write(root.join("a.md"), "old-a").unwrap();
        std::fs::write(root.join("b.md"), "old-b").unwrap();
        let s = HistoryStore::new(&root);
        let a = s.create_major(Some("target".into())).unwrap();
        std::fs::write(root.join("a.md"), "new-a").unwrap();
        std::fs::write(root.join("b.md"), "new-b").unwrap();
        // b.md is read-only: a.md gets written first, then b.md fails -> a.md must be rolled back.
        let mut perms = std::fs::metadata(root.join("b.md")).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(root.join("b.md"), perms).unwrap();
        let res = s.restore_project(&a.id);
        // Some platforms may reject the first write; either way disk must equal the pre-restore state.
        assert!(res.is_err(), "read-only target must fail the restore");
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "new-a");
        assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), "new-b");
        let mut perms = std::fs::metadata(root.join("b.md")).unwrap().permissions();
        perms.set_readonly(false);
        std::fs::set_permissions(root.join("b.md"), perms).unwrap();
        let list = s.list().unwrap();
        assert_eq!(
            list.len(),
            2,
            "protective version stays available for manual recovery"
        );
        assert_eq!(list.last().unwrap().label.as_deref(), Some(SAFETY_LABEL));
        // After clearing read-only the same restore succeeds and removes nothing unexpected.
        let ok = s.restore_project(&a.id).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "old-a");
        assert_eq!(std::fs::read_to_string(root.join("b.md")).unwrap(), "old-b");
        assert!(ok.removed.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn automatic_capture_records_document_removal_but_older_versions_keep_it() {
        let root = tmp("removal");
        std::fs::write(root.join("a.md"), "A").unwrap();
        std::fs::write(root.join("b.md"), "B").unwrap();
        let s = HistoryStore::new(&root);
        let first = s.capture_doc("a.md").unwrap().unwrap();
        std::fs::remove_file(root.join("b.md")).unwrap();
        std::fs::write(root.join("a.md"), "A2").unwrap();
        let second = s.capture_doc("a.md").unwrap().unwrap();
        assert_eq!(s.docs_at(&second.id).unwrap(), vec!["a.md".to_string()]);
        assert_eq!(
            s.docs_at(&first.id).unwrap(),
            vec!["a.md".to_string(), "b.md".to_string()]
        );
        assert_eq!(second.bytes_removed, 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
