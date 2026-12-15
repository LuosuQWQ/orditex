//! 自绘标题栏：拖动 / 双击最大化 / 最小化-最大化-关闭
use eframe::egui::{self, Align2, Rect, Sense, Stroke, Vec2};

use crate::app::LumenApp;
use crate::i18n::{t, Key};
use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::Role;

pub fn draw(ctx: &egui::Context, app: &mut LumenApp, detached: bool) {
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
            let mut draw_btn = |rect: Rect, glyph: &str, name: &str, danger: bool| -> bool {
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
                ui.painter()
                    .text(rect.center(), Align2::CENTER_CENTER, glyph, label_font.clone(), color);
                resp.clicked()
            };

            if draw_btn(min_rect, "—", if zh { "最小化" } else { "Minimize" }, false) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            // 全屏/最大化时显示"还原"（两个叠框），否则"最大化"（单框）
            let restore = app.maximized || app.fullscreen;
            let restore_name = if restore {
                if zh { "还原" } else { "Restore" }
            } else if zh {
                "最大化"
            } else {
                "Maximize"
            };
            if draw_btn(max_rect, if restore { "❐" } else { "▢" }, restore_name, false) {
                if app.fullscreen {
                    app.fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    return;
                }
                app.maximized = !app.maximized;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(app.maximized));
            }
            if draw_btn(close_rect, "×", if zh { "关闭窗口" } else { "Close window" }, true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }

            // 左侧：品牌 + 菜单
            let mut x = rect.left() + 12.0;
            ui.painter().rect_filled(
                egui::Rect::from_center_size(egui::pos2(x + 3.0, rect.center().y), egui::vec2(6.0, 6.0)),
                egui::Rounding::same(1.5),
                theme::morandi(0),
            );
            x += 14.0;
            // 菜单：`lumen | 文件 | 编辑 | 视图`
            // 「帮助」整个去掉（用户要求）：「关于 / 快捷键」进了 lumen 下拉。
            let menus: [(&str, &str); 4] = [
                ("lumen", "lumen"),
                (t(app.lang, Key::File), t(app.lang, Key::File)),
                (t(app.lang, Key::Edit), t(app.lang, Key::Edit)),
                (t(app.lang, Key::View), t(app.lang, Key::View)),
            ];
            for (idx, (_, text)) in menus.iter().enumerate() {
                let text = *text;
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

            // 拆出去的窗口**没有标签栏**，文档名原来哪儿都不显示（用户："标题里显示未命名"）。
            // 这里把它画在标题栏正中间：`文档名 — lumen`，脏文档带一个圆点（UI-24）。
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

            // 拖动区：菜单右侧 → 窗口按钮左侧
            let drag = Rect::from_min_max(
                egui::pos2(x + 10.0, rect.top()),
                egui::pos2(min_rect.left() - 8.0, rect.bottom()),
            );
            let resp = ui.interact(drag, egui::Id::new("titlebar_drag"), Sense::click_and_drag());
            if resp.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if resp.double_clicked() {
                app.maximized = !app.maximized;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(app.maximized));
            }
        });
}







/// 四张菜单的内容：全部走既有命令，不新造逻辑。
///
/// `pub` 是为了让用例能断言"某个入口还在菜单里"（2026-12-15：帮助菜单删掉时
/// 「崩溃日志…」没被搬走，`ShowCrashLog` 成了没有入口的死动作）。
pub fn menu_items(app: &LumenApp, which: usize) -> Vec<(&'static str, &'static str, Option<lumen_core::CommandId>, MenuAction)> {
    use lumen_core::CommandId::*;
    let zh = app.lang == crate::i18n::Lang::Zh;
    let t = |z: &'static str, e: &'static str| if zh { z } else { e };
    match which {
        // 0 = lumen（应用菜单）：关于 / 快捷键 / 首选项 / 崩溃日志 / 退出
        //
        // 「崩溃日志…」原来是帮助菜单里的；12-13 删掉帮助菜单时漏搬了，于是
        // `MenuAction::ShowCrashLog` / `app.crash_open` 整条路没有入口（2026-12-15 复核发现，
        // 对应 controls.md 的 G-33）。放回应用菜单，和「关于 / 快捷键」一起。
        0 => vec![
            (t("关于 lumen", "About lumen"), "", None, MenuAction::About),
            (t("快捷键一览…", "Keyboard shortcuts…"), "", None, MenuAction::Shortcuts),
            (t("首选项…", "Preferences…"), crate::shortcuts::hint("view.prefs"), None, MenuAction::ShowPrefs),
            (t("崩溃日志…", "Crash log…"), "", None, MenuAction::ShowCrashLog),
            (t("退出", "Quit"), "", None, MenuAction::Quit),
        ],
        // 1 = 文件
        1 => vec![
            (t("新建", "New"), crate::shortcuts::hint("doc.new"), None, MenuAction::NewDoc),
            (t("打开文件…", "Open file…"), crate::shortcuts::hint("doc.open"), None, MenuAction::OpenFile),
            (t("打开文件夹…", "Open folder…"), "", None, MenuAction::OpenFolder),
            (t("保存", "Save"), crate::shortcuts::hint("doc.save"), Some(DocSave), MenuAction::Command),
            (t("另存为…", "Save as…"), "", Some(DocSaveAs), MenuAction::Command),
            (t("导出为 Word…", "Export as Word…"), "", None, MenuAction::ExportDocx),
            (t("导出为 HTML…", "Export as HTML…"), "", None, MenuAction::ExportHtml),
            (t("打开 Word 文档…（改完存回 docx）", "Open Word doc… (saves back as .docx)"), "", None, MenuAction::ImportDocx),
            (t("保存为项目…", "Save as project…"), "", None, MenuAction::SaveAsProject),
            (t("关闭标签", "Close tab"), "", Some(DocClose), MenuAction::Command),
            (t("导入报告…", "Import report…"), "", None, MenuAction::ShowImportReport),
        ],
        // 2 = 编辑：撤销重做 + 格式 + 查找替换
        2 => vec![
            (t("撤销", "Undo"), crate::shortcuts::hint("edit.undo"), None, MenuAction::Undo),
            (t("重做", "Redo"), crate::shortcuts::hint("edit.redo"), None, MenuAction::Redo),
            (t("粗体", "Bold"), crate::shortcuts::hint("fmt.bold"), Some(FmtBold), MenuAction::Command),
            (t("斜体", "Italic"), "", Some(FmtItalic), MenuAction::Command),
            (t("删除线", "Strikethrough"), "", Some(FmtStrike), MenuAction::Command),
            (t("行内代码", "Inline code"), "", Some(FmtInlineCode), MenuAction::Command),
            (t("查找…", "Find…"), crate::shortcuts::hint("nav.find"), None, MenuAction::Find),
            (t("替换…", "Replace…"), crate::shortcuts::hint("nav.replace"), None, MenuAction::Replace),
            (t("在工程中查找…", "Search in project…"), crate::shortcuts::hint("nav.project_search"), None, MenuAction::ProjectSearch),
            (t("项目内替换…", "Replace in project…"), crate::shortcuts::hint("edit.project_replace"), None, MenuAction::ShowReplace),
            (t("整理中文排版", "Tidy typography"), "", None, MenuAction::NormalizeCjk),
            (t("插入图片…", "Insert image…"), "", None, MenuAction::InsertImage),
        ],
        // 3 = 视图
        _ => vec![
            (t("显示档位：循环", "Cycle render mode"), crate::shortcuts::hint("view.render_mode"), None, MenuAction::CycleMode),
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
            (t("切换侧栏", "Toggle sidebar"), crate::shortcuts::hint("view.sidebar"), None, MenuAction::ToggleSidebar),
            (t("命令面板", "Command palette"), crate::shortcuts::hint("view.palette"), None, MenuAction::Palette),
            (t("版本历史…", "Version history…"), crate::shortcuts::hint("view.history"), None, MenuAction::ShowHistory),
            (t("回收站…", "Trash…"), "", None, MenuAction::ShowTrash),
            (t("检查器…", "Inspector…"), crate::shortcuts::hint("view.inspector"), None, MenuAction::ShowInspector),
            (t("连续预览…", "Continuous preview…"), crate::shortcuts::hint("view.collection"), None, MenuAction::ShowCollection),
            (t("人物与设定…", "People & places…"), crate::shortcuts::hint("view.mentions"), None, MenuAction::ShowMentions),
            (t("写作统计…", "Writing stats…"), crate::shortcuts::hint("view.stats"), None, MenuAction::ShowStats),
            (t("卡片与大纲…", "Corkboard & Outliner…"), crate::shortcuts::hint("view.board"), None, MenuAction::ShowBoard),
        (t("工程体检 / 备份…", "Project health & backup…"), crate::shortcuts::hint("view.health"), None, MenuAction::ShowHealth),
            (if app.fullscreen { t("退出全屏", "Exit full screen") } else { t("全屏", "Full screen") }, "F11", None, MenuAction::ToggleFullscreen),
            (
                if app.typewriter { t("关闭打字机模式", "Typewriter off") } else { t("打字机模式", "Typewriter mode") },
                crate::shortcuts::hint("view.typewriter"),
                None,
                MenuAction::ToggleTypewriter,
            ),
            (
                if app.focus_mode { t("关闭专注模式", "Focus off") } else { t("专注模式", "Focus mode") },
                crate::shortcuts::hint("view.focus"),
                None,
                MenuAction::ToggleFocus,
            ),
            (t("拼写检查", "Spell check"), "", None, MenuAction::ToggleSpell),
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
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    /// 拼写检查开关
    ToggleSpell,
    /// 崩溃日志窗口
    ShowCrashLog,
    /// 快捷键一览
    Shortcuts,
    /// F-20：版本历史（快照）面板
    ShowHistory,
    /// F-24：回收站（恢复 / 永久删除 / 清空）
    ShowTrash,
    /// F-22：检查器（文档元数据：摘要 / 状态 / 标签 / 关键词）
    ShowInspector,
    /// F-29：合集连续预览（只读）
    ShowCollection,
    /// F-26：项目内替换（全库替换：预览 / 勾选 / 先快照后事务写盘）
    ShowReplace,
    /// F-27：人物与设定（提及表：用户指定的名字/词 → 次数与位置，点一条跳转）
    ShowMentions,
    /// F-25：写作统计（今日 / 本次 / 章节目标 + 逐章字数表）
    ShowStats,
    /// F-23：卡片与大纲（卡片墙 + 大纲表；浮层版，P3 归位中栏）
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
    Quit,
    About,
}

/// 下拉菜单：用 Area 承载，保证置顶且可点
fn draw_menu(ctx: &egui::Context, app: &mut LumenApp, which: usize, at: egui::Pos2) {
    let items = menu_items(app, which);
    let row_h = 26.0;
    let w = 220.0;
    let mut close = false;
    let mut action: Option<(lumen_core::CommandId, MenuAction)> = None;

    egui::Area::new(egui::Id::new(("menu_area", which)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::paper())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_width(w);
                    for (label, key, cmd, act) in items.iter() {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w - 8.0, row_h), egui::Sense::click());
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
                        }
                        p.text(
                            egui::pos2(rect.left() + 10.0, rect.center().y),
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
                            action = Some((cmd.unwrap_or(lumen_core::CommandId::DocSave), *act));
                            close = true;
                        }
                    }
                });
        });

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
            MenuAction::OpenFile => app.open_file_public(ctx),
            MenuAction::OpenFolder => app.open_folder(ctx),
            MenuAction::ExportDocx => app.export_as(lumen_convert::Target::Docx, ctx),
            MenuAction::ExportHtml => app.export_as(lumen_convert::Target::Html, ctx),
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
            MenuAction::Undo => app.doc_mut().undo(),
            MenuAction::Redo => app.doc_mut().redo(),
            MenuAction::CycleMode => app.cycle_render_mode(),
            MenuAction::ToggleToolbar => app.toolbar_open = !app.toolbar_open,
            MenuAction::ToggleLineNumbers => app.line_numbers = !app.line_numbers,
            MenuAction::ToggleSidebar => app.sidebar_open = !app.sidebar_open,
            MenuAction::ToggleSpell => {
                app.spell_on = !app.spell_on;
                if !app.spell_on {
                    app.doc_mut().spell_hits.clear();
                } else {
                    app.spell_stamp = (usize::MAX, u64::MAX); // 强制重算
                }
            }
            MenuAction::Shortcuts => app.shortcuts_open = true,
            MenuAction::Find => {
                app.find_open = true;
                app.find_replace_mode = false;
            }
            MenuAction::Replace => {
                app.find_open = true;
                app.find_replace_mode = true;
            }
            MenuAction::SaveAsProject => {
                app.pending_dialog = Some(crate::dialog::Kind::SaveProjectFolder);
            }
            MenuAction::ToggleFullscreen => {
                app.fullscreen = !app.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(app.fullscreen));
            }
            MenuAction::ShowCrashLog => {
                app.crash_info = crate::ui::prefs::read_crash_log();
                app.crash_open = true;
            }
            MenuAction::ToggleTypewriter => app.toggle_typewriter(),
            MenuAction::ToggleFocus => app.toggle_focus_mode(),
            MenuAction::NormalizeCjk => app.tidy_typography(),
            MenuAction::ShowHistory => app.history_open_panel(),
            MenuAction::ShowTrash => app.open_trash(),
            MenuAction::ShowInspector => app.inspector_open_panel(),
            MenuAction::ShowCollection => app.collection_open_panel(),
            MenuAction::ShowReplace => app.replace_open_panel(),
            MenuAction::ShowMentions => app.mentions_open_panel(),
            MenuAction::ShowBoard => app.board_open_panel(),
    MenuAction::ShowStats => app.stats_open_panel(),
            MenuAction::ShowHealth => app.health_open_panel(ctx),
            MenuAction::InsertImage => app.pending_dialog = Some(crate::dialog::Kind::InsertImage),
            MenuAction::ToggleTheme => {
                let m = crate::theme::mode().toggled();
                app.set_theme(m, ctx);
            }
            MenuAction::ProjectSearch => {
                app.project_open = true;
                app.project_focus_pending = true;
                app.project_query.clear();
                app.project_results.clear();
                app.project_index = 0;
            }
            MenuAction::Palette => {
                app.palette_open = true;
                app.palette_just_opened = true;
                // 菜单打开也要把焦点给输入框，否则字进不去（用户验收 G-07）
                app.palette_focus_pending = true;
            }
            MenuAction::ToggleLang => app.lang = app.lang.toggled(),
            MenuAction::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            MenuAction::About => app.about_open = true,
        }
    }
}
