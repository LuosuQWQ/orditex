//! ST-26：对话框线程 panic 之后，`BUSY` 必须复位（否则之后所有文件对话框都打不开）。
//!
//! 单独一个测试二进制：要用 `ORDITEX_TEST_DIALOG_PANIC` 钩子（进程级环境变量）。
#![cfg(windows)]

#[test]
fn st26_dialog_busy_resets_after_a_panicking_thread() {
    use orditex_gui::dialog;

    let ctx = eframe::egui::Context::default();
    assert!(!dialog::busy(), "一开始不该是忙的");

    unsafe { std::env::set_var("ORDITEX_TEST_DIALOG_PANIC", "1") };
    dialog::spawn(dialog::Kind::OpenFile, ctx.clone());
    unsafe { std::env::remove_var("ORDITEX_TEST_DIALOG_PANIC") };

    // 等那个线程 panic 完（守卫在 unwind 里复位 BUSY）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline && dialog::busy() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !dialog::busy(),
        "线程 panic 之后 BUSY 必须复位，否则之后所有对话框都打不开（ST-26）"
    );

    // 还能正常再弹一个（这里用会立刻返回的 panic 钩子再验一次「能进得去」）
    unsafe { std::env::set_var("ORDITEX_TEST_DIALOG_PANIC", "1") };
    dialog::spawn(dialog::Kind::OpenFolder, ctx);
    unsafe { std::env::remove_var("ORDITEX_TEST_DIALOG_PANIC") };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline && dialog::busy() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!dialog::busy(), "第二次也必须能收尾");
}
