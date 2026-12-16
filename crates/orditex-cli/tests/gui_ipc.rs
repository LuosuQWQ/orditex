//! `gui.open` / `gui.status` 的端到端测试：跑真二进制，断言**退出码**与 JSON 信封。
//!
//! 状态文件的位置由 `LOCALAPPDATA` 推出来，所以每个用例都把它指到自己的临时目录：
//! 既不会读到本机上真 GUI 写的文件，也不需要 GUI 正在跑。
//! 临时目录一律在 `work/cli-test/` 下（P6 硬约束）。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn base_dir() -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/cli-test");
    let _ = std::fs::create_dir_all(&base);
    norm(&base)
}

/// 词法规整：`CARGO_MANIFEST_DIR/../../work` 里带 `..`，直接拿去和 CLI 输出的
/// 绝对路径比会差一截。CLI 侧本身也是词法规整（`ctx::lexical`），这里对齐即可，
/// 不用 `canonicalize`——那会带出 `\\?\` 前缀，反而和用户看到的路径不一样。
fn norm(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 每个测试一个独立目录（先删干净，避免上一次残留）。
fn tmpdir(tag: &str) -> PathBuf {
    let dir = base_dir().join(format!("gui-ipc-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 跑 CLI，并显式接管会决定结果的环境变量。
fn run(dir: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Output {
    let mut c = Command::new(BIN);
    c.args(args).current_dir(dir);
    // 先把开发机上真实的值摘掉，再按需注入：否则"本机正好开着 GUI"会污染结果。
    c.env_remove("LOCALAPPDATA");
    c.env_remove("ORDITEX_GUI_EXE");
    for (k, v) in envs {
        c.env(k, v);
    }
    c.output().expect("跑不动 orditex-cli")
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// stdout 最后一行必须是 JSON 信封。
fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

/// 失败信封里的人话（`--json` 模式下错误走 stdout 的信封，不走 stderr——契约 01 §5）。
fn fail_message(out: &Output) -> String {
    let env = envelope(out);
    assert_eq!(env["ok"], json!(false), "这不是失败信封: {env}");
    env["message"].as_str().unwrap_or("").to_string()
}

/// 往 `<LOCALAPPDATA>\orditex\gui-status.json` 写一份状态（等价于 GUI 侧那一份）。
fn write_status(localappdata: &Path, body: &str) {
    let dir = localappdata.join("orditex");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gui-status.json"), body).unwrap();
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- gui.status

#[test]
fn status_without_file_exits_2() {
    let dir = tmpdir("status-missing");
    let out = run(&dir, &["gui.status", "--json"], &[("LOCALAPPDATA", &dir)]);
    assert_eq!(code(&out), 2, "没有状态文件 → 2: {}", stderr(&out));
    assert_eq!(envelope(&out)["code"], json!(2));
    // 人话必须点出缺的是哪个文件，agent 才不用猜
    assert!(fail_message(&out).contains("gui-status.json"), "{}", stdout(&out));

    // 非 --json 模式：stderr 一行人话，stdout 一个字都不能有
    let out = run(&dir, &["gui.status"], &[("LOCALAPPDATA", &dir)]);
    assert_eq!(code(&out), 2);
    assert!(stdout(&out).is_empty(), "失败时 stdout 不能有内容: {}", stdout(&out));
    assert!(stderr(&out).contains("窗口没在运行"), "{}", stderr(&out));
}

#[test]
fn status_reports_doc_path_and_line() {
    let dir = tmpdir("status-ok");
    let doc = dir.join("第一章.md");
    std::fs::write(&doc, "一\n二\n").unwrap();
    let body = json!({
        "pid": std::process::id(),
        "doc_path": doc.display().to_string(),
        "title": "第一章",
        "cursor": 12,
        "line": 7,
        "col": 3,
        "dirty": true,
        "tabs": 4,
        "updated_unix": now_unix(),
    })
    .to_string();
    write_status(&dir, &body);

    let out = run(&dir, &["gui.status", "--json"], &[("LOCALAPPDATA", &dir)]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], json!(true));
    let data = &env["data"];
    assert_eq!(data["doc_path"], json!(doc.display().to_string()));
    assert_eq!(data["line"], json!(7));
    assert_eq!(data["col"], json!(3));
    assert_eq!(data["tabs"], json!(4));
    assert_eq!(data["dirty"], json!(true));
    assert_eq!(data["pid"].as_u64().unwrap(), std::process::id() as u64);
    assert_eq!(data["running"], json!(true));

    // 人读模式：路径与行号都得在里面（这条命令的用处就是"人正在看哪一行"）
    let out = run(&dir, &["gui.status"], &[("LOCALAPPDATA", &dir)]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(&doc.display().to_string()), "人读输出缺路径: {text}");
    assert!(text.contains("第 7 行"), "人读输出缺行号: {text}");
    assert!(text.contains("4 个标签"), "人读输出缺标签数: {text}");
}

#[test]
fn status_bad_json_exits_2_without_panic() {
    let dir = tmpdir("status-badjson");
    write_status(&dir, "{ 这不是 JSON, 只是半截文件");
    let out = run(&dir, &["gui.status", "--json"], &[("LOCALAPPDATA", &dir)]);
    // 坏 JSON 是"没有可用状态"，不是内部错误：2 而不是 1；更不能 panic 成 101
    assert_eq!(code(&out), 2, "坏 JSON → 2: {}", stderr(&out));
    let msg = fail_message(&out);
    assert!(msg.contains("JSON"), "{}", msg);
    assert!(!stderr(&out).contains("panicked"), "{}", stderr(&out));
}

#[test]
fn status_stale_file_exits_2() {
    let dir = tmpdir("status-stale");
    let body = json!({
        "pid": std::process::id(),
        "title": "第一章",
        "line": 1,
        "updated_unix": now_unix() - 600,
    })
    .to_string();
    write_status(&dir, &body);
    let out = run(&dir, &["gui.status", "--json"], &[("LOCALAPPDATA", &dir)]);
    assert_eq!(code(&out), 2, "十分钟没更新 → 2: {}", stderr(&out));
    // 阈值要写在人话里，否则用户会奇怪"明明有文件，为什么说没窗口"
    let msg = fail_message(&out);
    assert!(msg.contains("30 秒"), "{}", msg);
    // 不能写死 "600 秒"：`now_unix()` 与命令行进程取时间差了几毫秒，
    // 碰巧跨过整秒就会变成 601 —— 并行跑全套时这里红过好几次。
    // 只要求"报出来的时间是 600 出头"，别把秒跨界当失败。
    let secs: Vec<u32> = msg
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    assert!(
        secs.iter().any(|s| (600..=605).contains(s)),
        "顺便报出实际停了多久（600 出头）: {msg} / {secs:?}"
    );
}

#[test]
fn status_without_localappdata_exits_2() {
    let dir = tmpdir("status-noenv");
    // 不注入 LOCALAPPDATA：推不出路径就该老实报 2
    let out = run(&dir, &["gui.status", "--json"], &[]);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(fail_message(&out).contains("LOCALAPPDATA"), "{}", stdout(&out));
}

// ---------------------------------------------------------------- gui.open

#[test]
fn open_missing_exe_exits_2() {
    let dir = tmpdir("open-noexe");
    std::fs::write(dir.join("第一章.md"), "内容\n").unwrap();
    let ghost = dir.join("no-such-orditex.exe");
    let out = run(
        &dir,
        &["gui.open", "第一章.md", "--json"],
        &[("LOCALAPPDATA", &dir), ("ORDITEX_GUI_EXE", &ghost)],
    );
    assert_eq!(code(&out), 2, "找不到 orditex.exe → 2: {}", stderr(&out));
    assert!(fail_message(&out).contains("ORDITEX_GUI_EXE"), "{}", stdout(&out));
}

#[test]
fn open_missing_path_exits_2() {
    let dir = tmpdir("open-nopath");
    // exe 是存在的（拿 CLI 自己顶替），所以这里的 2 只能来自"路径不存在"
    let fake = PathBuf::from(BIN);
    let out = run(
        &dir,
        &["gui.open", "根本没有这个文件.md", "--json"],
        &[("LOCALAPPDATA", &dir), ("ORDITEX_GUI_EXE", &fake)],
    );
    assert_eq!(code(&out), 2, "路径不存在 → 2: {}", stderr(&out));
    assert!(fail_message(&out).contains("根本没有这个文件.md"), "{}", stdout(&out));
}

#[test]
fn open_spawns_gui_and_returns_at_once() {
    let dir = tmpdir("open-spawn");
    let doc = dir.join("第一章.md");
    std::fs::write(&doc, "内容\n").unwrap();
    // 拿 CLI 自己当假的 orditex.exe：它一定会立刻退出（"命令不存在"），
    // 既能验证 argv 里真的带着路径，又不会像真 GUI 那样把测试进程挂在等待里。
    let fake = PathBuf::from(BIN);
    let out = run(
        &dir,
        &["gui.open", "第一章.md", "--at", "L3", "--json"],
        &[("LOCALAPPDATA", &dir), ("ORDITEX_GUI_EXE", &fake)],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let data = &env["data"];
    assert_eq!(data["spawned"], json!(true));
    assert_eq!(data["path"], json!(doc.display().to_string()));
    assert_eq!(data["exe"], json!(fake.display().to_string()));
    assert_eq!(data["at"], json!("L3"));
    assert!(data["pid"].as_u64().unwrap() > 0);
    // 子进程的 stdio 必须被摘掉：继承了调用方的管道的话，
    // 被启动的 GUI 会一直握着那个管道，`output()` 就永远不返回
    assert!(stderr(&out).is_empty(), "子进程的 stderr 漏上来了: {}", stderr(&out));
}