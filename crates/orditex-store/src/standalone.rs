//! Standalone (single-file) temporary state location.
//!
//! Pure file mode keeps its lock/WAL outside the document directory, under
//! `%LOCALAPPDATA%\orditex\standalone\<fnv(path)>/.orditex/{locks,wal}`. Engineering
//! projects keep their `.orditex` beside `project.json` and never use this module.

use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use orditex_core::Result;

use crate::locks::{is_stale, LockInfo, LockManager, DEFAULT_STALE_AFTER};
use crate::util::{fnv1a64, normalize_rel};
use crate::wal::Wal;

fn appdata_base() -> PathBuf {
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(base).join("orditex");
    }
    if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(profile).join("AppData").join("Local").join("orditex");
    }
    std::env::temp_dir().join("orditex")
}

/// Base directory for standalone per-file state roots.
///
/// `ORDITEX_STANDALONE_ROOT` overrides the base directly (test/diagnostic hook, no extra
/// `standalone` component). Otherwise use `<appdata>/orditex/standalone`.
pub fn standalone_base_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("ORDITEX_STANDALONE_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(base);
    }
    appdata_base().join("standalone")
}

fn lexical_absolute(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn normalized_file_key(file: &Path) -> String {
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| lexical_absolute(file));
    let s = abs.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_ascii_lowercase() } else { s }
}

/// Standalone state root for one file: `base/<fnv1a64(normalized absolute path)>`.
///
/// Paths are canonicalized when possible (junctions/aliases resolve to the same root);
/// non-existent targets fall back to cwd + lexical normalization. Windows keys are lowercased.
pub fn state_root_for(file: &Path) -> PathBuf {
    let key = normalized_file_key(file);
    let hash = fnv1a64(key.as_bytes());
    standalone_base_dir().join(format!("{hash:016x}"))
}

fn remove_if_empty(dir: &Path) {
    let _ = std::fs::remove_dir(dir);
}

/// Remove only empty standalone state directories, in leaf-to-root order.
/// Never deletes non-empty WAL evidence or the appdata root.
pub fn prune_empty(state_root: &Path) {
    let dot = state_root.join(".orditex");
    remove_if_empty(&dot.join("wal"));
    remove_if_empty(&dot.join("locks"));
    remove_if_empty(&dot.join("session"));
    remove_if_empty(&dot);
    remove_if_empty(state_root);
    if let Some(parent) = state_root.parent() {
        if parent == standalone_base_dir().as_path() {
            remove_if_empty(parent);
        }
    }
}

/// Remove legacy empty `<parent>/.orditex/{wal,locks,session}` and `.orditex` created by old
/// standalone file mode. Non-empty directories and files (including project.json) are untouched.
pub fn prune_legacy_empty_parent(parent: &Path) {
    let dot = parent.join(".orditex");
    remove_if_empty(&dot.join("wal"));
    remove_if_empty(&dot.join("locks"));
    remove_if_empty(&dot.join("session"));
    remove_if_empty(&dot);
}

/// Clean up / inspect a legacy 0.2.0 standalone lock under `<parent>/.orditex/locks`.
///
/// - absent: Ok(());
/// - stale (dead pid / expired): delete the old lock file and Ok(());
/// - live holder: Err(readable conflict) and leave the lock in place;
/// - corrupt/unreadable: Err and leave it in place (conservative).
pub fn handle_legacy_lock(parent: &Path, doc_key: &str) -> std::result::Result<(), String> {
    let dir = parent.join(".orditex").join("locks");
    if !dir.is_dir() { return Ok(()); }
    let doc_norm = normalize_rel(doc_key);
    let lm = LockManager::new(parent);
    let primary = lm.path_for(doc_key);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if primary.exists() {
        candidates.push(primary);
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("lock") { continue; }
            if candidates.iter().any(|c| c == &p) { continue; }
            let Ok(bytes) = std::fs::read(&p) else { continue; };
            if let Ok(info) = serde_json::from_slice::<LockInfo>(&bytes) {
                if normalize_rel(&info.doc).eq_ignore_ascii_case(&doc_norm) {
                    candidates.push(p);
                }
            }
        }
    }
    for path in candidates {
        let bytes = std::fs::read(&path).map_err(|e| format!(
            "旧版本锁文件读不了（{}）：{e}；已保留，请确认旧版 orditex 未在写这篇文档",
            path.display()
        ))?;
        if bytes.is_empty() || bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(format!(
                "旧版本锁文件损坏或为空（{}），无法确认持有者；已保留，请确认旧版 orditex 未在写这篇文档",
                path.display()
            ));
        }
        let info: LockInfo = serde_json::from_slice(&bytes).map_err(|e| format!(
            "旧版本锁文件损坏或读不了（{}）：{e}；已保留，请确认旧版 orditex 未在写这篇文档",
            path.display()
        ))?;
        if !info.doc.is_empty() && !normalize_rel(&info.doc).eq_ignore_ascii_case(&doc_norm) {
            continue;
        }
        if is_stale(&info, SystemTime::now(), DEFAULT_STALE_AFTER) {
            std::fs::remove_file(&path).map_err(|e| format!(
                "旧版本死锁清理失败（{}）：{e}；已保留，请确认旧版 orditex 未在写这篇文档",
                path.display()
            ))?;
        } else {
            return Err(format!(
                "文件正被旧版 orditex 进程持有锁（{}）：请先关闭那个进程；本次按只读打开",
                info.describe()
            ));
        }
    }
    Ok(())
}

/// Upgrade path: move a legacy standalone WAL (and matching `.base` / `.applied`) from
/// `<legacy_root>/.orditex/wal` into `<new_root>/.orditex/wal` for `doc_key`.
///
/// Returns Ok(true) when files were migrated, Ok(false) when there is nothing to migrate or the
/// new root already has this document's WAL (new root wins). Copy failures leave the legacy files
/// intact and return Err.
pub fn move_doc_wal(legacy_root: &Path, new_root: &Path, doc_key: &str) -> Result<bool> {
    Wal::new(new_root).adopt_legacy(legacy_root, doc_key)
}