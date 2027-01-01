//! 回归：工程 Binder 里文件夹可作为拖动源——可放进其它文件夹、可移出到根、可在同级调整顺序；
//! 不能搬进自己/子孙。移动整棵文件夹时磁盘、manifest 子树、已打开脏文档的路径/WAL 全部跟随。

use std::path::{Path, PathBuf};
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::view::{apply_drop, ROOT_DROP};
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-f62-{tag}-{stamp}-{n}"));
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
        app.sidebar_w = 360.0;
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
    fn row(&self, key: &str) -> Rect {
        self.app.sidebar.row_hits.iter().find(|(k, _)| k == key).map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("sidebar row {key:?} not painted; have {:?}", self.app.sidebar.rows.iter().map(|r| &r.key).collect::<Vec<_>>()))
    }
    fn press(&mut self, p: Pos2) -> FullOutput { self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]) }
    fn release(&mut self, p: Pos2) -> FullOutput { self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]) }
    fn drag(&mut self, src_key: &str, target_pos: Pos2) {
        let s = self.row(src_key).center();
        let _ = self.frame(vec![Event::PointerMoved(s)]);
        let _ = self.press(s);
        // 先移动到目标附近再落点（激活拖动 + 让落点反馈帧稳定）。
        let _ = self.frame(vec![Event::PointerMoved(Pos2::new(target_pos.x, target_pos.y - 2.0))]);
        let _ = self.frame(vec![Event::PointerMoved(target_pos)]);
        let _ = self.frame(vec![]);
        let _ = self.release(target_pos);
        self.settle(6);
    }
    fn text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
}

fn root_keys(h: &H) -> Vec<String> {
    h.app.project.as_ref().unwrap().manifest().roots.iter().map(|n| n.path.clone()).collect()
}

#[test]
fn folder_can_be_dragged_into_another_folder_out_to_root_and_reordered_with_dirty_open_doc_following() {
    let dir = tmpdir("folder-dnd");
    std::fs::create_dir_all(dir.join("甲卷")).unwrap();
    std::fs::create_dir_all(dir.join("乙卷")).unwrap();
    std::fs::write(dir.join("甲卷").join("甲稿.md"), "甲稿正文\n").unwrap();
    std::fs::write(dir.join("乙卷").join("乙稿.md"), "乙稿正文\n").unwrap();
    std::fs::write(dir.join("根稿.md"), "根稿正文\n").unwrap();
    let _p = Project::create(&dir, "文件夹拖拽回归").unwrap();
    let mut h = H::open_project(&dir);

    // 打开甲卷里的文档并制造未保存修改 + WAL（旧键 甲卷/甲稿.md）。
    h.app.open_file_at(dir.join("甲卷").join("甲稿.md"));
    h.settle(5);
    assert_eq!(h.app.doc().io.doc_key(), "甲卷/甲稿.md");
    h.app.doc_mut().cursor = 0;
    h.type_text("改");
    assert_eq!(h.text(), "改甲稿正文\n");
    assert!(h.app.doc().dirty);
    assert!(dir.join(".orditex/wal/甲卷-甲稿.wal").is_file(), "旧键 WAL 已产生: {:?}", std::fs::read_dir(dir.join(".orditex/wal")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());

    // 1) 真实指针拖动：把根文件夹「甲卷」拖到「乙卷」行中间 → 放进乙卷。
    let target_center = h.row("乙卷").center();
    h.drag("甲卷", target_center);
    assert!(!dir.join("甲卷").exists(), "根下的甲卷已搬走: toast={:?}", h.app.sidebar.toast);
    assert!(dir.join("乙卷/甲卷/甲稿.md").is_file(), "整棵子树随文件夹搬入乙卷");
    assert_eq!(std::fs::read_to_string(dir.join("乙卷/甲卷/甲稿.md")).unwrap(), "改甲稿正文\n", "打开文档的未保存修改随文件夹写入新路径");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("乙卷/甲卷").is_some() && reopened.node("乙卷/甲卷/甲稿.md").is_some(), "manifest 子树路径全部换成新前缀");
    assert!(reopened.node("甲卷").is_none() && reopened.node("甲卷/甲稿.md").is_none());
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("乙卷/甲卷/甲稿.md").as_path()), "已打开标签跟随整个文件夹的新路径");
    assert_eq!(h.app.doc().io.doc_key(), "乙卷/甲卷/甲稿.md", "打开文档的 WAL/锁键也随文件夹迁移");
    assert_eq!(h.text(), "改甲稿正文\n");
    assert!(!h.app.doc().dirty, "未保存修改已写入新路径");
    assert!(h.app.doc().io.replay_err.is_none());
    assert!(!dir.join(".orditex/wal/甲卷-甲稿.wal").exists(), "旧键 WAL 已收尾");

    // 2) 不能把文件夹搬进自己的子文件夹：直接调用入口验证拒绝 + 零改动；真实拖动也无效。
    h.app.last_error = None;
    apply_drop(&mut h.app, "乙卷", "乙卷/甲卷", true);
    h.settle(3);
    assert!(dir.join("乙卷/甲卷/甲稿.md").is_file(), "拒绝成环移动后磁盘原样");
    assert!(h.app.sidebar.toast.as_ref().map(|(m, _)| m.contains("不能把文件夹移动到它自己或它的子文件夹")).unwrap_or(false), "应给出可见拒绝提示：{:?}", h.app.sidebar.toast);
    // 让乙卷展开，真实拖父文件夹到子文件夹行中间也不得改变任何东西。
    h.app.sidebar.expanded.insert("乙卷".into());
    h.app.sidebar.invalidate();
    h.settle(4);
    let child_center = h.row("乙卷/甲卷").center();
    h.drag("乙卷", child_center);
    assert!(dir.join("乙卷/甲卷/甲稿.md").is_file() && dir.join("乙卷/乙稿.md").is_file(), "拖进自己子孙被拒绝，子树完好");

    // 3) 真实指针拖动：把嵌套的「乙卷/甲卷」拖到侧栏空白根区 → 移出到工程根。
    assert!(h.app.sidebar.expanded.contains("乙卷"), "目标文件夹应保持展开");
    let last_bottom = h.app.sidebar.rows.iter().filter_map(|r| h.app.sidebar.row_hits.iter().find(|(k, _)| k == &r.key).map(|(_, rr)| rr.bottom())).fold(0.0_f32, f32::max);
    let area = h.app.sidebar.panel_rect;
    let root_drop = Pos2::new(area.left() + 110.0, (last_bottom + 60.0).min(area.bottom() - 40.0));
    assert!(!h.app.sidebar.rows.iter().any(|r| h.app.sidebar.row_hits.iter().any(|(k, rr)| k == &r.key && rr.contains(root_drop))), "落点在空白根区而不是任何行上");
    h.drag("乙卷/甲卷", root_drop);
    assert!(dir.join("甲卷/甲稿.md").is_file() && !dir.join("乙卷/甲卷").exists(), "嵌套文件夹被拖出到工程根: toast={:?}", h.app.sidebar.toast);
    assert_eq!(std::fs::read_to_string(dir.join("甲卷/甲稿.md")).unwrap(), "改甲稿正文\n");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("甲卷").is_some() && reopened.node("甲卷/甲稿.md").is_some() && reopened.node("乙卷/甲卷").is_none(), "manifest 子树路径更新回根前缀");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲卷/甲稿.md").as_path()));
    assert_eq!(h.app.doc().io.doc_key(), "甲卷/甲稿.md");
    assert_eq!(std::fs::read_to_string(dir.join("甲卷/甲稿.md")).unwrap(), "改甲稿正文\n");
    assert!(h.app.doc().io.replay_err.is_none());

    // 4) 同级调整位置：此刻根下顺序应为 [乙卷, 根稿.md, 甲卷]（甲卷最后被移出到根）。
    let before = root_keys(&h);
    let (i_b, i_j) = (before.iter().position(|k| k == "乙卷").unwrap(), before.iter().position(|k| k == "甲卷").unwrap());
    assert!(i_j > i_b, "夹具：甲卷当前排在乙卷之后，准备向上拖：{before:?}");
    let y_rect = h.row("乙卷");
    let top_edge = Pos2::new(y_rect.center().x, y_rect.top() + y_rect.height() * 0.15);
    h.drag("甲卷", top_edge);
    let after = root_keys(&h);
    assert!(after.iter().position(|k| k == "甲卷") < after.iter().position(|k| k == "乙卷"), "向上拖到乙卷顶缘：甲卷应排到乙卷之前 {before:?} -> {after:?}, toast={:?}", h.app.sidebar.toast);
    assert!(dir.join("甲卷/甲稿.md").is_file() && dir.join("乙卷/乙稿.md").is_file() && dir.join("根稿.md").is_file(), "同级排序不改任何磁盘路径/内容");
    assert_eq!(std::fs::read_to_string(dir.join("甲卷/甲稿.md")).unwrap(), "改甲稿正文\n");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("甲卷/甲稿.md").as_path()), "同级排序后已打开文档路径仍正确");
    // 4b) 向下排序：把排在前面的甲卷拖到乙卷行的下边缘 → 插到乙卷后面（不能误当成放进乙卷）。
    let before_down = root_keys(&h);
    assert!(before_down.iter().position(|k| k == "甲卷").unwrap() < before_down.iter().position(|k| k == "乙卷").unwrap(), "夹具：甲卷当前在乙卷之前：{before_down:?}");
    let yb = h.row("乙卷");
    let bottom_edge = Pos2::new(yb.center().x, yb.top() + yb.height() * 0.85);
    h.drag("甲卷", bottom_edge);
    let after_down = root_keys(&h);
    assert!(after_down.iter().position(|k| k == "甲卷").unwrap() > after_down.iter().position(|k| k == "乙卷").unwrap(), "向下拖到乙卷底缘：甲卷应排到乙卷之后 {before_down:?} -> {after_down:?}, toast={:?}", h.app.sidebar.toast);
    assert!(dir.join("甲卷/甲稿.md").is_file() && dir.join("乙卷/乙稿.md").is_file(), "向下排序同样只是调清单顺序，不把文件夹塞进乙卷");
    assert!(!dir.join("乙卷/甲卷").exists(), "底缘排序不得变成移入乙卷");
    let after = after_down;
    // 顺序持久化：重新打开工程仍是新顺序。
    let reopened = Project::open(&dir).unwrap();
    let disk_order: Vec<String> = reopened.manifest().roots.iter().map(|n| n.path.clone()).collect();
    assert_eq!(disk_order, after, "同级新顺序写回 project.json");
    // 文档仍可正常保存（WAL key 没被排序破坏）。
    h.app.doc_mut().cursor = 0;
    h.type_text("再");
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl }]);
    let _ = h.frame(vec![Event::Key { key: egui::Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl }]);
    h.settle(3);
    assert_eq!(std::fs::read_to_string(dir.join("甲卷/甲稿.md")).unwrap(), "再改甲稿正文\n", "排序后文档照常保存");
    let _ = ROOT_DROP;
    rm(&dir);
}
