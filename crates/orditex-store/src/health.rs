//! F-28 工程体检与「一键安全修复」。
//!
//! 设计原则：
//! - **扫描只读**：`check_project` 不写盘、不改任何稿件；只调用 `Project::open` 的内存合并结果。
//! - **能证明安全的才自动修**：失效锁（持有进程已死 / pid 被复用）、过期的接管令牌、空的 WAL、
//!   没有对应 WAL 的水印、`.orditex` 里由已退出进程留下的原子写临时文件。
//! - **拿不准的一律只报告**：缺失文档、冲突副本、有内容的孤儿 WAL、仍由活进程持有的锁、
//!   任何损坏/孤儿快照、稿件旁的临时文件——只给建议，不删除。
//! - 修复不做「按旧清单盲删」：每一项在动手前都按当前磁盘状态**重新判定**一次，
//!   状态变了就记为 `skipped`（不删），失败记 `failed` 并继续其余项（部分失败如实返回）。
//!
//! 公共入口：[`check_project`]、[`fix_project`]、[`fix_project_with`]。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use orditex_core::layout::{doc_slug, ManifestNode, NodeKind, ProjectManifest, SnapshotMeta, WalRecord};
use orditex_core::{OrditexError, Result};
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
        return Err(OrditexError::not_found(format!("工程目录不存在: {}", raw.display())));
    }
    let root = std::path::absolute(raw).unwrap_or_else(|_| raw.to_path_buf());
    let now = clock::now();
    let mut items: Vec<HealthItem> = Vec::new();

    // 1) manifest
    let manifest_file = project::manifest_path(&root);
    let mut manifest_docs: BTreeSet<String> = BTreeSet::new();
    let mut manifest_ok = false;
    // F-41：工程层打开成功时留着它，后面扫稿件的相对 Markdown 链接（只读）。
    let mut project_for_links: Option<Project> = None;
    if !manifest_file.is_file() {
        items.push(HealthItem {
            severity: Severity::Error,
            code: "manifest.missing",
            message: "缺少 .orditex/project.json：这要么不是 orditex 工程，要么工程清单丢了".to_string(),
            path: ".orditex/project.json".to_string(),
            doc: None,
            fixable: false,
            fix_action: None,
            advice: "确认目录没选错；若清单丢失，可从备份 zip 或历史副本里找回 project.json，或用 `orditex-cli proj.new` 新建工程。".to_string(),
        });
    } else {
        match Project::open(&root) {
            Ok(p) => {
                manifest_ok = true;
                inspect_manifest(&root, p.manifest(), &mut manifest_docs, &mut items);
                project_for_links = Some(p.clone());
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
                    path: ".orditex/project.json".to_string(),
                    doc: None,
                    fixable: false,
                    fix_action: None,
                    advice: "体检不自动重写清单（避免抹掉大纲/元数据）；请先备份 .orditex/project.json，再人工修复或从备份恢复。".to_string(),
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
    inspect_history(&root, &mut items);
   inspect_snapshots(&root, &known, &mut items);
    inspect_temps(&root, &mut items);
    inspect_caches(&root, &mut items);
    // F-41：相对 Markdown 链接断链检查（只报告 link.broken，不改稿、不参与自动修复）。
    if let Some(p) = &project_for_links {
        inspect_links(&root, p, &mut items);
    }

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
            path: ".orditex/project.json".to_string(),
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
    let dir = root.join(project::ORDITEX_DIR).join("wal");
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
        let rel = format!(".orditex/wal/{name}");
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
                advice: "里面有可能是没来得及落盘的文字，体检不自动删除。请先备份整个 .orditex/wal 目录，再确认是否需要人工抢救。".to_string(),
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
    let dir = root.join(project::ORDITEX_DIR).join("locks");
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
        let rel = format!(".orditex/locks/{name}");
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

// ---------------------------------------------------------------- 统一版本库（时间轴）

/// Read-only audit of `.orditex/history`: index, manifests, and every referenced content block.
/// Missing/corrupt blocks make the affected versions unreadable; nothing is auto-deleted here
/// because history may be the only surviving copy of a draft.
fn inspect_history(root: &Path, items: &mut Vec<HealthItem>) {
    let dir = root.join(".orditex/history");
    if !dir.is_dir() {
        return;
    }
    let store = crate::timeline::HistoryStore::new(root);
    let entries = match store.list() {
        Ok(e) => e,
        Err(e) => {
            items.push(HealthItem {
                severity: Severity::Warning,
                code: "history.index_unreadable",
                message: format!("版本历史索引 index.json 损坏或读不出来：{}", e.message),
                path: ".orditex/history/index.json".into(),
                doc: None,
                fixable: false,
                fix_action: None,
                advice: "体检不会改动历史索引。先备份整个 .orditex/history 目录；可从工程备份恢复，或人工修复/移走损坏的索引（历史版本清单仍在 versions/ 中）。".into(),
            });
            return;
        }
    };
    let content = crate::content::ContentStore::new(root);
    let mut reported: std::collections::HashSet<String> = std::collections::HashSet::new();
    for e in &entries {
        let rels = match store.docs_at(&e.id) {
            Ok(r) => r,
            Err(err) => {
                let path = format!(".orditex/history/versions/{}.json", e.id);
                if reported.insert(path.clone()) {
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "history.manifest_unreadable",
                        message: format!("历史版本 {} 的清单缺失或损坏，该版本目前不可用：{}", e.id, err.message),
                        path,
                        doc: None,
                        fixable: false,
                        fix_action: None,
                        advice: "体检不会改动历史清单。先备份 .orditex/history；其他版本与当前稿件不受影响。".into(),
                    });
                }
                continue;
            }
        };
        for rel in rels {
            let Ok(Some(blob)) = store.doc_blob(&e.id, &rel) else {
                let path = format!(".orditex/history/versions/{}.json", e.id);
                if reported.insert(path.clone()) {
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "history.manifest_unreadable",
                        message: format!("历史版本 {} 的清单无法读出文档 {rel}", e.id),
                        path,
                        doc: Some(rel.clone()),
                        fixable: false,
                        fix_action: None,
                        advice: "体检不会改动历史清单。先备份 .orditex/history 再人工处理。".into(),
                    });
                }
                continue;
            };
            for c in &blob.chunks {
                let obj_rel = format!(".orditex/history/objects/{}/{}", &c.hash[..c.hash.len().min(2)], c.hash);
                if reported.contains(&obj_rel) {
                    continue;
                }
                let valid_hash = c.hash.len() == 64 && c.hash.bytes().all(|b| b.is_ascii_hexdigit());
                let path = content.dir().join(&c.hash[..c.hash.len().min(2)]).join(&c.hash);
                if !valid_hash || !path.is_file() {
                    reported.insert(obj_rel.clone());
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "history.object_missing",
                        message: format!("历史版本 {} 引用的内容块 {} 缺失（文档 {rel}），相关版本无法完整还原", e.id, c.hash),
                        path: obj_rel,
                        doc: Some(rel.clone()),
                        fixable: false,
                        fix_action: None,
                        advice: "缺失的内容块无法凭空重建；体检不会自动删除历史。可从含 .orditex/history 的完整备份恢复该文件，或确认不再需要相关版本后由用户手动清理。".into(),
                    });
                    continue;
                }
                if let Err(err) = content.get(c) {
                    reported.insert(obj_rel.clone());
                    items.push(HealthItem {
                        severity: Severity::Warning,
                        code: "history.object_corrupt",
                        message: format!("历史版本 {} 引用的内容块 {} 校验失败（文档 {rel}）：{}", e.id, c.hash, err.message),
                        path: obj_rel,
                        doc: Some(rel.clone()),
                        fixable: false,
                        fix_action: None,
                        advice: "内容块长度/SHA-256 校验或解压失败，相关版本不可用。体检不会改动或删除历史；请从备份恢复 .orditex/history，其他完好的版本仍可使用。".into(),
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
            path: format!(".orditex/snapshots/{name}"),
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
            let rel = format!(".orditex/snapshots/{dir_name}/{file}");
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
            advice: "体检不自动删除快照历史；可先备份 .orditex/snapshots，确认不需要这份快照后再手动移走整个目录或该文件。".to_string(),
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
            advice: "不自动改元数据（改错可能把别的稿子恢复进来）；请从备份恢复 .orditex/snapshots 或人工核对。".to_string(),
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
            if name == project::ORDITEX_DIR {
                return true; // .orditex 里的元数据临时文件也要看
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
        let inside_orditex = rel.starts_with(".orditex/");
        if inside_orditex {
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
        let abs = root.join(project::ORDITEX_DIR).join(file);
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
                message: format!("元数据文件 .orditex/{file}（{label}）损坏：{reason}"),
                path: format!(".orditex/{file}"),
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
    // 只允许删 .orditex 内的、经 join_rel 复核的相对路径
    if !item.path.starts_with(".orditex/") {
        receipt.message = format!("拒绝自动处理 .orditex 之外的路径：{}", item.path);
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


// ================================================================ F-41：相对 Markdown 链接断链检查（只报告）

/// 工程体检的 F-41 扩展：扫描**活动稿件**（manifest 里未归档的 `.md` / `.markdown` 文档，含刚补登记的磁盘新稿）
/// 中的相对 Markdown 链接，目标在工程内解析不到时产出只报告项 `link.broken`（severity = warning）。
///
/// 设计（低误报优先）：
/// - **支持**：行内链接 `[text](target "title")`、图片 `![alt](target)`（同样校验）、带引用的引用式定义
///   `[label]: target`（仅当该 label 在正文里真的被 `[label]` / `[text][label]` 引用时才校验，避免把
///   孤立的 `[提示]: 说明` 之类误当链接）；目标可写成 `<带 空格.md>`、带 `"title"` / `'title'` /
///   `(title)`；目标里的 `#fragment` 与 `?query` 会剥离；`%XX` 百分号解码（中文/空格 URL 编码）；
///   反斜杠转义（`\_`、`\ ` 等）与 Windows 风格 `\` 分隔符（`sub\章节.md`）按路径分隔处理。
/// - **忽略（不是工程内的相对目标）**：任何带 URI scheme 的（`http:` `https:` `mailto:` `ftp:` `tel:`
///   `data:` `javascript:` `file:` 及自定义 `xxx:`）、协议相对 `//host/...`、绝对路径 `/...`、
///   盘符/UNC、纯 `#anchor`、`?query`、空目标、以及按来源稿所在目录规范化后**越出工程根**的 `../..`。
/// - **代码/注释区跳过**：围栏代码块（```` ``` ```` / `~~~`，含 2 空格内缩进、长围栏、未闭合到文末）、
///   空行后开始的 4 空格/Tab 缩进代码块、行内代码 span（任意长度反引号，含反引号的内容）、HTML 注释
///   `<!-- ... -->`；反斜杠转义的 `\[...\](...)` 与 `[text]\(...)` 也不算链接。
/// - **归属**：只扫未归档文档；已归档文档（`.orditex/archive/...`）不做来源（其相对基准已改变，扫了会噪声）。
///   活动稿件指向一份**已归档**文档的原路径时，目标确实不在原处：仍报 `link.broken`，message/advice 额外
///   指明「已归档」，建议还原归档件或更新链接。
/// - **去重**：同一来源稿里多次指向同一缺失解析路径只出一条，message 注明出现次数；不同来源稿各自报告。
/// - **只读**：只读取/解码稿件（`encoding::decode` 支持 UTF-8/UTF-16/GBK），绝不写盘；`fixable = false`，
///   不参与 `fix_project`，不改稿件、不改 manifest。
fn inspect_links(root: &Path, project: &Project, items: &mut Vec<HealthItem>) {
    // 归档件的原相对路径：活动稿件若仍指向原路径，提示「可能已归档」。
    let mut archived_origins: BTreeSet<String> = BTreeSet::new();
    walk_nodes(&project.manifest().roots, &mut |n| {
        if n.kind == NodeKind::Doc && n.meta.archived {
            if let Some(orig) = project.archive_origin(&n.path) {
                let o = normalize_rel(&orig);
                if !o.is_empty() {
                    archived_origins.insert(o);
                }
            }
        }
    });
    let mut sources: Vec<String> = Vec::new();
    walk_nodes(&project.manifest().roots, &mut |n| {
        if n.kind != NodeKind::Doc || n.meta.archived {
            return;
        }
        let rel = normalize_rel(&n.path);
        if rel.is_empty() || rel.starts_with(".orditex/") {
            return;
        }
        let lower = rel.to_ascii_lowercase();
        // 只有 Markdown 稿件里才按 Markdown 语法找链接；纯 .txt 不做（避免把普通文本里的方括号当链接）。
        if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
            return;
        }
        sources.push(rel);
    });
    sources.sort();
    sources.dedup();
    for src in sources {
        let Ok(abs) = join_rel(root, &src) else { continue };
        if !abs.is_file() {
            continue; // 缺失稿件已由 doc.missing 报告，这里没有内容可读
        }
        let Ok(bytes) = std::fs::read(&abs) else { continue };
        let decoded = crate::encoding::decode(&bytes);
        let text = decoded.text;
        for (resolved, raw, count) in broken_links_in(root, &src, &text) {
            let archived = archived_origins.contains(&resolved);
            let mut message = format!(
                "「{src}」里的链接目标「{raw}」不存在（解析为工程内路径 {resolved}）"
            );
            if count > 1 {
                message.push_str(&format!("；同一目标在本文档里被引用 {count} 处"));
            }
            if archived {
                message.push_str("；该路径对应的文档已归档到归档区，不在原位置");
            }
            let advice = if archived {
                "目标文档被归档后不再位于原路径。可在归档区把它还原回原位置，或更新链接指向新位置；体检只报告，不会修改稿件。".to_string()
            } else {
                "检查链接地址是否拼错、目标文件是否被移动/改名或删除（图片/附件同理）；若目标还没创建，先建好文件或暂时去掉链接。体检只报告，不会修改稿件。".to_string()
            };
            items.push(HealthItem {
                severity: Severity::Warning,
                code: "link.broken",
                message,
                path: src.clone(),
                doc: Some(src.clone()),
                fixable: false,
                fix_action: None,
                advice,
            });
        }
    }
}

/// 解析一份来源稿里的全部相对链接：返回 `(工程内规范化相对路径, 原始目标展示, 次数)`，按缺失路径排序。
/// 只返回「相对且规范后仍在工程根内、但磁盘上不存在」的目标；越界/外链/纯锚点等一律忽略。
fn broken_links_in(root: &Path, src_rel: &str, text: &str) -> Vec<(String, String, usize)> {
    let masked = mask_code_regions(text);
    // 解析路径 → (首次原始写法, 出现次数)
    let mut broken: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut consider = |raw: &str, weight: usize| {
        let Some(rel) = resolve_link_target(src_rel, raw) else { return };
        let exists = join_rel(root, &rel).map(|p| p.exists()).unwrap_or(false);
        if !exists {
            let e = broken.entry(rel).or_insert_with(|| (raw.trim().to_string(), 0));
            e.1 += weight.max(1);
        }
    };
    for raw in parse_inline_link_targets(&masked) {
        consider(&raw, 1);
    }
    // 引用式定义：weight = 正文里引用它的次数（定义行自身不计）
    for (raw, uses) in parse_reference_definitions(&masked) {
        consider(&raw, uses);
    }
    broken.into_iter().map(|(rel, (raw, n))| (rel, raw, n)).collect()
}

/// 把一段 Markdown 文本里的代码/注释区域替换成空格（保持字节长度与换行），之后再做链接语法解析。
fn mask_code_regions(text: &str) -> String {
    let mut buf = text.as_bytes().to_vec();
    let len = buf.len();

    // ---- 1) 围栏代码块 + 缩进代码块（按行）
    let mut fence: Option<(u8, usize)> = None;
    let mut prev_blank = true;
    let mut in_indented = false;
    let mut i = 0usize;
    while i < len {
        let line_start = i;
        let mut line_end = i;
        while line_end < len && buf[line_end] != b'\n' {
            line_end += 1;
        }
        let content_end = if line_end > line_start && buf[line_end - 1] == b'\r' { line_end - 1 } else { line_end };
        let line: Vec<u8> = buf[line_start..content_end].to_vec();
        let next = if line_end < len { line_end + 1 } else { len };

        if let Some((fc, flen)) = fence {
            for b in &mut buf[line_start..line_end] {
                *b = b' ';
            }
            if closing_fence(&line, fc, flen) {
                fence = None;
            }
            prev_blank = false;
            in_indented = false;
            i = next;
            continue;
        }
        let blank = line.iter().all(|b| *b == b' ' || *b == b'\t' || *b == b'\r');
        if blank {
            prev_blank = true;
            i = next;
            continue;
        }
        if let Some((fc, flen)) = opening_fence(&line) {
            fence = Some((fc, flen));
            for b in &mut buf[line_start..line_end] {
                *b = b' ';
            }
            prev_blank = false;
            in_indented = false;
            i = next;
            continue;
        }
        if indent_width(&line) >= 4 && (prev_blank || in_indented) {
            for b in &mut buf[line_start..line_end] {
                *b = b' ';
            }
            in_indented = true;
            prev_blank = false;
            i = next;
            continue;
        }
        in_indented = false;
        prev_blank = false;
        i = next;
    }

    // ---- 2) HTML 注释
    mask_html_comments(&mut buf);
    // ---- 3) 行内代码 span
    mask_inline_code(&mut buf);

    String::from_utf8(buf).unwrap_or_default()
}

fn opening_fence(line: &[u8]) -> Option<(u8, usize)> {
    let mut i = 0usize;
    while i < line.len() && i < 3 && line[i] == b' ' {
        i += 1;
    }
    if i >= line.len() || (line[i] != b'`' && line[i] != b'~') {
        return None;
    }
    let ch = line[i];
    let mut j = i;
    while j < line.len() && line[j] == ch {
        j += 1;
    }
    let run = j - i;
    if run < 3 {
        return None;
    }
    // 反引号围栏的 info string 不能再含反引号（CommonMark）
    if ch == b'`' && line[j..].contains(&b'`') {
        return None;
    }
    Some((ch, run))
}

fn closing_fence(line: &[u8], ch: u8, min: usize) -> bool {
    let mut i = 0usize;
    while i < line.len() && i < 3 && line[i] == b' ' {
        i += 1;
    }
    let mut j = i;
    while j < line.len() && line[j] == ch {
        j += 1;
    }
    if j - i < min {
        return false;
    }
    line[j..].iter().all(|b| *b == b' ' || *b == b'\t' || *b == b'\r')
}

fn indent_width(line: &[u8]) -> usize {
    let mut w = 0usize;
    for &b in line {
        match b {
            b' ' => w += 1,
            b'\t' => w = (w / 4 + 1) * 4,
            _ => break,
        }
    }
    w
}

fn mask_html_comments(buf: &mut [u8]) {
    let len = buf.len();
    let mut i = 0usize;
    while i + 4 <= len {
        if &buf[i..i + 4] == b"<!--" {
            let start = i;
            let mut j = i + 4;
            let mut end = len;
            while j + 3 <= len {
                if &buf[j..j + 3] == b"-->" {
                    end = j + 3;
                    break;
                }
                j += 1;
            }
            for b in &mut buf[start..end] {
                if *b != b'\n' && *b != b'\r' {
                    *b = b' ';
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

fn backtick_run(buf: &[u8], at: usize) -> usize {
    let mut j = at;
    while j < buf.len() && buf[j] == b'`' {
        j += 1;
    }
    j - at
}

fn mask_inline_code(buf: &mut [u8]) {
    let len = buf.len();
    let mut i = 0usize;
    while i < len {
        if buf[i] == b'`' {
            let n = backtick_run(buf, i);
            let mut j = i + n;
            let mut found: Option<usize> = None;
            while j < len {
                if buf[j] == b'`' {
                    let m = backtick_run(buf, j);
                    if m == n {
                        found = Some(j);
                        break;
                    }
                    j += m;
                } else {
                    j += 1;
                }
            }
            if let Some(close) = found {
                for b in &mut buf[i..close + n] {
                    if *b != b'\n' && *b != b'\r' {
                        *b = b' ';
                    }
                }
                i = close + n;
                continue;
            }
            i += n;
        } else {
            i += 1;
        }
    }
}

/// 扫描 masked 文本里的行内链接 / 图片，返回每个成功解析的 `(raw_dest, end_after_close_paren)` 的 raw_dest。
fn parse_inline_link_targets(masked: &str) -> Vec<String> {
    let b = masked.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            // 反斜杠转义：`\[` 不是链接开始；对非 ASCII 标点不做跨字节跳过
            if i + 1 < b.len() && b[i + 1].is_ascii_punctuation() {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == b'[' {
            if let Some((raw, _end)) = parse_inline_link(b, i) {
                if !raw.trim().is_empty() {
                    out.push(raw);
                }
                // 只前进 1 字节：链接文字里嵌套的图片 `[![alt](img)](target)` 也要被继续扫描到
                i += 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// 从 `b[open] == '['` 开始解析一个行内链接；成功返回 `(raw_dest, 结束位置)`（结束位置在 `)` 之后）。
fn parse_inline_link(b: &[u8], open: usize) -> Option<(String, usize)> {
    let len = b.len();
    let mut depth = 1usize;
    let mut j = open + 1;
    let mut close: Option<usize> = None;
    while j < len {
        let c = b[j];
        if c == b'\\' && j + 1 < len {
            j += 2;
            continue;
        }
        if c == b'[' {
            depth += 1;
        } else if c == b']' {
            depth -= 1;
            if depth == 0 {
                close = Some(j);
                break;
            }
        }
        j += 1;
    }
    let close = close?;
    if close + 1 >= len || b[close + 1] != b'(' {
        return None;
    }
    parse_link_destination(b, close + 2)
}

/// 从 `(` 之后开始解析 `destination [title] )`。语法不完整 / 有未配对括号一律返回 None（宁漏不误报）。
fn parse_link_destination(b: &[u8], pos: usize) -> Option<(String, usize)> {
    let len = b.len();
    let is_ws = |c: u8| c == b' ' || c == b'\t' || c == b'\n' || c == b'\r';
    let mut k = pos;
    while k < len && is_ws(b[k]) {
        k += 1;
    }
    if k >= len {
        return None;
    }
    let (start, dest_end): (usize, usize);
    if b[k] == b'<' {
        k += 1;
        start = k;
        let mut found: Option<usize> = None;
        while k < len {
            let c = b[k];
            if c == b'\\' && k + 1 < len {
                k += 2;
                continue;
            }
            if c == b'\n' || c == b'\r' || c == b'<' {
                return None;
            }
            if c == b'>' {
                found = Some(k);
                break;
            }
            k += 1;
        }
        dest_end = found?;
        k = dest_end + 1;
    } else {
        start = k;
        let mut paren = 0usize;
        while k < len {
            let c = b[k];
            if c == b'\\' && k + 1 < len && b[k + 1] != b'\n' && b[k + 1] != b'\r' {
                k += 2;
                continue;
            }
            if c == b'(' {
                paren += 1;
                k += 1;
                continue;
            }
            if c == b')' {
                if paren == 0 {
                    break;
                }
                paren -= 1;
                k += 1;
                continue;
            }
            if is_ws(c) {
                break;
            }
            if c < 0x20 {
                return None;
            }
            k += 1;
        }
        if paren != 0 {
            return None;
        }
        dest_end = k;
    }
    let raw = String::from_utf8_lossy(&b[start..dest_end]).to_string();
    // 目标之后：可选空白 + 可选 title（"..." / '...' / (...)）+ `)`
    let mut m = dest_end.max(k);
    while m < len && is_ws(b[m]) {
        m += 1;
    }
    if m < len && (b[m] == b'"' || b[m] == b'\'' || b[m] == b'(') {
        let close_ch = if b[m] == b'(' { b')' } else { b[m] };
        m += 1;
        let mut closed = false;
        while m < len {
            let c = b[m];
            if c == b'\\' && m + 1 < len {
                m += 2;
                continue;
            }
            if c == close_ch {
                m += 1;
                closed = true;
                break;
            }
            m += 1;
        }
        if !closed {
            return None;
        }
        while m < len && is_ws(b[m]) {
            m += 1;
        }
    }
    if m < len && b[m] == b')' {
        Some((raw, m + 1))
    } else {
        None
    }
}

fn normalize_ref_label(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 引用式定义 `[label]: destination "title"`（只认行首最多 3 空格、目的地与标签同一行）。
/// 只返回**确实被正文引用**的定义（`[label]` 在 masked 文本里至少出现两次：定义行一次 + 引用一次）。
fn parse_reference_definitions(masked: &str) -> Vec<(String, usize)> {
    struct Def {
        label: String,
        label_key: String,
        dest: String,
    }
    let mut defs: Vec<Def> = Vec::new();
    for line in masked.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && i < 3 && bytes[i] == b' ' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'[' {
            continue;
        }
        let mut j = i + 1;
        let mut label_end: Option<usize> = None;
        let mut ok = true;
        while j < bytes.len() {
            let c = bytes[j];
            if c == b'\\' && j + 1 < bytes.len() {
                j += 2;
                continue;
            }
            if c == b'[' {
                ok = false;
                break;
            }
            if c == b']' {
                label_end = Some(j);
                break;
            }
            j += 1;
        }
        if !ok {
            continue;
        }
        let Some(le) = label_end else { continue };
        let label = line[i + 1..le].trim();
        if label.is_empty() || label.starts_with('^') {
            continue; // 脚注定义 [^1]: ... 不是链接
        }
        if le + 1 >= bytes.len() || bytes[le + 1] != b':' {
            continue;
        }
        let rest = line[le + 2..].trim_start_matches(|c| c == ' ' || c == '\t');
        if rest.is_empty() {
            continue;
        }
        let Some(dest) = parse_ref_dest(rest) else { continue };
        if dest.is_empty() {
            continue;
        }
        defs.push(Def { label: label.to_string(), label_key: normalize_ref_label(label), dest });
    }
    if defs.is_empty() {
        return Vec::new();
    }
    let hay = masked.to_lowercase();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<(String, usize)> = Vec::new();
    for d in defs {
        if !seen.insert(d.label_key.clone()) {
            continue; // 同名定义只认第一条（CommonMark）
        }
        let needle = format!("[{}]", d.label.to_lowercase());
        let total = hay.matches(&needle).count();
        // 定义行自身算一次；其余都是正文里的引用（`[label]` / `[text][label]` / `[label][]`）
        if total >= 2 {
            out.push((d.dest, total - 1));
        }
    }
    out
}

/// `[label]:` 之后的目的地：`<...>` 或到空白为止的一个 token（反斜杠转义不截断）。
fn parse_ref_dest(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if bytes[0] == b'<' {
        let mut k = 1usize;
        while k < bytes.len() {
            let c = bytes[k];
            if c == b'\\' && k + 1 < bytes.len() {
                k += 2;
                continue;
            }
            if c == b'>' {
                return Some(rest[1..k].to_string());
            }
            k += 1;
        }
        return None;
    }
    let mut k = 0usize;
    while k < bytes.len() {
        let c = bytes[k];
        if c == b'\\' && k + 1 < bytes.len() {
            k += 2;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' || c == b'\n' {
            break;
        }
        k += 1;
    }
    if k == 0 {
        None
    } else {
        Some(rest[..k].to_string())
    }
}

// ---------------------------------------------------------------- 链接目标解析

/// URI scheme 判定：`[A-Za-z][A-Za-z0-9+.-]*:`。`http:`/`mailto:`/`C:`/`data:` 等都不是工程相对路径。
fn has_uri_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return false;
    }
    let mut i = 1usize;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'+' | b'-' | b'.')) {
        i += 1;
    }
    i < b.len() && b[i] == b':'
}

/// 截掉第一个**未被反斜杠转义**的 `#`（fragment）或 `?`（query）。`\#`、`%23` 不当分隔符。
fn cut_fragment_query(raw: &str) -> &str {
    let b = raw.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 2;
            continue;
        }
        if b[i] == b'#' || b[i] == b'?' {
            return &raw[..i];
        }
        i += 1;
    }
    raw
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// `%XX` 百分号解码；解码后不是合法 UTF-8 返回 None（不猜、不报）。
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// 反斜杠处理：
/// - 整体是 Windows 风格路径（存在 `\` 后跟字母/中文/`\`/`.`/`:` 等）→ 所有 `\` 当路径分隔符 `/`；
/// - 否则按 Markdown 反斜杠转义：`\_` `\(` `\)` `\ ` `\#` 等还原为字面字符。
fn unescape_link_target(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut win_style = false;
    for w in chars.windows(2) {
        if w[0] == '\\' {
            let n = w[1];
            if n == '\\' || n == '.' || n == ':' || (!(n.is_ascii_punctuation() || n == ' ')) {
                win_style = true;
                break;
            }
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' {
            if i + 1 < chars.len() {
                let n = chars[i + 1];
                if win_style {
                    // 只丢掉反斜杠本身、换成 `/`；后面的字符原样保留（不能跳过，可能是中文/字母）
                    out.push('/');
                    i += 1;
                    continue;
                } else if n.is_ascii_punctuation() || n == ' ' {
                    out.push(n);
                } else {
                    out.push('/');
                }
                i += 2;
                continue;
            }
            // 末尾孤立的反斜杠按目录分隔符处理
            out.push('/');
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// 把链接目标解析为「工程内规范化的相对路径」。返回 None = 不是工程内相对目标（外链/锚点/绝对/越界/空等）。
fn resolve_link_target(src_rel: &str, raw_dest: &str) -> Option<String> {
    let raw = raw_dest.trim();
    if raw.is_empty() {
        return None;
    }
    let head = cut_fragment_query(raw).trim();
    if head.is_empty() {
        return None; // 纯 #anchor / 纯 ?query
    }
    if has_uri_scheme(head) || head.starts_with('/') {
        return None;
    }
    let unescaped = unescape_link_target(head);
    let unescaped = unescaped.trim();
    if unescaped.is_empty() || unescaped.starts_with('/') || unescaped.starts_with('\\') || unescaped.starts_with("//") {
        return None;
    }
    let decoded = percent_decode(unescaped)?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let decoded_trim = decoded.trim();
    if decoded_trim.is_empty() || decoded_trim.starts_with('/') || decoded_trim.starts_with('\\') {
        return None;
    }
    if has_uri_scheme(decoded_trim) || decoded_trim.starts_with("//") {
        return None; // 百分号编码后的外链/协议相对
    }
    // 按来源稿所在目录解析 `.` / `..`；越过工程根 → 放弃（越界不算断链，避免误报）
    let mut stack: Vec<&str> = Vec::new();
    if let Some((dir, _)) = src_rel.rsplit_once('/') {
        for seg in dir.split('/') {
            if !seg.is_empty() {
                stack.push(seg);
            }
        }
    }
    for seg in decoded_trim.split(|c| c == '/' || c == '\\') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return None;
                }
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        return None; // 指向工程根自身（目录存在），不报
    }
    Some(stack.join("/"))
}
