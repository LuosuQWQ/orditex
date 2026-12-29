use egui::{Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::{Document, OrditexApp};
use orditex_store::{Project, Wal};

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("detach02-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn ctx() -> egui::Context { let c = egui::Context::default(); orditex_gui::fonts::install(&c); c }
fn frame_at(ctx: &egui::Context, app: &mut OrditexApp, t: f64) {
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
    let _ = ctx.run(raw, |c| app.ui(c));
}
fn project_files(tag: &str) -> (std::path::PathBuf, [std::path::PathBuf; 3]) {
    let dir = tmpdir(tag);
    let a = dir.join("a.md"); let b = dir.join("b.md"); let c = dir.join("c.md");
    std::fs::write(&a, "A0\n").unwrap(); std::fs::write(&b, "B0\n").unwrap(); std::fs::write(&c, "C0\n").unwrap();
    let _p = Project::create(&dir, "t").unwrap();
    (dir, [a, b, c])
}
fn app_abc(dir: &std::path::Path, files: &[std::path::PathBuf; 3]) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(Project::open(dir).unwrap());
    app.docs.clear();
    for p in files { app.docs.push(Document::from_path(p.clone()).unwrap()); }
    app.active = 0;
    let _ = app.detach_tab_ex(2).expect("拆出 C");
    app.active = 0;
    app
}

#[test]
fn detach02_timed_autosave_stays_active_only_background_and_detached_keep_wal() {
    let (dir, files) = project_files("autosave");
    let mut app = app_abc(&dir, &files);
    let c_serial = app.detached[0].doc.serial;
    for (i, suffix) in [(0usize, "A1"), (1, "B1")] {
        let d = &mut app.docs[i]; d.cursor = d.buffer.len_bytes(); d.insert_text(suffix);
    }
    {
        let d = &mut app.detached[0].doc; d.cursor = d.buffer.len_bytes(); d.insert_text("C1");
    }
    let _ = c_serial;
    app.config.autosave_secs = 1;
    let c = ctx();
    for t in 1..=4 { frame_at(&c, &mut app, t as f64); }
    let a = std::fs::read_to_string(&files[0]).unwrap();
    let b = std::fs::read_to_string(&files[1]).unwrap();
    let cc = std::fs::read_to_string(&files[2]).unwrap();
    assert!(a.contains("A1") && !app.docs[0].dirty, "主窗 active A 应按周期写盘: {a:?}; save_error={:?}; wal_err={:?}; write_conflict={}; dirty={}; active={}; doc_title={:?}; docs={:?}; last_auto={}; autosave_secs={}; ui_now={}; readonly={}; locked={}; has_path={}; replay_err={:?}", app.docs[0].save_error, app.docs[0].io.wal_err, app.docs[0].write_conflict, app.docs[0].dirty, app.active, app.doc().title, app.docs.iter().map(|d|d.title.clone()).collect::<Vec<_>>(), app.last_autosave, app.config.autosave_secs, app.ui_now, app.docs[0].readonly, app.docs[0].locked, app.docs[0].path.is_some(), app.docs[0].io.replay_err.clone());
    assert_eq!(b, "B0\n", "后台标签 B 不在已确认的定时自动保存范围内，磁盘原稿保持原样");
    assert_eq!(cc, "C0\n", "拆窗 C 不在已确认的定时自动保存范围内，磁盘原稿保持原样");
    assert!(app.docs[1].dirty, "B 仍为未保存状态，不能丢内存稿");
    assert!(app.detached[0].doc.dirty, "C 仍为未保存状态，不能丢内存稿");
    let wal = Wal::new(&dir);
    assert_eq!(wal.pending("a.md").unwrap(), 0, "A 保存成功后 WAL 收尾");
    assert!(wal.pending("b.md").unwrap() > 0 && wal.pending("c.md").unwrap() > 0, "B/C 继续由 WAL 保护");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn detach02_untitled_never_gets_a_file_from_timed_autosave() {
    let dir = tmpdir("untitled");
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    let mut d = Document::untitled(orditex_gui::i18n::Lang::Zh);
    d.show_welcome = false; d.dirty = true; d.cursor = 0; d.insert_text("临时稿");
    app.docs.push(d); app.active = 0;
    app.config.autosave_secs = 1;
    let c = ctx();
    let before: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    for t in 1..=4 { frame_at(&c, &mut app, t as f64); }
    let after: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(before, after, "未命名稿不得凭自动保存生成文件");
    assert!(app.doc().path.is_none() && app.doc().dirty);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn detach02_large_edit_flush_covers_background_tab_and_detached_window() {
    let (dir, files) = project_files("large-flush");
    let mut app = app_abc(&dir, &files);
    let big_b = "x".repeat(70_000);
    let big_c = "y".repeat(70_000);
    { let d = &mut app.docs[1]; d.cursor = d.buffer.len_bytes(); d.insert_text(&big_b); }
    { let d = &mut app.detached[0].doc; d.cursor = d.buffer.len_bytes(); d.insert_text(&big_c); }
    assert!(app.docs[1].io.flush_required && app.detached[0].doc.io.flush_required, ">64KiB 编辑应要求立即整篇落盘");
    let c = ctx();
    frame_at(&c, &mut app, 1.0);
    let b = std::fs::read_to_string(&files[1]).unwrap();
    let cc = std::fs::read_to_string(&files[2]).unwrap();
    assert!(b.contains(&big_b), "主窗后台标签 B 的大段编辑必须落盘，不能因不是 active 而没有保护");
    assert!(cc.contains(&big_c), "拆窗 C 的大段编辑必须落盘，不能因不在根 active 而没有保护");
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "A0\n", "未编辑的 A 不被改写");
    assert!(!app.docs[1].dirty && !app.docs[1].io.flush_required);
    assert!(!app.detached[0].doc.dirty && !app.detached[0].doc.io.flush_required);
    assert_eq!(app.project.as_ref().unwrap().node("b.md").unwrap().meta.words, orditex_store::count_words(&b));
    assert_eq!(app.project.as_ref().unwrap().node("c.md").unwrap().meta.words, orditex_store::count_words(&cc));
    let _ = std::fs::remove_dir_all(&dir);
}
