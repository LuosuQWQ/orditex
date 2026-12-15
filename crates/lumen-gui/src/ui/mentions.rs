//! F-27 人物与设定（提及表）浮层。
//!
//! 立意：给写作者的一张**人物小传索引卡**。词是用户自己指定的（人名、地名、设定里的物什），
//! 正文保持纯文本，不需要 `[[ ]]` 或任何标记。版式安静如稿纸：surface 卡片上只有纸与墨，
//! 唯一的一笔蓝黑墨水用在命中词上——像校样时用钢笔把人物名逐个圈出来（`accent` 字 +
//! `accent_wash` 底），总次数是一枚同色的小印记。其余全是留白与色块，不画分割线。
//!
//! 状态都挂在 `LumenApp` 上：`mentions_open` + `mentions_ui: MentionsUiState`。
//! 索引结果缓存在 `mentions_ui.result`，只在打开面板 / 词表变化 / 点刷新 / 换工程时重算；
//! 小工程（未归档稿件 ≤ [`SYNC_DOC_LIMIT`] 篇）同步统计，打开即出结果；更大的工程放到
//! 后台线程，帧里轮询（状态行显示「正在统计…」），不冻结界面。
//!
//! 键盘归属（J1）：面板打开时 `app.rs::handle_shortcuts` 只留开关快捷键，
//! `LumenApp::mentions_stash_events` 把本帧输入事件先收起，由本模块开头再放进浮层——
//! 正文编辑器收不到文字 / 退格 / 回车，输入只属于面板里的输入框。
//! 点到一条命中即跳转并关闭面板，把光标交还正文（J1：键盘主人回到编辑器）。

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Key as EKey, Rect, Sense, Vec2};
use lumen_index::mentions::{
    self, MentionIndex, MentionOptions, ProjectScan, ScanWarning, TermError, TermMentions, TermsWarning,
    MAX_TERMS,
};
use lumen_core::TextBuffer;

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;

/// 面板 Area 的 id（用例按它查矩形）。
pub const PANEL_ID: &str = "f27_mentions_panel";
const SCRIM_ID: &str = "f27_mentions_scrim";
const DIALOG_ID: &str = "f27_mentions_dialog";
/// 输入框的固定 egui id（`a11y::name_input` 与用例都按它找）。
pub const INPUT_ID: &str = "f27_mentions_input";
const SCROLL_ID: &str = "f27_mentions_scroll";
/// 面板宽（pt）：够放下「词名 + 总次数 + 文件标题/相对路径 + 上下文」，又不至于铺满宽窗。
pub const PANEL_W: f32 = 720.0;
const PAD: f32 = 18.0;
const BTN_H: f32 = 34.0;
const CHIP_H: f32 = 26.0;
const CHIP_GAP: f32 = 8.0;
const FILE_ROW_H: f32 = 30.0;
const OCC_H: f32 = 26.0;
/// 每篇文件最多展示前几条命中上下文（引擎给前 4 条附片段，这里只摆前 3 条）。
pub const SHOWN_SNIPPETS: usize = 3;
/// 未归档稿件不超过这个篇数时同步统计（打开即出结果，用例可确定断言）；
/// 更多的工程放后台线程，帧里轮询。
pub const SYNC_DOC_LIMIT: usize = 32;
const POLL_MS: u64 = 16;

// ============================================================ 文案（中英两套，纯函数）

pub fn title_text(zh: bool) -> &'static str {
    if zh { "人物与设定" } else { "People & places" }
}

pub fn subtitle_text(zh: bool) -> &'static str {
    if zh {
        "只统计你指定的名字和词。正文保持纯文本，不需要任何特殊标记。"
    } else {
        "Only the names and terms you add are counted. Your text stays plain; no special markup needed."
    }
}

pub fn input_placeholder(zh: bool) -> &'static str {
    if zh { "添加人名或设定词，如：沈青禾" } else { "Add a name or setting term, e.g. Mira" }
}

pub fn input_a11y(zh: bool) -> &'static str {
    if zh { "添加人物或设定词" } else { "Add a person or setting term" }
}

pub fn add_label(zh: bool) -> &'static str {
    if zh { "添加" } else { "Add" }
}

pub fn refresh_label(zh: bool) -> &'static str {
    if zh { "刷新" } else { "Refresh" }
}

pub fn refresh_a11y(zh: bool) -> &'static str {
    if zh { "刷新提及索引" } else { "Refresh mentions" }
}

pub fn remove_name(term: &str, zh: bool) -> String {
    if zh {
        format!("移除「{term}」")
    } else {
        format!("Remove {term}")
    }
}

pub fn count_text(n: usize, zh: bool) -> String {
    if zh {
        format!("共 {n} 处")
    } else if n == 1 {
        "1 mention".to_string()
    } else {
        format!("{n} mentions")
    }
}

pub fn file_count_text(n: usize, zh: bool) -> String {
    if zh {
        format!("{n} 处")
    } else if n == 1 {
        "1 mention".to_string()
    } else {
        format!("{n} mentions")
    }
}

pub fn file_row_name(term: &str, title: &str, rel: &str, count: usize, zh: bool) -> String {
    let title = if title.is_empty() { rel } else { title };
    if zh {
        if title == rel {
            format!("跳到「{term}」在《{title}》的命中，共 {count} 处")
        } else {
            format!("跳到「{term}」在《{title}》（{rel}）的命中，共 {count} 处")
        }
    } else if title == rel {
        format!("Go to {term} in {title}, {}", file_count_text(count, zh))
    } else {
        format!("Go to {term} in {title} ({rel}), {}", file_count_text(count, zh))
    }
}

pub fn occ_row_name(term: &str, title: &str, line: usize, col: usize, zh: bool) -> String {
    if zh {
        format!("「{term}」在《{title}》第 {line} 行第 {col} 列")
    } else {
        format!("{term} in {title}, line {line}, column {col}")
    }
}

/// 空词表：引导添加第一个词。
pub fn empty_terms_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("还没有设定词", "在上面输入一个人名或地名，按回车添加。比如：沈青禾、旧桥。")
    } else {
        ("No terms yet", "Type a name or place above and press Enter to add it. For example: Mira, the Old Bridge.")
    }
}

/// 词表非空但全库零命中：说清下一步。
pub fn no_mentions_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("还没有命中", "确认词已添加，或检查错别字。")
    } else {
        ("No mentions yet", "Check that the term is in the list, or look for a typo.")
    }
}

pub fn no_hits_in_term(zh: bool) -> &'static str {
    if zh { "没有命中" } else { "No matches" }
}

pub fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("人物与设定只在工程里可用", "打开一个工程后，你添加的人名和设定词会保存在工程里，并在这里统计。")
    } else {
        ("People & places works inside a project", "Open a project, and the names and terms you add are saved with it and counted here.")
    }
}

pub fn scanning_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("正在统计…", "正在读工程里的稿件，结果出来后会列在这里。")
    } else {
        ("Counting...", "Reading the project's docs. Results will appear here when the count finishes.")
    }
}

pub fn scanning_text(zh: bool) -> String {
    if zh { "正在统计…".to_string() } else { "Counting...".to_string() }
}

pub fn summary_text(docs: usize, skipped: usize, elapsed_us: u64, zh: bool) -> String {
    let ms = elapsed_us as f64 / 1000.0;
    if zh {
        if skipped > 0 {
            format!("已扫 {docs} 篇 · 跳过 {skipped} 篇 · 用时 {ms:.1} ms")
        } else {
            format!("已扫 {docs} 篇 · 用时 {ms:.1} ms")
        }
    } else if skipped > 0 {
        format!("Scanned {docs} docs in {ms:.1} ms · {skipped} skipped")
    } else {
        format!("Scanned {docs} docs in {ms:.1} ms")
    }
}

pub fn header_a11y(term: &str, total: usize, zh: bool) -> String {
    format!("{} {}", term, count_text(total, zh))
}

// ============================================================ 反馈 / 热区 / 状态

/// 面板里的回执与报错（不自动消失；下一次动作替换它）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feedback {
    /// 已添加并保存。
    Added(String),
    /// 已移除并保存。
    Removed(String),
    /// 已重新统计。
    Refreshed { docs: usize, us: u64 },
    /// 空输入按了回车 / 点了添加。
    EmptyInput,
    /// 词已经在表里。
    Duplicate(String),
    /// 词不合法（空 / 超长 / 含控制字符 / 超出词表上限）。
    InvalidTerm(TermError),
    /// 写盘失败（原词表未动）。
    SaveFailed(String),
}

impl Feedback {
    /// 是否是错误（红字 + alert_wash 底）。
    pub fn is_error(&self) -> bool {
        matches!(self, Feedback::EmptyInput | Feedback::Duplicate(_) | Feedback::InvalidTerm(_) | Feedback::SaveFailed(_))
    }
    /// 是否该把输入墨池染成 alert_wash（输入本身有问题）。
    pub fn marks_input(&self) -> bool {
        matches!(self, Feedback::EmptyInput | Feedback::Duplicate(_) | Feedback::InvalidTerm(_))
    }
    /// 一句人话（含下一步 / 原因）。
    pub fn text(&self, zh: bool) -> String {
        match self {
            Feedback::Added(t) => {
                if zh {
                    format!("已添加「{t}」并保存")
                } else {
                    format!("Added \"{t}\" and saved")
                }
            }
            Feedback::Removed(t) => {
                if zh {
                    format!("已移除「{t}」并保存")
                } else {
                    format!("Removed \"{t}\" and saved")
                }
            }
            Feedback::Refreshed { docs, us } => {
                let ms = *us as f64 / 1000.0;
                if zh {
                    format!("已刷新：扫了 {docs} 篇，用时 {ms:.1} ms")
                } else {
                    format!("Refreshed: scanned {docs} docs in {ms:.1} ms")
                }
            }
            Feedback::EmptyInput => {
                if zh {
                    "先输入一个名字或词，再添加。".to_string()
                } else {
                    "Type a name or term first.".to_string()
                }
            }
            Feedback::Duplicate(t) => {
                if zh {
                    format!("「{t}」已经在词表里了。")
                } else {
                    format!("\"{t}\" is already in the list.")
                }
            }
            Feedback::InvalidTerm(e) => e.explain(zh),
            Feedback::SaveFailed(detail) => {
                if zh {
                    format!("词表没保存上：{detail}")
                } else {
                    "Could not save the term list. Nothing was changed.".to_string()
                }
            }
        }
    }
}

/// 一条可跳转的结果行（文件行或某条命中）。
#[derive(Clone, Debug)]
pub struct JumpHit {
    pub term_idx: usize,
    pub file_idx: usize,
    /// `None` = 文件行（跳到这篇的第一处命中）；`Some(i)` = 第 i 条命中。
    pub occ_idx: Option<usize>,
    pub rect: Rect,
}

impl JumpHit {
    /// 点它应该跳到的 (词, 文件, 命中下标)。
    pub fn target(&self) -> (usize, usize, usize) {
        (self.term_idx, self.file_idx, self.occ_idx.unwrap_or(0))
    }
    pub fn is_file_row(&self) -> bool {
        self.occ_idx.is_none()
    }
    pub fn term<'a>(&self, idx: &'a MentionIndex) -> Option<&'a TermMentions> {
        idx.terms.get(self.term_idx)
    }
}

/// 面板这一帧的控件与结果行热区（用例 / 截图脚本按它点，不猜坐标）。
#[derive(Clone, Debug)]
pub struct MentionsHits {
    pub panel: Rect,
    pub close: Rect,
    pub input: Rect,
    pub add: Rect,
    pub refresh: Rect,
    /// 词表 chips：(词, 整块可点区域)。
    pub chips: Vec<(String, Rect)>,
    /// 所有可跳转的行（先文件行，再它的前几条命中；按画面顺序）。
    pub jumps: Vec<JumpHit>,
}

impl Default for MentionsHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            input: Rect::NOTHING,
            add: Rect::NOTHING,
            refresh: Rect::NOTHING,
            chips: Vec::new(),
            jumps: Vec::new(),
        }
    }
}

impl MentionsHits {
    pub fn chip_of(&self, term: &str) -> Option<Rect> {
        self.chips.iter().find(|(t, _)| t == term).map(|(_, r)| *r)
    }
    /// 某个词某篇文件的「文件行」热区（点它跳到第一处命中）。
    pub fn file_row(&self, term_idx: usize, file_idx: usize) -> Option<Rect> {
        self.jumps.iter().find(|j| j.term_idx == term_idx && j.file_idx == file_idx && j.occ_idx.is_none()).map(|j| j.rect)
    }
    /// 某个词某篇文件第 `occ_idx` 条命中的热区。
    pub fn occ_row(&self, term_idx: usize, file_idx: usize, occ_idx: usize) -> Option<Rect> {
        self.jumps.iter().find(|j| j.term_idx == term_idx && j.file_idx == file_idx && j.occ_idx == Some(occ_idx)).map(|j| j.rect)
    }
}

/// chips 的 egui id（用例可 `ctx.memory_mut(|m| m.request_focus(chip_id(term)))` 测键盘焦点）。
pub fn chip_id(term: &str) -> egui::Id {
    egui::Id::new(("f27_mentions_chip", term))
}

struct ScanMsg {
    seq: u64,
    root: PathBuf,
    terms: Vec<String>,
    scan: ProjectScan,
}

/// 提及表浮层的全部界面状态。挂在 `LumenApp::mentions_ui`。
pub struct MentionsUiState {
    /// 当前工程词表（规范化后，与磁盘一致）。
    pub terms: Vec<String>,
    /// 输入框里的草稿。
    pub input: String,
    /// 最近一次统计结果（缓存；不在每帧重算）。
    pub result: MentionIndex,
    /// 当前词表 / 工程的统计是否已经完成。
    pub loaded: bool,
    /// 后台统计是否在跑。
    pub scanning: bool,
    /// 下一帧把焦点给输入框。
    pub input_focus: bool,
    /// 上一帧输入框是否有焦点（回车那一帧 TextEdit 会当场交还焦点，靠它认出「回车=添加」）。
    pub enter_armed: bool,
    /// 最近一次动作的回执 / 报错。
    pub feedback: Option<Feedback>,
    /// 读词表时的问题（坏 JSON 等，按空表处理并提示可重建）。
    pub load_warnings: Vec<TermsWarning>,
    pub docs_scanned: usize,
    pub docs_skipped: usize,
    pub warnings: Vec<ScanWarning>,
    pub elapsed_us: u64,
    /// 本帧热区（用例用）。
    pub hits: MentionsHits,
    root: Option<PathBuf>,
    seq: u64,
    pending: Option<Receiver<ScanMsg>>,
    pending_refresh: bool,
}

impl Default for MentionsUiState {
    fn default() -> Self {
        Self {
            terms: Vec::new(),
            input: String::new(),
            result: MentionIndex::default(),
            loaded: false,
            scanning: false,
            input_focus: false,
            enter_armed: false,
            feedback: None,
            load_warnings: Vec::new(),
            docs_scanned: 0,
            docs_skipped: 0,
            warnings: Vec::new(),
            elapsed_us: 0,
            hits: MentionsHits::default(),
            root: None,
            seq: 0,
            pending: None,
            pending_refresh: false,
        }
    }
}

// ============================================================ App 层方法

impl LumenApp {
    fn mentions_root(&self) -> Option<PathBuf> {
        self.project.as_ref().map(|p| p.root().to_path_buf())
    }

    /// 打开「人物与设定」：读词表（坏文件按空表 + 警告）并统计一次，焦点给输入框。
    pub fn mentions_open_panel(&mut self) {
        self.mentions_open = true;
        self.mentions_ui.input_focus = true;
        self.mentions_ui.feedback = None;
        self.mentions_reload();
    }

    /// 关闭面板（保留缓存：再次打开会重新读盘统计）。
    pub fn mentions_close(&mut self) {
        self.mentions_open = false;
        self.mentions_ui.input_focus = false;
        self.mentions_ui.enter_armed = false;
        self.mentions_ui.pending = None;
        self.mentions_ui.scanning = false;
        self.mentions_ui.pending_refresh = false;
        self.mentions_ui.seq = self.mentions_ui.seq.wrapping_add(1);
        self.mentions_deferred_events.clear();
    }

    /// 开 / 关切换（快捷键 Ctrl+Shift+M）。
    pub fn mentions_toggle(&mut self) {
        if self.mentions_open {
            self.mentions_close();
        } else {
            self.mentions_open_panel();
        }
    }

    /// 面板开着时把本帧输入事件先收起来：正文编辑器这一帧收不到任何键盘 / 文本 / IME
    /// 提交事件；[`ui::mentions::draw`] 开头再把它们放回输入队列，只给浮层里的控件。
    pub fn mentions_stash_events(&mut self, ctx: &egui::Context) {
        if self.mentions_open {
            let evs = ctx.input_mut(|i| std::mem::take(&mut i.events));
            self.mentions_deferred_events = evs;
        } else if !self.mentions_deferred_events.is_empty() {
            self.mentions_deferred_events.clear();
        }
    }

    /// 重新读词表 + 重算索引（打开面板 / 切工程时用）。
    fn mentions_reload(&mut self) {
        self.mentions_ui.pending_refresh = false;
        self.mentions_ui.feedback = None;
        let Some(root) = self.mentions_root() else {
            self.mentions_ui.root = None;
            self.mentions_ui.terms.clear();
            self.mentions_ui.result = MentionIndex::default();
            self.mentions_ui.loaded = false;
            self.mentions_ui.scanning = false;
            self.mentions_ui.pending = None;
            self.mentions_ui.load_warnings.clear();
            self.mentions_ui.warnings.clear();
            self.mentions_ui.docs_scanned = 0;
            self.mentions_ui.docs_skipped = 0;
            self.mentions_ui.elapsed_us = 0;
            self.mentions_ui.seq = self.mentions_ui.seq.wrapping_add(1);
            return;
        };
        let loaded = mentions::load_terms(&root);
        self.mentions_ui.root = Some(root);
        self.mentions_ui.terms = loaded.terms;
        self.mentions_ui.load_warnings = loaded.warnings;
        self.mentions_start_scan();
    }

    /// 若内存里的词表不是这个工程的：从盘上读一次（用例直接调 `mentions_add_term` 时也安全）。
    fn mentions_ensure_terms(&mut self, root: &std::path::Path) {
        if self.mentions_ui.root.as_deref() != Some(root) {
            let loaded = mentions::load_terms(root);
            self.mentions_ui.root = Some(root.to_path_buf());
            self.mentions_ui.terms = loaded.terms;
            self.mentions_ui.load_warnings = loaded.warnings;
            self.mentions_ui.result = MentionIndex::default();
            self.mentions_ui.loaded = false;
        }
    }

    /// 起一轮统计：小工程同步（返回时结果已就绪）；大工程开后台线程，由 [`Self::mentions_poll`] 收。
    fn mentions_start_scan(&mut self) {
        let Some(root) = self.mentions_ui.root.clone() else { return };
        let Some(project) = self.project.clone() else { return };
        self.mentions_ui.seq = self.mentions_ui.seq.wrapping_add(1);
        let seq = self.mentions_ui.seq;
        let terms = self.mentions_ui.terms.clone();
        let options = MentionOptions { ignore_case: false, snippets_per_file: SHOWN_SNIPPETS + 1 };
        self.mentions_ui.pending = None;
        self.mentions_ui.pending_refresh = false;
        self.mentions_ui.scanning = false;
        self.mentions_ui.warnings.clear();
        self.mentions_ui.docs_scanned = 0;
        self.mentions_ui.docs_skipped = 0;
        self.mentions_ui.elapsed_us = 0;
        if terms.is_empty() {
            self.mentions_ui.result = MentionIndex::default();
            self.mentions_ui.loaded = true;
            return;
        }
        // 先摆出零值占位（词序不变），统计完成后一次性换上
        self.mentions_ui.result = MentionIndex {
            terms: terms.iter().map(|t| TermMentions { term: t.clone(), total: 0, files: Vec::new() }).collect(),
        };
        self.mentions_ui.loaded = false;
        if project.docs().len() <= SYNC_DOC_LIMIT {
            let scan = mentions::scan_project_mentions(&project, &terms, &options);
            self.mentions_apply_scan(seq, root, terms, scan);
            return;
        }
        self.mentions_ui.scanning = true;
        let (tx, rx) = std::sync::mpsc::channel::<ScanMsg>();
        self.mentions_ui.pending = Some(rx);
        let _ = std::thread::Builder::new().name("lumen-mentions".to_string()).spawn(move || {
            let scan = mentions::scan_project_mentions(&project, &terms, &options);
            let _ = tx.send(ScanMsg { seq, root, terms, scan });
        });
    }

    fn mentions_apply_scan(&mut self, seq: u64, root: PathBuf, terms: Vec<String>, scan: ProjectScan) {
        if seq != self.mentions_ui.seq {
            return;
        }
        if self.mentions_ui.root.as_deref() != Some(root.as_path()) {
            return;
        }
        if self.mentions_ui.terms != terms {
            return;
        }
        self.mentions_ui.result = scan.index;
        self.mentions_ui.docs_scanned = scan.docs_scanned;
        self.mentions_ui.docs_skipped = scan.docs_skipped;
        self.mentions_ui.warnings = scan.warnings;
        self.mentions_ui.elapsed_us = scan.elapsed_us;
        self.mentions_ui.loaded = true;
        self.mentions_ui.scanning = false;
        if self.mentions_ui.pending_refresh {
            self.mentions_ui.pending_refresh = false;
            self.mentions_ui.feedback = Some(Feedback::Refreshed {
                docs: self.mentions_ui.docs_scanned,
                us: self.mentions_ui.elapsed_us,
            });
        }
    }

    /// 收后台统计结果（每帧开头调一次；没有后台任务时是空操作）。
    pub fn mentions_poll(&mut self) {
        let Some(rx) = self.mentions_ui.pending.as_ref() else { return };
        match rx.try_recv() {
            Ok(msg) => {
                self.mentions_ui.pending = None;
                self.mentions_ui.scanning = false;
                let ScanMsg { seq, root, terms, scan } = msg;
                self.mentions_apply_scan(seq, root, terms, scan);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.mentions_ui.pending = None;
                self.mentions_ui.scanning = false;
            }
        }
    }

    /// 加一个词：校验（空 / 超长 / 控制字符 / 重复 / 超出上限）→ 写盘成功才更新词表并重算。
    /// 失败时就地给回执，词表与磁盘都不动。返回是否真的加上了。
    pub fn mentions_add_term(&mut self, raw: &str) -> bool {
        let Some(root) = self.mentions_root() else { return false };
        self.mentions_ensure_terms(&root);
        let term = match mentions::validate_term(raw) {
            Ok(t) => t,
            Err(TermError::Empty) => {
                self.mentions_ui.feedback = Some(Feedback::EmptyInput);
                return false;
            }
            Err(e) => {
                self.mentions_ui.feedback = Some(Feedback::InvalidTerm(e));
                return false;
            }
        };
        if self.mentions_ui.terms.iter().any(|t| t == &term) {
            self.mentions_ui.feedback = Some(Feedback::Duplicate(term));
            return false;
        }
        if self.mentions_ui.terms.len() >= MAX_TERMS {
            self.mentions_ui.feedback = Some(Feedback::InvalidTerm(TermError::TooMany { max: MAX_TERMS }));
            return false;
        }
        let mut next = self.mentions_ui.terms.clone();
        next.push(term.clone());
        match mentions::save_terms(&root, &next) {
            Ok(saved) => {
                self.mentions_ui.terms = saved;
                // 写盘成功 = 坏词表文件已经被重建，旧警告不再挂着
                self.mentions_ui.load_warnings.clear();
                if self.mentions_ui.input.trim() == raw.trim() {
                    self.mentions_ui.input.clear();
                }
                self.mentions_ui.input_focus = true;
                self.mentions_ui.feedback = Some(Feedback::Added(term));
                self.mentions_start_scan();
                true
            }
            Err(e) => {
                self.mentions_ui.feedback = Some(Feedback::SaveFailed(e.message));
                false
            }
        }
    }

    /// 移除一个词（按词名）：写盘成功才更新词表并重算；不在表里返回 false。
    pub fn mentions_remove_term(&mut self, term: &str) -> bool {
        let Some(root) = self.mentions_root() else { return false };
        self.mentions_ensure_terms(&root);
        let Some(pos) = self.mentions_ui.terms.iter().position(|t| t == term) else { return false };
        let mut next = self.mentions_ui.terms.clone();
        next.remove(pos);
        match mentions::save_terms(&root, &next) {
            Ok(saved) => {
                self.mentions_ui.terms = saved;
                self.mentions_ui.load_warnings.clear();
                self.mentions_ui.feedback = Some(Feedback::Removed(term.to_string()));
                self.mentions_start_scan();
                true
            }
            Err(e) => {
                self.mentions_ui.feedback = Some(Feedback::SaveFailed(e.message));
                false
            }
        }
    }

    /// 刷新：重新读词表（手工改过 mentions.json 也认）并重算索引。小工程返回时已完成。
    pub fn mentions_refresh(&mut self) -> bool {
        let Some(root) = self.mentions_root() else { return false };
        let loaded = mentions::load_terms(&root);
        self.mentions_ui.root = Some(root);
        self.mentions_ui.terms = loaded.terms;
        self.mentions_ui.load_warnings = loaded.warnings;
        self.mentions_ui.feedback = None;
        self.mentions_start_scan();
        if self.mentions_ui.scanning {
            self.mentions_ui.pending_refresh = true;
        } else {
            self.mentions_ui.feedback = Some(Feedback::Refreshed {
                docs: self.mentions_ui.docs_scanned,
                us: self.mentions_ui.elapsed_us,
            });
        }
        true
    }

    /// 点一条命中（或文件行）：打开对应文档并定位光标。
    ///
    /// - 文档已在标签里就切过去（保留内存里未保存的修改）；否则用现有 `open_file_at` 打开；
    /// - 目标字节 = 命中字节。若文档在与索引后被编辑过、这个字节处已经不是那个词，
    ///   就在当前正文里重新找这个词：优先取同一序号的那处，没有就取第一处；一处都没有才退回
    ///   旧的字节并夹到字符边界。命中词按字面量 / 区分大小写核对（与统计口径一致）；
    /// - 设 `cursor = 目标字节`、`anchor = None`，滚动到光标可见；
    /// - 成功后关闭面板，把键盘交还正文。打不开（文件被移走等）则留在面板里返回 false，
    ///   原因由 `open_file_at` 写进 `last_error`（toast）。
    pub fn mentions_jump(&mut self, term_idx: usize, file_idx: usize, occ_idx: usize) -> bool {
        let Some((rel, term, occ)) = ({
            let Some(t) = self.mentions_ui.result.terms.get(term_idx) else { return false };
            let Some(f) = t.files.get(file_idx) else { return false };
            let Some(o) = f.occurrences.get(occ_idx) else { return false };
            Some((f.rel.clone(), t.term.clone(), o.clone()))
        }) else {
            return false;
        };
        let Some(project) = self.project.as_ref() else { return false };
        let Ok(abs) = project.doc_path(&rel) else { return false };
        self.open_file_at(abs.clone());
        let opened = self.docs.get(self.active).and_then(|d| d.path.as_deref()) == Some(abs.as_path());
        if !opened {
            return false;
        }
        let len = self.doc().buffer.len_bytes();
        let text = self.doc().buffer.slice(0..len).to_string();
        let target = resolve_jump_target(&text, &term, occ.byte, occ_idx);
        let d = self.doc_mut();
        d.cursor = target;
        d.anchor = None;
        d.scroll_to_cursor();
        self.mentions_close();
        true
    }
}

/// 把某个字符边界之前最近的合法边界返回（>=0）。
fn snap_to_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// 跳转目标的字节：命中处仍是那个词就用旧字节；否则在当前正文里重找（同序号 → 第一处 → 旧字节）。
///
/// 纯函数，单测直接钉「文档被编辑过」的三种情形。
pub fn resolve_jump_target(text: &str, term: &str, old_byte: usize, occ_idx: usize) -> usize {
    let at = snap_to_boundary(text, old_byte);
    let end = at + term.len();
    if !term.is_empty() && end <= text.len() && &text.as_bytes()[at..end] == term.as_bytes() {
        return at;
    }
    // 文档被编辑过：按当前正文重新统计这一个词（只扫这一篇、只用一个词）
    let terms = [term.to_string()];
    let docs = [mentions::MentionDoc::new("", "", text)];
    let opts = MentionOptions { ignore_case: false, snippets_per_file: 0 };
    let fresh = mentions::index_mentions(&terms, &docs, &opts);
    if let Some(f) = fresh.terms.first().and_then(|t| t.files.first()) {
        if let Some(o) = f.occurrences.get(occ_idx).or_else(|| f.occurrences.first()) {
            return snap_to_boundary(text, o.byte);
        }
    }
    at
}

// ============================================================ 自绘小件

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, name, a11y::clickable);
    if resp.hovered() {
        ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "×",
        FontId::new(17.0, FontFamily::Proportional),
        if resp.hovered() { theme::ink() } else { theme::ink_faint() },
    );
    (resp.clicked(), rect)
}

/// 一块圆角的提示色块（错误：alert 字 + alert_wash 底；回执：ink_dim 字 + accent_wash 底）。
fn note_block(ui: &mut egui::Ui, width: f32, text: &str, fg: Color32, bg: Color32, size: f32) {
    let font = FontId::new(size, FontFamily::Proportional);
    let galley = ui.painter().layout(text.to_string(), font, fg, (width - 20.0).max(80.0));
    let h = galley.size().y + 12.0;
    let (_, rect) = ui.allocate_space(Vec2::new(width, h));
    let p = ui.painter();
    p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), bg);
    p.galley(egui::pos2(rect.left() + 10.0, rect.top() + 6.0), galley, fg);
}

/// 列表行（文件行 / 命中行）的底与焦点标记：hover 变深；焦点整块 accent_wash + 左缘 2pt accent 条。
fn paint_row_bg(ui: &egui::Ui, rect: Rect, focused: bool, hovered: bool, down: bool) {
    let p = ui.painter();
    if focused {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_wash());
        p.rect_filled(
            Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 3.0), Vec2::new(2.0, rect.height() - 6.0)),
            egui::Rounding::same(1.0),
            theme::accent(),
        );
    } else if down {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::surface(), theme::ink(), 0.11));
    } else if hovered {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
    }
}

fn draw_term_header(ui: &mut egui::Ui, ti: usize, tm: &TermMentions, row_w: f32, zh: bool) {
    let (_, rect) = ui.allocate_space(Vec2::new(row_w, 30.0));
    let p = ui.painter();
    let ng = p.layout_no_wrap(tm.term.clone(), FontId::new(15.0, FontFamily::Proportional), theme::ink());
    let tx = rect.left() + 4.0;
    let ty = rect.center().y - ng.size().y * 0.5;
    p.galley(egui::pos2(tx, ty), ng.clone(), theme::ink());
    let pill_text = count_text(tm.total, zh);
    let (bg, fg) = if tm.total > 0 { (theme::accent_wash(), theme::accent()) } else { (theme::surface_2(), theme::ink_dim()) };
    let pg = p.layout_no_wrap(pill_text.clone(), FontId::new(11.5, FontFamily::Proportional), fg);
    let pw = pg.size().x + 16.0;
    let ph = 20.0;
    let pill = Rect::from_min_size(egui::pos2(tx + ng.size().x + 10.0, rect.center().y - ph * 0.5), Vec2::new(pw, ph));
    p.rect_filled(pill, egui::Rounding::same(ph * 0.5), bg);
    p.galley(egui::pos2(pill.left() + 8.0, pill.center().y - pg.size().y * 0.5), pg, fg);
    a11y::region(ui, rect, egui::Id::new(("f27_term_heading", ti)), Role::Heading, header_a11y(&tm.term, tm.total, zh));
}

// ============================================================ 画

/// 画人物与设定浮层（由 `LumenApp::ui` 在浮层区每帧调用）。关着时只把暂存的输入事件放回。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    // 打开时本帧的事件被 `mentions_stash_events` 收起来了：先放回输入队列，后面的控件才收得到
    if !app.mentions_deferred_events.is_empty() {
        let evs = std::mem::take(&mut app.mentions_deferred_events);
        ctx.input_mut(|i| i.events.extend(evs));
    }
    if !app.mentions_open {
        return;
    }
    app.mentions_poll();
    // 工程换了：词表和索引跟着换（换工程才重算，不在每帧扫全文）
    let cur_root = app.project.as_ref().map(|p| p.root().to_path_buf());
    if cur_root != app.mentions_ui.root {
        app.mentions_reload();
    }
    let zh = app.lang == Lang::Zh;
    // Esc = 关（输入法组合期间不抢 Esc）
    if ctx.input(|i| i.key_pressed(EKey::Escape)) && app.ime_preedit.is_empty() {
        app.mentions_close();
        return;
    }
    if app.mentions_ui.scanning {
        ctx.request_repaint_after(Duration::from_millis(POLL_MS));
    }
    let enter_now = ctx.input(|i| i.key_pressed(EKey::Enter));
    let space_now = ctx.input(|i| i.key_pressed(EKey::Space));
    let composing = !app.ime_preedit.is_empty();
    let has_project = app.project.is_some();
    let screen = ctx.screen_rect();
    let w = if has_project { PANEL_W } else { 480.0 }.min((screen.width() - 40.0).max(280.0));
    let top = (screen.height() * 0.08).clamp(12.0, 56.0);
    let max_h = (screen.height() - top - 14.0).max(160.0);
    let inner_w = w - PAD * 2.0;

    // ---- 遮罩：Foreground 一整块可点区域，挡住正文与别的窗口的指针事件；点外面 = 关 ----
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

    enum Act {
        Close,
        Add,
        Remove(String),
        Refresh,
        Jump(usize, usize, usize),
    }
    let mut acts: Vec<Act> = Vec::new();
    let mut hits = MentionsHits::default();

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
                    ui.set_style(crate::ui::prefs::themed_style(ctx));
                    ui.set_width(inner_w);
                    ui.set_max_height(max_h - PAD * 2.0);
                    // 读屏器：整张面板是一个有名字的 Dialog；输入框 / 按钮 / chips / 结果行各有名字与角色
                    a11y::region(ui, ui.max_rect(), egui::Id::new(DIALOG_ID), Role::Dialog, title_text(zh));
                    let start_y = ui.cursor().top();
                    let st = &mut app.mentions_ui;

                    // ---- 标题行：面板名 + 右上角 × ----
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(title_text(zh)).size(16.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (clicked, rect) = x_button(ui, if zh { "关闭人物与设定" } else { "Close People & places" });
                            hits.close = rect;
                            if clicked {
                                acts.push(Act::Close);
                            }
                        });
                    });
                    ui.add_space(3.0);
                    ui.label(egui::RichText::new(subtitle_text(zh)).size(12.0).color(theme::ink_dim()));

                    if !has_project {
                        ui.add_space(14.0);
                        let (head, hint) = no_project_copy(zh);
                        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                        ui.add_space(4.0);
                        return;
                    }

                    ui.add_space(12.0);

                    // ---- 输入墨池 + 墨印「添加」按钮 ----
                    let add_font = FontId::new(13.0, FontFamily::Proportional);
                    let add_lbl = add_label(zh);
                    let add_tw = ui
                        .painter()
                        .layout_no_wrap(add_lbl.to_string(), add_font.clone(), theme::paper())
                        .size()
                        .x;
                    let add_w = (add_tw + 36.0).max(68.0);
                    let gap = 8.0;
                    let pool_w = (inner_w - add_w - gap).max(120.0);
                    let (_, row_rect) = ui.allocate_space(Vec2::new(inner_w, BTN_H));
                    let pool_rect = Rect::from_min_size(row_rect.min, Vec2::new(pool_w, BTN_H));
                    let add_rect = Rect::from_min_size(egui::pos2(row_rect.right() - add_w, row_rect.top()), Vec2::new(add_w, BTN_H));
                    hits.input = pool_rect;
                    hits.add = add_rect;

                    let bad_input = st.feedback.as_ref().map(|f| f.marks_input()).unwrap_or(false);
                    let hovered_pool = ctx.input(|i| i.pointer.hover_pos()).map(|p| pool_rect.contains(p)).unwrap_or(false);
                    let pool_fill = if bad_input {
                        theme::alert_wash()
                    } else if st.enter_armed {
                        theme::accent_wash()
                    } else if hovered_pool {
                        theme::mix(theme::surface_2(), theme::ink(), 0.04)
                    } else {
                        theme::surface_2()
                    };
                    let was_armed = st.enter_armed;
                    let mut enter_committed = false;
                    let mut changed_input = false;
                    let mut input_has_focus = false;
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(pool_rect), |ui| {
                        egui::Frame::none()
                            .fill(pool_fill)
                            .rounding(egui::Rounding::same(theme::RADIUS_SMALL))
                            .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                            .show(ui, |ui| {
                                let edit = ui.add(
                                    egui::TextEdit::singleline(&mut st.input)
                                        .id(egui::Id::new(INPUT_ID))
                                        .frame(false)
                                        .margin(egui::Margin::symmetric(0.0, 0.0))
                                        .desired_width(f32::INFINITY)
                                        .font(FontId::new(13.0, FontFamily::Proportional))
                                        .hint_text(input_placeholder(zh)),
                                );
                                a11y::name_input(ctx, edit.id, input_a11y(zh));
                                if st.input_focus {
                                    edit.request_focus();
                                    st.input_focus = false;
                                }
                                input_has_focus = edit.has_focus();
                                enter_committed = edit.lost_focus() && ui.input(|i| i.key_pressed(EKey::Enter));
                                changed_input = edit.changed();
                            });
                    });
                    st.enter_armed = input_has_focus;
                    if changed_input && bad_input {
                        st.feedback = None;
                    }

                    let resp = a11y::interact(ui, add_rect, egui::Id::new("f27_mentions_add"), Sense::click(), Role::Button, add_lbl);
                    let focused = resp.has_focus();
                    let hovered = resp.hovered();
                    let down = resp.is_pointer_button_down_on();
                    if focused {
                        ui.painter().rect_filled(add_rect.expand(2.5), egui::Rounding::same(theme::RADIUS_SMALL + 2.0), theme::accent_wash());
                    }
                    let fill = if down {
                        theme::mix(theme::ink(), theme::paper(), 0.14)
                    } else if hovered {
                        theme::mix(theme::ink(), theme::paper(), 0.08)
                    } else {
                        theme::ink()
                    };
                    ui.painter().rect_filled(add_rect, egui::Rounding::same(theme::RADIUS_SMALL), fill);
                    ui.painter().text(add_rect.center(), Align2::CENTER_CENTER, add_lbl, add_font, theme::paper());
                    if hovered {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() || (focused && ((enter_now && !composing) || space_now)) {
                        acts.push(Act::Add);
                    }
                    // 输入框里回车 = 添加（输入法组合期间不提交）；用上一帧的焦点态认出「这一下回车属于输入框」
                    if !composing && (enter_committed || (enter_now && was_armed)) {
                        acts.push(Act::Add);
                    }

                    // ---- 词表 chips：surface_2 色块，悬停加深，焦点 accent_wash + 左缘 accent 条；整块可点 = 移除 ----
                    if !st.terms.is_empty() {
                        ui.add_space(10.0);
                        let chip_font = FontId::new(12.0, FontFamily::Proportional);
                        let pad_x = 10.0;
                        let xw = 16.0;
                        let mut placed: Vec<(f32, f32, f32)> = Vec::with_capacity(st.terms.len());
                        let mut cx = 0.0f32;
                        let mut cy = 0.0f32;
                        for term in st.terms.iter() {
                            let tw = ui.painter().layout_no_wrap(term.clone(), chip_font.clone(), theme::ink()).size().x;
                            let cw = (pad_x + tw + 6.0 + xw + pad_x).max(44.0);
                            if cx > 0.0 && cx + cw > inner_w {
                                cx = 0.0;
                                cy += CHIP_H + CHIP_GAP;
                            }
                            placed.push((cx, cy, cw));
                            cx += cw + CHIP_GAP;
                        }
                        let total_h = cy + CHIP_H;
                        let (_, area_rect) = ui.allocate_space(Vec2::new(inner_w, total_h));
                        for (i, (px, py, cw)) in placed.into_iter().enumerate() {
                            let term = st.terms[i].clone();
                            let rect = Rect::from_min_size(egui::pos2(area_rect.left() + px, area_rect.top() + py), Vec2::new(cw, CHIP_H));
                            hits.chips.push((term.clone(), rect));
                            let resp = a11y::interact(ui, rect, chip_id(&term), Sense::click(), Role::Button, remove_name(&term, zh));
                            let cfocus = resp.has_focus();
                            let chover = resp.hovered();
                            let cdown = resp.is_pointer_button_down_on();
                            let fill = if cfocus {
                                theme::accent_wash()
                            } else if cdown {
                                theme::mix(theme::surface_2(), theme::ink(), 0.12)
                            } else if chover {
                                theme::mix(theme::surface_2(), theme::ink(), 0.06)
                            } else {
                                theme::surface_2()
                            };
                            let p = ui.painter();
                            p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL + 2.0), fill);
                            if cfocus {
                                p.rect_filled(
                                    Rect::from_min_size(egui::pos2(rect.left() + 3.0, rect.top() + 6.0), Vec2::new(2.0, CHIP_H - 12.0)),
                                    egui::Rounding::same(1.0),
                                    theme::accent(),
                                );
                            }
                            let g = p.layout_no_wrap(term.clone(), chip_font.clone(), theme::ink());
                            let ty = rect.center().y - g.size().y * 0.5;
                            p.galley(egui::pos2(rect.left() + pad_x, ty), g, theme::ink());
                            let x_color = if chover || cfocus { theme::ink() } else { theme::ink_dim() };
                            p.text(
                                egui::pos2(rect.right() - pad_x + 2.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                "×",
                                FontId::new(14.0, FontFamily::Proportional),
                                x_color,
                            );
                            if chover {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() || (cfocus && ((enter_now && !composing) || space_now)) {
                                acts.push(Act::Remove(term));
                            }
                        }
                    }

                    // ---- 就地回执 / 报错（不自动消失，下一次动作替换） ----
                    if let Some(fb) = st.feedback.clone() {
                        ui.add_space(8.0);
                        let (fg, bg) = if fb.is_error() { (theme::alert(), theme::alert_wash()) } else { (theme::ink_dim(), theme::accent_wash()) };
                        note_block(ui, inner_w, &fb.text(zh), fg, bg, 12.0);
                    }
                    // ---- 读词表的警告：坏 JSON 按空表，可重建 ----
                    if !st.load_warnings.is_empty() {
                        ui.add_space(8.0);
                        let mut msg = st.load_warnings.iter().map(|w| w.describe(zh)).collect::<Vec<_>>().join("\n");
                        msg.push('\n');
                        msg.push_str(if zh { "添加或移除任意一个词会重建词表文件。" } else { "Adding or removing a term rebuilds the term list file." });
                        note_block(ui, inner_w, &msg, theme::alert(), theme::alert_wash(), 12.0);
                    }

                    // ---- 状态行（扫了几篇 / 用时 / 正在统计）+ 次按钮「刷新」 ----
                    ui.add_space(10.0);
                    let (_, srow) = ui.allocate_space(Vec2::new(inner_w, 28.0));
                    let refresh_lbl = refresh_label(zh);
                    let rf_font = FontId::new(12.0, FontFamily::Proportional);
                    let rtw = ui.painter().layout_no_wrap(refresh_lbl.to_string(), rf_font.clone(), theme::ink()).size().x;
                    let rw = (rtw + 24.0).max(56.0);
                    let refresh_rect = Rect::from_min_size(egui::pos2(srow.right() - rw, srow.top()), Vec2::new(rw, 28.0));
                    hits.refresh = refresh_rect;
                    let summary = if st.scanning && !st.loaded {
                        scanning_text(zh)
                    } else if !st.terms.is_empty() {
                        summary_text(st.docs_scanned, st.docs_skipped, st.elapsed_us, zh)
                    } else {
                        String::new()
                    };
                    if !summary.is_empty() {
                        let clip = Rect::from_min_max(srow.min, egui::pos2(refresh_rect.left() - 8.0, srow.bottom()));
                        ui.painter().with_clip_rect(clip).text(
                            egui::pos2(srow.left() + 2.0, srow.center().y),
                            Align2::LEFT_CENTER,
                            summary,
                            FontId::new(11.5, FontFamily::Proportional),
                            if st.scanning { theme::ink_dim() } else { theme::ink_faint() },
                        );
                    }
                    let rresp = a11y::interact(ui, refresh_rect, egui::Id::new("f27_mentions_refresh"), Sense::click(), Role::Button, refresh_a11y(zh));
                    let r_disabled = st.scanning;
                    let r_focus = rresp.has_focus();
                    let r_hover = rresp.hovered() && !r_disabled;
                    let r_down = rresp.is_pointer_button_down_on() && !r_disabled;
                    let r_fill = if r_disabled {
                        theme::surface_2()
                    } else if r_focus {
                        theme::accent_wash()
                    } else if r_down {
                        theme::mix(theme::surface_2(), theme::ink(), 0.12)
                    } else if r_hover {
                        theme::mix(theme::surface_2(), theme::ink(), 0.06)
                    } else {
                        theme::surface_2()
                    };
                    {
                        let p = ui.painter();
                        p.rect_filled(refresh_rect, egui::Rounding::same(theme::RADIUS_SMALL), r_fill);
                        if r_focus && !r_disabled {
                            p.rect_filled(
                                Rect::from_min_size(egui::pos2(refresh_rect.left() + 1.0, refresh_rect.top() + 7.0), Vec2::new(2.0, 14.0)),
                                egui::Rounding::same(1.0),
                                theme::accent(),
                            );
                        }
                        let text_color = if r_disabled {
                            theme::ink_faint()
                        } else if r_hover || r_focus {
                            theme::ink()
                        } else {
                            theme::ink_dim()
                        };
                        p.text(refresh_rect.center(), Align2::CENTER_CENTER, refresh_lbl, rf_font, text_color);
                    }
                    if r_hover {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if !r_disabled && (rresp.clicked() || (r_focus && ((enter_now && !composing) || space_now))) {
                        acts.push(Act::Refresh);
                    }

                    // ---- 被跳过的文档（最多列 3 条，其余指路命令行） ----
                    if !st.warnings.is_empty() {
                        ui.add_space(6.0);
                        let shown = st.warnings.len().min(3);
                        for (i, w) in st.warnings[..shown].iter().enumerate() {
                            if i > 0 {
                                ui.add_space(3.0);
                            }
                            note_block(ui, inner_w, &w.describe(zh), theme::alert(), theme::alert_wash(), 11.5);
                        }
                        if st.warnings.len() > shown {
                            ui.add_space(3.0);
                            let more = if zh {
                                format!("另有 {} 篇被跳过；命令行 mentions.find 的 warnings 列全了。", st.warnings.len() - shown)
                            } else {
                                format!("{} more docs were skipped; mentions.find lists them all.", st.warnings.len() - shown)
                            };
                            ui.label(egui::RichText::new(more).size(11.5).color(theme::ink_dim()));
                        }
                    }

                    // ---- 结果区：按词分组（只滚结果，标题与词表管理留在上面） ----
                    let used = (ui.cursor().top() - start_y).max(0.0);
                    let results_max = (max_h - PAD * 2.0 - used - 2.0).max(96.0);
                    egui::ScrollArea::vertical()
                        .id_salt(SCROLL_ID)
                        .auto_shrink([false, true])
                        .max_height(results_max)
                        .show(ui, |ui| {
                            let row_w = (ui.available_width() - 10.0).max(220.0);
                            ui.set_min_width(row_w);

                            if st.terms.is_empty() && st.loaded {
                                ui.add_space(14.0);
                                let (head, hint) = empty_terms_copy(zh);
                                ui.label(egui::RichText::new(head).size(14.5).color(theme::ink()));
                                ui.add_space(5.0);
                                ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                                ui.add_space(10.0);
                                return;
                            }
                            if !st.loaded {
                                ui.add_space(14.0);
                                let (head, hint) = scanning_copy(zh);
                                ui.label(egui::RichText::new(head).size(14.0).color(theme::ink()));
                                ui.add_space(5.0);
                                ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                                ui.add_space(10.0);
                                return;
                            }
                            if st.result.total() == 0 {
                                ui.add_space(14.0);
                                let (head, hint) = no_mentions_copy(zh);
                                ui.label(egui::RichText::new(head).size(14.5).color(theme::ink()));
                                ui.add_space(5.0);
                                ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                                ui.add_space(10.0);
                                return;
                            }

                            for (ti, tm) in st.result.terms.iter().enumerate() {
                                if ti > 0 {
                                    ui.add_space(16.0);
                                }
                                draw_term_header(ui, ti, tm, row_w, zh);
                                if tm.files.is_empty() {
                                    let (_, r) = ui.allocate_space(Vec2::new(row_w, 24.0));
                                    ui.painter().text(
                                        egui::pos2(r.left() + 4.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        no_hits_in_term(zh),
                                        FontId::new(12.0, FontFamily::Proportional),
                                        theme::ink_faint(),
                                    );
                                    continue;
                                }
                                for (fi, fm) in tm.files.iter().enumerate() {
                                    ui.add_space(6.0);
                                    // 文件行：标题 + 相对路径 + 次数；整行可点 → 跳到第一处命中
                                    let (_, rect) = ui.allocate_space(Vec2::new(row_w, FILE_ROW_H));
                                    let title_text: &str = if fm.title.is_empty() { fm.rel.as_str() } else { fm.title.as_str() };
                                    let resp = a11y::interact(
                                        ui,
                                        rect,
                                        egui::Id::new(("f27_file_row", ti, fi)),
                                        Sense::click(),
                                        Role::Button,
                                        file_row_name(&tm.term, title_text, &fm.rel, fm.count, zh),
                                    );
                                    let ffocus = resp.has_focus();
                                    let fhover = resp.hovered();
                                    let fdown = resp.is_pointer_button_down_on();
                                    paint_row_bg(ui, rect, ffocus, fhover, fdown);
                                    {
                                        let p = ui.painter();
                                        let tx = rect.left() + 10.0;
                                        let tg = p.layout_no_wrap(title_text.to_string(), FontId::new(13.0, FontFamily::Proportional), theme::ink());
                                        let ty = rect.center().y - tg.size().y * 0.5;
                                        let clip_title = Rect::from_min_max(egui::pos2(tx, rect.top()), egui::pos2(rect.right() - 70.0, rect.bottom()));
                                        p.with_clip_rect(clip_title).galley(egui::pos2(tx, ty), tg.clone(), theme::ink());
                                        if fm.title != fm.rel && !fm.rel.is_empty() {
                                            let rg = p.layout_no_wrap(fm.rel.clone(), FontId::new(11.0, FontFamily::Proportional), theme::ink_faint());
                                            let rx = tx + tg.size().x + 8.0;
                                            let clip_rel = Rect::from_min_max(egui::pos2(rx, rect.top()), egui::pos2(rect.right() - 64.0, rect.bottom()));
                                            p.with_clip_rect(clip_rel).galley(egui::pos2(rx, rect.center().y - rg.size().y * 0.5), rg, theme::ink_faint());
                                        }
                                        p.text(
                                            egui::pos2(rect.right() - 10.0, rect.center().y),
                                            Align2::RIGHT_CENTER,
                                            file_count_text(fm.count, zh),
                                            FontId::new(11.5, FontFamily::Proportional),
                                            if fhover || ffocus { theme::ink() } else { theme::ink_dim() },
                                        );
                                    }
                                    if fhover {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    hits.jumps.push(JumpHit { term_idx: ti, file_idx: fi, occ_idx: None, rect });
                                    if resp.clicked() || (ffocus && ((enter_now && !composing) || space_now)) {
                                        acts.push(Act::Jump(ti, fi, 0));
                                    }

                                    // 前几条命中：行:列（等宽弱字）+ 上下文（命中词 accent 字 + accent_wash 底）
                                    let mut shown = 0usize;
                                    for (oi, occ) in fm.occurrences.iter().enumerate() {
                                        if shown >= SHOWN_SNIPPETS {
                                            break;
                                        }
                                        let Some(sn) = occ.snippet.as_ref() else { continue };
                                        shown += 1;
                                        let (_, orect) = ui.allocate_space(Vec2::new(row_w, OCC_H));
                                        let oresp = a11y::interact(
                                            ui,
                                            orect,
                                            egui::Id::new(("f27_occ_row", ti, fi, oi)),
                                            Sense::click(),
                                            Role::Button,
                                            occ_row_name(&tm.term, title_text, occ.line, occ.col, zh),
                                        );
                                        let ofocus = oresp.has_focus();
                                        let ohover = oresp.hovered();
                                        let odown = oresp.is_pointer_button_down_on();
                                        paint_row_bg(ui, orect, ofocus, ohover, odown);
                                        {
                                            let p = ui.painter();
                                            let lx = orect.left() + 22.0;
                                            p.text(
                                                egui::pos2(lx, orect.center().y),
                                                Align2::LEFT_CENTER,
                                                format!("{}:{}", occ.line, occ.col),
                                                FontId::new(11.0, FontFamily::Monospace),
                                                if ohover || ofocus { theme::ink_dim() } else { theme::ink_faint() },
                                            );
                                            let sx = lx + 58.0;
                                            let sfont = FontId::new(12.0, FontFamily::Proportional);
                                            let hit_bg = if ofocus { theme::accent_sel() } else { theme::accent_wash() };
                                            let clip = Rect::from_min_max(egui::pos2(sx, orect.top()), egui::pos2(orect.right() - 4.0, orect.bottom()));
                                            let hit = sn.hit_start;
                                            let hlen = sn.hit_len;
                                            let before = sn.text.get(..hit).unwrap_or("");
                                            let mid = sn.text.get(hit..hit + hlen).unwrap_or("");
                                            let after = sn.text.get(hit + hlen..).unwrap_or("");
                                            if !mid.is_empty() && before.len() + mid.len() + after.len() == sn.text.len() {
                                                let gb = p.layout_no_wrap(before.to_string(), sfont.clone(), theme::ink_dim());
                                                let gm = p.layout_no_wrap(mid.to_string(), sfont.clone(), theme::accent());
                                                let ga = p.layout_no_wrap(after.to_string(), sfont.clone(), theme::ink_dim());
                                                let by = orect.center().y - gm.size().y * 0.5;
                                                let hit_x = sx + gb.size().x;
                                                let hit_w = gm.size().x;
                                                let p2 = p.with_clip_rect(clip);
                                                p2.rect_filled(
                                                    Rect::from_min_size(egui::pos2(hit_x - 2.0, orect.center().y - 10.0), Vec2::new(hit_w + 4.0, 20.0)),
                                                    egui::Rounding::same(3.0),
                                                    hit_bg,
                                                );
                                                p2.galley(egui::pos2(sx, by), gb.clone(), theme::ink_dim());
                                                p2.galley(egui::pos2(sx + gb.size().x, by), gm.clone(), theme::accent());
                                                p2.galley(egui::pos2(sx + gb.size().x + gm.size().x, by), ga.clone(), theme::ink_dim());
                                            } else {
                                                p.with_clip_rect(clip).text(
                                                    egui::pos2(sx, orect.center().y),
                                                    Align2::LEFT_CENTER,
                                                    sn.text.clone(),
                                                    sfont,
                                                    theme::ink_dim(),
                                                );
                                            }
                                        }
                                        if ohover {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        hits.jumps.push(JumpHit { term_idx: ti, file_idx: fi, occ_idx: Some(oi), rect: orect });
                                        if oresp.clicked() || (ofocus && ((enter_now && !composing) || space_now)) {
                                            acts.push(Act::Jump(ti, fi, oi));
                                        }
                                    }
                                    let rest = fm.count.saturating_sub(shown);
                                    if rest > 0 {
                                        let (_, rrect) = ui.allocate_space(Vec2::new(row_w, 22.0));
                                        let txt = if zh {
                                            format!("还有 {rest} 处，点文件名可跳到第一处")
                                        } else if rest == 1 {
                                            "1 more match. Click the file name to jump to the first one.".to_string()
                                        } else {
                                            format!("{rest} more matches. Click the file name to jump to the first one.")
                                        };
                                        let rx = rrect.left() + 22.0 + 58.0;
                                        let clip = Rect::from_min_max(egui::pos2(rx, rrect.top()), egui::pos2(rrect.right() - 4.0, rrect.bottom()));
                                        ui.painter().with_clip_rect(clip).text(
                                            egui::pos2(rx, rrect.center().y),
                                            Align2::LEFT_CENTER,
                                            txt,
                                            FontId::new(11.0, FontFamily::Proportional),
                                            theme::ink_faint(),
                                        );
                                    }
                                }
                            }
                        });
                });
        });

    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.mentions_ui.hits = hits;

    // 点遮罩（面板外）= 关；点在面板里的空白处不算
    let inside_panel = ctx.input(|i| i.pointer.interact_pos()).map(|q| panel_rect.contains(q)).unwrap_or(false);
    let mut close = scrim_clicked && !inside_panel;
    for act in acts {
        match act {
            Act::Close => close = true,
            Act::Add => {
                let raw = app.mentions_ui.input.clone();
                let _ = app.mentions_add_term(&raw);
                // 无论成功还是被拒（重复 / 空 / 非法），焦点都回输入框，方便接着改
                app.mentions_ui.input_focus = true;
            }
            Act::Remove(term) => {
                let _ = app.mentions_remove_term(&term);
            }
            Act::Refresh => {
                let _ = app.mentions_refresh();
            }
            Act::Jump(ti, fi, oi) => {
                let _ = app.mentions_jump(ti, fi, oi);
            }
        }
    }
    if close {
        app.mentions_close();
    }
}