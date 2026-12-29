//! 快照：`.orditex/snapshots/<slug>/<id>.json` + `<id>.md.lz4`（契约 03 §4）。
//!
//! - `<id>`：`YYYYMMDD-HHmmss`，同一秒内重复创建自动加 `-2` / `-3` 后缀；
//! - 正文用 **纯 Rust** 的 `lz4_flex` 压缩（契约写的是 zstd，但 zstd 需要 C 编译器，
//!   本机构建链不允许；压缩容器因此叫 `.md.lz4`，见 `SNAPSHOT_EXT`）；
//! - 保留策略：每天 1 份留 30 天；`label` 非空的手动快照**永不清**；
//! - 恢复前必须先把当前状态拍一份（`restore` 内部完成，返回 `safety`）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use orditex_core::layout::{doc_slug, SnapshotMeta};
use orditex_core::{OrditexError, Result};

use crate::atomic::{remove_file, write_atomic, write_atomic_str};
use crate::clock;
use crate::encoding::{self, TextEncoding};
use crate::newline::{self, NewlineStyle};
use crate::util::{ensure_dir, fnv1a64, io_error, is_readonly, join_rel, normalize_rel, read_bytes, readonly_error};

/// 正文容器扩展名。契约写 `.md.zst`；本构建用 lz4（无 C 依赖），故为 `.md.lz4`。
pub const SNAPSHOT_EXT: &str = "md.lz4";
/// 契约里 zstd 容器用的扩展名：只用于给出明确报错，不尝试解码。
pub const LEGACY_ZSTD_EXT: &str = "md.zst";
/// 保留：每天 1 份，留 30 天。
pub const KEEP_DAYS: i64 = 30;
/// 恢复前自动拍的那份快照的标签。
pub const RESTORE_LABEL: &str = "恢复前自动";

/// 一次恢复的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// 被恢复的那份快照元数据。
    pub restored: SnapshotMeta,
    /// 恢复前自动拍的「当前状态」快照。
    pub safety: SnapshotMeta,
    /// 恢复后写回磁盘的正文（已按原换行风格规整）。
    pub text: String,
    pub path: PathBuf,
    pub encoding: TextEncoding,
    pub newline: NewlineStyle,
}

/// 清理结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub removed: Vec<String>,
    pub kept: usize,
    /// 手动快照（永不清理）数量。
    pub manual_kept: usize,
}

#[derive(Debug, Clone)]
pub struct SnapshotStore {
    root: PathBuf,
    history: crate::timeline::HistoryStore,
}

impl SnapshotStore {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        let root = project_root.as_ref().to_path_buf();
        let history = crate::timeline::HistoryStore::new(&root);
        Self { root, history }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Legacy whole-document snapshot directory. New snapshots live in `.orditex/history`;
    /// this path is only scanned to read/migrate snapshots written by earlier builds.
    pub fn snapshots_dir(&self) -> PathBuf {
        self.root.join(".orditex").join("snapshots")
    }

    /// Legacy `.orditex/snapshots/<slug>/` path.
    pub fn dir_for(&self, doc: &str) -> PathBuf {
        self.snapshots_dir().join(doc_slug(&normalize_rel(doc)))
    }

    /// `.orditex/snapshots/<slug>/`
    pub fn meta_path(&self, doc: &str, id: &str) -> PathBuf {
        self.dir_for(doc).join(format!("{id}.json"))
    }

    pub fn body_path(&self, doc: &str, id: &str) -> PathBuf {
        self.dir_for(doc).join(format!("{id}.{SNAPSHOT_EXT}"))
    }

    /// 快照 id 只允许「数字 + 连字符」（形如 `20261214-101500-2`）。
    fn check_id(id: &str) -> Result<()> {
        let ok = !id.is_empty()
            && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            && !id.starts_with('-');
        if ok {
            return Ok(());
        }
        Err(OrditexError::out_of_range(format!("快照 id 不合法：{id:?}（只允许数字和 -）")))
    }

    /// Map a unified history version to the legacy `SnapshotMeta` view of one document.
    fn meta_of(&self, v: &crate::timeline::VersionMeta, doc: &str) -> Option<SnapshotMeta> {
        let blob = self.history.doc_blob(&v.id, doc).ok().flatten()?;
        // Only document snapshots and project manual/safety versions carry a user-visible label.
        // Automatic project revisions use internal reasons ("auto-save") and read as automatic.
        let label = if v.snapshot_doc.is_some() || v.manual { v.label.clone() } else { None };
        let ts = clock::rfc3339(clock::from_unix_secs((v.ts_ms / 1000) as i64));
        Some(SnapshotMeta {
            id: v.id.clone(),
            doc: normalize_rel(doc),
            ts,
            label,
            bytes: blob.raw_len,
            hash: blob.hash.parse::<u64>().unwrap_or(0),
        })
    }

    /// Read a legacy on-disk metadata file without touching the unified history.
    fn legacy_read_meta(&self, doc: &str, id: &str) -> Result<SnapshotMeta> {
        Self::check_id(id)?;
        let path = self.meta_path(doc, id);
        if !path.exists() {
            return Err(OrditexError::not_found(format!("快照不存在: {}", path.display())));
        }
        let bytes = read_bytes(&path)?;
        let text = String::from_utf8(bytes)
            .map_err(|e| OrditexError::general(format!("{} 不是 UTF-8: {e}", path.display())))?;
        serde_json::from_str(&text)
            .map_err(|e| OrditexError::general(format!("{} 解析失败: {e}", path.display())))
    }

    /// Legacy body reader (whole-document LZ4 container). Read-only compatibility path.
    fn legacy_read_body(&self, meta: &SnapshotMeta) -> Result<String> {
        Self::check_id(&meta.id)?;
        let path = self.body_path(&meta.doc, &meta.id);
        if !path.exists() {
            let legacy = self.dir_for(&meta.doc).join(format!("{}.{LEGACY_ZSTD_EXT}", meta.id));
            if legacy.exists() {
                return Err(OrditexError::unsupported(format!(
                    "{} 是 zstd 快照，本构建未启用 zstd（无 C 编译器）；请用带 zstd 的构建恢复",
                    legacy.display()
                )));
            }
            return Err(OrditexError::not_found(format!("快照正文缺失: {}", path.display())));
        }
        let packed = read_bytes(&path)?;
        let bytes = lz4_flex::decompress_size_prepended(&packed).map_err(|e| {
            OrditexError::general(format!("{} 解压失败（lz4_flex）: {e}", path.display()))
        })?;
        if bytes.len() as u64 != meta.bytes || fnv1a64(&bytes) != meta.hash {
            return Err(OrditexError::hash_mismatch(format!(
                "{} 内容与元数据不符：期望 {} 字节 / hash {:016x}，实际 {} 字节 / hash {:016x}",
                path.display(),
                meta.bytes,
                meta.hash,
                bytes.len(),
                fnv1a64(&bytes)
            )));
        }
        String::from_utf8(bytes)
            .map_err(|e| OrditexError::general(format!("{} 不是 UTF-8 文本: {e}", path.display())))
    }

    fn legacy_list(&self, doc: &str) -> Result<Vec<SnapshotMeta>> {
        let want = normalize_rel(doc);
        let dir = self.dir_for(&want);
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| io_error(&dir, e))? {
            let entry = entry.map_err(|e| io_error(&dir, e))?;
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = p.file_stem().map(|s| s.to_string_lossy().to_string()) else { continue };
            match self.legacy_read_meta(&want, &id) {
                Ok(m) if normalize_rel(&m.doc) == want => out.push(m),
                Ok(_) | Err(_) => continue,
            }
        }
        Ok(out)
    }

    /// Import legacy `.orditex/snapshots` entries into the unified history store.
    ///
    /// Each old whole-document snapshot becomes a document-scoped version with the same id,
    /// timestamp, label and text, stored as content-addressed chunks. A legacy snapshot is
    /// deleted only after its new version was committed and verified readable. Corrupted or
    /// unreadable legacy files are left untouched for inspection. Running it repeatedly is safe.
    pub fn migrate_legacy(&self) -> Result<usize> {
        let base = self.snapshots_dir();
        if !base.is_dir() {
            return Ok(0);
        }
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base)
            .map_err(|e| io_error(&base, e))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        let mut imported = 0usize;
        for dir in dirs {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            let mut jsons: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json")).collect();
            jsons.sort();
            for jp in jsons {
                let Some(id) = jp.file_stem().map(|s| s.to_string_lossy().to_string()) else { continue };
                if Self::check_id(&id).is_err() {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&jp) else { continue };
                let Ok(meta) = serde_json::from_slice::<SnapshotMeta>(&bytes) else { continue };
                if meta.id != id || self.meta_path(&meta.doc, &id) != jp {
                    continue; // foreign/corrupt entry: not ours to migrate
                }
                if self.history.meta(&id).is_ok() {
                    continue; // already imported (or id collision); keep legacy copy untouched
                }
                let Ok(text) = self.legacy_read_body(&meta) else { continue };
                let ts_ms = clock::parse_rfc3339(&meta.ts).map(|t| clock::unix_secs(t).max(0) as u64 * 1000).unwrap_or(0);
                let manual = is_manual(&meta);
                let Ok(_) = self.history.append_document_snapshot(&meta.doc, text.as_bytes(), meta.label.clone(), manual, Some(id.clone()), ts_ms) else { continue };
                // Verify the imported version is readable before removing the legacy pair.
                if self.history.read_doc(&id, &meta.doc).ok().flatten().as_deref() != Some(text.as_bytes()) {
                    continue;
                }
                let body = self.body_path(&meta.doc, &id);
                let _ = remove_file(&body);
                let _ = remove_file(&jp);
                if std::fs::read_dir(&dir).map(|mut it| it.next().is_none()).unwrap_or(false) {
                    let _ = std::fs::remove_dir(&dir);
                }
                imported += 1;
            }
        }
        Ok(imported)
    }

    /// 以「现在」为时间戳拍一份快照。
    pub fn create(&self, doc: &str, text: &str, label: Option<&str>) -> Result<SnapshotMeta> {
        self.create_at(doc, text, label, clock::now())
    }

    /// 指定时间戳拍快照（测试与「当天首次修改」这类补拍用）。
    pub fn create_at(&self, doc: &str, text: &str, label: Option<&str>, ts: SystemTime) -> Result<SnapshotMeta> {
        let doc = normalize_rel(doc);
        if doc.is_empty() {
            return Err(OrditexError::general("快照缺少文档路径"));
        }
        let _ = join_rel(&self.root, &doc)?;
        let _ = self.migrate_legacy();
        // Automatic snapshots do not duplicate identical latest content. Manual snapshots and
        // "恢复前自动" safety points are always recorded: merging them would lose a rollback point.
        if label.is_none() {
            if let Some(latest) = self.list(&doc)?.into_iter().next_back() {
                if latest.hash == fnv1a64(text.as_bytes()) && latest.bytes == text.len() as u64 {
                    return Ok(latest);
                }
            }
        }
        let id = self.unique_id(&doc, clock::snapshot_id(ts))?;
        let ts_ms = ts.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let manual = label.map(|l| l != RESTORE_LABEL).unwrap_or(false);
        let v = self.history.append_document_snapshot(&doc, text.as_bytes(), label.map(|s| s.to_string()), manual, Some(id.clone()), ts_ms)?;
        self.meta_of(&v, &doc).ok_or_else(|| OrditexError::general(format!("快照元数据写入后不可读: {id}")))
    }

    fn unique_id(&self, doc: &str, base: String) -> Result<String> {
        let listed: Vec<String> = self.history.list().map(|v| v.into_iter().map(|e| e.id).collect()).unwrap_or_default();
        let taken = |cand: &str| listed.iter().any(|x| x == cand) || self.history.has_version_file(cand) || self.meta_path(doc, cand).exists();
        if !taken(&base) {
            return Ok(base);
        }
        for n in 2..10_000u32 {
            let candidate = format!("{base}-{n}");
            if !taken(&candidate) {
                return Ok(candidate);
            }
        }
        Err(OrditexError::general(format!("同一秒内快照过多: {doc}")))
    }

    pub fn read_meta(&self, doc: &str, id: &str) -> Result<SnapshotMeta> {
        Self::check_id(id)?;
        let want = normalize_rel(doc);
        if let Ok(v) = self.history.meta(id) {
            return self.meta_of(&v, &want).ok_or_else(|| OrditexError::not_found(format!("快照 {id} 里没有文档 {want}")));
        }
        self.legacy_read_meta(doc, id)
    }

    /// 列出某文档的全部快照（时间升序）。包含工程级版本里该文档的历史与单文档快照。
    pub fn list(&self, doc: &str) -> Result<Vec<SnapshotMeta>> {
        let _ = self.migrate_legacy();
        let want = normalize_rel(doc);
        let mut out: Vec<SnapshotMeta> = Vec::new();
        for v in self.history.list()? {
            if let Some(m) = self.meta_of(&v, &want) {
                out.push(m);
            }
        }
        out.extend(self.legacy_list(&want)?);
        // Stable chronological ordering independent of id format (numeric project ids mix with
        // legacy timestamp ids). Within the same second keep id order for deterministic tests.
        out.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
        out.dedup_by(|a, b| a.id == b.id);
        Ok(out)
    }

    /// 读出快照正文；长度或哈希不符返回 `HashMismatch(3)`（要求重读）。
    pub fn read_body(&self, meta: &SnapshotMeta) -> Result<String> {
        Self::check_id(&meta.id)?;
        if self.history.meta(&meta.id).is_ok() {
            let raw = self.history.read_doc(&meta.id, &meta.doc)?.ok_or_else(|| {
                OrditexError::not_found(format!("快照 {} 里没有 {}", meta.id, meta.doc))
            })?;
            if raw.len() as u64 != meta.bytes || fnv1a64(&raw) != meta.hash {
                return Err(OrditexError::hash_mismatch(format!(
                    "快照 {} 内容与元数据不符：期望 {} 字节 / hash {:016x}，实际 {} 字节 / hash {:016x}",
                    meta.id, meta.bytes, meta.hash, raw.len(), fnv1a64(&raw)
                )));
            }
            return match String::from_utf8(raw) {
                Ok(s) => Ok(s),
                Err(e) => {
                    let bytes = e.into_bytes();
                    let decoded = encoding::decode(&bytes);
                    if decoded.had_errors || decoded.encoding == TextEncoding::Unknown {
                        return Err(OrditexError::general(format!("快照 {} 不是可解码文本", meta.id)));
                    }
                    Ok(decoded.text)
                }
            };
        }
        self.legacy_read_body(meta)
    }

    /// 恢复：**先**把当前磁盘状态拍一份，再用快照覆盖正文。
    /// 写回保持原文件的编码 / BOM / 换行风格。
    pub fn restore(&self, doc: &str, id: &str) -> Result<RestoreOutcome> {
        {
            let meta = self.read_meta(doc, id)?;
            let want = normalize_rel(doc);
            if normalize_rel(&meta.doc) != want {
                return Err(OrditexError::conflict(format!(
                    "快照 {id} 属于 {:?}，不是 {want:?}（文件名 slug 撞了，请改文件名）",
                    meta.doc
                )));
            }
        }
        let doc = normalize_rel(doc);
        let meta = self.read_meta(&doc, id)?;
        let text = self.read_body(&meta)?;

        let path = join_rel(&self.root, &doc)?;
        let (current_text, encoding, had_bom, newline_style) = if path.exists() {
            if is_readonly(&path) {
                return Err(readonly_error(&path));
            }
            let decoded = encoding::decode(&read_bytes(&path)?);
            let style = newline::detect(&decoded.text).style;
            (decoded.text, decoded.encoding, decoded.had_bom, style)
        } else {
            (String::new(), TextEncoding::Utf8, false, newline::DEFAULT_NEWLINE)
        };

        let safety = self.create(&doc, &current_text, Some(RESTORE_LABEL))?;

        let text = newline::apply_if_needed(&text, newline_style);
        let bytes = encoding::encode(&text, encoding, had_bom)?;
        write_atomic(&path, &bytes)?;

        Ok(RestoreOutcome { restored: meta, safety, text, path, encoding, newline: newline_style })
    }

    /// 保留策略：每天 1 份留 30 天；带 `label` 的手动快照永不清。
    /// Only timestamp-id snapshots take part (legacy-compatible snapshots); numeric project
    /// versions are managed by `HistoryStore::prune` and are always kept here.
    pub fn prune(&self, doc: &str, now: SystemTime) -> Result<PruneReport> {
        let metas = self.list(doc)?;
        if metas.is_empty() {
            return Ok(PruneReport::default());
        }
        let cutoff = clock::day_index(now) - (KEEP_DAYS - 1);
        let mut newest_per_day: BTreeMap<i64, String> = BTreeMap::new();
        let mut report = PruneReport::default();
        for m in &metas {
            if is_manual(m) {
                report.manual_kept += 1;
            }
            let Some(day) = clock::snapshot_day(&m.id) else { continue };
            newest_per_day
                .entry(day)
                .and_modify(|cur| {
                    if m.id > *cur {
                        *cur = m.id.clone();
                    }
                })
                .or_insert_with(|| m.id.clone());
        }
        for m in &metas {
            if is_manual(m) {
                report.kept += 1;
                continue;
            }
            let Some(day) = clock::snapshot_day(&m.id) else {
                report.kept += 1;
                continue;
            };
            let newest = newest_per_day.get(&day) == Some(&m.id);
            if day >= cutoff && newest {
                report.kept += 1;
                continue;
            }
            if self.history.meta(&m.id).is_ok() {
                self.history.delete_version(&m.id)?;
            } else {
                remove_file(&self.meta_path(&m.doc, &m.id))?;
                remove_file(&self.body_path(&m.doc, &m.id))?;
            }
            report.removed.push(m.id.clone());
        }
        Ok(report)
    }

    /// 某文档最近一份快照。
    pub fn latest(&self, doc: &str) -> Result<Option<SnapshotMeta>> {
        Ok(self.list(doc)?.pop())
    }

    /// 当天是否已有快照（「当天首次修改前拍一份」用）。
    pub fn has_snapshot_on(&self, doc: &str, day: i64) -> Result<bool> {
        Ok(self.list(doc)?.iter().any(|m| {
            clock::snapshot_day(&m.id) == Some(day)
                || clock::parse_rfc3339(&m.ts).map(|t| clock::day_index(t) == day).unwrap_or(false)
        }))
    }
}

/// 手动快照：带用户标签的才算（恢复前自动 是程序自己拍的，可按保留策略清理）。
fn is_manual(meta: &SnapshotMeta) -> bool {
    match meta.label.as_deref() {
        None => false,
        Some(label) => label != RESTORE_LABEL,
    }
}

/// 目录级快照清理（E3）：按「时间新 → 旧」保留 `keep_count` 个，超过 `keep_days` 天的删掉，
/// 但**永远至少留 1 个**。
///
/// 与 [`SnapshotStore::prune`] 的区别：那个按文档走元数据、认 `label`（手动快照永不清）；
/// 这个是纯文件级策略、不依赖 `project.json`，用来整体扫 `.orditex/snapshots/<slug>/`。
/// 两条策略并存：一条管「哪一份值得留」，一条管「磁盘别无限长」。
///
/// 一次快照是**两个文件**（`<id>.json` + `<id>.md.lz4`），按 id 分组后同生共死：
/// 只删正文会把元数据留成「指向不存在的快照」，用户点恢复直接报错，比不清理更糟。
///
/// 返回删掉的文件数（不是快照数）。
pub fn prune(dir: &Path, keep_days: u32, keep_count: usize) -> std::io::Result<usize> {
    // 目录不在：没有快照可清，不算错误（首次运行、从没拍过快照就是这样）。
    if !dir.is_dir() {
        return Ok(0);
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        // 只清文件；子目录（理论上不该有）原样留着，避免误删用户自己放进来的东西。
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let key = snapshot_key(&name);
        let g = groups
            .entry(key)
            .or_insert_with(|| Group { newest: mtime, files: Vec::new() });
        // 组的时间取组内最新那个文件：正文刚写完时元数据可能还停在上一毫秒，
        // 取最新值才不会把「刚刚拍的快照」误判成旧快照。
        if mtime > g.newest {
            g.newest = mtime;
        }
        g.files.push(entry.path());
    }
    if groups.is_empty() {
        return Ok(0);
    }

    // 新 → 旧；同一毫秒内按名字倒序，保证结果可复现（测试要断言具体剩下哪几个）。
    let mut order: Vec<(String, SystemTime)> =
        groups.iter().map(|(k, g)| (k.clone(), g.newest)).collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));

    let now = SystemTime::now();
    let max_age = std::time::Duration::from_secs(u64::from(keep_days) * 86_400);
    let mut removed = 0usize;
    for (idx, (key, mtime)) in order.iter().enumerate() {
        // 未来时间（时钟回拨）当成「很新」，留着——删快照不可逆，宁可保守。
        let young = now
            .duration_since(*mtime)
            .map(|age| age <= max_age)
            .unwrap_or(true);
        let within_count = idx < keep_count;
        // idx == 0：永远留最新一份。用户可以忍受「旧快照没清掉」，但不能忍受
        // 「一份都没了」——那等于恢复功能不存在。
        if within_count || young || idx == 0 {
            continue;
        }
        if let Some(g) = groups.get(key) {
            for path in &g.files {
                match std::fs::remove_file(path) {
                    Ok(()) => removed += 1,
                    // 已经被别的进程删掉：目的已达成，不算失败。
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(removed)
}

/// 清理时的一组同源文件（一次快照的元数据 + 正文）。
struct Group {
    newest: SystemTime,
    files: Vec<PathBuf>,
}

/// `<id>.json` / `<id>.md.lz4` / `<id>.md.zst` → `<id>`。
/// 认不出的名字整名成组，这样一个普通文件也能被当成独立的一份来计时。
fn snapshot_key(name: &str) -> String {
    for suffix in [".md.lz4", ".md.zst", ".json"] {
        if let Some(stem) = name.strip_suffix(suffix) {
            return stem.to_string();
        }
    }
    name.to_string()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::remove_dir_all_force;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("snapshot-{tag}-{}", std::process::id()));
        remove_dir_all_force(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 同一份内容反复触发快照，只该留一份（用户口径：别白占空间）。
    #[test]
    fn identical_content_is_not_snapshotted_twice() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("snap-dedupe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let snaps = SnapshotStore::new(&dir);
        // 自动快照（无 label）：内容没变就不重复拍
        let a = snaps.create("第一卷/一.md", "同样的内容", None).unwrap();
        let b = snaps.create("第一卷/一.md", "同样的内容", None).unwrap();
        assert_eq!(a.id, b.id, "内容没变不该再拍一份：{} vs {}", a.id, b.id);
        // 内容变了就拍新的
        let c = snaps.create("第一卷/一.md", "改过的内容", None).unwrap();
        assert_ne!(a.id, c.id, "内容变了就该拍新的");
        // 带 label 的**永远拍新的**：手动快照 / "恢复前自动" 都是回滚点，合并会丢
        let d = snaps.create("第一卷/一.md", "改过的内容", Some("手动")).unwrap();
        let e = snaps.create("第一卷/一.md", "改过的内容", Some(crate::RESTORE_LABEL)).unwrap();
        assert_ne!(c.id, d.id, "手动快照不能被合并");
        assert_ne!(d.id, e.id, "恢复前的回滚点不能被合并");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compress_roundtrip_through_lz4_flex() {
        let dir = tmpdir("roundtrip");
        let store = SnapshotStore::new(&dir);
        let text = "第一章\r\n海风很咸。\r\n".repeat(2_000);
        let meta = store.create("第一卷/第一章.md", &text, None).unwrap();
        assert_eq!(meta.bytes, text.len() as u64);
        // New snapshots are stored only in the unified content-addressed history, compressed per block.
        assert!(!store.body_path(&meta.doc, &meta.id).exists(), "legacy whole-document file must not be written");
        let mut packed_total = 0u64;
        for e in walkdir::WalkDir::new(dir.join(".orditex/history/objects")).into_iter().flatten() {
            if e.file_type().is_file() { packed_total += e.metadata().unwrap().len(); }
        }
        assert!(packed_total > 0 && packed_total < text.len() as u64 / 4, "快照没压缩: {packed_total} vs {}", text.len());
        assert_eq!(store.read_body(&meta).unwrap(), text);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn ids_are_unique_within_same_second() {
        let dir = tmpdir("same-second");
        let store = SnapshotStore::new(&dir);
        let ts = clock::from_unix_secs(1_800_000_000);
        let a = store.create_at("a.md", "1", None, ts).unwrap();
        let b = store.create_at("a.md", "2", None, ts).unwrap();
        let c = store.create_at("a.md", "3", None, ts).unwrap();
        assert_eq!(a.id, "20270115-080000");
        assert_eq!(b.id, "20270115-080000-2");
        assert_eq!(c.id, "20270115-080000-3");
        assert_eq!(store.list("a.md").unwrap().len(), 3);
        assert_eq!(store.read_body(&b).unwrap(), "2");
        remove_dir_all_force(&dir);
    }

    #[test]
    fn corrupted_body_is_hash_mismatch() {
        let dir = tmpdir("corrupt");
        let store = SnapshotStore::new(&dir);
        let meta = store.create("a.md", "正文", None).unwrap();
        // 把统一内容库里的对象换成另一份合法 lz4 数据：长度/SHA-256 必不符
        let evil = lz4_flex::compress_prepend_size(b"len");
        let mut hit = 0usize;
        for e in walkdir::WalkDir::new(dir.join(".orditex/history/objects")).into_iter().flatten() {
            if e.file_type().is_file() {
                std::fs::write(e.path(), &evil).unwrap();
                hit += 1;
            }
        }
        assert!(hit > 0);
        let err = store.read_body(&meta).unwrap_err();
        assert!(matches!(err.code, orditex_core::ErrCode::HashMismatch | orditex_core::ErrCode::General), "{err:?}");
        remove_dir_all_force(&dir);
    }

    #[test]
    fn prune_keeps_one_per_day_and_never_manual() {
        let dir = tmpdir("prune");
        let store = SnapshotStore::new(&dir);
        let day = clock::SECS_PER_DAY;
        let base = 1_800_000_000 / day * day;
        // 40 天前起每天一份（每天两份，只留最新）
        for d in 0..40i64 {
            let ts = clock::from_unix_secs(base - (40 - d) * day);
            store.create_at("a.md", &format!("day{d}-a"), None, ts).unwrap();
            store.create_at("a.md", &format!("day{d}-b"), None, ts + std::time::Duration::from_secs(60)).unwrap();
        }
        let manual_ts = clock::from_unix_secs(base - 100 * day);
        let manual = store.create_at("a.md", "手动", Some("投稿前"), manual_ts).unwrap();

        let now = clock::from_unix_secs(base);
        let report = store.prune("a.md", now).unwrap();
        assert!(report.removed.len() >= 20, "应清掉 30 天以外的: {:?}", report.removed.len());
        assert_eq!(report.manual_kept, 1);
        let left = store.list("a.md").unwrap();
        // 手动那份永远在
        assert!(left.iter().any(|m| m.id == manual.id));
        // 30 天内每天只留 1 份
        let cutoff = clock::day_index(now) - (KEEP_DAYS - 1);
        let mut per_day: BTreeMap<i64, usize> = BTreeMap::new();
        for m in &left {
            if m.label.is_some() {
                continue;
            }
            let d = clock::snapshot_day(&m.id).unwrap();
            *per_day.entry(d).or_default() += 1;
        }
        for (d, n) in per_day {
            assert_eq!(n, 1, "第 {d} 天留了 {n} 份");
            assert!(d >= cutoff);
        }
        remove_dir_all_force(&dir);
    }

    #[test]
    fn restore_snapshots_current_first() {
        let dir = tmpdir("restore");
        let store = SnapshotStore::new(&dir);
        let doc = "第一卷/第一章.md";
        let path = dir.join("第一卷").join("第一章.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "第一版\r\n").unwrap();

        let ts = clock::from_unix_secs(1_800_000_000);
        let a = store.create_at(doc, "第一版\r\n", None, ts).unwrap();
        let b = store.create_at(doc, "第二版\r\n", None, ts + std::time::Duration::from_secs(60)).unwrap();
        std::fs::write(&path, "第三版\r\n").unwrap();

        let out = store.restore(doc, &b.id).unwrap();
        assert_eq!(out.restored.id, b.id);
        assert_eq!(out.text, "第二版\r\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "第二版\r\n");
        // 恢复前自动多了一份「第三版」
        assert_eq!(out.safety.label.as_deref(), Some(RESTORE_LABEL));
        assert_eq!(store.read_body(&out.safety).unwrap(), "第三版\r\n");
        assert_eq!(store.list(doc).unwrap().len(), 3);
        assert!(store.list(doc).unwrap().iter().any(|m| m.id == a.id));
        remove_dir_all_force(&dir);
    }
    // ------------------------------------------------ E3：目录级 prune 策略

    /// 造一个「N 天前」的快照文件（mtime 用 `File::set_modified` 改，不引第三方 crate）。
    fn aged(dir: &Path, name: &str, days_ago: u64) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        let t = SystemTime::now() - std::time::Duration::from_secs(days_ago * 86_400);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(t)
            .unwrap();
        p
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn prune_dir_keeps_recent_and_newest_count() {
        let dir = tmpdir("prune-dir-recent");
        for d in [0u64, 1, 2, 3, 6, 7, 8, 9] {
            aged(&dir, &format!("{d:02}.md.lz4"), d);
        }
        // 5 天以内（0..=3 天前）全留；keep_count=1 只额外钉住最新那份，不改变结果。
        let removed = prune(&dir, 5, 1).unwrap();
        assert_eq!(removed, 4);
        assert_eq!(names(&dir), vec!["00.md.lz4", "01.md.lz4", "02.md.lz4", "03.md.lz4"]);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn prune_dir_keeps_newest_count_when_all_expired() {
        let dir = tmpdir("prune-dir-count");
        for d in 40..50u64 {
            aged(&dir, &format!("{d:02}.md.lz4"), d);
        }
        // 全都超过 30 天：按数量留最新的 3 个（40/41/42 天前）。
        let removed = prune(&dir, 30, 3).unwrap();
        assert_eq!(removed, 7);
        assert_eq!(names(&dir), vec!["40.md.lz4", "41.md.lz4", "42.md.lz4"]);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn prune_dir_always_keeps_at_least_one() {
        let dir = tmpdir("prune-dir-min-one");
        aged(&dir, "old-a.md.lz4", 100);
        aged(&dir, "old-b.md.lz4", 200);
        // keep_days=0 且 keep_count=0：两份都过期，但必须留最新那份，不能清空。
        let removed = prune(&dir, 0, 0).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(names(&dir), vec!["old-a.md.lz4"]);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn prune_dir_removes_meta_and_body_together() {
        let dir = tmpdir("prune-dir-pairs");
        aged(&dir, "20200101-000000.json", 300);
        aged(&dir, "20200101-000000.md.lz4", 300);
        aged(&dir, "20261201-000000.json", 1);
        aged(&dir, "20261201-000000.md.lz4", 1);
        let removed = prune(&dir, 30, 1).unwrap();
        // 旧快照的元数据 + 正文一起删（2 个文件），新快照整组留下。
        assert_eq!(removed, 2);
        assert_eq!(names(&dir), vec!["20261201-000000.json", "20261201-000000.md.lz4"]);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn prune_dir_nothing_to_do() {
        // 目录不存在：没有快照可清，返回 0 而不是报错。
        let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../work/store-test/no-such-snapshot-dir");
        remove_dir_all_force(&missing);
        assert_eq!(prune(&missing, 30, 5).unwrap(), 0);

        // 目录在、文件都还年轻：一个都不删。
        let dir = tmpdir("prune-dir-fresh");
        aged(&dir, "a.md.lz4", 0);
        aged(&dir, "b.md.lz4", 1);
        assert_eq!(prune(&dir, 30, 0).unwrap(), 0);
        assert_eq!(names(&dir), vec!["a.md.lz4", "b.md.lz4"]);
        remove_dir_all_force(&dir);
    }
}

#[cfg(test)]
mod unification_tests {
    use super::*;
    use crate::timeline::HistoryStore;

    fn root(name: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/verify/snapshot-unify-tests");
        std::fs::create_dir_all(&base).unwrap();
        let d = base.join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Write an old-format `.orditex/snapshots/<slug>/<id>.json + .md.lz4` pair by hand.
    fn legacy_snapshot(store: &SnapshotStore, doc: &str, id: &str, ts: &str, text: &str, label: Option<&str>) -> SnapshotMeta {
        let dir = store.dir_for(doc);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = SnapshotMeta {
            id: id.into(),
            doc: doc.into(),
            ts: ts.into(),
            label: label.map(str::to_string),
            bytes: text.len() as u64,
            hash: fnv1a64(text.as_bytes()),
        };
        std::fs::write(store.meta_path(doc, id), serde_json::to_vec(&meta).unwrap()).unwrap();
        std::fs::write(store.body_path(doc, id), lz4_flex::compress_prepend_size(text.as_bytes())).unwrap();
        meta
    }

    #[test]
    fn legacy_snapshots_migrate_into_unified_history_and_keep_ids_labels_text() {
        let dir = root("migrate");
        let store = SnapshotStore::new(&dir);
        let old_manual = legacy_snapshot(&store, "第一章.md", "20261214-101500", "2026-12-14T10:15:00Z", "旧稿正文\n第二行\n", Some("手动"));
        let old_auto = legacy_snapshot(&store, "第一章.md", "20261215-120000", "2026-12-15T12:00:00Z", "自动旧稿\r\n换行保持\r\n", None);
        let _ = old_auto;
        assert!(store.dir_for("第一章.md").is_dir());
        // Any normal read path triggers the idempotent migration.
        let list = store.list("第一章.md").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, old_manual.id);
        assert_eq!(list[0].label.as_deref(), Some("手动"));
        assert!(list[1].label.is_none());
        assert_eq!(store.read_body(&list[0]).unwrap(), "旧稿正文\n第二行\n");
        assert_eq!(store.read_body(&list[1]).unwrap(), "自动旧稿\r\n换行保持\r\n");
        // Legacy whole-document files were removed only after verified import.
        assert!(!store.meta_path("第一章.md", "20261214-101500").exists());
        assert!(!store.body_path("第一章.md", "20261214-101500").exists());
        assert!(!store.dir_for("第一章.md").exists(), "empty legacy slug dir is removed");
        // Stored in the unified content-addressed history with document scope.
        let hy = HistoryStore::new(&dir);
        let v = hy.meta(&old_manual.id).unwrap();
        assert_eq!(v.snapshot_doc.as_deref(), Some("第一章.md"));
        assert!(v.manual && v.major);
        let raw = hy.read_doc(&old_manual.id, "第一章.md").unwrap().unwrap();
        assert_eq!(raw, "旧稿正文\n第二行\n".as_bytes());
        assert!(!hy.meta("20261215-120000").unwrap().manual);
        // Re-running migration is a no-op and new snapshots append to the same store.
        assert_eq!(store.migrate_legacy().unwrap(), 0);
        let fresh = store.create("第一章.md", "新稿", Some("手动")).unwrap();
        let all = store.list("第一章.md").unwrap();
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|m| m.id == fresh.id));
        assert!(hy.meta(&fresh.id).unwrap().snapshot_doc.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_legacy_snapshot_is_left_untouched_and_reported_unreadable() {
        let dir = root("corrupt-legacy");
        let store = SnapshotStore::new(&dir);
        let meta = legacy_snapshot(&store, "a.md", "20261214-101500", "2026-12-14T10:15:00Z", "good text", Some("手动"));
        std::fs::write(store.body_path("a.md", &meta.id), b"not lz4").unwrap();
        let list = store.list("a.md").unwrap();
        assert_eq!(list.len(), 1, "legacy entry still listed from its intact metadata");
        assert!(store.read_body(&list[0]).is_err());
        assert!(store.meta_path("a.md", &meta.id).exists(), "corrupt legacy history is never deleted");
        assert!(store.body_path("a.md", &meta.id).exists());
        assert!(HistoryStore::new(&dir).meta(&meta.id).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_manual_and_timeline_versions_are_visible_to_legacy_listing() {
        let dir = root("project-view");
        std::fs::write(dir.join("a.md"), "A0\n").unwrap();
        std::fs::write(dir.join("b.md"), "B0\n").unwrap();
        let hy = HistoryStore::new(&dir);
        let major = hy.create_major(Some("手动".into())).unwrap();
        std::fs::write(dir.join("a.md"), "A1 changed\n").unwrap();
        let auto = hy.capture_doc("a.md").unwrap().unwrap();
        let store = SnapshotStore::new(&dir);
        let a = store.list("a.md").unwrap();
        assert_eq!(a.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec![major.id.clone(), auto.id.clone()]);
        assert_eq!(a[0].label.as_deref(), Some("手动"));
        assert!(a[1].label.is_none(), "internal auto-save reason is not shown as a user label");
        assert_eq!(store.read_body(&a[1]).unwrap(), "A1 changed\n");
        assert_eq!(store.read_body(&a[0]).unwrap(), "A0\n");
        // Every project version is a complete logical state: the later auto revision of a.md
        // still contains the unchanged b.md by reference, so b.md lists both versions.
        let b = store.list("b.md").unwrap();
        assert_eq!(b.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), vec![major.id.clone(), auto.id.clone()]);
        assert!(b.iter().all(|m| store.read_body(m).unwrap() == "B0\n"));
        // Restoring one document through the compatibility API only writes that file and keeps
        // the other document untouched; the safety point is recorded in unified history.
        let outcome = store.restore("a.md", &major.id).unwrap();
        assert_eq!(outcome.text, "A0\n");
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "A0\n");
        assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "B0\n");
        assert_eq!(outcome.safety.label.as_deref(), Some(RESTORE_LABEL));
        assert!(hy.meta(&outcome.safety.id).unwrap().snapshot_doc.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
