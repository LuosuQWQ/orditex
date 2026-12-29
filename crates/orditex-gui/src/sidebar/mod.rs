//! 侧栏（P9）：**一个渲染器，三个数据源**。
//!
//! - `Binder`：工程 manifest 顺序（≠ 磁盘顺序），可拖拽排序
//! - `Files`：目录树，带上溯 / 换根 / 忽略规则
//! - `Toc`：文档标题目录（非工程文件有 Markdown 标题时出现，排在「文件」右侧）
//!
//! 三者都归一成 `Row`，只走同一套绘制与交互。1 万节点只画可见的几十行。
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, Rect, Sense, Vec2};

use orditex_core::layout::DocStatus;

use crate::app::OrditexApp;
use crate::theme;

pub mod actions;
pub mod build;
mod natural_sort;
pub mod view;

/// 侧栏当前看的是什么
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Binder,
    Files,
    Toc,
}

impl Mode {
    pub fn title(self, lang: crate::i18n::Lang) -> &'static str {
        let zh = lang == crate::i18n::Lang::Zh;
        match self {
            Mode::Binder => if zh { "工程" } else { "Project" },
            Mode::Files => if zh { "文件" } else { "Files" },
            Mode::Toc => if zh { "目录" } else { "Contents" },
        }
    }
    /// 当前状态下该有哪些模式。
    ///
    /// 设计变更（2026-12-11 用户验收 I-13）：
    /// 侧栏模式**不该靠点击循环切换**，而是跟着"你打开的是什么"自动出现：
    /// - 开了工程 → 只有工程（Binder）与文件；工程稿的 Markdown 标题不再生成侧栏「目录」
    /// - 非工程文件、且当前文档含标题 → 文件 + 目录（目录在右）；没有标题的文件不显示目录
    /// - 都不是 → 文件
    pub fn available(has_project: bool, has_toc: bool) -> Vec<Mode> {
        match (has_project, has_toc) {
            // Project mode has only Binder + Files. Markdown headings in a project document are NOT a
            // sidebar mode; the old heading-outline "目录/Contents" tab must never surface inside a project.
            (true, _) => vec![Mode::Binder, Mode::Files],
            // Non-project file with headings: Files on the left, Contents on its right. Files without headings only show Files.
            (false, true) => vec![Mode::Files, Mode::Toc],
            (false, false) => vec![Mode::Files],
        }
    }

    pub fn next(self) -> Self {
        match self {
            Mode::Binder => Mode::Files,
            Mode::Files => Mode::Toc,
            Mode::Toc => Mode::Binder,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Doc,
    Folder,
    /// pdf / epub / 图片：交给系统程序
    External,
    /// OneDrive 冲突汇总行
    Conflict,
    /// 磁盘上找不到（manifest 有、文件没了）
    Missing,
    Section,
    /// **归档区**（`.orditex/archive`）：不是普通目录 —— 右键给「清空归档 / 删除」，
    /// 不能重命名、不能拖进去（docs/32 §二）。
    Archive,
}

/// F-22：侧栏按元数据筛选。只影响侧栏显示哪几行 —— 不改 manifest、不删数据、不移动节点；
/// 切回 [`MetaFilter::All`] 一切照旧。筛选只在工程（Binder）视图生效，文件模式 / 目录模式不筛。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MetaFilter {
    /// 全部（不过滤）
    #[default]
    All,
    /// 只看某个状态的文档
    Status(DocStatus),
}

impl MetaFilter {
    /// 四个筛选项，按界面顺序：全部 / 草稿 / 修订 / 定稿。
    pub const ALL: [MetaFilter; 4] = [
        MetaFilter::All,
        MetaFilter::Status(DocStatus::Draft),
        MetaFilter::Status(DocStatus::Revising),
        MetaFilter::Status(DocStatus::Final),
    ];
    /// 界面上那一小段控件里的字。
    pub fn label(self, zh: bool) -> &'static str {
        match self {
            MetaFilter::All => {
                if zh {
                    "全部"
                } else {
                    "All"
                }
            }
            MetaFilter::Status(s) => s.label(zh),
        }
    }
    /// 稳定的英文 key（egui id / 用例用）。
    pub fn key(self) -> &'static str {
        match self {
            MetaFilter::All => "all",
            MetaFilter::Status(s) => s.as_str(),
        }
    }
    /// 状态为 `status` 的文档在这一筛选下显不显示。没有状态（None）的文档只在「全部」里出现。
    pub fn shows(self, status: Option<DocStatus>) -> bool {
        match self {
            MetaFilter::All => true,
            MetaFilter::Status(want) => status == Some(want),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    /// 唯一 key：相对路径（Toc 用 `章节目录+序号`）
    pub key: String,
    pub title: String,
    pub depth: u16,
    pub kind: RowKind,
    pub has_children: bool,
    pub expanded: bool,
    /// manifest 的 label（莫兰迪色条）
    pub label: Option<String>,
    /// 状态（草稿/成稿…）
    pub status: Option<String>,
    pub words: u32,
    pub favorite: bool,
    /// 这一行对应的磁盘路径（Binder/File 有，Toc 无）
    pub path: Option<PathBuf>,
    /// 前一个兄弟节点，用于"插到它后面"
    pub prev_sibling: Option<String>,
    /// 已经在归档区里（manifest `meta.archived`）
    pub archived: bool,
    /// 用户锁了（manifest `meta.locked`）：禁止编辑、禁止归档（用户 #8）
    pub locked: bool,
}

impl Row {
    pub fn icon(&self) -> &'static str {
        match self.kind {
            RowKind::Folder => "▸",
            RowKind::Doc => "·",
            RowKind::External => "↗",
            RowKind::Conflict => "!",
            RowKind::Missing => "?",
            RowKind::Section => "",
            RowKind::Archive => "▣",
        }
    }
}

/// 拖拽中的状态
#[derive(Debug, Clone)]
pub struct DragState {
    pub key: String,
    pub start: egui::Pos2,
    pub active: bool,
    /// 落点行 key
    pub target: Option<String>,
    /// true = 放进目标内部，false = 插到目标前面
    pub into: bool,
}

/// 侧栏的全部可变状态（放在 app 里）
pub struct SidebarState {
    pub mode: Option<Mode>,
    pub expanded: HashSet<String>,
    pub selected: Option<String>,
    /// (key, 编辑中的名字)
    pub renaming: Option<(String, String)>,
    /// 重命名输入框已经失焦（失焦后不再抢焦点，否则编辑器和它抢同一批按键）
    pub rename_blurred: bool,
    /// 侧栏自己的连击判定（和编辑区一致，不信 egui 的 double_clicked）
    pub last_click_key: String,
    pub last_click_at: f64,
    /// 重命名输入框是否已经拿到过焦点（拿到过再丢 = 用户点了别处）
    pub rename_focused: bool,
    pub drag: Option<DragState>,
    /// 批 A：本帧拖动 ghost 的绘制矩形（None=没有 ghost）；只读探针，供无头验证 1:1 跟手/取消清除。
    pub drag_ghost_rect: Option<Rect>,
    /// 批 B：本帧最后画出的选中/多选竖条矩形与 (row key, 文档/归档图标槽) 探针；只读，供绘制几何回归。
    pub row_bar_hit: Option<Rect>,
    pub row_icon_hit: Option<(String, Rect)>,
    pub scroll: f32,
    /// 行缓存（1 万节点时不每帧重建）
    pub rows: Vec<Row>,
    pub rows_dirty: bool,
    /// PERF-01 诊断计数：`invalidate()` 被调用次数（可核对普通输入是否触发侧栏失效）。
    pub invalidation_count: u64,
    /// 上次重建时的节点数，用于判断是否需要重建
    pub rows_stamp: u64,
    /// 后台扫描目录的接收端（`(戳, rx)`）：属于**这个 app 自己**。
    /// 以前是 `build.rs` 里的进程级 static，两个 app（无头用例并行）会互相顶掉扫描。
    pub pending_rows: Option<(u64, std::sync::mpsc::Receiver<Vec<Row>>)>,
    /// 文件模式的**浏览根**。
    ///
    /// 以前 `sidebar_root()` 直接取"当前文档所在目录"，于是点开 `章节/第二章.md` 之后
    /// 侧栏根就变成了 `章节/`，再也回不到上级（用户报的"没有返回上级按钮"）。
    /// 现在浏览根一旦确定就**不动**，用户点「返回上级」才变；打开工程时重置。
    pub browse: Option<PathBuf>,
    /// 「返回下级」的历史：点一次「返回上级」就把当时所在的目录压进来，
    /// 点「返回下级」就弹出来跳回去（栈，和浏览器的后退/前进一个道理）。
    /// 打开工程时清空（跨工程跳回去没意义）。
    pub forward: Vec<PathBuf>,
    /// Toast 提示（拖拽失败等）
    pub toast: Option<(String, f64)>,
    /// 侧栏面板矩形。**底栏必须完全落在它里面**（用户 #1：这是侧栏的底栏，
    /// 不是页面底栏；用例 `sidebar_footer_is_inside_the_sidebar` 就断言这条）。
    pub panel_rect: Rect,
    /// 底栏这一帧的热区与 tooltip（用例/截图脚本共用）
    pub footer_hits: actions::FooterHits,
    /// 列表行这一帧的矩形（`(key, rect)`）：用例和截图脚本按它定位行
    pub row_hits: Vec<(String, Rect)>,
    /// 行尾图标（归档 / 锁）的热区
    pub tail_hits: Vec<actions::TailHit>,
    /// 行尾归档图标上"按下"的是哪一行（松开时判定一次点击，见 `view::list`）
    pub tail_pressed: Option<String>,
    /// 右键菜单（`Some` = 开着）
    pub menu: Option<actions::MenuState>,
    /// 菜单本帧的矩形（用例/截图脚本按它点菜单项）
    pub menu_hits: Option<Rect>,
    /// 「确认 / 取消」卡片（删除类动作的唯一入口）
    pub confirm: Option<actions::ConfirmState>,
    /// 确认卡片本帧的两个按钮矩形
    pub confirm_hits: Option<actions::ConfirmHits>,
    /// 连续预览 R2：**显式** Ctrl+左键选入的有序相对路径（这些行显示 accent 多选态/读屏后缀）。
    /// 隐式自动纳入的当前活动普通工程稿另存 `stitch_base`，不重复放进这里，因此不会显示成已 Ctrl 选过。
    pub stitch_selected: Vec<String>,
    /// 自动纳入拼接的当前普通工程稿（工程 Binder 相对路径）；被用户 Ctrl 排除后仍记住是谁被排除。
    pub stitch_base: Option<String>,
    /// 当前 `stitch_base` 是否被用户显式排除（Ctrl 点已纳入的当前篇）；为 true 时不会自动加回。
    pub stitch_base_excluded: bool,
    /// R3：本帧实际画出的行尾顺序数字尾标探针（每帧重算；普通文档/未进入拼接时为空）。
    pub stitch_badges: Vec<crate::stitch::StitchBadge>,
    /// 多选/拼接预览的就地提示（如：预览有未保存修改，暂不能改选；不支持的文档）。同时会进 last_error/toast。
    pub stitch_notice: Option<String>,
    /// F-22：工程（Binder）视图的状态筛选。只影响侧栏显示，不改 manifest、不丢数据。
    pub filter: MetaFilter,
    /// F-22：筛选行本帧四个选项的热区（`(筛选项, 矩形)`，顺序：全部 / 草稿 / 修订 / 定稿）。
    /// 没有画筛选行（非工程 / 文件模式 / 目录模式）时为空。
    pub filter_hits: Vec<(MetaFilter, Rect)>,
    /// P3b：下一帧把 Binder 滚到回收站节点（`open_trash` 调出时置位；列表量完内容高后消费）。
    pub trash_reveal: bool,
    /// P3b：键盘焦点此刻是否落在回收站段的某个自绘控件上（只有这时 Trash 层才暂收键盘）。
    pub trash_keyboard_focus: bool,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            mode: None,
            expanded: HashSet::new(),
            selected: None,
            renaming: None,
            rename_blurred: false,
            last_click_key: String::new(),
            last_click_at: 0.0,
            rename_focused: false,
            drag: None,
            drag_ghost_rect: None,
            row_bar_hit: None,
            row_icon_hit: None,
            scroll: 0.0,
            rows: Vec::new(),
            rows_dirty: false,
        invalidation_count: 0,
            rows_stamp: 0,
            pending_rows: None,
            browse: None,
            forward: Vec::new(),
            toast: None,
            // `Rect` 没有 `Default`（egui 0.29）：面板矩形"还没画过"就是 NOTHING
            panel_rect: Rect::NOTHING,
            footer_hits: actions::FooterHits::default(),
            row_hits: Vec::new(),
            tail_hits: Vec::new(),
            tail_pressed: None,
            menu: None,
            menu_hits: None,
            confirm: None,
            confirm_hits: None,
            stitch_selected: Vec::new(),
            stitch_base: None,
            stitch_base_excluded: false,
            stitch_badges: Vec::new(),
            stitch_notice: None,
            filter: MetaFilter::All,
            filter_hits: Vec::new(),
            trash_reveal: false,
            trash_keyboard_focus: false,
        }
    }
}

impl SidebarState {
    pub fn mode(&self) -> Mode {
        self.mode.unwrap_or(Mode::Files)
    }
    pub fn invalidate(&mut self) {
        self.rows_dirty = true;
        self.invalidation_count = self.invalidation_count.saturating_add(1);
    }
    pub fn toast(&mut self, msg: impl Into<String>, now: f64) {
        self.toast = Some((msg.into(), now));
    }
    pub fn toggle(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_string());
        }
        self.rows_dirty = true;
    }
    /// F-22：换筛选条件。只改显示：把行缓存标脏、滚动回顶；manifest 一个字节都不动。
    pub fn set_filter(&mut self, f: MetaFilter) {
        if self.filter != f {
            self.filter = f;
            self.scroll = 0.0;
            self.invalidate();
        }
    }
}

pub const ROW_H: f32 = 34.0;
pub const INDENT: f32 = 18.0;
pub const WIDTH: f32 = 220.0;
pub const WIDTH_MIN: f32 = 180.0;
pub const WIDTH_MAX: f32 = 400.0;
pub const COLLAPSED_W: f32 = 14.0;

pub fn draw(ui: &mut egui::Ui, app: &mut OrditexApp) {
    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::Rounding::ZERO, theme::sidebar());

    // 行缓存：戳（模式/浏览根/展开集合）变了才重建。
    // 文件模式在后台线程里走目录，UI 线程只用 try_recv 非阻塞取结果；
    // 完成时线程请求重绘。切根后旧行先清掉，不能把旧列表当新目录做文件操作。
    let want = build::stamp(app);
    if app.sidebar.rows_dirty || app.sidebar.rows_stamp != want {
        if let Some(rows) = build::rows_async(app, ui.ctx()) {
            app.sidebar.rows = rows;
            app.sidebar.rows_stamp = want;
            app.sidebar.rows_dirty = false;
        }
    }

    app.sidebar.panel_rect = rect;
    view::header(ui, rect, app);
    // 侧栏**自己的**底栏：图标按钮，和侧栏同宽、贴在侧栏最下方（用户 #1/#2/#9）。
    // 页面没有底栏这一说——编辑器那边是状态栏，两边互不相干。
    let footer_h = view::footer_h(app);
    let mut list_rect = rect;
    if footer_h > 0.0 {
        list_rect.max.y -= footer_h;
    }
    // 产品简化批三：收藏 / 保存的搜索的侧栏虚拟节点整段撤掉（底层 orditex_index::saved 与 CLI 保留，不在此绘制/注册热区/a11y）。
    crate::ui::saved::sidebar_hidden(app);
    view::list(ui, list_rect, app);
    actions::footer(ui, rect, footer_h, app);
    view::toast(ui, rect, app);
    // 右键菜单 / 二次确认：画在侧栏之上（Area 自带图层，不会被面板裁掉）
    if let Some((key, action)) = actions::draw_menu(ui.ctx(), app) {
        let now = ui.input(|i| i.time);
        actions::run_menu_action(app, &key, action, now);
    }
    actions::draw_confirm(ui.ctx(), app);

    let _ = (Row::icon, Path::new("."), PathBuf::new, Color32::WHITE, Align2::LEFT_CENTER, Rect::NOTHING, Sense::click(), Vec2::ZERO);
}

