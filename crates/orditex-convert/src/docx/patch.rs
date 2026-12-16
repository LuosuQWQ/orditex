//! docx 外科式补丁（搬运路线）。
//!
//! 核心约束（docs/05 §5 / PoC）：
//! - 只改目标 `<w:t>` 的内部字节；不重新序列化整棵 DOM；
//! - 跨 run（rsid 切碎）匹配，新文本写进第一个 run，其余 run 抹掉对应文本，
//!   但保留它们的 `rPr` 与非文本子元素；
//! - 书签 / 批注 / 域 / 超链接 / tab / br 是**边界**，替换不跨过；
//! - `xml:space="preserve"` 在写入含空白文本时补上；
//! - 其余 zip 条目用 `raw_copy_file` 逐字节照抄。

use std::io::{Cursor, Write};
use std::ops::Range;
use std::path::Path;

use orditex_core::{OrditexError, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::xml::{self, Element, Node, NS_W};

use super::pkg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// 文本层（跨 run 拼接后的可见文本）字节偏移。
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl TextEdit {
    pub fn new(start: usize, end: usize, text: impl Into<String>) -> Self {
        Self { start, end, text: text.into() }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PatchReport {
    pub replacements: usize,
    pub segments_touched: usize,
    pub skipped: usize,
    pub notes: Vec<String>,
    pub document_xml_bytes_before: usize,
    pub document_xml_bytes_after: usize,
}

#[derive(Debug, Clone)]
struct Segment {
    para: usize,
    text: String,
    /// `<w:t>` 内部原始字节区间（open_end..close_start）。
    inner: Range<usize>,
    start_tag: Range<usize>,
    end: usize,
    self_closing: bool,
}

struct TextLayer {
    segments: Vec<Segment>,
    boundaries: Vec<usize>,
}

impl TextLayer {
    fn text(&self) -> String {
        let mut s = String::new();
        for seg in &self.segments {
            s.push_str(&seg.text);
        }
        s
    }

    fn segment_starts(&self) -> Vec<usize> {
        let mut starts = Vec::with_capacity(self.segments.len());
        let mut off = 0usize;
        for s in &self.segments {
            starts.push(off);
            off += s.text.len();
        }
        starts
    }

    fn crosses_boundary(&self, start: usize, end: usize) -> bool {
        self.boundaries.iter().any(|b| *b > start && *b < end)
    }
}

/// 便捷：在整篇可见文本里做 find/replace（跨 run），返回补丁后的 docx 字节。
pub fn patch_docx_text_bytes(data: &[u8], old: &str, new: &str) -> Result<(Vec<u8>, PatchReport)> {
    if old.is_empty() {
        return Err(OrditexError::general("查找文本不能为空"));
    }
    let doc_xml = pkg::read_entry_text(data, pkg::DOCUMENT_XML)?
        .ok_or_else(|| OrditexError::unsupported("docx 缺少 word/document.xml"))?;
    let layer = build_layer(&doc_xml)?;
    let text = layer.text();
    let mut edits = Vec::new();
    let mut skipped = 0usize;
    let starts = layer.segment_starts();

    let mut from = 0usize;
    while let Some(rel) = text[from..].find(old) {
        let start = from + rel;
        let end = start + old.len();
        if start > 0 && !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            from = start + 1;
            continue;
        }
        let (sseg, _) = locate(&layer.segments, &starts, start, false);
        let (eseg, _) = locate(&layer.segments, &starts, end, true);
        let same_para = layer.segments[sseg].para == layer.segments[eseg].para;
        if same_para && !layer.crosses_boundary(start, end) {
            edits.push(TextEdit::new(start, end, new));
        } else {
            skipped += 1;
        }
        from = end.max(start + 1);
    }
    if edits.is_empty() {
        if skipped > 0 {
            return Err(OrditexError::conflict(format!(
                "找到 {skipped} 处匹配，但全部跨越段落/书签/域边界，已拒绝（不会破坏结构）"
            )));
        }
        return Err(OrditexError::not_found(format!("未找到文本：{old}")));
    }
    let (bytes, mut report) = patch_docx_edits_bytes(data, &edits)?;
    report.skipped += skipped;
    Ok((bytes, report))
}

pub fn patch_docx_text(src: &Path, dst: &Path, old: &str, new: &str) -> Result<PatchReport> {
    let data = pkg::read_file(src)?;
    let (bytes, report) = patch_docx_text_bytes(&data, old, new)?;
    std::fs::write(dst, &bytes)
        .map_err(|e| OrditexError::general(format!("写入 {} 失败：{e}", dst.display())))?;
    Ok(report)
}

pub fn patch_docx_edits_bytes(data: &[u8], edits: &[TextEdit]) -> Result<(Vec<u8>, PatchReport)> {
    pkg::check_write_protection(data)?;
    let doc_xml = pkg::read_entry_text(data, pkg::DOCUMENT_XML)?
        .ok_or_else(|| OrditexError::unsupported("docx 缺少 word/document.xml"))?;
    let layer = build_layer(&doc_xml)?;

    // 校验：有序、不重叠、范围合法、不跨段落/边界。
    let mut sorted = edits.to_vec();
    sorted.sort_by_key(|e| (e.start, e.end));
    for w in sorted.windows(2) {
        if w[0].end > w[1].start {
            return Err(OrditexError::conflict("补丁区间重叠"));
        }
    }
    // 无操作补丁（例如 A→A）：全部编辑都是"换成自己"时直接原样返回。
    // 否则 rewrite_zip 会把 DOS 时间戳置零、重新 deflate，文件哈希变了却什么都没改（E-04）。
    {
        let base = layer.text();
        let all_identity = sorted.iter().all(|e| {
            e.end <= base.len() && base[e.start..e.end] == e.text
        });
        if all_identity && !sorted.is_empty() {
            return Ok((
                data.to_vec(),
                PatchReport {
                    replacements: sorted.len(),
                    segments_touched: 0,
                    skipped: 0,
                    notes: vec!["无操作补丁：原文未变，zip 原样返回".into()],
                    document_xml_bytes_before: doc_xml.len(),
                    document_xml_bytes_after: doc_xml.len(),
                },
            ));
        }
    }
    let starts0 = layer.segment_starts();
    let text_len = layer.text().len();
    for e in &sorted {
        if e.start > e.end || e.end > text_len {
            return Err(OrditexError::out_of_range(format!(
                "补丁区间 {}..{} 超出文本层长度 {text_len}",
                e.start, e.end
            )));
        }
        if !layer.text().is_char_boundary(e.start) || !layer.text().is_char_boundary(e.end) {
            return Err(OrditexError::out_of_range("补丁区间不在 UTF-8 字符边界"));
        }
        let (sseg, _) = locate(&layer.segments, &starts0, e.start, false);
        let (eseg, _) = locate(&layer.segments, &starts0, e.end, true);
        if layer.segments[sseg].para != layer.segments[eseg].para {
            return Err(OrditexError::conflict("补丁区间跨段落，已拒绝"));
        }
        if layer.crosses_boundary(e.start, e.end) {
            return Err(OrditexError::conflict(
                "补丁区间跨越书签/批注/域/超链接/tab/br 边界，已拒绝",
            ));
        }
    }

    // 从后往前应用：后面的编辑不会改变前面编辑的偏移。
    let mut apply: Vec<&TextEdit> = sorted.iter().collect();
    apply.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut seg_texts: Vec<String> = layer.segments.iter().map(|s| s.text.clone()).collect();
    let mut touched: Vec<usize> = Vec::new();
    for e in apply {
        let starts = {
            let mut v = Vec::with_capacity(seg_texts.len());
            let mut off = 0usize;
            for t in &seg_texts {
                v.push(off);
                off += t.len();
            }
            v
        };
        let (sseg, soff) = locate_text(&seg_texts, &starts, e.start, false);
        let (eseg, eoff) = locate_text(&seg_texts, &starts, e.end, true);
        let new = &e.text;
        if sseg == eseg {
            let t = &seg_texts[sseg];
            seg_texts[sseg] = format!("{}{}{}", &t[..soff], new, &t[eoff..]);
            touched.push(sseg);
        } else {
            let first = format!("{}{}", &seg_texts[sseg][..soff], new);
            seg_texts[sseg] = first;
            for idx in sseg + 1..eseg {
                seg_texts[idx].clear();
                touched.push(idx);
            }
            seg_texts[eseg] = seg_texts[eseg][eoff..].to_string();
            touched.push(sseg);
            touched.push(eseg);
        }
    }
    touched.sort_unstable();
    touched.dedup();

    // 生成原始字节替换。只碰改动过的 <w:t>。
    let mut repls: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
    for idx in &touched {
        let seg = &layer.segments[*idx];
        let new_text = &seg_texts[*idx];
        if new_text == &seg.text {
            continue;
        }
        if seg.self_closing {
            let elem = format!("<w:t xml:space=\"preserve\">{}</w:t>", xml::escape_text(new_text));
            repls.push((seg.start_tag.start..seg.end, elem.into_bytes()));
            continue;
        }
        let tag = &doc_xml[seg.start_tag.clone()];
        let new_tag = with_preserve(tag);
        if new_tag != tag {
            repls.push((seg.start_tag.clone(), new_tag.into_bytes()));
        }
        repls.push((seg.inner.clone(), xml::escape_text(new_text).into_bytes()));
    }
    repls.sort_by(|a, b| b.0.start.cmp(&a.0.start));

    let before = doc_xml.len();
    let mut out = doc_xml.into_bytes();
    for (range, bytes) in repls {
        if range.end > out.len() || range.start > range.end {
            return Err(OrditexError::general("内部错误：补丁区间越界"));
        }
        out.splice(range, bytes);
    }
    let new_doc = String::from_utf8(out)
        .map_err(|_| OrditexError::general("补丁后 document.xml 不是合法 UTF-8"))?;
    // 语法自检：补丁后必须仍能被解析，否则拒绝写回。
    xml::parse(&new_doc).map_err(|e| OrditexError::general(format!("补丁后 XML 非法，已中止：{e}")))?;

    let after = new_doc.len();
    let new_zip = rewrite_zip(data, new_doc.as_bytes())?;
    Ok((
        new_zip,
        PatchReport {
            replacements: sorted.len(),
            segments_touched: touched.len(),
            skipped: 0,
            notes: Vec::new(),
            document_xml_bytes_before: before,
            document_xml_bytes_after: after,
        },
    ))
}

fn with_preserve(tag: &str) -> String {
    if tag.contains("xml:space") {
        return tag.to_string();
    }
    if let Some(pos) = tag.rfind("/>") {
        let mut s = tag.to_string();
        s.insert_str(pos, " xml:space=\"preserve\"");
        s
    } else if let Some(pos) = tag.rfind('>') {
        let mut s = tag.to_string();
        s.insert_str(pos, " xml:space=\"preserve\"");
        s
    } else {
        tag.to_string()
    }
}

fn locate(segments: &[Segment], starts: &[usize], offset: usize, is_end: bool) -> (usize, usize) {
    let texts: Vec<String> = segments.iter().map(|s| s.text.clone()).collect();
    locate_text(&texts, starts, offset, is_end)
}

/// 找到 offset 落在哪个 segment。is_end 时，正好落在段首取前一段末尾。
fn locate_text(texts: &[String], starts: &[usize], offset: usize, is_end: bool) -> (usize, usize) {
    if texts.is_empty() {
        return (0, 0);
    }
    for (i, t) in texts.iter().enumerate() {
        let s = starts[i];
        let e = s + t.len();
        if is_end {
            if offset > s && offset <= e {
                return (i, offset - s);
            }
        } else if offset >= s && offset < e {
            return (i, offset - s);
        }
    }
    // 文本层末尾 / 空段
    let last = texts.len() - 1;
    (last, texts[last].len())
}

fn build_layer(doc_xml: &str) -> Result<TextLayer> {
    let dom = xml::parse(doc_xml)
        .map_err(|e| OrditexError::general(format!("解析 document.xml 失败：{e}")))?;
    let mut segments = Vec::new();
    let mut boundaries = Vec::new();
    let mut para = 0usize;
    let mut offset = 0usize;
    walk(&dom.root, &mut para, &mut offset, &mut segments, &mut boundaries);
    boundaries.sort_unstable();
    boundaries.dedup();
    Ok(TextLayer { segments, boundaries })
}

fn walk(
    e: &Element,
    para: &mut usize,
    offset: &mut usize,
    segs: &mut Vec<Segment>,
    bounds: &mut Vec<usize>,
) {
    if e.is(NS_W, "p") {
        *para += 1;
        bounds.push(*offset);
        for n in &e.children {
            if let Node::Element(c) = n {
                walk(c, para, offset, segs, bounds);
            }
        }
        bounds.push(*offset);
        return;
    }
    if e.is(NS_W, "t") {
        let text = e.direct_text();
        segs.push(Segment {
            para: *para,
            text: text.clone(),
            inner: e.open_end..e.close_start,
            start_tag: e.start..e.open_end,
            end: e.end,
            self_closing: e.self_closing,
        });
        *offset += text.len();
        return;
    }
    if is_boundary(e) {
        bounds.push(*offset);
        // 无文本的边界元素不需要继续下钻；容器类（del/hyperlink）仍要下钻。
        if matches!(e.local.as_str(), "del" | "hyperlink" | "sdt" | "sdtContent" | "ins") {
            for n in &e.children {
                if let Node::Element(c) = n {
                    walk(c, para, offset, segs, bounds);
                }
            }
        }
        bounds.push(*offset);
        return;
    }
    if e.is(NS_W, "pPr") || e.is(NS_W, "rPr") || e.is(NS_W, "sectPr") {
        return;
    }
    for n in &e.children {
        if let Node::Element(c) = n {
            walk(c, para, offset, segs, bounds);
        }
    }
}

fn is_boundary(e: &Element) -> bool {
    matches!(
        e.local.as_str(),
        "bookmarkStart"
            | "bookmarkEnd"
            | "commentRangeStart"
            | "commentRangeEnd"
            | "commentReference"
            | "fldChar"
            | "instrText"
            | "tab"
            | "br"
            | "cr"
            | "drawing"
            | "pict"
            | "object"
            | "footnoteReference"
            | "endnoteReference"
            | "sym"
            | "delText"
            | "del"
            | "hyperlink"
            | "sdt"
            | "sdtContent"
            | "ins"
    )
}

fn rewrite_zip(data: &[u8], new_doc: &[u8]) -> Result<Vec<u8>> {
    let mut za = ZipArchive::new(Cursor::new(data.to_vec()))
        .map_err(|e| OrditexError::unsupported(format!("打开 docx zip 失败：{e}")))?;
    let mut zw = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut found = false;
    for i in 0..za.len() {
        let f = za
            .by_index_raw(i)
            .map_err(|e| OrditexError::general(format!("读取 zip 条目失败：{e}")))?;
        let name = f
            .name()
            .map_err(|e| OrditexError::general(format!("zip 条目名解码失败：{e}")))?
            .to_string();
        if name == pkg::DOCUMENT_XML {
            if found {
                return Err(OrditexError::unsupported("docx 含重复的 word/document.xml"));
            }
            found = true;
            drop(f);
            zw.start_file(pkg::DOCUMENT_XML, opts)
                .map_err(|e| OrditexError::general(format!("写 document.xml 失败：{e}")))?;
            zw.write_all(new_doc)
                .map_err(|e| OrditexError::general(format!("写 document.xml 失败：{e}")))?;
        } else {
            zw.raw_copy_file(f)
                .map_err(|e| OrditexError::general(format!("逐字节复制条目 {name} 失败：{e}")))?;
        }
    }
    if !found {
        return Err(OrditexError::unsupported("docx 缺少 word/document.xml"));
    }
    let cursor = zw.finish().map_err(|e| OrditexError::general(format!("完成 zip 失败：{e}")))?;
    Ok(cursor.into_inner())
}

/// 测试/诊断用：返回文本层（跨 run 拼接）与每个 `<w:t>` 的文本。
pub fn extract_text_layer(data: &[u8]) -> Result<String> {
    let doc_xml = pkg::read_entry_text(data, pkg::DOCUMENT_XML)?
        .ok_or_else(|| OrditexError::unsupported("docx 缺少 word/document.xml"))?;
    Ok(build_layer(&doc_xml)?.text())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_insertion() {
        assert_eq!(with_preserve("<w:t>"), "<w:t xml:space=\"preserve\">");
        assert_eq!(with_preserve("<w:t/>"), "<w:t xml:space=\"preserve\"/>");
        assert_eq!(with_preserve("<w:t xml:space=\"preserve\">"), "<w:t xml:space=\"preserve\">");
    }

    #[test]
    fn locate_end_prefers_previous_segment() {
        let texts = vec!["abc".to_string(), "def".to_string()];
        let starts = vec![0usize, 3];
        assert_eq!(locate_text(&texts, &starts, 3, false), (1, 0));
        assert_eq!(locate_text(&texts, &starts, 3, true), (0, 3));
    }
}
