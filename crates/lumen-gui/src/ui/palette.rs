//! 命令面板（Ctrl+K）：中英双语模糊匹配，从命令表生成
use eframe::egui::{self, Align2, Key as EKey, Rect, Sense, Vec2};
use lumen_core::CommandId;

use crate::app::LumenApp;
use crate::i18n::{t, Key};
use crate::theme;

#[derive(Clone, Copy)]
enum Action {
    Command(CommandId),
    NewDoc,
    /// 选一个文件夹当作新工程（已有 manifest 则打开）；工程/非工程模式都可用
    NewProject,
    OpenFile,
    ToggleSidebar,
    ToggleLang,
    ExportDocx,
    ExportHtml,
    ExportPlain,
    ImportDocx,
    CycleRenderMode,
    ProjectSearch,
    ToggleTheme,
    OpenPrefs,
    ShowImportReport,
    /// 当前标签拆到独立窗口（同进程立即视口）
    DetachTab,
    /// F-01 打字机模式
    ToggleTypewriter,
    /// F-02 专注模式
    ToggleFocus,
    /// F-04 整理中文排版
    TidyTypography,
    /// F-10 插入图片
    InsertImage,
    /// F-20 版本历史（快照）
    ShowHistory,
    /// F-24 回收站（恢复 / 永久删除 / 清空）
    ShowTrash,
    /// F-22 检查器（文档元数据：摘要 / 状态 / 标签 / 关键词）
    ShowInspector,
    /// F-29 合集连续预览（只读）
    ShowCollection,
    /// F-26：项目内替换（全库替换）
    ShowReplace,
    /// F-27 人物与设定（提及表）
    ShowMentions,
    /// F-25 写作统计（目标 + 逐章字数表）
    ShowStats,
    /// F-23 卡片与大纲（卡片墙 + 大纲表）
    ShowBoard,
    /// F-28 工程体检 / 备份 / 导入
    ShowHealth,
}

impl Action {
    /// 只在工程里有意义（与顶层工程菜单同一作用域）。
    fn needs_project(self) -> bool {
        matches!(self, Action::ProjectSearch | Action::ShowReplace | Action::ShowHistory | Action::ShowTrash | Action::ShowInspector | Action::ShowCollection | Action::ShowMentions | Action::ShowStats | Action::ShowBoard | Action::ShowHealth)
    }
}

struct Item {
    id: &'static str,
    zh: &'static str,
    en: &'static str,
    action: Action,
}

/// 给测试看的条目清单（id, 中文名, 英文名）
pub fn all_items_for_test() -> Vec<(&'static str, &'static str, &'static str)> {
    items().iter().map(|i| (i.id, i.zh, i.en)).collect()
}

/// Current project scope: what the palette can show and run.
pub fn visible_items_for_test(app: &LumenApp) -> Vec<(&'static str, &'static str, &'static str)> {
    scoped_items(app).iter().map(|i| (i.id, i.zh, i.en)).collect()
}

fn scoped_items(app: &LumenApp) -> Vec<Item> {
    let mut v = items();
    if app.project.is_none() {
        v.retain(|i| !i.action.needs_project());
    }
    v
}

fn items() -> Vec<Item> {
    // 注意：这里只放"没有现成命令"的动作；有 CommandId 的都从命令表来
    use CommandId::*;
    let mut v = vec![
        Item { id: "project.new", zh: "新建工程", en: "New project", action: Action::NewProject },
        Item { id: "doc.new", zh: "新建文本文件", en: "New text file", action: Action::NewDoc },
        Item { id: "doc.open", zh: "打开文件", en: "Open file", action: Action::OpenFile },
        Item { id: "doc.save", zh: "保存", en: "Save", action: Action::Command(DocSave) },
        Item { id: "doc.save_as", zh: "另存为", en: "Save as", action: Action::Command(DocSaveAs) },
        Item { id: "doc.close", zh: "关闭标签", en: "Close tab", action: Action::Command(DocClose) },
        Item {
            id: "ui.detach",
            zh: "在新窗口打开（同一进程）",
            en: "Open in new window (same process)",
            action: Action::DetachTab,
        },
        Item { id: "fmt.bold", zh: "粗体", en: "Bold", action: Action::Command(FmtBold) },
        Item { id: "fmt.italic", zh: "斜体", en: "Italic", action: Action::Command(FmtItalic) },
        Item { id: "fmt.strike", zh: "删除线", en: "Strikethrough", action: Action::Command(FmtStrike) },
        Item { id: "fmt.inline_code", zh: "行内代码", en: "Inline code", action: Action::Command(FmtInlineCode) },
        Item { id: "fmt.heading", zh: "标题", en: "Heading", action: Action::Command(FmtHeading) },
        Item { id: "fmt.quote", zh: "引用", en: "Blockquote", action: Action::Command(FmtQuote) },
        Item { id: "fmt.list_bullet", zh: "无序列表", en: "Bullet list", action: Action::Command(FmtListBullet) },
        Item { id: "fmt.list_ordered", zh: "有序列表", en: "Ordered list", action: Action::Command(FmtListOrdered) },
        Item { id: "ui.toggle_sidebar", zh: "切换侧栏", en: "Toggle sidebar", action: Action::ToggleSidebar },
        Item { id: "ui.toggle_lang", zh: "切换语言", en: "Toggle language", action: Action::ToggleLang },
        Item { id: "ui.render_mode", zh: "切换显示档位（隐藏/当前行/全显示）", en: "Cycle render mode", action: Action::CycleRenderMode },
        Item { id: "doc.export_docx", zh: "导出为 Word（.docx）", en: "Export as Word (.docx)", action: Action::ExportDocx },
        Item { id: "doc.export_html", zh: "导出为 HTML", en: "Export as HTML", action: Action::ExportHtml },
        Item { id: "doc.export_plain", zh: "导出为纯文本", en: "Export as plain text", action: Action::ExportPlain },
        Item { id: "doc.import_docx", zh: "导入 Word（.docx）", en: "Import Word (.docx)", action: Action::ImportDocx },
        Item {
            id: "ui.theme",
            zh: "切换深浅主题",
            en: "Toggle light/dark theme",
            action: Action::ToggleTheme,
        },
        Item { id: "ui.project_search", zh: "在工程中查找", en: "Search in project", action: Action::ProjectSearch },
        Item { id: "ui.prefs", zh: "首选项（字号 / 会话恢复 / 自动保存）", en: "Preferences (font, session, autosave)", action: Action::OpenPrefs },
        Item { id: "ui.import_report", zh: "导入降级报告", en: "Import report", action: Action::ShowImportReport },
        Item { id: "ui.typewriter", zh: "打字机模式（光标行居中）", en: "Typewriter mode (caret centered)", action: Action::ToggleTypewriter },
        Item { id: "ui.focus", zh: "专注模式（其余段落变淡）", en: "Focus mode (dim other paragraphs)", action: Action::ToggleFocus },
        Item { id: "edit.tidy_typography", zh: "整理中文排版", en: "Tidy typography", action: Action::TidyTypography },
        Item { id: "edit.insert_image", zh: "插入图片…", en: "Insert image…", action: Action::InsertImage },
        Item { id: "view.history", zh: "版本历史（快照）", en: "Version history (snapshots)", action: Action::ShowHistory },
        Item { id: "view.trash", zh: "回收站", en: "Trash", action: Action::ShowTrash },
        Item { id: "view.inspector", zh: "检查器（文档元数据）", en: "Inspector (document metadata)", action: Action::ShowInspector },
        Item { id: "view.collection", zh: "连续预览", en: "Continuous preview", action: Action::ShowCollection },
        Item { id: "edit.project_replace", zh: "项目内替换（全库替换）", en: "Replace in project (whole project)", action: Action::ShowReplace },
        Item { id: "view.mentions", zh: "人物与设定", en: "People & places", action: Action::ShowMentions },
        Item { id: "view.stats", zh: "写作统计", en: "Writing stats", action: Action::ShowStats },
        Item { id: "view.board", zh: "卡片与大纲", en: "Corkboard & Outliner", action: Action::ShowBoard },
        Item { id: "view.health", zh: "工程体检 / 备份（体检、修复、备份 zip、导入）", en: "Project health & backup (check, fix, backup zip, import)", action: Action::ShowHealth },
    ];
    v.retain(|i| !i.id.is_empty());
    v
}

pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    // docs/44 I1：本帧键盘事件只交给最上层（命令面板打开时就是它）。
    app.replay_keys_for(crate::app::ModalLayer::Palette, ctx);
    // 组合中的回车是给输入法"上屏"的，不能当命令提交（用户验收 G-08）；方向键与 Esc 同样归 IME。
    let composing = !app.ime_preedit.is_empty();
    // 必须在 TextEdit 之前取：单行 TextEdit 会把 Enter 从左键事件里消费掉
    let enter_early = ctx.input(|i| i.key_pressed(EKey::Enter));
    let esc_early = ctx.input(|i| i.key_pressed(EKey::Escape));
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("palette_dim")));
    painter.rect_filled(screen, egui::Rounding::ZERO, theme::scrim());

    let width = 540.0;
    let top = screen.top() + 110.0;
    let mut close = false;
    let mut chosen: Option<Action> = None;

    egui::Area::new(egui::Id::new("palette_area"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - width * 0.5, top))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::paper())
                .rounding(egui::Rounding::same(10.0))
                .shadow(egui::epaint::Shadow {
                    offset: Vec2::new(0.0, 6.0),
                    blur: 32.0,
                    spread: 0.0,
                    color: egui::Color32::from_black_alpha(40),
                })
                .inner_margin(egui::Margin::same(10.0))
                .show(ui, |ui| {
                    ui.set_width(width - 20.0);
                    let edit = egui::Frame::none()
                        .fill(theme::surface())
                        .rounding(egui::Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            let e = ui.add(
                                egui::TextEdit::singleline(&mut app.palette_query)
                                    .hint_text(t(app.lang, Key::CommandHint))
                                    .desired_width(f32::INFINITY)
                                    .font(egui::TextStyle::Body)
                                    .frame(false),
                            );
                            crate::ui::a11y::name_input(
                                ui.ctx(),
                                e.id,
                                if app.lang == crate::i18n::Lang::Zh { "命令搜索" } else { "Command search" },
                            );
                            e
                        })
                        .inner;
                    if app.palette_focus_pending {
                        edit.request_focus();
                        app.palette_focus_pending = false;
                    }
                    // 单行 TextEdit 会吃掉 Enter：用它自己的 lost_focus + Enter 判定
                    let enter_committed = edit.lost_focus() && ui.input(|i| i.key_pressed(EKey::Enter));

                    let q = app.palette_query.to_lowercase();
                    // Scope: without a project, project-only commands never enter the candidate list.
                    let all = scoped_items(app);
                    let filtered: Vec<&Item> = all
                        .iter()
                        .filter(|i| {
                            q.is_empty()
                                || i.id.contains(&q)
                                || i.zh.contains(&q)
                                || i.en.to_lowercase().contains(&q)
                        })
                        .collect();

                    ui.add_space(6.0);
                    if filtered.is_empty() {
                        ui.label(egui::RichText::new(t(app.lang, Key::NoResults)).color(theme::ink_faint()));
                    }
                    let max = filtered.len().min(9);
                    if app.palette_index >= max {
                        app.palette_index = 0;
                    }
                    for (idx, item) in filtered.iter().take(max).enumerate() {
                        let label = if app.lang == crate::i18n::Lang::Zh { item.zh } else { item.en };
                        let row = ui.allocate_response(Vec2::new(ui.available_width(), 26.0), Sense::click());
                        let selected = idx == app.palette_index;
                        if selected {
                            ui.painter().rect_filled(row.rect, egui::Rounding::same(4.0), theme::surface_2());
                        } else if row.hovered() {
                            ui.painter().rect_filled(row.rect, egui::Rounding::same(4.0), theme::hover());
                        }
                        ui.painter().text(
                            egui::pos2(row.rect.left() + 8.0, row.rect.center().y),
                            Align2::LEFT_CENTER,
                            label,
                            egui::FontId::new(12.5, egui::FontFamily::Proportional),
                            theme::ink(),
                        );
                        ui.painter().text(
                            egui::pos2(row.rect.right() - 8.0, row.rect.center().y),
                            Align2::RIGHT_CENTER,
                            item.id,
                            egui::FontId::new(10.5, egui::FontFamily::Monospace),
                            theme::ink_faint(),
                        );
                        if row.clicked() {
                            chosen = Some(item.action);
                        }
                        if row.hovered() {
                            app.palette_index = idx;
                        }
                    }

                    // 键盘
                    let down = ui.input(|i| i.key_pressed(EKey::ArrowDown)) && !composing;
                    let up = ui.input(|i| i.key_pressed(EKey::ArrowUp)) && !composing;
                    let enter = ui.input(|i| i.key_pressed(EKey::Enter));
                    let esc = ui.input(|i| i.key_pressed(EKey::Escape));
                    if down && max > 0 {
                        app.palette_index = (app.palette_index + 1) % max;
                        app.palette_armed = true;
                    }
                    if up && max > 0 {
                        app.palette_index = (app.palette_index + max - 1) % max;
                        app.palette_armed = true;
                    }
                    // 组合中的回车是给输入法"上屏"的，不能当命令提交（用户验收 G-08）
                    // 用户验收 R04：查询为空、且用户没按过 ↓ 时，Enter 不该执行第一项
                    // （容易误触，比如刚打开面板想先看看）。必须先"进入待选"。
                    let has_query = !app.palette_query.trim().is_empty();
                    let armed = app.palette_armed || has_query;
                    if (enter || enter_committed || enter_early) && max > 0 && !composing && armed {
                        chosen = Some(filtered[app.palette_index].action);
                    }
                    if (esc || esc_early) && !composing {
                        close = true;
                    }
                });
        });

    // 点面板外任意位置 = 关闭（用户验收 G-07）。
    // 但**打开它的那一次点击**不算：菜单里点「命令面板」时，那一下就在面板外，
    // 不跳过就是"刚开就关"（用户验收 D2）。
    if app.palette_just_opened {
        app.palette_opened_time = ctx.input(|i| i.time);
    }
    let fresh = app.palette_just_opened
        || (ctx.input(|i| i.time) - app.palette_opened_time) < 0.2;
    if !close && !fresh {
        let clicked = ctx.input(|i| i.pointer.any_click());
        if clicked {
            let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(egui::pos2(-1.0, -1.0));
            // 注意 `unwrap_or(true)`：面板**刚打开那一帧** area_rect 还不存在，
            // 判成"在外面"会把自己同一次点击关掉（用户验收 D2：菜单里点"命令面板"一闪就没）。
            let inside = ctx
                .memory(|m| m.area_rect(egui::Id::new("palette_area")))
                .map(|r| r.contains(pos))
                .unwrap_or(true);
            if !inside {
                close = true;
            }
        }
    }

    if std::env::var("LUMEN_PAL_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("lumen-pal.log") {
            let _ = writeln!(f, "enter_early={} chosen={:?}", enter_early, chosen.is_some());
        }
    }
    if let Some(action) = chosen {
        if action.needs_project() && app.project.is_none() {
            app.palette_just_opened = false;
            app.palette_open = false;
            app.palette_query.clear();
            app.palette_index = 0;
            return;
        }
        match action {
            Action::Command(id) => app.run_command(id),
            Action::NewDoc => app.new_doc(),
            Action::NewProject => app.new_project(ctx),
            Action::OpenFile => app.open_file_public(ctx),
            Action::ToggleSidebar => app.sidebar_open = !app.sidebar_open,
            Action::ToggleLang => app.lang = app.lang.toggled(),
            Action::CycleRenderMode => app.cycle_render_mode(),
            Action::ToggleTheme => {
                let m = crate::theme::mode().toggled();
                app.set_theme(m, ctx);
            }
            Action::ProjectSearch => {
                // Same deferred open as the Project menu: palette Enter/click must not look like clicking outside.
                app.pending_project_search_open = true;
            }
            Action::OpenPrefs => app.prefs_open = !app.prefs_open,
            Action::ShowImportReport => {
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
            Action::ExportDocx => app.export_as(lumen_convert::Target::Docx, ctx),
            Action::ExportHtml => app.export_as(lumen_convert::Target::Html, ctx),
            Action::ExportPlain => app.export_as(lumen_convert::Target::Plain, ctx),
            Action::ImportDocx => app.import_docx(ctx),
            Action::ToggleTypewriter => app.toggle_typewriter(),
            Action::ToggleFocus => app.toggle_focus_mode(),
            Action::TidyTypography => app.tidy_typography(),
            Action::InsertImage => app.pending_dialog = Some(crate::dialog::Kind::InsertImage),
            Action::ShowHistory => app.history_open_panel(),
            Action::ShowTrash => app.open_trash(),
            Action::ShowInspector => app.inspector_open_panel(),
            Action::ShowCollection => app.collection_open_panel(),
            Action::ShowReplace => app.replace_open_panel(),
            Action::ShowMentions => app.mentions_open_panel(),
            Action::ShowStats => app.stats_open_panel(),
            Action::ShowBoard => app.board_toggle(),
            Action::ShowHealth => app.health_open_panel(ctx),
            Action::DetachTab => {
                let i = app.active;
                app.detach_tab(i);
            }
        }
        close = true;
    }

    app.palette_just_opened = false;
    if close {
        app.palette_open = false;
        app.palette_query.clear();
        app.palette_index = 0;
    }
}













