//! Regression coverage for editor typography controls and the unified project timeline UI.
#![cfg(windows)]

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, ImeEvent, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::{HistoryStore, Project};

const DT: f64 = 1.0 / 60.0;
const WIN_H: f32 = 800.0;

/// 这些字体用例使用具体中文字体（华文系列、汉仪旗黑）作为拼音筛选夹具；
/// GitHub Actions 的 Windows runner 未安装这些字体，此时跳过对应夹具而不是误报产品失败。
fn has_font(name: &str) -> bool {
    let needle = name.to_lowercase();
    orditex_gui::fonts::selectable_font_files().iter().any(|(label, path)| {
        label.to_lowercase().contains(&needle)
            || path.file_name().and_then(|s| s.to_str()).map(|s| s.to_lowercase().contains(&needle)).unwrap_or(false)
    })
}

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
        let mut h = Self {
            ctx,
            app,
            t: 0.0,
            size: Vec2::new(width, height),
            mods: Modifiers::NONE,
        };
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
    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }
    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.frame(vec![]);
        for _ in 1..n {
            out = self.frame(vec![]);
        }
        out
    }
    fn tap(&mut self, key: Key) {
        let mods = Modifiers::NONE;
        let down = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![down]);
        let up = Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![up]);
        self.idle();
    }
    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![down]);
        let up = Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
    }
    fn click(&mut self, p: Pos2) {
        let down = Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![down]);
        let up = Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![up]);
        self.idle();
    }
    fn doc_text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }
}

#[derive(Clone, Debug)]
struct PaintedText {
    text: String,
    pos: Pos2,
    size: Vec2,
    font_size: f32,
    family: String,
    spacing: f32,
    baseline: f32,
    galley: std::sync::Arc<egui::Galley>,
}
impl PaintedText {
    fn rect(&self) -> Rect {
        Rect::from_min_size(self.pos, self.size)
    }
}

/// 绘制出来的文字首行可见字形墨迹（四边形）垂直中心的屏幕 y 坐标（与 editor 的 glyph_ink_center_y 同公式）。
fn glyph_ink_center_y_of(p: &PaintedText) -> f32 {
    if let Some(row) = p.galley.rows.first() {
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for g in &row.glyphs {
            if g.chr.is_whitespace() || g.uv_rect.is_nothing() { continue; }
            let top = g.pos.y + g.uv_rect.offset.y;
            let bot = top + g.uv_rect.size.y;
            if top < min_y { min_y = top; }
            if bot > max_y { max_y = bot; }
        }
        if min_y.is_finite() && max_y > min_y {
            return p.pos.y + (min_y + max_y) * 0.5;
        }
    }
    p.pos.y + p.baseline - p.font_size * 0.3
}

fn collect_text(out: &FullOutput) -> Vec<PaintedText> {
    fn walk(s: &egui::Shape, acc: &mut Vec<PaintedText>) {
        match s {
            egui::Shape::Text(t) => {
                let g = &t.galley;
                let fmt = g
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.clone())
                    .unwrap_or_default();
                let family = match &fmt.font_id.family {
                    egui::FontFamily::Name(n) => n.to_string(),
                    egui::FontFamily::Proportional => "proportional".into(),
                    egui::FontFamily::Monospace => "monospace".into(),
                };
                let baseline = g
                    .rows
                    .first()
                    .and_then(|r| r.glyphs.first())
                    .map(|gl| gl.pos.y)
                    .unwrap_or(g.size().y * 0.8);
                acc.push(PaintedText {
                    text: g.text().to_string(),
                    pos: t.pos,
                    size: g.size(),
                    font_size: fmt.font_id.size,
                    family,
                    spacing: fmt.extra_letter_spacing,
                    baseline,
                    galley: g.clone(),
                });
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut acc);
    }
    acc
}

fn rect_fills(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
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

fn text_rect(out: &FullOutput, label: &str) -> Option<Rect> {
    collect_text(out)
        .into_iter()
        .find(|p| p.text == label)
        .map(|p| p.rect())
}

fn all_text(out: &FullOutput) -> String {
    collect_text(out)
        .into_iter()
        .map(|p| p.text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn work_root(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/verify/f51-tests")
        .join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn attach(h: &mut H, dir: &Path, rel: &str, text: &str) {
    h.app.project = Some(Project::open(dir).unwrap());
    let d = h.app.doc_mut();
    d.path = Some(dir.join(rel));
    d.title = rel.rsplit('/').next().unwrap_or(rel).to_string();
    d.buffer = DocBuffer::from_text(text.to_string());
    d.disk_hash = orditex_store::fnv1a64(text.as_bytes());
    d.disk_text_hash = None;
    d.dirty = false;
    d.readonly = false;
    d.locked = false;
    d.show_welcome = false;
    h.idle();
}

// ============================================================ typography

#[test]
fn line_spacing_reflows_every_row_and_line_numbers_are_vertically_centered() {
    let mut h = H::new(1000.0, WIN_H, "第一行正文\n第二行正文\n第三行正文\n");
    h.app.config.line_spacing = 1.66;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let body = |out: &FullOutput| -> Vec<PaintedText> {
        collect_text(out)
            .into_iter()
            .filter(|p| {
                p.rect().intersects(rect)
                    && ["第一行正文", "第二行正文", "第三行正文"].contains(&p.text.as_str())
            })
            .collect()
    };
    let rows = body(&out);
    assert_eq!(
        rows.len(),
        3,
        "three body rows painted: {:?}",
        rows.iter().map(|p| &p.text).collect::<Vec<_>>()
    );
    let default_step = rows[1].pos.y - rows[0].pos.y;
    assert!(
        default_step > rows[0].size.y,
        "default 1.66 spacing gives leading: step={default_step} glyph_row={}",
        rows[0].size.y
    );
    assert!((rows[1].pos.y - rows[0].pos.y - (rows[2].pos.y - rows[1].pos.y)).abs() < 0.05);
    // Line numbers: vertically centred with the visible body glyph ink centre of their row (user requirement).
    for (i, row) in rows.iter().enumerate() {
        let num_text = format!("{}", i + 1);
        let nums: Vec<PaintedText> = collect_text(&out)
            .into_iter()
            .filter(|p| p.text == num_text && p.rect().intersects(rect) && p.font_size < 13.0)
            .collect();
        assert_eq!(nums.len(), 1, "one gutter number {num_text}: {nums:?}");
        let body_c = glyph_ink_center_y_of(row);
        let num_c = glyph_ink_center_y_of(&nums[0]);
        assert!(
            (body_c - num_c).abs() < 0.75,
            "row {} number center {num_c} vs body ink center {body_c}",
            i + 1
        );
    }
    // Change the live preference: heights, ys prefix sums, paint and gutter must all follow.
    h.app.config.line_spacing = 2.4;
    let out = h.settle(3);
    let rows2 = body(&out);
    assert_eq!(rows2.len(), 3);
    let wide_step = rows2[1].pos.y - rows2[0].pos.y;
    assert!(
        wide_step > default_step * 1.3,
        "2.4 spacing must be visibly taller than 1.66: {default_step} -> {wide_step}"
    );
    assert!(
        (wide_step / default_step - 2.4 / 1.66).abs() < 0.08,
        "ratio follows configured spacing: {wide_step}/{default_step}"
    );
    for (i, row) in rows2.iter().enumerate() {
        let num = collect_text(&out)
            .into_iter()
            .find(|p| {
                p.text == format!("{}", i + 1) && p.rect().intersects(rect) && p.font_size < 13.0
            })
            .unwrap();
        assert!(
            (glyph_ink_center_y_of(&row) - glyph_ink_center_y_of(&num)).abs() < 0.75,
            "gutter center alignment drifted after spacing change"
        );
    }
}

#[test]
fn line_numbers_vertically_center_on_headings_and_plain_lines() {
    let text = "# 标题一\n正文第一行测试文字\n## 标题二\n正文第二行测试文字\n普通第三行\n";
    let mut h = H::new(1000.0, WIN_H, text);
    h.app.config.line_spacing = 1.8;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let targets = [(1usize, "标题一"), (2, "正文第一行测试文字"), (3, "标题二"), (4, "正文第二行测试文字"), (5, "普通第三行")];
    for (ln, needle) in targets {
        let bodies: Vec<PaintedText> = collect_text(&out)
            .into_iter()
            .filter(|p| p.text.contains(needle) && p.rect().intersects(rect) && p.font_size >= 13.0)
            .collect();
        assert!(!bodies.is_empty(), "line {ln} body text ({needle}) painted");
        let num_text = ln.to_string();
        let nums: Vec<PaintedText> = collect_text(&out)
            .into_iter()
            .filter(|p| p.text == num_text && p.rect().intersects(rect) && p.font_size < 13.0)
            .collect();
        assert_eq!(nums.len(), 1, "one gutter number {num_text}: found {}", nums.len());
        let bc = glyph_ink_center_y_of(&bodies[0]);
        let nc = glyph_ink_center_y_of(&nums[0]);
        assert!((bc - nc).abs() < 1.0, "line {ln} number center {nc} not vertically centred with text center {bc}");
    }
}

#[test]
fn prefs_page_margin_sliders_toggle_and_default_button_work() {
    // 高窗口让「页边距」普通分区无需滚动即可完整可见；真实点击滑条轨道/开关/按钮验证可视化控件接线。
    let mut h = H::new(1280.0, 1280.0, "正文预览文字\n第二行正文\n");
    let out = open_prefs_at(&mut h, 1);
    let txt = all_text(&out);
    for want in ["页边距", "自动居中", "左页边距", "右页边距", "上边距", "下边距", "默认"] {
        assert!(txt.contains(want), "prefs margins section missing {want}");
    }
    assert!(!txt.contains("Typora"), "界面文案不得出现 Typora 字样：{txt}");
    assert!(h.app.config.page_margins.auto_x, "初始为自动居中");
    // 页边距必须是独立设置卡，带自己的局部默认按钮 Id（与「正文排版」卡的默认互不共用）。
    assert!(h.ctx.read_response(egui::Id::new(("prefs_block_default", "page-margins"))).is_some(), "页边距独立卡片右上角默认按钮存在");

    // 1. 真实点击「左页边距」滑条轨道（0..=800 量程）偏右处 → 数值明显增大，退出自动居中，运行时显示与 config 同步。
    let sl = h.ctx.read_response(egui::Id::new(("prefs_slider", "margin_left_pt"))).expect("left margin slider response").rect;
    let before_left = h.app.page_margins.left;
    h.click(egui::pos2(sl.left() + sl.width() * 0.8, sl.center().y));
    let _ = h.settle(2);
    assert!(!h.app.config.page_margins.auto_x, "点击左页边距滑条后退出自动居中");
    assert!(h.app.config.page_margins.left > before_left + 100.0 && h.app.config.page_margins.left <= 800.0, "点轨道 80% 处左页边距应明显增大：{} (before {before_left})", h.app.config.page_margins.left);
    assert!((h.app.page_margins.left - h.app.config.page_margins.left).abs() < 0.01, "运行时显示与 config 同步");
    assert!(h.app.page_margins.left > before_left, "左页边距确实增大：{before_left} -> {}", h.app.page_margins.left);
    assert!((h.app.last_page_layout.margins.left - h.app.page_margins.left).abs() < 0.01, "正文版心立即采用新边距");

    // 2. 点击「自动居中」开关（开关在标签文字左侧）→ 回到对称自动边距。
    let auto_label = text_rect(&out, "自动居中").expect("auto-center label painted");
    h.click(egui::pos2(auto_label.left() - 14.0, auto_label.center().y));
    let _ = h.settle(3);
    assert!(h.app.config.page_margins.auto_x && h.app.page_margins.auto_x, "开关切回自动居中");
    assert!((h.app.page_margins.left - h.app.page_margins.right).abs() < 0.01, "自动居中左右边距对称");

    // 3. 再改一次左边距（并把字号/行距改成非默认值）后点本卡右上角「默认」→ 只恢复页边距，不动字号/行距。
    let sl2 = h.ctx.read_response(egui::Id::new(("prefs_slider", "margin_left_pt"))).expect("left slider 2").rect;
    h.click(egui::pos2(sl2.left() + sl2.width() * 0.8, sl2.center().y));
    h.app.config.zoom = 1.33;
    h.app.zoom = 1.33;
    h.app.config.line_spacing = 1.85;
    let _ = h.settle(2);
    assert!(!h.app.config.page_margins.auto_x);
    let reset_rect = h.ctx.read_response(egui::Id::new(("prefs_block_default", "page-margins"))).expect("page-margins block default rect").rect;
    h.click(reset_rect.center());
    let _ = h.settle(3);
    let pane = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    let want_margins = orditex_gui::config::PageMargins::default().fitted_for_pane(pane[0], pane[1]);
    assert_eq!(h.app.config.page_margins, want_margins, "本卡默认按钮按当前编辑区尺寸恢复这一档的页边距默认配置");
    assert_eq!(h.app.page_margins, want_margins, "运行时立即同步为同一档默认值");
    assert!(h.app.page_margins.auto_x && h.app.page_margins.auto_top, "运行时也恢复自动居中与响应式上边距");
    assert!((h.app.config.zoom - 1.33).abs() < 1e-4 && (h.app.config.line_spacing - 1.85).abs() < 1e-4, "本卡局部默认绝不影响字号/行距：zoom={} ls={}", h.app.config.zoom, h.app.config.line_spacing);

    // 英文界面同样不得出现 Typora 字样（且不含中文，满足 G-09）
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out_en = open_prefs_at(&mut h, 1);
    let txt_en = all_text(&out_en);
    assert!(txt_en.contains("Auto-center") && txt_en.contains("Page margins"), "English margin labels present");
    assert!(!txt_en.contains("Typora"), "English UI must not show Typora wording");
}

#[test]
fn prefs_footer_reset_in_narrow_window_writes_narrow_margin_defaults() {
    // 回归：小窗里点「首选项 → 字体与字号 → 恢复本页默认」时，页边距必须按当前编辑区尺寸取小窗档
    // （top 0 / 左右 30 / bottom 100），不能一律写成大窗默认（top 35）。
    let mut h = H::new(720.0, 900.0, "正文预览\n第二行正文\n");
    let out = open_prefs_at(&mut h, 1);
    let reset = text_rect(&out, "恢复本页默认").expect("窄窗首选项底栏应画出恢复本页默认");
    h.click(reset.center());
    let _ = h.settle(4);
    let pane = [h.app.last_editor_rect.width(), h.app.last_editor_rect.height()];
    assert!(pane[0] > 1.0 && pane[0] < 1200.0, "720 窗编辑区应落小窗档：{pane:?}");
    let want = orditex_gui::config::PageMargins::default().fitted_for_pane(pane[0], pane[1]);
    assert_eq!((want.top, want.left, want.right, want.bottom), (0.0, 30.0, 30.0, 100.0), "小窗默认四边：{want:?}");
    assert_eq!(h.app.config.page_margins, want, "底栏恢复本页默认写入小窗档页边距默认");
    assert_eq!(h.app.page_margins, want, "运行时页边距也是小窗档默认");
    assert_eq!(h.app.last_page_layout.margins, want, "实际布局四边都是小窗默认数据（上边距 0，不是 35）");
    assert!(h.app.config.page_margins.auto_x && h.app.config.page_margins.auto_top, "仍保持自动居中与响应式上边距");
}

#[test]
fn letter_spacing_is_applied_to_drawn_runs_and_to_wrapping() {
    let text = "甲乙丙丁戊己庚辛壬癸".repeat(18); // 180 CJK glyphs, one long logical line
    let mut h = H::new(900.0, 720.0, &text);
    h.app.wrap = true;
    h.app.config.cjk_letter_spacing = 0.0;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let rows = |out: &FullOutput| -> Vec<PaintedText> {
        collect_text(out)
            .into_iter()
            .filter(|p| {
                p.rect().intersects(rect)
                    && p.font_size > 13.0
                    && p.font_size < 17.0
                    && p.text.chars().all(|c| "甲乙丙丁戊己庚辛壬癸".contains(c))
            })
            .collect()
    };
    let narrow = rows(&out);
    assert!(
        narrow.len() >= 2,
        "long CJK line must soft-wrap into several rows: {}",
        narrow.len()
    );
    assert!(
        narrow.iter().all(|p| p.spacing.abs() < 0.01),
        "default letter spacing is zero"
    );
    h.app.config.cjk_letter_spacing = 4.0;
    let out = h.settle(3);
    let wide = rows(&out);
    assert!(
        wide.len() > narrow.len(),
        "wider tracking must reduce glyphs per row: {} -> {} rows",
        narrow.len(),
        wide.len()
    );
    assert!(
        wide.iter().all(|p| (p.spacing - 4.0).abs() < 0.01),
        "every painted run carries the configured spacing: {:?}",
        wide.iter().map(|p| p.spacing).collect::<Vec<_>>()
    );
    let chars_per_row = |rs: &[PaintedText]| rs[0].text.chars().count();
    assert!(
        chars_per_row(&wide) < chars_per_row(&narrow),
        "first wrapped row holds fewer glyphs with +4pt tracking: {} -> {}",
        chars_per_row(&narrow),
        chars_per_row(&wide)
    );
    assert_eq!(
        wide.iter().map(|p| p.text.chars().count()).sum::<usize>(),
        text.chars().count(),
        "no text lost or duplicated across wrapped rows"
    );
    // Fixed (unwrapped) mode keeps one row but still draws with the tracking.
    h.app.config.cjk_letter_spacing = 1.5;
    h.app.wrap = false;
    let out = h.settle(3);
    let one = rows(&out);
    assert_eq!(one.len(), 1);
    assert!((one[0].spacing - 1.5).abs() < 0.01);
    assert_eq!(one[0].text, text);
}

fn glyph_coverage(ctx: &egui::Context, family: &str, ch: char, px: f32) -> (f32, usize) {
    // Context::fonts is valid only after the first run; this also applies a freshly installed font set.
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    let font = egui::FontId::new(px, egui::FontFamily::Name(family.into()));
    let galley = ctx.fonts(|f| f.layout_no_wrap(ch.to_string(), font, theme::ink()));
    let uv = galley.rows[0].glyphs[0].uv_rect;
    let img = ctx.fonts(|f| f.image());
    let mut sum = 0.0f32;
    let mut nonzero = 0usize;
    for y in uv.min[1] as usize..uv.max[1] as usize {
        for x in uv.min[0] as usize..uv.max[0] as usize {
            let v = img.pixels[y * img.size[0] + x];
            sum += v;
            if v > 0.0 { nonzero += 1; }
        }
    }
    (sum, nonzero)
}

#[test]
fn weight_uses_only_real_font_faces_and_bold_switches_real_face() {
    use orditex_syntax::RenderMode;
    // 0) The default family exposes only weights that really exist in its font files.
    // Microsoft YaHei ships Light/Regular/Bold (OS/2 weights 290/400/700); invented in-betweens must not appear.
    let stops = orditex_gui::fonts::available_weights(None);
    assert!(stops.contains(&400) && stops.contains(&700), "default family lists its real Regular/Bold faces: {stops:?}");
    for fake in [437u16, 451, 500, 600, 800] {
        assert!(!stops.contains(&fake), "available stops never invent a weight the font does not have: {stops:?}");
    }
    assert!(stops.windows(2).all(|w| w[0] < w[1]), "stops are unique and ascending: {stops:?}");
    assert_eq!(orditex_gui::fonts::nearest_weight(&stops, 400), 400);
    assert_eq!(orditex_gui::fonts::nearest_weight(&stops, 700), 700);
    assert_eq!(orditex_gui::fonts::nearest_weight(&stops, 437), 400, "missing 437 snaps down to the real Regular face");
    assert_eq!(orditex_gui::fonts::nearest_weight(&stops, 600), 700, "600 snaps to the real Bold face");
    assert_eq!(orditex_gui::fonts::strong_weight_for(&stops, 400), 700, "Markdown bold uses the family's real bold weight");
    assert_eq!(orditex_gui::fonts::strong_weight_for(&stops, 700), 700, "at the heaviest existing face bold stays there — no synthetic extra");

    // 1) Actual painted runs: regular uses `body`, Markdown bold uses `body-bold`, each exactly ONE galley draw.
    let mut h = H::new(1000.0, WIN_H, "普通文字\n**强调文字**\n");
    h.app.render_mode = RenderMode::Hidden;
    h.app.config.font_weight = 400;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let copies = |out: &FullOutput, needle: &str| -> Vec<PaintedText> {
        collect_text(out).into_iter().filter(|p| p.rect().intersects(rect) && p.text == needle && p.font_size > 13.0 && p.font_size < 17.0).collect()
    };
    let plain = copies(&out, "普通文字");
    let strong = copies(&out, "强调文字");
    assert_eq!(plain.len(), 1, "regular text is painted exactly once");
    assert_eq!(strong.len(), 1, "bold text is painted exactly once as a real font face, not stacked/emboldened copies");
    assert_eq!(plain[0].family, "body");
    assert_eq!(strong[0].family, "body-bold");

    // 2) Ink depends only on the real face chosen: unsupported requested values snap to the same face and
    // produce byte-identical glyph coverage (no dilation means no gradual ink between faces).
    let measure = |w: u16, family: &str| -> f32 {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        orditex_gui::fonts::install_tuned_weighted_with_previews(&ctx, None, None, &[], w);
        glyph_coverage(&ctx, family, '重', 48.0).0
    };
    let regular = measure(400, "body");
    let bold = measure(700, "body");
    assert!(regular > 50.0 && bold > 50.0, "both real faces rasterise: regular={regular} bold={bold}");
    assert!(bold > regular * 1.10, "real Bold face carries clearly more ink than Regular: {regular} -> {bold}");
    assert!((measure(437, "body") - regular).abs() < 1e-4, "437 must render the untouched Regular face: {regular} vs {}", measure(437, "body"));
    assert!((measure(600, "body") - bold).abs() < 1e-4, "600 snaps to the untouched real Bold face: {bold} vs {}", measure(600, "body"));
    assert!((measure(900, "body") - bold).abs() < 1e-4, "900 must not add synthetic thickness to Bold: {bold} vs {}", measure(900, "body"));

    // 3) Markdown bold at base 400 is the real Bold face (same coverage as base 700), visibly heavier than Regular.
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    orditex_gui::fonts::install_tuned_weighted_with_previews(&ctx, None, None, &[], 400);
    let (body400, _) = glyph_coverage(&ctx, "body", '重', 48.0);
    let (strong400, _) = glyph_coverage(&ctx, "body-bold", '重', 48.0);
    assert!((body400 - regular).abs() < 1e-4);
    assert!((strong400 - bold).abs() < 1e-4, "base-400 Markdown bold is exactly the real Bold face: {strong400} vs {bold}");
    assert!(strong400 > body400 * 1.10);
    // At base 700 the family has no heavier real face, so strong stays on the same untouched Bold glyphs.
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    orditex_gui::fonts::install_tuned_weighted_with_previews(&ctx, None, None, &[], 700);
    let (body700, _) = glyph_coverage(&ctx, "body", '重', 48.0);
    let (strong700, _) = glyph_coverage(&ctx, "body-bold", '重', 48.0);
    assert!((body700 - bold).abs() < 1e-4 && (strong700 - bold).abs() < 1e-4, "at 700 both body and strong use real Bold without extra emboldening");
    // Real font glyphs keep normal anti-aliased coverage in [0,1].
    let _ = ctx.run(egui::RawInput::default(), |_| {});
    let font = egui::FontId::new(48.0, egui::FontFamily::Name("body-bold".into()));
    let galley = ctx.fonts(|f| f.layout_no_wrap("重".into(), font, theme::ink()));
    let uv = galley.rows[0].glyphs[0].uv_rect;
    let img = ctx.fonts(|f| f.image());
    let mut max = 0.0f32;
    let mut soft_edges = 0usize;
    for y in uv.min[1] as usize..uv.max[1] as usize {
        for x in uv.min[0] as usize..uv.max[0] as usize {
            let v = img.pixels[y * img.size[0] + x];
            max = max.max(v);
            if v > 0.02 && v < 0.98 { soft_edges += 1; }
        }
    }
    assert!(max <= 1.0 + 1e-6, "coverage never exceeds full opacity: {max}");
    assert!(soft_edges > 10, "real glyph edges keep an anti-aliased coverage ramp");

    // 4) If a real Source Han Sans SC family is installed, its multiple static weights are discovered
    // (not just the chosen file). This exercises the sibling-face lookup rather than the default family table.
    let shs = std::path::Path::new(r"C:\Windows\Fonts\SourceHanSansSC-Regular.otf");
    if shs.is_file() {
        let w = orditex_gui::fonts::available_weights(Some(shs));
        assert!(w.len() >= 4 && w.contains(&400) && w.contains(&700), "Source Han Sans SC exposes real multiple weight faces: {w:?}");
        assert!(w.windows(2).all(|p| p[0] < p[1]), "discovered faces are sorted: {w:?}");
        assert_eq!(orditex_gui::fonts::strong_weight_for(&w, 400), 700, "Markdown bold picks real Bold");
        assert!(orditex_gui::fonts::strong_weight_for(&w, 700) > 700, "when a heavier real face exists above Bold, strong steps up to it");
    }
}
#[test]
fn typography_config_sanitizes_hostile_values() {
    let mut c = orditex_gui::config::Config::default();
    c.font_weight = 451;
    c.line_spacing = f32::NAN;
    c.cjk_letter_spacing = 999.0;
    c.latin_letter_spacing = -99.0;
    c.latin_word_spacing = 100.0;
    c.timeline_major_minutes = 0;
    c.timeline_keep_recent = 0;
    c.sanitize();
    assert_eq!(c.font_weight, 451, "measurable weight stays as entered");
    assert!((c.line_spacing - 1.66).abs() < 1e-6, "NaN falls back to default");
    assert_eq!(c.cjk_letter_spacing, 16.0, "absurd CJK spacing clamped");
    assert_eq!(c.latin_letter_spacing, -2.0, "Latin spacing clamped separately");
    assert_eq!(c.latin_word_spacing, 24.0, "word spacing clamped separately");
    assert_eq!(c.timeline_major_minutes, 1);
    assert_eq!(c.timeline_keep_recent, 1);
    c.font_weight = 50;
    c.sanitize();
    assert_eq!(c.font_weight, 100);
    c.font_weight = 999;
    c.sanitize();
    assert_eq!(c.font_weight, 900);
    c.line_spacing = 100.0;
    c.sanitize();
    assert!((c.line_spacing - 3.5).abs() < 1e-6);
    // Old single global letter_spacing key migrates into the CJK tracking field.
    let old: orditex_gui::config::Config = serde_json::from_str(r#"{"letter_spacing":2.5}"#).unwrap();
    assert_eq!(old.cjk_letter_spacing, 2.5);
    assert_eq!(old.latin_letter_spacing, 0.0);
    assert_eq!(old.latin_word_spacing, 0.0);
}

// ============================================================ timeline UI (per-file snapshots, two columns)

fn click_text(h: &mut H, out: &FullOutput, label: &str) {
    let r = text_rect(out, label).unwrap_or_else(|| panic!("text {:?} not painted:\n{}", label, all_text(out)));
    h.click(r.center());
}

fn click_text_in(h: &mut H, out: &FullOutput, label: &str, within: Rect) {
    let p = collect_text(out).into_iter().find(|p| p.text == label && p.rect().intersects(within)).unwrap_or_else(|| panic!("text {:?} not found inside {:?}:\n{}", label, within, all_text(out)));
    h.click(p.rect().center());
}

fn timeline_window_rect(h: &H) -> Rect {
    h.ctx.memory(|m| m.area_rect(egui::Id::new("orditex_timeline_window"))).expect("timeline window area")
}

#[test]
fn per_file_timeline_lists_only_that_files_snapshots_and_lives_in_project_menu() {
    let root = work_root("timeline-per-file");
    std::fs::write(root.join("甲.md"), "old\n").unwrap();
    std::fs::write(root.join("乙.md"), "乙文档正文\n").unwrap();
    Project::create(&root, "按文件快照").unwrap();
    let store = HistoryStore::new(&root);

    // New-style per-file snapshots: no major flag, only the target document is in each manifest.
    let a1 = store.create_file_snapshot("甲.md", b"old\n", false, None).unwrap().unwrap();
    assert!(a1.manual == false && a1.major == false && a1.snapshot_doc.as_deref() == Some("甲.md"));
    assert!(store.create_file_snapshot("甲.md", b"old\n", false, None).unwrap().is_none(), "auto snapshot skips unchanged content");
    let a2 = store.create_file_snapshot("甲.md", b"new\n", false, None).unwrap().unwrap();
    let b1 = store.create_file_snapshot("乙.md", "乙文档正文\n".as_bytes(), false, None).unwrap().unwrap();
    assert_eq!(store.file_snapshots("甲.md").unwrap().iter().map(|e| e.id.clone()).collect::<Vec<_>>(), vec![a1.id.clone(), a2.id.clone()]);
    assert_eq!(store.file_snapshots("乙.md").unwrap().iter().map(|e| e.id.clone()).collect::<Vec<_>>(), vec![b1.id.clone()]);
    assert!(store.file_snapshots("甲.md").unwrap().iter().all(|e| !e.major), "new snapshots never use the retired major flag");

    let mut h = H::new(1320.0, 860.0, "new\n");
    attach(&mut h, &root, "甲.md", "new\n");
    h.app.timeline_open = true;
    let out = h.settle(10);
    let txt = all_text(&out);
    for want in ["版本历史", "甲.md", "乙.md", "自动快照", "工程文档", "快照"] {
        assert!(txt.contains(want), "timeline missing {want:?}:\n{txt}");
    }
    for gone in ["工程级内容寻址历史", "大版本", "修订点", "修改内容 · 旧 → 当前稿", "还原到工程", "打开预览", "按文件保存的快照", "快照（最新在上）", "单击展开改动"] {
        assert!(!txt.contains(gone), "old timeline concept should be gone: {gone}\n{txt}");
    }
    let area = timeline_window_rect(&h);
    assert!(area.width() <= 1120.5 && area.height() <= 860.0, "timeline window is clamped inside the app window: {area:?}");
    assert!(Rect::from_min_size(Pos2::ZERO, Vec2::new(1320.0, 860.0)).contains_rect(area), "timeline fits inside app window: {area:?}");

    // Both snapshot entries live in the Project menu now, not File/Edit.
    let file_menu: Vec<String> = orditex_gui::ui::titlebar::menu_items(&h.app, 1).into_iter().map(|i| i.0.to_string()).collect();
    let edit_menu: Vec<String> = orditex_gui::ui::titlebar::menu_items(&h.app, 2).into_iter().map(|i| i.0.to_string()).collect();
    let proj_menu: Vec<String> = orditex_gui::ui::titlebar::menu_items(&h.app, 4).into_iter().map(|i| i.0.to_string()).collect();
    assert!(!file_menu.iter().any(|x| x.contains("快照")) && !edit_menu.iter().any(|x| x.contains("快照")), "File/Edit must not carry snapshot entries: file={file_menu:?} edit={edit_menu:?}");
    assert!(proj_menu.iter().any(|x| x == "版本历史…") && !proj_menu.iter().any(|x| x == "快照时间轴…") && proj_menu.iter().any(|x| x == "为当前文件建立快照"), "Project menu carries version history and create snapshot: {proj_menu:?}");

    // Select 乙.md on the left: right column must show only 乙's one snapshot.
    let area = timeline_window_rect(&h);
    let left_zone = Rect::from_min_max(area.min, Pos2::new(area.left() + 250.0, area.bottom()));
    click_text_in(&mut h, &out, "乙.md", left_zone);
    let out = h.settle(3);
    let right_txt: String = collect_text(&out).into_iter().filter(|p| p.rect().center().x > area.left() + 250.0).map(|p| p.text).collect::<Vec<_>>().join("\n");
    let right_rows = right_txt.matches("自动快照").count();
    assert!(right_rows == 1, "right column shows exactly 乙's one snapshot (got {right_rows}):\n{right_txt}");
    assert!(!right_txt.contains("#2"), "甲's second snapshot must not be listed under 乙:\n{right_txt}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_single_click_expands_truncated_blocks_and_double_click_opens_full_detail_with_gaps() {
    let root = work_root("timeline-diff-ui");
    let old = "one\ntwo\nthree\nfour\nkeep1\nkeep2\nkeep3\nkeep4\nkeep5\nlast-old\n";
    let new = "ONE\nTWO\nthree\nfour\nkeep1\nkeep2\nkeep3\nkeep4\nkeep5\nlast-new\n";
    std::fs::write(root.join("甲.md"), old).unwrap();
    std::fs::write(root.join("乙.md"), "other\n").unwrap();
    Project::create(&root, "差异交互").unwrap();
    let store = HistoryStore::new(&root);
    let s1 = store.create_file_snapshot("甲.md", old.as_bytes(), false, None).unwrap().unwrap();
    let s2 = store.create_file_snapshot("甲.md", new.as_bytes(), false, None).unwrap().unwrap();
    assert_eq!(s2.bytes_added, 57, "changed bytes excluding common trailing newline");
    assert_eq!(s2.bytes_removed, 57);

    let mut h = H::new(1320.0, 860.0, new);
    attach(&mut h, &root, "甲.md", new);
    h.app.timeline_open = true;
    let out = h.settle(8);
    let area = timeline_window_rect(&h);
    let right_zone = Rect::from_min_max(Pos2::new(area.left() + 250.0, area.top()), area.max);
    // Latest snapshot row (newest first in right column), single click expands details inline.
    let row = collect_text(&out).into_iter().find(|p| p.text.starts_with("自动快照") && p.rect().intersects(right_zone)).expect("newest snapshot row").rect();
    h.click(row.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("块 1 · 原第 1–") && txt.contains("→ 本版第 1–"), "inline diff names the block and its old/current line range:\n{txt}");
    assert!(txt.contains("│ oneONE") && txt.contains("│ twoTWO"), "inline diff pairs each replaced line into one row with old/new line numbers:\n{txt}");
    assert!(txt.contains("⋯ 未改动 7 行 ⋯"), "inline diff labels the gap between non-contiguous blocks:\n{txt}");
    assert!(txt.contains("… 双击查看全部"), "inline output truncates with … when too much:\n{txt}");
    assert!(!txt.contains("│ last-new"), "trailing lines beyond the inline budget are collapsed:\n{txt}");

    // Double click opens the full revision modal with every changed block.
    h.click(row.center());
    h.click(row.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("修订 · 自动快照"), "detail modal title:\n{txt}");
    let modal = h.ctx.memory(|m| m.area_rect(egui::Id::new("orditex_timeline_detail"))).expect("detail modal area");
    let modal_txt: String = collect_text(&out).into_iter().filter(|p| p.rect().intersects(modal)).map(|p| p.text).collect::<Vec<_>>().join("\n");
    assert!(modal_txt.contains("│ last-oldnew"), "detail modal shows the trailing replacement as one inline-diff row:\n{modal_txt}");
    assert!(modal_txt.contains("块 2 · 原第 10 行 → 本版第 10 行") && modal_txt.contains("块 1 · 原第 1–"), "detail modal shows every block with its line ranges:\n{modal_txt}");
    assert!(modal_txt.contains("│ keep5") && modal_txt.contains("│ keep4"), "detail modal shows unchanged context lines around each block:\n{modal_txt}");
    assert!(modal_txt.contains("⋯ 未改动 7 行 ⋯"), "detail modal also marks non-contiguous gaps:\n{modal_txt}");
    // Esc closes the detail modal only; the timeline stays open.
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(h.app.timeline_open, "first Esc closes detail modal only");
    let out = h.settle(2);
    assert!(!all_text(&out).contains("修订 · 自动快照"), "detail modal closed");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_manual_snapshot_captures_unsaved_buffer_for_selected_file_only() {
    let root = work_root("timeline-manual");
    std::fs::write(root.join("甲.md"), "磁盘旧稿\n").unwrap();
    std::fs::write(root.join("乙.md"), "乙稿\n").unwrap();
    Project::create(&root, "手动快照").unwrap();
    let store = HistoryStore::new(&root);
    store.create_file_snapshot("甲.md", "磁盘旧稿\n".as_bytes(), false, None).unwrap();
    store.create_file_snapshot("乙.md", "乙稿\n".as_bytes(), false, None).unwrap();

    let mut h = H::new(1320.0, 860.0, "内存里还没保存的新段落\n");
    attach(&mut h, &root, "甲.md", "内存里还没保存的新段落\n");
    h.app.timeline_open = true;
    let out = h.settle(6);
    let btn = text_rect(&out, "建立快照").expect("New snapshot button");
    h.click(btn.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("已建立快照 #"), "manual snapshot status:\n{txt}");
    let snaps = store.file_snapshots("甲.md").unwrap();
    assert_eq!(snaps.len(), 2, "manual snapshot appended for 甲.md only");
    let last = snaps.last().unwrap();
    assert!(last.manual && !last.major && last.snapshot_doc.as_deref() == Some("甲.md"));
    let got = store.read_doc(&last.id, "甲.md").unwrap().unwrap();
    assert_eq!(String::from_utf8(got).unwrap(), "内存里还没保存的新段落\n", "manual snapshot captures unsaved editor buffer");
    assert_eq!(store.file_snapshots("乙.md").unwrap().len(), 1, "other files untouched by manual snapshot");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "磁盘旧稿\n", "snapshot does not silently save the file");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_restore_file_blocks_on_unsaved_edit_keeps_safety_and_delete_asks_confirmation() {
    let root = work_root("timeline-restore");
    std::fs::write(root.join("甲.md"), "旧稿\n").unwrap();
    std::fs::write(root.join("乙.md"), "乙稿\n").unwrap();
    Project::create(&root, "恢复单文件").unwrap();
    let store = HistoryStore::new(&root);
    let old_snap = store.create_file_snapshot("甲.md", "旧稿\n".as_bytes(), false, None).unwrap().unwrap();
    let new_snap = store.create_file_snapshot("甲.md", "新稿\n".as_bytes(), false, None).unwrap().unwrap();
    std::fs::write(root.join("甲.md"), "新稿\n").unwrap(); // current file on disk is the newer version
    store.create_file_snapshot("乙.md", "乙稿\n".as_bytes(), false, None).unwrap();

    let mut h = H::new(1320.0, 860.0, "新稿\n");
    attach(&mut h, &root, "甲.md", "新稿\n");
    h.app.timeline_open = true;
    let out = h.settle(8);
    // Select older snapshot (row title starts with 自动快照; there are two rows — click the lower one).
    let area = timeline_window_rect(&h);
    let right_x = area.left() + 250.0;
    let rows: Vec<Rect> = collect_text(&out).into_iter().filter(|p| p.text.starts_with("自动快照") && p.pos.x > right_x).map(|p| p.rect()).collect();
    assert_eq!(rows.len(), 2, "two snapshot rows listed");
    let older = rows.iter().max_by(|a, b| a.top().partial_cmp(&b.top()).unwrap()).unwrap().center();
    h.click(older);
    let out = h.settle(2);
    let btn = text_rect(&out, "恢复…").expect("restore button");
    h.click(btn.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("恢复到快照 #") && txt.contains("另存为新文件") && txt.contains("覆盖原文件…"), "restore offers new-file and overwrite choices:\n{txt}");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "新稿\n", "choosing a restore mode changes nothing yet");
    click_text(&mut h, &out, "覆盖原文件…");
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("覆盖原文件？") && txt.contains("保护快照"), "overwrite asks for confirmation and mentions the safety snapshot:\n{txt}");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "新稿\n");

    // Dirty open tab blocks restore.
    h.app.doc_mut().dirty = true;
    click_text(&mut h, &out, "覆盖");
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("未保存修改") && txt.contains("请先保存或关闭"), "dirty draft blocks file restore:\n{txt}");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "新稿\n");
    h.app.doc_mut().dirty = false;

    // Confirm restore now: only 甲.md restored, safety snapshot keeps previous content, clean tab reloads.
    let out = h.settle(2);
    click_text(&mut h, &out, "恢复…");
    let out = h.settle(3);
    click_text(&mut h, &out, "覆盖原文件…");
    let out = h.settle(3);
    click_text(&mut h, &out, "覆盖");
    let out = h.settle(6);
    let out = h.settle(6);
    let txt = all_text(&out);
    assert!(txt.contains("已覆盖 甲.md") && txt.contains("保护点 #"), "restore status:\n{txt}");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "旧稿\n", "file restored to old snapshot");
    assert_eq!(std::fs::read_to_string(root.join("乙.md")).unwrap(), "乙稿\n", "other file untouched");
    assert_eq!(h.doc_text(), "旧稿\n", "clean open tab reloaded from disk");
    assert!(!h.app.doc().dirty);
    let snaps = store.file_snapshots("甲.md").unwrap();
    let safety = snaps.last().unwrap();
    assert_eq!(safety.label.as_deref(), Some("恢复前自动"));
    assert!(safety.manual && !safety.major, "safety snapshot is pinned for this file");
    assert_eq!(String::from_utf8(store.read_doc(&safety.id, "甲.md").unwrap().unwrap()).unwrap(), "新稿\n", "safety keeps pre-restore content");
    let _ = new_snap;

    // Delete selected snapshot: cancel keeps it, confirm removes it.
    let out = h.settle(2);
    click_text(&mut h, &out, "删除…");
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("删除快照 #") && txt.contains("不可撤销"), "delete confirm dialog:\n{txt}");
    let before = store.list().unwrap().len();
    click_text(&mut h, &out, "取消");
    let _ = h.settle(2);
    assert_eq!(store.list().unwrap().len(), before, "cancel keeps snapshot");
    let out = h.settle(2);
    click_text(&mut h, &out, "删除…");
    let out = h.settle(3);
    let del_rect = collect_text(&out).into_iter().filter(|p| p.text == "删除").max_by(|a, b| a.pos.y.partial_cmp(&b.pos.y).unwrap()).expect("confirm delete button").rect();
    h.click(del_rect.center());
    let out = h.settle(5);
    assert_eq!(store.list().unwrap().len(), before - 1, "confirmed delete removes exactly one snapshot");
    assert!(all_text(&out).contains("已删除快照"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_left_column_renders_always_expanded_folder_hierarchy() {
    let root = work_root("timeline-tree");
    for (rel, body) in [
        ("正文/第一卷/第一章.md", "第一章\n"),
        ("正文/第一卷/第二章.md", "第二章\n"),
        ("正文/第二卷/第三章.md", "第三章\n"),
        ("设定/人物/主角.md", "主角设定\n"),
        ("大纲.md", "总纲\n"),
    ] {
        std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        std::fs::write(root.join(rel), body).unwrap();
    }
    Project::create(&root, "目录层级").unwrap();
    let store = HistoryStore::new(&root);
    for rel in ["正文/第一卷/第一章.md", "正文/第一卷/第二章.md", "正文/第二卷/第三章.md", "设定/人物/主角.md", "大纲.md"] {
        store.create_file_snapshot(rel, std::fs::read(root.join(rel)).unwrap().as_slice(), false, None).unwrap();
    }
    let mut h = H::new(1320.0, 860.0, "总纲\n");
    attach(&mut h, &root, "大纲.md", "总纲\n");
    h.app.timeline_open = true;
    let out = h.settle(8);
    let area = timeline_window_rect(&h);
    let left_zone = Rect::from_min_max(Pos2::new(area.left() + 12.0, area.top() + 118.0), Pos2::new(area.left() + 250.0, area.bottom() - 34.0));
    let left: Vec<PaintedText> = collect_text(&out).into_iter().filter(|p| p.rect().intersects(left_zone) && left_zone.contains(p.pos)).collect();
    let pos_x = |label: &str| -> f32 {
        left.iter().find(|p| p.text == label).unwrap_or_else(|| panic!("left tree missing {label:?}; left texts: {:?}", left.iter().map(|p| &p.text).collect::<Vec<_>>())).pos.x
    };
    for want in ["正文", "第一卷", "第二卷", "第一章.md", "第二章.md", "第三章.md", "设定", "人物", "主角.md", "大纲.md"] {
        let _ = pos_x(want);
    }
    assert!(pos_x("正文") < pos_x("第一卷") - 5.0, "folder nesting indents child folder: 正文={} 第一卷={}", pos_x("正文"), pos_x("第一卷"));
    assert!(pos_x("第一卷") < pos_x("第一章.md") - 5.0, "file indented under its folder");
    let pos_y = |label: &str| -> f32 { left.iter().find(|p| p.text == label).unwrap_or_else(|| panic!("left tree missing {label:?}")).pos.y };
    assert!(pos_y("第一章.md") < pos_y("第二章.md"), "files in a folder sorted alphabetically top-to-bottom");
    assert!(pos_y("第一卷") < pos_y("第二卷"), "sibling folders sorted top-to-bottom");
    assert!(pos_x("设定") < pos_x("人物") - 5.0 && pos_x("人物") < pos_x("主角.md") - 5.0, "multi-level folder nesting");
    assert!((pos_x("大纲.md") - pos_x("正文")).abs() < 3.0, "root file aligns with root folders, not nested");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_search_matches_names_folders_times_and_changed_content() {
    let root = work_root("timeline-search");
    std::fs::create_dir_all(root.join("正文")).unwrap();
    std::fs::create_dir_all(root.join("设定")).unwrap();
    std::fs::write(root.join("正文/第一章.md"), "开头\n苹果\n结尾\n").unwrap();
    std::fs::write(root.join("设定/地点.md"), "城堡\n").unwrap();
    std::fs::write(root.join("大纲.md"), "总纲\n").unwrap();
    Project::create(&root, "快照搜索").unwrap();
    let store = HistoryStore::new(&root);
    let old = store.create_file_snapshot("正文/第一章.md", "开头\n苹果\n结尾\n".as_bytes(), false, None).unwrap().unwrap();
    let new = store.create_file_snapshot("正文/第一章.md", "开头\n香蕉\n结尾\n".as_bytes(), false, None).unwrap().unwrap();
    let place = store.create_file_snapshot("设定/地点.md", "城堡\n".as_bytes(), false, None).unwrap().unwrap();
    store.create_file_snapshot("大纲.md", "总纲\n".as_bytes(), false, None).unwrap();

    let mut h = H::new(1320.0, 860.0, "总纲\n");
    attach(&mut h, &root, "大纲.md", "总纲\n");
    h.app.timeline_open = true;
    let _ = h.settle(8);
    let search = |h: &mut H, q: &str| -> FullOutput {
        let out = h.settle(1);
        if let Some(r) = text_rect(&out, "清除") { h.click(r.center()); let _ = h.settle(2); }
        let out = h.settle(1);
        let area = timeline_window_rect(h);
        let lbl = collect_text(&out).into_iter().find(|p| p.text == "搜索" && p.rect().intersects(area)).expect("search label");
        h.click(Pos2::new(lbl.rect().right() + 80.0, lbl.rect().center().y));
        let _ = h.settle(1);
        let _ = h.frame(vec![Event::Text(q.to_string())]);
        h.settle(4)
    };
    let area = timeline_window_rect(&h);
    let right_zone = Rect::from_min_max(Pos2::new(area.left() + 250.0, area.top()), area.max);
    let right_text = |out: &FullOutput| -> String {
        collect_text(out).into_iter().filter(|p| p.rect().intersects(right_zone)).map(|p| p.text).collect::<Vec<_>>().join("\n")
    };

    // 1) File/folder name: "正文" matches only 正文/第一章.md and both its snapshots.
    let out = search(&mut h, "正文");
    assert!(h.ctx.wants_keyboard_input(), "search field owns keyboard focus while typing");
    let rt = right_text(&out);
    assert!(rt.contains("正文/第一章.md") && rt.contains("自动快照"), "search by folder/file name lists matching snapshots:\n{rt}");
    assert!(!rt.contains("设定/地点.md") && !rt.contains("大纲.md"), "non-matching files are filtered out:\n{rt}");
    let lt: String = collect_text(&out).into_iter().filter(|p| p.rect().intersects(Rect::from_min_max(area.min, Pos2::new(area.left() + 270.0, area.bottom())))).map(|p| p.text).collect::<Vec<_>>().join("\n");
    assert!(lt.contains("正文") && lt.contains("第一章.md") && !lt.contains("设定"), "left tree keeps hierarchy and only matched docs:\n{lt}");

    // 2) Folder name "设定" -> only 设定/地点.md.
    let out = search(&mut h, "设定");
    let rt = right_text(&out);
    assert!(rt.contains("设定/地点.md") && !rt.contains("正文/第一章.md"), "search by another folder:\n{rt}");

    // 3) Changed content "香蕉": only the newer snapshot of 正文/第一章.md, with matching line snippet.
    let out = search(&mut h, "香蕉");
    let rt = right_text(&out);
    assert!(rt.contains("正文/第一章.md") && rt.contains("+ 香蕉"), "search changed content shows matching snapshot and snippet:\n{rt}");
    assert!(!rt.contains("设定/地点.md"), "content query excludes unrelated snapshots:\n{rt}");
    assert!(!rt.contains(&format!("#{}", old.id.trim_start_matches('0'))), "older snapshot without that changed line is not listed:\n{rt}");
    assert!(rt.contains(&format!("#{}", new.id.trim_start_matches('0'))), "newer snapshot id present:\n{rt}");

    // 4) Changed content "城堡" -> 设定/地点.md.
    let out = search(&mut h, "城堡");
    let rt = right_text(&out);
    assert!(rt.contains("设定/地点.md") && rt.contains("+ 城堡") && !rt.contains("正文/第一章.md"), "search another changed content:\n{rt}");

    // 5) Snapshot time: formatted date/time matches snapshots; a bogus date has no results.
    let t = orditex_gui::ui::timeline::format_time(place.ts_ms);
    let date = &t[..10];
    let out = search(&mut h, date);
    let rt = right_text(&out);
    assert!(rt.contains("设定/地点.md") && rt.contains(date), "search by snapshot date returns matching snapshots:\n{rt}");
    let out = search(&mut h, "1999-01-01");
    assert!(all_text(&out).contains("无匹配快照"), "bogus date yields empty-state message");
    assert!(!right_text(&out).contains("自动快照"), "no snapshot rows on empty result");

    // 6) Clear returns to the normal per-file snapshot list for the selected file.
    let out = search(&mut h, "");
    let rt = right_text(&out);
    assert!(rt.contains("大纲.md") == false && rt.contains("自动快照"), "cleared search shows snapshots of selected file:\n{rt}");
    let _ = (old, new, place);
    let _ = std::fs::remove_dir_all(&root);
}
fn section_spacings(p: &PaintedText) -> Vec<(String, f32)> {
    p.galley
        .job
        .sections
        .iter()
        .map(|sec| (p.galley.job.text[sec.byte_range.clone()].to_string(), sec.format.extra_letter_spacing))
        .collect()
}

#[test]
fn cjk_and_latin_tracking_are_independent_and_word_spacing_only_moves_english_spaces() {
    let text = "中文测试 English words here 中文继续\n";
    let mut h = H::new(1100.0, WIN_H, text);
    h.app.wrap = false;
    h.app.config.cjk_letter_spacing = 0.0;
    h.app.config.latin_letter_spacing = 0.0;
    h.app.config.latin_word_spacing = 0.0;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let row = |out: &FullOutput| -> PaintedText {
        collect_text(out)
            .into_iter()
            .find(|p| p.rect().intersects(rect) && p.text.starts_with("中文测试") && p.font_size > 13.0 && p.font_size < 17.0)
            .expect("mixed body row")
    };
    let base = row(&out);
    assert_eq!(base.text, "中文测试 English words here 中文继续", "default draws the original text with no synthetic glyphs");
    let w0 = base.size.x;

    // 1) Chinese tracking only: only Han/full-width sections receive spacing; English letters and spaces stay 0.
    h.app.config.cjk_letter_spacing = 4.0;
    let out = h.settle(3);
    let cjk = row(&out);
    let wc = cjk.size.x;
    assert!(wc > w0 + 20.0, "CJK tracking widens the Han sections (6 gaps x 4pt): {w0} -> {wc}");
    let secs = section_spacings(&cjk);
    assert!(secs.iter().filter(|(t, _)| t.contains('中') || t.contains('文')).all(|(_, sp)| (*sp - 4.0).abs() < 0.01), "Han runs use CJK tracking: {secs:?}");
    for (t, sp) in &secs {
        if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!(sp.abs() < 0.01, "ASCII letters in {t:?} must NOT be spread by CJK tracking (got {sp})");
        }
        if t.chars().all(|c| c == ' ' || c == '\u{200B}') {
            assert!(sp.abs() < 0.01, "spaces stay untouched by CJK tracking: {secs:?}");
        }
    }
    // English word widths are identical to baseline: measure the painted English run in isolation.
    let mut h_en = H::new(1100.0, WIN_H, "English words here\n");
    h_en.app.config.cjk_letter_spacing = 0.0;
    let out_en0 = h_en.settle(3);
    let rect_en = h_en.app.last_editor_rect;
    let en0 = collect_text(&out_en0).into_iter().find(|p| p.rect().intersects(rect_en) && p.text == "English words here").unwrap().size.x;
    h_en.app.config.cjk_letter_spacing = 8.0;
    let out_en1 = h_en.settle(3);
    let en1 = collect_text(&out_en1).into_iter().find(|p| p.rect().intersects(rect_en) && p.text == "English words here").unwrap().size.x;
    assert!((en1 - en0).abs() < 0.01, "changing Chinese tracking must not change pure-English layout: {en0} -> {en1}");

    // 2) Latin tracking only: English letters inside words spread; Han sections and spaces stay 0.
    h.app.config.cjk_letter_spacing = 0.0;
    h.app.config.latin_letter_spacing = 2.0;
    let out = h.settle(3);
    let lat = row(&out);
    assert!(lat.size.x > w0 + 20.0, "Latin tracking widens English words (13 inner gaps x 2pt): {w0} -> {}", lat.size.x);
    let secs = section_spacings(&lat);
    for (t, sp) in &secs {
        if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!((sp - 2.0).abs() < 0.01, "English word run {t:?} uses Latin tracking, got {sp}");
        } else if t.chars().any(|c| is_cjk_test(c)) {
            assert!(sp.abs() < 0.01, "Han run {t:?} must NOT be spread by Latin tracking (got {sp})");
        }
    }
    // Pure Chinese width unchanged by Latin tracking.
    let mut h_zh = H::new(1100.0, WIN_H, "中文测试继续排版\n");
    let out_z0 = h_zh.settle(3);
    let rect_z = h_zh.app.last_editor_rect;
    let z0 = collect_text(&out_z0).into_iter().find(|p| p.rect().intersects(rect_z) && p.text == "中文测试继续排版").unwrap().size.x;
    h_zh.app.config.latin_letter_spacing = 8.0;
    let out_z1 = h_zh.settle(3);
    let z1 = collect_text(&out_z1).into_iter().find(|p| p.rect().intersects(rect_z) && p.text == "中文测试继续排版").unwrap().size.x;
    assert!((z1 - z0).abs() < 0.01, "changing Latin tracking must not move Chinese text: {z0} -> {z1}");

    // 3) Word spacing only: spaces get a zero-width sentinel + spacing; letters keep ZERO tracking and do not split.
    h.app.config.latin_letter_spacing = 0.0;
    h.app.config.latin_word_spacing = 6.0;
    let out = h.settle(3);
    let word = row(&out);
    let ww = word.size.x;
    assert!(ww > w0 + 20.0, "word spacing widens the four English word gaps: {w0} -> {ww}");
    assert!(ww < w0 + 30.0, "only the 4 spaces grow (4 x 6pt expected): {w0} -> {ww}");
    assert_eq!(word.text.matches('\u{200B}').count(), 4, "one zero-width sentinel per word gap, only when word spacing is non-zero: {:?}", word.text);
    let secs = section_spacings(&word);
    let mut gaps = 0;
    for (t, sp) in &secs {
        if t == " \u{200B}" {
            gaps += 1;
            assert!((sp - 6.0).abs() < 0.01, "word gap uses word spacing only: {sp}");
        } else if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!(sp.abs() < 0.01, "word spacing must not add tracking inside {t:?}: {sp}");
        }
    }
    assert_eq!(gaps, 4, "four word-gap sections");
    // Word-spacing does not touch Chinese-only width either.
    let mut h_z = H::new(1100.0, WIN_H, "中文测试继续排版\n");
    let o0 = h_z.settle(3);
    let w_z0 = collect_text(&o0).into_iter().find(|p| p.rect().intersects(h_z.app.last_editor_rect) && p.text == "中文测试继续排版").unwrap().size.x;
    h_z.app.config.latin_word_spacing = 16.0;
    let o1 = h_z.settle(3);
    let w_z1 = collect_text(&o1).into_iter().find(|p| p.rect().intersects(h_z.app.last_editor_rect) && p.text == "中文测试继续排版").unwrap().size.x;
    assert!((w_z1 - w_z0).abs() < 0.01, "word spacing is an English-only concept: {w_z0} -> {w_z1}");
    // Zero resets to exact original layout/text again.
    h.app.config.latin_word_spacing = 0.0;
    let out = h.settle(3);
    let reset = row(&out);
    assert_eq!(reset.text, base.text);
    assert!((reset.size.x - w0).abs() < 0.01, "zero word spacing restores exact width");
}
fn is_cjk_test(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF)
}

#[test]
fn font_dropdown_filters_by_typed_query_and_enter_selects_the_match() {
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let out = h.settle(8);
    let txt = all_text(&out);
    for want in ["字体与字号", "字体", "正文排版", "中文字体", "英文字体", "正文字号", "基础字重", "行距", "中文字距", "英文字距", "英文词距", "默认"] {
        assert!(txt.contains(want), "typography controls missing {want}:\n{txt}");
    }
    for gone in ["常规", "特粗", "半粗"] { assert!(!txt.contains(gone), "weight should be a numeric slider, not named presets: {gone}"); }
    // Slider rails inside the surface_2 card must use the contrasted inactive fill, otherwise they vanish into the card.
    let rail = theme::mix(theme::surface_2(), theme::ink(), 0.24);
    let rails = rect_fills(&out).into_iter().filter(|(r, c)| *c == rail && r.height() <= 8.0 && r.width() >= 30.0).count();
    assert!(rails >= 6, "typography sliders need a visible rail distinct from the card fill, found {rails}");
    // The plain question mark sits AFTER the slider's numeric readout, at the tail of the feature row.
    let pts = collect_text(&out);
    let weight_val = pts.iter().find(|p| p.text == "400").expect("weight readout").rect();
    let hw = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_weight_help"))).unwrap().rect;
    assert!(hw.left() > weight_val.right() + 2.0, "weight help must trail the slider/value: help={hw:?} value={weight_val:?}");
    let pt_x = pts.iter().filter(|p| p.text == "+0.0 pt").map(|p| p.pos.x).fold(0.0_f32, f32::max);
    for key in ["prefs_latin_tracking_help", "prefs_word_spacing_help"] {
        let hr = h.ctx.read_response(egui::Id::new(("orditex_help_button", key))).unwrap().rect;
        assert!(hr.left() > pt_x + 2.0, "{key} must trail its slider/value: help={hr:?} value_x={pt_x}");
    }
    assert_eq!(h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-typography"))).map(|r| r.rect.width()).unwrap_or(0.0) > 0.0, true, "typography block keeps its own default");
    assert!(h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-family"))).is_none(), "font selectors are plain page content, not a block");
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    // T08：单击打开即可直接输入筛选，不再有隐藏的「双击输入」手势。
    h.click(anchor.center());
    let out = h.settle(3);
    assert!(orditex_gui::ui::prefs::font_menu_is_open(&h.ctx), "单击应打开字体下拉");
    assert!(h.ctx.wants_keyboard_input(), "单击后应直接把键盘焦点交给筛选框");
    h.frame(vec![Event::Text("zzzzqqq".into())]);
    let out = h.settle(2);
    let txt = all_text(&out);
    assert!(txt.contains("zzzzqqq"), "单击后立即输入应进入筛选词:\n{txt}");
    assert!(!txt.contains("Arial") || txt.contains("没有") || txt.contains("匹配"), "不匹配字体的完整列表应被筛掉:\n{txt}");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    drop(h);

    if !has_font("华文") {
        eprintln!("skip pinyin font filter cases: 本机未安装华文系列字体（例如 GitHub Actions runner）");
        return;
    }

    // Fresh session: double-click the field → it becomes a filter input and keeps the dropdown open.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("字体名"), "single-click opens filter mode with a visible input placeholder:\n{txt}");
    assert!(h.ctx.wants_keyboard_input(), "single-click must hand real keyboard focus to the filter TextEdit (so winit/IME deliver text)");
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "an egui widget owns focus");
    // Pinyin full spelling WITHOUT tones filters Chinese-named fonts (华文... → huawen...).
    h.frame(vec![Event::Text("huawen".into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("huawen"), "typed pinyin appears in the real filter TextEdit:\n{txt}");
    assert!(txt.contains("华文中宋") && txt.contains("华文楷体"), "pinyin 'huawen' should surface Chinese-named fonts:\n{txt}");
    assert!(!txt.contains("Arial") && !txt.contains("Bookshelf"), "non-matching rows are hidden:\n{txt}");
    h.tap(Key::Enter);
    let _ = h.settle(3);
    let picked = h.app.config.font_cjk.clone();
    let chosen = orditex_gui::fonts::selectable_font_files().into_iter().find(|(_, p)| p.to_string_lossy() == picked).map(|(n, _)| n).unwrap_or_default();
    assert!(chosen.contains("华文"), "Enter adopts the filtered Chinese-named font, got {chosen:?} ({picked})");
    // Case file name is still available for the Latin role; pinyin filter also works for Latin role via shared library.
    let out = h.settle(2);
    assert!(all_text(&out).contains("华文"), "selected friendly name is shown");
    let _ = std::fs::remove_dir_all(work_root("font-filter"));
    drop(h);
    if !has_font("汉仪") {
        eprintln!("skip pinyin initials case: 本机未安装汉仪旗黑（例如 GitHub Actions runner）");
        return;
    }
    // Fresh session for pinyin INITIALS: h y q h → 汉仪旗黑; Backspace edits the query; Esc closes only the dropdown.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control again").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let _ = h.settle(2);
    h.frame(vec![Event::Text("hyqh".into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("hyqh"), "pinyin initials appear in the real filter TextEdit:\n{txt}");
    assert!(txt.contains("汉仪旗黑") || txt.contains("HanYiQiHei"), "pinyin initials 'hyqh' should find 汉仪旗黑:\n{txt}");
    assert!(!txt.contains("华文中宋") && !txt.contains("Arial"), "non-matching rows hidden for initials query:\n{txt}");
    // Backspace removes the last initial and still filters (hyq → 汉仪旗黑 remains a prefix match).
    let bs_down = Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let bs_up = Event::Key { key: Key::Backspace, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![bs_down, bs_up]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("hyq") && !txt.contains("hyqh"), "Backspace edits the filter query:\n{txt}");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(h.app.prefs_open, "Esc closes only the font dropdown, not Preferences");
    let _ = std::fs::remove_dir_all(work_root("font-filter"));
}

// ============================================================ preferences: blocks, scoped defaults, help bubbles

fn open_prefs_at(h: &mut H, page: u8) -> FullOutput {
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page));
    h.settle(10)
}

#[test]
fn block_defaults_restore_only_their_block_or_current_page() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let valid_font = orditex_gui::fonts::selectable_font_files().into_iter().next().map(|(_, p)| p.to_string_lossy().into_owned()).unwrap_or_default();
    {
        let c = &mut h.app.config;
        c.font_cjk = valid_font.clone();
        c.font_latin = valid_font.clone();
        c.zoom = 1.4; c.font_weight = 650; c.line_spacing = 2.06;
        c.cjk_letter_spacing = 2.0; c.latin_letter_spacing = 1.5; c.latin_word_spacing = 4.0;
        c.timeline_major_minutes = 42; c.theme_preset = "qingci".into();
    }
    h.app.zoom = 1.4;
    let out = open_prefs_at(&mut h, 1);
    let txt = all_text(&out);
    for want in ["正文排版", "默认"] { assert!(txt.contains(want), "fonts page missing {want}:\n{txt}"); }
    // Fonts are plain page content now: no "字体" card / block-default button for them.
    assert!(h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-family"))).is_none(), "font selectors must not be wrapped in a block");
    // --- block: only 正文排版 has its own default → only typography reset; font choices and other pages untouched.
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-typography"))).expect("typography default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert_eq!((c.zoom, c.font_weight, c.line_spacing, c.cjk_letter_spacing, c.latin_letter_spacing, c.latin_word_spacing), (1.0, 400, 1.66, 0.0, 0.0, 0.0), "typography block default resets size/weight/spacings");
    assert!((h.app.zoom - 1.0).abs() < 1e-6, "runtime zoom follows");
    assert_eq!((c.font_cjk.as_str(), c.font_latin.as_str()), (valid_font.as_str(), valid_font.as_str()), "typography block default leaves chosen font families alone");
    assert_eq!((c.timeline_major_minutes, c.theme_preset.as_str()), (42, "qingci"), "nor other pages");
    // --- page default (footer) → whole fonts page including the typography block; other pages untouched.
    {
        let c = &mut h.app.config;
        c.zoom = 1.7; c.font_weight = 777; c.line_spacing = 2.3; c.cjk_letter_spacing = 3.0; c.latin_letter_spacing = 2.0; c.latin_word_spacing = 5.0;
    }
    h.app.zoom = 1.7;
    let out = h.settle(3);
    let reset = text_rect(&out, "恢复本页默认").expect("page default in footer");
    h.click(reset.center());
    let _ = h.settle(4);
    let c = &h.app.config;
    assert!(c.font_cjk.is_empty() && c.font_latin.is_empty(), "page default also resets plain font choices");
    assert_eq!((c.zoom, c.font_weight, c.line_spacing, c.cjk_letter_spacing, c.latin_letter_spacing, c.latin_word_spacing), (1.0, 400, 1.66, 0.0, 0.0, 0.0), "page default includes block parameters");
    assert!((h.app.zoom - 1.0).abs() < 1e-6);
    assert_eq!((c.timeline_major_minutes, c.theme_preset.as_str()), (42, "qingci"), "page default only resets the current page");
    drop(h);

    // ---- Language page: plain sections only, no block-default buttons; page default restores all its parameters.
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    {
        let c = &mut h.app.config;
        c.lang = "en".into(); c.startup_mode = Some(orditex_gui::config::StartupMode::File); c.motion = orditex_gui::config::MotionPref::Gentle;
        c.show_recent_projects = false; c.show_recent_files = false; c.font_weight = 777;
    }
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out = open_prefs_at(&mut h, 2);
    let txt = all_text(&out);
    for want in ["Language", "On startup", "Welcome page", "Motion"] { assert!(txt.contains(want), "language page missing {want}:\n{txt}"); }
    for id in ["lang-language", "lang-startup", "lang-motion", "fonts-family", "save-session"] {
        assert!(h.ctx.read_response(egui::Id::new(("prefs_block_default", id))).is_none(), "plain section {id} must not be a block with its own default");
    }
    let reset = text_rect(&out, "Reset page").expect("language page default");
    h.click(reset.center());
    let _ = h.settle(5);
    let c = &h.app.config;
    assert_eq!(h.app.lang, orditex_gui::i18n::Lang::Zh, "page default restores UI language default (Chinese)");
    assert!(c.lang.is_empty(), "config follows the language default (empty = Chinese), not the previous en");
    assert!(c.startup() == orditex_gui::config::StartupMode::Welcome && c.show_recent_projects && c.show_recent_files, "startup/welcome defaults restored");
    assert!(c.motion == orditex_gui::config::MotionPref::System, "motion default restored");
    assert_eq!(c.font_weight, 777, "other pages untouched");
    drop(h);

    // ---- Saving & recovery page: plain session section + ONLY the snapshot timeline block.
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    {
        let c = &mut h.app.config;
        c.hot_exit = orditex_gui::config::HotExit::Off; c.autosave_secs = 120;
        c.timeline_enabled = false; c.timeline_max_mb = 64; c.timeline_keep_days = 7; c.timeline_keep_recent = 8; c.timeline_major_minutes = 42;
        c.font_weight = 777; c.cjk_letter_spacing = 3.0;
    }
    h.app.hot_exit = false;
    let out = open_prefs_at(&mut h, 3);
    let txt = all_text(&out);
    for want in ["版本历史 · 仅工程", "恢复本页默认", "默认", "关闭时", "自动保存"] { assert!(txt.contains(want), "save page missing {want}:\n{txt}"); }
    for gone in ["会话与自动保存", "期间的每次实际保存记为内部修订点", "手动快照永久保护，不参与自动清理", "恢复入口：编辑 → 建立快照"] { assert!(!txt.contains(gone), "unnecessary block/long explanation visible: {gone}"); }
    assert!(h.ctx.read_response(egui::Id::new(("prefs_block_default", "save-session"))).is_none(), "session/autosave section must not be a block");
    // timeline block default
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "save-timeline"))).expect("timeline default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert!(c.timeline_enabled && c.timeline_max_mb == 256 && c.timeline_keep_days == 30 && c.timeline_keep_recent == 24 && c.timeline_major_minutes == 5, "timeline block defaults restored: {c:?}");
    assert!(c.hot_exit == orditex_gui::config::HotExit::Off && c.autosave_secs == 120 && !h.app.hot_exit, "plain session section untouched by timeline default");
    assert_eq!((c.font_weight, c.cjk_letter_spacing), (777, 3.0), "other pages untouched");
    // page default resets the whole page: plain session section + inside the timeline block
    {
        let c = &mut h.app.config; c.timeline_enabled = false; c.timeline_max_mb = 96; c.timeline_keep_days = 9; c.timeline_keep_recent = 6; c.timeline_major_minutes = 33;
    }
    let out = h.settle(3);
    let reset = text_rect(&out, "恢复本页默认").expect("save page default");
    h.click(reset.center());
    let _ = h.settle(4);
    let c = &h.app.config;
    assert!(c.hot_exit == orditex_gui::config::HotExit::OnExit && c.autosave_secs == 0 && h.app.hot_exit, "page default restores plain session section");
    assert!(c.timeline_enabled && c.timeline_max_mb == 256 && c.timeline_keep_days == 30 && c.timeline_keep_recent == 24 && c.timeline_major_minutes == 5, "page default also restores inside the timeline block");
    assert_eq!((c.font_weight, c.cjk_letter_spacing), (777, 3.0), "saving page default must not reset typography or other pages");
}

#[test]
fn help_bubbles_open_at_feature_tail_and_close_on_outside_click_or_escape() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let _ = open_prefs_at(&mut h, 1);
    // Circle question buttons exist for the software-specific typography features.
    for key in ["prefs_weight_help", "prefs_latin_tracking_help", "prefs_word_spacing_help"] {
        assert!(h.ctx.read_response(egui::Id::new(("orditex_help_button", key))).is_some(), "missing help button {key}");
    }
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_weight_help"))).unwrap().rect;
    assert!((r.width() - 22.0).abs() < 0.6 && (r.height() - 22.0).abs() < 0.6);
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("滑条的每一档都是当前字体真实存在的字重") && txt.contains("不合成字体没有的中间值") && txt.contains("不再描边或膨胀"), "weight help bubble should explain the real-bold-first / outline fallback mechanism:\n{txt}");
    let bubble = h.ctx.memory(|m| m.area_rect(egui::Id::new(("orditex_help_bubble", "prefs_weight_help")))).expect("help bubble Area");
    assert!(bubble.width() >= 250.0 && bubble.height() > 24.0, "bubble has wrapped readable size: {bubble:?}");
    // Click outside closes the bubble without closing Preferences or changing any setting.
    h.click(Pos2::new(8.0, 8.0));
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(!txt.contains("滑条的每一档都是当前字体真实存在的字重"), "outside click closes bubble:\n{txt}");
    assert!(h.app.prefs_open, "Preferences stays open");
    // Esc closes bubble first, second Esc closes Preferences.
    h.click(r.center());
    let out = h.settle(3);
    assert!(all_text(&out).contains("滑条的每一档都是当前字体真实存在的字重"));
    h.tap(Key::Escape);
    let out = h.settle(3);
    assert!(!all_text(&out).contains("滑条的每一档都是当前字体真实存在的字重") && h.app.prefs_open, "first Esc closes only the help bubble");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.prefs_open, "second Esc closes Preferences");
    // Timeline block: the long unique explanation lives behind its trailing question mark.
    let _ = open_prefs_at(&mut h, 3);
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_timeline_help"))).expect("timeline help button").rect;
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("仅工程模式") && txt.contains("手动快照") && txt.contains("版本历史"), "timeline help bubble text:\n{txt}");
    // English UI renders the English explanation (no leaked Chinese).
    h.tap(Key::Escape);
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out = h.settle(6);
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_timeline_help"))).expect("timeline help EN").rect;
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("Projects only") && txt.contains("never pruned"), "English bubble:\n{txt}");
    let bubble_start = txt.find("Projects only").unwrap_or(0);
    let segment = &txt[bubble_start..(bubble_start + 260).min(txt.len())];
    assert!(!segment.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "English help bubble leaked Chinese: {segment}");
}

#[test]
fn font_dropdown_popup_is_topmost_and_filters_live_in_the_real_layer_order() {
    // Regression: the dropdown used to share the settings panel's Tooltip layer, so egui painted it
    // underneath the panel. all_text() saw it, but on screen it was completely hidden. Nested popovers
    // now use a higher layer; assert the top-most layer at the popup rows is the popup itself.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let out = h.settle(3);
    let popup_id = egui::Id::new(("font_menu_popup", "font_cjk"));
    let prefs_id = egui::Id::new("prefs");
    let txt = all_text(&out);
    assert!(txt.contains("字体名"), "double-click enters filter mode:\n{txt}");
    let row = text_rect(&out, "Arial").expect("unfiltered list shows Arial");
    let top = h.ctx.layer_id_at(row.center()).expect("a layer under the Arial row");
    assert_eq!(top.id, popup_id, "the dropdown must sit above the settings panel (top layer at row: {top:?})");
    assert_ne!(top.id, prefs_id);

    // Typing filters both the painted rows and what is actually visible at that position.
    let has_huawen = has_font("华文");
    let (query, want, other) = if has_huawen {
        ("huawen", "华文中宋", "Arial")
    } else if has_font("Arial") {
        // 查询词不要与行标签完全相同：text_rect("Arial") 要命中列表行，而不是筛选输入框里的字。
        ("aria", "Arial", "Bookshelf")
    } else {
        eprintln!("skip filtered top-layer assertion: 本机未安装华文或 Arial 字体");
        return;
    };
    h.frame(vec![Event::Text(query.into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains(query), "typed query appears in the field:\n{txt}");
    assert!(txt.contains(want), "matching fonts are listed live:\n{txt}");
    if has_huawen {
        assert!(txt.contains("华文楷体"), "matching 华文 fonts are listed live:\n{txt}");
    }
    assert!(!txt.contains(other), "non-matching rows disappear live:\n{txt}");
    let row = text_rect(&out, want).expect("filtered row painted");
    let top = h.ctx.layer_id_at(row.center()).expect("a layer under the filtered row");
    assert_eq!(top.id, popup_id, "filtered dropdown remains top-most above Preferences: {top:?}");
}

#[test]
fn square_sliders_paint_with_the_switch_palette() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let out = open_prefs_at(&mut h, 1);
    let paper = theme::paper();
    let paper_knobs: Vec<Rect> = rect_fills(&out)
        .into_iter()
        .filter(|(r, c)| *c == paper && (r.width() - 12.0).abs() < 0.01 && (r.height() - 12.0).abs() < 0.01)
        .map(|(r, _)| r)
        .collect();
    assert!(paper_knobs.len() >= 6, "six typography sliders carry 12x12 paper square knobs, found {}", paper_knobs.len());
    // No default egui slider (round handle / blue accent) survives on the page.
    for (r, c) in rect_fills(&out) {
        if r.intersects(h.ctx.screen_rect()) && c == theme::accent() && r.height() <= 8.0 {
            assert!(r.width() <= 256.01, "accent rail segments are bounded by the widened slider width (max 256): {r:?}");
        }
    }
}

#[test]
fn ime_enter_commit_in_prefs_filter_does_not_select_font_and_keeps_focus() {
    // Sogou/TSF Chinese mode: the first Enter only commits the composed string into the real filter TextEdit.
    // The same physical Enter must not select the active font row, close the list, or drop keyboard focus.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let out = h.settle(3);
    assert!(all_text(&out).contains("输入字体名或拼音"), "double-click enters filter mode");
    assert!(h.app.config.font_cjk.is_empty());
    let key_ev = |pressed: bool| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    // Composition is active while the app cannot read a preedit string (the Sogou TSF case): only Enabled/Commit exist.
    h.frame(vec![Event::Ime(ImeEvent::Enabled)]);
    h.frame(vec![Event::Ime(ImeEvent::Preedit("huawen".into()))]);
    let _ = h.settle(2);
    assert!(h.app.ime_is_composing(), "fixture is in IME composition");
    // Physical Enter: Commit + Disabled + Key::Enter (press/release) all arrive in the same frame.
    h.frame(vec![
        Event::Ime(ImeEvent::Preedit(String::new())),
        Event::Ime(ImeEvent::Commit("华文".into())),
        Event::Ime(ImeEvent::Disabled),
        key_ev(true),
        key_ev(false),
    ]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("华文"), "committed Chinese text lands in the filter TextEdit:\n{txt}");
    if has_font("华文") {
        assert!(txt.contains("华文中宋") || txt.contains("华文楷体") || txt.contains("华文仿宋"), "live filtered list remains visible:\n{txt}");
    } else {
        eprintln!("skip live CJK list assertion: 本机未安装华文系列字体（例如 GitHub Actions runner）");
    }
    assert!(h.app.config.font_cjk.is_empty(), "the IME commit Enter must NOT adopt the active font");
    // 筛选态仍保留只悬停的锚点响应（供无障碍/测试查询），因此用真实的筛选输入框焦点 + 弹层仍在来证明仍处筛选态。
    let filter_id = egui::Id::new(("font_filter_input", "font_cjk"));
    assert!(
        h.ctx.read_response(filter_id).is_some() && h.ctx.memory(|m| m.has_focus(filter_id)),
        "field stays in filter mode with the filter TextEdit focused"
    );
    assert!(
        h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).map(|r| r.width() > 100.0).unwrap_or(false),
        "font dropdown remains open in filter mode"
    );
    assert!(h.ctx.wants_keyboard_input(), "filter TextEdit keeps keyboard focus after the IME commit");
    // After the short commit guard expires, a separate real Enter still confirms/adopts the match.
    let _ = h.settle(8);
    h.tap(Key::Enter);
    let _ = h.settle(3);
    if has_font("华文") {
        assert!(!h.app.config.font_cjk.is_empty(), "a later real Enter adopts the filtered font");
    } else {
        // 无华文系列字体的环境（如 GitHub Actions windows-latest）里“华文”筛选结果为空，没有可采用的字体；
        // 保留上面全部 IME 回车守卫断言，只跳过这一条依赖字体的采用断言。
        eprintln!("skip later-Enter adoption assertion: 本机未安装华文系列字体（例如 GitHub Actions runner）");
    }
    assert!(h.app.prefs_open, "Preferences remains open");
}

#[test]
fn sogou_tsf_text_commit_without_ime_commit_event_does_not_trigger_enter() {
    // Sogou TSF sometimes delivers committed text as Event::Text (not ImeEvent::Commit) alongside Key::Enter.
    // When composition was active last frame, that Enter still belongs to the IME.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let _ = h.settle(3);
    h.frame(vec![Event::Ime(ImeEvent::Enabled)]);
    h.idle();
    assert!(h.app.ime_is_composing());
    // Frame where composition ends via Text delivery + physical Enter key, no ImeEvent::Commit.
    h.frame(vec![
        Event::Text("yahei".into()),
        Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
        Event::Ime(ImeEvent::Disabled),
    ]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("yahei"), "committed text enters the filter box:\n{txt}");
    assert!(h.app.config.font_cjk.is_empty(), "Enter bundled with IME text commit must not select a font");
    // 锚点响应在筛选态也存在（Sense::hover）；以筛选输入框仍聚焦 + 弹层仍开着证明仍处筛选态。
    let filter_id = egui::Id::new(("font_filter_input", "font_cjk"));
    assert!(
        h.ctx.read_response(filter_id).is_some() && h.ctx.memory(|m| m.has_focus(filter_id)),
        "still in filter mode with the filter TextEdit focused"
    );
    assert!(
        h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).map(|r| r.width() > 100.0).unwrap_or(false),
        "font dropdown remains open in filter mode"
    );
    assert!(h.ctx.wants_keyboard_input(), "filter keeps focus");
}

#[test]
fn esc_during_ime_composition_closes_neither_font_dropdown_nor_prefs() {
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let _ = h.settle(3);
    h.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("nih".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing());
    // Esc cancels the IME candidate window: it must not close the dropdown or Preferences.
    h.tap(Key::Escape);
    assert!(h.app.prefs_open, "Esc owned by IME must not close Preferences");
    let out = h.settle(2);
    let popup_rect = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk"))));
    assert!(popup_rect.map(|r| r.width() > 100.0).unwrap_or(false), "font filter dropdown Area stays open after IME Esc: {popup_rect:?}");
}

#[test]
fn appearance_preset_name_ime_enter_does_not_submit_or_close_form() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let _ = open_prefs_at(&mut h, 0);
    let save_btn = h.ctx.read_response(egui::Id::new("f43_appearance_save_preset")).expect("save preset button").rect;
    h.click(save_btn.center());
    let _ = h.settle(4);
    assert!(h.ctx.read_response(egui::Id::new("f43_appearance_preset_name")).is_some(), "preset name input is visible");
    assert!(h.ctx.wants_keyboard_input(), "preset name input has focus");

    h.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("lan".into()))]);
    h.idle();
    let key_ev = |pressed: bool| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![
        Event::Ime(ImeEvent::Preedit(String::new())),
        Event::Ime(ImeEvent::Commit("lan".into())),
        Event::Ime(ImeEvent::Disabled),
        key_ev(true),
        key_ev(false),
    ]);
    let _ = h.settle(3);
    assert!(h.ctx.read_response(egui::Id::new("f43_appearance_preset_name")).is_some(), "preset form stays open after IME commit Enter");
    assert!(h.ctx.wants_keyboard_input(), "preset name input still owns keyboard focus");
    assert_eq!(h.app.config.theme_user_presets.len(), 0, "IME commit Enter must not save a preset");
    // Escape also cancels cleanly (form is open, no IME composition anymore).
    h.tap(Key::Escape);
    let _ = h.settle(3);
    assert!(h.ctx.read_response(egui::Id::new("f43_appearance_preset_name")).is_none(), "later real Esc cancels the form");
    assert!(h.app.prefs_open, "first Esc only cancelled the preset form, not Preferences");
}

// ============================================================ timeline r9: restore choices, context menus, copy, prefs, window geometry

fn right_click(h: &mut H, p: Pos2) {
    let _ = h.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
    let _ = h.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
    let _ = h.settle(3);
}

#[test]
fn timeline_restore_choice_saves_snapshot_as_a_new_file_and_opens_it() {
    let root = work_root("timeline-as-new");
    std::fs::write(root.join("甲.md"), "旧稿\n").unwrap();
    std::fs::write(root.join("乙.md"), "乙稿\n").unwrap();
    Project::create(&root, "另存快照").unwrap();
    let store = HistoryStore::new(&root);
    let old_snap = store.create_file_snapshot("甲.md", "旧稿\n".as_bytes(), false, None).unwrap().unwrap();
    store.create_file_snapshot("甲.md", "新稿\n".as_bytes(), false, None).unwrap();
    std::fs::write(root.join("甲.md"), "新稿\n").unwrap();

    let mut h = H::new(1320.0, 860.0, "新稿\n");
    attach(&mut h, &root, "甲.md", "新稿\n");
    h.app.timeline_open = true;
    let out = h.settle(8);
    let area = timeline_window_rect(&h);
    let rows: Vec<Rect> = collect_text(&out).into_iter().filter(|p| p.text.starts_with("自动快照") && p.pos.x > area.left() + 250.0).map(|p| p.rect()).collect();
    assert_eq!(rows.len(), 2, "two snapshot rows listed");
    let older = rows.iter().max_by(|a, b| a.top().partial_cmp(&b.top()).unwrap()).unwrap().center();
    h.click(older);
    let out = h.settle(3);
    click_text(&mut h, &out, "恢复…");
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("恢复到快照 #") && txt.contains("另存为新文件") && txt.contains("覆盖原文件…"), "restore choice dialog:\n{txt}");
    click_text(&mut h, &out, "另存为新文件");
    let out = h.settle(6);
    let txt = all_text(&out);
    let short = old_snap.id.trim_start_matches('0');
    let new_name = format!("甲 (快照 {short}).md");
    let new_path = root.join(&new_name);
    assert!(new_path.is_file(), "snapshot saved as a new file beside the original: {new_name}\n{txt}");
    assert_eq!(std::fs::read_to_string(&new_path).unwrap(), "旧稿\n", "new file holds the snapshot version");
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), "新稿\n", "original file stays untouched");
    assert_eq!(store.file_snapshots("甲.md").unwrap().len(), 2, "saving as new file adds no snapshot of the original");
    assert_eq!(h.app.doc().path.as_deref(), Some(new_path.as_path()), "new snapshot file is opened in the editor");
    assert_eq!(h.doc_text(), "旧稿\n");
    assert!(!h.app.doc().dirty, "freshly created snapshot file is clean");
    assert!(txt.contains("已新建") && txt.contains(&new_name), "status names the created file:\n{txt}");
    let left_txt: String = collect_text(&out).into_iter().filter(|p| p.rect().intersects(Rect::from_min_max(area.min, Pos2::new(area.left() + 270.0, area.bottom())))).map(|p| p.text).collect::<Vec<_>>().join("\n");
    assert!(left_txt.contains(&new_name), "left tree lists the new snapshot file:\n{left_txt}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn timeline_context_menus_cover_snapshot_document_and_blank_area() {
    let root = work_root("timeline-menu");
    std::fs::write(root.join("甲.md"), "第一版\n").unwrap();
    std::fs::write(root.join("乙.md"), "乙稿\n").unwrap();
    Project::create(&root, "右键菜单").unwrap();
    let store = HistoryStore::new(&root);
    store.create_file_snapshot("甲.md", "第一版\n".as_bytes(), false, None).unwrap();
    store.create_file_snapshot("甲.md", "第一版\n改\n".as_bytes(), false, None).unwrap();
    let before: Vec<String> = store.file_snapshots("甲.md").unwrap().into_iter().map(|e| e.id).collect();

    let mut h = H::new(1320.0, 860.0, "第一版\n改\n");
    attach(&mut h, &root, "甲.md", "第一版\n改\n");
    h.app.timeline_open = true;
    let out = h.settle(8);
    let area = timeline_window_rect(&h);

    // 1) Snapshot row: right-click offers restore-as-new, overwrite and delete.
    let row = collect_text(&out).into_iter().find(|p| p.text.starts_with("自动快照") && p.pos.x > area.left() + 250.0).expect("snapshot row").rect().center();
    right_click(&mut h, row);
    let out = h.settle(2);
    let txt = all_text(&out);
    for want in ["恢复为新文件", "覆盖原文件…", "删除快照…"] {
        assert!(txt.contains(want), "snapshot context menu missing {want}:\n{txt}");
    }
    click_text(&mut h, &out, "覆盖原文件…");
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("覆盖原文件？") && txt.contains("保护快照"), "context menu overwrite goes through confirmation:\n{txt}");
    assert_eq!(store.file_snapshots("甲.md").unwrap().into_iter().map(|e| e.id).collect::<Vec<_>>(), before, "cancel path changes no snapshot");
    click_text(&mut h, &out, "取消");
    let out = h.settle(3);
    assert!(!all_text(&out).contains("覆盖原文件？"), "cancel closes overwrite confirmation");

    // 2) Document row: right-click selects it and offers create / restore latest.
    let doc_pos = collect_text(&out).into_iter().find(|p| p.text == "乙.md" && p.rect().intersects(Rect::from_min_max(area.min, Pos2::new(area.left() + 250.0, area.bottom())))).expect("乙.md in left tree").rect().center();
    right_click(&mut h, doc_pos);
    let out = h.settle(2);
    let txt = all_text(&out);
    assert!(txt.contains("建立快照") && txt.contains("恢复最新快照…"), "document context menu offers snapshot actions:\n{txt}");
    click_text(&mut h, &out, "建立快照");
    let out = h.settle(5);
    let txt = all_text(&out);
    assert!(txt.contains("已建立快照 #"), "document context menu creates a snapshot:\n{txt}");
    assert_eq!(store.file_snapshots("乙.md").unwrap().len(), 1, "snapshot created for the right-clicked document");
    assert_eq!(store.file_snapshots("甲.md").unwrap().len(), 2, "other document untouched");

    // 3) Blank area of the right column: right-click offers create / restore latest.
    let blank = Pos2::new(area.right() - 80.0, area.bottom() - 84.0);
    right_click(&mut h, blank);
    let out = h.settle(2);
    let txt = all_text(&out);
    assert!(txt.contains("建立快照") && txt.contains("恢复最新快照…"), "blank-area context menu offers snapshot actions:\n{txt}");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn prefs_snapshot_retention_uses_plain_names_and_help_explains_automatic_pruning() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    {
        let c = &mut h.app.config;
        c.timeline_enabled = true;
        c.timeline_max_mb = 64;
        c.timeline_keep_days = 7;
        c.timeline_keep_recent = 8;
    }
    let out = open_prefs_at(&mut h, 3);
    let txt = all_text(&out);
    for want in ["快照容量上限", "快照保留时间", "快照保留数量", "64 MB", "7 天", "8 个"] {
        assert!(txt.contains(want), "snapshot prefs missing {want}:\n{txt}");
    }
    for gone in ["自动版本保留", "最近自动版本", "自动大版本"] {
        assert!(!txt.contains(gone), "old retention wording should be gone: {gone}\n{txt}");
    }
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_timeline_help"))).expect("timeline help button").rect;
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("超过保留时间") && txt.contains("保留数量") && txt.contains("手动快照与保护点不自动清理"), "help explains which automatic snapshots get pruned:\n{txt}");
}

#[test]
fn workspace_session_roundtrips_window_geometry_and_project_switch_restores_it() {
    let root = work_root("session-geom");
    std::fs::write(root.join("甲.md"), "正文\n").unwrap();
    Project::create(&root, "窗口几何").unwrap();
    let stored = [120.0_f32, 80.0, 1180.0, 760.0];
    let s = orditex_gui::session::Session {
        tabs: vec![],
        active: 0,
        detached_geom: None,
        version: 1,
        sidebar_expanded: vec![],
        sidebar_open: Some(true),
        sidebar_width: None,
        sidebar_scroll: None,
        window_geom: Some(stored),
        window_maximized: Some(true),
    };
    orditex_gui::session::save_workspace(&root, &s).unwrap();
    let got = orditex_gui::session::load_workspace(&root).unwrap();
    assert_eq!(got.window_geom, Some(stored), "workspace keeps per-project window geometry");
    assert_eq!(got.window_maximized, Some(true));

    // Old workspace files without geometry fields still load.
    std::fs::write(orditex_gui::session::workspace_path(&root), r#"{"tabs":[],"active":0}"#).unwrap();
    let old = orditex_gui::session::load_workspace(&root).unwrap();
    assert!(old.window_geom.is_none() && old.window_maximized.is_none(), "missing geometry fields default to none");

    // Opening the project picks its stored geometry up and schedules it for the main window.
    orditex_gui::session::save_workspace(&root, &s).unwrap();
    let mut h = H::new(1320.0, 860.0, "正文\n");
    h.app.config.hot_exit = orditex_gui::config::HotExit::OnExitAndWindowClose;
    h.app.hot_exit = true;
    h.app.project = Some(Project::open(&root).unwrap());
    h.app.track_project_window(&h.ctx);
    assert_eq!(h.app.last_normal_geom, Some(stored), "project geometry loaded when the project becomes active");
    assert!(h.app.geom_apply_wait > 0 && h.app.pending_win_geom.is_none(), "restore command was sent to the main window and capture waits for the resize");

    // Saving the workspace keeps that geometry for the project.
    let _ = h.settle(1);
    h.app.save_session();
    let saved = orditex_gui::session::load_workspace(&root).unwrap();
    assert_eq!(saved.window_geom, Some(stored), "workspace save keeps the restored geometry instead of overwriting it before the resize lands");

    // The layout preference off: geometry is preserved but never restored.
    let mut h2 = H::new(1320.0, 860.0, "正文\n");
    h2.app.config.hot_exit = orditex_gui::config::HotExit::OnExit;
    h2.app.hot_exit = true;
    h2.app.project = Some(Project::open(&root).unwrap());
    h2.app.track_project_window(&h2.ctx);
    assert!(h2.app.pending_win_geom.is_none(), "geometry is only restored when window layout saving is on");
    assert_eq!(h2.app.last_normal_geom, None);
    // File mode has its own global geometry in config.json: any file / welcome window uses it.
    let file_geom = [200.0_f32, 140.0, 900.0, 700.0];
    let mut hf = H::new(1320.0, 860.0, "正文\n");
    hf.app.config.hot_exit = orditex_gui::config::HotExit::OnExitAndWindowClose;
    hf.app.hot_exit = true;
    hf.app.config.file_window_geom = Some(file_geom);
    hf.app.config.file_window_maximized = true;
    assert!(hf.app.project.is_none(), "file mode has no active project");
    hf.app.track_project_window(&hf.ctx);
    assert_eq!(hf.app.last_normal_geom, Some(file_geom), "file-mode geometry comes from config for any opened file");
    assert!(hf.app.win_geom_file_ready && hf.app.geom_apply_wait > 0, "file-mode layout restore is scheduled");
    let moved = [64.0_f32, 48.0, 960.0, 640.0];
    hf.app.last_normal_geom = Some(moved);
    hf.app.last_win_maximized = false;
    hf.app.persist_file_window_geometry();
    assert_eq!(hf.app.config.file_window_geom, Some(moved), "file-mode geometry is written to config");
    assert!(!hf.app.config.file_window_maximized, "maximized flag is updated too");
    // Same preference gate as project mode: OnExit saves sessions but not window layout.
    let mut hf2 = H::new(1320.0, 860.0, "正文\n");
    hf2.app.config.hot_exit = orditex_gui::config::HotExit::OnExit;
    hf2.app.hot_exit = true;
    hf2.app.config.file_window_geom = Some(file_geom);
    hf2.app.track_project_window(&hf2.ctx);
    assert!(hf2.app.pending_win_geom.is_none() && hf2.app.last_normal_geom.is_none(), "file geometry is not restored when layout saving is off");
    // Opening a project from file mode first persists the file-mode geometry.
    let mut hf3 = H::new(1320.0, 860.0, "正文\n");
    hf3.app.config.hot_exit = orditex_gui::config::HotExit::OnExitAndWindowClose;
    hf3.app.hot_exit = true;
    hf3.app.track_project_window(&hf3.ctx);
    hf3.app.last_normal_geom = Some(moved);
    hf3.app.last_win_maximized = false;
    hf3.app.config.file_window_geom = None;
    hf3.app.project = Some(Project::open(&root).unwrap());
    hf3.app.track_project_window(&hf3.ctx);
    assert_eq!(hf3.app.config.file_window_geom, Some(moved), "leaving file mode for a project keeps the file-mode layout in config");
    assert_eq!(hf3.app.last_normal_geom, Some(stored), "the project still gets its own stored layout");
    let _ = std::fs::remove_dir_all(&root);
}
