//! EPUB 只读：装箱（container + OPF + nav + spine 章节）端到端验。
//! 夹具按真实 EPUB3 写法给默认命名空间，顺带验证 xml.rs 的默认 ns 解析。

mod common;

use std::path::Path;

use orditex_convert::docx::pkg;
use orditex_convert::readonly::epub::read_epub_bytes;
use orditex_convert::ReadonlyFormat;

fn epub_fixture() -> Vec<u8> {
    let container = "<?xml version=\"1.0\"?><container version=\"1.0\" \
        xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles>\
        <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\
        </rootfiles></container>";
    let opf = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
        <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\">\
        <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
        <dc:title>夜航</dc:title><dc:creator>某作者</dc:creator></metadata>\
        <manifest>\
        <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\
        <item id=\"c1\" href=\"c1.xhtml\" media-type=\"application/xhtml+xml\"/>\
        <item id=\"c2\" href=\"c2.xhtml\" media-type=\"application/xhtml+xml\"/>\
        </manifest>\
        <spine><itemref idref=\"c1\"/><itemref idref=\"c2\"/></spine></package>";
    let nav = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
        <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\
        <body><nav epub:type=\"toc\"><ol>\
        <li><a href=\"c1.xhtml\">第一章 起飞</a></li>\
        <li><a href=\"c2.xhtml\">第二章 降落</a></li>\
        </ol></nav></body></html>";
    let c1 = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>第一章 起飞</h1>\
        <p>飞机在凌晨三点起飞。</p><p>第二段 &amp; 转义。</p></body></html>";
    let c2 = "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>第二章 降落</h1>\
        <p>天亮时落地。</p></body></html>";
    let entries = vec![
        ("mimetype".to_string(), b"application/epub+zip".to_vec()),
        ("META-INF/container.xml".to_string(), container.as_bytes().to_vec()),
        ("OEBPS/content.opf".to_string(), opf.as_bytes().to_vec()),
        ("OEBPS/nav.xhtml".to_string(), nav.as_bytes().to_vec()),
        ("OEBPS/c1.xhtml".to_string(), c1.as_bytes().to_vec()),
        ("OEBPS/c2.xhtml".to_string(), c2.as_bytes().to_vec()),
    ];
    pkg::build_zip(&entries).expect("打 epub 包")
}

#[test]
fn toc_and_chapters() {
    let doc = read_epub_bytes(&epub_fixture(), Path::new("fixture.epub")).expect("解析 EPUB 失败");
    assert_eq!(doc.format, ReadonlyFormat::Epub);
    assert_eq!(doc.title, "夜航");
    assert_eq!(doc.author, "某作者");
    assert_eq!(doc.toc.len(), 2, "nav 里两个目录项：{:?}", doc.toc);
    assert_eq!(doc.toc[0].title, "第一章 起飞");
    assert_eq!(doc.chapters.len(), 2, "spine 两章");
    assert_eq!(doc.chapters[0].title, "第一章 起飞");
    assert!(doc.chapters[0].text.contains("凌晨三点起飞"), "正文没取到");
    assert!(doc.chapters[0].text.contains("第二段 & 转义"), "实体没解码：{}", doc.chapters[0].text);
    assert!(doc.chapters[1].text.contains("天亮时落地"));
    assert!(doc.full_text().contains("飞机"));
}

#[test]
fn rejects_broken_epub() {
    let entries = vec![("mimetype".to_string(), b"application/epub+zip".to_vec())];
    let bytes = pkg::build_zip(&entries).expect("打包");
    let err = read_epub_bytes(&bytes, Path::new("bad.epub")).expect_err("缺 container.xml 应当报错");
    assert!(format!("{err}").contains("container.xml"), "错误信息不明确：{err}");
}
