use orditex_convert::{docx_to_md_bytes, md_to_docx};

const GOLDEN: &str = "# 一级标题\n\n## 二级标题\n\n这是一段普通文字，包含 **粗体**、*斜体*、~~删除线~~ 和 `行内代码`。\n\n- 无序一\n- 无序二\n\n1. 有序一\n2. 有序二\n\n> 引用一行\n> 引用两行\n\n| 姓名 | 年龄 | 城市 |\n| --- | ---: | :---: |\n| 张三 | 30 | 北京 |\n| 李四 | 25 | 上海 |\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n---\n";

#[test]
fn roundtrip_golden() {
    let docx = md_to_docx(GOLDEN).unwrap();
    let back = docx_to_md_bytes(&docx).unwrap();
    println!("--- report ---\n{}", back.report.to_text());
    if back.markdown != GOLDEN {
        println!("--- EXPECTED ---\n{GOLDEN}\n--- GOT ---\n{}", back.markdown);
        panic!("roundtrip mismatch");
    }
}
