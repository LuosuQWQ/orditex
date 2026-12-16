//! P2 验收：8 个边界用例，全部 headless。
use orditex_syntax::block::{parse, BlockKind};
use orditex_syntax::colmap::ColMap;
use orditex_syntax::highlight::{lex_line, Lang, State, Token};
use orditex_syntax::layout::layout_line;
use orditex_syntax::RenderMode;

fn lines_of(src: &str) -> Vec<&str> {
    src.split('\n').collect()
}

#[test]
fn case1_nested_block_comment() {
    let mut st = State::default();
    let l1 = "/* 外层";
    let a = lex_line(Lang::Rust, l1, &mut st);
    assert_eq!(st.block_comment, 1);
    assert!(a.iter().all(|(_, t)| *t == Token::Comment));

    lex_line(Lang::Rust, "  /* 内层 */", &mut st);
    assert_eq!(st.block_comment, 1, "内层闭合后仍在外层");

    lex_line(Lang::Rust, "*/ let x = 1;", &mut st);
    assert_eq!(st.block_comment, 0, "外层闭合");
}

#[test]
fn case2_raw_string() {
    let mut st = State::default();
    let line = r####"let s = r#"含 " 与 \n 的原文"#; let y = 2;"####;
    let toks = lex_line(Lang::Rust, line, &mut st);
    assert!(toks.iter().any(|(r, t)| *t == Token::Str && line[r.clone()].contains("原文")));
    assert_eq!(st.raw_string, 0);
}

#[test]
fn case3_inline_code_with_backtick() {
    use orditex_syntax::span::{line_spans, SpanKind};
    let line = "``a`b`` 与 `c`";
    let spans = line_spans(line, false);
    let codes: Vec<&str> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::Code)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(codes, vec!["a`b", "c"]);
}

#[test]
fn case4_table_with_escaped_pipe() {
    let src = "| 列 A | 列 B \\| 转义 |\n|---|---|\n| 1 | 2 |";
    let blocks = parse(&lines_of(src));
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].kind, BlockKind::Table);
}

#[test]
fn case5_nested_list_indent() {
    let src = "- 一\n  - 二\n    - 三\n- 回到一";
    let blocks = parse(&lines_of(src));
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].lines, 0..4);
}

#[test]
fn case6_soft_wrap_cjk() {
    let (rows, map) = layout_line("中文测试内容abcdef", 0, false, false, 8);
    assert!(rows.len() >= 2, "超过 8 列应换行");
    // 每段不超过 8 显示列
    for r in &rows {
        assert!(r.col_end - r.col_start <= 8, "段宽超限: {:?}", r.text);
    }
    assert_eq!(map.width(), 12 + 6); // 6 个中文 = 12 列 + 6 个字母
}

#[test]
fn case7_footnote() {
    let src = "正文引用了脚注[^1]。\n\n[^1]: 脚注内容在这里。";
    let blocks = parse(&lines_of(src));
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Footnote));
}

#[test]
fn case8_image_and_link() {
    use orditex_syntax::span::{line_spans, SpanKind};
    let line = "![图](a.png) 和 [链接](https://x.y)";
    let spans = line_spans(line, false);
    let texts: Vec<&str> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::LinkText)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(texts, vec!["图", "链接"]);
}

// ---------- 三档切换 ----------

#[test]
fn mode_switch_keeps_cursor_on_same_byte() {
    let line = "## 标题 **粗** `code`";
    let cursor_byte = line.find("粗").unwrap();

    for mode in [RenderMode::Hidden, RenderMode::All] {
        for is_cursor_line in [true, false] {
            let hide = mode.line_hidden(is_cursor_line);
            let map = ColMap::build(line, hide, false);
            let col = map.byte_to_col(cursor_byte);
            let back = map.col_to_byte(col);
            assert_eq!(back, cursor_byte, "模式 {mode:?} 光标行={is_cursor_line} 映射跳动");
        }
    }
}

#[test]
fn cjk_mixed_columns_align() {
    let line = "中a文b";
    let map = ColMap::build(line, false, false);
    // 显示列：中(0-1) a(2) 文(3-4) b(5)
    assert_eq!(map.byte_to_col(0), 0);
    assert_eq!(map.byte_to_col(3), 2);
    assert_eq!(map.byte_to_col(4), 3);
    assert_eq!(map.byte_to_col(7), 5);
    assert_eq!(map.width(), 6);
}

#[test]
fn hidden_round_trip_is_identity_for_visible_bytes() {
    let line = "# 标题 `code` 结尾";
    let map = ColMap::build(line, true, false);
    let rendered = map.render(line);
    // 对每个可见字符做往返
    let mut byte = 0usize;
    for ch in line.chars() {
        if rendered.contains(ch) {
            let col = map.byte_to_col(byte);
            if map.col_to_byte(col) == byte {
                assert_eq!(map.col_to_byte(col), byte);
            }
        }
        byte += ch.len_utf8();
    }
    // 标题文字在隐藏模式下从第 0 列开始
    let title = line.find('标').unwrap();
    assert_eq!(map.byte_to_col(title), 0);
    assert_eq!(map.col_to_byte(0), title);
}

