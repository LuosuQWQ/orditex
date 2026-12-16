//! 生产级缓冲区：ropey 实现的 RopeBuffer。
//! 契约见 docs/contracts/02-缓冲区接口.md；语义与 `refbuf::StringBuffer` 对齐（用于对拍）。
use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;

use crate::buffer::{ChangeSet, TextBuffer};
use crate::error::{OrditexError, Result};

#[derive(Debug, Clone)]
pub struct RopeBuffer {
    rope: Rope,
    version: u64,
}

impl Default for RopeBuffer {
    fn default() -> Self {
        Self { rope: Rope::new(), version: 1 }
    }
}

impl RopeBuffer {
    pub fn new(text: impl AsRef<str>) -> Self {
        Self { rope: Rope::from_str(text.as_ref()), version: 1 }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// 是否落在 char 边界：0 / len / 非 UTF-8 续字节
    pub fn is_char_boundary(&self, b: usize) -> bool {
        if b == 0 || b == self.rope.len_bytes() {
            return true;
        }
        matches!(self.rope.get_byte(b), Some(x) if (x & 0xC0) != 0x80)
    }

    fn assert_boundary(&self, b: usize) -> Result<()> {
        if b > self.rope.len_bytes() {
            return Err(OrditexError::out_of_range(format!("偏移 {b} 越界")));
        }
        if !self.is_char_boundary(b) {
            return Err(OrditexError::general(format!("偏移 {b} 不在字符边界")));
        }
        Ok(())
    }
}

pub(crate) fn fnv1a64_rope(rope: &Rope) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for chunk in rope.chunks() {
        for b in chunk.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

impl TextBuffer for RopeBuffer {
    fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        let end = range.end.min(self.rope.len_bytes());
        let start = range.start.min(end);
        if start == end {
            return Cow::Borrowed("");
        }
        // 夹到字符边界（调用方传错也不要 panic）
        let mut a = start;
        while a > 0 && !self.is_char_boundary(a) {
            a -= 1;
        }
        let mut b = end;
        while b > a && !self.is_char_boundary(b) {
            b -= 1;
        }
        if a == b {
            return Cow::Borrowed("");
        }
        Cow::Owned(self.rope.byte_slice(a..b).to_string())
    }

    fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    fn line(&self, line: usize) -> Cow<'_, str> {
        if line == 0 || line > self.rope.len_lines() {
            return Cow::Borrowed("");
        }
        let s = self.rope.line(line - 1).to_string();
        Cow::Owned(s.trim_end_matches('\n').trim_end_matches('\r').to_string())
    }

    fn line_to_byte(&self, line: usize) -> Option<usize> {
        if line == 0 || line > self.rope.len_lines() {
            return None;
        }
        Some(self.rope.line_to_byte(line - 1))
    }

    fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)> {
        if byte > self.rope.len_bytes() {
            return None;
        }
        let line0 = self.rope.byte_to_line(byte);
        let line_start = self.rope.line_to_byte(line0);
        let ch_start = self.rope.byte_to_char(line_start);
        let ch_here = self.rope.byte_to_char(byte);
        Some((line0 + 1, ch_here - ch_start + 1))
    }

    fn replace(&mut self, range: Range<usize>, text: &str) -> Result<ChangeSet> {
        self.assert_boundary(range.start)?;
        self.assert_boundary(range.end)?;
        if range.start > range.end {
            return Err(OrditexError::general("区间起点大于终点"));
        }
        let removed = range.end - range.start;
        let v_before = self.version;
        let ca = self.rope.byte_to_char(range.start);
        let cb = self.rope.byte_to_char(range.end);
        if ca != cb {
            self.rope.remove(ca..cb);
        }
        if !text.is_empty() {
            self.rope.insert(ca, text);
        }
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
        fnv1a64_rope(&self.rope)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::refbuf::StringBuffer;

    fn next_rand(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn boundary_down(a: &RopeBuffer, mut at: usize) -> usize {
        while at > 0 && !a.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    #[test]
    fn random_edits_match_reference() {
        let seed = "第一行\n第二行 abc\n第三行\n";
        let mut a = RopeBuffer::new(seed);
        let mut b = StringBuffer::new(seed);
        let mut st = 0x1234_5678_9abc_def0u64;

        for i in 0..10_000u32 {
            let len = a.len_bytes();
            let pos = if len == 0 { 0 } else { boundary_down(&a, (next_rand(&mut st) as usize) % (len + 1)) };
            let mut end = if len == 0 { 0 } else { (next_rand(&mut st) as usize) % (len + 1) };
            if end < pos {
                end = pos;
            }
            let end = boundary_down(&a, end);
            let ins = match next_rand(&mut st) % 4 {
                0 => "",
                1 => "x",
                2 => "中",
                _ => "ab\n",
            };
            let ra = a.replace(pos..end, ins);
            let rb = b.replace(pos..end, ins);
            assert_eq!(ra.is_ok(), rb.is_ok(), "第 {i} 次结果不一致 pos={pos} end={end}");
            if ra.is_err() {
                continue;
            }
            assert_eq!(a.len_bytes(), b.len_bytes(), "第 {i} 次长度");
            assert_eq!(a.hash(), b.hash(), "第 {i} 次 hash");
            assert_eq!(a.line_count(), b.line_count(), "第 {i} 次行数");
        }
    }

    #[test]
    fn line_queries_match_reference() {
        let text = "a\r\nb\n\n中文行\n";
        let a = RopeBuffer::new(text);
        let b = StringBuffer::new(text);
        assert_eq!(a.line_count(), b.line_count());
        for i in 0..=a.line_count() + 2 {
            assert_eq!(&*a.line(i), &*b.line(i), "line({i})");
            assert_eq!(a.line_to_byte(i), b.line_to_byte(i), "line_to_byte({i})");
        }
        for byte in 0..=text.len() {
            if text.is_char_boundary(byte) {
                assert_eq!(a.byte_to_line_col(byte), b.byte_to_line_col(byte), "byte {byte}");
            }
        }
    }

    #[test]
    fn version_increases_monotonically() {
        let mut a = RopeBuffer::new("abc");
        let v0 = a.version();
        a.replace(0..0, "x").unwrap();
        a.replace(0..1, "").unwrap();
        assert_eq!(a.version(), v0 + 2);
    }

    #[test]
    fn head_insert_is_cheap_on_large_rope() {
        let big = "0123456789abcdef\n".repeat(1_000_000);
        let mut a = RopeBuffer::new(&big);
        let t = std::time::Instant::now();
        a.replace(0..0, "X").unwrap();
        let dt = t.elapsed();
        eprintln!("[bench] 20MB rope 头部插入: {dt:?}");
        assert!(dt.as_millis() < 50, "头部插入耗时 {dt:?}");
    }
}


