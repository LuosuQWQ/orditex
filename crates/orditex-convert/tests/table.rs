//! 验收 3：docx 表格 -> md 管道表 -> docx 仍是 w:tbl（Word 里能整表复制进 Excel）。

mod common;

use orditex_convert::docx::pkg;
use orditex_convert::{docx_to_md_bytes, md_to_docx, DegradationKind};

const DOC: &str = "word/document.xml";

fn body(bytes: &[u8]) -> String {
    pkg::read_entry_text(bytes, DOC).expect("读 document.xml").expect("缺 document.xml")
}

#[test]
fn pipe_table_becomes_w_tbl() {
    let md = "| 项目 | 值 |\n| --- | ---: |\n| 字号 | 16px |\n| 行高 | 1.7 |\n";
    let docx = md_to_docx(md).expect("导出");
    let xml = body(&docx);
    assert!(xml.contains("<w:tbl>"), "缺 w:tbl：{xml}");
    assert!(xml.contains("<w:tblGrid>"), "缺 tblGrid，Word 会当成无网格表");
    assert_eq!(xml.matches("<w:tr>").count(), 3, "表头加两行数据");
    assert_eq!(xml.matches("<w:tc>").count(), 6);
    assert!(xml.contains("<w:tblHeader/>"), "表头行没标记为标题行");
}

#[test]
fn docx_table_to_md_and_back() {
    let data = common::read_reference_docx("ref-sample.docx");
    let back = docx_to_md_bytes(&data).expect("导入");
    assert!(back.markdown.contains("| 项目 | 值 |"), "md 里没有表格：{}", back.markdown);
    assert!(back.markdown.contains("| 字号 | 11pt |"), "单元格内容丢了：{}", back.markdown);
    let docx2 = md_to_docx(&back.markdown).expect("再导出");
    let xml = body(&docx2);
    assert!(xml.contains("<w:tbl>"), "第二遍导出丢了表格");
    assert!(xml.contains("<w:tblGrid>"));
    assert_eq!(xml.matches("<w:tr>").count(), 3);
    // 再导入一次，md 必须完全一致（表格往返幂等）
    let back2 = docx_to_md_bytes(&docx2).expect("再导入");
    assert_eq!(back2.markdown, back.markdown, "表格往返不幂等");
}

#[test]
fn cells_hold_text_runs() {
    let md = "| a | b |\n| --- | --- |\n| 1 | 2 |\n";
    let docx = md_to_docx(md).expect("导出");
    let xml = body(&docx);
    // 每个单元格必须是 w:tc > w:p > w:r > w:t，Word 才认得出是表格文字
    let tc = xml.find("<w:tc>").expect("没单元格");
    let rest = &xml[tc..];
    let p = rest.find("<w:p").expect("单元格里没有段落");
    let t = rest.find("<w:t ").or_else(|| rest.find("<w:t>")).expect("单元格里没有 w:t");
    assert!(p < t, "结构顺序不对：{rest}");
}

// ---------------------------------------------------------------------------
// D3：表格降级清单——常规表进管道表，合并/嵌套必须进报告，不许静默丢
// ---------------------------------------------------------------------------

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>";

const TAIL: &str = "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>";

fn docx_with_body(body: &str) -> Vec<u8> {
    let base = md_to_docx("占位\n").expect("基线 docx");
    common::rebuild_with_document(&base, &format!("{HEAD}{body}{TAIL}"))
}

#[test]
fn regular_table_is_pipe_table_and_reports_nothing() {
    // 常规表格在支持子集内：既不能丢表格，也不该产生噪音降级。
    let md = "| a | b |\n| --- | --- |\n| 1 | 2 |\n";
    let back = docx_to_md_bytes(&md_to_docx(md).expect("导出")).expect("导入");
    assert_eq!(back.markdown, md, "常规表格没无损成管道表：{:?}", back.markdown);
    assert!(back.report.is_empty(), "常规表格被误报：{}", back.report.to_text());
}

#[test]
fn merged_cell_is_reported_not_dropped() {
    let data = docx_with_body(concat!(
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>",
        "<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>",
        "<w:p><w:r><w:t>横跨两列</w:t></w:r></w:p></w:tc></w:tr>",
        "<w:tr><w:tc><w:p><w:r><w:t>左</w:t></w:r></w:p></w:tc>",
        "<w:tc><w:p><w:r><w:t>右</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"
    ));
    let back = docx_to_md_bytes(&data).expect("导入");
    assert!(back.markdown.contains("横跨两列"), "合并格文本被丢了：{}", back.markdown);
    assert!(back.markdown.contains("| 左 | 右 |"), "表体没成管道表：{}", back.markdown);
    assert_eq!(back.report.of_kind(DegradationKind::MergedCell).count(), 1, "{}", back.report.to_text());
    let d = back.report.of_kind(DegradationKind::MergedCell).next().unwrap();
    assert!(d.location.contains("表 1 第 1 行第 1 列"), "位置不够细：{}", d.location);
    assert!(d.detail.contains("横向") && d.detail.contains("补空"), "原因没说清：{}", d.detail);
}

#[test]
fn nested_table_is_reported_not_dropped() {
    let data = docx_with_body(concat!(
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid>",
        "<w:tr><w:tc><w:p><w:r><w:t>外壳</w:t></w:r></w:p>",
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"1500\"/></w:tblGrid>",
        "<w:tr><w:tc><w:p><w:r><w:t>内层</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
        "</w:tc></w:tr></w:tbl>"
    ));
    let back = docx_to_md_bytes(&data).expect("导入");
    // 拍平可以，丢字不行
    assert!(back.markdown.contains("外壳"), "外壳格丢了：{}", back.markdown);
    assert!(back.markdown.contains("内层"), "嵌套表格的文字被静默丢了：{}", back.markdown);
    assert_eq!(back.report.of_kind(DegradationKind::NestedTable).count(), 1, "{}", back.report.to_text());
    let d = back.report.of_kind(DegradationKind::NestedTable).next().unwrap();
    assert!(d.location.contains("表 1 第 1 行第 1 列"), "位置不够细：{}", d.location);
    assert!(d.detail.contains("拍平"), "原因没说清：{}", d.detail);
}
