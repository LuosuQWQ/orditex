//! F-26：全库替换（人物改名）的存储引擎。
//!
//! 三件事，分层清楚，全部可单测：
//! - [`preview_replace`]：**只读**扫描工程内非归档的文本文档（manifest 里的 `Doc` 节点），
//!   逐文件逐命中给出位置 / 单行上下文 / 替换后长度变化；锁定文稿、外部资源、归档、成稿产物目录
//!   （`out/` 与 compile.json 登记的产物目录）、坏编码或读失败的文件都不参与替换（后几类给 warning）。
//! - [`apply_replace`]：按选择（哪些文件的哪些命中序号）**先合成新全文 → 先给每个将改的文件拍快照
//!   （标签 [`REPLACE_LABEL`]）→ 再逐个原子写**。任何一步失败：已写文件按原始字节回滚，文档、
//!   manifest 一个字节都不多改；快照失败则一个文件都不写。编码 / BOM / 已有行尾逐字节保留，
//!   只有「替换文本里新带进来的换行」跟随目标文件的换行风格；manifest 不增不删。
//! - [`rollback_replace`]：拿 apply 返回的 [`ReplaceReport`] 把每个文件按它的替换前快照写回原路径。
//!   与 `SnapshotStore::restore` 的关系：快照格式与存储完全相同（同一 `SnapshotStore`），
//!   所以也能用 `snapshot.restore <rel> <snapshot_id>` 或 GUI 版本历史手动恢复；本函数多做三件事：
//!   按报告里的原编码 / BOM 重新编码并校验原始字节哈希（保证是**原始字节**，连混合行尾也不动）、
//!   回滚前先给当前内容拍一份 [`ROLLBACK_LABEL`] 安全快照、逐个文件收集成败。
//!
//! 匹配统一用 `regex` crate：字面量模式先把模式 `regex::escape` 再交给同一引擎（因此大小写不敏感
//! 对 Unicode 也成立），替换文本用**不展开**的字面量（`$1` / `$$` 原样落盘）；正则模式的替换文本
//! 交给 `Captures::expand`（支持 `$1`、`${name}`、`$$` 字面量 `$`）。零长度匹配一律跳过。

use std::collections::BTreeSet;
use std::path::Path;

use orditex_core::{OrditexError, Result};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic;
use crate::encoding::{self, TextEncoding};
use crate::newline::{self, NewlineStyle};
use crate::project::{self, Project};
use crate::snapshot::SnapshotStore;
use crate::util::{fnv1a64, join_rel, normalize_rel, read_bytes};

/// 替换前自动拍的快照标签（`SnapshotStore::list` 里能按它认出来）。
pub const REPLACE_LABEL: &str = "替换前自动";
/// 回滚前为「当前（替换后的）内容」补拍的安全快照标签。
pub const ROLLBACK_LABEL: &str = "替换回滚前自动";
/// 命中上下文：命中前 / 后各保留多少个字符（超出用省略号截断）。
pub const CONTEXT_SIDE_CHARS: usize = 10;
/// 命中片段本身最多显示多少个字符（超出截断，只影响展示，不影响替换）。
pub const MATCH_PREVIEW_CHARS: usize = 24;

fn default_true() -> bool {
    true
}

/// 一次全库替换的查询：找什么、换成什么、是否正则、是否区分大小写（默认**区分**）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceQuery {
    pub pattern: String,
    pub replacement: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default = "default_true")]
    pub case_sensitive: bool,
}

impl Default for ReplaceQuery {
    fn default() -> Self {
        Self { pattern: String::new(), replacement: String::new(), regex: false, case_sensitive: true }
    }
}

impl ReplaceQuery {
    /// 字面量查询（区分大小写）。
    pub fn literal(pattern: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self { pattern: pattern.into(), replacement: replacement.into(), regex: false, case_sensitive: true }
    }

    /// 正则查询（区分大小写，替换支持 `$1` / `${name}`）。
    pub fn regex(pattern: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self { pattern: pattern.into(), replacement: replacement.into(), regex: true, case_sensitive: true }
    }

    pub fn ignore_case(mut self) -> Self {
        self.case_sensitive = false;
        self
    }
}

/// 一处命中（按文件内出现顺序编号，下标即 `index`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceHit {
    /// 文件内序号（0 起），选择替换时用它。
    pub index: usize,
    /// 在解码后文本里的字节偏移。
    pub byte: usize,
    /// 命中原文的字节长度。
    pub len: usize,
    /// 行号（1 起）。
    pub line: usize,
    /// 列号（按字符计，1 起）。
    pub col: usize,
    /// 命中前同一行开头到命中处的片段（最多 [`CONTEXT_SIDE_CHARS`] 个字符，截断时前面带省略号）。
    pub before: String,
    /// 命中原文（换行显示成 ↵、制表符显示成空格，最多 [`MATCH_PREVIEW_CHARS`] 个字符）。
    pub matched: String,
    /// 命中结束到该行行尾的片段。
    pub after: String,
    /// 展示片段是否被截断过（原文仍是完整的）。
    pub truncated: bool,
    /// 替换后文本长度变化（字节）：展开后的替换文本字节数 − 命中原文字节数；新带入的换行已按目标文件风格计。
    pub delta_bytes: i64,
}

/// 一个文件里的全部命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileHits {
    pub rel: String,
    pub title: String,
    pub hits: Vec<ReplaceHit>,
    /// 预览时磁盘文件的原始字节哈希（FNV-1a 64，16 位十六进制）。应用时用来发现「预览后又改过」。
    pub text_hash: String,
    pub encoding: String,
    pub newline: String,
}

/// 预览时被跳过的文件及原因（不影响其它文件）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceWarning {
    pub rel: String,
    /// `locked` / `encoding` / `read`
    pub kind: String,
    pub message: String,
}

/// 只读预览结果：`files` 只含至少有一处命中的文件（按相对路径升序）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacePreview {
    pub query: ReplaceQuery,
    pub files: Vec<FileHits>,
    pub total_hits: usize,
    pub file_count: usize,
    /// 实际读取并扫描过的文档数（不含锁定 / 坏编码 / 读失败的）。
    pub scanned_files: usize,
    pub warnings: Vec<ReplaceWarning>,
}

impl ReplacePreview {
    /// 全部命中都选上（`--all` / GUI「全选」）。带上每文件哈希，应用时若文件已变会拒绝而非错位替换。
    pub fn select_all(&self) -> ReplaceSelection {
        self.files
            .iter()
            .map(|f| FileSelection {
                rel: f.rel.clone(),
                hits: (0..f.hits.len()).collect(),
                expected_hash: Some(f.text_hash.clone()),
            })
            .collect()
    }

    /// 只选某个文件里的全部命中。
    pub fn select_file(&self, rel: &str) -> Option<FileSelection> {
        let want = normalize_rel(rel);
        self.files.iter().find(|f| f.rel == want).map(|f| FileSelection {
            rel: f.rel.clone(),
            hits: (0..f.hits.len()).collect(),
            expected_hash: Some(f.text_hash.clone()),
        })
    }
}

/// 选择：某个文件里的哪些命中（下标对应预览里的 `ReplaceHit::index`）。`hits` 为空 = 这个文件不改。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSelection {
    pub rel: String,
    #[serde(default)]
    pub hits: Vec<usize>,
    /// 可选：预览时该文件的 `text_hash`；给了就在这里校验，文件在预览后变过则拒绝替换（冲突）。
    #[serde(default)]
    pub expected_hash: Option<String>,
}

pub type ReplaceSelection = Vec<FileSelection>;

/// 应用后每个被改文件的回执（也是回滚的凭据）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacedFile {
    pub rel: String,
    pub title: String,
    /// 实际替换了几处。
    pub replaced: usize,
    /// 实际替换的命中序号（升序）。
    pub hits: Vec<usize>,
    pub old_bytes: usize,
    pub new_bytes: usize,
    /// 字节变化（new − old，可负）。
    pub delta_bytes: i64,
    /// 替换前自动快照的 id。
    pub snapshot_id: String,
    /// 原文件的编码名（[`TextEncoding::name`]）。
    pub encoding: String,
    pub had_bom: bool,
    /// 替换前原始文件的字节哈希（FNV-1a 64，十六进制）。
    pub original_hash: String,
    /// 替换后写盘字节的哈希。
    pub new_hash: String,
}

/// `apply_replace` 的成功回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplaceReport {
    pub query: ReplaceQuery,
    pub files: Vec<ReplacedFile>,
    pub total_replaced: usize,
    pub file_count: usize,
    pub snapshot_count: usize,
    /// 恒为 true（部分失败走 Err，不返回半截报告）。
    pub all_ok: bool,
}

impl ReplaceReport {
    pub fn empty(query: &ReplaceQuery) -> Self {
        Self { query: query.clone(), files: Vec::new(), total_replaced: 0, file_count: 0, snapshot_count: 0, all_ok: true }
    }
}

/// 回滚时某个文件失败的原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackFailure {
    pub rel: String,
    pub message: String,
}

/// 回滚前给「当前内容」补拍的安全快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetySnapshot {
    pub rel: String,
    pub snapshot_id: String,
}

/// `rollback_replace` 的回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackReport {
    /// 成功写回原始字节的文件数。
    pub restored: usize,
    pub files: Vec<String>,
    pub failed: Vec<RollbackFailure>,
    /// 回滚前补拍的安全快照（想反悔回滚后状态时用）。
    pub safety: Vec<SafetySnapshot>,
    pub all_ok: bool,
}

// ============================================================ 纯函数：编译 / 扫描 / 上下文 / 合成

/// 编译查询：空模式报参数错；正则语法错误给出可读原因。
pub fn compile_query(query: &ReplaceQuery) -> Result<Regex> {
    if query.pattern.is_empty() {
        return Err(OrditexError::general("查找内容不能为空"));
    }
    let pat = if query.regex { query.pattern.clone() } else { regex::escape(&query.pattern) };
    RegexBuilder::new(&pat)
        .case_insensitive(!query.case_sensitive)
        .build()
        .map_err(|e| OrditexError::general(format!("正则表达式无效：{e}")))
}

fn hash_hex(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a64(bytes))
}

/// 把替换文本里的换行统一成目标文件的换行风格（只动替换文本，不动原文）。
fn newlines_for(text: &str, style: NewlineStyle) -> String {
    if !text.contains(['\r', '\n']) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(style.as_str());
            }
            '\n' => out.push_str(style.as_str()),
            other => out.push(other),
        }
    }
    out
}

/// 一处原始命中：字节区间 + 已展开、已按文件风格处理换行的替换文本。
#[derive(Debug, Clone)]
struct RawHit {
    start: usize,
    end: usize,
    replacement: String,
}

/// 在解码后的全文里找出全部非零长度命中，并算好每处的替换文本。
fn scan_text(re: &Regex, query: &ReplaceQuery, text: &str, style: NewlineStyle) -> Vec<RawHit> {
    let mut out = Vec::new();
    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(0) else { continue };
        if m.start() >= m.end() {
            // 零长度匹配（`a*`、`^` 等）：跳过，不替换、不算命中、也不会死循环。
            continue;
        }
        let mut repl = String::new();
        if query.regex {
            caps.expand(&query.replacement, &mut repl);
        } else {
            repl.push_str(&query.replacement);
        }
        out.push(RawHit { start: m.start(), end: m.end(), replacement: newlines_for(&repl, style) });
    }
    out
}

fn line_col(text: &str, byte: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for (i, ch) in text.char_indices() {
        if i >= byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn clip_head(s: &str, max: usize, truncated: &mut bool) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    *truncated = true;
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

fn clip_tail(s: &str, max: usize, truncated: &mut bool) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    *truncated = true;
    let mut out = String::from("…");
    out.extend(s.chars().skip(n - max));
    out
}

/// 单行上下文：(命中前, 命中显示, 命中后, 是否截断)。全部保证单行、有长度上限。
fn context_snippets(text: &str, start: usize, end: usize) -> (String, String, String, bool) {
    let prefix = &text[..start];
    let line_start = prefix.rfind(|c| c == '\n' || c == '\r').map(|i| i + 1).unwrap_or(0);
    let before_full = text[line_start..start].replace('\t', " ");
    let suffix = &text[end..];
    let line_end = suffix.find(|c| c == '\n' || c == '\r').map(|i| end + i).unwrap_or(text.len());
    let after_full = text[end..line_end].replace('\t', " ");
    let mut truncated = false;
    let before = clip_tail(&before_full, CONTEXT_SIDE_CHARS, &mut truncated);
    let after = clip_head(&after_full, CONTEXT_SIDE_CHARS, &mut truncated);
    let raw = &text[start..end];
    let mut norm = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                norm.push('↵');
            }
            '\n' => norm.push('↵'),
            '\t' => norm.push(' '),
            c if c.is_control() => norm.push(' '),
            c => norm.push(c),
        }
    }
    let matched = clip_head(&norm, MATCH_PREVIEW_CHARS, &mut truncated);
    (before, matched, after, truncated)
}

fn build_hit(index: usize, text: &str, raw: &RawHit) -> ReplaceHit {
    let (line, col) = line_col(text, raw.start);
    let (before, matched, after, truncated) = context_snippets(text, raw.start, raw.end);
    ReplaceHit {
        index,
        byte: raw.start,
        len: raw.end - raw.start,
        line,
        col,
        before,
        matched,
        after,
        truncated,
        delta_bytes: raw.replacement.len() as i64 - (raw.end - raw.start) as i64,
    }
}

/// 按位置顺序一次性合成：`chosen` 必须升序、去重、合法。
fn splice(text: &str, raws: &[RawHit], chosen: &[usize]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for &i in chosen {
        let r = &raws[i];
        out.push_str(&text[cursor..r.start]);
        out.push_str(&r.replacement);
        cursor = r.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn parse_encoding(name: &str) -> Option<TextEncoding> {
    match name {
        "UTF-8" => Some(TextEncoding::Utf8),
        "UTF-8 BOM" => Some(TextEncoding::Utf8Bom),
        "UTF-16 LE" => Some(TextEncoding::Utf16Le),
        "UTF-16 BE" => Some(TextEncoding::Utf16Be),
        "GBK" => Some(TextEncoding::Gbk),
        "unknown" => Some(TextEncoding::Unknown),
        _ => None,
    }
}

/// 必须是真工程（`.orditex/project.json` 存在）才往下走；`Project::open` 对普通目录会造内存 manifest，这里不认。
fn open_project(root: &Path) -> Result<Project> {
    if !root.is_dir() {
        return Err(OrditexError::not_found(format!("工程目录不存在: {}", root.display())));
    }
    let manifest = root.join(project::ORDITEX_DIR).join(project::MANIFEST_FILE);
    if !manifest.is_file() {
        return Err(OrditexError::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json）；先用 `orditex-cli proj.new --dir <目录>` 建工程",
            root.display()
        )));
    }
    Project::open(root)
}

/// 按约定不参与替换的相对路径（归档、隐藏元数据、成稿产物目录）。
fn excluded_rel(rel: &str) -> bool {
    if project::is_archived_path(rel) {
        return true;
    }
    let key = rel.replace('\\', "/").to_lowercase();
    let key = key.trim_matches('/');
    let under = |d: &str| key == d || key.strip_prefix(d).map_or(false, |r| r.starts_with('/'));
    under(".orditex") || under("out") || under(".git")
}

fn doc_title(project: &Project, rel: &str) -> String {
    project
        .node(rel)
        .map(|n| n.title.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| project::title_of(rel))
}

// ============================================================ 预览（只读）

/// 预览全库替换：只读，不写盘、不拍快照。任何文件读失败 / 坏编码都只记 warning 不影响其它文件。
pub fn preview_replace(root: impl AsRef<Path>, query: &ReplaceQuery) -> Result<ReplacePreview> {
    let root = root.as_ref();
    let project = open_project(root)?;
    let re = compile_query(query)?;
    let mut files: Vec<FileHits> = Vec::new();
    let mut warnings: Vec<ReplaceWarning> = Vec::new();
    let mut scanned = 0usize;
    let mut total = 0usize;

    for rel in project.docs() {
        let rel = normalize_rel(&rel);
        if rel.is_empty() || excluded_rel(&rel) {
            continue;
        }
        let title = doc_title(&project, &rel);
        // 锁定文稿：只读保护，跳过并说明（预览里看得到原因，不会被悄悄替换）。
        if project.is_locked(&rel) {
            warnings.push(ReplaceWarning {
                rel: rel.clone(),
                kind: "locked".into(),
                message: if title == rel { "文档已锁定，已跳过".into() } else { format!("「{title}」已锁定，已跳过") },
            });
            continue;
        }
        let path = match project.doc_path(&rel) {
            Ok(p) => p,
            Err(e) => {
                warnings.push(ReplaceWarning { rel, kind: "read".into(), message: e.message });
                continue;
            }
        };
        let raw = match read_bytes(&path) {
            Ok(b) => b,
            Err(e) => {
                warnings.push(ReplaceWarning {
                    rel: rel.clone(),
                    kind: "read".into(),
                    message: format!("读取失败，已跳过：{}", e.message),
                });
                continue;
            }
        };
        let decoded = encoding::decode(&raw);
        if decoded.encoding == TextEncoding::Unknown || decoded.had_errors {
            warnings.push(ReplaceWarning {
                rel: rel.clone(),
                kind: "encoding".into(),
                message: format!("编码无法识别或内容已损坏（{}），已跳过以免写坏原稿", decoded.encoding.name()),
            });
            continue;
        }
        scanned += 1;
        let style = newline::detect(&decoded.text).style;
        let raws = scan_text(&re, query, &decoded.text, style);
        if raws.is_empty() {
            continue;
        }
        let hits: Vec<ReplaceHit> =
            raws.iter().enumerate().map(|(i, r)| build_hit(i, &decoded.text, r)).collect();
        total += hits.len();
        files.push(FileHits {
            rel,
            title,
            hits,
            text_hash: hash_hex(&raw),
            encoding: decoded.encoding.name().to_string(),
            newline: style.name().to_string(),
        });
    }

    Ok(ReplacePreview {
        query: query.clone(),
        file_count: files.len(),
        files,
        total_hits: total,
        scanned_files: scanned,
        warnings,
    })
}

// ============================================================ 应用（先快照，一次事务落盘）

struct PreparedFile {
    rel: String,
    title: String,
    path: std::path::PathBuf,
    raw_old: Vec<u8>,
    original_text: String,
    new_bytes: Vec<u8>,
    encoding: TextEncoding,
    had_bom: bool,
    chosen: Vec<usize>,
}

/// 应用替换。
///
/// 顺序严格是：**先全部算好新字节（无写入）→ 逐个拍替换前快照 → 再逐个原子写**。
/// - 读失败 / 坏编码 / 无法按原编码编码 / 命中序号越界 / 预览后文件已变：在拍快照与写盘之前就返回 Err，
///   文档一个字节都不动；
/// - 快照创建失败：不写任何文档；
/// - 写盘阶段任何文件失败：已写文件逐个写回**原始字节**（含 BOM / 编码），错误信息里写明回滚了几个、
///   哪些文件、失败原因；回滚本身失败的文件会点名并提示用「替换前自动」快照手动恢复。
///
/// 返回的 Err 的 `code`：参数 / 正则 / 编码问题为 `General`（CLI 退出码 1），预览后已变为 `Conflict`（7），
/// 命中越界为 `OutOfRange`，写盘失败保留底层错误码（CLI 把写失败统一折成 7）。
pub fn apply_replace(
    root: impl AsRef<Path>,
    query: &ReplaceQuery,
    selected: &[FileSelection],
) -> Result<ReplaceReport> {
    let root = root.as_ref();
    let project = open_project(root)?;
    let re = compile_query(query)?;

    let docs: BTreeSet<String> = project.docs().into_iter().map(|r| normalize_rel(&r)).collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for sel in selected {
        let rel = normalize_rel(&sel.rel);
        if !seen.insert(rel.clone()) {
            return Err(OrditexError::general(format!("同一文件被重复选择：{rel}（未写入任何文件）")));
        }
        if !docs.contains(&rel) || excluded_rel(&rel) {
            return Err(OrditexError::general(format!(
                "{rel} 不是工程内可编辑的文本文档（归档 / 外部资源 / 未登记的文件不参与替换；未写入任何文件）"
            )));
        }
        if project.is_locked(&rel) {
            return Err(OrditexError::conflict(format!("{rel} 已锁定，未替换（先在侧栏解锁；未写入任何文件）")));
        }
    }

    // ---- 阶段 1：全部算好（不写盘、不拍快照）----
    let mut prepared: Vec<PreparedFile> = Vec::new();
    for sel in selected {
        if sel.hits.is_empty() {
            continue;
        }
        let rel = normalize_rel(&sel.rel);
        let path = project.doc_path(&rel)?;
        let raw = read_bytes(&path).map_err(|e| {
            OrditexError::new(e.code, format!("读取 {rel} 失败（未写入任何文件）：{}", e.message))
        })?;
        if let Some(expect) = &sel.expected_hash {
            let actual = hash_hex(&raw);
            if expect != &actual {
                return Err(OrditexError::conflict(format!(
                    "{rel} 在预览之后已被修改（期望 {expect}，实际 {actual}）；请重新预览再替换（未写入任何文件）"
                )));
            }
        }
        let decoded = encoding::decode(&raw);
        if decoded.encoding == TextEncoding::Unknown || decoded.had_errors {
            return Err(OrditexError::general(format!(
                "{rel} 的编码无法识别或内容已损坏（{}），已停止（未写入任何文件）",
                decoded.encoding.name()
            )));
        }
        let style = newline::detect(&decoded.text).style;
        let raws = scan_text(&re, query, &decoded.text, style);
        let mut chosen: Vec<usize> = sel.hits.clone();
        chosen.sort_unstable();
        chosen.dedup();
        if let Some(&bad) = chosen.iter().find(|&&i| i >= raws.len()) {
            return Err(OrditexError::out_of_range(format!(
                "{rel} 的命中序号 {bad} 超出范围（当前只有 {} 处）；请重新预览（未写入任何文件）",
                raws.len()
            )));
        }
        if chosen.is_empty() {
            continue;
        }
        let new_text = splice(&decoded.text, &raws, &chosen);
        let new_bytes = encoding::encode(&new_text, decoded.encoding, decoded.had_bom).map_err(|e| {
            OrditexError::general(format!(
                "{rel} 无法按原编码 {} 写回：{}（未写入任何文件）",
                decoded.encoding.name(),
                e.message
            ))
        })?;
        prepared.push(PreparedFile {
            title: doc_title(&project, &rel),
            rel,
            path,
            raw_old: raw,
            original_text: decoded.text,
            new_bytes,
            encoding: decoded.encoding,
            had_bom: decoded.had_bom,
            chosen,
        });
    }
    if prepared.is_empty() {
        return Ok(ReplaceReport::empty(query));
    }

    // ---- 阶段 2：先给每个将改的文件拍快照（带标签，不会被保留策略清掉）----
    let store = SnapshotStore::new(root);
    let mut snapshot_ids: Vec<String> = Vec::with_capacity(prepared.len());
    for p in &prepared {
        let meta = store.create(&p.rel, &p.original_text, Some(REPLACE_LABEL)).map_err(|e| {
            OrditexError::new(
                e.code,
                format!("为 {} 创建替换前快照失败，未写入任何文件：{}", p.rel, e.message),
            )
        })?;
        snapshot_ids.push(meta.id);
    }

    // ---- 阶段 3：逐个原子写；任何一步失败 → 已写文件回滚为原始字节 ----
    let mut written: Vec<usize> = Vec::new();
    let mut failure: Option<(usize, OrditexError)> = None;
    for (i, p) in prepared.iter().enumerate() {
        match write_atomic(&p.path, &p.new_bytes) {
            Ok(()) => written.push(i),
            Err(e) => {
                failure = Some((i, e));
                break;
            }
        }
    }
    if let Some((fail_idx, err)) = failure {
        let mut rolled: Vec<String> = Vec::new();
        let mut rollback_failed: Vec<String> = Vec::new();
        for &i in written.iter().rev() {
            let p = &prepared[i];
            match write_atomic(&p.path, &p.raw_old) {
                Ok(()) => rolled.push(p.rel.clone()),
                Err(e2) => rollback_failed.push(format!("{}（{}）", p.rel, e2.message)),
            }
        }
        let mut msg = format!("写入 {} 失败：{}", prepared[fail_idx].rel, err.message);
        if rolled.is_empty() {
            msg.push_str("；尚未写入任何文件，磁盘上的原稿保持原样");
        } else {
            msg.push_str(&format!(
                "；已回滚 {} 个已写文件为原始字节（含 BOM / 原编码）：{}",
                rolled.len(),
                rolled.join("、")
            ));
        }
        if !rollback_failed.is_empty() {
            msg.push_str(&format!(
                "；注意：以下文件回滚失败，请用版本历史里标签为「{REPLACE_LABEL}」的快照手动恢复：{}",
                rollback_failed.join("、")
            ));
        }
        return Err(OrditexError::new(err.code, msg));
    }

    // ---- 成功回执 ----
    let mut files = Vec::with_capacity(prepared.len());
    let mut total = 0usize;
    for (i, p) in prepared.into_iter().enumerate() {
        let replaced = p.chosen.len();
        total += replaced;
        files.push(ReplacedFile {
            title: p.title,
            rel: p.rel,
            replaced,
            hits: p.chosen,
            old_bytes: p.raw_old.len(),
            new_bytes: p.new_bytes.len(),
            delta_bytes: p.new_bytes.len() as i64 - p.raw_old.len() as i64,
            snapshot_id: snapshot_ids[i].clone(),
            encoding: p.encoding.name().to_string(),
            had_bom: p.had_bom,
            original_hash: hash_hex(&p.raw_old),
            new_hash: hash_hex(&p.new_bytes),
        });
    }
    let file_count = files.len();
    let snapshot_count = files.len();
    Ok(ReplaceReport {
        query: query.clone(),
        files,
        total_replaced: total,
        file_count,
        snapshot_count,
        all_ok: true,
    })
}

// ============================================================ 回滚（按报告 + 替换前快照恢复原始字节）

/// 把报告里的每个文件按它的「替换前自动」快照写回原路径，返回成功文件数与逐文件成败。
///
/// - 快照正文（解码后的原文）按报告记录的原编码 / BOM 重新编码，并校验哈希等于 `original_hash`
///   才写盘 —— 恢复的是**原始字节**（含 BOM、编码、原有混合行尾）；
/// - 写回之前先给磁盘上的当前内容拍一份 [`ROLLBACK_LABEL`] 快照（想反悔这次回滚时可用）；
/// - 单个文件失败（快照缺失、被改过、只读…）只记进 `failed`，不影响其它文件；manifest 不动。
pub fn rollback_replace(root: impl AsRef<Path>, report: &ReplaceReport) -> Result<RollbackReport> {
    let root = root.as_ref();
    let project = open_project(root)?;
    let store = SnapshotStore::new(root);
    let mut out = RollbackReport { restored: 0, files: Vec::new(), failed: Vec::new(), safety: Vec::new(), all_ok: true };
    for f in &report.files {
        match rollback_one(&project, &store, f) {
            Ok(safety) => {
                out.restored += 1;
                out.files.push(f.rel.clone());
                if let Some(snapshot_id) = safety {
                    out.safety.push(SafetySnapshot { rel: f.rel.clone(), snapshot_id });
                }
            }
            Err(e) => out.failed.push(RollbackFailure { rel: f.rel.clone(), message: e.message }),
        }
    }
    out.all_ok = out.failed.is_empty();
    Ok(out)
}

fn rollback_one(project: &Project, store: &SnapshotStore, f: &ReplacedFile) -> Result<Option<String>> {
    let rel = normalize_rel(&f.rel);
    if rel.is_empty() {
        return Err(OrditexError::general("报告里的文件路径为空"));
    }
    let path = join_rel(project.root(), &rel)?;
    let meta = store.read_meta(&rel, &f.snapshot_id)?;
    if normalize_rel(&meta.doc) != rel {
        return Err(OrditexError::conflict(format!(
            "快照 {} 属于 {}，不是 {rel}；拒绝把别的文档写进来",
            f.snapshot_id, meta.doc
        )));
    }
    if meta.label.as_deref() != Some(REPLACE_LABEL) {
        return Err(OrditexError::conflict(format!(
            "快照 {} 的标签是 {:?}，不是「{REPLACE_LABEL}」；拒绝用它回滚全库替换",
            f.snapshot_id, meta.label
        )));
    }
    let text = store.read_body(&meta)?;
    let enc = parse_encoding(&f.encoding)
        .ok_or_else(|| OrditexError::general(format!("报告里的编码名不认识：{:?}", f.encoding)))?;
    if enc == TextEncoding::Unknown {
        return Err(OrditexError::general(format!("{rel} 的编码无法识别，不能写回")));
    }
    let bytes = encoding::encode(&text, enc, f.had_bom)?;
    let actual = hash_hex(&bytes);
    if actual != f.original_hash {
        return Err(OrditexError::conflict(format!(
            "{rel} 的快照重新编码后与替换前原始字节不一致（期望 {}，实际 {actual}）；未写回，避免写入半截内容",
            f.original_hash
        )));
    }
    let mut safety = None;
    if path.exists() {
        if crate::util::is_readonly(&path) {
            return Err(crate::util::readonly_error(&path));
        }
        let current_raw = read_bytes(&path)?;
        let decoded = encoding::decode(&current_raw);
        if decoded.encoding == TextEncoding::Unknown || decoded.had_errors {
            return Err(OrditexError::general(format!(
                "{rel} 当前内容解码失败，无法在回滚前拍安全快照；未写回"
            )));
        }
        let snap = store.create(&rel, &decoded.text, Some(ROLLBACK_LABEL))?;
        safety = Some(snap.id);
    }
    write_atomic(&path, &bytes)?;
    Ok(safety)
}
