//! Windows 窗口微调（A4：仅 Windows）
//! 目标：无边框 + DWM 圆角（抗锯齿） + DWM 阴影。
//! 做法：winit 的无边框窗口是 WS_POPUP，DWM 不会给圆角；
//! 所以把 WS_THICKFRAME|WS_CAPTION 加回去，再用 DwmExtendFrameIntoClientArea(-1)
//! 把标题栏"玻璃化"吞掉，于是看不到原生标题栏，但保留 DWM 圆角与阴影。
#![allow(non_snake_case)]

use core::ffi::c_void;

#[repr(C)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn ReleaseCapture() -> i32;
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn IsWindow(hwnd: isize) -> i32;
    fn GetDoubleClickTime() -> u32;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, pv: *const c_void, cb: u32) -> i32;
    fn DwmGetWindowAttribute(hwnd: isize, attr: u32, pv: *mut c_void, cb: u32) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const Margins) -> i32;
    fn DwmIsCompositionEnabled(enabled: *mut i32) -> i32;
}

/// `ORDITEX_POLISH_LOG=1` 时把圆角这条链上的每一步写进 `orditex-polish.log`。
///
/// 为什么要有它：圆角是**系统画**的，PrintWindow 截不到（DWM 合成之后才有那圈弧），
/// 所以「有没有调对」只能靠日志 + 屏幕抓图两头对。
fn polish_log(msg: &str) {
    use std::io::Write;
    if std::env::var_os("ORDITEX_POLISH_LOG").is_none() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-polish.log") {
        let _ = writeln!(f, "{msg}");
    }
}

const GWL_STYLE: i32 = -16;
const WS_POPUP: u32 = 0x8000_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const SW_SHOW: i32 = 5;

const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_FRAMECHANGED: u32 = 0x0020;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: u32 = 2;
const DWMWA_BORDER_COLOR: u32 = 34;
// 边框色交给 DWM 画：由主题给出（COLORREF = 0x00BBGGRR），深浅两套各自不同

// ---- 按"标题结尾"找窗口 ----
//
// 窗口标题跟着文档变（`chapter-01.md — orditex`），精确匹配只在未命名文档时成立。
// 单实例要把"已经有窗口的那个 orditex"提上来，必须能按结尾认出来。

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(cb: unsafe extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
    fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowRect(hwnd: isize, r: *mut Rect4) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
}

struct SuffixSearch {
    needle: String,
    found: isize,
}

unsafe extern "system" fn suffix_cb(hwnd: isize, lparam: isize) -> i32 {
    let st = unsafe { &mut *(lparam as *mut SuffixSearch) };
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1; // 继续找下一个
    }
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n > 0 {
        let title = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        if title.ends_with(&st.needle) {
            st.found = hwnd;
            return 0; // 找到就停
        }
    }
    1
}

/// NAT-M03：原生移动启动前的纯门控（可无头单测）。只有窗口有效、物理左键确实按下、没有在途移动时才允许。
pub fn native_move_gate(window_ok: bool, left_button_down: bool, in_flight: bool) -> bool { window_ok && left_button_down && !in_flight }
static NATIVE_MOVE_IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 批 D / NAT-M03：原生标题栏移动改为**帧外异步投递**。
/// 旧实现从 egui UI 闭包深处同步 `SendMessageW(WM_NCLBUTTONDOWN)`；DefWindowProc 的模态移动循环会阻塞到松开左键，
/// 期间重入 winit/WndProc observer 时外层仍持有 `&mut App`/`&mut Ui`，是真实重入与别名风险。
/// 现在：先验 `IsWindow(hwnd)` 与 `GetAsyncKeyState(VK_LBUTTON)`，用原子 in-flight 防重复投递，`ReleaseCapture` 后
/// `PostMessageW` 立即返回；目标窗口在自己的消息处理阶段进入原生移动循环，此时本帧 UI 已结束、不持任何借用。
/// 后台轻量观察线程只等到左键松开即释放 in-flight 门（不接触任何 UI 状态）。返回 true 仅代表消息成功入队，不代表拖动已完成。
pub fn begin_native_move(hwnd: isize) -> bool {
    if hwnd == 0 { return false; }
    let window_ok = unsafe { IsWindow(hwnd) != 0 };
    let left_down = (unsafe { GetAsyncKeyState(1) } as u16 & 0x8000) != 0;
    let in_flight = NATIVE_MOVE_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst);
    if !native_move_gate(window_ok, left_down, in_flight) { return false; }
    if NATIVE_MOVE_IN_FLIGHT.compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_err() { return false; }
    const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    const HTCAPTION: usize = 2;
    unsafe { ReleaseCapture(); }
    let posted = unsafe { PostMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION, 0) } != 0;
    if !posted { NATIVE_MOVE_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst); return false; }
    // 松键（或远程桌面/输入法取消导致按键不再为下）后释放门；若系统未消费消息也不永久卡门。
    let _ = std::thread::Builder::new().name("orditex-native-move-gate".into()).spawn(|| {
        loop {
            let down = (unsafe { GetAsyncKeyState(1) } as u16 & 0x8000) != 0;
            if !down { break; }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        NATIVE_MOVE_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
    });
    true
}

/// 系统双击时间（毫秒）与距离阈值：自绘标题栏用来识别第二击，双击时不重复启动原生移动循环。
pub fn double_click_ms() -> u64 { let v = unsafe { GetDoubleClickTime() }; if v == 0 { 500 } else { v as u64 } }
pub fn double_click_distance_px() -> f32 { let x = unsafe { GetSystemMetrics(36) }; if x <= 0 { 6.0 } else { x as f32 } }

/// Move a window without activating it or changing its size (used by the titlebar drag worker).
pub fn move_window_to(hwnd: isize, x: i32, y: i32) -> bool {
    if hwnd == 0 { return false; }
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
    unsafe { SetWindowPos(hwnd, 0, x, y, 0, 0, 0x0001 | 0x0004 | 0x0010) != 0 }
}

/// Frame-independent titlebar dragging. Captures only scalar HWND/cursor coordinates; the worker never
/// touches app state. Each poll moves the window to (current global cursor - press offset), so temporary
/// scheduling delays catch up instead of losing motion. Exits when the left button is released.
pub fn begin_cursor_drag(hwnd: isize) -> bool {
    if hwnd == 0 { return false; }
    let (Some((cx, cy, down)), Some((wx, wy, _, _))) = (cursor_screen_points(1.0), window_rect(hwnd)) else { return false; };
    if !down { return false; }
    let (sx, sy) = (cx.round() as i32, cy.round() as i32);
    std::thread::Builder::new().name("orditex-titlebar-drag".into()).spawn(move || {
        loop {
            let (cx, cy, down) = match cursor_screen_points(1.0) { Some(v) => v, None => break };
            if !down { break; }
            let nx = wx + (cx.round() as i32 - sx);
            let ny = wy + (cy.round() as i32 - sy);
            if let Some((l, t, _, _)) = window_rect(hwnd) {
                if l != nx || t != ny { let _ = move_window_to(hwnd, nx, ny); }
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }).is_ok()
}

pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    if hwnd == 0 {
        return None;
    }
    let mut r = Rect4 { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { GetWindowRect(hwnd, &mut r) };
    if ok == 0 {
        return None;
    }
    Some((r.left, r.top, r.right, r.bottom))
}

/// 某个进程的**所有**可见顶层窗口（标题, hwnd）。真机验收用（DS-05 / ST-22）。
pub fn windows_of_pid(pid: u32) -> Vec<(isize, String)> {
    struct Ctx {
        pid: u32,
        out: Vec<(isize, String)>,
    }
    unsafe extern "system" fn cb(hwnd: isize, lp: isize) -> i32 {
        let ctx = unsafe { &mut *(lp as *mut Ctx) };
        let mut owner: u32 = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        if owner != ctx.pid {
            return 1;
        }
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 {
            ctx.out.push((hwnd, String::from_utf16_lossy(&buf[..n as usize])));
        }
        1
    }
    let mut ctx = Ctx { pid, out: Vec::new() };
    unsafe { EnumWindows(cb, &mut ctx as *mut Ctx as isize) };
    ctx.out
}

/// 这个 hwnd 现在还是不是一个有效窗口（进程重启后旧 hwnd 会失效，甚至被复用）。
pub fn is_window(hwnd: isize) -> bool {
    unsafe extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
    }
    hwnd != 0 && unsafe { IsWindow(hwnd) } != 0
}

/// 找标题以 `suffix` 结尾（不区分大小写）的可见顶层窗口；没有返回 0。
pub fn find_window_suffix(suffix: &str) -> isize {
    let mut st = SuffixSearch { needle: suffix.to_lowercase(), found: 0 };
    unsafe {
        EnumWindows(suffix_cb, &mut st as *mut SuffixSearch as isize);
    }
    st.found
}

// ---- 屏幕尺寸（启动时把窗口夹进屏幕） ----

#[repr(C)]
struct Rect4 {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, win_ini: u32) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetDeviceCaps(hdc: isize, index: i32) -> i32;
}

const SPI_GETWORKAREA: u32 = 0x0030;
const LOGPIXELSX: i32 = 88;

/// 系统 DPI 比例（150% → 1.5）。
fn system_scale() -> f32 {
    let hdc = unsafe { GetDC(0) };
    if hdc == 0 {
        return 1.0;
    }
    let dpi = unsafe { GetDeviceCaps(hdc, LOGPIXELSX) };
    unsafe { ReleaseDC(0, hdc) };
    // DPI 虚拟化下 hdc 可能报 96：按"至少 1.0"兜底，宁可窗口小一点也不能超出屏幕
    if dpi <= 0 { 1.0 } else { (dpi as f32 / 96.0).clamp(1.0, 4.0) }
}


// ---- 真光标位置（拖出来的窗口要跟着它走） ----

#[repr(C)]
struct PointI {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetCursorPos(p: *mut PointI) -> i32;
    fn GetAsyncKeyState(vk: i32) -> i16;
}

const VK_LBUTTON: i32 = 0x01;

/// 鼠标在**屏幕**上的位置（换算成 egui 的点）+ 左键是否按着。
///
/// 为什么不用 egui 的指针状态：拖标签甩出一个窗口时，"按下"发生在主窗口，
/// 指针很快就落到新窗口上了 —— 两个视口各只拿到一半事件，谁都算不准。
/// 直接问系统最准，而且这是纯读操作（不需要 SendInput，私有桌面上也能用）。
pub fn cursor_screen_points(ppp: f32) -> Option<(f32, f32, bool)> {
    let mut p = PointI { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return None;
    }
    // 高位为 1 表示当前按着
    let down = unsafe { GetAsyncKeyState(VK_LBUTTON) } < 0;
    let ppp = if ppp > 0.0 { ppp } else { 1.0 };
    Some((p.x as f32 / ppp, p.y as f32 / ppp, down))
}

/// 系统光标的**物理**屏幕坐标 + 本窗口的物理矩形（排查 DPI 坐标错位用）。
pub fn cursor_and_window_rect(hwnd: isize) -> Option<(f32, f32, f32, f32, f32, f32)> {
    let mut p = PointI { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return None;
    }
    let mut r = Rect4 { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
        return None;
    }
    Some((
        p.x as f32,
        p.y as f32,
        r.left as f32,
        r.top as f32,
        r.right as f32,
        r.bottom as f32,
    ))
}

/// 主显示器**工作区**（扣掉任务栏）的尺寸，单位是 egui 的**逻辑点**。
///
/// 为什么需要它：窗口宽度按点给（`with_inner_size([1280, 800])`），150% 缩放下就是
/// 1920×1200 物理像素——比一块 1280×800 的屏幕还大，用户看到的是"窗口右半边和下半截
/// 都在屏幕外面"。启动时用它夹一下，窗口一定完整可见。
pub fn screen_points() -> (f32, f32) {
    let mut r = Rect4 { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut Rect4 as *mut c_void, 0)
    };
    let (w_px, h_px) = if ok != 0 && r.right > r.left && r.bottom > r.top {
        ((r.right - r.left) as f32, (r.bottom - r.top) as f32)
    } else {
        (1280.0, 800.0)
    };
    let s = system_scale();
    (w_px / s, h_px / s)
}

/// 把想要的窗口尺寸夹进屏幕（留出边距），并且不小于 `min`。
pub fn fit_window(want: (f32, f32), min: (f32, f32)) -> (f32, f32) {
    let (sw, sh) = screen_points();
    let margin = 24.0;
    let w = want.0.min((sw - margin).max(min.0)).max(min.0);
    let h = want.1.min((sh - margin).max(min.1)).max(min.1);
    (w, h)
}

fn hwnd_of(title: &str) -> isize {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { FindWindowW(core::ptr::null(), wide.as_ptr()) }
}

/// 首帧调用：把窗口变成「DWM 圆角 + 阴影，但看不到原生标题栏」的形态。
///
/// **返回这个窗口的 hwnd**（0 = 没找到）。主窗口的 hwnd 必须在这里认下来记住：
/// 拆出去的窗口标题同样是 `<文档> — orditex`，运行中再按标题现查会认成子窗口。
pub fn polish(title: &str) -> isize {
    let hwnd = hwnd_of(title);
    if hwnd == 0 {
        return 0;
    }
    unsafe {
        // 1) 补回可被 DWM 装饰的样式（否则 WS_POPUP 不会被圆角）
        let style = WS_POPUP | WS_THICKFRAME | WS_CAPTION | WS_SYSMENU;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        // 2) 把整圈边框玻璃化：原生标题栏被吞进客户区 → 不可见
        let m = Margins { left: -1, right: -1, top: -1, bottom: -1 };
        DwmExtendFrameIntoClientArea(hwnd, &m);
        // 3) DWM 圆角 + 去掉 1px 系统描边（我们自己在 UI 里画了一圈）
        let round: u32 = DWMWCP_ROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as *const c_void, 4);
        let border: u32 = crate::theme::edge_colorref();
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const u32 as *const c_void, 4);
        // 4) 让样式变更立即生效（否则要等下次 resize）
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
    }
    // IME 第二轮：给主窗口装只读 WM_IME_* 观察者（按 hwnd 去重；只链回原窗口过程，不改消息）。
    crate::ime::watch_hwnd(hwnd);
    hwnd
}



/// 找**本进程**里标题精确等于 `title`、且不是 `main` 的那个窗口。
///
/// 拆出去的窗口标题是 `<文档> — orditex`，和主窗口可能撞（同一份文档开两次）。
/// 所以按"排除主窗口"来认，别用 `FindWindowW` 按标题瞎找。
pub fn find_other_window(title: &str, main: isize) -> isize {
    struct Ctx<'a> {
        needle: &'a str,
        main: isize,
        found: isize,
    }
    unsafe extern "system" fn cb(hwnd: isize, lparam: isize) -> i32 {
        let c = unsafe { &mut *(lparam as *mut Ctx) };
        if hwnd == c.main || unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        // **不能要求标题完全相同**：脏标签的标题前面会多一个 `●`（`● bold.md — orditex`），
        // 精确相等就永远匹配不上 → polish_child 返回 false → 拆出去的窗口没圆角
        // （用户报"拖出新窗口仍缺四周圆角"，2026-12-14 复现确认）。
        let text = if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() };
        // 找孩子的时候把**枚举到的每个窗口**都记下来：返回 0 时才能看出到底是
        // 「标题对不上」还是「窗口还没建出来」还是「被当成主窗口排除了」。
        polish_log(&format!("enum hwnd={hwnd} title={text:?} main={} needle={:?}", c.main, c.needle));
        if !text.is_empty() && (text == c.needle || (!c.needle.is_empty() && text.contains(c.needle))) {
            c.found = hwnd;
            return 0;
        }
        1
    }
    let mut c = Ctx { needle: title, main, found: 0 };
    unsafe { EnumWindows(cb, &mut c as *mut Ctx as isize) };
    c.found
}

/// 【旧口径，UI-26 起不再由 app 调用】按标题找到拆出去的窗口再补圆角。
///
/// 真机上这条会认错窗口（子窗口标题也以 `— orditex` 结尾、新窗口标题栏画出来之前标题是空的），
/// 现在拆窗走 `polish_hwnd(hwnd)`，hwnd 由 `app.rs::polish_child_once` 按「新出现的本进程窗口」认领。
/// 这个函数留着是因为标题匹配对**单实例转发**那条路仍然有用。
///
/// 和 `polish` 的区别只有一条：这里的 `SWP_FRAMECHANGED` 之后**立刻把当前外框尺寸写回去**。
/// 主窗口上踩过的坑是"重设 GWL_STYLE 之后窗口缩成 16×16"——那次就是尺寸没写回，
/// 系统按新样式重算了非客户区。这里显式给回原尺寸，最坏也就是差几个像素。
pub fn polish_child(title: &str, main: isize) -> bool {
    // 见上面的说明：拆窗已经改成按 hwnd 补（`polish_hwnd`），这条是标题兜底。
    let hwnd = find_other_window(title, main);
    if hwnd == 0 {
        polish_log(&format!("child 没找到：title={title:?} main={main}"));
        return false;
    }
    polish_hwnd(hwnd)
}

/// 给**指定的** hwnd 补 DWM 圆角/阴影/描边。
///
/// 拆出去的窗口必须走这条：按标题找窗口在真机上会认错（子窗口标题也以 `— orditex` 结尾，
/// 而且新窗口在标题栏画出来之前 `GetWindowTextW` 还是空串）。
/// 认哪个 hwnd 由调用方按「新出现的本进程窗口」决定，见 `app.rs::polish_child_once`。
pub fn polish_hwnd(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        let mut r = Rect4 { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(hwnd, &mut r) == 0 {
            polish_log(&format!("child hwnd={hwnd} GetWindowRect 失败"));
            return false;
        }
        let (w, h) = ((r.right - r.left).max(200), (r.bottom - r.top).max(120));
        // 两条都得注意：
        // 1. **不能整串替换**：SetWindowLongPtrW(GWL_STYLE, …) 是覆盖，会把 WS_VISIBLE
        //    一起抹掉——窗口还在，但用户看不见（实测：子窗口 vis=False）。
        // 2. **必须把 WS_POPUP 去掉**：DWM 不给 WS_POPUP 窗口做圆角
        //    （winit 的无边框窗口就是这么建的，主窗口的 polish 也靠去掉它才有圆角）。
        //    只 OR 不清，子窗口就一直是方角——用户实测报的就是这个。
        let old = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let style = (old & !WS_POPUP)
            | WS_THICKFRAME
            | WS_CAPTION
            | WS_SYSMENU
            | WS_CLIPCHILDREN
            | WS_CLIPSIBLINGS
            | WS_VISIBLE;
        // ---- 顺序是这条 bug 的关键 ----
        // `SetWindowLongPtrW(GWL_STYLE)` 和 `SetWindowPos(SWP_FRAMECHANGED)` 都会让
        // 系统**重算非客户区**，DWM 的窗口属性（圆角/描边色）跟着被重置。
        // 以前的顺序是「设样式 → 设圆角 → FRAMECHANGED」：最后那一步把刚设好的圆角抹掉了，
        // 于是屏幕上永远是直角（用户两次报「拆窗仍缺圆角」）。
        // 正确顺序：改样式 → 玻璃化 → FRAMECHANGED/ShowWindow **之后**再设 DWM 属性。
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        let m = Margins { left: -1, right: -1, top: -1, bottom: -1 };
        let hr_frame = DwmExtendFrameIntoClientArea(hwnd, &m);
        // 顺序（这是这条 bug 的根因）：改样式 + FRAMECHANGED **之后**再设 DWM 属性
        SetWindowPos(hwnd, 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED);
        ShowWindow(hwnd, SW_SHOW);

        // DWM 属性放最后；先确认合成开着（关着的时候圆角一律不生效）
        let mut composed: i32 = 0;
        let hr_comp = DwmIsCompositionEnabled(&mut composed);
        let round: u32 = DWMWCP_ROUND;
        let hr_round = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const u32 as *const c_void,
            4,
        );
        let border: u32 = crate::theme::edge_colorref();
        let hr_border = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const u32 as *const c_void, 4);
        // 回读一次：属性真的挂在窗口上了吗（HRESULT=0 也可能是被后续消息吃掉）
        let mut back: u32 = 99;
        let hr_get = DwmGetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &mut back as *mut u32 as *mut c_void,
            4,
        );
        let after = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        polish_log(&format!(
            "child hwnd={hwnd} rect={},{} {}x{} style {old:#010x} -> {after:#010x} (want {style:#010x}) extframe_hr={hr_frame} compose_hr={hr_comp} composed={composed} round_hr={hr_round} border_hr={hr_border} get_corner_hr={hr_get} corner={back}",
            r.left, r.top, w, h
        ));
    }
    // IME 第二轮：拆出去的窗口也装同一套只读观察者（按 hwnd 去重）。
    crate::ime::watch_hwnd(hwnd);
    true
}

/// 只更新 DWM 边框色（切主题时用）。
///
/// **不要在这里重设窗口样式**：`polish()` 里那套 `SetWindowLongPtrW(GWL_STYLE)` +
/// `SetWindowPos(SWP_FRAMECHANGED)` 只在启动时安全；运行中再调一次，winit 的尺寸会被
/// 系统重算，窗口直接缩成 16×16（用户实测：切主题后"进程还在但窗口没了"）。
pub fn set_border_color(title: &str) {
    let hwnd = hwnd_of(title);
    if hwnd == 0 {
        return;
    }
    let border: u32 = crate::theme::edge_colorref();
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const u32 as *const c_void,
            4,
        );
    }
}

/// 按标题找窗口句柄（0 = 没找到）。
///
/// G5 单实例要把"已经开着的那个窗口"提到前台，靠的就是这个；
/// 声明在这里而不是 single.rs，是为了 FindWindowW 只有一处定义。
pub fn find_window(title: &str) -> isize {
    hwnd_of(title)
}

/// F-10（真机修正）：Ctrl+V 的位图粘贴。
///
/// egui-winit 把 Ctrl+V 当成粘贴命令吞掉：剪贴板里没有文本时连 `Event::Paste` 都不发，
/// egui 侧也收不到 `Key::V` 事件，所以只能直接问系统当前按键状态。
/// 返回 `(V 是否按下, Ctrl 是否按下)`。
pub fn v_pressed_with_ctrl() -> (bool, bool) {
    #[cfg(windows)]
    unsafe {
        let v = (GetAsyncKeyState(0x56) as u16 & 0x8000) != 0;
        let c = (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0;
        (v, c)
    }
    #[cfg(not(windows))]
    {
        (false, false)
    }
}
