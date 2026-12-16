//! ST-11：配置落盘失败必须让人看见。
//!
//! 这条用例单独一个测试二进制：它要改 `LOCALAPPDATA`（进程级环境变量），
//! 和别的用例并行跑会互相污染。
#![cfg(windows)]

use orditex_gui::app::OrditexApp;

#[test]
fn st11_config_save_failure_is_visible() {
    // 把 LOCALAPPDATA 指到一个**文件**上：`create_dir_all(<那个文件>/orditex)` 必然失败
    let blocker = std::env::temp_dir().join(format!("orditex-st11-{}", std::process::id()));
    let _ = std::fs::remove_file(&blocker);
    std::fs::write(&blocker, b"not a dir").unwrap();
    // 2024 edition：改环境变量是 unsafe（进程内共享），本二进制只有这一条用例
    unsafe { std::env::set_var("LOCALAPPDATA", &blocker) };

    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = true; // 临时 LOCALAPPDATA 指向 blocker，专门验证失败可见
    let ok = app.persist_config();
    assert!(!ok, "写不进去必须返回 false");
    assert!(
        app.last_error.is_some(),
        "配置写失败必须提示用户（以前 `let _ = config.save()` 静默吞掉，ST-11）"
    );

    let _ = std::fs::remove_file(&blocker);
}
