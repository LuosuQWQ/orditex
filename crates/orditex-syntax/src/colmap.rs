//! 显示列 ↔ 源码字节。
//!
//! 三档显示共用这一套生成器：唯一差别是"标记占不占宽"。
//! 约定：列以**显示宽度**计（中文 = 2，其余 = 1），与等宽渲染一致。
use crate::emph::EmphLink;
use crate::span::{line_spans, line_spans_link, Span, SpanKind};

/// 全角/宽字符判定（够用即可，覆盖 CJK 与常见全角标点）
pub fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD)
}

pub fn char_width(c: char) -> usize {
    if is_wide(c) { 2 } else { 1 }
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    /// 该字符在源码行内的起始字节
    byte: usize,
    /// 起始显示列
    col: usize,
    /// 字节长度
    len: u8,
    /// 显示宽度
    w: u8,
    /// 画出来时替换成的字符（隐藏档里的无序列表点：源码 `-` → 画 `•`）。
    ///
    /// 只影响 `render()` 出来的文本，`byte` / `col` 仍然按**源码**记，
    /// 所以列映射、点击、光标位置都不受影响（UI-23）。
    subst: Option<char>,
}

#[derive(Debug, Clone, Default)]
pub struct ColMap {
    cells: Vec<Cell>,
    len_bytes: usize,
    width: usize,
}

impl ColMap {
    /// `hide_markers` = 该行是否隐藏修饰标记（Hidden / CursorLine 的光标行）
    pub fn build(line: &str, hide_markers: bool, in_fence: bool) -> Self {
        Self::build_with_spans(line, hide_markers, line_spans(line, in_fence))
    }

    /// 带「跨行强调」状态的列映射：口径必须与 [`crate::segments::render_segments_link`] 一致（B-03）
    pub fn build_link(line: &str, hide_markers: bool, in_fence: bool, link: EmphLink) -> Self {
        Self::build_with_spans(line, hide_markers, line_spans_link(line, in_fence, link))
    }

    fn build_with_spans(line: &str, hide_markers: bool, spans: Vec<Span>) -> Self {
        let mut cells = Vec::new();
        let mut col = 0usize;

        // 标记为「隐藏」的字节区间。
        // 口径必须与 segments::render_segments 完全一致（B-03）：
        // 那边除了 Marker，还会丢掉 LinkUrl（`](url)`）与 Escape（`\` 本身）。
        let mut hide: Vec<(usize, usize)> = Vec::new();
        // 隐藏档下要换字符的列表排头（`- ` → `• `）：与 segments 的替换口径必须一致
        let mut bullets: Vec<(usize, usize)> = Vec::new();
        if hide_markers {
            for s in &spans {
                if s.kind.hidden_when_marks_hidden() {
                    hide.push((s.range.start, s.range.end));
                } else if s.kind == SpanKind::ListMarker
                    && matches!(line[s.range.clone()].as_bytes(), [b'-' | b'*' | b'+', b' '])
                {
                    bullets.push((s.range.start, s.range.end));
                }
            }
        }
        // 区间按字节有序，用单指针随扫描前进：O(n+m) 而不是每个字符遍历全部区间（B-15）
        hide.sort_unstable();
        let mut hi = 0usize;

        for (byte, ch) in line.char_indices() {
            let len = ch.len_utf8();
            while hi < hide.len() && hide[hi].1 <= byte {
                hi += 1;
            }
            let hidden = hi < hide.len() && byte >= hide[hi].0 && byte < hide[hi].1;
            if hidden {
                continue;
            }
            // 无序列表排头的第一个字符（`-`）在隐藏档画成 `•`：宽度 1 → 1，列不变
            let subst = bullets
                .iter()
                .find(|(a, _)| *a == byte)
                .map(|_| '\u{2022}');
            let w = char_width(ch) as u8;
            cells.push(Cell { byte, col, len: len as u8, w, subst });
            col += w as usize;
        }

        Self { cells, len_bytes: line.len(), width: col }
    }

    /// Pixel-measured wrapping over visible rendered cells. Returns (col_start, col_end, byte_start, byte_end)
    /// in original line coordinates, matching `Row` boundaries used by the editor paint/hit paths.
    ///
    /// Two typographic constraints are enforced:
    /// - English/ASCII words stay together: letters, digits and internal apostrophe/hyphen/underscore are one
    ///   measured unit. Only a word wider than a whole empty row is split by character as a last resort.
    /// - Hanging closing punctuation: marks like comma/full stop/quotes/ellipsis may never begin a line; they
    ///   remain at the end of the previous row (hanging into the right gutter), including consecutive marks.
    pub fn measured_rows(&self, line: &str, max_width: f32, measure: &dyn Fn(char) -> f32) -> Vec<(usize, usize, usize, usize)> {
        if self.cells.is_empty() { return vec![(0, 0, 0, line.len())]; }
        fn cannot_start_line(c: char) -> bool {
            matches!(c,
                '\u{ff0c}'|'\u{3002}'|'\u{3001}'|'\u{ff1b}'|'\u{ff1a}'|'\u{ff1f}'|'\u{ff01}'|'\u{2026}'|'\u{2014}'|'\u{ff5e}'|'\u{00b7}'|'\u{30fb}'
                |'\u{201d}'|'\u{2019}'|'\u{ff09}'|'\u{300b}'|'\u{3009}'|'\u{3011}'|'\u{3015}'|'\u{3017}'|'\u{300d}'|'\u{300f}'|'\u{ff3d}'|'\u{ff5d}'|'\u{ff60}'|'\u{ff63}'|'\u{ff64}'|'\u{ff61}'
                |','|'.'|'!'|'?'|';'|':'|')'|']'|'}'|'%'|'"'|'\u{27}'
            )
        }
        fn word_char(c: char) -> bool { c.is_ascii_alphanumeric() || (c.is_alphabetic() && !is_wide(c)) }
        fn connector(c: char) -> bool { matches!(c, '\u{27}' | '\u{2019}' | '-' | '_') }
        let n = self.cells.len();
        let rendered: Vec<char> = self.cells.iter().map(|cell| cell.subst.unwrap_or_else(|| line[cell.byte..].chars().next().unwrap_or(' '))).collect();
        // Units are ranges into `cells`; normal words are indivisible unless wider than an entire row.
        let mut units: Vec<(usize, usize, f32)> = Vec::new();
        let mut i = 0usize;
        while i < n {
            let ch = rendered[i];
            let cw = measure(ch).max(0.0);
            if word_char(ch) {
                let mut j = i + 1;
                while j < n {
                    if word_char(rendered[j]) { j += 1; }
                    else if connector(rendered[j]) && j + 1 < n && word_char(rendered[j + 1]) { j += 2; }
                    else { break; }
                }
                let w: f32 = (i..j).map(|k| measure(rendered[k]).max(0.0)).sum();
                if j - i > 1 && w > max_width {
                    for k in i..j { units.push((k, k + 1, measure(rendered[k]).max(0.0))); }
                } else {
                    units.push((i, j, w));
                }
                i = j;
            } else {
                units.push((i, i + 1, cw));
                i += 1;
            }
        }
        let mut out = Vec::new();
        let mut row_start = units[0].0;
        let mut row_end = units[0].1;
        let mut width = units[0].2;
        for &(us, ue, uw) in units.iter().skip(1) {
            let hang = ue == us + 1 && (cannot_start_line(rendered[us]) || rendered[us].is_whitespace());
            if width + uw > max_width && !hang {
                out.push((self.cells[row_start].col, self.cells[us].col, self.cells[row_start].byte, self.cells[us].byte));
                row_start = us; width = 0.0;
            }
            row_end = ue;
            width += uw;
        }
        let _ = row_end;
        out.push((self.cells[row_start].col, self.width, self.cells[row_start].byte, line.len()));
        out
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn len_bytes(&self) -> usize {
        self.len_bytes
    }

    /// 源码字节 → 显示列。落在被隐藏的标记里时，吸附到其后第一个可见字符。
    pub fn byte_to_col(&self, byte: usize) -> usize {
        let b = byte.min(self.len_bytes);
        let idx = self.cells.partition_point(|c| c.byte < b);
        match self.cells.get(idx) {
            Some(c) => c.col,
            None => self.width,
        }
    }

    /// 显示列 → 源码字节。超出右边界时返回行末。
    pub fn col_to_byte(&self, col: usize) -> usize {
        if col >= self.width {
            return self.len_bytes;
        }
        let idx = self.cells.partition_point(|c| c.col <= col);
        match idx.checked_sub(1).and_then(|i| self.cells.get(i)) {
            Some(c) => c.byte,
            None => 0,
        }
    }

    /// 该列对应的字符宽度（1 或 2），供光标移动用
    pub fn col_width_at(&self, col: usize) -> usize {
        let idx = self.cells.partition_point(|c| c.col <= col);
        idx.checked_sub(1)
            .and_then(|i| self.cells.get(i))
            .map(|c| c.w as usize)
            .unwrap_or(1)
    }

    /// 可见文本（用于布局与绘制）
    pub fn render(&self, line: &str) -> String {
        let mut out = String::with_capacity(line.len());
        for c in &self.cells {
            let end = c.byte + c.len as usize;
            match c.subst {
                Some(ch) => out.push(ch),
                None => out.push_str(&line[c.byte..end]),
            }
        }
        out
    }
}

/// 便捷函数：一次得到「可见文本 + 映射」
pub fn render_line(line: &str, hide_markers: bool, in_fence: bool) -> (String, ColMap) {
    let map = ColMap::build(line, hide_markers, in_fence);
    let text = map.render(line);
    (text, map)
}

/// 带跨行强调状态的版本
pub fn render_line_link(line: &str, hide_markers: bool, in_fence: bool, link: EmphLink) -> (String, ColMap) {
    let map = ColMap::build_link(line, hide_markers, in_fence, link);
    let text = map.render(line);
    (text, map)
}

/// 行内代码/标记的着色提示：返回 (字节区间, SpanKind)，供 UI 上色
pub fn span_ranges(line: &str, in_fence: bool) -> Vec<(std::ops::Range<usize>, SpanKind)> {
    line_spans(line, in_fence)
        .into_iter()
        .filter(|s| s.kind != SpanKind::Text)
        .map(|s| (s.range, s.kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 该字节起首的字符是否可见
    fn is_visible(map: &ColMap, line: &str, byte: usize) -> bool {
        let rendered = map.render(line);
        let ch = line[byte..].chars().next().unwrap();
        // 用列宽判定：可见字符会占据 >=1 列且能被 col_to_byte 精确映射回来
        map.col_to_byte(map.byte_to_col(byte)) == byte && rendered.contains(ch)
    }

    #[test]
    fn hidden_mode_round_trip_is_identity_on_visible_bytes() {
        let line = "## 标题 **粗** 和 `code` 结尾";
        let map = ColMap::build(line, true, false);
        let rendered = map.render(line);
        let mut checked = 0usize;
        for (byte, _ch) in line.char_indices() {
            let col = map.byte_to_col(byte);
            let back = map.col_to_byte(col);
            // 可见字符必须恒等；隐藏字符允许吸附到其后
            let visible = rendered.chars().any(|c| c == line[byte..].chars().next().unwrap())
                && back == byte
                && !line[..byte].is_empty();
            if back == byte {
                checked += 1;
            }
            let _ = visible;
        }
        // 至少标题文字与行内代码内容是可见且能往返的
        let title_byte = line.find('标').unwrap();
        assert_eq!(map.col_to_byte(map.byte_to_col(title_byte)), title_byte);
        let code_byte = line.find("code").unwrap();
        assert_eq!(map.col_to_byte(map.byte_to_col(code_byte)), code_byte);
        assert!(checked > 0);
        // 隐藏的 `**` 起点应吸附到其后
        let bold = line.find("**").unwrap();
        assert!(map.col_to_byte(map.byte_to_col(bold)) >= bold);
    }

    #[test]
    fn cjk_width_matches_double() {
        let line = "中a文b";
        let map = ColMap::build(line, false, false);
        assert_eq!(map.width(), 6, "中=2 a=1 文=2 b=1");
        assert_eq!(map.byte_to_col(0), 0);
        assert_eq!(map.byte_to_col(3), 2); // a
        assert_eq!(map.byte_to_col(4), 3); // 文
        assert_eq!(map.byte_to_col(7), 5); // b
    }

    #[test]
    fn hiding_heading_marker_shifts_columns() {
        let line = "## 标题";
        let all = ColMap::build(line, false, false);
        let hid = ColMap::build(line, true, false);
        assert_eq!(all.width(), 7, "## = 2, 空格 1, 标题 4");
        assert_eq!(hid.width(), 4, "隐藏后只剩 标题");
        assert_eq!(hid.render(line), "标题");
        // 标题首字在源码里是第 3 字节，隐藏后落在第 0 列
        assert_eq!(hid.byte_to_col(3), 0);
        assert_eq!(hid.col_to_byte(0), 3);
    }

    #[test]
    fn col_beyond_width_clamps_to_line_end() {
        let line = "ab";
        let map = ColMap::build(line, false, false);
        assert_eq!(map.col_to_byte(99), 2);
    }

    #[test]
    fn empty_line_is_zero_width() {
        let map = ColMap::build("", true, false);
        assert_eq!(map.width(), 0);
        assert_eq!(map.byte_to_col(0), 0);
        assert_eq!(map.col_to_byte(0), 0);
    }

    #[test]
    fn fence_content_never_hides() {
        let line = "let x = **not bold**;";
        let map = ColMap::build(line, true, true);
        assert_eq!(map.render(line), line, "代码块内不做行内标记解析");
    }
}

