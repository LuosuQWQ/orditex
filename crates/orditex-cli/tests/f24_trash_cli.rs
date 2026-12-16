//! F-24 CLI 集成测试：直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封与磁盘副作用。
//! 覆盖：node.delete → trash.list → trash.restore（含冲突 / --as-new-name）→ trash.delete / trash.empty
//! 的确认守卫，以及 archive.list / archive.restore。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f24-cli-test");
    let _ = std::fs::create_dir_all(&base);
    let dir = base.join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(BIN).args(args).current_dir(dir).output().expect("跑不动 orditex-cli")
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

/// 最后一行以 `{` 开头的 stdout 必须是 JSON 信封。
fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

fn write_file(dir: &Path, rel: &str, body: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, body.as_bytes()).unwrap();
}

fn new_project(tag: &str) -> PathBuf {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "F24 CLI 测试"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn doc_hash(dir: &Path, rel: &str) -> String {
    let out = run_in(dir, &["doc.stat", rel, "--json"]);
    assert_eq!(code(&out), 0, "doc.stat 失败: {}", stderr(&out));
    envelope(&out)["data"]["hash"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------- 主线

#[test]
fn trash_delete_list_restore_purge_empty_lifecycle() {
    let dir = new_project("lifecycle");
    let first = "海风很咸。\r\n";
    write_file(&dir, "第一卷/第一章.md", first);
    write_file(&dir, "第一卷/第二章.md", "潮水退了。\r\n");
    sync(&dir);

    // 1) node.delete：走回收站，退出码 0，信封里带条目 id / 原路径 / 元数据
    let hash = doc_hash(&dir, "第一卷/第一章.md");
    let out = run_in(
        &dir,
        &["node.delete", "第一卷/第一章.md", "--expect-hash", &hash, "--yes", "--json", "--reason", "初稿"],
    );
    assert_eq!(code(&out), 0, "node.delete 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let data = &env["data"];
    assert_eq!(data["path"], "第一卷/第一章.md");
    assert_eq!(data["deleted"], true);
    let id1 = data["trash_id"].as_str().expect("应返回 trash_id").to_string();
    let payload1 = PathBuf::from(data["trash"].as_str().expect("应返回 trash 路径"));
    assert_eq!(data["original_path"], "第一卷/第一章.md");
    assert_eq!(data["bytes"], first.len() as u64);
    assert!(!data["deleted_at"].as_str().unwrap().is_empty());
    assert!(!dir.join("第一卷").join("第一章.md").exists(), "原路径不应再存在");
    assert!(payload1.is_file(), "回收站 payload 应有原件: {}", payload1.display());
    assert_eq!(std::fs::read(&payload1).unwrap(), first.as_bytes());
    assert!(payload1.starts_with(dir.join(".orditex").join("trash")));

    // 2) trash.list --json
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(code(&out), 0, "trash.list 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["count"], 1);
    let e = &env["data"]["entries"][0];
    assert_eq!(e["id"], id1.as_str());
    assert_eq!(e["original_path"], "第一卷/第一章.md");
    assert_eq!(e["title"], "第一章");
    assert_eq!(e["bytes"], first.len() as u64);
    assert_eq!(e["deleted_at"], data["deleted_at"]);
    assert_eq!(e["reason"], "初稿");
    assert_eq!(e["kind"], "doc");
    assert_eq!(e["state"], "ready");
    assert!(e["problem"].is_null());
    // 人读输出
    let out = run_in(&dir, &["trash.list"]);
    assert_eq!(code(&out), 0);
    let human = stdout(&out);
    assert!(human.contains(&id1) && human.contains("第一卷/第一章.md"), "人读列表应有 id 和原路径: {human}");

    // 3) trash.restore --json：逐字节一致、回原路径、重新进 manifest
    let out = run_in(&dir, &["trash.restore", &id1, "--json"]);
    assert_eq!(code(&out), 0, "trash.restore 失败: {}", stderr(&out));
    let env = envelope(&out);
    let data = &env["data"];
    assert_eq!(data["id"], id1.as_str());
    assert_eq!(data["path"], "第一卷/第一章.md");
    assert_eq!(data["original_path"], "第一卷/第一章.md");
    assert_eq!(data["renamed"], false);
    assert_eq!(data["applied"], true);
    assert_eq!(data["registered"], true);
    assert_eq!(data["bytes"], first.len() as u64);
    assert_eq!(std::fs::read(dir.join("第一卷").join("第一章.md")).unwrap(), first.as_bytes(), "恢复后逐字节一致");
    assert_eq!(doc_hash(&dir, "第一卷/第一章.md"), hash, "恢复后 doc.stat 内容 hash 不变");
    assert!(!payload1.exists(), "恢复后回收站里的副本应已搬走");
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 0, "恢复后回收站为空");
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "恢复后应重新登记进 manifest: {}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["path"], "第一卷/第一章.md");

    // 4) 再删一次，原路径被新文件占用：默认冲突（退出码 7）不覆盖；--as-new-name 换名恢复
    let out = run_in(&dir, &["node.delete", "第一卷/第一章.md", "--expect-hash", &hash, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let id2 = envelope(&out)["data"]["trash_id"].as_str().unwrap().to_string();
    write_file(&dir, "第一卷/第一章.md", "新写的同名稿");
    let out = run_in(&dir, &["trash.restore", &id2, "--json"]);
    assert_eq!(code(&out), 7, "目标冲突应退出码 7: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 7);
    assert_eq!(env["slug"], "conflict");
    assert_eq!(std::fs::read_to_string(dir.join("第一卷").join("第一章.md")).unwrap(), "新写的同名稿", "冲突不得覆盖新文件");
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1, "冲突后条目仍在回收站");
    let out = run_in(&dir, &["trash.restore", &id2, "--as-new-name", "--json"]);
    assert_eq!(code(&out), 0, "换名恢复失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["renamed"], true);
    assert_eq!(env["data"]["path"], "第一卷/第一章-2.md");
    assert_eq!(env["data"]["original_path"], "第一卷/第一章.md");
    assert_eq!(std::fs::read(dir.join("第一卷").join("第一章-2.md")).unwrap(), first.as_bytes());
    assert_eq!(std::fs::read_to_string(dir.join("第一卷").join("第一章.md")).unwrap(), "新写的同名稿");
    assert_eq!(doc_hash(&dir, "第一卷/第一章-2.md"), hash);
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 0);

    // 5) trash.delete：不带确认 → 退出码 1，文件还在；带 --yes → 永久删除
    let hash2 = doc_hash(&dir, "第一卷/第一章-2.md");
    let out = run_in(&dir, &["node.delete", "第一卷/第一章-2.md", "--expect-hash", &hash2, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let id3 = env["data"]["trash_id"].as_str().unwrap().to_string();
    let payload3 = PathBuf::from(env["data"]["trash"].as_str().unwrap());
    assert!(payload3.is_file());
    let out = run_in(&dir, &["trash.delete", &id3, "--json"]);
    assert_eq!(code(&out), 1, "缺确认必须非零退出: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 1);
    assert!(env["message"].as_str().unwrap().contains("--yes"), "错误应提示 --yes: {}", env["message"]);
    assert!(payload3.is_file(), "未确认的永久删除不能动文件");
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1);
    let out = run_in(&dir, &["trash.delete", &id3, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "trash.delete --yes 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["deleted"], true);
    assert_eq!(env["data"]["permanent"], true);
    assert_eq!(env["data"]["id"], id3.as_str());
    assert!(!payload3.exists(), "永久删除后副本应消失");
    assert!(!dir.join(".orditex").join("trash").join(&id3).exists());
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 0);
    // 已删的 id 再删 → NotFound(2)
    let out = run_in(&dir, &["trash.delete", &id3, "--yes", "--json"]);
    assert_eq!(code(&out), 2, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["slug"], "not_found");

    // 6) trash.empty：不带确认 → 退出码 1，文件还在；带 --force → 清空
    write_file(&dir, "第二篇.md", "第二篇正文");
    sync(&dir);
    let hash3 = doc_hash(&dir, "第二篇.md");
    let out = run_in(&dir, &["node.delete", "第二篇.md", "--expect-hash", &hash3, "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let id4 = env["data"]["trash_id"].as_str().unwrap().to_string();
    let payload4 = PathBuf::from(env["data"]["trash"].as_str().unwrap());
    assert!(payload4.is_file());
    let out = run_in(&dir, &["trash.empty", "--json"]);
    assert_eq!(code(&out), 1, "trash.empty 缺确认必须非零退出: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 1);
    assert!(env["message"].as_str().unwrap().contains("--yes"), "{}", env["message"]);
    assert!(payload4.is_file(), "未确认的清空不能动文件");
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1);
    let out = run_in(&dir, &["trash.empty", "--force", "--json"]);
    assert_eq!(code(&out), 0, "trash.empty --force 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["emptied"], true);
    assert_eq!(env["data"]["removed"], 1);
    assert_eq!(env["data"]["bytes"], "第二篇正文".len() as u64);
    assert!(!payload4.exists());
    assert!(!dir.join(".orditex").join("trash").join(&id4).exists());
    assert!(dir.join(".orditex").join("trash").is_dir(), "清空后保留空的回收站目录");
    assert!(!dir.join("第二篇.md").exists());
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 0);

    // 7) 空回收站的人读输出
    let out = run_in(&dir, &["trash.list"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("空"), "空回收站人读提示: {}", stdout(&out));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 归档 CLI

#[test]
fn archive_list_and_restore_cli() {
    let dir = new_project("archive");
    let body = "待归档正文\r\n";
    write_file(&dir, "卷二/稿子.md", body);
    write_file(&dir, "卷二/第二篇.md", "第二篇\r\n");
    sync(&dir);

    // CLI 命令表里没有归档动作：这里用 store 的 Project::archive 制造归档态（GUI 的归档按钮走同一个 API）
    let mut p = orditex_store::Project::open(&dir).unwrap();
    let archived = p.archive("卷二/稿子.md").unwrap();
    assert_eq!(archived, ".orditex/archive/卷二/稿子.md");
    p.save().unwrap();
    let archived_abs = dir.join(".orditex").join("archive").join("卷二").join("稿子.md");
    assert!(archived_abs.is_file());

    // archive.list --json
    let out = run_in(&dir, &["archive.list", "--json"]);
    assert_eq!(code(&out), 0, "archive.list 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["count"], 1);
    let e = &env["data"]["entries"][0];
    assert_eq!(e["archived_path"], archived.as_str());
    assert_eq!(e["original_path"], "卷二/稿子.md");
    assert_eq!(e["title"], "稿子");
    assert_eq!(e["bytes"], body.len() as u64);
    let out = run_in(&dir, &["archive.list"]);
    assert_eq!(code(&out), 0);
    let human = stdout(&out);
    assert!(human.contains(&archived) && human.contains("卷二/稿子.md"), "人读归档列表: {human}");

    // 冲突：原路径又被占用 → 退出码 7，不覆盖
    write_file(&dir, "卷二/稿子.md", "新写的同名文件");
    let out = run_in(&dir, &["archive.restore", &archived, "--json"]);
    assert_eq!(code(&out), 7, "归档还原因冲突退出 7: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 7);
    assert_eq!(env["slug"], "conflict");
    assert_eq!(std::fs::read_to_string(dir.join("卷二").join("稿子.md")).unwrap(), "新写的同名文件", "归档还原不得覆盖已有文件");
    assert_eq!(std::fs::read(&archived_abs).unwrap(), body.as_bytes(), "冲突后归档件仍在");
    let out = run_in(&dir, &["archive.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1);

    // 移走占位文件后还原成功
    std::fs::remove_file(dir.join("卷二").join("稿子.md")).unwrap();
    let out = run_in(&dir, &["archive.restore", &archived, "--json"]);
    assert_eq!(code(&out), 0, "archive.restore 失败: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["from"], archived.as_str());
    assert_eq!(env["data"]["path"], "卷二/稿子.md");
    assert_eq!(env["data"]["title"], "稿子");
    assert_eq!(env["data"]["restored"], true);
    assert!(!archived_abs.exists(), "归档区里的文件应已移走");
    assert_eq!(std::fs::read(dir.join("卷二").join("稿子.md")).unwrap(), body.as_bytes(), "还原后逐字节一致");
    let out = run_in(&dir, &["archive.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 0);
    let p = orditex_store::Project::open(&dir).unwrap();
    assert!(p.archived_docs().is_empty());
    let node = p.node("卷二/稿子.md").expect("还原后节点应回到正文区");
    assert!(!node.meta.archived, "archived 标记应清除");
    assert!(p.docs().contains(&"卷二/稿子.md".to_string()));
    assert!(p.report().is_clean(), "{:?}", p.report());

    // 归档文件不在磁盘上 → 退出码 2，明确报错，manifest 保留归档节点
    let mut p = orditex_store::Project::open(&dir).unwrap();
    let archived2 = p.archive("卷二/第二篇.md").unwrap();
    p.save().unwrap();
    let gone = dir.join(".orditex").join("archive").join("卷二").join("第二篇.md");
    std::fs::remove_file(&gone).unwrap();
    let out = run_in(&dir, &["archive.restore", &archived2, "--json"]);
    assert_eq!(code(&out), 2, "归档文件缺失应退出码 2: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 2);
    assert_eq!(env["slug"], "not_found");
    assert!(env["message"].as_str().unwrap().contains("归档文件不在了"), "{}", env["message"]);
    assert!(!dir.join("卷二").join("第二篇.md").exists());
    let out = run_in(&dir, &["archive.list", "--json"]);
    assert_eq!(envelope(&out)["data"]["count"], 1, "失败的还原不改 manifest，归档条目仍在");
    // 非归档路径 → 退出码 1；不存在的归档路径 → 退出码 2
    let out = run_in(&dir, &["archive.restore", "卷二/第二篇.md", "--json"]);
    assert_eq!(code(&out), 1, "{} / {}", stdout(&out), stderr(&out));
    let out = run_in(&dir, &["archive.restore", ".orditex/archive/卷二/没有这篇.md", "--json"]);
    assert_eq!(code(&out), 2, "{} / {}", stdout(&out), stderr(&out));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 帮助 / 路由 / 错误码

#[test]
fn extra_commands_have_help_and_clear_errors() {
    let dir = tmpdir("help");
    let out = run_in(&dir, &["--help"]);
    assert_eq!(code(&out), 0);
    let text = stdout(&out);
    assert!(text.contains("42"), "原有 42 条命令表说明应保留");
    for c in [
        "trash.list",
        "trash.restore",
        "trash.delete",
        "trash.empty",
        "archive.list",
        "archive.restore",
    ] {
        assert!(text.contains(c), "全局帮助缺表外命令 {c}");
        let out = run_in(&dir, &[c, "--help"]);
        assert_eq!(code(&out), 0, "{c} --help 退出码不对: {}", stderr(&out));
        let h = stdout(&out);
        assert!(h.contains(c), "{c} 帮助没写命令名: {h}");
        assert!(h.contains("用法："), "{c} 帮助没写用法");
    }
    // `help <命令>` 与下划线写法
    let out = run_in(&dir, &["help", "trash.restore"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("--as-new-name"));
    let out = run_in(&dir, &["trash_list", "--help"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("trash.list"));
    let out = run_in(&dir, &["archive_restore", "--help"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("archive.restore"));

    // 不在工程里：表外命令给出明确 not_found(2)
    let out = run_in(&dir, &["trash.list", "--json"]);
    assert_eq!(code(&out), 2, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["slug"], "not_found");
    let out = run_in(&dir, &["trash.empty", "--yes", "--json"]);
    assert_eq!(code(&out), 2);

    // --dir 指向工程：可以在任意当前目录操作
    let proj = new_project("dir-flag");
    write_file(&proj, "甲.md", "甲正文");
    sync(&proj);
    let hash = doc_hash(&proj, "甲.md");
    let out = run_in(&proj, &["node.delete", "甲.md", "--expect-hash", &hash, "--yes", "--json"]);
    let id = envelope(&out)["data"]["trash_id"].as_str().unwrap().to_string();
    let proj_s = proj.to_string_lossy().to_string();
    let out = run_in(&dir, &["trash.list", "--dir", &proj_s, "--json"]);
    assert_eq!(code(&out), 0, "带 --dir 的 trash.list 失败: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["count"], 1);
    assert_eq!(env["data"]["entries"][0]["id"], id.as_str());
    assert_eq!(env["data"]["entries"][0]["original_path"], "甲.md");
    let out = run_in(&dir, &["trash.restore", &id, "--dir", &proj_s, "--json"]);
    assert_eq!(code(&out), 0, "带 --dir 的 trash.restore 失败: {} / {}", stdout(&out), stderr(&out));
    assert_eq!(std::fs::read_to_string(proj.join("甲.md")).unwrap(), "甲正文");

    // 不存在的回收站条目 / 非法 id
    let out = run_in(&proj, &["trash.restore", "20990101-000000", "--json"]);
    assert_eq!(code(&out), 2, "{} / {}", stdout(&out), stderr(&out));
    let out = run_in(&proj, &["trash.delete", "../a.md", "--yes", "--json"]);
    assert_eq!(code(&out), 8, "非法 id 应 OutOfRange(8): {} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["slug"], "out_of_range");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}
