//! 验收 1：8 类语义的 md -> docx -> md 往返逐字节等价（docs/06 规则 3）。
//!
//! 每类都做两件事：
//! - 严格比对回归后的 md 与原文；
//! - 断言导出的 document.xml 里确实有对应的 OOXML 结构（防止往返等价但其实内容空了）。

mod common;

use orditex_convert::docx::pkg;
use orditex_convert::{docx_to_md_bytes, md_to_docx};

const DOC: &str = "word/document.xml";

fn check(name: &str, md: &str, must_have: &[&str]) -> String {
    let docx = md_to_docx(md).unwrap_or_else(|e| panic!("{name}：md -> docx 失败：{e}"));
    let body = pkg::read_entry_text(&docx, DOC).expect("读 document.xml").expect("缺 document.xml");
    for needle in must_have {
        assert!(
            body.contains(needle),
            "{name}：document.xml 缺少 {needle}\n{body}"
        );
    }
    let back = docx_to_md_bytes(&docx).unwrap_or_else(|e| panic!("{name}：docx -> md 失败：{e}"));
    assert_eq!(back.markdown, md, "{name}：往返不等价\n得到 {:?}", back.markdown);
    body
}

#[test]
fn one_heading() {
    check(
        "标题",
        "# 一级标题\n\n###### 六级标题\n",
        &["w:pStyle w:val=\"Heading1\"", "w:pStyle w:val=\"Heading6\""],
    );
}

#[test]
fn two_strong_em_strike_code() {
    check(
        "行内强调",
        "这是**粗体**，这是*斜体*，这是~~删除线~~，这是`行内代码`。\n",
        &["<w:b/>", "<w:i/>", "<w:strike/>", "w:rStyle w:val=\"CodeChar\""],
    );
}

#[test]
fn three_list_unordered() {
    check(
        "无序列表",
        "- 甲\n- 乙\n  - 乙一\n",
        &["w:numPr", "w:ilvl w:val=\"0\"", "w:ilvl w:val=\"1\""],
    );
}

#[test]
fn three_list_ordered() {
    check("有序列表", "1. 一\n2. 二\n", &["w:numPr", "w:numId"]);
}

#[test]
fn four_quote() {
    check("引用", "> 第一行引用\n> 第二行引用\n", &["w:pStyle w:val=\"Quote\""]);
}

#[test]
fn five_table() {
    check(
        "表格",
        "| 姓名 | 年龄 | 城市 |\n| --- | ---: | :---: |\n| 张三 | 30 | 北京 |\n| 李四 | 25 | 上海 |\n",
        &["<w:tbl>", "<w:tblGrid>", "<w:tr>", "w:jc w:val=\"right\"", "w:jc w:val=\"center\""],
    );
}

#[test]
fn six_code_block() {
    check(
        "代码块",
        "```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n",
        &["w:pStyle w:val=\"CodeLang-rust\"", "println"],
    );
}

#[test]
fn seven_thematic_break() {
    check("分隔线", "---\n", &["w:pBdr"]);
}

#[test]
fn eight_link_and_hardcase() {
    check("链接", "[链接文字](https://example.com/a?b=1)\n", &["w:hyperlink"]);
}

#[test]
fn full_golden_document() {
    const GOLDEN: &str = "# 一级标题\n\n## 二级标题\n\n### 三级标题\n\n这是一段普通文字，包含 **粗体**、*斜体*、~~删除线~~ 和 `行内代码`。\n\n- 无序一\n- 无序二\n\n1. 有序一\n2. 有序二\n\n> 引用一行\n> 引用两行\n\n| 姓名 | 年龄 | 城市 |\n| --- | ---: | :---: |\n| 张三 | 30 | 北京 |\n| 李四 | 25 | 上海 |\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n---\n";
    let body = check("黄金样本", GOLDEN, &["<w:tbl>", "w:pStyle w:val=\"Heading3\""]);
    // 文档里每一段可读文字都必须出现在 document.xml 里，不能悄悄丢段。
    for word in ["一级标题", "普通文字", "无序二", "有序二", "引用两行", "张三", "上海", "println"] {
        assert!(body.contains(word), "缺 {word}");
    }
}

#[test]
fn unknown_md_syntax_is_kept_as_text() {
    // 不认识就保留原文：任务列表、脚注、HTML 块、公式都不许丢字。
    let cases: &[(&str, &[&str])] = &[
        ("- [ ] 待办\n- [x] 已办\n", &["待办", "已办"]),
        ("正文带脚注[^1]\n\n[^1]: 脚注正文\n", &["脚注正文"]),
        ("<div>块级 HTML</div>\n", &["块级 HTML"]),
        ("公式 $a^2+b^2=c^2$\n", &["a^2+b^2"]),
        ("术语\n: 定义\n", &["术语", "定义"]),
    ];
    for (md, words) in cases {
        let docx = md_to_docx(md).expect("导出");
        let layer = orditex_convert::extract_text_layer(&docx).expect("文本层");
        for w in *words {
            assert!(layer.contains(w), "md 里的 {w} 丢了（原文 {md:?}，文本层 {layer:?}）");
        }
    }
}

#[test]
fn exported_package_is_well_formed() {
    let md = "# 标题\n\n正文 [链接](https://example.com) 与 **粗**\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n";
    let docx = md_to_docx(md).expect("导出");
    let names = pkg::entry_names(&docx).expect("列条目");
    for part in [
        "[Content_Types].xml",
        "_rels/.rels",
        "word/document.xml",
        "word/styles.xml",
        "word/numbering.xml",
        "word/_rels/document.xml.rels",
    ] {
        assert!(names.iter().any(|n| n == part), "包缺部件 {part}，Word 会报需要修复");
    }
    // 每个 XML 部件都必须能解析（碎片化/未闭合标签会让 Word 弹修复对话框）。
    for n in &names {
        if n.ends_with(".xml") || n.ends_with(".rels") {
            let text = pkg::read_entry_text(&docx, n).unwrap().unwrap();
            orditex_convert::xml::parse(&text).unwrap_or_else(|e| panic!("{n} 不是合法 XML：{e}"));
        }
    }
    let body = pkg::read_entry_text(&docx, DOC).unwrap().unwrap();
    assert!(body.starts_with("<?xml"), "缺 XML 声明");
    assert!(body.contains("<w:document") && body.contains("<w:body>"));
    // document.xml 里引用的每个 r:id 都必须在 rels 里有对应项。
    let rels = pkg::read_entry_text(&docx, "word/_rels/document.xml.rels").unwrap().unwrap();
    let mut missing = Vec::new();
    let mut rest = body.as_str();
    while let Some(pos) = rest.find("r:id=\"") {
        let after = &rest[pos + 6..];
        let end = after.find('"').expect("r:id 没闭合");
        let id = &after[..end];
        if !rels.contains(id) {
            missing.push(id.to_string());
        }
        rest = &after[end..];
    }
    assert!(missing.is_empty(), "document.xml 引用了 rels 里没有的 id：{missing:?}");
}


/// XML 非法控制字符不能原样写进 docx：Word 会因为一个 \u{0C} 拒绝**整份**文件。
#[test]
fn docx_sanitizes_xml_invalid_control_chars() {
    // 一段文本里混进 0x0C（form feed）和 0x01（SOH）
    let md = "正常文字\u{0C}后面还有\u{1}内容\n";
    let out = orditex_convert::export(md, orditex_convert::Target::Docx, &Default::default())
        .expect("导出应当成功");
    let orditex_convert::Exported::Docx(d) = out else { panic!("应当导出 docx") };

    // 解包看 document.xml：不能含那两个控制字符
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(d.bytes.clone())).unwrap();
    let mut s = String::new();
    {
        use std::io::Read;
        zip.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    }
    assert!(!s.contains('\u{0C}'), "document.xml 里还有 form feed（Word 会拒绝）");
    assert!(!s.contains('\u{1}'), "document.xml 里还有 SOH");
    assert!(s.contains("正常文字"), "正文要还在：{s}");
}
