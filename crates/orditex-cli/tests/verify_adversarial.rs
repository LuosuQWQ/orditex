//! 对抗性检验：专挑 P6 自己测试没覆盖的角落。
//! 全部通过真实二进制 + 真实退出码验证（那才是 agent 看到的东西）。
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn workdir(tag: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("cli-adversarial")
        .join(tag);
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn run(args: &[&str], cwd: &Path) -> (i32, String, String) {
    let out = Command::new(EXE).args(args).current_dir(cwd).output().expect("跑不动二进制");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}


/// F-17 之后，写命令要求工程根存在——给测试目录补一个最小 manifest
fn seed_project(dir: &Path) {
    let orditex = dir.join(".orditex");
    let _ = fs::create_dir_all(&orditex);
    let _ = fs::write(orditex.join("project.json"), br#"{"version":1,"title":"t","roots":[]}"#);
}

fn seed(dir: &Path) -> PathBuf {
    seed_project(dir);
    let p = dir.join("a.md");
    fs::write(&p, "# 标题\n\n正文一行\n").unwrap();
    p
}

// 1) L2 守卫：hash 不符必须拒绝且文件不变
#[test]
fn l2_hash_mismatch_does_not_touch_file() {
    let dir = workdir("l2-mismatch");
    let p = seed(&dir);
    let before = fs::read(&p).unwrap();
    let src = dir.join("new.md");
    fs::write(&src, "全新的内容\n").unwrap();
    let (code, _out, err) = run(
        &["doc.write", "a.md", "--from", "new.md", "--expect-hash", "deadbeefdeadbeef", "--yes"],
        &dir,
    );
    assert_eq!(code, 3, "hash 不符必须返回 3，stderr={err}");
    assert_eq!(fs::read(&p).unwrap(), before, "被拒绝的命令绝不能动文件");
}

// 2) --dry-run 不能写盘、不能留审计
#[test]
fn dry_run_writes_nothing() {
    let dir = workdir("dry-run");
    let p = seed(&dir);
    let before = fs::read(&p).unwrap();
    let (code, _o, _e) = run(&["doc.patch", "a.md", "--range", "L1:1-L1:1", "--text", "X", "--dry-run"], &dir);
    assert_eq!(code, 0);
    assert_eq!(fs::read(&p).unwrap(), before, "dry-run 改了文件");
    // 审计应该记一条（agent 的试探也要留痕），但要标记 dry_run 且没有快照
    let audit = dir.join(".orditex").join("audit");
    let mut entries: Vec<_> = fs::read_dir(&audit).map(|d| d.flatten().collect()).unwrap_or_default();
    assert!(!entries.is_empty(), "dry-run 也应留审计（便于追问 agent 干了什么）");
    let f = entries.remove(0);
    let line = fs::read_to_string(f.path()).unwrap();
    let v: serde_json::Value = serde_json::from_str(line.lines().next().unwrap()).unwrap();
    assert_eq!(v["dry_run"], true, "审计没标 dry_run");
    assert!(v["snapshot"].is_null(), "dry-run 不该拍快照");
}

// 3) 路径逃逸：.. 不能跑出工程根
#[test]
fn path_escape_is_rejected() {
    let dir = workdir("escape");
    let _p = seed(&dir);
    let (code, _o, _e) = run(&["doc.read", "../outside.md"], &dir);
    assert!(code != 0, "越界路径应被拒绝，实际 {code}");
}

// 4) --json 输出必须是纯 JSON（agent 要直接解析）
#[test]
fn json_output_is_parseable() {
    let dir = workdir("json");
    let _p = seed(&dir);
    let (code, out, _e) = run(&["doc.stat", "a.md", "--json"], &dir);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(out.trim()).expect("--json 输出不是合法 JSON");
    assert_eq!(v["ok"], true);
    assert!(v["data"]["hash"].is_string(), "缺少 hash 字段");
}

// 5) 中文内容补丁：字节级正确
#[test]
fn patch_chinese_text_exactly() {
    let dir = workdir("cjk");
    seed_project(&dir);
    let p = dir.join("b.md");
    fs::write(&p, "第一行中文\n第二行\n").unwrap();
    let (code, _o, e) = run(&["doc.patch", "b.md", "--range", "L1:1-L1:3", "--text", "甲乙丙"], &dir);
    assert_eq!(code, 0, "{e}");
    let text = fs::read_to_string(&p).unwrap();
    // 契约：--range 左闭右开，L1:1-L1:3 覆盖「第一」两个字符
    assert_eq!(text, "甲乙丙行中文\n第二行\n", "中文字符范围算错了");
}

// 6) 审计是合法 JSONL，每行独立可解析
#[test]
fn audit_lines_are_valid_jsonl() {
    let dir = workdir("audit");
    let _p = seed(&dir);
    run(&["doc.patch", "a.md", "--range", "L1:1-L1:1", "--text", "A"], &dir);
    run(&["doc.patch", "a.md", "--range", "L1:1-L1:1", "--text", "B"], &dir);

    let audit_dir = dir.join(".orditex").join("audit");
    let mut files: Vec<_> = fs::read_dir(&audit_dir).unwrap().flatten().collect();
    assert!(!files.is_empty(), "没有审计文件");
    let f = files.remove(0);
    let content = fs::read_to_string(f.path()).unwrap();
    let mut n = 0;
    for line in content.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("审计行不是 JSON: {e}\n{line}"));
        assert!(v["cmd"].is_string());
        assert!(v["hash_before"].is_string(), "审计缺 hash_before");
        n += 1;
    }
    assert!(n >= 2, "两次写应有至少两条审计，实际 {n}");
}

// 7) 退出码矩阵：一条命令一个码，不能被吞
#[test]
fn exit_code_matrix() {
    let dir = workdir("codes");
    let _p = seed(&dir);
    let cases: Vec<(Vec<&str>, i32)> = vec![
        (vec!["commands"], 0),
        (vec!["doc.read", "nope.md"], 2),
        (vec!["nosuchcommand"], 2),
        (vec!["doc.write", "a.md", "--from", "x"], 3),
        (vec!["doc.read", "a.md", "--range", "byte:0-byte:999999"], 8),
    ];
    for (args, want) in cases {
        let (code, _o, _e) = run(&args, &dir);
        assert_eq!(code, want, "{args:?} 退出码应为 {want}，实际 {code}");
    }
}

// 8) stdout 干净：诊断信息必须走 stderr
#[test]
fn diagnostics_go_to_stderr_only() {
    let dir = workdir("streams");
    let _p = seed(&dir);
    let (code, out, err) = run(&["doc.read", "nope.md"], &dir);
    assert_eq!(code, 2);
    assert!(out.trim().is_empty(), "出错时 stdout 不该有内容: {out:?}");
    assert!(!err.trim().is_empty(), "出错信息应在 stderr");
}
