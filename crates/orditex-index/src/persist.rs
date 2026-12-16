//! `.orditex/index/` 的落盘格式（自定格式，见 crate 文档 §格式）。
//!
//! 目录内容：
//! ```text
//! .orditex/index/
//!   head.json            ← 第一真相源：格式版本 + 当前代的段清单（原子写）
//!   base-000007.idx      ← 全量段：文档表（路径 + 元数据 + 正文），LZ4 压缩
//!   delta-000007.log     ← 增量段：追加写，一条记录一次编辑
//! ```
//!
//! 每个文件都带**格式版本号 + 校验和**：
//! - `head.json`：`magic` + `format`，JSON 解析失败即视为损坏；
//! - `base-*.idx`：8 字节 magic + `u32 format` + `u32 flags` + 未压缩长度 + FNV-1a 64 校验 + 压缩长度；
//! - `delta-*.log`：逐条 `[u32 body_len][body][u64 crc]`，尾部撕裂（进程被杀）能被识别并丢弃。
//!
//! 任何一步校验不过 → 上层（[`crate::Index::open`]）整个重建，而不是静默返回空结果。
//!
//! 为什么索引里存了正文：判定命中、算行列、切片段都必须逐字扫原文（子串语义，中英混排也要
//! 命中），存一份归一化前的 UTF-8 原文让「验证」不进磁盘；正文用 LZ4 压过，体积见 crate 文档。

use std::path::{Path, PathBuf};

use orditex_core::{OrditexError, Result};
use orditex_store::atomic::write_atomic;
use orditex_store::util::fnv1a64;
use serde::{Deserialize, Serialize};

/// `.orditex/` 下的索引目录名。
pub const INDEX_DIR: &str = "index";
/// 落盘格式版本。改动格式必须 +1（上层见到不认识的版本就重建）。
pub const FORMAT_VERSION: u32 = 1;
/// `head.json` 的 magic。
pub const HEAD_MAGIC: &str = "ORDITEXIDX";
const HEAD_FILE: &str = "head.json";
const BASE_MAGIC: &[u8; 8] = b"LIDXBASE";
const FLAG_LZ4: u32 = 1;

/// `<root>/.orditex/index`。
pub fn dir_of(root: &Path) -> PathBuf {
    root.join(".orditex").join(INDEX_DIR)
}
pub fn head_path(dir: &Path) -> PathBuf {
    dir.join(HEAD_FILE)
}
pub fn base_name(generation: u64) -> String {
    format!("base-{generation:06}.idx")
}
pub fn delta_name(generation: u64) -> String {
    format!("delta-{generation:06}.log")
}

/// `head.json` 的内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub magic: String,
    /// 落盘格式版本。
    pub format: u32,
    /// 代：每次 checkpoint 递增，老代文件在 head 落盘后删除。
    pub generation: u64,
    /// 全量段文件名（相对索引目录）。
    pub base: String,
    /// 增量段文件名（按重放顺序）。
    pub deltas: Vec<String>,
    pub docs: u32,
    pub chars: u64,
    pub saved_at: String,
}

impl Head {
    pub fn new(generation: u64, base: String, docs: u32, chars: u64) -> Self {
        Self {
            magic: HEAD_MAGIC.to_string(),
            format: FORMAT_VERSION,
            generation,
            base,
            deltas: Vec::new(),
            docs,
            chars,
            saved_at: orditex_store::clock::rfc3339(std::time::SystemTime::now()),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.magic != HEAD_MAGIC {
            return Err(OrditexError::general(format!("索引头 magic 不对: {}", self.magic)));
        }
        if self.format != FORMAT_VERSION {
            return Err(OrditexError::general(format!(
                "索引格式版本不匹配: 磁盘 {} / 本程序 {}",
                self.format, FORMAT_VERSION
            )));
        }
        Ok(())
    }
}

/// 一篇文档在索引里的持久化形态（全量段与增量段共用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRecord {
    pub path: String,
    pub mtime_ms: i64,
    pub size: u64,
    pub hash: u64,
    pub chars: u32,
    pub words: u32,
    pub text: String,
}

/// 借用的文档记录（写全量段用，避免为了落盘再复制一份正文）。
#[derive(Debug, Clone, Copy)]
pub struct RecordRef<'a> {
    pub path: &'a str,
    pub mtime_ms: i64,
    pub size: u64,
    pub hash: u64,
    pub chars: u32,
    pub words: u32,
    pub text: &'a str,
}

/// 增量段里的一条记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaRec {
    Upsert(DocRecord),
    Delete(String),
}

const KIND_UPSERT: u8 = 0;
const KIND_DELETE: u8 = 1;

// ---------------------------------------------------------------- 编解码基元

fn put_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(OrditexError::general(format!("索引数据被截断（还需要 {n} 字节）")));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }
    fn i64(&mut self) -> Result<i64> {
        Ok(self.u64()? as i64)
    }
    fn str(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| OrditexError::general("索引里的字符串不是 UTF-8"))
    }
}

impl DocRecord {
    fn encode(&self, out: &mut Vec<u8>) {
        self.as_ref().encode(out);
    }
    fn decode(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self {
            path: r.str()?,
            mtime_ms: r.i64()?,
            size: r.u64()?,
            hash: r.u64()?,
            chars: r.u32()?,
            words: r.u32()?,
            text: r.str()?,
        })
    }
    pub fn as_ref(&self) -> RecordRef<'_> {
        RecordRef {
            path: &self.path,
            mtime_ms: self.mtime_ms,
            size: self.size,
            hash: self.hash,
            chars: self.chars,
            words: self.words,
            text: &self.text,
        }
    }
}

impl RecordRef<'_> {
    fn encode(&self, out: &mut Vec<u8>) {
        put_str(out, self.path);
        put_i64(out, self.mtime_ms);
        put_u64(out, self.size);
        put_u64(out, self.hash);
        put_u32(out, self.chars);
        put_u32(out, self.words);
        put_str(out, self.text);
    }
}

// ---------------------------------------------------------------- 全量段

/// 写全量段（原子写）。返回段文件名。
pub fn write_base(dir: &Path, generation: u64, recs: &[DocRecord]) -> Result<String> {
    let refs: Vec<RecordRef<'_>> = recs.iter().map(|r| r.as_ref()).collect();
    write_base_refs(dir, generation, &refs)
}

/// 写全量段（借用形态，避免复制正文）。
pub fn write_base_refs(dir: &Path, generation: u64, recs: &[RecordRef<'_>]) -> Result<String> {
    let cap = recs.iter().map(|r| r.text.len() + r.path.len() + 48).sum::<usize>() + 4;
    let mut payload: Vec<u8> = Vec::with_capacity(cap);
    put_u32(&mut payload, recs.len() as u32);
    for r in recs {
        r.encode(&mut payload);
    }
    let crc = fnv1a64(&payload);
    let comp = lz4_flex::compress_prepend_size(&payload);
    let mut file: Vec<u8> = Vec::with_capacity(comp.len() + 48);
    file.extend_from_slice(BASE_MAGIC);
    put_u32(&mut file, FORMAT_VERSION);
    put_u32(&mut file, FLAG_LZ4);
    put_u64(&mut file, payload.len() as u64);
    put_u64(&mut file, crc);
    put_u64(&mut file, comp.len() as u64);
    file.extend_from_slice(&comp);

    let name = base_name(generation);
    write_atomic(&dir.join(&name), &file)?;
    Ok(name)
}

/// 读全量段。任何校验失败都返回错误（上层据此重建）。
pub fn read_base(dir: &Path, name: &str) -> Result<Vec<DocRecord>> {
    let path = dir.join(name);
    let bytes = std::fs::read(&path)
        .map_err(|e| OrditexError::general(format!("索引全量段读不出来 {}: {e}", path.display())))?;
    if bytes.len() < 40 || &bytes[..8] != BASE_MAGIC {
        return Err(OrditexError::general("索引全量段 magic 不对"));
    }
    let mut r = Reader::new(&bytes[8..]);
    let format = r.u32()?;
    if format != FORMAT_VERSION {
        return Err(OrditexError::general(format!(
            "索引全量段格式版本不匹配: 磁盘 {format} / 本程序 {FORMAT_VERSION}"
        )));
    }
    let flags = r.u32()?;
    let raw_len = r.u64()? as usize;
    let crc = r.u64()?;
    let comp_len = r.u64()? as usize;
    let body = r.take(comp_len)?;
    let payload = if flags & FLAG_LZ4 != 0 {
        lz4_flex::decompress_size_prepended(body)
            .map_err(|e| OrditexError::general(format!("索引全量段解压失败: {e}")))?
    } else {
        body.to_vec()
    };
    if payload.len() != raw_len {
        return Err(OrditexError::general(format!(
            "索引全量段长度不符: 头写 {raw_len} / 实际 {}",
            payload.len()
        )));
    }
    if fnv1a64(&payload) != crc {
        return Err(OrditexError::general("索引全量段校验和不符（文件被改动或写坏了）"));
    }
    let mut p = Reader::new(&payload);
    let count = p.u32()? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(DocRecord::decode(&mut p)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------- 增量段

fn frame(body: &[u8], out: &mut Vec<u8>) {
    put_u32(out, body.len() as u32);
    out.extend_from_slice(body);
    put_u64(out, fnv1a64(body));
}

/// 编码一条「新增/更新」记录（含长度与校验和）。
pub fn encode_upsert(rec: &DocRecord) -> Vec<u8> {
    let mut body = Vec::with_capacity(rec.text.len() + rec.path.len() + 48);
    put_u8(&mut body, KIND_UPSERT);
    rec.encode(&mut body);
    let mut out = Vec::with_capacity(body.len() + 12);
    frame(&body, &mut out);
    out
}

/// 编码一条「删除」记录。
pub fn encode_delete(path: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(path.len() + 8);
    put_u8(&mut body, KIND_DELETE);
    put_str(&mut body, path);
    let mut out = Vec::with_capacity(body.len() + 12);
    frame(&body, &mut out);
    out
}

/// 把一批记录编码成增量段字节。
pub fn encode_delta(recs: &[DeltaRec]) -> Vec<u8> {
    let mut out = Vec::new();
    for rec in recs {
        match rec {
            DeltaRec::Upsert(d) => out.extend_from_slice(&encode_upsert(d)),
            DeltaRec::Delete(p) => out.extend_from_slice(&encode_delete(p)),
        }
    }
    out
}

/// 追加到增量段（**不 fsync**：索引可重建，崩溃后由「与磁盘一致性检查」补齐）。
pub fn append_delta(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| OrditexError::general(format!("建索引目录失败: {e}")))?;
    let path = dir.join(name);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| OrditexError::general(format!("打开增量段失败 {}: {e}", path.display())))?;
    f.write_all(bytes)
        .map_err(|e| OrditexError::general(format!("写增量段失败 {}: {e}", path.display())))?;
    Ok(())
}

/// 读增量段。返回 `(记录, 尾部是否撕裂)`：撕裂表示进程在写这条记录时被杀，
/// 撕裂之前的记录全部有效（这不是损坏，不需要重建）。
pub fn read_delta(dir: &Path, name: &str) -> Result<(Vec<DeltaRec>, bool)> {
    let path = dir.join(name);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), false)),
        Err(e) => return Err(OrditexError::general(format!("增量段读不出来 {}: {e}", path.display()))),
    };
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let mut r = Reader::new(&bytes[pos..]);
        let Ok(body_len) = r.u32() else {
            return Ok((out, true)); // 长度字段都没写完 → 撕裂
        };
        if r.remaining() < body_len as usize + 8 {
            return Ok((out, true));
        }
        let body = r.take(body_len as usize)?;
        let crc = r.u64()?;
        if fnv1a64(body) != crc {
            return Ok((out, true));
        }
        pos += 4 + body_len as usize + 8;
        let mut br = Reader::new(body);
        match br.u8()? {
            KIND_UPSERT => out.push(DeltaRec::Upsert(DocRecord::decode(&mut br)?)),
            KIND_DELETE => out.push(DeltaRec::Delete(br.str()?)),
            other => {
                return Err(OrditexError::general(format!("增量段里有不认识的记录类型 {other}")));
            }
        }
    }
    Ok((out, false))
}

// ---------------------------------------------------------------- head

/// 读 `head.json`。`Ok(None)` = 没有索引（首次打开）；`Err` = 损坏/版本不符。
pub fn read_head(dir: &Path) -> Result<Option<Head>> {
    let path = head_path(dir);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(OrditexError::general(format!("索引头读不出来 {}: {e}", path.display()))),
    };
    let head: Head = serde_json::from_slice(&bytes)
        .map_err(|e| OrditexError::general(format!("索引头解析失败（视为损坏）: {e}")))?;
    head.validate()?;
    Ok(Some(head))
}

/// 写 `head.json`（原子写）。**必须最后写**：老 head 一直指向自洽的旧代。
pub fn write_head(dir: &Path, head: &Head) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| OrditexError::general(format!("建索引目录失败: {e}")))?;
    let mut bytes = serde_json::to_vec_pretty(head)
        .map_err(|e| OrditexError::general(format!("索引头序列化失败: {e}")))?;
    bytes.push(b'\n');
    write_atomic(&head_path(dir), &bytes)
}

/// 删掉不属于当前代的段文件。返回删除个数。
pub fn cleanup(dir: &Path, keep: &[String]) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let ours = name.starts_with("base-") || name.starts_with("delta-");
        if ours && !keep.iter().any(|k| k == &name) {
            if std::fs::remove_file(e.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// 索引目录占用字节数。
pub fn dir_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(path: &str, text: &str) -> DocRecord {
        DocRecord {
            path: path.to_string(),
            mtime_ms: 42,
            size: text.len() as u64,
            hash: fnv1a64(text.as_bytes()),
            chars: text.chars().count() as u32,
            words: 1,
            text: text.to_string(),
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../work/index-test")
            .join(name);
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn base_roundtrip() {
        let dir = tmp("fmt-base");
        let recs = vec![rec("a.md", "中文abc中文"), rec("b.md", "hello world")];
        let name = write_base(&dir, 1, &recs).unwrap();
        assert_eq!(read_base(&dir, &name).unwrap(), recs);
    }

    #[test]
    fn base_detects_bitflip() {
        let dir = tmp("fmt-flip");
        let name = write_base(&dir, 1, &[rec("a.md", "中文abc中文 hello")]).unwrap();
        let path = dir.join(&name);
        let mut bytes = std::fs::read(&path).unwrap();
        let n = bytes.len();
        bytes[n - 3] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        let err = read_base(&dir, &name).unwrap_err();
        assert!(err.message.contains("校验和") || err.message.contains("解压"));
    }

    #[test]
    fn delta_roundtrip_and_torn_tail() {
        let dir = tmp("fmt-delta");
        let recs = vec![DeltaRec::Upsert(rec("a.md", "x")), DeltaRec::Delete("b.md".into())];
        let bytes = encode_delta(&recs);
        append_delta(&dir, "delta-000001.log", &bytes).unwrap();
        let (got, torn) = read_delta(&dir, "delta-000001.log").unwrap();
        assert_eq!(got, recs);
        assert!(!torn);

        // 模拟进程在写第三条记录时被杀
        append_delta(&dir, "delta-000001.log", &bytes[..bytes.len() / 2]).unwrap();
        let (got, torn) = read_delta(&dir, "delta-000001.log").unwrap();
        assert_eq!(got, recs);
        assert!(torn);
    }

    #[test]
    fn head_roundtrip_and_rejects_bad_version() {
        let dir = tmp("fmt-head");
        let h = Head::new(3, base_name(3), 7, 100);
        write_head(&dir, &h).unwrap();
        assert_eq!(read_head(&dir).unwrap().unwrap(), h);

        let mut bad = read_head(&dir).unwrap().unwrap();
        bad.format = 999;
        write_head(&dir, &bad).unwrap();
        assert!(read_head(&dir).unwrap_err().message.contains("版本"));
    }

    #[test]
    fn cleanup_keeps_only_current_generation() {
        let dir = tmp("fmt-cleanup");
        write_base(&dir, 1, &[rec("a.md", "x")]).unwrap();
        write_base(&dir, 2, &[rec("a.md", "y")]).unwrap();
        let n = cleanup(&dir, &[base_name(2)]);
        assert_eq!(n, 1);
        assert!(dir.join(base_name(2)).exists());
    }
}

