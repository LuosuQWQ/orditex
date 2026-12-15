//! md → plain：可 grep 的降级输出。
//!
//! 对应 docs/06 转换矩阵 plain 列：标题无前缀、列表 `•`/`1.`、引用 `> `、
//! 表格制表符、链接 `t (u)`、图片 `[图: p]`。

use crate::images;
use crate::md::{self, Block, Inline};

pub fn md_to_plain(md: &str) -> String {
    let blocks = md::parse(md);
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        render_block(b, &mut out, 0);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn render_block(b: &Block, out: &mut String, indent: usize) {
    match b {
        Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
            out.push_str(&" ".repeat(indent));
            out.push_str(&render_inlines(inlines));
            out.push('\n');
        }
        Block::Quote(inner) => {
            let mut body = String::new();
            for (i, b) in inner.iter().enumerate() {
                if i > 0 {
                    body.push('\n');
                }
                render_block(b, &mut body, 0);
            }
            for line in body.trim_end_matches('\n').split('\n') {
                if line.is_empty() {
                    out.push_str(">\n");
                } else {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        Block::List { ordered, start, items } => {
            let mut counters = vec![*start; 9];
            for item in items {
                let level = item.level.min(8);
                out.push_str(&"  ".repeat(level));
                if *ordered {
                    out.push_str(&format!("{}. ", counters[level]));
                    counters[level] += 1;
                    for c in counters.iter_mut().skip(level + 1) {
                        *c = 1;
                    }
                } else {
                    out.push_str("• ");
                }
                out.push_str(&render_inlines(&item.inlines));
                out.push('\n');
            }
        }
        Block::CodeBlock { lines, .. } => {
            for line in lines {
                out.push_str(line);
                out.push('\n');
            }
        }
        Block::Table(t) => {
            for row in std::iter::once(&t.header).chain(t.rows.iter()) {
                let cells: Vec<String> = row.iter().map(|c| render_inlines(c)).collect();
                out.push_str(&cells.join("\t"));
                out.push('\n');
            }
        }
        Block::ThematicBreak => out.push_str("---\n"),
    }
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(t),
            Inline::Strong(v) | Inline::Em(v) | Inline::Strike(v) => out.push_str(&render_inlines(v)),
            Inline::Code(c) => out.push_str(c),
            Inline::Link { text, url } => {
                out.push_str(&render_inlines(text));
                out.push_str(&format!(" ({url})"));
            }
            Inline::Image { src, .. } => {
                // F-14 / docs/41：plain 图片行统一为 `[图: p]`，p 是规范化后的路径
                // （去掉 `<...>` 尖括号包裹与 `"title"`），宽度等版式信息不进纯文本。
                let (path, _) = images::split_image_dest(src);
                out.push_str(&format!("[图: {path}]"));
            }
            Inline::Break => out.push('\n'),
        }
    }
    out
}
