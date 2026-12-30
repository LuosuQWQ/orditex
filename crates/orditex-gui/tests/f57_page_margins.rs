//! 页边距：PageMargins 默认/清洗/持久化、ViewPrefs 分组隔离、视图菜单开关与分隔线、
//! compute_page_layout 几何、四边轮廓手柄拖拽（不动文本光标）、关闭无残留热区、WrapKey 像素宽与分片大文件路径。

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::config::{Config, PageMargins, ViewPrefs};
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_gui::ui::editor::{compute_page_layout, MarginEdge, PageLayout};
use orditex_gui::ui::titlebar::{menu_items, menu_separators_after, menu_toggle_state, MenuAction};

const DT: f64 = 1.0 / 60.0;

struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = OrditexApp::new_for_test();
        let mut h = Self { ctx, app, t: 0.0 };
        h.idle();
        h.idle();
        h
    }
    fn new_editing(text: &str) -> Self {
        let mut h = Self::new();
        {
            let d = h.app.doc_mut();
            d.show_welcome = false;
            d.title = "Margins.md".into();
            d.buffer = DocBuffer::from_text(text.to_string());
            d.cursor = text.len().min(3);
        }
        h.settle(3);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn button(&self, p: Pos2, pressed: bool) -> Event { Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }

    fn handle_point(&self, edge: MarginEdge) -> Pos2 {
        self.app.last_page_layout.handle_rects().into_iter().find(|(e, _)| *e == edge).map(|(_, r)| r.center()).expect("handle exists")
    }

    fn drag_handle(&mut self, edge: MarginEdge, delta: Vec2) {
        let start = self.handle_point(edge);
        let _ = self.frame(vec![Event::PointerMoved(start)]);
        let out_press = self.frame(vec![self.button(start, true)]);
        let _ = out_press;
        let steps = [0.35, 0.7, 1.0];
        for s in steps {
            let p = start + delta * s;
            let _ = self.frame(vec![Event::PointerMoved(p)]);
        }
        let end = start + delta;
        let _ = self.frame(vec![self.button(end, false)]);
        let _ = self.settle(2);
    }
}

#[test]
fn page_margins_defaults_sanitize_and_config_json_compat() {
    assert_eq!(PageMargins::default(), PageMargins { left: 88.0, right: 80.0, top: 36.0, bottom: 32.0 });
    let old_json = r#"{"zoom":1.2,"toolbar_open":true}"#;
    let c: Config = serde_json::from_str(old_json).unwrap();
    assert_eq!(c.page_margins, PageMargins::default(), "旧 config.json 缺 page_margins 落默认");
    let vj = r#"{"toolbar_open":false,"line_numbers":true,"render_mode":"","typewriter":false,"spell_on":true}"#;
    let vp: ViewPrefs = serde_json::from_str(vj).unwrap();
    assert!(!vp.margin_guides, "旧 ViewPrefs 缺 margin_guides 默认 false");

    let dirty = PageMargins { left: f32::NAN, right: -25.0, top: f32::INFINITY, bottom: 99999.0 };
    let clean = dirty.sanitized_values();
    assert_eq!(clean.left, 88.0);
    assert_eq!(clean.right, 0.0);
    assert_eq!(clean.top, 36.0);
    assert_eq!(clean.bottom, 600.0);

    let extreme = PageMargins { left: 500.0, right: 500.0, top: 500.0, bottom: 500.0 }.clamped_for_pane(1000.0, 800.0);
    assert!(extreme.left + extreme.right <= 840.01 && extreme.left <= 420.01 && extreme.right <= 420.01, "左右夹紧后仍保住正文宽：{extreme:?}");
    assert!(1000.0 - extreme.left - extreme.right >= 159.99);
    assert!(extreme.top + extreme.bottom <= 680.01 && 800.0 - extreme.top - extreme.bottom >= 119.99);

    let mut cfg = Config { page_margins: dirty, ..Config::default() };
    cfg.sanitize();
    assert!(cfg.page_margins.left.is_finite() && cfg.page_margins.bottom <= 600.0);
    let ser = serde_json::to_string(&cfg).unwrap();
    let round: Config = serde_json::from_str(&ser).unwrap();
    assert_eq!(round.page_margins, cfg.page_margins, "序列化 round-trip 不丢精度");

    let tiny = PageMargins::default().clamped_for_pane(200.0, 150.0);
    assert!(tiny.left + tiny.right < 200.0 && tiny.top + tiny.bottom < 150.0, "极端窄小窗也绝不把正文夹没");
}

#[test]
fn margin_guides_view_pref_isolated_between_file_and_project_groups() {
    let mut c = Config::default();
    let mut vf = ViewPrefs::default(); vf.margin_guides = true;
    let mut vp = ViewPrefs::default(); vp.margin_guides = false; vp.toolbar_open = false;
    c.store_view_prefs(false, vf);
    c.store_view_prefs(true, vp);
    assert!(c.effective_view_prefs(false).margin_guides);
    assert!(!c.effective_view_prefs(true).margin_guides);

    let mut h = H::new();
    assert!(!h.app.margin_guides);
    h.app.toggle_margin_guides_view();
    assert!(h.app.margin_guides && h.app.config.effective_view_prefs(false).margin_guides);
    h.app.toggle_margin_guides_view();
    assert!(!h.app.margin_guides);
}

#[test]
fn view_menu_margin_guides_labels_toggle_and_separators_en_zh() {
    let mut h = H::new();
    let items = menu_items(&h.app, 3);
    assert!(menu_items(&h.app, 3).iter().any(|(_, _, _, a)| *a == MenuAction::ToggleMarginGuides));
    let item_pos = items.iter().position(|(_, _, _, a)| *a == MenuAction::ToggleMarginGuides).unwrap();
    assert_eq!(items[item_pos].0, "页边轮廓");
    assert_eq!(menu_toggle_state(&h.app, MenuAction::ToggleMarginGuides), Some(false));
    h.app.toggle_margin_guides_view();
    assert_eq!(menu_toggle_state(&h.app, MenuAction::ToggleMarginGuides), Some(true));

    let seps = menu_separators_after(&h.app, 3);
    assert_eq!(seps, vec![4, 6, 8, 9], "分隔线分组下标与 11 项菜单匹配");
    assert!(seps.iter().all(|i| *i < items.len() - 1));

    h.app.lang = Lang::En;
    let en_items = menu_items(&h.app, 3);
    assert!(en_items.iter().any(|(l, _, _, a)| *l == "Margin guides" && *a == MenuAction::ToggleMarginGuides));
    assert!(en_items.iter().any(|(l, _, _, a)| *l == "Reset margins" && *a == MenuAction::ResetMargins));

    h.app.page_margins.left = 160.0;
    h.app.reset_page_margins();
    assert_eq!(h.app.page_margins, PageMargins::default());
    assert_eq!(h.app.config.page_margins, PageMargins::default());
}

#[test]
fn compute_page_layout_pure_geometry_defaults_and_extremes() {
    let rect = Rect::from_min_max(Pos2::new(240.0, 80.0), Pos2::new(1280.0, 780.0));
    let p = compute_page_layout(rect, PageMargins::default(), true, 7.5);
    assert!((p.text_x - (rect.left() + 88.0)).abs() < 0.01);
    assert!((p.page_box.top() - (rect.top() + 36.0)).abs() < 0.01);
    assert!((p.text_right - (rect.right() - 80.0)).abs() < 0.01);
    assert!((p.page_box.bottom() - (rect.bottom() - 32.0)).abs() < 0.01);
    assert!(p.gutter_right < p.text_x && p.gutter_right > rect.left());
    assert!(p.avail_w <= p.text_right - p.text_x + 0.01);
    for (_, hr) in p.handle_rects() {
        assert!(hr.right() <= rect.right() - 16.0 + 0.01 || !hr.intersects(Rect::from_min_max(Pos2::new(rect.right() - 16.0, rect.top()), rect.max)), "手柄热区不侵入滚动条 16px 带：{hr:?}");
    }

    let big = compute_page_layout(rect, PageMargins { left: 4000.0, right: 4000.0, top: 3000.0, bottom: 3000.0 }, false, 7.5);
    assert!(big.text_right > big.text_x && big.page_box.bottom() > big.page_box.top());
    assert!(big.text_x - rect.left() <= rect.width() * 0.42 + 0.01);
}

#[test]
fn margin_guide_handles_drag_each_edge_independently_without_moving_cursor() {
    let text = (0..60).map(|i| format!("第 {i} 行：这是一个用来测试页边轮廓拖拽的中文段落。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.margin_guides = true;
    let _ = h.settle(3);
    assert!(h.app.margin_guides_drawn && h.app.last_margin_hit_rects.len() == 4);

    // 悬停左轮廓线时给 ResizeHorizontal 光标。
    let lp = h.handle_point(MarginEdge::Left);
    let hover_out = h.frame(vec![Event::PointerMoved(lp)]);
    assert_eq!(hover_out.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal, "悬停轮廓手柄显示横向缩放光标");
    assert_eq!(h.app.margin_hover_edge, Some(MarginEdge::Left));

    let cursor_before = h.app.doc().cursor;
    let m0 = h.app.page_margins;
    h.drag_handle(MarginEdge::Left, Vec2::new(26.0, 0.0));
    assert!((h.app.page_margins.left - (m0.left + 26.0)).abs() < 0.05, "左轮廓向右拖 26 → left +26：{:?} vs {m0:?}", h.app.page_margins);
    assert_eq!(h.app.page_margins.right, m0.right);
    assert_eq!(h.app.page_margins.top, m0.top);
    assert_eq!(h.app.page_margins.bottom, m0.bottom);
    assert_eq!(h.app.doc().cursor, cursor_before, "拖轮廓不移动文本光标");
    assert!(h.app.margin_drag.is_none() && h.app.margin_drag_origin.is_none(), "松手后 margin_drag 清理");
    assert_eq!(h.app.config.page_margins, h.app.page_margins);

    let m1 = h.app.page_margins;
    h.drag_handle(MarginEdge::Right, Vec2::new(-34.0, 0.0));
    assert!((h.app.page_margins.right - (m1.right + 34.0)).abs() < 0.05, "右轮廓向左拖 34 → right +34（dx=-34）");
    assert_eq!(h.app.page_margins.left, m1.left);
    assert_eq!(h.app.doc().cursor, cursor_before);

    let m2 = h.app.page_margins;
    h.drag_handle(MarginEdge::Top, Vec2::new(0.0, 18.0));
    assert!((h.app.page_margins.top - (m2.top + 18.0)).abs() < 0.05, "上轮廓向下拖 18 → top +18");
    assert_eq!(h.app.page_margins.bottom, m2.bottom);
    assert_eq!(h.app.doc().cursor, cursor_before);

    let m3 = h.app.page_margins;
    h.drag_handle(MarginEdge::Bottom, Vec2::new(0.0, -22.0));
    assert!((h.app.page_margins.bottom - (m3.bottom + 22.0)).abs() < 0.05, "下轮廓向上拖 22 → bottom +22");
    assert_eq!(h.app.page_margins.top, m3.top);
    assert_eq!(h.app.doc().cursor, cursor_before);

    // 关闭开关：手柄热区清空、轮廓不画。
    h.app.margin_guides = false;
    let _ = h.idle();
    assert!(!h.app.margin_guides_drawn && h.app.last_margin_hit_rects.is_empty());
}

#[test]
fn narrow_horizontal_drag_updates_avail_w_and_keeps_text_inside_column() {
    let line = "汉字排版宽度测试".repeat(40);
    let mut h = H::new_editing(&format!("{line}\n\n{line}"));
    h.app.wrap = true;
    h.app.margin_guides = true;
    let _ = h.settle(3);
    let avail0 = h.app.last_page_layout.avail_w;
    // 连续小步向左拖右轮廓（每次只动 3px，cols 常保持不变），验证右轮廓与正文可用宽每步精确跟随、裁剪带右缘同步收窄。
    let rp = h.handle_point(MarginEdge::Right);
    let _ = h.frame(vec![Event::PointerMoved(rp)]);
    let _ = h.frame(vec![h.button(rp, true)]);
    let mut last_right = h.app.last_page_layout.text_right;
    for step in 1..=8 {
        let p = rp + Vec2::new(-3.0 * step as f32, 0.0);
        let out = h.frame(vec![Event::PointerMoved(p)]);
        let cur_right = h.app.last_page_layout.text_right;
        assert!(cur_right < last_right - 2.9, "每一步 text_right 都跟随右轮廓变化：{cur_right} vs {last_right}");
        last_right = cur_right;
        // 正文 galley 的裁剪带右缘必须收在新 text_right（不会把超宽 galley 画进右边距）。
        let body_clips_ok = out.shapes.iter().any(|cs| {
            let b = &cs.shape;
            matches!(b, egui::Shape::Text(t) if t.galley.text().contains('汉') && (cs.clip_rect.right() - cur_right).abs() < 0.5)
        });
        assert!(body_clips_ok, "正文文本裁剪右缘等于 text_right={cur_right}");
    }
    let _ = h.frame(vec![h.button(rp + Vec2::new(-24.0, 0.0), false)]);
    assert!((avail0 - h.app.last_page_layout.avail_w - 24.0).abs() < 0.05, "右轮廓外移 24px 后正文可用宽减少 24pt");
    let src = include_str!("../src/ui/editor.rs");
    let wk = &src[src.find("struct WrapKey").unwrap()..src.find("fn content_hash").unwrap()];
    assert!(wk.contains("wrap_w_milli"), "WrapKey 含精确像素宽字段，防止 cols 不变时缓存不失效");
}

#[test]
fn chunked_large_document_uses_page_margins_and_margin_handles() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("f57-chunked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("huge.md");
    let mut body = String::with_capacity(6 * 1024 * 1024 + 64);
    for i in 0..120_000 { body.push_str(&format!("第 {i} 行长文本\n")); }
    if body.len() < 6 * 1024 * 1024 { body.push_str(&"字".repeat(6 * 1024 * 1024 - body.len() + 1024)); }
    std::fs::write(&file, &body).unwrap();

    let mut h = H::new();
    h.app.docs.clear();
    let doc = orditex_gui::app::Document::from_path(file.clone()).expect("open chunked");
    assert!(doc.buffer.is_chunked(), "夹具必须走分片大文件路径");
    h.app.docs.push(doc);
    h.app.active = 0;
    h.app.doc_mut().show_welcome = false;
    h.app.margin_guides = true;
    let _ = h.settle(4);

    let expected_x = h.app.last_editor_rect.left() + h.app.page_margins.left;
    assert!((h.app.last_page_layout.text_x - expected_x).abs() < 0.05, "draw_large text_x 与版心左缘一致");
    assert!(h.app.margin_guides_drawn && h.app.last_margin_hit_rects.len() == 4, "draw_large 也画轮廓手柄");

    let l0 = h.app.page_margins.left;
    h.drag_handle(MarginEdge::Left, Vec2::new(20.0, 0.0));
    assert!((h.app.page_margins.left - (l0 + 20.0)).abs() < 0.05, "分片大文件路径同样可拖左轮廓");
    let _ = std::fs::remove_dir_all(&dir);
}
