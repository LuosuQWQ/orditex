//! 回收站浮层（F-24）：删掉的稿子先落到这里，可以恢复、换名恢复、永久删除或清空。
//!
//! 版式立意（frontend-design skill + docs/42）：lumen 是给中文写作者的安静稿纸，回收站
//! 就做成一张**退稿登记簿**——每条左边是窄窄的日期栏（删除时间在上、大小在下），
//! 一条铅笔似的竖线把它和正文分开；右边是标题与原位置，细线分行，不给每条套卡片。
//! 全篇只留这一个花样，其余全用 theme 的纸 / 墨 / 莫兰迪令牌；等到要永久删除时，
//! 被问的那一行像被铅笔按住一样换成悬停底色，按钮自己变成问句，再点一次才动手。
//!
//! 状态都挂在 `LumenApp` 上（`trash_open` / `trash_entries` / `trash_confirm` /
//! `trash_error` / `trash_conflict` / `trash_hits`），无头用例可以直接驱动按钮；
//! 这里只负责画，以及把点到的动作交回 App 层方法（`trash_restore_entry` 等）。

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Rect, Sense, Vec2};
use lumen_core::ErrCode;
use lumen_store::{RestoreOptions, TrashEntry, TrashState, TrashStore};

use crate::app::{Document, LumenApp};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;
use crate::ui::kit;
use crate::ui::toast::Toast;

/// 面板宽（pt）：够放下一行「日期栏 + 标题 + 两个动作」，又不至于变成表格。
pub const PANEL_W: f32 = 680.0;
const PAD: f32 = 16.0;
const ROW_PAD_X: f32 = 8.0;
const ROW_PAD_V: f32 = 11.0;
/// 日期栏宽：`YYYY-MM-DD HH:MM` 在 11.5pt 下完整放下，行行对齐。
const DATE_COL_W: f32 = 118.0;
const RULE_GAP_L: f32 = 10.0;
const RULE_GAP_R: f32 = 14.0;
const ACTION_GAP: f32 = 12.0;
const BTN_H: f32 = 24.0;
const BTN_GAP: f32 = 4.0;
const LINE_GAP: f32 = 3.0;
const BLOCK_GAP: f32 = 5.0;
const SCROLL_RESERVE: f32 = 12.0;
const LIST_ID: &str = "f24_trash_list";
const PANEL_ID: &str = "f24_trash_panel";
const SCRIM_ID: &str = "f24_trash_scrim";
/// 删除时间是 UTC（`lumen_store::clock` 只认 UTC）。和版本历史同一约定：按 UTC+8 近似
/// 本地时间显示到分钟，国内用户看到的钟点是对的，不引时区库。
const LOCAL_OFFSET_SECS: i64 = 8 * 3600;

/// 两段式确认：面板里正在等第二次点击的动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashConfirm {
    /// 永久删除某一条：第一次点「永久删除」只把按钮换成「确认永久删除？」，再点才动手。
    Purge(String),
    /// 清空整个回收站。
    Empty,
}

/// 面板这一帧的按钮热区（用例 / 截图脚本按它点）。
#[derive(Clone, Debug)]
pub struct TrashHits {
    pub panel: Rect,
    pub close: Rect,
    /// 「恢复」
    pub restore: Vec<(String, Rect)>,
    /// 「换个名字恢复」（只在撞名失败后出现）
    pub restore_rename: Vec<(String, Rect)>,
    /// 「永久删除」；确认态下这里是「确认永久删除？」的矩形
    pub purge: Vec<(String, Rect)>,
    /// 行内确认的「取消」
    pub cancel: Vec<(String, Rect)>,
    /// 底栏「清空回收站」
    pub empty: Rect,
    /// 清空确认态的「确认清空回收站？」
    pub empty_confirm: Rect,
    /// 清空确认态的「取消」
    pub empty_cancel: Rect,
    /// 读取失败时的「重试」
    pub retry: Rect,
}

impl Default for TrashHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: Rect::NOTHING,
            restore: Vec::new(),
            restore_rename: Vec::new(),
            purge: Vec::new(),
            cancel: Vec::new(),
            empty: Rect::NOTHING,
            empty_confirm: Rect::NOTHING,
            empty_cancel: Rect::NOTHING,
            retry: Rect::NOTHING,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BtnKind {
    Restore,
    RestoreRenamed,
    Delete,
    ConfirmDelete,
    Cancel,
}

impl BtnKind {
    fn tag(self) -> &'static str {
        match self {
            BtnKind::Restore => "restore",
            BtnKind::RestoreRenamed => "restore_rename",
            BtnKind::Delete => "purge",
            BtnKind::ConfirmDelete => "confirm_purge",
            BtnKind::Cancel => "cancel",
        }
    }
    /// 按钮名 = 动作名 = 结果 toast 里的那个词（「恢复」→「已恢复到 …」）。
    fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (BtnKind::Restore, true) => "恢复",
            (BtnKind::Restore, false) => "Restore",
            (BtnKind::RestoreRenamed, true) => "换个名字恢复",
            (BtnKind::RestoreRenamed, false) => "Restore with a new name",
            (BtnKind::Delete, true) => "永久删除",
            (BtnKind::Delete, false) => "Delete permanently",
            (BtnKind::ConfirmDelete, true) => "确认永久删除？",
            (BtnKind::ConfirmDelete, false) => "Delete permanently?",
            (BtnKind::Cancel, true) => "取消",
            (BtnKind::Cancel, false) => "Cancel",
        }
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
    if let Some(t) = lumen_store::clock::parse_rfc3339(ts) {
        let secs = lumen_store::clock::unix_secs(t) + LOCAL_OFFSET_SECS;
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        let (y, m, d) = lumen_store::clock::civil_from_days(days);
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
            "Can't restore this entry: its record is damaged or missing. You can move the file out of .lumen/trash by hand, or delete the entry permanently."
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
pub fn error_reason(e: &lumen_core::LumenError, zh: bool) -> String {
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
                "lumen couldn't complete the operation".to_string()
            }
        }
        _ => "lumen couldn't complete the operation".to_string(),
    }
}

// ============================================================ 画：浮层

#[derive(Clone, Debug)]
enum PanelAct {
    Close,
    Restore { id: String, as_new: bool },
    AskPurge(String),
    Purge(String),
    Cancel,
    AskEmpty,
    Empty,
    Retry,
}

/// 按钮的克制配色：平时只是墨字；悬停才出现手形光标和一条莫兰迪下横线（和确认卡片同一手法）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// 主操作（恢复）
    Primary,
    /// 次要 / 取消
    Quiet,
    /// 破坏性操作：平时低调，悬停变 danger 色
    Danger,
    /// 已经进入确认态：danger 字 + 常驻 danger 下横线（不只靠颜色表意）
    DangerArmed,
}

fn btn_font() -> egui::FontId {
    egui::FontId::new(12.5, egui::FontFamily::Proportional)
}

/// 文字按钮：自绘（不用系统按钮底框），有 hover / pressed 态、手形光标、a11y 名字。
fn text_button(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    font: &egui::FontId,
    tone: Tone,
    armed: bool,
    id: egui::Id,
    a11y_name: &str,
) -> bool {
    let resp = a11y::interact(ui, rect, id, Sense::click(), Role::Button, a11y_name);
    // 普通语气（恢复 / 取消 / 重试）→ kit Ghost：静止 ink_dim、hover 中性墨 7% + ink、pressed 13%、
    // focus accent_wash + 2pt accent 左缘条、手型只给可用控件。
    if matches!(tone, Tone::Primary | Tone::Quiet) {
        // 用同一个已分配的 rect / id 重新登记成 kit 按钮会撞 id；这里直接沿用 kit 的纯色/状态函数画在原生 Response 上，
        // 保留原 a11y 节点与命中区（旧登记簿里所有按钮共用一个命中尺寸算法，不改几何）。
        let state = kit::state_of(&resp, false);
        let p = ui.painter();
        let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
        match state {
            kit::State::Hover | kit::State::Pressed => {
                p.rect_filled(rect, rounding, kit::tint(theme::surface(), state));
            }
            kit::State::Focus => {
                p.rect_filled(rect, rounding, theme::accent_wash());
                kit::focus_bar(p, rect);
            }
            _ => {}
        }
        let color = match state {
            kit::State::Rest => theme::ink_dim(),
            _ => theme::ink(),
        };
        let galley = p.layout_no_wrap(label.to_string(), font.clone(), color);
        let pos = egui::pos2(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
        p.galley(pos, galley, color);
        if state != kit::State::Rest {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        return kit::activated(ui, &resp);
    }
    // 危险语气（永久删除 / 删除确认 / 清空回收站）保持「朱批下划线」这一登记簿特有的警示声部：
    // 颜色只准用 alert，hover 变朱并加一条 alert 短横，armed 时短横常驻加粗；focus 用 kit 的 accent_wash + 左条。
    let state = kit::state_of(&resp, false);
    let hot = matches!(state, kit::State::Hover | kit::State::Pressed | kit::State::Focus);
    let color = if hot || armed { theme::danger() } else { theme::ink_dim() };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), color);
    let pos = egui::pos2(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5);
    let p = ui.painter();
    if state == kit::State::Focus {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_wash());
        kit::focus_bar(p, rect);
    } else if state == kit::State::Pressed {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), kit::tint(theme::surface(), state));
    }
    p.galley(pos, galley.clone(), color);
    let line = if armed || hot { Some(theme::danger()) } else { None };
    if let Some(lc) = line {
        let thick = if armed { 2.0 } else { 1.5 };
        let ly = pos.y + galley.size().y + 1.0;
        p.rect_filled(
            Rect::from_min_size(egui::pos2(pos.x, ly), egui::vec2(galley.size().x, thick)),
            egui::Rounding::same(thick * 0.5),
            lc,
        );
    }
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    kit::activated(ui, &resp)
}

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, allocated) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
    let resp = kit::icon_button(
        ui,
        rect,
        allocated.id,
        "×",
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        theme::surface(),
        true,
        name,
    );
    (kit::activated(ui, &resp), rect)
}

/// 就地错误条 → `kit::notice(Tone::Error)`：alert_wash 淡底 + alert 字（哪里不对、怎么改），不自动消失。
fn draw_error(ui: &mut egui::Ui, text: &str, width: f32) {
    kit::notice(ui, width, text, kit::Tone::Error);
}

/// 画回收站面板（仅主窗 overlays 时由 `LumenApp::ui` 调用）。
///
/// - 半透明遮罩盖住整窗并吃掉点击（点击面板外 = 关闭，不会点穿到正文）；
/// - 面板本身是 `surface` 底、圆角、无边框，内部列表超高时滚动；
/// - Esc / × 关闭；销毁类动作两段式确认（状态在 `app.trash_confirm`，用例可断言）。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.trash_open {
        return;
    }
    // docs/44 I1：本帧键盘事件只交给最上层（这里是它）；Esc 与表单键都在这里消费。
    app.replay_keys_for(crate::app::ModalLayer::Trash, ctx);
    let zh = app.lang == Lang::Zh;
    // Esc = 关（和首选项/关于/命令面板一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        app.close_trash();
        return;
    }
    // 打开后的第一帧（或上一次动作成功把缓存清掉之后）才读盘，避免每帧 stat 一遍。
    if app.project.is_some() && app.trash_entries.is_none() && app.trash_error.is_none() {
        app.trash_reload();
    }
    let has_project = app.project.is_some();
    let entries: Option<Vec<TrashEntry>> = if has_project { app.trash_entries.clone() } else { None };
    let error_text: Option<String> = app.trash_error.clone();
    let confirm: Option<TrashConfirm> = app.trash_confirm.clone();
    let conflict: Option<String> = app.trash_conflict.clone();

    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 40.0).max(280.0));
    let top = (screen.height() * 0.08).clamp(12.0, 56.0);
    let max_h = (screen.height() - top - 14.0).max(180.0);
    let inner_w = w - PAD * 2.0;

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

    let mut acts: Vec<PanelAct> = Vec::new();
    let mut hits = TrashHits::default();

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
                    // 读屏器：整张面板是一个有名字的对话框，里面的行 / 按钮各有名字与角色
                    a11y::region(ui, ui.max_rect(), egui::Id::new("f24_trash_dialog"), Role::Dialog, title_text(zh));
                    let start_y = ui.cursor().top();

                    // 标题行：标题 + 右上角 ×
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(title_text(zh)).size(15.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (clicked, rect) = x_button(ui, if zh { "关闭回收站" } else { "Close trash" });
                            hits.close = rect;
                            if clicked {
                                acts.push(PanelAct::Close);
                            }
                        });
                    });

                    if !has_project {
                        let (head, hint) = no_project_copy(zh);
                        ui.add_space(12.0);
                        ui.label(egui::RichText::new(head).size(13.5).color(theme::ink()));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                        ui.add_space(6.0);
                        return;
                    }

                    // 副标题 = 条目数（读出来了才写，读失败不编数字）
                    if let Some(list) = &entries {
                        if !list.is_empty() {
                            ui.add_space(1.0);
                            ui.label(
                                egui::RichText::new(count_text(list.len(), zh))
                                    .size(11.5)
                                    .color(theme::ink_faint()),
                            );
                        }
                    }

                    // 错误就地显示（读取失败 / 恢复撞名 / 删不掉 …）
                    if let Some(err) = &error_text {
                        ui.add_space(8.0);
                        draw_error(ui, err, inner_w);
                    }

                    match &entries {
                        // 读盘失败：原因已经画在上面了，这里只给「重试」
                        None => {
                            if error_text.is_some() {
                                ui.add_space(8.0);
                                let (_, row) = ui.allocate_space(Vec2::new(inner_w, BTN_H));
                                let lbl = if zh { "重试" } else { "Try again" };
                                let font = btn_font();
                                let tw = ui
                                    .painter()
                                    .layout_no_wrap(lbl.to_string(), font.clone(), theme::ink())
                                    .size()
                                    .x;
                                let bw = (tw + 16.0).max(36.0);
                                let brect = Rect::from_min_size(
                                    egui::pos2(row.right() - bw, row.top()),
                                    Vec2::new(bw, BTN_H),
                                );
                                hits.retry = brect;
                                if text_button(ui, brect, lbl, &font, Tone::Primary, false, egui::Id::new(("f24_trash_btn", "retry")), lbl) {
                                    acts.push(PanelAct::Retry);
                                }
                            }
                        }
                        Some(list) if list.is_empty() => {
                            let (head, hint) = empty_copy(zh);
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new(head).size(14.5).color(theme::ink()));
                            ui.add_space(5.0);
                            ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_dim()));
                            ui.add_space(6.0);
                        }
                        Some(list) => {
                            let used = (ui.cursor().top() - start_y).max(0.0);
                            // 给底栏留足：add_space(8) + 按钮 24 + 垂直布局的 item_spacing 余量
                            let footer_h = 8.0 + BTN_H + 8.0;
                            let list_max = (max_h - PAD * 2.0 - used - footer_h).max(96.0);
                            let mut row_act: Option<PanelAct> = None;
                            kit::solid_scroll(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(LIST_ID)
                                // 竖向按内容收缩（只有超过 max_height 才滚动），别把面板撑到满屏
                                .auto_shrink([false, true])
                                .max_height(list_max)
                                .show(ui, |ui| {
                                    let row_w = (ui.available_width() - SCROLL_RESERVE).max(220.0);
                                    ui.set_min_width(row_w);
                                    for e in list.iter() {
                                        let is_confirm = confirm.as_ref() == Some(&TrashConfirm::Purge(e.id.clone()));
                                        let is_conflict = conflict.as_deref() == Some(e.id.as_str());
                                        if let Some(a) = draw_entry(ui, e, row_w, zh, is_confirm, is_conflict, &mut hits) {
                                            row_act = Some(a);
                                        }
                                    }
                                });
                            });
                            if let Some(a) = row_act {
                                acts.push(a);
                            }
                            ui.add_space(8.0);
                            draw_footer(ui, inner_w, zh, confirm.as_ref() == Some(&TrashConfirm::Empty), &mut hits, &mut acts);
                        }
                    }
                });
        });

    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.trash_hits = hits;

    // 点遮罩（面板外）= 关；点在面板里的空白处不算
    let inside_panel = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|q| panel_rect.contains(q))
        .unwrap_or(false);
    let mut close = scrim_clicked && !inside_panel;
    for act in acts {
        match act {
            PanelAct::Close => close = true,
            PanelAct::Restore { id, as_new } => {
                app.trash_restore_entry(&id, as_new);
            }
            PanelAct::AskPurge(id) => {
                // 第一次点「永久删除」：只把这一行的按钮换成问句，磁盘一个字节都不动
                app.trash_confirm = Some(TrashConfirm::Purge(id));
                app.trash_error = None;
            }
            PanelAct::Purge(id) => {
                app.trash_purge_entry(&id);
            }
            PanelAct::Cancel => {
                app.trash_confirm = None;
                app.trash_error = None;
            }
            PanelAct::AskEmpty => {
                app.trash_confirm = Some(TrashConfirm::Empty);
                app.trash_error = None;
            }
            PanelAct::Empty => {
                app.trash_empty_all();
            }
            PanelAct::Retry => {
                app.trash_error = None;
                app.trash_reload();
            }
        }
    }
    if close {
        app.close_trash();
    }
}

// ============================================================ 画：底栏

fn draw_footer(
    ui: &mut egui::Ui,
    inner_w: f32,
    zh: bool,
    confirming_empty: bool,
    hits: &mut TrashHits,
    acts: &mut Vec<PanelAct>,
) {
    let (_, row) = ui.allocate_space(Vec2::new(inner_w, BTN_H));
    let font = btn_font();
    // 底栏只放一件东西：「清空回收站」（自检时把原来的「合计 32 B」摘要删了——
    // 每条的大小已经写在日期栏下面，这个合计不帮人做任何决定，只是装饰）。

    // 右侧动作：[取消] [确认清空回收站？]；平时只有 [清空回收站]。
    // 「确认」永远落在「清空回收站」原来的位置上，手不用挪。
    // kind: 0 = 取消，1 = 确认清空，2 = 清空
    let specs: Vec<(u8, &'static str)> = if confirming_empty {
        vec![(0, cancel_label(zh)), (1, empty_confirm_label(zh))]
    } else {
        vec![(2, empty_label(zh))]
    };
    let ink = theme::ink_dim();
    let widths: Vec<f32> = specs
        .iter()
        .map(|(_, l)| {
            (ui.painter().layout_no_wrap(l.to_string(), font.clone(), ink).size().x + 16.0).max(36.0)
        })
        .collect();
    let mut rects = vec![Rect::NOTHING; specs.len()];
    let mut x = row.right();
    for i in (0..specs.len()).rev() {
        let bw = widths[i];
        rects[i] = Rect::from_min_size(egui::pos2(x - bw, row.top()), Vec2::new(bw, BTN_H));
        x -= bw + BTN_GAP;
    }
    for (i, (kind, label)) in specs.iter().enumerate() {
        let tone = match kind {
            0 => Tone::Quiet,
            1 => Tone::DangerArmed,
            _ => Tone::Danger,
        };
        let id = egui::Id::new(("f24_trash_btn", "footer", *kind));
        if text_button(ui, rects[i], label, &font, tone, *kind == 1, id, label) {
            match kind {
                0 => acts.push(PanelAct::Cancel),
                1 => acts.push(PanelAct::Empty),
                _ => acts.push(PanelAct::AskEmpty),
            }
        }
        match kind {
            0 => hits.empty_cancel = rects[i],
            1 => hits.empty_confirm = rects[i],
            _ => hits.empty = rects[i],
        }
    }
}

// ============================================================ 画：一条登记

/// 画一条回收站记录（登记簿的一行），返回这一帧被点中的动作。
///
/// 版式（宽度够时）：
/// ```text
///   2026-12-15 15:05 │ 第一章                              恢复   永久删除
///   1.2 KB           │ 第一卷/第一章.md
/// ```
/// 左边日期栏 + 竖线是这套界面唯一的「花样」；其余是纸面上的字和细线。
fn draw_entry(
    ui: &mut egui::Ui,
    e: &TrashEntry,
    row_w: f32,
    zh: bool,
    confirm: bool,
    conflict: bool,
    hits: &mut TrashHits,
) -> Option<PanelAct> {
    let ink = theme::ink();
    let title_font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
    let path_font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let note_font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let meta_font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let size_font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let reason_font = egui::FontId::new(11.0, egui::FontFamily::Proportional);
    let btn_font = btn_font();

    let title = if e.title.trim().is_empty() {
        if !e.original_path.is_empty() {
            e.original_path.clone()
        } else {
            e.id.clone()
        }
    } else {
        e.title.clone()
    };
    let path_text = if e.original_path.is_empty() {
        "—".to_string()
    } else {
        e.original_path.clone()
    };
    let date = format_deleted_at(&e.deleted_at);
    let size_txt = format_size(e.bytes);
    let note = state_note(e, zh);
    let reason_txt = e
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| if zh { format!("原因：{r}") } else { format!("Reason: {r}") });
    let restorable = can_restore(e);

    // ---- 动作按钮：先量字宽，算出右侧动作区占多宽；标题/路径只在这个宽度内折行，绝不压到按钮上 ----
    let mut specs: Vec<(BtnKind, &'static str)> = Vec::new();
    if confirm {
        specs.push((BtnKind::Cancel, cancel_label(zh)));
        specs.push((BtnKind::ConfirmDelete, BtnKind::ConfirmDelete.label(zh)));
    } else if restorable {
        if conflict {
            specs.push((BtnKind::RestoreRenamed, BtnKind::RestoreRenamed.label(zh)));
        } else {
            specs.push((BtnKind::Restore, BtnKind::Restore.label(zh)));
        }
        specs.push((BtnKind::Delete, BtnKind::Delete.label(zh)));
    } else {
        specs.push((BtnKind::Delete, BtnKind::Delete.label(zh)));
    }
    let btn_w: Vec<f32> = specs
        .iter()
        .map(|(_, l)| (ui.painter().layout_no_wrap(l.to_string(), btn_font.clone(), ink).size().x + 16.0).max(36.0))
        .collect();
    let total_btn_w: f32 = btn_w.iter().sum::<f32>() + BTN_GAP * (specs.len().saturating_sub(1)) as f32;

    let text_x_rel = ROW_PAD_X + DATE_COL_W + RULE_GAP_L + 1.0 + RULE_GAP_R;
    let content_right_rel = row_w - ROW_PAD_X;
    let text_w = (content_right_rel - total_btn_w - ACTION_GAP - text_x_rel).max(96.0);

    // ---- 排字：标题 / 原位置 / 状态说明 / 原因，都按 text_w 折行（长标题换行，不截断） ----
    let title_g = ui.painter().layout(title.clone(), title_font.clone(), ink, text_w);
    let path_color = theme::ink_faint();
    let path_g = ui.painter().layout(path_text.clone(), path_font.clone(), path_color, text_w);
    let note_color = if e.state == TrashState::Pending { theme::ink_dim() } else { theme::danger() };
    let note_g = note.as_ref().map(|n| ui.painter().layout(n.clone(), note_font.clone(), note_color, text_w));
    let reason_g = reason_txt
        .as_ref()
        .map(|r| ui.painter().layout(r.clone(), reason_font.clone(), theme::ink_faint(), text_w));

    let title_line_h = ui.painter().layout_no_wrap("回".to_string(), title_font.clone(), ink).size().y;
    let path_line_h = ui.painter().layout_no_wrap("回".to_string(), path_font.clone(), path_color).size().y;

    let mut text_h = title_g.size().y + LINE_GAP + path_g.size().y;
    if let Some(g) = &note_g {
        text_h += BLOCK_GAP + g.size().y;
    }
    if let Some(g) = &reason_g {
        text_h += BLOCK_GAP + g.size().y;
    }
    let row_h = (ROW_PAD_V * 2.0 + text_h).max(60.0);

    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));
    let content_left = row_rect.left() + ROW_PAD_X;
    let content_right = row_rect.right() - ROW_PAD_X;
    let rule_x = content_left + DATE_COL_W + RULE_GAP_L;
    let text_x = row_rect.left() + text_x_rel;
    let title_y = row_rect.top() + ROW_PAD_V;
    let title_cy = title_y + title_line_h * 0.5;
    let path_y = title_y + title_g.size().y + LINE_GAP;

    // 动作按钮的矩形：从右往左排（最后一个最靠右），和文字区互不重叠
    let mut btn_rects: Vec<Rect> = vec![Rect::NOTHING; specs.len()];
    {
        let mut x = content_right;
        for i in (0..specs.len()).rev() {
            let bw = btn_w[i];
            btn_rects[i] = Rect::from_min_size(egui::pos2(x - bw, title_cy - BTN_H * 0.5), Vec2::new(bw, BTN_H));
            x -= bw + BTN_GAP;
        }
    }
    let group_left = btn_rects.first().map(|r| r.left()).unwrap_or(content_right);

    let hovered = ui.rect_contains_pointer(row_rect);
    let p = ui.painter().clone();
    // 悬停 / 正在确认的这一行：一块很轻的 hover 底（没有卡片外框、没有阴影）
    if hovered || confirm {
        p.rect_filled(row_rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
    }
    // 登记簿的竖线：日期栏与正文的分界，全行唯一一条竖线
    let rule_color = theme::mix(theme::line_soft(), theme::ink_faint(), 0.45);
    p.rect_filled(
        Rect::from_min_size(
            egui::pos2(rule_x, row_rect.top() + ROW_PAD_V - 1.0),
            Vec2::new(1.0, row_h - (ROW_PAD_V - 1.0) * 2.0),
        ),
        egui::Rounding::ZERO,
        rule_color,
    );
    // 日期栏：上面是删除时间（与标题同一行），下面是大小（与路径同一行）
    p.text(egui::pos2(content_left, title_cy), Align2::LEFT_CENTER, &date, meta_font.clone(), theme::ink_dim());
    p.text(
        egui::pos2(content_left, path_y + path_line_h * 0.5),
        Align2::LEFT_CENTER,
        &size_txt,
        size_font.clone(),
        theme::ink_faint(),
    );
    // 正文
    let clip = Rect::from_min_max(
        egui::pos2(text_x - 1.0, row_rect.top() + 1.0),
        egui::pos2(text_x + text_w + 1.0, row_rect.bottom() - 1.0),
    );
    let cp = p.with_clip_rect(clip);
    cp.galley(egui::pos2(text_x, title_y), title_g.clone(), ink);
    cp.galley(egui::pos2(text_x, path_y), path_g.clone(), path_color);
    let mut y = path_y + path_g.size().y;
    if let Some(g) = &note_g {
        y += BLOCK_GAP;
        cp.galley(egui::pos2(text_x, y), g.clone(), note_color);
        y += g.size().y;
    }
    if let Some(g) = &reason_g {
        y += BLOCK_GAP;
        cp.galley(egui::pos2(text_x, y), g.clone(), theme::ink_faint());
    }
    // 行底细线：只用一条线分行，不给每条套一张卡片
    p.rect_filled(
        Rect::from_min_size(
            egui::pos2(content_left, row_rect.bottom() - 0.5),
            Vec2::new(content_right - content_left, 1.0),
        ),
        egui::Rounding::ZERO,
        theme::line_soft(),
    );

    // 读屏与悬浮：行本身不是按钮，只登记成列表项；标题或路径被裁/折时，悬停给全文。
    let hover_rect = Rect::from_min_max(
        egui::pos2(content_left - 2.0, row_rect.top()),
        egui::pos2((text_x + text_w + 2.0).min(group_left - 2.0), row_rect.bottom()),
    );
    let rid = egui::Id::new(("f24_trash_row", e.id.as_str()));
    let resp = ui.interact(hover_rect, rid, Sense::hover());
    let a11y_name = if zh {
        format!("{title}；原位置 {path_text}；{date} 删除；{size_txt}")
    } else {
        format!("{title}; was at {path_text}; deleted {date}; {size_txt}")
    };
    a11y::region_with(ui, row_rect, rid, Role::ListItem, a11y_name, |_| {});
    let title_unwrapped_w = p.layout_no_wrap(title.clone(), title_font.clone(), ink).size().x;
    let path_unwrapped_w = p.layout_no_wrap(path_text.clone(), path_font.clone(), path_color).size().x;
    if title_unwrapped_w > text_w + 0.5 || path_unwrapped_w > text_w + 0.5 {
        let tip = if zh {
            format!("{title}\n原位置：{path_text}")
        } else {
            format!("{title}\nWas at: {path_text}")
        };
        let _ = resp.on_hover_text(tip);
    }

    // ---- 动作按钮 ----
    let mut act: Option<PanelAct> = None;
    for (i, (kind, label)) in specs.iter().enumerate() {
        let rect = btn_rects[i];
        let (tone, armed) = match kind {
            BtnKind::Restore | BtnKind::RestoreRenamed => (Tone::Primary, false),
            BtnKind::Delete => (Tone::Danger, false),
            BtnKind::ConfirmDelete => (Tone::DangerArmed, true),
            BtnKind::Cancel => (Tone::Quiet, false),
        };
        let a11y_name = if zh {
            format!("{label}：{title}")
        } else {
            format!("{label}: {title}")
        };
        let id = egui::Id::new(("f24_trash_btn", e.id.as_str(), kind.tag()));
        let clicked = text_button(ui, rect, label, &btn_font, tone, armed, id, &a11y_name);
        match kind {
            BtnKind::Restore => {
                hits.restore.push((e.id.clone(), rect));
                if clicked {
                    act = Some(PanelAct::Restore { id: e.id.clone(), as_new: false });
                }
            }
            BtnKind::RestoreRenamed => {
                hits.restore_rename.push((e.id.clone(), rect));
                if clicked {
                    act = Some(PanelAct::Restore { id: e.id.clone(), as_new: true });
                }
            }
            BtnKind::Delete => {
                hits.purge.push((e.id.clone(), rect));
                if clicked {
                    act = Some(PanelAct::AskPurge(e.id.clone()));
                }
            }
            BtnKind::ConfirmDelete => {
                hits.purge.push((e.id.clone(), rect));
                if clicked {
                    act = Some(PanelAct::Purge(e.id.clone()));
                }
            }
            BtnKind::Cancel => {
                hits.cancel.push((e.id.clone(), rect));
                if clicked {
                    act = Some(PanelAct::Cancel);
                }
            }
        }
    }
    act
}
// ============================================================ App 层动作（面板按钮 / 右键菜单 / 无头用例共用）

fn rel_abs(root: &std::path::Path, rel: &str) -> std::path::PathBuf {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

impl LumenApp {
    /// 打开回收站面板：清掉上一次的确认 / 错误 / 冲突状态，条目下次画面板时重新读盘。
    pub fn open_trash(&mut self) {
        self.trash_open = true;
        self.trash_entries = None;
        self.trash_confirm = None;
        self.trash_error = None;
        self.trash_conflict = None;
    }

    /// 关掉回收站面板（Esc / × / 点遮罩）：没确认的永久删除不会执行。
    pub fn close_trash(&mut self) {
        self.trash_open = false;
        self.trash_confirm = None;
        self.trash_error = None;
        self.trash_conflict = None;
    }

    /// 从磁盘重读回收站列表（打开面板、重试、每次恢复/永久删除/清空之后）。
    /// 读失败时保留 `None` 并在面板里给出原因与「重试」，不假装回收站是空的。
    pub fn trash_reload(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.trash_entries = None;
            return;
        };
        match TrashStore::new(&root).list() {
            Ok(list) => self.trash_entries = Some(list),
            Err(e) => {
                self.trash_entries = None;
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

    /// 失败：错误既进面板的红字（`trash_error`，不自动消失），也进全局错误提示（`last_error` → 红色 toast）。
    fn trash_fail(&mut self, msg: String) {
        self.last_error = Some(msg.clone());
        self.trash_error = Some(msg);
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