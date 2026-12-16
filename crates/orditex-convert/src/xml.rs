//! 极简 XML DOM —— 只服务 OOXML / EPUB / HTML 抽取，不追求完整 XML 规范。
//!
//! 设计要点（与 docs/05 E3 对齐）：
//! - **保留原始字节偏移**（元素 start/open_end/close_start/end、文本 span），
//!   补丁路径直接在原始字节上替换目标 `<w:t>`，绝不对整棵树做序列化。
//! - 命名空间按前缀解析进 `ns` 字段；匹配时同时看 local + ns，避免把
//!   `a:t`（DrawingML 文本）误当成 `w:t`。
//! - 实体解码（`&amp;` / `&#x...;` / `&#...;`），序列化时再转义。

use std::collections::HashMap;
use std::ops::Range;

use orditex_core::{OrditexError, Result};

pub const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
pub const NS_XML: &str = "http://www.w3.org/XML/1998/namespace";
pub const NS_PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

pub const NS_CONTAINER: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
pub const NS_OPF: &str = "http://www.idpf.org/2007/opf";
pub const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
pub const NS_NCX: &str = "http://www.daisy.org/z3986/2005/ncx/";
pub const NS_EPUB: &str = "http://www.idpf.org/2007/ops";
pub const NS_XHTML: &str = "http://www.w3.org/1999/xhtml";

#[derive(Debug, Clone)]
pub struct Text {
    pub text: String,
    /// 原始字节区间（用于补丁）。
    pub span: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct Attr {
    pub qname: String,
    pub local: String,
    pub ns: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct Element {
    pub qname: String,
    pub local: String,
    pub ns: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
    /// 起始 `<` 的字节偏移。
    pub start: usize,
    /// 起始标签 `>` 之后的偏移。
    pub open_end: usize,
    /// 结束标签 `</` 的偏移；自闭合时等于 open_end。
    pub close_start: usize,
    /// 整个元素结束后的偏移。
    pub end: usize,
    pub self_closing: bool,
}

#[derive(Debug, Clone)]
pub enum Node {
    Element(Element),
    Text(Text),
}

#[derive(Debug, Clone)]
pub struct Document {
    pub root: Element,
}

impl Element {
    pub fn attr(&self, local: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.local == local).map(|a| a.value.as_str())
    }

    pub fn attr_ns(&self, ns: &str, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.local == local && (a.ns == ns || (a.ns.is_empty() && ns.is_empty())))
            .map(|a| a.value.as_str())
    }

    pub fn is(&self, ns: &str, local: &str) -> bool {
        self.local == local && (self.ns == ns || self.ns.is_empty())
    }

    pub fn child(&self, ns: &str, local: &str) -> Option<&Element> {
        self.children.iter().find_map(|n| match n {
            Node::Element(e) if e.is(ns, local) => Some(e),
            _ => None,
        })
    }

    pub fn children_named<'a>(&'a self, ns: &'a str, local: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter_map(move |n| match n {
            Node::Element(e) if e.is(ns, local) => Some(e),
            _ => None,
        })
    }

    pub fn child_elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    /// 所有文本后代按文档顺序拼接。
    pub fn text(&self) -> String {
        let mut s = String::new();
        fn walk(e: &Element, out: &mut String) {
            for n in &e.children {
                match n {
                    Node::Text(t) => out.push_str(&t.text),
                    Node::Element(c) => walk(c, out),
                }
            }
        }
        walk(self, &mut s);
        s
    }

    /// 直接文本（不递归），用于 `<w:t>` 这类叶子。
    pub fn direct_text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                s.push_str(&t.text);
            }
        }
        s
    }

    pub fn descendants<'a>(&'a self, ns: &'a str, local: &'a str) -> Vec<&'a Element> {
        fn walk<'a>(e: &'a Element, ns: &str, local: &str, out: &mut Vec<&'a Element>) {
            for n in &e.children {
                if let Node::Element(c) = n {
                    if c.is(ns, local) {
                        out.push(c);
                    }
                    walk(c, ns, local, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, ns, local, &mut out);
        out
    }
}

pub fn parse(input: &str) -> Result<Document> {
    let mut pos = 0usize;
    // BOM
    if input.starts_with('\u{feff}') {
        pos = '\u{feff}'.len_utf8();
    }
    skip_misc(input, &mut pos)?;
    if !input[pos..].starts_with('<') {
        return Err(OrditexError::general("XML 根元素缺失"));
    }
    let mut stack: Vec<HashMap<String, String>> = Vec::new();
    let root = parse_element(input, &mut pos, &mut stack, 0)?;
    Ok(Document { root })
}

fn skip_misc(input: &str, pos: &mut usize) -> Result<()> {
    loop {
        skip_ws(input, pos);
        let rest = &input[*pos..];
        if rest.starts_with("<?") {
            *pos = find_after(input, *pos, "?>").ok_or_else(|| OrditexError::general("XML 声明未闭合"))?;
        } else if rest.starts_with("<!--") {
            *pos = find_after(input, *pos, "-->").ok_or_else(|| OrditexError::general("XML 注释未闭合"))?;
        } else if rest.starts_with("<!DOCTYPE") || rest.starts_with("<!doctype") {
            *pos = skip_doctype(input, *pos)?;
        } else if rest.starts_with("<![CDATA[") {
            return Ok(());
        } else {
            return Ok(());
        }
    }
}

fn skip_doctype(input: &str, start: usize) -> Result<usize> {
    let bytes = input.as_bytes();
    let mut i = start + 9;
    let mut bracket = 0i32;
    while i < bytes.len() {
        match bytes[i] {
            b'[' => bracket += 1,
            b']' => bracket -= 1,
            b'>' if bracket <= 0 => return Ok(i + 1),
            _ => {}
        }
        i += 1;
    }
    Err(OrditexError::general("DOCTYPE 未闭合"))
}

fn find_after(input: &str, from: usize, needle: &str) -> Option<usize> {
    input[from..].find(needle).map(|i| from + i + needle.len())
}

fn parse_element(
    input: &str,
    pos: &mut usize,
    ns_stack: &mut Vec<HashMap<String, String>>,
    depth: usize,
) -> Result<Element> {
    if depth > 512 {
        return Err(OrditexError::general("XML 嵌套过深 (>512)"));
    }
    let start = *pos;
    expect(input, pos, "<")?;
    let qname = parse_name(input, pos)?;
    let mut raw_attrs: Vec<(String, String)> = Vec::new();
    let self_closing;
    let open_end;
    loop {
        skip_ws(input, pos);
        if input[*pos..].starts_with("/>") {
            *pos += 2;
            self_closing = true;
            open_end = *pos;
            break;
        }
        if input[*pos..].starts_with('>') {
            *pos += 1;
            self_closing = false;
            open_end = *pos;
            break;
        }
        if *pos >= input.len() {
            return Err(OrditexError::general("XML 起始标签未闭合"));
        }
        let aname = parse_name(input, pos)?;
        skip_ws(input, pos);
        expect(input, pos, "=")?;
        skip_ws(input, pos);
        let value = parse_attr_value(input, pos)?;
        raw_attrs.push((aname, value));
    }

    let mut map = ns_stack.last().cloned().unwrap_or_default();
    for (name, value) in &raw_attrs {
        if name == "xmlns" {
            map.insert(String::new(), value.clone());
        } else if let Some(prefix) = name.strip_prefix("xmlns:") {
            map.insert(prefix.to_string(), value.clone());
        }
    }
    ns_stack.push(map.clone());

    let (prefix, local) = split_qname(&qname);
    let ns = resolve_ns(prefix, &map);
    let local = local.to_string();
    let attrs = raw_attrs
        .into_iter()
        .filter(|(n, _)| n != "xmlns" && !n.starts_with("xmlns:"))
        .map(|(n, v)| {
            let (p, l) = split_qname(&n);
            let ns = resolve_ns(p, &map);
            let local = l.to_string();
            Attr { qname: n, local, ns, value: v }
        })
        .collect();

    let mut element = Element {
        qname,
        local,
        ns,
        attrs,
        children: Vec::new(),
        start,
        open_end,
        close_start: open_end,
        end: open_end,
        self_closing,
    };

    if self_closing {
        ns_stack.pop();
        return Ok(element);
    }

    loop {
        if *pos >= input.len() {
            return Err(OrditexError::general(format!("XML 元素 <{}> 未闭合", element.qname)));
        }
        let rest = &input[*pos..];
        if rest.starts_with("</") {
            let close_start = *pos;
            *pos += 2;
            let close_name = parse_name(input, pos)?;
            skip_ws(input, pos);
            expect(input, pos, ">")?;
            if close_name != element.qname {
                return Err(OrditexError::general(format!(
                    "XML 标签不匹配：<{}> vs </{}>",
                    element.qname, close_name
                )));
            }
            element.close_start = close_start;
            element.end = *pos;
            ns_stack.pop();
            return Ok(element);
        }
        if rest.starts_with("<!--") {
            *pos = find_after(input, *pos, "-->").ok_or_else(|| OrditexError::general("XML 注释未闭合"))?;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let text_start = *pos + 9;
            let end = input[text_start..]
                .find("]]>")
                .map(|i| text_start + i)
                .ok_or_else(|| OrditexError::general("CDATA 未闭合"))?;
            let raw = &input[text_start..end];
            element.children.push(Node::Text(Text { text: raw.to_string(), span: text_start..end }));
            *pos = end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            *pos = find_after(input, *pos, "?>").ok_or_else(|| OrditexError::general("处理指令未闭合"))?;
            continue;
        }
        if rest.starts_with("<!") {
            *pos = skip_doctype(input, *pos)?;
            continue;
        }
        if rest.starts_with('<') {
            let child = parse_element(input, pos, ns_stack, depth + 1)?;
            element.children.push(Node::Element(child));
            continue;
        }
        let text_start = *pos;
        let text_end = input[text_start..]
            .find('<')
            .map(|i| text_start + i)
            .unwrap_or(input.len());
        let raw = &input[text_start..text_end];
        let text = unescape(raw);
        if !text.is_empty() {
            element.children.push(Node::Text(Text { text, span: text_start..text_end }));
        }
        *pos = text_end;
    }
}

fn resolve_ns(prefix: &str, map: &HashMap<String, String>) -> String {
    if prefix.is_empty() {
        map.get("").cloned().unwrap_or_default()
    } else if prefix == "xml" {
        NS_XML.to_string()
    } else {
        map.get(prefix).cloned().unwrap_or_default()
    }
}

fn split_qname(q: &str) -> (&str, &str) {
    match q.find(':') {
        Some(i) => (&q[..i], &q[i + 1..]),
        None => ("", q),
    }
}

fn expect(input: &str, pos: &mut usize, s: &str) -> Result<()> {
    if input[*pos..].starts_with(s) {
        *pos += s.len();
        Ok(())
    } else {
        Err(OrditexError::general(format!("XML 解析错误：期望 `{}`（偏移 {}）", s, pos)))
    }
}

fn skip_ws(input: &str, pos: &mut usize) {
    let b = input.as_bytes();
    while *pos < b.len() && matches!(b[*pos], b' ' | b'\t' | b'\r' | b'\n') {
        *pos += 1;
    }
}

fn parse_name(input: &str, pos: &mut usize) -> Result<String> {
    let start = *pos;
    let b = input.as_bytes();
    while *pos < b.len() {
        let c = b[*pos];
        if c.is_ascii_whitespace() || matches!(c, b'/' | b'>' | b'=' | b'<' | b'"' | b'\'') {
            break;
        }
        *pos += 1;
    }
    if *pos == start {
        return Err(OrditexError::general(format!("XML 名称缺失（偏移 {}）", start)));
    }
    Ok(input[start..*pos].to_string())
}

fn parse_attr_value(input: &str, pos: &mut usize) -> Result<String> {
    let quote = input[*pos..]
        .chars()
        .next()
        .filter(|c| *c == '"' || *c == '\'')
        .ok_or_else(|| OrditexError::general("XML 属性值缺少引号"))?;
    *pos += 1;
    let start = *pos;
    let end = input[start..]
        .find(quote)
        .map(|i| start + i)
        .ok_or_else(|| OrditexError::general("XML 属性值未闭合"))?;
    *pos = end + 1;
    Ok(unescape(&input[start..end]))
}

pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = s[i..].find(';').map(|x| i + x) {
                let ent = &s[i + 1..semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{00a0}'),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                        u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                    }
                    _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                if let Some(c) = decoded {
                    out.push(c);
                    i = semi + 1;
                    continue;
                }
            }
        }
        // 非 ASCII 直接按 char 推入
        let c = s[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // **XML 1.0 不允许的控制字符必须去掉**：0x00-0x08 / 0x0B / 0x0C / 0x0E-0x1F。
            // 以前原样写进去，Word 打开时直接报"文件已损坏"、整份拒绝
            // （2026-12-14 真机验 docx 时抓到的：一段文本里混了个 \u{0C}）。
            // 换成 U+FFFD 而不是静默删掉：宁可看见一个替换符，也不要字凭空少一个。
            c if is_xml_invalid(c) => out.push('\u{FFFD}'),
            _ => out.push(c),
        }
    }
    out
}

/// XML 1.0 的非法字符（Word 会因为它们拒绝整个包）。
fn is_xml_invalid(c: char) -> bool {
    matches!(c as u32, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0xFFFE | 0xFFFF)
}

pub fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if is_xml_invalid(c) => out.push('\u{FFFD}'),
            _ => out.push(c),
        }
    }
    out
}

/// 把带命名空间的 XML 片段转成不依赖前缀的“局部名 + 命名空间”匹配。
/// 对没有命名空间声明的片段（例如 XML 片段拼接）按 `w:` 前缀兜底。
pub fn local_of(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

/// 判断 qname 是否属于 WordprocessingML。用于解析已经拆出来的片段。
pub fn is_w(qname: &str) -> bool {
    qname == "w" || qname.starts_with("w:") || !qname.contains(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_and_entities() {
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t xml:space="preserve"> a&amp;b </w:t></w:r></w:p></w:body></w:document>"#;
        let doc = parse(xml).unwrap();
        let body = doc.root.child(NS_W, "body").unwrap();
        let p = body.child(NS_W, "p").unwrap();
        let t = p.descendants(NS_W, "t")[0];
        assert_eq!(t.text(), " a&b ");
        assert_eq!(t.attr("space"), Some("preserve"));
        assert_eq!(&xml[t.start..t.end], xml.get(t.start..t.end).unwrap());
    }

    #[test]
    fn self_closing_spans() {
        let xml = r#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:t/></w:r></w:p>"#;
        let doc = parse(xml).unwrap();
        let t = doc.root.descendants(NS_W, "t")[0];
        assert!(t.self_closing);
        assert_eq!(t.open_end, t.close_start);
        assert_eq!(&xml[t.start..t.open_end], "<w:t/>");
    }

    #[test]
    fn entity_roundtrip() {
        let raw = "中文 <>&\"' 😀";
        assert_eq!(unescape(&escape_text(raw)), raw);
    }
}
