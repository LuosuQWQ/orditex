//! ST-11 续：同一条配置错误反复出现时，提示条不许一条条往上叠。
//!
//! 和 `st11_config_save.rs` 一样要改 `LOCALAPPDATA`（进程级环境变量），所以**单独一个
//! 测试二进制**：同进程并行跑会互相污染。
#![cfg(windows)]

use orditex_gui::app::OrditexApp;



/// 同一条配置错误反复出现时，**提示条不能一条条往上叠**（用户："反复弹红色 toast"）。
///
/// 提示条留 8 秒，两次改档间隔不到 1 秒的话，不去重就会同时挂着两条一模一样的红条
/// （`save_error` 那条早就去重了，`last_error` 这条路漏了）。
#[test]
fn repeated_config_failures_do_not_stack_toasts() {
    let blocker = std::env::temp_dir().join(format!("orditex-st11-stack-{}", std::process::id()));
    let _ = std::fs::remove_file(&blocker);
    std::fs::write(&blocker, b"not a dir").unwrap();
    unsafe { std::env::set_var("LOCALAPPDATA", &blocker) };

    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = true; // 临时 LOCALAPPDATA 指向 blocker，专门验证失败可见
    for _ in 0..3 {
        let ok = app.persist_config();
        assert!(!ok, "写不进去必须返回 false");
        // 让 UI 跑一帧：`last_error` 是在 ui() 里转成提示条的
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |c| app.ui(c));
    }
    let same: Vec<&String> = app.toasts.iter().filter(|t| t.text.contains("配置没写进磁盘")).map(|t| &t.text).collect();
    assert_eq!(same.len(), 1, "同一条配置错误叠了 {} 条提示：{same:?}", same.len());

    let _ = std::fs::remove_file(&blocker);
}
