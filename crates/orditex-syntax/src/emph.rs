//! 跨行强调：行内标记延续（`**a` / `b**` 这种一行的开标记、下一行的闭标记）。
//!
//! 为什么需要：每行各自跑 [`crate::span::line_spans`] 时，跨行的开/闭标记谁也配不上，
//! 结果是两行都按字面量画（`**` 露出来、也不变粗）。CommonMark 的强调本来就跨行，
//! 但这个编辑器是**逐行**解析的，只能在行与行之间接一根线。
//!
//! 做法是**整篇一次**扫出「跨行配对」（[`EmphChain::build`]），每行拿到一份
//! [`EmphLink`]：行首接着上一行的强调（`entry`）、行尾挂一个落单的开标记（`exit`）。
//! 只有**已经确认被后面某行闭合**的标记才会变成 `exit` —— 没配上对的 `*`
//! 保持字面量（`2 * 3 * 4`、`未闭合 * 只有左边一个星号` 一个字节都不许动）。
//!
//! 已知取舍（都是启发式，不是完整 CommonMark）：
//! - 一行里同时「收掉上一条跨行强调」又「开一条新的」，只认第一条；
//! - 跨行强调的中间行整行算强调内容，行内的嵌套强调不再细分；
//! - 空行、代码围栏、围栏内部一律断开（段落边界）；
//! - 反引号不参与延续：行内代码在 CommonMark 里本来就不跨行。

use std::ops::Range;

use crate::span::{flanking, protected_bytes, SpanKind};

/// 一个分隔符：字符 + 个数（`*` 一个 = 斜体，两个 = 粗体，三个 = 粗斜）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub ch: u8,
    pub n: u8,
}

impl Mark {
    /// 这种分隔符开出来的内容是哪种强调
    pub fn kind(self) -> SpanKind {
        match (self.ch, self.n) {
            (b'~', _) => SpanKind::Strike,
            (_, 1) => SpanKind::Emphasis,
            (_, 2) => SpanKind::Strong,
            _ => SpanKind::StrongEmphasis,
        }
    }
}

/// 一行在跨行强调链上的位置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmphLink {
    /// 行首仍在延续的强调：种类，以及本行的**闭标记**区间（`None` = 本行没闭合，整行都是内容）
    pub entry: Option<(SpanKind, Option<Range<usize>>)>,
    /// 本行那个落单的开标记（已由后面的行闭合）：区间 + 内容种类
    pub exit: Option<(Range<usize>, SpanKind)>,
}

impl EmphLink {
    pub fn is_none(&self) -> bool {
        self.entry.is_none() && self.exit.is_none()
    }
}

/// 整篇的跨行强调配对结果
#[derive(Debug, Clone, Default)]
pub struct EmphChain {
    links: Vec<EmphLink>,
}

impl EmphChain {
    /// 扫一遍全文，给出每一行的 [`EmphLink`]。`in_fence` 与渲染时用的是同一份。
    pub fn build(lines: &[&str], in_fence: &[bool]) -> Self {
        let n = lines.len();
        // ---- 第一遍：找出所有「行 A 的落单开标记 → 行 B 的闭标记」 ----
        // (开标记所在行, 开标记区间, 分隔符, 闭标记所在行, 闭标记区间)
        let mut pairs: Vec<(usize, Range<usize>, Mark, usize, Range<usize>)> = Vec::new();
        // 挂在半空的开标记
        let mut pending: Option<(usize, Range<usize>, Mark)> = None;

        for (i, line) in lines.iter().enumerate() {
            let fenced = in_fence.get(i).copied().unwrap_or(false) || line.trim_start().starts_with("```");
            // 空行 / 围栏：段落断开，挂着的开标记作废（不确认 → 不藏、不加粗）
            if fenced || line.trim().is_empty() {
                pending = None;
                continue;
            }
            let mut from = 0usize;
            if let Some((oi, orange, mark)) = pending.clone() {
                match find_closer(line, from, mark) {
                    Some(cr) => {
                        pairs.push((oi, orange, mark, i, cr.clone()));
                        from = cr.end;
                        pending = None;
                    }
                    // 本行整行仍是那条强调的内容，继续挂着
                    None => continue,
                }
            }
            if let Some((orange, mark)) = tail_opener(line, from) {
                pending = Some((i, orange, mark));
            }
        }

        // ---- 第二遍：落成每行的 entry / exit ----
        let mut links = vec![EmphLink::default(); n];
        for (ol, orange, mark, cl, crange) in pairs {
            let kind = mark.kind();
            if links[ol].exit.is_none() {
                links[ol].exit = Some((orange, kind));
            }
            for (k, link) in links.iter_mut().enumerate().take(cl).skip(ol + 1) {
                let _ = k;
                if link.entry.is_none() {
                    link.entry = Some((kind, None));
                }
            }
            if links[cl].entry.is_none() {
                links[cl].entry = Some((kind, Some(crange)));
            }
        }
        Self { links }
    }

    /// 第 `i` 行的链信息；越界返回「什么都不接」。
    pub fn link(&self, i: usize) -> EmphLink {
        self.links.get(i).cloned().unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    /// 有没有任何一行真的接上了（测试/诊断用）
    pub fn has_any_link(&self) -> bool {
        self.links.iter().any(|l| !l.is_none())
    }
}

/// 从 `from` 起找 `mark` 的闭标记（左端取 `mark.n` 个字节），返回它的区间。
fn find_closer(line: &str, from: usize, mark: Mark) -> Option<Range<usize>> {
    let b = line.as_bytes();
    let dead = protected_bytes(line);
    let mut i = from.min(b.len());
    while i < b.len() {
        if b[i] == mark.ch && !dead[i] {
            let mut j = i;
            while j < b.len() && b[j] == mark.ch && !dead[j] {
                j += 1;
            }
            let count = j - i;
            if count >= mark.n as usize {
                let (can_open, can_close) = flanking(line, i, j, mark.ch);
                let _ = can_open;
                if can_close {
                    return Some(i..i + mark.n as usize);
                }
            }
            i = j;
        } else {
            i += line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    None
}

/// 本行（`from` 之后）**最后一个还没配上对的开标记**。
fn tail_opener(line: &str, from: usize) -> Option<(Range<usize>, Mark)> {
    let b = line.as_bytes();
    let dead = protected_bytes(line);
    // 三种分隔符各记一个「最近的开标记」：本行里配上了就清掉
    let mut open: [Option<(Range<usize>, Mark)>; 3] = [None, None, None];
    let mut i = from.min(b.len());
    while i < b.len() {
        let c = b[i];
        if (c == b'*' || c == b'_' || c == b'~') && !dead[i] {
            let mut j = i;
            while j < b.len() && b[j] == c && !dead[j] {
                j += 1;
            }
            let count = j - i;
            let slot = match c {
                b'*' => 0,
                b'_' => 1,
                _ => 2,
            };
            let (can_open, can_close) = flanking(line, i, j, c);
            // GFM：删除线必须恰好两个波浪号
            let eligible = c != b'~' || count == 2;
            if eligible && can_close {
                if open[slot].is_some() {
                    open[slot] = None; // 配上了
                    i = j;
                    continue;
                }
            }
            if eligible && can_open {
                let n = count.min(3) as u8;
                open[slot] = Some((i..i + count, Mark { ch: c, n }));
            }
            i = j;
        } else {
            i += line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    // 取位置最后的那个：它是「行尾还挂着」的那条强调
    open.into_iter()
        .flatten()
        .max_by_key(|(r, _)| r.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_a_two_line_bold() {
        let doc = ["**甲", "乙**"];
        let chain = EmphChain::build(&doc, &[false, false]);
        let a = chain.link(0);
        assert_eq!(a.exit.as_ref().map(|(r, k)| (r.clone(), *k)), Some((0..2, SpanKind::Strong)));
        assert_eq!(a.entry, None);
        let b = chain.link(1);
        assert_eq!(b.entry, Some((SpanKind::Strong, Some(3..5))), "乙 占 3 字节，闭标记从 3 开始");
        assert_eq!(b.exit, None);
    }

    #[test]
    fn unpaired_opener_is_not_promoted() {
        for doc in [
            vec!["未闭合 * 只有左边一个星号", ""],
            vec!["2 * 3 * 4", ""],
            vec!["snake_case_name", ""],
            vec!["尾巴上多一个 *", ""],
            vec!["**甲", "乙** 之后再 **丙"], // 最后一条没闭合
        ] {
            let fences = vec![false; doc.len()];
            let chain = EmphChain::build(&doc, &fences);
            assert!(!chain.has_any_link() || chain.link(doc.len() - 1).exit.is_none(), "多接了：{doc:?}");
        }
    }

    #[test]
    fn blank_line_and_fence_break_the_chain() {
        let chain = EmphChain::build(&["**甲", "", "乙**"], &[false; 3]);
        assert!(chain.link(0).exit.is_none(), "空行没断开");
        assert!(chain.link(2).entry.is_none());

        let chain = EmphChain::build(&["**甲", "```", "code", "```", "乙**"], &[false, true, true, true, false]);
        assert!(chain.link(0).exit.is_none(), "围栏没断开");
    }

    #[test]
    fn middle_lines_are_content() {
        let chain = EmphChain::build(&["**甲", "乙", "丙**"], &[false; 3]);
        assert_eq!(chain.link(1).entry, Some((SpanKind::Strong, None)));
        assert_eq!(chain.link(2).entry, Some((SpanKind::Strong, Some(3..5))), "丙 占 3 字节");
    }
}
