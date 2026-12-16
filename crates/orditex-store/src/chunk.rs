//! 大文件分片合并（契约 03 §5）：干净块从源文件流式复制，脏块用 `<n>.chunk`。
//!
//! 合并写临时文件 → `fsync` → `rename` 原子替换；合并期间**源文件只读打开**，
//! 因此源文件对外始终可读。合并成功后删除整个 `chunks/<slug>/` 目录。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use orditex_core::layout::{ChunkIndex, ChunkSpan};
use orditex_core::{OrditexError, Result};

use crate::atomic::{write_atomic_str, write_atomic_stream};
use crate::util::{ensure_dir, fnv1a64, fnv1a64_update, io_error, read_bytes};

/// 默认块大小：1 MiB（契约 03 §5）。
pub const DEFAULT_CHUNK_SIZE: u64 = 1 << 20;
/// 复制缓冲：1 MiB（64 KiB 太小，200MB 合并要多花一倍时间在 syscall 上）。
const COPY_BUF: usize = 1 << 20;

pub fn index_path(chunks_dir: &Path) -> PathBuf {
    chunks_dir.join("index.json")
}

/// 第 `n` 个脏块的正文文件 `<n>.chunk`。
pub fn chunk_path(chunks_dir: &Path, n: usize) -> PathBuf {
    chunks_dir.join(format!("{n}.chunk"))
}

pub fn read_index(chunks_dir: &Path) -> Result<ChunkIndex> {
    let path = index_path(chunks_dir);
    if !path.exists() {
        return Err(OrditexError::not_found(format!("分片索引不存在: {}", path.display())));
    }
    let bytes = read_bytes(&path)?;
    let text = String::from_utf8(bytes)
        .map_err(|e| OrditexError::general(format!("{} 不是 UTF-8: {e}", path.display())))?;
    serde_json::from_str(&text)
        .map_err(|e| OrditexError::general(format!("{} 解析失败: {e}", path.display())))
}

pub fn write_index(chunks_dir: &Path, index: &ChunkIndex) -> Result<()> {
    ensure_dir(chunks_dir)?;
    let mut text = serde_json::to_string_pretty(index)
        .map_err(|e| OrditexError::general(format!("分片索引序列化失败: {e}")))?;
    text.push('\n');
    write_atomic_str(&index_path(chunks_dir), &text)
}

/// 按行边界规划分片（`chunk_size` 只是上限，真正的切点落在 `\n` 之后）。
pub fn plan_index(doc: &str, source: &Path, chunk_size: u64) -> Result<ChunkIndex> {
    let chunk_size = chunk_size.max(4096);
    let mut file = File::open(source).map_err(|e| io_error(source, e))?;
    let source_len = file.metadata().map_err(|e| io_error(source, e))?.len();

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = vec![0u8; COPY_BUF];
    let mut spans: Vec<ChunkSpan> = Vec::new();
    let mut span_start: u64 = 0;
    let mut last_nl: Option<u64> = None;
    let mut pos: u64 = 0;

    loop {
        let n = file.read(&mut buf).map_err(|e| io_error(source, e))?;
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        hash = fnv1a64_update(hash, slice);
        for (i, b) in slice.iter().enumerate() {
            if *b != b'\n' {
                continue;
            }
            let abs = pos + i as u64 + 1;
            if abs - span_start >= chunk_size {
                let cut = abs;
                spans.push(ChunkSpan { start: span_start, len: cut - span_start, dirty: false });
                span_start = cut;
                last_nl = None;
            } else {
                last_nl = Some(abs);
            }
        }
        pos += n as u64;
        // 缓冲走完但已超限且没有换行：只能硬切（超长单行，仍保证不越界）。
        if pos - span_start >= chunk_size && last_nl.is_none() {
            spans.push(ChunkSpan { start: span_start, len: pos - span_start, dirty: false });
            span_start = pos;
        }
    }
    if span_start < source_len || spans.is_empty() {
        spans.push(ChunkSpan { start: span_start, len: source_len - span_start, dirty: false });
    }

    Ok(ChunkIndex {
        doc: crate::util::normalize_rel(doc),
        source_len,
        source_hash: hash,
        chunk_size,
        chunks: spans,
    })
}

/// 合并统计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub bytes: u64,
    pub clean_blocks: usize,
    pub dirty_blocks: usize,
    pub elapsed: Duration,
}

/// 按 `index.json` 合并到 `dest`（原子替换）。`source` 只读打开。
pub fn merge(chunks_dir: &Path, source: &Path, dest: &Path) -> Result<MergeReport> {
    let started = Instant::now();
    let index = read_index(chunks_dir)?;
    validate(&index, source)?;

    let dirty_blocks = index.chunks.iter().filter(|c| c.dirty).count();
    let clean_blocks = index.chunks.len() - dirty_blocks;

    // 干净块需要源文件；全脏时源文件可以已经不在。
    let mut src = if clean_blocks > 0 {
        Some(File::open(source).map_err(|e| io_error(source, e))?)
    } else {
        None
    };

    let mut buf = vec![0u8; COPY_BUF];
    let mut written: u64 = 0;
    write_atomic_stream(dest, |out| {
        for (i, span) in index.chunks.iter().enumerate() {
            if span.dirty {
                let p = chunk_path(chunks_dir, i);
                let mut f = File::open(&p)?;
                let got = copy_limited(&mut f, out, span.len, &mut buf)?;
                if got != span.len {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("{} 长度 {} 与索引 {} 不符", p.display(), got, span.len),
                    ));
                }
                written += got;
            } else {
                let Some(src) = src.as_mut() else {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "干净块缺少源文件",
                    ));
                };
                src.seek(SeekFrom::Start(span.start))?;
                let got = copy_limited(src, out, span.len, &mut buf)?;
                if got != span.len {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        format!("源文件在 {} 处提前结束（需要 {} 字节）", span.start, span.len),
                    ));
                }
                written += got;
            }
        }
        Ok(())
    })?;

    Ok(MergeReport { bytes: written, clean_blocks, dirty_blocks, elapsed: started.elapsed() })
}

/// 合并成功后删除整个分片目录。
pub fn merge_and_cleanup(chunks_dir: &Path, source: &Path, dest: &Path) -> Result<MergeReport> {
    let report = merge(chunks_dir, source, dest)?;
    discard(chunks_dir)?;
    Ok(report)
}

/// 丢掉分片目录（合并完成 / 用户取消）。
pub fn discard(chunks_dir: &Path) -> Result<()> {
    if !chunks_dir.exists() {
        return Ok(());
    }
    crate::util::remove_dir_all_force(chunks_dir);
    if chunks_dir.exists() {
        return Err(OrditexError::general(format!("分片目录删不掉: {}", chunks_dir.display())));
    }
    Ok(())
}

/// 精确复制 `len` 字节（自带缓冲，避免 `std::io::copy` 的 8 KiB 小缓冲）。
fn copy_limited(
    src: &mut File,
    out: &mut File,
    len: u64,
    buf: &mut [u8],
) -> std::io::Result<u64> {
    let mut left = len;
    let mut done: u64 = 0;
    while left > 0 {
        let want = buf.len().min(left as usize);
        let n = src.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        left -= n as u64;
    }
    Ok(done)
}
/// 校验索引与源文件是否自洽（重叠 / 越界 / 源头变了都会返回错误）。
fn validate(index: &ChunkIndex, source: &Path) -> Result<()> {
    let mut expected_start: u64 = 0;
    for (i, span) in index.chunks.iter().enumerate() {
        if span.start != expected_start {
            return Err(OrditexError::conflict(format!(
                "分片 {i} 起点 {} 与期望 {expected_start} 不连续",
                span.start
            )));
        }
        if span.start + span.len > index.source_len {
            return Err(OrditexError::out_of_range(format!(
                "分片 {i} 越过源文件长度 {}",
                index.source_len
            )));
        }
        expected_start = span.start + span.len;
    }
    if expected_start != index.source_len {
        return Err(OrditexError::conflict(format!(
            "分片总长 {expected_start} 与 source_len {} 不符",
            index.source_len
        )));
    }
    if source.exists() {
        let meta = std::fs::metadata(source).map_err(|e| io_error(source, e))?;
        if meta.len() != index.source_len {
            return Err(OrditexError::conflict(format!(
                "源文件大小已变（现在 {}，索引 {}），请重新打开",
                meta.len(),
                index.source_len
            )));
        }
    }
    Ok(())
}

/// 计算源文件全文哈希（与 `plan_index` 的口径一致）。
pub fn hash_file(source: &Path) -> Result<u64> {
    let mut file = File::open(source).map_err(|e| io_error(source, e))?;
    let mut buf = vec![0u8; COPY_BUF];
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    loop {
        let n = file.read(&mut buf).map_err(|e| io_error(source, e))?;
        if n == 0 {
            break;
        }
        hash = fnv1a64_update(hash, &buf[..n]);
    }
    Ok(hash)
}

/// 便捷：把整份文件内容按 `chunk_size` 切成脏块（首次进入分片编辑时用）。
pub fn write_all_dirty(chunks_dir: &Path, index: &mut ChunkIndex, content: &[u8]) -> Result<()> {
    ensure_dir(chunks_dir)?;
    for (i, span) in index.chunks.iter_mut().enumerate() {
        let start = span.start as usize;
        let end = start + span.len as usize;
        let slice = content.get(start..end).ok_or_else(|| {
            OrditexError::out_of_range(format!("内容不足 {end} 字节，无法切块 {i}"))
        })?;
        crate::atomic::write_atomic(&chunk_path(chunks_dir, i), slice)?;
        span.dirty = true;
    }
    index.source_hash = fnv1a64(content);
    write_index(chunks_dir, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::remove_dir_all_force;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("chunk-{tag}-{}", std::process::id()));
        remove_dir_all_force(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn numbered_lines(n: usize) -> String {
        let mut s = String::new();
        for i in 0..n {
            s.push_str(&format!("第{i}行：海风很咸，潮水退了。\r\n"));
        }
        s
    }

    #[test]
    fn plan_index_cuts_on_line_boundaries() {
        let dir = tmpdir("plan");
        let src = dir.join("大文件.log");
        let text = numbered_lines(20_000);
        std::fs::write(&src, text.as_bytes()).unwrap();
        let index = plan_index("大文件.log", &src, 64 * 1024).unwrap();
        assert!(index.chunks.len() > 4, "块数 {}", index.chunks.len());
        assert_eq!(index.source_len, text.len() as u64);
        assert_eq!(index.source_hash, fnv1a64(text.as_bytes()));
        let bytes = text.as_bytes();
        // 每个切点都是换行之后
        for span in &index.chunks[..index.chunks.len() - 1] {
            let cut = (span.start + span.len) as usize;
            assert_eq!(bytes[cut - 1], b'\n', "切点 {cut} 不在行边界");
        }
        // 合起来正好覆盖全文
        let total: u64 = index.chunks.iter().map(|s| s.len).sum();
        assert_eq!(total, index.source_len);
        remove_dir_all_force(&dir);
    }

    #[test]
    fn merge_replaces_dirty_block_and_keeps_source() {
        let dir = tmpdir("merge");
        let src = dir.join("日志.log");
        let dest = dir.join("日志.log");
        let text = numbered_lines(4_000);
        std::fs::write(&src, text.as_bytes()).unwrap();

        let mut index = plan_index("日志.log", &src, 16 * 1024).unwrap();
        let chunks_dir = dir.join(".orditex/chunks/日志.log");
        ensure_dir(&chunks_dir).unwrap();
        write_index(&chunks_dir, &index).unwrap();

        // 把第 1 块标脏并改内容（长度不变：替换等长文本）
        let (start, len) = (index.chunks[1].start, index.chunks[1].len);
        let mut new_block = vec![b'x'; len as usize];
        new_block[len as usize - 2] = b'\r';
        new_block[len as usize - 1] = b'\n';
        crate::atomic::write_atomic(&chunk_path(&chunks_dir, 1), &new_block).unwrap();
        index.chunks[1].dirty = true;
        write_index(&chunks_dir, &index).unwrap();

        let report = merge_and_cleanup(&chunks_dir, &src, &dest).unwrap();
        assert_eq!(report.dirty_blocks, 1);
        assert!(report.clean_blocks >= 2);
        assert_eq!(report.bytes, text.len() as u64);

        let merged = std::fs::read(&dest).unwrap();
        let expect: Vec<u8> = text.as_bytes()[..start as usize]
            .iter()
            .chain(new_block.iter())
            .chain(text.as_bytes()[(start + len) as usize..].iter())
            .copied()
            .collect();
        assert_eq!(merged, expect);
        // 源文件仍然可读（合并没锁死、没破坏）
        assert_eq!(std::fs::read_to_string(&src).unwrap().len(), text.len());
        // 分片目录已删除
        assert!(!chunks_dir.exists());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn mismatch_source_size_is_conflict() {
        let dir = tmpdir("size");
        let src = dir.join("a.log");
        std::fs::write(&src, numbered_lines(50)).unwrap();
        let index = plan_index("a.log", &src, 4096).unwrap();
        let chunks_dir = dir.join("chunks");
        ensure_dir(&chunks_dir).unwrap();
        write_index(&chunks_dir, &index).unwrap();
        std::fs::write(&src, "变短了").unwrap();
        let err = merge(&chunks_dir, &src, &dir.join("out.log")).unwrap_err();
        assert_eq!(err.code, orditex_core::ErrCode::Conflict);
        remove_dir_all_force(&dir);
    }

    /// 合并期间源文件必须可读（源文件只以只读方式打开，绝不加独占锁）。
    #[test]
    fn source_stays_readable_during_merge() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tmpdir("readable");
        let src = dir.join("大日志.log");
        let text = numbered_lines(200_000);
        std::fs::write(&src, text.as_bytes()).unwrap();
        let index = plan_index("大日志.log", &src, DEFAULT_CHUNK_SIZE).unwrap();
        let chunks_dir = dir.join("chunks");
        ensure_dir(&chunks_dir).unwrap();
        write_index(&chunks_dir, &index).unwrap();

        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let reader_path = src.clone();
        let expect_len = text.len();
        let reader = std::thread::spawn(move || {
            let mut rounds = 0u32;
            while !flag.load(Ordering::Relaxed) {
                let bytes = std::fs::read(&reader_path).expect("合并期间源文件必须可读");
                assert_eq!(bytes.len(), expect_len);
                rounds += 1;
            }
            rounds
        });

        let report = merge_and_cleanup(&chunks_dir, &src, &dir.join("out.log")).unwrap();
        done.store(true, Ordering::Relaxed);
        let rounds = reader.join().unwrap();
        assert!(rounds > 0, "读取线程一次都没跑起来，测试无效");
        assert_eq!(report.bytes, text.len() as u64);
        assert_eq!(std::fs::metadata(dir.join("out.log")).unwrap().len(), text.len() as u64);
        remove_dir_all_force(&dir);
    }
    /// 契约验收：200MB 合并 < 300ms。默认 `ignore`，单独跑：
    /// `cargo test -p orditex-store --release -- --ignored merge_200mb`
    #[test]
    #[ignore]
    fn merge_200mb_fast() {
        let dir = tmpdir("big");
        let src = dir.join("big.log");
        let line = "2026-12-10T19:30:12Z 海风很咸，潮水退了，这一行大约一百二十字节。\r\n";
        let target = 200u64 << 20;
        {
            use std::io::Write;
            let mut f = File::create(&src).unwrap();
            let mut written = 0u64;
            let mut i = 0u64;
            while written < target {
                let l = format!("{i:08}{line}");
                f.write_all(l.as_bytes()).unwrap();
                written += l.len() as u64;
                i += 1;
            }
        }
        let index = plan_index("big.log", &src, DEFAULT_CHUNK_SIZE).unwrap();
        let chunks_dir = dir.join("chunks");
        ensure_dir(&chunks_dir).unwrap();
        write_index(&chunks_dir, &index).unwrap();
        let t = Instant::now();
        let report = merge_and_cleanup(&chunks_dir, &src, &dir.join("merged.log")).unwrap();
        let elapsed = t.elapsed();
        println!(
            "200MB 合并：{} 块（脏 {}），{} ms，{} 字节",
            index.chunks.len(),
            report.dirty_blocks,
            elapsed.as_millis(),
            report.bytes
        );
        assert!(elapsed < Duration::from_millis(300), "合并太慢: {:?}", elapsed);
        assert_eq!(std::fs::metadata(dir.join("merged.log")).unwrap().len(), report.bytes);
        remove_dir_all_force(&dir);
    }
}
