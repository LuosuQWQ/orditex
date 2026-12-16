//! 回归：从「编辑」菜单真点查找/替换，浮层必须保持打开（不能被打开它的那一下点击当成点外面关掉）。

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_gui::ui::titlebar::menu_items;

const DT: f64 = 1.0 / 60.0;

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().buffer = DocBuffer::from_text("hello world\nhello orditex\n".into());
        let mut h = Self { ctx, app, t: 0.0 };
        h.idle(); h.idle(); h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT; out
    }
    fn idle(&mut self) -> FullOutput { self.frame(vec![]) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn btn(&self, p: Pos2, pressed: bool) -> Event { Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }
    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![self.btn(p, true)]);
        let out = self.frame(vec![self.btn(p, false)]);
        self.settle(2); out
    }
}

fn click_edit_item(h: &mut H, label: &str) -> FullOutput {
    h.app.menu_open = Some(2);
    h.app.menu_opened_at = h.t;
    let _ = h.idle();
    let mr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("menu_area", 2usize)))).expect("编辑菜单应画出");
    let items = menu_items(&h.app, 2);
    let idx = items.iter().position(|(l, _, _, _)| *l == label).unwrap_or_else(|| panic!("编辑菜单没有 {label}"));
    let pitch = ((mr.height() - 8.0) / items.len() as f32).max(26.0);
    let p = Pos2::new(mr.left() + 40.0, mr.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    h.click_at(p)
}

fn painted(out: &FullOutput) -> String {
    fn walk(s: &egui::Shape, v: &mut Vec<String>) { match s { egui::Shape::Text(t) => v.push(t.galley.text().to_string()), egui::Shape::Vec(x) => for s in x { walk(s, v) }, _ => {} } }
    let mut v = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, &mut v); }
    v.join("\n")
}

#[test]
fn edit_menu_find_and_replace_open_and_stay_open() {
    let mut h = H::new();
    let out = click_edit_item(&mut h, "查找…");
    let _ = h.settle(3);
    assert!(h.app.find_open, "点编辑→查找后应保持打开，不能被同一次点击关掉");
    assert!(!h.app.find_replace_mode);
    assert!(h.app.menu_open.is_none());
    assert!(h.app.find_focus_pending == false, "下一帧应已请求输入框焦点");
    let txt = painted(&out);
    assert!(txt.contains("查找"), "应画出查找浮层：\n{txt}");
    // 输入查找词，真实命中应刷新
    h.app.find_query = "hello".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2);

    // 关掉后从菜单点替换
    h.app.find_open = false;
    h.app.pending_find_mode = None;
    let out = click_edit_item(&mut h, "替换…");
    let _ = h.settle(3);
    assert!(h.app.find_open && h.app.find_replace_mode, "点编辑→替换应保持打开并显示替换行");
    let txt = painted(&out);
    assert!(txt.contains("查找") && txt.contains("替换"), "应画出查找+替换两行：\n{txt}");
    assert_eq!(h.app.find_query, "", "从菜单新开时应清空旧查询");
}
