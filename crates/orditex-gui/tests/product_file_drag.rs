//! 文件模式拖拽：真实临时目录里把普通文件拖进文件夹/移回根；不覆盖、不串工程 manifest、已打开标签跟随。

use std::path::PathBuf;
use egui::{Event, FullOutput, Modifiers, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::{Mode, RowKind};
use orditex_gui::sidebar::view::{ROOT_DROP, apply_drop};
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;

fn root(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("product-filedrag-{}", std::process::id())).join(tag);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn new(dir: &std::path::Path, opened: &std::path::Path) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.open_path(opened.to_path_buf());
        app.doc_mut().show_welcome = false;
        app.project = None;
        app.sidebar_open = true;
        app.sidebar.mode = Some(Mode::Files);
        app.sidebar.browse = Some(dir.to_path_buf());
        app.sidebar.expanded.clear();
        app.sidebar.invalidate();
        let mut h = Self { ctx, app, t: 0.0 };
        h.settle(8); h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT; out
    }
    fn idle(&mut self) -> FullOutput { self.frame(vec![]) }
    fn settle(&mut self, n: usize) { for _ in 0..n { let _ = self.idle(); } }
    fn text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
}

#[test]
fn file_mode_drag_moves_into_folder_and_back_to_root_without_losing_open_tab() {
    let dir = root("move");
    let old = dir.join("note.md");
    let folder = dir.join("卷");
    std::fs::write(&old, "hello 文件模式").unwrap();
    std::fs::create_dir(&folder).unwrap();
    let mut h = H::new(&dir, &old);
    let rows = h.app.sidebar.rows.clone();
    assert_eq!(rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), vec!["卷", "note.md"], "文件树应显示文件夹和文件");
    assert_eq!(rows[0].kind, RowKind::Folder);
    assert_eq!(rows[1].kind, RowKind::Doc);
    assert!(h.app.sidebar.row_hits.iter().any(|(k, _)| k == "note.md"), "源文件行应真实绘制并可拖");
    // 记住内存里的最近文件，移动后应跟随。
    h.app.recent_files = vec![orditex_gui::recent_files::RecentFile { path: old.to_string_lossy().into_owned(), title: "note.md".into(), dir: dir.to_string_lossy().into_owned(), opened_at: 1 }];

    apply_drop(&mut h.app, "note.md", "卷", true);
    let new = folder.join("note.md");
    assert!(!old.exists(), "旧路径应已移走");
    assert_eq!(std::fs::read_to_string(&new).unwrap(), "hello 文件模式", "字节不变");
    assert_eq!(h.text(), "hello 文件模式", "已打开标签内容/撤销栈不丢失");
    assert_eq!(h.app.doc().path.as_deref(), Some(new.as_path()), "打开标签 path 跟随");
    assert_eq!(h.app.doc().title, "note.md");
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("卷/note.md"));
    assert!(h.app.sidebar.expanded.contains("卷"));
    assert_eq!(h.app.recent_files[0].path, new.to_string_lossy());
    assert_eq!(h.app.recent_files[0].dir, folder.to_string_lossy());
    assert!(h.app.last_error.is_none());
    // 不创建 manifest：文件模式只是搬文件，不是工程操作。
    assert!(!dir.join(".orditex").join("project.json").exists(), "不创建工程 manifest");

    h.settle(8);
    // 新规格：文件模式只显示当前浏览根一层、不内联展开；移入「卷」后原根只应还有文件夹行，旧位置文件消失。
    let keys: Vec<String> = h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect();
    assert_eq!(keys, vec!["卷".to_string()], "当前根只显示一层，移入卷的 note.md 不再内联在根行里");
    assert!(!keys.iter().any(|k| k == "note.md"));
    // 进入卷（新规格靠双击切换浏览根）后能看到移入的文件；再从文件浏览根拖到空白根区。
    h.app.sidebar.browse = Some(folder.clone());
    h.app.sidebar.forward.push(dir.clone()); // 模拟双击进入时压入旧顶层根
    h.app.sidebar.invalidate();
    h.settle(8);
    let keys_in: Vec<String> = h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect();
    assert!(keys_in.contains(&"note.md".to_string()), "进入卷后显示其直接内容：{keys_in:?}");
    apply_drop(&mut h.app, "note.md", ROOT_DROP, false);
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "hello 文件模式");
    assert!(!new.exists());
    assert_eq!(h.app.doc().path.as_deref(), Some(old.as_path()));
    assert_eq!(h.app.recent_files[0].path, old.to_string_lossy());
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    h.settle(8);
    let keys: Vec<String> = h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect();
    assert!(keys.contains(&"note.md".to_string()), "移回根后应重新可见");
    assert!(!keys.contains(&"卷/note.md".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_mode_drag_refuses_overwrite_non_folder_targets_and_folders_as_source() {
    let dir = root("refuse");
    std::fs::create_dir(&dir.join("甲")).unwrap();
    std::fs::create_dir(&dir.join("乙")).unwrap();
    let a = dir.join("a.md"); let b = dir.join("b.md"); let clash = dir.join("甲").join("a.md");
    std::fs::write(&a, "root A").unwrap();
    std::fs::write(&b, "root B").unwrap();
    std::fs::write(&clash, "existing in 甲").unwrap();
    let mut h = H::new(&dir, &a);
    h.settle(4);
    assert!(h.app.sidebar.rows.iter().any(|r| r.key == "a.md"), "rows={:?}", h.app.sidebar.rows.iter().map(|r|&r.key).collect::<Vec<_>>());
    // 同名目标不覆盖：两边原字节不变，提示可见。
    apply_drop(&mut h.app, "a.md", "甲", true);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "root A");
    assert_eq!(std::fs::read_to_string(&clash).unwrap(), "existing in 甲");
    assert_eq!(h.app.doc().path.as_deref(), Some(a.as_path()));
    assert!(h.app.last_error.as_deref().unwrap_or("").contains("已存在同名文件"));

    // 文件模式的落点必须是文件夹：拖到另一份文档上不移动。
    h.app.last_error = None;
    apply_drop(&mut h.app, "a.md", "b.md", false);
    assert!(a.exists() && b.exists());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "root A");
    assert!(h.app.last_error.as_deref().unwrap_or("").contains("只能拖到文件夹"), "err={:?}", h.app.last_error);

    // 文件夹不是可拖源：不会把整个文件夹搬进文件夹。
    h.app.last_error = None;
    apply_drop(&mut h.app, "甲", "乙", true);
    assert!(dir.join("甲").is_dir() && dir.join("乙").is_dir());
    assert!(!dir.join("乙").join("甲").exists());
    assert!(h.app.last_error.as_deref().unwrap_or("").contains("只能拖动文件"), "err={:?}", h.app.last_error);

    // 已在目标文件夹里：无操作、无错误。
    h.app.last_error = None;
    apply_drop(&mut h.app, "甲/a.md", "甲", true);
    assert_eq!(std::fs::read_to_string(&clash).unwrap(), "existing in 甲");
    assert!(h.app.last_error.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
