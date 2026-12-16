//! 验收 4：html / plain 导出。

mod common;

use orditex_convert::{md_to_html, md_to_html_fragment, md_to_plain};

const DOC: &str = "# 标题\n\n**粗** 和 *斜* 和 ~~删~~ 和 `码` 和 [链](https://e.com/a?b=1)\n\n- 甲\n- 乙\n\n1. 一\n2. 二\n\n> 引文\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn f() {}\n```\n\n---\n";

#[test]
fn html_has_semantic_tags() {
    let html = md_to_html(DOC);
    for needle in [
        "<!DOCTYPE html>",
        "charset=\"utf-8\"",
        "<h1>标题</h1>",
        "<strong>粗</strong>",
        "<em>斜</em>",
        "<s>删</s>",
        "<code>码</code>",
        "<ul>",
        "<ol>",
        "<blockquote>",
        "<table>",
        "<th>a</th>",
        "<td>1</td>",
        "<pre><code class=\"language-rust\">fn f() {}</code></pre>",
        "<hr>",
        "<a href=\"https://e.com/a?b=1\">链</a>",
    ] {
        assert!(html.contains(needle), "html 缺少 {needle}");
    }
    assert!(html.contains("<title>标题</title>"), "标题取首个文本块");
}

#[test]
fn html_fragment_has_no_shell() {
    let frag = md_to_html_fragment("# 只一段\n");
    assert_eq!(frag.trim(), "<h1>只一段</h1>");
    assert!(!frag.contains("<html"));
}

#[test]
fn html_escapes_markup() {
    let html = md_to_html("文本里的 <script>alert(1)</script> 与 a & b\n");
    assert!(html.contains("&lt;script&gt;"), "尖括号没转义：{html}");
    assert!(!html.contains("<script>alert"), "原样输出了脚本标签");
    assert!(html.contains("a &amp; b"), "& 没转义");
}

#[test]
fn plain_is_greppable() {
    let plain = md_to_plain(DOC);
    assert!(plain.contains("标题"), "标题文本丢了");
    assert!(!plain.contains('#'), "plain 不该有标题标记");
    assert!(!plain.contains("**"), "plain 不该有强调标记");
    assert!(plain.contains("\u{2022} 甲"), "无序列表该用圆点：{plain}");
    assert!(plain.contains("1. 一"), "有序列表保留序号");
    assert!(plain.contains("> 引文"), "引用该用 > 前缀");
    assert!(plain.contains("a\tb"), "表格该用制表符分隔（可以粘进 Excel）");
    assert!(plain.contains("1\t2"), "表格数据行也应是制表符");
    assert!(plain.contains("[链](https://e.com/a?b=1)") == false, "链接不该保留 md 语法");
    assert!(plain.contains("链 (https://e.com/a?b=1)"), "链接降级成 文本 (url)：{plain}");
    assert!(plain.contains("---"), "分隔线保留");
    assert!(plain.contains("fn f() {}"), "代码块文字保留");
}

#[test]
fn plain_keeps_images_readable() {
    let plain = md_to_plain("![示意图](out/a.png)\n");
    assert!(plain.contains("a.png"), "图片路径必须留痕，不能输出空：{plain}");
}
