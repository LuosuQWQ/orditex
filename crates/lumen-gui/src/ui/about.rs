//! 「关于 lumen」浮层。
//!
//! 用户截图（UI-29）：它原来是个 `egui::Window` —— 系统风灰底 + 系统标题栏 + 灰色「好」
//! 按钮，和全自绘的其余面板完全是两个画风。现在改成和 `ui/prefs.rs` /
//! `ui/project_search.rs` / 导入降级报告**同一套**：
//! `egui::Area` + `Order::Tooltip` + `Frame::none().fill(theme::surface()).rounding(RADIUS_CARD)`，
//! 标题行和右上角 × 自己画，按钮也是自绘的（`surface_2` 底 / `ink` 字 / 悬停变 `surface`）。
//!
//! 注意：`app.about_open` 这个名字**不能改** —— `ui/editor.rs` 靠它判断
//! "浮层压着时指针不穿透正文"（用户验收 D4，用例 `overlay_blocks_editor_pointer`）。

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2};
use crate::app::LumenApp;
use crate::theme;
use crate::ui::a11y;

/// 面板宽（pt）。首选项 400 / 导入报告 520 / 崩溃日志 620 之间取一档。
const W: f32 = 420.0;
/// 面板左右内边距
const PAD: f32 = 14.0;

pub fn draw_about(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.about_open {
        return;
    }
    // docs/44 I1：本帧键盘事件只交给最上层；关于打开时就是它。
    app.replay_keys_for(crate::app::ModalLayer::About, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let mut open = true;
    // Esc = 关（和首选项/查找条/命令面板一致；UI-13 之后浮层都要能 Esc 掉）
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    egui::Area::new(egui::Id::new("about"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - W * 0.5, screen.top() + 90.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(PAD))
                .show(ui, |ui| {
                    ui.set_width(W - PAD * 2.0);
                    // 标题行 + 右上角 ×（自绘，不用 ui.button：默认按钮自带系统底框）
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(if zh { "关于 lumen" } else { "About lumen" })
                                .size(14.0)
                                .color(theme::ink()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if x_button(ui, if zh { "关闭关于" } else { "Close about" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(12.0);

                    ui.label(egui::RichText::new("lumen 0.1").size(20.0).color(theme::ink()));
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new(if zh {
                            "一个写东西用的编辑器。Rust + egui，纯本地。"
                        } else {
                            "An editor for writing. Rust + egui, purely local."
                        })
                        .size(12.5)
                        .color(theme::ink_dim()),
                    );
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {}",
                            if zh { "构建" } else { "Build" },
                            crate::app::build_stamp()
                        ))
                        .size(11.0)
                        .color(theme::ink_faint()),
                    );
                    ui.add_space(16.0);

                    // 动作行：靠右一个自绘按钮
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if pill_button(ui, if zh { "好" } else { "OK" }, 64.0) {
                            open = false;
                        }
                    });
                });
        });
    if !open {
        app.about_open = false;
    }
}

/// 右上角的 ×：自绘，悬停变亮 + 手形光标。
fn x_button(ui: &mut egui::Ui, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, name, a11y::clickable);
    let color = if resp.hovered() { theme::ink() } else { theme::ink_faint() };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "×",
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// 自绘按钮：`surface_2` 底 / `ink` 字，悬停底变 `surface()`。
///
/// 悬停时补一圈 `line_soft` 细描边：底色变 `surface()` 和面板同色，
/// 没有描边的话按钮会"消失"，用户看不出指针正压在上面。
fn pill_button(ui: &mut egui::Ui, label: &str, w: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, label, a11y::clickable);
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    if resp.hovered() {
        ui.painter().rect_filled(rect, rounding, theme::surface());
        ui.painter().rect_stroke(rect, rounding, egui::Stroke::new(1.0, theme::line_soft()));
    } else {
        ui.painter().rect_filled(rect, rounding, theme::surface_2());
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::new(12.5, egui::FontFamily::Proportional),
        theme::ink(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}
