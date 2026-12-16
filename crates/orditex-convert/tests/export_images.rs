//! F-14：图片导出接入 orditex-convert。
//!
//! 覆盖三件事：
//! 1. 宽度烘进导出：`.orditex/images.json` 的宽度覆盖（调用方传 map）优先，否则自然像素宽，
//!    两者都夹到列宽上限 max_width；docx 高度按自然宽高比等比换算成 EMU。
//! 2. 三种目标各自的图片形态：docx 真内嵌 media + drawing，html 内嵌 Base64 data URI，
//!    plain 走 `[图: p]`。
//! 3. 降级与回归：缺图 / 坏图 / 远程地址不产生坏引用也不 panic；无图文档的旧输出逐字节不变。

mod common;

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use orditex_convert::{
    export_with_images, md_to_docx, md_to_docx_with, md_to_docx_with_images, md_to_html, md_to_html_with_images,
    md_to_plain, DocxOptions, Exported, ImageExport, Target,
};

// ---------------------------------------------------------------------------
// 夹具
// ---------------------------------------------------------------------------

/// 测试临时目录：只建在本 crate 的 target/ 下，每个用例独立子目录并先清空。
fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("export-images-test").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建测试临时目录");
    dir
}

fn write_file(dir: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).expect("建图片父目录");
    }
    std::fs::write(&p, bytes).expect("写测试文件");
    p
}

/// 真 PNG 字节（image crate 编码，带完整 IHDR/IDAT/IEND）。
fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png).expect("编码 PNG");
    out.into_inner()
}

/// 真 JPEG 字节（image crate 编码，含 SOF）。
fn jpeg(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Jpeg).expect("编码 JPEG");
    out.into_inner()
}

fn widths(pairs: &[(&str, f32)]) -> HashMap<String, f32> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn base64_decode(s: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        if b == b'=' {
            break;
        }
        let v = T.iter().position(|&c| c == b).unwrap_or_else(|| panic!("base64 非法字符 {:?}", b as char)) as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits).wrapping_sub(1);
        }
    }
    out
}

/// 从 html 里抠出第一个 `data:<mime>;base64,...` 并解码。
fn data_uri_bytes(html: &str, mime: &str) -> Vec<u8> {
    let needle = format!("src=\"data:{mime};base64,");
    let start = html.find(&needle).unwrap_or_else(|| panic!("html 里找不到 {mime} data URI")) + needle.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("data URI 没有闭合引号");
    base64_decode(&rest[..end])
}

fn zip_entry(docx: &[u8], name: &str) -> Option<Vec<u8>> {
    orditex_convert::docx::pkg::read_entry(docx, name).expect("读 zip 条目")
}

fn zip_text(docx: &[u8], name: &str) -> String {
    let bytes = zip_entry(docx, name).unwrap_or_else(|| panic!("docx 缺条目 {name}"));
    String::from_utf8(bytes).unwrap_or_else(|_| panic!("{name} 不是 UTF-8"))
}

fn zip_names(docx: &[u8]) -> Vec<String> {
    orditex_convert::docx::pkg::entry_names(docx).expect("列 zip 条目")
}

fn assert_xml_ok(label: &str, xml: &str) {
    if let Err(e) = orditex_convert::xml::parse(xml) {
        panic!("{label} 不是合法 XML：{e}");
    }
}

fn count_of(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

// ---------------------------------------------------------------------------
// HTML：data URI 自包含 + 宽度
// ---------------------------------------------------------------------------

#[test]
fn html_block_image_is_embedded_as_data_uri_with_override_width() {
    let dir = scratch("html-override");
    let bytes = png(640, 480, [0x12, 0x34, 0x56]);
    write_file(&dir, "images/pic.png", &bytes);
    let md = "# 标题\n\n![示意图](images/pic.png)\n\n正文段落。\n";
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("images/pic.png", 320.0)])).with_max_width(640.0);
    let html = md_to_html_with_images(md, Some(&ctx));

    assert!(html.contains("<p class=\"orditex-image\"><img src=\"data:image/png;base64,"), "没有内嵌 data URI：{html}");
    assert!(
        html.contains("alt=\"示意图\" style=\"width:320px;max-width:100%\">"),
        "宽度覆盖没烘进 style：{html}"
    );
    assert!(html.contains("<h1>标题</h1>"), "正文标题丢了");
    assert!(html.contains("<p>正文段落。</p>"), "正文段落丢了");
    assert!(!html.contains("src=\"images/pic.png\""), "不该再引用相对路径（导出文件可能落在别处）");
    assert_eq!(data_uri_bytes(&html, "image/png"), bytes, "data URI 解码后应与源文件逐字节一致");

    // 统一入口 Target::Html 与分目标函数的结果一致。
    let via_export = export_with_images(md, Target::Html, &DocxOptions::default(), Some(&ctx)).expect("导出 html");
    match via_export {
        Exported::Text(t) => assert_eq!(t, html),
        other => panic!("html 应返回文本：{other:?}"),
    }
}

#[test]
fn html_width_uses_natural_px_then_max_width_cap() {
    let dir = scratch("html-width");
    let wide = png(800, 400, [1, 2, 3]);
    let small = png(300, 150, [4, 5, 6]);
    write_file(&dir, "wide.png", &wide);
    write_file(&dir, "wide2.png", &wide);
    write_file(&dir, "wide3.png", &wide);
    write_file(&dir, "small.png", &small);

    // 没有覆盖、没有显式上限 → 自然宽超过默认 640 的按 640。
    let default_ctx = ImageExport::new(&dir);
    let html = md_to_html_with_images("![宽图](wide.png)\n", Some(&default_ctx));
    assert!(html.contains("alt=\"宽图\" style=\"width:640px;max-width:100%\">"), "默认上限 640 没生效：{html}");

    // 小图保持自然宽，不放大。
    let html = md_to_html_with_images("![小图](small.png)\n", Some(&ImageExport::new(&dir)));
    assert!(html.contains("alt=\"小图\" style=\"width:300px;max-width:100%\">"), "小图应保持自然宽：{html}");

    // 显式上限 500：自然 800 → 500；覆盖 900 → 500；覆盖 250 → 250。
    let ctx = ImageExport::new(&dir)
        .with_widths(widths(&[("wide2.png", 900.0), ("wide3.png", 250.0)]))
        .with_max_width(500.0);
    let md = "![自然宽](wide.png)\n\n![覆盖超大](wide2.png)\n\n![覆盖较小](wide3.png)\n";
    let html = md_to_html_with_images(md, Some(&ctx));
    assert!(html.contains("alt=\"自然宽\" style=\"width:500px;max-width:100%\">"), "自然宽没夹到上限：{html}");
    assert!(html.contains("alt=\"覆盖超大\" style=\"width:500px;max-width:100%\">"), "覆盖宽没夹到上限：{html}");
    assert!(html.contains("alt=\"覆盖较小\" style=\"width:250px;max-width:100%\">"), "合法覆盖值没生效：{html}");
    // 三张图都内嵌且字节一致。
    assert_eq!(count_of(&html, "src=\"data:image/png;base64,"), 3);
    assert_eq!(data_uri_bytes(&html, "image/png"), wide);
}

#[test]
fn html_escapes_alt_and_accepts_angle_space_path_and_title() {
    let dir = scratch("html-escape");
    let bytes = png(120, 60, [9, 8, 7]);
    write_file(&dir, "my pic.png", &bytes);
    let md = "![封面 <b>&\"好\"](<my pic.png> \"配图标题\")\n";
    let ctx = ImageExport::new(&dir);
    let html = md_to_html_with_images(md, Some(&ctx));

    assert!(
        html.contains("alt=\"封面 &lt;b&gt;&amp;&quot;好&quot;\" title=\"配图标题\" style=\"width:120px;max-width:100%\">"),
        "alt 转义 / title / 自然宽不对：{html}"
    );
    assert!(!html.contains("<b>"), "alt 里的标签没被转义：{html}");
    assert_eq!(data_uri_bytes(&html, "image/png"), bytes, "带空格路径的图片没取到正确字节");
}

#[test]
fn html_inline_image_is_left_as_legacy_reference() {
    let dir = scratch("html-inline");
    let bytes = png(64, 32, [10, 20, 30]);
    write_file(&dir, "images/pic.png", &bytes);
    let md = "前面 ![行内](images/pic.png) 后面\n";
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("images/pic.png", 40.0)]));

    let html = md_to_html_with_images(md, Some(&ctx));
    assert!(html.contains("<p>前面 <img src=\"images/pic.png\" alt=\"行内\"> 后面</p>"), "行内图片应保持旧引用：{html}");
    assert!(!html.contains("data:image"), "行内图片不内嵌");
    assert!(!html.contains("orditex-image"), "行内图片不算块级图片");
    assert_eq!(html, md_to_html(md), "只有行内图片时新旧 html 应一致");

    // 旧 API 对独占一行的图片也仍是旧的裸 <img> 引用（向后兼容，不突然膨胀成 data URI）。
    let legacy = md_to_html("![示意](out/a.png)\n");
    assert!(legacy.contains("<p><img src=\"out/a.png\" alt=\"示意\"></p>"), "旧 html 行为变了：{legacy}");
}

#[test]
fn html_missing_broken_remote_degrade_to_alt_and_reason() {
    let dir = scratch("html-degrade");
    write_file(&dir, "broken.png", "这不是一张图片".as_bytes());
    write_file(&dir, "trunc.png", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13]);
    let md = "![缺图](images/gone.png)\n\n![坏图](broken.png)\n\n![截断](trunc.png)\n\n![远程](https://example.com/pic.png)\n\n![内联数据](data:image/png;base64,AAAA)\n\n![](images/empty-alt.png)\n";
    let ctx = ImageExport::new(&dir);
    let html = md_to_html_with_images(md, Some(&ctx));

    assert!(!html.contains("<img"), "降级后不该留下任何 <img>：{html}");
    assert_eq!(count_of(&html, "class=\"orditex-image-missing\""), 6, "6 张图都应降级：{html}");
    for needle in [
        "缺图（[图: images/gone.png] 未导出：找不到图片文件）",
        "坏图（[图: broken.png] 未导出：图片已损坏或格式不支持（仅 PNG/JPEG/GIF））",
        "截断（[图: trunc.png] 未导出：图片已损坏或格式不支持（仅 PNG/JPEG/GIF））",
        "远程（[图: https://example.com/pic.png] 未导出：远程图片未下载）",
        "内联数据（[图: data:image/png;base64,AAAA] 未导出：不支持 data: 内联图片）",
        "<p class=\"orditex-image-missing\">[图: images/empty-alt.png]（未导出：找不到图片文件）</p>",
    ] {
        assert!(html.contains(needle), "降级说明缺少：{needle}\n实际：{html}");
    }
}

// ---------------------------------------------------------------------------
// plain：`[图: p]`
// ---------------------------------------------------------------------------

#[test]
fn plain_image_lines_become_bracketed_path() {
    assert_eq!(md_to_plain("![示意图](images/pic.png)\n"), "[图: images/pic.png]\n");
    assert_eq!(md_to_plain("前文\n\n![示意图](images/pic.png)\n\n后文\n"), "前文\n\n[图: images/pic.png]\n\n后文\n");
    // 尖括号包住的带空格路径、以及 title：只留规范化后的路径。
    assert_eq!(md_to_plain("![封面](<my pic.png> \"配图标题\")\n"), "[图: my pic.png]\n");
    assert_eq!(md_to_plain("![图](a.png \"t\")\n"), "[图: a.png]\n");
    // 行内图片同样留痕；缺图也照样可 grep。
    assert_eq!(md_to_plain("前 ![行内](a.png) 后\n"), "前 [图: a.png] 后\n");
    assert_eq!(md_to_plain("![缺图](images/gone.png)\n"), "[图: images/gone.png]\n");
    // 列表项里的图片也走同一规则。
    assert_eq!(md_to_plain("- ![列表图](a.png)\n"), "• [图: a.png]\n");
}

#[test]
fn plain_ignores_image_width_context_and_markdown_target_stays_canonical() {
    let dir = scratch("plain-routing");
    let bytes = png(64, 32, [3, 3, 3]);
    write_file(&dir, "a.png", &bytes);
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("a.png", 20.0)])).with_max_width(100.0);
    let md = "前文\n\n![图](a.png)\n\n后文\n";

    let plain = match export_with_images(md, Target::Plain, &DocxOptions::default(), Some(&ctx)).expect("plain") {
        Exported::Text(t) => t,
        other => panic!("plain 应返回文本：{other:?}"),
    };
    assert_eq!(plain, md_to_plain(md), "plain 不应被宽度上下文改变");
    assert_eq!(plain, "前文\n\n[图: a.png]\n\n后文\n");
    assert!(!plain.is_empty() && !plain.contains("data:"));

    // Markdown 目标仍是规范序列化：不内嵌、不带宽度。
    let markdown = match export_with_images("![图](a.png)\n", Target::Markdown, &DocxOptions::default(), Some(&ctx)).expect("md") {
        Exported::Text(t) => t,
        other => panic!("markdown 应返回文本：{other:?}"),
    };
    assert!(markdown.contains("![图](a.png)"), "markdown 目标应保留图片语法：{markdown}");
    assert!(!markdown.contains("base64") && !markdown.contains("<img"));
}
// ---------------------------------------------------------------------------
// DOCX：真内嵌 media + drawing，宽度烘进 wp:extent
// ---------------------------------------------------------------------------

#[test]
fn docx_embeds_png_media_drawing_rels_content_types_and_alt() {
    let dir = scratch("docx-png");
    let bytes = png(640, 480, [0xDE, 0xAD, 0xBE]);
    write_file(&dir, "images/pic.png", &bytes);
    let md = "# 图文\n\n![示意图](images/pic.png)\n\n正文。\n";
    // 自然宽 640x480，覆盖成 320 → 高 240；EMU = px * 9525。
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("images/pic.png", 320.0)])).with_max_width(640.0);
    let exp = md_to_docx_with_images(md, &DocxOptions::default(), Some(&ctx)).expect("导出 docx");
    assert!(exp.warnings.is_empty(), "正常图片不该有 warning：{:?}", exp.warnings);

    let names = zip_names(&exp.bytes);
    assert!(names.contains(&"word/media/image1.png".to_string()), "media 条目缺失：{names:?}");
    assert_eq!(zip_entry(&exp.bytes, "word/media/image1.png").as_deref(), Some(bytes.as_slice()), "media 字节应与源文件逐字节一致");

    let document = zip_text(&exp.bytes, "word/document.xml");
    assert!(document.contains("<w:drawing>"), "没有 drawing：{document}");
    assert!(document.contains("<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">"), "缺少 wp:inline");
    assert!(document.contains("<wp:extent cx=\"3048000\" cy=\"2286000\"/>"), "wp:extent 不是 320x240 px 对应的 EMU：{document}");
    assert!(document.contains("<a:ext cx=\"3048000\" cy=\"2286000\"/>"), "drawing 内部 a:ext 应与 wp:extent 一致");
    assert!(document.contains("r:embed=\"rIdImage1\""), "blip 没引用图片关系");
    assert!(document.contains("<wp:docPr id=\"1\" name=\"Picture 1\" descr=\"示意图\" title=\"示意图\"/>"), "alt 应写进 wp:docPr descr：{document}");
    assert!(document.contains("<pic:cNvPr id=\"1\" name=\"image1.png\" descr=\"示意图\"/>"), "cNvPr 也应带 alt");
    assert!(document.contains(">正文。<"), "正文丢了");
    assert!(!document.contains("![示意图]"), "已内嵌的图片不该再留 md 原文占位");
    assert_xml_ok("document.xml", &document);

    let rels = zip_text(&exp.bytes, "word/_rels/document.xml.rels");
    assert!(
        rels.contains("<Relationship Id=\"rIdImage1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>"),
        "图片关系不对：{rels}"
    );
    assert!(!rels.contains("TargetMode=\"External\""), "内嵌图片不该是外部关系：{rels}");
    assert_eq!(count_of(&rels, "relationships/image"), 1, "图片关系应恰好一条：{rels}");
    assert_eq!(count_of(&rels, "Id=\"rIdImage1\""), 1, "rId 冲突：{rels}");
    // 既有基础关系仍在。
    for id in ["rId1", "rId2", "rId3"] {
        assert!(rels.contains(&format!("Id=\"{id}\"")), "基础关系 {id} 丢了：{rels}");
    }
    assert_xml_ok("document.xml.rels", &rels);

    let types = zip_text(&exp.bytes, "[Content_Types].xml");
    assert!(types.contains("<Default Extension=\"png\" ContentType=\"image/png\"/>"), "缺 png 的 Default：{types}");
    assert_eq!(count_of(&types, "Extension=\"png\""), 1, "png Default 应只有一条：{types}");
    assert!(!types.contains("Extension=\"jpg\""), "没用到 jpg 不该声明：{types}");
    assert_xml_ok("[Content_Types].xml", &types);
}

#[test]
fn docx_multi_image_natural_and_capped_widths_jpeg_png() {
    let dir = scratch("docx-multi");
    let a = png(640, 480, [10, 0, 0]);
    let b = jpeg(400, 200, [0, 200, 0]);
    let c = png(800, 400, [0, 0, 240]);
    write_file(&dir, "a.png", &a);
    write_file(&dir, "b.jpg", &b);
    write_file(&dir, "c.png", &c);
    let md = "![甲](a.png)\n\n![乙](b.jpg)\n\n![丙](c.png)\n";
    // 列宽上限 500：甲覆盖 320（生效）；乙自然 400（<500 保持）；丙自然 800（夹到 500）。
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("a.png", 320.0)])).with_max_width(500.0);
    let exp = md_to_docx_with_images(md, &DocxOptions::default(), Some(&ctx)).expect("导出 docx");
    assert!(exp.warnings.is_empty(), "正常图片不该有 warning：{:?}", exp.warnings);

    let names = zip_names(&exp.bytes);
    for (name, src) in [("word/media/image1.png", &a), ("word/media/image2.jpg", &b), ("word/media/image3.png", &c)] {
        assert!(names.contains(&name.to_string()), "缺 {name}：{names:?}");
        assert_eq!(zip_entry(&exp.bytes, name).as_deref(), Some(src.as_slice()), "{name} 字节应与源文件一致");
    }
    assert_eq!(count_of(&names.join("\n"), "word/media/"), 3, "只应有 3 个媒体条目：{names:?}");

    let document = zip_text(&exp.bytes, "word/document.xml");
    // 甲：320x240 px → 3,048,000 x 2,286,000 EMU。
    assert!(document.contains("<wp:extent cx=\"3048000\" cy=\"2286000\"/>"), "甲的尺寸不对：{document}");
    assert!(document.contains("r:embed=\"rIdImage1\""));
    assert!(document.contains("descr=\"甲\""));
    // 乙：自然 400x200 px → 3,810,000 x 1,905,000 EMU；JPEG 扩展名 jpg。
    assert!(document.contains("<wp:extent cx=\"3810000\" cy=\"1905000\"/>"), "乙的自然尺寸不对：{document}");
    assert!(document.contains("r:embed=\"rIdImage2\""));
    assert!(document.contains("descr=\"乙\""));
    // 丙：自然 800x400 夹到 500x250 px → 4,762,500 x 2,381,250 EMU（高度按比例一起缩）。
    assert!(document.contains("<wp:extent cx=\"4762500\" cy=\"2381250\"/>"), "丙没按列宽上限等比缩：{document}");
    assert!(document.contains("r:embed=\"rIdImage3\""));
    assert!(document.contains("descr=\"丙\""));
    // 每个 drawing 的 wp:extent 与 a:ext 成对出现。
    for (cx, cy) in [("3048000", "2286000"), ("3810000", "1905000"), ("4762500", "2381250")] {
        assert_eq!(count_of(&document, &format!("cx=\"{cx}\" cy=\"{cy}\"")), 2, "({cx},{cy}) 应同时出现在 wp:extent 与 a:ext");
    }
    assert_eq!(count_of(&document, "<w:drawing>"), 3, "三张图应有三个 drawing");
    for id in [1, 2, 3] {
        assert_eq!(count_of(&document, &format!("<wp:docPr id=\"{id}\" ")), 1, "docPr id={id} 应唯一");
    }
    assert_xml_ok("document.xml", &document);

    let rels = zip_text(&exp.bytes, "word/_rels/document.xml.rels");
    for (rid, target) in [("rIdImage1", "media/image1.png"), ("rIdImage2", "media/image2.jpg"), ("rIdImage3", "media/image3.png")] {
        assert!(
            rels.contains(&format!("<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"{target}\"/>")),
            "{rid} → {target} 的关系不对：{rels}"
        );
    }
    assert_eq!(count_of(&rels, "relationships/image"), 3, "应恰好三条图片关系：{rels}");
    assert!(!rels.contains("TargetMode=\"External\""), "内嵌图片不该标 External：{rels}");
    assert_xml_ok("document.xml.rels", &rels);

    let types = zip_text(&exp.bytes, "[Content_Types].xml");
    assert_eq!(count_of(&types, "Extension=\"png\""), 1, "png Default 应只声明一次：{types}");
    assert!(types.contains("<Default Extension=\"png\" ContentType=\"image/png\"/>"), "{types}");
    assert_eq!(count_of(&types, "Extension=\"jpg\""), 1, "jpg Default 应只声明一次：{types}");
    assert!(types.contains("<Default Extension=\"jpg\" ContentType=\"image/jpeg\"/>"), "{types}");
    assert_xml_ok("[Content_Types].xml", &types);
}

#[test]
fn docx_escapes_alt_title_and_handles_angle_space_path() {
    let dir = scratch("docx-escape");
    let bytes = png(120, 60, [7, 8, 9]);
    write_file(&dir, "my pic.png", &bytes);
    let md = "![封面 <b>&\"好\"](<my pic.png> \"配图标题\")\n";
    let ctx = ImageExport::new(&dir);
    let exp = md_to_docx_with_images(md, &DocxOptions::default(), Some(&ctx)).expect("导出 docx");
    assert!(exp.warnings.is_empty(), "带空格的路径应能解析：{:?}", exp.warnings);

    let names = zip_names(&exp.bytes);
    assert!(names.contains(&"word/media/image1.png".to_string()), "media 缺失：{names:?}");
    assert_eq!(zip_entry(&exp.bytes, "word/media/image1.png").as_deref(), Some(bytes.as_slice()));

    let document = zip_text(&exp.bytes, "word/document.xml");
    // alt 进 descr（XML 属性转义），title 进悬停提示；120x60 px → 1,143,000 x 571,500 EMU。
    assert!(
        document.contains("<wp:docPr id=\"1\" name=\"Picture 1\" descr=\"封面 &lt;b&gt;&amp;&quot;好&quot;\" title=\"配图标题\"/>"),
        "alt/title 的 XML 转义不对：{document}"
    );
    assert!(document.contains("cx=\"1143000\" cy=\"571500\""), "带空格路径的图尺寸不对：{document}");
    assert!(!document.contains("<b>"), "alt 里的尖括号没转义");
    assert_xml_ok("document.xml", &document);
}

#[test]
fn docx_missing_broken_remote_produce_placeholder_and_no_bad_parts() {
    let dir = scratch("docx-degrade");
    write_file(&dir, "broken.png", "这不是一张图片".as_bytes());
    write_file(&dir, "trunc.png", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13]);
    let md = "![缺图](images/gone.png)\n\n![坏图](broken.png)\n\n![截断](trunc.png)\n\n![远程](https://example.com/pic.png)\n\n![数据](data:image/png;base64,AAAA)\n\n保留的正文\n";
    let ctx = ImageExport::new(&dir);
    let exp = md_to_docx_with_images(md, &DocxOptions::default(), Some(&ctx)).expect("降级不能报错退出");
    assert!(exp.warnings.len() >= 5, "每张失败的图片都要有 warning：{:?}", exp.warnings);
    let joined = exp.warnings.join("\n");
    for (src, reason) in [
        ("images/gone.png", "找不到图片文件"),
        ("broken.png", "图片已损坏或格式不支持"),
        ("trunc.png", "图片已损坏或格式不支持"),
        ("https://example.com/pic.png", "远程图片未下载"),
        ("data:image/png;base64,AAAA", "不支持 data: 内联图片"),
    ] {
        assert!(joined.contains(src) && joined.contains(reason), "warning 应点名 {src} 与原因 {reason}：{joined}");
    }

    let names = zip_names(&exp.bytes);
    assert!(!names.iter().any(|n| n.starts_with("word/media/")), "失败图片不该留下媒体条目：{names:?}");
    let document = zip_text(&exp.bytes, "word/document.xml");
    assert!(!document.contains("<w:drawing"), "不该有 drawing：{document}");
    assert!(!document.contains("<a:blip"), "不该有 blip：{document}");
    assert!(!document.contains("r:embed"), "不该有悬空 r:embed：{document}");
    for placeholder in [
        "[图: images/gone.png]",
        "[图: broken.png]",
        "[图: trunc.png]",
        "[图: https://example.com/pic.png]",
        "[图: data:image/png;base64,AAAA]",
    ] {
        assert!(document.contains(&format!(">{placeholder}<")), "缺少降级占位 {placeholder}：{document}");
    }
    assert!(document.contains("保留的正文"), "降级不能吞掉正文");
    assert!(!document.contains("![缺图]"), "降级应是 [图: src]，不是原样 md 语法");
    assert_xml_ok("document.xml", &document);

    let rels = zip_text(&exp.bytes, "word/_rels/document.xml.rels");
    assert!(!rels.contains("relationships/image"), "失败图片不该留图片关系：{rels}");
    assert!(!rels.contains("rIdImage"), "不该占用 rIdImage：{rels}");
    assert_xml_ok("document.xml.rels", &rels);

    let types = zip_text(&exp.bytes, "[Content_Types].xml");
    assert!(!types.contains("Extension=\"png\"") && !types.contains("image/png"), "没嵌入图片就不该声明 png：{types}");
    assert!(!types.contains("Extension=\"jpg\"") && !types.contains("image/jpeg"), "没嵌入图片就不该声明 jpeg：{types}");
    assert_xml_ok("[Content_Types].xml", &types);
}

#[test]
fn legacy_docx_options_base_dir_still_embeds_at_natural_width_with_default_cap() {
    let dir = scratch("docx-legacy");
    let bytes = png(800, 400, [0x20, 0x40, 0x60]);
    write_file(&dir, "pic.png", &bytes);
    // 旧 API：只给 DocxOptions.base_dir，不传 ImageExport。
    let opts = DocxOptions { base_dir: Some(dir.clone()), ..Default::default() };
    let exp = md_to_docx_with("![旧调用](pic.png)\n", &opts).expect("旧 API 导 docx");
    assert!(exp.warnings.is_empty(), "旧 API 仍应能嵌入图片：{:?}", exp.warnings);
    assert_eq!(zip_entry(&exp.bytes, "word/media/image1.png").as_deref(), Some(bytes.as_slice()));
    let document = zip_text(&exp.bytes, "word/document.xml");
    // 自然宽 800 超过默认上限 640 → 640x320 px → 6,096,000 x 3,048,000 EMU。
    assert!(document.contains("<wp:extent cx=\"6096000\" cy=\"3048000\"/>"), "旧 API 默认上限 640 不对：{document}");
    // 旧导出入口 md_to_docx 对无图文档仍正常。
    let plain_docx = md_to_docx("# 只有文字\n").expect("无图 docx");
    assert!(!zip_names(&plain_docx).iter().any(|n| n.starts_with("word/media/")));
}

#[test]
fn export_with_images_routes_all_targets_and_prefers_image_base_dir() {
    let dir = scratch("routing");
    let bytes = png(400, 200, [0x33, 0x66, 0x99]);
    write_file(&dir, "pic.png", &bytes);
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("pic.png", 200.0)])).with_max_width(640.0);
    // 故意把 opts.base_dir 指向一个没有图片的目录：images 为 Some 时应以 images.base_dir 为准。
    let wrong = dir.join("no-such-dir");
    let opts = DocxOptions { base_dir: Some(wrong), ..Default::default() };
    let md = "# 标题\n\n![路由图](pic.png)\n";

    match export_with_images(md, Target::Docx, &opts, Some(&ctx)).expect("docx") {
        Exported::Docx(d) => {
            assert!(d.warnings.is_empty(), "应优先用 images.base_dir：{:?}", d.warnings);
            assert_eq!(zip_entry(&d.bytes, "word/media/image1.png").as_deref(), Some(bytes.as_slice()));
            let document = zip_text(&d.bytes, "word/document.xml");
            // 覆盖 200x100 px → 1,905,000 x 952,500 EMU。
            assert!(document.contains("<wp:extent cx=\"1905000\" cy=\"952500\"/>"), "{document}");
        }
        other => panic!("docx 应返回 Exported::Docx：{other:?}"),
    }
    match export_with_images(md, Target::Html, &opts, Some(&ctx)).expect("html") {
        Exported::Text(t) => {
            assert!(t.contains("alt=\"路由图\" style=\"width:200px;max-width:100%\">"), "{t}");
            assert_eq!(data_uri_bytes(&t, "image/png"), bytes);
        }
        other => panic!("html 应返回文本：{other:?}"),
    }
    match export_with_images(md, Target::Plain, &opts, Some(&ctx)).expect("plain") {
        Exported::Text(t) => assert_eq!(t, "标题\n\n[图: pic.png]\n"),
        other => panic!("plain 应返回文本：{other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 回归：无图文档 / 旧函数输出与改动前逐字节一致（基线哈希在改动前采集）
// ---------------------------------------------------------------------------

const NOIMG: &str = "# 标题\n\n**粗** 与 *斜*\n\n- 甲\n- 乙\n\n> 引文\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn f() {}\n```\n\n---\n";

#[test]
fn old_exports_without_images_are_byte_identical_to_baseline() {
    use common::sha256;
    for (label, actual, expected) in [
        ("html_noimg", md_to_html(NOIMG), "9572d24116c9a4176f466ddc5661c7918491e1595cd23c3bc404f62c3853bba7"),
        ("html_img", md_to_html("![示意](out/a.png)\n"), "e171faded343d16096806a11dabff9158d8c95033a445a150131b2508b32cbcf"),
        ("html_inline_img", md_to_html("前 ![图](a.png) 后\n"), "299f4773865d3bc8d259bf5b84dba4fbf1583779b2d1b727e49cbd62cb0cd675"),
        ("plain_noimg", md_to_plain(NOIMG), "964a1331f8f5e6e3173267e029685bb0e002e0fa7b89eaab6ac0885a17ead0c2"),
        ("plain_img", md_to_plain("![示意](out/a.png)\n"), "78c39a0e8339c956fa4cdcecdd8526250cfb5e319ba78747e19ffbedc3004626"),
    ] {
        assert_eq!(sha256(actual.as_bytes()), expected, "{label} 的旧输出变了");
    }
    let docx = md_to_docx(NOIMG).expect("基线 docx");
    assert_eq!(sha256(&docx), "d7a81c6ad867c24f9ce31ab4ac3029298d07e3c0776cb8f2aa14f63329a8f5f2", "无图 docx 的旧输出变了");
}

#[test]
fn new_api_with_context_matches_old_output_when_document_has_no_block_images() {
    let ctx = ImageExport::new(".").with_max_width(800.0);
    // 无图文档：新旧 html / docx 完全一致。
    assert_eq!(md_to_html_with_images(NOIMG, Some(&ctx)), md_to_html(NOIMG));
    assert_eq!(md_to_html_with_images(NOIMG, None), md_to_html(NOIMG));
    assert_eq!(md_to_docx_with_images(NOIMG, &DocxOptions::default(), Some(&ctx)).expect("新 docx").bytes, md_to_docx(NOIMG).expect("旧 docx"));
    // 只有行内图片的段落不算块级图片，旧 html 不变。
    let inline = "前 ![图](a.png) 后\n";
    assert_eq!(md_to_html_with_images(inline, Some(&ctx)), md_to_html(inline));
}

// ---------------------------------------------------------------------------
// 往返：导出的 docx 能被自家导入器读回（图片二进制不进 md，仍按既有约定报告降级）
// ---------------------------------------------------------------------------

#[test]
fn docx_roundtrip_reads_exported_image_and_preserves_text() {
    let dir = scratch("roundtrip");
    let bytes = png(640, 480, [0xAB, 0xCD, 0xEF]);
    write_file(&dir, "images/pic.png", &bytes);
    let md = "# 图文\n\n![示意图](images/pic.png)\n\n正文。\n";
    let ctx = ImageExport::new(&dir).with_widths(widths(&[("images/pic.png", 320.0)]));
    let exp = md_to_docx_with_images(md, &DocxOptions::default(), Some(&ctx)).expect("导出");
    let back = orditex_convert::docx_to_md_bytes(&exp.bytes).expect("自家导入器应能读回导出的 docx");

    assert!(back.markdown.contains("# 图文"), "标题丢了：{}", back.markdown);
    assert!(back.markdown.contains("正文。"), "正文丢了：{}", back.markdown);
    // 导入端把 drawing 解析成 Image inline（alt 取自 wp:docPr）；图片二进制不随 md 往返。
    let has_image = orditex_convert::parse_markdown(&back.markdown).iter().any(|b| {
        matches!(b, orditex_convert::Block::Paragraph(inlines) if inlines.iter().any(|i| matches!(i, orditex_convert::Inline::Image { alt, .. } if alt == "示意图")))
    });
    assert!(has_image, "回读的 md 里应有 alt 为 示意图 的图片引用：{}", back.markdown);
    assert_eq!(back.report.count_of(orditex_convert::DegradationKind::Image), 1, "图片二进制不导出，应报告 1 处丢图：{}", back.report.to_text());
    // 回读后的 md 再导出（无图片上下文、无 base_dir）也不应报错。
    let again = md_to_docx(&back.markdown).expect("二次导出");
    assert!(zip_names(&again).contains(&"word/styles.xml".to_string()));
}
