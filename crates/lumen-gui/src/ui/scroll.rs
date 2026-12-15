//! 竖向滚动条：细、深色、可拖。
//!
//! 用户验收 R19："缺少右侧滑条快速滑动，只能滚轮，这是设计缺陷……滑条样式要用深色竖条"。

use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::{self, Role};

/// 在 `track` 区域内画滚动条，返回更新后的 `scroll`（像素）。
///
/// - `content_h`：内容总高
/// - `view_h`：可视区高
/// - `scroll`：当前滚动偏移（0..=max_scroll）
pub fn vertical(
    ui: &mut egui::Ui,
    track: egui::Rect,
    content_h: f32,
    view_h: f32,
    scroll: f32,
    id_salt: &str,
) -> f32 {
    let max_scroll = (content_h - view_h).max(0.0);
    if max_scroll <= 0.5 || track.height() <= 8.0 {
        return scroll;
    }
    let p = ui.painter_at(track);
    // 轨道（很淡，只在有滚动时出现）
    p.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(track.left() + track.width() * 0.5 - 2.0, track.top()),
            egui::vec2(4.0, track.height()),
        ),
        egui::Rounding::same(2.0),
        theme::scroll_track(),
    );

    let ratio = (view_h / content_h).clamp(0.06, 1.0);
    let thumb_h = (track.height() * ratio).max(24.0);
    let travel = track.height() - thumb_h;
    let t = (scroll / max_scroll).clamp(0.0, 1.0);
    let thumb_y = track.top() + travel * t;

    let thumb = egui::Rect::from_min_size(
        egui::pos2(track.left() + track.width() * 0.5 - 3.0, thumb_y),
        egui::vec2(6.0, thumb_h),
    );

    let hit = egui::Rect::from_min_size(
        egui::pos2(track.left(), track.top()),
        egui::vec2(track.width().max(8.0), track.height()),
    );
    // 滚动条上没有字：名字按调用方的 salt 分（正文 / 侧栏），位置用数值交给读屏器念
    let name = match id_salt {
        "editor" => "编辑区滚动条",
        "sidebar" => "侧栏滚动条",
        _ => "滚动条",
    };
    let resp = a11y::interact_with(
        ui,
        hit,
        egui::Id::new(("scrollbar", id_salt)),
        egui::Sense::click_and_drag(),
        Role::ScrollBar,
        name,
        |b| {
            b.set_numeric_value(scroll as f64);
            b.set_min_numeric_value(0.0);
            b.set_max_numeric_value(max_scroll as f64);
            b.set_orientation(accesskit::Orientation::Vertical);
        },
    );
    let hot = resp.hovered() || resp.dragged();
    p.rect_filled(
        thumb,
        egui::Rounding::same(3.0),
        if hot { theme::scroll_thumb_hot() } else { theme::scroll_thumb() },
    );

    if resp.dragged() {
        let dy = ui.input(|i| i.pointer.delta().y);
        return (scroll + dy * (content_h / view_h)).clamp(0.0, max_scroll);
    }
    // 点轨道空白：直接跳过去（一屏一屏）
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if pos.y < thumb_y {
                return (scroll - view_h).clamp(0.0, max_scroll);
            } else if pos.y > thumb_y + thumb_h {
                return (scroll + view_h).clamp(0.0, max_scroll);
            }
        }
    }
    scroll
}
