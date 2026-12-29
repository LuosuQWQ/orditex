//! T01 版本历史整合验收：单一入口、统一打开/关闭、对比当前稿（含未保存修改）、去引擎术语。

use std::path::PathBuf;

use egui::{Event, FontFamily, FontId, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_gui::ui::palette;
use orditex_gui::ui::timeline;
use orditex_gui::ui::titlebar::{self, MenuAction};
use orditex_store::{HistoryStore, Project};

const DT: f64 = 1.0 / 60.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().show_welcome = false;
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, height), mods: Modifiers::NONE };
        h.idle();
        h.idle();
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: self.mods,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n { out = self.idle(); }
        out
    }
    fn click(&mut self, p: Pos2) {
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }
    /// Real pointer sequence: move, settle one frame, press, release, settle.
    fn click_pointer(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.idle();
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        let _ = self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        let out = self.frame(vec![up]);
        self.settle(2);
        out
    }
    fn tap(&mut self, key: Key) {
        let ev = |pressed: bool| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![ev(true), ev(false)]);
        self.idle();
    }
}

fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("ui-t01-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn all_text(out: &FullOutput) -> String {
    fn walk(shape: &egui::Shape, buf: &mut String) {
        match shape {
            egui::Shape::Text(t) => { buf.push_str(t.galley.text()); buf.push('\n'); }
            egui::Shape::Vec(v) => for s in v { walk(s, buf); },
            _ => {}
        }
    }
    let mut buf = String::new();
    for cs in &out.shapes { walk(&cs.shape, &mut buf); }
    buf
}

fn diff_text(out: &FullOutput) -> String {
    fn walk(shape: &egui::Shape, buf: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                let s = t.galley.text();
                if s.contains('│') { buf.push_str(s); buf.push('\n'); }
            }
            egui::Shape::Vec(v) => for s in v { walk(s, buf); },
            _ => {}
        }
    }
    let mut buf = String::new();
    for cs in &out.shapes { walk(&cs.shape, &mut buf); }
    buf
}

// ============================================================ 1. 单一历史菜单/命令面板入口

#[test]
fn single_history_entry_menu_palette_and_separators_are_valid() {
    let dir = root("entries");
    let _ = Project::create(&dir, "T01 工程").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.project = Some(Project::open(&dir).unwrap());

    let items = titlebar::menu_items(&app, 4);
    let history: Vec<_> = items.iter().filter(|i| matches!(i.3, MenuAction::ShowHistory | MenuAction::ShowTimeline)).collect();
    assert_eq!(history.len(), 1, "工程菜单应只有 1 个历史入口：{items:?}");
    let (label, hint, _cmd, act) = history[0];
    assert_eq!(*act, MenuAction::ShowHistory);
    assert_eq!(*label, "版本历史…");
    assert_eq!(*hint, orditex_gui::shortcuts::hint("view.history"));
    assert!(!items.iter().any(|i| i.3 == MenuAction::ShowTimeline), "不应再有 ShowTimeline 菜单项：{items:?}");
    assert_eq!(items.len(), 7, "删掉 1 项后工程菜单共 7 项：{items:?}");
    let seps = titlebar::menu_separators_after(&app, 4);
    assert_eq!(seps, vec![1, 3, 5], "工程菜单分隔线应落在 1/3/5：{seps:?}");
    assert!(seps.windows(2).all(|w| w[0] < w[1]) && seps.iter().all(|i| *i < items.len()), "分隔线索引应合法升序");

    app.lang = Lang::En;
    let en = titlebar::menu_items(&app, 4);
    let en_h: Vec<_> = en.iter().filter(|i| matches!(i.3, MenuAction::ShowHistory | MenuAction::ShowTimeline)).collect();
    assert_eq!(en_h.len(), 1);
    assert_eq!(en_h[0].0, "Version history…");
    assert_eq!(en_h[0].1, orditex_gui::shortcuts::hint("view.history"));

    let pal = palette::all_items_for_test();
    assert!(pal.iter().any(|(id, zh, en)| *id == "view.history" && *zh == "版本历史" && *en == "Version history"));
    assert!(!pal.iter().any(|(id, ..)| *id == "view.timeline"), "命令面板不应再有 view.timeline：{pal:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 统一打开/关闭；无工程提示

#[test]
fn open_toggle_and_history_open_panel_all_route_to_unified_timeline() {
    let dir = root("open-close");
    let _ = Project::create(&dir, "T01 开关").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.project = Some(Project::open(&dir).unwrap());
    app.open_version_history();
    assert!(app.timeline_open && !app.history_open, "有工程打开统一版本历史：timeline={} history={}", app.timeline_open, app.history_open);
    app.toggle_version_history();
    assert!(!app.timeline_open && !app.history_open, "再切换一次应收起");
    app.open_version_history();
    app.toggle_version_history();
    assert!(!app.timeline_open && !app.history_open);
    app.history_open_panel();
    assert!(app.timeline_open && !app.history_open, "history_open_panel 也应委托到统一面板");
    app.close_version_history();
    assert!(!app.timeline_open && !app.history_open);

    let mut plain = OrditexApp::new_for_test();
    plain.open_version_history();
    assert!(!plain.timeline_open && !plain.history_open, "无工程时不应打开面板");
    let err = plain.last_error.clone().unwrap_or_default();
    assert!(err.contains("版本历史") && err.contains("工程"), "无工程时应有可读说明：{err:?}");
    plain.lang = Lang::En;
    plain.last_error = None;
    plain.open_version_history();
    let en = plain.last_error.clone().unwrap_or_default();
    assert!(en.contains("Version history") && en.contains("project"), "English no-project hint readable: {en:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. 当前稿对比（含未保存修改）与磁盘回退

#[test]
fn current_draft_text_prefers_unsaved_buffer_and_falls_back_to_disk() {
    let dir = root("current-draft");
    let _ = Project::create(&dir, "T01 当前稿").unwrap();
    std::fs::write(dir.join("章.md"), "磁盘版\n").unwrap();
    std::fs::write(dir.join("未打开.md"), "磁盘未打开\n").unwrap();
    let mut h = H::new(1280.0, 860.0, "");
    h.app.project = Some(Project::open(&dir).unwrap());
    {
        let d = h.app.doc_mut();
        d.path = Some(dir.join("章.md"));
        d.title = "章.md".into();
        d.buffer = DocBuffer::from_text("未保存版\n".to_string());
        d.dirty = true;
        d.show_welcome = false;
    }
    let root_path = h.app.project.as_ref().unwrap().root().to_path_buf();
    let opened = timeline::current_draft_text_for(&h.app, &root_path, "章.md").expect("打开的工程文档应返回缓冲正文");
    assert_eq!(opened, "未保存版\n", "应优先返回未保存的内存缓冲，而不是磁盘文本");
    assert_ne!(opened, std::fs::read_to_string(dir.join("章.md")).unwrap());
    let disk = timeline::current_draft_text_for(&h.app, &root_path, "未打开.md").expect("未打开文件应读磁盘");
    assert_eq!(disk, "磁盘未打开\n");
    assert!(timeline::current_draft_text_for(&h.app, &root_path, "不存在.md").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timeline_renders_version_history_title_compare_switch_and_current_draft_diff() {
    let dir = root("render-compare");
    let file = dir.join("章.md");
    std::fs::write(&file, "未保存版\n").unwrap();
    let _ = Project::create(&dir, "T01 渲染").unwrap();
    let store = HistoryStore::new(&dir);
    let snap = store.create_file_snapshot("章.md", "磁盘版\n".as_bytes(), true, Some("手动".into())).unwrap().unwrap();
    let mut h = H::new(1280.0, 860.0, "");
    h.app.project = Some(Project::open(&dir).unwrap());
    {
        let d = h.app.doc_mut();
        d.path = Some(file.clone());
        d.title = "章.md".into();
        d.buffer = DocBuffer::from_text("未保存版\n".to_string());
        d.dirty = true;
        d.show_welcome = false;
        d.disk_hash = orditex_store::fnv1a64("磁盘版\n".as_bytes());
    }
    h.app.open_version_history();
    let out = h.settle(10);
    let txt = all_text(&out);
    assert!(txt.contains("版本历史") && !txt.contains("快照时间轴"), "窗口大标题应为版本历史且不含旧名：\n{txt}");
    assert!(!txt.contains("存储块"), "右上角主文案不应包含引擎术语“存储块”：\n{txt}");
    assert!(txt.contains("个版本") && txt.contains("已用"), "右上角应显示用户可读的版本数/用量：\n{txt}");
    assert!(h.app.timeline_open && !h.app.history_open);

    // 展开最新快照的内联卡片（默认与上一版本对比）。
    let row_id = egui::Id::new(("tl_snapshot_row", snap.id.clone()));
    let row = h.ctx.read_response(row_id).expect("快照行命中区").rect;
    h.click(row.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("上一版本") && txt.contains("当前稿"), "标题行应显示对比基准胶囊：\n{txt}");

    // 切到「当前稿」：与未保存的当前缓冲对比，显示含未保存修改提示、当前稿块头与新增内容。
    let cur_cap = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 1u8))).expect("当前稿胶囊").rect;
    h.click(cur_cap.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("对比当前稿（含未保存修改）"), "脏文档应注明含未保存修改：\n{txt}");
    assert!(txt.contains("版本第") && txt.contains("当前稿第"), "块头应使用版本/当前稿标签：\n{txt}");
    assert!(txt.contains("未保存版"), "当前稿新增行应显示未保存的缓冲内容：\n{txt}");
    assert!(!txt.contains("对比当前稿（与磁盘一致）"));

    // 文档与磁盘一致后，提示切为已保存。
    h.app.doc_mut().dirty = false;
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("对比当前稿（与磁盘一致）"), "干净文档应注明与磁盘一致：\n{txt}");

    // Esc 关闭统一窗口。
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.timeline_open && !h.app.history_open);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_current_draft_shows_clear_compare_message() {
    let dir = root("missing-draft");
    let file = dir.join("章.md");
    std::fs::write(&file, "磁盘版\n").unwrap();
    let _ = Project::create(&dir, "T01 缺失").unwrap();
    let store = HistoryStore::new(&dir);
    let snap = store.create_file_snapshot("章.md", "磁盘版\n".as_bytes(), true, Some("手动".into())).unwrap().unwrap();
    let mut h = H::new(1280.0, 860.0, "");
    h.app.project = Some(Project::open(&dir).unwrap());
    {
        let d = h.app.doc_mut();
        d.path = Some(dir.join("另一篇.md"));
        d.title = "另一篇.md".into();
        d.show_welcome = false;
    }
    h.app.open_version_history();
    let _ = h.settle(8);
    // 左栏选中旧的 章.md，展开快照并切换当前稿；随后删除磁盘文件模拟文稿不存在。
    let left_row = h.ctx.read_response(egui::Id::new(("tl_doc_row", "章.md".to_string()))).expect("章.md 左栏行").rect;
    h.click(left_row.center());
    let _ = h.settle(3);
    let row = h.ctx.read_response(egui::Id::new(("tl_snapshot_row", snap.id.clone()))).expect("快照行").rect;
    h.click(row.center());
    let _ = h.settle(3);
    let cur_cap = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 1u8))).expect("当前稿胶囊").rect;
    h.click(cur_cap.center());
    let _ = h.settle(3);
    std::fs::remove_file(&file).unwrap();
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("当前文稿不存在，无法对比"), "当前稿读不到时应显示明确小字：\n{txt}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. 真实指针点击对比胶囊（含右缘热区）

#[test]
fn compare_capsules_accept_real_pointer_click_at_center_and_right_edge() {
    let dir = root("capsule-click");
    let file = dir.join("章.md");
    std::fs::write(&file, "磁盘版\n").unwrap();
    let _ = Project::create(&dir, "T01 胶囊点击").unwrap();
    let store = HistoryStore::new(&dir);
    let snap = store.create_file_snapshot("章.md", "磁盘版\n".as_bytes(), true, Some("手动".into())).unwrap().unwrap();
    let mut h = H::new(1280.0, 800.0, "");
    h.app.project = Some(Project::open(&dir).unwrap());
    {
        let d = h.app.doc_mut();
        d.path = Some(file.clone());
        d.title = "章.md".into();
        d.buffer = DocBuffer::from_text("UNSAVED_SENTINEL_XYZ\n".to_string());
        d.dirty = true;
        d.show_welcome = false;
        d.disk_hash = orditex_store::fnv1a64("磁盘版\n".as_bytes());
    }
    h.app.open_version_history();
    let _ = h.settle(10);

    // 真实点击快照行展开内联卡片。
    let row = h.ctx.read_response(egui::Id::new(("tl_snapshot_row", snap.id.clone()))).expect("快照行").rect;
    let _ = h.click_pointer(row.center());
    let out = h.settle(4);
    assert!(all_text(&out).contains("上一版本") && all_text(&out).contains("当前稿"));

    // 胶囊宽必须覆盖 kit 同字号实际绘制文字宽度（含圆点/间距）。
    let cap_font = FontId::new(orditex_gui::ui::kit::CAPSULE_FONT_PX, FontFamily::Proportional);
    let cur_text_w = h.ctx.fonts(|f| f.layout_no_wrap("当前稿".to_string(), cap_font.clone(), theme::ink()).size().x);
    let cur_rect = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 1u8))).expect("当前稿胶囊").rect;
    assert!(
        cur_rect.width() >= cur_text_w + orditex_gui::ui::kit::CAPSULE_DOT + orditex_gui::ui::kit::CAPSULE_DOT_GAP,
        "当前稿胶囊宽度 {} 应覆盖绘制文字宽度 {}",
        cur_rect.width(),
        cur_text_w
    );

    // 点中心切到当前稿：显示未保存句子新增差异。
    let _ = h.click_pointer(cur_rect.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("对比当前稿"), "点当前稿胶囊后应切换对比基准：\n{txt}");
    assert!(diff_text(&out).contains("UNSAVED_SENTINEL_XYZ"), "当前稿差异应包含未保存句子：\n{}", diff_text(&out));

    // 点上一版本胶囊靠右位置（right()-4）也能切回。
    let prev_rect = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 0u8))).expect("上一版本胶囊").rect;
    let _ = h.click_pointer(Pos2::new(prev_rect.right() - 4.0, prev_rect.center().y));
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(!txt.contains("对比当前稿"), "点上一版本右缘应切回上一版本：\n{txt}");
    assert!(!diff_text(&out).contains("UNSAVED_SENTINEL_XYZ"), "切回上一版本后差异区不应显示当前稿未保存内容：\n{}", diff_text(&out));

    // 再点当前稿胶囊靠右位置也能切入当前稿，随后点上一版本中心切回。
    let cur_rect = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 1u8))).expect("当前稿胶囊(再取)").rect;
    let _ = h.click_pointer(Pos2::new(cur_rect.right() - 4.0, cur_rect.center().y));
    let out = h.settle(4);
    assert!(diff_text(&out).contains("UNSAVED_SENTINEL_XYZ"), "点当前稿胶囊右缘也应切入当前稿并显示未保存差异");
    let prev_rect = h.ctx.read_response(egui::Id::new(("tl_compare_cap", 0u8))).expect("上一版本胶囊(再取)").rect;
    let _ = h.click_pointer(prev_rect.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(!txt.contains("对比当前稿") && !diff_text(&out).contains("UNSAVED_SENTINEL_XYZ"));
    let _ = std::fs::remove_dir_all(&dir);
}
