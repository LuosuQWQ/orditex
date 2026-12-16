//! # orditex-index — 索引与搜索（P4）
//!
//! 规格书：`agents/P4-索引与搜索.md`；契约：[`docs/contracts/02-缓冲区接口.md`] §5（ChangeSet 是
//! 增量更新的唯一载体）、`docs/contracts/03-磁盘格式.md` §1（`.orditex/` 下的东西都可删可重建）。
//!
//! | 模块 | 职责 |
//! |---|---|
//! | [`index`] | [`Index`]：加载 / 增量 / 搜索 / 一致性检查 / 重建 |
//! | [`query`] | 搜索面板数据源：[`SearchQuery`] / [`SearchHit`] / [`SearchOutcome`] / [`Scope`] |
//! | [`matcher`] | 子串匹配（中英混排）、行列换算、命中片段与高亮区间 |
//! | [`gram`] | 归一化与二元组（bigram）+ 采样 |
//! | [`persist`] | `.orditex/index/` 的落盘格式（版本号 + 校验和 + LZ4） |
//! | [`scan`] | 扫盘找正文、编码探测（复用 `orditex-store`） |
//! | [`mentions`] | F-27 人物与设定提及表：用户指定的名字/词 → 次数与位置（字面量、无 wiki 语法） |
//! | [saved] | F-30 保存的搜索 / 收藏文档：.orditex/saved-searches.json + .orditex/favorites.json 的模型、校验、原子写与解析 |
//!
//! ## 检索模型（自研倒排，没有 tantivy / lucene / 分词库）
//!
//! 1. **入索引的键是「相邻字符二元组」**，不是词。`中文abc中文` 会产生
//!    `中文 / 文a / ab / bc / c中 / 中文` 六个键——跨中英边界的键也在里面，
//!    所以 `bc中` 这种混排子串照样能被筛出来。
//! 2. **命中判定始终是逐字子串匹配**（[`matcher::find_all`]）。倒排只负责把候选文档从
//!    全库缩到几篇，``分词''不参与正确性判定——因此不存在分词错误导致的漏命中。
//! 3. **二元组按 hash 采样**（默认 1/2，见 [`gram::SAMPLE_MASK`]）：只有采样到的键进倒排。
//!    这不影响召回：命中文档含有查询的全部相邻字符对，因此必然出现在它命中的每条采样链里。
//! 4. 检索时取最短的几条链（[`MAX_FILTER_LISTS`]）做交集：链越多，二分查找的开销越接近全表扫。
//!
//! ## 增量
//!
//! [`Index::apply_change_with_buffer`] / [`Index::apply_change`] 只重算**这一篇**：
//! 采样二元组集合做一次有序 diff，只增删真正变了的倒排项（`postings_add` / `postings_remove`），
//! 代价 ≈ O(该文档字符数)，与全库规模无关。
//!
//! ## 落盘格式（自定，`.orditex/index/`）
//!
//! ```text
//! .orditex/index/
//!   head.json          { magic, format, generation, base, deltas[], docs, chars, saved_at }
//!   base-000007.idx    magic "LIDXBASE" | u32 format | u32 flags | u64 原始长度 | u64 FNV-1a 校验 | u64 压缩长度 | LZ4 负载
//!                      负载 = u32 文档数 + (path, mtime_ms, size, hash, chars, words, text)*
//!   delta-000007.log   逐条 [u32 body_len][body][u64 crc]；body = 0 后跟 DocRecord，或 1 后跟路径
//! ```
//!
//! - **只有正文进磁盘，倒排不落盘**：打开时从正文重建倒排（10 万篇 ≈ 亚秒级）。
//!   这样增量段对任一时刻都自洽，也不会出现「倒排与正文对不上」的坏状态。
//! - 写序：`base 原子写` → `head.json 原子写` → 删老段。任何时候断电，老 head 都指向自洽的旧代。
//! - 增量段逐条带校验和，尾部撕裂（写一半被杀）能被识别：丢弃撕裂尾 + 对一次盘，不重建。
//! - 任何校验失败（magic / 版本 / 校验和 / LZ4 / JSON）→ **全量重建**，绝不静默返回空结果。
//!
//! ## 已知取舍（诚实清单）
//!
//! - **索引体积 ≈ 正文的 45–65%**（LZ4 压缩后的正文）。`agents/P4-索引与搜索.md` 里
//!   「索引体积 ≤ 内容 30%」的目标**没达到**：要做到必须只落倒排、不落正文，
//!   代价是每次搜索都要回盘读候选文件（1 万命中会变成上万次 open/read，50ms 预算守不住）。
//!   这里选了「搜索快、磁盘大」。
//! - 1–2 个字符的查询无法用二元组筛选（没有二元组），退化为全库逐字扫描；
//!   3 个字符以上才有 1~n 条候选过滤键。
//! - 单篇更新是 O(这篇的字符数)：1MB 的文档改一个字 ≈ 数毫秒；常规 1~10KB 文档 ≈ 数微秒。
//! - 不做词干化 / 同义词 / 拼音首字母；不做正则（契约里 `search` 的 regex 选项由 P6 面板层拼，
//!   本 crate 只提供子串 + 大小写 + 全词 + 范围）。
//! - 不做跨进程写锁：索引可重建，两个进程同时写只会互相触发重建。

pub mod gram;
pub mod index;
pub mod matcher;
pub mod mentions;
pub mod persist;
pub mod query;
pub mod saved;
pub mod scan;

pub use index::{
    ApplyOutcome, Index, IndexOptions, IndexStats, OpenReport, RebuildReason, RebuildStats, SyncMode,
    SyncReport, DEFAULT_MAX_DOC_BYTES, MAX_FILTER_LISTS,
};
pub use mentions::{
    index_mentions, load_terms, mentions_path, sanitize_terms, save_terms, scan_project_mentions,
    snippet_at, terms_to_json, validate_term, FileMentions, MentionDoc, MentionIndex, MentionOptions,
    MentionsFile, Occurrence, ProjectScan, ScanWarning, Snippet, TermError, TermMentions, TermsLoad,
    TermsWarning, MENTIONS_FILE, MENTIONS_VERSION, SNIPPET_MAX_CHARS,
};
pub use persist::{DocRecord, Head, FORMAT_VERSION, INDEX_DIR};
pub use query::{Scope, SearchHit, SearchOutcome, SearchQuery, DEFAULT_LIMIT, PREVIEW_MAX_CHARS};
pub use saved::{
    favorites_backup_path, favorites_path, normalize_alias, resolve_favorite, saved_dir, saved_searches_path,
    searches_backup_path, validate_favorite_path, validate_name, validate_query, validate_rel_path, warnings_text,
    EntryState, FavoriteAdd, FavoriteDoc, FavoriteResolved, FavoriteState, FileStamp, IssueKind, Loaded,
    RefreshReport, SavedError, SavedFavorites, SavedQuery, SavedSearch, SavedSearches, SavedSort, SavedStore,
    SavedSummary, SavedWarning, ToggleOutcome, WorkspaceIssue, FAVORITES_FILE, FAVORITE_ID_PREFIX,
    MAX_ALIAS_CHARS, MAX_FAVORITES, MAX_NAME_CHARS, MAX_QUERY_CHARS, MAX_QUERY_LIMIT, MAX_SAVED_SEARCHES,
    SAVED_SEARCHES_FILE, SAVED_VERSION, SEARCH_ID_PREFIX,
};

/// 索引实现版本（不是落盘格式版本；落盘格式见 [`FORMAT_VERSION`]）。
pub const INDEX_VERSION: u32 = 1;

