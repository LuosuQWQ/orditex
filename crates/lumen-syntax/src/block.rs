//! 块级解析：把行序列切成块（标题／段落／列表／引用／代码块／表格／分隔线／脚注）。
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Blank,
    Heading(u8),
    Paragraph,
    ListItem { indent: usize, ordered: Option<u32>, task: Option<bool> },
    Quote,
    CodeFence { lang: String, closed: bool },
    Table,
    Hr,
    Footnote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// 行号区间（0 起，左闭右开）
    pub lines: Range<usize>,
}

pub fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}

/// 每行是否处于代码围栏内（含围栏行本身）
pub fn fence_mask(lines: &[&str]) -> Vec<bool> {
    let mut out = Vec::with_capacity(lines.len());
    let mut inside = false;
    for l in lines {
        if is_fence(l) {
            out.push(true);
            inside = !inside;
        } else {
            out.push(inside);
        }
    }
    out
}

/// 围栏语言标签（```rust → "rust"）
pub fn fence_lang(line: &str) -> String {
    line.trim_start().trim_start_matches("```").trim().to_string()
}

fn heading_level(line: &str) -> Option<u8> {
    let t = line.trim_start();
    let n = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&n) && t.chars().nth(n) == Some(' ') {
        Some(n as u8)
    } else {
        None
    }
}

fn list_item(line: &str) -> Option<(usize, Option<u32>, Option<bool>)> {
    let indent = line.len() - line.trim_start().len();
    let t = line.trim_start();
    let b = t.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        // 用字节判断任务列表，避免在 UTF-8 中间切片
        let task = if b.len() >= 6 && b[2] == b'[' && b[4] == b']' && b[5] == b' ' {
            match b[3] {
                b' ' => Some(false),
                b'x' | b'X' => Some(true),
                _ => None,
            }
        } else {
            None
        };
        return Some((indent, None, task));
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && b.get(digits) == Some(&b'.') && b.get(digits + 1) == Some(&b' ') {
        let n = t[..digits].parse().ok();
        return Some((indent, n, None));
    }
    None
}

fn is_hr_line(line: &str) -> bool {
    let t: Vec<char> = line.chars().filter(|c| *c != ' ').collect();
    t.len() >= 3 && (t.iter().all(|c| *c == '-') || t.iter().all(|c| *c == '*') || t.iter().all(|c| *c == '_'))
}

fn is_quote(line: &str) -> bool {
    line.trim_start().starts_with('>')
}

fn is_footnote(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("[^") && t.contains("]:")
}

/// 表格行：以 `|` 开头或含未转义的 `|`
/// GFM 表格行：**必须以 `|` 开头**，且至少有 2 个未转义竖线。
///
/// 只看「有没有未转义 `|`」会把正文里的 `a | b`、`x || y`、SQL/JS 片段全判成表格
/// （B-05 实测：整段落进 Table 分支，块渲染与导出全走错）。
pub fn looks_like_table(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || !t.starts_with('|') {
        return false;
    }
    let mut escaped = false;
    let mut pipes = 0usize;
    for c in t.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == '|' {
            pipes += 1;
        }
    }
    pipes >= 2
}

pub fn parse(lines: &[&str]) -> Vec<Block> {
    let fences = fence_mask(lines);
    let mut out: Vec<Block> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];

        // 代码块：整段吞掉
        if is_fence(line) {
            let start = i;
            let lang = fence_lang(line);
            i += 1;
            let mut closed = false;
            while i < lines.len() {
                if is_fence(lines[i]) {
                    closed = true;
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Block { kind: BlockKind::CodeFence { lang, closed }, lines: start..i });
            continue;
        }

        if line.trim().is_empty() {
            out.push(Block { kind: BlockKind::Blank, lines: i..i + 1 });
            i += 1;
            continue;
        }

        if let Some(lv) = heading_level(line) {
            out.push(Block { kind: BlockKind::Heading(lv), lines: i..i + 1 });
            i += 1;
            continue;
        }

        if is_hr_line(line) {
            out.push(Block { kind: BlockKind::Hr, lines: i..i + 1 });
            i += 1;
            continue;
        }

        if is_footnote(line) {
            out.push(Block { kind: BlockKind::Footnote, lines: i..i + 1 });
            i += 1;
            continue;
        }

        if let Some((indent, ordered, task)) = list_item(line) {
            let start = i;
            i += 1;
            // 连续的列表行（含更深缩进）算同一块
            while i < lines.len() {
                if list_item(lines[i]).is_some() || (lines[i].starts_with("  ") && !lines[i].trim().is_empty()) {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Block { kind: BlockKind::ListItem { indent, ordered, task }, lines: start..i });
            continue;
        }

        if is_quote(line) {
            let start = i;
            while i < lines.len() && is_quote(lines[i]) {
                i += 1;
            }
            out.push(Block { kind: BlockKind::Quote, lines: start..i });
            continue;
        }

        if looks_like_table(line) {
            let start = i;
            while i < lines.len() && looks_like_table(lines[i]) && !lines[i].trim().is_empty() {
                i += 1;
            }
            out.push(Block { kind: BlockKind::Table, lines: start..i });
            continue;
        }

        // 普通段落：吃到空行或特殊块
        let start = i;
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty()
                || is_fence(l)
                || heading_level(l).is_some()
                || is_hr_line(l)
                || is_quote(l)
                || is_footnote(l)
                || list_item(l).is_some()
            {
                break;
            }
            i += 1;
        }
        if i == start {
            i += 1;
        }
        out.push(Block { kind: BlockKind::Paragraph, lines: start..i });
    }

    let _ = fences;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<BlockKind> {
        let lines: Vec<&str> = src.split('\n').collect();
        parse(&lines).into_iter().map(|b| b.kind).collect()
    }

    #[test]
    fn heading_and_paragraph() {
        let k = kinds("# 标题\n正文一行\n\n第二段");
        assert_eq!(k[0], BlockKind::Heading(1));
        assert_eq!(k[1], BlockKind::Paragraph);
        assert_eq!(k[2], BlockKind::Blank);
        assert_eq!(k[3], BlockKind::Paragraph);
    }

    #[test]
    fn nested_list_indent_is_preserved() {
        let src = "- 一级\n  - 二级\n    - 三级\n- 回到一级";
        let lines: Vec<&str> = src.split('\n').collect();
        let blocks = parse(&lines);
        assert_eq!(blocks.len(), 1, "连续列表应算一块");
        let BlockKind::ListItem { indent, .. } = blocks[0].kind else {
            panic!("应是列表块");
        };
        assert_eq!(indent, 0);
        assert_eq!(blocks[0].lines, 0..4);
    }

    #[test]
    fn task_list_is_recognized() {
        let k = kinds("- [x] 已完成\n- [ ] 未完成");
        let BlockKind::ListItem { task, .. } = k[0] else { panic!() };
        assert_eq!(task, Some(true));
    }

    #[test]
    fn ordered_list() {
        let k = kinds("1. 第一\n2. 第二");
        let BlockKind::ListItem { ordered, .. } = k[0] else { panic!() };
        assert_eq!(ordered, Some(1));
    }

    #[test]
    fn table_with_escaped_pipe() {
        let src = "| a | b \\| c |\n|---|---|\n| 1 | 2 |";
        let k = kinds(src);
        assert_eq!(k[0], BlockKind::Table);
        assert_eq!(k.len(), 1, "三行应合并为一个表格块");
    }

    #[test]
    fn fence_closed_and_unclosed() {
        let k = kinds("```rust\nfn main() {}\n```");
        assert_eq!(k[0], BlockKind::CodeFence { lang: "rust".into(), closed: true });

        let k2 = kinds("```\n未闭合内容");
        assert_eq!(k2[0], BlockKind::CodeFence { lang: "".into(), closed: false });
    }

    #[test]
    fn footnote_block() {
        let k = kinds("正文[^1]\n\n[^1]: 这是脚注内容");
        assert!(k.iter().any(|b| *b == BlockKind::Footnote));
    }

    #[test]
    fn hr_and_quote() {
        assert_eq!(kinds("---")[0], BlockKind::Hr);
        assert_eq!(kinds("> 引用一\n> 引用二")[0], BlockKind::Quote);
    }

    #[test]
    fn fence_mask_marks_inside_lines() {
        let lines = vec!["a", "```", "code", "```", "b"];
        assert_eq!(fence_mask(&lines), vec![false, true, true, true, false]);
    }
}

