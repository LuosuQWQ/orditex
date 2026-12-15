//! 项目级搜索（Ctrl+Shift+F）：跨文件找内容，点一条直接跳到那儿。
//!
//! 扫描和读文本复用 `lumen-index`（它已经处理好跳过 `.git`/`target`、OneDrive 冲突副本、
//! GBK/UTF-16 编码探测），这里只做"匹配 → 排序 → 出结果"，不另造一套文件遍历。
//!
//! 匹配引擎和查找面板共用 `app::build_find_regex`：一处事实源，
//! 免得"面板里能搜到的正则，项目搜索说没有"。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Key as EKey, Rect, Sense, Vec2};

use crate::app::{build_find_regex, LumenApp};
use crate::theme;

/// 结果上限：再多也没人翻，超过就截断并在标题里说清楚
pub const MAX_HITS: usize = 2_000;
/// 最多扫多少个文件（防止有人打开一个几十万文件的目录卡死 UI）
pub const MAX_FILES: usize = 5_000;
/// 单文件大小上限（更大的正文多半是日志/数据，不是稿子）
pub const MAX_FILE_BYTES: u64 = 4 << 20;
/// 预览最多显示多少个字符
pub const PREVIEW_MAX: usize = 120;

/// 一条命中
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// 相对工程根的路径（显示的才是人看的）
    pub rel: String,
    /// 行号（1 起）
    pub line: usize,
    /// 列号（1 起，按字符算）
    pub col: usize,
    /// 文件内字节偏移，跳转用
    pub offset: usize,
    /// 命中的字节长度（0 宽的 `^` 命中也会是 0）
    pub len: usize,
    /// 该行裁过的文本
    pub preview: String,
}

impl Hit {
    /// 列表里左边那列："相对路径:行"
    pub fn where_label(&self) -> String {
        format!("{}:{}", self.rel, self.line)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub hits: Vec<Hit>,
    /// 实际扫了多少个文件
    pub files: usize,
    /// 结果有没有被 MAX_HITS 截断
    pub truncated: bool,
}

/// 在 `root` 下搜 `query`。
///
/// `regex_mode` 关掉时按字面量搜（用户打个 `(` 不该报语法错误）；
/// 打开时走正则，语法错误返回 Err（面板里显示，不崩）。
pub fn search(
    root: &Path,
    query: &str,
    regex_mode: bool,
    case_sensitive: bool,
) -> Result<Outcome, String> {
    if query.is_empty() {
        return Ok(Outcome::default());
    }
    let re = if regex_mode {
        build_find_regex(query, case_sensitive, false)?
    } else {
        build_find_regex(&regex::escape(query), case_sensitive, false)?
    };

    let exts: Vec<String> = lumen_index::scan::DEFAULT_EXTS.iter().map(|s| s.to_string()).collect();
    let scan = lumen_index::scan::walk_docs(root, &exts);
    let mut out = Outcome::default();
    for doc in scan.docs.iter() {
        if out.files >= MAX_FILES || out.hits.len() >= MAX_HITS {
            break;
        }
        let Some((text, _size)) = lumen_index::scan::read_text(&doc.path, MAX_FILE_BYTES) else {
            continue;
        };
        out.files += 1;
        // 行首偏移表：一次扫完，后面每处命中只做一次二分
        let mut line_starts: Vec<usize> = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        for m in re.find_iter(&text) {
            if out.hits.len() >= MAX_HITS {
                out.truncated = true;
                break;
            }
            let li = line_starts.partition_point(|&s| s <= m.start()).saturating_sub(1);
            let ls = line_starts[li];
            let le = text[ls..].find('\n').map(|i| ls + i).unwrap_or(text.len());
            let line_text = &text[ls..le];
            out.hits.push(Hit {
                path: doc.path.clone(),
                rel: doc.rel.clone(),
                line: li + 1,
                col: text[ls..m.start()].chars().count() + 1,
                offset: m.start(),
                len: m.end() - m.start(),
                preview: preview_of(line_text, m.start() - ls, m.end() - ls),
            });
        }
    }
    // 同一个文件里的命中已经在遍历顺序里挨着；跨文件按相对路径再排一次，
    // 读起来才像"按文件分组"（侧栏也是这个顺序）
    out.hits.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.offset.cmp(&b.offset)));
    Ok(out)
}

/// 裁出命中附近的一段，太长就取窗口。
///
/// 不裁的话，一行 5000 字的日志会把整条结果挤成一坨，看不出来命中在哪。
pub fn preview_of(line: &str, hit_start: usize, hit_end: usize) -> String {
    let trimmed_start = line.len() - line.trim_start().len();
    let body = line.trim();
    let s = hit_start.saturating_sub(trimmed_start);
    let e = hit_end.saturating_sub(trimmed_start).min(body.len());
    let chars: Vec<char> = body.chars().collect();
    if chars.len() <= PREVIEW_MAX {
        return body.to_string();
    }
    // 以命中为中心开一个窗口
    let start_char = body[..s.min(body.len())].chars().count();
    let half = PREVIEW_MAX / 2;
    let from = start_char.saturating_sub(half);
    let to = (from + PREVIEW_MAX).min(chars.len());
    let mut out = String::new();
    if from > 0 {
        out.push('…');
    }
    out.extend(&chars[from..to]);
    if to < chars.len() {
        out.push('…');
    }
    let _ = e;
    out
}

// ------------------------------------------------------------------ 界面

pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.project_open {
        return;
    }
    // docs/44 I1：本帧键盘事件只交给最上层（这里是它）。
    app.replay_keys_for(crate::app::ModalLayer::ProjectSearch, ctx);
    // 后台搜索结果在这里收（PF-07）：扫盘不在 UI 线程上，结果没到就先画上一版
    app.project_search_poll();
    if app.project_searching {
        ctx.request_repaint_after(std::time::Duration::from_millis(25));
    }
    // 单行 TextEdit 会把 Enter 从左键事件里吃掉 → 提前取
    let enter_early = ctx.input(|i| i.key_pressed(EKey::Enter));
    let esc_early = ctx.input(|i| i.key_pressed(EKey::Escape));
    let screen = ctx.screen_rect();
    let width = 720.0_f32.min(screen.width() - 80.0);
    let top = screen.top() + 84.0;
    // 结果多时面板会长到窗口外（14 条时约 473px，640×420 下最后 3 条点不到）。
    // 这里给列表一个上限并让它自己滚动（面板本身仍按内容收缩，只是不再超出窗口）。
    let list_max_h = (screen.bottom() - top - 120.0).max(80.0);
    let zh = app.lang == crate::i18n::Lang::Zh;
    // F-30：本帧「保存搜索」控件热区清零（没画就没有）。
    app.saved_rt.search_ui = crate::ui::saved::SavedSearchUiHits::default();

    let mut close = false;
    let mut open_hit: Option<usize> = None;

    egui::Area::new(egui::Id::new("project_search"))
        .order(egui::Order::Foreground)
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
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.horizontal(|ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut app.project_query)
                                .id_source("project_query")
                                .hint_text(if zh { "在工程里查找（Ctrl+Shift+F）" } else { "Search in project" })
                                .desired_width((ui.available_width() - 205.0).max(120.0)),
                        );
                        crate::ui::a11y::name_input(
                            ui.ctx(),
                            edit.id,
                            if zh { "在工程里查找" } else { "Search in project" },
                        );
                        if app.project_focus_pending {
                            edit.request_focus();
                            app.project_focus_pending = false;
                        }
                        if edit.changed() {
                            // F-30：用户手动改了查询 → 不再是某条保存的搜索的「正在展示」结果。
                            app.saved_rt.active_search = None;
                            app.saved_rt.save_notice = None;
                            // 打字时不要每帧全盘扫：0.35 秒静下来再扫（大工程扫一次几十毫秒）
                            let now = ui.input(|i| i.time);
                            if now - app.project_last_search > 0.35 {
                                app.project_last_search = now;
                                app.project_search_refresh();
                            }
                        }
                        if ui
                            .selectable_label(app.project_regex, ".*")
                            .on_hover_text(if zh { "正则" } else { "Regex" })
                            .clicked()
                        {
                            app.project_regex = !app.project_regex;
                            app.project_search_refresh();
                        }
                        if ui
                            .selectable_label(app.project_case, "Aa")
                            .on_hover_text(if zh { "区分大小写" } else { "Match case" })
                            .clicked()
                        {
                            app.project_case = !app.project_case;
                            app.project_search_refresh();
                        }
                        // F-30：保存当前搜索的自然入口（就在现有工程搜索面板里，不新开浮层）。
                        ui.separator();
                        let save_label = if zh { "保存搜索" } else { "Save search" };
                        let save_hint = if zh {
                            "把当前搜索条件保存到左栏「保存的搜索」"
                        } else {
                            "Save the current search under Saved searches in the sidebar"
                        };
                        let save_btn = ui
                            .selectable_label(app.saved_rt.save_prompt, save_label)
                            .on_hover_text(save_hint);
                        app.saved_rt.search_ui.save_button = Some(save_btn.rect);
                        if save_btn.clicked() {
                            app.saved_toggle_save_prompt();
                        }
                    });

                    // F-30：保存当前搜索的名称输入行 + 就地错误/成功说明。
                    let (enter_for_save, esc_for_save) = if app.saved_rt.save_prompt {
                        crate::ui::saved::draw_save_prompt_row(ui, app, zh, enter_early, esc_early)
                    } else {
                        (false, false)
                    };
                    crate::ui::saved::draw_save_feedback(ui, app, zh);

                    // 摘要行：扫了几个文件、多少处、有没有截断、有没有语法错
                    let mut summary = if app.project_error.is_some() {
                        String::new()
                    } else if app.project_query.is_empty() {
                        if zh { "输入内容后自动搜索".to_string() } else { "Type to search".to_string() }
                    } else if app.project_searching && app.project_results.is_empty() {
                        if zh { "搜索中…".to_string() } else { "Searching…".to_string() }
                    } else if app.project_results.is_empty() {
                        if zh { "没有结果".to_string() } else { "No results".to_string() }
                    } else {
                        let n = app.project_results.len();
                        let n = if app.project_truncated { format!("{n}+") } else { n.to_string() };
                        if zh {
                            format!("{n} 处 / {} 个文件", app.project_files)
                        } else {
                            format!("{n} matches in {} files", app.project_files)
                        }
                    };
                    if let Some(e) = &app.project_error {
                        summary = e.clone();
                    } else if let Some((_, name)) = &app.saved_rt.active_search {
                        let tag = if zh { format!("已保存的搜索「{name}」") } else { format!("Saved search \"{name}\"") };
                        summary = if summary.is_empty() { tag } else { format!("{summary} · {tag}") };
                    }
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(summary)
                            .size(11.5)
                            .color(if app.project_error.is_some() { theme::danger_soft() } else { theme::ink_faint() }),
                    );

                    ui.add_space(6.0);
                    let row_h = 22.0;
                    // 行数跟着窗口高度算：窗口矮的时候少显示几行，别让面板长出窗口
                    // （审计 A04：14 条约 473px，640×420 下最后 3 行点不到）。
                    let shown = ((list_max_h / row_h).floor() as usize).clamp(3, 14);
                    let total = app.project_results.len();
                    if total > 0 {
                        if app.project_index >= total {
                            app.project_index = 0;
                        }
                        // 让选中项始终在可视窗口里
                        let from = app.project_index.saturating_sub(shown / 2).min(total.saturating_sub(shown));
                        let to = (from + shown).min(total);
                        for idx in from..to {
                            let hit = &app.project_results[idx];
                            let row = ui.allocate_response(
                                Vec2::new(ui.available_width(), row_h),
                                Sense::click(),
                            );
                            if idx == app.project_index {
                                ui.painter().rect_filled(row.rect, egui::Rounding::same(4.0), theme::surface_2());
                            } else if row.hovered() {
                                ui.painter().rect_filled(row.rect, egui::Rounding::same(4.0), theme::hover());
                            }
                            let where_w = 210.0_f32.min(row.rect.width() * 0.4);
                            ui.painter().text(
                                egui::pos2(row.rect.left() + 8.0, row.rect.center().y),
                                Align2::LEFT_CENTER,
                                hit.where_label(),
                                egui::FontId::new(11.5, egui::FontFamily::Monospace),
                                theme::ink_dim(),
                            );
                            let clip = Rect::from_min_max(
                                egui::pos2(row.rect.left() + where_w, row.rect.top()),
                                egui::pos2(row.rect.right() - 6.0, row.rect.bottom()),
                            );
                            ui.painter().with_clip_rect(clip).text(
                                egui::pos2(row.rect.left() + where_w + 6.0, row.rect.center().y),
                                Align2::LEFT_CENTER,
                                hit.preview.clone(),
                                egui::FontId::new(12.0, egui::FontFamily::Proportional),
                                theme::ink(),
                            );
                            if row.clicked() {
                                open_hit = Some(idx);
                            }
                            if row.hovered() {
                                app.project_index = idx;
                            }
                        }
                        if total > shown {
                            ui.label(
                                egui::RichText::new(format!("{}/{}", app.project_index + 1, total))
                                    .size(10.5)
                                    .color(theme::ink_faint()),
                            );
                        }
                    }

                    // 键盘：和命令面板同一套（↑↓ 选，Enter 打开，Esc 关）
                    let (up, down, enter, esc) = ui.input(|i| {
                        (
                            i.key_pressed(EKey::ArrowUp),
                            i.key_pressed(EKey::ArrowDown),
                            i.key_pressed(EKey::Enter) || enter_early,
                            i.key_pressed(EKey::Escape) || esc_early,
                        )
                    });
                    // 组合中的回车/方向键/Esc 归输入法：不选、不打开、不关闭
                    let composing = !app.ime_preedit.is_empty();
                    if down && total > 0 && !composing {
                        app.project_index = (app.project_index + 1) % total;
                    }
                    if up && total > 0 && !composing {
                        app.project_index = (app.project_index + total - 1) % total;
                    }
                    if enter && !enter_for_save && total > 0 && !composing {
                        open_hit = Some(app.project_index);
                    }
                    if esc && !esc_for_save && !composing {
                        close = true;
                    }
                });
        });

    // 点外面关掉（和命令面板一致）
    if !close {
        let clicked = ctx.input(|i| i.pointer.any_click());
        if clicked {
            let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(egui::pos2(-1.0, -1.0));
            let inside = ctx
                .memory(|m| m.area_rect(egui::Id::new("project_search")))
                .map(|r| r.contains(pos))
                .unwrap_or(true);
            // F-30: 点左栏「收藏/保存的搜索」虚拟节点不是点面板外面（点保存的搜索会立刻打开本面板）。
            let in_saved_pane = app.saved_rt.pane_rect.is_positive() && app.saved_rt.pane_rect.contains(pos);
            if !inside && !in_saved_pane {
                close = true;
            }
        }
    }

    if let Some(i) = open_hit {
        app.project_open_hit(i);
    }
    if close {
        app.project_open = false;
        // F-30: 关面板时收起保存输入行并交还输入框焦点。
        app.saved_rt.save_prompt = false;
        app.saved_rt.save_error = None;
        app.saved_rt.save_focus_pending = false;
        if let Some(id) = app.saved_rt.search_ui.name_input_id {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        app.saved_rt.search_ui = crate::ui::saved::SavedSearchUiHits::default();
    }
}
