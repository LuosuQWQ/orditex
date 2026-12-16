//! WAL：`.orditex/wal/<slug>.wal`，JSON Lines，只追加、不改已有行。
//!
//! - 一次编辑 > [`WAL_INLINE_LIMIT`]（64 KiB）时不写 WAL，由调用方整篇落盘；
//! - 整篇落盘成功后删除整个 WAL 文件（不是截断）；
//! - 启动重放按 `seq` 顺序 `replace(start..end, text)`；
//! - 崩溃留下的半行 JSON：**打开时把文件截断到最后一条完整记录**（以前只是"跳过"，
//!   于是下一条编辑会粘在半行后面，两条一起废掉）。
//!
//! ## 为什么要有内存里的写通道（2026-12-14）
//!
//! 以前每敲一个字：整篇读 WAL 文件 → 逐行 JSON 解析（只为算出下一个 `seq`）
//! → open + write + `sync_data`。文件越长越慢，是 O(n²) 加每键一次 fsync。
//! 现在是**每篇文档一条通道**：打开时扫一遍（顺便截断残尾），之后 `seq` 在内存里累加，
//! 每次编辑只 `write_all` 一行；`sync_data` 按 200ms 节流，保存/关闭时强制同步。
//!
//! 耐久性：进程被杀（`taskkill /F`）不会丢——数据已进操作系统缓存；
//! **断电**最多丢最后一次 fsync 之后的编辑。fsync 有三处触发：
//!
//! 1. 每 200ms 的节流（持续打字时）；
//! 2. 保存前（`DocIo::save` 会中止在 fsync 失败上，见 ST-06）；
//! 3. **打字停下来 250ms** 的空闲补一次（`DocIo::idle_sync`，DS-13）。
//!
//! 所以「停手之后最多丢 250ms」现在成立；在此之前的表述只在持续打字时成立。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use orditex_core::layout::{doc_slug, WalRecord};
use orditex_core::{ErrCode, OrditexError, Result};

use crate::atomic::{remove_file, write_atomic};
use crate::clock;
use crate::encoding;
use crate::util::{ensure_dir, fnv1a64, io_error, join_rel, normalize_rel, read_bytes};

/// 超过此字节数的单次编辑直接整篇落盘，不写 WAL（契约 03 §3）。
pub const WAL_INLINE_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalAppend {
    /// 已追加（含分配到的 seq）。
    Recorded(WalRecord),
    /// 编辑过大：调用方应整篇落盘（WAL 未写入）。
    FullFlushRequired { bytes: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRecord {
    pub seq: u64,
    pub reason: String,
}

/// 重放结果的语义分类：**空文本也可能是合法恢复结果**（全选删除后崩溃），必须与「没有记录」区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayOutcome {
    /// WAL 里没有任何可应用记录（也没有已落盘记录）。
    NoRecords,
    /// 有记录且成功应用，最终正文为空——这是「删到空稿」的有效恢复，不是未重放。
    ReplayedEmpty,
    /// 有记录且成功应用，最终正文非空。
    ReplayedNonEmpty,
    /// 只有已经落盘、留作水印核对的记录。
    AlreadyApplied,
    /// 有记录但偏移非法被跳过，没有实际应用。
    SkippedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub text: String,
    /// NoRecords / ReplayedEmpty / ReplayedNonEmpty / AlreadyApplied / SkippedOnly。
    pub outcome: ReplayOutcome,
    /// 成功应用的记录数。
    pub applied: usize,
    /// 未应用（偏移非法 / 非字符边界 / 文档不符）的记录。
    pub skipped: Vec<SkippedRecord>,
    /// 这次**没有**再应用、因为正文里已经有的记录数（见 [`Wal::mark_applied`]）。
    pub already_applied: usize,
}

impl Replay {
    /// 是否真的从 WAL 恢复了编辑（包括合法恢复为空文档）。
    pub fn recovered(&self) -> bool {
        self.applied > 0
    }
    /// 是否属于「合法重放后正文为空」：调用方不得用 `text.is_empty()` 判断未重放。
    pub fn recovered_empty(&self) -> bool {
        self.outcome == ReplayOutcome::ReplayedEmpty
    }
}

/// 正文已落盘的证据：`.applied` 水印，记「落盘内容的 hash + 已经覆盖到哪一条 seq」。
///
/// 保存是「写正文 → 删 WAL」两步。删 WAL 会失败（杀毒 / OneDrive / 别的进程占着 `.wal` 句柄），
/// 这时 WAL 还留在盘上，下次打开会把**已经落盘**的编辑再放一遍（DS-02：正文 `XHEAD` 变成 `XXHEAD`）。
/// 水印是个新建文件，不受 `.wal` 句柄共享冲突影响；重放前比对磁盘文本 hash 就能认出这份 WAL 已经应用过。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Applied {
    hash: u64,
    seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalRecovery {
    /// 该文档里被跳过的记录数（>0 表示有编辑没能重放，调用方必须提示用户）
    pub dropped: usize,
    pub doc: String,
    pub records: usize,
    pub applied: usize,
    /// 正文里已经有的记录数（上次保存写成功、WAL 没删掉，见 [`Wal::mark_applied`]）。
    pub already_applied: usize,
    pub skipped: usize,
    pub wal_files_removed: usize,
}

/// 每篇文档一条写通道：文件句柄 + 已分配到的 seq + 上次 fsync 的时刻。
#[derive(Debug)]
struct Channel {
    file: std::fs::File,
    seq: u64,
    last_sync: std::time::Instant,
}

type ChannelKey = (PathBuf, String);

static CHANNELS: std::sync::Mutex<Option<std::collections::HashMap<ChannelKey, Channel>>> =
    std::sync::Mutex::new(None);

/// `sync_data` 的节流间隔：每键都 fsync 会明显卡手，200ms 是"断电最多丢这么点"的取舍
const SYNC_EVERY: std::time::Duration = std::time::Duration::from_millis(200);

/// WAL 文件集合，锚定在工程根（`<root>/.orditex/wal`）。
#[derive(Debug, Clone)]
pub struct Wal {
    root: PathBuf,
}

impl Wal {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self { root: project_root.as_ref().to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(".orditex").join("wal")
    }

    pub fn path_for(&self, doc: &str) -> PathBuf {
        self.dir().join(format!("{}.wal", doc_slug(&normalize_rel(doc))))
    }

    /// slug 撞名时的备用文件：`<slug>-<fnv8>.wal`（只有真撞了才会用到）。
    ///
    /// `doc_slug` 把 `/` 折成 `-`、空白折成 `_`，于是 `a/b.md` 与 `a-b.md` 会算成同一个 slug。
    /// 以前这种情况 `open_channel` 直接报 `Conflict`，那篇文档就**永远拿不到写通道**、零 WAL（ST-10）。
    fn conflict_path_for(&self, doc: &str) -> PathBuf {
        let rel = normalize_rel(doc);
        let h = (fnv1a64(rel.as_bytes()) & 0xffff_ffff) as u32;
        self.dir().join(format!("{}-{h:08x}.wal", doc_slug(&rel)))
    }

    /// 这篇文档**当前**的 WAL 文件：备用文件存在就用它（说明 slug 撞了）。
    fn active_path(&self, doc: &str) -> PathBuf {
        let alt = self.conflict_path_for(doc);
        if alt.exists() {
            alt
        } else {
            self.path_for(doc)
        }
    }

    /// 水印文件路径（跟当前 WAL 文件同名，只换扩展名）。
    pub fn applied_path(&self, doc: &str) -> PathBuf {
        self.active_path(doc).with_extension("applied")
    }

    /// 记下「正文已经落盘到 `hash`、覆盖到 `seq`」。必须在删 WAL **之前**调用。
    ///
    /// 删 WAL 失败时，这个水印就是下次打开「别再重放一遍」的唯一依据（DS-02）。
    pub fn mark_applied(&self, doc: &str, hash: u64, seq: u64) -> Result<()> {
        if seq == 0 {
            return Ok(());
        }
        ensure_dir(&self.dir())?;
        let mark = Applied { hash, seq };
        let mut line = serde_json::to_string(&mark)
            .map_err(|e| OrditexError::general(format!("WAL 水印序列化失败: {e}")))?;
        line.push('\n');
        write_atomic(&self.applied_path(doc), line.as_bytes())
    }
    
    fn read_applied(&self, doc: &str) -> Option<Applied> {
        let bytes = read_bytes(&self.applied_path(doc)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// 这份 WAL 已经落到正文文件里的上界：只有磁盘文本 hash 对得上时才认。
    ///
    /// 对不上说明正文被外部改过（或者在别处恢复过），水印不能作数——宁可多放一遍也不假装已应用。
    fn applied_upto(&self, doc: &str, base_text: &str) -> u64 {
        match self.read_applied(doc) {
            Some(m) if m.hash == fnv1a64(base_text.as_bytes()) => m.seq,
            _ => 0,
        }
    }

    /// 当前 WAL 里最大的 `seq`（没有记录就是 0）。内存通道优先，避免再读一遍文件。
    pub fn last_seq(&self, doc: &str) -> u64 {
        let key: ChannelKey = (self.root.clone(), normalize_rel(doc));
        {
            let guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(map) = guard.as_ref() {
                if let Some(ch) = map.get(&key) {
                    return ch.seq;
                }
            }
        }
        read_records(&self.active_path(doc))
            .map(|p| p.records.iter().map(|r| r.seq).max().unwrap_or(0))
            .unwrap_or(0)
    }

    /// 追加一条编辑记录。`text` 超过 64 KiB 时返回 [`WalAppend::FullFlushRequired`]。
    pub fn append(&self, doc: &str, start: usize, end: usize, text: &str) -> Result<WalAppend> {
        self.append_at(doc, start, end, text, &clock::rfc3339(clock::now()))
    }

    pub fn append_at(
        &self,
        doc: &str,
        start: usize,
        end: usize,
        text: &str,
        ts: &str,
    ) -> Result<WalAppend> {
        let doc = normalize_rel(doc);
        if end < start {
            return Err(OrditexError::out_of_range(format!(
                "WAL 编辑区间非法: {start}..{end}（{doc}）"
            )));
        }
        if text.len() > WAL_INLINE_LIMIT {
            return Ok(WalAppend::FullFlushRequired { bytes: text.len() });
        }
        ensure_dir(&self.dir())?;
        let path = self.active_path(&doc);
        let key: ChannelKey = (self.root.clone(), doc.clone());

        let mut guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        let map = guard.get_or_insert_with(std::collections::HashMap::new);
        if !map.contains_key(&key) {
            // 第一次碰这篇文档：扫一遍现有 WAL（顺便截断崩溃留下的残尾），再开句柄
            let (file, seq) = self.open_channel_for(&doc)?;
            map.insert(key.clone(), Channel { file, seq, last_sync: std::time::Instant::now() });
        }
        let ch = map.get_mut(&key).expect("channel just inserted");
        let next_seq = ch.seq + 1;
        let record = WalRecord {
            seq: next_seq,
            doc: doc.clone(),
            start,
            end,
            text: text.to_string(),
            ts: ts.to_string(),
        };
        let line = encode_wal_line(&record)?;
        // 每次编辑都写进**操作系统缓存**（进程被杀也不丢），fsync 按 200ms 节流。
        // WAL-M01：部分写/写失败绝不能提交 seq 后继续在同通道追加（否则下一条粘在残片后）；失败立即废掉通道，原始残片保留供恢复。
        use std::io::Write;
        if let Err(e) = ch.file.write_all(&line) {
            map.remove(&key);
            return Err(io_error(&path, e));
        }
        ch.seq = next_seq;
        if ch.last_sync.elapsed() >= SYNC_EVERY {
            // 节流 fsync：这一步失败先不打断输入，但**不更新 `last_sync`**（下次立刻重试），
            // 保存前的 `sync()` 才是硬关卡（ST-06）。
            let _ = sync_channel(ch, &path);
        }
        Ok(WalAppend::Recorded(record))
    }

    /// 把某篇文档的通道 fsync 一次（保存前调用，保证「写盘前 WAL 已经落盘」）。
    ///
    /// **失败要报**（ST-06）：以前 `let _ = sync_data()` 吞掉错误、还照样更新 `last_sync`，
    /// 于是 200ms 内不再重试，`DocIo::save` 那句「写盘前 WAL 已落盘」的承诺根本不成立。
    pub fn sync(&self, doc: &str) -> Result<()> {
        let key: ChannelKey = (self.root.clone(), normalize_rel(doc));
        let path = self.path_for(doc);
        let mut guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = guard.as_mut() {
            if let Some(ch) = map.get_mut(&key) {
                sync_channel(ch, &path)?;
            }
        }
        Ok(())
    }

    /// 所有通道都 fsync 一次（退出前调用）。返回第一个失败的错误。
    pub fn sync_all(&self) -> Result<()> {
        let mut guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        let mut first_err: Option<OrditexError> = None;
        if let Some(map) = guard.as_mut() {
            for (key, ch) in map.iter_mut() {
                let path = self.path_for(&key.1);
                if let Err(e) = sync_channel(ch, &path) {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// 读取某文档的 WAL 记录（按 seq 升序）。损坏/撕裂/校验失败返回明确错误且不修改原文件。
    pub fn read(&self, doc: &str) -> Result<Vec<WalRecord>> {
        self.sync(doc)?;
        let path = self.active_path(doc);
        Ok(read_records(&path)?.records)
    }

    pub fn pending(&self, doc: &str) -> Result<usize> {
        Ok(self.read(doc)?.len())
    }

    /// 在 `base_text` 上按 seq 重放；不做落盘。
    pub fn replay(&self, doc: &str, base_text: &str) -> Result<Replay> {
        let doc = normalize_rel(doc);
        let records = self.read(&doc)?;
        let mut out = base_text.to_string();
        let mut applied = 0usize;
        let mut skipped = Vec::new();
        // 上次保存已经把这条（及更早的）写进正文了，只是没删掉 WAL：别再放一遍（DS-02）
        let upto = self.applied_upto(&doc, base_text);
        let mut already = 0usize;
        for rec in records {
            if rec.seq <= upto {
                already += 1;
                continue;
            }
            let reason = if normalize_rel(&rec.doc) != doc {
                Some(format!("记录属于 {:?}", rec.doc))
            } else if rec.end < rec.start {
                Some(format!("区间非法 {}..{}", rec.start, rec.end))
            } else if rec.end > out.len() {
                Some(format!("偏移越界 {} > {}", rec.end, out.len()))
            } else if !out.is_char_boundary(rec.start) || !out.is_char_boundary(rec.end) {
                Some(format!("偏移不在字符边界 {}..{}", rec.start, rec.end))
            } else {
                None
            };
            match reason {
                Some(reason) => {
                    // WAL-M01：一旦某条记录偏移/结构不确定，后续记录可能基于缺失此编辑的版本计算偏移；
                    // 不继续应用后面的「合法」记录，保留原 WAL 报给调用方。
                    skipped.push(SkippedRecord { seq: rec.seq, reason });
                    break;
                }
                None => {
                    out.replace_range(rec.start..rec.end, &rec.text);
                    applied += 1;
                }
            }
        }
        let outcome = if applied > 0 {
            if out.is_empty() { ReplayOutcome::ReplayedEmpty } else { ReplayOutcome::ReplayedNonEmpty }
        } else if !skipped.is_empty() {
            ReplayOutcome::SkippedOnly
        } else if already > 0 {
            ReplayOutcome::AlreadyApplied
        } else {
            ReplayOutcome::NoRecords
        };
        Ok(Replay { text: out, outcome, applied, skipped, already_applied: already })
    }

    /// 打开（必要时新建）这篇文档的写通道。slug 撞名时退到带哈希的备用文件（ST-10）。
    fn open_channel_for(&self, doc: &str) -> Result<(std::fs::File, u64)> {
        match open_channel(&self.path_for(doc), doc) {
            Err(e) if e.code == ErrCode::Conflict => {
                let alt = self.conflict_path_for(doc);
                open_channel(&alt, doc)
            }
            other => other,
        }
    }

    /// 关掉某篇文档的写通道（**不删 WAL 文件**）。
    ///
    /// 关标签 / 关文档时调用：以前只有 `cleanup`（保存后删 WAL）会移除通道，
    /// 于是每篇编辑过的文档在 `CHANNELS` 里常驻一个 `File` 句柄，直到进程退出；
    /// Windows 上这些句柄还会挡住删目录/改名（ST-23）。
    pub fn close_channel(&self, doc: &str) {
        let key: ChannelKey = (self.root.clone(), normalize_rel(doc));
        let mut guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = guard.as_mut() {
            if let Some(ch) = map.remove(&key) {
                let _ = ch.file.sync_data();
            }
        }
    }

    /// 某篇文档的写通道是否还开着（验收/泄漏排查用；按 (root, doc) 查，不受并行用例干扰）。
    pub fn has_channel(root: &Path, doc: &str) -> bool {
        let key: ChannelKey = (root.to_path_buf(), normalize_rel(doc));
        let guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|m| m.contains_key(&key)).unwrap_or(false)
    }

    /// 删除整个 WAL 文件；不存在也返回 Ok。返回是否真的删除了。
    ///
    /// 先丢掉内存通道（关掉句柄），否则 Windows 上删不掉被别人打开的文件。
    pub fn cleanup(&self, doc: &str) -> Result<bool> {
        let key: ChannelKey = (self.root.clone(), normalize_rel(doc));
        {
            let mut guard = CHANNELS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(map) = guard.as_mut() {
                if let Some(ch) = map.remove(&key) {
                    let _ = ch.file.sync_data();
                }
            }
        }
        let path = self.active_path(doc);
        let existed = path.exists();
        remove_file(&path)?;
        // 水印跟着 WAL 一起清：留着它，下一份新 WAL 的 seq 从 1 重新开始，会被旧水印误判成「已应用」
        let _ = remove_file(&self.applied_path(doc));
        Ok(existed)
    }

    /// 列出所有 `.wal` 文件。
    pub fn list_files(&self) -> Result<Vec<PathBuf>> {
        let dir = self.dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| io_error(&dir, e))? {
            let entry = entry.map_err(|e| io_error(&dir, e))?;
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("wal") {
                out.push(p);
            }
        }
        out.sort();
        Ok(out)
    }

    /// 扫描并重放所有 WAL 到磁盘，成功后删除对应 WAL 文件。
    ///
    /// 先对整个文件做**只读预演**：只要有一条记录偏移非法，就整份文件都不落盘、
    /// 不删除，避免「应用了一半又重放」导致重复插入。
    pub fn replay_all(&self) -> Result<Vec<WalRecovery>> {
        let mut recoveries = Vec::new();
        for file in self.list_files()? {
            let parsed = read_records(&file)?;
            if parsed.records.is_empty() {
                remove_file(&file)?;
                continue;
            }
            // 正常一个文件只对应一个 doc；仍按 doc 分组处理。
            let mut by_doc: BTreeMap<String, Vec<WalRecord>> = BTreeMap::new();
            for r in parsed.records {
                by_doc.entry(normalize_rel(&r.doc)).or_default().push(r);
            }

            // 第一遍：只读预演，生成待写内容。
            let mut prepared: Vec<(PathBuf, Vec<u8>, WalRecovery, u64, u64)> = Vec::new();
            let mut all_ok = true;
            for (doc, mut records) in by_doc {
                records.sort_by_key(|r| r.seq);
                let abs = match join_rel(&self.root, &doc) {
                    Ok(p) => p,
                    Err(_) => {
                        all_ok = false;
                        break;
                    }
                };
                let (mut text, enc, bom) = if abs.exists() {
                    let bytes = read_bytes(&abs)?;
                    let decoded = encoding::decode(&bytes);
                    if decoded.encoding == encoding::TextEncoding::Unknown {
                        all_ok = false;
                        break;
                    }
                    (decoded.text, decoded.encoding, decoded.had_bom)
                } else {
                    (String::new(), encoding::TextEncoding::Utf8, false)
                };
                let mut applied = 0usize;
                let mut skipped = 0usize;
                // 同上：已经落盘的记录不再重放（DS-02）
                let upto = self.applied_upto(&doc, &text);
                let mut already = 0usize;
                for r in &records {
                    if r.seq <= upto {
                        already += 1;
                        continue;
                    }
                    if r.end < r.start
                        || r.end > text.len()
                        || !text.is_char_boundary(r.start)
                        || !text.is_char_boundary(r.end)
                    {
                        skipped += 1;
                        all_ok = false;
                        break;
                    }
                    text.replace_range(r.start..r.end, &r.text);
                    applied += 1;
                }
                if skipped > 0 {
                    all_ok = false;
                    // 有编辑没能重放：把这件事报出去，不能静默（C-04）
                    recoveries.push(WalRecovery {
                        dropped: skipped,
                        doc: doc.clone(),
                        records: records.len(),
                        applied,
                        already_applied: already,
                        skipped,
                        wal_files_removed: 0,
                    });
                    break;
                }
                let bytes = match encoding::encode(&text, enc, bom) {
                    Ok(b) => b,
                    Err(_) => {
                        all_ok = false;
                        break;
                    }
                };
                let n = records.len();
                prepared.push((
                    abs,
                    bytes,
                    WalRecovery {
                        dropped: 0,
                        doc: doc.clone(),
                        records: n,
                        applied,
                        already_applied: already,
                        skipped: 0,
                        wal_files_removed: 1,
                    },
                    fnv1a64(text.as_bytes()),
                    records.iter().map(|r| r.seq).max().unwrap_or(0),
                ));
            }

            if !all_ok {
                // 有失败：不写、不删 WAL（下次还能再试），但必须把 dropped 报给上层。
                continue;
            }
            // 第二遍：全部落盘后才删 WAL。
            for (abs, bytes, recovery, hash, seq) in prepared {
                write_atomic(&abs, &bytes)?;
                // 先留水印再删 WAL：删失败时下次打开不能把同一批编辑再放一遍（DS-02）。
                // 水印写不进去也不能拦住「WAL 已经应用过」这件事——下面照样删，删不掉才算真失败。
                let _ = self.mark_applied(&recovery.doc, hash, seq);
                recoveries.push(recovery);
            }
            remove_file(&file)?;
        }
        Ok(recoveries)
    }
}

/// 打开一篇文档的 WAL 通道：扫一遍找 `seq`，顺手把崩溃留下的残尾截掉。
///
/// 为什么必须截断：以前只是在重放时"跳过"坏行，但文件里那半行还在，
/// 下一条编辑追加进去就粘在半行后面 —— 两条记录一起作废。截到最后一个完整的 `\n`
/// 之后，后续追加才是干净的。
///
/// 顺带做 slug 冲突检查（同一个文件名可能对应两个不同文档）：只在打开时做一次，
/// 不再像以前那样每条编辑都全量读一遍。
/// fsync 一条通道。失败时**不更新 `last_sync`**（下次编辑会立刻重试）。
///
/// `ORDITEX_TEST_WAL_SYNC_FAIL`：测试钩子，把 fsync 稳定地打成失败（真实环境里只有
/// 坏盘 / 杀毒软件锁定才会偶发失败，造不出来）。只在 debug 构建里生效。
fn sync_channel(ch: &mut Channel, path: &Path) -> Result<()> {
    if cfg!(debug_assertions) && std::env::var_os("ORDITEX_TEST_WAL_SYNC_FAIL").is_some() {
        return Err(OrditexError::general(format!("WAL fsync 失败（测试注入）：{}", path.display())));
    }
    ch.file.sync_data().map_err(|e| io_error(path, e))?;
    ch.last_sync = std::time::Instant::now();
    Ok(())
}

fn open_channel(path: &Path, doc: &str) -> Result<(std::fs::File, u64)> {
    use std::io::{Seek, SeekFrom};
    let mut seq = 0u64;
    if path.exists() {
        let bytes = read_bytes(path)?;
        // WAL-M01：先严格校验整份现有 WAL。任何坏行/残尾/校验失败都拒绝打开写通道，
        // 不再「截掉残尾继续追加」——那会销毁唯一恢复证据。
        let records = parse_wal_bytes(path, &bytes)?;
        for r in &records {
            if normalize_rel(&r.doc) != doc {
                return Err(OrditexError::conflict(format!(
                    "WAL slug 冲突：{} 同时对应 {:?} 与 {:?}",
                    path.display(),
                    r.doc,
                    doc
                )));
            }
            seq = seq.max(r.seq);
        }
    }
    // 全新的 WAL（之前没有 / 是空文件）：上一轮留下的水印必须清掉。
    let fresh = !path.exists() || std::fs::metadata(path).map(|m| m.len() == 0).unwrap_or(true);
    if fresh {
        let _ = std::fs::remove_file(path.with_extension("applied"));
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| io_error(path, e))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    file.seek(SeekFrom::Start(len)).map_err(|e| io_error(path, e))?;
    Ok((file, seq))
}

#[derive(Debug, Default)]
struct ParsedWal {
    records: Vec<WalRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WalFrame {
    v: u8,
    record: WalRecord,
    checksum: u64,
}

const WAL_FRAME_VERSION: u8 = 1;

fn wal_record_checksum(record: &WalRecord) -> Result<u64> {
    let canonical = serde_json::to_vec(record)
        .map_err(|e| OrditexError::general(format!("WAL 校验序列化失败: {e}")))?;
    Ok(fnv1a64(&canonical))
}

fn encode_wal_line(record: &WalRecord) -> Result<Vec<u8>> {
    let checksum = wal_record_checksum(record)?;
    let frame = WalFrame { v: WAL_FRAME_VERSION, record: record.clone(), checksum };
    let mut line = serde_json::to_string(&frame)
        .map_err(|e| OrditexError::general(format!("WAL 序列化失败: {e}")))?;
    line.push('\n');
    Ok(line.into_bytes())
}

fn wal_corrupt(path: &Path, line: usize, offset: usize, reason: &str) -> OrditexError {
    OrditexError::hash_mismatch(format!(
        "WAL corrupt / needs recovery：{} 第 {line} 条记录（字节偏移 {offset}）{reason}；已停止后续重放，原始 WAL 完整保留，未删除或改写",
        path.display()
    ))
}

/// 严格解析 WAL：每条必须是**以换行结尾的完整帧**（带版本+校验和）；兼容历史无帧纯 WalRecord JSON 行（仍须完整换行且可解析）。
/// 遇到第一条坏/残/校验不符记录立即停止并返回 Err；不会读取后续行，更不会改写文件。
fn parse_wal_bytes(path: &Path, bytes: &[u8]) -> Result<Vec<WalRecord>> {
    use serde::Deserialize;
    let mut records = Vec::new();
    let mut start = 0usize;
    let mut line_no = 0usize;
    while start < bytes.len() {
        line_no += 1;
        let Some(rel) = bytes[start..].iter().position(|b| *b == b'\n') else {
            return Err(wal_corrupt(path, line_no, start, "残余半行（缺少换行 framing）"));
        };
        let raw = &bytes[start..start + rel];
        if raw.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(wal_corrupt(path, line_no, start, "空白/残缺记录帧"));
        }
        let text = std::str::from_utf8(raw)
            .map_err(|_| wal_corrupt(path, line_no, start, "非法 UTF-8 字节"))?;
        let value: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| wal_corrupt(path, line_no, start, &format!("JSON 解析失败（{e}）")))?;
        if value.get("record").is_some() || value.get("checksum").is_some() || value.get("v").is_some() {
            let frame = WalFrame::deserialize(&value)
                .map_err(|e| wal_corrupt(path, line_no, start, &format!("校验收据结构非法（{e}）")))?;
            if frame.v != WAL_FRAME_VERSION {
                return Err(wal_corrupt(path, line_no, start, &format!("不支持的 WAL 帧版本 {}", frame.v)));
            }
            let want = wal_record_checksum(&frame.record)?;
            if frame.checksum != want {
                return Err(wal_corrupt(path, line_no, start, &format!("checksum 不符（记录 {:016x} != 实算 {:016x}）", frame.checksum, want)));
            }
            records.push(frame.record);
        } else {
            // 向后兼容旧版本已落盘的完整 JSON 行；内容仍受完整换行/UTF-8/字段类型校验。
            let r = WalRecord::deserialize(&value)
                .map_err(|e| wal_corrupt(path, line_no, start, &format!("旧式记录字段非法（{e}）")))?;
            records.push(r);
        }
        start += rel + 1;
    }
    records.sort_by_key(|r| r.seq);
    Ok(records)
}

fn read_records(path: &Path) -> Result<ParsedWal> {
    if !path.exists() {
        return Ok(ParsedWal::default());
    }
    let bytes = read_bytes(path)?;
    let records = parse_wal_bytes(path, &bytes)?;
    Ok(ParsedWal { records })
}
/// 便捷函数：把一条编辑写进 WAL 或提示整篇落盘。
pub fn append_or_flush(
    wal: &Wal,
    doc: &str,
    start: usize,
    end: usize,
    text: &str,
) -> Result<WalAppend> {
    match wal.append(doc, start, end, text)? {
        WalAppend::Recorded(r) => Ok(WalAppend::Recorded(r)),
        WalAppend::FullFlushRequired { bytes } => {
            if bytes > u32::MAX as usize {
                return Err(OrditexError::new(
                    ErrCode::OutOfRange,
                    format!("单次编辑 {bytes} 字节过大"),
                ));
            }
            Ok(WalAppend::FullFlushRequired { bytes })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::remove_dir_all_force;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("wal-{tag}-{}", std::process::id()));
        remove_dir_all_force(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// WAL-M01：崩溃留下的半行绝不能被静默截掉/继续追加——必须报 Corrupt/NeedsRecovery 并保留原始字节。
    #[test]
    fn torn_tail_is_refused_and_preserved_not_truncated_or_glued() {
        let dir = tmpdir("torn");
        let wal = Wal::new(&dir);
        wal.append_at("a.md", 0, 0, "一", "t1").unwrap();
        wal.append_at("a.md", 0, 0, "二", "t2").unwrap();
        wal.close_channel("a.md");
        let path = wal.path_for("a.md");
        let mut data = std::fs::read(&path).unwrap();
        data.extend_from_slice(b"{\"v\":1,\"record\":{\"seq\":3,\"doc\":\"a.md\",\"st");
        std::fs::write(&path, &data).unwrap();

        let err = wal.append_at("a.md", 0, 0, "三", "t3").unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch, "撕裂 WAL 必须报损坏: {err}");
        assert!(err.message.contains("corrupt") || err.message.contains("needs recovery"));
        assert!(err.message.contains("原始 WAL 完整保留"));
        assert_eq!(std::fs::read(&path).unwrap(), data, "拒绝继续写后原文件（含残尾）逐字节不变，不被截断");
        let err = wal.replay("a.md", "").unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch);
        assert_eq!(std::fs::read(&path).unwrap(), data, "重放失败也不得删/改唯一证据");
        assert!(wal.list_files().unwrap().contains(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 追加不能再是 O(n²)：以前每条编辑整篇读一遍 WAL，5000 条会慢到肉眼可见。
    #[test]
    fn appending_thousands_of_edits_stays_fast() {
        let dir = tmpdir("perf");
        let wal = Wal::new(&dir);
        let t0 = std::time::Instant::now();
        for i in 0..5000 {
            wal.append_at("big.md", i, i, "x", "t").unwrap();
        }
        let dt = t0.elapsed();
        assert!(dt.as_secs_f64() < 3.0, "5000 条编辑花了 {dt:?}，又回到 O(n²) 了？");
        let n = wal.read("big.md").unwrap().len();
        assert_eq!(n, 5000);
        wal.cleanup("big.md").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_and_replay_in_seq_order() {
        let dir = tmpdir("append");
        let wal = Wal::new(&dir);
        let a = wal.append_at("第一卷/第一章.md", 3, 3, "A", "t1").unwrap();
        let b = wal.append_at("第一卷/第一章.md", 0, 0, "B", "t2").unwrap();
        assert!(matches!(a, WalAppend::Recorded(r) if r.seq == 1));
        assert!(matches!(b, WalAppend::Recorded(r) if r.seq == 2));
        let replay = wal.replay("第一卷/第一章.md", "你好世界").unwrap();
        assert_eq!(replay.text, "B你A好世界");
        assert_eq!(replay.applied, 2);
        assert!(replay.skipped.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_edit_requires_full_flush() {
        let dir = tmpdir("large");
        let wal = Wal::new(&dir);
        let big = "x".repeat(WAL_INLINE_LIMIT + 1);
        let r = wal.append("a.md", 0, 0, &big).unwrap();
        assert_eq!(r, WalAppend::FullFlushRequired { bytes: big.len() });
        assert!(wal.list_files().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_middle_record_is_reported_and_original_wal_preserved() {
        let dir = tmpdir("corrupt");
        let wal = Wal::new(&dir);
        wal.append_at("a.md", 0, 0, "A", "t").unwrap();
        wal.close_channel("a.md");
        let path = wal.path_for("a.md");
        let mut data = std::fs::read(&path).unwrap();
        data.extend_from_slice(b"{\"seq\":2,\"doc\":\"a.md\"");
        std::fs::write(&path, &data).unwrap();
        let err = wal.replay("a.md", "x").unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch);
        assert!(err.message.contains("corrupt") && err.message.contains("needs recovery"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), data, "坏行和好前缀都原样保留，不静默丢弃也不删文件");
        assert!(wal.list_files().unwrap().contains(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// WAL-M01 攻击性：带版本+校验和的新帧，中间记录 JSON 仍合法但 checksum 被翻一位 → 绝不应用后续记录，不删文件。
    #[test]
    fn checksum_mismatch_in_middle_stops_replay_and_preserves_bytes() {
        let dir = tmpdir("checksum");
        let wal = Wal::new(&dir);
        wal.append_at("a.md", 0, 0, "A", "t1").unwrap();
        wal.append_at("a.md", 1, 1, "B", "t2").unwrap();
        wal.append_at("a.md", 2, 2, "C", "t3").unwrap();
        wal.close_channel("a.md");
        let path = wal.path_for("a.md");
        let good = std::fs::read(&path).unwrap();
        let mut lines: Vec<Vec<u8>> = good.split_inclusive(|b| *b == b'\n').map(|l| l.to_vec()).collect();
        assert_eq!(lines.len(), 3);
        // 只改中间帧 checksum 的最后一个十六进制数字，保持 JSON/UTF-8/换行全部合法。
        let key = b"\"checksum\":";
        let pos = lines[1].windows(key.len()).position(|w| w == key).expect("checksum field") + key.len();
        let digit = lines[1][pos + 15];
        let flipped = if digit == b'0' { b'1' } else { b'0' };
        lines[1][pos + 15] = flipped;
        let tampered: Vec<u8> = lines.concat();
        std::fs::write(&path, &tampered).unwrap();
        let err = wal.replay("a.md", "").unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch);
        assert!(err.message.contains("checksum"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), tampered, "坏校验帧原样保留");
        let err_all = wal.replay_all().unwrap_err();
        assert_eq!(err_all.code, ErrCode::HashMismatch);
        assert!(path.exists(), "replay_all 不得删除坏 WAL");
        assert_eq!(std::fs::read(&path).unwrap(), tampered);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn half_line_only_bad_utf8_and_good_bad_good_are_never_silently_discarded() {
        let dir = tmpdir("attacks");
        let wal = Wal::new(&dir);
        std::fs::create_dir_all(wal.dir()).unwrap();
        // 1) 仅半行 JSON：非空文件没有可解析完整记录，replay_all 不得当空文件删除。
        let path = wal.path_for("half.md");
        let half = b"{\"v\":1,\"record\":{\"seq\":1,\"doc\":\"half.md\"".to_vec();
        std::fs::write(&path, &half).unwrap();
        let err = wal.replay_all().unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch);
        assert_eq!(std::fs::read(&path).unwrap(), half, "半行文件保留");
        assert!(wal.replay("half.md", "旧正文").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), half);
        let _ = std::fs::remove_file(&path);
        // 2) 坏 UTF-8 字节行：不能 lossy 当坏 JSON 跳过后继续，也不得删除。
        let path = wal.path_for("utf.md");
        let mut bad = encode_wal_line(&WalRecord { seq: 1, doc: "utf.md".into(), start: 0, end: 0, text: "A".into(), ts: "t".into() }).unwrap();
        bad.extend_from_slice(&[0xff, 0xfe, b'\n']);
        bad.extend_from_slice(&encode_wal_line(&WalRecord { seq: 3, doc: "utf.md".into(), start: 0, end: 0, text: "C".into(), ts: "t".into() }).unwrap());
        std::fs::write(&path, &bad).unwrap();
        let err = wal.replay_all().unwrap_err();
        assert_eq!(err.code, ErrCode::HashMismatch);
        assert!(err.message.contains("UTF-8"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), bad);
        let _ = std::fs::remove_file(&path);
        // 3) 好-坏-好：中间坏帧（非法 JSON）后的第 3 条合法记录不得应用；原文件全部保留。
        let path = wal.path_for("gbg.md");
        let mut gbg = encode_wal_line(&WalRecord { seq: 1, doc: "gbg.md".into(), start: 0, end: 0, text: "A".into(), ts: "t".into() }).unwrap();
        gbg.extend_from_slice(b"{\"v\":1,\"record\":BROKEN}\n");
        gbg.extend_from_slice(&encode_wal_line(&WalRecord { seq: 3, doc: "gbg.md".into(), start: 1, end: 1, text: "C".into(), ts: "t".into() }).unwrap());
        std::fs::write(&path, &gbg).unwrap();
        let err = wal.replay("gbg.md", "x").unwrap_err();
        assert!(err.message.contains("corrupt") && err.message.contains("第 2 条"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), gbg, "好-坏-好 整份原样保留，绝不删掉坏行或静默返回 AxC");
        assert!(wal.replay_all().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), gbg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// WAL-M02：合法全删重放结果为空必须被识别为 ReplayedEmpty，与 NoRecords 明确区分。
    #[test]
    fn replay_of_valid_delete_to_empty_is_replayed_empty_not_no_records() {
        let dir = tmpdir("emptyreplay");
        let wal = Wal::new(&dir);
        let none = wal.replay("missing.md", "abc").unwrap();
        assert_eq!(none.outcome, ReplayOutcome::NoRecords);
        assert_eq!(none.text, "abc");
        assert!(!none.recovered() && !none.recovered_empty());
        wal.append_at("doc.md", 0, 3, "", "clear-all").unwrap();
        wal.close_channel("doc.md");
        let rep = wal.replay("doc.md", "abc").unwrap();
        assert_eq!(rep.text, "", "合法全删后恢复正文就是空");
        assert_eq!(rep.applied, 1);
        assert!(rep.skipped.is_empty());
        assert_eq!(rep.outcome, ReplayOutcome::ReplayedEmpty);
        assert!(rep.recovered() && rep.recovered_empty(), "调用方必须用 recovered/outcome 判断，不能用 text.is_empty()");
        // replay_all 也应把空结果写盘并移除 WAL（已应用证据：磁盘为空文件，不是旧 abc）。
        let abs = dir.join("doc.md");
        std::fs::write(&abs, b"abc").unwrap();
        let rec = wal.replay_all().unwrap();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].applied, 1);
        assert_eq!(std::fs::read(&abs).unwrap(), b"");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
