//! 行布局：软换行（B2.2 单 `\n` 段内换行）与命中测试。
use crate::colmap::{render_line_link, ColMap};
use crate::emph::EmphLink;

#[derive(Debug, Clone)]
pub struct Row {
    /// 该行在源文本中的起始字节（软换行的每一段都指回同一源行）
    pub line_byte: usize,
    /// 段内起点（显示列，相对整个源行）
    pub col_start: usize,
    /// 段内终点（显示列，开区间）
    pub col_end: usize,
    /// 本段可见文本
    pub text: String,
    /// 本段起点对应的源码字节
    pub byte_start: usize,
    /// 本段终点对应的源码字节
    pub byte_end: usize,
}

/// 单行布局。`max_cols` 为 0 表示不换行。
pub fn layout_line(line: &str, line_byte: usize, hide_markers: bool, in_fence: bool, max_cols: usize) -> (Vec<Row>, ColMap) {
    layout_line_link(line, line_byte, hide_markers, in_fence, max_cols, EmphLink::default())
}

/// 单行布局（带跨行强调状态）：换行位置必须和渲染用同一份列映射，否则隐藏档下会错行。
pub fn layout_line_link(
    line: &str,
    line_byte: usize,
    hide_markers: bool,
    in_fence: bool,
    max_cols: usize,
    link: EmphLink,
) -> (Vec<Row>, ColMap) {
    let (text, map) = render_line_link(line, hide_markers, in_fence, link);
    if max_cols == 0 || map.width() <= max_cols {
        let row = Row {
            line_byte,
            col_start: 0,
            col_end: map.width(),
            byte_start: 0,
            byte_end: line.len(),
            text,
        };
        return (vec![row], map);
    }

    let mut rows = Vec::new();
    let mut col = 0usize;
    while col < map.width() {
        let end_col = (col + max_cols).min(map.width());
        let bs = map.col_to_byte(col);
        let be = map.col_to_byte(end_col);
        let seg: String = line[bs..be].chars().collect();
        rows.push(Row {
            line_byte,
            col_start: col,
            col_end: end_col,
            byte_start: bs,
            byte_end: be,
            text: seg,
        });
        col = end_col;
    }
    (rows, map)
}

/// Pixel-based soft wrapping for the editor: same syntax rendering/ColMap as `layout_line_link`, but break
/// positions are chosen by measured rendered glyph advances rather than a fixed ASCII column width. This keeps
/// proportional Latin + proportional CJK fonts inside the available width instead of accumulating overflow.
pub fn layout_line_measured(
    line: &str,
    line_byte: usize,
    hide_markers: bool,
    in_fence: bool,
    link: EmphLink,
    max_width: f32,
    measure: &dyn Fn(char) -> f32,
) -> (Vec<Row>, ColMap) {
    let (text, map) = render_line_link(line, hide_markers, in_fence, link);
    if !(max_width.is_finite() && max_width > 1.0) {
        return (vec![Row { line_byte, col_start: 0, col_end: map.width(), byte_start: 0, byte_end: line.len(), text }], map);
    }
    let ranges = map.measured_rows(line, max_width, measure);
    let rows = ranges.into_iter().map(|(cs, ce, bs, be)| Row {
        line_byte, col_start: cs, col_end: ce, byte_start: bs, byte_end: be,
        text: line.get(bs..be).unwrap_or("").to_string(),
    }).collect();
    (rows, map)
}

/// 命中测试：给定软换行后的行索引与段内显示列，返回源码字节。
///
/// 注意：`Row.text` 在隐藏档下可能被换过字符（列表排头 `- ` → `• `，两字符等宽），
/// 这时按字节累加会偏 2 字节。仓里只有本模块的单测用 `hit_test`，UI 走自己的
/// 命中路径（`ui/editor.rs` 用 `RowPaint` 的逐字符源码字节表），所以这里不额外记表。
pub fn hit_test(rows: &[Row], row_index: usize, col_in_row: usize) -> usize {
    let Some(row) = rows.get(row_index) else {
        return rows.last().map(|r| r.byte_end).unwrap_or(0);
    };
    let seg_len = row.text.len();
    if seg_len == 0 {
        return row.byte_start;
    }
    // 按显示宽度在段内定位
    let mut acc = 0usize;
    let mut byte = row.byte_start;
    for ch in row.text.chars() {
        let w = crate::colmap::char_width(ch);
        if acc + w > col_in_row {
            return byte;
        }
        acc += w;
        byte += ch.len_utf8();
    }
    row.byte_end
}

/// 整篇布局：返回 (每行的 Row 列表, 每行的 ColMap)
pub fn layout(
    lines: &[&str],
    hide_for_line: impl Fn(usize) -> bool,
    in_fence: impl Fn(usize) -> bool,
    max_cols: usize,
) -> Vec<(Vec<Row>, ColMap)> {
    let mut out = Vec::with_capacity(lines.len());
    let mut byte = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let (rows, map) = layout_line(line, byte, hide_for_line(i), in_fence(i), max_cols);
        out.push((rows, map));
        byte += line.len() + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_wrap_when_fits() {
        let (rows, map) = layout_line("中文 abc", 0, false, false, 40);
        assert_eq!(rows.len(), 1);
        assert_eq!(map.width(), 8); // 中2 文2 空格1 a1 b1 c1
    }

    #[test]
    fn soft_wrap_splits_by_display_width() {
        let (rows, _) = layout_line("abcdefghij", 0, false, false, 4);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].text, "abcd");
        assert_eq!(rows[1].text, "efgh");
        assert_eq!(rows[2].text, "ij");
    }

    #[test]
    fn wrap_respects_cjk_width() {
        let (rows, _) = layout_line("中中中", 0, false, false, 4);
        assert_eq!(rows.len(), 2, "每个中文 2 列，4 列一行只能放 2 个字");
        assert_eq!(rows[0].text, "中中");
        assert_eq!(rows[1].text, "中");
    }

    #[test]
    fn hit_test_maps_back_to_bytes() {
        let (rows, _) = layout_line("中文abc", 0, false, false, 0);
        assert_eq!(hit_test(&rows, 0, 0), 0);
        assert_eq!(hit_test(&rows, 0, 2), 3); // 文
        assert_eq!(hit_test(&rows, 0, 4), 6); // a
    }

    #[test]
    fn hit_test_on_wrapped_rows() {
        let (rows, _) = layout_line("abcdefgh", 0, false, false, 3);
        assert_eq!(hit_test(&rows, 1, 0), 3);
        assert_eq!(hit_test(&rows, 2, 1), 7);
    }
}


#[test]
fn measured_wrap_word_aware_and_hanging_punctuation() {
    use super::*;
    let one = |c: char| if c.is_ascii() && c != ' ' { 1.0 } else if c == ' ' { 1.0 } else { 2.0 };
    // Chinese letters are 2 units each. Width 6 fits three letters; the full stop hangs on that row.
    let (rows, _) = layout_line_measured("\u{7532}\u{4e59}\u{4e19}\u{3002}\u{4e01}", 0, false, false, EmphLink::default(), 6.0, &one);
    let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, vec!["\u{7532}\u{4e59}\u{4e19}\u{3002}", "\u{4e01}"], "closing full stop hangs at previous row end");
    let (rows, _) = layout_line_measured("\u{7532}\u{4e59}\u{4e19}\u{2026}\u{201d}\u{4e01}", 0, false, false, EmphLink::default(), 6.0, &one);
    let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
    assert!(texts[0].ends_with("\u{2026}\u{201d}"), "consecutive closing marks follow the previous row: {texts:?}");
    assert_eq!(texts[1], "\u{4e01}");
    // English words are indivisible units at row boundaries; spaces stay after previous text.
    let measure = |_c: char| 8.0;
    let (rows, _) = layout_line_measured("aa ok", 0, false, false, EmphLink::default(), 20.0, &measure);
    let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, vec!["aa ", "ok"], "ok moves to next row whole, never o / k");
    assert!(texts.iter().all(|s| !s.starts_with(' ')));
    let (rows, _) = layout_line_measured("don't-stop ok", 0, false, false, EmphLink::default(), 88.0, &measure);
    let texts: Vec<&str> = rows.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, vec!["don't-stop ", "ok"], "apostrophe and hyphen inside word do not split it");
    // Only a word wider than a whole empty row falls back to character chunks.
    let (rows, _) = layout_line_measured("abcdefghij", 0, false, false, EmphLink::default(), 3.0, &|_| 1.0);
    assert!(rows.len() > 1 && rows.iter().all(|r| r.text.chars().count() <= 3));
}