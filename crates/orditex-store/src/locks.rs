//! 单写者文件锁：`.orditex/locks/<slug>.lock`（内容为 pid + ts，契约 03 §1）。
//!
//! - `try_lock`：拿不到就返回 `Locked(4)`（调用方等待或提示用户让出），**不静默覆盖**；
//! - `release`：只删自己的锁，别人的锁一律 `Locked(4)`；
//! - `steal_if_stale`：持锁进程已死（或锁太旧）时才抢占，返回是否抢到。
//!
//! 「进程是否活着」在 Windows 上用 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`，
//! 其它平台看 `/proc/<pid>`；两处都不引入第三方依赖。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use orditex_core::layout::doc_slug;
use orditex_core::{OrditexError, Result};
use serde::{Deserialize, Serialize};

use crate::atomic::remove_file;
use crate::clock;
use crate::util::{ensure_dir, io_error, join_rel, normalize_rel, read_bytes};

/// 接管令牌的有效期：拿着令牌的进程崩了，超过这个时间就让别人重试。
pub(crate) const CLAIM_TTL: Duration = Duration::from_secs(30);

static LOCK_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 原子发布完整锁记录：先写同目录唯一临时文件 → flush → fsync 全部内容 → 无覆盖地原子发布到 `.lock`。
/// 不再 `create_new(.lock)` 后分步写内容，因此任何竞争进程只会看到「不存在」或「完整记录」，
/// 不会看到空/半截锁而被误判 pid=0 死锁抢占。临时文件失败一律清理；绝不覆盖已存在锁。
fn publish_lock_file(path: &Path, json: &[u8]) -> Result<bool> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let fname = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "doc.lock".into());
    let n = LOCK_TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let tmp = dir.join(format!(".{fname}.{}.{}.tmp", std::process::id(), n));
    let write_result = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(json)?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_error(&tmp, e));
    }
    // std::fs::rename 在 Windows 也可能替换既有目标；这里统一用 hard_link 的
    // 「目标存在即 AlreadyExists」原子无覆盖发布，发布的是已经 fsync 的完整同一文件，再删临时名。
    let publish = std::fs::hard_link(&tmp, path).map(|_| ());
    match publish {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            Ok(false)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(io_error(path, e))
        }
    }
}

/// 默认「锁太旧」阈值：超过它就认为持有者已经不在了（崩溃没清理的情况）。
pub const DEFAULT_STALE_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: u32,
    pub ts: String,
    #[serde(default)]
    pub doc: String,
    /// 持有者进程的**创建时间**（FILETIME）。pid 会被系统复用，只看 pid 死活会把
    /// "复用了同一个 pid 的无关进程"当成持有者，于是崩溃遗留的锁永远挡住写入
    /// （2026-12-14 真机踩到：pid 13528 早就死了，但拿到同号的新进程让它看起来还活着）。
    #[serde(default)]
    pub pid_start: Option<u64>,
}

impl LockInfo {
    pub fn new(doc: &str, pid: u32, ts: SystemTime) -> Self {
        Self {
            pid,
            ts: clock::rfc3339(ts),
            doc: normalize_rel(doc),
            pid_start: process_start_time(pid),
        }
    }

    pub fn age(&self, now: SystemTime) -> Option<Duration> {
        let t = clock::parse_rfc3339(&self.ts)?;
        now.duration_since(t).ok()
    }

    pub fn describe(&self) -> String {
        format!("pid {} @ {}", self.pid, self.ts)
    }
}

/// 接管旧锁的年龄上限：只用来兜"pid 被复用"这种极端情况，给宽一点（7 天）
const RECLAIM_AFTER: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// 一把已持有的锁。`Drop` 时只删自己那把（被抢占后不会误删别人的）。
#[derive(Debug)]
pub struct DocLock {
    manager: LockManager,
    doc: String,
    info: LockInfo,
    released: bool,
}

impl DocLock {
    pub fn doc(&self) -> &str {
        &self.doc
    }

    pub fn info(&self) -> &LockInfo {
        &self.info
    }

    pub fn path(&self) -> PathBuf {
        self.manager.path_for(&self.doc)
    }

    /// 显式释放（成功后再 drop 不会重复删）。
    pub fn release(mut self) -> Result<()> {
        let r = self.manager.release_matching(&self.doc, &self.info.ts);
        self.released = true;
        r
    }
}

impl Drop for DocLock {
    fn drop(&mut self) {
        if !self.released {
            let _ = self.manager.release_matching(&self.doc, &self.info.ts);
        }
    }
}

#[derive(Debug, Clone)]
pub struct LockManager {
    root: PathBuf,
}

impl LockManager {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self { root: project_root.as_ref().to_path_buf() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(".orditex").join("locks")
    }

    pub fn path_for(&self, doc: &str) -> PathBuf {
        self.dir().join(format!("{}.lock", doc_slug(&self.key_for(doc))))
    }

    /// 锁的键：优先用**真实路径**（解开 junction / 硬链接 / 别名路径）。
    ///
    /// 以前直接拿传入的字符串算 slug，于是 `link/a.md`（junction → sub）和 `sub/a.md`
    /// 是两把不同的锁，单写者互斥形同虚设（DS-07：经联接写同一文件能成功）。
    fn key_for(&self, doc: &str) -> String {
        let rel = normalize_rel(doc);
        let abs = self.root.join(&rel);
        // 文件不存在（新建）或解析失败：用调用方给的字符串
        let Ok(real) = std::fs::canonicalize(&abs) else {
            return rel;
        };
        let root_real = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        match real.strip_prefix(&root_real) {
            Ok(r) => normalize_rel(&r.to_string_lossy()),
            // 指到工程外面：还是按原字符串（工程内路径已经涵盖了）
            Err(_) => rel,
        }
    }

    /// 抢锁。已被别人持有 → `Locked(4)`。
    pub fn try_lock(&self, doc: &str) -> Result<DocLock> {
        self.try_lock_inner(doc, true)
    }

    /// `allow_reclaim`：遇到**持有者已经不在**的旧锁时，接管一次（只重试一次）。
    ///
    /// 以前不接管：进程被 `taskkill /F` / 崩溃之后，锁文件留在盘上，
    /// 之后不论是 GUI 再次打开还是 agent 写入，都只能看到 `locked`，**人工删文件才能恢复**。
    /// 崩溃恢复要的就是"下一个人能接着干"。
    ///
    /// 判定只按 **pid 是否还活着**，不看锁的年龄：一次长时间写作本来就会拿很久的锁，
    /// 按年龄接管会把正在编辑的人的锁抢走。
    fn try_lock_inner(&self, doc: &str, allow_reclaim: bool) -> Result<DocLock> {
        let doc = normalize_rel(doc);
        if doc.is_empty() {
            return Err(OrditexError::general("锁缺少文档路径"));
        }
        ensure_dir(&self.dir())?;
        // 锁文件里的 `doc` 也记真实路径：两个别名指向同一份文档时，报错文案才对得上
        let key = self.key_for(&doc);
        let path = self.path_for(&doc);
        let info = LockInfo::new(&key, std::process::id(), clock::now());
        let mut json = serde_json::to_vec(&info)
            .map_err(|e| OrditexError::general(format!("锁序列化失败: {e}")))?;
        json.push(b'\n');

        match publish_lock_file(&path, &json) {
            Ok(true) => Ok(DocLock { manager: self.clone(), doc, info, released: false }),
            Ok(false) => {
                let holder = self.read(&doc).unwrap_or(None);
                // 持有者已经不在了（崩溃 / 被强杀）→ 接管，别让用户手工删锁文件。
                // 复用 `steal_if_stale`：它按 pid 死活 + 年龄判定；年龄给得很宽
                // （一次长时间写作本来就会拿很久的锁，按年龄抢会抢走活人的锁）。
                // 接管成功：`steal_if_stale` 已经把**我们的**锁写进去了（排他接管，ST-16），
                // 这里直接返回；以前是「删掉再重抢」，两个进程会互相删掉对方刚建的锁。
                if allow_reclaim && self.steal_if_stale(&doc, RECLAIM_AFTER).unwrap_or(false) {
                    if let Ok(Some(info)) = self.read(&doc) {
                        if info.pid == std::process::id() {
                            return Ok(DocLock { manager: self.clone(), doc, info, released: false });
                        }
                    }
                    return Err(OrditexError::locked(format!(
                        "{} 刚被别人接管了，稍后重试",
                        path.display()
                    )));
                }
                let who = holder.map(|h| h.describe()).unwrap_or_else(|| "内容不可读".to_string());
                // 文案要点明**哪篇文档**、以及**怎么办**（DS-14）：以前只给锁文件路径，
                // 用户看到 `.orditex/locks/xxx.lock` 根本对不上自己正在改的那篇。
                Err(OrditexError::locked(format!(
                    "文档 {doc} 正被另一个写者持有（{who}）：等它保存并让出，或在那边执行 doc.close 释放",
                )))
            }
            Err(e) => Err(e),
        }
    }

    pub fn read(&self, doc: &str) -> Result<Option<LockInfo>> {
        let path = self.path_for(doc);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = read_bytes(&path)?;
        if bytes.is_empty() || bytes.iter().all(|b| b.is_ascii_whitespace()) || serde_json::from_slice::<LockInfo>(&bytes).is_err() {
            // LOCK-M01：空/残缺锁文件绝不当成 pid=0 死锁自动抢占（可能只是旧实现发布到一半）。
            // 现在发布端已原子化，若磁盘仍出现损坏/空锁，只可能是异常残留：保留原文件、明确报错，由用户核对清理。
            return Err(OrditexError::locked(format!(
                "锁文件损坏或为空，无法确认持有者，不自动抢占：{}（核对无写者后可手动移除）",
                path.display()
            )));
        }
        Ok(serde_json::from_slice::<LockInfo>(&bytes).ok())
    }

    pub fn is_held(&self, doc: &str) -> Result<bool> {
        Ok(self.read(doc)?.is_some())
    }

    /// 删锁（只删自己的）。不是自己的锁 → `Locked(4)`，防止踩掉别人的。
    pub fn release(&self, doc: &str) -> Result<bool> {
        let path = self.path_for(doc);
        match self.read(doc)? {
            None => Ok(false),
            Some(info) if info.pid == std::process::id() => {
                remove_file(&path)?;
                Ok(true)
            }
            Some(info) => Err(OrditexError::locked(format!(
                "{} 的锁属于 pid {}，本进程（pid {}）不释放别人的锁",
                normalize_rel(doc),
                info.pid,
                std::process::id()
            ))),
        }
    }

    fn release_matching(&self, doc: &str, ts: &str) -> Result<()> {
        if let Some(info) = self.read(doc)? {
            if info.pid == std::process::id() && info.ts == ts {
                remove_file(&self.path_for(doc))?;
            }
        }
        Ok(())
    }

    /// 只有当锁的持有者已死、或锁比 `stale_after` 更旧时才抢占。
    /// 返回是否抢到（`false` = 锁仍然有效）。
    pub fn steal_if_stale(&self, doc: &str, stale_after: Duration) -> Result<bool> {
        let doc = normalize_rel(doc);
        ensure_dir(&self.dir())?;
        // **排他接管**（ST-16）：先抢一张「接管令牌」（`<lock>.claim`，`create_new` 排他）。
        //
        // 试过两种错的做法：
        //   1. 读旧锁 → `write_atomic` 覆盖：两个人同时接管时互相覆盖，都以为自己持锁；
        //   2. 读旧锁 → `rename` 挪走：rename 本身排他，但**判断和动作之间有时差**——
        //      A 抢完重建了锁，B 拿旧判断去 rename，挪走的其实是 A 那把新锁。
        // 令牌把整段「判断 → 删旧 → 建新」都关进临界区，才不会出错。
        let claim = self.claim_path(&doc);
        if !self.acquire_claim(&claim)? {
            return Ok(false);
        }
        let result = (|| -> Result<bool> {
            let Some(info) = self.read(&doc)? else { return Ok(false) };
            let now = clock::now();
            if !is_stale(&info, now, stale_after) {
                return Ok(false);
            }
            let path = self.path_for(&doc);
            // 临界区内没有别的接管者，也没有人能凭 create_new 建锁（文件还在），所以这里的旧锁
            // 还是刚才判定过期的那一把。
            let _ = std::fs::remove_file(&path);
            let mine = LockInfo::new(&doc, std::process::id(), now);
            let mut json = serde_json::to_vec(&mine)
                .map_err(|e| OrditexError::general(format!("锁序列化失败: {e}")))?;
            json.push(b'\n');
            // 同样用「临时完整文件 → fsync → 原子无覆盖发布」，不留空锁窗口。
            publish_lock_file(&path, &json)
        })();
        let _ = std::fs::remove_file(&claim);
        result
    }

    fn claim_path(&self, doc: &str) -> PathBuf {
        self.dir().join(format!("{}.claim", doc_slug(&self.key_for(doc))))
    }

    /// 抢接管令牌。拿着令牌的进程崩了会留下僵尸令牌 → 超过 [`CLAIM_TTL`] 就当它死了。
    fn acquire_claim(&self, claim: &Path) -> Result<bool> {
        match OpenOptions::new().write(true).create_new(true).open(claim) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let expired = std::fs::metadata(claim)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
                    .map(|age| age > CLAIM_TTL)
                    .unwrap_or(false);
                if expired {
                    let _ = std::fs::remove_file(claim);
                    return match OpenOptions::new().write(true).create_new(true).open(claim) {
                        Ok(_) => Ok(true),
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                        Err(e) => Err(io_error(claim, e)),
                    };
                }
                Ok(false)
            }
            Err(e) => Err(io_error(claim, e)),
        }
    }

    /// 清掉所有死锁（启动时扫一遍）。返回被清理的文档路径。
    pub fn sweep_stale(&self, stale_after: Duration) -> Result<Vec<String>> {
        let dir = self.dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let now = clock::now();
        let mut removed = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| io_error(&dir, e))? {
            let entry = entry.map_err(|e| io_error(&dir, e))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("lock") {
                continue;
            }
            let Ok(bytes) = read_bytes(&path) else { continue };
            // 空/残缺锁文件不是「死锁证据」：跳过并保留，绝不自动删。
            let Ok(info) = serde_json::from_slice::<LockInfo>(&bytes) else { continue };
            if is_stale(&info, now, stale_after) {
                let doc = if info.doc.is_empty() { path.display().to_string() } else { info.doc.clone() };
                remove_file(&path)?;
                removed.push(doc);
            }
        }
        removed.sort();
        Ok(removed)
    }

    /// 相对文档路径对应的锁文件是否存在（不解析内容）。
    pub fn exists(&self, doc: &str) -> bool {
        self.path_for(doc).exists()
    }

    /// 锁文件路径是否落在工程内（防御：doc 越界时 `try_lock` 前先挡掉）。
    pub fn resolve(&self, doc: &str) -> Result<PathBuf> {
        join_rel(&self.root, doc)
    }
}

/// 锁是否该被抢占：进程已死 → 是；否则看年龄。
pub fn is_stale(info: &LockInfo, now: SystemTime, stale_after: Duration) -> bool {
    if info.pid == 0 {
        return true;
    }
    if !pid_alive(info.pid) {
        return true;
    }
    // pid 活着但**不是同一个进程**（系统复用了号）→ 当死锁处理。
    // 两道判据：
    //   1. 锁里记了 `pid_start`，和当前同号进程的创建时间对不上；
    //   2. 旧锁没有 `pid_start`（老版本写的）：锁是在 `ts` 写的，持有它的进程
    //      必须**在锁之前就已存在**；同号新进程的创建时间必然晚于锁的时间戳。
    let now_start = process_start_time(info.pid);
    if let (Some(recorded), Some(cur)) = (info.pid_start, now_start) {
        if recorded != cur {
            return true;
        }
    }
    if info.pid_start.is_none() {
        if let (Some(cur), Some(lock_ts)) = (now_start, clock::parse_rfc3339(&info.ts)) {
            if let Ok(lock_unix) = lock_ts.duration_since(std::time::UNIX_EPOCH) {
                // 2 秒容差：锁文件内容和进程创建时间都是同一秒里的事
                if cur > lock_unix.as_secs() + 2 {
                    return true;
                }
            }
        }
    }
    match info.age(now) {
        Some(age) => age > stale_after,
        // ts 认不出来：保守地当作死锁（否则崩溃残留永远挡路）。
        None => true,
    }
}

/// 进程创建时间（识破 pid 复用用）；平台不支持时返回 None。
pub fn process_start_time(pid: u32) -> Option<u64> {
    platform::process_start_time(pid)
}

/// 进程是否还活着。
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    platform::pid_alive(pid)
}

#[cfg(windows)]
mod platform {
    use core::ffi::c_void;

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub fn pid_alive(pid: u32) -> bool {
        // 只看 `OpenProcess` 成功是不够的：**进程已经退出、但对象还没被回收**时
        // （崩溃/被 taskkill 之后很常见），OpenProcess 依然成功，于是崩溃遗留的锁
        // 永远"看起来有主"，谁也接管不了（2026-12-14 真机踩到：pid 13528 早就没了，
        // `Get-CimInstance` 查不到，但这里一直返回 true）。
        // 正确判据是拿退出码：STILL_ACTIVE(259) 才算活着。
        const STILL_ACTIVE: u32 = 259;
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            let _ = CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }

    /// 进程创建时间（**unix 秒**）。用来识破"pid 被复用"。
    pub fn process_start_time(pid: u32) -> Option<u64> {
        if pid == 0 {
            return None;
        }
        unsafe extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn GetProcessTimes(h: *mut c_void, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
            let ok = GetProcessTimes(handle, &mut c, &mut e, &mut k, &mut u);
            let _ = CloseHandle(handle);
            if ok == 0 {
                return None;
            }
            // FILETIME(1601, 100ns) → unix 秒
            let secs = c / 10_000_000;
            Some(secs.saturating_sub(11_644_473_600))
        }
    }
}

#[cfg(unix)]
mod platform {
    pub fn pid_alive(pid: u32) -> bool {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }

    /// Linux：/proc/<pid>/stat 第 22 字段是"开机后的时钟滴答数"，配合 /proc/stat 的 btime 换成 unix 秒
    pub fn process_start_time(pid: u32) -> Option<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let tail = stat.rsplit(')').next()?;
        let ticks: u64 = tail.split_whitespace().nth(19)?.parse().ok()?;
        let btime: u64 = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find(|l| l.starts_with("btime "))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        Some(btime + ticks / 100) // CLK_TCK 一般是 100
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    pub fn pid_alive(_pid: u32) -> bool {
        // 未知平台：无法判断，保守地当活着（只靠 ts 判死锁）。
        true
    }

    pub fn process_start_time(_pid: u32) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::remove_dir_all_force;

    fn tmpdir(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("locks-{tag}-{}", std::process::id()));
        remove_dir_all_force(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_lock(dir: &Path, doc: &str, pid: u32, ts: SystemTime) {
        let lm = LockManager::new(dir);
        std::fs::create_dir_all(lm.dir()).unwrap();
        let info = LockInfo::new(doc, pid, ts);
        std::fs::write(lm.path_for(doc), serde_json::to_vec(&info).unwrap()).unwrap();
    }

    /// 崩溃留下的锁（持有者 pid 已经不存在）必须能被下一个写者接管。
    /// 已经退出的进程**不能**被当成活的（哪怕它的对象还在：崩溃后很常见）。
    /// 这条不钉住的话，崩溃遗留的锁永远没人能接管（2026-12-14 真机踩过）。
    #[test]
    fn exited_process_is_not_alive_even_if_object_lingers() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "exit", "0"])
            .spawn()
            .expect("能启动一个短命子进程");
        let pid = child.id();
        let _ = child.wait(); // 已经退出，但 Child 还握着句柄（进程对象还没回收）
        assert!(
            !pid_alive(pid),
            "pid {pid} 已经退出，pid_alive 不该说它活着（否则崩溃遗留的锁永远解不开）"
        );
        drop(child);
    }

    #[test]
    fn lock_from_dead_pid_is_reclaimed() {
        let dir = tmpdir("reclaim");
        let m = LockManager::new(&dir);
        std::fs::create_dir_all(m.dir()).unwrap();
        let stale = LockInfo::new("a.md", 999_999, clock::now());
        let mut f = std::fs::File::create(m.path_for("a.md")).unwrap();
        use std::io::Write;
        f.write_all(&serde_json::to_vec(&stale).unwrap()).unwrap();
        drop(f);
        let got = m.try_lock("a.md");
        assert!(got.is_ok(), "死锁应当被接管，实际 {:?}", got.err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 活着的写者的锁不能被抢（两个人同时写一份文件 = 互相覆盖）。
    #[test]
    fn lock_from_live_pid_is_not_reclaimed() {
        let dir = tmpdir("no-reclaim");
        let m = LockManager::new(&dir);
        let held = m.try_lock("a.md").expect("先自己拿一次");
        let second = m.try_lock("a.md");
        assert!(second.is_err(), "第二个写者应当被拒");
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn current_process_is_alive_and_fake_pid_is_dead() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        assert!(!pid_alive(0xFFFF_FF00), "不存在的 pid 应判死");
    }

    #[test]
    fn try_lock_then_second_writer_is_locked() {
        let dir = tmpdir("try");
        let lm = LockManager::new(&dir);
        let doc = "第一卷/第一章.md";
        let lock = lm.try_lock(doc).unwrap();
        assert!(lm.is_held(doc).unwrap());
        assert_eq!(lm.read(doc).unwrap().unwrap().pid, std::process::id());

        let err = lm.try_lock(doc).unwrap_err();
        assert_eq!(err.code, orditex_core::ErrCode::Locked);
        assert_eq!(err.exit_code(), 4);
        assert!(err.message.contains("pid"));

        lock.release().unwrap();
        assert!(!lm.is_held(doc).unwrap());
        let again = lm.try_lock(doc).unwrap();
        drop(again);
        // Drop 也要清理干净
        assert!(!lm.is_held(doc).unwrap());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn release_refuses_other_pids_lock() {
        let dir = tmpdir("other");
        let lm = LockManager::new(&dir);
        write_lock(&dir, "a.md", 0xFFFF_FF00, clock::now());
        let err = lm.release("a.md").unwrap_err();
        assert_eq!(err.code, orditex_core::ErrCode::Locked);
        assert!(lm.is_held("a.md").unwrap());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn steal_dead_lock_and_keep_live_lock() {
        let dir = tmpdir("steal");
        let lm = LockManager::new(&dir);
        let fresh = clock::now();
        let hour = Duration::from_secs(3600);

        // 死进程刚写的锁：pid 已死 → 可抢占
        write_lock(&dir, "a.md", 0xFFFF_FF00, fresh);
        assert!(lm.steal_if_stale("a.md", hour).unwrap());
        assert_eq!(lm.read("a.md").unwrap().unwrap().pid, std::process::id());

        // 自己（活着）刚写的锁 → 不抢
        write_lock(&dir, "b.md", std::process::id(), fresh);
        assert!(!lm.steal_if_stale("b.md", hour).unwrap());
        // 活进程但锁很旧 → 按年龄抢
        assert!(lm.steal_if_stale("b.md", Duration::from_secs(0)).unwrap());

        // 没有锁 → 没得抢
        assert!(!lm.steal_if_stale("c.md", hour).unwrap());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn sweep_removes_only_dead_locks() {
        let dir = tmpdir("sweep");
        let lm = LockManager::new(&dir);
        write_lock(&dir, "dead.md", 0xFFFF_FF00, clock::now());
        write_lock(&dir, "alive.md", std::process::id(), clock::now());
        let removed = lm.sweep_stale(Duration::from_secs(3600)).unwrap();
        assert_eq!(removed, vec!["dead.md".to_string()]);
        assert!(lm.is_held("alive.md").unwrap());
        remove_dir_all_force(&dir);
    }

    #[test]
    fn corrupt_or_empty_lock_is_preserved_and_never_reclaimed() {
        let dir = tmpdir("corrupt");
        let lm = LockManager::new(&dir);
        std::fs::create_dir_all(lm.dir()).unwrap();
        for bytes in [b"{\"pid\":12".as_slice(), b"".as_slice(), b"   \n".as_slice()] {
            std::fs::write(lm.path_for("a.md"), bytes).unwrap();
            let err = lm.read("a.md").unwrap_err();
            assert_eq!(err.code, orditex_core::ErrCode::Locked);
            assert!(lm.steal_if_stale("a.md", Duration::from_secs(3600)).is_err(), "残缺锁不可自动抢占");
            assert!(lm.try_lock("a.md").is_err(), "残缺锁挡住新写者，等待人工核对");
            assert_eq!(std::fs::read(lm.path_for("a.md")).unwrap(), bytes, "残缺证据原样保留");
            assert!(lm.sweep_stale(Duration::from_secs(0)).unwrap().is_empty(), "sweep 不删残缺锁");
            assert_eq!(std::fs::read(lm.path_for("a.md")).unwrap(), bytes);
        }
        remove_dir_all_force(&dir);
    }

    /// LOCK-M01 并发：多线程同时抢同一把锁，恰好一个成功；持锁期间锁文件从第一可见瞬间就是完整记录，
    /// 不存在空文件窗口；落败者全部 Locked；释放后可再次唯一成功，且无临时文件残留。
    #[test]
    fn concurrent_try_lock_is_single_writer_and_never_publishes_empty_file() {
        let dir = tmpdir("concurrent");
        let lm = LockManager::new(&dir);
        for round in 0..40 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(12));
            let mut threads = Vec::new();
            for _ in 0..12 {
                let lm2 = lm.clone();
                let b = barrier.clone();
                let doc = format!("race-{round}.md");
                threads.push(std::thread::spawn(move || {
                    b.wait();
                    lm2.try_lock(&doc)
                }));
            }
            let mut held = Vec::new();
            let mut locked_errs = 0;
            for t in threads {
                match t.join().unwrap() {
                    Ok(l) => held.push(l),
                    Err(e) => { assert_eq!(e.code, orditex_core::ErrCode::Locked, "{e}"); locked_errs += 1; }
                }
            }
            assert_eq!(held.len(), 1, "round {round}: 单写者必须恰好一个赢家，实际 {}，落败 {locked_errs}", held.len());
            assert_eq!(locked_errs, 11);
            let doc = format!("race-{round}.md");
            let bytes = std::fs::read(lm.path_for(&doc)).unwrap();
            assert!(serde_json::from_slice::<LockInfo>(&bytes).is_ok(), "持锁文件在任意可读时刻都已是完整 JSON");
            drop(held);
            let leftovers: Vec<_> = std::fs::read_dir(lm.dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
            assert!(leftovers.is_empty(), "临时锁文件应全部清理：{leftovers:?}");
        }
        remove_dir_all_force(&dir);
    }
}
