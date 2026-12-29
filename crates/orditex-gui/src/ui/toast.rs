//! 提示条：**错误必须让人看见，但必须符合纸墨色与完整可读**。
//! 批 C：错误不再深红底白字；暖纸墨底 + alert 朱/陶土色仅用于左侧 3px 竖条、1px 细边、矢量 ! 图标；
//! 宽度按真实 galley 测量，过长自动换行、高度自适应，close × 矢量且命中为最终矩形。

use eframe::egui::{self, Color32};
use crate::theme;

pub const TOAST_FONT_PX: f32 = 12.5;
pub const TOAST_PAD_X: f32 = 16.0;
pub const TOAST_PAD_Y: f32 = 8.0;
pub const TOAST_MIN_H: f32 = 30.0;
pub const TOAST_GAP: f32 = 6.0;
/// 文本右侧为 close 命中(18) + 间距预留；文字绝不进入关闭区。
pub const TOAST_CLOSE_ZONE: f32 = 34.0;
pub const TOAST_ERR_ICON_W: f32 = 14.0;
pub const TOAST_ERR_ICON_GAP: f32 = 8.0;

/// 一条提示。`until` 是 egui 的时间戳，过了就自动消失。
#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub until: f64,
    pub error: bool,
    /// 创建时刻：只用于入场渐显/上浮 160ms 的稳定动画 id，不改变停留/过期逻辑。
    pub born: f64,
}

impl Toast {
    pub fn error(text: impl Into<String>, now: f64) -> Self {
        Self { text: text.into(), until: now + 8.0, error: true, born: now }
    }
    pub fn info(text: impl Into<String>, now: f64) -> Self {
        Self { text: text.into(), until: now + 3.5, error: false, born: now }
    }
    /// 可在首帧 `ui()` 之前入队的中性提示：过期时间推迟到第一次绘制结算时再起算，避免 `ui_now` 未更新导致秒过期。
    pub fn info_deferred(text: impl Into<String>) -> Self {
        Self { text: text.into(), until: f64::INFINITY, error: false, born: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastColors {
    pub bg: Color32,
    pub border: Color32,
    pub bar: Option<Color32>,
    pub text: Color32,
    pub icon: Option<Color32>,
    pub close: Color32,
    pub close_hover: Color32,
}

/// 纸墨体系配色（唯一来源，测试与绘制共用）：错误=暖纸底 + alert 克制的边/条/图标 + ink 正文，无白字无深红大底。
pub fn toast_colors(error: bool) -> ToastColors {
    if error {
        ToastColors { bg: theme::paper(), border: theme::alert(), bar: Some(theme::alert()), text: theme::ink(), icon: Some(theme::alert()), close: theme::ink_dim(), close_hover: theme::ink() }
    } else {
        ToastColors { bg: theme::surface_2(), border: theme::line_soft(), bar: None, text: theme::ink(), icon: None, close: theme::ink_dim(), close_hover: theme::ink() }
    }
}

pub fn toast_font() -> egui::FontId { egui::FontId::new(TOAST_FONT_PX, egui::FontFamily::Proportional) }

/// 以真实字体 galley 排版（颜色用最终主题 ink），wrap_width 为正文可用宽；超出即换行，不裁字。
pub fn layout_toast_text(ctx: &egui::Context, text: &str, error: bool, wrap_width: f32) -> std::sync::Arc<egui::Galley> {
    let color = toast_colors(error).text;
    ctx.fonts(|f| f.layout(text.to_string(), toast_font(), color, wrap_width.max(24.0)))
}

/// 一条 toast 的最终几何（不随入场 dy）：rect、文字 galley、close 命中矩形、文字起点相对 rect。
pub struct ToastLayout {
    pub rect: egui::Rect,
    pub galley: std::sync::Arc<egui::Galley>,
    pub close_hit: egui::Rect,
    pub text_pos: egui::Pos2,
    pub error: bool,
}

/// 纯布局：给定屏幕、底部 y、文本与错误态，按实际 galley 测量宽高（单行尽量完整；过长按 screen.width()-80 换行并自适应高）。
pub fn layout_toast(ctx: &egui::Context, text: &str, error: bool, screen: egui::Rect, bottom_y: f32) -> ToastLayout {
    let colors = toast_colors(error);
    let max_w = (screen.width() - 80.0).max(220.0);
    let left_inset = TOAST_PAD_X + if error { TOAST_ERR_ICON_W + TOAST_ERR_ICON_GAP } else { 0.0 };
    let max_content = (max_w - left_inset - TOAST_CLOSE_ZONE).max(80.0);
    let natural = ctx.fonts(|f| f.layout_no_wrap(text.to_string(), toast_font(), colors.text)).size().x;
    let content_target = natural.ceil().min(max_content);
    let galley = layout_toast_text(ctx, text, error, content_target.max(24.0));
    // 用 galley 实际宽度（单行自然宽；多行时取可用最大宽），避免估算 CJK 宽度。
    let content_w = if galley.rows.len() <= 1 { galley.size().x.min(max_content) } else { galley.size().x.max(content_target).min(max_content) };
    let w = (left_inset + content_w + TOAST_CLOSE_ZONE).ceil().clamp(140.0, max_w).min(max_w);
    let h = (galley.size().y + TOAST_PAD_Y * 2.0).max(TOAST_MIN_H).ceil();
    let rect = egui::Rect::from_min_size(egui::pos2(screen.center().x - w * 0.5, bottom_y - h), egui::vec2(w, h));
    // close 命中 18×18，中心离右缘 16pt：右留 7pt、左缘在正文预留区之外。
    let close_hit = egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, rect.center().y), egui::vec2(18.0, 18.0));
    let text_pos = egui::pos2(rect.left() + left_inset, rect.center().y - galley.size().y * 0.5);
    ToastLayout { rect, galley, close_hit, text_pos, error }
}

/// 画在窗口底部（状态栏上方），可点矢量 × 关掉。
pub fn draw(ctx: &egui::Context, toasts: &mut Vec<Toast>, now: f64, lang: crate::i18n::Lang) {
    draw_mode(ctx, toasts, now, lang, false);
}

/// 模态对话框打开时调用：只画错误提示，并放到窗口右上角（标题栏下方），不遮挡模态底栏或正文。
/// 非错误提示不在这里移除（调用方负责顺延其有效期，模态关闭后走 `draw` 正常显示）。
pub fn draw_errors_top_right(ctx: &egui::Context, toasts: &mut Vec<Toast>, now: f64, lang: crate::i18n::Lang) {
    draw_mode(ctx, toasts, now, lang, true);
}

fn translate_layout(lay: &mut ToastLayout, dx: f32, dy: f32) {
    lay.rect = lay.rect.translate(egui::vec2(dx, dy));
    lay.close_hit = lay.close_hit.translate(egui::vec2(dx, dy));
    lay.text_pos += egui::vec2(dx, dy);
}

fn draw_mode(ctx: &egui::Context, toasts: &mut Vec<Toast>, now: f64, lang: crate::i18n::Lang, errors_top_right: bool) {
    for t in toasts.iter_mut().filter(|t| t.until.is_infinite()) {
        t.until = now + 3.5;
    }
    toasts.retain(|t| t.until > now);
    if toasts.is_empty() {
        return;
    }
    let screen = ctx.screen_rect();
    let mut indices: Vec<usize> = toasts
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, t)| !errors_top_right || t.error)
        .take(4)
        .map(|(i, _)| i)
        .collect();
    if errors_top_right {
        indices.reverse();
    }
    let mut y = if errors_top_right { screen.top() + theme::TITLE_BAR_H + 10.0 } else { screen.bottom() - theme::STATUS_H - 12.0 };
    let mut close: Option<usize> = None;
    // 一次最多显示 4 条（默认最新在最下），超出从最老的开始不画；过期/关闭仍即时。
    for i in indices {
        let t = &toasts[i];
        let mut lay = layout_toast(ctx, &t.text, t.error, screen, if errors_top_right { 0.0 } else { y });
        if errors_top_right {
            let h = lay.rect.height();
            let dx = (screen.right() - 14.0) - lay.rect.right();
            let dy = y - lay.rect.top();
            translate_layout(&mut lay, dx, dy);
            y += h + TOAST_GAP;
        } else {
            y -= lay.rect.height() + TOAST_GAP;
        }
        let final_rect = lay.rect;
        let colors = toast_colors(t.error);
        let area = egui::Area::new(egui::Id::new(("toast", i)))
            .order(egui::Order::Tooltip)
            .fixed_pos(final_rect.min);
        area.show(ctx, |ui| {
            // L5：同帧入模型/可关闭，仅绘制层淡入并从下 +6pt 落定 160ms；关闭/过期即时，不拦截点击。
            let mid = egui::Id::new(("toast_enter", t.born.to_bits(), t.text.as_str()));
            let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::BASE);
            let dy = crate::ui::motion::slide_in(ctx, mid, true, crate::ui::motion::BASE, crate::ui::motion::SLIDE_TOAST);
            ui.set_opacity(alpha);
            let rect = final_rect.translate(egui::vec2(0.0, dy));
            let p = ui.painter();
            // 轻投影由 theme::popover_shadow 推出（深色下是黑影，不再是亮墨）；暖纸底 + 克制的 fine border 是项目钉住的规格（错误态 alert 细边）。
            crate::ui::kit::paint_shadow(&p, rect, theme::RADIUS_CARD, true);
            p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_CARD), colors.bg);
            p.rect_stroke(rect, egui::Rounding::same(theme::RADIUS_CARD), egui::Stroke::new(1.0_f32, colors.border));
            if let Some(bar) = colors.bar {
                // 左侧 3px 朱/陶土竖条：唯一的大色块也仅一线，不刺眼。
                p.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left() + 1.0, rect.top() + 4.0), egui::vec2(3.0, (rect.height() - 8.0).max(4.0))), egui::Rounding::same(1.5), bar);
            }
            if let Some(icon_col) = colors.icon {
                // 矢量错误圆标 + !（不依赖字体缺不缺 ✓/⚠）。
                let c = egui::pos2(rect.left() + TOAST_PAD_X + TOAST_ERR_ICON_W * 0.5, rect.center().y);
                p.circle_stroke(c, 6.2, egui::Stroke::new(1.25_f32, icon_col));
                p.line_segment([egui::pos2(c.x, c.y - 3.1), egui::pos2(c.x, c.y + 0.7)], egui::Stroke::new(1.45_f32, icon_col));
                p.circle_filled(egui::pos2(c.x, c.y + 3.1), 0.9, icon_col);
            }
            // 文字按最终 galley 原样全量绘制（多行高度已计入 rect，绝不裁剪）。
            let txt_pos = egui::pos2(lay.text_pos.x, lay.text_pos.y + dy);
            p.galley(txt_pos, lay.galley.clone(), colors.text);
            // 命中区永远用最终矩形（不随入场 dy 移动）；close 在文本保留区右侧，不叠字。
            let x = lay.close_hit;
            let resp = ui.interact(x, egui::Id::new(("toast_x", i)), egui::Sense::click());
            if resp.hovered() {
                p.circle_filled(egui::pos2(x.center().x, x.center().y + dy), 8.0, theme::hover());
            }
            crate::ui::kit::paint_close_x(p, egui::pos2(x.center().x, x.center().y + dy), 4.2, egui::Stroke::new(1.35_f32, if resp.hovered() { colors.close_hover } else { colors.close }));
            if resp.clicked() {
                close = Some(i);
            }
        });
    }
    if let Some(i) = close {
        toasts.remove(i);
    }
    let _ = lang;
}