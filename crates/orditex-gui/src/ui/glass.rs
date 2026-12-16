//! 视觉基元 v3：只用色块与小色条，不做玻璃、不做胶囊。
use eframe::egui::{self, Color32, Rect, Rounding};

use crate::theme;

/// 行底色（hover / 选中），克制的小圆角
pub fn row_bg(p: &egui::Painter, rect: Rect, fill: Color32) {
    p.rect_filled(rect, Rounding::same(theme::RADIUS_SMALL), fill);
}

/// 莫兰迪小色条：宽 3px，按高度收进 25%
pub fn bar(p: &egui::Painter, rect: Rect, color: Color32) {
    let h = (rect.height() - 14.0).max(10.0);
    let bar = Rect::from_min_size(
        egui::pos2(rect.left() + 8.0, rect.center().y - h * 0.5),
        egui::vec2(4.0, h),
    );
    p.rect_filled(bar, Rounding::same(theme::RADIUS_SMALL), color);
}

/// 卡片：白底 + 1px 浅边，8px 圆角
pub fn card(p: &egui::Painter, rect: Rect, fill: Color32) {
    p.rect_filled(rect, Rounding::same(theme::RADIUS_CARD), fill);
}


