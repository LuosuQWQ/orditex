use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::sidebar::{build, Mode};
use orditex_store::Project;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("perf-batch3-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn app_with(text: &str) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    let mut d = Document::untitled(orditex_gui::i18n::Lang::Zh);
    d.show_welcome = false;
    d.buffer = DocBuffer::from_text(text.to_string());
    app.docs.push(d); app.active = 0;
    app.ui_now = 10.0;
    app.sync_active_toc();
    app.toc_scan_count = 0; app.toc_scan_bytes = 0; app.sidebar.invalidation_count = 0;
    app
}

#[test]
fn perf01_toc_debounces_plain_typing_but_tracks_headings_fences_undo_and_switch() {
    let mut app = app_with("# 旧标题\n\n正文\n");
    assert!(app.doc().toc.iter().any(|(_, t)| t == "旧标题"));
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    for _ in 0..100 {
        app.doc_mut().insert_text("字");
        app.ui_now += 1.0 / 60.0;
        app.sync_active_toc();
    }
    assert_eq!(app.toc_scan_count, 0, "连续普通输入期间不应每次复制并扫描整段正文");
    assert_eq!(app.toc_scan_bytes, 0);
    assert!(app.sidebar.invalidation_count <= 1, "普通输入不应每键失效侧栏");
    app.ui_now += 0.25;
    app.sync_active_toc();
    assert_eq!(app.toc_scan_count, 1, "停手 200ms 后只补扫一次");
    assert_eq!(app.toc_scan_bytes, app.doc().buffer.len_bytes().min(orditex_gui::app::TOC_MAX_BYTES) as u64);
    assert!(app.doc().toc.iter().any(|(_, t)| t == "旧标题"));

    // 新增标题：停手后刷新；代码围栏里的 # 仍不是标题。
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("\n# 新标题\n\n```\n# 围栏里的假标题\n```\n");
    app.ui_now += 1.0 / 60.0; app.sync_active_toc();
    app.ui_now += 0.25; app.sync_active_toc();
    let toc = app.doc().toc.clone();
    assert!(toc.iter().any(|(_, t)| t == "新标题"));
    assert!(!toc.iter().any(|(_, t)| t.contains("假标题")));

    // 撤销必须让目录恢复；防抖窗口内 ensure_toc_fresh 也立即正确。
    app.doc_mut().undo();
    app.ensure_toc_fresh();
    let toc = app.doc().toc.clone();
    assert!(toc.iter().any(|(_, t)| t == "旧标题"));
    assert!(!toc.iter().any(|(_, t)| t == "新标题"));

    // 切到另一篇文档（serial 变化）立即刷新，不等防抖。
    let mut second = Document::untitled(orditex_gui::i18n::Lang::Zh);
    second.title = "b.md".into(); second.show_welcome = false;
    second.buffer = DocBuffer::from_text("# 第二篇\n\n正文\n".into());
    app.docs.push(second); app.active = 1;
    let before = app.toc_scan_count;
    app.ui_now += 1.0 / 60.0; app.sync_active_toc();
    assert_eq!(app.toc_scan_count, before + 1, "切标签立即刷新目录");
    assert_eq!(app.doc().toc.first().map(|(_, t)| t.as_str()), Some("第二篇"));
}

#[test]
fn perf02_file_list_root_switch_discards_old_rows_and_stale_scan() {
    let slow = tmpdir("switch-old");
    let fast = tmpdir("switch-new");
    for i in 0..300 { std::fs::write(slow.join(format!("old{i:03}.md")), "旧").unwrap(); }
    for i in 0..3 { std::fs::write(fast.join(format!("new{i}.md")), "新").unwrap(); }
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.sidebar.mode = Some(Mode::Files);
    app.sidebar.browse = Some(slow.clone());
    let c = egui::Context::default(); orditex_gui::fonts::install(&c);
    // 启动旧目录扫描（非阻塞返回）；等它完整落一次行，模拟旧列表已显示。
    let _ = build::rows_async(&mut app, &c);
    let mut old_rows = None;
    for _ in 0..2000 {
        if let Some(rows) = build::rows_async(&mut app, &c) { old_rows = Some(rows); break; }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let old_rows = old_rows.expect("旧目录应扫描完成");
    assert!(old_rows.iter().any(|r| r.title.starts_with("old")));
    app.sidebar.rows = old_rows;
    app.sidebar.rows_stamp = build::stamp(&app);
    app.sidebar.rows_dirty = false;

    // 切根：第一次调用必须立刻清空旧根行，且旧扫描结果不能回来冒充新目录。
    app.sidebar.browse = Some(fast.clone());
    app.sidebar.invalidate();
    let first = build::rows_async(&mut app, &c);
    assert!(first.is_none(), "新根扫描未完成时不复用旧根结果");
    assert!(app.sidebar.rows.is_empty(), "切根后旧行必须立即清空，不能拿旧列表做文件操作");
    let mut new_rows = None;
    for _ in 0..2000 {
        if let Some(rows) = build::rows_async(&mut app, &c) { new_rows = Some(rows); break; }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let new_rows = new_rows.expect("新目录应扫描完成");
    assert!(new_rows.iter().any(|r| r.title.starts_with("new")));
    assert!(new_rows.iter().all(|r| !r.title.starts_with("old")), "旧根结果不得冒充新根列表");
    let _ = std::fs::remove_dir_all(&slow);
    let _ = std::fs::remove_dir_all(&fast);
}

#[test]
fn perf03_repeated_saves_keep_latest_content_and_history_consistent() {
    let dir = tmpdir("save-loop");
    let a = dir.join("a.md");
    std::fs::write(&a, "甲\n").unwrap();
    let _p = Project::create(&dir, "t").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.config.timeline_enabled = true;
    app.project = Some(Project::open(&dir).unwrap());
    app.docs.clear(); app.docs.push(Document::from_path(a.clone()).unwrap()); app.active = 0;
    for i in 0..6 {
        let d = &mut app.docs[0];
        d.cursor = d.buffer.len_bytes();
        d.insert_text(&format!("新增{i}"));
        assert!(d.dirty);
        app.ui_now += 1.0 / 60.0;
        app.run_command(orditex_core::CommandId::DocSave);
        assert!(!app.doc().dirty, "每次保存成功后清脏");
        assert!(std::fs::read_to_string(&a).unwrap().contains(&format!("新增{i}")));
    }
    let latest = std::fs::read_to_string(&a).unwrap();
    assert!(latest.contains("新增0") && latest.contains("新增5"));
    let hist = orditex_store::timeline::HistoryStore::new(&dir);
    let snaps = hist.file_snapshots("a.md").unwrap();
    assert!(snaps.len() >= 6, "每次内容变化的真实保存都应留下快照，不能因延后清理而漏记");
    assert_eq!(app.project.as_ref().unwrap().node("a.md").unwrap().meta.words, orditex_store::count_words(&latest));
    let _ = std::fs::remove_dir_all(&dir);
}
