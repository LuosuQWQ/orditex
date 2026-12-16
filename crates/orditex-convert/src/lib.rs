//! 转换器（P5）：md 与 docx/html/plain 互转，docx 外科式补丁，epub/mobi/pdf 只读。
//!
//! 设计原则见 docs/06-文本格式分离.md：
//! - 语义进文本，外观进模板；
//! - docx 导入只承诺支持子集，超出子集的内容进 DegradationReport，不静默丢；
//! - docx 补丁是"搬运路线"：只改目标 w:t 的原始字节，其余 zip 条目逐字节照抄。
//!
//! 两条互斥的 docx 路线（docs/06 第 4 节）：
//! - 语义路线（md_to_docx / docx_to_md）：理解结构、重排样式，外观由我们的模板决定；
//! - 搬运路线（patch_docx_text / patch_docx_edits_bytes）：绝不重建文档，
//!   只替换目标 w:t 的内部字节，其余 zip 条目用 raw_copy_file 逐字节照抄。

pub mod compile;
pub mod docx;
pub mod html;
/// F-14 图片导出上下文（crate 内部实现细节不对外，只导出 `ImageExport` 与默认上限）。
mod images;
pub mod md;
pub mod plain;
pub mod readonly;
pub mod xml;

pub use compile::{
    compile_book, compile_markdown, count_words, transform_body, validate_heading_level, volume_level,
    ChapterStats, CompileChapter, CompileFormats, CompileOptions, CompiledBook, CompileStats,
    DEFAULT_HEADING_LEVEL, MAX_HEADING_LEVEL, MAX_MARKDOWN_HEADING, MIN_HEADING_LEVEL,
};
pub use docx::{
    docx_to_md, docx_to_md_bytes, extract_text_layer, md_to_docx, md_to_docx_file, md_to_docx_with,
    md_to_docx_with_images, patch_docx_edits_bytes, patch_docx_text, patch_docx_text_bytes, Degradation,
    DegradationKind, DegradationReport, DocxExport, DocxOptions, ImportResult, PatchReport, TextEdit,
};
pub use html::{md_to_html, md_to_html_fragment, md_to_html_with_images};
pub use images::{ImageExport, DEFAULT_MAX_WIDTH};
pub use md::{parse as parse_markdown, parse_inlines, to_markdown, Block, Inline, ListItem, Table};
pub use plain::md_to_plain;
pub use readonly::{read_path, Chapter, ReadonlyDoc, ReadonlyFormat, TocEntry};

use std::path::Path;

use orditex_core::Result;

/// 语义路线的导出目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Docx,
    Html,
    Plain,
    Markdown,
}

impl Target {
    /// 由扩展名推断目标；不认识返回 None。
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "docx" => Some(Target::Docx),
            "html" | "htm" => Some(Target::Html),
            "txt" | "text" => Some(Target::Plain),
            "md" | "markdown" => Some(Target::Markdown),
            _ => None,
        }
    }

    pub fn for_path(path: &Path) -> Option<Self> {
        path.extension().and_then(|e| Self::from_ext(&e.to_string_lossy()))
    }
}

/// 导出产物：文本目标给字符串，docx 给字节加警告。
#[derive(Debug, Clone)]
pub enum Exported {
    Text(String),
    Docx(DocxExport),
}

impl Exported {
    pub fn warnings(&self) -> &[String] {
        match self {
            Exported::Text(_) => &[],
            Exported::Docx(e) => &e.warnings,
        }
    }
}

/// 语义路线导出。markdown 目标走规范序列化（docs/06 规则 3）。
///
/// 等价于 `export_with_images(source, target, opts, None)`：docx 仍会按 `opts.base_dir`
/// 尝试嵌入本地图片（自然宽，列宽上限默认 640）；html / plain 保持旧输出不变。
pub fn export(source: &str, target: Target, opts: &DocxOptions) -> Result<Exported> {
    export_with_images(source, target, opts, None)
}

/// F-14：带图片上下文的整篇导出（GUI 的 `export_to` 走这里）。
///
/// - `Docx`：图片真正嵌入 `word/media/` + drawing（宽度按 `images` 烘进 `wp:extent`）；
///   `images == None` 时沿用 `opts.base_dir` / 自然宽 / 上限 640（与旧接口一致）。
///   `images == Some` 时以 `images.base_dir` 为基准目录（不再看 `opts.base_dir`）。
/// - `Html`：独占一行的图片内嵌成 Base64 data URI，自包含；缺图/远程降级为 alt + 说明。
///   `images == None` 时与旧 `md_to_html` 逐字节一致。
/// - `Plain`：始终是 `[图: p]`（p 为规范化后的路径），宽度不进纯文本，`images` 被忽略。
/// - `Markdown`：规范序列化，不嵌图片、不看 `images`。
pub fn export_with_images(
    source: &str,
    target: Target,
    opts: &DocxOptions,
    images: Option<&ImageExport>,
) -> Result<Exported> {
    Ok(match target {
        Target::Markdown => Exported::Text(md::to_markdown(&md::parse(source))),
        Target::Html => Exported::Text(md_to_html_with_images(source, images)),
        Target::Plain => Exported::Text(md_to_plain(source)),
        Target::Docx => Exported::Docx(md_to_docx_with_images(source, opts, images)?),
    })
}

/// 打开任意受支持的文件：docx 走语义导入，epub/mobi/pdf 走只读。
pub fn open(path: &Path) -> Result<Opened> {
    if is_docx(path) {
        Ok(Opened::Markdown(docx_to_md(path)?))
    } else {
        Ok(Opened::Readonly(read_path(path)?))
    }
}

fn is_docx(path: &Path) -> bool {
    matches!(
        path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref(),
        Some("docx") | Some("docm") | Some("doc")
    )
}

#[derive(Debug, Clone)]
pub enum Opened {
    /// docx 语义导入：正文、块结构、降级报告一起交出去。
    /// 报告必须跟着结果走——不给上层的报告等于没写（docs/06 规则 2 的可执行部分）。
    Markdown(ImportResult),
    Readonly(ReadonlyDoc),
}

impl Opened {
    /// 导入后的正文。只读格式没有 md 正文，返回 None。
    pub fn markdown(&self) -> Option<&str> {
        match self {
            Opened::Markdown(r) => Some(&r.markdown),
            Opened::Readonly(_) => None,
        }
    }

    /// 降级报告：GUI 状态栏/提示条直接用它，不必解构整棵树。
    /// 只读格式（epub/mobi/pdf）不走降级路线，返回 None。
    pub fn report(&self) -> Option<&DegradationReport> {
        match self {
            Opened::Markdown(r) => Some(&r.report),
            Opened::Readonly(_) => None,
        }
    }
}
