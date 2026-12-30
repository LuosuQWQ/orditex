//! 页边距：PageMargins 默认/清洗/持久化、ViewPrefs 分组隔离、视图菜单开关与分隔线、
//! compute_page_layout 几何、四边轮廓手柄拖拽（不动文本光标）、关闭无残留热区、WrapKey 像素宽与分片大文件路径。

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::config::{Config, PageMargins, ViewPrefs};
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_gui::ui::editor::{compute_page_layout, MarginEdge};
use orditex_gui::ui::titlebar::{menu_items, menu_separators_after, menu_toggle_state, MenuAction};

const DT: f64 = 1.0 / 60.0;

struct H { ctx: egui::Context, app: OrditexApp, t: f64, w: f32, h: f32 }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = OrditexApp::new_for_test();
        let mut h = Self { ctx, app, t: 0.0, w: 1280.0, h: 800.0 };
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
        let (w, h) = (self.w, self.h);
        self.frame_sized(w, h, events)
    }
    fn frame_sized(&mut self, w: f32, h: f32, events: Vec<Event>) -> FullOutput {
        self.w = w;
        self.h = h;
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn settle_sized(&mut self, w: f32, h: f32, n: usize) -> FullOutput {
        let mut out = self.frame_sized(w, h, Vec::new());
        for _ in 1..n { out = self.frame_sized(w, h, Vec::new()); }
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
    // 默认参数：水平自动居中（min 30pt 侧留白），上边距响应式（小窗 0pt / 大窗 35pt，`top` 基线 35），下边距 100pt。
    assert_eq!(PageMargins::default(), PageMargins { left: 30.0, right: 30.0, top: 35.0, bottom: 100.0, auto_x: true, auto_top: true });
    let old_json = r#"{"zoom":1.2,"toolbar_open":true}"#;
    let c: Config = serde_json::from_str(old_json).unwrap();
    assert_eq!(c.page_margins, PageMargins::default(), "旧 config.json 缺 page_margins 落默认");
    assert!(c.page_margins.auto_x, "全新默认开启 Typora 自动居中");
    // 旧版显式存过四边数值但还没有 auto_x 字段的 config：保留固定数值、不自动改居中（例如用户自己设的 top=0）。
    let legacy_m: PageMargins = serde_json::from_str(r#"{"left":50.0,"right":50.0,"top":0.0,"bottom":32.0}"#).unwrap();
    assert!(!legacy_m.auto_x, "显式旧四边数值缺 auto_x 字段时落 false，保留用户手调值");
    assert!(!legacy_m.auto_top, "显式旧四边数值缺 auto_top 字段时落 false，保留用户手调的上边距");
    assert_eq!(legacy_m.top, 0.0);
    assert_eq!(legacy_m.fitted_for_pane(1280.0, 766.0).top, 0.0, "旧手调上边距 0 在大窗也保持 0，不被新默认 35 覆盖");
    // v0.2.2 自动居中配置（auto_x=true、旧默认 top=44）从未手调过上边距：迁移为新响应式默认（小窗 0 / 大窗 35）。
    let v022_auto: PageMargins = serde_json::from_str(r#"{"left":30.0,"right":30.0,"top":44.0,"bottom":100.0,"auto_x":true}"#).unwrap();
    assert!(v022_auto.auto_top, "旧自动居中默认配置迁移为 auto_top=true");
    assert_eq!(v022_auto.fitted_for_pane(720.0, 766.0).top, 0.0, "旧自动默认配置在小窗落 0");
    assert_eq!(v022_auto.fitted_for_pane(1280.0, 766.0).top, 35.0, "旧自动默认配置在大窗落 35");
    // v0.2.2 自动居中下手拖过的上边距（非 44）：保留固定值，不被响应式默认覆盖。
    let v022_manual_top: PageMargins = serde_json::from_str(r#"{"left":30.0,"right":30.0,"top":80.0,"bottom":100.0,"auto_x":true}"#).unwrap();
    assert!(!v022_manual_top.auto_top, "旧自动居中下手调过的 top 保持固定");
    assert_eq!(v022_manual_top.fitted_for_pane(720.0, 766.0).top, 80.0);
    assert_eq!(v022_manual_top.fitted_for_pane(1280.0, 766.0).top, 80.0);
    // 显式存了 auto_top 的配置按字段值走：false 固定、true 响应式。
    let fixed_top: PageMargins = serde_json::from_str(r#"{"left":30.0,"right":30.0,"top":60.0,"bottom":100.0,"auto_x":true,"auto_top":false}"#).unwrap();
    assert!(!fixed_top.auto_top && fixed_top.top == 60.0);
    assert_eq!(fixed_top.fitted_for_pane(720.0, 766.0).top, 60.0);
    assert_eq!(fixed_top.fitted_for_pane(2560.0, 1440.0).top, 60.0);
    let vj = r#"{"toolbar_open":false,"line_numbers":true,"render_mode":"","typewriter":false,"spell_on":true}"#;
    let vp: ViewPrefs = serde_json::from_str(vj).unwrap();
    assert!(!vp.margin_guides, "旧 ViewPrefs 缺 margin_guides 默认 false");

    let dirty = PageMargins { left: f32::NAN, right: -25.0, top: f32::INFINITY, bottom: 99999.0, auto_x: false, auto_top: false };
    let clean = dirty.sanitized_values();
    assert_eq!(clean.left, 30.0);
    assert_eq!(clean.right, 0.0);
    assert_eq!(clean.top, 35.0);
    assert_eq!(clean.bottom, 1200.0);
    assert!(!clean.auto_top, "清洗保留 auto_top 开关");

    let extreme = PageMargins { left: 500.0, right: 500.0, top: 500.0, bottom: 500.0, auto_x: false, auto_top: false }.clamped_for_pane(1000.0, 800.0);
    assert!(extreme.left + extreme.right <= 840.01 && extreme.left <= 420.01 && extreme.right <= 420.01, "左右夹紧后仍保住正文宽：{extreme:?}");
    assert!(1000.0 - extreme.left - extreme.right >= 159.99);
    assert!(extreme.top + extreme.bottom <= 680.01 && 800.0 - extreme.top - extreme.bottom >= 119.99);
    assert!(extreme.left >= 29.9 && extreme.right >= 29.9, "被动挤压后仍保留最低左右边距 ≥30：{extreme:?}");
    assert!(extreme.top >= 19.9 && extreme.bottom >= 19.9, "被动挤压后仍保留最低上下边距 ≥20：{extreme:?}");

    let mut cfg = Config { page_margins: dirty, ..Config::default() };
    cfg.sanitize();
    assert!(cfg.page_margins.left.is_finite() && cfg.page_margins.bottom <= 1200.0);
    let ser = serde_json::to_string(&cfg).unwrap();
    assert!(ser.contains("\"auto_top\":false"), "新字段 auto_top 随配置持久化：{ser}");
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
    // H::new 此时还没画过编辑区（default app 尚未取到窗格尺寸）：给一个明确的大窗编辑区验证大窗档重置。
    h.app.last_editor_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));
    let pane = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    let want = PageMargins::default().fitted_for_pane(pane[0], pane[1]);
    assert_eq!((want.top, want.left, want.right, want.bottom), (35.0, 240.0, 240.0, 100.0), "1280 编辑区的大窗档默认");
    h.app.reset_page_margins();
    assert_eq!(h.app.page_margins, want, "重置立即按当前编辑区尺寸取该档默认值");
    assert_eq!(h.app.config.page_margins, want, "写入配置的也是当前档默认（不是一律大窗默认）");
    assert!(want.auto_x && want.auto_top, "重置后恢复自动居中与响应式上边距");
    assert_eq!(want.top, if pane[0] >= 1200.0 { 35.0 } else { 0.0 }, "窗口档位决定重置后的上边距");
}

#[test]
fn compute_page_layout_pure_geometry_defaults_and_extremes() {
    let rect = Rect::from_min_max(Pos2::new(240.0, 80.0), Pos2::new(1280.0, 780.0));
    let explicit = PageMargins { left: 88.0, right: 80.0, top: 36.0, bottom: 32.0, auto_x: false, auto_top: false };
    let p = compute_page_layout(rect, explicit, true, 7.5);
    assert!((p.text_x - (rect.left() + 88.0)).abs() < 0.01);
    assert!((p.page_box.top() - (rect.top() + 36.0)).abs() < 0.01);
    assert!((p.text_right - (rect.right() - 80.0)).abs() < 0.01);
    assert!((p.page_box.bottom() - (rect.bottom() - 32.0)).abs() < 0.01);
    assert_eq!(p.margins, explicit);
    assert!(p.gutter_right < p.text_x && p.gutter_right > rect.left());
    assert!(p.avail_w <= p.text_right - p.text_x + 0.01);
    for (_, hr) in p.handle_rects() {
        assert!(hr.right() <= rect.right() - 16.0 + 0.01 || !hr.intersects(Rect::from_min_max(Pos2::new(rect.right() - 16.0, rect.top()), rect.max)), "手柄热区不侵入滚动条 16px 带：{hr:?}");
    }

    let big = compute_page_layout(rect, PageMargins { left: 4000.0, right: 4000.0, top: 3000.0, bottom: 3000.0, auto_x: false, auto_top: false }, false, 7.5);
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
    assert!(m0.auto_top && h.app.config.page_margins.auto_top, "默认上边距为响应式（大窗 35）");
    h.drag_handle(MarginEdge::Left, Vec2::new(26.0, 0.0));
    assert!((h.app.page_margins.left - (m0.left + 26.0)).abs() < 0.05, "左轮廓向右拖 26 → left +26：{:?} vs {m0:?}", h.app.page_margins);
    assert_eq!(h.app.page_margins.right, m0.right);
    assert_eq!(h.app.page_margins.top, m0.top);
    assert_eq!(h.app.page_margins.bottom, m0.bottom);
    assert!(h.app.page_margins.auto_top && h.app.config.page_margins.auto_top, "拖左轮廓不冻结上边距");
    assert_eq!(h.app.doc().cursor, cursor_before, "拖轮廓不移动文本光标");
    assert!(h.app.margin_drag.is_none() && h.app.margin_drag_origin.is_none(), "松手后 margin_drag 清理");
    assert_eq!(h.app.config.page_margins, h.app.page_margins);

    let m1 = h.app.page_margins;
    h.drag_handle(MarginEdge::Right, Vec2::new(-34.0, 0.0));
    assert!((h.app.page_margins.right - (m1.right + 34.0)).abs() < 0.05, "右轮廓向左拖 34 → right +34（dx=-34）");
    assert_eq!(h.app.page_margins.left, m1.left);
    assert!(h.app.page_margins.auto_top && h.app.config.page_margins.auto_top, "拖右轮廓不冻结上边距");
    assert_eq!(h.app.doc().cursor, cursor_before);

    let m2 = h.app.page_margins;
    h.drag_handle(MarginEdge::Top, Vec2::new(0.0, 18.0));
    assert!((h.app.page_margins.top - (m2.top + 18.0)).abs() < 0.05, "上轮廓向下拖 18 → top +18");
    assert_eq!(h.app.page_margins.bottom, m2.bottom);
    assert!(!h.app.page_margins.auto_top && !h.app.config.page_margins.auto_top, "拖上轮廓后切为固定手调上边距");
    assert_eq!(h.app.config.page_margins, h.app.page_margins, "松手即持久化固定上边距");
    assert_eq!(h.app.doc().cursor, cursor_before);

    let m3 = h.app.page_margins;
    h.drag_handle(MarginEdge::Bottom, Vec2::new(0.0, -22.0));
    assert!((h.app.page_margins.bottom - (m3.bottom + 22.0)).abs() < 0.05, "下轮廓向上拖 22 → bottom +22");
    assert_eq!(h.app.page_margins.top, m3.top);
    assert!(!h.app.config.page_margins.auto_top, "拖下轮廓不把已固定的上边距改回响应式");
    assert_eq!(h.app.config.page_margins, h.app.page_margins);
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

#[test]
fn typora_auto_defaults_match_measured_reference_geometry() {
    // 对照本机 Typora 1.14（GitHub 默认主题）实测像素推导出的水平版心几何；上边距按新版默认随编辑区宽度取 0 / 35：
    // pane_w=1252（1280 窗）→ 左 226 / 右 226 / 正文 800；pane_w=692（720 窗）→ 30 / 30 / 正文 632；
    // pane_w=452（480 窗）→ 30 / 30 / 正文 392；pane_w=2548（2560 最大化 ≥1800 断点）→ 左 704 / 正文 1140。
    let cfg = PageMargins::default();
    for (pw, want_side, want_top) in [(1252.0_f32, 226.0_f32, 35.0_f32), (692.0, 30.0, 0.0), (452.0, 30.0, 0.0), (2548.0, 704.0, 35.0)] {
        let m = cfg.fitted_for_pane(pw, 766.0);
        assert!((m.left - want_side).abs() < 0.01 && (m.right - want_side).abs() < 0.01, "pw={pw} side margin {:?} vs {want_side}", m.left);
        assert!((m.top - want_top).abs() < 0.01, "pw={pw} 自动上边距应为 {want_top}：{:?}", m);
        assert!((m.bottom - 100.0).abs() < 0.01, "下边距默认 100：{:?}", m);
        let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(pw, 766.0));
        let pl = compute_page_layout(rect, m, true, 7.5);
        assert!(((pl.text_right - pl.text_x) - (pw - 2.0 * want_side)).abs() < 0.05, "pw={pw} text width mismatch");
        assert_eq!(m.fitted_for_pane(pw, 766.0), m, "auto fit idempotent at pw={pw}");
    }
    // ≥1400px 中间断点（1024 - 60 = 964 正文目标宽）
    let mid = cfg.fitted_for_pane(1500.0, 900.0);
    assert!((mid.left - (1500.0 - 964.0) * 0.5).abs() < 0.01, "1400..1800 breakpoint target 964: {mid:?}");
    assert_eq!(mid.top, 35.0, "1500pt 宽窗自动上边距 35");
}

#[test]
fn manual_margins_squeeze_only_when_space_short_and_restore_in_fullscreen() {
    let cfg = PageMargins { left: 350.0, right: 350.0, top: 200.0, bottom: 150.0, auto_x: false, auto_top: false };
    let big = cfg.fitted_for_pane(2400.0, 1300.0);
    assert!(big.pos_eq(&cfg) && !big.auto_x, "空间充足时固定 px 设定原样保留、不按比例放大：{big:?}");

    let small = cfg.fitted_for_pane(700.0, 766.0);
    assert!(small.left < 349.0 && small.right < 349.0, "小窗空间不足时边距向内挤压：{small:?}");
    assert!(small.left >= 29.9 && small.right >= 29.9, "挤压后仍保留左右最低边距 ≥30pt：{small:?}");
    assert!((small.left - small.right).abs() < 0.5, "对称设定挤压后仍保持对称，不左先占满右被挤死：{small:?}");
    assert!((700.0 - small.left - small.right) >= 419.9, "内部文字页面宽度优先保住 ≥420pt（不被压成 160pt 细条）：{small:?}");
    assert!((small.top - 200.0).abs() < 0.01 && (small.bottom - 150.0).abs() < 0.01, "纵向空间充足时上下边距保持设定不动：{small:?}");
    assert_eq!(small.fitted_for_pane(700.0, 766.0), small, "手动 fit 幂等");

    // 回到全屏：原设定完整恢复
    let back = cfg.fitted_for_pane(2400.0, 1300.0);
    assert_eq!(back, big, "回到全屏/大窗恢复用户原设定值");

    // 用户明确设为 0 的边在挤压时保持 0，不被地板强行抬高
    let zero_top = PageMargins { left: 400.0, right: 400.0, top: 0.0, bottom: 500.0, auto_x: false, auto_top: false }.fitted_for_pane(500.0, 360.0);
    assert_eq!(zero_top.top, 0.0, "用户显式设 0 的上边距在被动挤压中保持 0：{zero_top:?}");
}

#[test]
fn fullscreen_to_small_window_live_resize_preserves_body_and_restores() {
    let text = (0..80).map(|i| format!("第 {i} 行：写作页面应当在小窗口里保留足够宽的正文版心，而不是被页边距挤成窄条。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.margin_guides = true;
    h.app.sidebar_open = false; // 真实纵向小窗默认收起侧栏
    h.app.config.page_margins = PageMargins { left: 350.0, right: 350.0, top: 150.0, bottom: 120.0, auto_x: false, auto_top: false };
    h.app.margin_pane_size = None;
    let _ = h.settle_sized(2560.0, 1440.0, 4);
    assert!((h.app.last_page_layout.margins.left - 350.0).abs() < 0.05, "全屏下设定 350 原样显示：{:?}", h.app.last_page_layout.margins);

    // 切回小窗（720×900）：实际显示的边距向内挤压，正文宽保住；config 里的设定值不被小窗挤压覆盖。
    let _ = h.settle_sized(720.0, 900.0, 4);
    let pw = h.app.last_editor_rect.width();
    let m_small = h.app.last_page_layout.margins;
    let body_w = h.app.last_page_layout.text_right - h.app.last_page_layout.text_x;
    assert!(m_small.left < 349.0 && m_small.right < 349.0, "小窗显示边距向内挤压：{m_small:?} (pane_w={pw})");
    assert!(m_small.left >= 29.0 && m_small.right >= 29.0, "小窗仍保留左右边距 ≥30pt：{m_small:?}");
    let want_min_body = 420.0_f32.min(pw * 0.6);
    assert!(body_w >= want_min_body - 1.0 && body_w >= 400.0, "小窗正文版心宽 {body_w:.1} 保住保障下限 {want_min_body}（不被压成 160pt 细条，pane_w={pw}）");
    assert_eq!(h.app.config.page_margins.left, 350.0, "被动挤压绝不改写 config.page_margins 持久化设定");
    assert!(!h.app.config.page_margins.auto_x);
    assert!((h.app.page_margins.left - m_small.left).abs() < 0.01, "运行时 page_margins 与实际显示边距一致");

    // 回到全屏：自动恢复 350/350 原设定
    let _ = h.settle_sized(2560.0, 1440.0, 4);
    assert!((h.app.last_page_layout.margins.left - 350.0).abs() < 0.05 && (h.app.last_page_layout.margins.right - 350.0).abs() < 0.05, "回全屏恢复原设定 350/350：{:?}", h.app.last_page_layout.margins);

    // 再回小窗，在小窗里主动拖左轮廓 +18px：1:1 跟手、其余三边不动、松手后不弹回、config 同步更新。
    let _ = h.settle_sized(720.0, 900.0, 3);
    let mb = h.app.page_margins;
    let cursor0 = h.app.doc().cursor;
    h.drag_handle(MarginEdge::Left, Vec2::new(18.0, 0.0));
    let _ = h.settle(3);
    let ma = h.app.page_margins;
    assert!((ma.left - (mb.left + 18.0)).abs() < 0.05, "小窗挤压态拖左轮廓仍精确 +18：{} vs {}", ma.left, mb.left);
    assert!((ma.right - mb.right).abs() < 0.01 && (ma.top - mb.top).abs() < 0.01 && (ma.bottom - mb.bottom).abs() < 0.01, "拖左轮廓时其余三边显示值不动：{mb:?} -> {ma:?}");
    assert_eq!(h.app.config.page_margins, ma, "松手后 config 与当前显示一致（已持久化）");
    assert_eq!(h.app.doc().cursor, cursor0, "拖轮廓不动文本光标");
}

#[test]
fn margin_guide_click_without_move_keeps_auto_and_prefs_setters_sync_and_persist() {
    let text = (0..30).map(|i| format!("第 {i} 行中文正文内容，用来测试单击轮廓不切换模式与首选项滑条设定即时生效。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.margin_guides = true;
    let _ = h.settle(3);
    assert!(h.app.config.page_margins.auto_x && h.app.page_margins.auto_x, "默认处于 Typora 自动居中");

    // 原地单击左轮廓手柄（不移动）：不退出 auto_x、不改数值。
    let lp = h.handle_point(MarginEdge::Left);
    let m_before = h.app.page_margins;
    let _ = h.frame(vec![Event::PointerMoved(lp)]);
    let _ = h.frame(vec![h.button(lp, true)]);
    let _ = h.frame(vec![h.button(lp, false)]);
    let _ = h.settle(2);
    assert!(h.app.page_margins.auto_x && h.app.config.page_margins.auto_x, "单击未移动不关闭自动居中");
    assert!(m_before.pos_eq(&h.app.page_margins), "单击未移动不改变边距数值：{m_before:?} -> {:?}", h.app.page_margins);

    // 原地单击上轮廓（不移动）：按下帧曾把 auto_top 置 false，松开必须恢复为响应式默认。
    let tp = h.handle_point(MarginEdge::Top);
    let _ = h.frame(vec![Event::PointerMoved(tp)]);
    let _ = h.frame(vec![h.button(tp, true)]);
    let _ = h.frame(vec![h.button(tp, false)]);
    let _ = h.settle(2);
    assert!(h.app.page_margins.auto_top && h.app.config.page_margins.auto_top, "单击上轮廓未移动不冻结上边距");
    let pane_now = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    let want_top = PageMargins::default().fitted_for_pane(pane_now[0], pane_now[1]).top;
    assert_eq!(want_top, if pane_now[0] >= 1200.0 { 35.0 } else { 0.0 });
    assert!((h.app.page_margins.top - want_top).abs() < 0.01, "单击上轮廓后仍为该窗格档位默认上边距 {want_top}（pane={pane_now:?}）：{:?}", h.app.page_margins);

    // 首选项手动滑条设定左/上边距：立即生效到运行时显示并保持数值（不按舒适下限二次挤走）。
    h.app.set_page_margin_manual(MarginEdge::Left, 120.0);
    let _ = h.settle(3);
    assert!((h.app.last_page_layout.margins.left - 120.0).abs() < 0.05 && (h.app.page_margins.left - 120.0).abs() < 0.05, "滑条设左 120 后版心立即为 120：{:?}", h.app.last_page_layout.margins);
    assert!(!h.app.config.page_margins.auto_x, "手动设左滑条退出 auto_x");

    h.app.set_page_margin_manual(MarginEdge::Top, 40.0);
    let _ = h.settle(3);
    assert!((h.app.last_page_layout.margins.top - 40.0).abs() < 0.05, "滑条设上 40 后 top_pad 立即为 40");
    assert!((h.app.last_page_layout.margins.left - 120.0).abs() < 0.05, "调上边距不动左边距");
    assert!(!h.app.config.page_margins.auto_top && !h.app.page_margins.auto_top, "滑条改上边距后切为固定手调值");

    // 切回自动居中：左右对称
    h.app.set_page_margin_auto_x(true);
    let _ = h.settle(2);
    assert!(h.app.config.page_margins.auto_x && h.app.page_margins.auto_x);
    assert!((h.app.page_margins.left - h.app.page_margins.right).abs() < 0.01, "自动居中左右对称：{:?}", h.app.page_margins);
    assert!(!h.app.config.page_margins.auto_top, "切回自动居中只动左右，不改已手调的上边距模式");
    assert!((h.app.page_margins.top - 40.0).abs() < 0.01, "手调上边距 40 保持：{:?}", h.app.page_margins);

    // 纯函数单边拖拽夹紧：只夹目标边，其余三边原样
    let m = PageMargins { left: 300.0, right: 80.0, top: 40.0, bottom: 30.0, auto_x: false, auto_top: false };
    let m2 = orditex_gui::ui::editor::clamp_for_drag_edge(PageMargins { left: 2000.0, ..m }, MarginEdge::Left, 800.0, 700.0);
    assert!(m2.left < 2000.0 && m2.right == 80.0 && m2.top == 40.0 && m2.bottom == 30.0, "clamp_for_drag_edge 只夹左边、其余三边不动：{m2:?}");
}

#[test]
fn auto_top_default_follows_pane_width_and_manual_top_stays_fixed() {
    // 纯函数：窄窗（<1200pt）默认 0，宽窗（>=1200pt）默认 35；下边距始终 100。
    let cfg = PageMargins::default();
    assert_eq!(cfg.fitted_for_pane(1199.9, 766.0).top, 0.0, "1200pt 阈值以下默认上边距 0");
    assert_eq!(cfg.fitted_for_pane(1200.0, 766.0).top, 35.0, "1200pt 阈值起默认上边距 35");
    assert_eq!(cfg.fitted_for_pane(720.0, 766.0).top, 0.0, "默认 720 小窗上边距 0");
    assert_eq!(cfg.fitted_for_pane(1044.0, 766.0).top, 0.0, "非最大化的日常窗（内宽约 1044）也属小窗档：上边距 0");
    assert_eq!(cfg.fitted_for_pane(1280.0, 766.0).top, 35.0, "默认 1280 大窗上边距 35");
    assert_eq!(cfg.fitted_for_pane(2560.0, 1440.0).top, 35.0, "最大化/全屏上边距 35");
    for pw in [452.0_f32, 692.0, 1044.0, 1199.9, 1200.0, 1252.0, 2548.0] {
        let m = cfg.fitted_for_pane(pw, 766.0);
        assert!((m.bottom - 100.0).abs() < 0.01, "下边距默认保持 100（pw={pw}）：{m:?}");
        assert_eq!(m.fitted_for_pane(pw, 766.0), m, "响应式默认 fit 幂等（pw={pw}）");
    }
    // 短窗口仍优先保住正文高度：上下边距之和不超过窗高减最小正文高。
    for pw in [720.0_f32, 1280.0] {
        let ph = 300.0;
        let m = cfg.fitted_for_pane(pw, ph);
        let body_h = ph - m.top - m.bottom;
        assert!(body_h >= 280.0_f32.min(ph * 0.5) - 0.01, "短窗保住最小正文高（pw={pw}）：{m:?} 正文高 {body_h}");
        assert!(m.top <= if pw >= 1200.0 { 35.0 } else { 0.0 } + 1e-3, "挤压只会向内缩小默认上边距：{m:?}");
    }

    let text = (0..60).map(|i| format!("第 {i} 行：测试小窗与大窗的默认上边距随编辑区宽度自动切换。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.sidebar_open = false;
    h.app.margin_guides = true;
    let _ = h.settle_sized(720.0, 900.0, 4);
    let pw_small = h.app.last_editor_rect.width();
    assert!(pw_small < 1200.0, "720 窗编辑区落窄档：pane_w={pw_small}");
    assert_eq!(h.app.page_margins.top, 0.0, "小窗默认上边距 0：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 0.0, "小窗实际布局上边距 0");
    assert!(h.app.config.page_margins.auto_top && h.app.page_margins.auto_top, "默认处于响应式上边距");
    assert_eq!(h.app.config.page_margins.top, 35.0, "被动按窗格取值不改写持久化的默认基线 35");

    // 用户的日常非最大化窗（内宽约 1044×899）也是小窗档：自动上边距 0，而不是 35。
    let _ = h.settle_sized(1044.0, 899.0, 4);
    let pw_daily = h.app.last_editor_rect.width();
    assert!(pw_daily >= 1000.0 && pw_daily < 1200.0, "1044 内宽窗编辑区落小窗档：pane_w={pw_daily}");
    assert_eq!(h.app.page_margins.top, 0.0, "1044 日常窗默认上边距 0：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 0.0, "1044 日常窗实际布局上边距 0（不是大窗 35）");

    let _ = h.settle_sized(1280.0, 800.0, 4);
    let pw_big = h.app.last_editor_rect.width();
    assert!(pw_big >= 1200.0, "1280 窗编辑区落宽档：pane_w={pw_big}");
    assert_eq!(h.app.page_margins.top, 35.0, "大窗默认上边距 35：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0, "大窗实际布局上边距 35");
    assert_eq!(h.app.config.page_margins, PageMargins::default(), "窗口来回切换不改写 config 默认值");

    // 回到小窗再切大窗：自动跟随 0 ↔ 35。
    let _ = h.settle_sized(720.0, 900.0, 4);
    assert_eq!(h.app.last_page_layout.margins.top, 0.0, "再回小窗上边距回 0");
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0, "再回大窗上边距回 35");

    // 滑条手调上边距 60 → 固定值：大小窗都保持 60，不再随宽度变。
    h.app.set_page_margin_manual(MarginEdge::Top, 60.0);
    let _ = h.settle_sized(1280.0, 800.0, 3);
    assert!(!h.app.config.page_margins.auto_top && !h.app.page_margins.auto_top, "滑条改上边距切为固定");
    assert_eq!(h.app.config.page_margins.top, 60.0);
    assert!((h.app.last_page_layout.margins.top - 60.0).abs() < 0.05, "大窗固定上边距 60");
    let _ = h.settle_sized(720.0, 900.0, 4);
    assert!((h.app.last_page_layout.margins.top - 60.0).abs() < 0.05, "小窗固定上边距仍 60（不被默认 0 覆盖）：{:?}", h.app.last_page_layout.margins);
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert!((h.app.last_page_layout.margins.top - 60.0).abs() < 0.05, "回大窗仍保持手调 60：{:?}", h.app.last_page_layout.margins);

    // 下边距手调不冻结上边距：重置后只拖/改下边距，上边距继续随宽度 0 ↔ 35。
    let pane_big_reset = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    let want_big_reset = PageMargins::default().fitted_for_pane(pane_big_reset[0], pane_big_reset[1]);
    assert!(pane_big_reset[0] >= 1200.0);
    h.app.reset_page_margins();
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert_eq!(h.app.config.page_margins, want_big_reset, "大窗重置写入大窗档默认（auto_top=true, top=35）");
    assert!(h.app.config.page_margins.auto_top && h.app.config.page_margins.auto_x);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0, "重置后大窗上边距 35");
    h.app.set_page_margin_manual(MarginEdge::Bottom, 140.0);
    let _ = h.settle_sized(1280.0, 800.0, 3);
    assert!(h.app.config.page_margins.auto_top, "只手调下边距不冻结上边距");
    assert_eq!(h.app.config.page_margins.top, 35.0);
    assert!((h.app.last_page_layout.margins.bottom - 140.0).abs() < 0.05, "下边距手调 140 生效");
    let _ = h.settle_sized(720.0, 900.0, 4);
    assert_eq!(h.app.page_margins.top, 0.0, "下边距固定后小窗上边距仍自动落 0：{:?}", h.app.page_margins);
    assert!((h.app.last_page_layout.margins.bottom - 140.0).abs() < 0.05, "小窗下边距保持手调 140");
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert_eq!(h.app.page_margins.top, 35.0, "回大窗上边距自动回 35：{:?}", h.app.page_margins);

    // 在**已经处于小窗**的状态下重置：立即得到并写入小窗自己的默认数据（top=0），不是大窗的 top=35。
    let _ = h.settle_sized(720.0, 900.0, 4);
    let pane_small = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    assert!(pane_small[0] < 1200.0, "当前确为小窗档：{pane_small:?}");
    let want_small = PageMargins::default().fitted_for_pane(pane_small[0], pane_small[1]);
    assert_eq!((want_small.top, want_small.left, want_small.right, want_small.bottom), (0.0, 30.0, 30.0, 100.0), "小窗默认数据：上 0 / 左右 30 / 下 100");
    h.app.reset_page_margins();
    // 不等下一帧：重置调用返回时运行时与配置都已是小窗档。
    assert_eq!(h.app.page_margins, want_small, "小窗重置后运行时立即是小窗默认数据（top=0）");
    assert_eq!(h.app.config.page_margins, want_small, "小窗重置后配置写入小窗默认数据，不是大窗 top=35");
    assert!(h.app.config.page_margins.auto_top && h.app.config.page_margins.auto_x);
    let _ = h.settle_sized(720.0, 900.0, 4);
    assert_eq!(h.app.page_margins, want_small, "小窗重置后不闪回大窗档：{:?}", h.app.page_margins);
    assert_eq!(h.app.config.page_margins, want_small, "settle 后配置仍为小窗档默认");
    assert_eq!(h.app.last_page_layout.margins, want_small, "重置后小窗实际布局四边都是小窗默认数据");
    assert_eq!(h.app.last_page_layout.margins.top, 0.0, "重置后小窗上边距 0");
    assert_eq!(h.app.last_page_layout.margins.bottom, 100.0, "重置后下边距回 100");
    // 之后拉成大窗仍按响应式回到大窗默认 35，小窗里重置没有破坏自适应。
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0, "小窗重置后回大窗上边距仍自动取 35");
    assert_eq!(h.app.config.page_margins, want_small, "窗口拉大只改运行时，不回写小窗重置时写入的配置");
}

#[test]
fn dragging_bottom_guide_keeps_auto_top_responsive_across_window_sizes() {
    let text = (0..60).map(|i| format!("第 {i} 行：只拖下边距轮廓不应冻结默认上边距。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.sidebar_open = false;
    h.app.margin_guides = true;
    let _ = h.settle_sized(1280.0, 800.0, 4);
    let m0 = h.app.page_margins;
    assert!(m0.auto_top && (m0.top - 35.0).abs() < 0.01, "大窗默认上边距 35：{m0:?}");
    h.drag_handle(MarginEdge::Bottom, Vec2::new(0.0, -22.0));
    let m1 = h.app.page_margins;
    assert!((m1.bottom - (m0.bottom + 22.0)).abs() < 0.05, "下轮廓上拖 22 → bottom +22：{m1:?}");
    assert!(m1.auto_top && h.app.config.page_margins.auto_top, "拖下轮廓后上边距仍为响应式");
    assert_eq!(h.app.config.page_margins, m1, "松手持久化固定下边距与响应式上边距");
    assert!((h.app.config.page_margins.bottom - (m0.bottom + 22.0)).abs() < 0.05);

    let _ = h.settle_sized(720.0, 900.0, 4);
    assert_eq!(h.app.page_margins.top, 0.0, "只拖下边距后切到小窗，上边距自动落 0：{:?}", h.app.page_margins);
    assert!((h.app.page_margins.bottom - (m0.bottom + 22.0)).abs() < 0.05, "下边距固定值保持：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 0.0);
    let _ = h.settle_sized(1280.0, 800.0, 4);
    assert_eq!(h.app.page_margins.top, 35.0, "回大窗上边距自动回 35：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0);
}

#[test]
fn reset_in_daily_non_maximized_window_uses_small_window_defaults_not_wide_ones() {
    // 用户现场回归：非最大化的日常窗（内宽 1044×899）属于小窗档。此时点「重置页边距」必须得到并写入
    // 小窗这一档的完整默认数据（上 0 / 左右按 800 版心自动居中得 122 / 下 100），而不是大窗默认（上 35）。
    let text = (0..40).map(|i| format!("第 {i} 行：日常窗口重置页边距应当按当前窗格取小窗默认数据。")).collect::<Vec<_>>().join("\n");
    let mut h = H::new_editing(&text);
    h.app.sidebar_open = false;
    let _ = h.settle_sized(1044.0, 899.0, 4);
    let pane = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    assert_eq!(pane[0], 1044.0, "1044 内宽窗、侧栏收起时编辑区宽即 1044");
    assert_eq!(h.app.page_margins.top, 0.0, "1044 日常窗默认上边距为 0：{:?}", h.app.page_margins);
    let want = PageMargins::default().fitted_for_pane(pane[0], pane[1]);
    assert_eq!((want.left, want.right, want.top, want.bottom), (122.0, 122.0, 0.0, 100.0), "1044 窗的一档默认：{:?}", want);

    // 先弄脏设置，再在同一窗口尺寸下点重置：应恢复小窗档而不是大窗的 top=35。
    h.app.set_page_margin_manual(MarginEdge::Top, 35.0);
    let _ = h.settle_sized(1044.0, 899.0, 3);
    assert!(!h.app.config.page_margins.auto_top && h.app.config.page_margins.top == 35.0);
    h.app.reset_page_margins();
    assert_eq!(h.app.page_margins, want, "1044 窗重置后运行时立即是小窗档默认（top=0，不是 35）：{:?}", h.app.page_margins);
    assert_eq!(h.app.config.page_margins, want, "1044 窗重置后写入配置的整套数据是小窗档，不是大窗默认");
    assert!(h.app.config.page_margins.auto_x && h.app.config.page_margins.auto_top);
    let _ = h.settle_sized(1044.0, 899.0, 4);
    assert_eq!(h.app.page_margins, want, "重置后小窗不闪回 35");
    assert_eq!(h.app.last_page_layout.margins, want, "实际布局四边与写入的小窗档默认一致");

    // 同一份响应式默认下，把窗拉大（≥1200）才切到大窗档 35。
    let _ = h.settle_sized(2560.0, 1440.0, 4);
    assert_eq!(h.app.page_margins.top, 35.0, "同一次重置后最大化/全屏自动取大窗档 35：{:?}", h.app.page_margins);
    assert_eq!(h.app.last_page_layout.margins.top, 35.0);
    // 拉回 1044 又回小窗档 0，且没有改写重置时写入的配置。
    let _ = h.settle_sized(1044.0, 899.0, 4);
    assert_eq!(h.app.page_margins, want, "拉回日常窗自动回小窗档默认");
    assert_eq!(h.app.config.page_margins, want, "窗口尺寸变化不改写小窗重置写入的配置");
}

fn filled_rects(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(s: &egui::Shape, acc: &mut Vec<(Rect, egui::Color32)>) {
        match s {
            egui::Shape::Rect(r) => acc.push((r.rect, r.fill)),
            egui::Shape::Vec(v) => for s in v { walk(s, acc); },
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for c in &out.shapes { walk(&c.shape, &mut acc); }
    acc
}

#[test]
fn current_line_highlight_spans_full_editor_width_in_wide_and_small_windows() {
    // 回归：大窗自动居中时正文右侧留白很大，当前行背景条曾被截到 text_right（不铺满右侧留白）。
    // 背景条必须始终横铺满整个编辑区（rect 全宽，含左右页边距），小窗/日常窗/大窗一致。
    let text = "第一章 新人店长不会梦见极道与猫娘\n\n东京秋叶原，八月里一个平平无奇的清晨。\n\n清木抱着一台半自动咖啡机，小心翼翼地爬着楼梯。";
    let mut h = H::new_editing(text);
    h.app.sidebar_open = false;
    let surface = theme::surface();
    for (w, hh) in [(2560.0_f32, 1440.0_f32), (1044.0, 899.0), (720.0, 900.0)] {
        let out = h.settle_sized(w, hh, 4);
        let ed = h.app.last_editor_rect;
        let row_h = h.app.last_line_h;
        assert!(ed.width() > 500.0 && row_h > 5.0, "编辑区/行高有效：{ed:?} row_h={row_h}");
        // 确保这组尺寸下页边距确实占宽（老 bug 只会在正文列比编辑区窄时露出来）。
        let m = h.app.last_page_layout.margins;
        assert!(m.left + m.right > 1.0, "尺寸 {w}×{hh} 有左右页边距：{m:?}");
        let bands: Vec<Rect> = filled_rects(&out)
            .into_iter()
            .filter(|(r, c)| {
                *c == surface
                    && (r.left() - ed.left()).abs() < 0.51
                    && r.top() >= ed.top() - 0.5
                    && r.bottom() <= ed.bottom() + 0.5
                    && (r.height() - row_h).abs() < 1.5
            })
            .map(|(r, _)| r)
            .collect();
        assert!(!bands.is_empty(), "尺寸 {w}×{hh} 应画出当前行背景条");
        assert!(
            bands.iter().any(|r| (r.width() - ed.width()).abs() < 0.51),
            "尺寸 {w}×{hh} 当前行背景条应铺满整个编辑区宽 {}（左缘 {:.1}），实际条带 {:?}",
            ed.width(), ed.left(), bands
        );
    }
}
