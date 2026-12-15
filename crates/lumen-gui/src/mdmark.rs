//! 光标处的「格式」判定与行首块级标记的识别（UI-32/33/34/35 的唯一口径）。
//!
//! 为什么单独一层：这三件事（**这一行是什么块**、**光标在哪些行内格式里**、
//! **哪一段是包住它的标记**）以前在 `app.rs::prefix_lines`、`ui/toolbar.rs`
//! 各写一份字符串猜测，口径一旦分开就会打架——工具栏说"没有粗体"、点一下又
//! 叠一层 `****`。这里全部改用 syntax 层的 `line_spans`（渲染/光标映射也是它），
//! 于是"画出来的"和"按钮以为的"永远是同一个东西。
use std::ops::Range;

use lumen_syntax::{line_spans, SpanKind};

/// 行首块级标记的种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    None,
    Heading(u8),
    Quote,
    Bullet,
    /// 有序列表，带上原来的编号（`3. x` → `Ordered(3)`）
    Ordered(u32),
}

/// 一行开头的块级标记：`indent` 之前是缩进，`indent..len` 是标记本身。
#[derive(Debug, Clone, Copy)]
pub struct Prefix {
    /// 行首缩进的字节数（标记要插在缩进**之后**，嵌套列表才不会被顶到行首）
    pub indent: usize,
    /// 标记结束的字节位置（含缩进）；`indent == len` 表示没有标记
    pub len: usize,
    pub block: Block,
}

/// 扫行首的块级标记（缩进 / 标题 / 引用 / 列表，可叠加：`> - x`）。
///
/// 口径与 `lumen_syntax::span::scan_block_prefix` 对齐：`#{1,6}` + 一个空格才是标题、
/// `> ` 可连续、列表认 `- * +` 与 `1. / 1)`，任务列表 `- [ ] ` 也算无序列表。
pub fn scan_prefix(line: &str) -> Prefix {
    let b = line.as_bytes();
    let indent = b.iter().take_while(|c| **c == b' ' || **c == b'\t').count();
    let mut i = indent;
    let mut block = Block::None;
    // 最多剥 4 层（`> > > - x` 这种已经没人写得出来了）
    for _ in 0..4 {
        let rest = &line[i..];
        // 标题：#{1,6} + 空格
        let hashes = rest.bytes().take_while(|c| *c == b'#').count();
        if (1..=6).contains(&hashes) && rest.as_bytes().get(hashes) == Some(&b' ') {
            block = Block::Heading(hashes as u8);
            i += hashes + 1;
            continue;
        }
        // 引用：`>` 连着几个都算一层（`>> x`）
        if rest.starts_with('>') {
            let mut q = 0usize;
            while rest.as_bytes().get(q) == Some(&b'>') {
                q += 1;
                if rest.as_bytes().get(q) == Some(&b' ') {
                    q += 1;
                }
            }
            block = Block::Quote;
            i += q;
            continue;
        }
        // 列表（含任务列表）
        if let Some((n, ordered)) = list_marker(rest) {
            block = match ordered {
                Some(k) => Block::Ordered(k),
                None => Block::Bullet,
            };
            i += n;
            continue;
        }
        break;
    }
    Prefix { indent, len: i, block }
}

/// 列表排头的长度（`- ` `* ` `+ ` `- [ ] ` `1. ` `1) `），以及有序列表的编号
fn list_marker(rest: &str) -> Option<(usize, Option<u32>)> {
    let b = rest.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        // 任务列表整段算标记，免得多点一次列表就在前面叠出 `- - [ ] x`
        if b.len() >= 6 && b[2] == b'[' && b[4] == b']' && b[5] == b' ' {
            return Some((6, None));
        }
        return Some((2, None));
    }
    let mut d = 0usize;
    while d < b.len() && b[d].is_ascii_digit() {
        d += 1;
    }
    if d > 0 && b.len() > d + 1 && matches!(b[d], b'.' | b')') && b[d + 1] == b' ' {
        let n = rest[..d].parse::<u32>().ok()?;
        return Some((d + 2, Some(n)));
    }
    None
}

/// 光标处的行内强调属性：(粗体, 斜体, 删除线, 行内代码)。
///
/// `at` 是**行内**字节偏移；落在内容两端都算"在里面"（光标停在 `x` 前后都该亮按钮）。
pub fn emph_bits_at(line: &str, at: usize) -> (bool, bool, bool, bool) {
    let mut bits = (false, false, false, false);
    if line.is_empty() {
        return bits;
    }
    let at = at.min(line.len());
    for sp in line_spans(line, false) {
        if !(sp.range.start <= at && at <= sp.range.end) {
            continue;
        }
        if sp.kind == SpanKind::Code {
            bits.3 = true;
            continue;
        }
        if sp.kind.is_emphasis_content() {
            let (b, i, s) = sp.kind.emph_bits();
            bits.0 |= b;
            bits.1 |= i;
            bits.2 |= s;
        }
    }
    bits
}

/// 包住光标的**那一层**标记：返回两段要删掉的字节区间（行内偏移）。
///
/// 只切 `mark.len()` 个字节，而且从**内侧**切：`***x***` 上点 B 变成 `*x*`
/// （降一层），而不是把三层全拆了。找不到（光标不在这种格式里）返回 `None`。
pub fn enclosing_mark(line: &str, at: usize, mark: &str) -> Option<(Range<usize>, Range<usize>)> {
    let m = mark.len();
    if m == 0 || line.is_empty() {
        return None;
    }
    let at = at.min(line.len());
    let spans = line_spans(line, false);
    // 光标落点最内层的内容段
    let mut content: Option<&lumen_syntax::Span> = None;
    for sp in &spans {
        if !(sp.range.start <= at && at <= sp.range.end) {
            continue;
        }
        let hit = if sp.kind == SpanKind::Code {
            mark == "`"
        } else if sp.kind.is_emphasis_content() {
            let (b, i, s) = sp.kind.emph_bits();
            match mark {
                "**" => b,
                "*" => i,
                "~~" => s,
                _ => false,
            }
        } else {
            false
        };
        if !hit {
            continue;
        }
        let inner = content.map_or(true, |cur| sp.range.start >= cur.range.start && sp.range.end <= cur.range.end);
        if inner {
            content = Some(sp);
        }
    }
    let c = content?;
    // 紧贴内容两侧的标记段
    let left = spans.iter().find(|sp| sp.kind == SpanKind::Marker && sp.range.end == c.range.start)?;
    let right = spans.iter().find(|sp| sp.kind == SpanKind::Marker && sp.range.start == c.range.end)?;
    if left.range.len() < m || right.range.len() < m {
        return None;
    }
    Some(((left.range.end - m)..left.range.end, right.range.start..(right.range.start + m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_scan_matches_the_syntax_layer() {
        assert_eq!(scan_prefix("# x").block, Block::Heading(1));
        assert_eq!(scan_prefix("###### x").block, Block::Heading(6));
        assert_eq!(scan_prefix("#x").block, Block::None, "没空格不是标题");
        assert_eq!(scan_prefix("> 引用").block, Block::Quote);
        assert_eq!(scan_prefix("- x").block, Block::Bullet);
        assert_eq!(scan_prefix("* x").block, Block::Bullet);
        assert_eq!(scan_prefix("+ x").block, Block::Bullet);
        assert_eq!(scan_prefix("12. x").block, Block::Ordered(12));
        assert_eq!(scan_prefix("3) x").block, Block::Ordered(3));
        assert_eq!(scan_prefix("> - x").block, Block::Bullet);
        assert_eq!(scan_prefix("  - x").block, Block::Bullet);
        assert_eq!(scan_prefix("  - x").indent, 2, "缩进要单独记，标记插在它后面");
        assert_eq!(scan_prefix("普通一行").block, Block::None);
    }

    #[test]
    fn emph_bits_see_through_nesting() {
        assert_eq!(emph_bits_at("**x**", 3), (true, false, false, false));
        assert_eq!(emph_bits_at("*x*", 2), (false, true, false, false));
        assert_eq!(emph_bits_at("~~x~~", 3), (false, false, true, false));
        assert_eq!(emph_bits_at("`x`", 2), (false, false, false, true));
        assert_eq!(emph_bits_at("**~~x~~**", 4), (true, false, true, false));
        assert_eq!(emph_bits_at("普通", 1), (false, false, false, false));
        // 光标在标记外面（内容之前/之后）不算在里面
        assert_eq!(emph_bits_at("**x**", 0), (false, false, false, false));
        assert_eq!(emph_bits_at("**x**", 5), (false, false, false, false));
    }

    #[test]
    fn enclosing_mark_cuts_only_one_layer() {
        let (l, r) = enclosing_mark("**x**", 3, "**").unwrap();
        assert_eq!(&"**x**"[l], "**");
        assert_eq!(&"**x**"[r], "**");
        // 三层：点 B 只降一层
        let src = "***x***";
        let (l, r) = enclosing_mark(src, 4, "**").unwrap();
        assert_eq!(&src[l.clone()], "**");
        assert_eq!(&src[r.clone()], "**");
        let cut = format!("{}{}{}", &src[..l.start], &src[l.end..r.start], &src[r.end..]);
        assert_eq!(cut, "*x*", "点 B 只该降一层");
        assert!(enclosing_mark("普通", 1, "**").is_none());
        assert!(enclosing_mark("**x**", 0, "**").is_none(), "光标在标记前不该拆");
    }
}
