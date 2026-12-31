//! 直接读 Windows IME 的组合串。
//!
//! 为什么不用 winit 的 IME 事件：实测在用户机器上 `Ime::Preedit` / `Ime::Commit`
//! **一次都没到过**（日志里 0 次），而 `ViewportCommand::IMEAllowed(true)` 和
//! 每帧上报光标矩形都是正常的。也就是 winit → egui 这条通路上组合串丢了。
//!
//! 这里绕开它，直接 `ImmGetCompositionStringW(GCS_COMPSTR)` 轮询：
//! - **只读预编辑串用于显示**（最终上屏文字系统会以正常文本送进来，那条路是通的）
//! - 点别处时 `ImmNotifyIME(NI_COMPOSITIONSTR, CPS_CANCEL)` 主动结束组合
//!
//! ## NAT-M01（2026-12-16）：多视口隔离
//!
//! 以前 OS 观察状态（组合中/开始结束序号）、VK_PROCESSKEY 队列、预编辑轮询、候选窗坐标缓存
//! 全是**一份进程级/线程级共享量**，IMM 上下文还总是 `GetActiveWindow()`。主窗与拆窗同线程同帧绘制时，
//! 主窗可能读到子窗的 HIMC、把子窗的预编辑写进共享 `app.ime_preedit`，或者拿主窗的客户区坐标去摆子窗候选。
//!
//! 现在：
//! - 每个原生窗口（HWND）拥有独立的 [`WindowImeState`]：组合态、开始/结束序号、keydown 队列、坐标缓存；
//!   `ImmGetContext(target)` / `ImmNotifyIME(target)` / `ImmSet*Window(target)` / `ClientToScreen(target)`
//!   全部显式使用**目标视口自己的 HWND**，不再问 `GetActiveWindow()`；
//! - 新调用点（app/editor 接线）用 `*_for(hwnd, …)`，或在绘制某视口的闭包里 `let _scope = ime::enter_target(hwnd);`
//!   让其中既有的 `set_position(x,y)` / `composition()` / `cancel_composition()` 自动路由到该 HWND；
//! - 旧的无 HWND API 保留给单窗口与既有测试：有作用域用作用域，没有才退回 `GetActiveWindow()`（兼容态）；
//! - 子类化记录处理 `WM_NCDESTROY`：链回原窗口过程并移除记录/该窗口状态，HWND 复用不会漏挂或读旧缓存。

use std::collections::VecDeque;

/// 原始 PROCESSKEY lParam 条目的标记位（低 32 位存 lParam）。虚拟键换算只在 UI 线程取队列时做。
pub const RAW_PROCESSKEY_FLAG: u64 = 1 << 32;

pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
pub const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
pub const WM_IME_COMPOSITION: u32 = 0x010F;
pub const GCS_COMPREADSTR_BIT: u32 = 0x0001;
pub const GCS_COMPSTR_BIT: u32 = 0x0008;
pub const VK_PROCESSKEY: usize = 0xE5;

/// 纯函数（真机日志归纳）：这一条窗口消息是否表示「输入法接管了一次按键」。
/// 只认 `WM_KEYDOWN` / `WM_SYSKEYDOWN` 且 `wParam == VK_PROCESSKEY(0xE5)`；
/// 普通 keydown（如组合结束后的 Backspace `wp=0x08`）、keyup、WM_CHAR 都不算。
pub fn is_ime_processkey_keydown(msg: u32, wp: usize) -> bool {
    matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && wp == VK_PROCESSKEY
}

/// 单个原生窗口（HWND）的 IME 观察状态机。**纯数据、无 FFI**，可直接多实例单测。
///
/// 每个窗口一份：一个窗口里的组合/按键/坐标变化绝不会写到另一个窗口的状态里。
#[derive(Debug, Clone, Default)]
pub struct WindowImeState {
    composing: bool,
    start_seq: u64,
    end_seq: u64,
    consumed: VecDeque<u64>,
    last_position: Option<(i32, i32)>,
    /// 搜狗 16.x 这类纯 TSF、完全不走 IMM 组合消息的输入法：它把按键包成
    /// `WM_KEYDOWN wp=VK_PROCESSKEY`，但从不发 `WM_IME_START/COMPOSITION/END`，
    /// IMM 的 `ImmGetCompositionStringW` 也永远读不到串（自带 `SoPY_Comp` 组合窗）。
    /// 一旦观察到这种「只有 PROCESSKEY、没有原生 IMM 组合」的特征，就不要再从 UI 线程
    /// 每帧轮询它的 HIMC——这些调用会进到输入法的进程内 DLL，搜狗偶尔卡住时会把整个
    /// 编辑器的消息循环一起拖住（用户反馈「打字隔一阵突然卡住，键盘/Backspace 都没反应」）。
    /// 看到任何原生 `WM_IME_STARTCOMPOSITION/COMPOSITION/ENDCOMPOSITION` 就清掉此标记，
    /// 微软拼音等标准输入法的 IMM 轮询/候选定位完全不受影响。
    tsf_processkey_only: bool,
    /// 该窗口是否见过任何原生 `WM_IME_STARTCOMPOSITION/COMPOSITION/ENDCOMPOSITION`。
    /// 一旦为真就永不再判为纯 TSF（微软拼音、混合型输入法始终保留 IMM 轮询）。
    ever_native_ime: bool,
}

impl WindowImeState {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn composing(&self) -> bool {
        self.composing
    }
    pub fn start_seq(&self) -> u64 {
        self.start_seq
    }
    pub fn end_seq(&self) -> u64 {
        self.end_seq
    }
    pub fn last_position(&self) -> Option<(i32, i32)> {
        self.last_position
    }
    pub fn consumed_len(&self) -> usize {
        self.consumed.len()
    }
    /// 是否已识别为「纯 TSF、只有 PROCESSKEY」的输入法（如搜狗 16.x）。
    pub fn tsf_processkey_only(&self) -> bool {
        self.tsf_processkey_only
    }
    /// 是否应跳过对该窗口的 IMM 轮询/候选窗写入。只在纯 TSF 且当前没有原生组合态时为真；
    /// 一旦收到原生组合消息（标准 IMM/微软拼音路径），立即恢复轮询。
    pub fn skip_imm_poll(&self) -> bool {
        self.tsf_processkey_only && !self.composing
    }

    /// OS 级开始组合。已经处于组合中（START 后补 COMPOSITION）不重复计开始。
    pub fn on_start(&mut self) {
        if !self.composing {
            self.composing = true;
            self.start_seq = self.start_seq.wrapping_add(1);
        }
    }

    /// `WM_IME_COMPOSITION` 的 lParam 位标志：带 COMPSTR/COMPREADSTR 才是"仍在写预编辑串"；
    /// 纯 RESULTSTR 是上屏结果不收尾也不当开始。
    pub fn on_composition(&mut self, flags: u32) {
        let chars = flags & (GCS_COMPSTR_BIT | GCS_COMPREADSTR_BIT);
        if chars != 0 && !self.composing {
            self.composing = true;
            self.start_seq = self.start_seq.wrapping_add(1);
        }
    }

    /// 输入法结束组合（即使开始没被观察到也会让结束序号自增，供退格守卫武装）。
    pub fn on_end(&mut self) {
        self.composing = false;
        self.end_seq = self.end_seq.wrapping_add(1);
    }

    /// 窗口失焦：清残留组合态；不计 END 序号（不是输入法结束组合，不该武装退格守卫）。
    pub fn on_kill_focus(&mut self) {
        self.composing = false;
    }

    pub fn enqueue_vk(&mut self, vk: u32) {
        if self.consumed.len() < 64 {
            self.consumed.push_back(vk as u64);
        }
    }

    pub fn enqueue_raw_lparam(&mut self, lp: isize) {
        if self.consumed.len() < 64 {
            self.consumed.push_back(RAW_PROCESSKEY_FLAG | (lp as u32 as u64));
        }
    }

    pub fn take_raw(&mut self) -> Vec<u64> {
        self.consumed.drain(..).collect()
    }

    /// 把一条到达本窗口的消息喂给状态机（只做内存状态更新；不在窗口过程里调用任何系统 API）。
    pub fn on_window_message(&mut self, msg: u32, wp: usize, lp: isize) {
        if is_ime_processkey_keydown(msg, wp) {
            self.enqueue_raw_lparam(lp);
            // 没有原生组合态时被 PROCESSKEY 接管：这是搜狗 TSF 的特征，记下以便跳过昂贵的 IMM 轮询。
            if !self.composing && !self.ever_native_ime {
                self.tsf_processkey_only = true;
            }
        }
        match msg {
            WM_IME_STARTCOMPOSITION => {
                // 原生 IMM 组合开始：不是「纯 PROCESSKEY」输入法，恢复轮询。
                self.ever_native_ime = true;
                self.tsf_processkey_only = false;
                self.on_start();
            }
            WM_IME_COMPOSITION => {
                // 任何原生组合消息都说明该窗口的输入法会走 IMM/标准事件路径，恢复轮询。
                self.ever_native_ime = true;
                self.tsf_processkey_only = false;
                self.on_composition(lp as u32);
            }
            WM_IME_ENDCOMPOSITION => {
                self.ever_native_ime = true;
                self.tsf_processkey_only = false;
                self.on_end();
            }
            WM_KILLFOCUS => self.on_kill_focus(),
            _ => {}
        }
    }

    /// 候选窗位置缓存：只有该窗口上次成功落点不是这里才需要再写 IME。
    pub fn wants_position(&self, x: i32, y: i32) -> bool {
        self.last_position != Some((x, y))
    }

    /// 记录一次成功写给该窗口的位置。只影响这一个窗口。
    pub fn remember_position(&mut self, x: i32, y: i32) {
        self.last_position = Some((x, y));
    }
}
#[cfg(windows)]
mod imp {
    use super::{
        WindowImeState, GCS_COMPREADSTR_BIT, GCS_COMPSTR_BIT, RAW_PROCESSKEY_FLAG, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
        WM_IME_STARTCOMPOSITION, WM_KILLFOCUS,
    };
    type Hwnd = isize;
    type Himc = isize;

    const GCS_COMPREADSTR: u32 = 0x0000;
    const GCS_COMPSTR: u32 = 0x0008;
    const NI_COMPOSITIONSTR: u32 = 0x0015;
    const CPS_CANCEL: u32 = 0x0004;
    const GWLP_WNDPROC: i32 = -4;
    const MAPVK_VSC_TO_VK_EX: u32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point { x: i32, y: i32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CompositionForm { style: u32, point: Point, area: Rect }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CandidateForm { index: u32, style: u32, point: Point, area: Rect }
    const CFS_POINT: u32 = 0x0002;
    const CFS_CANDIDATEPOS: u32 = 0x0040;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> Hwnd;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn ClientToScreen(hwnd: Hwnd, p: *mut Point) -> i32;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        fn CallWindowProcW(prev: isize, hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    }

    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmGetContext(hwnd: Hwnd) -> Himc;
        fn ImmReleaseContext(hwnd: Hwnd, himc: Himc) -> i32;
        fn ImmGetCompositionStringW(himc: Himc, index: u32, buf: *mut u16, len: u32) -> i32;
        fn ImmNotifyIME(himc: Himc, action: u32, index: u32, value: u32) -> i32;
        fn ImmSetCompositionWindow(himc: Himc, form: *const CompositionForm) -> i32;
        fn ImmSetCandidateWindow(himc: Himc, form: *const CandidateForm) -> i32;
    }

    fn os_log_enabled() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("ORDITEX_IME_LOG").is_some())
    }

    fn os_log(msg: &str) {
        if !os_log_enabled() {
            return;
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
            let _ = writeln!(f, "os-ime {msg}");
        }
    }

    fn env_flag(k: &str) -> bool {
        std::env::var_os(k).is_some()
    }

    // ======================================================== 每窗口状态注册表 + 线程路由

    /// 每个 HWND 一份 IME 观察状态（组合态、序号、keydown 队列、坐标缓存）。
    /// 与 OS_HOOKED 分开存：合成/单测登记的状态不会让 watch_hwnd 误以为已经装过子类。
    pub(super) static STATES: std::sync::Mutex<Vec<(isize, WindowImeState)>> = std::sync::Mutex::new(Vec::new());
    /// 每个被观察的 hwnd → 安装前的原窗口过程（按 hwnd 各记各的，不共用）。
    static OS_HOOKED: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());
    static LAST_POLL_TARGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(-1);

    fn with_state<R>(hwnd: isize, f: impl FnOnce(&mut WindowImeState) -> R) -> Option<R> {
        if hwnd <= 0 {
            return None;
        }
        let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, st)) = all.iter_mut().find(|(h, _)| *h == hwnd) {
            Some(f(st))
        } else {
            None
        }
    }

    fn state_or_insert<R>(hwnd: isize, f: impl FnOnce(&mut WindowImeState) -> R) -> Option<R> {
        if hwnd <= 0 {
            return None;
        }
        let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = all.iter().position(|(h, _)| *h == hwnd) {
            return Some(f(&mut all[pos].1));
        }
        all.push((hwnd, WindowImeState::new()));
        let idx = all.len() - 1;
        Some(f(&mut all[idx].1))
    }

    pub(super) fn drop_state(hwnd: isize) {
        if hwnd > 0 {
            STATES.lock().unwrap_or_else(|e| e.into_inner()).retain(|(h, _)| *h != hwnd);
        }
    }

    thread_local! {
        /// 旧单窗口/合成测试直接 `note_ime_consumed_key` 登记的队列（不绑定真实 HWND）。
        static IMPLICIT_KEYS: std::cell::RefCell<std::collections::VecDeque<u64>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
        /// 当前线程正在为哪个目标 HWND 绘制/处理输入（>0 有效）。由 `enter_target`/`with_target` 设置。
        static TARGET: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
        /// 旧 app 绘制拆窗时打开：仅影响**没有显式目标**的兼容调用。
        static SUPPRESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// RAII 目标视口作用域：drop 时恢复上一层目标（支持嵌套）。`!Send`，只能在本 UI 线程用。
    pub struct TargetScope {
        previous: isize,
        _not_send: std::marker::PhantomData<std::rc::Rc<()>>,
    }

    impl Drop for TargetScope {
        fn drop(&mut self) {
            TARGET.with(|t| t.set(self.previous));
        }
    }

    /// 进入「现在正在为 `hwnd` 这个视口绘制/读输入」的作用域。此后闭包内所有旧的无 HWND IME API
    /// （`set_position` / `composition` / `cancel_composition` / `os_composing` / `take_ime_consumed_keys`）
    /// 都只看这个 HWND 自己的上下文与状态，不再问 `GetActiveWindow()`。
    pub fn enter_target(hwnd: isize) -> TargetScope {
        let previous = TARGET.with(|t| t.replace(if hwnd > 0 { hwnd } else { 0 }));
        TargetScope { previous, _not_send: std::marker::PhantomData }
    }

    pub fn with_target<R>(hwnd: isize, f: impl FnOnce() -> R) -> R {
        let _scope = enter_target(hwnd);
        f()
    }

    /// 当前线程显式绑定的目标 HWND（无作用域返回 None）。
    pub fn current_target() -> Option<isize> {
        let h = TARGET.with(|t| t.get());
        if h > 0 { Some(h) } else { None }
    }

    fn active_hwnd() -> isize {
        unsafe { GetActiveWindow() }
    }

    // ======================================================== keydown 队列（每窗口独立）

    fn push_implicit(e: u64) {
        IMPLICIT_KEYS.with(|q| {
            let mut q = q.borrow_mut();
            if q.len() < 64 {
                q.push_back(e);
            }
        });
    }

    /// 记录一次「输入法已接管的 keydown」（旧 API）。显式目标作用域内会记到那个 HWND 自己的队列。
    pub fn note_ime_consumed_key(vk: u32) {
        if let Some(h) = current_target() {
            let _ = state_or_insert(h, |s| s.enqueue_vk(vk));
        } else {
            push_implicit(vk as u64);
        }
    }

    /// 窗口观察者只登记原始 lParam（旧 API，供无 HWND 的合成测试）。
    pub fn note_ime_raw_processkey(lp: isize) {
        push_implicit(RAW_PROCESSKEY_FLAG | (lp as u32 as u64));
    }

    /// 显式某个 HWND 的队列：登记一个已解析的虚拟键码（测试/诊断）。
    pub fn note_ime_consumed_key_for(hwnd: isize, vk: u32) {
        let _ = state_or_insert(hwnd, |s| s.enqueue_vk(vk));
    }

    /// 显式某个 HWND 的队列：登记窗口过程收到的原始 PROCESSKEY lParam（不在 WndProc 里换算）。
    pub fn note_ime_raw_processkey_for(hwnd: isize, lp: isize) {
        let _ = state_or_insert(hwnd, |s| s.enqueue_raw_lparam(lp));
    }

    unsafe fn resolve_processkey_vk(lp: isize) -> u32 {
        unsafe {
            let scan = ((lp as usize >> 16) & 0xFF) as u32;
            let ext = if (lp as usize) & (1 << 24) != 0 { 0xE000 } else { 0 };
            let mapped = MapVirtualKeyW(scan | ext, MAPVK_VSC_TO_VK_EX);
            if mapped != 0 { mapped } else { MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX) }
        }
    }

    fn resolve_raw(raw: Vec<u64>) -> Vec<u32> {
        let mut out = Vec::with_capacity(raw.len());
        for e in raw {
            if e & RAW_PROCESSKEY_FLAG != 0 {
                out.push(unsafe { resolve_processkey_vk((e as u32) as isize) });
            } else {
                out.push(e as u32);
            }
        }
        if !out.is_empty() && env_flag("ORDITEX_IME_LOG") {
            os_log(&format!("take-consumed {out:x?}"));
        }
        out
    }

    /// 只取指定 HWND 自己的 keydown 队列并换算原始 lParam。别的窗口的队列原封不动。
    pub fn take_ime_consumed_keys_for(hwnd: isize) -> Vec<u32> {
        let raw: Vec<u64> = with_state(hwnd, |s| s.take_raw()).unwrap_or_default();
        resolve_raw(raw)
    }

    /// 旧 API：取走隐式合成队列 + 当前目标（显式作用域，否则当前活动窗口）的队列。
    pub fn take_ime_consumed_keys() -> Vec<u32> {
        let mut raw: Vec<u64> = IMPLICIT_KEYS.with(|q| q.borrow_mut().drain(..).collect());
        let target = current_target().unwrap_or_else(active_hwnd);
        if target > 0 {
            if let Some(mut v) = with_state(target, |s| s.take_raw()) {
                raw.append(&mut v);
            }
        }
        resolve_raw(raw)
    }

    fn poll_log_once(hwnd: isize) {
        if !env_flag("ORDITEX_IME_LOG") {
            return;
        }
        let prev = LAST_POLL_TARGET.swap(hwnd, std::sync::atomic::Ordering::SeqCst);
        if prev != hwnd {
            let cur = unsafe { GetWindowLongPtrW(hwnd, GWLP_WNDPROC) };
            let known = OS_HOOKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p);
            os_log(&format!(
                "poll-target hwnd={hwnd} curproc={cur:#x} observer={} prev_recorded={known:?}",
                cur == os_observer_proc as *const () as usize as isize
            ));
        }
    }
    // ======================================================== OS 观察者 + 生命周期清理

    fn raw_log(hwnd: isize, msg: u32, wp: usize, lp: isize, composing: bool) {
        let keyish = matches!(msg, 0x0100 | 0x0101 | 0x0104 | 0x0105 | 0x0102 | 0x0109);
        let interesting = matches!(msg, 0x010D..=0x0110 | 0x0281..=0x0286 | 0x0288 | 0x0051)
            || (keyish && matches!(wp, 0x08 | 0x0D | 0xE5 | 0x20));
        if !interesting {
            return;
        }
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() % 100000)
            .unwrap_or(0);
        let name = match msg {
            0x0100 => "WM_KEYDOWN", 0x0101 => "WM_KEYUP", 0x0104 => "WM_SYSKEYDOWN", 0x0105 => "WM_SYSKEYUP",
            0x0102 => "WM_CHAR", 0x0109 => "WM_UNICHAR", 0x0051 => "WM_INPUTLANGCHANGEREQUEST",
            0x0281 => "WM_IME_SETCONTEXT", 0x0282 => "WM_IME_NOTIFY", 0x0283 => "WM_IME_CONTROL",
            0x0284 => "WM_IME_COMPOSITIONFULL", 0x0285 => "WM_IME_SELECT", 0x0286 => "WM_IME_CHAR",
            0x0288 => "WM_IME_REQUEST", 0x010D => "WM_IME_STARTCOMPOSITION", 0x010E => "WM_IME_ENDCOMPOSITION",
            0x010F => "WM_IME_COMPOSITION", 0x0110 => "WM_IME_KEYDOWN", _ => "WM_",
        };
        os_log(&format!("raw t={t} hwnd={hwnd} {name}({msg:#06x}) wp={wp:#x} lp={lp:#x} active={composing}"));
    }

    fn prev_of(hwnd: isize) -> isize {
        OS_HOOKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p).unwrap_or(0)
    }

    /// 观察者窗口过程：只更新**本 hwnd 自己**的状态，然后原样链回该 hwnd 自己的上一个窗口过程。
    unsafe extern "system" fn os_observer_proc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
        unsafe {
            if msg == 0x0082 /* WM_NCDESTROY */ {
                // IME-m01：先摘掉记录（含该窗口状态），再链回原过程，防止 HWND 复用后漏挂/读旧组合态。
                let prev = {
                    let mut hooked = OS_HOOKED.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(pos) = hooked.iter().position(|(h, _)| *h == hwnd) { hooked.remove(pos).1 } else { 0 }
                };
                drop_state(hwnd);
                os_log(&format!("WM_NCDESTROY hwnd={hwnd} unhooked prev={prev:#x}"));
                return if prev != 0 { CallWindowProcW(prev, hwnd, msg, wp, lp) } else { DefWindowProcW(hwnd, msg, wp, lp) };
            }
            let before = with_state(hwnd, |s| s.composing()).unwrap_or(false);
            if os_log_enabled() {
                raw_log(hwnd, msg, wp, lp, before);
            }
            // 关键：这里只做内存状态更新（入队/布尔/序号）。不调用 MapVirtualKey / IMM / GetWindowLongPtr。
            let mut changed_log: Option<String> = None;
            {
                let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
                let pos = match all.iter().position(|(h, _)| *h == hwnd) {
                    Some(p) => p,
                    None => { all.push((hwnd, WindowImeState::new())); all.len() - 1 }
                };
                let st = &mut all[pos].1;
                st.on_window_message(msg, wp, lp);
                if super::is_ime_processkey_keydown(msg, wp) && os_log_enabled() {
                    os_log(&format!("enqueue_raw hwnd={hwnd} wp={wp:#x} lp={lp:#x}"));
                }
                if msg == WM_IME_STARTCOMPOSITION {
                    changed_log = Some(format!("start hwnd={hwnd} was={before} seq={}", st.start_seq()));
                } else if msg == WM_IME_COMPOSITION {
                    let flags = lp as u32;
                    if flags & (GCS_COMPSTR_BIT | GCS_COMPREADSTR_BIT) != 0 && !before {
                        changed_log = Some(format!("composition-start hwnd={hwnd} flags={flags:#x} seq={}", st.start_seq()));
                    }
                } else if msg == WM_IME_ENDCOMPOSITION {
                    changed_log = Some(format!("end hwnd={hwnd} was={before} end_seq={}", st.end_seq()));
                } else if msg == WM_KILLFOCUS && before {
                    changed_log = Some(format!("killfocus reset hwnd={hwnd}"));
                }
            }
            if let Some(m) = changed_log {
                os_log(&m);
            }
            let prev = prev_of(hwnd);
            if prev != 0 { CallWindowProcW(prev, hwnd, msg, wp, lp) } else { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }

    /// 给一个 orditex 窗口装上只读 IME 消息观察者（可重复调用；同一存活 hwnd 只装一次）。
    pub fn watch_hwnd(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let _ = os_log_enabled();
        let mut hooked = OS_HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        if hooked.iter().any(|(h, _)| *h == hwnd) {
            return;
        }
        if unsafe { IsWindow(hwnd) } == 0 {
            os_log(&format!("install reject invalid hwnd={hwnd}"));
            return;
        }
        let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, os_observer_proc as *const () as usize as isize) };
        if prev == 0 {
            os_log(&format!("install failed hwnd={hwnd}"));
            return;
        }
        hooked.push((hwnd, prev));
        drop(hooked);
        // 新窗口/复用后的新 HWND：状态从干净的一份开始，绝不继承旧窗口的预编辑或坐标缓存。
        let _ = state_or_insert(hwnd, |_| ());
        os_log(&format!("installed hwnd={hwnd} prev={prev:#x} observer={:#x}", os_observer_proc as *const () as usize));
    }

    /// 指定 HWND 的 OS 级组合态（只看这个窗口自己的 WM_IME_START/COMPOSITION…END）。
    pub fn os_composing_for(hwnd: isize) -> bool {
        with_state(hwnd, |s| s.composing()).unwrap_or(false)
    }
    /// 该窗口是否已被识别为搜狗式「纯 PROCESSKEY、无原生 IMM 组合」的 TSF 输入法（诊断用）。
    pub fn tsf_only_for(hwnd: isize) -> bool {
        with_state(hwnd, |s| s.tsf_processkey_only()).unwrap_or(false)
    }
    /// 当前线程目标窗口（无作用域时为系统活动窗口）是否处于纯 TSF PROCESSKEY 模式（诊断用）。
    pub fn current_tsf_only() -> bool {
        let h = current_target().unwrap_or_else(active_hwnd);
        h > 0 && tsf_only_for(h)
    }
    pub fn os_end_seq_for(hwnd: isize) -> u64 {
        with_state(hwnd, |s| s.end_seq()).unwrap_or(0)
    }
    pub fn os_start_seq_for(hwnd: isize) -> u64 {
        with_state(hwnd, |s| s.start_seq()).unwrap_or(0)
    }

    /// 旧 API：当前目标（显式作用域优先，否则系统活动窗口）的组合态。兼容单窗口调用点。
    pub fn os_composing() -> bool {
        let h = current_target().unwrap_or_else(active_hwnd);
        os_composing_for(h)
    }
    pub fn os_end_seq() -> u64 {
        let h = current_target().unwrap_or_else(active_hwnd);
        os_end_seq_for(h)
    }
    pub fn os_start_seq() -> u64 {
        let h = current_target().unwrap_or_else(active_hwnd);
        os_start_seq_for(h)
    }
    // ======================================================== IMM 预编辑与候选位置（全部显式目标 HWND）

    /// 画"拆出去的窗口"时打开；画完记得关。**仅影响没有显式目标作用域的旧兼容调用**：
    /// 显式 `*_for(hwnd,…)` 或 `enter_target(hwnd)` 作用域内按目标窗口自己的上下文工作，不受此开关影响。
    pub fn set_suppressed(on: bool) {
        SUPPRESS.with(|s| s.set(on));
    }
    pub fn suppressed() -> bool {
        SUPPRESS.with(|s| s.get())
    }

    /// 从两份候选串里挑一个能用的。微软拼音 READSTR 空而 COMPSTR 有；搜狗两个都空（自带组合窗）。
    /// ⚠️ 别在这条路上再调 `ImmAssociateContextEx`：实测会重置 winit 建好的上下文，之后拼音一直读不到。
    pub(super) fn prefer(read: String, comp: String) -> String {
        if !read.is_empty() { read } else { comp }
    }

    /// 用**指定窗口自己的** HIMC 执行操作。绝不回退到 GetActiveWindow：目标无效/无上下文就返回 None。
    fn with_context_for<T>(hwnd: Hwnd, f: impl FnOnce(Himc) -> T) -> Option<T> {
        unsafe {
            if hwnd == 0 || IsWindow(hwnd) == 0 {
                return None;
            }
            // 每次轮询顺带确保这个目标窗口已被观察（按 hwnd 去重；销毁后新 HWND 会重新挂）。
            watch_hwnd(hwnd);
            if hwnd != current_target().unwrap_or(0) {
                poll_log_once(hwnd);
            }
            let himc = ImmGetContext(hwnd);
            if himc == 0 {
                return None;
            }
            let out = f(himc);
            ImmReleaseContext(hwnd, himc);
            Some(out)
        }
    }

    unsafe fn read_str(himc: Himc, index: u32) -> String {
        unsafe {
            let need = ImmGetCompositionStringW(himc, index, std::ptr::null_mut(), 0);
            if need <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; (need as usize / 2) + 1];
            let got = ImmGetCompositionStringW(himc, index, buf.as_mut_ptr(), (buf.len() * 2) as u32);
            if got <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..(got as usize / 2)])
        }
    }

    fn log_comp(read: &str, comp: &str) {
        if !env_flag("ORDITEX_IME_LOG") || (read.is_empty() && comp.is_empty()) {
            return;
        }
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
            let _ = writeln!(f, "comp read={read:?} compstr={comp:?}");
        }
    }

    /// 指定 HWND 的预编辑串。只读该窗口自己的 HIMC。多窗口绘制时各读各的，互不覆盖。
    pub fn composition_for(hwnd: isize) -> String {
        // 搜狗 TSF：已确认只有 PROCESSKEY、没有原生 IMM 组合。每帧 ImmGetContext +
        // ImmGetCompositionStringW 只会进入它的进程内 DLL，既读不到串（它自带 SoPY_Comp
        // 组合窗），又可能在搜狗内部卡顿时把 UI 线程一起阻塞。直接返回空，预编辑显示继续
        // 走 egui/winit 事件那条备用来源；标准 IMM/微软拼音的该标记为 false，路径不变。
        if with_state(hwnd, |s| s.skip_imm_poll()).unwrap_or(false) {
            return String::new();
        }
        with_context_for(hwnd, |himc| unsafe {
            let read = read_str(himc, GCS_COMPREADSTR);
            let comp = read_str(himc, GCS_COMPSTR);
            log_comp(&read, &comp);
            prefer(read, comp)
        })
        .unwrap_or_default()
    }

    /// 旧 API：有显式目标作用域就只读那个 HWND；否则兼容模式抑制期间返回空（不拿活动子窗串污染当前绘制）；
    /// 其余仍读 GetActiveWindow 的上下文（单窗口路径与原行为一致）。
    pub fn composition() -> String {
        if let Some(h) = current_target() {
            return composition_for(h);
        }
        if suppressed() {
            return String::new();
        }
        let hwnd = active_hwnd();
        if hwnd == 0 {
            return String::new();
        }
        composition_for(hwnd)
    }

    /// 把**指定 HWND** 的候选窗摆到它自己客户区坐标 `(client_x, client_y)`（物理像素）对应的屏幕位置。
    /// CFS_POINT 客户区坐标给组合窗；CFS_CANDIDATEPOS 屏幕坐标（目标 HWND 的 ClientToScreen）给候选窗。
    /// 只在位置相对**本窗口上次成功位置**变化时写一次；每帧无条件设组合窗会把微软拼音弄坏（V01）。
    pub fn set_position_for(hwnd: isize, client_x: f32, client_y: f32) {
        if hwnd <= 0 {
            return;
        }
        // 搜狗 TSF 不吃 ImmSetCompositionWindow/ImmSetCandidateWindow（实测设完位置纹丝不动，
        // 候选窗由它自己的 SoPY_Comp 摆放）；跳过这些无用的跨 DLL 调用，避免每次光标移动都去
        // 敲搜狗的 HIMC。标准 IMM/微软拼音不受影响。
        if with_state(hwnd, |s| s.skip_imm_poll()).unwrap_or(false) {
            return;
        }
        let key = ((client_x.round() as i32), (client_y.round() as i32));
        let wants = with_state(hwnd, |s| s.wants_position(key.0, key.1)).unwrap_or(true);
        if !wants {
            return;
        }
        if env_flag("ORDITEX_IME_LOG") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                let _ = writeln!(f, "set_position(hwnd={hwnd}, {}, {})", key.0, key.1);
            }
        }
        let applied = with_context_for(hwnd, |himc| unsafe {
            let comp = CompositionForm { style: CFS_POINT, point: Point { x: key.0, y: key.1 }, area: Rect::default() };
            // `ORDITEX_IME_NOCOMP=1`：不设组合窗位置，单独验证"只回答 IMR_QUERYCHARPOSITION 够不够"。
            if !env_flag("ORDITEX_IME_NOCOMP") {
                ImmSetCompositionWindow(himc, &comp);
            }
            // 候选窗屏幕坐标 = 目标窗口客户区原点 + 它自己窗口内的光标点。用目标 HWND，不用 GetActiveWindow。
            let mut screen = Point { x: key.0, y: key.1 };
            if ClientToScreen(hwnd, &mut screen) != 0 {
                let cand = CandidateForm { index: 0, style: CFS_CANDIDATEPOS, point: screen, area: Rect::default() };
                ImmSetCandidateWindow(himc, &cand);
            }
        });
        // 只有真拿到该窗口 HIMC 才记坐标：没上下文时下次仍重试，不提前把位置"缓存掉"。
        if applied.is_some() {
            let _ = with_state(hwnd, |s| s.remember_position(key.0, key.1));
        }
    }

    /// 旧 API：显式作用域内（即使旧 app 仍把 SUPPRESS 开着）按作用域目标执行；否则抑制期间不动。
    pub fn set_position(client_x: f32, client_y: f32) {
        if let Some(h) = current_target() {
            set_position_for(h, client_x, client_y);
            return;
        }
        if suppressed() {
            return;
        }
        let hwnd = active_hwnd();
        if hwnd != 0 {
            set_position_for(hwnd, client_x, client_y);
        }
    }

    /// 取消**指定 HWND** 的组合。点它的编辑器只取消它自己的预编辑，不误伤另一个视口正在进行的组合。
    pub fn cancel_composition_for(hwnd: isize) {
        let _ = with_context_for(hwnd, |himc| unsafe {
            ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        });
    }

    /// 旧 API：显式作用域优先；否则兼容模式抑制期间不动（旧实现漏了抑制检查，会让主窗绘制取消活动子窗组合）。
    pub fn cancel_composition() {
        if let Some(h) = current_target() {
            cancel_composition_for(h);
            return;
        }
        if suppressed() {
            return;
        }
        let hwnd = active_hwnd();
        if hwnd != 0 {
            cancel_composition_for(hwnd);
        }
    }
}

#[cfg(windows)]
pub use imp::{
    cancel_composition, cancel_composition_for, composition, composition_for, current_target, enter_target, note_ime_consumed_key,
    note_ime_consumed_key_for, note_ime_raw_processkey, note_ime_raw_processkey_for, os_composing, os_composing_for, os_end_seq,
    os_end_seq_for, os_start_seq, os_start_seq_for, set_position, set_position_for, set_suppressed, suppressed, current_tsf_only, tsf_only_for,
    take_ime_consumed_keys, take_ime_consumed_keys_for, watch_hwnd, with_target, TargetScope,
};
/// 把「IME 以 VK_PROCESSKEY 接管的按键队列」与 winit 还原出的 `egui::Key` 对账（只应在 `Key{pressed:true}` 上调用）：
/// - 队列空 → 这是普通按键，返回 false；
/// - 从队首起找到与该键对应同一个虚拟键的条目（或该 egui 键不在映射表内）→ 返回 true：输入法已消费，应用不得再处理；
/// - 途中虚拟键对不上的队首 → 丢弃并继续找；找不到返回 false，绝不把真实按键错吞，也不让无用条目挡住后面的正确条目。
pub fn ime_consumed_key_matches(queue: &mut VecDeque<u32>, key: egui::Key) -> bool {
    while let Some(vk) = queue.pop_front() {
        match vk_for_egui_key(key) {
            Some(k) if k == vk => return true,
            None => return true,
            _ => continue,
        }
    }
    false
}

/// `egui::Key` → Windows 虚拟键码（只用于上面的对账；不认识的返回 None）。
pub fn vk_for_egui_key(key: egui::Key) -> Option<u32> {
    use egui::Key;
    Some(match key {
        Key::ArrowDown => 0x28, Key::ArrowLeft => 0x25, Key::ArrowRight => 0x27, Key::ArrowUp => 0x26,
        Key::Escape => 0x1B, Key::Tab => 0x09, Key::Backspace => 0x08, Key::Enter => 0x0D, Key::Space => 0x20,
        Key::Insert => 0x2D, Key::Delete => 0x2E, Key::Home => 0x24, Key::End => 0x23, Key::PageUp => 0x21, Key::PageDown => 0x22,
        Key::A => 0x41, Key::B => 0x42, Key::C => 0x43, Key::D => 0x44, Key::E => 0x45,
        Key::F => 0x46, Key::G => 0x47, Key::H => 0x48, Key::I => 0x49, Key::J => 0x4A,
        Key::K => 0x4B, Key::L => 0x4C, Key::M => 0x4D, Key::N => 0x4E, Key::O => 0x4F,
        Key::P => 0x50, Key::Q => 0x51, Key::R => 0x52, Key::S => 0x53, Key::T => 0x54,
        Key::U => 0x55, Key::V => 0x56, Key::W => 0x57, Key::X => 0x58, Key::Y => 0x59, Key::Z => 0x5A,
        Key::Num0 => 0x30, Key::Num1 => 0x31, Key::Num2 => 0x32, Key::Num3 => 0x33, Key::Num4 => 0x34,
        Key::Num5 => 0x35, Key::Num6 => 0x36, Key::Num7 => 0x37, Key::Num8 => 0x38, Key::Num9 => 0x39,
        Key::Comma => 0xBC, Key::Period => 0xBE, Key::Minus => 0xBD, Key::Plus => 0xBB,
        Key::Semicolon => 0xBA, Key::Quote => 0xDE, Key::Slash => 0xBF, Key::Backslash => 0xDC,
        Key::OpenBracket => 0xDB, Key::CloseBracket => 0xDD, Key::Backtick => 0xC0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compstr_is_used_when_readstr_is_empty() {
        assert_eq!(imp::prefer(String::new(), "a's'd".into()), "a's'd");
    }
    #[test]
    fn readstr_wins_when_both_present() {
        assert_eq!(imp::prefer("nihao".into(), "nǐ'hǎo".into()), "nihao");
    }
    #[test]
    fn both_empty_means_no_preedit() {
        assert_eq!(imp::prefer(String::new(), String::new()), "");
    }

    #[test]
    fn two_windows_have_independent_composition_state_and_sequences() {
        let mut main = WindowImeState::new();
        let mut child = WindowImeState::new();
        main.on_window_message(WM_IME_STARTCOMPOSITION, 0, 0);
        assert!(main.composing() && !child.composing(), "主窗开始组合不得把子窗标成组合中");
        assert_eq!((main.start_seq(), main.end_seq()), (1, 0));
        assert_eq!((child.start_seq(), child.end_seq()), (0, 0));

        child.on_window_message(WM_IME_COMPOSITION, 0, GCS_COMPSTR_BIT as isize);
        assert!(child.composing(), "子窗带 COMPSTR 的 COMPOSITION 在自己状态里置组合");
        assert!(main.composing(), "子窗组合不得清掉主窗的组合态");
        assert_eq!((child.start_seq(), child.end_seq()), (1, 0));

        child.on_window_message(WM_IME_ENDCOMPOSITION, 0, 0);
        assert!(!child.composing());
        assert_eq!((child.start_seq(), child.end_seq()), (1, 1), "END 只推进子窗自己的序号");
        assert!(main.composing() && main.end_seq() == 0, "子窗结束不得结束主窗组合");

        main.on_window_message(WM_KILLFOCUS, 0, 0);
        assert!(!main.composing(), "主窗失焦只清主窗");
        assert_eq!(main.end_seq(), 0, "失焦不是 IME END，不推进 end_seq");
        assert_eq!(child.end_seq(), 1, "主窗失焦不影响子窗序号");
    }

    #[test]
    fn already_composing_does_not_double_count_and_result_only_does_not_start() {
        let mut a = WindowImeState::new();
        a.on_window_message(WM_IME_COMPOSITION, 0, 0x0800); // 纯 RESULTSTR
        assert!(!a.composing());
        assert_eq!(a.start_seq(), 0);
        a.on_window_message(WM_IME_COMPOSITION, 0, GCS_COMPREADSTR_BIT as isize);
        assert!(a.composing() && a.start_seq() == 1);
        a.on_window_message(WM_IME_STARTCOMPOSITION, 0, 0);
        a.on_window_message(WM_IME_COMPOSITION, 0, GCS_COMPSTR_BIT as isize);
        assert_eq!(a.start_seq(), 1, "已经组合中，再收到 START/COMPOSITION 不重复计开始");
        a.on_window_message(WM_IME_ENDCOMPOSITION, 0, 0);
        assert_eq!(a.end_seq(), 1);
        let mut b = WindowImeState::new();
        b.on_window_message(WM_IME_ENDCOMPOSITION, 0, 0); // 极短组合：没观察到开始也 END
        assert_eq!((b.start_seq(), b.end_seq()), (0, 1));
        b.on_window_message(WM_IME_STARTCOMPOSITION, 0, 0);
        b.on_window_message(WM_IME_ENDCOMPOSITION, 0, 0);
        assert_eq!((b.start_seq(), b.end_seq()), (1, 2));
    }

    #[test]
    fn position_cache_is_per_window_and_starts_empty_after_recreation() {
        let mut main = WindowImeState::new();
        let mut child = WindowImeState::new();
        assert!(main.wants_position(120, 40) && child.wants_position(120, 40), "默认都要摆一次");
        main.remember_position(120, 40);
        assert!(!main.wants_position(120, 40), "主窗同一位置不重复写 IME");
        assert!(main.wants_position(121, 40), "主窗光标移动要重摆");
        assert!(child.wants_position(120, 40), "子窗即使同坐标也有自己的缓存，主窗记过不代表子窗记过");
        child.remember_position(120, 40);
        assert!(!child.wants_position(120, 40));
        assert!(child.wants_position(300, 80));
        main.remember_position(300, 80);
        assert!(main.wants_position(120, 40), "缓存是最近一次成功位置，不会被旧值锁死");
        let fresh = WindowImeState::new();
        assert_eq!(fresh.last_position(), None);
        assert!(fresh.wants_position(300, 80), "HWND 销毁重建后的新状态缓存为空，不继承旧窗口坐标");
    }

    #[test]
    fn consumed_key_queues_are_per_window_and_ordered() {
        let mut a = WindowImeState::new();
        let mut b = WindowImeState::new();
        a.enqueue_vk(0x4E);
        a.enqueue_vk(0x49);
        b.enqueue_vk(0x08);
        assert_eq!((a.consumed_len(), b.consumed_len()), (2, 1));
        assert_eq!(a.take_raw(), vec![0x4E, 0x49]);
        assert!(a.take_raw().is_empty(), "取走后自己的队列清空");
        assert_eq!(b.take_raw(), vec![0x08], "取 a 的队列绝不能取走 b 的按键");
        a.enqueue_raw_lparam(0x0031_0001);
        let raw = a.take_raw();
        assert_eq!(raw.len(), 1);
        assert_ne!(raw[0] & RAW_PROCESSKEY_FLAG, 0, "原始条目保持未换算标记");
        assert_eq!(b.consumed_len(), 0);
    }

    #[test]
    fn key_queue_caps_at_64_per_window_without_affecting_another() {
        let mut a = WindowImeState::new();
        let mut b = WindowImeState::new();
        for i in 0..100u32 {
            a.enqueue_vk(i);
        }
        b.enqueue_vk(0x42);
        assert_eq!(a.take_raw().len(), 64, "每窗口队列有界 64，防无界增长");
        assert_eq!(b.take_raw(), vec![0x42]);
        assert_eq!(RAW_PROCESSKEY_FLAG, 1u64 << 32);
    }

    #[test]
    fn processkey_predicate_only_accepts_keydown_vk_processkey() {
        assert!(is_ime_processkey_keydown(WM_KEYDOWN, VK_PROCESSKEY));
        assert!(is_ime_processkey_keydown(WM_SYSKEYDOWN, VK_PROCESSKEY));
        assert!(!is_ime_processkey_keydown(0x0101, VK_PROCESSKEY), "keyup 不算");
        assert!(!is_ime_processkey_keydown(WM_KEYDOWN, 0x08), "普通 Backspace 是编辑键");
        assert!(!is_ime_processkey_keydown(0x0102, VK_PROCESSKEY), "WM_CHAR 不算");
        let mut s = WindowImeState::new();
        s.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x000E_0001);
        s.on_window_message(WM_KEYDOWN, 0x08, 0x000E_0001); // 组合结束后的普通退格：不入队
        let raw = s.take_raw();
        assert_eq!(raw.len(), 1);
        assert!(raw[0] & RAW_PROCESSKEY_FLAG != 0);
    }
}

#[cfg(all(test, windows))]
mod registry_tests {
    use super::*;

    #[test]
    fn registry_queues_are_isolated_by_hwnd_and_raw_is_translated_on_take() {
        let a = 0x7101isize;
        let b = 0x7102isize;
        let _ = take_ime_consumed_keys_for(a);
        let _ = take_ime_consumed_keys_for(b);
        note_ime_consumed_key_for(a, 0x4E);
        note_ime_raw_processkey_for(b, 0x000E_0001); // Backspace 原始 lParam
        note_ime_consumed_key_for(a, 0x08);
        assert_eq!(take_ime_consumed_keys_for(b), vec![0x08], "B 的原始扫描码只在取 B 时换算");
        assert_eq!(take_ime_consumed_keys_for(a), vec![0x4E, 0x08], "A 自己的顺序保持");
        assert!(take_ime_consumed_keys_for(a).is_empty());
        assert!(take_ime_consumed_keys_for(b).is_empty());
        watch_hwnd(0x7101); // 合成状态不是真实子类：watch_hwnd 对假 HWND 拒绝且不影响队列
        assert!(take_ime_consumed_keys_for(a).is_empty());
    }

    #[test]
    fn synthetic_os_state_is_isolated_by_hwnd() {
        let a = 0x7111isize;
        let b = 0x7112isize;
        {
            let mut all = imp::STATES.lock().unwrap_or_else(|e| e.into_inner());
            all.push((a, WindowImeState::new()));
            all.push((b, WindowImeState::new()));
            all.iter_mut().find(|(h, _)| *h == a).unwrap().1.on_start();
            all.iter_mut().find(|(h, _)| *h == b).unwrap().1.on_end();
        }
        assert!(os_composing_for(a) && !os_composing_for(b));
        assert_eq!((os_start_seq_for(a), os_end_seq_for(a)), (1, 0));
        assert_eq!((os_start_seq_for(b), os_end_seq_for(b)), (0, 1));
        imp::drop_state(a);
        imp::drop_state(b);
        assert!(!os_composing_for(a));
    }

    #[test]
    fn enter_target_routes_legacy_apis_per_window_and_restores_stack() {
        let a = 0x7121isize;
        let b = 0x7122isize;
        let _ = take_ime_consumed_keys_for(a);
        let _ = take_ime_consumed_keys_for(b);
        assert_eq!(current_target(), None);
        {
            let _outer = enter_target(a);
            assert_eq!(current_target(), Some(a));
            note_ime_consumed_key(0x4E); // 作用域内旧的登记 API 路由到 A
            {
                let _inner = enter_target(b);
                assert_eq!(current_target(), Some(b));
                note_ime_consumed_key(0x08);
            }
            assert_eq!(current_target(), Some(a), "内层 drop 恢复外层目标");
        }
        assert_eq!(current_target(), None, "全部 drop 后恢复无线程目标");
        assert_eq!(take_ime_consumed_keys_for(a), vec![0x4E], "A 只拿到作用域给 A 的键");
        assert_eq!(take_ime_consumed_keys_for(b), vec![0x08], "B 只拿到作用域给 B 的键");
        let _g = enter_target(a);
        let inner = enter_target(0);
        assert_eq!(current_target(), None);
        drop(inner);
        assert_eq!(current_target(), Some(a));
    }

    #[test]
    fn processkey_without_native_ime_marks_tsf_only_and_skips_imm_polling() {
        // 搜狗 TSF 实机特征：WM_KEYDOWN + VK_PROCESSKEY，且没有任何 WM_IME_START/COMPOSITION/END。
        let mut st = WindowImeState::new();
        assert!(!st.tsf_processkey_only() && !st.skip_imm_poll(), "初始不跳过任何 IME 轮询");
        st.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x001e0001);
        assert!(st.tsf_processkey_only(), "只有 PROCESSKEY 的首键即识别为纯 TSF 模式");
        assert!(st.skip_imm_poll(), "纯 TSF 模式跳过 composition()/set_position() 的 IMM 调用");
        assert_eq!(st.take_raw().len(), 1, "按键仍进入 PROCESSKEY 兜底队列");
        // 后续字母/退格继续是 PROCESSKEY：保持跳过。
        st.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x000e0001);
        st.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x000e0001);
        assert!(st.skip_imm_poll());
        // 失焦不改模式；焦点回来仍是同一输入法，继续跳过，直到看见原生组合消息。
        st.on_window_message(WM_KILLFOCUS, 0, 0);
        assert!(st.tsf_processkey_only() && !st.composing() && st.skip_imm_poll());
        let _ = st.take_raw();
    }

    #[test]
    fn native_ime_messages_clear_tsf_only_and_keep_polling_for_standard_imes() {
        // 微软拼音等标准输入法：原生 WM_IME_STARTCOMPOSITION 后处于组合态，不能跳过 IMM 轮询。
        let mut ms = WindowImeState::new();
        ms.on_window_message(WM_IME_STARTCOMPOSITION, 0, 0);
        assert!(ms.composing() && !ms.tsf_processkey_only() && !ms.skip_imm_poll());
        // 组合中即使有 PROCESSKEY 包装，也不应误判为搜狗式纯 TSF。
        ms.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x001e0001);
        assert!(!ms.tsf_processkey_only() && !ms.skip_imm_poll(), "原生组合中的 PROCESSKEY 不跳过轮询");
        // 原生 WM_IME_COMPOSITION / END 同样清除任何之前的纯 TSF 标记。
        let mut ime = WindowImeState::new();
        ime.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x001e0001);
        assert!(ime.skip_imm_poll());
        ime.on_window_message(WM_IME_COMPOSITION, 0, GCS_COMPSTR_BIT as isize);
        assert!(ime.composing() && !ime.tsf_processkey_only() && !ime.skip_imm_poll(), "看到原生组合消息即恢复轮询");
        let mut ime2 = WindowImeState::new();
        ime2.on_window_message(WM_IME_STARTCOMPOSITION, 0, 0);
        ime2.on_window_message(WM_IME_ENDCOMPOSITION, 0, 0);
        assert!(!ime2.composing() && !ime2.tsf_processkey_only() && !ime2.skip_imm_poll());
        // 一旦该窗口见过原生 IME 消息，之后即使出现 PROCESSKEY 也不再降级为纯 TSF（微软等始终保留轮询）。
        ime2.on_window_message(WM_KEYDOWN, VK_PROCESSKEY, 0x000e0001);
        assert!(!ime2.tsf_processkey_only() && !ime2.skip_imm_poll());
    }
}

#[cfg(not(windows))]
pub fn composition() -> String { String::new() }
#[cfg(not(windows))]
pub fn composition_for(_hwnd: isize) -> String { String::new() }
#[cfg(not(windows))]
pub fn cancel_composition() {}
#[cfg(not(windows))]
pub fn cancel_composition_for(_hwnd: isize) {}
#[cfg(not(windows))]
pub fn set_position(_client_x: f32, _client_y: f32) {}
#[cfg(not(windows))]
pub fn set_position_for(_hwnd: isize, _client_x: f32, _client_y: f32) {}
#[cfg(not(windows))]
pub fn watch_hwnd(_hwnd: isize) {}
#[cfg(not(windows))]
pub fn os_composing() -> bool { false }
#[cfg(not(windows))]
pub fn os_composing_for(_hwnd: isize) -> bool { false }
#[cfg(not(windows))]
pub fn tsf_only_for(_hwnd: isize) -> bool { false }
#[cfg(not(windows))]
pub fn current_tsf_only() -> bool { false }
#[cfg(not(windows))]
pub fn os_end_seq() -> u64 { 0 }
#[cfg(not(windows))]
pub fn os_end_seq_for(_hwnd: isize) -> u64 { 0 }
#[cfg(not(windows))]
pub fn os_start_seq() -> u64 { 0 }
#[cfg(not(windows))]
pub fn os_start_seq_for(_hwnd: isize) -> u64 { 0 }
#[cfg(not(windows))]
pub fn note_ime_consumed_key(_vk: u32) {}
#[cfg(not(windows))]
pub fn note_ime_consumed_key_for(_hwnd: isize, _vk: u32) {}
#[cfg(not(windows))]
pub fn note_ime_raw_processkey(_lp: isize) {}
#[cfg(not(windows))]
pub fn note_ime_raw_processkey_for(_hwnd: isize, _lp: isize) {}
#[cfg(not(windows))]
pub fn take_ime_consumed_keys() -> Vec<u32> { Vec::new() }
#[cfg(not(windows))]
pub fn take_ime_consumed_keys_for(_hwnd: isize) -> Vec<u32> { Vec::new() }
#[cfg(not(windows))]
pub fn set_suppressed(_on: bool) {}
#[cfg(not(windows))]
pub fn suppressed() -> bool { false }
#[cfg(not(windows))]
pub fn enter_target(_hwnd: isize) -> TargetScope { TargetScope }
#[cfg(not(windows))]
pub fn with_target<R>(_hwnd: isize, f: impl FnOnce() -> R) -> R { f() }
#[cfg(not(windows))]
pub fn current_target() -> Option<isize> { None }
#[cfg(not(windows))]
pub struct TargetScope;
