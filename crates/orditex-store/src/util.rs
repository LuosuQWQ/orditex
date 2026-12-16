//! 小工具：路径规范化、错误映射、内容哈希、字数统计、只读检测。

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_core::{ErrCode, OrditexError, Result};

/// 稳定的内容哈希（FNV-1a 64）。跨进程 / 跨版本稳定，用于 `SnapshotMeta.hash`。
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 增量 FNV-1a 64（流式哈希大文件用）。
pub fn fnv1a64_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF |
        0x3040..=0x30FF | 0xAC00..=0xD7AF | 0x20000..=0x2FA1F)
}

/// 字数：CJK 字符按字计，拉丁字母/数字连续串按词计（与常见编辑器口径一致）。
pub fn count_words(text: &str) -> u32 {
    let mut words: u32 = 0;
    let mut in_word = false;
    for c in text.chars() {
        if is_cjk(c) {
            words = words.saturating_add(1);
            in_word = false;
        } else if c.is_alphanumeric() {
            if !in_word {
                words = words.saturating_add(1);
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    words
}

/// 相对工程根的路径统一为 `/` 分隔、无前导 `./` 或 `/`、无空段。
pub fn normalize_rel(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    let parts: Vec<&str> = s.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    parts.join("/")
}

/// 把相对路径安全地拼到工程根下：拒绝绝对路径与 `..` / `:` 组件。
pub fn join_rel(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = normalize_rel(rel);
    if rel.is_empty() {
        return Err(OrditexError::general("路径为空"));
    }
    if Path::new(&rel).is_absolute() {
        return Err(OrditexError::general(format!("拒绝绝对路径: {rel}")));
    }
    for comp in Path::new(&rel).components() {
        match comp {
            Component::Normal(c) => {
                let c = c.to_string_lossy();
                if c.contains(':') {
                    return Err(OrditexError::general(format!("非法路径组件 {c:?}: {rel}")));
                }
            }
            Component::CurDir => {}
            _ => return Err(OrditexError::general(format!("路径越界: {rel}"))),
        }
    }
    Ok(root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

pub fn exists(path: &Path) -> bool {
    path.exists()
}

pub fn is_readonly(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.permissions().readonly()).unwrap_or(false)
}

/// 只读文件统一返回 `PermissionDenied(5)`，绝不静默失败。
pub fn readonly_error(path: &Path) -> OrditexError {
    OrditexError::new(
        ErrCode::PermissionDenied,
        format!("文件只读，拒绝写入: {}", path.display()),
    )
}

/// `std::io::Error` → 契约错误码。
///
/// Windows 的 `ERROR_SHARING_VIOLATION(32)` / `ERROR_LOCK_VIOLATION(33)` 也算「被别人占着」，
/// 归 4 `locked`（机器人靠它决定「等一会儿重试」）；权限 → 5；找不到 → 3；其余 1（LB-05）。
pub fn io_error_code(err: &std::io::Error) -> ErrCode {
    if matches!(err.raw_os_error(), Some(32) | Some(33)) {
        return ErrCode::Locked;
    }
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => ErrCode::PermissionDenied,
        std::io::ErrorKind::NotFound => ErrCode::NotFound,
        _ => ErrCode::General,
    }
}

pub fn io_error(path: &Path, err: std::io::Error) -> OrditexError {
    let msg = format!("{}: {err}", path.display());
    let code = io_error_code(&err);
    if code == ErrCode::Locked {
        return OrditexError::locked(format!("{msg}（文件正被别的程序独占）"));
    }
    OrditexError::new(code, msg)
}

pub fn ensure_dir(dir: &Path) -> Result<()> {
    match std::fs::create_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) => {
            // 找第一个「存在、但不是目录」的祖先：那才是建不出目录的真正原因。
            // 只抛 os error 183 的话，用户看到的是**目标**路径，根本定位不到占位的那个文件（DS-14）。
            let mut cur = Some(dir);
            while let Some(p) = cur {
                if p.exists() && !p.is_dir() {
                    return Err(OrditexError::general(format!(
                        "{} 不是目录（被同名文件占着）；删掉这个文件再重试",
                        p.display()
                    )));
                }
                cur = p.parent();
            }
            Err(io_error(dir, e))
        }
    }
}

pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| io_error(path, e))
}

pub fn read_text(path: &Path) -> Result<String> {
    let bytes = read_bytes(path)?;
    String::from_utf8(bytes).map_err(|e| {
        OrditexError::general(format!("{} 不是 UTF-8: {e}", path.display()))
    })
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 与目标同目录的临时文件名（保证 rename 在同一卷上是原子的）。
pub fn temp_sibling(path: &Path) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let tmp = format!(".{name}.{}.{}.tmp", std::process::id(), n);
    path.with_file_name(tmp)
}

/// 把只读权限去掉（清理测试目录用）。
pub fn clear_readonly(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// 递归删除目录，跳过只读阻碍（只给测试清理用）。
pub fn remove_dir_all_force(path: &Path) {
    if !path.exists() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            clear_readonly(&p);
            if p.is_dir() {
                remove_dir_all_force(&p);
            } else {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    clear_readonly(path);
    let _ = std::fs::remove_dir_all(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_paths() {
        assert_eq!(normalize_rel(r".\第一卷\第一章.md"), "第一卷/第一章.md");
        assert_eq!(normalize_rel("/a//b/./c.md"), "a/b/c.md");
        assert_eq!(normalize_rel("a\\b"), "a/b");
    }

    #[test]
    fn rejects_escape_paths() {
        let root = Path::new("D:/proj");
        assert!(join_rel(root, "../evil.md").is_err());
        assert!(join_rel(root, "C:/evil.md").is_err());
        assert_eq!(join_rel(root, "卷/一章.md").unwrap(), root.join("卷").join("一章.md"));
    }

    #[test]
    fn counts_words() {
        // 你好/世界 4 个 CJK 字 + hello + world + 42 = 7\n        assert_eq!(count_words("你好，世界！ hello world 42"), 7);
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("第一章"), 3);
    }

    #[test]
    fn fnv_is_stable() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_ne!(fnv1a64(b"a"), fnv1a64(b"b"));
    }
}
