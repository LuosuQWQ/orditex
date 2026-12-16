//! 项目级搜索的**纯逻辑**验收（不启 GUI）。
//!
//! 面板里的键盘交互走 headless.rs；这里钉住"扫哪些文件、命中位置算得对不对、
//! 正则报错会不会冒泡"——这几处错了，用户看到的就是"搜不到"或"点进去跳到别处"。

use std::path::{Path, PathBuf};

use orditex_gui::ui::project_search::{preview_of, search, MAX_HITS};

fn wd(tag: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join(tag);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(p, text).unwrap();
}

#[test]
fn literal_search_reports_line_col_and_offset() {
    let dir = wd("ps-literal");
    write(&dir, "a.md", "第一行\n海风从窗缝里吹进来\n第三行窗缝\n");
    let out = search(&dir, "窗缝", false, false).unwrap();
    assert_eq!(out.hits.len(), 2, "应找到两处");
    assert_eq!(out.files, 1);
    let h = &out.hits[0];
    assert_eq!(h.rel, "a.md");
    assert_eq!(h.line, 2, "第一处在第 2 行");
    assert_eq!(h.col, 4, "行内第 4 个字符（1 起，按字符不按字节）");
    // 偏移必须真的指向那两个字，否则点进去会跳错地方
    let text = std::fs::read_to_string(dir.join("a.md")).unwrap();
    assert_eq!(&text[h.offset..h.offset + h.len], "窗缝");
    assert!(h.preview.contains("窗缝"));
}

#[test]
fn regex_search_works_and_bad_regex_is_an_error() {
    let dir = wd("ps-regex");
    write(&dir, "book.md", "第1章 起\n第22章 承\n无关行\n");
    let ok = search(&dir, r"第\d+章", true, false).unwrap();
    assert_eq!(ok.hits.len(), 2);
    assert!(ok.hits[1].preview.starts_with("第22章"));

    let err = search(&dir, r"第(\d+章", true, false).unwrap_err();
    assert!(!err.is_empty(), "语法错误要能冒上来给面板显示");
}

#[test]
fn literal_mode_does_not_treat_metachars_as_regex() {
    let dir = wd("ps-literal-meta");
    write(&dir, "code.md", "调用 foo(1) 然后 foo(2)\n");
    // 字面量模式：括号就是括号，不该报语法错，也不该按正则匹配
    let out = search(&dir, "foo(1)", false, false).unwrap();
    assert_eq!(out.hits.len(), 1);
}

#[test]
fn case_sensitivity_switch_works() {
    let dir = wd("ps-case");
    write(&dir, "en.md", "Alpha and alpha\n");
    let insensitive = search(&dir, "alpha", false, false).unwrap();
    assert_eq!(insensitive.hits.len(), 2);
    let sensitive = search(&dir, "alpha", false, true).unwrap();
    assert_eq!(sensitive.hits.len(), 1);
}

#[test]
fn hidden_and_build_dirs_are_skipped() {
    let dir = wd("ps-skip");
    write(&dir, "keep.md", "命中\n");
    write(&dir, ".git/hidden.md", "命中\n");
    write(&dir, "target/build.md", "命中\n");
    let out = search(&dir, "命中", false, false).unwrap();
    assert_eq!(out.hits.len(), 1, "只该搜到 keep.md");
    assert_eq!(out.hits[0].rel.replace('\\', "/"), "keep.md");
}

#[test]
fn results_are_sorted_by_file_then_offset() {
    let dir = wd("ps-sort");
    write(&dir, "b.md", "x1\nx2\n");
    write(&dir, "a.md", "x3\n");
    let out = search(&dir, "x", false, false).unwrap();
    let rels: Vec<String> = out.hits.iter().map(|h| h.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "b.md", "b.md"]);
    assert!(out.hits[1].offset < out.hits[2].offset);
}

#[test]
fn hit_cap_marks_truncated() {
    let dir = wd("ps-cap");
    // 造一份正好超过上限的正文：一行一个命中
    let mut text = String::new();
    for i in 0..(MAX_HITS + 20) {
        text.push_str(&format!("z{i}\n"));
    }
    write(&dir, "many.md", &text);
    let out = search(&dir, "z", false, false).unwrap();
    assert_eq!(out.hits.len(), MAX_HITS);
    assert!(out.truncated, "截断了就要说清楚，不能假装搜全了");
}

#[test]
fn long_line_preview_keeps_hit_inside() {
    let line = format!("{}NEEDLE{}", "前".repeat(300), "后".repeat(300));
    let hit_start = "前".repeat(300).len();
    let p = preview_of(&line, hit_start, hit_start + "NEEDLE".len());
    assert!(p.contains("NEEDLE"), "预览里必须还能看到命中：{p}");
    assert!(p.chars().count() <= 122, "预览要裁到窗口大小：{}", p.chars().count());
}

#[test]
fn empty_query_returns_nothing_instead_of_everything() {
    let dir = wd("ps-empty");
    write(&dir, "a.md", "随便\n");
    let out = search(&dir, "", false, false).unwrap();
    assert!(out.hits.is_empty(), "空查询不该匹配全文（否则一打开面板就满屏结果）");
}
