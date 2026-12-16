//! 联动（2 条）：gui.open / gui.status。
//!
//! 两侧靠两条不同的通道配合，**都不需要 GUI 里再养一个服务端**：
//!
//! - `gui.status`：GUI 每秒（内容没变就不写）把自己此刻的样子原子写到
//!   `%LOCALAPPDATA%\orditex\gui-status.json`（`orditex-gui/src/app.rs::write_gui_status`），
//!   CLI 只读这个文件。为什么用文件而不是命名管道：管道要求 GUI 活着而且正挂着一个服务器，
//!   GUI 崩了/还没起时 CLI 只能拿到「打不开管道」——分不清是"没开"还是"开了没监听"；
//!   而文件还能顺带回答"开着几个标签、光标在第几行"，脚本和 UI 自动化也能直接检查。
//! - `gui.open`：把路径当作参数**再起一个 `orditex.exe`**，由 GUI 的单实例机制
//!   （`orditex-gui/src/single.rs` → 转发）交给已有窗口，那个新进程自己 exit(0)。
//!   这样 CLI 不需要知道窗口标题，GUI 也不需要维护第二套 IPC 协议。
//!
//! 两条命令都只读不写（L0），不碰工程、不产生审计。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use orditex_core::CommandId;
use serde::Deserialize;
use serde_json::json;

use crate::args::Args;
use crate::cmds::path_arg;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 状态文件超过这么多秒没更新，就当窗口已经不在了。
///
/// 为什么用"多久没更新"而不是"pid 还在不在"：pid 会被系统复用，
/// 而 GUI 是自己写心跳的——停更就是最直接的死亡证据。30 秒留了足够的余量：
/// GUI 节流 1 秒写一次，内容不变时不写（静止的窗口也会因为光标/标签变化而刷新）。
pub const STALE_AFTER_SECS: i64 = 30;

/// 那个 pid 还活着吗？
///
/// 为什么还要查它：状态文件只说明"某时刻写过"，窗口被关掉后文件还在，
/// 30 秒阈值内 CLI 会一直报"在跑"——对 agent 是误导（它可能去改一个没人看着的文件）。
/// pid 复用确实存在，所以这里只把"进程明确不在了"当死亡证据，查不到（权限）时按活着处理。
#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut core::ffi::c_void;
        fn GetExitCodeProcess(h: *mut core::ffi::c_void, code: *mut u32) -> i32;
        fn CloseHandle(h: *mut core::ffi::c_void) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    if pid == 0 {
        return false;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // 打不开多半是权限：不敢断言它死了
            return true;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok == 0 || code == STILL_ACTIVE
    }
}

#[cfg(not(windows))]
fn pid_alive(_pid: u32) -> bool {
    true
}

/// 状态文件名（必须与 `orditex-gui/src/app.rs::write_gui_status` 一致）。
pub const STATUS_FILE: &str = "gui-status.json";

/// 显式指定 `orditex.exe` 的位置；设了它就不再回退到 PATH 搜索。
pub const EXE_ENV: &str = "ORDITEX_GUI_EXE";

// ---------------------------------------------------------------- 状态文件

/// 状态文件位置：`%LOCALAPPDATA%\orditex\gui-status.json`。
///
/// 环境变量由调用方注入（`status_path` 只是把 `std::env` 递进来），
/// 这样单测不用真的改进程环境，也就不会和并行跑的其它测试互相踩。
pub fn status_path_from(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = env("LOCALAPPDATA")?;
    if base.trim().is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join("orditex").join(STATUS_FILE))
}

/// 本机状态文件位置；没有 `LOCALAPPDATA`（极少见的服务账户）时返回 None。
pub fn status_path() -> Option<PathBuf> {
    status_path_from(|k| std::env::var(k).ok())
}

/// 状态文件的字段，与 GUI 侧 `write_gui_status` 一一对应。
///
/// 全部 `#[serde(default)]`：CLI 和 GUI 是两个 exe，用户升级时很可能一新一旧。
/// 少字段就用默认值（顶多"行号显示 0"），多字段直接忽略——**绝不能因为版本差就整条命令失败**，
/// 那会让 agent 在明明有窗口的情况下被告知"没找到"。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GuiStatus {
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub doc_path: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cursor: usize,
    #[serde(default)]
    pub line: usize,
    #[serde(default)]
    pub col: usize,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub tabs: usize,
    #[serde(default)]
    pub updated_unix: i64,
}

/// 去掉 UTF-8 BOM：GUI 自己写的是纯 UTF-8，但文件就躺在 `%LOCALAPPDATA%\orditex\`，
/// 用户/脚本手改一次（记事本默认带 BOM）就会让 `serde_json` 报 "expected value"。
/// 这类"读不了自己的状态文件"最容易被误判成 GUI 有问题，索性在这里吞掉。
fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes)
}

/// 当前 Unix 秒。
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 读状态文件并判断新鲜度，返回 `(状态, 已经多少秒没更新)`。
///
/// `now` 由调用方给：单测要能造"三分钟前的文件"，而不是睡三分钟。
///
/// 三种失败都归到 `NotFound(2)`——它们的共同结论都是"现在没有可用的窗口状态，
/// 别重试本条命令，去启动/重启 orditex.exe"。用 2 而不是 1，是因为 agent 的
/// 常见分支就是"2 → 请人把窗口打开"，和真正的参数错（1）要能区分开。
pub fn read_status_at(file: &Path, now: i64) -> Res<(GuiStatus, i64)> {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Fail::not_found(format!(
                "窗口没在运行：没有状态文件 {}（启动 orditex.exe 之后它才会出现）",
                file.display()
            )));
        }
        // 权限/占用之类和"没开窗口"无关，别伪装成 2，否则用户会一直去查 GUI 有没有启动。
        Err(e) => {
            return Err(Fail::general(format!(
                "读不了状态文件 {}：{e}",
                file.display()
            )));
        }
    };
    let st: GuiStatus = serde_json::from_slice(strip_bom(&bytes)).map_err(|e| {
        Fail::not_found(format!(
            "状态文件不是合法 JSON（{}）：{e}；删掉它并重开窗口即可",
            file.display()
        ))
    })?;
    // 系统时间被往回调过时 age 会是负数：按 0 处理——宁可把活窗口当新鲜，
    // 也不要在时钟跳变时把一个正在编辑的窗口报成"已退出"。
    let age = (now - st.updated_unix).max(0);
    if age > STALE_AFTER_SECS {
        return Err(Fail::not_found(format!(
            "状态文件 {} 已经 {age} 秒没更新（阈值 {STALE_AFTER_SECS} 秒），窗口多半已退出；\
             重新启动 orditex.exe 再试",
            file.display()
        )));
    }
    if !pid_alive(st.pid) {
        return Err(Fail::not_found(format!(
            "状态文件是 pid {} 写的，但那个进程已经不在了（窗口被关掉或崩了）；\
             重新启动 orditex.exe 再试",
            st.pid
        )));
    }
    Ok((st, age))
}

/// 人读状态：先给结论（窗口在不在、哪个文件），再给 agent 真正要的行列。
fn human_status(st: &GuiStatus, age: i64) -> String {
    let title = if st.title.is_empty() {
        "未命名"
    } else {
        st.title.as_str()
    };
    let mut s = format!("窗口在跑（pid {}）：《{title}》\n", st.pid);
    match &st.doc_path {
        Some(p) => s.push_str(&format!("文档：{p}\n")),
        None => s.push_str("文档：（还没保存过的新文档）\n"),
    }
    s.push_str(&format!(
        "光标：第 {} 行 第 {} 列（字节 {}） · {} 个标签 · {}\n",
        st.line,
        st.col,
        st.cursor,
        st.tabs,
        if st.dirty { "有未保存修改" } else { "已落盘" }
    ));
    s.push_str(&format!(
        "状态文件 {age} 秒前更新（阈值 {STALE_AFTER_SECS} 秒）\n"
    ));
    s
}

pub fn status(_id: CommandId, _args: &Args) -> Res<Outcome> {
    let Some(file) = status_path() else {
        return Err(Fail::not_found(
            "没有 LOCALAPPDATA 环境变量，推不出状态文件位置；直接在桌面上打开 orditex.exe 吧",
        ));
    };
    let (st, age) = read_status_at(&file, now_unix())?;
    // 先算人读文本再进 json!：`st.doc_path` 一旦被移进 json，human 就没得用了。
    let human = human_status(&st, age);
    let data = json!({
        "running": true,
        "file": file.display().to_string(),
        "pid": st.pid,
        "doc_path": st.doc_path,
        "title": st.title,
        "cursor": st.cursor,
        "line": st.line,
        "col": st.col,
        "dirty": st.dirty,
        "tabs": st.tabs,
        "updated_unix": st.updated_unix,
        "age_secs": age,
        "stale_after_secs": STALE_AFTER_SECS,
    });
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- 找 exe

/// 在"exe 同目录 → PATH"里找 `orditex.exe`。
///
/// 候选由调用方交进来（纯函数）：便携版把两个 exe 放在一起，所以同目录优先；
/// PATH 里那份是装过安装包的场景。两处都没有就让上层报 2，不要瞎猜路径。
pub fn search_exe(exe_dir: Option<&Path>, path_var: Option<&str>) -> Option<PathBuf> {
    let name = if cfg!(windows) { "orditex.exe" } else { "orditex" };
    if let Some(dir) = exe_dir {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    for dir in path_var?.split(sep) {
        let dir = dir.trim();
        if dir.is_empty() {
            continue;
        }
        let cand = Path::new(dir).join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// 定位 `orditex.exe`：`ORDITEX_GUI_EXE` 说了算，其次同目录，最后 PATH。
///
/// 设了 `ORDITEX_GUI_EXE` 却指不到文件时**直接报错**而不是接着搜 PATH：
/// 静默换成"碰巧在 PATH 里"的那个 exe，会让"我明明指定了路径"变成一次
/// 查不出原因的错误窗口，也让测试无法可靠地断言"找不到 exe → 2"。
pub fn find_gui_exe() -> Res<PathBuf> {
    if let Some(raw) = std::env::var_os(EXE_ENV) {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Ok(p);
        }
        return Err(Fail::not_found(format!(
            "{EXE_ENV} 指向的 {} 不是一个文件；改成真正的 orditex.exe 路径，或者删掉这个变量",
            p.display()
        )));
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let path_var = std::env::var("PATH").ok();
    search_exe(exe_dir.as_deref(), path_var.as_deref()).ok_or_else(|| {
        Fail::not_found(format!(
            "找不到 orditex.exe：既不在 PATH，也不在 orditex-cli.exe 同目录；\
             先把 GUI 装好/启动一次，或用 {EXE_ENV} 指定 exe 路径"
        ))
    })
}

pub fn open(_id: CommandId, args: &Args) -> Res<Outcome> {
    let raw = path_arg(args)?;
    let abs = ctx::absolute(Path::new(&raw));
    // 先查路径再查 exe：路径写错是用户当场能改的错，
    // 让"文件打不开"和"exe 找不到"各自给一句准确的话，比笼统的 2 有用。
    if !abs.exists() {
        return Err(Fail::not_found(format!(
            "没有这个文件：{}；gui.open 只把已经存在的路径交给窗口",
            abs.display()
        )));
    }
    let at = args.get("at").map(|s| s.to_string());
    let exe = find_gui_exe()?;

    let mut cmd = Command::new(&exe);
    cmd.arg(&abs);
    if let Some(at) = &at {
        // 用 `--at=<锚点>` 而不是 `--at <锚点>`：GUI 目前忽略所有 `--` 开头的参数，
        // 但**不**忽略跟在后面的那个独立值——它会被当成第二个文件打开，多出一个假标签。
        cmd.arg(format!("--at={at}"));
    }
    // 三路 stdio 全部接 null：GUI 是长命进程，只要它继承了调用方的管道，
    // 那边的 `output()` 就会一直等管道关闭（现象是"CLI 卡住不返回"）。
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd
        .spawn()
        .map_err(|e| Fail::not_found(format!("启动 {} 失败：{e}", exe.display())))?;
    let pid = child.id();
    // 刻意不 wait：wait 会变成"等用户把窗口关掉"，而 agent 的每条命令都必须立刻返回。
    // 交接靠的是 GUI 的单实例机制——接手的窗口已经把路径拿到手了。
    drop(child);

    let data = json!({
        "spawned": true,
        "exe": exe.display().to_string(),
        "pid": pid,
        "path": abs.display().to_string(),
        "at": at,
    });
    Ok(Outcome::new(data).human(format!(
        "gui.open  {}  →  已交给 {}（pid {pid}），路径由单实例机制转交给正在运行的窗口\n",
        abs.display(),
        exe.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_path_follows_localappdata() {
        let p = status_path_from(|k| match k {
            "LOCALAPPDATA" => Some(r"C:\Users\me\AppData\Local".to_string()),
            _ => None,
        })
        .unwrap();
        assert_eq!(p, Path::new(r"C:\Users\me\AppData\Local").join("orditex").join(STATUS_FILE));
    }

    #[test]
    fn status_path_needs_localappdata() {
        assert!(status_path_from(|_| None).is_none());
        assert!(status_path_from(|_| Some("   ".to_string())).is_none());
    }

    #[test]
    fn bom_in_status_file_is_tolerated() {
        // 记事本写出来的 BOM 不该让状态文件变成"坏 JSON"
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"pid":7,"line":3}"#);
        let st: GuiStatus = serde_json::from_slice(strip_bom(&bytes)).unwrap();
        assert_eq!(st.pid, 7);
        assert_eq!(st.line, 3);
    }

    #[test]
    fn unknown_fields_do_not_break_parsing() {
        // GUI 以后多写字段时，老 CLI 必须照读不误
        let st: GuiStatus =
            serde_json::from_str(r#"{"pid":1,"line":2,"future_field":[1,2,3]}"#).unwrap();
        assert_eq!(st.line, 2);
    }
}
