//! 编码检测与转换：UTF-8 / UTF-8 BOM / UTF-16 LE/BE / GBK。
//!
//! 检测结果附带**建议动作**：按原编码打开、去 BOM、或「先拍快照再转 UTF-8」。

use std::path::Path;

use orditex_core::{OrditexError, Result};

use crate::util::read_bytes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Gbk,
    Unknown,
}

impl TextEncoding {
    pub fn name(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::Utf8Bom => "UTF-8 BOM",
            TextEncoding::Utf16Le => "UTF-16 LE",
            TextEncoding::Utf16Be => "UTF-16 BE",
            TextEncoding::Gbk => "GBK",
            TextEncoding::Unknown => "unknown",
        }
    }

    /// 是否已经是可直接编辑的 UTF-8（可保留 BOM）。
    pub fn is_utf8(self) -> bool {
        matches!(self, TextEncoding::Utf8 | TextEncoding::Utf8Bom)
    }

    pub fn bom(self) -> &'static [u8] {
        match self {
            TextEncoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            TextEncoding::Utf16Le => &[0xFF, 0xFE],
            TextEncoding::Utf16Be => &[0xFE, 0xFF],
            _ => &[],
        }
    }

    /// `encoding_rs` 的编码对象 → 本枚举（外部已有 BOM sniff 结果时用）。
    pub fn from_rs(enc: &'static encoding_rs::Encoding) -> Self {
        if enc == encoding_rs::UTF_8 {
            TextEncoding::Utf8
        } else if enc == encoding_rs::UTF_16LE {
            TextEncoding::Utf16Le
        } else if enc == encoding_rs::UTF_16BE {
            TextEncoding::Utf16Be
        } else if enc == encoding_rs::GBK {
            TextEncoding::Gbk
        } else {
            TextEncoding::Unknown
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodingAction {
    /// UTF-8 且不需要改。
    OpenAsIs,
    /// UTF-8 BOM，建议去掉 BOM（`settings.strip_bom`）。
    StripBom,
    /// 非 UTF-8：建议按原编码打开；若要转 UTF-8，**先拍快照**。
    ConvertToUtf8 { snapshot_first: bool },
    /// 二进制或无法识别：只读 / 外部打开。
    Unsupported,
}

impl EncodingAction {
    pub fn advice(self) -> &'static str {
        match self {
            EncodingAction::OpenAsIs => "按 UTF-8 直接打开",
            EncodingAction::StripBom => "按 UTF-8 打开并去掉 BOM",
            EncodingAction::ConvertToUtf8 { snapshot_first: true } => {
                "按原编码打开；如需转 UTF-8，先拍快照再转换"
            }
            EncodingAction::ConvertToUtf8 { snapshot_first: false } => "转换为 UTF-8",
            EncodingAction::Unsupported => "编码无法识别，按只读/二进制处理",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodingReport {
    pub encoding: TextEncoding,
    /// 0–100，启发式置信度。
    pub confidence: u8,
    pub had_errors: bool,
    pub action: EncodingAction,
}

impl EncodingReport {
    pub fn advice(&self) -> &'static str {
        self.action.advice()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub encoding: TextEncoding,
    pub had_errors: bool,
    /// 原文是否带 BOM（解码后已剥离）。
    pub had_bom: bool,
}

fn starts(bytes: &[u8], prefix: &[u8]) -> bool {
    bytes.len() >= prefix.len() && &bytes[..prefix.len()] == prefix
}

fn valid_utf8(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

fn gbk_valid(bytes: &[u8]) -> bool {
    encoding_rs::GBK
        .decode_without_bom_handling_and_without_replacement(bytes)
        .is_some()
}

fn utf16_valid(bytes: &[u8], le: bool) -> bool {
    let enc = if le { encoding_rs::UTF_16LE } else { encoding_rs::UTF_16BE };
    enc.decode_without_bom_handling_and_without_replacement(bytes).is_some()
}

/// 无 BOM 的 UTF-16 探测：ASCII 字符的高字节为 0（LE 在奇数位、BE 在偶数位）。
fn utf16_zero_pattern(bytes: &[u8], le: bool) -> bool {
    if bytes.len() < 4 || bytes.len() % 2 != 0 {
        return false;
    }
    let units = (bytes.len().min(8192)) / 2;
    if units == 0 {
        return false;
    }
    let mut zero_hi = 0usize;
    let mut ascii_lo = 0usize;
    for i in 0..units {
        let lo = bytes[2 * i + if le { 0 } else { 1 }];
        let hi = bytes[2 * i + if le { 1 } else { 0 }];
        if hi == 0 {
            if lo != 0 {
                ascii_lo += 1;
            }
            zero_hi += 1;
        }
    }
    zero_hi * 10 >= units * 2 && ascii_lo * 10 >= units * 2
}

/// 检测编码（默认按 `strip_bom = true` 给建议）。
pub fn detect(bytes: &[u8]) -> EncodingReport {
    detect_with(bytes, true)
}

pub fn detect_with(bytes: &[u8], strip_bom: bool) -> EncodingReport {
    if bytes.is_empty() {
        return EncodingReport {
            encoding: TextEncoding::Utf8,
            confidence: 100,
            had_errors: false,
            action: EncodingAction::OpenAsIs,
        };
    }
    if starts(bytes, &[0xEF, 0xBB, 0xBF]) {
        let body = &bytes[3..];
        return EncodingReport {
            encoding: TextEncoding::Utf8Bom,
            confidence: 100,
            had_errors: !valid_utf8(body),
            action: if strip_bom { EncodingAction::StripBom } else { EncodingAction::OpenAsIs },
        };
    }
    if starts(bytes, &[0xFF, 0xFE]) {
        let body = &bytes[2..];
        return EncodingReport {
            encoding: TextEncoding::Utf16Le,
            confidence: 100,
            had_errors: !utf16_valid(body, true),
            action: EncodingAction::ConvertToUtf8 { snapshot_first: true },
        };
    }
    if starts(bytes, &[0xFE, 0xFF]) {
        let body = &bytes[2..];
        return EncodingReport {
            encoding: TextEncoding::Utf16Be,
            confidence: 100,
            had_errors: !utf16_valid(body, false),
            action: EncodingAction::ConvertToUtf8 { snapshot_first: true },
        };
    }
    if valid_utf8(bytes) {
        return EncodingReport {
            encoding: TextEncoding::Utf8,
            confidence: 100,
            had_errors: false,
            action: EncodingAction::OpenAsIs,
        };
    }
    // 无 BOM UTF-16：只在零字节模式明显时判定，避免把 GBK 误判为 UTF-16。
    if utf16_valid(bytes, true) && utf16_zero_pattern(bytes, true) {
        return EncodingReport {
            encoding: TextEncoding::Utf16Le,
            confidence: 85,
            had_errors: false,
            action: EncodingAction::ConvertToUtf8 { snapshot_first: true },
        };
    }
    if utf16_valid(bytes, false) && utf16_zero_pattern(bytes, false) {
        return EncodingReport {
            encoding: TextEncoding::Utf16Be,
            confidence: 85,
            had_errors: false,
            action: EncodingAction::ConvertToUtf8 { snapshot_first: true },
        };
    }
    if gbk_valid(bytes) {
        let confidence = if bytes.iter().any(|b| *b >= 0x80) { 80 } else { 60 };
        return EncodingReport {
            encoding: TextEncoding::Gbk,
            confidence,
            had_errors: false,
            action: EncodingAction::ConvertToUtf8 { snapshot_first: true },
        };
    }
    EncodingReport {
        encoding: TextEncoding::Unknown,
        confidence: 0,
        had_errors: true,
        action: EncodingAction::Unsupported,
    }
}

/// 解码为 Rust `String`；`Unknown` 用 lossy 解码并标记 `had_errors`。
pub fn decode(bytes: &[u8]) -> Decoded {
    if bytes.is_empty() {
        return Decoded {
            text: String::new(),
            encoding: TextEncoding::Utf8,
            had_errors: false,
            had_bom: false,
        };
    }
    if starts(bytes, &[0xEF, 0xBB, 0xBF]) {
        let body = &bytes[3..];
        let (text, had_errors) = if let Ok(s) = std::str::from_utf8(body) {
            (s.to_string(), false)
        } else {
            (String::from_utf8_lossy(body).into_owned(), true)
        };
        return Decoded {
            text,
            encoding: TextEncoding::Utf8Bom,
            had_errors,
            had_bom: true,
        };
    }
    if starts(bytes, &[0xFF, 0xFE]) {
        let (text, had_errors) = decode_utf16(&bytes[2..], true);
        return Decoded { text, encoding: TextEncoding::Utf16Le, had_errors, had_bom: true };
    }
    if starts(bytes, &[0xFE, 0xFF]) {
        let (text, had_errors) = decode_utf16(&bytes[2..], false);
        return Decoded { text, encoding: TextEncoding::Utf16Be, had_errors, had_bom: true };
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Decoded {
            text: s.to_string(),
            encoding: TextEncoding::Utf8,
            had_errors: false,
            had_bom: false,
        };
    }
    if utf16_valid(bytes, true) && utf16_zero_pattern(bytes, true) {
        let (text, had_errors) = decode_utf16(bytes, true);
        return Decoded { text, encoding: TextEncoding::Utf16Le, had_errors, had_bom: false };
    }
    if utf16_valid(bytes, false) && utf16_zero_pattern(bytes, false) {
        let (text, had_errors) = decode_utf16(bytes, false);
        return Decoded { text, encoding: TextEncoding::Utf16Be, had_errors, had_bom: false };
    }
    if gbk_valid(bytes) {
        let (text, had_errors) = encoding_rs::GBK.decode_without_bom_handling(bytes);
        return Decoded {
            text: text.into_owned(),
            encoding: TextEncoding::Gbk,
            had_errors,
            had_bom: false,
        };
    }
    Decoded {
        text: String::from_utf8_lossy(bytes).into_owned(),
        encoding: TextEncoding::Unknown,
        had_errors: true,
        had_bom: false,
    }
}

fn decode_utf16(body: &[u8], le: bool) -> (String, bool) {
    // 手写 UTF-16 解码：不借 encoding_rs 的编解码器（它对 BOM 的处理与我们的 BOM 判定叠加会错位）。
    let odd = body.len() % 2 != 0;
    let units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| {
            if le {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    match String::from_utf16(&units) {
        Ok(text) => (text, odd),
        Err(_) => (String::from_utf16_lossy(&units), true),
    }
}

/// 编码为字节（`include_bom` 只对 UTF-8/UTF-16 有意义）。
pub fn encode(text: &str, encoding: TextEncoding, include_bom: bool) -> Result<Vec<u8>> {
    // SAFE：未知编码绝不静默按 UTF-8 写回（那会把原字节里的非法序列永久替换成 U+FFFD）。
    if encoding == TextEncoding::Unknown {
        return Err(OrditexError::read_only(
            "原文件编码未知/有损，拒绝编码写回以免替换字符覆盖原始字节；请先显式备份原文件并转换编码",
        ));
    }
    // SAFE：除纯 UTF-8 外，已识别但解码有损的文本会带 U+FFFD；按原编码回写会把替换字符固化。
    // 合法纯 UTF-8 中若本来就有 U+FFFD 不受影响（见下分支）。
    if encoding != TextEncoding::Utf8 && text.contains('\u{FFFD}') {
        return Err(OrditexError::read_only(
            "文本含解码替换字符 U+FFFD（编码有损），拒绝写回覆盖原文件；原始字节已保留，请先备份并显式转换",
        ));
    }
    match encoding {
        TextEncoding::Unknown => unreachable!("rejected above"),
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(text.len() + 3);
            if include_bom || encoding == TextEncoding::Utf8Bom {
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            out.extend_from_slice(text.as_bytes());
            Ok(out)
        }
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => {
            let le = encoding == TextEncoding::Utf16Le;
            let mut out = Vec::with_capacity(text.len() * 2 + 2);
            if include_bom {
                out.extend_from_slice(encoding.bom());
            }
            for unit in text.encode_utf16() {
                let bytes = if le { unit.to_le_bytes() } else { unit.to_be_bytes() };
                out.extend_from_slice(&bytes);
            }
            Ok(out)
        }
        TextEncoding::Gbk => {
            let (bytes, _, had_errors) = encoding_rs::GBK.encode(text);
            if had_errors {
                return Err(OrditexError::general(
                    "文本包含 GBK 无法表示的字符，请先转换为 UTF-8",
                ));
            }
            Ok(bytes.into_owned())
        }
    }
}

/// 把任意已识别编码的字节转成 UTF-8（换行符原样保留）。
pub fn convert_to_utf8(bytes: &[u8], keep_bom: bool) -> Result<Vec<u8>> {
    let decoded = decode(bytes);
    if decoded.encoding == TextEncoding::Unknown {
        return Err(OrditexError::unsupported("编码无法识别，无法转换为 UTF-8"));
    }
    let with_bom = keep_bom && (decoded.had_bom || decoded.encoding == TextEncoding::Utf8Bom);
    encode(&decoded.text, TextEncoding::Utf8, with_bom)
}

/// 检测文件编码（最多读 8 MiB 样本；正文很小时即全文）。
pub fn detect_file(path: &Path) -> Result<EncodingReport> {
    let bytes = read_bytes(path)?;
    let sample_len = bytes.len().min(8 << 20);
    let mut report = detect(&bytes[..sample_len]);
    if sample_len < bytes.len() && report.encoding.is_utf8() && !valid_utf8(&bytes) {
        report = EncodingReport {
            encoding: TextEncoding::Unknown,
            confidence: 0,
            had_errors: true,
            action: EncodingAction::Unsupported,
        };
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_variants() {
        let r = detect("你好\r\n".as_bytes());
        assert_eq!(r.encoding, TextEncoding::Utf8);
        assert_eq!(r.action, EncodingAction::OpenAsIs);

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice("你好".as_bytes());
        let r = detect(&bom);
        assert_eq!(r.encoding, TextEncoding::Utf8Bom);
        assert_eq!(r.action, EncodingAction::StripBom);
        assert_eq!(decode(&bom).text, "你好");
    }

    #[test]
    fn utf16_variants() {
        for enc in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
            let bytes = encode("第一章\r\n海风", enc, true).unwrap();
            let r = detect(&bytes);
            assert_eq!(r.encoding, enc);
            assert!(matches!(r.action, EncodingAction::ConvertToUtf8 { snapshot_first: true }));
            assert_eq!(decode(&bytes).text, "第一章\r\n海风");
        }
    }

    #[test]
    fn gbk_detected() {
        let (bytes, _, err) = encoding_rs::GBK.encode("第一章\r\n海风很咸。\r\n");
        assert!(!err);
        let r = detect(&bytes);
        assert_eq!(r.encoding, TextEncoding::Gbk);
        assert_eq!(decode(&bytes).text, "第一章\r\n海风很咸。\r\n");
        let utf8 = convert_to_utf8(&bytes, false).unwrap();
        assert_eq!(std::str::from_utf8(&utf8).unwrap(), "第一章\r\n海风很咸。\r\n");
    }

    #[test]
    fn binary_is_unknown() {
        let r = detect(&[0x00, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00]);
        assert_eq!(r.encoding, TextEncoding::Unknown);
        assert_eq!(r.action, EncodingAction::Unsupported);
    }

    #[test]
    fn unknown_and_lossy_encodings_refuse_editable_writeback() {
        // 报告里的未知二进制样本：decode 只能给出 lossy 文本；encode 必须拒绝，不得按 UTF-8 覆盖原字节。
        let raw = [0x00u8, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00];
        let d = decode(&raw);
        assert_eq!(d.encoding, TextEncoding::Unknown);
        assert!(d.had_errors && d.text.contains('\u{FFFD}'));
        let before = raw.to_vec();
        let e = encode(&d.text, d.encoding, d.had_bom).unwrap_err();
        assert_eq!(e.code, orditex_core::ErrCode::ReadOnly, "{e}");
        assert!(e.message.contains("未知") || e.message.contains("拒绝"));
        assert_eq!(raw.to_vec(), before, "拒绝发生在编码阶段，调用方无字节可写，原字节保持");

        // 已识别编码但解码有损：UTF-8 BOM 后接非法 0xFF → 带 U+FFFD；按 Utf8Bom 回写会固化替换字符，必须拒绝。
        let bad_utf8 = [0xEFu8, 0xBB, 0xBF, b'a', 0xFF, b'b'];
        let d8 = decode(&bad_utf8);
        assert_eq!(d8.encoding, TextEncoding::Utf8Bom);
        assert!(d8.had_errors && d8.text.contains('\u{FFFD}'));
        let e = encode(&d8.text, d8.encoding, d8.had_bom).unwrap_err();
        assert_eq!(e.code, orditex_core::ErrCode::ReadOnly, "{e}");
        assert!(e.message.contains("U+FFFD") || e.message.contains("有损"));

        // UTF-16 孤立代理项 → replacement char；回写同样拒绝。
        let bad_u16 = [0xFFu8, 0xFE, 0x00, 0xD8];
        let d16 = decode(&bad_u16);
        assert_eq!(d16.encoding, TextEncoding::Utf16Le);
        assert!(d16.had_errors && d16.text.contains('\u{FFFD}'));
        assert_eq!(encode(&d16.text, d16.encoding, d16.had_bom).unwrap_err().code, orditex_core::ErrCode::ReadOnly);

        // 合法纯 UTF-8 本来就含 U+FFFD 字符不算解码损失，仍可正常写回。
        assert_eq!(encode("原文\u{FFFD}保留", TextEncoding::Utf8, false).unwrap(), "原文\u{FFFD}保留".as_bytes());
        // 健康 GBK/UTF-16 正常往返不受影响。
        let gbk = encode("第一章海风", TextEncoding::Gbk, false).unwrap();
        assert_eq!(decode(&gbk).text, "第一章海风");
        let u16le = encode("海风", TextEncoding::Utf16Le, true).unwrap();
        assert_eq!(decode(&u16le).text, "海风");
    }

}
