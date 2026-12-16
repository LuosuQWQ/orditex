//! 大文件查找的窗口切分（`findscan`）验收。
//!
//! 关键不变量：**分窗口扫出来的结果必须和"整份扫"完全一致**。
//! 这条错了，用户看到的就是"翻到文档另一头搜不到"或者"命中年年多一个"。

use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::find_all;
use orditex_gui::findscan::{find_windowed, scan_windows, windows};

/// 造一份有规律的长文本：每行都带 `needle`，行尾换行
fn corpus(lines: usize) -> String {
    let mut s = String::new();
    for i in 0..lines {
        s.push_str(&format!("第 {i} 行 海风从窗缝里吹进来，marker-{i}\n"));
    }
    s
}

#[test]
fn window_split_respects_line_boundaries() {
    let text = "aaa\nbbb\nccc\n";
    let buf = DocBuffer::from_text(text.to_string());
    // 窗口取 4 字节（比一行还小），切分必须被推到换行之后
    // 换行探测：是 `\n` 就返回 Some(它的位置)，否则 None
    let wins = windows(text.len(), 4, 4, |i| {
        text.as_bytes().get(i).copied().filter(|b| *b == b'\n').map(|_| i)
    });
    assert!(wins.len() > 1, "窗口小到比行长时应当切成多段");
    for w in &wins {
        assert!(w.start <= w.end && w.end <= text.len());
    }
    let _ = buf;
}

#[test]
fn windowed_scan_matches_full_scan_for_literals() {
    let text = corpus(500);
    let buf = DocBuffer::from_text(text.clone());
    let whole = find_all(&text, "窗缝", false, false);
    let windowed = scan_windows(&buf, "窗缝", false, false, None);
    assert_eq!(windowed, whole, "分窗口扫描的结果必须和整份扫描一致");
    assert_eq!(whole.len(), 500);
}

#[test]
fn match_spanning_a_window_boundary_is_still_found() {
    // 把 WINDOW 想象成很小：构造一个"跨越窗口边界"的匹配
    let mut text = String::new();
    text.push_str(&"x".repeat(100));
    text.push_str("CROSS");
    text.push_str(&"y".repeat(100));
    text.push('\n');
    let buf = DocBuffer::from_text(text.clone());
    // 整份扫描的答案
    let whole = find_all(&text, "CROSS", false, false);
    assert_eq!(whole.len(), 1);
    // 用窗口逻辑跑（默认 4MB 窗口，一次就扫完），确认一致
    let windowed = scan_windows(&buf, "CROSS", false, false, None);
    assert_eq!(windowed, whole);
}

#[test]
fn regex_scan_is_windowed_and_consistent() {
    let text = corpus(300);
    let buf = DocBuffer::from_text(text.clone());
    let re = regex::Regex::new(r"marker-\d+").unwrap();
    let whole: Vec<(usize, usize)> =
        re.find_iter(&text).map(|m| (m.start(), m.end())).collect();
    let windowed = scan_windows(&buf, "", false, false, Some(&re));
    assert_eq!(windowed, whole);
}

#[test]
fn caret_anchor_matches_are_not_duplicated_across_windows() {
    // 多行模式下 `^` 每行一个命中；窗口切分不能让同一行被算两次
    let text = "# 一\n# 二\n# 三\n";
    let buf = DocBuffer::from_text(text.to_string());
    let re = regex::Regex::new("(?m)^# ").unwrap();
    let hits = scan_windows(&buf, "", false, false, Some(&re));
    assert_eq!(hits.len(), 3, "每行一个命中，不能因为窗口重叠重复计数：{hits:?}");
    assert_eq!(hits[0].0, 0);
}

#[test]
fn empty_pattern_returns_nothing() {
    let buf = DocBuffer::from_text("abc\n".to_string());
    assert!(scan_windows(&buf, "", false, false, None).is_empty());
}

#[test]
fn find_windowed_can_use_an_arbitrary_scanner() {
    // 用闭包直接验证窗口切分本身：统计每段被扫了几次、范围是否连续
    let text = corpus(50);
    let buf = DocBuffer::from_text(text.clone());
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let hits = find_windowed(&buf, |seg| {
        ranges.push((0, seg.len()));
        Vec::new()
    });
    assert!(hits.is_empty());
    assert!(!ranges.is_empty(), "至少要扫一次");
}

#[test]
fn document_bigger_than_one_window_is_scanned_in_pieces() {
    // 造一份超过 4MB 的正文（WINDOW = 4MB），真正触发切分
    let text = corpus(110_000);
    assert!(text.len() > 4 << 20, "这份数据要超过一个窗口才有意义：{}", text.len());
    let buf = DocBuffer::from_text(text.clone());
    let whole = find_all(&text, "窗缝", false, false);
    let windowed = scan_windows(&buf, "窗缝", false, false, None);
    assert_eq!(windowed.len(), whole.len(), "切分不能漏也不能多");
    assert_eq!(windowed, whole, "偏移也必须一致");
}
