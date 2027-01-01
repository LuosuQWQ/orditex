//! 文档 I/O：编码 / 换行保持 + 原子写 + WAL + 锁。
//! 所有落盘都经过 orditex-store，GUI 自己不做 `fs::write`。
use std::path::{Path, PathBuf};

use orditex_store::{
    encoding, locks, newline, standalone, wal::Wal, write_atomic, DocLock, NewlineStyle, TextEncoding,
};


/// 大文件探测取样长度：头 256KB（编码/前几行）、尾 64KB（单行大文件的换行风格）
const PROBE_HEAD: u64 = 256 * 1024;
const PROBE_TAIL: u64 = 64 * 1024;

fn read_probe(path: &Path, from: u64, len: u64) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    if from > 0 && f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::with_capacity(len as usize);
    let _ = f.take(len).read_to_end(&mut buf);
    buf
}

/// 大文件只读头尾取样，判断编码与换行（不把整篇读进内存）。
///
/// 取样判不出编码时**退回整篇读**：宁可慢一次，也不能把 GBK 猜成 UTF-8 再写坏文件。
fn probe_large(path: &Path) -> (TextEncoding, bool, bool, NewlineStyle) {
    let head = read_probe(path, 0, PROBE_HEAD);
    let total = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let tail = if total > PROBE_HEAD {
        read_probe(path, total.saturating_sub(PROBE_TAIL), PROBE_TAIL)
    } else {
        Vec::new()
    };

    let mut report = encoding::detect(&head);
    if report.encoding == TextEncoding::Unknown {
        // 取样正好切在多字节字符中间 → 往回退 1..3 个字节再判
        for cut in 1..=3usize {
            if head.len() > cut {
                let r2 = encoding::detect(&head[..head.len() - cut]);
                if r2.encoding != TextEncoding::Unknown {
                    report = r2;
                    break;
                }
            }
        }
    }
    if report.encoding == TextEncoding::Unknown {
        let all = std::fs::read(path).unwrap_or_default();
        let d = encoding::decode(&all);
        return (d.encoding, d.had_bom, d.had_errors, newline::detect(&d.text).style);
    }

    // 换行：头 + 分隔符 + 尾（分隔符防止把接缝处的 `\r`+`\n` 误判成 CRLF）
    let mut sample = String::from_utf8_lossy(&head).into_owned();
    if !tail.is_empty() {
        sample.push('\u{1}');
        sample.push_str(&String::from_utf8_lossy(&tail));
    }
    let nl = newline::detect(&sample).style;
    let had_bom = !report.encoding.bom().is_empty();
    (report.encoding, had_bom, report.had_errors, nl)
}

/// 覆盖前的最小安全阀（外部项目的教训：占位符读空 + 自动保存 = 静默数据丢失）。
///
/// 规则刻意保守——只在**确定异常**时拦：
/// 1. 磁盘上 ≥1KB，而这次要写 0 字节
/// 2. 磁盘上 ≥64KB，而这次写出来不到原来的 1%
fn guard_against_data_loss(path: &Path, new_len: usize) -> orditex_core::Result<()> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(()); // 新文件，没有可比对象
    };
    let old = meta.len() as usize;
    if old >= 1024 && new_len == 0 {
        return Err(orditex_core::OrditexError::conflict(format!(
            "拒绝保存：磁盘上的 {} 有 {old} 字节，这次要写成 0 字节。\
             如果原文件是云端占位符（OneDrive 按需文件），先让它下载完再打开。",
            path.display()
        )));
    }
    if old >= 64 * 1024 && new_len * 100 < old {
        return Err(orditex_core::OrditexError::conflict(format!(
            "拒绝保存：{} 会从 {old} 字节缩到 {new_len} 字节（不足 1%）。\
             确认是你要的结果再手动处理。",
            path.display()
        )));
    }
    Ok(())
}


/// 磁盘戳：`(mtime 纳秒, 字节数)`。取不到返回 None。
fn stamp_of(path: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(path).ok()?;
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    Some((mtime, md.len()))
}

/// 一个已打开文档的磁盘契约
pub struct DocIo {
    pub encoding: TextEncoding,
    pub had_bom: bool,
    pub newline: NewlineStyle,
    /// 解码时有替换字符（原文件可能不是这个编码）
    pub had_errors: bool,
    /// WAL-M03：原文件未知/有损解码，禁止按当前编码覆盖写回（只读保护 + 明确原因）。
    /// 打开层同时把该原因并入 `lock_err`（现有 GUI 只读闸门），因此无需修改 app.rs 即不可编辑。
    pub encoding_err: Option<String>,
    wal: Option<Wal>,
    /// 文档名（WAL 文件名）
    doc_key: String,
    lock: Option<DocLock>,
    /// Pure file mode: per-file state root under appdata; None for project/scratch docs.
    standalone_root: Option<PathBuf>,
    /// 拿锁失败的原因（非 None 时该文档应视为只读）
    pub lock_err: Option<String>,
    /// 打开/上次保存时的磁盘戳 `(mtime_ns, len)`。保存前比对，不一致就是"外部改过"。
    pub disk_stamp: Option<(u64, u64)>,
    /// 这份文档绑定/最近一次成功保存的磁盘正文哈希（解码后文本 FNV-1a）。
    /// WAL 的 `.base` 旁路文件用它判断旧补丁是否仍基于当前磁盘版本；大文件打开时可为 None。
    pub disk_base_hash: Option<u64>,
    /// 打开时从 WAL 重放了几条
    pub replayed: usize,
    /// 崩溃恢复出的问题（非 None 时：**不许清 WAL**，并且要告诉用户）
    pub replay_err: Option<String>,
    /// WAL 写入失败的原因（磁盘满/权限），非 None 时要把"这次编辑没落盘"告诉用户
    pub wal_err: Option<String>,
    /// 打开/上次成功保存时已经存在的最大 WAL seq。之后追加的 `seq > wal_base_seq`
    /// 才属于本次文档会话；显式放弃/正常关闭只能裁掉这一段，保留更早的恢复记录。
    pub wal_base_seq: u64,
    /// 这次编辑大到 WAL 不收（> 64KiB），**必须整篇落盘**才算有保护（ST-08）。
    /// 以前 `append_wal` 把 `FullFlushRequired` 直接丢掉：这么大的一段粘贴在崩溃时一点痕迹都没有。
    pub flush_required: bool,
    /// 最近一次写 WAL 的时刻（用来做「打字停下来 250ms 补一次 fsync」）。
    /// 以前只有下一次编辑/保存时才会 fsync，用户停手后的最后一条编辑可以无限期不落盘（DS-13）。
    pub wal_dirty_since: Option<std::time::Instant>,
}

impl DocIo {
    /// 无磁盘路径的新文档
    pub fn scratch() -> Self {
        Self {
            encoding: TextEncoding::Utf8,
            had_bom: false,
            newline: newline::DEFAULT_NEWLINE,
            had_errors: false,
            encoding_err: None,
            wal: None,
            doc_key: String::new(),
            lock: None,
            standalone_root: None,
            lock_err: None,
            disk_stamp: None,
            disk_base_hash: None,
            replayed: 0,
            replay_err: None,
            wal_err: None,
            wal_base_seq: 0,
            flush_required: false,
            wal_dirty_since: None,
        }
    }

    /// 打开磁盘文件：探测编码 → 解码 → 探测换行 → 抢占锁 → 重放 WAL
    /// 测试用：只给路径，不建锁/WAL（避免测试里留一堆 .orditex 目录）
    pub fn for_test(path: &Path) -> Self {
        let _ = path;
        Self {
            encoding: TextEncoding::Utf8,
            had_bom: false,
            newline: NewlineStyle::Lf,
            had_errors: false,
            encoding_err: None,
            wal: None,
            doc_key: "test".into(),
            lock: None,
            standalone_root: None,
            lock_err: None,
            disk_stamp: if path.is_file() { stamp_of(path) } else { None },
            disk_base_hash: None,
            replayed: 0,
            replay_err: None,
            wal_err: None,
            wal_base_seq: 0,
            flush_required: false,
            wal_dirty_since: None,
        }
    }

    pub fn open(path: &Path) -> Self {
        Self::open_at(path, None)
    }

    /// `root = Some(工程根)`：WAL 与**锁**都锚在工程根的 `.orditex/` 下，文档键用工程相对路径。
    ///
    /// 以前一律拿"文件所在目录"当根，于是工程子目录里的文档会在 `第一卷/.orditex/` 下
    /// 自己建一套 wal/locks —— CLI 和启动重放看的是工程根，崩溃恢复直接断掉（真机测出来过）。
    pub fn open_at(path: &Path, root: Option<&Path>) -> Self {
        // 大文件只取样探测（PF-04）：以前为了拿编码/换行把整篇 `fs::read` + decode 一遍，
        // 200MB 文件光这一下就多 200MB 常驻，紧接着分片又把文件完整读第二遍（峰值 644MB）。
        let big = std::fs::metadata(path)
            .map(|m| m.len() > orditex_core::CHUNK_THRESHOLD)
            .unwrap_or(false);
        let (probed_enc, probed_bom, probed_err, probed_nl, disk_base_hash) = if big {
            let (enc, bom, err, nl) = probe_large(path);
            (enc, bom, err, nl, None)
        } else {
            let bytes = std::fs::read(path).unwrap_or_default();
            let decoded = encoding::decode(&bytes);
            let nl = newline::detect(&decoded.text);
            let hash = if path.is_file() { Some(orditex_store::fnv1a64(decoded.text.as_bytes())) } else { None };
            (decoded.encoding, decoded.had_bom, decoded.had_errors, nl.style, hash)
        };
        let project_anchor = root.and_then(|r| path.strip_prefix(r).ok().map(|rel| (r, rel)));
        let (doc_key, root, standalone_root, legacy_parent): (String, PathBuf, Option<PathBuf>, Option<PathBuf>) = match project_anchor {
            Some((r, rel)) => (
                rel.to_string_lossy().replace('\\', "/"),
                r.to_path_buf(),
                None,
                None,
            ),
            None => {
                let doc_key = path.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "untitled".into());
                let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
                let state_root = standalone::state_root_for(path);
                (doc_key, state_root.clone(), Some(state_root), Some(parent))
            }
        };
        let mut legacy_err: Option<String> = None;
        if let Some(parent) = &legacy_parent {
            match standalone::handle_legacy_lock(parent, &doc_key) {
                Ok(()) => {
                    if let Err(e) = standalone::move_doc_wal(parent, &root, &doc_key) {
                        legacy_err = Some(format!("旧版文件模式 WAL 迁移失败：{e}"));
                    }
                    standalone::prune_legacy_empty_parent(parent);
                }
                Err(msg) => {
                    legacy_err = Some(msg);
                }
            }
        }
        let wal = Wal::new(&root);
        // 先记下本次会话开始前已有的最大 seq（必须在任何本次追加之前）。
        let wal_base_seq = wal.last_seq(&doc_key);
        // 锁拿不到**不能静默**（e2e-c 实测：两个实例各写各的，互相覆盖）。
        // 记下失败原因，由上层把文档降为只读并提示用户。
        let (lock, lock_err) = match locks::LockManager::new(&root).try_lock(&doc_key) {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(format!("文件正被另一个 orditex 打开：{e}"))),
        };

        // WAL-M03：未知编码或识别出的有损解码一律禁止可编辑保存（替换字符会固化覆盖原字节）。
        let encoding_err = if probed_enc == TextEncoding::Unknown || probed_err {
            Some(if probed_enc == TextEncoding::Unknown {
                "原文件编码未知/无法识别，已按只读打开：禁止写回以免替换字符覆盖原始字节；请先备份原文件并显式转换编码".to_string()
            } else {
                format!("原文件按 {} 解码时有损（含替换字符），已按只读打开：禁止写回；请先备份原文件并显式转换编码", probed_enc.name())
            })
        } else {
            None
        };
        // 现有打开层（两类入口）把非空 lock_err 统一降为 Document.readonly 并提示；这里将编码风险并入该只读原因。
        let mut reasons: Vec<String> = Vec::new();
        if let Some(e) = legacy_err { reasons.push(e); }
        if let Some(e) = lock_err { reasons.push(e); }
        if let Some(e) = encoding_err.clone() { reasons.push(e); }
        let lock_err = if reasons.is_empty() { None } else { Some(reasons.join("；")) };
        Self {
            encoding: probed_enc,
            had_bom: probed_bom,
            newline: probed_nl,
            had_errors: probed_err,
            encoding_err,
            wal: Some(wal),
            doc_key,
            lock,
            standalone_root,
            // **别写死 None**：上面算出来的 `lock_err` 以前被这里覆盖掉，
            // 于是"文件正被另一个 orditex 打开"这条保护从来没生效过——两个实例
            // 各写各的、互相覆盖（静态审读 ST-01）。
            lock_err,
            replay_err: None,
            wal_err: None,
            wal_base_seq,
            disk_stamp: if path.is_file() { stamp_of(path) } else { None },
            disk_base_hash,
            replayed: 0,
            flush_required: false,
            wal_dirty_since: None,
        }
    }

    /// 打开时的原始文本（含 WAL 重放前的磁盘内容）
    pub fn load_text(path: &Path) -> (String, Self) {
        Self::load_text_anchored(path, None)
    }

    /// `root = Some(工程根)` 时：WAL 从工程根的 `.orditex/wal` 里按**工程相对路径**找
    /// （必须**先**定根再加载，否则重放会去文件旁边找，取不到崩溃留下的记录）。
    pub fn load_text_anchored(path: &Path, root: Option<&Path>) -> (String, Self) {
        let mut io = Self::open_at(path, root);
        let bytes = std::fs::read(path).unwrap_or_default();
        let mut text = encoding::decode(&bytes).text;
        // 有未落盘的 WAL → 重放
        if let Some(w) = &io.wal {
            // 没有 WAL 记录是正常打开，不做基准检查；只有确实有记录要恢复时才要求新版 .base。
            match w.read(&io.doc_key) {
                Ok(records) if records.is_empty() => return (text, io),
                Ok(_) => {}
                Err(e) => {
                    io.replay_err = Some(format!("崩溃恢复失败（WAL 读不了）：{e}"));
                    return (text, io);
                }
            }
            // 先核对 WAL 所基于的磁盘版本：外部程序改过正文后，旧补丁不能直接套到新版上。
            // 基准不符/元数据坏了/旧版缺基准都不重放、不清理 WAL，并明确提示；当前缓冲保留磁盘版本。
            let base_check = w.read_base_hash(&io.doc_key);
            let base_conflict = match &base_check {
                Ok(Some(want)) => io.disk_base_hash.map(|now| now != *want).unwrap_or(true),
                Ok(None) => true,
                Err(_) => true,
            };
            if base_conflict {
                io.replay_err = Some(match base_check {
                    Ok(Some(_)) => "WAL 所基于的磁盘版本已变化：旧补丁未重放，WAL 与当前磁盘均保留；请先备份，勿直接覆盖".to_string(),
                    Ok(None) => "WAL 缺少所基于的磁盘版本基准（旧版 WAL 不再兼容）：未重放，WAL 与当前磁盘均保留".to_string(),
                    Err(e) => format!("WAL 基准信息读不了（{e}）：旧补丁未重放，WAL 已保留"),
                });
                return (text, io);
            }
            // **重放失败必须记账，不能吞**：吞掉的话界面显示的是旧内容，
            // 用户以为好了、一保存 `save()` 又把 WAL 删干净 —— 崩溃前的编辑就此消失（ST-03）。
            match w.replay(&io.doc_key, &text) {
                Ok(rep) => {
                    // WAL-M02：空文本是合法恢复结果（全选删除后崩溃），不能以 text.is_empty() 判未重放。
                    // Ok(rep) 时一律采用重放后的正文（含空串）并记录 applied；NoRecords 时 rep.text==原 text、applied=0 语义不变。
                    text = rep.text;
                    io.replayed = rep.applied;
                    // 整份 WAL 都是「已经落盘、只是没删掉」的记录：直接收摊，别再留着（DS-02）
                    if rep.applied == 0 && rep.skipped.is_empty() && rep.already_applied > 0 {
                        if w.cleanup(&io.doc_key).is_ok() {
                            io.wal_base_seq = 0;
                        }
                    }
                    if !rep.skipped.is_empty() {
                        io.replay_err = Some(format!(
                            "有 {} 条崩溃前的编辑没能重放（偏移/字符边界不合法），WAL 已保留",
                            rep.skipped.len()
                        ));
                    }
                }
                Err(e) => {
                    io.replay_err = Some(format!("崩溃恢复失败（WAL 读不了）：{e}"));
                }
            }
        }
        (text, io)
    }

    /// 把 WAL 锚到**工程根**上（工程里的文档必须这么做）。
    ///
    /// 以前 `DocIo::open` 一律拿 `文件所在目录` 当根，于是工程子目录里的文档 WAL 落在
    /// `第一卷/.orditex/wal/`，而 CLI（`orditex-cli`）和启动重放看的是 `工程根/.orditex/wal/`
    /// —— 用户崩溃一次，agent 那边看到 `pending = 0`，恢复**根本取不到**。
    /// 现在统一：根 = 工程根，文档键 = 工程相对路径（和 CLI 的 `Doc::rel` 同一套）。
    pub fn anchor_to_project(&mut self, root: &Path, rel: &str) {
        let had_lock = self.lock.is_some();
        // Release the standalone lock first so its state root can be pruned after closing channels.
        if had_lock {
            self.lock = None;
        }
        if let Some(old_root) = self.standalone_root.take() {
            if let Some(w) = &self.wal {
                w.close_channel(&self.doc_key);
            }
            standalone::prune_empty(&old_root);
        }
        self.wal = Some(Wal::new(root));
        self.doc_key = rel.to_string();
        // 锁要**跟着一起换锚**：以前只换 WAL，锁还留在「文件旁边」，
        // 而 CLI 按工程根 + 相对路径抢锁 → 两边互不排斥，GUI 开着还能被 agent 改写（DS-04）。
        if had_lock {
            match locks::LockManager::new(root).try_lock(rel) {
                Ok(l) => {
                    self.lock = Some(l);
                    // 换锚成功只清锁错误；WAL-M03 编码只读原因必须继续保留。
                    self.lock_err = self.encoding_err.clone();
                }
                Err(e) => {
                    // 换锚失败就降只读，别装作没事（写下去会和 agent 打架）
                    self.lock_err = Some(format!("文件正被另一个 orditex 打开：{e}"));
                }
            }
        }
    }

    /// 正文已落盘：清掉这篇文档的 WAL（除非崩溃恢复出过问题，那时 WAL 是唯一证据）。
    ///
    /// 分片保存（大文件）走的是 `buffer.save_to`，以前**不清 WAL**，于是崩过一次之后
    /// 下次打开会把早就落盘的编辑再重放一遍、内容重复（静态审读 ST-04）。
    pub fn mark_saved(&mut self, path: &Path) {
        if self.replay_err.is_some() {
            return;
        }
        let Some(w) = self.wal.clone() else { return };
        // 分片保存只保证「已经写完」，没把正文交到手上：读回来按「打开时解码」的口径算 hash，
        // 否则水印永远对不上，等于没写（DS-02）。
        let hash = std::fs::read(path)
            .ok()
            .map(|b| orditex_store::fnv1a64(encoding::decode(&b).text.as_bytes()));
        let seq = w.last_seq(&self.doc_key);
        if let Some(hash) = hash {
            self.disk_base_hash = Some(hash);
        }
        if let (Some(hash), true) = (hash, seq > 0) {
            if let Err(e) = w.mark_applied(&self.doc_key, hash, seq) {
                if self.wal_err.is_none() {
                    self.wal_err = Some(format!("WAL 水印写入失败（{e}）：下次打开可能重复重放这一批编辑"));
                }
            }
        }
        match w.cleanup(&self.doc_key) {
            Ok(_) => {
                self.wal_base_seq = 0;
                self.prune_standalone();
            }
            Err(_) => self.wal_base_seq = seq,
        }
    }

    /// 每次编辑追加一条 WAL（P3 负责 fsync 策略）
    pub fn append_wal(&mut self, start: usize, removed_len: usize, text: &str) {
        use orditex_store::wal::WalAppend;
        if let (Some(w), Some(hash)) = (&self.wal, self.disk_base_hash) {
            if let Err(e) = w.record_base_hash(&self.doc_key, hash) {
                let msg = format!("WAL 基准记录失败（{e}）——这次改动没能安全落盘");
                if self.wal_err.as_deref() != Some(msg.as_str()) {
                    self.wal_err = Some(msg);
                }
                return;
            }
        }
        if let Some(w) = &self.wal {
            match w.append(&self.doc_key, start, start + removed_len, text) {
                Ok(WalAppend::Recorded(_)) => {
                    self.wal_dirty_since = Some(std::time::Instant::now());
                }
                // 单次编辑 > 64KiB：WAL 明确不收，**必须整篇落盘**（ST-08）。
                // 以前这个分支被整个丢掉，大段粘贴在崩溃时没有任何保护。
                Ok(WalAppend::FullFlushRequired { .. }) => {
                    self.flush_required = true;
                }
                Err(e) => {
                    // 写不进 WAL（磁盘满 / 权限）不能静默：那是"这次编辑没落盘"的直接证据
                    let msg = format!("WAL 写入失败（{e}）——这次改动没能落盘");
                    if self.wal_err.as_deref() != Some(msg.as_str()) {
                        self.wal_err = Some(msg);
                    }
                }
            }
        }
    }

    /// 保存：按原编码 + 原换行写回，原子替换，然后清 WAL
    pub fn save(&mut self, path: &Path, text: &str) -> orditex_core::Result<()> {
        // WAL-M03：未知/有损编码在打开时已降只读；即使 force_save/直接调用也在这里硬拒绝，原字节不动。
        if let Some(reason) = &self.encoding_err {
            return Err(orditex_core::OrditexError::read_only(format!("拒绝保存：{reason}")));
        }
        if self.encoding == TextEncoding::Unknown || self.had_errors {
            return Err(orditex_core::OrditexError::read_only(
                "拒绝保存：原文件编码未知或有损，写回会以替换字符覆盖原始字节；请先备份并显式转换编码",
            ));
        }
        // 外部改过就不写：让用户决定（覆盖 / 另存为 / 放弃）。
        // 之前 GUI 完全没有这个概念，一保存就把别人的改动盖掉（e2e-c K-02/K-06）。
        if let Some(prev) = self.disk_stamp {
            if let Some(now) = stamp_of(path) {
                if now != prev {
                    return Err(orditex_core::OrditexError::conflict(format!(
                        "磁盘上的 {} 已被外部修改，未保存",
                        path.display()
                    )));
                }
            }
        }
        let normalized = newline::apply_if_needed(text, self.newline);
        let bytes = encoding::encode(&normalized, self.encoding, self.had_bom)?;
        // 数据保护：不许用"空内容"或"暴跌的内容"覆盖一个非空文件。
        // 典型场景是云端占位符读失败（拿到 0 字节）后用户一按保存就把真内容盖掉。
        guard_against_data_loss(path, bytes.len())?;
        // 「写盘前落 WAL」（S9）：先把这条通道 fsync 到盘，再改正文文件。
        // 这样即使正好在写正文途中崩溃，WAL 里仍有完整的编辑记录可重放。
        //
        // **fsync 失败就中止**（ST-06）：以前这里 `let _ = sync_data()`，WAL 没落盘也照样写正文，
        // 崩在两者之间就是「正文改了、WAL 里没有」——那句承诺等于白写。
        if let Some(w) = &self.wal {
            if let Err(e) = w.sync(&self.doc_key) {
                return Err(orditex_core::OrditexError::general(format!(
                    "WAL 没有落盘（{e}），这次先不改正文；确认磁盘/杀毒软件后重试"
                )));
            }
        }
        write_atomic(path, &bytes)?;
        self.disk_stamp = stamp_of(path);
        self.disk_base_hash = Some(orditex_store::fnv1a64(normalized.as_bytes()));
        // 正文已落盘 → 先写水印，再删 WAL。删 WAL 会失败（杀毒 / OneDrive / 别的进程占着句柄），
        // 没有水印时下次打开会把已经落盘的编辑再放一遍（DS-02：XHEAD → XXHEAD）。
        let mut wal_cleaned = false;
        if let Some(w) = &self.wal {
            let seq = w.last_seq(&self.doc_key);
            // 重放有错时，正文可能只包含部分前缀；绝不能把水印写到未真正应用的后续 seq 上。
            if seq > 0 && self.replay_err.is_none() {
                let hash = orditex_store::fnv1a64(normalized.as_bytes());
                if let Err(e) = w.mark_applied(&self.doc_key, hash, seq) {
                    if self.wal_err.is_none() {
                        self.wal_err = Some(format!("WAL 水印写入失败（{e}）：下次打开可能重复重放这一批编辑"));
                    }
                }
            }
            // 重放有问题时**保留 WAL**：那是用户崩溃前唯一的一份记录，删了就真没了（ST-03）。
            if self.replay_err.is_none() {
                match w.cleanup(&self.doc_key) {
                    Ok(_) => {
                        self.wal_base_seq = 0;
                        wal_cleaned = true;
                    }
                    Err(_) => self.wal_base_seq = seq,
                }
            } else {
                // 已保存正文覆盖到 seq 之前的记录，但旧 WAL 仍未核对；之后新会话只拥有更高 seq。
                self.wal_base_seq = seq;
            }
        }
        if wal_cleaned { self.prune_standalone(); }
        Ok(())
    }

    /// 关闭/明确放弃时收尾：只裁掉本次会话追加的 WAL 后缀，保留此前崩溃留下的恢复记录。
    ///
    /// - 重放错误时不动 WAL（它仍是恢复证据）；
    /// - 解析/归属不确定由 `discard_since` 返回 Err 且不改文件；
    /// - 不负责丢内存稿，由调用方在成功/失败后决定是否关闭文档。
    pub fn discard_wal_session(&mut self) -> Result<bool, String> {
        if self.replay_err.is_some() {
            return Err("WAL 重放过有错误，保留原记录不清理".to_string());
        }
        let Some(w) = self.wal.clone() else { return Ok(false) };
        let changed = w.discard_since(&self.doc_key, self.wal_base_seq).map_err(|e| format!("清理 WAL 失败（{e}）"))?;
        self.prune_standalone();
        Ok(changed)
    }

    /// 无视"外部改过"强行写（用户在冲突提示里选了「覆盖」）。
    pub fn force_save(&mut self, path: &Path, text: &str) -> orditex_core::Result<()> {
        // 只在这一次写入期间跳过外部戳检查；失败必须把原戳恢复，否则后续自动保存会永久失去保护。
        let prev = self.disk_stamp;
        self.disk_stamp = None;
        let r = self.save(path, text);
        if r.is_err() {
            self.disk_stamp = prev;
        }
        r
    }

    /// 记录当前磁盘状态（打开时 / 另存为后调用）
    pub fn refresh_stamp(&mut self, path: &Path) {
        self.disk_stamp = stamp_of(path);
    }

    /// 当前绑定的 WAL/锁文档键（工程内为相对路径，文件模式为文件名）。
    pub fn doc_key(&self) -> &str {
        &self.doc_key
    }

    /// 另存为/重命名成功换绑到新键之后，收尾旧的 WAL 键：
    /// - 正常情况 `mark_saved` 已清理旧键；
    /// - 旧键处于 `replay_err`（例如旧名被新文件复用时产生的基准冲突）时 `mark_saved` 会保守保留 WAL，
    ///   但新目标已写入完整权威正文，旧 WAL 不应继续占用旧键阻塞将来同名文件：整体隔离到
    ///   `.orditex/wal/quarantine/`（字节全保留，可供取证），并释放旧写通道。
    pub fn retire_old_wal_after_save_as(&mut self) {
        if self.replay_err.is_none() {
            return;
        }
        if let Some(w) = &self.wal {
            let _ = w.quarantine(&self.doc_key);
        }
        self.replay_err = None;
        self.wal_base_seq = 0;
        self.wal_dirty_since = None;
        self.flush_required = false;
    }

    /// 打字停下来 250ms 就补一次 WAL fsync。
    ///
    /// 以前 `sync_data` 只在「下一次编辑 / 保存 / 清理」时触发：用户敲完最后一个字就合上盖子，
    /// 那条编辑可以**无限期**只躺在系统缓存里——「断电最多丢 200ms」这句承诺不成立（DS-13）。
    /// 返回是否真的同步了一次。
    pub fn idle_sync(&mut self) -> bool {
        const IDLE: std::time::Duration = std::time::Duration::from_millis(250);
        let Some(t) = self.wal_dirty_since else {
            return false;
        };
        if t.elapsed() < IDLE {
            return false;
        }
        if let Some(w) = &self.wal {
            if let Err(e) = w.sync(&self.doc_key) {
                // SAFE-m01：idle fsync 失败不能当已落盘——保留 dirty 时间戳供下次重试并记录可见 WAL 错。
                let msg = format!("WAL 空闲 fsync 失败（{e}）；数据仍在系统缓存，稍后重试，保存前会强制同步");
                if self.wal_err.as_deref() != Some(msg.as_str()) {
                    self.wal_err = Some(msg);
                }
                return false;
            }
        }
        self.wal_dirty_since = None;
        true
    }

    pub fn lock_path(&self) -> Option<PathBuf> {
        self.lock.as_ref().map(|l| l.path().to_path_buf())
    }

    pub fn standalone_root(&self) -> Option<&Path> {
        self.standalone_root.as_deref()
    }

    fn prune_standalone(&self) {
        if let Some(root) = &self.standalone_root {
            standalone::prune_empty(root);
        }
    }
}

impl Drop for DocIo {
    /// 关文档（关标签 / 换文件）时把 WAL 写通道也关掉。
    ///
    /// 以前只有「保存后 cleanup」会移除通道：每篇编辑过的文档在 `CHANNELS` 里常驻一个
    /// `File` 句柄直到进程退出，Windows 上还会挡住删目录/改名（ST-23）。
    /// 注意：这里**不删 WAL 文件**——那是保存成功后才做的事。
    fn drop(&mut self) {
        self.lock = None;
        if let Some(w) = &self.wal {
            w.close_channel(&self.doc_key);
        }
        self.prune_standalone();
    }
}
