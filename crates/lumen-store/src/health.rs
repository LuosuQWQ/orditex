//! F-28 工程体检与「一键安全修复」。
//!
//! 设计原则：
//! - **扫描只读**：`check_project` 不写盘、不改任何稿件；只调用 `Project::open` 的内存合并结果。
//! - **能证明安全的才自动修**：失效锁（持有进程已死 / pid 被复用）、过期的接管令牌、空的 WAL、
//!   没有对应 WAL 的水印、`.lumen` 里由已退出进程留下的原子写临时文件。
//! - **拿不准的一律只报告**：缺失文档、冲突副本、有内容的孤儿 WAL、仍由活进程持有的锁、
//!   任何损坏/孤儿快照、稿件旁的临时文件——只给建议，不删除。
//! - 修复不做「按旧清单盲删」：每一项在动手前都按当前磁盘状态**重新判定**一次，
//!   状态变了就记为 `skipped`（不删），失败记 `failed` 并继续其余项（部分失败如实返回）。
//!
//! 公共入口：[`check_project`]、[`fix_project`]、[`fix_project_with`]。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use lumen_core::layout::{doc_slug, ManifestNode, NodeKind, ProjectManifest, SnapshotMeta, WalRecord};
use lumen_core::{LumenError, Result};
use serde::Serialize;
use walkdir::WalkDir;

use crate::clock;
use crate::locks::{self, LockInfo, DEFAULT_STALE_AFTER};
use crate::onedrive;
use crate::project::{self, Project};
use crate::snapshot::{SnapshotStore, LEGACY_ZSTD_EXT, SNAPSHOT_EXT};
use crate::util::{join_rel, normalize_rel};

/// 修复动作名（[`HealthItem::fix_action`] / [`FixReceipt::action`]）。
pub const FIX_DELETE_STALE_LOCK: &str = "delete_stale_lock";
pub const FIX_DELETE_STALE_CLAIM: &str = "delete_stale_claim";
pub const FIX_DELETE_EMPTY_WAL: &str = "delete_empty_wal";
pub const FIX_DELETE_ORPHAN_WATERMARK: &str = "delete_orphan_watermark";
pub const FIX_DELETE_STALE_TEMP: &str = "delete_stale_temp";

// ---------------------------------------------------------------- 结果类型

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// 真实的不一致 / 损坏，可能导致丢稿或打不开。
    Error,
    /// 需要人看一眼，但不一定坏了。
    Warning,
    /// 提示 / 可顺手清理的残留。
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
    pub fn label_cn(self) -> &'static str {
        match self {
            Severity::Error => "错误",
            Severity::Warning => "警告",
            Severity::Info => "提示",
        }
    }
}

/// 体检发现的一项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthItem {
    pub severity: Severity,
    /// 机器可读的稳定代码（如 `doc.missing` / `lock.stale`）。
    pub code: &'static str,
    /// 给人看的一句话说明。
    pub message: String,
    /// 相对工程根的路径（`/` 分隔）；没有具体路径时为空串。
    pub path: String,
    /// 相关文档（相对路径，若适用）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    /// 是否属于「可证明安全、允许一键自动修复」的项。
    pub fixable: bool,
    /// 修复动作名；不可自动修复时为 null。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix_action: Option<&'static str>,
    /// 建议用户怎么做（可自动修复的项也写明会做什么）。
    pub advice: String,
}

/// 一次工程体检的完整结果（可直接序列化给 GUI / CLI `--json`）。
#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    pub root: String,
    pub generated_at: String,
    pub items: Vec<HealthItem>,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    /// 可安全自动修复的项数。
    pub fixable_count: usize,
    /// 没有 error 级发现（warning / info 不影响）。
    pub healthy: bool,
    /// 一条问题都没有。
    pub clean: bool,
    pub summary: String,
}

impl HealthReport {
    fn finish(root: &Path, now: SystemTime, mut items: Vec<HealthItem>) -> Self {
        items.sort_by(|a, b| {
            (a.severity, a.code, a.path.as_str(), a.message.as_str())
                .cmp(&(b.severity, b.code, b.path.as_str(), b.message.as_str()))
        });
        let error_count = items.iter().filter(|i| i.severity == Severity::Error).count();
        let warning_count = items.iter().filter(|i| i.severity == Severity::Warning).count();
        let info_count = items.iter().filter(|i| i.severity == Severity::Info).count();
        let fixable_count = items.iter().filter(|i| i.fixable).count();
        let healthy = error_count == 0;
        let clean = items.is_empty();
        let summary = if clean {
            "工程体检通过：没有发现任何问题".to_string()
        } else {
            format!(
                "发现 {} 项：错误 {} · 警告 {} · 提示 {}（其中 {} 项可安全修复）",
                items.len(),
                error_count,
                warning_count,
                info_count,
                fixable_count
            )
        };
        Self {
            root: root.display().to_string(),
            generated_at: clock::rfc3339(now),
            items,
            error_count,
            warning_count,
            info_count,
            fixable_count,
            healthy,
            clean,
            summary,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FixStatus {
    /// 已实际删除。
    Applied,
    /// `--dry-run`：本应删除，但没动盘。
    WouldApply,
    /// 状态在扫描后变化，为安全起见没有删。
    Skipped,
    /// 删除失败（原因在 message 里）。
    Failed,
}

impl FixStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FixStatus::Applied => "applied",
            FixStatus::WouldApply => "would_apply",
            FixStatus::Skipped => "skipped",
            FixStatus::Failed => "failed",
        }
    }
    pub fn label_cn(self) -> &'static str {
        match self {
            FixStatus::Applied => "已修复",
            FixStatus::WouldApply => "将修复",
            FixStatus::Skipped => "已跳过",
            FixStatus::Failed => "失败",
        }
    }
}

/// 每一项修复动作的回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FixReceipt {
    pub code: &'static str,
    pub action: &'static str,
    /// 被处理对象的相对路径。
    pub path: String,
    pub status: FixStatus,
    pub message: String,
    /// 释放的字节数（`Applied` / `WouldApply` 时为该文件大小）。
    pub bytes_freed: u64,
}

#[derive(Debug, Clone, Default)]
pub struct FixOptions {
    /// 只预演、不删任何东西。
    pub dry_run: bool,
}

/// 一次 `health.fix` 的结果。
#[derive(Debug, Clone, Serialize)]
pub struct FixReport {
    pub root: String,
    pub dry_run: bool,
    pub receipts: Vec<FixReceipt>,
    pub applied: usize,
    pub would_apply: usize,
    pub skipped: usize,
    pub failed: usize,
    /// 实际释放的字节数（`dry_run` 时恒为 0）。
    pub bytes_freed: u64,
    /// 修复后重新体检的结果（`dry_run` 时与修复前相同）。
    pub after: HealthReport,
    /// 修复后不再剩下任何可自动修复项。
    pub all_fixable_done: bool,
    pub summary: String,
}

// ---------------------------------------------------------------- 入口

/// 给工程做一次只读体检。`root` 不是目录 → `NotFound`；其余问题一律进 `items`，不报错。
pub fn check_project(root: impl AsRef<Path>) -> Result<HealthReport> {
    let raw = root.as_ref();
    if !raw.is_dir() {
        return Err(LumenError::not_found(format!("工程目录不存在: {}", raw.display())));
    }
    let root = std::path::absolute(raw).unwrap_or_else(|_| raw.to_path_buf());
    let now = clock::now();
    let mut items: Vec<HealthItem> = Vec::new();

    // 1) manifest
    let manifest_file = project::manifest_path(&root);
    let mut manifest_docs: BTreeSet<String> = BTreeSet::new();
    let mut manifest_ok = false;
    if !manifest_file.is_file() {
        items.push(HealthItem {
            severity: Severity::Error,
            code: "manifest.missing",
            message: "缺少 .lumen/project.json：这要么不是 lumen 工程，要么工程清单丢了".to_string(),
            path: ".lumen/project.json".to_string(),
            doc: None,
            fixable: false,
            fix_action: None,
            advice: "确认目录没选错；若清单丢失，可从备份 zip 或历史副本里找回 project.json，或用 `lumen-lum proj.new` 新建工程。".to_string(),
        });
    } else {
        match Project::open(&root) {
            Ok(p) => {
                manifest_ok = true;
                inspect_manifest(&root, p.manifest(), &mut manifest_docs, &mut items);
                for rel in &p.report().added {
                    items.push(HealthItem {
                        severity: Severity::Info,
                        code: "doc.unregistered",
                        message: format!("磁盘上有这份文档，但 manifest 还没登记：{rel}"),
                        path: rel.clone(),
                        doc: Some(rel.clone()),
                        fixable: false,
                        fix_action: None,
                        advice: "打开工程（或在编辑器里保存/同步）时会自动补登记，无需手工处理。".to_string(),
                    });
                }
            }
            Err(e) => {
                items.push(HealthItem {
                    severity: Severity::Error,
                    code: "manifest.corrupt",
                    message: format!("工程清单无法读取：{}", e.message),
                    path: ".lumen/project.json".to_string(),
                    doc: None,
                    fixable: false,
                    fix_action: None,
                    advice: "体检不自动重写清单（避免抹掉大纲/元数据）；请先备份 .lumen/project.json，再人工修复或从备份恢复。".to_string(),
                });
            }
        }
    }
    let _ = manifest_ok;

    let known = |doc: &str| -> bool {
        let d = normalize_rel(doc);
        if d.is_empty() {
            return false;
        }
        manifest_docs.contains(&d) || join_rel(&root, &d).map(|p| p.is_file()).unwrap_or(false)
    };

    inspect_conflicts(&root, &mut items);
    inspect_wal(&root, &known, &mut items);
    inspect_locks(&root, now, &mut items);
    inspect_snapshots(&root, &known, &mut items);
    inspect_temps(&root, &mut items);
    inspect_caches(&root, &mut items);

    Ok(HealthReport::finish(&root, now, items))
}

/// 一键修复所有「可证明安全」的项；不做任何只报告项。等价于 `fix_project_with(root, &FixOptions::default())`。
pub fn fix_project(root: impl AsRef<Path>) -> Result<FixReport> {
    fix_project_with(root, &FixOptions::default())
}

/// 带选项的安全修复。每个可修复项在动手前按当前磁盘状态重新判定；逐项回执；失败不静默。
pub fn fix_project_with(root: impl AsRef<Path>, opts: &FixOptions) -> Result<FixReport> {
    let before = check_project(root)?;
    let root_buf = PathBuf::from(&before.root);
    let mut receipts: Vec<FixReceipt> = Vec::new();
    for item in before.items.iter().filter(|i| i.fixable) {
        let Some(action) = item.fix_action else { continue };
        let receipt = apply_fix(&root_buf, item, action, opts.dry_run);
        receipts.push(receipt);
    }
    let applied = receipts.iter().filter(|r| r.status == FixStatus::Applied).count();
    let would_apply = receipts.iter().filter(|r| r.status == FixStatus::WouldApply).count();
    let skipped = receipts.iter().filter(|r| r.status == FixStatus::Skipped).count();
    let failed = receipts.iter().filter(|r| r.status == FixStatus::Failed).count();
    let bytes_freed: u64 = receipts
        .iter()
        .filter(|r| r.status == FixStatus::Applied)
        .map(|r| r.bytes_freed)
        .sum();
    let after = if opts.dry_run { before.clone() } else { check_project(&root_buf)? };
    let all_fixable_done = after.fixable_count == 0;
    let summary = if opts.dry_run {
        if receipts.is_empty() {
            "预演：没有可安全修复的项".to_string()
        } else {
            format!("预演：将修复 {} 项（失败 {}，跳过 {}），未改动任何文件", would_apply, failed, skipped)
        }
    } else if receipts.is_empty() {
        "没有可安全修复的项（其余问题只报告，不自动处理）".to_string()
    } else {
        format!(
            "已修复 {} 项（释放 {} 字节），失败 {} 项，跳过 {} 项；修复后仍有 {} 项发现（其中 {} 项可安全修复）",
            applied, bytes_freed, failed, skipped, after.items.len(), after.fixable_count
        )
    };
    Ok(FixReport {
        root: before.root.clone(),
        dry_run: opts.dry_run,
        receipts,
        applied,
        would_apply,
        skipped,
        failed,
        bytes_freed,
        after,
        all_fixable_done,
        summary,
    })
}

// ---------------------------------------------------------------- manifest

fn walk_nodes<'a>(nodes: &'a [ManifestNode], f: &mut dyn FnMut(&'a ManifestNode)) {
    for n in nodes {
        f(n);
        walk_nodes(&n.children, f);
    }
}

fn inspect_manifest(
    root: &Path,
    manifest: &ProjectManifest,
    manifest_docs: &mut BTreeSet<String>,
    items: &mut Vec<HealthItem>,
) {
    let mut unsafe_nodes: Vec<String> = Vec::new();
    let mut docs: Vec<String> = Vec::new();
    walk_nodes(&manifest.roots, &mut |n| {
        // 清单里的路径同样要过 join_rel：绝对路径 / `..` / `:` 一律当异常数据，不拿去碰磁盘
        match join_rel(root, &n.path) {
            Ok(_) => {
                if n.kind == NodeKind::Doc {
                    docs.push(normalize_rel(&n.path));
                }
            }
            Err(_) => unsafe_nodes.push(n.path.clone()),
        }
    });
    unsafe_nodes.sort();
    unsafe_nodes.dedup();
    for p in unsafe_nodes {
        items.push(HealthItem {
            severity: Severity::Error,
            code: "manifest.unsafe_path",
            message: format!("工程清单里有一条不安全的路径（绝对路径 / 包含 .. 或盘符）：{p:?}"),
            path: ".lumen/project.json".to_string(),
            doc: None,
            fixable: false,
            fix_action: None,
            advice: "体检不会按这种路径读写磁盘；请人工检查 project.json 里对应的节点（可能是手改或外部工具写坏）。".to_string(),
        });
    }
    docs.sort();
    docs.dedup();
    for rel in docs {
        manifest_docs.insert(rel.clone());
        let abs = match join_rel(root, &rel) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if !abs.is_file() {
            items.push(HealthItem {
                severity: Severity::Error,
                code: "doc.missing",
                message: format!("manifest 登记了「{rel}」，但磁盘上找不到这个文件"),
                path: rel.clone(),
                doc: Some(rel.clone()),
                fixable: false,
                fix_action: None,
                advice: "大纲节点仍被保留；请把文件找回原位置，或用回收站/快照/备份恢复；确认不要了可在编辑器里把该节点移出大纲。体检不会自动删节点或造空文件。".to_string(),
            });
        }
    }
}

// ---------------------------------------------------------------- 冲突副本

fn doc_ext(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rfind('.') {
        Some(i) if i > 0 => {
            let ext = name[i + 1..].to_ascii_lowercase();
            matches!(ext.as_str(), "md" | "markdown" | "txt")
        }
        _ => false,
    }
}

fn under_any(dir: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|d| dir == d.as_str() || dir.strip_prefix(d.as_str()).map_or(false, |r| r.starts_with('/')))
}

/// 与 manifest 扫描同一套跳过规则（SKIP_DIRS 任意层 + 顶层 out/ + compile.json 的 artifact_dirs）。
fn skip_scan_dir(name: &str, rel_lower: &str, artifact_dirs: &[String]) -> bool {
    if name.starts_with('.') || project::SKIP_DIRS.contains(&name) {
        return true;
    }
    if rel_lower == project::OUT_DIR {
        return true;
    }
    under_any(rel_lower, artifact_dirs)
}

fn rel_str(root: &Path, abs: &Path) -> String {
    let rel = abs.strip_prefix(root).unwrap_or(abs);
    normalize_rel(&rel.to_string_lossy())
}

fn inspect_conflicts(root: &Path, items: &mut Vec<HealthItem>) {
    let artifact_dirs = project::load_artifact_dirs(root);
    let walker = WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().is_dir() {
            let rel = rel_str(root, e.path()).to_lowercase();
            return !skip_scan_dir(&name, &rel, &artifact_dirs);
        }
        true
    });
    let mut found: Vec<String> = Vec::new();
    for entry in walker.flatten() {
        if entry.depth() == 0 || !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let rel = rel_str(root, entry.path());
        if !doc_ext(&rel) {
            continue;
        }
        if onedrive::is_conflict(&rel) {
            found.push(rel);
        }
    }
    found.sort();
    for rel in found {
        let original = onedrive::original_path(&rel).unwrap_or_default();
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "conflict.copy",
            message: format!(
                "发现疑似 OneDrive 冲突副本「{rel}」（推测原文件：{}）；它没有被当作正文登记，内容可能是一份保命稿",
                if original.is_empty() { "未知" } else { original.as_str() }
            ),
            path: rel.clone(),
            doc: if original.is_empty() { None } else { Some(original.clone()) },
            fixable: false,
            fix_action: None,
            advice: "体检不会自动删冲突副本（可能含另一份未同步的修改）。请打开两份对照，保留要的那份，再手动把另一份改名归档或删除。".to_string(),
        });
    }
}

// ---------------------------------------------------------------- WAL / 水印

fn inspect_wal(root: &Path, known: &dyn Fn(&str) -> bool, items: &mut Vec<HealthItem>) {
    let dir = root.join(project::LUMEN_DIR).join("wal");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut names: Vec<String> = Vec::new();
    for e in rd.flatten() {
        if let Ok(name) = e.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let abs = dir.join(&name);
        if !abs.is_file() {
            continue;
        }
        let rel = format!(".lumen/wal/{name}");
        if let Some(stem) = name.strip_suffix(".applied") {
            let wal_abs = dir.join(format!("{stem}.wal"));
            if !wal_abs.exists() {
                let size = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
                items.push(HealthItem {
                    severity: Severity::Info,
                    code: "wal.applied_orphan",
                    message: format!("WAL 水印「{name}」没有对应的 WAL 文件（保存完成后留下的缓存残留，{} 字节）", size),
                    path: rel,
                    doc: None,
                    fixable: true,
                    fix_action: Some(FIX_DELETE_ORPHAN_WATERMARK),
                    advice: "可一键安全清理：它只是「哪些编辑已落盘」的标记，没有对应 WAL 时不起任何作用。".to_string(),
                });
            }
            continue;
        }
        if !name.ends_with(".wal") {
            continue;
        }
        let bytes = match std::fs::read(&abs) {
            Ok(b) => b,
            Err(e) => {
                items.push(HealthItem {
                    severity: Severity::Warning,
                    code: "wal.unreadable",
                    message: format!("WAL 文件读不出来：{name}（{e}）"),
                    path: rel,
                    doc: None,
                    fixable: false,
                    fix_action: None,
                    advice: "可能是权限或被其它程序独占。请先确认没有写者，再重试体检；不要手工删除可能的未落盘编辑。".to_string(),
                });
                continue;
            }
        };
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            items.push(HealthItem {
                severity: Severity::Info,
                code: "wal.empty",
                message: format!("空的 WAL 文件「{name}」（{} 字节，没有任何待重放的编辑）", bytes.len()),
                path: rel,
                doc: None,
                fixable: true,
                fix_action: Some(FIX_DELETE_EMPTY_WAL),
                advice: "可一键安全清理：里面没有任何编辑记录。".to_string(),
            });
            continue;
        }
        // 逐行解析；只统计合法的 WalRecord 行（残尾行忽略）
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut valid_lines = 0usize;
        for line in bytes.split(|b| *b == b'\n') {
            if line.iter().all(|b| b.is_ascii_whitespace()) {
                continue;
            }
            if let Ok(r) = serde_json::from_slice::<WalRecord>(line) {
                valid_lines += 1;
                *counts.entry(normalize_rel(&r.doc)).or_insert(0) += 1;
            }
        }
        if valid_lines == 0 {
            items.push(HealthItem {
                severity: Severity::Warning,
                code: "wal.unreadable",
                message: format!("WAL 文件「{name}」解析不出任何完整的编辑记录（{} 字节，可能是写到一半的残尾）", bytes.len()),
                path: rel,
                doc: None,
                fixable: false,
                fix_action: None,
                advice: "里面有可能是没来得及落盘的文字，体检不自动删除。请先备份整个 .lumen/wal 目录，再确认是否需要人工抢救。".to_string(),
            });
            continue;
        }
        let mut has_known = false;
        for (doc, n) in &counts {
            if doc.is_empty() || !known(doc) {
                let shown = if doc.is_empty() { "（未记录文档）" } else { doc.as_str() };
                items.push(HealthItem {
                    severity: Severity::Warning,
                    code: "wal.orphan",
                    message: format!(
                        "孤儿 WAL「{name}」：里面有 {n} 条属于已不在工程中的文档「{shown}」的未落盘编辑（合计 {valid_lines} 条有效记录）"
                    ),
                    path: rel.clone(),
                    doc: if doc.is_empty() { None } else { Some(doc.clone()) },
                    fixable: false,
                    fix_action: None,
                    advice: "WAL 里可能还有没保存进正文的文字，体检不会自动删除。请先把该 .wal 文件复制到安全位置，确认不再需要后再手动删除；若能把原文档放回原位置，下次打开会自动重放。".to_string(),
                });
            } else {
                has_known = true;
            }
        }
        if has_known {
            let docs: Vec<String> = counts.iter().filter(|(d, _)| !d.is_empty() && known(d)).map(|(d, n)| format!("{d}（{n} 条）")).collect();
            items.push(HealthItem {
                severity: Severity::Info,
                code: "wal.pending",
                message: format!("WAL「{name}」里有待重放的未落盘编辑：{}", docs.join("、")),
                path: rel,
                doc: None,
                fixable: false,
                fix_action: None,
                advice: "不是故障：下次在编辑器里打开对应文档会自动重放；在那之前不要手工删这个 WAL。".to_string(),
            });
        }
    }
}

// ---------------------------------------------------------------- 锁

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockClass {
    /// 持有者已死 / pid 被复用 / 内容不可读 —— 锁不住任何活着的写者。
    Stale,
    /// 持有者仍活着且就是写锁的那个进程，但锁龄超过阈值。
    Overdue,
    /// 仍有效。
    Active,
}

fn classify_lock(info: &LockInfo, now: SystemTime) -> (LockClass, String) {
    if info.pid == 0 {
        return (LockClass::Stale, "锁文件内容为空或损坏，没有可用的持有者 pid（写锁的进程可能被强杀）".to_string());
    }
    if !locks::pid_alive(info.pid) {
        return (LockClass::Stale, format!("持有锁的进程（pid {}）已经不存在", info.pid));
    }
    let now_start = locks::process_start_time(info.pid);
    if let (Some(rec), Some(cur)) = (info.pid_start, now_start) {
        if rec != cur {
            return (LockClass::Stale, format!("pid {} 已被另一个更晚启动的进程复用，原持有者已不在", info.pid));
        }
    }
    if info.pid_start.is_none() {
        // 老版本写的锁没有 pid_start：锁写入时持有进程必须已经存在
        if let (Some(cur), Some(lock_ts)) = (now_start, clock::parse_rfc3339(&info.ts)) {
            if let Ok(unix) = lock_ts.duration_since(std::time::UNIX_EPOCH) {
                if cur > unix.as_secs() + 2 {
                    return (LockClass::Stale, format!("pid {} 是同号的新进程（比锁更晚启动），原持有者已不在", info.pid));
                }
            }
        }
    }
    match info.age(now) {
        Some(age) if age > DEFAULT_STALE_AFTER => (
            LockClass::Overdue,
            format!("持有锁的进程（pid {}）仍在运行，但锁已存在超过 {} 小时", info.pid, DEFAULT_STALE_AFTER.as_secs() / 3600),
        ),
        Some(_) => (LockClass::Active, "持有锁的进程仍在运行".to_string()),
        None => (
            LockClass::Overdue,
            format!("持有锁的进程（pid {}）仍在运行，但锁里的时间戳无法解析，不能按年龄判断", info.pid),
        ),
    }
}

fn parse_lock(bytes: &[u8]) -> Option<LockInfo> {
    serde_json::from_slice::<LockInfo>(bytes).ok()
}

fn inspect_locks(root: &Path, now: SystemTime, items: &mut Vec<HealthItem>) {
    let dir = root.join(project::LUMEN_DIR).join("locks");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut names: Vec<String> = Vec::new();
    for e in rd.flatten() {
        if let Ok(name) = e.file_name().into_string() {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let abs = dir.join(&name);
        if !abs.is_file() {
            continue;
        }
        let rel = format!(".lumen/locks/{name}");
        if let Some(_slug) = name.strip_suffix(".lock") {
            let bytes = std::fs::read(&abs).unwrap_or_default();
            let parsed = parse_lock(&bytes);
            let info = parsed.clone().unwrap_or(LockInfo {
                pid: 0,
                ts: String::new(),
                doc: String::new(),
                pid_start: None,
            });
            let (class, reason) = classify_lock(&info, now);
            match class {
                LockClass::Stale => {
                    let doc = if info.doc.is_empty() { None } else { Some(normalize_rel(&info.doc)) };
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "lock.stale",
                        message: format!("失效的文件锁「{name}」：{reason}；它挡不住任何写者，属于残留"),
                        path: rel,
                        doc,
                        fixable: true,
                        fix_action: Some(FIX_DELETE_STALE_LOCK),
                        advice: "可一键安全清理：持有者已不在，删除它不会影响任何正在写入的进程。".to_string(),
                    });
                }
                LockClass::Overdue => {
                    let doc = if info.doc.is_empty() { None } else { Some(normalize_rel(&info.doc)) };
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "lock.overdue",
                        message: format!("长时间未释放的锁「{name}」：{reason}；但它仍可能属于一个开着的写作会话"),
                        path: rel,
                        doc,
                        fixable: false,
                        fix_action: None,
                        advice: "为免打断仍在进行的写作，体检不自动清理。请确认那个进程确实不再编辑这篇文档（或先在那边执行 doc.close）后，再手动删除这把锁。".to_string(),
                    });
                }
                LockClass::Active => {}
            }
            continue;
        }
        if name.ends_with(".claim") {
            let age = std::fs::metadata(&abs).and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok());
            if let Some(age) = age {
                if age > locks::CLAIM_TTL {
                    items.push(HealthItem {
                        severity: Severity::Info,
                        code: "lock.claim_stale",
                        message: format!(
                            "接管锁时留下的临时令牌「{name}」已过期（{} 秒 > {} 秒），是崩溃残留",
                            age.as_secs(),
                            locks::CLAIM_TTL.as_secs()
                        ),
                        path: rel,
                        doc: None,
                        fixable: true,
                        fix_action: Some(FIX_DELETE_STALE_CLAIM),
                        advice: "可一键安全清理：接管令牌只在一瞬间有效，过期后不再保护任何操作。".to_string(),
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 快照

fn inspect_snapshots(root: &Path, known: &dyn Fn(&str) -> bool, items: &mut Vec<HealthItem>) {
    let store = SnapshotStore::new(root);
    let base = store.snapshots_dir();
    let Ok(rd) = std::fs::read_dir(&base) else { return };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut stray_files: Vec<String> = Vec::new();
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            dirs.push((name, p));
        } else if p.is_file() {
            stray_files.push(name);
        }
    }
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    stray_files.sort();
    for name in stray_files {
        items.push(HealthItem {
            severity: Severity::Info,
            code: "snapshot.unknown",
            message: format!("快照目录下有一个不属于任何文档的文件：{name}"),
            path: format!(".lumen/snapshots/{name}"),
            doc: None,
            fixable: false,
            fix_action: None,
            advice: "体检不自动删除不认识的文件；确认没用后可手动移走。".to_string(),
        });
    }
    for (dir_name, dir_abs) in dirs {
        let Ok(rd2) = std::fs::read_dir(&dir_abs) else { continue };
        let mut files: Vec<String> = Vec::new();
        for e in rd2.flatten() {
            if let Ok(n) = e.file_name().into_string() {
                files.push(n);
            }
        }
        files.sort();
        for file in &files {
            if file.starts_with('.') {
                continue; // 原子写临时文件交给 inspect_temps
            }
            let abs = dir_abs.join(file);
            if !abs.is_file() {
                continue;
            }
            let rel = format!(".lumen/snapshots/{dir_name}/{file}");
            if let Some(id) = file.strip_suffix(".json") {
                inspect_snapshot_meta(&store, &dir_name, id, &rel, &abs, known, items);
            } else if let Some(id) = file.strip_suffix(&format!(".{SNAPSHOT_EXT}")).or_else(|| file.strip_suffix(&format!(".{LEGACY_ZSTD_EXT}"))) {
                // 旧版 zstd 正文与 lz4 一样：没有清单就按孤儿正文报告
                if !dir_abs.join(format!("{id}.json")).exists() {
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "snapshot.orphan_body",
                        message: format!("快照正文「{file}」没有对应的元数据清单（可能是创建到一半中断，或清单丢失）"),
                        path: rel,
                        doc: None,
                        fixable: false,
                        fix_action: None,
                        advice: "它可能仍是唯一一份旧稿，体检不会自动删除。若懂技术可尝试用 lz4 解压抢救，确认不需要后再手动删除。".to_string(),
                    });
                }
            }
        }
    }
}

fn inspect_snapshot_meta(
    store: &SnapshotStore,
    dir_name: &str,
    id: &str,
    rel: &str,
    abs: &Path,
    known: &dyn Fn(&str) -> bool,
    items: &mut Vec<HealthItem>,
) {
    let parsed = std::fs::read(abs)
        .ok()
        .and_then(|b| serde_json::from_slice::<SnapshotMeta>(&b).ok());
    let Some(meta) = parsed else {
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "snapshot.meta_corrupt",
            message: format!("快照元数据「{id}.json」损坏或读不出来，这份快照目前不可用"),
            path: rel.to_string(),
            doc: None,
            fixable: false,
            fix_action: None,
            advice: "体检不自动删除快照历史；可先备份 .lumen/snapshots，确认不需要这份快照后再手动移走整个目录或该文件。".to_string(),
        });
        return;
    };
    if meta.id != id {
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "snapshot.meta_mismatch",
            message: format!("快照清单里的 id（{}）与文件名（{id}.json）不一致，这份快照可能无法按文件恢复", meta.id),
            path: rel.to_string(),
            doc: Some(meta.doc.clone()),
            fixable: false,
            fix_action: None,
            advice: "不自动改元数据（改错可能把别的稿子恢复进来）；请从备份恢复 .lumen/snapshots 或人工核对。".to_string(),
        });
        return;
    }
    let doc = normalize_rel(&meta.doc);
    let safe = join_rel(store.root(), &doc).is_ok();
    let expected_dir = doc_slug(&doc);
    if !safe || doc.is_empty() || expected_dir != dir_name {
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "snapshot.foreign",
            message: format!(
                "快照「{id}」登记的归属文档是「{}」，但它放在目录「{dir_name}」下（归属与目录不符，可能被挪动或 slug 撞名）",
                meta.doc
            ),
            path: rel.to_string(),
            doc: Some(meta.doc.clone()),
            fixable: false,
            fix_action: None,
            advice: "这份快照目前不可用（恢复时会被归属校验拒绝）。体检不自动移动或删除历史快照，请人工确认归属。".to_string(),
        });
        return;
    }
    if !known(&doc) {
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "snapshot.orphan",
            message: format!("快照「{id}」对应的文档「{doc}」已不在工程里（文件不存在、manifest 也没有这个节点）"),
            path: rel.to_string(),
            doc: Some(doc.clone()),
            fixable: false,
            fix_action: None,
            advice: "快照可能是那篇稿子的唯一遗留历史，体检不会自动删除。确认不再需要后可在编辑器/手动删除该快照目录。".to_string(),
        });
        return;
    }
    // 清单存在 → 检查正文
    let body_lz4 = store.body_path(&doc, id);
    if !body_lz4.is_file() {
        let legacy = store.dir_for(&doc).join(format!("{id}.{LEGACY_ZSTD_EXT}"));
        let (code, message) = if legacy.is_file() {
            ("snapshot.legacy_zstd", format!("快照「{id}」的正文是旧版 zstd 容器（本构建未启用 zstd），目前无法恢复"))
        } else {
            ("snapshot.body_missing", format!("快照「{id}」只有元数据清单，缺少正文文件 {id}.{SNAPSHOT_EXT}，这份快照不可用"))
        };
        items.push(HealthItem {
            severity: Severity::Warning,
            code,
            message,
            path: rel.to_string(),
            doc: Some(doc.clone()),
            fixable: false,
            fix_action: None,
            advice: "正文缺失的快照无法恢复，但元数据/正文可能是被误移走：体检不自动删除，请从备份找回正文，或确认不需要后手动删除这一对文件。".to_string(),
        });
        return;
    }
    if let Err(e) = store.read_body(&meta) {
        items.push(HealthItem {
            severity: Severity::Warning,
            code: "snapshot.corrupt",
            message: format!("快照「{id}」正文校验失败，这份快照不可用：{}", e.message),
            path: rel.to_string(),
            doc: Some(doc.clone()),
            fixable: false,
            fix_action: None,
            advice: "内容与清单的长度/哈希不符或无法解压。体检不自动删除历史快照；其他快照和当前正文不受影响，确认不需要后可手动删除这一份。".to_string(),
        });
    }
}

// ---------------------------------------------------------------- 临时文件

/// 原子写临时文件名：`.<orig>.<pid>.<n>.tmp`（见 `util::temp_sibling`）。返回 (原文件名, pid)。
fn parse_temp_name(name: &str) -> Option<(String, u32)> {
    let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
    let (head, _n) = rest.rsplit_once('.')?;
    let (orig, pid) = head.rsplit_once('.')?;
    let pid: u32 = pid.parse().ok()?;
    if orig.is_empty() {
        return None;
    }
    Some((orig.to_string(), pid))
}

fn inspect_temps(root: &Path, items: &mut Vec<HealthItem>) {
    let artifact_dirs = project::load_artifact_dirs(root);
    let walker = WalkDir::new(root).follow_links(false).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().is_dir() {
            if name == project::LUMEN_DIR {
                return true; // .lumen 里的元数据临时文件也要看
            }
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                return false;
            }
            let rel = rel_str(root, e.path()).to_lowercase();
            if rel == project::OUT_DIR || under_any(&rel, &artifact_dirs) {
                return false;
            }
        }
        true
    });
    for entry in walker.flatten() {
        if entry.depth() == 0 || !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let Some((_orig, pid)) = parse_temp_name(&name) else { continue };
        // 写入进程还活着 → 正在进行中的原子写，不打扰、不报告
        if locks::pid_alive(pid) {
            continue;
        }
        let rel = rel_str(root, entry.path());
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let inside_lumen = rel.starts_with(".lumen/");
        if inside_lumen {
            items.push(HealthItem {
                severity: Severity::Info,
                code: "temp.meta",
                message: format!(
                    "元数据区里有一次未完成的原子写残留「{name}」（写入进程 pid {pid} 已退出，{} 字节）",
                    size
                ),
                path: rel,
                doc: None,
                fixable: true,
                fix_action: Some(FIX_DELETE_STALE_TEMP),
                advice: "可一键安全清理：正式文件走的是「写临时文件 → 改名」，没改名成功的临时文件从未生效；删除不影响任何已保存的稿件或清单。".to_string(),
            });
        } else {
            items.push(HealthItem {
                severity: Severity::Warning,
                code: "temp.manuscript",
                message: format!(
                    "稿件目录里有原子写残留「{name}」（写入进程 pid {pid} 已退出，{} 字节）",
                    size
                ),
                path: rel,
                doc: None,
                fixable: false,
                fix_action: None,
                advice: "它可能是某次保存中断时留下的较新内容（比正文还新），所以不自动删除。请用文本编辑器/对比工具打开确认，需要的话把内容补回正文，再手动删除。".to_string(),
            });
        }
    }
}

// ---------------------------------------------------------------- 缓存 JSON

fn inspect_caches(root: &Path, items: &mut Vec<HealthItem>) {
    let known: [(&str, &str); 4] = [
        ("stats.json", "写作统计"),
        ("mentions.json", "提及词表"),
        ("compile.json", "成稿登记"),
        ("archive-origins.json", "归档来源"),
    ];
    for (file, label) in known {
        let abs = root.join(project::LUMEN_DIR).join(file);
        if !abs.is_file() {
            continue;
        }
        let bad = match std::fs::read(&abs) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) {
                Ok(_) => None,
                Err(e) => Some(format!("JSON 解析失败：{e}")),
            },
            Err(e) => Some(format!("读不出来：{e}")),
        };
        if let Some(reason) = bad {
            items.push(HealthItem {
                severity: Severity::Warning,
                code: "cache.corrupt",
                message: format!("元数据文件 .lumen/{file}（{label}）损坏：{reason}"),
                path: format!(".lumen/{file}"),
                doc: None,
                fixable: false,
                fix_action: None,
                advice: "它只是辅助缓存/登记，不含正文：程序通常会在下次保存时重建或回退到内置值；体检不会自动覆盖它，如需保留旧数据请先复制一份。".to_string(),
            });
        }
    }
}

// ---------------------------------------------------------------- 修复执行

fn apply_fix(root: &Path, item: &HealthItem, action: &'static str, dry_run: bool) -> FixReceipt {
    let mut receipt = FixReceipt {
        code: item.code,
        action,
        path: item.path.clone(),
        status: FixStatus::Failed,
        message: String::new(),
        bytes_freed: 0,
    };
    // 只允许删 .lumen 内的、经 join_rel 复核的相对路径
    if !item.path.starts_with(".lumen/") {
        receipt.message = format!("拒绝自动处理 .lumen 之外的路径：{}", item.path);
        return receipt;
    }
    let abs = match join_rel(root, &item.path) {
        Ok(p) => p,
        Err(e) => {
            receipt.message = format!("路径不合法，未处理：{}", e.message);
            return receipt;
        }
    };
    let size = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
    let verdict: std::result::Result<(), String> = match action {
        FIX_DELETE_STALE_LOCK => match std::fs::read(&abs) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("锁文件已经不在了".to_string()),
            Err(e) => Err(format!("重新读取锁文件失败：{e}")),
            Ok(bytes) => {
                let info = parse_lock(&bytes).unwrap_or(LockInfo { pid: 0, ts: String::new(), doc: String::new(), pid_start: None });
                match classify_lock(&info, clock::now()).0 {
                    LockClass::Stale => Ok(()),
                    _ => Err("锁的持有者现在仍活着（状态在扫描后变了），未删除".to_string()),
                }
            }
        },
        FIX_DELETE_STALE_CLAIM => {
            match std::fs::metadata(&abs).and_then(|m| m.modified()) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("接管令牌已经不在了".to_string()),
                Err(e) => Err(format!("读取令牌时间失败：{e}")),
                Ok(t) => match clock::now().duration_since(t) {
                    Ok(age) if age > locks::CLAIM_TTL => Ok(()),
                    _ => Err("接管令牌现在仍未过期（可能有进程正在接管锁），未删除".to_string()),
                },
            }
        }
        FIX_DELETE_EMPTY_WAL => match std::fs::read(&abs) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("WAL 文件已经不在了".to_string()),
            Err(e) => Err(format!("重新读取 WAL 失败：{e}")),
            Ok(bytes) => {
                if bytes.iter().all(|b| b.is_ascii_whitespace()) {
                    Ok(())
                } else {
                    Err("WAL 里现在有了编辑记录（状态在扫描后变了），未删除".to_string())
                }
            }
        },
        FIX_DELETE_ORPHAN_WATERMARK => {
            let wal = abs.with_extension("wal");
            if wal.exists() {
                Err("对应的 WAL 又出现了，未删除水印".to_string())
            } else if !abs.exists() {
                Err("水印文件已经不在了".to_string())
            } else {
                Ok(())
            }
        }
        FIX_DELETE_STALE_TEMP => {
            let name = abs.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            match parse_temp_name(&name) {
                None => Err("文件名不像原子写临时文件，未处理".to_string()),
                Some((_orig, pid)) if locks::pid_alive(pid) => Err(format!("对应写入进程 pid {pid} 仍在运行，未删除")),
                Some(_) => match std::fs::metadata(&abs) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("临时文件已经不在了".to_string()),
                    Err(e) => Err(format!("读取临时文件失败：{e}")),
                    Ok(_) => Ok(()),
                },
            }
        }
        other => Err(format!("未知的修复动作：{other}")),
    };
    if let Err(reason) = verdict {
        receipt.status = FixStatus::Skipped;
        receipt.message = reason;
        return receipt;
    }
    if dry_run {
        receipt.status = FixStatus::WouldApply;
        receipt.bytes_freed = size;
        receipt.message = format!("预演：将删除 {} 字节（{}）", size, action_text(action));
        return receipt;
    }
    match std::fs::remove_file(&abs) {
        Ok(()) => {
            receipt.status = FixStatus::Applied;
            receipt.bytes_freed = size;
            receipt.message = format!("已删除 {} 字节：{}", size, action_text(action));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            receipt.status = FixStatus::Skipped;
            receipt.message = "文件在删除前已经不存在".to_string();
        }
        Err(e) => {
            receipt.status = FixStatus::Failed;
            receipt.message = format!("删除失败：{e}（文件仍在原处，可稍后重试）");
        }
    }
    receipt
}

fn action_text(action: &str) -> &'static str {
    match action {
        FIX_DELETE_STALE_LOCK => "清理失效的文件锁",
        FIX_DELETE_STALE_CLAIM => "清理过期的接管令牌",
        FIX_DELETE_EMPTY_WAL => "清理空的 WAL 文件",
        FIX_DELETE_ORPHAN_WATERMARK => "清理没有对应 WAL 的水印",
        FIX_DELETE_STALE_TEMP => "清理已退出进程留下的元数据临时文件",
        _ => "清理残留",
    }
}
