//! 文件模式（非工程）的「移到回收站」：只调用操作系统回收站，不永久删除；平台隔离，测试可注入后端。
//! Windows: shell32!SHFileOperationW(FO_DELETE + FOF_ALLOWUNDO)，取消/失败时原文件保持不动。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Backend = fn(&Path) -> Result<(), String>;
static TEST_BACKEND: Mutex<Option<Backend>> = Mutex::new(None);

/// 无头/真机测试注入：Some(fake) 后 recycle_path 走 fake；None 恢复真实平台实现。
pub fn set_test_recycler(fake: Option<Backend>) {
    *TEST_BACKEND.lock().unwrap_or_else(|e| e.into_inner()) = fake;
}

/// 把一个文件或目录移入系统回收站（仅回收站，不永久删）。
pub fn recycle_path(path: &Path) -> Result<(), String> {
    let path = std::fs::canonicalize(path).map_err(|e| format!("找不到要移入回收站的项目：{e}"))?;
    recycle_canonical(&path)
}

fn recycle_canonical(path: &Path) -> Result<(), String> {
    if let Some(fake) = *TEST_BACKEND.lock().unwrap_or_else(|e| e.into_inner()) {
        return fake(path);
    }
    platform_recycle(path)
}

#[cfg(windows)]
fn platform_recycle(path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: *mut c_void,
        w_func: u32,
        p_from: *const u16,
        p_to: *mut u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut c_void,
        lpsz_progress_title: *const u16,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(lpfileop: *mut ShFileOpStructW) -> i32;
    }
    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOERRORUI: u16 = 0x0400;
    // std::fs::canonicalize 在 Windows 给的是 verbatim 前缀 \\?\D:\...；SHFileOperationW 不认它（0x7C），
    // 去掉前缀还原成普通绝对路径。pFrom 需要双 NUL 结尾；只用 FOF_ALLOWUNDO 走回收站，不加永久删除 fallback。
    let raw = path.to_string_lossy();
    let shell_path: std::path::PathBuf = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        std::path::PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        std::path::PathBuf::from(rest)
    } else {
        path.to_path_buf()
    };
    let mut wide: Vec<u16> = shell_path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err("路径含非法字符".into());
    }
    wide.push(0);
    wide.push(0);
    let mut op = ShFileOpStructW {
        hwnd: std::ptr::null_mut(),
        w_func: FO_DELETE,
        p_from: wide.as_ptr(),
        p_to: std::ptr::null_mut(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && op.f_any_operations_aborted == 0 {
        Ok(())
    } else if op.f_any_operations_aborted != 0 {
        Err("已取消移到回收站".into())
    } else {
        Err(format!("Windows 回收站操作失败（代码 0x{:X}）", rc as u32))
    }
}

#[cfg(not(windows))]
fn platform_recycle(_path: &Path) -> Result<(), String> {
    Err("当前平台不支持系统回收站，未删除任何文件".into())
}

/// 测试用路径辅助：后端记录到的规范路径。
pub fn normalize_recorded(path: &Path) -> PathBuf { std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) }