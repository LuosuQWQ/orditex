//! CLI 集成测试：直接跑二进制，断言**进程退出码**与 JSON 信封。
//!
//! 临时目录一律在 `work/cli-test/` 下（P6 硬约束）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn base_dir() -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/cli-test");
    let _ = std::fs::create_dir_all(&base);
    base
}

/// 每个测试一个独立目录（先删干净，避免上一次残留）。
fn tmpdir(tag: &str) -> PathBuf {
    let dir = base_dir().join(format!("it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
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
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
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

/// 最后一行 stdout 必须是 JSON 信封。
fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

/// 建一个工程并写一篇正文。
fn project(tag: &str, body: &str) -> (PathBuf, String) {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "测试工程"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let doc = dir.join("第一章.md");
    std::fs::write(&doc, body).unwrap();
    let hash = doc_hash(&dir, "第一章.md");
    (dir, hash)
}

fn doc_hash(dir: &Path, rel: &str) -> String {
    let out = run_in(dir, &["doc.stat", rel, "--json"]);
    assert_eq!(code(&out), 0, "doc.stat 失败: {}", stderr(&out));
    envelope(&out)["data"]["hash"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------- 命令表覆盖

#[test]
fn global_help_lists_every_command() {
    let dir = tmpdir("help-all");
    let out = run_in(&dir, &["--help"]);
    assert_eq!(code(&out), 0);
    let text = stdout(&out);
    for id in orditex_core::CommandId::ALL {
        assert!(text.contains(id.spec().id), "全局帮助缺 {}", id.spec().id);
    }
    assert!(text.contains("42"), "帮助里应写明 42 条");
}

#[test]
fn every_command_has_help_with_params() {
    let dir = tmpdir("help-each");
    for id in orditex_core::CommandId::ALL {
        let out = run_in(&dir, &[id.spec().id, "--help"]);
        assert_eq!(code(&out), 0, "{} --help 退出码不对: {}", id.spec().id, stderr(&out));
        let text = stdout(&out);
        assert!(text.contains(id.spec().id), "{} --help 没写命令名", id.spec().id);
        for p in orditex_cli::spec::params(*id) {
            let flag = if orditex_cli::spec::positionals(*id).contains(&p.name.as_str()) {
                p.name.clone()
            } else {
                format!("--{}", p.name.replace('_', "-"))
            };
            assert!(
                text.contains(&flag),
                "{} --help 缺参数 {flag}\n{text}",
                id.spec().id
            );
        }
    }
}

#[test]
fn commands_json_counts_42() {
    let dir = tmpdir("commands");
    let out = run_in(&dir, &["commands", "--json"]);
    assert_eq!(code(&out), 0);
    let env = envelope(&out);
    assert_eq!(env["data"]["count"], 42);
    assert_eq!(env["data"]["commands"].as_array().unwrap().len(), 42);
}

// ---------------------------------------------------------------- L2 守卫

#[test]
fn l2_without_expect_hash_is_refused_with_3() {
    let (dir, _) = project("l2-nohash", "内容\n");
    let out = run_stdin(&dir, &["doc.write", "第一章.md", "--from", "-", "--yes", "--json"], "新内容\n");
    assert_eq!(code(&out), 3, "L2 缺 --expect-hash 必须退出码 3");
    assert_eq!(envelope(&out)["code"], 3);
    // 不写盘
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "内容\n");
}

#[test]
fn l2_wrong_hash_is_refused_with_3_and_no_write() {
    let (dir, _) = project("l2-wronghash", "内容\n");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", "0000000000000000", "--yes", "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 3);
    let env = envelope(&out);
    assert_eq!(env["data"]["expected"], "0000000000000000");
    assert!(env["data"]["actual"].as_str().unwrap().len() == 16);
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "内容\n");
}

#[test]
fn l2_right_hash_without_yes_is_refused() {
    let (dir, hash) = project("l2-noyes", "内容\n");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 1, "有 hash 但没 --yes 应拒绝");
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "内容\n");
}

#[test]
fn l2_with_hash_and_yes_writes_and_snapshots() {
    let (dir, hash) = project("l2-ok", "内容\n");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["audit"]["hash_before"], hash);
    assert!(env["audit"]["snapshot"].as_str().is_some(), "L2 必须强制快照");
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "新内容\n");
}

#[test]
fn node_delete_requires_hash_and_yes() {
    let (dir, _) = project("l2-node-delete", "内容\n");
    let out = run_in(&dir, &["node.delete", "第一章.md", "--yes", "--json"]);
    assert_eq!(code(&out), 3, "node.delete 缺 hash → 3: {}", stderr(&out));
    let out = run_in(&dir, &["node.delete", "第一章.md", "--expect-hash", "0000000000000000", "--yes", "--json"]);
    assert_eq!(code(&out), 3);
    assert!(dir.join("第一章.md").exists(), "拒绝时必须不删");
}

// ---------------------------------------------------------------- 十个退出码

#[test]
fn exit_0_and_2_not_found() {
    let dir = tmpdir("code-2");
    let out = run_in(&dir, &["doc.read", "不存在.md", "--json"]);
    assert_eq!(code(&out), 2);
    assert_eq!(envelope(&out)["error"], "not found");

    let out = run_in(&dir, &["doc.nope", "--json"]);
    assert_eq!(code(&out), 2, "未知命令 → 2");
}

#[test]
fn exit_1_general_on_bad_args() {
    let dir = tmpdir("code-1");
    let out = run_in(&dir, &["doc.stat", "--json"]);
    assert_eq!(code(&out), 1, "缺位置参数 → 1");
}

#[test]
fn exit_4_locked_when_lock_held() {
    let (dir, _) = project("code-4", "内容\n");
    let locks = dir.join(".orditex").join("locks");
    std::fs::create_dir_all(&locks).unwrap();
    // 用**自己这个活进程**的 pid 假装"另一个写者"，且锁的时间戳取当下：
    // 时间戳必须晚于进程启动时间，否则会被"pid 被复用"的规则正确判成死锁接管
    let pid = std::process::id();
    let ts = orditex_store::clock::rfc3339(orditex_store::clock::now());
    std::fs::write(
        locks.join("第一章.lock"),
        format!("{{\"doc\":\"第一章.md\",\"pid\":{pid},\"ts\":\"{ts}\"}}\n"),
    )
    .unwrap();
    let out = run_in(&dir, &["doc.patch", "第一章.md", "--range", "L1", "--text", "X", "--json"]);
    assert_eq!(code(&out), 4, "被持锁 → 4（不是 1）: {}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "locked");
}

#[test]
fn exit_5_permission_on_readonly_file() {
    let (dir, _) = project("code-5", "内容\n");
    let path = dir.join("第一章.md");
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&path, perms).unwrap();
    let out = run_in(&dir, &["doc.patch", "第一章.md", "--range", "L1", "--text", "X", "--json"]);
    // 先恢复可写，免得清理时删不掉
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&path, perms).unwrap();
    assert_eq!(code(&out), 5, "只读文件 → 5: {}", stderr(&out));
}

#[test]
fn exit_6_unsupported_extension() {
    let dir = tmpdir("code-6");
    std::fs::write(dir.join("旧稿.doc"), b"binary").unwrap();
    let out = run_in(&dir, &["doc.read", "旧稿.doc", "--json"]);
    assert_eq!(code(&out), 6);
    assert_eq!(envelope(&out)["error"], "unsupported format");
}

#[test]
fn exit_7_conflict_on_existing_node() {
    let (dir, _) = project("code-7", "内容\n");
    let out = run_in(&dir, &["node.create", "", "--title", "第一章", "--kind", "doc", "--json"]);
    assert_eq!(code(&out), 7, "{}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "conflict");
}

#[test]
fn exit_8_out_of_range_offset() {
    let (dir, _) = project("code-8", "短内容\n");
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "byte:0-byte:99999", "--json"]);
    assert_eq!(code(&out), 8, "{}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "out of range");
}

#[test]
fn exit_9_read_only_for_large_file() {
    // F-17 之后写命令要求工程根存在，这里补一个最小 manifest
    let dir = tmpdir("code-9");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(
        dir.join(".orditex").join("project.json"),
        br#"{"version":1,"title":"t","roots":[]}"#,
    )
    .unwrap();
    let big = dir.join("大文件.md");
    let f = std::fs::File::create(&big).unwrap();
    // 稀疏文件：6 MiB 逻辑长度，实际不占盘
    f.set_len(6 * 1024 * 1024).unwrap();
    drop(f);
    let out = run_in(&dir, &["doc.patch", "大文件.md", "--range", "L1", "--text", "X", "--json"]);
    assert_eq!(code(&out), 9, "大文件默认只读 → 9: {}", stderr(&out));
    assert_eq!(envelope(&out)["error"], "read only");
}

// ---------------------------------------------------------------- 写 → 审计 → 读回

#[test]
fn audit_records_write_and_can_be_read_back() {
    let (dir, hash) = project("audit", "第一行\n第二行\n");
    let out = run_in(
        &dir,
        &["doc.patch", "第一章.md", "--range", "L1", "--text", "改过的第一行", "--expect-hash", &hash, "--json"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let after = env["audit"]["hash_after"].as_str().unwrap().to_string();
    assert_ne!(env["audit"]["hash_before"], env["audit"]["hash_after"]);

    let out = run_in(&dir, &["audit", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let recs = env["data"]["records"].as_array().unwrap();
    let rec = recs
        .iter()
        .find(|r| r["cmd"] == "doc.patch")
        .expect("审计里应有 doc.patch 记录");
    assert_eq!(rec["path"], "第一章.md");
    assert_eq!(rec["hash_before"], hash);
    assert_eq!(rec["hash_after"], after.as_str());

    // 人读日志也要有
    let log = std::fs::read_to_string(dir.join(".orditex").join("agent.log")).unwrap();
    assert!(log.contains("doc.patch"), "agent.log 缺记录: {log}");
    // jsonl 落盘位置按契约：.orditex/audit/YYYY-MM-DD.jsonl
    let audit_dir = dir.join(".orditex").join("audit");
    let files: Vec<_> = std::fs::read_dir(&audit_dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    let name = files[0].file_name().to_string_lossy().to_string();
    assert!(name.ends_with(".jsonl") && name.len() == 16, "日期文件名: {name}");
}

#[test]
fn dry_run_does_not_write() {
    let (dir, _) = project("dry-run", "原文\n");
    let out = run_in(&dir, &["doc.patch", "第一章.md", "--range", "L1", "--text", "改了", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&out).contains("\"dry_run\":true"), true);
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "原文\n");
}

// ---------------------------------------------------------------- 锚点与区间

#[test]
fn anchors_line_col_byte_after_end() {
    let (dir, _) = project("anchors", "海风从窗缝里吹进来\n第二行\n");
    // after: 文本锚点
    let out = run_in(&dir, &["doc.insert", "第一章.md", "--at", "after:海风", "--text", "（插入）", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(dir.join("第一章.md")).unwrap(),
        "海风（插入）从窗缝里吹进来\n第二行\n"
    );
    // L1:1-L1:3（列 3 起是左括号，区间左闭右开 → 只含「海风」）
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "L1:1-L1:3", "--json"]);
    assert_eq!(envelope(&out)["data"]["text"], "海风");
    // end
    let out = run_in(&dir, &["doc.insert", "第一章.md", "--at", "end", "--text", "尾巴", "--json"]);
    assert_eq!(code(&out), 0);
    assert!(std::fs::read_to_string(dir.join("第一章.md")).unwrap().ends_with("尾巴"));
    // byte:
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "byte:0-byte:6", "--json"]);
    assert_eq!(envelope(&out)["data"]["text"], "海风");
    // after: 找不到 → 2
    let out = run_in(&dir, &["doc.insert", "第一章.md", "--at", "after:没有这句", "--text", "x", "--json"]);
    assert_eq!(code(&out), 2);
}

#[test]
fn doc_patch_range_keeps_rest_of_file() {
    let (dir, _) = project("patch-range", "第一行\n第二行\n第三行\n");
    let out = run_in(&dir, &["doc.patch", "第一章.md", "--range", "L2", "--text", "换掉第二行", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(dir.join("第一章.md")).unwrap(),
        "第一行\n换掉第二行\n第三行\n"
    );
}

#[test]
fn doc_read_range_with_context() {
    let (dir, _) = project("read-ctx", "一\n二\n三\n四\n五\n");
    let out = run_in(&dir, &["doc.read", "第一章.md", "--range", "L3", "--context", "1", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = envelope(&out)["data"]["text"].as_str().unwrap().to_string();
    assert!(text.contains('二') && text.contains('三') && text.contains('四'), "{text}");
    assert!(!text.contains('五'), "上下文只取 1 行: {text}");
}

// ---------------------------------------------------------------- 管道

#[test]
fn stdin_can_feed_text() {
    let (dir, _) = project("stdin", "起点\n");
    let out = run_stdin(&dir, &["doc.insert", "第一章.md", "--at", "end", "--text", "-", "--json"], "管道内容");
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "起点\n管道内容");

    // --from - 覆盖整篇
    let hash = doc_hash(&dir, "第一章.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes"],
        "整篇来自 stdin\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "整篇来自 stdin\n");
}

#[test]
fn stdout_is_plain_when_not_json() {
    let (dir, _) = project("plain-out", "只有正文\n");
    let out = run_in(&dir, &["doc.read", "第一章.md"]);
    assert_eq!(code(&out), 0);
    assert_eq!(stdout(&out), "只有正文\n", "人读模式 stdout 只放结果");
}

// ---------------------------------------------------------------- watch

#[test]
fn watch_sees_external_change() {
    let (dir, _) = project("watch", "初版\n");
    let child = Command::new(BIN)
        .args(["watch", ".", "--limit", "1", "--interval-ms", "60"])
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    // 外部修改（模拟用户在别的编辑器里改完保存）
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(dir.join("第一章.md"), "外部改过了\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), 0, "watch 应干净退出");
    let text = stdout(&out);
    let line = text.lines().next().unwrap_or("");
    let ev: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("事件不是 JSON（{e}）: {line}"));
    assert_eq!(ev["event"], "changed");
    assert_eq!(ev["path"], "第一章.md");
    assert!(ev["hash"].as_str().unwrap().len() == 16);
    assert!(ev["ts"].as_str().unwrap().contains('T'));
}

// ---------------------------------------------------------------- 工程 / 结构

#[test]
fn proj_new_open_info() {
    let dir = tmpdir("proj");
    let out = run_in(&dir, &["proj.new", ".", "--title", "我的小说"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join(".orditex").join("project.json").is_file());
    std::fs::write(dir.join("第一章.md"), "# 第一章\n").unwrap();

    let out = run_in(&dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["added"].as_array().unwrap().len(), 1, "proj.open 应补登记新写的正文");

    let out = run_in(&dir, &["proj.info", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["title"], "我的小说");
    assert_eq!(env["data"]["docs"], 1);
}

#[test]
fn node_lifecycle() {
    let dir = tmpdir("nodes");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "结构"])), 0);
    let out = run_in(&dir, &["node.create", "", "--title", "卷", "--kind", "folder", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["node.create", "卷", "--title", "第一章", "--kind", "doc", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join("卷").join("第一章.md").is_file());

    // meta set / get
    let out = run_in(&dir, &["node.meta.set", "卷/第一章.md", "--label", "开场", "--status", "draft", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["node.meta.get", "卷/第一章.md", "--json"]);
    assert_eq!(envelope(&out)["data"]["meta"]["label"], "开场");

    // favorite
    let out = run_in(&dir, &["node.favorite", "卷/第一章.md", "--on", "true", "--json"]);
    assert_eq!(envelope(&out)["data"]["favorite"], true);
    let out = run_in(&dir, &["node.favorite", "卷/第一章.md", "--json"]);
    assert_eq!(envelope(&out)["data"]["favorite"], false, "不给 --on 就是切换");

    // rename / move
    let out = run_in(&dir, &["node.rename", "卷/第一章.md", "--title", "楔子", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join("卷").join("楔子.md").is_file());
    let out = run_in(&dir, &["node.move", "卷/楔子.md", "--to", ".", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join("楔子.md").is_file());

    // delete（L2：hash + yes）
    let hash = doc_hash(&dir, "楔子.md");
    let out = run_in(&dir, &["node.delete", "楔子.md", "--expect-hash", &hash, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(!dir.join("楔子.md").exists());
    let trash = dir.join(".orditex").join("trash");
    assert!(trash.is_dir(), "删除应进回收站");
}

// ---------------------------------------------------------------- 检索 / 替换

#[test]
fn search_and_replace() {
    let dir = tmpdir("search");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "检索"])), 0);
    std::fs::write(dir.join("a.md"), "海风从窗缝里吹进来\n").unwrap();
    std::fs::write(dir.join("b.md"), "没有关键词\n").unwrap();

    let out = run_in(&dir, &["search", "窗缝", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["count"], 1);
    assert_eq!(env["data"]["hits"][0]["path"], "a.md");
    assert_eq!(env["data"]["hits"][0]["line"], 1);

    // 正则
    let out = run_in(&dir, &["search", "第\\d+章", "--regex", "--json"]);
    assert_eq!(code(&out), 0);

    // 替换：dry-run 不写
    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "海风从窗缝里吹进来\n");

    // 替换：没有 --yes 拒绝
    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--json"]);
    assert_eq!(code(&out), 1, "replace 不带 --dry-run 也没 --yes 应拒绝");

    // 替换：--yes 执行
    let out = run_in(&dir, &["replace", "海风", "--text", "潮声", "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "潮声从窗缝里吹进来\n");
}

// ---------------------------------------------------------------- 快照

#[test]
fn snapshot_create_list_diff_restore() {
    let (dir, _) = project("snapshot", "原始内容\n");
    let out = run_in(&dir, &["snapshot.create", "第一章.md", "--label", "起点", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let id = envelope(&out)["data"]["id"].as_str().unwrap().to_string();

    let out = run_in(&dir, &["snapshot.list", "第一章.md", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1);

    // 改内容
    let hash = doc_hash(&dir, "第一章.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes"],
        "改过的内容\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let out = run_in(&dir, &["snapshot.diff", "第一章.md", &id, "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["identical"], false);
    assert_eq!(env["data"]["removed"], 1);
    assert_eq!(env["data"]["added"], 1);

    // 恢复需要 hash + yes（L2）
    let hash2 = doc_hash(&dir, "第一章.md");
    let out = run_in(&dir, &["snapshot.restore", "第一章.md", &id, "--expect-hash", &hash2, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), "原始内容\n");
}

// ---------------------------------------------------------------- 格式 / 导出 / 联动

/// DS-09：`snapshot.restore` 必须抢锁。别人（GUI/另一个进程）持有该文档时 `doc.patch` 会被拒，
/// 以前 restore 照样覆盖正文、exit 0。
#[test]
fn snapshot_restore_refuses_when_another_writer_holds_the_lock() {
    let (dir, _) = project("restore-lock", "原始内容\n");
    // 上一轮跑崩时留下的锁会挡路（夹具目录按 pid 命名，可能复用）——这条用例要的是干净状态
    let _ = std::fs::remove_dir_all(dir.join(".orditex").join("locks"));
    let out = run_in(&dir, &["snapshot.create", "第一章.md", "--label", "起点", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let id = envelope(&out)["data"]["id"].as_str().unwrap().to_string();

    // 测试进程扮演「另一个还活着的写者」：拿到锁后一直不放（CLI 子进程会看到 pid 活着）
    let lm = orditex_store::LockManager::new(&dir);
    let held = lm.try_lock("第一章.md").expect("测试进程应当能拿到锁");

    let hash = doc_hash(&dir, "第一章.md");
    let out = run_in(
        &dir,
        &["snapshot.restore", "第一章.md", &id, "--expect-hash", &hash, "--yes", "--json"],
    );
    assert_eq!(
        code(&out),
        4,
        "别人持锁时 restore 必须 exit 4（locked），实际 {}：{}",
        code(&out),
        stderr(&out)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("第一章.md")).unwrap(),
        "原始内容\n",
        "被拒时正文不许改"
    );
    drop(held);
}

/// ST-20：`doc.save` 重放时**有记录被跳过**就不能删 WAL——那是用户崩溃前唯一的一份数据。
/// 以前照样 `wal.cleanup()`，只在人读那行写「跳过 N 条」，JSON 里什么都没有。
#[test]
fn doc_save_keeps_the_wal_when_some_records_were_skipped() {
    let (dir, _) = project("save-skip", "正文\n");
    let wal_path = dir.join(".orditex").join("wal").join("第一章.wal");
    std::fs::create_dir_all(wal_path.parent().unwrap()).unwrap();
    // 新版恢复要求 WAL 带所基于磁盘版本的基准元数据；本夹具手工写旧式行，仍先落 .base。
    orditex_store::Wal::new(&dir)
        .record_base_hash("第一章.md", orditex_store::fnv1a64("正文\n".as_bytes()))
        .unwrap();
    let line = |seq: u64, start: usize, end: usize, text: &str| {
        format!(
            "{{\"seq\":{seq},\"doc\":\"第一章.md\",\"start\":{start},\"end\":{end},\"text\":\"{text}\",\"ts\":\"2026-12-14T00:00:00Z\"}}"
        )
    };
    // 第 1 条合法（末尾插入），第 2 条偏移越界 → 重放时会进 skipped
    std::fs::write(&wal_path, format!("{}\n{}\n", line(1, 2, 2, "追加"), line(2, 9999, 9999, "越界"))).unwrap();

    let out = run_in(&dir, &["doc.save", "第一章.md", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["wal_kept"], true, "{}", stderr(&out));
    assert!(wal_path.exists(), "有记录被跳过时不能删 WAL（ST-20）");
    assert!(
        env["data"]["skipped"].as_array().map(|a| a.len()).unwrap_or(0) >= 1,
        "JSON 里要报出被跳过的 seq：{env}"
    );
}

#[test]
fn fmt_commands_write_markdown() {
    let (dir, _) = project("fmt", "标题\n正文\n");
    let out = run_in(&dir, &["fmt.heading", "第一章.md", "--range", "L1", "--level", "2", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["fmt.bold", "第一章.md", "--range", "L1", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["fmt.list_bullet", "第一章.md", "--range", "L2", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = std::fs::read_to_string(dir.join("第一章.md")).unwrap();
    assert!(text.contains("## **标题**"), "行内标记只包正文、保留标题标记: {text}");
    assert!(text.contains("- 正文"), "{text}");
}

#[test]
fn fmt_table_and_link_and_clear() {
    let (dir, _) = project("fmt2", "句子\n");
    let out = run_in(&dir, &["fmt.table", "第一章.md", "--at", "end", "--rows", "2", "--cols", "2", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(std::fs::read_to_string(dir.join("第一章.md")).unwrap().contains("| 列1 | 列2 |"));

    let out = run_in(&dir, &["fmt.link", "第一章.md", "--range", "L1", "--url", "https://example.com", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(std::fs::read_to_string(dir.join("第一章.md"))
        .unwrap()
        .contains("[句子](https://example.com)"));

    let out = run_in(&dir, &["fmt.clear", "第一章.md", "--range", "L1", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(std::fs::read_to_string(dir.join("第一章.md")).unwrap().starts_with("句子"));
}

#[test]
fn export_html_and_md() {
    let (dir, _) = project("export", "# 第一章\n\n正文一段。\n");
    let out = run_in(&dir, &["export", "第一章.md", "--to", "html", "--out", "out.html", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let html = std::fs::read_to_string(dir.join("out.html")).unwrap();
    assert!(html.contains("<h1") || html.contains("第一章"), "{html}");
    let out = run_in(&dir, &["export", "第一章.md", "--to", "plain", "--out", "out.txt", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join("out.txt").is_file());
    // 不支持的格式 → 6
    let out = run_in(&dir, &["export", "第一章.md", "--to", "epub", "--out", "x.epub", "--json"]);
    assert_eq!(code(&out), 6);
}

#[test]
fn gui_status_without_gui_is_not_found() {
    let dir = tmpdir("gui");
    // 状态文件位置由 LOCALAPPDATA 推出：指到空目录就等于"本机没有窗口在跑"。
    // 不隔离的话，开发机上真正开着的 GUI 会让这条测试变成看运气。
    // ORDITEX_GUI_EXE 指到不存在的路径，免得 `cargo build` 留在 target/debug 的 orditex.exe 被真的拉起来。
    let run = |args: &[&str]| {
        Command::new(BIN)
            .args(args)
            .current_dir(&dir)
            .env("LOCALAPPDATA", &dir)
            .env("ORDITEX_GUI_EXE", dir.join("no-such-orditex.exe"))
            .output()
            .expect("跑不动 orditex-cli")
    };
    let out = run(&["gui.status", "--json"]);
    assert_eq!(code(&out), 2, "没有运行中的 GUI → 2: {}", stderr(&out));
    std::fs::write(dir.join("第一章.md"), "内容\n").unwrap();
    let out = run(&["gui.open", "第一章.md", "--json"]);
    assert_eq!(code(&out), 2, "找不到 orditex.exe → 2: {}", stderr(&out));
}

#[test]
fn doc_save_and_close() {
    let (dir, _) = project("save-close", "内容\n");
    let out = run_in(&dir, &["doc.save", "第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["saved"], false);
    let out = run_in(&dir, &["doc.close", "第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["closed"], true);
}

#[test]
fn doc_save_as_writes_copy() {
    let (dir, _) = project("save-as", "原文\n");
    let out = run_in(&dir, &["doc.save_as", "第一章.md", "--to", "副本.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("副本.md")).unwrap(), "原文\n");
}

#[test]
fn encoding_and_newline_are_preserved() {
    let (dir, _) = project("encoding", "第一行\r\n第二行\r\n");
    let hash = doc_hash(&dir, "第一章.md");
    let out = run_in(
        &dir,
        &["doc.patch", "第一章.md", "--range", "L1", "--text", "改", "--expect-hash", &hash, "--json"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let bytes = std::fs::read(dir.join("第一章.md")).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\r\n"), "CRLF 必须保持: {text:?}");
    assert_eq!(envelope(&run_in(&dir, &["doc.stat", "第一章.md", "--json"]))["data"]["newline"], "CRLF");
}
// ---------------------------------------------------------------- 其余命令的落地覆盖

#[test]
fn every_fmt_variant_and_doc_delete_run() {
    let (dir, _) = project("fmt-all", "一\n二\n三\n四\n");
    let cases: Vec<Vec<&str>> = vec![
        vec!["fmt.bold", "第一章.md", "--range", "L1"],
        vec!["fmt.italic", "第一章.md", "--range", "L1"],
        vec!["fmt.strike", "第一章.md", "--range", "L1"],
        vec!["fmt.inline_code", "第一章.md", "--range", "L1"],
        vec!["fmt.heading", "第一章.md", "--range", "L1", "--level", "3"],
        vec!["fmt.list_bullet", "第一章.md", "--range", "L1"],
        vec!["fmt.list_ordered", "第一章.md", "--range", "L1"],
        vec!["fmt.quote", "第一章.md", "--range", "L1"],
        vec!["fmt.code_block", "第一章.md", "--range", "L2", "--lang", "rs"],
        vec!["fmt.link", "第一章.md", "--range", "L1", "--url", "https://example.com"],
        vec!["fmt.table", "第一章.md", "--at", "end", "--rows", "2", "--cols", "2"],
    ];
    for case in cases {
        let mut args = case.clone();
        args.push("--json");
        let out = run_in(&dir, &args);
        assert_eq!(code(&out), 0, "{:?} 失败: {}", case, stderr(&out));
    }
    // 清格式
    let out = run_in(&dir, &["fmt.clear", "第一章.md", "--range", "L1", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    // 删片段（另外建一篇，避免上面 fmt 改动挪了行号）
    std::fs::write(dir.join("待删.md"), "一\n二\n三\n").unwrap();
    let out = run_in(&dir, &["doc.delete", "待删.md", "--range", "L3", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = std::fs::read_to_string(dir.join("待删.md")).unwrap();
    assert!(!text.contains('三'), "L3 应被删掉: {text}");
}

#[test]
fn node_reorder_and_proj_info_dir() {
    let dir = tmpdir("reorder");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "顺序"])), 0);
    std::fs::write(dir.join("a.md"), "a\n").unwrap();
    std::fs::write(dir.join("b.md"), "b\n").unwrap();
    assert_eq!(code(&run_in(&dir, &["proj.open", "."])), 0);

    let out = run_in(&dir, &["node.reorder", "b.md", "--index", "0", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    // 诚实标注：顺序持久化要等 store 提供 order 字段
    assert_eq!(envelope(&out)["data"]["persisted"], false);

    let out = run_in(&dir, &["proj.info", "--dir", ".", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["docs"], 2);
}

#[test]
fn doc_write_can_create_a_new_file_with_absent_hash() {
    let dir = tmpdir("write-new");
    assert_eq!(code(&run_in(&dir, &["proj.new", ".", "--title", "新建"])), 0);
    // 不给 hash 声明 → 拒绝（3）
    let out = run_stdin(&dir, &["doc.write", "新章.md", "--from", "-", "--yes", "--json"], "内容\n");
    assert_eq!(code(&out), 3);
    // 声明 absent → 允许新建
    let out = run_stdin(
        &dir,
        &["doc.write", "新章.md", "--from", "-", "--expect-hash", "absent", "--yes", "--json"],
        "内容\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("新章.md")).unwrap(), "内容\n");
}

/// DS-11：写前快照失败时**不许照样写**。
///
/// L1 命令对调用方的承诺是「可回滚」（快照 id 会出现在结果里）。
/// 以前快照失败只打一条警告就继续写：结果 `snapshot:null`、exit 0，用户以为能回滚，其实没有。
#[test]
fn ds11_snapshot_failure_aborts_the_write() {
    let (dir, _) = project("ds11-snapshot", "原始内容\n");
    // 把统一版本库目录的位置占成一个**文件**：`SnapshotStore::create` 必然失败
    let history = dir.join(".orditex").join("history");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(&history, b"not a dir").unwrap();

    let hash = doc_hash(&dir, "第一章.md");
    let out = run_in(
        &dir,
        &[
            "doc.patch",
            "第一章.md",
            "--range",
            "L1:1-L1:2",
            "--text",
            "改",
            "--expect-hash",
            &hash,
            "--yes",
            "--json",
        ],
    );
    assert_ne!(
        code(&out),
        0,
        "快照失败必须拒绝写入，实际 exit={}：{}",
        code(&out),
        stderr(&out)
    );
    let env = envelope(&out);
    let msg = env["message"].as_str().unwrap_or("").to_string();
    assert!(msg.contains("快照"), "错误里要说清是快照没拍成：{env}");
    assert_eq!(
        std::fs::read_to_string(dir.join("第一章.md")).unwrap(),
        "原始内容\n",
        "被拒时正文不许改"
    );
}

/// LB-05：文件被别的程序**独占**时，命令要报 4 `locked`（而不是 1 `general`）。
///
/// 契约里 4 是「等一会儿重试」的信号，机器人靠它做退避；以前 Windows 的
/// ERROR_SHARING_VIOLATION 没映射，全被归成 general。
#[test]
fn lb05_exclusive_handle_from_another_program_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, _) = project("lb05-exclusive", "原始内容\n");
    let doc = dir.join("第一章.md");

    // share_mode(0)：别人一个字节都打不开
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&doc)
        .unwrap();

    let out = run_in(&dir, &["doc.read", "第一章.md", "--json"]);
    assert_eq!(code(&out), 4, "别人独占文件时应当是 4 locked：{}", stderr(&out));
    drop(held);

    // 松开之后恢复正常
    let out = run_in(&dir, &["doc.read", "第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "松开独占之后应当能读：{}", stderr(&out));
}

/// LB-06：`doc.write` 回报的 `data.bytes` 必须是**盘上真实字节数**。
///
/// 写回会按文档的换行风格转换（CRLF 文档里 LF 每行多 1 字节）；以前报的是转换前的长度，
/// 调用方拿它做校验会误判（实测 24000 vs 26000）。
#[test]
fn lb06_write_reports_bytes_on_disk() {
    let (dir, _) = project("lb06-bytes", "旧\r\n");
    let hash = doc_hash(&dir, "第一章.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
        "a\nb\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let reported = env["data"]["bytes"].as_u64().unwrap_or(0);
    let on_disk = std::fs::metadata(dir.join("第一章.md")).unwrap().len();
    assert_eq!(on_disk, 6, "CRLF 文档里 a\nb\n 应当落成 6 字节");
    assert_eq!(reported, on_disk, "回报的 bytes 要和盘上一致（LB-06）");
}

/// LB-04 用：给目录加/摘「拒读」ACL。Drop 一定会摘，测试中途失败也不会把目录锁死。
struct AclGuard {
    dir: PathBuf,
    user: String,
}

impl AclGuard {
    fn deny_read(dir: &Path) -> Self {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let out = Command::new("icacls")
            .arg(dir)
            .arg("/deny")
            .arg(format!("{user}:(RX)"))
            .output()
            .expect("跑不了 icacls");
        assert!(out.status.success(), "icacls deny 失败：{out:?}");
        Self { dir: dir.to_path_buf(), user }
    }
}

impl Drop for AclGuard {
    fn drop(&mut self) {
        let _ = Command::new("icacls")
            .arg(&self.dir)
            .arg("/remove:d")
            .arg(&self.user)
            .output();
    }
}

/// LB-04：工程根目录读不了时，要报 **5 permission_denied**，而不是 1 +「扫描失败」。
///
/// 「扫描失败」把因果说反了：是打不开目录，不是扫描算法坏了。
#[test]
fn lb04_unreadable_project_dir_is_permission_denied() {
    let (dir, _) = project("lb04-perm", "内容\n");
    // 先算 hash（加 ACL 之后连文件都读不了）
    let hash = doc_hash(&dir, "第一章.md");
    let parent = dir.parent().unwrap().to_path_buf();
    let rel = format!("{}/第一章.md", dir.file_name().unwrap().to_string_lossy());

    let guard = AclGuard::deny_read(&dir);
    let out = run_in(
        &parent,
        &["doc.patch", &rel, "--range", "L1:1-L1:2", "--text", "改", "--expect-hash", &hash, "--yes", "--json"],
    );
    drop(guard);

    assert_eq!(
        code(&out),
        5,
        "目录读不了应当是 5 permission_denied，实际 {}：{}",
        code(&out),
        stderr(&out)
    );
    let env = envelope(&out);
    let msg = env["message"].as_str().unwrap_or("").to_string();
    assert!(msg.contains("打不开"), "文案要说「打不开目录」，而不是「扫描失败」：{msg}");
}

/// DS-14：锁冲突的文案要点明**哪篇文档**、以及**怎么办**（以前只给锁文件路径）。
#[test]
fn ds14_locked_message_names_the_document() {
    let (dir, _) = project("ds14-locked", "原始内容\n");
    // 让「另一个写者」持有锁（测试进程扮演）
    let lm = orditex_store::LockManager::new(&dir);
    let held = lm.try_lock("第一章.md").expect("测试进程先拿锁");

    let hash = doc_hash(&dir, "第一章.md");
    let out = run_in(
        &dir,
        &["doc.patch", "第一章.md", "--range", "L1:1-L1:2", "--text", "改", "--expect-hash", &hash, "--yes", "--json"],
    );
    assert_eq!(code(&out), 4, "被持锁时应当 4 locked：{}", stderr(&out));
    let env = envelope(&out);
    let msg = env["message"].as_str().unwrap_or("").to_string();
    assert!(msg.contains("第一章.md"), "文案要点明是哪篇文档：{msg}");
    assert!(msg.contains("doc.close"), "文案要说清怎么办：{msg}");
    drop(held);
}

/// DS-14：本该是目录的位置被同名文件占着时，要说「不是目录」，不要只抛 os error 183。
#[test]
fn ds14_dir_occupied_by_file_says_so() {
    let (dir, _) = project("ds14-dir", "原始内容\n");
    // 统一版本库目录被同名文件占住：`snapshot.create` 要建目录 → 必然踩到
    let blocked = dir.join(".orditex").join("history");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(&blocked, b"i am a file").unwrap();

    let out = run_in(&dir, &["snapshot.create", "第一章.md", "--json"]);
    assert_ne!(code(&out), 0, "目录建不出来就不该报成功：{}", stderr(&out));
    let env = envelope(&out);
    let msg = env["message"].as_str().unwrap_or("").to_string();
    assert!(
        msg.contains("不是目录"),
        "被同名文件占着时要直说「不是目录」（实际 exit={}）：{msg}",
        code(&out)
    );
}

/// DS-06：给**符号链接**保存时，必须写到它指向的真实文件，链接本身不能被换成普通文件。
///
/// `write_atomic` 是 temp+rename：rename 会把链接整个替换掉（链接语义、EFS/ACL/ADS 全部丢）。
/// 需要符号链接权限（开发者模式或管理员）；建不出来就跳过并说明原因。
#[test]
fn ds06_writing_through_a_symlink_keeps_the_link() {
    use std::os::windows::fs::symlink_file;
    let (dir, _) = project("ds06-link", "原始内容\n");
    let target = dir.join("第一章.md");
    let alias = dir.join("alias.md");
    if symlink_file(&target, &alias).is_err() {
        eprintln!("跳过：这台机器没有符号链接权限（需要开发者模式/管理员）");
        return;
    }
    assert!(
        std::fs::symlink_metadata(&alias).unwrap().file_type().is_symlink(),
        "前置条件：alias.md 应当是符号链接"
    );

    let hash = doc_hash(&dir, "alias.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "alias.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    assert!(
        std::fs::symlink_metadata(&alias).unwrap().file_type().is_symlink(),
        "保存之后 alias.md 必须**还是**符号链接（DS-06）"
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "新内容\n",
        "内容要落到真实文件 target 上"
    );
    assert_eq!(
        std::fs::read_to_string(&alias).unwrap(),
        "新内容\n",
        "通过链接读到的也应当是新内容"
    );
}

/// DS-08 的可测那一半：**备用数据流（ADS）/ 文件属性**不能因为保存一次就丢。
///
/// EFS 在 Windows 家庭版不可用（`cipher /e` → “The request is not supported”），
/// 但 EFS 丢失的机理和 ADS/ACL 完全一样：temp+rename 换掉目录项，新文件只带临时文件自己的元数据。
/// 这里用 ADS 验证同一段代码路径（`ReplaceFileW` 保留被替换文件的元数据）。
#[test]
fn ds08_saving_keeps_alternate_data_streams() {
    let (dir, _) = project("ds08-ads", "原始内容\n");
    let doc = dir.join("第一章.md");
    // 写一个 ADS：`<file>:orditex-marker`
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(doc.to_string_lossy().to_string() + ":orditex-marker")
        .expect("写 ADS 失败");
    use std::io::Write;
    f.write_all(b"marker").unwrap();
    drop(f);
    assert_eq!(ads_content(&doc), "marker", "前置条件：ADS 应当写进去了");

    let hash = doc_hash(&dir, "第一章.md");
    let out = run_stdin(
        &dir,
        &["doc.write", "第一章.md", "--from", "-", "--expect-hash", &hash, "--yes", "--json"],
        "新内容\n",
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(
        ads_content(&doc),
        "marker",
        "保存之后备用数据流必须还在（DS-08 的机理）"
    );
}

/// 读某个文件的 `:orditex-marker` 备用数据流（没有就返回空串）。
fn ads_content(path: &Path) -> String {
    std::fs::read(path.to_string_lossy().to_string() + ":orditex-marker")
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .unwrap_or_default()
}
