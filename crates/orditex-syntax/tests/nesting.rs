//! 叠加格式（UI-25）：`**~~x~~**` 这种嵌套，两个属性必须**同时**在。
//!
//! 用户报："先 `**x**` 再加删除线，结果不对（要么内层不渲染，要么变成 `****x****`）"。
//! 这条用例钉住渲染侧那一半：隐藏标记后的可见文本里不许出现任何标记字符，
//! 且同一段文字的 `Role` 要同时带着粗体和删除线（`Role` 是 `TextFormat` 的唯一来源，
//! 见 `ui/editor.rs::apply_role_style`）。

use orditex_syntax::highlight::{Lang, State};
use orditex_syntax::segments::{render_segments, Role};

fn segs(line: &str, hide: bool) -> Vec<(String, Role)> {
    let mut st = State::default();
    render_segments(line, hide, false, Lang::Markdown, &mut st)
        .into_iter()
        .map(|s| (s.text, s.role))
        .collect()
}

/// 隐藏档下的可见文本
fn visible(line: &str) -> String {
    segs(line, true).into_iter().map(|(t, _)| t).collect()
}

/// 承载可见文字 "x" 的那个片段（隐藏档下只有一个）
fn role_of_x(line: &str) -> Role {
    let v = segs(line, true);
    let mut hits: Vec<Role> = v
        .iter()
        .filter(|(t, _)| t.contains('x'))
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(hits.len(), 1, "{line} 里含 x 的片段应当只有一段，实际 {v:?}");
    hits.pop().unwrap()
}

/// 可见文本里不许残留标记字符
fn assert_no_markers(line: &str) {
    let v = visible(line);
    assert_eq!(v, "x", "{line} 隐藏标记后应当只剩内容，实际 {v:?}");
}

#[test]
fn ui25_bold_inside_strike_keeps_both() {
    assert_no_markers("~~**x**~~");
    let r = role_of_x("~~**x**~~");
    assert!(r.bold(), "外层删除线里的粗体丢了：{r:?}");
    assert!(r.strike(), "粗体外的删除线丢了：{r:?}");
}

#[test]
fn ui25_strike_inside_bold_keeps_both() {
    assert_no_markers("**~~x~~**");
    let r = role_of_x("**~~x~~**");
    assert!(r.bold(), "外层粗体里的粗体丢了：{r:?}");
    assert!(r.strike(), "粗体里的删除线丢了：{r:?}");
}

#[test]
fn ui25_triple_star_is_bold_and_italic() {
    assert_no_markers("***x***");
    let r = role_of_x("***x***");
    assert!(r.bold(), "`***x***` 应当是粗体：{r:?}");
    assert!(r.italic(), "`***x***` 应当是斜体：{r:?}");
}

/// 三层：粗 + 删 + 斜，全部都要在
#[test]
fn ui25_three_levels_stack() {
    assert_no_markers("**~~*x*~~**");
    let r = role_of_x("**~~*x*~~**");
    assert!(r.bold() && r.strike() && r.italic(), "三层只留了一层：{r:?}");
}

/// 全显示档下标记照旧可见（不许为了叠加把标记吞掉）
#[test]
fn ui25_full_mode_still_shows_markers() {
    let t: String = segs("**~~x~~**", false).into_iter().map(|(t, _)| t).collect();
    assert_eq!(t, "**~~x~~**");
}
