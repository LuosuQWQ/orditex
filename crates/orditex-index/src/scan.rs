//! 磁盘扫描：找出工程里该进索引的正文文件，并把它们读成 UTF-8 文本。
//!
//! 复用 `orditex-store`：目录跳过规则（[`orditex_store::project::SKIP_DIRS`]）、
//! 编码探测（GBK / UTF-16 / BOM，见 `S13`）、OneDrive 冲突副本识别（`S14`）。

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use orditex_store::encoding;
use orditex_store::onedrive;
use orditex_store::project::SKIP_DIRS;
use walkdir::WalkDir;

/// 默认进索引的正文扩展名。
pub const DEFAULT_EXTS: &[&str] = &["md", "markdown", "txt"];

/// 磁盘上一篇候选文档（还没读内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskDoc {
    /// 工程相对路径，`/` 分隔。
    pub rel: String,
    pub path: PathBuf,
    pub size: u64,
    /// 修改时间（毫秒，UTC）。毫秒而不是秒，避免「同一秒内改完」漏检。
    pub mtime_ms: i64,
}

fn ext_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// 是否是要进索引的正文文件。
pub fn is_doc_file(path: &Path, exts: &[String]) -> bool {
    let ext = ext_of(path);
    !ext.is_empty() && exts.iter().any(|e| e == &ext)
}

pub fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 扫描结果：候选文档 + 被跳过的个数与原因统计。
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    pub docs: Vec<DiskDoc>,
    /// OneDrive 冲突副本（`xxx (1).md`）——不进索引，避免同一篇内容出现两次。
    pub conflicts: usize,
}

/// 遍历工程根，收集所有正文文件（跳过 `.orditex/`、隐藏目录、工具目录）。
pub fn walk_docs(root: &Path, exts: &[String]) -> ScanResult {
    let mut out = ScanResult::default();
    let walker = WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().is_dir() {
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                return false;
            }
        } else if name.starts_with('.') {
            return false;
        }
        true
    });
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if !is_doc_file(path, exts) {
            continue;
        }
        let Ok(md) = entry.metadata() else { continue };
        let rel = match path.strip_prefix(root) {
            Ok(r) => orditex_store::util::normalize_rel(&r.to_string_lossy()),
            Err(_) => continue,
        };
        if rel.is_empty() {
            continue;
        }
        if onedrive::is_conflict(&rel) {
            out.conflicts += 1;
            continue;
        }
        out.docs.push(DiskDoc { rel, path: path.to_path_buf(), size: md.len(), mtime_ms: mtime_ms(&md) });
    }
    out.docs.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// 读一篇正文：超限 / 二进制 / 读不出来 → `None`（计入 skipped，不挡整个扫描）。
///
/// 编码：UTF-8 走 `std` 的直接校验（零额外复制），其余交给 `orditex-store` 的探测
/// （BOM / UTF-16 / GBK）。索引只存 UTF-8 一种形态，搜索不必关心原文件编码。
pub fn read_text(path: &Path, max_bytes: u64) -> Option<(String, u64)> {
    let md = std::fs::metadata(path).ok()?;
    read_text_sized(path, md.len(), max_bytes)
}

/// 同上，但文件大小已经由目录遍历拿到（省掉一次 stat：10 万篇能省掉一半的读盘时间）。
pub fn read_text_sized(path: &Path, size: u64, max_bytes: u64) -> Option<(String, u64)> {
    if size > max_bytes {
        return None;
    }
    let bytes = read_bytes_prealloc(path, size as usize)?;
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return None; // 二进制（pdf/docx 之类混进来的）
    }
    Some((decode_bytes(bytes), size))
}

fn read_bytes_prealloc(path: &Path, size: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::io::Seek;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf: Vec<u8> = Vec::with_capacity(size.max(64));
    if size > 0 {
        // 大小已知 → 一次 read_exact，省掉一次 EOF 探测的 read 系统调用
        buf.resize(size, 0);
        if f.read_exact(&mut buf).is_err() {
            // 读的过程中文件变长了/短了：退回整篇读
            buf.clear();
            f.seek(std::io::SeekFrom::Start(0)).ok()?;
            f.read_to_end(&mut buf).ok()?;
        }
    } else {
        f.read_to_end(&mut buf).ok()?;
    }
    Some(buf)
}

/// 字节 → UTF-8 文本（能零拷贝就零拷贝）。
fn decode_bytes(bytes: Vec<u8>) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        if std::str::from_utf8(&bytes[3..]).is_ok() {
            let mut s = String::from_utf8(bytes).expect("已校验");
            s.drain(..3);
            return s;
        }
        return encoding::decode(&bytes).text;
    }
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => encoding::decode(e.as_bytes()).text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../work/index-test")
            .join(name);
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn walks_docs_and_skips_noise() {
        let root = tmp("scan-basic");
        fs::create_dir_all(root.join("第一卷")).unwrap();
        fs::create_dir_all(root.join(".orditex")).unwrap();
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("第一卷/第一章.md"), "正文").unwrap();
        fs::write(root.join("笔记.txt"), "笔记").unwrap();
        fs::write(root.join("封面.png"), b"\x89PNG").unwrap();
        fs::write(root.join(".orditex/project.json"), "{}").unwrap();
        fs::write(root.join("第一卷/第一章 (1).md"), "冲突副本").unwrap();

        let exts: Vec<String> = DEFAULT_EXTS.iter().map(|s| s.to_string()).collect();
        let scan = walk_docs(&root, &exts);
        let mut rels: Vec<&str> = scan.docs.iter().map(|d| d.rel.as_str()).collect();
        rels.sort();
        assert_eq!(rels, vec!["笔记.txt", "第一卷/第一章.md"]);
        assert_eq!(scan.conflicts, 1);
    }

    #[test]
    fn decodes_gbk() {
        let root = tmp("scan-gbk");
        // GBK 编码的「中文」
        fs::write(root.join("gbk.md"), [0xD6, 0xD0, 0xCE, 0xC4]).unwrap();
        let (text, _) = read_text(&root.join("gbk.md"), 1 << 20).unwrap();
        assert_eq!(text, "中文");
    }

    #[test]
    fn skips_oversize_and_binary() {
        let root = tmp("scan-skip");
        fs::write(root.join("big.md"), vec![b'a'; 4096]).unwrap();
        fs::write(root.join("bin.md"), [0u8, 1, 2, 3]).unwrap();
        assert!(read_text(&root.join("big.md"), 1024).is_none());
        assert!(read_text(&root.join("bin.md"), 1 << 20).is_none());
    }
}



