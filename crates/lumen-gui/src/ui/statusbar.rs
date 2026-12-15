//! 状态栏 v3：纯文字，无胶囊、无分隔线（只吃到底栏那一行）
use eframe::egui::{self, Align2, Color32, Rect};

use crate::app::LumenApp;
use crate::i18n::{t, Key};
use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::Role;
use lumen_core::TextBuffer;

/// 底栏这一帧的**热区与悬停状态**（UI-36/37）。
///
/// 为什么把状态暴露出来：底栏是全自绘的，用例没有控件表可读；截图脚本也靠它拿到
/// 精确坐标去 `PostMessage` 悬停。有了这份状态，"悬停底色画了没有""脏点压没压字"
/// 都能直接断言，不用做像素比对。
#[derive(Clone, Copy)]
pub struct StatusHits {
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
    /// 本帧指针悬停在哪个热区："mode"/"enc"/"eol"/"zoom"/"dirty"
    pub hover: Option<&'static str>,
    /// 悬停底色（必须是 `theme::hover()`）
    pub hover_fill: Option<Color32>,
    /// 悬停提示文案（一行）
    pub hover_hint: Option<&'static str>,
    /// F-25：「今日 320 / 1000 字」这段统计读数实际占的矩形（非工程 / 窄窗放不下 = None）
    pub stats: Option<Rect>,
    /// F-25：今日进度条的底槽（`theme::surface_2()`，无描边；没设日目标 / 放不下 = None）
    pub stats_bar: Option<Rect>,
    /// F-25：今日进度条的已填部分（`theme::accent()` 实心块；0 字 = None）
    pub stats_fill: Option<Rect>,
}

impl Default for StatusHits {
    fn default() -> Self {
        Self {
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

    // ---- F-25：写作统计读数（只在工程里显示）----
    // 「今日 320 / 1000 字」+ 一条 56×3.5pt 的墨条（accent 实心填充 / surface_2 底，无描边）。
    // 放不下（窄窗 / 文案长）时先去掉墨条只留文字，再去掉整段；绝不吃掉右侧信息或脏点的位置。
    let mut stats_text = String::new();
    let mut stats_a11y = String::new();
    let mut stats_rect: Option<Rect> = None;
    let mut stats_bar_rect: Option<Rect> = None;
    let mut stats_fill_rect: Option<Rect> = None;
    let mut dot_anchor_x = rect.left() + 12.0 + left_w;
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
            let sep_gap = 18.0;
            let seg_w = width_of(&seg);
            let wants_bar = sum.daily_goal > 0;
            let bar_w = 56.0f32;
            let bar_gap = 10.0f32;
            let bar_h = 3.5f32;
            let text_x = rect.left() + 12.0 + left_w + sep_gap;
            let reserve = if dirty { 22.0 } else { 6.0 };
            let limit = right_left - reserve;
            if text_x + seg_w <= limit {
                stats_text = seg.clone();
                stats_rect = Some(Rect::from_min_size(
                    egui::pos2(text_x, rect.center().y - 9.0),
                    egui::Vec2::new(seg_w, 18.0),
                ));
                dot_anchor_x = text_x + seg_w;
                let bar_x = text_x + seg_w + bar_gap;
                if wants_bar && bar_x + bar_w <= limit {
                    let track = Rect::from_min_size(
                        egui::pos2(bar_x, rect.center().y - bar_h * 0.5),
                        egui::Vec2::new(bar_w, bar_h),
                    );
                    stats_bar_rect = Some(track);
                    if sum.today_words > 0 {
                        let fw = (bar_w * sum.daily_ratio()).clamp(bar_h, bar_w);
                        stats_fill_rect = Some(Rect::from_min_size(track.min, egui::Vec2::new(fw, bar_h)));
                    }
                    dot_anchor_x = bar_x + bar_w;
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
    hits.stats_bar = stats_bar_rect;
    hits.stats_fill = stats_fill_rect;

    // 热区的统一反馈（UI-37）：hover 底色（`theme::hover()`）+ 手型 + 一行提示。
    // 以前四处各写一段，档位/编码/行尾/缩放有的有、有的没有（用户："hover 没反应"）。
    let mut mark_hover = |hits: &mut StatusHits, id: &'static str, r: Rect, resp: &egui::Response, hint: &'static str| {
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

    // F-25：统计读数与墨条（画在左右两串文字之后，不吃它们的悬停底色）
    if let Some(r) = stats_rect {
        painter.text(
            egui::pos2(r.left(), rect.center().y),
            Align2::LEFT_CENTER,
            stats_text.clone(),
            egui::FontId::new(12.0, egui::FontFamily::Proportional),
            theme::ink_dim(),
        );
        a11y::region(ui, r, egui::Id::new("status_stats"), Role::Label, stats_a11y.clone());
    }
    if let Some(track) = stats_bar_rect {
        let rad = egui::Rounding::same(1.75);
        painter.rect_filled(track, rad, theme::surface_2());
        if let Some(fill) = stats_fill_rect {
            painter.rect_filled(fill, rad, theme::accent());
        }
    }

    // ---- 未保存的圆点（UI-36）----
    //
    // 用户原话："Markdown 右边那个小黑点不知道是什么"。三条一起改：
    // ① 只在 dirty 时出现（干净文档不画）；② 悬停有提示「未保存的改动 · 点击保存」；
    // ③ 位置夹在左串与右串之间——以前写死 `rect.right() - 168`，档位文案一变就压到右边字上。
    if dirty {
        let dot = Rect::from_center_size(
            egui::pos2(dot_anchor_x + 12.0, rect.center().y),
            egui::vec2(16.0, 16.0),
        );
        let fits = dot.left() >= hits.left_text.right() + 2.0 && dot.right() <= hits.right_text.left() - 2.0;
        if fits {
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
            "stats": r(app.status_hits.stats),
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
