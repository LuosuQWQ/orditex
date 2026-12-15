//! F-22：检查器（文档元数据）浮层 —— 「稿纸边注」。
//!
//! 立意（refs/frontend-design-skill + docs/42）：
//! - 颜色：只用 theme 令牌。纸面 surface 卡片，正文墨色，批注用唯一的暖琥珀（find_edge 与 ink 相混）；
//! - 字体：和全应用同一套比例字体：文档名 17.5、栏目标题 12、输入 13、说明 11.5–12；
//! - 版式：左对齐的单列稿纸，不是仪表盘。顶部是文档名牌 + 一行「字数 / 字符 / 修改于」，
//!   下面一条灰色横格线，然后从上到下是摘要（多行）、状态、标签、关键词，底部右侧一个主按钮；
//! - 原则：安静；只有一个记忆点 —— 状态三态用批校记号 ○ / ◐ / ●，选中的那一项下面
//!   压一条琥珀批注线（侧栏行右侧的页边记号和顶部筛选行用的是同一套记号 / 同一条线）。
//!   其余地方不加圆角卡片、不加眉标、不做整屏 hover 动效。
//!
//! 行为：
//! - 显式「保存到工程」按钮（在标签 / 关键词单行框里回车也会保存）；成功后 toast + 面板内一行确认；
//! - 失败原因就地写在按钮上方（不自动消失），锁定 / 只读文档字段可看、按钮禁用并说明怎么解锁；
//! - Esc / × / 点遮罩关闭（输入法组合期间 Esc 不关）。

use std::time::SystemTime;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Vec2};
use lumen_core::layout::{parse_keywords, DocStatus};
use lumen_core::TextBuffer;
use lumen_store::MetaPatch;

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;
use crate::ui::kit;
use crate::ui::history::HistoryGate;

/// 面板 Area 的 id（用例 / 截图脚本按它取矩形）
pub const PANEL_ID: &str = "f22_inspector_panel";
const SCRIM_ID: &str = "f22_inspector_scrim";
const DIALOG_ID: &str = "f22_inspector_dialog";
const SCROLL_ID: &str = "f22_inspector_scroll";
const PAD: f32 = 18.0;
/// 面板宽度上限（真正画出来的宽度还要给窄窗让路：见 [`draw`]）
pub const PANEL_W: f32 = 468.0;
const BTN_H: f32 = 30.0;
/// 侧栏行状态记号的半径（点）。和 `sidebar::view` 的页边槽位宽度配套。
pub const MARK_R: f32 = 4.0;
/// 文本输入框的固定 id：用例点进去、打字都靠它。
pub const ID_SYNOPSIS: &str = "f22_inspector_synopsis";
pub const ID_LABEL: &str = "f22_inspector_label";
pub const ID_KEYWORDS: &str = "f22_inspector_keywords";

pub fn title(zh: bool) -> &'static str {
    if zh {
        "检查器"
    } else {
        "Inspector"
    }
}

// ============================================================ 批校记号（记忆点）

/// 批注用的琥珀（选中下划线 / 侧栏筛选下划线）：暖琥珀令牌 `find_edge` 向墨色压一点，
/// 在纸白与深色两套主题下对 surface / sidebar 都有足够对比。
pub fn annot_color() -> Color32 {
    theme::mix(theme::find_edge(), theme::ink(), 0.22)
}

/// 三态批校记号的墨色：草稿是铅笔灰的空圈，修订是琥珀的半圆，定稿是实心墨点。
/// 形状本身就能区分（不只靠颜色），颜色全部从 theme 令牌派生。
pub fn status_color(s: DocStatus) -> Color32 {
    match s {
        DocStatus::Draft => theme::ink_faint(),
        DocStatus::Revising => theme::mix(theme::find_edge(), theme::ink(), 0.30),
        DocStatus::Final => theme::ink(),
    }
}

/// 画一枚批校记号：
/// - 草稿：空心圆环（墨还没落）；
/// - 修订：右半填实的半圆（正在改）；
/// - 定稿：实心圆点（定了）。
///
/// 侧栏行右侧、检查器状态三选一、快捷键/用例截图共用这一支笔。
pub fn paint_status_mark(p: &egui::Painter, center: Pos2, r: f32, s: DocStatus, color: Color32) {
    let stroke_w = (r * 0.32).clamp(1.1, 1.6);
    match s {
        DocStatus::Draft => {
            p.circle_stroke(center, r, egui::Stroke::new(stroke_w, color));
        }
        DocStatus::Revising => {
            // 先描一圈（环线细一点），再把右半圆填实
            p.circle_stroke(center, r, egui::Stroke::new(stroke_w, color));
            let inner = (r - stroke_w * 0.5).max(0.5);
            let n = 12;
            let mut pts: Vec<Pos2> = Vec::with_capacity(n + 1);
            for i in 0..=n {
                let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / n as f32);
                pts.push(center + egui::vec2(a.cos(), a.sin()) * inner);
            }
            // 半圆弧首尾的弦正好是直径：闭合后就是一个凸的半圆
            p.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
        }
        DocStatus::Final => {
            p.circle_filled(center, r, color);
        }
    }
}

/// 悬停提示 / 读屏用的状态词（中英两套）。
pub fn status_tip(s: DocStatus, zh: bool) -> String {
    if zh {
        format!("状态：{}", s.label(true))
    } else {
        format!("Status: {}", s.label(false))
    }
}

// ============================================================ 状态

/// 面板里最近一次保存的结果（成功 / 失败都留着，不自动消失，直到下一次操作或换文档）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorNote {
    pub text: String,
    pub error: bool,
}

/// 本帧画出去的热区（用例 / 截图脚本按它点）。
#[derive(Debug, Clone)]
pub struct InspectorHits {
    pub panel: Rect,
    pub close: Option<Rect>,
    pub save: Option<Rect>,
    /// 保存按钮这一刻能不能点（锁定 / 只读时为 false）
    pub save_enabled: bool,
    /// 状态三选一：`(状态, 矩形)`，按 草稿 / 修订 / 定稿 的顺序
    pub status_opts: Vec<(DocStatus, Rect)>,
    pub synopsis: Option<Rect>,
    pub label: Option<Rect>,
    pub keywords: Option<Rect>,
}

impl Default for InspectorHits {
    fn default() -> Self {
        Self {
            panel: Rect::NOTHING,
            close: None,
            save: None,
            save_enabled: false,
            status_opts: Vec::new(),
            synopsis: None,
            label: None,
            keywords: None,
        }
    }
}

/// 检查器面板的全部可变状态。挂在 `LumenApp::inspector` 上。
#[derive(Debug, Clone)]
pub struct InspectorState {
    /// 表单是按哪份文档载入的（工程相对路径, 文档 serial）。变了就重读。
    pub loaded: Option<(String, u64)>,
    /// 上一帧面板是否开着（用来识别外部直接改 `inspector_open` 的打开动作）。
    pub was_open: bool,
    /// 摘要（多行原文）
    pub synopsis: String,
    /// 状态三选一；`None` = 还没选（没设过状态的旧文档，或认不出的旧自由文本且用户没动它）
    pub status: Option<DocStatus>,
    /// 卷 / 线标签
    pub label: String,
    /// 关键词输入串（逗号 / 顿号 / 空格分隔；保存时解析成列表）
    pub keywords: String,
    /// 最近一次保存的结果（见 [`InspectorNote`]）
    pub status_line: Option<InspectorNote>,
    /// 上一帧焦点是否停在单行框（标签 / 关键词）里 —— 回车 = 保存只在这里生效。
    /// 不能在回车那一帧画完再问：TextEdit 处理完回车会当场交还焦点，`has_focus()` 已是 false。
    pub enter_armed: bool,
    /// 本帧的热区
    pub hits: InspectorHits,
}

impl Default for InspectorState {
    fn default() -> Self {
        Self {
            loaded: None,
            was_open: false,
            synopsis: String::new(),
            status: None,
            label: String::new(),
            keywords: String::new(),
            status_line: None,
            enter_armed: false,
            hits: InspectorHits::default(),
        }
    }
}

// ============================================================ 文案

/// 面板进不去「可编辑」时的提示：(标题一行, 下一步怎么做)。中英两套；英文不夹中文。
pub fn gate_copy(gate: &HistoryGate, zh: bool) -> (String, String) {
    match gate {
        HistoryGate::Ready { .. } => (String::new(), String::new()),
        HistoryGate::NoProject => {
            if zh {
                (
                    "检查器只对工程里的文档生效".to_string(),
                    "先打开或新建一个工程（文件 → 打开文件夹…），再把这份文档保存进工程，就能记下摘要、状态、标签和关键词。"
                        .to_string(),
                )
            } else {
                (
                    "The inspector works on documents in a project".to_string(),
                    "Open or create a project first (File, then Open folder…), save this document into it, and you can keep a synopsis, status, label and keywords."
                        .to_string(),
                )
            }
        }
        HistoryGate::NoPath => {
            if zh {
                (
                    "这份文档还没有保存到工程里".to_string(),
                    "先把它保存进工程（文件 → 保存为项目…），再回来写摘要和状态。".to_string(),
                )
            } else {
                (
                    "This document is not saved into a project yet".to_string(),
                    "Save it into a project first (File, then Save as project…), then come back to add a synopsis and status."
                        .to_string(),
                )
            }
        }
        HistoryGate::OutsideProject => {
            if zh {
                (
                    "这份文档不在当前打开的工程里".to_string(),
                    "切到当前工程里的标签页，或者打开它所属的工程，再打开检查器。".to_string(),
                )
            } else {
                (
                    "This document is outside the open project".to_string(),
                    "Switch to a tab that belongs to the open project, or open the project this document lives in, then open the inspector again."
                        .to_string(),
                )
            }
        }
    }
}

/// 文件修改时间 → `YYYY-MM-DD HH:MM`（和回收站 / 快照同一口径：UTC+8 近似本地，不引时区库）。
pub fn format_mtime(t: SystemTime) -> String {
    let secs = lumen_store::clock::unix_secs(t) + 8 * 3600;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = lumen_store::clock::civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", sod / 3600, (sod % 3600) / 60)
}

// ============================================================ LumenApp 上的入口与动作

impl LumenApp {
    /// 当前文档在检查器里的身份：(工程相对路径, 文档 serial)。不在工程里 → None。
    fn inspector_key(&self) -> Option<(String, u64)> {
        match self.history_gate() {
            HistoryGate::Ready { doc, .. } => Some((doc, self.doc().serial)),
            _ => None,
        }
    }

    /// 这份文档的元数据现在能不能写：锁定的（manifest 或标签）与只读打开的给原因，能写 → None。
    fn inspector_lock_message(&self, rel: &str, zh: bool) -> Option<String> {
        let doc = self.doc();
        let locked = doc.locked || self.project.as_ref().map(|p| p.is_locked(rel)).unwrap_or(false);
        if locked {
            return Some(if zh {
                "这份文档已锁定，元数据只能看，不能保存。先在侧栏选中它，用底栏的锁按钮解锁，再回来保存。"
                    .to_string()
            } else {
                "This document is locked, so its metadata can be viewed but not saved. Select it in the sidebar, unlock it with the lock button in the footer, then save again."
                    .to_string()
            });
        }
        if doc.readonly {
            return Some(if zh {
                "这份文档以只读方式打开，元数据不能保存。关闭它以只读方式打开的设置（或换一份可编辑的文档），再试一次。"
                    .to_string()
            } else {
                "This document is open read-only, so its metadata cannot be saved. Reopen it for editing (or switch to an editable document) and try again."
                    .to_string()
            });
        }
        None
    }

    /// 从 manifest 重新载入表单（打开面板、换活动文档、工程被换掉时）。
    fn inspector_load(&mut self) {
        let Some((rel, serial)) = self.inspector_key() else {
            self.inspector.loaded = None;
            self.inspector.synopsis.clear();
            self.inspector.status = None;
            self.inspector.label.clear();
            self.inspector.keywords.clear();
            self.inspector.status_line = None;
            return;
        };
        let meta = self.project.as_ref().and_then(|p| p.node(&rel)).map(|n| n.meta.clone());
        let Some(meta) = meta else {
            self.inspector.loaded = None;
            return;
        };
        self.inspector.synopsis = meta.synopsis_text().to_string();
        self.inspector.status = meta.doc_status();
        self.inspector.label = meta.label_text().to_string();
        self.inspector.keywords = meta.keywords_text();
        self.inspector.loaded = Some((rel, serial));
        self.inspector.status_line = None;
    }

    /// 打开检查器（菜单 / 命令面板 / 快捷键 / 用例都走这里）：载入当前文档的元数据。
    pub fn inspector_open_panel(&mut self) {
        self.inspector_open = true;
        self.inspector = InspectorState { was_open: true, ..InspectorState::default() };
        self.inspector_load();
    }

    /// 收起检查器并清掉表单状态（没点保存的输入不会写进工程）。
    pub fn inspector_close(&mut self) {
        self.inspector_open = false;
        self.inspector = InspectorState::default();
    }

    /// 开 ↔ 关（Ctrl+Shift+I）。
    pub fn inspector_toggle(&mut self) {
        if self.inspector_open {
            self.inspector_close();
        } else {
            self.inspector_open_panel();
        }
    }

    /// 把表单保存到工程：`MetaPatch` → `Project::set_meta` → `save_if_dirty` → 刷新侧栏。
    ///
    /// - 成功（含「没有改动」）返回 true：面板里留一行确认；真的写了才弹 info toast「已保存到工程」；
    /// - 被拒 / 写盘失败返回 false：原因留在 `inspector.status_line`（就地显示，不自动消失），
    ///   写盘失败时把内存里的 manifest 回到磁盘上的样子（界面不显示没存成功的东西）。
    pub fn inspector_save(&mut self) -> bool {
        let zh = self.lang == Lang::Zh;
        let gate = self.history_gate();
        let HistoryGate::Ready { doc: rel, .. } = gate else {
            let (head, hint) = gate_copy(&gate, zh);
            let msg = if head.is_empty() { hint } else { format!("{head}：{hint}") };
            return self.inspector_fail(msg);
        };
        if let Some(why) = self.inspector_lock_message(&rel, zh) {
            return self.inspector_fail(why);
        }
        let Some(project) = self.project.as_mut() else {
            return self.inspector_fail(if zh {
                "工程已经关掉了，元数据没有保存。重新打开工程后再试。".to_string()
            } else {
                "The project was closed, so nothing was saved. Reopen it and try again.".to_string()
            });
        };
        let Some(current) = project.node(&rel).map(|n| n.meta.clone()) else {
            return self.inspector_fail(if zh {
                format!("工程里找不到这份文档了：{rel}。关掉检查器重新打开，或先刷新工程。")
            } else {
                format!("This document is no longer in the project: {rel}. Close the inspector, refresh the project, then open it again.")
            });
        };
        // 表单 → patch：只带真正变了的项（没动的旧自由文本状态不会被顺手改写）
        let mut patch = MetaPatch::new();
        // 摘要：原文照存（多行保留换行；全空白 = 清空）
        let synopsis = self.inspector.synopsis.replace("\r\n", "\n").replace('\r', "\n");
        if synopsis != current.synopsis_text() {
            patch = patch.synopsis(synopsis);
        }
        // 状态：只有选中的和当前不同才写；表单 None 表示「还没选」，不动旧值
        if self.inspector.status != current.doc_status() {
            if let Some(st) = self.inspector.status {
                patch = patch.status(st);
            }
        }
        // 标签：去首尾空白后比较
        let label = self.inspector.label.trim().to_string();
        if label != current.label_text() {
            patch = patch.label(label);
        }
        // 关键词：逗号 / 顿号 / 空格分词 + 去重（和 CLI 同一套 parse_keywords）
        let kw = parse_keywords(&self.inspector.keywords);
        if kw != current.keywords {
            patch = patch.keywords(&kw);
        }
        let root = project.root().to_path_buf();
        let outcome = project.set_meta(&rel, &patch).and_then(|changed| {
            if changed {
                project.save_if_dirty()?;
            }
            Ok(changed)
        });
        match outcome {
            Ok(changed) => {
                self.sidebar.invalidate();
                let text = if changed {
                    if zh {
                        "已保存到工程".to_string()
                    } else {
                        "Saved to project".to_string()
                    }
                } else if zh {
                    "没有需要保存的改动".to_string()
                } else {
                    "Nothing to save: the metadata is already up to date.".to_string()
                };
                self.inspector.status_line = Some(InspectorNote { text: text.clone(), error: false });
                if changed {
                    let now = self.ui_now;
                    self.toasts.retain(|t| t.text != text);
                    self.toasts.push(crate::ui::toast::Toast::info(text, now));
                }
                true
            }
            Err(e) => {
                // 写盘失败：把内存里的 manifest 回到磁盘上的样子
                if let Ok(fresh) = lumen_store::Project::open(&root) {
                    self.project = Some(fresh);
                }
                self.sidebar.invalidate();
                let msg = if zh {
                    format!("没有保存到工程：{e}。project.json 没有写成，改动已撤回；检查它是否只读或被占用后再试。")
                } else {
                    format!("Could not save to the project: {e}. project.json was not written and the change was rolled back. Check that it is writable, then try again.")
                };
                self.inspector_fail(msg)
            }
        }
    }

    fn inspector_fail(&mut self, msg: String) -> bool {
        self.inspector.status_line = Some(InspectorNote { text: msg, error: true });
        false
    }
}

// ============================================================ 绘制

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    // 保留检查器原来的 22×22 热区；外观交给 kit 图标幽灵（hover 中性墨、focus accent_wash + 左条）。
    let (rect, allocated) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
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

/// 栏目标题：句式大小写、墨色降一档。不加眉标、不加编号。
fn caption(ui: &mut egui::Ui, zh: bool, zh_text: &str, en_text: &str) {
    ui.label(egui::RichText::new(if zh { zh_text } else { en_text }).size(12.0).color(theme::ink_dim()));
}

/// 一项小统计：名字浅、值深一档。直接排在行内，不套卡片。
fn stat(ui: &mut egui::Ui, name: &str, value: &str) {
    ui.label(egui::RichText::new(name).size(11.5).color(theme::ink_faint()));
    ui.label(egui::RichText::new(value).size(12.5).color(theme::ink_dim()));
}

/// 稿纸横格线：一条 1px 的 line_soft，用来分隔「名牌 / 字段 / 按钮」三段，不是装饰描边。
fn rule(ui: &mut egui::Ui, w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, egui::Rounding::ZERO, theme::line_soft());
}

/// 主按钮 → `kit::button(Primary)`：墨印 ink 底 + paper 字；hover 向纸 8%、pressed 16%、
/// disabled 向纸退 55%、focus 外圈 accent_wash 光环（不再用 accent 描边）。宽仍按标签实宽 `(…+32).max(112)`。
fn save_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> (bool, Rect) {
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let measured = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), theme::ink());
    let w = (measured.size().x + 32.0).max(112.0);
    let (rect, allocated) = ui.allocate_exact_size(Vec2::new(w, BTN_H), Sense::hover());
    let resp = kit::button(
        ui,
        rect,
        kit::Button {
            id: allocated.id,
            label,
            kind: kit::ButtonKind::Primary,
            on: theme::surface(),
            enabled,
            busy: None,
            a11y: label,
            font,
        },
    );
    (enabled && kit::activated(ui, &resp), rect)
}

/// 状态三选一里的一项：`[批校记号] 草稿`。
///
/// 状态层走 kit：未选 hover = `mix(surface, ink, 7%)`、pressed 13%、键盘 focus = `accent_wash` + 2pt accent 左条
/// （不再用 accent 描边）；选中持续 `accent_sel` + 墨字 + 底部琥珀批注线（非颜色线索保留）。角色仍 RadioButton。
fn status_option(ui: &mut egui::Ui, st: DocStatus, on: bool, zh: bool) -> (bool, Rect) {
    let label = st.label(zh);
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let tw = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x;
    // 左内边距 10 + 记号直径 12 + 记号与字之间 7 + 文字 + 右内边距 12
    let w = 10.0 + 12.0 + 7.0 + tw + 12.0;
    let h = 30.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let name = format!("{}：{}", if zh { "状态" } else { "Status" }, label);
    a11y::region_with(ui, rect, resp.id, Role::RadioButton, name, |b| {
        a11y::clickable(b);
        if on {
            b.set_selected(true);
        }
    });
    let state = kit::state_of(&resp, on);
    let p = ui.painter();
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    match state {
        kit::State::Selected => {
            p.rect_filled(rect, rounding, kit::tint(theme::surface(), kit::State::Selected));
        }
        kit::State::Focus => {
            p.rect_filled(rect, rounding, kit::tint(theme::surface(), kit::State::Focus));
        }
        kit::State::Hover | kit::State::Pressed => {
            p.rect_filled(rect, rounding, kit::tint(theme::surface(), state));
        }
        _ => {}
    }
    if resp.has_focus() {
        kit::focus_bar(p, rect);
    }
    let hovered = matches!(state, kit::State::Hover | kit::State::Pressed | kit::State::Focus);
    let mark_color = if on { theme::ink() } else { status_color(st) };
    paint_status_mark(p, Pos2::new(rect.left() + 10.0 + 6.0, rect.center().y), 6.0, st, mark_color);
    let text_color = if on || hovered { theme::ink() } else { theme::ink_dim() };
    p.text(
        Pos2::new(rect.left() + 10.0 + 12.0 + 7.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
    if on {
        // 琥珀批注线：选中那项底下一条短线（形状线索，非颜色状态）
        p.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left() + 8.0, rect.bottom() - 3.5), Vec2::new(rect.width() - 16.0, 2.0)),
            egui::Rounding::same(1.0),
            annot_color(),
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (resp.clicked(), rect)
}

/// 画检查器浮层（由 `LumenApp::ui` 在浮层区每帧调用）。面板关着时立刻返回。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.inspector_open {
        app.inspector.was_open = false;
        return;
    }
    let zh = app.lang == Lang::Zh;
    if !app.inspector.was_open {
        // 外部（菜单 / 用例）直接把 inspector_open 置真：当作刚打开，重新载入表单。
        app.inspector = InspectorState { was_open: true, ..InspectorState::default() };
        app.inspector_load();
    } else if app.inspector_key() != app.inspector.loaded {
        // 面板开着时换了活动文档 / 工程：表单跟着换，旧文档没保存的输入不会串到新文档上。
        app.inspector_load();
    }
    // docs/44 I1：本帧键盘事件只交给最上层（这里是它）；Esc / Enter 保存与表单键入都在这里消费。
    app.replay_keys_for(crate::app::ModalLayer::Inspector, ctx);
    // Esc = 关闭（和首选项 / 版本历史 / 回收站一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        app.inspector_close();
        return;
    }
    // 单行框里回车 = 保存。必须在 TextEdit 之前取（它会消费 Enter）；
    // 焦点看上一帧记下的 `enter_armed`（回车那一帧 TextEdit 会当场交还焦点）。
    let enter_early = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let enter_save = enter_early && app.inspector.enter_armed && app.ime_preedit.is_empty();

    let gate = app.history_gate();
    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 40.0).max(280.0));
    let top = (screen.height() * 0.08).clamp(12.0, 56.0);
    let max_h = (screen.height() - top - 14.0).max(160.0);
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

    let mut hits = InspectorHits::default();
    let mut close_clicked = false;
    let mut save_clicked = false;
    let mut pick_status: Option<DocStatus> = None;
    let mut enter_armed_now = false;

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
                    // 读屏器：整张面板是一个有名字的对话框，里面的字段 / 选项 / 按钮各有名字与角色
                    a11y::region(ui, ui.max_rect(), egui::Id::new(DIALOG_ID), Role::Dialog, title(zh));
                    let start_y = ui.cursor().top();

                    // 标题行：面板名 + 右上角 ×
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(title(zh)).size(15.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (clicked, rect) = x_button(ui, if zh { "关闭检查器" } else { "Close inspector" });
                            hits.close = Some(rect);
                            if clicked {
                                close_clicked = true;
                            }
                        });
                    });

                    match &gate {
                        HistoryGate::Ready { doc: rel, .. } => {
                            // 文档名牌：标题（最大的字）+ 相对路径 + 一行小统计
                            let (doc_title, words, chars, modified, lock_msg) = {
                                let doc = app.doc();
                                let modified = doc
                                    .path
                                    .as_ref()
                                    .and_then(|p| std::fs::metadata(p).ok())
                                    .and_then(|m| m.modified().ok())
                                    .map(format_mtime)
                                    .unwrap_or_else(|| "—".to_string());
                                (
                                    doc.title.clone(),
                                    doc.word_count(),
                                    doc.buffer.len_chars(),
                                    modified,
                                    app.inspector_lock_message(rel, zh),
                                )
                            };
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(&doc_title).size(17.5).color(theme::ink()));
                            ui.add_space(1.0);
                            ui.label(egui::RichText::new(rel.as_str()).size(11.5).color(theme::ink_faint()));
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                stat(ui, if zh { "字数" } else { "Words" }, &words.to_string());
                                ui.add_space(8.0);
                                stat(ui, if zh { "字符" } else { "Characters" }, &chars.to_string());
                                ui.add_space(8.0);
                                stat(ui, if zh { "修改于" } else { "Modified" }, &modified);
                            });
                            ui.add_space(10.0);
                            rule(ui, inner_w);
                            ui.add_space(10.0);

                            // 字段区超高时只滚字段，标题和名牌留在上面
                            let used = (ui.cursor().top() - start_y).max(0.0);
                            let body_max = (max_h - PAD * 2.0 - used).max(100.0);
                            egui::ScrollArea::vertical()
                                .id_salt(SCROLL_ID)
                                .auto_shrink([false, true])
                                .max_height(body_max)
                                .show(ui, |ui| {
                                    // ---- 摘要：多行 ----
                                    caption(ui, zh, "摘要", "Synopsis");
                                    ui.add_space(2.0);
                                    let out = ui.add(
                                        egui::TextEdit::multiline(&mut app.inspector.synopsis)
                                            .id_source(ID_SYNOPSIS)
                                            .desired_rows(3)
                                            .desired_width(inner_w)
                                            .font(egui::FontId::new(13.0, egui::FontFamily::Proportional))
                                            .hint_text(if zh {
                                                "这一章讲什么？给将来翻稿的自己留一句话"
                                            } else {
                                                "What happens here? Leave a note for your future self."
                                            }),
                                    );
                                    a11y::name_input(ctx, out.id, if zh { "摘要" } else { "Synopsis" });
                                    hits.synopsis = Some(out.rect);
                                    ui.add_space(10.0);

                                    // ---- 状态：三选一（批校记号 + 文字，选中项压琥珀批注线）----
                                    caption(ui, zh, "状态", "Status");
                                    ui.add_space(2.0);
                                    let current_status = app.inspector.status;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        for st in DocStatus::ALL {
                                            let (clicked, rect) = status_option(ui, st, current_status == Some(st), zh);
                                            hits.status_opts.push((st, rect));
                                            if clicked && current_status != Some(st) {
                                                pick_status = Some(st);
                                            }
                                        }
                                    });
                                    ui.add_space(10.0);

                                    // ---- 标签：卷 / 线，单行 ----
                                    caption(ui, zh, "标签", "Label");
                                    ui.add_space(2.0);
                                    let (label_pool, _) = ui.allocate_exact_size(Vec2::new(inner_w, 30.0), Sense::hover());
                                    let out = kit::ink_pool(
                                        ui,
                                        label_pool,
                                        &mut app.inspector.label,
                                        kit::Pool {
                                            id: egui::Id::new(ID_LABEL),
                                            hint: if zh {
                                                "卷或线：第一卷 · 主线 / A 线；可留空"
                                            } else {
                                                "Volume or thread: Volume I / Thread A; optional"
                                            },
                                            a11y: if zh { "标签" } else { "Label" },
                                            font: egui::FontId::new(13.0, egui::FontFamily::Proportional),
                                            enabled: true,
                                            invalid: false,
                                            error: None,
                                        },
                                    );
                                    let label_focus = out.has_focus();
                                    hits.label = Some(label_pool);
                                    ui.add_space(10.0);

                                    // ---- 关键词：单行，逗号 / 顿号 / 空格分隔 ----
                                    caption(ui, zh, "关键词", "Keywords");
                                    ui.add_space(2.0);
                                    let (kw_pool, _) = ui.allocate_exact_size(Vec2::new(inner_w, 30.0), Sense::hover());
                                    let out = kit::ink_pool(
                                        ui,
                                        kw_pool,
                                        &mut app.inspector.keywords,
                                        kit::Pool {
                                            id: egui::Id::new(ID_KEYWORDS),
                                            hint: if zh {
                                                "用逗号或空格分开：伏笔, 雨夜, 重逢"
                                            } else {
                                                "Separate with commas or spaces: foreshadowing, rain, reunion"
                                            },
                                            a11y: if zh { "关键词" } else { "Keywords" },
                                            font: egui::FontId::new(13.0, egui::FontFamily::Proportional),
                                            enabled: true,
                                            invalid: false,
                                            error: None,
                                        },
                                    );
                                    let kw_focus = out.has_focus();
                                    hits.keywords = Some(kw_pool);
                                    ui.add_space(12.0);
                                    rule(ui, inner_w);
                                    ui.add_space(8.0);

                                    // ---- 结果行：成功 / 失败都留在这里，不自动消失 ----
                                    if let Some(note) = &app.inspector.status_line {
                                        ui.add_space(2.0);
                                        kit::notice(
                                            ui,
                                            inner_w,
                                            note.text.as_str(),
                                            if note.error { kit::Tone::Error } else { kit::Tone::Success },
                                        );
                                        ui.add_space(4.0);
                                    }
                                    // 锁定 / 只读：按钮禁用，并说清为什么、怎么修
                                    if let Some(why) = &lock_msg {
                                        ui.add_space(2.0);
                                        kit::notice(ui, inner_w, why.as_str(), kit::Tone::Error);
                                        ui.add_space(4.0);
                                    }
                                    let enabled = lock_msg.is_none();
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let label = if zh { "保存到工程" } else { "Save to project" };
                                        let (clicked, rect) = save_button(ui, label, enabled);
                                        hits.save = Some(rect);
                                        hits.save_enabled = enabled;
                                        if clicked {
                                            save_clicked = true;
                                        }
                                    });
                                    // 单行字段里回车 = 保存（多行摘要里回车照常换行）；输入法组合期间不提交
                                    enter_armed_now = label_focus || kw_focus;
                                    if enter_save && enabled {
                                        save_clicked = true;
                                    }
                                });
                        }
                        _ => {
                            // 非工程 / 还没保存进工程 / 不在当前工程里：说清原因和下一步，不给空表单
                            let (head, hint) = gate_copy(&gate, zh);
                            ui.add_space(12.0);
                            ui.label(egui::RichText::new(head).size(14.5).color(theme::ink()));
                            ui.add_space(5.0);
                            let _ = ui.label(egui::RichText::new(hint).size(12.5).color(theme::ink_dim()));
                            ui.add_space(8.0);
                        }
                    }
                });
        });

    let panel_rect = area.response.rect;
    hits.panel = panel_rect;
    app.inspector.hits = hits;

    // 点遮罩（面板外）= 关；点在面板里的空白处不算
    let inside_panel = ctx
        .input(|i| i.pointer.interact_pos())
        .map(|q| panel_rect.contains(q))
        .unwrap_or(false);
    let close = close_clicked || (scrim_clicked && !inside_panel);

    // 交互结果在 Area 结束后统一执行（不在绘制闭包里再借一次 app）
    app.inspector.enter_armed = enter_armed_now;
    if let Some(st) = pick_status {
        app.inspector.status = Some(st);
        app.inspector.status_line = None;
    }
    if save_clicked {
        let _ = app.inspector_save();
    }
    if close {
        app.inspector_close();
    }
}

// ============================================================ 单测（纯函数）

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_marks_use_theme_tokens_for_both_themes() {
        // 三态的记号色互不相同（形状之外，颜色也分得开），且全部来自 theme 派生
        for mode in [theme::Mode::Light, theme::Mode::Dark] {
            theme::set_mode(mode);
            let c: Vec<Color32> = DocStatus::ALL.iter().map(|s| status_color(*s)).collect();
            assert_ne!(c[0], c[1]);
            assert_ne!(c[1], c[2]);
            assert_ne!(c[0], c[2]);
            let a = annot_color();
            assert!(a != c[0] && a != c[2], "批注线要和草稿/定稿的墨色分得开");
        }
        theme::set_mode(theme::Mode::Light);
    }

    #[test]
    fn status_tips_are_localized() {
        assert_eq!(status_tip(DocStatus::Draft, true), "状态：草稿");
        assert_eq!(status_tip(DocStatus::Revising, false), "Status: Revising");
        assert_eq!(title(true), "检查器");
        assert_eq!(title(false), "Inspector");
    }

    #[test]
    fn mtime_is_formatted_as_utc_plus_eight() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_797_000_000);
        let s = format_mtime(t);
        // 形如 2026-12-XX HH:MM，且是东八区换算过的
        assert_eq!(s.len(), 16, "{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[7..8], "-");
        assert_eq!(&s[10..11], " ");
        let local = 1_797_000_000_i64 + 8 * 3600;
        let (y, m, d) = lumen_store::clock::civil_from_days(local.div_euclid(86_400));
        assert_eq!(s, format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", local.rem_euclid(86_400) / 3600, (local.rem_euclid(86_400) % 3600) / 60));
    }

    #[test]
    fn gate_copy_is_bilingual_and_never_empty() {
        for g in [HistoryGate::NoProject, HistoryGate::NoPath, HistoryGate::OutsideProject] {
            let (zh_h, zh_hint) = gate_copy(&g, true);
            let (en_h, en_hint) = gate_copy(&g, false);
            assert!(!zh_h.is_empty() && !zh_hint.is_empty());
            assert!(!en_h.is_empty() && !en_hint.is_empty());
            for s in [&en_h, &en_hint] {
                assert!(!s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "英文提示夹了中文：{s}");
            }
            assert!(zh_hint.contains("工程"), "中文提示要说清下一步：{zh_hint}");
        }
        assert_eq!(gate_copy(&HistoryGate::Ready { root: std::path::PathBuf::new(), doc: "a.md".into() }, true), (String::new(), String::new()));
    }
}
