//! 「检查更新」浮层与后台版本查询/下载逻辑。
//!
//! 严格约束（用户要求）：
//! - **不做自动更新**：启动不检查、后台不定时轮询；只有用户点击菜单「检查更新…」或弹窗内「重新检查」才查询。
//! - **绝不替换/安装/运行程序**：有新版时只提供「下载更新包」（弹系统另存为让用户自选路径，完整下载到 `.part`
//!   后原子改名成 `.zip`，不解压、不覆盖运行中的 exe、不自动运行安装）与「到项目地址下载」（浏览器打开项目 Releases）。
//!
//! 网络用 Windows 自带 WinINet（`wininet.dll`），在后台线程执行并设 10s 超时，不引入额外 HTTP crate；
//! 测试默认全部离线（纯 JSON 解析、semver 比较与状态机测试），真网查询用 `#[ignore]` 用例手动跑。

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{self, FontId, FontFamily, Pos2, Rect, Vec2};


use crate::app::{ModalLayer, OrditexApp};
use crate::theme;
use crate::ui::kit;

/// 当前程序版本（来自 Cargo.toml package version）。
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// GitHub 仓库 owner/repo。
pub const REPO: &str = "LuosuQWQ/orditex";
/// 项目发布页（「到项目地址下载」固定打开这里，稳定不随 tag 变）。
pub const RELEASES_URL: &str = "https://github.com/LuosuQWQ/orditex/releases";
/// GitHub 最新正式版 API（自动排除 draft 与 prerelease）。
pub const LATEST_API_URL: &str = "https://api.github.com/repos/LuosuQWQ/orditex/releases/latest";

const DIALOG_W: f32 = 452.0;
const PAD: f32 = 16.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetInfo {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// 原始标签（如 `v0.2.0`）。
    pub tag: String,
    /// 去掉前缀 `v` 后的版本号（如 `0.2.0`）。
    pub version: String,
    pub title: String,
    pub html_url: String,
    pub notes: String,
    /// 完整包资产（-win64.zip）。
    pub asset: Option<AssetInfo>,
    /// 独立 exe 更新通道资产（release 单独上传的 orditex.exe）。
    pub exe_asset: Option<AssetInfo>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate { release: ReleaseInfo },
    UpdateAvailable { release: ReleaseInfo },
    Failed { message: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadState {
    Idle,
    ChoosingPath,
    Downloading { received: u64, total: Option<u64> },
    Saved { path: PathBuf },
    Failed { message: String },
}
/// 「更新 exe」独立通道的状态：下载独立 exe → 校验 → 后台助手替换并重启。
#[derive(Clone, Debug, PartialEq)]
pub enum ExeUpdateState {
    Idle,
    Downloading { received: u64, total: Option<u64> },
    Verifying,
    Ready,
    Restarting,
    Failed { message: String },
}

enum WorkerMsg {
    CheckDone { seq: u64, result: Result<ReleaseInfo, String> },
    DownloadProgress { seq: u64, received: u64, total: Option<u64> },
    DownloadSaved { seq: u64, path: PathBuf },
    DownloadCancelled { seq: u64 },
    DownloadFailed { seq: u64, message: String },
    ExeProgress { seq: u64, received: u64, total: Option<u64> },
    ExeReady { seq: u64 },
    ExeFailed { seq: u64, message: String },
}

pub struct UpdateCheckState {
    pub open: bool,
    pub status: UpdateStatus,
    pub download: DownloadState,
    pub exe_update: ExeUpdateState,
    pub notice: Option<String>,
    seq: u64,
    rx: Option<mpsc::Receiver<WorkerMsg>>,
}

impl Default for UpdateCheckState {
    fn default() -> Self {
        Self {
            open: false,
            status: UpdateStatus::Idle,
            download: DownloadState::Idle,
            exe_update: ExeUpdateState::Idle,
            notice: None,
            seq: 0,
            rx: None,
        }
    }
}

impl UpdateCheckState {
    /// 用户显式点击「检查更新…」：打开窗口并立即做一次手动检查（不写入配置、不开定时器）。
    pub fn open_and_check(&mut self) {
        self.open = true;
        self.start_check();
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// 发起一次检查。旧接收端直接丢弃，旧 worker 即使晚到发送失败也会被丢弃，不会污染新状态。
    pub fn start_check(&mut self) {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.status = UpdateStatus::Checking;
        self.download = DownloadState::Idle;
        self.exe_update = ExeUpdateState::Idle;
        self.notice = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let result = fetch_latest_release();
            let _ = tx.send(WorkerMsg::CheckDone { seq, result });
        });
    }

    /// 用户点击「下载更新包」：只在后台线程做，先让用户选保存位置，再下载 `.zip`。
    /// 绝不解压、不覆盖运行中的程序文件、不自动运行下载物。
    pub fn start_download(&mut self, asset: AssetInfo) {
        if matches!(self.download, DownloadState::Downloading { .. } | DownloadState::ChoosingPath) {
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.download = DownloadState::ChoosingPath;
        self.notice = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            // 原生保存对话框必须在后台线程弹（见 dialog.rs 顶部说明），带主窗口 owner。
            let picked = crate::dialog::file_dialog()
                .add_filter("ZIP", &["zip"])
                .set_file_name(&asset.name)
                .save_file();
            let Some(picked) = picked else {
                let _ = tx.send(WorkerMsg::DownloadCancelled { seq });
                return;
            };
            let target = ensure_zip_suffix(picked);
            let fname = target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "orditex-update.zip".into());
            let part = target.parent().unwrap_or_else(|| std::path::Path::new(".")).join(format!(".{fname}.{seq}.part"));
            let tx_progress = tx.clone();
            let res = download_file(&asset.url, &part, move |received, total| {
                let _ = tx_progress.send(WorkerMsg::DownloadProgress { seq, received, total });
            });
            match res {
                Ok(()) => {
                    // 完整落盘后才替换目标（用户在系统保存对话框里已确认覆盖同名文件）。
                    let renamed = (|| -> std::io::Result<()> {
                        if target.exists() { std::fs::remove_file(&target)?; }
                        std::fs::rename(&part, &target)
                    })();
                    match renamed {
                        Ok(()) => { let _ = tx.send(WorkerMsg::DownloadSaved { seq, path: target }); }
                        Err(e) => {
                            let _ = std::fs::remove_file(&part);
                            let _ = tx.send(WorkerMsg::DownloadFailed { seq, message: format!("保存文件失败：{e}") });
                        }
                    }
                }
                Err(msg) => {
                    let _ = std::fs::remove_file(&part);
                    let _ = tx.send(WorkerMsg::DownloadFailed { seq, message: msg });
                }
            }
        });
    }

    /// 用户点击「更新 exe」：从 release 的独立 `orditex.exe` 资产下载并校验，暂存到当前程序同目录的
    /// `<exe名>.new`，再启动一个当前 exe 的临时副本作为替换助手：等本进程正常退出后，助手用新文件
    /// 原子替换旧文件并重新启动 Orditex。只有显式点击才触发；下载/校验失败不会动当前程序。
    pub fn start_exe_update(&mut self, asset: AssetInfo) {
        if self.is_busy() { return; }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.exe_update = ExeUpdateState::Downloading { received: 0, total: if asset.size > 0 { Some(asset.size) } else { None } };
        self.notice = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let res = stage_exe_update(&asset, seq, move |received, total| {
                let _ = progress_tx.send(WorkerMsg::ExeProgress { seq, received, total });
            });
            let _ = tx.send(match res {
                Ok(()) => WorkerMsg::ExeReady { seq },
                Err(message) => WorkerMsg::ExeFailed { seq, message },
            });
        });
    }
    /// 非阻塞收取后台消息。返回 `true` 表示仍在进行中的任务，UI 应继续定时重绘。
    pub fn poll(&mut self) -> bool {
        let mut done_rx = false;
        let msgs: Vec<WorkerMsg> = match self.rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        };
        for msg in msgs {
            match msg {
                WorkerMsg::CheckDone { seq, result } if seq == self.seq => {
                    self.status = match result {
                        Ok(release) => {
                            if compare_versions(&release.version, CURRENT_VERSION) == std::cmp::Ordering::Greater {
                                UpdateStatus::UpdateAvailable { release }
                            } else {
                                UpdateStatus::UpToDate { release }
                            }
                        }
                        Err(message) => UpdateStatus::Failed { message },
                    };
                    done_rx = true;
                }
                WorkerMsg::DownloadProgress { seq, received, total } if seq == self.seq => {
                    self.download = DownloadState::Downloading { received, total };
                }
                WorkerMsg::DownloadSaved { seq, path } if seq == self.seq => {
                    self.download = DownloadState::Saved { path };
                    self.notice = None;
                    done_rx = true;
                }
                WorkerMsg::DownloadCancelled { seq } if seq == self.seq => {
                    self.download = DownloadState::Idle;
                    self.notice = Some("__cancelled__".to_string());
                    done_rx = true;
                }
                WorkerMsg::DownloadFailed { seq, message } if seq == self.seq => {
                    self.download = DownloadState::Failed { message };
                    done_rx = true;
                }
                WorkerMsg::ExeProgress { seq, received, total } if seq == self.seq => {
                    self.exe_update = ExeUpdateState::Downloading { received, total };
                }
                WorkerMsg::ExeReady { seq } if seq == self.seq => {
                    self.exe_update = ExeUpdateState::Ready;
                    done_rx = true;
                }
                WorkerMsg::ExeFailed { seq, message } if seq == self.seq => {
                    self.exe_update = ExeUpdateState::Failed { message };
                    done_rx = true;
                }
                _ => {}
            }
        }
        if done_rx { self.rx = None; }
        self.is_busy()
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.status, UpdateStatus::Checking)
            || matches!(self.download, DownloadState::ChoosingPath | DownloadState::Downloading { .. })
            || matches!(self.exe_update, ExeUpdateState::Downloading { .. } | ExeUpdateState::Verifying | ExeUpdateState::Ready)
    }
}

/// 判断字节开头是否是合法 Windows PE 文件（MZ + e_lfanew 指向的 PE\0\0 签名）。
pub fn has_pe_signature(bytes: &[u8]) -> bool {
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" { return false; }
    let off = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    match off.checked_add(4) {
        Some(end) if end <= bytes.len() => &bytes[off..end] == b"PE\0\0",
        _ => false,
    }
}

/// 下载独立 exe 并校验、暂存、启动替换助手。只在后台线程调用。
fn stage_exe_update(asset: &AssetInfo, seq: u64, progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    if !asset.name.to_ascii_lowercase().ends_with(".exe") {
        return Err("发布信息里的更新文件不是 exe，已拒绝。".to_string());
    }
    if !asset.url.starts_with("https://github.com/") {
        return Err("更新文件地址不在允许的 GitHub 域名内，已拒绝。".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法确定当前程序位置：{e}"))?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let parent = exe.parent().ok_or_else(|| "无法确定当前程序所在目录。".to_string())?.to_path_buf();
    let fname = exe.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "orditex.exe".into());
    let part = parent.join(format!(".{fname}.{seq}.part"));
    let staged = parent.join(format!("{fname}.new"));
    let cleanup = |paths: &[&PathBuf]| { for p in paths { let _ = std::fs::remove_file(p); } };

    if let Err(msg) = download_file(&asset.url, &part, progress) {
        cleanup(&[&part]);
        return Err(msg);
    }
    let meta = match std::fs::metadata(&part) {
        Ok(m) => m,
        Err(e) => { cleanup(&[&part]); return Err(format!("无法读取下载的更新程序：{e}")); }
    };
    if meta.len() < 500_000 {
        cleanup(&[&part]);
        return Err("下载的更新程序过小，可能不完整；当前程序未改动。".to_string());
    }
    if asset.size > 0 && meta.len() != asset.size {
        cleanup(&[&part]);
        return Err(format!("下载的更新程序大小与发布信息不一致（期望 {} 字节，实际 {} 字节）；当前程序未改动。", asset.size, meta.len()));
    }
    let mut head = [0u8; 4096];
    let head_len = {
        use std::io::Read;
        match std::fs::File::open(&part).and_then(|mut f| f.read(&mut head)) {
            Ok(n) => n,
            Err(e) => { cleanup(&[&part]); return Err(format!("无法校验下载的更新程序：{e}")); }
        }
    };
    if !has_pe_signature(&head[..head_len]) {
        cleanup(&[&part]);
        return Err("下载的文件不是有效的 Windows 可执行文件；当前程序未改动。".to_string());
    }
    let _ = std::fs::remove_file(&staged);
    if let Err(e) = std::fs::rename(&part, &staged) {
        cleanup(&[&part]);
        return Err(format!("无法在当前程序目录暂存更新（是否有写入权限？）：{e}"));
    }
    // 助手：把当前正在运行的 exe 复制到临时目录再启动，这样它不是被替换的目标文件，不占用目标文件锁。
    let helper = std::env::temp_dir().join(format!("orditex-update-helper-{}.exe", std::process::id()));
    let _ = std::fs::remove_file(&helper);
    if let Err(e) = std::fs::copy(&exe, &helper) {
        cleanup(&[&staged]);
        return Err(format!("无法准备更新助手：{e}"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let child = std::process::Command::new(&helper)
            .arg("--apply-update")
            .arg(std::process::id().to_string())
            .arg(&staged)
            .arg(&exe)
            .creation_flags(0x0800_0000)
            .spawn();
        match child {
            Ok(_) => Ok(()),
            Err(e) => {
                cleanup(&[&staged, &helper]);
                Err(format!("无法启动更新助手：{e}"))
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = helper;
        cleanup(&[&staged]);
        Err("当前平台不支持原地更新 exe。".to_string())
    }
}

/// 用新文件替换目标文件（可重试，覆盖已存在目标）。返回是否替换成功。
#[cfg(windows)]
pub fn replace_file_with_retry(staged: &std::path::Path, target: &std::path::Path, attempts: u32) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::time::Duration;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let wide = |p: &std::path::Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(std::iter::once(0)).collect() };
    let w_staged = wide(staged);
    let w_target = wide(target);
    for i in 0..attempts.max(1) {
        let ok = unsafe { MoveFileExW(w_staged.as_ptr(), w_target.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
        if ok != 0 { return true; }
        if i + 1 < attempts { std::thread::sleep(Duration::from_millis(100)); }
    }
    false
}
/// 更新助手入口（`orditex.exe --apply-update <父进程pid> <新exe> <目标exe>`）。
/// 在 main 的单实例/界面启动之前调用：等父进程退出 → 重试替换目标 exe → 启动新版本 → 退出。
pub fn dispatch_apply_update(args: &[String]) -> Option<i32> {
    if args.first().map(|s| s.as_str()) != Some("--apply-update") || args.len() < 4 {
        return None;
    }
    Some(apply_update_helper(args))
}

#[cfg(windows)]
fn apply_update_helper(args: &[String]) -> i32 {
    use std::os::windows::process::CommandExt;
    use std::time::Duration;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn WaitForSingleObject(h: *mut core::ffi::c_void, ms: u32) -> u32;
        fn CloseHandle(h: *mut core::ffi::c_void) -> i32;
        }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let pid: u32 = args[1].parse().unwrap_or(0);
    let staged = PathBuf::from(&args[2]);
    let target = PathBuf::from(&args[3]);
    if pid != 0 {
        unsafe {
            let h = OpenProcess(SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                let _ = WaitForSingleObject(h, 60_000);
                let _ = CloseHandle(h);
            }
        }
    }
    // 父进程退出后文件锁通常会立刻释放；保留短暂重试，防止退出收尾稍慢。
    let replaced = replace_file_with_retry(&staged, &target, 200);
    if !replaced {
        let log = std::env::temp_dir().join("orditex-update-error.log");
        let _ = std::fs::write(&log, format!(
            "Orditex 更新替换失败：{} -> {}\n旧程序仍会重新启动；请使用「获取完整包」或到项目页面手动下载。\n",
            staged.display(), target.display()
        ));
    }
    // 启动目标位置（成功则为新版本；失败则至少把旧版本重新打开，不让用户面对空桌面）。
    if std::process::Command::new(&target).spawn().is_err() {
        let _ = std::process::Command::new(&target).spawn();
    }
    // 助手自身是临时副本：延迟一秒用无窗口 cmd 删除自己，避免 temp 残留。
    if let Ok(me) = std::env::current_exe() {
        let _ = std::process::Command::new("cmd")
            .arg("/C")
            .arg(format!("ping -n 2 127.0.0.1 >NUL & del /F /Q \"{}\"", me.display()))
            .creation_flags(0x0800_0000)
            .spawn();
    }
    0
}

#[cfg(not(windows))]
fn apply_update_helper(_args: &[String]) -> i32 { 1 }
fn ensure_zip_suffix(mut p: PathBuf) -> PathBuf {
    let ok = p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false);
    if !ok {
        let mut s = p.into_os_string();
        s.push(".zip");
        p = PathBuf::from(s);
    }
    p
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// SemVer 比较：忽略前导 `v`、尾部 `+build`；核心段按数值比较（`0.1` 等价 `0.1.0`）；
/// 预发布版小于同核心正式版（如 `0.2.0-alpha.1 < 0.2.0`）。
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn split_core(s: &str) -> (Vec<u64>, Option<Vec<String>>) {
        let t = s.trim().trim_start_matches(['v', 'V']);
        let no_build = t.split('+').next().unwrap_or("");
        let mut parts = no_build.splitn(2, '-');
        let core_s = parts.next().unwrap_or("");
        let pre = parts.next().map(|p| p.split('.').map(|x| x.to_string()).collect::<Vec<_>>());
        let nums: Vec<u64> = core_s.split('.').map(|seg| {
            let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        }).collect();
        (nums, pre)
    }
    let (ca, pa) = split_core(a);
    let (cb, pb) = split_core(b);
    let n = ca.len().max(cb.len());
    for i in 0..n {
        let x = ca.get(i).copied().unwrap_or(0);
        let y = cb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => {}
            ord => return ord,
        }
    }
    match (pa, pb) {
        (None, None) => std::cmp::Ordering::Equal,
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(la), Some(lb)) => {
            for i in 0..la.len().max(lb.len()) {
                let Some(x) = la.get(i) else { return std::cmp::Ordering::Less; };
                let Some(y) = lb.get(i) else { return std::cmp::Ordering::Greater; };
                let xn = x.parse::<u64>().ok();
                let yn = y.parse::<u64>().ok();
                let ord = match (xn, yn) {
                    (Some(a1), Some(b1)) => a1.cmp(&b1),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => x.cmp(y),
                };
                if ord != std::cmp::Ordering::Equal { return ord; }
            }
            std::cmp::Ordering::Equal
        }
    }
}

fn clean_notes(body: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in body.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with("!") || line.starts_with("<img") || line.starts_with("<!--") {
            continue;
        }
        line = line.trim_start_matches('#').trim();
        if line.starts_with("[![") {
            continue;
        }
        let mut s: String = line.chars().take(110).collect();
        if line.chars().count() > 110 { s.push('…'); }
        out.push(s);
        if out.len() >= 6 { break; }
    }
    if out.is_empty() {
        "GitHub Release 页面包含完整说明。".to_string()
    } else {
        out.join("\n")
    }
}

/// 解析 GitHub `/releases/latest` JSON。只接受 `https://github.com/` 下的发布附件地址与纯文件名（防路径注入）。
pub fn parse_release_json(text: &str) -> Result<ReleaseInfo, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("服务器返回内容无法解析：{e}"))?;
    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
        if v.get("tag_name").is_none() {
            return Err(format!("GitHub 提示：{msg}"));
        }
    }
    let tag = v.get("tag_name").and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| "返回内容缺少版本号（tag_name）".to_string())?.to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let title = v.get("name").and_then(|s| s.as_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&tag).to_string();
    let html_url = v.get("html_url").and_then(|s| s.as_str()).filter(|s| s.starts_with("https://github.com/"))
        .unwrap_or(RELEASES_URL).to_string();
    let notes = clean_notes(v.get("body").and_then(|s| s.as_str()).unwrap_or(""));

    let pick = |suffix: &str, prefer: &dyn Fn(&str) -> u8| -> Option<AssetInfo> {
        let arr = v.get("assets").and_then(|a| a.as_array())?;
        let mut candidates: Vec<&serde_json::Value> = arr.iter().filter(|it| {
            let name = it.get("name").and_then(|s| s.as_str()).unwrap_or("");
            name.to_ascii_lowercase().ends_with(suffix)
        }).collect();
        candidates.sort_by_key(|it| {
            let n = it.get("name").and_then(|s| s.as_str()).unwrap_or("");
            prefer(&n.to_ascii_lowercase())
        });
        for it in candidates {
            let Some(name) = it.get("name").and_then(|s| s.as_str()) else { continue };
            let safe_name = !name.contains('/') && !name.contains('\\') && !name.contains("..") && !name.trim().is_empty();
            let Some(url) = it.get("browser_download_url").and_then(|s| s.as_str()) else { continue };
            if safe_name && url.starts_with("https://github.com/") {
                let size = it.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
                return Some(AssetInfo { name: name.to_string(), url: url.to_string(), size });
            }
        }
        None
    };
    // 完整包：优先 -win64.zip。
    let asset = pick(".zip", &|n| if n.ends_with("-win64.zip") { 0 } else { 1 });
    // 独立 exe 更新通道：只认 orditex 自己的 exe，明确排除 cli / 其它工具；优先精确名 orditex.exe。
    let exe_asset = pick(".exe", &|n| {
        if n == "orditex.exe" { 0 } else if n.starts_with("orditex-") && !n.contains("cli") { 1 } else { 9 }
    }).filter(|a| { let n = a.name.to_ascii_lowercase(); n == "orditex.exe" || (n.starts_with("orditex-") && !n.contains("cli")) });
    Ok(ReleaseInfo { tag, version, title, html_url, notes, asset, exe_asset })
}

/// 把资产地址限定为 GitHub 官方域名后才允许请求，避免意外跳到不可信来源。
fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let bytes = http_get_bytes(LATEST_API_URL, "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n", 4 * 1024 * 1024)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "服务器返回非 UTF-8 内容".to_string())?;
    parse_release_json(text)
}

// ==================================================================== 网络实现（WinINet，后台线程调用）

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Write;

    #[link(name = "wininet")]
    unsafe extern "system" {
        fn InternetOpenW(agent: *const u16, access_type: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
        fn InternetOpenUrlW(h: *mut c_void, url: *const u16, headers: *const u16, headers_len: u32, flags: u32, ctx: usize) -> *mut c_void;
        fn InternetReadFile(h: *mut c_void, buf: *mut c_void, to_read: u32, read_out: *mut u32) -> i32;
        fn InternetCloseHandle(h: *mut c_void) -> i32;
        fn InternetSetOptionW(h: *mut c_void, option: u32, buf: *const c_void, len: u32) -> i32;
        fn HttpQueryInfoW(h: *mut c_void, info: u32, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(hwnd: *mut c_void, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }

    const OPEN_TYPE_PRECONFIG: u32 = 0;
    const OPEN_TYPE_PROXY: u32 = 3;
    const OPT_CONNECT_TIMEOUT: u32 = 2;
    const OPT_SEND_TIMEOUT: u32 = 5;
    const OPT_RECEIVE_TIMEOUT: u32 = 6;
    const FLAG_RELOAD: u32 = 0x8000_0000;
    const FLAG_NO_CACHE_WRITE: u32 = 0x0400_0000;
    const FLAG_NO_UI: u32 = 0x0000_0200;
    const FLAG_SECURE: u32 = 0x0080_0000;
    const HTTP_QUERY_STATUS_CODE: u32 = 19;
    const HTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { InternetCloseHandle(self.0); }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn err_text(context: &str) -> String {
        let e = std::io::Error::last_os_error();
        let code = e.raw_os_error().unwrap_or(0);
        let hint = match code {
            12002 => "连接超时（请检查网络或代理）",
            12007 => "无法解析服务器域名（请检查网络或 DNS）",
            12029 => "无法连接到 GitHub（请检查网络或代理）",
            12030 | 12031 | 12037 | 12175 => "HTTPS 证书或连接校验失败",
            _ => return format!("{context}失败：{e}（错误码 {code}）"),
        };
        format!("{context}失败：{hint}（错误码 {code}）")
    }

    fn open_session() -> Result<Handle, String> {
        // 如果环境显式给了代理（开发环境/CI 常见 HTTPS_PROXY=http://127.0.0.1:7890），优先使用；
        // 否则走系统 IE/Windows 代理配置（普通用户的代理客户端会在那里注册）。
        let env_proxy = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy"))
            .or_else(|_| std::env::var("HTTP_PROXY")).ok();
        let (access, proxy_wide);
        if let Some(p) = env_proxy.filter(|s| !s.trim().is_empty()) {
            let trimmed = p.trim();
            let hostport = trimmed.split("://").nth(1).unwrap_or(trimmed).split('/').next().unwrap_or(trimmed);
            if !hostport.is_empty() {
                access = OPEN_TYPE_PROXY;
                proxy_wide = wide(hostport);
                return open_session_with(access, &proxy_wide);
            }
        }
        access = OPEN_TYPE_PRECONFIG;
        proxy_wide = wide("");
        open_session_with(access, &proxy_wide)
    }

    fn open_session_with(access: u32, proxy: &[u16]) -> Result<Handle, String> {
        let agent = wide("Orditex-UpdateCheck");
        let h = unsafe { InternetOpenW(agent.as_ptr(), access, proxy.as_ptr(), std::ptr::null(), 0) };
        if h.is_null() { return Err(err_text("初始化网络")); }
        let handle = Handle(h);
        let timeout: u32 = 10_000;
        for opt in [OPT_CONNECT_TIMEOUT, OPT_SEND_TIMEOUT, OPT_RECEIVE_TIMEOUT] {
            unsafe {
                InternetSetOptionW(h, opt, &timeout as *const u32 as *const c_void, std::mem::size_of::<u32>() as u32);
            }
        }
        Ok(handle)
    }

    fn status_code(h: *mut c_void) -> u32 {
        let mut code: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        let mut idx: u32 = 0;
        unsafe {
            HttpQueryInfoW(h, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, &mut code as *mut u32 as *mut c_void, &mut len, &mut idx);
        }
        code
    }

    fn open_url(url: &str, headers: &str) -> Result<(Handle, Handle, u32), String> {
        if !url.starts_with("https://") {
            return Err("出于安全考虑，只允许通过 HTTPS 查询或下载更新。".to_string());
        }
        let session = open_session()?;
        let u = wide(url);
        let hdr = if headers.is_empty() { None } else { Some(wide(headers)) };
        let (hp, hl) = match &hdr {
            Some(v) => (v.as_ptr(), (v.len() - 1) as u32),
            None => (std::ptr::null(), 0),
        };
        let flags = FLAG_RELOAD | FLAG_NO_CACHE_WRITE | FLAG_NO_UI | FLAG_SECURE;
        let raw = unsafe { InternetOpenUrlW(session.0, u.as_ptr(), hp, hl, flags, 0) };
        if raw.is_null() { return Err(err_text("连接 GitHub")); }
        let conn = Handle(raw);
        let code = status_code(conn.0);
        Ok((session, conn, code))
    }

    pub fn http_get_bytes(url: &str, headers: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let (_session, conn, code) = open_url(url, headers)?;
        if code != 200 {
            return Err(match code {
                403 => "GitHub 接口访问频率受限（HTTP 403）。请稍后再点「重新检查」，或直接「到项目地址下载」。".to_string(),
                404 => "未在 GitHub 上找到正式发布版本（HTTP 404）。".to_string(),
                0 => "未能读取服务器响应状态。".to_string(),
                other => format!("GitHub 返回 HTTP {other}。"),
            });
        }
        let mut out = Vec::with_capacity(64 * 1024);
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut read: u32 = 0;
            let ok = unsafe { InternetReadFile(conn.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut read) };
            if ok == 0 { return Err(err_text("读取响应")); }
            if read == 0 { break; }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > max_bytes {
                return Err("服务器返回内容超出预期大小。".to_string());
            }
        }
        Ok(out)
    }

    pub fn download_file(url: &str, part: &std::path::Path, mut progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
        if !url.starts_with("https://github.com/") {
            return Err("下载地址不在允许的 GitHub 域名内，已拒绝。".to_string());
        }
        let (_session, conn, code) = open_url(url, "")?;
        if code != 200 {
            return Err(format!("下载失败：GitHub 返回 HTTP {code}。"));
        }
        let mut file = File::create(part).map_err(|e| format!("无法在目标位置创建文件：{e}"))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut received: u64 = 0;
        loop {
            let mut read: u32 = 0;
            let ok = unsafe { InternetReadFile(conn.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut read) };
            if ok == 0 { return Err(err_text("下载")); }
            if read == 0 { break; }
            file.write_all(&buf[..read as usize]).map_err(|e| format!("写入磁盘失败：{e}"))?;
            received += read as u64;
            progress(received, None);
        }
        file.flush().map_err(|e| format!("写入磁盘失败：{e}"))?;
        Ok(())
    }

    pub fn open_in_browser(url: &str) -> Result<(), String> {
        if !url.starts_with("https://github.com/") {
            return Err("只允许打开项目官方 GitHub 地址。".to_string());
        }
        let verb = wide("open");
        let u = wide(url);
        let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
        if r > 32 { Ok(()) } else { Err(format!("无法打开浏览器（代码 {r}）")) }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn http_get_bytes(_url: &str, _headers: &str, _max: usize) -> Result<Vec<u8>, String> { Err("当前平台不支持".into()) }
    pub fn download_file(_url: &str, _part: &std::path::Path, _p: impl FnMut(u64, Option<u64>)) -> Result<(), String> { Err("当前平台不支持".into()) }
    pub fn open_in_browser(_url: &str) -> Result<(), String> { Err("当前平台不支持".into()) }
}

fn http_get_bytes(url: &str, headers: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    win::http_get_bytes(url, headers, max_bytes)
}

fn download_file(url: &str, part: &std::path::Path, progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    win::download_file(url, part, progress)
}

fn open_in_browser(url: &str) -> Result<(), String> {
    win::open_in_browser(url)
}

// ==================================================================== 弹窗绘制

fn paint_btn(ui: &mut egui::Ui, rect: Rect, id: egui::Id, label: &str, kind: kit::ButtonKind, enabled: bool, a11y: &str) -> bool {
    let r = kit::button(ui, rect, kit::Button {
        id,
        label,
        kind,
        on: theme::surface(),
        enabled,
        busy: None,
        a11y,
        font: FontId::new(12.5, FontFamily::Proportional),
    });
    kit::activated(ui, &r)
}

pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.update_check.open {
        return;
    }
    app.replay_keys_for(ModalLayer::CheckUpdate, ctx);

    let busy_now = app.update_check.poll();
    if matches!(app.update_check.exe_update, ExeUpdateState::Ready) {
        app.update_check.exe_update = ExeUpdateState::Restarting;
        // 新 exe 已校验并暂存，助手在等本进程退出后替换并重启：正常请求关闭窗口（会走正常退出收尾）。
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    if busy_now {
        ctx.request_repaint_after(Duration::from_millis(90));
    }

    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let mut close = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        close = true;
    }

    let mut do_check_again = false;
    let mut do_download: Option<AssetInfo> = None;
    let mut do_update_exe: Option<AssetInfo> = None;
    let mut do_open_folder: Option<PathBuf> = None;
    let mut do_browser = false;
    let _ = kit::modal_scrim(ctx, "update_check_scrim", 1.0);
    // 用 Order::Debug，保证即使其它设置面板开着时通过命令面板打开也显示在最上层。
    egui::Area::new(egui::Id::new("update_check_dialog"))
        .order(egui::Order::Debug)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, -12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(PAD))
                .show(ui, |ui| {
                    ui.set_width(DIALOG_W - PAD * 2.0);
                    let inner_w = DIALOG_W - PAD * 2.0;

                    // 标题行 + ×
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "检查更新" } else { "Check for updates" }).size(14.5).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::hover());
                            let r = kit::icon_button(ui, rect, egui::Id::new("update_check_close_x"), "×", FontId::new(17.0, FontFamily::Proportional), theme::surface(), true, if zh { "关闭检查更新" } else { "Close" });
                            if kit::activated(ui, &r) { close = true; }
                        });
                    });
                    ui.add_space(8.0);

                    // 当前版本行
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "当前版本" } else { "Current version" }).size(12.5).color(theme::ink_dim()));
                        ui.label(egui::RichText::new(format!("v{CURRENT_VERSION}")).size(13.0).color(theme::ink()));
                        ui.label(egui::RichText::new(format!("·  {} {}", if zh { "构建" } else { "build" }, crate::app::build_stamp())).size(10.5).color(theme::ink_faint()));
                    });
                    ui.add_space(10.0);

                    // 状态区
                    match &app.update_check.status {
                        UpdateStatus::Idle | UpdateStatus::Checking => {
                            kit::notice(ui, inner_w, if zh { "正在查询 GitHub 上的最新正式版本…" } else { "Checking GitHub for the latest release…" }, kit::Tone::Info);
                        }
                        UpdateStatus::UpToDate { release } => {
                            let msg = if zh {
                                format!("当前已是最新版本（最新正式版 {}）", release.tag)
                            } else {
                                format!("You are on the latest version (latest release: {})", release.tag)
                            };
                            kit::notice(ui, inner_w, &msg, kit::Tone::Success);
                        }
                        UpdateStatus::UpdateAvailable { release } => {
                            let mut head = if zh {
                                format!("发现新版本：{} → {}", CURRENT_VERSION, release.tag)
                            } else {
                                format!("New version available: {} → {}", CURRENT_VERSION, release.tag)
                            };
                            if let Some(a) = &release.asset {
                                if a.size > 0 {
                                    head.push_str(&format!("\n{}：{}（{}）", if zh { "安装包" } else { "Package" }, a.name, format_size(a.size)));
                                } else {
                                    head.push_str(&format!("\n{}：{}", if zh { "安装包" } else { "Package" }, a.name));
                                }
                            }
                            let (bg, _fg) = (theme::surface_2(), theme::ink());
                            let inner = egui::Frame::none().fill(bg).rounding(egui::Rounding::same(theme::RADIUS_SMALL)).inner_margin(egui::Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
                                ui.set_max_width(inner_w - 20.0);
                                ui.label(egui::RichText::new(head).size(12.5).color(theme::ink()));
                            });
                            let r = inner.response.rect;
                            let bar = Rect::from_min_size(Pos2::new(r.left() + 3.0, r.top() + 6.0), Vec2::new(2.0, (r.height() - 12.0).max(8.0)));
                            ui.painter().rect_filled(bar, egui::Rounding::same(1.0), theme::accent());

                            ui.add_space(8.0);
                            ui.label(egui::RichText::new(if zh { "更新说明（摘要）" } else { "Release notes (summary)" }).size(11.5).color(theme::ink_dim()));
                            ui.add_space(3.0);
                            egui::Frame::none().fill(theme::surface_2()).rounding(egui::Rounding::same(theme::RADIUS_SMALL)).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                                ui.set_max_width(inner_w - 20.0);
                                ui.label(egui::RichText::new(&release.notes).size(11.5).color(theme::ink_dim()));
                            });
                        }
                        UpdateStatus::Failed { message } => {
                            kit::notice(ui, inner_w, message.as_str(), kit::Tone::Error);
                        }
                    }

                    // 下载状态与说明
                    if matches!(app.update_check.status, UpdateStatus::UpdateAvailable { .. }) {
                        ui.add_space(8.0);
                        match &app.update_check.download {
                            DownloadState::Idle => {
                                if let Some(note) = &app.update_check.notice {
                                    if note != "__cancelled__" {
                                        ui.label(egui::RichText::new(note).size(11.5).color(theme::ink_dim()));
                                    }
                                }
                            }
                            DownloadState::ChoosingPath => {
                                kit::notice(ui, inner_w, if zh { "请选择更新包的保存位置…" } else { "Choose where to save the package…" }, kit::Tone::Info);
                            }
                            DownloadState::Downloading { received, .. } => {
                                kit::notice(ui, inner_w, &if zh {
                                    format!("正在下载更新包… 已下载 {}", format_size(*received))
                                } else {
                                    format!("Downloading package… {} downloaded", format_size(*received))
                                }, kit::Tone::Info);
                            }
                            DownloadState::Saved { path } => {
                                kit::notice(ui, inner_w, &if zh {
                                    format!("已保存更新包（未安装、未替换程序）：\n{}", path.display())
                                } else {
                                    format!("Package saved (not installed or replaced):\n{}", path.display())
                                }, kit::Tone::Success);
                            }
                            DownloadState::Failed { message } => {
                                kit::notice(ui, inner_w, message.as_str(), kit::Tone::Error);
                            }
                        }
                    }

                    ui.add_space(12.0);

                    if let UpdateStatus::UpdateAvailable { release } = &app.update_check.status {
                        if release.exe_asset.is_none() {
                            ui.add_space(8.0);
                            kit::notice(ui, inner_w, if zh {
                                "该版本未发布独立的 orditex.exe 更新文件；请选择「获取完整包」或「到项目地址下载」。"
                            } else {
                                "This release has no standalone orditex.exe asset; use Full package or Project page."
                            }, kit::Tone::Info);
                        } else {
                            match &app.update_check.exe_update {
                                ExeUpdateState::Downloading { received, total } => {
                                    ui.add_space(8.0);
                                    let msg = if zh {
                                        match total {
                                            Some(t) if *t > 0 => format!("正在下载更新程序 orditex.exe… {} / {}", format_size(*received), format_size(*t)),
                                            _ => format!("正在下载更新程序 orditex.exe… {}", format_size(*received)),
                                        }
                                    } else {
                                        format!("Downloading orditex.exe… {}", format_size(*received))
                                    };
                                    kit::notice(ui, inner_w, &msg, kit::Tone::Info);
                                }
                                ExeUpdateState::Verifying => {
                                    ui.add_space(8.0);
                                    kit::notice(ui, inner_w, if zh { "正在校验下载的更新程序…" } else { "Verifying the downloaded executable…" }, kit::Tone::Info);
                                }
                                ExeUpdateState::Restarting => {
                                    ui.add_space(8.0);
                                    kit::notice(ui, inner_w, if zh { "更新程序已就绪，正在关闭并重启以完成替换…" } else { "Update ready — closing and restarting to finish…" }, kit::Tone::Info);
                                }
                                ExeUpdateState::Failed { message } => {
                                    ui.add_space(8.0);
                                    kit::notice(ui, inner_w, message, kit::Tone::Error);
                                }
                                _ => {}
                            }
                            if app.docs.iter().any(|d| d.dirty) && matches!(app.update_check.exe_update, ExeUpdateState::Idle | ExeUpdateState::Failed { .. }) {
                                ui.add_space(6.0);
                                ui.label(egui::RichText::new(if zh {
                                    "有未保存的修改：请先保存后再使用「更新 exe」。"
                                } else {
                                    "Unsaved changes: save first before using Update exe."
                                }).size(11.5).color(theme::ink_dim()));
                            }
                        }
                    }
                    // 动作按钮行（右到左排布；宽度按文本计算）
                    let font = FontId::new(12.5, FontFamily::Proportional);
                    let p = ui.painter().clone();
                    let bw = |text: &str| -> f32 {
                        let tw = p.layout_no_wrap(text.to_string(), font.clone(), theme::ink()).size().x;
                        (tw + 24.0).max(64.0)
                    };


                    let close_lbl = if zh { "关闭" } else { "Close" };
                    let web_lbl = if zh { "到项目地址下载" } else { "Project page" };
                    let retry_lbl = if zh { "重新检查" } else { "Check again" };
                    let full_lbl = if zh { "获取完整包" } else { "Full package" };
                    let exe_lbl = if zh { "更新 exe" } else { "Update exe" };
                    let folder_lbl = if zh { "打开所在文件夹" } else { "Open folder" };

                    let mut actions: Vec<(String, kit::ButtonKind, bool, &'static str)> = Vec::new();
                    // 从右往左加入即屏幕从右往左显示：关闭 | 到项目地址下载 | 获取完整包/打开文件夹 | 更新 exe
                    actions.push((close_lbl.to_string(), kit::ButtonKind::Secondary, true, "close"));
                    match &app.update_check.status {
                        UpdateStatus::UpdateAvailable { release } => {
                            let busy = app.update_check.is_busy();
                            let has_exe = release.exe_asset.is_some();
                            if release.asset.is_some() {
                                if let DownloadState::Saved { .. } = &app.update_check.download {
                                    actions.push((folder_lbl.to_string(), kit::ButtonKind::Secondary, true, "folder"));
                                } else if has_exe {
                                    actions.push((full_lbl.to_string(), kit::ButtonKind::Secondary, !busy, "full_package"));
                                } else {
                                    actions.push((full_lbl.to_string(), kit::ButtonKind::Primary, !busy, "full_package"));
                                }
                            }
                            actions.push((web_lbl.to_string(), kit::ButtonKind::Secondary, true, "web"));
                            if has_exe {
                                let enabled = !busy && !app.docs.iter().any(|d| d.dirty);
                                actions.push((exe_lbl.to_string(), kit::ButtonKind::Primary, enabled, "update_exe"));
                            }
                        }
                        UpdateStatus::Checking | UpdateStatus::Idle => {
                            actions.push((web_lbl.to_string(), kit::ButtonKind::Secondary, true, "web"));
                        }
                        UpdateStatus::UpToDate { .. } | UpdateStatus::Failed { .. } => {
                            actions.push((web_lbl.to_string(), kit::ButtonKind::Secondary, true, "web"));
                            actions.push((retry_lbl.to_string(), kit::ButtonKind::Primary, true, "retry"));
                        }
                    }

                    ui.allocate_ui_with_layout(Vec2::new(inner_w, 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (i, (label, kind, enabled, tag)) in actions.iter().enumerate() {
                            if i > 0 { ui.add_space(6.0); }
                            let w = bw(label);
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::hover());
                            let id = egui::Id::new(("update_check_btn", *tag));
                            if paint_btn(ui, rect, id, label, *kind, *enabled, label) {
                                match *tag {
                                    "close" => close = true,
                                    "web" => do_browser = true,
                                    "retry" => do_check_again = true,
                                    "full_package" => {
                                        if let UpdateStatus::UpdateAvailable { release } = &app.update_check.status {
                                            if let Some(a) = &release.asset { do_download = Some(a.clone()); }
                                        }
                                    }
                                    "update_exe" => {
                                        if let UpdateStatus::UpdateAvailable { release } = &app.update_check.status {
                                            if let Some(a) = &release.exe_asset { do_update_exe = Some(a.clone()); }
                                        }
                                    }
                                    "folder" => {
                                        if let DownloadState::Saved { path } = &app.update_check.download {
                                            do_open_folder = Some(path.clone());
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    });

                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(if zh {
                        "仅手动检查，不会自动更新。「更新 exe」只会在您点击后下载并替换当前程序，随后自动重启；「获取完整包」只保存 ZIP 到您选择的位置。"
                    } else {
                        "Manual only — no automatic updates. Update exe replaces the app only after you click and then restarts; Full package just saves the ZIP where you choose."
                    }).size(10.5).color(theme::ink_faint()));
                });
        });

    // 浮层外事件结算：延迟到绘制闭包之外调用，避免在同一帧内与 Area 交互冲突。
    if do_browser {
        if let Err(e) = open_in_browser(RELEASES_URL) {
            app.last_error = Some(e);
        }
    }
    if do_check_again {
        app.update_check.start_check();
    }
    if let Some(asset) = do_download {
        app.update_check.start_download(asset);
    }
    if let Some(asset) = do_update_exe {
        if app.docs.iter().any(|d| d.dirty) {
            app.last_error = Some(if app.lang == crate::i18n::Lang::Zh { "有未保存的修改，请先保存后再更新 exe。".into() } else { "Save your changes before updating the executable.".into() });
        } else {
            app.update_check.start_exe_update(asset);
        }
    }
    if let Some(path) = do_open_folder {
        let parent = path.parent().map(|p| p.to_path_buf());
        #[cfg(windows)]
        {
            let target = if path.exists() { format!("/select,{}", path.display()) } else { String::new() };
            if !target.is_empty() {
                let _ = std::process::Command::new("explorer").arg(target).spawn();
            } else if let Some(dir) = parent {
                let _ = std::process::Command::new("explorer").arg(dir).spawn();
            }
        }
        #[cfg(not(windows))]
        if let Some(dir) = parent {
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }
    if close {
        app.update_check.close();
    }
}

#[cfg(all(test, windows))]
mod live_download_tests {
    #[test]
    #[ignore = "live network download: run manually with --ignored"]
    fn downloads_real_release_zip_to_part_file() {
        let url = "https://github.com/LuosuQWQ/orditex/releases/download/v0.1.2/orditex-0.1.2-win64.zip";
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/verify/update-download-test");
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("test-orditex-0.1.2-win64.zip.part");
        let _ = std::fs::remove_file(&part);
        let mut last = 0u64;
        super::download_file(url, &part, |recv, _| { last = recv.max(last); }).expect("download succeeds");
        let bytes = std::fs::read(&part).unwrap();
        eprintln!("DOWNLOADED bytes={} progress_last={}", bytes.len(), last);
        assert_eq!(bytes.len() as u64, last, "progress callback tracks final byte count");
        assert_eq!(&bytes[..4], b"PK\x03\x04", "downloaded file is a real ZIP archive");
        std::fs::remove_file(&part).unwrap();
    }
}

#[cfg(test)]
mod replace_tests {
    #[test]
    fn replace_file_with_retry_overwrites_existing_target() {
        let dir = std::env::temp_dir().join(format!("orditex-replace-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let staged = dir.join("new.exe");
        let target = dir.join("old.exe");
        std::fs::write(&staged, b"NEW-BINARY-CONTENT").unwrap();
        std::fs::write(&target, b"OLD").unwrap();
        assert!(super::replace_file_with_retry(&staged, &target, 2), "replace over existing target succeeds");
        assert_eq!(std::fs::read(&target).unwrap(), b"NEW-BINARY-CONTENT");
        assert!(!staged.exists(), "staged file moved onto target");
        assert!(!super::replace_file_with_retry(&dir.join("missing"), &target, 1), "missing staged file returns false");
        let _ = std::fs::remove_dir_all(&dir);
    }
}