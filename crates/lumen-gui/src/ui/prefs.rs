//! 首选项窗口（Ctrl+,）与导入降级报告窗口。

use eframe::egui;
use crate::app::LumenApp;
use crate::config::HotExit;
use crate::theme;

/// 首选项面板里所有 egui 自带控件用的样式：**唯一来源**是 `theme::visuals()`。
///
/// ComboBox / Slider / selectable_label / radio 都吃这一套，面板里不许再有自己的
/// 颜色（用户报的"蓝/灰色块"就是 egui 默认视觉漏出来的，见 docs/31）。
pub fn themed_style(ctx: &egui::Context) -> egui::Style {
    let mut st = (*ctx.style()).clone();
    st.visuals = crate::theme::visuals();
    st
}

pub fn draw_prefs(ctx: &egui::Context, app: &mut LumenApp) {
    if std::env::var("LUMEN_PREFS_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("lumen-prefs.log") {
            let _ = writeln!(f, "draw_prefs called open={}", app.prefs_open);
        }
    }
    let mid = egui::Id::new("prefs_dialog_enter");
    if !app.prefs_open {
        crate::ui::motion::reset_enter(ctx, mid);
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）。
    app.replay_keys_for(crate::app::ModalLayer::Prefs, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut open = app.prefs_open;
    let mut changed = false;
    let page_id = egui::Id::new("f43_prefs_page");
    // Esc = 关闭；但拾色浮层开着时 Esc 只收拾色盘（由 appearance 消费），不关整个设置；IME 组合期不抢 Esc。
    let picker_open = crate::ui::appearance::picker_open(ctx);
    if !picker_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }

    // 用 Area + Frame，不用 egui::Window —— 实测 Window 在我们的绘制顺序里画不出来
    let screen = ctx.screen_rect();
    let w = (screen.width() - 24.0).clamp(320.0, crate::ui::appearance::MAX_W);
    // 面板最多吃到窗口高度的 88%，上下居中；矮窗（640×420）内容滚动，底栏始终在窗内。
    // （留 12pt 上下呼吸，1280×800 时刚好能一眼看到「自定四色」开头，其余靠滚轮。）
    let max_h = (screen.height() * 0.88).max(160.0).min((screen.height() - 24.0).max(160.0));
    let top = ((screen.height() - max_h) * 0.5).max(4.0);
    let inner_w = w - 32.0;
    let mut page: u8 = ctx.data(|d| d.get_temp::<u8>(page_id).unwrap_or(0)).min(3);
    // L4 设置：与新建工程同族，220ms settle 纯透明度淡入，不缩放/不位移，控件首帧即可命中。
    let dlg_alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::CALM);
    egui::Area::new(egui::Id::new("prefs"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + top))
        .show(ctx, |ui| {
            ui.set_opacity(dlg_alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(16.0))
                .show(ui, |ui| {
                    // 面板里所有 egui 自带控件（ComboBox / Slider / selectable_label / radio）都按 8 令牌那套画。
                    ui.set_style(themed_style(ctx));
                    ui.set_width(inner_w);
                    let p = ui.painter().clone();

                    // ---- 标题行：设置 + 右上角 ×（kit 图标幽灵，24×24，有键盘焦点态） ----------------
                    ui.horizontal(|ui| {
                        let title_g = p.layout_no_wrap(if zh { "设置" } else { "Settings" }.to_string(), egui::FontId::new(15.0, egui::FontFamily::Proportional), theme::ink());
                        let (tr, _) = ui.allocate_exact_size(egui::vec2(title_g.size().x + 6.0, 24.0), egui::Sense::hover());
                        p.galley(egui::pos2(tr.left(), tr.center().y - title_g.size().y * 0.5), title_g, theme::ink());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (rect, allocated) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                            let x_name = if zh { "关闭设置" } else { "Close settings" };
                            let resp = crate::ui::kit::icon_button(
                                ui,
                                rect,
                                allocated.id,
                                "×",
                                egui::FontId::new(17.0, egui::FontFamily::Proportional),
                                theme::surface(),
                                true,
                                x_name,
                            );
                            if crate::ui::kit::activated(ui, &resp) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    // ---- 分类胶囊：外观 / 字体与字号 / 语言与启动 / 保存与恢复；窄窗自动折两行 ----
                    let labels: [&str; 4] = if zh {
                        ["外观", "字体与字号", "语言与启动", "保存与恢复"]
                    } else {
                        ["Appearance", "Fonts & size", "Language & startup", "Saving & recovery"]
                    };
                    let tab_font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let widths: Vec<f32> = labels
                        .iter()
                        .map(|l| {
                            let tw = p.layout_no_wrap(l.to_string(), tab_font.clone(), theme::ink()).size().x;
                            (tw + crate::ui::kit::CAPSULE_DOT + crate::ui::kit::CAPSULE_DOT_GAP + 28.0).max(64.0)
                        })
                        .collect();
                    let mut placed: Vec<(f32, f32, f32)> = Vec::with_capacity(4);
                    let (mut tx, mut ty) = (0.0_f32, 0.0_f32);
                    for tw in &widths {
                        if tx > 0.0 && tx + *tw > inner_w {
                            tx = 0.0;
                            ty += 28.0 + 8.0;
                        }
                        placed.push((tx, ty, *tw));
                        tx += *tw + 8.0;
                    }
                    let tabs_h = ty + 28.0;
                    let (_, tabs_rect) = ui.allocate_space(egui::vec2(inner_w, tabs_h));
                    for (i, (l, (px, py, pw))) in labels.iter().zip(placed.iter()).enumerate() {
                        let rect = egui::Rect::from_min_size(egui::pos2(tabs_rect.left() + *px, tabs_rect.top() + *py), egui::vec2(*pw, 28.0));
                        let resp = crate::ui::kit::capsule(
                            ui,
                            rect,
                            egui::Id::new(("f43_prefs_tab", i)),
                            l,
                            page as usize == i,
                            theme::surface(),
                            true,
                            eframe::egui::accesskit::Role::Tab,
                            l,
                        );
                        if crate::ui::kit::activated(ui, &resp) {
                            page = i as u8;
                        }
                    }
                    ui.add_space(8.0);

                    // ---- 内容区：只滚当前页；标题/分类/底栏固定 ----
                    let frame_inner_max = max_h - 32.0;
                    let content_max_h = (frame_inner_max - 24.0 - 8.0 - tabs_h - 8.0 - 8.0 - 28.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt("f43_prefs_content")
                        .auto_shrink([false, true])
                        .max_height(content_max_h)
                        .show(ui, |ui| {
                            ui.set_width(inner_w);
                            match page {
                                0 => crate::ui::appearance::draw_page(ui, app, ctx, zh, inner_w),
                                1 => prefs_page_fonts(ui, app, zh, &mut changed),
                                2 => prefs_page_language_startup(ui, app, zh, &mut changed),
                                _ => prefs_page_save_recover(ui, app, zh, &mut changed),
                            }
                        });
                    ui.add_space(8.0);

                    // ---- 底栏：保存 / 恢复默认 / 配置路径（所有页共用） -----------------------------------
                    ui.horizontal(|ui| {
                        if ui.button(if zh { "保存" } else { "Save" }).clicked() {
                            app.persist_config();
                        }
                        if ui.button(if zh { "恢复默认" } else { "Reset" }).clicked() {
                            let keep_lang = app.config.lang.clone();
                            app.config = crate::config::Config::default();
                            app.config.lang = keep_lang;
                            app.zoom = app.config.zoom;
                            app.hot_exit = app.config.hot_exit != HotExit::Off;
                            // P5：恢复默认也要把运行时主题/明暗/外观草稿一起复位（以前只改 config，屏幕不变到重启）。
                            crate::ui::appearance::clear_state(ctx);
                            theme::set_mode(app.config.theme_mode());
                            theme::apply_config(&app.config);
                            theme::apply(ctx);
                            crate::win::set_border_color("lumen");
                            ctx.request_repaint();
                            page = 0;
                            changed = true;
                        }
                        ui.label(
                            egui::RichText::new(
                                crate::config::Config::path().map(|p| p.display().to_string()).unwrap_or_default(),
                            )
                            .size(10.5)
                            .color(theme::ink_faint()),
                        );
                    });
                });
        });

    if ctx.data(|d| d.get_temp::<u8>(page_id)) != Some(page) {
        ctx.data_mut(|d| d.insert_temp(page_id, page));
    }
    if changed {
        // 改完立刻落盘：用户不会记得再点保存（写不进去要弹提示，ST-11）
        app.persist_config();
        // 字体选择立刻生效（egui 允许随时 set_fonts）
        let cjk = if app.config.font_cjk.is_empty() { None } else { Some(std::path::Path::new(&app.config.font_cjk)) };
        let latin = if app.config.font_latin.is_empty() { None } else { Some(std::path::Path::new(&app.config.font_latin)) };
        // 「系统字体」下拉切字体时不装粗体：粗体只在启动时按窗口形态决定
        crate::fonts::install_tuned(ctx, cjk, latin, false);
    }
    if !open {
        app.prefs_open = false;
        // 每次关闭设置清掉页签选择与外观草稿/拾色态：下次打开回到「外观」页、从当前生效四色重建。
        ctx.data_mut(|d| d.remove::<u8>(page_id));
        crate::ui::appearance::clear_state(ctx);
    }
}
/// 「字体与字号」页：中/英文字体下拉 + 正文字号（旧首选项控件原样搬入，egui 原生控件走 themed_style）。
fn prefs_page_fonts(ui: &mut egui::Ui, app: &mut LumenApp, zh: bool, changed: &mut bool) {
    let fonts_list = crate::fonts::system_font_files();
    ui.label(egui::RichText::new(if zh { "中文字体" } else { "CJK font" }).size(12.0).color(theme::ink_dim()));
    egui::ComboBox::from_id_salt("font_cjk")
        .selected_text(if app.config.font_cjk.is_empty() {
            if zh { "自动".to_string() } else { "Auto".to_string() }
        } else {
            std::path::Path::new(&app.config.font_cjk)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| app.config.font_cjk.clone())
        })
        .show_ui(ui, |ui| {
            if ui.selectable_label(app.config.font_cjk.is_empty(), if zh { "自动" } else { "Auto" }).clicked() {
                app.config.font_cjk.clear();
                *changed = true;
            }
            for (name, path) in fonts_list.iter() {
                let sel = app.config.font_cjk == path.to_string_lossy();
                if ui.selectable_label(sel, name).clicked() {
                    app.config.font_cjk = path.to_string_lossy().to_string();
                    *changed = true;
                }
            }
        });
    ui.add_space(6.0);
    ui.label(egui::RichText::new(if zh { "英文字体" } else { "Latin font" }).size(12.0).color(theme::ink_dim()));
    egui::ComboBox::from_id_salt("font_latin")
        .selected_text(if app.config.font_latin.is_empty() {
            if zh { "自动".to_string() } else { "Auto".to_string() }
        } else {
            std::path::Path::new(&app.config.font_latin)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| app.config.font_latin.clone())
        })
        .show_ui(ui, |ui| {
            if ui.selectable_label(app.config.font_latin.is_empty(), if zh { "自动" } else { "Auto" }).clicked() {
                app.config.font_latin.clear();
                *changed = true;
            }
            for (name, path) in fonts_list.iter() {
                let sel = app.config.font_latin == path.to_string_lossy();
                if ui.selectable_label(sel, name).clicked() {
                    app.config.font_latin = path.to_string_lossy().to_string();
                    *changed = true;
                }
            }
        });
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "正文字号" } else { "Body text size" }).size(12.0).color(theme::ink_dim()));
    let mut zoom = app.config.zoom;
    ui.horizontal(|ui| {
        if ui.button("A-").clicked() {
            zoom = (zoom - 0.1).max(0.7);
            *changed = true;
        }
        ui.add(egui::Slider::new(&mut zoom, 0.7..=2.0).step_by(0.05).show_value(false));
        if ui.button("A+").clicked() {
            zoom = (zoom + 0.1).min(2.0);
            *changed = true;
        }
        ui.label(egui::RichText::new(format!("{:.0}%", zoom * 100.0)).size(11.5).color(theme::ink_faint()));
    });
    if (zoom - app.config.zoom).abs() > 0.001 {
        app.config.zoom = zoom;
        app.zoom = zoom;
        *changed = true;
    }
}

/// 「语言与启动」页：界面语言两选 + 启动时显示欢迎页 / 直接新建。
fn prefs_page_language_startup(ui: &mut egui::Ui, app: &mut LumenApp, zh: bool, changed: &mut bool) {
    ui.label(egui::RichText::new(if zh { "界面语言" } else { "Language" }).size(12.0).color(theme::ink_dim()));
    ui.horizontal(|ui| {
        let cur = app.lang;
        for (l, label) in [(crate::i18n::Lang::Zh, "中文"), (crate::i18n::Lang::En, "English")] {
            if ui.selectable_label(cur == l, label).clicked() && cur != l {
                app.lang = l;
                app.config.lang = l.as_config().to_string();
                *changed = true;
            }
        }
    });
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "启动时" } else { "On startup" }).size(12.0).color(theme::ink_dim()));
    use crate::config::StartupMode;
    let cur = app.config.startup();
    let modes = [
        (StartupMode::Welcome, if zh { "显示欢迎页" } else { "Welcome page" }),
        (StartupMode::File, if zh { "默认文件模式（空白未命名文档）" } else { "File mode (blank untitled document)" }),
        (StartupMode::Project, if zh { "默认工程模式（最近工程，或新建工程）" } else { "Project mode (recent project, or new project)" }),
    ];
    ui.horizontal_wrapped(|ui| {
        for (mode, label) in modes {
            if ui.selectable_label(cur == mode, label).clicked() && cur != mode {
                app.config.set_startup(mode);
                *changed = true;
            }
        }
    });
    ui.add_space(4.0);
    ui.label(egui::RichText::new(if zh { "下次启动生效。" } else { "Takes effect on next launch." }).size(11.0).color(theme::ink_faint()));
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "界面动效" } else { "Motion" }).size(12.0).color(theme::ink_dim()));
    use crate::config::MotionPref;
    let cur_m = app.config.motion;
    let opts = [
        (MotionPref::System, if zh { "跟随系统" } else { "Follow Windows" }),
        (MotionPref::Gentle, if zh { "轻柔" } else { "Gentle" }),
        (MotionPref::Off, if zh { "关闭" } else { "Off" }),
    ];
    ui.horizontal_wrapped(|ui| {
        for (m, label) in opts {
            if ui.selectable_label(cur_m == m, label).clicked() && cur_m != m {
                app.config.motion = m;
                // 即时生效：本帧就刷新 ctx 策略，不等重启也不等保存。
                crate::ui::motion::refresh(ui.ctx(), m);
                *changed = true;
            }
        }
    });
    ui.add_space(4.0);
    ui.label(egui::RichText::new(if zh {
        "轻柔：轻微淡入与落位，不移动正文；跟随系统时遵守 Windows「显示动画」；关闭后全部即时显示。"
    } else {
        "Gentle: brief fades and tiny settling, never moving document text. Follow Windows obeys the system animation switch; Off shows everything instantly."
    }).size(11.0).color(theme::ink_faint()));
    // 批 B：欢迎页最近卡片独立开关（默认开；旧配置 serde 默认 true；即时生效，changed→persist）。
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "欢迎页" } else { "Welcome page" }).size(12.0).color(theme::ink_dim()));
    let toggle_row = |ui: &mut egui::Ui, id: &str, label: &str, value: bool| -> bool {
        let mut v = value;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(30.0, 24.0), egui::Sense::hover());
            if crate::ui::kit::switch(ui, rect, egui::Id::new(id), v, true, label) { v = !v; }
            ui.label(egui::RichText::new(label).size(12.0).color(theme::ink()));
        });
        v
    };
    let vp = toggle_row(ui, "prefs_show_recent_projects", if zh { "显示最近工程" } else { "Show recent projects" }, app.config.show_recent_projects);
    if vp != app.config.show_recent_projects { app.config.show_recent_projects = vp; *changed = true; }
    ui.add_space(2.0);
    let vf = toggle_row(ui, "prefs_show_recent_files", if zh { "显示最近文件" } else { "Show recent files" }, app.config.show_recent_files);
    if vf != app.config.show_recent_files { app.config.show_recent_files = vf; *changed = true; }
    ui.add_space(4.0);
    ui.label(egui::RichText::new(if zh { "只在欢迎页列出；关闭后立即隐藏对应卡片区。" } else { "Shown only on the welcome page; turning one off hides that section immediately." }).size(11.0).color(theme::ink_faint()));
}

/// 「保存与恢复」页：关闭时会话三态 + 自动保存间隔。
fn prefs_page_save_recover(ui: &mut egui::Ui, app: &mut LumenApp, zh: bool, changed: &mut bool) {
    ui.label(egui::RichText::new(if zh { "关闭时" } else { "On exit" }).size(12.0).color(theme::ink_dim()));
    for (mode, label) in [
        (HotExit::Off, if zh { "不保存会话" } else { "Don't save" }),
        (HotExit::OnExit, if zh { "保存会话（关窗也保存）" } else { "Save session" }),
        (HotExit::OnExitAndWindowClose, if zh { "保存会话并保留窗口布局" } else { "Save session + layout" }),
    ] {
        if ui.radio(app.config.hot_exit == mode, label).clicked() {
            app.config.hot_exit = mode;
            app.hot_exit = mode != HotExit::Off;
            *changed = true;
            if mode == HotExit::Off {
                // off 必须真的不写盘：顺手把已有的会话文件删掉
                if let Some(root) = app.session_root() {
                    crate::session::clear(&root, std::process::id(), true);
                }
            }
        }
    }
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "自动保存" } else { "Autosave" }).size(12.0).color(theme::ink_dim()));
    let mut secs = app.config.autosave_secs;
    ui.horizontal(|ui| {
        ui.add(egui::Slider::new(&mut secs, 0..=300).step_by(15.0).suffix(" s"));
        if secs == 0 {
            ui.label(egui::RichText::new(if zh { "关" } else { "off" }).size(11.5).color(theme::ink_faint()));
        }
    });
    if secs != app.config.autosave_secs {
        app.config.autosave_secs = secs;
        *changed = true;
    }
}
/// 批 C：报告/快捷键/崩溃日志等浮层的关闭键统一为矢量圆头 ×（kit 图标幽灵，22×22，hover/focus/a11y 保留）。
fn prefs_close_button(ui: &mut egui::Ui, name: &str) -> bool {
    let (rect, allocated) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
    let resp = crate::ui::kit::icon_button(ui, rect, allocated.id, "×", egui::FontId::new(17.0, egui::FontFamily::Proportional), theme::surface(), true, name);
    crate::ui::kit::activated(ui, &resp)
}

/// 导入降级报告：告诉用户"哪一段丢了什么"
pub fn draw_import_report(ctx: &egui::Context, app: &mut LumenApp) {
    let Some((title, summary, detail)) = app.import_report.clone() else { return };
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 知道了（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::ImportReport, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    // 和首选项/快捷键/崩溃日志**同一套面板**：无框线、surface 底、右上角 ×。
    // （原来用 `egui::Window`，自带系统灰底和标题栏，和本体完全两个画风）
    let screen = ctx.screen_rect();
    let w = 520.0_f32;
    egui::Area::new(egui::Id::new("import_report"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 80.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.set_style(themed_style(ctx));
                    ui.set_width(w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "导入报告" } else { "Import report" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(4.0);
            ui.label(egui::RichText::new(&title).size(13.0).color(theme::ink()));
            ui.label(egui::RichText::new(&summary).size(12.0).color(theme::ink_dim()));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&detail)
                            .size(11.5)
                            .family(egui::FontFamily::Monospace),
                    )
                    .wrap(),
                );
            });
            ui.add_space(8.0);
            if ui.button(if zh { "知道了" } else { "OK" }).clicked() {
                app.import_report = None;
            }
                });
        });
    if !open {
        app.import_report = None;
    }
}


/// 快捷键面板的内边距（UI-30）：右边单独 10pt，滚动条就落在这条带子里。
const MARGIN_L: f32 = 14.0;
const MARGIN_R: f32 = 10.0;
/// 给浮动滚动条让出的宽度（egui 0.29 默认 `ScrollStyle::floating`，条宽 10pt、不占布局）
const SCROLL_RESERVE: f32 = 10.0;

/// 快捷键一览：**从 `shortcuts::ALL` 生成**，不再手写（手写过一次就和真实绑定脱节）
///
/// UI-30（用户截图）：竖滚动条卡在面板**中间**，右边留一大片空白。根因是
/// `ScrollArea` 默认 `auto_shrink = [true, true]` —— 横轴会**缩到内容宽度**，滚动条
/// 就贴在内容右缘，而不是面板右缘。三处一起改：
/// ①`auto_shrink([false, true])` 让视口横向撑满；
/// ②内容 `set_min_width(available_width())`，行宽不写死；
/// ③右边距单独收到 `MARGIN_R`（10pt），滚动条正好落在面板最右边 8~12pt 里。
pub fn draw_shortcuts(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.shortcuts_open {
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 关闭（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::Shortcuts, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let w = 520.0_f32;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    egui::Area::new(egui::Id::new("shortcuts"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 70.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin {
                    left: MARGIN_L,
                    right: MARGIN_R,
                    top: 14.0,
                    bottom: 14.0,
                })
                .show(ui, |ui| {
                    ui.set_style(themed_style(ctx));
                    ui.set_width(w - MARGIN_L - MARGIN_R);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "快捷键" } else { "Shortcuts" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    // 列表高度跟着窗口走：矮窗（640×420）下 440 会裁掉底部几行
                    let list_h = (screen.height() - 190.0).clamp(160.0, 440.0);
                    // UI-30②：egui 0.29 的浮动滑块**不悬停时透明度是 0**（等于不存在），
                    // 用户看不出"这面板还能往下滚"。只在本面板作用域里把它调成常显：
                    // 细条（floating 2pt）+ 墨色 45%，悬停时加深加粗。
                    {
                        let s = &mut ui.style_mut().spacing.scroll;
                        s.dormant_handle_opacity = 0.45;
                        s.active_handle_opacity = 0.75;
                        s.interact_handle_opacity = 1.0;
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .max_height(list_h)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            // 行宽 = 视口宽 - 滚动条让位（u 浮动条宽 10pt，不占布局，得自己避）
                            let row_w = (ui.available_width() - SCROLL_RESERVE).max(120.0);
                            // 键位列按视口宽的比例取，1280 宽窗下不会把说明挤成省略号
                            let k_w = (row_w * 0.34).clamp(96.0, 176.0);
                            let d_w = (row_w - k_w - ui.spacing().item_spacing.x).max(80.0);
                            let mut last: Option<crate::shortcuts::Group> = None;
                            for sc in crate::shortcuts::ALL {
                                if last != Some(sc.group) {
                                    if last.is_some() {
                                        ui.add_space(8.0);
                                    }
                                    ui.label(
                                        egui::RichText::new(sc.group.label(zh))
                                            .size(11.5)
                                            .color(theme::ink_faint()),
                                    );
                                    last = Some(sc.group);
                                }
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [k_w, 16.0],
                                        egui::Label::new(
                                            egui::RichText::new(sc.keys)
                                                .size(12.0)
                                                .family(egui::FontFamily::Monospace)
                                                .color(theme::ink_dim()),
                                        ),
                                    );
                                    ui.add_sized(
                                        [d_w, 16.0],
                                        egui::Label::new(
                                            egui::RichText::new(if zh { sc.zh } else { sc.en })
                                                .size(12.5)
                                                .color(theme::ink()),
                                        )
                                        .truncate(),
                                    );
                                });
                            }
                        });
                });
        });
    if !open {
        app.shortcuts_open = false;
    }
}


/// 崩溃日志窗口：告诉用户"崩了去哪儿看"，并把最后几十行直接摆出来。
/// 之前只有 panic hook 写文件，界面上没有任何入口——用户根本不知道该找什么。
pub fn draw_crash(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.crash_open {
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 关闭（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::Crash, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let w = 620.0_f32;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    egui::Area::new(egui::Id::new("crash"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 80.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.set_width(w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "崩溃日志" } else { "Crash log" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    match &app.crash_info {
                        Some((path, body)) => {
                            ui.label(egui::RichText::new(path).size(11.0).color(theme::ink_faint()));
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(body).size(11.0).family(egui::FontFamily::Monospace),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(if zh {
                                    "没有崩溃记录（这是好事）"
                                } else {
                                    "No crashes recorded"
                                })
                                .size(12.5)
                                .color(theme::ink_dim()),
                            );
                        }
                    }
                });
        });
    if !open {
        app.crash_open = false;
    }
}

/// 读崩溃日志：没有就返回 None
pub fn read_crash_log() -> Option<(String, String)> {
    let path = std::env::current_exe()
        .ok()?
        .parent()?
        .join("lumen-crash.log");
    let body = std::fs::read_to_string(&path).ok()?;
    // 只摆最后 200 行，别让一个巨大的日志把界面拖死
    let tail: Vec<&str> = body.lines().rev().take(200).collect();
    let mut text: String = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
    if text.is_empty() {
        text = "(空)".into();
    }
    Some((path.display().to_string(), text))
}
