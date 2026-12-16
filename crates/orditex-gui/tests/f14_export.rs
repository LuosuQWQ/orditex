use orditex_convert::Target;
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;

#[test]
fn export_to_writes_images_for_html_and_docx() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f14-export-wired-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let img = image::RgbaImage::from_pixel(320, 240, image::Rgba([10, 120, 200, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mut app = OrditexApp::new_for_test();
    app.doc_mut().path = Some(dir.join("doc.md"));
    let end = app.doc().buffer.len_bytes();
    app.doc_mut().cursor = end;
    assert!(app.insert_image_encoded(&png, "png"));
    let text = {
        let d = app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    };
    let s = text.find("](").unwrap() + 2;
    let e = text[s..].find(')').unwrap() + s;
    let src = text[s..e].to_string();
    app.image_widths.insert(src.clone(), 200.0);

    let html_path = dir.join("out.html");
    app.export_to(Target::Html, &html_path);
    let html = std::fs::read_to_string(&html_path).unwrap();
    assert!(html.contains("data:image/png;base64,"), "html should embed the image");
    assert!(html.contains("width:200px"), "width override should be baked into html: {html}");

    let docx_path = dir.join("out.docx");
    app.export_to(Target::Docx, &docx_path);
    let bytes = std::fs::read(&docx_path).unwrap();
    let lossy = String::from_utf8_lossy(&bytes);
    assert!(lossy.contains("word/media/image1.png"), "docx should contain media part");
    assert!(lossy.contains("word/_rels/document.xml.rels"));
    let _ = std::fs::remove_dir_all(&dir);
}
