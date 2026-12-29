use std::io::Write;
use std::process::{Command, Stdio};
use orditex_store::Project;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn run_stdin(dir: &std::path::Path, args: &[&str], stdin: &str) -> std::process::Output {
    let mut child = Command::new(BIN).args(args).current_dir(dir)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().expect("spawn cli");
    child.stdin.as_mut().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}
fn json(out: &std::process::Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| l.trim_start().starts_with('{')).expect("json line");
    serde_json::from_str(line).expect("valid json")
}

#[test]
fn s02_cli_write_updates_manifest_word_count_after_saving_body() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("s02-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.md");
    std::fs::write(&a, "甲".repeat(9)).unwrap();
    let p = Project::create(&dir, "t").unwrap();
    assert_eq!(p.node("a.md").unwrap().meta.words, 9);
    drop(p);
    let stat = Command::new(BIN).args(["doc.stat", "a.md", "--json"]).current_dir(&dir).output().unwrap();
    assert!(stat.status.success(), "doc.stat failed: {}", String::from_utf8_lossy(&stat.stderr));
    let hash = json(&stat)["data"]["hash"].as_str().unwrap().to_string();
    let out = run_stdin(&dir, &["doc.write", "a.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"], &"甲".repeat(164));
    assert!(out.status.success(), "doc.write failed: {} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "甲".repeat(164));
    let reopened = Project::open(&dir).unwrap();
    assert_eq!(reopened.node("a.md").unwrap().meta.words, 164, "CLI 保存正文后应同步 manifest 字数，不能留旧值 9");
    let _ = std::fs::remove_dir_all(&dir);
}
