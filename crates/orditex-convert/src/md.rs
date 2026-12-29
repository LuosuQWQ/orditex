//! Markdown 语义层：解析成 block/inline AST，并给出**规范序列化**。
//!
//! 只覆盖 docs/06 转换矩阵里的“语义”子集：
//! 标题 1–6、段落、粗/斜/删除线、行内代码、有序/无序列表、引用、
//! 代码块、表格、分隔线、链接、图片、硬换行。
//!
//! 规范序列化是往返契约（docs/06 规则 3）的落点：`md → docx → md`
//! 的等价性不依赖原始空白/对齐，而是依赖同一套 canonical 输出。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Em(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    Link { text: Vec<Inline>, url: String },
    Image { alt: String, src: String },
    /// 段内硬换行（docx 里对应 `<w:br/>`）。
    Break,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// 0 起。docx 的 ilvl / md 的 2 空格缩进。
    pub level: usize,
    pub inlines: Vec<Inline>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub align: Vec<Align>,
    pub header: Vec<Vec<Inline>>,
    pub rows: Vec<Vec<Vec<Inline>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading { level: u8, inlines: Vec<Inline> },
    Paragraph(Vec<Inline>),
    CodeBlock { lang: String, lines: Vec<String> },
    Quote(Vec<Block>),
    List { ordered: bool, start: u64, items: Vec<ListItem> },
    Table(Table),
    ThematicBreak,
}

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    /// 未知/无法解析的块原样作为段落保留（默认 true，禁止静默丢内容）。
    pub keep_unknown: bool,
}

pub fn parse(md: &str) -> Vec<Block> {
    let normalized = md.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    parse_blocks(&lines)
}

fn parse_blocks(lines: &[&str]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        let indent = leading_spaces(line);

        // 围栏代码块
        if let Some((fence_char, fence_len, lang)) = fence_open(line) {
            let mut content = Vec::new();
            i += 1;
            while i < lines.len() {
                if is_fence_close(lines[i], fence_char, fence_len) {
                    i += 1;
                    break;
                }
                content.push(lines[i].to_string());
                i += 1;
            }
            out.push(Block::CodeBlock { lang, lines: content });
            continue;
        }

        if let Some((level, text)) = heading(line) {
            out.push(Block::Heading { level, inlines: parse_inlines(text) });
            i += 1;
            continue;
        }

        if is_thematic_break(line) {
            out.push(Block::ThematicBreak);
            i += 1;
            continue;
        }

        if line.trim_start().starts_with('>') {
            let mut inner = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let l = lines[i];
                let t = l.trim_start();
                let rest = &t[1..];
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                inner.push(rest.to_string());
                i += 1;
            }
            let refs: Vec<&str> = inner.iter().map(|s| s.as_str()).collect();
            out.push(Block::Quote(parse_blocks(&refs)));
            continue;
        }

        if let Some((level, marker, text)) = list_marker(line) {
            let ordered = marker != "-" && marker != "*" && marker != "+";
            let start = if ordered {
                text.0
            } else {
                1
            };
            let mut items = Vec::new();
            items.push(ListItem { level, inlines: parse_inlines(text.1) });
            i += 1;
            while i < lines.len() {
                if lines[i].trim().is_empty() {
                    break;
                }
                if let Some((lvl, m, t)) = list_marker(lines[i]) {
                    let o = m != "-" && m != "*" && m != "+";
                    if o != ordered {
                        // 同级但类型切换 → 新列表
                        if lvl == level {
                            break;
                        }
                    }
                    items.push(ListItem { level: lvl, inlines: parse_inlines(t.1) });
                    i += 1;
                    continue;
                }
                // 列表项的续行：接到上一项
                if leading_spaces(lines[i]) > indent {
                    if let Some(last) = items.last_mut() {
                        last.inlines.push(Inline::Break);
                        last.inlines.extend(parse_inlines(lines[i].trim()));
                    }
                    i += 1;
                    continue;
                }
                break;
            }
            out.push(Block::List { ordered, start, items });
            continue;
        }

        if let Some(table) = parse_table_at(lines, i) {
            out.push(Block::Table(table.0));
            i = table.1;
            continue;
        }

        // 普通段落：吃到空行或下一个块起点
        let mut para = String::new();
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                break;
            }
            if !para.is_empty() && starts_block(lines, i) {
                break;
            }
            if !para.is_empty() {
                para.push('\n');
            }
            para.push_str(l.trim_end());
            i += 1;
        }
        out.push(Block::Paragraph(parse_inlines(&para)));
    }
    out
}

fn starts_block(lines: &[&str], i: usize) -> bool {
    let l = lines[i];
    fence_open(l).is_some()
        || heading(l).is_some()
        || is_thematic_break(l)
        || l.trim_start().starts_with('>')
        || list_marker(l).is_some()
        || parse_table_at(lines, i).is_some()
}

fn fence_open(line: &str) -> Option<(char, usize, String)> {
    let t = line.trim_start();
    let mut chars = t.chars();
    let c = chars.next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let info = t[n..].trim();
    if c == '`' && info.contains('`') {
        return None;
    }
    Some((c, n, info.to_string()))
}

fn is_fence_close(line: &str, c: char, n: usize) -> bool {
    let t = line.trim();
    let count = t.chars().take_while(|x| *x == c).count();
    count >= n && t.chars().skip(count).all(|x| x.is_whitespace())
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    let rest = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))?;
    Some((hashes as u8, rest.trim_end().trim_end_matches('#').trim_end()))
}

fn is_thematic_break(line: &str) -> bool {
    let t = line.trim();
    let mut it = t.chars().filter(|c| !c.is_whitespace());
    let Some(first) = it.next() else { return false };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 1;
    for c in it {
        if c != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

/// 返回 (层级, marker, (有序起始号, 文本))
fn list_marker(line: &str) -> Option<(usize, &str, (u64, &str))> {
    let indent = leading_spaces(line);
    let t = line.trim_start();
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(m) {
            return Some((indent / 2, &m[..1], (1, rest.trim_end())));
        }
    }
    // 有序：数字 + . 或 ) + 空白
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let num: u64 = t[..digits].parse().ok()?;
    let rest = &t[digits..];
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    let rest = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))?;
    Some((indent / 2, "1.", (num, rest.trim_end())))
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

fn parse_table_at(lines: &[&str], i: usize) -> Option<(Table, usize)> {
    if i + 1 >= lines.len() {
        return None;
    }
    let header_line = lines[i];
    if !header_line.contains('|') {
        return None;
    }
    let delim_line = lines[i + 1];
    if !delim_line.contains('|') && !delim_line.contains('-') {
        return None;
    }
    let align = parse_delimiter_row(delim_line)?;
    if align.is_empty() {
        return None;
    }
    let mut header = split_row(header_line);
    if header.len() != align.len() {
        if header.len() < align.len() {
            header.resize(align.len(), String::new());
        } else {
            header.truncate(align.len());
        }
    }
    let mut rows = Vec::new();
    let mut j = i + 2;
    while j < lines.len() {
        let l = lines[j];
        if l.trim().is_empty() || !l.contains('|') {
            break;
        }
        let mut cells = split_row(l);
        if cells.len() < align.len() {
            cells.resize(align.len(), String::new());
        } else if cells.len() > align.len() {
            cells.truncate(align.len());
        }
        rows.push(cells.into_iter().map(|c| parse_inlines(&c)).collect());
        j += 1;
    }
    let header = header.into_iter().map(|c| parse_inlines(&c)).collect();
    Some((Table { align, header, rows }, j))
}

fn parse_delimiter_row(line: &str) -> Option<Vec<Align>> {
    let t = line.trim().trim_matches('|').trim();
    if t.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for cell in t.split('|') {
        let c = cell.trim();
        if c.is_empty() {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let core = c.trim_start_matches(':').trim_end_matches(':');
        if core.is_empty() || !core.chars().all(|x| x == '-') {
            return None;
        }
        out.push(match (left, right) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::None,
        });
    }
    Some(out)
}

fn split_row(line: &str) -> Vec<String> {
    let mut t = line.trim();
    if t.starts_with('|') {
        t = &t[1..];
    }
    if t.ends_with('|') && !t.ends_with("\\|") {
        t = &t[..t.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cur.push('|');
                chars.next();
            }
            '|' => {
                cells.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

pub fn parse_inlines(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut buf = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = s[i..].chars().next().unwrap();
        match c {
            '\\' if i + 1 < bytes.len() => {
                let n = s[i + 1..].chars().next().unwrap();
                if n == '\n' {
                    flush(&mut buf, &mut out);
                    out.push(Inline::Break);
                    i += 2;
                } else {
                    buf.push(n);
                    i += 1 + n.len_utf8();
                }
            }
            '`' => {
                let n = s[i..].chars().take_while(|x| *x == '`').count();
                let fence = "`".repeat(n);
                if let Some(end) = find_unescaped(&s[i + n..], &fence) {
                    let content = &s[i + n..i + n + end];
                    flush(&mut buf, &mut out);
                    out.push(Inline::Code(content.replace('\n', " ")));
                    i = i + n + end + n;
                } else {
                    buf.push(c);
                    i += 1;
                }
            }
            '!' if s[i + 1..].starts_with('[') => {
                if let Some((alt, src, consumed)) = parse_link_like(&s[i + 1..]) {
                    flush(&mut buf, &mut out);
                    out.push(Inline::Image { alt, src });
                    i += 1 + consumed;
                } else {
                    buf.push(c);
                    i += 1;
                }
            }
            '[' => {
                if let Some((label, url, consumed)) = parse_link_like(&s[i..]) {
                    flush(&mut buf, &mut out);
                    out.push(Inline::Link { text: parse_inlines(&label), url });
                    i += consumed;
                } else {
                    buf.push(c);
                    i += 1;
                }
            }
            '*' if s[i..].starts_with("***") => {
                if let Some(end) = find_unescaped(&s[i + 3..], "***") {
                    let inner = &s[i + 3..i + 3 + end];
                    if !inner.is_empty() {
                        flush(&mut buf, &mut out);
                        out.push(Inline::Strong(vec![Inline::Em(parse_inlines(inner))]));
                        i = i + 3 + end + 3;
                        continue;
                    }
                }
                buf.push(c);
                i += 1;
            }
            '*' if s[i..].starts_with("**") => {
                if let Some(end) = find_unescaped(&s[i + 2..], "**") {
                    let inner = &s[i + 2..i + 2 + end];
                    if !inner.is_empty() {
                        flush(&mut buf, &mut out);
                        out.push(Inline::Strong(parse_inlines(inner)));
                        i = i + 2 + end + 2;
                        continue;
                    }
                }
                buf.push(c);
                i += 1;
            }
            '*' => {
                if let Some(end) = find_unescaped(&s[i + 1..], "*") {
                    let inner = &s[i + 1..i + 1 + end];
                    if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                        flush(&mut buf, &mut out);
                        out.push(Inline::Em(parse_inlines(inner)));
                        i = i + 1 + end + 1;
                        continue;
                    }
                }
                buf.push(c);
                i += 1;
            }
            '~' if s[i..].starts_with("~~") => {
                if let Some(end) = find_unescaped(&s[i + 2..], "~~") {
                    let inner = &s[i + 2..i + 2 + end];
                    if !inner.is_empty() {
                        flush(&mut buf, &mut out);
                        out.push(Inline::Strike(parse_inlines(inner)));
                        i = i + 2 + end + 2;
                        continue;
                    }
                }
                buf.push(c);
                i += 1;
            }
            '\n' => {
                flush(&mut buf, &mut out);
                out.push(Inline::Break);
                i += 1;
            }
            _ => {
                buf.push(c);
                i += c.len_utf8();
            }
        }
    }
    flush(&mut buf, &mut out);
    out
}

/// 仅改写真实图片节点的目标路径；围栏代码块与行内代码原样保留。
/// 回调收到（圆括号内原始目标, 拆出的路径）；返回 None 保持原文。
pub(crate) fn rewrite_image_destinations<F>(md: &str, mut map: F) -> String
where F: FnMut(&str, &str) -> Option<String> {
    let normalized = md.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut fences: Vec<(usize, char, usize)> = Vec::new();
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut open_code: Option<String> = None;
    for (ln, line) in lines.iter().copied().enumerate() {
        if ln > 0 { out.push('\n'); }
        let (depth, content) = quote_content(line);
        fences.retain(|f| f.0 <= depth);
        if let Some(&(fdepth, fchar, flen)) = fences.last() {
            if fdepth == depth && is_fence_close(content, fchar, flen) { fences.pop(); }
            out.push_str(line);
            continue;
        }
        if let Some((ch, len, _)) = fence_open(content) {
            fences.push((depth, ch, len));
            out.push_str(line);
            continue;
        }
        let lookahead = |needle: &str| -> bool {
            for j in (ln + 1)..lines.len() {
                let l = lines[j];
                if l.trim().is_empty() || starts_block(&lines, j) { break; }
                if find_unescaped(l, needle).is_some() { return true; }
            }
            false
        };
        out.push_str(&rewrite_line_images(line, &mut map, &mut open_code, &lookahead));
    }
    out
}
fn quote_content(line: &str) -> (usize, &str) {
    let b = line.as_bytes();
    let (mut i, mut depth) = (0usize, 0usize);
    loop {
        let mut j = i;
        while j < b.len() && (b[j] == b' ' || b[j] == b'\t') { j += 1; }
        if j < b.len() && b[j] == b'>' {
            i = j + 1;
            if i < b.len() && b[i] == b' ' { i += 1; }
            depth += 1;
        } else { break; }
    }
    (depth, &line[i..])
}

fn rewrite_line_images<F>(line: &str, map: &mut F, open_code: &mut Option<String>, future_close: &dyn Fn(&str) -> bool) -> String
where F: FnMut(&str, &str) -> Option<String> {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    if let Some(fence) = open_code.clone() {
        if let Some(end) = find_unescaped(line, &fence) {
            let through = end + fence.len();
            out.push_str(&line[..through]);
            i = through;
            *open_code = None;
        } else {
            return line.to_string();
        }
    }
    while i < bytes.len() {
        let c = line[i..].chars().next().unwrap();
        if c == '\\' && i + 1 < bytes.len() {
            let n = line[i + 1..].chars().next().unwrap();
            out.push('\\'); out.push(n);
            i += 1 + n.len_utf8();
            continue;
        }
        if c == '`' {
            let n = line[i..].chars().take_while(|x| *x == '`').count();
            let fence = "`".repeat(n);
            if let Some(end) = find_unescaped(&line[i + n..], &fence) {
                let end_abs = i + n + end + n;
                out.push_str(&line[i..end_abs]);
                i = end_abs;
            } else if future_close(&fence) {
                // 软换行也属于同一个段落代码 span：余下本行与后续行到闭合反引号都原样跳过。
                out.push_str(&line[i..]);
                *open_code = Some(fence);
                return out;
            } else {
                out.push(c);
                i += 1;
            }
            continue;
        }
        if c == '!' && line[i + 1..].starts_with('[') {
            if let Some((raw_start, raw_end, consumed)) = image_dest_range(&line[i + 1..]) {
                let abs_start = i + 1 + raw_start;
                let abs_end = i + 1 + raw_end;
                let raw = &line[abs_start..abs_end];
                let (path, _) = crate::images::split_image_dest(raw);
                if let Some(new_path) = map(raw, &path) {
                    out.push_str("![");
                    out.push_str(&line[i + 2..abs_start]);
                    out.push_str(&replace_dest_raw(raw, &new_path));
                    out.push(')');
                    i = abs_end + 1;
                    continue;
                }
                out.push_str(&line[i..i + 1 + consumed]);
                i += 1 + consumed;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `sub` 以 `[` 开头；返回（圆括号内原始目标起、止字节, 整个链接消耗字节）。
fn image_dest_range(sub: &str) -> Option<(usize, usize, usize)> {
    let close = find_matching_bracket(sub, 0)?;
    let rest = &sub[close + 1..];
    if !rest.starts_with('(') { return None; }
    let url_close = find_matching_paren(rest, 0)?;
    Some((close + 2, close + 1 + url_close, close + 1 + url_close + 1))
}
/// 只替换目标中的路径部分，保留首尾空白、title 以及原有尖括号形式。
fn replace_dest_raw(raw: &str, new_path: &str) -> String {
    let lead_len = raw.len() - raw.trim_start().len();
    let s = raw.trim();
    let lead = &raw[..lead_len];
    let trail = &raw[raw.trim_end().len()..];
    if let Some(rest) = s.strip_prefix('<') {
        if let Some(end) = rest.find('>') {
            let tail = &s[1 + end + 1..];
            return format!("{lead}<{new_path}>{tail}{trail}");
        }
    }
    let path_end = s.find(char::is_whitespace).unwrap_or(s.len());
    let tail = &s[path_end..];
    let rendered = if new_path.chars().any(char::is_whitespace) { format!("<{new_path}>") } else { new_path.to_string() };
    format!("{lead}{rendered}{tail}{trail}")
}

fn flush(buf: &mut String, out: &mut Vec<Inline>) {
    if !buf.is_empty() {
        out.push(Inline::Text(std::mem::take(buf)));
    }
}

fn find_unescaped(s: &str, needle: &str) -> Option<usize> {
    let mut from = 0usize;
    while let Some(i) = s[from..].find(needle) {
        let absolute = from + i;
        // 前面是奇数个反斜杠 → 被转义
        let mut backslashes = 0usize;
        let mut j = absolute;
        while j > 0 && s.as_bytes()[j - 1] == b'\\' {
            backslashes += 1;
            j -= 1;
        }
        if backslashes % 2 == 0 {
            return Some(absolute);
        }
        from = absolute + needle.len();
    }
    None
}

/// 输入以 `[` 开头；返回 (label, url, consumed_bytes)。
fn parse_link_like(s: &str) -> Option<(String, String, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let close = find_matching_bracket(s, 0)?;
    let label = &s[1..close];
    let rest = &s[close + 1..];
    if !rest.starts_with('(') {
        return None;
    }
    let url_close = find_matching_paren(rest, 0)?;
    let url = rest[1..url_close].trim().to_string();
    let consumed = close + 1 + url_close + 1;
    Some((label.to_string(), url, consumed))
}

fn find_matching_bracket(s: &str, start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = start;
    let b = s.as_bytes();
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_matching_paren(s: &str, start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let b = s.as_bytes();
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub fn to_markdown(blocks: &[Block]) -> String {
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        render_block(b, &mut out);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn render_block(b: &Block, out: &mut String) {
    match b {
        Block::Heading { level, inlines } => {
            out.push_str(&"#".repeat(*level as usize));
            out.push(' ');
            out.push_str(&render_inlines(inlines, false));
            out.push('\n');
        }
        Block::Paragraph(inlines) => {
            let mut line = render_inlines(inlines, false);
            escape_block_start(&mut line);
            out.push_str(&line);
            out.push('\n');
        }
        Block::CodeBlock { lang, lines } => {
            let mut fence = "```".to_string();
            while lines.iter().any(|l| l.trim_start().starts_with(&fence)) {
                fence.push('`');
            }
            out.push_str(&fence);
            out.push_str(lang);
            out.push('\n');
            for l in lines {
                out.push_str(l);
                out.push('\n');
            }
            out.push_str(&fence);
            out.push('\n');
        }
        Block::Quote(inner) => {
            let body = to_markdown(inner);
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
                let indent = "  ".repeat(level);
                out.push_str(&indent);
                if *ordered {
                    let n = counters[level];
                    out.push_str(&format!("{}. ", n));
                    counters[level] += 1;
                    for c in counters.iter_mut().skip(level + 1) {
                        *c = 1;
                    }
                } else {
                    out.push_str("- ");
                }
                let mut line = render_inlines(&item.inlines, false);
                escape_block_start(&mut line);
                out.push_str(&line);
                out.push('\n');
            }
        }
        Block::Table(t) => {
            out.push_str(&render_row(&t.header));
            out.push('\n');
            let seps: Vec<String> = t
                .align
                .iter()
                .map(|a| match a {
                    Align::None => "---".to_string(),
                    Align::Left => ":---".to_string(),
                    Align::Center => ":---:".to_string(),
                    Align::Right => "---:".to_string(),
                })
                .collect();
            out.push_str(&format!("| {} |\n", seps.join(" | ")));
            for row in &t.rows {
                out.push_str(&render_row(row));
                out.push('\n');
            }
        }
        Block::ThematicBreak => out.push_str("---\n"),
    }
}

fn render_row(cells: &[Vec<Inline>]) -> String {
    let rendered: Vec<String> = cells.iter().map(|c| render_inlines(c, true)).collect();
    format!("| {} |", rendered.join(" | "))
}

fn escape_block_start(line: &mut String) {
    let first = line.chars().next();
    let rest: String = line.chars().skip(1).collect();
    let need = match first {
        Some('#') if rest.starts_with(' ') => true,
        Some('>') if rest.starts_with(' ') => true,
        Some('-') | Some('+') if rest.starts_with(' ') => true,
        Some('*') if rest.starts_with(' ') => true,
        Some(c) if c.is_ascii_digit() => {
            let digits = line.chars().take_while(|x| x.is_ascii_digit()).count();
            let after = line.chars().skip(digits).collect::<String>();
            after.starts_with(". ") || after.starts_with(") ")
        }
        _ => false,
    };
    if need {
        line.insert(0, '\\');
    }
}

pub fn render_inlines(inlines: &[Inline], in_table: bool) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(&escape_inline(t, in_table)),
            Inline::Strong(inner) => {
                out.push_str("**");
                out.push_str(&render_inlines(inner, in_table));
                out.push_str("**");
            }
            Inline::Em(inner) => {
                out.push('*');
                out.push_str(&render_inlines(inner, in_table));
                out.push('*');
            }
            Inline::Strike(inner) => {
                out.push_str("~~");
                out.push_str(&render_inlines(inner, in_table));
                out.push_str("~~");
            }
            Inline::Code(code) => {
                let n = code.chars().take_while(|c| *c == '`').count() + 1;
                let fence = "`".repeat(n.max(1));
                out.push_str(&fence);
                if code.starts_with('`') || code.ends_with('`') || code.starts_with(' ') || code.ends_with(' ') {
                    out.push(' ');
                    out.push_str(code);
                    out.push(' ');
                } else {
                    out.push_str(code);
                }
                out.push_str(&fence);
            }
            Inline::Link { text, url } => {
                out.push('[');
                out.push_str(&render_inlines(text, in_table));
                out.push_str("](");
                out.push_str(url);
                out.push(')');
            }
            Inline::Image { alt, src } => {
                out.push_str("![");
                out.push_str(&escape_inline(alt, in_table));
                out.push_str("](");
                out.push_str(src);
                out.push(')');
            }
            Inline::Break => out.push('\n'),
        }
    }
    out
}

fn escape_inline(s: &str, in_table: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '*' => out.push_str("\\*"),
            '_' => out.push_str("\\_"),
            '`' => out.push_str("\\`"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '~' => out.push_str("\\~"),
            '|' if in_table => out.push_str("\\|"),
            _ => out.push(c),
        }
    }
    out
}

pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(t),
            Inline::Strong(v) | Inline::Em(v) | Inline::Strike(v) => out.push_str(&plain_text(v)),
            Inline::Code(c) => out.push_str(c),
            Inline::Link { text, .. } => out.push_str(&plain_text(text)),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::Break => out.push('\n'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_eight_semantics() {
        let md = "# 标题\n\n**粗** *斜* ~~删~~ `码`\n\n- 项目\n\n> 引用\n\n| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n";
        let blocks = parse(md);
        assert!(matches!(blocks[0], Block::Heading { level: 1, .. }));
        assert_eq!(to_markdown(&blocks), md);
    }

    #[test]
    fn inline_roundtrip() {
        let md = "普通 **粗体** 与 *斜体*、~~删除~~、`行内码` 以及 [链接](https://x/y) 和 ![图](a.png)";
        let blocks = parse(md);
        let out = to_markdown(&blocks);
        assert_eq!(out, format!("{}\n", md));
        assert_eq!(parse(&out), blocks);
    }

    #[test]
    fn table_alignment() {
        let md = "| 左 | 中 | 右 |\n| :--- | :---: | ---: |\n| a | b | c |\n";
        let blocks = parse(md);
        assert_eq!(to_markdown(&blocks), md);
    }
}
