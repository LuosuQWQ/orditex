//! F-26：项目内替换浮层（全库替换，人物改名）。
//!
//! 版式立意（docs/43 纸页几何 · 墨色状态 / docs/44 J4·J5）：
//! - 一张 `surface` 浮卡、`RADIUS_CARD` 圆角、遮罩 `scrim`；**无线条**——输入是墨池（`surface_2`，
//!   焦点换 `accent_wash`），复选是色块（未选浅面实心，选中 `accent` 实心 + 纸上色勾），
//!   按钮是墨块（主按钮 `ink` 底 + `paper` 字，悬停被水化开一点；次按钮 `surface_2`；文字按钮无底）。
//! - 记忆点只有一个：结果里每处命中的**原文用 `accent_wash` 托底、`accent` 写字**，像用蓝黑钢笔
//!   把要改的名字圈出来；其余一律纸、墨、留白。选中/焦点的强调也归 accent，不新增颜色。
//! - 动线：先预览（只读）→ 勾选要改的文件（默认全勾，可全选/全不选）→ 唯一墨印主按钮
//!   「替换所选（K 处）」→ 报告行「已替换 N 处，涉及 M 个文件，已创建 X 份安全快照。」
//!   预览与写盘都在后台线程里跑，界面每帧 `try_recv` 轮询，不冻结；写盘期间按钮显示「正在替换…」。
//! - 交互：Esc / × / 点遮罩关闭（写盘进行中不响应关闭，避免「以为取消了其实还在写」）；
//!   关闭不清已写结果，成功报告保留，重开仍看得到。错误就地 `alert_wash` 底 + `alert` 字说原因与下一步。
//! - 键盘：Tab 走输入框 → 正则/区分大小写 → 预览 → 替换所选 → 全选/全不选 → 文件复选 → ×；
//!   按钮 Enter/Space、复选 Space/Enter 可激活；每个控件有 focus 可见态与 accesskit 角色/名字/状态。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Align2, Key, Rect, Sense, Vec2};
use lumen_core::{DocBuffer, TextBuffer, UndoStack};
use lumen_store::replace::{
    apply_replace, compile_query, preview_replace, FileSelection, ReplaceHit, ReplacePreview,
    ReplaceQuery, ReplaceReport,
};
use lumen_store::{encoding, TextEncoding};

use crate::app::{Document, LumenApp};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;
use crate::ui::toast::Toast;

const PANEL_ID: &str = "f26_replace_panel";
const SCRIM_ID: &str = "f26_replace_scrim";
const LIST_ID: &str = "f26_replace_results";

/// 面板宽（pt）：容得下「行号 + 前文 10 + 命中 24 + 后文 10」的上下文一行。
pub const PANEL_W: f32 = 780.0;
const PAD: f32 = 16.0;
const LABEL_COL_W: f32 = 58.0;
const INPUT_H: f32 = 32.0;
const BTN_H: f32 = 30.0;
const BTN_PAD_X: f32 = 14.0;
const SMALL_BTN_H: f32 = 24.0;
const HEADER_H: f32 = 30.0;
const HIT_H: f32 = 22.0;
const FILE_GAP: f32 = 8.0;
const SCROLL_RESERVE: f32 = 12.0;
const CHK_W: f32 = 16.0;

/// 本帧画出去的控件热区（无头用例按它点；真机自检也读它）。
#[derive(Clone, Debug)]
pub struct ReplaceHits {
    pub panel: Rect,
    pub close: Rect,
    pub pattern: Rect,
    pub replacement: Rect,
    /// 「正则」复选（整行热区）
    pub regex: Rect,
    /// 「区分大小写」复选（整行热区）
    pub case: Rect,
    pub preview: Rect,
    pub apply: Rect,
    pub select_all: Rect,
    pub select_none: Rect,
    /// 每个文件头的复选色块热区：(rel, rect)
    pub file_checks: Vec<(String, Rect)>,
}

impl Default for ReplaceHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            pattern: Rect::NOTHING,
            replacement: Rect::NOTHING,
            regex: Rect::NOTHING,
            case: Rect::NOTHING,
            preview: Rect::NOTHING,
            apply: Rect::NOTHING,
            select_all: Rect::NOTHING,
            select_none: Rect::NOTHING,
            file_checks: Vec::new(),
        }
    }
}

/// 浮层状态，挂在 `LumenApp::replace_ui` 上。
pub struct ReplaceUiState {
    /// 上一帧面板是否开着（识别外部直接置 `replace_open = true`）。
    pub was_open: bool,
    /// 当前查询/结果所属的工程根；换工程时清掉旧结果。
    pub root: Option<PathBuf>,
    pub pattern: String,
    pub replacement: String,
    pub regex: bool,
    /// 默认区分大小写。
    pub case_sensitive: bool,
    /// 下一帧把焦点放到查找输入框。
    pub focus_pattern: bool,
    /// 上一帧哪个墨池在悬停：0 无 / 1 查找 / 2 替换为。
    pub hover_pool: u8,
    pub preview: Option<ReplacePreview>,
    /// 被用户取消勾选的文件（默认全选）。
    pub unchecked: BTreeSet<String>,
    pub preview_rx: Option<Receiver<Result<ReplacePreview, String>>>,
    pub preview_pending: bool,
    pub apply_rx: Option<Receiver<Result<ReplaceReport, String>>>,
    pub apply_pending: bool,
    /// 就地红字：正则语法错 / 预览失败 / 写盘失败（含是否已回滚）。
    pub error: Option<String>,
    /// 最近一次成功的替换报告（关闭面板后仍保留）。
    pub report: Option<ReplaceReport>,
    /// 非致命提醒：哪些有未保存改动的标签没有自动刷新。
    pub warning: Option<String>,
    pub hits: ReplaceHits,
    /// 浮层打开期间，`LumenApp::ui` 开头把这一帧的原始事件先收在这里（键盘只归浮层一个主人），
    /// `draw` 开头再原样还回 egui 输入队列，只给浮层里的输入框 / 复选 / 按钮用。
    pub stashed_events: Vec<egui::Event>,
}

impl Default for ReplaceUiState {
    fn default() -> Self {
        Self {
            was_open: false,
            root: None,
            pattern: String::new(),
            replacement: String::new(),
            regex: false,
            case_sensitive: true,
            focus_pattern: false,
            hover_pool: 0,
            preview: None,
            unchecked: BTreeSet::new(),
            preview_rx: None,
            preview_pending: false,
            apply_rx: None,
            apply_pending: false,
            error: None,
            report: None,
            warning: None,
            hits: ReplaceHits::default(),
            stashed_events: Vec::new(),
        }
    }
}

fn current_query(st: &ReplaceUiState) -> ReplaceQuery {
    ReplaceQuery {
        pattern: st.pattern.clone(),
        replacement: st.replacement.clone(),
        regex: st.regex,
        case_sensitive: st.case_sensitive,
    }
}

fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("项目内替换只在工程里可用。", "先打开或新建一个工程，再回到这里：替换前会先预览全部命中，并自动为每份将改的文稿拍一份安全快照。")
    } else {
        ("Replace in project is available in projects only.", "Open or create a project first. You will preview every match, and each file gets a safety snapshot before it is changed.")
    }
}

/// 把引擎的报错翻成界面上的一句话（正则语法错误给出下一步；其它保留原因并提示未写入）。
fn localize_engine_error(msg: &str, zh: bool) -> String {
    if msg.contains("正则表达式无效") {
        return if zh {
            format!("{msg} 请检查括号、方括号是否成对，或者关掉「正则」按字面量查找。")
        } else {
            "Invalid regular expression. Check parentheses and brackets, or turn off Regex to search literally.".to_string()
        };
    }
    if msg.contains("不能为空") {
        return if zh { "查找内容不能为空：先输入要查找的文字。".to_string() } else { "Search text is empty. Type what to find first.".to_string() };
    }
    if msg.contains("预览之后已被修改") {
        return if zh { format!("{msg}") } else { "A file changed after the preview. Click Preview again, then replace.".to_string() };
    }
    if zh {
        msg.to_string()
    } else {
        format!("Replace failed: {msg}")
    }
}

fn report_summary(report: &ReplaceReport, zh: bool) -> String {
    if zh {
        format!(
            "已替换 {} 处，涉及 {} 个文件，已创建 {} 份安全快照。",
            report.total_replaced, report.file_count, report.snapshot_count
        )
    } else {
        format!(
            "Replaced {} occurrence(s) in {} file(s); {} safety snapshot(s) created.",
            report.total_replaced, report.file_count, report.snapshot_count
        )
    }
}

// ============================================================ LumenApp 上的入口与动作

impl LumenApp {
    /// 打开「项目内替换」浮层（菜单 / 命令面板 / 快捷键 / 用例都走这里）。保留上次的查询与报告；
    /// 换了工程就清掉旧结果。下一帧焦点落在查找框。
    pub fn replace_open_panel(&mut self) {
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        let st = &mut self.replace_ui;
        if st.root != root {
            if st.preview.is_some() || st.report.is_some() || st.error.is_some() || st.warning.is_some() {
                st.preview = None;
                st.report = None;
                st.error = None;
                st.warning = None;
                st.unchecked.clear();
            }
            st.preview_rx = None;
            st.preview_pending = false;
            st.root = root;
        }
        self.replace_open = true;
        let st = &mut self.replace_ui;
        st.was_open = true;
        st.focus_pattern = true;
    }

    /// 关掉浮层（Esc / × / 点遮罩）。写盘进行中不关（避免以为取消了其实还在写）；成功报告保留。
    pub fn replace_close(&mut self) {
        if self.replace_ui.apply_pending {
            return;
        }
        self.replace_open = false;
        let st = &mut self.replace_ui;
        st.was_open = false;
        st.preview_rx = None;
        st.preview_pending = false;
    }

    /// 开 ↔ 关（Ctrl+Shift+R）。
    pub fn replace_toggle(&mut self) {
        if self.replace_open {
            self.replace_close();
        } else {
            self.replace_open_panel();
        }
    }

    pub fn replace_toggle_file(&mut self, rel: &str) {
        let st = &mut self.replace_ui;
        if st.unchecked.contains(rel) {
            st.unchecked.remove(rel);
        } else {
            st.unchecked.insert(rel.to_string());
        }
    }

    pub fn replace_select_all(&mut self) {
        self.replace_ui.unchecked.clear();
    }

    pub fn replace_select_none(&mut self) {
        let rels: Vec<String> = self.replace_ui.preview.as_ref().map(|p| p.files.iter().map(|f| f.rel.clone()).collect()).unwrap_or_default();
        for rel in rels {
            self.replace_ui.unchecked.insert(rel);
        }
    }

    /// 开始后台预览（只读）。查找为空时什么也不做；正则语法错立刻就地报错（不等线程）。
    pub fn replace_start_preview(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.replace_ui.error = Some(no_project_copy(zh).0.to_string());
            return;
        };
        if self.replace_ui.pattern.is_empty() {
            return;
        }
        let query = current_query(&self.replace_ui);
        if let Err(e) = compile_query(&query) {
            let st = &mut self.replace_ui;
            st.preview = None;
            st.error = Some(localize_engine_error(&e.message, zh));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let st = &mut self.replace_ui;
            st.root = Some(root.clone());
            st.preview_rx = Some(rx);
            st.preview_pending = true;
            st.error = None;
            st.warning = None;
            st.report = None;
        }
        let q = query;
        std::thread::spawn(move || {
            let res = preview_replace(&root, &q).map_err(|e| e.message);
            let _ = tx.send(res);
        });
    }

    /// 开始后台应用：把当前勾选的文件（各自全部命中）交给引擎——先快照、再一次事务落盘。
    pub fn replace_start_apply(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.replace_ui.error = Some(no_project_copy(zh).0.to_string());
            return;
        };
        let st = &mut self.replace_ui;
        if st.apply_pending {
            return;
        }
        let Some(preview) = st.preview.clone() else { return };
        if preview.query != current_query(st) {
            st.error = Some(if zh {
                "条件已改动：先重新点「预览」确认命中，再替换。未写入任何文件。".to_string()
            } else {
                "The options changed. Click Preview again before replacing; nothing was written.".to_string()
            });
            return;
        }
        let selection: Vec<FileSelection> = preview
            .files
            .iter()
            .filter(|f| !st.unchecked.contains(&f.rel))
            .map(|f| FileSelection {
                rel: f.rel.clone(),
                hits: (0..f.hits.len()).collect(),
                expected_hash: Some(f.text_hash.clone()),
            })
            .collect();
        if selection.is_empty() {
            return;
        }
        let query = preview.query.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        st.root = Some(root.clone());
        st.apply_rx = Some(rx);
        st.apply_pending = true;
        st.error = None;
        st.warning = None;
        st.report = None;
        std::thread::spawn(move || {
            let res = apply_replace(&root, &query, &selection).map_err(|e| e.message);
            let _ = tx.send(res);
        });
    }

    /// 每帧轮询后台线程：预览结果 / 写盘结果。写盘成功后刷新干净的已打开标签，脏标签只提醒。
    pub fn replace_poll(&mut self) {
        let zh = self.lang == Lang::Zh;
        let mut preview_got: Option<Result<ReplacePreview, String>> = None;
        if let Some(rx) = self.replace_ui.preview_rx.as_ref() {
            match rx.try_recv() {
                Ok(r) => preview_got = Some(r),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    preview_got = Some(Err(if zh { "预览中断：后台线程意外退出，请重试。".into() } else { "Preview stopped unexpectedly. Try again.".into() }));
                }
            }
        }
        if let Some(res) = preview_got {
            let st = &mut self.replace_ui;
            st.preview_rx = None;
            st.preview_pending = false;
            match res {
                Ok(p) => {
                    st.unchecked.clear();
                    st.preview = Some(p);
                    st.error = None;
                }
                Err(msg) => {
                    st.preview = None;
                    st.error = Some(localize_engine_error(&msg, zh));
                }
            }
        }

        let mut apply_got: Option<Result<ReplaceReport, String>> = None;
        if let Some(rx) = self.replace_ui.apply_rx.as_ref() {
            match rx.try_recv() {
                Ok(r) => apply_got = Some(r),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    apply_got = Some(Err(if zh { "替换中断：后台线程意外退出。请先检查文稿内容，再重试。".into() } else { "Replace stopped unexpectedly. Check the files, then try again.".into() }));
                }
            }
        }
        if let Some(res) = apply_got {
            self.replace_ui.apply_rx = None;
            self.replace_ui.apply_pending = false;
            match res {
                Ok(report) => {
                    let summary = report_summary(&report, zh);
                    let root = self.project.as_ref().map(|p| p.root().to_path_buf());
                    let refresh = match root {
                        Some(root) => refresh_clean_tabs(self, &root, &report, zh),
                        None => RefreshSummary::default(),
                    };
                    let st = &mut self.replace_ui;
                    st.report = Some(report);
                    st.preview = None;
                    st.unchecked.clear();
                    st.error = None;
                    st.warning = if refresh.skipped.is_empty() {
                        None
                    } else if zh {
                        Some(format!(
                            "这些有未保存改动（或只读 / 大文件）的标签没有自动刷新：{}。请先保存或关闭后重新打开，别把旧内容写回磁盘。",
                            refresh.skipped.join("、")
                        ))
                    } else {
                        Some(format!(
                            "These tabs have unsaved changes (or are read-only / large files) and were not refreshed: {}. Save or close and reopen them so stale text is not written back.",
                            refresh.skipped.join(", ")
                        ))
                    };
                    if !self.replace_open {
                        self.toasts.push(Toast::info(summary, self.ui_now));
                    }
                }
                Err(msg) => {
                    let msg = localize_engine_error(&msg, zh);
                    self.replace_ui.error = Some(msg.clone());
                    self.last_error = Some(msg.clone());
                    if !self.replace_open {
                        self.toasts.push(Toast::error(msg, self.ui_now));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct RefreshSummary {
    /// 没自动刷新的标签标题（有未保存改动 / 只读 / 大文件 / 解码失败）。
    skipped: Vec<String>,
}

fn same_file(a: Option<&PathBuf>, b: &Path) -> bool {
    let Some(a) = a else { return false };
    let norm = |p: &Path| -> String {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().replace('\\', "/")
    };
    let (x, y) = (norm(a), norm(b));
    if cfg!(windows) {
        x.eq_ignore_ascii_case(&y)
    } else {
        x == y
    }
}

/// 把一个干净的、已打开的文档就地换成磁盘上的新内容（保留标签身份、光标位置尽量夹住）。
fn refresh_doc_from_disk(doc: &mut Document, path: &Path, raw: &[u8]) -> bool {
    let decoded = encoding::decode(raw);
    if decoded.encoding == TextEncoding::Unknown || decoded.had_errors {
        return false;
    }
    let text = decoded.text;
    doc.buffer = DocBuffer::from_text(text.clone());
    doc.dirty = false;
    doc.disk_hash = lumen_store::fnv1a64(text.as_bytes());
    doc.disk_text_hash = Some(lumen_store::fnv1a64(text.as_bytes()));
    doc.undo = UndoStack::default();
    doc.cursor = doc.cursor.min(doc.buffer.len_bytes());
    doc.anchor = None;
    doc.spell_hits.clear();
    doc.conflict = false;
    doc.save_error = None;
    doc.eol_crlf = crate::app::detect_crlf(&text);
    doc.io.encoding = decoded.encoding;
    doc.io.had_bom = decoded.had_bom;
    doc.io.had_errors = false;
    doc.io.newline = lumen_store::newline::detect(&text).style;
    doc.io.refresh_stamp(path);
    doc.io.mark_saved(path);
    true
}

/// 写盘成功后同步已打开标签：**干净的**主窗口标签与拆出窗口就地重载 buffer / 哈希 / 磁盘戳；
/// 有未保存改动（或只读、分片大文件、docx 源）的标签不动，返回标题供界面提醒用户。
fn refresh_clean_tabs(app: &mut LumenApp, root: &Path, report: &ReplaceReport, zh: bool) -> RefreshSummary {
    let mut out = RefreshSummary::default();
    for f in &report.files {
        let rel = lumen_store::normalize_rel(&f.rel);
        let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let raw = match std::fs::read(&abs) {
            Ok(b) => b,
            Err(_) => {
                out.skipped.push(if zh { f.title.clone() } else { rel.clone() });
                continue;
            }
        };
        let refresh_one = |doc: &mut Document, out: &mut RefreshSummary| {
            if !same_file(doc.path.as_ref(), &abs) {
                return;
            }
            let label = if doc.title.trim().is_empty() {
                if zh { "未命名".to_string() } else { "Untitled".to_string() }
            } else {
                doc.title.clone()
            };
            if doc.dirty || doc.buffer.is_chunked() || doc.docx_source.is_some() || doc.readonly {
                out.skipped.push(label);
                return;
            }
            if !refresh_doc_from_disk(doc, &abs, &raw) {
                out.skipped.push(label);
            }
        };
        for doc in app.docs.iter_mut() {
            refresh_one(doc, &mut out);
        }
        for win in app.detached.iter_mut() {
            refresh_one(&mut win.doc, &mut out);
        }
    }
    out.skipped.sort();
    out.skipped.dedup();
    out
}

// ============================================================ 画：浮层

#[derive(Clone, Debug)]
enum Act {
    Close,
    ToggleRegex,
    ToggleCase,
    Preview,
    Apply,
    SelectAll,
    SelectNone,
    ToggleFile(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    /// 墨印主按钮：ink 实底 + paper 字（一屏一层最多一个）。
    Primary,
    /// 次按钮：surface_2 实底 + ink 字。
    Secondary,
    /// 文字按钮：无底，悬停淡墨块。
    Ghost,
}

const HIT_INDENT: f32 = 28.0;

fn title_text(zh: bool) -> &'static str {
    if zh { "项目内替换" } else { "Replace in project" }
}

fn close_name(zh: bool) -> &'static str {
    if zh { "关闭项目内替换" } else { "Close replace in project" }
}

fn subtitle_text(zh: bool) -> &'static str {
    if zh {
        "先预览全部命中，再决定改哪些文件；替换前自动为每一个将改的文稿拍一份安全快照，写失败会回滚。"
    } else {
        "Preview every match first, then choose which files to change. Each file gets a safety snapshot before writing, and any write failure is rolled back."
    }
}

fn btn_font() -> egui::FontId {
    egui::FontId::new(12.5, egui::FontFamily::Proportional)
}

fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), font.clone(), theme::ink()).size().x
}

/// 点击或键盘激活（聚焦时 Enter / Space）。
fn activated(ui: &egui::Ui, resp: &egui::Response) -> bool {
    resp.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Space) || i.key_pressed(Key::Enter)))
}

/// 自绘按钮：墨色状态 kit 的本地版（无描边，只用色块与墨色浓淡）。
fn paint_button(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    kind: BtnKind,
    enabled: bool,
    id: egui::Id,
    name: &str,
) -> bool {
    let resp = a11y::interact_with(ui, rect, id, Sense::click(), Role::Button, name, |b| {
        if !enabled {
            b.set_disabled();
        }
    });
    let focused = resp.has_focus();
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let p = ui.painter().clone();
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    // 键盘焦点：整块外圈垫一层 accent_wash（色块，不是描边）。
    if focused {
        p.rect_filled(rect.expand(2.5), egui::Rounding::same(theme::RADIUS_SMALL + 2.0), theme::accent_wash());
    }
    let (fill, color) = match kind {
        BtnKind::Primary => {
            if !enabled {
                (Some(theme::mix(theme::ink(), theme::paper(), 0.55)), theme::paper())
            } else if pressed {
                (Some(theme::mix(theme::ink(), theme::paper(), 0.16)), theme::paper())
            } else if hovered {
                (Some(theme::mix(theme::ink(), theme::paper(), 0.08)), theme::paper())
            } else {
                (Some(theme::ink()), theme::paper())
            }
        }
        BtnKind::Secondary => {
            if !enabled {
                (Some(theme::mix(theme::surface_2(), theme::paper(), 0.5)), theme::ink_faint())
            } else if pressed {
                (Some(theme::mix(theme::surface_2(), theme::ink(), 0.12)), theme::ink())
            } else if hovered {
                (Some(theme::mix(theme::surface_2(), theme::ink(), 0.06)), theme::ink())
            } else {
                (Some(theme::surface_2()), theme::ink())
            }
        }
        BtnKind::Ghost => {
            if !enabled {
                (None, theme::ink_faint())
            } else if pressed {
                (Some(theme::mix(theme::hover(), theme::ink(), 0.06)), theme::ink())
            } else if hovered || focused {
                (Some(if focused { theme::accent_wash() } else { theme::hover() }), if focused { theme::accent() } else { theme::ink() })
            } else {
                (None, theme::ink_dim())
            }
        }
    };
    if let Some(fill) = fill {
        p.rect_filled(rect, rounding, fill);
    }
    let font = btn_font();
    let g = p.layout_no_wrap(label.to_string(), font, color);
    let pos = egui::pos2(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5);
    p.galley(pos, g, color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && activated(ui, &resp)
}

/// 复选色块（未选浅面实心 / 选中 accent 实心 + paper 勾 / 焦点整行 accent_wash 托底）。不需要描边。
fn paint_check_mark(p: &egui::Painter, chk: Rect, checked: bool, hovered: bool, pressed: bool, enabled: bool) {
    let rounding = egui::Rounding::same(3.0);
    if checked {
        let fill = if !enabled {
            theme::mix(theme::accent(), theme::paper(), 0.5)
        } else if pressed {
            theme::mix(theme::accent(), theme::ink(), 0.12)
        } else {
            theme::accent()
        };
        p.rect_filled(chk, rounding, fill);
        let w = chk.width();
        let tick = egui::Stroke::new(1.8_f32, theme::paper());
        let a = egui::pos2(chk.left() + w * 0.22, chk.top() + w * 0.52);
        let b = egui::pos2(chk.left() + w * 0.43, chk.top() + w * 0.73);
        let c = egui::pos2(chk.left() + w * 0.79, chk.top() + w * 0.28);
        p.line_segment([a, b], tick);
        p.line_segment([b, c], tick);
    } else {
        let fill = if !enabled {
            theme::mix(theme::surface_2(), theme::paper(), 0.5)
        } else if hovered || pressed {
            theme::mix(theme::surface_2(), theme::ink(), if pressed { 0.10 } else { 0.06 })
        } else {
            theme::surface_2()
        };
        p.rect_filled(chk, rounding, fill);
    }
}

fn paint_checkbox(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    checked: bool,
    enabled: bool,
    id: egui::Id,
    name: &str,
) -> bool {
    let resp = a11y::interact_with(ui, rect, id, Sense::click(), Role::CheckBox, name, |b| {
        b.set_toggled(if checked { Toggled::True } else { Toggled::False });
        if !enabled {
            b.set_disabled();
        }
    });
    let focused = resp.has_focus();
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let p = ui.painter().clone();
    if focused {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_wash());
    } else if pressed {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::hover(), theme::ink(), 0.06));
    } else if hovered {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
    }
    let chk = Rect::from_min_size(
        egui::pos2(rect.left() + 4.0, rect.center().y - CHK_W * 0.5),
        Vec2::splat(CHK_W),
    );
    paint_check_mark(&p, chk, checked, hovered, pressed, enabled);
    let color = if !enabled {
        theme::ink_faint()
    } else if checked || hovered || focused {
        theme::ink()
    } else {
        theme::ink_dim()
    };
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let g = p.layout_no_wrap(label.to_string(), font, color);
    p.galley(egui::pos2(chk.right() + 8.0, rect.center().y - g.size().y * 0.5), g, color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && activated(ui, &resp)
}

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, name, a11y::clickable);
    let focused = resp.has_focus();
    let hot = resp.hovered();
    if focused {
        ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_wash());
    } else if resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::hover(), theme::ink(), 0.06));
    } else if hot {
        ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
    }
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let color = if focused {
        theme::accent()
    } else if hot {
        theme::ink()
    } else {
        theme::ink_faint()
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "×",
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        color,
    );
    (activated(ui, &resp), rect)
}

/// 墨池输入框：`surface_2` 圆角色块无框；悬停加深 4%，焦点换 `accent_wash` 底；错在下面用红字块说明（不改池底）。
fn ink_pool(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    a11y_name: &str,
    id: egui::Id,
    value: &mut String,
    focused_now: bool,
    hovered_last: bool,
    row_w: f32,
) -> (egui::Response, Rect) {
    let label_font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let mut out: Option<(egui::Response, Rect)> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (lr, _) = ui.allocate_exact_size(Vec2::new(LABEL_COL_W, INPUT_H), Sense::hover());
        ui.painter().text(
            egui::pos2(lr.left() + 2.0, lr.center().y),
            Align2::LEFT_CENTER,
            label,
            label_font,
            theme::ink_dim(),
        );
        let input_w = (row_w - LABEL_COL_W).max(120.0);
        let fill = if focused_now {
            theme::accent_wash()
        } else if hovered_last {
            theme::mix(theme::surface_2(), theme::ink(), 0.04)
        } else {
            theme::surface_2()
        };
        let inner = egui::Frame::none()
            .fill(fill)
            .rounding(egui::Rounding::same(theme::RADIUS_SMALL))
            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
            .show(ui, |ui| {
                ui.set_width((input_w - 20.0).max(80.0));
                ui.add(
                    egui::TextEdit::singleline(value)
                        .id(id)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .font(egui::FontId::new(13.0, egui::FontFamily::Proportional))
                        .frame(false),
                )
            });
        let e = inner.inner;
        let rect = inner.response.rect;
        a11y::name_input(ui.ctx(), e.id, a11y_name);
        out = Some((e, rect));
    });
    out.unwrap_or_else(|| (ui.allocate_response(Vec2::new(1.0, 1.0), Sense::hover()), Rect::NOTHING))
}

fn note_block(ui: &mut egui::Ui, inner_w: f32, text: &str, fg: egui::Color32, bg: egui::Color32) {
    let w = inner_w.max(120.0);
    egui::Frame::none()
        .fill(bg)
        .rounding(egui::Rounding::same(theme::RADIUS_SMALL))
        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_max_width((w - 20.0).max(80.0));
            ui.label(egui::RichText::new(text).size(12.0).color(fg));
        });
}

fn warning_kind_en(kind: &str) -> &'static str {
    match kind {
        "locked" => "locked document, skipped",
        "encoding" => "unreadable encoding, skipped",
        "read" => "could not read, skipped",
        _ => "skipped",
    }
}

fn draw_hit_row(p: &egui::Painter, row: Rect, h: &ReplaceHit, active: bool) {
    let clip = Rect::from_min_max(row.min, row.max);
    let p = p.with_clip_rect(clip);
    let cy = row.center().y;
    let mut x = row.left() + HIT_INDENT;
    let meta = format!("{}:{}", h.line, h.col);
    let mf = egui::FontId::new(10.5, egui::FontFamily::Monospace);
    let mg = p.layout_no_wrap(meta, mf, theme::ink_faint());
    p.galley(egui::pos2(x, cy - mg.size().y * 0.5), mg.clone(), theme::ink_faint());
    x += mg.size().x + 10.0;

    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let dim = if active { theme::ink_dim() } else { theme::ink_faint() };
    let matched_color = if active { theme::accent() } else { theme::ink_dim() };
    let matched_bg = if active { theme::accent_wash() } else { theme::surface_2() };

    if !h.before.is_empty() {
        let g = p.layout_no_wrap(h.before.clone(), font.clone(), dim);
        p.galley(egui::pos2(x, cy - g.size().y * 0.5), g.clone(), dim);
        x += g.size().x;
    }
    let mgal = p.layout_no_wrap(h.matched.clone(), font.clone(), matched_color);
    let pad = 2.0;
    let bg_rect = Rect::from_min_size(egui::pos2(x - pad, cy - 9.0), Vec2::new(mgal.size().x + pad * 2.0, 18.0));
    p.rect_filled(bg_rect, egui::Rounding::same(3.0), matched_bg);
    p.galley(egui::pos2(x, cy - mgal.size().y * 0.5), mgal.clone(), matched_color);
    x += mgal.size().x;
    if !h.after.is_empty() {
        let g = p.layout_no_wrap(h.after.clone(), font, dim);
        p.galley(egui::pos2(x, cy - g.size().y * 0.5), g, dim);
    }
}

fn draw_file_group(
    ui: &mut egui::Ui,
    file: &lumen_store::FileHits,
    checked: bool,
    row_w: f32,
    zh: bool,
    hits: &mut ReplaceHits,
    acts: &mut Vec<Act>,
) {
    let (head, _) = ui.allocate_exact_size(Vec2::new(row_w, HEADER_H), Sense::hover());
    let chk_hit = Rect::from_min_size(egui::pos2(head.left() + 1.0, head.center().y - 11.0), Vec2::new(22.0, 22.0));
    hits.file_checks.push((file.rel.clone(), chk_hit));
    let name = if zh {
        format!("选择文件 {}（{} 处命中）", file.rel, file.hits.len())
    } else {
        format!("Select file {} ({} hits)", file.rel, file.hits.len())
    };
    let id = ui.id().with(("f26_replace_file_chk", file.rel.clone()));
    let resp = a11y::interact_with(ui, chk_hit, id, Sense::click(), Role::CheckBox, name, |b| {
        b.set_toggled(if checked { Toggled::True } else { Toggled::False });
    });
    let focused = resp.has_focus();
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    let p = ui.painter().clone();
    if focused {
        p.rect_filled(chk_hit, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_wash());
    } else if pressed {
        p.rect_filled(chk_hit, egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::hover(), theme::ink(), 0.06));
    } else if hovered {
        p.rect_filled(chk_hit, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
    }
    let box_rect = Rect::from_center_size(chk_hit.center(), Vec2::splat(CHK_W));
    paint_check_mark(&p, box_rect, checked, hovered, pressed, true);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if activated(ui, &resp) {
        acts.push(Act::ToggleFile(file.rel.clone()));
    }

    let title = if file.title.trim().is_empty() { file.rel.clone() } else { file.title.clone() };
    let count_text = if zh { format!("{} 处", file.hits.len()) } else { format!("{} hits", file.hits.len()) };
    let cf = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let cg = p.layout_no_wrap(count_text, cf, theme::ink_dim());
    let count_x = head.right() - 2.0 - cg.size().x;
    p.galley(egui::pos2(count_x, head.center().y - cg.size().y * 0.5), cg, theme::ink_dim());

    let clip = Rect::from_min_max(egui::pos2(chk_hit.right() + 4.0, head.top()), egui::pos2(count_x - 8.0, head.bottom()));
    let cp = p.with_clip_rect(clip);
    let mut x = chk_hit.right() + 6.0;
    let title_color = if checked { theme::ink() } else { theme::ink_dim() };
    let tg = cp.layout_no_wrap(title.clone(), egui::FontId::new(13.5, egui::FontFamily::Proportional), title_color);
    cp.galley(egui::pos2(x, head.center().y - tg.size().y * 0.5), tg.clone(), title_color);
    x += tg.size().x + 8.0;
    if title != file.rel {
        let rf = egui::FontId::new(11.5, egui::FontFamily::Proportional);
        let rg = cp.layout_no_wrap(file.rel.clone(), rf, theme::ink_faint());
        cp.galley(egui::pos2(x, head.center().y - rg.size().y * 0.5), rg, theme::ink_faint());
    }

    for h in &file.hits {
        let (row, _) = ui.allocate_exact_size(Vec2::new(row_w, HIT_H), Sense::hover());
        draw_hit_row(&p, row, h, checked);
    }
}

fn draw_warnings(ui: &mut egui::Ui, warnings: &[lumen_store::ReplaceWarning], zh: bool) {
    for w in warnings {
        let text = if zh {
            format!("已跳过 {}：{}", w.rel, w.message)
        } else {
            format!("Skipped {}: {}", w.rel, warning_kind_en(&w.kind))
        };
        ui.label(egui::RichText::new(text).size(11.5).color(theme::ink_dim()));
    }
}

fn panel_ui(
    ui: &mut egui::Ui,
    app: &mut LumenApp,
    zh: bool,
    has_project: bool,
    w: f32,
    inner_w: f32,
    max_h: f32,
    hits: &mut ReplaceHits,
    acts: &mut Vec<Act>,
) {
    ui.set_style(crate::ui::prefs::themed_style(ui.ctx()));
    ui.set_width(inner_w);
    ui.set_max_height(max_h - PAD * 2.0);
    a11y::region(ui, ui.max_rect(), egui::Id::new("f26_replace_dialog"), Role::Dialog, title_text(zh));
    let start_y = ui.cursor().top();

    // 标题行：标题 + 右上角 ×
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title_text(zh)).size(15.0).color(theme::ink()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (clicked, rect) = x_button(ui, close_name(zh));
            hits.close = rect;
            if clicked {
                acts.push(Act::Close);
            }
        });
    });
    ui.add_space(2.0);
    ui.label(egui::RichText::new(subtitle_text(zh)).size(11.5).color(theme::ink_faint()));

    if !has_project {
        let (head, hint) = no_project_copy(zh);
        ui.add_space(14.0);
        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        ui.add_space(6.0);
        return;
    }

    let st = &mut app.replace_ui;
    let pattern_id = egui::Id::new("f26_replace_pattern");
    let repl_id = egui::Id::new("f26_replace_replacement");
    let pattern_focused = ui.memory(|m| m.has_focus(pattern_id));
    let repl_focused = ui.memory(|m| m.has_focus(repl_id));
    let hover_last = st.hover_pool;
    let mut hover_next: u8 = 0;

    ui.add_space(12.0);
    let (pattern_resp, pattern_rect) = ink_pool(
        ui,
        if zh { "查找" } else { "Find" },
        if zh { "要查找的文字（字面量，或打开「正则」）" } else { "Text to find (literal, or turn on Regex)" },
        if zh { "查找内容" } else { "Find text" },
        pattern_id,
        &mut st.pattern,
        pattern_focused,
        hover_last == 1,
        inner_w,
    );
    if pattern_resp.hovered() {
        hover_next = 1;
    }
    hits.pattern = pattern_rect;
    if st.focus_pattern {
        pattern_resp.request_focus();
        st.focus_pattern = false;
    }
    if pattern_resp.changed() {
        st.error = None;
    }

    ui.add_space(8.0);
    let (repl_resp, repl_rect) = ink_pool(
        ui,
        if zh { "替换为" } else { "Replace" },
        if zh { "要换成的文字；留空 = 删除命中" } else { "Replacement text; leave empty to delete matches" },
        if zh { "替换为" } else { "Replacement text" },
        repl_id,
        &mut st.replacement,
        repl_focused,
        hover_last == 2,
        inner_w,
    );
    if repl_resp.hovered() {
        hover_next = 2;
    }
    hits.replacement = repl_rect;
    if repl_resp.changed() {
        st.error = None;
    }
    st.hover_pool = hover_next;

    // ---- 选项：正则 / 区分大小写（复选色块）----
    ui.add_space(10.0);
    let opt_font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let regex_label = if zh { "正则" } else { "Regex" };
    let case_label = if zh { "区分大小写" } else { "Case sensitive" };
    let options_enabled = !st.apply_pending;
    let w_regex = 4.0 + CHK_W + 8.0 + text_width(ui, regex_label, &opt_font) + 12.0;
    let w_case = 4.0 + CHK_W + 8.0 + text_width(ui, case_label, &opt_font) + 12.0;
    let (opt_row, _) = ui.allocate_exact_size(Vec2::new(inner_w, 28.0), Sense::hover());
    let regex_rect = Rect::from_min_size(egui::pos2(opt_row.left(), opt_row.center().y - 14.0), Vec2::new(w_regex, 28.0));
    let case_rect = Rect::from_min_size(egui::pos2(regex_rect.right() + 10.0, opt_row.center().y - 14.0), Vec2::new(w_case, 28.0));
    hits.regex = regex_rect;
    hits.case = case_rect;
    let regex_name = regex_label;
    let case_name = case_label;
    if paint_checkbox(ui, regex_rect, regex_label, st.regex, options_enabled, egui::Id::new("f26_replace_regex"), regex_name) {
        acts.push(Act::ToggleRegex);
    }
    if paint_checkbox(ui, case_rect, case_label, st.case_sensitive, options_enabled, egui::Id::new("f26_replace_case"), case_name) {
        acts.push(Act::ToggleCase);
    }

    // ---- 当前条件 / 新鲜度 / 已选数 ----
    let stale = st.preview.as_ref().map(|p| p.query != current_query(st)).unwrap_or(false);
    let fresh = st.preview.is_some() && !stale;
    let (total_hits, file_count, selected_hits) = match st.preview.as_ref() {
        Some(p) => {
            let selected: usize = p
                .files
                .iter()
                .filter(|f| !st.unchecked.contains(&f.rel))
                .map(|f| f.hits.len())
                .sum();
            (p.total_hits, p.file_count, selected)
        }
        None => (0, 0, 0),
    };

    // ---- 动作行：[预览] [替换所选（K 处）] ----
    ui.add_space(10.0);
    let preview_label = if st.preview_pending {
        if zh { "正在预览…".to_string() } else { "Previewing…".to_string() }
    } else if zh {
        "预览".to_string()
    } else {
        "Preview".to_string()
    };
    let apply_label = if st.apply_pending {
        if zh { "正在替换…".to_string() } else { "Replacing…".to_string() }
    } else if zh {
        format!("替换所选（{selected_hits} 处）")
    } else {
        format!("Replace selected ({selected_hits})")
    };
    let preview_enabled = has_project && !st.pattern.is_empty() && !st.preview_pending && !st.apply_pending;
    let apply_enabled = has_project && fresh && selected_hits > 0 && !st.apply_pending && !st.preview_pending;
    let f_btn = btn_font();
    let preview_w = (text_width(ui, &preview_label, &f_btn) + BTN_PAD_X * 2.0).max(76.0);
    let apply_w = (text_width(ui, &apply_label, &f_btn) + BTN_PAD_X * 2.0).max(96.0);
    let (act_row, _) = ui.allocate_exact_size(Vec2::new(inner_w, BTN_H), Sense::hover());
    let apply_rect = Rect::from_min_size(egui::pos2(act_row.right() - apply_w, act_row.top()), Vec2::new(apply_w, BTN_H));
    let preview_rect = Rect::from_min_size(egui::pos2(apply_rect.left() - 12.0 - preview_w, act_row.top()), Vec2::new(preview_w, BTN_H));
    hits.preview = preview_rect;
    hits.apply = apply_rect;
    let preview_kind = if fresh { BtnKind::Secondary } else { BtnKind::Primary };
    if paint_button(ui, preview_rect, &preview_label, preview_kind, preview_enabled, egui::Id::new("f26_replace_preview_btn"), &preview_label) {
        acts.push(Act::Preview);
    }
    if paint_button(ui, apply_rect, &apply_label, BtnKind::Primary, apply_enabled, egui::Id::new("f26_replace_apply_btn"), &apply_label) {
        acts.push(Act::Apply);
    }

    // ---- 就地反馈：错误 / 提醒 / 过期提示 / 成功报告 ----
    if let Some(err) = st.error.clone() {
        ui.add_space(10.0);
        note_block(ui, inner_w, &err, theme::alert(), theme::alert_wash());
    }
    if let Some(warn) = st.warning.clone() {
        ui.add_space(8.0);
        note_block(ui, inner_w, &warn, theme::alert(), theme::alert_wash());
    }
    if stale && st.preview_pending == false && st.apply_pending == false && st.error.is_none() {
        ui.add_space(8.0);
        let text = if zh {
            "条件已改动：下面还是上一次预览的结果。请重新点「预览」，确认后才能替换。"
        } else {
            "Options changed: these results are from the previous preview. Click Preview again before replacing."
        };
        note_block(ui, inner_w, text, theme::alert(), theme::alert_wash());
    }
    if let Some(report) = st.report.clone() {
        ui.add_space(12.0);
        let summary = report_summary(&report, zh);
        let hint = if zh {
            "可在版本历史（Ctrl+Shift+H）里用标签为「替换前自动」的快照恢复这些文稿。"
        } else {
            "Restore these files from Version history (Ctrl+Shift+H); each one has a before-replace snapshot."
        };
        note_block(ui, inner_w, &summary, theme::ink(), theme::accent_wash());
        ui.add_space(4.0);
        ui.label(egui::RichText::new(hint).size(11.5).color(theme::ink_dim()));
    }

    // ---- 结果区 ----
    if st.preview.is_none() && !st.preview_pending && !st.apply_pending && st.report.is_none() && st.error.is_none() {
        ui.add_space(12.0);
        let hint = if zh {
            "输入要查找的内容，点「预览」查看全部命中。现在不会改动任何文稿；替换前会先为每份将改的文件拍快照。"
        } else {
            "Type what to find, then click Preview to see every match. Nothing is written yet; each file gets a snapshot before it changes."
        };
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }
    if st.apply_pending {
        ui.add_space(10.0);
        let hint = if zh { "正在写入：先为每个将改的文件拍一份「替换前自动」快照，再逐个落盘；中途失败会回滚。" } else { "Writing: each file gets a before-replace snapshot first, then files are written atomically; any failure is rolled back." };
        ui.label(egui::RichText::new(hint).size(11.5).color(theme::ink_dim()));
        return;
    }
    if st.preview_pending && st.preview.is_none() {
        ui.add_space(12.0);
        let hint = if zh { "正在扫描工程里的文稿…" } else { "Scanning the project for matches…" };
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }
    let Some(preview) = st.preview.as_ref() else { return };

    // 顶部统计 + 全选/全不选（只在有预览时出现）
    ui.add_space(12.0);
    let (stats_row, _) = ui.allocate_exact_size(Vec2::new(inner_w, SMALL_BTN_H), Sense::hover());
    let stats_text = if zh {
        format!("命中 {} 处 · {} 个文件 · 已选 {} 处", total_hits, file_count, selected_hits)
    } else {
        format!("{} hits · {} files · {} selected", total_hits, file_count, selected_hits)
    };
    let sf = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let sg = ui.painter().layout_no_wrap(stats_text, sf, theme::ink_dim());
    ui.painter().galley(
        egui::pos2(stats_row.left() + 2.0, stats_row.center().y - sg.size().y * 0.5),
        sg,
        theme::ink_dim(),
    );
    let all_label = if zh { "全选" } else { "Select all" };
    let none_label = if zh { "全不选" } else { "Select none" };
    let gf = btn_font();
    let w_all = (text_width(ui, all_label, &gf) + 16.0).max(40.0);
    let w_none = (text_width(ui, none_label, &gf) + 16.0).max(40.0);
    let none_rect = Rect::from_min_size(egui::pos2(stats_row.right() - w_none, stats_row.center().y - SMALL_BTN_H * 0.5), Vec2::new(w_none, SMALL_BTN_H));
    let all_rect = Rect::from_min_size(egui::pos2(none_rect.left() - 4.0 - w_all, stats_row.center().y - SMALL_BTN_H * 0.5), Vec2::new(w_all, SMALL_BTN_H));
    hits.select_all = all_rect;
    hits.select_none = none_rect;
    let any_unchecked = preview.files.iter().any(|f| st.unchecked.contains(&f.rel));
    let can_select = !st.apply_pending && !st.preview_pending;
    if paint_button(ui, all_rect, all_label, BtnKind::Ghost, can_select && any_unchecked, egui::Id::new("f26_replace_select_all"), all_label) {
        acts.push(Act::SelectAll);
    }
    if paint_button(ui, none_rect, none_label, BtnKind::Ghost, can_select && selected_hits > 0, egui::Id::new("f26_replace_select_none"), none_label) {
        acts.push(Act::SelectNone);
    }

    if total_hits == 0 {
        ui.add_space(16.0);
        let (head, hint) = if zh {
            ("没有找到匹配", "换个关键词，或检查「正则」「区分大小写」开关，再点「预览」。")
        } else {
            ("No matches found", "Try another keyword, check the Regex and Case sensitive switches, then click Preview again.")
        };
        ui.label(egui::RichText::new(head).size(14.0).color(theme::ink()));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        if !preview.warnings.is_empty() {
            ui.add_space(8.0);
            draw_warnings(ui, &preview.warnings, zh);
        }
        return;
    }

    let used = (ui.cursor().top() - start_y).max(0.0);
    let list_max = (max_h - PAD * 2.0 - used - 6.0).max(120.0);
    let row_w = (ui.available_width() - SCROLL_RESERVE).max(240.0);
    egui::ScrollArea::vertical()
        .id_salt(LIST_ID)
        .auto_shrink([false, true])
        .max_height(list_max)
        .show(ui, |ui| {
            ui.set_min_width(row_w);
            ui.set_max_width(row_w);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, file) in preview.files.iter().enumerate() {
                if i > 0 {
                    ui.add_space(FILE_GAP);
                }
                let checked = !st.unchecked.contains(&file.rel);
                let _ = w;
                draw_file_group(ui, file, checked, row_w, zh, hits, acts);
            }
            if !preview.warnings.is_empty() {
                ui.add_space(10.0);
                draw_warnings(ui, &preview.warnings, zh);
            }
        });
}

/// 画「项目内替换」浮层（主窗 overlays 时由 `LumenApp::ui` 每帧调用；关闭后仍轮询后台结果）。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    // 浮层打开时 `LumenApp::ui` 先把这一帧的原始键盘/指针事件收走了（编辑区与全局快捷键都看不到）。
    // 到这里原样还给 egui，只让浮层里的输入框 / 复选 / 按钮消费：J1「一个主人」。
    if !app.replace_ui.stashed_events.is_empty() {
        let evs = std::mem::take(&mut app.replace_ui.stashed_events);
        ctx.input_mut(|i| i.events.extend(evs));
    }
    // 即使面板关着也要收后台结果：写盘不会因为用户按了 Esc 就被丢下不管。
    app.replace_poll();
    if app.replace_ui.preview_pending || app.replace_ui.apply_pending {
        ctx.request_repaint_after(Duration::from_millis(30));
    }
    if !app.replace_open {
        app.replace_ui.was_open = false;
        return;
    }
    if !app.replace_ui.was_open {
        app.replace_ui.was_open = true;
        app.replace_ui.focus_pattern = true;
    }
    let zh = app.lang == Lang::Zh;
    let has_project = app.project.is_some();
    let apply_pending = app.replace_ui.apply_pending;

    // 浮层开着时全局快捷键被收起来了：Ctrl+Shift+R 在这里自己认（开 ↔ 关）；写盘进行中不关。
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::R)) {
        if !apply_pending {
            app.replace_close();
            return;
        }
    }
    // Esc = 关闭（和首选项 / 关于 / 回收站一致）；输入法组合期间不抢 Esc；写盘进行中不关。
    if ctx.input(|i| i.key_pressed(Key::Escape)) && app.ime_preedit.is_empty() {
        if !apply_pending {
            app.replace_close();
            return;
        }
    }

    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 40.0).max(320.0));
    let top = (screen.height() * 0.05).clamp(12.0, 48.0);
    let max_h = (screen.height() - top - 16.0).max(240.0);
    let inner_w = w - PAD * 2.0;

    // 遮罩：Foreground 一整块可点区域，挡住下面的指针事件（点面板外 = 关）。
    let mut scrim_clicked = false;
    egui::Area::new(egui::Id::new(SCRIM_ID))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(rect, egui::Rounding::ZERO, theme::scrim());
            if resp.clicked() {
                scrim_clicked = true;
            }
        });

    let mut hits = ReplaceHits::default();
    let mut acts: Vec<Act> = Vec::new();
    let area = egui::Area::new(egui::Id::new(PANEL_ID))
        .order(egui::Order::Tooltip)
        .fade_in(false)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + top))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(PAD))
                .show(ui, |ui| {
                    panel_ui(ui, app, zh, has_project, w, inner_w, max_h, &mut hits, &mut acts);
                });
        });
    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.replace_ui.hits = hits;

    let inside_panel = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|q| panel_rect.contains(q))
        .unwrap_or(false);
    let mut close = scrim_clicked && !inside_panel && !apply_pending;
    for act in acts {
        match act {
            Act::Close => close = true,
            Act::ToggleRegex => {
                let st = &mut app.replace_ui;
                st.regex = !st.regex;
                st.error = None;
            }
            Act::ToggleCase => {
                let st = &mut app.replace_ui;
                st.case_sensitive = !st.case_sensitive;
                st.error = None;
            }
            Act::Preview => app.replace_start_preview(),
            Act::Apply => app.replace_start_apply(),
            Act::SelectAll => app.replace_select_all(),
            Act::SelectNone => app.replace_select_none(),
            Act::ToggleFile(rel) => app.replace_toggle_file(&rel),
        }
    }
    if close {
        app.replace_close();
    }
}
