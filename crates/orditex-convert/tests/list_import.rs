//! D1：`w:numPr` 导入成 md 列表——无序 `- `、有序 `1. `、`w:ilvl` 两级缩进，
//! 判断不出 type 的退化成 `- ` 并进降级报告（不静默变普通段落）。

mod common;

use orditex_convert::docx::pkg;
use orditex_convert::{docx_to_md_bytes, md_to_docx, Block, DegradationKind};

use common::rebuild_with_entries;

const DOC: &str = "word/document.xml";

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>";

const TAIL: &str = "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/></w:sectPr></w:body></w:document>";

/// 拿项目自己的导出包当底座（它自带 numbering.xml），只换正文。
fn docx_with_body(body: &str) -> Vec<u8> {
    let base = md_to_docx("占位\n").expect("基线 docx");
    rebuild_with_entries(&base, &[(DOC, &format!("{HEAD}{body}{TAIL}"))])
}

fn num_p(num_id: &str, ilvl: u32, text: &str) -> String {
    format!(
        "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{ilvl}\"/><w:numId w:val=\"{num_id}\"/></w:numPr></w:pPr>\
         <w:r><w:t>{text}</w:t></w:r></w:p>"
    )
}

#[test]
fn nested_two_level_list_keeps_two_space_indent() {
    // 夹具用项目自己的写端生成，先确认它真的写了 w:numPr，否则这个测试测不到 D1。
    let docx = md_to_docx("- a\n  - b\n").expect("导出");
    let xml = pkg::read_entry_text(&docx, DOC).expect("读 document.xml").expect("缺 document.xml");
    assert!(xml.contains("<w:numPr>"), "导出的 docx 里没有 w:numPr：{xml}");
    assert!(xml.contains("<w:ilvl w:val=\"1\"/>"), "第二级没写 ilvl=1：{xml}");

    let back = docx_to_md_bytes(&docx).expect("导入");
    assert_eq!(back.markdown, "- a\n  - b\n", "嵌套列表导入丢了符号/缩进：{:?}", back.markdown);
    match &back.blocks[0] {
        Block::List { ordered, items, .. } => {
            assert!(!ordered, "无序列表被判成有序了");
            assert_eq!(items.len(), 2, "条目数不对：{items:?}");
            assert_eq!(items[0].level, 0, "第一级应是 0");
            assert_eq!(items[1].level, 1, "ilvl=1 必须变成一级缩进");
        }
        other => panic!("第一块不是列表：{other:?}"),
    }
    assert!(back.report.is_empty(), "正常列表不该报降级：{}", back.report.to_text());
}

#[test]
fn ordered_and_bullet_follow_abstract_num() {
    // 底座 numbering.xml：numId=1 → abstractNum 0（全部 bullet），numId=2 → abstractNum 1（全部 decimal）。
    let body = [
        num_p("1", 0, "无序一"),
        num_p("1", 1, "无序一子"),
        num_p("2", 0, "有序一"),
        num_p("2", 1, "有序一子"),
    ]
    .concat();
    let back = docx_to_md_bytes(&docx_with_body(&body)).expect("导入");
    assert_eq!(
        back.markdown, "- 无序一\n  - 无序一子\n\n1. 有序一\n  1. 有序一子\n",
        "有序/无序判断不对：{:?}",
        back.markdown
    );
    assert!(back.report.is_empty(), "{}", back.report.to_text());
}

#[test]
fn unknown_numbering_degrades_to_bullet_with_reason() {
    let back = docx_to_md_bytes(&docx_with_body(&num_p("77", 0, "查不到编号"))).expect("导入");
    // 判断不出类型时退化成无序，符号不许丢。
    assert_eq!(back.markdown, "- 查不到编号\n", "退化路径没出符号：{:?}", back.markdown);
    let d = back
        .report
        .of_kind(DegradationKind::ListNumbering)
        .next()
        .unwrap_or_else(|| panic!("没有列表降级条目：{}", back.report.to_text()));
    assert!(d.location.contains("段落 1"), "位置信息定位不到：{}", d.location);
    assert!(
        d.detail.contains("numId=77") && d.detail.contains("ilvl=0"),
        "原因没说清是哪个编号：{}",
        d.detail
    );
}

#[test]
fn num_id_zero_means_numbering_is_off() {
    // Word 用 numId=0 显式取消编号：这种段落不是列表，补 `- ` 会凭空多出一个符号。
    let back = docx_to_md_bytes(&docx_with_body(&num_p("0", 0, "取消编号"))).expect("导入");
    assert_eq!(back.markdown, "取消编号\n", "numId=0 被当成列表了：{:?}", back.markdown);
    assert!(back.report.is_empty(), "{}", back.report.to_text());
}

#[test]
fn numbering_declared_on_paragraph_style_is_honoured() {
    // Word 的 List Bullet / List Number 把 numPr 写在样式里，段落只有 pStyle；
    // 不跟 basedOn 链就会把整篇列表导成普通段落。
    let base = md_to_docx("占位\n").expect("基线 docx");
    let styles = pkg::read_entry_text(&base, "word/styles.xml").expect("读 styles").expect("缺 styles.xml");
    assert!(styles.contains("</w:styles>"), "基线 styles.xml 不完整：{styles}");
    let extra = concat!(
        "<w:style w:type=\"paragraph\" w:styleId=\"ListBullet\"><w:name w:val=\"List Bullet\"/>",
        "<w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:style>",
        "<w:style w:type=\"paragraph\" w:styleId=\"ListBullet2\"><w:name w:val=\"List Bullet 2\"/>",
        "<w:basedOn w:val=\"ListBullet\"/></w:style>"
    );
    let styles = styles.replace("</w:styles>", &format!("{extra}</w:styles>"));
    let body = concat!(
        "<w:p><w:pPr><w:pStyle w:val=\"ListBullet\"/></w:pPr><w:r><w:t>样式带编号</w:t></w:r></w:p>",
        "<w:p><w:pPr><w:pStyle w:val=\"ListBullet2\"/></w:pPr><w:r><w:t>靠 basedOn 继承</w:t></w:r></w:p>"
    );
    let xml = format!("{HEAD}{body}{TAIL}");
    let data = rebuild_with_entries(&base, &[("word/styles.xml", &styles), (DOC, &xml)]);

    let back = docx_to_md_bytes(&data).expect("导入");
    assert_eq!(
        back.markdown, "- 样式带编号\n- 靠 basedOn 继承\n",
        "样式上的编号没被识别：{:?}",
        back.markdown
    );
}