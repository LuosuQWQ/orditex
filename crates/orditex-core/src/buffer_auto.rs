//! 按文件大小自动选择实现的缓冲区（GUI / CLI 共用入口）。
//! ≤5MB 用 rope，超过用分片；对外仍是一个 `TextBuffer`。
use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::buffer::{ChangeSet, TextBuffer};
use crate::buffer_chunk::ChunkBuffer;
use crate::buffer_rope::RopeBuffer;
use crate::error::{OrditexError, Result};

/// 超过此大小走分片实现（设计清单 S4：>5MB 关渲染，>50MB 分片编辑）
pub const CHUNK_THRESHOLD: u64 = 5 << 20;

pub enum DocBuffer {
    Rope(RopeBuffer),
    Chunk(ChunkBuffer),
}

impl std::fmt::Debug for DocBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocBuffer::Rope(_) => f.write_str("DocBuffer::Rope"),
            DocBuffer::Chunk(c) => write!(f, "DocBuffer::Chunk({} blocks)", c.block_count()),
        }
    }
}

/// 分片目录约定：`<文件所在目录>/.orditex/chunks/<文件名>/`
pub fn chunks_dir_for(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "untitled".into());
    parent.join(".orditex").join("chunks").join(stem)
}

impl DocBuffer {
    pub fn new_empty() -> Self {
        DocBuffer::Rope(RopeBuffer::new(""))
    }

    pub fn from_text(text: String) -> Self {
        DocBuffer::Rope(RopeBuffer::new(text))
    }

    /// 打开文件；第二个返回值表示分片目录里有未合并内容（上次崩溃），可提示恢复。
    pub fn open(path: &Path) -> Result<(Self, bool)> {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        // 云端占位符（OneDrive 按需文件 / 分层存储）：磁盘上只有元数据，读内容要联网拉。
        // 拿不到内容时绝不能当成"空文件"——用户一保存就把云端那份真内容覆盖成空。
        if crate::cloud::is_placeholder(path) {
            let local = std::fs::read(path).map(|b| b.len()).unwrap_or(0);
            if local == 0 && size > 0 {
                return Err(OrditexError::unsupported(format!(
                    "{} 是云端占位文件（{} 字节未下载到本地）。\
                     请先在资源管理器里右键「始终保留在此设备上」，或联网让它同步完成再打开。",
                    path.display(),
                    size
                )));
            }
        }
        if size > CHUNK_THRESHOLD {
            let (c, recovered) = ChunkBuffer::open(path, chunks_dir_for(path))?;
            Ok((DocBuffer::Chunk(c), recovered))
        } else {
            let text = std::fs::read_to_string(path)
                .map_err(|e| OrditexError::general(format!("读取失败: {e}")))?;
            Ok((DocBuffer::Rope(RopeBuffer::new(text)), false))
        }
    }

    /// 写回磁盘：rope 直接覆盖写，分片走 merge_to（tmp → fsync → rename）
    pub fn save_to(&mut self, dest: &Path) -> Result<()> {
        match self {
            DocBuffer::Rope(r) => {
                let text = r.slice(0..r.len_bytes());
                std::fs::write(dest, text.as_bytes())
                    .map_err(|e| OrditexError::general(format!("写入失败: {e}")))
            }
            DocBuffer::Chunk(c) => c.merge_to(dest),
        }
    }

    /// 内容全文（仅在确实需要时调用；分片会整体读入）
    pub fn to_string_lossy(&self) -> String {
        self.slice(0..self.len_bytes()).to_string()
    }
}

impl TextBuffer for DocBuffer {
    fn len_bytes(&self) -> usize {
        match self {
            DocBuffer::Rope(r) => r.len_bytes(),
            DocBuffer::Chunk(c) => c.len_bytes(),
        }
    }
    fn len_chars(&self) -> usize {
        match self {
            DocBuffer::Rope(r) => r.len_chars(),
            DocBuffer::Chunk(c) => c.len_chars(),
        }
    }
    fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
        match self {
            DocBuffer::Rope(r) => r.slice(range),
            DocBuffer::Chunk(c) => c.slice(range),
        }
    }
    fn line_count(&self) -> usize {
        match self {
            DocBuffer::Rope(r) => r.line_count(),
            DocBuffer::Chunk(c) => c.line_count(),
        }
    }
    fn line(&self, line: usize) -> Cow<'_, str> {
        match self {
            DocBuffer::Rope(r) => r.line(line),
            DocBuffer::Chunk(c) => c.line(line),
        }
    }
    fn line_to_byte(&self, line: usize) -> Option<usize> {
        match self {
            DocBuffer::Rope(r) => r.line_to_byte(line),
            DocBuffer::Chunk(c) => c.line_to_byte(line),
        }
    }
    fn byte_to_line_col(&self, byte: usize) -> Option<(usize, usize)> {
        match self {
            DocBuffer::Rope(r) => r.byte_to_line_col(byte),
            DocBuffer::Chunk(c) => c.byte_to_line_col(byte),
        }
    }
    fn replace(&mut self, range: Range<usize>, text: &str) -> Result<ChangeSet> {
        match self {
            DocBuffer::Rope(r) => r.replace(range, text),
            DocBuffer::Chunk(c) => c.replace(range, text),
        }
    }
    fn version(&self) -> u64 {
        match self {
            DocBuffer::Rope(r) => r.version(),
            DocBuffer::Chunk(c) => c.version(),
        }
    }
    fn hash(&self) -> u64 {
        match self {
            DocBuffer::Rope(r) => r.hash(),
            DocBuffer::Chunk(c) => c.hash(),
        }
    }
    fn is_chunked(&self) -> bool {
        matches!(self, DocBuffer::Chunk(_))
    }
}
