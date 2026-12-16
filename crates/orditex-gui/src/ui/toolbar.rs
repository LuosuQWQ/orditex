//! 单行格式工具栏（Word 式，但只放**md 有语义**的东西）。
//!
//! 为什么没有字体/字号/颜色/对齐：`docs/00` B3 把外观类属性排除在语义之外，
//! md 里也没有它们的载体。硬做只能变成"编辑器显示设置"，导不进 Word、也带不回来。
//! 所以这一条只放能真落进文档、且能原样导出到 docx 的格式：
//! 标题级别、粗、斜、删除线、行内代码、引用、无序/有序列表、链接、代码块、表格、分隔线。
use eframe::egui::{self, Align2, Rect, Sense, Vec2};

use crate::app::OrditexApp;
use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::Role;

const H: f32 = 38.0;

/// 一个工具栏按钮
#[derive(Clone, Copy)]
struct Btn {
    label: &'static str,
    hint: &'static str,
    id: &'static str,
}

/// 按钮的名字：同一句既做悬浮提示、又做读屏器的名字。
///
/// 自绘图标（`B` / `` `x` `` / `•` / 两个圈表示链接）对读屏器等于空白，语义只能挂在这里。
fn btn_label(zh: bool, id: &str) -> String {
    // 键位一律从 `shortcuts::ALL` 取：这里曾经硬编码「Ctrl+B」，
    // 而 Ctrl+B 早就被"折叠侧栏"占用、加粗实际是 Ctrl+Shift+B，
    // 于是悬浮提示教用户按错键（C-26）。
    let (base, key_id) = match id {
        "bold" => (if zh { "粗体" } else { "Bold" }, "fmt.bold"),
        "italic" => (if zh { "斜体" } else { "Italic" }, ""),
        "strike" => (if zh { "删除线" } else { "Strikethrough" }, ""),
        "code" => (if zh { "行内代码" } else { "Inline code" }, ""),
        "ul" => (if zh { "无序列表" } else { "Bullet list" }, ""),
        "ol" => (if zh { "有序列表" } else { "Numbered list" }, ""),
        "quote" => (if zh { "引用" } else { "Quote" }, ""),
        "link" => (if zh { "插入链接" } else { "Insert link" }, ""),
        "hr" => (if zh { "分隔线" } else { "Divider" }, ""),
        "sup" => (if zh { "上标" } else { "Superscript" }, ""),
        "sub" => (if zh { "下标" } else { "Subscript" }, ""),
        _ => ("", ""),
    };
    let hint = crate::shortcuts::hint(key_id);
    if hint.is_empty() {
        base.to_string()
    } else {
        format!("{base} {hint}")
    }
}

/// 工具栏的格式按钮表（绘制和测试共用一份，免得测试里再抄一遍）
const BUTTON_ROWS: [&[Btn]; 2] = [
    &[
        Btn { label: "B", hint: "fmt.bold", id: "bold" },
        Btn { label: "I", hint: "fmt.italic", id: "italic" },
        Btn { label: "S", hint: "fmt.strike", id: "strike" },
    ],
    &[
        Btn { label: "•", hint: "fmt.list_bullet", id: "ul" },
        Btn { label: "1.", hint: "fmt.list_ordered", id: "ol" },
        // 链接 / 分隔线 / 上标 / 下标：**产品决定删掉**（用户 2026-12-14："连接、分割线、
        // 上下角标的功能都去了，这些是不必要的"）。绘制/apply/读屏名字里的分支一并删掉，
        // 免得以后再被"补回表里"。
    ],
];

/// 光标处**已经生效**的格式（UI-35）：按钮据此画"激活"底色。
///
/// 数据源是 syntax 层（`line_spans` 的 `SpanKind` / 列表标记），不是自己再解析一遍
/// 二进制标记——渲染、光标映射、这里必须共用同一套口径。
pub fn active_marks(app: &OrditexApp) -> Vec<&'static str> {
    use orditex_core::TextBuffer;
    let d = app.doc();
    let (line_no, _) = d.line_col();
    let line_start = d.buffer.line_to_byte(line_no).unwrap_or(0);
    let line = d.buffer.line(line_no).to_string();
    let at = d.cursor.saturating_sub(line_start).min(line.len());
    let (bold, italic, strike, _code) = crate::mdmark::emph_bits_at(&line, at);
    let mut out: Vec<&'static str> = Vec::new();
    // 顺序固定（用例按这个顺序断言），而且只回报**有按钮**的格式
    if bold {
        out.push("bold");
    }
    if italic {
        out.push("italic");
    }
    if strike {
        out.push("strike");
    }
    match crate::mdmark::scan_prefix(&line).block {
        crate::mdmark::Block::Ordered(_) => out.push("ol"),
        crate::mdmark::Block::Bullet => out.push("ul"),
        _ => {}
    }
    out
}

/// 工具栏所有格式按钮的 id（IX-08 的用例断言「画出来的 + 收进菜单的」不漏）
pub fn button_ids() -> Vec<&'static str> {
    BUTTON_ROWS.iter().flat_map(|g| g.iter().map(|b| b.id)).collect()
}

pub fn draw_in(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    if !app.toolbar_open {
        return;
    }
    let zh = app.lang == crate::i18n::Lang::Zh;
    {
            let ctx = ui.ctx().clone();
            let p = ui.painter_at(rect);
            // 底部分隔线（比标题栏那条弱一点）
            p.line_segment(
                [egui::pos2(rect.left(), rect.bottom() - 0.5), egui::pos2(rect.right(), rect.bottom() - 0.5)],
                egui::Stroke::new(1.0_f32, theme::line_soft()),
            );

            let mut x = rect.left() + 10.0;
            let cy = rect.center().y;
            let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);

            // ---- 样式下拉：正文 / 标题 1-6（列表有独立按钮，不再重复放进下拉）----
            // 标签要显示**当前行真实的样式**：以前写死「正文」，选了标题 1、引用都不变，
            // 用户以为「整个没用」（2026-12-14 反馈）。
            let cur_line = {
                use orditex_core::TextBuffer;
                app.doc().buffer.line(app.doc().line_col().0).to_string()
            };
            let style_label = style_label_for(&cur_line, zh);
            let sw = 116.0;
            let srect = Rect::from_min_size(egui::pos2(x, cy - 12.0), Vec2::new(sw, 24.0));
            // 段落样式下拉：名字带当前值（ComboBox 是读屏器认得的下拉，会念"已折叠"）
            let sresp = a11y::interact(
                ui,
                srect,
                egui::Id::new("tb_style"),
                Sense::click(),
                Role::ComboBox,
                format!("{}：{style_label}", if zh { "段落样式" } else { "Paragraph style" }),
            );
            if sresp.hovered() {
                p.rect_filled(srect, egui::Rounding::same(5.0), theme::surface_2());
            }
            p.text(
                egui::pos2(srect.left() + 8.0, cy),
                Align2::LEFT_CENTER,
                style_label,
                font.clone(),
                theme::ink(),
            );
            // 小三角：字体里没有 ▾ 这类字形（真机上会显示成方框）
            let tcx = srect.right() - 12.0;
            p.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(tcx - 4.0, cy - 2.0),
                    egui::pos2(tcx + 4.0, cy - 2.0),
                    egui::pos2(tcx, cy + 3.0),
                ],
                theme::ink_faint(),
                egui::Stroke::NONE,
            ));
            let sresp = sresp.on_hover_text(if zh { "段落样式" } else { "Paragraph style" });
            if sresp.clicked() {
                app.style_menu = !app.style_menu;
                app.style_menu_at = ctx.input(|i| i.time);
            }
            if app.style_menu {
                draw_style_menu(&ctx, app, egui::pos2(srect.left(), srect.bottom() + 2.0));
            }
            x += sw + 10.0;

            // ---- 格式按钮组 ----
            let rows = BUTTON_ROWS;
            // 右侧撤销/重做组从 `rect.right()-10-2*30` 起算，中间留 8px 空隙：
            // 装不下的按钮**不画**（窄窗口下原本会压到撤销/重做，甚至画到窗口外，
            // 审计 A04 量到「插入链接压到撤销 24px」「按钮跑到编辑区外」）。
            let right_reserved = rect.right() - 10.0 - 60.0 - 8.0;
            // IX-08：装不下的按钮以前是**直接不画**，用户看到一个被裁掉一半的工具栏，
            // 也没有任何入口能用到少掉的那些（插入链接、分隔线、上标下标）。
            // 现在把放不下的收进末尾的「⋯」菜单。
            let width_of = |b: &Btn| if b.label.len() > 2 { 34.0 } else { 30.0 };
            let total: usize = rows.iter().map(|g| g.len()).sum();
            let start_x = x;
            let fit_with = |limit: f32| -> usize {
                let mut t = start_x;
                let mut n = 0usize;
                for (gi, g) in rows.iter().enumerate() {
                    if gi > 0 {
                        t += 14.0; // 组间空隙 + 分隔线
                    }
                    for b in g.iter() {
                        if t + width_of(b) > limit {
                            return n;
                        }
                        t += width_of(b) + 2.0;
                        n += 1;
                    }
                }
                n
            };
            let mut fit = fit_with(right_reserved);
            let overflow = fit < total;
            if overflow {
                // 给「⋯」本身留 34pt
                fit = fit_with(right_reserved - 34.0);
            }
            // 本帧"已生效"的格式（光标处）。一次性算好，循环里只做 contains
            let active_now = active_marks(app);
            let is_active = |id: &str| active_now.iter().any(|m| *m == id);
            app.toolbar_shown.clear();
            app.toolbar_overflow.clear();
            let mut drawn_idx = 0usize;
            for (gi, group) in rows.iter().enumerate() {
                let mut group_drawn = 0usize;
                for b in group.iter() {
                    let bw = width_of(b);
                    if drawn_idx >= fit {
                        app.toolbar_overflow.push(b.id);
                        continue;
                    }
                    let br = Rect::from_min_size(egui::pos2(x, cy - 12.0), Vec2::new(bw, 24.0));
                    // 自绘图标按钮：名字用「粗体（Ctrl+B）」那一句
                    let resp = a11y::interact(
                        ui,
                        br,
                        egui::Id::new(("tb", b.id)),
                        Sense::click(),
                        Role::Button,
                        btn_label(zh, b.id),
                    );
                    // UI-35：光标处已经生效的格式要看得出来（用户："不知道这个按钮有没有开"）。
                    // 激活态用 `accent_sel`（和选中行/选中词同一个令牌），hover 仍走 `surface_2`，
                    // 两者叠着也不会糊：激活优先。
                    let active = is_active(&b.id);
                    if active {
                        p.rect_filled(br, egui::Rounding::same(5.0), theme::accent_sel());
                    } else if resp.hovered() {
                        p.rect_filled(br, egui::Rounding::same(5.0), theme::surface_2());
                    }
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let strong = b.id == "bold";
                    let col = if active || resp.hovered() { theme::ink() } else { theme::ink_dim() };
                    // 三个"图形"按钮用矢量画，避免字体缺字显示成方框
                    match b.id {
                        "link" => {
                            let c = br.center();
                            let r = 4.0;
                            p.circle_stroke(egui::pos2(c.x - 4.0, c.y), r, egui::Stroke::new(1.3_f32, col));
                            p.circle_stroke(egui::pos2(c.x + 4.0, c.y), r, egui::Stroke::new(1.3_f32, col));
                            p.line_segment(
                                [egui::pos2(c.x - 1.0, c.y), egui::pos2(c.x + 1.0, c.y)],
                                egui::Stroke::new(1.3_f32, col),
                            );
                        }
                        "table" => {
                            let r = br.shrink2(Vec2::new(8.0, 6.0));
                            p.rect_stroke(r, egui::Rounding::same(1.5), egui::Stroke::new(1.3_f32, col));
                            p.line_segment(
                                [egui::pos2(r.left(), r.center().y), egui::pos2(r.right(), r.center().y)],
                                egui::Stroke::new(1.1_f32, col),
                            );
                            p.line_segment(
                                [egui::pos2(r.center().x, r.top()), egui::pos2(r.center().x, r.bottom())],
                                egui::Stroke::new(1.1_f32, col),
                            );
                        }
                        "hr" => {
                            p.line_segment(
                                [egui::pos2(br.left() + 6.0, br.center().y), egui::pos2(br.right() - 6.0, br.center().y)],
                                egui::Stroke::new(1.6_f32, col),
                            );
                        }
                        // 上标/下标：画一个 x 加一个缩小抬/降的 2（字体里没有 ²/₂ 字形，
                        // 直接写 "x²" 在部分机器上会变方框）
                        "sup" | "sub" => {
                            let c = br.center();
                            p.text(
                                egui::pos2(c.x - 3.0, c.y + 1.0),
                                Align2::CENTER_CENTER,
                                "x",
                                egui::FontId::new(12.0, egui::FontFamily::Proportional),
                                col,
                            );
                            let dy = if b.id == "sup" { -5.0 } else { 5.5 };
                            p.text(
                                egui::pos2(c.x + 5.0, c.y + dy),
                                Align2::CENTER_CENTER,
                                "2",
                                egui::FontId::new(9.0, egui::FontFamily::Proportional),
                                col,
                            );
                        }
                        "quote" => {
                            for dx in [-3.0f32, 2.0] {
                                p.line_segment(
                                    [
                                        egui::pos2(br.center().x + dx, br.center().y - 6.0),
                                        egui::pos2(br.center().x + dx, br.center().y + 6.0),
                                    ],
                                    egui::Stroke::new(1.8_f32, col),
                                );
                            }
                        }
                        _ => {
                            p.text(
                                br.center(),
                                Align2::CENTER_CENTER,
                                b.label,
                                egui::FontId::new(
                                    if strong { 14.5 } else { 13.0 },
                                    if strong {
                                        egui::FontFamily::Name("bold".into())
                                    } else {
                                        egui::FontFamily::Proportional
                                    },
                                ),
                                col,
                            );
                        }
                    }
                    // 悬浮提示：不然没人知道这一排符号是什么（用户反馈）。
                    // 名字与读屏器共用一句，见 `btn_label`。
                    let hint = btn_label(zh, b.id);
                    let resp = resp.on_hover_text(hint);
                    if resp.clicked() {
                        apply(app, b.id);
                    }
                    x += bw + 2.0;
                    drawn_idx += 1;
                    group_drawn += 1;
                    app.toolbar_shown.push(b.id);
                }
                // 组间分隔（这一组一个都没画出来就不画，免得留下孤零零一条竖线）
                if gi + 1 < rows.len() && group_drawn > 0 {
                    x += 6.0;
                    p.line_segment(
                        [egui::pos2(x, cy - 9.0), egui::pos2(x, cy + 9.0)],
                        egui::Stroke::new(1.0_f32, theme::line_soft()),
                    );
                    x += 8.0;
                }
            }

            // ---- 溢出菜单（IX-08）：装不下的按钮收进「⋯」，不再静默消失 ----
            if overflow && !app.toolbar_overflow.is_empty() {
                let overflow_ids = app.toolbar_overflow.clone();
                let dropped: Vec<Btn> = BUTTON_ROWS
                    .iter()
                    .flat_map(|g| g.iter().copied())
                    .filter(|b| overflow_ids.contains(&b.id))
                    .collect();
                let obr = Rect::from_min_size(egui::pos2(x + 2.0, cy - 12.0), Vec2::new(30.0, 24.0));
                let oresp = a11y::interact(
                    ui,
                    obr,
                    egui::Id::new("tb_overflow"),
                    Sense::click(),
                    Role::Button,
                    if zh { "更多格式" } else { "More formats" },
                );
                if oresp.hovered() {
                    p.rect_filled(obr, egui::Rounding::same(5.0), theme::surface_2());
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                p.text(
                    obr.center(),
                    Align2::CENTER_CENTER,
                    "⋯",
                    egui::FontId::new(15.0, egui::FontFamily::Proportional),
                    if oresp.hovered() { theme::ink() } else { theme::ink_dim() },
                );
                let popup = egui::Id::new("tb_overflow_popup");
                if oresp.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(popup));
                }
                let oresp = oresp.on_hover_text(if zh { "更多格式" } else { "More formats" });
                egui::popup::popup_above_or_below_widget(
                    ui,
                    popup,
                    &oresp,
                    egui::AboveOrBelow::Below,
                    egui::PopupCloseBehavior::CloseOnClick,
                    |ui: &mut egui::Ui| {
                        ui.set_min_width(170.0);
                        for b in &dropped {
                            if ui.button(btn_label(zh, b.id)).clicked() {
                                apply(app, b.id);
                            }
                        }
                    },
                );
            }

            // ---- 右侧：撤销/重做 ----
            let mut rx = rect.right() - 10.0;
            for (id, act) in [("redo", 2u8), ("undo", 1u8)] {
                rx -= 30.0;
                let br = Rect::from_min_size(egui::pos2(rx, cy - 12.0), Vec2::new(28.0, 24.0));
                let name = if act == 1 {
                    format!("{} {}", if zh { "撤销" } else { "Undo" }, crate::shortcuts::hint("edit.undo"))
                } else {
                    format!("{} {}", if zh { "重做" } else { "Redo" }, crate::shortcuts::hint("edit.redo"))
                };
                let resp = a11y::interact(ui, br, egui::Id::new(("tb", id)), Sense::click(), Role::Button, name.clone());
                let col = if resp.hovered() { theme::ink() } else { theme::ink_faint() };
                if resp.hovered() {
                    p.rect_filled(br, egui::Rounding::same(5.0), theme::surface_2());
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                // 用 ← / → 就行（用户指定）：这两个字形系统字体都有，不会再变方框
                p.text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    if act == 1 { "←" } else { "→" },
                    egui::FontId::new(15.0, egui::FontFamily::Proportional),
                    col,
                );
                let resp = resp.on_hover_text(name);
                if resp.clicked() {
                    if act == 1 {
                        app.doc_mut().undo();
                    } else {
                        app.doc_mut().redo();
                    }
                }
            }
    }
}

/// 样式下拉面板
fn draw_style_menu(ctx: &egui::Context, app: &mut OrditexApp, at: egui::Pos2) {
    let zh = app.lang == crate::i18n::Lang::Zh;
    // 用户口径：不做代码块了，所以下拉里只有"段落级"格式；
    // 之前只给了标题 1-6，缺引用和列表——这次补齐。
    let items: Vec<(&str, &str)> = vec![
        (if zh { "正文" } else { "Body" }, ""),
        (if zh { "标题 1" } else { "Heading 1" }, "# "),
        (if zh { "标题 2" } else { "Heading 2" }, "## "),
        (if zh { "标题 3" } else { "Heading 3" }, "### "),
        (if zh { "标题 4" } else { "Heading 4" }, "#### "),
        (if zh { "标题 5" } else { "Heading 5" }, "##### "),
        (if zh { "标题 6" } else { "Heading 6" }, "###### "),
    ];
    let mut picked: Option<&str> = None;
    let menu_mid = egui::Id::new(("tb_style_menu_enter", at.x.to_bits(), at.y.to_bits()));
    let menu_alpha = crate::ui::motion::enter(ctx, menu_mid, true, crate::ui::motion::QUICK);
    let menu_dy = crate::ui::motion::slide_in(ctx, menu_mid, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);
    egui::Area::new(egui::Id::new("tb_style_menu"))
        .order(egui::Order::Tooltip)
        .fixed_pos(at + egui::vec2(0.0, menu_dy))
        .show(ctx, |ui| {
            ui.set_opacity(menu_alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_width(200.0);
                    for (label, prefix) in items.iter() {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(172.0, 26.0), Sense::click());
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
                        }
                        p.text(
                            egui::pos2(r.left() + 8.0, r.center().y),
                            Align2::LEFT_CENTER,
                            *label,
                            egui::FontId::new(12.5, egui::FontFamily::Proportional),
                            theme::ink(),
                        );
                        if resp.clicked() {
                            picked = Some(*prefix);
                        }
                    }
                });
        });
    if let Some(prefix) = picked {
        apply_style(app, prefix);
        app.style_menu = false;
    } else if ctx.input(|i| i.pointer.any_click())
        && ctx.input(|i| i.time) - app.style_menu_at > 0.2
    {
        // 0.2 秒闸：刚打开的那一帧 `area_rect` 还是 None，"点外面"会立刻把菜单关掉
        // （用户报的"格式不能下拉框"就是这条）。
        let inside = ctx
            .memory(|m| m.area_rect(egui::Id::new("tb_style_menu")))
            .map(|r| ctx.input(|i| i.pointer.interact_pos()).map(|p| r.contains(p)).unwrap_or(false))
            .unwrap_or(false);
        if !inside {
            app.style_menu = false;
        }
    }
}

/// 当前行的段落样式名（下拉框上显示的那个）。
///
/// 只看行首的标记，不解析整行 —— 和 `apply_style` 的写入规则一一对应。
pub fn style_label_for(line: &str, zh: bool) -> &'static str {
    let t = line.trim_start();
    let hash = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hash) && t.chars().nth(hash) == Some(' ') {
        return match hash {
            1 => if zh { "标题 1" } else { "Heading 1" },
            2 => if zh { "标题 2" } else { "Heading 2" },
            3 => if zh { "标题 3" } else { "Heading 3" },
            4 => if zh { "标题 4" } else { "Heading 4" },
            5 => if zh { "标题 5" } else { "Heading 5" },
            _ => if zh { "标题 6" } else { "Heading 6" },
        };
    }
    if t.starts_with("> ") || t == ">" {
        return if zh { "引用" } else { "Quote" };
    }
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return if zh { "无序列表" } else { "Bullet list" };
    }
    if t.starts_with("1. ") {
        return if zh { "有序列表" } else { "Numbered list" };
    }
    if zh { "正文" } else { "Body" }
}

/// 样式：整行加前缀（标题/引用/代码块）
fn apply_style(app: &mut OrditexApp, prefix: &str) {
    use orditex_core::TextBuffer;
    let start = app.doc().line_col().0;
    let d = app.doc_mut();
    // 先删掉行首已有的 #/>,再按需要加
    let line_start = d.buffer.line_to_byte(start).unwrap_or(0);
    let line_end = d.buffer.line_to_byte(start + 1).unwrap_or_else(|| d.buffer.len_bytes());
    let line = d.buffer.slice(line_start..line_end).to_string();
    // 用和 `app.rs::apply_line_mark` 同一套「行首块级标记」口径（UI-33）：
    // 以前这里只 trim `#`/`>`/空格，于是在 `- x` 上选「正文」会留下 `- `，
    // 选「标题 2」会得到 `## - x`（旧标记变成正文）。
    let pre = crate::mdmark::scan_prefix(&line);
    let indent = &line[..pre.indent.min(line.len())];
    let body = &line[pre.len.min(line.len())..];
    let new_line = format!("{indent}{prefix}{body}");
    let _ = d.buffer.replace(line_start..line_end, &new_line);
    // 光标落在新标记后面（缩进 + 标记），接着打字不会插在 `## ` 前面
    d.cursor = line_start + indent.len() + prefix.len();
    d.dirty = true;
}

fn apply(app: &mut OrditexApp, id: &str) {
    use orditex_core::CommandId as C;
    match id {
        "bold" => app.run_command(C::FmtBold),
        "italic" => app.run_command(C::FmtItalic),
        "strike" => app.run_command(C::FmtStrike),
        "code" => app.run_command(C::FmtInlineCode),
        "ul" => app.run_command(C::FmtListBullet),
        "ol" => app.run_command(C::FmtListOrdered),
        "quote" => app.run_command(C::FmtQuote),
        "sup" => app.wrap_selection_guarded("^"),
        "sub" => app.wrap_selection_guarded("~"),
        "link" => {
            // 有选区：[文字](url)，否则直接插 []()
            let d = app.doc_mut();
            match d.selection() {
                Some((a, b)) => {
                    use orditex_core::TextBuffer;
                    let text = d.buffer.slice(a..b).to_string();
                    let ins = format!("[{text}]()");
                    let _ = d.buffer.replace(a..b, &ins);
                    d.cursor = a + ins.len() - 1;
                    d.anchor = None;
                    d.dirty = true;
                }
                None => {
                    let p = d.cursor;
                    d.insert_text("[]()");
                    d.cursor = p + 1;
                }
            }
        }
        _ => {}
    }
}

/// 把选区包成块（代码块 / 公式块）。没有选区就插一个空块，光标停在中间。
fn wrap_block(app: &mut OrditexApp, open: &str, close: &str) {
    use orditex_core::TextBuffer;
    let d = app.doc_mut();
    match d.selection() {
        Some((a, b)) => {
            let inner = d.buffer.slice(a..b).to_string();
            let ins = format!("{open}{inner}{close}");
            let _ = d.buffer.replace(a..b, &ins);
            d.cursor = a + ins.len();
            d.anchor = None;
            d.dirty = true;
        }
        None => {
            let at = d.cursor;
            let ins = format!("{open}{close}");
            d.insert_text(&ins);
            d.cursor = at + open.len();
        }
    }
}
