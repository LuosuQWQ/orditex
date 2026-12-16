//! 真机（真实桌面）验证：单实例转发 / 第二实例的时序死角。
//!
//! 这些用例会**真的拉起 GUI 进程**，只在有桌面的机器上跑：
//!
//! ```powershell
//! cargo test -p orditex-gui --test single_forward -- --ignored --nocapture
//! ```
//!
//! 默认 `#[ignore]`：没有桌面的环境（CI / 无头机）跑它会卡住或直接失败。
#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_orditex");

/// 这两个用例共用**全局单实例互斥量**和 `taskkill /IM orditex.exe`：绝不能并行跑，
/// 否则 A 的清场会把 B 刚拉起来的进程杀掉（表现为窗口列表空、假红）。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn workdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/real");
    let _ = std::fs::create_dir_all(&base);
    let d = base.join(format!("t-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn billboard() -> Option<PathBuf> {
    orditex_gui::config::appdata_dir().map(|d| d.join("ipc-hwnd.txt"))
}

/// 等某个进程出现标题匹配的窗口。
fn wait_window(pid: u32, needle: &str, timeout: Duration) -> Vec<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let titles: Vec<String> = orditex_gui::win::windows_of_pid(pid)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        if titles.iter().any(|t| t.contains(needle)) || Instant::now() >= deadline {
            return titles;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn kill(pid: u32) {
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
}

/// 开跑前清场：上一个用例没来得及收掉的 orditex 会握着单实例互斥量，
/// 后来的启动会全部转发到那个幽灵进程上（第一次跑这套用例就是这么假红的）。
fn cleanup_orditex() {
    let _ = Command::new("taskkill").args(["/IM", "orditex.exe", "/F"]).output();
    std::thread::sleep(Duration::from_millis(400));
    if let Some(b) = billboard() {
        let _ = std::fs::remove_file(b);
    }
}

/// DS-05：第二次启动在 +150ms（老进程窗口还没出来）时，**文件也必须开出来**。
#[test]
#[ignore = "需要真实桌面：会拉起两个 GUI 进程"]
fn ds05_second_launch_150ms_later_still_opens_the_file() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cleanup_orditex();
    let dir = workdir("ds05");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    std::fs::write(&a, "# A\n\n甲\n").unwrap();
    std::fs::write(&b, "# B\n\n乙\n").unwrap();

    let child_a = Command::new(BIN)
        .arg(&a)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("起不来第一个实例");
    std::thread::sleep(Duration::from_millis(150));
    let mut child_b = Command::new(BIN)
        .arg(&b)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("起不来第二个实例");

    // 第二个进程应当转发完就退出（exit 0）
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut exited = false;
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child_b.try_wait() {
            exited = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let titles = wait_window(child_a.id(), "b.md", Duration::from_secs(6));
    assert!(exited, "第二个实例应当转发完就退出");
    assert!(
        titles.iter().any(|t| t.contains("a.md")),
        "第一个文件窗口应当在：{titles:?}"
    );
    assert!(
        titles.iter().any(|t| t.contains("b.md")),
        "第二个文件也必须开出来（DS-05：以前直接丢掉）：{titles:?}"
    );

    kill(child_a.id());
    let _ = child_b.kill();
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-22：已经有两个窗口时再转发一个文件，必须开在**能收消息的那个**窗口所在进程里。
#[test]
#[ignore = "需要真实桌面：会拉起 GUI 进程"]
fn st22_forward_targets_the_hooked_main_window() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cleanup_orditex();
    let dir = workdir("st22");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    let c = dir.join("c.md");
    std::fs::write(&a, "# A\n\n甲\n").unwrap();
    std::fs::write(&b, "# B\n\n乙\n").unwrap();
    std::fs::write(&c, "# C\n\n丙\n").unwrap();

    let child = Command::new(BIN)
        .arg(&a)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("起不来");
    let _ = wait_window(child.id(), "a.md", Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(500));

    // 先制造"多窗口"现场：转发 b.md（会再开一个窗口）
    let child_b = Command::new(BIN)
        .arg(&b)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("起不来");
    let _ = wait_window(child.id(), "b.md", Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(400));

    // 公告牌必须指向本进程的一个真实窗口（发送方靠它选对目标，不再靠 Z 序猜）
    let bill = orditex_gui::ipc::published_hwnd();
    let wins = orditex_gui::win::windows_of_pid(child.id());
    assert!(bill != 0, "主窗口应当公告自己的 hwnd；实际窗口：{wins:?}");
    assert!(
        wins.iter().any(|(h, _)| *h == bill),
        "公告牌 {bill} 必须是本进程的窗口；实际：{wins:?}"
    );
    let _ = child_b;

    let mut child2 = Command::new(BIN)
        .arg(&c)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("起不来");
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child2.try_wait() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let titles = wait_window(child.id(), "c.md", Duration::from_secs(6));
    assert!(
        titles.iter().any(|t| t.contains("c.md")),
        "转发的文件必须开在同一进程里（ST-22）：{titles:?}"
    );

    kill(child.id());
    let _ = child2.kill();
    let _ = std::fs::remove_dir_all(&dir);
}
