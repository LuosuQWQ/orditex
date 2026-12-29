//! # orditex-store — 存储层（P3）
//!
//! 规格书：`docs/contracts/03-磁盘格式.md`；错误码：`docs/contracts/04-错误码.md`。
//!
//! | 模块 | 职责 |
//! |---|---|
//! | [`atomic`] | 所有落盘的唯一出口：tmp → fsync → rename（含流式写） |
//! | [`project`] | `project.json` 读写、与磁盘扫描合并（补登记 / 缺失提示）、正文按原编码保存 |
//! | [`wal`] | 编辑日志：追加 / 重放 / 清理，>64 KiB 编辑改走整篇落盘 |
//! | [`snapshot`] | 快照创建 / 列表 / 恢复（恢复前自动再拍一份）/ 30 天保留策略 |
//! | [`trash`] | 回收站：删除进 `.orditex/trash/`（带原路径/时间/大小）、列表、恢复、永久删除、清空（F-24） |
//! | [`content`] | 统一不可变内容库：SHA-256 寻址、CDC 分块、LZ4 压缩与完整性校验（原语在 `orditex_core::blocks`） |
//! | [`timeline`] | 工程级版本历史：自动修订 / 自动大版本 / 手动快照 / 恢复保护点 |
//! | [`locks`] | `.orditex/locks/<slug>.lock`：`try_lock` / `release` / `steal_if_stale` |
//! | [`encoding`] | UTF-8 / UTF-8 BOM / UTF-16 LE+BE / GBK 检测与转换建议 |
//! | [`newline`] | CRLF / LF 多数派检测与保存时保持 |
//! | [`external`] | 撤销回干净态时是否要重新比一次磁盘（防止静默覆盖别人的改动） |
//! | [`onedrive`] | OneDrive 冲突副本识别与汇总提示 |
//! | [`clock`] | UTC 时间 / 快照 id / 公历日换算（无第三方日期库） |
//! | [`lz4`] | 纯 Rust LZ4 block 编解码（快照兼容校验 / 兜底解码） |
//! | [`util`] | 路径规范化、错误映射、内容哈希、字数统计 |
//!
//! 约定：
//! - **禁止** `std::fs::write` 直接覆盖用户文件，一律走 [`atomic`]；
//! - 只读文件写入返回 `PermissionDenied(5)`，不静默失败；
//! - 快照压缩用纯 Rust 的 `lz4_flex`（zstd 需要 C 编译器，本机不可用），
//!   容器扩展名因此是 `.md.lz4` 而不是契约里写的 `.md.zst`。

pub mod atomic;
pub mod backup;
pub mod content;
pub mod clock;
pub mod encoding;
pub mod external;
pub mod health;
pub mod locks;
pub mod newline;
pub mod onedrive;
pub mod project;
pub mod replace;
pub mod snapshot;
pub mod standalone;
pub mod stats;
pub mod timeline;
pub mod trash;
pub mod util;
pub mod wal;

pub use atomic::{append_sync, remove_file, write_atomic, write_atomic_str, write_atomic_stream};
pub use backup::{backup_zip, import_project, BackupOptions, BackupReport, ImportOptions, ImportReport};
pub use clock::{rfc3339, snapshot_id, snapshot_day};
pub use encoding::{decode, detect, detect_file, EncodingAction, EncodingReport, TextEncoding};
pub use external::needs_recheck;
pub use health::{check_project, fix_project, fix_project_with, FixOptions, FixReceipt, FixReport, FixStatus, HealthItem, HealthReport, Severity};
pub use locks::{is_stale, pid_alive, DocLock, LockInfo, LockManager, DEFAULT_STALE_AFTER};
pub use newline::{NewlineStyle, DEFAULT_NEWLINE};
pub use onedrive::OneDriveConflict;
pub use project::{
    ArchiveRestore, DocText, MetaPatch, Project, ScanReport, GITIGNORE_LINES, ORDITEX_DIR, MANIFEST_FILE,
};
/// F-22：文档元数据类型（定义在 `orditex_core::layout`，这里转一手方便 `orditex_store::DocStatus`）。
pub use orditex_core::layout::{parse_keywords, DocStatus};

pub use replace::{
    apply_replace, compile_query, preview_replace, rollback_replace, FileHits, FileSelection,
    ReplacedFile, ReplaceHit, ReplacePreview, ReplaceQuery, ReplaceReport, ReplaceSelection,
    ReplaceWarning, RollbackFailure, RollbackReport,
    SafetySnapshot, CONTEXT_SIDE_CHARS, MATCH_PREVIEW_CHARS, REPLACE_LABEL, ROLLBACK_LABEL,
};

pub use snapshot::{
    prune, PruneReport, RestoreOutcome, SnapshotStore, KEEP_DAYS, RESTORE_LABEL, SNAPSHOT_EXT,
};
pub use trash::{
    EmptyReport, RestoreOptions, TrashEntry, TrashKind, TrashRestoreReport, TrashState, TrashStore,
};
pub use stats::{
    DayStat, DocStat, StatsData, StatsGoals, StatsStore, StatsSummary, STATS_FILE_REL, STATS_VERSION,
};
pub use util::{count_words, fnv1a64, fnv1a64_update, join_rel, normalize_rel, remove_dir_all_force};
pub use wal::{Replay, Wal, WalAppend, WalRecovery, WAL_INLINE_LIMIT};

/// 存储层实现版本（不是磁盘格式版本；磁盘格式见 `orditex_core::layout::LAYOUT_VERSION`）。
pub const STORE_VERSION: u32 = 1;

pub use content::{ContentStore,split_blocks,BlobRef,BLOCK_MIN,BLOCK_MAX};
pub use timeline::{HistoryStore,TimelineStore,TimelinePolicy,TimelineUsage};
