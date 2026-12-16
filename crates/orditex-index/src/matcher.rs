//! 逐字验证与命中行/片段构造。
//!
//! 倒排只负责「筛候选」，真正判定命中、算行列、切片段都在这里做——
//! 因此**分词不影响正确性**：`中文abc中文` 搜 `bc中` 一定命中。
//!
//! 热路径：用 `memchr` 找首字节锚点，再按需做 `eq_ignore_ascii_case` 比较。

use memchr::{memchr, memchr2};

use crate::query::{PREVIEW_MAX_CHARS, SearchHit};

/// 一次字节级命中。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

/// 词字符：字母 / 数字 / 下划线（`whole_word` 的边界判定口径）。
#[inline]
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[inline]
fn boundary_ok(text: &str, start: usize, end: usize) -> bool {
    let prev = text[..start].chars().next_back().is_some_and(is_word_char);
    let next = text[end..].chars().next().is_some_and(is_word_char);
    !prev && !next
}

/// 首字节锚点的两种可能写法（区分大小写时相同）。
#[inline]
fn anchors(first: u8, case_sensitive: bool) -> (u8, u8) {
    if case_sensitive || !first.is_ascii_alphabetic() {
        (first, first)
    } else {
        (first.to_ascii_lowercase(), first.to_ascii_uppercase())
    }
}

/// 在 `text` 里找出全部命中（允许重叠，升序）。
///
/// - `case_sensitive = false` 时只折叠 **ASCII** 大小写；CJK 逐字节精确比较；
/// - `whole_word = true` 时要求两侧都不紧邻词字符。
pub fn find_all(text: &str, needle: &str, case_sensitive: bool, whole_word: bool) -> Vec<Match> {
    let hay = text.as_bytes();
    let ndl = needle.as_bytes();
    let mut out = Vec::new();
    if ndl.is_empty() || hay.len() < ndl.len() {
        return out;
    }
    let (a1, a2) = anchors(ndl[0], case_sensitive);
    let mut i = 0usize;
    while i + ndl.len() <= hay.len() {
        let rel = if a1 == a2 { memchr(a1, &hay[i..]) } else { memchr2(a1, a2, &hay[i..]) };
        let Some(rel) = rel else { break };
        let start = i + rel;
        let end = start + ndl.len();
        if end > hay.len() {
            break;
        }
        let same = if case_sensitive {
            &hay[start..end] == ndl
        } else {
            hay[start..end].eq_ignore_ascii_case(ndl)
        };
        if same && (!whole_word || boundary_ok(text, start, end)) {
            out.push(Match { start, end });
        }
        i = start + 1; // 逐字节推进 → 支持重叠命中（如 aaa 里搜 aa）
    }
    out
}

/// 是否命中（不构造片段，给 `replace` 之类的后续工序复用）。
pub fn matches_any(text: &str, needle: &str, case_sensitive: bool, whole_word: bool) -> bool {
    let hay = text.as_bytes();
    let ndl = needle.as_bytes();
    if ndl.is_empty() || hay.len() < ndl.len() {
        return false;
    }
    let (a1, a2) = anchors(ndl[0], case_sensitive);
    let mut i = 0usize;
    while i + ndl.len() <= hay.len() {
        let rel = if a1 == a2 { memchr(a1, &hay[i..]) } else { memchr2(a1, a2, &hay[i..]) };
        let Some(rel) = rel else { return false };
        let start = i + rel;
        let end = start + ndl.len();
        if end > hay.len() {
            return false;
        }
        let same = if case_sensitive {
            &hay[start..end] == ndl
        } else {
            hay[start..end].eq_ignore_ascii_case(ndl)
        };
        if same && (!whole_word || boundary_ok(text, start, end)) {
            return true;
        }
        i = start + 1;
    }
    false
}

/// 从 `from` 起前进 `n` 个字符，最多到 `limit`（字节上限，`limit` 必须是 char 边界）。
fn advance_chars(text: &str, from: usize, n: usize, limit: usize) -> usize {
    let mut pos = from;
    for _ in 0..n {
        if pos >= limit {
            break;
        }
        let c = text[pos..].chars().next().expect("char boundary");
        pos += c.len_utf8();
    }
    pos.min(limit)
}

/// 把一篇文档里的命中整理成「一行一条」的 [`SearchHit`]。
///
/// `matches` 必须升序（[`find_all`] 的返回值满足）。同一行的多处命中合并进同一条
/// `SearchHit` 的 `ranges`（VS Code 的搜索面板就是这种聚合方式）。
pub fn hits_for_doc(path: &str, text: &str, matches: &[Match]) -> Vec<SearchHit> {
    let mut out: Vec<SearchHit> = Vec::new();
    if matches.is_empty() {
        return out;
    }
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut line_no = 1usize;
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i < matches.len() {
        // 把 line_start 推到包含 matches[i].start 的那一行
        loop {
            let line_end = memchr(b'\n', &bytes[line_start..]).map(|o| line_start + o).unwrap_or(len);
            if matches[i].start < line_end || line_end == len {
                break;
            }
            line_start = line_end + 1;
            line_no += 1;
        }
        let line_end = memchr(b'\n', &bytes[line_start..]).map(|o| line_start + o).unwrap_or(len);
        let mut group: Vec<Match> = Vec::new();
        while i < matches.len() && matches[i].end <= line_end {
            group.push(matches[i]);
            i += 1;
        }
        if group.is_empty() {
            // 命中跨越了换行（查询串里带 \n）：算不了行内列，跳过这一处
            i += 1;
        } else {
            out.push(make_hit(path, text, line_no, line_start, line_end, &group));
        }
        if line_end >= len {
            break;
        }
        line_start = line_end + 1;
        line_no += 1;
    }
    out
}

/// 组装单行命中：去首尾空白 → 必要时围绕首个命中开窗 → 计算相对区间。
fn make_hit(path: &str, text: &str, line: usize, line_start: usize, line_end: usize, group: &[Match]) -> SearchHit {
    // 去首尾空白，但**不能把命中本身剪掉**（查询串可以以空白开头/结尾）
    let first = group[0].start;
    let last_end = group[group.len() - 1].end;
    let mut s = line_start;
    let mut e = line_end;
    while s < e && s < first {
        let c = text[s..].chars().next().expect("boundary");
        if c.is_whitespace() {
            s += c.len_utf8();
        } else {
            break;
        }
    }
    while e > s && e > last_end {
        let c = text[..e].chars().next_back().expect("boundary");
        if c.is_whitespace() {
            e -= c.len_utf8();
        } else {
            break;
        }
    }
    let col = text[line_start..first].chars().count() + 1;

    let total_chars = text[s..e].chars().count();
    let mut pstart = s;
    let mut pend = e;
    let mut prefix = "";
    let mut suffix = "";
    if total_chars > PREVIEW_MAX_CHARS {
        let ci = text[s..first].chars().count();
        let lead = PREVIEW_MAX_CHARS / 3;
        let want_start = ci.saturating_sub(lead);
        let start_ci = if want_start + PREVIEW_MAX_CHARS > total_chars {
            total_chars.saturating_sub(PREVIEW_MAX_CHARS)
        } else {
            want_start
        };
        pstart = advance_chars(text, s, start_ci, e);
        pend = advance_chars(text, pstart, PREVIEW_MAX_CHARS, e);
        if pstart > s {
            prefix = "…";
        }
        if pend < e {
            suffix = "…";
        }
    }
    let mut preview = String::with_capacity(prefix.len() + (pend - pstart) + suffix.len());
    preview.push_str(prefix);
    preview.push_str(&text[pstart..pend]);
    preview.push_str(suffix);
    let off = prefix.len();
    let ranges = group
        .iter()
        .filter(|m| m.start >= pstart && m.end <= pend)
        .map(|m| (off + m.start - pstart)..(off + m.end - pstart))
        .collect();
    SearchHit { path: path.to_string(), line, col, preview, ranges }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(text: &str, needle: &str) -> Vec<(usize, usize)> {
        find_all(text, needle, false, false).into_iter().map(|m| (m.start, m.end)).collect()
    }

    #[test]
    fn finds_mixed_substring() {
        assert_eq!(idx("中文abc中文", "bc中"), vec![(7, 12)]);
        assert_eq!(idx("中文abc中文", "中文"), vec![(0, 6), (9, 15)]);
        assert_eq!(idx("中文abc中文", "abc中"), vec![(6, 12)]);
    }

    #[test]
    fn case_rules() {
        assert_eq!(idx("Hello HELLO hello", "hello").len(), 3);
        assert_eq!(find_all("Hello HELLO hello", "hello", true, false).len(), 1);
        assert_eq!(find_all("Hello HELLO hello", "Hello", true, false).len(), 1);
    }

    #[test]
    fn whole_word_rules() {
        assert_eq!(find_all("quick quicksilver qu-ick", "quick", false, false).len(), 2);
        let ww = find_all("quick quicksilver qu-ick", "quick", false, true);
        assert_eq!(ww.len(), 1);
        assert_eq!(ww[0].start, 0);
        assert!(matches_any("quick quicksilver", "quick", false, true));
        assert!(!matches_any("quicksilver", "quick", false, true));
    }

    #[test]
    fn overlapping() {
        assert_eq!(idx("aaaa", "aa").len(), 3); // 位置 0/1/2
    }

    #[test]
    fn needle_longer_than_text() {
        assert!(idx("ab", "abc").is_empty());
        assert!(idx("", "abc").is_empty());
        assert!(!matches_any("ab", "abc", false, false));
    }

    #[test]
    fn line_and_col_are_one_based() {
        let text = "第一行\n  中文abc中文  \n第三行";
        let hits = hits_for_doc("a.md", text, &find_all(text, "bc中", false, false));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].col, 6); // 两个空格 + 中文a = 5 个字符 → 第 6 列
        assert_eq!(hits[0].preview, "中文abc中文");
        let r = hits[0].ranges[0].clone();
        assert_eq!(&hits[0].preview[r], "bc中");
    }

    #[test]
    fn groups_matches_per_line() {
        let text = "a b a b a\nc a\n";
        let hits = hits_for_doc("a.md", text, &find_all(text, "a", false, false));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].ranges.len(), 3);
        assert_eq!(hits[1].ranges.len(), 1);
    }

    #[test]
    fn query_with_leading_space_still_gets_ranges() {
        let text = "    海风 起\n";
        let hits = hits_for_doc("a.md", text, &find_all(text, " 海风", false, false));
        assert_eq!(hits.len(), 1);
        assert!(!hits[0].ranges.is_empty(), "命中区间不能被 trim 掉");
        let r = hits[0].ranges[0].clone();
        assert_eq!(&hits[0].preview[r], " 海风");
    }

    #[test]
    fn long_line_is_windowed() {
        let text = format!("{}命中{}", "x".repeat(500), "y".repeat(500));
        let hits = hits_for_doc("a.md", &text, &find_all(&text, "命中", false, false));
        assert_eq!(hits.len(), 1);
        assert!(hits[0].preview.chars().count() <= PREVIEW_MAX_CHARS + 2);
        assert!(hits[0].preview.contains('命'));
        let r = hits[0].ranges[0].clone();
        assert_eq!(&hits[0].preview[r], "命中");
    }
}

