//! 最近文件索引（仅文件模式独立打开/保存的普通文档）：`%LOCALAPPDATA%\orditex\recent-files.json`。
//! 原子写、去重、上限 8；与 projects.json 独立。工程内部 md 永不写入这里。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const RECENT_FILES_MAX: usize = 8;
const FILE_NAME: &str = "recent-files.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentFile {
    pub path: String,
    pub title: String,
    pub dir: String,
    pub opened_at: i64,
}

pub fn index_path() -> Option<PathBuf> {
    let cfg = crate::config::Config::path()?;
    Some(cfg.parent()?.join(FILE_NAME))
}

fn key(p: &str) -> String { crate::session::path_key(p) }

fn normalize(list: &mut Vec<RecentFile>) {
    for r in list.iter_mut() { r.path = crate::session::strip_verbatim(&r.path); r.dir = crate::session::strip_verbatim(&r.dir); }
    list.retain(|r| !r.path.trim().is_empty());
    list.sort_by(|a, b| b.opened_at.cmp(&a.opened_at));
    let mut seen = std::collections::HashSet::new();
    list.retain(|r| seen.insert(key(&r.path)));
    list.truncate(RECENT_FILES_MAX);
    for r in list.iter_mut() {
        let p = Path::new(&r.path);
        if r.title.trim().is_empty() { r.title = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| r.path.clone()); }
        if r.dir.trim().is_empty() { r.dir = p.parent().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(); }
    }
}

pub fn load_at(file: &Path) -> Vec<RecentFile> {
    let Ok(bytes) = std::fs::read(file) else { return Vec::new() };
    let Ok(mut list) = serde_json::from_slice::<Vec<RecentFile>>(crate::config::strip_bom(&bytes)) else { return Vec::new() };
    normalize(&mut list);
    list
}

fn write_list(file: &Path, list: &[RecentFile]) -> std::io::Result<()> {
    if let Some(parent) = file.parent() { std::fs::create_dir_all(parent)?; }
    let bytes = serde_json::to_vec_pretty(list).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    orditex_store::write_atomic(file, &bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
}

pub fn record_at(file: &Path, path: &Path, now: i64) -> std::io::Result<Vec<RecentFile>> {
    let mut list = load_at(file);
    let path_s = path.to_string_lossy().into_owned();
    let k = key(&path_s);
    list.retain(|r| key(&r.path) != k);
    let title = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path_s.clone());
    let dir = path.parent().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    list.insert(0, RecentFile { path: path_s, title, dir, opened_at: now });
    normalize(&mut list);
    write_list(file, &list)?;
    Ok(list)
}

/// 文件在文件模式里被移动后，把最近文件索引里的旧路径改为新路径（保留打开时间与顺序）。
pub fn move_at(file: &Path, old: &Path, new: &Path) -> std::io::Result<Vec<RecentFile>> {
    let mut list = load_at(file);
    let old_key = key(&old.to_string_lossy());
    let mut changed = false;
    for r in list.iter_mut() {
        if key(&r.path) == old_key {
            r.path = new.to_string_lossy().into_owned();
            r.title = new.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| r.path.clone());
            r.dir = new.parent().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            changed = true;
        }
    }
    if changed { write_list(file, &list)?; }
    Ok(list)
}

pub fn move_file(old: &Path, new: &Path) -> Option<Vec<RecentFile>> {
    let file = index_path()?;
    move_at(&file, old, new).ok()
}

pub fn prune_at(file: &Path, exists: impl Fn(&str) -> bool) -> usize {
    let list = load_at(file);
    let before = list.len();
    let kept: Vec<RecentFile> = list.into_iter().filter(|r| exists(&r.path)).collect();
    let removed = before - kept.len();
    if removed > 0 { let _ = write_list(file, &kept); }
    removed
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 生产记录入口；无 appdata 或写失败返回 None（最近列表锦上添花不打断打开）。
pub fn record_file(path: &Path, now: i64) -> Option<Vec<RecentFile>> {
    let file = index_path()?;
    record_at(&file, path, now).ok()
}

pub fn load_recent() -> Vec<RecentFile> {
    index_path().map(|f| load_at(&f)).unwrap_or_default()
}

pub fn prune_missing() -> usize {
    let Some(f) = index_path() else { return 0 };
    prune_at(&f, |p| Path::new(p).is_file())
}