//! 写作统计浮层（F-25）：日 / 本次 / 章节目标 + 逐章字数表 + 目标设置。
//!
//! 版式立意（frontend-design skill + docs/42/43）：lumen 是给中文写作者的安静稿纸，
//! 统计不是仪表盘，而是夹在稿子里的一页**稿纸账**：最上面一行大数字是今天落下的字数，
//! 下面一条蓝黑墨条慢慢注满（全页只有这一处 accent 实心块）；会话与当前章各占一行小字
//! 和一根细墨条；再往下是按 Binder 顺序的逐章字数（○ 未动笔 / ◐ 在写 / ● 已达章节目标），
//! 当前章只铺一层很淡的底色，不抢墨条的风头。全页无线条、无描边、无卡片套卡片，
//! 分组靠留白与 `surface_2` 墨池；颜色全部来自 `theme::*`，换肤自动跟随。
//!
//! 状态挂在 `LumenApp` 上：`stats_open`（开着没）/ `stats_ui`（表单、逐章表、结果行、热区）/
//! `stats_rt`（`StatsStore`、节流、注入日期）。无头用例直接驱动 `stats_tick` 与按钮热区。

use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Rect, Sense, Vec2};
use lumen_core::TextBuffer;
use lumen_store::{StatsGoals, StatsStore};

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;

/// 面板宽（pt）：一列读数 + 三行目标，够宽到不挤，又不至于摊成报表。
pub const PANEL_W: f32 = 600.0;
const PAD: f32 = 18.0;
const DIALOG_ID: &str = "f25_stats_dialog";
const PANEL_ID: &str = "f25_stats_panel";
const SCRIM_ID: &str = "f25_stats_scrim";
const SCROLL_ID: &str = "f25_stats_scroll";
const LIST_ID: &str = "f25_stats_chapters";
/// 逐章表行高与最高可视高度（超出滚动）。
const ROW_H: f32 = 28.0;
const LIST_MAX_H: f32 = 196.0;
/// 目标输入框的固定 id：用例点进去、打字、以及「键盘现在归谁」都靠它。
pub const ID_DAILY: &str = "f25_stats_goal_daily";
pub const ID_SESSION: &str = "f25_stats_goal_session";
pub const ID_CHAPTER: &str = "f25_stats_goal_chapter";

/// 节流：字数变化后最多每 0.8 秒落一次盘（离焦 / 保存后 / 关面板时立即落）。
pub const SAVE_INTERVAL_SECS: f64 = 0.8;
/// 超过这个字节数的文档不喂统计（与 `Project` 登记字数时的上限一致，避免大文件卡顿）。
pub const STATS_MAX_BYTES: usize = 4 << 20;
/// 打开面板时，缺 stats 缓存的文档最多补扫这么多篇；再多就显示「—」，不拖住面板。
pub const MAX_SCAN_DOCS: usize = 400;

// ============================================================ 状态

/// 跨帧运行时（不属于界面；关掉面板也保留，节流与「上次喂到哪」靠它）。
#[derive(Debug, Default)]
pub struct StatsRuntime {
    /// 当前工程的统计存储（非工程 = None，不启用、不写盘）
    pub store: Option<StatsStore>,
    /// `store` 对应的工程根（换工程 / 关工程时据此重载）
    pub root: Option<PathBuf>,
    /// 注入日期（测试跨日）；`None` = 本机本地日期
    pub day_override: Option<String>,
    /// 上一次落盘时的 egui 时间
    pub last_save_at: f64,
    /// 上一次数过字时的文档指纹 `(serial, 字节数, undo 深度)`：没变就不重数
    pub stamp: Option<(u64, usize, usize)>,
    /// 上一次真正喂给 store 的 `(rel, words)`
    pub fed: Option<(String, u32)>,
    /// 本帧从编辑区手里收下来的键盘事件（目标输入框持有键盘时），`draw` 开头原样还回去
    pub stash: Vec<egui::Event>,
    /// 统计写盘失败的原因（面板里就地显示；不弹红条打扰写作）
    pub save_error: Option<String>,
    /// 上一帧面板是不是开着（识别外部直接把 `stats_open` 置真的打开动作）
    pub was_open: bool,
}

/// 一条结果 / 错误回执（就地显示，不自动消失）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsNote {
    pub text: String,
    pub kind: NoteKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    /// 保存成功
    Ok,
    /// 没有改动之类的提示
    Info,
    /// 输入不合法 / 写盘失败
    Error,
}

/// 逐章表的一行：打开面板时按 manifest 顺序拍一份，之后每帧用 stats 缓存覆盖字数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterRow {
    pub rel: String,
    pub title: String,
    /// 打开面板时对「stats 缓存里还没有」的文档补扫一次得到的字数（最大 4MB）
    pub scanned: Option<u32>,
}

/// 面板本帧的按钮 / 输入框 / 进度条热区（用例与截图脚本按它点、按它核对颜色）。
#[derive(Debug, Clone)]
pub struct StatsHits {
    pub panel: Rect,
    pub close: Rect,
    pub daily: Option<Rect>,
    pub session: Option<Rect>,
    pub chapter: Option<Rect>,
    pub save: Option<Rect>,
    /// 今日进度：底槽（surface_2）与填充（accent 实心块）
    pub today_track: Option<Rect>,
    pub today_fill: Option<Rect>,
    pub session_track: Option<Rect>,
    pub session_fill: Option<Rect>,
    pub chapter_track: Option<Rect>,
    pub chapter_fill: Option<Rect>,
    /// 逐章表每一行的热区（只读行，命中测试用）
    pub rows: Vec<(String, Rect)>,
}

impl Default for StatsHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            daily: None,
            session: None,
            chapter: None,
            save: None,
            today_track: None,
            today_fill: None,
            session_track: None,
            session_fill: None,
            chapter_track: None,
            chapter_fill: None,
            rows: Vec::new(),
        }
    }
}

impl StatsHits {
    pub fn row_rect(&self, rel: &str) -> Option<Rect> {
        self.rows.iter().find(|(r, _)| r == rel).map(|(_, rect)| *rect)
    }
}

/// 界面状态（关面板时清空表单与回执；逐章表在下次打开时重建）。
#[derive(Debug, Clone)]
pub struct StatsUiState {
    /// 逐章表是按哪个工程根扫的（面板开着换了工程就重建）
    pub loaded_root: Option<PathBuf>,
    pub rows: Vec<ChapterRow>,
    pub daily: String,
    pub session: String,
    pub chapter: String,
    pub note: Option<StatsNote>,
    pub hits: StatsHits,
}

impl Default for StatsUiState {
    fn default() -> Self {
        Self {
            loaded_root: None,
            rows: Vec::new(),
            daily: "0".to_string(),
            session: "0".to_string(),
            chapter: "0".to_string(),
            note: None,
            hits: StatsHits::default(),
        }
    }
}

// ============================================================ 文案（中英两套，纯函数，用例直接钉）

pub fn title(zh: bool) -> &'static str {
    if zh { "写作统计" } else { "Writing stats" }
}

/// 非工程空态：一句发生了什么 + 一句下一步。
pub fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("写作统计只在工程里可用", "先打开或新建一个工程；之后这里会记下你每天写了多少字，以及每一章的进度。")
    } else {
        ("Writing stats need a project", "Open or create a project first. Then this page keeps track of what you write each day and how far each chapter has come.")
    }
}

/// manifest 里还没有任何正文文档时的空态。
pub fn no_chapters_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("还没有可以统计的章节", "在左侧 Binder 里新建一篇文档，写上几个字，这里就会出现它的字数。")
    } else {
        ("No chapters to count yet", "Create a document in the Binder and write a few words. Its count will show up here.")
    }
}

/// 有章节、但还没有任何字数记录时的引导（不卖萌，给下一步）。
pub fn first_words_hint(zh: bool) -> &'static str {
    if zh {
        "还没有记下任何字数。打开任意一章写上几个字，这里就会开始计数。"
    } else {
        "No word counts recorded yet. Open a chapter and write a few words; the counts will start here."
    }
}

pub fn today_label(zh: bool) -> &'static str {
    if zh { "今日已写" } else { "Written today" }
}
pub fn session_label(zh: bool) -> &'static str {
    if zh { "本次会话" } else { "This session" }
}
pub fn chapter_label(zh: bool) -> &'static str {
    if zh { "当前章" } else { "Current chapter" }
}
pub fn chapters_heading(zh: bool) -> &'static str {
    if zh { "按章字数" } else { "Words by chapter" }
}
pub fn goals_heading(zh: bool) -> &'static str {
    if zh { "目标设置" } else { "Goals" }
}
pub fn save_label(zh: bool) -> &'static str {
    if zh { "保存目标" } else { "Save goals" }
}
pub fn saved_note(zh: bool) -> &'static str {
    if zh { "已保存目标" } else { "Goals saved" }
}
pub fn unchanged_note(zh: bool) -> &'static str {
    if zh { "目标没有变化" } else { "Goals unchanged" }
}
pub fn met_today_label(zh: bool) -> &'static str {
    if zh { "今日目标已达成" } else { "Today's goal reached" }
}
pub fn met_session_label(zh: bool) -> &'static str {
    if zh { "本次目标已达成" } else { "Session goal reached" }
}
pub fn met_chapter_label(zh: bool) -> &'static str {
    if zh { "章节目标已达成" } else { "Chapter goal reached" }
}
pub fn no_daily_goal_hint(zh: bool) -> &'static str {
    if zh {
        "还没设日目标。在下面填一个数，这里就有进度可看。"
    } else {
        "No daily goal yet. Enter one below and progress will show up here."
    }
}
pub fn remaining_text(left: u32, zh: bool) -> String {
    if zh {
        format!("还差 {left} 字")
    } else if left == 1 {
        "1 word to go".to_string()
    } else {
        format!("{left} words to go")
    }
}
pub fn unit(zh: bool) -> &'static str {
    if zh { "字" } else { "words" }
}
pub fn count_text(n: usize, zh: bool) -> String {
    if zh {
        format!("{n} 篇")
    } else if n == 1 {
        "1 chapter".to_string()
    } else {
        format!("{n} chapters")
    }
}
pub fn field_label(zh: bool, which: usize) -> &'static str {
    match (which, zh) {
        (0, true) => "日目标",
        (0, false) => "Daily goal",
        (1, true) => "本次目标",
        (1, false) => "Session goal",
        _ if zh => "章节目标",
        _ => "Chapter goal",
    }
}
pub fn field_unit_hint(zh: bool) -> &'static str {
    if zh { "0 = 不设目标" } else { "0 = no goal" }
}
pub fn goal_field_error(which: usize, raw: &str, zh: bool) -> String {
    let label = field_label(zh, which);
    let got = raw.trim();
    if zh {
        format!("{label}要填 0 或正整数（0 = 不设目标），收到「{got}」")
    } else {
        format!("{label} must be 0 or a positive whole number (0 = no goal); got \"{got}\"")
    }
}

/// 统计文件写盘失败时就地显示的话（说清发生了什么 + 下一步）。
pub fn save_error_text(err: &str, zh: bool) -> String {
    if zh {
        format!("统计写盘失败：{err}。稍后会自动重试；也可以点「保存目标」立刻重试。")
    } else {
        format!("Couldn't save the stats file: {err}. It will be retried shortly; choose Save goals to retry now.")
    }
}

/// 列表里的状态记号（形状表意：空心 = 没动笔，半实 = 在写，实心 = 已达章节目标）。
pub fn chapter_mark(words: Option<u32>, goal: u32) -> &'static str {
    match words {
        Some(w) if goal > 0 && w >= goal => "●",
        Some(w) if w > 0 => "◐",
        _ => "○",
    }
}

/// 记号对应的文字（读屏名 / 图例 / 测试共用；颜色不单独表意）。
pub fn chapter_status(words: Option<u32>, goal: u32, zh: bool) -> &'static str {
    match chapter_mark(words, goal) {
        "●" => {
            if zh {
                "已达章节目标"
            } else {
                "Chapter goal reached"
            }
        }
        "◐" => {
            if zh {
                "在写"
            } else {
                "In progress"
            }
        }
        _ => {
            if zh {
                "未动笔"
            } else {
                "Not started"
            }
        }
    }
}

pub fn legend(zh: bool, with_goal: bool) -> &'static str {
    match (zh, with_goal) {
        (true, true) => "○ 未动笔   ◐ 在写   ● 已达章节目标",
        (true, false) => "○ 未动笔   ◐ 在写（设了章节目标后，达标的章节记作 ●）",
        (false, true) => "○ Not started   ◐ In progress   ● Chapter goal reached",
        (false, false) => "○ Not started   ◐ In progress (set a chapter goal and reached chapters turn ●)",
    }
}

/// 目标输入框：空串 = 0（不设目标）；其余必须是 0..=u32::MAX 的十进制整数。
pub fn parse_goal_field(raw: &str) -> Result<u32, ()> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(0);
    }
    if !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    t.parse::<u32>().map_err(|_| ())
}

/// 从编辑增量喂数到目标章的标题（找不到就用路径尾段）。
fn chapter_title(rows: &[ChapterRow], rel: &str) -> String {
    rows.iter()
        .find(|r| r.rel == rel)
        .map(|r| r.title.clone())
        .unwrap_or_else(|| rel.rsplit('/').next().unwrap_or(rel).to_string())
}

// ============================================================ 自绘小件

fn font_small() -> egui::FontId {
    egui::FontId::new(12.0, egui::FontFamily::Proportional)
}

/// 右上角 ×（与回收站 / 检查器同一手法：自绘，悬停变亮 + 手形光标 + 很轻的 hover 底）。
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
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        if resp.hovered() { theme::ink() } else { theme::ink_faint() },
    );
    (resp.clicked(), rect)
}

/// 主按钮：墨块（ink 实底 + paper 字）——一屏只给「保存目标」这一枚；焦点是外圈 accent_wash 块。
fn primary_button(ui: &mut egui::Ui, label: &str, a11y_name: &str, id: egui::Id) -> (bool, Rect) {
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let text_w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::paper()).size().x;
    let w = (text_w + 28.0).max(64.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
    let resp = a11y::interact(ui, rect, id, Sense::click(), Role::Button, a11y_name);
    let hot = resp.hovered() || resp.is_pointer_button_down_on();
    let p = ui.painter();
    if resp.has_focus() {
        // 键盘焦点：整块 accent_wash 托底（和 hover 同级可见）
        p.rect_filled(rect.expand(2.0), egui::Rounding::same(theme::RADIUS_SMALL + 2.0), theme::accent_wash());
    }
    let fill = if resp.is_pointer_button_down_on() {
        theme::mix(theme::ink(), theme::paper(), 0.16)
    } else if hot {
        theme::mix(theme::ink(), theme::paper(), 0.08)
    } else {
        theme::ink()
    };
    p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), fill);
    p.text(rect.center(), Align2::CENTER_CENTER, label, font, theme::paper());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let activated = resp.clicked()
        || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)));
    (activated, rect)
}

/// 一个目标输入框：墨池（surface_2 底、无框）；焦点变 accent_wash；不合法时 alert_wash 底 + 下方说明。
fn goal_field(ui: &mut egui::Ui, row: Rect, id: &str, value: &mut String, name: &str, valid: bool) -> (egui::Response, Rect) {
    let pool = Rect::from_min_size(egui::pos2(row.left() + FIELD_LABEL_W, row.center().y - 14.0), Vec2::new(FIELD_W, 28.0));
    let eid = egui::Id::new(id);
    let focused = ui.memory(|m| m.has_focus(eid));
    let hovered = ui.rect_contains_pointer(pool);
    let fill = if focused {
        theme::accent_wash()
    } else if !valid {
        theme::alert_wash()
    } else if hovered {
        theme::mix(theme::surface_2(), theme::ink(), 0.04)
    } else {
        theme::surface_2()
    };
    ui.painter().rect_filled(pool, egui::Rounding::same(theme::RADIUS_SMALL), fill);
    let resp = ui.put(
        pool.shrink2(Vec2::new(9.0, 4.0)),
        egui::TextEdit::singleline(value)
            .id(eid)
            .frame(false)
            .margin(egui::Margin::same(0.0))
            .desired_width(f32::INFINITY)
            .font(egui::FontId::new(13.5, egui::FontFamily::Proportional))
            .text_color(theme::ink()),
    );
    a11y::name_input(ui.ctx(), eid, name);
    if resp.has_focus() || hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    (resp, pool)
}

const FIELD_LABEL_W: f32 = 84.0;
const FIELD_W: f32 = 128.0;
const FIELD_STEP: f32 = 36.0;

// ============================================================ App 层：统计采集 / 目标保存 / 面板开关

impl LumenApp {
    /// 统计用的「今天」：测试注入优先，否则本机本地日期 `YYYY-MM-DD`。
    pub fn stats_today(&self) -> String {
        self.stats_rt.day_override.clone().unwrap_or_else(lumen_store::clock::local_day)
    }

    /// 注入 / 取消注入日期（跨日用例用；真实运行不调用）。
    pub fn stats_override_day(&mut self, day: Option<&str>) {
        self.stats_rt.day_override = day.map(|s| s.to_string());
    }

    /// 确保 `stats_rt.store` 对应当前工程：没有工程 = None；换了工程 = 先把旧工程没落盘的写回，再载入新的。
    fn stats_ensure_loaded(&mut self) {
        let want = self.project.as_ref().map(|p| p.root().to_path_buf());
        if self.stats_rt.root == want && (want.is_none() || self.stats_rt.store.is_some()) {
            return;
        }
        if self.stats_rt.root.is_some() && self.stats_rt.store.as_ref().is_some_and(|s| s.needs_save()) {
            let _ = self.stats_flush_store();
        }
        self.stats_rt.stamp = None;
        self.stats_rt.fed = None;
        self.stats_rt.save_error = None;
        match want {
            Some(root) => {
                self.stats_rt.store = Some(StatsStore::load(&root));
                self.stats_rt.root = Some(root);
                self.stats_rt.last_save_at = self.ui_now;
            }
            None => {
                self.stats_rt.store = None;
                self.stats_rt.root = None;
            }
        }
    }

    /// 当前活动文档 → `(serial, 工程内相对路径, 字节数, undo 深度)`；未命名 / 工程外 / 非工程 = None。
    fn stats_active_doc(&self) -> Option<(u64, String, usize, usize)> {
        let root = self.stats_rt.root.as_ref()?;
        let d = self.doc();
        let path = d.path.as_ref()?;
        let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
        let rel = lumen_store::normalize_rel(&rel);
        if rel.is_empty() || rel.split('/').any(|seg| seg == "..") {
            return None;
        }
        Some((d.serial, rel, d.buffer.len_bytes(), d.undo.depth()))
    }

    /// 把 `stats_rt.store` 里没落盘的改动立刻写盘。返回是否已经干净（无改动 / 写成功）。
    fn stats_flush_store(&mut self) -> bool {
        let now = self.ui_now;
        let Some(store) = self.stats_rt.store.as_mut() else { return true };
        if !store.needs_save() {
            self.stats_rt.save_error = None;
            return true;
        }
        match store.save() {
            Ok(()) => {
                self.stats_rt.last_save_at = now;
                self.stats_rt.save_error = None;
                true
            }
            Err(e) => {
                self.stats_rt.last_save_at = now;
                self.stats_rt.save_error = Some(e.to_string());
                false
            }
        }
    }

    /// 节流落盘：`force` 或距上次落盘 >= [`SAVE_INTERVAL_SECS`] 才写；失败不每帧重试打磁盘。
    fn stats_maybe_save(&mut self, force: bool) {
        let Some(store) = self.stats_rt.store.as_ref() else { return };
        if !store.needs_save() {
            return;
        }
        if force || (self.ui_now - self.stats_rt.last_save_at) >= SAVE_INTERVAL_SECS {
            self.stats_flush_store();
        }
    }

    /// `ui()` 每帧最开头调用一次（F-25 唯一锚点）：
    /// 1. 把活动文档的实时字数喂给 `StatsStore`（见 [`Self::stats_tick`]）；
    /// 2. 窗口失焦时立刻把没落盘的写掉；
    /// 3. 目标输入框持有键盘时，先把键盘事件收起来（编辑区在本帧稍后绘制，不收就会把数字同时打进正文）。
    pub fn stats_ui_frame(&mut self, ctx: &egui::Context) {
        let day = self.stats_today();
        let focused = ctx.input(|i| i.focused);
        self.stats_tick(&day);
        if !focused {
            self.stats_maybe_save(true);
        }
        self.stats_stash_keys(ctx);
    }

    /// 目标输入框持有键盘 → 把键盘类事件从本帧的 egui 输入队列里先收走，存进 `stats_rt.stash`。
    /// `ui::stats::draw`（在编辑区之后绘制）开头原样还回去，只让输入框看到。
    fn stats_stash_keys(&mut self, ctx: &egui::Context) {
        if !self.stats_open || self.project.is_none() || !self.ime_preedit.is_empty() {
            self.stats_rt.stash.clear();
            return;
        }
        let holding = ctx
            .memory(|m| m.focused())
            .map(|id| id == egui::Id::new(ID_DAILY) || id == egui::Id::new(ID_SESSION) || id == egui::Id::new(ID_CHAPTER))
            .unwrap_or(false);
        if !holding {
            self.stats_rt.stash.clear();
            return;
        }
        let mut stashed: Vec<egui::Event> = Vec::new();
        ctx.input_mut(|i| {
            let mut keep: Vec<egui::Event> = Vec::with_capacity(i.events.len());
            for ev in i.events.drain(..) {
                match ev {
                    egui::Event::Text(_)
                    | egui::Event::Key { .. }
                    | egui::Event::Paste(_)
                    | egui::Event::Copy
                    | egui::Event::Cut
                    | egui::Event::Ime(_) => stashed.push(ev),
                    other => keep.push(other),
                }
            }
            i.events = keep;
        });
        self.stats_rt.stash = stashed;
    }

    /// F-25：把当前活动文档的字数喂给统计（只算这一篇，不扫工程；`day` 由调用方注入）。
    ///
    /// - 只有工程里的、有路径的、<= 4MB 的文档才喂；未命名 / 非工程 / 大文件不记；
    /// - 文档指纹 `(serial, 字节数, undo 深度)` 没变就不重新数字数（每帧只是一次整数比较）；
    /// - 字数取 `lumen_store::count_words` 口径，与 `StatsStore` 一致；变化才调 `record_words`；
    /// - 落盘节流：文档干净（刚保存 / 刚打开）或离焦时立即写，否则最多每 0.8s 写一次。
    pub fn stats_tick(&mut self, day: &str) {
        self.stats_ensure_loaded();
        if self.stats_rt.store.is_none() {
            return;
        }
        if let Some((serial, rel, len, depth)) = self.stats_active_doc() {
            let stamp = (serial, len, depth);
            if len <= STATS_MAX_BYTES && self.stats_rt.stamp != Some(stamp) {
                let text = {
                    let d = self.doc();
                    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
                };
                let words = lumen_store::count_words(&text);
                self.stats_rt.stamp = Some(stamp);
                let changed = self.stats_rt.fed.as_ref().map(|(r, w)| r != &rel || *w != words).unwrap_or(true);
                if changed {
                    if let Some(store) = self.stats_rt.store.as_mut() {
                        store.record_words(&rel, words, day);
                    }
                    self.stats_rt.fed = Some((rel, words));
                }
            }
        }
        // 干净文档（刚打开 / 刚保存）不用等节流；正在写就 0.8s 一拍
        let clean = !self.doc().dirty;
        self.stats_maybe_save(clean);
    }

    /// 立刻喂一次并把没落盘的写掉（离焦 / 关面板 / 用例用）。返回写完后是否没有未保存改动。
    pub fn stats_flush_now(&mut self, day: &str) -> bool {
        self.stats_tick(day);
        self.stats_maybe_save(true);
        self.stats_rt.store.as_ref().map(|s| !s.needs_save()).unwrap_or(true)
    }

    /// 工具 / 用例：直接把当前活动文档的字数按 `new_words` 喂给 store（不经过真实正文）。
    /// 之后正文真的变了，`stats_tick` 会按真实字数重算（负增量不扣今日已写）。
    pub fn stats_record_for_test(&mut self, day: &str, new_words: u32) -> i64 {
        self.stats_ensure_loaded();
        let Some((serial, rel, len, depth)) = self.stats_active_doc() else { return 0 };
        let Some(store) = self.stats_rt.store.as_mut() else { return 0 };
        let delta = store.record_words(&rel, new_words, day);
        self.stats_rt.fed = Some((rel, new_words));
        self.stats_rt.stamp = Some((serial, len, depth));
        delta
    }

    /// 打开写作统计面板（视图菜单 / 命令面板 / 用例都走这里）：载入表单、按 manifest 重建逐章表。
    pub fn stats_open_panel(&mut self) {
        self.stats_open = true;
        self.stats_rt.was_open = true;
        self.stats_rt.save_error = None;
        self.stats_ui.note = None;
        self.stats_ui.loaded_root = self.project.as_ref().map(|p| p.root().to_path_buf());
        self.stats_ensure_loaded();
        self.stats_reload_form();
        self.stats_build_rows();
    }

    /// 关掉面板（Esc / × / 点遮罩）：没落盘的先写掉，回执与输入状态清空（没点保存的输入不会写盘）。
    pub fn stats_close_panel(&mut self) {
        let _ = self.stats_flush_store();
        self.stats_open = false;
        self.stats_rt.was_open = false;
        self.stats_rt.stash.clear();
        self.stats_ui.note = None;
        self.stats_ui.rows.clear();
        self.stats_ui.hits = StatsHits::default();
    }

    /// 把 store 里的目标填回三个输入框（打开面板 / 换工程时）。
    pub fn stats_reload_form(&mut self) {
        let goals = self.stats_rt.store.as_ref().map(|s| s.goals()).unwrap_or_default();
        self.stats_ui.daily = goals.daily.to_string();
        self.stats_ui.session = goals.session.to_string();
        self.stats_ui.chapter = goals.chapter.to_string();
    }

    /// 按 manifest 的树序拍一份逐章表；stats 缓存里还没有的文档在这里补扫**一次**（<= 4MB），
    /// 之后每帧只读缓存 / 这份结果，不再扫全文。
    pub fn stats_build_rows(&mut self) {
        let mut rows: Vec<ChapterRow> = Vec::new();
        let Some(project) = self.project.as_ref() else {
            self.stats_ui.rows = rows;
            return;
        };
        fn walk(nodes: &[lumen_core::layout::ManifestNode], out: &mut Vec<(String, String)>) {
            for n in nodes {
                if n.kind == lumen_core::layout::NodeKind::Doc && !n.meta.archived {
                    out.push((n.path.clone(), n.title.clone()));
                }
                walk(&n.children, out);
            }
        }
        let mut nodes: Vec<(String, String)> = Vec::new();
        walk(&project.manifest().roots, &mut nodes);
        let cached = |rel: &str| -> Option<u32> {
            self.stats_rt.store.as_ref().and_then(|s| s.doc_words(rel))
        };
        let mut scans = 0usize;
        for (rel, title) in nodes {
            let scanned = if cached(&rel).is_some() || scans >= MAX_SCAN_DOCS {
                None
            } else {
                let small = project
                    .doc_path(&rel)
                    .ok()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len() <= STATS_MAX_BYTES as u64)
                    .unwrap_or(false);
                if small {
                    scans += 1;
                    project.read_doc(&rel).ok().map(|dt| lumen_store::count_words(&dt.text))
                } else {
                    None
                }
            };
            rows.push(ChapterRow { rel, title, scanned });
        }
        self.stats_ui.rows = rows;
    }

    /// 校验三个输入框并保存目标。返回是否没有出错（「目标没有变化」也算成功）。
    ///
    /// - 任何一个不是 0 或正整数 → 就地报错，一个字节都不写；
    /// - 与当前目标相同 → 回执「目标没有变化」，不写盘；
    /// - 写盘失败 → 内存里的目标退回原值（状态栏不显示没存成的东西），就地说明怎么修。
    pub fn stats_save_goals(&mut self) -> bool {
        let zh = self.lang == Lang::Zh;
        let raw = [self.stats_ui.daily.clone(), self.stats_ui.session.clone(), self.stats_ui.chapter.clone()];
        let mut vals = [0u32; 3];
        for i in 0..3 {
            match parse_goal_field(&raw[i]) {
                Ok(v) => vals[i] = v,
                Err(()) => {
                    self.stats_ui.note = Some(StatsNote { text: goal_field_error(i, &raw[i], zh), kind: NoteKind::Error });
                    return false;
                }
            }
        }
        if self.project.is_none() {
            return false;
        }
        self.stats_ensure_loaded();
        let new_goals = StatsGoals::new(vals[0], vals[1], vals[2]);
        let Some(store) = self.stats_rt.store.as_mut() else { return false };
        let old = store.goals();
        if old == new_goals {
            self.stats_ui.note = Some(StatsNote { text: unchanged_note(zh).to_string(), kind: NoteKind::Info });
            self.stats_ui.daily = new_goals.daily.to_string();
            self.stats_ui.session = new_goals.session.to_string();
            self.stats_ui.chapter = new_goals.chapter.to_string();
            return true;
        }
        store.set_goals(new_goals);
        match store.save() {
            Ok(()) => {
                self.stats_rt.save_error = None;
                self.stats_rt.last_save_at = self.ui_now;
                self.stats_ui.note = Some(StatsNote { text: saved_note(zh).to_string(), kind: NoteKind::Ok });
                self.stats_ui.daily = new_goals.daily.to_string();
                self.stats_ui.session = new_goals.session.to_string();
                self.stats_ui.chapter = new_goals.chapter.to_string();
                true
            }
            Err(e) => {
                // 写盘失败：内存里的目标回到磁盘上的样子（脏标记留着，下一次自动保存会再试）
                if let Some(store) = self.stats_rt.store.as_mut() {
                    store.set_goals(old);
                }
                let text = if zh {
                    format!("目标没保存成功：{e}。原目标没变；检查工程目录是否可写后，再点「保存目标」重试。")
                } else {
                    format!("Couldn't save the goals: {e}. The old goals are unchanged; check that the project folder is writable, then choose Save goals again.")
                };
                self.stats_ui.note = Some(StatsNote { text, kind: NoteKind::Error });
                false
            }
        }
    }
}

// ============================================================ 画面板

/// 画写作统计浮层（仅主窗 overlays 时由 `LumenApp::ui` 调用；关着立刻返回）。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.stats_open {
        app.stats_rt.was_open = false;
        app.stats_rt.stash.clear();
        return;
    }
    // 本帧开头收着的键盘事件在这里还给输入框：编辑区已经画完，不会再吃到这些键
    if !app.stats_rt.stash.is_empty() {
        let evs = std::mem::take(&mut app.stats_rt.stash);
        ctx.input_mut(|i| i.events.extend(evs));
    }
    if !app.stats_rt.was_open {
        // 外部（菜单 / 用例）直接把 stats_open 置真：当作刚打开
        app.stats_open_panel();
    }
    let cur_root = app.project.as_ref().map(|p| p.root().to_path_buf());
    if app.stats_ui.loaded_root != cur_root {
        // 面板开着时换了工程：表单 / 逐章表跟着换
        app.stats_open_panel();
    }
    let zh = app.lang == Lang::Zh;
    // Esc = 关（和首选项 / 版本历史 / 回收站 / 检查器一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        app.stats_close_panel();
        return;
    }
    let ime_ok = app.ime_preedit.is_empty();
    let day = app.stats_today();
    let has_project = app.project.is_some();
    let summary = app.stats_rt.store.as_ref().map(|s| s.summary(&day)).unwrap_or_default();
    let goals = app.stats_rt.store.as_ref().map(|s| s.goals()).unwrap_or_default();
    let docs_cache: BTreeMap<String, u32> = app
        .stats_rt
        .store
        .as_ref()
        .map(|s| s.data().docs.iter().map(|(k, v)| (k.clone(), v.words)).collect())
        .unwrap_or_default();
    let rows: Vec<ChapterRow> = app.stats_ui.rows.clone();
    let note: Option<StatsNote> = app.stats_ui.note.clone();
    let save_error: Option<String> = app.stats_rt.save_error.clone();

    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 40.0).max(280.0));
    let top = (screen.height() * 0.08).clamp(12.0, 56.0);
    let max_h = (screen.height() - top - 14.0).max(180.0);
    let inner_w = w - PAD * 2.0;

    // ---- 遮罩：Foreground 层的一整块可点区域，挡住下面正文的指针事件；点面板外 = 关 ----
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

    let mut hits = StatsHits::default();
    let mut close_clicked = false;
    let mut save_clicked = false;
    let mut enter_save = false;

    let area = {
        let daily = &mut app.stats_ui.daily;
        let session = &mut app.stats_ui.session;
        let chapter = &mut app.stats_ui.chapter;
        egui::Area::new(egui::Id::new(PANEL_ID))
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
                        // 读屏器：整张面板是一个有名字的对话框，里面的读数 / 字段 / 按钮各有名字与角色
                        a11y::region(ui, ui.max_rect(), egui::Id::new(DIALOG_ID), Role::Dialog, title(zh));
                        let start_y = ui.cursor().top();

                        // 标题行：面板名 + 右上角 ×
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(title(zh)).size(15.0).color(theme::ink()));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (clicked, rect) = x_button(ui, if zh { "关闭写作统计" } else { "Close writing stats" });
                                hits.close = rect;
                                if clicked {
                                    close_clicked = true;
                                }
                            });
                        });

                        if !has_project {
                            let (head, hint) = no_project_copy(zh);
                            ui.add_space(14.0);
                            ui.label(egui::RichText::new(head).size(14.5).color(theme::ink()));
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                            ui.add_space(8.0);
                            return;
                        }

                        let used = (ui.cursor().top() - start_y).max(0.0);
                        let body_max = (max_h - PAD * 2.0 - used).max(120.0);
                        egui::ScrollArea::vertical()
                            .id_salt(SCROLL_ID)
                            .auto_shrink([false, true])
                            .max_height(body_max)
                            .show(ui, |ui| {
                                let small = font_small();

                                // ============ ① 今日：大数字 + 一条蓝黑墨条（全页唯一 accent 实心块） ============
                                ui.add_space(14.0);
                                ui.label(egui::RichText::new(today_label(zh)).size(11.5).color(theme::ink_dim()));
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    ui.label(egui::RichText::new(summary.today_words.to_string()).size(24.0).color(theme::ink()));
                                    if goals.daily > 0 {
                                        ui.label(
                                            egui::RichText::new(format!("/ {} {}", goals.daily, unit(zh)))
                                                .size(12.5)
                                                .color(theme::ink_dim()),
                                        );
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if summary.daily_met() {
                                                ui.label(egui::RichText::new(format!("✓ {}", met_today_label(zh))).size(12.0).color(theme::ink()));
                                            } else {
                                                ui.label(
                                                    egui::RichText::new(remaining_text(summary.daily_remaining(), zh))
                                                        .size(12.0)
                                                        .color(theme::ink_dim()),
                                                );
                                            }
                                        });
                                    } else {
                                        ui.label(egui::RichText::new(unit(zh)).size(12.5).color(theme::ink_dim()));
                                    }
                                });
                                if goals.daily > 0 {
                                    ui.add_space(9.0);
                                    let track_h = 8.0f32;
                                    let (track, _) = ui.allocate_exact_size(Vec2::new(inner_w, track_h), Sense::hover());
                                    ui.painter().rect_filled(track, egui::Rounding::same(track_h * 0.5), theme::surface_2());
                                    hits.today_track = Some(track);
                                    if summary.today_words > 0 {
                                        let fw = (inner_w * summary.daily_ratio()).clamp(track_h, inner_w);
                                        let fill = Rect::from_min_size(track.min, Vec2::new(fw, track_h));
                                        ui.painter().rect_filled(fill, egui::Rounding::same(track_h * 0.5), theme::accent());
                                        hits.today_fill = Some(fill);
                                    }
                                    let bar_name = if zh {
                                        format!("今日进度：{} / {} 字{}", summary.today_words, goals.daily, if summary.daily_met() { "，已达成" } else { "" })
                                    } else {
                                        format!("Today's progress: {} / {} words{}", summary.today_words, goals.daily, if summary.daily_met() { ", reached" } else { "" })
                                    };
                                    a11y::region_with(
                                        ui,
                                        track,
                                        egui::Id::new("f25_stats_today_bar"),
                                        Role::ProgressIndicator,
                                        bar_name,
                                        |b| {
                                            b.set_numeric_value(summary.today_words as f64);
                                            b.set_min_numeric_value(0.0);
                                            b.set_max_numeric_value(goals.daily as f64);
                                        },
                                    );
                                } else {
                                    ui.add_space(4.0);
                                    ui.label(egui::RichText::new(no_daily_goal_hint(zh)).size(11.5).color(theme::ink_faint()));
                                }

                                // ============ ② 本次会话：一行读数 + 3pt 细墨条（不用 accent，把「一点朱」留给今日） ============
                                ui.add_space(16.0);
                                let (srow, _) = ui.allocate_exact_size(Vec2::new(inner_w, 20.0), Sense::hover());
                                let session_val = if goals.session > 0 {
                                    if summary.session_met() {
                                        format!("{} / {} {} · {}", summary.session_words, goals.session, unit(zh), met_session_label(zh))
                                    } else {
                                        format!("{} / {} {}", summary.session_words, goals.session, unit(zh))
                                    }
                                } else {
                                    format!("{} {}", summary.session_words, unit(zh))
                                };
                                ui.painter().text(egui::pos2(srow.left(), srow.center().y), Align2::LEFT_CENTER, session_label(zh), small.clone(), theme::ink_dim());
                                ui.painter().text(egui::pos2(srow.right(), srow.center().y), Align2::RIGHT_CENTER, session_val.clone(), small.clone(), theme::ink());
                                let sname = if zh { format!("{}：{session_val}", session_label(zh)) } else { format!("{}: {session_val}", session_label(zh)) };
                                a11y::region(ui, srow, egui::Id::new("f25_stats_session_row"), Role::Label, sname);
                                if goals.session > 0 {
                                    ui.add_space(7.0);
                                    let (track, _) = ui.allocate_exact_size(Vec2::new(inner_w, 3.0), Sense::hover());
                                    ui.painter().rect_filled(track, egui::Rounding::same(1.5), theme::surface_2());
                                    hits.session_track = Some(track);
                                    if summary.session_words > 0 {
                                        let fw = (inner_w * summary.session_ratio()).clamp(3.0, inner_w);
                                        let fill = Rect::from_min_size(track.min, Vec2::new(fw, 3.0));
                                        ui.painter().rect_filled(fill, egui::Rounding::same(1.5), theme::ink_dim());
                                        hits.session_fill = Some(fill);
                                    }
                                }

                                // ============ ③ 当前章：标题 + 字数 / 章节目标 + 3pt 细墨条 ============
                                ui.add_space(12.0);
                                if let Some(rel) = summary.current_rel.as_deref() {
                                    let title_txt = chapter_title(&rows, rel);
                                    let (crow, _) = ui.allocate_exact_size(Vec2::new(inner_w, 20.0), Sense::hover());
                                    let lbl = chapter_label(zh);
                                    let lw = ui.painter().layout_no_wrap(lbl.to_string(), small.clone(), theme::ink_dim()).size().x;
                                    let cval = if goals.chapter > 0 {
                                        if summary.chapter_met() {
                                            format!("{} / {} {} · {}", summary.current_chapter_words, goals.chapter, unit(zh), met_chapter_label(zh))
                                        } else {
                                            format!("{} / {} {}", summary.current_chapter_words, goals.chapter, unit(zh))
                                        }
                                    } else {
                                        format!("{} {}", summary.current_chapter_words, unit(zh))
                                    };
                                    let cw = ui.painter().layout_no_wrap(cval.clone(), small.clone(), theme::ink()).size().x;
                                    let p = ui.painter();
                                    p.text(egui::pos2(crow.left(), crow.center().y), Align2::LEFT_CENTER, lbl, small.clone(), theme::ink_dim());
                                    let tx = crow.left() + lw + 12.0;
                                    let tw = p.layout_no_wrap(title_txt.clone(), small.clone(), theme::ink()).size().x;
                                    if tx + tw <= crow.right() - cw - 14.0 {
                                        p.text(egui::pos2(tx, crow.center().y), Align2::LEFT_CENTER, title_txt.clone(), small.clone(), theme::ink());
                                    }
                                    p.text(egui::pos2(crow.right(), crow.center().y), Align2::RIGHT_CENTER, cval.clone(), small.clone(), theme::ink());
                                    let cname = if zh {
                                        format!("{}：{title_txt}，{cval}", chapter_label(zh))
                                    } else {
                                        format!("{}: {title_txt}, {cval}", chapter_label(zh))
                                    };
                                    a11y::region(ui, crow, egui::Id::new("f25_stats_chapter_row"), Role::Label, cname);
                                    if goals.chapter > 0 {
                                        ui.add_space(7.0);
                                        let (track, _) = ui.allocate_exact_size(Vec2::new(inner_w, 3.0), Sense::hover());
                                        ui.painter().rect_filled(track, egui::Rounding::same(1.5), theme::surface_2());
                                        hits.chapter_track = Some(track);
                                        if summary.current_chapter_words > 0 {
                                            let fw = (inner_w * summary.chapter_ratio()).clamp(3.0, inner_w);
                                            let fill = Rect::from_min_size(track.min, Vec2::new(fw, 3.0));
                                            ui.painter().rect_filled(fill, egui::Rounding::same(1.5), theme::ink_dim());
                                            hits.chapter_fill = Some(fill);
                                        }
                                    }
                                } else {
                                    let (crow, _) = ui.allocate_exact_size(Vec2::new(inner_w, 20.0), Sense::hover());
                                    ui.painter().text(egui::pos2(crow.left(), crow.center().y), Align2::LEFT_CENTER, chapter_label(zh), small.clone(), theme::ink_dim());
                                    ui.painter().text(
                                        egui::pos2(crow.right(), crow.center().y),
                                        Align2::RIGHT_CENTER,
                                        if zh { "还没有字数记录" } else { "No word count yet" },
                                        small.clone(),
                                        theme::ink_faint(),
                                    );
                                }

                                // ============ ④ 按章字数表（只读、按 manifest 树序、可滚动） ============
                                ui.add_space(20.0);
                                let (chead, _) = ui.allocate_exact_size(Vec2::new(inner_w, 18.0), Sense::hover());
                                ui.painter().text(egui::pos2(chead.left(), chead.center().y), Align2::LEFT_CENTER, chapters_heading(zh), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink_dim());
                                ui.painter().text(egui::pos2(chead.right(), chead.center().y), Align2::RIGHT_CENTER, count_text(rows.len(), zh), egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::ink_faint());
                                let words_of = |r: &ChapterRow| -> Option<u32> { docs_cache.get(&r.rel).copied().or(r.scanned) };
                                if rows.is_empty() {
                                    let (h1, h2) = no_chapters_copy(zh);
                                    ui.add_space(8.0);
                                    ui.label(egui::RichText::new(h1).size(13.0).color(theme::ink()));
                                    ui.add_space(4.0);
                                    ui.label(egui::RichText::new(h2).size(11.5).color(theme::ink_dim()));
                                } else {
                                    let any_words = rows.iter().any(|r| words_of(r).map(|w| w > 0).unwrap_or(false));
                                    if !any_words {
                                        ui.add_space(5.0);
                                        ui.label(egui::RichText::new(first_words_hint(zh)).size(11.5).color(theme::ink_dim()));
                                    }
                                    ui.add_space(5.0);
                                    let list_h = (rows.len() as f32 * ROW_H).min(LIST_MAX_H);
                                    egui::ScrollArea::vertical()
                                        .id_salt(LIST_ID)
                                        .auto_shrink([false, true])
                                        .max_height(list_h)
                                        .show(ui, |ui| {
                                            let row_w = (inner_w - 10.0).max(160.0);
                                            for row in rows.iter() {
                                                let words = words_of(row);
                                                let mark = chapter_mark(words, goals.chapter);
                                                let is_current = summary.current_rel.as_deref() == Some(row.rel.as_str());
                                                let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, ROW_H), Sense::hover());
                                                if is_current {
                                                    ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
                                                }
                                                ui.painter().text(
                                                    egui::pos2(rect.left() + 12.0, rect.center().y),
                                                    Align2::CENTER_CENTER,
                                                    mark,
                                                    egui::FontId::new(11.0, egui::FontFamily::Proportional),
                                                    theme::ink_dim(),
                                                );
                                                let wt = match words {
                                                    Some(w) => format!("{w} {}", unit(zh)),
                                                    None => "—".to_string(),
                                                };
                                                let wfont = font_small();
                                                let ww = ui.painter().layout_no_wrap(wt.clone(), wfont.clone(), theme::ink_dim()).size().x;
                                                let tfont = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                                                let tx = rect.left() + 34.0;
                                                let avail = rect.right() - ww - 22.0 - tx;
                                                let mut shown_title = row.title.clone();
                                                if ui.painter().layout_no_wrap(shown_title.clone(), tfont.clone(), theme::ink()).size().x > avail && avail > 24.0 {
                                                    // 太长：保留开头并在末尾加省略号，完整标题在 a11y 名里
                                                    let mut cut = String::new();
                                                    for ch in row.title.chars() {
                                                        cut.push(ch);
                                                        if ui.painter().layout_no_wrap(format!("{cut}…"), tfont.clone(), theme::ink()).size().x > avail {
                                                            cut.pop();
                                                            break;
                                                        }
                                                    }
                                                    shown_title = format!("{}…", cut.trim_end());
                                                }
                                                ui.painter().text(egui::pos2(tx, rect.center().y), Align2::LEFT_CENTER, shown_title, tfont, theme::ink());
                                                ui.painter().text(egui::pos2(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, wt.clone(), wfont, theme::ink_dim());
                                                let status = chapter_status(words, goals.chapter, zh);
                                                let name = if zh {
                                                    format!("{}，{}，{}{}", row.title, wt, status, if is_current { "，当前章" } else { "" })
                                                } else {
                                                    format!("{}, {}, {}{}", row.title, wt, status, if is_current { ", current chapter" } else { "" })
                                                };
                                                a11y::region_with(
                                                    ui,
                                                    rect,
                                                    egui::Id::new(("f25_stats_chapter_item", row.rel.as_str())),
                                                    Role::ListItem,
                                                    name,
                                                    |b| {
                                                        if is_current {
                                                            b.set_selected(true);
                                                        }
                                                    },
                                                );
                                                hits.rows.push((row.rel.clone(), rect));
                                            }
                                        });
                                    ui.add_space(7.0);
                                    ui.label(egui::RichText::new(legend(zh, goals.chapter > 0)).size(11.0).color(theme::ink_faint()));
                                }

                                // ============ ⑤ 目标设置：三只墨池 + 一枚墨印主按钮 ============
                                ui.add_space(20.0);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(goals_heading(zh)).size(12.5).color(theme::ink_dim()));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let (clicked, rect) = primary_button(
                                            ui,
                                            save_label(zh),
                                            if zh { "保存目标" } else { "Save goals" },
                                            egui::Id::new("f25_stats_save_btn"),
                                        );
                                        hits.save = Some(rect);
                                        if clicked {
                                            save_clicked = true;
                                        }
                                    });
                                });
                                ui.add_space(6.0);
                                let fields: [(&mut String, &str, usize); 3] = [
                                    (&mut *daily, ID_DAILY, 0),
                                    (&mut *session, ID_SESSION, 1),
                                    (&mut *chapter, ID_CHAPTER, 2),
                                ];
                                for (value, id, which) in fields {
                                    let valid = parse_goal_field(value).is_ok();
                                    let (row, _) = ui.allocate_exact_size(Vec2::new(inner_w, FIELD_STEP), Sense::hover());
                                    let label = field_label(zh, which);
                                    ui.painter().text(egui::pos2(row.left(), row.center().y), Align2::LEFT_CENTER, label, small.clone(), theme::ink_dim());
                                    let name = if zh {
                                        format!("{label}（{}）", unit(zh))
                                    } else {
                                        format!("{label} ({})", unit(zh))
                                    };
                                    let (resp, pool) = goal_field(ui, row, id, value, &name, valid);
                                    ui.painter().text(
                                        egui::pos2(pool.right() + 10.0, row.center().y),
                                        Align2::LEFT_CENTER,
                                        unit(zh),
                                        small.clone(),
                                        theme::ink_faint(),
                                    );
                                    ui.painter().text(
                                        egui::pos2(row.right(), row.center().y),
                                        Align2::RIGHT_CENTER,
                                        field_unit_hint(zh),
                                        egui::FontId::new(11.0, egui::FontFamily::Proportional),
                                        theme::ink_faint(),
                                    );
                                    match which {
                                        0 => hits.daily = Some(pool),
                                        1 => hits.session = Some(pool),
                                        _ => hits.chapter = Some(pool),
                                    }
                                    if ime_ok && resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                        enter_save = true;
                                    }
                                }
                                // 回执 / 错误就地显示（不自动消失；下一次保存动作或关面板才清）。
                                // 错误用 alert 色 + 文字说明哪里不对、怎么改；颜色不单独表意。
                                if let Some(err) = &save_error {
                                    ui.add_space(6.0);
                                    ui.label(egui::RichText::new(save_error_text(err, zh)).size(12.0).color(theme::alert()));
                                }
                                if let Some(n) = &note {
                                    ui.add_space(8.0);
                                    let color = match n.kind {
                                        NoteKind::Error => theme::alert(),
                                        NoteKind::Ok => theme::ink(),
                                        NoteKind::Info => theme::ink_dim(),
                                    };
                                    let text = match n.kind {
                                        NoteKind::Ok => format!("✓ {}", n.text),
                                        _ => n.text.clone(),
                                    };
                                    ui.label(egui::RichText::new(text).size(12.0).color(color));
                                }
                                ui.add_space(4.0);
                            });
                    });
            })
    };

    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.stats_ui.hits = hits;

    // 点遮罩（面板外）= 关；点在面板里的空白处不算
    let inside_panel = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|q| panel_rect.contains(q))
        .unwrap_or(false);
    let mut close = close_clicked || (scrim_clicked && !inside_panel);
    if save_clicked || enter_save {
        app.stats_save_goals();
        close = close_clicked; // 保存后面板留着，结果就地可见
    }
    if close {
        app.stats_close_panel();
    }
}