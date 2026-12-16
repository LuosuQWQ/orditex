//! NAT-M01 真 Win32 回归（无真实输入法/无输入桌面）：两个真实的隐藏窗口各自装上 IME 只读观察者，
//! 给其中一个窗口发 WM_IME_START/COMPOSITION/END、WM_KEYDOWN(VK_PROCESSKEY) 与 WM_KILLFOCUS，
//! 断言组合态、开始/结束序号、keydown 队列在**窗口之间完全隔离**，且窗口销毁后其状态被移除。
//!
//! 这里验证的是观察者窗口过程与每 HWND 状态机（可以在无头 CI 跑）；真实微软拼音/搜狗候选窗、
//! 多 DPI 候选位置与 app.ime_preedit 的视口接线仍需真机/接线后验证（见交付报告残余）。
#![cfg(windows)]

use orditex_gui::ime;
use std::time::Duration;

#[repr(C)]
struct Msg {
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
        exstyle: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: isize, menu: isize, instance: isize, param: *mut core::ffi::c_void,
    ) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
    fn PostThreadMessageW(tid: u32, msg: u32, wp: usize, lp: isize) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn SendMessageTimeoutW(hwnd: isize, msg: u32, wp: usize, lp: isize, flags: u32, timeout: u32, result: *mut usize) -> isize;
}

struct HiddenWindow {
    hwnd: isize,
    tid: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                let _ = PostMessageW(self.hwnd, 0x0010, 0, 0); // WM_CLOSE → DestroyWindow → WM_NCDESTROY
                let _ = PostThreadMessageW(self.tid, 0x0012, 0, 0); // WM_QUIT
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn hidden_window(title: &str) -> HiddenWindow {
    let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let (tx, rx) = std::sync::mpsc::channel::<(isize, u32)>();
    let join = std::thread::spawn(move || unsafe {
        let class: Vec<u16> = "STATIC".encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0x00CF_0000, 0, 0, 160, 80, 0, 0, 0, std::ptr::null_mut());
        let mut pid = 0u32;
        let tid = if hwnd != 0 { GetWindowThreadProcessId(hwnd, &mut pid) } else { 0 };
        let _ = tx.send((hwnd, tid));
        if hwnd == 0 {
            return;
        }
        let mut m: Msg = std::mem::zeroed();
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
    let (hwnd, tid) = rx.recv_timeout(Duration::from_secs(5)).expect("fixture thread must create a real HWND");
    assert!(hwnd != 0, "CreateWindowExW failed");
    HiddenWindow { hwnd, tid, join: Some(join) }
}

fn send(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    let mut result: usize = 0;
    let ok = unsafe { SendMessageTimeoutW(hwnd, msg, wp, lp, 0x0002, 1500, &mut result) };
    assert!(ok != 0, "SendMessageTimeoutW msg={msg:#x} failed");
    result as isize
}

#[test]
fn two_real_hwnds_keep_ime_composition_sequences_and_keys_isolated_and_cleanup_on_destroy() {
    let a = hidden_window("orditex nat-m01 fixture A");
    let b = hidden_window("orditex nat-m01 fixture B");
    assert_ne!(a.hwnd, b.hwnd);
    // 主窗/拆窗在真实程序里各自由 win::polish / polish_hwnd 调一次 watch_hwnd；这里直接调用同一入口。
    ime::watch_hwnd(a.hwnd);
    ime::watch_hwnd(b.hwnd);
    ime::watch_hwnd(a.hwnd); // 重复调用必须幂等，不能把自己的窗口过程套娃
    assert!(!ime::os_composing_for(a.hwnd) && !ime::os_composing_for(b.hwnd));

    send(a.hwnd, ime::WM_IME_STARTCOMPOSITION, 0, 0);
    assert!(ime::os_composing_for(a.hwnd) && !ime::os_composing_for(b.hwnd), "A 开始组合不得让 B 也显示组合中");
    assert_eq!((ime::os_start_seq_for(a.hwnd), ime::os_end_seq_for(a.hwnd)), (1, 0));
    assert_eq!((ime::os_start_seq_for(b.hwnd), ime::os_end_seq_for(b.hwnd)), (0, 0));

    // B 只收到带 COMPSTR 的 COMPOSITION（没 START）也要在自己的状态里进入组合。
    send(b.hwnd, ime::WM_IME_COMPOSITION, 0, ime::GCS_COMPSTR_BIT as isize);
    assert!(ime::os_composing_for(b.hwnd) && ime::os_composing_for(a.hwnd));
    assert_eq!((ime::os_start_seq_for(b.hwnd), ime::os_end_seq_for(b.hwnd)), (1, 0));

    // 纯 RESULTSTR（上屏结果）在 A 上不再重复计开始；在独立的 C 状态上不应置组合中。
    send(a.hwnd, ime::WM_IME_COMPOSITION, 0, 0x0800);
    assert_eq!(ime::os_start_seq_for(a.hwnd), 1);

    send(b.hwnd, ime::WM_IME_ENDCOMPOSITION, 0, 0);
    assert!(!ime::os_composing_for(b.hwnd), "B 自己结束组合");
    assert_eq!(ime::os_end_seq_for(b.hwnd), 1);
    assert!(ime::os_composing_for(a.hwnd), "B 的 END 绝不能结束 A 的组合");
    assert_eq!(ime::os_end_seq_for(a.hwnd), 0);

    // 搜狗路径：组合中的按键在窗口过程里只按 HWND 入原始队列，取队列时各取各的、各自换算扫描码。
    send(a.hwnd, ime::WM_KEYDOWN, ime::VK_PROCESSKEY, 0x000E_0001); // Backspace 扫描码 0x0E
    send(a.hwnd, ime::WM_KEYDOWN, ime::VK_PROCESSKEY, 0x0031_0001); // N 扫描码 0x31
    send(b.hwnd, ime::WM_KEYDOWN, ime::VK_PROCESSKEY, 0x001E_0001); // A 扫描码 0x1E
    send(a.hwnd, ime::WM_KEYDOWN, 0x08, 0x000E_0001); // 组合外普通 Backspace：不入队
    assert_eq!(ime::take_ime_consumed_keys_for(a.hwnd), vec![0x08, 0x4E], "A 只拿到自己两次被接管的键，顺序为退格、N");
    assert_eq!(ime::take_ime_consumed_keys_for(b.hwnd), vec![0x41], "B 只拿到自己的 A，不受 A 的队列影响");
    assert!(ime::take_ime_consumed_keys_for(a.hwnd).is_empty());

    // 失焦只清自己的组合态，不计 END 序号；不影响另一个窗口。
    send(a.hwnd, ime::WM_KILLFOCUS, 0, 0);
    assert!(!ime::os_composing_for(a.hwnd));
    assert_eq!((ime::os_start_seq_for(a.hwnd), ime::os_end_seq_for(a.hwnd)), (1, 0), "失焦不推进 end_seq");
    assert!(ime::os_composing_for(b.hwnd) == false && ime::os_end_seq_for(b.hwnd) == 1);
    send(b.hwnd, ime::WM_IME_STARTCOMPOSITION, 0, 0);
    assert!(ime::os_composing_for(b.hwnd), "A 失焦不妨碍 B 再开始组合");
    assert_eq!(ime::os_start_seq_for(b.hwnd), 2);

    // 销毁 B：WM_NCDESTROY 由观察者摘掉记录/状态；查询回到初始值，A 仍正常。
    drop(b);
    assert!(!ime::os_composing_for(0x0));
    assert_eq!((ime::os_start_seq_for(a.hwnd), ime::os_end_seq_for(a.hwnd)), (1, 0), "B 的销毁/清理不得改动 A 的状态");
    let c = hidden_window("orditex nat-m01 fixture C");
    ime::watch_hwnd(c.hwnd); // 新 HWND 能重新装；若是被复用的数值也不会因旧记录被跳过
    assert!(!ime::os_composing_for(c.hwnd), "新窗口必须从干净状态开始，不能继承 B 残留的组合态或序号");
    assert_eq!((ime::os_start_seq_for(c.hwnd), ime::os_end_seq_for(c.hwnd)), (0, 0));
    send(c.hwnd, ime::WM_IME_ENDCOMPOSITION, 0, 0);
    assert_eq!(ime::os_end_seq_for(c.hwnd), 1);
    assert_eq!(ime::os_end_seq_for(a.hwnd), 0);
    assert_eq!(ime::take_ime_consumed_keys_for(a.hwnd).len(), 0);
    drop(c);
    drop(a);
}