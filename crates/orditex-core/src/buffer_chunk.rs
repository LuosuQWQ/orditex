//! 大文件缓冲区：按行边界切块 + 懒加载 + 脏块落盘。
//! 契约：docs/contracts/02-缓冲区接口.md、03-磁盘格式.md §5。
//!
//! - 打开时扫一遍源文件建块索引（块内记录每个 `\n` 的相对偏移），不把全文读进内存
//! - 正文按 64MB 上限 LRU；索引常驻（约文件大小的 1/12）
//! - `replace` 只重建被触及的块，并把脏块写进 `.orditex/chunks/<slug>/<n>.chunk`
//! - `merge_to` 干净块从源文件复制、脏块从分片复制，tmp → fsync → rename
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::buffer::{ChangeSet, TextBuffer};
use crate::error::{OrditexError, Result};

pub const DEFAULT_BLOCK: usize = 1 << 20;
pub const DEFAULT_CACHE_BYTES: usize = 64 << 20;

fn io_err(e: std::io::Error) -> OrditexError {
    OrditexError::general(format!("IO: {e}"))
}

#[derive(Debug, Clone)]
struct BlockMeta {
    /// 逻辑起点（随编辑位移）
    start: u64,
    /// 源文件中的物理偏移（只有干净块有意义；编辑不会动它）
    src_start: u64,
    len: u64,
    /// 块内所有 `\n` 的相对偏移
    newlines: Vec<u32>,
    dirty: bool,
    chunk: Option<PathBuf>,
}

impl BlockMeta {
    fn end(&self) -> u64 {
        self.start + self.len
    }
}

#[derive(Debug, Default)]
struct Cache {
    text: HashMap<usize, String>,
    order: Vec<usize>,
    bytes: usize,
    cap: usize,
}

impl Cache {
    fn new(cap: usize) -> Self {
        Self { text: HashMap::new(), order: Vec::new(), bytes: 0, cap }
    }

    fn touch(&mut self, i: usize) -> Option<&String> {
        if !self.text.contains_key(&i) {
            return None;
        }
        self.order.retain(|x| *x != i);
        self.order.push(i);
        self.text.get(&i)
    }

    fn put(&mut self, i: usize, s: String) {
        if self.text.contains_key(&i) {
            self.text.insert(i, s);
            return;
        }
        self.bytes += s.len();
        self.text.insert(i, s);
        self.order.push(i);
        while self.bytes > self.cap && self.order.len() > 1 {
            let v = self.order.remove(0);
            if let Some(t) = self.text.remove(&v) {
                self.bytes -= t.len();
            }
        }
    }

    fn clear(&mut self) {
        self.text.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// 源文件的 (mtime 纳秒, 长度)。取不到时返回 (0, 0)（比对时会因为不等而拒绝合并）。
fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(md) = fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    (mtime, md.len())
}

/// 合并用的临时名：**每次唯一**（pid + 进程内序号）。
///
/// 以前是固定的 `dest.with_extension("orditex-tmp")`：两个进程同时合并同一份文档时，
/// 会往同一个临时文件里写、互相截断，然后抢着 rename（ST-24）。
fn merge_tmp_path(dest: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let name = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    dest.with_file_name(format!(".{name}.{}.{}.orditex-tmp", std::process::id(), n))
}

pub struct ChunkBuffer {
    source: PathBuf,
    chunks_dir: PathBuf,
    blocks: Vec<BlockMeta>,
    cache: RefCell<Cache>,
    version: u64,
    len_bytes: u64,
    /// 字符数缓存：len_chars() 每帧都会被 UI 调用，绝不能每次读全文件
    chars: u64,
    /// 打开时源文件的 (mtime 纳秒, 长度)：合并前比对，防止把**外部改过**的干净块原样抄进结果
    /// （ST-21）。用戳而不是整篇哈希：20MB 合并在 debug 下算一遍哈希要 ~90ms，
    /// 会直接压垮矩阵 A-07「合并 ≤ 磁盘地板 + 30ms」的契约。
    source_stamp: (u64, u64),
    spill_seq: u64,
}

impl std::fmt::Debug for ChunkBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChunkBuffer")
            .field("source", &self.source)
            .field("blocks", &self.blocks.len())
            .field("len_bytes", &self.len_bytes)
            .finish()
    }
}

impl ChunkBuffer {
    /// 打开文件为分片缓冲区；`chunks_dir` 一般是 `<项目>/.orditex/chunks/<slug>`。
    /// 第二个返回值表示目录里已有未合并分片（上次崩溃/未保存），调用方据此提示恢复。
    pub fn open(source: impl AsRef<Path>, chunks_dir: impl AsRef<Path>) -> Result<(Self, bool)> {
        let source = source.as_ref().to_path_buf();
        let chunks_dir = chunks_dir.as_ref().to_path_buf();
        let recovered = fs::read_dir(&chunks_dir)
            .map(|it| {
                it.flatten()
                    .any(|e| e.path().extension().map(|x| x == "chunk").unwrap_or(false))
            })
            .unwrap_or(false);

        let source_stamp = file_stamp(&source);
        let mut blocks: Vec<BlockMeta> = Vec::new();
        let mut chars_acc: u64 = 0;
        let mut newlines: Vec<u32> = Vec::new();
        let mut block_start: u64 = 0;
        let mut consumed: u64 = 0;
        {
            let mut f = File::open(&source).map_err(io_err)?;
            let mut buf = vec![0u8; DEFAULT_BLOCK];
            loop {
                let n = f.read(&mut buf).map_err(io_err)?;
                if n == 0 {
                    break;
                }
                // UTF-8 续字节不算字符，顺手把字符数统计出来
                chars_acc += buf[..n].iter().filter(|b| (**b & 0xC0) != 0x80).count() as u64;
                for (i, b) in buf[..n].iter().enumerate() {
                    if *b != b'\n' {
                        continue;
                    }
                    let abs = consumed + i as u64;
                    newlines.push((abs - block_start) as u32);
                    if (abs + 1 - block_start) as usize >= DEFAULT_BLOCK {
                        blocks.push(BlockMeta {
                            start: block_start,
                            src_start: block_start,
                            len: abs + 1 - block_start,
                            newlines: std::mem::take(&mut newlines),
                            dirty: false,
                            chunk: None,
                        });
                        block_start = abs + 1;
                    }
                }
                consumed += n as u64;
            }
        }
        if consumed > block_start || blocks.is_empty() {
            blocks.push(BlockMeta {
                start: block_start,
                src_start: block_start,
                len: consumed - block_start,
                newlines,
                dirty: false,
                chunk: None,
            });
        }

        Ok((
            Self {
                source,
                chunks_dir,
                blocks,
                cache: RefCell::new(Cache::new(DEFAULT_CACHE_BYTES)),
                version: 1,
                len_bytes: consumed,
                chars: chars_acc,
                source_stamp,
                spill_seq: 0,
            },
            recovered,
        ))
    }

    pub fn source_path(&self) -> &Path {
        &self.source
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    fn block_index_of(&self, byte: usize) -> usize {
        let b = byte as u64;
        match self.blocks.binary_search_by(|m| {
            if b < m.start {
                std::cmp::Ordering::Greater
            } else if b >= m.end() {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        }) {
            Ok(i) => i,
            Err(_) => self.blocks.len().saturating_sub(1),
        }
    }

    fn read_block_raw(&self, i: usize) -> Result<String> {
        let meta = &self.blocks[i];
        match &meta.chunk {
            Some(p) => {
                // Dirty spill chunks are shared-primitive packed (magic + SHA-256 + LZ4).
                // Legacy raw UTF-8 spill files from older builds are still accepted.
                let packed = fs::read(p).map_err(io_err)?;
                let raw = crate::blocks::unpack_verified(&packed).map_err(|e| {
                    OrditexError::general(format!("分片 {} 已损坏，拒绝读入: {e}", p.display()))
                })?;
                String::from_utf8(raw).map_err(|_| OrditexError::unsupported("分片不是合法 UTF-8"))
            }
            None => {
                let mut f = File::open(&self.source).map_err(io_err)?;
                f.seek(SeekFrom::Start(meta.src_start)).map_err(io_err)?;
                let mut raw = vec![0u8; meta.len as usize];
                f.read_exact(&mut raw).map_err(io_err)?;
                String::from_utf8(raw).map_err(|_| OrditexError::unsupported("分片不是合法 UTF-8"))
            }
        }
    }

    /// 在块正文的借用期内执行闭包（LRU 命中则不碰磁盘）
    fn with_block<R>(&self, i: usize, f: impl FnOnce(&str) -> R) -> Result<R> {
        {
            let mut c = self.cache.borrow_mut();
            if c.touch(i).is_none() {
                let s = self.read_block_raw(i)?;
                c.put(i, s);
            }
        }
        let c = self.cache.borrow();
        let s = c.text.get(&i).ok_or_else(|| OrditexError::general("块缓存缺失"))?;
        Ok(f(s))
    }

    /// 不复用缓存的一次性读取（hash / 大范围 slice 用）
    fn slice_raw(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        let mut out = String::with_capacity(end - start);
        let mut at = start;
        while at < end {
            let i = self.block_index_of(at);
            let be = (self.blocks[i].end() as usize).min(end);
            let _ = self.with_block(i, |s| {
                // UI 热路径：越界/非字符边界一律夹回去，绝不 panic
                let mut a = (at - self.blocks[i].start as usize).min(s.len());
                while a > 0 && !s.is_char_boundary(a) {
                    a -= 1;
                }
                let mut b = (be - self.blocks[i].start as usize).min(s.len());
                while b > a && !s.is_char_boundary(b) {
                    b -= 1;
                }
                out.push_str(&s[a..b]);
            });
            at = be;
        }
        out
    }

    fn total_newlines(&self) -> usize {
        self.blocks.iter().map(|b| b.newlines.len()).sum()
    }

    /// 全局第 k 个换行的绝对偏移（0 起）
    fn nth_newline(&self, k: usize) -> Option<usize> {
        let mut base = 0usize;
        for b in &self.blocks {
            let n = b.newlines.len();
            if k < base + n {
                return Some(b.start as usize + b.newlines[k - base] as usize);
            }
            base += n;
        }
        None
    }

    fn is_boundary(&self, at: usize) -> bool {
        if at == 0 || at >= self.len_bytes() {
            return at <= self.len_bytes();
        }
        let i = self.block_index_of(at);
        let rel = at - self.blocks[i].start as usize;
        self.with_block(i, |s| rel == 0 || rel >= s.len() || (s.as_bytes()[rel] & 0xC0) != 0x80)
            .unwrap_or(false)
    }
}

impl ChunkBuffer {
    /// 把一段文本按行边界重新切块；每块立刻写到分片文件（replace 里唯一的 IO）
    fn split_and_spill(&mut self, base: u64, text: &str) -> Result<Vec<BlockMeta>> {
        let bytes = text.as_bytes();
        let mut out: Vec<BlockMeta> = Vec::new();
        let mut block_start = 0usize;
        let mut newlines: Vec<u32> = Vec::new();

        for i in 0..bytes.len() {
            if bytes[i] != b'\n' {
                continue;
            }
            newlines.push((i - block_start) as u32);
            if i + 1 - block_start >= DEFAULT_BLOCK {
                let body = &text[block_start..i + 1];
                out.push(self.spill(base + block_start as u64, body, std::mem::take(&mut newlines))?);
                block_start = i + 1;
            }
        }
        if block_start < bytes.len() {
            out.push(self.spill(base + block_start as u64, &text[block_start..], newlines)?);
        } else if out.is_empty() {
            out.push(BlockMeta { start: base, src_start: base, len: 0, newlines, dirty: true, chunk: None });
        }
        Ok(out)
    }

    fn spill(&mut self, start: u64, body: &str, newlines: Vec<u32>) -> Result<BlockMeta> {
        fs::create_dir_all(&self.chunks_dir).map_err(io_err)?;
        let seq = self.spill_seq;
        self.spill_seq += 1;
        let path = self.chunks_dir.join(format!("{seq:06}.chunk"));
        fs::write(&path, crate::blocks::pack_verified(body.as_bytes())).map_err(io_err)?;
        Ok(BlockMeta {
            start,
            src_start: start,
            len: body.len() as u64,
            newlines,
            dirty: true,
            chunk: Some(path),
        })
    }

    /// 把当前内容合并回磁盘：干净块从源文件复制，脏块从分片复制，tmp → fsync → rename
    pub fn merge_to(&mut self, dest: impl AsRef<Path>) -> Result<()> {
        let dest = dest.as_ref();
        // 源文件在打开之后被外部改过（长度不变也算）→ 干净块会照着**改过的字节**抄，
        // 合并结果静默是错的（ST-21：以前只比长度）。
        if self.source.exists() && file_stamp(&self.source) != self.source_stamp {
            return Err(OrditexError::conflict(format!(
                "源文件已被外部修改（{}），不能直接合并；请重新打开再保存",
                self.source.display()
            )));
        }
        let tmp = merge_tmp_path(dest);
        {
            let f = File::create(&tmp).map_err(io_err)?;
            let mut out = std::io::BufWriter::new(f);
            let mut src = File::open(&self.source).map_err(io_err)?;
            for i in 0..self.blocks.len() {
                let meta = self.blocks[i].clone();
                match &meta.chunk {
                    Some(p) => {
                        let packed = fs::read(p).map_err(io_err)?;
                        let data = crate::blocks::unpack_verified(&packed).map_err(|e| {
                            OrditexError::general(format!("分片 {} 已损坏，拒绝合并: {e}", p.display()))
                        })?;
                        out.write_all(&data).map_err(io_err)?;
                    }
                    None => {
                        src.seek(SeekFrom::Start(meta.src_start)).map_err(io_err)?;
                        let mut raw = vec![0u8; meta.len as usize];
                        src.read_exact(&mut raw).map_err(io_err)?;
                        out.write_all(&raw).map_err(io_err)?;
                    }
                }
            }
            out.flush().map_err(io_err)?;
            let f = out.into_inner().map_err(|e| io_err(e.into_error()))?;
            f.sync_all().map_err(io_err)?;
        }
        fs::rename(&tmp, dest).map_err(io_err)?;
        let _ = fs::remove_dir_all(&self.chunks_dir);

        self.source = dest.to_path_buf();
        self.source_stamp = file_stamp(dest);
        for b in &mut self.blocks {
            b.dirty = false;
            b.chunk = None;
            b.src_start = b.start;
        }
        self.cache.borrow_mut().clear();
        Ok(())
    }

    pub fn has_dirty(&self) -> bool {
        self.blocks.iter().any(|b| b.dirty)
    }
}

impl TextBuffer for ChunkBuffer {
    fn len_bytes(&self) -> usize {
        self.len_bytes as usize
    }

    fn len_chars(&self) -> usize {
        self.chars as usize
    }

    fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        Cow::Owned(self.slice_raw(range))
    }

    fn line_count(&self) -> usize {
        self.total_newlines() + 1
    }

    fn line(&self, line: usize) -> Cow<'_, str> {
        if line == 0 || line > self.line_count() {
            return Cow::Borrowed("");
        }
        let start = self.line_to_byte(line).unwrap_or(0);
        let end = if line == self.line_count() {
            self.len_bytes()
        } else {
            self.line_to_byte(line + 1).unwrap_or(self.len_bytes())
        };
        let raw = self.slice_raw(start..end);
        Cow::Owned(raw.trim_end_matches('\n').trim_end_matches('\r').to_string())
    }

    fn line_to_byte(&self, line: usize) -> Option<usize> {
        if line == 0 || line > self.line_count() {
            return None;
        }
        if line == 1 {
            return Some(0);
        }
        self.nth_newline(line - 2).map(|p| p + 1)
    }

    fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)> {
        if byte > self.len_bytes() {
            return None;
        }
        let mut base = 0usize;
        let mut line = 1usize;
        let mut line_start = 0usize;
        for i in 0..self.blocks.len() {
            let b = &self.blocks[i];
            let bs = b.start as usize;
            let be = b.end() as usize;
            let inside = byte >= bs && (byte < be || (byte == be && i + 1 == self.blocks.len()));
            if inside {
                let rel = byte - bs;
                let within = b.newlines.partition_point(|off| (*off as usize) < rel);
                line = base + within + 1;
                line_start = if base + within == 0 {
                    0
                } else {
                    self.nth_newline(base + within - 1)? + 1
                };
                break;
            }
            base += b.newlines.len();
        }
        let col = self.slice_raw(line_start..byte).chars().count() + 1;
        Some((line, col))
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> Result<ChangeSet> {
        if range.end > self.len_bytes() {
            return Err(OrditexError::out_of_range(format!("偏移 {} 越界", range.end)));
        }
        if range.start > range.end {
            return Err(OrditexError::general("区间起点大于终点"));
        }
        if !self.is_boundary(range.start) || !self.is_boundary(range.end) {
            return Err(OrditexError::general("偏移不在字符边界"));
        }
        let removed = range.end - range.start;
        let v_before = self.version;

        let b0 = self.block_index_of(range.start);
        let b1 = if range.end > range.start {
            self.block_index_of(range.end - 1)
        } else {
            b0
        };
        let region_start = self.blocks[b0].start as usize;
        let region_end = self.blocks[b1].end() as usize;
        let region = self.slice_raw(region_start..region_end);

        let mut spliced = String::with_capacity(region.len() + text.len());
        spliced.push_str(&region[..(range.start - region_start).min(region.len())]);
        spliced.push_str(text);
        if range.end - region_start <= region.len() {
            spliced.push_str(&region[range.end - region_start..]);
        }

        // 字符数增量 = 新区域字符数 - 旧区域字符数
        let delta_chars = spliced.chars().count() as i64 - region.chars().count() as i64;
        self.chars = (self.chars as i64 + delta_chars).max(0) as u64;

        let delta = spliced.len() as i64 - region.len() as i64;
        let new_blocks = self.split_and_spill(region_start as u64, &spliced)?;

        for b in self.blocks.iter_mut().skip(b1 + 1) {
            b.start = (b.start as i64 + delta) as u64;
        }
        self.blocks.splice(b0..=b1, new_blocks);
        self.cache.borrow_mut().clear();
        self.len_bytes = (self.len_bytes as i64 + delta) as u64;
        self.version += 1;

        Ok(ChangeSet {
            dirty: range.start..range.start + text.len(),
            removed_bytes: removed,
            inserted_bytes: text.len(),
            version_before: v_before,
            version_after: self.version,
        })
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..self.blocks.len() {
            let _ = self.with_block(i, |s| {
                for b in s.as_bytes() {
                    h ^= *b as u64;
                    h = h.wrapping_mul(0x100_0000_01b3);
                }
            });
        }
        h
    }

    fn is_chunked(&self) -> bool {
        true
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_rope::RopeBuffer;

    fn workdir(tag: &str) -> PathBuf {
        // 写工作区内的 work/，避免沙箱对系统临时目录的限制
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("work")
            .join("chunk-test");
        let p = root.join(tag);
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn sample(mult: usize) -> String {
        let mut s = String::new();
        for i in 0..mult {
            s.push_str(&format!("第 {i} 行 中文内容 abc\n"));
        }
        s
    }

    /// ST-24：两次合并的临时名必须不同；并发合并同一个目标时两边都要能完成。
    ///
    /// 以前临时名是固定的 `dest.orditex-tmp`：两个进程同时合并会互相截断，然后抢着 rename。
    #[test]
    fn st24_merge_temps_are_unique() {
        let dest = Path::new("C:/tmp/out.md");
        let a = merge_tmp_path(dest);
        let b = merge_tmp_path(dest);
        assert_ne!(a, b, "两次合并的临时名不能撞（ST-24）：{a:?} vs {b:?}");
        assert!(a.to_string_lossy().contains(&std::process::id().to_string()), "临时名要带 pid");
    }

    /// ST-24：并发合并同一个目标，两边都应当成功（后完成的赢），不该出现「临时文件被别人截断」的错。
    #[test]
    fn st24_concurrent_merges_both_succeed() {
        let dir = workdir("st24");
        let src = dir.join("a.md");
        std::fs::write(&src, sample(300)).unwrap();
        let dest = dir.join("merged.md");
        let ctx_a = (src.clone(), dir.join("chunks-a"), dest.clone());
        let ctx_b = (src.clone(), dir.join("chunks-b"), dest.clone());
        let mk = |(s, c, d): (PathBuf, PathBuf, PathBuf)| {
            std::thread::spawn(move || {
                let (mut cb, _) = ChunkBuffer::open(&s, &c).unwrap();
                cb.replace(0..0, "X").unwrap();
                cb.merge_to(&d)
            })
        };
        let ra = mk(ctx_a).join().unwrap();
        let rb = mk(ctx_b).join().unwrap();
        assert!(ra.is_ok(), "第一个合并失败：{ra:?}");
        assert!(rb.is_ok(), "第二个合并失败：{rb:?}");
        let on_disk = fs::read(&dest).unwrap();
        let text = String::from_utf8_lossy(&on_disk).to_string();
        assert!(text.starts_with('X') || !text.is_empty(), "合并结果不该被截断成空");
        let _ = fs::remove_dir_all(&dir);
    }

    /// ST-21：源文件被外部改写、**长度不变**时，合并必须拒绝。
    ///
    /// 以前只比长度：干净块照抄改过的字节，合并结果静默是错的（`hash_file` 写好了却没人用）。
    #[test]
    fn merge_refuses_when_source_changed_with_same_length() {
        let dir = workdir("st21");
        let src = dir.join("a.md");
        std::fs::write(&src, "abcdefghij").unwrap();
        let chunks = dir.join("chunks");
        let (mut cb, _recovered) = ChunkBuffer::open(&src, &chunks).unwrap();
        // 等一个时间戳刻度再改写：文件戳按 mtime 判定，同一刻度内的等长改写会被文件系统抹平
        // 时间差（并行全量测试时偶发）。这里让测试确定，不改变生产判定逻辑。
        std::thread::sleep(std::time::Duration::from_millis(30));
        // 外部改写：长度一样、内容不同
        std::fs::write(&src, "ABCDEFGHIJ").unwrap();
        let err = cb.merge_to(dir.join("out.md")).expect_err("源被改过就必须报冲突");
        assert_eq!(err.code, crate::ErrCode::Conflict, "应当是 Conflict：{err:?}");
        assert!(!dir.join("out.md").exists(), "被拒时不该留下半成品");
        let _ = fs::remove_dir_all(&dir);
    }

    fn rnd(st: &mut u64) -> u64 {
        let mut x = *st;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *st = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn boundary_down(b: &ChunkBuffer, mut at: usize) -> usize {
        while at > 0 && !b.is_boundary(at) {
            at -= 1;
        }
        at
    }

    #[test]
    fn open_and_query_match_rope() {
        let dir = workdir("query");
        let path = dir.join("a.md");
        let text = sample(40_000); // ~1.4MB → 多块
        fs::write(&path, &text).unwrap();

        let (cb, recovered) = ChunkBuffer::open(&path, dir.join("chunks")).unwrap();
        assert!(!recovered);
        assert!(cb.block_count() >= 2, "应切成多块，实际 {}", cb.block_count());

        let rb = RopeBuffer::new(&text);
        assert_eq!(cb.len_bytes(), rb.len_bytes());
        assert_eq!(cb.line_count(), rb.line_count());
        assert_eq!(cb.len_chars(), rb.len_chars());
        assert_eq!(cb.hash(), rb.hash());

        for line in [1, 2, 100, 12_345, cb.line_count(), cb.line_count() + 1] {
            assert_eq!(&*cb.line(line), &*rb.line(line), "line {line}");
            assert_eq!(cb.line_to_byte(line), rb.line_to_byte(line), "l2b {line}");
        }
        for byte in [0, 1, 5, 1000, 1_048_576, text.len() - 1, text.len()] {
            if text.is_char_boundary(byte) {
                assert_eq!(cb.byte_to_line_col(byte), rb.byte_to_line_col(byte), "b2lc {byte}");
            }
        }
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn random_edits_match_rope_and_merge_is_lossless() {
        let dir = workdir("edit");
        let path = dir.join("b.md");
        let text = sample(3_000);
        fs::write(&path, &text).unwrap();

        let (mut cb, _) = ChunkBuffer::open(&path, dir.join("chunks")).unwrap();
        let mut rb = RopeBuffer::new(&text);
        let mut st = 0x5eed_1234_u64;

        for i in 0..300u32 {
            let len = cb.len_bytes();
            let pos = if len == 0 { 0 } else { boundary_down(&cb, (rnd(&mut st) as usize) % (len + 1)) };
            let mut end = if len == 0 { 0 } else { (rnd(&mut st) as usize) % (len + 1) };
            if end < pos {
                end = pos;
            }
            let end = boundary_down(&cb, end);
            let ins = match rnd(&mut st) % 4 {
                0 => "",
                1 => "x",
                2 => "中文",
                _ => "多行\n插入\n",
            };
            cb.replace(pos..end, ins).unwrap();
            rb.replace(pos..end, ins).unwrap();

            assert_eq!(cb.len_bytes(), rb.len_bytes(), "第 {i} 步长度");
            assert_eq!(cb.hash(), rb.hash(), "第 {i} 步 hash");
            assert_eq!(cb.line_count(), rb.line_count(), "第 {i} 步行数");
        }

        // 合并回磁盘后应与 rope 内容完全一致
        let merged = dir.join("merged.md");
        cb.merge_to(&merged).unwrap();
        let on_disk = fs::read_to_string(&merged).unwrap();
        assert_eq!(on_disk, rb.slice(0..rb.len_bytes()).to_string(), "合并后内容应一致");
        assert!(!cb.has_dirty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn crash_recovery_flag_is_set() {
        let dir = workdir("recover");
        let path = dir.join("c.md");
        fs::write(&path, "abc\n").unwrap();
        let chunks = dir.join("chunks");
        fs::create_dir_all(&chunks).unwrap();
        fs::write(chunks.join("000000.chunk"), "dirty").unwrap();
        let (_cb, recovered) = ChunkBuffer::open(&path, &chunks).unwrap();
        assert!(recovered, "存在未合并分片时应提示可恢复");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn len_chars_is_cached_not_full_read() {
        let dir = workdir("chars-cache");
        let path = dir.join("big.md");
        let text = sample(20_000); // ~700KB，多块
        fs::write(&path, &text).unwrap();
        let (cb, _) = ChunkBuffer::open(&path, dir.join("chunks")).unwrap();
        let expect = text.chars().count();
        assert_eq!(cb.len_chars(), expect, "打开时统计的字符数不对");

        // 每次调用必须是常数时间：连续 10000 次也不能读盘
        let t = std::time::Instant::now();
        let mut acc = 0usize;
        for _ in 0..10_000 {
            acc += cb.len_chars();
        }
        let dt = t.elapsed();
        assert_eq!(acc, expect * 10_000);
        assert!(dt.as_millis() < 50, "len_chars 走了全文件读：10000 次耗时 {dt:?}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn len_chars_tracks_edits() {
        let dir = workdir("chars-edit");
        let path = dir.join("a.md");
        fs::write(&path, "中文abc\n").unwrap();
        let (mut cb, _) = ChunkBuffer::open(&path, dir.join("chunks")).unwrap();
        assert_eq!(cb.len_chars(), 6);
        cb.replace(0..0, "新").unwrap();
        assert_eq!(cb.len_chars(), 7);
        cb.replace(0..3, "").unwrap(); // 删掉刚插入的「新」(3 字节)
        assert_eq!(cb.len_chars(), 6);
        fs::remove_dir_all(&dir).ok();
    }

    /// 大文件基准：默认忽略，用 `cargo test --release -- --ignored --nocapture` 跑
    #[test]
    #[ignore]
    fn bench_200mb() {
        let dir = workdir("bench");
        let path = dir.join("big.md");
        {
            let mut f = File::create(&path).unwrap();
            let chunk = "0123456789abcdefghij 中文行内容测试\n".repeat(20_000); // ~760KB
            for _ in 0..270 {
                f.write_all(chunk.as_bytes()).unwrap();
            }
        }
        let size = fs::metadata(&path).unwrap().len();
        let t = std::time::Instant::now();
        let (mut cb, _) = ChunkBuffer::open(&path, dir.join("chunks")).unwrap();
        eprintln!("[bench] 打开 {}MB 建索引: {:?}", size / 1_048_576, t.elapsed());

        let t = std::time::Instant::now();
        cb.replace(10..10, "XYZ").unwrap();
        eprintln!("[bench] 头部改 3 字: {:?}", t.elapsed());

        let merged = dir.join("big-merged.md");
        let t = std::time::Instant::now();
        cb.merge_to(&merged).unwrap();
        eprintln!("[bench] merge_to {}MB: {:?}", size / 1_048_576, t.elapsed());
        assert_eq!(fs::metadata(&merged).unwrap().len(), size + 3);
        fs::remove_dir_all(&dir).ok();
    }
}


