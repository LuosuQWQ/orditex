//! 缓冲区契约（契约：docs/contracts/02-缓冲区接口.md）
//!
//! 所有编辑都必须经过 `TextBuffer::replace`，这是唯一的文本修改入口。
use std::borrow::Cow;
use std::ops::Range;

use crate::error::{OrditexError, Result};

/// 一次编辑的结果。`dirty` 是受影响的字节区间（含新插入内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeSet {
    pub dirty: Range<usize>,
    pub removed_bytes: usize,
    pub inserted_bytes: usize,
    pub version_before: u64,
    pub version_after: u64,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        self.removed_bytes == 0 && self.inserted_bytes == 0
    }
    pub fn delta_bytes(&self) -> isize {
        self.inserted_bytes as isize - self.removed_bytes as isize
    }
}

/// 行优先的文本存储抽象。小文件用 rope，大文件用分片实现，对本 trait 不可见。
pub trait TextBuffer: Send {
    fn len_bytes(&self) -> usize;
    fn len_chars(&self) -> usize;

    /// 取字节区间切片；调用方必须传入 char 边界。
    fn slice(&self, range: Range<usize>) -> Cow<'_, str>;

    fn line_count(&self) -> usize;

    /// 第 `line` 行（1 起）不含换行符的内容。
    fn line(&self, line: usize) -> Cow<'_, str>;

    /// 第 `line` 行（1 起）起始字节偏移。
    fn line_to_byte(&self, line: usize) -> Option<usize>;

    /// 字节偏移 → (行 1 起, 列 1 起，按字符计)。
    fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)>;

    /// 唯一修改入口。返回受影响区间与前后版本号。
    fn replace(&mut self, range: Range<usize>, text: &str) -> Result<ChangeSet>;

    fn version(&self) -> u64;

    /// 内容快速哈希（用于 `--expect-hash` 与外部改动检测）。
    fn hash(&self) -> u64;

    /// 是否走了分片实现（大文件），UI 据此关渲染。
    fn is_chunked(&self) -> bool { false }

    /// 从 `from_byte` 起查找子串，返回绝对字节偏移。
    fn find(&self, needle: &str, from_byte: usize) -> Option<usize> {
        if from_byte > self.len_bytes() || needle.is_empty() {
            return None;
        }
        let hay = self.slice(from_byte..self.len_bytes());
        hay.find(needle).map(|i| from_byte + i)
    }

    /// 一致性自检，测试与诊断用。
    fn check_invariants(&self) -> std::result::Result<(), OrditexError> {
        if self.line_count() == 0 {
            return Err(OrditexError::general("行数不能为 0"));
        }
        Ok(())
    }
}
