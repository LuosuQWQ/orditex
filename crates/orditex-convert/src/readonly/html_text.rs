//! HTML/XHTML → 纯文本：给 EPUB/MOBI 的章节抽取用。
//!
//! 不引 html5ever：只处理“块级标签换行、行内标签透明、跳过 script/style”，
//! 对 epub 正文足够；未知标签按透明处理，不丢文字。

pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let bytes = html.as_bytes();
    let mut skip_until: Option<String> = None;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i..].find("-->") {
                    i += end + 3;
                } else {
                    break;
                }
                continue;
            }
            if html[i..].starts_with("<![CDATA[") {
                let start = i + 9;
                if let Some(end) = html[start..].find("]]>") {
                    push_text(&html[start..start + end], &mut out);
                    i = start + end + 3;
                } else {
                    break;
                }
                continue;
            }
            let Some(close_rel) = html[i..].find('>') else { break };
            let tag = &html[i + 1..i + close_rel];
            i += close_rel + 1;
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            if let Some(needle) = &skip_until {
                if closing && name == *needle {
                    skip_until = None;
                }
                continue;
            }
            if !closing {
                if name == "script" || name == "style" || name == "head" {
                    skip_until = Some(name.clone());
                    continue;
                }
                if is_block(&name) || name == "br" {
                    out.push('\n');
                } else if name == "td" || name == "th" {
                    out.push(' ');
                }
            } else if is_block(&name) {
                out.push('\n');
            }
            continue;
        }
        if skip_until.is_some() {
            match html[i..].find('<') {
                Some(next) => i += next,
                None => break,
            }
            continue;
        }
        let end = html[i..].find('<').map(|x| i + x).unwrap_or(bytes.len());
        push_text(&html[i..end], &mut out);
        i = end;
    }
    normalize(&out)
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "section"
            | "article"
            | "chapter"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "blockquote"
            | "pre"
            | "hr"
            | "figure"
            | "figcaption"
            | "header"
            | "footer"
            | "nav"
            | "body"
    )
}

fn push_text(raw: &str, out: &mut String) {
    let decoded = decode_entities(raw);
    for c in decoded.chars() {
        if c == '\u{00a0}' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
}

fn normalize(s: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in s.lines() {
        let cleaned = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            if lines.last().is_some_and(|l| !l.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(cleaned);
        }
    }
    while lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut i = 0usize;
    let b = s.as_bytes();
    while i < b.len() {
        if b[i] == b'&' {
            if let Some(semi) = s[i..].find(';').map(|x| i + x) {
                let ent = &s[i + 1..semi];
                let ch = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{00a0}'),
                    "hellip" => Some('…'),
                    "mdash" => Some('—'),
                    "ndash" => Some('–'),
                    "ldquo" => Some('“'),
                    "rdquo" => Some('”'),
                    "lsquo" => Some('‘'),
                    "rsquo" => Some('’'),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                if let Some(c) = ch {
                    out.push(c);
                    i = semi + 1;
                    continue;
                }
            }
        }
        let c = s[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// 从 HTML 中抽第一个 h1–h3 的文本作为章节标题。
pub fn first_heading(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    for tag in ["h1", "h2", "h3"] {
        let open = format!("<{tag}");
        if let Some(start) = lower.find(&open) {
            if let Some(gt) = lower[start..].find('>') {
                let content_start = start + gt + 1;
                let close = format!("</{tag}>");
                if let Some(end) = lower[content_start..].find(&close) {
                    let text = html_to_text(&html[content_start..content_start + end]);
                    if !text.trim().is_empty() {
                        return Some(text.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_and_keeps_paragraphs() {
        let html = "<html><head><title>x</title><style>p{color:red}</style></head><body><h1>标题</h1><p>第一段 &amp; 内容</p><p>第二段<br>换行</p><script>var x=1;</script></body></html>";
        let text = html_to_text(html);
        assert!(text.contains("标题"));
        assert!(text.contains("第一段 & 内容"));
        assert!(text.contains("第二段\n换行"));
        assert!(!text.contains("color:red"));
        assert!(!text.contains("var x"));
    }

    #[test]
    fn first_heading_works() {
        assert_eq!(first_heading("<h2>章节 <em>一</em></h2>").as_deref(), Some("章节 一"));
    }
}
