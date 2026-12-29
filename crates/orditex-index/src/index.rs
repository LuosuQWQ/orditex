//! 索引本体：增量维护 + 搜索 + 持久化 + 自愈。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use orditex_core::{ChangeSet, OrditexError, Result, TextBuffer};
use orditex_store::clock;
use orditex_store::util::{count_words, fnv1a64, join_rel, normalize_rel};

use crate::gram;
use crate::matcher;
use crate::persist::{self, DeltaRec, DocRecord, Head, RecordRef};
use crate::query::{Scope, SearchOutcome, SearchQuery};
use crate::scan::{self, DiskDoc};

/// 单篇正文进索引的上限（超过就不进索引：200MB 的日志该用编辑器自己搜）。
pub const DEFAULT_MAX_DOC_BYTES: u64 = 4 << 20;
/// 单次查询最多用几条倒排链做交集（多了不如直接扫：每条链都要一次二分查找）。
pub const MAX_FILTER_LISTS: usize = 4;

/// 索引参数。
#[derive(Debug, Clone)]
pub struct IndexOptions {
    /// 进索引的扩展名（小写、不带点）。
    pub exts: Vec<String>,
    /// 单篇上限（字节）。
    pub max_doc_bytes: u64,
    /// 二元组采样掩码：只把 `mix64(key) & mask == 0` 的二元组写进倒排。
    /// 值越大索引越小、候选集越大（正确性不受影响）。
    pub sample_mask: u64,

    /// 打开时自动做一次「索引 ↔ 磁盘」一致性检查。
    pub sync_on_open: bool,
    /// 一致性检查用深比对（对每篇都算内容 hash；慢，但能抓到同大小同 mtime 的改动）。
    pub deep_sync: bool,
    /// 扫描/建库时的读文件线程数（0 = 自动）。
    pub read_threads: usize,
    /// 未落盘增量段的刷写阈值（字节）。
    pub max_pending_bytes: usize,
    /// 增量段累积到多少字节就做一次 checkpoint（重写全量段）。
    pub max_delta_bytes: u64,
}

impl Default for IndexOptions {
    fn default() -> Self {
        Self {
            exts: scan::DEFAULT_EXTS.iter().map(|s| s.to_string()).collect(),
            max_doc_bytes: DEFAULT_MAX_DOC_BYTES,
            sample_mask: gram::SAMPLE_MASK,
            sync_on_open: true,
            deep_sync: false,
            read_threads: 0,
            max_pending_bytes: 1 << 20,
            max_delta_bytes: 8 << 20,
        }
    }
}

/// 为什么重建。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RebuildReason {
    /// 正常从磁盘加载，没有重建。
    #[default]
    Loaded,
    /// 没有索引（首次打开 / 被删了）。
    Missing,
    /// 索引损坏或版本不符（带原因）。
    Damaged(String),
}

impl RebuildReason {
    pub fn is_rebuilt(&self) -> bool {
        !matches!(self, RebuildReason::Loaded)
    }
    pub fn describe(&self) -> String {
        match self {
            RebuildReason::Loaded => "索引加载正常".into(),
            RebuildReason::Missing => "没有索引，已全量重建".into(),
            RebuildReason::Damaged(why) => format!("索引损坏（{why}），已全量重建"),
        }
    }
}

/// [`Index::open_with`] 的报告：加载 / 重建 / 修复了什么。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenReport {
    pub rebuilt: bool,
    pub reason: RebuildReason,
    pub docs_loaded: usize,
    pub docs_added: usize,
    pub docs_updated: usize,
    pub docs_removed: usize,
    pub docs_touched: usize,
    pub docs_skipped: usize,
    pub conflicts: usize,
    /// 增量段尾部撕裂（进程被杀），已丢弃并对齐磁盘。
    pub torn_delta: bool,
    /// 打开后做过一次 checkpoint。
    pub compacted: bool,
    pub elapsed_ms: u64,
}

impl OpenReport {
    /// 一切正常：没重建、没修复。
    pub fn is_clean(&self) -> bool {
        !self.rebuilt
            && !self.torn_delta
            && self.docs_added == 0
            && self.docs_updated == 0
            && self.docs_removed == 0
    }
    pub fn summary(&self) -> String {
        let mut s = self.reason.describe();
        let fixed = self.docs_added + self.docs_updated + self.docs_removed;
        if fixed > 0 {
            s.push_str(&format!(
                "；修复 +{} ~{} -{}",
                self.docs_added, self.docs_updated, self.docs_removed
            ));
        }
        if self.docs_skipped > 0 {
            s.push_str(&format!("；跳过 {} 篇（超大/二进制/读不出）", self.docs_skipped));
        }
        if self.torn_delta {
            s.push_str("；增量段尾部撕裂已丢弃");
        }
        s.push_str(&format!("；{} 篇 · {}ms", self.docs_loaded, self.elapsed_ms));
        s
    }
}

/// 一致性检查的深度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    /// 只比 size + mtime（毫秒）。
    Fast,
    /// 逐篇算内容 hash（同大小同 mtime 的改动也能抓到；忽略「未落盘编辑」标记）。
    Deep,
}

/// [`Index::sync_from_disk`] 的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub touched: usize,
    /// 读不出来 / 超大 / 二进制的篇数。
    pub skipped: usize,
    /// 索引里有未落盘编辑、Fast 模式下不覆盖的篇数。
    pub dirty_skipped: usize,
    pub conflicts: usize,
    pub docs: usize,
    pub elapsed_ms: u64,
}

impl SyncReport {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed + self.touched > 0
    }
    pub fn summary(&self) -> String {
        format!(
            "一致性检查：+{} ~{} -{} · 元数据刷新 {} · 跳过 {} · 冲突副本 {} · {} 篇 · {}ms",
            self.added, self.updated, self.removed, self.touched, self.skipped, self.conflicts, self.docs,
            self.elapsed_ms
        )
    }
}

/// 一次增量更新的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    Added,
    Updated,
    /// 内容与索引里的一致（不做任何工作）。
    Unchanged,
    /// 因为超限 / 磁盘上已不存在而摘掉了。
    Removed,
}

/// 全量重建的统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RebuildStats {
    pub docs: usize,
    pub chars: u64,
    /// 超大 / 二进制 / 读不出来的篇数。
    pub skipped: usize,
    /// OneDrive 冲突副本（不进索引）。
    pub conflicts: usize,
}

/// 索引规模。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexStats {
    pub docs: usize,
    pub chars: u64,
    pub words: u64,
    /// 正文总字节（对比落盘体积用）。
    pub source_bytes: u64,
    /// 倒排里不同二元组的个数。
    pub pairs: usize,
    /// 倒排里 (二元组, 文档) 条目总数。
    pub postings: usize,
    pub disk_bytes: u64,
    pub generation: u64,
    pub pending_bytes: usize,
}

#[derive(Debug, Clone)]
struct Doc {
    path: String,
    text: Box<str>,
    mtime_ms: i64,
    size: u64,
    hash: u64,
    chars: u32,
    words: u32,
    /// 编辑器改了但还没落盘（Fast 一致性检查不覆盖它）。
    inflight: bool,
    /// 最近应用的 ChangeSet 版本（仅内存；用来挡回放倒灌）。
    version: u64,
}

/// 工程索引。
///
/// 内存结构：文档表 + 自研倒排（二元组 → 文档 id 升序链）。
/// 一次增量只碰「这篇文档涉及的倒排链」，与全库规模无关。
#[derive(Debug)]
pub struct Index {
    root: PathBuf,
    dir: PathBuf,
    opts: IndexOptions,
    docs: Vec<Option<Doc>>,
    by_path: HashMap<String, u32>,
    free: Vec<u32>,
    postings: HashMap<u64, Vec<u32>>,
    head: Head,
    pending: Vec<u8>,
    delta_bytes: u64,
    dirty: bool,
    total_chars: u64,
    total_words: u64,
    report: OpenReport,
}

impl Index {
    /// 打开（或建）工程索引：加载 → 一致性检查 → 需要时重建。
    pub fn open(root: impl AsRef<Path>) -> Result<Index> {
        Self::open_with(root, IndexOptions::default())
    }

    pub fn open_with(root: impl AsRef<Path>, opts: IndexOptions) -> Result<Index> {
        let root = root.as_ref().to_path_buf();
        if !root.is_dir() {
            return Err(OrditexError::not_found(format!("工程根不存在: {}", root.display())));
        }
        let dir = persist::dir_of(&root);
        let mut idx = Index {
            root,
            dir,
            opts,
            docs: Vec::new(),
            by_path: HashMap::new(),
            free: Vec::new(),
            postings: HashMap::new(),
            head: Head::new(0, String::new(), 0, 0),
            pending: Vec::new(),
            delta_bytes: 0,
            dirty: false,
            total_chars: 0,
            total_words: 0,
            report: OpenReport::default(),
        };
        let t0 = Instant::now();
        let mut report = OpenReport::default();
        match idx.load() {
            Ok(torn) => {
                report.torn_delta = torn;
                report.docs_loaded = idx.doc_count();
                if idx.opts.sync_on_open {
                    let mode = if idx.opts.deep_sync { SyncMode::Deep } else { SyncMode::Fast };
                    let sr = idx.sync_from_disk(mode)?;
                    report.docs_added = sr.added;
                    report.docs_updated = sr.updated;
                    report.docs_removed = sr.removed;
                    report.docs_touched = sr.touched;
                    report.docs_skipped = sr.skipped;
                    report.conflicts = sr.conflicts;
                    report.docs_loaded = idx.doc_count();
                }
                if report.torn_delta || fixed_anything(&report) || idx.dirty {
                    idx.checkpoint()?;
                    report.compacted = true;
                }
            }
            Err(reason) => {
                report.rebuilt = true;
                report.reason = reason;
                let st = idx.rebuild_from_disk()?;
                report.docs_loaded = st.docs;
                report.docs_skipped = st.skipped;
                report.conflicts = st.conflicts;
                report.compacted = true;
            }
        }
        report.elapsed_ms = t0.elapsed().as_millis() as u64;
        idx.report = report;
        Ok(idx)
    }

    /// 上一次 [`Index::open`] 的报告。
    pub fn report(&self) -> &OpenReport {
        &self.report
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// `.orditex/index`。
    pub fn index_dir(&self) -> &Path {
        &self.dir
    }
    pub fn options(&self) -> &IndexOptions {
        &self.opts
    }
    pub fn doc_count(&self) -> usize {
        self.by_path.len()
    }

    /// 所有文档的相对路径（升序）。
    pub fn paths(&self) -> Vec<String> {
        let mut v: Vec<String> = self.by_path.keys().cloned().collect();
        v.sort();
        v
    }

    /// 索引规模（含落盘体积）。
    pub fn stats(&self) -> IndexStats {
        IndexStats {
            docs: self.doc_count(),
            chars: self.total_chars,
            words: self.total_words,
            source_bytes: self.docs.iter().flatten().map(|d| d.size).sum(),
            pairs: self.postings.len(),
            postings: self.postings.values().map(|v| v.len()).sum(),
            disk_bytes: persist::dir_bytes(&self.dir),
            generation: self.head.generation,
            pending_bytes: self.pending.len(),
        }
    }

    /// 索引里这篇文档的当前正文（面板预览 / 测试用；编辑区另有 buffer）。
    pub fn doc_text(&self, path: &str) -> Option<&str> {
        let rel = normalize_rel(path);
        let id = *self.by_path.get(&rel)?;
        self.docs[id as usize].as_ref().map(|d| &*d.text)
    }

    // ------------------------------------------------------------ 搜索

    /// 搜索。纯读，不修改索引。
    pub fn search(&self, q: &SearchQuery) -> Result<SearchOutcome> {
        let t0 = Instant::now();
        let mut out = SearchOutcome { total_docs: self.doc_count(), ..Default::default() };
        if q.text.is_empty() {
            out.elapsed_us = t0.elapsed().as_micros() as u64;
            return Ok(out);
        }
        let limit = if q.limit == 0 { usize::MAX } else { q.limit };
        let candidates: Vec<u32> = match &q.scope {
            Scope::File(p) => {
                let rel = normalize_rel(p);
                self.by_path.get(&rel).copied().into_iter().collect()
            }
            Scope::Project => {
                let lowered = gram::ascii_lower(&q.text);
                self.candidates(&lowered)
            }
        };
        out.candidate_docs = candidates.len();
        // 两档并行，互不嵌套以免线程过度订阅：
        // 1) 候选多、总字节大 → 文档分片并行（每篇内部用单线程逐字验证）；
        // 2) 只有一篇很大的文档 → 走 matcher::find_all 的块级并行。
        let total_bytes: usize = candidates.iter().filter_map(|&id| self.docs[id as usize].as_ref()).map(|d| d.text.len()).sum();
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(16);
        let parallel_docs = candidates.len() >= 2 && total_bytes >= 256 * 1024 && threads > 1;
        if parallel_docs {
            let workers = threads.min(candidates.len());
            let chunk = candidates.len().div_ceil(workers);
            let parts: Vec<(usize, Vec<crate::query::SearchHit>)> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..workers).filter_map(|t| {
                    let start = t * chunk;
                    let end = ((t + 1) * chunk).min(candidates.len());
                    if start >= end { return None; }
                    let slice = &candidates[start..end];
                    let docs = &self.docs;
                    let text = q.text.as_str();
                    let (cs, ww) = (q.case_sensitive, q.whole_word);
                    Some(scope.spawn(move || {
                        let mut scanned = 0usize;
                        let mut hits = Vec::new();
                        for &id in slice {
                            let Some(doc) = docs[id as usize].as_ref() else { continue };
                            scanned += 1;
                            let found = matcher::find_all_serial(&doc.text, text, cs, ww);
                            if !found.is_empty() {
                                hits.extend(matcher::hits_for_doc(&doc.path, &doc.text, &found));
                            }
                        }
                        (scanned, hits)
                    }))
                }).collect();
                handles.into_iter().map(|h| h.join().expect("search worker")).collect()
            });
            // 合并严格按候选文档原顺序：与逐篇扫描的命中顺序、截断位置完全一致。
            'merge: for (scanned, hits) in parts {
                out.docs_scanned += scanned;
                let room = limit.saturating_sub(out.hits.len());
                if hits.len() > room {
                    out.hits.extend(hits.into_iter().take(room));
                    out.truncated = true;
                    break 'merge;
                }
                out.hits.extend(hits);
                if out.hits.len() >= limit {
                    out.truncated = true;
                    break 'merge;
                }
            }
        } else {
            for id in candidates {
                let Some(doc) = self.docs[id as usize].as_ref() else { continue };
                out.docs_scanned += 1;
                let found = matcher::find_all(&doc.text, &q.text, q.case_sensitive, q.whole_word);
                if found.is_empty() {
                    continue;
                }
                let hits = matcher::hits_for_doc(&doc.path, &doc.text, &found);
                let room = limit.saturating_sub(out.hits.len());
                if hits.len() > room {
                    out.hits.extend(hits.into_iter().take(room));
                    out.truncated = true;
                    break;
                }
                out.hits.extend(hits);
                if out.hits.len() >= limit {
                    out.truncated = true;
                    break;
                }
            }
        }
        out.elapsed_us = t0.elapsed().as_micros() as u64;
        Ok(out)
    }

    /// 倒排筛候选。**只可能多筛，不可能漏筛**：
    /// - 命中文档必然含有查询的全部相邻字符对，因此必然出现在每条（被采样的）倒排链里；
    /// - 链不存在 ⇒ 库里没有这个二元组 ⇒ 不可能命中；
    /// - 没有可用链（1~2 字查询、或键全没被采样）⇒ 退回全库扫描。
    fn candidates(&self, lowered: &str) -> Vec<u32> {
        let pairs = gram::query_pairs(lowered, self.opts.sample_mask);
        let mut lists: Vec<&Vec<u32>> = Vec::with_capacity(pairs.len());
        for k in pairs {
            match self.postings.get(&k) {
                None => return Vec::new(),
                Some(l) => {
                    if l.is_empty() {
                        return Vec::new();
                    }
                    lists.push(l);
                }
            }
        }
        if lists.is_empty() {
            return self.all_ids();
        }
        // 最短的链做基串，其余从短到长做二分过滤（只取前几条：链越多越接近全表扫）
        lists.sort_by_key(|l| l.len());
        if lists.len() > MAX_FILTER_LISTS {
            lists.truncate(MAX_FILTER_LISTS);
        }
        let (base, rest) = lists.split_first().expect("非空");
        base.iter()
            .copied()
            .filter(|id| rest.iter().all(|l| l.binary_search(id).is_ok()))
            .collect()
    }

    fn all_ids(&self) -> Vec<u32> {
        self.docs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.is_some())
            .map(|(i, _)| i as u32)
            .collect()
    }

    // ------------------------------------------------------------ 增量

    /// 变更传播入口（契约 02 §5）：**只重新索引这一篇**，不动其它文档。
    ///
    /// `ChangeSet` 只带区间与字节数、不带文本，所以「新文本从哪来」分三条路：
    /// 1. [`Index::apply_change_with_buffer`]：编辑器实时路径，新文本取自 buffer（不必等落盘）；
    /// 2. 本方法：兜底路径，**以磁盘为准**（自动保存 / WAL 已落盘之后调用）；
    /// 3. [`Index::apply_text`]：调用方已经算好整篇新文本。
    ///
    /// 版本号用来挡倒灌：`change.version_after <= 已应用版本` 的变更直接忽略。
    pub fn apply_change(&mut self, path: &str, change: &ChangeSet) -> Result<ApplyOutcome> {
        let rel = normalize_rel(path);
        if change.is_empty() || self.is_stale(&rel, change) {
            return Ok(ApplyOutcome::Unchanged);
        }
        let Some((size, mtime_ms)) = self.disk_meta(&rel) else {
            // 磁盘上已经没有了 → 从索引摘掉（不留脏数据）
            let removed = self.remove_doc(&rel)?;
            return Ok(if removed { ApplyOutcome::Removed } else { ApplyOutcome::Unchanged });
        };
        let full = join_rel(&self.root, &rel)?;
        let Some((text, _)) = scan::read_text(&full, self.opts.max_doc_bytes) else {
            return Ok(ApplyOutcome::Unchanged);
        };
        let out = self.upsert_text(&rel, &text, size, mtime_ms, false)?;
        self.set_version(&rel, change.version_after);
        Ok(out)
    }

    /// 编辑器实时路径：新文本从 `TextBuffer` 取（不读盘、不等自动保存）。
    ///
    /// 只在传进来的这一篇上做增量，代价 ≈ O(这篇的字符数)。
    pub fn apply_change_with_buffer(
        &mut self,
        path: &str,
        change: &ChangeSet,
        buffer: &dyn TextBuffer,
    ) -> Result<ApplyOutcome> {
        let rel = normalize_rel(path);
        if change.is_empty() || self.is_stale(&rel, change) {
            return Ok(ApplyOutcome::Unchanged);
        }
        let total = buffer.len_bytes();
        if change.dirty.end > total {
            // 变更区间落在文本之外 → 过期/异常的 ChangeSet，不污染索引
            return Ok(ApplyOutcome::Unchanged);
        }
        let text = buffer.slice(0..total).to_string();
        let mtime_ms = self.disk_meta(&rel).map(|(_, m)| m).unwrap_or(0);
        let size = text.len() as u64;
        let out = self.upsert_text(&rel, &text, size, mtime_ms, true)?;
        self.set_version(&rel, change.version_after);
        Ok(out)
    }

    /// 调用方已经算好整篇新文本（CLI 批量 / 测试 / 转换器导入）。
    pub fn apply_text(&mut self, path: &str, text: &str) -> Result<ApplyOutcome> {
        let rel = normalize_rel(path);
        let (size, mtime_ms) = self.disk_meta(&rel).unwrap_or((text.len() as u64, 0));
        self.upsert_text(&rel, text, size, mtime_ms, true)
    }

    /// 从索引里摘掉一篇（文件被删除 / 移出工程）。
    pub fn remove_doc(&mut self, path: &str) -> Result<bool> {
        let rel = normalize_rel(path);
        let Some(id) = self.by_path.remove(&rel) else { return Ok(false) };
        let doc = self.docs[id as usize].take().expect("doc slot");
        let pairs = gram::sampled_pairs(&doc.text, self.opts.sample_mask);
        self.postings_remove(&pairs, id);
        self.total_chars -= doc.chars as u64;
        self.total_words -= doc.words as u64;
        self.free.push(id);
        let bytes = persist::encode_delete(&rel);
        self.push_delta(bytes)?;
        Ok(true)
    }

    fn is_stale(&self, rel: &str, change: &ChangeSet) -> bool {
        let Some(id) = self.by_path.get(rel).copied() else { return false };
        let Some(doc) = self.docs[id as usize].as_ref() else { return false };
        change.version_after != 0 && change.version_after <= doc.version
    }

    fn set_version(&mut self, rel: &str, version: u64) {
        if let Some(id) = self.by_path.get(rel).copied() {
            if let Some(doc) = self.docs[id as usize].as_mut() {
                doc.version = version;
            }
        }
    }

    fn disk_meta(&self, rel: &str) -> Option<(u64, i64)> {
        let p = join_rel(&self.root, rel).ok()?;
        let md = std::fs::metadata(p).ok()?;
        Some((md.len(), scan::mtime_ms(&md)))
    }

    /// 落一篇正文：内存 + 倒排 + 增量段（只碰这一篇）。
    fn upsert_text(
        &mut self,
        rel: &str,
        text: &str,
        size: u64,
        mtime_ms: i64,
        inflight: bool,
    ) -> Result<ApplyOutcome> {
        if rel.is_empty() {
            return Err(OrditexError::general("索引路径为空"));
        }
        if text.len() as u64 > self.opts.max_doc_bytes {
            let removed = self.remove_doc(rel)?;
            return Ok(if removed { ApplyOutcome::Removed } else { ApplyOutcome::Unchanged });
        }
        let rec = DocRecord {
            path: rel.to_string(),
            mtime_ms,
            size,
            hash: fnv1a64(text.as_bytes()),
            chars: text.chars().count() as u32,
            words: count_words(text),
            text: text.to_string(),
        };
        let outcome = self.outcome_for(&rec);
        if outcome == ApplyOutcome::Unchanged {
            self.store(rec, inflight);
            return Ok(ApplyOutcome::Unchanged);
        }
        let bytes = persist::encode_upsert(&rec);
        self.store(rec, inflight);
        self.push_delta(bytes)?;
        Ok(outcome)
    }

    /// 这条记录进库会是什么结果（不修改任何东西）。
    fn outcome_for(&self, rec: &DocRecord) -> ApplyOutcome {
        match self.by_path.get(&rec.path).copied() {
            None => ApplyOutcome::Added,
            Some(id) => match self.docs[id as usize].as_ref() {
                Some(d) if d.hash == rec.hash && d.text.len() == rec.text.len() => ApplyOutcome::Unchanged,
                _ => ApplyOutcome::Updated,
            },
        }
    }

    /// 把一条记录灌进内存（不写增量段）。
    fn store(&mut self, rec: DocRecord, inflight: bool) -> ApplyOutcome {
        let mask = self.opts.sample_mask;
        match self.by_path.get(&rec.path).copied() {
            Some(id) => {
                let mut doc = self.docs[id as usize].take().expect("doc slot");
                if doc.hash == rec.hash && doc.text.len() == rec.text.len() {
                    doc.mtime_ms = rec.mtime_ms;
                    doc.size = rec.size;
                    doc.inflight = inflight;
                    self.docs[id as usize] = Some(doc);
                    return ApplyOutcome::Unchanged;
                }
                let old_pairs = gram::sampled_pairs(&doc.text, mask);
                let new_pairs = gram::sampled_pairs(&rec.text, mask);
                // 只动真的变了的键：改一个字通常只影响 2~6 个二元组
                self.postings_diff(&old_pairs, &new_pairs, id);
                self.total_chars -= doc.chars as u64;
                self.total_words -= doc.words as u64;
                doc.text = rec.text.into_boxed_str();
                doc.mtime_ms = rec.mtime_ms;
                doc.size = rec.size;
                doc.hash = rec.hash;
                doc.chars = rec.chars;
                doc.words = rec.words;
                doc.inflight = inflight;
                self.total_chars += doc.chars as u64;
                self.total_words += doc.words as u64;
                self.docs[id as usize] = Some(doc);
                ApplyOutcome::Updated
            }
            None => {
                let id = self.alloc_id();
                let pairs = gram::sampled_pairs(&rec.text, mask);
                self.postings_add(&pairs, id);
                self.total_chars += rec.chars as u64;
                self.total_words += rec.words as u64;
                self.by_path.insert(rec.path.clone(), id);
                self.docs[id as usize] = Some(Doc {
                    path: rec.path,
                    text: rec.text.into_boxed_str(),
                    mtime_ms: rec.mtime_ms,
                    size: rec.size,
                    hash: rec.hash,
                    chars: rec.chars,
                    words: rec.words,
                    inflight,
                    version: 0,
                });
                ApplyOutcome::Added
            }
        }
    }

    fn alloc_id(&mut self) -> u32 {
        if let Some(id) = self.free.pop() {
            id
        } else {
            self.docs.push(None);
            (self.docs.len() - 1) as u32
        }
    }

    fn postings_add(&mut self, pairs: &[u64], id: u32) {
        for k in pairs {
            let list = self.postings.entry(*k).or_default();
            match list.binary_search(&id) {
                Ok(_) => {}
                Err(pos) => list.insert(pos, id),
            }
        }
    }

    /// 两条有序键集合的差量更新（只增删真正变了的倒排项）。
    fn postings_diff(&mut self, old: &[u64], new: &[u64], id: u32) {
        let (mut i, mut j) = (0usize, 0usize);
        while i < old.len() || j < new.len() {
            match (old.get(i), new.get(j)) {
                (Some(a), Some(b)) if a == b => {
                    i += 1;
                    j += 1;
                }
                (Some(a), Some(b)) if a < b => {
                    self.postings_remove_one(*a, id);
                    i += 1;
                }
                (Some(_), Some(b)) => {
                    self.postings_add_one(*b, id);
                    j += 1;
                }
                (Some(a), None) => {
                    self.postings_remove_one(*a, id);
                    i += 1;
                }
                (None, Some(b)) => {
                    self.postings_add_one(*b, id);
                    j += 1;
                }
                (None, None) => break,
            }
        }
    }

    fn postings_add_one(&mut self, key: u64, id: u32) {
        let list = self.postings.entry(key).or_default();
        if let Err(pos) = list.binary_search(&id) {
            list.insert(pos, id);
        }
    }

    fn postings_remove_one(&mut self, key: u64, id: u32) {
        let empty = match self.postings.get_mut(&key) {
            Some(list) => {
                if let Ok(pos) = list.binary_search(&id) {
                    list.remove(pos);
                }
                list.is_empty()
            }
            None => false,
        };
        if empty {
            self.postings.remove(&key);
        }
    }

    fn postings_remove(&mut self, pairs: &[u64], id: u32) {
        for k in pairs {
            let empty = match self.postings.get_mut(k) {
                Some(list) => {
                    if let Ok(pos) = list.binary_search(&id) {
                        list.remove(pos);
                    }
                    list.is_empty()
                }
                None => false,
            };
            if empty {
                self.postings.remove(k);
            }
        }
    }

    // ------------------------------------------------------------ 持久化

    /// 把内存里还没落盘的增量写进增量段（不 fsync：索引可重建）。
    pub fn flush(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if self.head.base.is_empty() {
            // 还没写过全量段：直接 checkpoint，别让 head 指向不存在的 base
            return self.checkpoint();
        }
        if self.head.deltas.is_empty() {
            self.head.deltas.push(persist::delta_name(self.head.generation));
        }
        let name = self.head.deltas.last().cloned().expect("非空");
        let bytes = std::mem::take(&mut self.pending);
        persist::append_delta(&self.dir, &name, &bytes)?;
        self.delta_bytes += bytes.len() as u64;
        self.head.docs = self.doc_count() as u32;
        self.head.chars = self.total_chars;
        self.head.saved_at = clock::rfc3339(std::time::SystemTime::now());
        persist::write_head(&self.dir, &self.head)?;
        self.dirty = false;
        Ok(())
    }

    /// 落盘（有改动才做 checkpoint）。
    pub fn save(&mut self) -> Result<()> {
        if self.dirty || !self.pending.is_empty() {
            self.checkpoint()?;
        }
        Ok(())
    }

    /// 写新一代替换全部旧段：`base-<gen+1>.idx` 原子写 → `head.json` 原子写 → 删老段。
    pub fn checkpoint(&mut self) -> Result<()> {
        let generation = self.head.generation + 1;
        let mut recs: Vec<RecordRef<'_>> = Vec::with_capacity(self.doc_count());
        for d in self.docs.iter().flatten() {
            recs.push(RecordRef {
                path: &d.path,
                mtime_ms: d.mtime_ms,
                size: d.size,
                hash: d.hash,
                chars: d.chars,
                words: d.words,
                text: &d.text,
            });
        }
        let base = persist::write_base_refs(&self.dir, generation, &recs)?;
        let mut head = Head::new(generation, base.clone(), recs.len() as u32, self.total_chars);
        head.saved_at = clock::rfc3339(std::time::SystemTime::now());
        persist::write_head(&self.dir, &head)?;
        // 只有新 head 已落盘，老段才可以删
        persist::cleanup(&self.dir, &[base]);
        self.head = head;
        self.pending.clear();
        self.delta_bytes = 0;
        self.dirty = false;
        Ok(())
    }

    fn push_delta(&mut self, bytes: Vec<u8>) -> Result<()> {
        self.pending.extend_from_slice(&bytes);
        self.dirty = true;
        if self.pending.len() >= self.opts.max_pending_bytes {
            self.flush()?;
        }
        if self.delta_bytes >= self.opts.max_delta_bytes {
            self.checkpoint()?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ 加载 / 重建 / 一致性

    fn clear(&mut self) {
        self.docs.clear();
        self.by_path.clear();
        self.free.clear();
        self.postings.clear();
        self.pending.clear();
        self.delta_bytes = 0;
        self.total_chars = 0;
        self.total_words = 0;
        self.dirty = false;
    }

    /// 从磁盘加载。返回「增量段是否尾部撕裂」。失败一律转成重建理由。
    fn load(&mut self) -> std::result::Result<bool, RebuildReason> {
        let head = match persist::read_head(&self.dir) {
            Ok(Some(h)) => h,
            Ok(None) => return Err(RebuildReason::Missing),
            Err(e) => return Err(RebuildReason::Damaged(e.message)),
        };
        let recs = match persist::read_base(&self.dir, &head.base) {
            Ok(r) => r,
            Err(e) => return Err(RebuildReason::Damaged(e.message)),
        };
        self.clear();
        self.head = head.clone();
        for rec in recs {
            self.store(rec, false);
        }
        let mut torn = false;
        for name in &head.deltas {
            match persist::read_delta(&self.dir, name) {
                Ok((recs, t)) => {
                    torn |= t;
                    for rec in recs {
                        match rec {
                            DeltaRec::Upsert(r) => {
                                self.store(r, false);
                            }
                            DeltaRec::Delete(p) => self.drop_in_memory(&p),
                        }
                    }
                }
                Err(e) => return Err(RebuildReason::Damaged(e.message)),
            }
        }
        Ok(torn)
    }

    fn drop_in_memory(&mut self, path: &str) {
        let rel = normalize_rel(path);
        let Some(id) = self.by_path.remove(&rel) else { return };
        if let Some(doc) = self.docs[id as usize].take() {
            let pairs = gram::sampled_pairs(&doc.text, self.opts.sample_mask);
            self.postings_remove(&pairs, id);
            self.total_chars -= doc.chars as u64;
            self.total_words -= doc.words as u64;
            self.free.push(id);
        }
    }

    /// 全量重建：扫盘 → 建索引 → checkpoint。索引损坏时走这里，绝不静默返回空结果。
    pub fn rebuild(&mut self) -> Result<RebuildStats> {
        self.rebuild_from_disk()
    }

    fn rebuild_from_disk(&mut self) -> Result<RebuildStats> {
        self.clear();
        let scan = scan::walk_docs(&self.root, &self.opts.exts);
        let mut st = RebuildStats { conflicts: scan.conflicts, ..Default::default() };
        let texts = read_many(&scan.docs, self.opts.max_doc_bytes, self.opts.read_threads);
        for (d, t) in scan.docs.iter().zip(texts.into_iter()) {
            match t {
                Some((text, _)) => {
                    let rec = DocRecord {
                        path: d.rel.clone(),
                        mtime_ms: d.mtime_ms,
                        size: d.size,
                        hash: fnv1a64(text.as_bytes()),
                        chars: text.chars().count() as u32,
                        words: count_words(&text),
                        text,
                    };
                    self.store(rec, false);
                    st.docs += 1;
                }
                None => st.skipped += 1,
            }
        }
        self.checkpoint()?;
        st.chars = self.total_chars;
        Ok(st)
    }

    /// 「索引 ↔ 磁盘」一致性检查并修复：
    /// 磁盘新增 → 补索引；磁盘改动 → 重算这篇；磁盘删除 → 摘掉；读不出的跳过。
    pub fn sync_from_disk(&mut self, mode: SyncMode) -> Result<SyncReport> {
        let t0 = Instant::now();
        let scan = scan::walk_docs(&self.root, &self.opts.exts);
        let mut rep = SyncReport { conflicts: scan.conflicts, ..Default::default() };

        let on_disk: HashMap<&str, &DiskDoc> = scan.docs.iter().map(|d| (d.rel.as_str(), d)).collect();

        // 1) 索引里有、磁盘上没有 → 摘掉
        let gone: Vec<String> = self
            .by_path
            .keys()
            .filter(|p| !on_disk.contains_key(p.as_str()))
            .cloned()
            .collect();
        for rel in gone {
            if self.remove_doc(&rel)? {
                rep.removed += 1;
            }
        }

        // 2) 磁盘上有 → 新增 / 比对 / 修复
        for d in &scan.docs {
            match self.by_path.get(&d.rel).copied() {
                None => match scan::read_text(&d.path, self.opts.max_doc_bytes) {
                    Some((text, size)) => {
                        let rec = DocRecord {
                            path: d.rel.clone(),
                            mtime_ms: d.mtime_ms,
                            size,
                            hash: fnv1a64(text.as_bytes()),
                            chars: text.chars().count() as u32,
                            words: count_words(&text),
                            text,
                        };
                        self.store(rec, false);
                        self.dirty = true;
                        rep.added += 1;
                    }
                    None => rep.skipped += 1,
                },
                Some(id) => {
                    let (meta_same, inflight, hash) = {
                        let doc = self.docs[id as usize].as_ref().expect("doc slot");
                        (doc.size == d.size && doc.mtime_ms == d.mtime_ms, doc.inflight, doc.hash)
                    };
                    if meta_same && mode == SyncMode::Fast {
                        continue;
                    }
                    if inflight && mode == SyncMode::Fast {
                        rep.dirty_skipped += 1;
                        continue;
                    }
                    match scan::read_text(&d.path, self.opts.max_doc_bytes) {
                        Some((text, size)) => {
                            let new_hash = fnv1a64(text.as_bytes());
                            if new_hash == hash {
                                // 内容没变，只是元数据变了（touch）
                                if let Some(doc) = self.docs[id as usize].as_mut() {
                                    doc.mtime_ms = d.mtime_ms;
                                    doc.size = size;
                                    doc.inflight = false;
                                }
                                self.dirty = true;
                                rep.touched += 1;
                            } else {
                                let rec = DocRecord {
                                    path: d.rel.clone(),
                                    mtime_ms: d.mtime_ms,
                                    size,
                                    hash: new_hash,
                                    chars: text.chars().count() as u32,
                                    words: count_words(&text),
                                    text,
                                };
                                self.store(rec, false);
                                self.dirty = true;
                                rep.updated += 1;
                            }
                        }
                        None => rep.skipped += 1,
                    }
                }
            }
        }
        rep.docs = self.doc_count();
        rep.elapsed_ms = t0.elapsed().as_millis() as u64;
        Ok(rep)
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        // 尽力而为：把增量写下去（失败也不 panic，索引本来就可以重建）
        let _ = self.flush();
    }
}

fn fixed_anything(rep: &OpenReport) -> bool {
    rep.docs_added + rep.docs_updated + rep.docs_removed + rep.docs_touched > 0
}

/// 并行读正文（读文件是建库的主要成本；顺序读 10 万个小文件太慢）。
fn read_many(docs: &[DiskDoc], max_bytes: u64, threads: usize) -> Vec<Option<(String, u64)>> {
    let n = docs.len();
    let auto = std::thread::available_parallelism().map(|v| v.get()).unwrap_or(4).min(16);
    let threads = if threads == 0 { auto } else { threads }.max(1).min(n.max(1));
    if threads <= 1 || n < 64 {
        return docs.iter().map(|d| scan::read_text_sized(&d.path, d.size, max_bytes)).collect();
    }
    let chunk = n.div_ceil(threads);
    let mut out: Vec<Option<(String, u64)>> = vec![None; n];
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(threads);
        for (i, part) in docs.chunks(chunk).enumerate() {
            let base = i * chunk;
            handles.push(scope.spawn(move || {
                let mut local: Vec<(usize, Option<(String, u64)>)> = Vec::with_capacity(part.len());
                for (j, d) in part.iter().enumerate() {
                    local.push((base + j, scan::read_text_sized(&d.path, d.size, max_bytes)));
                }
                local
            }));
        }
        for h in handles {
            if let Ok(local) = h.join() {
                for (i, v) in local {
                    out[i] = v;
                }
            }
        }
    });
    out
}






