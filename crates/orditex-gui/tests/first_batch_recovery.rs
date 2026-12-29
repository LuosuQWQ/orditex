use egui::{Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_store::Wal;

fn standalone_base() -> std::path::PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<std::path::PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("first-batch-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}
fn standalone_root_for(path: &std::path::Path) -> std::path::PathBuf {
    let _ = standalone_base();
    orditex_store::standalone::state_root_for(path)
}

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let _ = standalone_base();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("first-batch-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn body(d: &Document) -> String { d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
fn test_ctx() -> egui::Context { let ctx = egui::Context::default(); orditex_gui::fonts::install(&ctx); ctx }
fn frame_at(ctx: &egui::Context, app: &mut OrditexApp, t: f64) {
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
    let _ = ctx.run(raw, |c| app.ui(c));
}
fn app_with(doc: Document) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    app.docs.push(doc);
    app.active = 0;
    app
}

#[test]
fn p003_undo_then_clean_close_does_not_resurrect_or_report_recovery() {
    let dir = tmpdir("undo-close");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    let wal = Wal::new(&standalone_root_for(&a));
    assert_eq!(wal.pending("a.md").unwrap(), 1, "输入必须先写 WAL");
    app.doc_mut().undo();
    assert_eq!(body(app.doc()), "甲");
    assert!(!app.doc().dirty, "撤销回磁盘一致状态后不应脏");
    assert_eq!(wal.pending("a.md").unwrap(), 2, "撤销本身也必须写入补偿 WAL");
    app.close_active();
    assert_eq!(wal.pending("a.md").unwrap(), 0, "正常关闭应清掉本次会话的净零 WAL");
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲", "重开后不能复活已撤销的乙");
    assert!(!reopened.dirty && !reopened.recovered, "不能虚报未保存或已恢复");
    assert!(reopened.io.replay_err.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p003_explicit_discard_clears_only_session_wal_and_startup_does_not_write_乙() {
    let dir = tmpdir("discard");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    assert_eq!(body(app.doc()), "甲乙");
    let ctx = test_ctx();
    let ok = app.discard_tabs_after_confirm(&[0], false, &ctx);
    assert!(ok, "明确放弃应成功收尾：{:?}", app.last_error);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲", "放弃后磁盘原文不变");
    assert_eq!(Wal::new(&standalone_root_for(&a)).pending("a.md").unwrap(), 0, "本次会话 WAL 已清理");
    assert_eq!(orditex_gui::app::startup_recover(&dir), None, "再次带工程启动也不得复活");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲");
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲");
    assert!(!reopened.dirty && !reopened.recovered);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p003_partial_undo_then_new_input_replays_exact_final_state() {
    let dir = tmpdir("partial-undo");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("\n丙");
    app.doc_mut().undo();
    assert_eq!(body(app.doc()), "甲乙");
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("丁");
    assert_eq!(body(app.doc()), "甲乙丁");
    // 不关闭、不保存：模拟异常退出（只丢对象，不跑显式放弃/正常关闭收尾）。
    drop(app);
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲乙丁", "重放必须得到最后受保护的编辑状态，不能复活已撤销的丙或错位");
    assert!(reopened.dirty && reopened.recovered);
    assert!(reopened.io.replay_err.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p003_redo_after_undo_and_save_is_protected_by_wal_not_duplicated() {
    let dir = tmpdir("redo-after-save");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    app.doc_mut().undo();
    assert!(app.doc_mut().save(), "撤销状态下保存应成功: {:?}", app.doc().save_error);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲");
    assert_eq!(Wal::new(&standalone_root_for(&a)).pending("a.md").unwrap(), 0);
    app.doc_mut().redo();
    assert_eq!(body(app.doc()), "甲乙");
    assert_eq!(Wal::new(&standalone_root_for(&a)).pending("a.md").unwrap(), 1, "保存后的重做必须重新进入 WAL");
    drop(app);
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲乙", "重做结果不能因保存清过 WAL 而丢失");
    assert_eq!(body(&reopened).matches('乙').count(), 1, "也不能重复插入");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p004_restore_conflict_blocks_autosave_abandon_and_preserves_original_base() {
    use orditex_gui::session::{Session, TabSnapshot};
    let dir = tmpdir("conflict-autosave");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲甲").unwrap();
    let _ = orditex_store::Project::create(&dir, "conflict-autosave").unwrap();
    let old = orditex_store::fnv1a64("甲甲".as_bytes());
    let sess = Session {
        tabs: vec![TabSnapshot { path: a.to_string_lossy().to_string(), title: "a.md".into(), cursor: 0, scroll: 0.0, dirty: true, draft: Some("甲乙".into()), base_hash: Some(old) }],
        active: 0, ..Default::default()
    };
    orditex_gui::session::save_workspace(&dir, &sess).unwrap();
    std::fs::write(&a, "外部").unwrap();
    let external = std::fs::read(&a).unwrap();

    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.hot_exit = true;
    app.config.autosave_secs = 1;
    app.project = Some(orditex_store::Project::open(&dir).unwrap());
    assert_eq!(app.restore_session(&dir), 1);
    assert_eq!(body(app.doc()), "甲乙", "草稿必须恢复在内存中");
    assert!(app.doc().dirty && app.doc().conflict && app.doc().write_conflict);
    assert_eq!(app.doc().disk_text_hash, Some(old), "旧基线不能被当前外部版本顶替");
    let ctx = test_ctx();
    for t in 1..=5 { frame_at(&ctx, &mut app, t as f64); }
    assert_eq!(std::fs::read(&a).unwrap(), external, "两个自动保存周期后外部版本仍须逐字节不变");
    assert_eq!(body(app.doc()), "甲乙", "内存草稿仍在");

    // 模拟用户选「放弃本次保存」：只关掉弹窗，保护 latch 不解除。
    app.doc_mut().conflict = false;
    for t in 6..=8 { frame_at(&ctx, &mut app, t as f64); }
    assert_eq!(std::fs::read(&a).unwrap(), external, "放弃保存不等于同意覆盖");
    assert!(app.doc().write_conflict && app.doc().dirty);

    // 手动保存也必须被同一闸门挡住，而不是覆盖后再弹窗。
    app.run_command(orditex_core::CommandId::DocSave);
    assert_eq!(std::fs::read(&a).unwrap(), external, "未明确覆盖前手动保存也不得写外部版本");
    assert!(app.doc().conflict && app.doc().write_conflict);
    assert!(app.doc().dirty);

    // 冲突窗口选「另存为…」后取消：保护 latch 仍保留，原磁盘不被覆盖。
    app.doc_mut().conflict = false;
    app.native_dialog_test = Some((orditex_gui::dialog::Kind::SaveAs, None));
    app.run_command(orditex_core::CommandId::DocSaveAs);
    for t in 9..=13 { frame_at(&ctx, &mut app, t as f64); }
    assert_eq!(std::fs::read(&a).unwrap(), external, "取消另存为后外部版本仍不变");
    assert!(app.doc().write_conflict && app.doc().dirty, "取消另存为不能解除冲突保护");
    assert!(app.pending_save.is_none() || app.inflight_save.is_some(), "取消应只清掉对应保存请求");

    // 再次写会话：base_hash 必须仍是旧版甲甲的哈希，不能变成当前外部版本。
    app.doc_mut().conflict = false;
    app.save_session();
    let saved = orditex_gui::session::load_workspace(&dir).expect("会话应写出");
    assert_eq!(saved.tabs[0].base_hash, Some(old), "再次保存会话不能丢弃旧草稿的冲突基准");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p004_large_edit_under_conflict_keeps_flush_flag_and_never_writes_external_version() {
    use orditex_gui::session::{Session, TabSnapshot};
    let dir = tmpdir("conflict-large");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲甲").unwrap();
    let old = orditex_store::fnv1a64("甲甲".as_bytes());
    let sess = Session { tabs: vec![TabSnapshot { path: a.to_string_lossy().to_string(), title: "a.md".into(), cursor: 0, scroll: 0.0, dirty: true, draft: Some("甲乙".into()), base_hash: Some(old) }], active: 0, ..Default::default() };
    orditex_gui::session::save_workspace(&dir, &sess).unwrap();
    std::fs::write(&a, "外部").unwrap();
    let external = std::fs::read(&a).unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.config.autosave_secs = 1;
    app.restore_session(&dir);
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text(&"x".repeat(70_000)); // >64KiB：WAL 不收，只能靠保护性整篇落盘
    assert!(app.doc().io.flush_required, "大段编辑应要求立即整篇落盘");
    let ctx = test_ctx();
    for t in 1..=5 { frame_at(&ctx, &mut app, t as f64); }
    assert_eq!(std::fs::read(&a).unwrap(), external, "冲突未解除时强制刷新也不能覆盖外部版本");
    assert!(app.doc().io.flush_required, "保存未成功后不得清掉大段编辑保护标志");
    assert!(app.doc().dirty && app.doc().write_conflict);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p004_force_save_failure_restores_stamp_so_later_plain_save_still_conflicts() {
    use orditex_gui::io::DocIo;
    let dir = tmpdir("force-fail");
    let a = dir.join("a.md");
    std::fs::write(&a, "a".repeat(2000)).unwrap();
    let mut io = DocIo::open(&a);
    let before_stamp = io.disk_stamp;
    // 外部改成等长不同内容，制造真实冲突。
    std::fs::write(&a, "b".repeat(2000)).unwrap();
    let external = std::fs::read(&a).unwrap();
    // 空内容触发数据暴跌守卫，在写盘前返回失败；force_save 必须恢复原戳。
    let err = io.force_save(&a, "").unwrap_err();
    assert!(err.message.contains("拒绝保存"), "应被数据守卫拒绝: {err}");
    assert_eq!(io.disk_stamp, before_stamp, "覆盖保存失败后必须恢复原磁盘戳");
    let again = io.save(&a, "c".repeat(2000).as_str());
    assert!(again.is_err(), "后续普通保存仍必须报冲突，不能因上次失败永久跳过检查");
    assert_eq!(std::fs::read(&a).unwrap(), external, "外部版本仍逐字节不变");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p004_wal_base_mismatch_blocks_replay_and_startup_recovery_never_writes_disk() {
    let dir = tmpdir("wal-base");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲甲").unwrap();
    let _ = orditex_store::Project::create(&dir, "wal-base").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    let wal = Wal::new(&dir);
    assert_eq!(wal.pending("a.md").unwrap(), 1);
    assert!(wal.path_for("a.md").with_extension("base").exists(), "新 WAL 必须记录所基于的磁盘版本");
    drop(app);
    std::fs::write(&a, "外部").unwrap();
    let external = std::fs::read(&a).unwrap();
    let reopened = Document::from_path(a.clone()).unwrap();
    assert_eq!(body(&reopened), "外部", "基准不符时不能把旧补丁套到外部新版上");
    assert!(reopened.io.replay_err.as_deref().unwrap_or("").contains("版本"), "应明确报告恢复冲突: {:?}", reopened.io.replay_err);
    assert_eq!(std::fs::read(&a).unwrap(), external);
    assert_eq!(wal.pending("a.md").unwrap(), 1, "WAL 必须保留供人工恢复");
    let msg = orditex_gui::app::startup_recover(&dir).expect("启动恢复应报告被阻止");
    assert!(msg.contains("阻止"), "启动恢复错误必须可见，不能静默: {msg}");
    assert_eq!(std::fs::read(&a).unwrap(), external, "startup_recover 也不能先写外部新版");
    assert_eq!(wal.pending("a.md").unwrap(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p003_discard_keeps_older_recovery_wal_and_only_removes_this_sessions_suffix() {
    let dir = tmpdir("discard-prefix");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let wal = Wal::new(&standalone_root_for(&a));
    // 上次崩溃留下的一条更早记录（新版 WAL 必须带基准元数据）。
    wal.record_base_hash("a.md", orditex_store::fnv1a64("甲".as_bytes())).unwrap();
    wal.append_at("a.md", "甲".len(), "甲".len(), "旧", "t1").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    assert_eq!(body(app.doc()), "甲旧", "旧恢复记录应先显示在内存稿中");
    assert!(app.doc().dirty && app.doc().recovered);
    assert_eq!(app.doc().io.wal_base_seq, 1);
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("新");
    assert_eq!(wal.pending("a.md").unwrap(), 2);
    let ctx = test_ctx();
    assert!(app.discard_tabs_after_confirm(&[0], false, &ctx));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲", "磁盘原文不变");
    let left = wal.read("a.md").unwrap();
    assert_eq!(left.len(), 1, "只能删本次会话追加的后缀，旧恢复记录必须保留");
    assert_eq!(left[0].text, "旧");
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲旧", "下次打开仍能恢复更早的崩溃记录");
    assert!(!body(&reopened).contains('新'));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p003_detached_dont_save_clears_session_wal_before_dropping_the_document() {
    let dir = tmpdir("detached-discard");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲").unwrap();
    let mut app = app_with(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("乙");
    let vid = app.detach_tab_ex(0).expect("应拆出窗口");
    assert_eq!(Wal::new(&standalone_root_for(&a)).pending("a.md").unwrap(), 1);
    let ctx = test_ctx();
    app.close_detached_windows(&ctx, &[vid]);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲");
    assert_eq!(Wal::new(&standalone_root_for(&a)).pending("a.md").unwrap(), 0, "拆窗不保存也必须收尾本次会话 WAL");
    let reopened = Document::from_path(a).unwrap();
    assert_eq!(body(&reopened), "甲");
    assert!(!reopened.dirty && !reopened.recovered);
    let _ = std::fs::remove_dir_all(&dir);
}
