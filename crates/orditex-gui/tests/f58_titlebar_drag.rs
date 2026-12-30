//! 标题栏跨段拖动连续性、左/右两段各自双击最大化与拖动、detached 标题栏自身视口最大化/移动。

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.lang = Lang::Zh;
        let mut h = Self { ctx, app, t: 0.0 };
        h.idle();
        h
    }
    fn new_editing_project() -> Self {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("f58-proj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "正文\n").unwrap();
        let p = orditex_store::Project::create(&dir, "TitlebarProj").unwrap();
        let mut h = Self::new();
        h.app.project = Some(p);
        {
            let d = h.app.doc_mut();
            d.show_welcome = false;
            d.path = Some(dir.join("a.md"));
            d.buffer = DocBuffer::from_text("# 正文\n\n内容".into());
        }
        h.settle(5);
        h
    }
    fn raw(&self, events: Vec<Event>) -> RawInput {
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() }
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = self.raw(events);
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn button(&self, p: Pos2, pressed: bool) -> Event { Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }
    fn click_at(&mut self, p: Pos2) -> Vec<ViewportCommand> {
        let mut cmds = Vec::new();
        for evs in [vec![Event::PointerMoved(p)], vec![self.button(p, true)], vec![self.button(p, false)]] {
            cmds.extend(self.frame(evs).viewport_output.values().flat_map(|v| v.commands.clone()));
        }
        cmds
    }
    fn has_start(out: &FullOutput) -> bool {
        out.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, ViewportCommand::StartDrag)))
    }
}

#[test]
fn split_titlebar_left_and_right_regions_both_double_click_and_drag() {
    let mut h = H::new_editing_project();
    let left_rect = h.ctx.read_response(egui::Id::new("titlebar_drag")).expect("left drag region exists").rect;
    let right_rect = h.ctx.read_response(egui::Id::new("titlebar_drag_right")).expect("right drag region exists when project open").rect;
    assert!(left_rect.width() > 20.0 && right_rect.width() > 20.0, "左右两段拖动区均存在：{left_rect:?} {right_rect:?}");

    for (seg_name, r) in [("left", left_rect), ("right", right_rect)] {
        let p = r.center();
        // 原地单击：不移动、不最大化。
        let _ = h.frame(vec![Event::PointerMoved(p)]);
        let _ = h.frame(vec![h.button(p, true)]);
        let up = h.frame(vec![h.button(p, false)]);
        assert!(!H::has_start(&up) && h.app.titlebar_press_origin.is_none(), "{seg_name} 单击不触发 StartDrag");
        h.settle(40);

        // 双击：最大化 true，0 StartDrag；间隔后双击还原 false。
        let mut c1 = Vec::new();
        c1.extend(h.click_at(p)); c1.extend(h.click_at(p));
        assert!(h.app.maximized && c1.iter().any(|c| matches!(c, ViewportCommand::Maximized(true))) && !c1.iter().any(|c| matches!(c, ViewportCommand::StartDrag)), "{seg_name} 双击最大化：{c1:?}");
        h.settle(80);
        let mut c2 = Vec::new();
        c2.extend(h.click_at(p)); c2.extend(h.click_at(p));
        assert!(!h.app.maximized && c2.iter().any(|c| matches!(c, ViewportCommand::Maximized(false))) && !c2.iter().any(|c| matches!(c, ViewportCommand::StartDrag)), "{seg_name} 再双击还原");
        h.settle(80);
    }

    // 从左段按下拖进右段（跨过中间分段控件）：共享 app 状态保证只发一次 StartDrag。
    let start = Pos2::new(left_rect.right() - 10.0, left_rect.center().y);
    let end = Pos2::new(right_rect.left() + 20.0, right_rect.center().y);
    let _ = h.frame(vec![Event::PointerMoved(start)]);
    let _ = h.frame(vec![h.button(start, true)]);
    let mut n_start = 0;
    for k in 1..=6 {
        let p = start + (end - start) * (k as f32 / 6.0);
        let out = h.frame(vec![Event::PointerMoved(p)]);
        if H::has_start(&out) { n_start += 1; }
    }
    let _ = h.frame(vec![h.button(end, false)]);
    assert_eq!(n_start, 1, "跨左/右两段（越过托盘）的拖动只发一次 StartDrag");

    // 从右段按下向左越过托盘同样只发一次。
    h.settle(40);
    let _ = h.frame(vec![Event::PointerMoved(end)]);
    let _ = h.frame(vec![h.button(end, true)]);
    let mut n_back = 0;
    for k in 1..=6 {
        let p = end + (start - end) * (k as f32 / 6.0);
        let out = h.frame(vec![Event::PointerMoved(p)]);
        if H::has_start(&out) { n_back += 1; }
    }
    let _ = h.frame(vec![h.button(start, false)]);
    assert_eq!(n_back, 1, "跨段反向拖动同样只发一次 StartDrag");
    assert!(h.app.titlebar_press_origin.is_none());
}

#[test]
fn detached_titlebar_double_click_and_drag_target_current_viewport_ctx() {
    let mut h = H::new();
    {
        let d = h.app.doc_mut();
        d.show_welcome = false;
        d.title = "Child.md".into();
        d.buffer = DocBuffer::from_text("child body".into());
    }
    let p = Pos2::new(640.0, 18.0);
    let draw_only = |app: &mut OrditexApp, ctx: &egui::Context| orditex_gui::ui::titlebar::draw(ctx, app, true);

    // 第一组双击：普通 → 最大化当前视口
    for evs in [vec![Event::PointerMoved(p)], vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]] {
        let raw = h.raw(evs);
        let _ = h.ctx.run(raw, |c| draw_only(&mut h.app, c));
        h.t += DT;
    }
    h.settle(80);
    let mut cmds = Vec::new();
    for _ in 0..2 {
        for evs in [vec![Event::PointerMoved(p)], vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]] {
            let raw = h.raw(evs);
            let out = h.ctx.run(raw, |c| draw_only(&mut h.app, c));
            h.t += DT;
            cmds.extend(out.viewport_output.get(&h.ctx.viewport_id()).into_iter().flat_map(|v| v.commands.clone()));
        }
    }
    assert!(h.app.maximized && cmds.iter().any(|c| matches!(c, ViewportCommand::Maximized(true))) && !cmds.iter().any(|c| matches!(c, ViewportCommand::StartDrag)), "detached 双击最大化当前视口且零 StartDrag");

    // 拖动：超阈值发一次 StartDrag，无 Maximized 命令
    h.app.maximized = false;
    let _ = h.ctx.run(h.raw(vec![Event::PointerMoved(p)]), |c| draw_only(&mut h.app, c));
    h.t += DT;
    let _ = h.ctx.run(h.raw(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]), |c| draw_only(&mut h.app, c));
    h.t += DT;
    let mv = h.ctx.run(h.raw(vec![Event::PointerMoved(p + Vec2::new(24.0, 0.0))]), |c| draw_only(&mut h.app, c));
    h.t += DT;
    assert!(H::has_start(&mv) && !mv.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, ViewportCommand::Maximized(_)))), "detached 拖动只发 StartDrag");
}
