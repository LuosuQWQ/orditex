//! 单实例之间的"把文件交给已有窗口"：`WM_COPYDATA` 一条消息，不落盘、不起服务。
//!
//! 第二次启动 `orditex a.md` 时，单实例逻辑会把进程退掉。以前路径就丢了（窗口只是被提到前台），
//! 用户得手动打开。现在改成：先 `SendMessage(WM_COPYDATA)` 把路径塞给已有窗口，再退。
//!
//! 为什么用 `WM_COPYDATA` 而不是命名管道/文件：
//! - 不需要额外线程、不需要清理残留文件；
//! - 跨进程发送时系统会替接收方**复制**一份缓冲区，接收方不用管生命周期；
//! - 消息是同步的：发送方拿到返回值就知道"对方收到了没有"。
#![allow(non_snake_case)]

use std::sync::Mutex;

/// 收到的待打开路径（UI 线程每帧取走）
static INBOX: Mutex<Vec<String>> = Mutex::new(Vec::new());

const WM_COPYDATA: u32 = 0x004A;
const GWLP_WNDPROC: i32 = -4;

#[repr(C)]
struct CopyDataStruct {
    data: usize,
    size: u32,
    ptr: *const u8,
}

type EnumProc = unsafe extern "system" fn(isize, isize) -> i32;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn SendMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
}

static PREV: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// 每个装过钩子的窗口 → 它原来的窗口过程。
///
/// 以前是 `Once`：**只给第一个窗口装**。于是双击第 2、3 个文件时，
/// 转发目标（`win::find_window_suffix` 取 Z 序第一个）可能是个拆出去的新窗口，
/// 它没有钩子 → `WM_COPYDATA` 被丢掉，进程 exit 0、文件既不开也不报错（真机 LB-01）。
static HOOKED: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());

fn log(msg: &str) {
    use std::io::Write;
    if std::env::var("ORDITEX_IPC_LOG").is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ipc.log") {
        let _ = writeln!(f, "{msg}");
    }
}

/// 窗口过程：只截 `WM_COPYDATA`，其余原样链回去。
unsafe extern "system" fn proc_(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_COPYDATA && lp != 0 {
        let cds = unsafe { &*(lp as *const CopyDataStruct) };
        if !cds.ptr.is_null() && cds.size > 1 {
            let bytes = unsafe { std::slice::from_raw_parts(cds.ptr, cds.size as usize) };
            // 发送方给的是 UTF-16 路径（不保证以 0 结尾）
            let units: Vec<u16> =
                bytes.chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect();
            let path = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            if !path.is_empty() {
                log(&format!("recv {path}"));
                if let Ok(mut inbox) = INBOX.lock() {
                    inbox.push(path);
                }
                return 1; // 非 0 = 收到了
            }
        }
    }
    // **按 hwnd 查它自己的上一个窗口过程**。
    // 以前所有人共用 `PREV` 一个全局量：给第二个窗口装钩子时把它覆盖掉，
    // 于是主窗口的 WM_NCLBUTTONDOWN 之类被转给了**子窗口**的旧过程
    // ——表现就是"外框拖不动了"（2026-12-14 用户报）。
    let prev = HOOKED
        .lock()
        .ok()
        .and_then(|v| v.iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p))
        .unwrap_or(0);
    if prev == 0 {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    unsafe { CallWindowProcW(prev, hwnd, msg, wp, lp) }
}

/// 主窗口 hwnd 的"公告牌"：第二个进程（另一个进程，读不到我们的内存）靠它找对窗口。
///
/// 以前发送方用 `win::find_window_suffix` 取 **Z 序第一个** 标题以 orditex 结尾的窗口 ——
/// 多窗口时经常是拆出去的那个、甚至是别人的程序。发错了 `WM_COPYDATA` 就被丢掉，
/// 文件既不开也不报错（ST-22）。现在第一个装了钩子的窗口把自己的 hwnd 写进这个文件。
fn hwnd_billboard() -> Option<std::path::PathBuf> {
    Some(crate::config::appdata_dir()?.join("ipc-hwnd.txt"))
}

fn publish_hwnd(hwnd: isize) {
    let Some(path) = hwnd_billboard() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, hwnd.to_string());
}

/// 读公告牌上的 hwnd，并确认它**现在仍然是个 orditex 窗口**（进程重启后旧 hwnd 会失效）。
pub fn published_hwnd() -> isize {
    let Some(path) = hwnd_billboard() else { return 0 };
    let Ok(text) = std::fs::read_to_string(&path) else { return 0 };
    let Ok(hwnd) = text.trim().parse::<isize>() else { return 0 };
    if hwnd == 0 || !crate::win::is_window(hwnd) {
        return 0;
    }
    hwnd
}

/// 给**任意一个**本进程窗口装子类化（只收 `WM_COPYDATA`）。
///
/// 可以重复调用：已经装过的窗口直接返回（否则会把自己的窗口过程套娃）。
pub fn install(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let mut hooked = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
    if hooked.iter().any(|(h, _)| *h == hwnd) {
        return;
    }
    let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_ as *const () as usize as isize) };
    if prev == 0 {
        log("install failed");
        return;
    }
    hooked.push((hwnd, prev));
    PREV.store(prev, std::sync::atomic::Ordering::Relaxed);
    // 只公告**第一个**（主窗口）：拆出去的子窗口也能收，但第二个进程应该找主窗口
    if hooked.len() == 1 {
        publish_hwnd(hwnd);
    }
    log(&format!("installed on hwnd={hwnd}"));
}

/// 给本进程**所有**窗口都装上钩子（含拆出去的子窗口）。
///
/// 子窗口的标题也是 `… — orditex`，所以按"标题后缀 + 同进程"筛。
fn install_all() {
    unsafe extern "system" {
        fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lp: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn GetWindowTextW(hwnd: isize, buf: *mut u16, n: i32) -> i32;
    }
    unsafe extern "system" fn cb(hwnd: isize, lp: isize) -> i32 {
        let me = lp as u32;
        let mut pid: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != me {
            return 1;
        }
        let n = unsafe { GetWindowTextLengthW(hwnd) };
        if n <= 0 || n > 512 {
            return 1;
        }
        let mut buf = vec![0u16; (n + 1) as usize];
        let got = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), n + 1) };
        if got <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..got as usize]);
        if title.ends_with("orditex") {
            install(hwnd);
        }
        1
    }
    let me = std::process::id();
    unsafe { EnumWindows(cb, me as isize) };
}

/// 主循环每帧调一次：懒安装 + 取走收到的路径。
pub fn pump() -> Vec<std::path::PathBuf> {
    // 每帧都试一遍（已装过的会立刻返回）：新拆出去的窗口要能收到转发（LB-01）。
    install_all();
    let mut out = Vec::new();
    if let Ok(mut inbox) = INBOX.lock() {
        for p in inbox.drain(..) {
            out.push(std::path::PathBuf::from(p));
        }
    }
    out
}

/// 把路径发给已经跑着的窗口。返回 `true` 表示对方接了。
pub fn send_open(hwnd: isize, path: &str) -> bool {
    if hwnd == 0 {
        return false;
    }
    let wide: Vec<u16> = path.encode_utf16().collect();
    let cds = CopyDataStruct {
        data: 0,
        size: (wide.len() * 2) as u32,
        ptr: wide.as_ptr() as *const u8,
    };
    let r = unsafe { SendMessageW(hwnd, WM_COPYDATA, 0, &cds as *const CopyDataStruct as isize) };
    log(&format!("send_open {path} -> {r}"));
    r != 0
}
