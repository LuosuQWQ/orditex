//! P1-06：整书编译的按章图片归属；同时核对 GUI 单章导出使用的 convert 单章路径。

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use orditex_convert::{
    compile_book, export_with_images, CompileChapter, CompileFormats, CompileOptions, DocxOptions,
    Exported, ImageExport, Target,
};

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("compile-chapter-images").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(rgb: [u8; 3], w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn put(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

fn widths(pairs: &[(&str, f32)]) -> HashMap<String, f32> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}
fn docx_media(docx: &[u8]) -> Vec<Vec<u8>> {
    let mut names: Vec<String> = orditex_convert::docx::pkg::entry_names(docx).unwrap()
        .into_iter().filter(|n| n.starts_with("word/media/")).collect();
    names.sort();
    names.iter().map(|n| orditex_convert::docx::pkg::read_entry(docx, n).unwrap().unwrap()).collect()
}

fn b64_decode(s: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for b in s.bytes() {
        if b == b'=' { break; }
        let v = T.iter().position(|&c| c == b).unwrap_or_else(|| panic!("bad base64 {b}")) as u32;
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

fn html_images(html: &str) -> Vec<Vec<u8>> {
    let needle = "src=\"data:image/png;base64,";
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(needle) {
        let after = &rest[i + needle.len()..];
        let end = after.find('"').expect("data URI 未闭合");
        out.push(b64_decode(&after[..end]));
        rest = &after[end + 1..];
    }
    out
}

fn chapter(title: &str, path: &str, md: &str) -> CompileChapter {
    CompileChapter::new(title, md).with_path(path)
}
#[test]
fn compile_book_prefers_root_images_then_falls_back_to_chapter_and_keeps_md_widths_warnings() {
    let dir = scratch("whole-book");
    let root_png = png([220, 30, 30], 20, 10);
    let vol1_png = png([30, 200, 30], 30, 10);
    let vol2_png = png([30, 30, 220], 40, 10);
    let fallback_png = png([220, 200, 30], 50, 10);
    let local_png = png([120, 30, 200], 60, 10);
    put(&dir, "img.png", &root_png);
    put(&dir, "root.png", &fallback_png);
    put(&dir, "卷一/img.png", &vol1_png);
    put(&dir, "卷二/img.png", &vol2_png);
    put(&dir, "卷一/local.png", &local_png);

    let chapters = vec![
        chapter("第一章", "卷一/第一章.md", "![卷一图](img.png)\n\n前文 ![内联一](img.png) 后文\n"),
        chapter("第二章", "卷二/第二章.md", "![卷二图](img.png)\n\n前文 ![内联二](img.png) 后文\n"),
        chapter("第三章", "卷二/第三章.md", "![根图](root.png)\n\n![缺图](nope.png)\n"),
        chapter("第四章", "卷一/第四章.md", "![根目录没有时用章节图](local.png)\n"),
    ];
    let mut opts = CompileOptions::new("图文集");
    opts.formats = CompileFormats::ALL;
    opts.images = Some(ImageExport::new(&dir).with_widths(widths(&[("img.png", 111.0)])));
    let book = compile_book(&chapters, &opts).expect("compile_book");

    // 输出的整书 Markdown 必须保留源相对引用，不能泄露导出用的解析前缀。
    assert_eq!(book.markdown.matches("![卷一图](img.png)").count(), 1);
    assert_eq!(book.markdown.matches("![卷二图](img.png)").count(), 1);
    assert!(book.markdown.contains("![根图](root.png)") && book.markdown.contains("![缺图](nope.png)"));
    assert!(!book.markdown.contains("卷一/img.png") && !book.markdown.contains("卷二/img.png") && !book.markdown.contains("卷一/local.png"), "{}", book.markdown);

    let media = docx_media(book.docx.as_ref().expect("docx"));
    assert_eq!(media.len(), 6, "前三章 5 张图（img.png 4 张 + root.png）再加章节目录回退图 local.png");
    assert_eq!(media[0], root_png, "根目录存在 img.png 时优先工程根");
    assert_eq!(media[1], root_png, "根目录存在 img.png 时内联图也优先工程根");
    assert_eq!(media[2], root_png, "第二卷同名图也按工程根优先");
    assert_eq!(media[3], root_png, "第二卷内联图也按工程根优先");
    assert_eq!(media[4], fallback_png, "root.png 只在工程根");
    assert_eq!(media[5], local_png, "根目录没有 local.png 时回退章节目录");

    let html = book.html.as_ref().expect("html");
    let embedded = html_images(html);
    assert_eq!(embedded, vec![root_png.clone(), root_png.clone(), fallback_png.clone(), local_png.clone()], "HTML 独占行块图按工程根优先、章节回退");
    assert_eq!(html.matches("data:image/png;base64,").count(), 4, "三张独占行根优先/根图 + 一张章节回退；内联图不内嵌，缺图不生成 data URI");
    assert!(html.contains("前文 <img src="), "行内图片仍走行内渲染");
    assert_eq!(html.matches("style=\"width:111px;max-width:100%\"").count(), 2, "根 img.png 的原始 src 宽度覆盖应作用于两个块图");
    assert!(html.contains("[图: nope.png]") && html.contains("找不到图片文件"), "缺图仍按原 src 降级");

    let xml = String::from_utf8(orditex_convert::docx::pkg::read_entry(book.docx.as_ref().unwrap(), "word/document.xml").unwrap().unwrap()).unwrap();
    assert_eq!(xml.matches("cx=\"1057275\"").count(), 8, "111px×9525=1057275 EMU 应作用于四张根 img.png（含内联；每张 wp:extent + a:ext 各一次）");
    assert!(book.warnings.iter().any(|w| w.contains("图片 nope.png 未导出")), "缺图 warning 保持原始 src: {:?}", book.warnings);
    assert!(!book.warnings.iter().any(|w| w.contains("卷一/img.png") || w.contains("卷二/img.png")), "warnings 不能泄漏解析前缀: {:?}", book.warnings);
}
#[test]
fn compile_book_rewrites_only_real_images_not_fenced_or_inline_code() {
    let dir = scratch("pseudo");
    let root_png = png([200, 10, 10], 10, 10);
    let vol_png = png([10, 200, 10], 16, 10);
    // 根目录不放 img.png：验证章节目录回退；代码里的伪图不能跟着改写。
    let _ = &root_png;
    put(&dir, "卷一/img.png", &vol_png);
    let md = "真图：\n\n![真图](img.png)\n\n```md\n![伪块](img.png)\n```\n\n行内：`![伪内联](img.png)` 收尾。\n\n多行：`代码\n![伪跨行](img.png) 收尾`\n";
    let chapters = vec![chapter("代码", "卷一/代码.md", md)];
    let mut opts = CompileOptions::new("伪图");
    opts.images = Some(ImageExport::new(&dir));
    let book = compile_book(&chapters, &opts).unwrap();

    let html = book.html.as_ref().unwrap();
    assert_eq!(html_images(html), vec![vol_png.clone()], "只有真实独占行图片被内嵌");
    assert!(html.contains("![伪块](img.png)</code></pre>"), "围栏代码里的伪图保持原文: {html}");
    assert!(html.contains("<code>![伪内联](img.png)</code>"), "行内代码里的伪图保持原文: {html}");
    assert!(html.contains("![伪跨行](img.png) 收尾</code>"), "跨软换行的行内代码也不能被改写: {html}");
    assert!(!html.contains("卷一/img.png"), "解析前缀不应进入代码块/行内代码: {html}");

    let xml = String::from_utf8(orditex_convert::docx::pkg::read_entry(book.docx.as_ref().unwrap(), "word/document.xml").unwrap().unwrap()).unwrap();
    assert_eq!(docx_media(book.docx.as_ref().unwrap()), vec![vol_png], "docx 真图来自章节目录");
    assert!(xml.contains("![伪块](img.png)") && xml.contains("![伪内联](img.png)") && xml.contains("![伪跨行](img.png)"), "docx 代码文本保留原始伪图引用");
    assert!(!xml.contains("卷一/img.png"), "docx 代码文本不能出现解析前缀");
}
#[test]
fn compile_book_preserves_spaces_angle_title_and_original_src_width() {
    let dir = scratch("spaces-title");
    let root_png = png([180, 20, 20], 8, 8);
    let vol_png = png([20, 180, 20], 24, 12);
    // 根目录不放这个带空格文件：验证章节目录回退与原始 src 宽度键。
    let _ = &root_png;
    put(&dir, "卷 A/my pic.png", &vol_png);
    let md = "![空 格](<my pic.png> \"图题\")\n";
    let chapters = vec![chapter("空格", "卷 A/章.md", md)];
    let mut opts = CompileOptions::new("空格图");
    opts.images = Some(ImageExport::new(&dir).with_widths(widths(&[("my pic.png", 123.0)])));
    let book = compile_book(&chapters, &opts).unwrap();
    assert!(book.markdown.contains("![空 格](<my pic.png> \"图题\")"), "输出 md 不改原引用: {}", book.markdown);
    let html = book.html.as_ref().unwrap();
    assert_eq!(html_images(html), vec![vol_png.clone()]);
    assert!(html.contains("alt=\"空 格\"") && html.contains("title=\"图题\""), "alt/title 应保留: {html}");
    assert!(html.contains("style=\"width:123px;max-width:100%\""), "宽度覆盖仍按原始 src 'my pic.png': {html}");
    let xml = String::from_utf8(orditex_convert::docx::pkg::read_entry(book.docx.as_ref().unwrap(), "word/document.xml").unwrap().unwrap()).unwrap();
    assert_eq!(docx_media(book.docx.as_ref().unwrap()), vec![vol_png]);
    assert!(xml.contains("title=\"图题\"") && xml.contains("cx=\"1171575\""), "docx 应保留 title 且按 123px 烘宽度: {xml}");
    assert!(book.warnings.is_empty(), "图在章节目录应找到，不该降级: {:?}", book.warnings);
}
#[test]
fn single_chapter_export_uses_chapter_document_directory() {
    let dir = scratch("single");
    let root_png = png([10, 10, 200], 10, 10);
    let vol1_png = png([200, 10, 10], 12, 10);
    let vol2_png = png([10, 200, 10], 14, 10);
    put(&dir, "img.png", &root_png);
    put(&dir, "卷一/img.png", &vol1_png);
    put(&dir, "卷二/img.png", &vol2_png);
    let md = "![单章](img.png)\n";
    for (sub, want) in [("卷一", &vol1_png), ("卷二", &vol2_png)] {
        let ctx = ImageExport::new(dir.join(sub));
        let docx = match export_with_images(md, Target::Docx, &DocxOptions::default(), Some(&ctx)).unwrap() {
            Exported::Docx(d) => d.bytes,
            other => panic!("应返回 docx: {other:?}"),
        };
        assert_eq!(docx_media(&docx), vec![want.clone()], "单章 docx 应按章节文档目录 {sub}");
        let html = match export_with_images(md, Target::Html, &DocxOptions::default(), Some(&ctx)).unwrap() {
            Exported::Text(t) => t,
            other => panic!("应返回 html: {other:?}"),
        };
        assert_eq!(html_images(&html), vec![want.clone()], "单章 html 应按章节文档目录 {sub}");
    }
}
#[test]
fn compile_book_keeps_absolute_remote_and_data_semantics() {
    let dir = scratch("abs-remote-data");
    let local_png = png([90, 90, 20], 18, 9);
    let abs = dir.join("绝对 图.png");
    std::fs::write(&abs, &local_png).unwrap();
    let abs_md = abs.to_string_lossy().replace('\\', "/");
    put(&dir, "卷一/img.png", &png([20, 90, 90], 18, 9));
    let md = format!("![绝对](<{abs_md}>)\n\n![远程](https://example.com/a.png)\n\n![数据](data:image/png;base64,AAAA)\n");
    let chapters = vec![chapter("特殊", "卷一/特殊.md", &md)];
    let mut opts = CompileOptions::new("特殊图");
    opts.images = Some(ImageExport::new(&dir));
    let book = compile_book(&chapters, &opts).unwrap();
    assert!(book.markdown.contains("![绝对](") && book.markdown.contains("![远程](https://example.com/a.png)") && book.markdown.contains("![数据](data:image/png;base64,AAAA)"));
    assert_eq!(docx_media(book.docx.as_ref().unwrap()), vec![local_png.clone()], "绝对路径仍直接读取原文件");
    let html = book.html.as_ref().unwrap();
    assert_eq!(html_images(html), vec![local_png], "只有绝对文件嵌入，远程/data 不产生 data URI");
    assert!(html.contains("[图: https://example.com/a.png]") && html.contains("远程图片未下载"), "{html}");
    assert!(html.contains("[图: data:image/png;base64,AAAA]") && html.contains("不支持 data: 内联图片"), "{html}");
    assert!(book.warnings.iter().any(|w| w.contains("https://example.com/a.png")) && book.warnings.iter().any(|w| w.contains("data:image/png;base64,AAAA")), "{:?}", book.warnings);
    assert!(!book.warnings.iter().any(|w| w.contains("卷一/绝对 图.png")), "绝对路径不能加章节目录前缀: {:?}", book.warnings);
}
#[test]
fn compile_book_chapter_bad_image_warns_with_original_src_not_root_fallback() {
    let dir = scratch("chapter-bad");
    let root_png = png([200, 20, 20], 20, 10);
    let _ = &root_png;
    // 根目录没有同名图时才回退章节坏图；有根图时按作者确认的工程根优先。
    put(&dir, "卷一/img.png", b"this is not an image");
    let chapters = vec![chapter("坏图", "卷一/坏图.md", "![坏图](img.png)\n")];
    let mut opts = CompileOptions::new("坏图集");
    opts.images = Some(ImageExport::new(&dir));
    let book = compile_book(&chapters, &opts).unwrap();
    assert!(docx_media(book.docx.as_ref().unwrap()).is_empty(), "根目录无同名图时，章节坏图按降级处理");
    let html = book.html.as_ref().unwrap();
    assert!(html_images(html).is_empty(), "坏图不应嵌入根目录图片");
    assert!(html.contains("[图: img.png]") && html.contains("已损坏或格式不支持"), "HTML 降级应按原始 src 显示: {html}");
    assert!(!html.contains("卷一/img.png"), "降级文案不能泄漏章节解析前缀: {html}");
    assert!(book.warnings.iter().any(|w| w.contains("图片 img.png 未导出") && w.contains("已损坏或格式不支持")), "docx warning 应按原始 src 显示: {:?}", book.warnings);
    assert!(!book.warnings.iter().any(|w| w.contains("卷一/img.png")), "warning 不能泄漏解析前缀: {:?}", book.warnings);
    assert!(book.markdown.contains("![坏图](img.png)") && !book.markdown.contains("卷一/img.png"));
}