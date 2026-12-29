use egui::{Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{CloseIntent, Document, OrditexApp};
use orditex_store::{Project, Wal};

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("s02-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn test_ctx() -> egui::Context { let ctx = egui::Context::default(); orditex_gui::fonts::install(&ctx); ctx }
fn frame_at(ctx: &egui::Context, app: &mut OrditexApp, t: f64) {
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
    let _ = ctx.run(raw, |c| app.ui(c));
}
fn make_project(tag: &str, initial: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = tmpdir(tag);
    let a = dir.join("a.md");
    std::fs::write(&a, initial).unwrap();
    let _p = Project::create(&dir, "t").unwrap();
    (dir, a)
}
fn app_with_project(dir: &std::path::Path, a: &std::path::Path) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(Project::open(dir).unwrap());
    app.docs.clear();
    app.docs.push(Document::from_path(a.to_path_buf()).unwrap());
    app.active = 0;
    app
}

#[test]
fn s02_a_status_word_count_uses_the_same_algorithm_as_manifest_and_cli() {
    for text in ["", "普通中文，标点。", "2026", "A1B", "甲 2026 乙", "𠀀扩展汉字", "こんにちは", "hello-world 42", "空 格\n换行"] {
        let mut d = Document::untitled(orditex_gui::i18n::Lang::Zh);
        d.buffer = DocBuffer::from_text(text.to_string());
        assert_eq!(d.word_count(), orditex_store::count_words(text) as usize, "同一文本两套算法必须一致: {text:?}");
    }
    let mut big = Document::untitled(orditex_gui::i18n::Lang::Zh);
    big.buffer = DocBuffer::from_text("甲".repeat((2 << 20) / 3 + 2));
    assert_eq!(big.word_count(), 0, "超过 2MiB 不逐字统计；调用方必须显示未知（—），不能当零字");
}

#[test]
fn s02_b_gui_save_and_failure_do_not_leave_stale_or_early_manifest_counts() {
    let (dir, a) = make_project("save", &"甲".repeat(9));
    let mut app = app_with_project(&dir, &a);
    assert_eq!(app.doc().word_count(), 9);
    app.doc_mut().buffer = DocBuffer::from_text("甲".repeat(164));
    app.doc_mut().dirty = true;
    // 保存失败（冲突保护）不能提前更新清单。
    app.doc_mut().write_conflict = true;
    app.run_command(orditex_core::CommandId::DocSave);
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 9, "失败保存不能提前改字数");
    app.doc_mut().write_conflict = false;
    app.run_command(orditex_core::CommandId::DocSave);
    assert_eq!(app.doc().word_count(), 164, "字数算法应与清单/CLI一致");
    assert!(!app.doc().dirty);
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 164, "GUI 普通保存后清单立即为 164");
    assert_eq!(Project::open(&dir).unwrap().node("a.md").unwrap().meta.words, 164, "磁盘清单持久化");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn s02_b_close_queue_and_detached_close_save_refresh_manifest() {
    // 关闭确认里选保存（已有路径）：旧实现直接 save 后弹队列，漏掉字数索引同步。
    let (dir, a) = make_project("close-queue", &"甲".repeat(9));
    let mut app = app_with_project(&dir, &a);
    app.doc_mut().buffer = DocBuffer::from_text("甲".repeat(164));
    app.doc_mut().dirty = true;
    app.close_victims = vec![0];
    app.pending_intent = Some(CloseIntent::Tabs);
    app.save_queue = vec![0];
    let ctx = test_ctx();
    app.process_save_queue(&ctx);
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 164, "关闭队列保存应同步字数");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);

    // 拆窗已有路径关闭保存：移除文档对象前按 serial 同步清单。
    let (dir, a) = make_project("detached-close", &"甲".repeat(9));
    let mut app = app_with_project(&dir, &a);
    app.doc_mut().buffer = DocBuffer::from_text("甲".repeat(164));
    app.doc_mut().dirty = true;
    let vid = app.detach_tab_ex(0).expect("应拆出窗口");
    app.save_then_close_detached(&ctx, vid);
    assert!(app.detached.is_empty(), "保存成功后原拆窗应关闭");
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 164, "拆窗关闭保存应同步字数");
    assert_eq!(Project::open(&dir).unwrap().node("a.md").unwrap().meta.words, 164);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn s02_b_external_edit_and_reopen_refresh_manifest_sidebar_without_extra_snapshot() {
    let (dir, a) = make_project("external", &"甲".repeat(9));
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    assert!(app.open_existing_project_at(&dir), "应能打开工程: {:?}", app.last_error);
    // 外部程序（或 CLI 之外的编辑）把同一份已保存稿件改成 164 字。
    std::fs::write(&a, "甲".repeat(164)).unwrap();
    orditex_gui::sidebar::actions::refresh_sidebar_from_disk(&mut app);
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 164, "明确刷新后内存清单为 164");
    assert_eq!(Project::open(&dir).unwrap().node("a.md").unwrap().meta.words, 164, "刷新应持久化清单");
    assert!(!dir.join(".orditex").join("history").join("index.json").exists(), "刷新只重算元数据，不制造快照");
    let ctx = test_ctx();
    frame_at(&ctx, &mut app, 1.0);
    let row = app.sidebar.rows.iter().find(|r| r.key == "a.md").expect("侧栏行");
    assert_eq!(row.words, 164, "侧栏行显示 164");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲".repeat(164), "刷新不改正文");
    let _ = std::fs::remove_dir_all(&dir);

    // 关闭后外部再改，重开工程也必须刷新旧清单缓存。
    let (dir, a) = make_project("reopen", &"甲".repeat(9));
    std::fs::write(&a, "甲".repeat(164)).unwrap();
    let mut app2 = OrditexApp::new_for_test();
    app2.persist_to_disk = false;
    assert!(app2.open_existing_project_at(&dir), "应能重开工程: {:?}", app2.last_error);
    assert_eq!(app2.project.as_ref().unwrap().node("a.md").unwrap().meta.words, 164, "工程重开刷新旧清单");
    let ctx = test_ctx();
    frame_at(&ctx, &mut app2, 1.0);
    let row = app2.sidebar.rows.iter().find(|r| r.key == "a.md").expect("重开后侧栏行");
    assert_eq!(row.words, 164);
    assert_eq!(Project::open(&dir).unwrap().node("a.md").unwrap().meta.words, 164);
    let _ = std::fs::remove_dir_all(&dir);
}
