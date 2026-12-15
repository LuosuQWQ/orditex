//! 状态栏 v3：纯文字，无胶囊、无分隔线（只吃到底栏那一行）
use eframe::egui::{self, Align2, Color32, Rect};

use crate::app::LumenApp;
use crate::i18n::{t, Key};
use crate::theme;
use crate::ui::a11y;
use crate::ui::kit;
use eframe::egui::accesskit::Role;
use lumen_core::TextBuffer;

/// 底栏这一帧的**热区与悬停状态**（UI-36/37；P3a 起含正中的写作统计）。
///
/// 为什么把状态暴露出来：底栏是全自绘的，用例没有控件表可读；截图脚本也靠它拿到
/// 精确坐标去 `PostMessage` 悬停。有了这份状态，"悬停底色画了没有""脏点压没压字"
/// 都能直接断言，不用做像素比对。
#[derive(Clone, Copy, Debug)]
pub struct StatusHits {
    /// P3a：整条底栏的矩形（`draw` 收到的那块）。统计段以 `bar.center().x` 为水平中心。
    pub bar: Rect,
    /// 左侧那串（`1:1  N 词  N 字符  Markdown`）实际占的矩形
    pub left_text: Rect,
    /// 右侧那串（`{档位}  UTF-8  {换行}  {缩放}%`）实际占的矩形
    pub right_text: Rect,
    pub mode: Option<Rect>,
    pub enc: Option<Rect>,
    pub eol: Option<Rect>,
    pub zoom: Option<Rect>,
    /// 脏点（只在 dirty 时 `Some`）
    pub dirty: Option<Rect>,
    /// 本帧指针悬停在哪个热区："mode"/"enc"/"eol"/"zoom"/"dirty"/"stats"
    pub hover: Option<&'static str>,
    /// 悬停底色：`dirty`/右串沿用 `theme::hover()`；`stats` 是 kit 中性墨（`kit::tint(sidebar, Hover)`）
    pub hover_fill: Option<Color32>,
    /// 悬停提示文案（一行）
    pub hover_hint: Option<&'static str>,
    /// F-25：「今日 320 / 1000 字」这段统计读数**文字**实际占的矩形（非工程 / 窄窗放不下 = None）
    pub stats: Option<Rect>,
    /// P3a：整段统计（文字 + 墨条 + 对称内边距）的**唯一可点热区**；降级只留文字时也跟着缩成文字区。
    /// 非工程 / 窄窗整段放不下 = None（此时不画、不注册按钮、不可点）。
    pub stats_zone: Option<Rect>,
    /// F-25：今日进度条的底槽（`theme::surface_2()`，无描边；没设日目标 / 只留文字 = None）
    pub stats_bar: Option<Rect>,
    /// F-25：今日进度条的已填部分（`theme::accent()` 实心块；0 字 = None）
    pub stats_fill: Option<Rect>,
}

impl Default for StatusHits {
    fn default() -> Self {
        Self {
            bar: Rect::NOTHING,
            left_text: Rect::NOTHING,
            right_text: Rect::NOTHING,
            mode: None,
            enc: None,
            eol: None,
            zoom: None,
            dirty: None,
            hover: None,
            hover_fill: None,
            hover_hint: None,
            stats: None,
            stats_zone: None,
            stats_bar: None,
            stats_fill: None,
        }
    }
}

impl StatusHits {
    /// 按名字取热区（用例/截图脚本共用一份名字）
    pub fn get(&self, id: &str) -> Option<Rect> {
        match id {
            "mode" => self.mode,
            "enc" => self.enc,
            "eol" => self.eol,
            "zoom" => self.zoom,
            "dirty" => self.dirty,
            "stats" => self.stats_zone,
            _ => None,
        }
    }
}

/// 脏点的悬停提示（用户原话："不知道是什么"，所以要写清楚是什么、点了会怎样）
pub fn dirty_hint(zh: bool) -> &'static str {
    if zh {
        "未保存的改动 · 点击保存"
    } else {
        "Unsaved changes · click to save"
    }
}

/// P3a：底栏统计段的按钮身份（`a11y::interact` 的 Id；键盘/读屏用例可以用它请求焦点）
pub const STATS_ID: &str = "status_stats";

/// P3a：统计段的点击提示（一行；tooltip 与 `StatusHits::hover_hint` 共用）
pub fn stats_hint(zh: bool) -> &'static str {
    if zh {
        "查看写作统计"
    } else {
        "View writing stats"
    }
}

// ---- P3a 统计段排版常量（只影响这段；其余底栏文字的位置/字号不动）----

/// 热区在文字/墨条两侧各留的内边距（左右对称 → 热区中心 == 可见组中心）
pub const STATS_PAD_X: f32 = 8.0;
/// 热区高度（底栏高 26，上下各让 3）
pub const STATS_HOT_H: f32 = 20.0;
/// 热区边沿到左串文字 / 右串文字 / 脏点悬停块的最小净距
pub const STATS_CLEAR: f32 = 6.0;
/// 文字读数矩形高（沿用 F-25）
pub const STATS_TEXT_H: f32 = 18.0;
/// 墨条：56 × 3.5pt，圆角 1.75，accent 实心填充 / surface_2 底（沿用 F-25）
pub const STATS_BAR_W: f32 = 56.0;
pub const STATS_BAR_H: f32 = 3.5;
/// 文字到墨条的间距
pub const STATS_BAR_GAP: f32 = 10.0;

/// P3a：统计段在给定可用区间里怎么放（纯几何，配色/命中/绘制不在这里）。
///
/// - `band = (left_limit, right_limit)`：热区左右边沿允许落到的最外位置（已经扣掉相邻文字/脏点的净距）；
/// - `center_x`：底栏水平中心；
/// - `seg_w`：读数文字宽；`wants_bar`：有日目标（想画墨条）。
///
/// 降级顺序（docs/45 §2/§4：正中常显；紧张时先舍条、再让位/省略，绝不重叠）：
/// 1. **整组居中**：文字 + 墨条 + 对称内边距塞得进 `[left_limit, right_limit]` → 组中心 = 底栏中心；
/// 2. **只留文字居中**：整组放不下（或本来就没目标）→ 舍掉墨条，文字热区仍以底栏中心居中；
/// 3. **只留文字让位**：正中心也放不下 → 在左右障碍之间那条**空带里居中**（靠边但仍是带内对称、不压任何一侧）；
/// 4. **整段省略**：空带连文字热区都放不下 → 返回 `None`（不画半截、不可点、不留空热区）。
///
/// 返回 `(热区, 是否带墨条)`；文字从 `热区.center().x - 组宽/2` 起画。
pub fn layout_stats(center_x: f32, center_y: f32, left_limit: f32, right_limit: f32, seg_w: f32, wants_bar: bool) -> Option<(Rect, bool)> {
    let zone = |group_w: f32, center: f32| -> Rect {
        Rect::from_min_size(
            egui::pos2(center - group_w * 0.5 - STATS_PAD_X, center_y - STATS_HOT_H * 0.5),
            egui::Vec2::new(group_w + 2.0 * STATS_PAD_X, STATS_HOT_H),
        )
    };
    let centered = |group_w: f32| -> Option<Rect> {
        let r = zone(group_w, center_x);
        (r.left() >= left_limit && r.right() <= right_limit).then_some(r)
    };
    // 1. 有目标：先试「文字 + 墨条」整组居中
    if wants_bar {
        let group_w = seg_w + STATS_BAR_GAP + STATS_BAR_W;
        if let Some(r) = centered(group_w) {
            return Some((r, true));
        }
    }
    // 2. 只留文字，仍以底栏中心居中（无目标时这是首选；有目标但整组放不下时是第一次降级）
    if let Some(r) = centered(seg_w) {
        return Some((r, false));
    }
    // 3. 正中心放不下：在左右障碍之间的空带里居中（让位，不越界）
    let band = right_limit - left_limit;
    let zw = seg_w + 2.0 * STATS_PAD_X;
    if band > 0.0 && zw <= band {
        return Some((zone(seg_w, left_limit + band * 0.5), false));
    }
    // 4. 连一段文字都放不下：整段省略
    None
}

pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut LumenApp) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::Rounding::ZERO, theme::sidebar());

    let doc = app.doc();
    let (line, col) = doc.line_col();
    let chars = doc.buffer.len_chars();
    let wc = doc.word_count();
    // 大文件不逐字统计，显示 —
    let words = if wc == 0 && doc.buffer.len_bytes() > (2 << 20) {
        "—".to_string()
    } else {
        wc.to_string()
    };
    let format = doc
        .path
        .as_ref()
        .map(|p| lumen_core::DocFormat::from_path(p).label().to_string())
        .unwrap_or_else(|| "Markdown".to_string());
    let dirty = doc.dirty;
    let lang = app.lang;

    // 正文节点：编辑区整块是自绘的（`painter.text` 逐行画 + 一个 `ui.interact`），
    // 逐行文本本该由 `editor.rs` 自己登记——那份文件这轮在别人手里，不能碰。
    // 先在这里把"这份文档的正文"登记出来：名字用首行、描述用光标位置，
    // 读屏器至少能念清楚正在写的是哪份文档、光标停在哪。
    // 边界取"状态栏以上整块中央区"：精确的 `editor_rect` 在 `app.rs` 里算，同样碰不得。
    {
        let full = ui.max_rect();
        let body_rect = Rect::from_min_max(full.min, egui::pos2(full.right(), rect.top()));
        let first_line = doc.buffer.line(1).to_string();
        a11y::region_with(
            ui,
            body_rect,
            egui::Id::new("a11y_body"),
            Role::MultilineTextInput,
            first_line,
            |b| b.set_description(format!("{line}:{col}")),
        );
    }

    let font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let zh = lang == crate::i18n::Lang::Zh;
    // F-06：有选区时把「已选多少字/字符」也写进状态栏（光标处不只显示全文统计）
    let sel_txt = match doc.selection() {
        Some((a, b)) => {
            let text = doc.buffer.slice(a..b);
            let n = text.chars().count();
            if zh {
                format!("   已选 {n} 字符")
            } else {
                format!("   {n} selected")
            }
        }
        None => String::new(),
    };
    let left = format!(
        "{line}:{col}   {} {}   {} {}   {}{}",
        words,
        t(lang, Key::Words),
        chars,
        t(lang, Key::Chars),
        format,
        sel_txt
    );
    let mode = app.render_mode.label(zh);
    // 编码要显示**真实的**（`UTF-8` / `UTF-8 BOM` / `GBK` / `UTF-16 LE`…），
    // 以前这里写死 "UTF-8"，GBK 文档也这么说，用户对着状态栏没法判断保存会写成什么
    let enc = encoding_label(app.doc());
    let eol = if app.doc().eol_crlf { "CRLF" } else { "LF" };
    let zoom_txt = format!("{:.0}%", app.zoom * 100.0);
    // 只读文档在底栏明确标出来（pdf/epub 打开后不能改）
    let pages_txt = {
        let d = app.doc();
        if d.pages.is_empty() {
            String::new()
        } else if zh {
            format!("第 {}/{} 页   ", d.page + 1, d.pages.len())
        } else {
            format!("Page {}/{}   ", d.page + 1, d.pages.len())
        }
    };
    let ro = if app.doc().readonly {
        if zh {
            "只读   "
        } else {
            "Read-only   "
        }
    } else {
        ""
    };
    let prefix = format!("{ro}{pages_txt}");
    let sep = "   ";
    let right = format!("{prefix}{mode}{sep}{enc}{sep}{eol}{sep}{zoom_txt}");

    // 热区坐标**用同一份排版结果**推（同一个 painter / 同一个字体）。
    // 以前 eol 的热区是用"整串宽度 - 后缀宽度"倒推的，档位文案一变就整体偏几厘米（D-03）。
    let width_of = |s: &str| painter.layout_no_wrap(s.to_string(), font.clone(), theme::ink_faint()).size().x;
    let full_w = width_of(&right);
    let right_left = rect.right() - 12.0 - full_w;
    let x_mode = right_left + width_of(&prefix);
    let x_enc = right_left + width_of(&format!("{prefix}{mode}{sep}"));
    let x_eol = right_left + width_of(&format!("{prefix}{mode}{sep}{enc}{sep}"));
    let x_zoom = right_left + width_of(&format!("{prefix}{mode}{sep}{enc}{sep}{eol}{sep}"));
    let mode_w = width_of(mode);
    let enc_w = width_of(&enc);
    let eol_w = width_of(eol);
    let zoom_w = width_of(&zoom_txt);
    let left_w = width_of(&left);
    let day = app.stats_today();

    // ---- F-25 / P3a：写作统计（只在工程里显示；底栏正中的常显可点组）----
    // 旧实现贴在左串「Markdown」之后；P3a 按 docs/45 §2/§4 用户拍板移到**状态栏水平正中**。
    // 「今日 320 / 1000 字 ✓」+ 一条 56×3.5pt 墨条（accent 实心填充 / surface_2 底，无描边）。
    // 排版/降级规则全在 `layout_stats`：整组(文字+墨条)居中 → 只留文字居中 → 只留文字在空带内让位 → 整段省略；
    // 任何一档都不与左串、右串、脏点相叠。
    let cy = rect.center().y;
    let cx = rect.center().x;
    let left_text_right = rect.left() + 12.0 + left_w;

    // 脏点（UI-36）：仍贴在左串之后（原锚点）。统计居中后它属于左侧「文档状态」，不再跟着统计读数跑；
    // 统计段给它让出净距（见 `left_limit`）。候选位置先算：放不下就不画（沿用旧规则）。
    let dot_candidate = if dirty {
        Some(Rect::from_center_size(egui::pos2(left_text_right + 12.0, cy), egui::vec2(16.0, 16.0)))
    } else {
        None
    };
    let dot_shown = dot_candidate.filter(|dot| dot.left() >= left_text_right + 2.0 && dot.right() <= right_left - 2.0);

    let mut stats_text = String::new();
    let mut stats_a11y = String::new();
    let mut stats_progress: Option<(String, u32, u32)> = None;
    let mut stats_rect: Option<Rect> = None;
    let mut stats_zone_rect: Option<Rect> = None;
    let mut stats_bar_rect: Option<Rect> = None;
    let mut stats_fill_rect: Option<Rect> = None;
    if app.project.is_some() {
        if let Some(st) = app.stats_rt.store.as_ref() {
            let sum = st.summary(&day);
            let seg = if sum.daily_goal > 0 {
                if zh {
                    if sum.daily_met() {
                        format!("今日 {} / {} 字 ✓", sum.today_words, sum.daily_goal)
                    } else {
                        format!("今日 {} / {} 字", sum.today_words, sum.daily_goal)
                    }
                } else if sum.daily_met() {
                    format!("Today {} / {} words ✓", sum.today_words, sum.daily_goal)
                } else {
                    format!("Today {} / {} words", sum.today_words, sum.daily_goal)
                }
            } else if zh {
                format!("今日 {} 字", sum.today_words)
            } else {
                format!("Today {} words", sum.today_words)
            };
            // 读屏名字保留 F-25 的今日字数 / 日目标信息（英文界面同一含义）
            stats_a11y = if zh {
                format!(
                    "写作统计：今日已写 {} 字{}",
                    sum.today_words,
                    if sum.daily_goal > 0 { format!("，日目标 {} 字", sum.daily_goal) } else { String::new() }
                )
            } else {
                format!(
                    "Writing stats: {} words today{}",
                    sum.today_words,
                    if sum.daily_goal > 0 { format!(", daily goal {} words", sum.daily_goal) } else { String::new() }
                )
            };
            // 有日目标时另给读屏一条进度语义（ProgressIndicator + 数值）；名字避开面板里的「今日进度」，两者各归各的。
            if sum.daily_goal > 0 {
                let met = sum.daily_met();
                let name = if zh {
                    format!(
                        "写作进度：今日已写 {} 字 / 日目标 {} 字{}",
                        sum.today_words,
                        sum.daily_goal,
                        if met { "，已达成" } else { "" }
                    )
                } else {
                    format!(
                        "Writing progress: {} of {} words today{}",
                        sum.today_words,
                        sum.daily_goal,
                        if met { ", goal reached" } else { "" }
                    )
                };
                stats_progress = Some((name, sum.today_words, sum.daily_goal));
            }
            let seg_w = width_of(&seg);
            let wants_bar = sum.daily_goal > 0;
            // 统计热区左右允许到达的最外位置：
            // 左：左串之后（有脏点且画得出时，让到脏点悬停块 expand(2) 之外）；右：右串之前。各留 STATS_CLEAR 净距。
            let left_limit = match dot_shown {
                Some(dot) => dot.right() + 2.0 + STATS_CLEAR,
                None => left_text_right + STATS_CLEAR,
            };
            let right_limit = right_left - STATS_CLEAR;
            if let Some((zone, with_bar)) = layout_stats(cx, cy, left_limit, right_limit, seg_w, wants_bar) {
                let group_w = if with_bar { seg_w + STATS_BAR_GAP + STATS_BAR_W } else { seg_w };
                let group_left = zone.center().x - group_w * 0.5;
                stats_text = seg;
                stats_rect = Some(Rect::from_min_size(
                    egui::pos2(group_left, cy - STATS_TEXT_H * 0.5),
                    egui::Vec2::new(seg_w, STATS_TEXT_H),
                ));
                stats_zone_rect = Some(zone);
                if with_bar {
                    let bar_x = group_left + seg_w + STATS_BAR_GAP;
                    let track = Rect::from_min_size(
                        egui::pos2(bar_x, cy - STATS_BAR_H * 0.5),
                        egui::Vec2::new(STATS_BAR_W, STATS_BAR_H),
                    );
                    stats_bar_rect = Some(track);
                    if sum.today_words > 0 {
                        let fw = (STATS_BAR_W * sum.daily_ratio()).clamp(STATS_BAR_H, STATS_BAR_W);
                        stats_fill_rect = Some(Rect::from_min_size(track.min, egui::Vec2::new(fw, STATS_BAR_H)));
                    }
                }
            }
        }
    }
    let hot_rect = |x: f32, w: f32| {
        Rect::from_min_size(
            egui::pos2(x - 2.0, rect.center().y - 9.0),
            egui::Vec2::new(w + 4.0, 18.0),
        )
    };

    let status_hover = theme::hover();
    let mut hits = StatusHits {
        bar: rect,
        left_text: Rect::from_min_size(
            egui::pos2(rect.left() + 12.0, rect.center().y - 9.0),
            egui::Vec2::new(left_w, 18.0),
        ),
        right_text: Rect::from_min_size(
            egui::pos2(right_left, rect.center().y - 9.0),
            egui::Vec2::new(full_w, 18.0),
        ),
        ..Default::default()
    };
    hits.stats = stats_rect;
    hits.stats_zone = stats_zone_rect;
    hits.stats_bar = stats_bar_rect;
    hits.stats_fill = stats_fill_rect;

    // 热区的统一反馈（UI-37）：hover 底色（`theme::hover()`）+ 手型 + 一行提示。
    // 以前四处各写一段，档位/编码/行尾/缩放有的有、有的没有（用户："hover 没反应"）。
    let mark_hover = |hits: &mut StatusHits, id: &'static str, r: Rect, resp: &egui::Response, hint: &'static str| {
        if resp.hovered() {
            painter.rect_filled(r, egui::Rounding::same(4.0), status_hover);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            hits.hover = Some(id);
            hits.hover_fill = Some(status_hover);
            hits.hover_hint = Some(hint);
        }
    };

    // ---- 档位：点一下循环切（全显示 → 隐藏标记 → 仅当前行）----
    {
        let r = hot_rect(x_mode, mode_w);
        // 名字里带档位文字：读屏器不能只念"按钮"
        let resp = a11y::interact(
            ui,
            r,
            egui::Id::new("status_mode"),
            egui::Sense::click(),
            Role::Button,
            format!("{}：{mode}", if zh { "渲染档位" } else { "Render mode" }),
        );
        mark_hover(
            &mut hits,
            "mode",
            r,
            &resp,
            if zh {
                "渲染档位：全显示 / 隐藏标记 / 仅当前行"
            } else {
                "Render mode: all / hidden / cursor line"
            },
        );
        let resp = resp.on_hover_text(if zh { "渲染档位：全显示 / 隐藏标记 / 仅当前行" } else { "Render mode" });
        if resp.clicked() {
            app.cycle_render_mode();
        }
        hits.mode = Some(r);
    }

    // ---- 编码：点一下在 UTF-8 / UTF-8 BOM 之间切（别的编码点一下转成 UTF-8）----
    {
        let r = hot_rect(x_enc, enc_w);
        let resp = a11y::interact(
            ui,
            r,
            egui::Id::new("status_enc"),
            egui::Sense::click(),
            Role::Button,
            format!("{}：{enc}", if zh { "编码" } else { "Encoding" }),
        );
        mark_hover(
            &mut hits,
            "enc",
            r,
            &resp,
            if zh {
                "编码：UTF-8 / UTF-8 BOM（保存时按它写回）"
            } else {
                "Encoding: UTF-8 / UTF-8 BOM"
            },
        );
        let resp = resp.on_hover_text(if zh { "编码：UTF-8 / UTF-8 BOM（保存时按它写回）" } else { "Encoding" });
        if resp.clicked() {
            let d = app.doc_mut();
            if d.io.encoding.is_utf8() {
                d.io.had_bom = !d.io.had_bom;
                d.io.encoding = if d.io.had_bom {
                    lumen_store::TextEncoding::Utf8Bom
                } else {
                    lumen_store::TextEncoding::Utf8
                };
            } else {
                // 非 UTF-8（GBK/UTF-16）：点一下改成 UTF-8 写回，别让用户去猜
                d.io.encoding = lumen_store::TextEncoding::Utf8;
                d.io.had_bom = false;
            }
            d.dirty = true;
        }
        hits.enc = Some(r);
    }

    // ---- 行尾：CRLF / LF（保存时按它写回，见 Document::save）----
    {
        let r = hot_rect(x_eol, eol_w);
        let resp = a11y::interact(
            ui,
            r,
            egui::Id::new("status_eol"),
            egui::Sense::click(),
            Role::Button,
            format!("{}：{eol}", if zh { "行尾风格" } else { "Line endings" }),
        );
        mark_hover(
            &mut hits,
            "eol",
            r,
            &resp,
            if zh {
                "行尾风格：CRLF / LF（保存时按它写回）"
            } else {
                "Line endings: CRLF / LF"
            },
        );
        let resp = resp.on_hover_text(if zh { "行尾风格：CRLF / LF（保存时按它写回）" } else { "Line endings" });
        if resp.clicked() {
            app.doc_mut().eol_crlf = !app.doc().eol_crlf;
            app.doc_mut().dirty = true;
        }
        hits.eol = Some(r);
    }

    // ---- 缩放：左键换档，右键复位 100%（D-07）----
    {
        let r = hot_rect(x_zoom, zoom_w);
        let resp = a11y::interact(
            ui,
            r,
            egui::Id::new("status_zoom"),
            egui::Sense::click(),
            Role::Button,
            format!("{}：{zoom_txt}", if zh { "缩放" } else { "Zoom" }),
        );
        mark_hover(
            &mut hits,
            "zoom",
            r,
            &resp,
            if zh {
                "缩放：左键换档，右键复位 100%"
            } else {
                "Zoom: left-click steps, right-click resets to 100%"
            },
        );
        let resp = resp.on_hover_text(if zh { "缩放：左键换档，右键复位 100%" } else { "Zoom" });
        if resp.clicked() {
            const STEPS: [f32; 6] = [0.8, 1.0, 1.25, 1.5, 2.0, 3.0];
            app.zoom = *STEPS.iter().find(|v| **v > app.zoom + 0.001).unwrap_or(&STEPS[0]);
        }
        if resp.secondary_clicked() {
            app.zoom = 1.0;
        }
        hits.zoom = Some(r);
    }

    // 左右两串文字最后画：热区的悬停底色先铺，字压在上面才不会被盖
    painter.text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        left,
        font.clone(),
        theme::ink_faint(),
    );
    painter.text(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        Align2::RIGHT_CENTER,
        right,
        font,
        theme::ink_faint(),
    );

    // ---- F-25 / P3a：正中的统计段（文字 + 墨条），整段一个可点热区 ----
    // 画在左右两串文字之后，但热区与它们留有净距，不吃它们的悬停底色。
    // 交互：悬停/按下铺 kit 墨色托底（静止无底，不新增 accent 常驻面积）——
    //   Hover   = mix(sidebar, ink, 7%) 中性墨浅底 + 字向 ink 加深一档 + 手型 + tooltip；
    //   Pressed = mix(sidebar, ink, 13%)（不位移不缩放）。
    // 本控件不占键盘焦点（见下「键盘边界」），所以没有 Focus/Tab 态；accent 只出现在墨条进度填充里。
    // 最下层的墨条仍是 accent 实心进度 / surface_2 底槽，与状态无关。
    //
    // 键盘边界（I1）：状态栏是非模态 L0/L1 家具，不在 `ModalLayer` 列表里，键盘主人是编辑器；
    // 而 editor.rs 直接读原始事件。若这里用 `Sense::click()`（可取 Tab 焦点），egui 会把聚焦时的
    // Enter/Space 当 fake click 交给我们，**同一帧编辑器也已经把 Enter 敲成换行 / 把空格打进正文**。
    // 所以热区用 `click: true, focusable: false`：指针点击与读屏器 Default 动作都生效、有 Button 角色，
    // 但不占 Tab 焦点，从根上不给正文制造"激活统计却多了一个换行"的泄漏。
    // 等 I1 把非模态控件的键盘主人门控做好，再在这里接 focusable + Enter/Space。
    // 激活判定也显式排除键盘 fake click，只认「真指针点击」或「读屏器/辅助技术触发的 Default」。
    if let (Some(zone), Some(r)) = (stats_zone_rect, stats_rect) {
        let hint = stats_hint(zh);
        let sense = egui::Sense { click: true, drag: false, focusable: false };
        let resp = a11y::interact(ui, zone, egui::Id::new(STATS_ID), sense, Role::Button, stats_a11y.clone());
        let state = kit::state_of(&resp, false);
        let on = theme::sidebar(); // 底栏真正的底色（draw 开头 rect_filled 用的就是它）
        match state {
            kit::State::Hover | kit::State::Pressed => {
                painter.rect_filled(zone, egui::Rounding::same(theme::RADIUS_SMALL), kit::tint(on, state));
            }
            _ => {}
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            hits.hover = Some("stats");
            hits.hover_fill = Some(kit::tint(on, state));
            hits.hover_hint = Some(hint);
        }
        // 墨色状态：静止 ink_dim；悬停/按下向 ink 加深一档（A6）
        let fg = if state == kit::State::Rest { theme::ink_dim() } else { theme::ink() };
        painter.text(
            egui::pos2(r.left(), cy),
            Align2::LEFT_CENTER,
            stats_text.clone(),
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            fg,
        );
        if let Some(track) = stats_bar_rect {
            let rad = egui::Rounding::same(1.75);
            painter.rect_filled(track, rad, theme::surface_2());
            if let Some(fill) = stats_fill_rect {
                painter.rect_filled(fill, rad, theme::accent());
            }
        }
        // 读屏：有日目标时补一条 ProgressIndicator（念出「今日已写 X / 日目标 Y」+ 数值范围）。
        // 即使窄窗只留文字没画墨条，进度语义仍在（此时边界用整段热区）。
        if let Some((name, today, goal)) = stats_progress.take() {
            let ar = stats_bar_rect.unwrap_or(zone);
            a11y::region_with(
                ui,
                ar,
                egui::Id::new("status_stats_progress"),
                Role::ProgressIndicator,
                name,
                |b| {
                    b.set_numeric_value(today as f64);
                    b.set_min_numeric_value(0.0);
                    b.set_max_numeric_value(goal as f64);
                },
            );
        }
        let resp = resp.on_hover_text(hint);
        let key_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        let pointer_click = resp.clicked_by(egui::PointerButton::Primary) && !resp.fake_primary_click;
        let assistive_click = resp.fake_primary_click && !key_pressed;
        if pointer_click || assistive_click {
            app.stats_open_panel();
        }
    }

    // ---- 未保存的圆点（UI-36）----
    //
    // 用户原话："Markdown 右边那个小黑点不知道是什么"。三条一起改：
    // ① 只在 dirty 时出现（干净文档不画）；② 悬停有提示「未保存的改动 · 点击保存」；
    // ③ 位置夹在左串与右串之间——以前写死 `rect.right() - 168`，档位文案一变就压到右边字上。
    // P3a：统计搬去正中后，脏点回到它原来的锚点——左串「…Markdown」之后（左侧文档状态的一部分）；
    // 统计排版已按 `dot_shown` 让出悬停块宽度，两者不会相叠。
    if let Some(dot) = dot_shown {
        let resp = a11y::interact(
            ui,
            dot,
            egui::Id::new("status_dirty"),
            egui::Sense::click(),
            Role::Button,
            dirty_hint(zh),
        );
        mark_hover(&mut hits, "dirty", dot.expand(2.0), &resp, dirty_hint(zh));
        let resp = resp.on_hover_text(dirty_hint(zh));
        let col = if resp.hovered() { theme::ink() } else { theme::ink_dim() };
        painter.circle_filled(dot.center(), 2.5, col);
        if resp.clicked() {
            app.run_command(lumen_core::CommandId::DocSave);
        }
        hits.dirty = Some(dot);
    }

    app.status_hits = hits;

    // 截图脚本用：把热区坐标落成 JSON（`LUMEN_HITS_JSON=<路径>`）。
    // 悬停要 PostMessage 到**精确坐标**，而底栏文字宽度取决于字体/缩放，
    // 让脚本按像素猜是猜不准的（上一轮 D-03 就是这么偏出来的）。
    if let Ok(path) = std::env::var("LUMEN_HITS_JSON") {
        let r = |x: Option<Rect>| match x {
            Some(r) => serde_json::json!({ "x": r.center().x, "y": r.center().y, "l": r.left(), "t": r.top(), "r": r.right(), "b": r.bottom() }),
            None => serde_json::Value::Null,
        };
        let json = serde_json::json!({
            "hover": app.status_hits.hover,
            "hint": app.status_hits.hover_hint,
            "mode": r(app.status_hits.mode),
            "enc": r(app.status_hits.enc),
            "eol": r(app.status_hits.eol),
            "zoom": r(app.status_hits.zoom),
            "dirty": r(app.status_hits.dirty),
            "bar": r(Some(app.status_hits.bar)),
            "stats": r(app.status_hits.stats),
            "stats_zone": r(app.status_hits.stats_zone),
            "stats_bar": r(app.status_hits.stats_bar),
            "stats_fill": r(app.status_hits.stats_fill),
            "left": r(Some(app.status_hits.left_text)),
            "right": r(Some(app.status_hits.right_text)),
        })
        .to_string();
        let _ = std::fs::write(path, json);
    }
}

/// 底栏显示的编码名（和保存时真正用的 `DocIo.encoding` 一致）
fn encoding_label(d: &crate::app::Document) -> String {
    if d.io.encoding.is_utf8() {
        if d.io.had_bom {
            "UTF-8 BOM".to_string()
        } else {
            "UTF-8".to_string()
        }
    } else {
        d.io.encoding.name().to_string()
    }
}
