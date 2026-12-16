//! EPUB 只读：zip + container.xml + OPF spine + nav/ncx 目录。

use std::collections::HashMap;
use std::path::Path;

use orditex_core::{OrditexError, Result};

use crate::xml::{self, Element, NS_CONTAINER, NS_DC, NS_NCX, NS_OPF};

use super::html_text::{first_heading, html_to_text};
use super::{Chapter, ReadonlyDoc, ReadonlyFormat, TocEntry};

pub fn read_epub(path: &Path) -> Result<ReadonlyDoc> {
    let data = crate::docx::pkg::read_file(path)?;
    read_epub_bytes(&data, path)
}

pub fn read_epub_bytes(data: &[u8], path: &Path) -> Result<ReadonlyDoc> {
    let mut za = crate::docx::pkg::open_zip(data)?;

    let container_xml = read_zip_text(&mut za, "META-INF/container.xml")?
        .ok_or_else(|| OrditexError::unsupported("EPUB 缺少 META-INF/container.xml"))?;
    let container = xml::parse(&container_xml)
        .map_err(|e| OrditexError::general(format!("解析 container.xml 失败：{e}")))?;
    let rootfile = container
        .root
        .descendants(NS_CONTAINER, "rootfile")
        .into_iter()
        .find(|e| {
            e.attr("media-type")
                .map(|m| m.contains("oebps-package"))
                .unwrap_or(true)
        })
        .and_then(|e| e.attr("full-path"))
        .ok_or_else(|| OrditexError::unsupported("EPUB container.xml 未声明 rootfile"))?;
    let opf_path = normalize_path("", rootfile);
    let opf_xml = read_zip_text(&mut za, &opf_path)?
        .ok_or_else(|| OrditexError::unsupported(format!("EPUB 缺少 OPF：{opf_path}")))?;
    let opf = xml::parse(&opf_xml)
        .map_err(|e| OrditexError::general(format!("解析 OPF 失败：{e}")))?;
    let base_dir = opf_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");

    let mut title = String::new();
    let mut author = String::new();
    if let Some(meta) = opf.root.child(NS_OPF, "metadata") {
        title = meta
            .descendants(NS_DC, "title")
            .first()
            .map(|e| e.text().trim().to_string())
            .unwrap_or_default();
        author = meta
            .descendants(NS_DC, "creator")
            .first()
            .map(|e| e.text().trim().to_string())
            .unwrap_or_default();
    }

    // manifest 保序，便于 spine 缺失时兜底。
    let mut manifest: Vec<ManifestItem> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    if let Some(man) = opf.root.child(NS_OPF, "manifest") {
        for item in man.children_named(NS_OPF, "item") {
            let Some(id) = item.attr("id") else { continue };
            let Some(href) = item.attr("href") else { continue };
            let path = normalize_path(base_dir, href);
            let media = item.attr("media-type").unwrap_or("").to_string();
            let properties = item.attr("properties").unwrap_or("").to_string();
            by_id.insert(id.to_string(), manifest.len());
            manifest.push(ManifestItem { id: id.to_string(), path, media, properties });
        }
    }

    let mut toc: Vec<TocEntry> = Vec::new();
    // EPUB3 nav
    if let Some(nav_idx) = manifest.iter().position(|m| m.properties.split_whitespace().any(|p| p == "nav"))
    {
        let nav_path = manifest[nav_idx].path.clone();
        if let Some(nav_xml) = read_zip_text(&mut za, &nav_path)? {
            if let Ok(nav_doc) = xml::parse(&nav_xml) {
                if let Some(nav) = find_nav(&nav_doc.root) {
                    if let Some(ol) = child_local(nav, "ol") {
                        parse_nav_ol(ol, 0, &nav_path, &mut toc);
                    }
                }
            }
        }
    }
    // EPUB2 ncx
    if toc.is_empty() {
        let ncx_path = manifest
            .iter()
            .find(|m| m.media.contains("dtbncx"))
            .map(|m| m.path.clone())
            .or_else(|| {
                opf.root
                    .child(NS_OPF, "spine")
                    .and_then(|s| s.attr("toc"))
                    .and_then(|id| by_id.get(id).map(|i| manifest[*i].path.clone()))
            });
        if let Some(ncx_path) = ncx_path {
            if let Some(ncx_xml) = read_zip_text(&mut za, &ncx_path)? {
                if let Ok(ncx) = xml::parse(&ncx_xml) {
                    if let Some(nav_map) = ncx.root.child(NS_NCX, "navMap") {
                        parse_ncx(nav_map, 0, &ncx_path, &mut toc);
                    }
                }
            }
        }
    }

    // spine
    let mut spine_paths: Vec<String> = Vec::new();
    if let Some(spine) = opf.root.child(NS_OPF, "spine") {
        for itemref in spine.children_named(NS_OPF, "itemref") {
            if let Some(idref) = itemref.attr("idref") {
                if let Some(idx) = by_id.get(idref) {
                    let m = &manifest[*idx];
                    if m.media.contains("html") {
                        spine_paths.push(m.path.clone());
                    }
                }
            }
        }
    }
    if spine_paths.is_empty() {
        spine_paths = manifest
            .iter()
            .filter(|m| m.media.contains("html"))
            .map(|m| m.path.clone())
            .collect();
    }

    let mut chapters = Vec::new();
    for (i, path) in spine_paths.iter().enumerate() {
        let Some(html) = read_zip_text(&mut za, path)? else { continue };
        let text = html_to_text(&html);
        if text.trim().is_empty() {
            continue;
        }
        let chapter_title = toc
            .iter()
            .find(|t| strip_fragment(&t.href) == *path)
            .map(|t| t.title.clone())
            .or_else(|| first_heading(&html))
            .unwrap_or_else(|| format!("第 {} 章", i + 1));
        chapters.push(Chapter { title: chapter_title, href: path.clone(), text });
    }

    if toc.is_empty() {
        toc = chapters
            .iter()
            .map(|c| TocEntry { level: 0, title: c.title.clone(), href: c.href.clone() })
            .collect();
    }
    if title.is_empty() {
        title = chapters
            .first()
            .map(|c| c.title.clone())
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "EPUB".to_string());
    }

    Ok(ReadonlyDoc { format: ReadonlyFormat::Epub, title, author, toc, chapters })
}

struct ManifestItem {
    path: String,
    media: String,
    properties: String,
    #[allow(dead_code)]
    id: String,
}

fn read_zip_text(
    za: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
    name: &str,
) -> Result<Option<String>> {
    use std::io::Read;
    let mut f = match za.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(OrditexError::general(format!("读取 EPUB 条目 {name} 失败：{e}"))),
    };
    if f.size() > 32 * 1024 * 1024 {
        return Err(OrditexError::unsupported(format!("EPUB 条目 {name} 过大")));
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)
        .map_err(|e| OrditexError::general(format!("解压 EPUB 条目 {name} 失败：{e}")))?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn parse_nav_ol(ol: &Element, level: usize, nav_path: &str, out: &mut Vec<TocEntry>) {
    for li in children_local(ol, "li") {
        let mut nested = None;
        for c in li.child_elements() {
            if c.local == "a" || c.local == "span" {
                let title = c.text().trim().to_string();
                let href = c
                    .attr("href")
                    .map(|h| normalize_path(&base_of(nav_path), h))
                    .unwrap_or_default();
                if !title.is_empty() {
                    out.push(TocEntry { level, title, href });
                }
            } else if c.local == "ol" {
                nested = Some(c);
            }
        }
        if let Some(nested) = nested {
            parse_nav_ol(nested, level + 1, nav_path, out);
        }
    }
}

fn find_nav<'a>(e: &'a Element) -> Option<&'a Element> {
    if e.local == "nav" && e.attr("type").map(|t| t == "toc").unwrap_or(false) {
        return Some(e);
    }
    for c in e.child_elements() {
        if let Some(found) = find_nav(c) {
            return Some(found);
        }
    }
    None
}

fn child_local<'a>(e: &'a Element, local: &str) -> Option<&'a Element> {
    e.child_elements().find(|c| c.local == local)
}

fn children_local<'a>(e: &'a Element, local: &str) -> Vec<&'a Element> {
    e.child_elements().filter(|c| c.local == local).collect()
}

fn parse_ncx(nav_map: &Element, level: usize, ncx_path: &str, out: &mut Vec<TocEntry>) {
    for point in nav_map.children_named(NS_NCX, "navPoint") {
        let title = point
            .child(NS_NCX, "navLabel")
            .map(|l| l.text().trim().to_string())
            .unwrap_or_default();
        let href = point
            .child(NS_NCX, "content")
            .and_then(|c| c.attr("src"))
            .map(|s| normalize_path(&base_of(ncx_path), s))
            .unwrap_or_default();
        if !title.is_empty() {
            out.push(TocEntry { level, title, href });
        }
        parse_ncx(point, level + 1, ncx_path, out);
    }
}

fn base_of(path: &str) -> String {
    path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default()
}

fn strip_fragment(href: &str) -> &str {
    href.split('#').next().unwrap_or(href)
}

fn normalize_path(base: &str, href: &str) -> String {
    let href = strip_fragment(href);
    let decoded = percent_decode(href);
    let mut parts: Vec<&str> = if base.is_empty() {
        Vec::new()
    } else {
        base.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
