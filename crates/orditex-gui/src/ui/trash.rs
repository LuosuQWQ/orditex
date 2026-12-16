//! 回收站（F-24 · P3b 归位）：不再是一张居中的退稿登记簿浮层，而是**左栏 Binder 里最后一个
//! 文件夹样式虚拟节点**（固定排在 manifest 所有文件夹/文档之后；只在工程 Binder 模式出现）。
//!
//! 视觉/交互口径（docs/45 §0.5/§1/§2/§4 · docs/25 拍板）：
//! - 节点本身就像 Binder 的文件夹行：折叠三角 + 小文件夹图标 +「回收站」+ 条目数；点它展开/收起。
//! - 展开后缩进列出 TrashStore 条目：每张「退稿签」用 `theme::surface()` 小纸片托住——
//!   标题（右缘标原大小）/ 原路径 / 删除时间 / 异常条目的 problem 说明（alert_wash 小块）/
//!   紧凑动作（恢复·永久删除；撞名后换名恢复；两段式确认问句+取消）。
//! - 窄至 180pt 仍可用：按钮用 kit 的短标签自适应（宽了显示全称，放不下先缩成短词，再放不下就竖排）；
//!   英文不夹中文；所有文案/回执沿用 `title_text/count_text/empty_copy/state_note/error_reason`。
//! - 空态、读盘失败（+重试）、恢复/删除/换名/清空的回执或错误都在左栏就地显示；
//!   成功仍有全局 Toast（旧行为不变），同时 `trash_notice` 留一条页内回执直到下次动作。
//! - 状态机沿用 `OrditexApp` 上的 `trash_open`（此节点展开）/`trash_entries`（缓存）/`trash_confirm`（两段式）/
//!   `trash_error`/`trash_conflict`/`trash_hits`，另加 `trash_notice`（成功回执）。只负责画与收集动作，
//!   文件/manifest/侧栏刷新的真正逻辑仍走 `trash_restore_entry / trash_purge_entry / trash_empty_all`。
//! - I1：L1 家具本身不拦键盘（展开着也能照常写正文）。只有两段式确认态、或键盘焦点真的落在
//!   回收站控件上（Tab/点击进入，供 Enter/Space 激活）时，才由 `ModalLayer::Trash` 暂收键盘；
//!   Esc 先退出确认/控件焦点（作废未确认的删除），不收起节点、不关侧栏；再回编辑器。

use std::sync::Arc;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Id, Painter, Pos2, Rect, Sense, Vec2};
use orditex_core::ErrCode;
use orditex_store::{RestoreOptions, TrashEntry, TrashState, TrashStore};

use crate::app::{Document, OrditexApp, ModalLayer};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;
use crate::ui::kit;
use crate::ui::toast::Toast;

/// 虚拟节点的稳定 key（`sidebar.selected` / 用例里定位它；不会与 manifest 路径冲突）。
pub const TRASH_KEY: &str = "__trash__";
const NODE_H: f32 = 36.0;
const EDGE_L: f32 = 10.0;
const EDGE_R: f32 = 20.0;
const CARD_PAD_X: f32 = 6.0;
const CARD_PAD_T: f32 = 7.0;
const CARD_PAD_B: f32 = 8.0;
const TITLE_H: f32 = 18.0;
const PATH_H: f32 = 15.0;
const TIME_H: f32 = 14.0;
const CARD_GAP: f32 = 8.0;
const BTN_H: f32 = 26.0;
const BTN_PAD_X: f32 = 7.0;
const BTN_MIN_W: f32 = 42.0;
const BTN_GAP: f32 = 6.0;
const BTN_ROW_GAP: f32 = 4.0;
const BTN_FONT: f32 = 11.5;
const NOTICE_FONT: f32 = 11.5;
const NOTICE_PAD_X: f32 = 8.0;
const NOTICE_PAD_Y: f32 = 6.5;
/// 删除时间是 UTC（`orditex_store::clock` 只认 UTC）。和版本历史同一约定：按 UTC+8 近似
/// 本地时间显示到分钟，国内用户看到的钟点是对的，不引时区库。
const LOCAL_OFFSET_SECS: i64 = 8 * 3600;

/// 两段式确认：回收站节点里正在等第二次点击的动作（切走/点别处/Esc 都作废）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashConfirm {
    /// 永久删除某一条：第一次点「永久删除」只把按钮换成「确认永久删除？」，再点才动手。
    Purge(String),
    /// 清空整个回收站。
    Empty,
}

/// 回收站这一帧的按钮热区（用例 / 截图脚本按它点）。
/// P3b 后 `panel` 是左栏里这一整段（节点+展开内容）的屏幕矩形；`node` 是文件夹节点行。
#[derive(Clone, Debug)]
pub struct TrashHits {
    /// 整段回收站区域（节点 + 展开后的提示/条目/动作）。
    pub panel: Rect,
    /// 文件夹节点行（点它展开/收起）。
    pub node: Rect,
    /// 旧浮层的关闭按钮；L1 归位后不再有，保留字段只为兼容（恒为 NOTHING）。
    pub close: Rect,
    /// 「恢复」
    pub restore: Vec<(String, Rect)>,
    /// 「换个名字恢复」（只在撞名失败后出现）
    pub restore_rename: Vec<(String, Rect)>,
    /// 「永久删除」；确认态下这里是「确认永久删除？」的矩形
    pub purge: Vec<(String, Rect)>,
    /// 行内确认的「取消」
    pub cancel: Vec<(String, Rect)>,
    /// 「清空回收站」（展开且有可删条目时）
    pub empty: Rect,
    /// 清空确认态的「确认清空回收站？」
    pub empty_confirm: Rect,
    /// 清空确认态的「取消」
    pub empty_cancel: Rect,
    /// 读取失败时的「重试」
    pub retry: Rect,
    /// 每条目卡片的矩形（可见性/几何断言用）
    pub entries: Vec<(String, Rect)>,
}

impl Default for TrashHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            node: Rect::NOTHING,
            close: Rect::NOTHING,
            restore: Vec::new(),
            restore_rename: Vec::new(),
            purge: Vec::new(),
            cancel: Vec::new(),
            empty: Rect::NOTHING,
            empty_confirm: Rect::NOTHING,
            empty_cancel: Rect::NOTHING,
            retry: Rect::NOTHING,
            entries: Vec::new(),
        }
    }
}

impl TrashHits {
    fn find(list: &[(String, Rect)], id: &str) -> Option<Rect> {
        list.iter().find(|(i, _)| i == id).map(|(_, r)| *r)
    }
    pub fn restore_of(&self, id: &str) -> Option<Rect> {
        Self::find(&self.restore, id)
    }
    pub fn rename_of(&self, id: &str) -> Option<Rect> {
        Self::find(&self.restore_rename, id)
    }
    pub fn purge_of(&self, id: &str) -> Option<Rect> {
        Self::find(&self.purge, id)
    }
    pub fn cancel_of(&self, id: &str) -> Option<Rect> {
        Self::find(&self.cancel, id)
    }
    pub fn entry_of(&self, id: &str) -> Option<Rect> {
        Self::find(&self.entries, id)
    }
}
// ============================================================ 文案（中英两套，纯函数，用例直接钉）

pub fn title_text(zh: bool) -> &'static str {
    if zh { "回收站" } else { "Trash" }
}

pub fn count_text(n: usize, zh: bool) -> String {
    if zh {
        format!("共 {n} 条")
    } else if n == 1 {
        "1 item".to_string()
    } else {
        format!("{n} items")
    }
}

/// 空状态：(主句, 下一步提示)。
pub fn empty_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("回收站是空的", "从侧栏删除的文档会先来到这里，可以随时恢复。")
    } else {
        ("Trash is empty", "Docs you delete from the sidebar come here first, and you can restore them anytime.")
    }
}

/// 没有工程时的提示：(主句, 下一步提示)。
pub fn no_project_copy(zh: bool) -> (&'static str, &'static str) {
    if zh {
        ("回收站只在工程里可用", "打开一个工程后，从侧栏删除的文档会先来到这里。")
    } else {
        ("Trash is only available in a project", "Open a project, and docs you delete from the sidebar will come here first.")
    }
}

fn empty_label(zh: bool) -> &'static str {
    if zh { "清空回收站" } else { "Empty trash" }
}
fn empty_confirm_label(zh: bool) -> &'static str {
    if zh { "确认清空回收站？" } else { "Empty trash?" }
}
fn cancel_label(zh: bool) -> &'static str {
    if zh { "取消" } else { "Cancel" }
}

// ============================================================ 展示辅助（纯函数）

/// 时间戳 → `YYYY-MM-DD HH:MM`（UTC+8 近似本地，见 `LOCAL_OFFSET_SECS`）。
/// 解析不了就退回字符串本身截到分钟；空串显示破折号，不编时间。
pub fn format_deleted_at(ts: &str) -> String {
    let ts = ts.trim();
    if ts.is_empty() {
        return "—".to_string();
    }
    if let Some(t) = orditex_store::clock::parse_rfc3339(ts) {
        let secs = orditex_store::clock::unix_secs(t) + LOCAL_OFFSET_SECS;
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        let (y, m, d) = orditex_store::clock::civil_from_days(days);
        return format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", sod / 3600, (sod % 3600) / 60);
    }
    let b = ts.as_bytes();
    if ts.is_ascii() && b.len() >= 16 && b[4] == b'-' && b[10] == b'T' {
        return ts[..16].replacen('T', " ", 1);
    }
    ts.to_string()
}

/// 大小：不到 1 KB 用 B，其余 KB / MB 一位小数。
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{:.1} MB", b / MB)
    }
}

/// 能不能一键恢复：只有记录完好、文件副本还认得出来的 `Ready` 条目才行。
/// `Damaged` / `Pending`（以及 `problem` 非空的异常条目）面板不给「恢复」按钮，只给永久删除。
pub fn can_restore(e: &TrashEntry) -> bool {
    e.state == TrashState::Ready && e.problem.is_none()
}

/// 不能恢复的条目在行里就地说明原因（中文沿用存储层给的 `problem`；英文按状态给完整英文，
/// 不把中文的 `problem` 混进英文界面）。
pub fn state_note(e: &TrashEntry, zh: bool) -> Option<String> {
    if can_restore(e) {
        return None;
    }
    match e.state {
        TrashState::Pending => Some(if zh {
            let why = e.problem.clone().unwrap_or_else(|| "删除未完成：原件仍在原位置".to_string());
            format!("{why}。这条记录可以直接永久删除。")
        } else {
            "The deletion didn't finish; the original is still where it was. You can delete this record permanently."
                .to_string()
        }),
        TrashState::Damaged => Some(if zh {
            e.problem.clone().unwrap_or_else(|| "条目记录损坏或缺失，无法自动恢复".to_string())
        } else {
            "Can't restore this entry: its record is damaged or missing. You can move the file out of .orditex/trash by hand, or delete the entry permanently."
                .to_string()
        }),
        TrashState::Ready => Some(if zh {
            e.problem.clone().unwrap_or_else(|| "回收站里的文件副本不见了，无法恢复".to_string())
        } else {
            "Can't restore this entry: its file copy is missing from the trash. You can still delete it permanently."
                .to_string()
        }),
    }
}

/// 存储层错误 → 给用户看的原因。中文直接说存储层写的那句（不带 `[code]` 前缀）；
/// 英文按错误码给，绝不把中文原因混进英文界面。
pub fn error_reason(e: &orditex_core::OrditexError, zh: bool) -> String {
    if zh {
        return e.message.clone();
    }
    match e.code {
        ErrCode::Conflict => "something already exists there; nothing was overwritten".to_string(),
        ErrCode::NotFound => "it is no longer where it was expected".to_string(),
        ErrCode::Locked => "it is locked; unlock it first".to_string(),
        ErrCode::PermissionDenied => "permission was denied; the file may be read-only".to_string(),
        ErrCode::ReadOnly => "the project is read-only".to_string(),
        ErrCode::General => {
            // 存储层有几类拒绝走的是 General + 中文说明；英文界面按关键词给同义的原因，不把中文漏出来
            let m = &e.message;
            if m.contains("锁定") {
                "it is locked; unlock it first".to_string()
            } else if m.contains("归档") {
                "archived docs don't go to the trash; restore it to its original location first".to_string()
            } else if m.contains("不在了") || m.contains("找不到") {
                "the file is no longer there".to_string()
            } else if m.contains("损坏") || m.contains("缺少") {
                "its record is damaged or incomplete".to_string()
            } else {
                "orditex couldn't complete the operation".to_string()
            }
        }
        _ => "orditex couldn't complete the operation".to_string(),
    }
}


// ============================================================ 布局计划（相对整段顶部；量字高/按钮宽都走真 Painter）

#[derive(Clone, Debug, PartialEq, Eq)]
enum TrashAct {
    ToggleNode,
    Restore { id: String, as_new: bool },
    AskPurge(String),
    ConfirmPurge(String),
    CancelPurge,
    Retry,
    AskEmpty,
    ConfirmEmpty,
    CancelEmpty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BtnVisual {
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone)]
struct ActSpec {
    act: TrashAct,
    kind: BtnVisual,
    full: String,
    short: String,
    a11y: String,
}

#[derive(Clone)]
struct ActionButton {
    act: TrashAct,
    kind: BtnVisual,
    label: String,
    a11y: String,
    rect: Rect,
}

#[derive(Clone)]
struct ActionLayout {
    buttons: Vec<ActionButton>,
    height: f32,
}

impl ActionLayout {
    fn empty() -> Self {
        Self { buttons: Vec::new(), height: 0.0 }
    }
}

struct NoticePlan {
    tone: kit::Tone,
    galley: Arc<egui::Galley>,
    rect: Rect,
}

struct EmptyPlan {
    title: Arc<egui::Galley>,
    hint: Arc<egui::Galley>,
    rect: Rect,
}

struct EntryPlan {
    id: String,
    rect: Rect,
    height: f32,
    /// 读屏念的整条记录摘要：标题、原位置、删除时间、大小（+ 异常说明，若有）。
    a11y: String,
    title: Arc<egui::Galley>,
    size: Arc<egui::Galley>,
    path: Arc<egui::Galley>,
    time: Arc<egui::Galley>,
    /// (异常说明的折行 galley, alert_wash 小块矩形)
    note: Option<(Arc<egui::Galley>, Rect)>,
    actions: ActionLayout,
}

/// 这一帧回收站段的完整几何计划（相对整段左上角；`height` 已包含所有展开内容）。
pub struct TrashPlan {
    pub height: f32,
    expanded: bool,
    notices: Vec<NoticePlan>,
    retry: Option<ActionLayout>,
    caption: Option<(String, Pos2)>,
    empty: Option<EmptyPlan>,
    entries: Vec<EntryPlan>,
    footer: Option<ActionLayout>,
}

fn prop(px: f32) -> FontId {
    FontId::new(px, FontFamily::Proportional)
}

fn ellipsis(p: &Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(12.0));
    p.layout_job(job)
}

fn wrap_text(p: &Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    p.layout(text.to_string(), font, color, max_w.max(24.0))
}

fn text_w(p: &Painter, text: &str, font: FontId) -> f32 {
    p.layout_no_wrap(text.to_string(), font, theme::ink()).size().x
}

fn act_id(act: &TrashAct) -> Id {
    match act {
        TrashAct::ToggleNode => Id::new("f43_trash_node"),
        TrashAct::Restore { id, .. } => Id::new(("f43_trash_restore", id.as_str())),
        TrashAct::AskPurge(id) | TrashAct::ConfirmPurge(id) => Id::new(("f43_trash_purge", id.as_str())),
        TrashAct::CancelPurge => Id::new("f43_trash_cancel_purge"),
        TrashAct::Retry => Id::new("f43_trash_retry"),
        TrashAct::AskEmpty | TrashAct::ConfirmEmpty => Id::new("f43_trash_empty"),
        TrashAct::CancelEmpty => Id::new("f43_trash_empty_cancel"),
    }
}

/// 自适应按钮排版：先试全部全称一行 → 再试短词一行 → 还放不下就每个动作单独一行
/// （单行时全称自己放得下就用全称，否则用短词）。每行在 `x_left..x_left+max_w` 内右对齐。
fn layout_actions(p: &Painter, specs: Vec<ActSpec>, x_left: f32, max_w: f32, y_top: f32) -> ActionLayout {
    if specs.is_empty() {
        return ActionLayout::empty();
    }
    let font = prop(BTN_FONT);
    let nat = |s: &str| -> f32 { (text_w(p, s, font.clone()) + BTN_PAD_X * 2.0).max(BTN_MIN_W) };
    let fw: Vec<f32> = specs.iter().map(|s| nat(&s.full)).collect();
    let sw: Vec<f32> = specs.iter().map(|s| nat(&s.short)).collect();
    let n = specs.len();
    let fits = |ws: &[f32]| -> bool { ws.iter().sum::<f32>() + BTN_GAP * (n.saturating_sub(1)) as f32 <= max_w + 0.01 };
    let mut rows: Vec<Vec<(usize, f32, String)>> = Vec::new();
    if fits(&fw) {
        rows.push((0..n).map(|i| (i, fw[i], specs[i].full.clone())).collect());
    } else if fits(&sw) {
        rows.push((0..n).map(|i| (i, sw[i], specs[i].short.clone())).collect());
    } else {
        for i in 0..n {
            let (label, w) = if fw[i] <= max_w + 0.01 {
                (specs[i].full.clone(), fw[i])
            } else {
                (specs[i].short.clone(), sw[i].min(max_w))
            };
            rows.push(vec![(i, w, label)]);
        }
    }
    let row_count = rows_len_hint(&specs, &fw, &sw, max_w);
    let mut buttons = Vec::new();
    let mut y = y_top;
    for (ri, row) in rows.iter().enumerate() {
        let total: f32 = row.iter().map(|(_, w, _)| *w).sum::<f32>() + BTN_GAP * (row.len().saturating_sub(1)) as f32;
        let mut x = x_left + (max_w - total).max(0.0);
        for (si, w, label) in row {
            let s = &specs[*si];
            buttons.push(ActionButton {
                act: s.act.clone(),
                kind: s.kind,
                label: label.clone(),
                a11y: s.a11y.clone(),
                rect: Rect::from_min_size(Pos2::new(x, y), Vec2::new(*w, BTN_H)),
            });
            x += *w + BTN_GAP;
        }
        y += BTN_H;
        if ri + 1 < row_count {
            y += BTN_ROW_GAP;
        }
    }
    ActionLayout { buttons, height: y - y_top }
}

/// 与 `layout_actions` 的排法保持一致，仅用于知道行数（决定行间 gap）。抽出来避免在循环里重复借用。
fn rows_len_hint(specs: &[ActSpec], fw: &[f32], sw: &[f32], max_w: f32) -> usize {
    let n = specs.len();
    let fits = |ws: &[f32]| -> bool { ws.iter().sum::<f32>() + BTN_GAP * (n.saturating_sub(1)) as f32 <= max_w + 0.01 };
    if fits(fw) || fits(sw) {
        1
    } else {
        n
    }
}

fn push_notice(p: &Painter, notices: &mut Vec<NoticePlan>, text: &str, tone: kit::Tone, avail_w: f32, y: f32) -> f32 {
    let (_, fg) = kit::notice_colors(tone);
    let g = wrap_text(p, text, prop(NOTICE_FONT), fg, avail_w - NOTICE_PAD_X * 2.0);
    let h = g.size().y + NOTICE_PAD_Y * 2.0;
    notices.push(NoticePlan {
        tone,
        galley: g,
        rect: Rect::from_min_size(Pos2::new(EDGE_L, y), Vec2::new(avail_w, h)),
    });
    h
}

fn ensure_loaded(app: &mut OrditexApp) {
    if app.project.is_some() && app.trash_entries.is_none() && app.trash_error.is_none() {
        app.trash_reload();
    }
}

fn sep(zh: bool) -> &'static str {
    if zh { "：" } else { ": " }
}

fn entry_specs(entry: &TrashEntry, app: &OrditexApp, zh: bool) -> Vec<ActSpec> {
    let mut specs = Vec::new();
    let title = if entry.title.trim().is_empty() { entry.id.clone() } else { entry.title.clone() };
    let id = entry.id.clone();
    let armed = matches!(app.trash_confirm, Some(TrashConfirm::Purge(ref p)) if p == &entry.id);
    // 确认态只留「确认永久删除？」+「取消」：不让「恢复」和不可逆确认并排，降低手滑。
    if can_restore(entry) && !armed {
        let is_conflict = app.trash_conflict.as_deref() == Some(entry.id.as_str());
        if is_conflict {
            let full = if zh { "换个名字恢复" } else { "Restore with a new name" }.to_string();
            let short = if zh { "换名恢复" } else { "Restore as new" }.to_string();
            specs.push(ActSpec {
                act: TrashAct::Restore { id: id.clone(), as_new: true },
                kind: BtnVisual::Secondary,
                a11y: format!("{full}{}{title}", sep(zh)),
                full,
                short,
            });
        } else {
            let full = if zh { "恢复" } else { "Restore" }.to_string();
            specs.push(ActSpec {
                act: TrashAct::Restore { id: id.clone(), as_new: false },
                kind: BtnVisual::Secondary,
                a11y: format!("{full}{}{title}", sep(zh)),
                short: full.clone(),
                full,
            });
        }
    }
    if armed {
        let confirm = if zh { "确认永久删除？" } else { "Delete permanently?" }.to_string();
        let cancel = if zh { "取消" } else { "Cancel" }.to_string();
        specs.push(ActSpec {
            act: TrashAct::ConfirmPurge(id.clone()),
            kind: BtnVisual::Danger,
            a11y: if zh { format!("确认永久删除「{title}」？") } else { format!("Delete \"{title}\" permanently?") },
            short: confirm.clone(),
            full: confirm,
        });
        specs.push(ActSpec {
            act: TrashAct::CancelPurge,
            kind: BtnVisual::Ghost,
            a11y: format!("{cancel}{}{title}", sep(zh)),
            short: cancel.clone(),
            full: cancel,
        });
    } else {
        let full = if zh { "永久删除" } else { "Delete permanently" }.to_string();
        let short = if zh { "删除" } else { "Delete" }.to_string();
        specs.push(ActSpec {
            act: TrashAct::AskPurge(id.clone()),
            kind: BtnVisual::Danger,
            a11y: format!("{full}{}{title}", sep(zh)),
            short,
            full,
        });
    }
    specs
}

fn plan_entry(p: &Painter, entry: &TrashEntry, app: &OrditexApp, zh: bool, card_x: f32, card_w: f32, top: f32) -> EntryPlan {
    let inner_w = (card_w - CARD_PAD_X * 2.0).max(60.0);
    let inner_x = card_x + CARD_PAD_X;
    let title_text = if entry.title.trim().is_empty() { entry.id.clone() } else { entry.title.clone() };
    let size_text = format_size(entry.bytes);
    let size_font = prop(10.5);
    let size_g = p.layout_no_wrap(size_text.clone(), size_font, theme::ink_dim());
    let size_w = size_g.size().x;
    let title = ellipsis(p, &title_text, prop(13.0), theme::ink(), (inner_w - size_w - 6.0).max(24.0));
    let path_raw = if entry.original_path.trim().is_empty() { "—".to_string() } else { entry.original_path.clone() };
    let path = ellipsis(p, &path_raw, prop(11.0), theme::ink_dim(), inner_w);
    let time_text = format_deleted_at(&entry.deleted_at);
    let time = ellipsis(p, &time_text, prop(10.5), theme::ink_faint(), inner_w);
    let mut cy = top + CARD_PAD_T + TITLE_H + PATH_H + TIME_H;
    let note = state_note(entry, zh).map(|text| {
        let g = wrap_text(p, &text, prop(10.5), theme::alert(), inner_w - 12.0);
        let h = g.size().y + 10.0;
        cy += 5.0;
        let rect = Rect::from_min_size(Pos2::new(inner_x, cy), Vec2::new(inner_w, h));
        cy += h;
        (g, rect)
    });
    cy += 7.0;
    let actions = layout_actions(p, entry_specs(entry, app, zh), inner_x, inner_w, cy);
    cy += actions.height + CARD_PAD_B;
    let mut a11y = if zh {
        format!("{}，原位置：{}，删除时间：{}，大小：{}", title_text, path_raw, time_text, size_text)
    } else {
        format!("{}, originally {}, deleted {}, size {}", title_text, path_raw, time_text, size_text)
    };
    if let Some((_, _)) = &note {
        if let Some(n) = state_note(entry, zh) {
            a11y.push_str(if zh { "。" } else { ". " });
            a11y.push_str(n.trim_end_matches(['。', '.']));
        }
    }
    EntryPlan {
        id: entry.id.clone(),
        rect: Rect::from_min_size(Pos2::new(card_x, top), Vec2::new(card_w, cy - top)),
        height: cy - top,
        a11y,
        title,
        size: size_g,
        path,
        time,
        note,
        actions,
    }
}

/// 给 `sidebar::view::list` 用：量出这一帧回收站段占多高（并保证展开时条目已从磁盘读入）。
pub fn plan(ui: &egui::Ui, app: &mut OrditexApp, width: f32) -> TrashPlan {
    ensure_loaded(app);
    let p = ui.painter();
    let zh = app.lang == Lang::Zh;
    let w = width.max(120.0);
    let avail = (w - EDGE_L - EDGE_R).max(80.0);
    let mut out = TrashPlan {
        height: NODE_H,
        expanded: false,
        notices: Vec::new(),
        retry: None,
        caption: None,
        empty: None,
        entries: Vec::new(),
        footer: None,
    };
    if !app.trash_open {
        return out;
    }
    out.expanded = true;
    let mut y = NODE_H + 4.0;
    if let Some(list) = app.trash_entries.as_ref() {
        if !list.is_empty() {
            out.caption = Some((count_text(list.len(), zh), Pos2::new(EDGE_L + 2.0, y)));
            y += 18.0 + 2.0;
        }
    }
    if let Some(err) = app.trash_error.clone() {
        y += push_notice(p, &mut out.notices, &err, kit::Tone::Error, avail, y) + 6.0;
        if app.trash_entries.is_none() {
            let label = if zh { "重试" } else { "Retry" }.to_string();
            let retry = layout_actions(
                p,
                vec![ActSpec { act: TrashAct::Retry, kind: BtnVisual::Secondary, a11y: label.clone(), short: label.clone(), full: label }],
                EDGE_L,
                avail,
                y,
            );
            y += retry.height + 6.0;
            out.retry = Some(retry);
        }
    }
    if let Some(note) = app.trash_notice.clone().filter(|s| !s.is_empty()) {
        y += push_notice(p, &mut out.notices, &note, kit::Tone::Success, avail, y) + 6.0;
    }
    if let Some(list) = app.trash_entries.as_ref() {
        if list.is_empty() {
            let (main, hint) = empty_copy(zh);
            let title = p.layout_no_wrap(main.to_string(), prop(12.0), theme::ink_dim());
            let hint_g = wrap_text(p, hint, prop(11.0), theme::ink_faint(), avail - 16.0);
            let h = 8.0 + title.size().y + 3.0 + hint_g.size().y + 8.0;
            out.empty = Some(EmptyPlan {
                title,
                hint: hint_g,
                rect: Rect::from_min_size(Pos2::new(EDGE_L, y), Vec2::new(avail, h)),
            });
            y += h;
        } else {
            for entry in list {
                let ep = plan_entry(p, entry, app, zh, EDGE_L, avail, y);
                y += ep.height + CARD_GAP;
                out.entries.push(ep);
            }
            y -= CARD_GAP;
            y += 6.0;
            let empty_armed = matches!(app.trash_confirm, Some(TrashConfirm::Empty));
            let footer = if empty_armed {
                let confirm = empty_confirm_label(zh).to_string();
                let cancel = cancel_label(zh).to_string();
                layout_actions(
                    p,
                    vec![
                        ActSpec { act: TrashAct::ConfirmEmpty, kind: BtnVisual::Danger, a11y: confirm.clone(), short: confirm.clone(), full: confirm },
                        ActSpec { act: TrashAct::CancelEmpty, kind: BtnVisual::Ghost, a11y: cancel.clone(), short: cancel.clone(), full: cancel },
                    ],
                    EDGE_L + CARD_PAD_X,
                    avail - CARD_PAD_X * 2.0,
                    y,
                )
            } else {
                let label = empty_label(zh).to_string();
                layout_actions(
                    p,
                    vec![ActSpec { act: TrashAct::AskEmpty, kind: BtnVisual::Danger, a11y: label.clone(), short: label.clone(), full: label }],
                    EDGE_L + CARD_PAD_X,
                    avail - CARD_PAD_X * 2.0,
                    y,
                )
            };
            y += footer.height;
            if !footer.buttons.is_empty() {
                out.footer = Some(footer);
            }
        }
    }
    out.height = (y + 6.0).max(NODE_H);
    out
}
// ============================================================ 画：左栏 Binder 里的回收站段

/// 不在工程 Binder / 侧栏收起 / 切去 Files/Toc 时：清掉上一帧热区、确认态与键盘归属。
pub fn sidebar_hidden(app: &mut OrditexApp) {
    app.trash_hits = TrashHits::default();
    app.trash_confirm = None;
    app.sidebar.trash_keyboard_focus = false;
}

fn is_keyboard_event(ev: &egui::Event) -> bool {
    matches!(
        ev,
        egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Paste(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Ime(_)
    )
}

fn surrender_if_trash_focus(ctx: &egui::Context, ids: &[Id]) {
    if let Some(f) = ctx.memory(|m| m.focused()) {
        if ids.contains(&f) {
            ctx.memory_mut(|m| m.surrender_focus(f));
        }
    }
}

/// 破坏性文字按钮：平时是 alert 墨字、无底；悬停/按下垫中性墨块；键盘焦点垫 accent_wash + 左条；
/// 进入确认态后常驻 `alert_wash` 底 + 问句文案（不只靠颜色表意）。不抢墨印主按钮的视觉分量。
fn danger_button(ui: &mut egui::Ui, p: &Painter, rect: Rect, id: Id, label: &str, armed: bool, a11y: &str) -> egui::Response {
    let extra: &str = if armed { "再按一次确认；Esc 取消 / Press again to confirm; Esc cancels" } else { "" };
    let resp = a11y::interact_with(ui, rect, id, Sense::click(), Role::Button, a11y, |n| {
        if !extra.is_empty() {
            n.set_description(extra);
        }
    });
    let st = kit::state_of(&resp, false);
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    let fill: Option<Color32> = if armed {
        Some(match st {
            kit::State::Hover => kit::tint(theme::alert_wash(), kit::State::Hover),
            kit::State::Pressed => kit::tint(theme::alert_wash(), kit::State::Pressed),
            _ => theme::alert_wash(),
        })
    } else {
        match st {
            kit::State::Hover | kit::State::Pressed => Some(kit::tint(theme::sidebar(), st)),
            kit::State::Focus => Some(theme::accent_wash()),
            _ => None,
        }
    };
    if let Some(c) = fill {
        p.rect_filled(rect, rounding, c);
    }
    if st == kit::State::Focus {
        kit::focus_bar(p, rect);
    }
    let fg = theme::danger();
    let g = p.layout_no_wrap(label.to_string(), prop(BTN_FONT), fg);
    p.galley(rect.center() - g.size() * 0.5, g, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn draw_action_button(ui: &mut egui::Ui, p: &Painter, ab: &ActionButton, origin: Pos2) -> bool {
    let rect = ab.rect.translate(origin.to_vec2());
    let id = act_id(&ab.act);
    let resp = match ab.kind {
        BtnVisual::Secondary | BtnVisual::Ghost => {
            let kind = if matches!(ab.kind, BtnVisual::Secondary) { kit::ButtonKind::Secondary } else { kit::ButtonKind::Ghost };
            kit::button(
                ui,
                rect,
                kit::Button {
                    id,
                    label: ab.label.as_str(),
                    kind,
                    on: theme::sidebar(),
                    enabled: true,
                    busy: None,
                    a11y: ab.a11y.as_str(),
                    font: prop(BTN_FONT),
                },
            )
        }
        BtnVisual::Danger => {
            let armed = matches!(ab.act, TrashAct::ConfirmPurge(_) | TrashAct::ConfirmEmpty);
            danger_button(ui, p, rect, id, &ab.label, armed, &ab.a11y)
        }
    };
    kit::activated(ui, &resp)
}

/// 把计划落到左栏的 `area` 里：`top_y` 是整段顶部这一帧的屏幕 y（已含滚动）。
/// 顺序绘制节点→提示→条目→底部动作；点击动作在绘制末尾立即走 App 层既有方法。
pub fn draw_embedded(ui: &mut egui::Ui, area: Rect, top_y: f32, app: &mut OrditexApp, plan: &TrashPlan) {
    let owned_for_keys = app.trash_confirm.is_some() || app.sidebar.trash_keyboard_focus || app.key_owner() == crate::app::KeyOwner::Layer(ModalLayer::Trash);
    if owned_for_keys {
        app.replay_keys_for(ModalLayer::Trash, ui.ctx());
    }
    let prev = app.trash_hits.clone();
    // 确认态下点到别处（另一条、普通 Binder 行、编辑器、工具栏）→ 立即作废这次确认；不拦截这次指针。
    if let Some(confirm) = app.trash_confirm.clone() {
        let (pressed, pos) = ui.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos()));
        if pressed {
            if let Some(pos) = pos {
                let inside = match &confirm {
                    TrashConfirm::Purge(id) => prev
                        .purge_of(id)
                        .map(|r| r.contains(pos))
                        .unwrap_or(false)
                        || prev.cancel_of(id).map(|r| r.contains(pos)).unwrap_or(false),
                    TrashConfirm::Empty => prev.empty_confirm.contains(pos) || prev.empty_cancel.contains(pos),
                };
                if !inside {
                    app.trash_confirm = None;
                    app.sidebar.trash_keyboard_focus = false;
                }
            }
        }
    }
    let mut hits = TrashHits::default();
    let mut focus_ids: Vec<Id> = Vec::new();
    let mut activated: Vec<TrashAct> = Vec::new();
    let origin = Pos2::new(area.left(), top_y);
    let section = Rect::from_min_size(origin, Vec2::new(area.width(), plan.height));
    hits.panel = section;
    let zh = app.lang == Lang::Zh;
    let p = ui.painter_at(area);
    let expanded = plan.expanded;
    let selected = app.sidebar.selected.as_deref() == Some(TRASH_KEY);
    let sidebar_bg = theme::sidebar();

    // ---------------- 文件夹节点行 ----------------
    let node_rect = Rect::from_min_size(origin, Vec2::new(area.width(), NODE_H));
    hits.node = node_rect;
    let node_id = act_id(&TrashAct::ToggleNode);
    focus_ids.push(node_id);
    let count_part = match (&app.trash_entries, &app.trash_error) {
        (Some(list), _) => format!("，{}", count_text(list.len(), zh)),
        (None, Some(_)) => if zh { "，读取失败".to_string() } else { ", could not read".to_string() },
        _ => String::new(),
    };
    let open_part = if expanded {
        if zh { "已展开" } else { "expanded" }
    } else if zh {
        "已折叠"
    } else {
        "collapsed"
    };
    let node_name = format!("{}{count_part}，{open_part}", title_text(zh));
    let node_hint = if zh {
        "工程目录的最后一个文件夹；点它展开或收起回收站"
    } else {
        "The last folder in the project binder; click to open or close Trash"
    };
    let resp = a11y::interact_with(ui, node_rect, node_id, Sense::click(), Role::Button, node_name, |b| {
        b.set_expanded(expanded);
        b.set_description(node_hint);
    });
    let st = kit::state_of(&resp, selected);
    let fill = kit::tint(sidebar_bg, st);
    let inner = node_rect.shrink2(Vec2::new(4.0, 1.0));
    p.rect_filled(inner, egui::Rounding::same(theme::RADIUS_SMALL), fill);
    if selected {
        kit::selected_bar(&p, inner);
    }
    if resp.has_focus() {
        kit::focus_bar(&p, inner);
    }
    let cy = node_rect.center().y;
    let fg_main = if selected { theme::ink() } else { theme::ink_dim() };
    let chev_color = if selected || resp.hovered() || resp.has_focus() { theme::ink() } else { theme::ink_faint() };
    crate::sidebar::view::chevron(&p, Pos2::new(node_rect.left() + 18.0, cy), expanded, chev_color);
    // 小文件夹图标（实心色块，不用描边；选中/热态提墨）
    let icon_col = if selected || resp.hovered() || resp.has_focus() { theme::ink() } else { theme::ink_dim() };
    let icx = node_rect.left() + 38.0;
    p.rect_filled(Rect::from_min_size(Pos2::new(icx - 7.0, cy - 6.0), Vec2::new(7.0, 4.5)), egui::Rounding::same(1.5), icon_col);
    p.rect_filled(Rect::from_min_size(Pos2::new(icx - 7.0, cy - 3.5), Vec2::new(14.0, 9.5)), egui::Rounding::same(2.0), icon_col);
    let title_x = node_rect.left() + 53.0;
    let badge_w = 26.0;
    let title_max = (node_rect.right() - EDGE_R - badge_w - title_x).max(30.0);
    let title_g = ellipsis(&p, title_text(zh), prop(13.5), fg_main, title_max);
    let th = title_g.size().y;
    p.galley(Pos2::new(title_x, cy - th * 0.5), title_g, fg_main);
    match (&app.trash_entries, &app.trash_error) {
        (Some(list), _) if !list.is_empty() => {
            p.text(Pos2::new(node_rect.right() - EDGE_R, cy), Align2::RIGHT_CENTER, format!("{}", list.len()), prop(10.5), theme::ink_dim());
        }
        (None, Some(_)) => {
            p.text(Pos2::new(node_rect.right() - EDGE_R, cy), Align2::RIGHT_CENTER, "!", prop(11.0), theme::danger());
        }
        _ => {}
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if kit::activated(ui, &resp) {
        activated.push(TrashAct::ToggleNode);
    }

    // ---------------- 展开内容 ----------------
    if expanded {
        for n in &plan.notices {
            let r = n.rect.translate(origin.to_vec2());
            let (bg, fg) = kit::notice_colors(n.tone);
            p.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), bg);
            p.galley(Pos2::new(r.left() + NOTICE_PAD_X, r.top() + NOTICE_PAD_Y), n.galley.clone(), fg);
        }
        if let Some((text, pos)) = &plan.caption {
            let g = p.layout_no_wrap(text.clone(), prop(10.5), theme::ink_faint());
            p.galley(origin + pos.to_vec2(), g, theme::ink_faint());
        }
        if let Some(retry) = &plan.retry {
            for ab in &retry.buttons {
                focus_ids.push(act_id(&ab.act));
                if draw_action_button(ui, &p, ab, origin) {
                    activated.push(ab.act.clone());
                }
            }
        }
        if let Some(empty) = &plan.empty {
            let r = empty.rect.translate(origin.to_vec2());
            p.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
            let tx = r.left() + 8.0;
            let ty = r.top() + 8.0;
            p.galley(Pos2::new(tx, ty), empty.title.clone(), theme::ink_dim());
            p.galley(Pos2::new(tx, ty + empty.title.size().y + 3.0), empty.hint.clone(), theme::ink_faint());
        }
        for ep in &plan.entries {
            let card = ep.rect.translate(origin.to_vec2());
            p.rect_filled(card, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface());
            let ix = card.left() + CARD_PAD_X;
            let iy = card.top() + CARD_PAD_T;
            p.galley(Pos2::new(ix, iy), ep.title.clone(), theme::ink());
            let sy = iy + (TITLE_H - ep.size.size().y) * 0.5;
            p.galley(Pos2::new(card.right() - CARD_PAD_X - ep.size.size().x, sy), ep.size.clone(), theme::ink_dim());
            let py = iy + TITLE_H;
            p.galley(Pos2::new(ix, py + (PATH_H - ep.path.size().y) * 0.5), ep.path.clone(), theme::ink_dim());
            let ty2 = py + PATH_H;
            p.galley(Pos2::new(ix, ty2 + (TIME_H - ep.time.size().y) * 0.5), ep.time.clone(), theme::ink_faint());
            if let Some((g, r)) = &ep.note {
                let nr = r.translate(origin.to_vec2());
                p.rect_filled(nr, egui::Rounding::same(theme::RADIUS_SMALL), theme::alert_wash());
                p.galley(Pos2::new(nr.left() + 6.0, nr.top() + 5.0), g.clone(), theme::alert());
            }
            hits.entries.push((ep.id.clone(), card));
            let _ = a11y::interact_with(
                ui,
                card,
                Id::new(("f43_trash_entry", ep.id.as_str())),
                Sense::hover(),
                Role::ListItem,
                ep.a11y.as_str(),
                |_| {},
            );
            for ab in &ep.actions.buttons {
                focus_ids.push(act_id(&ab.act));
                if draw_action_button(ui, &p, ab, origin) {
                    activated.push(ab.act.clone());
                }
            }
        }
        if let Some(footer) = &plan.footer {
            for ab in &footer.buttons {
                focus_ids.push(act_id(&ab.act));
                if draw_action_button(ui, &p, ab, origin) {
                    activated.push(ab.act.clone());
                }
            }
        }
    }

    // ---------------- 结算动作（沿用 App 层原方法；成功回执/错误由它们写状态） ----------------
    for act in activated {
        match act {
            TrashAct::ToggleNode => {
                app.sidebar.selected = Some(TRASH_KEY.to_string());
                app.trash_toggle();
                surrender_if_trash_focus(ui.ctx(), &[node_id]);
            }
            TrashAct::Restore { id, as_new } => {
                app.trash_restore_entry(&id, as_new);
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
            TrashAct::AskPurge(id) => {
                app.trash_notice = None;
                app.trash_confirm = Some(TrashConfirm::Purge(id.clone()));
                ui.ctx().memory_mut(|m| m.request_focus(act_id(&TrashAct::ConfirmPurge(id))));
            }
            TrashAct::ConfirmPurge(id) => {
                app.trash_purge_entry(&id);
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
            TrashAct::CancelPurge => {
                app.trash_confirm = None;
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
            TrashAct::Retry => {
                app.trash_error = None;
                app.trash_notice = None;
                app.trash_reload();
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
            TrashAct::AskEmpty => {
                app.trash_notice = None;
                app.trash_confirm = Some(TrashConfirm::Empty);
                ui.ctx().memory_mut(|m| m.request_focus(act_id(&TrashAct::AskEmpty)));
            }
            TrashAct::ConfirmEmpty => {
                app.trash_empty_all();
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
            TrashAct::CancelEmpty => {
                app.trash_confirm = None;
                surrender_if_trash_focus(ui.ctx(), &focus_ids);
            }
        }
    }
    // 从计划回填 hits 的按钮矩形：按动作类型分桶。
    fn record_hit(hits: &mut TrashHits, ab: &ActionButton, origin: Pos2) {
        let r = ab.rect.translate(origin.to_vec2());
        match &ab.act {
            TrashAct::Restore { id, as_new } => {
                if *as_new {
                    hits.restore_rename.push((id.clone(), r));
                } else {
                    hits.restore.push((id.clone(), r));
                }
            }
            TrashAct::AskPurge(id) | TrashAct::ConfirmPurge(id) => hits.purge.push((id.clone(), r)),
            TrashAct::CancelPurge => hits.cancel.push((String::new(), r)),
            TrashAct::Retry => hits.retry = r,
            TrashAct::AskEmpty => hits.empty = r,
            TrashAct::ConfirmEmpty => hits.empty_confirm = r,
            TrashAct::CancelEmpty => hits.empty_cancel = r,
            _ => {}
        }
    }
    for ep in &plan.entries {
        for ab in &ep.actions.buttons {
            record_hit(&mut hits, ab, origin);
        }
    }
    // 确认态的取消按条目 id 归档（与旧 TrashHits::cancel_of 对齐）。
    if let Some(TrashConfirm::Purge(id)) = &app.trash_confirm {
        if let Some(ep) = plan.entries.iter().find(|e| &e.id == id) {
            if let Some(ab) = ep.actions.buttons.iter().find(|b| matches!(b.act, TrashAct::CancelPurge)) {
                hits.cancel = vec![(id.clone(), ab.rect.translate(origin.to_vec2()))];
            }
        }
    }
    if let Some(retry) = &plan.retry {
        for ab in &retry.buttons {
            record_hit(&mut hits, ab, origin);
        }
    }
    if let Some(footer) = &plan.footer {
        for ab in &footer.buttons {
            record_hit(&mut hits, ab, origin);
        }
    }
    // 点到这段家具以外（正文、普通 Binder 行、标题/底栏）：立刻把键盘焦点从回收站控件交还，
    // 不等下一帧——否则同一帧的编辑器点击刚拿到焦点、我们却还拿着旧焦点，会多扣一帧键。
    let pressed_outside = ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.interact_pos().map(|p| !section.contains(p)).unwrap_or(false)
    });
    if pressed_outside {
        surrender_if_trash_focus(ui.ctx(), &focus_ids);
    }
    // 键盘归属：只有焦点真的落在这段家具的控件上，下一帧才由 Trash 层暂收键盘（供 Enter/Space）。
    let focused = ui.memory(|m| m.focused());
    app.sidebar.trash_keyboard_focus = focused.map(|f| focus_ids.contains(&f)).unwrap_or(false);
    app.trash_hits = hits;
    // 本层若在本帧开始时拥有键盘（焦点在控件上/确认态），绘制完把余下键盘事件收走，绝不漏进同一帧的正文。
    if owned_for_keys {
        ui.ctx().input_mut(|i| {
            i.events.retain(|ev| !is_keyboard_event(ev));
        });
    }
}
// ============================================================ App 层动作（面板按钮 / 右键菜单 / 无头用例共用）

fn rel_abs(root: &std::path::Path, rel: &str) -> std::path::PathBuf {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

impl OrditexApp {
    /// 调出回收站（视图菜单 / 命令面板 / 用例的兼容入口）：切回工作室态左栏、确保工程 Binder 模式，
    /// 展开 Binder 末尾的回收站文件夹节点、选中它并滚动到可视区；条目下一帧从磁盘重读。
    /// 没有工程时左栏不显示这个节点：给一句下文的错误 Toast（不假装回收站是空的、也不弹居中面板）。
    /// L1 家具：这里**不**请求键盘焦点、不进 Esc 层栈；编辑器键盘仍归正文。
    pub fn open_trash(&mut self) {
        let zh = self.lang == Lang::Zh;
        if self.project.is_none() {
            let (main, hint) = no_project_copy(zh);
            let msg = if zh { format!("{main}：{hint}") } else { format!("{main}. {hint}") };
            self.trash_open = false;
            self.trash_confirm = None;
            self.trash_error = None;
            self.trash_conflict = None;
            self.trash_notice = None;
            self.trash_hits = TrashHits::default();
            self.sidebar.trash_reveal = false;
            self.sidebar.trash_keyboard_focus = false;
            self.last_error = Some(msg.clone());
            self.toasts.push(Toast::error(msg, self.ui_now));
            return;
        }
        self.sidebar_open = true;
        self.sidebar.mode = Some(crate::sidebar::Mode::Binder);
        self.sidebar.selected = Some(TRASH_KEY.to_string());
        self.sidebar.trash_reveal = true;
        self.trash_open = true;
        self.trash_entries = None;
        self.trash_confirm = None;
        self.trash_error = None;
        self.trash_conflict = None;
        self.trash_notice = None;
    }

    /// 收起左栏回收站节点（点节点收起 / 兼容旧 close_trash）：没确认的永久删除、页内错误与回执一并作废。
    pub fn close_trash(&mut self) {
        self.trash_open = false;
        self.trash_confirm = None;
        self.trash_error = None;
        self.trash_conflict = None;
        self.trash_notice = None;
        self.sidebar.trash_keyboard_focus = false;
        self.sidebar.trash_reveal = false;
        if self.sidebar.selected.as_deref() == Some(TRASH_KEY) {
            self.sidebar.selected = None;
        }
    }

    /// 点文件夹节点：折叠 ↔ 展开（展开走 open_trash 的完整调出语义）。
    pub fn trash_toggle(&mut self) {
        if self.trash_open {
            self.close_trash();
        } else {
            self.open_trash();
        }
    }

    /// 从磁盘重读回收站列表（展开节点、重试、每次恢复/永久删除/清空之后）。
    /// 读失败时保留 `None` 并在节点里给出原因与「重试」，不假装回收站是空的。
    pub fn trash_reload(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.trash_entries = None;
            return;
        };
        match TrashStore::new(&root).list() {
            Ok(list) => {
                self.trash_entries = Some(list);
                self.trash_error = None;
            }
            Err(e) => {
                self.trash_entries = None;
                self.trash_notice = None;
                let msg = if zh {
                    format!("没有读出回收站：{}", error_reason(&e, true))
                } else {
                    format!("Couldn't read the trash: {}.", error_reason(&e, false))
                };
                self.last_error = Some(msg.clone());
                self.trash_error = Some(msg);
            }
        }
    }

    /// 失败：错误既进节点里的红字（`trash_error`，不自动消失），也进全局错误提示（`last_error` → 红色 toast）；
    /// 上一条成功回执作废，键盘焦点还给编辑器。
    fn trash_fail(&mut self, msg: String) {
        self.last_error = Some(msg.clone());
        self.trash_error = Some(msg);
        self.trash_notice = None;
        self.sidebar.trash_keyboard_focus = false;
    }

    /// 在侧栏里选中并展开到某个工程相对路径（仅工程 / Binder 模式）。
    fn reveal_sidebar_rel(&mut self, rel: &str) {
        if self.sidebar.mode() != crate::sidebar::Mode::Binder {
            return;
        }
        let mut prefix = rel.to_string();
        while let Some((parent, _)) = prefix.rsplit_once('/') {
            self.sidebar.expanded.insert(parent.to_string());
            prefix = parent.to_string();
        }
        self.sidebar.selected = Some(rel.to_string());
        self.sidebar.invalidate();
    }

    /// 恢复一条回收站记录。
    ///
    /// - `as_new_name = false`：回到原相对路径；目标已存在 → 不覆盖，返回 false，记下冲突条目，
    ///   面板据此把「恢复」换成「换个名字恢复」。
    /// - `as_new_name = true`：由存储层取不冲突的新名字（`第一章-2.md`）。
    /// - 原路径上若有**未保存**的标签，直接拒绝（不让磁盘内容盖住标签里的改动）；干净的旧标签
    ///   会关掉，恢复后侧栏选中该文件，点一下就是磁盘上的新内容。
    /// - 成功后：保存 manifest → 重扫 → 刷新侧栏 / 回收站缓存 → 底部信息提示。
    pub fn trash_restore_entry(&mut self, id: &str, as_new_name: bool) -> bool {
        let zh = self.lang == Lang::Zh;
        self.trash_confirm = None;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            let msg = if zh {
                "回收站只在工程里可用：先打开一个工程".to_string()
            } else {
                "Trash is only available in a project. Open a project first.".to_string()
            };
            self.trash_fail(msg);
            return false;
        };
        let store = TrashStore::new(&root);
        let entry = match store.get(id) {
            Ok(Some(e)) => e,
            Ok(None) => {
                let msg = if zh {
                    format!("回收站里已经没有这一条：{id}。关掉面板重新打开可以看到最新的列表。")
                } else {
                    "That entry is no longer in the trash. Close and reopen the trash to see what is left.".to_string()
                };
                self.trash_fail(msg);
                return false;
            }
            Err(e) => {
                let msg = if zh {
                    format!("没有恢复：{}", error_reason(&e, true))
                } else {
                    format!("Couldn't restore it: {}.", error_reason(&e, false))
                };
                self.trash_fail(msg);
                return false;
            }
        };
        // 面板对 Damaged / Pending 不画「恢复」；直接调到这里也拒绝，不把存储层的半成品语义漏给用户
        if !can_restore(&entry) {
            let note = state_note(&entry, zh).unwrap_or_default();
            let msg = if zh {
                format!("「{}」不能恢复：{note}", entry.title)
            } else {
                format!("\"{}\" can't be restored. {note}", entry.title)
            };
            self.trash_fail(msg);
            return false;
        }
        let dest_abs = rel_abs(&root, &entry.original_path);
        if !as_new_name {
            if let Some(d) = self.docs.iter().find(|d| d.dirty && d.path.as_deref() == Some(dest_abs.as_path())) {
                let name = if d.title.is_empty() { entry.title.clone() } else { d.title.clone() };
                let msg = if zh {
                    format!("没有恢复「{name}」：这个文件还有一个没保存的标签。先保存或关掉它，再恢复。")
                } else {
                    format!("Couldn't restore \"{name}\": it is open in a tab with unsaved changes. Save or close that tab, then try again.")
                };
                self.trash_fail(msg);
                return false;
            }
        }
        let res = self.project.as_mut().expect("project").restore_trashed(id, &RestoreOptions { as_new_name });
        match res {
            Ok(report) => {
                self.last_error = None;
                self.trash_error = None;
                self.trash_conflict = None;
                let save_err = self.project.as_mut().expect("project").save_if_dirty().err();
                crate::sidebar::actions::rescan_project(self);
                // 原位置上若还挂着一个干净的旧标签（指向刚被写回的文件），关掉它；用户点侧栏打开就是新内容
                let dest = rel_abs(&root, &report.path);
                let before = self.docs.len();
                self.docs.retain(|d| !(d.path.as_deref() == Some(dest.as_path()) && !d.dirty));
                if self.docs.len() != before {
                    if self.docs.is_empty() {
                        self.docs.push(Document::untitled(self.lang));
                    }
                    self.active = self.active.min(self.docs.len().saturating_sub(1));
                }
                if let Some(e) = save_err {
                    self.last_error = Some(if zh {
                        format!("文件已恢复，但工程清单没写进磁盘：{}", e.message)
                    } else {
                        format!("The file was restored, but the project manifest couldn't be saved: {}", error_reason(&e, false))
                    });
                }
                self.trash_entries = None;
                self.sidebar.invalidate();
                self.reveal_sidebar_rel(&report.path);
                let msg = if !report.applied {
                    if zh {
                        format!("原件还在原位置：{}", report.path)
                    } else {
                        format!("The original was never moved: {}", report.path)
                    }
                } else if report.renamed {
                    if zh {
                        format!("已换名恢复到 {}", report.path)
                    } else {
                        format!("Restored as {}", report.path)
                    }
                } else if zh {
                    format!("已恢复到 {}", report.path)
                } else {
                    format!("Restored to {}", report.path)
                };
                self.trash_notice = Some(msg.clone());
                self.sidebar.trash_keyboard_focus = false;
                self.toasts.push(Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = if e.code == ErrCode::Conflict {
                    self.trash_conflict = Some(id.to_string());
                    if zh {
                        format!(
                            "「{}」没有恢复到原位置：{} 已有一个文件，没有覆盖。点「换个名字恢复」可以保留两边。",
                            entry.title, entry.original_path
                        )
                    } else {
                        format!(
                            "\"{}\" wasn't restored: something already exists at {}. Nothing was overwritten. Choose \"Restore with a new name\" to keep both.",
                            entry.title, entry.original_path
                        )
                    }
                } else {
                    self.trash_conflict = None;
                    if zh {
                        format!("没有恢复「{}」：{}", entry.title, error_reason(&e, true))
                    } else {
                        format!("Couldn't restore \"{}\": {}.", entry.title, error_reason(&e, false))
                    }
                };
                self.trash_fail(msg);
                false
            }
        }
    }

    /// 永久删除回收站里的一条（只删回收站条目目录，不碰工程里任何文件）。
    /// 面板在调用前已经做过两段式确认；这里直接 `confirmed = true`。
    pub fn trash_purge_entry(&mut self, id: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        self.trash_confirm = None;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            let msg = if zh {
                "回收站只在工程里可用：先打开一个工程".to_string()
            } else {
                "Trash is only available in a project. Open a project first.".to_string()
            };
            self.trash_fail(msg);
            return false;
        };
        match TrashStore::new(&root).purge(id, true) {
            Ok(entry) => {
                self.trash_entries = None;
                self.trash_error = None;
                self.last_error = None;
                if self.trash_conflict.as_deref() == Some(id) {
                    self.trash_conflict = None;
                }
                let title = if entry.title.trim().is_empty() { entry.id.clone() } else { entry.title.clone() };
                let msg = if zh {
                    format!("已永久删除「{title}」")
                } else {
                    format!("Deleted permanently: {title}")
                };
                self.trash_notice = Some(msg.clone());
                self.sidebar.trash_keyboard_focus = false;
                self.toasts.push(Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = if zh {
                    format!("没有永久删除：{}", error_reason(&e, true))
                } else {
                    format!("Couldn't delete it permanently: {}.", error_reason(&e, false))
                };
                self.trash_fail(msg);
                false
            }
        }
    }

    /// 清空回收站（面板底栏两段式确认之后调用）。空回收站也返回成功、不报错。
    pub fn trash_empty_all(&mut self) -> bool {
        let zh = self.lang == Lang::Zh;
        self.trash_confirm = None;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            let msg = if zh {
                "回收站只在工程里可用：先打开一个工程".to_string()
            } else {
                "Trash is only available in a project. Open a project first.".to_string()
            };
            self.trash_fail(msg);
            return false;
        };
        match TrashStore::new(&root).empty(true) {
            Ok(report) => {
                self.trash_entries = None;
                self.trash_error = None;
                self.trash_conflict = None;
                self.last_error = None;
                let msg = if zh {
                    if report.removed == 0 {
                        "回收站已清空".to_string()
                    } else {
                        format!("回收站已清空（{} 条）", report.removed)
                    }
                } else if report.removed == 0 {
                    "Trash emptied".to_string()
                } else if report.removed == 1 {
                    "Trash emptied (1 item)".to_string()
                } else {
                    format!("Trash emptied ({} items)", report.removed)
                };
                self.trash_notice = Some(msg.clone());
                self.sidebar.trash_keyboard_focus = false;
                self.toasts.push(Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = if zh {
                    format!("没有清空回收站：{}", error_reason(&e, true))
                } else {
                    format!("Couldn't empty the trash: {}.", error_reason(&e, false))
                };
                self.trash_fail(msg);
                false
            }
        }
    }

    /// 把归档区里的一份文档还原回原相对位置（右键「还原到原位置」）。
    ///
    /// 成功后文件回到原路径、manifest 去掉 archived 并放回原父节点下的原位置，归档区里空掉的
    /// 目录由存储层收掉；打开的标签跟着从归档路径挪回原路径。目标已存在时存储层拒绝覆盖，
    /// 这里把原因写进 `last_error`（冲突时说明原位置被什么占着、下一步怎么做）。
    pub fn restore_archived_row(&mut self, archived_rel: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some((root, title)) = self.project.as_ref().map(|p| {
            let title = p
                .node(archived_rel)
                .map(|n| n.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| archived_rel.rsplit('/').next().unwrap_or(archived_rel).to_string());
            (p.root().to_path_buf(), title)
        }) else {
            let msg = if zh { "先打开一个工程".to_string() } else { "No project open. Open a project first.".to_string() };
            self.last_error = Some(msg);
            return false;
        };
        let archived_abs = rel_abs(&root, archived_rel);
        // 未保存的标签挡在还原之前：还原要把文件写回原路径，不能盖掉标签里还没保存的内容
        if let Some(origin) = self.project.as_ref().and_then(|p| p.archive_origin(archived_rel)) {
            let dest_abs = rel_abs(&root, &origin);
            if let Some(d) = self.docs.iter().find(|d| d.dirty && d.path.as_deref() == Some(dest_abs.as_path())) {
                let name = if d.title.is_empty() { title.clone() } else { d.title.clone() };
                let msg = if zh {
                    format!("没有还原「{name}」：原位置 {origin} 还有一个没保存的标签。先保存或关掉那个标签，再还原。")
                } else {
                    format!("Couldn't restore \"{name}\": there is an unsaved tab at {origin}. Save or close that tab, then try again.")
                };
                self.last_error = Some(msg);
                return false;
            }
        }
        let res = self.project.as_mut().expect("project").restore_archived(archived_rel);
        match res {
            Ok(rest) => {
                self.last_error = None;
                let save_err = self.project.as_mut().expect("project").save_if_dirty().err();
                let restored_abs = rel_abs(&root, &rest.path);
                if archived_abs != restored_abs {
                    crate::sidebar::actions::retarget_open_docs(self, &archived_abs, &restored_abs);
                }
                crate::sidebar::actions::rescan_project(self);
                if let Some(e) = save_err {
                    self.last_error = Some(if zh {
                        format!("文件已还原，但工程清单没写进磁盘：{}", e.message)
                    } else {
                        format!("The file was restored, but the project manifest couldn't be saved: {}", error_reason(&e, false))
                    });
                }
                self.sidebar.invalidate();
                self.reveal_sidebar_rel(&rest.path);
                let msg = if zh {
                    format!("已还原到 {}", rest.path)
                } else {
                    format!("Restored to {}", rest.path)
                };
                self.toasts.push(Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = if e.code == ErrCode::Conflict {
                    let origin = self
                        .project
                        .as_ref()
                        .and_then(|p| p.archive_origin(archived_rel))
                        .unwrap_or_else(|| archived_rel.to_string());
                    if zh {
                        format!("没有还原「{title}」：原位置 {origin} 已有文件，没有覆盖。先把它移走或改名，再点「还原到原位置」。")
                    } else {
                        format!("Couldn't restore \"{title}\": something already exists at {origin}. Nothing was overwritten. Move or rename that file, then click \"Restore to original location\" again.")
                    }
                } else if zh {
                    format!("没有还原「{title}」：{}", error_reason(&e, true))
                } else {
                    format!("Couldn't restore \"{title}\": {}.", error_reason(&e, false))
                };
                self.last_error = Some(msg);
                false
            }
        }
    }
}