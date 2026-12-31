//! 自绘编辑区（Stage 1）：行号槽 / 当前行 / md 标记淡化 / 光标 / 选区 / 输入
use eframe::egui::{self, Align2, FontId, Rect, Rounding, Sense, Stroke, Vec2};
use orditex_syntax::colmap::char_width;
use orditex_syntax::highlight::{Lang, State};
use orditex_syntax::emph::EmphChain;
use orditex_syntax::layout::layout_line_link;
use orditex_syntax::span::heading_level;
use orditex_syntax::segments::{render_segments_link, Role};
use orditex_syntax::RenderMode;
use egui::text::{LayoutJob, TextFormat};
use orditex_core::TextBuffer;

use crate::app::OrditexApp;
use crate::theme;
use crate::ui::glass;

/// 正文字号（points，已含 zoom）。**唯一来源**：正文行、`FONT_SIZE` 换算都走它。
pub fn body_font_size(zoom: f32) -> f32 {
    15.0 * zoom
}

/// IME 自绘预编辑串的顶端 y：与**正文 galley 的顶端**对齐（同一字体同一行内垂直居中）。
///
/// 实机反馈（微软拼音）：旧公式 `y + (line_h - g.size().y) * 0.5` 里 `y` 已经是
/// 「行顶 + (行高 - 正文 galley 高)/2 - 2」——再加一次行高居中就把预编辑串多往下推了约 5px，
/// 看起来比正文和光标偏低。正文 galley 在 `body_top`、高 `body_h`，预编辑串高 `preedit_h`，
/// 同一行内居中即可：等高时就是 `body_top`（和光标顶端 `rp.pos.y` 完全一致）。
pub fn ime_preedit_top(body_top: f32, body_h: f32, preedit_h: f32) -> f32 {
    body_top + (body_h - preedit_h) * 0.5
}

/// 标题 1..=6 的字号（points，已含 zoom）：26 / 22 / 19 / 17 / 15.5 / 14.5。
///
/// 为什么不按正文等比放大：中文标题在 H5/H6 这档只比正文略大（甚至略小），
/// 靠留白和字重区分层级 —— 这是排版常识，也是用户给的档位表（UI-21）。
pub fn heading_font_size(level: u8, zoom: f32) -> f32 {
    const SIZES: [f32; 6] = [26.0, 22.0, 19.0, 17.0, 15.5, 14.5];
    SIZES[(level.clamp(1, 6) - 1) as usize] * zoom
}

/// 默认行距倍率；实际值来自 `Config::line_spacing`（旧默认 1.66 保持观感不变）。
pub const DEFAULT_LINE_SPACING: f32 = 1.66;
/// 默认字重（400 常规）。
pub const DEFAULT_FONT_WEIGHT: u16 = 400;
/// 英文词距绘图用的零宽哨兵：挂在空格后面，只负责承接该空格之后的可调间距。
/// 它不可见、不占普通字形宽度，只出现在渲染层；源码、复制、保存永远是原来的空格。
pub(crate) const WORD_GAP_SENTINEL: char = '\u{200B}';

/// 中文/全角字符：只吃中文字距，不吃英文的字距/词距。
pub(crate) fn is_cjk_spacing_char(ch: char) -> bool {
    matches!(ch as u32,
        0x2E80..=0x2FFF | 0x3000..=0x303F | 0x3040..=0x30FF | 0x3100..=0x312F
        | 0x31A0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpacingClass {
    /// 汉字、假名、谚文、全角标点：中文字距。
    Cjk,
    /// 拉丁字母/数字/半角标点：英文字距只在单词内部生效。
    Latin,
    /// 英文词间空格：只有词距，不吃字距。
    WordSpace,
    /// Markdown 标记/列表符号：不参与正文的字距、词距。
    Marker,
}
/// 按角色与字符分类，决定这一笔用哪套间距。
pub(crate) fn spacing_class(role: Role, ch: char) -> SpacingClass {
    if matches!(role, Role::Marker | Role::ListMarker) {
        return SpacingClass::Marker;
    }
    if ch == ' ' || ch == '\u{00A0}' {
        return SpacingClass::WordSpace;
    }
    if is_cjk_spacing_char(ch) {
        SpacingClass::Cjk
    } else {
        SpacingClass::Latin
    }
}

/// 编辑器正文排版参数（由首选项实时驱动）。Markdown 的强调只叠加在基础字重之上。
/// 中文字距、英文字距、英文词距是三套独立参数：改英文不会把汉字撑开，改中文也不会把单词拆散。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Typography {
    pub zoom: f32,
    /// 连续数值字重（400 常规 … 900 最粗）。
    pub weight: u16,
    pub line_spacing: f32,
    /// 配置里的字距/词距（逻辑点 @100%），绘制时乘 zoom。
    pub cjk_letter_spacing: f32,
    pub latin_letter_spacing: f32,
    pub latin_word_spacing: f32,
}
impl Typography {
    pub fn for_app(app: &OrditexApp) -> Self {
        let c = &app.config;
        let zoom = if app.zoom.is_finite() { app.zoom.clamp(0.5, 3.0) } else { 1.0 };
        let finite = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        Self {
            zoom,
            weight: c.font_weight.clamp(100, 900),
            line_spacing: if c.line_spacing.is_finite() { c.line_spacing.clamp(0.8, 3.5) } else { DEFAULT_LINE_SPACING },
            cjk_letter_spacing: finite(c.cjk_letter_spacing, -2.0, 16.0),
            latin_letter_spacing: finite(c.latin_letter_spacing, -2.0, 16.0),
            latin_word_spacing: finite(c.latin_word_spacing, -2.0, 24.0),
        }
    }
    /// 实际绘制/换行使用的中文字距（逻辑点，已含缩放）。
    pub fn cjk_letter_pt(&self) -> f32 { self.cjk_letter_spacing * self.zoom }
    /// 实际绘制/换行使用的英文字距（只在英文单词内部字母之间）。
    pub fn latin_letter_pt(&self) -> f32 { self.latin_letter_spacing * self.zoom }
    /// 实际绘制/换行使用的英文词距（叠加在每个词间空格的原宽度之上）。
    pub fn latin_word_pt(&self) -> f32 { self.latin_word_spacing * self.zoom }
}

/// 正文绘制入口（保留统一调用点）。`body` / `body-bold` 指向当前字族里真实存在的字体面（无膨胀、无描边），
/// 这里只画一遍真实 galley。
pub(crate) fn paint_weighted(painter: &egui::Painter, pos: egui::Pos2, galley: std::sync::Arc<egui::Galley>) {
    painter.galley(pos, galley, theme::ink());
}

/// 单行 galley 第一行可见字形墨迹（绘制四边形）的垂直中心（相对 galley 顶）。
/// 与 epaint `tessellate_glyphs` 的绘制矩形一致：顶 = `glyph.pos.y + uv_rect.offset.y`，高 = `uv_rect.size.y`。
/// 用可见字形中心而不是行盒中心或基线，是因为数字无下伸部、不同标题字号行盒高差异大，按墨迹中心对齐视觉最正。
pub(crate) fn glyph_ink_center_y(galley: &egui::Galley) -> f32 {
    if let Some(row) = galley.rows.first() {
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for g in &row.glyphs {
            if g.chr.is_whitespace() || g.uv_rect.is_nothing() { continue; }
            let top = g.pos.y + g.uv_rect.offset.y;
            let bot = top + g.uv_rect.size.y;
            if top < min_y { min_y = top; }
            if bot > max_y { max_y = bot; }
        }
        if min_y.is_finite() && max_y > min_y {
            return (min_y + max_y) * 0.5;
        }
    }
    galley.size().y * 0.5
}

/// 在行号槽右侧对齐地画一个行号，其可见字形墨迹垂直中心落在该行正文的 `line_center_y` 上（垂直居中对齐）。
pub(crate) fn paint_line_number(painter: &egui::Painter, gutter_right_x: f32, line_center_y: f32, number: &str, zoom: f32, color: egui::Color32) {
    let px = (11.5 * zoom).max(6.0);
    let font = FontId::new(px, egui::FontFamily::Monospace);
    let galley = painter.layout_no_wrap(number.to_string(), font, color);
    let x = gutter_right_x - galley.size().x;
    let y = line_center_y - glyph_ink_center_y(&galley);
    painter.galley(egui::pos2(x, y), galley, color);
}

/// 这一行用多大的字：行首是 ATX 标题就按级别，其余（含围栏内）一律正文（UI-21）。
fn size_for_line(line: &str, in_fence: bool, zoom: f32) -> f32 {
    if in_fence {
        return body_font_size(zoom);
    }
    match heading_level(line) {
        Some(level) => heading_font_size(level, zoom),
        None => body_font_size(zoom),
    }
}

/// 字号 → `FontId`。**对齐到物理像素整数**：`15pt × 1.5 = 22.5px` 这种半像素
/// 会让字形插值发糊（用户："项目里很多字都发糊"）。
fn font_for_size(size: f32, ppp: f32) -> FontId {
    let px = (size * ppp).round().max(8.0);
    FontId::new(px / ppp, egui::FontFamily::Name("body".into()))
}
fn is_md_marker_char(c: char) -> bool {
    matches!(c, '*' | '_' | '~' | '`' | '#')
}

/// 把一行切成 (文本, 是否标记, 是否代码) 段
fn split_inline(line: &str, is_code_line: bool) -> Vec<(String, bool)> {
    if is_code_line {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            return vec![(line.to_string(), true)];
        }
        return vec![(line.to_string(), false)];
    }

    // 标题前缀
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut rest = line;
    let leading_hashes = rest.chars().take_while(|c| *c == '#').count();
    if leading_hashes > 0 && rest.chars().nth(leading_hashes) == Some(' ') {
        let (head, tail) = rest.split_at(leading_hashes + 1);
        out.push((head.to_string(), true));
        rest = tail;
    }

    let chars: Vec<char> = rest.chars().collect();
    let mut buf = String::new();
    let mut marker = String::new();
    let mut i = 0usize;
    let mut in_marker = false;

    while i < chars.len() {
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if two == "**" || two == "__" || two == "~~" {
            if !marker.is_empty() {
                out.push((std::mem::take(&mut marker), true));
            }
            if !buf.is_empty() {
                out.push((std::mem::take(&mut buf), false));
            }
            out.push((two, true));
            i += 2;
            continue;
        }
        if (chars[i] == '*' || chars[i] == '_' || chars[i] == '`') && !in_marker {
            if !buf.is_empty() {
                out.push((std::mem::take(&mut buf), false));
            }
            marker.push(chars[i]);
            out.push((std::mem::take(&mut marker), true));
            i += 1;
            continue;
        }
        if is_md_marker_char(chars[i]) && buf.is_empty() {
            out.push((chars[i].to_string(), true));
            i += 1;
            continue;
        }
        in_marker = false;
        buf.push(chars[i]);
        i += 1;
    }
    if !buf.is_empty() {
        out.push((buf, false));
    }
    out
}

fn compute_fences(lines: &[&str]) -> Vec<bool> {
    let mut v = Vec::with_capacity(lines.len());
    let mut inside = false;
    for l in lines {
        let t = l.trim_start();
        let is_fence = t.starts_with("```");
        if is_fence {
            v.push(true);
            inside = !inside;
        } else {
            v.push(inside);
        }
    }
    v
}

/// 角色 → 字形（斜体/加粗/删除线）。颜色仍走 `role_color`。
///
/// 用户验收："斜体等不能渲染"——原因是 Role 里根本没有强调档位，
/// 所有内容都是同一个正体字。现在 `*斜体*` 隐藏标记后真的会是斜体。
fn apply_role_style(job: &mut egui::text::LayoutJob, role: Role, color: egui::Color32) {
    use egui::TextFormat;
    // 叠加格式（UI-25）：属性从 `Role::emph_bits()` 来，嵌套时可能同时为真
    // （`**~~x~~**` = 粗 + 删）。以前这里按单一枚举值查表，内层一出现外层就丢。
    let (strong, italics, strike) = role.emph_bits();
    // **粗体必须真的换字体**：egui 没有 font_weight，唯一办法是切到注册过的 "bold" 家族。
    // 以前这里写的是 `let _ = strong;`——于是"隐藏标记"这条主渲染路径**从来不渲染粗体**
    // （用户报"任意状态下粗体不渲染"，就是这个）。
    let mut font_id = job.sections.first().map(|s| s.format.font_id.clone()).unwrap_or_default();
    if strong && crate::fonts::has_bold() {
        font_id.family = egui::FontFamily::Name("bold".into());
    }
    let fmt = TextFormat {
        font_id,
        color,
        italics,
        strikethrough: if strike { egui::Stroke::new(1.2_f32, color) } else { egui::Stroke::NONE },
        ..Default::default()
    };
    job.sections.push(egui::text::LayoutSection {
        leading_space: 0.0,
        byte_range: 0..0,
        format: fmt,
    });
}

/// 角色 → 颜色（语法六色见 docs/12-主题色板.md）
fn role_color(role: Role) -> egui::Color32 {
    match role {
        Role::Text => theme::ink(),
        Role::Emphasis
        | Role::Strong
        | Role::StrongEmphasis
        | Role::Strike
        | Role::StrongStrike
        | Role::EmphasisStrike
        | Role::StrongEmphasisStrike => theme::ink(),
        Role::Marker => theme::marker(),
        Role::ListMarker => theme::marker(),
        Role::Code => theme::ink(),
        Role::Link => theme::accent(),
        Role::Fence => theme::marker(),
        Role::Keyword => theme::syn_keyword(),
        Role::Str => theme::syn_string(),
        Role::Num => theme::syn_number(),
        Role::Comment => theme::syn_comment(),
        Role::Function => theme::syn_function(),
        Role::Type => theme::syn_type(),
        Role::Literal => theme::syn_number(),
    }
}

/// 词边界（中英文都按「字母/数字/下划线连续」算一个词）
///
/// 只在行内工作：行首/行尾一定是字符边界，逐字符前进/后退，
/// 不做「at-4..at」这种随意切片的加速——多字节字符（中文）会被切断，
/// ropey 会直接 panic（双击选词曾因此崩过）。
/// 双击选词（F-03）。
///
/// 直接调 `orditex_syntax::words::word_bounds` 有个坑：它遇到标点（中文逗号、括号、
/// 全角符号）返回的是**空区间** `(x, x)`，于是"双击标点 = 什么都没选中"，
/// 用户看到的就是"双击没反应"（真机复验 IX-03/F-03 就是点在了逗号上）。
/// 兜两级：空区间 → 取该处连续非空白；还是空 → 至少一个字符。
fn select_word(app: &mut OrditexApp, byte: usize) {
    use orditex_core::TextBuffer;
    let (line_no, _) = app.doc().buffer.byte_to_line_col(byte).unwrap_or((1, 0));
    let ls = app.doc().buffer.line_to_byte(line_no).unwrap_or(0);
    let line = app.doc().buffer.line(line_no).to_string();
    let local = byte.saturating_sub(ls).min(line.len());
    let (mut a, mut b) = match orditex_syntax::words::word_bounds(&line, local) {
        Some((ra, rb)) => (ls + ra, ls + rb),
        None => word_bounds(&app.doc().buffer, byte),
    };
    if a >= b && !line.is_empty() {
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let is_ws = |c: char| c == ' ' || c == '\t' || c == '\n' || c == '\u{3000}';
        let mut i = chars.iter().position(|(o, _)| *o >= local).unwrap_or(chars.len());
        if i >= chars.len() {
            i = chars.len() - 1;
        }
        let mut s = i;
        while s > 0 && !is_ws(chars[s - 1].1) {
            s -= 1;
        }
        let mut e = i;
        while e + 1 < chars.len() && !is_ws(chars[e + 1].1) {
            e += 1;
        }
        a = ls + chars[s].0;
        b = ls + chars[e].0 + chars[e].1.len_utf8();
    }
    if a >= b {
        if let Some(c) = line.get(local..).and_then(|s| s.chars().next()) {
            b = a + c.len_utf8();
        }
    }
    if a < b {
        app.doc_mut().anchor = Some(a);
        app.doc_mut().cursor = b;
        // 命令执行前选区可能被清掉（`app.sel_memo` 是那条兜底的第一手）。
        app.sel_memo = Some((a, b));
    }
    if std::env::var("ORDITEX_CLICK_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-click.log") {
            let _ = writeln!(f, "dblclick byte={byte} line={line_no} ls={ls} local={local} -> {a}..{b}");
        }
    }
}

fn word_bounds(buf: &orditex_core::DocBuffer, at: usize) -> (usize, usize) {
    use orditex_core::TextBuffer;
    let len = buf.len_bytes();
    let at = at.min(len);
    let line_no = buf.byte_to_line_col(at).map(|(l, _)| l).unwrap_or(1);
    let line_start = buf.line_to_byte(line_no).unwrap_or(0);
    let line = buf.line(line_no).to_string();
    let bytes = line.as_bytes();
    let line_len = line.len();
    let local = at.saturating_sub(line_start).min(line_len);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    // 往前：一次退一个字符
    let mut a = local;
    while a > 0 {
        let mut s = a - 1;
        while s > 0 && (bytes[s] & 0xC0) == 0x80 {
            s -= 1;
        }
        match line[s..a].chars().next() {
            Some(c) if is_word(c) => a = s,
            _ => break,
        }
    }
    // 往后：一次进一个字符
    let mut b = local;
    while b < line_len {
        let mut e = b + 1;
        while e < line_len && (bytes[e] & 0xC0) == 0x80 {
            e += 1;
        }
        match line[b..e].chars().next() {
            Some(c) if is_word(c) => b = e,
            _ => break,
        }
    }
    (line_start + a, line_start + b)
}

/// 光标所在段落（连续非空行）的行号区间，0 起；光标行是空行时只算它自己。
fn paragraph_of(lines: &[&str], cur: usize) -> (usize, usize) {
    if cur >= lines.len() || lines[cur].trim().is_empty() {
        return (cur, cur);
    }
    let mut a = cur;
    while a > 0 && !lines[a - 1].trim().is_empty() {
        a -= 1;
    }
    let mut b = cur;
    while b + 1 < lines.len() && !lines[b + 1].trim().is_empty() {
        b += 1;
    }
    (a, b)
}

/// 第 `idx` 个渲染字符的左边界 x（相对本行 galley 左缘）。直接读真实 galley 的字形位置，
/// 因此中文字距、英文字距、英文词距（含零宽哨兵）和绘制天然同源，不再另算前缀宽度。
pub(crate) fn glyph_x(galley: &egui::Galley, idx: usize) -> f32 {
    let Some(row) = galley.rows.first() else { return 0.0 };
    if let Some(g) = row.glyphs.get(idx) {
        g.pos.x
    } else if let Some(last) = row.glyphs.last() {
        last.pos.x + last.advance_width
    } else {
        0.0
    }
}

/// 纯文本（硬切长行 / 大文件路径）按同一套脚本分类排版：中文只吃中文字距，英文单词只吃
/// 英文字距，词间空格只吃词距。返回 `(job, 渲染文本, 原字符边界→渲染字符序号, 每个渲染字符的源码偏移)`。
pub(crate) struct PlainLayout {
    pub job: LayoutJob,
    pub display: String,
    /// len = 原文字符数 + 1；第 k 个原字符边界对应渲染文本里的第几个字符。
    pub boundaries: Vec<usize>,
    /// 每个渲染字符对应的原文字节偏移（零宽哨兵与它前面的空格共用偏移）。
    pub src: Vec<u32>,
}
pub(crate) fn layout_plain_text(text: &str, font: &FontId, color: egui::Color32, typo: &Typography) -> PlainLayout {
    let word_pt = typo.latin_word_pt();
    let word_on = word_pt.abs() > 0.001;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut job = LayoutJob::default();
    let mut display = String::with_capacity(text.len() + chars.len() / 4);
    let mut src = Vec::with_capacity(chars.len());
    let mut boundaries = Vec::with_capacity(chars.len() + 1);
    boundaries.push(0usize);
    let mut shown = 0usize;
    let mut i = 0usize;
    let fmt = |spacing: f32| TextFormat { font_id: font.clone(), color, extra_letter_spacing: spacing, ..Default::default() };
    while i < chars.len() {
        let (off, ch) = chars[i];
        if ch == ' ' || ch == '\u{00A0}' {
            if word_on {
                // [空格, 零宽哨兵] 同一段：egui 在两者之间只加这一段自己的间距，也就是可调词距。
                let mut pair = String::new();
                pair.push(ch);
                pair.push(WORD_GAP_SENTINEL);
                job.append(&pair, 0.0, fmt(word_pt));
                display.push(ch);
                display.push(WORD_GAP_SENTINEL);
                src.push(off as u32);
                src.push(off as u32);
                shown += 2;
            } else {
                job.append(&ch.to_string(), 0.0, fmt(0.0));
                display.push(ch);
                src.push(off as u32);
                shown += 1;
            }
            boundaries.push(shown);
            i += 1;
            continue;
        }
        let (cls, spacing) = if is_cjk_spacing_char(ch) { (SpacingClass::Cjk, typo.cjk_letter_pt()) } else { (SpacingClass::Latin, typo.latin_letter_pt()) };
        let mut buf = String::new();
        while i < chars.len() {
            let (o2, c2) = chars[i];
            if c2 == ' ' || c2 == '\u{00A0}' {
                break;
            }
            let c2_cls = if is_cjk_spacing_char(c2) { SpacingClass::Cjk } else { SpacingClass::Latin };
            if c2_cls != cls {
                break;
            }
            buf.push(c2);
            display.push(c2);
            src.push(o2 as u32);
            shown += 1;
            boundaries.push(shown);
            i += 1;
        }
        job.append(&buf, 0.0, fmt(spacing));
    }
    PlainLayout { job, display, boundaries, src }
}

// ======================= 软换行（仅 rich 路径） =======================
//
// 结构：
//   layout_line() 逐行给出「段边界（显示列）」，这里只缓存段边界与段数前缀和，
//   实际绘制时再按段把「可见字符流」切开 —— 不存文本，缓存很轻。
// 失效：文档版本 / 列宽 / 显示档位（CursorLine 档还要光标行）任一变化才重排。

/// 超过这个行数就不做软换行（速度优先，状态栏不提示）
const WRAP_MAX_LINES: usize = 5000;
/// 兜底：>3MB 的文本即使行数不多也不换行（段缓存 + 每帧切分都要吃内存）
const WRAP_MAX_BYTES: usize = 3_000_000;
/// 关掉软换行后，**单个逻辑行**超过这个字符数就按固定宽度硬切虚拟行。
/// 不切的话一行 500 万字节会整行造 galley：峰值 1.4GB、帧 589ms、还滚不动（PF-01）。
const HARD_SPLIT_CHARS: usize = 20_000;
/// 硬切时每个虚拟行多少字符（等宽字体下约 200 列）
const HARD_ROW_CHARS: usize = 200;

/// 超长行的虚拟行起点（字节偏移，末尾补 `line.len()`）。
///
/// 只在「这一行 > [`HARD_SPLIT_CHARS`]」时返回 `Some`；短行返回 `None`（走原来的整行一段）。
fn hard_row_starts(line: &str) -> Option<Vec<u32>> {
    // 先数一遍字符：绝大多数行在这一步就返回 None，不会白扫
    let nchars = line.chars().count();
    if nchars <= HARD_SPLIT_CHARS {
        return None;
    }
    let mut starts: Vec<u32> = Vec::with_capacity(nchars / HARD_ROW_CHARS + 2);
    starts.push(0);
    let mut i = 0usize;
    for (b, _) in line.char_indices() {
        if i > 0 && i % HARD_ROW_CHARS == 0 {
            starts.push(b as u32);
        }
        i += 1;
    }
    starts.push(line.len() as u32);
    Some(starts)
}

fn mode_tag(m: RenderMode) -> u8 {
    // 缓存键里的档位标记（0 = 全显示，1 = 隐藏，2 = 仅当前行）
    match m {
        RenderMode::All => 0,
        RenderMode::Hidden => 1,
        RenderMode::CursorLine => 2,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct WrapKey {
    doc: usize,
    version: u64,
    /// 文本内容哈希。版本号在 `DocBuffer::from_text` 之后恒为 1，
    /// 同一标签位换掉文档时（序号/版本都不变）会读到上一份文档的行边界。
    content: u64,
    cols: usize,
    /// 精确像素换行宽（千分之一 pt）。`cols` 取整不变但 avail_w 变了几个像素时也必须重排，否则小步拖轮廓不换行。
    wrap_w_milli: u32,
    mode: u8,
    /// 仅「仅当前行隐藏」档位参与，其余档位固定 0
    cursor_line: usize,
    /// 缩放（千分之一）。行高按字号算，缩放一变整份行高表就要重排（UI-21）
    zoom_milli: u32,
    /// 行距倍率（千分之一）。行高表依赖它，变了必须重排高度前缀和。
    line_milli: u32,
    /// 中文字距（千分之一逻辑点，含正负）。逐字测量宽度随它变化，必须重排换行。
    cjk_milli: i32,
    /// 英文字距（只在拉丁词内部）。
    latin_milli: i32,
    /// 英文词距（只在词间空格上）。
    word_milli: i32,
    /// F-10：光标所在的图片行（这一行显示源码，其余图片行渲染成块）
    image_edit_line: usize,
    /// F-11：图片宽度覆盖变了就 +1，逼着行高表重建
    image_epoch: u64,
}

/// 内容指纹：长度 + 首尾各 512 字节。够用且 O(1)，不扫全文。
fn content_hash(app: &OrditexApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let buf = &app.doc().buffer;
    let len = buf.len_bytes();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    len.hash(&mut h);
    let head_end = len.min(512);
    buf.slice(0..head_end).hash(&mut h);
    let tail_start = len.saturating_sub(512).max(head_end);
    if tail_start < len {
        buf.slice(tail_start..len).hash(&mut h);
    }
    h.finish()
}

/// 整行一段的哨兵（不换行时用）
const FULL_ROW: [(u32, u32); 1] = [(0, u32::MAX)];

struct WrapCacheData {
    key: WrapKey,
    /// 每行：[(起始显示列, 结束显示列)]；cols == 0 时为空（每行一段 / 硬切另算）
    rows: Vec<Vec<(u32, u32)>>,
    /// 每行之前的段数前缀和，len = 行数 + 1
    before: Vec<u32>,
    total: usize,
    /// 超长行的虚拟行起点（行号 → 每段起始字节，末尾是行尾）。只在不换行时才有。
    hard: std::collections::HashMap<usize, Vec<u32>>,
    /// 每个**段**（视觉行）的行高（像素，已含 zoom）。
    ///
    /// 标题行比正文行高（UI-21）：字号一变，行高、`ys` 前缀和、滚动与命中都得跟着变，
    /// 否则文字按新字号画、行偏移表还是旧的，点击和滚动会整体错位。
    heights: Vec<f32>,
    /// 段顶端 y 的前缀和，len = 段数 + 1。`ys[total]` 就是全文高度。
    ys: Vec<f32>,
}

impl WrapCacheData {
    fn rows_of(&self, line: usize) -> &[(u32, u32)] {
        match self.rows.get(line) {
            Some(r) if !r.is_empty() => r.as_slice(),
            _ => FULL_ROW.as_slice(),
        }
    }

    fn nrows(&self, line: usize) -> usize {
        let a = self.before.get(line).copied().unwrap_or(0) as usize;
        let b = self.before.get(line + 1).copied().unwrap_or(a as u32) as usize;
        (b.saturating_sub(a)).max(1)
    }

    /// 第 `row` 段的行高（像素）
    fn row_h(&self, row: usize) -> f32 {
        self.heights.get(row).copied().unwrap_or(0.0)
    }

    /// 第 `row` 段顶端相对内容顶的 y
    fn row_top(&self, row: usize) -> f32 {
        self.ys
            .get(row)
            .copied()
            .unwrap_or_else(|| self.ys.last().copied().unwrap_or(0.0))
    }

    /// 全文高度（像素）
    fn total_h(&self) -> f32 {
        self.ys.last().copied().unwrap_or(0.0)
    }

    /// 内容顶起算的像素 y → 覆盖它的段号（`ys` 单调不减，二分）
    fn row_at(&self, y: f32) -> usize {
        let n = self.heights.len();
        if n == 0 {
            return 0;
        }
        let idx = self.ys.partition_point(|&v| v <= y);
        idx.saturating_sub(1).min(n - 1)
    }

    /// 全局段号 → 逻辑行号（before 单调递增，二分）
    fn line_of(&self, row: usize) -> usize {
        let n = self.before.len().saturating_sub(1);
        if n == 0 {
            return 0;
        }
        let idx = self.before.partition_point(|&b| (b as usize) <= row);
        idx.saturating_sub(1).min(n - 1)
    }
}

/// 换行缓存：**留两格**（同进程多视口时主窗口和子窗口各有一份文档，
/// 只有一格会互相挤掉、每帧全文重排两遍）
static WRAP_CACHE: std::sync::Mutex<Vec<WrapCacheData>> = std::sync::Mutex::new(Vec::new());

/// 缓存槽数（= 同时可见的文档数上限）
const WRAP_SLOTS: usize = 2;

/// 建一次段表。`height_of(行号, 行文本)` 给出这一行占多高（标题行比正文行高，UI-21）。
///
/// 行高必须和段号在**同一处**算完：滚动位置、`visible_first_line`、命中测试都读同一份
/// `ys` 前缀和；谁再按"行号 × 统一行高"自己算一遍，就会整体错位。
fn build_wrap_cache(
    lines: &[&str],
    fences: &[bool],
    mode: RenderMode,
    cursor_line: Option<usize>,
    cols: usize,
    key: WrapKey,
    emph: &EmphChain,
    image_edit_line: usize,
    height_of: &dyn Fn(usize, &str) -> f32,
    px_wrap: Option<(&dyn Fn(usize, char) -> f32, f32)>,
) -> WrapCacheData {
    let n = lines.len();
    let mut before: Vec<u32> = Vec::with_capacity(n + 1);
    let mut heights: Vec<f32> = Vec::new();
    let mut ys: Vec<f32> = Vec::with_capacity(n + 1);
    let mut y = 0.0f32;
    ys.push(0.0);
    if cols == 0 {
        // 不换行：默认一行一段；超长行按固定字符宽度硬切（PF-01）
        let mut hard: std::collections::HashMap<usize, Vec<u32>> = Default::default();
        let mut acc: u32 = 0;
        for (i, line) in lines.iter().enumerate() {
            before.push(acc);
            let h = height_of(i, line);
            // F-10：图片块固定占一行（不参与超长行硬切）
            if crate::ui::imageblock::is_block_image(mode, line, i, image_edit_line) {
                heights.push(h);
                y += h;
                ys.push(y);
                acc += 1;
                continue;
            }
            let nrows = match hard_row_starts(line) {
                Some(starts) => {
                    let k = starts.len() - 1;
                    hard.insert(i, starts);
                    k
                }
                None => 1,
            };
            for _ in 0..nrows {
                heights.push(h);
                y += h;
                ys.push(y);
            }
            acc += nrows as u32;
        }
        before.push(acc);
        return WrapCacheData {
            key,
            rows: Vec::new(),
            before,
            total: acc as usize,
            hard,
            heights,
            ys,
        };
    }

    let mut rows: Vec<Vec<(u32, u32)>> = Vec::with_capacity(n);
    let mut acc: u32 = 0;
    for i in 0..n {
        before.push(acc);
        // F-10：图片行固定一段、不参与折行
        if crate::ui::imageblock::is_block_image(mode, lines[i], i, image_edit_line) {
            let h = height_of(i, lines[i]);
            heights.push(h);
            y += h;
            ys.push(y);
            acc += 1;
            rows.push(vec![(0, 0)]);
            continue;
        }
        let hide = mode.line_hidden(cursor_line == Some(i));
        let in_fence = fences.get(i).copied().unwrap_or(false);
        // 带跨行状态：不然隐藏档下「跨行粗体」那两行的列宽会和实际画出来的字对不上
        let (rs, _map) = if let Some((measure_line, max_w)) = px_wrap {
            // Measured metrics of this logical line's actual font/size (headings larger; code/normal body otherwise).
            orditex_syntax::layout_line_measured(lines[i], 0, hide, in_fence, emph.link(i), max_w, &|ch| measure_line(i, ch))
        } else {
            layout_line_link(lines[i], 0, hide, in_fence, cols, emph.link(i))
        };
        let mut v: Vec<(u32, u32)> = Vec::with_capacity(rs.len());
        for r in &rs {
            v.push((r.col_start as u32, r.col_end as u32));
        }
        if v.is_empty() {
            v.push((0, 0));
        }
        let h = height_of(i, lines[i]);
        for _ in 0..v.len() {
            heights.push(h);
            y += h;
            ys.push(y);
        }
        acc += v.len() as u32;
        rows.push(v);
    }
    before.push(acc);
    WrapCacheData { key, rows, before, total: acc as usize, hard: Default::default(), heights, ys }
}

/// 已画出的一个「段」：命中测试 / 选区 / 光标都按段定位
struct RowPaint {
    line: usize,
    pos: egui::Pos2,
    galley: std::sync::Arc<egui::Galley>,
    /// 本段用的字体（标题行比正文行大：量坐标必须用它，不能再用整篇统一那个）
    font: FontId,
    /// 本段所在视觉行的顶端 y 与高度
    row_top: f32,
    row_h: f32,
    /// 本段可见文本（已隐藏标记）
    text: String,
    /// 每个字符的源码字节（行内相对）
    src: Vec<u32>,
    /// 段首 / 段尾源码字节（行内相对，开区间）
    row_start: usize,
    row_end: usize,
}

/// 一行（逻辑行）在某一帧里的可见字符流：字符 + 颜色角色 + 源码字节
struct LineMemo {
    line: usize,
    chars: Vec<(char, Role, u32)>,
    /// 每个字符的起始显示列（中文算 2 列）
    col_at: Vec<u32>,
}


/// 把查找命中画成底色条。
///
/// 命中可能有 2 万条、可见行只有几十行：所以**按行**遍历（行少），
/// 每行在升序命中表里二分出覆盖它的那几条，而不是拿命中表去撞所有行。
fn paint_find_hits(
    ui: &egui::Ui,
    painter: &egui::Painter,
    painted: &[RowPaint],
    starts: &[usize],
    hits: &[(usize, usize)],
    current: usize,
) {
    for rp in painted {
        let line_base = starts.get(rp.line).copied().unwrap_or(0);
        let rs = line_base + rp.row_start;
        let re = line_base + rp.row_end;
        let mut i = hits.partition_point(|(s, _)| *s < rs);
        if i > 0 {
            i -= 1;
        }
        while let Some(&(a, b)) = hits.get(i) {
            if a >= re {
                break;
            }
            let lo = a.max(rs).saturating_sub(line_base);
            let hi = b.min(re).saturating_sub(line_base);
            let nchars = rp.text.chars().count();
            let n0 = rp.src.partition_point(|&x| (x as usize) < lo).min(nchars);
            let x1 = rp.pos.x + glyph_x(&rp.galley, n0);
            let x2 = if hi > lo {
                let n1 = rp.src.partition_point(|&x| (x as usize) < hi).min(nchars);
                rp.pos.x + glyph_x(&rp.galley, n1)
            } else {
                // 0 宽命中（正则的 `^`）：给一根 2px 的竖条，否则画不出来就是"搜不到"
                x1 + 2.0
            };
            let rect = Rect::from_min_max(
                egui::pos2(x1, rp.pos.y - 1.0),
                egui::pos2(x2.max(x1 + 1.0), rp.pos.y + rp.galley.size().y + 1.0),
            );
            let cur = i == current;
            painter.rect_filled(
                rect,
                Rounding::same(2.0),
                if cur { theme::find_current() } else { theme::find_wash() },
            );
            if cur {
                painter.rect_stroke(rect, Rounding::same(2.0), Stroke::new(1.0_f32, theme::find_edge()));
            }
            i += 1;
        }
    }
}

/// 行表缓存（PF-08）：以前每帧 `buffer.slice(..).to_string()` 复制全文、再 `split('\n')`，
/// 1MB 文档就是每帧 1MB 的复制 + 上千次切分，4.9MB 时单帧 10ms。
///
/// 现在按 (活动文档, 版本号, 内容指纹) 缓存；文档没改就直接复用，
/// 每帧只剩「把每行切出来做成 &str 列表」这点 O(行数) 的工作。
pub(crate) struct LinesCache {
    key: (usize, u64, u64),
    text: std::sync::Arc<String>,
    /// 每行的字节区间（不含换行符）
    ranges: Vec<(usize, usize)>,
    /// 每行起始字节偏移（含上一行的换行），用于光标/坐标换算
    starts: Vec<usize>,
    fences: Vec<bool>,
    code_span: Vec<Option<(bool, bool)>>,
    fence_start_of: Vec<usize>,
    /// 跨行强调链（`**a` / `b**`）：每行一份 entry/exit，渲染与换行都必须用它
    emph: EmphChain,
}

fn build_lines_cache(key: (usize, u64, u64), text: String) -> LinesCache {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    let mut start = 0usize;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(start);
            ranges.push((start, i));
            start = i + 1;
        }
    }
    starts.push(start);
    ranges.push((start, text.len()));

    let text = std::sync::Arc::new(text);
    let lines: Vec<&str> = ranges.iter().map(|(a, b)| &text[*a..*b]).collect();
    let fences = compute_fences(&lines);

    // 代码块首末行（用于圆角）：Some((is_first, is_last))
    let mut code_span: Vec<Option<(bool, bool)>> = vec![None; lines.len()];
    {
        let mut s: Option<usize> = None;
        for i in 0..lines.len() {
            if lines[i].trim_start().starts_with("```") {
                match s {
                    None => s = Some(i),
                    Some(b) => {
                        for k in b..=i {
                            code_span[k] = Some((k == b, k == i));
                        }
                        s = None;
                    }
                }
            }
        }
        if let Some(b) = s {
            for k in b..lines.len() {
                code_span[k] = Some((k == b, k == lines.len() - 1));
            }
        }
    }

    // 每个围栏块：起始行
    let mut fence_start_of: Vec<usize> = vec![0; lines.len()];
    {
        let mut s = 0usize;
        for i in 0..lines.len() {
            if lines[i].trim_start().starts_with("```")
                && (i == 0 || !lines[i - 1].trim_start().starts_with("```"))
            {
                s = i;
            }
            fence_start_of[i] = s;
        }
    }

    // 跨行强调：整篇扫一遍（`**跨行粗体：第一行开头` / `第二行结尾**` 这种）
    let emph = EmphChain::build(&lines, &fences);

    LinesCache { key, text, ranges, starts, fences, code_span, fence_start_of, emph }
}

/// 取当前帧的行表（必要时重建）。重建次数记在 `app.lines_rebuilds` 上，供测试断言。
fn lines_for(app: &mut OrditexApp) -> std::sync::Arc<LinesCache> {
    let key = (app.active, app.doc().buffer.version(), content_hash(app));
    // 缓存挂在 app 上（不是全局）：同一进程里可能同时有多个 OrditexApp（测试并行跑多个用例），
    // 全局缓存会互相顶掉，反而每帧都重建。
    if let Some(c) = &app.lines_cache {
        if c.key == key {
            return c.clone();
        }
    }
    let text = app.doc().buffer.slice(0..app.doc().buffer.len_bytes()).to_string();
    let cache = std::sync::Arc::new(build_lines_cache(key, text));
    app.lines_cache = Some(cache.clone());
    app.lines_rebuilds += 1;
    cache
}

/// F-15 第二半：缺图占位块作为「重新选择图片」按钮时的读屏名字。
///
/// 有 alt 用 alt（trim 后），没有就退回 src 原文——和 Image 节点一样尽量说清是哪一张。
pub fn image_reselect_a11y_name(alt: &str, src: &str, zh: bool) -> String {
    let alt = alt.trim();
    let target = if alt.is_empty() { src } else { alt };
    if zh {
        format!("重新选择图片：{target}")
    } else {
        format!("Choose a replacement image: {target}")
    }
}

/// F-15：图片块在读屏器（accesskit）里的名字。
///
/// - 正常显示：alt（trim 后非空）；alt 为空退回文件名（src 的最后一段），
///   文件名也拿不到时退回本地化的「图片」/「Image」
/// - 缺图 / 解码失败：保留 alt 并带上缺失状态与 src，读屏器能念出是哪张图没显示
pub fn image_block_a11y_name(alt: &str, src: &str, ok: bool, zh: bool) -> String {
    let alt = alt.trim();
    let file = src.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(src);
    if ok {
        if !alt.is_empty() {
            return alt.to_string();
        }
        if !file.is_empty() {
            return file.to_string();
        }
        return if zh { "图片".to_string() } else { "Image".to_string() };
    }
    if alt.is_empty() {
        if zh {
            format!("图片缺失：{src}")
        } else {
            format!("Image missing: {src}")
        }
    } else if zh {
        format!("{alt}（图片缺失：{src}）")
    } else {
        format!("{alt} (image missing: {src})")
    }
}

/// 可拖页边轮廓的四条边。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarginEdge { Left, Right, Top, Bottom }

/// 版心几何：绘制、滚动、命中与轮廓手柄共用同一份坐标，杜绝各算一套漂移。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageLayout {
    pub text_x: f32,
    pub text_right: f32,
    pub top_pad: f32,
    pub bottom_pad: f32,
    pub avail_w: f32,
    pub gutter_right: f32,
    pub page_box: Rect,
    pub margins: crate::config::PageMargins,
}
impl Default for PageLayout {
    fn default() -> Self {
        Self {
            text_x: 0.0, text_right: 0.0, top_pad: 0.0, bottom_pad: 0.0, avail_w: 0.0, gutter_right: 0.0,
            page_box: Rect::NOTHING, margins: crate::config::PageMargins::default(),
        }
    }
}
impl PageLayout {
    /// 正文水平裁剪范围：左起 text_x、右到 text_right（不压右侧 16px 滚动条带），纵向仍按整个 pane 裁剪让滚动平滑。
    pub fn text_clip_rect(&self, pane: Rect) -> Rect {
        Rect::from_min_max(egui::pos2(self.text_x, pane.top()), egui::pos2(self.text_right, pane.bottom()))
    }

    /// 四条轮廓线各自 12px（±6）宽的手柄热区。
    pub fn handle_rects(&self) -> [(MarginEdge, Rect); 4] {
        let (l, r, t, b) = (self.page_box.left(), self.page_box.right(), self.page_box.top(), self.page_box.bottom());
        [
            (MarginEdge::Left, Rect::from_min_max(egui::pos2(l - 6.0, t - 6.0), egui::pos2(l + 6.0, b + 6.0))),
            (MarginEdge::Right, Rect::from_min_max(egui::pos2(r - 6.0, t - 6.0), egui::pos2(r + 6.0, b + 6.0))),
            (MarginEdge::Top, Rect::from_min_max(egui::pos2(l - 6.0, t - 6.0), egui::pos2(r + 6.0, t + 6.0))),
            (MarginEdge::Bottom, Rect::from_min_max(egui::pos2(l - 6.0, b - 6.0), egui::pos2(r + 6.0, b + 6.0))),
        ]
    }
}

/// 统一页边距几何：行号画在左边距内（右对齐到 text_x-10），text_x 即左页边内缘；正文右缘不越过右侧 24px 安全带。
pub fn compute_page_layout(rect: Rect, margins: crate::config::PageMargins, _line_numbers: bool, char_w: f32) -> PageLayout {
    // 纯几何层只做硬安全夹紧（版心不夹没、单边不超硬上限）；Typora 式被动舒适适配由帧首
    // `app.sync_page_margins_for_pane` 按窗格尺寸变化统一完成，保证拖好的边距松手后 1:1 显示不弹回。
    let m = margins.clamped_hard_for_pane(rect.width(), rect.height());
    let text_x = rect.left() + m.left;
    let right_bound = (rect.right() - 24.0).max(text_x);
    let text_right = (rect.right() - m.right).min(right_bound);
    let avail_w = (text_right - text_x).max(char_w * 4.0);
    let top_pad = m.top;
    let bottom_pad = m.bottom;
    let top_y = rect.top() + top_pad;
    let bot_y = (rect.bottom() - bottom_pad).max(top_y + 16.0);
    let page_box = Rect::from_min_max(egui::pos2(text_x, top_y), egui::pos2(text_right, bot_y));
    let gutter_right = (text_x - 10.0).max(rect.left() + 8.0).min(text_x - 4.0);
    PageLayout { text_x, text_right, top_pad, bottom_pad, avail_w, gutter_right, page_box, margins: m }
}

/// 命中手柄：四角重叠时按到四条轮廓线的垂直距离取最近的一条。
pub fn hit_margin_handle(p: egui::Pos2, handles: &[(MarginEdge, Rect); 4]) -> Option<MarginEdge> {
    let mut best: Option<(MarginEdge, f32)> = None;
    for (edge, r) in handles {
        if !r.contains(p) { continue; }
        let d = match edge {
            MarginEdge::Left => (p.x - r.center().x).abs(),
            MarginEdge::Right => (p.x - r.center().x).abs(),
            MarginEdge::Top => (p.y - r.center().y).abs(),
            MarginEdge::Bottom => (p.y - r.center().y).abs(),
        };
        if best.map(|(_, bd)| d < bd).unwrap_or(true) { best = Some((*edge, d)); }
    }
    best.map(|(e, _)| e)
}

/// 主动拖拽某一条轮廓手柄时的夹紧：只夹正在拖的这一条边（不挤动其它三边、不走舒适水位分配），
/// 结果满足硬安全边界（因此松手后与 `compute_page_layout` 完全一致、不弹回，手柄与鼠标 1:1 跟手）。
pub fn clamp_for_drag_edge(mut m: crate::config::PageMargins, edge: MarginEdge, pane_w: f32, pane_h: f32) -> crate::config::PageMargins {
    let (max_each_x, max_each_y, max_sum_x, max_sum_y) = crate::config::PageMargins::hard_limits(pane_w, pane_h);
    match edge {
        MarginEdge::Left => {
            let cap = max_each_x.min((max_sum_x - m.right).max(0.0)).max(0.0);
            m.left = m.left.clamp(0.0, cap);
        }
        MarginEdge::Right => {
            let cap = max_each_x.min((max_sum_x - m.left).max(0.0)).max(0.0);
            m.right = m.right.clamp(0.0, cap);
        }
        MarginEdge::Top => {
            let cap = max_each_y.min((max_sum_y - m.bottom).max(0.0)).max(0.0);
            m.top = m.top.clamp(0.0, cap);
        }
        MarginEdge::Bottom => {
            let cap = max_each_y.min((max_sum_y - m.top).max(0.0)).max(0.0);
            m.bottom = m.bottom.clamp(0.0, cap);
        }
    }
    m
}

/// 轮廓手柄交互（在正文点击/光标逻辑之前跑）：返回 margin_pointer_busy，供 I-beam/右键/定位/扩选统一避让。
pub fn interact_margin_guides(ui: &mut egui::Ui, rect: Rect, page: PageLayout, app: &mut OrditexApp) -> bool {
    let handles = page.handle_rects();
    app.last_margin_hit_rects = handles.to_vec();
    app.margin_guides_drawn = true;

    let (pointer_down, pointer_pressed, hover_pos, press_origin, cur_pos) = ui.input(|i| (
        i.pointer.primary_down(),
        i.pointer.primary_pressed(),
        i.pointer.hover_pos().or(i.pointer.interact_pos()),
        i.pointer.press_origin(),
        i.pointer.interact_pos(),
    ));

    if let Some(edge) = app.margin_drag {
        if pointer_down {
            if let (Some((start_p, start_m)), Some(cur)) = (app.margin_drag_origin, cur_pos) {
                let (dx, dy) = (cur.x - start_p.x, cur.y - start_p.y);
                let mut m = start_m;
                match edge {
                    MarginEdge::Left => { m.left += dx; m.auto_x = false; }
                    MarginEdge::Right => { m.right -= dx; m.auto_x = false; }
                    // 只有主动拖上边距才把上边距从「响应式默认（小窗 0 / 大窗 35）」切为固定手调值；
                    // 拖下边距/左右边距不冻结上边距，上边距继续跟随窗口宽度取默认。
                    MarginEdge::Top => { m.top += dy; m.auto_top = false; }
                    MarginEdge::Bottom => m.bottom -= dy,
                }
                // 只夹当前拖动的这一条边：其它三边保持拖动起点时的显示值，不联动缩边、不跳变。
                let m = clamp_for_drag_edge(m, edge, rect.width(), rect.height());
                app.page_margins = m;
                app.config.page_margins = m;
                app.margin_pane_size = Some([rect.width(), rect.height()]);
            }
        } else {
            let m0 = app.margin_drag_origin.map(|(_, m0)| m0);
            if m0.map(|m0| !m0.pos_eq(&app.page_margins)).unwrap_or(true) {
                // 真正拖动了数值：把当前显示边距（含手动模式的 auto_x=false / auto_top=false）一次性持久化。
                app.config.page_margins = app.page_margins;
                app.persist_config();
            } else if let Some(m0) = m0 {
                // 原地单击未移动：恢复按下瞬间的 auto_x / auto_top（拖上边距的按下帧曾把 auto_top 置 false），
                // 不改数值、不写盘（保持「单击轮廓不写配置」契约）。
                app.page_margins.auto_x = m0.auto_x;
                app.config.page_margins.auto_x = m0.auto_x;
                app.page_margins.auto_top = m0.auto_top;
                app.config.page_margins.auto_top = m0.auto_top;
            }
            app.margin_drag = None;
            app.margin_drag_origin = None;
        }
    } else if pointer_pressed {
        if let (Some(hp), Some(origin)) = (hover_pos, press_origin) {
            let on_ed = ui.ctx().layer_id_at(origin).map(|l| l == ui.layer_id()).unwrap_or(false);
            if rect.contains(origin) && origin.x <= rect.right() - 16.0 && on_ed {
                if let Some(edge) = hit_margin_handle(hp, &handles) {
                    app.margin_drag = Some(edge);
                    app.margin_drag_origin = Some((origin, page.margins));
                }
            }
        }
    }

    let my_layer = ui.layer_id();
    let hover_edge = if let Some(e) = app.margin_drag {
        Some(e)
    } else {
        hover_pos.and_then(|p| {
            let on_ed = ui.ctx().layer_id_at(p).map(|l| l == my_layer).unwrap_or(false);
            if rect.contains(p) && p.x <= rect.right() - 16.0 && on_ed { hit_margin_handle(p, &handles) } else { None }
        })
    };
    app.margin_hover_edge = hover_edge;

    if let Some(e) = app.margin_drag.or(hover_edge) {
        ui.ctx().set_cursor_icon(match e {
            MarginEdge::Left | MarginEdge::Right => egui::CursorIcon::ResizeHorizontal,
            MarginEdge::Top | MarginEdge::Bottom => egui::CursorIcon::ResizeVertical,
        });
        ui.ctx().request_repaint();
    }

    app.margin_drag.is_some()
        || hover_edge.is_some()
        || (pointer_down && press_origin.map(|o| handles.iter().any(|(_, r)| r.contains(o))).unwrap_or(false))
}

fn dash_line(p: &egui::Painter, a: egui::Pos2, b: egui::Pos2, stroke: Stroke, dash: f32, gap: f32) {
    let d = b - a;
    let len = d.length();
    if len <= 0.01 { return; }
    let dir = d / len;
    let mut s = 0.0;
    while s < len {
        let e = (s + dash).min(len);
        p.line_segment([a + dir * s, a + dir * e], stroke);
        s += dash + gap;
    }
}

/// 绘制页框轮廓、四边中点握把与拖动数值气泡（放在正文/光标画完之后，视觉最上层）。
pub fn paint_margin_guides(ui: &mut egui::Ui, page: &PageLayout, app: &OrditexApp) {
    if !app.margin_guides_drawn { return; }
    let p = ui.painter();
    let pb = page.page_box;
    let active = app.margin_drag.or(app.margin_hover_edge);
    let idle_col = theme::accent().gamma_multiply(0.45);
    let idle_st = Stroke::new(1.0, idle_col);
    dash_line(&p, egui::pos2(pb.left(), pb.top()), egui::pos2(pb.left(), pb.bottom()), idle_st, 5.0, 4.0);
    dash_line(&p, egui::pos2(pb.right(), pb.top()), egui::pos2(pb.right(), pb.bottom()), idle_st, 5.0, 4.0);
    dash_line(&p, egui::pos2(pb.left(), pb.top()), egui::pos2(pb.right(), pb.top()), idle_st, 5.0, 4.0);
    dash_line(&p, egui::pos2(pb.left(), pb.bottom()), egui::pos2(pb.right(), pb.bottom()), idle_st, 5.0, 4.0);

    let edges = [
        (MarginEdge::Left, egui::pos2(pb.left(), pb.top()), egui::pos2(pb.left(), pb.bottom())),
        (MarginEdge::Right, egui::pos2(pb.right(), pb.top()), egui::pos2(pb.right(), pb.bottom())),
        (MarginEdge::Top, egui::pos2(pb.left(), pb.top()), egui::pos2(pb.right(), pb.top())),
        (MarginEdge::Bottom, egui::pos2(pb.left(), pb.bottom()), egui::pos2(pb.right(), pb.bottom())),
    ];
    for (e, a, b) in edges {
        if active == Some(e) {
            p.line_segment([a, b], Stroke::new(1.5, theme::accent()));
        }
        let c = a + (b - a) * 0.5;
        let sz = match e {
            MarginEdge::Left | MarginEdge::Right => Vec2::new(5.0, 16.0),
            MarginEdge::Top | MarginEdge::Bottom => Vec2::new(16.0, 5.0),
        };
        let gr = Rect::from_center_size(c, sz);
        p.rect_filled(gr, Rounding::same(2.5), theme::surface());
        p.rect_stroke(gr, Rounding::same(2.5), Stroke::new(1.0, if active == Some(e) { theme::accent() } else { theme::accent().gamma_multiply(0.65) }));
    }

    if let Some(e) = app.margin_drag {
        let zh = app.lang == crate::i18n::Lang::Zh;
        let m = page.margins;
        let label = match e {
            MarginEdge::Left => if zh { format!("左边距 {} pt · 正文宽 {} pt", m.left.round() as i32, (pb.width()).round() as i32) } else { format!("Left margin {} pt · width {} pt", m.left.round() as i32, pb.width().round() as i32) },
            MarginEdge::Right => if zh { format!("右边距 {} pt · 正文宽 {} pt", m.right.round() as i32, pb.width().round() as i32) } else { format!("Right margin {} pt · width {} pt", m.right.round() as i32, pb.width().round() as i32) },
            MarginEdge::Top => if zh { format!("上边距 {} pt · 正文高 {} pt", m.top.round() as i32, pb.height().round() as i32) } else { format!("Top margin {} pt · height {} pt", m.top.round() as i32, pb.height().round() as i32) },
            MarginEdge::Bottom => if zh { format!("下边距 {} pt · 正文高 {} pt", m.bottom.round() as i32, pb.height().round() as i32) } else { format!("Bottom margin {} pt · height {} pt", m.bottom.round() as i32, pb.height().round() as i32) },
        };
        let font = FontId::new(11.5, egui::FontFamily::Proportional);
        let galley = p.layout_no_wrap(label, font, theme::ink());
        let pane = app.last_editor_rect;
        let cur = ui.input(|i| i.pointer.interact_pos()).unwrap_or_else(|| pb.center());
        let sz = galley.size() + Vec2::new(18.0, 10.0);
        let mut pr = Rect::from_min_size(egui::pos2(cur.x + 16.0, cur.y - sz.y - 10.0), sz);
        if pr.right() > pane.right() - 6.0 { pr = pr.translate(egui::vec2(pane.right() - 6.0 - pr.right(), 0.0)); }
        if pr.left() < pane.left() + 6.0 { pr = pr.translate(egui::vec2(pane.left() + 6.0 - pr.left(), 0.0)); }
        if pr.top() < pane.top() + 6.0 { pr = pr.translate(egui::vec2(0.0, pane.top() + 6.0 - pr.top())); }
        if pr.bottom() > pane.bottom() - 6.0 { pr = pr.translate(egui::vec2(0.0, pane.bottom() - 6.0 - pr.bottom())); }
        p.rect_filled(pr, Rounding::same(theme::RADIUS_SMALL), theme::surface());
        p.rect_stroke(pr, Rounding::same(theme::RADIUS_SMALL), Stroke::new(1.0, theme::line_soft()));
        p.galley(egui::pos2(pr.left() + 9.0, pr.top() + 5.0), galley, theme::ink());
    }
}

pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    app.margin_guides_drawn = false;
    if app.is_project_empty() {
        app.margin_drag = None;
        app.margin_drag_origin = None;
        app.margin_hover_edge = None;
        app.last_margin_hit_rects.clear();
        app.last_editor_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, Rounding::ZERO, theme::paper());
        let resp = ui.interact(rect, egui::Id::new("project_empty_editor"), Sense::click());
        let hint = if app.lang == crate::i18n::Lang::Zh { "双击创建文字" } else { "Double-click to start writing" };
        painter.text(rect.center(), Align2::CENTER_CENTER, hint, egui::FontId::new(13.0, egui::FontFamily::Proportional), theme::ink_faint());
        if resp.double_clicked() {
            // The placeholder is virtual; only this gesture (or the tab-bar +) creates a real 未命名.md in the project root.
            app.new_doc();
        }
        return;
    }
    let _ = ui.interact(rect, egui::Id::new("editor_area"), Sense::click_and_drag());
    app.last_editor_rect = rect;
    // 窗格尺寸变化（全屏↔小窗、最大化↔还原、侧栏伸缩）时按 config.page_margins 做被动舒适适配（只改运行时显示值）；
    // 必须在 page_before 之前跑，保证本帧轮廓手柄、文字与版心几何同步。
    app.sync_page_margins_for_pane(rect.width(), rect.height());
    let typo = Typography::for_app(app);
    let zoom = typo.zoom;
    let line_spacing = typo.line_spacing;
    let ppp = ui.ctx().pixels_per_point().max(1.0);
    let font = font_for_size(body_font_size(zoom), ppp);
    let char_w = ui.ctx().fonts(|f| f.layout_no_wrap("a".into(), font.clone(), theme::ink()).size().x).max(1.0);
    let will_welcome = app.doc().buffer.len_bytes() == 0 && app.doc().show_welcome && !app.palette_open;
    let show_guides = app.margin_guides && !will_welcome;
    let page_before = compute_page_layout(rect, app.page_margins, app.line_numbers, char_w);
    let margin_busy = if show_guides {
        interact_margin_guides(ui, rect, page_before, app)
    } else {
        app.margin_drag = None;
        app.margin_drag_origin = None;
        app.margin_hover_edge = None;
        app.last_margin_hit_rects.clear();
        false
    };
    // 拖动手柄已在本帧前段更新 page_margins：用新边距重算当帧版心，文字/握把/探针同帧同步不滞后。
    let page = compute_page_layout(rect, app.page_margins, app.line_numbers, char_w);
    app.last_page_layout = page;
    if show_guides { app.last_margin_hit_rects = page.handle_rects().to_vec(); }
    // Pointer ownership for the self-drawn scrollbar: a press that began in its 16px right-edge hit band
    // remains a scrollbar gesture even after the pointer wanders over the text. It must never anchor,
    // extend or restyle a text selection, nor show the I-beam while the button is held.
    const SCROLLBAR_HIT_W: f32 = 16.0;
    let scrollbar_gesture = ui.input(|i| {
        i.pointer.any_down() && i.pointer.press_origin().map(|o| rect.contains(o) && o.x > rect.right() - SCROLLBAR_HIT_W).unwrap_or(false)
    });
    // 鼠标停在正文上时给 I-beam（文本光标），而不是默认箭头。
    // 排除右侧滚动条那一条：那里应该是箭头（拖动条的语义不是"插入文字"）。
    {
        let on_scrollbar = ui
            .input(|i| i.pointer.hover_pos())
            .map(|p| p.x > rect.right() - 16.0)
            .unwrap_or(false);
        if ui.rect_contains_pointer(rect)
            && !on_scrollbar
            && !scrollbar_gesture
            && !margin_busy
            && !app.palette_open
            && !app.prefs_open
            && app.close_confirm.is_none()
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
    }
    let painter = ui.painter_at(rect);
    let text_painter = ui.painter_at(page.text_clip_rect(rect));
    painter.rect_filled(rect, Rounding::ZERO, theme::paper());
    // 连续预览 R2：分界装饰探针每帧重算；普通文档/欢迎页/分片路径一律为空。
    app.stitch_dividers.clear();

    // 右键菜单（D1 的可视化格式入口 + B13a 的"连标记复制"都在这儿）
    if ui.input(|i| i.pointer.secondary_clicked()) && !margin_busy && ui.rect_contains_pointer(rect) {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            app.editor_menu = Some(pos);
        }
    }
    if app.editor_menu.is_some() {
        draw_editor_menu(ui.ctx(), app);
    }

    // 空文档 → 欢迎页（bento 卡片）。
    //
    // 只有"启动时那个初始空白文档"才显示（`show_welcome`）；**新建出来的文档直接是
    // 可编辑空页** —— 以前判断只看"buffer 为空"，于是 Ctrl+N 之后永远停在欢迎页，
    // 光标放不进去、打字也看不见（用户报的"新建文件为什么永远是欢迎页"）。
    // 另外：欢迎页上随便敲一个字，就当场切到编辑态，这一帧的输入照常落进正文。
    if app.doc().buffer.len_bytes() == 0 && app.doc().show_welcome && !app.palette_open {
        let typing = ui.input(|i| {
            i.events.iter().any(|e| match e {
                egui::Event::Text(t) => !t.is_empty(),
                egui::Event::Key { pressed: true, key, .. } => matches!(
                    key,
                    egui::Key::Enter | egui::Key::Space | egui::Key::Backspace
                ),
                egui::Event::Paste(t) => !t.is_empty(),
                _ => false,
            })
        });
        if typing {
            app.doc_mut().show_welcome = false;
        } else {
            draw_welcome(ui, rect, app);
            return;
        }
    }

    // 大文件（分片缓冲）→ 只渲染可见行、关闭标记
    if app.doc().buffer.is_chunked() {
        draw_large(ui, rect, app, page, margin_busy);
        return;
    }

    let cjk_pt = typo.cjk_letter_pt();
    let latin_pt = typo.latin_letter_pt();
    let word_pt = typo.latin_word_pt();
    let render_mode = app.render_mode;
    // 字号**对齐到物理像素整数**：`15pt × 1.5 = 22.5px` 这种半像素会让字形插值发糊
    // （用户："项目里很多字都发糊"）。先把目标 px 四舍五入，再换回 points。
    let row_h = ui.ctx().fonts(|f| f.row_height(&font));
    // 正文行高 = 字体行高 × 用户在首选项里设定的行距倍率（默认 1.66）
    let line_h = row_h * line_spacing;
    // 切档还原（`record_scroll_anchor`）要用真实行高把像素偏移换成行号
    app.last_line_h = line_h;

    // 行表：按 (文档, 版本, 内容指纹) 缓存（PF-08）。文档没改就不重建，
    // 避免每帧复制全文 + split。
    let cache = lines_for(app);
    let lines: Vec<&str> = cache.ranges.iter().map(|(a, b)| &cache.text[*a..*b]).collect();
    // 行表里的跨行强调链：本帧渲染与换行都用它（`cache` 下面会被换行缓存遮蔽）
    let emph_chain = cache.emph.clone();
    let fences = &cache.fences;
    let _code_span = &cache.code_span;
    let fence_start_of = &cache.fence_start_of;
    let starts = &cache.starts;
    // 围栏内一律按纯文本画（不再按语言着色）
    let lang_for_fence = Lang::Plain;

    // 行号画在左页边距内，text_x 即左页边内缘；四边留白均来自 PageMargins（pt，不随 zoom 缩放）。
    let text_x = page.text_x;
    let top_pad = page.top_pad;
    let bottom_pad = page.bottom_pad;
    let avail_w = page.avail_w;
    // 关换行的两种情况：用户关掉；行数 > 5000（速度优先，不往状态栏写东西）
    let wrap_on = app.wrap && lines.len() <= WRAP_MAX_LINES && cache.text.len() <= WRAP_MAX_BYTES;
    let cols = if wrap_on { ((avail_w / char_w).floor() as usize).max(4) } else { 0 };

    // F-10 图片：可用正文宽度（= 换行列宽，换行缓存 key 里的 cols 能覆盖它）
    let img_content_w = if cols > 0 { cols as f32 * char_w } else { avail_w };
    app.sync_image_widths();
    let img_base = app.doc_base_dir();
    let img_widths = app.image_widths.clone();

    let cursor_byte = app.doc().cursor;
    let sel = app.doc().selection();
    let cursor_line = lines.iter().enumerate().position(|(i, l)| {
        let s = starts[i];
        cursor_byte >= s && cursor_byte <= s + l.len()
    });

    // F-10：光标所在的图片行显示源码（可改路径）；全显示档一律是源码
    let image_edit_line = if matches!(render_mode, orditex_syntax::RenderMode::All) {
        usize::MAX
    } else {
        cursor_line
            .filter(|&cl| {
                lines
                    .get(cl)
                    .map(|l| crate::ui::imageblock::parse_image_line(l).is_some())
                    .unwrap_or(false)
            })
            .unwrap_or(usize::MAX)
    };

    // F-02 专注模式已撤除：底层旧字段即便被手改为 true 也不再降其他段落明度（不参与排版/绘制）。
    let focus_para: Option<(usize, usize)> = None;
    let _ = cursor_line;

    // ---- 段数缓存：只在版本 / 列宽 / 档位（CursorLine 还要光标行）变化时重排全文 ----
    let key = WrapKey {
        doc: app.active,
        version: app.doc().buffer.version(),
        content: content_hash(app),
        cols,
        wrap_w_milli: (avail_w * 1000.0).round().max(0.0) as u32,
        mode: mode_tag(render_mode),
        // 两档之后"光标行"不再影响排版，缓存键里固定 0
        cursor_line: 0,
        zoom_milli: (zoom * 1000.0).round().max(0.0) as u32,
        line_milli: (line_spacing * 1000.0).round().max(0.0) as u32,
        cjk_milli: (cjk_pt * 1000.0).round() as i32,
        latin_milli: (latin_pt * 1000.0).round() as i32,
        word_milli: (word_pt * 1000.0).round() as i32,
        image_edit_line,
        image_epoch: app.image_epoch,
    };
    // 一行占多高：行首块类型 → 字号 → 字体行高 × 行距（UI-21）。
    // 建表时一次性算完，画、滚、点都读同一份 `ys`。
    let height_of = {
        let ctx_h = ui.ctx().clone();
        let img_base_h = img_base.clone();
        let img_w_h = img_widths.clone();
        move |i: usize, line: &str| -> f32 {
            if crate::ui::imageblock::is_block_image(render_mode, line, i, image_edit_line) {
                if let Some(m) = crate::ui::imageblock::block_metrics(line, &img_base_h, img_content_w, &img_w_h) {
                    return crate::ui::imageblock::block_total_height(&m);
                }
            }
            let in_fence = fences.get(i).copied().unwrap_or(false);
            let fid = font_for_size(size_for_line(line, in_fence, zoom), ppp);
            ctx_h.fonts(|f| f.row_height(&fid)) * line_spacing
        }
    };
    // Actual advances for this line's font plus the spacing class of the ORIGINAL character:
    // Chinese/full-width -> CJK tracking; Latin letters/punctuation -> Latin tracking;
    // word-separator space -> its normal advance + word spacing only. Markdown bold is synthetic
    // (advance unchanged). Wrapping, drawing, caret/selection and hit testing share these metrics.
    let measure_line_char = |li: usize, ch: char| -> f32 {
        let in_fence = fences.get(li).copied().unwrap_or(false);
        let fid = font_for_size(size_for_line(lines[li], in_fence, zoom), ppp);
        let regular = ui.ctx().fonts(|f| f.layout_no_wrap(ch.to_string(), fid.clone(), theme::ink()).size().x);
        let spacing = if ch == ' ' || ch == '\u{00A0}' { word_pt } else if is_cjk_spacing_char(ch) { cjk_pt } else { latin_pt };
        (regular + spacing).max(0.0)
    };
    let px_wrap_on = wrap_on && cols > 0;
    let mut cache_guard = WRAP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let slot = match cache_guard.iter().position(|c| c.key == key) {
        Some(i) => i,
        None => {
            let built = build_wrap_cache(
                &lines,
                &fences,
                render_mode,
                cursor_line,
                cols,
                key,
                &emph_chain,
                image_edit_line,
                &height_of,
                if px_wrap_on { Some((&measure_line_char, avail_w - 0.5)) } else { None },
            );
            if cache_guard.len() >= WRAP_SLOTS {
                cache_guard.remove(0); // 最老的那格
            }
            cache_guard.push(built);
            cache_guard.len() - 1
        }
    };
    let cache: &WrapCacheData = &cache_guard[slot];

    // 总高度按「段数」算（换行后一行可能占好几段；超长行按硬切的虚拟段算）
    let total_rows = cache.total.max(1);
    app.last_total_rows = total_rows;
    // 全文高度 = 段高之和（标题行更高，不能再乘统一行高）
    // top_pad/bottom_pad 计入文档流前置/后置留白：滚到顶首行位于 rect.top()+top_pad，滚到底末行下缘位于 rect.bottom()-bottom_pad。
    let total_h = cache.total_h() + top_pad + bottom_pad;
    let max_scroll = (total_h - rect.height()).max(0.0);
    let mut scroll = app.doc().scroll.clamp(0.0, max_scroll);
    // 本帧用户有没有主动滚动（决定要不要把 scroll 写回文档）
    let mut user_scrolled = false;

    // 不要只靠 hover：hover 在某些环境（远程桌面、无焦点窗口、鼠标在窗口边缘）
    // 帧间会是 None，滚轮就会被整个丢掉。退一步用"最后一次交互位置"。
    let pointer_here = ui.rect_contains_pointer(rect)
        || ui.input(|i| i.pointer.interact_pos().map(|p| rect.contains(p)).unwrap_or(false));
    if pointer_here && !app.palette_open && !app.prefs_open {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            scroll = (scroll - dy).clamp(0.0, max_scroll);
            user_scrolled = true;
        }
    }

    // 切档还原：锚点字节 → 行 → 段号 → 滚动位置
    if let Some(anchor) = app.scroll_anchor.take() {
        if let Some((line_no, _)) = app.doc().buffer.byte_to_line_col(anchor) {
            let li = line_no
                .saturating_sub(1)
                .min(cache.before.len().saturating_sub(2));
            let target = cache.row_top(cache.before[li] as usize) + top_pad;
            scroll = target.clamp(0.0, max_scroll);
            // 写回文档：不然下一帧 `doc.scroll` 又顶回去，"切档停在原来那段文字上"等于没生效
            app.doc_mut().scroll = scroll;
        }
    }

    // F-01 打字机模式：光标行尽量停在视口垂直中央。只在光标 / 版本 / 视口高度变了时做，
    // 用户手动滚动不会被每帧拽回去。
    if app.typewriter {
        let state = (
            app.active,
            cursor_byte,
            app.doc().buffer.version(),
            (rect.height() * 100.0).round() as i32,
        );
        if app.typewriter_seen != Some(state) {
            app.typewriter_seen = Some(state);
            if let Some(cl) = cursor_line {
                let first = cache.before.get(cl).copied().unwrap_or(0) as usize;
                let row = first.min(total_rows.saturating_sub(1));
                let center = cache.row_top(row) + cache.row_h(row) * 0.5 + top_pad;
                let want = (center - rect.height() * 0.5).clamp(0.0, max_scroll);
                if (want - scroll).abs() > 0.5 {
                    scroll = want;
                    user_scrolled = true;
                }
            }
        }
    } else if app.typewriter_seen.is_some() {
        app.typewriter_seen = None;
    }

    // 首个可见段：按行高前缀和二分（原来拿 `scroll / 统一行高` 硬除，标题行一出现就会偏）
    let first_row = cache.row_at((scroll - top_pad).max(0.0)).min(total_rows - 1);
    // 记下"首个可见**行号**"给 `record_scroll_anchor` 用。
    // 以前它拿 `scroll / 行高` 反推，得到的是**段内行**（软换行下一段能占好几行），
    // 于是切档还原会跳到很后面的行（同事实测：第 62 行跳到第 183 行）。
    app.visible_first_line = {
        // cache.before[li] = 行 li 之前的总段数，二分找"覆盖 first_row 的那一行"
        let before = &cache.before;
        let mut lo = 0usize;
        let mut hi = before.len().saturating_sub(1);
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            if before[mid] as usize <= first_row {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        Some(lo)
    };
    // 末段：可见底边落在哪一段（+1 是"跨到底边的那一段"，再加 1 段余量）
    let last_row = (cache.row_at((scroll + rect.height() - top_pad).max(0.0)) + 2).min(total_rows).max(first_row + 1);

    // 验收探针（只读）：ORDITEX_LAYOUT_LOG=1 时把本帧排版统计追加到 orditex-layout.log
    if std::env::var("ORDITEX_LAYOUT_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("orditex-layout.log")
        {
            let doc_name = app
                .doc()
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string());
            let _ = writeln!(
                f,
                "t={:.3} doc={:?} lines={} total_rows={} wrap_on={} cols={} scroll={:.1} max_scroll={:.1} first_row={} last_row={} line_h={:.1} rect_h={:.1}",
                ui.input(|i| i.time), doc_name, lines.len(), total_rows, wrap_on, cols,
                scroll, max_scroll, first_row, last_row, line_h, rect.height()
            );
        }
    }

    // ---- 正文：按「段」绘制 ----
    let mut painted: Vec<RowPaint> = Vec::with_capacity(last_row.saturating_sub(first_row) + 1);
    // 同一逻辑行的连续段复用同一份字符流（避免每段重复 lex/切分）
    let mut memo: Option<LineMemo> = None;
    // F-11：本帧画出来的图片块 (行号, 矩形, src, 显示宽度)
    let mut img_hits: Vec<(usize, Rect, String, f32)> = Vec::new();
    // IME 自绘预编辑串（微软拼音等能在 IMM 读到串的输入法）：在光标处真正插入排版——
    // 光标前正文原位、预编辑串占宽度、光标后的后续正文整体右移，不再把拼音叠画在后续文字上。
    let self_draw_preedit = std::env::var("ORDITEX_IME_NO_SELF_DRAW").is_err() && !app.ime_preedit.is_empty();
    let mut preedit_drawn_inline = false;

    // Paint one extra visual row above the viewport so Up from the top visible row always has real
    // glyph metrics for its target; `last_row` already includes two rows below.
    for row in first_row.saturating_sub(1)..last_row {
        let li = cache.line_of(row);
        let nrows = cache.nrows(li);
        let ri = row.saturating_sub(cache.before[li] as usize);
        let line: &str = lines.get(li).copied().unwrap_or("");
        // 本段的行高与顶端（标题行比正文行高：y 由行高前缀和算，不能乘统一行高）
        let rh = cache.row_h(row);
        let y = rect.top() + top_pad + cache.row_top(row) - scroll;
        if y > rect.bottom() + rh || y + rh < rect.top() - rh {
            continue;
        }
        // F-10：图片块（独占一行）——不画文字、不进行号/选区/光标命中（painted 里没有它）
        if crate::ui::imageblock::is_block_image(render_mode, line, li, image_edit_line) {
            if let Some(m) = crate::ui::imageblock::block_metrics(line, &img_base, img_content_w, &img_widths) {
                let rect = Rect::from_min_size(
                    egui::pos2(text_x + ((img_content_w - m.width) * 0.5).max(0.0), y + crate::ui::imageblock::IMG_PAD),
                    Vec2::new(m.width, m.height),
                );
                let mut drawn = false;
                if m.ok {
                    if let Some(path) = m.path.as_ref() {
                        let target_px = (m.width * ppp).round().max(32.0) as u32;
                        if let Ok(tex) = app.image_cache.get_or_load(ui.ctx(), path, target_px) {
                            painter.image(
                                tex,
                                rect,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                            drawn = true;
                        }
                    }
                }
                let zh = app.lang == crate::i18n::Lang::Zh;
                if !drawn {
                    painter.rect_filled(rect, Rounding::same(6.0), theme::surface());
                    painter.rect_stroke(rect, Rounding::same(6.0), Stroke::new(1.0_f32, theme::line_soft()));
                    // F-15 第二半：缺图占位分两行——第一行说哪张图没了（原文案「图片无法显示：{src}」保留），
                    // 第二行告诉用户可以点它重选。两行都在占位框里居中，小字号、次要墨色。
                    let msg = format!("图片无法显示：{}", m.parsed.src);
                    let cx = rect.center().x;
                    let cy = rect.center().y;
                    painter.text(
                        egui::pos2(cx, cy - 7.0),
                        Align2::CENTER_CENTER,
                        msg,
                        FontId::new(12.5, egui::FontFamily::Proportional),
                        theme::ink_dim(),
                    );
                    painter.text(
                        egui::pos2(cx, cy + 8.5),
                        Align2::CENTER_CENTER,
                        if zh { "点击重新选择图片…" } else { "Click to choose a replacement…" },
                        FontId::new(11.5, egui::FontFamily::Proportional),
                        theme::ink_dim(),
                    );
                }
                // F-11 的缩放手柄只跟真正画出来的图片走：缺图占位块不进 img_hits，不给手柄。
                if drawn {
                    img_hits.push((li, rect, m.parsed.src.clone(), m.width));
                }
                // F-15：图片块的 alt 作为读屏名字。只挂一个 hover-only 的 accesskit 节点：
                // - 角色 Image、名字见 image_block_a11y_name；id 按行号，每行唯一且跨帧稳定；
                // - Sense::hover() 不参与 egui 的 click/drag 命中（命中测试只看 sense.click / drag），
                //   所以编辑区的按下/拖拽、F-11 缩放手柄、光标/选区/滚动都照旧走原来的路径；
                // - 只在真正画成图片块（含占位）的分支里登记：回到源码编辑时这一行没有节点。
                crate::ui::a11y::interact_with(
                    ui,
                    rect,
                    egui::Id::new(("image-block", li)),
                    Sense::hover(),
                    egui::accesskit::Role::Image,
                    image_block_a11y_name(&m.parsed.alt, &m.parsed.src, drawn, zh),
                    |_| {},
                );
                // F-15 第二半：缺图占位整块是一个可点的按钮（读屏念「重新选择图片：…」）。
                // - 只在 drawn == false 时登记：正常图片照旧只有上面的 hover 节点报 Image，
                //   F-11 的悬停/缩放手柄不受影响；
                // - id 用 ("image-reselect", li)，与 Image 节点不同；Sense::click() 让它成为
                //   占位矩形里最上层的可点控件，接住按下与单击；
                // - 点击只记下请求（app 在下一帧开头才把它转成原生对话框并 spawn），
                //   这里不直接弹任何东西。
                if !drawn {
                    let resp = crate::ui::a11y::interact_with(
                        ui,
                        rect,
                        egui::Id::new(("image-reselect", li)),
                        Sense::click(),
                        egui::accesskit::Role::Button,
                        image_reselect_a11y_name(&m.parsed.alt, &m.parsed.src, zh),
                        |_| {},
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        app.image_reselect_request = Some((li, m.parsed.src.clone()));
                        ui.ctx().request_repaint();
                    }
                }
                memo = None;
                continue;
            }
        }

        // 专注模式：不在光标段落内的行降明度（几何不变）
        let dim_row = matches!(focus_para, Some((a, b)) if li < a || li > b);
        // 本行的字体：行首块类型定字号，正文/标题/围栏各一档（UI-21）
        let in_fence_here = fences.get(li).copied().unwrap_or(false);
        let row_font = font_for_size(size_for_line(line, in_fence_here, zoom), ppp);

        // 当前行高亮：软换行的每个段各画一条带。始终横铺满整个编辑区（rect 全宽，含左右页边距），
        // 不能止于 text_right——大窗自动居中时正文右侧留白很大，截到 text_right 会看起来“背景条没铺满”。
        // 大文件路径 draw_large 同样用 rect.width()，两条路径保持一致。
        if Some(li) == cursor_line {
            painter.rect_filled(
                Rect::from_min_size(egui::pos2(rect.left(), y), Vec2::new(rect.width(), rh)),
                Rounding::ZERO,
                theme::surface(),
            );
        }

        // 代码块不做视觉处理（用户："不做代码块了，纯文本编辑器"）：
        // 围栏就是普通文本行，围栏内的内容仍按"不解析 markdown"处理，免得代码里的
        // `**` / `_` 被当成强调。（语法着色也去掉了，见 `lang_for_fence` 的赋值。）
        let code_indent = 0.0f32;

        // 行号延后到本段 galley 建好之后再画：按该行可见字形的墨迹垂直中心对齐（见 paint_line_number / glyph_ink_center_y）。

        // ---- 超长行：按固定字符宽度硬切虚拟行，只给可见那一段造 galley（PF-01） ----
        //
        // 一行 500 万字节整行造 galley 会让 egui 建 170 万字形：峰值 1.4GB、帧 589ms。
        // 硬切之后每段只有 200 个字符，排版成本跟普通行一样；md 标记不再解析（这种长度上
        // 也没有意义），整段按纯文本画。
        if let Some(starts) = cache.hard.get(&li) {
            let hs = *starts.get(ri).unwrap_or(&0) as usize;
            let he = starts.get(ri + 1).copied().map(|b| b as usize).unwrap_or(line.len());
            let hs = hs.min(line.len());
            let he = he.min(line.len()).max(hs);
            let slice = &line[hs..he];
            let base_color = if dim_row { theme::dimmed(theme::ink()) } else { theme::ink() };
            let pl = layout_plain_text(slice, &row_font, base_color, &typo);
            let mut job = pl.job;
            if slice.is_empty() {
                job.append(" ", 0.0, TextFormat { font_id: row_font.clone(), color: base_color, ..Default::default() });
            }
            let galley = ui.ctx().fonts(|f| f.layout_job(job));
            let pos = egui::pos2(text_x + code_indent, y + (rh - galley.size().y) * 0.5);
            if ri == 0 && app.line_numbers {
                let center_y = pos.y + glyph_ink_center_y(&galley);
                paint_line_number(&painter, page.gutter_right, center_y, &format!("{}", li + 1), zoom, theme::ink_faint());
            }
            paint_weighted(&text_painter, pos, galley.clone());
            let src: Vec<u32> = pl.src.into_iter().map(|o| o + hs as u32).collect();
            painted.push(RowPaint {
                line: li,
                pos,
                galley,
                font: row_font.clone(),
                row_top: y,
                row_h: rh,
                text: pl.display,
                src,
                row_start: hs,
                row_end: he,
            });
            // 整行 memo 对这种行没有意义（也不该建：几百 MB）
            memo = None;
            continue;
        }

        // 本行可见字符流：每行只算一次（角色 + 源码字节 + 显示列）
        let need = match &memo {
            Some(m) => m.line != li,
            None => true,
        };
        if need {
            let hide = render_mode.line_hidden(Some(li) == cursor_line);
            let in_fence = fences.get(li).copied().unwrap_or(false);
            // 围栏内的语法状态：从围栏起始行重放（围栏通常很短）
            let mut st = State::default();
            if in_fence {
                let start = fence_start_of[li];
                for k in start..li {
                    let mut s2 = st;
                    orditex_syntax::highlight::lex_line(lang_for_fence, lines[k], &mut s2);
                    st = s2;
                }
            }
            let segs = render_segments_link(line, hide, in_fence, lang_for_fence, &mut st, emph_chain.link(li));
            let mut chars: Vec<(char, Role, u32)> = Vec::new();
            for sg in &segs {
                // 隐藏档的列表点换过字符（`- ` → `• `）：源码字节按**字符序号**算，
                // 否则段内第 2 个字符（空格）会算到源码第 3 字节上去（UI-23）
                let subst = sg.text.len() != sg.src_len;
                for (n, (off, ch)) in sg.text.char_indices().enumerate() {
                    let src_off = if subst { n } else { off };
                    chars.push((ch, sg.role, (sg.src_byte + src_off) as u32));
                }
            }
            let mut col_at: Vec<u32> = Vec::with_capacity(chars.len());
            let mut c = 0u32;
            for (ch, _, _) in &chars {
                col_at.push(c);
                c += char_width(*ch) as u32;
            }
            memo = Some(LineMemo { line: li, chars, col_at });
        }
        let m = memo.as_ref().expect("memo built for this line");

        // 该段覆盖的显示列 → 字符区间
        let (col_a, col_b) = cache.rows_of(li).get(ri).copied().unwrap_or((0, u32::MAX));
        let c0 = m.col_at.partition_point(|&c| c < col_a);
        let c1 = if col_b == u32::MAX {
            m.chars.len()
        } else {
            m.col_at.partition_point(|&c| c < col_b)
        };

        // 段内 LayoutJob：先按角色（粗/斜/删/颜色），再按脚本分类拆段。
        //   中文/全角 → extra_letter_spacing = 中文字距
        //   英文单词内部 → extra_letter_spacing = 英文字距
        //   英文词间空格 → [空格, 零宽哨兵] 一段，extra_letter_spacing = 词距；
        //   Markdown 标记 → 0（不吃正文排版）。
        // 段与段的边界 egui 不再补间距，正好让三套参数互不串台：英文单词不会被中文字距拆散。
        let word_on = word_pt.abs() > 0.001;
        let mut job = LayoutJob::default();
        let mut row_text = String::new();
        let mut src_bytes: Vec<u32> = Vec::with_capacity(c1.saturating_sub(c0));
        {
            let mut k = c0;
            while k < c1 {
                let (ch, role, off) = m.chars[k];
                // 字形跟着角色走：斜体/粗体/删除线在隐藏标记后要真的看得出来
                let mut color = role_color(role);
                if dim_row {
                    color = theme::dimmed(color);
                }
                // 字形：斜体/删除线用 TextFormat；粗体切换到底层字族（轮廓已按「基础字重 + 粗体」加粗）。
                let (strong, italics, strike) = role.emph_bits();
                let fmt_for = |spacing: f32| -> TextFormat {
                    let mut rf = row_font.clone();
                    // Markdown 粗体：切到安装阶段已按「基础字重 + 粗体叠加」生成轮廓加粗的独立字族。
                    if strong { rf.family = egui::FontFamily::Name("body-bold".into()); }
                    let mut fmt = TextFormat { font_id: rf, color, extra_letter_spacing: spacing, ..Default::default() };
                    if italics { fmt.italics = true; }
                    if strike { fmt.strikethrough = egui::Stroke::new(1.2_f32, color); }
                    fmt
                };
                let class = spacing_class(role, ch);
                if class == SpacingClass::WordSpace {
                    if word_on {
                        let mut pair = String::new();
                        pair.push(ch);
                        pair.push(WORD_GAP_SENTINEL);
                        job.append(&pair, 0.0, fmt_for(word_pt));
                        row_text.push(ch);
                        row_text.push(WORD_GAP_SENTINEL);
                        src_bytes.push(off);
                        src_bytes.push(off);
                    } else {
                        job.append(&ch.to_string(), 0.0, fmt_for(0.0));
                        row_text.push(ch);
                        src_bytes.push(off);
                    }
                    k += 1;
                    continue;
                }
                let spacing = match class {
                    SpacingClass::Cjk => cjk_pt,
                    SpacingClass::Latin => latin_pt,
                    _ => 0.0,
                };
                let mut buf = String::new();
                while k < c1 {
                    let (c2, r2, o2) = m.chars[k];
                    if r2 != role || spacing_class(r2, c2) != class {
                        break;
                    }
                    buf.push(c2);
                    row_text.push(c2);
                    src_bytes.push(o2);
                    k += 1;
                }
                job.append(&buf, 0.0, fmt_for(spacing));
            }
        }
        if row_text.is_empty() {
            job.append(" ", 0.0, TextFormat { font_id: row_font.clone(), color: theme::ink(), ..Default::default() });
        }
        let galley = ui.ctx().fonts(|f| f.layout_job(job));
        let pos = egui::pos2(text_x + code_indent, y + (rh - galley.size().y) * 0.5);
        let row_start = if ri == 0 {
            0
        } else {
            painted
                .iter()
                .rev()
                .find(|p| p.line == li)
                .map(|p| p.row_end)
                .unwrap_or_else(|| m.chars.get(c0).map(|c| c.2 as usize).unwrap_or(0))
        };
        // 行尾按「最后一个原始可见字符」算源码边界；不能用渲染层最后一个字符——
        // 它可能是词距哨兵（零宽空格占 3 字节），会把源码越界推出去。
        let row_end = if ri + 1 == nrows {
            line.len()
        } else if c1 > c0 {
            let (last_ch, _, last_off) = m.chars[c1 - 1];
            last_off as usize + last_ch.len_utf8()
        } else {
            line.len()
        };
        if ri == 0 && app.line_numbers {
            let center_y = pos.y + glyph_ink_center_y(&galley);
            paint_line_number(&painter, page.gutter_right, center_y, &format!("{}", li + 1), zoom, theme::ink_faint());
        }
        // 光标所在视觉行若有 IME 预编辑串：拆成「光标前正文 + 预编辑串 + 右移后的后续正文」绘制。
        // 原始 galley / pos / RowPaint 不动（命中、选区、拼写、光标定位仍按原文字形），只在绘制时错位。
        let inline_preedit = self_draw_preedit
            && Some(li) == cursor_line
            && !preedit_drawn_inline
            && {
                let b = cursor_byte.saturating_sub(starts[li]);
                b <= row_end || row_end >= line.len()
            };
        if inline_preedit {
            let b = cursor_byte.saturating_sub(starts[li]);
            let n = src_bytes
                .partition_point(|&s| (s as usize) < b)
                .min(row_text.chars().count());
            let caret_in_row = glyph_x(&galley, n);
            // 用本行字体（标题行也一致），与下方光标块算的预编辑宽度保持同一把尺。
            let pg = ui.ctx().fonts(|f| f.layout_no_wrap(app.ime_preedit.clone(), row_font.clone(), theme::ink()));
            let pw = pg.size().x;
            let gap_x = pos.x + caret_in_row;
            let body_clip = text_painter.clip_rect();
            // 光标前：原位，只画到插入点。
            if caret_in_row > 0.01 {
                let prefix_clip = Rect::from_min_max(body_clip.min, egui::pos2(gap_x, body_clip.max.y));
                paint_weighted(&text_painter.with_clip_rect(prefix_clip), pos, galley.clone());
            }
            // 光标后：整段右移预编辑串的宽度；允许暂借右侧页边距，避免行尾附近后续文字被裁掉。
            if caret_in_row < galley.size().x - 0.01 {
                let shifted = gap_x + pw;
                let right = (rect.right() - 16.0).max(shifted);
                let suffix_clip = Rect::from_min_max(egui::pos2(shifted, rect.top()), egui::pos2(right, rect.bottom()));
                paint_weighted(&painter.with_clip_rect(suffix_clip), pos + egui::vec2(pw, 0.0), galley.clone());
            }
            // 预编辑串本身：画在让出来的空档里，虚线待选下划线。
            let gy = ime_preedit_top(pos.y, galley.size().y, pg.size().y);
            painter.galley(egui::pos2(gap_x, gy), pg.clone(), theme::ink());
            let uy = gy + pg.size().y - 1.0;
            let mut px = gap_x;
            while px < gap_x + pw {
                let nx = (px + 3.0).min(gap_x + pw);
                painter.line_segment(
                    [egui::pos2(px, uy), egui::pos2(nx, uy)],
                    Stroke::new(1.2_f32, theme::ink_dim()),
                );
                px = nx + 3.0;
            }
            preedit_drawn_inline = true;
        } else {
            paint_weighted(&text_painter, pos, galley.clone());
        }
        painted.push(RowPaint {
            line: li,
            pos,
            galley,
            font: row_font.clone(),
            row_top: y,
            row_h: rh,
            text: row_text,
            src: src_bytes,
            row_start,
            row_end,
        });
    }

    // ---- 连续预览 R2：可编辑拼接标签的段间视觉分界（只画在 painter 上，绝不进 buffer） ----
    // 位于两篇之间的合成空白行：1px 低对比 hairline + 极小低对比「↑ 上篇 / ↓ 下篇」篇名。
    // 用当前缓冲映射出的 live ranges 找空白行，所以键入/删除/滚动/缩放/换宽后都随之更新；
    // 纯 painter 形状，不注册 Sense、不改光标/选区/复制/搜索/保存。
    {
        let metrics: Vec<crate::stitch::StitchRowMetrics> = painted
            .iter()
            .map(|rp| crate::stitch::StitchRowMetrics {
                line: rp.line,
                row_start: rp.row_start,
                row_end: rp.row_end,
                row_top: rp.row_top,
                row_h: rp.row_h,
            })
            .collect();
        let dividers = if let Some(meta) = app.doc().stitch.as_ref() {
            crate::stitch::stitch_editor_dividers(meta, &metrics, starts, rect, text_x, avail_w, zoom, app.lang == crate::i18n::Lang::Zh)
        } else {
            Vec::new()
        };
        if !dividers.is_empty() {
            let clip = Rect::from_min_max(egui::pos2(text_x, rect.top()), egui::pos2(text_x + avail_w, rect.bottom()));
            crate::stitch::paint_editor_dividers(&painter.with_clip_rect(clip), &dividers, zoom);
        }
        app.stitch_dividers = dividers;
    }

    // ---- F-11：图片缩放手柄（悬停在图上才出现；拖右下角改宽度） ----
    {
        let ptr = ui.input(|i| i.pointer.interact_pos());
        let down = ui.input(|i| i.pointer.primary_down());
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let hover = ptr.and_then(|p| img_hits.iter().find(|(_, r, _, _)| r.expand(8.0).contains(p)));
        if let Some((_, r, _, _)) = hover {
            let c = egui::pos2(r.right() - 2.0, r.bottom() - 2.0);
            let hr = Rect::from_center_size(c, Vec2::splat(20.0));
            painter.circle_filled(c, 9.0, theme::surface_2());
            painter.circle_stroke(c, 9.0, Stroke::new(1.0_f32, theme::line_soft()));
            painter.line_segment(
                [egui::pos2(c.x - 3.0, c.y + 3.0), egui::pos2(c.x + 3.0, c.y - 3.0)],
                Stroke::new(1.4_f32, theme::ink_dim()),
            );
            painter.line_segment(
                [egui::pos2(c.x + 0.5, c.y + 3.0), egui::pos2(c.x + 3.0, c.y + 0.5)],
                Stroke::new(1.4_f32, theme::ink_dim()),
            );
            if let Some(p) = ptr {
                if hr.contains(p) {
                    if !margin_busy { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
                }
                if app.image_resize.is_none() && pressed && hr.contains(p) {
                    let (_, _, src, w) = hover.unwrap();
                    app.image_resize = Some(crate::app::ImageResize {
                        src: src.clone(),
                        start_x: p.x,
                        start_w: *w,
                        cur_w: *w,
                    });
                }
            }
        }
        if let Some(rs) = app.image_resize.clone() {
            if down {
                if let Some(p) = ptr {
                    let lo = crate::ui::imageblock::IMG_MIN_W.min(img_content_w);
                    let nw = (rs.start_w + (p.x - rs.start_x)).clamp(lo, img_content_w.max(lo));
                    if (nw - rs.cur_w).abs() >= 1.0 {
                        app.image_widths.insert(rs.src.clone(), nw.round());
                        app.image_epoch = app.image_epoch.wrapping_add(1);
                        app.image_resize = Some(crate::app::ImageResize { cur_w: nw, ..rs });
                        ui.ctx().request_repaint();
                    }
                }
            } else {
                app.image_resize = None;
                app.save_image_widths();
                app.image_epoch = app.image_epoch.wrapping_add(1);
            }
        }
    }

    // 选区（按段画：一段一条，跨段时每段各自成条）
    if let Some((a, b)) = sel {
        for rp in &painted {
            let s = starts[rp.line];
            let line_len = lines[rp.line].len();
            let rs = s + rp.row_start;
            let re = s + rp.row_end;
            let covers = a <= rs && b >= re;
            let lo = a.max(rs);
            let hi = b.min(re);
            if hi <= lo && !covers {
                continue;
            }
            // 选区画在文字之上：必须用半透明 overlay，否则不透明底色会盖掉墨色（2026-12-15 真机回归）
            let color = theme::selection_overlay();
            if rp.text.is_empty() {
                // 空行 / 空段：给一个 6px 的竖条，表示"这行被选中了"
                if covers {
                    let x = rp.pos.x;
                    text_painter.rect_filled(
                        Rect::from_min_max(
                            egui::pos2(x, rp.pos.y - 1.0),
                            egui::pos2(x + 6.0, rp.pos.y + rp.galley.size().y + 1.0),
                        ),
                        Rounding::same(2.0),
                        color,
                    );
                }
                continue;
            }
            let nchars = rp.text.chars().count();
            let c1 = rp
                .src
                .partition_point(|&x| (x as usize) < lo.saturating_sub(s))
                .min(nchars);
            let c2 = rp
                .src
                .partition_point(|&x| (x as usize) < hi.saturating_sub(s))
                .min(nchars);
            let x1 = rp.pos.x + glyph_x(&rp.galley, c1);
            let mut x2 = rp.pos.x + glyph_x(&rp.galley, c2);
            if hi >= s + line_len {
                x2 = rp.pos.x + rp.galley.size().x + 6.0;
            }
            if x2 <= x1 {
                continue;
            }
            text_painter.rect_filled(
                Rect::from_min_max(
                    egui::pos2(x1, rp.pos.y - 1.0),
                    egui::pos2(x2, rp.pos.y + rp.galley.size().y + 1.0),
                ),
                Rounding::same(2.0),
                color,
            );
        }
    }

    // 查找命中高亮：全部命中淡一层，当前命中更实并描边。
    // 面板一关就一帧都不画——否则关掉查找后满屏亮块，看着像没退出去。
    if app.find_open && !app.find_hits.is_empty() {
        paint_find_hits(ui, &text_painter, &painted, &starts, &app.find_hits, app.find_index);
    }

    // 光标（闪烁）：刚移动/输入过的 0.45 秒内保持实心，避免"点了看不见"
    // 查找面板开着时不画（否则看起来两边都有焦点，用户验收 U04）
    if !app.palette_open && !app.find_open {
        let now = ui.input(|i| i.time);
        let solid = (now - app.caret_epoch) < 0.45;
        let blink = (solid || (now * 1.8).sin() > -0.35)
        && !app.sidebar.renaming.is_some(); // 重命名时不让两个地方同时显光标
        // 主动请求重绘：否则灭的这一帧之后没有输入就不会再画，看起来像"没反应"
        let left = 0.45 - (now - app.caret_epoch);
        let ms = if left > 0.0 { (left * 1000.0) as u64 + 10 } else { 120 };
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(ms));
        {
            if let Some(cl) = cursor_line {
                let b = cursor_byte.saturating_sub(starts[cl]);
                let line_len = lines[cl].len();
                let target = painted
                    .iter()
                    .find(|rp| rp.line == cl && (b <= rp.row_end || rp.row_end >= line_len));
                if let Some(rp) = target {
                    let nchars = rp.text.chars().count();
                    let n = rp.src.partition_point(|&s| (s as usize) < b).min(nchars);
                    let x = rp.pos.x + glyph_x(&rp.galley, n);
                    let y = rp.pos.y - 2.0;

                    // IME 预编辑串：**不跟光标一起闪**；光标画在拼音之后；下划线贴字底。
                    // 普通编辑行已在行绘制阶段把预编辑串插入「光标前正文 / 预编辑 / 右移后的后续正文」，
                    // 这里只按同一宽度把光标放到预编辑串之后，不再重复画第二份。
                    // 硬切超长行 / 大文件等未走行内插入的路径仍回退为在光标处叠画（保持原行为）。
                    let mut caret_x = x;
                    if self_draw_preedit {
                        let g = ui.ctx().fonts(|f| {
                            f.layout_no_wrap(app.ime_preedit.clone(), rp.font.clone(), theme::ink())
                        });
                        let gw = g.size().x;
                        if !preedit_drawn_inline {
                            let gy = ime_preedit_top(rp.pos.y, rp.galley.size().y, g.size().y);
                            painter.galley(egui::pos2(x, gy), g.clone(), theme::ink());
                            let uy = gy + g.size().y - 1.0;
                            let mut px = x;
                            while px < x + gw {
                                let nx = (px + 3.0).min(x + gw);
                                painter.line_segment(
                                    [egui::pos2(px, uy), egui::pos2(nx, uy)],
                                    Stroke::new(1.2_f32, theme::ink_dim()),
                                );
                                px = nx + 3.0;
                            }
                        }
                        caret_x = x + gw;
                    }

                    if blink {
                        // 光标高度取**文字高度**（不是整行），并跟着文字垂直居中：
                        // 顶满整行在行距 1.66 下会显得很笨重（用户反馈）。
                        let caret_top = rp.pos.y;
                        let caret_h = rp.galley.size().y.max(8.0);
                        painter.line_segment(
                            [egui::pos2(caret_x, caret_top), egui::pos2(caret_x, caret_top + caret_h)],
                            Stroke::new(1.5_f32, theme::caret()),
                        );
                    }

                    // 记录光标矩形 + 自己摆候选窗
                    let caret = egui::Rect::from_min_size(
                        egui::pos2(caret_x, y),
                        egui::Vec2::new(2.0, rp.row_h),
                    );
                    // 按**光标位置变化**摆 IME 窗（不再依赖"组合串非空"）：
                    // 搜狗是 TSF 输入法，ImmGetCompositionStringW 读不到串，
                    // 用组合串做门控会导致搜狗的位置完全没人管（组合串被画到下一行）。
                    // set_position 内部按位置去重，只在光标真的动了才调一次。
                    {
                        let ppp = ui.ctx().pixels_per_point();
                        crate::ime::set_position(x * ppp, y * ppp);
                    }
                    app.ime_caret = Some(caret);

                    // 候选窗位置由 IMM32 那条路（`crate::ime::set_position`）负责。
                    // 以前这里还喂过一个"拦 ImmSetCandidateWindow 自己摆候选窗"的钩子
                    // （`candwnd.rs`，500 行 + 进程内 hook），2026-12-14 按用户要求删掉：
                    // 那是最脆的一块，TSF 输入法该自己摆就让它自己摆。
                }
            }
        }

        // 拼写波浪线：**所有可视行**都画（之前误写在光标块里，只有光标行生效）
        if app.spell_on && !app.doc().spell_hits.is_empty() {
            let hits = app.doc().spell_hits.clone();
            let color = theme::spell_underline();
            for rp in painted.iter() {
                let line_base = starts.get(rp.line).copied().unwrap_or(0);
                for (hs, he) in hits.iter() {
                    let a = hs.saturating_sub(line_base);
                    let b = he.saturating_sub(line_base);
                    if b <= rp.row_start || a > rp.row_end {
                        continue;
                    }
                    let n0 = rp
                        .src
                        .partition_point(|&x| (x as usize) < a)
                        .min(rp.text.chars().count());
                    let n1 = rp
                        .src
                        .partition_point(|&x| (x as usize) < b)
                        .min(rp.text.chars().count());
                    if n1 <= n0 {
                        continue;
                    }
                    let x0 = rp.pos.x + glyph_x(&rp.galley, n0);
                    let x1 = rp.pos.x + glyph_x(&rp.galley, n1);
                    let yb = rp.row_top + rp.row_h - 3.0;
                    let mut px = x0;
                    let mut up = true;
                    while px < x1 {
                        let nx = (px + 2.5).min(x1);
                        painter.line_segment(
                            [
                                egui::pos2(px, if up { yb } else { yb + 1.6 }),
                                egui::pos2(nx, if up { yb + 1.6 } else { yb }),
                            ],
                            Stroke::new(1.0_f32, color),
                        );
                        px = nx;
                        up = !up;
                    }
                }
            }
        }
    }

    // ---- 输入 ----
    // IME 预编辑串：winit 的事件通路实测不通（0 次 Preedit），
    // 改成自己轮询 Windows 的组合串。只用于显示，上屏文字走正常文本事件。
    // 放在键盘门控之前：任何层打开时组合状态也要保持新鲜，各层的 Esc/Enter IME 守卫才可靠。
    {
        // 组合串：先问 imm32（IMM32 输入法有），读不到就用 egui 事件里那份（TSF 输入法可能有）
        let mut composing = crate::ime::composition();
        if composing.is_empty() && !app.ime_preedit_egui.is_empty() {
            composing = app.ime_preedit_egui.clone();
        }
        if composing.is_empty() {
            if !app.ime_preedit.is_empty() {
                app.ime_preedit.clear();
            }
        } else {
            app.ime_preedit = composing;
        }
    }
    // docs/44 I1：键盘主人统一门控。最上层不是编辑器时（任何模态浮层/面板/对话框/命令面板/查找/
    // 侧栏重命名/确认框），这里整段不接收键入、编辑快捷键与指针——不再逐个浮层补 if。
    if !app.editor_owns_keyboard() {
        return;
    }
    // 菜单展开时那一下"点外面关菜单"不能顺带移动光标（用户验收 G-11）；菜单不是独立层，仍按原样挡。
    if app.menu_open.is_some() {
        return;
    }

    // 指针是否落在**编辑器这一层**：`layer_id_at` 会考虑层序，
    // 所以点工具栏按钮 / 样式下拉 / 菜单 / 对话框时这里为 false。
    // （以前只用 `rect.contains`，下拉挂在编辑器上方时点击会"穿透"到正文：
    //   光标被挪走、选区被清掉，用户看到的就是"下拉点到编辑区"+"所有工具都不灵"。）
    let my_layer = ui.layer_id();
    let on_editor_layer = |ctx: &egui::Context, p: egui::Pos2| -> bool {
        ctx.layer_id_at(p).map(|l| l == my_layer).unwrap_or(false)
    };

    // 记住最后一次**非空**选区：工具栏/菜单在别的帧执行命令时，选区可能已经被清掉
    // （用户报"选中后点 B 无效"就是这么来的）。清空（点一下正文）时才丢。
    if let Some(sel) = app.doc().selection() {
        app.sel_memo = Some(sel);
    } else if let Some(pp) = ui.input(|i| i.pointer.interact_pos()) {
        // 只有"在编辑区里点了空白处"才把备忘录作废
        let clicked_editor =
            ui.input(|i| i.pointer.primary_pressed()) && rect.contains(pp) && on_editor_layer(ui.ctx(), pp);
        if clicked_editor {
            app.sel_memo = None;
        }
    }

    let pointer = ui.input(|i| i.pointer.clone());

    // 屏幕点 → 源码字节。
    // 用户反馈"点击范围判定严苛"：原来是"必须落在某个 galley 的矩形里"，
    // 点在行尾空白处 / 行间距 / 右侧空白就完全没反应。改成：
    //   1) 先按 y 找**最近**的一段（上下各容忍半行）
    //   2) x 夹进 [段首, 段尾]（点太左=段首，点太右=段尾）
    let hit_at = |p: egui::Pos2| -> Option<usize> {
        if painted.is_empty() {
            return None;
        }
        let mut best = &painted[0];
        let mut best_d = f32::INFINITY;
        for rp in &painted {
            let top = rp.row_top;
            let h = rp.row_h;
            let d = if p.y < top {
                top - p.y
            } else if p.y > top + h {
                p.y - (top + h)
            } else {
                0.0
            };
            if d < best_d {
                best_d = d;
                best = rp;
            }
        }
        let rp = best;
        let local_x = (p.x - rp.pos.x).max(0.0);
        let cur = rp
            .galley
            .cursor_from_pos(Vec2::new(local_x, rp.galley.size().y * 0.5));
        let k = cur.ccursor.index.min(rp.src.len());
        let byte_in_line = if k >= rp.src.len() {
            rp.row_end
        } else {
            rp.src[k] as usize
        };
        Some(starts[rp.line] + byte_in_line.min(lines[rp.line].len()))
    };

    // F-41：Ctrl+hover 在「真实链接文字」上给手型（轻量反馈；只改光标图标，不排版、不动选区）。
    // 文档很大时不做逐帧整篇扫描（hover 只是锦上添花，点击打开不受这个上限影响）。
    let ctrl_down = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    if ctrl_down && app.doc().buffer.len_bytes() <= 2 << 20 {
        if let Some(hp) = pointer.hover_pos() {
            let on_scrollbar = hp.x > rect.right() - SCROLLBAR_HIT_W;
            if rect.contains(hp) && !on_scrollbar && !scrollbar_gesture && on_editor_layer(ui.ctx(), hp) {
                if let Some(byte) = hit_at(hp).filter(|_| !margin_busy) {
                    if app.editor_link_at(byte).is_some() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            }
        }
    }

    // 只在"按下的那一帧"决定选区：之前用 press_origin().is_some() 会持续成立，
    // 双击选完词后下一帧又被打回单击，所以双击/三击看起来"无效"。
    if pointer.primary_pressed() && !app.prefs_open && !margin_busy {
        if let Some(pp) = pointer.interact_pos() {
            // The whole 16px scrollbar hit band belongs to the scrollbar, not to text cursor placement.
            let on_scrollbar = pp.x > rect.right() - SCROLLBAR_HIT_W;
            // 必须"点在编辑器这一层"：下拉/菜单/工具栏都在更上层，不该挪光标
            if rect.contains(pp) && !on_scrollbar && on_editor_layer(ui.ctx(), pp) {
                // Zed #67975：点击必须结束 IME 组合，否则组合会在旧位置提交。
                // winit 那条路不通，这里直接告诉 IME 取消。
                crate::ime::cancel_composition();
                app.ime_preedit.clear();
                if let Some(byte) = hit_at(pp) {
                    // F-41：Ctrl+点击真实链接文字 = 工程内跳转/缺失提示；这一下不再当"定位光标"的点击
                    // （不动光标、不改选区、不计连击）。普通点击/未按 Ctrl/非链接文字完全走原路。
                    if !(ctrl_down && app.activate_editor_link(byte)) {
                    // 自己数连击：0.35 秒内、同一位置附近算同一次连击序列。
                    let now = ui.input(|i| i.time);
                    // 手抖容忍度从 8px 放到 12px
                    let near = app.click_pos.distance(pp) < 12.0;
                    // 真机上三击的两次间隔经常超过 350ms，窗口放宽到 0.5s
                    if now - app.click_at <= 0.5 && near {
                        app.click_seq = (app.click_seq % 3) + 1;
                    } else {
                        app.click_seq = 1;
                    }
                    app.click_at = now;
                    app.click_pos = pp;
                    let dbl = app.click_seq == 2;
                    let tri = app.click_seq == 3;
                    if dbl {
                        select_word(app, byte);
                    } else if tri {
                        // 三击选行
                        let line_no = app
                            .doc()
                            .buffer
                            .byte_to_line_col(byte)
                            .map(|(l, _)| l)
                            .unwrap_or(1);
                        let a = app.doc().buffer.line_to_byte(line_no).unwrap_or(0);
                        let b = app
                            .doc()
                            .buffer
                            .line_to_byte(line_no + 1)
                            .map(|x| x.saturating_sub(1))
                            .unwrap_or(app.doc().buffer.len_bytes());
                        app.doc_mut().cursor = b;
                        app.doc_mut().anchor = Some(a);
                    } else {
                        app.doc_mut().cursor = byte;
                        app.doc_mut().anchor = Some(byte);
                    }
                    } // F-41：链接手势已消费 / 或普通点击完成
                }
            }
        }
    }
    // 拖动扩选（按下那一帧不算）
    //
    // **必须判"指针还在编辑区里"**：不然按一下工具栏（或标签栏、状态栏），
    // 这一帧的 `primary_down` 会把选区从当前光标一路拖到第一行
    // ——用户报的"点击工具栏会把从光标到工具栏的所有文字选中"就是这条；
    // 顺带也让"选中一段 → 点 B"变成"点了 B 但格式加在被打乱的选区上"。
    if pointer.primary_down() && !pointer.primary_pressed() && !app.prefs_open && !scrollbar_gesture {
        // Selection drag is valid only if the press BOTH began on editable text (inside the editor layer,
        // outside the scrollbar hit band) AND the pointer is currently over editable text. Without the
        // origin check, scrolling by dragging the bar selected text as soon as the pointer crossed the page.
        let press_began_on_text = pointer
            .press_origin()
            .map(|o| rect.contains(o) && o.x <= rect.right() - SCROLLBAR_HIT_W && !margin_busy && !margin_press_on_handle(o, app) && on_editor_layer(ui.ctx(), o))
            .unwrap_or(false);
        // F-41：按住的是 Ctrl+链接（打开/提示已在按下帧结算）或 Ctrl+链接文字上拖动：不扩选、不动选区。
        let press_on_link = press_began_on_text && ctrl_down
            && pointer
                .press_origin()
                .and_then(|o| hit_at(o))
                .map(|b| app.editor_link_at(b).is_some())
                .unwrap_or(false);
        if let Some(cur) = pointer.interact_pos() {
            // **指针得真的移动过**才算拖动扩选。
            // 双击/三击的第二次按下只是"按下"，没有位移；以前这一帧照样把
            // `cursor` 拉回按下点，于是刚设好的词/行选区当场被压成空选区
            // ——真机上"双击没反应"的真正原因就在这里（F-03 / IX-03）。
            let moved = pointer
                .press_origin()
                .map(|o| o.distance(cur) > 2.5)
                .unwrap_or(false);
            if moved && press_began_on_text && !press_on_link && rect.contains(cur) && on_editor_layer(ui.ctx(), cur) {
                if let Some(byte) = hit_at(cur) {
                    if app.doc().anchor.is_some() {
                        app.doc_mut().cursor = byte;
                    }
                }
            }
        }
    }

    let now = ui.input(|i| i.time);
    // 组合态四个来源任一（IMM 串 / egui 串 / winit 态 / OS 级 WM_IME_* 观察态）：
    // 搜狗读不到串时靠 OS 观察，组合期间 Backspace/Delete/Enter/方向键一律归输入法，不进正文。
    let composing = app.ime_is_composing();
    let mut commit_enter_pending = app.ime_commit_enter_pending(now);
    // 第二轮：组合刚结束时同帧/紧邻一帧的首个 Backspace 也只吞一次，不删正文上一个字符。
    let mut backspace_guard = app.ime_backspace_pending(now);
    // 第三轮（搜狗 TSF）：本帧被输入法以 VK_PROCESSKEY 接管的按键队列（app.ui 开头取好）。
    // 那些按键 winit 会还原成普通 Key 事件送进来，但语义上已经归输入法，绝不能当编辑命令。
    let mut ime_consumed = app.ime_consumed_frame.clone();
    let events = ui.input(|i| i.events.clone());
    let vgoal_id = egui::Id::new("editor_vertical_goal_x");
    // 翻页步长：可视行数 - 2（留一点上下文）
    let page_step = line_h * ((rect.height() / line_h) - 2.0).max(1.0);
    for ev in events {
        // 输入法已接管的按键：只跳过 `Key{pressed:true}`（Text / Ime::Commit 等上屏文本不在此列，照常插入）。
        let ime_key_handled = match &ev {
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let matched = crate::ime::ime_consumed_key_matches(&mut ime_consumed, *key);
                // 与 app.ui 同一规则：Ctrl/Alt 快捷键不归 PROCESSKEY 兜底管。
                matched && !modifiers.command && !modifiers.ctrl && !modifiers.alt
            }
            _ => false,
        };
        if std::env::var_os("ORDITEX_IME_LOG").is_some() {
            let show = matches!(ev, egui::Event::Key { pressed: true, .. } | egui::Event::Ime(_) | egui::Event::Text(_));
            if show {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                    let _ = writeln!(f, "ed t={now:.3} composing={composing} bs_guard={backspace_guard} enter_guard={commit_enter_pending} ime_key_handled={ime_key_handled} ev={ev:?}");
                }
            }
        }
        if ime_key_handled {
            // 输入法已经处理了这一下（删拼音、选词、移候选……）；应用侧什么都不做。
            // 但若这一下 Backspace/Enter 恰好是组合结束那枚、守卫已在 app.ui 里武装，
            // 它已经被这里跳过、不会再走到下面的守卫分支 —— 守卫要就地消费掉，
            // 否则紧随其后的第一下真实退格/回车会在 35/60ms 窗口内被误吞。
            if let egui::Event::Key { key, pressed: true, .. } = &ev {
                if *key == egui::Key::Backspace && backspace_guard {
                    backspace_guard = false;
                    app.ime_backspace_until = 0.0;
                }
                if *key == egui::Key::Enter && commit_enter_pending {
                    commit_enter_pending = false;
                    app.ime_commit_until = 0.0;
                }
            }
            continue;
        }
        // Keep the preferred caret x only across consecutive vertical-arrow navigation; any edit, other
        // key, IME action or pointer press clears it so the next Up/Down starts from the real caret again.
        let keeps_vgoal = matches!(&ev, egui::Event::Key { key: egui::Key::ArrowUp | egui::Key::ArrowDown, .. });
        let clears_vgoal = match &ev {
            egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Ime(_) | egui::Event::Paste(_) | egui::Event::Copy | egui::Event::Cut => !keeps_vgoal,
            egui::Event::PointerButton { pressed: true, .. } => true,
            _ => false,
        };
        if clears_vgoal { ui.ctx().data_mut(|d| d.remove::<f32>(vgoal_id)); }
        match ev {
            // **按事件顺序立即插入**。以前是 `edit_text = Some(s)`，两个毛病：
            // 1. 同一帧来多个 Text（快速输入、帧卡顿后的补发、输入法连发）只留最后一个
            //    —— 真机上 `hd_type "abcdef"` 只落一个 `f`（2026-12-14 抓到的 P0 丢字）；
            // 2. 文本被推迟到循环之后插入，而同帧的退格/回车是立即执行的，
            //    于是"打一个字 + 退格"会变成"先退格再插入"，顺序错。
            egui::Event::Text(s) if !s.is_empty() => app.doc_mut().insert_text(&s),
            egui::Event::Copy => {
                if let Some(text) = app.selection_text() {
                    ui.ctx().copy_text(text);
                }
            }
            egui::Event::Cut => {
                if let Some(text) = app.selection_text() {
                    ui.ctx().copy_text(text);
                    let _ = app.doc_mut().delete_selection();
                }
            }
            egui::Event::Paste(s) if !s.is_empty() => {
                if app.paste_image_consumed {
                    // 这一下 Ctrl+V 已经当图片处理了（剪贴板里同时有文本和位图时别重复插）
                    app.paste_image_consumed = false;
                } else {
                    let cleaned = orditex_syntax::paste::clean_paste(&s);
                    app.doc_mut().insert_text(&cleaned);
                }
            }
            egui::Event::Ime(egui::ImeEvent::Commit(s)) if !s.is_empty() => {
                app.doc_mut().insert_text(&s)
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } if composing => {
                // 组合进行中：方向键 / 退格 / 回车都归输入法，不能挪光标也不能插字。
                // 若这一下回车正是「提交英文」带出来的那一下，任务已由上面的 Commit 分支完成，
                // 守卫也就此消费掉，不会影响之后真正的换行回车。
                if key == egui::Key::Enter && commit_enter_pending {
                    commit_enter_pending = false;
                    app.ime_commit_until = 0.0;
                }
                // 这一下退格已经在组合态里被归给输入法（可能是删最后一个拼音、同帧组合态还没结算完）；
                // 若守卫已武装也一并消费，避免下一帧把用户正常退格误吞。
                if key == egui::Key::Backspace && backspace_guard {
                    backspace_guard = false;
                    app.ime_backspace_until = 0.0;
                }
                let _ = (key, modifiers);
            }
            // 2026-12-15 实机反馈③：中文输入法里打英文按回车提交时，Commit 与同一次物理回车的
            // Key::Enter 同帧（或紧邻下一帧）到达；提交串已经由 Commit 分支上屏，这里把多余的
            // Enter 吞掉（一次性、约 60ms 过期），否则「保留英文又多一个换行」。
            egui::Event::Key { key: egui::Key::Enter, pressed: true, .. } if commit_enter_pending => {
                commit_enter_pending = false;
                app.ime_commit_until = 0.0;
            }
            // 2026-12-15 第二轮实机反馈①：连续退格删拼音删到第一个时，组合结束（Disabled / OS END）
            // 与同一次物理 Backspace 同帧到达；app.ui 已在本帧开头结算组合态，这里若已不在组合中，
            // 仍由「组合结束守卫」吞掉这第一下 Backspace（一次性、约 35ms，同帧/下一帧），不删正文上一个字符。
            egui::Event::Key { key: egui::Key::Backspace, pressed: true, .. } if backspace_guard => {
                backspace_guard = false;
                app.ime_backspace_until = 0.0;
            }
            egui::Event::Key { key, pressed: true, modifiers, .. } => match key {
                egui::Key::Backspace => app.doc_mut().backspace(),
                egui::Key::Delete => app.doc_mut().delete_forward(),
                egui::Key::Enter => app.doc_mut().enter(),
                egui::Key::Tab => app.doc_mut().insert_text("  "),
                egui::Key::ArrowLeft if modifiers.ctrl => {
                    app.doc_mut().move_cursor_word(-1, modifiers.shift)
                }
                egui::Key::ArrowRight if modifiers.ctrl => {
                    app.doc_mut().move_cursor_word(1, modifiers.shift)
                }
                egui::Key::ArrowLeft => app.doc_mut().move_cursor(-1, modifiers.shift),
                egui::Key::ArrowRight => app.doc_mut().move_cursor(1, modifiers.shift),
                // 翻页：滚动 + **光标跟着走**（IX-04）。
                // 以前只滚视图，光标留在视口外，用户接着打字会插进看不见的那一行。
                egui::Key::PageDown | egui::Key::PageUp => {
                    let up = key == egui::Key::PageUp;
                    scroll = (scroll + if up { -page_step } else { page_step })
                        .clamp(0.0, max_scroll);
                    user_scrolled = true;
                    if let Some(cl) = cursor_line {
                        let rows = (rect.height() / line_h).floor().max(1.0) as isize;
                        let step = (rows - 2).max(1);
                        let target = (cl as isize + if up { -step } else { step })
                            .clamp(0, lines.len().saturating_sub(1) as isize)
                            as usize;
                        let col = app.doc().line_col().1 - 1;
                        let n = lines[target].chars().count();
                        let take = col.min(n);
                        let byte: usize =
                            lines[target].chars().take(take).map(|c| c.len_utf8()).sum();
                        if modifiers.shift {
                            if app.doc().anchor.is_none() {
                                let c = app.doc().cursor;
                                app.doc_mut().anchor = Some(c);
                            }
                        } else {
                            app.doc_mut().anchor = None;
                        }
                        app.doc_mut().cursor = starts[target] + byte;
                    }
                }
                egui::Key::Home if modifiers.ctrl => {
                    // Ctrl+Home = 文档首（IX-05：以前和 Home 一样只到行首）
                    if modifiers.shift {
                        if app.doc().anchor.is_none() {
                            let c = app.doc().cursor;
                            app.doc_mut().anchor = Some(c);
                        }
                    } else {
                        app.doc_mut().anchor = None;
                    }
                    app.doc_mut().cursor = 0;
                    scroll = 0.0;
                    user_scrolled = true;
                }
                egui::Key::End if modifiers.ctrl => {
                    // Ctrl+End = 文档尾
                    let end = {
                        use orditex_core::TextBuffer;
                        app.doc().buffer.len_bytes()
                    };
                    if modifiers.shift {
                        if app.doc().anchor.is_none() {
                            let c = app.doc().cursor;
                            app.doc_mut().anchor = Some(c);
                        }
                    } else {
                        app.doc_mut().anchor = None;
                    }
                    app.doc_mut().cursor = end;
                    scroll = max_scroll;
                    user_scrolled = true;
                }
                egui::Key::Home => {
                    if let Some(cl) = cursor_line {
                        // 和 move_cursor 的语义保持一致：带 shift 就从原位开始扩选
                        if modifiers.shift {
                            if app.doc().anchor.is_none() {
                                let c = app.doc().cursor;
                                app.doc_mut().anchor = Some(c);
                            }
                        } else {
                            app.doc_mut().anchor = None;
                        }
                        app.doc_mut().cursor = starts[cl];
                    }
                }
                egui::Key::End => {
                    if let Some(cl) = cursor_line {
                        // 行尾 = 下一行首字节 - 1（换行符处），最后一行就是文本末尾。
                        // 注意 cl 是 0 起的段索引，行号是 1 起：下一行 = cl + 2
                        let end = app
                            .doc()
                            .buffer
                            .line_to_byte(cl + 2)
                            .map(|x| x.saturating_sub(1))
                            .unwrap_or_else(|| starts[cl] + lines[cl].len());
                        if modifiers.shift {
                            if app.doc().anchor.is_none() {
                                let c = app.doc().cursor;
                                app.doc_mut().anchor = Some(c);
                            }
                        } else {
                            app.doc_mut().anchor = None;
                        }
                        app.doc_mut().cursor = end;
                    }
                }
                egui::Key::ArrowUp | egui::Key::ArrowDown => {
                    // Real visual-row navigation: auto-wrapped/hard-wrapped segments count as separate rows.
                    // Keep a sticky x goal across successive moves; a short row clamps at its end but the next
                    // longer row can return to the original column. At document edges Up->start, Down->end.
                    let up = key == egui::Key::ArrowUp;
                    let live = app.doc().cursor;
                    let live_cl = app.doc().buffer.byte_to_line_col(live).map(|(n, _)| n.saturating_sub(1)).unwrap_or(0);
                    let local_b = live.saturating_sub(starts.get(live_cl).copied().unwrap_or(0));
                    let logical_len = lines.get(live_cl).map(|l| l.len()).unwrap_or(0);
                    let cur_idx = painted.iter().position(|rp| rp.line == live_cl && (local_b <= rp.row_end || rp.row_end >= logical_len));
                    let Some(cur_idx) = cur_idx else { continue; };
                    let cur = &painted[cur_idx];
                    let cur_n = cur.src.partition_point(|&s| (s as usize) < local_b).min(cur.text.chars().count());
                    let current_x = cur.pos.x + glyph_x(&cur.galley, cur_n);
                    let goal_x: f32 = ui.ctx().data(|d| d.get_temp(vgoal_id)).unwrap_or(current_x);
                    let target_idx = if up { cur_idx.checked_sub(1) } else { Some(cur_idx + 1).filter(|&i| i < painted.len()) };
                    let Some(target_idx) = target_idx else {
                        // Document boundary: first visual row + Up -> byte 0; last visual row + Down -> byte len.
                        let boundary = if up { 0 } else { app.doc().buffer.len_bytes() };
                        
                        if modifiers.shift {
                            if app.doc().anchor.is_none() { let c = app.doc().cursor; app.doc_mut().anchor = Some(c); }
                        } else { app.doc_mut().anchor = None; }
                        app.doc_mut().cursor = boundary;
                        ui.ctx().data_mut(|d| d.remove::<f32>(vgoal_id));
                        continue;
                    };
                    ui.ctx().data_mut(|d| d.insert_temp(vgoal_id, goal_x));
                    let target = &painted[target_idx];
                    // Pick the insertion boundary whose rendered caret x is nearest the sticky goal x.
                    let nchars = target.text.chars().count();
                    let mut best_n = 0usize; let mut best_d = f32::INFINITY;
                    for n in 0..=nchars {
                        let x = target.pos.x + glyph_x(&target.galley, n);
                        let d = (x - goal_x).abs();
                        if d + 0.001 < best_d { best_d = d; best_n = n; }
                    }
                    let local_byte = if best_n < target.src.len() { target.src[best_n] as usize } else { target.row_end };
                    let abs_byte = starts.get(target.line).copied().unwrap_or(0) + local_byte;
                    if modifiers.shift {
                        if app.doc().anchor.is_none() { let c = app.doc().cursor; app.doc_mut().anchor = Some(c); }
                    } else { app.doc_mut().anchor = None; }
                    app.doc_mut().cursor = abs_byte.min(app.doc().buffer.len_bytes());
                }
                egui::Key::A if modifiers.command => {
                    let len = app.doc().buffer.len_bytes();
                    app.doc_mut().anchor = Some(0);
                    app.doc_mut().cursor = len;
                }
                _ => {}
            },
            _ => {}
        }
    }

    // 翻页/滚轮/切档的结果都在 scroll 里，最后统一落盘
    // 右侧滚动条（用户验收 R19：只有滚轮没有滑条是设计缺陷）
    {
        // 视觉上还是 12px 宽的细条，但**命中区放宽到 16px**（自绘 UI 的老毛病：
        // 画得细就得让人点得着；审计 A03 量到这根是 12px，短边低于 16）。
        let track = Rect::from_min_size(
            egui::pos2(rect.right() - 16.0, rect.top()),
            Vec2::new(16.0, rect.height()),
        );
        let before = scroll;
        scroll = crate::ui::scroll::vertical(ui, track, total_h, rect.height(), scroll, "editor");
        if (scroll - before).abs() > 0.01 {
            user_scrolled = true;
        }
    }

    // 只在用户真的滚动时写回；单纯被 clamp 的临时值不写，
    // 否则切到短文档再切回来，长文档的滚动位置就永久丢了。
    if user_scrolled {
        app.doc_mut().scroll = scroll;
    }
    paint_margin_guides(ui, &page, app);
}

fn margin_press_on_handle(origin: egui::Pos2, app: &OrditexApp) -> bool {
    app.margin_drag.is_some() || app.last_margin_hit_rects.iter().any(|(_, r)| r.contains(origin))
}


/// 空文档欢迎页：白卡 + 1px 浅边 + 莫兰迪图标（理性版，无大色块）
fn draw_welcome(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    let pad = 44.0;
    let inner = Rect::from_min_size(
        egui::pos2(rect.left() + pad, rect.top() + pad),
        Vec2::new(rect.width() - pad * 2.0, rect.height() - pad * 2.0),
    );
    let painter = ui.painter_at(inner);

    painter.text(
        egui::pos2(inner.left(), inner.top()),
        Align2::LEFT_TOP,
        if app.lang == crate::i18n::Lang::Zh { "开始写点什么" } else { "Start something" },
        FontId::new(22.0, egui::FontFamily::Proportional),
        theme::ink(),
    );
    painter.text(
        egui::pos2(inner.left(), inner.top() + 34.0),
        Align2::LEFT_TOP,
        if app.lang == crate::i18n::Lang::Zh {
            "Ctrl+N 新建    Ctrl+O 打开    Ctrl+K 命令面板"
        } else {
            "Ctrl+N new    Ctrl+O open    Ctrl+K commands"
        },
        FontId::new(11.5, egui::FontFamily::Proportional),
        theme::ink_faint(),
    );

    let labels = [
        if app.lang == crate::i18n::Lang::Zh { "新建文件" } else { "New file" },
        if app.lang == crate::i18n::Lang::Zh { "打开文件" } else { "Open file" },
        if app.lang == crate::i18n::Lang::Zh { "命令面板" } else { "Commands" },
    ];

    let gap = 10.0;
    let cols = 3usize;
    let card_w = ((inner.width() - gap * (cols as f32 - 1.0)) / cols as f32).min(200.0);
    let card_h = 86.0;
    let top = inner.top() + 84.0;

    for (i, label) in labels.iter().enumerate() {
        let x = inner.left() + i as f32 * (card_w + gap);
        let card = Rect::from_min_size(egui::pos2(x, top), Vec2::new(card_w, card_h));
        let resp = ui.interact(card, egui::Id::new(("welcome", i)), Sense::click());
        glass::card(&painter, card, if resp.hovered() { theme::hover() } else { theme::surface_2() });
        draw_card_icon(&painter, card, i, theme::morandi(i));
        painter.text(
            egui::pos2(card.left() + 14.0, card.bottom() - 14.0),
            Align2::LEFT_BOTTOM,
            *label,
            FontId::new(12.0, egui::FontFamily::Proportional),
            theme::ink_dim(),
        );
        if resp.clicked() {
            match i {
                0 => app.new_doc(),
                1 => app.open_file_public(ui.ctx()),
                _ => app.palette_open = true,
            }
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    // 卡片下面：最近打开过的工程。有就一直显示，没有就什么都不占位
    draw_recent(ui, &painter, inner, top + card_h + 26.0, app);
}

/// 欢迎页下半截：最近打开过的工程（最多 5 条，点一下直接进去）
fn draw_recent(ui: &mut egui::Ui, painter: &egui::Painter, inner: Rect, top: f32, app: &mut OrditexApp) {
    // 先克隆出来：下面要 &mut app 去开工程，不能同时借着 recent
    let recents: Vec<crate::session::RecentProject> = app.recent.iter().take(5).cloned().collect();
    if recents.is_empty() {
        return;
    }
    let zh = app.lang == crate::i18n::Lang::Zh;
    painter.text(
        egui::pos2(inner.left(), top),
        Align2::LEFT_TOP,
        if zh { "最近打开" } else { "Recent projects" },
        FontId::new(11.5, egui::FontFamily::Proportional),
        theme::ink_faint(),
    );
    let w = inner.width().min(460.0);
    let mut y = top + 20.0;
    for (i, r) in recents.iter().enumerate() {
        let row = Rect::from_min_size(egui::pos2(inner.left(), y), Vec2::new(w, 24.0));
        let resp = ui.interact(row, egui::Id::new(("welcome_recent", i)), Sense::click());
        if resp.hovered() {
            painter.rect_filled(row, Rounding::same(theme::RADIUS_SMALL), theme::hover());
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        painter.text(
            egui::pos2(row.left() + 8.0, row.center().y),
            Align2::LEFT_CENTER,
            if r.title.is_empty() { r.path.clone() } else { r.title.clone() },
            FontId::new(12.5, egui::FontFamily::Proportional),
            theme::ink(),
        );
        // 路径右对齐、太长就裁（截断靠 clip，不自己算字符宽度）
        let clip = Rect::from_min_max(
            egui::pos2(row.left() + w * 0.45, row.top()),
            egui::pos2(row.right() - 6.0, row.bottom()),
        );
        painter.with_clip_rect(clip).text(
            egui::pos2(row.right() - 6.0, row.center().y),
            Align2::RIGHT_CENTER,
            &r.path,
            FontId::new(10.5, egui::FontFamily::Proportional),
            theme::ink_faint(),
        );
        if resp.clicked() {
            app.open_recent(&r.path);
        }
        y += 24.0;
    }
}

/// 线性图标：0=加号 1=文档 2=搜索（用莫兰迪色，小而克制）
fn draw_card_icon(p: &egui::Painter, card: Rect, kind: usize, color: egui::Color32) {
    let c = egui::pos2(card.left() + 22.0, card.top() + 24.0);
    let s = Stroke::new(1.6_f32, color);
    match kind {
        0 => {
            p.line_segment([egui::pos2(c.x - 7.0, c.y), egui::pos2(c.x + 7.0, c.y)], s);
            p.line_segment([egui::pos2(c.x, c.y - 7.0), egui::pos2(c.x, c.y + 7.0)], s);
        }
        1 => {
            let r = Rect::from_center_size(c, Vec2::new(14.0, 17.0));
            p.rect_stroke(r, Rounding::same(2.0), s);
            p.line_segment([egui::pos2(r.left() + 3.5, r.top() + 6.0), egui::pos2(r.right() - 3.5, r.top() + 6.0)], Stroke::new(1.2_f32, color));
            p.line_segment([egui::pos2(r.left() + 3.5, r.top() + 10.5), egui::pos2(r.right() - 6.0, r.top() + 10.5)], Stroke::new(1.2_f32, color));
        }
        _ => {
            p.circle_stroke(egui::pos2(c.x - 1.5, c.y - 1.5), 6.0, s);
            p.line_segment([egui::pos2(c.x + 3.0, c.y + 3.0), egui::pos2(c.x + 8.0, c.y + 8.0)], s);
        }
    }
}







/// 大文件模式（>5MB）：只渲染可见行，关闭格式标记（设计清单 S10）
/// 分片模式能预建行表的行数上限：只有「少数几行」才值得整篇扫一遍
const LARGE_ROWS_MAX_LINES: usize = 8;

/// 分片模式的视觉行模型（LB-02）。
///
/// 普通大文件一行一段，不预建表（20 万行的文件不该每帧建 vector）；
/// 「少数几行但每行超长」才按 200 字符硬切——6MB 单行整行 layout 会吃 2.4GB。
enum LargeRows {
    PerLine { total: usize },
    Hard(std::sync::Arc<Vec<(u32, u32, u32)>>),
}

impl LargeRows {
    fn build(app: &OrditexApp) -> Self {
        use std::sync::{Arc, Mutex, OnceLock};
        let buf = &app.doc().buffer;
        let total = buf.line_count().max(1);
        if total > LARGE_ROWS_MAX_LINES {
            return LargeRows::PerLine { total };
        }
        static CACHE: OnceLock<Mutex<Option<(usize, u64, u64, Arc<Vec<(u32, u32, u32)>>)>>> =
            OnceLock::new();
        let key = (app.active, buf.version(), buf.len_bytes() as u64);
        let cell = CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(g) = cell.lock() {
            if let Some((a, v, l, rows)) = g.as_ref() {
                if (*a, *v, *l) == key {
                    return LargeRows::Hard(rows.clone());
                }
            }
        }
        let mut rows: Vec<(u32, u32, u32)> = Vec::new();
        for i in 1..=total {
            let ls = buf.line_to_byte(i).unwrap_or(0);
            let line = buf.line(i).to_string();
            match hard_row_starts(&line) {
                Some(starts) => {
                    for w in 0..starts.len().saturating_sub(1) {
                        rows.push((
                            i as u32 - 1,
                            (ls + starts[w] as usize) as u32,
                            (ls + starts[w + 1] as usize) as u32,
                        ));
                    }
                }
                None => rows.push((i as u32 - 1, ls as u32, (ls + line.len()) as u32)),
            }
        }
        let arc = Arc::new(rows);
        if let Ok(mut g) = cell.lock() {
            *g = Some((key.0, key.1, key.2, arc.clone()));
        }
        LargeRows::Hard(arc)
    }

    fn len(&self) -> usize {
        match self {
            LargeRows::PerLine { total } => *total,
            LargeRows::Hard(rows) => rows.len(),
        }
    }

    /// 第 `r` 个视觉行 → (逻辑行号 0 基, 起始字节, 结束字节)
    fn at(&self, r: usize, buf: &orditex_core::DocBuffer) -> (usize, usize, usize) {
        match self {
            LargeRows::PerLine { total } => {
                let li = r.min(total.saturating_sub(1));
                let s = buf.line_to_byte(li + 1).unwrap_or(0);
                let e = s + buf.line(li + 1).len();
                (li, s, e)
            }
            LargeRows::Hard(rows) => rows
                .get(r)
                .map(|(l, s, e)| (*l as usize, *s as usize, *e as usize))
                .unwrap_or((0, 0, 0)),
        }
    }
}

fn draw_large(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp, page: PageLayout, margin_busy: bool) {
    let _ = ui.interact(rect, egui::Id::new("editor_large"), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    // 大文件路径同样服从首选项的字体/字重/行距/字距；只渲染可见行，排版成本与普通行一致。
    let typo = Typography::for_app(app);
    let zoom = typo.zoom;
    let ppp = ui.ctx().pixels_per_point().max(1.0);
    let font = font_for_size(body_font_size(zoom), ppp);
    let row_h = ui.ctx().fonts(|f| f.row_height(&font));
    let line_h = row_h * typo.line_spacing;

    // 视觉行模型：普通大文件 = 一行一段；「少数几行但每行超长」= 按 200 字符硬切（LB-02）。
    // 6MB 单行整行 layout 会吃 2.4GB 内存，硬切之后每段只有 200 字符，和普通行一样便宜。
    let rows = LargeRows::build(app);
    let total_rows = rows.len().max(1);
    app.last_total_rows = total_rows;
    app.last_line_h = line_h;
    let total_h = total_rows as f32 * line_h + page.top_pad + page.bottom_pad;
    let max_scroll = (total_h - rect.height()).max(0.0);
    let mut scroll = app.doc().scroll.clamp(0.0, max_scroll);
    let mut user_scrolled = false;

    if ui.rect_contains_pointer(rect) && !app.palette_open && !app.prefs_open {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            scroll = (scroll - dy).clamp(0.0, max_scroll);
            user_scrolled = true;
        }
    }
    app.doc_mut().scroll = scroll;

    let text_x = page.text_x;
    let text_painter = ui.painter_at(page.text_clip_rect(rect));
    let first = ((scroll - page.top_pad).max(0.0) / line_h).floor().max(0.0) as usize;
    let visible = (rect.height() / line_h).ceil() as usize + 2;

    // 当前行
    let (cur_line, _cur_col) = app.doc().line_col();
    let cursor_byte = app.doc().cursor;

    // 光标位置 (x, 顶部 y, 高度)：高度跟真实字形而不是整行行距，行距拉大时光标不会被拉成细长条。
    let mut caret_at: Option<(f32, f32, f32)> = None;
    for k in 0..visible {
        let r = first + k;
        if r >= total_rows {
            break;
        }
        let (li, s, e) = rows.at(r, &app.doc().buffer);
        let y = rect.top() + page.top_pad + r as f32 * line_h - scroll;
        // 行号只画在逻辑行的第一段（硬切出来的后续段不重复画）
        let line_start = app.doc().buffer.line_to_byte(li + 1).unwrap_or(0);
        if li + 1 == cur_line {
            painter.rect_filled(
                Rect::from_min_size(egui::pos2(rect.left(), y), egui::vec2(rect.width(), line_h)),
                Rounding::ZERO,
                theme::surface(),
            );
        }
        let text = app.doc().buffer.slice(s..e).to_string();
        // 空行也要布局一个空格占位，才能拿到真实基线给行号对齐，并让光标仍落在本行。
        let pl = layout_plain_text(&text, &font, theme::ink(), &typo);
        let mut job = pl.job;
        if text.is_empty() {
            job.append(" ", 0.0, TextFormat { font_id: font.clone(), color: theme::ink(), ..Default::default() });
        }
        let galley = ui.ctx().fonts(|f| f.layout_job(job));
        let pos = egui::pos2(text_x, y + (line_h - galley.size().y) * 0.5);
        if s == line_start && app.line_numbers {
            let center_y = pos.y + glyph_ink_center_y(&galley);
            paint_line_number(&painter, page.gutter_right, center_y, &format!("{}", li + 1), zoom, theme::ink_faint());
        }
        paint_weighted(&text_painter, pos, galley.clone());
        if cursor_byte >= s && cursor_byte <= e {
            let col = app.doc().buffer.slice(s..cursor_byte).chars().count();
            let shown = pl.boundaries.get(col).copied().unwrap_or(col);
            caret_at = Some((pos.x + glyph_x(&galley, shown), pos.y, galley.size().y));
        }
    }

    // 光标（大文件模式，同样规则）
    if !app.palette_open {
        let now = ui.input(|i| i.time);
        let solid = (now - app.caret_epoch) < 0.45;
        let left = 0.45 - (now - app.caret_epoch);
        let ms = if left > 0.0 { (left * 1000.0) as u64 + 10 } else { 120 };
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(ms));
        if (solid || (now * 1.8).sin() > -0.35) && !app.sidebar.renaming.is_some() {
            if let Some((x, y, h)) = caret_at {
                painter.line_segment(
                    [egui::pos2(x, y), egui::pos2(x, y + h)],
                    Stroke::new(1.5_f32, theme::caret()),
                );
            }
        }
    }

    paint_margin_guides(ui, &page, app);
    // 点击定位 + 输入
    if app.palette_open {
        return;
    }
    if let Some(press) = ui.input(|i| i.pointer.press_origin()).filter(|_| !margin_busy && app.margin_drag.is_none()) {
        if rect.contains(press) && press.x > text_x - 4.0 {
            // 按「视觉行」定位：硬切出来的后续段也要能点（LB-02）
            let row = (((press.y - rect.top() - page.top_pad + scroll) / line_h).floor().max(0.0) as usize)
                .min(total_rows.saturating_sub(1));
            let (_li, s, e) = rows.at(row, &app.doc().buffer);
            let line = app.doc().buffer.slice(s..e).to_string();
            let pl = layout_plain_text(&line, &font, theme::ink(), &typo);
            let galley = ui.ctx().fonts(|f| f.layout_job(pl.job));
            let mut byte_in_line = line.len();
            for (i, ch) in line.char_indices() {
                // 命中：点击位置落在第 i 个字（含其后的词距）的右边界之前 → 光标放到该字之前。
                // 位置直接取真实 galley 字形，和绘制/光标同源。
                let end_shown = pl.boundaries[i + ch.len_utf8()];
                let w = glyph_x(&galley, end_shown);
                if press.x - text_x < w {
                    byte_in_line = i;
                    break;
                }
            }
            app.doc_mut().cursor = s + byte_in_line;
            app.doc_mut().anchor = None;
        }
    }

    for ev in ui.input(|i| i.events.clone()) {
        match ev {
            egui::Event::Text(s) if !s.is_empty() => app.doc_mut().insert_typed(&s),
            egui::Event::Copy => {
                if let Some(text) = app.selection_text() {
                    ui.ctx().copy_text(text);
                }
            }
            egui::Event::Cut => {
                if let Some(text) = app.selection_text() {
                    ui.ctx().copy_text(text);
                    let _ = app.doc_mut().delete_selection();
                }
            }
            egui::Event::Paste(s) if !s.is_empty() => {
                let cleaned = orditex_syntax::paste::clean_paste(&s);
                app.doc_mut().insert_text(&cleaned);
            }
            egui::Event::Ime(egui::ImeEvent::Preedit(s)) => {
                if std::env::var("ORDITEX_IME_LOG").is_ok() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                        let _ = writeln!(f, "[{}] Preedit {:?}  caret={:?}", app.doc().cursor, s, app.ime_caret);
                    }
                }
                app.ime_preedit = s;
            }
            egui::Event::Ime(egui::ImeEvent::Enabled) | egui::Event::Ime(egui::ImeEvent::Disabled) => {
                if std::env::var("ORDITEX_IME_LOG").is_ok() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                        let _ = writeln!(f, "IME enabled/disabled, preedit cleared");
                    }
                }
                app.ime_preedit.clear();
            }
            egui::Event::Ime(egui::ImeEvent::Commit(s)) if !s.is_empty() => {
                if std::env::var("ORDITEX_IME_LOG").is_ok() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                        let _ = writeln!(f, "[{}] Commit {:?}", app.doc().cursor, s);
                    }
                }
                app.ime_preedit.clear();
                app.doc_mut().insert_typed(&s)
            }
            // 大文件模式也要翻页 / Home / End（不换行，所以步长按可视行数算）
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let page_step = line_h * ((rect.height() / line_h) - 2.0).max(1.0);
                match key {
                    egui::Key::PageDown => {
                        scroll = (scroll + page_step).clamp(0.0, max_scroll);
                    user_scrolled = true;
                    }
                    egui::Key::PageUp => {
                        scroll = (scroll - page_step).clamp(0.0, max_scroll);
                    user_scrolled = true;
                    }
                    egui::Key::Home => {
                        let start = app.doc().buffer.line_to_byte(cur_line).unwrap_or(0);
                        if modifiers.shift {
                            if app.doc().anchor.is_none() {
                                let c = app.doc().cursor;
                                app.doc_mut().anchor = Some(c);
                            }
                        } else {
                            app.doc_mut().anchor = None;
                        }
                        app.doc_mut().cursor = start;
                    }
                    egui::Key::End => {
                        // 行尾 = 下一行首字节 - 1（换行符之前），最后一行就是文本末尾
                        let end = {
                            let d = app.doc();
                            d.buffer
                                .line_to_byte(cur_line + 1)
                                .map(|x| x.saturating_sub(1))
                                .unwrap_or_else(|| d.buffer.len_bytes())
                        };
                        if modifiers.shift {
                            if app.doc().anchor.is_none() {
                                let c = app.doc().cursor;
                                app.doc_mut().anchor = Some(c);
                            }
                        } else {
                            app.doc_mut().anchor = None;
                        }
                        app.doc_mut().cursor = end;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    app.doc_mut().scroll = scroll;
    let _ = row_h;
}

/// 编辑区右键菜单：复制 / 连标记复制 / 全选 / 格式命令。
///
/// 之前只有快捷键和菜单栏，用户"手边点不到"（D1），档①的"连标记复制"也无处可选（B13a）。
fn draw_editor_menu(ctx: &egui::Context, app: &mut OrditexApp) {
    use egui::{Align2, Id, Order, Sense, Vec2};
    let Some(pos) = app.editor_menu else { return };
    let zh = app.lang == crate::i18n::Lang::Zh;
    // 剪切/粘贴必须在这里有入口：自绘编辑器没有系统右键菜单，
    // 少了这两项用户只能靠快捷键（IX-12 / F-06 / F-08）。
    let items: Vec<(&str, u8)> = vec![
        (if zh { "撤销" } else { "Undo" }, 10),
        (if zh { "重做" } else { "Redo" }, 11),
        (if zh { "剪切" } else { "Cut" }, 8),
        (if zh { "复制" } else { "Copy" }, 1),
        (if zh { "粘贴" } else { "Paste" }, 9),
        (if zh { "连标记一起复制" } else { "Copy with markup" }, 2),
        (if zh { "全选" } else { "Select all" }, 3),
        (if zh { "粗体" } else { "Bold" }, 4),
        (if zh { "斜体" } else { "Italic" }, 5),
        (if zh { "删除线" } else { "Strikethrough" }, 6),
        (if zh { "行内代码" } else { "Inline code" }, 7),
        (if zh { "查找…" } else { "Find…" }, 12),
    ];
    let row_h = 26.0;
    let w = 168.0;
    let h = row_h * items.len() as f32 + 8.0;
    let screen = ctx.screen_rect();
    let mut at = pos;
    if at.x + w > screen.right() {
        at.x = screen.right() - w - 4.0;
    }
    if at.y + h > screen.bottom() {
        at.y = screen.bottom() - h - 4.0;
    }
    let mut action: Option<u8> = None;
    // L3 编辑器右键：120ms settle 淡入，不缩放；Area/命中在最终 at，键盘/Esc 行为不经过动画。
    let mid = egui::Id::new(("editor_menu_enter", at.x.to_bits(), at.y.to_bits()));
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::QUICK);
    egui::Area::new(Id::new("editor_menu"))
        .order(Order::Tooltip)
        .fixed_pos(at)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::popover_shadow())
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_width(w);
                    for (label, code) in items.iter() {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(w - 8.0, row_h), Sense::click());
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
                            action = Some(*code);
                        }
                    }
                });
        });
    // 点外面关掉
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && action.is_none() {
        app.editor_menu = None;
        return;
    }
    if ctx.input(|i| i.pointer.any_click()) && action.is_none() {
        let inside = ctx
            .memory(|m| m.area_rect(Id::new("editor_menu")))
            .map(|r| ctx.input(|i| i.pointer.interact_pos()).map(|p| r.contains(p)).unwrap_or(false))
            .unwrap_or(false);
        if !inside {
            app.editor_menu = None;
        }
    }
    match action {
        Some(10) => { app.doc_mut().undo(); app.editor_menu = None; }
        Some(11) => { app.doc_mut().redo(); app.editor_menu = None; }
        Some(12) => { app.pending_find_mode = Some(false); app.editor_menu = None; }
        Some(1) => {
            let text = app.doc().selection_text(false);
            if !text.is_empty() {
                ctx.copy_text(text);
            }
            app.editor_menu = None;
        }
        Some(2) => {
            let text = app.doc().selection_text(true);
            if !text.is_empty() {
                ctx.copy_text(text);
            }
            app.editor_menu = None;
        }
        Some(3) => {
            let len = {
                use orditex_core::TextBuffer;
                app.doc().buffer.len_bytes()
            };
            let d = app.doc_mut();
            d.anchor = Some(0);
            d.cursor = len;
            app.editor_menu = None;
        }
        Some(8) => {
            // 剪切：复制 + 删选区（和 Ctrl+X 的 Event::Cut 同一条路）
            if let Some(text) = app.selection_text() {
                ctx.copy_text(text);
                let _ = app.doc_mut().delete_selection();
            }
            app.editor_menu = None;
        }
        Some(9) => {
            // 粘贴：让 winit 把剪贴板内容作为 Event::Paste 送回来，
            // 这样清洗（clean_paste）、撤销记录、光标推进都走同一条路径。
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            app.editor_menu = None;
        }
        Some(code) => {
            let cmd = match code {
                4 => orditex_core::CommandId::FmtBold,
                5 => orditex_core::CommandId::FmtItalic,
                6 => orditex_core::CommandId::FmtStrike,
                _ => orditex_core::CommandId::FmtInlineCode,
            };
            app.run_command(cmd);
            app.editor_menu = None;
        }
        None => {}
    }
    let _ = Vec2::ZERO;
}
