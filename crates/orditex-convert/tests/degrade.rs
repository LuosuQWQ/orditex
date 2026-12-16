//! 验收 5：docx -> md 的降级报告。合并单元格、纵向合并、嵌套表格、多行单元格、列宽
//! 必须逐条进报告，并且文字不能被静默丢掉。

mod common;

use orditex_convert::{docx_to_md_bytes, md_to_docx, DegradationKind};

use common::{rebuild_with_document, read_reference_docx};

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>";

fn nested_table() -> &'static str {
    concat!(
        "<w:tbl><w:tblGrid><w:gridCol w:w=\"1500\"/></w:tblGrid>",
        "<w:tr><w:tc><w:p><w:r><w:t>嵌套格</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"
    )
}

fn fixture() -> Vec<u8> {
    let base = md_to_docx("占位\n").expect("基线 docx");
    let body = format!(
        "{HEAD}\
<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid>\
<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>横跨两列</w:t></w:r></w:p></w:tc></w:tr>\
<w:tr><w:tc><w:tcPr><w:vMerge w:val=\"restart\"/></w:tcPr><w:p><w:r><w:t>纵向首格</w:t></w:r></w:p></w:tc>\
<w:tc><w:p><w:r><w:t>右一</w:t></w:r></w:p><w:p><w:r><w:t>右一二段</w:t></w:r></w:p></w:tc></w:tr>\
<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>\
<w:tc>{nested}</w:tc></w:tr></w:tbl>\
<w:p><w:r><w:t>表后正文</w:t></w:r></w:p>\
<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>",
        nested = nested_table()
    );
    rebuild_with_document(&base, &body)
}

#[test]
fn merged_and_nested_go_into_report() {
    let data = fixture();
    let back = docx_to_md_bytes(&data).expect("导入");
    let report = &back.report;
    println!("{}", report.to_text());
    println!("--- md ---\n{}", back.markdown);

    assert!(!report.is_empty(), "报告为空，说明静默丢了内容");
    for kind in [
        DegradationKind::MergedCell,
        DegradationKind::VerticalMerge,
        DegradationKind::NestedTable,
        DegradationKind::MultiLineCell,
        DegradationKind::ColumnWidth,
    ] {
        assert!(report.of_kind(kind).count() >= 1, "报告里缺 {}：{}", kind.slug(), report.to_text());
    }
    let text = report.to_text();
    assert!(text.contains("merged_cell") && text.contains("nested_table"), "报告文本不好读：{text}");
}

#[test]
fn text_is_not_silently_dropped() {
    let back = docx_to_md_bytes(&fixture()).expect("导入");
    for word in ["横跨两列", "纵向首格", "右一", "右一二段", "嵌套格", "表后正文"] {
        assert!(back.markdown.contains(word), "md 里丢了 {word}：{}", back.markdown);
    }
}

#[test]
fn report_can_be_appended_as_comment() {
    let back = docx_to_md_bytes(&fixture()).expect("导入");
    let with = back.markdown_with_report();
    assert!(with.starts_with(&back.markdown), "正文必须原样在前");
    assert!(with.contains("<!-- orditex 降级报告"), "缺少注释形式的报告");
    assert!(with.trim_end().ends_with("-->"), "注释没闭合");
}

#[test]
fn clean_document_reports_nothing() {
    // 黄金样本全在支持子集内，报告必须是空的，否则报告就没有可信度。
    let md = "# 标题\n\n**粗** 与 *斜*\n\n- 甲\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n";
    let docx = md_to_docx(md).expect("导出");
    let back = docx_to_md_bytes(&docx).expect("导入");
    assert!(back.report.is_empty(), "误报：{}", back.report.to_text());
}

#[test]
fn reference_docx_is_clean() {
    let back = docx_to_md_bytes(&read_reference_docx("ref-sample.docx")).expect("导入");
    assert!(back.report.is_empty(), "官方样本被误报：{}", back.report.to_text());
}

// ---------------------------------------------------------------------------
// D2：报告要能拿到（Opened）、要能展示（summary），条目要有位置和原因
// ---------------------------------------------------------------------------

/// 带图片命名空间的正文头：图片条目要求 a:blip + wp:docPr 都能解析。
const HEAD_NS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><w:body>";

const TAIL: &str = "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>";

fn drawing(alt: &str) -> String {
    format!(
        "<w:drawing><wp:inline><wp:docPr id=\"1\" name=\"图片\" descr=\"media/{alt}.png\" title=\"{alt}\"/>\
<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
<a:blip r:embed=\"rIdImage1\"/></a:graphicData></a:graphic></wp:inline></w:drawing>"
    )
}

/// 两张图（同一段两个 run）+ 一处横向合并的表格；列宽一致，免得混进列宽降级。
fn image_and_merge_fixture() -> Vec<u8> {
    let base = md_to_docx("占位\n").expect("基线 docx");
    let body = format!(
        concat!(
            "<w:p><w:r>{d1}</w:r><w:r>{d2}</w:r></w:p>",
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>",
            "<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>",
            "<w:p><w:r><w:t>横跨两列</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
            "{tail}"
        ),
        d1 = drawing("图一"),
        d2 = drawing("图二"),
        tail = TAIL
    );
    rebuild_with_document(&base, &format!("{HEAD_NS}{body}"))
}

/// 合并单元格 + 图片 + 列表（一个能查到编号、一个查不到）混在一份文档里。
fn mixed_fixture() -> Vec<u8> {
    let base = md_to_docx("占位\n").expect("基线 docx");
    let body = format!(
        concat!(
            "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>",
            "<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>",
            "<w:p><w:r><w:t>横跨两列</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
            "<w:p><w:r>{img}</w:r></w:p>",
            "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr>",
            "<w:r><w:t>正常列表项</w:t></w:r></w:p>",
            "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"404\"/></w:numPr></w:pPr>",
            "<w:r><w:t>编号查不到的列表项</w:t></w:r></w:p>",
            "{tail}"
        ),
        img = drawing("图一"),
        tail = TAIL
    );
    rebuild_with_document(&base, &format!("{HEAD_NS}{body}"))
}

#[test]
fn merged_image_and_list_all_go_into_report() {
    let back = docx_to_md_bytes(&mixed_fixture()).expect("导入");
    println!("{}", back.report.to_text());
    assert_eq!(back.report.count_of(DegradationKind::MergedCell), 1, "{}", back.report.to_text());
    assert_eq!(back.report.count_of(DegradationKind::Image), 1, "{}", back.report.to_text());
    assert_eq!(back.report.count_of(DegradationKind::ListNumbering), 1, "{}", back.report.to_text());
    // 列表符号不能因为进了报告就丢
    assert!(back.markdown.contains("- 正常列表项"), "列表符号丢了：{}", back.markdown);
    assert!(back.markdown.contains("- 编号查不到的列表项"), "退化项也要出符号：{}", back.markdown);
    // 每条都要有位置和原因：只有"有降级"三个字的报告没法照着改
    for d in &back.report.items {
        assert!(!d.location.is_empty(), "条目缺位置：{d:?}");
        assert!(!d.detail.is_empty(), "条目缺原因：{d:?}");
    }
    let img = back.report.of_kind(DegradationKind::Image).next().expect("缺图片条目");
    assert!(img.location.contains("段落") && img.location.contains("run"), "图片条目没定位到 run：{}", img.location);
    let merged = back.report.of_kind(DegradationKind::MergedCell).next().expect("缺合并条目");
    assert!(merged.location.contains("表 1 第 1 行"), "合并条目没定位到行列：{}", merged.location);
    assert!(merged.detail.contains("横向"), "合并条目没说清怎么降级的：{}", merged.detail);
}

#[test]
fn summary_is_one_readable_line() {
    let back = docx_to_md_bytes(&image_and_merge_fixture()).expect("导入");
    println!("{}", back.report.to_text());
    // 2 张图 + 1 处合并 = 3 处，按次数多的先说
    assert_eq!(
        back.report.summary("zh"),
        "3 处降级，其中 2 处丢图、1 处合并单元格",
        "{}",
        back.report.to_text()
    );
    assert!(
        back.report.summary("en").contains("3 degradations"),
        "英文摘要不对：{}",
        back.report.summary("en")
    );
    // 干净文档也不能没话说，否则状态栏上是空白
    let clean = docx_to_md_bytes(&md_to_docx("只有正文\n").expect("导出")).expect("导入");
    assert_eq!(clean.report.summary("zh"), "无降级：全部内容在支持子集内");
}

#[test]
fn open_hands_the_report_to_the_caller() {
    let path = common::scratch_dir("d2-open").join("mixed.docx");
    std::fs::write(&path, mixed_fixture()).expect("写夹具");

    let opened = orditex_convert::open(&path).expect("打开 docx");
    match &opened {
        orditex_convert::Opened::Markdown(r) => {
            assert!(r.report.len() >= 3, "Opened 里没带报告：{}", r.report.to_text());
            assert!(r.report.summary("zh").contains("处降级"));
        }
        orditex_convert::Opened::Readonly(_) => panic!("docx 不该走只读路线"),
    }
    // 访问器：GUI 不必解构整棵树
    assert!(opened.report().is_some_and(|r| !r.is_empty()), "report() 拿不到条目");
    assert!(
        opened.markdown().is_some_and(|m| m.contains("横跨两列")),
        "markdown() 拿不到正文：{:?}",
        opened.markdown()
    );
}
