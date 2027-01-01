//! 回归：文档被拖动/改名/归档后，DocIo 的 WAL 键、锁、基准必须跟着路径迁移。
//! 旧 bug：retarget_open_docs 只改 path/title/refresh_stamp，旧 doc_key 的 WAL 留在原名；
//! 以后在旧文件名上新建空文件会读到旧 WAL → 「WAL 所基于的磁盘版本已变化」→ 永远保存失败。

use std::path::{Path, PathBuf};
use egui::{Event, FullOutput, Modifiers, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-f61-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rm(d: &Path) { let _ = std::fs::remove_dir_all(d); }

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn open_project(dir: &Path) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.sidebar_open = true;
        assert!(app.open_existing_project_at(dir), "open fixture project");
        let mut h = Self { ctx, app, t: 0.0 };
        h.settle(8);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn settle(&mut self, n: usize) { for _ in 0..n { let _ = self.frame(vec![]); } }
    fn type_text(&mut self, s: &str) { let _ = self.frame(vec![Event::Text(s.to_string())]); self.settle(2); }
    fn doc_text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
}

#[test]
fn moving_dirty_open_doc_rekeys_wal_lock_and_never_poisons_future_same_name_file() {
    let dir = tmpdir("move-rekey");
    std::fs::write(dir.join("甲.md"), "旧正文\n").unwrap();
    let _p = orditex_store::Project::create(&dir, "WAL改键回归").unwrap();
    let mut h = H::open_project(&dir);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲.md").as_path()));
    assert_eq!(h.app.doc().io.doc_key(), "甲.md", "打开时 WAL 键是工程相对路径");

    // 原地编辑产生未保存修改 + 旧键 甲.md 的 WAL。
    h.app.doc_mut().cursor = 0;
    h.type_text("新");
    assert_eq!(h.doc_text(), "新旧正文\n");
    assert!(h.app.doc().dirty);
    let wal_dir = dir.join(".orditex").join("wal");
    assert!(wal_dir.join("甲.wal").is_file(), "编辑后旧键 WAL 存在");
    assert!(h.app.doc().io.replay_err.is_none());

    // 新建文件夹并把打开着的脏文档拖进去 → 路径改名，retarget_open_docs 必须连 WAL/锁一起迁移。
    let made = orditex_gui::sidebar::actions::new_entry_at(&mut h.app, true, Some(&dir)).expect("create folder");
    let folder_name = made.file_name().unwrap().to_string_lossy().into_owned();
    h.settle(3);
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "甲.md", &folder_name, true);
    h.settle(5);
    let moved = dir.join(&folder_name).join("甲.md");
    assert_eq!(h.app.doc().path.as_deref(), Some(moved.as_path()), "标签指向移动后的路径");
    assert_eq!(h.app.doc().io.doc_key(), format!("{folder_name}/甲.md"), "WAL/锁键跟随新相对路径");
    assert_eq!(std::fs::read_to_string(&moved).unwrap(), "新旧正文\n", "未保存的修改随移动安全写入新路径");
    assert!(!h.app.doc().dirty, "写入新路径后文档干净，后续 Ctrl+S 不会重复/丢字");
    assert!(!wal_dir.join("甲.wal").exists(), "旧键 WAL 已收尾，不留在旧文件名下成为幽灵");
    assert!(!wal_dir.join("甲.base").exists(), "旧键 WAL 基准一并清理");
    assert!(h.app.doc().io.replay_err.is_none(), "新 io 不应带重放错误");

    // 之后在旧文件名上新建一个空文件并打开：旧 WAL 已不在，绝不能误报基准冲突而拒绝保存。
    std::fs::write(dir.join("甲.md"), "").unwrap();
    h.app.open_file_at(dir.join("甲.md"));
    h.settle(4);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲.md").as_path()));
    assert_eq!(h.app.doc().io.doc_key(), "甲.md");
    assert!(h.app.doc().io.replay_err.is_none(), "同名新文件不会读到被移动文档的旧 WAL：{:?}", h.app.doc().io.replay_err);
    h.app.doc_mut().cursor = 0;
    h.type_text("全新的内容");
    h.settle(2);
    assert!(h.app.doc().dirty);
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl }]);
    h.settle(3);
    assert_eq!(std::fs::read_to_string(dir.join("甲.md")).unwrap(), "全新的内容", "同名新文件能正常保存");
    assert!(h.app.doc().io.replay_err.is_none());
    assert!(!h.app.doc().dirty);
    rm(&dir);
}
