//! 2026-12-15 实机「保存没权限」修复：
//! - 工程内未落盘草稿 Ctrl+S 直接存到工程根，不再弹默认落在管理员目录的另存为；
//! - 已有路径写失败时给出带路径/原因/下一步的提示，不自动弹另存为，原文件字节不变；
//! - 文件模式下的空白草稿仍走另存为。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_core::{CommandId, DocBuffer};
use orditex_gui::app::OrditexApp;
static N: AtomicU64 = AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orditex-fixsave-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn draft(app: &mut OrditexApp, title: &str, body: &str) {
    let d = app.doc_mut();
    d.show_welcome = false;
    d.path = None;
    d.title = title.into();
    d.buffer = DocBuffer::from_text(body.into());
    d.dirty = true;
    d.save_error = None;
}

#[test]
fn project_draft_ctrl_s_saves_into_project_without_save_as_dialog() {
    let dir = tmpdir("project");
    let mut app = OrditexApp::new_for_test();
    app.project = Some(orditex_store::Project::create(&dir, "project").unwrap());
    assert!(app.project.is_some());
    // 已有同名文件：自动避让，绝不覆盖。
    std::fs::write(dir.join("未命名.md"), "existing").unwrap();
    draft(&mut app, "未命名", "第一段正文");
    app.last_error = None;
    app.pending_dialog = None;
    app.run_command(CommandId::DocSave);
    let saved = dir.join("未命名-2.md");
    assert!(app.pending_dialog.is_none(), "工程内保存不该弹另存为");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "第一段正文");
    assert_eq!(std::fs::read_to_string(dir.join("未命名.md")).unwrap(), "existing");
    assert_eq!(app.doc().path.as_deref(), Some(saved.as_path()));
    assert!(!app.doc().dirty);
    assert!(app.last_error.is_none(), "last_error={:?}", app.last_error);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn existing_path_permission_failure_is_explained_not_redirected_to_admin_folder() {
    let dir = tmpdir("readonly");
    let path = dir.join("locked.md");
    std::fs::write(&path, "old bytes").unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&path, perms.clone()).unwrap();

    let mut app = OrditexApp::new_for_test();
    app.doc_mut().show_welcome = false;
    app.doc_mut().path = Some(path.clone());
    app.doc_mut().title = "locked.md".into();
    app.doc_mut().buffer = DocBuffer::from_text("new bytes".into());
    app.doc_mut().dirty = true;
    app.doc_mut().save_error = None;
    app.last_error = None;
    app.pending_dialog = None;
    app.run_command(CommandId::DocSave);

    assert!(app.pending_dialog.is_none(), "写失败不应自动改弹另存为");
    let msg = app.last_error.clone().or_else(|| app.doc().save_error.clone()).unwrap_or_default();
    assert!(msg.contains("locked.md"), "错误必须带具体路径：{msg}");
    assert!(msg.contains("permission_denied") || msg.contains("PermissionDenied") || msg.contains("permission"), "应说明是权限原因：{msg}");
    assert!(msg.contains("另存为") && msg.contains("文档"), "应告诉用户怎么改：{msg}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old bytes", "失败时不能损坏原文件");
    assert!(app.doc().dirty, "没保存成功仍要保持脏标记，不能假装已保存");

    perms.set_readonly(false);
    let _ = std::fs::set_permissions(&path, perms);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_mode_untitled_still_uses_save_as_dialog() {
    let mut app = OrditexApp::new_for_test();
    app.project = None;
    draft(&mut app, "未命名", "abc");
    app.pending_dialog = None;
    app.run_command(CommandId::DocSave);
    assert_eq!(app.pending_dialog, Some(orditex_gui::dialog::Kind::SaveAs));
}
