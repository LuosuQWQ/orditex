//! 直接读 Windows IME 的组合串。
//!
//! 为什么不用 winit 的 IME 事件：实测在用户机器上 `Ime::Preedit` / `Ime::Commit`
//! **一次都没到过**（日志里 0 次），而 `ViewportCommand::IMEAllowed(true)` 和
//! 每帧上报光标矩形都是正常的。也就是 winit → egui 这条通路上组合串丢了。
//!
//! 这里绕开它，直接 `ImmGetCompositionStringW(GCS_COMPSTR)` 轮询：
//! - **只读预编辑串用于显示**（最终上屏文字系统会以正常文本送进来，那条路是通的）
//! - 点别处时 `ImmNotifyIME(NI_COMPOSITIONSTR, CPS_CANCEL)` 主动结束组合

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    type Hwnd = isize;
    type Himc = isize;

    const GCS_COMPREADSTR: u32 = 0x0000;
    const GCS_COMPSTR: u32 = 0x0008;
    const NI_COMPOSITIONSTR: u32 = 0x0015;
    const CPS_CANCEL: u32 = 0x0004;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> Hwnd;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CompositionForm {
        style: u32,
        point: Point,
        area: Rect,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CandidateForm {
        index: u32,
        style: u32,
        point: Point,
        area: Rect,
    }

    const CFS_POINT: u32 = 0x0002;
    const CFS_CANDIDATEPOS: u32 = 0x0040;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn ClientToScreen(hwnd: Hwnd, p: *mut Point) -> i32;
    }

    // ---- 2026-12-15 第二轮：OS 级组合态观察（监听 WM_IME_START/END/COMPOSITION）----
    //
    // 实机第二轮反馈：搜狗把拼音画在自己的组合窗，IMM 串为空；winit/egui 的
    // Enabled/Disabled 事件在用户环境也没能可靠覆盖组合期。这里在 orditex 自己的窗口过程上
    // 只读观察这三条 WM_IME_* 消息，把「OS 认为正在组合」记进全局原子量，供编辑器查询。
    // 不修改/不拦截任何消息：处理完一律 CallWindowProcW 链回安装前的原窗口过程。
    // 挂钩按 hwnd 去重、记录各自的 prev（与 ipc.rs 同一套稳妥做法：绝不共用 prev、绝不套娃）。
    const WM_KILLFOCUS: u32 = 0x0008;
    const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
    const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
    const WM_IME_COMPOSITION: u32 = 0x010F;
    const GCS_COMPREADSTR_BIT: u32 = 0x0001;
    const GCS_COMPSTR_BIT: u32 = 0x0008;
    const GCS_RESULTSTR_BIT: u32 = 0x0800;
    const GWLP_WNDPROC: i32 = -4;

    // ---- 2026-12-15 第三轮：搜狗（TSF）组合期按键识别 ----
    //
    // 真机原始消息证据（搜狗 16.7.0.4912，Win11 22631）：
    //   打字/退格期间**没有** WM_IME_STARTCOMPOSITION / WM_IME_COMPOSITION / WM_IME_ENDCOMPOSITION，
    //   winit 也没有产生任何 egui Ime 事件；每个组合中的按键（字母、Backspace）都是
    //   `WM_KEYDOWN wp=0xE5 (VK_PROCESSKEY)`，lParam 低字是原始扫描码（Backspace=0x0E）。
    //   winit 用 ImmGetVirtualKey 还原出真实键，再作为普通 `egui::Event::Key` 交给应用，
    //   于是「组合中按 Backspace」看起来和普通退格一模一样 → 编辑器删了正文。
    // 所以「这个按键是否被输入法接管」只能从这条原始消息判断：VK_PROCESSKEY 的 keydown
    // 一律记进本线程队列，应用按顺序把对应的 egui Key 事件判为输入法已消费、不再当编辑命令。
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_SYSKEYDOWN: u32 = 0x0104;
    const VK_PROCESSKEY: usize = 0xE5;
    const MAPVK_VSC_TO_VK_EX: u32 = 3;

    thread_local! {
        /// 当前线程（= 窗口线程 = egui 主线程）上被输入法以 VK_PROCESSKEY 接管的 keydown，按到达顺序排队。
        static CONSUMED_KEYS: std::cell::RefCell<std::collections::VecDeque<u64>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }

    /// 记录一次「输入法已接管的 keydown」。WndProc 观察者调用；供上报/诊断与队列对齐。
    pub fn note_ime_consumed_key(vk: u32) {
        CONSUMED_KEYS.with(|q| {
            let mut q = q.borrow_mut();
            if q.len() < 64 {
                q.push_back(vk as u64);
            }
        });
    }

    const RAW_PROCESSKEY_FLAG: u64 = 1 << 32;

    /// 窗口观察者只登记原始 lParam，绝不在窗口过程里调用键盘布局/输入法 API。
    pub fn note_ime_raw_processkey(lp: isize) {
        CONSUMED_KEYS.with(|q| {
            let mut q = q.borrow_mut();
            if q.len() < 64 {
                q.push_back(RAW_PROCESSKEY_FLAG | (lp as u32 as u64));
            }
        });
    }

    /// 应用在 UI 线程取走队列：原始 lParam 在这里（窗口过程之外）才换算成虚拟键码。
    pub fn take_ime_consumed_keys() -> Vec<u32> {
        let raw: Vec<u64> = CONSUMED_KEYS.with(|q| q.borrow_mut().drain(..).collect());
        let mut out = Vec::with_capacity(raw.len());
        for e in raw {
            if e & RAW_PROCESSKEY_FLAG != 0 {
                out.push(unsafe { resolve_processkey_vk((e as u32) as isize) });
            } else {
                out.push(e as u32);
            }
        }
        if !out.is_empty() && std::env::var_os("ORDITEX_IME_LOG").is_some() {
            os_log(&format!("take-consumed {out:x?}"));
        }
        out
    }

    static OS_COMPOSING: AtomicBool = AtomicBool::new(false);
    static OS_START_SEQ: AtomicU64 = AtomicU64::new(0);
    static OS_END_SEQ: AtomicU64 = AtomicU64::new(0);
    /// 每个被观察的 hwnd → 安装前的原窗口过程（按 hwnd 各记各的，不共用）。
    static OS_HOOKED: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        fn CallWindowProcW(prev: isize, hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
        fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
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

    /// `WM_KEYDOWN wp=VK_PROCESSKEY` 的真实虚拟键码：**只**从 lParam 的扫描码换算。
    ///
    /// 2026-12-15 第四轮用户真机反馈「更新后微软拼音直接不显示，输入框也没有」：
    /// 第三轮曾在这里调用 `ImmGetVirtualKey(hwnd)`（理由：winit 自己也这么还原原键）。
    /// 但观察者是挂在窗口过程链上的后来者，在输入法正在处理按键的当口额外查询 IMM 并非无害——
    /// 用户机器上微软拼音（TSF/IMM 兼容层）的组合同步被打断，候选窗/预编辑整个不出现；
    /// 测试机同版本只是碰巧仍显示。观察者必须严格只读 Win32 消息：去掉一切 IMM 调用，
    /// VK 仅由 `MapVirtualKeyW(lParam 扫描码)` 纯换算得到（不依赖也不改变任何输入法状态）。
    unsafe fn resolve_processkey_vk(lp: isize) -> u32 {
        unsafe {
            let scan = ((lp as usize >> 16) & 0xFF) as u32;
            let ext = if (lp as usize) & (1 << 24) != 0 { 0xE000 } else { 0 };
            let mapped = MapVirtualKeyW(scan | ext, MAPVK_VSC_TO_VK_EX);
            if mapped != 0 {
                mapped
            } else {
                MapVirtualKeyW(scan, MAPVK_VSC_TO_VK_EX)
            }
        }
    }

    /// 2026-12-15 第三轮真机诊断（只在 `ORDITEX_IME_LOG` 下调用）：把到达本窗口的
    /// IME / 退格 / 回车相关原始消息逐条写进 orditex-ime.log，用于判定搜狗的按键与组合事件走哪条路。
    fn raw_log(hwnd: isize, msg: u32, wp: usize, lp: isize) {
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
            0x0100 => "WM_KEYDOWN",
            0x0101 => "WM_KEYUP",
            0x0104 => "WM_SYSKEYDOWN",
            0x0105 => "WM_SYSKEYUP",
            0x0102 => "WM_CHAR",
            0x0109 => "WM_UNICHAR",
            0x0051 => "WM_INPUTLANGCHANGEREQUEST",
            0x0281 => "WM_IME_SETCONTEXT",
            0x0282 => "WM_IME_NOTIFY",
            0x0283 => "WM_IME_CONTROL",
            0x0284 => "WM_IME_COMPOSITIONFULL",
            0x0285 => "WM_IME_SELECT",
            0x0286 => "WM_IME_CHAR",
            0x0288 => "WM_IME_REQUEST",
            0x010D => "WM_IME_STARTCOMPOSITION",
            0x010E => "WM_IME_ENDCOMPOSITION",
            0x010F => "WM_IME_COMPOSITION",
            0x0110 => "WM_IME_KEYDOWN",
            _ => "WM_",
        };
        // 诊断也在 UI 线程外只记原始消息；不再在窗口过程里调 GetWindowLongPtrW / MapVirtualKey。
        os_log(&format!(
            "raw t={t} hwnd={hwnd} {name}({msg:#06x}) wp={wp:#x} lp={lp:#x} active={}",
            OS_COMPOSING.load(Ordering::SeqCst)
        ));
    }

    /// 观察者窗口过程：只更新原子状态，然后原样链回该 hwnd 自己的上一个窗口过程。
    unsafe extern "system" fn os_observer_proc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
        unsafe {
            if super::is_ime_processkey_keydown(msg, wp) {
                // 输入法接管了这一下按键（搜狗 TSF 的字母/退格/回车/空格都走这里）。
                // **这里只做内存入队**：不调用 MapVirtualKey / IMM / GetWindowLongPtr 等任何系统 API，
                // 换算虚拟键码推迟到 UI 线程 take_ime_consumed_keys() 里做。
                note_ime_raw_processkey(lp);
                if os_log_enabled() {
                    os_log(&format!("enqueue_raw hwnd={hwnd} wp={wp:#x} lp={lp:#x}"));
                }
            }
            if os_log_enabled() {
                raw_log(hwnd, msg, wp, lp);
            }
            match msg {
                WM_IME_STARTCOMPOSITION => {
                    let was = OS_COMPOSING.swap(true, Ordering::SeqCst);
                    if !was {
                        OS_START_SEQ.fetch_add(1, Ordering::SeqCst);
                    }
                    os_log(&format!("start hwnd={hwnd} was={was}"));
                }
                WM_IME_COMPOSITION => {
                    let flags = lp as u32;
                    let chars = flags & (GCS_COMPSTR_BIT | GCS_COMPREADSTR_BIT);
                    // 纯 RESULTSTR 是「上屏结果」，随后会有 ENDCOMPOSITION；不拿它当开始。
                    // 带 COMPSTR/COMPREADSTR 说明还在写预编辑串（Hangul 的 END 后补发 RESULT 不会误置真）。
                    if chars != 0 && !OS_COMPOSING.load(Ordering::SeqCst) {
                        OS_COMPOSING.store(true, Ordering::SeqCst);
                        OS_START_SEQ.fetch_add(1, Ordering::SeqCst);
                    }
                    if std::env::var("ORDITEX_IME_LOG").is_ok() {
                        os_log(&format!("composition hwnd={hwnd} flags={flags:#x} chars={chars:#x} active={}", OS_COMPOSING.load(Ordering::SeqCst)));
                    }
                }
                WM_IME_ENDCOMPOSITION => {
                    let was = OS_COMPOSING.swap(false, Ordering::SeqCst);
                    OS_END_SEQ.fetch_add(1, Ordering::SeqCst);
                    os_log(&format!("end hwnd={hwnd} was={was}"));
                }
                WM_KILLFOCUS => {
                    // 窗口失焦：组合不可能还在本窗口继续；清掉残留「组合中」，防止焦点回来后键被永久吞掉。
                    // 不计 END 序号（不是输入法结束组合，不该武装退格守卫）。
                    if OS_COMPOSING.swap(false, Ordering::SeqCst) {
                        os_log("killfocus reset active");
                    }
                }
                _ => {}
            }
            // 按 hwnd 查安装时记下的前一个窗口过程；查不到就退回 DefWindowProc，绝不递归自己。
            let prev = OS_HOOKED
                .lock()
                .ok()
                .and_then(|v| v.iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p))
                .unwrap_or(0);
            if prev != 0 {
                CallWindowProcW(prev, hwnd, msg, wp, lp)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
    }

    /// 给一个 orditex 窗口装上只读 IME 消息观察者（可重复调用；同一 hwnd 只装一次）。
    pub fn watch_hwnd(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let _ = os_log_enabled();
        let mut hooked = OS_HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        if hooked.iter().any(|(h, _)| *h == hwnd) {
            return;
        }
        let prev = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, os_observer_proc as *const () as usize as isize) };
        if prev == 0 {
            os_log(&format!("install failed hwnd={hwnd}"));
            return;
        }
        hooked.push((hwnd, prev));
        os_log(&format!("installed hwnd={hwnd} prev={prev:#x} observer={:#x}", os_observer_proc as *const () as usize));
    }

    /// OS 级组合态（观察到的 WM_IME_START/COMPOSITION 之后、END 之前为真）。
    pub fn os_composing() -> bool {
        OS_COMPOSING.load(Ordering::SeqCst)
    }

    /// OS 级组合结束序号：每收到一次 WM_IME_ENDCOMPOSITION 自增（含开始未被观察到的极短组合）。
    pub fn os_end_seq() -> u64 {
        OS_END_SEQ.load(Ordering::SeqCst)
    }

    /// OS 级组合开始序号（诊断 / 日志用）。
    pub fn os_start_seq() -> u64 {
        OS_START_SEQ.load(Ordering::SeqCst)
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

    thread_local! {
        static LAST: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
        /// 当前正在画"拆出去的窗口"：IME 相关的主动干预全部跳过
        static SUPPRESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// 画子窗口时打开；画完记得关
    pub fn set_suppressed(on: bool) {
        SUPPRESS.with(|s| s.set(on));
    }

    pub fn suppressed() -> bool {
        SUPPRESS.with(|s| s.get())
    }

    /// 从两份候选串里挑一个能用的。
    ///
    /// **微软拼音**：`GCS_COMPREADSTR` 是空的，只有 `GCS_COMPSTR` 有值（形如 `a's'd`，带音节分隔符）。
    /// **搜狗**：两个都空（它的拼音画在自己的组合窗里）。
    /// 所以顺序是"read 优先、空则 comp"，两者都空就返回空串（调用方据此决定不画）。
    ///
    /// ⚠️ 别在这条路上再调 `ImmAssociateContextEx`：2026-12-13 实测，
    /// 每帧 `ImmAssociateContextEx(hwnd, NULL, IACE_DEFAULT)` 会把 winit 建好的上下文**重置**，
    /// 之后输入法就不再往里面写串了 —— 表现是"拼音一直读不到"。退掉这一句，串立刻回来。
    pub(super) fn prefer(read: String, comp: String) -> String {
        if !read.is_empty() { read } else { comp }
    }

    fn with_context<T>(f: impl FnOnce(Himc) -> T) -> Option<T> {
        unsafe {
            let hwnd = GetActiveWindow();
            if hwnd == 0 {
                return None;
            }
            // 每次轮询顺带确保当前活动窗口已被观察（启动时 win::polish 也装过一次）。
            if std::env::var_os("ORDITEX_IME_LOG").is_some() {
                static LAST_POLL: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(-1);
                if LAST_POLL.swap(hwnd as isize, Ordering::SeqCst) != hwnd as isize {
                    let cur = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
                    let known = OS_HOOKED.lock().ok().and_then(|v| v.iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p));
                    os_log(&format!("poll-active hwnd={hwnd} curproc={cur:#x} observer={} prev_recorded={known:?}", cur == os_observer_proc as *const () as usize as isize));
                }
            }
            watch_hwnd(hwnd);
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

    /// 组合串。
    ///
    /// 用 **GCS_COMPREADSTR**（"读音"，就是 nihao），不是 GCS_COMPSTR：
    /// 实测（真机、微软拼音）COMPSTR 返回的是带声调的拼音 `ń é b āo`，
    /// 画到编辑区里完全是乱码；READSTR 才是打字的人看到的那串字母。
    pub fn composition() -> String {
        with_context(|himc| unsafe {
            let read = read_str(himc, GCS_COMPREADSTR);
            let comp = read_str(himc, GCS_COMPSTR);
            if std::env::var("ORDITEX_IME_LOG").is_ok() && (!read.is_empty() || !comp.is_empty()) {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                    let _ = writeln!(f, "comp read={read:?} compstr={comp:?}");
                }
            }
            prefer(read, comp)
        })
        .unwrap_or_default()
    }

    /// 把候选窗摆到光标下方。
    ///
    /// 关键调研结论（Chromium `ImeInput::MoveImeWindow`、imgui）：
    /// - 中文输入法用 **CFS_CANDIDATEPOS**（候选窗左上角就是这个点）
    /// - winit 自己用的是 `CFS_EXCLUDE`（"避开这块矩形"），矩形整行高时会被推下去一行
    /// 所以我们在 winit 之后再设一次，用 CANDIDATEPOS，坐标换算成**屏幕坐标**。
    /// 只在**组合进行中**、且位置变化时调一次。
    ///
    /// 教训（用户验收 V01）：之前每帧都调 `ImmSetCompositionWindow`，
    /// 结果微软拼音**直接不出输入法**了 —— 组合窗的位置不该由应用每帧重设。
    /// 现在只动候选窗，用中文输入法的正确风格 `CFS_CANDIDATEPOS`。
    pub fn set_position(client_x: f32, client_y: f32) {
        // 同进程多视口：子窗口的坐标是它自己的客户区，而 `with_context` 拿到的是
        // **主窗口**的输入上下文——照着子窗口的坐标摆，会把主窗口的候选窗挪飞。
        if suppressed() {
            return;
        }
        let key = ((client_x.round() as i32), (client_y.round() as i32));
        if LAST.with(|l| l.get()) == Some(key) {
            return;
        }
        if std::env::var("ORDITEX_IME_LOG").is_ok() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                let _ = writeln!(f, "set_position({}, {})", key.0, key.1);
            }
        }
        LAST.with(|l| l.set(Some(key)));

        let _ = with_context(|himc| unsafe {
            // 组合窗：客户区坐标，落在光标处。**只在组合中、位置变化时**调 —
            // 之前每帧无条件调会把微软拼音直接弄坏（用户验收 V01）。
            // 但不设的话搜狗会把组合串画到下一行（winit 传的是 y+height）。
            let comp = CompositionForm {
                style: CFS_POINT,
                point: Point { x: key.0, y: key.1 },
                // rcArea 必须清零：留着旧值会让搜狗按"避开这块"重新摆
                area: Rect::default(),
            };
            // `ORDITEX_IME_NOCOMP=1`：不设组合窗位置，单独验证"只回答
            // IMR_QUERYCHARPOSITION 够不够"（有些输入法被组合窗位置带偏）
            if std::env::var("ORDITEX_IME_NOCOMP").is_err() {
                ImmSetCompositionWindow(himc, &comp);
            }

            // 候选窗：屏幕坐标，光标正下方。
            // ⚠️ 这一段在 2026-12-12 被改成过 `CFS_POINT + 全下标`（参照 JDK 8183504），
            // 在测试机（搜狗）上位置确实变准了，但用户机上（微软拼音）反而更歪，
            // 用户结论是"不仅搜狗没好，微软的也坏了" —— 已回滚到这里。
            // （那个候选窗钩子的实现已于 2026-12-14 删除，见 docs/25 第九节 9.1）
            let hwnd = GetActiveWindow();
            let mut screen = Point { x: key.0, y: key.1 };
            if hwnd != 0 {
                ClientToScreen(hwnd, &mut screen);
            }
            let cand = CandidateForm {
                index: 0,
                style: CFS_CANDIDATEPOS,
                point: screen,
                area: Rect::default(),
            };
            ImmSetCandidateWindow(himc, &cand);
        });
    }

    pub fn cancel_composition() {
        let _ = with_context(|himc| unsafe {
            ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        });
    }
}

/// 纯函数（真机日志归纳）：这一条窗口消息是否表示「输入法接管了一次按键」。
/// 只认 `WM_KEYDOWN` / `WM_SYSKEYDOWN` 且 `wParam == VK_PROCESSKEY(0xE5)`；
/// 普通 keydown（如组合结束后的 Backspace `wp=0x08`）、keyup、WM_CHAR 都不算。
pub fn is_ime_processkey_keydown(msg: u32, wp: usize) -> bool {
    matches!(msg, 0x0100 | 0x0104) && wp == 0xE5
}

#[cfg(windows)]
pub use imp::{
    cancel_composition, composition, note_ime_consumed_key, note_ime_raw_processkey, os_composing, os_end_seq, os_start_seq, set_position,
    set_suppressed, suppressed, take_ime_consumed_keys, watch_hwnd,
};

/// 把「IME 以 VK_PROCESSKEY 接管的按键队列」与 winit 还原出的 `egui::Key` 对账（只应在 `Key{pressed:true}` 上调用）：
/// - 队列空 → 这是普通按键，返回 false；
/// - 从队首起找到与该键对应同一个虚拟键的条目（或该 egui 键不在映射表内）→ 返回 true：输入法已消费，应用不得再处理；
/// - 途中虚拟键对不上的队首（winit 没产出 Key 事件的修饰键/扩展键等）→ 丢弃并继续找；找不到就返回 false，
///   绝不把眼前这个真实按键错吞，也不让无用条目挡在后面真正对应的条目之前。
pub fn ime_consumed_key_matches(queue: &mut std::collections::VecDeque<u32>, key: egui::Key) -> bool {
    while let Some(vk) = queue.pop_front() {
        match vk_for_egui_key(key) {
            // 队首与这个 egui 键对应同一个虚拟键：就是它。
            Some(k) if k == vk => return true,
            // 不认识的 egui 键：按位置对应当前队首（调用方只在按下事件上调用）。
            None => return true,
            // 队首不是这个键：它多半是 winit 没有产出 Key 事件的条目（硬件修饰键、扩展键等），
            // 丢弃后继续找；不能让它挡住后面真正对应的条目，也不能把当前真实按键错吞。
            _ => continue,
        }
    }
    false
}

/// `egui::Key` → Windows 虚拟键码（只用于上面的对账；不认识的返回 None）。
pub fn vk_for_egui_key(key: egui::Key) -> Option<u32> {
    use egui::Key;
    Some(match key {
        Key::ArrowDown => 0x28,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::ArrowUp => 0x26,
        Key::Escape => 0x1B,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Enter => 0x0D,
        Key::Space => 0x20,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::A => 0x41, Key::B => 0x42, Key::C => 0x43, Key::D => 0x44, Key::E => 0x45,
        Key::F => 0x46, Key::G => 0x47, Key::H => 0x48, Key::I => 0x49, Key::J => 0x4A,
        Key::K => 0x4B, Key::L => 0x4C, Key::M => 0x4D, Key::N => 0x4E, Key::O => 0x4F,
        Key::P => 0x50, Key::Q => 0x51, Key::R => 0x52, Key::S => 0x53, Key::T => 0x54,
        Key::U => 0x55, Key::V => 0x56, Key::W => 0x57, Key::X => 0x58, Key::Y => 0x59,
        Key::Z => 0x5A,
        Key::Num0 => 0x30, Key::Num1 => 0x31, Key::Num2 => 0x32, Key::Num3 => 0x33, Key::Num4 => 0x34,
        Key::Num5 => 0x35, Key::Num6 => 0x36, Key::Num7 => 0x37, Key::Num8 => 0x38, Key::Num9 => 0x39,
        Key::Comma => 0xBC, Key::Period => 0xBE, Key::Minus => 0xBD, Key::Plus => 0xBB,
        Key::Semicolon => 0xBA, Key::Quote => 0xDE, Key::Slash => 0xBF, Key::Backslash => 0xDC,
        Key::OpenBracket => 0xDB, Key::CloseBracket => 0xDD, Key::Backtick => 0xC0,
        _ => return None,
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::imp::prefer;

    #[test]
    fn compstr_is_used_when_readstr_is_empty() {
        // 微软拼音：READSTR 空、COMPSTR 有（带音节分隔符）
        assert_eq!(prefer(String::new(), "a's'd".into()), "a's'd");
    }

    #[test]
    fn readstr_wins_when_both_present() {
        assert_eq!(prefer("nihao".into(), "nǐ'hǎo".into()), "nihao");
    }

    #[test]
    fn both_empty_means_no_preedit() {
        assert_eq!(prefer(String::new(), String::new()), "");
    }
}

#[cfg(not(windows))]
pub fn composition() -> String {
    String::new()
}

#[cfg(not(windows))]
pub fn cancel_composition() {}

#[cfg(not(windows))]
pub fn set_position(_client_x: f32, _client_y: f32) {}

#[cfg(not(windows))]
pub fn watch_hwnd(_hwnd: isize) {}

#[cfg(not(windows))]
pub fn os_composing() -> bool {
    false
}

#[cfg(not(windows))]
pub fn os_end_seq() -> u64 {
    0
}

#[cfg(not(windows))]
pub fn os_start_seq() -> u64 {
    0
}

#[cfg(not(windows))]
pub fn note_ime_consumed_key(_vk: u32) {}

#[cfg(not(windows))]
pub fn note_ime_raw_processkey(_lp: isize) {}

#[cfg(not(windows))]
pub fn take_ime_consumed_keys() -> Vec<u32> {
    Vec::new()
}
