//! 2026-12-15：工程内未命名稿直接落盘；打开 md 时按工程/文件模式隔离到独立主窗口。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_core::{CommandId, DocBuffer};
use orditex_gui::app::{Document, OrditexApp, OpenRoute};
use orditex_gui::i18n::Lang;
use orditex_store::Project;

static N: AtomicU64 = AtomicU64::new(0);

fn base(tag: &str) -> PathBuf {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("mode-fixes-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn project(base: &Path, name: &str, file: &str) -> PathBuf {
    let root = base.join(name);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(file), format!("# {file}\n\n正文\n")).unwrap();
    Project::create(&root, name).unwrap();
    root
}

fn canonical(p: &Path) -> PathBuf { std::fs::canonicalize(p).unwrap() }

#[test]
fn project_mode_new_document_is_temporary_until_saved_into_project_root() {
    let b = base("new-doc");
    let root = project(&b, "Book", "existing.md");
    let mut app = OrditexApp::new_for_test();
    app.project = Some(Project::open(&root).unwrap());
    assert!(app.doc().show_welcome);
    // Start from two stale welcome placeholders; creating a temp new doc must remove those ghosts.
    app.docs.push(Document::untitled(Lang::Zh));
    app.active = app.docs.len() - 1;
    assert_eq!(app.docs.len(), 2);
    app.new_doc();
    assert_eq!(app.docs.len(), 1, "welcome ghosts removed, new temp tab added");
    assert!(app.docs.iter().all(|d| !d.show_welcome), "welcome placeholder must not remain");
    let d = app.doc();
    assert_eq!(d.path, None, "+ / new_doc in project mode creates an in-memory temp doc first");
    assert!(!d.dirty && !d.show_welcome && d.title == "未命名.md");
    assert!(!root.join("未命名.md").exists(), "creating the tab must not eagerly create a disk file");
    // First save directly materialises into the project root, no save-as dialog / location picker.
    app.doc_mut().buffer = DocBuffer::from_text("第一章".into());
    app.doc_mut().dirty = true;
    app.pending_dialog = None;
    app.run_command(CommandId::DocSave);
    assert_eq!(app.pending_dialog, None, "project temp save never asks for a location");
    assert_eq!(app.doc().path.as_deref(), Some(root.join("未命名.md").as_path()));
    assert!(root.join("未命名.md").is_file());
    assert_eq!(std::fs::read_to_string(root.join("未命名.md")).unwrap(), "第一章");
    assert!(!app.doc().dirty);
    assert!(Project::open(&root).unwrap().docs().iter().any(|r| r.replace('\\', "/") == "未命名.md"), "saved file is registered in project manifest/Binder");
    // Another + creates another temp; saving directly picks a unique project-root name without overwriting.
    app.new_doc();
    assert_eq!(app.docs.len(), 2);
    assert_eq!(app.doc().path, None, "second temp also starts pathless");
    app.doc_mut().buffer = DocBuffer::from_text("第二章".into());
    app.doc_mut().dirty = true;
    app.run_command(CommandId::DocSave);
    let second = app.doc().path.clone().expect("second temp saved into project root");
    assert_eq!(second, root.join("未命名-2.md"));
    assert!(second.is_file());
    assert_eq!(std::fs::read_to_string(root.join("未命名.md")).unwrap(), "第一章", "existing manuscript untouched");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "第二章");
    assert_eq!(app.docs.len(), 2, "saving keeps both tabs");
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn opening_markdown_routes_by_current_mode_and_project_membership() {
    let b = base("route");
    let a = project(&b, "A", "a.md");
    let bproj = project(&b, "B", "b.md");
    let plain = b.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("c.md"), "# C\n").unwrap();
    let (a, bproj, plain) = (canonical(&a), canonical(&bproj), canonical(&plain));

    // 当前是工程 A 窗口。
    let mut pa = OrditexApp::new_for_test();
    pa.project = Some(Project::open(&a).unwrap());
    pa.doc_mut().show_welcome = false;
    let before = pa.docs.len();
    assert_eq!(pa.route_for_opening(&a.join("a.md")), OpenRoute::CurrentTab, "当前工程内的 md → 加标签");
    assert_eq!(pa.route_for_opening(&bproj.join("b.md")), OpenRoute::NewProjectWindow(bproj.clone()), "别的工程的 md → 新工程主窗口");
    assert_eq!(pa.route_for_opening(&plain.join("c.md")), OpenRoute::NewFileWindow, "工程外的普通 md → 新文件主窗口");
    // 别的工程：当前窗口完全不动，只发出一个带工程根的路由。
    pa.open_any(bproj.join("b.md"));
    assert_eq!(pa.docs.len(), before, "跨工程打开绝不能塞进当前工程窗口");
    assert_eq!(pa.project.as_ref().map(|p| canonical(p.root())), Some(a.clone()));
    assert_eq!(pa.spawned_mode_windows.len(), 1);
    assert_eq!(pa.spawned_mode_windows[0], (Some(bproj.clone()), canonical(&bproj.join("b.md"))));
    // 普通 md：新文件模式窗口，当前工程窗口仍不动。
    pa.open_file_at(plain.join("c.md"));
    assert_eq!(pa.docs.len(), before);
    assert_eq!(pa.spawned_mode_windows.len(), 2);
    assert_eq!(pa.spawned_mode_windows[1], (None, canonical(&plain.join("c.md"))));
    // 当前工程内：正常加标签。
    let own = a.join("new-own.md");
    std::fs::write(&own, "# own\n").unwrap();
    pa.open_file_at(own);
    assert_eq!(pa.docs.len(), before + 1, "当前工程内的 md 加标签");
    assert_eq!(pa.spawned_mode_windows.len(), 2);

    // 当前是文件模式窗口。
    let mut pf = OrditexApp::new_for_test();
    pf.doc_mut().show_welcome = false;
    let before_f = pf.docs.len();
    assert_eq!(pf.route_for_opening(&plain.join("c.md")), OpenRoute::CurrentTab, "文件模式开普通 md → 当前窗口标签");
    pf.open_any(plain.join("c.md"));
    assert_eq!(pf.docs.len(), before_f + 1);
    assert!(pf.spawned_mode_windows.is_empty());
    assert_eq!(pf.route_for_opening(&bproj.join("b.md")), OpenRoute::NewProjectWindow(bproj.clone()), "文件模式开工程里的 md → 新工程主窗口");
    pf.open_any(bproj.join("b.md"));
    assert_eq!(pf.docs.len(), before_f + 1, "工程文件不能塞进文件模式窗口");
    assert_eq!(pf.spawned_mode_windows, vec![(Some(bproj.clone()), canonical(&bproj.join("b.md")))]);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn restoring_project_session_drops_old_welcome_placeholder_tab() {
    use orditex_gui::session::{Session, TabSnapshot};
    let b = base("session-ghost");
    let root = project(&b, "Old", "甲.md");
    std::fs::write(root.join("乙.md"), "# 乙\n").unwrap();
    let _p = Project::open(&root).unwrap();
    let snap = |p: &str, title: &str| TabSnapshot { path: p.into(), title: title.into(), cursor: 0, scroll: 0.0, dirty: false, draft: None, base_hash: None };
    let real1 = root.join("甲.md").to_string_lossy().into_owned();
    let real2 = root.join("乙.md").to_string_lossy().into_owned();
    let sess = Session { tabs: vec![snap("", "未命名.md"), snap(&real1, "甲.md"), snap(&real2, "乙.md")], active: 1, detached_geom: None, version: 1, ..Default::default() };
    orditex_gui::session::save(&root, std::process::id(), &sess, true).unwrap();
    let mut app = OrditexApp::new_for_test();
    app.project = Some(Project::open(&root).unwrap());
    let n = app.restore_session(&root);
    assert_eq!(n, 2, "旧会话的空占位稿不能恢复成标签");
    assert_eq!(app.docs.len(), 2);
    assert!(app.docs.iter().all(|d| d.path.is_some() && !d.show_welcome), "不能留下点开回欢迎页的幽灵标签");
    assert_eq!(app.doc().path.as_deref(), Some(std::path::Path::new(&real1)), "活动标签要映射到原来那份真实文档");
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn startup_recent_project_with_existing_md_has_no_ghost_placeholder() {
    // 实机主路径：启动模式=工程，最近工程里有现成的 未命名.md。以前 open_folder_path 直接在
    // 欢迎占位稿旁边追加真实文件，形成两个同名标签；点第一个就回欢迎页。
    let b = base("startup-ghost");
    let root = project(&b, "StartupGhost", "未命名.md");
    let mut app = OrditexApp::new_for_test();
    assert!(app.doc().show_welcome && app.doc().path.is_none());
    app.config.set_startup(orditex_gui::config::StartupMode::Project);
    app.recent = vec![orditex_gui::session::RecentProject { path: root.to_string_lossy().into_owned(), title: "StartupGhost".into(), opened_at: 1, tabs: 0 }];
    app.apply_startup_mode();
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(root.clone()));
    assert_eq!(app.docs.len(), 1, "只应有真实的 未命名.md 一个标签，不能残留欢迎占位稿");
    assert_eq!(app.doc().path.as_deref(), Some(root.join("未命名.md").as_path()));
    assert!(!app.doc().show_welcome);
    assert!(app.docs.iter().all(|d| d.path.is_some() && !d.show_welcome));
    let _ = std::fs::remove_dir_all(&b);
}
