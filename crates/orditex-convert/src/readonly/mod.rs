//! 只读格式：epub / mobi，统一产出 [`ReadonlyDoc`]。
//!
//! PDF 只读能力已于 2026-12-14 撤掉（见 `docs/00` S4 修订）：
//! 它一个功能就要拉 73 个 crate，而纯文本编辑器里 pdf 只能看不能改。

pub mod epub;
pub mod html_text;
pub mod mobi;

use std::path::Path;

use orditex_core::{OrditexError, Result};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadonlyFormat {
    Epub,
    Mobi,
}

#[derive(Debug, Clone, Serialize)]
pub struct TocEntry {
    pub level: usize,
    pub title: String,
    pub href: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Chapter {
    pub title: String,
    pub href: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReadonlyDoc {
    pub format: ReadonlyFormat,
    pub title: String,
    pub author: String,
    pub toc: Vec<TocEntry>,
    /// epub/mobi：章节（一页 = 一章）。
    pub chapters: Vec<Chapter>,
}

impl ReadonlyDoc {
    pub fn page_count(&self) -> usize {
        self.chapters.len()
    }

    pub fn full_text(&self) -> String {
        let mut s = String::new();
        for c in &self.chapters {
            if !s.is_empty() {
                s.push('\n');
            }
            s.push_str(&c.text);
            s.push('\n');
        }
        s
    }
}

pub fn read_path(path: &Path) -> Result<ReadonlyDoc> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "epub" => epub::read_epub(path),
        "mobi" | "azw3" | "azw" => mobi::read_mobi(path),
        _ => {
            let data = std::fs::read(path)
                .map_err(|e| OrditexError::general(format!("读取 {} 失败：{e}", path.display())))?;
            if data.len() > 60 && &data[60..68] == b"BOOKMOBI" {
                mobi::read_mobi_bytes(&data, path)
            } else if data.starts_with(b"PK") {
                epub::read_epub_bytes(&data, path)
            } else {
                Err(OrditexError::unsupported(format!(
                    "无法识别的只读格式：{}（支持 epub/mobi）",
                    path.display()
                )))
            }
        }
    }
}
