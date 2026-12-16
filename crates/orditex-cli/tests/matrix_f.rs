//! 验收清单 F 组（CLI，18 条）：一条 ID 一个 `#[test]`，直接跑二进制断言**退出码**与 JSON 信封。
//!
//! 依据 `docs/16-验收清单-超级列表.md` F 组；参考 `tests/cli.rs` 的调用方式。
//! 临时目录统一在 `work/matrix-ef/<id>/`。跳过项用 `#[ignore]` 并写明原因。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

// ---------------------------------------------------------------- 公用件

fn matrix_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/matrix-ef")
}

/// 每个测试一个独立目录（先删干净）。
fn scratch(tag: &str) -> PathBuf {
    let dir = matrix_root().join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建临时目录失败");
    dir
}

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("跑不动 orditex-cli")
}

fn run_stdin(dir: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("跑不动 orditex-cli");
    // 子进程可能在读 stdin 之前就退出（守卫拒绝），写失败不算错。
    let _ = child.stdin.as_mut().unwrap().write_all(stdin.as_bytes());
    drop(child.stdin.take());
    child.wait_with_output().unwrap()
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

/// stdout 最后一行 JSON 信封。
fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行：{:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）：{line}"))
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap_or_else(|e| panic!("读 {rel} 失败：{e}"))
}

/// 建工程 + 一篇「第一章.md」（内容 `原文\n`）。
fn project(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "验收工程"]);
    assert_eq!(code(&out), 0, "proj.new 失败：{}", stderr(&out));
    std::fs::write(dir.join("第一章.md"), "原文\n").unwrap();
    dir
}

fn doc_hash(dir: &Path, rel: &str) -> String {
    let out = run_in(dir, &["doc.stat", rel, "--json"]);
    assert_eq!(code(&out), 0, "doc.stat 失败：{}", stderr(&out));
    envelope(&out)["data"]["hash"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------- F 组

/// F-01 42 条命令都有 `--help`，参数齐全。
#[test]
fn f01_every_command_has_help_with_params() {
    let dir = scratch("f01");
    let mut checked = 0usize;
    for id in orditex_core::CommandId::ALL {
        let spec = id.spec();
        let out = run_in(&dir, &[spec.id, "--help"]);
        assert_eq!(code(&out), 0, "{} --help 退出码不是 0：{}", spec.id, stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(spec.id), "{} --help 没写命令名：{text}", spec.id);
        for p in orditex_cli::spec::params(*id) {
            let flag = if orditex_cli::spec::positionals(*id).contains(&p.name.as_str()) {
                p.name.clone()
            } else {
                format!("--{}", p.name.replace('_', "-"))
            };
            assert!(text.contains(&flag), "{} --help 缺参数 {flag}\n{text}", spec.id);
        }
        checked += 1;
    }
    assert_eq!(checked, 42, "命令表应是 42 条，实际 {checked}");
}

/// F-02 L2 无 `--expect-hash`：exit 3，不写盘。
#[test]
fn f02_l2_without_expect_hash_exits_3_and_does_not_write() {
    let dir = project("f02");
    let out = run_stdin(&dir, &["doc.write", "第一章.md", "--from", "-", "--yes", "--json"], "新内容\n");
    assert_eq!(code(&out), 3, "L2 缺 --expect-hash 必须退出 3：{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["code"], 3);
    assert_eq!(env["ok"], false);
    assert_eq!(read(&dir, "第一章.md"), "原文\n", "被拒绝时不能写盘");
}

/// F-03 hash 不符：exit 3。
#[test]
fn f03_hash_mismatch_exits_3() {
    let dir = project("f03");
    let good = doc_hash(&dir, "第一章.md");
    let bad = "0000000000000000";
    assert_ne!(good, bad, "样本 hash 恰好是全 0，换个值");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", bad, "--yes", "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 3, "hash 不符必须退出 3：{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["error"], "hash mismatch");
    assert_eq!(env["data"]["expected"], bad);
    assert_eq!(env["data"]["actual"], good.as_str());
    assert_eq!(read(&dir, "第一章.md"), "原文\n", "hash 不符时不能写盘");
}

/// F-04 `--dry-run`：内容不变、无快照、有审计。
#[test]
fn f04_dry_run_writes_nothing_but_audits() {
    let dir = project("f04");
    let out = run_in(&dir, &["doc.patch", "第一章.md", "--range", "L1", "--text", "改了", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["dry_run"], true);
    assert_eq!(read(&dir, "第一章.md"), "原文\n", "dry-run 改动了文件");

    let list = run_in(&dir, &["snapshot.list", "第一章.md", "--json"]);
    assert_eq!(code(&list), 0, "{}", stderr(&list));
    assert_eq!(envelope(&list)["data"]["count"], 0, "dry-run 不该拍快照");

    let audit = run_in(&dir, &["audit", "--json"]);
    assert_eq!(code(&audit), 0, "{}", stderr(&audit));
    let recs = envelope(&audit)["data"]["records"].as_array().cloned().unwrap_or_default();
    let rec = recs
        .iter()
        .find(|r| r["cmd"] == "doc.patch")
        .unwrap_or_else(|| panic!("审计里没有 doc.patch 记录：{recs:?}"));
    assert_eq!(rec["dry_run"], true, "审计没标 dry_run：{rec}");
}

/// F-05 路径逃逸 `../`：拒绝。
#[test]
fn f05_path_escape_is_refused() {
    let root = scratch("f05");
    let proj = root.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    assert_eq!(code(&run_in(&proj, &["proj.new", ".", "--title", "逃逸测试"])), 0);
    std::fs::write(root.join("outside.md"), "外界原文\n").unwrap();

    let out = run_in(&proj, &["doc.patch", "../outside.md", "--range", "L1", "--text", "被改写", "--json"]);
    let outside = std::fs::read_to_string(root.join("outside.md")).unwrap();
    assert_ne!(
        code(&out),
        0,
        "工程外的 ../ 路径应被拒绝；实际退出码 0，工程外文件变成 {:?}\nstdout: {}\nstderr: {}",
        outside,
        stdout(&out),
        stderr(&out)
    );
    assert_eq!(outside, "外界原文\n", "工程外文件被改写了");
}

/// F-06 `--json` 输出纯 JSON 可解析。
#[test]
fn f06_json_output_is_pure_json() {
    let dir = project("f06");
    let cases: Vec<Vec<&str>> = vec![
        vec!["doc.stat", "第一章.md"],
        vec!["doc.read", "第一章.md"],
        vec!["proj.info"],
        vec!["search", "原文"],
        vec!["audit"],
        vec!["commands"],
    ];
    for case in cases {
        let mut args = case.clone();
        args.push("--json");
        let out = run_in(&dir, &args);
        assert_eq!(code(&out), 0, "{case:?} 失败：{}", stderr(&out));
        let text = stdout(&out);
        assert!(!text.trim().is_empty(), "{case:?} 没有输出");
        let v: Value = serde_json::from_str(text.trim())
            .unwrap_or_else(|e| panic!("{case:?} 的 stdout 不是纯 JSON（{e}）：{text:?}"));
        assert_eq!(v["ok"], true, "{case:?} 信封 ok 不是 true：{text}");
        assert!(v["data"].is_object() || v["data"].is_array(), "{case:?} 缺 data：{text}");
    }
}

/// F-07 审计 JSONL：每行独立可解析。
#[test]
fn f07_audit_jsonl_lines_are_independently_parseable() {
    let dir = project("f07");
    for text in ["第一次\n", "第二次\n"] {
        let hash = doc_hash(&dir, "第一章.md");
        let out = run_stdin(
            &dir,
            &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
            text,
        );
        assert_eq!(code(&out), 0, "写失败：{}", stderr(&out));
    }

    let audit_dir = dir.join(".orditex").join("audit");
    assert!(audit_dir.is_dir(), "缺 .orditex/audit 目录");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&audit_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("jsonl"))
        .collect();
    assert!(!files.is_empty(), "没有 jsonl 审计文件");
    files.sort();

    let mut total = 0usize;
    for f in &files {
        let body = std::fs::read_to_string(f).unwrap();
        for (i, line) in body.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let v: Value = serde_json::from_str(line).unwrap_or_else(|e| {
                panic!("{} 第 {} 行不是独立 JSON（{e}）：{line:?}", f.display(), i + 1);
            });
            assert!(v["cmd"].is_string(), "{} 第 {} 行缺 cmd：{line}", f.display(), i + 1);
            assert!(v["path"].is_string(), "{} 第 {} 行缺 path：{line}", f.display(), i + 1);
            assert!(v["ts"].as_str().unwrap_or("").contains('T'), "{} 第 {} 行缺 ts：{line}", f.display(), i + 1);
            total += 1;
        }
    }
    assert!(total >= 2, "审计记录数 {total}，应至少 2 条");

    // 人读日志也要有，一行一条
    let log = std::fs::read_to_string(dir.join(".orditex").join("agent.log")).expect("缺 agent.log");
    assert!(log.lines().count() >= 2, "agent.log 行数不足：{log}");
}

/// F-08 退出码矩阵 0/2/3/8。
#[test]
fn f08_exit_code_matrix() {
    let dir = project("f08");

    let out = run_in(&dir, &["doc.read", "第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "正常读 → 0：{}", stderr(&out));

    let out = run_in(&dir, &["doc.read", "不存在.md", "--json"]);
    assert_eq!(code(&out), 2, "路径不存在 → 2：{}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "not found");

    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", "0000000000000000", "--yes", "--json"],
        "x\n",
    );
    assert_eq!(code(&out), 3, "hash 不符 → 3：{}", stderr(&out));

    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "byte:0-byte:99999", "--json"]);
    assert_eq!(code(&out), 8, "偏移越界 → 8：{}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "out of range");
}

/// F-09 出错时 stdout 干净：诊断走 stderr。
#[test]
fn f09_errors_keep_stdout_clean() {
    let dir = project("f09");
    let out = run_in(&dir, &["doc.read", "不存在.md"]);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(
        stdout(&out).trim().is_empty(),
        "人读模式的 stdout 里混进了诊断：{:?}",
        stdout(&out)
    );
    assert!(
        stderr(&out).contains("错误[2") && stderr(&out).contains("文件不存在"),
        "诊断没走 stderr：{:?}",
        stderr(&out)
    );
}

/// F-10 管道 `echo x | orditex-cli doc.insert` 可用。
#[test]
fn f10_stdin_pipe_works() {
    let dir = project("f10");
    let out = run_stdin(&dir, &["doc.insert", "第一章.md", "--at", "end", "--text", "-", "--json"], "来自管道");
    assert_eq!(code(&out), 0, "管道喂文本失败：{}", stderr(&out));
    assert_eq!(read(&dir, "第一章.md"), "原文\n来自管道", "管道内容没写进去");
}

/// F-11 watch 感知外部修改：吐 JSONL 事件。
#[test]
fn f11_watch_emits_jsonl_on_external_change() {
    let dir = project("f11");
    let child = Command::new(BIN)
        .args(["watch", ".", "--limit", "1", "--interval-ms", "60"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("起不动 watch");
    std::thread::sleep(std::time::Duration::from_millis(400));
    // 等过 mtime 的 1 秒粒度，避免"改了但时间戳没变"导致漏事件
    std::thread::sleep(std::time::Duration::from_millis(1200));
    std::fs::write(dir.join("第一章.md"), "外部改过了，长度也不同\n").unwrap();

    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), 0, "watch 应干净退出：{}", stderr(&out));
    let text = stdout(&out);
    let line = text.lines().next().unwrap_or_else(|| panic!("watch 没吐事件：{text:?}"));
    let ev: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("事件不是 JSON（{e}）：{line}"));
    assert_eq!(ev["event"], "changed", "事件类型不对：{line}");
    assert_eq!(ev["path"], "第一章.md", "事件路径不对：{line}");
    assert_eq!(ev["hash"].as_str().unwrap_or("").len(), 16, "hash 不是 16 位：{line}");
    assert!(ev["ts"].as_str().unwrap_or("").contains('T'), "缺 ts：{line}");
}

/// F-12 标了 **S**：需要 GUI 进程真的持锁（跨进程 + GUI 环境），本轮跳过。
#[test]
#[ignore = "F-12 是 S 项：需要 GUI 进程真实持锁（跨进程 + 图形环境），自动化环境跑不了"]
fn f12_locked_by_gui_exits_4() {
    // 手工步骤：GUI 打开同一文件 → CLI 写该文件 → 期望 exit 4 / error "locked"。
    // 注：CLI 侧被「别的进程持锁」这条路径已有 tests/cli.rs::exit_4_locked_when_lock_held 覆盖，
    // 但那里是伪造锁文件，不等于 GUI 真持锁，故本项仍按 S 跳过。
    let _ = scratch("f12");
}

/// F-13 标了 **S**：需要 GBK 代码页的控制台（chcp 936 + 真实终端）。
#[test]
#[ignore = "F-13 是 S 项：需要 GBK 控制台的交互式终端，管道/重定向测不到乱码"]
fn f13_gbk_console_shows_chinese() {
    // 手工步骤：chcp 936 → orditex-cli doc.read 第一章.md → 期望中文正常显示
    // （实现走 WriteConsoleW：out::write_stream_res 只在 is_terminal() 为真时用宽字符通道，
    //  自动化里 stdout 一定是管道，走不到那条分支。）
    let _ = scratch("f13");
}

/// F-14 `replace` 多文件：`--yes` 必填。
#[test]
fn f14_replace_multi_file_requires_yes() {
    let dir = scratch("f14");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "批量替换"])), 0);
    std::fs::write(dir.join("a.md"), "海风从窗缝里吹进来\n").unwrap();
    std::fs::write(dir.join("b.md"), "又是海风\n").unwrap();

    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--json"]);
    assert_ne!(code(&out), 0, "多文件 replace 没 --yes 应拒绝：{}", stderr(&out));
    let msg = format!("{}{}", stderr(&out), stdout(&out));
    assert!(msg.contains("--yes"), "拒绝信息没提 --yes：{msg}");
    assert_eq!(read(&dir, "a.md"), "海风从窗缝里吹进来\n", "被拒绝时不能写盘");
    assert_eq!(read(&dir, "b.md"), "又是海风\n", "被拒绝时不能写盘");

    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["files"], 2, "应改 2 个文件：{}", env["data"]);
    assert_eq!(env["data"]["matches"], 2, "应命中 2 处：{}", env["data"]);
    assert_eq!(read(&dir, "a.md"), "潮声从窗缝里吹进来\n");
    assert_eq!(read(&dir, "b.md"), "又是潮声\n");
}

/// F-15 锚点 `L12:3` / `byte:1024` / `after:文本` 解析正确。
#[test]
fn f15_anchor_forms_resolve_correctly() {
    let dir = project("f15");
    // 80 行等长（每行 17 字节）方便算字节偏移；末尾放一段唯一文本给 after: 用。
    let mut content: String = std::iter::repeat("0123456789ABCDEF\n").take(80).collect();
    content.push_str("TAILMARK_END\n");
    std::fs::write(dir.join("第一章.md"), &content).unwrap();

    // L12:3-L12:5 → 第 12 行第 3..5 列（列按字符、1 起）→ "23"
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "L12:3-L12:5", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["text"], "23", "L12:3-L12:5 解析不对");

    // byte:1024-byte:1030 → 第 61 行（起点 60*17=1020）偏移 4..10 → "456789"
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "byte:1024-byte:1030", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["text"], "456789", "byte: 锚点解析不对");

    // after:TAILMARK → 紧跟在该文本之后插入（80*17 = 1360 是末段起点）
    let out = run_in(&dir, &["doc.insert", "第一章.md", "--at", "after:TAILMARK", "--text", "X", "--json"]);
    assert_eq!(code(&out), 0, "after: 锚点失败：{}", stderr(&out));
    let after = read(&dir, "第一章.md");
    assert!(
        after.ends_with("TAILMARKX_END\n"),
        "after: 插入位置不对，末段变成 {:?}",
        &after[after.len().saturating_sub(24)..]
    );
    assert_eq!(after.len(), content.len() + 1, "after: 插入了多于 1 个字节");

    // 找不到锚点文本 → 2（不是静默插入到别处）
    let out = run_in(&dir, &["doc.insert", "第一章.md", "--at", "after:没有这句", "--text", "x", "--json"]);
    assert_eq!(code(&out), 2, "找不到锚点文本应 2：{}", stderr(&out));
}
/// F-16 批量替换 dry-run：不写盘。
#[test]
fn f16_batch_replace_dry_run_writes_nothing() {
    let dir = scratch("f16");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "批量 dry-run"])), 0);
    std::fs::write(dir.join("a.md"), "海风一\n海风二\n").unwrap();
    std::fs::write(dir.join("b.md"), "海风三\n").unwrap();

    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["dry_run"], true);
    assert_eq!(env["data"]["files"], 2, "应报告 2 个文件：{}", env["data"]);
    assert_eq!(env["data"]["matches"], 3, "应报告 3 处：{}", env["data"]);
    assert_eq!(read(&dir, "a.md"), "海风一\n海风二\n", "dry-run 改动了 a.md");
    assert_eq!(read(&dir, "b.md"), "海风三\n", "dry-run 改动了 b.md");

    // 空壳检查：连快照都不该有（dry-run 走的是同一条 apply 路径）
    for doc in ["a.md", "b.md"] {
        let list = run_in(&dir, &["snapshot.list", doc, "--json"]);
        assert_eq!(code(&list), 0, "{}", stderr(&list));
        assert_eq!(envelope(&list)["data"]["count"], 0, "dry-run 给 {doc} 拍了快照");
    }
}

/// F-17 命令在不存在工程时：明确报错，不凭空造 project.json。
#[test]
fn f17_no_project_does_not_fabricate_project_json() {
    let dir = scratch("f17");
    std::fs::write(dir.join("随笔.md"), "随手写的内容\n").unwrap();
    assert!(!dir.join(".orditex").exists(), "前置条件：目录里不该有 .orditex");

    let out = run_in(&dir, &["doc.patch", "随笔.md", "--range", "L1", "--text", "改了", "--json"]);
    let project_json = dir.join(".orditex").join("project.json");
    let fabricated = project_json.exists();
    let orditex_dir = dir.join(".orditex");
    let artifacts: Vec<String> = if orditex_dir.is_dir() {
        std::fs::read_dir(&orditex_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect()
    } else {
        vec![]
    };
    let text_after = read(&dir, "随笔.md");

    println!(
        "F-17 现场：exit={} project.json={} .orditex/={:?} 正文={:?}\nstdout={}\nstderr={}",
        code(&out),
        fabricated,
        artifacts,
        text_after,
        stdout(&out),
        stderr(&out)
    );
    assert_ne!(
        code(&out),
        0,
        "非工程目录里执行写命令应明确报错；实际 exit 0（正文变成 {:?}，.orditex/ 里生成了 {:?}）",
        text_after,
        artifacts
    );
    assert!(!fabricated, "不得凭空造 project.json");
}

/// F-18 审计写入失败（模拟"盘满"）：不否定已完成的写。
#[test]
fn f18_audit_failure_does_not_deny_the_write() {
    let dir = project("f18");
    // 让审计目录不可建：把 .orditex/audit 换成同名普通文件（等价于"写不进审计"）。
    let audit_dir = dir.join(".orditex").join("audit");
    let _ = std::fs::remove_dir_all(&audit_dir);
    std::fs::write(&audit_dir, "not a directory").unwrap();

    let hash = doc_hash(&dir, "第一章.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
        "审计写不进去但正文必须落盘\n",
    );
    let body = read(&dir, "第一章.md");
    println!("F-18 现场：exit={} 正文={:?}\nstderr={}", code(&out), body, stderr(&out));

    assert_eq!(code(&out), 0, "审计失败不该让整次写入失败：{}", stderr(&out));
    assert_eq!(body, "审计写不进去但正文必须落盘\n", "审计失败把已完成的写也否定了");
    assert!(
        stderr(&out).contains("审计写入失败"),
        "应给出审计失败的警告（否则用户以为审计里有这条）：{:?}",
        stderr(&out)
    );
    // 返回信封仍然 ok（写成功了）
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["changed"], true);
}


// ---------------------------------------------------------------- watch 事件合并

/// 一次保存 = 一串文件系统状态（truncate+write 或 write+rename）。
/// watcher 必须把它们**合成一条** changed，不能报两次。
#[test]
fn f11b_watch_coalesces_one_save_into_one_event() {
    let dir = scratch("watch-coalesce");
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("a.md");
    std::fs::write(&f, "one\n").unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_orditex-cli"))
        .args(["watch", dir.to_str().unwrap(), "--interval-ms", "60", "--settle-ms", "120", "--limit", "1", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn watch");

    std::thread::sleep(std::time::Duration::from_millis(400));
    // 模拟"一次保存"：先截断成空，再写内容（两步，中间有一个空状态）
    std::fs::write(&f, "").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(&f, "two\n").unwrap();

    let out = child.wait_with_output().expect("wait");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    // stdout 里除了事件行，最后还有一条"收尾信封"（带 events/stopped），只数事件行
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.trim_start().starts_with('{') && l.contains("\"event\""))
        .collect();
    assert_eq!(lines.len(), 1, "一次保存应只报一条事件，实际:\n{text}");
    let v: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(v["event"], "changed");
    assert_eq!(v["path"], "a.md");
    // 报出来的 hash 必须是**最终内容**的，不是中间的空
    let expect = {
        let bytes = std::fs::read(&f).unwrap();
        let t = orditex_store::encoding::decode(&bytes).text;
        // 与 CLI 的 ctx::hex 保持一致：16 位小写十六进制
        // 用 CLI 自己的哈希，别在测试里另算一份
        orditex_cli::ctx::hex(orditex_cli::ctx::hash_text(&t))
    };
    assert_eq!(v["hash"], expect, "报的 hash 应是最终内容");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- ReDoS 保护

/// 用户写 `a*a*a*a*a*b` 这种正则，在长串上是指数级。
/// 外部项目（JLine3 CVE-2026-77421）就是没做保护，一条搜索把线程钉在 100% CPU。
/// 我们要求：必须**在毫秒级**返回，并且能标记"这次是超预算放弃的"。
#[test]
fn f19_regex_with_nested_quantifiers_does_not_hang() {
    use orditex_cli::regex_lite::Regex;
    let re = Regex::new("a*a*a*a*a*b").expect("合法正则");
    let text: String = "a".repeat(60);
    let t = std::time::Instant::now();
    let hit = re.find_at(&text, 0);
    let dt = t.elapsed();
    assert!(dt.as_millis() < 500, "匹配耗时 {dt:?}，预算是毫秒级");
    // 没有 b，正确结果是 None；关键是不能卡住
    assert!(hit.is_none());
    assert!(re.exhausted(), "应当标记：这次超了步数预算");
}

/// 正常正则不受预算影响。
#[test]
fn f19b_normal_regex_still_works() {
    use orditex_cli::regex_lite::Regex;
    let re = Regex::new("\\d+").expect("合法");
    let m = re.find_at("abc 123 def", 0).expect("应当命中");
    assert_eq!(&"abc 123 def"[m.start..m.end], "123");
    assert!(!re.exhausted());
}
