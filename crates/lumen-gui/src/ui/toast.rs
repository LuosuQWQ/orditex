//! 提示条：**错误必须让人看见**。
//!
//! 之前 `last_error` / `save_error` 全仓只有赋值、没有一处渲染——保存失败、建工程失败、
//! 导入失败，用户看到的只是"没反应"（e2e-c 验收发现的，比任何单个功能缺失都严重）。

use crate::theme;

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
}

/// 画在窗口底部（状态栏上方），可点 ✕ 关掉。
pub fn draw(ctx: &egui::Context, toasts: &mut Vec<Toast>, now: f64, lang: crate::i18n::Lang) {
    toasts.retain(|t| t.until > now);
    if toasts.is_empty() {
        return;
    }
    let screen = ctx.screen_rect();
    let mut y = screen.bottom() - theme::STATUS_H - 12.0;
    let mut close: Option<usize> = None;
    // 一次最多显示 4 条：攒多了会一条条往上叠，12 条时最上面那条已经画到窗口外（y<0，
    // 审计 A04 量到过）。超出就从最老的开始不画（它们本来也会自己过期）。
    let shown_from = toasts.len().saturating_sub(4);
    for (i, t) in toasts.iter().enumerate().rev().take(4) {
        let w = (t.text.chars().count() as f32 * 7.2 + 64.0).min(screen.width() - 80.0);
        let rect = egui::Rect::from_min_size(
            egui::pos2(screen.center().x - w * 0.5, y - 34.0),
            egui::vec2(w, 30.0),
        );
        let area = egui::Area::new(egui::Id::new(("toast", i)))
            .order(egui::Order::Tooltip)
            .fixed_pos(rect.min);
        area.show(ctx, |ui| {
            // L5：同帧入模型/可关闭，仅绘制层淡入并从下 +6pt 落定 160ms；关闭/过期仍即时，不拦截点击。
            let mid = egui::Id::new(("toast_enter", t.born.to_bits(), t.text.as_str()));
            let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::BASE);
            let dy = crate::ui::motion::slide_in(ctx, mid, true, crate::ui::motion::BASE, crate::ui::motion::SLIDE_TOAST);
            ui.set_opacity(alpha);
            let rect = rect.translate(egui::vec2(0.0, dy));
            let p = ui.painter();
            let bg = if t.error { theme::danger_soft() } else { theme::surface_2() };
            p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_CARD), bg);
            p.text(
                egui::pos2(rect.left() + 12.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                &t.text,
                egui::FontId::new(12.5, egui::FontFamily::Proportional),
                if t.error { egui::Color32::WHITE } else { theme::ink() },
            );
            // 命中区永远用最终矩形（不随入场 dy 移动）。
            let final_rect = egui::Rect::from_min_size(egui::pos2(screen.center().x - w * 0.5, y - 34.0), egui::vec2(w, 30.0));
            let x = egui::Rect::from_center_size(
                egui::pos2(final_rect.right() - 14.0, final_rect.center().y),
                egui::vec2(18.0, 18.0),
            );
            let resp = ui.interact(x, egui::Id::new(("toast_x", i)), egui::Sense::click());
            p.text(
                egui::pos2(x.center().x, x.center().y),
                egui::Align2::CENTER_CENTER,
                "×",
                egui::FontId::new(14.0, egui::FontFamily::Proportional),
                if t.error { egui::Color32::WHITE } else { theme::ink_dim() },
            );
            if resp.clicked() {
                close = Some(i);
            }
        });
        y -= 36.0;
    }
    if let Some(i) = close {
        toasts.remove(i);
    }
    let _ = lang;
}
