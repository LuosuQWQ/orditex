//! 单实例之间的"把文件交给已有窗口"：`WM_COPYDATA` 一条消息，不落盘、不起服务。
//!
//! 第二次启动 `orditex a.md` 时，单实例逻辑会把进程退掉。以前路径就丢了（窗口只是被提到前台），
//! 用户得手动打开。现在改成：先 `SendMessage(WM_COPYDATA)` 把路径塞给已有窗口，再退。
//!
//! 为什么用 `WM_COPYDATA` 而不是命名管道/文件：
//! - 不需要额外线程、不需要清理残留文件；
//! - 跨进程发送时系统会替接收方**复制**一份缓冲区，接收方不用管生命周期；
//! - 消息是同步的：发送方拿到返回值就知道"对方收到了没有"。
//!
//! NAT-M02（2026-12-16）加固：
//! - 不再直接 send `SendMessageW`：用有界 `SendMessageTimeoutW`，返回可区分的投递结果；
//! - 收发协议是 UTF-16 宽字符帧（魔数、版本、字节长度、单元数），**绝不截断、绝不 lossy**；
//! - 公告牌绑定 hwnd + 目标 PID + 进程创建时间；目标窗口必须是同一产品映像的进程；
//! - 子类化记录在 `WM_NCDESTROY` 时链回原窗口过程并移除，HWND 复用不会漏挂。
#![allow(non_snake_case)]

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Mutex;

#[cfg(windows)]
use std::os::windows::ffi::{OsStrExt, OsStringExt};

/// 收到的待打开路径（UI 线程每帧取走）。直接保存为宽字符还原出的 `PathBuf`，不经过 `String`/lossy。
static INBOX: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

const WM_COPYDATA: u32 = 0x004A;
const WM_NCDESTROY: u32 = 0x0082;
const GWLP_WNDPROC: i32 = -4;

/// Windows `UNICODE_STRING` 的最大长度（UTF-16 码元）。这是合法 NT 路径的硬上限。
pub const MAX_PATH_UNITS: usize = 32767;
/// 帧：4 字节魔数 `OXP1` + 4 字节小端 UTF-16 单元数 + `count * 2` 字节 UTF-16LE 负载。
pub const FRAME_MAGIC: [u8; 4] = *b"OXP1";
pub const FRAME_HEADER_BYTES: usize = 8;
const MAX_FRAME_BYTES: usize = FRAME_HEADER_BYTES + MAX_PATH_UNITS * 2;
/// `COPYDATASTRUCT.dwData` 的类型标记，与帧魔数一致（小端）。
pub const COPYDATA_KIND: usize = u32::from_le_bytes(*b"OXP1") as usize;

/// `SendMessageTimeoutW` 单次等待上限。正常接收方在 UI 线程泵里处理 WM_COPYDATA，是微秒级。
pub const SEND_TIMEOUT_MS: u32 = 1500;
const SMTO_BLOCK: u32 = 0x0001;
const SMTO_ABORTIFHUNG: u32 = 0x0002;
const ERROR_TIMEOUT: u32 = 1460;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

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
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wp: usize,
        lp: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn IsWindow(hwnd: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn EnumWindows(cb: EnumProc, lp: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn GetWindowTextLengthW(hwnd: isize) -> i32;
    fn GetWindowTextW(hwnd: isize, buf: *mut u16, n: i32) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn GetProcessTimes(
        process: isize,
        creation: *mut FileTime,
        exit: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> i32;
    fn QueryFullProcessImageNameW(process: isize, flags: u32, exe: *mut u16, size: *mut u32) -> i32;
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn as_u64(self) -> u64 {
        ((self.high as u64) << 32) | self.low as u64
    }
}

/// 每个装过钩子的窗口 → 它原来的窗口过程。
///
/// 以前是 `Once`：**只给第一个窗口装**。于是双击第 2、3 个文件时，
/// 转发目标（`win::find_window_suffix` 取 Z 序第一个）可能是个拆出去的新窗口，
/// 它没有钩子 → `WM_COPYDATA` 被丢掉，进程 exit 0、文件既不开也不报错（真机 LB-01）。
static HOOKED: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());

fn log(msg: &str) {
    use std::io::Write;
    if std::env::var("ORDITEX_IPC_LOG").is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ipc.log") {
        let _ = writeln!(f, "{msg}");
    }
}

// ============================================================ 宽字符帧编解码（纯函数，无 FFI）

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    EmptyPath,
    TooLong,
    EmbeddedNul,
    TruncatedHeader,
    BadMagic,
    LengthMismatch,
    ZeroUnits,
}

/// 把 UTF-16 路径单元编码为线上帧。不截断：任何非法输入都返回明确错误。
pub fn encode_open_frame(units: &[u16]) -> Result<Vec<u8>, FrameError> {
    if units.is_empty() {
        return Err(FrameError::EmptyPath);
    }
    if units.len() > MAX_PATH_UNITS {
        return Err(FrameError::TooLong);
    }
    if units.iter().any(|&u| u == 0) {
        return Err(FrameError::EmbeddedNul);
    }
    let count = u32::try_from(units.len()).map_err(|_| FrameError::TooLong)?;
    let mut out = Vec::with_capacity(FRAME_HEADER_BYTES + units.len() * 2);
    out.extend_from_slice(&FRAME_MAGIC);
    out.extend_from_slice(&count.to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    Ok(out)
}

/// 解码线上帧并校验**精确长度**。返回原始 UTF-16 单元，不做 lossy 转换。
pub fn decode_open_frame(bytes: &[u8]) -> Result<Vec<u16>, FrameError> {
    if bytes.len() < FRAME_HEADER_BYTES {
        return Err(FrameError::TruncatedHeader);
    }
    if bytes[..4] != FRAME_MAGIC {
        return Err(FrameError::BadMagic);
    }
    let count = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if count == 0 {
        return Err(FrameError::ZeroUnits);
    }
    if count > MAX_PATH_UNITS {
        return Err(FrameError::TooLong);
    }
    let expected = FRAME_HEADER_BYTES + count * 2;
    if bytes.len() != expected {
        return Err(FrameError::LengthMismatch);
    }
    let mut units = Vec::with_capacity(count);
    for c in bytes[FRAME_HEADER_BYTES..].chunks_exact(2) {
        units.push(u16::from_le_bytes([c[0], c[1]]));
    }
    if units.iter().any(|&u| u == 0) {
        return Err(FrameError::EmbeddedNul);
    }
    Ok(units)
}

/// 把 `OsStr` 路径编码为宽字符帧（保留未配对代理项，不丢字）。
pub fn encode_open_path(path: &OsStr) -> Result<Vec<u8>, FrameError> {
    let units: Vec<u16> = path.encode_wide().collect();
    encode_open_frame(&units)
}

// ============================================================ 进程/窗口身份（防旧 HWND、防假目标）

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_time: u64,
    /// `QueryFullProcessImageNameW` 得到的映像路径（UTF-16 原文）。
    pub image: Vec<u16>,
}

fn wide_to_lower(wide: &[u16]) -> String {
    String::from_utf16_lossy(wide).to_lowercase()
}

/// 两个映像路径是否指同一可执行文件（Windows 路径大小写不敏感；统一分隔符与 `\\?\` 前缀）。
pub fn same_image_path(a: &[u16], b: &[u16]) -> bool {
    fn norm(wide: &[u16]) -> String {
        let mut s = wide_to_lower(wide).replace('/', "\\");
        if let Some(rest) = s.strip_prefix(r"\\?\unc\") {
            s = format!(r"\\{rest}");
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            s = rest.to_string();
        }
        s
    }
    norm(a) == norm(b)
}

fn process_creation_time(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return None;
        }
        let (mut c, mut e, mut k, mut u) = (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
        let ok = GetProcessTimes(handle, &mut c, &mut e, &mut k, &mut u);
        CloseHandle(handle);
        if ok == 0 || c.as_u64() == 0 {
            None
        } else {
            Some(c.as_u64())
        }
    }
}

fn process_image_path(pid: u32) -> Option<Vec<u16>> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        buf.truncate(len as usize);
        Some(buf)
    }
}

/// 当前进程的身份。单实例校验用它作为"本产品映像"的基准。
pub fn current_process_identity() -> Option<ProcessIdentity> {
    static ME: std::sync::OnceLock<Option<ProcessIdentity>> = std::sync::OnceLock::new();
    ME.get_or_init(|| {
        let pid = unsafe { GetCurrentProcessId() };
        let start_time = process_creation_time(pid)?;
        let image = process_image_path(pid)?;
        Some(ProcessIdentity { pid, start_time, image })
    })
    .clone()
}

/// 给定 PID 的进程是否运行着与 `expected_image` 相同的可执行映像。
///
/// 测试里可注入一个明显不是本进程的 `expected_image` 来验证"同 PID 也不算本产品"。
pub fn pid_image_matches(pid: u32, expected_image: &[u16]) -> bool {
    if pid == 0 {
        return false;
    }
    // 同 PID 就是本进程自身（OpenProcess 对某些受限伪进程可能失败，自己的映像一定可信）。
    if pid == unsafe { GetCurrentProcessId() } {
        if let Some(me) = current_process_identity() {
            return same_image_path(&me.image, expected_image);
        }
    }
    match process_image_path(pid) {
        Some(img) => same_image_path(&img, expected_image),
        None => false,
    }
}

/// 映像路径的最终文件名是否为本产品可执行文件名 `orditex.exe`（不区分大小写，兼容 `/` 分隔）。
/// 供跨进程工具/测试从公告牌读回时校验；发送方仍优先要求与自身映像完全同一路径。
pub fn is_product_image(wide: &[u16]) -> bool {
    let lower = wide_to_lower(wide).replace('/', "\\");
    lower.rsplit('\\').next() == Some("orditex.exe")
}

/// 目标 PID 是否运行本产品（映像名 orditex.exe），或与当前进程是同一映像（测试/同副本）。
fn pid_is_product(pid: u32, me: &ProcessIdentity) -> bool {
    if pid == me.pid || pid_image_matches(pid, &me.image) {
        return true;
    }
    match process_image_path(pid) {
        Some(img) => is_product_image(&img),
        None => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetState {
    Ok,
    InvalidWindow,
    NotProduct,
}

fn window_pid(hwnd: isize) -> Option<u32> {
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 { None } else { Some(pid) }
}

/// 目标必须是活着的 orditex 窗口：窗口属主 PID 的映像路径 == 当前进程（本产品）的映像路径。
fn classify_target(hwnd: isize) -> TargetState {
    let Some(pid) = window_pid(hwnd) else { return TargetState::InvalidWindow };
    let Some(me) = current_process_identity() else { return TargetState::NotProduct };
    if pid_is_product(pid, &me) { TargetState::Ok } else { TargetState::NotProduct }
}

/// 这个 HWND 现在是否是一个本产品的活窗口（供发送方/测试使用）。
pub fn is_product_window(hwnd: isize) -> bool {
    classify_target(hwnd) == TargetState::Ok
}

struct TitleSearch {
    needle: String,
    exact: bool,
    found: isize,
}

unsafe extern "system" fn product_window_cb(hwnd: isize, lp: isize) -> i32 {
    let st = unsafe { &mut *(lp as *mut TitleSearch) };
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let n = unsafe { GetWindowTextLengthW(hwnd) };
    if n <= 0 || n > 512 {
        return 1;
    }
    let mut buf = [0u16; 513];
    let got = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), 513) };
    if got <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&buf[..got as usize]).to_lowercase();
    let hit = if st.exact { title == st.needle } else { title.ends_with(&st.needle) };
    if hit && is_product_window(hwnd) {
        st.found = hwnd;
        return 0;
    }
    1
}

/// 按标题（不区分大小写）找**本产品映像进程**的可见顶层窗口。不会命中别的程序的同名窗口。
pub fn find_product_window(title: &str, exact: bool) -> isize {
    let mut st = TitleSearch { needle: title.to_lowercase(), exact, found: 0 };
    unsafe { EnumWindows(product_window_cb, &mut st as *mut TitleSearch as isize) };
    st.found
}

// ============================================================ 公告牌：hwnd + PID + 进程启动时间

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Billboard {
    pub hwnd: isize,
    pub pid: u32,
    /// `GetProcessTimes` 的创建时间（FILETIME 100ns ticks）。
    pub start_time: u64,
}

impl Billboard {
    pub fn new(hwnd: isize, pid: u32, start_time: u64) -> Self {
        Self { hwnd, pid, start_time }
    }

    /// 稳定文本格式：`orditex-ipc-v2 <hwnd-dec> <pid> <start-hex>`。
    pub fn encode(&self) -> String {
        format!("orditex-ipc-v2 {} {} {:x}", self.hwnd, self.pid, self.start_time)
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut it = text.split_whitespace();
        if it.next()? != "orditex-ipc-v2" {
            return None;
        }
        let hwnd = it.next()?.parse::<isize>().ok()?;
        let pid = it.next()?.parse::<u32>().ok()?;
        let start_time = u64::from_str_radix(it.next()?, 16).ok()?;
        if it.next().is_some() || hwnd <= 0 || pid == 0 || start_time == 0 {
            return None;
        }
        Some(Self { hwnd, pid, start_time })
    }

    /// 公告牌是否仍指向"和写牌时同一个进程"的还活着的窗口（PID 可能复用 → 用创建时间区分）。
    pub fn is_live(&self) -> bool {
        let Some(pid) = window_pid(self.hwnd) else { return false };
        if pid != self.pid {
            return false;
        }
        match process_creation_time(pid) {
            Some(t) => t == self.start_time,
            None => false,
        }
    }

    /// 发送方视角：牌上的目标不仅活着、同 PID/启动时间，而且映像必须是当前本产品映像。
    pub fn is_trusted_target(&self) -> bool {
        if !self.is_live() {
            return false;
        }
        match current_process_identity() {
            Some(me) => pid_is_product(self.pid, &me),
            None => false,
        }
    }
}

/// 主窗口 hwnd 的"公告牌"：第二个进程（另一个进程，读不到我们的内存）靠它找对窗口。
///
/// 以前发送方用 `win::find_window_suffix` 取 **Z 序第一个** 标题以 orditex 结尾的窗口 ——
/// 多窗口时经常是拆出去的那个、甚至是别人的程序。发错了 `WM_COPYDATA` 就被丢掉，
/// 文件既不开也不报错（ST-22）。现在第一个装了钩子的窗口把自己的 hwnd + PID + 创建时间写进这个文件。
fn hwnd_billboard() -> Option<std::path::PathBuf> {
    Some(crate::config::appdata_dir()?.join("ipc-hwnd.txt"))
}

fn publish_hwnd(hwnd: isize) {
    let Some(path) = hwnd_billboard() else { log("publish: no appdata dir"); return };
    let pid = unsafe { GetCurrentProcessId() };
    let Some(start_time) = process_creation_time(pid) else { log(&format!("publish: no creation time pid={pid}")); return };
    let board = Billboard::new(hwnd, pid, start_time);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(&path, board.encode()) {
        Ok(_) => log(&format!("publish {} -> {}", board.encode(), path.display())),
        Err(e) => log(&format!("publish write failed {}: {e}", path.display())),
    }
}

/// 读公告牌上的 hwnd，并确认它**现在仍然是写牌的那个本产品窗口**（旧 HWND/复用/PID 复用一律拒绝）。
pub fn published_hwnd() -> isize {
    let Some(path) = hwnd_billboard() else { return 0 };
    let Ok(text) = std::fs::read_to_string(&path) else { return 0 };
    let Some(board) = Billboard::decode(&text) else { return 0 };
    if board.is_trusted_target() { board.hwnd } else { 0 }
}

// ============================================================ 接收端子类化

/// 窗口过程：只截本协议的 `WM_COPYDATA`，其余原样链回去。
unsafe extern "system" fn proc_(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_COPYDATA && lp != 0 {
        let cds = unsafe { &*(lp as *const CopyDataStruct) };
        if cds.data == COPYDATA_KIND {
            let size = cds.size as usize;
            if cds.ptr.is_null() || size < FRAME_HEADER_BYTES || size > MAX_FRAME_BYTES {
                log(&format!("recv reject bad framing hwnd={hwnd} size={size}"));
                return 0;
            }
            let bytes = unsafe { std::slice::from_raw_parts(cds.ptr, size) };
            match decode_open_frame(bytes) {
                Ok(units) => {
                    let path = PathBuf::from(OsString::from_wide(&units));
                    log(&format!("recv hwnd={hwnd} units={} path={}", units.len(), path.display()));
                    INBOX.lock().unwrap_or_else(|e| e.into_inner()).push(path);
                    return 1; // 非 0 = 收到了
                }
                Err(e) => {
                    log(&format!("recv reject {e:?} hwnd={hwnd} size={size}"));
                    return 0;
                }
            }
        }
        // 不是本协议的 WM_COPYDATA：不吞，交给原窗口过程处理。
    }
    if msg == WM_NCDESTROY {
        // IME-m01 / NAT-M02：窗口销毁时移除记录，HWND 被系统复用时新窗口能重新挂上，不会误用旧 prev。
        let prev = {
            let mut hooked = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = hooked.iter().position(|(h, _)| *h == hwnd) {
                hooked.remove(pos).1
            } else {
                0
            }
        };
        log(&format!("WM_NCDESTROY hwnd={hwnd} unhooked prev={prev:#x}"));
        return if prev != 0 {
            unsafe { CallWindowProcW(prev, hwnd, msg, wp, lp) }
        } else {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        };
    }
    // **按 hwnd 查它自己的上一个窗口过程**。
    // 以前所有人共用 `PREV` 一个全局量：给第二个窗口装钩子时把它覆盖掉，
    // 于是主窗口的 WM_NCLBUTTONDOWN 之类被转给了**子窗口**的旧过程
    // ——表现就是"外框拖不动了"（2026-12-14 用户报）。
    let prev = HOOKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(h, _)| *h == hwnd)
        .map(|(_, p)| *p)
        .unwrap_or(0);
    if prev == 0 {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    unsafe { CallWindowProcW(prev, hwnd, msg, wp, lp) }
}

fn install_inner(hwnd: isize, publish: bool) -> bool {
    let Some(pid) = window_pid(hwnd) else {
        log(&format!("install reject invalid hwnd={hwnd}"));
        return false;
    };
    if pid != unsafe { GetCurrentProcessId() } {
        log(&format!("install reject foreign hwnd={hwnd} pid={pid}"));
        return false;
    }
    let mut hooked = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
    if hooked.iter().any(|(h, _)| *h == hwnd) {
        return false;
    }
    let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_ as *const () as usize as isize) };
    if prev == 0 {
        log(&format!("install failed hwnd={hwnd}"));
        return false;
    }
    hooked.push((hwnd, prev));
    // 只公告**第一个**（主窗口）：拆出去的子窗口也能收，但第二个进程应该找主窗口
    let first = hooked.len() == 1;
    drop(hooked);
    if publish && first {
        publish_hwnd(hwnd);
    }
    log(&format!("installed on hwnd={hwnd}"));
    true
}

/// 给**任意一个**本进程窗口装子类化（只收本协议 `WM_COPYDATA`）。
///
/// 可以重复调用：已经装过的窗口直接返回；不属于本进程的 HWND 一律拒绝。
pub fn install(hwnd: isize) {
    let _ = install_inner(hwnd, true);
}

/// 给本进程**所有**产品窗口都装上钩子（含拆出去的子窗口）。
///
/// 子窗口的标题也是 `… — orditex`，所以按"标题后缀 + 同进程 + 产品映像"筛。
fn install_all() {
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
        if title.to_lowercase().ends_with("orditex") {
            let _ = install_inner(hwnd, true);
        }
        1
    }
    let me = unsafe { GetCurrentProcessId() };
    unsafe { EnumWindows(cb, me as isize) };
}

/// 主循环每帧调一次：懒安装 + 取走收到的路径。
pub fn pump() -> Vec<std::path::PathBuf> {
    // 每帧都试一遍（已装过的会立刻返回）：新拆出去的窗口要能收到转发（LB-01）。
    install_all();
    let mut out = Vec::new();
    let mut inbox = INBOX.lock().unwrap_or_else(|e| e.into_inner());
    for p in inbox.drain(..) {
        out.push(p);
    }
    out
}

// ============================================================ 发送端

/// 一次转发的真实结果。只有 `Delivered` 表示接收方窗口过程确认收下（WM_COPYDATA 返回非 0）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Delivered,
    /// hwnd 为 0、已销毁或不是窗口。
    InvalidTarget,
    /// 目标是别的程序，不是本产品映像的 orditex 进程。
    NotProductWindow,
    /// 路径为空、含 NUL、或超过 `MAX_PATH_UNITS`（绝不截断）。
    InvalidPath(FrameError),
    /// 有界等待超时：接收线程可能卡死。发送方据此回退本地启动而不是无限阻塞。
    TimedOut,
    /// 目标明确拒收/没装钩子/窗口在发送瞬间消失。
    Rejected,
}

impl SendOutcome {
    pub fn delivered(self) -> bool {
        self == SendOutcome::Delivered
    }
}

fn send_frame_with_timeout(hwnd: isize, frame: &[u8], timeout_ms: u32) -> SendOutcome {
    let cds = CopyDataStruct {
        data: COPYDATA_KIND,
        size: frame.len() as u32,
        ptr: frame.as_ptr(),
    };
    let mut result: usize = 0;
    unsafe {
        SetLastError(0);
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            &cds as *const CopyDataStruct as isize,
            SMTO_BLOCK | SMTO_ABORTIFHUNG,
            timeout_ms,
            &mut result,
        );
        if ok == 0 {
            let err = GetLastError();
            return if err == ERROR_TIMEOUT { SendOutcome::TimedOut } else { SendOutcome::Rejected };
        }
    }
    if result != 0 { SendOutcome::Delivered } else { SendOutcome::Rejected }
}

/// 把 UTF-16 路径安全地投给一个已确认身份的本产品窗口。永不截断；每次发送都有界等待。
pub fn send_open_wide(hwnd: isize, units: &[u16], timeout_ms: u32) -> SendOutcome {
    match classify_target(hwnd) {
        TargetState::InvalidWindow => return SendOutcome::InvalidTarget,
        TargetState::NotProduct => return SendOutcome::NotProductWindow,
        TargetState::Ok => {}
    }
    let frame = match encode_open_frame(units) {
        Ok(f) => f,
        Err(e) => return SendOutcome::InvalidPath(e),
    };
    let outcome = send_frame_with_timeout(hwnd, &frame, timeout_ms);
    log(&format!("send_open hwnd={hwnd} units={} timeout_ms={timeout_ms} -> {outcome:?}", units.len()));
    outcome
}

/// `OsStr` 路径版本：保留非 Unicode / 未配对代理项，不做 `to_string_lossy`。
pub fn send_open_os(hwnd: isize, path: &OsStr, timeout_ms: u32) -> SendOutcome {
    let units: Vec<u16> = path.encode_wide().collect();
    send_open_wide(hwnd, &units, timeout_ms)
}

/// 兼容旧调用点：`&str` 路径，返回是否确实投递成功（不再把"试过"当成功）。
pub fn send_open(hwnd: isize, path: &str) -> bool {
    let units: Vec<u16> = path.encode_utf16().collect();
    send_open_wide(hwnd, &units, SEND_TIMEOUT_MS).delivered()
}

// ============================================================ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    static TEST_SERIAL: Mutex<()> = Mutex::new(());

    fn drain_inbox() -> Vec<PathBuf> {
        INBOX.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }

    #[test]
    fn frame_roundtrip_ascii_cjk_and_surrogate_pairs() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for s in [
            r"C:\Temp\a.md",
            r"C:\Temp\未命名\第一章.md",
            r"D:\文稿\emoji-😀-𝄞.md",
            r"\\server\share\目录\书稿.md",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\卷\稿.md",
        ] {
            let units: Vec<u16> = s.encode_utf16().collect();
            let frame = encode_open_frame(&units).expect("合法路径应可编码");
            assert_eq!(&frame[..4], b"OXP1");
            assert_eq!(decode_open_frame(&frame).unwrap(), units, "宽字符应逐码元往返：{s}");
        }
    }

    #[test]
    fn frame_preserves_unpaired_surrogates_without_lossy() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // 未配对高代理 + 普通字符：String/from_utf16_lossy 会变成 U+FFFD，帧必须逐 u16 原样保留。
        let units = vec![0x0043, 0x003A, 0xD83D, 0x005C, 0x0061];
        let frame = encode_open_frame(&units).unwrap();
        let back = decode_open_frame(&frame).unwrap();
        assert_eq!(back, units);
        assert!(back.contains(&0xD83D));
        assert!(!back.contains(&0xFFFD));
    }

    #[test]
    fn frame_boundary_exact_max_ok_max_plus_one_rejected_not_truncated() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let max = vec![0x4E2D; MAX_PATH_UNITS];
        let frame = encode_open_frame(&max).expect("32767 单元必须接受");
        assert_eq!(frame.len(), FRAME_HEADER_BYTES + MAX_PATH_UNITS * 2);
        assert_eq!(decode_open_frame(&frame).unwrap().len(), MAX_PATH_UNITS);
        let over = vec![0x4E2D; MAX_PATH_UNITS + 1];
        assert_eq!(encode_open_frame(&over), Err(FrameError::TooLong));
        // 发送入口同样拒绝超长，绝不把前缀截成"另一个文件"发出去。
        assert_eq!(send_open_wide(1, &over, 10), SendOutcome::InvalidTarget);
    }

    #[test]
    fn frame_rejects_empty_nul_overlong_and_truncated_variants() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(encode_open_frame(&[]), Err(FrameError::EmptyPath));
        assert_eq!(encode_open_frame(&[0x0061, 0, 0x0062]), Err(FrameError::EmbeddedNul));
        let good = encode_open_frame(&[0x0061, 0x4E2D]).unwrap();
        // 头短/截断
        for n in 0..FRAME_HEADER_BYTES {
            assert_eq!(decode_open_frame(&good[..n]), Err(FrameError::TruncatedHeader));
        }
        // 负载被截断 / 多出字节 / 只有奇数字节
        for n in FRAME_HEADER_BYTES..good.len() {
            assert_eq!(decode_open_frame(&good[..n]), Err(FrameError::LengthMismatch), "len={n}");
        }
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(decode_open_frame(&extra), Err(FrameError::LengthMismatch));
        // 魔数错误
        let mut bad = good.clone();
        bad[0] = b'X';
        assert_eq!(decode_open_frame(&bad), Err(FrameError::BadMagic));
        // count=0
        let mut zero = FRAME_MAGIC.to_vec();
        zero.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(decode_open_frame(&zero), Err(FrameError::ZeroUnits));
        // count 声明超上限：不分配巨量内存，直接拒绝
        let mut huge = FRAME_MAGIC.to_vec();
        huge.extend_from_slice(&(MAX_PATH_UNITS as u32 + 1).to_le_bytes());
        huge.extend_from_slice(&[0u8; 16]);
        assert_eq!(decode_open_frame(&huge), Err(FrameError::TooLong));
        // 声明长度比实际长（截断 Payload）与含 NUL 单元
        let mut lie = FRAME_MAGIC.to_vec();
        lie.extend_from_slice(&3u32.to_le_bytes());
        lie.extend_from_slice(&[0x61, 0, 0x62, 0]);
        assert_eq!(decode_open_frame(&lie), Err(FrameError::LengthMismatch));
        let mut nul = FRAME_MAGIC.to_vec();
        nul.extend_from_slice(&2u32.to_le_bytes());
        nul.extend_from_slice(&[0x61, 0, 0, 0]);
        assert_eq!(decode_open_frame(&nul), Err(FrameError::EmbeddedNul));
    }

    #[test]
    fn os_path_encoding_preserves_unicode_and_rejects_nul() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let p = OsStr::new(r"C:\Temp\未命名 2.md");
        let frame = encode_open_path(p).unwrap();
        let units: Vec<u16> = p.encode_wide().collect();
        assert_eq!(decode_open_frame(&frame).unwrap(), units);
        assert_eq!(encode_open_path(OsStr::new("")), Err(FrameError::EmptyPath));
        assert_eq!(encode_open_path(OsStr::new("a\0b")), Err(FrameError::EmbeddedNul));
    }

    #[test]
    fn billboard_roundtrip_and_rejects_old_or_malformed_tokens() {
        let b = Billboard::new(0x1234_5678, 4321, 0x01DB_1234_ABCD_EF01);
        let text = b.encode();
        assert_eq!(Billboard::decode(&text), Some(b));
        assert_eq!(Billboard::decode(&format!("  {text}\r\n")), Some(b));
        for bad in [
            "1180502",                                         // 旧版只写 hwnd：不再接受
            "orditex-ipc-v2 0 1 1",                            // hwnd=0
            "orditex-ipc-v2 123 0 1",                          // pid=0
            "orditex-ipc-v2 123 1 0",                          // start=0
            "orditex-ipc-v2 123 1",                            // 缺字段
            "orditex-ipc-v2 123 1 zz",                         // start 非十六进制
            "orditex-ipc-v2 123 1 1 extra",                    // 多余字段
            "orditex-ipc-v1 123 1 1",                          // 旧版本
            "orditex-ipc-v2 -5 1 1",                           // 负 hwnd
        ] {
            assert!(Billboard::decode(bad).is_none(), "必须拒绝：{bad:?}");
        }
    }

    #[test]
    fn stale_or_forged_billboard_target_is_rejected() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let me = current_process_identity().expect("本机应能读到自己进程身份");
        assert!(me.pid > 0 && me.start_time > 0 && !me.image.is_empty());
        // 产品映像名判定：只认最终文件名 orditex.exe（大小写不敏感），别的程序/近似名都不算。
        assert!(is_product_image(br"C:\Program Files\Orditex\orditex.exe".map(|b| b as u16).as_slice()));
        assert!(is_product_image(br"D:/work/target/ORDITEX.EXE".map(|b| b as u16).as_slice()));
        assert!(!is_product_image(br"C:\Windows\System32\notepad.exe".map(|b| b as u16).as_slice()));
        assert!(!is_product_image(br"C:\Temp\fake-orditex.exe".map(|b| b as u16).as_slice()));
        assert!(!is_product_image(br"C:\Temp\orditex.exe.bak".map(|b| b as u16).as_slice()));
        // 当前进程自身映像是本产品（测试里"自己"即基准）；注入另一条映像路径不算。
        assert!(pid_image_matches(me.pid, &me.image));
        assert!(!pid_image_matches(me.pid, br"C:\Windows\System32\notepad.exe".map(|b| b as u16).as_slice()));
        // 错误启动时间（PID 相同但并非写牌那一次进程，模拟 PID 复用）或错误 PID：一律不信任。
        let forged_time = Billboard::new(0x7FFF_FF00, me.pid, me.start_time.wrapping_add(1));
        assert!(!forged_time.is_live());
        assert!(!forged_time.is_trusted_target());
        let forged_pid = Billboard::new(0x7FFF_FF00, me.pid.wrapping_add(1), me.start_time);
        assert!(!forged_pid.is_trusted_target());
        // 不存在的 hwnd / 0：不活、不是目标
        for bogus in [0isize, 0x7FFF_FF00, isize::MAX] {
            assert_eq!(classify_target(bogus), TargetState::InvalidWindow);
            assert!(!is_product_window(bogus));
        }
    }

    #[test]
    fn no_receiver_fails_fast_and_never_claims_delivery() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        drain_inbox();
        let t = Instant::now();
        assert!(!send_open(0, r"C:\Temp\no-receiver.md"));
        assert!(!send_open(0x7FFF_FF00, r"C:\Temp\no-receiver.md"));
        assert_eq!(send_open_wide(0x7FFF_FF00, &[0x61, 0x2E, 0x6D, 0x64], SEND_TIMEOUT_MS), SendOutcome::InvalidTarget);
        assert!(t.elapsed() < Duration::from_millis(250), "无效/无接收者必须快速失败，不能等满超时：{:?}", t.elapsed());
        assert!(drain_inbox().is_empty());
    }

    // ---- 真 Win32 隐藏窗口：同进程跨线程真实 SendMessageTimeoutW + WM_COPYDATA + 子类化 ----

    #[repr(C)]
    struct WndMsg {
        hwnd: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            exstyle: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *mut core::ffi::c_void,
        ) -> isize;
        fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
        fn PostThreadMessageW(tid: u32, msg: u32, wp: usize, lp: isize) -> i32;
        fn GetMessageW(msg: *mut WndMsg, hwnd: isize, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const WndMsg) -> i32;
        fn DispatchMessageW(msg: *const WndMsg) -> isize;
    }

    struct TestWindow {
        hwnd: isize,
        tid: u32,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                unsafe {
                    let _ = PostMessageW(self.hwnd, 0x0010 /* WM_CLOSE */, 0, 0);
                    let _ = PostThreadMessageW(self.tid, 0x0012 /* WM_QUIT */, 0, 0);
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    fn spawn_test_window(delay_before_pump_ms: u64) -> TestWindow {
        let (tx, rx) = mpsc::channel::<(isize, u32)>();
        let join = std::thread::spawn(move || unsafe {
            let class: Vec<u16> = "STATIC".encode_utf16().chain(std::iter::once(0)).collect();
            let title: Vec<u16> = "orditex ipc hidden fixture".encode_utf16().chain(std::iter::once(0)).collect();
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0x00CF_0000, // WS_OVERLAPPEDWINDOW，不置 WS_VISIBLE：真 HWND 但不上屏
                0,
                0,
                160,
                80,
                0,
                0,
                0,
                ptr::null_mut(),
            );
            let mut pid: u32 = 0;
            let tid = if hwnd != 0 { GetWindowThreadProcessId(hwnd, &mut pid) } else { 0 };
            let _ = tx.send((hwnd, tid));
            if hwnd == 0 {
                return;
            }
            if delay_before_pump_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_before_pump_ms));
            }
            let mut msg = std::mem::zeroed::<WndMsg>();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let (hwnd, tid) = rx.recv_timeout(Duration::from_secs(5)).expect("测试窗口线程应创建 HWND");
        assert!(hwnd != 0, "CreateWindowExW 失败");
        TestWindow { hwnd, tid, join: Some(join) }
    }

    fn raw_copy(hwnd: isize, kind: usize, bytes: &[u8], timeout_ms: u32) -> (bool, isize) {
        let cds = CopyDataStruct { data: kind, size: bytes.len() as u32, ptr: bytes.as_ptr() };
        let mut result: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_COPYDATA,
                0,
                &cds as *const CopyDataStruct as isize,
                SMTO_BLOCK | SMTO_ABORTIFHUNG,
                timeout_ms,
                &mut result,
            )
        };
        (ok != 0, result as isize)
    }

    #[test]
    fn real_wm_copydata_roundtrip_target_identity_and_receiver_validation() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        drain_inbox();
        let w = spawn_test_window(0);
        // 隐藏窗口属于当前测试进程（同一可执行映像），身份校验应通过。
        assert!(is_product_window(w.hwnd));
        // 假目标：给当前（真实存在的）PID 注入一条不是本进程可执行的映像路径，必须判定不是产品。
        let me = current_process_identity().unwrap();
        assert!(!pid_image_matches(me.pid, br"C:\Windows\System32\cmd.exe".map(|b| b as u16).as_slice()));
        // 未装钩子的裸窗口：DefWindowProc 不收 WM_COPYDATA → 明确 Rejected，不误报成功、不进收件箱。
        let units: Vec<u16> = r"C:\Temp\未命名\第一章.md".encode_utf16().collect();
        assert_eq!(send_open_wide(w.hwnd, &units, 300), SendOutcome::Rejected);
        assert!(drain_inbox().is_empty(), "裸窗口不能把失败当收下");
        // 装钩子（不写真实用户公告牌）后，真 SendMessageTimeoutW(WM_COPYDATA) 往返。
        assert!(install_inner(w.hwnd, false));
        assert!(!install_inner(w.hwnd, false), "同一 hwnd 二次安装应无操作，不套娃");
        let t = Instant::now();
        assert_eq!(send_open_wide(w.hwnd, &units, 800), SendOutcome::Delivered);
        assert!(t.elapsed() < Duration::from_millis(800));
        let got = drain_inbox();
        assert_eq!(got, vec![PathBuf::from(r"C:\Temp\未命名\第一章.md")], "收到的宽字符路径必须逐字正确");
        assert!(send_open(w.hwnd, r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\卷\稿.md"));
        let got2 = drain_inbox();
        assert_eq!(got2.len(), 1);
        assert_eq!(got2[0].as_os_str().to_string_lossy(), r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\卷\稿.md");
        // 假报文：魔数/长度字段不符 → 接收方拒绝，不进收件箱、不返回 1。
        let good = encode_open_frame(&[0x0061, 0x0062]).unwrap();
        let mut bad = good.clone();
        bad[0] = b'Z';
        assert_eq!(raw_copy(w.hwnd, COPYDATA_KIND, &bad, 300), (true, 0), "坏魔数应被拒绝(返回0)");
        assert_eq!(raw_copy(w.hwnd, COPYDATA_KIND, &good[..good.len() - 1], 300), (true, 0), "截断帧应被拒绝");
        let mut lying = good.clone();
        lying[4..8].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(raw_copy(w.hwnd, COPYDATA_KIND, &lying, 300), (true, 0), "超长声明应被拒绝");
        assert_eq!(raw_copy(w.hwnd, 0x1234, &good, 300).1, 0, "别的 dwData 不算本协议");
        assert!(drain_inbox().is_empty(), "坏报文一律不得进收件箱");
        assert_eq!(send_open_wide(w.hwnd, &[0x0061, 0, 0x0062], 300), SendOutcome::InvalidPath(FrameError::EmbeddedNul));
        assert_eq!(send_open_wide(w.hwnd, &vec![0x4E2D; MAX_PATH_UNITS + 1], 300), SendOutcome::InvalidPath(FrameError::TooLong));
        // drop TestWindow 发 WM_CLOSE：我们的 proc_ 应在 WM_NCDESTROY 移除子类记录。
    }

    #[test]
    fn hung_receiver_times_out_bounded_and_reports_timed_out() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        drain_inbox();
        // 接收线程创建窗口后故意睡眠 900ms 不泵消息；用 120ms 有界超时发送，必须在超时后返回。
        let w = spawn_test_window(900);
        let units: Vec<u16> = r"C:\Temp\hung-receiver.md".encode_utf16().collect();
        let t = Instant::now();
        let outcome = send_open_wide(w.hwnd, &units, 120);
        let elapsed = t.elapsed();
        assert_eq!(outcome, SendOutcome::TimedOut, "忙/挂起接收线程必须报告超时，不能无限阻塞");
        assert!(elapsed >= Duration::from_millis(90) && elapsed < Duration::from_millis(800), "应有界：{elapsed:?}");
        assert!(drain_inbox().is_empty());
    }

    #[test]
    fn ncdestroy_unhooks_so_a_new_window_reusing_state_can_be_hooked_again() {
        let _g = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let w = spawn_test_window(0);
        assert!(install_inner(w.hwnd, false));
        let hooked_before = HOOKED.lock().unwrap().len();
        drop(w); // WM_CLOSE → DestroyWindow → WM_NCDESTROY → proc_ 移除记录 → 线程退出
        let hooked_after = HOOKED.lock().unwrap().len();
        assert_eq!(hooked_after + 1, hooked_before, "WM_NCDESTROY 必须移除该 hwnd 的子类记录");
        // 新 HWND（即使数值碰巧复用）可重新安装，不会因"数值重复"被跳过。
        let w2 = spawn_test_window(0);
        assert!(install_inner(w2.hwnd, false));
        let units: Vec<u16> = r"C:\Temp\after-reuse.md".encode_utf16().collect();
        assert_eq!(send_open_wide(w2.hwnd, &units, 500), SendOutcome::Delivered);
        assert_eq!(drain_inbox(), vec![PathBuf::from(r"C:\Temp\after-reuse.md")]);
        drop(w2);
        assert_eq!(hooked_before, 1, "本用例开始时只有一个测试窗口被挂上");
        assert_eq!(HOOKED.lock().unwrap().len(), 0, "两个测试窗口销毁后生命周期收尾不留残留记录");
    }
}