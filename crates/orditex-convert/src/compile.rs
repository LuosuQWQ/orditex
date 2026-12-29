//! F-21 成稿 Compile：把按 Binder 顺序排好的章节合成一本书（md + 可选 docx / html）。
//!
//! 纯函数，不碰工程、不写盘：调用方（CLI / 之后的 GUI）负责按 manifest 顺序收集
//! [`CompileChapter`]，本模块只做「合成 + 字数」。
//!
//! # 合成规则
//!
//! - **前置页**（`front_matter = true`，默认）：书名一行 `# {book_title}`（恒为 H1；
//!   空书名省略），有作者时一行 `*作者：{author}*`（空作者省略）。书名/作者都是空就整页省略。
//! - **卷标题**：`chapter.volume` 非空、且与上一章不同 → 出一次 `#` × 卷级 + 卷名。
//!   卷级 = `max(1, 章级别 - 1)`：章级别 1 时卷与章同为 H1（不降），2 时卷 H1 / 章 H2，
//!   3 时卷 H2 / 章 H3。
//! - **章标题**：`chapter.title`，`#` 个数恒等于 `heading_level`（1..=3，默认 1）。空标题不出行。
//! - **章正文**：保留源 markdown 原样（只规整换行与首尾空行），章内已有的 ATX 标题
//!   （`#`..`######`）整体顺移 `heading_level` 级：H1→H(1+L)、H2→H(2+L)…封顶 H6，
//!   相对层级不变；围栏代码块（``` / ~~~，含引用块里的围栏）里的 `#` 一律不动。
//!   `include_subheadings = false` 时删掉章内标题行（只影响编译产物，不改源文件）。
//! - 各块（前置页 / 卷标题 / 章标题 / 章正文）之间恰好一个空行，文件末尾一个换行；
//!   空章列表不崩：只有前置页（或空串）。
//!
//! # 字数口径
//!
//! - `words`：与 `orditex_store::count_words` 完全一致 —— CJK 字符（汉字/假名/谚文）各计 1，
//!   连续的非 CJK 字母数字串计 1 个词，标点/空白只是分隔符。
//! - `chars`：Unicode 标量个数（含标点与空白，`\r\n` 算 2 个），与 `doc.stat` 的 `chars` 一致。
//! - 只统计**纳入成稿的各章正文**（`CompileChapter::markdown` 原文），不含自动生成的书名、
//!   作者行、卷名与章标题。全书 = 各章之和。
//!
//! # docx / html
//!
//! 复用既有导出管线：[`crate::md_to_docx_with_images`] 与 [`crate::md_to_html_with_images`]，
//! 输入是合成后的整本 markdown；`ImageExport` 原样透传（docx 的缺图等降级 warning 会并入
//! [`CompiledBook::warnings`]）。`DocxOptions` 的 `reference` 保持调用方给的值（默认 None）；
//! 书名/作者在 `title` / `creator` 未显式指定时补上。

use std::path::{Component, Path};

use orditex_core::{OrditexError, Result};
use serde::Serialize;

use crate::docx::{md_to_docx_with_images, DocxOptions};
use crate::html::md_to_html_with_images;
use crate::images::ImageExport;

/// 章标题允许的最小级别。
pub const MIN_HEADING_LEVEL: u8 = 1;
/// 章标题允许的最大级别。
pub const MAX_HEADING_LEVEL: u8 = 3;
/// 章标题默认级别（H1）。
pub const DEFAULT_HEADING_LEVEL: u8 = MIN_HEADING_LEVEL;
/// 正文标题顺移后封顶的 markdown 标题级数。
pub const MAX_MARKDOWN_HEADING: u8 = 6;

/// 一章的输入：标题 + markdown 正文 + 可选卷名 / 工程相对路径。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileChapter {
    /// 章标题（纯文本，不含 `#`）。为空时该章不出章标题行。
    pub title: String,
    /// 章正文 markdown（不含章标题；里面的 `#` 标题会被顺移）。只读，不会被修改。
    pub markdown: String,
    /// 卷名。连续同卷的章节只出一次卷标题；`None` / 空白表示不属于任何卷（不出卷标题）。
    pub volume: Option<String>,
    /// 工程相对路径：用于字数表 / 诊断，也供 `compile_book` 导出 docx/html 时定位章节目录。
    pub path: Option<String>,
}

impl CompileChapter {
    /// 只有标题和正文的一章（不属于任何卷、没有路径）。
    pub fn new(title: impl Into<String>, markdown: impl Into<String>) -> Self {
        Self { title: title.into(), markdown: markdown.into(), volume: None, path: None }
    }

    /// 设置卷名。
    pub fn with_volume(mut self, volume: impl Into<String>) -> Self {
        self.volume = Some(volume.into());
        self
    }

    /// 设置工程相对路径（字数表，以及整书导出时的章节目录图片解析）。
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}

/// 要生成哪些产物。`markdown` 只影响调用方写不写 `.md`：合成后的 markdown 总是生成
/// （它是 docx / html 的输入，[`CompiledBook::markdown`] 恒可用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompileFormats {
    pub markdown: bool,
    pub docx: bool,
    pub html: bool,
}

impl CompileFormats {
    /// md + docx + html（默认）。
    pub const ALL: Self = Self { markdown: true, docx: true, html: true };

    pub const fn all() -> Self {
        Self::ALL
    }
    pub const fn none() -> Self {
        Self { markdown: false, docx: false, html: false }
    }
    pub const fn only_markdown() -> Self {
        Self { markdown: true, docx: false, html: false }
    }
    pub const fn only_docx() -> Self {
        Self { markdown: false, docx: true, html: false }
    }
    pub const fn only_html() -> Self {
        Self { markdown: false, docx: false, html: true }
    }
    /// 一个产物都不要（仍会合成 markdown / 统计，只是 docx 与 html 为 None）。
    pub const fn is_empty(&self) -> bool {
        !self.markdown && !self.docx && !self.html
    }
}

impl Default for CompileFormats {
    fn default() -> Self {
        Self::ALL
    }
}

/// 成稿编译选项。`Default`：空书名/空作者、章标题 H1、带前置页、带章内标题、三种产物全要、
/// 默认 `DocxOptions`、不带图片上下文。
#[derive(Debug, Clone)]
pub struct CompileOptions {
    /// 书名。缺省（空串）时前置页不出书名行。
    pub book_title: String,
    /// 作者。空串时前置页不出作者行。
    pub author: String,
    /// 章标题级别：1..=3，默认 1（H1）。非法值 [`compile_book`] 返回错误。
    pub heading_level: u8,
    /// 是否输出前置页（书名 / 作者行），默认 true。
    pub front_matter: bool,
    /// 是否保留章内标题（会顺移级别），默认 true；false 时删掉章内标题行。
    pub include_subheadings: bool,
    /// 要生成哪些产物，默认 [`CompileFormats::ALL`]。
    pub formats: CompileFormats,
    /// 透传给 docx 导出（默认 `DocxOptions::default()`：reference None）。
    /// `title` / `creator` 未给时用书名 / 作者补上。
    pub docx: DocxOptions,
    /// 图片上下文（工程根/回退目录、宽度覆盖、列宽上限），docx 与 html 共用；None 时图片按旧行为降级。
    /// `base_dir` 是回退根目录；有 `CompileChapter.path` 的章节先按章节目录解析本地相对图片。
    pub images: Option<ImageExport>,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            book_title: String::new(),
            author: String::new(),
            heading_level: DEFAULT_HEADING_LEVEL,
            front_matter: true,
            include_subheadings: true,
            formats: CompileFormats::ALL,
            docx: DocxOptions::default(),
            images: None,
        }
    }
}

impl CompileOptions {
    /// 以书名开头的默认选项，方便链式改字段。
    pub fn new(book_title: impl Into<String>) -> Self {
        Self { book_title: book_title.into(), ..Self::default() }
    }
}

/// 单章字数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChapterStats {
    pub title: String,
    /// 所属卷名（输入里的 `volume`；空白视为 None）。
    pub volume: Option<String>,
    /// 工程相对路径（输入里的 `path`，原样带出）。
    pub path: Option<String>,
    /// 字数：CJK 按字 + 连续拉丁字母/数字串按词（与 `orditex_store::count_words` 同口径）。
    pub words: usize,
    /// 字符数：Unicode 标量个数（含标点与空白，与 `doc.stat` 的 chars 同口径）。
    pub chars: usize,
}

/// 全书字数汇总（只统计纳入成稿的各章正文；不含自动生成的标题/作者行）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CompileStats {
    /// 纳入成稿的章数（= 输入章节数）。
    pub chapters: usize,
    /// 出过卷标题的卷数（连续同卷只算一次；同一卷名被拆成两段会算两次）。
    pub volumes: usize,
    /// 全书字数（各章 words 之和）。
    pub total_words: usize,
    /// 全书字符数（各章 chars 之和）。
    pub total_chars: usize,
    /// 按成稿顺序的逐章统计。
    pub per_chapter: Vec<ChapterStats>,
}

/// 编译产物。
#[derive(Debug, Clone)]
pub struct CompiledBook {
    /// 合成后的整本 markdown（恒生成；UTF-8 文本，文件末尾一个换行，空书为空串）。
    pub markdown: String,
    /// docx 字节；仅当 `formats.docx == true` 时生成。
    pub docx: Option<Vec<u8>>,
    /// 自包含 html；仅当 `formats.html == true` 时生成。
    pub html: Option<String>,
    /// 字数汇总。
    pub stats: CompileStats,
    /// 降级 / 提示（目前来自 docx 导出：缺图、坏图、远程图等）。
    pub warnings: Vec<String>,
}

/// 章标题的字号层级是否合法（1..=3）。
pub fn validate_heading_level(level: u8) -> Result<()> {
    if (MIN_HEADING_LEVEL..=MAX_HEADING_LEVEL).contains(&level) {
        Ok(())
    } else {
        Err(OrditexError::general(format!(
            "章标题级别 heading_level 必须在 {MIN_HEADING_LEVEL}..={MAX_HEADING_LEVEL}，收到 {level}"
        )))
    }
}

/// 卷标题级别：比章标题高一级；章标题已是 H1 时卷也取 H1（不降）。
pub fn volume_level(chapter_level: u8) -> u8 {
    let l = chapter_level.clamp(MIN_HEADING_LEVEL, MAX_HEADING_LEVEL);
    l.saturating_sub(1).max(MIN_HEADING_LEVEL)
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF |
        0x3040..=0x30FF | 0xAC00..=0xD7AF | 0x20000..=0x2FA1F)
}

/// 字数：CJK 字符按字计，拉丁字母/数字连续串按词计。
///
/// 与 `orditex_store::util::count_words` 逐行同算法（convert 不能依赖 store，故在此保留一份；
/// 两边改动需同步）。
pub fn count_words(text: &str) -> u32 {
    let mut words: u32 = 0;
    let mut in_word = false;
    for c in text.chars() {
        if is_cjk(c) {
            words = words.saturating_add(1);
            in_word = false;
        } else if c.is_alphanumeric() {
            if !in_word {
                words = words.saturating_add(1);
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    words
}

/// 把一段文本压成单行纯文本（标题用）：任意空白串折成一个空格，首尾去空白。
fn one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 去掉首尾的空白行（只裁整行空白，不动行内缩进 / 行尾两个空格的硬换行）。
fn trim_blank_edges(s: &str) -> String {
    let lines: Vec<&str> = s.split('\n').collect();
    let mut a = 0usize;
    let mut b = lines.len();
    while a < b && lines[a].trim().is_empty() {
        a += 1;
    }
    while b > a && lines[b - 1].trim().is_empty() {
        b -= 1;
    }
    lines[a..b].join("\n")
}

/// 拆出行首的引用前缀（可多层 `>`）：返回（引用深度, 内层内容）。内容之后的所有字节原样保留。
fn split_quote_prefix(line: &str) -> (usize, &str) {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    loop {
        let mut j = i;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'>' {
            i = j + 1;
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
            depth += 1;
        } else {
            break;
        }
    }
    (depth, &line[i..])
}

/// 围栏开头（与 `md::fence_open` 同规则：trim_start 后 >=3 个 ` 或 ~；` 围栏的 info 里不能有 `）。
fn fence_open(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let mut chars = t.chars();
    let c = chars.next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let info = t[n..].trim();
    if c == '`' && info.contains('`') {
        return None;
    }
    Some((c, n))
}

/// 围栏闭合（与 `md::is_fence_close` 同规则）。
fn is_fence_close(line: &str, c: char, n: usize) -> bool {
    let t = line.trim();
    let count = t.chars().take_while(|x| *x == c).count();
    count >= n && t.chars().skip(count).all(|x| x.is_whitespace())
}

/// ATX 标题检测（与 `md::heading` 同规则）：返回（内容里标题起点字节偏移, `#` 个数）。
fn heading_at(content: &str) -> Option<(usize, usize)> {
    let t = content.trim_start();
    let ws = content.len() - t.len();
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let tail = &t[hashes..];
    if tail.starts_with(' ') || tail.starts_with('\t') {
        Some((ws, hashes))
    } else {
        None
    }
}

/// 处理一章正文：规整换行；围栏代码块原样保留（里面的空行也不动）；正文 ATX 标题整体顺移
/// `chapter_level` 级（封顶 H6）；`keep_subheadings = false` 时删掉标题行；围栏外的连续空行
/// 折成一行（删标题行后不留双空行）。不改源。
pub fn transform_body(markdown: &str, chapter_level: u8, keep_subheadings: bool) -> String {
    let normalized = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<String> = Vec::new();
    // 各引用层里已打开的围栏：(引用深度, 围栏字符, 长度)
    let mut fences: Vec<(usize, char, usize)> = Vec::new();
    // 上一行（围栏外）是不是空行：连续空行折成一行，删标题行后不留双空行。
    let mut prev_blank = false;
    for line in normalized.split('\n') {
        let (depth, content) = split_quote_prefix(line);
        // 引用块结束（深度回落）时，它里面还开着的围栏也随之结束。
        fences.retain(|f| f.0 <= depth);
        if let Some(&(fdepth, fchar, flen)) = fences.last() {
            if fdepth == depth && is_fence_close(content, fchar, flen) {
                fences.pop();
            }
            prev_blank = false;
            out.push(line.to_string());
            continue;
        }
        if let Some((ch, len)) = fence_open(content) {
            fences.push((depth, ch, len));
            prev_blank = false;
            out.push(line.to_string());
            continue;
        }
        let Some((start, hashes)) = heading_at(content) else {
            if line.trim().is_empty() {
                if prev_blank {
                    continue;
                }
                prev_blank = true;
            } else {
                prev_blank = false;
            }
            out.push(line.to_string());
            continue;
        };
        if !keep_subheadings {
            continue;
        }
        prev_blank = false;
        let new_level = (hashes + chapter_level as usize).min(MAX_MARKDOWN_HEADING as usize);
        let prefix_in_line = &line[..line.len() - content.len()];
        let mut shifted = String::with_capacity(line.len() + new_level);
        shifted.push_str(prefix_in_line);
        shifted.push_str(&content[..start]);
        for _ in 0..new_level {
            shifted.push('#');
        }
        shifted.push_str(&content[start + hashes..]);
        out.push(shifted);
    }
    out.join("\n")
}

fn push_section(parts: &mut Vec<String>, text: String) {
    if !text.is_empty() {
        parts.push(text);
    }
}

/// 只合成 markdown + 字数（不建 docx / html）。规则见模块文档。
pub fn compile_markdown(chapters: &[CompileChapter], opts: &CompileOptions) -> Result<(String, CompileStats)> {
    validate_heading_level(opts.heading_level)?;
    let level = opts.heading_level;
    let vlevel = volume_level(level);
    let mut parts: Vec<String> = Vec::new();
    if opts.front_matter {
        let title = one_line(&opts.book_title);
        if !title.is_empty() {
            parts.push(format!("# {title}"));
        }
        let author = one_line(&opts.author);
        if !author.is_empty() {
            parts.push(format!("*作者：{author}*"));
        }
    }
    let mut per_chapter: Vec<ChapterStats> = Vec::with_capacity(chapters.len());
    let mut total_words = 0usize;
    let mut total_chars = 0usize;
    let mut volumes = 0usize;
    let mut last_volume: Option<String> = None;
    for ch in chapters {
        let words = count_words(&ch.markdown) as usize;
        let chars = ch.markdown.chars().count();
        total_words += words;
        total_chars += chars;
        let vol = ch.volume.as_deref().map(one_line).filter(|v| !v.is_empty());
        if vol.as_deref() != last_volume.as_deref() {
            if let Some(v) = &vol {
                parts.push(format!("{} {}", "#".repeat(vlevel as usize), v));
                volumes += 1;
            }
            last_volume = vol.clone();
        }
        let title = one_line(&ch.title);
        if !title.is_empty() {
            parts.push(format!("{} {}", "#".repeat(level as usize), title));
        }
        let body = transform_body(&ch.markdown, level, opts.include_subheadings);
        push_section(&mut parts, trim_blank_edges(&body));
        per_chapter.push(ChapterStats {
            title: title.clone(),
            volume: vol,
            path: ch.path.clone(),
            words,
            chars,
        });
    }
    let markdown = if parts.is_empty() { String::new() } else { format!("{}\n", parts.join("\n\n")) };
    let stats = CompileStats { chapters: chapters.len(), volumes, total_words, total_chars, per_chapter };
    Ok((markdown, stats))
}

/// 整书导出图片解析：工程根优先，根目录没有时回退章节目录；仍按原始 src 查宽度覆盖。
fn chapter_dir_rel(ch: &CompileChapter) -> Option<String> {
    let raw = ch.path.as_deref()?.trim();
    if raw.is_empty() { return None; }
    let normalized = raw.replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() { return None; }
    if p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return None;
    }
    let parent = p.parent()?;
    let rel = parent.to_string_lossy().replace('\\', "/");
    if rel.is_empty() || rel == "." { None } else { Some(rel) }
}

/// 返回导出中间 Markdown 中应使用的、仍相对工程根的路径；找不到或不应改写时为 None。
///
/// 作者确认的契约是**工程根优先**：根目录若已有该相对路径文件，就保持原样由工程根解析；
/// 只有根目录没有时才回退到章节目录（用于只把图片放在章节旁的稿件）。
fn chapter_image_path(root: &Path, dir_rel: &str, path: &str) -> Option<String> {
    let path = path.trim();
    if !crate::images::is_local_relative_dest(path) { return None; }
    let root_candidate = root.join(path);
    if std::fs::metadata(&root_candidate).map(|m| m.is_file()).unwrap_or(false) {
        return None;
    }
    let chapter_dir = root.join(dir_rel);
    let candidate = chapter_dir.join(path);
    if std::fs::metadata(&candidate).map(|m| m.is_file()).unwrap_or(false) {
        return Some(format!("{dir_rel}/{path}"));
    }
    None
}
// __CHAPTER_IMAGES__

/// 合成整本书：md 恒生成；`opts.formats.docx` / `opts.formats.html` 为 true 时再走既有导出管线。
///
/// 错误：`heading_level` 不在 1..=3，或 docx 打包失败等底层错误。
pub fn compile_book(chapters: &[CompileChapter], opts: &CompileOptions) -> Result<CompiledBook> {
    validate_heading_level(opts.heading_level)?;
    let (markdown, stats) = compile_markdown(chapters, opts)?;
    let mut export_images = opts.images.clone();
    let export_markdown;
    let export_md: &str = if export_images.is_some()
        && (opts.formats.docx || opts.formats.html)
        && chapters.iter().any(|c| chapter_dir_rel(c).is_some())
    {
        let img = export_images.as_ref().unwrap();
        let root = img.base_dir.clone();
        let original_widths = img.widths.clone();
        let mut widths = original_widths.clone();
        let mut source_names = std::collections::HashMap::new();
        let mut rewritten = Vec::with_capacity(chapters.len());
        for ch in chapters {
            let mut copy = ch.clone();
            if let Some(dir_rel) = chapter_dir_rel(ch) {
                copy.markdown = crate::md::rewrite_image_destinations(&ch.markdown, |raw, path| {
                    let new_path = chapter_image_path(&root, &dir_rel, path)?;
                    if let Some(w) = original_widths.get(path)
                        .or_else(|| original_widths.get(raw.trim())).copied()
                    {
                        widths.insert(new_path.clone(), w);
                    }
                    source_names.insert(new_path.clone(), path.to_string());
                    Some(new_path)
                });
            }
            rewritten.push(copy);
        }
        export_images.as_mut().unwrap().widths = widths;
        export_images.as_mut().unwrap().source_names = source_names;
        let (md, _) = compile_markdown(&rewritten, opts)?;
        export_markdown = md;
        &export_markdown
    } else {
        &markdown
    };
    let mut warnings: Vec<String> = Vec::new();
    let mut docx: Option<Vec<u8>> = None;
    if opts.formats.docx {
        let mut dopts = opts.docx.clone();
        if dopts.title.is_none() {
            let t = one_line(&opts.book_title);
            if !t.is_empty() { dopts.title = Some(t); }
        }
        if dopts.creator.is_none() {
            let a = one_line(&opts.author);
            if !a.is_empty() { dopts.creator = Some(a); }
        }
        let export = md_to_docx_with_images(export_md, &dopts, export_images.as_ref())?;
        warnings.extend(export.warnings.iter().cloned());
        docx = Some(export.bytes);
    }
    let html = if opts.formats.html {
        Some(md_to_html_with_images(export_md, export_images.as_ref()))
    } else {
        None
    };
    Ok(CompiledBook { markdown, docx, html, stats, warnings })
}
