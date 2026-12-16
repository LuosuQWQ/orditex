//! F-27 人物与设定提及表：用户指定的名字/词 → 全文出现次数与位置。
//!
//! 纯字面量子串统计，**不引入任何 wiki 语法**：正文里的 `[[ ]]`、`**`、Markdown
//! 标题都只是普通字符；词由用户自己指定，不自动提取、不做正则、不分词。
//!
//! - 扫描规则：同一位置不重复计（`aaaa` 里找 `aa` 得 2 处：字节 0 与 2）；不同词各自计数
//!   （`小明` 与 `小明的` 在同一位置各算 1 处）；严格按 UTF-8 字节原样比较，中文原样，
//!   拉丁词默认**区分大小写**；[`MentionOptions::ignore_case`] 打开后只折叠 ASCII 大小写
//!   （与 `matcher` 同一口径，字节偏移不变）。
//! - `terms` 先去首尾空白、丢掉空/非法/重复项，按用户给定顺序保留；合法但零命中的词
//!   仍出现在结果里（`total = 0`, `files = []`）。
//! - 文件按调用方给的输入顺序保留；每个文件里的 `occurrences` 按出现顺序升序。
//! - 位置：`byte` 是解码后 UTF-8 文本的字节偏移；`line` 1 基；`col` 按字符数 1 基。
//! - 词表持久化只读写 `<工程>/.orditex/mentions.json`（`{"version":1,"terms":[...]}`），
//!   不碰 `project.json` / manifest；文件缺失 = 空表，坏 JSON = 空表 + 警告，可重建。

use std::path::{Path, PathBuf};
use std::time::Instant;

use memchr::{memchr, memrchr};
use serde::{Deserialize, Serialize};

use orditex_core::OrditexError;
use orditex_store::atomic::write_atomic_str;
use orditex_store::Project;

/// 词表文件名（位于 `<工程>/.orditex/` 下）。
pub const MENTIONS_FILE: &str = "mentions.json";
/// `mentions.json` 的格式版本。
pub const MENTIONS_VERSION: u32 = 1;
/// 单个词的字符数上限（trim 之后；中文与拉丁同口径）。
pub const MAX_TERM_CHARS: usize = 64;
/// 一个工程的词表最多多少个词（防止误粘贴整段文本当词表）。
pub const MAX_TERMS: usize = 200;
/// 上下文片段的字符宽度上限（命中词本身超过这个宽度时整词保留）。
pub const SNIPPET_MAX_CHARS: usize = 48;
/// 引擎默认给每篇每词附带几条上下文片段（其余 `occurrence.snippet = None`，可用 [`snippet_at`] 现取）。
pub const DEFAULT_SNIPPETS_PER_FILE: usize = 4;

// ============================================================ 结果结构

/// 一次统计的完整结果：每个用户指定的词一项，顺序与规范化后的词表一致。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionIndex {
    pub terms: Vec<TermMentions>,
}

impl MentionIndex {
    pub fn empty() -> Self {
        Self::default()
    }
    /// 按词查（第一次出现的那项）。
    pub fn term(&self, term: &str) -> Option<&TermMentions> {
        self.terms.iter().find(|t| t.term == term)
    }
    /// 没有词（空词表）时为真；零命中的词不算空。
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
    /// 全部词的出现次数之和。
    pub fn total(&self) -> usize {
        self.terms.iter().map(|t| t.total).sum()
    }
    /// 有命中的词数。
    pub fn hit_terms(&self) -> usize {
        self.terms.iter().filter(|t| t.total > 0).count()
    }
}

/// 一个词在全库的提及。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermMentions {
    pub term: String,
    /// 全库总次数（= 各文件 `count` 之和）。
    pub total: usize,
    /// 只含有命中的文件，顺序 = 输入文档顺序（工程里是 manifest 顺序）。
    pub files: Vec<FileMentions>,
}

/// 一个词在一篇文档里的提及。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMentions {
    /// 工程相对路径（`/` 分隔）或调用方给的标识。
    pub rel: String,
    /// 文档标题（工程里取 manifest 节点的标题）。
    pub title: String,
    pub count: usize,
    /// 全部命中位置，按出现顺序升序；`count == occurrences.len()`。
    pub occurrences: Vec<Occurrence>,
}

/// 一处命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occurrence {
    /// UTF-8 字节偏移（解码后的文本；可直接用于 buffer 跳转）。
    pub byte: usize,
    /// 行号，1 基（按 `\n` 计）。
    pub line: usize,
    /// 列号，按字符数 1 基（中文一个字算一列）。
    pub col: usize,
    /// 所在行的上下文片段；只给每篇每词前 N 条命中附带（见 [`MentionOptions::snippets_per_file`]）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<Snippet>,
}

/// 命中所在行的一段上下文（超长行围绕命中开窗，两侧加 `…`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    /// 片段正文（可能以 `…` 开头/结尾；已去掉行首行尾空白）。
    pub text: String,
    /// 命中词在 `text` 里的字节起点（UTF-8 字符边界）。
    pub hit_start: usize,
    /// 命中词在 `text` 里的字节长度（= 原文里命中的字节数）。
    pub hit_len: usize,
}

impl Snippet {
    /// 命中前的上下文。
    pub fn before(&self) -> &str {
        self.text.get(..self.hit_start).unwrap_or("")
    }
    /// 命中后的上下文。
    pub fn after(&self) -> &str {
        self.text.get(self.hit_start + self.hit_len..).unwrap_or("")
    }
}

/// 扫描选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MentionOptions {
    /// 是否忽略 ASCII 拉丁字母大小写。默认 `false`：严格区分（`Mira` 与 `mira` 是两个词）；
    /// 打开后只折叠 ASCII，不做 Unicode case folding（避免字节长度变化破坏偏移）；中文不受影响。
    pub ignore_case: bool,
    /// 每篇每词最多附带几条上下文片段（默认 4；0 = 不附，全部用 [`snippet_at`] 现取）。
    pub snippets_per_file: usize,
}

impl Default for MentionOptions {
    fn default() -> Self {
        Self { ignore_case: false, snippets_per_file: DEFAULT_SNIPPETS_PER_FILE }
    }
}

impl MentionOptions {
    pub fn with_ignore_case(mut self, on: bool) -> Self {
        self.ignore_case = on;
        self
    }
    pub fn with_snippets(mut self, n: usize) -> Self {
        self.snippets_per_file = n;
        self
    }
}

/// 一次统计的输入文档（借用，不复制正文）。
#[derive(Debug, Clone, Copy)]
pub struct MentionDoc<'a> {
    pub rel: &'a str,
    pub title: &'a str,
    pub text: &'a str,
}

impl<'a> MentionDoc<'a> {
    pub fn new(rel: &'a str, title: &'a str, text: &'a str) -> Self {
        Self { rel, title, text }
    }
}

// ============================================================ 词校验

/// 非法词的原因（带定位信息，可直接给人看）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermError {
    /// 空串或纯空白。
    Empty,
    /// 字符数超过 [`MAX_TERM_CHARS`]。
    TooLong { chars: usize, max: usize },
    /// 含换行 / 制表符 / NUL 等控制字符。
    ControlChar,
    /// 词表数量超过 [`MAX_TERMS`]。
    TooMany { max: usize },
}

impl TermError {
    /// 中英说明（说清哪里不对 + 上限是多少）。
    pub fn explain(&self, zh: bool) -> String {
        match self {
            TermError::Empty => {
                if zh { "词不能为空：至少写一个可见的字符".to_string() } else { "A term can't be blank: write at least one visible character.".to_string() }
            }
            TermError::TooLong { chars, max } => {
                if zh {
                    format!("词太长了：{chars} 个字符，最多 {max} 个")
                } else {
                    format!("That term is too long: {chars} characters, at most {max}.")
                }
            }
            TermError::ControlChar => {
                if zh {
                    "词里不能有换行、制表符等控制字符".to_string()
                } else {
                    "Terms can't contain line breaks, tabs, or other control characters.".to_string()
                }
            }
            TermError::TooMany { max } => {
                if zh {
                    format!("词表最多放 {max} 个词，先移除几个再加")
                } else {
                    format!("A term list holds at most {max} terms; remove a few before adding more.")
                }
            }
        }
    }
}

impl std::fmt::Display for TermError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.explain(true))
    }
}

impl std::error::Error for TermError {}

/// 校验并规范化一个词：去首尾空白；拒绝空/纯空白、超长、控制字符。
///
/// 词内的普通空格保留（例如 `Old Bridge` 是合法的一个词）。
pub fn validate_term(raw: &str) -> Result<String, TermError> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(TermError::Empty);
    }
    let chars = t.chars().count();
    if chars > MAX_TERM_CHARS {
        return Err(TermError::TooLong { chars, max: MAX_TERM_CHARS });
    }
    if t.chars().any(|c| c.is_control()) {
        return Err(TermError::ControlChar);
    }
    Ok(t.to_string())
}

/// 宽松规范化一批词：逐个 [`validate_term`]，丢掉非法项；去重保序；最多保留 [`MAX_TERMS`] 个。
///
/// 引擎与读盘路径用它（宽容：坏的手写词表不崩）；写盘路径用 [`save_terms`]（严格：非法直接报错）。
pub fn sanitize_terms<I, S>(terms: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out: Vec<String> = Vec::new();
    for raw in terms {
        let Ok(t) = validate_term(raw.as_ref()) else { continue };
        if out.iter().any(|x| x == &t) {
            continue;
        }
        if out.len() >= MAX_TERMS {
            break;
        }
        out.push(t);
    }
    out
}

// ============================================================ 扫描引擎

#[inline]
fn match_at(hay: &[u8], pos: usize, ndl: &[u8], ignore_case: bool) -> bool {
    let Some(end) = pos.checked_add(ndl.len()) else { return false };
    if end > hay.len() {
        return false;
    }
    if ignore_case {
        hay[pos..end].eq_ignore_ascii_case(ndl)
    } else {
        &hay[pos..end] == ndl
    }
}

/// 一篇正文里一次性找出多个词的命中字节（每个词各自非重叠、升序）。
///
/// 只扫一遍正文：按词的首字节分桶，遇到可能的起点只检查桶里的词；命中后该词从
/// `pos + len` 起才允许下一次命中（同一位置不重复计），别的词不受影响。
fn scan_text(terms: &[String], text: &str, ignore_case: bool) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = (0..terms.len()).map(|_| Vec::new()).collect();
    if terms.is_empty() || text.is_empty() {
        return out;
    }
    let hay = text.as_bytes();
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); 256];
    for (ti, term) in terms.iter().enumerate() {
        let b = term.as_bytes()[0];
        buckets[b as usize].push(ti);
        if ignore_case && b.is_ascii_alphabetic() {
            let other = if b.is_ascii_lowercase() { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() };
            buckets[other as usize].push(ti);
        }
    }
    let mut next_allowed = vec![0usize; terms.len()];
    for (i, &byte) in hay.iter().enumerate() {
        let list = &buckets[byte as usize];
        if list.is_empty() {
            continue;
        }
        for &ti in list {
            if i < next_allowed[ti] {
                continue;
            }
            let ndl = terms[ti].as_bytes();
            if match_at(hay, i, ndl, ignore_case) {
                out[ti].push(i);
                next_allowed[ti] = i + ndl.len();
            }
        }
    }
    out
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

/// 取 `byte` 所在的一行上下文：去首尾空白；太长就围绕命中开窗，两侧补 `…`。
///
/// - `term_len` 是命中词在原文里的字节长度（通常 = `term.len()`；忽略大小写时也一样）；
/// - `byte` / `byte + term_len` 必须落在 char 边界上且不越界，否则返回 `None`；
/// - 返回的 `hit_start` / `hit_len` 可直接用来切 `text[hit_start..hit_start + hit_len]`。
pub fn snippet_at(text: &str, byte: usize, term_len: usize) -> Option<Snippet> {
    if term_len == 0 || byte > text.len() || !text.is_char_boundary(byte) {
        return None;
    }
    let hit_end = byte.checked_add(term_len)?;
    if hit_end > text.len() || !text.is_char_boundary(hit_end) {
        return None;
    }
    let bytes = text.as_bytes();
    let line_start = memrchr(b'\n', &bytes[..byte]).map(|i| i + 1).unwrap_or(0);
    let raw_end = memchr(b'\n', &bytes[byte..]).map(|i| byte + i).unwrap_or(text.len());
    let line_end = if raw_end > line_start && bytes[raw_end - 1] == b'\r' { raw_end - 1 } else { raw_end };
    let line_end = line_end.max(hit_end).min(text.len());
    let mut s = line_start;
    while s < byte {
        let c = text[s..].chars().next()?;
        if c.is_whitespace() {
            s += c.len_utf8();
        } else {
            break;
        }
    }
    let mut e = line_end;
    while e > hit_end {
        let c = text[..e].chars().next_back()?;
        if c.is_whitespace() {
            e -= c.len_utf8();
        } else {
            break;
        }
    }
    if s > byte || e < hit_end {
        // 命中词本身两端带空白（正常不会：validate_term 会 trim）：退回整行，不裁
        s = line_start;
        e = line_end;
    }
    let s = s.min(byte);
    let e = e.max(hit_end).min(text.len());
    let line = &text[s..e];
    let total_chars = line.chars().count();
    let hit_char = text[s..byte].chars().count();
    let hit_chars = text[byte..hit_end].chars().count();
    let max_chars = SNIPPET_MAX_CHARS.max(hit_chars);
    if total_chars <= max_chars {
        return Some(Snippet { text: line.to_string(), hit_start: byte - s, hit_len: term_len });
    }
    let extra = max_chars - hit_chars;
    let before = (extra / 3).min(hit_char);
    let mut from = hit_char - before;
    let mut to = (from + max_chars).min(total_chars);
    if to - from < max_chars {
        from = to.saturating_sub(max_chars);
    }
    if from > hit_char {
        from = hit_char;
    }
    if to < hit_char + hit_chars {
        to = (hit_char + hit_chars).min(total_chars);
    }
    let prefix = if from > 0 { "…" } else { "" };
    let suffix = if to < total_chars { "…" } else { "" };
    let rel_from = line.char_indices().nth(from).map(|(i, _)| i).unwrap_or(line.len());
    let rel_to = line.char_indices().nth(to).map(|(i, _)| i).unwrap_or(line.len());
    let slice_from = s + rel_from;
    let slice_to = s + rel_to;
    let mut out = String::with_capacity(prefix.len() + (slice_to - slice_from) + suffix.len());
    out.push_str(prefix);
    out.push_str(&text[slice_from..slice_to]);
    out.push_str(suffix);
    let hit_start = prefix.len() + (byte - slice_from);
    Some(Snippet { text: out, hit_start, hit_len: term_len })
}

/// 扫一篇文档：返回与 `terms` 等长的 `Option<FileMentions>`（零命中的词为 `None`）。
fn scan_doc(terms: &[String], doc: &MentionDoc<'_>, options: &MentionOptions) -> Vec<Option<FileMentions>> {
    let hits = scan_text(terms, doc.text, options.ignore_case);
    let mut out: Vec<Option<FileMentions>> = Vec::with_capacity(terms.len());
    let mut starts: Option<Vec<usize>> = None;
    for (ti, bytes) in hits.into_iter().enumerate() {
        if bytes.is_empty() {
            out.push(None);
            continue;
        }
        let ls = starts.get_or_insert_with(|| line_starts(doc.text));
        let term_len = terms[ti].len();
        let mut occurrences = Vec::with_capacity(bytes.len());
        for (i, byte) in bytes.into_iter().enumerate() {
            let li = ls.partition_point(|&s| s <= byte).saturating_sub(1);
            let line = li + 1;
            let col = doc.text[ls[li]..byte].chars().count() + 1;
            let snippet = if i < options.snippets_per_file { snippet_at(doc.text, byte, term_len) } else { None };
            occurrences.push(Occurrence { byte, line, col, snippet });
        }
        out.push(Some(FileMentions {
            rel: doc.rel.to_string(),
            title: doc.title.to_string(),
            count: occurrences.len(),
            occurrences,
        }));
    }
    out
}

fn accumulate(acc: &mut [TermMentions], per: Vec<Option<FileMentions>>) {
    for (slot, fm) in acc.iter_mut().zip(per) {
        if let Some(fm) = fm {
            slot.total += fm.count;
            slot.files.push(fm);
        }
    }
}

/// 纯函数：在若干文档里统计若干词（每篇正文只扫一遍）。
///
/// - `terms`：用户指定的词（原样字面量；去首尾空白、丢空/非法/重复，最多 [`MAX_TERMS`] 个）；
/// - `docs`：输入顺序即结果的 `files` 顺序；
/// - `options`：大小写与片段条数，默认见 [`MentionOptions::default`]。
pub fn index_mentions(terms: &[String], docs: &[MentionDoc<'_>], options: &MentionOptions) -> MentionIndex {
    let clean = sanitize_terms(terms.iter());
    let mut acc: Vec<TermMentions> = clean
        .iter()
        .map(|t| TermMentions { term: t.clone(), total: 0, files: Vec::new() })
        .collect();
    if !acc.is_empty() {
        for doc in docs {
            let per = scan_doc(&clean, doc, options);
            accumulate(&mut acc, per);
        }
    }
    MentionIndex { terms: acc }
}

/// 扫描工程时被跳过的文档及原因（不挡整体统计，交给 CLI / GUI 显示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScanWarning {
    /// 读取失败（文件缺失、权限、路径不合法……）。
    ReadFailed { rel: String, why: String },
    /// 解码时出现替换字符（编码损坏 / 误判），整篇跳过，不把乱码当正文统计。
    EncodingDamaged { rel: String },
}

impl ScanWarning {
    pub fn rel(&self) -> &str {
        match self {
            ScanWarning::ReadFailed { rel, .. } | ScanWarning::EncodingDamaged { rel } => rel,
        }
    }
    /// 给人看的一句（中文含原因；英文不拼 OS 本地化错误串，避免夹中文）。
    pub fn describe(&self, zh: bool) -> String {
        match self {
            ScanWarning::ReadFailed { rel, why } => {
                if zh {
                    format!("《{rel}》读不出来，已跳过（{why}）")
                } else {
                    format!("Skipped {rel}: it could not be read.")
                }
            }
            ScanWarning::EncodingDamaged { rel } => {
                if zh {
                    format!("《{rel}》的编码损坏，已跳过；另存为 UTF-8 后再刷新")
                } else {
                    format!("Skipped {rel}: its encoding is damaged. Save it as UTF-8, then refresh.")
                }
            }
        }
    }
}

/// 工程扫描的结果 + 诊断数字。
#[derive(Debug, Clone, Default)]
pub struct ProjectScan {
    pub index: MentionIndex,
    /// 真正读进来并统计过的篇数。
    pub docs_scanned: usize,
    /// 读失败 / 编码损坏而跳过的篇数。
    pub docs_skipped: usize,
    pub warnings: Vec<ScanWarning>,
    /// 统计耗时（微秒）。
    pub elapsed_us: u64,
}

/// 这篇 manifest 文档是否不参与统计：`.orditex/`、`out/`、归档区。
fn skip_project_rel(rel: &str) -> bool {
    let rel = rel.trim_start_matches("./");
    if rel.is_empty() || rel == ".orditex" || rel.starts_with(".orditex/") || rel == "out" || rel.starts_with("out/") {
        return true;
    }
    if orditex_store::project::is_archived_path(rel) {
        return true;
    }
    orditex_store::onedrive::is_conflict(rel)
}

/// 用现有 [`Project`] 读工程里该统计的正文并统计（每篇只读一次、只扫一遍）。
///
/// - 只读 manifest 里**未归档的文档节点**（`Project::docs()`）：文件夹、外部资源、归档件都不算；
///   `.orditex/`、`out/` 下的路径再兜底跳过；
/// - 锁定 / 只读文档照常统计（统计不改文件）；
/// - 读失败 → [`ScanWarning::ReadFailed`] 并跳过；解码有损（`had_errors`）→
///   [`ScanWarning::EncodingDamaged`] 并跳过；其余继续，不因为一篇坏稿拖垮整张表；
/// - 词表为空时不读任何正文，直接返回空结果。
pub fn scan_project_mentions(project: &Project, terms: &[String], options: &MentionOptions) -> ProjectScan {
    let started = Instant::now();
    let clean = sanitize_terms(terms.iter());
    let mut acc: Vec<TermMentions> = clean
        .iter()
        .map(|t| TermMentions { term: t.clone(), total: 0, files: Vec::new() })
        .collect();
    let mut out = ProjectScan { index: MentionIndex::default(), ..ProjectScan::default() };
    if !acc.is_empty() {
        for rel in project.docs() {
            if skip_project_rel(&rel) {
                continue;
            }
            let title = project
                .node(&rel)
                .map(|n| n.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| orditex_store::project::title_of(&rel));
            match project.read_doc(&rel) {
                Ok(dt) => {
                    if dt.had_errors {
                        out.docs_skipped += 1;
                        out.warnings.push(ScanWarning::EncodingDamaged { rel });
                        continue;
                    }
                    out.docs_scanned += 1;
                    let doc = MentionDoc::new(&rel, &title, &dt.text);
                    let per = scan_doc(&clean, &doc, options);
                    accumulate(&mut acc, per);
                }
                Err(e) => {
                    out.docs_skipped += 1;
                    out.warnings.push(ScanWarning::ReadFailed { rel, why: e.message });
                }
            }
        }
    }
    out.index = MentionIndex { terms: acc };
    out.elapsed_us = started.elapsed().as_micros() as u64;
    out
}

// ============================================================ 词表持久化（.orditex/mentions.json）

/// 词表文件的磁盘形状：`{"version":1,"terms":["沈青禾","旧桥"]}`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionsFile {
    pub version: u32,
    pub terms: Vec<String>,
}

/// 读词表时遇到的问题（不抛错：坏文件按空表处理，给人看的原因在这里）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermsWarning {
    /// 文件存在但读不出来（权限 / IO）。
    Unreadable(String),
    /// 不是合法的 mentions.json（坏 JSON / 不是 UTF-8 / 缺字段）。
    BadJson(String),
    /// `version` 不是本版本认识的。
    UnsupportedVersion(u32),
    /// 有 `n` 个词不合法（空白 / 超长 / 含控制字符 / 不是字符串），已丢弃。
    DroppedInvalid(usize),
    /// 超过 [`MAX_TERMS`] 的部分已忽略。
    Truncated { kept: usize, dropped: usize },
}

impl TermsWarning {
    pub fn describe(&self, zh: bool) -> String {
        match self {
            TermsWarning::Unreadable(detail) => {
                if zh {
                    format!("词表文件读不出来（{detail}），先按空词表处理")
                } else {
                    "The term list could not be read; starting with an empty list.".to_string()
                }
            }
            TermsWarning::BadJson(detail) => {
                if zh {
                    format!("词表文件不是合法的 mentions.json（{detail}），先按空词表处理")
                } else {
                    format!("The term list is not valid mentions.json ({detail}); starting with an empty list.")
                }
            }
            TermsWarning::UnsupportedVersion(v) => {
                if zh {
                    format!("词表文件的版本 {v} 不认识（本版只认版本 {MENTIONS_VERSION}），先按空词表处理")
                } else {
                    format!("The term list has unsupported version {v} (this build reads version {MENTIONS_VERSION}); starting with an empty list.")
                }
            }
            TermsWarning::DroppedInvalid(n) => {
                if zh {
                    format!("词表里有 {n} 个词不合法（空白、超长或含换行等控制字符），已丢弃")
                } else {
                    format!("Dropped {n} invalid term(s) (blank, too long, or containing control characters).")
                }
            }
            TermsWarning::Truncated { kept, dropped } => {
                if zh {
                    format!("词表超过 {kept} 个词的上限，后面的 {dropped} 个已忽略")
                } else {
                    format!("The list holds at most {kept} terms; {dropped} extra term(s) were ignored.")
                }
            }
        }
    }
}

/// [`load_terms`] 的返回值：规范化后的词 + 警告 + 文件是否坏了（下次保存会重建）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TermsLoad {
    pub terms: Vec<String>,
    pub warnings: Vec<TermsWarning>,
    /// 文件存在但读不出来 / 解析失败 / 版本不认识（不是「缺失」）。
    pub damaged: bool,
}

impl TermsLoad {
    /// 所有警告拼成一段人话（没有警告为 `None`）。
    pub fn warnings_text(&self, zh: bool) -> Option<String> {
        if self.warnings.is_empty() {
            return None;
        }
        Some(self.warnings.iter().map(|w| w.describe(zh)).collect::<Vec<_>>().join("\n"))
    }
}

/// `<工程>/.orditex/mentions.json` 的路径。
pub fn mentions_path(root: &Path) -> PathBuf {
    root.join(".orditex").join(MENTIONS_FILE)
}

/// 把词表序列化为磁盘形状（UTF-8、去重保序、trim；不写盘）。
pub fn terms_to_json(terms: &[String]) -> String {
    let doc = MentionsFile { version: MENTIONS_VERSION, terms: sanitize_terms(terms.iter()) };
    let mut s = serde_json::to_string(&doc).unwrap_or_else(|_| format!("{{\"version\":{MENTIONS_VERSION},\"terms\":[]}}"));
    s.push('\n');
    s
}

/// 读词表（只读 `.orditex/mentions.json`，不碰 manifest）：
///
/// - 文件不存在 → 空表，无警告；
/// - 读不出来 / 不是 UTF-8 / 坏 JSON / 版本不认识 → **空表 + 警告**，`damaged = true`，不崩；
/// - 合法 JSON 里的非法词、重复词按 [`sanitize_terms`] 处理并记警告（非法项）。
pub fn load_terms(root: &Path) -> TermsLoad {
    let path = mentions_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return TermsLoad::default(),
        Err(e) => {
            return TermsLoad { terms: Vec::new(), warnings: vec![TermsWarning::Unreadable(e.to_string())], damaged: true };
        }
    };
    parse_terms_json_bytes(&bytes)
}

/// 从 JSON 字节解析词表（[`load_terms`] 的纯逻辑部分）。
pub fn parse_terms_json_bytes(bytes: &[u8]) -> TermsLoad {
    let mut out = TermsLoad::default();
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => {
            out.warnings.push(TermsWarning::BadJson("not valid UTF-8".into()));
            out.damaged = true;
            return out;
        }
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            out.warnings.push(TermsWarning::BadJson(e.to_string()));
            out.damaged = true;
            return out;
        }
    };
    let Some(obj) = value.as_object() else {
        out.warnings.push(TermsWarning::BadJson("top level must be an object".into()));
        out.damaged = true;
        return out;
    };
    match obj.get("version").and_then(|v| v.as_u64()) {
        Some(v) if v == MENTIONS_VERSION as u64 => {}
        Some(v) => {
            out.warnings.push(TermsWarning::UnsupportedVersion(v.min(u32::MAX as u64) as u32));
            out.damaged = true;
            return out;
        }
        None => {
            out.warnings.push(TermsWarning::BadJson("missing or non-integer version".into()));
            out.damaged = true;
            return out;
        }
    }
    let Some(arr) = obj.get("terms").and_then(|v| v.as_array()) else {
        out.warnings.push(TermsWarning::BadJson("terms must be an array".into()));
        out.damaged = true;
        return out;
    };
    let mut invalid = 0usize;
    let mut dropped_for_cap = 0usize;
    for item in arr {
        let Some(s) = item.as_str() else {
            invalid += 1;
            continue;
        };
        let Ok(t) = validate_term(s) else {
            invalid += 1;
            continue;
        };
        if out.terms.iter().any(|x| x == &t) {
            continue; // 重复项静默去重（保序）
        }
        if out.terms.len() >= MAX_TERMS {
            dropped_for_cap += 1;
            continue;
        }
        out.terms.push(t);
    }
    if invalid > 0 {
        out.warnings.push(TermsWarning::DroppedInvalid(invalid));
    }
    if dropped_for_cap > 0 {
        out.warnings.push(TermsWarning::Truncated { kept: MAX_TERMS, dropped: dropped_for_cap });
    }
    out
}

/// 从字符串解析词表（给单测 / 诊断用）。
pub fn parse_terms_json(raw: &str) -> TermsLoad {
    parse_terms_json_bytes(raw.as_bytes())
}

/// 严格保存词表到 `<工程>/.orditex/mentions.json`：UTF-8、trim、去重保序、原子写。
///
/// 任何一项不合法（空 / 超长 / 含换行等控制字符 / 超过上限）→ 明确错误，**一个字节都不写**。
/// 返回真正写下去的规范化词表。首次保存（文件缺失）或坏文件后的保存都会重建这个文件。
pub fn save_terms(root: &Path, terms: &[String]) -> orditex_core::Result<Vec<String>> {
    let mut clean: Vec<String> = Vec::new();
    for raw in terms {
        let t = validate_term(raw).map_err(|e| OrditexError::general(e.explain(true)))?;
        if clean.iter().any(|x| x == &t) {
            continue;
        }
        if clean.len() >= MAX_TERMS {
            return Err(OrditexError::general(TermError::TooMany { max: MAX_TERMS }.explain(true)));
        }
        clean.push(t);
    }
    let path = mentions_path(root);
    write_atomic_str(&path, &terms_to_json(&clean))?;
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../work/index-test")
            .join(format!("f27-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn counts_positions_and_order_across_docs() {
        let a = "# 第一章\n\n沈青禾推开门。\n  Oceanside 的风。\n沈青禾回头看了一眼。\n";
        let b = "旧桥在东边。\n沈青禾走上旧桥。\n";
        let docs = [MentionDoc::new("b.md", "乙", b), MentionDoc::new("a.md", "甲", a)];
        let idx = index_mentions(&s(&["沈青禾", "旧桥", "Mira"]), &docs, &MentionOptions::default());
        assert_eq!(idx.terms.iter().map(|t| t.term.as_str()).collect::<Vec<_>>(), vec!["沈青禾", "旧桥", "Mira"]);

        let t = &idx.terms[0];
        assert_eq!(t.total, 3);
        assert_eq!(t.files.len(), 2, "files 按输入顺序，只放有命中的");
        assert_eq!(t.files[0].rel, "b.md");
        assert_eq!(t.files[0].title, "乙");
        assert_eq!(t.files[0].count, 1);
        let occ = &t.files[0].occurrences[0];
        assert_eq!(occ.byte, b.find("沈青禾").unwrap());
        assert_eq!(occ.line, 2);
        assert_eq!(occ.col, 1);
        let sn = occ.snippet.as_ref().expect("前几条命中带上下文");
        assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], "沈青禾");
        assert!(sn.text.contains("走上旧桥"));

        assert_eq!(t.files[1].rel, "a.md");
        assert_eq!(t.files[1].title, "甲");
        assert_eq!(t.files[1].count, 2);
        let o0 = &t.files[1].occurrences[0];
        let o1 = &t.files[1].occurrences[1];
        assert_eq!(o0.byte, a.find("沈青禾").unwrap());
        assert_eq!((o0.line, o0.col), (3, 1));
        assert_eq!(o1.byte, a.rfind("沈青禾").unwrap());
        assert_eq!((o1.line, o1.col), (5, 1));
        let sn1 = o1.snippet.as_ref().unwrap();
        assert_eq!(&sn1.text[sn1.hit_start..sn1.hit_start + sn1.hit_len], "沈青禾");
        assert!(sn1.text.ends_with("看了一眼。"));

        let old = &idx.terms[1];
        assert_eq!(old.total, 2);
        assert_eq!(old.files.len(), 1, "a.md 里没有旧桥，不进 files");
        assert_eq!(old.files[0].rel, "b.md");
        let hits: Vec<(usize, usize, usize)> =
            old.files[0].occurrences.iter().map(|o| (o.byte, o.line, o.col)).collect();
        let first = b.find("旧桥").unwrap();
        let second = b.rfind("旧桥").unwrap();
        assert_eq!(hits[0], (first, 1, 1));
        assert_eq!(hits[1], (second, 2, 6));
        assert_eq!(hits[1].2, b[b[..second].rfind('\n').map(|i| i + 1).unwrap_or(0)..second].chars().count() + 1);

        let zero = &idx.terms[2];
        assert_eq!(zero.total, 0);
        assert!(zero.files.is_empty());
        assert_eq!(idx.total(), 5);
        assert_eq!(idx.hit_terms(), 2);
        assert_eq!(idx.term("旧桥").unwrap().total, 2);
        assert!(!idx.is_empty());
    }

    #[test]
    fn overlapping_terms_count_independently_but_same_term_does_not_overlap() {
        let text = "小明的书包里有小明的伞。哈哈哈哈 aaaa";
        let docs = [MentionDoc::new("x.md", "x", text)];
        let terms = s(&["小明", "小明的", "哈哈", "aa", "的"]);
        let idx = index_mentions(&terms, &docs, &MentionOptions::default());
        let bytes = |name: &str| -> Vec<usize> { idx.term(name).unwrap().files[0].occurrences.iter().map(|o| o.byte).collect() };
        let ming: Vec<usize> = text.match_indices("小明").map(|(i, _)| i).collect();
        assert_eq!(bytes("小明"), ming);
        assert_eq!(bytes("小明的"), ming);
        assert_eq!(idx.term("小明的").unwrap().total, 2);
        let de: Vec<usize> = text.match_indices("的").map(|(i, _)| i).collect();
        assert_eq!(bytes("的"), de);
        // 同一位置不重复计：「哈哈哈哈」里「哈哈」只算 2 处（前两个 + 后两个），不是 3 处
        let haha = text.find("哈哈哈哈").unwrap();
        assert_eq!(bytes("哈哈"), vec![haha, haha + 6]);
        let aa = text.find("aaaa").unwrap();
        assert_eq!(bytes("aa"), vec![aa, aa + 2]);
        assert_eq!(idx.term("aa").unwrap().total, 2);
    }

    #[test]
    fn case_is_sensitive_by_default_and_ignore_case_is_ascii_only() {
        let text = "Mira saw mira and MIRA. 米拉和米拉，Émile émile。";
        let docs = [MentionDoc::new("c.md", "c", text)];
        let idx = index_mentions(&s(&["Mira", "mira", "米拉"]), &docs, &MentionOptions::default());
        assert_eq!(idx.term("Mira").unwrap().total, 1);
        assert_eq!(idx.term("Mira").unwrap().files[0].occurrences[0].byte, text.find("Mira").unwrap());
        assert_eq!(idx.term("mira").unwrap().total, 1);
        assert_eq!(idx.term("mira").unwrap().files[0].occurrences[0].byte, text.find("mira").unwrap());
        assert_eq!(idx.term("米拉").unwrap().total, 2);

        let opts = MentionOptions::default().with_ignore_case(true);
        let idx = index_mentions(&s(&["Mira"]), &docs, &opts);
        let t = &idx.terms[0];
        assert_eq!(t.total, 3);
        let got: Vec<usize> = t.files[0].occurrences.iter().map(|o| o.byte).collect();
        let want: Vec<usize> = ["Mira", "mira", "MIRA"].iter().map(|q| text.find(q).unwrap()).collect();
        assert_eq!(got, want);
        // 片段里命中的那一段保留原文大小写
        for (o, raw) in t.files[0].occurrences.iter().zip(["Mira", "mira", "MIRA"]) {
            let sn = o.snippet.as_ref().unwrap();
            assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], raw);
        }
        // 只折叠 ASCII：非 ASCII 字母的大小写不折叠
        let idx = index_mentions(&s(&["Émile"]), &docs, &opts);
        assert_eq!(idx.terms[0].total, 1);
        assert_eq!(idx.terms[0].files[0].occurrences[0].byte, text.find("Émile").unwrap());
    }

    #[test]
    fn blank_invalid_and_duplicate_terms_are_dropped_and_order_is_kept() {
        let text = "旧桥旧桥";
        let long = "长".repeat(MAX_TERM_CHARS + 1);
        let terms = vec![
            String::new(),
            "   ".to_string(),
            "\t\n".to_string(),
            "旧桥".to_string(),
            " 旧桥 ".to_string(),
            "旧桥".to_string(),
            long.clone(),
            "坏\n词".to_string(),
            "阿蘅".to_string(),
        ];
        let docs = [MentionDoc::new("a.md", "a", text)];
        let idx = index_mentions(&terms, &docs, &MentionOptions::default());
        // 合法但零命中的「阿蘅」仍在；空白 / 超长 / 含换行的被忽略；重复只留第一次
        assert_eq!(idx.terms.iter().map(|t| t.term.as_str()).collect::<Vec<_>>(), vec!["旧桥", "阿蘅"]);
        assert_eq!(idx.terms[0].total, 2);
        assert_eq!(idx.terms[1].total, 0);
        assert!(idx.terms[1].files.is_empty());

        assert_eq!(validate_term(" 沈青禾 ").unwrap(), "沈青禾");
        assert_eq!(validate_term("Old Bridge").unwrap(), "Old Bridge");
        assert_eq!(validate_term(&"字".repeat(MAX_TERM_CHARS)).unwrap().chars().count(), MAX_TERM_CHARS);
        assert_eq!(validate_term(""), Err(TermError::Empty));
        assert_eq!(validate_term("  \u{3000} "), Err(TermError::Empty));
        assert_eq!(validate_term("a\nb"), Err(TermError::ControlChar));
        assert_eq!(validate_term("a\tb"), Err(TermError::ControlChar));
        assert_eq!(validate_term(&long), Err(TermError::TooLong { chars: MAX_TERM_CHARS + 1, max: MAX_TERM_CHARS }));
        assert!(validate_term("a\nb").unwrap_err().explain(true).contains("控制字符"));
        assert!(!validate_term("a\nb").unwrap_err().explain(false).contains("控制"));
        assert!(TermError::TooMany { max: MAX_TERMS }.explain(true).contains("最多"));
    }

    #[test]
    fn snippet_at_handles_trim_crlf_and_long_lines() {
        let text = "第一行\r\n    沈青禾推开门，看见旧桥还在。  \r\n第三行";
        let b = text.find("沈青禾").unwrap();
        let sn = snippet_at(text, b, "沈青禾".len()).unwrap();
        assert_eq!(sn.text, "沈青禾推开门，看见旧桥还在。");
        assert_eq!(sn.hit_start, 0);
        assert_eq!(sn.hit_len, "沈青禾".len());
        assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], "沈青禾");
        assert!(sn.after().starts_with("推开门"));
        let b2 = text.find("旧桥").unwrap();
        let sn2 = snippet_at(text, b2, "旧桥".len()).unwrap();
        assert_eq!(sn2.text, "沈青禾推开门，看见旧桥还在。");
        assert_eq!(&sn2.text[sn2.hit_start..sn2.hit_start + sn2.hit_len], "旧桥");
        assert_eq!(sn2.before(), "沈青禾推开门，看见");
        assert_eq!(sn2.after(), "还在。");

        // 超长行：围绕命中开窗，两侧是省略号，命中仍在正中可切
        let long = format!("{}命中{}", "甲".repeat(100), "乙".repeat(100));
        let b = long.find("命中").unwrap();
        let sn = snippet_at(&long, b, "命中".len()).unwrap();
        assert!(sn.text.starts_with('…') && sn.text.ends_with('…'), "{}", sn.text);
        assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], "命中");
        assert!(sn.text.chars().count() <= SNIPPET_MAX_CHARS + 2);
        // 长词（比窗口上限还长）整词保留
        let term = "长".repeat(MAX_TERM_CHARS);
        let body = format!("前{}后", term);
        let sn = snippet_at(&body, "前".len(), term.len()).unwrap();
        assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], term);

        // 非法入参不 panic
        assert!(snippet_at("abc", 4, 1).is_none());
        assert!(snippet_at("abc", 1, 0).is_none());
        assert!(snippet_at("abc", 2, 5).is_none());
        assert!(snippet_at("中文", 1, 3).is_none());
        assert!(snippet_at("", 0, 1).is_none());
    }

    #[test]
    fn col_counts_characters_not_bytes() {
        let text = "😀旧桥";
        let docs = [MentionDoc::new("e.md", "e", text)];
        let idx = index_mentions(&s(&["旧桥"]), &docs, &MentionOptions::default());
        let o = &idx.terms[0].files[0].occurrences[0];
        assert_eq!(o.byte, 4);
        assert_eq!(o.col, 2, "emoji 算 1 列");
        assert_eq!(o.line, 1);
        assert_eq!(&text[o.byte..o.byte + "旧桥".len()], "旧桥");
    }

    #[test]
    fn snippets_are_capped_per_file_but_all_positions_are_kept() {
        let text = (0..10).map(|_| "灯").collect::<Vec<_>>().join("，");
        let docs = [MentionDoc::new("l.md", "l", &text)];
        let opts = MentionOptions::default().with_snippets(2);
        let idx = index_mentions(&s(&["灯"]), &docs, &opts);
        let f = &idx.terms[0].files[0];
        assert_eq!(f.count, 10);
        assert_eq!(f.occurrences.len(), 10);
        assert!(f.occurrences[0].snippet.is_some());
        assert!(f.occurrences[1].snippet.is_some());
        assert!(f.occurrences[2..].iter().all(|o| o.snippet.is_none()));
        for (i, o) in f.occurrences.iter().enumerate() {
            assert_eq!(o.byte, text.find("灯").unwrap() + i * "，灯".len());
            assert_eq!((o.line, o.col), (1, i * 2 + 1));
        }
        // 不附片段时一个 snippet 都不带，但位置齐全
        let idx = index_mentions(&s(&["灯"]), &docs, &MentionOptions::default().with_snippets(0));
        assert!(idx.terms[0].files[0].occurrences.iter().all(|o| o.snippet.is_none()));
        assert_eq!(idx.terms[0].files[0].count, 10);
    }

    #[test]
    fn a_long_document_is_counted_exactly() {
        let unit = "灯塔下有人。";
        let text = unit.repeat(20_000);
        let docs = [MentionDoc::new("big.md", "大", &text)];
        let idx = index_mentions(&s(&["灯塔", "没有出现"]), &docs, &MentionOptions::default());
        let t = &idx.terms[0];
        assert_eq!(t.total, 20_000);
        let f = &t.files[0];
        assert_eq!(f.count, 20_000);
        assert_eq!(f.occurrences.len(), 20_000);
        assert_eq!(f.occurrences[0].byte, 0);
        assert_eq!(f.occurrences[1].byte, unit.len());
        assert_eq!(f.occurrences[19_999].byte, unit.len() * 19_999);
        assert_eq!(f.occurrences[0].col, 1);
        assert_eq!(f.occurrences[7].col, 7 * 6 + 1);
        assert!(f.occurrences[..DEFAULT_SNIPPETS_PER_FILE].iter().all(|o| o.snippet.is_some()));
        assert!(f.occurrences[DEFAULT_SNIPPETS_PER_FILE..].iter().all(|o| o.snippet.is_none()));
        let sn = f.occurrences[0].snippet.as_ref().unwrap();
        assert_eq!(&sn.text[sn.hit_start..sn.hit_start + sn.hit_len], "灯塔");
        assert_eq!(idx.terms[1].total, 0);
    }

    #[test]
    fn terms_persist_roundtrip_dedup_trim_and_utf8() {
        let dir = tmp("roundtrip");
        let path = mentions_path(&dir);
        assert!(!path.exists());
        let empty = load_terms(&dir);
        assert!(empty.terms.is_empty() && empty.warnings.is_empty() && !empty.damaged);

        let saved = save_terms(&dir, &s(&[" 沈青禾 ", "旧桥", "沈青禾", "Mira", "旧桥"])).unwrap();
        assert_eq!(saved, s(&["沈青禾", "旧桥", "Mira"]));
        assert!(path.is_file());
        let raw = fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["terms"], serde_json::json!(["沈青禾", "旧桥", "Mira"]));
        assert!(raw.contains("沈青禾"), "UTF-8 原样写：{raw}");
        assert!(raw.contains('\n'));
        let load = load_terms(&dir);
        assert_eq!(load.terms, saved);
        assert!(load.warnings.is_empty() && !load.damaged);

        // 去重保序：顺序跟着调用方给的新顺序走
        let saved2 = save_terms(&dir, &s(&["Mira", "沈青禾", "Mira", " 旧桥 "])).unwrap();
        assert_eq!(saved2, s(&["Mira", "沈青禾", "旧桥"]));
        assert_eq!(load_terms(&dir).terms, saved2);
        // 清空成空表也是合法写入
        let saved3 = save_terms(&dir, &[]).unwrap();
        assert!(saved3.is_empty());
        assert_eq!(load_terms(&dir).terms, Vec::<String>::new());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_json_falls_back_to_empty_with_warning_and_can_be_rebuilt() {
        let dir = tmp("badjson");
        fs::create_dir_all(dir.join(".orditex")).unwrap();
        fs::write(mentions_path(&dir), "{ this is not json").unwrap();
        let load = load_terms(&dir);
        assert!(load.terms.is_empty());
        assert!(load.damaged);
        assert!(matches!(load.warnings.as_slice(), [TermsWarning::BadJson(_)]), "{:?}", load.warnings);
        let txt = load.warnings_text(true).unwrap();
        assert!(txt.contains("mentions.json"), "{txt}");
        assert!(!load.warnings_text(false).unwrap().contains("词表"));

        // 版本不认识 → 空表 + 警告
        fs::write(mentions_path(&dir), r#"{"version":2,"terms":["旧桥"]}"#).unwrap();
        let load = load_terms(&dir);
        assert!(load.terms.is_empty() && load.damaged);
        assert_eq!(load.warnings, vec![TermsWarning::UnsupportedVersion(2)]);

        // 缺字段 / 类型不对 → BadJson
        fs::write(mentions_path(&dir), r#"{"version":1}"#).unwrap();
        let load = load_terms(&dir);
        assert!(load.terms.is_empty() && load.damaged && matches!(load.warnings[0], TermsWarning::BadJson(_)));
        fs::write(mentions_path(&dir), r#"{"version":1,"terms":"x"}"#).unwrap();
        assert!(load_terms(&dir).damaged);
        fs::write(mentions_path(&dir), b"\xff\xfe\xff").unwrap();
        let load = load_terms(&dir);
        assert!(load.terms.is_empty() && load.damaged && matches!(load.warnings[0], TermsWarning::BadJson(_)));

        // 合法 JSON 里的坏项被丢弃并记警告；好项保留（trim、去重、保序）
        fs::write(
            mentions_path(&dir),
            r#"{"version":1,"terms":[" 旧桥 ","旧桥","",5,"坏\n词","阿蘅"]}"#,
        )
        .unwrap();
        let load = load_terms(&dir);
        assert_eq!(load.terms, s(&["旧桥", "阿蘅"]));
        assert!(!load.damaged);
        assert_eq!(load.warnings, vec![TermsWarning::DroppedInvalid(3)]);

        // 坏文件可以重建：显式保存一次就恢复成合法词表
        fs::write(mentions_path(&dir), "{ broken").unwrap();
        let saved = save_terms(&dir, &s(&["沈青禾"])).unwrap();
        assert_eq!(saved, s(&["沈青禾"]));
        let load = load_terms(&dir);
        assert_eq!(load.terms, s(&["沈青禾"]));
        assert!(load.warnings.is_empty() && !load.damaged);

        // 缺失 → 空表、不警告、不算损坏
        let missing = load_terms(&tmp("missing"));
        assert!(missing.terms.is_empty() && missing.warnings.is_empty() && !missing.damaged);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_terms_rejects_invalid_terms_without_touching_the_file() {
        let dir = tmp("strict");
        let saved = save_terms(&dir, &s(&["旧桥"])).unwrap();
        assert_eq!(saved, s(&["旧桥"]));
        let before = fs::read_to_string(mentions_path(&dir)).unwrap();

        let e = save_terms(&dir, &s(&["旧桥", "坏\n词"])).unwrap_err();
        assert!(e.message.contains("控制字符"), "{}", e.message);
        assert_eq!(fs::read_to_string(mentions_path(&dir)).unwrap(), before, "非法保存不能动原文件");
        let e = save_terms(&dir, &s(&["   "])).unwrap_err();
        assert!(e.message.contains("空"), "{}", e.message);
        let long = "长".repeat(MAX_TERM_CHARS + 1);
        let e = save_terms(&dir, &[long]).unwrap_err();
        assert!(e.message.contains("太长"), "{}", e.message);
        let many: Vec<String> = (0..=MAX_TERMS).map(|i| format!("词{i}")).collect();
        let e = save_terms(&dir, &many).unwrap_err();
        assert!(e.message.contains("最多"), "{}", e.message);
        assert_eq!(load_terms(&dir).terms, s(&["旧桥"]));

        // 宽松路径（读盘 / 引擎）：多余词截断到上限并警告
        let file = MentionsFile { version: MENTIONS_VERSION, terms: (0..MAX_TERMS + 5).map(|i| format!("词{i}")).collect() };
        let json = serde_json::to_string(&file).unwrap();
        let load = parse_terms_json(&json);
        assert_eq!(load.terms.len(), MAX_TERMS);
        assert!(load.warnings.iter().any(|w| matches!(w, TermsWarning::Truncated { kept, dropped } if *kept == MAX_TERMS && *dropped == 5)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_scan_reads_once_skips_archived_out_and_reports_missing() {
        let dir = tmp("project");
        fs::create_dir_all(dir.join("第一卷")).unwrap();
        fs::create_dir_all(dir.join("out")).unwrap();
        fs::write(dir.join("第一卷/第一章.md"), "沈青禾推门。\n").unwrap();
        fs::write(dir.join("第二章.md"), "沈青禾回头。\n").unwrap();
        fs::write(dir.join("锁定.md"), "沈青禾在锁定的文档里。\n").unwrap();
        fs::write(dir.join("已归档.md"), "沈青禾在归档里，不算。\n").unwrap();
        fs::write(dir.join("out/草稿.md"), "沈青禾在 out 里，不算。\n").unwrap();
        fs::write(dir.join("会丢.md"), "沈青禾还没写到这里。\n").unwrap();
        fs::write(dir.join("乱码.md"), "沈青禾先写成正常的样子。\n").unwrap();
        let mut project = Project::create(&dir, "F-27 测试").unwrap();
        project.set_locked("锁定.md", true).unwrap();
        project.archive("已归档.md").unwrap();
        project.save().unwrap();
        fs::remove_file(dir.join("会丢.md")).unwrap();
        // 制造一篇编码损坏的稿子：不是 UTF-8、不是 UTF-16、也不是 GBK → 解码出现替换字符
        fs::write(dir.join("乱码.md"), [0xFFu8, 0xFF, 0xFF]).unwrap();
        assert!(project.archived_docs().iter().any(|d| d.contains("已归档")));
        assert!(!project.docs().iter().any(|d| d.contains("已归档")));

        let scan = scan_project_mentions(&project, &s(&["沈青禾", "没出现"]), &MentionOptions::default());
        assert_eq!(scan.index.terms[0].total, 3, "锁定文档照常统计；归档 / out / 缺失 / 乱码的都不算");
        assert_eq!(scan.docs_scanned, 3);
        assert_eq!(scan.docs_skipped, 2, "缺文件的 + 编码损坏的各一篇");
        let rels: Vec<&str> = scan.index.terms[0].files.iter().map(|f| f.rel.as_str()).collect();
        assert!(rels.contains(&"第一卷/第一章.md") && rels.contains(&"第二章.md") && rels.contains(&"锁定.md"), "{rels:?}");
        assert!(!rels.iter().any(|r| r.contains("归档") || r.starts_with("out/") || *r == "乱码.md"));
        let read_failed = scan
            .warnings
            .iter()
            .find(|w| matches!(w, ScanWarning::ReadFailed { rel, .. } if rel == "会丢.md"))
            .expect("缺失的文档应记 ReadFailed");
        let msg = read_failed.describe(true);
        assert!(msg.contains("读不出来") && msg.contains("会丢.md"), "{msg}");
        let msg_en = read_failed.describe(false);
        assert!(!msg_en.contains("读不出来") && msg_en.contains("Skipped"), "{msg_en}");
        let damaged = scan
            .warnings
            .iter()
            .find(|w| matches!(w, ScanWarning::EncodingDamaged { rel } if rel == "乱码.md"))
            .expect("编码损坏的文档应记 EncodingDamaged");
        assert!(damaged.describe(true).contains("编码损坏"), "{}", damaged.describe(true));
        let d_en = damaged.describe(false);
        assert!(d_en.contains("encoding is damaged") && !d_en.contains("编码"), "{d_en}");
        assert_eq!(scan.warnings.len(), 2);
        assert_eq!(scan.index.terms[1].total, 0);
        // 标题来自 manifest（不是文件名带扩展名）
        let f = scan.index.terms[0].files.iter().find(|f| f.rel == "第一卷/第一章.md").unwrap();
        assert_eq!(f.title, project.node("第一卷/第一章.md").unwrap().title);
        // 空词表：不读正文，也不算跳过
        let none = scan_project_mentions(&project, &[], &MentionOptions::default());
        assert!(none.index.is_empty());
        assert_eq!((none.docs_scanned, none.docs_skipped), (0, 0));
        assert!(none.warnings.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}