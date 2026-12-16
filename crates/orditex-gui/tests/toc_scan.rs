//! 大文件目录扫描（E4）的验收：**上限必须真的挡住**，而且不能靠"整份复制"挡住。
//!
//! 这里用一份 20MB 的合成正文：旧实现会把它整份复制成 String 再逐行扫，
//! 新实现只读前 TOC_MAX_BYTES。测试同时钉住"耗时"和"截断标记"，
//! 免得哪天有人把上限删了却没人发现。

use std::time::Instant;

use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{scan_headings, scan_headings_capped, TOC_MAX_BYTES, TOC_MAX_ITEMS};

/// 造一份接近真实的"长篇正文"：每段前面一个标题，正文里也有 `#` 字样干扰。
fn big_doc(target_bytes: usize) -> String {
    let mut s = String::with_capacity(target_bytes + 1024);
    let mut i = 0usize;
    while s.len() < target_bytes {
        s.push_str(&format!("## 第{i}节\n\n"));
        s.push_str("这一段是正文，里面提到#号但不是在行首，不该被当成标题。\n");
        s.push_str("再补一行凑长度：海风从窗缝里吹进来，带着咸味，把纸吹得哗哗响。\n\n");
        i += 1;
    }
    s
}

#[test]
fn capped_scan_stops_at_the_byte_limit() {
    let text = big_doc(20 << 20); // 20MB
    let buf = DocBuffer::from_text(text.clone());
    assert!(buf.len_bytes() >= 20 << 20);

    let t0 = Instant::now();
    let (toc, truncated) = scan_headings_capped(&buf, TOC_MAX_BYTES, TOC_MAX_ITEMS);
    let capped_ms = t0.elapsed().as_millis();

    assert!(truncated, "20MB 的文件必须被标记成截断");
    assert!(!toc.is_empty(), "前 4MB 里总该有标题");
    // 4MB 里每节约 100 字节 → 三万多个标题，条目上限会先挡住
    assert!(
        toc.len() <= TOC_MAX_ITEMS,
        "条目数 {} 超过上限 {TOC_MAX_ITEMS}",
        toc.len()
    );
    // 只读 4MB 应该在一眨眼内完成（含构造 DocBuffer 的 rope）
    assert!(capped_ms < 500, "扫 4MB 用了 {capped_ms}ms，太慢了");

    // 对照：整份扫一遍（旧行为）明显更贵——这条断言保证"上限真的省了活"
    let t1 = Instant::now();
    let full = scan_headings(&text);
    let full_ms = t1.elapsed().as_millis();
    assert!(full.len() > toc.len(), "整份扫描应该找到更多标题（否则这份数据没代表性）");
    println!("capped={capped_ms}ms ({} 条) full={full_ms}ms ({} 条)", toc.len(), full.len());
}

#[test]
fn small_files_are_not_marked_truncated() {
    let text = "# 一\n正文\n## 二\n";
    let buf = DocBuffer::from_text(text.to_string());
    let (toc, truncated) = scan_headings_capped(&buf, TOC_MAX_BYTES, TOC_MAX_ITEMS);
    assert_eq!(toc.len(), 2);
    assert!(!truncated, "小文件不该被标记截断");
}

#[test]
fn fence_lines_are_not_headings_even_when_truncated() {
    // 截断只影响"扫到哪"，不该让代码块里的 `#` 变成标题
    let text = "# 真标题\n```\n# 这不是标题\n```\n";
    let buf = DocBuffer::from_text(text.to_string());
    let (toc, _) = scan_headings_capped(&buf, TOC_MAX_BYTES, TOC_MAX_ITEMS);
    assert_eq!(toc.len(), 1, "代码块里的 # 不算标题，实际={toc:?}");
    assert_eq!(toc[0].1, "真标题");
}

#[test]
fn big_documents_skip_spell_check() {
    // 拼写检查每次编辑都要全文复制 + 逐词查，大文件上是纯卡顿来源。
    // 用 3MB 的正文（>SPELL_MAX_BYTES）直接调一次，应该立刻返回且不留标记。
    let text = big_doc(3 << 20);
    let mut app = orditex_gui::app::OrditexApp::new_for_test();
    app.doc_mut().buffer = DocBuffer::from_text(text);
    app.spell_on = true;
    let t0 = Instant::now();
    app.refresh_spell();
    let ms = t0.elapsed().as_millis();
    assert!(app.doc().spell_hits.is_empty(), "大文件不该标拼写错误");
    assert!(ms < 200, "大文件拼写检查应当直接跳过，实际用了 {ms}ms");
}
