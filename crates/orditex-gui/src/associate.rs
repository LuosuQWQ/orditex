//! 内建 HKCU 文件关联安装/卸载（不依赖外置 ps1）。纯计划 `install_entries` 可无注册表测试；FFI 仅 `install/uninstall` 调 advapi32。
use std::path::{Path, PathBuf};

pub const PROG_ID: &str = "Orditex.md";
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegData { Sz(String) }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegEntry { pub key: String, pub value: Option<String>, pub data: RegData }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssocAction { Install, Uninstall }
pub fn parse_action(args: &[String]) -> Option<AssocAction> {
    match args.first().map(|s| s.as_str()) {
        Some("--install") | Some("--register") => Some(AssocAction::Install),
        Some("--uninstall") | Some("--unregister") => Some(AssocAction::Uninstall),
        _ => None,
    }
}
fn command_line(exe: &str) -> String { format!("\"{exe}\" \"%1\"") }
/// 与旧 install.ps1 等价的 HKCU\Software\Classes 注册表写入清单（含 .md/.markdown OpenWithProgids、Applications\orditex.exe SupportedTypes、DefaultIcon）。
pub fn install_entries(exe: &Path) -> Vec<RegEntry> {
    let e = exe.to_string_lossy().to_string();
    let command = command_line(&e);
    let mut v = vec![
        RegEntry { key: PROG_ID.into(), value: None, data: RegData::Sz("Markdown 文档".into()) },
        RegEntry { key: format!("{PROG_ID}\\DefaultIcon"), value: None, data: RegData::Sz(format!("{e},0")) },
        RegEntry { key: format!("{PROG_ID}\\shell\\open\\command"), value: None, data: RegData::Sz(command.clone()) },
    ];
    for ext in [".md", ".markdown"] { v.push(RegEntry { key: format!("{ext}\\OpenWithProgids"), value: Some(PROG_ID.into()), data: RegData::Sz(String::new()) }); }
    v.push(RegEntry { key: "Applications\\orditex.exe\\shell\\open\\command".into(), value: None, data: RegData::Sz(command) });
    for ext in [".md", ".markdown", ".txt"] { v.push(RegEntry { key: "Applications\\orditex.exe\\SupportedTypes".into(), value: Some(ext.into()), data: RegData::Sz(String::new()) }); }
    v
}
pub fn uninstall_keys() -> [&'static str; 2] { [PROG_ID, "Applications\\orditex.exe"] }
pub fn uninstall_values() -> [(&'static str, &'static str); 2] { [(".md\\OpenWithProgids", PROG_ID), (".markdown\\OpenWithProgids", PROG_ID)] }

#[cfg(windows)]
mod native {
    use super::*;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(hkey: isize, subkey: *const u16, reserved: u32, class: *const u16, options: u32, sam: u32, sa: *const core::ffi::c_void, out: *mut isize, disp: *mut u32) -> i32;
        fn RegSetValueExW(hkey: isize, name: *const u16, reserved: u32, typ: u32, data: *const u8, len: u32) -> i32;
        fn RegOpenKeyExW(hkey: isize, subkey: *const u16, options: u32, sam: u32, out: *mut isize) -> i32;
        fn RegDeleteValueW(hkey: isize, name: *const u16) -> i32;
        fn RegDeleteTreeW(hkey: isize, subkey: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    const HKCU: isize = 0x8000_0001_u32 as i32 as isize;
    const KEY_ALL_ACCESS_WOW: u32 = 0xF003F;
    const REG_SZ: u32 = 1;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
    const CLASSES: &str = "Software\\Classes\\";
    fn create(key: &str) -> Result<isize, i32> {
        let sub = wide(&format!("{CLASSES}{key}")); let mut h: isize = 0;
        let rc = unsafe { RegCreateKeyExW(HKCU, sub.as_ptr(), 0, std::ptr::null(), 0, KEY_ALL_ACCESS_WOW, std::ptr::null(), &mut h, std::ptr::null_mut()) };
        if rc == 0 { Ok(h) } else { Err(rc) }
    }
    pub fn install_real(exe: &Path) -> Result<(), String> {
        for e in install_entries(exe) {
            let h = create(&e.key).map_err(|rc| format!("RegCreateKeyExW {}: {rc}", e.key))?;
            let RegData::Sz(s) = &e.data; let w = wide(s); let n = e.value.as_ref().map(|v| wide(v)); let nr = n.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
            let rc = unsafe { RegSetValueExW(h, nr, 0, REG_SZ, w.as_ptr() as *const u8, (w.len() * 2) as u32) };
            unsafe { RegCloseKey(h); }
            if rc != 0 { return Err(format!("RegSetValueExW {}: {rc}", e.key)); }
        }
        Ok(())
    }
    pub fn uninstall_real() -> Result<(), String> {
        for key in uninstall_keys() {
            let sub = wide(&format!("{CLASSES}{key}"));
            let rc = unsafe { RegDeleteTreeW(HKCU, sub.as_ptr()) };
            if rc != 0 && rc != ERROR_FILE_NOT_FOUND { return Err(format!("RegDeleteTreeW {key}: {rc}")); }
        }
        for (key, value) in uninstall_values() {
            let sub = wide(&format!("{CLASSES}{key}")); let mut h: isize = 0;
            let rc = unsafe { RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_ALL_ACCESS_WOW, &mut h) };
            if rc == ERROR_FILE_NOT_FOUND { continue; }
            if rc != 0 { return Err(format!("RegOpenKeyExW {key}: {rc}")); }
            let v = wide(value); let drc = unsafe { RegDeleteValueW(h, v.as_ptr()) }; unsafe { RegCloseKey(h); }
            if drc != 0 && drc != ERROR_FILE_NOT_FOUND { return Err(format!("RegDeleteValueW {key}\\{value}: {drc}")); }
        }
        Ok(())
    }
}
pub fn current_exe() -> Result<PathBuf, String> { std::env::current_exe().map_err(|e| format!("current_exe: {e}")) }
#[cfg(windows)]
pub fn install(exe: &Path) -> Result<(), String> { native::install_real(exe) }
#[cfg(windows)]
pub fn uninstall() -> Result<(), String> { native::uninstall_real() }
#[cfg(not(windows))]
pub fn install(_exe: &Path) -> Result<(), String> { Err("Windows only".into()) }
#[cfg(not(windows))]
pub fn uninstall() -> Result<(), String> { Err("Windows only".into()) }
/// main 在单实例/eframe 前调用：命中内建安装/卸载 flag 则执行并返回进程退出码；否则 None 继续 GUI。
pub fn dispatch_args(args: &[String]) -> Option<i32> {
    match parse_action(args) {
        Some(AssocAction::Install) => Some(match current_exe().and_then(|e| install(&e)) { Ok(()) => 0, Err(_) => 1 }),
        Some(AssocAction::Uninstall) => Some(match uninstall() { Ok(()) => 0, Err(_) => 1 }),
        None => None,
    }
}
