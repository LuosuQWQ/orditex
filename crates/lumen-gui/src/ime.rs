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
            if std::env::var("LUMEN_IME_LOG").is_ok() && (!read.is_empty() || !comp.is_empty()) {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("lumen-ime.log") {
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
        if std::env::var("LUMEN_IME_LOG").is_ok() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("lumen-ime.log") {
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
            // `LUMEN_IME_NOCOMP=1`：不设组合窗位置，单独验证"只回答
            // IMR_QUERYCHARPOSITION 够不够"（有些输入法被组合窗位置带偏）
            if std::env::var("LUMEN_IME_NOCOMP").is_err() {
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

#[cfg(windows)]
pub use imp::{cancel_composition, composition, set_position, set_suppressed, suppressed};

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
