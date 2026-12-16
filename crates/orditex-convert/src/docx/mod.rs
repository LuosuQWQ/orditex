//! Word（.docx）转换：导出、导入、外科式补丁。

pub mod patch;
pub mod pkg;
pub mod read;
pub mod report;
mod write;

use std::path::{Path, PathBuf};

use orditex_core::Result;

pub use patch::{
    extract_text_layer, patch_docx_edits_bytes, patch_docx_text, patch_docx_text_bytes, PatchReport,
    TextEdit,
};
pub use read::{docx_to_md, docx_to_md_bytes, ImportResult};
pub use report::{Degradation, DegradationKind, DegradationReport};
pub use write::{md_to_docx, md_to_docx_with, md_to_docx_with_images};

/// 导出选项。`reference` 是可选模板：复用它的 `styles.xml`（字体/字号/颜色）
/// 与 `sectPr`（纸张/页边距），语义样式缺失时补内置定义。
#[derive(Debug, Clone, Default)]
pub struct DocxOptions {
    pub reference: Option<PathBuf>,
    pub title: Option<String>,
    pub creator: Option<String>,
    /// 解析 md 图片相对路径的基准目录（旧接口用）。
    /// 走 `md_to_docx_with_images` 且传入 `Some(images)` 时以 `images.base_dir` 为准，本字段被忽略。
    pub base_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DocxExport {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

impl DocxExport {
    pub fn write(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    orditex_core::OrditexError::general(format!("创建目录 {} 失败：{e}", parent.display()))
                })?;
            }
        }
        std::fs::write(path, &self.bytes).map_err(|e| {
            orditex_core::OrditexError::general(format!("写入 {} 失败：{e}", path.display()))
        })
    }
}

pub fn md_to_docx_file(source: &str, path: &Path) -> Result<DocxExport> {
    let opts = DocxOptions {
        base_dir: path.parent().map(|p| p.to_path_buf()),
        ..Default::default()
    };
    let export = md_to_docx_with(source, &opts)?;
    export.write(path)?;
    Ok(export)
}
