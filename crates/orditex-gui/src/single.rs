//! G5 单实例：第二次启动不再开新窗口，而是把已有窗口提到前台。
//!
//! 做法是**命名互斥量**：`Local\orditex-single-instance` 这个名字在同一登录会话里唯一，
//! 第一个进程创建成功后把句柄一直握到 main 结束（`Guard`），
//! 第二个进程 `CreateMutexW` 会拿到 `ERROR_ALREADY_EXISTS`，于是去把老窗口捞上来。
//!
//! 为什么用 `Local\` 前缀而不是全局：远程桌面/多用户登录时各会话有各自的 `Local\` 命名空间，
//! 甲开着一个 orditex，不该把乙（另一个会话）的窗口提到自己面前。
#![allow(non_snake_case)]

use core::ffi::c_void;
use core::ptr;

/// 互斥量名。带 `Local\` 见文件头说明；改了就等于放开两个实例同时跑。
pub const MUTEX_NAME: &str = "Local\\orditex-single-instance";
/// 窗口标题必须与 main.rs 里 `ViewportBuilder::with_title` 一致，否则找不到老窗口。
pub const WINDOW_TITLE: &str = "orditex";

const ERROR_ALREADY_EXISTS: u32 = 183;
const SW_RESTORE: i32 = 9;

/// 老进程可能刚建好互斥量、窗口还没出来，等一小会儿（15 × 60ms ≈ 0.9s）比立刻放弃有用。
const REVEAL_TRIES: usize = 15;
const REVEAL_INTERVAL_MS: u64 = 60;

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

/// 等一个"能收转发"的窗口：先看公告牌，再退到按标题后缀找，最多等约 3 秒。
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
        let found = crate::win::find_window_suffix(title);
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
        // 先用精确标题（未命名文档时标题就是 `orditex`），
        // 再退到"标题以 orditex 结尾"——打开文件后标题是 `chapter-01.md — orditex`，
        // 只认精确匹配的话这条路径在真实使用里几乎永远走不到。
        hwnd = crate::win::find_window(title);
        if hwnd == 0 {
            hwnd = crate::win::find_window_suffix(title);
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

/// main 里唯一要写的一行。
///
/// - `Some(Guard)`：本进程是唯一实例，接着启动；Guard 要留到 main 结束。
/// - `None`：要么开了免单实例开关（该照常启动），要么已经把老窗口提上来并 `exit(0)`（不返回）。
pub fn single_instance_or_exit(title: &str) -> Option<Guard> {
    if allow_multi() {
        return None;
    }
    match try_acquire(MUTEX_NAME) {
        Some(guard) => Some(guard),
        None => {
            // 先把命令行里的文件交给已有窗口（否则用户双击文件只会看到窗口被提上来，文件没开）
            let files: Vec<String> = std::env::args()
                .skip(1)
                .filter(|a| !a.starts_with("--"))
                .collect();
            // 找到"能收文件的那个窗口"：优先公告牌（第一个装了钩子的主窗口），
            // 没有就等老进程把窗口建出来（DS-05：+150ms 时窗口还没出世，以前这里只找一次，
            // hwnd=0 → send_open 全丢 → 文件既不开也没有任何提示）。
            let hwnd = wait_for_forward_target(title);
            let has_files = !files.is_empty();
            if has_files && hwnd != 0 {
                for f in &files {
                    // `canonicalize` 给出的是 `\\?\C:\...` 扩展长度路径，直接转给窗口
                    // 会显示成怪名字（状态文件里也是），所以把那层前缀剥掉。
                    let abs = std::fs::canonicalize(&f)
                        .map(|p| p.to_string_lossy().to_string())
                        .map(|s| {
                            s.strip_prefix(r"\\?\").map(|t| t.to_string()).unwrap_or(s)
                        })
                        .unwrap_or_else(|_| f.clone());
                    // 对方可能还没把消息泵跑起来：重试几次，别把文件默默丢掉
                    let mut ok = crate::ipc::send_open(hwnd, &abs);
                    for _ in 0..10 {
                        if ok {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        ok = crate::ipc::send_open(hwnd, &abs);
                    }
                }
            }
            if hwnd == 0 && has_files {
                // 等了一圈也没窗口：**自己把这批文件开出来**，别让用户点了没反应。
                // （互斥量还在老进程手里，这里退化成"无锁运行"——极端情况也不丢文件。）
                return Some(Guard { handle: 0 });
            }
            reveal_existing(title);
            // 退出码 0：这不是错误，只是"活儿已经由别的窗口干了"。
            std::process::exit(0);
        }
    }
}
