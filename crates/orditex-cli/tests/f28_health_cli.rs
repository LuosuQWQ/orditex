//! F-28 CLI 集成测试：`health.check` / `health.fix` / `backup.zip` / `project.import`。
//! 直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封、人读输出与磁盘副作用。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f28-cli-test");
    let _ = fs::create_dir_all(&base);
    let dir = base.join(format!("{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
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
        fs::create_dir_all(p).unwrap();
    }
    fs::write(abs, body.as_bytes()).unwrap();
}

fn new_project(tag: &str) -> PathBuf {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "F28 CLI 测试工程"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn dead_pid() -> u32 {
    let mut c = Command::new("cmd").args(["/C", "exit"]).spawn().unwrap();
    let pid = c.id();
    let _ = c.wait();
    pid
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)).exists()
}

#[test]
fn help_routing_and_command_table_untouched() {
    for (cmd, needle) in [
        ("health.check", "只读"),
        ("health.fix", "一键安全修复"),
        ("backup.zip", "备份工程"),
        ("project.import", "导入工程"),
    ] {
        let out = run_in(&tmpdir("help"), &["help", cmd]);
        assert_eq!(code(&out), 0, "help {cmd}: {}", stderr(&out));
        assert!(stdout(&out).contains(needle), "help {cmd} 输出缺关键词：{}", stdout(&out));
        // `cmd --help` 同样认
        let out2 = run_in(&tmpdir("help2"), &[cmd, "--help"]);
        assert_eq!(code(&out2), 0, "{cmd} --help: {}", stderr(&out2));
        assert!(stdout(&out2).contains(needle), "{cmd} --help 输出缺关键词：{}", stdout(&out2));
    }
    // 下划线写法与 proj.import 别名都认（帮助路由）
    for (cmd, needle) in [("health_check", "只读"), ("health_fix", "一键安全修复"), ("backup_zip", "备份工程"), ("proj.import", "导入工程"), ("project_import", "导入工程")] {
        let out = run_in(&tmpdir("alias"), &["help", cmd]);
        assert_eq!(code(&out), 0, "help {cmd}: {}", stderr(&out));
        assert!(stdout(&out).contains(needle), "help {cmd}: {}", stdout(&out));
    }
    // 42 条契约命令一条不少，新增的 4 条表外命令没有混进 CommandId 表
    let out = run_in(&tmpdir("commands"), &["commands", "--json"]);
    assert_eq!(code(&out), 0, "commands 失败: {}", stderr(&out));
    let env = envelope(&out);
    let text = env.to_string();
    for hidden in ["health.check", "health.fix", "backup.zip", "project.import"] {
        assert!(!text.contains(hidden), "表外命令不该出现在契约命令表里：{hidden}");
    }
}

#[test]
fn health_check_json_exit_codes_and_human_output() {
    let dir = new_project("hc");
    write_file(&dir, "第一章.md", "# 第一章\n\n正文。\n");
    write_file(&dir, "第二章.md", "第二章正文\n");
    sync(&dir);

    // 干净：退出码 0，ok:true，data.clean=true
    let out = run_in(&dir, &["health.check", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let data = &env["data"];
    assert_eq!(data["clean"], true, "{data}");
    assert_eq!(data["healthy"], true);
    assert_eq!(data["error_count"], 0);
    assert_eq!(data["warning_count"], 0);
    assert!(data["items"].as_array().unwrap().is_empty());
    assert!(data["items"].as_array().unwrap().is_empty());

    // 只有 warning（冲突副本）：默认退出码 0；--strict 退出码 1，但信封仍是 ok:true 带完整报告
    write_file(&dir, "第一章 (1).md", "冲突副本\n");
    let out = run_in(&dir, &["health.check", "--json"]);
    assert_eq!(code(&out), 0, "warning 不影响默认退出码");
    let env = envelope(&out);
    let data = &env["data"];
    assert_eq!(data["healthy"], true);
    assert_eq!(data["warning_count"], 1);
    let items = data["items"].as_array().unwrap();
    let conflict = items.iter().find(|i| i["code"] == "conflict.copy").expect("应有 conflict.copy");
    assert_eq!(conflict["severity"], "warning");
    assert_eq!(conflict["path"], "第一章 (1).md");
    assert_eq!(conflict["fixable"], false);
    assert!(conflict["fix_action"].is_null());
    assert!(!conflict["advice"].as_str().unwrap().is_empty());

    let out = run_in(&dir, &["health.check", "--json", "--strict"]);
    assert_eq!(code(&out), 1, "--strict 下 warning 也返回 1");
    assert_eq!(envelope(&out)["ok"], true);
    assert_eq!(envelope(&out)["data"]["warning_count"], 1);

    // 人读模式：带 [警告] 与建议
    let out = run_in(&dir, &["health.check"]);
    assert_eq!(code(&out), 0);
    let human = stdout(&out);
    assert!(human.contains("工程体检"), "{human}");
    assert!(human.contains("[警告] conflict.copy"), "{human}");
    assert!(human.contains("建议："), "{human}");
    assert!(human.contains("需要人工确认"), "{human}");

    // 有 error（缺文档）：退出码 1，信封 ok:true，报告里有 doc.missing
    fs::remove_file(dir.join("第二章.md")).unwrap();
    let out = run_in(&dir, &["health.check", "--json"]);
    assert_eq!(code(&out), 1, "有 error 级发现应退出 1");
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["code"], 0, "命令本身执行成功，code 仍为 0；问题在 data 里");
    let data = &env["data"];
    assert_eq!(data["healthy"], false);
    assert_eq!(data["error_count"], 1);
    let missing = data["items"].as_array().unwrap().iter().find(|i| i["code"] == "doc.missing").unwrap();
    assert_eq!(missing["path"], "第二章.md");
    assert_eq!(missing["severity"], "error");
    assert_eq!(missing["fixable"], false);
    let out = run_in(&dir, &["health.check"]);
    assert_eq!(code(&out), 1);
    assert!(stdout(&out).contains("[错误] doc.missing  第二章.md"), "{}", stdout(&out));

    // 工程目录不存在 → 退出码 2（NotFound），--json 失败信封
    let ghost = dir.join("no-such-dir");
    let out = run_in(&dir, &["health.check", "--dir", ghost.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 2, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 2);
}

#[test]
fn health_fix_cli_dry_run_apply_and_idempotent() {
    let dir = new_project("hf");
    write_file(&dir, "第一章.md", "正文\n");
    sync(&dir);
    let dead = dead_pid();
    write_file(&dir, ".orditex/locks/dead.lock", &format!("{{\"pid\":{dead},\"ts\":\"2026-01-01T00:00:00Z\",\"doc\":\"第一章.md\"}}"));
    write_file(&dir, ".orditex/wal/empty.wal", "");
    write_file(&dir, ".orditex/wal/ghost.applied", "{\"hash\":1,\"seq\":1}");
    write_file(&dir, &format!(".orditex/.stats.json.{dead}.0.tmp"), "{\"half\":");
    // 只报告项：有内容的孤儿 WAL
    write_file(&dir, ".orditex/wal/old.wal", "{\"seq\":1,\"doc\":\"已删.md\",\"start\":0,\"end\":0,\"text\":\"别删我\",\"ts\":\"2026-01-01T00:00:00Z\"}\n");

    // 预演：退出码 0，不删任何文件
    let out = run_in(&dir, &["health.fix", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let data = &env["data"];
    assert_eq!(data["dry_run"], true);
    assert_eq!(data["would_apply"], 4, "{data}");
    assert_eq!(data["applied"], 0);
    assert_eq!(data["failed"], 0);
    assert!(exists(&dir, ".orditex/locks/dead.lock") && exists(&dir, ".orditex/wal/empty.wal") && exists(&dir, ".orditex/wal/ghost.applied"));
    assert!(data["after"]["fixable_count"].as_u64().unwrap() == 4);

    // 真修：4 项 applied，0 failed；receipts 带动作/状态/字节数
    let out = run_in(&dir, &["health.fix", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    let data = &env["data"];
    assert_eq!(data["dry_run"], false);
    assert_eq!(data["applied"], 4, "{data}");
    assert_eq!(data["failed"], 0);
    assert_eq!(data["skipped"], 0);
    assert!(data["bytes_freed"].as_u64().unwrap() > 0);
    let receipts = data["receipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 4);
    for r in receipts {
        assert_eq!(r["status"], "applied", "{r}");
        assert!(r["message"].as_str().unwrap().contains("已删除"));
        assert!(!r["action"].as_str().unwrap().is_empty());
        assert!(r["bytes_freed"].is_number());
    }
    let actions: Vec<&str> = receipts.iter().map(|r| r["action"].as_str().unwrap()).collect();
    for a in ["delete_stale_lock", "delete_empty_wal", "delete_orphan_watermark", "delete_stale_temp"] {
        assert!(actions.contains(&a), "缺动作 {a}: {actions:?}");
    }
    assert!(!exists(&dir, ".orditex/locks/dead.lock"));
    assert!(!exists(&dir, ".orditex/wal/empty.wal"));
    assert!(!exists(&dir, ".orditex/wal/ghost.applied"));
    assert!(!exists(&dir, &format!(".orditex/.stats.json.{dead}.0.tmp")));
    // 只报告的有内容 WAL 原封不动
    assert!(fs::read_to_string(dir.join(".orditex/wal/old.wal")).unwrap().contains("别删我"));
    assert_eq!(data["all_fixable_done"], true, "只报告项不应妨碍 all_fixable_done");
    assert_eq!(data["after"]["fixable_count"], 0);
    assert_eq!(data["after"]["error_count"], 0);
    let after_codes: Vec<&str> = data["after"]["items"].as_array().unwrap().iter().map(|i| i["code"].as_str().unwrap()).collect();
    assert_eq!(after_codes, vec!["wal.orphan"], "只剩只报告的孤儿 WAL：{after_codes:?}");
    assert!(data["after"]["items"][0]["path"] == ".orditex/wal/old.wal");

    // 幂等：再跑一次没有任何回执；人读输出明确说没有可修项
    let out = run_in(&dir, &["health.fix", "--json"]);
    assert_eq!(code(&out), 0);
    let data = &envelope(&out)["data"];
    assert_eq!(data["receipts"].as_array().unwrap().len(), 0);
    assert_eq!(data["applied"], 0);
    assert_eq!(data["bytes_freed"], 0);
    let out = run_in(&dir, &["health.fix"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("没有可安全修复的项"), "{}", stdout(&out));

    // 修复后的体检：没有 error（孤儿 WAL 是 warning），退出码 0；--strict 下 warning → 1
    let out = run_in(&dir, &["health.check", "--json"]);
    assert_eq!(code(&out), 0);
    let data = &envelope(&out)["data"];
    assert_eq!(data["error_count"], 0);
    assert_eq!(data["fixable_count"], 0);
    assert_eq!(data["warning_count"], 1);
    let out = run_in(&dir, &["health.check", "--strict", "--json"]);
    assert_eq!(code(&out), 1);
    // 缺 --dir 时从当前目录往上找工程：在子目录里也能体检
    let sub = dir.join("第一卷");
    fs::create_dir_all(&sub).unwrap();
    let out = run_in(&sub, &["health.check", "--json"]);
    assert_eq!(code(&out), 0, "子目录里应找到上层工程：{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["root"].as_str().unwrap().to_lowercase(), dir.canonicalize().unwrap_or(dir.clone()).to_string_lossy().to_lowercase().trim_start_matches("\\\\?\\").to_string());
}

#[test]
fn backup_and_import_cli_roundtrip() {
    let dir = new_project("bk");
    write_file(&dir, "第一章.md", "# 第一章\n\n雨夜重逢。\n");
    write_file(&dir, "第一卷/序.md", "序言\n");
    write_file(&dir, "out/书中略.html", "<html></html>");
    write_file(&dir, ".orditex/index/head.json", "{\"cache\":true}");
    write_file(&dir, ".orditex/stats.json", "{\"version\":1}");
    sync(&dir);
    let outdir = tmpdir("bk-out");
    let zip = outdir.join("backup.zip");
    let zip_s = zip.to_str().unwrap();

    // 备份（含 .orditex，但不该把 index 缓存塞进去）
    let out = run_in(&outdir, &["backup.zip", dir.to_str().unwrap(), "--out", zip_s, "--include-orditex", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let data = &env["data"];
    assert_eq!(data["verified"], true);
    assert_eq!(data["includes_orditex"], true);
    assert_eq!(data["title"], "F28 CLI 测试工程");
    assert!(zip.is_file());
    assert_eq!(data["zip_path"].as_str().unwrap().replace('\\', "/").to_lowercase(), zip.to_string_lossy().replace('\\', "/").to_lowercase());
    let entries: Vec<&str> = data["entries"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for want in ["第一章.md", "第一卷/序.md", ".orditex/project.json", ".gitignore"] {
        assert!(entries.contains(&want), "备份缺条目 {want}: {entries:?}");
    }
    for bad in ["out/书中略.html", ".orditex/index/head.json"] {
        assert!(!entries.contains(&bad), "不该打包 {bad}: {entries:?}");
    }
    assert!(entries.iter().all(|e| !e.contains('\\') && !e.starts_with('/') && !e.contains("..")));

    // 默认不覆盖既有备份：退出码 7（Conflict）失败信封，原 zip 不变
    let before = fs::read(&zip).unwrap();
    write_file(&dir, "新加.md", "新稿\n");
    sync(&dir);
    let out = run_in(&outdir, &["backup.zip", dir.to_str().unwrap(), "--out", zip_s, "--json"]);
    assert_eq!(code(&out), 7, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 7);
    assert_eq!(env["slug"], "conflict");
    assert!(env["message"].as_str().unwrap().contains("已存在"), "{}", env);
    assert_eq!(fs::read(&zip).unwrap(), before, "被拒绝时既有备份不得改动");

    // 明确 --force 才覆盖
    let out = run_in(&outdir, &["backup.zip", dir.to_str().unwrap(), "--out", zip_s, "--include-orditex", "--force", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let data = &envelope(&out)["data"];
    assert!(data["entries"].as_array().unwrap().iter().any(|v| v == "新加.md"));

    // 输出进工程内部 → 退出码 1，且不产生文件
    let inside = dir.join("inside.zip");
    let out = run_in(&dir, &["backup.zip", ".", "--out", inside.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 1, "stderr: {}", stderr(&out));
    assert_eq!(envelope(&out)["ok"], false);
    assert!(!inside.exists());

    // 默认位置（不传 --out）：在工程目录之外，文件名含 -backup-
    let out = run_in(&dir, &["backup.zip", "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let data = &envelope(&out)["data"];
    let default_zip = PathBuf::from(data["zip_path"].as_str().unwrap());
    assert!(default_zip.is_file());
    assert!(!default_zip.starts_with(&dir), "默认输出不能在工程内：{}", default_zip.display());
    assert!(default_zip.file_name().unwrap().to_string_lossy().contains("-backup-"));
    let _ = fs::remove_file(&default_zip);

    // 人读输出
    let out = run_in(&outdir, &["backup.zip", dir.to_str().unwrap(), "--out", outdir.join("human.zip").to_str().unwrap()]);
    assert_eq!(code(&out), 0);
    let human = stdout(&out);
    assert!(human.contains("已备份工程「F28 CLI 测试工程」"), "{human}");
    assert!(human.contains("校验：通过"), "{human}");
    assert!(human.contains("含 .orditex"), "{human}");

    // 导入到不存在的新目录
    let import_base = tmpdir("import");
    let dest = import_base.join("restored");
    let out = run_in(&import_base, &["project.import", zip_s, "--to", dest.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let data = &env["data"];
    assert_eq!(data["title"], "F28 CLI 测试工程");
    assert_eq!(data["manifest_version"], 1);
    assert!(data["files"].as_u64().unwrap() >= 4);
    assert_eq!(data["ignored_volatile"].as_array().unwrap().len(), 0);
    assert!(data["included_orditex"].as_bool().unwrap());
    assert_eq!(fs::read_to_string(dest.join("第一章.md")).unwrap(), "# 第一章\n\n雨夜重逢。\n");
    assert!(exists(&dest, ".orditex/project.json"));
    assert!(exists(&dest, ".orditex/stats.json"));
    // 导入后的工程能被 CLI 正常打开并体检
    let out = run_in(&dest, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "导入后 proj.open 失败: {}", stderr(&out));
    let out = run_in(&dest, &["health.check", "--json"]);
    assert_eq!(code(&out), 0, "导入后体检不应有 error: {}", stdout(&out));
    let data = &envelope(&out)["data"];
    assert_eq!(data["error_count"], 0, "{data}");
    assert_eq!(data["clean"], true, "完整备份导入后应干净：{data}");

    // 非空目标拒绝：退出码 7，既有数据不被覆盖
    let out = run_in(&import_base, &["project.import", zip_s, "--to", dest.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 7, "stderr: {}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["slug"], "conflict");
    assert_eq!(fs::read_to_string(dest.join("第一章.md")).unwrap(), "# 第一章\n\n雨夜重逢。\n");

    // 导入到既有空目录（proj.import 别名也认）
    let empty = tmpdir("import-empty");
    let _ = fs::remove_dir_all(&empty);
    fs::create_dir_all(&empty).unwrap();
    let out = run_in(&import_base, &["proj.import", zip_s, "--to", empty.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let human = stdout(&out);
    assert!(human.contains("已导入工程「F28 CLI 测试工程」"), "{human}");
    assert!(exists(&empty, "第一卷/序.md"));
    // 人读：再次导入非空目录 → 退出码 7，stderr 有原因
    let out = run_in(&import_base, &["project.import", zip_s, "--to", dest.to_str().unwrap()]);
    assert_eq!(code(&out), 7);
    assert!(stderr(&out).contains("非空"), "stderr: {}", stderr(&out));

    // 错误路径：缺 --to → 1；zip 不存在 → 2；不是 zip → 6
    let out = run_in(&import_base, &["project.import", zip_s, "--json"]);
    assert_eq!(code(&out), 1);
    assert_eq!(envelope(&out)["ok"], false);
    let out = run_in(&import_base, &["project.import", import_base.join("nope.zip").to_str().unwrap(), "--to", import_base.join("x").to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 2, "stderr: {}", stderr(&out));
    assert_eq!(envelope(&out)["slug"], "not_found");
    let fakezip = import_base.join("fake.zip");
    fs::write(&fakezip, b"not a zip at all").unwrap();
    let out = run_in(&import_base, &["project.import", fakezip.to_str().unwrap(), "--to", import_base.join("y").to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 6, "stderr: {}", stderr(&out));
    assert_eq!(envelope(&out)["slug"], "unsupported_format");
    assert!(!import_base.join("x").exists() && !import_base.join("y").exists());

    // 普通（不含 .orditex）备份 + 导入
    let plain = outdir.join("plain.zip");
    let out = run_in(&outdir, &["backup.zip", dir.to_str().unwrap(), "--out", plain.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["includes_orditex"], false);
    let dest2 = import_base.join("plain-restored");
    let out = run_in(&import_base, &["project.import", plain.to_str().unwrap(), "--to", dest2.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["included_orditex"], false);
    assert!(!exists(&dest2, ".orditex/snapshots") && !exists(&dest2, ".orditex/index/head.json"));
    assert!(exists(&dest2, ".orditex/project.json") && exists(&dest2, "第一章.md"));
}
