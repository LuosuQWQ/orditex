//! 自绘标题栏：拖动 / 双击最大化 / 最小化-最大化-关闭
use eframe::egui::{self, Align2, Rect, Sense, Stroke, Vec2};

use crate::app::OrditexApp;
use crate::i18n::{t, Key};
use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::Role;

/// 批 B：窗口最大化/还原按钮的矢量几何（绘制与无头 probe 共用）。
/// 普通窗口：1 个单方框（最大化）；全屏或系统最大化：2 个错位重叠的圆角方框（restore）。
pub fn window_max_glyph_rects(button_rect: Rect, fullscreen: bool, maximized: bool) -> Vec<Rect> {
    let c = button_rect.center();
    if fullscreen || maximized {
        let size = Vec2::new(9.0, 9.0);
        vec![
            Rect::from_center_size(egui::pos2(c.x + 1.5, c.y - 1.5), size),
            Rect::from_center_size(egui::pos2(c.x - 1.5, c.y + 1.5), size),
        ]
    } else {
        vec![Rect::from_center_size(c, Vec2::new(9.0, 8.0))]
    }
}

pub fn draw(ctx: &egui::Context, app: &mut OrditexApp, detached: bool) {
    egui::TopBottomPanel::top("titlebar")
        .exact_height(theme::TITLE_BAR_H)
        .show_separator_line(false)
        .frame(egui::Frame::none().fill(theme::chrome()))
        .show(ctx, |ui| {
            let rect = ui.max_rect();


            // 右侧窗口按钮
            let bw = 46.0;
            let bh = theme::TITLE_BAR_H;
            let close_rect = Rect::from_min_size(egui::pos2(rect.right() - bw, rect.top()), Vec2::new(bw, bh));
            let max_rect = close_rect.translate(Vec2::new(-bw, 0.0));
            let min_rect = max_rect.translate(Vec2::new(-bw, 0.0));

            let zh = app.lang == crate::i18n::Lang::Zh;
            let label_font = egui::FontId::new(14.5, egui::FontFamily::Proportional);
            // 三个窗口键只有图标、没有文字：名字得自己给，否则读屏器只能念"按钮"
            let draw_btn = |rect: Rect, glyph: &str, name: &str, danger: bool| -> bool {
                let resp = a11y::interact(
                    ui,
                    rect,
                    egui::Id::new(("winbtn", glyph)),
                    Sense::click(),
                    Role::Button,
                    name,
                );
                if resp.hovered() {
                    let fill = if danger {
                        theme::danger_soft()
                    } else {
                        theme::hover()
                    };
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(6.0, 5.0)), egui::Rounding::same(5.0), fill);
                }
                let color = if danger && resp.hovered() {
                    egui::Color32::WHITE
                } else {
                    theme::ink_dim()
                };
                if glyph == "×" {
                    crate::ui::kit::paint_close_x(ui.painter(), rect.center(), 4.6, egui::Stroke::new(1.5_f32, color));
                } else {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, label_font.clone(), color);
                }
                resp.clicked()
            };

            if draw_btn(min_rect, "—", if zh { "最小化" } else { "Minimize" }, false) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            // 批 B：最大化/还原/全屏按钮统一为灰墨描边矢量 icon（无方框字形、无 accent 大底）。
            let max_name = if app.fullscreen { if zh { "退出全屏" } else { "Exit full screen" } } else if app.maximized { if zh { "还原" } else { "Restore" } } else if zh { "最大化" } else { "Maximize" };
            let resp = a11y::interact(ui, max_rect, egui::Id::new(("winbtn", "max_restore")), Sense::click(), Role::Button, max_name).on_hover_text(max_name);
            let active = resp.hovered() || resp.is_pointer_button_down_on();
            let bg = if active { theme::hover() } else { theme::chrome() };
            if active { ui.painter().rect_filled(max_rect.shrink2(Vec2::new(6.0, 5.0)), egui::Rounding::same(5.0), bg); }
            let st = Stroke::new(1.3_f32, if active { theme::ink() } else { theme::ink_dim() });
            let shapes = window_max_glyph_rects(max_rect, app.fullscreen, app.maximized);
            if shapes.len() == 1 {
                ui.painter().rect_stroke(shapes[0], egui::Rounding::same(1.6), st);
            } else {
                ui.painter().rect_stroke(shapes[0], egui::Rounding::same(1.6), st);
                ui.painter().rect_filled(shapes[1], egui::Rounding::same(1.6), bg);
                ui.painter().rect_stroke(shapes[1], egui::Rounding::same(1.6), st);
            }
            if resp.clicked() {
                if app.fullscreen { app.exit_fullscreen(ctx); } else { app.set_maximized(ctx, !app.maximized); }
            }
            if draw_btn(close_rect, "×", if zh { "关闭窗口" } else { "Close window" }, true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }

            // 左侧：品牌 + 菜单（去掉 orditex 左侧装饰圆点；保留 20pt 内边距，菜单命中不贴窗口角落）。
            let mut x = rect.left() + 20.0;
            // 菜单：`orditex | 文件 | 编辑 | 视图`；只有打开工程时才多出最右的「工程 / Project」。
            // 槽位编号固定（0..=3 老菜单，4=工程），增删可见菜单不会改变老菜单的命中 id / 用例定位。
            // 「帮助」整个去掉（用户要求）：「关于 / 快捷键」进了 orditex 下拉。
            let mut menus: Vec<(usize, &'static str)> = vec![
                (0usize, "Orditex"),
                (1usize, t(app.lang, Key::File)),
                (2usize, t(app.lang, Key::Edit)),
                (3usize, t(app.lang, Key::View)),
            ];
            if app.project.is_some() {
                menus.push((PROJECT_MENU_SLOT, if zh { "工程" } else { "Project" }));
            }
            // 工程关闭 / 切到无工程时，若正好还开着工程菜单，直接收起（不留不可达的 menu_open=Some(4)）。
            if let Some(open) = app.menu_open {
                if !menus.iter().any(|(slot, _)| *slot == open) {
                    app.menu_open = None;
                }
            }
            for (idx, text) in menus.iter().copied() {
                let galley = ui.painter().layout_no_wrap(
                    text.to_string(),
                    egui::FontId::new(14.0, egui::FontFamily::Proportional),
                    theme::ink(),
                );
                let pos = egui::pos2(x, rect.center().y - galley.size().y * 0.5);
                let hit = Rect::from_min_size(pos, galley.size()).expand(6.0);
                // 菜单按钮：名字就是菜单文字（"文件"/"编辑"…），读屏器靠它找到菜单栏
                let resp = a11y::interact(ui, hit, egui::Id::new(("menu", idx)), Sense::click(), Role::MenuItem, text);
                let open = app.menu_open == Some(idx);
                if resp.hovered() || open {
                    ui.painter()
                        .rect_filled(hit, egui::Rounding::same(5.0), theme::surface_2());
                }
                ui.painter().galley(pos, galley.clone(), theme::ink());
                if resp.clicked() {
                    app.menu_open = if open { None } else { Some(idx) };
                    app.menu_opened_at = ctx.input(|i| i.time);
                }
                // 已经有一个菜单开着时，指针移到别的标题上就切过去（Windows 的标准行为）
                if !open && app.menu_open.is_some() && resp.hovered() {
                    app.menu_open = Some(idx);
                }
                if open {
                    draw_menu(ctx, app, idx, egui::pos2(hit.left(), rect.bottom() + 2.0));
                }
                x += galley.size().x + 18.0;
            }

            // 中英切换徽章已去掉（用户要求）：语言设置进了「首选项」。

            // 顶栏中部常显的工作视图分段控件「正文 | 卡片」（大纲已撤；拆出去的单文档窗口不画）。
            // 当前项 = accent_sel + accent 点（kit capsule RadioButton）；点一下直接把中栏切成对应 L2 视图。
            // 实机反馈：工作室的「文件模式」（无工程）里板式三态不可选，就不画；工程打开/切回才有。
            // 不画时不占位、不进标题拖动区抠洞（整段照旧可拖）；detached 单文档窗同样不画。
            // 批 C：欢迎态与 draw_window 的 welcome_now 同条件（show_welcome && buffer空 && !palette_open && !board_open）；detached 不画。
            // 工程关闭最后一个标签退回欢迎页时，顶栏不能还挂着「正文/卡片」，也不占位，拖动区恢复整段。
            let welcome_now = {
                use orditex_core::TextBuffer;
                app.doc().show_welcome && app.doc().buffer.len_bytes() == 0 && !app.palette_open && !app.board_open
            };
            let switch_tray = if detached || app.project.is_none() || welcome_now {
                app.view_switch_hits = crate::ui::corkboard::ViewSwitchHits::default();
                None
            } else {
                draw_view_switch(ui, app, x, min_rect.left(), zh)
            };

            // 拆出去的窗口**没有标签栏**，文档名原来哪儿都不显示（用户："标题里显示未命名"）。
            // 这里把它画在标题栏正中间：`文档名 — orditex`，脏文档带一个圆点（UI-24）。
            if detached {
                let title = app.doc().title.clone();
                let dirty = app.doc().dirty;
                let name = if title.is_empty() {
                    if zh { "未命名".to_string() } else { "Untitled".to_string() }
                } else {
                    title
                };
                let text = if dirty { format!("{name} •") } else { name };
                let g = ui.painter().layout_no_wrap(
                    text,
                    egui::FontId::new(13.5, egui::FontFamily::Proportional),
                    theme::ink_dim(),
                );
                let cx = (rect.left() + rect.right()) * 0.5;
                let pos = egui::pos2(cx - g.size().x * 0.5, rect.center().y - g.size().y * 0.5);
                // 名字压在菜单右侧、窗口按钮左侧之间：太挤就不画（宁可没有，也不要盖住按钮）
                if pos.x > x + 12.0 && pos.x + g.size().x < min_rect.left() - 12.0 {
                    ui.painter().galley(pos, g, theme::ink_dim());
                }
            }

            // 拖动区：菜单右侧 → 窗口按钮左侧；中间留给视图分段控件，拖动区分成左右两段，不让拖拽抢走按钮点击。
            if let Some(tray) = switch_tray {
                let left = Rect::from_min_max(
                    egui::pos2(x + 10.0, rect.top()),
                    egui::pos2((tray.left() - 8.0).max(x + 10.0), rect.bottom()),
                );
                drag_region(ctx, ui, app, left, "titlebar_drag", detached);
                let right = Rect::from_min_max(
                    egui::pos2(tray.right() + 8.0, rect.top()),
                    egui::pos2(min_rect.left() - 8.0, rect.bottom()),
                );
                drag_region(ctx, ui, app, right, "titlebar_drag_right", detached);
            } else {
                let drag = Rect::from_min_max(
                    egui::pos2(x + 10.0, rect.top()),
                    egui::pos2(min_rect.left() - 8.0, rect.bottom()),
                );
                drag_region(ctx, ui, app, drag, "titlebar_drag", detached);
            }
        });
}

/// 标题栏空白处：单击不移动窗口；拖动超过 max_click_dist 才发 `ViewportCommand::StartDrag`（winit `drag_window`）；
/// 原地快速两击由 egui 判 `double_clicked()` 切换最大化。按下沿绝不 ReleaseCapture/进模态移动循环，否则吞掉第一击 release 破坏双击。
fn drag_region(ctx: &egui::Context, ui: &mut egui::Ui, app: &mut OrditexApp, drag: Rect, id: &str, _detached: bool) {
    if drag.width() < 2.0 || drag.height() < 2.0 {
        return;
    }
    let resp = ui.interact(drag, egui::Id::new(id), Sense::click_and_drag());
    let vp = ctx.viewport_id();
    let max_click_dist = ctx.options(|o| o.input_options.max_click_dist);
    let (pressed_in, press_origin, down, cur_pos) = ctx.input(|i| {
        (
            i.pointer.primary_pressed() && i.pointer.press_origin().map(|p| drag.contains(p)).unwrap_or(false),
            i.pointer.press_origin(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
        )
    });
    if pressed_in {
        if let Some(pos) = press_origin {
            app.titlebar_press_origin = Some((vp, pos));
        }
    }
    if app.titlebar_press_origin.map(|(v, _)| v == vp).unwrap_or(false) && !down {
        app.titlebar_press_origin = None;
        if !app.snap_drag.is_busy() {
            app.suppress_drag_until_release = false;
        }
    }
    let want_drag = app.titlebar_press_origin
        .and_then(|(v, origin)| if v == vp && down && !app.suppress_drag_until_release && !app.snap_drag.is_busy() { cur_pos.map(|cur| origin.distance(cur) > max_click_dist) } else { None })
        .unwrap_or(false);
    if want_drag {
        app.titlebar_press_origin = None;
        if app.fullscreen {
            // 全屏只有出现拖动意图才退出；由 pump_fullscreen_drag 等视口普通化后发一次 StartDrag。
            app.leave_fullscreen_for_drag(ctx);
        } else {
            app.suppress_drag_until_release = false;
            app.snap_drag.cancel();
            app.snap_drag_hint = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }
    if resp.double_clicked() && !app.fullscreen {
        app.titlebar_press_origin = None;
        app.snap_drag.cancel();
        app.suppress_drag_until_release = false;
        app.snap_drag_hint = false;
        app.set_maximized(ctx, !app.maximized);
    }
}

/// 顶栏可见的「正文 | 卡片」两态分段控件。返回托盘矩形（没画/放不下返回 None）。
/// 宽裕时用全称（英文 Editor / Corkboard），窄窗自动退到短标签（Write / Cards）并收紧内距；
/// 放在菜单右侧到窗口按钮左侧的可用空间里居中（空间不够时左靠可容纳处），不遮菜单/窗口键。
fn draw_view_switch(ui: &mut egui::Ui, app: &mut OrditexApp, menus_end: f32, min_left: f32, zh: bool) -> Option<Rect> {
    use crate::ui::corkboard::MainView;
    use crate::ui::kit;
    app.view_switch_hits = crate::ui::corkboard::ViewSwitchHits::default();
    let avail_l = menus_end + 8.0;
    let avail_r = min_left - 8.0;
    let avail = avail_r - avail_l;
    if avail < 100.0 {
        return None;
    }
    let font = egui::FontId::new(kit::CAPSULE_FONT_PX, egui::FontFamily::Proportional);
    let tint = theme::surface();
    let gap = 2.0_f32;
    let pad = 3.0_f32;
    let cap_h = 24.0_f32;
    let tray_h = cap_h + pad * 2.0;
    let widths_for = |ui: &egui::Ui, compact: bool, extra_pad: f32| -> Vec<f32> {
        MainView::ALL
            .iter()
            .map(|v| {
                let label = v.label(zh, compact);
                let tw = ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x;
                // 正文/卡片两态去掉前置圆点：宽度只按文字+内距称量，不预留圆点槽，也不影响其它带点选择器。
                (tw + extra_pad).max(46.0)
            })
            .collect()
    };
    // 先全称，再短标签，再仅在极端窄窗里收紧横向内距。
    let mut compact = false;
    let mut extra = 16.0;
    let mut widths = widths_for(ui, false, extra);
    let tray_w_for = |ws: &[f32]| ws.iter().sum::<f32>() + gap * (ws.len().saturating_sub(1)) as f32 + pad * 2.0;
    if tray_w_for(&widths) > avail {
        compact = true;
        widths = widths_for(ui, true, extra);
    }
    // 工程模式多出「工程 / Project」菜单后，窄窗中部更紧：逐档收紧胶囊横向内距（不缩字号/命中高度）。
    if tray_w_for(&widths) > avail {
        for tier in [10.0_f32, 8.0, 6.0, 4.0, 2.0, 0.0] {
            extra = tier;
            widths = widths_for(ui, compact, extra);
            if tray_w_for(&widths) <= avail {
                break;
            }
        }
    }
    let tray_w = tray_w_for(&widths);
    if tray_w > avail + 0.5 {
        return None;
    }
    let rect = ui.max_rect();
    let want_x = (avail_l + avail_r) * 0.5 - tray_w * 0.5;
    let tray_x = want_x.clamp(avail_l, (avail_r - tray_w).max(avail_l));
    let tray = Rect::from_min_size(egui::pos2(tray_x, rect.center().y - tray_h * 0.5), Vec2::new(tray_w, tray_h));
    ui.painter().rect_filled(tray, egui::Rounding::same(theme::RADIUS_SMALL + 1.0), tint);
    let mut hits = crate::ui::corkboard::ViewSwitchHits::default();
    hits.tray = tray;
    let mut picked: Option<MainView> = None;
    let mut cx = tray.left() + pad;
    let current = app.main_view();
    for (i, view) in MainView::ALL.iter().enumerate() {
        let label = view.label(zh, compact);
        let r = Rect::from_min_size(egui::pos2(cx, tray.center().y - cap_h * 0.5), Vec2::new(widths[i], cap_h));
        let resp = kit::capsule_no_dot(
            ui,
            r,
            egui::Id::new(("f43_view_switch", i)),
            label,
            current == *view,
            tint,
            true,
            Role::RadioButton,
            view.a11y(zh),
        );
        let resp = resp.on_hover_text(view.tip(zh));
        if kit::activated(ui, &resp) {
            picked = Some(*view);
        }
        match view {
            MainView::Editor => hits.editor = r,
            MainView::Corkboard => hits.cards = r,
            MainView::Outliner => hits.outline = r,
        }
        cx += widths[i] + gap;
    }
    app.view_switch_hits = hits;
    if let Some(v) = picked {
        app.main_view_set(v);
    }
    Some(tray)
}







/// 顶层「工程 / Project」菜单的固定槽位（只在 `app.project.is_some()` 时出现在菜单栏；
/// `menu_items(app, 4)` 在无工程时返回空表）。
pub const PROJECT_MENU_SLOT: usize = 4;

/// 菜单内容：全部走既有命令，不新造逻辑。槽位 0=orditex / 1=文件 / 2=编辑 / 3=视图 / 4=工程（仅工程模式）。
///
/// 作用域（实机反馈 3+7）：工程专属动作只住在「工程」菜单，视图/编辑只留通用项；
/// 无工程时 `menu_items(app, PROJECT_MENU_SLOT)` 为空，调用方也不应画这个顶层菜单。
/// `pub` 是为了让用例能断言"某个入口还在菜单里"（帮助菜单删掉时曾漏搬「崩溃日志…」）。
pub fn menu_items(app: &OrditexApp, which: usize) -> Vec<(&'static str, &'static str, Option<orditex_core::CommandId>, MenuAction)> {
    use orditex_core::CommandId::*;
    let zh = app.lang == crate::i18n::Lang::Zh;
    let t = |z: &'static str, e: &'static str| if zh { z } else { e };
    match which {
        // 0 = orditex（应用菜单）：关于 / 快捷键 / 首选项 / 崩溃日志 / 退出
        0 => vec![
            (t("关于 Orditex", "About Orditex"), "", None, MenuAction::About),
            (t("检查更新…", "Check for updates…"), "", None, MenuAction::CheckUpdate),
            (t("快捷键一览…", "Keyboard shortcuts…"), "", None, MenuAction::Shortcuts),
            (t("首选项…", "Preferences…"), crate::shortcuts::hint("view.prefs"), None, MenuAction::ShowPrefs),
            (t("崩溃日志…", "Crash log…"), "", None, MenuAction::ShowCrashLog),
            (t("清空用户数据…", "Clear user data…"), "", None, MenuAction::ClearUserData),
            (t("退出", "Quit"), "", None, MenuAction::Quit),
        ],
        // 1 = 文件（完全通用：新建/打开/保存/导出/导入/关闭标签）
        1 => vec![
            (t("新建工程…", "New project…"), "", None, MenuAction::NewProject),
            (t("打开工程…", "Open project…"), "", None, MenuAction::OpenProject),
            (t("新建", "New"), crate::shortcuts::hint("doc.new"), None, MenuAction::NewDoc),
            (t("打开文件…", "Open file…"), crate::shortcuts::hint("doc.open"), None, MenuAction::OpenFile),
            (t("打开文件夹…", "Open folder…"), "", None, MenuAction::OpenFolder),
            (t("保存", "Save"), crate::shortcuts::hint("doc.save"), Some(DocSave), MenuAction::Command),
            (t("另存为…", "Save as…"), "", Some(DocSaveAs), MenuAction::Command),
            (t("导出为 Word…", "Export as Word…"), "", None, MenuAction::ExportDocx),
            (t("导出为 HTML…", "Export as HTML…"), "", None, MenuAction::ExportHtml),
            (t("打开 Word 文档…", "Open Word document…"), "", None, MenuAction::ImportDocx),
            (t("保存为项目…", "Save as project…"), "", None, MenuAction::SaveAsProject),
        ],
        // 2 = 编辑（只留通用：撤销重做、行内格式、单文件查找替换、排版、插图）
        2 => vec![
            (t("撤销", "Undo"), crate::shortcuts::hint("edit.undo"), None, MenuAction::Undo),
            (t("重做", "Redo"), crate::shortcuts::hint("edit.redo"), None, MenuAction::Redo),
            (t("粗体", "Bold"), crate::shortcuts::hint("fmt.bold"), Some(FmtBold), MenuAction::Command),
            (t("斜体", "Italic"), "", Some(FmtItalic), MenuAction::Command),
            (t("删除线", "Strikethrough"), "", Some(FmtStrike), MenuAction::Command),
            (t("查找…", "Find…"), crate::shortcuts::hint("nav.find"), None, MenuAction::Find),
            (t("替换…", "Replace…"), crate::shortcuts::hint("nav.replace"), None, MenuAction::Replace),
            (t("整理中文排版", "Tidy typography"), "", None, MenuAction::NormalizeCjk),
            (t("插入图片…", "Insert image…"), "", None, MenuAction::InsertImage),
        ],
        // 3 = 视图：按任务分组（界面元素｜正文显示与校对｜写作视图模式｜命令面板｜主题），文案保持原有习惯。
        3 => vec![
            (t("切换侧栏", "Toggle sidebar"), crate::shortcuts::hint("view.sidebar"), None, MenuAction::ToggleSidebar),
            (
                if app.toolbar_open { t("隐藏工具栏", "Hide toolbar") } else { t("显示工具栏", "Show toolbar") },
                "",
                None,
                MenuAction::ToggleToolbar,
            ),
            (
                if app.line_numbers { t("隐藏行号", "Hide line numbers") } else { t("显示行号", "Show line numbers") },
                "",
                None,
                MenuAction::ToggleLineNumbers,
            ),
            (t("页边轮廓", "Margin guides"), "", None, MenuAction::ToggleMarginGuides),
            (t("重置页边距", "Reset margins"), "", None, MenuAction::ResetMargins),
            (t("切换显示档位", "Switch display mode"), crate::shortcuts::hint("view.render_mode"), None, MenuAction::CycleMode),
            (t("拼写检查", "Spell check"), "", None, MenuAction::ToggleSpell),
            (
                if app.typewriter { t("关闭打字机模式", "Typewriter off") } else { t("打字机模式", "Typewriter mode") },
                crate::shortcuts::hint("view.typewriter"),
                None,
                MenuAction::ToggleTypewriter,
            ),
            (if app.fullscreen { t("退出全屏", "Exit full screen") } else { t("全屏", "Full screen") }, "F11", None, MenuAction::ToggleFullscreen),
            (t("命令面板", "Command palette"), crate::shortcuts::hint("view.palette"), None, MenuAction::Palette),
            (
                if crate::theme::mode() == crate::theme::Mode::Dark {
                    t("主题：切回纸白", "Theme: light")
                } else {
                    t("主题：切到深色", "Theme: dark")
                },
                crate::shortcuts::hint("view.theme"),
                None,
                MenuAction::ToggleTheme,
            ),
        ],
        // 4 = 工程（仅 `app.project.is_some()`）：项目搜索/全库替换 + 版本/检查器/统计/卡片/体检（旧回收站 UI 已撤除，不列入入口）。
        4 if app.project.is_some() => vec![
            (t("在工程中查找…", "Search in project…"), crate::shortcuts::hint("nav.project_search"), None, MenuAction::ProjectSearch),
            (t("项目内替换…", "Replace in project…"), crate::shortcuts::hint("edit.project_replace"), None, MenuAction::ShowReplace),
            (t("版本历史…", "Version history…"), crate::shortcuts::hint("view.history"), None, MenuAction::ShowHistory),
            (t("为当前文件建立快照", "Create snapshot for this file"), "", None, MenuAction::CreateSnapshot),
            (t("写作统计…", "Writing stats…"), crate::shortcuts::hint("view.stats"), None, MenuAction::ShowStats),
            (t("卡片", "Corkboard"), crate::shortcuts::hint("view.board"), None, MenuAction::ShowBoard),
            (t("工程体检 / 备份…", "Project health & backup…"), crate::shortcuts::hint("view.health"), None, MenuAction::ShowHealth),
        ],
        _ => Vec::new(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuAction {
    /// 拼写检查开关
    ToggleSpell,
    /// 崩溃日志窗口
    ShowCrashLog,
    /// 快捷键一览
    Shortcuts,
    /// F-20：版本历史（快照）面板
    ShowHistory,
    ShowTimeline,
    CreateSnapshot,
    /// F-24：回收站（恢复 / 永久删除 / 清空）
    ShowTrash,
    /// F-22：检查器（文档元数据：摘要 / 标签 / 关键词）
    ShowInspector,
    /// F-26：项目内替换（全库替换：预览 / 勾选 / 先快照后事务写盘）
    ShowReplace,
    /// F-25：写作统计（今日 / 本次 / 章节目标 + 逐章字数表）
    ShowStats,
    /// F-23：卡片墙（正文预览 / 拖拽排序）——中栏 L2 工作视图；菜单/快捷键切换，与顶栏可见分段控件同一真相源
    ShowBoard,
    /// F-28：工程体检 / 备份 / 导入（L3 浮层：扫描报告、安全修复、备份 zip、导入工程）
    ShowHealth,
    /// 打开首选项
    ShowPrefs,
    /// 打开导入降级报告
    ShowImportReport,
    Command,
    /// 项目级搜索面板
    ProjectSearch,
    /// 明暗主题切换
    ToggleTheme,
    NewDoc,
    /// 选一个文件夹当作新工程（已有 manifest 则直接打开；标题用文件夹名）
    NewProject,
    /// 选一个已有工程文件夹；没有 manifest 明确报错，不新建
    OpenProject,
    OpenFile,
    OpenFolder,
    ExportDocx,
    ExportHtml,
    ImportDocx,
    Undo,
    Redo,
    CycleMode,
    ToggleSidebar,
    Palette,
    ToggleLang,
    /// 查找面板
    Find,
    /// 替换面板
    Replace,
    /// 全屏切换
    ToggleFullscreen,
    /// 打字机模式（F-01）
    ToggleTypewriter,
    /// 专注模式（F-02）
    ToggleFocus,
    /// 整理中文排版（F-04）
    NormalizeCjk,
    /// 插入图片（F-10）
    InsertImage,
    /// 保存为项目
    SaveAsProject,
    /// 工具栏开关
    ToggleToolbar,
    /// 行号开关
    ToggleLineNumbers,
    /// 页边轮廓开关与页边距重置
    ToggleMarginGuides,
    ResetMargins,
    Quit,
    About,
    CheckUpdate,
    /// 生产危险确认：清空全部已知用户数据（应用数据/已知 .orditex/诊断日志），确认后退出。
    ClearUserData,
}

/// 菜单分组分隔线：返回「在哪个 item 下标之后画分隔线」（只影响绘制，不往 `menu_items` 塞伪条目）。
pub fn menu_separators_after(app: &OrditexApp, which: usize) -> Vec<usize> {
    let n = menu_items(app, which).len();
    let want: &[usize] = match which {
        0 => &[1, 3, 4, 5],
        1 => &[1, 4, 6, 9],
        2 => &[1, 4, 6],
        3 => &[4, 6, 8, 9],
        4 => &[1, 3, 5],
        _ => &[],
    };
    want.iter().copied().filter(|i| *i < n.saturating_sub(1)).collect()
}

/// 切换型菜单项的当前开/关状态（用于左侧统一勾选列）；非切换命令返回 `None`。
pub fn menu_toggle_state(app: &OrditexApp, act: MenuAction) -> Option<bool> {
    match act {
        MenuAction::ToggleSidebar => Some(app.sidebar_open),
        MenuAction::ToggleToolbar => Some(app.toolbar_open),
        MenuAction::ToggleLineNumbers => Some(app.line_numbers),
        MenuAction::ToggleMarginGuides => Some(app.margin_guides),
        MenuAction::ToggleSpell => Some(app.spell_on),
        MenuAction::ToggleTypewriter => Some(app.typewriter),
        _ => None,
    }
}

fn paint_menu_check(p: &egui::Painter, center: egui::Pos2, color: egui::Color32) {
    let st = Stroke::new(1.5_f32, color);
    p.line_segment([egui::pos2(center.x - 4.2, center.y + 0.3), egui::pos2(center.x - 1.2, center.y + 3.2)], st);
    p.line_segment([egui::pos2(center.x - 1.2, center.y + 3.2), egui::pos2(center.x + 4.6, center.y - 3.0)], st);
}

/// 下拉菜单：用 Area 承载，保证置顶且可点
fn draw_menu(ctx: &egui::Context, app: &mut OrditexApp, which: usize, at: egui::Pos2) {
    let items = menu_items(app, which);
    let seps = menu_separators_after(app, which);
    let has_checks = items.iter().any(|(_, _, _, a)| menu_toggle_state(app, *a).is_some());
    let row_h = 26.0;
    let w = 224.0;
    let mut close = false;
    let mut action: Option<(orditex_core::CommandId, MenuAction)> = None;
    // L3 顶栏下拉：120ms settle 淡入（纯绘制透明度，命中/关闭逻辑仍即时且按最终矩形）。
    let mid = egui::Id::new(("titlebar_menu_enter", which, at.x.to_bits(), at.y.to_bits()));
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::QUICK);
    let dy = crate::ui::motion::slide_in(ctx, mid, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);

    egui::Area::new(egui::Id::new(("menu_area", which)))
        .order(egui::Order::Foreground)
        .fixed_pos(at + egui::vec2(0.0, dy))
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::popover_shadow())
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_width(w);
                    for (idx, (label, key, cmd, act)) in items.iter().enumerate() {
                        if idx > 0 && seps.contains(&(idx - 1)) {
                            let (sr, _) = ui.allocate_exact_size(egui::vec2(w - 8.0, 7.0), egui::Sense::hover());
                            ui.painter().line_segment(
                                [egui::pos2(sr.left() + 8.0, sr.center().y), egui::pos2(sr.right() - 8.0, sr.center().y)],
                                Stroke::new(1.0_f32, theme::line_soft()),
                            );
                        }
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w - 8.0, row_h), egui::Sense::click());
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
                        }
                        if let Some(on) = menu_toggle_state(app, *act) {
                            if on {
                                paint_menu_check(p, egui::pos2(rect.left() + 15.0, rect.center().y), theme::ink());
                            }
                        }
                        let label_x = if has_checks { rect.left() + 28.0 } else { rect.left() + 10.0 };
                        p.text(
                            egui::pos2(label_x, rect.center().y),
                            Align2::LEFT_CENTER,
                            *label,
                            egui::FontId::new(12.5, egui::FontFamily::Proportional),
                            theme::ink(),
                        );
                        if !key.is_empty() {
                            p.text(
                                egui::pos2(rect.right() - 10.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                *key,
                                egui::FontId::new(10.5, egui::FontFamily::Monospace),
                                theme::ink_faint(),
                            );
                        }
                        if resp.clicked() {
                            action = Some((cmd.unwrap_or(orditex_core::CommandId::DocSave), *act));
                            close = true;
                        }
                    }
                });
        });

    // Esc 立即收起顶层菜单（不等待淡入/淡出）。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) { close = true; }
    // 只处理"打开之后"的点击：否则打开菜单的那一次点击会立刻把它关掉
    let now = ctx.input(|i| i.time);
    if now - app.menu_opened_at > 0.2 && ctx.input(|i| i.pointer.any_click()) {
        let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(egui::pos2(-1.0, -1.0));
        let inside = ctx
            .memory(|m| m.area_rect(egui::Id::new(("menu_area", which))))
            .map(|r| r.contains(pos))
            .unwrap_or(false);
        if !inside && pos.y > at.y {
            close = true;
        }
    }

    if close {
        app.menu_open = None;
    }
    if let Some((cmd, act)) = action {
        match act {
            MenuAction::Command => app.run_command(cmd),
            MenuAction::NewDoc => app.new_doc(),
            MenuAction::NewProject => app.new_project(ctx),
            MenuAction::OpenProject => app.open_project_prompt(ctx),
            MenuAction::OpenFile => app.open_file_public(ctx),
            MenuAction::OpenFolder => app.open_folder(ctx),
            MenuAction::ExportDocx => app.export_as(orditex_convert::Target::Docx, ctx),
            MenuAction::ExportHtml => app.export_as(orditex_convert::Target::Html, ctx),
            MenuAction::ImportDocx => app.import_docx(ctx),
            MenuAction::ShowPrefs => app.prefs_open = true,
            MenuAction::ShowImportReport => {
                if app.import_report.is_none() {
                    app.last_error = Some(
                        if app.lang == crate::i18n::Lang::Zh {
                            "还没有导入过带降级的文档".into()
                        } else {
                            "No import report yet".to_string()
                        },
                    );
                }
            }
            MenuAction::Undo => app.undo_last(),
            MenuAction::Redo => app.doc_mut().redo(),
            MenuAction::CycleMode => app.cycle_render_mode(),
            MenuAction::ToggleToolbar => app.toggle_toolbar_view(),
            MenuAction::ToggleLineNumbers => app.toggle_line_number_view(),
            MenuAction::ToggleMarginGuides => app.toggle_margin_guides_view(),
            MenuAction::ResetMargins => app.reset_page_margins(),
            MenuAction::ToggleSidebar => app.sidebar_open = !app.sidebar_open,
            MenuAction::ToggleSpell => app.toggle_spell_view(),
            MenuAction::Shortcuts => app.shortcuts_open = true,
            MenuAction::Find => { app.pending_find_mode = Some(false); }
            MenuAction::Replace => { app.pending_find_mode = Some(true); }
            MenuAction::SaveAsProject => {
                app.pending_dialog = Some(crate::dialog::Kind::SaveProjectFolder);
            }
            MenuAction::ToggleFullscreen => app.toggle_fullscreen(ctx),
            MenuAction::ShowCrashLog => {
                app.crash_info = crate::ui::prefs::read_crash_log();
                app.crash_open = true;
            }
            MenuAction::ToggleTypewriter => app.toggle_typewriter(),
            MenuAction::ToggleFocus => app.toggle_focus_mode(),
            MenuAction::NormalizeCjk => app.tidy_typography(),
            MenuAction::ShowHistory | MenuAction::ShowTimeline => app.open_version_history(),
            MenuAction::CreateSnapshot => { app.timeline_create_major(ctx); }
            MenuAction::ShowTrash => app.open_trash(),
            MenuAction::ShowInspector => app.inspector_open_panel(),
            MenuAction::ShowReplace => app.replace_open_panel(),
            MenuAction::ShowBoard => app.main_view_set(crate::ui::corkboard::MainView::Corkboard),
    MenuAction::ShowStats => app.stats_open_panel(),
            MenuAction::ShowHealth => app.health_open_panel(ctx),
            MenuAction::InsertImage => app.pending_dialog = Some(crate::dialog::Kind::InsertImage),
            MenuAction::ToggleTheme => {
                let m = crate::theme::mode().toggled();
                app.set_theme(m, ctx);
            }
            MenuAction::ProjectSearch => {
                // The click that chose this menu row lands outside the search panel: open next frame.
                app.pending_project_search_open = true;
            }
            MenuAction::Palette => {
                app.palette_open = true;
                app.palette_just_opened = true;
                // 菜单打开也要把焦点给输入框，否则字进不去（用户验收 G-07）
                app.palette_focus_pending = true;
            }
            MenuAction::ToggleLang => app.lang = app.lang.toggled(),
            MenuAction::ClearUserData => app.open_clear_data_dialog(),
            MenuAction::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            MenuAction::About => app.about_open = true,
            MenuAction::CheckUpdate => app.open_update_check(),
        }
    }
}
