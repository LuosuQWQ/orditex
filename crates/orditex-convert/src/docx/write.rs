//! md -> docx：reference 模板（styles/sectPr）+ 语义 run 映射。
//!
//! 生成的包是"最小但合法"的 OOXML：Content_Types / 关系 / styles / numbering /
//! settings / document 齐全。F-14 起本地图片真内嵌（`word/media/` + drawing，宽度
//! 按图片上下文烘进 EMU）；嵌入不了的（缺失 / 损坏 / 远程 / 超大）降级为 `[图: src]`
//! 正文占位并进 `warnings`，不静默丢，也不留悬空关系。

use std::collections::BTreeSet;

use orditex_core::Result;

use crate::images::{self, ImageExport, ImageIssue};
use crate::md::{self, Align, Block, Inline, Table};
use crate::xml::{escape_attr, escape_text};

use super::pkg::{self, ReferenceParts};
use super::{DocxExport, DocxOptions};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

pub fn md_to_docx_with(source: &str, opts: &DocxOptions) -> Result<DocxExport> {
    md_to_docx_with_images(source, opts, None)
}

/// F-14：带图片上下文的 md → docx。`images` 为 `Some` 时用它的 `base_dir` / `widths` /
/// `max_width` 决定图片去哪儿找、显示多宽；为 `None` 时沿用 `opts.base_dir`、自然宽、
/// 列宽上限默认 640。图片字节原样写进 `word/media/`，只嵌入、不转码。
pub fn md_to_docx_with_images(source: &str, opts: &DocxOptions, images: Option<&ImageExport>) -> Result<DocxExport> {
    let blocks = md::parse(source);
    let mut ctx = Ctx::new(opts, images)?;
    let info = collect_info(&blocks);
    let body = render_blocks(&blocks, &mut ctx, None)?;
    let styles = build_styles(&ctx.reference, &info.code_langs);
    let numbering = build_numbering(&ctx.numbering_lists);
    let sect_pr = ctx
        .reference
        .sect_pr
        .clone()
        .filter(|s| !s.contains("w14:") && !s.contains("wp14:") && !s.contains("mc:"))
        .unwrap_or_else(default_sect_pr);
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\" xmlns:wp=\"{WP_NS}\" xmlns:a=\"{A_NS}\" xmlns:pic=\"{PIC_NS}\">\
         <w:body>{body}{sect_pr}</w:body></w:document>"
    );

    let doc_rels = build_document_rels(&ctx);
    let title = opts
        .title
        .clone()
        .unwrap_or_else(|| first_heading(&blocks).unwrap_or_else(|| "orditex 文档".to_string()));
    let creator = opts.creator.clone().unwrap_or_else(|| "orditex".to_string());

    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), content_types(&ctx.media_exts).into_bytes()),
        ("_rels/.rels".into(), root_rels().into_bytes()),
        (pkg::DOCUMENT_XML.into(), document.into_bytes()),
        (pkg::DOC_RELS.into(), doc_rels.into_bytes()),
        (pkg::STYLES_XML.into(), styles.into_bytes()),
        (pkg::NUMBERING_XML.into(), numbering.into_bytes()),
        (pkg::SETTINGS_XML.into(), settings_xml().into_bytes()),
        ("docProps/core.xml".into(), core_xml(&title, &creator).into_bytes()),
        ("docProps/app.xml".into(), app_xml().into_bytes()),
    ];
    for (path, bytes) in std::mem::take(&mut ctx.media) {
        entries.push((path, bytes));
    }
    let bytes = pkg::build_zip(&entries)?;
    Ok(DocxExport { bytes, warnings: ctx.warnings })
}

pub fn md_to_docx(source: &str) -> Result<Vec<u8>> {
    Ok(md_to_docx_with(source, &DocxOptions::default())?.bytes)
}

struct Info {
    code_langs: BTreeSet<String>,
}

fn collect_info(blocks: &[Block]) -> Info {
    let mut info = Info { code_langs: BTreeSet::new() };
    fn walk(blocks: &[Block], info: &mut Info) {
        for b in blocks {
            match b {
                Block::CodeBlock { lang, .. } if !lang.is_empty() => {
                    info.code_langs.insert(lang.clone());
                }
                Block::Quote(inner) => walk(inner, info),
                _ => {}
            }
        }
    }
    walk(blocks, &mut info);
    info
}

fn first_heading(blocks: &[Block]) -> Option<String> {
    for b in blocks {
        match b {
            Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
                let t = md::plain_text(inlines);
                if !t.trim().is_empty() {
                    return Some(t);
                }
            }
            Block::Quote(inner) => {
                if let Some(t) = first_heading(inner) {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    None
}

struct Ctx {
    reference: ReferenceParts,
    warnings: Vec<String>,
    rels: Vec<Rel>,
    media: Vec<(String, Vec<u8>)>,
    media_exts: BTreeSet<String>,
    image_no: usize,
    docpr_no: usize,
    /// F-14 图片上下文：基准目录 + 宽度覆盖 + 列宽上限。
    images: ImageExport,
    /// (numId, start)：每个有序列表独立编号，避免多个列表共享计数器。
    numbering_lists: Vec<(u32, u64)>,
    next_num_id: u32,
}

struct Rel {
    id: String,
    ty: &'static str,
    target: String,
}

impl Ctx {
    fn new(opts: &DocxOptions, images: Option<&ImageExport>) -> Result<Self> {
        let reference = match &opts.reference {
            Some(p) => pkg::load_reference(p)?,
            None => ReferenceParts::default(),
        };
        let warnings = reference.warnings.clone();
        // 旧调用方（只给 DocxOptions.base_dir）保持可用：自然宽、默认上限 640。
        let images = match images {
            Some(ctx) => ctx.clone(),
            None => ImageExport {
                base_dir: opts.base_dir.clone().unwrap_or_default(),
                ..ImageExport::default()
            },
        };
        Ok(Self {
            reference,
            warnings,
            rels: Vec::new(),
            media: Vec::new(),
            media_exts: BTreeSet::new(),
            image_no: 0,
            docpr_no: 0,
            images,
            numbering_lists: Vec::new(),
            next_num_id: 100,
        })
    }

    fn ordered_num_id(&mut self, start: u64) -> u32 {
        let id = self.next_num_id;
        self.next_num_id += 1;
        self.numbering_lists.push((id, start));
        id
    }

    fn add_link(&mut self, url: &str) -> String {
        let id = format!("rIdLink{}", self.rels.len() + 1);
        self.rels.push(Rel {
            id: id.clone(),
            ty: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            target: url.to_string(),
        });
        id
    }

    /// F-14：把本地图片真正嵌进 docx。成功返回 `<w:drawing>…</w:drawing>`（调用方包进 `<w:r>`）；
    /// 失败返回降级原因，由调用方写成 `[图: src]` 占位，绝不产生悬空关系或空媒体条目。
    fn add_image(&mut self, raw_src: &str, alt: &str) -> std::result::Result<String, ImageIssue> {
        let (path, title) = images::split_image_dest(raw_src);
        let loaded = images::load_image(&self.images.base_dir, &path)?;
        let format = loaded.format;
        let ext = format.ext();
        let (width_px, height_px) = self.images.display_size(&path, raw_src, loaded.pixel_w, loaded.pixel_h);
        self.image_no += 1;
        let no = self.image_no;
        self.docpr_no += 1;
        let n = self.docpr_no;
        let media_name = format!("word/media/image{no}.{ext}");
        let rel_id = format!("rIdImage{no}");
        self.media.push((media_name, loaded.bytes));
        self.media_exts.insert(ext.to_string());
        self.rels.push(Rel {
            id: rel_id.clone(),
            ty: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            target: format!("media/image{no}.{ext}"),
        });
        // 宽度烘进导出：1 逻辑 px = 9525 EMU，高度按自然宽高比等比（见 ImageExport::display_size）。
        let cx = px_to_emu(width_px);
        let cy = px_to_emu(height_px);
        let descr = escape_attr(alt);
        // wp:docPr 的 descr 是替代文字（来自 md 的 alt）；title 是悬停提示（md 写了 title 就用它）。
        let tooltip = escape_attr(title.as_deref().unwrap_or(alt));
        Ok(format!(
            "<w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
             <wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{descr}\" title=\"{tooltip}\"/>\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"image{no}.{ext}\" descr=\"{descr}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{rel_id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>\
             </a:graphicData></a:graphic></wp:inline></w:drawing>"
        ))
    }
}

/// 逻辑 px → EMU（96dpi：1px = 9525 EMU），四舍五入，至少 1；上限取 OOXML ST_PositiveCoordinate。
fn px_to_emu(px: f64) -> i64 {
    (px * 9525.0).round().clamp(1.0, 27_273_042_316_900.0) as i64
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RunFmt {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

fn render_blocks(blocks: &[Block], ctx: &mut Ctx, extra_style: Option<&str>) -> Result<String> {
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Heading { level, inlines } => {
                let style = format!("Heading{}", (*level).clamp(1, 6));
                let ppr = format!("<w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
                out.push_str(&paragraph(&ppr, &render_runs(inlines, RunFmt::default(), ctx)));
            }
            Block::Paragraph(inlines) => {
                let ppr = extra_style
                    .map(|s| format!("<w:pPr><w:pStyle w:val=\"{s}\"/></w:pPr>"))
                    .unwrap_or_default();
                out.push_str(&paragraph(&ppr, &render_runs(inlines, RunFmt::default(), ctx)));
            }
            Block::Quote(inner) => {
                out.push_str(&render_blocks(inner, ctx, Some("Quote"))?);
            }
            Block::List { ordered, start, items } => {
                // 一个列表一个 numId：Word 的编号计数器挂在 numId 上。
                let list_num = if *ordered { ctx.ordered_num_id(*start) } else { 1 };
                for item in items {
                    let ppr = format!(
                        "<w:pPr><w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{list_num}\"/></w:numPr></w:pPr>",
                        item.level.min(8)
                    );
                    let runs = render_runs(&item.inlines, RunFmt::default(), ctx);
                    out.push_str(&paragraph(&ppr, &runs));
                }
            }
            Block::CodeBlock { lang, lines } => {
                let style = if lang.is_empty() {
                    "Code".to_string()
                } else {
                    format!("CodeLang-{}", sanitize_style_id(lang))
                };
                let ppr = format!("<w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
                let mut runs = String::new();
                for (i, line) in lines.iter().enumerate() {
                    if i > 0 {
                        runs.push_str("<w:r><w:br/></w:r>");
                    }
                    if !line.is_empty() {
                        runs.push_str(&text_runs(line, RunFmt { code: true, ..Default::default() }));
                    }
                }
                out.push_str(&paragraph(&ppr, &runs));
            }
            Block::Table(t) => {
                out.push_str(&render_table(t, ctx));
                // 表后空段：Word 对“表格紧贴 sectPr”更敏感，也让导入端有稳定分隔。
                out.push_str("<w:p/>");
            }
            Block::ThematicBreak => {
                out.push_str(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"999999\"/></w:pBdr></w:pPr></w:p>",
                );
            }
        }
    }
    Ok(out)
}

fn paragraph(ppr: &str, runs: &str) -> String {
    if ppr.is_empty() && runs.is_empty() {
        "<w:p/>".to_string()
    } else {
        format!("<w:p>{ppr}{runs}</w:p>")
    }
}

fn render_runs(inlines: &[Inline], fmt: RunFmt, ctx: &mut Ctx) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(&text_runs(t, fmt)),
            Inline::Strong(inner) => {
                out.push_str(&render_runs(inner, RunFmt { bold: true, ..fmt }, ctx));
            }
            Inline::Em(inner) => {
                out.push_str(&render_runs(inner, RunFmt { italic: true, ..fmt }, ctx));
            }
            Inline::Strike(inner) => {
                out.push_str(&render_runs(inner, RunFmt { strike: true, ..fmt }, ctx));
            }
            Inline::Code(code) => {
                out.push_str(&text_runs(code, RunFmt { code: true, ..fmt }));
            }
            Inline::Link { text, url } => {
                let id = ctx.add_link(url);
                let inner = render_runs(text, fmt, ctx);
                out.push_str(&format!("<w:hyperlink r:id=\"{id}\">{inner}</w:hyperlink>"));
            }
            Inline::Image { alt, src } => match ctx.add_image(src, alt) {
                Ok(drawing) => out.push_str(&format!("<w:r>{drawing}</w:r>")),
                Err(issue) => {
                    // F-14 降级：缺失 / 损坏 / 远程 / 超大 → 正文占位 `[图: src]` + warning，不写坏引用。
                    let (path, _) = images::split_image_dest(src);
                    let label = ctx.images.source_label(&path);
                    let placeholder = format!("[图: {label}]");
                    ctx.warnings.push(format!(
                        "图片 {label} 未导出（{}），已降级为 {placeholder}",
                        issue.reason()
                    ));
                    out.push_str(&text_runs(&placeholder, fmt));
                }
            },
            Inline::Break => out.push_str("<w:r><w:br/></w:r>"),
        }
    }
    out
}

fn text_runs(text: &str, fmt: RunFmt) -> String {
    let mut out = String::new();
    for (li, line) in text.split('\n').enumerate() {
        if li > 0 {
            out.push_str("<w:r><w:br/></w:r>");
        }
        if line.is_empty() {
            continue;
        }
        let rpr = run_props(fmt);
        let mut body = String::new();
        for (ti, part) in line.split('\t').enumerate() {
            if ti > 0 {
                body.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                body.push_str("<w:t xml:space=\"preserve\">");
                body.push_str(&escape_text(part));
                body.push_str("</w:t>");
            }
        }
        if !body.is_empty() {
            out.push_str(&format!("<w:r>{rpr}{body}</w:r>"));
        }
    }
    out
}

fn run_props(fmt: RunFmt) -> String {
    if !(fmt.bold || fmt.italic || fmt.strike || fmt.code) {
        return String::new();
    }
    let mut s = String::from("<w:rPr>");
    if fmt.code {
        s.push_str("<w:rStyle w:val=\"CodeChar\"/><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>");
    }
    if fmt.bold {
        s.push_str("<w:b/>");
    }
    if fmt.italic {
        s.push_str("<w:i/>");
    }
    if fmt.strike {
        s.push_str("<w:strike/>");
    }
    s.push_str("</w:rPr>");
    s
}

fn render_table(t: &Table, ctx: &mut Ctx) -> String {
    let cols = t.align.len().max(1);
    let width = 9360 / cols as i64;
    let mut out = String::from(
        "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid>",
    );
    for _ in 0..cols {
        out.push_str(&format!("<w:gridCol w:w=\"{width}\"/>"));
    }
    out.push_str("</w:tblGrid>");
    let mut render_row = |row: &[Vec<Inline>], header: bool| -> String {
        let mut r = String::from("<w:tr>");
        if header {
            r.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for ci in 0..cols {
            let cell = row.get(ci).cloned().unwrap_or_default();
            let jc = match t.align.get(ci).copied().unwrap_or(Align::None) {
                Align::Center => "<w:jc w:val=\"center\"/>",
                Align::Right => "<w:jc w:val=\"right\"/>",
                _ => "",
            };
            let ppr = if jc.is_empty() {
                String::new()
            } else {
                format!("<w:pPr>{jc}</w:pPr>")
            };
            let runs = render_runs(&cell, RunFmt::default(), ctx);
            r.push_str(&format!(
                "<w:tc><w:tcPr><w:tcW w:w=\"0\" w:type=\"auto\"/></w:tcPr>{}</w:tc>",
                paragraph(&ppr, &runs)
            ));
        }
        r.push_str("</w:tr>");
        r
    };
    out.push_str(&render_row(&t.header, true));
    for row in &t.rows {
        out.push_str(&render_row(row, false));
    }
    out.push_str("</w:tbl>");
    out
}

fn sanitize_style_id(lang: &str) -> String {
    let mut s = String::new();
    for c in lang.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            s.push(c);
        } else {
            s.push('-');
        }
    }
    if s.is_empty() {
        "text".into()
    } else {
        s
    }
}

fn content_types(media_exts: &BTreeSet<String>) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    );
    for ext in media_exts {
        let ct = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            _ => "application/octet-stream",
        };
        s.push_str(&format!("<Default Extension=\"{ext}\" ContentType=\"{ct}\"/>"));
    }
    s.push_str(
        "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
         <Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
         <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
         </Types>",
    );
    s
}

fn root_rels() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
     <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
     </Relationships>"
        .to_string()
}

fn build_document_rels(ctx: &Ctx) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>\
         <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>",
    );
    for rel in &ctx.rels {
        s.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{}/>",
            rel.id,
            rel.ty,
            escape_attr(&rel.target),
            if rel.ty.ends_with("hyperlink") { " TargetMode=\"External\"" } else { "" }
        ));
    }
    s.push_str("</Relationships>");
    s
}

fn settings_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <w:settings xmlns:w=\"{W_NS}\"><w:zoom w:percent=\"100\"/><w:defaultTabStop w:val=\"720\"/>\
         <w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>\
         </w:settings>"
    )
}

fn core_xml(title: &str, creator: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
         <dc:title>{}</dc:title><dc:creator>{}</dc:creator><cp:lastModifiedBy>{}</cp:lastModifiedBy>\
         </cp:coreProperties>",
        escape_text(title),
        escape_text(creator),
        escape_text(creator)
    )
}

fn app_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">\
     <Application>orditex-convert</Application><AppVersion>0.1</AppVersion></Properties>"
        .to_string()
}

fn default_sect_pr() -> String {
    format!(
        "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
         <w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>\
         </w:sectPr>"
    )
}

// ---------------------------------------------------------------------------
// styles
// ---------------------------------------------------------------------------

fn build_styles(reference: &ReferenceParts, langs: &BTreeSet<String>) -> String {
    let required = required_styles(langs);
    match &reference.styles {
        Some(template) if template.contains("</w:styles>") => {
            let mut out = template.clone();
            // 模板缺 docDefaults 时补一份，保证字体策略有兜底。
            if !template.contains("<w:docDefaults") {
                if let Some(pos) = template.find('>') {
                    out.insert_str(pos + 1, &doc_defaults());
                }
            }
            for (id, xml) in required {
                let marker = format!("w:styleId=\"{id}\"");
                if !out.contains(&marker) {
                    if let Some(pos) = out.rfind("</w:styles>") {
                        out.insert_str(pos, &xml);
                    }
                }
            }
            out
        }
        _ => {
            let mut s = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"{W_NS}\">"
            );
            s.push_str(&doc_defaults());
            for (_, xml) in required {
                s.push_str(&xml);
            }
            s.push_str("</w:styles>");
            s
        }
    }
}

fn doc_defaults() -> String {
    format!(
        "<w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Microsoft YaHei\" w:cs=\"Calibri\"/>\
         <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"zh-CN\"/>\
         </w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"300\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>"
    )
}

fn required_styles(langs: &BTreeSet<String>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    v.push(("Normal".into(), format!(
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/><w:pPr><w:spacing w:after=\"120\" w:line=\"300\" w:lineRule=\"auto\"/></w:pPr></w:style>"
    )));
    for level in 1..=6u8 {
        let size = match level {
            1 => 36,
            2 => 30,
            3 => 26,
            4 => 24,
            5 => 22,
            _ => 21,
        };
        v.push((format!("Heading{level}"), format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
             <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/><w:outlineLvl w:val=\"{}\"/></w:pPr>\
             <w:rPr><w:b/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            level - 1
        )));
    }
    v.push(("Quote".into(), 
        "<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:ind w:left=\"720\"/><w:spacing w:before=\"120\" w:after=\"120\"/><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"8\" w:color=\"CCCCCC\"/></w:pBdr></w:pPr>\
         <w:rPr><w:i/><w:color w:val=\"555555\"/></w:rPr></w:style>".into()));
    v.push(("Code".into(),
        "<w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F5F5F5\"/><w:spacing w:before=\"60\" w:after=\"60\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:left=\"240\"/></w:pPr>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:style>".into()));
    v.push(("CodeChar".into(),
        "<w:style w:type=\"character\" w:styleId=\"CodeChar\"><w:name w:val=\"Code Char\"/><w:qFormat/>\
         <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:style>".into()));
    v.push(("ListParagraph".into(),
        "<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>".into()));
    v.push(("TableGrid".into(),
        "<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:tblPr>\
         <w:tblBorders><w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>\
         <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>\
         <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/><w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/></w:tblBorders>\
         </w:tblPr></w:style>".into()));
    v.push(("Hyperlink".into(),
        "<w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>".into()));
    for lang in langs {
        let id = format!("CodeLang-{}", sanitize_style_id(lang));
        v.push((id.clone(), format!(
            "<w:style w:type=\"paragraph\" w:customStyle=\"1\" w:styleId=\"{id}\"><w:name w:val=\"Code {}\"/><w:basedOn w:val=\"Code\"/><w:qFormat/></w:style>",
            escape_attr(lang)
        )));
    }
    v
}

// ---------------------------------------------------------------------------
// numbering
// ---------------------------------------------------------------------------

fn build_numbering(ordered_lists: &[(u32, u64)]) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"{W_NS}\">"
    );
    out.push_str(&abstract_bullet());
    out.push_str(&abstract_decimal());
    out.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
    out.push_str("<w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>");
    for (id, start) in ordered_lists {
        if *start <= 1 {
            out.push_str(&format!(
                "<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"1\"/></w:num>"
            ));
        } else {
            out.push_str(&format!(
                "<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>"
            ));
        }
    }
    out.push_str("</w:numbering>");
    out
}

fn level_indent(level: u32) -> (u32, u32) {
    let left = 720 + level * 360;
    (left, 360)
}

fn abstract_bullet() -> String {
    let mut s = String::from(
        "<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>",
    );
    for level in 0..9u32 {
        let (left, hanging) = level_indent(level);
        s.push_str(&format!(
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"•\"/>\
             <w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"{hanging}\"/></w:pPr>\
             <w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\" w:hint=\"default\"/></w:rPr></w:lvl>"
        ));
    }
    s.push_str("</w:abstractNum>");
    s
}

fn abstract_decimal() -> String {
    let mut s = String::from(
        "<w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>",
    );
    for level in 0..9u32 {
        let (left, hanging) = level_indent(level);
        let pct = format!("%{}", (b'1' + level as u8) as char);
        s.push_str(&format!(
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"{pct}.\"/>\
             <w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"{hanging}\"/></w:pPr></w:lvl>"
        ));
    }
    s.push_str("</w:abstractNum>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emu_conversion_rounds_and_clamps() {
        assert_eq!(px_to_emu(320.0), 3_048_000);
        assert_eq!(px_to_emu(240.0), 2_286_000);
        assert_eq!(px_to_emu(333.5), 3_176_588); // 333.5 * 9525 = 3176587.5 → 四舍五入
        assert_eq!(px_to_emu(0.0), 1);
        assert_eq!(px_to_emu(-10.0), 1);
    }

    #[test]
    fn style_id_sanitized() {
        assert_eq!(sanitize_style_id("rust"), "rust");
        assert_eq!(sanitize_style_id("c++"), "c--");
        assert_eq!(sanitize_style_id(""), "text");
    }
}
