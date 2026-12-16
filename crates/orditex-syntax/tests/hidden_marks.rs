//! 「隐藏标记」不该漏标记 + 跨行强调（2026-12-14 三处真机缺陷的回归用例）。
//!
//! 用户文档（`work/perf/bold-check.png`，正文 9 行）：
//! ```text
//! # 粗体渲染自测
//!
//! 普通文字，**这一段应该是粗体**，普通文字，*这段是斜体*。
//!
//! **跨行粗体：第一行开头
//! 第二行结尾**（换行接上面那行）
//!
//! 对照：ABCabc 与 ABCabc 粗细要肉眼可分。
//! ```
//!
//! 两个独立的破口：
//! 1. ATX 标题的**收尾** `#` 序列（`## 二级 ##`）没被当成标记 → 隐藏档下露出 `##`；
//! 2. 强调跨行时，每行各自配对必然配不上 → 两行都按字面量画、也不变粗。

use orditex_syntax::colmap::ColMap;
use orditex_syntax::emph::EmphChain;
use orditex_syntax::highlight::{Lang, State};
use orditex_syntax::segments::{render_segments, render_segments_link, Role, Seg};
use orditex_syntax::span::{line_spans, SpanKind};

/// 用户文档原文（就照截图里那份写）
const REPORT_DOC: &[&str] = &[
    "# 粗体渲染自测",
    "",
    "普通文字，**这一段应该是粗体**，普通文字，*这段是斜体*。",
    "",
    "**跨行粗体：第一行开头",
    "第二行结尾**",
    "",
    "对照：ABCabc 与 ABCabc 粗细要肉眼可分。",
    "",
];

fn chain_for(doc: &[&str]) -> EmphChain {
    let fences = vec![false; doc.len()];
    EmphChain::build(doc, &fences)
}

fn render_line(line: &str, hide: bool, link: orditex_syntax::emph::EmphLink) -> String {
    let mut st = State::default();
    let segs = render_segments_link(line, hide, false, Lang::Markdown, &mut st, link);
    segs.iter().map(|s| s.text.as_str()).collect()
}

fn segs_of(line: &str, hide: bool, link: orditex_syntax::emph::EmphLink) -> Vec<Seg> {
    let mut st = State::default();
    render_segments_link(line, hide, false, Lang::Markdown, &mut st, link)
}

// ============================================================ 缺陷 1：标记漏出来

/// ATX 标题的收尾 `#` 序列也是标记：`## 二级 ##` 隐藏档下只剩 `二级`。
#[test]
fn atx_closing_hashes_are_markers() {
    let line = "## 二级 ##";
    let mut st = State::default();
    let hidden: String =
        render_segments(line, true, false, Lang::Markdown, &mut st).iter().map(|s| s.text.clone()).collect();
    assert_eq!(hidden, "二级", "收尾的 `##` 没被藏掉：{hidden:?}");

    let all: String =
        render_segments(line, false, false, Lang::Markdown, &mut st).iter().map(|s| s.text.clone()).collect();
    assert_eq!(all, "## 二级 ##", "全显示档下标记要回来：{all:?}");

    // 收尾序列必须真的是 Marker，而且不吞正文
    let sp = line_spans(line, false);
    let markers: Vec<&str> = sp
        .iter()
        .filter(|s| s.kind == SpanKind::Marker)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(markers, vec!["## ", " ##"], "标题开、收两处都该是 Marker");
}

/// 用户文档整篇：隐藏档下正文里一个标记字符都不许出现。
#[test]
fn no_marker_leaks_on_the_report_document() {
    let chain = chain_for(REPORT_DOC);
    let raw_markers = ['*', '#', '~', '`'];
    for (i, line) in REPORT_DOC.iter().enumerate() {
        let text = render_line(line, true, chain.link(i));
        for c in raw_markers {
            assert!(!text.contains(c), "第 {} 行隐藏档下还露着 {c:?}：{text:?}", i + 1);
        }
    }
    // 强调内容本身必须还在（粗体/斜体/删除线可见）
    let l3 = render_line(REPORT_DOC[2], true, chain.link(2));
    assert_eq!(l3, "普通文字，这一段应该是粗体，普通文字，这段是斜体。");
}

// ============================================================ 缺陷 3：跨行强调

/// 跨行粗体：第一行的开标记、第二行的闭标记都要被藏掉，两行都变粗。
///
/// 角色用「全显示」档看（隐藏档下 Marker 片段本来就不出现），可见文字用隐藏档看。
#[test]
fn cross_line_bold_is_strong_on_both_lines() {
    let chain = chain_for(REPORT_DOC);

    let first = segs_of(REPORT_DOC[4], false, chain.link(4));
    assert_eq!(first[0].role, Role::Marker, "第一行开头的 `**` 是开标记：{first:?}");
    assert_eq!(first[0].text, "**");
    assert_eq!(first[1].role, Role::Strong, "第一行内容要变粗：{first:?}");
    assert_eq!(first[1].text, "跨行粗体：第一行开头");

    let second = segs_of(REPORT_DOC[5], false, chain.link(5));
    assert_eq!(second[0].role, Role::Strong, "第二行内容要变粗：{second:?}");
    assert_eq!(second[0].text, "第二行结尾");
    assert_eq!(second.last().unwrap().role, Role::Marker, "第二行结尾的 `**` 是闭标记");
    assert_eq!(second.last().unwrap().text, "**");

    // 隐藏档：两行合起来的可见文字就是正文（标记整段不占宽）
    assert_eq!(render_line(REPORT_DOC[4], true, chain.link(4)), "跨行粗体：第一行开头");
    assert_eq!(render_line(REPORT_DOC[5], true, chain.link(5)), "第二行结尾");
    // 全显示档：标记回来，内容仍然加粗
    assert_eq!(render_line(REPORT_DOC[4], false, chain.link(4)), "**跨行粗体：第一行开头");
    assert_eq!(render_line(REPORT_DOC[5], false, chain.link(5)), "第二行结尾**");
    // 隐藏档下不许再出现 Marker 片段（标记真的整段消失，不是画成灰色）
    for (line, link) in [(REPORT_DOC[4], chain.link(4)), (REPORT_DOC[5], chain.link(5))] {
        let segs = segs_of(line, true, link);
        assert!(segs.iter().all(|s| s.role != Role::Marker), "隐藏档下不该有 Marker 片段：{segs:?}");
    }
}

/// 斜体与删除线同样跨行。
#[test]
fn cross_line_italic_and_strike() {
    let doc = ["*斜体第一行", "第二行斜体*"];
    let chain = chain_for(&doc);
    let a = segs_of(doc[0], false, chain.link(0));
    assert_eq!(a[1].role, Role::Emphasis, "第一行开标记之后是斜体：{a:?}");
    assert_eq!(render_line(doc[0], true, chain.link(0)), "斜体第一行");
    let b = segs_of(doc[1], false, chain.link(1));
    assert_eq!(b[0].role, Role::Emphasis);
    assert_eq!(b.last().unwrap().role, Role::Marker);
    assert_eq!(render_line(doc[1], true, chain.link(1)), "第二行斜体");

    let doc = ["~~删除线第一行", "第二行删除线~~"];
    let chain = chain_for(&doc);
    let a = segs_of(doc[0], false, chain.link(0));
    assert_eq!(a[1].role, Role::Strike, "波浪号开标记之后是删除线：{a:?}");
    assert_eq!(render_line(doc[0], true, chain.link(0)), "删除线第一行");
    assert_eq!(render_line(doc[1], true, chain.link(1)), "第二行删除线");
}

/// 三条以上也接得上（中间整行都是强调内容）。
#[test]
fn cross_line_bold_over_three_lines() {
    let doc = ["**甲", "乙", "丙**"];
    let chain = chain_for(&doc);
    assert_eq!(render_line(doc[0], true, chain.link(0)), "甲");
    assert_eq!(render_line(doc[1], true, chain.link(1)), "乙");
    assert_eq!(segs_of(doc[1], true, chain.link(1))[0].role, Role::Strong, "中间整行都是粗体");
    assert_eq!(render_line(doc[2], true, chain.link(2)), "丙");
}

/// 没配上对就不许乱藏：`未闭合 * 只有左边一个星号` 必须原样留着。
#[test]
fn unpaired_marker_stays_literal_with_chain() {
    let doc = ["未闭合 * 只有左边一个星号", "2 * 3 * 4", "snake_case_name"];
    let chain = chain_for(&doc);
    for (i, line) in doc.iter().enumerate() {
        assert_eq!(render_line(line, true, chain.link(i)), *line, "第 {} 行被误藏了", i + 1);
    }
}

/// 空行断开段落：跨行强调不许跨过空行。
#[test]
fn blank_line_breaks_the_span() {
    let doc = ["**甲", "", "乙**"];
    let chain = chain_for(&doc);
    assert_eq!(render_line(doc[0], true, chain.link(0)), "**甲");
    assert_eq!(render_line(doc[2], true, chain.link(2)), "乙**");
}

/// 围栏内部不解析强调，自然也不许接续。
#[test]
fn fence_breaks_the_span() {
    let doc = ["**甲", "```", "code", "```", "乙**"];
    let fences = vec![false, true, true, true, false];
    let chain = EmphChain::build(&doc, &fences);
    assert_eq!(render_line(doc[0], true, chain.link(0)), "**甲");
    assert_eq!(render_line(doc[2], true, chain.link(2)), "code");
    assert_eq!(render_line(doc[4], true, chain.link(4)), "乙**");
}

/// B-03 口径：带跨行状态下 ColMap 与 segments 必须算出同一个可见文本 / 同一个总宽。
#[test]
fn chain_keeps_colmap_and_segments_in_step() {
    let chain = chain_for(REPORT_DOC);
    for (i, line) in REPORT_DOC.iter().enumerate() {
        for hide in [true, false] {
            let map = ColMap::build_link(line, hide, false, chain.link(i));
            let from_map = map.render(line);
            let from_segs = render_line(line, hide, chain.link(i));
            assert_eq!(from_map, from_segs, "第 {} 行 hide={hide} 两边口径不一致", i + 1);
        }
    }
}
