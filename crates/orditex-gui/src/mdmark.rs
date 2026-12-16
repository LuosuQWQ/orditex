//! 光标处的「格式」判定与行首块级标记的识别（UI-32/33/34/35 的唯一口径）。
//!
//! 为什么单独一层：这三件事（**这一行是什么块**、**光标在哪些行内格式里**、
//! **哪一段是包住它的标记**）以前在 `app.rs::prefix_lines`、`ui/toolbar.rs`
//! 各写一份字符串猜测，口径一旦分开就会打架——工具栏说"没有粗体"、点一下又
//! 叠一层 `****`。这里全部改用 syntax 层的 `line_spans`（渲染/光标映射也是它），
//! 于是"画出来的"和"按钮以为的"永远是同一个东西。
use std::ops::Range;

use orditex_syntax::{line_spans, SpanKind};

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
/// 口径与 `orditex_syntax::span::scan_block_prefix` 对齐：`#{1,6}` + 一个空格才是标题、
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
    let mut content: Option<&orditex_syntax::Span> = None;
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


// ============================================================ F-41：编辑器内链接识别与工程内目标解析

/// 一行里识别出的行内 Markdown 链接（`[text](dest)` / 图片 `![alt](dest)`）。
///
/// 只用于 GUI 的 Ctrl+点击命中：`text` 是**链接可见文字**在行内的源码字节区间
/// （不含 `[` `]`；图片是 alt 文本），点到括号、URL 部分都不算命中链接文字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdLink {
    pub text: Range<usize>,
    /// 原始目标：已去掉 `<...>` 外壳与可选 title，保留反斜杠与百分号编码原样。
    pub dest: String,
    /// `![alt](dest)` 图片（编辑器只对普通链接做 Ctrl+点击打开，图片不跳转）。
    pub image: bool,
}

fn link_is_ws(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\n' || c == b'\r'
}

/// 从 `b[open] == '['` 起解析一个行内链接。成功返回 `(raw_dest, close_bracket, end_after_paren)`。
///
/// 口径对齐 `orditex-store::health` 的 F-41 解析：方括号按嵌套深度配对、尊重反斜杠转义与
/// 行内代码 span；目标支持 `<带 空格 的路径>` 与裸目标（成对括号、反斜杠转义），
/// 目标后可选 `"title"` / `'title'` / `(title)`，最后必须是 `)`；不完整就返回 None（宁漏不误报）。
fn parse_inline_link_at(b: &[u8], open: usize) -> Option<(String, usize, usize)> {
    let len = b.len();
    if open >= len || b[open] != b'[' {
        return None;
    }
    let mut depth = 1usize;
    let mut j = open + 1;
    let mut close: Option<usize> = None;
    while j < len {
        let c = b[j];
        if c == b'\\' && j + 1 < len {
            j += 2;
            continue;
        }
        if c == b'`' {
            // 链接文字里的行内代码：跳过整段，里面的 `]` 不参与配对
            let ticks = b[j..].iter().take_while(|x| **x == b'`').count();
            let mut k = j + ticks;
            let mut found: Option<usize> = None;
            while k < len {
                if b[k] == b'`' {
                    let run = b[k..].iter().take_while(|x| **x == b'`').count();
                    if run == ticks {
                        found = Some(k + run);
                        break;
                    }
                    k += run;
                } else {
                    k += 1;
                }
            }
            if let Some(end) = found {
                j = end;
                continue;
            }
            j += ticks;
            continue;
        }
        if c == b'[' {
            depth += 1;
        } else if c == b']' {
            depth -= 1;
            if depth == 0 {
                close = Some(j);
                break;
            }
        }
        j += 1;
    }
    let close = close?;
    if close + 1 >= len || b[close + 1] != b'(' {
        return None;
    }
    let (dest, end) = parse_link_dest_at(b, close + 2)?;
    Some((dest, close, end))
}

fn parse_link_dest_at(b: &[u8], pos: usize) -> Option<(String, usize)> {
    let len = b.len();
    let mut k = pos;
    while k < len && link_is_ws(b[k]) {
        k += 1;
    }
    if k >= len {
        return None;
    }
    let (start, dest_end): (usize, usize);
    if b[k] == b'<' {
        k += 1;
        start = k;
        let mut found: Option<usize> = None;
        while k < len {
            let c = b[k];
            if c == b'\\' && k + 1 < len {
                k += 2;
                continue;
            }
            if c == b'\n' || c == b'\r' || c == b'<' {
                return None;
            }
            if c == b'>' {
                found = Some(k);
                break;
            }
            k += 1;
        }
        dest_end = found?;
        k = dest_end + 1;
    } else {
        start = k;
        let mut paren = 0usize;
        while k < len {
            let c = b[k];
            if c == b'\\' && k + 1 < len && b[k + 1] != b'\n' && b[k + 1] != b'\r' {
                k += 2;
                continue;
            }
            if c == b'(' {
                paren += 1;
                k += 1;
                continue;
            }
            if c == b')' {
                if paren == 0 {
                    break;
                }
                paren -= 1;
                k += 1;
                continue;
            }
            if link_is_ws(c) {
                break;
            }
            if c < 0x20 {
                return None;
            }
            k += 1;
        }
        if paren != 0 {
            return None;
        }
        dest_end = k;
    }
    let raw = String::from_utf8_lossy(&b[start..dest_end]).to_string();
    // 目标之后：可选空白 + 可选 title（"..." / '...' / (...)）+ `)`
    let mut m = dest_end.max(k);
    while m < len && link_is_ws(b[m]) {
        m += 1;
    }
    if m < len && (b[m] == b'"' || b[m] == b'\'' || b[m] == b'(') {
        let close_ch = if b[m] == b'(' { b')' } else { b[m] };
        m += 1;
        let mut closed = false;
        while m < len {
            let c = b[m];
            if c == b'\\' && m + 1 < len {
                m += 2;
                continue;
            }
            if c == close_ch {
                m += 1;
                closed = true;
                break;
            }
            m += 1;
        }
        if !closed {
            return None;
        }
        while m < len && link_is_ws(b[m]) {
            m += 1;
        }
    }
    if m < len && b[m] == b')' {
        Some((raw, m + 1))
    } else {
        None
    }
}

/// 一行里的全部行内链接（从左到右），跳过反斜杠转义与行内代码 span。
///
/// `[![alt](img.png)](target.md)` 外层是普通链接、整个文字区间包含内层图片：
/// 点 alt 文字会命中外层链接（打开 target.md），不会误把图片当跳转目标。
pub fn links_in_line(line: &str) -> Vec<MdLink> {
    let b = line.as_bytes();
    let len = b.len();
    let mut out: Vec<MdLink> = Vec::new();
    let mut i = 0usize;
    while i < len {
        let c = b[i];
        if c == b'\\' {
            if i + 1 < len && b[i + 1].is_ascii_punctuation() {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == b'`' {
            let ticks = b[i..].iter().take_while(|x| **x == b'`').count();
            let mut k = i + ticks;
            let mut found: Option<usize> = None;
            while k < len {
                if b[k] == b'`' {
                    let run = b[k..].iter().take_while(|x| **x == b'`').count();
                    if run == ticks {
                        found = Some(k + run);
                        break;
                    }
                    k += run;
                } else {
                    k += 1;
                }
            }
            i = found.unwrap_or(i + ticks).max(i + 1);
            continue;
        }
        if c == b'[' || (c == b'!' && i + 1 < len && b[i + 1] == b'[') {
            let image = c == b'!';
            let open = if image { i + 1 } else { i };
            if let Some((dest, close, end)) = parse_inline_link_at(b, open) {
                if !dest.trim().is_empty() && close > open + 1 {
                    out.push(MdLink { text: (open + 1)..close, dest, image });
                }
                i = end;
                continue;
            }
        }
        i += line[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
    }
    out
}

/// 整篇文档里，源码字节 `byte` 落在哪个「真正的链接文字」上。
///
/// 跳过 ``` 围栏代码行（与编辑器 `compute_fences` 同一口径：`trim_start().starts_with("```")`
/// 翻转围栏状态，围栏标记行本身也不算）和行内代码 / 转义；图片 alt 不算跳转链接。
/// 返回的 `MdLink.text` 是**行内**字节区间，`dest` 是原始目标。
pub fn link_at(document: &str, byte: usize) -> Option<MdLink> {
    let mut start = 0usize;
    let mut in_fence = false;
    for chunk in document.split_inclusive('\n') {
        let end = start + chunk.len();
        let line = chunk.trim_end_matches('\n').trim_end_matches('\r');
        let is_fence = line.trim_start().starts_with("```");
        if byte >= start && byte < end {
            if is_fence || in_fence {
                return None;
            }
            let local = byte - start;
            if local >= line.len() {
                return None;
            }
            return links_in_line(line)
                .into_iter()
                .find(|l| !l.image && l.text.start <= local && local < l.text.end);
        }
        if is_fence {
            in_fence = !in_fence;
        }
        start = end;
    }
    None
}

fn link_has_uri_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return false;
    }
    let mut i = 1usize;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'+' | b'-' | b'.')) {
        i += 1;
    }
    i < b.len() && b[i] == b':'
}

/// 截掉第一个未被反斜杠转义的 `#`（fragment）或 `?`（query）。
fn link_cut_fragment_query(raw: &str) -> &str {
    let b = raw.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 2;
            continue;
        }
        if b[i] == b'#' || b[i] == b'?' {
            return &raw[..i];
        }
        i += 1;
    }
    raw
}

fn link_hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn link_percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (link_hex_val(b[i + 1]), link_hex_val(b[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// 反斜杠：整体是 Windows 风格路径时当 `/` 分隔符；否则按 Markdown 反斜杠转义还原。
fn link_unescape_target(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut win_style = false;
    for w in chars.windows(2) {
        if w[0] == '\\' {
            let n = w[1];
            if n == '\\' || n == '.' || n == ':' || (!(n.is_ascii_punctuation() || n == ' ')) {
                win_style = true;
                break;
            }
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            if i + 1 < chars.len() {
                let n = chars[i + 1];
                if win_style {
                    out.push('/');
                    i += 1;
                    continue;
                } else if n.is_ascii_punctuation() || n == ' ' {
                    out.push(n);
                } else {
                    out.push('/');
                }
                i += 2;
                continue;
            }
            out.push('/');
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// F-41：把链接的原始目标解析为「工程内规范化的相对路径」（`/` 分隔，无 `.`/`..`）。
///
/// `src_rel` 是来源稿相对工程根的路径（如 `第一卷/第一章.md`），相对目标以它所在目录为基准。
/// 返回 None：空目标、外链 scheme（http/https/mailto/ftp/data/…）、纯 `#锚点`/`?查询`、
/// 绝对路径（`/x`、`C:\x`、`\\server`）、协议相对 `//`、越出工程根、非法编码等——
/// 这些一律不打开（安全忽略）。口径对齐 `orditex-store::health` 的 `resolve_link_target`。
pub fn resolve_project_link(src_rel: &str, raw_dest: &str) -> Option<String> {
    let raw = raw_dest.trim();
    if raw.is_empty() {
        return None;
    }
    let head = link_cut_fragment_query(raw).trim();
    if head.is_empty() {
        return None;
    }
    if link_has_uri_scheme(head) || head.starts_with('/') {
        return None;
    }
    let unescaped = link_unescape_target(head);
    let unescaped = unescaped.trim();
    if unescaped.is_empty() || unescaped.starts_with('/') || unescaped.starts_with('\\') || unescaped.starts_with("//") {
        return None;
    }
    let decoded = link_percent_decode(unescaped)?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let decoded_trim = decoded.trim();
    if decoded_trim.is_empty() || decoded_trim.starts_with('/') || decoded_trim.starts_with('\\') {
        return None;
    }
    if link_has_uri_scheme(decoded_trim) || decoded_trim.starts_with("//") {
        return None;
    }
    let mut stack: Vec<&str> = Vec::new();
    if let Some((dir, _)) = src_rel.rsplit_once('/') {
        for seg in dir.split('/') {
            if !seg.is_empty() {
                stack.push(seg);
            }
        }
    }
    for seg in decoded_trim.split(|c| c == '/' || c == '\\') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return None;
                }
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        return None;
    }
    Some(stack.join("/"))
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
