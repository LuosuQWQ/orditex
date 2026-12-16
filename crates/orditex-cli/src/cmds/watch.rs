//! watch：文件系统变更 → JSON Lines（契约 05 §5 的事件格式）。
//!
//! ```text
//! {"event":"changed","path":"第一卷/第一章.md","hash":"ab12cd34...","ts":"2026-12-10T19:30:12Z"}
//! ```
//!
//! - 一行一个事件，写完立即 flush（`head -5` 这类管道立刻有输出）；
//! - stdout 被关闭（管道断开）时干净退出 0；
//! - `--limit N` 收满 N 个事件就退出（测试与批处理用）；`--once` 只比一轮。
//!
//! 事件来源分两档，输出格式一档：
//! - **Windows**：`ReadDirectoryChangesW`（原始 FFI，不引 crate）等内核通知，
//!   平时完全睡着，不再每 300ms 把整个工程 stat 一遍；
//! - **其它平台**：退回定时轮询（旧实现原样保留，行为一致）。
//!
//! 两条路径共用同一个 [`Reporter`]：通知只当「该扫了」的信号，真正的
//! created / changed / removed 一律由**扫描差异**判定。这样重命名、一次保存写两次、
//! 批量替换都不会变成重复或丢失的事件，JSONL 契约对下游脚本保持不变。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use orditex_core::CommandId;
use serde_json::json;

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    mtime: u64,
    len: u64,
}

fn scan(root: &Path) -> BTreeMap<String, Stamp> {
    let mut out = BTreeMap::new();
    for (path, ts) in ctx::walk_docs(root) {
        let Ok(md) = std::fs::metadata(&path) else { continue };
        let mtime = ts
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let rel = ctx::rel_of(root, &path).unwrap_or_else(|| path.display().to_string());
        out.insert(rel, Stamp { mtime, len: md.len() });
    }
    out
}

/// 前后两次扫描的差异 → 待发事件（已排序，输出可复现）。
///
/// 抽成纯函数的原因：事件语义是这条命令对外的契约，必须能脱离文件系统测。
fn diff_events(
    prev: &BTreeMap<String, Stamp>,
    now: &BTreeMap<String, Stamp>,
) -> Vec<(String, String)> {
    let mut events: Vec<(String, String)> = Vec::new();
    for (rel, st) in now {
        match prev.get(rel) {
            None => events.push(("created".to_string(), rel.clone())),
            Some(p) if p != st => events.push(("changed".to_string(), rel.clone())),
            _ => {}
        }
    }
    for rel in prev.keys() {
        if !now.contains_key(rel) {
            events.push(("removed".to_string(), rel.clone()));
        }
    }
    events.sort();
    events
}

/// 把一条文件系统通知里的路径归一化成「工程内相对路径」；用不上的一条返回 `None`。
///
/// 三个过滤条件与 [`ctx::walk_docs`] 完全一致，否则会出现两种坏情况：
/// 我们自己写 `.orditex/` 又触发一轮事件（自激抖动），或者为一张 pdf 报 `changed`
/// 而扫描结果里根本没有它（假事件）。
fn event_rel(root: &Path, abs: &Path) -> Option<String> {
    let rel = ctx::rel_of(root, abs)?;
    for seg in rel.split('/') {
        if seg.starts_with('.') || seg == "node_modules" || seg == "target" || seg == "assets" {
            return None;
        }
    }
    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ctx::DOC_EXT_LIST.contains(&ext.as_str()) {
        return None;
    }
    Some(rel)
}

fn hash_of(root: &Path, rel: &str) -> String {
    let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    match std::fs::read(&abs) {
        Ok(bytes) => {
            let text = orditex_store::encoding::decode(&bytes).text;
            ctx::hex(ctx::hash_text(&text))
        }
        Err(_) => "0000000000000000".to_string(),
    }
}

fn emit(event: &str, rel: &str, hash: &str) -> bool {
    let line = json!({
        "event": event,
        "path": rel,
        "hash": hash,
        "ts": orditex_store::rfc3339(orditex_store::clock::now()),
    })
    .to_string();
    crate::out::out_line(&format!("{line}\n"))
}

/// 事件合并器：把一次保存引起的多段抖动合成一条输出。
///
/// 判据是「静置」——距最后一条事件超过 `--settle-ms` 才算这批完了。
/// 一次保存往往不是原子的一步：truncate+write、write+rename、同步盘再回写一遍，
/// 会连着来好几条通知，逐条输出就是同一条改动报三次。
// 非 Windows 上只有通知路径用它（轮询靠扫描前后差异），那边允许它「没人用」。
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Default)]
struct Batch {
    pending: BTreeSet<String>,
    last: Option<Instant>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Batch {
    fn push(&mut self, rel: impl Into<String>, at: Instant) {
        self.pending.insert(rel.into());
        self.last = Some(at);
    }

    fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// 距最后一条事件已满 `settle`（或本来就空）→ 可以输出了。
    fn settled(&self, now: Instant, settle: Duration) -> bool {
        match self.last {
            Some(t) => now.duration_since(t) >= settle,
            None => true,
        }
    }

    fn drain(&mut self) -> Vec<String> {
        self.last = None;
        std::mem::take(&mut self.pending).into_iter().collect()
    }
}

/// 扫描 + 发事件的公共部分。两条事件来源（通知 / 轮询）都只驱动它。
struct Reporter {
    root: PathBuf,
    prev: BTreeMap<String, Stamp>,
    emitted: usize,
    limit: Option<usize>,
}

impl Reporter {
    fn new(root: PathBuf, limit: Option<usize>) -> Self {
        let prev = scan(&root);
        Self { root, prev, emitted: 0, limit }
    }

    fn file_count(&self) -> usize {
        self.prev.len()
    }

    /// 只看不动：盘上是否已经和上一轮不一样（轮询与兜底重扫用）。
    fn changed(&self) -> bool {
        scan(&self.root) != self.prev
    }

    /// 扫一遍、把差异发出去。
    /// 返回 `Some(原因)` 表示该收工：stdout 被关闭，或者已经收满 `--limit`。
    fn flush(&mut self) -> Res<Option<&'static str>> {
        let now = scan(&self.root);
        for (event, rel) in diff_events(&self.prev, &now) {
            let hash = if event == "removed" {
                "0000000000000000".to_string()
            } else {
                hash_of(&self.root, &rel)
            };
            if !emit(&event, &rel, &hash) {
                // stdout 关了（`| head -5`）：干净退出
                return Ok(Some("stdout closed"));
            }
            self.emitted += 1;
            if let Some(l) = self.limit {
                if self.emitted >= l {
                    return Ok(Some("limit"));
                }
            }
        }
        self.prev = now;
        Ok(None)
    }
}

fn summary(rep: &Reporter, reason: &str) -> Outcome {
    Outcome::new(json!({ "events": rep.emitted, "stopped": reason }))
}

pub fn watch(id: CommandId, args: &Args) -> Res<Outcome> {
    let root = match args.positional(0).or_else(|| args.get("root")) {
        Some(r) => ctx::absolute(Path::new(r)),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.is_dir() {
        return Err(Fail::not_found(format!("监听根目录不存在: {}", root.display())));
    }
    let interval = Duration::from_millis(args.usize_of("interval-ms")?.unwrap_or(300).max(20) as u64);
    // 变化之后等多久再确认（把一次保存的多段状态合成一条事件）
    let settle = Duration::from_millis(args.usize_of("settle-ms")?.unwrap_or(120) as u64);
    let limit = args.usize_of("limit")?;
    let once = args.bool_of("once").unwrap_or(false);

    let mut rep = Reporter::new(root.clone(), limit);
    let mode = if cfg!(windows) { "ReadDirectoryChangesW" } else { "轮询" };
    crate::out::diag(&format!(
        "watch  {}（{} 个正文文件，{mode}，合并窗口 {}ms）\n",
        root.display(),
        rep.file_count(),
        settle.as_millis()
    ));

    #[cfg(windows)]
    {
        match native::Watcher::open(&root) {
            Ok(w) => return run_native(&mut rep, w, settle, interval, once),
            // 网络盘、只读目录、被安全软件拦下：拿不到通知不是致命错误，
            // 退回轮询照样能用（旧的 --interval-ms 就是这个含义）。
            Err(e) => crate::out::diag(&format!(
                "ReadDirectoryChangesW 不可用（{e}），退回轮询\n"
            )),
        }
    }
    let _ = id;
    run_poll(&mut rep, interval, settle, once)
}

/// 轮询实现（非 Windows，以及 Windows 上拿不到目录句柄时的退路）。
fn run_poll(rep: &mut Reporter, interval: Duration, settle: Duration, once: bool) -> Res<Outcome> {
    loop {
        std::thread::sleep(interval);
        // 一次保存往往不是原子的一步：truncate+write、或者 write+rename，
        // 轮询可能先看到"空文件"再看到"最终内容"，于是同一文件报两次 changed。
        // 做法：一旦发现差异，先静置 settle 毫秒再重新扫一遍，只报"稳定之后"的状态。
        if rep.changed() {
            std::thread::sleep(settle);
        }
        if let Some(reason) = rep.flush()? {
            return Ok(summary(rep, reason));
        }
        if once {
            return Ok(summary(rep, "once"));
        }
    }
}

/// 通知驱动实现：等内核通知 → 静置合并 → 全量扫一遍出事件。
#[cfg(windows)]
fn run_native(
    rep: &mut Reporter,
    mut w: native::Watcher,
    settle: Duration,
    interval: Duration,
    once: bool,
) -> Res<Outcome> {
    let mut batch = Batch::default();
    // 主路径靠通知即时醒来，**不扫盘**；只有「一连串超时、一点消息都没有」时才怀疑
    // 网络盘 / 挂载点把通知吃掉了，按慢节拍（10 个 interval，最少 2s）兜底重扫一次。
    // 旧轮询是每 300ms 扫一遍，这里的空闲开销低一个数量级。
    let fallback = (interval * 10).max(Duration::from_secs(2));
    let mut next_fallback = Instant::now() + fallback;
    loop {
        let mut heard = false;
        match w.wait(interval)? {
            native::Wake::Timeout => {}
            native::Wake::Changed(paths) => {
                // 空列表 = 内核缓冲区溢出（整段通知被丢弃）：也得当"有变化"，
                // 因为 flush 本身就是全量重扫，能把这波改动捞回来。
                heard = true;
                for raw in &paths {
                    if let Some(rel) = event_rel(&rep.root, &rep.root.join(raw)) {
                        batch.push(rel, Instant::now());
                    }
                }
            }
        }
        // 静置合并。上限取 8 个 settle 窗口：持续写入（同步盘回写、批量脚本）时
        // 也许一直不安静，那就别等了，先把这批发出去。
        let deadline = Instant::now() + settle.max(Duration::from_millis(20)) * 8;
        while !batch.is_empty() && !batch.settled(Instant::now(), settle) {
            if Instant::now() >= deadline {
                break;
            }
            match w.wait(settle)? {
                native::Wake::Timeout => break,
                native::Wake::Changed(paths) => {
                    heard = true;
                    if paths.is_empty() {
                        // 又溢出：别再等安静了，直接全量扫
                        break;
                    }
                    for raw in &paths {
                        if let Some(rel) = event_rel(&rep.root, &rep.root.join(raw)) {
                            batch.push(rel, Instant::now());
                        }
                    }
                }
            }
        }
        if heard || !batch.is_empty() {
            batch.drain();
            if let Some(reason) = rep.flush()? {
                return Ok(summary(rep, reason));
            }
            // 通知链路是通的，兜底节拍顺延。
            next_fallback = Instant::now() + fallback;
        } else if Instant::now() >= next_fallback {
            next_fallback = Instant::now() + fallback;
            if rep.changed() {
                // 静置一下，别把"写了一半"的状态当最终内容报出去。
                std::thread::sleep(settle);
                if let Some(reason) = rep.flush()? {
                    return Ok(summary(rep, reason));
                }
            }
        }
        if once {
            return Ok(summary(rep, "once"));
        }
    }
}

// ---------------------------------------------------------------- Windows FFI

#[cfg(windows)]
mod native {
    //! `ReadDirectoryChangesW` 的最小封装：一个目录句柄 + 一个手动复位的完成事件。
    //!
    //! 全部手写 FFI：本仓库不新增外部 crate（依赖链短、离线也能编）。
    //! 用 overlapped I/O 的原因：`ReadDirectoryChangesW` 同步版会一直阻塞，
    //! 没法同时做「等事件」和「到点兜底重扫」；挂上完成事件后就能对同一个句柄
    //! 用 `WaitForSingleObject(timeout)` 等，超时也醒。

    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    type Handle = *mut c_void;

    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;
    const OPEN_EXISTING: u32 = 3;
    /// 打开目录句柄必须带这个，否则 `CreateFileW` 对目录直接失败。
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const INVALID_HANDLE_VALUE: isize = -1;

    const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0000_0001;
    const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 0x0000_0002;
    const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0000_0008;
    const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0000_0010;
    const FILE_NOTIFY_CHANGE_CREATION: u32 = 0x0000_0040;
    /// 名字 / 目录 / 大小 / 写时间 / 创建时间全要：
    /// 少 LAST_WRITE 会漏掉「内容改了但字节数没变」的保存，少 FILE_NAME 会漏掉改名。
    const FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;

    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;
    const ERROR_IO_PENDING: i32 = 997;

    /// 64 KiB 约能装上千条路径。溢出时系统会整段丢弃这次通知，
    /// 所以调用方另有「超时兜底全量重扫」，不指望这个数字够大。
    const BUF_BYTES: usize = 64 * 1024;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sec: *mut c_void,
            disposition: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn ReadDirectoryChangesW(
            dir: Handle,
            buf: *mut c_void,
            buf_len: u32,
            subtree: i32,
            filter: u32,
            returned: *mut u32,
            overlapped: *mut Overlapped,
            completion: *mut c_void,
        ) -> i32;
        fn GetOverlappedResult(
            file: Handle,
            overlapped: *mut Overlapped,
            transferred: *mut u32,
            wait: i32,
        ) -> i32;
        fn CreateEventW(attr: *mut c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn ResetEvent(handle: Handle) -> i32;
        fn CancelIo(handle: Handle) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub(crate) struct Watcher {
        dir: Handle,
        event: Handle,
        buf: Vec<u8>,
        /// 必须在 Box 里：I/O 完成前内核握着这个地址，跟着栈走就会被踩。
        overlapped: Box<Overlapped>,
        armed: bool,
    }

    impl Watcher {
        pub(crate) fn open(dir: &Path) -> io::Result<Self> {
            // CreateFileW 只认 UTF-16 + 结尾 0；用 OsStrExt 而不是 to_string_lossy，
            // 免得非 UTF-8 的路径名被替换成 U+FFFD 之后打开另一个目录。
            let wide: Vec<u16> = dir
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle as isize == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // 手动复位事件：内核完成一次 I/O 就置位，我们取完结果自己 Reset。
            let event = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
            if event.is_null() {
                let err = io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                return Err(err);
            }
            let mut w = Self {
                dir: handle,
                event,
                buf: vec![0u8; BUF_BYTES],
                overlapped: Box::new(Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    offset_high: 0,
                    h_event: event,
                }),
                armed: false,
            };
            // 立刻挂上第一次读：从 open 到第一次 wait 之间发生的变化也不能漏。
            w.arm()?;
            Ok(w)
        }

        /// 挂一次 ReadDirectoryChangesW（overlapped）。缓冲区交给内核，完成时置位 event。
        fn arm(&mut self) -> io::Result<()> {
            let o = &mut *self.overlapped;
            o.internal = 0;
            o.internal_high = 0;
            o.offset = 0;
            o.offset_high = 0;
            let mut returned: u32 = 0;
            let ok = unsafe {
                ReadDirectoryChangesW(
                    self.dir,
                    self.buf.as_mut_ptr() as *mut c_void,
                    self.buf.len() as u32,
                    1, // 递归监视整个工程
                    FILTER,
                    &mut returned,
                    &mut *self.overlapped,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                // overlapped 模式下"已排队"就是返回 0 + ERROR_IO_PENDING，这不是失败。
                if err.raw_os_error() != Some(ERROR_IO_PENDING) {
                    self.armed = false;
                    return Err(err);
                }
            }
            self.armed = true;
            Ok(())
        }

        /// 最多等 `timeout`，返回这一批通知（空 = 超时，或被系统整段丢弃）。
        pub(crate) fn wait(&mut self, timeout: Duration) -> io::Result<Wake> {
            if !self.armed {
                self.arm()?;
            }
            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            match unsafe { WaitForSingleObject(self.event, ms) } {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => return Ok(Wake::Timeout),
                _ => return Err(io::Error::last_os_error()),
            }
            let mut transferred: u32 = 0;
            let ok = unsafe {
                GetOverlappedResult(self.dir, &mut *self.overlapped, &mut transferred, 0)
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                self.armed = false;
                unsafe { ResetEvent(self.event) };
                return Err(err);
            }
            // 0 字节 = 这一波改动多到缓冲区装不下，系统整段丢弃了；只能靠全量重扫找回来，
            // 所以照样报"有变化"，只是路径列表是空的。
            let paths = if transferred == 0 {
                Vec::new()
            } else {
                parse_names(&self.buf[..transferred as usize])
            };
            unsafe { ResetEvent(self.event) };
            self.armed = false;
            // 立刻重新挂上：从取结果到下一轮 wait 之间的变化同样不能漏。
            self.arm()?;
            Ok(Wake::Changed(paths))
        }
    }

    /// `WaitForSingleObject` 的三种结果里，两种要区分开：
    /// 超时 = 真的没动静；有通知 = 该扫了（`paths` 为空说明溢出）。
    pub(crate) enum Wake {
        Timeout,
        Changed(Vec<PathBuf>),
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            // 先取消挂起的读，再关句柄：否则内核可能往已释放的缓冲区里写。
            unsafe {
                if self.armed {
                    CancelIo(self.dir);
                }
                if self.dir as isize != INVALID_HANDLE_VALUE {
                    CloseHandle(self.dir);
                }
                if !self.event.is_null() {
                    CloseHandle(self.event);
                }
            }
        }
    }

    /// 解析 FILE_NOTIFY_INFORMATION 链。
    ///
    /// 布局：`NextEntryOffset(4) Action(4) FileNameLength(4，字节数) FileName[](UTF-16LE)`。
    /// Action 故意忽略：created / changed / removed 由扫描差异判定，
    /// 通知里的 "MODIFIED" 对同一次保存会出现好几条，不能直接当事件发。
    pub(super) fn parse_names(buf: &[u8]) -> Vec<PathBuf> {
        const HEADER: usize = 12;
        let mut out = Vec::new();
        let mut off = 0usize;
        while off + HEADER <= buf.len() {
            let next = u32::from_le_bytes([
                buf[off],
                buf[off + 1],
                buf[off + 2],
                buf[off + 3],
            ]) as usize;
            let len = u32::from_le_bytes([
                buf[off + 8],
                buf[off + 9],
                buf[off + 10],
                buf[off + 11],
            ]) as usize;
            let start = off + HEADER;
            if len % 2 != 0 || start + len > buf.len() {
                // 数据被截断（缓冲区边界）：已经解出来的先用，别硬读。
                break;
            }
            let units: Vec<u16> = buf[start..start + len]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if !units.is_empty() {
                out.push(PathBuf::from(String::from_utf16_lossy(&units)));
            }
            if next == 0 {
                break;
            }
            off += next;
        }
        out
    }
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(mtime: u64, len: u64) -> Stamp {
        Stamp { mtime, len }
    }

    fn watch_tmp(tag: &str) -> PathBuf {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/cli-test");
        let _ = std::fs::create_dir_all(&base);
        let dir = base.join(format!("watch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn diff_reports_created_changed_removed() {
        let mut prev = BTreeMap::new();
        prev.insert("a.md".to_string(), stamp(1, 10));
        prev.insert("b.md".to_string(), stamp(1, 10));
        prev.insert("c.md".to_string(), stamp(1, 10));
        let mut now = BTreeMap::new();
        now.insert("a.md".to_string(), stamp(1, 10)); // 没动
        now.insert("b.md".to_string(), stamp(2, 10)); // 改了（mtime 变）
        now.insert("d.md".to_string(), stamp(3, 10)); // 新建
        assert_eq!(
            diff_events(&prev, &now),
            vec![
                ("changed".to_string(), "b.md".to_string()),
                ("created".to_string(), "d.md".to_string()),
                ("removed".to_string(), "c.md".to_string()),
            ]
        );
    }

    #[test]
    fn diff_ignores_length_only_edits_of_same_size() {
        // 只有长度变的也算 changed；长度没变但 mtime 变了同样算（编辑同长度文本）。
        let mut prev = BTreeMap::new();
        prev.insert("a.md".to_string(), stamp(1, 10));
        let mut now = BTreeMap::new();
        now.insert("a.md".to_string(), stamp(1, 20));
        assert_eq!(diff_events(&prev, &now).len(), 1);
        let mut now2 = BTreeMap::new();
        now2.insert("a.md".to_string(), stamp(9, 10));
        assert_eq!(
            diff_events(&prev, &now2),
            vec![("changed".to_string(), "a.md".to_string())]
        );
    }

    #[test]
    fn batch_merges_a_burst_into_one_settled_flush() {
        let t0 = Instant::now();
        let mut batch = Batch::default();
        // 空批次随时可以发（flush 时不会空转）
        assert!(batch.settled(t0, Duration::from_millis(120)));
        batch.push("a.md", t0);
        batch.push("b.md", t0);
        batch.push("a.md", t0); // 同一文件报两次（truncate + write）只算一条
        // 刚来事件：还没静置够，继续等
        assert!(!batch.settled(t0 + Duration::from_millis(60), Duration::from_millis(120)));
        // 安静满 120ms：这批完了
        assert!(batch.settled(t0 + Duration::from_millis(120), Duration::from_millis(120)));
        assert_eq!(batch.drain(), vec!["a.md".to_string(), "b.md".to_string()]);
        assert!(batch.is_empty());
        assert!(batch.settled(t0, Duration::from_millis(120)));
    }

    #[test]
    fn batch_extends_window_when_more_events_arrive() {
        // 抖动持续：每来一条事件，静置窗口就往后推，直到真的安静。
        let t0 = Instant::now();
        let mut settle = Batch::default();
        settle.push("a.md", t0);
        settle.push("b.md", t0 + Duration::from_millis(100));
        assert!(!settle.settled(t0 + Duration::from_millis(150), Duration::from_millis(120)));
        assert!(settle.settled(t0 + Duration::from_millis(220), Duration::from_millis(120)));
    }

    #[test]
    fn event_rel_strips_root_and_normalizes_separators() {
        let root = Path::new("proj-root");
        let abs = root.join("第一卷").join("第一章.md");
        assert_eq!(event_rel(root, &abs).as_deref(), Some("第一卷/第一章.md"));
        assert_eq!(
            event_rel(root, &root.join("a").join("b.txt")).as_deref(),
            Some("a/b.txt")
        );
        // 扩展名大小写不敏感（Windows 上 `A.MD` 就是正文）
        assert_eq!(event_rel(root, &root.join("A.MD")).as_deref(), Some("A.MD"));
    }

    #[test]
    fn event_rel_rejects_outside_internal_and_non_doc() {
        let root = Path::new("proj-root");
        // 不在工程内
        assert!(event_rel(root, &Path::new("other-root").join("a.md")).is_none());
        // 内部目录：我们自己写 .orditex / .git 不该再触发一轮事件（否则自激）
        assert!(event_rel(root, &root.join(".orditex").join("project.json")).is_none());
        assert!(event_rel(root, &root.join(".git").join("index")).is_none());
        // 非正文扩展名
        assert!(event_rel(root, &root.join("研究资料").join("设定.pdf")).is_none());
        assert!(event_rel(root, &root.join("cover.PNG")).is_none());
        // 构建 / 资源目录
        assert!(event_rel(root, &root.join("assets").join("a.md")).is_none());
        assert!(event_rel(root, &root.join("target").join("a.md")).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn notify_buffer_parsing_reads_every_entry() {
        fn entry(name: &str, action: u32, next: u32) -> Vec<u8> {
            let units: Vec<u16> = name.encode_utf16().collect();
            let mut b = Vec::new();
            b.extend_from_slice(&next.to_le_bytes());
            b.extend_from_slice(&action.to_le_bytes());
            b.extend_from_slice(&((units.len() * 2) as u32).to_le_bytes());
            for u in units {
                b.extend_from_slice(&u.to_le_bytes());
            }
            b
        }
        let second = entry("b.md", 3, 0);
        let mut first = entry("第一卷/第一章.md", 1, 0);
        let next = first.len() as u32;
        first[0..4].copy_from_slice(&next.to_le_bytes());
        let mut buf = first;
        buf.extend_from_slice(&second);
        assert_eq!(
            native::parse_names(&buf),
            vec![PathBuf::from("第一卷/第一章.md"), PathBuf::from("b.md")]
        );
        // 尾巴被截断：不能 panic，也不能带出半条路径
        assert_eq!(native::parse_names(&buf[..buf.len() - 1]).len(), 1);
        // 空缓冲区（内核缓冲区溢出的表现）：空结果，交给兜底重扫
        assert!(native::parse_names(&[]).is_empty());
    }

    /// 真读一次目录事件。默认 `#[ignore]`：它依赖文件系统通知的真实时序，
    /// 在某些 CI / 容器里会偶发；手工验证用 `cargo test -p orditex-cli -- --ignored`。
    #[cfg(windows)]
    #[test]
    #[ignore = "真实目录事件，按需手工跑（cargo test -p orditex-cli -- --ignored）"]
    fn native_watcher_reports_real_file_change() {
        let root = watch_tmp("native");
        let doc = root.join("第一卷").join("第一章.md");
        std::fs::create_dir_all(doc.parent().unwrap()).unwrap();

        let mut w = native::Watcher::open(&root).expect("CreateFileW + ReadDirectoryChangesW");
        let writer = {
            let doc = doc.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                std::fs::write(&doc, "第一版\n").unwrap();
                std::thread::sleep(Duration::from_millis(60));
                std::fs::write(&doc, "第二版\n").unwrap();
            })
        };

        let mut hits: Vec<String> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && hits.is_empty() {
            if let native::Wake::Changed(paths) = w.wait(Duration::from_millis(400)).expect("wait") {
                for raw in paths {
                    if let Some(rel) = event_rel(&root, &root.join(&raw)) {
                        hits.push(rel);
                    }
                }
            }
        }
        writer.join().unwrap();
        assert_eq!(
            hits.first().map(|s| s.as_str()),
            Some("第一卷/第一章.md"),
            "原生监听没认出这次写入: {hits:?}"
        );
        drop(w);
        let _ = std::fs::remove_dir_all(&root);
    }
}
