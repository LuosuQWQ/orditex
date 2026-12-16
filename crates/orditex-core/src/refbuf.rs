//! 参考实现：把 String 包成 TextBuffer。
//! 用途：给 P1 之外的包（P2/P5/P6）做测试替身；性能不是目标。
use std::borrow::Cow;
use std::ops::Range;

use crate::buffer::{ChangeSet, TextBuffer};
use crate::error::{OrditexError, Result};

#[derive(Debug, Clone, Default)]
pub struct StringBuffer {
    text: String,
    version: u64,
}

impl StringBuffer {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), version: 1 }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    fn assert_boundary(&self, b: usize) -> Result<()> {
        if b > self.text.len() {
            return Err(OrditexError::out_of_range(format!("偏移 {b} 越界")));
        }
        if !self.text.is_char_boundary(b) {
            return Err(OrditexError::general(format!("偏移 {b} 不在字符边界")));
        }
        Ok(())
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl TextBuffer for StringBuffer {
    fn len_bytes(&self) -> usize {
        self.text.len()
    }

    fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        // **必须收拢到字符边界**：CLI 的 `--range byte:0-byte:1` 或 `--at byte:1`
        // 落在中文/emoji 中间时，`&text[start..end]` 会直接 panic（静态审读 ST-02）。
        // 往内收（start 向后、end 向前）而不是往外扩：宁可少切一个字符，也不要越界。
        let mut end = range.end.min(self.text.len());
        let mut start = range.start.min(end);
        while start > 0 && !self.text.is_char_boundary(start) {
            start -= 1;
        }
        while end > start && !self.text.is_char_boundary(end) {
            end -= 1;
        }
        Cow::Borrowed(&self.text[start..end])
    }

    fn line_count(&self) -> usize {
        self.text.bytes().filter(|b| *b == b'\n').count() + 1
    }

    fn line(&self, line: usize) -> Cow<'_, str> {
        if line == 0 {
            return Cow::Borrowed("");
        }
        self.text
            .split('\n')
            .nth(line - 1)
            .map(|s| Cow::Borrowed(s.trim_end_matches('\r')))
            .unwrap_or(Cow::Borrowed(""))
    }

    fn line_to_byte(&self, line: usize) -> Option<usize> {
        if line == 0 {
            return None;
        }
        if line == 1 {
            return Some(0);
        }
        let mut seen = 1usize;
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                seen += 1;
                if seen == line {
                    return Some(i + 1);
                }
            }
        }
        None
    }

    fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)> {
        if byte > self.text.len() {
            return None;
        }
        let mut line = 1usize;
        let mut col = 1usize;
        for (i, ch) in self.text.char_indices() {
            if i >= byte {
                break;
            }
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        Some((line, col))
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> Result<ChangeSet> {
        self.assert_boundary(range.start)?;
        self.assert_boundary(range.end)?;
        if range.start > range.end {
            return Err(OrditexError::general("区间起点大于终点"));
        }
        let removed = range.end - range.start;
        let v_before = self.version;
        self.text.replace_range(range.clone(), text);
        self.version += 1;
        Ok(ChangeSet {
            dirty: range.start..range.start + text.len(),
            removed_bytes: removed,
            inserted_bytes: text.len(),
            version_before: v_before,
            version_after: self.version,
        })
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn hash(&self) -> u64 {
        fnv1a64(self.text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchor::Anchor;

    fn sample() -> StringBuffer {
        StringBuffer::new("第一行\n第二行\n第三行")
    }

    #[test]
    fn lines_and_offsets() {
        let b = sample();
        assert_eq!(b.line_count(), 3);
        assert_eq!(&*b.line(2), "第二行");
        assert_eq!(b.line_to_byte(2), Some(10));
        assert_eq!(b.byte_to_line_col(10), Some((2, 1)));
    }

    #[test]
    fn replace_updates_version_and_text() {
        let mut b = StringBuffer::new("abcd");
        let cs = b.replace(1..3, "XY").unwrap();
        assert_eq!(b.as_str(), "aXYd");
        assert_eq!(cs.inserted_bytes, 2);
        assert_eq!(cs.removed_bytes, 2);
        assert!(cs.version_after > cs.version_before);
    }

    #[test]
    fn replace_rejects_non_boundary() {
        let mut b = StringBuffer::new("中文");
        assert!(b.replace(1..3, "x").is_err());
    }

    #[test]
    fn anchors_resolve() {
        let b = sample();
        assert_eq!(Anchor::parse("L2:1").unwrap().resolve(&b).unwrap(), 10);
        assert_eq!(Anchor::parse("after:第一行").unwrap().resolve(&b).unwrap(), 9);
        assert_eq!(Anchor::parse("$").unwrap().resolve(&b).unwrap(), b.len_bytes());
    }

    #[test]
    fn hash_changes_with_content() {
        let b1 = sample();
        let b2 = StringBuffer::new("第一行\n第二行\n第三行!");
        assert_ne!(b1.hash(), b2.hash());
    }
}
