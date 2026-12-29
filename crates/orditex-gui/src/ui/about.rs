//! 「关于 Orditex」浮层：与首选项同一套纸墨卡片语言（surface / RADIUS_CARD / floating_shadow）。
//!
//! 注意：`app.about_open` 这个名字**不能改** —— `ui/editor.rs` 靠它判断
//! "浮层压着时指针不穿透正文"（用户验收 D4，用例 `overlay_blocks_editor_pointer`）。

use eframe::egui::{self, Align2, FontFamily, FontId, Pos2, Rect, Sense, Vec2};
use crate::app::OrditexApp;
use crate::theme;
use crate::ui::{kit, motion};

/// 面板宽（pt）
const W: f32 = 400.0;
/// 面板内边距
const PAD: f32 = 20.0;

// 各行高与间距：Area 的卡片总高由这些常量精确相加，居中使用同一个 CARD_H。
const TITLE_ROW_H: f32 = 24.0;
const GAP_AFTER_TITLE: f32 = 14.0;
const BRAND_ROW_H: f32 = 28.0;
const GAP_BRAND_SUB: f32 = 6.0;
const SUB_ROW_H: f32 = 18.0;
const GAP_SUB_TAGLINE: f32 = 4.0;
const TAGLINE_ROW_H: f32 = 18.0;
const GAP_TAGLINE_BUILD: f32 = 14.0;
const BUILD_ROW_H: f32 = 16.0;
const GAP_BUILD_ACTION: f32 = 18.0;
const ACTION_ROW_H: f32 = 28.0;
const CONTENT_H: f32 = TITLE_ROW_H
    + GAP_AFTER_TITLE
    + BRAND_ROW_H
    + GAP_BRAND_SUB
    + SUB_ROW_H
    + GAP_SUB_TAGLINE
    + TAGLINE_ROW_H
    + GAP_TAGLINE_BUILD
    + BUILD_ROW_H
    + GAP_BUILD_ACTION
    + ACTION_ROW_H;
const CARD_H: f32 = CONTENT_H + PAD * 2.0;

fn baseline_off(g: &egui::Galley) -> f32 {
    g.rows
        .first()
        .and_then(|r| r.glyphs.first())
        .map(|gl| gl.pos.y)
        .unwrap_or(g.size().y * 0.8)
}

pub fn draw_about(ctx: &egui::Context, app: &mut OrditexApp) {
    let enter_id = egui::Id::new("about_dialog_enter");
    if !app.about_open {
        motion::reset_enter(ctx, enter_id);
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
    let dlg_alpha = motion::enter(ctx, enter_id, true, motion::CALM);
    // 模态遮罩：挡住下面正文的指针事件（点外面不关，L4 只走 Esc / × / 好）
    let _ = kit::modal_scrim(ctx, "about_scrim", dlg_alpha);
    let top = (screen.top() + (screen.height() - CARD_H) * 0.44).max(screen.top() + 16.0);
    egui::Area::new(egui::Id::new("about"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - W * 0.5, top))
        .show(ctx, |ui| {
            ui.set_opacity(dlg_alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(PAD))
                .show(ui, |ui| {
                    let content_w = W - PAD * 2.0;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(content_w);
                    let p = ui.painter().clone();
                    let surface = theme::surface();
                    let prop = |px: f32| FontId::new(px, FontFamily::Proportional);

                    // ---- 标题行：左标题 + 右上角关闭 ×（24×24 热区）----
                    let (title_row, _) = ui.allocate_exact_size(Vec2::new(content_w, TITLE_ROW_H), Sense::hover());
                    p.text(
                        Pos2::new(title_row.left(), title_row.center().y),
                        Align2::LEFT_CENTER,
                        if zh { "关于 Orditex" } else { "About Orditex" },
                        prop(14.0),
                        theme::ink(),
                    );
                    let close_rect = Rect::from_min_size(
                        Pos2::new(title_row.right() - 24.0, title_row.center().y - 12.0),
                        Vec2::splat(24.0),
                    );
                    let close_name = if zh { "关闭关于" } else { "Close about" };
                    let cresp = kit::icon_button(
                        ui,
                        close_rect,
                        egui::Id::new("about_close"),
                        "×",
                        prop(17.0),
                        surface,
                        true,
                        close_name,
                    );
                    if kit::activated(ui, &cresp) { open = false; }
                    ui.add_space(GAP_AFTER_TITLE);

                    // ---- 品牌与版本行：Orditex（22px ink） + 版本号（13px ink_dim），同基线 ----
                    let (brand_row, _) = ui.allocate_exact_size(Vec2::new(content_w, BRAND_ROW_H), Sense::hover());
                    let brand_g = p.layout_no_wrap("Orditex".to_string(), prop(22.0), theme::ink());
                    let ver_g = p.layout_no_wrap(env!("CARGO_PKG_VERSION").to_string(), prop(13.0), theme::ink_dim());
                    let baseline_y = brand_row.top() + 21.0;
                    p.galley(Pos2::new(brand_row.left(), baseline_y - baseline_off(&brand_g)), brand_g.clone(), theme::ink());
                    let ver_x = brand_row.left() + brand_g.size().x + 10.0;
                    p.galley(Pos2::new(ver_x, baseline_y - baseline_off(&ver_g)), ver_g, theme::ink_dim());
                    ui.add_space(GAP_BRAND_SUB);

                    // ---- 副标题 ----
                    let (sub_row, _) = ui.allocate_exact_size(Vec2::new(content_w, SUB_ROW_H), Sense::hover());
                    p.text(
                        Pos2::new(sub_row.left(), sub_row.center().y),
                        Align2::LEFT_CENTER,
                        if zh { "本地优先的 Markdown 写作工作台。" } else { "Local-first Markdown writing studio." },
                        prop(12.5),
                        theme::ink_dim(),
                    );
                    ui.add_space(GAP_SUB_TAGLINE);

                    // ---- 产品标语（只出现在关于框）----
                    let (tag_row, _) = ui.allocate_exact_size(Vec2::new(content_w, TAGLINE_ROW_H), Sense::hover());
                    p.text(
                        Pos2::new(tag_row.left(), tag_row.center().y),
                        Align2::LEFT_CENTER,
                        if zh { "把灵感写成书，把书当成工程。" } else { "Write the spark. Build the book." },
                        prop(12.0),
                        theme::ink_dim(),
                    );
                    ui.add_space(GAP_TAGLINE_BUILD);

                    // ---- 构建信息 ----
                    let (build_row, _) = ui.allocate_exact_size(Vec2::new(content_w, BUILD_ROW_H), Sense::hover());
                    p.text(
                        Pos2::new(build_row.left(), build_row.center().y),
                        Align2::LEFT_CENTER,
                        format!("{} {}", if zh { "构建" } else { "Build" }, crate::app::build_stamp()),
                        prop(11.0),
                        theme::ink_faint(),
                    );
                    ui.add_space(GAP_BUILD_ACTION);

                    // ---- 动作行：右对齐「好 / OK」kit 次按钮（64×28）----
                    let (action_row, _) = ui.allocate_exact_size(Vec2::new(content_w, ACTION_ROW_H), Sense::hover());
                    let ok_label = if zh { "好" } else { "OK" };
                    let ok_rect = Rect::from_min_size(
                        Pos2::new(action_row.right() - 64.0, action_row.top()),
                        Vec2::new(64.0, 28.0),
                    );
                    let oresp = kit::button(
                        ui,
                        ok_rect,
                        kit::Button {
                            id: egui::Id::new("about_ok"),
                            label: ok_label,
                            kind: kit::ButtonKind::Secondary,
                            on: surface,
                            enabled: true,
                            busy: None,
                            a11y: ok_label,
                            font: prop(12.5),
                        },
                    );
                    if kit::activated(ui, &oresp) { open = false; }
                });
        });
    if !open {
        app.about_open = false;
    }
}
