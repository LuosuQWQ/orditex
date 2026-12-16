//! MOBI 只读：PalmDB + PalmDOC/MOBI header + 文本记录解压。
//!
//! 不做 DRM；`encryption != 0` 直接报错。章节按 `<mbp:pagebreak/>` 切，
//! 目录由章节标题生成（MOBI 的导航表在 INDX 里，首版不解析）。

use std::path::Path;

use orditex_core::{OrditexError, Result};

use super::html_text::{first_heading, html_to_text};
use super::{Chapter, ReadonlyDoc, ReadonlyFormat, TocEntry};

pub fn read_mobi(path: &Path) -> Result<ReadonlyDoc> {
    let data = crate::docx::pkg::read_file(path)?;
    read_mobi_bytes(&data, path)
}

pub fn read_mobi_bytes(data: &[u8], path: &Path) -> Result<ReadonlyDoc> {
    if data.len() < 78 {
        return Err(OrditexError::unsupported("MOBI 文件过短"));
    }
    if &data[60..68] != b"BOOKMOBI" {
        return Err(OrditexError::unsupported("不是 BOOKMOBI 格式（可能为 .azw 变体）"));
    }
    let num_records = u16::from_be_bytes([data[76], data[77]]) as usize;
    if num_records == 0 || data.len() < 78 + num_records * 8 {
        return Err(OrditexError::unsupported("MOBI 记录表损坏"));
    }
    let rec_off = |i: usize| -> Result<usize> {
        let p = 78 + i * 8;
        Ok(u32::from_be_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]) as usize)
    };
    let rec_end = |i: usize| -> Result<usize> {
        if i + 1 < num_records {
            rec_off(i + 1)
        } else {
            Ok(data.len())
        }
    };
    let rec0_start = rec_off(0)?;
    let rec0_end = rec_end(0)?;
    if rec0_end > data.len() || rec0_start >= rec0_end {
        return Err(OrditexError::unsupported("MOBI 第 0 条记录越界"));
    }
    let rec0 = &data[rec0_start..rec0_end];
    if rec0.len() < 24 || &rec0[16..20] != b"MOBI" {
        return Err(OrditexError::unsupported("MOBI header 缺失"));
    }
    let compression = u16::from_be_bytes([rec0[0], rec0[1]]);
    let text_length = u32::from_be_bytes([rec0[4], rec0[5], rec0[6], rec0[7]]) as usize;
    let text_count = u16::from_be_bytes([rec0[8], rec0[9]]) as usize;
    let encryption = u16::from_be_bytes([rec0[12], rec0[13]]);
    if encryption != 0 {
        return Err(OrditexError::new(
            orditex_core::ErrCode::ReadOnly,
            format!("MOBI 有 DRM/加密（encryption={encryption}），不支持读取"),
        ));
    }
    if !matches!(compression, 1 | 2) {
        return Err(OrditexError::unsupported(format!(
            "MOBI 压缩方式 {compression} 不支持（仅 PalmDOC/未压缩）"
        )));
    }
    if text_count == 0 || text_count + 1 > num_records {
        return Err(OrditexError::unsupported("MOBI 文本记录数非法"));
    }

    let header_len = u32::from_be_bytes([rec0[20], rec0[21], rec0[22], rec0[23]]) as usize;
    let encoding = if rec0.len() >= 32 {
        u32::from_be_bytes([rec0[28], rec0[29], rec0[30], rec0[31]])
    } else {
        1252
    };
    let mut title = String::new();
    if rec0.len() >= 104 {
        let off = u32::from_be_bytes([rec0[96], rec0[97], rec0[98], rec0[99]]) as usize;
        let len = u32::from_be_bytes([rec0[100], rec0[101], rec0[102], rec0[103]]) as usize;
        if off + len <= rec0.len() && len > 0 {
            title = decode_text(&rec0[off..off + len], encoding);
        }
    }
    let mut author = String::new();
    if rec0.len() >= 148 && header_len >= 116 {
        let exth_flags = u32::from_be_bytes([rec0[144], rec0[145], rec0[146], rec0[147]]);
        if exth_flags & 0x40 != 0 {
            let exth_start = 16 + header_len;
            if exth_start + 12 <= rec0.len() && &rec0[exth_start..exth_start + 4] == b"EXTH" {
                let count = u32::from_be_bytes([
                    rec0[exth_start + 8],
                    rec0[exth_start + 9],
                    rec0[exth_start + 10],
                    rec0[exth_start + 11],
                ]) as usize;
                let mut p = exth_start + 12;
                for _ in 0..count {
                    if p + 8 > rec0.len() {
                        break;
                    }
                    let ty = u32::from_be_bytes([rec0[p], rec0[p + 1], rec0[p + 2], rec0[p + 3]]);
                    let len = u32::from_be_bytes([
                        rec0[p + 4],
                        rec0[p + 5],
                        rec0[p + 6],
                        rec0[p + 7],
                    ]) as usize;
                    if len < 8 || p + len > rec0.len() {
                        break;
                    }
                    if ty == 100 {
                        author = decode_text(&rec0[p + 8..p + len], encoding);
                    }
                    p += len;
                }
            }
        }
    }

    let mut raw = Vec::new();
    for i in 1..=text_count {
        let start = rec_off(i)?;
        let end = rec_end(i)?;
        if start >= end || end > data.len() {
            return Err(OrditexError::unsupported(format!("MOBI 文本记录 {i} 越界")));
        }
        let rec = &data[start..end];
        if compression == 2 {
            raw.extend_from_slice(&palmdoc_decompress(rec));
        } else {
            raw.extend_from_slice(rec);
        }
        if raw.len() >= text_length && text_length > 0 {
            raw.truncate(text_length);
            break;
        }
    }
    if text_length > 0 && raw.len() > text_length {
        raw.truncate(text_length);
    }
    while raw.last() == Some(&0) {
        raw.pop();
    }
    let text = decode_text(&raw, encoding);

    let mut chapters = Vec::new();
    for (i, part) in split_pagebreaks(&text).into_iter().enumerate() {
        let plain = html_to_text(part);
        if plain.trim().is_empty() {
            continue;
        }
        let chapter_title = first_heading(part)
            .or_else(|| {
                plain
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().chars().take(60).collect::<String>())
            })
            .unwrap_or_else(|| format!("第 {} 章", i + 1));
        chapters.push(Chapter {
            title: chapter_title,
            href: format!("chapter-{}", i + 1),
            text: plain,
        });
    }
    if chapters.is_empty() {
        return Err(OrditexError::unsupported("MOBI 文本为空或无法解码"));
    }
    if title.is_empty() {
        title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| chapters[0].title.clone());
    }
    let toc = chapters
        .iter()
        .map(|c| TocEntry { level: 0, title: c.title.clone(), href: c.href.clone() })
        .collect();
    Ok(ReadonlyDoc { format: ReadonlyFormat::Mobi, title, author, toc, chapters })
}

fn split_pagebreaks(text: &str) -> Vec<&str> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<mbp:pagebreak") {
        let start = pos + rel;
        let Some(gt) = lower[start..].find('>') else { break };
        out.push(&text[pos..start]);
        pos = start + gt + 1;
    }
    out.push(&text[pos..]);
    out
}

fn decode_text(bytes: &[u8], encoding: u32) -> String {
    if encoding == 65001 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        bytes.iter().map(|b| cp1252(*b)).collect()
    }
}

fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{0081}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{008d}', 'Ž',
        '\u{008f}', '\u{0090}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{009d}', 'ž', 'Ÿ',
    ];
    if (0x80..=0x9f).contains(&b) {
        HIGH[(b - 0x80) as usize]
    } else {
        b as char
    }
}

/// PalmDOC LZ77 解压（compression=2）。
pub fn palmdoc_decompress(input: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(input.len() * 2);
    let mut i = 0usize;
    while i < input.len() {
        let b = input[i];
        i += 1;
        match b {
            0x00 => out.push(0),
            0x01..=0x08 => {
                let n = b as usize;
                out.extend_from_slice(&input[i..(i + n).min(input.len())]);
                i += n;
            }
            0x09..=0x7f => out.push(b),
            0x80..=0xbf => {
                if i >= input.len() {
                    break;
                }
                let next = input[i];
                i += 1;
                let pair = ((b as u16) << 8) | next as u16;
                let distance = ((pair >> 3) & 0x07ff) as usize;
                let length = ((pair & 0x0007) + 3) as usize;
                if distance == 0 || distance > out.len() {
                    break;
                }
                let start = out.len() - distance;
                for k in 0..length {
                    let c = out[start + k];
                    out.push(c);
                }
            }
            _ => {
                out.push(b' ');
                out.push(b ^ 0x80);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompress_literals_and_backref() {
        // "abc" + backref(distance 3, length 3) + 0x00
        let input = [b'a', b'b', b'c', 0x80, 0x18, 0x00];
        assert_eq!(palmdoc_decompress(&input), b"abcabc\0".to_vec());
    }

    #[test]
    fn cp1252_smart_quotes() {
        assert_eq!(decode_text(&[0x93, b'a', 0x94], 1252), "“a”");
    }
}
