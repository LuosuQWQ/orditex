//! 文档模型（契约：docs/contracts/05-模块边界与通信.md §Doc）
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::buffer::TextBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocId(pub u64);

/// 多区间选区。v1 只有一个主选区，架构按多区间设计（E4：多选区、不多光标）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    pub ranges: Vec<Range<usize>>,
    pub primary: usize,
}

impl Selection {
    pub fn caret(byte: usize) -> Self {
        Self { ranges: vec![byte..byte], primary: 0 }
    }

    pub fn single(range: Range<usize>) -> Self {
        Self { ranges: vec![range], primary: 0 }
    }

    pub fn count(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_caret(&self) -> bool {
        self.ranges.len() == 1 && self.ranges[0].start == self.ranges[0].end
    }

    /// 排序、合并重叠区间、修正 primary 下标。
    pub fn normalize(&mut self) {
        if self.ranges.is_empty() {
            self.ranges.push(0..0);
            self.primary = 0;
            return;
        }
        let primary_range = self.ranges.get(self.primary).cloned();
        self.ranges.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(self.ranges.len());
        for r in self.ranges.drain(..) {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => {
                    if r.end > last.end {
                        last.end = r.end;
                    }
                }
                _ => merged.push(r),
            }
        }
        self.ranges = merged;
        if let Some(pr) = primary_range {
            self.primary = self
                .ranges
                .iter()
                .position(|r| r.start <= pr.start && r.end >= pr.end)
                .unwrap_or(0);
        } else {
            self.primary = 0;
        }
    }

    /// 打字前调用：丢弃次选区，只留主选区（E4 决定）。
    pub fn fold_to_primary(&mut self) {
        if self.ranges.is_empty() {
            self.ranges.push(0..0);
            self.primary = 0;
            return;
        }
        let idx = self.primary.min(self.ranges.len() - 1);
        let keep = self.ranges[idx].clone();
        self.ranges = vec![keep];
        self.primary = 0;
    }

    pub fn primary_range(&self) -> Range<usize> {
        self.ranges
            .get(self.primary.min(self.ranges.len().saturating_sub(1)))
            .cloned()
            .unwrap_or(0..0)
    }

    pub fn covered_bytes(&self) -> usize {
        self.ranges.iter().map(|r| r.end.saturating_sub(r.start)).sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocFormat {
    Markdown,
    Plain,
    Other(String),
}

impl DocFormat {
    pub fn from_path(path: &Path) -> Self {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("md") | Some("markdown") => DocFormat::Markdown,
            Some("txt") => DocFormat::Plain,
            Some(other) => DocFormat::Other(other.to_string()),
            None => DocFormat::Plain,
        }
    }

    /// 是否走三档格式渲染（只有 Markdown 走）。
    pub fn is_rendered(&self) -> bool {
        matches!(self, DocFormat::Markdown)
    }

    pub fn label(&self) -> &str {
        match self {
            DocFormat::Markdown => "Markdown",
            DocFormat::Plain => "Plain text",
            DocFormat::Other(s) => s.as_str(),
        }
    }
}

pub struct Doc {
    pub id: DocId,
    pub path: PathBuf,
    pub format: DocFormat,
    pub buffer: Box<dyn TextBuffer>,
    pub selection: Selection,
    pub dirty: bool,
    pub readonly: bool,
    /// 上次落盘时的内容哈希，用于 `--expect-hash` 与外部改动检测
    pub last_saved_hash: u64,
}

impl Doc {
    pub fn new(id: DocId, path: PathBuf, buffer: Box<dyn TextBuffer>) -> Self {
        let format = DocFormat::from_path(&path);
        let last_saved_hash = buffer.hash();
        Self {
            id,
            path,
            format,
            buffer,
            selection: Selection::caret(0),
            dirty: false,
            readonly: false,
            last_saved_hash,
        }
    }

    pub fn is_externally_modified(&self) -> bool {
        self.buffer.hash() != self.last_saved_hash && !self.dirty
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
        self.last_saved_hash = self.buffer.hash();
    }
}
