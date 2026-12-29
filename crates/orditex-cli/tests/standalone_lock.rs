//! CLI `doc.stat` must see the GUI's standalone per-file lock (appdata state root),
//! while standalone files remain read-only for CLI write commands.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn tmpdir(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/cli-test")
        .join(format!("it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_in(dir: &Path, args: &[&str], state_base: &Path) -> Output {
    Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .env("ORDITEX_STANDALONE_ROOT", state_base)
        .output()
        .expect("跑不动 orditex-cli")
}

fn envelope(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, String::from_utf8_lossy(&out.stderr)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

#[test]
fn standalone_doc_stat_reports_gui_lock_without_writing_state() {
    let dir = tmpdir("standalone-lock");
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let doc = docs.join("独立稿.md");
    std::fs::write(&doc, "正文\n").unwrap();
    let state_base = dir.join("state");
    unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &state_base); }
    let doc_s = doc.to_string_lossy().to_string();

    // 只读查询：未持锁时 locked=false，且绝不创建状态目录或文稿目录 .orditex。
    let out = run_in(&docs, &["doc.stat", &doc_s, "--json"], &state_base);
    assert_eq!(out.status.code(), Some(0), "doc.stat 应成功: {:?}", out.stderr);
    assert_eq!(envelope(&out)["data"]["locked"], Value::Bool(false));
    assert!(!state_base.exists(), "只读 doc.stat 不得创建任何状态目录");
    assert!(!docs.join(".orditex").exists(), "独立文件不得出现 .orditex");

    // 独立文件仍然没有写权限（不能因为锁挪到 appdata 就给 CLI 开放写命令）。
    let out = run_in(&docs, &["doc.patch", &doc_s, "--range", "L1", "--text", "X", "--json"], &state_base);
    assert_ne!(out.status.code(), Some(0), "独立文件 CLI 写命令必须仍被拒绝");
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), "正文\n");
    assert!(!docs.join(".orditex").exists());

    // GUI 在状态根持锁：doc.stat 必须看到 locked=true。
    let state_root = orditex_store::standalone::state_root_for(&doc);
    let lm = orditex_store::locks::LockManager::new(&state_root);
    let held = lm.try_lock("独立稿.md").expect("测试进程应能拿锁");
    let out = run_in(&docs, &["doc.stat", &doc_s, "--json"], &state_base);
    assert_eq!(out.status.code(), Some(0), "doc.stat 应成功: {:?}", out.stderr);
    assert_eq!(envelope(&out)["data"]["locked"], Value::Bool(true), "应看到状态根里的锁");
    assert!(!docs.join(".orditex").exists(), "CLI 只读查询不得创建文稿旁 .orditex");

    // 释放后恢复 unlocked。
    drop(held);
    let out = run_in(&docs, &["doc.stat", &doc_s, "--json"], &state_base);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(envelope(&out)["data"]["locked"], Value::Bool(false));

    let _ = std::fs::remove_dir_all(&dir);
}