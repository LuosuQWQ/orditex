//! docx/epub 共用的 zip 包读写。只依赖 `zip` 的 DEFLATE 后端。

use std::io::{Cursor, Read, Write};
use std::path::Path;

use orditex_core::{ErrCode, OrditexError, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// docs/05 R3：document.xml 解压后 > 5MB 直接拒绝。
pub const MAX_DOCUMENT_XML: usize = 5 * 1024 * 1024;

pub const DOCUMENT_XML: &str = "word/document.xml";
pub const STYLES_XML: &str = "word/styles.xml";
pub const NUMBERING_XML: &str = "word/numbering.xml";
pub const SETTINGS_XML: &str = "word/settings.xml";
pub const DOC_RELS: &str = "word/_rels/document.xml.rels";

pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            OrditexError::not_found(format!("文件不存在：{}", path.display()))
        } else {
            OrditexError::new(ErrCode::PermissionDenied, format!("读取失败 {}：{e}", path.display()))
        }
    })?;
    reject_legacy_doc(&data)?;
    Ok(data)
}

/// `.doc` 是 CFB 二进制，不属于本模块的支持范围。给明确提示而不是报 zip 错。
pub fn reject_legacy_doc(data: &[u8]) -> Result<()> {
    const CFB: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    if data.len() >= 8 && data[..8] == CFB {
        return Err(OrditexError::unsupported(
            "这是 Word 97-2003 二进制 .doc；请用 Word 另存为 .docx 后再转换",
        ));
    }
    Ok(())
}

pub fn open_zip(data: &[u8]) -> Result<ZipArchive<Cursor<Vec<u8>>>> {
    reject_legacy_doc(data)?;
    ZipArchive::new(Cursor::new(data.to_vec()))
        .map_err(|e| OrditexError::unsupported(format!("不是有效的 zip/docx：{e}")))
}

pub fn entry_names(data: &[u8]) -> Result<Vec<String>> {
    let mut za = open_zip(data)?;
    let mut out = Vec::new();
    for i in 0..za.len() {
        if let Ok(f) = za.by_index_raw(i) {
            if let Ok(name) = f.name() {
                out.push(name.to_string());
            }
        }
    }
    Ok(out)
}

pub fn has_entry(data: &[u8], name: &str) -> bool {
    open_zip(data).ok().and_then(|mut z| z.by_name(name).ok().map(|_| ())).is_some()
}

pub fn read_entry(data: &[u8], name: &str) -> Result<Option<Vec<u8>>> {
    let mut za = open_zip(data)?;
    let mut f = match za.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(OrditexError::unsupported(format!("读取 zip 条目 {name} 失败：{e}"))),
    };
    let size = f.size() as usize;
    if name == DOCUMENT_XML && size > MAX_DOCUMENT_XML {
        return Err(OrditexError::unsupported(format!(
            "word/document.xml 解压后 {:.1}MB，超过 5MB 上限；请另存为 md 或拆分文档",
            size as f64 / 1024.0 / 1024.0
        )));
    }
    if size > 64 * 1024 * 1024 {
        return Err(OrditexError::unsupported(format!("zip 条目 {name} 解压后过大：{size} 字节")));
    }
    let mut buf = Vec::with_capacity(size);
    f.read_to_end(&mut buf)
        .map_err(|e| OrditexError::general(format!("解压 {name} 失败：{e}")))?;
    Ok(Some(buf))
}

pub fn read_entry_text(data: &[u8], name: &str) -> Result<Option<String>> {
    Ok(read_entry(data, name)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

/// 生成 zip：`entries` 按给定顺序写入，全部 DEFLATE。
pub fn build_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        zw.start_file(name.as_str(), opts)
            .map_err(|e| OrditexError::general(format!("写 zip 条目 {name} 失败：{e}")))?;
        zw.write_all(data)
            .map_err(|e| OrditexError::general(format!("写 zip 条目 {name} 失败：{e}")))?;
    }
    let cursor = zw.finish().map_err(|e| OrditexError::general(format!("完成 zip 失败：{e}")))?;
    Ok(cursor.into_inner())
}

pub fn entry_size(data: &[u8], name: &str) -> Option<u64> {
    let mut za = open_zip(data).ok()?;
    za.by_name(name).ok().map(|f| f.size())
}

#[derive(Debug, Clone, Default)]
pub struct ReferenceParts {
    /// 模板的 styles.xml 原文（可含模板字体/字号/颜色）。
    pub styles: Option<String>,
    /// 模板 document.xml 的 `<w:sectPr>...</w:sectPr>` 原文（页面尺寸/页边距）。
    pub sect_pr: Option<String>,
    pub warnings: Vec<String>,
}

pub fn load_reference(path: &Path) -> Result<ReferenceParts> {
    let data = read_file(path)?;
    let styles = read_entry_text(&data, STYLES_XML)?;
    let doc = read_entry_text(&data, DOCUMENT_XML)?;
    let mut warnings = Vec::new();
    if styles.is_none() {
        warnings.push(format!("reference 模板 {} 缺少 word/styles.xml，使用内置样式", path.display()));
    }
    let sect_pr = doc.as_deref().and_then(extract_sect_pr);
    if sect_pr.is_none() {
        warnings.push(format!("reference 模板 {} 缺少 sectPr，使用默认页面设置", path.display()));
    }
    Ok(ReferenceParts { styles, sect_pr, warnings })
}

fn extract_sect_pr(doc_xml: &str) -> Option<String> {
    let dom = crate::xml::parse(doc_xml).ok()?;
    let sect = dom.root.descendants(crate::xml::NS_W, "sectPr").into_iter().last()?;
    Some(doc_xml[sect.start..sect.end].to_string())
}

/// 设置 writeProtection / documentProtection 视为只读建议，直接拒绝。
pub fn check_write_protection(data: &[u8]) -> Result<()> {
    if let Some(settings) = read_entry_text(data, SETTINGS_XML)? {
        if settings.contains("<w:writeProtection") || settings.contains("<w:documentProtection") {
            return Err(OrditexError::new(
                ErrCode::ReadOnly,
                "docx 设置了写保护/文档保护；请先在 Word 中取消保护再编辑",
            ));
        }
    }
    if has_entry(data, "EncryptionInfo") || has_entry(data, "EncryptedPackage") {
        return Err(OrditexError::new(ErrCode::ReadOnly, "docx 已加密（IRM/密码）；不支持编辑"));
    }
    Ok(())
}

/// 读条目压缩后的原始字节（诊断/测试用：证明补丁没有重压其它条目）。
pub fn read_entry_raw(data: &[u8], name: &str) -> Result<Option<Vec<u8>>> {
    let mut za = open_zip(data)?;
    let mut f = match za.by_name_raw(name.as_bytes()) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(OrditexError::unsupported(format!("读取 zip 条目 {name} 失败：{e}"))),
    };
    let size = f.size() as usize;
    let mut buf = Vec::with_capacity(size.min(1 << 20));
    f.read_to_end(&mut buf)
        .map_err(|e| OrditexError::general(format!("读原始条目 {name} 失败：{e}")))?;
    Ok(Some(buf))
}
