//! 一行的语义切分：哪些字符是"修饰性标记"（三档显示时可选隐藏），哪些是内容。
//!
//! 约定：`line_spans` 输出的区间**连续覆盖整行**，无重叠。
//!
//! 行内强调（`*x*` `_x_` `**x**` `__x__` `~~x~~` `***x***`）按 CommonMark 的
//! flanking 规则识别（见 [`emphasis_analysis`]）：只有**成对**的分隔符串才是
//! [`SpanKind::Marker`]，不成对的一律当正文，因此 `2 * 3 * 4`、`snake_case_name`、
//! `\*` 都不会被误藏。分隔符内部的内容标 [`SpanKind::Emphasis`] /
//! [`SpanKind::Strong`] / [`SpanKind::StrongEmphasis`] / [`SpanKind::Strike`]，
//! 供 UI 叠加斜体/加粗/删除线（这些内容永远可见）。
use std::ops::Range;

use crate::emph::EmphLink;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    /// 普通正文
    Text,
    /// 修饰性标记：`#` `**` `*` `` ` `` `>` `|` 等
    Marker,
    /// 列表排头：`- ` `* ` `+ ` `1. ` `1) ` `- [ ] `
    ///
    /// 和 [`SpanKind::Marker`] 分开是「隐藏标记」档需要的（UI-23）：标题的 `# ` 该整段藏掉，
    /// 但列表排头藏了列表结构就没了 —— 隐藏档下它换成 `• `（无序）/ 保留 `1. `（有序）。
    ListMarker,
    /// 行内代码的**内容**（不含反引号）
    Code,
    /// 代码围栏行（``` 开头）
    Fence,
    /// 链接 / 图片的可见文字
    LinkText,
    /// 链接地址部分（含括号）
    LinkUrl,
    /// 转义字符（`\*` 中的反斜杠）
    Escape,
    /// 强调内容：`*x*` / `_x_` 里的 `x`（不含两侧标记）
    Emphasis,
    /// 加粗内容：`**x**` / `__x__` 里的 `x`
    Strong,
    /// 粗体 + 斜体内容：`***x***` 里的 `x`
    StrongEmphasis,
    /// 删除线内容：`~~x~~` 里的 `x`
    Strike,
    /// 粗体 + 删除线：`**~~x~~**` 里两层叠起来的 `x`
    StrongStrike,
    /// 斜体 + 删除线：`*~~x~~*`
    EmphasisStrike,
    /// 粗 + 斜 + 删除线：`***~~x~~***`
    StrongEmphasisStrike,
}

impl SpanKind {
    pub fn is_marker(self) -> bool {
        matches!(self, SpanKind::Marker)
    }

    /// 「隐藏标记」档下这一整段是否**不占宽**。
    ///
    /// **口径唯一来源**：`colmap`（列映射）与 `segments`（渲染片段）两处都必须调这个，
    /// 谁也不许自己再写一份 match —— 两边口径一旦不一致，隐藏档下光标与点击就会偏（B-03）。
    pub fn hidden_when_marks_hidden(self) -> bool {
        matches!(self, SpanKind::Marker | SpanKind::LinkUrl | SpanKind::Escape)
    }

    /// 强调类内容：本身永远可见，只是要换字形
    pub fn is_emphasis_content(self) -> bool {
        matches!(
            self,
            SpanKind::Emphasis
                | SpanKind::Strong
                | SpanKind::StrongEmphasis
                | SpanKind::Strike
                | SpanKind::StrongStrike
                | SpanKind::EmphasisStrike
                | SpanKind::StrongEmphasisStrike
        )
    }

    /// 这一段的强调属性：(粗体, 斜体, 删除线)。
    ///
    /// 嵌套（`**~~x~~**`）时内外两层的属性要**叠起来**，所以属性用三个布尔位表示，
    /// 而不是「最内层那个枚举值」——以前只取最内层，于是粗体里的删除线一出现，粗体就没了。
    pub fn emph_bits(self) -> (bool, bool, bool) {
        match self {
            SpanKind::Emphasis => (false, true, false),
            SpanKind::Strong => (true, false, false),
            SpanKind::StrongEmphasis => (true, true, false),
            SpanKind::Strike => (false, false, true),
            SpanKind::StrongStrike => (true, false, true),
            SpanKind::EmphasisStrike => (false, true, true),
            SpanKind::StrongEmphasisStrike => (true, true, true),
            _ => (false, false, false),
        }
    }
}

/// 三个属性位 → 一个 [`SpanKind`]（合成一档；全假就是正文）
pub(crate) fn kind_from_bits(bold: bool, italic: bool, strike: bool) -> SpanKind {
    match (bold, italic, strike) {
        (true, true, true) => SpanKind::StrongEmphasisStrike,
        (true, true, false) => SpanKind::StrongEmphasis,
        (true, false, true) => SpanKind::StrongStrike,
        (false, true, true) => SpanKind::EmphasisStrike,
        (true, false, false) => SpanKind::Strong,
        (false, true, false) => SpanKind::Emphasis,
        (false, false, true) => SpanKind::Strike,
        (false, false, false) => SpanKind::Text,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub kind: SpanKind,
}

fn push(out: &mut Vec<Span>, start: usize, end: usize, kind: SpanKind) {
    if end > start {
        out.push(Span { range: start..end, kind });
    }
}

/// 块级前缀扫完之后的状态
struct PrefixScan {
    /// 行内部分从哪个字节开始
    inline_from: usize,
    /// ATX 标题**收尾**的 `#` 序列从哪个字节开始（`None` = 没有收尾序列 / 这行不是标题）
    head_close: Option<usize>,
    /// 整行已经处理完（围栏行 / 围栏内部 / 分隔线）
    whole: bool,
}

/// 把一行切成若干 Span。`in_fence` 表示该行位于代码围栏内部。
pub fn line_spans(line: &str, in_fence: bool) -> Vec<Span> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let scan = scan_block_prefix(line, in_fence, &mut out);
    if scan.whole {
        return out;
    }
    // 标题**收尾**的 `#` 序列（`## 二级 ##`）同样是标记：行内只解析到它之前
    let inline_end = scan.head_close.unwrap_or(line.len());
    if inline_end > scan.inline_from {
        inline_spans(&line[..inline_end], scan.inline_from, &mut out);
    }
    if let Some(cs) = scan.head_close {
        push(&mut out, cs, line.len(), SpanKind::Marker);
    }
    out
}

/// 带「跨行强调」链信息的行切分（见 [`crate::emph`]）。
///
/// 与 [`line_spans`] 只差两点：行首可能接着上一行的强调（`link.entry`），
/// 行尾可能挂着一个落单的开标记（`link.exit`）。`link` 为空时与 `line_spans` 完全一致。
pub fn line_spans_link(line: &str, in_fence: bool, link: EmphLink) -> Vec<Span> {
    if link.is_none() {
        return line_spans(line, in_fence);
    }
    if line.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let scan = scan_block_prefix(line, in_fence, &mut out);
    if scan.whole {
        return out;
    }
    let head_end = scan.head_close.unwrap_or(line.len());
    let mut i = scan.inline_from;

    // 1) 行首还在延续的强调：从行内起点到闭标记之前全是强调内容
    if let Some((kind, closer)) = link.entry.clone() {
        match closer {
            Some(r) if r.start >= i && r.start <= head_end && r.end <= head_end => {
                push(&mut out, i, r.start, kind);
                push(&mut out, r.start, r.end, SpanKind::Marker);
                i = r.end;
            }
            _ => {
                // 本行没有闭标记：整行都是那条强调的内容
                push(&mut out, i, head_end, kind);
                if let Some(cs) = scan.head_close {
                    push(&mut out, cs, line.len(), SpanKind::Marker);
                }
                return out;
            }
        }
    }

    // 2) 行内解析 + 行尾那个落单的开标记（已确认被后面的行闭合）
    let exit = match &link.exit {
        Some((r, kind)) if r.start >= i && r.end <= head_end => Some((r.clone(), *kind)),
        _ => None,
    };
    let inline_end = exit.as_ref().map(|(r, _)| r.start).unwrap_or(head_end);
    if inline_end > i {
        inline_spans(&line[..inline_end], i, &mut out);
    }
    if let Some((r, kind)) = exit {
        push(&mut out, r.start, r.end, SpanKind::Marker);
        push(&mut out, r.end, head_end, kind);
    }
    if let Some(cs) = scan.head_close {
        push(&mut out, cs, line.len(), SpanKind::Marker);
    }
    out
}

/// 扫行首的块级标记（缩进 / 围栏 / 标题 / 引用 / 列表 / 分隔线），把前缀片段推进 `out`。
fn scan_block_prefix(line: &str, in_fence: bool, out: &mut Vec<Span>) -> PrefixScan {
    // 代码围栏行：整行都是语法（行本身是标记 + 语言名）
    if line.trim_start().starts_with("```") {
        let lead = line.len() - line.trim_start().len();
        push(out, 0, lead, SpanKind::Text);
        push(out, lead, line.len(), SpanKind::Fence);
        return PrefixScan { inline_from: line.len(), head_close: None, whole: true };
    }

    // 代码块内部：整行原样，不做行内解析
    if in_fence {
        push(out, 0, line.len(), SpanKind::Code);
        return PrefixScan { inline_from: line.len(), head_close: None, whole: true };
    }

    let bytes = line.as_bytes();

    // 1) 行首块级标记
    let indent = bytes.iter().take_while(|b| **b == b' ').count();
    push(out, 0, indent, SpanKind::Text);
    let mut i = indent;

    let mut head_close = None;
    // 标题：#{1,6} + 空格
    let hashes = bytes[i..].iter().take_while(|b| **b == b'#').count();
    if hashes >= 1 && hashes <= 6 && bytes.get(i + hashes) == Some(&b' ') {
        push(out, i, i + hashes + 1, SpanKind::Marker);
        i += hashes + 1;
        // 收尾序列：行尾（可带空格）的 `#`+，且前面必须有一个空格（CommonMark 的 closing sequence）
        head_close = heading_close(line, i);
    } else if bytes.get(i) == Some(&b'>') {
        // 引用：> 可连续多个
        let mut q = i;
        while bytes.get(q) == Some(&b'>') {
            q += 1;
            if bytes.get(q) == Some(&b' ') {
                q += 1;
            }
        }
        push(out, i, q, SpanKind::Marker);
        i = q;
    } else if let Some(n) = list_marker_len(&bytes[i..]) {
        push(out, i, i + n, SpanKind::ListMarker);
        i += n;
    } else if is_hr(&bytes[i..]) {
        push(out, i, line.len(), SpanKind::Marker);
        return PrefixScan { inline_from: line.len(), head_close: None, whole: true };
    }

    PrefixScan { inline_from: i, head_close, whole: false }
}

/// ATX 标题收尾的 `#` 序列：返回「那个空格」的起点（空格连同 `#`+ 一起当标记藏掉）。
///
/// CommonMark：收尾序列前面必须有一个空格，所以 `## 二级##` 里的 `##` 是正文，不是标记。
fn heading_close(line: &str, inline_from: usize) -> Option<usize> {
    let b = line.as_bytes();
    let mut end = b.len();
    while end > inline_from && b[end - 1] == b' ' {
        end -= 1;
    }
    let mut hs = end;
    while hs > inline_from && b[hs - 1] == b'#' {
        hs -= 1;
    }
    if hs == end || hs == inline_from {
        return None;
    }
    if b[hs - 1] != b' ' {
        return None;
    }
    Some(hs - 1)
}

/// `- ` `* ` `+ ` `1. ` `- [ ] ` 这些前缀的长度
fn list_marker_len(b: &[u8]) -> Option<usize> {
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        // 任务列表 - [ ] / - [x]
        if b.len() >= 6 && b[2] == b'[' && b[4] == b']' && b[5] == b' ' {
            return Some(6);
        }
        return Some(2);
    }
    let mut d = 0usize;
    while d < b.len() && b[d].is_ascii_digit() {
        d += 1;
    }
    if d > 0 && b.len() > d + 1 && (b[d] == b'.' || b[d] == b')') && b[d + 1] == b' ' {
        return Some(d + 2);
    }
    None
}

/// 行首块类型：ATX 标题的级别（1..=6）；不是标题返回 `None`。
///
/// 口径必须和 [`scan_block_prefix`] 一模一样（`#{1,6}` + 一个空格），
/// 否则"画多大字"和"藏不藏标记"会各说各话（UI-21）。围栏内的行由调用方排除。
pub fn heading_level(line: &str) -> Option<u8> {
    let bytes = line.as_bytes();
    let indent = bytes.iter().take_while(|b| **b == b' ').count();
    let hashes = bytes[indent..].iter().take_while(|b| **b == b'#').count();
    if (1..=6).contains(&hashes) && bytes.get(indent + hashes) == Some(&b' ') {
        Some(hashes as u8)
    } else {
        None
    }
}

fn is_hr(b: &[u8]) -> bool {
    let t: Vec<u8> = b.iter().copied().filter(|c| *c != b' ').collect();
    t.len() >= 3 && t.iter().all(|c| *c == b'-') || t.len() >= 3 && t.iter().all(|c| *c == b'*') || t.len() >= 3 && t.iter().all(|c| *c == b'_')
}

// ---------------- 行内强调识别 ----------------

/// 一个候选分隔符串（`*` `**` `***` `_` `__` `~~` …）
#[derive(Debug, Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
    count: usize,
    /// 还没被配对消耗掉的个数
    rem: usize,
    ch: u8,
    can_open: bool,
    can_close: bool,
}

/// 强调识别的结果
struct Emph {
    /// 需要隐藏的分隔符区间（升序，互不重叠）
    markers: Vec<Range<usize>>,
    /// 强调内容区间 + 种类（按 start 升序；彼此嵌套或不相交）
    content: Vec<(Range<usize>, SpanKind)>,
}

fn is_punct(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control()
}

/// CommonMark 的左右 flanking 判定；下划线额外禁止词内配对（`snake_case_name`）。
pub(crate) fn flanking(line: &str, start: usize, end: usize, ch: u8) -> (bool, bool) {
    let prev = line[..start].chars().next_back();
    let next = line[end..].chars().next();

    // 左 flanking：后面不是空白，且（后面不是标点 或 前面是空白/标点/行首）
    let left = match next {
        Some(c) if !c.is_whitespace() => match prev {
            None => true,
            Some(p) => !is_punct(c) || p.is_whitespace() || is_punct(p),
        },
        _ => false,
    };
    // 右 flanking：前面不是空白，且（前面不是标点 或 后面是空白/标点/行尾）
    let right = match prev {
        Some(c) if !c.is_whitespace() => match next {
            None => true,
            Some(n) => !is_punct(c) || n.is_whitespace() || is_punct(n),
        },
        _ => false,
    };

    if ch == b'_' {
        // 词内下划线（snake_case）既不能开也不能关
        let open = left && (!right || matches!(prev, Some(p) if is_punct(p)));
        let close = right && (!left || matches!(next, Some(n) if is_punct(n)));
        (open, close)
    } else {
        (left, right)
    }
}

/// 行内代码区间与转义字符占用的字节：这些位置**绝不**参与强调配对。
pub(crate) fn protected_bytes(line: &str) -> Vec<bool> {
    let b = line.as_bytes();
    let mut dead = vec![false; b.len()];
    let mut i = 0usize;
    while i < b.len() {
        match b[i] {
            b'\\' if i + 1 < b.len() => {
                let ch_len = line[i + 1..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                let end = (i + 1 + ch_len).min(b.len());
                for d in dead.iter_mut().take(end).skip(i) {
                    *d = true;
                }
                i = end;
            }
            b'`' => {
                let ticks = b[i..].iter().take_while(|c| **c == b'`').count();
                match find_code_close(b, i + ticks, ticks) {
                    Some(end) => {
                        for d in dead.iter_mut().take(end).skip(i) {
                            *d = true;
                        }
                        i = end;
                    }
                    // 未闭合的反引号串：照旧不吞后面的内容
                    None => i += ticks,
                }
            }
            _ => i += line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1),
        }
    }
    dead
}

/// 从 `from` 起找与开头 `ticks` 个反引号等长的闭合串，返回其结束字节
fn find_code_close(b: &[u8], from: usize, ticks: usize) -> Option<usize> {
    let mut j = from;
    while j < b.len() {
        if b[j] == b'`' {
            let mut k = j;
            while k < b.len() && b[k] == b'`' {
                k += 1;
            }
            if k - j == ticks {
                return Some(k);
            }
            j = k;
        } else {
            j += 1;
        }
    }
    None
}

fn run_bucket(ch: u8) -> usize {
    match ch {
        b'*' => 0,
        b'_' => 1,
        _ => 2,
    }
}

fn content_kind(ch: u8, matched: usize) -> SpanKind {
    match (ch, matched) {
        (b'~', _) => SpanKind::Strike,
        (_, 1) => SpanKind::Emphasis,
        (_, 2) => SpanKind::Strong,
        _ => SpanKind::StrongEmphasis,
    }
}

/// 扫一遍行内，给出「哪些分隔符要藏」+「哪些区间是强调内容」。
///
/// 支持：`*x*` `_x_` `**x**` `__x__` `~~x~~` `***x***` 以及它们的嵌套分隔符配对
/// （`**a *b* c**` 的四个 `*` 串都能配上）。不支持：嵌套的**语义**只保留最内层，
/// 即 `**a *b* c**` 里 `b` 标 Emphasis、`a ` / ` c` 标 Strong，没有「粗+斜」的合成档。
fn emphasis_analysis(line: &str) -> Emph {
    let b = line.as_bytes();
    let dead = protected_bytes(line);

    // 1) 收集候选分隔符串
    let mut runs: Vec<Run> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if (c == b'*' || c == b'_' || c == b'~') && !dead[i] {
            let mut n = 1usize;
            while i + n < b.len() && b[i + n] == c && !dead[i + n] {
                n += 1;
            }
            let (can_open, can_close) = flanking(line, i, i + n, c);
            runs.push(Run { start: i, end: i + n, count: n, rem: n, ch: c, can_open, can_close });
            i += n;
        } else {
            i += line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }

    // 2) 用「每种字符一个栈」做配对（栈顶 = 最近的开标记，O(1)）
    let mut markers: Vec<Range<usize>> = Vec::new();
    let mut content: Vec<(Range<usize>, SpanKind)> = Vec::new();
    let mut stacks: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for r in 0..runs.len() {
        let ch = runs[r].ch;
        // GFM：删除线必须恰好两个波浪号
        let eligible = ch != b'~' || runs[r].count == 2;
        if !eligible {
            continue;
        }
        if runs[r].can_close {
            loop {
                if runs[r].rem == 0 {
                    break;
                }
                let bucket = run_bucket(ch);
                while let Some(&o) = stacks[bucket].last() {
                    if runs[o].rem == 0 {
                        stacks[bucket].pop();
                    } else {
                        break;
                    }
                }
                let Some(o) = stacks[bucket].last().copied() else { break };
                let a = runs[o].rem;
                let c = runs[r].rem;
                let matched = if ch == b'~' {
                    if a < 2 || c < 2 {
                        break;
                    }
                    2
                } else if a >= 3 && c >= 3 {
                    3
                } else {
                    a.min(c)
                };
                if matched == 0 {
                    break;
                }
                // 开标记消耗它最右边（最内层）的 matched 个；闭标记消耗最左边的
                let om = runs[o].start + a - matched..runs[o].start + a;
                let cm = runs[r].end - c..runs[r].end - c + matched;
                if cm.start > om.end {
                    content.push((om.end..cm.start, content_kind(ch, matched)));
                }
                markers.push(om.clone());
                markers.push(cm);
                runs[o].rem -= matched;
                runs[r].rem -= matched;
                if runs[o].rem == 0 {
                    stacks[bucket].pop();
                }
            }
        }
        if runs[r].can_open && runs[r].rem > 0 {
            let bucket = run_bucket(ch);
            stacks[bucket].push(r);
        }
    }

    markers.sort_unstable_by_key(|r| r.start);
    // 内层在前（start 相同则 end 小的算内层），保证「最后激活的即最内层」
    content.sort_unstable_by_key(|(r, _)| (r.start, std::cmp::Reverse(r.end)));
    Emph { markers, content }
}

/// 随行内扫描前进的「当前强调状态」（只前移，摊还 O(1)）
struct EmphWalk<'a> {
    /// 按 (start 升序, end 降序) 排好的内容区间
    content: &'a [(Range<usize>, SpanKind)],
    /// 下一个待激活的内容区间
    next: usize,
    /// 正覆盖当前位置的区间栈：(end, kind)，内层在后
    active: Vec<(usize, SpanKind)>,
}

impl<'a> EmphWalk<'a> {
    fn new(content: &'a [(Range<usize>, SpanKind)]) -> Self {
        Self { content, next: 0, active: Vec::new() }
    }

    /// 把状态推进到字节 `at`（调用点的 `at` 必须单调不减）
    fn advance(&mut self, at: usize) {
        while let Some(&(end, _)) = self.active.last() {
            if end <= at {
                self.active.pop();
            } else {
                break;
            }
        }
        while self.next < self.content.len() && self.content[self.next].0.start <= at {
            let (r, k) = &self.content[self.next];
            if r.end > at {
                self.active.push((r.end, *k));
            }
            self.next += 1;
        }
    }

    /// 当前位置的段落种类：**所有还盖着它的层叠起来**。
    ///
    /// `**~~x~~**` 走到 x 时栈里是 `[Strong(外层), Strike(内层)]`：
    /// 以前取最内层（Strike），粗体就丢了；现在两层的属性一起算（粗 + 删）。
    fn kind(&self) -> SpanKind {
        match self.active.len() {
            0 => SpanKind::Text,
            1 => self.active[0].1,
            _ => {
                let (mut b, mut i, mut s) = (false, false, false);
                for &(_, k) in &self.active {
                    let (kb, ki, ks) = k.emph_bits();
                    b |= kb;
                    i |= ki;
                    s |= ks;
                }
                kind_from_bits(b, i, s)
            }
        }
    }

    /// 紧挨着 `at` 右侧的最近边界（区间端点），没有则 `limit`
    fn next_boundary(&self, at: usize, limit: usize) -> usize {
        let mut b = limit;
        let i = self.content.partition_point(|(r, _)| r.start <= at);
        if let Some((r, _)) = self.content.get(i) {
            if r.start < b {
                b = r.start;
            }
        }
        // 每一层还活着的区间的结尾都是一个边界（嵌套时内层先结束，但外层也要切开）
        for &(end, _) in self.active.iter() {
            if end > at && end < b {
                b = end;
            }
        }
        b
    }
}

fn flush_text(out: &mut Vec<Span>, walk: &mut EmphWalk, from: usize, to: usize) {
    if to <= from {
        return;
    }
    let mut at = from;
    while at < to {
        walk.advance(at);
        let next = walk.next_boundary(at, to).max(at + 1).min(to);
        push(out, at, next, walk.kind());
        at = next;
    }
}

fn inline_spans(line: &str, from: usize, out: &mut Vec<Span>) {
    let b = line.as_bytes();
    let emph = emphasis_analysis(line);
    let mut walk = EmphWalk::new(&emph.content);

    // 跳过落在块级前缀里的标记（正常不会发生，防御用）
    let mut mi = 0usize;
    while mi < emph.markers.len() && emph.markers[mi].end <= from {
        mi += 1;
    }

    let mut i = from;
    let mut text_start = i;

    while i < b.len() {
        // 强调标记：只在整段标记的起点触发
        while mi < emph.markers.len() && emph.markers[mi].end <= i {
            mi += 1;
        }
        if mi < emph.markers.len() && emph.markers[mi].start == i {
            let m = emph.markers[mi].clone();
            flush_text(out, &mut walk, text_start, i);
            push(out, m.start, m.end, SpanKind::Marker);
            i = m.end;
            text_start = i;
            mi += 1;
            continue;
        }

        match b[i] {
            b'\\' if i + 1 < b.len() => {
                flush_text(out, &mut walk, text_start, i);
                push(out, i, i + 1, SpanKind::Escape);
                i += 1;
                // 转义的字符按正文
                let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                push(out, i, i + ch_len, SpanKind::Text);
                i += ch_len;
                text_start = i;
            }
            b'`' => {
                flush_text(out, &mut walk, text_start, i);
                let ticks = b[i..].iter().take_while(|c| **c == b'`').count();
                // 找配对的同数量反引号
                let found = find_code_close(b, i + ticks, ticks);
                push(out, i, i + ticks, SpanKind::Marker);
                match found {
                    Some(ce) => {
                        let cs = ce - ticks;
                        push(out, i + ticks, cs, SpanKind::Code);
                        push(out, cs, ce, SpanKind::Marker);
                        i = ce;
                    }
                    None => {
                        i += ticks;
                    }
                }
                text_start = i;
            }
            b'[' | b'!' if b.get(i) == Some(&b'!') && b.get(i + 1) == Some(&b'[') || b[i] == b'[' => {
                // 图片/链接：找到 ]( ... )
                let bracket = if b[i] == b'!' { i + 1 } else { i };
                if let Some(close) = find_byte(b, bracket + 1, b']') {
                    if b.get(close + 1) == Some(&b'(') {
                        if let Some(paren) = find_byte(b, close + 2, b')') {
                            flush_text(out, &mut walk, text_start, i);
                            push(out, i, bracket, SpanKind::Marker); // `!` 或空
                            push(out, bracket, bracket + 1, SpanKind::Marker); // `[`
                            push(out, bracket + 1, close, SpanKind::LinkText);
                            push(out, close, paren + 1, SpanKind::LinkUrl); // `](url)`
                            i = paren + 1;
                            text_start = i;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            _ => {
                let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                i += ch_len;
            }
        }
    }
    flush_text(out, &mut walk, text_start, b.len());
}

fn find_byte(b: &[u8], from: usize, needle: u8) -> Option<usize> {
    (from..b.len()).find(|i| b[*i] == needle)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &str) -> Vec<SpanKind> {
        line_spans(line, false).into_iter().map(|s| s.kind).collect()
    }

    #[test]
    fn spans_cover_whole_line_without_gaps() {
        for line in [
            "# 标题",
            "- 列表项 **粗体** 和 `code` 与 [链接](http://a.b)",
            "> 引用 *斜体*",
            "普通一段文字 没有标记",
            "1. 有序列表",
            "---",
        ] {
            let spans = line_spans(line, false);
            let mut at = 0usize;
            for s in &spans {
                assert_eq!(s.range.start, at, "「{line}」有缝隙或重叠");
                at = s.range.end;
            }
            assert_eq!(at, line.len(), "「{line}」未覆盖到行尾");
        }
    }

    #[test]
    fn heading_marker_detected() {
        let sp = line_spans("## 二级标题", false);
        assert_eq!(sp[0].kind, SpanKind::Marker);
        assert_eq!(&"## 二级标题"[sp[0].range.clone()], "## ");
    }

    #[test]
    fn inline_code_with_backticks_inside() {
        let line = "`a` and ``b`c``";
        let sp = line_spans(line, false);
        let codes: Vec<&str> = sp
            .iter()
            .filter(|s| s.kind == SpanKind::Code)
            .map(|s| &line[s.range.clone()])
            .collect();
        assert_eq!(codes, vec!["a", "b`c"]);
    }

    #[test]
    fn link_and_image() {
        let line = "见 [文档](https://x.y) 和 ![图](a.png)";
        let sp = line_spans(line, false);
        let texts: Vec<&str> = sp
            .iter()
            .filter(|s| s.kind == SpanKind::LinkText)
            .map(|s| &line[s.range.clone()])
            .collect();
        assert_eq!(texts, vec!["文档", "图"]);
    }

    #[test]
    fn escape_is_marked() {
        let sp = line_spans(r"\*不是斜体\*", false);
        assert!(sp.iter().any(|s| s.kind == SpanKind::Escape));
    }

    #[test]
    fn fence_line_is_one_span() {
        let sp = line_spans("```rust", false);
        assert_eq!(sp.len(), 1);
        assert_eq!(sp[0].kind, SpanKind::Fence);
    }
}

