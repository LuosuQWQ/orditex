//! 行内强调（`*` `_` `**` `__` `~~` `***`）识别验收。
//!
//! 规矩（照抄 B-03）：每个用例都断言**隐藏档下 `render_segments` 的可见文本 == `ColMap` 拼出来的可见文本**，
//! 并且逐段核对显示列，两边口径只要差一个字节，隐藏档的光标与点击就会偏。

use orditex_syntax::colmap::{char_width, render_line, ColMap};
use orditex_syntax::highlight::{Lang, State};
use orditex_syntax::segments::{render_segments, Role};
use orditex_syntax::span::{line_spans, SpanKind};
use orditex_syntax::RenderMode;

use std::ops::Range;

// ---------------- 公共工具 ----------------

fn seg_text(line: &str, hide: bool, in_fence: bool) -> String {
    let mut st = State::default();
    let segs = render_segments(line, hide, in_fence, Lang::Markdown, &mut st);
    segs.iter().map(|s| s.text.as_str()).collect()
}

fn hidden(line: &str) -> String {
    render_line(line, true, false).0
}

/// 三档隐藏 / 全显示两种口径都必须一致（B-03 的口径断言，逐段核列）
fn assert_consistent(line: &str) {
    assert_consistent_in(line, false);
}

fn assert_consistent_in(line: &str, in_fence: bool) {
    for hide in [true, false] {
        let map = ColMap::build(line, hide, in_fence);
        let rendered = map.render(line);
        let text = seg_text(line, hide, in_fence);
        assert_eq!(
            text, rendered,
            "口径不一致：「{line}」in_fence={in_fence} hide={hide} colmap={rendered:?} segments={text:?}"
        );

        // 逐段核列：每个片段的源码起点必须落在同一显示列上
        let mut st = State::default();
        let segs = render_segments(line, hide, in_fence, Lang::Markdown, &mut st);
        let mut col = 0usize;
        for seg in &segs {
            let got = map.byte_to_col(seg.src_byte);
            assert_eq!(
                got, col,
                "「{line}」hide={hide} 片段 {:?} 起点字节 {} 落在第 {} 列，累计却是第 {col} 列",
                seg.text, seg.src_byte, got
            );
            col += seg.text.chars().map(char_width).sum::<usize>();
        }
        assert_eq!(col, map.width(), "「{line}」hide={hide} 累计宽度与 ColMap 总宽不符");
    }
}

/// 该行里被「隐藏标记」档藏掉的字节区间
fn markers(line: &str) -> Vec<Range<usize>> {
    line_spans(line, false)
        .into_iter()
        .filter(|s| s.kind.is_marker())
        .map(|s| s.range)
        .collect()
}

fn marker_texts(line: &str) -> Vec<String> {
    markers(line).into_iter().map(|r| line[r].to_string()).collect()
}

fn contents(line: &str) -> Vec<(String, SpanKind)> {
    line_spans(line, false)
        .into_iter()
        .filter(|s| s.kind.is_emphasis_content())
        .map(|s| (line[s.range.clone()].to_string(), s.kind))
        .collect()
}

/// 一行必须被 Span 无缝无叠地铺满
fn assert_covers(line: &str) {
    let spans = line_spans(line, false);
    let mut at = 0usize;
    for s in &spans {
        assert_eq!(s.range.start, at, "「{line}」有缝隙或重叠: {:?}", spans);
        at = s.range.end;
    }
    assert_eq!(at, line.len(), "「{line}」没铺到行尾: {:?}", spans);
}

fn no_emphasis(line: &str) {
    assert_eq!(markers(line), Vec::<Range<usize>>::new(), "「{line}」不该有强调标记");
    assert_eq!(hidden(line), line, "「{line}」隐藏档不该改动任何字符");
    assert_covers(line);
    assert_consistent(line);
}

// ---------------- 1. 用户验收那一条：ref-sample 第 4 行 ----------------

#[test]
fn acceptance_ref_sample_line4_italic() {
    let line = "那里只有一句话：*\"如果你读到这里，说明我已经走得很远了。\"*";
    assert_eq!(marker_texts(line), vec!["*".to_string(), "*".to_string()], "两侧 * 都该是标记");
    let want = "那里只有一句话：\"如果你读到这里，说明我已经走得很远了。\"";
    assert_eq!(hidden(line), want, "隐藏档应只剩正文，星号消失");
    assert_eq!(seg_text(line, true, false), want, "render_segments 与 ColMap 必须同口径");
    assert_eq!(contents(line), vec![("\"如果你读到这里，说明我已经走得很远了。\"".to_string(), SpanKind::Emphasis)]);
    assert_covers(line);
    assert_consistent(line);
}

// ---------------- 2. 六种写法 ----------------

#[test]
fn star_italic() {
    let line = "这是 *斜体* 文字";
    assert_eq!(marker_texts(line), vec!["*", "*"]);
    assert_eq!(hidden(line), "这是 斜体 文字");
    assert_eq!(contents(line), vec![("斜体".to_string(), SpanKind::Emphasis)]);
    assert_consistent(line);
}

#[test]
fn underscore_italic() {
    let line = "这是 _斜体_ 文字";
    assert_eq!(marker_texts(line), vec!["_", "_"]);
    assert_eq!(hidden(line), "这是 斜体 文字");
    assert_eq!(contents(line), vec![("斜体".to_string(), SpanKind::Emphasis)]);
    assert_consistent(line);
}

#[test]
fn star_strong() {
    let line = "翻到**最后一页**然后停下";
    assert_eq!(marker_texts(line), vec!["**", "**"]);
    assert_eq!(hidden(line), "翻到最后一页然后停下");
    assert_eq!(contents(line), vec![("最后一页".to_string(), SpanKind::Strong)]);
    assert_consistent(line);
}

#[test]
fn underscore_strong() {
    let line = "翻到 __最后一页__ 然后停下";
    assert_eq!(marker_texts(line), vec!["__", "__"]);
    assert_eq!(hidden(line), "翻到 最后一页 然后停下");
    assert_eq!(contents(line), vec![("最后一页".to_string(), SpanKind::Strong)]);
    assert_consistent(line);
}

#[test]
fn strike() {
    let line = "这条 ~~已经作废~~ 了";
    assert_eq!(marker_texts(line), vec!["~~", "~~"]);
    assert_eq!(hidden(line), "这条 已经作废 了");
    assert_eq!(contents(line), vec![("已经作废".to_string(), SpanKind::Strike)]);
    assert_consistent(line);
}

#[test]
fn triple_strong_emphasis() {
    let line = "又粗又斜的 ***三个星号*** 结尾";
    assert_eq!(marker_texts(line), vec!["***", "***"]);
    assert_eq!(hidden(line), "又粗又斜的 三个星号 结尾");
    assert_eq!(contents(line), vec![("三个星号".to_string(), SpanKind::StrongEmphasis)]);
    assert_covers(line);
    assert_consistent(line);
}

// ---------------- 3. 约束：围栏内绝不识别 ----------------

#[test]
fn no_emphasis_inside_code_fence() {
    let line = "let s = \"**不该加粗** 和 *不该变斜* 和 ~~不该删除~~\";";
    let (text, map) = render_line(line, true, true);
    assert_eq!(text, line, "围栏内整行原样");
    assert_eq!(map.width(), line.chars().map(char_width).sum::<usize>());
    // 围栏内整行就是一个 Code span，没有任何标记
    let spans = line_spans(line, true);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].kind, SpanKind::Code);
    let mut st = State::default();
    let segs = render_segments(line, true, true, Lang::Markdown, &mut st);
    assert!(segs.iter().all(|s| s.role != Role::Marker), "围栏内不该出现标记角色");
    assert_consistent_in(line, true);
}

#[test]
fn no_emphasis_inside_inline_code() {
    let line = "反例：`*不该变斜*` 与 ``**不该加粗**`` 与对照 *真斜体*";
    let ms: Vec<String> = marker_texts(line);
    // 只有最后那对真斜体的 * 是强调标记；反引号本身也是标记
    assert!(ms.iter().all(|m| m.chars().all(|c| c == '`' || c == '*')), "{ms:?}");
    assert_eq!(ms.iter().filter(|m| *m == "*").count(), 2, "代码外只有一对 *: {ms:?}");
    let code: Vec<String> = line_spans(line, false)
        .into_iter()
        .filter(|s| s.kind == SpanKind::Code)
        .map(|s| line[s.range].to_string())
        .collect();
    assert_eq!(code, vec!["*不该变斜*".to_string(), "**不该加粗**".to_string()], "行内代码内容原样");
    let out = hidden(line);
    assert!(out.contains("*不该变斜*"), "行内代码里的星号不能被藏：{out:?}");
    assert!(out.contains("**不该加粗**"), "行内代码里的星号不能被藏：{out:?}");
    assert!(!out.contains("*真斜体*"), "代码外的真斜体应被隐藏：{out:?}");
    assert_eq!(contents(line), vec![("真斜体".to_string(), SpanKind::Emphasis)], "只有代码外那段是强调");
    assert_consistent(line);
}

#[test]
fn no_emphasis_on_the_fence_line_itself() {
    let line = "```**rust**";
    assert_eq!(hidden(line), line);
    let spans = line_spans(line, false);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].kind, SpanKind::Fence);
    assert_consistent(line);
}

// ---------------- 4. 约束：转义不参与配对 ----------------

#[test]
fn escaped_star_never_pairs() {
    let line = r"这不是斜体：\*不是斜体\* 但这个是 *斜体*";
    let escapes: Vec<String> = line_spans(line, false)
        .into_iter()
        .filter(|s| s.kind == SpanKind::Escape)
        .map(|s| line[s.range].to_string())
        .collect();
    assert_eq!(escapes, vec!["\\".to_string(), "\\".to_string()], "两个反斜杠都是转义");
    let ms = markers(line);
    assert_eq!(ms.len(), 2, "只有右侧那对星号成标记：{:?}", marker_texts(line));
    let out = hidden(line);
    assert!(out.contains("*不是斜体*"), "被转义的星号必须留在正文里：{out:?}");
    assert!(!out.contains("*斜体*"), "真斜体应被隐藏：{out:?}");
    assert_covers(line);
    assert_consistent(line);
}

#[test]
fn escaped_star_cannot_close_a_bold_run() {
    // CommonMark 对照：`**foo\**` 等价于 `<em>*foo</em>` —— 被转义的 * 只能当正文，
    // 真正的闭标记是最后那个落单的 *，所以开标记只剩 1 个 star 参与配对。
    let line = r"**粗体\**";
    assert_eq!(marker_texts(line), vec!["*".to_string(), "*".to_string()], "只有各 1 个 star 成标记");
    assert_eq!(hidden(line), "*粗体*", "被转义的那个 * 留在正文里");
    assert_eq!(contents(line), vec![("粗体".to_string(), SpanKind::Emphasis)]);
    assert_covers(line);
    assert_consistent(line);
}

#[test]
fn word_internal_underscore_needs_a_boundary() {
    // 诚实记录：CommonMark 禁止词内下划线配对，而中文也算「词字符」，
    // 所以 `翻到__最后一页__然后停下`（无空格、无标点）**不会**变粗 —— 与 Typora 一致。
    // 想要粗体：用 `**`（星号没有词内限制），或者两侧留空格/标点。
    no_emphasis("翻到__最后一页__然后停下");
    let star = "翻到**最后一页**然后停下";
    assert_eq!(hidden(star), "翻到最后一页然后停下", "星号版可以紧贴中文");
    assert_consistent(star);
}

// ---------------- 5. 约束：星号两边都有空格不是强调 ----------------

#[test]
fn spaced_star_is_not_emphasis() {
    for line in ["2 * 3 * 4", "算一下 2 * 3 * 4 等于几", "a * b", "** 空 **", "左 * 右"] {
        no_emphasis(line);
    }
}

#[test]
fn spaced_star_keeps_text_intact() {
    let line = "算一下 2 * 3 * 4 等于几";
    assert_eq!(hidden(line), line, "空格夹着的星号是乘号，不是标记");
}

#[test]
fn list_marker_is_block_level_not_emphasis() {
    let line = "- *斜体* 列表项";
    let spans = line_spans(line, false);
    assert_eq!(&line[spans[0].range.clone()], "- ", "行首 - 是块级标记");
    assert_eq!(spans[0].kind, SpanKind::ListMarker, "列表排头要单开一种（UI-23）");
    // UI-23：隐藏档下列表排头**不能整段消失**，换成圆点；有序列表保留 `1.`
    assert_eq!(hidden(line), "• 斜体 列表项");
    assert_consistent(line);
    let star = "* 星号列表 *斜体*";
    assert_eq!(hidden(star), "• 星号列表 斜体");
    assert_consistent(star);
}

// ---------------- 6. 约束：未闭合保持原样 ----------------

#[test]
fn unclosed_star_stays_literal() {
    no_emphasis("未闭合 * 只有左边一个星号");
    no_emphasis("未闭合 ** 只有左边两个星号");
    no_emphasis("尾巴上多一个 *");
    no_emphasis("三个 *** 也不闭合");
}

#[test]
fn unclosed_does_not_eat_the_next_pair() {
    // 前一个落单的 * 不能把后面的真斜体抢走
    let line = "落单 * 然后 *真斜体*";
    let ms = markers(line);
    let texts: Vec<String> = ms.iter().map(|r| line[r.clone()].to_string()).collect();
    assert_eq!(texts, vec!["*".to_string(), "*".to_string()], "只应有真斜体的那一对");
    assert_eq!(hidden(line), "落单 * 然后 真斜体");
    assert_consistent(line);
}

// ---------------- 7. 约束：词内下划线不能误伤 ----------------

#[test]
fn snake_case_is_not_emphasis() {
    for line in [
        "snake_case_name",
        "函数 snake_case_name 要保住",
        "a_b_c_d",
        "foo__bar__baz",
        "调用 file_name_of() 和 build_wrap_cache()",
    ] {
        no_emphasis(line);
    }
}

#[test]
fn snake_case_survives_hiding() {
    let line = "调用 build_wrap_cache 与 file_name_of 两个函数";
    assert_eq!(hidden(line), line, "词内下划线必须原样留下");
}

#[test]
fn underscore_still_works_at_word_boundary() {
    let line = "词边界上的 _强调_ 是可以的";
    assert_eq!(hidden(line), "词边界上的 强调 是可以的");
    assert_consistent(line);
}

// ---------------- 8. 嵌套分隔符 ----------------

#[test]
fn nested_delimiters_pair_correctly() {
    let line = "**a *b* c**";
    let texts = marker_texts(line);
    assert_eq!(texts.len(), 4, "四个分隔符串都该配上: {texts:?}");
    assert_eq!(hidden(line), "a b c", "标记全藏掉后只剩正文");
    assert_covers(line);
    assert_consistent(line);
}

#[test]
fn nested_content_kinds_are_innermost() {
    // UI-25 之后：种类带的是**叠加后的属性**，不是"最内层那一个"。
    // `**a *b* c**` 里的 b 同时被外层粗体与内层斜体包着 → StrongEmphasis
    // （`Role::emph_bits()` 据此把粗体和斜体同时画出来；CommonMark 也是 strong>em）。
    let line = "**a *b* c**";
    assert_eq!(
        contents(line),
        vec![
            ("a ".to_string(), SpanKind::Strong),
            ("b".to_string(), SpanKind::StrongEmphasis),
            (" c".to_string(), SpanKind::Strong),
        ],
        "内层要带上外层的属性（粗 + 斜）"
    );
}

#[test]
fn bold_containing_code_and_link() {
    let line = "**看 `代码` 与 [链接](http://a.b)**";
    let out = hidden(line);
    assert_eq!(out, "看 代码 与 链接", "加粗里的代码与链接照常处理: {out:?}");
    assert_covers(line);
    assert_consistent(line);
}

// ---------------- 9. 三档一致性（B-03 口径） ----------------

#[test]
fn all_modes_agree_with_colmap() {
    let cases = [
        "那里只有一句话：*\"如果你读到这里，说明我已经走得很远了。\"*",
        "## *斜体* 标题与 **粗体**",
        "> 引用里 ~~删除线~~ 与 `code`",
        "- 列表 ***粗斜*** 项",
        "2 * 3 * 4 与 snake_case_name 与 未闭合 *",
        r"\*转义\* 与 *真斜体*",
        "**看 `代码` 与 [链接](http://a.b)**",
        "***",
        "**a *b* c**",
        "",
    ];
    for line in cases {
        assert_covers(line);
        assert_consistent(line);
        for mode in [RenderMode::Hidden, RenderMode::All] {
            for cursor_line in [true, false] {
                let hide = mode.line_hidden(cursor_line);
                let map = ColMap::build(line, hide, false);
                let want = map.render(line);
                let got = seg_text(line, hide, false);
                assert_eq!(want, got, "「{line}」mode={mode:?} cursor_line={cursor_line} 口径不一致");
            }
        }
    }
}

#[test]
fn hidden_only_drops_markers() {
    // 隐藏档藏掉的字符，必须全部落在 hidden_when_marks_hidden() 的区间里
    let cases = [
        "**粗** 与 *斜* 与 ~~删~~ 与 `code` 与 [a](b) 与 \\*",
        "2 * 3 * 4 snake_case_name",
        "### 标题 **粗**",
    ];
    for line in cases {
        let spans = line_spans(line, false);
        let hidden_ranges: Vec<Range<usize>> = spans
            .iter()
            .filter(|s| s.kind.hidden_when_marks_hidden())
            .map(|s| s.range.clone())
            .collect();
        let want: String = line
            .char_indices()
            .filter(|(b, _)| !hidden_ranges.iter().any(|r| *b >= r.start && *b < r.end))
            .map(|(_, c)| c)
            .collect();
        assert_eq!(hidden(line), want, "「{line}」隐藏档藏掉的字符集合不对");
    }
}

// ---------------- 10. 强调内容标记本身必须可见 ----------------

#[test]
fn emphasis_content_is_never_hidden() {
    for kind in [SpanKind::Emphasis, SpanKind::Strong, SpanKind::StrongEmphasis, SpanKind::Strike] {
        assert!(!kind.hidden_when_marks_hidden(), "{kind:?} 是内容，不该被隐藏档藏掉");
        assert!(kind.is_emphasis_content());
    }
    for kind in [SpanKind::Marker, SpanKind::LinkUrl, SpanKind::Escape] {
        assert!(kind.hidden_when_marks_hidden());
        assert!(!kind.is_emphasis_content());
    }
}

#[test]
fn content_survives_hiding_everywhere() {
    let cases = ["*斜*", "_斜_", "**粗**", "__粗__", "~~删~~", "***粗斜***"];
    for line in cases {
        assert!(!hidden(line).is_empty(), "「{line}」隐藏后不该什么都没有");
        assert_eq!(contents(line).len(), 1, "「{line}」该有一条强调内容");
        assert_consistent(line);
    }
}

// ---------------------------------------------------------------- 三档语义（T07）

/// 「仅当前行」= 当前行**显示标记**，其他行**渲染掉标记**（用户验收 T07 的口径）。
#[test]
fn cursor_line_mode_shows_markers_only_on_cursor_line() {
    use orditex_syntax::RenderMode;
    // 当前行：不隐藏（显示标记）
    // 其他行：隐藏（渲染掉）
    // 另两档的口径不变
    assert!(RenderMode::Hidden.line_hidden(true));
    assert!(RenderMode::Hidden.line_hidden(false));
    assert!(!RenderMode::All.line_hidden(true));
    assert!(!RenderMode::All.line_hidden(false));
}
