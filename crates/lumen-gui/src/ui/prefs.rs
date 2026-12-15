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
    if !app.prefs_open {
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）。
    app.replay_keys_for(crate::app::ModalLayer::Prefs, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut open = app.prefs_open;
    let mut changed = false;
    // Esc = 关闭（G-23）。其余浮层（命令面板/查找条/工程搜索）都支持 Esc，
    // 只有首选项不支持，用户按了没反应只能去够右上角的 ×。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }

    // 用 Area + Frame，不用 egui::Window —— 实测 Window 在我们的绘制顺序里画不出来
    let screen = ctx.screen_rect();
    let w = 400.0_f32;
    // 面板最多吃到窗口高度的 80%：矮窗口（640×420）下原本底部 242px 连保存按钮都点不到，
    // 现在超出的部分滚动（审计 A04-prefs-裁底）。
    let max_h = (screen.height() * 0.8).max(160.0);
    egui::Area::new(egui::Id::new("prefs"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 90.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
            // 面板里所有 egui 自带控件（ComboBox / Slider / selectable_label / radio）
            // 都按 8 令牌那套画：不依赖"外面调过 theme::apply"，也不给默认蓝灰留口子。
            ui.set_style(themed_style(ctx));
            ui.set_width(w - 28.0);
            egui::ScrollArea::vertical()
                .max_height(max_h - 40.0)
                .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(if zh { "首选项" } else { "Preferences" }).size(14.0).color(theme::ink()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("×").clicked() {
                        open = false;
                    }
                });
            });
            ui.add_space(6.0);

            // 字体：接入系统字体目录（用户要求"中英字体可选"）
            {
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
                            changed = true;
                        }
                        for (name, path) in fonts_list.iter() {
                            let sel = app.config.font_cjk == path.to_string_lossy();
                            if ui.selectable_label(sel, name).clicked() {
                                app.config.font_cjk = path.to_string_lossy().to_string();
                                changed = true;
                            }
                        }
                    });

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
                            changed = true;
                        }
                        for (name, path) in fonts_list.iter() {
                            let sel = app.config.font_latin == path.to_string_lossy();
                            if ui.selectable_label(sel, name).clicked() {
                                app.config.font_latin = path.to_string_lossy().to_string();
                                changed = true;
                            }
                        }
                    });
                ui.add_space(8.0);
            }

            // 启动行为：欢迎页 vs 直接开一个未命名.md
            ui.label(egui::RichText::new(if zh { "启动时" } else { "On startup" }).size(12.0).color(theme::ink_dim()));
            ui.horizontal(|ui| {
                let mut welcome = app.config.show_welcome;
                if ui.selectable_label(welcome, if zh { "显示欢迎页" } else { "Welcome page" }).clicked() {
                    welcome = true;
                }
                if ui.selectable_label(!welcome, if zh { "直接新建未命名.md" } else { "Open Untitled.md" }).clicked() {
                    welcome = false;
                }
                if welcome != app.config.show_welcome {
                    app.config.show_welcome = welcome;
                    changed = true;
                }
            });
            ui.add_space(8.0);

            // 界面语言（用户要求：从中英徽章/菜单挪到这里）
            ui.label(egui::RichText::new(if zh { "界面语言" } else { "Language" }).size(12.0).color(theme::ink_dim()));
            ui.horizontal(|ui| {
                let cur = app.lang;
                for (l, label) in [
                    (crate::i18n::Lang::Zh, "中文"),
                    (crate::i18n::Lang::En, "English"),
                ] {
                    if ui.selectable_label(cur == l, label).clicked() && cur != l {
                        app.lang = l;
                        // G-27/G-30：以前只改内存里的 `app.lang`，`config.json` 的 `lang`
                        // 永远是空的 → 下次启动又变回中文（2026-12-15 复核发现）。
                        app.config.lang = l.as_config().to_string();
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);

            // 正文字号
            ui.add_space(4.0);
            ui.label(egui::RichText::new(if zh { "正文字号" } else { "Font size" }).size(12.0).color(theme::ink_dim()));
            let mut zoom = app.config.zoom;
            ui.horizontal(|ui| {
                if ui.button("A-").clicked() {
                    zoom = (zoom - 0.1).max(0.7);
                    changed = true;
                }
                ui.add(egui::Slider::new(&mut zoom, 0.7..=2.0).step_by(0.05).show_value(false));
                if ui.button("A+").clicked() {
                    zoom = (zoom + 0.1).min(2.0);
                    changed = true;
                }
                ui.label(egui::RichText::new(format!("{:.0}%", zoom * 100.0)).size(11.5).color(theme::ink_faint()));
            });
            if (zoom - app.config.zoom).abs() > 0.001 {
                app.config.zoom = zoom;
                app.zoom = zoom;
                changed = true;
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // 主题：两档，点一下当场换（不用"保存"再重启）
            ui.label(egui::RichText::new(if zh { "主题" } else { "Theme" }).size(12.0).color(theme::ink_dim()));
            let cur = theme::mode();
            ui.horizontal(|ui| {
                if ui
                    .radio(cur == theme::Mode::Light, if zh { "纸白" } else { "Light" })
                    .clicked()
                    && cur != theme::Mode::Light
                {
                    app.set_theme(theme::Mode::Light, ctx);
                    changed = true;
                }
                if ui
                    .radio(cur == theme::Mode::Dark, if zh { "深色" } else { "Dark" })
                    .clicked()
                    && cur != theme::Mode::Dark
                {
                    app.set_theme(theme::Mode::Dark, ctx);
                    changed = true;
                }
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // 会话恢复三态
            ui.label(egui::RichText::new(if zh { "关闭时" } else { "On exit" }).size(12.0).color(theme::ink_dim()));
            for (mode, label) in [
                (HotExit::Off, if zh { "不保存会话" } else { "Don't save" }),
                (HotExit::OnExit, if zh { "保存会话（关窗也保存）" } else { "Save session" }),
                (HotExit::OnExitAndWindowClose, if zh { "保存会话并保留窗口布局" } else { "Save session + layout" }),
            ] {
                if ui.radio(app.config.hot_exit == mode, label).clicked() {
                    app.config.hot_exit = mode;
                    app.hot_exit = mode != HotExit::Off;
                    changed = true;
                    if mode == HotExit::Off {
                        // off 必须真的不写盘：顺手把已有的会话文件删掉
                        if let Some(root) = app.session_root() {
                            crate::session::clear(&root, std::process::id(), true);
                        }
                    }
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // 自动保存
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
                changed = true;
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button(if zh { "保存" } else { "Save" }).clicked() {
                    app.persist_config();
                }
                if ui.button(if zh { "恢复默认" } else { "Reset" }).clicked() {
                    let keep_lang = app.config.lang.clone();
                    app.config = crate::config::Config::default();
                    app.config.lang = keep_lang;
                    app.zoom = app.config.zoom;
                    changed = true;
                }
                ui.label(egui::RichText::new(
                    crate::config::Config::path().map(|p| p.display().to_string()).unwrap_or_default(),
                ).size(10.5).color(theme::ink_faint()));
            });
                });
            });
        });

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
    }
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
                            if ui.button("×").clicked() {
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
                            if ui.button("×").clicked() {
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
                            if ui.button("×").clicked() {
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
