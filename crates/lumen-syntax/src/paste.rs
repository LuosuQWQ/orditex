//! 粘贴清洗（B12）：HTML / 富文本 → Markdown。保留结构，丢弃样式。

pub fn looks_like_html(s: &str) -> bool {
    let t = s.trim_start();
    t.starts_with('<') && t.contains('>')
}

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// 极简 HTML → Markdown：够处理浏览器/Word 复制过来的片段。
pub fn html_to_markdown(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut in_link: Option<String> = None;
    let mut list_depth = 0usize;
    let mut pending_newlines = 0usize;

    while let Some(lt) = rest.find('<') {
        let text = &rest[..lt];
        if !text.is_empty() {
            let t = decode_entities(text);
            if !t.trim().is_empty() {
                for _ in 0..pending_newlines {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                pending_newlines = 0;
                if list_depth > 0 && out.ends_with('\n') {
                    out.push_str("  ".repeat(list_depth - 1).as_str());
                    out.push_str("- ");
                }
                out.push_str(t.trim_matches(|c: char| c == '\n' || c == '\r'));
            }
        }
        let Some(gt) = rest[lt..].find('>') else { break };
        let tag_raw = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];

        let tag = tag_raw.trim_start_matches('/').to_ascii_lowercase();
        let closing = tag_raw.starts_with('/');
        let name = tag.split_whitespace().next().unwrap_or("").to_string();

        // <script> / <style>：连正文一起丢（B-20：只丢标签会把 JS/CSS 源码写进正文）
        if !closing && (name == "script" || name == "style" || name == "noscript") {
            let close = format!("</{name}");
            if let Some(pos) = rest.to_ascii_lowercase().find(&close) {
                let after = &rest[pos..];
                if let Some(gt) = after.find('>') {
                    rest = &after[gt + 1..];
                } else {
                    rest = "";
                }
            } else {
                rest = "";
            }
            continue;
        }

        match name.as_str() {
            "b" | "strong" => out.push_str("**"),
            "i" | "em" => out.push_str("*"),
            "code" | "tt" => out.push('`'),
            "br" => out.push('\n'),
            "p" | "div" => pending_newlines = 2,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if closing {
                    pending_newlines = 2;
                } else {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    let lv = name[1..].parse::<usize>().unwrap_or(1);
                    out.push_str(&"#".repeat(lv));
                    out.push(' ');
                }
            }
            "ul" | "ol" => {
                if closing {
                    list_depth = list_depth.saturating_sub(1);
                    pending_newlines = 1;
                } else {
                    list_depth += 1;
                    pending_newlines = 1;
                }
            }
            "li" => {
                if !closing {
                    pending_newlines = 1;
                }
            }
            "a" => {
                if closing {
                    if let Some(href) = in_link.take() {
                        out.push_str(&format!("]({href})"));
                    }
                } else {
                    let href = extract_attr(tag_raw, "href").unwrap_or_default();
                    out.push('[');
                    in_link = Some(href);
                }
            }
            "img" => {
                let src = extract_attr(tag_raw, "src").unwrap_or_default();
                let alt = extract_attr(tag_raw, "alt").unwrap_or_default();
                out.push_str(&format!("![{alt}]({src})"));
            }
            "table" | "tr" | "td" | "th" | "tbody" | "thead" => {}
            _ => {}
        }
    }

    if !rest.is_empty() {
        out.push_str(&decode_entities(rest));
    }

    // 收敛空行
    let mut lines: Vec<&str> = out.lines().map(|l| l.trim_end()).collect();
    while lines.first().map(|l| l.is_empty()).unwrap_or(false) {
        lines.remove(0);
    }
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let key = format!("{name}=");
    let at = lower.find(&key)?;
    let rest = &tag[at + key.len()..];
    let rest = rest.trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let inner = &rest[1..];
        let end = inner.find(quote)?;
        Some(inner[..end].to_string())
    } else {
        let end = rest.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

/// 入口：像 HTML 就转换，否则原样（只统一换行）
pub fn clean_paste(s: &str) -> String {
    if looks_like_html(s) {
        html_to_markdown(s)
    } else {
        s.replace("\r\n", "\n").replace('\r', "\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_html() {
        assert!(looks_like_html("<p>hi</p>"));
        assert!(!looks_like_html("普通文本 < 不是标签"));
    }

    #[test]
    fn bold_and_italic() {
        let md = clean_paste("<b>粗</b>和<i>斜</i>");
        assert_eq!(md, "**粗**和*斜*");
    }

    #[test]
    fn headings_and_lists() {
        let md = clean_paste("<h2>标题</h2><ul><li>一</li><li>二</li></ul>");
        assert!(md.contains("## 标题"));
        assert!(md.contains("- 一"));
        assert!(md.contains("- 二"));
    }

    #[test]
    fn links_and_images() {
        let md = clean_paste("<a href=\"https://x.y\">文档</a>");
        assert_eq!(md, "[文档](https://x.y)");
        let md2 = clean_paste("<img src=\"a.png\" alt=\"图\">");
        assert_eq!(md2, "![图](a.png)");
    }

    #[test]
    fn strips_styles_and_fonts() {
        let md = clean_paste("<span style=\"color:red;font-family:宋体\">红字</span>");
        assert_eq!(md, "红字", "字体/颜色必须丢弃");
    }

    #[test]
    fn plain_text_passthrough_normalizes_newlines() {
        assert_eq!(clean_paste("a\r\nb"), "a\nb");
    }

    #[test]
    fn entities_decoded() {
        assert_eq!(clean_paste("<b>a &amp; b</b>"), "**a & b**");
    }
}


