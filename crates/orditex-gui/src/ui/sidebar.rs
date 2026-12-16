//! 侧栏 v3：顶到底；行用浅灰底 + 莫兰迪竖条表示当前；无右边框
use eframe::egui::{self, Align2, Rect, Sense, Vec2};

use crate::app::OrditexApp;
use crate::i18n::{t, Key};
use crate::theme;
use crate::ui::a11y;
use crate::ui::glass;
use eframe::egui::accesskit::Role;

pub fn draw(ui: &mut egui::Ui, app: &mut OrditexApp) {
    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::Rounding::ZERO, theme::sidebar());

    // ---- 侧栏顶栏 ----
    let header_h = theme::TAB_BAR_H;
    let project_mode = false; // 工程模式尚未接入（P9）
    let title = if project_mode { "工程" } else { "文件" };
    painter.text(
        egui::pos2(rect.center().x, rect.top() + header_h * 0.5),
        Align2::CENTER_CENTER,
        title,
        egui::FontId::new(14.0, egui::FontFamily::Proportional),
        theme::ink(),
    );

    // 状态横条：居中，长度不超过总宽 2/3；粗细与颜色和竖条一致
    let state_ratio = if project_mode { 0.33 } else { 0.667 };
    let bar_w = rect.width() * state_ratio;
    painter.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(rect.center().x - bar_w * 0.5, rect.top() + header_h - 4.0),
            Vec2::new(bar_w, 4.0),
        ),
        egui::Rounding::same(theme::RADIUS_SMALL),
        theme::morandi(0),
    );

    let mut y = rect.top() + header_h + 6.0;
    // 行高与标签栏一致
    let row_h = theme::TAB_BAR_H;

    let path = app.doc().path.clone();

    if path.is_none() {
        for (key, id) in [(Key::OpenFolder, "btn_open_folder"), (Key::NewProject, "btn_new_project")] {
            let label = t(app.lang, key);
            let row = Rect::from_min_size(egui::pos2(rect.left(), y), Vec2::new(rect.width(), row_h));
            let resp = ui.interact(row, egui::Id::new(id), Sense::click());
            if resp.hovered() {
                glass::row_bg(&painter, row.shrink2(Vec2::new(6.0, 1.0)), theme::hover());
            }
            painter.text(
                egui::pos2(row.left() + 16.0, row.center().y),
                Align2::LEFT_CENTER,
                label,
                egui::FontId::new(14.0, egui::FontFamily::Proportional),
                theme::ink(),
            );
            y += row_h;
        }
        y += 8.0;
        painter.text(
            egui::pos2(rect.left() + 16.0, y),
            Align2::LEFT_TOP,
            if app.lang == crate::i18n::Lang::Zh { "Ctrl+O 打开   Ctrl+K 命令" } else { "Ctrl+O open   Ctrl+K commands" },
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            theme::ink_faint(),
        );
        return;
    }

    let Some(dir) = path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf()) else { return };
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut items: Vec<_> = entries
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_lowercase();
                !n.starts_with('.') && n != "target"
            })
            .collect();
        items.sort_by_key(|e| e.file_name());

        for (idx, entry) in items.into_iter().take(200).enumerate() {
            if y > rect.bottom() - row_h {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.path().is_dir();
            let is_current = path
                .as_ref()
                .map(|p| p.file_name().map(|n| n == entry.file_name()).unwrap_or(false))
                .unwrap_or(false);
            let row = Rect::from_min_size(egui::pos2(rect.left(), y), Vec2::new(rect.width(), row_h));
            let resp = ui.interact(row, egui::Id::new(("sb", &name)), Sense::click());

            if is_current {
                glass::row_bg(&painter, row.shrink2(Vec2::new(6.0, 1.0)), theme::row_active());
                glass::bar(&painter, row, theme::morandi(idx));
            } else if resp.hovered() {
                glass::row_bg(&painter, row.shrink2(Vec2::new(6.0, 1.0)), theme::hover());
            }

            painter.text(
                egui::pos2(row.left() + 16.0, row.center().y),
                Align2::LEFT_CENTER,
                &name,
                egui::FontId::new(14.0, egui::FontFamily::Proportional),
                if is_current { theme::ink() } else if is_dir { theme::ink_dim() } else { theme::ink_dim() },
            );

            if resp.clicked() && !is_dir {
                if let Some(doc) = crate::app::Document::from_path(entry.path()) {
                    app.docs.push(doc);
                    app.active = app.docs.len() - 1;
                }
            }
            y += row_h;
        }
    }
}








/// 侧栏边缘的**悬浮把手**：展开时贴在右边缘（‹，点了收起），收起时贴在左边缘（›，点了展开）。
///
/// 为什么改成悬浮：以前收起后有一条 14px 的常驻竖列，白白吃掉正文宽度；
/// 用户希望"悬浮才出现"。现在收起时侧栏完全不占位，正文从 x=0 开始，
/// 鼠标移到左边缘才浮出把手。
///
/// 触发区比把手本身宽 8px（贴边容易触发），把手只在触发区内绘制。
pub fn draw_handle(ctx: &egui::Context, app: &mut OrditexApp) {
    use egui::{Align2, Id, Order, Rect, Sense, Vec2};
    // 下拉菜单开着的时候别画：把手在 Tooltip 层（最高），会盖住菜单右半边
    // （用户反馈："文件菜单的弹窗会被侧边栏的 < 悬停覆盖"）。
    // 侧栏自己的右键菜单 / 二次确认卡片开着时同样不画：把手在 Tooltip 层（比 Foreground 还高），
    // 会盖住菜单右半边、把点击抢走（UI-51 实测：点侧栏菜单项时顺手把侧栏收起来了）。
    if app.menu_open.is_some() || app.close_confirm.is_some() || app.sidebar.menu.is_some() || app.sidebar.confirm.is_some() {
        return;
    }
    let screen = ctx.screen_rect();
    // 从**标签栏下面**开始：顶部那一条是侧栏自己的标题行（放「返回上级/下级」），
    // 把手铺到那里会把两个箭头盖住、抢走点击（实测点 › 变成了收起侧栏）。
    let top = screen.top() + theme::TITLE_BAR_H + theme::TAB_BAR_H;
    let bottom = screen.bottom() - theme::STATUS_H;
    if bottom <= top {
        return;
    }
    let w = theme::SIDEBAR_HANDLE_W;
    let open = app.sidebar_open;
    // 展开时贴在侧栏右边缘**内侧**，但要把最右 6px 让给"拖动改宽度"那条窄条
    // （两者重叠时把手在更高的层上，会把 drag 的 hover 全吃掉 →
    //  鼠标停在边界线上看不到左右箭头光标，也拖不动）。
    let (left, right) = handle_x_range(open, app.sidebar_w);
    let rect = Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
    // 触发区：左侧外扩 8px（贴近正文那侧更容易碰到）；右侧**不外扩**，
    // 那 6px 是宽度拖拽条的地盘
    let trigger = Rect::from_min_max(
        egui::pos2(rect.left() - 8.0, rect.top()),
        egui::pos2(rect.right(), rect.bottom()),
    );
    let hovered = ctx
        .input(|i| i.pointer.hover_pos())
        .map(|p| trigger.contains(p))
        .unwrap_or(false);
    if !hovered {
        return;
    }

    egui::Area::new(Id::new("sidebar_handle"))
        // 用 Tooltip 层：它比 Foreground 还高，能压住侧栏的行（Foreground 会被行抢走点击）
        .order(Order::Tooltip)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            // 把手是自绘箭头（‹ / ›）：名字说明它收/开哪个面板
            a11y::region_with(
                ui,
                r,
                resp.id,
                Role::Button,
                if open {
                    if app.lang == crate::i18n::Lang::Zh { "收起侧栏" } else { "Collapse sidebar" }
                } else if app.lang == crate::i18n::Lang::Zh {
                    "展开侧栏"
                } else {
                    "Expand sidebar"
                },
                a11y::clickable,
            );
            let p = ui.painter();
            // 半透明感的面：用 surface 铺一条竖列，四角略圆
            // 和侧栏**同色**（用户要求：不要比侧栏浅），上下不留圆角（它上接标题栏、
            // 下接状态栏，圆角会露出背景色）；左右保持一点圆角，像一条贴在边上的窄栏。
            p.rect_filled(
                r,
                egui::Rounding::ZERO,
                // 侧栏色（用户先要纸色、看过之后又改回侧栏色）：把手是侧栏的一部分，
                // 用同色才像"从侧栏边上伸出来的一条"，纸色反而像正文被切走一窄条。
                theme::sidebar(),
            );
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                if open { "‹" } else { "›" },
                theme::icon_font(),
                theme::ink_dim(),
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
                        let _ = writeln!(f, "handle clicked, open -> {}", !open);
                    }
                }
                app.sidebar_open = !app.sidebar_open;
            }
        });
}

/// 把手要给拖拽条让出的宽度：拖拽条占 `[w-1, w+2]`（用户指定的范围），
/// 所以把手右边缘收到 `w-1`。
pub const SIDEBAR_GRAB: f32 = 1.0;

/// 拖拽条的横向范围（**判定**用）：`[sidebar_w - 6, sidebar_w + 18]`，共 24pt。
///
/// 画出来的仍然只有 3px（`grip_paint_range`），判定给足 24pt。
///
/// 以前是 `[w-1, w+15]`：**边界线左边一像素都抓不到**，用户想拖宽时起点差 5px 就落空，
/// 那一按被下面的目录行吃掉、一拖就变成「把文件甩出去」（IX-09）。
/// 现在左右都扩：左边 6pt 覆盖「手抖落在边界内侧」这种最常见的情况；
/// 右边 18pt 照顾「从正文一侧靠过来」。
pub fn grip_x_range(sidebar_w: f32) -> (f32, f32) {
    (sidebar_w - 6.0, sidebar_w + 18.0)
}

/// 画出来的那条（3px，视觉不变）
pub fn grip_paint_range(sidebar_w: f32) -> (f32, f32) {
    (sidebar_w - 1.0, sidebar_w + 2.0)
}

/// 把手的横向范围 `[left, right]`。
///
/// **和拖拽条必须不重叠**：拖拽条占据 `[sidebar_w - SIDEBAR_GRAB, sidebar_w]`，
/// 把手从它左边开始向左铺。两者重叠时把手在更高的层上，会把 drag 的 hover 全吃掉
/// —— 鼠标停在边界线上看不到左右箭头光标，也拖不动（用户实测反馈）。
pub fn handle_x_range(open: bool, sidebar_w: f32) -> (f32, f32) {
    let w = theme::SIDEBAR_HANDLE_W;
    if open {
        // 把手的右边缘要让开拖拽条的命中带（`grip_x_range` 现在从 `w-6` 开始），
        // 否则把手在更高的层上会把那条带子的 hover/drag 全吃掉（用户实测过的老问题）。
        let right = (grip_x_range(sidebar_w).0 - 1.0).max(w);
        (right - w, right)
    } else {
        (0.0, w)
    }
}

/// 拖动改宽度：一条**跨在边界线上**的窄条（左右各 5px）。
///
/// 为什么不放在侧栏面板里：面板里的控件会被裁到面板矩形内，
/// 于是"从正文一侧（x > sidebar_w）靠近边界"根本够不到拖拽条。
/// 也没做成 `SidePanel::resizable`：那会让面板宽度带上 egui 自己算的边距，
/// 正文的 x 跟着漂几个像素（headless 的点击用例会点到隔壁字符）。
pub fn draw_resize_grip(ctx: &egui::Context, app: &mut OrditexApp) {
    use egui::{Align2, Id, Order, Rect, Sense, Vec2};
    if !app.sidebar_open {
        return;
    }
    let screen = ctx.screen_rect();
    let top = screen.top() + theme::TITLE_BAR_H + theme::TAB_BAR_H;
    let bottom = screen.bottom() - theme::STATUS_H;
    if bottom <= top {
        return;
    }
    let w = app.sidebar_w;
    let (gl, gr) = grip_x_range(w);
    let rect = Rect::from_min_max(egui::pos2(gl, top), egui::pos2(gr, bottom));
    egui::Area::new(Id::new("sidebar_resize"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (_r, resp) = ui.allocate_exact_size(rect.size(), Sense::drag());
            // 拖拽条：Splitter（读屏器会说明这是按住左右拖的分隔条）
            a11y::region(
                ui,
                rect,
                resp.id,
                Role::Splitter,
                if app.lang == crate::i18n::Lang::Zh { "拖动调整侧栏宽度" } else { "Drag to resize sidebar" },
            );
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if resp.dragged() {
                let next = (app.sidebar_w + resp.drag_delta().x)
                    .clamp(crate::sidebar::WIDTH_MIN, crate::sidebar::WIDTH_MAX);
                if (next - app.sidebar_w).abs() > 0.01 {
                    app.sidebar_w = next;
                }
            }
            let _ = (Align2::CENTER_CENTER, Vec2::ZERO);
        });
}
