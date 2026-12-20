use std::path::{Path, PathBuf};
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::{Mode, RowKind};
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-filenav-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rm(d: &Path) { let _ = std::fs::remove_dir_all(d); }

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn base() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.sidebar_open = true;
        Self { ctx, app, t: 0.0 }
    }
    fn new_files(root: &Path, opened: &Path) -> Self {
        let mut h = Self::base();
        h.app.open_path(opened.to_path_buf());
        h.app.doc_mut().show_welcome = false;
        h.app.project = None;
        h.app.sidebar.mode = Some(Mode::Files);
        h.app.sidebar.browse = Some(root.to_path_buf());
        h.app.sidebar.expanded.clear();
        h.app.sidebar.forward.clear();
        h.app.sidebar.invalidate();
        h.settle(12);
        h
    }
    fn new_binder(project: orditex_store::Project) -> Self {
        let mut h = Self::base();
        h.app.project = Some(project);
        h.app.sidebar.mode = Some(Mode::Binder);
        h.app.sidebar.expanded.clear();
        h.app.sidebar.invalidate();
        h.settle(12);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT; out
    }
    fn idle(&mut self) -> FullOutput { self.frame(vec![]) }
    fn settle(&mut self, n: usize) { for _ in 0..n { let _ = self.idle(); } }
    fn click_at(&mut self, p: Pos2, settle: usize) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let out = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(settle);
        out
    }
}
fn row_center(h: &H, key: &str) -> Pos2 {
    h.app.sidebar.row_hits.iter().find(|(k, _)| k == key).map(|(_, r)| r.center()).unwrap_or_else(|| panic!("row {key} not painted; have {:?}", h.app.sidebar.row_hits.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()))
}
fn keys(h: &H) -> Vec<String> { h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect() }
fn type_text(h: &mut H, s: &str) { let _ = h.frame(vec![Event::Text(s.to_string())]); h.settle(2); }
fn painted(out: &FullOutput) -> String { fn walk(sh: &egui::Shape, out: &mut Vec<String>) { match sh { egui::Shape::Text(t) => out.push(t.galley.text().to_string()), egui::Shape::Vec(v) => for x in v { walk(x, out); }, _ => {} } } let mut v=Vec::new(); for c in &out.shapes { walk(&c.shape,&mut v); } v.join("|") }

#[test]
fn files_single_click_selects_folder_double_click_enters_and_history_roundtrips() {
    let dir = tmpdir("history");
    let vol = dir.join("卷");
    std::fs::create_dir_all(vol.join("子卷")).unwrap();
    std::fs::write(dir.join("根.md"), "# 根\n").unwrap();
    std::fs::write(vol.join("内文.md"), "# 内文\n").unwrap();
    std::fs::write(vol.join("子卷").join("更深.md"), "# 更深\n").unwrap();
    let root_doc = dir.join("根.md");
    let mut h = H::new_files(&dir, &root_doc);
    assert_eq!(keys(&h), vec!["卷", "根.md"], "文件模式只展示当前根一层：文件夹在前、文件在后");
    let folder = h.app.sidebar.rows.iter().find(|r| r.key == "卷").cloned().unwrap();
    assert_eq!(folder.kind, RowKind::Folder);
    assert!(!folder.has_children && !folder.expanded, "文件模式文件夹行不提供内联展开 chevron");
    let docs_before = h.app.docs.len();

    // 1) 单击文件夹：只选中高亮，不进入、不展开、不重命名、不打开新标签。
    let p = row_center(&h, "卷");
    let _ = h.click_at(p, 3);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(dir.as_path()), "单击后浏览根仍是原根");
    assert_eq!(keys(&h), vec!["卷", "根.md"], "单击不内联展开子目录");
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("卷"), "单击只更新选中高亮");
    assert!(h.app.sidebar.renaming.is_none(), "单击文件夹不触发重命名");
    assert!(h.app.sidebar.forward.is_empty());
    assert_eq!(h.app.docs.len(), docs_before);
    // 短暂单击后等待超过双击窗口：仍不自动进入。
    h.settle(38);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(dir.as_path()), "一次普通单击永远不算进入目录");
    assert_eq!(keys(&h), vec!["卷", "根.md"]);

    // 2) 双击文件夹：进入为新的浏览根；旧根入 forward；只展示直接内容；标签/当前文档不受影响。
    let _ = h.click_at(p, 2);
    let _ = h.click_at(p, 18);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(vol.as_path()), "双击才进入卷目录");
    assert_eq!(h.app.sidebar.forward, vec![dir.clone()], "旧根压进 forward 供右侧 › 返回");
    assert_eq!(keys(&h), vec!["子卷", "内文.md"], "进入后只展示卷的直接内容（不显示更深.md）");
    assert!(h.app.sidebar.renaming.is_none(), "文件模式文件夹双击进入目录而非重命名");
    assert!(h.app.sidebar.selected.is_none(), "进入新根后清旧根选中");
    assert_eq!(h.app.docs.len(), docs_before, "进入文件夹不关闭/不新增标签");
    assert_eq!(h.app.doc().path.as_deref(), Some(root_doc.as_path()), "当前打开文档仍是根.md");
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), "# 根\n");

    // 3) 左侧 ‹ 返回上级：回原根；再把当前子目录压进 forward。
    let pr = h.app.sidebar.panel_rect;
    let hh = theme::TAB_BAR_H;
    let up = Pos2::new(pr.left() + 6.0 + 9.0, pr.top() + 4.0 + (hh - 8.0) * 0.5);
    let _ = h.click_at(up, 18);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(dir.as_path()), "‹ 返回原根");
    assert_eq!(keys(&h), vec!["卷", "根.md"]);
    assert_eq!(h.app.sidebar.forward.last().map(|p| p.as_path()), Some(vol.as_path()), "返回上级把离开的子目录压入 forward");

    // 4) 右侧 › 返回下级：再进卷目录。
    let down = Pos2::new(pr.right() - 24.0 + 9.0, pr.top() + 4.0 + (hh - 8.0) * 0.5);
    let _ = h.click_at(down, 18);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(vol.as_path()), "› 返回下级重新进入卷");
    assert_eq!(keys(&h), vec!["子卷", "内文.md"]);
    assert_eq!(h.app.doc().path.as_deref(), Some(root_doc.as_path()), "目录历史来回切换不关已开标签");
    rm(&dir);
}

#[test]
fn files_triple_click_never_renames_or_reenters_and_single_click_file_still_opens() {
    let dir = tmpdir("triple");
    let vol = dir.join("卷");
    std::fs::create_dir_all(vol.join("子卷")).unwrap();
    std::fs::write(dir.join("根.md"), "# 根\n").unwrap();
    std::fs::write(vol.join("内文.md"), "# 内文\n").unwrap();
    let root_doc = dir.join("根.md");
    let mut h = H::new_files(&dir, &root_doc);
    let p = row_center(&h, "卷");
    // 三击：第一击选中，第二击进入卷，第三击落在卷内第一行（子卷文件夹）——只是新一次单击选中，不再进入/重命名。
    let _ = h.click_at(p, 2);
    let _ = h.click_at(p, 10);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(vol.as_path()), "第二击进入卷");
    let _ = h.click_at(p, 10);
    assert_eq!(h.app.sidebar.browse.as_deref(), Some(vol.as_path()), "第三击不被当成又一次双击/进入");
    assert!(h.app.sidebar.renaming.is_none(), "三击不触发重命名");
    assert_eq!(h.app.sidebar.forward, vec![dir.clone()], "三击只进入一次，不重复压历史");
    assert_eq!(keys(&h), vec!["子卷", "内文.md"]);
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("子卷"), "第三击按新目录里的普通单击处理");
    // 单击文件仍按原合理行为打开到标签。
    let f = row_center(&h, "内文.md");
    let _ = h.click_at(f, 8);
    let inside = vol.join("内文.md");
    assert_eq!(h.app.doc().path.as_deref(), Some(inside.as_path()), "文件模式单击文件仍打开");
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), "# 内文\n");
    rm(&dir);
}

#[test]
fn binder_single_click_folder_still_expands_and_archive_style_unchanged() {
    let dir = tmpdir("binder");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::write(dir.join("卷").join("章.md"), "# 章\n").unwrap();
    std::fs::write(dir.join("首.md"), "# 首\n").unwrap();
    let project = orditex_store::Project::create(&dir, "BinderNav").unwrap();
    let mut h = H::new_binder(project);
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    assert_eq!(h.app.sidebar.browse, None);
    let keys0 = keys(&h);
    assert!(keys0.iter().any(|k| k == "卷") && keys0.iter().any(|k| k == "首.md"), "{keys0:?}");
    assert!(!keys0.iter().any(|k| k == "卷/章.md"), "工程 Binder 初始折叠子章");
    let p = row_center(&h, "卷");
    let _ = h.click_at(p, 5);
    let keys1 = keys(&h);
    assert!(h.app.sidebar.expanded.contains("卷"), "工程 Binder 文件夹仍单击展开");
    assert!(keys1.iter().any(|k| k == "卷/章.md"), "Binder 单击后显示子章：{keys1:?}");
    assert!(h.app.sidebar.renaming.is_none());
    assert_eq!(h.app.sidebar.browse, None, "Binder 操作不改文件浏览器根");
    rm(&dir);
}

// ============================================================ 侧栏导航语义：单击复用/切已有、标签；双击新标签；工程目录双击切模式
static NAV_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn nav_tmp(tag: &str) -> PathBuf {
    let n = NAV_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("orditex-sidebar-nav-{tag}-{}", std::process::id())).join(n.to_string());
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn has_resize(out: &FullOutput) -> bool {
    out.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::InnerSize(_))))
}

#[test]
fn files_double_click_native_project_directory_switches_same_window_to_project_mode_without_resize() {
    let parent = nav_tmp("project-switch");
    let proj_root = parent.join("山海长篇.orditex");
    let _p = orditex_store::Project::create(&proj_root, "山海长篇").unwrap();
    let first = proj_root.join("首章.md");
    std::fs::write(&first, "# 首章\n\n工程正文\n").unwrap();
    let outside = parent.join("随笔.md");
    std::fs::write(&outside, "# 随笔\n\n文件模式正文\n").unwrap();
    let mut h = H::new_files(&parent, &outside);
    assert!(h.app.project.is_none() && h.app.sidebar.mode() == Mode::Files);
    let key = h.app.sidebar.rows.iter().find(|r| r.kind == RowKind::Folder && r.path.as_deref() == Some(proj_root.as_path())).map(|r| r.key.clone()).expect("files browser must list native project directory");
    // The folder's icon/blank area keeps the Windows Explorer-style "enter directory" gesture; double-clicking
    // its title text is reserved for inline rename.
    let rr = h.app.sidebar.row_hits.iter().find(|(k, _)| k == &key).unwrap().1;
    let p = Pos2::new(rr.left() + 23.0, rr.center().y);
    let first_click = h.click_at(p, 2);
    assert!(h.app.project.is_none(), "one click only selects folder");
    assert!(!has_resize(&first_click));
    let second_click = h.click_at(p, 18);
    assert!(h.app.project.is_some(), "double-click must enter project mode directly");
    assert_eq!(h.app.project.as_ref().unwrap().root(), proj_root.as_path());
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    assert!(h.app.spawned_mode_windows.is_empty(), "must not spawn another window");
    assert_eq!(h.app.doc().path.as_deref(), Some(first.as_path()), "project first doc becomes active in the same window");
    assert!(!has_resize(&second_click), "switching mode must keep the current window size");
    rm(&parent);
}
#[test]
fn binder_single_click_reuses_current_tab_double_click_new_tab_and_menu_action_opens_new_tab() {
    use orditex_gui::sidebar::actions::{run_menu_action, MenuAction};
    let dir = nav_tmp("binder-nav");
    for (name, body) in [("甲.md", "# 甲\n\nAAAA\n"), ("乙.md", "# 乙\n\nBBBB\n"), ("丙.md", "# 丙\n\nCCCC\n"), ("丁.md", "# 丁\n\nDDDD\n"), ("戊.md", "# 戊\n\nEEEE\n")] { std::fs::write(dir.join(name), body).unwrap(); }
    let project = orditex_store::Project::create(&dir, "侧栏导航").unwrap();
    let mut h = H::new_binder(project);
    orditex_gui::sidebar::view::open_row(&mut h.app, "甲.md"); h.settle(3);
    let base = h.app.docs.len();
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲.md").as_path()));
    // Single click on an unopened clean doc reuses the current tab (no new tab).
    let _ = h.click_at(row_center(&h, "乙.md"), 8);
    assert_eq!(h.app.docs.len(), base, "single click must not add a tab");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("乙.md").as_path()));
    assert!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string().contains("BBBB"));
    assert!(h.app.sidebar_nav_swap.is_some());
    // Another single click replaces the current tab again; still only the original number of tabs.
    let _ = h.click_at(row_center(&h, "丙.md"), 8);
    assert_eq!(h.app.docs.len(), base);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("丙.md").as_path()));
    // Double-click an unopened doc: old clean current tab is restored, target opens as an ADDITIONAL tab.
    let p = row_center(&h, "丁.md");
    let _ = h.click_at(p, 2);
    let _ = h.click_at(p, 8);
    assert_eq!(h.app.docs.len(), base + 1, "double click must open one new tab");
    let paths: Vec<_> = h.app.docs.iter().filter_map(|d| d.path.clone()).collect();
    assert!(paths.iter().any(|p| p == &dir.join("丙.md")), "old clean doc must survive double-click: {paths:?}");
    assert!(paths.iter().any(|p| p == &dir.join("丁.md")), "double-click target open: {paths:?}");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("丁.md").as_path()));
    // Right-click action "Open in new tab" creates a new tab and leaves existing tabs untouched.
    run_menu_action(&mut h.app, "戊.md", MenuAction::OpenInNewTab, h.t + 1.0); h.settle(3);
    assert_eq!(h.app.docs.len(), base + 2);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("戊.md").as_path()));
    assert_eq!(MenuAction::OpenInNewTab.label(true), "在新标签中打开");
    assert_eq!(MenuAction::OpenInNewTab.label(false), "Open in new tab");
    rm(&dir);
}

#[test]
fn single_click_on_already_open_doc_switches_existing_tab_and_dirty_current_is_never_lost() {
    let dir = nav_tmp("open-tab");
    for (name, body) in [("甲.md", "# 甲\n\nAAAA\n"), ("乙.md", "# 乙\n\nBBBB\n"), ("丙.md", "# 丙\n\nCCCC\n")] { std::fs::write(dir.join(name), body).unwrap(); }
    let project = orditex_store::Project::create(&dir, "已有标签").unwrap();
    let mut h = H::new_binder(project);
    orditex_gui::sidebar::view::open_row(&mut h.app, "甲.md");
    orditex_gui::sidebar::view::open_row(&mut h.app, "乙.md"); h.settle(3);
    let n = h.app.docs.len();
    let idx_b = h.app.docs.iter().position(|d| d.path.as_deref() == Some(dir.join("乙.md").as_path())).unwrap();
    assert_eq!(h.app.active, idx_b, "second open is active");
    // Single-click the already-open 甲 tab: simply focus it; no count change, no duplicate.
    let _ = h.click_at(row_center(&h, "甲.md"), 8);
    assert_eq!(h.app.docs.len(), n);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲.md").as_path()));
    assert_eq!(h.app.docs.iter().filter(|d| d.path.as_deref() == Some(dir.join("甲.md").as_path())).count(), 1);
    // Dirty current doc: navigating keeps it intact and uses a new tab as a safety fallback.
    h.app.doc_mut().dirty = true;
    let _ = h.click_at(row_center(&h, "丙.md"), 8);
    assert_eq!(h.app.docs.len(), n + 1, "dirty current must be preserved in its tab");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("丙.md").as_path()));
    let a = h.app.docs.iter().find(|d| d.path.as_deref() == Some(dir.join("甲.md").as_path())).unwrap();
    assert!(a.dirty, "dirty old document remains recoverable");
    assert!(a.buffer.slice(0..a.buffer.len_bytes()).to_string().contains("AAAA"));
    rm(&dir);
}

#[test]
fn files_mode_single_click_reuses_tab_and_double_click_adds_tab() {
    let dir = nav_tmp("files-nav");
    for (name, body) in [("甲.md", "# 甲\n\nAAAA\n"), ("乙.md", "# 乙\n\nBBBB\n"), ("丙.md", "# 丙\n\nCCCC\n")] { std::fs::write(dir.join(name), body).unwrap(); }
    let opened = dir.join("甲.md");
    let mut h = H::new_files(&dir, &opened);
    let base = h.app.docs.len();
    let _ = h.click_at(row_center(&h, "乙.md"), 8);
    assert_eq!(h.app.docs.len(), base, "files-mode single click reuses current tab");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("乙.md").as_path()));
    let p = row_center(&h, "丙.md");
    let _ = h.click_at(p, 2);
    let _ = h.click_at(p, 8);
    assert_eq!(h.app.docs.len(), base + 1, "files-mode double click opens new tab");
    let paths: Vec<_> = h.app.docs.iter().filter_map(|d| d.path.clone()).collect();
    assert!(paths.iter().any(|p| p == &dir.join("乙.md")), "previous clean doc survives: {paths:?}");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("丙.md").as_path()));
    rm(&dir);
}

#[test]
fn single_click_revisit_replaces_previous_document_without_self_lock_or_stale_locks() {
    let dir = nav_tmp("revisit-lock");
    for (name, body) in [("甲.md", "# 甲\n\nAAAA\n"), ("乙.md", "# 乙\n\nBBBB\n"), ("丙.md", "# 丙\n\nCCCC\n")] { std::fs::write(dir.join(name), body).unwrap(); }
    let project = orditex_store::Project::create(&dir, "锁往返").unwrap();
    let proj_root = project.root().to_path_buf();
    let mut h = H::new_binder(project);
    orditex_gui::sidebar::view::open_row(&mut h.app, "甲.md");
    orditex_gui::sidebar::view::open_row(&mut h.app, "乙.md"); h.settle(3);
    let base = h.app.docs.len();
    assert!(h.app.last_error.is_none(), "initial opens clean: {:?}", h.app.last_error);
    // Active 乙 already open; single click 丙 swaps out active instead of opening a duplicate.
    let _ = h.click_at(row_center(&h, "丙.md"), 8);
    assert_eq!(h.app.docs.len(), base);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("丙.md").as_path()));
    assert!(h.app.last_error.is_none(), "first navigation must not warn: {:?}", h.app.last_error);
    // Revisit 甲 (previous of 丙). The displaced clean doc must have released its lock already;
    // no duplicate Document::from_path may try to acquire it again from the same process.
    let _ = h.click_at(row_center(&h, "甲.md"), 8);
    assert_eq!(h.app.docs.len(), base, "revisit reuses tab");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲.md").as_path()));
    assert!(h.app.last_error.is_none(), "revisiting previous document must not self-lock or toast: {:?}", h.app.last_error);
    assert!(h.app.toasts.iter().all(|t| !t.text.contains("另一个") && !t.text.contains("只读")), "no lock/readonly toast: {:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    let _ = h.click_at(row_center(&h, "乙.md"), 8);
    assert!(h.app.last_error.is_none(), "switching to existing open tab no warning: {:?}", h.app.last_error);
    let _ = h.click_at(row_center(&h, "丙.md"), 8);
    let _ = h.click_at(row_center(&h, "乙.md"), 8);
    assert!(h.app.last_error.is_none(), "ping-pong revisits never self-lock: {:?}", h.app.last_error);
    // Only locks for live tabs may remain; hidden backup must not hold an extra lock.
    let locks = proj_root.join(".orditex").join("locks");
    let count = std::fs::read_dir(&locks).map(|rd| rd.flatten().filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("lock")).count()).unwrap_or(0);
    let expected = h.app.docs.iter().filter(|d| d.path.is_some()).count();
    assert_eq!(count, expected, "exactly one live lock per saved open tab, none hidden in navigation backup");
    drop(h.app.docs); // release process-local locks via Drop
    rm(&dir);
}

#[test]
fn clearing_project_tabs_shows_centered_hint_no_toolbar_and_new_tabs_are_temp_until_saved() {
    let dir = nav_tmp("empty-project");
    std::fs::write(dir.join("已有.md"), "# 已有\n\n正文\n").unwrap();
    let project = orditex_store::Project::create(&dir, "空工作区").unwrap();
    let mut h = H::base();
    h.app.hot_exit = true;
    drop(project);
    assert!(h.app.open_existing_project_at(&dir));
    h.settle(8);
    assert!(!h.app.is_project_empty());
    // Clear tabs through the same unified path used by the tab context menu.
    h.app.clear_tabs();
    h.settle(4);
    let empty_out = h.idle();
    assert!(h.app.project.is_some(), "project context survives clear tabs");
    assert!(h.app.is_project_empty(), "empty project must not degrade to welcome");
    assert!(h.app.docs.len() == 1 && h.app.doc().project_empty && !h.app.doc().show_welcome);
    assert!(h.ctx.read_response(egui::Id::new("tab_new")).is_some(), "tab bar plus must exist in empty project");
    assert!(h.ctx.read_response(egui::Id::new(("tab", 0))).is_none(), "virtual placeholder must not be painted as a tab");
    assert!(h.app.toolbar_shown.is_empty(), "formatting toolbar must be hidden in empty project editor: {:?}", h.app.toolbar_shown);
    let txt = painted(&empty_out);
    assert!(txt.contains("双击创建文字"), "empty editor shows centered double-click hint: {txt}");
    let root_files = |dir: &Path| -> Vec<String> { let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file() && !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v };
    assert_eq!(root_files(&dir), vec!["已有.md".to_string()], "clearing tabs creates no file");
    // Double-click blank editor now behaves like file-mode new doc: pathless in-memory temporary tab first.
    let center = h.app.last_editor_rect.center();
    let _ = h.click_at(center, 2);
    let _ = h.click_at(center, 8);
    assert!(!h.app.is_project_empty(), "double-click must leave empty lobby");
    assert_eq!(h.app.docs.len(), 1);
    assert_eq!(h.app.doc().path, None, "double-click creates a temp draft, not an eager file");
    assert_eq!(h.app.doc().title, "未命名.md");
    assert!(!h.app.doc().project_empty && !h.app.doc().show_welcome && !h.app.doc().dirty);
    assert!(!dir.join("未命名.md").exists(), "no disk file exists before first save");
    type_text(&mut h, "第一段正文");
    assert!(h.app.doc().dirty && h.app.doc().path.is_none());
    assert!(!dir.join("未命名.md").exists(), "typing alone still keeps the project temp in memory");
    // Tab-bar + while another temp is active opens a second temp immediately; neither is written yet.
    let plus = h.ctx.read_response(egui::Id::new("tab_new")).expect("plus hit").rect.center();
    let _ = h.click_at(plus, 6);
    assert_eq!(h.app.docs.len(), 2);
    assert_eq!(h.app.doc().path, None);
    assert_eq!(h.app.doc().title, "未命名 1.md", "same auto numbering as file-mode second in-memory temp");
    assert_eq!(root_files(&dir), vec!["已有.md".to_string()], "+ also creates only a temp tab, no eager disk file");
    type_text(&mut h, "第二段正文");
    assert!(h.app.doc().dirty);
    // Close dirty temp -> normal save/discard confirmation. Choosing Save writes straight into this project, no location dialog.
    h.app.close_active();
    h.settle(2);
    assert!(h.app.close_confirm.is_some(), "closing dirty temp asks save/discard");
    let save_btn = h.ctx.read_response(egui::Id::new(("close_confirm_btn", 1))).expect("Save confirmation button").rect.center();
    let _ = h.click_at(save_btn, 8);
    assert!(h.app.pending_dialog.is_none() && h.app.awaiting_save.is_none(), "project temp save never opens a location picker or save-as dialog: dialog={:?} awaiting={:?}", h.app.pending_dialog, h.app.awaiting_save);
    let saved = dir.join("未命名 1.md");
    assert!(saved.is_file(), "save-on-close materialised directly in project root: {:?}", root_files(&dir));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "第二段正文");
    assert_eq!(h.app.docs.len(), 1, "saved tab closed, earlier temp draft still open");
    assert_eq!(h.app.doc().title, "未命名.md");
    assert!(h.app.doc().dirty && h.app.doc().path.is_none(), "first temp still unsaved in memory");
    // Close first dirty temp -> choose Don't save. It is discarded without creating a file; project stays in empty-lobby mode.
    h.app.close_active();
    h.settle(2);
    let discard_btn = h.ctx.read_response(egui::Id::new(("close_confirm_btn", 2))).expect("Don't save confirmation button").rect.center();
    let _ = h.click_at(discard_btn, 6);
    assert!(h.app.project.is_some() && h.app.is_project_empty(), "discarding last dirty temp keeps project empty lobby, never welcome");
    assert_eq!(h.app.docs.len(), 1);
    assert_eq!(root_files(&dir), vec!["已有.md".to_string(), "未命名 1.md".to_string()], "Don't save leaves no file for the discarded first temp");
    assert!(h.ctx.read_response(egui::Id::new("tab_new")).is_some());
    rm(&dir);
}

#[test]
fn project_workspace_roundtrip_restores_tabs_active_cursor_and_sidebar_expansion_then_empty_state() {
    let dir = nav_tmp("workspace-roundtrip");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::write(dir.join("甲.md"), "# 甲\n\n第一行\n保存位置测试\n").unwrap();
    std::fs::write(dir.join("卷/乙.md"), "# 乙\n\n第二篇\n").unwrap();
    let _project = orditex_store::Project::create(&dir, "工作现场").unwrap();
    let mut h = H::base();
    h.app.hot_exit = true;
    assert!(h.app.open_existing_project_at(&dir));
    h.settle(6);
    orditex_gui::sidebar::view::open_row(&mut h.app, "卷/乙.md");
    h.settle(3);
    let yi = h.app.docs.iter().position(|d| d.path.as_deref() == Some(dir.join("卷/乙.md").as_path())).expect("乙 open");
    h.app.active = yi;
    let raw_cursor = h.app.doc().buffer.len_bytes().saturating_sub(2);
    let valid_cursor = orditex_gui::app::Document::snap_byte(&h.app.doc().buffer, raw_cursor);
    h.app.doc_mut().cursor = valid_cursor;
    h.app.doc_mut().scroll = 37.5;
    h.app.sidebar_open = true;
    h.app.sidebar_w = 341.0;
    h.app.sidebar.expanded.insert("卷".to_string());
    h.app.sidebar.scroll = 23.0;
    h.app.save_session();
    let ws = dir.join(".orditex/workspace.json");
    assert!(ws.is_file(), "workspace snapshot is stored inside the project's .orditex dir");
    let raw = std::fs::read_to_string(&ws).unwrap();
    assert!(raw.contains("sidebar_expanded") && raw.contains("卷") && raw.contains("卷/乙.md"));
    let saved_cursor = h.app.doc().cursor;
    let saved_tabs = h.app.docs.len();
    drop(h);
    // Reopen the same project in a fresh app: tabs, active doc/cursor/scroll + sidebar expansion/width/scroll restored.
    let mut h2 = H::base();
    h2.app.hot_exit = true;
    assert!(h2.app.open_existing_project_at(&dir));
    let restored_sidebar_scroll = h2.app.sidebar.scroll;
    h2.settle(8);
    assert_eq!(h2.app.docs.len(), saved_tabs, "restored same tabs");
    assert_eq!(h2.app.doc().path.as_deref(), Some(dir.join("卷/乙.md").as_path()), "restored active tab");
    assert_eq!(h2.app.doc().cursor, saved_cursor, "restored caret location");
    assert!((h2.app.doc().scroll - 37.5).abs() < 0.01, "restored editor scroll position");
    assert!(h2.app.sidebar_open);
    assert!((h2.app.sidebar_w - 341.0).abs() < 0.01);
    assert!(h2.app.sidebar.expanded.contains("卷"), "restored Binder expansion: {:?}", h2.app.sidebar.expanded);
    assert!((restored_sidebar_scroll - 23.0).abs() < 0.01, "restored sidebar scroll before layout clamps to content: {restored_sidebar_scroll}");
    // Clearing every tab writes an explicitly empty project workspace; next open stays in empty project mode, not first-doc/welcome.
    h2.app.clear_tabs();
    h2.settle(4);
    assert!(h2.app.is_project_empty());
    drop(h2);
    let mut h3 = H::base();
    h3.app.hot_exit = true;
    assert!(h3.app.open_existing_project_at(&dir));
    h3.settle(6);
    assert!(h3.app.project.is_some() && h3.app.is_project_empty(), "cleared workspace reopens as empty project, not welcome/first doc");
    assert!(h3.ctx.read_response(egui::Id::new("tab_new")).is_some());
    rm(&dir);
}
#[test]
fn external_folder_deletion_hides_immediately_and_refresh_forgets_manifest_nodes() {
    let dir = nav_tmp("external-delete-refresh");
    let gone = "恢复的文件 (10-23-2024, 5-14 PM)";
    std::fs::create_dir_all(dir.join(gone).join("子资料")).unwrap();
    std::fs::write(dir.join(gone).join("备忘.md"), "# 备忘\n\n外部删掉了这个文件夹").unwrap();
    std::fs::write(dir.join(gone).join("子资料/资料.md"), "# 资料\n").unwrap();
    std::fs::create_dir_all(dir.join("正文")).unwrap();
    std::fs::write(dir.join("正文/保留.md"), "# 保留\n").unwrap();
    let _p = orditex_store::Project::create(&dir, "刷新测试").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    assert!(keys(&h).iter().any(|k| k == gone), "folder initially visible: {:?}", keys(&h));
    std::fs::remove_dir_all(dir.join(gone)).unwrap();
    // Simulates a rescan on restart without explicit F5: missing folders are hidden, individual docs stay flagged.
    h.app.project.as_mut().unwrap().rescan().unwrap(); h.app.sidebar.invalidate(); h.settle(4);
    assert!(!keys(&h).iter().any(|k| k == gone || k.contains("备忘.md") || k.contains("资料.md")), "deleted folder subtree must not remain in sidebar: {:?}", keys(&h));
    // Explicit refresh (F5) also forgets missing manifest nodes and writes the cleaned manifest.
    orditex_gui::sidebar::actions::refresh_sidebar_from_disk(&mut h.app); h.settle(4);
    let manifest = std::fs::read_to_string(dir.join(".orditex/project.json")).unwrap();
    assert!(!manifest.contains("恢复的文件") && !manifest.contains("备忘.md"), "manifest no longer keeps externally deleted subtree");
    assert!(keys(&h).iter().any(|k| k.replace('\\', "/") == "正文"), "untouched folders remain: {:?}", keys(&h));
    assert!(dir.join("正文/保留.md").is_file());
    rm(&dir);
}

#[test]
fn binder_folder_and_root_menus_offer_persistent_sort_modes_and_same_folder_drag_reorders() {
    use orditex_gui::sidebar::actions::{root_menu_for, sort_project_children, MenuAction, SortMode};
    assert_eq!(root_menu_for(true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::NewFile, MenuAction::NewFolder, MenuAction::Sort]);
    assert_eq!(root_menu_for(false).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::NewFile, MenuAction::NewFolder]);
    let dir = nav_tmp("sort-binder");
    std::fs::write(dir.join("b.md"), "# B\n\n一二三").unwrap();
    std::fs::write(dir.join("a.md"), "# A\n\n一二三四五六").unwrap();
    std::fs::write(dir.join("c.md"), "# C\n\n一").unwrap();
    let _p = orditex_store::Project::create(&dir, "排序测试").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    let docs = |h: &H| h.app.sidebar.rows.iter().filter(|r| matches!(r.kind, RowKind::Doc)).map(|r| r.title.clone()).collect::<Vec<_>>();
    assert!(sort_project_children(&mut h.app, orditex_gui::sidebar::actions::ROOT_MENU_KEY, SortMode::NameAsc)); h.settle(3);
    assert_eq!(docs(&h), vec!["a", "b", "c"], "名称升序按 manifest 持久顺序显示");
    assert!(sort_project_children(&mut h.app, orditex_gui::sidebar::actions::ROOT_MENU_KEY, SortMode::NameDesc)); h.settle(3);
    assert_eq!(docs(&h), vec!["c", "b", "a"]);
    // 同一父目录内把 a 拖到 c 前面：路径不变，仅 manifest 调序并落盘。
    let before: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "a.md", "c.md", false); h.settle(4);
    assert_eq!(docs(&h), vec!["a", "c", "b"], "同目录拖动立即重排，不再因路径相同直接 return");
    let saved = orditex_store::Project::open(&dir).unwrap();
    let saved_docs: Vec<String> = saved.manifest().roots.iter().map(|n| n.path.clone()).filter(|p| p.ends_with(".md")).collect();
    assert_eq!(saved_docs, vec!["a.md", "c.md", "b.md"], "新顺序写进 project.json，重启保持");
    let after: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before.len(), after.len(), "调序不移动/不复制磁盘文件");
    assert!(dir.join("a.md").is_file() && dir.join("b.md").is_file() && dir.join("c.md").is_file());
    assert!(SortMode::ALL.iter().all(|m| !m.label(true).is_empty() && !m.label(false).is_empty()));
    rm(&dir);
}

#[test]
fn folder_context_sort_submenu_is_clickable_and_natural_orders_mixed_numeric_names() {
    let dir = nav_tmp("natural-sort-ui");
    let vol = dir.join("卷"); std::fs::create_dir_all(&vol).unwrap();
    for name in ["clip10.md", "clip2.md", "第一章.md", "第1章.md", "chapter one.md", "chapter 2.md", "chapter 1.md"] { std::fs::write(vol.join(name), format!("# {name}\\n")).unwrap(); }
    let _p = orditex_store::Project::create(&dir, "自然排序").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    let pos = row_center(&h, "卷");
    let _ = h.frame(vec![Event::PointerMoved(pos)]);
    let _ = h.frame(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
    let _ = h.frame(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
    h.settle(2);
    let menu = h.app.sidebar.menu.clone().expect("folder context menu open");
    assert!(menu.items.iter().any(|i| i.action == orditex_gui::sidebar::actions::MenuAction::Sort));
    assert_eq!(orditex_gui::sidebar::actions::MenuAction::Sort.label(true), "排序", "no missing Unicode triangle glyph");
    let mr = h.app.sidebar.menu_hits.expect("menu painted");
    let sort_idx = menu.items.iter().position(|i| i.action == orditex_gui::sidebar::actions::MenuAction::Sort).unwrap() as f32;
    let parent = Pos2::new(mr.left() + 40.0, mr.top() + 4.0 + sort_idx * 28.0 + 14.0);
    let _ = h.frame(vec![Event::PointerMoved(parent)]); h.settle(1);
    assert!(h.app.sidebar.menu.as_ref().unwrap().sort_open, "hovering Sort opens persistent second-level menu");
    // First secondary row = Name ascending. It is painted immediately to the right of the main menu.
    let item = Pos2::new(mr.right() + 90.0, mr.top() + 4.0 + sort_idx * 28.0 + 4.0 + 14.0);
    let _ = h.frame(vec![Event::PointerMoved(item)]);
    let _ = h.frame(vec![Event::PointerButton { pos: item, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    let _ = h.frame(vec![Event::PointerButton { pos: item, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    h.settle(4);
    assert!(h.app.sidebar.menu.is_none(), "choosing a secondary mode closes menu");
    h.app.sidebar.expanded.insert("卷".into()); h.app.sidebar.invalidate(); h.settle(4);
    let titles: Vec<String> = h.app.sidebar.rows.iter().filter(|r| r.kind == RowKind::Doc).map(|r| r.title.clone()).collect();
    assert_eq!(titles, vec!["chapter 1", "chapter one", "chapter 2", "clip2", "clip10", "第1章", "第一章"], "natural numeric ordering across scripts");
    rm(&dir);
}
#[test]
fn cards_refresh_on_enter_and_action_removes_externally_deleted_folders() {
    use orditex_gui::ui::corkboard::BoardDisplay;
    let dir = nav_tmp("cards-external-refresh");
    for (folder, file) in [("保留", "甲.md"), ("删掉", "乙.md"), ("进入时已删", "丙.md")] {
        std::fs::create_dir_all(dir.join(folder)).unwrap(); std::fs::write(dir.join(folder).join(file), format!("# {folder}\\n")).unwrap();
    }
    let _p = orditex_store::Project::create(&dir, "卡片刷新").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    // Click into cards: both folders present initially.
    h.app.board_open_panel(); h.settle(5);
    let has = |h: &H, rel: &str| h.app.board.folders.iter().any(|f| f.rel == rel);
    assert!(has(&h, "保留") && has(&h, "删掉") && has(&h, "进入时已删"), "initial folders: {:?}", h.app.board.folders.iter().map(|f| &f.rel).collect::<Vec<_>>());
    // Delete one while cards are open, then use a card-view action (switch layout). It refreshes immediately.
    std::fs::remove_dir_all(dir.join("删掉")).unwrap();
    h.app.board_set_display(BoardDisplay::Folders); h.settle(5);
    assert!(!has(&h, "删掉"), "deleted folder must vanish after card-view action: {:?}", h.app.board.folders.iter().map(|f| &f.rel).collect::<Vec<_>>());
    assert!(has(&h, "保留") && has(&h, "进入时已删"));
    // Leave cards, delete another folder in Explorer, then click into cards again: entering is a refresh point.
    h.app.board_close(); h.settle(2);
    std::fs::remove_dir_all(dir.join("进入时已删")).unwrap();
    h.app.board_open_panel(); h.settle(5);
    assert!(!has(&h, "进入时已删") && has(&h, "保留"), "cards entry refresh: {:?}", h.app.board.folders.iter().map(|f| &f.rel).collect::<Vec<_>>());
    let manifest = std::fs::read_to_string(dir.join(".orditex/project.json")).unwrap();
    assert!(!manifest.contains("删掉") && !manifest.contains("进入时已删"), "refresh also cleans manifest nodes");
    assert!(dir.join("保留/甲.md").is_file());
    rm(&dir);
}
#[test]
fn card_to_folder_drop_moves_document_and_sidebar_click_returns_to_editor() {
    let dir = nav_tmp("cards-folder-drop-editor");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::write(dir.join("卷/已有.md"), "# 已有\n").unwrap();
    std::fs::write(dir.join("根.md"), "# 根\n\n要从卡片拖进文件夹").unwrap();
    std::fs::write(dir.join("另一篇.md"), "# 另一篇\n\n从侧栏点开").unwrap();
    let _p = orditex_store::Project::create(&dir, "卡片投递").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    h.app.board_open_panel(); h.settle(5);
    assert!(h.app.board_move_doc_into_folder("根.md", "卷"), "card drop into folder should move: {:?}", h.app.last_error);
    h.settle(5);
    assert!(!dir.join("根.md").exists() && dir.join("卷/根.md").is_file(), "file physically moved into target folder");
    assert!(h.app.board.docs.iter().any(|d| d.rel == "卷/根.md"), "board refreshed to moved document");
    assert!(h.app.board_open);
    // Single-click a sidebar document while cards are visible: switch to 正文 and show that document.
    let pos = row_center(&h, "另一篇.md");
    let _ = h.click_at(pos, 6);
    assert!(!h.app.board_open, "clicking a Binder document must leave cards for 正文");
    let active = h.app.docs.get(h.app.active).and_then(|d| d.path.as_ref()).cloned().unwrap_or_default();
    assert_eq!(active.file_name().and_then(|s| s.to_str()), Some("另一篇.md"));
    assert_eq!(h.app.main_view(), orditex_gui::ui::corkboard::MainView::Editor);
    rm(&dir);
}

#[test]
fn sidebar_drag_target_tracks_pointer_and_indicator_moves_off_source() {
    let dir = nav_tmp("drag-target-regression");
    for (i, n) in ["a.md", "b.md", "c.md", "d.md"].iter().enumerate() { std::fs::write(dir.join(n), format!("# {n}\n{}", "字".repeat((i + 1) * 10))).unwrap(); }
    let _p = orditex_store::Project::create(&dir, "拖拽回归").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(6);
    let src_rect = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "d.md").unwrap().1;
    let dst_rect = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "b.md").unwrap().1;
    let start = src_rect.center(); let dest = dst_rect.center();
    let _ = h.frame(vec![Event::PointerMoved(start)]);
    let _ = h.frame(vec![Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    let _ = h.frame(vec![Event::PointerMoved(dest)]);
    let _ = h.idle(); let _ = h.idle();
    let drag = h.app.sidebar.drag.clone().expect("active drag");
    assert_eq!(drag.target.as_deref(), Some("b.md"), "upward drag must target b, never stay captured on source d: {drag:?}");
    // The 2.5px morandi insertion line is painted at the top boundary of b, not at the dragged source row.
    let out = h.idle();
    fn lines(shape: &egui::Shape, o: &mut Vec<(egui::Pos2, egui::Pos2, egui::epaint::PathStroke)>) {
        match shape {
            egui::Shape::LineSegment { points, stroke } => o.push((points[0], points[1], stroke.clone())),
            egui::Shape::Vec(v) => for x in v { lines(x, o); },
            _ => {}
        }
    }
    let mut got = Vec::new(); for cs in &out.shapes { lines(&cs.shape, &mut got); }
    let line = got.iter().find(|(a, b, st)| (a.y - b.y).abs() < 0.1 && (a.x - b.x).abs() > 60.0 && (st.width - 2.5).abs() < 0.01 && st.color == egui::epaint::ColorMode::Solid(orditex_gui::theme::morandi(0))).expect("visible insertion line");
    let ly = line.0.y;
    assert!((ly - (dst_rect.top() + 1.0)).abs() < 0.6, "line y={ly} should sit on b top boundary {}, source top={}", dst_rect.top() + 1.0, src_rect.top());
    let _ = h.frame(vec![Event::PointerButton { pos: dest, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    let _ = h.settle(4);
    let order: Vec<String> = h.app.sidebar.rows.iter().filter(|r| r.kind == RowKind::Doc).map(|r| r.title.clone()).collect();
    assert_eq!(order, vec!["a", "d", "b", "c"], "dropping upward before b commits exactly where the line pointed");
    rm(&dir);
}

#[test]
fn project_with_headings_never_shows_removed_contents_mode_and_resets_stale_toc() {
    use orditex_gui::sidebar::Mode;
    let dir = nav_tmp("project-no-toc-tab");
    std::fs::write(dir.join("第一章.md"), "# 第一章 标题\n\n正文。\n\n## 小节\n").unwrap();
    let _p = orditex_store::Project::create(&dir, "目录隐藏").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    assert!(!h.app.doc().toc.is_empty(), "markdown headings are still scanned for editor features");
    assert_eq!(Mode::available(true, !h.app.doc().toc.is_empty()), vec![Mode::Binder, Mode::Files], "project offers only Project and Files");
    // Simulate stale persisted/CLI toc mode: next header draw falls back to Binder, never a third Contents tab.
    h.app.sidebar.mode = Some(Mode::Toc); h.app.sidebar.invalidate(); h.settle(4);
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    rm(&dir);
}
#[test]
fn enter_committing_sidebar_rename_must_not_insert_newline_into_editor() {
    let dir = tmpdir("rename-enter-isolation");
    let body = "# 原名\n\n正文第一行。\n第二行。\n";
    std::fs::write(dir.join("甲.md"), body).unwrap();
    let _p = orditex_store::Project::create(&dir, "重命名回车隔离").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    assert_eq!(h.app.doc().path.as_deref().and_then(|p| p.file_name()).and_then(|s| s.to_str()), Some("甲.md"));
    h.app.doc_mut().cursor = 6;
    let before: String = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    // Enter inline rename (F2) and provide the edited name, then commit with a real Enter key event.
    h.app.sidebar.selected = Some("甲.md".into());
    let f2 = |pressed| Event::Key { key: egui::Key::F2, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![f2(true)]); let _ = h.frame(vec![f2(false)]); h.settle(2);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(k, _)| k.as_str()), Some("甲.md"), "F2 enters inline rename");
    h.app.sidebar.renaming = Some(("甲.md".into(), "乙文.md".into()));
    let _ = h.idle();
    let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![enter(true)]);
    let after: String = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert!(dir.join("乙文.md").is_file() && !dir.join("甲.md").exists(), "Enter commits rename on disk");
    assert_eq!(after, before, "the same Enter belongs only to rename commit; it must not insert a newline into the editor");
    assert_eq!(h.app.doc().cursor, 6, "editor caret stays where it was before the rename");
    let _ = h.frame(vec![enter(false)]); h.settle(2);
    let later: String = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert_eq!(later, before, "release event changes nothing either");
    rm(&dir);
}
#[test]
fn new_folder_rename_move_document_save_roundtrip_has_no_duplicate_folder_or_blank_editor() {
    let dir = tmpdir("folder-rename-move-save");
    std::fs::write(dir.join("草稿.md"), "# 草稿\n\n旧内容\n").unwrap();
    let _p = orditex_store::Project::create(&dir, "文件夹改名回归").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    // 1) 新建文件夹，2) 重命名为「定稿」
    let made = orditex_gui::sidebar::actions::new_entry_at(&mut h.app, true, Some(&dir)).expect("create folder"); h.settle(3);
    assert!(made.is_dir());
    h.app.sidebar.renaming = Some(("新建文件夹".into(), "定稿".into())); h.app.sidebar.rename_focused = false; let _ = h.idle();
    let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![enter(true)]); let _ = h.frame(vec![enter(false)]); h.settle(4);
    assert!(dir.join("定稿").is_dir() && !dir.join("新建文件夹").exists(), "rename moves the real directory: {:?}", std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    // Edit the open document, then drag it into the renamed folder.
    { let d = h.app.doc_mut(); d.buffer = orditex_core::DocBuffer::from_text("# 定稿说明\n\n这是用户输入并保存的正文。\n".into()); d.dirty = true; }
    let opened = h.app.doc().path.clone().unwrap();
    assert_eq!(opened.file_name().and_then(|s| s.to_str()), Some("草稿.md"));
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "草稿.md", "定稿", true); h.settle(4);
    let active_path = h.app.doc().path.clone().unwrap();
    assert_eq!(active_path, dir.join("定稿").join("草稿.md"), "open tab follows the moved document");
    assert!(active_path.is_file());
    // Ctrl+S saves back to the retargeted path; current editor still has its text and no duplicate folder is recreated.
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl }]); h.settle(3);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("定稿").join("草稿.md").as_path()));
    let shown: String = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert!(shown.contains("这是用户输入并保存的正文"), "current window editor keeps showing saved input, got: {shown:?}");
    assert!(!dir.join("新建文件夹").exists(), "save must not resurrect original folder");
    assert_eq!(std::fs::read_to_string(dir.join("定稿").join("草稿.md")).unwrap(), "# 定稿说明\n\n这是用户输入并保存的正文。\n");
    rm(&dir);
}
#[test]
fn folder_rename_with_open_document_inside_retargets_descendants_and_saves_once() {
    let dir = tmpdir("folder-rename-inside");
    std::fs::write(dir.join("草稿.md"), "# 草稿\n\n旧内容\n").unwrap();
    let _p = orditex_store::Project::create(&dir, "文件夹带稿改名").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    let _ = orditex_gui::sidebar::actions::new_entry_at(&mut h.app, true, Some(&dir)).expect("create folder"); h.settle(3);
    // Put the open document into the new folder first, then rename that folder while the doc is open/dirty.
    { let d = h.app.doc_mut(); d.buffer = orditex_core::DocBuffer::from_text("# 新正文\n\n这是只应存在于新文件夹的输入。\n".into()); d.dirty = true; }
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "草稿.md", "新建文件夹", true); h.settle(4);
    let inside_before = h.app.doc().path.clone().unwrap();
    assert_eq!(inside_before, dir.join("新建文件夹").join("草稿.md"));
    h.app.sidebar.renaming = Some(("新建文件夹".into(), "成稿".into())); h.app.sidebar.rename_focused = false; let _ = h.idle();
    let enter = |pressed| Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![enter(true)]); let _ = h.frame(vec![enter(false)]); h.settle(4);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("成稿").join("草稿.md").as_path()), "open tab inside a renamed folder must follow the directory");
    assert_eq!(h.app.doc().title, "草稿.md", "child document keeps its own filename/title");
    assert!(dir.join("成稿").is_dir() && !dir.join("新建文件夹").exists(), "only renamed directory exists after rename");
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl }]); h.settle(4);
    assert!(!dir.join("新建文件夹").exists(), "Ctrl+S must not recreate the old directory from a stale open-tab path");
    assert_eq!(std::fs::read_to_string(dir.join("成稿").join("草稿.md")).unwrap(), "# 新正文\n\n这是只应存在于新文件夹的输入。\n");
    let active = h.app.docs.iter().filter(|d| d.path.as_ref().map(|p| p.starts_with(&dir)).unwrap_or(false)).count();
    assert_eq!(active, 1, "exactly one live Open Document for the saved file");
    rm(&dir);
}

#[test]
fn double_click_sidebar_title_text_enters_inline_rename_for_documents_and_folders() {
    let dir = nav_tmp("label-double-rename");
    std::fs::write(dir.join("甲.md"), "# 甲\n\n正文\n").unwrap();
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    let project = orditex_store::Project::create(&dir, "双击文字重命名").unwrap();
    let mut h = H::new_binder(project); h.settle(4);
    // 1) Document title text (not just the row center/blank tail).
    let rr = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").unwrap().1;
    let title_pos = Pos2::new(rr.left() + 38.0, rr.center().y);
    let _ = h.click_at(title_pos, 1); let _ = h.click_at(title_pos, 3);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(k, _)| k.as_str()), Some("甲.md"), "double-click on document title enters inline rename");
    assert_ne!(h.app.sidebar.mode(), Mode::Toc);
    h.app.sidebar.renaming = None; h.settle(2);
    // 2) Folder title text as well.
    let fr = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "卷").unwrap().1;
    let fp = Pos2::new(fr.left() + 38.0, fr.center().y);
    let _ = h.click_at(fp, 1); let _ = h.click_at(fp, 3);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(k, _)| k.as_str()), Some("卷"), "double-click on folder title enters inline rename");
    rm(&dir);
}


#[test]
fn folders_archive_with_children_via_action_and_drag_path_without_tail_archive_icon() {
    use orditex_store::Project;
    let dir = nav_tmp("folder-archive");
    std::fs::create_dir_all(dir.join("设定集").join("人物")).unwrap();
    std::fs::write(dir.join("设定集/人物/主角.md"), "# 主角\n\n随文件夹一起归档").unwrap();
    std::fs::write(dir.join("保留.md"), "# 保留\n").unwrap();
    let _p = Project::create(&dir, "文件夹归档").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    let folder_row = h.app.sidebar.rows.iter().find(|r| r.key == "设定集").unwrap().clone();
    assert!(matches!(folder_row.kind, RowKind::Folder));
    assert!(orditex_gui::sidebar::view::tail_icon_for(&folder_row, true, true).is_none(), "ordinary folders never show the tail archive icon");
    assert!(orditex_gui::sidebar::actions::menu_for(&folder_row, true).iter().any(|m| m.action == orditex_gui::sidebar::actions::MenuAction::Archive));
    assert!(orditex_gui::sidebar::actions::archive_row(&mut h.app, "设定集", h.t + 1.0)); h.settle(5);
    assert!(!dir.join("设定集").exists(), "original folder moved away");
    assert_eq!(std::fs::read_to_string(dir.join(".orditex/archive/设定集/人物/主角.md")).unwrap(), "# 主角\n\n随文件夹一起归档");
    let archived_folder = h.app.project.as_ref().unwrap().node(".orditex/archive/设定集").unwrap().clone();
    assert!(archived_folder.meta.archived && archived_folder.children.iter().any(|c| c.path == ".orditex/archive/设定集/人物"));
    h.app.sidebar.expanded.insert(Project::archive_root().into()); h.app.sidebar.invalidate(); h.settle(4);
    let archived_row = h.app.sidebar.rows.iter().find(|r| r.key == ".orditex/archive/设定集").cloned().expect("archived folder row");
    assert!(orditex_gui::sidebar::view::tail_icon_for(&archived_row, true, true).is_none());
    // Right-click restore puts the whole folder back with nested files and normal archived flags.
    assert!(h.app.restore_archived_row(".orditex/archive/设定集")); h.settle(6);
    assert!(dir.join("设定集/人物/主角.md").is_file() && !dir.join(".orditex/archive/设定集").exists());
    let restored = h.app.project.as_ref().unwrap().node("设定集").unwrap();
    assert!(!restored.meta.archived && restored.children.iter().all(|c| !c.meta.archived), "root={} children={:?}", restored.meta.archived, restored.children.iter().map(|c| (&c.path, c.kind, c.meta.archived, &c.children)).collect::<Vec<_>>());
    // The drag-to-archive path accepts the same folder source and moves the whole subtree.
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "设定集", Project::archive_root(), true); h.settle(5);
    assert!(!dir.join("设定集").exists() && dir.join(".orditex/archive/设定集/人物/主角.md").is_file(), "drag into Archive works for folders");
    assert!(dir.join("保留.md").is_file(), "unrelated siblings untouched");
    rm(&dir);
}

#[test]
fn ctrl_s_refreshes_binder_word_count_metadata_and_sidebar_row() {
    let dir = nav_tmp("save-wordcount");
    std::fs::write(dir.join("一楼.md"), "").unwrap();
    let _p = orditex_store::Project::create(&dir, "保存字数").unwrap();
    let mut h = H::base(); assert!(h.app.open_existing_project_at(&dir)); h.settle(8);
    assert_eq!(h.app.project.as_ref().unwrap().node("一楼.md").unwrap().meta.words, 0, "new empty file starts at 0");
    let body = "# 一楼\n\n为了把帖子读起来更有条理，我进行了分段总结。\n\n下面让我们进入正题，字数应该立即出现在左侧。\n";
    { let d = h.app.doc_mut(); d.buffer = orditex_core::DocBuffer::from_text(body.to_string()); d.dirty = true; }
    h.settle(2);
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl }]); h.settle(4);
    let expected = orditex_store::count_words(body);
    assert!(expected > 0);
    assert!(!h.app.doc().dirty, "Ctrl+S saved document");
    assert!(dir.join("一楼.md").is_file());
    assert_eq!(h.app.project.as_ref().unwrap().node("一楼.md").unwrap().meta.words, expected, "in-memory manifest word count refreshed on save");
    let row = h.app.sidebar.rows.iter().find(|r| r.key == "一楼.md").expect("sidebar row after save");
    assert_eq!(row.words, expected, "Binder row receives the refreshed count immediately");
    let reopened = orditex_store::Project::open(&dir).unwrap();
    assert_eq!(reopened.node("一楼.md").unwrap().meta.words, expected, "project.json persisted the refreshed count");
    rm(&dir);
}