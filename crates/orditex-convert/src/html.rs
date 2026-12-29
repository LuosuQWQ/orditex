//! md → html（内联/内嵌 CSS，语义标签）。

use crate::images::{self, ImageExport, ImageIssue};
use crate::md::{self, Align, Block, Inline, Table};

const CSS: &str = r#"
:root{color-scheme:light}
body{font-family:-apple-system,"Segoe UI","Microsoft YaHei",sans-serif;max-width:820px;margin:2rem auto;padding:0 1.2rem;line-height:1.75;color:#222;background:#fff}
h1,h2,h3,h4,h5,h6{line-height:1.3;margin:1.6em 0 .6em;font-weight:650}
h1{font-size:2em;border-bottom:1px solid #e5e5e5;padding-bottom:.3em}
h2{font-size:1.55em}h3{font-size:1.3em}h4{font-size:1.12em}h5,h6{font-size:1em}
p{margin:.8em 0}
strong{font-weight:700}em{font-style:italic}
code{font-family:Consolas,"SFMono-Regular",monospace;font-size:.9em;background:#f2f3f5;padding:.15em .35em;border-radius:4px}
pre{background:#f6f8fa;border:1px solid #eaecef;border-radius:6px;padding:1rem;overflow:auto;line-height:1.5}
pre code{background:none;padding:0;font-size:.9em}
blockquote{margin:1em 0;padding:0 1em;border-left:4px solid #d0d7de;color:#57606a}
ul,ol{padding-left:1.8em;margin:.6em 0}
li{margin:.25em 0}
table{border-collapse:collapse;width:100%;margin:1em 0;font-size:.95em}
th,td{border:1px solid #d0d7de;padding:.45em .7em;vertical-align:top}
th{background:#f6f8fa;font-weight:650}
hr{border:0;border-top:1px solid #d8dee4;margin:2em 0}
a{color:#0969da;text-decoration:none}a:hover{text-decoration:underline}
img{max-width:100%}
"#;

pub fn md_to_html(md: &str) -> String {
    md_to_html_with_images(md, None)
}

/// F-14：带图片上下文的 md → html。
///
/// - `images == None`：与旧行为逐字节一致，所有图片都只是原样的 `<img src alt>` 引用；
/// - `images == Some(ctx)`：独占一行的图片内嵌为 Base64 data URI（HTML 自包含，不依赖旁路
///   目录、也不往磁盘写任何额外文件），宽度取覆盖值或自然像素宽并夹到列宽上限，
///   写成 `style="width:NNNpx;max-width:100%"`；缺失 / 损坏 / 超大 / 远程图片降级为
///   alt 文本 + `[图: src]` + 中文原因，不产生坏 `<img>`。段落里的行内图片不内嵌。
pub fn md_to_html_with_images(md: &str, images: Option<&ImageExport>) -> String {
    let blocks = md::parse(md);
    let body = render_blocks(&blocks, images);
    let title = first_text(&blocks).unwrap_or_else(|| "orditex 文档".to_string());
    format!(
        "<!DOCTYPE html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
         <title>{}</title>\n<style>{CSS}</style>\n</head>\n<body>\n{body}</body>\n</html>\n",
        escape(&title)
    )
}

pub fn md_to_html_fragment(md: &str) -> String {
    render_blocks(&md::parse(md), None)
}

fn first_text(blocks: &[Block]) -> Option<String> {
    for b in blocks {
        match b {
            Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
                let t = md::plain_text(inlines);
                if !t.trim().is_empty() {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    None
}

fn render_blocks(blocks: &[Block], images: Option<&ImageExport>) -> String {
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Heading { level, inlines } => {
                out.push_str(&format!(
                    "<h{l}>{}</h{l}>\n",
                    render_inlines(inlines),
                    l = (*level).clamp(1, 6)
                ));
            }
            Block::Paragraph(inlines) => {
                if let Some(ctx) = images {
                    if let Some((alt, src)) = block_image(inlines) {
                        out.push_str(&render_block_image(alt, src, ctx));
                        continue;
                    }
                }
                out.push_str(&format!("<p>{}</p>\n", render_inlines(inlines)));
            }
            Block::Quote(inner) => {
                out.push_str("<blockquote>\n");
                out.push_str(&render_blocks(inner, images));
                out.push_str("</blockquote>\n");
            }
            Block::List { ordered, start, items } => {
                out.push_str(&render_list(*ordered, *start, items));
            }
            Block::CodeBlock { lang, lines } => {
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"language-{}\"", escape_attr(lang))
                };
                out.push_str(&format!("<pre><code{class}>{}</code></pre>\n", escape(&lines.join("\n"))));
            }
            Block::Table(t) => out.push_str(&render_table(t)),
            Block::ThematicBreak => out.push_str("<hr>\n"),
        }
    }
    out
}

/// 整段只有一张图片（独占一行的 `![alt](src)`，允许两侧空白）才当块级图片。
fn block_image(inlines: &[Inline]) -> Option<(&str, &str)> {
    let mut found = None;
    for i in inlines {
        match i {
            Inline::Image { alt, src } if found.is_none() => found = Some((alt.as_str(), src.as_str())),
            Inline::Text(t) if t.trim().is_empty() => {}
            _ => return None,
        }
    }
    found
}

/// F-14：块级图片 → 内嵌 data URI 的 `<img>`。宽度取覆盖值或自然宽，夹到列宽上限。
/// HTML 里放的是原始文件字节的 Base64（自包含），不修改 md、不写旁路文件。
fn render_block_image(alt: &str, raw_src: &str, ctx: &ImageExport) -> String {
    let (path, title) = images::split_image_dest(raw_src);
    match images::load_image(&ctx.base_dir, &path) {
        Ok(loaded) => {
            let (width_px, _height_px) = ctx.display_size(&path, raw_src, loaded.pixel_w, loaded.pixel_h);
            let title_attr = match title.as_deref() {
                Some(t) => format!(" title=\"{}\"", escape_attr(t)),
                None => String::new(),
            };
            format!(
                "<p class=\"orditex-image\"><img src=\"data:{};base64,{}\" alt=\"{}\"{} style=\"width:{}px;max-width:100%\"></p>\n",
                loaded.format.mime(),
                images::base64_encode(&loaded.bytes),
                escape_attr(alt),
                title_attr,
                images::format_px(width_px),
            )
        }
        Err(issue) => { let label = ctx.source_label(&path); render_missing_image(alt, &label, issue) },
    }
}

/// 缺图 / 坏图 / 远程 / 超大的降级：保留 alt 与 `[图: src]`，并写明未导出的原因。
fn render_missing_image(alt: &str, src: &str, issue: ImageIssue) -> String {
    let placeholder = format!("[图: {src}]");
    let text = if alt.trim().is_empty() {
        format!("{placeholder}（未导出：{}）", issue.reason())
    } else {
        format!("{alt}（{placeholder} 未导出：{}）", issue.reason())
    };
    format!("<p class=\"orditex-image-missing\">{}</p>\n", escape(&text))
}

fn render_list(ordered: bool, start: u64, items: &[md::ListItem]) -> String {
    let tag = if ordered { "ol" } else { "ul" };
    let mut out = String::new();
    if ordered && start != 1 {
        out.push_str(&format!("<ol start=\"{start}\">\n"));
    } else {
        out.push_str(&format!("<{tag}>\n"));
    }
    let mut level = 0usize;
    for item in items {
        while level < item.level {
            out.push_str(&format!("<{tag}>\n"));
            level += 1;
        }
        while level > item.level {
            out.push_str(&format!("</{tag}>\n</li>\n"));
            level -= 1;
        }
        out.push_str(&format!("<li>{}</li>\n", render_inlines(&item.inlines)));
    }
    while level > 0 {
        out.push_str(&format!("</{tag}>\n</li>\n"));
        level -= 1;
    }
    out.push_str(&format!("</{tag}>\n"));
    out
}

fn render_table(t: &Table) -> String {
    let mut out = String::from("<table>\n<thead>\n<tr>");
    for (i, cell) in t.header.iter().enumerate() {
        out.push_str(&format!(
            "<th{}>{}</th>",
            align_attr(t.align.get(i).copied().unwrap_or(Align::None)),
            render_inlines(cell)
        ));
    }
    out.push_str("</tr>\n</thead>\n<tbody>\n");
    for row in &t.rows {
        out.push_str("<tr>");
        for (i, cell) in row.iter().enumerate() {
            out.push_str(&format!(
                "<td{}>{}</td>",
                align_attr(t.align.get(i).copied().unwrap_or(Align::None)),
                render_inlines(cell)
            ));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n");
    out
}

fn align_attr(a: Align) -> &'static str {
    match a {
        Align::None => "",
        Align::Left => " style=\"text-align:left\"",
        Align::Center => " style=\"text-align:center\"",
        Align::Right => " style=\"text-align:right\"",
    }
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(&escape(t)),
            Inline::Strong(v) => out.push_str(&format!("<strong>{}</strong>", render_inlines(v))),
            Inline::Em(v) => out.push_str(&format!("<em>{}</em>", render_inlines(v))),
            Inline::Strike(v) => out.push_str(&format!("<s>{}</s>", render_inlines(v))),
            Inline::Code(c) => out.push_str(&format!("<code>{}</code>", escape(c))),
            Inline::Link { text, url } => out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                escape_attr(url),
                render_inlines(text)
            )),
            Inline::Image { alt, src } => out.push_str(&format!(
                "<img src=\"{}\" alt=\"{}\">",
                escape_attr(src),
                escape_attr(alt)
            )),
            Inline::Break => out.push_str("<br>\n"),
        }
    }
    out
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}
