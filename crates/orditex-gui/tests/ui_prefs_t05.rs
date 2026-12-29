//! T05 首选项版式验收：外观页 6/7 预设一屏完整可见、四页固定外框与矮窗底栏、保存页文案、英文无中文。

use egui::{Color32, Event, FullOutput, Pos2, RawInput, Rect, Vec2};
use orditex_gui::app::OrditexApp;
use orditex_gui::config::{ThemeCustom, ThemeUserPreset};
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_gui::ui::appearance;

const DT: f64 = 1.0 / 60.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new(w: f32, h: f32, lang: Lang) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.lang = lang;
        app.prefs_open = true;
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h) };
        h.idle();
        h.idle();
        let _ = h.settle(12);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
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
    fn set_page(&mut self, page: u8) {
        self.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page));
    }
    fn hits(&self) -> appearance::AppearanceHits {
        appearance::hits(&self.ctx).expect("外观页应已写出命中矩形")
    }
    fn prefs_rect(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(egui::Id::new("prefs"))).expect("prefs Area 应存在")
    }
}

fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => for s in v { walk(s, acc); },
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, &mut acc); }
    acc
}

fn has_fill(out: &FullOutput, rect: Rect, fill: Color32) -> bool {
    painted_rects(out).iter().any(|r| r.rect == rect && r.fill == fill)
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) { buf.push(t.galley.text().to_string()); }
            }
            egui::Shape::Vec(v) => for s in v { walk(s, area, buf); },
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut buf); }
    buf
}

fn painted_text(out: &FullOutput) -> String {
    texts_in(out, Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))).join("\n")
}

fn text_rect(out: &FullOutput, needle: &str) -> Option<Rect> {
    fn walk(shape: &egui::Shape, needle: &str, hit: &mut Option<Rect>) {
        match shape {
            egui::Shape::Text(t) if hit.is_none() && t.galley.text() == needle => {
                *hit = Some(Rect::from_min_size(t.pos, t.galley.size()));
            }
            egui::Shape::Vec(v) => for s in v { walk(s, needle, hit); },
            _ => {}
        }
    }
    let mut hit = None;
    for cs in &out.shapes { walk(&cs.shape, needle, &mut hit); }
    hit
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.min.x >= outer.min.x - 0.5
        && inner.min.y >= outer.min.y - 0.5
        && inner.max.x <= outer.max.x + 0.5
        && inner.max.y <= outer.max.y + 0.5
}

fn on_screen(area: Rect, screen: Vec2) -> bool {
    area.min.x >= -0.5
        && area.min.y >= -0.5
        && area.max.x <= screen.x + 0.5
        && area.max.y <= screen.y + 0.5
}

/// prefs 面板内部真正可看到的内容视口：左右去掉 16pt 内边距，上从外观首行起，下到底栏块上方。
fn content_rect(h: &H, hits: &appearance::AppearanceHits) -> Rect {
    let area = h.prefs_rect();
    Rect::from_min_max(
        Pos2::new(area.left() + 16.0, hits.modes[0].top()),
        Pos2::new(area.right() - 16.0, area.bottom() - 16.0 - 36.0),
    )
}

fn valid_user_preset(id: &str, name: &str) -> ThemeUserPreset {
    ThemeUserPreset {
        id: id.to_string(),
        name: name.to_string(),
        colors: ThemeCustom::from_spec(theme::presets()[2].spec(theme::Mode::Light)),
    }
}

fn assert_hex_and_apply_visible(h: &mut H, label: &str) {
    let out = h.settle(4);
    let hits = h.hits();
    let area = h.prefs_rect();
    assert!(on_screen(area, h.size), "{label}: prefs 外框应在屏内：{area:?}");
    let content = content_rect(h, &hits);
    assert!(content.height() > 300.0, "{label}: 内容视口应有正常高度：{content:?}");
    let want_hex = theme::current_spec().to_hex();
    for i in 0..4 {
        let r = hits.hex[i];
        assert!(r.width() > 0.0 && r.height() > 0.0, "{label}: 第 {i} 个 hex 框应有命中区：{r:?}");
        assert!(inside(content, r), "{label}: 第 {i} 个 hex 框必须完整落在可视内容区内：hex={r:?} content={content:?}");
        assert!(has_fill(&out, r, theme::surface_2()), "{label}: 第 {i} 个 hex 墨池应实际绘制底色");
        let t = texts_in(&out, r).join("");
        assert!(t.contains(&want_hex[i]), "{label}: 第 {i} 个 hex 框应画出真实文本 {}，实际：{t:?}", want_hex[i]);
    }
    let apply = hits.apply_custom;
    assert!(apply.width() > 0.0 && apply.height() > 0.0, "{label}: 应用按钮应有命中区");
    assert!(inside(content, apply), "{label}: 应用按钮必须完整落在可视内容区内：apply={apply:?} content={content:?}");
    assert!(has_fill(&out, apply, theme::ink()), "{label}: 应用按钮应实际绘制可用墨印底");
    let t = texts_in(&out, apply).join("");
    assert!(t.contains("应用"), "{label}: 应用按钮应画出文字，实际：{t:?}");
}

// ============================================================ B1. 1280×800 下 6 / 7 预设都一屏完整可见

#[test]
fn appearance_seven_and_six_presets_fit_one_screen_without_scrolling() {
    // 6 个内置预设
    let mut h6 = H::new(1280.0, 800.0, Lang::Zh);
    h6.set_page(0);
    let _ = h6.settle(8);
    assert_eq!(h6.hits().user_presets.len(), 0);
    assert_hex_and_apply_visible(&mut h6, "6 预设");

    // 6 内置 + 1 个合法用户预设 = 7 个预设，仍不滚动可见四色输入框与应用按钮
    let mut h7 = H::new(1280.0, 800.0, Lang::Zh);
    h7.app.config.theme_user_presets.push(valid_user_preset("user-1", "第七预设"));
    h7.set_page(0);
    let _ = h7.settle(12);
    let hits = h7.hits();
    assert_eq!(hits.user_presets.len(), 1, "应渲染 1 张用户预设卡");
    let out = h7.settle(2);
    let txt = painted_text(&out);
    assert!(txt.contains("第七预设"), "第 7 个用户预设卡名称应实际绘制");
    let tray = hits.tray;
    assert!(tray.width() > 0.0 && tray.height() >= 370.0, "7 预设纸样盘应容纳 4 行：{tray:?}");
    assert!(inside(tray, hits.user_presets[0].1) || inside(hits.tray, hits.user_presets[0].1), "用户预设卡应落在纸样盘内");
    assert_hex_and_apply_visible(&mut h7, "7 预设");
}

// ============================================================ B2. 四页外框等高且屏内；矮窗底栏可见

#[test]
fn prefs_pages_share_fixed_frame_height_and_small_window_keeps_footer_visible() {
    let mut h = H::new(1280.0, 800.0, Lang::Zh);
    let mut heights = Vec::new();
    for page in 0..=3u8 {
        h.set_page(page);
        let out = h.settle(10);
        let area = h.prefs_rect();
        assert!(on_screen(area, h.size), "第 {page} 页外框应在 1280×800 屏内：{area:?}");
        let txt = texts_in(&out, area).join("\n");
        assert!(txt.contains("恢复本页默认"), "第 {page} 页底栏应画恢复本页默认：\n{txt}");
        assert!(txt.contains("更改已自动保存"), "第 {page} 页底栏应画自动保存说明：\n{txt}");
        heights.push(area.height());
    }
    for page in 1..4 {
        assert!(
            (heights[page] - heights[0]).abs() < 1.0,
            "四页外框高度应一致（误差 <1px）：{heights:?}"
        );
    }

    // 640×420 矮窗：外框不越屏，底栏恢复默认与含“保存”的状态文字仍可见。
    let mut small = H::new(640.0, 420.0, Lang::Zh);
    small.set_page(0);
    let out = small.settle(10);
    let area = small.prefs_rect();
    assert!(on_screen(area, small.size), "640×420 下 prefs 外框应在屏内：{area:?}");
    assert!(area.bottom() <= 420.0 + 0.5 && area.top() >= -0.5, "矮窗外框不得裁出屏：{area:?}");
    let reset_r = text_rect(&out, "恢复本页默认").expect("矮窗底栏应画出恢复本页默认");
    let note_r = text_rect(&out, "更改已自动保存").expect("矮窗底栏应画出含“保存”的状态文字");
    assert!(inside(area, reset_r), "恢复默认按钮文字应在面板内：{reset_r:?} area={area:?}");
    assert!(inside(area, note_r), "状态文字应在面板内：{note_r:?} area={area:?}");
    assert!(note_r.bottom() <= 420.0 + 0.5 && note_r.top() >= -0.5, "底栏文字应在屏内：{note_r:?}");
    assert!(painted_text(&out).contains("更改已自动保存"));
}

// ============================================================ B3. 保存与恢复页主文本不含“存储块”

#[test]
fn save_recovery_main_text_never_says_storage_chunks() {
    let mut h = H::new(1280.0, 800.0, Lang::Zh);
    h.set_page(3);
    let out = h.settle(12);
    let area = h.prefs_rect();
    let txt = texts_in(&out, area).join("\n");
    assert!(txt.contains("保存与恢复") || txt.contains("关闭时"), "应真的画出保存与恢复页：\n{txt}");
    assert!(!txt.contains("存储块"), "保存与恢复页主文本不应出现“存储块”：\n{txt}");
}

// ============================================================ C. 英文模式界面文案不含中文（外观 / 语言 / 保存页）

#[test]
fn english_prefs_pages_do_not_leak_chinese_ui_copy() {
    for page in [0u8, 2, 3] {
        let mut h = H::new(1280.0, 800.0, Lang::En);
        h.set_page(page);
        let out = h.settle(12);
        let area = h.prefs_rect();
        let txt = texts_in(&out, area).join("\n");
        // 语言页的“中文”是语言选项本身的标准写法，不算夹生英文。
        let txt = if page == 2 { txt.replace("中文", "") } else { txt };
        assert!(
            !txt.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "英文模式第 {page} 页界面文案泄漏中文：\n{txt}"
        );
        assert!(txt.contains("Reset page"), "英文底栏应有 Reset page：\n{txt}");
        assert!(txt.contains("Save"), "英文底栏状态文字应含 Save：\n{txt}");
    }
}