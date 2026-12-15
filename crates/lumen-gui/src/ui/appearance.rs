//! P5 外观页「样本册 + 装帧台」（docs/43 §5 · work/results/p2-p5-design.md §3）。
//!
//! 版式立意：设置不再是一列灰底 radio，而是一本摊开的**纸样册**——
//! - 六张预设色卡各用**它自己的纸色/侧栏色/墨色**画出来（局部 `Pal::derive`，不污染全局主题）；
//!   卡底托在 `theme::chrome()` 的纸样盘上，选中槽用 `accent_sel` 衬底、卡内写「● 使用中」；
//! - 右侧（窄屏下方）一张会跟着选择的**小稿纸样张**：正文、选中句（selection_wash 垫字下）、选中行、进度、
//!   墨印主按钮、次按钮、墨池、复选/标签、alert_wash 的一行朱批；
//! - 下方「自定四色」：每支颜色一个色块（点了打开 egui 自带拾色盘）+ 一句人话说明 + 十六进制墨池；
//!   草稿逐帧用局部 `Pal::derive` 实时画笔样，**松手/失焦/回车/点应用时一次提交**全局并原子写盘；
//! - 校验用 `theme::validate` 的结构化 `ThemeIssue` 说人话（中/英）：可自动修正的用中性 notice 告知
//!   「已自动加深 from→to」；不能自动改的（强调≈警示、面色阶太近）用 alert_wash 但明说「仍可使用」；
//! - 选中预设/切换明暗/应用自定义 → 全局立即生效、写回 config；写盘失败 → **回滚运行时+配置**，就地报错。
//!
//! 本文件不出现 `Color32::from_rgb*` 字面色；样张/色卡的全部颜色都取自 `Pal` 字段或 kit/theme 角色。
//! 交互件走 `kit` + `a11y`；命中矩形存 egui temp memory（`hits(ctx)`）供无头测试与截图脚本读取。

use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Id, Pos2, Rect, Sense, Vec2,
};

use crate::app::LumenApp;
use crate::theme::{self, Mode, Pal, SurfaceName, SurfacePair, ThemeCheck, ThemeIssue, ThemeSpec};
use crate::ui::{a11y, kit};

const DRAFT_ID: &str = "f43_appearance_draft";
const HITS_ID: &str = "f43_appearance_hits";

/// 设置窗外壳的最大宽度（A2 外壳与外观页共用口径）。
pub const MAX_W: f32 = 820.0;
const TRAY_PAD: f32 = 12.0;
const GRID_GAP: f32 = 12.0;
const CARD_H: f32 = 132.0;
const SHEET_INSET: f32 = 4.0;
const CARD_PAD: f32 = 12.0;
const BLURB_H: f32 = 48.0;
pub const PREVIEW_W: f32 = 232.0;
const PREVIEW_H: f32 = 338.0;
const PREVIEW_INSET: f32 = 8.0;
const CELL_H: f32 = 58.0;
const CELL_COL_GAP: f32 = 16.0;
const CELL_ROW_GAP: f32 = 12.0;
const SWATCH: f32 = 28.0;
const HEX_W: f32 = 96.0;
const HEX_H: f32 = 30.0;

// ==================================================================== 草稿 / 评估（纯逻辑，可单测）

#[derive(Clone)]
struct Draft {
    /// 用户原始输入，顺序 paper / ink / accent / alert；允许暂时不合法。
    hex: [String; 4],
    /// 最近一次可解析且修正后的生效候选；语法错误期间色块/样张继续用它。
    last_good: ThemeSpec,
    picker: Option<usize>,
    picker_rect: Option<Rect>,
    /// 拾色盘刚打开的第一帧：egui 的 sRGB↔Hsva 往返有一次 f32 舍入，会误报 changed；这一帧只让它的内部缓存稳定，不算用户改色。
    picker_first: bool,
    touched: [bool; 4],
    saved_note: Option<bool>,
    commit_error: Option<String>,
}

impl Draft {
    fn from_theme(spec: ThemeSpec) -> Self {
        Self {
            hex: spec.to_hex(),
            last_good: spec,
            picker: None,
            picker_rect: None,
            picker_first: false,
            touched: [false; 4],
            saved_note: None,
            commit_error: None,
        }
    }
    fn fresh() -> Self {
        // 正在自定义 → 当前生效（已修正）的四色；用的是预设 → 从这套预设当前 mode 的四色开始改。
        Self::from_theme(theme::custom_spec().unwrap_or_else(theme::current_spec))
    }
}

/// 一帧草稿的解析结果（纯函数）。
#[derive(Clone, Debug)]
pub struct DraftEval {
    /// 四支都解析成功时的原始四原色（未经修正）。
    pub parsed: Option<ThemeSpec>,
    /// 第一支解析失败的字段（0 paper / 1 ink / 2 accent / 3 alert）。
    pub bad_field: Option<usize>,
    pub check: Option<ThemeCheck>,
    /// 实际应生效/预览的四色：可解析时为 `check.applied(raw)`（自动修正后），否则是 fallback。
    pub effective: ThemeSpec,
    pub valid: bool,
}

/// 评估草稿：`theme::parse_hex` → `ThemeSpec` → `theme::validate` → `check.applied(raw)`。
/// 任何一支解析失败都整组不生效（`effective = fallback`，`bad_field = Some(第一个非法字段)`）。
pub fn evaluate_draft(hex: &[String; 4], mode: Mode, fallback: ThemeSpec) -> DraftEval {
    let mut cols = [Color32::TRANSPARENT; 4];
    let mut bad_field = None;
    for i in 0..4 {
        match theme::parse_hex(&hex[i]) {
            Some(c) => cols[i] = c,
            None => {
                if bad_field.is_none() {
                    bad_field = Some(i);
                }
            }
        }
    }
    if let Some(bad) = bad_field {
        return DraftEval { parsed: None, bad_field: Some(bad), check: None, effective: fallback, valid: false };
    }
    let raw = ThemeSpec::from_colors(cols[0], cols[1], cols[2], cols[3]);
    let check = theme::validate(raw, mode);
    let effective = check.applied(raw);
    DraftEval { parsed: Some(raw), bad_field: None, check: Some(check), effective, valid: true }
}

pub fn role_name(i: usize, zh: bool) -> &'static str {
    match (i, zh) {
        (0, true) => "纸",
        (0, false) => "Paper",
        (1, true) => "墨",
        (1, false) => "Ink",
        (2, true) => "强调",
        (2, false) => "Accent",
        (3, true) => "警示",
        (_, false) => "Alert",
        _ => "警示",
    }
}

pub fn role_hint(i: usize, zh: bool) -> &'static str {
    match (i, zh) {
        (0, true) => "铺底的颜色；浮层、侧栏、顶栏都从它和墨色混出来",
        (0, false) => "The base color; panels, sidebar and chrome are mixed from it and ink",
        (1, true) => "正文和文字的颜色；悬停变深、退灰也都靠它",
        (1, false) => "Body text and all type; hover darkens toward it, disabled fades to paper",
        (2, true) => "焦点、选中、进度——一屏只花在一处，不拿它做装饰",
        (2, false) => "Focus, selection, progress — spent sparingly, never decoration",
        (3, true) => "错误、危险、删改的朱批；只在出事和要确认时出现",
        (3, false) => "Errors, danger and destructive marks only",
        _ => "",
    }
}

/// 语法错误时给人看的一句（含字段名、正确格式和「上一次配色仍在用」）。
pub fn syntax_message(field: usize, zh: bool) -> String {
    if zh {
        format!(
            "{}要填 6 位十六进制，例如 #2F5573。现在用的还是上一次的配色；改对后样张会立刻跟着变。",
            role_name(field, true)
        )
    } else {
        format!(
            "{} needs 6 hex digits, like #2F5573. The last valid palette is still in use; the proof updates as soon as it parses.",
            role_name(field, false)
        )
    }
}

/// 提示的语气：`Info` = 已经自动处理好了（中性底，不吓人）；`Warning` = 仍需留意但仍可使用（alert_wash 底，文案明说仍可用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgLevel {
    Info,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HumanMsg {
    pub level: MsgLevel,
    pub text: String,
}

fn ratio(bp: u32) -> String {
    format!("{:.2}", bp as f32 / 100.0)
}

fn pair_names(pair: SurfacePair, zh: bool) -> (&'static str, &'static str) {
    match (pair, zh) {
        (SurfacePair::PaperSurface, true) => ("纸", "浮层"),
        (SurfacePair::PaperSurface, false) => ("paper", "panels"),
        (SurfacePair::SurfaceSurface2, true) => ("浮层", "次级底色"),
        (SurfacePair::SurfaceSurface2, false) => ("panels", "secondary wells"),
        (SurfacePair::Surface2Chrome, true) => ("次级底色", "顶栏 / 底栏"),
        (SurfacePair::Surface2Chrome, false) => ("secondary wells", "chrome bars"),
    }
}

fn bg_name(bg: SurfaceName, zh: bool) -> &'static str {
    match (bg, zh) {
        (SurfaceName::Paper, true) => "纸面",
        (SurfaceName::Paper, false) => "paper",
        (SurfaceName::Surface, true) => "浮层",
        (SurfaceName::Surface, false) => "panels",
        (SurfaceName::Sidebar, true) => "侧栏",
        (SurfaceName::Sidebar, false) => "the sidebar",
    }
}

/// 把 `validate` 的结构化 `ThemeIssue` 说成中/英人话。纯函数，单测直接断言措辞与语气。
pub fn issue_messages(issues: &[ThemeIssue], zh: bool) -> Vec<HumanMsg> {
    let mut out = Vec::new();
    for issue in issues {
        let (level, text) = match issue {
            ThemeIssue::InkContrast { ratio_bp, fixed_ink, fixed_paper } => {
                let r = ratio(*ratio_bp);
                match (fixed_ink, fixed_paper) {
                    (Some((fi, ti)), Some((fp, tp))) => (
                        MsgLevel::Info,
                        if zh {
                            format!(
                                "这张纸太灰，单靠加深墨色到不了 7:1（现在 {}:1）。已自动修正：纸 {} → {}，墨 {} → {}。",
                                r,
                                theme::color_to_hex(*fp),
                                theme::color_to_hex(*tp),
                                theme::color_to_hex(*fi),
                                theme::color_to_hex(*ti)
                            )
                        } else {
                            format!(
                                "This paper was too grey to reach 7:1 by darkening ink alone ({r}:1). Fixed for you: paper {} → {}, ink {} → {}.",
                                theme::color_to_hex(*fp),
                                theme::color_to_hex(*tp),
                                theme::color_to_hex(*fi),
                                theme::color_to_hex(*ti)
                            )
                        },
                    ),
                    (Some((fi, ti)), None) => (
                        MsgLevel::Info,
                        if zh {
                            format!(
                                "墨色在纸上不够清楚（{}:1，正文至少 7:1），已自动加深：{} → {}。现在读得清，无需手动处理。",
                                r,
                                theme::color_to_hex(*fi),
                                theme::color_to_hex(*ti)
                            )
                        } else {
                            format!(
                                "Ink was too faint on this paper ({r}:1; body text needs 7:1), so it was darkened for you: {} → {}. Nothing else to do.",
                                theme::color_to_hex(*fi),
                                theme::color_to_hex(*ti)
                            )
                        },
                    ),
                    _ => (
                        MsgLevel::Warning,
                        if zh {
                            format!("正文和纸的对比度只有 {}:1，自动修正后仍到不了 7:1：请换一张更浅或更深的纸。", r)
                        } else {
                            format!("Body text on this paper is only {r}:1 and could not be corrected to 7:1 — choose a lighter or darker paper.")
                        },
                    ),
                }
            }
            ThemeIssue::AccentContrast { ratio_bp, from, to } => (
                MsgLevel::Info,
                if zh {
                    format!(
                        "强调色在纸、浮层和侧栏上偏浅（最低 {}:1，小字和图标要 ≥4.5:1），已朝墨色方向加深：{} → {}。",
                        ratio(*ratio_bp),
                        theme::color_to_hex(*from),
                        theme::color_to_hex(*to)
                    )
                } else {
                    format!(
                        "Accent was too faint on paper, panels and the sidebar (lowest {}:1; small text and icons need 4.5:1), so it was deepened toward your ink: {} → {}.",
                        ratio(*ratio_bp),
                        theme::color_to_hex(*from),
                        theme::color_to_hex(*to)
                    )
                },
            ),
            ThemeIssue::AlertContrast { ratio_bp, from, to } => (
                MsgLevel::Info,
                if zh {
                    format!(
                        "警示色在纸面和浮层上偏浅（最低 {}:1，错误说明要 ≥4.5:1），已自动加深：{} → {}。",
                        ratio(*ratio_bp),
                        theme::color_to_hex(*from),
                        theme::color_to_hex(*to)
                    )
                } else {
                    format!(
                        "Alert was too faint on paper and panels (lowest {}:1; error notes need 4.5:1), so it was darkened for you: {} → {}.",
                        ratio(*ratio_bp),
                        theme::color_to_hex(*from),
                        theme::color_to_hex(*to)
                    )
                },
            ),
            ThemeIssue::AccentAlertClose { distance_bp } => (
                MsgLevel::Warning,
                if zh {
                    format!(
                        "强调色和警示色看起来太像（色差 {:.0}，建议 ≥40）：选中的东西和报错可能分不清。现在的配色仍可使用；想更稳妥，把强调色换一个色相。",
                        *distance_bp as f32 / 100.0
                    )
                } else {
                    format!(
                        "Accent and alert look too similar (distance {:.0}; aim for 40+): selected items may be mistaken for errors. The palette still works — try a different hue for accent.",
                        *distance_bp as f32 / 100.0
                    )
                },
            ),
            ThemeIssue::SurfaceStepClose { pair, distance_bp } => {
                let (a, b) = pair_names(*pair, zh);
                (
                    MsgLevel::Warning,
                    if zh {
                        format!(
                            "{a}和{b}的深浅太接近（只差 {:.1}）：面板边界会糊成一块。仍可使用；建议把纸调亮些或把墨调深些。",
                            *distance_bp as f32 / 100.0
                        )
                    } else {
                        format!(
                            "{a} and {b} are nearly the same shade (differ by {:.1}): panel edges will blur together. Still usable — lighten the paper or deepen the ink.",
                            *distance_bp as f32 / 100.0
                        )
                    },
                )
            }
            ThemeIssue::InkDimFaint { bg, ratio_bp } => {
                let b = bg_name(*bg, zh);
                (
                    MsgLevel::Warning,
                    if zh {
                        format!(
                            "次要文字的墨色仍偏淡（在{b}上 {}:1，建议 ≥4.5）；可以把墨色再加深一点。配色仍可使用。",
                            ratio(*ratio_bp)
                        )
                    } else {
                        format!(
                            "Secondary text is still faint on {b} ({}:1; aim for 4.5+). The palette still works; consider deepening ink a little.",
                            ratio(*ratio_bp)
                        )
                    },
                )
            }
        };
        out.push(HumanMsg { level, text });
    }
    out
}

/// 写盘失败且已回滚时的就地说明（含路径/错误摘要与「已回滚」）。
pub fn commit_failure_message(zh: bool, path: Option<&str>, detail: &str) -> String {
    let detail = detail.trim();
    if zh {
        let p = path.unwrap_or("config.json");
        if detail.is_empty() {
            format!("配色没能写入配置（{p}）：已回滚到刚才的配色，这次改动没有生效。")
        } else {
            format!("配色没能写入配置（{p}）：已回滚到刚才的配色，这次改动没有生效。{detail}")
        }
    } else {
        let p = path.unwrap_or("config.json");
        if detail.is_empty() {
            format!("The palette could not be written to {p}. Your previous colors were restored; nothing changed.")
        } else {
            format!("The palette could not be written to {p}. Your previous colors were restored; nothing changed. {detail}")
        }
    }
}

// ==================================================================== 命中矩形（无头测试/截图脚本读取）

#[derive(Clone, Debug)]
pub struct AppearanceHits {
    pub presets: [Rect; 6],
    pub modes: [Rect; 2],
    pub swatches: [Rect; 4],
    pub hex: [Rect; 4],
    pub apply_custom: Rect,
    pub picker: Option<Rect>,
    pub preview: Rect,
    pub tray: Rect,
}

impl Default for AppearanceHits {
    fn default() -> Self {
        Self {
            presets: [Rect::NOTHING; 6],
            modes: [Rect::NOTHING; 2],
            swatches: [Rect::NOTHING; 4],
            hex: [Rect::NOTHING; 4],
            apply_custom: Rect::NOTHING,
            picker: None,
            preview: Rect::NOTHING,
            tray: Rect::NOTHING,
        }
    }
}

/// 取最近一帧外观页的命中矩形（未画过返回 None）。
pub fn hits(ctx: &egui::Context) -> Option<AppearanceHits> {
    ctx.data(|d| d.get_temp::<AppearanceHits>(Id::new(HITS_ID)))
}

/// 拾色浮层是否开着（prefs 外壳据此让 Esc 先关浮层而不是关整个设置）。
pub fn picker_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Draft>(Id::new(DRAFT_ID)).map(|d| d.picker.is_some()).unwrap_or(false))
}

/// 关闭设置/恢复默认时清掉草稿与命中缓存。
pub fn clear_state(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove::<Draft>(Id::new(DRAFT_ID));
        d.remove::<AppearanceHits>(Id::new(HITS_ID));
    });
}
// ==================================================================== 绘制：预设色卡 / 小样张

fn font_prop(px: f32) -> FontId {
    FontId::new(px, FontFamily::Proportional)
}

fn draw_elided(p: &egui::Painter, text: &str, font: FontId, color: Color32, pos: Pos2, max_w: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(8.0));
    let g = p.layout_job(job);
    p.galley(pos, g, color);
}

/// 色卡列数：托盘可用宽 ≥420 用 2 列，否则 1 列（很窄的窗不挤）。
fn tray_columns(avail_w: f32) -> usize {
    if avail_w >= 420.0 {
        2
    } else {
        1
    }
}

fn tray_height(avail_w: f32) -> f32 {
    let cols = tray_columns(avail_w);
    let rows = (6 + cols - 1) / cols;
    TRAY_PAD * 2.0 + rows as f32 * CARD_H + (rows as f32 - 1.0).max(0.0) * GRID_GAP
}

/// 在一张预设色卡的纸页 `sheet` 上画：名字（已选加「● 使用中」）、气质一句（最多三行）、
/// 左下「侧栏 + 纸面 + 正文」小窗、右下 surface_2 托盘里的四色块。全部用 `pal`（该预设自己的派生色）。
fn paint_card_sheet(p: &egui::Painter, sheet: Rect, preset: &theme::ThemePreset, pal: &Pal, zh: bool, selected: bool) {
    let paper = pal.paper;
    let ink = pal.ink;
    let dim = pal.ink_dim;
    p.rect_filled(sheet, egui::Rounding::same(theme::RADIUS_SMALL), paper);
    let inner = sheet.shrink(CARD_PAD);
    let inner_w = inner.width().max(40.0);
    let name_font = font_prop(14.0);
    let (name, blurb) = if zh { (preset.name_zh, preset.blurb_zh) } else { (preset.name_en, preset.blurb_en) };
    let marker = if zh { "● 使用中" } else { "● In use" };
    let mut name_max = inner_w;
    if selected {
        let mg = p.layout_no_wrap(marker.to_string(), font_prop(11.0), pal.accent);
        let mw = mg.size().x;
        p.galley(
            Pos2::new(inner.right() - mw, inner.top() + (18.0 - mg.size().y) * 0.5),
            mg,
            pal.accent,
        );
        name_max = (inner_w - mw - 6.0).max(24.0);
    }
    draw_elided(p, name, name_font, ink, inner.min, name_max);
    // 气质一句：字色 ink_dim（护栏保证在 paper 上 ≥4.5）；裁到固定两/三行的高度，不越过卡底。
    let blurb_pos = Pos2::new(inner.left(), inner.top() + 22.0);
    let bg = p.layout(blurb.to_string(), font_prop(11.5), dim, inner_w);
    let clip = Rect::from_min_size(blurb_pos, Vec2::new(inner_w, BLURB_H));
    p.with_clip_rect(clip).galley(blurb_pos, bg, dim);

    // 底部一行：左小窗（104×28），右四色托盘（86×26）
    let bottom_y = inner.bottom() - 28.0;
    let sample = Rect::from_min_size(Pos2::new(inner.left(), bottom_y), Vec2::new(104.0, 28.0));
    p.rect_filled(sample, egui::Rounding::same(theme::RADIUS_SMALL), pal.sidebar);
    let page = Rect::from_min_max(Pos2::new(sample.left() + 12.0, sample.top()), sample.max);
    p.rect_filled(page, egui::Rounding::same(theme::RADIUS_SMALL), paper);
    let body = if zh { "正文" } else { "Body" };
    let g = p.layout_no_wrap(body.to_string(), font_prop(10.5), ink);
    let tx = page.left() + 5.0;
    let ty = page.center().y - g.size().y * 0.5;
    p.galley(Pos2::new(tx, ty), g.clone(), ink);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(tx + g.size().x + 1.5, page.center().y - 4.5), Vec2::new(1.5, 9.0)),
        egui::Rounding::same(0.75),
        pal.caret,
    );

    let chips_tray = Rect::from_min_size(Pos2::new(inner.right() - 86.0, bottom_y + 1.0), Vec2::new(86.0, 26.0));
    p.rect_filled(chips_tray, egui::Rounding::same(theme::RADIUS_SMALL), pal.surface_2);
    let colors = [pal.paper, pal.ink, pal.accent, pal.danger];
    for (i, c) in colors.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(chips_tray.left() + 6.0 + i as f32 * 20.0, chips_tray.center().y - 7.0),
            Vec2::splat(14.0),
        );
        p.rect_filled(r, egui::Rounding::same(3.0), *c);
    }
}

/// 纸样盘：`theme::chrome()` 托底，六张色卡按列排。返回被点击的预设 id（本帧）。
fn paint_tray(
    ui: &egui::Ui,
    tray: Rect,
    mode: Mode,
    zh: bool,
    hits: &mut AppearanceHits,
) -> Option<&'static str> {
    let p = ui.painter().clone();
    p.rect_filled(tray, egui::Rounding::same(theme::RADIUS_CARD), theme::chrome());
    let cols = tray_columns(tray.width());
    let cw = ((tray.width() - TRAY_PAD * 2.0 - (cols as f32 - 1.0) * GRID_GAP) / cols as f32).max(120.0);
    let mut clicked = None;
    for (i, preset) in theme::presets().iter().take(6).enumerate() {
        let row = i / cols;
        let col = i % cols;
        let slot = Rect::from_min_size(
            Pos2::new(
                tray.left() + TRAY_PAD + col as f32 * (cw + GRID_GAP),
                tray.top() + TRAY_PAD + row as f32 * (CARD_H + GRID_GAP),
            ),
            Vec2::new(cw, CARD_H),
        );
        hits.presets[i] = slot;
        let selected = theme::preset_id() == preset.id;
        let spec = preset.spec(mode);
        let hx = spec.to_hex();
        let (name, blurb) = if zh { (preset.name_zh, preset.blurb_zh) } else { (preset.name_en, preset.blurb_en) };
        let a11y_name = if zh { format!("{name}：{blurb}") } else { format!("{name}: {blurb}") };
        let a11y_desc = format!(
            "paper {} · ink {} · accent {} · alert {}",
            hx[0], hx[1], hx[2], hx[3]
        );
        let id = Id::new(("f43_appearance_preset", preset.id));
        let resp = a11y::interact_with(ui, slot, id, Sense::click(), Role::RadioButton, a11y_name, |b| {
            b.set_selected(selected);
            b.set_toggled(if selected { Toggled::True } else { Toggled::False });
            b.set_description(a11y_desc);
        });
        // 外槽状态层：Rest 融进 chrome 托盘；Hover 中性加深 7%、Pressed 13%；键盘 Focus accent_wash + 左条；选中 accent_sel。
        let fill = kit::state_tint_sel(theme::chrome(), &resp, selected);
        p.rect_filled(slot, egui::Rounding::same(theme::RADIUS_CARD), fill);
        if resp.has_focus() {
            kit::focus_bar(&p, slot);
        }
        let pal = Pal::derive(spec, mode);
        paint_card_sheet(&p, slot.shrink(SHEET_INSET), preset, &pal, zh, selected);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if kit::activated(ui, &resp) {
            clicked = Some(preset.id);
        }
    }
    clicked
}

/// 实时小样张：全部用 `pal`（候选配色）字段；静态展示、不分配任何可交互控件。
fn paint_preview(p: &egui::Painter, outer: Rect, pal: &Pal, zh: bool) {
    p.rect_filled(outer, egui::Rounding::same(theme::RADIUS_CARD), theme::surface_2());
    let s = outer.shrink(PREVIEW_INSET);
    p.rect_filled(s, egui::Rounding::same(theme::RADIUS_SMALL), pal.paper);
    let x0 = s.left() + 12.0;
    let right = s.right() - 12.0;
    let w = (right - x0).max(40.0);
    let mut y = s.top() + 12.0;

    // ①② 标题、正文（第二句底下垫 selection_wash，字仍看得清）、次要信息
    let title = if zh { "雨夜校稿" } else { "Night proofing" };
    let tg = p.layout_no_wrap(title.to_string(), font_prop(15.0), pal.ink);
    p.galley(Pos2::new(x0, y), tg.clone(), pal.ink);
    y += tg.size().y + 4.0;
    let (l1, l2) = if zh { ("纸很安静，", "墨在灯下慢慢干。") } else { ("The paper is quiet.", "Ink dries slowly.") };
    let g1 = p.layout_no_wrap(l1.to_string(), font_prop(12.5), pal.ink);
    p.galley(Pos2::new(x0, y), g1.clone(), pal.ink);
    y += g1.size().y + 2.0;
    let g2 = p.layout_no_wrap(l2.to_string(), font_prop(12.5), pal.ink);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(x0 - 2.0, y - 1.0), Vec2::new(g2.size().x + 4.0, g2.size().y + 2.0)),
        egui::Rounding::same(3.0),
        pal.selection_wash,
    );
    p.galley(Pos2::new(x0, y), g2.clone(), pal.ink);
    y += g2.size().y + 6.0;
    let meta = if zh { "第 2 稿 · 1,280 字" } else { "Draft 2 · 1,280 words" };
    let mg = p.layout_no_wrap(meta.to_string(), font_prop(11.0), pal.ink_dim);
    p.galley(Pos2::new(x0, y), mg.clone(), pal.ink_dim);
    y += mg.size().y + 10.0;

    // ③ 选中行 + 进度：accent_sel 淡底 + accent 左条 + 墨字
    let row = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 26.0));
    p.rect_filled(row, egui::Rounding::same(theme::RADIUS_SMALL), pal.accent_sel);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(row.left() + 4.0, row.center().y - 8.0), Vec2::new(2.0, 16.0)),
        egui::Rounding::same(1.0),
        pal.accent,
    );
    let row_title = if zh { "第三章 · 雨夜" } else { "Ch. 3 · Rainy Night" };
    p.text(Pos2::new(row.left() + 13.0, row.center().y), Align2::LEFT_CENTER, row_title, font_prop(12.0), pal.ink);
    p.text(Pos2::new(row.right() - 8.0, row.center().y), Align2::RIGHT_CENTER, "86%", font_prop(11.0), pal.ink_dim);
    y += 26.0 + 6.0;
    let track = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 4.0));
    p.rect_filled(track, egui::Rounding::same(2.0), pal.surface_2);
    let fill = Rect::from_min_size(track.min, Vec2::new((w * 0.86).max(4.0), 4.0));
    p.rect_filled(fill, egui::Rounding::same(2.0), pal.accent);
    y += 4.0 + 12.0;

    // ④ 墨印主按钮 + surface_2 次按钮（只展示）
    let bf = font_prop(12.0);
    let pri = if zh { "保存手稿" } else { "Save" };
    let sec = if zh { "导出副本" } else { "Export" };
    let pw = (p.layout_no_wrap(pri.to_string(), bf.clone(), pal.paper).size().x + 24.0).max(76.0);
    let sw = (p.layout_no_wrap(sec.to_string(), bf.clone(), pal.ink).size().x + 24.0).max(76.0);
    let pri_r = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(pw, 28.0));
    p.rect_filled(pri_r, egui::Rounding::same(theme::RADIUS_SMALL), pal.ink);
    p.text(pri_r.center(), Align2::CENTER_CENTER, pri, bf.clone(), pal.paper);
    let sec_r = Rect::from_min_size(Pos2::new(pri_r.right() + 8.0, y), Vec2::new(sw, 28.0));
    p.rect_filled(sec_r, egui::Rounding::same(theme::RADIUS_SMALL), pal.surface_2);
    p.text(sec_r.center(), Align2::CENTER_CENTER, sec, bf, pal.ink);
    y += 28.0 + 10.0;

    // ⑤ 墨池：surface_2 无框 + ink_faint 占位 + accent 光标
    let pool = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 28.0));
    p.rect_filled(pool, egui::Rounding::same(theme::RADIUS_SMALL), pal.surface_2);
    let ph = if zh { "搜索手稿…" } else { "Search drafts…" };
    let hg = p.layout_no_wrap(ph.to_string(), font_prop(11.5), pal.ink_faint);
    let hx = pool.left() + 9.0;
    p.galley(Pos2::new(hx, pool.center().y - hg.size().y * 0.5), hg.clone(), pal.ink_faint);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(hx + hg.size().x + 2.0, pool.center().y - 7.0), Vec2::new(1.5, 14.0)),
        egui::Rounding::same(0.75),
        pal.caret,
    );
    y += 28.0 + 12.0;

    // ⑥ 复选块（未选浅面 / 已选 accent 实心 + paper 勾）+ 标签
    let bx = 16.0;
    let un = Rect::from_min_size(Pos2::new(x0, y), Vec2::splat(bx));
    p.rect_filled(un, egui::Rounding::same(3.0), pal.surface_2);
    let un_lbl = if zh { "仅本章" } else { "This chapter" };
    let ug = p.layout_no_wrap(un_lbl.to_string(), font_prop(11.0), pal.ink_dim);
    p.galley(Pos2::new(un.right() + 5.0, un.center().y - ug.size().y * 0.5), ug.clone(), pal.ink_dim);
    let ck = Rect::from_min_size(Pos2::new(un.right() + 5.0 + ug.size().x + 12.0, y), Vec2::splat(bx));
    p.rect_filled(ck, egui::Rounding::same(3.0), pal.accent);
    let tick = egui::Stroke::new(1.6_f32, pal.paper);
    p.line_segment([Pos2::new(ck.left() + bx * 0.22, ck.top() + bx * 0.52), Pos2::new(ck.left() + bx * 0.43, ck.top() + bx * 0.73)], tick);
    p.line_segment([Pos2::new(ck.left() + bx * 0.43, ck.top() + bx * 0.73), Pos2::new(ck.left() + bx * 0.79, ck.top() + bx * 0.28)], tick);
    let ck_lbl = if zh { "定稿" } else { "Final" };
    let cg = p.layout_no_wrap(ck_lbl.to_string(), font_prop(11.0), pal.ink);
    p.galley(Pos2::new(ck.right() + 5.0, ck.center().y - cg.size().y * 0.5), cg.clone(), pal.ink);
    // 标签胶囊（靠右，放不下就省，不挤主信息）
    let tag = if zh { "草稿" } else { "Draft" };
    let tg2 = p.layout_no_wrap(tag.to_string(), font_prop(11.0), pal.ink_dim);
    let pill_w = tg2.size().x + 16.0;
    let pill_x = right - pill_w;
    let content_end = ck.right() + 5.0 + cg.size().x;
    if pill_x >= content_end + 8.0 {
        let pill = Rect::from_min_size(Pos2::new(pill_x, un.center().y - 10.0), Vec2::new(pill_w, 20.0));
        p.rect_filled(pill, egui::Rounding::same(4.0), pal.surface_2);
        p.galley(Pos2::new(pill.left() + 8.0, pill.center().y - tg2.size().y * 0.5), tg2, pal.ink_dim);
    }
    y += bx + 14.0;

    // ⑦ 朱批：alert_wash 淡底 + alert 字，只给错误说明
    let alert = if zh { "引文出处找不到，请核对第 12 行。" } else { "Citation not found — check line 12." };
    let ag = p.layout(alert.to_string(), font_prop(11.5), pal.danger, (w - 20.0).max(40.0));
    let bh = ag.size().y + 12.0;
    let block = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, bh));
    p.rect_filled(block, egui::Rounding::same(theme::RADIUS_SMALL), pal.alert_wash);
    p.galley(Pos2::new(block.left() + 10.0, block.top() + 6.0), ag, pal.danger);
}
// ==================================================================== 事务：即时生效 + 失败回滚

fn runtime_apply(ctx: &egui::Context) {
    theme::apply(ctx);
    crate::win::set_border_color("lumen");
    ctx.request_repaint();
}

fn restore_runtime(mode: Mode, preset_id: &str, custom: Option<ThemeSpec>, ctx: &egui::Context) {
    theme::set_mode(mode);
    if let Some(c) = custom {
        let _ = theme::set_custom(c);
    } else {
        let _ = theme::set_preset(preset_id);
    }
    runtime_apply(ctx);
}

fn rollback(app: &mut LumenApp, ctx: &egui::Context, old_cfg: crate::config::Config, old_mode: Mode, old_pid: &str, old_custom: Option<ThemeSpec>) {
    app.config = old_cfg;
    restore_runtime(old_mode, old_pid, old_custom, ctx);
}

/// 选预设：全局即时换肤 + 写 config.theme_preset、清 theme_custom；写盘失败则**配置与运行时都回滚**并返回错误摘要。
fn commit_preset(app: &mut LumenApp, ctx: &egui::Context, id: &str) -> Result<(), String> {
    let old_cfg = app.config.clone();
    let old_mode = theme::mode();
    let old_pid = theme::preset_id();
    let old_custom = theme::custom_spec();
    if !theme::set_preset(id) {
        return Err(format!("unknown preset: {id}"));
    }
    app.config.theme_preset = id.to_string();
    app.config.theme_custom = None;
    runtime_apply(ctx);
    if app.persist_config() {
        Ok(())
    } else {
        let detail = app.last_error.clone().unwrap_or_default();
        rollback(app, ctx, old_cfg, old_mode, old_pid, old_custom);
        Err(detail)
    }
}

/// 切明暗：只影响预设（自定义四色同一组，不随 mode 变）。失败回滚 config.theme 与运行时。
fn commit_mode(app: &mut LumenApp, ctx: &egui::Context, m: Mode) -> Result<(), String> {
    let old_cfg = app.config.clone();
    let old_mode = theme::mode();
    let old_pid = theme::preset_id();
    let old_custom = theme::custom_spec();
    theme::set_mode(m);
    app.config.theme = m.as_str().to_string();
    runtime_apply(ctx);
    if app.persist_config() {
        Ok(())
    } else {
        let detail = app.last_error.clone().unwrap_or_default();
        rollback(app, ctx, old_cfg, old_mode, old_pid, old_custom);
        Err(detail)
    }
}

/// 提交自定义四色：`set_custom(raw)` 内部先校验并在不达标时采用修正候选；config 存**生效值**（不是 raw）。
/// 写盘失败则回滚运行时 + config，返回错误摘要。
fn commit_custom(app: &mut LumenApp, ctx: &egui::Context, raw: ThemeSpec) -> Result<ThemeSpec, String> {
    let old_cfg = app.config.clone();
    let old_mode = theme::mode();
    let old_pid = theme::preset_id();
    let old_custom = theme::custom_spec();
    let _check = theme::set_custom(raw);
    let eff = theme::current_spec();
    app.config.theme_custom = Some(crate::config::ThemeCustom::from_spec(eff));
    runtime_apply(ctx);
    if app.persist_config() {
        Ok(eff)
    } else {
        let detail = app.last_error.clone().unwrap_or_default();
        rollback(app, ctx, old_cfg, old_mode, old_pid, old_custom);
        Err(detail)
    }
}

#[derive(Clone, Copy)]
enum Act {
    Preset(&'static str),
    Mode(Mode),
    CommitCustom,
}

// ==================================================================== 绘制：整页

/// 画「外观」页（由 `ui::prefs::draw_prefs` 在设置外壳的内容滚动区里调用）。
/// `inner_w` 是内容可用宽；所有颜色来自 theme 角色或局部 `Pal`，无字面色。
pub fn draw_page(ui: &mut egui::Ui, app: &mut LumenApp, ctx: &egui::Context, zh: bool, inner_w: f32) {
    let mut hits = AppearanceHits::default();
    let mut draft = ctx.data(|d| d.get_temp::<Draft>(Id::new(DRAFT_ID))).unwrap_or_else(Draft::fresh);
    let mode_now = theme::mode();
    let mut explicit: Option<Act> = None;
    let mut blur_commit = false;
    let mut close_commit = false;
    let mut swatch_click: Option<usize> = None;
    let p = ui.painter().clone();
    let surface = theme::surface();

    // ---------------- 明暗：两个互斥胶囊（kit；浅/深仍各有各的预设四色） ----------------
    let (_, mode_row) = ui.allocate_space(Vec2::new(inner_w, 28.0));
    let mode_caption = if zh { "明暗" } else { "Light & dark" };
    let cap_font = font_prop(12.0);
    let cap_g = p.layout_no_wrap(mode_caption.to_string(), cap_font.clone(), theme::ink_dim());
    p.text(Pos2::new(mode_row.left(), mode_row.center().y), Align2::LEFT_CENTER, mode_caption, cap_font, theme::ink_dim());
    let mut mx = mode_row.left() + cap_g.size().x + 14.0;
    for (i, m) in [Mode::Light, Mode::Dark].into_iter().enumerate() {
        let label = match (i, zh) {
            (0, true) => "浅色",
            (0, false) => "Light",
            (1, true) => "深色",
            _ => "Dark",
        };
        let tw = p.layout_no_wrap(label.to_string(), font_prop(13.0), theme::ink()).size().x;
        let cw = (tw + kit::CAPSULE_DOT + kit::CAPSULE_DOT_GAP + 28.0).max(64.0);
        let rect = Rect::from_min_size(Pos2::new(mx, mode_row.top()), Vec2::new(cw, 28.0));
        hits.modes[i] = rect;
        let resp = kit::capsule(
            ui,
            rect,
            Id::new(("f43_appearance_mode", i)),
            label,
            mode_now == m,
            surface,
            true,
            Role::RadioButton,
            label,
        );
        if kit::activated(ui, &resp) && mode_now != m {
            explicit = Some(Act::Mode(m));
        }
        mx += cw + 8.0;
    }
    ui.add_space(8.0);

    // ---------------- 主区：纸样盘（左/上） + 实时小样张（右/下） ----------------
    let eval0 = evaluate_draft(&draft.hex, mode_now, draft.last_good);
    let preview_pal = Pal::derive(eval0.effective, mode_now);
    let wide = inner_w >= 760.0;
    if wide {
        let left_w = (inner_w - PREVIEW_W - 16.0).max(240.0);
        let tray_h = tray_height(left_w);
        let row_h = tray_h.max(PREVIEW_H);
        let (_, row) = ui.allocate_space(Vec2::new(inner_w, row_h));
        let tray_rect = Rect::from_min_size(row.min, Vec2::new(left_w, tray_h));
        let preview_rect = Rect::from_min_size(Pos2::new(row.left() + left_w + 16.0, row.top()), Vec2::new(PREVIEW_W, PREVIEW_H));
        hits.tray = tray_rect;
        hits.preview = preview_rect;
        if let Some(id) = paint_tray(ui, tray_rect, mode_now, zh, &mut hits) {
            if explicit.is_none() {
                explicit = Some(Act::Preset(id));
            }
        }
        paint_preview(&p, preview_rect, &preview_pal, zh);
    } else {
        let tray_h = tray_height(inner_w);
        let (_, tray_rect) = ui.allocate_space(Vec2::new(inner_w, tray_h));
        hits.tray = tray_rect;
        if let Some(id) = paint_tray(ui, tray_rect, mode_now, zh, &mut hits) {
            if explicit.is_none() {
                explicit = Some(Act::Preset(id));
            }
        }
        ui.add_space(16.0);
        let (_, preview_rect) = ui.allocate_space(Vec2::new(inner_w, PREVIEW_H));
        hits.preview = preview_rect;
        paint_preview(&p, preview_rect, &preview_pal, zh);
    }

    // ---------------- 自定四色（装帧台） ----------------
    ui.add_space(24.0);
    let custom_active = theme::preset_id() == "custom";
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(if zh { "自定四色" } else { "Your own four" }).size(13.5).color(theme::ink()));
        if custom_active {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(if zh { "● 使用中 · 自定义" } else { "● In use · Custom" }).size(11.5).color(theme::accent()));
            });
        }
    });
    ui.add_space(2.0);
    let status_line = if custom_active {
        if zh {
            "这四支是你自己选的；其余颜色由它们算出来。浅色 / 深色共用这组自定义色。".to_string()
        } else {
            "These four are yours; every other color is derived from them. Light and dark share the same custom palette.".to_string()
        }
    } else {
        let cur = theme::preset_by_id(theme::preset_id());
        let nm = cur.map(|p| if zh { p.name_zh } else { p.name_en }).unwrap_or("");
        if zh {
            format!("改动任意一支颜色，就从「{nm}」切到自定义。")
        } else {
            format!("Change any of the four colors to leave \"{nm}\" for a custom palette.")
        }
    };
    ui.label(egui::RichText::new(status_line).size(11.5).color(theme::ink_dim()));
    ui.add_space(10.0);

    let cols = if inner_w >= 560.0 { 2usize } else { 1usize };
    let cell_w = ((inner_w - CELL_COL_GAP * (cols as f32 - 1.0)) / cols as f32).max(120.0);
    let rows = (4 + cols - 1) / cols;
    let grid_h = rows as f32 * CELL_H + (rows as f32 - 1.0) * CELL_ROW_GAP;
    // 先把整个四色格子的高度记进布局（ScrollArea 的内容高度才会包含它）；随后墨池用 ui.put 精确落位。
    let (_, grid) = ui.allocate_space(Vec2::new(inner_w, grid_h));
    let mut eval = eval0;
    let display_colors = [eval.effective.paper, eval.effective.ink, eval.effective.accent, eval.effective.alert];
    for i in 0..4 {
        let row = i / cols;
        let col = i % cols;
        let cell = Rect::from_min_size(
            Pos2::new(grid.left() + col as f32 * (cell_w + CELL_COL_GAP), grid.top() + row as f32 * (CELL_H + CELL_ROW_GAP)),
            Vec2::new(cell_w, CELL_H),
        );
        let swatch = Rect::from_min_size(Pos2::new(cell.left() + 2.0, cell.center().y - SWATCH * 0.5), Vec2::splat(SWATCH));
        let hex_rect = Rect::from_min_size(Pos2::new(cell.right() - HEX_W, cell.center().y - HEX_H * 0.5), Vec2::new(HEX_W, HEX_H));
        hits.swatches[i] = swatch;
        hits.hex[i] = hex_rect;
        let color = display_colors[i];
        let hex_now = theme::color_to_hex(color);
        let sw_name = if zh {
            format!("{}，当前 {}", role_name(i, true), hex_now)
        } else {
            format!("{} color, currently {}", role_name(i, false), hex_now)
        };
        let resp = a11y::interact_with(ui, swatch, Id::new(("f43_appearance_swatch", i)), Sense::click(), Role::Button, sw_name, |_| {});
        let st = kit::state_of(&resp, false);
        match st {
            kit::State::Hover | kit::State::Pressed => {
                p.rect_filled(swatch.expand(2.0), egui::Rounding::same(theme::RADIUS_SMALL + 2.0), kit::tint(surface, st));
            }
            kit::State::Focus => {
                let halo = swatch.expand(2.0);
                p.rect_filled(halo, egui::Rounding::same(theme::RADIUS_SMALL + 2.0), theme::accent_wash());
                kit::focus_bar(&p, halo);
            }
            _ => {}
        }
        p.rect_filled(swatch, egui::Rounding::same(theme::RADIUS_SMALL), color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if kit::activated(ui, &resp) {
            swatch_click = Some(i);
        }
        // 中间：角色名 + 一句人话（可折行，裁到两行高）。
        let mid_x = swatch.right() + 10.0;
        let mid_w = (hex_rect.left() - 8.0 - mid_x).max(40.0);
        let ng = p.layout_no_wrap(role_name(i, zh).to_string(), font_prop(13.0), theme::ink());
        p.galley(Pos2::new(mid_x, cell.top() + 4.0), ng, theme::ink());
        let hint_pos = Pos2::new(mid_x, cell.top() + 23.0);
        let hg = p.layout(role_hint(i, zh).to_string(), font_prop(11.5), theme::ink_dim(), mid_w);
        let hint_clip = Rect::from_min_size(hint_pos, Vec2::new(mid_w, CELL_H - 25.0));
        p.with_clip_rect(hint_clip).galley(hint_pos, hg, theme::ink_dim());
        // 右：十六进制墨池（不合法时 alert_wash + 错误说明挂 a11y description）。
        let bad = eval.bad_field == Some(i);
        let err_text = if bad { syntax_message(i, zh) } else { String::new() };
        let a11y_hex = if zh {
            format!("{}的十六进制颜色", role_name(i, true))
        } else {
            format!("{} hex color", role_name(i, false))
        };
        let edit = kit::ink_pool(
            ui,
            hex_rect,
            &mut draft.hex[i],
            kit::Pool {
                id: Id::new(("f43_appearance_hex", i)),
                hint: "#RRGGBB",
                a11y: a11y_hex.as_str(),
                font: FontId::new(12.5, FontFamily::Monospace),
                enabled: true,
                invalid: bad,
                error: if bad { Some(err_text.as_str()) } else { None },
            },
        );
        if edit.changed() {
            draft.touched[i] = true;
            draft.saved_note = None;
            draft.commit_error = None;
        }
        if edit.lost_focus() {
            blur_commit = true;
        }
    }
    // 在四个 hex 框之间用鼠标/Tab 换着改时，不要每失焦一次就提交一次中间状态；
    // 只有焦点真的离开这四格（或点「应用这四色」/ 收拾色盘）才提交。按 Enter 时单行框会交还焦点，照常提交。
    if (0..4).any(|j| ctx.memory(|m| m.has_focus(Id::new(("f43_appearance_hex", j))))) {
        blur_commit = false;
    }
    eval = evaluate_draft(&draft.hex, mode_now, draft.last_good);
    if eval.valid {
        draft.last_good = eval.effective;
    }

    // ---------------- 应用按钮 + 保存回执 ----------------
    ui.add_space(12.0);
    let (_, apply_row) = ui.allocate_space(Vec2::new(inner_w, 30.0));
    let apply_label = if zh { "应用这四色" } else { "Apply these four" };
    let apply_font = font_prop(12.5);
    let atw = p.layout_no_wrap(apply_label.to_string(), apply_font.clone(), theme::paper()).size().x;
    let abw = (atw + 32.0).max(116.0);
    let apply_rect = Rect::from_min_size(Pos2::new(apply_row.left(), apply_row.top() + 1.0), Vec2::new(abw, 28.0));
    hits.apply_custom = apply_rect;
    let aresp = kit::button(
        ui,
        apply_rect,
        kit::Button {
            id: Id::new("f43_appearance_apply_custom"),
            label: apply_label,
            kind: kit::ButtonKind::Primary,
            on: surface,
            enabled: eval.valid,
            busy: None,
            a11y: apply_label,
            font: apply_font,
        },
    );
    if kit::activated(ui, &aresp) {
        explicit = Some(Act::CommitCustom);
    }
    if draft.saved_note == Some(true) && draft.commit_error.is_none() {
        p.text(
            Pos2::new(apply_row.right(), apply_row.center().y),
            Align2::RIGHT_CENTER,
            if zh { "已应用并记住" } else { "Applied and saved" },
            font_prop(11.5),
            theme::ink_dim(),
        );
    }

    // ---------------- 校验/写盘提示：只在有话要说时出现，不自动消失 ----------------
    if let Some(err) = &draft.commit_error {
        ui.add_space(10.0);
        kit::notice(ui, inner_w, err, kit::Tone::Error);
    }
    if let Some(bad) = eval.bad_field {
        ui.add_space(10.0);
        kit::notice(ui, inner_w, &syntax_message(bad, zh), kit::Tone::Error);
    } else if let Some(check) = &eval.check {
        let msgs = issue_messages(&check.issues, zh);
        if !msgs.is_empty() {
            ui.add_space(10.0);
            for (k, m) in msgs.iter().enumerate() {
                if k > 0 {
                    ui.add_space(6.0);
                }
                let tone = match m.level {
                    MsgLevel::Info => kit::Tone::Info,
                    MsgLevel::Warning => kit::Tone::Error,
                };
                kit::notice(ui, inner_w, &m.text, tone);
            }
        }
    }
    // ---------------- 拾色浮层、失焦/Enter/完成提交、写盘事务 ----------------
    let esc_for_picker = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty();
    if let Some(i) = swatch_click {
        if draft.picker == Some(i) {
            // 再点同一色块 = 收起并提交
            draft.picker = None;
            draft.picker_rect = None;
            close_commit = true;
        } else {
            // 打开 / 换一支：不把「失焦」误当成提交
            draft.picker = Some(i);
            draft.picker_rect = None;
            draft.picker_first = true;
            blur_commit = false;
            close_commit = false;
        }
    }
    if let Some(idx) = draft.picker {
        if esc_for_picker && !matches!(explicit, Some(Act::Preset(_)) | Some(Act::Mode(_))) {
            draft.picker = None;
            draft.picker_rect = None;
            close_commit = true;
        } else if !matches!(explicit, Some(Act::Preset(_)) | Some(Act::Mode(_))) {
            let swatch_rects = hits.swatches;
            let done = draw_picker(ctx, &swatch_rects, idx, &mut draft, zh, &mut hits);
            if done {
                draft.picker = None;
                draft.picker_rect = None;
                close_commit = true;
            }
        }
    }
    if matches!(explicit, Some(Act::Preset(_)) | Some(Act::Mode(_))) {
        draft.picker = None;
        draft.picker_rect = None;
        close_commit = false;
    }
    hits.picker = if draft.picker.is_some() { draft.picker_rect } else { None };

    let edited = draft.touched.iter().any(|t| *t);
    let action = match explicit {
        Some(a) => Some(a),
        // 失焦/回车/收拾色盘只在用户真的改过某一支时才提交；仅仅点进去看看、开一下色盘又关掉，不会把预设顶成自定义。
        None if (close_commit || blur_commit) && edited => Some(Act::CommitCustom),
        None => None,
    };
    let cfg_path = crate::config::Config::path().map(|p| p.display().to_string());
    let cfg_path_str = cfg_path.as_deref();
    match action {
        Some(Act::Preset(id)) => match commit_preset(app, ctx, id) {
            Ok(()) => {
                draft = Draft::from_theme(theme::current_spec());
                draft.saved_note = Some(true);
            }
            Err(detail) => {
                draft.saved_note = Some(false);
                draft.commit_error = Some(commit_failure_message(zh, cfg_path_str, &detail));
            }
        },
        Some(Act::Mode(m)) => {
            let was_custom = theme::preset_id() == "custom";
            match commit_mode(app, ctx, m) {
                Ok(()) => {
                    if !was_custom {
                        draft = Draft::from_theme(theme::current_spec());
                    }
                    draft.saved_note = Some(true);
                    draft.commit_error = None;
                }
                Err(detail) => {
                    draft.saved_note = Some(false);
                    draft.commit_error = Some(commit_failure_message(zh, cfg_path_str, &detail));
                }
            }
        }
        Some(Act::CommitCustom) => {
            if let Some(raw) = eval.parsed {
                match commit_custom(app, ctx, raw) {
                    Ok(eff) => {
                        draft.last_good = eff;
                        draft.touched = [false; 4];
                        draft.saved_note = Some(true);
                        draft.commit_error = None;
                        draft.picker = None;
                        draft.picker_rect = None;
                    }
                    Err(detail) => {
                        // 失败已回滚运行时与 config：草稿也回到当前生效配色，样张/色块不再展示未生效的候选。
                        let msg = commit_failure_message(zh, cfg_path_str, &detail);
                        draft = Draft::from_theme(theme::current_spec());
                        draft.saved_note = Some(false);
                        draft.commit_error = Some(msg);
                    }
                }
            }
            // 语法不合法：不调用 set_custom、不写盘；错误说明已经在上面常驻显示。
        }
        None => {}
    }
    hits.picker = if draft.picker.is_some() { draft.picker_rect } else { None };
    ctx.data_mut(|d| {
        d.insert_temp(Id::new(DRAFT_ID), draft.clone());
        d.insert_temp(Id::new(HITS_ID), hits.clone());
    });
}

/// egui 自带拾色盘（SV 方块 + 色相条 + 数值滑杆；无新依赖）。只改草稿 raw hex，不直接提交；
/// 点「完成」/ Esc / 再点同一色块时由调用方收起并走一次 `commit_custom`。返回 true = 用户点了完成。
fn draw_picker(
    ctx: &egui::Context,
    swatches: &[Rect; 4],
    idx: usize,
    draft: &mut Draft,
    zh: bool,
    hits: &mut AppearanceHits,
) -> bool {
    let anchor = swatches[idx];
    let base = theme::parse_hex(&draft.hex[idx]).unwrap_or(match idx {
        0 => draft.last_good.paper,
        1 => draft.last_good.ink,
        2 => draft.last_good.accent,
        _ => draft.last_good.alert,
    });
    let mut c = base;
    let mut done = false;
    let screen = ctx.screen_rect();
    let popup_w = 248.0_f32;
    let est_h = 352.0_f32;
    let x = (anchor.left() - 8.0).clamp(screen.left() + 8.0, (screen.right() - popup_w - 8.0).max(screen.left() + 8.0));
    let below = anchor.bottom() + 8.0;
    let y = if below + est_h > screen.bottom() - 8.0 {
        (anchor.top() - est_h - 8.0).max(screen.top() + 8.0)
    } else {
        below
    };
    let out = egui::Area::new(Id::new(("f43_appearance_picker", idx)))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .show(ctx, |ui| {
            egui::Frame::popup(&ctx.style())
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_style(crate::ui::prefs::themed_style(ctx));
                    ui.set_width(224.0);
                    a11y::region(ui, ui.max_rect(), Id::new(("f43_appearance_picker_region", idx)), Role::Dialog, if zh { "选择颜色" } else { "Pick a color" });
                    let title = if zh {
                        format!("{} · 拖动或输入，样张实时跟着变", role_name(idx, true))
                    } else {
                        format!("{} · drag or type; the proof follows live", role_name(idx, false))
                    };
                    ui.label(egui::RichText::new(title).size(11.5).color(theme::ink_dim()));
                    ui.add_space(4.0);
                    let changed = egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque);
                    if draft.picker_first {
                        // 第一帧只建立 egui 的颜色缓存；往返的 1/255 级舍入不算用户编辑（否则打开又 Esc 会把预设顶成自定义）。
                        draft.picker_first = false;
                    } else if changed {
                        draft.hex[idx] = theme::color_to_hex(c);
                        draft.touched[idx] = true;
                        draft.hex[idx].make_ascii_uppercase();
                        draft.saved_note = None;
                        draft.commit_error = None;
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(theme::color_to_hex(c))
                                .font(FontId::new(11.5, FontFamily::Monospace))
                                .color(theme::ink_dim()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let done_label = if zh { "完成" } else { "Done" };
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(72.0, 26.0), Sense::hover());
                            let b = kit::button(
                                ui,
                                rect,
                                kit::Button {
                                    id: Id::new("f43_appearance_picker_done"),
                                    label: done_label,
                                    kind: kit::ButtonKind::Secondary,
                                    on: theme::surface(),
                                    enabled: true,
                                    busy: None,
                                    a11y: if zh { "完成拾色" } else { "Done picking" },
                                    font: font_prop(12.0),
                                },
                            );
                            if kit::activated(ui, &b) {
                                done = true;
                            }
                        });
                    });
                });
        });
    let rect = out.response.rect;
    hits.picker = Some(rect);
    draft.picker_rect = Some(rect);
    done
}