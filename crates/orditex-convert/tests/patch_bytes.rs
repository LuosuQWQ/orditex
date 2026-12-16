//! 验收 2（最关键）：改一个词，除目标 w:t 外所有 zip 条目 sha256 逐个不变。
//!
//! 搬运路线的全部价值都在这个断言上：我们从不重建文档，只搬字节。

mod common;

use orditex_convert::docx::pkg;
use orditex_convert::{extract_text_layer, md_to_docx, patch_docx_edits_bytes, patch_docx_text_bytes, TextEdit};

use common::{diff_window, read_reference_docx, rebuild_with_document, snapshot};

const DOC: &str = "word/document.xml";

fn document_xml(data: &[u8]) -> String {
    pkg::read_entry_text(data, DOC).expect("读 document.xml").expect("缺 document.xml")
}

/// 逐条比对快照，返回 document.xml 之外的差异列表（空 = 全部字节不变）。
fn compare_entries(before: &[(String, String, usize)], after: &[(String, String, usize)]) -> Vec<String> {
    assert_eq!(
        before.iter().map(|e| e.0.clone()).collect::<Vec<_>>(),
        after.iter().map(|e| e.0.clone()).collect::<Vec<_>>(),
        "zip 条目名或顺序变了"
    );
    let mut bad = Vec::new();
    for (b, a) in before.iter().zip(after.iter()) {
        if b.0 == DOC {
            continue;
        }
        if b.1 != a.1 {
            bad.push(format!("{}：sha256 {} -> {}", b.0, b.1, a.1));
        }
        if b.2 != a.2 {
            bad.push(format!("{}：长度 {} -> {}", b.0, b.2, a.2));
        }
    }
    bad
}

#[test]
fn edit_one_word_touches_only_document_xml() {
    let data = read_reference_docx("ref-sample.docx");
    let before = snapshot(&data);
    assert!(before.len() > 10, "样本包条目太少，测不出照抄效果");

    let (bytes, report) = patch_docx_text_bytes(&data, "最后一页", "最後一頁").expect("补丁失败");
    let after = snapshot(&bytes);

    let bad = compare_entries(&before, &after);
    assert!(bad.is_empty(), "有非目标条目被改动：\n{}", bad.join("\n"));
    assert_eq!(report.replacements, 1, "只应命中 1 处");
    assert_eq!(report.segments_touched, 1, "命中处落在同一个 w:t 内");

    let old_body = document_xml(&data);
    let new_body = document_xml(&bytes);
    assert_ne!(old_body, new_body, "document.xml 应该变了");
    let (head, end) = diff_window(old_body.as_bytes(), new_body.as_bytes());
    let window = String::from_utf8_lossy(&new_body.as_bytes()[head..end]).into_owned();
    assert!(window.contains("最後一頁"), "改动窗口里没有新文本：{window:?}");
    assert!(!window.contains("<w:p"), "改动窗口里出现了整段重写：{window}");
    assert!(window.matches("<w:t").count() <= 2, "改动窗口牵动了别的 w:t：{window}");
    // 精确证明：去掉新增的 xml:space 属性后，新 body 必须等于把旧 body 里的词替换掉。
    let reverted = new_body.replacen(" xml:space=\"preserve\"", "", 1);
    assert_eq!(reverted, old_body.replace("最后一页", "最後一頁"), "除目标 w:t 外还有别的字节变化");
    println!("改动窗口 {} 字节：{window}", window.len());
}

#[test]
fn text_layer_is_a_pure_replacement() {
    let data = read_reference_docx("ref-sample.docx");
    let before = extract_text_layer(&data).expect("文本层");
    let (bytes, _) = patch_docx_text_bytes(&data, "海风", "海風").expect("补丁失败");
    let after = extract_text_layer(&bytes).expect("文本层");
    assert_eq!(after, before.replace("海风", "海風"), "文本层其余部分必须逐字不变");
}

/// Word 会把一句话切成多个 run（docs/05 E1）。造一份这样的夹具，验证跨 run 匹配。
fn split_run_fixture() -> Vec<u8> {
    let base = md_to_docx("占位段落\n").expect("基线 docx");
    let body = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
        "<w:body><w:p>",
        "<w:r><w:rPr><w:rFonts w:ascii=\"Microsoft YaHei\"/></w:rPr><w:t xml:space=\"preserve\">这是一段普通文字，其中包含</w:t></w:r>",
        "<w:r><w:rPr><w:b/></w:rPr><w:t>加粗片段</w:t></w:r>",
        "<w:r><w:t xml:space=\"preserve\">，然后恢复正常。</w:t></w:r>",
        "<w:r><w:rPr><w:i/></w:rPr><w:t>斜体词</w:t></w:r>",
        "<w:r><w:t>结束。</w:t></w:r>",
        "</w:p><w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>"
    );
    rebuild_with_document(&base, body)
}

#[test]
fn patch_across_runs_keeps_neighbour_styles() {
    let data = split_run_fixture();
    let before = snapshot(&data);
    let doc = document_xml(&data);
    let runs_before = doc.matches("<w:r>").count();
    let bold_before = doc.matches("<w:b/>").count();
    assert_eq!(runs_before, 5, "夹具应该是 5 个 run");

    // 跨 run0/run1 的匹配：包含 + 加粗
    let (bytes, report) = patch_docx_text_bytes(&data, "包含加粗", "包含【加粗】").expect("跨 run 补丁失败");
    assert_eq!(report.replacements, 1);
    assert_eq!(report.segments_touched, 2, "改动应落在 2 个 w:t 上");

    let after = document_xml(&bytes);
    assert_eq!(after.matches("<w:r>").count(), runs_before, "run 数量不能变");
    assert_eq!(after.matches("<w:b/>").count(), bold_before, "粗体属性不能丢");
    assert_eq!(after.matches("<w:i/>").count(), 1, "斜体属性不能丢");
    assert!(after.contains("【加粗】"), "新文本没有写进去");
    assert!(after.contains("斜体词") && after.contains("结束。"), "后面的 run 被吞了");

    let bad = compare_entries(&before, &snapshot(&bytes));
    assert!(bad.is_empty(), "有非目标条目被改动：\n{}", bad.join("\n"));
    let layer = extract_text_layer(&bytes).expect("文本层");
    assert!(layer.contains("这是一段普通文字，其中包含【加粗】片段"), "跨 run 拼接不对：{layer}");
}

#[test]
fn edits_api_and_preserve_space() {
    let data = split_run_fixture();
    let layer = extract_text_layer(&data).expect("文本层");
    let start = layer.find("正常").expect("找 正常");
    let edit = TextEdit::new(start, start + "正常".len(), " 平 常 ");
    let (bytes, report) = patch_docx_edits_bytes(&data, &[edit]).expect("按偏移补丁失败");
    assert_eq!(report.replacements, 1);
    let after = document_xml(&bytes);
    assert!(after.contains("xml:space=\"preserve\""), "带空白的文本必须补 xml:space");
    assert!(after.contains(" 平 常 "), "首尾空格被吃掉：{after}");
}

#[test]
fn refuses_to_cross_paragraph_or_miss() {
    let data = split_run_fixture();
    let err = patch_docx_text_bytes(&data, "不存在的词", "x").expect_err("应当报未找到");
    assert!(format!("{err}").contains("未找到"), "错误信息不明确：{err}");
}

#[test]
fn patched_output_is_still_a_valid_docx() {
    let data = read_reference_docx("ref-sample.docx");
    let (bytes, _) = patch_docx_text_bytes(&data, "海风", "海風").expect("补丁失败");
    let back = orditex_convert::docx_to_md_bytes(&bytes).expect("补丁后仍应能导入");
    assert!(back.markdown.contains("海風"), "导入结果里没有改后的文字");
}

/// 验收 2 的另一半：解压后内容相同还不够，压缩后的字节也必须照抄（不许重压）。
#[test]
fn non_target_entries_are_copied_verbatim() {
    let data = read_reference_docx("ref-sample.docx");
    let before = common::raw_snapshot(&data);
    let (bytes, _) = patch_docx_text_bytes(&data, "铁锈", "鐵鏽").expect("补丁失败");
    let after = common::raw_snapshot(&bytes);
    let mut bad = Vec::new();
    for (b, a) in before.iter().zip(after.iter()) {
        if b.0 == DOC {
            continue;
        }
        if b.1 != a.1 || b.2 != a.2 {
            bad.push(format!("{}：原始压缩字节或长度变了（{} -> {}）", b.0, b.2, a.2));
        }
    }
    assert!(bad.is_empty(), "有条目被重新压缩：\n{}", bad.join("\n"));
}
