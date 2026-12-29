//! Pure file mode temporary state lives under the standalone appdata base, never in the
//! document directory; project mode keeps project-root `.orditex` unchanged.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use orditex_core::TextBuffer;
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::io::DocIo;
use orditex_store::locks::{LockInfo, LockManager};
use orditex_store::standalone;
use orditex_store::wal::Wal;
use orditex_store::Project;

static SERIAL: Mutex<()> = Mutex::new(());

fn standalone_base() -> PathBuf {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("file-mode-state-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}

fn case_dir(tag: &str) -> PathBuf {
    let _ = standalone_base();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("file-mode-state-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn write_lock_file(root: &Path, doc_key: &str, pid: u32) -> PathBuf {
    let lm = LockManager::new(root);
    let path = lm.path_for(doc_key);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let info = LockInfo::new(doc_key, pid, SystemTime::now());
    let mut bytes = serde_json::to_vec(&info).unwrap();
    bytes.push(b'\n');
    std::fs::write(&path, bytes).unwrap();
    path
}

fn body(d: &Document) -> String {
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

#[test]
fn file_mode_open_uses_standalone_state_and_never_creates_doc_dir_metadata() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("open");
    let file = dir.join("故事.md");
    std::fs::write(&file, "第一段\n").unwrap();
    let state = standalone::state_root_for(&file);
    assert!(!state.exists(), "打开前不应预建状态根");

    let mut app = OrditexApp::new_for_test();
    app.hot_exit = true;
    app.persist_to_disk = false;
    app.docs.clear();
    app.docs.push(Document::from_path(file.clone()).expect("能打开独立文件"));
    app.active = 0;

    let d = app.doc();
    assert_eq!(body(d), "第一段\n");
    assert!(d.io.lock_err.is_none(), "独立文件应正常持锁: {:?}", d.io.lock_err);
    assert!(!d.readonly);
    let lock_path = d.io.lock_path().expect("应持锁");
    assert!(lock_path.starts_with(state.join(".orditex").join("locks")), "{:?}", lock_path);
    assert!(lock_path.is_file());
    assert_eq!(d.io.standalone_root(), Some(state.as_path()));
    assert!(!dir.join(".orditex").exists(), "纯文件模式绝不写文稿目录 .orditex");

    // 文件模式不写会话（窗口几何走 config.json）
    assert_eq!(app.session_root(), None);
    app.save_session();
    assert!(!dir.join(".orditex").exists(), "save_session 不得在文稿旁写 session/workspace");
    assert!(!state.join(".orditex").join("session").exists(), "文件模式不写任何会话目录");

    drop(app);
    assert!(!lock_path.exists(), "drop 后锁文件应释放");
    assert!(!state.exists(), "drop 后空状态根及 .orditex 应被清理");
    assert!(!dir.join(".orditex").exists());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "第一段\n");
    cleanup(&dir);
}

#[test]
fn file_mode_edit_wal_is_in_state_root_and_cleaned_after_save_and_drop() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("wal-save");
    let file = dir.join("稿.md");
    std::fs::write(&file, "旧\n").unwrap();
    let state = standalone::state_root_for(&file);

    let mut doc = Document::from_path(file.clone()).expect("能打开");
    doc.cursor = doc.buffer.len_bytes();
    doc.insert_text("新");
    assert!(doc.dirty);
    let wal = Wal::new(&state);
    assert_eq!(wal.pending("稿.md").unwrap(), 1, "编辑产生的 WAL 应落在状态根");
    assert!(state.join(".orditex").join("wal").is_dir());
    assert!(!dir.join(".orditex").exists(), "WAL 不得写回文稿目录");

    assert!(doc.save(), "保存应成功: {:?}", doc.save_error);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "旧\n新");
    assert_eq!(wal.pending("稿.md").unwrap(), 0, "保存后 WAL 应清空");
    assert!(!state.join(".orditex").join("wal").exists(), "保存后空 wal 目录应被修剪");
    assert!(state.join(".orditex").join("locks").is_dir(), "文档仍持锁，locks 目录保留");
    assert!(!dir.join(".orditex").exists());

    let lock_path = doc.io.lock_path().expect("仍持锁");
    drop(doc);
    assert!(!lock_path.exists(), "关闭文档后锁文件应删除");
    assert!(!state.exists(), "关闭后空状态根应删除");
    assert!(!dir.join(".orditex").exists());
    cleanup(&dir);
}

#[test]
fn file_mode_mark_saved_prunes_empty_wal_dir() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("mark-saved");
    let file = dir.join("文档.md");
    std::fs::write(&file, "甲\n").unwrap();
    let state = standalone::state_root_for(&file);
    let mut io = DocIo::open(&file);
    assert!(io.lock_err.is_none(), "{:?}", io.lock_err);
    io.append_wal(0, 0, "乙");
    let wal = Wal::new(&state);
    assert_eq!(wal.pending("文档.md").unwrap(), 1);
    assert!(state.join(".orditex").join("wal").is_dir());

    // 分片保存完成后调用 mark_saved：水印 + 清理 + 修剪空 wal 目录
    std::fs::write(&file, "乙甲\n").unwrap();
    io.mark_saved(&file);
    assert_eq!(wal.pending("文档.md").unwrap(), 0);
    assert!(!state.join(".orditex").join("wal").exists());
    assert!(!dir.join(".orditex").exists());
    drop(io);
    assert!(!state.exists());
    cleanup(&dir);
}

#[test]
fn file_mode_crash_dead_lock_and_wal_are_recovered_then_cleaned_on_save() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("crash");
    let file = dir.join("崩溃稿.md");
    std::fs::write(&file, "abc\n").unwrap();
    let state = standalone::state_root_for(&file);
    write_lock_file(&state, "崩溃稿.md", 999_999_999);
    let wal = Wal::new(&state);
    wal.record_base_hash("崩溃稿.md", orditex_store::fnv1a64(b"abc\n")).unwrap();
    wal.append_at("崩溃稿.md", 0, 0, "X", "2026-12-16T00:00:00Z").unwrap();
    wal.close_channel("崩溃稿.md");
    assert_eq!(wal.pending("崩溃稿.md").unwrap(), 1);

    let mut doc = Document::from_path(file.clone()).expect("能打开");
    assert!(doc.io.lock_err.is_none(), "死锁应被接管: {:?}", doc.io.lock_err);
    assert_eq!(body(&doc), "Xabc\n", "WAL 应重放");
    assert!(doc.dirty && doc.recovered);
    let lock_path = doc.io.lock_path().expect("已接管锁");
    assert!(lock_path.starts_with(state.join(".orditex").join("locks")));
    let holder = LockManager::new(&state).read("崩溃稿.md").unwrap().expect("锁存在");
    assert_eq!(holder.pid, std::process::id(), "旧死锁应被当前进程接管");

    assert!(doc.save(), "恢复后保存应成功: {:?}", doc.save_error);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Xabc\n");
    assert_eq!(wal.pending("崩溃稿.md").unwrap(), 0);
    assert!(!state.join(".orditex").join("wal").exists());
    assert!(!dir.join(".orditex").exists());

    drop(doc);
    assert!(!lock_path.exists());
    assert!(!state.exists(), "保存并关闭后状态根应完全清理");
    cleanup(&dir);
}

#[test]
fn file_mode_discard_keeps_recovery_wal_evidence_until_save_succeeds() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("discard");
    let file = dir.join("恢复稿.md");
    std::fs::write(&file, "abc\n").unwrap();
    let state = standalone::state_root_for(&file);
    let wal = Wal::new(&state);
    wal.record_base_hash("恢复稿.md", orditex_store::fnv1a64(b"abc\n")).unwrap();
    wal.append_at("恢复稿.md", 0, 0, "X", "2026-12-16T00:00:00Z").unwrap();
    wal.close_channel("恢复稿.md");

    let (text, mut io) = DocIo::load_text_anchored(&file, None);
    assert_eq!(text, "Xabc\n", "旧恢复记录应重放");
    assert_eq!(io.replayed, 1);
    assert!(io.lock_err.is_none());
    let lock_path = io.lock_path().expect("持锁");

    // 本次会话又产生一条编辑，然后明确放弃：只裁掉本次后缀，保留旧恢复证据。
    io.append_wal(0, 0, "Y");
    assert_eq!(Wal::new(&state).pending("恢复稿.md").unwrap(), 2);
    let changed = io.discard_wal_session().expect("放弃会话 WAL 应成功");
    assert!(changed, "应裁掉本次会话追加的 WAL 后缀");
    assert_eq!(Wal::new(&state).pending("恢复稿.md").unwrap(), 1, "旧恢复记录必须保留为非空证据");
    assert!(!dir.join(".orditex").exists());

    // drop = 关闭且不保存：锁释放、空目录修剪，但非空 WAL 及状态根保留。
    drop(io);
    assert!(!lock_path.exists(), "放弃/关闭后锁应释放");
    assert!(!state.join(".orditex").join("locks").exists(), "空 locks 目录应修剪");
    assert!(state.join(".orditex").join("wal").is_dir(), "非空 WAL 目录必须保留");
    assert_eq!(Wal::new(&state).pending("恢复稿.md").unwrap(), 1);
    assert!(!dir.join(".orditex").exists());

    // 再次打开仍能恢复旧记录；这次保存成功才清掉证据。
    let (text2, mut io2) = DocIo::load_text_anchored(&file, None);
    assert_eq!(text2, "Xabc\n", "保存前再次打开仍应恢复旧记录");
    assert_eq!(io2.replayed, 1);
    io2.save(&file, &text2).expect("保存恢复稿应成功");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Xabc\n");
    assert_eq!(Wal::new(&state).pending("恢复稿.md").unwrap(), 0);
    assert!(!state.join(".orditex").join("wal").exists(), "保存成功后空 wal 目录应修剪");
    drop(io2);
    assert!(!state.exists(), "保存并关闭后状态根应清理干净");
    cleanup(&dir);
}

#[test]
fn legacy_file_mode_leftovers_are_cleaned_and_wal_migrated_without_deleting_session() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // (a) 旧版空 .orditex/locks 被清理
    let dir_a = case_dir("legacy-empty");
    let file_a = dir_a.join("空锁稿.md");
    std::fs::write(&file_a, "正文\n").unwrap();
    std::fs::create_dir_all(dir_a.join(".orditex").join("locks")).unwrap();
    let state_a = standalone::state_root_for(&file_a);
    let doc_a = Document::from_path(file_a.clone()).expect("能打开");
    assert!(doc_a.io.lock_err.is_none(), "{:?}", doc_a.io.lock_err);
    assert!(!dir_a.join(".orditex").exists(), "旧版空 .orditex/locks 应被清理");
    assert!(state_a.join(".orditex").join("locks").is_dir(), "新锁应在状态根");
    drop(doc_a);
    assert!(!state_a.exists());
    cleanup(&dir_a);

    // (b) 旧 WAL 迁移 + 非空旧 session 保留
    let dir = case_dir("legacy-wal");
    let file = dir.join("旧稿.md");
    std::fs::write(&file, "原文\n").unwrap();
    let old_wal = Wal::new(&dir);
    old_wal.record_base_hash("旧稿.md", orditex_store::fnv1a64("原文\n".as_bytes())).unwrap();
    old_wal.append_at("旧稿.md", 0, 0, "旧", "2026-12-15T00:00:00Z").unwrap();
    old_wal.close_channel("旧稿.md");
    let old_wal_path = old_wal.path_for("旧稿.md");
    let old_base_path = old_wal_path.with_extension("base");
    assert!(old_wal_path.is_file() && old_base_path.is_file(), "夹具应先生成旧 WAL/base");
    let session_dir = dir.join(".orditex").join("session");
    std::fs::create_dir_all(&session_dir).unwrap();
    let old_session = session_dir.join("session-123.json");
    std::fs::write(&old_session, "{\"version\":1,\"tabs\":[]}").unwrap();

    let state = standalone::state_root_for(&file);
    let (text, mut io) = DocIo::load_text_anchored(&file, None);
    assert_eq!(text, "旧原文\n", "旧 WAL 记录应随迁移一起恢复");
    assert!(io.lock_err.is_none(), "迁移不应降只读: {:?}", io.lock_err);
    assert_eq!(io.replayed, 1);
    assert!(!old_wal_path.exists() && !old_base_path.exists(), "旧 WAL/base 迁移后应删除");
    assert!(old_session.is_file(), "旧版非空 session 文件不得误删");
    assert_eq!(std::fs::read_to_string(&old_session).unwrap(), "{\"version\":1,\"tabs\":[]}");
    assert!(state.join(".orditex").join("wal").is_dir(), "新状态根应有迁移后的 WAL");
    let new_wal = Wal::new(&state);
    assert_eq!(new_wal.pending("旧稿.md").unwrap(), 1);
    assert!(new_wal.path_for("旧稿.md").is_file());
    assert!(new_wal.path_for("旧稿.md").with_extension("base").is_file());

    io.save(&file, &text).expect("保存应成功");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "旧原文\n");
    assert_eq!(new_wal.pending("旧稿.md").unwrap(), 0, "保存成功后迁移来的 WAL 应清掉");
    drop(io);
    assert!(!state.exists(), "关闭后状态根清理");
    assert!(old_session.is_file(), "旧 session 文件仍保留");
    cleanup(&dir);
}

#[test]
fn legacy_live_lock_keeps_document_readonly_and_is_not_deleted() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("legacy-live");
    let file = dir.join("活锁稿.md");
    std::fs::write(&file, "正文\n").unwrap();
    let legacy_lock = write_lock_file(&dir, "活锁稿.md", std::process::id());

    let doc = Document::from_path(file.clone()).expect("能打开");
    let msg = doc.io.lock_err.clone().expect("旧版活锁必须降只读并提示");
    assert!(msg.contains("旧版 orditex"), "{msg}");
    assert!(legacy_lock.is_file(), "活着的旧版锁不得删除");
    assert!(!dir.join(".orditex").join("wal").exists());
    let state = standalone::state_root_for(&file);
    drop(doc);
    assert!(!state.exists(), "新状态根释放后应清理");
    cleanup(&dir);
}

#[test]
fn project_mode_keeps_lock_wal_and_session_in_project_root_not_standalone() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = case_dir("project");
    let _ = Project::create(&dir, "工程回归").unwrap();
    let sub = dir.join("第一卷");
    std::fs::create_dir_all(&sub).unwrap();
    let file = sub.join("第一章.md");
    std::fs::write(&file, "正文\n").unwrap();
    let state = standalone::state_root_for(&file);
    assert!(!state.exists());

    let mut doc = Document::from_path(file.clone()).expect("能打开工程内文档");
    assert!(doc.io.lock_err.is_none(), "{:?}", doc.io.lock_err);
    let lock_path = doc.io.lock_path().expect("应持工程锁");
    assert!(lock_path.starts_with(dir.join(".orditex").join("locks")), "工程锁应在工程根: {:?}", lock_path);
    doc.cursor = doc.buffer.len_bytes();
    doc.insert_text("新");
    let rel = "第一卷/第一章.md";
    let project_wal = Wal::new(&dir);
    assert_eq!(project_wal.pending(rel).unwrap(), 1, "工程 WAL 必须在工程根 .orditex/wal");
    assert!(project_wal.path_for(rel).is_file());
    assert!(!state.exists(), "工程模式绝不在 appdata 生成该文档状态根");
    assert!(!sub.join(".orditex").exists());

    let mut app = OrditexApp::new_for_test();
    app.hot_exit = true;
    app.persist_to_disk = false;
    app.project = Some(Project::open(&dir).unwrap());
    app.docs.clear();
    app.docs.push(doc);
    app.active = 0;
    assert_eq!(app.session_root(), Some(dir.clone()));
    app.save_session();
    let session_file = orditex_gui::session::path_for(&dir, std::process::id());
    assert!(session_file.is_file(), "工程会话应写在工程根 .orditex/session");
    assert!(!state.exists(), "工程模式不得生成 appdata 状态根");
    assert!(lock_path.is_file(), "保存会话不释放工程锁");
    drop(app);
    assert!(!lock_path.exists(), "drop 后工程锁释放");
    assert!(dir.join(".orditex").join("project.json").is_file(), "工程 .orditex 不得被清理");
    cleanup(&dir);
}