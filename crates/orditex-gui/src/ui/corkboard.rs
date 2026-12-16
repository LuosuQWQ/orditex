//! F-23：卡片墙（Corkboard）+ 大纲表（Outliner）—— 把整本稿子摊在桌面上看。
//!
//! 住处：按 docs/43 §1，F-23 的最终住处是工作室态中栏的「卡片 / 大纲」视图切换；P3 归位
//! 尚未实施，本轮先与版本历史 / 回收站 / 检查器 / 合集预览同一范式：**自绘浮层**（Area +
//! 遮罩 + 面板）。P3 归位时只需把面板内容搬进中栏，状态与纯函数原样复用。
//!
//! 版式立意（refs/frontend-design-skill + docs/42/43）：orditex 是给中文写作者的安静稿纸。
//! 卡片墙不套「仪表盘卡片」：它是一张摊开的纸（paper），上面摆着一叠素面索引卡（surface），
//! 不加描边、不加投影、不做悬停上浮。每张卡只留三样东西：标题、摘要、页脚的字数与卷名；
//! 状态用批校记号 ○（草稿）/ ◐（修订）/ ●（定稿）挂在标题左边，和侧栏、检查器同一支笔。
//! 全屏唯一的「花样」是一枚**蓝黑墨水的书签条**：选中的卡片 / 行左缘一条 accent 色块，
//! 拖拽时它落在目标卡片的前缘或后缘，指明「插在这儿」。一点朱只给选区与插入点，alert 只给
//! 缺失与错误。大纲是一张没有表格线的清册：标题 / 字数 / 状态 / 修改时间四列靠对齐和留白
//! 分开，行悬停与选中只换底色（A6 墨色状态）。
//!
//! 数据与顺序：卡片与大纲共用同一份缓存 `BoardState.docs`，严格按 manifest（Binder）的先序
//! 深度优先顺序收集文档，跳过 `.orditex/`、`out/`、归档与外部资源；缺失文件保留并灰显标「缺失」。
//! 打开面板 / 清单签名变化时**只读一遍**每篇稿子（≤4 MiB 的才读，与 store 的计字上限一致），
//! 把字数、正文回退摘要、修改时间缓存进 `BoardState`，之后每帧只画缓存，不重读盘。
//! 大工程大纲用 `ScrollArea::show_rows` 只画可见行；卡片墙用 `show_viewport` 只画可见的几行卡。
//!
//! 重排规则：**只在同一父级文件夹内**重排（根级文档在同一组；跨文件夹拖拽不生效并就地提示）。
//! 写回方式与 CLI `node.reorder` 同源：改 `Project::manifest_mut()` 里父节点 `children` 的
//! 文档节点顺序 → `save_if_dirty()` 原子写 `.orditex/project.json` → `sidebar.invalidate()`。
//! 纯重排只动 manifest 顺序：不搬文件、不改正文一个字节；`Project::open` 重读时
//! `order_like` 会按新 manifest 顺序还原。不做多步撤销栈（文档正文的 Ctrl+Z 不涉及顺序）；
//! 面板提供一步「撤销」把刚做的这次调整挪回原位，其余靠再拖回去。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use eframe::egui::accesskit::Role;
use eframe::egui::text::LayoutJob;
use eframe::egui::{self, Align2, CursorIcon, FontFamily, FontId, Pos2, Rect, Sense, Vec2};
use orditex_core::layout::{DocStatus, ManifestNode, NodeKind, ProjectManifest};
use orditex_store::{count_words, Project};

use crate::app::{Document, OrditexApp};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;
use crate::ui::kit;
use crate::ui::inspector;
use crate::ui::toast::Toast;

// ============================================================ 常量

/// 面板宽上限（pt）：够摆四张索引卡，又不至于把稿纸铺满整个大屏。
pub const PANEL_W: f32 = 1040.0;
const CARDS_ID: &str = "f23_board_cards";
const OUTLINE_ID: &str = "f23_board_outline";
/// 旧浮层的内边距，仅保留给本文件下面的纯版式单测换算 1040 宽时的网格；运行时嵌入中栏用 draw_in 里的响应式边距。
#[cfg(test)]
const PAD: f32 = 18.0;
const SCROLL_RESERVE: f32 = 12.0;

const TITLE_PX: f32 = 15.0;
const TAB_PX: f32 = 13.0;
const BTN_PX: f32 = 12.5;
const HINT_PX: f32 = 11.5;
const TAB_H: f32 = 28.0;
const BTN_H: f32 = 26.0;
const PRIMARY_H: f32 = 28.0;
const TAB_PAD_X: f32 = 12.0;
const TAB_DOT: f32 = 4.4;
const TAB_DOT_GAP: f32 = 6.0;
const TAB_GAP: f32 = 4.0;
const BTN_PAD_X: f32 = 10.0;
const BTN_MIN_W: f32 = 40.0;
const PRIMARY_PAD_X: f32 = 12.0;
const PRIMARY_MIN_W: f32 = 64.0;

/// 卡片网格：最小卡宽、横纵卡缝、卡高（同一行等高，像一叠裁好尺寸的索引卡）。
pub const CARD_MIN_W: f32 = 220.0;
pub const GRID_GAP: f32 = 12.0;
pub const CARD_H: f32 = 136.0;
const CARD_PAD_X: f32 = 14.0;
const CARD_PAD_TOP: f32 = 12.0;
const CARD_PAD_BOTTOM: f32 = 11.0;
const CARD_MARK_R: f32 = 4.0;
/// 批校记号与标题之间的「页边槽」：没有状态也留着，整墙标题左缘对齐。
const CARD_MARK_SLOT: f32 = 18.0;
const CARD_TITLE_PX: f32 = 16.0;
const CARD_SYN_PX: f32 = 12.5;
const CARD_FOOT_PX: f32 = 11.5;
const CARD_SYN_MAX_ROWS: usize = 3;
const CARD_SYN_GAP: f32 = 6.0;
/// 选中 / 拖拽中卡片的 accent 书签条；插入指示条略粗一档，好分辨「它在哪儿」。
const SEL_BAR_W: f32 = 3.0;
const INS_BAR_W: f32 = 4.0;
const SEL_BAR_INSET: f32 = 10.0;

/// 大纲行高（固定，虚拟化窗口按它算）与表头高度。
pub const OUTLINE_ROW_H: f32 = 32.0;
const OUTLINE_HEAD_H: f32 = 26.0;
const OUTLINE_TITLE_PX: f32 = 13.0;
const OUTLINE_CELL_PX: f32 = 12.0;
const OUTLINE_TIME_PX: f32 = 11.5;
const OUTLINE_HEAD_PX: f32 = 11.5;
const OUTLINE_MARK_R: f32 = 4.0;
const OUTLINE_MARK_X: f32 = 18.0;
const OUTLINE_TITLE_X: f32 = 30.0;
const OUTLINE_TITLE_GAP: f32 = 12.0;
const OUTLINE_RIGHT_PAD: f32 = 10.0;

/// manifest 摘要最多取这么多字符；旧版正文回退取这么多（兼容保留：synopsis / synopsis_from_body 不再上屏）。
pub const MANIFEST_SYNOPSIS_MAX: usize = 160;
pub const BODY_SYNOPSIS_MAX: usize = 110;
/// 产品简化批三：卡片正文预览最多取这么多字符 / 这么多行（卡片上再按 3 行排版并截断）。
pub const BODY_PREVIEW_MAX_CHARS: usize = 128;
pub const BODY_PREVIEW_MAX_LINES: usize = 3;

/// 修改时间按 UTC+8 近似本地时间显示（与版本历史 / 回收站同一约定；不引时区库）。
pub const LOCAL_OFFSET_SECS: i64 = 8 * 3600;

// ============================================================ 视图 / 数据模型

/// 面板视图：卡片墙 / 大纲表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BoardView {
    #[default]
    Corkboard,
    Outliner,
}

impl BoardView {
    pub fn other(self) -> Self {
        match self {
            BoardView::Corkboard => BoardView::Outliner,
            BoardView::Outliner => BoardView::Corkboard,
        }
    }
    /// 分段切换胶囊上的名字。
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (BoardView::Corkboard, true) => "卡片",
            (BoardView::Corkboard, false) => "Corkboard",
            (BoardView::Outliner, true) => "大纲",
            (BoardView::Outliner, false) => "Outliner",
        }
    }
}

/// 中栏当前的工作视图（docs/45 L2）：正文编辑器 / 卡片墙 / 大纲表，三者互斥，占同一块中栏。
/// `Editor` 时 `board_open=false`；`Corkboard/Outliner` 时 `board_open=true` 且 `board.view` 指明哪一枚。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MainView {
    Editor,
    Corkboard,
    Outliner,
}

impl MainView {
    /// 产品简化批三：大纲已撤，顶栏只有「正文 | 卡片」两态。（`Outliner` 变体仅为源码兼容保留，不在 ALL、无 UI 进入。）
    pub const ALL: [MainView; 2] = [MainView::Editor, MainView::Corkboard];
    /// 顶栏可见分段控件的短标签（中英）。
    pub fn label(self, zh: bool, compact: bool) -> &'static str {
        match (self, zh, compact) {
            (MainView::Editor, true, _) => "正文",
            (MainView::Editor, false, false) => "Editor",
            (MainView::Editor, false, true) => "Write",
            (MainView::Corkboard, true, _) => "卡片",
            (MainView::Corkboard, false, false) => "Corkboard",
            (MainView::Corkboard, false, true) => "Cards",
            (MainView::Outliner, true, _) => "大纲",
            (MainView::Outliner, false, false) => "Outliner",
            (MainView::Outliner, false, true) => "Outline",
        }
    }
    /// 读屏名字（和可见标签同词根，明确是「视图」）。
    pub fn a11y(self, zh: bool) -> &'static str {
        match (self, zh) {
            (MainView::Editor, true) => "正文视图",
            (MainView::Editor, false) => "Editor view",
            (MainView::Corkboard, true) => "卡片视图",
            (MainView::Corkboard, false) => "Corkboard view",
            (MainView::Outliner, true) => "大纲视图",
            (MainView::Outliner, false) => "Outliner view",
        }
    }
    /// 悬停提示：说明这枚按钮把中栏切到哪儿，不写假的快捷键。
    pub fn tip(self, zh: bool) -> &'static str {
        match (self, zh) {
            (MainView::Editor, true) => "正文视图",
            (MainView::Editor, false) => "Editor view",
            (MainView::Corkboard, true) => "卡片视图",
            (MainView::Corkboard, false) => "Corkboard view",
            (MainView::Outliner, true) => "卡片视图",
            (MainView::Outliner, false) => "Corkboard view",
        }
    }
}

/// 卡片显示方式：平铺全部非归档文档 / 按文件夹下钻。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardDisplay { #[default] Flat, Folders }
impl BoardDisplay { pub fn label(self, zh: bool) -> &'static str { match (self, zh) { (Self::Flat, true) => "平铺", (Self::Flat, false) => "Flat", (Self::Folders, true) => "文件夹", (Self::Folders, false) => "Folders" } } }
/// 卡片筛选：全部 / 仅收藏。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardFilter { #[default] All, Favorites }
impl BoardFilter { pub fn label(self, zh: bool) -> &'static str { match (self, zh) { (Self::All, true) => "全部", (Self::All, false) => "All", (Self::Favorites, true) => "仅收藏", (Self::Favorites, false) => "Favorites" } } }
/// 工程内普通文件夹（包含空文件夹；归档/.orditex/out 不入列表）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardFolder { pub rel: String, pub title: String, pub parent: String }
/// 文档卡片右键菜单项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardMenuAction { Open, ToggleFavorite }
#[derive(Debug, Clone)]
pub struct BoardContextMenu { pub rel: String, pub pos: Pos2 }

/// 顶栏「正文 | 卡片 | 大纲」可见分段控件的热区（用例 / 截图脚本按它点）。
#[derive(Debug, Clone)]
pub struct ViewSwitchHits {
    pub tray: Rect,
    pub editor: Rect,
    pub cards: Rect,
    pub outline: Rect,
}

impl Default for ViewSwitchHits {
    fn default() -> Self {
        Self { tray: Rect::NOTHING, editor: Rect::NOTHING, cards: Rect::NOTHING, outline: Rect::NOTHING }
    }
}

impl ViewSwitchHits {
    pub fn rect_of(&self, view: MainView) -> Rect {
        match view {
            MainView::Editor => self.editor,
            MainView::Corkboard => self.cards,
            MainView::Outliner => self.outline,
        }
    }
}

/// 一篇稿子在卡片墙 / 大纲里的全部展示数据（打开面板时从 manifest + 正文算一次，之后走缓存）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardDoc {
    /// 相对工程根的路径（`/` 分隔）
    pub rel: String,
    pub title: String,
    /// 直接父文件夹路径；根级文档为 `""`
    pub parent: String,
    /// 所属顶层文件夹的卷名（根级文档为 `""`）
    pub volume: String,
    /// 旧版卡片摘要：manifest 的 synopsis 优先，没有就回退到正文首段。
    /// 产品简化批三起不再上屏（卡片改为显示下面的 `body_preview`）；字段保留供兼容读取与旧用例。
    pub synopsis: String,
    /// 摘要是否来自正文回退（旧版兼容）
    pub synopsis_from_body: bool,
    /// 产品简化批三：**实际文档正文**的开头摘录（保留多行；优先于且独立于 synopsis/元数据）。
    /// 缺失 / 超过 4 MiB 未读取 / 读失败时为空，配合 `body_loaded` 区分「空文档」与「没读到」。
    pub body_preview: String,
    /// 正文是否成功读取（文件存在且 ≤ `COUNT_WORDS_LIMIT`，与计字同口径）。空文档也是 true。
    pub body_loaded: bool,
    pub status: Option<DocStatus>,
    /// 字数：读得到正文时是现场 count_words 的结果；读不到（缺失 / 超大文件）退到 manifest 缓存
    pub words: u32,
    /// 字数是不是这次现场数出来的（false 且 words==0 时显示「—」，不假装是 0）
    pub words_measured: bool,
    /// 修改时间（Unix 秒，UTC）
    pub modified: Option<i64>,
    /// 已按本地时间格式化好的 `YYYY-MM-DD HH:MM`，没有就 `—`
    pub modified_text: String,
    /// 磁盘上还在不在
    pub exists: bool,
}

impl BoardDoc {
    /// 这篇稿子此刻能不能被拖动 / 调序：缺失文件不能。
    pub fn movable(&self) -> bool {
        self.exists
    }
}

/// 面板里的一行回执（成功或失败都留着，下一次动作或关闭才换掉）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardNote {
    pub text: String,
    pub error: bool,
}

/// 刚做过的一次调整的反向目标（一步撤销用）：把 `rel` 挪回 `gap`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardUndo {
    pub rel: String,
    pub gap: usize,
}

/// 正在拖拽的卡片：上一帧算出的落点（仅同父级时 `target` 才有值）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardDrag {
    pub rel: String,
    pub target: Option<(String, DropSide)>,
    pub cross_parent: bool,
    /// Folder card currently hovered as an "inside" destination (outline + inner accent bar).
    pub folder_target: Option<String>,
}

/// 插入在目标卡片的前缘（左半）还是后缘（右半）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropSide {
    Before,
    After,
}

/// 拖拽落点解析的结果（纯函数输出）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropHit {
    None,
    Card { rel: String, side: DropSide, same_parent: bool },
}

/// `board_move_doc` 的目标：放在某张同父级卡片之前 / 之后，或同级卡片序列的第 `gap` 个卡位之前。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardTarget {
    Before(String),
    After(String),
    /// `gap` 按**移动前**的同级卡片序列计，取值 `0..=同级卡片数`；`0` = 最前，`n` = 最后。
    Index(usize),
}

/// 同父级重排的纯计算结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveOutcome {
    Move { order: Vec<String>, new_pos: usize },
    /// 目标位置就是原位（或拖到自己身上）
    Unchanged,
    /// 目标卡片不在这个父级的同级名单里
    CrossParent,
    NotFound,
    OutOfRange,
}

/// 面板这一帧画出来的热区（用例 / 截图脚本按它点）。
#[derive(Debug, Clone)]
pub struct BoardHits {
    pub panel: Rect,
    pub close: Rect,
    pub tab_cards: Rect,
    pub tab_outline: Rect,
    /// 主按钮「打开文档」
    pub open: Rect,
    pub move_up: Rect,
    pub move_down: Rect,
    pub undo: Rect,
    /// 显示方式/筛选胶囊、文件夹返回上级、面包屑文本区域。
    pub display_flat: Rect,
    pub display_folders: Rect,
    pub filter_all: Rect,
    pub filter_favorites: Rect,
    pub back: Rect,
    pub breadcrumb: Rect,
    /// 这一帧真正画出来的文件夹卡：(目录相对路径, 矩形)。
    pub folders: Vec<(String, Rect)>,
    /// 已收藏文档卡的星标区域：(rel, 星标包围盒)。
    pub stars: Vec<(String, Rect)>,
    /// 文档右键菜单面板与可点项。
    pub menu: Rect,
    pub menu_items: Vec<(BoardMenuAction, Rect)>,
    /// 这一帧真正画出来的卡片：(rel, 矩形)，只含可见的几行
    pub cards: Vec<(String, Rect)>,
    /// 这一帧真正画出来的大纲行：(rel, 矩形)，只含可见的几行
    pub rows: Vec<(String, Rect)>,
}

impl Default for BoardHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            tab_cards: Rect::NOTHING,
            tab_outline: Rect::NOTHING,
            open: Rect::NOTHING,
            move_up: Rect::NOTHING,
            move_down: Rect::NOTHING,
            undo: Rect::NOTHING,
            display_flat: Rect::NOTHING, display_folders: Rect::NOTHING, filter_all: Rect::NOTHING, filter_favorites: Rect::NOTHING,
            back: Rect::NOTHING, breadcrumb: Rect::NOTHING, folders: Vec::new(), stars: Vec::new(), menu: Rect::NOTHING, menu_items: Vec::new(),
            cards: Vec::new(),
            rows: Vec::new(),
        }
    }
}

impl BoardHits {
    pub fn card_of(&self, rel: &str) -> Option<Rect> {
        self.cards.iter().find(|(r, _)| r == rel).map(|(_, rect)| *rect)
    }
    pub fn row_of(&self, rel: &str) -> Option<Rect> {
        self.rows.iter().find(|(r, _)| r == rel).map(|(_, rect)| *rect)
    }
}

/// 卡片墙 + 大纲表的全部状态。挂在 `OrditexApp::board` 上，由 `ui/corkboard.rs` 读写。
#[derive(Debug, Clone, Default)]
pub struct BoardState {
    /// 缓存是按哪个工程根建的
    pub root: Option<PathBuf>,
    /// manifest 指纹（见 `board_signature`）
    pub sig: Option<u64>,
    /// 非归档文档，严格按 manifest（Binder）先序；打开 / 变化时重建
    pub docs: Vec<BoardDoc>,
    pub view: BoardView,
    /// 选中卡 / 行的 rel（跨视图共用）
    pub selected: Option<String>,
    /// 上一帧面板是否开着（识别外部直接把 `board_open` 置真的打开动作）
    pub was_open: bool,
    pub hits: BoardHits,
    /// 正在拖拽（上一帧的落点）
    pub drag: Option<BoardDrag>,
    /// 面板里最后一行的回执（已调整顺序 / 只能同一文件夹 / 写盘失败…）
    pub notice: Option<BoardNote>,
    /// 一步撤销：刚挪动的文档与它要回去的卡位
    pub undo_move: Option<BoardUndo>,
    /// 下一帧把选中项滚进视野（打开、切视图、方向键走到屏外时置真）
    pub reveal_selected: bool,
    /// 文件夹卡缓存（包括空文件夹，manifest 顺序）。
    pub folders: Vec<BoardFolder>,
    /// 卡片显示方式（平铺/文件夹）与筛选（全部/仅收藏）；会话状态，工程切换重置。
    pub display: BoardDisplay,
    pub filter: BoardFilter,
    /// 文件夹模式当前所在目录（工程相对路径；根=""）；重进卡片或切显示方式时复位根。
    pub folder_path: String,
    /// 文档卡右键菜单（纸墨 L3），None=关闭。
    pub menu: Option<BoardContextMenu>,
    /// ---- 大纲虚拟化（每帧由 draw 写回；用例直接读）----
    /// 这一帧真正绘制的大纲行数
    pub outline_painted: usize,
    /// 这一帧 show_rows 给出的可见行区间 `[start, end)`
    pub outline_range: Option<(usize, usize)>,
    /// 上一帧大纲滚动区的纵向偏移
    pub outline_offset: f32,
    /// 上一帧大纲滚动区的视口高度
    pub outline_view_h: f32,
    /// 下一帧把大纲直接滚到某个偏移（显式滚动 / 键盘揭示）
    pub outline_scroll_to: Option<f32>,
    /// ---- 卡片墙虚拟化 ----
    /// 这一帧真正绘制的卡片数
    pub cards_painted: usize,
    /// 这一帧绘制的卡片下标区间 `[lo, hi)`
    pub card_range: Option<(usize, usize)>,
    pub cards_offset: f32,
    pub cards_view_h: f32,
    pub cards_scroll_to: Option<f32>,
    /// 上一帧卡片网格的列数（按面板宽自适应）
    pub grid_cols: usize,
}

// ============================================================ 纯函数：版式 / 文案 / 时间

/// 给定卡片区宽度，自动算列数：够宽就 4 列，窄下来 3/2/1 列（卡片不小于 [`CARD_MIN_W`]）。
pub fn columns_for(content_w: f32) -> usize {
    if content_w <= 0.0 {
        return 1;
    }
    let n = ((content_w + GRID_GAP) / (CARD_MIN_W + GRID_GAP)).floor();
    (n as i32).clamp(1, 6) as usize
}

/// 给定列数与内容宽，单张卡片的宽度（列宽均分）。
pub fn card_width(content_w: f32, cols: usize) -> f32 {
    let cols = cols.max(1) as f32;
    ((content_w - GRID_GAP * (cols - 1.0)) / cols).max(80.0)
}

/// 大纲四列的横向排版（相对行左缘的偏移）。列与列之间只靠留白分开，没有竖线。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlineCols {
    /// 状态记号圆心 x
    pub mark_x: f32,
    /// 标题左缘 x（批校记号右侧的页边槽之后）
    pub title_x: f32,
    /// 标题可用宽
    pub title_w: f32,
    /// 字数一列右对齐的右缘 x
    pub words_right: f32,
    /// 状态文字左缘 x
    pub status_x: f32,
    /// 修改时间左缘 x
    pub time_x: f32,
}

pub fn outline_columns(row_w: f32) -> OutlineCols {
    let row_w = row_w.max(160.0);
    // 窄窗（<500）把三列数字栏收窄一点，把宽度让给标题
    let (time_w, status_w, words_w, gap) = if row_w >= 500.0 {
        (122.0, 60.0, 88.0, 14.0)
    } else {
        (112.0, 56.0, 74.0, 10.0)
    };
    let time_x = row_w - OUTLINE_RIGHT_PAD - time_w;
    let status_x = time_x - gap - status_w;
    let words_right = status_x - gap;
    let title_end = words_right - words_w - OUTLINE_TITLE_GAP;
    let title_w = (title_end - OUTLINE_TITLE_X).max(40.0);
    OutlineCols {
        mark_x: OUTLINE_MARK_X,
        title_x: OUTLINE_TITLE_X,
        title_w,
        words_right,
        status_x,
        time_x,
    }
}

/// 虚拟化窗口的纯计算（与 `show_rows` 同一口径，方便单测）：
/// 给定滚动偏移、视口高、固定行高与总行数，返回实际该画的行区间 `[start, end)`。
pub fn visible_row_window(scroll_top: f32, view_h: f32, row_h: f32, total: usize) -> (usize, usize) {
    if total == 0 || row_h <= 0.0 || view_h <= 0.0 {
        return (0, 0);
    }
    let top = scroll_top.max(0.0);
    let start = ((top / row_h).floor() as usize).min(total);
    let end = (((top + view_h) / row_h).ceil() as usize).clamp(start, total);
    (start, end)
}

/// 把选中项滚进视野所需的新偏移：已经在窗口里 → `None`；否则贴着上缘或下缘对齐。
pub fn reveal_offset(current: f32, item_top: f32, item_bottom: f32, view_h: f32, max_scroll: f32) -> Option<f32> {
    let max_scroll = max_scroll.max(0.0);
    if view_h <= 0.0 {
        return Some(item_top.clamp(0.0, max_scroll));
    }
    let current = current.clamp(0.0, max_scroll);
    if item_top < current {
        Some(item_top.clamp(0.0, max_scroll))
    } else if item_bottom > current + view_h {
        Some((item_bottom - view_h).clamp(0.0, max_scroll))
    } else {
        None
    }
}

/// 拖拽落点：指针落在哪张卡上、插在它前缘还是后缘、是不是同一个父文件夹。
///
/// `cards` 是本帧画出来的卡片 `(rel, parent, rect)`（按网格顺序）。被拖的卡片自身不算落点；
/// 卡缝 / 行缝里的指针按「扩半条缝后最近中心」归属到相邻卡片，落点不要求精准压在卡上。
pub fn resolve_drop(pointer: Pos2, dragged: &str, dragged_parent: &str, cards: &[(String, String, Rect)]) -> DropHit {
    if let Some((_, _, rect)) = cards.iter().find(|(rel, _, _)| rel == dragged) {
        if rect.contains(pointer) {
            return DropHit::None;
        }
    }
    let mut best: Option<(&str, &str, Rect)> = None;
    let mut best_d = f32::INFINITY;
    for (rel, parent, rect) in cards {
        if rel == dragged {
            continue;
        }
        if rect.expand(GRID_GAP * 0.5).contains(pointer) {
            let d = rect.center().distance(pointer);
            if d < best_d {
                best_d = d;
                best = Some((rel.as_str(), parent.as_str(), *rect));
            }
        }
    }
    let Some((rel, parent, rect)) = best else {
        return DropHit::None;
    };
    let side = if pointer.x < rect.center().x { DropSide::Before } else { DropSide::After };
    DropHit::Card { rel: rel.to_string(), side, same_parent: parent == dragged_parent }
}

/// 同父级重排的纯计算。`siblings` 是该父级下按 manifest 顺序排列的文档 rel（含缺失，不含归档）。
///
/// - `Before(t)`：插到同级的 `t` 之前（`t` 不在 `siblings` 里 → [`MoveOutcome::CrossParent`]）
/// - `After(t)`：插到同级的 `t` 之后
/// - `Index(gap)`：插到移动前序列的第 `gap` 个卡位之前（`0..=n`）
///
/// 原位不动（含拖到自己前后）返回 [`MoveOutcome::Unchanged`]；`gap > n` 返回 `OutOfRange`。
pub fn plan_move(siblings: &[String], rel_from: &str, target: &BoardTarget) -> MoveOutcome {
    let Some(from) = siblings.iter().position(|r| r == rel_from) else {
        return MoveOutcome::NotFound;
    };
    let n = siblings.len();
    let gap = match target {
        BoardTarget::Before(t) => match siblings.iter().position(|r| r == t) {
            Some(i) => i,
            None => return MoveOutcome::CrossParent,
        },
        BoardTarget::After(t) => match siblings.iter().position(|r| r == t) {
            Some(i) => i + 1,
            None => return MoveOutcome::CrossParent,
        },
        BoardTarget::Index(g) => *g,
    };
    if gap > n {
        return MoveOutcome::OutOfRange;
    }
    // gap 是「移动前」的卡位：在 from 之后插入时要扣掉被抽走的那一格
    let new_pos = if gap > from { gap - 1 } else { gap };
    if new_pos == from {
        return MoveOutcome::Unchanged;
    }
    let mut order = siblings.to_vec();
    let item = order.remove(from);
    order.insert(new_pos, item);
    MoveOutcome::Move { order, new_pos }
}

/// 选中的文档此刻能不能朝 `dir`（-1 上 / +1 下）挪一格：要存在、且同级里还有位置。
pub fn can_move(docs: &[BoardDoc], selected: Option<&str>, dir: i32) -> bool {
    let Some(rel) = selected else { return false };
    let Some(d) = docs.iter().find(|d| d.rel == rel) else { return false };
    if !d.movable() {
        return false;
    }
    let sibs: Vec<&BoardDoc> = docs.iter().filter(|x| x.parent == d.parent).collect();
    let Some(pos) = sibs.iter().position(|x| x.rel == rel) else { return false };
    if dir < 0 {
        pos > 0
    } else {
        pos + 1 < sibs.len()
    }
}

/// 千分位：`1234` → `1,234`。
pub fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 字数文案：中文 `1,234 字`，英文 `1,234 words` / `1 word`；不知道（没读正文且 manifest 也没缓存）→ `—`。
pub fn words_text(words: u32, measured: bool, zh: bool) -> String {
    if !measured && words == 0 {
        return "—".to_string();
    }
    if zh {
        format!("{} 字", thousands(words))
    } else if words == 1 {
        "1 word".to_string()
    } else {
        format!("{} words", thousands(words))
    }
}

/// 状态列文字：三态 → 草稿 / 修订 / 定稿（Draft / Revising / Final）；没设 → `—`。
pub fn status_text(status: Option<DocStatus>, zh: bool) -> String {
    match status {
        Some(s) => s.label(zh).to_string(),
        None => "—".to_string(),
    }
}

/// Unix 秒（UTC）→ 本地 `YYYY-MM-DD HH:MM`（UTC+8 近似，与 `history::format_snapshot_time` 同口径）。
pub fn format_mtime(secs: i64) -> String {
    let local = secs.saturating_add(LOCAL_OFFSET_SECS);
    let ld = local.div_euclid(86_400);
    let sod = local.rem_euclid(86_400);
    let (y, m, d) = orditex_store::clock::civil_from_days(ld);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", sod / 3600, (sod % 3600) / 60)
}


// ============================================================ 纯函数：摘要 / 名称

/// 取前 `max_chars` 个字符；被截断时补省略号（按字符边界切，绝不切坏多字节）。
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (n, ch) in s.chars().enumerate() {
        if n >= max_chars {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('…');
            return out;
        }
        out.push(ch);
    }
    out
}

/// 空白归一（换行 / 连续空格并成一个空格）+ 截断。manifest 里手写的摘要走这里。
pub fn excerpt(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

/// 正文回退摘要：跳过 YAML front matter、空行、代码围栏、分隔线；去掉标题 `#` / 引用 `>` /
/// 列表记号；与文档标题相同的那个标题行不重复放进摘要；合并成一行后截断。
pub fn synopsis_from_body(body: &str, title: &str, max_chars: usize) -> String {
    let title_t = title.trim();
    let mut parts: Vec<String> = Vec::new();
    let mut total = 0usize;
    let mut first_line = true;
    let mut in_front = false;
    let mut in_code = false;
    for raw in body.lines() {
        let mut line = raw.trim();
        if first_line {
            first_line = false;
            if line == "---" {
                in_front = true;
                continue;
            }
        }
        if in_front {
            if line == "---" || line == "..." {
                in_front = false;
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) {
            continue;
        }
        let mut was_heading = false;
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let rest = &line[hashes..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                line = rest.trim_start();
                was_heading = true;
            }
        }
        // 引用 / 无序列表 / 有序列表前缀（可叠加）剥掉
        loop {
            let before = line;
            if let Some(r) = line.strip_prefix('>') {
                line = r.trim_start();
            }
            let mut stripped = false;
            for m in ["- ", "* ", "+ "] {
                if let Some(r) = line.strip_prefix(m) {
                    line = r.trim_start();
                    stripped = true;
                }
            }
            if !stripped {
                let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
                if (1..=3).contains(&digits) {
                    let rest = &line[digits..];
                    if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                        line = r.trim_start();
                    }
                }
            }
            if line == before {
                break;
            }
        }
        if line.is_empty() {
            continue;
        }
        if was_heading {
            let heading = line.trim_end_matches(|c: char| c == '#' || c == ' ').trim();
            if heading == title_t {
                continue;
            }
        }
        parts.push(line.to_string());
        total += line.chars().count() + 1;
        if total > max_chars + 24 {
            break;
        }
    }
    let joined = parts.join(" ");
    let collapsed = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, max_chars)
}

/// 产品简化批三：从**实际正文**提取卡片预览（多行开头摘录）。
///
/// 与旧 `synopsis_from_body`（压成一行、给元数据当回退）不同：这里保留文本自身的换行，
/// 最多取 [`BODY_PREVIEW_MAX_LINES`] 个非空文本行、最多 [`BODY_PREVIEW_MAX_CHARS`] 个字符；
/// 超出任一项都在末尾补 `…`。只做最小排版清理：跳过 YAML front matter、代码围栏、分隔线；
/// 去掉标题 `#` / 引用 `>` / 列表记号；与文档标题相同的标题行不重复进预览。
/// 清理后没有任何正文 → 返回空串（卡片显示空文档空态）。这是卡片唯一显示的摘录来源，绝不再优先 manifest synopsis。
pub fn body_preview_from_body(body: &str, title: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let title_t = title.trim();
    let mut lines: Vec<String> = Vec::new();
    let mut first_line = true;
    let mut in_front = false;
    let mut in_code = false;
    for raw in body.lines() {
        let mut line = raw.trim();
        if first_line {
            first_line = false;
            if line == "---" {
                in_front = true;
                continue;
            }
        }
        if in_front {
            if line == "---" || line == "..." {
                in_front = false;
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) {
            continue;
        }
        let mut was_heading = false;
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let rest = &line[hashes..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                line = rest.trim_start();
                was_heading = true;
            }
        }
        loop {
            let before = line;
            if let Some(r) = line.strip_prefix('>') {
                line = r.trim_start();
            }
            let mut stripped = false;
            for m in ["- ", "* ", "+ "] {
                if let Some(r) = line.strip_prefix(m) {
                    line = r.trim_start();
                    stripped = true;
                }
            }
            if !stripped {
                let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
                if (1..=3).contains(&digits) {
                    let rest = &line[digits..];
                    if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                        line = r.trim_start();
                    }
                }
            }
            if line == before {
                break;
            }
        }
        if line.is_empty() {
            continue;
        }
        if was_heading {
            let heading = line.trim_end_matches(|c: char| c == '#' || c == ' ').trim();
            if heading == title_t {
                continue;
            }
        }
        lines.push(line.to_string());
        // 只留前几行；多收一行就足以知道「后面还有」，不再清理整篇正文。
        if lines.len() > BODY_PREVIEW_MAX_LINES {
            break;
        }
    }
    let joined_lines: Vec<&str> = lines.iter().take(BODY_PREVIEW_MAX_LINES).map(|s| s.as_str()).collect();
    let mut out = joined_lines.join("\n");
    let more = lines.len() > BODY_PREVIEW_MAX_LINES || out.chars().count() > max_chars;
    if out.chars().count() > max_chars {
        out = truncate_chars(&out, max_chars);
    } else if more {
        out.push('…');
    }
    out
}

/// 空文档空态（正文读到了，但清理后没有任何可预览的正文）。
pub fn empty_preview_text(zh: bool) -> &'static str {
    if zh { "（空文档）" } else { "(Empty document)" }
}

/// 未能预览正文的说明（文件存在但超过 4 MiB 预览上限 / 读取失败）。
pub fn unavailable_preview_text(zh: bool) -> &'static str {
    if zh { "（文档较大，暂不预览正文）" } else { "(Document too large to preview)" }
}

/// 卡片正文区的占位文案：空文档 → 空态；存在但没读到正文 → 较大未预览；缺失 / 已有正文 → 不占位。
pub fn preview_placeholder(d: &BoardDoc, zh: bool) -> Option<&'static str> {
    if !d.exists {
        return None;
    }
    if d.body_loaded {
        if d.body_preview.is_empty() {
            Some(empty_preview_text(zh))
        } else {
            None
        }
    } else {
        Some(unavailable_preview_text(zh))
    }
}

/// 卡片摘要的来源选择：manifest 的 synopsis 优先；没有（或全空白）才看正文回退。
/// 返回 `(摘要文本, 是否来自正文)`；两处都没有 → `("", false)`。
pub fn board_synopsis(meta_synopsis: &str, body: Option<&str>, title: &str) -> (String, bool) {
    if !meta_synopsis.trim().is_empty() {
        return (excerpt(meta_synopsis, MANIFEST_SYNOPSIS_MAX), false);
    }
    if let Some(b) = body {
        let s = synopsis_from_body(b, title, BODY_SYNOPSIS_MAX);
        if !s.is_empty() {
            return (s, true);
        }
    }
    (String::new(), false)
}

pub fn missing_text(zh: bool) -> &'static str {
    if zh {
        "缺失"
    } else {
        "Missing"
    }
}

/// 卡片读屏名字：标题 + 字数（或缺失）+ 卷名。产品简化批三：不再念草稿/修订/定稿状态。
pub fn card_a11y_name(d: &BoardDoc, zh: bool) -> String {
    let sep = if zh { "，" } else { ", " };
    let mut parts: Vec<String> = vec![d.title.clone()];
    if d.exists {
        parts.push(words_text(d.words, d.words_measured, zh));
    } else {
        parts.push(missing_text(zh).to_string());
    }
    if !d.volume.is_empty() {
        parts.push(if zh { format!("卷：{}", d.volume) } else { format!("Volume: {}", d.volume) });
    }
    parts.join(sep)
}

/// 旧大纲行的读屏名字（大纲 UI 已撤，仅兼容保留）：标题 + 字数（或缺失）+ 修改时间，不含状态词。
#[allow(dead_code)]
pub fn row_a11y_name(d: &BoardDoc, zh: bool) -> String {
    let sep = if zh { "，" } else { ", " };
    let mut parts: Vec<String> = vec![d.title.clone()];
    if d.exists {
        parts.push(words_text(d.words, d.words_measured, zh));
        parts.push(if zh {
            format!("修改于 {}", d.modified_text)
        } else {
            format!("Modified {}", d.modified_text)
        });
    } else {
        parts.push(missing_text(zh).to_string());
    }
    parts.join(sep)
}

// ============================================================ 文案（中英两套，纯函数，用例直接钉）

pub fn title_text(zh: bool) -> &'static str {
    if zh {
        "卡片"
    } else {
        "Corkboard"
    }
}

pub fn close_a11y(zh: bool) -> &'static str {
    if zh {
        "返回正文"
    } else {
        "Back to editor"
    }
}

pub fn tab_list_name(zh: bool) -> &'static str {
    if zh {
        "视图"
    } else {
        "View"
    }
}

pub fn open_label(zh: bool) -> &'static str {
    if zh {
        "打开文档"
    } else {
        "Open document"
    }
}

pub fn move_up_label(zh: bool) -> &'static str {
    if zh {
        "前移"
    } else {
        "Move up"
    }
}

pub fn move_down_label(zh: bool) -> &'static str {
    if zh {
        "后移"
    } else {
        "Move down"
    }
}

pub fn undo_label(zh: bool) -> &'static str {
    if zh {
        "撤销"
    } else {
        "Undo"
    }
}

pub fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "卡片只在工程里可用",
            "先打开或新建一个工程。",
        )
    } else {
        (
            "Corkboard only works inside a project",
            "Open or create a project first.",
        )
    }
}

pub fn empty_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "还没有文档",
            "在 Binder 中新建或导入文档。",
        )
    } else {
        (
            "No documents yet",
            "Create or import a document in the Binder.",
        )
    }
}

pub fn all_archived_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        (
            "稿子都已归档",
            "在归档区选择「还原到原位置」。",
        )
    } else {
        (
            "All documents are archived",
            "Restore a document from the archive.",
        )
    }
}

pub fn all_missing_copy(zh: bool) -> &'static str {
    if zh {
        "稿件不在磁盘上：请检查工程文件夹。"
    } else {
        "Documents are missing from disk. Check the project folder."
    }
}

pub fn hint_text(view: BoardView, zh: bool) -> &'static str {
    match (view, zh) {
        (BoardView::Corkboard, true) => "拖动或 Alt+↑↓ 调序 · Enter 打开 · Esc 返回",
        (BoardView::Corkboard, false) => "Drag or Alt+↑/↓ to reorder · Enter opens · Esc returns",
        // 大纲已撤：旧 BoardView::Outliner 仅兼容枚举，不再有 UI；文案与卡片一致（永不绘制）。
        (BoardView::Outliner, true) => "拖动或 Alt+↑↓ 调序 · Enter 打开 · Esc 返回",
        (BoardView::Outliner, false) => "Drag or Alt+↑/↓ to reorder · Enter opens · Esc returns",
    }
}

pub fn drag_hint_text(zh: bool) -> &'static str {
    if zh {
        "拖到同一文件夹的卡片上调序"
    } else {
        "Drop on another card in the same folder to reorder"
    }
}

pub fn drag_cross_hint(zh: bool) -> &'static str {
    if zh {
        "只能在同一文件夹内调整顺序"
    } else {
        "Reorder works within one folder only"
    }
}

pub fn move_success_toast(zh: bool) -> &'static str {
    if zh {
        "已调整顺序"
    } else {
        "Order updated"
    }
}

pub fn undo_toast(zh: bool) -> &'static str {
    if zh {
        "已撤销调整"
    } else {
        "Move undone"
    }
}

pub fn move_success_note(zh: bool, pos: usize, total: usize) -> String {
    if zh {
        format!("已调整顺序：现在是第 {pos} 位（同一文件夹共 {total} 篇）")
    } else {
        format!("Order updated: now at position {pos} of {total} in this folder")
    }
}

pub fn cross_parent_note(zh: bool) -> &'static str {
    if zh {
        "只能在同一文件夹（同一父级）内调整顺序；跨文件夹的拖拽没有生效，顺序未改动。"
    } else {
        "Only documents in the same folder can be reordered. Nothing was changed across folders."
    }
}

pub fn missing_move_note(zh: bool) -> &'static str {
    if zh {
        "这篇稿子不在磁盘上（缺失），不能调整顺序。"
    } else {
        "This file is missing from disk, so it can't be reordered."
    }
}

pub fn not_found_move_note(zh: bool) -> &'static str {
    if zh {
        "找不到要调整的稿子：工程可能刚被改过。关掉面板重新打开再试。"
    } else {
        "That document can't be found. The project may have changed; close the panel and open it again."
    }
}

pub fn save_fail_note(zh: bool, err: &str) -> String {
    if zh {
        format!("没有写回工程：{err}。project.json 没有写成，顺序已恢复；检查它是否只读或被占用后再试。")
    } else {
        format!("Could not save the order: {err}. project.json was not written and the order was rolled back. Check that it is writable, then try again.")
    }
}

pub fn cannot_open_missing_note(zh: bool, title: &str) -> String {
    if zh {
        format!("打不开《{title}》：文件不在磁盘上（缺失）。检查工程文件夹，或把文件放回原处。")
    } else {
        format!("Can't open \"{title}\": the file is missing from disk. Check the project folder or put the file back.")
    }
}

pub fn cannot_open_note(zh: bool, title: &str) -> String {
    if zh {
        format!("打不开《{title}》：文件可能被占用、没有读取权限或编码无法识别。")
    } else {
        format!("Can't open \"{title}\": it may be locked, unreadable, or in an unsupported encoding.")
    }
}

// ============================================================ 收集 / 签名

fn is_skipped_dir(path: &str) -> bool {
    path == ".orditex" || path.starts_with(".orditex/") || path == "out" || path.starts_with("out/")
}

/// 按 manifest（Binder）先序收集文档。只读一次盘：字数、正文回退摘要、修改时间都在这里算好。
///
/// - 跳过 `.orditex/`、`out/`、归档（`meta.archived` 或归档路径）与外部资源；
/// - 缺失文件保留（`exists=false`），字数退到 manifest 缓存、摘要只用 manifest 的；
/// - 超过 4 MiB 的正文不读（与 `orditex_store` 的计字上限一致），只用 manifest 的字数缓存与摘要。
pub fn collect_docs(project: &Project) -> Vec<BoardDoc> {
    fn walk(project: &Project, nodes: &[ManifestNode], parent: &str, volume: &str, out: &mut Vec<BoardDoc>) {
        for n in nodes {
            if n.meta.archived || is_skipped_dir(&n.path) {
                continue;
            }
            match n.kind {
                NodeKind::Folder => {
                    let top = if volume.is_empty() {
                        if n.title.is_empty() {
                            orditex_store::project::title_of(&n.path)
                        } else {
                            n.title.clone()
                        }
                    } else {
                        volume.to_string()
                    };
                    walk(project, &n.children, &n.path, &top, out);
                }
                NodeKind::Doc => {
                    let title = if n.title.is_empty() {
                        orditex_store::project::title_of(&n.path)
                    } else {
                        n.title.clone()
                    };
                    let mut exists = false;
                    let mut secs: Option<i64> = None;
                    let mut words = n.meta.words;
                    let mut words_measured = false;
                    let mut body: Option<String> = None;
                    if let Ok(abs) = project.doc_path(&n.path) {
                        if let Ok(md) = std::fs::metadata(&abs) {
                            if md.is_file() {
                                exists = true;
                                secs = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
                                if md.len() <= orditex_store::project::COUNT_WORDS_LIMIT {
                                    match project.read_doc(&n.path) {
                                        Ok(dt) => {
                                            words = count_words(&dt.text);
                                            words_measured = true;
                                            body = Some(dt.text);
                                        }
                                        Err(_) => {
                                            exists = false;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let (synopsis, synopsis_from_body) = board_synopsis(n.meta.synopsis_text(), body.as_deref(), &title);
                    // 产品简化批三：卡片预览只认**实际正文**（读到的 <=4MiB 文本）；synopsis/元数据不再决定卡片显示什么。
                    let body_loaded = body.is_some();
                    let body_preview = body
                        .as_deref()
                        .map(|b| body_preview_from_body(b, &title, BODY_PREVIEW_MAX_CHARS))
                        .unwrap_or_default();
                    let modified = if exists { secs } else { None };
                    out.push(BoardDoc {
                        rel: n.path.clone(),
                        title,
                        parent: parent.to_string(),
                        volume: volume.to_string(),
                        synopsis,
                        synopsis_from_body,
                        body_preview,
                        body_loaded,
                        status: n.meta.doc_status(),
                        words,
                        words_measured: words_measured && exists,
                        modified,
                        modified_text: modified.map(format_mtime).unwrap_or_else(|| "—".to_string()),
                        exists,
                    });
                }
                NodeKind::External => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(project, &project.manifest().roots, "", "", &mut out);
    out
}

/// 收集工程内普通文件夹（含空文件夹；跳过归档 / `.orditex` / `out`），manifest 先序。
pub fn collect_folders(project: &Project) -> Vec<BoardFolder> {
    fn walk(nodes: &[ManifestNode], parent: &str, out: &mut Vec<BoardFolder>) {
        for n in nodes {
            if n.meta.archived || is_skipped_dir(&n.path) { continue; }
            if n.kind == NodeKind::Folder {
                let title = if n.title.is_empty() { orditex_store::project::title_of(&n.path) } else { n.title.clone() };
                out.push(BoardFolder { rel: n.path.clone(), title, parent: parent.to_string() });
                walk(&n.children, &n.path, out);
            }
        }
    }
    let mut out = Vec::new(); walk(&project.manifest().roots, "", &mut out); out
}
/// 过滤后的显示文档（保持原 manifest 顺序）：仅收藏时只留收藏路径。
pub fn displayed_doc_indices(docs: &[BoardDoc], display: BoardDisplay, folder: &str, filter: BoardFilter, favorites: &std::collections::HashSet<String>) -> Vec<usize> {
    docs.iter().enumerate().filter(|(_, d)| {
        if filter == BoardFilter::Favorites && !favorites.contains(&d.rel) { return false; }
        if display == BoardDisplay::Folders { return d.parent == folder; }
        true
    }).map(|(i, _)| i).collect()
}
/// 某文件夹子树内可见文档数（含子文件夹；仅收藏时只数收藏）。
pub fn folder_doc_count(folder: &str, docs: &[BoardDoc], filter: BoardFilter, favorites: &std::collections::HashSet<String>) -> usize {
    docs.iter().filter(|d| (d.parent == folder || d.parent.starts_with(&format!("{folder}/"))) && (filter != BoardFilter::Favorites || favorites.contains(&d.rel))).count()
}
/// 文件夹卡列表：root/当前目录的直接子文件夹；仅收藏时只留有收藏文档的子树文件夹（空文件夹在仅收藏下隐藏）。
pub fn displayed_folders(folders: &[BoardFolder], docs: &[BoardDoc], display: BoardDisplay, folder: &str, filter: BoardFilter, favorites: &std::collections::HashSet<String>) -> Vec<BoardFolder> {
    if display != BoardDisplay::Folders { return Vec::new(); }
    folders.iter().filter(|f| f.parent == folder && (filter != BoardFilter::Favorites || folder_doc_count(&f.rel, docs, filter, favorites) > 0)).cloned().collect()
}
/// 当前目录面包屑标题（根为 [全部]，逐级直属文件夹名）。
pub fn folder_breadcrumb(folders: &[BoardFolder], folder: &str, zh: bool) -> Vec<String> {
    let mut out = vec![if zh { "全部".to_string() } else { "All".to_string() }];
    if folder.is_empty() { return out; }
    let mut chain = Vec::new(); let mut cur = folder.to_string();
    loop {
        if let Some(f) = folders.iter().find(|f| f.rel == cur) { chain.push(f.title.clone()); if f.parent.is_empty() { break; } cur = f.parent.clone(); } else { break; }
    }
    chain.reverse(); out.extend(chain); out
}

/// manifest 里登记过的文档总数（含归档）——用来区分「空工程」与「稿子都归档了」。
pub fn manifest_doc_count(project: &Project) -> usize {
    fn count(nodes: &[ManifestNode]) -> usize {
        nodes
            .iter()
            .map(|n| (if n.kind == NodeKind::Doc { 1 } else { 0 }) + count(&n.children))
            .sum()
    }
    count(&project.manifest().roots)
}

/// 缓存指纹：根 + 每个节点的结构、标题与展示相关元数据（状态 / 摘要 / 卷线 / 字数 / 归档）
/// + **每篇正文文件的长度与修改时间**。批三起卡片预览来自实际正文：稿子在卡片墙开着时被改写/保存，
/// 指纹变化 → `board_sync(false)` 自动重收摘录（仍只在变化时读盘，平时只做哈希）。
fn board_signature(project: &Project) -> u64 {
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
            n.meta.locked.hash(h);
            n.meta.status.hash(h);
            n.meta.synopsis.hash(h);
            n.meta.label.hash(h);
            n.meta.keywords.hash(h);
            n.meta.words.hash(h);
            n.children.len().hash(h);
            walk(&n.children, h);
        }
    }
    fn stamps(project: &Project, nodes: &[ManifestNode], h: &mut impl Hasher) {
        for n in nodes {
            if n.kind == NodeKind::Doc && !n.meta.archived && !is_skipped_dir(&n.path) {
                n.path.hash(h);
                match project.doc_path(&n.path).ok().and_then(|abs| std::fs::metadata(abs).ok()) {
                    Some(md) if md.is_file() => {
                        1u8.hash(h);
                        md.len().hash(h);
                        match md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
                            Some(d) => (1u8, d.as_secs(), d.subsec_nanos()).hash(h),
                            None => 0u8.hash(h),
                        }
                    }
                    _ => 0u8.hash(h),
                }
            }
            stamps(project, &n.children, h);
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    project.root().hash(&mut h);
    walk(&project.manifest().roots, &mut h);
    stamps(project, &project.manifest().roots, &mut h);
    h.finish()
}


// ============================================================ manifest 写回小工具

fn children_mut<'a>(nodes: &'a mut Vec<ManifestNode>, parent: &str) -> Option<&'a mut Vec<ManifestNode>> {
    if parent.is_empty() {
        return Some(nodes);
    }
    for n in nodes.iter_mut() {
        if n.path == parent {
            return Some(&mut n.children);
        }
        if let Some(v) = children_mut(&mut n.children, parent) {
            return Some(v);
        }
    }
    None
}

/// 把 `parent` 下面的文档节点按 `order` 重排。只挪文档节点占的槽位：文件夹、外部资源、
/// 归档节点留在原位；归档文档不占槽位也不参与排序。纯内存操作，写盘由调用方 `save_if_dirty`。
fn apply_sibling_order(manifest: &mut ProjectManifest, parent: &str, order: &[String]) -> Result<(), String> {
    let children = children_mut(&mut manifest.roots, parent).ok_or_else(|| "the parent folder is gone".to_string())?;
    let slots: Vec<usize> = children
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == NodeKind::Doc && !c.meta.archived && !is_skipped_dir(&c.path))
        .map(|(i, _)| i)
        .collect();
    if slots.len() != order.len() {
        return Err("the manifest changed underneath the board".to_string());
    }
    let mut nodes: HashMap<String, ManifestNode> = HashMap::new();
    for &i in &slots {
        nodes.insert(children[i].path.clone(), children[i].clone());
    }
    for (slot, rel) in slots.iter().zip(order.iter()) {
        let node = nodes.remove(rel).ok_or_else(|| "a sibling is missing from the manifest".to_string())?;
        children[*slot] = node;
    }
    Ok(())
}

// ============================================================ OrditexApp 上的入口与动作

impl OrditexApp {
    /// 打开卡片与大纲面板（菜单 / 命令面板 / 快捷键 / 用例都走这里）。
    /// 重建缓存（只读一遍盘），并把选中项落在当前活动文档上（不在清单里就选第一篇）。
    pub fn board_open_panel(&mut self) {
        // Entering the cards view is an explicit refresh point (no timer): reconcile external additions/deletions
        // with the manifest first, so a folder deleted in Explorer cannot linger as a ghost card.
        if self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder {
            crate::sidebar::actions::refresh_board_from_disk(self);
        }
        self.board_open = true;
        self.board.was_open = true;
        // 产品简化批三：只有卡片墙；旧的大纲枚举即使被外部写入也强制落回 Corkboard，绝不绘制大纲。
        self.board.view = BoardView::Corkboard;
        self.board.drag = None;
        self.board.notice = None;
        self.board.undo_move = None;
        self.board.reveal_selected = true;
        // 重进卡片：显示方式/筛选/文件夹路径回到清晰的默认（平铺·全部·根）；收藏数据仍来自工程文件。
        self.board.display = BoardDisplay::Flat; self.board.filter = BoardFilter::All;
        self.board.folder_path.clear();
        self.board.menu = None;
        self.board_sync(true);
        let active_rel = self.active_project_rel();
        let st = &mut self.board;
        let valid = |rel: &str| st.docs.iter().any(|d| d.rel == rel);
        if let Some(rel) = active_rel {
            if valid(&rel) {
                st.selected = Some(rel);
            }
        }
        if st.selected.as_deref().map(|r| !valid(r)).unwrap_or(true) {
            st.selected = st.docs.first().map(|d| d.rel.clone());
        }
    }

    /// 当前活动标签对应的工程相对路径（在工程根之下才算）。
    fn active_project_rel(&self) -> Option<String> {
        let root = self.project.as_ref()?.root();
        let path = self.docs.get(self.active)?.path.as_ref()?;
        let rel = path.strip_prefix(root).ok()?;
        Some(rel.to_string_lossy().replace('\\', "/"))
    }

    /// 收起面板：清掉本帧热区 / 拖拽 / 回执 / 一步撤销；记住视图与选中项，下次打开还认得。
    pub fn board_close(&mut self) {
        self.board_open = false;
        self.board.was_open = false;
        self.board.drag = None;
        self.board.notice = None;
        self.board.undo_move = None;
        self.board.menu = None;
        self.board.folder_path.clear();
        self.board.hits = BoardHits::default();
    }

    /// 开 ↔ 关（Ctrl+Shift+O）。
    pub fn board_toggle(&mut self) {
        if self.board_open {
            self.board_close();
        } else {
            self.board_open_panel();
        }
    }

    /// 当前中栏工作视图（visible segmented control 的真相源）。
    pub fn main_view(&self) -> MainView {
        if !self.board_open {
            return MainView::Editor;
        }
        // 产品简化批三：只有「正文 | 卡片」两态；Outliner 不再作为可到达视图返回。
        MainView::Corkboard
    }

    /// 切中栏视图（顶栏可见分段控件 / 菜单 / 快捷键共用）：Editor=回正文；Cards=进入卡片墙。
    /// 产品简化批三：大纲已撤。`MainView::Outliner` 仅为源码兼容保留，调用它也只落到卡片墙（无大纲可画）。
    /// 只改视图与板式缓存/选中/滚动，不碰任何文档缓冲区、光标、dirty 或磁盘；当前标签与 active 原样保留。
    pub fn main_view_set(&mut self, view: MainView) {
        match view {
            MainView::Editor => {
                if self.board_open {
                    self.board_close();
                } else {
                    self.board.was_open = false;
                }
            }
            MainView::Corkboard | MainView::Outliner => {
                self.board.view = BoardView::Corkboard;
                if self.board_open {
                    self.board_set_view(BoardView::Corkboard);
                } else {
                    self.board_open_panel();
                }
            }
        }
    }

    /// 工程或 manifest 展示相关的内容变了就重建缓存。每帧调也便宜：指纹没变只做一次哈希。
    pub fn board_sync(&mut self, force: bool) {
        let Some(project) = self.project.as_ref() else {
            let st = &mut self.board;
            if st.root.is_some() || st.sig.is_some() || !st.docs.is_empty() {
                st.root = None;
                st.sig = None;
                st.docs.clear(); st.folders.clear();
                st.display = BoardDisplay::Flat; st.filter = BoardFilter::All; st.folder_path.clear(); st.menu = None;
                st.selected = None;
                st.drag = None;
                st.undo_move = None;
                st.outline_range = None;
                st.card_range = None;
                st.outline_painted = 0;
                st.cards_painted = 0;
                st.reveal_selected = true;
            }
            return;
        };
        let sig = board_signature(project);
        let same_root = self.board.root.as_deref() == Some(project.root());
        if !force && same_root && self.board.sig == Some(sig) {
            return;
        }
        let docs = collect_docs(project);
        let folders = collect_folders(project);
        let root = project.root().to_path_buf();
        let st = &mut self.board;
        if !same_root {
            st.display = BoardDisplay::Flat; st.filter = BoardFilter::All; st.folder_path.clear(); st.menu = None;
            st.selected = None;
            st.undo_move = None;
            st.notice = None;
            st.drag = None;
            st.outline_scroll_to = None;
            st.cards_scroll_to = None;
            st.outline_offset = 0.0;
            st.cards_offset = 0.0;
            st.outline_range = None;
            st.card_range = None;
            st.outline_painted = 0;
            st.cards_painted = 0;
            st.outline_view_h = 0.0;
            st.cards_view_h = 0.0;
        }
        let prev_selected = st.selected.clone();
        st.root = Some(root);
        st.sig = Some(sig);
        st.docs = docs;
        st.folders = folders;
        if !st.folder_path.is_empty() && !st.folders.iter().any(|f| f.rel == st.folder_path) { st.folder_path.clear(); st.notice = None; }
        if let Some(m) = st.menu.as_ref() { if !st.docs.iter().any(|d| d.rel == m.rel) { st.menu = None; } }
        if let Some(sel) = prev_selected {
            if !st.docs.iter().any(|d| d.rel == sel) {
                st.selected = None;
            } else {
                st.selected = Some(sel);
            }
        }
        st.reveal_selected = true;
    }

    /// 当前工程收藏路径集合（来自工程 .orditex/favorites.json 的 SavedStore；坏文件回退空并已有告警）。
    pub fn board_favorite_set(&self) -> std::collections::HashSet<String> {
        self.saved_rt.store.as_ref().map(|s| s.favorites().favorites.iter().map(|f| f.path.clone()).collect()).unwrap_or_default()
    }
    pub fn board_is_favorite(&self, rel: &str) -> bool { self.saved_rt.store.as_ref().and_then(|s| s.find_favorite_by_path(rel)).is_some() }
    /// 切换收藏：写入/删除工程 .orditex/favorites.json（SavedStore 原子写、备份/警告语义沿用）；错误可见不崩。
    pub fn board_toggle_favorite(&mut self, rel: &str) -> bool {
        self.saved_ensure();
        let zh = self.lang == Lang::Zh;
        let res: Result<bool, String> = (|| {
            let store = self.saved_rt.store.as_mut().ok_or_else(|| "no open project".to_string())?;
            if let Some(existing) = store.find_favorite_by_path(rel) { let id = existing.id.clone(); return store.remove_favorite(&id).map(|_| false).map_err(|e| format!("{e:?}")); }
            store.toggle_favorite(rel, None).map(|o| o.favorited).map_err(|e| match e { orditex_index::saved::SavedError::TargetMissing { .. } => if zh { "文档不在磁盘上，不能收藏。".to_string() } else { "The document is missing from disk and cannot be favorited.".into() }, other => format!("{other:?}") })
        })();
        match res {
            Ok(fav) => {
                if fav { self.board_toast_info(if zh { "已收藏" } else { "Added to favorites" }); } else { self.board_toast_info(if zh { "已取消收藏" } else { "Removed from favorites" }); }
                self.saved_rt.error = None;
                true
            }
            Err(e) => { let msg = if zh { format!("收藏没写进磁盘：{e}") } else { format!("Could not save favorite: {e}") }; self.board_note(msg.clone(), true); self.last_error = Some(msg); false }
        }
    }
    /// 文件在工程内移动/重命名后重映射收藏相对路径（保留 id/别名）；失败仅告警。
    pub fn board_favorite_retarget(&mut self, old_abs: &std::path::Path, new_abs: &std::path::Path) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else { return; };
        let (Ok(o), Ok(n)) = (old_abs.strip_prefix(&root), new_abs.strip_prefix(&root)) else { return; };
        let old_rel = o.to_string_lossy().replace('\\', "/"); let new_rel = n.to_string_lossy().replace('\\', "/");
        self.saved_ensure();
        let zh = self.lang == Lang::Zh;
        if let Some(store) = self.saved_rt.store.as_mut() {
            // 文件精确改名或文件夹改名：映射该路径本身及（若为文件夹）其下所有收藏后代路径。
            let olds: Vec<(String, String)> = store.favorites().favorites.iter().filter_map(|f| { if f.path == old_rel { Some((f.id.clone(), f.path.clone())) } else { f.path.strip_prefix(&format!("{old_rel}/")).map(|rest| (f.id.clone(), format!("{old_rel}/{rest}"))) } }).collect();
            for (fid, op) in olds {
                if new_rel == ".orditex" || new_rel.starts_with(".orditex/") {
                    // 归档/进入内部元数据：不再属于普通可见文档，移除对应收藏而不报无效路径。
                    let _ = store.remove_favorite(&fid);
                } else {
                    let np = if op == old_rel { new_rel.clone() } else { format!("{new_rel}{}", &op[old_rel.len()..]) };
                    if let Err(e) = store.remap_favorite_path(&op, &np) { let msg = if zh { format!("收藏路径没能跟随重命名：{e:?}") } else { format!("Could not remap favorite path: {e:?}") }; self.last_error = Some(msg); }
                }
            }
        }
        if self.board_open { self.board_sync(true); }
    }
    /// 文件夹模式进入某目录（必须是当前已知普通文件夹）。
    pub fn board_enter_folder(&mut self, rel: &str) {
        // Navigation actions are refresh points: pick up Explorer-side deletions before resolving the target.
        if self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder { crate::sidebar::actions::refresh_board_from_disk(self); }
        if self.board.display == BoardDisplay::Folders && self.board.folders.iter().any(|f| f.rel == rel) {
            self.board.folder_path = rel.to_string(); self.board.menu = None; self.board.drag = None; self.board.undo_move = None; self.board.selected = None; self.board.cards_scroll_to = Some(0.0); self.board.notice = None;
        }
    }
    /// 返回上级（已在根则无操作）。
    pub fn board_folder_up(&mut self) {
        if self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder { crate::sidebar::actions::refresh_board_from_disk(self); }
        if self.board.folder_path.is_empty() { return; }
        let parent = self.board.folders.iter().find(|f| f.rel == self.board.folder_path).map(|f| f.parent.clone()).unwrap_or_default();
        self.board.folder_path = parent; self.board.menu = None; self.board.drag = None; self.board.undo_move = None; self.board.selected = None; self.board.cards_scroll_to = Some(0.0); self.board.notice = None;
    }
    pub fn board_set_display(&mut self, display: BoardDisplay) {
        if self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder { crate::sidebar::actions::refresh_board_from_disk(self); }
        if self.board.display != display { self.board.display = display; self.board.folder_path.clear(); self.board.selected = None; self.board.drag = None; self.board.undo_move = None; self.board.menu = None; self.board.cards_scroll_to = Some(0.0); self.board.notice = None; }
    }
    pub fn board_set_filter(&mut self, filter: BoardFilter) {
        if self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder { crate::sidebar::actions::refresh_board_from_disk(self); }
        if self.board.filter != filter { self.board.filter = filter; self.board.selected = None; self.board.drag = None; self.board.undo_move = None; self.board.menu = None; self.board.cards_scroll_to = Some(0.0); self.board.notice = None; }
    }
    /// 当前展示的文档（考虑平铺/当前文件夹与仅收藏），按 manifest 顺序。
    pub fn board_display_doc_indices(&self) -> Vec<usize> { displayed_doc_indices(&self.board.docs, self.board.display, &self.board.folder_path, self.board.filter, &self.board_favorite_set()) }

    pub fn board_selected_index(&self) -> Option<usize> {
        let sel = self.board.selected.as_deref()?;
        self.board.docs.iter().position(|d| d.rel == sel)
    }

    /// 选中第 `idx` 篇（越界返回 false），并让它在下一帧滚进视野。
    pub fn board_select_index(&mut self, idx: usize) -> bool {
        let Some(rel) = self.board.docs.get(idx).map(|d| d.rel.clone()) else { return false };
        self.board.selected = Some(rel);
        self.board.reveal_selected = true;
        true
    }

    /// 在当前展示顺序（平铺/文件夹、全部/仅收藏）里把选中项挪 `delta` 格（方向键；越界夹在首尾）。
    pub fn board_step_selection(&mut self, delta: i32) -> bool {
        let didx = self.board_display_doc_indices(); let n = didx.len(); if n == 0 { return false; }
        let cur = self.board_selected_index().and_then(|ci| didx.iter().position(|x| *x == ci));
        let next = match cur { Some(cur) => (cur as i64 + delta as i64).clamp(0, n as i64 - 1) as usize, None => if delta >= 0 { 0 } else { n - 1 } };
        let rel = self.board.docs[didx[next]].rel.clone(); self.board.selected = Some(rel); self.board.reveal_selected = true; true
    }
    /// 方向键 Home/End：当前展示列表首/尾。
    pub fn board_select_display_edge(&mut self, last: bool) -> bool {
        let didx = self.board_display_doc_indices(); let Some(&ci) = didx.get(if last { didx.len().saturating_sub(1) } else { 0 }) else { return false; };
        self.board.selected = Some(self.board.docs[ci].rel.clone()); self.board.reveal_selected = true; true
    }

    /// 切换卡片 / 大纲视图；迁移前把选中项滚进新视图的视野。
    pub fn board_set_view(&mut self, view: BoardView) {
        // 产品简化批三：大纲已撤；Outliner 请求被忽略并保持卡片墙，永远不会把视图切到会绘制大纲的状态。
        let view = match view {
            BoardView::Corkboard => BoardView::Corkboard,
            BoardView::Outliner => BoardView::Corkboard,
        };
        if self.board.view != view {
            self.board.view = view;
            self.board.drag = None;
            self.board.reveal_selected = true;
        }
    }

    /// 把大纲滚到第 `row` 行贴着视口上缘（用例 / 键盘都能用；下一帧绘制时生效）。
    pub fn board_scroll_outline_to(&mut self, row: usize) {
        self.board.outline_scroll_to = Some(row as f32 * OUTLINE_ROW_H);
        self.board.reveal_selected = false;
    }

    /// 把卡片墙滚到第 `row` 排贴着视口上缘。
    pub fn board_scroll_cards_to(&mut self, row: usize) {
        self.board.cards_scroll_to = Some(row as f32 * (CARD_H + GRID_GAP));
        self.board.reveal_selected = false;
    }

    pub fn board_can_move_selected(&self, dir: i32) -> bool { self.board_display_move_target(dir).is_some() }
    /// 当前展示顺序下选中文档同父级的上一/下一个可移动邻居（不跨目录，不跳未显示的收藏过滤项）。
    fn board_display_move_target(&self, dir: i32) -> Option<String> {
        let sel = self.board.selected.as_ref()?; let didx = self.board_display_doc_indices();
        let pos = didx.iter().position(|i| self.board.docs[*i].rel == *sel)?;
        let parent = &self.board.docs[didx[pos]].parent;
        if dir < 0 { didx[..pos].iter().rev().find(|i| &self.board.docs[**i].parent == parent).map(|i| self.board.docs[*i].rel.clone()) }
        else { didx[pos + 1..].iter().find(|i| &self.board.docs[**i].parent == parent).map(|i| self.board.docs[*i].rel.clone()) }
    }

    fn board_note(&mut self, text: impl Into<String>, error: bool) {
        self.board.notice = Some(BoardNote { text: text.into(), error });
    }

    fn board_toast_info(&mut self, text: &str) {
        let now = self.ui_now;
        let text = text.to_string();
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast::info(text, now));
    }

    /// 在后台把一篇工程稿子放进标签栏并设为活动（不关面板）。已经开着就切过去。
    /// 失败时就地写回执（缺失 / 打不开），不静默。
    pub fn board_open_doc_background(&mut self, rel: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some(doc) = self.board.docs.iter().find(|d| d.rel == rel).cloned() else {
            self.board_note(not_found_move_note(zh), true);
            return false;
        };
        if !doc.exists {
            self.board_note(cannot_open_missing_note(zh, &doc.title), true);
            return false;
        }
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.board_note(cannot_open_note(zh, &doc.title), true);
            return false;
        };
        let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(abs.as_path())) {
            self.active = i;
            self.board.notice = None;
            return true;
        }
        match Document::from_path(abs) {
            Some(mut d) => {
                if let Some(msg) = d.io.lock_err.clone() {
                    d.readonly = true;
                    self.last_error = Some(msg);
                }
                // PROJ-M02：卡片后台打开工程稿同样按持久 manifest 回填锁定态。
                let _ = self.bind_persisted_lock_to_doc(&mut d);
                // Starting Orditex with a clean welcome/untitled placeholder: opening the first project card
                // reuses that slot instead of leaving an orphan "未命名.md" tab beside the real document.
                let active = self.active.min(self.docs.len().saturating_sub(1));
                let placeholder = self.docs.get(active).map(|old| old.path.is_none() && !old.dirty && old.stitch.is_none() && (old.show_welcome || orditex_core::TextBuffer::len_bytes(&old.buffer) == 0)).unwrap_or(false);
                if placeholder {
                    let old = std::mem::replace(&mut self.docs[active], d);
                    drop(old);
                    self.active = active;
                } else {
                    self.docs.push(d);
                    self.active = self.docs.len() - 1;
                }
                self.board.notice = None;
                true
            }
            None => {
                self.board_note(cannot_open_note(zh, &doc.title), true);
                false
            }
        }
    }

    /// 打开一篇文档并收起面板，落到正文里（双击卡片 / 双击行 / Enter / 「打开文档」）。
    /// 打不开时面板留着、就地说明原因，返回 false。
    pub fn board_activate_rel(&mut self, rel: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        if !self.board.docs.iter().any(|d| d.rel == rel) {
            self.board_note(not_found_move_note(zh), true);
            return false;
        }
        if !self.board_open_doc_background(rel) {
            return false;
        }
        self.board.selected = Some(rel.to_string());
        self.board_close();
        true
    }

    pub fn board_activate_selected(&mut self) -> bool {
        let Some(rel) = self.board.selected.clone() else { return false };
        self.board_activate_rel(&rel)
    }

    /// 把选中的文档在当前展示序列里与同父级相邻卡换位（-1 前移 / +1 后移）；不跨目录/不移出当前文件夹。
    pub fn board_move_selected(&mut self, dir: i32) -> bool {
        let Some(idx) = self.board_selected_index() else { return false };
        let rel = self.board.docs[idx].rel.clone();
        if !self.board.docs[idx].exists { let zh = self.lang == Lang::Zh; self.board_note(missing_move_note(zh), true); return false; }
        let Some(neighbor) = self.board_display_move_target(dir) else { return false };
        let target = if dir < 0 { BoardTarget::Before(neighbor) } else { BoardTarget::After(neighbor) };
        self.board_move_doc(&rel, target)
    }

    /// Drag a document card onto a folder card: physically move the plain file into that project folder, then
    /// reuse the protected Binder drop (manifest rename/order, open-tab retarget, rollback on failure).
    pub fn board_move_doc_into_folder(&mut self, rel_from: &str, folder: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some(project) = self.project.as_ref() else { return false; };
        let src_abs = project.root().join(rel_from.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dst_dir = project.root().join(folder.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !src_abs.is_file() || !dst_dir.is_dir() || folder == rel_from.rsplit_once('/').map(|(p, _)| p).unwrap_or("") {
            self.board_note(if zh { "只能把文档拖进另一个工程文件夹。" } else { "Drop a document onto a different project folder." }, true);
            return false;
        }
        // Make sure the folder row exists in Binder, expanding ancestors so apply_drop can resolve the target.
        let mut cur = folder.to_string();
        loop { self.sidebar.expanded.insert(cur.clone()); match cur.rsplit_once('/') { Some((p, _)) if !p.is_empty() => cur = p.to_string(), _ => break } }
        self.sidebar.rows = crate::sidebar::build::rows(self);
        self.sidebar.invalidate();
        self.last_error = None;
        crate::sidebar::view::apply_drop(self, rel_from, folder, true);
        let fname = src_abs.file_name().map(|n| n.to_os_string());
        let moved_ok = !src_abs.exists() && fname.map(|n| dst_dir.join(n).is_file()).unwrap_or(false);
        self.board_sync(true);
        let ok = moved_ok && self.board.docs.iter().any(|d| d.rel.starts_with(&format!("{folder}/")) && d.title == src_abs.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default());
        if ok { self.board_note(if zh { "已移入文件夹" } else { "Moved into folder" }, false); }
        ok
    }

    /// 把 `rel_from` 挪到目标位置：**只在同一父级文件夹内生效**，写回 manifest 并刷新侧栏。
    ///
    /// - 成功：manifest 的文档节点顺序已原子写盘；返回 true，面板回执 + info toast「已调整顺序」；
    /// - 跨父级 / 越界 / 原位 / 找不到 / 缺失 / 写盘失败：返回 false，一个字节都不改（写盘失败会
    ///   把内存 manifest 回到磁盘上的样子）；
    /// - 只动 manifest 顺序，不搬文件、不改任何正文。
    pub fn board_move_doc(&mut self, rel_from: &str, target: BoardTarget) -> bool {
        self.board_move_impl(rel_from, target, true)
    }

    fn board_move_impl(&mut self, rel_from: &str, target: BoardTarget, record_undo: bool) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some(from_doc) = self.board.docs.iter().find(|d| d.rel == rel_from).cloned() else {
            self.board_note(not_found_move_note(zh), true);
            return false;
        };
        if !from_doc.exists {
            self.board_note(missing_move_note(zh), true);
            return false;
        }
        let sibs: Vec<String> = self
            .board
            .docs
            .iter()
            .filter(|d| d.parent == from_doc.parent)
            .map(|d| d.rel.clone())
            .collect();
        if let BoardTarget::Before(t) | BoardTarget::After(t) = &target {
            if !self.board.docs.iter().any(|d| d.rel == *t) {
                self.board_note(not_found_move_note(zh), true);
                return false;
            }
        }
        let from_idx = sibs.iter().position(|r| r == rel_from).unwrap_or(0);
        let (order, new_pos) = match plan_move(&sibs, rel_from, &target) {
            MoveOutcome::Move { order, new_pos } => (order, new_pos),
            MoveOutcome::Unchanged => return false,
            MoveOutcome::CrossParent => {
                self.board_note(cross_parent_note(zh), false);
                return false;
            }
            MoveOutcome::NotFound => {
                self.board_note(not_found_move_note(zh), true);
                return false;
            }
            MoveOutcome::OutOfRange => return false,
        };
        let parent = from_doc.parent.clone();
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.board_note(not_found_move_note(zh), true);
            return false;
        };
        let saved: Result<(), String> = (|| {
            let project = self.project.as_mut().ok_or_else(|| "the project was closed".to_string())?;
            apply_sibling_order(project.manifest_mut(), &parent, &order)?;
            project.save_if_dirty().map(|_| ()).map_err(|e| e.to_string())
        })();
        if let Err(err) = saved {
            // 写盘失败：内存 manifest 回到磁盘上的样子，界面不显示没写成的顺序
            if let Ok(fresh) = Project::open(&root) {
                self.project = Some(fresh);
            }
            self.sidebar.invalidate();
            self.board_sync(true);
            self.board_note(save_fail_note(zh, &err), true);
            return false;
        }
        // 成功：刷新侧栏 Binder 与面板缓存（顺序 / 选中项 / 回执）
        self.sidebar.invalidate();
        self.board_sync(true);
        self.board.selected = Some(rel_from.to_string());
        self.board.reveal_selected = true;
        if record_undo {
            let undo_gap = if from_idx < new_pos { from_idx } else { from_idx + 1 };
            self.board.undo_move = Some(BoardUndo { rel: rel_from.to_string(), gap: undo_gap });
            let note = move_success_note(zh, new_pos + 1, order.len());
            self.board.notice = Some(BoardNote { text: note, error: false });
            let toast = move_success_toast(zh);
            self.board_toast_info(toast);
        }
        true
    }

    /// 一步撤销：把刚挪过的那篇挪回原来的卡位，同样写回 manifest。
    pub fn board_undo_move(&mut self) -> bool {
        let Some(u) = self.board.undo_move.clone() else { return false };
        self.board.undo_move = None;
        let ok = self.board_move_impl(&u.rel, BoardTarget::Index(u.gap), false);
        if ok {
            let zh = self.lang == Lang::Zh;
            let text = undo_toast(zh).to_string();
            self.board.notice = Some(BoardNote { text: text.clone(), error: false });
            self.board_toast_info(&text);
            self.board.undo_move = None;
        } else {
            self.board.undo_move = Some(u);
        }
        ok
    }

    /// 面板打开时的「键盘主人」（docs/44 J1）：先在 `handle_shortcuts` 最前面调用。
    ///
    /// 导航键在这里结算（Esc 关闭 / Tab 切视图 / 方向键选择 / Enter 打开 / Alt+↑↓ 调序 /
    /// Ctrl+Shift+O 收起），随后把本帧的键盘与文本事件从输入队列里拿走——Enter、字母、
    /// 粘贴都不会漏进浮层背后的正文。
    pub fn board_handle_keys(&mut self, ctx: &egui::Context) {
        let events: Vec<egui::Event> = ctx.input(|i| i.events.clone());
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Ime(_)
                )
            });
        });
        if !self.board_open {
            return;
        }
        // 输入法组合期间：Esc / Enter / 方向键 / Tab 都归 IME（docs/44 J2），不关面板也不提交
        if !self.ime_preedit.is_empty() {
            return;
        }
        // 右键菜单打开时独占本层键盘：Esc 只收菜单，其余键不穿透选择/打开。
        if self.board.menu.is_some() {
            if events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. })) { self.board.menu = None; }
            return;
        }
        for ev in events {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
            let ctrl = modifiers.command || modifiers.ctrl;
            let alt = modifiers.alt;
            let shift = modifiers.shift;
            match key {
                egui::Key::Escape if !ctrl && !alt => {
                    self.board_close();
                    return;
                }
                egui::Key::O if ctrl && shift => {
                    self.board_close();
                    return;
                }
                // 产品简化批三：大纲已撤，板内 Tab 不再切换任何子视图。
                egui::Key::ArrowUp if alt => {
                    self.board_move_selected(-1);
                }
                egui::Key::ArrowDown if alt => {
                    self.board_move_selected(1);
                }
                egui::Key::ArrowUp | egui::Key::ArrowLeft if !ctrl && !alt => {
                    self.board_step_selection(-1);
                }
                egui::Key::ArrowDown | egui::Key::ArrowRight if !ctrl && !alt => {
                    self.board_step_selection(1);
                }
                egui::Key::Home if !ctrl && !alt => {
                    self.board_select_display_edge(false);
                }
                egui::Key::End if !ctrl && !alt => {
                    self.board_select_display_edge(true);
                }
                egui::Key::Enter if !ctrl && !alt => {
                    self.board_activate_selected();
                    if !self.board_open {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}


// ============================================================ 绘制：小部件（全部自绘 + a11y + 墨色六态）

/// 右上角 ×：kit 图标幽灵（静止 ink_faint、hover 中性墨块、pressed 再深、键盘 focus 才 accent_wash + 左条）。
fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, allocated) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
    let resp = kit::icon_button(
        ui,
        rect,
        allocated.id,
        "×",
        FontId::new(17.0, FontFamily::Proportional),
        theme::surface(),
        true,
        name,
    );
    (kit::activated(ui, &resp), rect)
}

/// 文字按钮（前移 / 后移 / 撤销）→ `kit::button(Ghost, on=surface)`：
/// 静止无底 ink_dim；hover 中性墨块 7% + ink（不再把 hover 画成 accent_wash）；pressed 13%；
/// 键盘 focus accent_wash 整块 + 2pt accent 左缘条；disabled 只留 ink_faint、不响应、不出手型。
fn text_button(ui: &mut egui::Ui, rect: Rect, id: egui::Id, label: &str, enabled: bool) -> bool {
    let resp = kit::button(
        ui,
        rect,
        kit::Button {
            id,
            label,
            kind: kit::ButtonKind::Ghost,
            on: theme::surface(),
            enabled,
            busy: None,
            a11y: label,
            font: FontId::new(BTN_PX, FontFamily::Proportional),
        },
    );
    kit::activated(ui, &resp)
}

/// 主按钮「打开文档」→ `kit::button(Primary)`：墨印（ink 实底 + paper 字），hover 向纸 8%、pressed 16%、
/// disabled 退纸 55%、键盘 focus 墨底不动 + 外圈 accent_wash 光环（半径 `RADIUS_SMALL+2` 的色块，不是描边）。
fn primary_button(ui: &mut egui::Ui, rect: Rect, id: egui::Id, label: &str, enabled: bool) -> bool {
    let resp = kit::button(
        ui,
        rect,
        kit::Button {
            id,
            label,
            kind: kit::ButtonKind::Primary,
            on: theme::surface(),
            enabled,
            busy: None,
            a11y: label,
            font: FontId::new(BTN_PX, FontFamily::Proportional),
        },
    );
    kit::activated(ui, &resp)
}

/// 分段切换的页签 → `kit::capsule(Role::Tab, on=surface)`：选中 = accent_sel 圆角色块 + 墨字 + 左侧 accent 点
/// （点槽位始终预留，切换不跳字）；未选 hover 中性墨 7%、pressed 13%；键盘 focus accent_wash + 左缘条；
/// 已选中的页签 hover 仍是 accent_sel。返回是否激活（指针 clicked 或聚焦时 Enter/Space）。
fn paint_tab(ui: &mut egui::Ui, rect: Rect, id: egui::Id, label: &str, selected: bool) -> bool {
    let resp = kit::capsule(
        ui,
        rect,
        id,
        label,
        selected,
        theme::surface(),
        true,
        Role::Tab,
        label,
    );
    kit::activated(ui, &resp)
}

/// 单行文字放不下时按字符截断加省略号（卡片页脚的卷名用）。
fn fit_ellipsis(p: &egui::Painter, text: &str, font: &FontId, max_w: f32) -> String {
    if text.is_empty() || p.layout_no_wrap(text.to_string(), font.clone(), theme::ink()).size().x <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for k in (1..chars.len()).rev() {
        let mut s: String = chars[..k].iter().collect();
        s.push('…');
        if p.layout_no_wrap(s.clone(), font.clone(), theme::ink()).size().x <= max_w {
            return s;
        }
    }
    "…".to_string()
}

#[derive(Clone, Copy)]
struct PaintCard {
    hovered: bool,
    pressed: bool,
    highlighted: bool,
    dragged: bool,
    insert: Option<DropSide>,
    favorited: bool,
}

/// 矢量实心五角星（暖强调色 + 细边），不是字体 ★。以中心扇形三角填充 10 边星形轮廓，避免缺字。
pub fn star_points(center: Pos2, r: f32) -> Vec<Pos2> {
    let inner = r * 0.44;
    (0..10).map(|i| { let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0; let rr = if i % 2 == 0 { r } else { inner }; Pos2::new(center.x + rr * a.cos(), center.y + rr * a.sin()) }) .collect()
}
fn paint_favorite_star(p: &egui::Painter, center: Pos2, r: f32) {
    let pts = star_points(center, r); let fill = theme::accent(); let edge = theme::mix(fill, theme::ink(), 0.45);
    for i in 0..pts.len() { let j = (i + 1) % pts.len(); p.add(egui::Shape::convex_polygon(vec![center, pts[i], pts[j]], fill, egui::Stroke::NONE)); }
    p.add(egui::Shape::closed_line(pts, egui::Stroke::new(0.9_f32, edge)));
}

/// 画一张索引卡：surface 静纸底、RADIUS_CARD 圆角、无描边无阴影；悬停加深一档墨色，按下再深一档，
/// 选中 / 拖拽中 / 键盘焦点 = accent_sel 底 + 左缘 accent 书签条；拖拽落点 = 目标卡前/后缘的 accent 插入条。
/// 标题（粗体 16）+ 最多 3 行摘要（ink_dim）+ 页脚字数与卷名；缺失稿整卡退到 ink_faint、页脚标「缺失」。
fn paint_card(p: &egui::Painter, ctx: &egui::Context, doc: &BoardDoc, rect: Rect, zh: bool, st: PaintCard) {
    let rounding = egui::Rounding::same(theme::RADIUS_CARD);
    let fill = if st.highlighted || st.dragged {
        theme::accent_sel()
    } else if st.insert.is_some() {
        theme::accent_wash()
    } else if !doc.exists {
        theme::surface()
    } else if st.pressed {
        theme::mix(theme::surface(), theme::ink(), 0.13)
    } else if st.hovered {
        theme::mix(theme::surface(), theme::ink(), 0.07)
    } else {
        theme::surface()
    };
    p.rect_filled(rect, rounding, fill);

    // 书签条：选中 / 拖拽中持续留在左缘（选中要留下来，不是一闪）
    if st.highlighted || st.dragged {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + SEL_BAR_INSET),
            Pos2::new(rect.left() + 1.0 + SEL_BAR_W, rect.bottom() - SEL_BAR_INSET),
        );
        p.rect_filled(bar, egui::Rounding::same(SEL_BAR_W * 0.5), theme::accent());
    }
    // 插入指示：落在目标卡片前缘或后缘的 accent 色块
    if let Some(side) = st.insert {
        let x = match side {
            DropSide::Before => rect.left() + 1.0,
            DropSide::After => rect.right() - 1.0 - INS_BAR_W,
        };
        let bar = Rect::from_min_max(
            Pos2::new(x, rect.top() + 6.0),
            Pos2::new(x + INS_BAR_W, rect.bottom() - 6.0),
        );
        // Rounded accent insertion line with small end caps: sibling position OUTSIDE the target card.
        p.rect_filled(bar, egui::Rounding::same(INS_BAR_W * 0.5), theme::accent());
        for cy in [rect.top() + 5.0, rect.bottom() - 5.0] {
            p.circle_filled(Pos2::new(x + INS_BAR_W * 0.5, cy), 2.5, theme::accent());
        }
    }

    let title_font = FontId::new(CARD_TITLE_PX, FontFamily::Name("bold".into()));
    let title_row_h = ctx.fonts(|f| f.row_height(&title_font));
    let x0 = rect.left() + CARD_PAD_X;
    let top = rect.top() + CARD_PAD_TOP;
    let inner_w = (rect.width() - CARD_PAD_X * 2.0).max(20.0);
    // 产品简化批三：没有状态批校记号、没有状态页边槽，标题直接从卡片内边距起排。
    let title_x = x0;
    // 右上角星标只在已收藏时绘制；为它预留 20pt，标题/预览不越界不遮字。
    let title_w = if st.favorited { (inner_w - 22.0).max(20.0) } else { inner_w };
    let title_color = if doc.exists { theme::ink() } else { theme::ink_faint() };
    if !doc.title.is_empty() {
        let mut job = LayoutJob::simple(doc.title.clone(), title_font, title_color, title_w);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = p.layout_job(job);
        p.galley(Pos2::new(title_x, top), g, title_color);
    }
    if st.favorited { paint_favorite_star(p, Pos2::new(rect.right() - CARD_PAD_X - 7.0, top + title_row_h * 0.5), 7.0); }
    // 正文预览：只用**实际文档正文**的多行开头摘录（doc.body_preview），不再显示 manifest synopsis / 状态 / 摘要优先装饰。
    // 空文档 / 太大未预览由 preview_placeholder 给出安静的占位字；缺失稿只留标题灰显与页脚「缺失」。
    let preview_font = FontId::new(CARD_SYN_PX, FontFamily::Proportional);
    let preview_top = top + title_row_h + CARD_SYN_GAP;
    if !doc.body_preview.is_empty() {
        let color = if doc.exists { theme::ink_dim() } else { theme::ink_faint() };
        let mut job = LayoutJob::simple(doc.body_preview.clone(), preview_font.clone(), color, title_w);
        job.wrap.max_rows = CARD_SYN_MAX_ROWS;
        let g = p.layout_job(job);
        p.galley(Pos2::new(title_x, preview_top), g, color);
    } else if let Some(ph) = preview_placeholder(doc, zh) {
        let color = theme::ink_faint();
        let mut job = LayoutJob::simple(ph.to_string(), preview_font, color, title_w);
        job.wrap.max_rows = 1;
        let g = p.layout_job(job);
        p.galley(Pos2::new(title_x, preview_top), g, color);
    }

    // 页脚：左下字数（缺失 →「缺失」），右下卷名（没有卷就不写）
    let foot_font = FontId::new(CARD_FOOT_PX, FontFamily::Proportional);
    let foot_row_h = ctx.fonts(|f| f.row_height(&foot_font));
    let foot_y = rect.bottom() - CARD_PAD_BOTTOM - foot_row_h;
    let (left_text, left_color) = if doc.exists {
        (words_text(doc.words, doc.words_measured, zh), theme::ink_dim())
    } else {
        (missing_text(zh).to_string(), theme::alert())
    };
    let lg = p.layout_no_wrap(left_text, foot_font.clone(), left_color);
    let lw = lg.size().x;
    p.galley(Pos2::new(x0, foot_y), lg, left_color);
    if !doc.volume.is_empty() {
        let vol_color = theme::ink_faint();
        let max_w = inner_w - lw - 12.0;
        if max_w > 8.0 {
            let label = fit_ellipsis(p, &doc.volume, &foot_font, max_w);
            let vg = p.layout_no_wrap(label, foot_font, vol_color);
            let vx = rect.right() - CARD_PAD_X - vg.size().x;
            p.galley(Pos2::new(vx, foot_y), vg, vol_color);
        }
    }
}

#[derive(Clone, Copy)]
struct RowPaint {
    selected: bool,
    hovered: bool,
    pressed: bool,
}

/// 画一行大纲：无行线，行高固定 32；悬停铺一层 6% 墨色 wash，选中 accent_sel + 左缘 accent 条。
/// 列：批校记号 + 标题（粗体）｜字数（右对齐）｜状态文字｜修改时间。
fn paint_row(p: &egui::Painter, ctx: &egui::Context, d: &BoardDoc, rect: Rect, zh: bool, cols: &OutlineCols, st: RowPaint) {
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    if st.selected {
        p.rect_filled(rect, rounding, theme::accent_sel());
    } else if st.pressed {
        p.rect_filled(rect, rounding, theme::mix(theme::paper(), theme::ink(), 0.12));
    } else if st.hovered {
        p.rect_filled(rect, rounding, theme::mix(theme::paper(), theme::ink(), 0.06));
    }
    if st.selected {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + 6.0),
            Pos2::new(rect.left() + 1.0 + SEL_BAR_W, rect.bottom() - 6.0),
        );
        p.rect_filled(bar, egui::Rounding::same(SEL_BAR_W * 0.5), theme::accent());
    }
    let cy = rect.center().y;
    let lx = rect.left();
    if let Some(s) = d.status {
        let color = if d.exists { inspector::status_color(s) } else { theme::ink_faint() };
        inspector::paint_status_mark(p, Pos2::new(lx + cols.mark_x, cy), OUTLINE_MARK_R, s, color);
    }
    let title_color = if d.exists { theme::ink() } else { theme::ink_faint() };
    if !d.title.is_empty() {
        let title_font = FontId::new(OUTLINE_TITLE_PX, FontFamily::Name("bold".into()));
        let mut job = LayoutJob::simple(d.title.clone(), title_font, title_color, cols.title_w);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = p.layout_job(job);
        p.galley(Pos2::new(lx + cols.title_x, cy - g.size().y * 0.5), g, title_color);
    }
    let cell_font = FontId::new(OUTLINE_CELL_PX, FontFamily::Proportional);
    // 字数（右对齐）
    let words = if d.exists { words_text(d.words, d.words_measured, zh) } else { "—".to_string() };
    let wc = if d.exists { theme::ink_dim() } else { theme::ink_faint() };
    let g = p.layout_no_wrap(words, cell_font.clone(), wc);
    p.galley(Pos2::new(lx + cols.words_right - g.size().x, cy - g.size().y * 0.5), g, wc);
    // 状态文字
    let stxt = status_text(d.status, zh);
    let sc = if d.status.is_some() && d.exists { theme::ink_dim() } else { theme::ink_faint() };
    let g = p.layout_no_wrap(stxt, cell_font.clone(), sc);
    p.galley(Pos2::new(lx + cols.status_x, cy - g.size().y * 0.5), g, sc);
    // 修改时间
    let tfont = FontId::new(OUTLINE_TIME_PX, FontFamily::Proportional);
    let tc = if d.exists { theme::ink_dim() } else { theme::ink_faint() };
    let g = p.layout_no_wrap(d.modified_text.clone(), tfont, tc);
    p.galley(Pos2::new(lx + cols.time_x, cy - g.size().y * 0.5), g, tc);
    let _ = ctx;
}

/// 面板里的回执 / 说明条：错误态 = alert_wash 圆角色块 + alert 折行文字（无描边、不只靠颜色）；
/// 非错误 = 一行安静的 ink_dim。返回占用高度。
fn draw_notice(ui: &mut egui::Ui, text: &str, error: bool, width: f32) {
    let font = FontId::new(12.5, FontFamily::Proportional);
    let g = ui.painter().layout(
        text.to_string(),
        font,
        if error { theme::alert() } else { theme::ink_dim() },
        (width - 20.0).max(80.0),
    );
    let h = if error { g.size().y + 12.0 } else { g.size().y + 4.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
    let p = ui.painter();
    if error {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::alert_wash());
        p.galley(Pos2::new(rect.left() + 10.0, rect.top() + 6.0), g, theme::alert());
    } else {
        p.galley(Pos2::new(rect.left() + 2.0, rect.top() + 2.0), g, theme::ink_dim());
    }
}

#[derive(Default)]
struct BoardActs {
    close: bool,
    select: Option<String>,
    /// 大纲里单击一行：选中并在后台打开（面板留着）
    background_open: Option<String>,
    /// 双击 / Enter / 「打开文档」：打开并收起面板
    activate: Option<String>,
    view: Option<BoardView>,
    open_primary: bool,
    move_up: bool,
    move_down: bool,
    undo: bool,
    /// Alt+左键 / 右键收藏切换目标。
    favorite: Option<String>,
    /// 右键菜单打开请求 (rel, 指针屏幕位置)。
    context: Option<(String, Pos2)>,
    /// 文件夹模式进入目录 / 返回上级 / 切显示或筛选。
    enter_folder: Option<String>,
    folder_up: bool,
    set_display: Option<BoardDisplay>,
    set_filter: Option<BoardFilter>,
    drop: Option<(String, BoardTarget)>,
    drop_into_folder: Option<(String, String)>,
}

#[derive(Default)]
struct BoardFrame {
    outline_painted: usize,
    outline_range: Option<(usize, usize)>,
    outline_offset: f32,
    outline_view_h: f32,
    cards_painted: usize,
    card_range: Option<(usize, usize)>,
    cards_offset: f32,
    cards_view_h: f32,
    grid_cols: usize,
    drag: Option<BoardDrag>,
    clear_reveal: bool,
}


// ============================================================ 绘制：卡片墙（虚拟化：只画可见的几行卡）

#[allow(clippy::too_many_arguments)]
fn draw_cards(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    app: &OrditexApp,
    zh: bool,
    inner_w: f32,
    content_h: f32,
    pending: Option<f32>,
    hits: &mut BoardHits,
    acts: &mut BoardActs,
    frame: &mut BoardFrame,
) {
    let docs = &app.board.docs;
    let favorites = app.board_favorite_set();
    let show_folders = app.board.display == BoardDisplay::Folders;
    let folder = app.board.folder_path.as_str();
    let idxs = displayed_doc_indices(docs, app.board.display, folder, app.board.filter, &favorites);
    let fcards = displayed_folders(&app.board.folders, docs, app.board.display, folder, app.board.filter, &favorites);
    let n = idxs.len();
    let fcount = fcards.len();
    let total = n + fcount;
    let scroll_w = (inner_w - SCROLL_RESERVE).max(120.0);
    let cols = columns_for(scroll_w);
    let card_w = card_width(scroll_w, cols);
    let rows = ((total + cols - 1) / cols).max(1);
    let grid_h = (rows as f32 * CARD_H + (rows as f32 - 1.0).max(0.0) * GRID_GAP).max(1.0);
    let max_scroll = (grid_h - content_h).max(0.0);
    frame.grid_cols = cols;
    frame.cards_view_h = content_h;

    let mut off = pending;
    if off.is_none() && app.board.reveal_selected {
        if let Some(pos) = idxs.iter().position(|i| Some(docs[*i].rel.as_str()) == app.board.selected.as_deref()) {
            let row = ((pos + fcount) / cols) as f32;
            let top = row * (CARD_H + GRID_GAP);
            off = reveal_offset(app.board.cards_offset, top, top + CARD_H, content_h, max_scroll);
        }
    }
    if app.board.reveal_selected { frame.clear_reveal = true; }
    let mut sa = egui::ScrollArea::vertical().id_salt(CARDS_ID).auto_shrink([false, false]).max_height(content_h).min_scrolled_height(content_h);
    if let Some(o) = off { sa = sa.vertical_scroll_offset(o.max(0.0)); }
    let dragging = app.board.drag.clone();
    let selected = app.board.selected.clone();
    let pitch = CARD_H + GRID_GAP;
    let out = kit::solid_scroll(ui, |ui| {
    sa.show_viewport(ui, |ui, viewport| {
        ui.set_width(scroll_w);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(scroll_w, grid_h), Sense::hover());
        let origin = rect.min;
        let first_row = ((viewport.min.y.max(0.0)) / pitch).floor() as usize;
        let last_row = (((viewport.max.y.max(0.0)) / pitch).ceil() as usize + 1).min(rows);
        let first_row = first_row.min(rows);
        let lo = (first_row * cols).min(total);
        let hi = (last_row * cols).min(total);
        frame.card_range = Some((lo, hi));
        let mut painted: Vec<(String, String, Rect, bool)> = Vec::with_capacity(hi.saturating_sub(lo));
        for i in lo..hi {
            let r = i / cols; let c = i % cols;
            let pos = Pos2::new(origin.x + c as f32 * (card_w + GRID_GAP), origin.y + r as f32 * pitch);
            if i < fcount { continue; }
            let d = &docs[idxs[i - fcount]];
            painted.push((d.rel.clone(), d.parent.clone(), Rect::from_min_size(pos, Vec2::new(card_w, CARD_H)), d.exists));
        }
        let card_list: Vec<(String, String, Rect)> = painted.iter().map(|(r, p, rc, _)| (r.clone(), p.clone(), *rc)).collect();
        let indicator: Option<(String, DropSide)> = dragging.as_ref().and_then(|d| d.target.clone());
        let mut new_drag: Option<BoardDrag> = None;
        // 文件夹卡先画（与文档同网格/同卡尺寸）：单击进入，右键不弹文档菜单。
        for vi in lo..hi {
            if vi >= fcount { break; }
            let r = vi / cols; let c = vi % cols;
            let fc = &fcards[vi];
            let rc = Rect::from_min_size(Pos2::new(origin.x + c as f32 * (card_w + GRID_GAP), origin.y + r as f32 * pitch), Vec2::new(card_w, CARD_H));
            let count = folder_doc_count(&fc.rel, docs, app.board.filter, &favorites);
            let name = if zh { format!("打开文件夹：{}", fc.title) } else { format!("Open folder: {}", fc.title) };
            let resp = a11y::interact_with(ui, rc, egui::Id::new(("f23_board_folder", fc.rel.as_str())), Sense::click(), Role::Button, name.clone(), |b| {
                b.set_description(if zh { format!("含子文件夹共 {count} 篇文档") } else { format!("{count} document(s) including subfolders") });
            });
            let hovered = resp.hovered(); let pressed = hovered && resp.is_pointer_button_down_on(); let focus = resp.has_focus();
            let drop_inside = dragging.as_ref().and_then(|d| d.folder_target.as_deref()) == Some(fc.rel.as_str());
            paint_folder_card(ui.painter(), ctx, rc, &fc.title, count, zh, hovered, pressed, focus, drop_inside);
            if hovered { ctx.set_cursor_icon(CursorIcon::PointingHand); }
            if resp.clicked() || (focus && ctx.input(|i| i.key_pressed(egui::Key::Enter))) { acts.enter_folder = Some(fc.rel.clone()); }
            hits.folders.push((fc.rel.clone(), rc));
        }
        let tf = FontId::new(CARD_TITLE_PX, FontFamily::Name("bold".into()));
        let trh = ctx.fonts(|f| f.row_height(&tf));
        for (_pi, (rel, parent, rect, exists)) in painted.iter().enumerate() {
            let Some(doc_idx) = idxs.iter().copied().find(|j| docs[*j].rel == *rel) else { continue; };
            let d = &docs[doc_idx];
            let is_sel = selected.as_deref() == Some(rel.as_str());
            let is_fav = favorites.contains(rel);
            let is_dragged = dragging.as_ref().map(|x| x.rel == *rel).unwrap_or(false);
            let sense = if *exists { Sense::click_and_drag() } else { Sense::click() };
            let name = if is_fav { format!("{}{}", card_a11y_name(d, zh), if zh { "，已收藏" } else { ", Favorited" }) } else { card_a11y_name(d, zh) };
            let desc = if !d.body_preview.is_empty() { d.body_preview.clone() } else { preview_placeholder(d, zh).unwrap_or("").to_string() };
            let resp = a11y::interact_with(ui, *rect, egui::Id::new(("f23_board_card", rel.as_str())), sense, Role::Button, name, |b| {
                if is_sel { b.set_selected(true); }
                if !desc.is_empty() { b.set_description(desc); }
            });
            let hovered = resp.hovered();
            let pressed = hovered && resp.is_pointer_button_down_on();
            let focused = resp.has_focus();
            let highlighted = is_sel || is_dragged || focused;
            let ins = indicator.as_ref().filter(|(r, _)| r == rel).map(|(_, s)| *s);
            paint_card(ui.painter(), ctx, d, *rect, zh, PaintCard { hovered, pressed, highlighted, dragged: is_dragged, insert: ins, favorited: is_fav });
            if is_fav {
                let center = Pos2::new(rect.right() - CARD_PAD_X - 7.0, rect.top() + CARD_PAD_TOP + trh * 0.5);
                hits.stars.push((rel.clone(), Rect::from_center_size(center, Vec2::splat(16.0))));
            }
            if *exists && (hovered || is_dragged || resp.dragged()) {
                ctx.set_cursor_icon(if is_dragged || resp.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
            let alt = ctx.input(|i| i.modifiers.alt);
            if resp.clicked() {
                if alt { acts.favorite = Some(rel.clone()); } else {
                    // A plain click on a document card opens that document back in the main editor.
                    acts.select = Some(rel.clone());
                    acts.activate = Some(rel.clone());
                }
            }
            if resp.double_clicked() && !alt {
                acts.select = Some(rel.clone());
                acts.activate = Some(rel.clone());
            }
            if resp.secondary_clicked() {
                let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or_else(|| rect.center());
                acts.select = Some(rel.clone());
                acts.context = Some((rel.clone(), pos));
            }
            if *exists {
                if resp.dragged() {
                    let pointer = resp.interact_pointer_pos().or_else(|| ctx.input(|inp| inp.pointer.interact_pos()));
                    let mut st = BoardDrag { rel: rel.clone(), target: None, cross_parent: false, folder_target: None };
                    if let Some(pt) = pointer {
                        match resolve_drop(pt, rel, parent, &card_list) {
                            DropHit::None => {}
                            DropHit::Card { rel: trel, side, same_parent } => { if same_parent { st.target = Some((trel, side)); } else { st.cross_parent = true; } }
                        }
                        if st.target.is_none() && !st.cross_parent {
                            if let Some((frel, _)) = hits.folders.iter().find(|(frel, frc)| frel != parent && frc.contains(pt)) { st.folder_target = Some(frel.clone()); }
                        }
                    }
                    new_drag = Some(st);
                    acts.select = Some(rel.clone());
                } else if resp.drag_stopped() {
                    let pointer = ctx.input(|inp| inp.pointer.interact_pos()).or_else(|| ctx.input(|inp| inp.pointer.latest_pos()));
                    if let Some(pt) = pointer {
                        if let Some((frel, _)) = hits.folders.iter().find(|(frel, frc)| frel != parent && frc.contains(pt)) {
                            acts.drop_into_folder = Some((rel.clone(), frel.clone()));
                        } else if let DropHit::Card { rel: trel, side, .. } = resolve_drop(pt, rel, parent, &card_list) {
                            let target = match side { DropSide::Before => BoardTarget::Before(trel), DropSide::After => BoardTarget::After(trel) };
                            acts.drop = Some((rel.clone(), target));
                        }
                    }
                }
            }
            hits.cards.push((rel.clone(), *rect));
        }
        frame.cards_painted = hits.cards.len();
        frame.drag = new_drag;
        rows
    })
    });
    let _ = out.inner;
    frame.cards_offset = out.state.offset.y;
    frame.cards_view_h = out.inner_rect.height();
}

/// 文件夹卡：与文档卡同 surface 语言、同尺寸，左侧文件夹矢量图标 + 名称，左下含子文件夹的文档总数。
fn paint_folder_card(p: &egui::Painter, ctx: &egui::Context, rect: Rect, title: &str, count: usize, zh: bool, hovered: bool, pressed: bool, focused: bool, drop_inside: bool) {
    let rounding = egui::Rounding::same(theme::RADIUS_CARD);
    let fill = if focused { theme::accent_sel() } else if drop_inside { theme::accent_wash() } else if pressed { theme::mix(theme::surface(), theme::ink(), 0.13) } else if hovered { theme::mix(theme::surface(), theme::ink(), 0.07) } else { theme::surface() };
    p.rect_filled(rect, rounding, fill);
    if focused { let bar = Rect::from_min_max(Pos2::new(rect.left() + 1.0, rect.top() + SEL_BAR_INSET), Pos2::new(rect.left() + 1.0 + SEL_BAR_W, rect.bottom() - SEL_BAR_INSET)); p.rect_filled(bar, egui::Rounding::same(SEL_BAR_W * 0.5), theme::accent()); }
    if drop_inside {
        // Drop INTO this folder: full rounded outline + inner left accent bar (distinct from sibling line).
        p.rect_stroke(rect.shrink(0.75), rounding, egui::Stroke::new(1.6, theme::accent()));
        let bar = Rect::from_min_max(Pos2::new(rect.left() + 1.0, rect.top() + 16.0), Pos2::new(rect.left() + 4.5, rect.bottom() - 16.0));
        p.rect_filled(bar, egui::Rounding::same(1.75), theme::accent());
    }
    let icon = Rect::from_min_size(Pos2::new(rect.left() + CARD_PAD_X, rect.top() + CARD_PAD_TOP + 4.0), Vec2::new(24.0, 18.0));
    p.rect_filled(icon, egui::Rounding::same(2.5), theme::accent_wash());
    p.rect_stroke(icon, egui::Rounding::same(2.5), egui::Stroke::new(1.15_f32, theme::accent()));
    p.line_segment([Pos2::new(icon.left() + 3.0, icon.top()), Pos2::new(icon.left() + 10.0, icon.top())], egui::Stroke::new(1.6_f32, theme::accent()));
    let tf = FontId::new(CARD_TITLE_PX, FontFamily::Name("bold".into()));
    let title_row_h = ctx.fonts(|f| f.row_height(&tf));
    let tx = icon.right() + 10.0; let max_w = (rect.right() - CARD_PAD_X - tx).max(20.0);
    let label = fit_ellipsis(p, title, &tf, max_w);
    let g = p.layout_no_wrap(label, tf, theme::ink()); p.galley(Pos2::new(tx, rect.top() + CARD_PAD_TOP + (title_row_h - g.size().y) * 0.5), g, theme::ink());
    let foot = if zh { format!("{count} 篇 · 含子文件夹") } else { format!("{count} docs · incl. subfolders") };
    let fg = p.layout_no_wrap(fit_ellipsis(p, &foot, &FontId::new(CARD_FOOT_PX, FontFamily::Proportional), (rect.width() - CARD_PAD_X * 2.0).max(40.0)), FontId::new(CARD_FOOT_PX, FontFamily::Proportional), theme::ink_dim());
    p.galley(Pos2::new(rect.left() + CARD_PAD_X, rect.bottom() - CARD_PAD_BOTTOM - fg.size().y), fg, theme::ink_dim());
}

// ============================================================ 绘制：大纲表（虚拟化：show_rows 只画可见行）

#[allow(clippy::too_many_arguments)]
fn draw_outline(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    app: &OrditexApp,
    zh: bool,
    inner_w: f32,
    content_h: f32,
    pending: Option<f32>,
    hits: &mut BoardHits,
    acts: &mut BoardActs,
    frame: &mut BoardFrame,
) {
    let docs = &app.board.docs;
    let n = docs.len();
    let scroll_w = (inner_w - SCROLL_RESERVE).max(120.0);
    let cols = outline_columns(scroll_w);

    // 列标题：没有竖线也没有下划线，只靠与正文列对齐的淡墨小字分组
    let (head_rect, _) = ui.allocate_exact_size(Vec2::new(scroll_w, OUTLINE_HEAD_H), Sense::hover());
    {
        let p = ui.painter();
        let f = FontId::new(OUTLINE_HEAD_PX, FontFamily::Proportional);
        let c = theme::ink_faint();
        let cy = head_rect.center().y;
        p.text(Pos2::new(head_rect.left() + cols.title_x, cy), Align2::LEFT_CENTER, if zh { "标题" } else { "Title" }, f.clone(), c);
        p.text(Pos2::new(head_rect.left() + cols.words_right, cy), Align2::RIGHT_CENTER, if zh { "字数" } else { "Words" }, f.clone(), c);
        p.text(Pos2::new(head_rect.left() + cols.status_x, cy), Align2::LEFT_CENTER, if zh { "状态" } else { "Status" }, f.clone(), c);
        p.text(Pos2::new(head_rect.left() + cols.time_x, cy), Align2::LEFT_CENTER, if zh { "修改时间" } else { "Modified" }, f, c);
    }

    let rows_h = (content_h - OUTLINE_HEAD_H).max(64.0);
    let total_h = n as f32 * OUTLINE_ROW_H;
    let max_scroll = (total_h - rows_h).max(0.0);
    frame.outline_view_h = rows_h;

    let mut off = pending;
    if off.is_none() && app.board.reveal_selected {
        if let Some(idx) = docs.iter().position(|d| Some(d.rel.as_str()) == app.board.selected.as_deref()) {
            let top = idx as f32 * OUTLINE_ROW_H;
            off = reveal_offset(app.board.outline_offset, top, top + OUTLINE_ROW_H, rows_h, max_scroll);
        }
    }
    if app.board.reveal_selected {
        frame.clear_reveal = true;
    }
    let mut sa = egui::ScrollArea::vertical()
        .id_salt(OUTLINE_ID)
        .auto_shrink([false, false])
        .max_height(rows_h)
        .min_scrolled_height(rows_h);
    if let Some(o) = off {
        sa = sa.vertical_scroll_offset(o.max(0.0));
    }
    let selected = app.board.selected.clone();

    let out = ui
        .scope(|ui| {
            // 行距 = 0：行高严格等于 OUTLINE_ROW_H，show_rows 的窗口才对得上
            ui.spacing_mut().item_spacing.y = 0.0;
            kit::solid_scroll(ui, |ui| {
            sa.show_rows(ui, OUTLINE_ROW_H, n, |ui, range| {
                for i in range.clone() {
                    let d = &docs[i];
                    let rel = d.rel.clone();
                    let is_sel = selected.as_deref() == Some(rel.as_str());
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(scroll_w, OUTLINE_ROW_H), Sense::click());
                    let name = row_a11y_name(d, zh);
                    a11y::region_with(ui, rect, resp.id, Role::ListItem, name, |b| {
                        b.set_selected(is_sel);
                        a11y::clickable(b);
                    });
                    let hovered = resp.hovered();
                    let pressed = hovered && resp.is_pointer_button_down_on();
                    paint_row(
                        ui.painter(),
                        ctx,
                        d,
                        rect,
                        zh,
                        &cols,
                        RowPaint {
                            selected: is_sel || resp.has_focus(),
                            hovered: hovered && d.exists,
                            pressed: pressed && d.exists,
                        },
                    );
                    if d.exists && (hovered || is_sel) {
                        ctx.set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        acts.select = Some(rel.clone());
                        if d.exists {
                            // 大纲是导航：单击就在后台打开（面板留着，方便连续看）；双击 / Enter 才收起面板落到正文
                            acts.background_open = Some(rel.clone());
                        }
                    }
                    if resp.double_clicked() {
                        acts.select = Some(rel.clone());
                        acts.activate = Some(rel.clone());
                    }
                    hits.rows.push((rel, rect));
                }
                range
            })
            })
        })
        .inner;
    let range = out.inner;
    frame.outline_range = Some((range.start, range.end));
    frame.outline_painted = hits.rows.len();
    frame.outline_offset = out.state.offset.y;
    frame.outline_view_h = out.inner_rect.height();
    a11y::region(
        ui,
        out.inner_rect,
        egui::Id::new("f23_board_outline_list"),
        Role::List,
        if zh { "文档大纲" } else { "Document outline" },
    );
}

// ============================================================ 绘制：面板

fn tab_width(ui: &egui::Ui, label: &str, font: &FontId) -> f32 {
    let tw = ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x;
    (tw + TAB_DOT + TAB_DOT_GAP + TAB_PAD_X * 2.0).max(52.0)
}

fn button_width(ui: &egui::Ui, label: &str, font: &FontId, pad_x: f32, min_w: f32) -> f32 {
    let tw = ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x;
    (tw + pad_x * 2.0).max(min_w)
}

#[allow(clippy::too_many_arguments)]
fn panel_ui(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    app: &OrditexApp,
    zh: bool,
    inner_w: f32,
    inner_max_h: f32,
    _pending_outline: Option<f32>,
    pending_cards: Option<f32>,
    hits: &mut BoardHits,
    acts: &mut BoardActs,
    frame: &mut BoardFrame,
) {
    ui.set_style(crate::ui::prefs::themed_style(ctx));
    ui.set_width(inner_w);
    ui.set_max_height(inner_max_h);
    a11y::region(ui, ui.max_rect(), egui::Id::new("f23_board_region"), Role::Region, title_text(zh));
    let start_y = ui.cursor().top();
    let p = ui.painter().clone();

    // 卡片是编辑器同级 L2 工作视图：不再有弹窗标题行/右上角 ×；BoardHits.close 保持 NOTHING。
    hits.close = Rect::NOTHING;

    if app.project.is_none() {
        let (head, hint) = no_project_copy(zh);
        ui.add_space(14.0);
        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
        ui.add_space(5.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }
    let folders_explorable = app.board.display == BoardDisplay::Folders && !app.board.folders.is_empty();
    if app.board.docs.is_empty() && !folders_explorable {
        let archived_only = app.project.as_ref().map(|p| manifest_doc_count(p) > 0).unwrap_or(false);
        let (head, hint) = if archived_only { all_archived_copy(zh) } else { empty_project_copy(zh) };
        ui.add_space(14.0);
        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
        ui.add_space(5.0);
        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
        return;
    }
    let docs = &app.board.docs;

    // ---- 低调度量：显示方式「平铺 | 文件夹」+ 筛选「全部 | 仅收藏」，kit 胶囊分段，不挤占右侧动作按钮。
    ui.add_space(2.0);
    let (ctrl_row, _) = ui.allocate_exact_size(Vec2::new(inner_w, 28.0), Sense::hover());
    let cap_font = FontId::new(12.5, FontFamily::Proportional);
    let mut cx = ctrl_row.left();
    let mut caps: Vec<(Rect, &'static str, &'static str, bool, bool)> = Vec::new();
    for d in [BoardDisplay::Flat, BoardDisplay::Folders] { let l = d.label(zh); let w = (p.layout_no_wrap(l.to_string(), cap_font.clone(), theme::ink()).size().x + 26.0).max(58.0); caps.push((Rect::from_min_size(Pos2::new(cx, ctrl_row.top() + 2.0), Vec2::new(w, 24.0)), l, "display", app.board.display == d, d == BoardDisplay::Flat)); cx += w + 4.0; }
    cx += 14.0;
    for f in [BoardFilter::All, BoardFilter::Favorites] { let l = f.label(zh); let w = (p.layout_no_wrap(l.to_string(), cap_font.clone(), theme::ink()).size().x + 26.0).max(58.0); caps.push((Rect::from_min_size(Pos2::new(cx, ctrl_row.top() + 2.0), Vec2::new(w, 24.0)), l, "filter", app.board.filter == f, f == BoardFilter::All)); cx += w + 4.0; }
    for (i, (rect, label, kind, selected, first)) in caps.into_iter().enumerate() {
        let id = egui::Id::new(("f23_board_viewctrl", i));
        let resp = kit::capsule_no_dot(ui, rect, id, label, selected, theme::paper(), true, Role::RadioButton, label);
        if kind == "display" { if first { hits.display_flat = rect; } else { hits.display_folders = rect; } } else if first { hits.filter_all = rect; } else { hits.filter_favorites = rect; }
        if kit::activated(ui, &resp) && !selected {
            if kind == "display" { acts.set_display = Some(if first { BoardDisplay::Flat } else { BoardDisplay::Folders }); }
            else { acts.set_filter = Some(if first { BoardFilter::All } else { BoardFilter::Favorites }); }
        }
    }
    if app.board.display == BoardDisplay::Folders {
        ui.add_space(2.0);
        let (crumb_row, _) = ui.allocate_exact_size(Vec2::new(inner_w, 28.0), Sense::hover());
        let mut bx = crumb_row.left();
        if !app.board.folder_path.is_empty() {
            let label = if zh { "返回上级" } else { "Up" };
            let bw = button_width(ui, label, &cap_font, BTN_PAD_X, 72.0);
            let br = Rect::from_min_size(Pos2::new(bx, crumb_row.top() + 1.0), Vec2::new(bw, 26.0));
            hits.back = br;
            if text_button(ui, br, egui::Id::new("f23_board_folder_up"), label, true) { acts.folder_up = true; }
            bx += bw + 10.0;
        }
        let crumb = folder_breadcrumb(&app.board.folders, &app.board.folder_path, zh).join(" / ");
        let avail = (crumb_row.right() - bx).max(20.0);
        let shown = fit_ellipsis(&p, &crumb, &cap_font, avail);
        let g = p.layout_no_wrap(shown, cap_font, theme::ink_dim());
        let h = g.size().y; p.galley(Pos2::new(bx, crumb_row.center().y - h * 0.5), g, theme::ink_dim());
        hits.breadcrumb = Rect::from_min_size(Pos2::new(bx, crumb_row.top()), Vec2::new(avail, 28.0));
    }

    // ---- 动作行：右对齐保留 打开文档 / 前移 / 后移 / 撤销；移动可用性基于当前展示序列的同父级邻居。
    ui.add_space(8.0);
    let btn_font = FontId::new(BTN_PX, FontFamily::Proportional);
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, TAB_H), Sense::hover());

    let open_lbl = open_label(zh);
    let up_lbl = move_up_label(zh);
    let down_lbl = move_down_label(zh);
    let undo_lbl = undo_label(zh);
    let open_w = button_width(ui, open_lbl, &btn_font, PRIMARY_PAD_X, PRIMARY_MIN_W);
    let w_up = button_width(ui, up_lbl, &btn_font, BTN_PAD_X, BTN_MIN_W);
    let w_down = button_width(ui, down_lbl, &btn_font, BTN_PAD_X, BTN_MIN_W);
    let w_undo = button_width(ui, undo_lbl, &btn_font, BTN_PAD_X, BTN_MIN_W);
    let btn_y = row_rect.top() + (TAB_H - BTN_H) * 0.5;
    let open_rect = Rect::from_min_size(Pos2::new(row_rect.right() - open_w, row_rect.top()), Vec2::new(open_w, PRIMARY_H));
    let undo_rect = Rect::from_min_size(Pos2::new(open_rect.left() - 10.0 - w_undo, btn_y), Vec2::new(w_undo, BTN_H));
    let down_rect = Rect::from_min_size(Pos2::new(undo_rect.left() - TAB_GAP - w_down, btn_y), Vec2::new(w_down, BTN_H));
    let up_rect = Rect::from_min_size(Pos2::new(down_rect.left() - TAB_GAP - w_up, btn_y), Vec2::new(w_up, BTN_H));
    hits.open = open_rect;
    hits.move_up = up_rect;
    hits.move_down = down_rect;
    hits.undo = undo_rect;
    let open_enabled = app
        .board
        .selected
        .as_deref()
        .and_then(|rel| docs.iter().find(|d| d.rel == rel))
        .map(|d| d.exists)
        .unwrap_or(false);
    let can_up = app.board_can_move_selected(-1);
    let can_down = app.board_can_move_selected(1);
    let can_undo = app.board.undo_move.is_some();
    if primary_button(ui, open_rect, egui::Id::new("f23_board_open"), open_lbl, open_enabled) {
        acts.open_primary = true;
    }
    if text_button(ui, up_rect, egui::Id::new("f23_board_move_up"), up_lbl, can_up) {
        acts.move_up = true;
    }
    if text_button(ui, down_rect, egui::Id::new("f23_board_move_down"), down_lbl, can_down) {
        acts.move_down = true;
    }
    if text_button(ui, undo_rect, egui::Id::new("f23_board_undo"), undo_lbl, can_undo) {
        acts.undo = true;
    }

    // ---- 回执 / 全缺失说明（有就画一行）----
    let all_missing = docs.iter().all(|d| !d.exists);
    let banner: Option<(String, bool)> = match &app.board.notice {
        Some(n) => Some((n.text.clone(), n.error)),
        None if all_missing => Some((all_missing_copy(zh).to_string(), true)),
        None => None,
    };
    ui.add_space(8.0);
    if let Some((text, error)) = &banner {
        draw_notice(ui, text, *error, inner_w);
        ui.add_space(8.0);
    }

    // ---- 内容区：只有卡片墙（正文预览 + 拖拽/键盘调序），自己滚动、虚拟化 ----
    let used = (ui.cursor().top() - start_y).max(0.0);
    let content_h = (inner_max_h - used - 44.0).max(120.0);
    let _ = &_pending_outline;
    let favorites_set = app.board_favorite_set();
    let has_docs = !displayed_doc_indices(docs, app.board.display, &app.board.folder_path, app.board.filter, &favorites_set).is_empty();
    let has_folders = !displayed_folders(&app.board.folders, docs, app.board.display, &app.board.folder_path, app.board.filter, &favorites_set).is_empty();
    if has_docs || has_folders {
        draw_cards(ui, ctx, app, zh, inner_w, content_h, pending_cards, hits, acts, frame);
    } else {
        let msg = if app.board.filter == BoardFilter::Favorites { if zh { "还没有收藏的文档。" } else { "No favorite documents yet." } }
            else if app.board.display == BoardDisplay::Folders { if zh { "这个文件夹是空的。" } else { "This folder is empty." } }
            else if zh { "这里还没有文档。" } else { "No documents here yet." };
        ui.add_space(22.0);
        ui.label(egui::RichText::new(msg).size(13.0).color(theme::ink_dim()));
    }

    // ---- 页脚：操作提示 / 拖拽提示（跨文件夹时变 alert 色并说清规则）----
    ui.add_space(6.0);
    let (hint, color) = if let Some(d) = &app.board.drag {
        if d.cross_parent {
            (drag_cross_hint(zh), theme::alert())
        } else {
            (drag_hint_text(zh), theme::ink_dim())
        }
    } else {
        (hint_text(BoardView::Corkboard, zh), theme::ink_faint())
    };
    ui.label(egui::RichText::new(hint).size(HINT_PX).color(color));
}

/// 文档卡片右键菜单：纸墨 L3（QUICK 淡入，命中用最终矩形；Esc/点外关闭）。只列真实能力：打开、收藏/取消收藏。
fn draw_board_menu(ctx: &egui::Context, app: &mut OrditexApp, zh: bool, hits: &mut BoardHits) -> Option<(BoardMenuAction, String)> {
    let mid = egui::Id::new("f23_board_menu_enter");
    let Some(menu) = app.board.menu.clone() else { crate::ui::motion::reset_enter(ctx, mid); return None; };
    if !app.board.docs.iter().any(|d| d.rel == menu.rel) { app.board.menu = None; return None; }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) { app.board.menu = None; return None; }
    let fav = app.board_is_favorite(&menu.rel);
    let items: [(BoardMenuAction, &str); 2] = [(BoardMenuAction::Open, open_label(zh)), (BoardMenuAction::ToggleFavorite, if fav { if zh { "取消收藏" } else { "Remove from favorites" } } else if zh { "收藏" } else { "Favorite" })];
    let w = 196.0_f32; let row_h = 28.0_f32; let pad = 4.0_f32; let h = items.len() as f32 * row_h + pad * 2.0;
    let screen = ctx.screen_rect();
    let final_rect = Rect::from_min_size(Pos2::new(menu.pos.x.min(screen.right() - w - 8.0).max(screen.left() + 8.0), menu.pos.y.min(screen.bottom() - h - 8.0).max(screen.top() + 8.0)), Vec2::new(w, h));
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::QUICK);
    let mut picked: Option<BoardMenuAction> = None;
    egui::Area::new(egui::Id::new("f23_board_context_menu")).order(egui::Order::Tooltip).fixed_pos(final_rect.min).show(ctx, |ui| {
        ui.set_opacity(alpha); ui.set_min_size(final_rect.size()); let _ = ui.allocate_rect(final_rect, Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(final_rect.translate(Vec2::new(0.0, 2.0)).expand(1.0), egui::Rounding::same(theme::RADIUS_CARD + 1.0), theme::shadow());
        p.rect_filled(final_rect, egui::Rounding::same(theme::RADIUS_CARD), theme::surface());
        p.rect_stroke(final_rect, egui::Rounding::same(theme::RADIUS_CARD), egui::Stroke::new(1.0_f32, theme::line()));
        for (i, (act, label)) in items.iter().enumerate() {
            let rr = Rect::from_min_size(Pos2::new(final_rect.left() + pad, final_rect.top() + pad + i as f32 * row_h), Vec2::new(w - pad * 2.0, row_h));
            let resp = a11y::interact_with(ui, rr, egui::Id::new(("f23_board_menu_item", i)), Sense::click(), Role::MenuItem, *label, |_| {});
            if resp.hovered() || resp.has_focus() { p.rect_filled(rr, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover()); }
            let fg = if resp.hovered() || resp.has_focus() { theme::ink() } else { theme::ink_dim() };
            p.text(Pos2::new(rr.left() + 10.0, rr.center().y), Align2::LEFT_CENTER, *label, FontId::new(13.0, FontFamily::Proportional), fg);
            if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
            if kit::activated(ui, &resp) { picked = Some(*act); }
            hits.menu_items.push((*act, rr));
        }
    });
    hits.menu = final_rect;
    if picked.is_none() {
        let clicked = ctx.input(|i| i.pointer.any_click() && !i.key_pressed(egui::Key::Escape));
        if clicked { let pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(Pos2::new(-1.0e6, -1.0e6)); if !final_rect.contains(pos) { app.board.menu = None; } }
    } else { app.board.menu = None; }
    picked.map(|a| (a, menu.rel.clone()))
}

/// 在中栏嵌入绘制「卡片 / 大纲」工作视图（L2）：由 `OrditexApp::draw_window` 在正文区域调用。
/// - 不再创建居中 Area / 遮罩 / Dialog；占据整块中栏（`rect` = 标签栏与状态栏之间、侧栏右侧的编辑器矩形）。
/// - 标题、卡片/大纲子页签、前移/后移/撤销/打开文档、网格/大纲虚拟化、拖拽、回执全部复用原实现；
///   只把绘制根从浮层换成这里的纸面版心，并把控件状态写回 `app.board`。
/// - 点右上角 × / Esc / Enter 或双击卡片 → 回正文（`board_close`，不丢文档、不写正文）。
pub fn draw_in(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    if !app.board_open {
        app.board.was_open = false;
        return;
    }
    if !app.board.was_open {
        // 外部（菜单 / 快捷键 / 用例）直接把 board_open 置真：当作刚切到该视图，重建缓存并选活动文档
        app.board_open_panel();
    } else {
        app.board_sync(false);
    }
    let ctx = ui.ctx().clone();
    let zh = app.lang == Lang::Zh;
    // 纸面直接铺满整块中栏；宽窗留 24pt 呼吸，窄窗收到 16pt（不再有居中卡片/圆角/阴影/遮罩）。
    ui.painter_at(rect).rect_filled(rect, egui::Rounding::ZERO, theme::paper());
    let pad_x = if rect.width() >= 760.0 { 24.0 } else { 16.0 };
    let pad_top = if rect.height() >= 520.0 { 18.0 } else { 12.0 };
    let pad_bottom = if rect.height() >= 520.0 { 16.0 } else { 10.0 };
    let inner = Rect::from_min_max(
        Pos2::new(rect.left() + pad_x, rect.top() + pad_top),
        Pos2::new((rect.right() - pad_x).max(rect.left() + pad_x + 120.0), (rect.bottom() - pad_bottom).max(rect.top() + pad_top + 80.0)),
    );
    let pending_outline = app.board.outline_scroll_to.take();
    let pending_cards = app.board.cards_scroll_to.take();
    let mut hits = BoardHits::default();
    hits.panel = rect;
    let mut acts = BoardActs::default();
    let mut frame = BoardFrame::default();
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::LEFT)),
        |ui| {
            panel_ui(
                ui,
                &ctx,
                app,
                zh,
                inner.width(),
                inner.height(),
                pending_outline,
                pending_cards,
                &mut hits,
                &mut acts,
                &mut frame,
            );
        },
    );

    // 写回这一帧的虚拟化窗口 / 拖拽 / 滚动信息
    {
        let st = &mut app.board;
        st.outline_painted = frame.outline_painted;
        st.outline_range = frame.outline_range;
        st.outline_offset = frame.outline_offset;
        st.outline_view_h = frame.outline_view_h;
        st.cards_painted = frame.cards_painted;
        st.card_range = frame.card_range;
        st.cards_offset = frame.cards_offset;
        st.cards_view_h = frame.cards_view_h;
        st.grid_cols = frame.grid_cols;
        st.drag = frame.drag.clone();
        if frame.clear_reveal {
            st.reveal_selected = false;
        }
    }
    if let Some((rel, pos)) = acts.context.take() { app.board.menu = Some(BoardContextMenu { rel, pos }); }
    let menu_pick = draw_board_menu(&ctx, app, zh, &mut hits);
    app.board.hits = hits;

    // 结算动作（顺序：显示/筛选/文件夹 → 视图 → 选中 → 收藏 → 后台打开 → 调序 → 撤销 → 拖放 → 菜单/主按钮/双击）
    if let Some(d) = acts.set_display.take() { app.board_set_display(d); }
    if let Some(f) = acts.set_filter.take() { app.board_set_filter(f); }
    if let Some(rel) = acts.enter_folder.take() { app.board_enter_folder(&rel); }
    if acts.folder_up { app.board_folder_up(); }
    if let Some(view) = acts.view {
        app.board_set_view(view);
    }
    if let Some(rel) = acts.select.take() {
        app.board.selected = Some(rel);
    }
    if let Some(rel) = acts.favorite.take() { let _ = app.board_toggle_favorite(&rel); }
    if let Some((act, rel)) = menu_pick { match act { BoardMenuAction::ToggleFavorite => { let _ = app.board_toggle_favorite(&rel); }, BoardMenuAction::Open => { let _ = app.board_activate_rel(&rel); } } }
    if let Some(rel) = acts.background_open.take() {
        app.board.selected = Some(rel.clone());
        let _ = app.board_open_doc_background(&rel);
    }
    if acts.move_up {
        let _ = app.board_move_selected(-1);
    }
    if acts.move_down {
        let _ = app.board_move_selected(1);
    }
    if acts.undo {
        let _ = app.board_undo_move();
    }
    if let Some((rel, folder)) = acts.drop_into_folder.take() {
        app.board.drag = None;
        let _ = app.board_move_doc_into_folder(&rel, &folder);
    }
    if let Some((rel, target)) = acts.drop.take() {
        app.board.drag = None;
        let _ = app.board_move_doc(&rel, target);
    }
    if acts.open_primary {
        let _ = app.board_activate_selected();
    }
    if let Some(rel) = acts.activate.take() {
        let _ = app.board_activate_rel(&rel);
    }
    if acts.close && app.board_open {
        app.board_close();
    }
}

// ============================================================ 单测（纯函数）
#[cfg(test)]
mod tests {
    use super::*;

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| {
            ('\u{4e00}'..='\u{9fff}').contains(&c)
                || ('\u{3000}'..='\u{303f}').contains(&c)
                || ('\u{ff00}'..='\u{ffef}').contains(&c)
        })
    }

    fn sibs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn sample_doc(rel: &str, parent: &str, exists: bool) -> BoardDoc {
        BoardDoc {
            rel: rel.to_string(),
            title: rel.to_string(),
            parent: parent.to_string(),
            volume: String::new(),
            synopsis: String::new(),
            synopsis_from_body: false,
            body_preview: String::new(),
            body_loaded: exists,
            status: None,
            words: 0,
            words_measured: true,
            modified: None,
            modified_text: "—".to_string(),
            exists,
        }
    }

    // ---- 版式：列数 / 卡宽 ----

    #[test]
    fn columns_adapt_to_width_and_card_widths_fill_the_row() {
        assert_eq!(columns_for(1004.0), 4);
        assert_eq!(columns_for(880.0), 3);
        assert_eq!(columns_for(544.0), 2);
        assert_eq!(columns_for(220.0), 1);
        assert_eq!(columns_for(0.0), 1);
        assert_eq!(columns_for(-50.0), 1);
        // 极宽不无限分列（面板最宽也就 1004 内容宽）
        assert!(columns_for(100_000.0) <= 6);
        for w in [220.0_f32, 300.0, 544.0, 700.0, 880.0, 1004.0, 1160.0] {
            let cols = columns_for(w);
            let cw = card_width(w, cols);
            assert!(cw >= CARD_MIN_W - 0.01 || cols == 1, "w={w} cols={cols} card_w={cw}");
            let used = cols as f32 * cw + GRID_GAP * (cols as f32 - 1.0);
            assert!((used - w).abs() < 0.02, "w={w} cols={cols} card_w={cw} used={used}");
        }
        // 1280×800 窗口：面板 1040、内边距 18×2、滚动条预留 12 → 992 内容宽 → 4 列 236
        let scroll_w = PANEL_W - PAD * 2.0 - SCROLL_RESERVE;
        assert_eq!(columns_for(scroll_w), 4);
        assert!(scroll_w == 992.0);
        assert!((card_width(scroll_w, 4) - 239.0).abs() < 0.01);
        // 640×420 窗口：面板宽度受窗口约束 → 2 列
        let w_small = PANEL_W.min(640.0 - 48.0);
        let scroll_small = w_small - PAD * 2.0 - SCROLL_RESERVE;
        assert_eq!(columns_for(scroll_small), 2);
    }

    #[test]
    fn outline_columns_align_and_stay_inside_the_row() {
        let c = outline_columns(992.0);
        assert_eq!(c.mark_x, 18.0);
        assert_eq!(c.title_x, 30.0);
        assert_eq!(c.time_x, 992.0 - 10.0 - 122.0);
        assert_eq!(c.status_x, c.time_x - 14.0 - 60.0);
        assert_eq!(c.words_right, c.status_x - 14.0);
        assert_eq!(c.title_w, c.words_right - 88.0 - 12.0 - 30.0);
        assert!(c.title_x + c.title_w < c.words_right - 88.0, "标题与字数列不能叠");
        // 窄窗走紧凑列宽
        let n = outline_columns(480.0);
        assert_eq!(n.time_x, 480.0 - 10.0 - 112.0);
        assert_eq!(n.status_x, n.time_x - 10.0 - 56.0);
        assert_eq!(n.words_right, n.status_x - 10.0);
        assert!(n.title_w >= 40.0);
        // 640×420 最小窗口下 row_w = 544；380 以下不保证四列还排得开（面板宽度下限保证实际到不了）
        for wi in 380..=1200 {
            let w = wi as f32;
            let c = outline_columns(w);
            assert!(c.title_w >= 40.0, "w={w} title_w={}", c.title_w);
            assert!(c.title_x + c.title_w <= c.words_right, "w={w} 标题压到字数列");
            assert!(c.status_x < c.time_x, "w={w} 状态列压到时间列");
            assert!(c.time_x + 60.0 <= w, "w={w} 时间列越出右边");
        }
    }

    // ---- 摘要：回退 / 截断 ----

    #[test]
    fn truncate_chars_is_utf8_safe_and_marks_cuts() {
        assert_eq!(truncate_chars("雨夜海风很咸", 4), "雨夜海风…");
        assert_eq!(truncate_chars("雨夜", 2), "雨夜", "正好放满不补省略号");
        assert_eq!(truncate_chars("雨夜", 1), "雨…");
        assert_eq!(truncate_chars("abc", 0), "");
        assert_eq!(truncate_chars("", 5), "");
        // 英文截断不切坏单词边界以外的东西：至少在字符边界
        assert_eq!(truncate_chars("The quick brown fox", 9), "The quick…");
        let long: String = std::iter::repeat('字').take(500).collect();
        let cut = truncate_chars(&long, BODY_SYNOPSIS_MAX);
        assert_eq!(cut.chars().count(), BODY_SYNOPSIS_MAX + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn excerpt_collapses_whitespace() {
        assert_eq!(excerpt("  第一行\n\n第二行\t第三行  ", 100), "第一行 第二行 第三行");
        assert_eq!(excerpt("a   b\r\nc", 100), "a b c");
        assert_eq!(excerpt("", 100), "");
        assert_eq!(excerpt("一二三四五六七", 4), "一二三四…");
    }

    #[test]
    fn body_fallback_skips_title_heading_furniture_and_truncates() {
        let body = "# 第一章\n\n雨夜，海风很咸。她推开门。\n\n潮水退了。\n";
        let s = synopsis_from_body(body, "第一章", 110);
        assert_eq!(s, "雨夜，海风很咸。她推开门。 潮水退了。");
        assert!(!s.contains("第一章"), "与标题相同的标题行不该重复进摘要");

        // front matter / 代码围栏 / 分隔线 / 引用 / 列表记号都剥掉
        let body = "---\ntitle: x\n---\n\n# 别的标题\n\n> 引用一句\n\n- 第一件事\n- 第二件事\n\n```\ncode();\n```\n\n---\n\n1. 有序一件\n";
        let s = synopsis_from_body(body, "第一章", 110);
        assert_eq!(s, "别的标题 引用一句 第一件事 第二件事 有序一件");

        // 只有标题行（和标题相同）→ 没有摘要
        assert_eq!(synopsis_from_body("# 第一章\n\n", "第一章", 110), "");
        assert_eq!(synopsis_from_body("", "第一章", 110), "");

        // 超长截断并带省略号
        let long = format!("# 第一章\n\n{}\n", "她走过长长的走廊。".repeat(30));
        let s = synopsis_from_body(&long, "第一章", 40);
        assert_eq!(s.chars().count(), 41);
        assert!(s.ends_with('…'));
        assert!(!s.contains('#'));
    }

    #[test]
    fn manifest_synopsis_wins_and_body_is_only_a_fallback() {
        let (s, from_body) = board_synopsis("  作者自写的摘要\n第二行  ", Some("# 第一章\n\n正文第一段。"), "第一章");
        assert_eq!(s, "作者自写的摘要 第二行");
        assert!(!from_body, "manifest 有摘要就不该回退正文");
        let (s, from_body) = board_synopsis("   \n ", Some("# 第一章\n\n正文第一段。"), "第一章");
        assert_eq!(s, "正文第一段。");
        assert!(from_body);
        let (s, from_body) = board_synopsis("", None, "第一章");
        assert_eq!(s, "");
        assert!(!from_body);
        let (s, from_body) = board_synopsis("", Some("# 第一章\n"), "第一章");
        assert_eq!(s, "");
        assert!(!from_body);
        // manifest 摘要也按上限截断
        let long = "甲".repeat(400);
        let (s, from_body) = board_synopsis(&long, None, "t");
        assert!(!from_body);
        assert_eq!(s.chars().count(), MANIFEST_SYNOPSIS_MAX + 1);
    }

    // ---- 文案：字数 / 状态 / 时间 ----

    #[test]
    fn words_status_and_time_texts() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1234), "1,234");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(words_text(1234, true, true), "1,234 字");
        assert_eq!(words_text(0, true, true), "0 字");
        assert_eq!(words_text(1, true, false), "1 word");
        assert_eq!(words_text(1234, true, false), "1,234 words");
        assert_eq!(words_text(0, true, false), "0 words");
        assert_eq!(words_text(0, false, true), "—", "没读正文、manifest 也没缓存 → 不假装是 0");
        assert_eq!(words_text(88, false, true), "88 字", "manifest 缓存可作退路");

        assert_eq!(status_text(Some(DocStatus::Draft), true), "草稿");
        assert_eq!(status_text(Some(DocStatus::Revising), true), "修订");
        assert_eq!(status_text(Some(DocStatus::Final), true), "定稿");
        assert_eq!(status_text(Some(DocStatus::Draft), false), "Draft");
        assert_eq!(status_text(Some(DocStatus::Revising), false), "Revising");
        assert_eq!(status_text(Some(DocStatus::Final), false), "Final");
        assert_eq!(status_text(None, true), "—");
        assert_eq!(status_text(None, false), "—");

        // 2026-12-15 00:30 UTC → 本地 08:30
        let t = orditex_store::clock::days_from_civil(2026, 12, 15) * 86_400 + 30 * 60;
        assert_eq!(format_mtime(t), "2026-12-15 08:30");
        assert_eq!(format_mtime(0), "1970-01-01 08:00");
        // 20:00 UTC 跨到第二天 04:00
        assert_eq!(format_mtime(t + 19 * 3600 + 30 * 60), "2026-12-16 04:00");
        // 年末跨年
        let y = orditex_store::clock::days_from_civil(2026, 12, 31) * 86_400 + 20 * 3600;
        assert_eq!(format_mtime(y), "2027-01-01 04:00");
    }

    // ---- 重排：纯计算 ----

    #[test]
    fn plan_move_up_down_front_back() {
        let s = sibs(&["a", "b", "c", "d"]);
        // 上移一格：b → 最前（gap = pos - 1 = 0）
        assert_eq!(
            plan_move(&s, "b", &BoardTarget::Index(0)),
            MoveOutcome::Move { order: sibs(&["b", "a", "c", "d"]), new_pos: 0 }
        );
        // 上移一格：c → 1（gap = 1）
        assert_eq!(
            plan_move(&s, "c", &BoardTarget::Index(1)),
            MoveOutcome::Move { order: sibs(&["a", "c", "b", "d"]), new_pos: 1 }
        );
        // 下移一格：b → 2（gap = pos + 2 = 3）
        assert_eq!(
            plan_move(&s, "b", &BoardTarget::Index(3)),
            MoveOutcome::Move { order: sibs(&["a", "c", "b", "d"]), new_pos: 2 }
        );
        // 到最前 / 到最后
        assert_eq!(
            plan_move(&s, "d", &BoardTarget::Index(0)),
            MoveOutcome::Move { order: sibs(&["d", "a", "b", "c"]), new_pos: 0 }
        );
        assert_eq!(
            plan_move(&s, "a", &BoardTarget::Index(4)),
            MoveOutcome::Move { order: sibs(&["b", "c", "d", "a"]), new_pos: 3 }
        );
        // Before / After
        assert_eq!(
            plan_move(&s, "d", &BoardTarget::Before("b".into())),
            MoveOutcome::Move { order: sibs(&["a", "d", "b", "c"]), new_pos: 1 }
        );
        assert_eq!(
            plan_move(&s, "a", &BoardTarget::After("b".into())),
            MoveOutcome::Move { order: sibs(&["b", "a", "c", "d"]), new_pos: 1 }
        );
        // 单元素列表怎么拖都不动
        let one = sibs(&["only"]);
        assert_eq!(plan_move(&one, "only", &BoardTarget::Index(0)), MoveOutcome::Unchanged);
        assert_eq!(plan_move(&one, "only", &BoardTarget::Index(1)), MoveOutcome::Unchanged);
    }

    #[test]
    fn plan_move_unchanged_out_of_range_and_cross_parent() {
        let s = sibs(&["a", "b", "c", "d"]);
        // 原位（含拖到自己前后、正好是当前卡位）
        for t in [BoardTarget::Index(0), BoardTarget::Index(1), BoardTarget::Before("a".into()), BoardTarget::After("a".into()), BoardTarget::Before("b".into())] {
            assert_eq!(plan_move(&s, "a", &t), MoveOutcome::Unchanged, "{t:?}");
        }
        // 越界
        assert_eq!(plan_move(&s, "a", &BoardTarget::Index(5)), MoveOutcome::OutOfRange);
        assert_eq!(plan_move(&s, "a", &BoardTarget::Index(usize::MAX)), MoveOutcome::OutOfRange);
        // 自己不在同级名单里
        assert_eq!(plan_move(&s, "z", &BoardTarget::Index(0)), MoveOutcome::NotFound);
        // 目标是别的文件夹的稿子（不在本父级的同级名单里）→ 跨父级拒绝
        assert_eq!(plan_move(&s, "a", &BoardTarget::Before("第二章/x".into())), MoveOutcome::CrossParent);
        assert_eq!(plan_move(&s, "a", &BoardTarget::After("第二章/x".into())), MoveOutcome::CrossParent);
        // 空名单
        assert_eq!(plan_move(&[], "a", &BoardTarget::Index(0)), MoveOutcome::NotFound);
    }

    #[test]
    fn plan_move_is_always_a_permutation_and_new_pos_is_honest() {
        let s = sibs(&["a", "b", "c", "d", "e"]);
        for from in 0..s.len() {
            for gap in 0..=s.len() {
                match plan_move(&s, &s[from], &BoardTarget::Index(gap)) {
                    MoveOutcome::Move { order, new_pos } => {
                        let mut sorted = order.clone();
                        sorted.sort();
                        assert_eq!(sorted, s, "from={from} gap={gap} 不是原名单的排列");
                        assert_eq!(order[new_pos], s[from], "from={from} gap={gap} new_pos 与结果不符");
                        assert!(new_pos != from);
                        // 手工验证：去掉被挪项后按 gap 语义插入
                        let mut want = s.clone();
                        let item = want.remove(from);
                        let idx = if gap > from { gap - 1 } else { gap };
                        want.insert(idx, item);
                        assert_eq!(order, want, "from={from} gap={gap}");
                    }
                    MoveOutcome::Unchanged => {
                        let idx = if gap > from { gap - 1 } else { gap };
                        assert_eq!(idx, from, "from={from} gap={gap} 只有原位才该 Unchanged");
                    }
                    other => panic!("from={from} gap={gap} 意外结果 {other:?}"),
                }
            }
        }
    }

    #[test]
    fn can_move_respects_parent_bounds_and_missing_files() {
        let docs = vec![
            sample_doc("a.md", "", true),
            sample_doc("b.md", "", true),
            sample_doc("gone.md", "", false),
            sample_doc("P/d1.md", "P", true),
            sample_doc("P/d2.md", "P", true),
        ];
        assert!(!can_move(&docs, None, -1));
        assert!(!can_move(&docs, Some("a.md"), -1), "第一篇不能再前移");
        assert!(can_move(&docs, Some("a.md"), 1));
        assert!(can_move(&docs, Some("b.md"), -1));
        assert!(can_move(&docs, Some("b.md"), 1), "后面还有缺失的占位，可以越过它");
        assert!(!can_move(&docs, Some("gone.md"), -1), "缺失文件不能调序");
        assert!(!can_move(&docs, Some("gone.md"), 1));
        assert!(!can_move(&docs, Some("P/d1.md"), -1), "父级不同不能互相移动");
        assert!(can_move(&docs, Some("P/d1.md"), 1));
        assert!(!can_move(&docs, Some("P/d2.md"), 1), "P 组最后一篇");
        assert!(!can_move(&docs, Some("nope.md"), 1));
    }

    // ---- 拖拽落点 ----

    #[test]
    fn resolve_drop_picks_side_and_flags_cross_parent() {
        let cards = vec![
            ("a.md".to_string(), "".to_string(), Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(100.0, 136.0))),
            ("b.md".to_string(), "".to_string(), Rect::from_min_max(Pos2::new(112.0, 0.0), Pos2::new(212.0, 136.0))),
            ("c.md".to_string(), "P".to_string(), Rect::from_min_max(Pos2::new(224.0, 0.0), Pos2::new(324.0, 136.0))),
        ];
        // 指针还在被拖的卡片自己身上 → 没有落点
        assert_eq!(resolve_drop(Pos2::new(50.0, 60.0), "a.md", "", &cards), DropHit::None);
        // b 的前缘（左半）/ 后缘（右半）
        assert_eq!(
            resolve_drop(Pos2::new(130.0, 60.0), "a.md", "", &cards),
            DropHit::Card { rel: "b.md".into(), side: DropSide::Before, same_parent: true }
        );
        assert_eq!(
            resolve_drop(Pos2::new(200.0, 60.0), "a.md", "", &cards),
            DropHit::Card { rel: "b.md".into(), side: DropSide::After, same_parent: true }
        );
        // 卡缝里（扩半条缝后）归给最近的 b
        assert_eq!(
            resolve_drop(Pos2::new(116.0, 60.0), "a.md", "", &cards),
            DropHit::Card { rel: "b.md".into(), side: DropSide::Before, same_parent: true }
        );
        // 跨父级：c 属于 P，被拖的 a 属于根 → same_parent=false（界面据此提示、不画插入条）
        assert_eq!(
            resolve_drop(Pos2::new(240.0, 60.0), "a.md", "", &cards),
            DropHit::Card { rel: "c.md".into(), side: DropSide::Before, same_parent: false }
        );
        // 空白处
        assert_eq!(resolve_drop(Pos2::new(900.0, 60.0), "a.md", "", &cards), DropHit::None);
        // P 组的 c 往根级 b 拖也是跨父级
        assert_eq!(
            resolve_drop(Pos2::new(120.0, 60.0), "c.md", "P", &cards),
            DropHit::Card { rel: "b.md".into(), side: DropSide::Before, same_parent: false }
        );
    }

    // ---- 虚拟化窗口 / 滚动揭示 ----

    #[test]
    fn visible_row_window_matches_fixed_row_math() {
        assert_eq!(visible_row_window(0.0, 240.0, 32.0, 200), (0, 8));
        assert_eq!(visible_row_window(0.0, 224.0, 32.0, 200), (0, 7));
        // 滚到第 9.9 行开头：9..18
        assert_eq!(visible_row_window(316.8, 240.0, 32.0, 200), (9, 18));
        // 滚到底：最后一行一定在窗口里，且区间不越界
        assert_eq!(visible_row_window(10_000.0, 240.0, 32.0, 200), (200, 200));
        // 贴着底：视口盖住 192.5..200 行 → 从 192 行画起，最后一行（199）一定在窗口里
        assert_eq!(visible_row_window(200.0 * 32.0 - 240.0, 240.0, 32.0, 200), (192, 200));
        // 空表 / 零高度
        assert_eq!(visible_row_window(0.0, 240.0, 32.0, 0), (0, 0));
        assert_eq!(visible_row_window(0.0, 0.0, 32.0, 10), (0, 0));
        // 150 行的表：任何位置可见窗口都远小于总行数
        for top in [0.0_f32, 100.0, 1000.0, 3000.0, 4560.0] {
            let (a, b) = visible_row_window(top, 240.0, 32.0, 150);
            assert!(b - a <= 9, "top={top} 窗口 {a}..{b} 过大");
            assert!(b <= 150 && a < b);
        }
    }

    #[test]
    fn reveal_offset_only_moves_when_selection_is_out_of_view() {
        // 已在窗口里：不动
        assert_eq!(reveal_offset(0.0, 0.0, 32.0, 240.0, 1000.0), None);
        assert_eq!(reveal_offset(0.0, 208.0, 240.0, 240.0, 1000.0), None);
        assert_eq!(reveal_offset(320.0, 320.0, 352.0, 240.0, 1000.0), None);
        // 在窗口上方：贴到上缘
        assert_eq!(reveal_offset(320.0, 100.0, 132.0, 240.0, 1000.0), Some(100.0));
        // 在窗口下方：贴到下缘
        assert_eq!(reveal_offset(0.0, 300.0, 332.0, 240.0, 1000.0), Some(92.0));
        // 超过最大滚动：夹到 max_scroll
        assert_eq!(reveal_offset(0.0, 900.0, 932.0, 240.0, 400.0), Some(400.0));
        assert_eq!(reveal_offset(350.0, 100.0, 132.0, 240.0, 400.0), Some(100.0));
        // 视口还没量出来（首帧）：把选中项放到顶上
        assert_eq!(reveal_offset(0.0, 64.0, 96.0, 0.0, 400.0), Some(64.0));
        // 负偏移当 0
        assert_eq!(reveal_offset(-10.0, 0.0, 32.0, 240.0, 400.0), None);
    }

    // ---- 读屏名字 / 中英两套 ----

    #[test]
    fn accessible_names_carry_title_words_and_volume_but_never_status() {
        let mut d = sample_doc("第一卷/第一章.md", "第一卷", true);
        d.title = "第一章".into();
        d.volume = "第一卷".into();
        // 底层 meta.status 仍可能读到旧值；产品简化批三后读屏名字绝不再念草稿/修订/定稿。
        d.status = Some(DocStatus::Revising);
        d.words = 1234;
        d.words_measured = true;
        d.modified_text = "2026-12-15 08:30".into();
        let card = card_a11y_name(&d, true);
        for want in ["第一章", "1,234 字", "卷：第一卷"] {
            assert!(card.contains(want), "中文卡片读屏名缺「{want}」：{card}");
        }
        for banned in ["状态", "草稿", "修订", "定稿"] {
            assert!(!card.contains(banned), "卡片读屏名不应再有状态词「{banned}」：{card}");
        }
        let row = row_a11y_name(&d, true);
        for want in ["第一章", "1,234 字", "修改于 2026-12-15 08:30"] {
            assert!(row.contains(want), "兼容大纲函数读屏名缺「{want}」：{row}");
        }
        assert!(!row.contains("修订") && !row.contains("状态"));
        let mut en = d.clone();
        en.volume = "Volume One".into();
        let en_card = card_a11y_name(&en, false);
        for want in ["第一章", "1,234 words", "Volume: Volume One"] {
            assert!(en_card.contains(want), "英文卡片读屏名缺「{want}」：{en_card}");
        }
        assert!(!en_card.contains("Status") && !en_card.contains("Revising"), "{en_card}");
        let en_row = row_a11y_name(&en, false);
        assert!(en_row.contains("Modified 2026-12-15 08:30"), "{en_row}");
        // 没有状态、没有卷、没有字数缓存
        let bare = sample_doc("x.md", "", true);
        assert_eq!(card_a11y_name(&bare, true), "x.md，0 字");
        assert_eq!(row_a11y_name(&bare, false), "x.md, 0 words, Modified —");
        // 缺失：名字里带「缺失 / Missing」，不当成 0 字
        let missing = sample_doc("lost.md", "", false);
        assert!(card_a11y_name(&missing, true).contains("缺失"));
        assert!(card_a11y_name(&missing, false).contains("Missing"));
        assert!(row_a11y_name(&missing, true).contains("缺失"));
        assert!(row_a11y_name(&missing, false).contains("Missing"));
        assert!(!card_a11y_name(&missing, false).contains('字'));
    }

    #[test]
    fn english_copy_has_no_chinese_and_both_languages_are_complete() {
        let en: Vec<String> = vec![
            title_text(false).into(),
            close_a11y(false).into(),
            tab_list_name(false).into(),
            open_label(false).into(),
            move_up_label(false).into(),
            move_down_label(false).into(),
            undo_label(false).into(),
            no_project_copy(false).0.into(),
            no_project_copy(false).1.into(),
            empty_project_copy(false).0.into(),
            empty_project_copy(false).1.into(),
            all_archived_copy(false).0.into(),
            all_archived_copy(false).1.into(),
            all_missing_copy(false).into(),
            hint_text(BoardView::Corkboard, false).into(),
            hint_text(BoardView::Outliner, false).into(),
            drag_hint_text(false).into(),
            drag_cross_hint(false).into(),
            move_success_toast(false).into(),
            undo_toast(false).into(),
            move_success_note(false, 2, 5),
            cross_parent_note(false).into(),
            missing_move_note(false).into(),
            not_found_move_note(false).into(),
            save_fail_note(false, "denied"),
            cannot_open_missing_note(false, "Lost"),
            cannot_open_note(false, "Lost"),
            BoardView::Corkboard.label(false).into(),
            BoardView::Outliner.label(false).into(),
            missing_text(false).into(),
            empty_preview_text(false).into(),
            unavailable_preview_text(false).into(),
            words_text(42, true, false),
        ];
        for s in &en {
            assert!(!has_cjk(s), "英文文案夹了中文：{s}");
            assert!(!s.trim().is_empty());
        }
        // 中文都在，且关键动词两套一致
        assert_eq!(title_text(true), "卡片");
        assert_eq!(title_text(false), "Corkboard");
        assert_eq!(MainView::ALL, [MainView::Editor, MainView::Corkboard], "顶栏只有 正文|卡片 两态，大纲不在入口表");
        assert!(!MainView::ALL.contains(&MainView::Outliner));
        assert_eq!(open_label(true), "打开文档");
        assert_eq!(open_label(false), "Open document");
        assert_eq!(move_up_label(true), "前移");
        assert_eq!(move_down_label(true), "后移");
        assert_eq!(undo_label(true), "撤销");
        assert_eq!(move_success_toast(true), "已调整顺序");
        assert_eq!(undo_toast(true), "已撤销调整");
        assert!(move_success_note(true, 2, 5).contains("第 2 位"));
        assert!(move_success_note(false, 2, 5).contains("position 2 of 5"));
        assert!(save_fail_note(true, "只读").contains("只读"));
        assert!(cannot_open_missing_note(true, "第一章").contains("第一章"));
        assert_eq!(BoardView::Corkboard.other(), BoardView::Outliner);
        assert_eq!(BoardView::Outliner.other(), BoardView::Corkboard);
        assert_eq!(BoardView::default(), BoardView::Corkboard);
        // 面板常量：默认状态是空的
        let st = BoardState::default();
        assert_eq!(st.view, BoardView::Corkboard);
        assert!(st.docs.is_empty() && st.selected.is_none() && st.hits.cards.is_empty());
        assert_eq!(st.outline_painted, 0);
        assert_eq!(st.cards_painted, 0);
        assert!(st.hits.panel == Rect::NOTHING);
    }

    // ---- 产品简化批三：卡片正文预览（多行 / 截断 / 空态 / 优先实际正文） ----

    #[test]
    fn body_preview_is_actual_multiline_opening_and_truncates_with_ellipsis() {
        let body = "# 第一章\n\n雨开始下了。\n第二行仍是正文。\n\n第三段有风声。\n第四段不会被选中。\n";
        // 标题行与文档标题相同 → 不重复；保留前三行正文的换行，第四行起省略。
        let p = body_preview_from_body(body, "第一章", BODY_PREVIEW_MAX_CHARS);
        assert_eq!(p, "雨开始下了。\n第二行仍是正文。\n第三段有风声。…", "多行实际正文预览：{p:?}");
        assert!(!p.contains("第一章") && !p.contains("第四段"), "不该重复标题或越过三行：{p:?}");
        // 字符上限：长首行被截断并补省略号，不切坏多字节。
        let long = "雨".repeat(300);
        let p2 = body_preview_from_body(&long, "t", 40);
        assert_eq!(p2.chars().count(), 41, "40 字符 + 省略号：{p2:?}");
        assert!(p2.ends_with('…'));
        // 单行短文档：原样多行之外的单行；空白/空文档 → 空串（交给卡片空态）。
        assert_eq!(body_preview_from_body("只有一行正文。", "标题", BODY_PREVIEW_MAX_CHARS), "只有一行正文。");
        assert_eq!(body_preview_from_body("", "标题", BODY_PREVIEW_MAX_CHARS), "");
        assert_eq!(body_preview_from_body("---\na: 1\n---\n\n# 标题\n\n  \n", "标题", BODY_PREVIEW_MAX_CHARS), "");
        // front matter/围栏/分隔线剥掉，引用与列表去掉记号，正文保留换行。
        let md = "---\ntitle: x\n---\n> 引用一句\n- 列表一\n2. 列表二\n```\ncode ignored\n```\n---\n末尾\n";
        let p3 = body_preview_from_body(md, "标题", BODY_PREVIEW_MAX_CHARS);
        assert_eq!(p3, "引用一句\n列表一\n列表二…", "清理后多行：{p3:?}");
    }

    #[test]
    fn preview_placeholder_distinguishes_empty_document_from_unreadable_or_missing() {
        let mut d = sample_doc("empty.md", "", true);
        d.body_loaded = true; // 读到了，但正文为空
        assert_eq!(preview_placeholder(&d, true), Some("（空文档）"));
        assert_eq!(preview_placeholder(&d, false), Some("(Empty document)"));
        d.body_loaded = false; // 存在但超过 4MiB 未读取
        assert_eq!(preview_placeholder(&d, true), Some("（文档较大，暂不预览正文）"));
        assert_eq!(preview_placeholder(&d, false), Some("(Document too large to preview)"));
        d.exists = false; // 缺失：页脚已有「缺失」，正文区不重复占位
        assert_eq!(preview_placeholder(&d, true), None);
        let mut ok = sample_doc("ok.md", "", true);
        ok.body_loaded = true;
        ok.body_preview = "雨开始下了。".into();
        assert_eq!(preview_placeholder(&ok, true), None, "有正文时不显示占位");
    }
}
