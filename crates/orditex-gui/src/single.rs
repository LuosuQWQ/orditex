//! G5 单实例：第二次启动不再开新窗口，而是把已有窗口提到前台。
//!
//! 做法是**命名互斥量**：`Local\orditex-single-instance` 这个名字在同一登录会话里唯一，
//! 第一个进程创建成功后把句柄一直握到 main 结束（`Guard`），
//! 第二个进程 `CreateMutexW` 会拿到 `ERROR_ALREADY_EXISTS`，于是去把老窗口捞上来。
//!
//! 为什么用 `Local\` 前缀而不是全局：远程桌面/多用户登录时各会话有各自的 `Local\` 命名空间，
//! 甲开着一个 orditex，不该把乙（另一个会话）的窗口提到自己面前。
//!
//! NAT-M02（2026-12-16）：转发不再是"调过 send_open 就当成功"。
//! - 每个文件都核对真实投递结果；任何一个没被接收方确认，就**回退为正常启动**由本进程打开文件；
//! - 路径以宽字符（`OsStr::encode_wide`）走全程，不做 lossy；canonicalize 的 `\\?\` 只对盘符路径剥离，
//!   `\\?\UNC\` 正确还原成 `\\server\share\...`，`\\?\Volume{...}` / `\\?\GLOBALROOT` 原样保留；
//! - 目标先看公告牌（hwnd+PID+进程启动时间+映像校验），回退按标题也只认本产品映像的窗口；
//! - 发送是有界 `SendMessageTimeoutW`；超时/拒收/假目标都不会被当作成功。
#![allow(non_snake_case)]

use core::ffi::c_void;
use core::ptr;
use std::ffi::{OsStr, OsString};

#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};

/// 互斥量名。带 `Local\` 见文件头说明；改了就等于放开两个实例同时跑。
pub const MUTEX_NAME: &str = "Local\\orditex-single-instance";
/// 窗口标题必须与 main.rs 里 `ViewportBuilder::with_title` 一致，否则找不到老窗口。
pub const WINDOW_TITLE: &str = "Orditex";

const ERROR_ALREADY_EXISTS: u32 = 183;
const SW_RESTORE: i32 = 9;

/// 老进程可能刚建好互斥量、窗口还没出来，等一小会儿（15 × 60ms ≈ 0.9s）比立刻放弃有用。
const REVEAL_TRIES: usize = 15;
const REVEAL_INTERVAL_MS: u64 = 60;
/// 已确认目标后，接收方可能刚建窗还没把钩子装好：短时间内重试有界的投递。
const FORWARD_ATTEMPTS: usize = 12;
const FORWARD_RETRY_MS: u64 = 60;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attrs: *const c_void, owner: i32, name: *const u16) -> isize;
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
    fn CloseHandle(handle: isize) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn BringWindowToTop(hwnd: isize) -> i32;
}

/// 互斥量的持有者。**必须活到进程结束**：提前 drop 等于自己把锁交了，
/// 那之后再来一个进程就会以为"没有实例"，于是开出第二个窗口。
pub struct Guard {
    handle: isize,
}

impl Guard {
    pub fn raw(&self) -> isize {
        self.handle
    }

    /// 句柄为 0 表示当时根本没能创建互斥量（见 `try_acquire` 的降级说明）。
    pub fn is_degraded(&self) -> bool {
        self.handle == 0
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.handle != 0 {
            // 不用检查返回值：进程正在退出时少关一个句柄，OS 也会收回去。
            unsafe { CloseHandle(self.handle) };
        }
    }
}

/// 抢占单实例名额：拿到 `Some(Guard)` 说明本进程是唯一的那个。
///
/// 返回 `None` 表示同名互斥量已存在（已有实例在跑）。
pub fn try_acquire(name: &str) -> Option<Guard> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        // CreateMutexW 在"新建成功"时并不保证清掉 last error，必须自己先归零；
        // 否则可能读到上一个 API 留下的 183，把第一次启动误判成"已有实例"。
        SetLastError(0);
        let handle = CreateMutexW(ptr::null(), 0, wide.as_ptr());
        if handle == 0 {
            // 极端情况（权限、桌面隔离）连互斥量都建不出来：
            // 降级成"无锁运行"——宁可让用户开出两个窗口，也不该让他一个都开不出来。
            return Some(Guard { handle: 0 });
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // 这个新句柄只是"又打开了一次已有的互斥量"，必须自己关掉，
            // 否则会把引用计数抬上去，第一个进程退出后名字也不会消失。
            CloseHandle(handle);
            return None;
        }
        Some(Guard { handle })
    }
}

/// 判断"允许开多个实例"的纯逻辑版本，参数由调用方给，便于单测。
///
/// 三条免单实例的入口：
/// 1. 命令行 `--allow-multi`（手工验证用）；
/// 2. 环境变量 `ORDITEX_ALLOW_MULTI`（非空且不是 `0`）；
/// 3. 环境变量 `EFRAME_SCREENSHOT_TO` **存在**——这条最要紧，理由见下。
///
/// 为什么截图模式必须自动退化成多实例：`scripts\shot.ps1` 和 CI 会连着起好几次 exe
/// 去取不同画面（`--render=hidden|line|all`）。如果单实例逻辑在第二次启动时静默 `exit(0)`，
/// 截图文件根本不会生成，而 CI 看到的只是"截图缺失/全空白"——这种失败现象
/// 和"单实例"几乎联系不起来，会浪费掉大量排查时间。所以宁可在截图模式下放开多实例。
pub fn allow_multi_from(args: &[String], env: impl Fn(&str) -> Option<String>) -> bool {
    if args.iter().any(|a| a == "--allow-multi") {
        return true;
    }
    if env("ORDITEX_ALLOW_MULTI").is_some_and(|v| !v.is_empty() && v != "0") {
        return true;
    }
    // 只要求"存在"而不看值：这是 eframe 的内部开关，值是一帧的落盘路径。
    env("EFRAME_SCREENSHOT_TO").is_some_and(|v| !v.is_empty())
}

/// 本次启动是否该跳过单实例逻辑。
pub fn allow_multi() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    allow_multi_from(&args, |k| std::env::var(k).ok())
}

// ============================================================ NAT-M02：路径宽字符规范化

fn ascii_prefix_ci(units: &[u16], prefix: &[u8]) -> bool {
    units.len() >= prefix.len()
        && units.iter().zip(prefix.iter()).all(|(&u, &p)| {
            u <= 0x7F && (u as u8).eq_ignore_ascii_case(&p)
        })
}

/// 规范化 `canonicalize` 给出的 verbatim（`\\?\`）路径，全程 UTF-16，不截断、不 lossy：
/// - `\\?\C:\dir\a.md` → `C:\dir\a.md`（普通 Win32 盘符路径，标题/状态显示正常）；
/// - `\\?\UNC\server\share\dir\a.md` → `\\server\share\dir\a.md`（旧代码误剥成 `UNC\server...`）；
/// - `\\?\Volume{GUID}\dir\a.md`、`\\?\GLOBALROOT\...` 等设备路径**保留 verbatim 前缀**（剥掉就失效）；
/// - 非 verbatim 路径原样返回。
pub fn normalize_verbatim_wide(units: &[u16]) -> Vec<u16> {
    const VERBATIM: &[u8] = b"\\\\?\\";
    const VERBATIM_UNC: &[u8] = b"\\\\?\\UNC\\";
    if ascii_prefix_ci(units, VERBATIM_UNC) {
        // "\\?\UNC\" 8 个单元 → 换成 "\\" 2 个单元，后面 server\share\... 原样保留。
        let mut out = Vec::with_capacity(units.len() - VERBATIM_UNC.len() + 2);
        out.push(b'\\' as u16);
        out.push(b'\\' as u16);
        out.extend_from_slice(&units[VERBATIM_UNC.len()..]);
        return out;
    }
    if ascii_prefix_ci(units, VERBATIM) && units.len() >= VERBATIM.len() + 3 {
        let rest = &units[VERBATIM.len()..];
        let drive = rest[0] <= 0x7F && (rest[0] as u8).is_ascii_alphabetic()
            && rest[1] == b':' as u16
            && (rest[2] == b'\\' as u16 || rest[2] == b'/' as u16);
        if drive {
            return rest.to_vec();
        }
    }
    units.to_vec()
}

pub fn normalize_verbatim_os(path: &OsStr) -> OsString {
    let units: Vec<u16> = path.encode_wide().collect();
    let norm = normalize_verbatim_wide(&units);
    OsString::from_wide(&norm)
}

/// 把一个命令行文件参数变成交给接收方的宽字符绝对路径。
///
/// 能 canonicalize 就 canonicalize（得到唯一绝对路径，避免第二实例 cwd 不同开错文件），
/// 只规范化显示/兼容用的 verbatim 前缀；规范化失败（例如目标暂时不存在）退回到
/// 「绝对路径/原样」的宽字符，不发 lossy 字符串、不截断。
pub fn forward_path_wide(arg: &OsStr) -> Vec<u16> {
    let chosen: OsString = match std::fs::canonicalize(arg) {
        Ok(p) => normalize_verbatim_os(p.as_os_str()),
        Err(_) => {
            let made = if std::path::Path::new(arg).is_absolute() {
                arg.to_os_string()
            } else {
                match std::env::current_dir() {
                    Ok(d) => d.join(arg).into_os_string(),
                    Err(_) => arg.to_os_string(),
                }
            };
            let wide: Vec<u16> = made.encode_wide().collect();
            OsString::from_wide(&normalize_verbatim_wide(&wide))
        }
    };
    chosen.encode_wide().collect()
}

// ============================================================ 目标寻找 / 前台

/// 等一个"能收转发"的窗口：先看公告牌（已绑定 PID/启动时间/映像），再退到按标题后缀找
/// **本产品映像进程**的可见窗口，最多等约 3 秒。
///
/// 为什么要等：老进程冷启动要几百毫秒，第二次启动在 +150ms 时它的窗口还没建出来。
/// 以前这里只找一次，找不到就 `send_open(0, …)`（静默失败）+ `exit(0)` —— 文件直接丢了（DS-05）。
fn wait_for_forward_target(title: &str) -> isize {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3000);
    loop {
        let hwnd = crate::ipc::published_hwnd();
        if hwnd != 0 {
            return hwnd;
        }
        // 回退只认本产品映像进程的窗口：别人的标题后缀恰好叫 orditex 也不投。
        let found = crate::ipc::find_product_window(title, false);
        if found != 0 {
            return found;
        }
        if std::time::Instant::now() >= deadline {
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
}

/// 把已有实例的窗口提到前台。找到并处理了返回 true，找不到返回 false。
///
/// 注意：**找不到窗口不是"可以再开一个"的理由**，调用方照样要退出——
/// 老进程可能正在启动，或者窗口标题变了，无论哪种都不该变成两个实例。
pub fn reveal_existing(title: &str) -> bool {
    let mut hwnd = 0;
    for i in 0..REVEAL_TRIES {
        // 先精确标题（未命名文档时标题就是 `orditex`），再退到"标题以 orditex 结尾"
        // （打开文件后标题是 `chapter-01.md — orditex`）。两条都只认本产品映像的可见窗口。
        hwnd = crate::ipc::find_product_window(title, true);
        if hwnd == 0 {
            hwnd = crate::ipc::find_product_window(title, false);
        }
        if hwnd != 0 {
            break;
        }
        if i + 1 < REVEAL_TRIES {
            std::thread::sleep(std::time::Duration::from_millis(REVEAL_INTERVAL_MS));
        }
    }
    if hwnd == 0 {
        return false;
    }
    unsafe {
        // 只有最小化时才需要还原；正常显示时再 ShowWindow 会把"最大化"状态弄丢。
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        // 前台资格是系统给的：被别的进程占着时 SetForegroundWindow 会失败，
        // 那就退一步把窗口顶到 Z 序最上——至少用户能看见它。
        if SetForegroundWindow(hwnd) == 0 {
            BringWindowToTop(hwnd);
        }
    }
    true
}

/// 向一个已确认目标投递单个文件。只有接收方窗口过程明确收下（返回非 0）才算成功。
///
/// 重试策略：仅对"目标此刻拒收/钩子尚未装好"（`Rejected`）在短窗口内重试；
/// `TimedOut` 说明接收线程可能卡死，立刻放弃由调用方回退；路径非法/假目标永不重试。
fn forward_wide_to(hwnd: isize, wide: &[u16]) -> bool {
    for attempt in 0..FORWARD_ATTEMPTS {
        match crate::ipc::send_open_wide(hwnd, wide, crate::ipc::SEND_TIMEOUT_MS) {
            crate::ipc::SendOutcome::Delivered => return true,
            crate::ipc::SendOutcome::Rejected if attempt + 1 < FORWARD_ATTEMPTS => {
                std::thread::sleep(std::time::Duration::from_millis(FORWARD_RETRY_MS));
            }
            _ => return false,
        }
    }
    false
}

/// 把一批命令行文件转给已有实例，返回**确认送达的个数**。任何一个没送达，调用方必须回退。
fn forward_files(hwnd: isize, files: &[OsString]) -> usize {
    if hwnd == 0 {
        return 0;
    }
    let mut delivered = 0usize;
    for f in files {
        let wide = forward_path_wide(f.as_os_str());
        if forward_wide_to(hwnd, &wide) {
            delivered += 1;
        }
    }
    delivered
}

/// 转发计划的最终决定（纯逻辑，便于无头测试）。
/// 只有"所有文件都被接收方确认"才允许转发后退出；否则必须本地正常启动。
pub fn should_exit_after_forward(has_files: bool, total_files: usize, delivered: usize) -> bool {
    if has_files {
        total_files > 0 && delivered == total_files
    } else {
        true // 没带文件：只负责把老窗口提上来，没有可丢的活儿
    }
}

/// main 里唯一要写的一行。
///
/// - `Some(Guard)`：本进程是唯一实例（或转发失败回退）接着启动；Guard 要留到 main 结束。
/// - `None`：开了免单实例开关（照常启动，不持有锁）。
///
/// 转发全成功时把老窗口提到前台并 `exit(0)`。**任何文件未被确认送达**（没窗口、目标是假窗口、
/// 拒绝、超时、路径非法）都不退出：返回 `Some(Guard { handle: 0 })` 让本进程正常启动，
/// 用命令行原参数把文件开出来。极端情况下已送达的文件可能被两边各开一次（at-least-once），
/// 但绝不会像旧实现那样 exit(0) 静默丢文件。
pub fn single_instance_or_exit(title: &str) -> Option<Guard> {
    if allow_multi() {
        return None;
    }
    match try_acquire(MUTEX_NAME) {
        Some(guard) => Some(guard),
        None => {
            // 用 args_os：非 Unicode / 未配对代理项的路径也原样保留，不经过 String lossy。
            let files: Vec<OsString> = std::env::args_os()
                .skip(1)
                .filter(|a| !a.to_string_lossy().starts_with("--"))
                .collect();
            let has_files = !files.is_empty();
            let hwnd = wait_for_forward_target(title);
            let delivered = if has_files { forward_files(hwnd, &files) } else { 0 };
            if has_files && !should_exit_after_forward(true, files.len(), delivered) {
                // 回退：本进程继续正常启动，main 之后照常解析自己的命令行并打开这些文件。
                // handle=0 是降级 Guard：旧实例还握着锁，这里不再尝试抢，只保证这批活儿不丢。
                return Some(Guard { handle: 0 });
            }
            reveal_existing(title);
            // 退出码 0：这不是错误，所有文件都已由已有窗口确认接收。
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(units: &[u16]) -> String {
        String::from_utf16(&normalize_verbatim_wide(units)).unwrap()
    }
    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn drive_verbatim_prefix_is_stripped() {
        assert_eq!(s(&w(r"\\?\C:\Temp\Book\未命名.md")), r"C:\Temp\Book\未命名.md");
        assert_eq!(s(&w(r"\\?\d:/slash/path.md")), r"d:/slash/path.md");
        assert_eq!(s(&w(r"\\?\C:\长路径\😀.md")), r"C:\长路径\😀.md");
    }

    #[test]
    fn unc_verbatim_is_restored_to_real_unc_not_unc_relative() {
        assert_eq!(s(&w(r"\\?\UNC\server\share\dir\稿.md")), r"\\server\share\dir\稿.md");
        assert_eq!(s(&w(r"\\?\unc\SERVER\Share\a.md")), r"\\SERVER\Share\a.md");
        // 旧实现 strip_prefix(r"\\?\") 会得到这个错误结果；这里钉死不能再出现。
        assert_ne!(s(&w(r"\\?\UNC\server\share\a.md")), r"UNC\server\share\a.md");
    }

    #[test]
    fn volume_guid_and_globalroot_verbatim_are_preserved_exactly() {
        for p in [
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\卷\稿.md",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\",
            r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy1\a.md",
            r"\\?\Volume{abc}",
        ] {
            assert_eq!(s(&w(p)), p, "设备路径不能剥离 \\\\?\\：{p}");
        }
    }

    #[test]
    fn ordinary_paths_are_untouched() {
        for p in [r"C:\Temp\a.md", r"\\server\share\a.md", r"\\.\C:\a.md", r"relative\a.md", r"\\?\C:", r"\\?\C:"] {
            assert_eq!(s(&w(p)), p);
        }
        assert_eq!(s(&[]), "");
    }

    #[test]
    fn non_unicode_unpaired_surrogate_survives_normalization() {
        let input: Vec<u16> = vec![b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16, b'D' as u16, b':' as u16, b'\\' as u16, 0xD83D, b'.' as u16];
        let out = normalize_verbatim_wide(&input);
        assert_eq!(out, vec![b'D' as u16, b':' as u16, b'\\' as u16, 0xD83D, b'.' as u16]);
        let os = OsString::from_wide(&input);
        assert_eq!(normalize_verbatim_os(os.as_os_str()).encode_wide().collect::<Vec<u16>>(), out);
    }

    #[test]
    fn forward_path_canonicalizes_existing_file_without_broken_prefix() {
        let exe = std::env::current_exe().expect("测试进程自身路径");
        let wide = forward_path_wide(exe.as_os_str());
        let text = String::from_utf16(&wide).unwrap();
        assert!(!text.starts_with(r"\\?\"), "盘符 verbatim 应已规范化：{text}");
        assert!(text.to_ascii_lowercase().ends_with(".exe"));
        let want = std::fs::canonicalize(&exe).unwrap_or(exe);
        let want_units: Vec<u16> = want.as_os_str().encode_wide().collect();
        let want_text = String::from_utf16(&normalize_verbatim_wide(&want_units)).unwrap();
        assert_eq!(text, want_text, "转发路径应与规范化后的 canonicalize 完全一致");
    }

    #[test]
    fn nonexistent_relative_argument_still_becomes_absolute_wide_path() {
        let rel = OsStr::new(r"orditex-no-such-dir-xyz\稿件.md");
        let wide = forward_path_wide(rel);
        let text = String::from_utf16(&wide).unwrap();
        assert!(std::path::Path::new(&text).is_absolute(), "相对参数应补成绝对路径：{text}");
        assert!(text.ends_with(r"orditex-no-such-dir-xyz\稿件.md"));
    }

    #[test]
    fn exit_only_when_every_file_was_confirmed_delivered() {
        assert!(!should_exit_after_forward(true, 1, 0), "无接收者/投递失败必须回退启动");
        assert!(!should_exit_after_forward(true, 3, 2), "部分失败也必须回退，不能 exit(0) 丢剩下那个");
        assert!(should_exit_after_forward(true, 3, 3));
        assert!(should_exit_after_forward(false, 0, 0), "没带文件只提前台可以退出");
        assert!(!should_exit_after_forward(true, 0, 0));
    }

    #[test]
    fn forward_to_zero_hwnd_delivers_nothing() {
        let files = vec![OsString::from(r"C:\Temp\a.md"), OsString::from(r"C:\Temp\b.md")];
        assert_eq!(forward_files(0, &files), 0);
    }

}
