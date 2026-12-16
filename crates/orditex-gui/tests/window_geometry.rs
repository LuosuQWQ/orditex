//! 真机（真实桌面）窗口几何验收：IX-01（150% 缩放最大化）、IX-06（把标签甩出去落在落点）。
//!
//! ```powershell
//! cargo test -p orditex-gui --test window_geometry -- --ignored --nocapture
//! ```
#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_orditex");
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[link(name = "user32")]
unsafe extern "system" {
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn mouse_event(flags: u32, dx: u32, dy: u32, data: u32, extra: usize);
    fn GetSystemMetrics(i: i32) -> i32;
}

const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
const MOUSEEVENTF_LEFTUP: u32 = 0x0004;

fn workdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/real");
    let _ = std::fs::create_dir_all(&base);
    let d = base.join(format!("g-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cleanup_orditex() {
    let _ = Command::new("taskkill").args(["/IM", "orditex.exe", "/F"]).output();
    std::thread::sleep(Duration::from_millis(400));
}

fn wait_main(pid: u32) -> (isize, String) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let wins = orditex_gui::win::windows_of_pid(pid);
        if let Some((h, t)) = wins.into_iter().find(|(_, t)| t.to_lowercase().contains("orditex")) {
            return (h, t);
        }
        if Instant::now() >= deadline {
            panic!("等不到窗口");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn click_double(x: i32, y: i32) {
    unsafe {
        SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(150));
        for _ in 0..2 {
            mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
            std::thread::sleep(Duration::from_millis(40));
            mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
            std::thread::sleep(Duration::from_millis(120));
        }
    }
}

fn drag(x1: i32, y1: i32, x2: i32, y2: i32) {
    unsafe {
        SetCursorPos(x1, y1);
        std::thread::sleep(Duration::from_millis(200));
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(200));
        for i in 1..=12 {
            let x = x1 + (x2 - x1) * i / 12;
            let y = y1 + (y2 - y1) * i / 12;
            SetCursorPos(x, y);
            std::thread::sleep(Duration::from_millis(60));
        }
        std::thread::sleep(Duration::from_millis(300));
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// IX-01：150% 缩放下双击标题栏最大化，窗口必须**留在屏幕内**（不能开成 2182×1390）。
#[test]
#[ignore = "需要真实桌面 + 150% 缩放"]
fn ix01_maximize_at_150pct_stays_on_screen() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cleanup_orditex();
    let dir = workdir("ix01");
    let a = dir.join("a.md");
    std::fs::write(&a, "# A\n\n甲\n").unwrap();
    let child = Command::new(BIN).arg(&a).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let (hwnd, _) = wait_main(child.id());
    let (l, t, r, b) = orditex_gui::win::window_rect(hwnd).expect("拿不到窗口矩形");
    // 双击标题栏中间（标题栏高 36pt，取 y+18）
    click_double(l + (r - l) / 2, t + 18);
    std::thread::sleep(Duration::from_millis(800));
    let (l2, t2, r2, b2) = orditex_gui::win::window_rect(hwnd).expect("拿不到窗口矩形");
    let (sw, sh) = unsafe { (GetSystemMetrics(0), GetSystemMetrics(1)) };
    println!("screen={sw}x{sh} before=({l},{t},{r},{b}) after=({l2},{t2},{r2},{b2})");
    // DWM 最大化窗口左右各外扩约 8px；允许 12px 的余量
    assert!(l2 >= -12 && t2 >= -12, "最大化后左上角跑出屏幕：({l2},{t2})");
    assert!(r2 <= sw + 12 && b2 <= sh + 12, "最大化后右下角跑出屏幕：({r2},{b2}) screen={sw}x{sh}");
    let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/F"]).output();
    let _ = std::fs::remove_dir_all(&dir);
}

/// IX-06：把标签甩到 (300,400) 松手，新窗口必须落在**落点**（抓点偏移内），不能是级联位置。
#[test]
#[ignore = "需要真实桌面（鼠标拖动）"]
fn ix06_dragged_out_window_lands_at_the_drop_point() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cleanup_orditex();
    let dir = workdir("ix06");
    let a = dir.join("a.md");
    std::fs::write(&a, "# A\n\n甲\n").unwrap();
    let child = Command::new(BIN).arg(&a).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let (hwnd, _) = wait_main(child.id());
    let (l, t, _r, _b) = orditex_gui::win::window_rect(hwnd).expect("拿不到窗口矩形");
    // 标签：标题栏 36 + 标签栏 34 → 垂直中点约 +53；水平取窗口左边 +30
    let tx = l + 30;
    let ty = t + 53;
    let (dx, dy) = (300, 400);
    // 先单击一下把窗口激活 + 选中这个标签（未激活窗口的第一下点击可能只用来聚焦）
    unsafe {
        SetCursorPos(tx, ty);
        std::thread::sleep(Duration::from_millis(150));
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(40));
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        std::thread::sleep(Duration::from_millis(300));
    }
    drag(tx, ty, dx, dy);

    // 新窗口：标题里带 a.md 的、且不是原来那个 hwnd
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut found = None;
    while Instant::now() < deadline {
        if let Some((h, rect)) = orditex_gui::win::windows_of_pid(child.id())
            .into_iter()
            .find(|(h, t)| *h != hwnd && t.contains("a.md"))
            .and_then(|(h, _)| orditex_gui::win::window_rect(h).map(|r| (h, r)))
        {
            found = Some((h, rect));
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let (nh, rect) = found.expect("没有拆出第二个窗口");
    println!("detached hwnd={nh} rect={rect:?} drop=({dx},{dy})");
    // 抓点在标签内偏移（≤60）与标题栏 12pt 的范围内，允许 60px 误差
    assert!(rect.0 >= dx - 90 && rect.0 <= dx, "新窗口左边 {} 不在落点 {} 附近（IX-06）", rect.0, dx);
    assert!(rect.1 >= dy - 60 && rect.1 <= dy, "新窗口上边 {} 不在落点 {} 附近（IX-06）", rect.1, dy);
    let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/F"]).output();
    let _ = std::fs::remove_dir_all(&dir);
}
