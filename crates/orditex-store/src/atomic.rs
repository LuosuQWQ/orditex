//! 原子落盘：`write tmp` → `fsync` → `rename`（契约 03 §6）。
//!
//! 所有写文件的路径（manifest / 正文 / 快照 / 分片合并）都必须经过这里，
//! 禁止 `std::fs::write` 直接覆盖目标文件。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use orditex_core::Result;

use crate::util::{ensure_dir, io_error, is_readonly, readonly_error, temp_sibling};

/// 用 `ReplaceFileW` 把临时文件换成正式文件。
///
/// 为什么不用 `fs::rename`：rename 是**换目录项**，新文件只带着临时文件的元数据
/// （ACL 继承自父目录、备用数据流/EFS 全没了）。`ReplaceFileW` 保留**被替换文件**的
/// 这些属性，同时仍然是原子的（DS-08：EFS 加密、ACL、ADS 都不会因为保存一次就丢）。
#[cfg(windows)]
fn replace_file(dest: &Path, tmp: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *const core::ffi::c_void,
            reserved: *const core::ffi::c_void,
        ) -> i32;
    }
    const REPLACEFILE_IGNORE_MERGE_ERRORS: u32 = 0x0000_0002;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(std::iter::once(0)).collect() };
    let d = wide(dest);
    let t = wide(tmp);
    unsafe {
        ReplaceFileW(
            d.as_ptr(),
            t.as_ptr(),
            core::ptr::null(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            core::ptr::null(),
            core::ptr::null(),
        ) != 0
    }
}

#[cfg(not(windows))]
fn replace_file(_dest: &Path, _tmp: &Path) -> bool {
    false
}

/// 如果是符号链接，返回它指向的真实路径（只解析一层，和 Windows 的写入语义一致：
/// 中间层链接由文件系统在打开时自己跟）。不是链接就原样返回。
fn resolve_symlink(path: &Path) -> std::path::PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(md) if md.file_type().is_symlink() => {
            // `canonicalize` 会给 `\\?\C:\...` 形式；Rust 的 fs 自己能处理，保持原样即可。
            std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    }
}

/// 原子写字节到 `path`。
///
/// 目标只读时立即返回 `PermissionDenied(5)`（不尝试、不静默）。
///
/// **目标是符号链接时，写到它指向的真实文件**（DS-06）。
/// 以前 temp+rename 直接盖在链接上：链接被换成普通文件，
/// 之后对 `alias.md` 的编辑不再影响 `target.md`，链接语义（以及 EFS/ACL/ADS 这类
/// "跟着父目录走"的属性）一并丢掉。
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    // 先解开符号链接：rename 的目标必须是**真实文件**。
    let resolved = resolve_symlink(path);
    let path = resolved.as_path();
    if path.exists() {
        if path.is_dir() {
            return Err(orditex_core::OrditexError::general(format!(
                "目标是目录，无法写入: {}",
                path.display()
            )));
        }
        if is_readonly(path) {
            return Err(readonly_error(path));
        }
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;

    let tmp = temp_sibling(path);
    let result = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.flush()?;
        // 数据 + 元数据都落盘，再 rename。
        f.sync_all()?;
        drop(f);
        // 目标已存在 → 用 ReplaceFileW 保留它的 ACL / ADS / EFS；否则直接 rename。
        if !(path.exists() && replace_file(path, &tmp)) {
            std::fs::rename(&tmp, path)?;
        }
        Ok(())
    })();

    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        // rename 时目标被其它进程短暂占用（OneDrive / 杀毒）时重试一次。
        if e.kind() == std::io::ErrorKind::PermissionDenied && path.exists() && !is_readonly(path) {
            let tmp2 = temp_sibling(path);
            let retry = (|| -> std::io::Result<()> {
                let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp2)?;
                f.write_all(data)?;
                f.sync_all()?;
                drop(f);
                std::fs::rename(&tmp2, path)
            })();
            if retry.is_ok() {
                sync_parent(path);
                return Ok(());
            }
            let _ = std::fs::remove_file(&tmp2);
        }
        return Err(io_error(path, e));
    }
    sync_parent(path);
    Ok(())
}

pub fn write_atomic_str(path: &Path, text: &str) -> Result<()> {
    write_atomic(path, text.as_bytes())
}

/// 追加一行并 `fsync`（WAL 专用：只追加，不改已有行）。
pub fn append_sync(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| io_error(path, e))?;
    f.write_all(bytes).map_err(|e| io_error(path, e))?;
    f.flush().map_err(|e| io_error(path, e))?;
    f.sync_data().map_err(|e| io_error(path, e))?;
    Ok(())
}

/// 删除文件；不存在视为成功。
pub fn remove_file(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_error(path, e)),
    }
}

/// 目录 fsync（unix 上 rename 后需要，Windows 无对应语义）。
#[cfg(unix)]
pub fn sync_parent(path: &Path) {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
}

#[cfg(not(unix))]
pub fn sync_parent(_path: &Path) {}


/// 流式原子写：闭包直接写临时文件，返回后 `fsync` → `rename`。
///
/// 给大文件（分片合并）用，避免整份读进内存。失败时临时文件被删除。
pub fn write_atomic_stream<F>(path: &Path, f: F) -> Result<()>
where
    F: FnOnce(&mut std::fs::File) -> std::io::Result<()>,
{
    if path.exists() {
        if path.is_dir() {
            return Err(orditex_core::OrditexError::general(format!(
                "目标是目录，无法写入: {}",
                path.display()
            )));
        }
        if is_readonly(path) {
            return Err(readonly_error(path));
        }
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    ensure_dir(parent)?;

    let tmp = temp_sibling(path);
    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f(&mut file)?;
        file.flush()?;
        file.sync_all()
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_error(path, e));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_error(path, e));
    }
    sync_parent(path);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("atomic-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn overwrites_via_rename_and_leaves_no_tmp() {
        let dir = tmpdir("overwrite");
        let p = dir.join("a.txt");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_target_is_permission_denied() {
        let dir = tmpdir("readonly");
        let p = dir.join("ro.txt");
        std::fs::write(&p, b"x").unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&p, perms.clone()).unwrap();
        let err = write_atomic(&p, b"y").unwrap_err();
        assert_eq!(err.code, orditex_core::ErrCode::PermissionDenied);
        perms.set_readonly(false);
        std::fs::set_permissions(&p, perms).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
