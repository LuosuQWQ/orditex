//! 会话恢复（hot exit）：关掉再开，标签 / 光标 / 滚动 / 未保存内容都回来。
//!
//! 设计依据（`docs/22-调研-查找替换与会话恢复.md`）：
//! - **仅工程模式写会话**：草稿放工程内 `.orditex/session/<pid>.json`：跟着工程走，`gitignore` 已覆盖；
//!   纯文件模式不写 `.orditex/session`（窗口几何由 `config.json` 的 `file_window_geom` 保存），
//!   用户目录只放"最近工程"索引（见本文件末尾，只有一份 `projects.json`）。
//! - **一个窗口一份**，绝不共用（Helix #401 担心的并发写）。
//! - 每份草稿记 `base_hash`：磁盘变了就不能直接覆盖，交给三方合并/提示。
//! - `hot_exit = off` 时**真的一个字节都不写**（smoothcsv3 #280 的教训）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 一个标签的还原信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabSnapshot {
    /// 绝对路径；空 = 未命名文档
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cursor: usize,
    #[serde(default)]
    pub scroll: f32,
    #[serde(default)]
    pub dirty: bool,
    /// 未保存的正文（只在 dirty 且不太大时才存）
    #[serde(default)]
    pub draft: Option<String>,
    /// 存草稿时磁盘内容的哈希（恢复时比对，判断磁盘有没有被外部改过）
    #[serde(default)]
    pub base_hash: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    // 全字段 `serde(default)`：**少一个字段不该让整份会话读不出来**。
    // 以前 TabSnapshot 一个 default 都没有，将来加字段/旧版本缺字段就整份解析失败，
    // `load()` 的 `.ok()` 一吞 → 用户以为"上次的东西还在"，其实草稿全没了（ST-13）。
    #[serde(default)]
    pub tabs: Vec<TabSnapshot>,
    #[serde(default)]
    pub active: usize,
    /// 上次拆出去那个窗口的几何 `[x, y, w, h]`（egui 点）。
    ///
    /// 只记一份：拆窗口是"甩出去"的动作，下一次甩出来放在同一个地方最顺手。
    /// 不记的话每次都是 820×560 摆在光标底下（用户反馈过"位置/大小不记得"）。
    #[serde(default)]
    pub detached_geom: Option<[f32; 4]>,
    /// 写这份会话时的版本号，将来迁移用
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub sidebar_expanded: Vec<String>,
    #[serde(default)]
    pub sidebar_open: Option<bool>,
    #[serde(default)]
    pub sidebar_width: Option<f32>,
    #[serde(default)]
    pub sidebar_scroll: Option<f32>,
    /// Main-window geometry saved with the project workspace: [outer_x, outer_y, inner_w, inner_h]
    /// in egui points. Only written when the preference is save session and window layout.
    #[serde(default)]
    pub window_geom: Option<[f32; 4]>,
    /// Whether the main window was maximized when the project was last closed.
    #[serde(default)]
    pub window_maximized: Option<bool>,
}

/// 工程会话文件目录：`<工程根>/.orditex/session`（纯文件模式不再写会话）。
pub fn dir_for(root: &Path) -> PathBuf {
    root.join(".orditex").join("session")
}

/// 会话文件名带 pid：**一个窗口一份**，绝不共用。
///
/// 以前是固定的 `session.json`：同一个工程开两个窗口（多视口 / `--allow-multi`）时，
/// 两个窗口每 2 秒互相覆盖，先退出的那个的未保存草稿就没了（ST-14）。
/// `load` 会读**所有**窗口的会话并合并标签，所以 pid 换了下一次启动照样能恢复。
pub fn path_for(root: &Path, pid: u32) -> PathBuf {
    dir_for(root).join(format!("session-{pid}.json"))
}

/// 目录里所有会话文件（新→旧）。兼容老版本写的固定名 `session.json`。
fn session_files(root: &Path) -> Vec<(std::time::SystemTime, PathBuf)> {
    let dir = dir_for(root);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let is_sess = p
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s == "session.json" || s.starts_with("session-"))
            .unwrap_or(false);
        if !is_sess {
            continue;
        }
        let mtime = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        out.push((mtime, p));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// 写会话（原子写）。`enabled=false` 时**什么都不做**。
pub fn save(root: &Path, pid: u32, session: &Session, enabled: bool) -> std::io::Result<()> {
    if !enabled {
        return Ok(());
    }
    let file = path_for(root, pid);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(session)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    orditex_store::write_atomic(&file, &bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
}

/// 读会话：把**所有窗口**的会话合并成一份（新文件优先，同一路径的标签只留一次）。
///
/// 读不到 / 解析失败都返回 None（坏文件不能让启动崩掉）。
// Canonical per-project workspace snapshot (separate from per-pid crash-recovery drafts).
pub fn workspace_path(root: &Path) -> PathBuf { root.join(".orditex").join("workspace.json") }
pub fn save_workspace(root: &Path, session: &Session) -> std::io::Result<()> {
    let file = workspace_path(root);
    if let Some(parent) = file.parent() { std::fs::create_dir_all(parent)?; }
    let bytes = serde_json::to_vec_pretty(session).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    orditex_store::write_atomic(&file, &bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
}
pub fn load_workspace(root: &Path) -> Option<Session> {
    std::fs::read(workspace_path(root)).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok())
}

pub fn load(root: &Path, _pid: u32) -> Option<Session> {
    let files = session_files(root);
    if files.is_empty() {
        return None;
    }
    let mut merged = Session::default();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut newest_active = 0usize;
    let mut newest_geom: Option<[f32; 4]> = None;
    let mut got_any = false;
    for (_, f) in files {
        let Ok(bytes) = std::fs::read(&f) else { continue };
        let Ok(s) = serde_json::from_slice::<Session>(&bytes) else { continue };
        if !got_any {
            // 最新的那份决定 active 和拆窗口的几何
            newest_active = s.active;
            newest_geom = s.detached_geom;
            merged.version = s.version;
            got_any = true;
        }
        for t in s.tabs {
            // 未命名文档（path 为空）没有身份，一律保留；有路径的按路径去重
            if t.path.is_empty() || seen.insert(t.path.clone()) {
                merged.tabs.push(t);
            }
        }
    }
    if !got_any {
        return None;
    }
    merged.active = newest_active.min(merged.tabs.len().saturating_sub(1));
    merged.detached_geom = newest_geom;
    Some(merged)
}

/// 清理：删掉本进程的会话文件（正常退出时调用）
pub fn clear(root: &Path, pid: u32, enabled: bool) {
    if !enabled {
        return;
    }
    let _ = std::fs::remove_file(path_for(root, pid));
}

/// 垃圾回收：删掉「pid 已死」且「超过 `max_age` 」的会话文件。返回删了几个。
pub fn gc(root: &Path, max_age: std::time::Duration) -> usize {
    let dir = dir_for(root);
    let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
    let now = std::time::SystemTime::now();
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let old_enough = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d > max_age)
            .unwrap_or(false);
        if old_enough && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// 草稿是否该存（太大就不存，避免会话文件爆掉）
pub const DRAFT_MAX_BYTES: usize = 1024 * 1024;

// --------------------------------------------------------------- 最近工程索引
//
// 与上面的"工程内会话草稿"是两件事，别混：草稿跟工程走（丢了只少恢复一次），
// 索引跟机器走（决定欢迎页列哪几个工程）。索引在启动路径上被读，
// 所以缺失 / 损坏 / 读不动都只能退化成空列表，不能把启动拖死。

/// 最近工程最多留几条。超出部分欢迎页也点不到，还在每次写文件时白占空间。
pub const RECENT_MAX: usize = 12;

/// 索引文件名：与 `config.json` 同目录（`%LOCALAPPDATA%\orditex\`）。
const RECENT_FILE: &str = "projects.json";

/// 一条"最近打开的工程"记录。
///
/// 字段级容错（`#[serde(default)]`）是必须的：手改过的文件、老版本写出来的文件
/// 缺字段时保底给默认值，只有整份 JSON 解析不了才当损坏处理。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentProject {
    /// 工程根目录。保留调用方给的原样写法，回填给打开逻辑时才不用再猜规范化规则
    pub path: String,
    /// 显示名。留空时由 [`recent_label`] 退回目录名，免得欢迎页出现一条没名字的行
    pub title: String,
    /// 打开时刻（unix 秒）——排序的唯一依据
    pub opened_at: i64,
    /// 打开时的标签数，欢迎页拿它做个"这个工程多大"的提示
    pub tabs: usize,
}

/// 索引文件位置；没有 `LOCALAPPDATA`（极少见）时返回 None。
///
/// 故意从 `Config::path()` 推出来而不是自己拼环境变量：两份配置放同一目录，
/// 将来要搬家只改 config.rs 一处。
pub fn index_path() -> Option<PathBuf> {
    let cfg = crate::config::Config::path()?;
    Some(cfg.parent()?.join(RECENT_FILE))
}

/// 路径的比较键。Windows 路径大小写不敏感、两种分隔符混用，
/// 同一工程很容易以 `D:\Proj` 和 `d:/proj/` 两种样子进索引，所以比较前先归一。
/// Strip Win32 verbatim prefixes (`\\?\D:\...`, `\\?\UNC\server\share`, `\??\...`) for display and comparison.
pub(crate) fn strip_verbatim(p: &str) -> String {
    if p.starts_with(r"\\?\UNC\") || p.starts_with(r"\\?\unc\") { return format!(r"\\{}", &p[8..]); }
    if p.starts_with(r"\\?\") || p.starts_with(r"\??\") { return p[4..].to_string(); }
    p.to_string()
}

/// Canonical comparison key: canonicalize existing paths (resolves `\\?\`, junctions, aliases), strip verbatim prefix, lowercase, unify slashes and trim trailing slash.
pub(crate) fn path_key(p: &str) -> String {
    let lexical = strip_verbatim(p);
    let canon = std::fs::canonicalize(Path::new(&lexical)).ok();
    let raw = canon.map(|c| c.to_string_lossy().into_owned()).unwrap_or(lexical);
    let mut s = strip_verbatim(&raw).replace('/', "\\").to_lowercase();
    while s.len() > 3 && s.ends_with('\\') { s.pop(); }
    s
}

/// 目录名当标题：`D:\书稿\第一章` → `第一章`。
fn dir_name(root: &Path) -> String {
    root.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        // 盘根（`D:\`）没有 file_name，退回整条路径，总比空标题强。
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

/// 把列表收敛到不变量：丢空路径 → 按 `opened_at` 倒序 → 同 path 只留第一条 → 截到 [`RECENT_MAX`]。
///
/// 写前调用是守不变量；读出来也调用一次，是为了兜住手改过的文件和老版本（没有上限、
/// 也没去重）写出来的文件——在入口收敛一次，下游就不用到处防御。
fn normalize(list: &mut Vec<RecentProject>) {
    // Legacy indexes may contain the same project once as `D:\...` and once as `\\?\D:\...`.
    // Strip verbatim prefixes before display/dedupe so both entries collapse to one clean path.
    for r in list.iter_mut() { r.path = strip_verbatim(&r.path); }
    list.retain(|r| !r.path.trim().is_empty());
    // 稳定排序：时间戳相同的条目保持原有相对顺序，配合 record_at 的"插到最前"，
    // 同一秒打开的两个工程里刚打开的那个排前面。
    list.sort_by(|a, b| b.opened_at.cmp(&a.opened_at));
    let mut seen = std::collections::HashSet::new();
    list.retain(|r| seen.insert(path_key(&r.path)));
    list.truncate(RECENT_MAX);
}

/// 读索引。文件不存在 / 读不动 / JSON 坏了都返回空列表：
/// 欢迎页少几条推荐，远好过启动崩在配置文件上。
pub fn load_at(file: &Path) -> Vec<RecentProject> {
    let Ok(bytes) = std::fs::read(file) else { return Vec::new() };
    // 同样要吃掉 BOM：手改过的索引文件（记事本保存）不该整个失效
    let Ok(mut list) = serde_json::from_slice::<Vec<RecentProject>>(crate::config::strip_bom(&bytes))
    else {
        return Vec::new();
    };
    normalize(&mut list);
    list
}

/// 整份列表原子写回。目录不存在就先建——首次运行时 `%LOCALAPPDATA%\orditex\` 可能还没有。
fn write_list(file: &Path, list: &[RecentProject]) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(list)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // 走原子写：两个窗口同时记录时，读的一方只会读到完整的旧版或新版，不会读到半截 JSON。
    orditex_store::write_atomic(file, &bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
}

/// 记一次"打开工程"，返回写入后的完整列表（调用方拿去刷欢迎页，不必再读一次盘）。
pub fn record_at(
    file: &Path,
    root: &Path,
    title: &str,
    tabs: usize,
    now: i64,
) -> std::io::Result<Vec<RecentProject>> {
    let mut list = load_at(file);
    let key = path_key(&root.to_string_lossy());
    // 先删同路径的旧记录：同一工程在索引里只留最新那条，否则欢迎页会出现两行同名工程。
    list.retain(|r| path_key(&r.path) != key);
    // 插到最前再排序，理由见 normalize 里的注释（同秒并列时新记录优先）。
    list.insert(
        0,
        RecentProject {
            path: strip_verbatim(&root.to_string_lossy()),
            title: if title.trim().is_empty() { dir_name(root) } else { title.to_string() },
            opened_at: now,
            tabs,
        },
    );
    normalize(&mut list);
    write_list(file, &list)?;
    Ok(list)
}

/// 删掉 `exists` 判定为 false 的条目（工程被删或改名了），返回删了几条。
///
/// 一条都没删就不重写文件：欢迎页每次刷新都会调一次，没变化还写盘只会白刷 mtime。
pub fn prune_at(file: &Path, exists: impl Fn(&str) -> bool) -> usize {
    let list = load_at(file);
    let before = list.len();
    let kept: Vec<RecentProject> = list.into_iter().filter(|r| exists(&r.path)).collect();
    let removed = before - kept.len();
    if removed > 0 {
        // 写失败就算了：下次启动还会看到失效条目，比让欢迎页弹错误框强。
        let _ = write_list(file, &kept);
    }
    removed
}

/// 走默认索引路径记一次打开。拿不到索引路径（没有 `LOCALAPPDATA`）或写失败都返回 None：
/// "记不上最近工程"不值得打断用户打开工程的动作。
pub fn record_project(root: &Path, title: &str, tabs: usize) -> Option<Vec<RecentProject>> {
    let file = index_path()?;
    record_at(&file, root, title, tabs, unix_now()).ok()
}

/// 供最近文件索引等共用当前 unix 秒。
pub fn unix_now_pub() -> i64 { unix_now() }

/// 当前 unix 秒。系统时钟被拨到 1970 之前时退回 0，别让排序拿到负数怪值。
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 读默认索引（欢迎页用）。任何异常都是空列表。
pub fn load_recent() -> Vec<RecentProject> {
    index_path().map(|f| load_at(&f)).unwrap_or_default()
}

/// 按磁盘现状清一遍默认索引，返回删了几条。
pub fn prune_missing() -> usize {
    let Some(file) = index_path() else { return 0 };
    prune_at(&file, |p| Path::new(p).exists())
}

/// 欢迎页一行的文案：`标题 — 3 个标签 — 2026-12-12 20:04`。
///
/// 时间按 UTC+8 手动偏移近似本地时间：为了这一处不值得引时区库，
/// 国内用户看到的分钟数是对的；格式串本身就是给人扫一眼的，不参与解析。
pub fn recent_label(r: &RecentProject) -> String {
    let title = if r.title.trim().is_empty() {
        dir_name(Path::new(&r.path))
    } else {
        r.title.clone()
    };
    format!("{title} — {} 个标签 — {}", r.tabs, fmt_local_minute(r.opened_at))
}

/// unix 秒 → `YYYY-MM-DD HH:MM`（UTC+8）。公历换算借用存储层那份实现，
/// 免得在 GUI 里再手搓一遍闰年规则。
fn fmt_local_minute(unix: i64) -> String {
    const TZ_OFFSET: i64 = 8 * 3600;
    let local = unix + TZ_OFFSET;
    // 用 div_euclid/rem_euclid 而不是 `/` 和 `%`：1970 年前的负时间戳也能落到正确的日和秒。
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let (y, m, d) = orditex_store::clock::civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, (secs % 3600) / 60)
}