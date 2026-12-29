//! # orditex-core — 契约层（P0）
//!
//! 冻结内容：
//! - [`buffer::TextBuffer`]：唯一文本修改入口
//! - [`doc::Doc`] / [`doc::Selection`]：文档与多区间选区
//! - [`anchor::Anchor`]：CLI 与 GUI 共用的位置表达
//! - [`command`]：命令表（GUI 命令面板 / 快捷键 / CLI / MCP 共用）
//! - [`layout`]：磁盘格式（project.json / wal / snapshot / chunk）
//! - [`error`]：错误码 = 进程退出码
//!
//! 改动这些类型 = 所有工序包返工。改之前先读 docs/contracts/。

pub mod anchor;
pub mod buffer;
pub mod buffer_auto;
pub mod cloud;
pub mod buffer_chunk;
pub mod buffer_rope;
pub mod blocks;
pub mod buffer_undo;
pub mod command;
pub mod doc;
pub mod error;
pub mod layout;
pub mod refbuf;

pub use anchor::Anchor;
pub use buffer::{ChangeSet, TextBuffer};
pub use buffer_auto::{chunks_dir_for, DocBuffer, CHUNK_THRESHOLD};
pub use buffer_chunk::ChunkBuffer;
pub use buffer_rope::RopeBuffer;
pub use buffer_undo::{UndoApplied, UndoStack};
pub use command::{CommandArgs, CommandId, CommandSpec, Danger};
pub use doc::{Doc, DocFormat, DocId, Selection};
pub use error::{ErrCode, OrditexError, Result};
pub use refbuf::StringBuffer;

/// 契约版本：任何 breaking change 都要 +1，并在 docs/contracts/CHANGELOG.md 记一行。
pub const CONTRACT_VERSION: u32 = 1;



