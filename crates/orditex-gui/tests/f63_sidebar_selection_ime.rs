//! 回归：
//! 1) Binder 高亮跟随活动文档：活动文件在其祖先文件夹内时文件+祖先文件夹一起亮；
//!    单击文件夹只展开/收起，不顶掉活动文件高亮；新建未落盘临时标签时侧栏清空选中/无残留高亮。
//! 2) 侧栏重命名输入框遇搜狗 TSF PROCESSKEY：组合中的 Backspace 只归输入法，不删已提交文字；
//!    非组合的普通 Backspace 仍正常删除重命名内容。

use std::path::{Path, PathBuf};
use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::view::sidebar_row_selected;
use orditex_gui::sidebar::RowKind;
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-f63-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rm(d: &Path) { let _ = std::fs::remove_dir_all(d); }
fn key_ev(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn open_project(dir: &Path) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.sidebar_open = true;
        app.sidebar_w = 300.0;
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
    fn row(&self, key: &str) -> orditex_gui::sidebar::Row {
        self.app.sidebar.rows.iter().find(|r| r.key == key).cloned().unwrap_or_else(|| panic!("row {key} missing: {:?}", self.app.sidebar.rows.iter().map(|r| &r.key).collect::<Vec<_>>()))
    }
    fn click(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(4);
    }
}

#[test]
fn binder_highlight_follows_active_document_and_temp_tab_clears_stale_selection() {
    let dir = tmpdir("selection");
    std::fs::create_dir_all(dir.join("设定")).unwrap();
    std::fs::write(dir.join("设定").join("政府.md"), "政府正文\n").unwrap();
    std::fs::write(dir.join("设定").join("其它.md"), "其它正文\n").unwrap();
    std::fs::write(dir.join("根.md"), "根正文\n").unwrap();
    let _p = Project::create(&dir, "选择高亮回归").unwrap();
    let mut h = H::open_project(&dir);
    h.app.sidebar.expanded.insert("设定".into());
    h.app.sidebar.invalidate();
    h.app.open_file_at(dir.join("设定").join("政府.md"));
    h.settle(5);
    assert_eq!(h.app.sidebar_active_doc_key().as_deref(), Some("设定/政府.md"));
    assert!(sidebar_row_selected(&h.app, &h.row("设定/政府.md")), "活动文档行亮");
    assert!(sidebar_row_selected(&h.app, &h.row("设定")), "活动文档的祖先文件夹一起亮");
    assert!(!sidebar_row_selected(&h.app, &h.row("设定/其它.md")), "兄弟文档不亮");
    assert!(!sidebar_row_selected(&h.app, &h.row("根.md")), "无关根文档不亮");

    // 模拟点击文件夹之后：selected 可能记成文件夹（底栏操作仍可用），但视觉高亮必须仍跟随活动文档，
    // 文件夹和它里面的活动文档一起亮，不被顶掉。
    let before_active = h.app.active;
    let r = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "设定").unwrap().1;
    h.click(r.center());
    assert!(!h.app.sidebar.expanded.contains("设定"), "单击文件夹执行展开/收起");
    assert_eq!(h.app.active, before_active, "点击文件夹不切走当前活动文档");
    assert_eq!(h.app.sidebar_active_doc_key().as_deref(), Some("设定/政府.md"));
    assert!(sidebar_row_selected(&h.app, &h.row("设定")), "文件夹收起后仍因活动文档在其子树内而亮");
    // 再点一次展开：活动文档与文件夹同时亮。
    h.settle(40); // 超过双击窗口：第二次是普通单击而不是双击重命名
    let r = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "设定").unwrap().1;
    h.click(r.center());
    assert!(h.app.sidebar.expanded.contains("设定"));
    assert!(sidebar_row_selected(&h.app, &h.row("设定/政府.md")), "重新展开后活动文件仍亮");
    assert!(sidebar_row_selected(&h.app, &h.row("设定")), "重新展开后文件夹仍亮");

    // 新建临时标签（只存在内存，未落盘）：侧栏没有它的行，旧文件/祖先文件夹都不得残留高亮或选中。
    h.app.new_doc();
    h.settle(4);
    assert!(h.app.doc().path.is_none(), "新标签是未落盘临时稿");
    assert_eq!(h.app.sidebar_active_doc_key(), None, "临时标签没有侧栏 key");
    assert!(h.app.sidebar.selected.is_none(), "新建临时标签清空 sidebar.selected，不保留上一个文件");
    let rows = h.app.sidebar.rows.clone();
    assert!(rows.iter().any(|r| r.key == "设定/政府.md"), "原文档仍在另一个标签与侧栏里");
    for r in &rows {
        if matches!(r.kind, RowKind::Doc | RowKind::Folder) && r.key != ".orditex/archive" {
            assert!(!sidebar_row_selected(&h.app, r), "临时标签活动时旧文件/文件夹都不亮：{}", r.key);
        }
    }

    // 切回已落盘的活动节点：selected 与视觉高亮同步回来（文件夹+文档一起亮）。
    let idx = h.app.docs.iter().position(|d| d.path.as_deref() == Some(dir.join("设定/政府.md").as_path())).unwrap();
    h.app.activate_doc(idx);
    h.settle(3);
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("设定/政府.md"), "切回文件标签后选中与活动文档对齐");
    assert!(sidebar_row_selected(&h.app, &h.row("设定/政府.md")) && sidebar_row_selected(&h.app, &h.row("设定")));
    rm(&dir);
}

#[test]
fn sidebar_rename_sogou_processkey_backspace_keeps_committed_text_then_normal_backspace_deletes() {
    let dir = tmpdir("rename-ime");
    std::fs::write(dir.join("旧名.md"), "正文\n").unwrap();
    let _p = Project::create(&dir, "重命名输入法回归").unwrap();
    let mut h = H::open_project(&dir);
    // 进入侧栏内联重命名：模拟已经用搜狗提交了「新」，后面还跟着输入法内未上屏的拼音。
    h.app.sidebar.selected = Some("旧名.md".into());
    h.app.sidebar.renaming = Some(("旧名.md".into(), "旧名新".into()));
    h.app.sidebar.rename_focused = false;
    h.app.sidebar.rename_blurred = false;
    h.settle(7);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(_, b)| b.as_str()), Some("旧名新"), "重命名输入框已聚焦并保留已提交文字");

    // 搜狗 TSF：组合中的拼音字母与 Backspace 都被包成 VK_PROCESSKEY；此时拼音还在输入法里。
    for vk in [0x4E_u32, 0x49, 0x08, 0x08] {
        orditex_gui::ime::note_ime_consumed_key(vk);
    }
    h.frame(vec![key_ev(Key::N, true), key_ev(Key::I, true), key_ev(Key::Backspace, true), key_ev(Key::Backspace, true), key_ev(Key::Backspace, false)]);
    h.settle(3);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(_, b)| b.as_str()), Some("旧名新"), "IME 接管的 Backspace 只删输入法拼音，不得删已提交的「新」或更早文字");
    assert!(h.app.sidebar.renaming.is_some(), "重命名态保持");

    // 组合结束后普通 Backspace（不再被 PROCESSKEY 接管）：应正常删掉重命名输入框的最后一个字。
    h.frame(vec![key_ev(Key::Backspace, true), key_ev(Key::Backspace, false)]);
    h.settle(3);
    let buf = h.app.sidebar.renaming.as_ref().map(|(_, b)| b.as_str()).unwrap_or("");
    assert_eq!(buf, "旧名", "非组合的普通退格仍正常删除输入框里的字（守卫不会永久禁用退格）：{buf:?}");
    rm(&dir);
}
