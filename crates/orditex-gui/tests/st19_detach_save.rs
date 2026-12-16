//! ST-19：拆窗（新进程路线）保存失败时不能把标签拆走。
//!
//! 单独一个测试二进制：要设 `ORDITEX_DETACH_PROCESS=1`（进程级环境变量）。
#![cfg(windows)]

use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;

fn set_readonly(path: &std::path::Path, ro: bool) {
    let mut p = std::fs::metadata(path).unwrap().permissions();
    p.set_readonly(ro);
    std::fs::set_permissions(path, p).unwrap();
}

#[test]
fn st19_detach_aborts_when_save_fails() {
    // 2024 edition：改环境变量是 unsafe；本二进制只有这一条用例
    unsafe { std::env::set_var("ORDITEX_DETACH_PROCESS", "1") };

    let dir = std::env::temp_dir().join(format!("orditex-st19-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.md");
    std::fs::write(&file, "原文\n").unwrap();

    let mut app = OrditexApp::new_for_test();
    app.docs.clear();
    app.docs.push(orditex_gui::app::Document::from_path(file.clone()).expect("能打开"));
    app.active = 0;
    app.doc_mut().insert_text("脏内容");
    assert!(app.doc().dirty, "先弄脏，才有『保存失败』可言");

    // 让保存失败：文件设只读
    set_readonly(&file, true);
    let _ = app.detach_tab_ex(0);

    assert_eq!(
        app.docs[0].path.as_deref(),
        Some(file.as_path()),
        "保存失败时标签必须留在原窗口（以前 `let _ = save()` 之后照样拆走，脏内容就没了）"
    );
    assert!(app.doc().dirty, "保存失败时文档必须还是脏的（不能假装存好了）");
    let msg = app.last_error.clone().unwrap_or_default();
    assert!(
        msg.contains("没有拆出去"),
        "必须告诉用户「没拆出去 + 为什么」，而不是报「已在新窗口打开」；实际：{msg}"
    );

    set_readonly(&file, false);
    let _ = std::fs::remove_dir_all(&dir);
}
