//! 查找 / 替换弹窗。
//!
//! 用户验收 S04 的反馈：**"应该用类 Ctrl+K 的弹窗实现，而不是这样单独弹一条"**，
//! 而且原来那条"出现但空白""点别处/再按 Ctrl+F 退不出去，导致打不了字"。
//! 所以改成和命令面板同一套：居中浮层 + Frame + Esc/点外面关闭 + 再按快捷键收起。

use eframe::egui::{self, Align2, Sense};

use crate::app::OrditexApp;
use crate::theme;

pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.find_open {
        return;
    }
    // docs/44 I1：本帧键盘事件只交给最上层（查找条打开时就是它）；输入框、Enter、Esc 都用这份。
    app.replay_keys_for(crate::app::ModalLayer::Findbar, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let w = 520.0_f32.min(screen.width() - 80.0);
    let top = screen.top() + 120.0;

    let mut close = false;
    let area = egui::Area::new(egui::Id::new("findbar"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, top))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_width(w - 24.0);

                    // ---- 查找行 ----
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(if app.lang == crate::i18n::Lang::Zh { "查找" } else { "Find" })
                                .size(12.0)
                                .color(theme::ink_dim()),
                        );
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut app.find_query)
                                .id_source("find_query")
                                .desired_width(300.0)
                                .hint_text(if app.lang == crate::i18n::Lang::Zh { "要查找的内容" } else { "Find" }),
                        );
                        // UI-GAP-6：TextEdit 自己没有 name，读屏器只念「编辑框」
                        crate::ui::a11y::name_input(
                            ui.ctx(),
                            edit.id,
                            if zh { "查找内容" } else { "Find" },
                        );
                        if app.find_focus_pending {
                            edit.request_focus();
                            app.find_focus_pending = false;
                        }
                        if edit.changed() {
                            let big = {
                                use orditex_core::TextBuffer;
                                app.doc().buffer.is_chunked() || app.doc().buffer.len_bytes() > (5 << 20)
                            };
                            let now = ui.input(|i| i.time);
                            if !big || now - app.find_last_refresh > 0.3 {
                                app.find_last_refresh = now;
                                app.find_refresh();
                                app.find_goto_current();
                            }
                        }

                        let cnt = if app.find_query.is_empty() {
                            String::new()
                        } else if app.find_hits.is_empty() {
                            if app.lang == crate::i18n::Lang::Zh { "无结果".into() } else { "no results".to_string() }
                        } else {
                            let total = if app.find_capped {
                                format!("{}+", app.find_hits.len())
                            } else {
                                app.find_hits.len().to_string()
                            };
                            format!("{}/{}", app.find_index + 1, total)
                        };
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(cnt).size(11.5).color(theme::ink_faint()));

                        ui.add_space(6.0);
                        if ui
                            .selectable_label(app.find_case, "Aa")
                            .on_hover_text(if app.lang == crate::i18n::Lang::Zh { "区分大小写" } else { "Match case" })
                            .clicked()
                        {
                            app.find_case = !app.find_case;
                            app.find_refresh();
                        }
                        if ui
                            .selectable_label(app.find_whole_word, "ab|")
                            .on_hover_text(if app.lang == crate::i18n::Lang::Zh { "全词" } else { "Whole word" })
                            .clicked()
                        {
                            app.find_whole_word = !app.find_whole_word;
                            app.find_refresh();
                        }
                        if ui
                            .selectable_label(app.find_regex, ".*")
                            .on_hover_text(if zh { "正则" } else { "Regex" })
                            .clicked()
                        {
                            app.find_regex = !app.find_regex;
                            app.find_refresh();
                            app.find_goto_current();
                        }
                    });

                    // 正则写错了就直接写在面板里：边打字边改，弹 toast 会一直糊屏
                    if let Some(e) = &app.find_error {
                        ui.add_space(2.0);
                        let msg = format!("{}：{e}", if zh { "正则语法有误" } else { "Bad regex" });
                        ui.label(egui::RichText::new(msg).size(11.0).color(theme::danger_soft()));
                    }

                    // ---- 替换行（只在 Ctrl+H 打开时出现）----
                    if app.find_replace_mode {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(if app.lang == crate::i18n::Lang::Zh { "替换" } else { "Replace" })
                                    .size(12.0)
                                    .color(theme::ink_dim()),
                            );
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut app.find_replace)
                                    .id_source("find_replace")
                                    .desired_width(300.0),
                            );
                            crate::ui::a11y::name_input(
                                ui.ctx(),
                                edit.id,
                                if zh { "替换内容" } else { "Replace with" },
                            );
                            let rep = if app.lang == crate::i18n::Lang::Zh { "替换" } else { "Replace" };
                            if ui.button(rep).clicked() {
                                app.find_replace_current();
                                app.find_goto_current();
                            }
                            let all = if app.lang == crate::i18n::Lang::Zh { "全部" } else { "All" };
                            if ui.button(all).clicked() {
                                if app.find_hits.len() > crate::app::FIND_CONFIRM_THRESHOLD {
                                    app.find_confirm_all = true;
                                } else {
                                    let n = app.find_replace_all();
                                    app.last_error = Some(format!("{} {n}", if app.lang == crate::i18n::Lang::Zh { "替换了" } else { "replaced" }));
                                }
                            }
                        });
                    }

                    // ---- 键位 ----
                    // 输入法组合期间 Enter/Esc 归 IME：不跳命中、不关闭（docs/44 J2）。
                    let composing = !app.ime_preedit.is_empty();
                    let (enter, esc, shift) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Enter),
                            i.key_pressed(egui::Key::Escape),
                            i.modifiers.shift,
                        )
                    });
                    if enter && !composing {
                        if app.find_hits.is_empty() {
                            app.find_refresh();
                        }
                        app.find_step(!shift);
                    }
                    if esc && !composing {
                        close = true;
                    }
                });
        });

    // 点弹窗外面也能关（和命令面板一致）
    if !close {
        let clicked = ctx.input(|i| i.pointer.any_click());
        if clicked {
            let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(egui::pos2(-1.0, -1.0));
            let inside = ctx
                .memory(|m| m.area_rect(egui::Id::new("findbar")))
                .map(|r| r.contains(pos))
                .unwrap_or(true);
            if !inside {
                close = true;
            }
        }
    }

    if close {
        app.find_open = false;
        if !app.find_replaced {
            app.doc_mut().cursor = app.find_origin;
        }
        app.doc_mut().anchor = None;
        app.find_replaced = false;
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("find_query")));
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("find_replace")));
    }
    let _ = Align2::LEFT_CENTER;
    let _ = Sense::click();
    let _ = area;
}
