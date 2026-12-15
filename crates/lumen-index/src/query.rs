//! 搜索面板的数据源类型（GUI 直接吃这几个结构，字段与 `agents/P4-索引与搜索.md` 对齐）。

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// 单次搜索默认最多返回多少条命中（面板滚动上限；0 当作不限）。
pub const DEFAULT_LIMIT: usize = 10_000;
/// 命中片段的最大字符数（超出时围绕首个命中开窗，两侧加 `…`）。
pub const PREVIEW_MAX_CHARS: usize = 160;

/// 搜索范围。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    /// 只搜这一篇（工程相对路径）。
    File(String),
    /// 全库。
    Project,
}

impl Scope {
    pub fn file(path: impl Into<String>) -> Self {
        Scope::File(path.into())
    }
    pub fn project() -> Self {
        Scope::Project
    }
    pub fn is_project(&self) -> bool {
        matches!(self, Scope::Project)
    }
}

/// 一次搜索的请求。
///
/// 字段是 GUI 搜索面板的一比一映射：
/// `text` 输入框、`case_sensitive`/`whole_word` 两个开关、`scope` 文件/工程切换、`limit` 结果上限。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// 查询串。空串 → 空结果（不是错误）。
    pub text: String,
    /// 区分大小写（默认关；关时只折叠 ASCII 大小写，CJK 不受影响）。
    pub case_sensitive: bool,
    /// 全词匹配（词 = 字母/数字/下划线；两侧不能紧邻词字符）。
    pub whole_word: bool,
    pub scope: Scope,
    /// 命中条数上限（按 `line` 聚合后计；0 表示不限）。
    pub limit: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            case_sensitive: false,
            whole_word: false,
            scope: Scope::Project,
            limit: DEFAULT_LIMIT,
        }
    }
}

impl SearchQuery {
    /// 全库搜索，其余取默认。
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }
    /// 全文搜索（项目内）。
    pub fn project(text: impl Into<String>) -> Self {
        Self::new(text)
    }
    /// 只在某一篇里搜。
    pub fn in_file(text: impl Into<String>, path: impl Into<String>) -> Self {
        Self { text: text.into(), scope: Scope::File(path.into()), ..Default::default() }
    }
    pub fn with_case_sensitive(mut self, on: bool) -> Self {
        self.case_sensitive = on;
        self
    }
    pub fn with_whole_word(mut self, on: bool) -> Self {
        self.whole_word = on;
        self
    }
    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
    pub fn with_scope(mut self, scope: Scope) -> Self {
        self.scope = scope;
        self
    }
}

/// 一条命中：一篇文档的一行（该行内的全部命中区间放在 `ranges`）。
///
/// - `line` / `col` 都是 **1 起**，`col` 按字符计（与 `TextBuffer::byte_to_line_col` 同口径）；
/// - `preview` 是这一行的文本（去首尾空白、超长时围绕首个命中开窗，两侧加 `…`）；
/// - `ranges` 是 **相对 `preview` 的字节区间**，可直接给高亮用（必定落在 UTF-8 char 边界上）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub preview: String,
    pub ranges: Vec<Range<usize>>,
}

impl SearchHit {
    /// 命中片段里第一处的原文。
    pub fn matched(&self) -> Option<&str> {
        let r = self.ranges.first()?;
        self.preview.get(r.clone())
    }
    /// `第一卷/第一章.md:12:5`（给 CLI 打印 / 面板副标题用）。
    pub fn location(&self) -> String {
        format!("{}:{}:{}", self.path, self.line, self.col)
    }
}

/// 一次搜索的结果 + 诊断数字（面板状态栏可以显示 `命中 N 处 · 扫了 M 篇`）。
#[derive(Debug, Clone, Default)]
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    /// 因为 `limit` 提前停下的（还有更多命中没返回）。
    pub truncated: bool,
    /// 倒排筛出的候选文档数（= 验证阶段最多要看多少篇）。
    pub candidate_docs: usize,
    /// 实际逐字验证过的文档数。
    pub docs_scanned: usize,
    /// 索引里的文档总数。
    pub total_docs: usize,
    pub elapsed_us: u64,
}

impl SearchOutcome {
    pub fn len(&self) -> usize {
        self.hits.len()
    }
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }
    pub fn summary(&self) -> String {
        format!(
            "命中 {} 行 · 候选 {} 篇 / 全部 {} 篇 · 扫 {} 篇 · {:.2}ms{}",
            self.hits.len(),
            self.candidate_docs,
            self.total_docs,
            self.docs_scanned,
            self.elapsed_us as f64 / 1000.0,
            if self.truncated { " · 已截断" } else { "" }
        )
    }
    /// 按文档分组（面板树形展示用）：保持命中出现顺序。
    pub fn group_by_path(&self) -> Vec<(&str, Vec<&SearchHit>)> {
        let mut out: Vec<(&str, Vec<&SearchHit>)> = Vec::new();
        for h in &self.hits {
            match out.last_mut() {
                Some((p, v)) if *p == h.path => v.push(h),
                _ => out.push((h.path.as_str(), vec![h])),
            }
        }
        out
    }
}
