//! 渲染片段：把一行变成「可见文本 + 颜色角色」序列，供 UI 直接拼 LayoutJob。
//! 这一层不依赖任何 UI 库，颜色映射留给调用方。
use crate::emph::EmphLink;
use crate::highlight::{lex_line, Lang, State, Token};
use crate::span::{line_spans_link, SpanKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Text,
    /// 斜体内容（`*x*` / `_x_` 的 x）
    Emphasis,
    /// 粗体内容
    Strong,
    /// 粗斜体内容
    StrongEmphasis,
    /// 删除线内容
    Strike,
    /// 粗体 + 删除线（`**~~x~~**`）
    StrongStrike,
    /// 斜体 + 删除线（`*~~x~~*`）
    EmphasisStrike,
    /// 粗 + 斜 + 删除线（`***~~x~~***`）
    StrongEmphasisStrike,
    /// 标记（全显示档位下按灰度画）
    Marker,
    /// 列表排头（`- ` / `1. `）。隐藏档下它是唯一的列表结构线索：
    /// 无序画 `• `、有序留 `1. `（UI-23），颜色走 `theme::marker()`。
    ListMarker,
    Code,
    Link,
    Fence,
    Keyword,
    Str,
    Num,
    Comment,
    Function,
    Type,
    Literal,
}

impl Role {
    /// 这一段的强调属性：(粗体, 斜体, 删除线)。
    ///
    /// 渲染侧只认这一个函数（`ui/editor.rs` 的 `TextFormat` 全从这里来）：
    /// 嵌套时三层属性各自为真，粗体 + 删除线才会**同时**画出来。
    pub fn emph_bits(self) -> (bool, bool, bool) {
        match self {
            Role::Emphasis => (false, true, false),
            Role::Strong => (true, false, false),
            Role::StrongEmphasis => (true, true, false),
            Role::Strike => (false, false, true),
            Role::StrongStrike => (true, false, true),
            Role::EmphasisStrike => (false, true, true),
            Role::StrongEmphasisStrike => (true, true, true),
            _ => (false, false, false),
        }
    }
    /// 粗体（`**x**` / `***x***` / 与外层删除线叠加）
    pub fn bold(self) -> bool {
        self.emph_bits().0
    }
    /// 斜体（`*x*` / `***x***`）
    pub fn italic(self) -> bool {
        self.emph_bits().1
    }
    /// 删除线（`~~x~~`，可与粗体/斜体叠加）
    pub fn strike(self) -> bool {
        self.emph_bits().2
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// 该片段在**源码行**内的起始字节
    pub src_byte: usize,
    /// 这一片段覆盖的**源码**字节数。
    ///
    /// 平常等于 `text.len()`；只有隐藏档下的无序列表点不同（源码 `- ` 2 字节
    /// → 渲染 `• ` 4 字节）。字节映射必须按它算，否则光标会往后飘 2 个字节（UI-23）。
    pub src_len: usize,
    pub text: String,
    pub role: Role,
}

impl Seg {
    fn new(src_byte: usize, src_len: usize, text: String, role: Role) -> Self {
        Self { src_byte, src_len, text, role }
    }
}

/// 生成渲染片段。
/// `hide_markers` 为真时，修饰性标记整段不出现（隐藏档位）。
pub fn render_segments(line: &str, hide_markers: bool, in_fence: bool, lang: Lang, st: &mut State) -> Vec<Seg> {
    render_segments_link(line, hide_markers, in_fence, lang, st, EmphLink::default())
}

/// 生成渲染片段（带跨行强调状态）：行首可能接着上一行的粗体/斜体，行尾可能挂着开标记。
///
/// `link` 由 [`crate::emph::EmphChain`] 整篇扫出来；为空时与 [`render_segments`] 完全一致。
pub fn render_segments_link(
    line: &str,
    hide_markers: bool,
    in_fence: bool,
    lang: Lang,
    st: &mut State,
    link: EmphLink,
) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    if line.is_empty() {
        return out;
    }

    // 代码块内部：整行按语言着色
    if in_fence {
        if line.trim_start().starts_with("```") {
            out.push(Seg::new(0, line.len(), line.to_string(), Role::Fence));
            return out;
        }
        let toks = lex_line(lang, line, st);
        if toks.is_empty() {
            out.push(Seg::new(0, line.len(), line.to_string(), Role::Code));
            return out;
        }
        let mut at = 0usize;
        for (range, tok) in toks {
            if range.start > at {
                let seg = line[at..range.start].to_string();
                out.push(Seg::new(at, seg.len(), seg, Role::Code));
            }
            let role = match tok {
                Token::Keyword => Role::Keyword,
                Token::Str => Role::Str,
                Token::Num => Role::Num,
                Token::Comment => Role::Comment,
                Token::Function => Role::Function,
                Token::Type => Role::Type,
                Token::Literal => Role::Literal,
                Token::Punct => Role::Code,
            };
            let seg = line[range.clone()].to_string();
            out.push(Seg::new(range.start, seg.len(), seg, role));
            at = range.end;
        }
        if at < line.len() {
            let seg = line[at..].to_string();
            out.push(Seg::new(at, seg.len(), seg, Role::Code));
        }
        return out;
    }

    for sp in line_spans_link(line, in_fence, link.clone()) {
        let src = &line[sp.range.clone()];
        // 隐藏口径只认 SpanKind::hidden_when_marks_hidden()：
        // 与 colmap.rs 是同一份判定，谁也不许自己再写一份（B-03）
        if hide_markers && sp.kind.hidden_when_marks_hidden() {
            continue; // 隐藏：整段不占宽
        }
        let role = match sp.kind {
            SpanKind::Marker | SpanKind::LinkUrl | SpanKind::Escape => Role::Marker,
            SpanKind::ListMarker => Role::ListMarker,
            SpanKind::Code => Role::Code,
            SpanKind::Fence => Role::Fence,
            SpanKind::LinkText => Role::Link,
            SpanKind::Text => Role::Text,
            // 强调类内容照常可见，颜色同正文；字形（斜体/加粗/删除线）由 UI 按 SpanKind 叠加
            SpanKind::Emphasis => Role::Emphasis,
            SpanKind::Strong => Role::Strong,
            SpanKind::StrongEmphasis => Role::StrongEmphasis,
            SpanKind::Strike => Role::Strike,
            SpanKind::StrongStrike => Role::StrongStrike,
            SpanKind::EmphasisStrike => Role::EmphasisStrike,
            SpanKind::StrongEmphasisStrike => Role::StrongEmphasisStrike,
        };
        // 列表排头在隐藏档换成圆点（UI-23）：`- ` / `* ` / `+ ` → `• `，
        // 有序（`1. `）与任务列表（`- [ ] `）原样保留。替换**只改字符的字节长度**、
        // 不改字符个数（2 个字符 → 2 个字符），所以字节映射按"第几个字符"对齐仍然精确。
        let text = match (role, hide_markers) {
            (Role::ListMarker, true) => bullet_text(src).unwrap_or_else(|| src.to_string()),
            _ => src.to_string(),
        };
        out.push(Seg::new(sp.range.start, sp.range.len(), text, role));
    }
    out
}

/// 隐藏档下无序列表排头的替换文本。只认 `- ` / `* ` / `+ ` 这三样：
/// 有序列表保留 `1. `（数字本身有意义），任务列表保留原文（`- [ ] ` 里的方框要能看见）。
fn bullet_text(marker: &str) -> Option<String> {
    match marker.as_bytes() {
        [b'-' | b'*' | b'+', b' '] => Some("• ".to_string()),
        _ => None,
    }
}

/// 段内：源码字节偏移 → 渲染字节偏移。
///
/// 替换过的段（`src_len != text.len()`）按**第几个字符**对齐：这类段的源码一定全是
/// ASCII（列表排头），替换文本字符数相同，所以逐字符对得上。
fn in_seg_src_to_render(s: &Seg, off: usize) -> usize {
    if s.text.len() == s.src_len {
        return off.min(s.text.len());
    }
    s.text.char_indices().nth(off).map(|(b, _)| b).unwrap_or(s.text.len())
}

/// 段内：渲染字节偏移 → 源码字节偏移（与 [`in_seg_src_to_render`] 互逆）
fn in_seg_render_to_src(s: &Seg, off: usize) -> usize {
    if s.text.len() == s.src_len {
        return off.min(s.src_len);
    }
    let idx = s.text.char_indices().take_while(|(b, _)| *b < off).count();
    idx.min(s.src_len)
}

/// 源码字节 → 渲染文本中的字节偏移（隐藏标记后）
pub fn src_to_render_byte(segs: &[Seg], src: usize) -> usize {
    let mut rendered = 0usize;
    for s in segs {
        let end = s.src_byte + s.src_len;
        if src < s.src_byte {
            return rendered;
        }
        if src < end {
            return rendered + in_seg_src_to_render(s, src - s.src_byte);
        }
        rendered += s.text.len();
    }
    rendered
}

/// 渲染文本中的字节偏移 → 源码字节
pub fn render_to_src_byte(segs: &[Seg], rendered: usize) -> usize {
    let mut acc = 0usize;
    for s in segs {
        let end = acc + s.text.len();
        if rendered < end {
            return s.src_byte + in_seg_render_to_src(s, rendered - acc);
        }
        acc = end;
    }
    segs.last().map(|s| s.src_byte + s.src_len).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_mode_drops_markers() {
        let mut st = State::default();
        let segs = render_segments("## 标题", true, false, Lang::Markdown, &mut st);
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "标题");
        let all = render_segments("## 标题", false, false, Lang::Markdown, &mut st);
        let text_all: String = all.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text_all, "## 标题");
    }

    #[test]
    fn byte_mapping_round_trip() {
        let mut st = State::default();
        let line = "## 标题 **粗**";
        let segs = render_segments(line, true, false, Lang::Markdown, &mut st);
        let title_byte = line.find('标').unwrap();
        let rb = src_to_render_byte(&segs, title_byte);
        assert_eq!(render_to_src_byte(&segs, rb), title_byte);
    }

    #[test]
    fn code_fence_uses_lang_lexer() {
        let mut st = State::default();
        let segs = render_segments("let x = 1; // 注释", true, true, Lang::Rust, &mut st);
        assert!(segs.iter().any(|s| s.role == Role::Keyword));
        assert!(segs.iter().any(|s| s.role == Role::Comment));
        assert!(segs.iter().any(|s| s.role == Role::Num));
    }

    #[test]
    fn segments_shrink_when_marked_hidden() {
        let mut st = State::default();
        let line = "- 列表 **项**";
        let hide = render_segments(line, true, false, Lang::Markdown, &mut st);
        let show = render_segments(line, false, false, Lang::Markdown, &mut st);
        let hide_len: usize = hide.iter().map(|s| s.text.len()).sum();
        let show_len: usize = show.iter().map(|s| s.text.len()).sum();
        assert!(hide_len < show_len);
    }
    /// **UI-23**：隐藏档下列表排头不能被整段删掉——无序画 `•`、有序保留 `1.`，
    /// 而且显示字节 ↔ 源码字节的往返必须一致（否则光标会飘）。
    #[test]
    fn hidden_mode_keeps_a_visible_bullet_for_list_items() {
        let mut st = State::default();
        let line = "- 项目内容";
        let segs = render_segments(line, true, false, Lang::Markdown, &mut st);
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "• 项目内容", "隐藏档下列表行应当画成 `• 内容`");
        assert!(
            segs.iter().any(|s| s.role == Role::ListMarker),
            "列表排头要有自己的角色（不能混进普通标记）：{segs:?}"
        );

        // 显示列 ↔ 源码字节：起点 0 落在源码 0，内容起点（字节 2）落在渲染字节 4
        assert_eq!(src_to_render_byte(&segs, 0), 0);
        assert_eq!(src_to_render_byte(&segs, 2), 4, "内容起点要落在 `• ` 之后");
        // 全部**字符边界**往返一致（替换文本只改字节长度，不改字符数）
        for (i, ch) in text.char_indices() {
            let src = render_to_src_byte(&segs, i);
            let back = src_to_render_byte(&segs, src);
            assert_eq!(back, i, "渲染字节 {i}（{ch:?}）往返跑到了 {back}");
        }
        for (i, _) in line.char_indices() {
            let r = src_to_render_byte(&segs, i);
            let back = render_to_src_byte(&segs, r);
            assert_eq!(back, i, "源码字节 {i} 往返跑到了 {back}");
        }
    }

    /// **UI-23**：有序列表在隐藏档保留 `1.`；全显示档两类都保留原始字符。
    #[test]
    fn ordered_list_marker_and_all_marks_mode_keep_the_source_text() {
        let mut st = State::default();
        let hid = render_segments("1. 第一条", true, false, Lang::Markdown, &mut st);
        let hid_text: String = hid.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(hid_text, "1. 第一条");
        assert!(hid.iter().any(|s| s.role == Role::ListMarker));

        let all = render_segments("- 第一条", false, false, Lang::Markdown, &mut st);
        let all_text: String = all.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(all_text, "- 第一条", "全显示档必须还是原始的 `- `");
        assert!(all.iter().any(|s| s.role == Role::ListMarker));
        // 全显示档下不替换文本 → 往返和以前一样是恒等
        for (i, _) in all_text.char_indices() {
            assert_eq!(src_to_render_byte(&all, render_to_src_byte(&all, i)), i);
        }
    }
}
