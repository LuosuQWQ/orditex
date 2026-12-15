//! F-31 欢迎页：空白起始页上的五张稿纸样张，点一张就开始写。
//!
//! 版式立意（frontend-design skill + docs/42 的安静稿纸）：
//! - 颜色：只用 `theme` 令牌。纸面 `paper`，样张是比纸略深的 `surface`；横格用
//!   `line_soft` 朝 `ink_faint` 揉一点出来的铅笔线；悬停只换到 `hover` 并让横格吃墨，
//!   焦点框用 `ink`。没有任何字面色值。
//! - 字体：沿用现有比例字体与 `bold` 字族。大标题 30pt 粗体承载个性；副标题 13.5pt；
//!   样张里真的把模板的 H1 和两行原文排在 13pt 粗体 + 11pt 正文的横格上；模板名 15pt 粗体，
//!   一句说明 11.5pt。
//! - 版式：左对齐的一栏稿纸页。上面大标题 + 一句短副标题；中间是模板样张区，按可用宽度
//!   3/4/5/2/1 列自动排；下面一条安静的文字入口（打开文件、命令面板），有最近工程时列在样张之后。
//!   样张区独立滚动：820x520 默认窗一屏放下五张，更小的窗（如 640x420）可滚轮/拖滚动条。
//! - 原则：一屏只记一个东西——五张带横格的稿纸样张（空白那张只有空横格）。不套圆角卡片、
//!   不落阴影、不抬升、不加图标和编号；悬停只让纸色深一格、横格变清楚一点。
//!
//! 入口：`draw(ui, rect, app)` 在 `LumenApp::draw_window` 里替代 `ui::editor::draw`。
//! 返回值 `true` = 这帧仍是欢迎页；`false` = 刚敲了字，调用方本帧就接着画编辑区（输入不丢）。
//! 点中样张调 `app.new_doc_from_template(kind)`；点页脚调打开文件 / 命令面板；最近工程调 `open_recent`。

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Rect, Sense, Vec2};

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::templates::TemplateKind;
use crate::theme;
use crate::ui::a11y;

// ============================================================ 版式常量（pt）

/// 内容栏最大宽度：宽屏时居中，不让一行拉得太长
const MAX_CONTENT_W: f32 = 1000.0;
/// 一张样张至少这么宽；窄于它就少排一列
const CARD_MIN_W: f32 = 164.0;
const CARD_GAP: f32 = 14.0;
const CARD_PAD_X: f32 = 14.0;
const CARD_PAD_TOP: f32 = 11.0;
const CARD_PAD_BOTTOM: f32 = 11.0;
/// 样张横格与模板名之间
const PREVIEW_GAP: f32 = 9.0;
/// 模板名与一句说明之间
const NAME_GAP: f32 = 2.0;
const FOOTER_H: f32 = 28.0;
const LINK_PAD_X: f32 = 8.0;
const LINK_GAP: f32 = 10.0;
const RECENT_ROW_H: f32 = 24.0;
const RECENT_GAP: f32 = 24.0;
const SCROLL_ID: &str = "welcome";

// ============================================================ 文案（中英两套，纯函数）

pub fn title_text(zh: bool) -> &'static str {
    if zh { "先铺一张稿纸" } else { "Start with a fresh sheet" }
}

pub fn subtitle_text(zh: bool) -> &'static str {
    if zh {
        "挑一个样子起笔，里面的字都可以改。"
    } else {
        "Pick a starting point. Every word can be changed."
    }
}

pub fn open_label(zh: bool) -> &'static str {
    if zh { "打开文件…" } else { "Open file…" }
}

pub fn palette_label(zh: bool) -> &'static str {
    if zh { "命令面板" } else { "Command palette" }
}

pub fn recent_label(zh: bool) -> &'static str {
    if zh { "最近打开" } else { "Recent projects" }
}

/// 读屏名字：模板名 + 一句说明（整张样张是一个按钮）。
pub fn card_a11y_name(kind: TemplateKind, zh: bool) -> String {
    let lang = if zh { Lang::Zh } else { Lang::En };
    if zh {
        format!("{}：{}", kind.name(lang), kind.blurb(lang))
    } else {
        format!("{}: {}", kind.name(lang), kind.blurb(lang))
    }
}

// ============================================================ 状态（挂在 LumenApp 上；用例与截图脚本读它）

/// 欢迎页的滚动状态与本帧热区。挂在 `LumenApp::welcome` 上：内容布局是纯函数，但滚动偏移
/// 要跨帧记住；热区留给无头用例做真实点击与断言。
#[derive(Clone, Debug)]
pub struct WelcomeState {
    /// 样张区滚动偏移（pt），0 = 顶部
    pub scroll: f32,
    /// 本帧内容总高（样张 + 最近工程）
    pub content_h: f32,
    /// 本帧样张区的可视矩形（屏幕坐标）。内容比它高就能滚
    pub view: Rect,
    /// 本帧可见的模板卡热区：(模板, 屏幕矩形)。滚出可视区的卡不在列表里；
    /// 部分可见时矩形裁到可视区里（点它只会点中看得见的那部分）
    pub template_hits: Vec<(TemplateKind, Rect)>,
    /// 页脚「打开文件」的热区
    pub open_hit: Rect,
    /// 页脚「命令面板」的热区
    pub palette_hit: Rect,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self {
            scroll: 0.0,
            content_h: 0.0,
            view: Rect::NOTHING,
            template_hits: Vec::new(),
            open_hit: Rect::NOTHING,
            palette_hit: Rect::NOTHING,
        }
    }
}

impl WelcomeState {
    /// 某个模板这一帧的可见热区（没画出来就是 `None`）。
    pub fn hit(&self, kind: TemplateKind) -> Option<Rect> {
        self.template_hits.iter().find(|(k, _)| *k == kind).map(|(_, r)| *r)
    }
}

// ============================================================ 字体

fn display_font() -> egui::FontId {
    egui::FontId::new(30.0, egui::FontFamily::Name("bold".into()))
}
fn subtitle_font() -> egui::FontId {
    egui::FontId::new(13.5, egui::FontFamily::Proportional)
}
fn card_title_font() -> egui::FontId {
    egui::FontId::new(15.0, egui::FontFamily::Name("bold".into()))
}
fn card_blurb_font() -> egui::FontId {
    egui::FontId::new(11.5, egui::FontFamily::Proportional)
}
fn specimen_title_font(px: f32) -> egui::FontId {
    egui::FontId::new(px, egui::FontFamily::Name("bold".into()))
}
fn specimen_body_font() -> egui::FontId {
    egui::FontId::new(11.0, egui::FontFamily::Proportional)
}
fn link_font() -> egui::FontId {
    egui::FontId::new(12.5, egui::FontFamily::Proportional)
}
fn hint_font() -> egui::FontId {
    egui::FontId::new(11.5, egui::FontFamily::Proportional)
}
fn recent_font() -> egui::FontId {
    egui::FontId::new(12.5, egui::FontFamily::Proportional)
}
fn recent_path_font() -> egui::FontId {
    egui::FontId::new(11.0, egui::FontFamily::Proportional)
}

// ============================================================ 纯布局

/// 给定内容栏宽度，一行排几张样张：够宽就 5 张一排，窄下来依次 4/3/2/1 列。
pub fn columns_for(content_w: f32) -> usize {
    let n = ((content_w + CARD_GAP) / (CARD_MIN_W + CARD_GAP)).floor();
    (n as i32).clamp(1, TemplateKind::ALL.len() as i32) as usize
}

/// 单行文字放不下时截断并加省略号（只在很窄的卡片里才用得到）。
fn fit_ellipsis(p: &egui::Painter, text: &str, font: &egui::FontId, max_w: f32) -> String {
    if text.is_empty()
        || p.layout_no_wrap(text.to_string(), font.clone(), theme::ink()).size().x <= max_w
    {
        return text.to_string();
    }
    let idx: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    for k in (0..idx.len()).rev() {
        let mut s = text[..idx[k]].to_string();
        s.push('…');
        if p.layout_no_wrap(s.clone(), font.clone(), theme::ink()).size().x <= max_w {
            return s;
        }
    }
    "…".to_string()
}

/// 样张文字排好版后的统一尺寸（同一帧所有样张等高，横格才对得齐）。
struct CardMetrics {
    card_w: f32,
    card_h: f32,
    cols: usize,
    grid_h: f32,
    preview_h: f32,
    title_row_h: f32,
    body_row_h: f32,
    max_name_h: f32,
    spec_title_font: egui::FontId,
}

fn measure(ui: &egui::Ui, lang: Lang, content_w: f32) -> CardMetrics {
    let p = ui.painter();
    let cols = columns_for(content_w);
    let card_w = ((content_w - CARD_GAP * (cols as f32 - 1.0)) / cols as f32).max(1.0);
    let inner_w = (card_w - CARD_PAD_X * 2.0).max(1.0);

    // 样张大标题的字号：从 13pt 起，若这一语言里有标题放不下就整体缩到放得下（最小 10.5pt）；再不行才省略
    let mut title_px = 10.5_f32;
    for step in 0..=10 {
        let px = 13.0 - 0.25 * step as f32;
        let f = specimen_title_font(px);
        let all_fit = TemplateKind::ALL.iter().all(|k| {
            let t = k.specimen(lang).title;
            t.is_empty() || p.layout_no_wrap(t.to_string(), f.clone(), theme::ink()).size().x <= inner_w
        });
        if all_fit {
            title_px = px;
            break;
        }
    }
    let spec_title_font = specimen_title_font(title_px);
    let title_row_h = ui.ctx().fonts(|f| f.row_height(&spec_title_font));
    let body_row_h = ui.ctx().fonts(|f| f.row_height(&specimen_body_font()));
    let preview_h = title_row_h + 2.0 * body_row_h;

    let mut max_name_h = 0.0_f32;
    let mut max_blurb_h = 0.0_f32;
    for kind in TemplateKind::ALL.iter().copied() {
        let ng = p.layout(kind.name(lang).to_string(), card_title_font(), theme::ink(), inner_w);
        let bg = p.layout(kind.blurb(lang).to_string(), card_blurb_font(), theme::ink_dim(), inner_w);
        max_name_h = max_name_h.max(ng.size().y);
        max_blurb_h = max_blurb_h.max(bg.size().y);
    }
    let card_h = (CARD_PAD_TOP + preview_h + PREVIEW_GAP + max_name_h + NAME_GAP + max_blurb_h + CARD_PAD_BOTTOM).ceil();
    let rows = (TemplateKind::ALL.len() + cols - 1) / cols;
    let grid_h = rows as f32 * card_h + (rows as f32 - 1.0).max(0.0) * CARD_GAP;
    CardMetrics { card_w, card_h, cols, grid_h, preview_h, title_row_h, body_row_h, max_name_h, spec_title_font }
}

// ============================================================ 画：一张样张

/// 一张稿纸样张：纸色底 + 三根横格（大标题一格、正文两格）+ 模板名 + 一句说明。
/// 悬停/按下只换底色和横格的墨色；键盘焦点加一圈细墨线。没有阴影、没有圆角、没有位移。
fn paint_card(
    p: &egui::Painter,
    card: Rect,
    kind: TemplateKind,
    lang: Lang,
    m: &CardMetrics,
    hovered: bool,
    pressed: bool,
    focused: bool,
) {
    let fill = if pressed {
        theme::accent_sel()
    } else if hovered {
        theme::hover()
    } else {
        theme::surface()
    };
    p.rect_filled(card, egui::Rounding::ZERO, fill);

    let lit = hovered || pressed || focused;
    let ink_mix = if pressed { 0.72 } else if lit { 0.60 } else { 0.28 };
    let rule = theme::mix(theme::line_soft(), theme::ink_faint(), ink_mix);

    let inner_l = card.left() + CARD_PAD_X;
    let inner_r = card.right() - CARD_PAD_X;
    let inner_w = (inner_r - inner_l).max(1.0);
    let top = card.top() + CARD_PAD_TOP;

    // 三根横格：位置 = 大标题行底、两行小字各自的行底
    let y0 = top + m.title_row_h;
    let y1 = y0 + m.body_row_h;
    let y2 = y1 + m.body_row_h;
    for y in [y0, y1, y2] {
        p.hline(inner_l..=inner_r, y, egui::Stroke::new(1.0_f32, rule));
    }

    // 样张文字：模板里真实的大标题 + 两行原文（空白模板什么字都不写，只剩空横格）
    let spec = kind.specimen(lang);
    if !spec.title.is_empty() {
        let title = fit_ellipsis(p, spec.title, &m.spec_title_font, inner_w);
        let g = p.layout_no_wrap(title, m.spec_title_font.clone(), theme::ink());
        p.galley(egui::pos2(inner_l, top), g, theme::ink());
    }
    let body_font = specimen_body_font();
    for (i, line) in spec.lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let txt = fit_ellipsis(p, line, &body_font, inner_w);
        let g = p.layout_no_wrap(txt, body_font.clone(), theme::ink_dim());
        let y = y0 + i as f32 * m.body_row_h;
        p.galley(egui::pos2(inner_l, y), g, theme::ink_dim());
    }

    // 模板名 + 一句人话说明
    let name_y = top + m.preview_h + PREVIEW_GAP;
    let name_g = p.layout(kind.name(lang).to_string(), card_title_font(), theme::ink(), inner_w);
    p.galley(egui::pos2(inner_l, name_y), name_g, theme::ink());
    let blurb_y = name_y + m.max_name_h + NAME_GAP;
    let blurb_g = p.layout(kind.blurb(lang).to_string(), card_blurb_font(), theme::ink_dim(), inner_w);
    p.galley(egui::pos2(inner_l, blurb_y), blurb_g, theme::ink_dim());

    if focused {
        p.rect_stroke(
            card.shrink(0.75),
            egui::Rounding::ZERO,
            egui::Stroke::new(1.5_f32, theme::ink()),
        );
    }
}

// ============================================================ 画：页脚文字入口

fn link_width(p: &egui::Painter, label: &str, shortcut: &str, show_shortcut: bool) -> f32 {
    let lw = p.layout_no_wrap(label.to_string(), link_font(), theme::ink()).size().x;
    let sw = if show_shortcut {
        6.0 + p.layout_no_wrap(shortcut.to_string(), hint_font(), theme::ink_faint()).size().x
    } else {
        0.0
    };
    LINK_PAD_X * 2.0 + lw + sw
}

/// 安静的文字入口：平时是墨灰字；悬停变墨色并出一道莫兰迪下横线（和回收站的文字按钮同一手法）；
/// 键盘焦点加细墨线框。返回是否被点/被回车空格激活。
fn draw_link(
    ui: &egui::Ui,
    p: &egui::Painter,
    rect: Rect,
    label: &str,
    shortcut: &str,
    show_shortcut: bool,
    id: egui::Id,
    a11y_name: &str,
) -> bool {
    let resp = a11y::interact(ui, rect, id, Sense::click(), Role::Button, a11y_name);
    let hot = resp.hovered() || resp.is_pointer_button_down_on();
    let focused = resp.has_focus();
    let color = if hot || focused { theme::ink() } else { theme::ink_dim() };
    let g = p.layout_no_wrap(label.to_string(), link_font(), color);
    let x = rect.left() + LINK_PAD_X;
    let y = rect.center().y - g.size().y * 0.5;
    p.galley(egui::pos2(x, y), g.clone(), color);
    if show_shortcut {
        let sg = p.layout_no_wrap(shortcut.to_string(), hint_font(), theme::ink_faint());
        let sx = x + g.size().x + 6.0;
        let sy = rect.center().y - sg.size().y * 0.5;
        p.galley(egui::pos2(sx, sy), sg, theme::ink_faint());
    }
    if hot {
        let ly = y + g.size().y + 0.5;
        p.rect_filled(
            Rect::from_min_size(egui::pos2(x, ly), Vec2::new(g.size().x, 1.5)),
            egui::Rounding::same(0.75),
            theme::morandi(0),
        );
    }
    if focused {
        p.rect_stroke(
            rect.shrink(0.5),
            egui::Rounding::same(theme::RADIUS_SMALL),
            egui::Stroke::new(1.5_f32, theme::ink()),
        );
    }
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// 当前焦点是不是落在欢迎页自己的某个可点控件上。
fn welcome_control_focused(ui: &egui::Ui, recent_count: usize) -> bool {
    let Some(id) = ui.ctx().memory(|m| m.focused()) else {
        return false;
    };
    if id == egui::Id::new("f31_welcome_open") || id == egui::Id::new("f31_welcome_palette") {
        return true;
    }
    if TemplateKind::ALL.iter().any(|k| id == egui::Id::new(("f31_template", k.id()))) {
        return true;
    }
    (0..recent_count.min(5)).any(|i| id == egui::Id::new(("f31_welcome_recent", i)))
}

// ============================================================ 画：整页

/// 画欢迎页（只应在 `show_welcome && 空 && !palette_open` 时调用）。
///
/// 返回 `true`：这帧归欢迎页，调用方不要再调 `ui::editor::draw`；
/// 返回 `false`：刚收到打字/回车/空格/退格/粘贴，`show_welcome` 已置 false，调用方本帧接着画编辑区。
pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut LumenApp) -> bool {
    app.last_editor_rect = rect;
    // 焦点正停在欢迎页自己的某个控件上（Tab 走到的样张 / 页脚入口 / 最近工程）吗？
    // 是的话，回车与空格是「按下这个控件」（egui 对聚焦的 Sense::click 控件合成主点击），
    // 不能当成「想开始打字」把欢迎页收掉——否则键盘用户永远点不开样张。
    let on_control = welcome_control_focused(ui, app.recent.len().min(5));
    // 和旧欢迎页一样的判定：随便敲一个字就当场进编辑态，这一帧的输入照常落进正文。
    // 只读事件，不 consume。
    let typing = ui.input(|i| {
        i.events.iter().any(|e| match e {
            egui::Event::Text(t) => !t.is_empty(),
            egui::Event::Key { pressed: true, key, .. } => match key {
                egui::Key::Enter | egui::Key::Space => !on_control,
                egui::Key::Backspace => true,
                _ => false,
            },
            egui::Event::Paste(t) => !t.is_empty(),
            _ => false,
        })
    });
    if typing {
        app.doc_mut().show_welcome = false;
        // 离开欢迎页：滚动与热区都属于上一份画面
        app.welcome = WelcomeState::default();
        return false;
    }

    let lang = app.lang;
    let zh = lang == Lang::Zh;
    if rect.width() < 120.0 || rect.height() < 96.0 {
        // 极端小窗：不画，但不 panic、也不留半截热区
        app.welcome.template_hits.clear();
        app.welcome.open_hit = Rect::NOTHING;
        app.welcome.palette_hit = Rect::NOTHING;
        app.welcome.view = Rect::NOTHING;
        app.welcome.content_h = 0.0;
        return true;
    }

    let page = ui.painter_at(rect);
    page.rect_filled(rect, egui::Rounding::ZERO, theme::paper());

    // ---- 版心：宽窗居中限宽；窄窗收边距 ----
    let narrow = rect.width() < 520.0;
    let pad_x = if narrow { 24.0 } else { 44.0 };
    let short = rect.height() < 420.0;
    let top_pad = if short { 20.0 } else { 26.0 };
    let content_w = (rect.width() - pad_x * 2.0).clamp(0.0, MAX_CONTENT_W);
    let left = rect.left() + (rect.width() - content_w) * 0.5;
    let right = left + content_w;

    // ---- 天头：大标题 + 一句短副标题（左对齐，字就是界面）----
    let title_g = page.layout(title_text(zh).to_string(), display_font(), theme::ink(), content_w.max(1.0));
    let title_y = rect.top() + top_pad;
    page.galley(egui::pos2(left, title_y), title_g.clone(), theme::ink());
    let sub_y = title_y + title_g.size().y + 4.0;
    let sub_g = page.layout(subtitle_text(zh).to_string(), subtitle_font(), theme::ink_dim(), content_w.max(1.0));
    page.galley(egui::pos2(left, sub_y), sub_g.clone(), theme::ink_dim());
    let header_bottom = sub_y + sub_g.size().y;

    // ---- 页脚固定在底边：打开文件… / 命令面板（新入口之外的那两条老路）----
    let footer_y = rect.bottom() - 10.0 - FOOTER_H;
    let show_footer = footer_y > header_bottom + 4.0 && content_w >= 120.0;
    let view_top = header_bottom + if short { 12.0 } else { 16.0 };
    let view_bottom = if show_footer { (footer_y - 8.0).max(view_top) } else { (rect.bottom() - 6.0).max(view_top) };
    let view = Rect::from_min_max(egui::pos2(left, view_top), egui::pos2(right, view_bottom));

    let m = measure(ui, lang, content_w);
    let recents: Vec<crate::session::RecentProject> = app.recent.iter().take(5).cloned().collect();
    let recent_label_h = if recents.is_empty() { 0.0 } else { ui.ctx().fonts(|f| f.row_height(&hint_font())) };
    let recent_block_h = if recents.is_empty() {
        0.0
    } else {
        RECENT_GAP + recent_label_h + 2.0 + recents.len() as f32 * RECENT_ROW_H
    };
    let content_h = m.grid_h + recent_block_h;

    // ---- 滚动：偏移记在 app 上；滚轮（指针在样张区或滚动条上）与拖动滚动条都走 theme 的细条 ----
    let max_scroll = (content_h - view.height()).max(0.0);
    let mut scroll = app.welcome.scroll.clamp(0.0, max_scroll);
    let track = Rect::from_min_size(
        egui::pos2((right + 6.0).min(rect.right() - 10.0), view.top()),
        Vec2::new(10.0, view.height()),
    );
    let wheel_zone = Rect::from_min_max(view.min, egui::pos2(track.right().max(view.right()), view.bottom()));
    let pointer_here = ui.rect_contains_pointer(wheel_zone)
        || ui.input(|i| i.pointer.interact_pos().map(|q| wheel_zone.contains(q)).unwrap_or(false));
    if pointer_here && max_scroll > 0.0 {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            scroll = (scroll - dy).clamp(0.0, max_scroll);
        }
    }
    if view.height() > 1.0 && content_w > 0.0 {
        scroll = crate::ui::scroll::vertical(ui, track, content_h, view.height(), scroll, SCROLL_ID);
    }
    scroll = scroll.clamp(0.0, max_scroll);

    app.welcome.scroll = scroll;
    app.welcome.content_h = content_h;
    app.welcome.view = view;
    app.welcome.template_hits.clear();
    app.welcome.open_hit = Rect::NOTHING;
    app.welcome.palette_hit = Rect::NOTHING;

    // ---- 样张区：裁剪到可视区画，热区也裁到可视区 ----
    let pv = ui.painter_at(view);
    let content_top = view.top() - scroll;
    let mut picked: Option<TemplateKind> = None;
    for (i, kind) in TemplateKind::ALL.iter().copied().enumerate() {
        let row = i / m.cols;
        let col = i % m.cols;
        let x = left + col as f32 * (m.card_w + CARD_GAP);
        let y = content_top + row as f32 * (m.card_h + CARD_GAP);
        let card = Rect::from_min_size(egui::pos2(x, y), Vec2::new(m.card_w, m.card_h));
        let hit = card.intersect(view);
        if hit.width() < 1.0 || hit.height() < 1.0 {
            continue;
        }
        let id = egui::Id::new(("f31_template", kind.id()));
        let resp = a11y::interact(ui, hit, id, Sense::click(), Role::Button, card_a11y_name(kind, zh));
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let focused = resp.has_focus();
        paint_card(&pv, card, kind, lang, &m, hovered, pressed, focused);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        app.welcome.template_hits.push((kind, hit));
        if resp.clicked() {
            picked = Some(kind);
        }
    }

    // ---- 样张之后：最近打开过的工程（有才画；最多 5 条）----
    let mut recent_pick: Option<String> = None;
    if !recents.is_empty() && content_w > 0.0 {
        let rec_top = content_top + m.grid_h + RECENT_GAP;
        let label_g = pv.layout(recent_label(zh).to_string(), hint_font(), theme::ink_faint(), content_w.max(1.0));
        pv.galley(egui::pos2(left, rec_top), label_g, theme::ink_faint());
        let row_w = content_w.min(460.0);
        let mut ry = rec_top + recent_label_h + 2.0;
        for (i, r) in recents.iter().enumerate() {
            let row = Rect::from_min_size(egui::pos2(left, ry), Vec2::new(row_w, RECENT_ROW_H));
            let hit = row.intersect(view);
            if hit.width() >= 1.0 && hit.height() >= 1.0 {
                let title = if r.title.is_empty() { r.path.clone() } else { r.title.clone() };
                let name = if zh {
                    format!("打开最近工程：{title}")
                } else {
                    format!("Open recent project: {title}")
                };
                let resp = a11y::interact(
                    ui,
                    hit,
                    egui::Id::new(("f31_welcome_recent", i)),
                    Sense::click(),
                    Role::Button,
                    name,
                );
                let hot = resp.hovered() || resp.has_focus();
                if hot {
                    pv.rect_filled(row, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.has_focus() {
                    pv.rect_stroke(
                        row.shrink(0.5),
                        egui::Rounding::same(theme::RADIUS_SMALL),
                        egui::Stroke::new(1.5_f32, theme::ink()),
                    );
                }
                // 标题在左、路径靠右淡出；太长交给 clip，不自己算字符宽度
                pv.with_clip_rect(view).text(
                    egui::pos2(row.left() + 8.0, row.center().y),
                    Align2::LEFT_CENTER,
                    &title,
                    recent_font(),
                    theme::ink(),
                );
                if !r.title.is_empty() {
                    let clip = Rect::from_min_max(
                        egui::pos2(row.left() + row_w * 0.45, row.top()),
                        egui::pos2(row.right() - 6.0, row.bottom()),
                    );
                    pv.with_clip_rect(clip.intersect(view)).text(
                        egui::pos2(row.right() - 6.0, row.center().y),
                        Align2::RIGHT_CENTER,
                        &r.path,
                        recent_path_font(),
                        // 悬停底色上 ink_faint 只有 4.25:1，换 ink_dim（5.28:1）保住正文 4.5:1
                        if hot { theme::ink_dim() } else { theme::ink_faint() },
                    );
                }
                if resp.clicked() {
                    recent_pick = Some(r.path.clone());
                }
            }
            ry += RECENT_ROW_H;
        }
    }

    // ---- 页脚：两条文字入口 + 快捷键 ----
    let mut open_clicked = false;
    let mut palette_clicked = false;
    if show_footer {
        let probe = ui.painter();
        let mut show_sc = content_w >= 320.0;
        let mut w_open = link_width(probe, open_label(zh), "Ctrl+O", show_sc);
        let mut w_pal = link_width(probe, palette_label(zh), "Ctrl+K", show_sc);
        if w_open + LINK_GAP + w_pal > content_w {
            show_sc = false;
            w_open = link_width(probe, open_label(zh), "Ctrl+O", false);
            w_pal = link_width(probe, palette_label(zh), "Ctrl+K", false);
        }
        let footer_p = ui.painter_at(Rect::from_min_max(
            egui::pos2(left, footer_y),
            egui::pos2(right, footer_y + FOOTER_H),
        ));
        let r_open = Rect::from_min_size(
            egui::pos2(left, footer_y),
            Vec2::new(w_open.min(content_w), FOOTER_H),
        );
        let r_pal = Rect::from_min_size(
            egui::pos2((left + w_open + LINK_GAP).min(right), footer_y),
            Vec2::new(w_pal.min((right - (left + w_open + LINK_GAP)).max(0.0)), FOOTER_H),
        );
        if r_open.width() >= 1.0 {
            app.welcome.open_hit = r_open;
            open_clicked = draw_link(ui, &footer_p, r_open, open_label(zh), "Ctrl+O", show_sc, egui::Id::new("f31_welcome_open"), open_label(zh));
        }
        if r_pal.width() >= 24.0 {
            app.welcome.palette_hit = r_pal;
            palette_clicked = draw_link(ui, &footer_p, r_pal, palette_label(zh), "Ctrl+K", show_sc, egui::Id::new("f31_welcome_palette"), palette_label(zh));
        }
    }

    // ---- 动作放在最后：画完、记完热区再动文档，避免本帧剩下的绘制读到半改的状态 ----
    if let Some(kind) = picked {
        app.new_doc_from_template(kind);
        return true;
    }
    if let Some(path) = recent_pick {
        app.open_recent(&path);
        return true;
    }
    if open_clicked {
        app.open_file_public(ui.ctx());
        return true;
    }
    if palette_clicked {
        // 和 Ctrl+K 同一套状态：打开即聚焦、刚打开的这一下点击不算「点外面」
        app.palette_open = true;
        app.palette_query.clear();
        app.palette_index = 0;
        app.palette_focus_pending = true;
        app.palette_just_opened = true;
        app.palette_armed = false;
        return true;
    }
    true
}
