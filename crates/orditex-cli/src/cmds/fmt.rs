//! 格式组（12 条）：就是「往文本里插 `**`、`# `」，和 GUI 快捷键走同一条代码路径。
//!
//! 作用对象：`--range` 覆盖的行 → `--at` 所在行 → 不给就整篇。
//! 行内容逐行改写（自底向上，保偏移），行尾（CRLF/LF）原样不动。

use orditex_core::{CommandId, TextBuffer};

use crate::args::Args;
use crate::cmds::{doc, require_at, session_for_path};
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bold,
    Italic,
    Strike,
    InlineCode,
    Heading,
    ListBullet,
    ListOrdered,
    Quote,
    CodeBlock,
    Link,
    Table,
    Clear,
}

pub fn run(id: CommandId, args: &Args, kind: Kind) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let text = s.read_for_write(&d)?;
    let mut buf = ctx::Session::buffer(&text);
    let (first, last) = target_lines(&buf, args)?;
    let desc = format!("L{first}-L{last}");

    match kind {
        Kind::Table => {
            let at = require_at(args, &buf)?;
            let rows = args.require_usize("rows")?;
            let cols = args.require_usize("cols")?;
            if rows == 0 || cols == 0 {
                return Err(Fail::general("--rows / --cols 必须 ≥ 1"));
            }
            let block = table_block(rows, cols);
            insert_block(&mut buf, at, &block)?;
        }
        Kind::CodeBlock => {
            if last < first {
                return Err(Fail::out_of_range("空区间"));
            }
            let lang = args.get("lang").unwrap_or("").to_string();
            let start = buf
                .line_to_byte(first)
                .ok_or_else(|| Fail::out_of_range(format!("第 {first} 行不存在")))?;
            let after_last = buf.line_to_byte(last + 1);
            match after_last {
                Some(p) => {
                    buf.replace(p..p, "```\n").map_err(map_err)?;
                }
                None => {
                    let len = buf.len_bytes();
                    buf.replace(len..len, "\n```\n").map_err(map_err)?;
                }
            }
            buf.replace(start..start, &format!("```{lang}\n")).map_err(map_err)?;
        }
        _ => {
            let level = if kind == Kind::Heading {
                let l = args.require_usize("level")?;
                if !(1..=6).contains(&l) {
                    return Err(Fail::general("--level 必须是 1..6"));
                }
                l
            } else {
                1
            };
            let url = if kind == Kind::Link {
                Some(args.require("url")?.to_string())
            } else {
                None
            };
            rewrite_lines(&mut buf, first, last, |idx, line| match kind {
                Kind::Bold => wrap_inline(line, |s| toggle_wrap(s, "**", false)),
                Kind::Italic => wrap_inline(line, |s| toggle_wrap(s, "*", true)),
                Kind::Strike => wrap_inline(line, |s| toggle_wrap(s, "~~", false)),
                Kind::InlineCode => wrap_inline(line, |s| toggle_wrap(s, "`", false)),
                Kind::Heading => {
                    let bare = strip_prefix_marks(line);
                    format!("{} {}", "#".repeat(level), bare.trim_start())
                }
                Kind::ListBullet => {
                    let bare = strip_prefix_marks(line);
                    format!("- {}", bare.trim_start())
                }
                Kind::ListOrdered => {
                    let bare = strip_prefix_marks(line);
                    format!("{}. {}", idx + 1, bare.trim_start())
                }
                Kind::Quote => {
                    let bare = strip_prefix_marks(line);
                    format!("> {}", bare.trim_start())
                }
                Kind::Link => {
                    let u = url.clone().unwrap_or_default();
                    format!("[{}]({})", line.trim(), u)
                }
                Kind::Clear => clear_line(line),
                _ => line.to_string(),
            })?;
        }
    }

    let new_full = buf.as_str().to_string();
    let report = s.apply(&d, &new_full, Some(&desc))?;
    Ok(doc::outcome_from_report(id.spec().id, &report, &d, Some(&desc)))
}

fn map_err(e: orditex_core::OrditexError) -> Fail {
    Fail::out_of_range(e.message)
}

/// 目标行范围（1 起，闭区间）。
fn target_lines(buf: &ctx::SessionBuffer, args: &Args) -> Res<(usize, usize)> {
    if let Some(raw) = args.get("range") {
        let (a, b) = if raw.contains('-') {
            ctx::resolve_range(buf, raw)?
        } else {
            let p = ctx::resolve_anchor(buf, raw)?;
            (p, p)
        };
        let (ls, le) = ctx::expand_lines(buf, a, b, false)?;
        let first = buf.byte_to_line_col(ls).map(|(l, _)| l).unwrap_or(1);
        let last = buf.byte_to_line_col(le.saturating_sub(1).max(ls)).map(|(l, _)| l).unwrap_or(first);
        return Ok((first.max(1), last.max(first)));
    }
    if let Some(raw) = args.get("at") {
        let p = ctx::resolve_anchor(buf, raw)?;
        let line = buf.byte_to_line_col(p).map(|(l, _)| l).unwrap_or(1);
        return Ok((line, line));
    }
    Ok((1, buf.line_count().max(1)))
}

/// 逐行改写（自底向上，行尾原样）。
fn rewrite_lines(
    buf: &mut ctx::SessionBuffer,
    first: usize,
    last: usize,
    f: impl Fn(usize, &str) -> String,
) -> Res<()> {
    if last < first {
        return Ok(());
    }
    let total = buf.line_count().max(1);
    let last = last.min(total);
    for line in (first..=last).rev() {
        let Some(start) = buf.line_to_byte(line) else { continue };
        let content = buf.line(line).to_string();
        let idx = line - first;
        let new = f(idx, &content);
        if new != content {
            buf.replace(start..start + content.len(), &new).map_err(map_err)?;
        }
    }
    Ok(())
}

fn insert_block(buf: &mut ctx::SessionBuffer, at: usize, block: &str) -> Res<()> {
    let mut text = String::new();
    if at > 0 {
        let prev = buf.slice(at - 1..at);
        if !prev.starts_with('\n') {
            text.push('\n');
        }
    }
    text.push_str(block);
    let len = buf.len_bytes();
    buf.replace(at..at.min(len), &text).map_err(map_err)?;
    Ok(())
}

fn table_block(rows: usize, cols: usize) -> String {
    let mut s = String::new();
    let head: Vec<String> = (1..=cols).map(|i| format!(" 列{i} ")).collect();
    s.push('|');
    for h in &head {
        s.push_str(h);
        s.push('|');
    }
    s.push('\n');
    s.push('|');
    for _ in 0..cols {
        s.push_str(" --- |");
    }
    s.push('\n');
    for _ in 1..rows {
        s.push('|');
        for _ in 0..cols {
            s.push_str("   |");
        }
        s.push('\n');
    }
    s
}

/// 行内标记开关：已包着就脱掉，否则包上。
fn toggle_wrap(s: &str, mark: &str, single_only: bool) -> String {
    if s.is_empty() {
        return format!("{mark}{mark}");
    }
    let starts = s.starts_with(mark);
    let ends = s.ends_with(mark);
    let double = s.starts_with(&format!("{mark}{mark}"));
    let ok = if single_only {
        starts && ends && !double && s.len() >= 2 * mark.len()
    } else {
        starts && ends && s.len() >= 2 * mark.len()
    };
    if ok {
        s[mark.len()..s.len() - mark.len()].to_string()
    } else {
        format!("{mark}{s}{mark}")
    }
}

/// 去掉行首的标题 / 引用 / 列表标记（保留缩进）。
fn strip_prefix_marks(s: &str) -> String {
    let trimmed = s.trim_start();
    let indent = &s[..s.len() - trimmed.len()];
    let mut t = trimmed.to_string();
    loop {
        let cur = t.trim_start().to_string();
        if let Some(rest) = cur.strip_prefix("> ") {
            t = rest.to_string();
            continue;
        }
        if cur.starts_with("- ") || cur.starts_with("* ") || cur.starts_with("+ ") {
            t = cur[2..].to_string();
            continue;
        }
        let hashes = cur.chars().take_while(|c| *c == '#').count();
        if hashes > 0 && cur[hashes..].starts_with(' ') {
            t = cur[hashes + 1..].to_string();
            continue;
        }
        if let Some(dot) = cur.find(". ") {
            if dot > 0 && dot <= 3 && cur[..dot].chars().all(|c| c.is_ascii_digit()) {
                t = cur[dot + 2..].to_string();
                continue;
            }
        }
        break;
    }
    format!("{indent}{t}")
}

fn clear_line(s: &str) -> String {
    let stripped = strip_prefix_marks(s);
    strip_inline_marks(&stripped)
}

fn strip_inline_marks(s: &str) -> String {
    unwrap_links(s).replace("**", "").replace("~~", "").replace('`', "")
}

/// 行首标记（`# ` / `> ` / `- ` / `1. `）的长度；没有返回 0。
fn prefix_mark_len(s: &str) -> usize {
    if s.starts_with("> ") {
        return 2;
    }
    if s.starts_with("- ") || s.starts_with("* ") || s.starts_with("+ ") {
        return 2;
    }
    let hashes = s.chars().take_while(|c| *c == '#').count();
    if hashes > 0 && s[hashes..].starts_with(' ') {
        return hashes + 1;
    }
    if let Some(dot) = s.find(". ") {
        if dot > 0 && dot <= 3 && s[..dot].chars().all(|c| c.is_ascii_digit()) {
            return dot + 2;
        }
    }
    0
}

/// 行内标记只包正文：`## 标题` + bold → `## **标题**`（标记与缩进保留）。
fn wrap_inline(line: &str, f: impl Fn(&str) -> String) -> String {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let n = prefix_mark_len(trimmed);
    let (prefix, rest) = trimmed.split_at(n);
    format!("{indent}{prefix}{}", f(rest))
}

/// `[文字](url)` → `文字`（清除格式时用）。
fn unwrap_links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        let Some(open) = rest.find('[') else { break };
        let Some(close) = rest[open..].find("](") else { break };
        let text = &rest[open + 1..open + close];
        let after = open + close + 2;
        let Some(end) = rest[after..].find(')') else { break };
        out.push_str(&rest[..open]);
        out.push_str(text);
        rest = &rest[after + end + 1..];
    }
    out.push_str(rest);
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_toggles() {
        assert_eq!(toggle_wrap("海风", "**", false), "**海风**");
        assert_eq!(toggle_wrap("**海风**", "**", false), "海风");
        assert_eq!(toggle_wrap("**粗**", "*", true), "***粗***");
    }

    #[test]
    fn prefix_strip_and_clear() {
        assert_eq!(strip_prefix_marks("## 标题"), "标题");
        assert_eq!(strip_prefix_marks("- 条目"), "条目");
        assert_eq!(clear_line("> **粗** 与 `码`"), "粗 与 码");
        assert_eq!(clear_line("[句子](https://example.com)"), "句子");
    }

    #[test]
    fn inline_wrap_keeps_prefix() {
        assert_eq!(wrap_inline("## 标题", |s| toggle_wrap(s, "**", false)), "## **标题**");
        assert_eq!(wrap_inline("- 条目", |s| toggle_wrap(s, "~~", false)), "- ~~条目~~");
        assert_eq!(wrap_inline("正文", |s| toggle_wrap(s, "**", false)), "**正文**");
    }

    #[test]
    fn table_has_header_and_rows() {
        let t = table_block(2, 2);
        assert!(t.contains("| 列1 | 列2 |"));
        assert_eq!(t.matches(" --- ").count(), 2);
    }
}