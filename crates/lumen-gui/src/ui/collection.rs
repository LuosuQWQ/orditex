//! F-29：合集连续预览（只读）。
//!
//! 工程模式专属：把 Binder（manifest）里选中的几篇稿子按顺序连成一篇来读，用来通读和校读。
//! 这里**只读**——不写回任何文档、不改 manifest、不碰 `app.docs` 里的 buffer；正文全部来自
//! `Project::read_doc` 的只读解码结果，存在本面板自己的 `CollectionState` 里。
//!
//! 版式立意（frontend-design skill + docs/42）：lumen 是给中文写作者的安静稿纸。连续预览
//! 不另起一套界面，就像把几篇稿子合订成一份校样：上方是目录签（带勾选框的章名，可连点），
//! 下方是唯一的主角——连续的正文；每章开头只有一枚「辑封」：两道细线从版心两侧伸向中间，
//! 在正中留一枚空心的装订孔，下面居中压着章名与出处小字。全篇只有这一处花样，其余交给
//! 字号、行距与留白。正文是**原文视图**：直接显示 Markdown 源文（保留 `#`、`**` 等标记），
//! 只做按栏宽折行与段间空行，不做语法高亮或隐藏标记。
//!
//! 大工程按需加载：打开时只 stat 每篇的文件大小（`collect_docs`），正文按批读
//! （[`plan_batch`]：每批最多 [`BATCH_CHAPTERS`] 篇，首篇之后受 [`BATCH_BYTES`] 约束）。
//! 读到底部会继续载入；内容不够一屏时，末尾有「载入更多」按钮。`CollectionState.loaded`
//! 是「已选序列的前缀」，`bytes_loaded` 只统计当前真正留在内存里的正文字节。
//!
//! 状态挂在 `LumenApp` 上：`collection_open` + `collection: CollectionState`。无头用例可以
//! 直接读 `loaded` / `bytes_loaded` / `bodies` / `hits` 断言。

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use lumen_core::layout::{ManifestNode, NodeKind};
use lumen_store::{count_words, Project};

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;

// ============================================================ 常量

/// 面板宽上限（pt）：够放下一栏 680pt 的正文列与左右留白，又不至于铺满大屏。
pub const PANEL_W: f32 = 960.0;
const PANEL_ID: &str = "f29_collection_panel";
const SCRIM_ID: &str = "f29_collection_scrim";
const PICKER_ID: &str = "f29_collection_picker";
const READER_ID: &str = "f29_collection_reader";
const PAD: f32 = 16.0;
/// 竖滚动条浮在内容上：给选章区与正文区各留出来的宽度。
const SCROLL_RESERVE: f32 = 12.0;

/// 每批最多读几章。开卷先读两章：第一道章分隔立刻看得见，又不会把整本工程拖进内存。
pub const BATCH_CHAPTERS: usize = 2;
/// 一批正文的字节软上限：首篇总是读（再大也要能把当前这章读完），之后超出就留给下一批。
pub const BATCH_BYTES: usize = 64 * 1024;
/// 滚动到离底部这么近（pt）时，自动载入下一批。
const AUTOLOAD_MARGIN: f32 = 160.0;
/// 滚动偏移超过这个值才算「用户往下读了」——刚打开时即使内容不满一屏也不自动多读。
const AUTOLOAD_ARM: f32 = 8.0;

// ---- 字阶（docs/42：面板内统一比例字体；15 标题 / 12.5~13.5 主 / 12 辅 / 11.5 弱）----
const TITLE_PX: f32 = 15.0;
const SUB_PX: f32 = 12.0;
const SUMMARY_PX: f32 = 12.0;
const GROUP_PX: f32 = 11.5;
const CHIP_PX: f32 = 12.5;
const TAG_PX: f32 = 11.0;
const BTN_PX: f32 = 12.5;
const NOTE_PX: f32 = 12.5;
/// 章名：docs/42 标题字阶的 19 档（H3）。
const CHAP_TITLE_PX: f32 = 19.0;
const CHAP_CREDIT_PX: f32 = 11.5;
/// 正文阅读字号：和编辑区默认正文字号同一档（15pt），行距放宽到约 1.8 倍便于通读。
const BODY_PX: f32 = 15.0;
/// 单行正文排版后与下一行之间补的留白（加上比例字体约 20pt 的行高 ≈ 27pt 一行）。
const BODY_LINE_GAP: f32 = 7.0;
/// 原文里一个空行在阅读区里折算成的段间留白（连续空行折叠成一个）。
const PARA_GAP: f32 = 15.0;

// ---- 选章区（目录签）----
const CHIP_H: f32 = 28.0;
const CHIP_PAD_L: f32 = 9.0;
const CHIP_PAD_R: f32 = 10.0;
const CHK_W: f32 = 13.0;
const CHK_GAP: f32 = 7.0;
const CHIP_GAP_X: f32 = 6.0;
const CHIP_GAP_Y: f32 = 2.0;
const TAG_GAP: f32 = 5.0;
const GROUP_H: f32 = 24.0;
/// 正文列的宽度上限：宽屏时居中留白，像书页的版心（docs/42：上限约 720–760pt）。
const READING_MAX_W: f32 = 680.0;

// ---- 阅读区的「辑封」与页脚 ----
const READ_TOP_PAD: f32 = 4.0;
const READ_BOTTOM_PAD: f32 = 18.0;
/// 章与章之间的额外留白（加上正文末行的行后间隙约 34pt）。
const CHAPTER_GAP: f32 = 28.0;
const ORNAMENT_H: f32 = 8.0;
const ORNAMENT_R: f32 = 3.2;
/// 细线停在装订孔两侧的距离（圆心到线头）。
const ORNAMENT_HALF_GAP: f32 = 32.0;
const ORNAMENT_GAP: f32 = 12.0;
const TITLE_CREDIT_GAP: f32 = 5.0;
const HEADING_GAP: f32 = 12.0;
const PROBLEM_INDENT: f32 = 12.0;
const NOTE_SPACING: f32 = 8.0;
const FOOTER_GAP: f32 = 18.0;

// ---- 按钮 ----
const BTN_H: f32 = 30.0;
const BTN_PAD_X: f32 = 16.0;
const BTN_MIN_W: f32 = 96.0;
const TEXT_BTN_H: f32 = 24.0;
const TEXT_BTN_PAD_X: f32 = 8.0;
const TEXT_BTN_MIN_W: f32 = 40.0;

// ============================================================ 数据与纯函数

/// 工程里一篇可预览的文档（只含元信息；正文要等载入才有）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionDoc {
    /// 相对工程根的路径（`/` 分隔）。
    pub rel: String,
    /// 展示名：manifest 里的 title（空则退回文件名）。
    pub title: String,
    /// 所在文件夹的相对路径（根目录为空串）。
    pub folder: String,
    /// 顶层分组名（卷 / 顶层文件夹的标题）；根目录的稿子为 None。
    pub group: Option<String>,
    /// 建清单时磁盘上有没有这个文件。
    pub exists: bool,
    /// 文件字节数（stat 得到；缺失为 0）。用来给分批做预算，不读正文。
    pub bytes: u64,
    /// 字数：建清单时取 manifest 的记录；载入后换成实际正文的字数；不知道就是 None。
    pub words: Option<usize>,
}

/// 载入失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChapterError {
    /// 文件不在磁盘上（被移动 / 改名 / 删除）。
    Missing,
    /// 文件在，但读不出来（被占用、权限、解码……），附底层原因（中文界面展示用）。
    Read(String),
}

/// 已读进内存的一章正文（或它的失败原因）。
#[derive(Debug, Clone)]
pub struct LoadedChapter {
    /// 在 `CollectionState.docs` 里的下标。
    pub idx: usize,
    /// 解码后的原文（保留 Markdown 标记）；读失败时为空串。
    pub text: String,
    /// `text.len()`（UTF-8 字节）；读失败为 0。
    pub bytes: usize,
    /// 实际字数（`lumen_store::count_words`）；读失败为 0。
    pub words: usize,
    pub error: Option<ChapterError>,
}

/// 选章区的统计：已选几篇、已知总字数、还有几篇的字数要等载入时才知道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SelectionSummary {
    pub count: usize,
    pub words: usize,
    pub pending: usize,
}

/// 汇总当前选择（字数取每篇的 `words`；未知的计入 `pending`）。
pub fn selection_summary(docs: &[CollectionDoc], selected: &BTreeSet<usize>) -> SelectionSummary {
    let mut s = SelectionSummary::default();
    for &idx in selected {
        let Some(d) = docs.get(idx) else { continue };
        s.count += 1;
        match d.words {
            Some(w) => s.words = s.words.saturating_add(w),
            None => s.pending += 1,
        }
    }
    s
}

/// 千分位：`1234567` → `1,234,567`。
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// 统计行文案。全部字数都已知时说「共 M 字」；还有章节没载入（字数未知）时老实说「已统计」。
/// 字数取的是工程清单里的记录，载入每一章时会按实际正文校正，所以这里不是估算。
pub fn format_summary(s: &SelectionSummary, zh: bool) -> String {
    let words = thousands(s.words);
    if zh {
        if s.pending == 0 {
            format!("已选 {} 篇 · 共 {words} 字", s.count)
        } else {
            format!("已选 {} 篇 · 已统计 {words} 字", s.count)
        }
    } else if s.pending == 0 {
        format!("{} selected · {words} words", s.count)
    } else {
        format!("{} selected · {words} words so far", s.count)
    }
}

/// 章分隔的出处小字：`第一卷 / 第一章.md`（根目录的稿子只有文件名）。
pub fn credit_of(doc: &CollectionDoc) -> String {
    let file = doc.rel.rsplit('/').next().unwrap_or(&doc.rel);
    if doc.folder.is_empty() {
        file.to_string()
    } else {
        format!("{} / {}", doc.folder, file)
    }
}

/// 选章区里的缺失标记。
pub fn missing_tag(zh: bool) -> &'static str {
    if zh {
        "缺失"
    } else {
        "missing"
    }
}

/// 读不出来的那一章在正文位置显示的人话（原因 + 下一步）。
pub fn problem_text(err: &ChapterError, rel: &str, zh: bool) -> String {
    match err {
        ChapterError::Missing => {
            if zh {
                format!("找不到这一章的文件：{rel}。它可能被移动、改名或删除了；取消勾选可以跳过，或回到侧栏核对。")
            } else {
                format!("The file for this chapter is missing: {rel}. It may have been moved, renamed or deleted. Untick it to skip it, or check the sidebar.")
            }
        }
        ChapterError::Read(detail) => {
            if zh {
                format!("这一章读不出来：{detail}。它可能正被其他程序占用；取消勾选可以跳过，或稍后重试。")
            } else {
                format!("This chapter could not be read: {rel}. Another program may be using the file. Untick it to skip it, or try again later.")
            }
        }
    }
}

/// 空章节的提示句。
pub fn empty_chapter_text(zh: bool) -> &'static str {
    if zh {
        "这一章还是空的。"
    } else {
        "This chapter is empty."
    }
}

/// 末尾「载入更多」按钮的文案。
pub fn load_more_label(remaining: usize, zh: bool) -> String {
    if zh {
        format!("载入更多（还剩 {remaining} 篇）")
    } else if remaining == 1 {
        "Load more (1 left)".to_string()
    } else {
        format!("Load more ({remaining} left)")
    }
}

/// 全部载入后在页脚说的那句「读完了」。
pub fn end_note_text(n: usize, zh: bool) -> String {
    if zh {
        format!("已到合集末尾，共 {n} 篇。")
    } else if n == 1 {
        "End of the collection. 1 chapter in all.".to_string()
    } else {
        format!("End of the collection. {n} chapters in all.")
    }
}

/// 原文的一行（折叠空行之后）：正文行或段间空行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line(String),
    Gap,
}

/// 把一章原文切成阅读行：去掉行尾 `\r`；只含空白的行算空行，连续的折叠成一个 [`Row::Gap`]，
/// 开头与末尾的空行不要（留白交给排版）。非空行**原样保留**（含 Markdown 标记与缩进）。
pub fn chapter_rows(text: &str) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut pending_gap = false;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            if !out.is_empty() {
                pending_gap = true;
            }
            continue;
        }
        if pending_gap {
            out.push(Row::Gap);
            pending_gap = false;
        }
        out.push(Row::Line(line.to_string()));
    }
    out
}

/// 连续阅读流里的一项：章分隔 / 正文行 / 段间空行 / 读不出来的说明 / 空章提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewItem {
    /// 一章的开头（「辑封」）：标题 + 出处小字。
    Heading { idx: usize, title: String, credit: String, missing: bool },
    /// 原文一行。
    Line(String),
    /// 段间空行。
    Gap,
    /// 这一章读不出来（已是当前语言的人话）。
    Problem(String),
    /// 这一章是空的。
    Empty,
}

/// 把「已载入的章」按选中顺序拼成一条连续的阅读流：每章前面先放一个章分隔。
/// 还没载入的章（不在 `loaded` 里）不出现——渲染层因此永远只画已经读进内存的东西。
/// 纯函数：不读盘、不碰 app，单测直接钉顺序与分隔文案。
pub fn merged_preview(
    docs: &[CollectionDoc],
    selected: &BTreeSet<usize>,
    loaded: &[usize],
    bodies: &BTreeMap<usize, LoadedChapter>,
    zh: bool,
) -> Vec<PreviewItem> {
    let mut out = Vec::new();
    for &idx in selected.iter() {
        if !loaded.contains(&idx) {
            continue;
        }
        let Some(doc) = docs.get(idx) else { continue };
        out.push(PreviewItem::Heading {
            idx,
            title: doc.title.clone(),
            credit: credit_of(doc),
            missing: !doc.exists,
        });
        let Some(ch) = bodies.get(&idx) else { continue };
        if let Some(err) = &ch.error {
            out.push(PreviewItem::Problem(problem_text(err, &doc.rel, zh)));
            continue;
        }
        let rows = chapter_rows(&ch.text);
        if rows.is_empty() {
            out.push(PreviewItem::Empty);
            continue;
        }
        for r in rows {
            out.push(match r {
                Row::Gap => PreviewItem::Gap,
                Row::Line(s) => PreviewItem::Line(s),
            });
        }
    }
    out
}

/// 这一批该读哪几章：从已载入的下一章开始，最多 [`BATCH_CHAPTERS`] 篇；
/// 首篇总是读（哪怕它自己就超过预算），之后累计文件大小超过 [`BATCH_BYTES`] 就停。
/// 缺失的文件大小按 0 计（读了才知道失败，不占预算）。纯函数，便于单测。
pub fn plan_batch(docs: &[CollectionDoc], selected: &BTreeSet<usize>, loaded_count: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for &idx in selected.iter().skip(loaded_count) {
        if out.len() >= BATCH_CHAPTERS {
            break;
        }
        let Some(doc) = docs.get(idx) else { continue };
        let size = doc.bytes as usize;
        if !out.is_empty() && bytes.saturating_add(size) > BATCH_BYTES {
            break;
        }
        out.push(idx);
        bytes = bytes.saturating_add(size);
    }
    out
}

/// 按 manifest（Binder）顺序列出可预览的文档：深度优先、不排序。
/// 归档区里的、标了 `archived` 的、外部资源都不进；缺失文件保留并标出来（仍可勾选/跳过）。
/// 只 `stat` 文件大小，不读正文。
pub fn collect_docs(project: &Project) -> Vec<CollectionDoc> {
    fn group_title(project: &Project, first: &str) -> String {
        project
            .manifest()
            .roots
            .iter()
            .find(|r| r.path == first)
            .map(|r| r.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| first.to_string())
    }
    fn walk(project: &Project, nodes: &[ManifestNode], out: &mut Vec<CollectionDoc>) {
        for n in nodes {
            if n.meta.archived || project.is_archived(&n.path) {
                continue;
            }
            match n.kind {
                NodeKind::Doc => {
                    let folder = match n.path.rsplit_once('/') {
                        Some((d, _)) => d.to_string(),
                        None => String::new(),
                    };
                    let group = folder
                        .split('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(|first| group_title(project, first));
                    let stat = project
                        .doc_path(&n.path)
                        .ok()
                        .and_then(|p| std::fs::metadata(p).ok())
                        .filter(|m| m.is_file())
                        .map(|m| m.len());
                    let title = if n.title.is_empty() {
                        lumen_store::project::title_of(&n.path)
                    } else {
                        n.title.clone()
                    };
                    out.push(CollectionDoc {
                        rel: n.path.clone(),
                        title,
                        folder,
                        group,
                        exists: stat.is_some(),
                        bytes: stat.unwrap_or(0),
                        words: if n.meta.words > 0 { Some(n.meta.words as usize) } else { None },
                    });
                }
                NodeKind::Folder => walk(project, &n.children, out),
                NodeKind::External => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(project, &project.manifest().roots, &mut out);
    out
}

/// 清单指纹：工程根 + 每个节点的 种类/路径/标题/归档标记。结构没变就不重建清单、不重 stat。
fn docs_signature(project: &Project) -> u64 {
    fn walk(nodes: &[ManifestNode], h: &mut impl Hasher) {
        for n in nodes {
            let kind: u8 = match n.kind {
                NodeKind::Doc => 0,
                NodeKind::Folder => 1,
                NodeKind::External => 2,
            };
            kind.hash(h);
            n.path.hash(h);
            n.title.hash(h);
            n.meta.archived.hash(h);
            n.children.len().hash(h);
            walk(&n.children, h);
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    project.root().hash(&mut h);
    walk(&project.manifest().roots, &mut h);
    h.finish()
}

fn load_chapter(project: &Project, doc: &mut CollectionDoc, idx: usize) -> LoadedChapter {
    match project.read_doc(&doc.rel) {
        Ok(dt) => {
            let text = dt.text;
            let bytes = text.len();
            let words = count_words(&text) as usize;
            doc.words = Some(words);
            doc.exists = true;
            doc.bytes = bytes as u64;
            LoadedChapter { idx, text, bytes, words, error: None }
        }
        Err(e) => {
            let still_there = project.doc_path(&doc.rel).map(|p| p.is_file()).unwrap_or(false);
            doc.exists = still_there;
            if !still_there {
                doc.bytes = 0;
            }
            let err = if still_there { ChapterError::Read(e.to_string()) } else { ChapterError::Missing };
            LoadedChapter { idx, text: String::new(), bytes: 0, words: 0, error: Some(err) }
        }
    }
}

// ============================================================ 状态

/// 面板这一帧画出来的热区（用例 / 截图脚本按它点）。
#[derive(Debug, Clone)]
pub struct CollectionHits {
    pub panel: Rect,
    pub close: Rect,
    pub select_all: Rect,
    pub clear_all: Rect,
    /// 选章区的目录签：(docs 下标, 矩形)，顺序同清单顺序。
    pub chips: Vec<(usize, Rect)>,
    /// 正文滚动区的屏幕矩形（滚轮/点选测试用）；空选择时为 [`Rect::NOTHING`]。
    pub reader: Rect,
    /// 末尾「载入更多」按钮；全都载入了（或没选中）时为 None。
    pub load_more: Option<Rect>,
}

impl Default for CollectionHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            select_all: Rect::NOTHING,
            clear_all: Rect::NOTHING,
            chips: Vec::new(),
            reader: Rect::NOTHING,
            load_more: None,
        }
    }
}

impl CollectionHits {
    pub fn chip_of(&self, idx: usize) -> Option<Rect> {
        self.chips.iter().find(|(i, _)| *i == idx).map(|(_, r)| *r)
    }
}

/// 合集连续预览的全部状态。挂在 `LumenApp::collection` 上，由 `ui/collection.rs` 读写。
#[derive(Debug, Default)]
pub struct CollectionState {
    /// 清单是按哪个工程根建的（None = 还没同步过 / 没有工程）。
    pub root: Option<PathBuf>,
    /// 清单指纹（见 `docs_signature`）。
    pub sig: Option<u64>,
    /// 可预览的文档，manifest（Binder）顺序，不含归档。
    pub docs: Vec<CollectionDoc>,
    /// 已选章的下标（指向 `docs`）；BTreeSet 的升序就是阅读顺序。
    pub selected: BTreeSet<usize>,
    /// 用户亲手改过选择没有。没改过 → 每次打开默认全选；改过 → 按 `chosen` 恢复。
    pub touched: bool,
    /// 用户的选择（按相对路径记），收起面板再打开时恢复用。
    pub chosen: BTreeSet<String>,
    /// 已载入正文的章下标，**已选序列的前缀**，按载入先后升序。
    pub loaded: Vec<usize>,
    /// 当前留在内存里的正文字节总数（UTF-8 字节；读失败的章计 0）。
    pub bytes_loaded: usize,
    /// 已载入的正文：docs 下标 → 章。
    pub bodies: BTreeMap<usize, LoadedChapter>,
    /// 下一帧把正文滚动区拉回顶部（刚打开 / 选择变了）。
    pub reset_scroll: bool,
    /// 上一帧面板是否开着（识别外部直接置 `collection_open = true` 的打开动作）。
    pub was_open: bool,
    /// 本帧的热区。
    pub hits: CollectionHits,
}

impl CollectionState {
    /// 选中的文档下标，升序 = 阅读顺序。
    pub fn order(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    /// 点一下某个目录签：选中 ↔ 取消。越界返回 false。只动 `selected`，不碰正文缓存。
    pub fn toggle_index(&mut self, idx: usize) -> bool {
        if idx >= self.docs.len() {
            return false;
        }
        if !self.selected.remove(&idx) {
            self.selected.insert(idx);
        }
        true
    }

    /// 全选（全部 `docs`）。
    pub fn select_all(&mut self) {
        self.selected = (0..self.docs.len()).collect();
    }

    /// 清空选择。
    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// 当前选择的统计（篇数 / 字数 / 待载入时统计的篇数）。
    pub fn summary(&self) -> SelectionSummary {
        selection_summary(&self.docs, &self.selected)
    }

    /// 还有选中的章没载入吗？
    pub fn has_more(&self) -> bool {
        self.loaded.len() < self.selected.len()
    }

    /// 把当前选择按相对路径记下来（`touched` 由调用方置真）。
    pub fn remember_selection(&mut self) {
        self.chosen = self
            .selected
            .iter()
            .filter_map(|&i| self.docs.get(i))
            .map(|d| d.rel.clone())
            .collect();
    }

    /// 清空已载入的正文与计数：下一次渲染从第一段重新读，并滚回顶部。
    pub fn reset_reading(&mut self) {
        self.loaded.clear();
        self.bodies.clear();
        self.bytes_loaded = 0;
        self.reset_scroll = true;
    }

    /// 收起面板时调用：忘掉正文（不占内存），保留清单、选择记忆与 `touched`。
    pub fn forget_loaded(&mut self) {
        self.loaded.clear();
        self.bodies.clear();
        self.bytes_loaded = 0;
        self.reset_scroll = false;
        self.hits = CollectionHits::default();
    }
}

// ============================================================ LumenApp 上的入口与动作

impl LumenApp {
    /// 打开合集连续预览并立刻载入第一批正文（菜单 / 命令面板 / 快捷键 / 用例都走这里）。
    pub fn collection_open_panel(&mut self) {
        self.collection_open = true;
        self.collection.was_open = true;
        self.collection_sync(true);
        self.collection_load_more();
    }

    /// 收起面板并忘掉已载入的正文（选择记忆保留，下次打开按它恢复）。
    pub fn collection_close(&mut self) {
        self.collection_open = false;
        self.collection.was_open = false;
        self.collection.forget_loaded();
    }

    /// 开 ↔ 关（Ctrl+Shift+P）。
    pub fn collection_toggle(&mut self) {
        if self.collection_open {
            self.collection_close();
        } else {
            self.collection_open_panel();
        }
    }

    /// 工程或 manifest 结构变了就重建清单。只 `stat` 文件大小，**不读正文**。
    /// 每帧调也便宜：指纹没变时只做一次哈希比较。
    pub fn collection_sync(&mut self, force: bool) {
        let Some(project) = self.project.as_ref() else {
            if self.collection.root.is_some() || self.collection.sig.is_some() || !self.collection.docs.is_empty() {
                let touched = self.collection.touched;
                let chosen = std::mem::take(&mut self.collection.chosen);
                self.collection = CollectionState { touched, chosen, ..CollectionState::default() };
            }
            return;
        };
        let sig = docs_signature(project);
        let same_root = self.collection.root.as_deref() == Some(project.root());
        if !force && same_root && self.collection.sig == Some(sig) {
            return;
        }
        let docs = collect_docs(project);
        let root = project.root().to_path_buf();
        let st = &mut self.collection;
        if !same_root {
            st.touched = false;
            st.chosen.clear();
        }
        st.root = Some(root);
        st.sig = Some(sig);
        st.docs = docs;
        if st.touched {
            let chosen = std::mem::take(&mut st.chosen);
            st.selected = st
                .docs
                .iter()
                .enumerate()
                .filter(|(_, d)| chosen.contains(&d.rel))
                .map(|(i, _)| i)
                .collect();
            st.chosen = chosen;
        } else {
            st.selected = (0..st.docs.len()).collect();
        }
        st.reset_reading();
    }

    /// 点一下某个目录签：选中 ↔ 取消。选择一变就从头重新载入（只读地读盘，不写任何东西）。
    /// 下标越界返回 false。返回 true 时已把第一批正文载入。
    pub fn collection_toggle_doc(&mut self, idx: usize) -> bool {
        self.collection_sync(false);
        if !self.collection.toggle_index(idx) {
            return false;
        }
        self.collection.touched = true;
        self.collection.remember_selection();
        self.collection.reset_reading();
        self.collection_load_more();
        true
    }

    /// 全选。已经全选时什么都不做（不打断正在读的位置），返回 false。
    pub fn collection_select_all(&mut self) -> bool {
        self.collection_sync(false);
        let all: BTreeSet<usize> = (0..self.collection.docs.len()).collect();
        if self.collection.selected == all {
            return false;
        }
        self.collection.touched = true;
        self.collection.select_all();
        self.collection.remember_selection();
        self.collection.reset_reading();
        self.collection_load_more();
        true
    }

    /// 清空选择。本来就是空的时候什么都不做，返回 false。
    pub fn collection_clear_selection(&mut self) -> bool {
        self.collection_sync(false);
        if self.collection.selected.is_empty() {
            return false;
        }
        self.collection.touched = true;
        self.collection.clear_selection();
        self.collection.remember_selection();
        self.collection.reset_reading();
        true
    }

    /// 按需载入下一批：最多 [`BATCH_CHAPTERS`] 篇，首篇之后受 [`BATCH_BYTES`] 约束。
    /// 返回这次新载入的章数（0 = 没有更多 / 没有工程）。只读：只调 `Project::read_doc`。
    pub fn collection_load_more(&mut self) -> usize {
        let Some(project) = self.project.as_ref() else {
            return 0;
        };
        let st = &mut self.collection;
        let batch = plan_batch(&st.docs, &st.selected, st.loaded.len());
        if batch.is_empty() {
            return 0;
        }
        let mut added = 0usize;
        for idx in batch {
            let Some(doc) = st.docs.get_mut(idx) else { continue };
            let ch = load_chapter(project, doc, idx);
            st.bytes_loaded = st.bytes_loaded.saturating_add(ch.bytes);
            st.loaded.push(idx);
            st.bodies.insert(idx, ch);
            added += 1;
        }
        added
    }
}

// ============================================================ 文案（中英两套，纯函数）

pub fn title_text(zh: bool) -> &'static str {
    if zh {
        "连续预览"
    } else {
        "Continuous preview"
    }
}

pub fn subtitle_text(zh: bool) -> &'static str {
    if zh {
        "把勾选的章节按 Binder 顺序连成一篇，用来通读和校读。只读预览，不会改动稿子。"
    } else {
        "Strings the chapters you tick into one continuous read in Binder order, for reading through and proofreading. Read-only: your drafts stay untouched."
    }
}

/// 没有工程时：(主句, 下一步)。
pub fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "连续预览只在工程里可用",
            "先打开或新建一个工程，再回来勾选要连读的章节。单个文件可以直接在编辑区阅读。",
        )
    } else {
        (
            "Continuous preview works inside a project",
            "Open or create a project first, then come back and tick the chapters you want to read together. Single files can be read in the editor directly.",
        )
    }
}

/// 工程里一篇可预览的文档都没有时：(主句, 下一步)。
pub fn empty_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "这个工程里还没有可预览的章节",
            "先在侧栏新建或导入一份文档，再打开连续预览。归档的文档不会出现在这里。",
        )
    } else {
        (
            "No chapters to preview in this project yet",
            "Create or import a document in the sidebar first, then open continuous preview again. Archived documents are left out.",
        )
    }
}

/// 没选中任何章时的空态：(主句, 下一步)。
pub fn empty_selection_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "还没有选中要读的章节",
            "在上方勾选想读的章节，或点「全选」。它们会按 Binder 的顺序连成一篇。",
        )
    } else {
        (
            "No chapters selected",
            "Tick the chapters you want to read above, or choose Select all. They will be laid out here in Binder order.",
        )
    }
}

fn close_a11y(zh: bool) -> &'static str {
    if zh {
        "关闭连续预览"
    } else {
        "Close continuous preview"
    }
}

/// 读屏里整段正文区域的名字。
pub fn reader_region_name(zh: bool) -> &'static str {
    if zh {
        "合集正文（只读）"
    } else {
        "Collection text (read-only)"
    }
}

// ============================================================ 绘制：小部件

/// 右上角 ×（和回收站/关于同一手法：自绘，悬停变亮 + 很轻的 hover 底 + 手形光标）。
fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, name, a11y::clickable);
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "×",
        FontId::new(17.0, FontFamily::Proportional),
        if hovered { theme::ink() } else { theme::ink_faint() },
    );
    (resp.clicked(), rect)
}

/// 文字按钮（全选 / 清空）：平时是墨字，悬停变实并在字下添一道短横线；禁用时退到 ink_faint。
/// 命中高度 24、左右各留 8 的余量，手形光标、焦点环、a11y 名字齐全。
fn text_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> (bool, Rect) {
    let font = FontId::new(BTN_PX, FontFamily::Proportional);
    let measured = ui.painter().layout_no_wrap(label.to_string(), font.clone(), Color32::PLACEHOLDER);
    let w = (measured.size().x + TEXT_BTN_PAD_X * 2.0).max(TEXT_BTN_MIN_W);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, TEXT_BTN_H), Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, label, |b| {
        a11y::clickable(b);
        if !enabled {
            b.set_disabled();
        }
    });
    let hovered = enabled && resp.hovered();
    let pressed = hovered && resp.is_pointer_button_down_on();
    let color = if !enabled {
        theme::ink_faint()
    } else if hovered || pressed {
        theme::ink()
    } else {
        theme::ink_dim()
    };
    let p = ui.painter();
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    if pressed {
        p.rect_filled(rect, rounding, theme::accent_sel());
    }
    if resp.has_focus() {
        p.rect_stroke(rect.expand(1.0_f32), rounding, Stroke::new(1.0_f32, theme::accent()));
    }
    let g = p.layout_no_wrap(label.to_string(), font, color);
    let pos = Pos2::new(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5);
    p.galley(pos, g.clone(), color);
    if hovered {
        let ly = pos.y + g.size().y + 1.0;
        p.rect_filled(
            Rect::from_min_size(Pos2::new(pos.x, ly), Vec2::new(g.size().x, 1.5)),
            egui::Rounding::same(0.75),
            theme::accent(),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (enabled && resp.clicked(), rect)
}

/// 正文末尾的「载入更多」：和版本历史的次要按钮同一套壳（surface_2 底 + ink 字；
/// 悬停换成 surface 底 + 细描边，按下 accent_sel）。四态 + 焦点环 + a11y 名字。
fn load_button(ui: &mut egui::Ui, rect: Rect, label: &str) -> bool {
    let font = FontId::new(BTN_PX, FontFamily::Proportional);
    let resp = a11y::interact(ui, rect, egui::Id::new("f29_collection_load_more"), Sense::click(), Role::Button, label);
    let hovered = resp.hovered();
    let pressed = hovered && resp.is_pointer_button_down_on();
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    let (fill, stroke, color) = if pressed {
        (theme::accent_sel(), Stroke::new(1.0_f32, theme::accent_sel()), theme::ink())
    } else if hovered {
        (theme::surface(), Stroke::new(1.0_f32, theme::line_soft()), theme::ink())
    } else {
        (theme::surface_2(), Stroke::new(1.0_f32, theme::surface_2()), theme::ink())
    };
    let p = ui.painter();
    p.rect(rect, rounding, fill, stroke);
    if resp.has_focus() {
        p.rect_stroke(rect.expand(1.0_f32), rounding, Stroke::new(1.0_f32, theme::accent()));
    }
    let galley = p.layout_no_wrap(label.to_string(), font, color);
    p.galley(rect.center() - galley.size() * 0.5, galley, color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

// ============================================================ 绘制：选章区（目录签）

#[derive(Default)]
struct PanelActs {
    close: bool,
    toggle: Option<usize>,
    select_all: bool,
    clear_all: bool,
    load_more: bool,
    auto_load: bool,
}

fn draw_picker(
    ui: &mut egui::Ui,
    docs: &[CollectionDoc],
    selected: &BTreeSet<usize>,
    zh: bool,
    width: f32,
    hits: &mut CollectionHits,
    acts: &mut PanelActs,
) {
    if docs.is_empty() {
        return;
    }
    let chip_font = FontId::new(CHIP_PX, FontFamily::Proportional);
    let tag_font = FontId::new(TAG_PX, FontFamily::Proportional);
    let group_font = FontId::new(GROUP_PX, FontFamily::Proportional);
    let tag = missing_tag(zh);
    let missing_a11y = if zh { "文件缺失" } else { "file missing" };

    struct Chip {
        idx: usize,
        x: f32,
        y: f32,
        w: f32,
        title_w: f32,
    }
    let mut chips: Vec<Chip> = Vec::new();
    let mut headings: Vec<(String, f32)> = Vec::new();
    let mut x = 0.0_f32;
    let mut y = 0.0_f32;
    // None = 还没开始；Some(None) = 根目录的一串；Some(Some(卷)) = 某一卷。
    let mut shown: Option<Option<&str>> = None;
    for (idx, doc) in docs.iter().enumerate() {
        let group = doc.group.as_deref();
        if shown != Some(group) {
            match group {
                Some(g) => {
                    if x > 0.0 {
                        x = 0.0;
                        y += CHIP_H + CHIP_GAP_Y;
                    }
                    headings.push((g.to_string(), y));
                    y += GROUP_H;
                }
                None => {
                    // 根目录的稿子排在卷之后：另起一行并多留一点空，别再挂在上一卷名下。
                    if let Some(Some(_)) = shown {
                        if x > 0.0 {
                            x = 0.0;
                            y += CHIP_H + CHIP_GAP_Y;
                        }
                        y += 6.0;
                    }
                }
            }
            shown = Some(group);
        }
        let title_w = ui.painter().layout_no_wrap(doc.title.clone(), chip_font.clone(), theme::ink_dim()).size().x;
        let tag_w = if doc.exists {
            0.0
        } else {
            ui.painter().layout_no_wrap(tag.to_string(), tag_font.clone(), theme::danger()).size().x + TAG_GAP
        };
        let w = CHIP_PAD_L + CHK_W + CHK_GAP + title_w + tag_w + CHIP_PAD_R;
        if x > 0.0 && x + w > width {
            x = 0.0;
            y += CHIP_H + CHIP_GAP_Y;
        }
        chips.push(Chip { idx, x, y, w, title_w });
        x += w + CHIP_GAP_X;
    }
    let total_h = if chips.is_empty() { 0.0 } else { y + CHIP_H };
    ui.set_min_width(width);
    let (block, _) = ui.allocate_exact_size(Vec2::new(width, total_h.max(1.0)), Sense::hover());
    let origin = block.min;
    let p = ui.painter().clone();

    for (g, hy) in &headings {
        p.text(
            Pos2::new(origin.x + 2.0, origin.y + *hy + GROUP_H * 0.5),
            Align2::LEFT_CENTER,
            g.clone(),
            group_font.clone(),
            theme::ink_faint(),
        );
    }

    for chip in &chips {
        let doc = &docs[chip.idx];
        let sel = selected.contains(&chip.idx);
        let rect = Rect::from_min_size(origin + Vec2::new(chip.x, chip.y), Vec2::new(chip.w, CHIP_H));
        let id = ui.id().with(("f29_chip", chip.idx));
        let name = if doc.exists { doc.title.clone() } else { format!("{} ({})", doc.title, tag) };
        let resp = a11y::interact_with(ui, rect, id, Sense::click(), Role::CheckBox, name, |b| {
            b.set_toggled(if sel { Toggled::True } else { Toggled::False });
            b.set_selected(sel);
            if !doc.exists {
                b.set_description(missing_a11y);
            }
        });
        hits.chips.push((chip.idx, rect));
        let hovered = resp.hovered();
        let pressed = resp.is_pointer_button_down_on();
        let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
        // 选中态不只靠底色：实心墨块里的勾 + accent_sel 底 + 读屏的 toggled/selected。
        if sel {
            let fill = if pressed { theme::mix(theme::accent_sel(), theme::ink(), 0.08) } else { theme::accent_sel() };
            p.rect_filled(rect, rounding, fill);
        } else if pressed {
            p.rect_filled(rect, rounding, theme::accent_sel());
        } else if hovered {
            p.rect_filled(rect, rounding, theme::hover());
        }
        if resp.has_focus() {
            p.rect_stroke(rect.expand(1.0_f32), rounding, Stroke::new(1.0_f32, theme::accent()));
        }
        let chk = Rect::from_min_size(
            Pos2::new(rect.left() + CHIP_PAD_L, rect.center().y - CHK_W * 0.5),
            Vec2::splat(CHK_W),
        );
        if sel {
            p.rect_filled(chk, egui::Rounding::same(2.5), theme::ink());
            let tick = Stroke::new(1.6_f32, theme::surface());
            let a = Pos2::new(chk.left() + CHK_W * 0.22, chk.top() + CHK_W * 0.52);
            let b = Pos2::new(chk.left() + CHK_W * 0.43, chk.top() + CHK_W * 0.73);
            let c = Pos2::new(chk.left() + CHK_W * 0.79, chk.top() + CHK_W * 0.28);
            p.line_segment([a, b], tick);
            p.line_segment([b, c], tick);
        } else {
            p.rect(
                chk,
                egui::Rounding::same(2.5),
                Color32::TRANSPARENT,
                Stroke::new(1.2_f32, if hovered { theme::ink() } else { theme::ink_faint() }),
            );
        }
        let title_color = if sel || hovered { theme::ink() } else { theme::ink_dim() };
        let tg = p.layout_no_wrap(doc.title.clone(), chip_font.clone(), title_color);
        let tx = chk.right() + CHK_GAP;
        p.galley(Pos2::new(tx, rect.center().y - tg.size().y * 0.5), tg, title_color);
        if !doc.exists {
            let tag_g = p.layout_no_wrap(tag.to_string(), tag_font.clone(), theme::danger());
            p.galley(
                Pos2::new(tx + chip.title_w + TAG_GAP, rect.center().y - tag_g.size().y * 0.5),
                tag_g,
                theme::danger(),
            );
        }
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            acts.toggle = Some(chip.idx);
        }
    }
}

// ============================================================ 绘制：连续阅读区

struct ReaderPass {
    load_rect: Option<Rect>,
    clicked_load: bool,
    near_bottom: bool,
}

struct ReaderOut {
    clicked_load: bool,
    auto_load: bool,
}

enum Op {
    Heading {
        orn_y: f32,
        title: Arc<egui::Galley>,
        title_y: f32,
        credit: Arc<egui::Galley>,
        credit_y: f32,
        idx: usize,
        title_h: f32,
        missing: bool,
    },
    Body {
        y: f32,
        galley: Arc<egui::Galley>,
    },
    Problem {
        y: f32,
        galley: Arc<egui::Galley>,
    },
    Empty {
        y: f32,
        galley: Arc<egui::Galley>,
    },
}

fn draw_empty_selection(ui: &mut egui::Ui, zh: bool, inner_w: f32, read_h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, read_h), Sense::hover());
    let (head, hint) = empty_selection_copy(zh);
    let p = ui.painter();
    let head_g = p.layout_no_wrap(head.to_string(), FontId::new(14.5, FontFamily::Proportional), theme::ink());
    let hint_g = p.layout(
        hint.to_string(),
        FontId::new(12.0, FontFamily::Proportional),
        theme::ink_dim(),
        (inner_w - 96.0).max(140.0),
    );
    let gap = 8.0_f32;
    let total = head_g.size().y + gap + hint_g.size().y;
    let top = rect.top() + ((read_h - total) * 0.42).max(16.0);
    let hx = rect.center().x - head_g.size().x * 0.5;
    let hint_x = rect.center().x - hint_g.size().x * 0.5;
    p.galley(Pos2::new(hx, top), head_g.clone(), theme::ink());
    p.galley(Pos2::new(hint_x, top + head_g.size().y + gap), hint_g.clone(), theme::ink_dim());
    a11y::region_with(ui, rect, egui::Id::new("f29_collection_empty"), Role::Paragraph, head, |b| {
        b.set_description(hint);
    });
}

fn draw_reader(ui: &mut egui::Ui, app: &LumenApp, zh: bool, inner_w: f32, read_h: f32, hits: &mut CollectionHits) -> ReaderOut {
    let st = &app.collection;
    if st.selected.is_empty() {
        draw_empty_selection(ui, zh, inner_w, read_h);
        return ReaderOut { clicked_load: false, auto_load: false };
    }
    let scroll_w = (inner_w - SCROLL_RESERVE).max(120.0);
    let col_w = scroll_w.min(READING_MAX_W);
    let col_x = ((scroll_w - col_w) * 0.5).max(0.0);
    let items = merged_preview(&st.docs, &st.selected, &st.loaded, &st.bodies, zh);
    let more = st.has_more();
    let mut sa = egui::ScrollArea::vertical()
        .id_salt(READER_ID)
        .auto_shrink([false, false])
        .max_height(read_h)
        .min_scrolled_height(read_h);
    if st.reset_scroll {
        sa = sa.vertical_scroll_offset(0.0);
    }
    let out = sa.show_viewport(ui, |ui, viewport| -> ReaderPass {
        ui.set_width(scroll_w);
        let p = ui.painter().clone();
        let body_font = FontId::new(BODY_PX, FontFamily::Proportional);
        let title_font = FontId::new(CHAP_TITLE_PX, FontFamily::Proportional);
        let credit_font = FontId::new(CHAP_CREDIT_PX, FontFamily::Proportional);
        let note_font = FontId::new(NOTE_PX, FontFamily::Proportional);
        let btn_font = FontId::new(BTN_PX, FontFamily::Proportional);
        let mut ops: Vec<Op> = Vec::new();
        let mut y: f32 = READ_TOP_PAD;
        let mut first = true;
        for item in &items {
            match item {
                PreviewItem::Heading { idx, title, credit, missing } => {
                    if !first {
                        y += CHAPTER_GAP;
                    }
                    first = false;
                    let orn_y = y;
                    y += ORNAMENT_H + ORNAMENT_GAP;
                    let tg = p.layout(title.clone(), title_font.clone(), theme::ink(), col_w);
                    let th = tg.size().y;
                    let title_y = y;
                    y += th + TITLE_CREDIT_GAP;
                    let credit_color = if *missing { theme::danger() } else { theme::ink_faint() };
                    let cg = p.layout(credit.clone(), credit_font.clone(), credit_color, col_w);
                    let ch = cg.size().y;
                    let credit_y = y;
                    y += ch + HEADING_GAP;
                    ops.push(Op::Heading {
                        orn_y,
                        title: tg,
                        title_y,
                        credit: cg,
                        credit_y,
                        idx: *idx,
                        title_h: th,
                        missing: *missing,
                    });
                }
                PreviewItem::Line(s) => {
                    let g = p.layout(s.clone(), body_font.clone(), theme::ink(), col_w);
                    let h = g.size().y;
                    ops.push(Op::Body { y, galley: g });
                    y += h + BODY_LINE_GAP;
                }
                PreviewItem::Gap => {
                    y += PARA_GAP;
                }
                PreviewItem::Problem(text) => {
                    let g = p.layout(text.clone(), note_font.clone(), theme::danger(), (col_w - PROBLEM_INDENT).max(80.0));
                    let h = g.size().y;
                    ops.push(Op::Problem { y, galley: g });
                    y += h + NOTE_SPACING;
                }
                PreviewItem::Empty => {
                    let g = p.layout(empty_chapter_text(zh).to_string(), note_font.clone(), theme::ink_faint(), col_w);
                    let h = g.size().y;
                    ops.push(Op::Empty { y, galley: g });
                    y += h + NOTE_SPACING;
                }
            }
        }
        // 页脚：还有没载入的 → 一枚「载入更多」；全载入 → 一句安静的「读完了」。
        let mut load_block: Option<(f32, f32, f32, String)> = None;
        let mut note_block: Option<(f32, f32, Arc<egui::Galley>)> = None;
        if more {
            y += FOOTER_GAP;
            let label = load_more_label(st.selected.len() - st.loaded.len(), zh);
            let lg = p.layout_no_wrap(label.clone(), btn_font.clone(), theme::ink());
            let bw = (lg.size().x + BTN_PAD_X * 2.0).max(BTN_MIN_W);
            let bx = col_x + (col_w - bw) * 0.5;
            load_block = Some((bx, y, bw, label));
            y += BTN_H;
        } else if !items.is_empty() {
            y += FOOTER_GAP;
            let text = end_note_text(st.loaded.len(), zh);
            let g = p.layout_no_wrap(text, FontId::new(NOTE_PX, FontFamily::Proportional), theme::ink_faint());
            let gx = col_x + ((col_w - g.size().x) * 0.5).max(0.0);
            note_block = Some((gx, y, g.clone()));
            y += g.size().y;
        }
        y += READ_BOTTOM_PAD;
        let total_h = y.max(1.0);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(scroll_w, total_h), Sense::hover());
        let origin = rect.min;
        let cx = origin.x + col_x + col_w * 0.5;
        a11y::region(ui, rect, egui::Id::new("f29_collection_reader_doc"), Role::Document, reader_region_name(zh));
        let mut pass = ReaderPass { load_rect: None, clicked_load: false, near_bottom: false };
        {
            let p = ui.painter();
            let x0 = origin.x + col_x;
            let x1 = x0 + col_w;
            for op in &ops {
                match op {
                    Op::Heading { orn_y, title, title_y, credit, credit_y, idx, title_h, missing } => {
                        // 章分隔（「辑封」）：两道细线从版心两侧伸向正中，中间留一枚空心装订孔；
                        // 章名居中压在下面，出处小字再下一行。全篇只此一处装饰。
                        let cy = origin.y + *orn_y + ORNAMENT_H * 0.5;
                        let hair = Stroke::new(1.0_f32, theme::line_soft());
                        if cx - ORNAMENT_HALF_GAP > x0 + 6.0 {
                            p.line_segment([Pos2::new(x0, cy), Pos2::new(cx - ORNAMENT_HALF_GAP, cy)], hair);
                        }
                        if x1 > cx + ORNAMENT_HALF_GAP + 6.0 {
                            p.line_segment([Pos2::new(cx + ORNAMENT_HALF_GAP, cy), Pos2::new(x1, cy)], hair);
                        }
                        p.circle_stroke(Pos2::new(cx, cy), ORNAMENT_R, Stroke::new(1.2_f32, theme::accent()));
                        let head_rect = Rect::from_min_size(
                            Pos2::new(x0, origin.y + *orn_y),
                            Vec2::new(col_w, ORNAMENT_H + ORNAMENT_GAP + *title_h),
                        );
                        a11y::region(ui, head_rect, egui::Id::new(("f29_collection_heading", *idx)), Role::Heading, title.text());
                        p.galley(Pos2::new(cx - title.size().x * 0.5, origin.y + *title_y), title.clone(), theme::ink());
                        let ccol = if *missing { theme::danger() } else { theme::ink_faint() };
                        p.galley(Pos2::new(cx - credit.size().x * 0.5, origin.y + *credit_y), credit.clone(), ccol);
                    }
                    Op::Body { y, galley } => {
                        p.galley(Pos2::new(x0, origin.y + *y), galley.clone(), theme::ink());
                    }
                    Op::Problem { y, galley } => {
                        let top = origin.y + *y;
                        let bar_h = (galley.size().y - 4.0).max(8.0);
                        p.rect_filled(
                            Rect::from_min_size(Pos2::new(x0, top + 2.0), Vec2::new(2.0, bar_h)),
                            egui::Rounding::same(1.0),
                            theme::danger(),
                        );
                        p.galley(Pos2::new(x0 + PROBLEM_INDENT, top), galley.clone(), theme::danger());
                    }
                    Op::Empty { y, galley } => {
                        p.galley(Pos2::new(x0, origin.y + *y), galley.clone(), theme::ink_faint());
                    }
                }
            }
            if let Some((gx, gy, g)) = &note_block {
                p.galley(Pos2::new(origin.x + gx, origin.y + *gy), g.clone(), theme::ink_faint());
            }
        }
        if let Some((bx, by, bw, label)) = &load_block {
            let brect = Rect::from_min_size(Pos2::new(origin.x + bx, origin.y + by), Vec2::new(*bw, BTN_H));
            pass.load_rect = Some(brect);
            if load_button(ui, brect, label) {
                pass.clicked_load = true;
            }
        }
        pass.near_bottom = viewport.max.y >= total_h - AUTOLOAD_MARGIN;
        pass
    });
    hits.reader = out.inner_rect;
    let pass = out.inner;
    hits.load_more = pass.load_rect;
    let offset_y = out.state.offset.y;
    let auto_load = more && pass.near_bottom && offset_y > AUTOLOAD_ARM;
    ReaderOut { clicked_load: pass.clicked_load, auto_load }
}

// ============================================================ 面板

fn panel_ui(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    app: &LumenApp,
    zh: bool,
    inner_w: f32,
    inner_max_h: f32,
    hits: &mut CollectionHits,
    acts: &mut PanelActs,
) {
    ui.set_style(crate::ui::prefs::themed_style(ctx));
    ui.set_width(inner_w);
    ui.set_max_height(inner_max_h);
    a11y::region(ui, ui.max_rect(), egui::Id::new("f29_collection_dialog"), Role::Dialog, title_text(zh));
    let start_y = ui.cursor().top();

    // 标题行：标题 + 右上角 ×
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title_text(zh)).size(TITLE_PX).color(theme::ink()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (clicked, rect) = x_button(ui, close_a11y(zh));
            hits.close = rect;
            if clicked {
                acts.close = true;
            }
        });
    });
    ui.add_space(2.0);
    ui.label(egui::RichText::new(subtitle_text(zh)).size(SUB_PX).color(theme::ink_dim()));
    ui.add_space(10.0);

    if app.project.is_none() {
        let (head, hint) = no_project_copy(zh);
        ui.add_space(4.0);
        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }
    let st = &app.collection;
    if st.docs.is_empty() {
        let (head, hint) = empty_project_copy(zh);
        ui.add_space(4.0);
        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
        ui.add_space(4.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }

    // ---------------- 选章区：目录签（放不下时自己滚，最多占三成高度）
    let picker_max_h = (inner_max_h * 0.30).clamp(64.0, 156.0);
    let picker_w = (inner_w - SCROLL_RESERVE).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt(PICKER_ID)
        .max_height(picker_max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            draw_picker(ui, &st.docs, &st.selected, zh, picker_w, hits, acts);
        });

    // ---------------- 统计行：已选 N 篇 · 共 M 字（左）… 全选 / 清空（右）
    ui.add_space(6.0);
    let summary = format_summary(&st.summary(), zh);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(summary).size(SUMMARY_PX).color(theme::ink_dim()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let clear_enabled = !st.selected.is_empty();
            let (clear_clicked, clear_rect) = text_button(ui, if zh { "清空" } else { "Clear" }, clear_enabled);
            hits.clear_all = clear_rect;
            if clear_clicked {
                acts.clear_all = true;
            }
            let all_enabled = st.selected.len() < st.docs.len();
            let (all_clicked, all_rect) = text_button(ui, if zh { "全选" } else { "Select all" }, all_enabled);
            hits.select_all = all_rect;
            if all_clicked {
                acts.select_all = true;
            }
        });
    });

    // 细线隔开「选章」与「读稿」；以下是唯一的一整块阅读区。
    ui.add_space(8.0);
    let (rule, _) = ui.allocate_exact_size(Vec2::new(inner_w, 1.0), Sense::hover());
    ui.painter().rect_filled(rule, egui::Rounding::ZERO, theme::line_soft());
    ui.add_space(8.0);

    let used = (ui.cursor().top() - start_y).max(0.0);
    let read_h = (inner_max_h - used).max(96.0);
    let rout = draw_reader(ui, app, zh, inner_w, read_h, hits);
    if rout.clicked_load {
        acts.load_more = true;
    }
    if rout.auto_load {
        acts.auto_load = true;
    }
}

/// 画合集连续预览浮层（由 `LumenApp::ui` 在浮层区每帧调用）。面板关着时立刻返回。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.collection_open {
        app.collection.was_open = false;
        return;
    }
    if !app.collection.was_open {
        // 外部（菜单/用例）直接把 collection_open 置真：当作刚打开，重建清单并载入第一批。
        app.collection_open_panel();
    } else {
        app.collection_sync(false);
    }
    // 面板开着时外部换了工程 / 清单结构变了：清单重建后正文是空的，这里补上第一批
    // （正常打开与切选都已经各自载入过，这里不会重复读盘）。
    if app.collection.loaded.is_empty() && !app.collection.selected.is_empty() && app.project.is_some() {
        app.collection_load_more();
    }
    // docs/44 I1：本帧键盘事件只交给最上层（这里是它）；Esc 等键在这里消费，不漏到编辑器。
    app.replay_keys_for(crate::app::ModalLayer::Collection, ctx);
    // Esc = 关闭（和首选项/关于/版本历史/回收站一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        app.collection_close();
        return;
    }
    let zh = app.lang == Lang::Zh;
    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 48.0).max(360.0));
    let top = (screen.height() * 0.06).clamp(12.0, 48.0);
    let max_h = (screen.height() - top - 14.0).max(180.0);
    let inner_w = w - PAD * 2.0;
    let inner_max_h = (max_h - PAD * 2.0).max(120.0);

    // ---- 遮罩：Foreground 层的一整块可点区域，挡住下面所有窗口/正文的指针事件 ----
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

    let mut hits = CollectionHits::default();
    let mut acts = PanelActs::default();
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
                    panel_ui(ui, ctx, app, zh, inner_w, inner_max_h, &mut hits, &mut acts);
                });
        });
    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.collection.hits = hits;
    app.collection.reset_scroll = false;

    // 点遮罩（面板外）= 关；点在面板里的空白处不算。
    let inside_panel = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|q| panel_rect.contains(q))
        .unwrap_or(false);
    let close = (scrim_clicked && !inside_panel) || acts.close;

    // 先结算选择变化（会让正文从头重新载入），再决定要不要再补一批。
    let mut selection_changed = false;
    if let Some(idx) = acts.toggle {
        selection_changed |= app.collection_toggle_doc(idx);
    }
    if acts.select_all {
        selection_changed |= app.collection_select_all();
    }
    if acts.clear_all {
        selection_changed |= app.collection_clear_selection();
    }
    if acts.load_more || (acts.auto_load && !selection_changed) {
        app.collection_load_more();
    }
    if close {
        app.collection_close();
    }
}

// ============================================================ 单测（纯函数 + 清单）

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(
        rel: &str,
        title: &str,
        folder: &str,
        group: Option<&str>,
        exists: bool,
        bytes: u64,
        words: Option<usize>,
    ) -> CollectionDoc {
        CollectionDoc {
            rel: rel.to_string(),
            title: title.to_string(),
            folder: folder.to_string(),
            group: group.map(|s| s.to_string()),
            exists,
            bytes,
            words,
        }
    }

    fn sample_docs() -> Vec<CollectionDoc> {
        vec![
            doc("第一卷/第一章.md", "第一章", "第一卷", Some("第一卷"), true, 100, Some(4)),
            doc("第一卷/第二章.md", "第二章", "第一卷", Some("第一卷"), true, 120, Some(6)),
            doc("第二卷/第三章.md", "第三章", "第二卷", Some("第二卷"), true, 80, None),
            doc("附录.md", "附录", "", None, true, 40, Some(3)),
        ]
    }

    fn body(idx: usize, text: &str) -> LoadedChapter {
        LoadedChapter {
            idx,
            text: text.to_string(),
            bytes: text.len(),
            words: count_words(text) as usize,
            error: None,
        }
    }

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF))
    }

    #[test]
    fn chapter_rows_keeps_raw_markdown_and_collapses_blank_runs() {
        let rows = chapter_rows("# 第一章\r\n\r\n**山门**初雪。\r\n   \r\n\r\n第二段\n- 列表项\n\n");
        assert_eq!(
            rows,
            vec![
                Row::Line("# 第一章".into()),
                Row::Gap,
                Row::Line("**山门**初雪。".into()),
                Row::Gap,
                Row::Line("第二段".into()),
                Row::Line("- 列表项".into()),
            ],
            "原文（含 Markdown 标记）应原样保留；连续空行折成一个段落间隙，首尾空行不留"
        );
        assert!(chapter_rows("\n\n  \n").is_empty(), "只有空白的章节 = 没有行");
        assert!(chapter_rows("").is_empty());
        assert_eq!(chapter_rows("只有一行"), vec![Row::Line("只有一行".into())]);
    }

    #[test]
    fn merged_preview_puts_a_heading_between_selected_chapters_in_order() {
        let docs = sample_docs();
        let selected: BTreeSet<usize> = [0usize, 2, 3].into_iter().collect();
        let loaded = vec![0usize, 2, 3];
        let mut bodies = BTreeMap::new();
        bodies.insert(0, body(0, "# 第一章\n\n山门初雪。\n\n他扫了一夜。\n"));
        bodies.insert(1, body(1, "没选中的第二章正文"));
        bodies.insert(2, body(2, "# 第三章\n\n风从北面来。\n"));
        bodies.insert(3, body(3, ""));
        let items = merged_preview(&docs, &selected, &loaded, &bodies, true);
        assert!(
            !items.iter().any(|i| matches!(i, PreviewItem::Line(s) if s.contains("没选中"))),
            "没选中的章正文一个字都不该出现"
        );
        assert_eq!(
            items,
            vec![
                PreviewItem::Heading { idx: 0, title: "第一章".into(), credit: "第一卷 / 第一章.md".into(), missing: false },
                PreviewItem::Line("# 第一章".into()),
                PreviewItem::Gap,
                PreviewItem::Line("山门初雪。".into()),
                PreviewItem::Gap,
                PreviewItem::Line("他扫了一夜。".into()),
                PreviewItem::Heading { idx: 2, title: "第三章".into(), credit: "第二卷 / 第三章.md".into(), missing: false },
                PreviewItem::Line("# 第三章".into()),
                PreviewItem::Gap,
                PreviewItem::Line("风从北面来。".into()),
                PreviewItem::Heading { idx: 3, title: "附录".into(), credit: "附录.md".into(), missing: false },
                PreviewItem::Empty,
            ],
            "选中的章按清单顺序合并，每章前有章分隔（标题 + 出处），空章给 Empty"
        );
        // 只载入了第一章：预览里只有第一章（还没读的章连分隔都不画）
        let only: Vec<PreviewItem> = merged_preview(&docs, &selected, &[0], &bodies, true);
        assert_eq!(only.len(), 6);
        assert!(matches!(&only[0], PreviewItem::Heading { idx: 0, .. }));
        assert!(!only.iter().any(|i| matches!(i, PreviewItem::Heading { idx: 2, .. })));
    }

    #[test]
    fn problem_and_missing_chapters_say_why_and_what_next_in_both_languages() {
        let docs = vec![
            doc("chapters/one.md", "One", "chapters", Some("chapters"), false, 0, None),
            doc("chapters/two.md", "Two", "chapters", Some("chapters"), true, 10, Some(2)),
        ];
        let mut bodies = BTreeMap::new();
        bodies.insert(
            0usize,
            LoadedChapter { idx: 0, text: String::new(), bytes: 0, words: 0, error: Some(ChapterError::Missing) },
        );
        bodies.insert(
            1usize,
            LoadedChapter { idx: 1, text: String::new(), bytes: 0, words: 0, error: Some(ChapterError::Read("locked".into())) },
        );
        let both: BTreeSet<usize> = [0usize, 1].into_iter().collect();
        let en = merged_preview(&docs, &both, &[0, 1], &bodies, false);
        assert_eq!(en[0], PreviewItem::Heading { idx: 0, title: "One".into(), credit: "chapters / one.md".into(), missing: true });
        match &en[1] {
            PreviewItem::Problem(t) => {
                assert!(t.contains("missing") && t.contains("chapters/one.md") && t.contains("Untick"), "{t}");
                assert!(!has_cjk(t), "英文缺失说明夹了中文：{t}");
            }
            other => panic!("应是 Problem：{other:?}"),
        }
        assert_eq!(en[2], PreviewItem::Heading { idx: 1, title: "Two".into(), credit: "chapters / two.md".into(), missing: false });
        match &en[3] {
            PreviewItem::Problem(t) => {
                assert!(t.contains("could not be read") && t.contains("Untick"), "{t}");
                assert!(!has_cjk(t), "英文读取失败说明夹了中文（底层原因是中文也不漏进来）：{t}");
            }
            other => panic!("应是 Problem：{other:?}"),
        }
        let zh_problem = problem_text(&ChapterError::Missing, "第二卷/第三章.md", true);
        assert!(zh_problem.contains("找不到") && zh_problem.contains("取消勾选"), "{zh_problem}");
        let zh_read = problem_text(&ChapterError::Read("被占用".into()), "第二卷/第三章.md", true);
        assert!(zh_read.contains("读不出来") && zh_read.contains("被占用") && zh_read.contains("重试"), "{zh_read}");
        assert_eq!(empty_chapter_text(true), "这一章还是空的。");
        assert_eq!(empty_chapter_text(false), "This chapter is empty.");
    }

    #[test]
    fn selection_toggle_select_all_clear_and_summary() {
        let mut st = CollectionState { docs: sample_docs(), ..Default::default() };
        st.select_all();
        assert_eq!(st.order(), vec![0, 1, 2, 3]);
        assert_eq!(st.summary(), SelectionSummary { count: 4, words: 13, pending: 1 });
        // 取消 → 再选回：顺序永远按清单（Binder）顺序，不按点击先后
        assert!(st.toggle_index(1));
        assert!(!st.selected.contains(&1));
        assert_eq!(st.order(), vec![0, 2, 3]);
        assert!(st.toggle_index(1));
        assert!(st.selected.contains(&1));
        assert_eq!(st.order(), vec![0, 1, 2, 3]);
        // 越界不崩、不改选择
        assert!(!st.toggle_index(99));
        assert_eq!(st.order(), vec![0, 1, 2, 3]);
        // 清空
        st.clear_selection();
        assert!(st.selected.is_empty() && st.order().is_empty());
        assert_eq!(st.summary(), SelectionSummary { count: 0, words: 0, pending: 0 });
        assert_eq!(format_summary(&st.summary(), true), "已选 0 篇 · 共 0 字");
        // 全选
        st.select_all();
        assert_eq!(st.order(), vec![0, 1, 2, 3]);
        // 空清单全选 = 空
        st.docs.clear();
        st.select_all();
        assert!(st.selected.is_empty());
    }

    #[test]
    fn summary_formats_words_and_pending_in_both_languages() {
        let docs = sample_docs();
        let all: BTreeSet<usize> = (0..4).collect();
        // 第 3 篇字数未知（还没载入）→ 说「已统计」，不说「共」
        let partial = selection_summary(&docs, &all);
        assert_eq!(partial, SelectionSummary { count: 4, words: 13, pending: 1 });
        assert_eq!(format_summary(&partial, true), "已选 4 篇 · 已统计 13 字");
        let en = format_summary(&partial, false);
        assert_eq!(en, "4 selected · 13 words so far");
        assert!(!has_cjk(&en), "{en}");
        // 载入后第 3 篇的字数按实际正文补上 → 「共 M 字」
        let mut known = docs.clone();
        known[2].words = Some(1200);
        let full = selection_summary(&known, &all);
        assert_eq!(full, SelectionSummary { count: 4, words: 1213, pending: 0 });
        assert_eq!(format_summary(&full, true), "已选 4 篇 · 共 1,213 字");
        assert_eq!(format_summary(&full, false), "4 selected · 1,213 words");
        // 只选两篇
        let two: BTreeSet<usize> = [0usize, 3].into_iter().collect();
        assert_eq!(format_summary(&selection_summary(&docs, &two), true), "已选 2 篇 · 共 7 字");
        // 空选
        let none = selection_summary(&docs, &BTreeSet::new());
        assert_eq!(format_summary(&none, true), "已选 0 篇 · 共 0 字");
        assert_eq!(format_summary(&none, false), "0 selected · 0 words");
        // 选了下标越界的（坏数据）不崩、不算数
        let bad: BTreeSet<usize> = [0usize, 77].into_iter().collect();
        assert_eq!(selection_summary(&docs, &bad).count, 1);
        // 千分位
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn plan_batch_caps_chapters_and_respects_the_byte_budget() {
        let mk = |sizes: &[u64]| -> Vec<CollectionDoc> {
            sizes
                .iter()
                .enumerate()
                .map(|(i, &b)| doc(&format!("d{i}.md"), &format!("d{i}"), "", None, true, b, Some(1)))
                .collect()
        };
        let all: BTreeSet<usize> = (0..6).collect();
        // 小文件：每批最多 BATCH_CHAPTERS 篇，即便总量远小于预算
        let small = mk(&[10, 10, 10, 10, 10, 10]);
        assert_eq!(plan_batch(&small, &all, 0), vec![0, 1]);
        assert_eq!(plan_batch(&small, &all, 2), vec![2, 3]);
        assert_eq!(plan_batch(&small, &all, 4), vec![4, 5]);
        assert_eq!(plan_batch(&small, &all, 6), Vec::<usize>::new());
        // 只选了一部分：按选中序列走
        let picked: BTreeSet<usize> = [1usize, 4, 5].into_iter().collect();
        assert_eq!(plan_batch(&small, &picked, 0), vec![1, 4]);
        assert_eq!(plan_batch(&small, &picked, 2), vec![5]);
        // 首篇总是读（自己超预算也读）；第二篇会让这一批超过预算 → 留给下一批
        let big = mk(&[80 * 1024, 30 * 1024, 1, 1, 1, 1]);
        assert_eq!(plan_batch(&big, &all, 0), vec![0]);
        assert_eq!(plan_batch(&big, &all, 1), vec![1, 2]);
        assert_eq!(plan_batch(&big, &all, 3), vec![3, 4]);
        // 边界：40K + 30K > 64K → 只读首篇；32K + 32K = 64K → 两篇同批
        let edge = mk(&[40 * 1024, 30 * 1024, 25 * 1024, 1, 1, 1]);
        assert_eq!(plan_batch(&edge, &all, 0), vec![0]);
        let edge_ok = mk(&[32 * 1024, 32 * 1024, 1, 1, 1, 1]);
        assert_eq!(plan_batch(&edge_ok, &all, 0), vec![0, 1], "合计正好等于预算仍算一批");
        // 缺失文件（大小 0）不会挡住后面的真文件
        let mut missing = mk(&[1, 1, 1]);
        missing[0].exists = false;
        missing[0].bytes = 0;
        let three: BTreeSet<usize> = (0..3).collect();
        assert_eq!(plan_batch(&missing, &three, 0), vec![0, 1]);
    }

    #[test]
    fn state_bookkeeping_remembers_selection_and_forgets_bodies() {
        let mut st = CollectionState { docs: sample_docs(), ..Default::default() };
        st.select_all();
        assert!(st.toggle_index(2));
        st.remember_selection();
        assert!(st.chosen.contains("第一卷/第一章.md") && st.chosen.contains("附录.md"));
        assert!(!st.chosen.contains("第二卷/第三章.md"));
        // 模拟已载入两章
        st.bodies.insert(0, body(0, "abc"));
        st.loaded = vec![0];
        st.bytes_loaded = 3;
        assert!(st.has_more());
        // 选择一变：正文缓存与字节计数清空，并要求滚回顶部
        st.reset_reading();
        assert!(st.loaded.is_empty() && st.bodies.is_empty() && st.bytes_loaded == 0 && st.reset_scroll);
        assert!(st.has_more());
        // 收起面板：忘掉正文，但选择与指纹（清单）保留
        st.chosen = ["附录.md".to_string()].into_iter().collect();
        st.selected = [3usize].into_iter().collect();
        st.reset_scroll = false;
        st.loaded = vec![3];
        st.bodies.insert(3, body(3, "xyz"));
        st.bytes_loaded = 3;
        st.forget_loaded();
        assert!(st.loaded.is_empty() && st.bodies.is_empty() && st.bytes_loaded == 0);
        assert!(!st.reset_scroll);
        assert_eq!(st.selected.len(), 1, "收起面板保留选择");
        assert!(st.chosen.contains("附录.md"));
        assert!(st.has_more(), "忘记正文后从已选序列开头重新载入");
    }

    #[test]
    fn collect_docs_follows_manifest_order_skips_archived_and_marks_missing() {
        let dir = std::env::temp_dir().join(format!("lumen-f29-lib-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("第一卷")).unwrap();
        std::fs::write(dir.join("第一卷/第二章.md"), "第二篇正文\n").unwrap();
        std::fs::write(dir.join("第一卷/第一章.md"), "第一篇正文\n").unwrap();
        std::fs::write(dir.join("序.md"), "序言正文\n").unwrap();
        std::fs::write(dir.join("归档稿.md"), "旧稿正文\n").unwrap();
        let mut project = Project::create(&dir, "F29 清单").unwrap();
        // 归档一篇：它不该出现在连续预览里
        project.archive("归档稿.md").unwrap();
        // 手动把根顺序倒过来：我们跟的是 manifest（Binder）顺序，不是字典序
        project.manifest_mut().roots.reverse();
        let docs = collect_docs(&project);
        let rels: Vec<&str> = docs.iter().map(|d| d.rel.as_str()).collect();
        assert!(!rels.contains(&"归档稿.md"), "归档文档不该进清单：{rels:?}");
        assert!(!rels.iter().any(|r| r.starts_with(".lumen/")), "归档区路径不该进清单：{rels:?}");
        assert_eq!(rels.len(), 3, "{rels:?}");
        // 独立算一遍 manifest 的深度优先顺序，两者必须一致
        fn walk(nodes: &[ManifestNode], out: &mut Vec<String>) {
            for n in nodes {
                if n.meta.archived || n.path.starts_with(".lumen/") {
                    continue;
                }
                if n.kind == NodeKind::Doc {
                    out.push(n.path.clone());
                }
                walk(&n.children, out);
            }
        }
        let mut expect = Vec::new();
        walk(&project.manifest().roots, &mut expect);
        assert_eq!(rels, expect.iter().map(|s| s.as_str()).collect::<Vec<_>>());
        let sorted_by_project = project.docs();
        assert_ne!(rels, sorted_by_project.iter().map(|s| s.as_str()).collect::<Vec<_>>(), "夹具应能区分 Binder 顺序与 project.docs() 的字典序");

        let first = docs.iter().find(|d| d.rel == "第一卷/第一章.md").expect("清单位置");
        assert_eq!(first.title, "第一章");
        assert_eq!(first.folder, "第一卷");
        assert_eq!(first.group.as_deref(), Some("第一卷"), "顶层文件夹当分组标题");
        assert!(first.exists && first.bytes > 0);
        assert_eq!(first.words, Some(count_words("第一篇正文\n") as usize), "字数取 manifest 记录（新建工程时数过）");
        let root = docs.iter().find(|d| d.rel == "序.md").expect("根目录文档");
        assert_eq!(root.folder, "");
        assert_eq!(root.group, None);
        assert_eq!(credit_of(first), "第一卷 / 第一章.md");
        assert_eq!(credit_of(root), "序.md");

        // 文件被删后：清单仍列出（manifest 里有），但标缺失、大小为 0
        std::fs::remove_file(dir.join("序.md")).unwrap();
        let docs = collect_docs(&project);
        let gone = docs.iter().find(|d| d.rel == "序.md").expect("缺失的文档仍应列出");
        assert!(!gone.exists, "文件不在了应标出不存在的状态");
        assert_eq!(gone.bytes, 0);
        assert!(docs.iter().find(|d| d.rel == "第一卷/第一章.md").unwrap().exists);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
