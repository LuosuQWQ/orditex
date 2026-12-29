use std::sync::Mutex;

use orditex_core::TextBuffer;
use orditex_gui::app::{Document, OrditexApp};
use orditex_store::{Project, Wal};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn standalone_base() -> std::path::PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<std::path::PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("second-batch-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let _ = standalone_base();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("second-batch-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn body(d: &Document) -> String { d.buffer.slice(0..d.buffer.len_bytes()).to_string() }

#[test]
fn p101_locked_and_readonly_empty_list_or_quote_enter_never_writes() {
    for sample in ["- ", "> "] {
        for readonly in [false, true] {
            let dir = tmpdir(&format!("enter-{}-{readonly}", if sample.starts_with('-') { "list" } else { "quote" }));
            let a = dir.join("doc.md");
            std::fs::write(&a, sample).unwrap();
            let mut doc = Document::from_path(a.clone()).unwrap();
            doc.cursor = doc.buffer.len_bytes();
            if readonly { doc.readonly = true; } else { doc.locked = true; }
            let before = body(&doc);
            let wal = Wal::new(&orditex_store::standalone::state_root_for(&a));
            doc.enter();
            assert_eq!(body(&doc), before, "只读/锁定时空列表/引用 Enter 不得改正文: {sample:?}");
            assert!(!doc.dirty, "只读/锁定时空项回车不得标脏");
            assert!(!doc.undo.can_undo(), "只读/锁定时空项回车不得留下撤销步骤");
            assert_eq!(wal.pending("doc.md").unwrap(), 0, "只读/锁定时空项回车不得写 WAL");

            doc.readonly = false;
            doc.locked = false;
            doc.cursor = doc.buffer.len_bytes();
            doc.enter();
            assert_eq!(body(&doc), "", "解锁后仍能正常结束空列表/空引用: {sample:?}");
            assert!(doc.dirty && doc.undo.can_undo());
            assert_eq!(wal.pending("doc.md").unwrap(), 1, "解锁后的正常结束应只记一条 WAL");
            drop(doc);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

fn project_app(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, OrditexApp) {
    let dir = tmpdir(tag);
    let _project = Project::create(&dir, "t").unwrap();
    let a = dir.join("a.md");
    std::fs::write(&a, "旧正文\n").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(Project::open(&dir).unwrap());
    app.docs.clear();
    app.docs.push(Document::from_path(a.clone()).unwrap());
    app.active = 0;
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("新增");
    (dir, a, app)
}

#[test]
fn p105_body_saved_but_snapshot_failure_is_reported_without_faking_body_failure() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (dir, a, mut app) = project_app("snapshot-fail");
    unsafe { std::env::set_var("ORDITEX_TEST_TIMELINE_SNAPSHOT_FAIL", "1"); }
    let saved = app.doc_mut().save();
    if saved { app.sync_saved_doc_word_count(); }
    unsafe { std::env::remove_var("ORDITEX_TEST_TIMELINE_SNAPSHOT_FAIL"); }
    assert!(saved, "正文写入本身成功: {:?}", app.doc().save_error);
    assert!(!app.doc().dirty, "正文已落盘，不能因快照失败把文档重新标脏/判为保存失败");
    let disk = std::fs::read_to_string(&a).unwrap();
    assert!(disk.contains("新增"), "正文读回应包含新增内容: {disk:?}");
    let msg = app.last_error.clone().unwrap_or_default();
    assert!(msg.contains("正文已保存") && msg.contains("自动快照创建失败"), "必须明确区分正文成功与快照失败: {msg:?}");
    assert!(!msg.contains("历史清理失败"), "快照失败不应被误报成清理失败: {msg:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p105_body_saved_but_history_prune_failure_is_reported_separately() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (dir, a, mut app) = project_app("prune-fail");
    unsafe { std::env::set_var("ORDITEX_TEST_TIMELINE_PRUNE_FAIL", "1"); }
    let saved = app.doc_mut().save();
    if saved { app.sync_saved_doc_word_count(); }
    unsafe { std::env::remove_var("ORDITEX_TEST_TIMELINE_PRUNE_FAIL"); }
    assert!(saved, "正文写入本身成功: {:?}", app.doc().save_error);
    assert!(!app.doc().dirty);
    let disk = std::fs::read_to_string(&a).unwrap();
    assert!(disk.contains("新增"));
    let msg = app.last_error.clone().unwrap_or_default();
    assert!(msg.contains("正文已保存") && msg.contains("历史清理失败"), "必须明确报告历史清理失败: {msg:?}");
    assert!(!msg.contains("自动快照创建失败"), "清理失败不应被误报成快照创建失败: {msg:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
