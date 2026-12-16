//! F-30 保存的搜索 / 收藏文档：领域模型 + `.orditex/` 持久化。
//!
//! 规格：`docs/41-功能蓝图.md` F-30（搜索条件与常用文档存进 `.orditex/`；侧栏虚拟节点/筛选；
//! 不做复杂查询语言）、F-43（全库查找增强里复用「保存的搜索」）。
//!
//! ## 分层
//!
//! | 层 | 类型 | 干什么 |
//! |---|---|---|
//! | 纯领域层 | [`SavedSearches`] / [`SavedFavorites`] | 校验、ID 分配、去重、改名、更新条件、排序；不碰磁盘，时间由调用方传入 |
//! | 落盘层 | [`SavedStore`] | 读 `.orditex/saved-searches.json` + `.orditex/favorites.json`；改前先对齐磁盘外部变更；原子写；坏文件先备份再重建 |
//! | 只读投影 | [`resolve_favorite`] / [`SavedStore::inspect`] / [`SavedStore::summary`] | 收藏/范围文件是否缺失、已归档、越界；给 GUI / CLI 的可序列化摘要 |
//!
//! ## 文件形状（版本 [`SAVED_VERSION`]）
//!
//! ```text
//! .orditex/saved-searches.json
//! {
//!   "version": 1,
//!   "next_id": 3,
//!   "searches": [
//!     { "id": "ss-0001", "name": "旧桥伏笔",
//!       "query": { "text": "旧桥", "case_sensitive": false, "whole_word": false,
//!                  "scope": "Project", "limit": 10000 },
//!       "created_at_ms": 1765..., "updated_at_ms": 1765... }
//!   ]
//! }
//!
//! .orditex/favorites.json
//! {
//!   "version": 1,
//!   "next_id": 2,
//!   "favorites": [
//!     { "id": "fav-0001", "path": "第一卷/第一章.md", "alias": "开头", "added_at_ms": 1765... }
//!   ]
//! }
//! ```
//!
//! - `scope` 直接复用 [`crate::query::Scope`] 的 serde 形状：`"Project"` 或 `{"File":"相对/路径.md"}`。
//! - `alias` 为空/纯空白时不写进 JSON（`skip_serializing_if`）；读的时候缺失或空白都当「无别名」。
//! - 搜索条件只覆盖现有检索能力：**字面子串**（无正则）、大小写、全词、范围（全库 / 单文件）、
//!   结果上限。归档区不参与索引，所以没有 `include_archived` 开关；收藏目标被归档后会报告
//!   `Archived`（见 [`FavoriteState`]），不会自动从收藏里删除。
//!
//! ## 校验 / 冲突规则
//!
//! - **名称**：trim 后非空、≤ [`MAX_NAME_CHARS`] 字符、不含控制字符；同一集合内
//!   「trim + Unicode 小写」后不能重名（`旧桥` 与 ` 旧桥 ` 视为同名）。
//! - **搜索条件**：`text` 保留原样（不 trim 内部/首尾空格），但纯空白拒绝；≤ [`MAX_QUERY_CHARS`]
//!   字符；不能含换行/回车等控制字符（允许 `\t`）；`limit` ≤ [`MAX_QUERY_LIMIT`]（0 = 不限，沿用
//!   [`SearchQuery`] 语义）；`Scope::File` 的路径按收藏同样的规则规范化。**条件完全相同**的
//!   两条保存搜索被拒绝（[`SavedError::DuplicateQuery`]）——大小写/全词/范围/上限任一不同即视为不同。
//! - **收藏路径**：统一 `/`；拒绝绝对路径、盘符、UNC、`..`、含 `:` 的组件、控制字符；空段与 `.`
//!   归一化掉；不能指向 `.orditex/` 或 `.git/` 内部。新增收藏时目标必须是工程内**已存在的普通文件**
//!   （规范路径去重：`./a.md`、`a\\b.md`、大小写不同的同一文件都视为已收藏，幂等返回原条目）。
//! - **ID**：`ss-0001` / `fav-0001` 顺序分配，`next_id` 落盘；删除/清空后**不复用**旧 ID。
//! - **加载坏数据**：文件缺失 = 空且无警告；读不出 / 非 UTF-8 / 坏 JSON / 缺 `version` → 空 + 警告
//!   + `damaged`；`version` 不等于 1 → 同样回退并报 [`SavedWarning::UnsupportedVersion`]。
//!   合法 JSON 里的坏条目、重复 ID / 名称 / 条件 / 路径逐条丢弃并告警（`damaged = true`），
//!   其余条目照常保留。**加载绝不写盘、绝不删原文件**；下一次保存前先把坏文件原样复制到
//!   `*.json.bak`，再原子写新文件；写失败则内存回滚到改动前。
//! - **外部变更**：每个文件记录内容指纹（长度 + FNV-1a）；`refresh()` 重新加载被别的进程改过的
//!   文件；任何写操作前都先对齐磁盘，避免拿旧快照覆盖别人的新增项（仍不是跨进程锁，见已知限制）。
//!
//! ## 已知限制
//!
//! - 没有跨进程写锁：两个进程几乎同时写时仍是「后写者胜」，只是写前会重读，缩小了覆盖窗口。
//! - 没有回收站式撤销：删除/清空即时落盘（坏文件备份除外）。
//! - 保存的搜索只是**条件**，不缓存结果；结果需由 GUI/CLI 用 [`SavedQuery::to_search_query`]
//!   转成 [`SearchQuery`] 交给 [`crate::Index::search`]。

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use orditex_store::atomic::write_atomic;
use orditex_store::project::title_of;
use orditex_store::util::normalize_rel;

use crate::query::{Scope, SearchQuery, DEFAULT_LIMIT};

/// 保存的搜索文件名（位于 `<工程>/.orditex/`）。
pub const SAVED_SEARCHES_FILE: &str = "saved-searches.json";
/// 收藏文档文件名（位于 `<工程>/.orditex/`）。
pub const FAVORITES_FILE: &str = "favorites.json";
/// 两个文件共用的格式版本。
pub const SAVED_VERSION: u32 = 1;
/// 最多保存多少条搜索。
pub const MAX_SAVED_SEARCHES: usize = 200;
/// 最多收藏多少篇文档。
pub const MAX_FAVORITES: usize = 500;
/// 搜索名称最大字符数（按 char 计，不是字节）。
pub const MAX_NAME_CHARS: usize = 80;
/// 收藏别名最大字符数。
pub const MAX_ALIAS_CHARS: usize = 80;
/// 查询串最大字符数。
pub const MAX_QUERY_CHARS: usize = 256;
/// `limit` 上限（0 仍表示不限）。
pub const MAX_QUERY_LIMIT: usize = 1_000_000;
/// 搜索 ID 前缀。
pub const SEARCH_ID_PREFIX: &str = "ss-";
/// 收藏 ID 前缀。
pub const FAVORITE_ID_PREFIX: &str = "fav-";

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 名称比较键：去首尾空白 + Unicode 小写。
fn name_key(s: &str) -> String {
    s.trim().to_lowercase()
}

fn id_seq(id: &str, prefix: &str) -> Option<u64> {
    let rest = id.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok()
}

// ============================================================ 错误

/// 领域层错误。I/O 失败单独一类（[`SavedError::Io`]），其余都是校验/冲突。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedError {
    /// 落盘失败（不允许覆盖、只读、被占用、磁盘满…）。
    Io { path: String, detail: String },
    /// 搜索名称不合法（空、含控制字符等）；附带人话原因。
    InvalidName(String),
    /// 搜索名称超长。
    NameTooLong { max: usize },
    /// 同一搜索集合里已有同名（trim + 小写后相同）条目。
    DuplicateName { existing_id: String, name: String },
    /// 已有条件完全相同的保存搜索。
    DuplicateQuery { existing_id: String, existing_name: String },
    /// 搜索条件不合法（空查询、超长、控制字符、上限过大、范围路径非法）。
    InvalidQuery(String),
    /// 文件路径不合法（绝对路径、`..`、盘符、冒号、控制字符、空路径、内部目录）。
    InvalidPath(String),
    /// 收藏别名不合法（超长、控制字符）。
    InvalidAlias(String),
    /// 按 ID 找不到条目。
    NotFound { id: String },
    /// 收藏目标在工程里不存在。
    TargetMissing { rel: String },
    /// 收藏目标存在但不是普通文件（目录等）。
    TargetNotFile { rel: String },
    /// 收藏目标解析后跑到了工程目录之外（符号链接/联接）。
    TargetOutside { rel: String },
    /// 超过上限。
    TooMany { what: &'static str, max: usize },
}

impl SavedError {
    /// 人话解释。`zh = false` 时给英文。
    pub fn explain(&self, zh: bool) -> String {
        match self {
            SavedError::Io { path, detail } => {
                if zh {
                    format!("写入失败（{path}）：{detail}")
                } else {
                    format!("Failed to write {path}: {detail}")
                }
            }
            SavedError::InvalidName(reason) => {
                if zh {
                    format!("名称不合法：{reason}")
                } else {
                    format!("Invalid name: {reason}")
                }
            }
            SavedError::NameTooLong { max } => {
                if zh {
                    format!("名称过长（最多 {max} 个字符）")
                } else {
                    format!("Name is too long (at most {max} characters)")
                }
            }
            SavedError::DuplicateName { existing_id, name } => {
                if zh {
                    format!("已经有同名的保存搜索「{name}」（{existing_id}）")
                } else {
                    format!("A saved search named \"{name}\" already exists ({existing_id})")
                }
            }
            SavedError::DuplicateQuery { existing_id, existing_name } => {
                if zh {
                    format!("同样的搜索条件已经保存为「{existing_name}」（{existing_id}）")
                } else {
                    format!("The same search criteria are already saved as \"{existing_name}\" ({existing_id})")
                }
            }
            SavedError::InvalidQuery(reason) => {
                if zh {
                    format!("搜索条件不合法：{reason}")
                } else {
                    format!("Invalid search criteria: {reason}")
                }
            }
            SavedError::InvalidPath(reason) => {
                if zh {
                    format!("路径不合法：{reason}")
                } else {
                    format!("Invalid path: {reason}")
                }
            }
            SavedError::InvalidAlias(reason) => {
                if zh {
                    format!("别名不合法：{reason}")
                } else {
                    format!("Invalid alias: {reason}")
                }
            }
            SavedError::NotFound { id } => {
                if zh {
                    format!("找不到条目：{id}")
                } else {
                    format!("No entry with id {id}")
                }
            }
            SavedError::TargetMissing { rel } => {
                if zh {
                    format!("收藏的文档不在工程里：{rel}")
                } else {
                    format!("The document to favorite is not in the project: {rel}")
                }
            }
            SavedError::TargetNotFile { rel } => {
                if zh {
                    format!("只能收藏文件，不能收藏目录：{rel}")
                } else {
                    format!("Only files can be favorited, not directories: {rel}")
                }
            }
            SavedError::TargetOutside { rel } => {
                if zh {
                    format!("目标解析后不在工程目录内，拒绝收藏：{rel}")
                } else {
                    format!("The target resolves outside the project: {rel}")
                }
            }
            SavedError::TooMany { what, max } => {
                if zh {
                    format!("{what}已达上限 {max} 条")
                } else {
                    format!("Too many {what} (limit {max})")
                }
            }
        }
    }
    fn zh(&self) -> String {
        self.explain(true)
    }
}

impl std::fmt::Display for SavedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.explain(true))
    }
}

impl std::error::Error for SavedError {}

fn io_err(path: &Path, e: impl std::fmt::Display) -> SavedError {
    SavedError::Io { path: path.display().to_string(), detail: e.to_string() }
}

// ============================================================ 校验

/// 校验并规范化搜索名称：trim；非空；≤ [`MAX_NAME_CHARS`] 字符；不含控制字符。
pub fn validate_name(raw: &str) -> Result<String, SavedError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(SavedError::InvalidName("名称不能为空".into()));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(SavedError::InvalidName("名称不能包含换行等控制字符".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(SavedError::NameTooLong { max: MAX_NAME_CHARS });
    }
    Ok(name.to_string())
}

/// 校验并规范化收藏别名：`None` / 纯空白 → `None`；否则 trim、非控制字符、≤ [`MAX_ALIAS_CHARS`]。
pub fn normalize_alias(alias: Option<&str>) -> Result<Option<String>, SavedError> {
    match alias {
        None => Ok(None),
        Some(raw) => {
            let a = raw.trim();
            if a.is_empty() {
                return Ok(None);
            }
            if a.chars().any(|c| c.is_control()) {
                return Err(SavedError::InvalidAlias("别名不能包含换行等控制字符".into()));
            }
            if a.chars().count() > MAX_ALIAS_CHARS {
                return Err(SavedError::InvalidAlias(format!("别名最长 {MAX_ALIAS_CHARS} 个字符")));
            }
            Ok(Some(a.to_string()))
        }
    }
}

/// 把工程内相对路径规范化并做安全校验（不要求文件存在）：
/// 反斜杠 → `/`；拒绝空、绝对路径、盘符/UNC、`..`、含 `:` 的组件、控制字符、NUL；
/// 去掉空段与 `.` 段。返回 `/` 分隔、无前导 `./` 的规范路径。
pub fn validate_rel_path(raw: &str) -> Result<String, SavedError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(SavedError::InvalidPath("路径为空".into()));
    }
    if s.chars().any(|c| c.is_control()) {
        return Err(SavedError::InvalidPath(format!("路径含控制字符: {raw:?}")));
    }
    let s = s.replace('\\', "/");
    if s.starts_with('/') {
        return Err(SavedError::InvalidPath(format!("不允许绝对路径或 UNC 路径: {raw}")));
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return Err(SavedError::InvalidPath(format!("不允许盘符或含冒号的路径: {raw}")));
    }
    for comp in s.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            return Err(SavedError::InvalidPath(format!("不允许 .. 越出工程: {raw}")));
        }
        if comp.contains(':') {
            return Err(SavedError::InvalidPath(format!("路径组件不能含冒号: {raw}")));
        }
    }
    let norm = normalize_rel(&s);
    if norm.is_empty() {
        return Err(SavedError::InvalidPath(format!("路径为空: {raw:?}")));
    }
    Ok(norm)
}

/// 收藏路径：在 [`validate_rel_path`] 基础上拒绝 `.orditex/`、`.git/` 内部文件。
pub fn validate_favorite_path(raw: &str) -> Result<String, SavedError> {
    let rel = validate_rel_path(raw)?;
    let first = rel.split('/').next().unwrap_or("");
    if first == ".orditex" || first == ".git" {
        return Err(SavedError::InvalidPath(format!("不能收藏内部目录里的文件: {rel}")));
    }
    Ok(rel)
}

/// 搜索条件：现有 [`SearchQuery`] 的可持久化镜像，带 serde 默认值以便向前兼容。
///
/// 字段与 [`SearchQuery`] 一一对应；`scope` 的磁盘形状沿用 [`Scope`]：
/// `"Project"` 或 `{"File":"相对/路径.md"}`。没有正则字段：现有 matcher 只做字面子串。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuery {
    /// 查询串（字面子串；保留首尾空格，不 trim）。
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_word: bool,
    #[serde(default = "default_scope")]
    pub scope: Scope,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_scope() -> Scope {
    Scope::Project
}
fn default_limit() -> usize {
    DEFAULT_LIMIT
}

impl Default for SavedQuery {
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

impl SavedQuery {
    /// 全库字面量搜索，其余取默认（不区分大小写、非全词、上限 [`DEFAULT_LIMIT`]）。
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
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
    /// 从搜索面板的 [`SearchQuery`] 拷贝一份条件。
    pub fn from_search_query(q: &SearchQuery) -> Self {
        Self {
            text: q.text.clone(),
            case_sensitive: q.case_sensitive,
            whole_word: q.whole_word,
            scope: q.scope.clone(),
            limit: q.limit,
        }
    }
    /// 转成可直接交给 [`crate::Index::search`] 的 [`SearchQuery`]。
    pub fn to_search_query(&self) -> SearchQuery {
        SearchQuery {
            text: self.text.clone(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            scope: self.scope.clone(),
            limit: self.limit,
        }
    }
}

impl From<&SearchQuery> for SavedQuery {
    fn from(q: &SearchQuery) -> Self {
        Self::from_search_query(q)
    }
}

impl From<&SavedQuery> for SearchQuery {
    fn from(q: &SavedQuery) -> Self {
        q.to_search_query()
    }
}

/// 校验并规范化保存的搜索条件。空查询/纯空白、超长、控制字符、`limit` 过大、范围路径非法 → 错误。
pub fn validate_query(raw: &SavedQuery) -> Result<SavedQuery, SavedError> {
    let text = raw.text.clone();
    if text.trim().is_empty() {
        return Err(SavedError::InvalidQuery("搜索内容为空".into()));
    }
    if text.chars().count() > MAX_QUERY_CHARS {
        return Err(SavedError::InvalidQuery(format!("搜索内容最长 {MAX_QUERY_CHARS} 个字符")));
    }
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err(SavedError::InvalidQuery("搜索内容不能包含换行等控制字符".into()));
    }
    if raw.limit > MAX_QUERY_LIMIT {
        return Err(SavedError::InvalidQuery(format!("结果上限不能超过 {MAX_QUERY_LIMIT}")));
    }
    let scope = match &raw.scope {
        Scope::Project => Scope::Project,
        Scope::File(p) => match validate_rel_path(p) {
            Ok(n) => Scope::File(n),
            Err(e) => return Err(SavedError::InvalidQuery(format!("搜索范围路径不合法：{}", e.zh()))),
        },
    };
    Ok(SavedQuery {
        text,
        case_sensitive: raw.case_sensitive,
        whole_word: raw.whole_word,
        scope,
        limit: raw.limit,
    })
}

// ============================================================ 数据模型

/// 一条保存的搜索。`id` 在文件里、跨删除稳定；`name` 可改；`query` 是条件快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearch {
    /// 稳定 ID，形如 `ss-0001`；由库分配，调用方只读。
    #[serde(default)]
    pub id: String,
    /// 用户命名（已 trim）。
    #[serde(default)]
    pub name: String,
    /// 查询条件（已校验/规范化）。
    pub query: SavedQuery,
    /// 创建时间（Unix 毫秒）。
    #[serde(default)]
    pub created_at_ms: u64,
    /// 最近一次改名/改条件的时间（Unix 毫秒）；未改过时等于创建时间。
    #[serde(default)]
    pub updated_at_ms: u64,
}

/// 一篇收藏的文档。`path` 是工程内相对路径（`/` 分隔、已规范化）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteDoc {
    /// 稳定 ID，形如 `fav-0001`。
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub path: String,
    /// 可选显示名/别名；空或纯空白保存为 `None`（不写进 JSON）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// 添加时间（Unix 毫秒）。
    #[serde(default)]
    pub added_at_ms: u64,
}

impl FavoriteDoc {
    /// 侧栏显示名：别名优先，否则文件名去扩展名（[`title_of`]）。
    pub fn display_name(&self) -> String {
        match &self.alias {
            Some(a) if !a.trim().is_empty() => a.clone(),
            _ => title_of(&normalize_rel(&self.path)),
        }
    }
}

/// 列表排序方式。两种排序都以 `id` 作最终平局键，保证顺序确定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SavedSort {
    /// 按加入/创建时间升序（最早的在最前），同毫秒按 ID。
    #[default]
    Created,
    /// 搜索按名称（trim + 小写）；收藏按显示名（别名优先，否则文件名）。同键按 ID。
    Name,
}

/// 读文件时遇到的问题（不抛错：坏文件回退为空集合并带警告）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedWarning {
    /// 文件存在但读不出来（权限 / 是目录 / IO）。
    Unreadable(String),
    /// 不是合法的 JSON / 不是 UTF-8 / 顶层不是对象 / 缺字段。
    BadJson(String),
    /// `version` 不是本版认识的（本版只认 [`SAVED_VERSION`]）。
    UnsupportedVersion(u64),
    /// 第 `index` 条（0 起）解析或校验失败，已丢弃。
    InvalidEntry { index: usize, reason: String },
    /// 第 `index` 条的 ID 与前面重复，已丢弃。
    DuplicateId { index: usize, id: String },
    /// 第 `index` 条与前面同名，已丢弃。
    DuplicateName { index: usize, name: String },
    /// 第 `index` 条与前面条件完全相同，已丢弃。
    DuplicateQuery { index: usize, existing_id: String },
    /// 第 `index` 条的收藏路径与前面重复，已丢弃。
    DuplicatePath { index: usize, path: String },
    /// 第 `index` 条的别名不合法，已忽略别名（条目保留）。
    InvalidAlias { index: usize, id: String, reason: String },
}

impl SavedWarning {
    pub fn describe(&self, zh: bool) -> String {
        match self {
            SavedWarning::Unreadable(d) => {
                if zh {
                    format!("文件读不出来（{d}），先按空列表处理")
                } else {
                    format!("File could not be read ({d}); starting with an empty list.")
                }
            }
            SavedWarning::BadJson(d) => {
                if zh {
                    format!("文件内容不是合法格式（{d}），先按空列表处理")
                } else {
                    format!("File is not valid saved-search data ({d}); starting with an empty list.")
                }
            }
            SavedWarning::UnsupportedVersion(v) => {
                if zh {
                    format!("文件版本 {v} 不认识（本版只认版本 {SAVED_VERSION}），先按空列表处理")
                } else {
                    format!("Unsupported file version {v} (this build reads version {SAVED_VERSION}); starting with an empty list.")
                }
            }
            SavedWarning::InvalidEntry { index, reason } => {
                if zh {
                    format!("第 {} 条不合法（{reason}），已忽略", index + 1)
                } else {
                    format!("Entry {} is invalid ({reason}) and was ignored.", index + 1)
                }
            }
            SavedWarning::DuplicateId { index, id } => {
                if zh {
                    format!("第 {} 条的 ID「{id}」与前面重复，已忽略", index + 1)
                } else {
                    format!("Entry {} repeats id \"{id}\" and was ignored.", index + 1)
                }
            }
            SavedWarning::DuplicateName { index, name } => {
                if zh {
                    format!("第 {} 条与前面重名「{name}」，已忽略", index + 1)
                } else {
                    format!("Entry {} repeats the name \"{name}\" and was ignored.", index + 1)
                }
            }
            SavedWarning::DuplicateQuery { index, existing_id } => {
                if zh {
                    format!("第 {} 条与前面的保存搜索（{existing_id}）条件完全相同，已忽略", index + 1)
                } else {
                    format!("Entry {} repeats the criteria of {existing_id} and was ignored.", index + 1)
                }
            }
            SavedWarning::DuplicatePath { index, path } => {
                if zh {
                    format!("第 {} 条的收藏路径「{path}」与前面重复，已忽略", index + 1)
                } else {
                    format!("Entry {} repeats the favorite path \"{path}\" and was ignored.", index + 1)
                }
            }
            SavedWarning::InvalidAlias { index, id, reason } => {
                if zh {
                    format!("第 {} 条（{id}）的别名不合法（{reason}），已忽略别名", index + 1)
                } else {
                    format!("Entry {} ({id}) has an invalid alias ({reason}); the alias was ignored.", index + 1)
                }
            }
        }
    }
}

/// 把一串警告拼成人话（没有警告 → `None`）。
pub fn warnings_text(warnings: &[SavedWarning], zh: bool) -> Option<String> {
    if warnings.is_empty() {
        return None;
    }
    Some(warnings.iter().map(|w| w.describe(zh)).collect::<Vec<_>>().join("\n"))
}

/// [`SavedSearches::parse`] / [`SavedFavorites::parse`] 的返回值：值 + 警告 + 是否「坏了」。
///
/// `damaged = true` 表示磁盘上的文件无法被原样表示（坏 JSON / 版本不认识 / 有被丢弃或修正的条目）。
/// 加载本身不写盘；下一次经 [`SavedStore`] 保存时会把坏文件备份到 `*.json.bak` 再写新文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded<T> {
    pub value: T,
    pub warnings: Vec<SavedWarning>,
    pub damaged: bool,
}

impl<T: Default> Loaded<T> {
    fn clean() -> Self {
        Self { value: T::default(), warnings: Vec::new(), damaged: false }
    }
}

impl<T> Loaded<T> {
    pub fn warnings_text(&self, zh: bool) -> Option<String> {
        warnings_text(&self.warnings, zh)
    }
}

// ============================================================ 搜索集合（纯领域层）

/// 保存的搜索集合，也是 `.orditex/saved-searches.json` 的内存/磁盘形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearches {
    pub version: u32,
    /// 下一个分配的序号（只增不减；删除/清空不复用旧 ID）。
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub searches: Vec<SavedSearch>,
}

impl Default for SavedSearches {
    fn default() -> Self {
        Self::new()
    }
}

impl SavedSearches {
    pub fn new() -> Self {
        Self { version: SAVED_VERSION, next_id: 1, searches: Vec::new() }
    }

    fn alloc_id(&mut self) -> String {
        let n = self.next_id.max(1);
        self.next_id = n + 1;
        format!("{SEARCH_ID_PREFIX}{n:04}")
    }

    pub fn len(&self) -> usize {
        self.searches.len()
    }
    pub fn is_empty(&self) -> bool {
        self.searches.is_empty()
    }

    /// 按 ID 查找。
    pub fn get(&self, id: &str) -> Option<&SavedSearch> {
        self.searches.iter().find(|s| s.id == id)
    }

    /// 按名称查找（trim + 小写比较）。
    pub fn find_by_name(&self, name: &str) -> Option<&SavedSearch> {
        let key = name_key(name);
        self.searches.iter().find(|s| name_key(&s.name) == key)
    }

    /// 按条件查找（条件先规范化；不合法的条件查不到）。
    pub fn find_by_query(&self, query: &SavedQuery) -> Option<&SavedSearch> {
        let norm = validate_query(query).ok()?;
        self.searches.iter().find(|s| s.query == norm)
    }

    /// 稳定排序后的列表。
    pub fn list(&self, sort: SavedSort) -> Vec<&SavedSearch> {
        let mut v: Vec<&SavedSearch> = self.searches.iter().collect();
        match sort {
            SavedSort::Created => v.sort_by(|a, b| {
                a.created_at_ms.cmp(&b.created_at_ms).then_with(|| a.id.cmp(&b.id))
            }),
            SavedSort::Name => v.sort_by(|a, b| {
                name_key(&a.name).cmp(&name_key(&b.name)).then_with(|| a.id.cmp(&b.id))
            }),
        }
        v
    }

    /// 新建保存的搜索。名称或条件与已有条目冲突时返回错误且不改动集合。
    pub fn add(&mut self, name: &str, query: &SavedQuery, now_ms: u64) -> Result<SavedSearch, SavedError> {
        let name = validate_name(name)?;
        let query = validate_query(query)?;
        if self.searches.len() >= MAX_SAVED_SEARCHES {
            return Err(SavedError::TooMany { what: "保存的搜索", max: MAX_SAVED_SEARCHES });
        }
        if let Some(existing) = self.find_by_name(&name) {
            return Err(SavedError::DuplicateName { existing_id: existing.id.clone(), name });
        }
        if let Some(existing) = self.searches.iter().find(|s| s.query == query) {
            return Err(SavedError::DuplicateQuery {
                existing_id: existing.id.clone(),
                existing_name: existing.name.clone(),
            });
        }
        let id = self.alloc_id();
        let search = SavedSearch {
            id,
            name,
            query,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        self.searches.push(search.clone());
        Ok(search)
    }

    /// 按 ID 重命名。改成自己当前的名字是无操作；与别的条目重名 → 错误且不改动。
    pub fn rename(&mut self, id: &str, new_name: &str, now_ms: u64) -> Result<SavedSearch, SavedError> {
        let name = validate_name(new_name)?;
        let idx = self.searches.iter().position(|s| s.id == id).ok_or_else(|| SavedError::NotFound { id: id.to_string() })?;
        if let Some(other) = self.searches.iter().enumerate().find(|(i, s)| *i != idx && name_key(&s.name) == name_key(&name)) {
            return Err(SavedError::DuplicateName { existing_id: other.1.id.clone(), name });
        }
        if self.searches[idx].name != name {
            self.searches[idx].name = name;
            self.searches[idx].updated_at_ms = now_ms;
        }
        Ok(self.searches[idx].clone())
    }

    /// 按 ID 更新条件。与另一条保存搜索条件完全相同 → 错误且不改动；与自身当前条件相同 → 无操作。
    pub fn update_query(&mut self, id: &str, query: &SavedQuery, now_ms: u64) -> Result<SavedSearch, SavedError> {
        let query = validate_query(query)?;
        let idx = self.searches.iter().position(|s| s.id == id).ok_or_else(|| SavedError::NotFound { id: id.to_string() })?;
        if let Some(other) = self.searches.iter().find(|s| s.id != id && s.query == query) {
            return Err(SavedError::DuplicateQuery {
                existing_id: other.id.clone(),
                existing_name: other.name.clone(),
            });
        }
        if self.searches[idx].query != query {
            self.searches[idx].query = query;
            self.searches[idx].updated_at_ms = now_ms;
        }
        Ok(self.searches[idx].clone())
    }

    /// 按 ID 删除，返回被删条目。`next_id` 不回退，旧 ID 不复用。
    pub fn remove(&mut self, id: &str) -> Result<SavedSearch, SavedError> {
        let idx = self.searches.iter().position(|s| s.id == id).ok_or_else(|| SavedError::NotFound { id: id.to_string() })?;
        Ok(self.searches.remove(idx))
    }

    /// 清空全部保存的搜索（保留 `next_id`），返回清掉的条数。
    pub fn clear(&mut self) -> usize {
        let n = self.searches.len();
        self.searches.clear();
        n
    }

    /// 序列化成落盘文本（UTF-8、pretty JSON、结尾换行、版本号固定为 [`SAVED_VERSION`]）。
    pub fn to_json(&self) -> String {
        let mut copy = self.clone();
        copy.version = SAVED_VERSION;
        let mut s = serde_json::to_string_pretty(&copy).unwrap_or_else(|_| "{}".into());
        s.push('\n');
        s
    }

    /// 从磁盘字节解析（纯逻辑，不碰磁盘）。规则见模块文档。
    pub fn parse(bytes: &[u8]) -> Loaded<SavedSearches> {
        let mut out: Loaded<SavedSearches> = Loaded::clean();
        let obj = match parse_object(bytes) {
            Ok(o) => o,
            Err(w) => {
                out.warnings.push(w);
                out.damaged = true;
                return out;
            }
        };
        if !check_version(&obj, &mut out.warnings, &mut out.damaged) {
            return out;
        }
        let Some(arr) = obj.get("searches").and_then(|v| v.as_array()) else {
            out.warnings.push(SavedWarning::BadJson("searches 必须是数组".into()));
            out.damaged = true;
            return out;
        };
        let mut max_seq = 0u64;
        for (index, item) in arr.iter().enumerate() {
            let raw: SavedSearch = match serde_json::from_value(item.clone()) {
                Ok(s) => s,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidEntry { index, reason: e.to_string() });
                    out.damaged = true;
                    continue;
                }
            };
            let id = raw.id.trim().to_string();
            if id.is_empty() || id.chars().count() > 64 || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
                out.warnings.push(SavedWarning::InvalidEntry { index, reason: "id 为空、过长或含空白/控制字符".into() });
                out.damaged = true;
                continue;
            }
            if out.value.searches.iter().any(|s| s.id == id) {
                out.warnings.push(SavedWarning::DuplicateId { index, id });
                out.damaged = true;
                continue;
            }
            let name = match validate_name(&raw.name) {
                Ok(n) => n,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidEntry { index, reason: e.zh() });
                    out.damaged = true;
                    continue;
                }
            };
            let query = match validate_query(&raw.query) {
                Ok(q) => q,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidEntry { index, reason: e.zh() });
                    out.damaged = true;
                    continue;
                }
            };
            if let Some(existing) = out.value.searches.iter().find(|s| name_key(&s.name) == name_key(&name)) {
                out.warnings.push(SavedWarning::DuplicateName { index, name: name.clone() });
                out.damaged = true;
                let _ = existing.id;
                continue;
            }
            if let Some(existing) = out.value.searches.iter().find(|s| s.query == query) {
                out.warnings.push(SavedWarning::DuplicateQuery { index, existing_id: existing.id.clone() });
                out.damaged = true;
                continue;
            }
            if raw.name != name || raw.id != id {
                out.damaged = true; // 磁盘上的名字/ID 带多余空白，内存里已规范化
            }
            if let Some(seq) = id_seq(&id, SEARCH_ID_PREFIX) {
                max_seq = max_seq.max(seq);
            }
            let updated_at_ms = if raw.updated_at_ms == 0 { raw.created_at_ms } else { raw.updated_at_ms };
            out.value.searches.push(SavedSearch { id, name, query, created_at_ms: raw.created_at_ms, updated_at_ms });
        }
        let stored_next = obj.get("next_id").and_then(|v| v.as_u64()).unwrap_or(0);
        out.value.version = SAVED_VERSION;
        out.value.next_id = stored_next.max(max_seq + 1).max(1);
        out
    }
}

// ============================================================ 收藏集合（纯领域层）

/// 收藏集合，也是 `.orditex/favorites.json` 的内存/磁盘形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFavorites {
    pub version: u32,
    #[serde(default)]
    pub next_id: u64,
    #[serde(default)]
    pub favorites: Vec<FavoriteDoc>,
}

impl Default for SavedFavorites {
    fn default() -> Self {
        Self::new()
    }
}

impl SavedFavorites {
    pub fn new() -> Self {
        Self { version: SAVED_VERSION, next_id: 1, favorites: Vec::new() }
    }

    fn alloc_id(&mut self) -> String {
        let n = self.next_id.max(1);
        self.next_id = n + 1;
        format!("{FAVORITE_ID_PREFIX}{n:04}")
    }

    pub fn len(&self) -> usize {
        self.favorites.len()
    }
    pub fn is_empty(&self) -> bool {
        self.favorites.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&FavoriteDoc> {
        self.favorites.iter().find(|f| f.id == id)
    }

    /// 按路径查找（路径先按收藏规则规范化；不合法 → `None`）。
    pub fn find_by_path(&self, rel: &str) -> Option<&FavoriteDoc> {
        let rel = validate_favorite_path(rel).ok()?;
        self.favorites.iter().find(|f| f.path == rel)
    }

    /// 稳定排序后的列表。
    pub fn list(&self, sort: SavedSort) -> Vec<&FavoriteDoc> {
        let mut v: Vec<&FavoriteDoc> = self.favorites.iter().collect();
        match sort {
            SavedSort::Created => v.sort_by(|a, b| a.added_at_ms.cmp(&b.added_at_ms).then_with(|| a.id.cmp(&b.id))),
            SavedSort::Name => v.sort_by(|a, b| {
                name_key(&a.display_name()).cmp(&name_key(&b.display_name())).then_with(|| a.id.cmp(&b.id))
            }),
        }
        v
    }

    /// 收藏一个路径（纯逻辑，不查磁盘）。同一规范化路径已存在时**幂等**返回原条目与 `false`，
    /// 不改别名。新条目返回 `(条目, true)`。是否真实存在由 [`SavedStore::add_favorite`] 另行检查。
    pub fn add(&mut self, rel: &str, alias: Option<&str>, now_ms: u64) -> Result<(FavoriteDoc, bool), SavedError> {
        let rel = validate_favorite_path(rel)?;
        let alias = normalize_alias(alias)?;
        if let Some(existing) = self.favorites.iter().find(|f| f.path == rel) {
            return Ok((existing.clone(), false));
        }
        if self.favorites.len() >= MAX_FAVORITES {
            return Err(SavedError::TooMany { what: "收藏", max: MAX_FAVORITES });
        }
        let id = self.alloc_id();
        let doc = FavoriteDoc { id, path: rel, alias, added_at_ms: now_ms };
        self.favorites.push(doc.clone());
        Ok((doc, true))
    }

    /// 按 ID 删除。
    pub fn remove(&mut self, id: &str) -> Result<FavoriteDoc, SavedError> {
        let idx = self.favorites.iter().position(|f| f.id == id).ok_or_else(|| SavedError::NotFound { id: id.to_string() })?;
        Ok(self.favorites.remove(idx))
    }

    /// 设置/清除别名（`None` 或纯空白 = 清除）。`added_at` 不变。
    pub fn set_alias(&mut self, id: &str, alias: Option<&str>) -> Result<FavoriteDoc, SavedError> {
        let alias = normalize_alias(alias)?;
        let idx = self.favorites.iter().position(|f| f.id == id).ok_or_else(|| SavedError::NotFound { id: id.to_string() })?;
        self.favorites[idx].alias = alias;
        Ok(self.favorites[idx].clone())
    }

    /// 清空全部收藏（保留 `next_id`），返回清掉的条数。
    pub fn clear(&mut self) -> usize {
        let n = self.favorites.len();
        self.favorites.clear();
        n
    }

    /// 序列化成落盘文本（UTF-8、pretty JSON、结尾换行、版本号固定为 [`SAVED_VERSION`]）。
    pub fn to_json(&self) -> String {
        let mut copy = self.clone();
        copy.version = SAVED_VERSION;
        let mut s = serde_json::to_string_pretty(&copy).unwrap_or_else(|_| "{}".into());
        s.push('\n');
        s
    }

    /// 从磁盘字节解析（纯逻辑，不碰磁盘）。规则见模块文档。
    pub fn parse(bytes: &[u8]) -> Loaded<SavedFavorites> {
        let mut out: Loaded<SavedFavorites> = Loaded::clean();
        let obj = match parse_object(bytes) {
            Ok(o) => o,
            Err(w) => {
                out.warnings.push(w);
                out.damaged = true;
                return out;
            }
        };
        if !check_version(&obj, &mut out.warnings, &mut out.damaged) {
            return out;
        }
        let Some(arr) = obj.get("favorites").and_then(|v| v.as_array()) else {
            out.warnings.push(SavedWarning::BadJson("favorites 必须是数组".into()));
            out.damaged = true;
            return out;
        };
        let mut max_seq = 0u64;
        for (index, item) in arr.iter().enumerate() {
            let raw: FavoriteDoc = match serde_json::from_value(item.clone()) {
                Ok(f) => f,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidEntry { index, reason: e.to_string() });
                    out.damaged = true;
                    continue;
                }
            };
            let id = raw.id.trim().to_string();
            if id.is_empty() || id.chars().count() > 64 || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
                out.warnings.push(SavedWarning::InvalidEntry { index, reason: "id 为空、过长或含空白/控制字符".into() });
                out.damaged = true;
                continue;
            }
            if out.value.favorites.iter().any(|f| f.id == id) {
                out.warnings.push(SavedWarning::DuplicateId { index, id });
                out.damaged = true;
                continue;
            }
            let path = match validate_favorite_path(&raw.path) {
                Ok(p) => p,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidEntry { index, reason: e.zh() });
                    out.damaged = true;
                    continue;
                }
            };
            if let Some(existing) = out.value.favorites.iter().find(|f| f.path == path) {
                out.warnings.push(SavedWarning::DuplicatePath { index, path: existing.path.clone() });
                out.damaged = true;
                continue;
            }
            let alias = match normalize_alias(raw.alias.as_deref()) {
                Ok(a) => a,
                Err(e) => {
                    out.warnings.push(SavedWarning::InvalidAlias { index, id: id.clone(), reason: e.zh() });
                    out.damaged = true;
                    None
                }
            };
            if raw.id != id || raw.path != path || raw.alias != alias {
                out.damaged = true; // 磁盘上有可规范化的脏数据
            }
            if let Some(seq) = id_seq(&id, FAVORITE_ID_PREFIX) {
                max_seq = max_seq.max(seq);
            }
            out.value.favorites.push(FavoriteDoc { id, path, alias, added_at_ms: raw.added_at_ms });
        }
        let stored_next = obj.get("next_id").and_then(|v| v.as_u64()).unwrap_or(0);
        out.value.version = SAVED_VERSION;
        out.value.next_id = stored_next.max(max_seq + 1).max(1);
        out
    }
}

// ============================================================ 解析辅助

fn parse_object(bytes: &[u8]) -> Result<serde_json::Map<String, serde_json::Value>, SavedWarning> {
    let text = std::str::from_utf8(bytes).map_err(|_| SavedWarning::BadJson("不是合法的 UTF-8".into()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| SavedWarning::BadJson(e.to_string()))?;
    match value {
        serde_json::Value::Object(obj) => Ok(obj),
        _ => Err(SavedWarning::BadJson("顶层必须是 JSON 对象".into())),
    }
}

fn check_version(
    obj: &serde_json::Map<String, serde_json::Value>,
    warnings: &mut Vec<SavedWarning>,
    damaged: &mut bool,
) -> bool {
    match obj.get("version").and_then(|v| v.as_u64()) {
        Some(v) if v == SAVED_VERSION as u64 => true,
        Some(v) => {
            warnings.push(SavedWarning::UnsupportedVersion(v));
            *damaged = true;
            false
        }
        None => {
            warnings.push(SavedWarning::BadJson("缺少整数 version 字段".into()));
            *damaged = true;
            false
        }
    }
}

// ============================================================ 路径与文件指纹

/// `<工程>/.orditex` 目录。
pub fn saved_dir(root: &Path) -> PathBuf {
    orditex_store::project::orditex_dir(root)
}

/// `<工程>/.orditex/saved-searches.json`。
pub fn saved_searches_path(root: &Path) -> PathBuf {
    saved_dir(root).join(SAVED_SEARCHES_FILE)
}

/// `<工程>/.orditex/favorites.json`。
pub fn favorites_path(root: &Path) -> PathBuf {
    saved_dir(root).join(FAVORITES_FILE)
}

/// 坏文件被覆盖前留的备份：`<工程>/.orditex/saved-searches.json.bak`。
pub fn searches_backup_path(root: &Path) -> PathBuf {
    saved_dir(root).join(format!("{SAVED_SEARCHES_FILE}.bak"))
}

/// 坏文件被覆盖前留的备份：`<工程>/.orditex/favorites.json.bak`。
pub fn favorites_backup_path(root: &Path) -> PathBuf {
    saved_dir(root).join(format!("{FAVORITES_FILE}.bak"))
}

/// 文件内容指纹：是否存在 + 字节数 + FNV-1a 64 位哈希。用于发现别的进程改过文件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileStamp {
    pub exists: bool,
    pub len: u64,
    pub hash: u64,
}

impl FileStamp {
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self { exists: true, len: bytes.len() as u64, hash: orditex_store::fnv1a64(bytes) }
    }
    pub fn missing() -> Self {
        Self::default()
    }
    /// 路径存在但读不出来（权限/被目录占着）：与「缺失」区分，refresh 才能发现「变得读不出」与「恢复可读」。
    pub fn of_unreadable() -> Self {
        Self { exists: true, len: 0, hash: 0 }
    }
}

enum DiskRead {
    Missing,
    Bytes(Vec<u8>),
    Unreadable(String),
}

fn read_disk(path: &Path) -> DiskRead {
    match std::fs::read(path) {
        Ok(b) => DiskRead::Bytes(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DiskRead::Missing,
        Err(e) => DiskRead::Unreadable(e.to_string()),
    }
}

fn current_stamp(path: &Path) -> FileStamp {
    match std::fs::read(path) {
        Ok(b) => FileStamp::of_bytes(&b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => FileStamp::missing(),
        Err(_) => FileStamp::of_unreadable(),
    }
}

fn load_searches_from(root: &Path) -> (Loaded<SavedSearches>, FileStamp) {
    let path = saved_searches_path(root);
    match read_disk(&path) {
        DiskRead::Missing => (Loaded::clean(), FileStamp::missing()),
        DiskRead::Unreadable(detail) => {
            let mut l: Loaded<SavedSearches> = Loaded::clean();
            l.warnings.push(SavedWarning::Unreadable(detail));
            l.damaged = true;
            (l, FileStamp::of_unreadable())
        }
        DiskRead::Bytes(b) => {
            let stamp = FileStamp::of_bytes(&b);
            (SavedSearches::parse(&b), stamp)
        }
    }
}

fn load_favorites_from(root: &Path) -> (Loaded<SavedFavorites>, FileStamp) {
    let path = favorites_path(root);
    match read_disk(&path) {
        DiskRead::Missing => (Loaded::clean(), FileStamp::missing()),
        DiskRead::Unreadable(detail) => {
            let mut l: Loaded<SavedFavorites> = Loaded::clean();
            l.warnings.push(SavedWarning::Unreadable(detail));
            l.damaged = true;
            (l, FileStamp::of_unreadable())
        }
        DiskRead::Bytes(b) => {
            let stamp = FileStamp::of_bytes(&b);
            (SavedFavorites::parse(&b), stamp)
        }
    }
}

// ============================================================ 收藏解析（只读投影）

/// 收藏目标的当前状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FavoriteState {
    /// 工程内普通文件，存在且可打开。
    Ok,
    /// 原位置没有这个文件，也不是被归档了（被删除/改名/移走）。
    Dangling,
    /// 原位置不在了，但在 `.orditex/archive/` 里找到了它的归档副本（F-24）。
    Archived { archived_rel: String },
    /// 路径不合法、目标不是普通文件、或解析后跑出工程目录。
    Invalid { reason: String },
}

/// 一条收藏的解析结果（可直接序列化给 GUI / CLI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FavoriteResolved {
    pub id: String,
    /// 存储的工程内相对路径（`/` 分隔）。
    pub path: String,
    pub alias: Option<String>,
    /// 侧栏显示名：别名优先，否则文件名去扩展名。
    pub display_name: String,
    pub state: FavoriteState,
    /// 仅 `Ok` 时给出真实绝对路径；其余状态为 `None`。
    #[serde(skip)]
    pub abs_path: Option<PathBuf>,
}

impl FavoriteResolved {
    /// 是否可直接打开。
    pub fn is_ok(&self) -> bool {
        self.state == FavoriteState::Ok
    }
    /// 对应到 inspect 用的粗粒度状态。
    pub fn entry_state(&self) -> EntryState {
        match &self.state {
            FavoriteState::Ok => EntryState::Ok,
            FavoriteState::Dangling => EntryState::Dangling,
            FavoriteState::Archived { .. } => EntryState::Archived,
            FavoriteState::Invalid { .. } => EntryState::Invalid,
        }
    }
}

fn resolved_invalid(root: &Path, favorite: &FavoriteDoc, reason: String) -> FavoriteResolved {
    let _ = root;
    FavoriteResolved {
        id: favorite.id.clone(),
        path: favorite.path.clone(),
        alias: favorite.alias.clone(),
        display_name: favorite.display_name(),
        state: FavoriteState::Invalid { reason },
        abs_path: None,
    }
}

/// 在归档区里找 `rel` 的副本（优先查 `.orditex/archive-origins.json`，否则按保留的目录结构推导）。
/// 只有归档副本真实存在时才返回它在归档区里的相对路径（`.orditex/archive/...`）。
fn find_archived_copy(root: &Path, rel: &str) -> Option<String> {
    let origins = root.join(".orditex").join("archive-origins.json");
    if let Ok(bytes) = std::fs::read(&origins) {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(entries) = v.get("entries").and_then(|e| e.as_object()) {
                for (dest, entry) in entries {
                    let orig = entry.get("original_path").and_then(|p| p.as_str()).unwrap_or("");
                    if normalize_rel(orig) != rel {
                        continue;
                    }
                    let Ok(dest_norm) = validate_rel_path(dest) else { continue };
                    if !dest_norm.starts_with(".orditex/archive/") {
                        continue;
                    }
                    if root.join(dest_norm.replace('/', std::path::MAIN_SEPARATOR_STR)).is_file() {
                        return Some(dest_norm);
                    }
                }
            }
        }
    }
    let derived = format!(".orditex/archive/{rel}");
    if root.join(derived.replace('/', std::path::MAIN_SEPARATOR_STR)).is_file() {
        return Some(derived);
    }
    None
}

/// 解析一条收藏：是否仍是工程内真实可打开的文件；缺失时报告 `Dangling`，被归档时报告 `Archived`。
/// **只读**，不修改收藏列表。`root` 是工程根目录。
pub fn resolve_favorite(root: &Path, favorite: &FavoriteDoc) -> FavoriteResolved {
    let rel = match validate_favorite_path(&favorite.path) {
        Ok(r) => r,
        Err(e) => return resolved_invalid(root, favorite, e.zh()),
    };
    let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    match std::fs::metadata(&abs) {
        Ok(md) if md.is_file() => {
            let contained = match (std::fs::canonicalize(root), std::fs::canonicalize(&abs)) {
                (Ok(r), Ok(t)) => t.starts_with(&r),
                _ => false,
            };
            if contained {
                FavoriteResolved {
                    id: favorite.id.clone(),
                    path: favorite.path.clone(),
                    alias: favorite.alias.clone(),
                    display_name: favorite.display_name(),
                    state: FavoriteState::Ok,
                    abs_path: Some(abs),
                }
            } else {
                resolved_invalid(root, favorite, "目标解析后不在工程目录内（符号链接/联接指向外部）".into())
            }
        }
        Ok(_) => resolved_invalid(root, favorite, "目标存在但不是普通文件（是目录）".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(archived_rel) = find_archived_copy(root, &rel) {
                FavoriteResolved {
                    id: favorite.id.clone(),
                    path: favorite.path.clone(),
                    alias: favorite.alias.clone(),
                    display_name: favorite.display_name(),
                    state: FavoriteState::Archived { archived_rel },
                    abs_path: None,
                }
            } else {
                FavoriteResolved {
                    id: favorite.id.clone(),
                    path: favorite.path.clone(),
                    alias: favorite.alias.clone(),
                    display_name: favorite.display_name(),
                    state: FavoriteState::Dangling,
                    abs_path: None,
                }
            }
        }
        Err(e) => resolved_invalid(root, favorite, format!("无法访问目标：{e}")),
    }
}

// ============================================================ 校验/体检

/// 体检条目的粗粒度状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    Ok,
    Dangling,
    Archived,
    Invalid,
}

/// 体检条目的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// 保存的搜索限定在某个文件，而那个文件不在了/被归档了。
    SearchScope,
    /// 收藏的文档不在了/被归档了/路径失效。
    Favorite,
}

/// [`SavedStore::inspect`] 的一条问题：只报告，不自动删条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceIssue {
    pub kind: IssueKind,
    pub id: String,
    /// 搜索名或收藏显示名。
    pub label: String,
    pub state: EntryState,
    /// 涉及的工程内相对路径（搜索的单文件范围 / 收藏路径）。
    pub path: String,
    /// 已归档时：归档区里的相对路径。
    pub archived_as: Option<String>,
    /// 给人看的一句话原因。
    pub message: String,
}

// ============================================================ 落盘层

/// 返回给调用方的新增收藏结果：`created = false` 表示这条路径早已收藏（幂等返回原条目）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FavoriteAdd {
    pub favorite: FavoriteDoc,
    pub created: bool,
}

/// [`SavedStore::toggle_favorite`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToggleOutcome {
    /// 操作之后是否处于「已收藏」。
    pub favorited: bool,
    /// 相关收藏条目的 ID（取消收藏时是被删掉那一条的 ID）。
    pub id: Option<String>,
    /// 规范化后的收藏路径。
    pub path: String,
}

/// [`SavedStore::refresh`] 的结果：哪些集合因外部变更被重新加载。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RefreshReport {
    pub searches_reloaded: bool,
    pub favorites_reloaded: bool,
}

impl RefreshReport {
    pub fn any(&self) -> bool {
        self.searches_reloaded || self.favorites_reloaded
    }
}

/// 给 GUI / CLI 的一次性可序列化摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SavedSummary {
    /// 保存的搜索（创建顺序）。
    pub searches: Vec<SavedSearch>,
    /// 收藏及其解析状态（添加顺序）。
    pub favorites: Vec<FavoriteResolved>,
    /// 需要人看一眼的问题（悬空/归档/失效），不自动删除。
    pub issues: Vec<WorkspaceIssue>,
    /// 加载时警告的人话版本。
    pub warnings: Vec<String>,
    /// 是否有文件处于「坏了、下次保存会先备份再重建」的状态。
    pub damaged: bool,
}

/// `.orditex/saved-searches.json` + `.orditex/favorites.json` 的读写入口。
///
/// 约定：
/// - [`SavedStore::load`] 永不失败也不写盘：坏文件 → 空集合 + `warnings()` + `is_damaged()`；
/// - 每个修改方法都是「先对齐磁盘外部变更 → 校验/修改 → 备份坏文件（如有）→ 原子写」，
///   写失败时内存回滚到改动前并返回 [`SavedError::Io`]；
/// - 所有修改都即时落盘；没有延迟保存。
#[derive(Debug, Clone)]
pub struct SavedStore {
    root: PathBuf,
    searches: SavedSearches,
    favorites: SavedFavorites,
    search_warnings: Vec<SavedWarning>,
    favorite_warnings: Vec<SavedWarning>,
    searches_damaged: bool,
    favorites_damaged: bool,
    search_stamp: FileStamp,
    favorite_stamp: FileStamp,
}

impl SavedStore {
    /// 读取工程 `.orditex/` 下的两个文件（缺失 = 空；坏了 = 回退 + 警告）。不创建任何目录或文件。
    pub fn load(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        let (sl, ss) = load_searches_from(&root);
        let (fl, fs) = load_favorites_from(&root);
        Self {
            root,
            searches: sl.value,
            favorites: fl.value,
            search_warnings: sl.warnings,
            favorite_warnings: fl.warnings,
            searches_damaged: sl.damaged,
            favorites_damaged: fl.damaged,
            search_stamp: ss,
            favorite_stamp: fs,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 强制重新读取两个文件（丢弃内存状态；外部直接编辑文件后用）。
    pub fn reload(&mut self) {
        let (sl, ss) = load_searches_from(&self.root);
        let (fl, fs) = load_favorites_from(&self.root);
        self.apply_searches(sl, ss);
        self.apply_favorites(fl, fs);
    }

    /// 只有磁盘内容指纹与上次读取/写入时不同才重新加载。
    pub fn refresh(&mut self) -> RefreshReport {
        let mut report = RefreshReport::default();
        if current_stamp(&saved_searches_path(&self.root)) != self.search_stamp {
            let (l, s) = load_searches_from(&self.root);
            self.apply_searches(l, s);
            report.searches_reloaded = true;
        }
        if current_stamp(&favorites_path(&self.root)) != self.favorite_stamp {
            let (l, s) = load_favorites_from(&self.root);
            self.apply_favorites(l, s);
            report.favorites_reloaded = true;
        }
        report
    }

    fn apply_searches(&mut self, loaded: Loaded<SavedSearches>, stamp: FileStamp) {
        self.searches = loaded.value;
        self.search_warnings = loaded.warnings;
        self.searches_damaged = loaded.damaged;
        self.search_stamp = stamp;
    }

    fn apply_favorites(&mut self, loaded: Loaded<SavedFavorites>, stamp: FileStamp) {
        self.favorites = loaded.value;
        self.favorite_warnings = loaded.warnings;
        self.favorites_damaged = loaded.damaged;
        self.favorite_stamp = stamp;
    }

    /// 只对齐搜索文件的磁盘变更（每个搜索写方法开头调用）。
    fn sync_searches(&mut self) {
        if current_stamp(&saved_searches_path(&self.root)) != self.search_stamp {
            let (l, s) = load_searches_from(&self.root);
            self.apply_searches(l, s);
        }
    }

    /// 只对齐收藏文件的磁盘变更。
    fn sync_favorites(&mut self) {
        if current_stamp(&favorites_path(&self.root)) != self.favorite_stamp {
            let (l, s) = load_favorites_from(&self.root);
            self.apply_favorites(l, s);
        }
    }

    // ------------------------------------------------------------ 状态读取

    pub fn searches(&self) -> &SavedSearches {
        &self.searches
    }
    pub fn favorites(&self) -> &SavedFavorites {
        &self.favorites
    }
    pub fn warnings(&self) -> Vec<SavedWarning> {
        self.search_warnings.iter().chain(self.favorite_warnings.iter()).cloned().collect()
    }
    pub fn search_warnings(&self) -> &[SavedWarning] {
        &self.search_warnings
    }
    pub fn favorite_warnings(&self) -> &[SavedWarning] {
        &self.favorite_warnings
    }
    /// 全部警告拼成一段人话（没有 → `None`）。
    pub fn warnings_text(&self, zh: bool) -> Option<String> {
        warnings_text(&self.warnings(), zh)
    }
    /// 是否有文件处于「坏了、下次保存会先备份再重建」的状态。
    pub fn is_damaged(&self) -> bool {
        self.searches_damaged || self.favorites_damaged
    }
    pub fn searches_damaged(&self) -> bool {
        self.searches_damaged
    }
    pub fn favorites_damaged(&self) -> bool {
        self.favorites_damaged
    }

    // ------------------------------------------------------------ 写盘辅助

    /// 把 `json` 原子写到 `path`；若此前加载到的是坏文件，先把磁盘上的旧内容原样备份到 `backup`。
    fn write_collection(&self, path: &Path, backup: &Path, json: &str, damaged: bool) -> Result<(), SavedError> {
        if damaged {
            if let DiskRead::Bytes(old) = read_disk(path) {
                write_atomic(backup, &old).map_err(|e| io_err(backup, e))?;
            }
        }
        write_atomic(path, json.as_bytes()).map_err(|e| io_err(path, e))
    }

    fn persist_searches(&mut self, previous: SavedSearches) -> Result<(), SavedError> {
        let path = saved_searches_path(&self.root);
        let backup = searches_backup_path(&self.root);
        let json = self.searches.to_json();
        match self.write_collection(&path, &backup, &json, self.searches_damaged) {
            Ok(()) => {
                self.search_stamp = FileStamp::of_bytes(json.as_bytes());
                self.searches_damaged = false;
                self.search_warnings.clear();
                Ok(())
            }
            Err(e) => {
                self.searches = previous;
                Err(e)
            }
        }
    }

    fn persist_favorites(&mut self, previous: SavedFavorites) -> Result<(), SavedError> {
        let path = favorites_path(&self.root);
        let backup = favorites_backup_path(&self.root);
        let json = self.favorites.to_json();
        match self.write_collection(&path, &backup, &json, self.favorites_damaged) {
            Ok(()) => {
                self.favorite_stamp = FileStamp::of_bytes(json.as_bytes());
                self.favorites_damaged = false;
                self.favorite_warnings.clear();
                Ok(())
            }
            Err(e) => {
                self.favorites = previous;
                Err(e)
            }
        }
    }

    // ------------------------------------------------------------ 保存的搜索：增删改查

    /// 新建保存的搜索（时间取当前时钟）。重名/重复条件/非法输入 → 错误，不落盘。
    pub fn add_search(&mut self, name: &str, query: &SavedQuery) -> Result<SavedSearch, SavedError> {
        self.add_search_at(name, query, now_ms())
    }

    /// 同 [`Self::add_search`]，但创建时间由调用方给出（测试 / 导入用）。
    pub fn add_search_at(&mut self, name: &str, query: &SavedQuery, now_ms: u64) -> Result<SavedSearch, SavedError> {
        self.sync_searches();
        let previous = self.searches.clone();
        let added = self.searches.add(name, query, now_ms)?;
        self.persist_searches(previous)?;
        Ok(added)
    }

    /// 按 ID 重命名。
    pub fn rename_search(&mut self, id: &str, new_name: &str) -> Result<SavedSearch, SavedError> {
        self.sync_searches();
        let previous = self.searches.clone();
        let updated = self.searches.rename(id, new_name, now_ms())?;
        if previous == self.searches {
            return Ok(updated);
        }
        self.persist_searches(previous)?;
        Ok(updated)
    }

    /// 按 ID 更新搜索条件。
    pub fn update_search_query(&mut self, id: &str, query: &SavedQuery) -> Result<SavedSearch, SavedError> {
        self.sync_searches();
        let previous = self.searches.clone();
        let updated = self.searches.update_query(id, query, now_ms())?;
        if previous == self.searches {
            return Ok(updated);
        }
        self.persist_searches(previous)?;
        Ok(updated)
    }

    /// 按 ID 删除保存的搜索，返回被删条目。
    pub fn remove_search(&mut self, id: &str) -> Result<SavedSearch, SavedError> {
        self.sync_searches();
        let previous = self.searches.clone();
        let removed = self.searches.remove(id)?;
        self.persist_searches(previous)?;
        Ok(removed)
    }

    /// 清空全部保存的搜索（落盘为空数组；`next_id` 保留，不复用旧 ID），返回清掉的条数。
    pub fn clear_searches(&mut self) -> Result<usize, SavedError> {
        self.sync_searches();
        let previous = self.searches.clone();
        let n = self.searches.clear();
        self.persist_searches(previous)?;
        Ok(n)
    }

    pub fn get_search(&self, id: &str) -> Option<&SavedSearch> {
        self.searches.get(id)
    }
    pub fn find_search_by_name(&self, name: &str) -> Option<&SavedSearch> {
        self.searches.find_by_name(name)
    }
    pub fn find_search_by_query(&self, query: &SavedQuery) -> Option<&SavedSearch> {
        self.searches.find_by_query(query)
    }
    /// 稳定排序后的搜索列表。
    pub fn list_searches(&self, sort: SavedSort) -> Vec<&SavedSearch> {
        self.searches.list(sort)
    }
    /// 某条保存搜索对应的可执行 [`SearchQuery`]（直接交给 `Index::search`）。
    pub fn search_query(&self, id: &str) -> Option<SearchQuery> {
        self.searches.get(id).map(|s| s.query.to_search_query())
    }

    // ------------------------------------------------------------ 收藏：增删改查

    /// 目标在磁盘上的规范路径；要求存在、是普通文件、解析后仍在工程目录内。
    fn check_favorite_target(&self, rel: &str) -> Result<PathBuf, SavedError> {
        let abs = self.root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let md = match std::fs::metadata(&abs) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(SavedError::TargetMissing { rel: rel.to_string() })
            }
            Err(e) => return Err(io_err(&abs, e)),
        };
        if !md.is_file() {
            return Err(SavedError::TargetNotFile { rel: rel.to_string() });
        }
        let root_canon = std::fs::canonicalize(&self.root).map_err(|e| io_err(&self.root, e))?;
        let target_canon = std::fs::canonicalize(&abs).map_err(|e| io_err(&abs, e))?;
        if !target_canon.starts_with(&root_canon) {
            return Err(SavedError::TargetOutside { rel: rel.to_string() });
        }
        Ok(target_canon)
    }

    /// 找已收藏的条目：先按规范化路径精确匹配，再按规范绝对路径匹配
    /// （覆盖 `./a.md`、`a\\b.md`、符号链接，以及 Windows 上大小写不同的同一文件）。
    fn find_existing_favorite(&self, rel_norm: &str) -> Option<FavoriteDoc> {
        if let Some(f) = self.favorites.find_by_path(rel_norm) {
            return Some(f.clone());
        }
        let abs = self.root.join(rel_norm.replace('/', std::path::MAIN_SEPARATOR_STR));
        let target_canon = std::fs::canonicalize(abs).ok()?;
        self.favorites.favorites.iter().find_map(|f| {
            let rel2 = validate_favorite_path(&f.path).ok()?;
            let abs2 = self.root.join(rel2.replace('/', std::path::MAIN_SEPARATOR_STR));
            (std::fs::canonicalize(abs2).ok()? == target_canon).then(|| f.clone())
        })
    }

    /// 收藏一篇文档（时间取当前时钟）。目标必须已存在于工程内。
    /// 已收藏（同一文件，路径写法/大小写不同也算）→ 幂等返回原条目且 `created = false`。
    pub fn add_favorite(&mut self, rel: &str, alias: Option<&str>) -> Result<FavoriteAdd, SavedError> {
        self.add_favorite_at(rel, alias, now_ms())
    }

    /// 同 [`Self::add_favorite`]，添加时间由调用方给出。
    pub fn add_favorite_at(&mut self, rel: &str, alias: Option<&str>, now_ms: u64) -> Result<FavoriteAdd, SavedError> {
        self.sync_favorites();
        let rel_norm = validate_favorite_path(rel)?;
        let alias_norm = normalize_alias(alias)?;
        let _target_canon = self.check_favorite_target(&rel_norm)?;
        if let Some(existing) = self.find_existing_favorite(&rel_norm) {
            return Ok(FavoriteAdd { favorite: existing, created: false });
        }
        let previous = self.favorites.clone();
        let (favorite, _) = self.favorites.add(&rel_norm, alias_norm.as_deref(), now_ms)?;
        self.persist_favorites(previous)?;
        Ok(FavoriteAdd { favorite, created: true })
    }

    /// 按收藏 ID 取消收藏，返回被删条目。文档本身不动。
    pub fn remove_favorite(&mut self, id: &str) -> Result<FavoriteDoc, SavedError> {
        self.sync_favorites();
        let previous = self.favorites.clone();
        let removed = self.favorites.remove(id)?;
        self.persist_favorites(previous)?;
        Ok(removed)
    }

    /// 按路径取消收藏（路径按收藏规则规范化；文件此刻不存在也可以取消）。未收藏 → `Ok(None)` 且不写盘。
    pub fn remove_favorite_by_path(&mut self, rel: &str) -> Result<Option<FavoriteDoc>, SavedError> {
        self.sync_favorites();
        let rel_norm = validate_favorite_path(rel)?;
        let Some(existing) = self.favorites.find_by_path(&rel_norm).cloned() else {
            return Ok(None);
        };
        let previous = self.favorites.clone();
        let removed = self.favorites.remove(&existing.id)?;
        self.persist_favorites(previous)?;
        Ok(Some(removed))
    }

    /// 文档在工程内移动/重命名后重映射收藏路径（保留原 id/别名/时间，不要求新路径此刻已落盘）。未收藏返回 Ok(false)。
    pub fn remap_favorite_path(&mut self, old_rel: &str, new_rel: &str) -> Result<bool, SavedError> {
        self.sync_favorites();
        let old_norm = validate_favorite_path(old_rel)?;
        let new_norm = validate_favorite_path(new_rel)?;
        let Some(idx) = self.favorites.favorites.iter().position(|f| f.path == old_norm) else { return Ok(false); };
        if old_norm == new_norm { return Ok(true); }
        let previous = self.favorites.clone();
        if self.favorites.favorites.iter().any(|f| f.path == new_norm) {
            self.favorites.favorites.remove(idx);
        } else {
            self.favorites.favorites[idx].path = new_norm;
        }
        self.persist_favorites(previous)?;
        Ok(true)
    }

    /// 切换收藏状态：已收藏（含悬空收藏，按规范路径命中）→ 取消并返回 `favorited = false`；
    /// 未收藏 → 要求目标存在后添加并返回 `favorited = true`。别名只在新增时生效。
    pub fn toggle_favorite(&mut self, rel: &str, alias: Option<&str>) -> Result<ToggleOutcome, SavedError> {
        self.toggle_favorite_at(rel, alias, now_ms())
    }

    /// 同 [`Self::toggle_favorite`]，新增时的时间由调用方给出。
    pub fn toggle_favorite_at(&mut self, rel: &str, alias: Option<&str>, now_ms: u64) -> Result<ToggleOutcome, SavedError> {
        self.sync_favorites();
        let rel_norm = validate_favorite_path(rel)?;
        let alias_norm = normalize_alias(alias)?;
        if let Some(existing) = self.find_existing_favorite(&rel_norm) {
            let previous = self.favorites.clone();
            self.favorites.remove(&existing.id)?;
            self.persist_favorites(previous)?;
            return Ok(ToggleOutcome { favorited: false, id: Some(existing.id), path: rel_norm });
        }
        let _target_canon = self.check_favorite_target(&rel_norm)?;
        let previous = self.favorites.clone();
        let (favorite, _) = self.favorites.add(&rel_norm, alias_norm.as_deref(), now_ms)?;
        self.persist_favorites(previous)?;
        Ok(ToggleOutcome { favorited: true, id: Some(favorite.id), path: rel_norm })
    }

    /// 设置/清除收藏别名（`None` 或纯空白 = 清除）；`added_at` 不变。清空收藏的显示名用。
    pub fn set_favorite_alias(&mut self, id: &str, alias: Option<&str>) -> Result<FavoriteDoc, SavedError> {
        self.sync_favorites();
        let previous = self.favorites.clone();
        let updated = self.favorites.set_alias(id, alias)?;
        if previous == self.favorites {
            return Ok(updated);
        }
        self.persist_favorites(previous)?;
        Ok(updated)
    }

    /// 清空全部收藏（落盘为空数组；`next_id` 保留），返回清掉的条数。文档本身不动。
    pub fn clear_favorites(&mut self) -> Result<usize, SavedError> {
        self.sync_favorites();
        let previous = self.favorites.clone();
        let n = self.favorites.clear();
        self.persist_favorites(previous)?;
        Ok(n)
    }

    pub fn get_favorite(&self, id: &str) -> Option<&FavoriteDoc> {
        self.favorites.get(id)
    }
    /// 按路径（规范化后）精确查找收藏条目（悬空条目也能查到）。
    pub fn find_favorite_by_path(&self, rel: &str) -> Option<&FavoriteDoc> {
        self.favorites.find_by_path(rel)
    }
    /// 稳定排序后的收藏列表。
    pub fn list_favorites(&self, sort: SavedSort) -> Vec<&FavoriteDoc> {
        self.favorites.list(sort)
    }

    /// 解析一条收藏（按 ID）：`None` 表示没有这个 ID。
    pub fn resolve_favorite(&self, id: &str) -> Option<FavoriteResolved> {
        self.favorites.get(id).map(|f| resolve_favorite(&self.root, f))
    }

    /// 解析全部收藏（添加顺序）。
    pub fn resolve_favorites(&self) -> Vec<FavoriteResolved> {
        let mut out: Vec<FavoriteResolved> =
            self.favorites.list(SavedSort::Created).into_iter().map(|f| resolve_favorite(&self.root, f)).collect();
        out.shrink_to_fit();
        out
    }

    /// 当前哪些搜索范围/收藏指向了缺失或已归档的文件；只报告，不删也不改条目。
    pub fn inspect(&self) -> Vec<WorkspaceIssue> {
        let mut issues = Vec::new();
        for s in &self.searches.searches {
            if let Scope::File(p) = &s.query.scope {
                let abs = self.root.join(p.replace('/', std::path::MAIN_SEPARATOR_STR));
                let (state, archived_as, message) = match std::fs::metadata(&abs) {
                    Ok(md) if md.is_file() => continue,
                    Ok(_) => (
                        EntryState::Invalid,
                        None,
                        format!("搜索范围指向的不是普通文件：{p}"),
                    ),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => match find_archived_copy(&self.root, p) {
                        Some(dest) => {
                            let msg = format!("搜索限定的文档已归档到 {dest}，归档区不参与搜索");
                            issues.push(WorkspaceIssue {
                                kind: IssueKind::SearchScope,
                                id: s.id.clone(),
                                label: s.name.clone(),
                                state: EntryState::Archived,
                                path: p.clone(),
                                archived_as: Some(dest),
                                message: msg,
                            });
                            continue;
                        }
                        None => (EntryState::Dangling, None, format!("搜索限定的文档不在工程里了：{p}")),
                    },
                    Err(e) => (EntryState::Invalid, None, format!("无法访问搜索范围 {p}：{e}")),
                };
                issues.push(WorkspaceIssue {
                    kind: IssueKind::SearchScope,
                    id: s.id.clone(),
                    label: s.name.clone(),
                    state,
                    path: p.clone(),
                    archived_as,
                    message,
                });
            }
        }
        for f in &self.favorites.favorites {
            let r = resolve_favorite(&self.root, f);
            match r.state {
                FavoriteState::Ok => {}
                FavoriteState::Dangling => issues.push(WorkspaceIssue {
                    kind: IssueKind::Favorite,
                    id: f.id.clone(),
                    label: r.display_name.clone(),
                    state: EntryState::Dangling,
                    path: f.path.clone(),
                    archived_as: None,
                    message: format!("收藏的文档不在工程里了：{}", f.path),
                }),
                FavoriteState::Archived { archived_rel } => issues.push(WorkspaceIssue {
                    kind: IssueKind::Favorite,
                    id: f.id.clone(),
                    label: r.display_name.clone(),
                    state: EntryState::Archived,
                    path: f.path.clone(),
                    archived_as: Some(archived_rel.clone()),
                    message: format!("收藏的文档已归档到 {archived_rel}，可以从归档区还原"),
                }),
                FavoriteState::Invalid { ref reason } => issues.push(WorkspaceIssue {
                    kind: IssueKind::Favorite,
                    id: f.id.clone(),
                    label: r.display_name.clone(),
                    state: EntryState::Invalid,
                    path: f.path.clone(),
                    archived_as: None,
                    message: format!("收藏条目失效：{reason}"),
                }),
            }
        }
        issues
    }

    /// 一次性可序列化摘要：搜索 + 收藏解析态 + 问题 + 警告。
    pub fn summary(&self) -> SavedSummary {
        SavedSummary {
            searches: self.searches.list(SavedSort::Created).into_iter().cloned().collect(),
            favorites: self.resolve_favorites(),
            issues: self.inspect(),
            warnings: self.warnings().iter().map(|w| w.describe(true)).collect(),
            damaged: self.is_damaged(),
        }
    }

    /// [`Self::summary`] 的 pretty JSON（结尾换行），方便 CLI `--json` 直接打印或 GUI 透传。
    pub fn summary_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(&self.summary()).unwrap_or_else(|_| "{}".into());
        s.push('\n');
        s
    }
}

// ============================================================ 测试

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../work/index-test")
            .join(format!("f30-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, text).unwrap();
    }

    fn q(text: &str) -> SavedQuery {
        SavedQuery::new(text)
    }

    fn write_raw(root: &Path, name: &str, bytes: &[u8]) {
        fs::create_dir_all(saved_dir(root)).unwrap();
        fs::write(saved_dir(root).join(name), bytes).unwrap();
    }

    fn search_ids(s: &SavedSearches) -> Vec<String> {
        s.searches.iter().map(|x| x.id.clone()).collect()
    }

    // ------------------------------------------------------------ 纯领域层：搜索

    #[test]
    fn empty_collections_have_stable_defaults() {
        let s = SavedSearches::new();
        assert_eq!(s.version, SAVED_VERSION);
        assert_eq!(s.next_id, 1);
        assert!(s.is_empty());
        assert_eq!(s.list(SavedSort::Created).len(), 0);
        let f = SavedFavorites::new();
        assert!(f.is_empty());
        assert_eq!(f.version, SAVED_VERSION);
        // 默认查询：全库、不区分大小写、非全词、默认上限。
        let d = SavedQuery::default();
        assert_eq!(d.scope, Scope::Project);
        assert_eq!(d.limit, DEFAULT_LIMIT);
        assert!(!d.case_sensitive && !d.whole_word);
        assert_eq!(SavedSearches::default(), s);
        assert_eq!(SavedFavorites::default(), f);
    }

    #[test]
    fn saved_query_maps_one_to_one_to_search_query() {
        let sq = SearchQuery::in_file("旧桥", "第一卷\\第一章.md")
            .with_case_sensitive(true)
            .with_whole_word(true)
            .with_limit(42);
        let saved = SavedQuery::from_search_query(&sq);
        assert_eq!(saved.scope, Scope::File("第一卷\\第一章.md".into()), "From 只拷贝，不规范化");
        let back: SearchQuery = (&saved).into();
        assert_eq!(back, sq);
        assert_eq!(saved.to_search_query().text, "旧桥");
        // 经校验后才规范化范围路径
        let norm = validate_query(&saved).unwrap();
        assert_eq!(norm.scope, Scope::File("第一卷/第一章.md".into()));
        assert_eq!(norm.limit, 42);
        assert!(norm.case_sensitive && norm.whole_word);
        // builder 风格
        let b = SavedQuery::new("迷雾").with_case_sensitive(true).with_whole_word(true).with_limit(0).with_scope(Scope::Project);
        assert_eq!(b.case_sensitive, true);
        assert_eq!(b.limit, 0);
        assert_eq!(SavedQuery::default().to_search_query(), SearchQuery::default());
    }

    #[test]
    fn add_assigns_stable_ids_and_lists_are_deterministic() {
        let mut s = SavedSearches::new();
        let a = s.add("Beta", &q("乙"), 100).unwrap();
        let b = s.add("alpha", &q("甲").with_case_sensitive(true), 300).unwrap();
        let c = s.add("伽马", &q("丙").with_scope(Scope::File("a/b.md".into())), 200).unwrap();
        assert_eq!((a.id.as_str(), b.id.as_str(), c.id.as_str()), ("ss-0001", "ss-0002", "ss-0003"));
        assert_eq!(a.created_at_ms, 100);
        assert_eq!(a.updated_at_ms, 100);
        assert_eq!(s.next_id, 4);
        assert_eq!(s.get("ss-0002").unwrap().name, "alpha");
        assert!(s.get("ss-9999").is_none());

        let created: Vec<&str> = s.list(SavedSort::Created).iter().map(|x| x.id.as_str()).collect();
        assert_eq!(created, vec!["ss-0001", "ss-0003", "ss-0002"], "按创建时间，同时间按 ID");
        let by_name: Vec<&str> = s.list(SavedSort::Name).iter().map(|x| x.name.as_str()).collect();
        assert_eq!(by_name, vec!["alpha", "Beta", "伽马"], "名称 trim + 小写；ASCII 大小写不敏感");
        // 同一毫秒：按 ID 稳定
        let mut t = SavedSearches::new();
        t.add("b", &q("x").with_case_sensitive(true), 5).unwrap();
        t.add("a", &q("y"), 5).unwrap();
        assert_eq!(t.list(SavedSort::Created).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["ss-0001", "ss-0002"]);
        assert_eq!(t.list(SavedSort::Name).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["ss-0002", "ss-0001"]);

        // 查找
        assert_eq!(s.find_by_name("  ALPHA ").unwrap().id, "ss-0002");
        assert!(s.find_by_name("不存在").is_none());
        assert_eq!(s.find_by_query(&q("乙")).unwrap().id, "ss-0001");
        assert!(s.find_by_query(&q("乙").with_whole_word(true)).is_none());
        assert!(s.find_by_query(&q("   ")).is_none(), "非法条件查不到而不是 panic");
    }

    #[test]
    fn duplicate_name_and_duplicate_query_are_rejected_without_mutation() {
        let mut s = SavedSearches::new();
        let first = s.add("旧桥伏笔", &q("旧桥"), 10).unwrap();
        let before = s.clone();

        // 重名：trim / 大小写不同也算同名
        let e = s.add("  旧桥伏笔 ", &q("别的"), 20).unwrap_err();
        assert_eq!(e, SavedError::DuplicateName { existing_id: first.id.clone(), name: "旧桥伏笔".into() });
        assert!(e.explain(true).contains("旧桥伏笔"));
        let ascii = s.add("Scene", &q("scene"), 20).unwrap();
        let e = s.add("scene", &q("other"), 21).unwrap_err();
        assert!(matches!(e, SavedError::DuplicateName { existing_id, .. } if existing_id == ascii.id));

        // 重复条件：同名不行，改名后条件相同也不行
        let mut t = SavedSearches::new();
        let one = t.add("一", &q("旧桥"), 1).unwrap();
        assert_eq!(
            t.add("二", &q("旧桥"), 2).unwrap_err(),
            SavedError::DuplicateQuery { existing_id: one.id.clone(), existing_name: "一".into() }
        );
        // 条件任一字段不同 → 允许
        t.add("二", &q("旧桥").with_case_sensitive(true), 2).unwrap();
        t.add("三", &q("旧桥").with_whole_word(true), 2).unwrap();
        t.add("四", &q("旧桥").with_limit(5), 2).unwrap();
        t.add("五", &q("旧桥").with_scope(Scope::File("a.md".into())), 2).unwrap();
        t.add("六", &q("旧桥 "), 2).unwrap(); // 尾随空格是查询内容的一部分
        assert_eq!(t.len(), 6);

        // 校验失败不改集合
        let mut u = before.clone();
        assert!(u.add("旧桥伏笔", &q("新"), 30).is_err());
        assert!(u.add("", &q("新"), 30).is_err());
        assert!(u.add("新", &q("   "), 30).is_err());
        assert_eq!(u, before);
        assert_eq!(search_ids(&s), vec![first.id, ascii.id]);
    }

    #[test]
    fn rename_and_update_rules() {
        let mut s = SavedSearches::new();
        let a = s.add("甲", &q("one"), 100).unwrap();
        let b = s.add("乙", &q("two"), 100).unwrap();
        // 改名：trim，更新时间
        let r = s.rename(&a.id, "  甲·改  ", 150).unwrap();
        assert_eq!(r.name, "甲·改");
        assert_eq!(r.created_at_ms, 100);
        assert_eq!(r.updated_at_ms, 150);
        assert_eq!(s.get(&a.id).unwrap().name, "甲·改");
        // 改成自己现在的名字：无操作，时间不变
        let same = s.rename(&a.id, "甲·改", 999).unwrap();
        assert_eq!(same.updated_at_ms, 150);
        // 与别的条目重名（大小写/空白不敏感）
        let e = s.rename(&b.id, " 甲·改 ", 160).unwrap_err();
        assert_eq!(e, SavedError::DuplicateName { existing_id: a.id.clone(), name: "甲·改".into() });
        assert_eq!(s.get(&b.id).unwrap().name, "乙");
        // 不存在的 ID
        assert_eq!(s.rename("ss-9999", "x", 1), Err(SavedError::NotFound { id: "ss-9999".into() }));
        assert_eq!(s.rename(&a.id, "  ", 1).unwrap_err(), SavedError::InvalidName("名称不能为空".into()));

        // 更新条件：与别人重复拒绝
        let e = s.update_query(&b.id, &q("one"), 170).unwrap_err();
        assert!(matches!(e, SavedError::DuplicateQuery { existing_id, .. } if existing_id == a.id));
        assert_eq!(s.get(&b.id).unwrap().query, q("two"));
        // 自身改成自身：无操作
        let same = s.update_query(&a.id, &q("one"), 999).unwrap();
        assert_eq!(same.updated_at_ms, 150);
        // 正常更新：规范化范围路径并更新时间
        let u = s.update_query(&a.id, &q("one").with_scope(Scope::File("./a\\b.md".into())), 200).unwrap();
        assert_eq!(u.query.scope, Scope::File("a/b.md".into()));
        assert_eq!(u.updated_at_ms, 200);
        assert_eq!(u.created_at_ms, 100);
        // 现在 b 可以改成 one（条件不再重复）
        assert!(s.update_query(&b.id, &q("one"), 210).is_ok());
        // 不存在的 ID / 非法条件
        assert_eq!(s.update_query("nope", &q("x"), 1), Err(SavedError::NotFound { id: "nope".into() }));
        let before = s.clone();
        assert!(matches!(s.update_query(&b.id, &q("one").with_limit(MAX_QUERY_LIMIT + 1), 1), Err(SavedError::InvalidQuery(_))));
        assert_eq!(s, before);
    }

    #[test]
    fn remove_and_clear_never_reuse_ids() {
        let mut s = SavedSearches::new();
        let a = s.add("甲", &q("a"), 1).unwrap();
        let b = s.add("乙", &q("b"), 2).unwrap();
        let removed = s.remove(&a.id).unwrap();
        assert_eq!(removed, a);
        assert_eq!(s.len(), 1);
        assert_eq!(s.remove(&a.id).unwrap_err(), SavedError::NotFound { id: "ss-0001".into() });
        let c = s.add("丙", &q("c"), 3).unwrap();
        assert_eq!(c.id, "ss-0003", "被删的 ss-0001 不复用");
        assert_eq!(s.clear(), 2);
        assert!(s.is_empty());
        assert_eq!(s.next_id, 4);
        let d = s.add("丁", &q("d"), 4).unwrap();
        assert_eq!(d.id, "ss-0004", "清空后也不复用旧 ID");
        let _ = &b;
        assert_eq!(s.version, SAVED_VERSION);
    }

    #[test]
    fn name_validation_rules() {
        assert_eq!(validate_name("  旧桥伏笔  ").unwrap(), "旧桥伏笔");
        assert_eq!(validate_name("Scene 01｜雨夜").unwrap(), "Scene 01｜雨夜");
        let long_ok = "字".repeat(MAX_NAME_CHARS);
        assert_eq!(validate_name(&long_ok).unwrap().chars().count(), MAX_NAME_CHARS);
        assert!(matches!(validate_name(&"字".repeat(MAX_NAME_CHARS + 1)), Err(SavedError::NameTooLong { max: 80 })));
        // 按字符计不是字节：80 个汉字 = 240 字节也合法
        assert!(validate_name(&"字".repeat(40)).is_ok());
        for bad in ["", "   ", "\t\n", "名\n字", "名\r字", "a\u{0}b", "a\u{7}b"] {
            assert!(matches!(validate_name(bad), Err(SavedError::InvalidName(_))), "{bad:?} 应被拒绝");
        }
        assert!(SavedError::NameTooLong { max: 80 }.explain(false).contains("80"));
    }

    #[test]
    fn query_validation_rules() {
        // 空 / 纯空白拒绝
        assert!(matches!(validate_query(&q("")), Err(SavedError::InvalidQuery(_))));
        assert!(matches!(validate_query(&q(" \t　 ")), Err(SavedError::InvalidQuery(_))));
        // 保留首尾空格与内部空格
        let s = validate_query(&q("  旧桥 与 新桥 ")).unwrap();
        assert_eq!(s.text, "  旧桥 与 新桥 ");
        // 制表符允许，换行/回车/NUL 拒绝
        assert!(validate_query(&q("a\tb")).is_ok());
        for bad in ["a\nb", "a\rb", "a\u{0}b"] {
            assert!(matches!(validate_query(&q(bad)), Err(SavedError::InvalidQuery(_))), "{bad:?}");
        }
        // 超长
        assert!(validate_query(&q(&"字".repeat(MAX_QUERY_CHARS))).is_ok());
        assert!(matches!(validate_query(&q(&"字".repeat(MAX_QUERY_CHARS + 1))), Err(SavedError::InvalidQuery(_))));
        // 正则元字符不做解释，原样保留
        let special = "a.*+?[]()^$\\|{}";
        assert_eq!(validate_query(&q(special)).unwrap().text, special);
        assert_eq!(validate_query(&q("？……「旧桥」")).unwrap().text, "？……「旧桥」");
        // limit
        assert!(validate_query(&q("x").with_limit(0)).is_ok(), "0 = 不限");
        assert!(validate_query(&q("x").with_limit(MAX_QUERY_LIMIT)).is_ok());
        assert!(matches!(validate_query(&q("x").with_limit(MAX_QUERY_LIMIT + 1)), Err(SavedError::InvalidQuery(_))));
        // 范围路径规范化 / 拒绝
        let f = validate_query(&q("x").with_scope(Scope::File("./第一卷\\第一章.md".into()))).unwrap();
        assert_eq!(f.scope, Scope::File("第一卷/第一章.md".into()));
        for bad in ["/etc/passwd", "../a.md", "a/../../b.md", "C:\\x.md", "a:b.md", ""] {
            let e = validate_query(&q("x").with_scope(Scope::File(bad.into()))).unwrap_err();
            assert!(matches!(e, SavedError::InvalidQuery(_)), "{bad:?} → {e:?}");
        }
    }

    #[test]
    fn path_validation_table() {
        // 规范化
        for (raw, want) in [
            ("a.md", "a.md"),
            ("./a.md", "a.md"),
            ("././a.md", "a.md"),
            ("a\\b\\c.md", "a/b/c.md"),
            ("a//b.md", "a/b.md"),
            ("a/./b.md", "a/b.md"),
            ("  第一卷/第一章.md  ", "第一卷/第一章.md"),
            ("第一卷\\第一章.md", "第一卷/第一章.md"),
            ("旧桥 (1).md", "旧桥 (1).md"),
            (".hidden/note.md", ".hidden/note.md"),
        ] {
            assert_eq!(validate_rel_path(raw).unwrap(), want, "{raw:?}");
        }
        // 拒绝：绝对、盘符、UNC、越界、冒号、控制字符、空
        for bad in [
            "",
            "   ",
            "/",
            "/etc/passwd",
            "/a.md",
            "\\a.md",
            "\\\\server\\share\\a.md",
            "//server/share/a.md",
            "C:\\Windows\\a.md",
            "c:/a.md",
            "C:a.md",
            "..",
            "../a.md",
            "a/../../b.md",
            "a/..",
            "a/../b.md",
            "a\\..\\b.md",
            "a/b:c.md",
            "a\u{0}b.md",
            "a\nb.md",
            ".",
            "./.",
        ] {
            assert!(validate_rel_path(bad).is_err(), "{bad:?} 应被拒绝：{:?}", validate_rel_path(bad));
        }
        // 收藏额外拒绝内部目录
        assert_eq!(validate_favorite_path("笔记/爽点.md").unwrap(), "笔记/爽点.md");
        for bad in [".orditex/saved-searches.json", ".orditex", "./.orditex\\x.md", ".git/config", ".orditex\\archive\\a.md"] {
            assert!(matches!(validate_favorite_path(bad), Err(SavedError::InvalidPath(_))), "{bad:?}");
        }
        // 搜索范围允许 .orditex 下的安全路径（只是索引搜不到，不存在越界）
        assert_eq!(validate_rel_path(".orditex/mentions.json").unwrap(), ".orditex/mentions.json");
    }

    // ------------------------------------------------------------ 纯领域层：收藏

    #[test]
    fn favorites_add_remove_alias_and_sort() {
        let mut f = SavedFavorites::new();
        let (a, created) = f.add("notes\\b.md", Some("  乙文档 "), 200).unwrap();
        assert!(created);
        assert_eq!(a.id, "fav-0001");
        assert_eq!(a.path, "notes/b.md");
        assert_eq!(a.alias.as_deref(), Some("乙文档"));
        assert_eq!(a.added_at_ms, 200);
        assert_eq!(a.display_name(), "乙文档");
        // 幂等：不同写法同路径 → 返回原条目、不覆盖别名、不分配新 ID
        let (again, created) = f.add("./notes/b.md", Some("新别名"), 300).unwrap();
        assert!(!created);
        assert_eq!(again, a);
        assert_eq!(f.len(), 1);
        assert_eq!(f.next_id, 2);
        // 纯空白别名 → None
        let (b, _) = f.add("第一卷/第一章.md", Some("   "), 100).unwrap();
        assert_eq!(b.alias, None);
        assert_eq!(b.display_name(), "第一章");
        let (c, _) = f.add("封面.png", None, 100).unwrap();
        assert_eq!(c.display_name(), "封面");
        assert_eq!(search_ids_fav(&f), vec!["fav-0001", "fav-0002", "fav-0003"]);

        // 排序：Created = added_at 升序再 ID；Name = 显示名 trim+小写
        assert_eq!(f.list(SavedSort::Created).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["fav-0002", "fav-0003", "fav-0001"]);
        assert_eq!(f.list(SavedSort::Name).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["fav-0001", "fav-0003", "fav-0002"], "按显示名 Unicode 小写：乙文档 < 封面 < 第一章");

        // 别名：设置 / 清除 / 校验
        let changed = f.set_alias(&a.id, Some(" 开头 ")).unwrap();
        assert_eq!(changed.alias.as_deref(), Some("开头"));
        assert_eq!(changed.added_at_ms, 200, "改别名不动 added_at");
        assert_eq!(f.set_alias(&a.id, None).unwrap().alias, None);
        assert_eq!(f.set_alias(&a.id, Some("  ")).unwrap().alias, None);
        assert!(matches!(f.set_alias(&a.id, Some(&"长".repeat(MAX_ALIAS_CHARS + 1))), Err(SavedError::InvalidAlias(_))));
        assert!(matches!(f.set_alias(&a.id, Some("a\nb")), Err(SavedError::InvalidAlias(_))));
        assert_eq!(f.set_alias("fav-9999", Some("x")), Err(SavedError::NotFound { id: "fav-9999".into() }));
        assert_eq!(f.get(&a.id).unwrap().alias, None, "失败的 set_alias 不改动");
        assert_eq!(f.find_by_path(".\\notes//b.md").unwrap().id, a.id);
        assert!(f.find_by_path("../b.md").is_none());
        assert!(f.find_by_path("nope.md").is_none());

        // 非法输入
        let before = f.clone();
        assert!(matches!(f.add("../outside.md", None, 1), Err(SavedError::InvalidPath(_))));
        assert!(matches!(f.add(".orditex/favorites.json", None, 1), Err(SavedError::InvalidPath(_))));
        assert!(matches!(f.add("ok.md", Some("a\nb"), 1), Err(SavedError::InvalidAlias(_))));
        assert_eq!(f, before);

        // 删除 + 不复用
        let removed = f.remove(&b.id).unwrap();
        assert_eq!(removed.id, "fav-0002");
        assert_eq!(f.remove(&b.id), Err(SavedError::NotFound { id: "fav-0002".into() }));
        let (d, _) = f.add("另一个.md", None, 400).unwrap();
        assert_eq!(d.id, "fav-0004");
        assert_eq!(f.clear(), 3);
        assert!(f.is_empty());
        let (e, _) = f.add("再来.md", None, 500).unwrap();
        assert_eq!(e.id, "fav-0005");
    }

    fn search_ids_fav(f: &SavedFavorites) -> Vec<String> {
        f.favorites.iter().map(|x| x.id.clone()).collect()
    }

    #[test]
    fn favorites_capacity_limit() {
        let mut f = SavedFavorites::new();
        for i in 0..MAX_FAVORITES {
            f.add(&format!("docs/{i}.md"), None, i as u64).unwrap();
        }
        assert_eq!(f.len(), MAX_FAVORITES);
        assert_eq!(f.add("overflow.md", None, 1).unwrap_err(), SavedError::TooMany { what: "收藏", max: MAX_FAVORITES });
        // 已存在的仍幂等返回
        assert!(!f.add("docs/0.md", None, 1).unwrap().1);
        let mut s = SavedSearches::new();
        for i in 0..MAX_SAVED_SEARCHES {
            s.add(&format!("搜索{i}"), &q(&format!("needle-{i}")), i as u64).unwrap();
        }
        assert_eq!(s.add("超额", &q("overflow"), 1).unwrap_err(), SavedError::TooMany { what: "保存的搜索", max: MAX_SAVED_SEARCHES });
    }

    #[test]
    fn json_shape_has_version_and_tolerates_missing_optionals() {
        let mut s = SavedSearches::new();
        s.add("旧桥伏笔", &q("旧桥"), 1000).unwrap();
        let json = s.to_json();
        assert!(json.ends_with("}\n"));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["next_id"], 2);
        assert_eq!(v["searches"][0]["id"], "ss-0001");
        assert_eq!(v["searches"][0]["name"], "旧桥伏笔");
        assert_eq!(v["searches"][0]["query"]["text"], "旧桥");
        assert_eq!(v["searches"][0]["query"]["scope"], "Project");
        assert_eq!(v["searches"][0]["created_at_ms"], 1000);
        assert_eq!(v["searches"][0]["updated_at_ms"], 1000);
        // 文件范围是 {"File": "..."} 形状
        let mut s2 = SavedSearches::new();
        s2.add("单篇", &q("x").with_scope(Scope::File("a/b.md".into())), 1).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&s2.to_json()).unwrap();
        assert_eq!(v2["searches"][0]["query"]["scope"], serde_json::json!({"File":"a/b.md"}));

        // 缺省字段：只给最小字段也能读；created 缺失 = 0；updated 缺失回落 created
        let minimal = r#"{"version":1,"searches":[{"id":"ss-0007","name":"极简","query":{"text":"abc"}}]}"#.as_bytes();
        let l = SavedSearches::parse(minimal);
        assert!(!l.damaged, "{:?}", l.warnings);
        let one = &l.value.searches[0];
        assert_eq!(one.id, "ss-0007");
        assert_eq!(one.query.limit, DEFAULT_LIMIT);
        assert_eq!(one.query.scope, Scope::Project);
        assert!(!one.query.case_sensitive && !one.query.whole_word);
        assert_eq!((one.created_at_ms, one.updated_at_ms), (0, 0));
        assert_eq!(l.value.next_id, 8, "next_id 缺失时从已有 ID 后缀推导，避免撞号");

        // favorites 形状：alias 为 None 时不写键
        let mut f = SavedFavorites::new();
        f.add("第一卷/第一章.md", None, 1234).unwrap();
        f.add("a.md", Some("别名"), 1235).unwrap();
        let jf = f.to_json();
        let vf: serde_json::Value = serde_json::from_str(&jf).unwrap();
        assert_eq!(vf["version"], 1);
        assert_eq!(vf["next_id"], 3);
        assert_eq!(vf["favorites"][0]["path"], "第一卷/第一章.md");
        assert!(vf["favorites"][0].get("alias").is_none());
        assert_eq!(vf["favorites"][1]["alias"], "别名");
        assert_eq!(vf["favorites"][1]["added_at_ms"], 1235);
        // BOM / CRLF / 前后空白都可读
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(jf.replace('\n', "\r\n").as_bytes());
        with_bom.push(b'\n');
        let lf = SavedFavorites::parse(&with_bom);
        assert!(!lf.damaged, "{:?}", lf.warnings);
        assert_eq!(lf.value.favorites.len(), 2);
    }

    #[test]
    fn warnings_render_in_both_languages() {
        let all = [
            SavedWarning::Unreadable("denied".into()),
            SavedWarning::BadJson("eof".into()),
            SavedWarning::UnsupportedVersion(9),
            SavedWarning::InvalidEntry { index: 0, reason: "r".into() },
            SavedWarning::DuplicateId { index: 1, id: "ss-0001".into() },
            SavedWarning::DuplicateName { index: 2, name: "甲".into() },
            SavedWarning::DuplicateQuery { index: 3, existing_id: "ss-0001".into() },
            SavedWarning::DuplicatePath { index: 4, path: "a.md".into() },
            SavedWarning::InvalidAlias { index: 5, id: "fav-0001".into(), reason: "r".into() },
        ];
        for w in &all {
            let zh = w.describe(true);
            let en = w.describe(false);
            assert!(!zh.is_empty() && !en.is_empty(), "{w:?}");
            assert_ne!(zh, en);
        }
        assert!(all[2].describe(true).contains("版本 9"));
        assert!(warnings_text(&[], true).is_none());
        assert_eq!(warnings_text(&all[..2], true).unwrap().lines().count(), 2);
        let l: Loaded<SavedSearches> = Loaded::clean();
        assert!(l.warnings_text(true).is_none());
    }

    // ------------------------------------------------------------ 落盘层：空 / CRUD / 读回

    #[test]
    fn empty_project_loads_silent_and_readonly() {
        let root = tmp("empty");
        let st = SavedStore::load(&root);
        assert!(st.searches().is_empty());
        assert!(st.favorites().is_empty());
        assert!(st.warnings().is_empty());
        assert_eq!(st.warnings_text(true), None);
        assert!(!st.is_damaged());
        assert!(!st.searches_damaged() && !st.favorites_damaged());
        assert_eq!(st.inspect(), Vec::<WorkspaceIssue>::new());
        assert_eq!(st.list_searches(SavedSort::Created), Vec::<&SavedSearch>::new());
        assert_eq!(st.list_favorites(SavedSort::Name), Vec::<&FavoriteDoc>::new());
        assert!(st.resolve_favorites().is_empty());
        assert!(st.get_search("ss-0001").is_none());
        assert!(st.get_favorite("fav-0001").is_none());
        assert!(st.resolve_favorite("fav-0001").is_none());
        assert!(!saved_dir(&root).exists(), "加载不创建 .orditex");
        assert!(!saved_searches_path(&root).exists());
        assert!(!favorites_path(&root).exists());
        // 路径都落在要求的文件名上
        assert!(saved_searches_path(&root).ends_with(".orditex/saved-searches.json"));
        assert!(favorites_path(&root).ends_with(".orditex/favorites.json"));
        assert!(searches_backup_path(&root).ends_with(".orditex/saved-searches.json.bak"));
        assert!(favorites_backup_path(&root).ends_with(".orditex/favorites.json.bak"));
        // 空工程上取消收藏是无操作、不建文件
        let mut st = st;
        assert!(st.remove_favorite_by_path("不存在.md").unwrap().is_none());
        assert!(!saved_dir(&root).exists());
    }

    #[test]
    fn store_search_crud_persists_and_reads_back() {
        let root = tmp("search-crud");
        let mut st = SavedStore::load(&root);
        let a = st.add_search("旧桥伏笔", &q("旧桥")).unwrap();
        assert_eq!(a.id, "ss-0001");
        assert!(a.created_at_ms > 0, "真实时钟毫秒");
        assert!(saved_searches_path(&root).is_file());
        assert!(!favorites_path(&root).exists(), "只写被改动的文件");
        let b = st.add_search("单篇·雨夜", &q("雨").with_case_sensitive(true).with_scope(Scope::File("./第一卷\\雨夜.md".into()))).unwrap();
        assert_eq!(b.id, "ss-0002");
        assert_eq!(b.query.scope, Scope::File("第一卷/雨夜.md".into()));
        assert_eq!(st.get_search("ss-0001").unwrap(), &a);
        assert_eq!(st.find_search_by_name("旧桥伏笔").unwrap().id, "ss-0001");
        assert_eq!(st.find_search_by_query(&q("旧桥")).unwrap().id, "ss-0001");
        assert_eq!(st.search_query("ss-0002").unwrap().text, "雨");
        assert!(st.search_query("ss-0003").is_none());

        // 另一个实例读回
        let st2 = SavedStore::load(&root);
        assert!(st2.warnings().is_empty());
        assert!(!st2.is_damaged());
        assert_eq!(st2.searches(), st.searches());
        assert_eq!(st2.searches().searches.len(), 2);
        assert_eq!(st2.searches().next_id, 3);

        // 改名 / 更新条件 / 删除 都持久化
        let r = st.rename_search("ss-0001", "旧桥·改名").unwrap();
        assert_eq!(r.name, "旧桥·改名");
        assert_eq!(r.created_at_ms, a.created_at_ms);
        let u = st.update_search_query("ss-0002", &q("雨夜").with_whole_word(true)).unwrap();
        assert_eq!(u.query, q("雨夜").with_whole_word(true));
        assert!(u.updated_at_ms >= u.created_at_ms);
        let st3 = SavedStore::load(&root);
        assert_eq!(st3.get_search("ss-0001").unwrap().name, "旧桥·改名");
        assert_eq!(st3.get_search("ss-0002").unwrap().query, q("雨夜").with_whole_word(true));

        // 冲突/非法输入：报错、不落盘、内存不变
        let cur = st.searches().clone();
        let bytes_cur = fs::read(saved_searches_path(&root)).unwrap();
        assert!(matches!(st.add_search("旧桥·改名", &q("别的")), Err(SavedError::DuplicateName { .. })));
        assert!(matches!(st.add_search("新名字", &q("雨夜").with_whole_word(true)), Err(SavedError::DuplicateQuery { .. })));
        assert!(matches!(st.rename_search("ss-0002", "旧桥·改名"), Err(SavedError::DuplicateName { .. })));
        assert!(matches!(st.rename_search("ss-0002", "  "), Err(SavedError::InvalidName(_))));
        assert!(matches!(st.update_search_query("ss-0001", &q("雨夜").with_whole_word(true)), Err(SavedError::DuplicateQuery { .. })));
        assert!(matches!(st.remove_search("ss-9999"), Err(SavedError::NotFound { .. })));
        assert!(matches!(st.rename_search("ss-9999", "x"), Err(SavedError::NotFound { .. })));
        assert_eq!(st.searches(), &cur);
        assert_eq!(fs::read(saved_searches_path(&root)).unwrap(), bytes_cur);


        // 删除 + 读回
        let removed = st.remove_search("ss-0001").unwrap();
        assert_eq!(removed.name, "旧桥·改名");
        let mut st4 = SavedStore::load(&root);
        assert_eq!(st4.searches().searches.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["ss-0002"]);
        let c = st4.add_search("第二条", &q("旧桥")).unwrap();
        assert_eq!(c.id, "ss-0003", "删除后不复用 ID");
    }

    #[test]
    fn store_clear_searches_persists_empty_and_keeps_counter() {
        let root = tmp("clear-searches");
        let mut st = SavedStore::load(&root);
        st.add_search("甲", &q("a")).unwrap();
        st.add_search("乙", &q("b")).unwrap();
        assert_eq!(st.clear_searches().unwrap(), 2);
        assert!(st.searches().is_empty());
        let v: serde_json::Value = serde_json::from_slice(&fs::read(saved_searches_path(&root)).unwrap()).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["next_id"], 3);
        assert_eq!(v["searches"], serde_json::json!([]));
        let mut st2 = SavedStore::load(&root);
        assert!(st2.searches().is_empty() && !st2.is_damaged());
        assert_eq!(st2.add_search("丙", &q("c")).unwrap().id, "ss-0003");
        // 再清空一次（已空）也正常落盘
        assert_eq!(st2.clear_searches().unwrap(), 1);
        assert_eq!(SavedStore::load(&root).searches().len(), 0);
    }

    #[test]
    fn store_favorites_add_is_idempotent_and_persists() {
        let root = tmp("fav-add");
        put(&root, "第一卷/第一章.md", "正文");
        put(&root, "notes/b.md", "笔记");
        let mut st = SavedStore::load(&root);
        let r1 = st.add_favorite("第一卷\\第一章.md", Some("  开头  ")).unwrap();
        assert!(r1.created);
        assert_eq!(r1.favorite.id, "fav-0001");
        assert_eq!(r1.favorite.path, "第一卷/第一章.md");
        assert_eq!(r1.favorite.alias.as_deref(), Some("开头"));
        assert!(r1.favorite.added_at_ms > 0);
        assert!(favorites_path(&root).is_file());
        assert!(!saved_searches_path(&root).exists(), "收藏不碰搜索文件");

        // 同文件不同写法：幂等，不改别名，不新建 ID
        let r2 = st.add_favorite("./第一卷//第一章.md", Some("别的名字")).unwrap();
        assert!(!r2.created);
        assert_eq!(r2.favorite, r1.favorite);
        let r3 = st.add_favorite("第一卷\\第一章.md", None).unwrap();
        assert!(!r3.created && r3.favorite.alias.as_deref() == Some("开头"));
        assert_eq!(st.favorites().len(), 1);
        assert_eq!(st.favorites().next_id, 2);

        let r4 = st.add_favorite("notes/b.md", None).unwrap();
        assert!(r4.created);
        assert_eq!(r4.favorite.id, "fav-0002");
        assert_eq!(r4.favorite.alias, None);
        assert_eq!(st.get_favorite("fav-0001").unwrap().path, "第一卷/第一章.md");
        assert_eq!(st.find_favorite_by_path("./notes/b.md").unwrap().id, "fav-0002");
        assert!(st.find_favorite_by_path("../notes/b.md").is_none());
        assert!(st.get_favorite("fav-9999").is_none());

        let mut st2 = SavedStore::load(&root);
        assert!(st2.warnings().is_empty());
        assert_eq!(st2.favorites(), st.favorites());
        assert_eq!(st2.list_favorites(SavedSort::Created).iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["fav-0001", "fav-0002"]);
        assert_eq!(st2.list_favorites(SavedSort::Name).iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), vec!["fav-0002", "fav-0001"], "显示名 b < 开头");

        // 别名修改持久化
        let changed = st2.set_favorite_alias("fav-0001", Some("序幕")).unwrap();
        assert_eq!(changed.alias.as_deref(), Some("序幕"));
        let mut st3 = SavedStore::load(&root);
        assert_eq!(st3.get_favorite("fav-0001").unwrap().display_name(), "序幕");
        assert_eq!(st3.set_favorite_alias("fav-0001", None).unwrap().alias, None);
        assert_eq!(SavedStore::load(&root).get_favorite("fav-0001").unwrap().display_name(), "第一章");
        assert!(matches!(st3.set_favorite_alias("fav-9999", None), Err(SavedError::NotFound { .. })));

        // 按路径移除（写法不同也能命中）
        let removed = st3.remove_favorite_by_path(".\\notes//b.md").unwrap().unwrap();
        assert_eq!(removed.id, "fav-0002");
        assert!(st3.remove_favorite_by_path("notes/b.md").unwrap().is_none(), "未收藏 → Ok(None)");
        assert!(matches!(st3.remove_favorite_by_path("../x.md"), Err(SavedError::InvalidPath(_))));
        // 按 ID 移除
        let removed = st3.remove_favorite("fav-0001").unwrap();
        assert_eq!(removed.id, "fav-0001");
        assert!(matches!(st3.remove_favorite("fav-0001"), Err(SavedError::NotFound { .. })));
        assert!(st3.favorites().is_empty());
        assert_eq!(SavedStore::load(&root).favorites().len(), 0);
        // 重新收藏同一路径 → 新 ID（fav-0003），不复用 fav-0002
        let again = st3.add_favorite("notes/b.md", Some("重收")).unwrap();
        assert!(again.created);
        assert_eq!(again.favorite.id, "fav-0003");
    }

    #[test]
    fn store_favorite_rejects_bad_targets_without_writing() {
        let root = tmp("fav-reject");
        put(&root, "a.md", "正文");
        fs::create_dir_all(root.join("笔记目录")).unwrap();
        fs::create_dir_all(saved_dir(&root)).unwrap();
        fs::write(saved_dir(&root).join("内部.md"), "内部").unwrap();
        let mut st = SavedStore::load(&root);
        assert_eq!(st.add_favorite("missing.md", None).unwrap_err(), SavedError::TargetMissing { rel: "missing.md".into() });
        assert_eq!(st.add_favorite("笔记目录", None).unwrap_err(), SavedError::TargetNotFile { rel: "笔记目录".into() });
        assert_eq!(st.add_favorite("a.md/child.md", None).unwrap_err(), SavedError::TargetMissing { rel: "a.md/child.md".into() });
        assert!(matches!(st.add_favorite(".orditex/内部.md", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.add_favorite(".git/config", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.add_favorite("../outside.md", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.add_favorite("C:\\Windows\\win.ini", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.add_favorite("/etc/passwd", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.add_favorite("a.md", Some("长".repeat(MAX_ALIAS_CHARS + 1).as_str())), Err(SavedError::InvalidAlias(_))));
        assert!(st.favorites().is_empty());
        assert!(!favorites_path(&root).exists(), "失败的收藏不落盘、不建文件");
        // 校验顺位：先路径合法，再别名，再目标存在
        assert!(matches!(st.add_favorite("missing.md", Some(&"长".repeat(MAX_ALIAS_CHARS + 1))), Err(SavedError::InvalidAlias(_))));
        // 正常收藏仍可用
        assert!(st.add_favorite("a.md", None).unwrap().created);
    }

    #[test]
    fn toggle_favorite_round_trip() {
        let root = tmp("fav-toggle");
        put(&root, "a.md", "甲");
        put(&root, "b.md", "乙");
        let mut st = SavedStore::load(&root);
        let t1 = st.toggle_favorite("a.md", Some("我的甲")).unwrap();
        assert!(t1.favorited);
        assert_eq!(t1.id.as_deref(), Some("fav-0001"));
        assert_eq!(t1.path, "a.md");
        assert_eq!(st.get_favorite("fav-0001").unwrap().alias.as_deref(), Some("我的甲"));
        // 已收藏 → 取消
        let t2 = st.toggle_favorite("./a.md", None).unwrap();
        assert!(!t2.favorited);
        assert_eq!(t2.id.as_deref(), Some("fav-0001"));
        assert_eq!(t2.path, "a.md");
        assert!(st.favorites().is_empty());
        assert!(SavedStore::load(&root).favorites().is_empty());
        // 再切换 → 新增，新 ID
        let t3 = st.toggle_favorite_at("a.md", None, 777).unwrap();
        assert!(t3.favorited);
        assert_eq!(t3.id.as_deref(), Some("fav-0002"));
        assert_eq!(st.get_favorite("fav-0002").unwrap().added_at_ms, 777);
        // 未收藏且目标不存在 → 报错，不变
        assert_eq!(st.toggle_favorite("ghost.md", None).unwrap_err(), SavedError::TargetMissing { rel: "ghost.md".into() });
        assert_eq!(st.favorites().len(), 1);
        // 悬空收藏也能按路径取消（不要求文件存在）
        fs::remove_file(root.join("a.md")).unwrap();
        let t4 = st.toggle_favorite("a.md", None).unwrap();
        assert!(!t4.favorited);
        assert_eq!(t4.id.as_deref(), Some("fav-0002"));
        assert!(st.favorites().is_empty());
        // 非法路径/别名在切换时也被拒绝
        assert!(matches!(st.toggle_favorite("../a.md", None), Err(SavedError::InvalidPath(_))));
        assert!(matches!(st.toggle_favorite("b.md", Some("坏\n别名")), Err(SavedError::InvalidAlias(_))));
        assert!(st.favorites().is_empty());
    }

    #[test]
    fn resolve_reports_ok_paths_and_display_names() {
        let root = tmp("resolve-ok");
        put(&root, "卷一/序章.md", "开始");
        let mut st = SavedStore::load(&root);
        let f = st.add_favorite("卷一/序章.md", Some("开篇")).unwrap().favorite;
        let r = st.resolve_favorite(&f.id).unwrap();
        assert_eq!(r.state, FavoriteState::Ok);
        assert!(r.is_ok());
        assert_eq!(r.entry_state(), EntryState::Ok);
        assert_eq!(r.display_name, "开篇");
        let abs = r.abs_path.clone().unwrap();
        assert!(abs.is_file());
        assert!(std::fs::canonicalize(&abs).unwrap().starts_with(std::fs::canonicalize(&root).unwrap()));
        assert!(st.inspect().is_empty(), "全部正常时没有 issue");
        st.set_favorite_alias(&f.id, None).unwrap();
        let r = st.resolve_favorite(&f.id).unwrap();
        assert_eq!(r.display_name, "序章", "无别名时用文件名去扩展名");
        assert_eq!(r.alias, None);
        // 全部解析按添加顺序
        st.add_favorite("卷一/序章.md", None).unwrap(); // 幂等
        let all = st.resolve_favorites();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, f.id);
    }

    #[test]
    fn dangling_favorite_is_reported_but_never_auto_deleted() {
        let root = tmp("dangling");
        put(&root, "notes/a.md", "正文");
        put(&root, "notes/b.md", "正文");
        let mut st = SavedStore::load(&root);
        let a = st.add_favorite("notes/a.md", Some("甲文")).unwrap().favorite;
        let b = st.add_favorite("notes/b.md", None).unwrap().favorite;
        // a.md 被移走（不是归档）
        fs::remove_file(root.join("notes/a.md")).unwrap();
        // 重命名 b.md（旧路径悬空，新路径是另一个未收藏文件）
        fs::rename(root.join("notes/b.md"), root.join("notes/b-新.md")).unwrap();

        let ra = st.resolve_favorite(&a.id).unwrap();
        assert_eq!(ra.state, FavoriteState::Dangling);
        assert!(!ra.is_ok());
        assert!(ra.abs_path.is_none());
        assert_eq!(ra.display_name, "甲文");
        let rb = st.resolve_favorite(&b.id).unwrap();
        assert_eq!(rb.state, FavoriteState::Dangling);
        assert_eq!(rb.display_name, "b");

        let issues = st.inspect();
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|i| i.kind == IssueKind::Favorite && i.state == EntryState::Dangling));
        assert_eq!(issues[0].id, a.id);
        assert_eq!(issues[0].label, "甲文");
        assert_eq!(issues[0].path, "notes/a.md");
        assert!(issues[0].archived_as.is_none());
        assert!(issues[0].message.contains("notes/a.md"));
        assert_eq!(issues[1].id, b.id);

        // 收藏条目仍在、仍落盘、文件未被标坏
        assert_eq!(st.favorites().len(), 2);
        let st2 = SavedStore::load(&root);
        assert_eq!(st2.favorites().len(), 2);
        assert!(!st2.is_damaged());
        assert!(st2.warnings().is_empty());
        // 不自动删；要删只能显式调用
        assert_eq!(st2.resolve_favorite(&a.id).unwrap().state, FavoriteState::Dangling);
        // 文件回来了 → 自动恢复 Ok
        put(&root, "notes/a.md", "又回来了");
        assert_eq!(SavedStore::load(&root).resolve_favorite(&a.id).unwrap().state, FavoriteState::Ok);
        // 可以按路径取消悬空收藏
        let mut st3 = SavedStore::load(&root);
        let removed = st3.remove_favorite_by_path("notes/b.md").unwrap().unwrap();
        assert_eq!(removed.id, b.id);
        assert_eq!(st3.inspect().len(), 0);
        // 再次收藏 b 的新位置是另一条
        let newb = st3.add_favorite("notes/b-新.md", None).unwrap();
        assert!(newb.created);
        assert_eq!(newb.favorite.id, "fav-0003");
    }

    #[test]
    fn archived_favorite_and_scope_are_reported_with_real_project_archive() {
        use orditex_store::project::Project;
        let root = tmp("archive");
        let mut project = Project::create(&root, "归档测试").unwrap();
        put(&root, "第一卷/第一章.md", "沈青禾走过旧桥。\n");
        put(&root, "第二章.md", "旧桥还在。\n");
        project.rescan().unwrap();
        project.save().unwrap();

        let mut st = SavedStore::load(&root);
        let fav = st.add_favorite("第一卷/第一章.md", None).unwrap().favorite;
        let scope_search = st.add_search("只看第一章", &q("旧桥").with_scope(Scope::File("第一卷/第一章.md".into()))).unwrap();
        let project_search = st.add_search("全库旧桥", &q("旧桥")).unwrap();
        assert!(st.inspect().is_empty());

        let archived = project.archive("第一卷/第一章.md").unwrap();
        assert_eq!(archived, ".orditex/archive/第一卷/第一章.md");
        assert!(!root.join("第一卷/第一章.md").exists());

        let r = st.resolve_favorite(&fav.id).unwrap();
        assert_eq!(r.state, FavoriteState::Archived { archived_rel: archived.clone() });
        assert!(r.abs_path.is_none());
        assert_eq!(r.entry_state(), EntryState::Archived);
        assert_eq!(r.display_name, "第一章");

        let issues = st.inspect();
        assert_eq!(issues.len(), 2, "收藏 + 单篇范围都被报告；全库搜索不受影响");
        let fi = issues.iter().find(|i| i.kind == IssueKind::Favorite).unwrap();
        assert_eq!(fi.id, fav.id);
        assert_eq!(fi.state, EntryState::Archived);
        assert_eq!(fi.archived_as.as_deref(), Some(archived.as_str()));
        assert!(fi.message.contains(".orditex/archive/第一卷/第一章.md"));
        let si = issues.iter().find(|i| i.kind == IssueKind::SearchScope).unwrap();
        assert_eq!(si.id, scope_search.id);
        assert_eq!(si.label, "只看第一章");
        assert_eq!(si.state, EntryState::Archived);
        assert_eq!(si.path, "第一卷/第一章.md");
        assert!(issues.iter().all(|i| i.id != project_search.id));

        // 只报告，不自动删；重开仍是同样结果，文件没被标坏
        let mut st2 = SavedStore::load(&root);
        assert_eq!(st2.favorites().len(), 1);
        assert_eq!(st2.searches().len(), 2);
        assert!(!st2.is_damaged() && st2.warnings().is_empty());
        assert_eq!(st2.resolve_favorite(&fav.id).unwrap().state, FavoriteState::Archived { archived_rel: archived.clone() });
        // 从归档还原后自动恢复 Ok，新会话不再有 issue
        project.restore_archived(&archived).unwrap();
        let st3 = SavedStore::load(&root);
        assert_eq!(st3.resolve_favorite(&fav.id).unwrap().state, FavoriteState::Ok);
        let _ = &mut st2;
    }

    #[test]
    fn archived_copy_with_counter_suffix_is_found_via_origins() {
        // 撞名归档：原名 a.md 已被占用，归档副本叫 a-2.md；origins 记录了原路径。
        let root = tmp("archive-origins");
        put(&root, ".orditex/archive/a-2.md", "旧内容");
        put(&root, ".orditex/archive-origins.json", r#"{"version":1,"entries":{".orditex/archive/a-2.md":{"original_path":"a.md","order":0,"archived_at":"2026-01-01T00:00:00Z"}}}"#);
        write_raw(
            &root,
            FAVORITES_FILE,
            br#"{"version":1,"next_id":2,"favorites":[{"id":"fav-0001","path":"a.md","added_at_ms":1}]}"#,
        );
        let st = SavedStore::load(&root);
        assert!(!st.is_damaged());
        let r = st.resolve_favorite("fav-0001").unwrap();
        assert_eq!(r.state, FavoriteState::Archived { archived_rel: ".orditex/archive/a-2.md".into() });
        assert_eq!(st.inspect().len(), 1);
        // 没有 origins 记录时按保留目录结构兜底
        let root2 = tmp("archive-derived");
        put(&root2, ".orditex/archive/笔记/x.md", "旧内容");
        write_raw(
            &root2,
            FAVORITES_FILE,
            r#"{"version":1,"favorites":[{"id":"fav-0001","path":"笔记/x.md"}]}"#.as_bytes(),
        );
        let st = SavedStore::load(&root2);
        assert!(!st.is_damaged(), "{:?}", st.warnings());
        assert_eq!(st.resolve_favorite("fav-0001").unwrap().state, FavoriteState::Archived { archived_rel: ".orditex/archive/笔记/x.md".into() });
        // origins 指向的归档文件不存在 → 不算已归档，报 Dangling
        fs::remove_file(root.join(".orditex/archive/a-2.md")).unwrap();
        assert_eq!(SavedStore::load(&root).resolve_favorite("fav-0001").unwrap().state, FavoriteState::Dangling);
    }

    #[test]
    fn invalid_stored_favorite_paths_resolve_to_invalid_instead_of_escaping() {
        let root = tmp("invalid-stored");
        // 手工构造：parse 会丢弃非法路径，这里直接调用 resolve 验证只读投影的兜底。
        for (path, why) in [("../outside.md", ".."), ("/etc/passwd", "绝对"), (".orditex/archive/a.md", "内部"), ("notes", "目录")] {
            if path == "notes" {
                fs::create_dir_all(root.join("notes")).unwrap();
            }
            let fav = FavoriteDoc { id: "fav-0001".into(), path: path.into(), alias: Some("显示名".into()), added_at_ms: 1 };
            let r = resolve_favorite(&root, &fav);
            assert!(matches!(r.state, FavoriteState::Invalid { .. }), "{path} ({why}) → {:?}", r.state);
            assert!(r.abs_path.is_none());
            assert_eq!(r.display_name, "显示名");
            assert_eq!(r.entry_state(), EntryState::Invalid);
        }
        // 已规范化但指向目录
        let dir_fav = FavoriteDoc { id: "fav-0002".into(), path: "notes".into(), alias: None, added_at_ms: 1 };
        let r = resolve_favorite(&root, &dir_fav);
        assert!(matches!(r.state, FavoriteState::Invalid { reason } if reason.contains("目录")));
    }

    // ------------------------------------------------------------ 坏文件 / 版本 / 备份重建

    #[test]
    fn damaged_search_file_falls_back_with_warnings() {
        let root = tmp("bad-searches");
        let cases: Vec<(&[u8], &str)> = vec![
            (b"{ not json", "bad json"),
            (b"{\"version\":1,\"searches\":[{\"id\":\"ss-0001\"", "truncated"),
            (&[0xff, 0xfe, 0x00, 0x41], "not utf8"),
            (b"", "empty"),
            (b"[]", "top-level array"),
            (b"\"text\"", "top-level string"),
            (b"{\"version\":2,\"searches\":[{\"id\":\"ss-0001\",\"name\":\"n\",\"query\":{\"text\":\"x\"}}]}", "future version"),
            (b"{\"version\":0,\"searches\":[]}", "zero version"),
            (b"{\"searches\":[]}", "missing version"),
            (b"{\"version\":\"1\",\"searches\":[]}", "string version"),
            (b"{\"version\":1.5,\"searches\":[]}", "float version"),
            (b"{\"version\":1,\"searches\":{}}", "searches not array"),
            (b"{\"version\":1}", "missing searches"),
            (b"{\"version\":1,\"searches\":[]} trailing", "trailing garbage"),
            (b"{\"version\":1,\"searches\":[]}{}", "second document"),
        ];
        for (bytes, label) in &cases {
            write_raw(&root, SAVED_SEARCHES_FILE, bytes);
            let st = SavedStore::load(&root);
            assert!(st.searches().is_empty(), "{label}: 应回退为空");
            assert!(st.searches_damaged() && st.is_damaged(), "{label}: 应标记 damaged");
            assert!(!st.favorites_damaged(), "{label}: 收藏文件未受影响");
            assert_eq!(st.search_warnings().len(), 1, "{label}: {:?}", st.search_warnings());
            let w = &st.search_warnings()[0];
            match label {
                &"future version" => assert_eq!(w, &SavedWarning::UnsupportedVersion(2)),
                &"zero version" => assert_eq!(w, &SavedWarning::UnsupportedVersion(0)),
                _ => assert!(matches!(w, SavedWarning::BadJson(_)), "{label}: {w:?}"),
            }
            let text = st.warnings_text(true).unwrap();
            assert!(!text.is_empty(), "{label}");
            assert!(text.contains("空列表"), "{label}: {text}");
            // 加载本身绝不改写或删除坏文件
            assert_eq!(fs::read(saved_searches_path(&root)).unwrap(), bytes.to_vec(), "{label}: 原文件被动过");
        }
    }

    #[test]
    fn damaged_favorites_file_falls_back_with_warnings() {
        let root = tmp("bad-favs");
        let cases: Vec<(&[u8], fn(&SavedWarning) -> bool)> = vec![
            (b"{oops", |w| matches!(w, SavedWarning::BadJson(_))),
            (&[0xc3, 0x28], |w| matches!(w, SavedWarning::BadJson(_))),
            (b"null", |w| matches!(w, SavedWarning::BadJson(_))),
            (b"{\"version\":3,\"favorites\":[]}", |w| matches!(w, SavedWarning::UnsupportedVersion(3))),
            (b"{\"version\":1}", |w| matches!(w, SavedWarning::BadJson(_))),
            (b"{\"version\":1,\"favorites\":\"nope\"}", |w| matches!(w, SavedWarning::BadJson(_))),
        ];
        for (bytes, pred) in &cases {
            write_raw(&root, FAVORITES_FILE, bytes);
            let st = SavedStore::load(&root);
            assert!(st.favorites().is_empty());
            assert!(st.favorites_damaged() && st.is_damaged());
            assert_eq!(st.favorite_warnings().len(), 1, "{:?}", st.favorite_warnings());
            assert!(pred(&st.favorite_warnings()[0]), "{:?}", st.favorite_warnings());
            assert_eq!(fs::read(favorites_path(&root)).unwrap(), bytes.to_vec());
        }
    }

    #[test]
    fn unreadable_target_is_reported_as_unreadable() {
        let root = tmp("unreadable");
        // 把目标文件位置占成目录：读一定失败（不是 NotFound）
        fs::create_dir_all(saved_dir(&root).join(SAVED_SEARCHES_FILE)).unwrap();
        let st = SavedStore::load(&root);
        assert!(st.searches().is_empty());
        assert!(st.searches_damaged());
        assert!(matches!(st.search_warnings(), [SavedWarning::Unreadable(_)]), "{:?}", st.search_warnings());
        assert!(st.warnings_text(false).unwrap().contains("could not be read"));
        // 备份文件位置被占成目录 → 保存坏文件前无法备份 → 拒绝覆盖并回滚
        let root2 = tmp("unreadable-backup");
        write_raw(&root2, FAVORITES_FILE, b"{bad");
        fs::create_dir_all(saved_dir(&root2).join(format!("{FAVORITES_FILE}.bak"))).unwrap();
        put(&root2, "a.md", "正文");
        let mut st2 = SavedStore::load(&root2);
        assert!(st2.favorites_damaged());
        let err = st2.add_favorite("a.md", None).unwrap_err();
        assert!(matches!(err, SavedError::Io { .. }), "{err:?}");
        assert!(st2.favorites().is_empty(), "回滚");
        assert!(st2.favorites_damaged(), "仍标记坏文件");
        assert_eq!(fs::read(favorites_path(&root2)).unwrap(), b"{bad", "坏文件原样保留");
    }

    #[test]
    fn bad_file_is_backed_up_then_rebuilt_on_next_save() {
        let root = tmp("backup-searches");
        let garbage: &[u8] = b"{ this is not valid saved searches \xff\xfe";
        write_raw(&root, SAVED_SEARCHES_FILE, garbage);
        let mut st = SavedStore::load(&root);
        assert!(st.searches_damaged());
        assert!(!searches_backup_path(&root).exists(), "只加载不产生备份/不写盘");
        assert_eq!(fs::read(saved_searches_path(&root)).unwrap(), garbage.to_vec());

        let added = st.add_search("恢复后的搜索", &q("旧桥")).unwrap();
        assert_eq!(added.id, "ss-0001", "坏文件里的内容不可信 → 从头计数");
        // 备份 = 原样字节；主文件 = 合法新内容
        assert_eq!(fs::read(searches_backup_path(&root)).unwrap(), garbage.to_vec());
        let st2 = SavedStore::load(&root);
        assert!(!st2.is_damaged() && !st2.searches_damaged());
        assert!(st2.warnings().is_empty());
        assert_eq!(st2.searches().len(), 1);
        assert_eq!(st2.get_search("ss-0001").unwrap().name, "恢复后的搜索");
        assert_eq!(st2.get_search("ss-0001").unwrap().query, q("旧桥"));
        // 再保存不再覆盖备份（备份始终是最初的坏文件）
        st.add_search("第二条", &q("新桥")).unwrap();
        assert_eq!(fs::read(searches_backup_path(&root)).unwrap(), garbage.to_vec());
        let st3 = SavedStore::load(&root);
        assert_eq!(st3.searches().len(), 2);
        assert_eq!(st3.searches().next_id, 3);
        // 备份本身是普通文本文件，人可以直接翻出来抄回内容
        assert_eq!(fs::read(favorites_path(&root)).ok(), None, "收藏文件始终未被创建");
    }

    #[test]
    fn damaged_files_are_repaired_independently() {
        let root = tmp("backup-both");
        put(&root, "a.md", "正文");
        let old_s: &[u8] = b"search-garbage";
        let old_f: &[u8] = br#"{"version":99,"favorites":[]}"#;
        write_raw(&root, SAVED_SEARCHES_FILE, old_s);
        write_raw(&root, FAVORITES_FILE, old_f);
        let mut st = SavedStore::load(&root);
        assert!(st.searches_damaged() && st.favorites_damaged());
        assert_eq!(st.warnings().len(), 2);

        // 只修收藏：搜索文件保持坏、不被碰
        let f = st.add_favorite("a.md", Some("甲")).unwrap();
        assert!(f.created);
        assert!(!st.favorites_damaged());
        assert!(st.searches_damaged());
        assert_eq!(st.warnings().len(), 1);
        assert!(matches!(st.warnings()[0], SavedWarning::BadJson(_)), "剩下的是搜索文件的坏 JSON 警告");
        assert_eq!(fs::read(saved_searches_path(&root)).unwrap(), old_s.to_vec());
        assert_eq!(fs::read(searches_backup_path(&root)).ok(), None);
        assert_eq!(fs::read(favorites_backup_path(&root)).unwrap(), old_f.to_vec());

        // 再修搜索：收藏文件不再被重写/备份不变
        let fav_bytes = fs::read(favorites_path(&root)).unwrap();
        st.add_search("新的", &q("x")).unwrap();
        assert!(!st.is_damaged());
        assert!(st.warnings().is_empty());
        assert_eq!(fs::read(searches_backup_path(&root)).unwrap(), old_s.to_vec());
        assert_eq!(fs::read(favorites_path(&root)).unwrap(), fav_bytes);
        assert_eq!(fs::read(favorites_backup_path(&root)).unwrap(), old_f.to_vec());

        let clean = SavedStore::load(&root);
        assert!(!clean.is_damaged() && clean.warnings().is_empty());
        assert_eq!(clean.searches().len(), 1);
        assert_eq!(clean.favorites().len(), 1);
        assert_eq!(clean.get_favorite("fav-0001").unwrap().alias.as_deref(), Some("甲"));
    }

    #[test]
    fn valid_json_with_bad_entries_is_sanitized_with_warnings() {
        let root = tmp("sanitize-searches");
        let raw = r#"{
 "version": 1,
 "next_id": 2,
 "extra": "ignored",
 "searches": [
  {"id":"ss-0005","name":" 甲 ","query":{"text":"one"}},
  {"id":"ss-0005","name":"重复ID","query":{"text":"two"}},
  {"id":"","name":"空ID","query":{"text":"three"}},
  {"id":"ss-0008","name":"甲","query":{"text":"four"}},
  {"id":"ss-0009","name":"重复条件","query":{"text":"one"}},
  {"id":"ss-0010","name":"","query":{"text":"five"}},
  {"id":"ss-0011","name":"空查询","query":{"text":"   "}},
  {"id":"ss-0012","name":"缺查询"},
  {"id":"ss-0013","name":"非法范围","query":{"text":"six","scope":{"File":"../x.md"}}},
  {"id":"ss-0014","name":"好条目","query":{"text":"json 正常","scope":{"File":"./a\\b.md"},"limit":7}},
  {"id":123,"name":"类型不对","query":{"text":"seven"}}
 ]
}"#;
        let bytes = raw.as_bytes();
        write_raw(&root, SAVED_SEARCHES_FILE, bytes);
        let st = SavedStore::load(&root);
        assert!(st.searches_damaged() && st.is_damaged());
        let kept: Vec<&str> = st.searches().searches.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(kept, vec!["ss-0005", "ss-0014"]);
        let a = st.get_search("ss-0005").unwrap();
        assert_eq!(a.name, "甲", "名字被 trim");
        assert_eq!(a.query, q("one"));
        let b = st.get_search("ss-0014").unwrap();
        assert_eq!(b.name, "好条目");
        assert_eq!(b.query.scope, Scope::File("a/b.md".into()), "范围路径被规范化");
        assert_eq!(b.query.limit, 7);
        assert_eq!(st.searches().next_id, 15, "next_id 至少为最大序号 + 1");
        let w = st.search_warnings();
        assert_eq!(w.iter().filter(|x| matches!(x, SavedWarning::InvalidEntry { .. })).count(), 6, "{w:?}");
        assert_eq!(w.iter().filter(|x| matches!(x, SavedWarning::DuplicateId { index: 1, id } if id == "ss-0005")).count(), 1);
        assert_eq!(w.iter().filter(|x| matches!(x, SavedWarning::DuplicateName { index: 3, .. })).count(), 1);
        assert_eq!(w.iter().filter(|x| matches!(x, SavedWarning::DuplicateQuery { index: 4, existing_id } if existing_id == "ss-0005")).count(), 1);
        assert_eq!(w.len(), 9);
        assert!(!SavedWarning::DuplicateQuery { index: 4, existing_id: "ss-0005".into() }.describe(true).is_empty());

        // 保存：先备份原文件，再写规范化后的两条；之后分配 ID 不撞号
        let mut st = st;
        let c = st.add_search("新搜索", &q("seven")).unwrap();
        assert_eq!(c.id, "ss-0015");
        assert_eq!(fs::read(searches_backup_path(&root)).unwrap(), bytes.to_vec());
        assert!(!st.is_damaged() && st.warnings().is_empty());
        let st2 = SavedStore::load(&root);
        assert!(st2.warnings().is_empty() && !st2.is_damaged());
        assert_eq!(st2.searches().len(), 3);
        assert_eq!(st2.searches().next_id, 16);

        // ---- favorites ----
        let root2 = tmp("sanitize-favorites");
        put(&root2, "a/b.md", "正文");
        let rawf = r#"{
 "version": 1,
 "favorites": [
  {"id":"fav-0003","path":"./a\\b.md","alias":"  别名  ","added_at_ms":10},
  {"id":"fav-0003","path":"c.md"},
  {"id":"fav-0004","path":"a/b.md"},
  {"id":"fav-0005","path":"../escape.md"},
  {"id":"fav-0006","path":".orditex/x.md"},
  {"id":"fav-0007","path":"ok.md","alias":"x\ny"},
  {"id":"fav-0008","path":"empty-alias.md","alias":"   "}
 ]
}"#;
        let fb = rawf.as_bytes();
        write_raw(&root2, FAVORITES_FILE, fb);
        let mut stf = SavedStore::load(&root2);
        assert!(stf.favorites_damaged());
        let kept: Vec<&str> = stf.favorites().favorites.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(kept, vec!["fav-0003", "fav-0007", "fav-0008"]);
        let f = stf.get_favorite("fav-0003").unwrap();
        assert_eq!(f.path, "a/b.md");
        assert_eq!(f.alias.as_deref(), Some("别名"));
        assert_eq!(f.added_at_ms, 10);
        assert_eq!(stf.get_favorite("fav-0007").unwrap().alias, None, "控制字符别名被忽略，条目保留");
        assert_eq!(stf.get_favorite("fav-0008").unwrap().alias, None, "纯空白别名规范化为 None");
        assert_eq!(stf.favorites().next_id, 9);
        let w = stf.favorite_warnings();
        assert_eq!(w.len(), 5, "{w:?}");
        assert!(w.iter().any(|x| matches!(x, SavedWarning::DuplicateId { index: 1, id } if id == "fav-0003")));
        assert!(w.iter().any(|x| matches!(x, SavedWarning::DuplicatePath { index: 2, path } if path == "a/b.md")));
        assert!(w.iter().any(|x| matches!(x, SavedWarning::InvalidEntry { index: 3, .. })));
        assert!(w.iter().any(|x| matches!(x, SavedWarning::InvalidEntry { index: 4, .. })));
        assert!(w.iter().any(|x| matches!(x, SavedWarning::InvalidAlias { index: 5, id, .. } if id == "fav-0007")));
        assert!(matches!(w.last(), Some(SavedWarning::InvalidAlias { index: 5, .. })), "警告按遇到的顺序");
        // 保存后：备份原文件，新 ID 不撞号，仅保留的条目里真实的那个解析 Ok，其余悬空但保留
        put(&root2, "new.md", "新文件");
        let added = stf.add_favorite("new.md", None).unwrap();
        assert_eq!(added.favorite.id, "fav-0009");
        assert_eq!(fs::read(favorites_backup_path(&root2)).unwrap(), fb.to_vec());
        assert!(!stf.favorites_damaged() && stf.favorite_warnings().is_empty());
        let stf2 = SavedStore::load(&root2);
        assert!(stf2.warnings().is_empty() && !stf2.is_damaged());
        assert_eq!(stf2.favorites().len(), 4);
        assert_eq!(stf2.resolve_favorite("fav-0003").unwrap().state, FavoriteState::Ok);
        assert_eq!(stf2.resolve_favorite("fav-0007").unwrap().state, FavoriteState::Dangling);
    }

    // ------------------------------------------------------------ 外部变更 / 失败注入 / 摘要 / 集成

    #[test]
    fn refresh_detects_external_changes_and_writes_merge_instead_of_clobbering() {
        let root = tmp("refresh");
        let mut a = SavedStore::load(&root);
        let mut b = SavedStore::load(&root);
        assert_eq!(a.refresh(), RefreshReport::default(), "两边都空 → 无变化");
        let a1 = a.add_search("A1", &q("alpha")).unwrap();
        let rep = b.refresh();
        assert!(rep.searches_reloaded && !rep.favorites_reloaded && rep.any());
        assert_eq!(b.searches().searches, vec![a1.clone()]);
        assert!(!b.refresh().any(), "内容指纹未变 → 不重复加载");

        // b 在旧快照上写入，但写前先对齐磁盘：A1 不能被覆盖
        let b1 = b.add_search("B1", &q("beta")).unwrap();
        assert_eq!(b1.id, "ss-0002");
        let seen = SavedStore::load(&root);
        assert_eq!(seen.searches().searches.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["ss-0001", "ss-0002"]);
        let rep = a.refresh();
        assert!(rep.searches_reloaded);
        assert_eq!(a.searches().len(), 2);
        // a 在旧快照上继续改：先重读（含 B1），再追加 → 三条
        let a2 = a.add_search("A2", &q("gamma")).unwrap();
        assert_eq!(a2.id, "ss-0003");
        assert_eq!(SavedStore::load(&root).searches().len(), 3);

        // 外部直接写文件（模拟另一个工具/CLI）：refresh 能发现并按磁盘为准
        let mut ext = SavedSearches::new();
        ext.add("外部写入", &q("外部"), 1).unwrap();
        fs::write(saved_searches_path(&root), ext.to_json()).unwrap();
        let rep = b.refresh();
        assert!(rep.searches_reloaded);
        assert_eq!(b.searches().searches.len(), 1);
        assert_eq!(b.searches().searches[0].name, "外部写入");

        // 外部把文件改坏：refresh 报损坏 + 警告，不清空磁盘；下一次写入先备份坏文件再重建
        fs::write(saved_searches_path(&root), b"{ broken").unwrap();
        let rep = b.refresh();
        assert!(rep.searches_reloaded);
        assert!(b.searches().is_empty() && b.searches_damaged());
        assert!(matches!(b.warnings().as_slice(), [SavedWarning::BadJson(_)]));
        b.add_search("重建", &q("重建")).unwrap();
        assert_eq!(fs::read(searches_backup_path(&root)).unwrap(), b"{ broken".to_vec());
        assert!(!SavedStore::load(&root).is_damaged());

        // 收藏文件的指纹独立
        put(&root, "a.md", "正文");
        let mut c = SavedStore::load(&root);
        let f = a.add_favorite("a.md", Some("甲")).unwrap().favorite;
        let rep = c.refresh();
        assert!(rep.favorites_reloaded && !rep.searches_reloaded);
        assert_eq!(c.get_favorite(&f.id).unwrap().alias.as_deref(), Some("甲"));
        assert!(!c.refresh().any());
        // c 拿着旧的搜索快照写收藏：不应把外部搜索文件重写
        let search_before = fs::read(saved_searches_path(&root)).unwrap();
        c.remove_favorite(&f.id).unwrap();
        assert_eq!(fs::read(saved_searches_path(&root)).unwrap(), search_before, "写收藏不碰搜索文件");
        // reload() 无条件重读磁盘当前内容
        a.reload();
        assert_eq!(a.searches().searches.len(), 1);
        assert_eq!(a.searches().searches[0].name, "重建");
        assert!(a.favorites().is_empty(), "reload 连收藏一起重读（c 已删掉那条，磁盘为空）");
    }

    #[test]
    fn write_failure_rolls_back_memory_and_leaves_no_temp_files() {
        // 搜索：目标路径被目录占着 → write_atomic 拒绝
        let root = tmp("fail-search");
        fs::create_dir_all(saved_dir(&root).join(SAVED_SEARCHES_FILE)).unwrap();
        let mut st = SavedStore::load(&root);
        assert!(st.searches_damaged());
        let err = st.add_search("会失败", &q("x")).unwrap_err();
        assert!(matches!(err, SavedError::Io { .. }), "{err:?}");
        assert!(err.explain(true).contains("写入失败"));
        assert!(st.searches().is_empty(), "写失败 → 内存回滚");
        assert!(st.searches_damaged(), "仍标记坏文件，下次写入还会先尝试备份/重建");
        let leftovers: Vec<String> = fs::read_dir(saved_dir(&root))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp") || n.ends_with(".bak"))
            .collect();
        assert!(leftovers.is_empty(), "没有残留临时文件/假备份: {leftovers:?}");

        // 收藏：同一手法
        let root2 = tmp("fail-favorite");
        put(&root2, "a.md", "正文");
        fs::create_dir_all(saved_dir(&root2).join(FAVORITES_FILE)).unwrap();
        let mut st2 = SavedStore::load(&root2);
        let err = st2.add_favorite("a.md", Some("甲")).unwrap_err();
        assert!(matches!(err, SavedError::Io { .. }), "{err:?}");
        assert!(st2.favorites().is_empty());
        assert!(st2.favorites_damaged());
        assert!(!saved_searches_path(&root2).exists());
        // 目录不能当文件读：load 不 panic、有警告
        let w: Vec<_> = st2.warnings();
        assert!(matches!(w.as_slice(), [SavedWarning::Unreadable(_)]), "{w:?}");
    }

    #[test]
    fn summary_is_serializable_and_matches_inspect() {
        let root = tmp("summary");
        put(&root, "a.md", "序章");
        put(&root, "b.md", "正文");
        let mut st = SavedStore::load(&root);
        let s1 = st.add_search("旧桥", &q("旧桥")).unwrap();
        let s2 = st.add_search("单篇·缺", &q("迷雾").with_scope(Scope::File("lost.md".into()))).unwrap();
        let s3 = st.add_search("单篇·在", &q("序章").with_scope(Scope::File("a.md".into()))).unwrap();
        let f1 = st.add_favorite("a.md", Some("开头")).unwrap().favorite;
        let f2 = st.add_favorite("b.md", None).unwrap().favorite;
        fs::remove_file(root.join("b.md")).unwrap();

        let sum = st.summary();
        assert_eq!(sum.searches.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec![s1.id.as_str(), s2.id.as_str(), s3.id.as_str()]);
        assert_eq!(sum.favorites.len(), 2);
        assert_eq!(sum.favorites[0].state, FavoriteState::Ok);
        assert_eq!(sum.favorites[0].display_name, "开头");
        assert_eq!(sum.favorites[0].abs_path.as_deref(), Some(root.join("a.md").as_path()));
        assert_eq!(sum.favorites[1].state, FavoriteState::Dangling);
        assert_eq!(sum.favorites[1].display_name, "b");
        assert_eq!(sum.issues.len(), 2, "单篇范围 lost.md + 悬空收藏 b.md");
        assert!(!sum.damaged);
        assert!(sum.warnings.is_empty());

        let json = st.summary_json();
        assert!(json.ends_with("\n"));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["searches"][0]["id"], "ss-0001");
        assert_eq!(v["searches"][1]["query"]["scope"], serde_json::json!({"File":"lost.md"}));
        assert_eq!(v["favorites"][0]["state"], "ok");
        assert_eq!(v["favorites"][1]["state"], "dangling");
        assert!(v["favorites"][0].get("abs_path").is_none(), "绝对路径不序列化");
        assert_eq!(v["issues"][0]["kind"], "search_scope");
        assert_eq!(v["issues"][0]["state"], "dangling");
        assert_eq!(v["issues"][0]["id"], s2.id);
        assert_eq!(v["issues"][1]["kind"], "favorite");
        assert_eq!(v["issues"][1]["id"], f2.id);
        assert_eq!(v["damaged"], false);
        assert_eq!(v["warnings"], serde_json::json!([]));

        // 坏文件时摘要体现 damaged 与警告
        fs::write(saved_searches_path(&root), b"not-json").unwrap();
        let bad = SavedStore::load(&root);
        let sum = bad.summary();
        assert!(sum.damaged);
        assert_eq!(sum.warnings.len(), 1);
        assert_eq!(sum.searches.len(), 0);
        assert_eq!(sum.favorites.len(), 2, "坏搜索文件不影响收藏摘要");
        assert_eq!(f1.id, "fav-0001");
    }

    #[test]
    fn saved_search_criteria_drive_real_index_search() {
        let root = tmp("index-search");
        put(&root, "第一卷/第一章.md", "沈青禾走过旧桥。\n桥下有人喊：「旧桥塌了！」\n");
        put(&root, "第二章.md", "旧桥还在。\nOld Bridge is old.\n");
        put(&root, "a+b (notes).md", "literal a+b (notes) and a.*b here.\n");
        let idx = crate::Index::open(&root).unwrap();
        let mut st = SavedStore::load(&root);

        let plain = st.add_search("旧桥", &q("旧桥")).unwrap();
        let out = idx.search(&st.search_query(&plain.id).unwrap()).unwrap();
        assert_eq!(out.hits.len(), 3, "{:?}", out.hits.iter().map(|h| h.location()).collect::<Vec<_>>());
        let grouped = out.group_by_path();
        assert_eq!(grouped.iter().map(|(p, hs)| (*p, hs.len())).collect::<Vec<_>>(), vec![("第一卷/第一章.md", 2), ("第二章.md", 1)]);

        // 特殊字符按字面量匹配，不当正则
        let special = st.add_search("特殊字符", &q("a+b (notes)")).unwrap();
        let out = idx.search(&special.query.to_search_query()).unwrap();
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].path, "a+b (notes).md");
        assert_eq!(out.hits[0].matched(), Some("a+b (notes)"));
        let metachar = st.add_search("像正则", &q("a.*b")).unwrap();
        let out = idx.search(&metachar.query.to_search_query()).unwrap();
        assert_eq!(out.hits.len(), 1, "只有字面量 a.*b 命中；若当正则会多中别的行");
        assert_eq!(out.hits[0].path, "a+b (notes).md");

        // 大小写开关 / 单文件范围
        let cs = st.add_search("大小写", &q("Old").with_case_sensitive(true)).unwrap();
        assert_eq!(idx.search(&cs.query.to_search_query()).unwrap().hits.len(), 1);
        let ci = st.add_search("不区分大小写", &q("OLD")).unwrap();
        assert_eq!(idx.search(&ci.query.to_search_query()).unwrap().hits.len(), 1);
        let scoped = st.add_search("只搜第二章", &q("旧桥").with_scope(Scope::File("第二章.md".into()))).unwrap();
        let out = idx.search(&scoped.query.to_search_query()).unwrap();
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].path, "第二章.md");

        // 重开后保存的搜索仍能直接驱动搜索
        let st2 = SavedStore::load(&root);
        let out = idx.search(&st2.search_query(&metachar.id).unwrap()).unwrap();
        assert_eq!(out.hits.len(), 1);
        assert_eq!(st2.searches().len(), 6);
        assert!(!st2.is_damaged());
    }

    #[test]
    fn clear_favorites_persists_and_keeps_counter() {
        let root = tmp("clear-favs");
        put(&root, "a.md", "甲");
        let mut st = SavedStore::load(&root);
        st.add_favorite("a.md", None).unwrap();
        assert_eq!(st.clear_favorites().unwrap(), 1);
        assert!(st.favorites().is_empty());
        let v: serde_json::Value = serde_json::from_slice(&fs::read(favorites_path(&root)).unwrap()).unwrap();
        assert_eq!(v["favorites"], serde_json::json!([]));
        assert_eq!(v["next_id"], 2);
        let mut st2 = SavedStore::load(&root);
        assert!(st2.favorites().is_empty() && !st2.is_damaged());
        assert_eq!(st2.add_favorite("a.md", None).unwrap().favorite.id, "fav-0002");
        assert!(root.join("a.md").is_file(), "清空收藏不碰用户文档");
    }
}
