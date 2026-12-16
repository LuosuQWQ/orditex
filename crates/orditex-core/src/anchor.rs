//! 锚点：CLI 与 GUI 共用的位置表达（契约：docs/contracts/01-命令表.md §锚点）
use crate::buffer::TextBuffer;
use crate::error::{OrditexError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    /// `L12:3` — 行 1 起，列 1 起（按字符）
    LineCol { line: usize, col: usize },
    /// `byte:1024`
    Byte(usize),
    /// `after:某句` — 定位到该文本之后
    After(String),
    /// `end` / `$`
    End,
}

impl Anchor {
    pub fn parse(raw: &str) -> Result<Anchor> {
        let t = raw.trim();
        if t.is_empty() {
            return Err(OrditexError::general("锚点为空"));
        }
        if t == "$" || t.eq_ignore_ascii_case("end") {
            return Ok(Anchor::End);
        }
        if let Some(rest) = t.strip_prefix("byte:") {
            let b: usize = rest
                .trim()
                .parse()
                .map_err(|_| OrditexError::general(format!("无法解析字节偏移: {rest}")))?;
            return Ok(Anchor::Byte(b));
        }
        if let Some(rest) = t.strip_prefix("after:") {
            if rest.is_empty() {
                return Err(OrditexError::general("after: 后缺少文本"));
            }
            return Ok(Anchor::After(rest.to_string()));
        }
        if let Some(body) = t.strip_prefix('L').or_else(|| t.strip_prefix('l')) {
            let (line_s, col_s) = match body.split_once(':') {
                Some((l, c)) => (l, c),
                None => (body, "1"),
            };
            let line: usize = line_s
                .trim()
                .parse()
                .map_err(|_| OrditexError::general(format!("无法解析行号: {line_s}")))?;
            let col: usize = col_s
                .trim()
                .parse()
                .map_err(|_| OrditexError::general(format!("无法解析列号: {col_s}")))?;
            if line == 0 || col == 0 {
                return Err(OrditexError::general("行号与列号从 1 开始"));
            }
            return Ok(Anchor::LineCol { line, col });
        }
        if let Ok(b) = t.parse::<usize>() {
            return Ok(Anchor::Byte(b));
        }
        Err(OrditexError::general(format!("无法解析锚点: {raw}")))
    }

    /// 解析 `A-B` 形式的区间；`A` 与 `B` 各是一个锚点。
    pub fn parse_range(raw: &str) -> Result<(Anchor, Anchor)> {
        for pat in ["-L", "-l", "-byte:"] {
            if let Some(i) = raw.find(pat) {
                let (a, b) = raw.split_at(i);
                return Ok((Anchor::parse(a)?, Anchor::parse(&b[1..])?));
            }
        }
        if let Some((a, b)) = raw.split_once('-') {
            return Ok((Anchor::parse(a)?, Anchor::parse(b)?));
        }
        Err(OrditexError::general(format!("无法解析区间: {raw}")))
    }

    /// 解析成绝对字节偏移。
    pub fn resolve(&self, buf: &dyn TextBuffer) -> Result<usize> {
        match self {
            Anchor::Byte(b) => {
                if *b > buf.len_bytes() {
                    return Err(OrditexError::out_of_range(format!(
                        "字节偏移 {b} 超出文件长度 {}",
                        buf.len_bytes()
                    )));
                }
                // 落点必须是字符边界：`--at byte:1` 在中文文档里就是"第一个字中间"，
                // 放过去会让后面的 replace/slice 直接 panic（ST-02）。这里就拒掉，报错说人话。
                // TextBuffer 没暴露 is_char_boundary：拿"全文切片"来判断（整段不会触发收拢）
                let whole = buf.slice(0..buf.len_bytes());
                if !whole.is_char_boundary(*b) {
                    return Err(OrditexError::out_of_range(format!(
                        "字节偏移 {b} 不在字符边界上（在第 {} 个字节处会把一个字符切开）",
                        *b
                    )));
                }
                Ok(*b)
            }
            Anchor::LineCol { line, col } => {
                let start = buf
                    .line_to_byte(*line)
                    .ok_or_else(|| OrditexError::not_found(format!("第 {line} 行不存在")))?;
                let text = buf.line(*line);
                let mut byte = start;
                let mut seen = 1usize;
                for ch in text.chars() {
                    if seen >= *col {
                        break;
                    }
                    byte += ch.len_utf8();
                    seen += 1;
                }
                Ok(byte)
            }
            Anchor::After(needle) => {
                let at = buf
                    .find(needle, 0)
                    .ok_or_else(|| OrditexError::not_found(format!("找不到锚点文本: {needle}")))?;
                Ok(at + needle.len())
            }
            Anchor::End => Ok(buf.len_bytes()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_line_col() {
        assert_eq!(Anchor::parse("L12:3").unwrap(), Anchor::LineCol { line: 12, col: 3 });
        assert_eq!(Anchor::parse("L7").unwrap(), Anchor::LineCol { line: 7, col: 1 });
    }

    #[test]
    fn parse_byte_and_text() {
        assert_eq!(Anchor::parse("byte:1024").unwrap(), Anchor::Byte(1024));
        assert_eq!(Anchor::parse("after:第一句").unwrap(), Anchor::After("第一句".into()));
        assert_eq!(Anchor::parse("$").unwrap(), Anchor::End);
    }

    #[test]
    fn parse_range_forms() {
        let (a, b) = Anchor::parse_range("L1:1-L2:5").unwrap();
        assert_eq!(a, Anchor::LineCol { line: 1, col: 1 });
        assert_eq!(b, Anchor::LineCol { line: 2, col: 5 });
    }

    #[test]
    fn reject_bad_input() {
        assert!(Anchor::parse("").is_err());
        assert!(Anchor::parse("L0:1").is_err());
        assert!(Anchor::parse("after:").is_err());
    }
}
