//! B 组验收测试（语法与三档）—— docs/16-验收清单-超级列表.md §B，B-01 … B-22。
//!
//! 规矩：一个 ID 一个 `#[test]`，函数名带 ID；断言按清单原文写，不放宽。
//!
//! 偏离说明：
//! - B-18 清单要求「IME 组合中不自动配对」。自动配对的入口是 `pairs::decide(before, after, typed)`，
//!   签名里没有 IME 组合状态；组合态只存在于 `orditex-gui`（`app.ime_preedit` + egui 的 Ime 事件），
//!   本 crate 的测试目标够不到 GUI 事件循环。这条在当前分层下**无法自动化**，
//!   标 `#[ignore]` 并把缺失的护栏写清楚，不算通过。
//! - B-21 清单标 M（手工目视滚动位置）。这里验 headless 能验的那一半：三档 + 光标行变化下，
//!   每个源行内所有 Row 的 `line_byte` 恒等于该行首字节 → 滚动锚点（源行首字节）与档位无关。

use orditex_syntax::block::{is_fence, parse, BlockKind};
use orditex_syntax::colmap::{render_line, ColMap};
use orditex_syntax::highlight::{lex_line, Lang, State, Token};
use orditex_syntax::layout::{hit_test, layout, layout_line};
use orditex_syntax::pairs::{decide, PairAction};
use orditex_syntax::paste::clean_paste;
use orditex_syntax::segments::{render_segments, Role};
use orditex_syntax::span::{line_spans, SpanKind};
use orditex_syntax::RenderMode;

use std::ops::Range;
use std::time::{Duration, Instant};

// ---------------- 公共工具 ----------------

fn lines_of(src: &str) -> Vec<&str> {
    src.split('\n').collect()
}

/// 该行里被三档「隐藏」掉的字节区间（只算 SpanKind::Marker）
fn marker_ranges(line: &str) -> Vec<Range<usize>> {
    line_spans(line, false)
        .into_iter()
        .filter(|s| s.kind.is_marker())
        .map(|s| s.range)
        .collect()
}

fn hit(ranges: &[Range<usize>], byte: usize) -> bool {
    ranges.iter().any(|r| byte >= r.start && byte < r.end)
}

fn seg_text(segs: &[orditex_syntax::segments::Seg]) -> String {
    segs.iter().map(|s| s.text.as_str()).collect()
}

// ---------------- B-01 ----------------

#[test]
fn b01_mode_switch_cursor_does_not_jump() {
    let cases = [
        "## 标题 **粗** `code` 尾",
        "中a文b",
        "- 列表项 与 *斜体*",
        "纯文本 abc 没有标记",
    ];
    for line in cases {
        let hidden = marker_ranges(line);
        for mode in [RenderMode::Hidden, RenderMode::All] {
            for cursor_line in [true, false] {
                let hide = mode.line_hidden(cursor_line);
                let map = ColMap::build(line, hide, false);
                for (byte, _) in line.char_indices() {
                    // 光标落在被隐藏的标记里时，列不可能还原成同一字节（隐藏了就不占宽），
                    // 只对可见字符要求「四种组合都映射回同一字节」。
                    if hide && hit(&hidden, byte) {
                        continue;
                    }
                    let col = map.byte_to_col(byte);
                    let back = map.col_to_byte(col);
                    assert_eq!(
                        back, byte,
                        "「{line}」mode={mode:?} cursor_line={cursor_line} byte={byte} → col={col} → byte={back} 光标跳了"
                    );
                }
            }
        }
    }
}

// ---------------- B-02 ----------------

#[test]
fn b02_cjk_mixed_columns() {
    let line = "中a文b";
    let map = ColMap::build(line, false, false);
    // 中=2 a=1 文=2 b=1 → 列 0 / 2 / 3 / 5，总宽 6
    assert_eq!(map.byte_to_col(0), 0, "中 起始列");
    assert_eq!(map.byte_to_col(3), 2, "a 起始列");
    assert_eq!(map.byte_to_col(4), 3, "文 起始列");
    assert_eq!(map.byte_to_col(7), 5, "b 起始列");
    assert_eq!(map.width(), 6, "总宽");
    assert_eq!(map.col_width_at(0), 2, "中文占 2 列");
    assert_eq!(map.col_width_at(2), 1, "ascii 占 1 列");
    // 反查
    assert_eq!(map.col_to_byte(0), 0);
    assert_eq!(map.col_to_byte(2), 3);
    assert_eq!(map.col_to_byte(3), 4);
    assert_eq!(map.col_to_byte(5), 7);
}

// ---------------- B-03 ----------------

#[test]
fn b03_hidden_round_trip_visible_identity() {
    let line = "### 标题 `code` 与 **粗体** 结尾";
    let hidden = marker_ranges(line);
    let map = ColMap::build(line, true, false);
    let rendered = map.render(line);

    assert_eq!(rendered, "标题 code 与 粗体 结尾", "隐藏档可见文本不对");

    // 可见字符 byte → col → byte 必须恒等
    let mut visible = 0usize;
    for (byte, _) in line.char_indices() {
        if hit(&hidden, byte) {
            continue;
        }
        visible += 1;
        assert_eq!(map.col_to_byte(map.byte_to_col(byte)), byte, "可见字符 byte {byte} 往返不是恒等");
    }
    assert!(visible >= 10, "样本里可见字符太少({visible})，这条没测到东西");

    // 隐藏区间里的光标允许吸附到其后第一个可见字符，但绝不许往前跳
    for r in &hidden {
        assert!(map.col_to_byte(map.byte_to_col(r.start)) >= r.start, "隐藏标记起点被映射到前面去了");
    }

    // 关键跨层一致性：列映射（ColMap）与真正画出去的片段（render_segments）必须算同一段可见文本，
    // 否则 editor.rs 用 layout_line 算列、用 render_segments 画字，光标会偏。
    let mut st = State::default();
    let drawn = seg_text(&render_segments(line, true, false, Lang::Markdown, &mut st));
    assert_eq!(
        drawn, rendered,
        "Hidden 档：render_segments 画出的文本与 ColMap.render 的可见文本不一致，光标列会偏"
    );

    // 链接与转义同样要一致（这两类在三档里最容易漏）
    let link = "见 [文档](https://x.y) 与 \\* 转义";
    let map2 = ColMap::build(link, true, false);
    let mut st2 = State::default();
    let drawn2 = seg_text(&render_segments(link, true, false, Lang::Markdown, &mut st2));
    assert_eq!(
        drawn2,
        map2.render(link),
        "Hidden 档：链接 URL / 转义反斜杠在 ColMap 与 render_segments 之间不一致"
    );
}

// ---------------- B-04 ----------------

#[test]
fn b04_inline_code_with_backtick() {
    // CommonMark 的写法：外层两个反引号包住内含一个反引号的内容
    let line = "``a`b`` 和 `c`";
    let spans = line_spans(line, false);
    let codes: Vec<&str> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::Code)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(codes, vec!["a`b", "c"], "含反引号的行内代码剥离结果不对");

    // 隐藏档应只留代码内容，反引号全剥
    let mut st = State::default();
    let drawn = seg_text(&render_segments(line, true, false, Lang::Markdown, &mut st));
    assert_eq!(drawn, "a`b 和 c", "隐藏档剥离后文本不对");

    // 清单里写的 `a`b`（单反引号包内含反引号）按 CommonMark 不构成合法配对：
    // 第一对 `a` 闭合，剩下 b 与尾部 ` 各自成文本/标记 —— 这里只记录实际行为，不当作期望。
    let odd = "`a`b`";
    let odd_spans = line_spans(odd, false);
    let odd_codes: Vec<&str> = odd_spans
        .iter()
        .filter(|s| s.kind == SpanKind::Code)
        .map(|s| &odd[s.range.clone()])
        .collect();
    eprintln!("[B-04] `a`b` 的实际切分：code={odd_codes:?}（清单写法本身不合法，未作断言）");
}

// ---------------- B-05 ----------------

#[test]
fn b05_table_with_escaped_pipe() {
    // 转义的 \| 不算分隔符：整行只有转义竖线时不是表格行
    let only_escaped = "普通文字 a \\| b";
    assert!(!orditex_syntax::block::looks_like_table(only_escaped), "只有转义竖线的行被当成了表格");
    let blocks = parse(&["普通文字 a \\| b"]);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].kind, BlockKind::Paragraph, "只有转义竖线的行应是段落");

    // 真表格里夹转义竖线：仍是一整块表格，三行不被拆开
    let src = "| 列 A | 列 B \\| 转义 |\n|---|---|\n| 1 | 2 |";
    let rows: Vec<&str> = src.split('\n').collect();
    let tb = parse(&rows);
    assert_eq!(tb.len(), 1, "表格应合成 1 块，实际 {} 块：{:?}", tb.len(), tb.iter().map(|b| &b.kind).collect::<Vec<_>>());
    assert_eq!(tb[0].kind, BlockKind::Table);
    assert_eq!(tb[0].lines, 0..3);
    assert!(orditex_syntax::block::looks_like_table(&rows[0]), "含转义竖线的表格行应仍被判为表格行");

    // 同一处判定的副作用：普通段落里出现一个未转义的竖线，不该整段变表格
    let prose = "这是普通段落 | 里面有个竖线";
    let pb = parse(&[prose]);
    assert_eq!(
        pb[0].kind,
        BlockKind::Paragraph,
        "普通段落含未转义竖线被误判成 {:?}（表格判定只看「有没有未转义 |」）",
        pb[0].kind
    );
}

// ---------------- B-06 ----------------

#[test]
fn b06_nested_block_comment() {
    let mut st = State::default();
    let line = "/* 外层 /* 内层 */ 还在外层 */ let x = 1;";
    let toks = lex_line(Lang::Rust, line, &mut st);
    assert_eq!(st.block_comment, 0, "嵌套块注释未正确闭合，剩余深度 {}", st.block_comment);
    let last = toks.last().expect("应有着色结果");
    let last_text = &line[last.0.clone()];
    assert!(
        toks.iter().any(|(_, t)| *t == Token::Str || *t == Token::Keyword || *t == Token::Num),
        "注释闭合后本行剩下的代码应被正常着色，实际 {:?}",
        toks.iter().map(|(r, t)| (&line[r.clone()], *t)).collect::<Vec<_>>()
    );
    assert!(!last_text.is_empty());

    // 跨行嵌套：内层闭合后仍在注释里
    let mut st2 = State::default();
    lex_line(Lang::Rust, "/* 外层", &mut st2);
    assert_eq!(st2.block_comment, 1);
    lex_line(Lang::Rust, "   /* 内层 */", &mut st2);
    assert_eq!(st2.block_comment, 1, "内层闭合后应仍在外层注释中");
    lex_line(Lang::Rust, "*/ let y = 2;", &mut st2);
    assert_eq!(st2.block_comment, 0, "外层闭合后深度应回到 0");
}

// ---------------- B-07 ----------------

#[test]
fn b07_rust_raw_string_multiline() {
    let mut st = State::default();
    let first = r####"let s = r#"第一行 " 带引号"####;
    let toks = lex_line(Lang::Rust, first, &mut st);
    assert!(st.raw_string > 0, "未闭合的 raw string 应把状态带到下一行");
    assert!(
        toks.iter().any(|(r, t)| *t == Token::Str && first[r.clone()].contains("第一行")),
        "raw string 内容应按字符串着色"
    );

    let second = r####"第二行 结束"#; let y = 2;"####;
    let toks2 = lex_line(Lang::Rust, second, &mut st);
    assert_eq!(st.raw_string, 0, "raw string 应在第二行闭合");
    let first_tok = &toks2[0];
    assert_eq!(first_tok.1, Token::Str, "续行开头仍应是字符串");
    assert!(second[first_tok.0.clone()].contains("第二行"), "续行应吃到闭合的 \"#");
    // 闭合后的代码要恢复正常着色
    assert!(
        toks2.iter().any(|(_, t)| *t == Token::Keyword || *t == Token::Num || *t == Token::Function),
        "raw string 闭合后的代码未恢复着色：{:?}",
        toks2.iter().map(|(r, t)| (&second[r.clone()], *t)).collect::<Vec<_>>()
    );
}

// ---------------- B-08 ----------------

#[test]
fn b08_python_triple_quote_multiline() {
    let mut st = State::default();
    let l1 = "s = \"\"\"第一行";
    lex_line(Lang::Python, l1, &mut st);
    assert_eq!(st.triple_quote, Some(b'"'), "三引号状态未带到下一行");

    let l2 = "第二行 \"\"\" + 42";
    let toks = lex_line(Lang::Python, l2, &mut st);
    assert_eq!(st.triple_quote, None, "三引号应在第二行闭合");
    assert!(toks.iter().any(|(r, t)| *t == Token::Str && l2[r.clone()].contains("第二行")), "续行文本应按字符串着色");
    assert_eq!(toks[0].1, Token::Str, "续行开头仍应是字符串");
    // 字符串必须止于闭合的三引号，后面的代码不能被继续当成字符串
    let close = l2.find("\"\"\"").unwrap() + 3;
    let str_end = toks.iter().filter(|(_, t)| *t == Token::Str).map(|(r, _)| r.end).max().unwrap();
    assert_eq!(str_end, close, "字符串越过了闭合的三引号，状态没真正复位");
    assert!(
        toks.iter().any(|(r, t)| *t == Token::Num && r.start >= close),
        "闭合后的代码没恢复着色：{:?}",
        toks.iter().map(|(r, t)| (&l2[r.clone()], *t)).collect::<Vec<_>>()
    );
}

// ---------------- B-09 ----------------

#[test]
fn b09_footnote_block() {
    let src = "正文引用了脚注[^1]。\n\n[^1]: 这里是脚注正文。";
    let blocks = parse(&lines_of(src));
    let kinds: Vec<&BlockKind> = blocks.iter().map(|b| &b.kind).collect();
    let fn_idx = blocks
        .iter()
        .position(|b| b.kind == BlockKind::Footnote)
        .unwrap_or_else(|| panic!("[^1]: 没被识别成 Footnote，实际块序列 {kinds:?}"));
    assert_eq!(blocks[fn_idx].lines, 2..3, "脚注块的行区间不对");
}

// ---------------- B-10 ----------------

#[test]
fn b10_image_alt_is_link_text() {
    let line = "前面 ![图片说明](pic/a.png) 后面";
    let spans = line_spans(line, false);
    let texts: Vec<&str> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::LinkText)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(texts, vec!["图片说明"], "图片 alt 应作为 LinkText：{:?}", texts);
    // 地址部分应整体归到 LinkUrl（含括号）
    let urls: Vec<&str> = spans
        .iter()
        .filter(|s| s.kind == SpanKind::LinkUrl)
        .map(|s| &line[s.range.clone()])
        .collect();
    assert_eq!(urls, vec!["](pic/a.png)"], "图片地址切分不对：{:?}", urls);
    // 隐藏档应只剩 alt
    let mut st = State::default();
    assert_eq!(
        seg_text(&render_segments(line, true, false, Lang::Markdown, &mut st)),
        "前面 图片说明 后面",
        "隐藏档里图片应只显示 alt"
    );
}

// ---------------- B-11 ----------------

#[test]
fn b11_nested_list_indent_kept() {
    let src = "- 一级\n  - 二级\n    - 三级\n- 回到一级";
    let rows = lines_of(src);
    let blocks = parse(&rows);
    assert_eq!(blocks.len(), 1, "连续列表（含嵌套）应算 1 块，实际 {} 块", blocks.len());
    let BlockKind::ListItem { indent, ordered, task } = &blocks[0].kind else {
        panic!("应是列表块，实际 {:?}", blocks[0].kind);
    };
    assert_eq!(*indent, 0, "首行缩进");
    assert_eq!(*ordered, None);
    assert_eq!(*task, None);
    assert_eq!(blocks[0].lines, 0..4, "嵌套行应留在同一块的行区间内");

    // 嵌套行自身的缩进必须能被如实读出来（整块只有一个 indent 字段，靠行区间回去取）
    for (i, want) in [(1usize, 2usize), (2, 4)] {
        let lead = rows[i].len() - rows[i].trim_start().len();
        assert_eq!(lead, want, "第 {i} 行缩进没保留");
    }
    // 单行块也要如实报缩进
    let only = parse(&["    - 三级"]);
    assert_eq!(
        only[0].kind,
        BlockKind::ListItem { indent: 4, ordered: None, task: None },
        "缩进 4 的列表项 indent 报错了"
    );
}

// ---------------- B-12 ----------------

#[test]
fn b12_task_list_state() {
    let k: Vec<BlockKind> = parse(&lines_of("- [x] 已完成\n- [ ] 未完成"))
        .into_iter()
        .map(|b| b.kind)
        .collect();
    let BlockKind::ListItem { task: Some(true), .. } = k[0] else {
        panic!("- [x] 应识别为 task=Some(true)，实际 {:?}", k[0]);
    };
    // 同一块里的第二行：块只记首行状态，这里再单独解析一次确认 [ ] → false
    let k2 = parse(&["- [ ] 未完成"]);
    let BlockKind::ListItem { task, .. } = k2[0].kind else { panic!() };
    assert_eq!(task, Some(false), "- [ ] 应识别为 task=Some(false)");
    // 大写 X 也算完成
    let k3 = parse(&["- [X] 完成"]);
    let BlockKind::ListItem { task: t3, .. } = k3[0].kind else { panic!() };
    assert_eq!(t3, Some(true), "- [X] 应识别为 task=Some(true)");
}

// ---------------- B-13 ----------------

#[test]
fn b13_soft_wrap_cjk_width() {
    let cases = [("中文测试内容abcdef", 8usize), ("中中中中中中中中中中", 4), ("abc中文def中文ghi", 7)];
    for (line, max_cols) in cases {
        let (rows, map) = layout_line(line, 0, false, false, max_cols);
        assert!(rows.len() >= 2, "「{line}」max={max_cols} 应换行，实际 {} 段", rows.len());
        let mut joined = String::new();
        for r in &rows {
            let w = r.col_end - r.col_start;
            assert!(w <= max_cols, "「{line}」有段宽 {w} 超过 max_cols={max_cols}: {:?}", r.text);
            assert_eq!(r.text.chars().map(orditex_syntax::colmap::char_width).sum::<usize>(), w, "段宽与文本宽度不符: {:?}", r.text);
            assert!(r.byte_start <= r.byte_end);
            joined.push_str(&r.text);
        }
        assert_eq!(joined, map.render(line), "软换行把文字丢了或重排了");
        assert_eq!(rows.last().unwrap().col_end, map.width(), "最后一段的终点应等于总宽");
        // 段首列必须连续
        for i in 1..rows.len() {
            assert_eq!(rows[i].col_start, rows[i - 1].col_end, "第 {i} 段起点与上一段终点不相接");
            assert_eq!(rows[i].byte_start, rows[i - 1].byte_end, "第 {i} 段字节区间不连续");
        }
    }
}

// ---------------- B-14 ----------------

#[test]
fn b14_soft_wrap_hit_test() {
    // ascii：max=3 → 段 abc / def / gh
    let (rows, _) = layout_line("abcdefgh", 0, false, false, 3);
    assert_eq!(rows.len(), 3);
    assert_eq!(hit_test(&rows, 0, 0), 0, "第 0 段第 0 列");
    assert_eq!(hit_test(&rows, 0, 2), 2);
    assert_eq!(hit_test(&rows, 1, 0), 3, "第 1 段段首对应字节 3");
    assert_eq!(hit_test(&rows, 2, 1), 7);
    assert_eq!(hit_test(&rows, 2, 99), 8, "超出段尾应吸附到段尾");

    // CJK：max=2 → 中 / 文 / ab / c
    let (rows2, _) = layout_line("中文abc", 0, false, false, 2);
    assert_eq!(rows2.len(), 4, "实际段数 {}", rows2.len());
    assert_eq!(hit_test(&rows2, 1, 0), 3, "「文」段首字节应为 3");
    assert_eq!(hit_test(&rows2, 0, 1), 0, "落在全角字符中间应吸附到字符起点");
    assert_eq!(hit_test(&rows2, 2, 1), 7, "「ab」段第 1 列应是 b");
    assert_eq!(hit_test(&rows2, 3, 0), 8, "「c」段段首字节应为 8（中0-3 文3-6 a6 b7 c8）");

    // y 越界 → 文末
    assert_eq!(hit_test(&rows2, 99, 0), 9, "行号越界应返回末段结尾字节（「中文abc」共 9 字节）");
}

// ---------------- B-15 ----------------

#[test]
fn b15_long_line_wrap() {
    // 清单：100 万字符单行软换行「不卡死」。这里验两件事：
    // 1) 真的不卡（无护栏的话最容易出现的是 O(n²)：每段都从头扫）；
    // 2) 换行结果正确（每段不超宽、拼回去等于原文）。
    let wide = "中".repeat(1_000_000);
    let t = Instant::now();
    let (rows, map) = layout_line(&wide, 0, false, false, 80);
    let dt = t.elapsed();
    eprintln!(
        "[B-15] 100 万全角字符 max_cols=80: {dt:?}, 段数 {}, 总宽 {}",
        rows.len(),
        map.width()
    );
    assert_eq!(map.width(), 2_000_000, "全角字符总宽应为 2 倍字符数");
    assert_eq!(rows.len(), 2_000_000usize.div_ceil(80), "段数不对");
    for r in &rows {
        assert!(r.col_end - r.col_start <= 80, "有段超宽: {:?}..{:?}", r.col_start, r.col_end);
    }
    assert!(dt < Duration::from_secs(2), "100 万字符单行软换行 {dt:?} 超过 2s（无护栏）");

    // 命中测试同样不能退化成全行扫描到卡住
    let t = Instant::now();
    let last = rows.len() - 1;
    let at = hit_test(&rows, last, 0);
    let hit_dt = t.elapsed();
    eprintln!("[B-15] 末段 hit_test: {hit_dt:?} byte={at}");
    // 末段段首 = (段数-1) × 每段 40 个全角字 × 3 字节
    assert_eq!(at, (rows.len() - 1) * 40 * 3, "末段段首字节不对");
    assert!(hit_dt < Duration::from_millis(500), "hit_test {hit_dt:?} 太慢");

    // 带大量标记的超长行：隐藏档要判定「该字节是否落在某个标记区间内」，
    // 这里最容易退化成 O(字符数 × 标记数)。用 4 倍规模看增长倍数（线性 ≈4，平方 ≈16）。
    let run = |reps: usize| {
        let s = "**粗**文本".repeat(reps);
        let t = Instant::now();
        let (r, _m) = layout_line(&s, 0, true, false, 80);
        eprintln!("[B-15] 隐藏档 {} 字符 / {} 个标记: {:?}（{} 段）", s.chars().count(), reps * 2, t.elapsed(), r.len());
        (t.elapsed(), s.chars().count())
    };
    let (t_small, n_small) = run(2_500);
    let (t_big, n_big) = run(10_000);
    let ratio = t_big.as_secs_f64() / t_small.as_secs_f64().max(1e-9);
    let size_ratio = n_big as f64 / n_small as f64;
    eprintln!("[B-15] 规模 ×{size_ratio:.1} → 耗时 ×{ratio:.1}（线性应≈{size_ratio:.1}，平方会到 {:.0}）", size_ratio * size_ratio);
    assert!(
        ratio < size_ratio * 2.0,
        "带标记的超长行耗时随规模超线性增长（规模 ×{size_ratio:.1}，耗时 ×{ratio:.1}）：{t_small:?} → {t_big:?}，隐藏档判定是 O(字符数×标记数)"
    );
}

// ---------------- B-16 ----------------

#[test]
fn b16_auto_pair_centered() {
    assert_eq!(decide("", "", '('), PairAction::Insert('(', ')'), "输入 ( 应补成 ()");
    assert_eq!(decide("abc", "", '['), PairAction::Insert('[', ']'));
    assert_eq!(decide("", "", '{'), PairAction::Insert('{', '}'));
    assert_eq!(decide("中文", "", '*'), PairAction::Insert('*', '*'), "单个 * 应补成 **");
    // 光标居中 = 返回的是「插入一对」，由调用方把光标放在两者之间；这里能验的是右侧字符正确
    let PairAction::Insert(left, right) = decide("x = ", "", '(') else { panic!("应为成对插入") };
    assert_eq!((left, right), ('(', ')'));
    // 普通字符不配对
    assert_eq!(decide("", "", 'a'), PairAction::None);
}

// ---------------- B-17 ----------------

#[test]
fn b17_skip_existing_closer() {
    assert_eq!(decide("", ")", ')'), PairAction::Skip, "右侧已有 ) 时不该再插一个");
    assert_eq!(decide("abc", ")", ')'), PairAction::Skip);
    assert_eq!(decide("[链接](", ")", ')'), PairAction::Skip);
    assert_eq!(decide("**粗", "**", '*'), PairAction::Skip, "右侧已有 ** 时应跳过");
    assert_eq!(decide("", "abc", ')'), PairAction::None, "右侧不是 ) 时应原样插入");
}

// ---------------- B-18 ----------------

#[test]
#[ignore = "本 crate 够不到：pairs::decide(before, after, typed) 无 IME 组合状态入参，组合态只在 orditex-gui 的事件流里"]
fn b18_ime_composition_no_auto_pair() {
    // 清单期望：IME 组合中（有 preedit）输入不该触发自动配对。
    //
    // 现状（审计 orditex-gui 得来，本 crate 无法断言）：
    // - 自动配对唯一入口 `app.rs:171 insert_typed()` → `pairs::decide(&before, &after, first)`，
    //   签名没有「是否正在组合」这一维；
    // - `editor.rs:1117`：`Event::Text(s) => insert_typed(&s)`，该分支不检查 `app.ime_preedit`；
    // - `editor.rs:1124-1128`：Preedit 只写 `app.ime_preedit`（只画不插），ImeEvent::Commit 才 insert_typed。
    // 所以「组合中不配对」目前是**靠 preedit 不落文本偶然成立的**，不是有护栏；
    // 一旦某个平台在 preedit 期间也发 Text 事件（Zed #37400 就是这类），就会立刻补括号。
    //
    // 要让它可测，需要：`decide_with_composing(before, after, typed, composing: bool)`，
    // 或在 insert_typed 入口加 `if !self.ime_preedit.is_empty() { insert_text(text); return; }`。
    panic!("B-18 缺护栏：自动配对不感知 IME 组合状态（decide 无 composing 入参，Event::Text 不查 ime_preedit）");
}

// ---------------- B-19 ----------------

#[test]
fn b19_paste_html_to_markdown() {
    assert_eq!(clean_paste("<b>粗</b>"), "**粗**", "<b> 应转成 **…**");
    assert_eq!(clean_paste("<b>粗</b>和<i>斜</i>"), "**粗**和*斜*");
    assert_eq!(clean_paste("<strong>强</strong>"), "**强**");
    assert_eq!(clean_paste("<code>x</code>"), "`x`");
    assert_eq!(clean_paste("<h2>标题</h2>"), "## 标题");
    assert_eq!(clean_paste("<a href=\"https://x.y\">文档</a>"), "[文档](https://x.y)");
    assert_eq!(clean_paste("<span style=\"color:red\">红</span>"), "红", "字体颜色必须丢弃");
    // 非 HTML 原样（只统一换行）
    assert_eq!(clean_paste("a\r\nb"), "a\nb");
}

// ---------------- B-20 ----------------

#[test]
fn b20_paste_with_script_tag() {
    let out = clean_paste("<p>前</p><script>alert('x')</script><p>后</p>");
    eprintln!("[B-20] 实际输出: {out:?}");
    assert!(!out.to_lowercase().contains("<script"), "脚本标签被原样输出");
    assert!(!out.to_lowercase().contains("</script"), "脚本闭合标签被原样输出");
    // 清单原文只说「不原样输出」；按这条的安全语义，脚本整段（含正文）都不该进文档。
    // 断言写成「正文也不能进」—— 实现若只剥标签、把正文留下，就是真的把可执行内容搬进了文档。
    assert!(
        !out.contains("alert"),
        "只剥掉了 <script> 标签，脚本正文仍被塞进文档：{out:?}"
    );
}

// ---------------- B-21 ----------------

#[test]
fn b21_mode_switch_keeps_anchor_line() {
    // 清单标 M（手工看滚动位置）。headless 能验的一半：三档 × 光标行变化时，
    // 同一源行的所有 Row 的 line_byte 必须恒等于该行首字节 —— GUI 才能按「源行」还原滚动位置。
    let src = "## 标题\n\n- 列表 **粗体** 项\n\n```rust\nlet x = 1;\n```\n\n普通段落 中文 abc\n";
    let lines: Vec<&str> = src.split('\n').collect();
    let mut offsets = Vec::with_capacity(lines.len());
    let mut acc = 0usize;
    for l in &lines {
        offsets.push(acc);
        acc += l.len() + 1;
    }

    let fence_flags: Vec<bool> = {
        let mut inside = false;
        lines
            .iter()
            .map(|l| {
                if is_fence(l) {
                    inside = !inside;
                    true
                } else {
                    inside
                }
            })
            .collect()
    };

    for mode in [RenderMode::Hidden, RenderMode::All] {
        for cursor in [0usize, 3, 8] {
            // 光标行变了 → CursorLine 档该行的标记显隐变了 → 行宽/段数变了
            let laid = layout(
                &lines,
                |i| mode.line_hidden(i == cursor),
                |i| fence_flags[i],
                24,
            );
            assert_eq!(laid.len(), lines.len());
            for (i, (rows, map)) in laid.iter().enumerate() {
                assert!(!rows.is_empty(), "mode={mode:?} 第 {i} 行没有 Row");
                for r in rows {
                    assert_eq!(
                        r.line_byte, offsets[i],
                        "mode={mode:?} cursor={cursor} 第 {i} 行的 Row.line_byte 不是该行首，滚动锚点会漂"
                    );
                }
                assert_eq!(rows[0].col_start, 0, "mode={mode:?} 第 {i} 行首段应从第 0 列起");
                assert_eq!(rows.last().unwrap().col_end, map.width(), "mode={mode:?} 第 {i} 行末段未到总宽");
            }
        }
    }
}

// ---------------- B-22 ----------------

#[test]
fn b22_no_inline_parse_inside_fence() {
    let line = "let s = \"**不该加粗** 和 `不该变码`\";";
    // 1) 列映射：围栏内整行可见，宽度等于原行
    let map = ColMap::build(line, true, true);
    assert_eq!(map.render(line), line, "围栏内不该隐藏任何标记");
    let want_width: usize = line.chars().map(orditex_syntax::colmap::char_width).sum();
    assert_eq!(map.width(), want_width, "围栏内显示宽度应等于原文显示宽度（不做任何隐藏）");
    // 2) 渲染片段：围栏内不该出现 Marker 角色，文本必须与原行一致
    let mut st = State::default();
    let segs = render_segments(line, true, true, Lang::Rust, &mut st);
    assert!(
        segs.iter().all(|s| s.role != Role::Marker && s.role != Role::Link),
        "围栏内出现了 Markdown 标记角色: {:?}",
        segs.iter().map(|s| (s.text.as_str(), s.role)).collect::<Vec<_>>()
    );
    assert_eq!(seg_text(&segs), line, "围栏内渲染文本被改动了");
    // 3) 围栏内也不该按 Markdown 行内规则切 span
    let spans = line_spans(line, true);
    assert_eq!(spans.len(), 1, "围栏内应是单个 Code span");
    assert_eq!(spans[0].kind, SpanKind::Code);
    // 4) 对照：同一行在围栏外的隐藏档会把 ** 和反引号藏掉
    let (out_text, out_map) = render_line(line, true, false);
    assert_ne!(out_text, line, "围栏外应该会隐藏标记（对照组）");
    assert!(out_map.width() < map.width());
}