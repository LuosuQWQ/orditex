//! F-26 CLI 集成测试：直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封与磁盘副作用。
//! 覆盖：replace.preview（只读）/ replace.apply（确认守卫、--dry-run、--all/--files、快照、写失败回滚）/
//! replace.rollback（信封报告与纯报告、恢复原始字节）/ help。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f26-cli-test");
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

fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

fn write_file(dir: &Path, rel: &str, body: &[u8]) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, body).unwrap();
}

fn read_file(dir: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap()
}

fn new_project(tag: &str) -> PathBuf {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "F26 CLI 测试"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn manifest(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(".orditex").join("project.json")).unwrap()
}

fn fixture(tag: &str) -> PathBuf {
    let dir = new_project(tag);
    write_file(&dir, "第一卷/第一章.md", "老周推开门。\r\n老周说：老周来了。\r\n".as_bytes());
    write_file(&dir, "第二章.md", "# 第二章\n\n只有老周一个人。\n".as_bytes());
    write_file(&dir, "封面.md", "# 封面\n\n没有名字。\n".as_bytes());
    sync(&dir);
    dir
}

// ---------------------------------------------------------------- preview

#[test]
fn preview_is_read_only_grouped_and_has_json_fields() {
    let dir = fixture("preview");
    let manifest_before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let b_before = read_file(&dir, "第二章.md");

    // 人读：按文件分组、带命中上下文与计数
    let out = run_in(&dir, &["replace.preview", "--pattern", "老周", "--replace", "林晚"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    for want in ["命中 4 处 · 2 个文件", "第一卷/第一章.md", "第二章.md", "3 处", "1 处", "【老周】推开门", "老周说：【老周】来了", "Δ +0 字节", "未写盘、未拍快照"] {
        assert!(text.contains(want), "人读预览缺「{want}」：{text}");
    }
    assert!(!text.contains("封面.md"), "没命中的文件不列入结果：{text}");

    // JSON 信封与字段
    let out = run_in(&dir, &["replace.preview", "--pattern", "老周", "--replace", "林晚", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["code"], 0);
    assert!(env["audit"].is_null());
    let data = &env["data"];
    assert_eq!(data["dry_run"], true);
    assert_eq!(data["total_hits"], 4);
    assert_eq!(data["file_count"], 2);
    assert_eq!(data["scanned_files"], 3);
    assert_eq!(data["query"]["pattern"], "老周");
    assert_eq!(data["query"]["regex"], false);
    assert_eq!(data["query"]["case_sensitive"], true);
    assert_eq!(data["warnings"].as_array().unwrap().len(), 0);
    let files = data["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["rel"], "第一卷/第一章.md");
    assert_eq!(files[0]["title"], "第一章");
    assert_eq!(files[0]["newline"], "CRLF");
    assert_eq!(files[0]["encoding"], "UTF-8");
    assert!(files[0]["text_hash"].as_str().unwrap().len() == 16);
    assert_eq!(files[0]["hits"].as_array().unwrap().len(), 3);
    let h0 = &files[0]["hits"][0];
    assert_eq!(h0["index"], 0);
    assert_eq!(h0["line"], 1);
    assert_eq!(h0["col"], 1);
    assert_eq!(h0["before"], "");
    assert_eq!(h0["matched"], "老周");
    assert_eq!(h0["after"], "推开门。");
    assert_eq!(h0["truncated"], false);
    assert_eq!(h0["byte"], 0);
    assert_eq!(h0["delta_bytes"], 0);
    let h2 = &files[0]["hits"][2];
    assert_eq!(h2["line"], 2);
    assert_eq!(h2["col"], 5);
    assert_eq!(h2["before"], "老周说：");
    assert_eq!(h2["after"], "来了。");
    assert_eq!(files[1]["rel"], "第二章.md");
    assert_eq!(files[1]["hits"][0]["line"], 3);
    assert_eq!(files[1]["hits"][0]["before"], "只有");
    assert_eq!(files[1]["hits"][0]["after"], "一个人。");

    // 只读：文件、快照、manifest 都没动
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before);
    assert_eq!(read_file(&dir, "第二章.md"), b_before);
    assert_eq!(manifest(&dir), manifest_before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "预览不能拍快照");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_no_hits_is_zero_and_reports_warnings() {
    let dir = fixture("nohit");
    let out = run_in(&dir, &["replace.preview", "--pattern", "不存在的人", "--replace", "x"]);
    assert_eq!(code(&out), 0, "无命中应退出码 0：{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("没有找到匹配"), "{text}");
    assert!(text.contains("扫描 3 篇"), "{text}");
    let out = run_in(&dir, &["replace.preview", "--pattern", "不存在的人", "--replace", "x", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["total_hits"], 0);
    assert_eq!(env["data"]["file_count"], 0);
    assert_eq!(env["data"]["files"].as_array().unwrap().len(), 0);
    assert_eq!(env["data"]["scanned_files"], 3);

    // 坏编码文件：只警告，不挡其它文件
    write_file(&dir, "坏编码.md", &[0x00, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00]);
    sync(&dir);
    let out = run_in(&dir, &["replace.preview", "--pattern", "老周", "--replace", "林晚", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let warnings = env["data"]["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w["rel"] == "坏编码.md" && w["kind"] == "encoding"), "{warnings:?}");
    assert_eq!(env["data"]["total_hits"], 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_parameter_errors_and_non_project_exit_codes() {
    let dir = fixture("errors");
    let out = run_in(&dir, &["replace.preview", "--replace", "x"]);
    assert_eq!(code(&out), 1, "缺 --pattern 应退出码 1");
    let out = run_in(&dir, &["replace.preview", "--pattern", "", "--replace", "x"]);
    assert_eq!(code(&out), 1);
    let out = run_in(&dir, &["replace.preview", "--pattern", "x"]);
    assert_eq!(code(&out), 1, "缺 --replace 应退出码 1");
    let out = run_in(&dir, &["replace.preview", "--pattern", "(unclosed", "--replace", "x", "--regex", "--json"]);
    assert_eq!(code(&out), 1, "非法正则应退出码 1：{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 1);
    assert!(env["message"].as_str().unwrap().contains("正则表达式无效"), "{env}");
    // 非工程
    let plain = tmpdir("plain");
    write_file(&plain, "a.md", "老周\n".as_bytes());
    let out = run_in(&plain, &["replace.preview", "--pattern", "老周", "--replace", "林晚", "--json"]);
    assert_eq!(code(&out), 2, "非工程应退出码 2：{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 2);
    assert!(env["message"].as_str().unwrap().contains("不是 orditex 工程"), "{env}");
    let out = run_in(&plain, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--all", "--yes"]);
    assert_eq!(code(&out), 2);
    assert_eq!(read_file(&plain, "a.md"), "老周\n".as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&plain);
}

#[test]
fn regex_and_ignore_case_flags_work_from_cli() {
    let dir = new_project("flags");
    write_file(&dir, "a.md", "Hello 老周\nhello 老周\n".as_bytes());
    sync(&dir);
    let out = run_in(&dir, &["replace.preview", "--pattern", "hello", "--replace", "hi", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["total_hits"], 1, "默认区分大小写");
    let out = run_in(&dir, &["replace.preview", "--pattern", "hello", "--replace", "hi", "--ignore-case", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["total_hits"], 2);
    assert_eq!(env["data"]["query"]["case_sensitive"], false);
    let out = run_in(&dir, &["replace.apply", "--pattern", "hello", "--replace", "hi", "--ignore-case", "--all", "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(read_file(&dir, "a.md"), "hi 老周\nhi 老周\n".as_bytes());

    // 正则捕获 $1 + 字面量模式的 $ 不展开
    write_file(&dir, "b.md", "张三与李三\n".as_bytes());
    sync(&dir);
    let out = run_in(&dir, &["replace.apply", "--pattern", "(张|李)三", "--replace", "${1}老师", "--regex", "--files", "b.md", "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(read_file(&dir, "b.md"), "张老师与李老师\n".as_bytes());
    let out = run_in(&dir, &["replace.apply", "--pattern", "老师", "--replace", "$1", "--files", "b.md", "--yes"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(read_file(&dir, "b.md"), "张$1与李$1\n".as_bytes(), "字面量模式 $1 原样写入");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- apply

#[test]
fn apply_requires_scope_and_confirmation_and_dry_run_writes_nothing() {
    let dir = fixture("confirm");
    let before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");

    // 没有范围
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--yes"]);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains("--all"), "{}", stderr(&out));
    // 两个范围同时给
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--all", "--files", "第二章.md", "--yes"]);
    assert_eq!(code(&out), 1);

    // 缺 --yes：退出码 1，一个文件都不动，不拍快照
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--all", "--json"]);
    assert_eq!(code(&out), 1, "缺 --yes 应退出码 1：{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 1);
    assert!(env["message"].as_str().unwrap().contains("--yes"), "{env}");
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "未确认不能拍快照");

    // --dry-run：无需 --yes，说明将替换多少，但不写盘、不拍快照
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--all", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["dry_run"], true);
    assert_eq!(env["data"]["applied"], false);
    assert_eq!(env["data"]["selected_hits"], 4);
    assert_eq!(env["data"]["selected_files"], 2);
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before);
    assert_eq!(manifest(&dir), before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "dry-run 不能拍快照");
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--files", "第二章.md", "--dry-run"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("将替换 1 处"), "{}", stdout(&out));
    // --files 点名未知文件 / 不可替换文件
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--files", "不存在.md", "--dry-run"]);
    assert_eq!(code(&out), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_files_only_touches_those_files_snapshots_first_and_keeps_manifest() {
    let dir = fixture("files");
    let before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let b_before = read_file(&dir, "第二章.md");
    let c_before = read_file(&dir, "封面.md");

    // 人读
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--files", "第一卷/第一章.md,封面.md", "--yes"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    for want in ["已替换 3 处，涉及 1 个文件，已创建 1 份安全快照", "第一卷/第一章.md", "3 处", "快照", "replace.rollback"] {
        assert!(text.contains(want), "人读回执缺「{want}」：{text}");
    }
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), "林晚推开门。\r\n林晚说：林晚来了。\r\n".as_bytes());
    assert_eq!(read_file(&dir, "第二章.md"), b_before, "没选中的文件不动");
    assert_eq!(read_file(&dir, "封面.md"), c_before, "所选但没有命中的文件不动");
    assert_eq!(manifest(&dir), before, "manifest 一个字节不变");
    // 快照：写入统一版本库；只有被改的文件有，标签「替换前自动」，正文是替换前原文
    assert!(!dir.join(".orditex").join("snapshots").exists(), "new snapshots no longer create the legacy directory");
    let versions_dir = dir.join(".orditex").join("history").join("versions");
    let metas: Vec<PathBuf> = walk_json(&versions_dir);
    assert_eq!(metas.len(), 1, "只有被改的文件拍了快照: {metas:?}");
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(&metas[0]).unwrap()).unwrap();
    assert_eq!(manifest["meta"]["label"], "替换前自动");
    assert_eq!(manifest["meta"]["snapshot_doc"], "第一卷/第一章.md");
    assert_eq!(manifest["docs"][0]["path"], "第一卷/第一章.md");
    assert!(a_before.len() > 0);
    let snap_list = run_in(&dir, &["snapshot.list", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&snap_list), 0, "{}", stderr(&snap_list));
    let sl = envelope(&snap_list);
    assert!(sl["data"].to_string().contains("替换前自动"), "{sl}");
    let snap_id = manifest["meta"]["id"].as_str().unwrap().to_string();
    let stat = run_in(&dir, &["doc.stat", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&stat), 0, "{}", stderr(&stat));
    let cur_hash = envelope(&stat)["data"]["hash"].as_str().unwrap().to_string();
    let id_out = run_in(&dir, &["snapshot.restore", "第一卷/第一章.md", &snap_id, "--expect-hash", &cur_hash, "--yes", "--json"]);
    assert_eq!(code(&id_out), 0, "snapshot.restore 应能手动恢复：{}", stderr(&id_out));
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before, "快照正文 = 替换前原文（也能用 snapshot.restore 手动回滚）");
    let _ = std::fs::remove_dir_all(&dir);
}

fn walk_json(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk_json(&p));
            } else if p.extension().and_then(|x| x.to_str()) == Some("json") {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn apply_all_json_report_fields_then_rollback_via_envelope_and_report_out() {
    let dir = fixture("rollback");
    let before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let b_before = read_file(&dir, "第二章.md");
    let c_before = read_file(&dir, "封面.md");

    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--all", "--yes", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["code"], 0);
    let data = &env["data"];
    assert_eq!(data["all_ok"], true);
    assert_eq!(data["applied"], true);
    assert_eq!(data["dry_run"], false);
    assert_eq!(data["total_replaced"], 4);
    assert_eq!(data["file_count"], 2);
    assert_eq!(data["snapshot_count"], 2);
    let files = data["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let fa = files.iter().find(|f| f["rel"] == "第一卷/第一章.md").unwrap();
    assert_eq!(fa["replaced"], 3);
    assert_eq!(fa["hits"], serde_json::json!([0, 1, 2]));
    assert_eq!(fa["encoding"], "UTF-8");
    assert_eq!(fa["had_bom"], false);
    assert_eq!(fa["original_hash"].as_str().unwrap().len(), 16);
    assert_eq!(fa["new_hash"].as_str().unwrap().len(), 16);
    assert_eq!(fa["old_bytes"].as_u64().unwrap() as usize, a_before.len());
    assert_eq!(fa["new_bytes"].as_u64().unwrap() as usize, read_file(&dir, "第一卷/第一章.md").len());
    let snap_id = fa["snapshot_id"].as_str().unwrap().to_string();
    assert!(snap_id.chars().all(|c| c.is_ascii_digit() || c == '-'));
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), "林晚推开门。\r\n林晚说：林晚来了。\r\n".as_bytes());
    assert_eq!(read_file(&dir, "第二章.md"), "# 第二章\n\n只有林晚一个人。\n".as_bytes());
    assert!(String::from_utf8(read_file(&dir, "第二章.md")).unwrap().contains("林晚"));
    assert_eq!(read_file(&dir, "封面.md"), c_before);
    assert_eq!(manifest(&dir), before);

    // 把 --json 输出原样存成报告文件 → replace.rollback（认识整份信封）
    let report_path = dir.join("replace-report.json");
    std::fs::write(&report_path, stdout(&out)).unwrap();
    let rb = run_in(&dir, &["replace.rollback", report_path.to_str().unwrap(), "--json"]);
    assert_eq!(code(&rb), 0, "rollback 失败: {} / {}", stderr(&rb), stdout(&rb));
    let env = envelope(&rb);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["all_ok"], true);
    assert_eq!(env["data"]["restored"], 2);
    assert_eq!(env["data"]["files"], serde_json::json!(["第一卷/第一章.md", "第二章.md"]));
    assert_eq!(env["data"]["failed"].as_array().unwrap().len(), 0);
    assert_eq!(env["data"]["safety"].as_array().unwrap().len(), 2);
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before, "回滚逐字节还原（含 CRLF）");
    assert_eq!(read_file(&dir, "第二章.md"), b_before);
    assert_eq!(manifest(&dir), before);

    // 再改一次，这次用 --report-out 存纯报告（人读模式），再用裸报告回滚
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "周舟", "--files", "第二章.md", "--yes", "--report-out", "plain-report.json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(stdout(&out).contains("已替换 1 处"));
    assert!(String::from_utf8(read_file(&dir, "第二章.md")).unwrap().contains("周舟"));
    let raw_rep: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("plain-report.json")).unwrap()).unwrap();
    assert_eq!(raw_rep["total_replaced"], 1);
    assert_eq!(raw_rep["all_ok"], true);
    let rb = run_in(&dir, &["replace.rollback", "plain-report.json"]);
    assert_eq!(code(&rb), 0, "{}", stderr(&rb));
    assert!(stdout(&rb).contains("已按替换前快照写回原始字节：1 个文件"), "{}", stdout(&rb));
    assert_eq!(read_file(&dir, "第二章.md"), b_before);

    // 报告文件错误
    let out = run_in(&dir, &["replace.rollback", "no-such-report.json"]);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    std::fs::write(dir.join("bad.json"), "{not json").unwrap();
    let out = run_in(&dir, &["replace.rollback", "bad.json"]);
    assert_eq!(code(&out), 1);
    std::fs::write(dir.join("empty.json"), "{\"files\":[]}").unwrap();
    let out = run_in(&dir, &["replace.rollback", "empty.json"]);
    assert!(code(&out) == 1 || code(&out) == 0, "缺字段或空报告：{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_write_failure_exits_7_and_rolls_back_earlier_file() {
    let dir = new_project("writefail");
    let a_orig = "老周在甲。\r\n第二行\n".as_bytes().to_vec();
    let b_orig = "老周在乙。\r\n".as_bytes().to_vec();
    write_file(&dir, "a.md", &a_orig);
    write_file(&dir, "b.md", &b_orig);
    sync(&dir);
    let before = manifest(&dir);
    let b_abs = dir.join("b.md");
    let mut perms = std::fs::metadata(&b_abs).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&b_abs, perms).unwrap();
    let out = run_in(&dir, &["replace.apply", "--pattern", "老周", "--replace", "林晚", "--files", "a.md,b.md", "--yes", "--json"]);
    let c = code(&out);
    let mut perms = std::fs::metadata(&b_abs).unwrap().permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&b_abs, perms).unwrap();
    assert_eq!(c, 7, "写失败回滚应退出码 7：stdout={} stderr={}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 7);
    let msg = env["message"].as_str().unwrap();
    assert!(msg.contains("写入 b.md 失败"), "{msg}");
    assert!(msg.contains("已回滚 1 个已写文件"), "{msg}");
    assert_eq!(read_file(&dir, "a.md"), a_orig, "先写的 a.md 必须回滚为原始字节");
    assert_eq!(read_file(&dir, "b.md"), b_orig);
    assert_eq!(manifest(&dir), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn help_and_dispatch_aliases() {
    for cmd in ["replace.preview", "replace.apply", "replace.rollback"] {
        let out = run_in(std::env::temp_dir().as_path(), &[cmd, "--help"]);
        assert_eq!(code(&out), 0, "{cmd} --help 应退出码 0：{}", stderr(&out));
        assert!(stdout(&out).contains(cmd), "{cmd} --help 缺用法：{}", stdout(&out));
    }
    let out = run_in(std::env::temp_dir().as_path(), &["help", "replace.preview"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("只读") && stdout(&out).contains("--pattern"));
    let out = run_in(std::env::temp_dir().as_path(), &["help", "replace.apply"]);
    assert_eq!(code(&out), 0);
    let txt = stdout(&out);
    for want in ["--all", "--files", "--yes", "--dry-run", "--report-out", "替换前自动", "退出码"] {
        assert!(txt.contains(want), "replace.apply help 缺「{want}」：{txt}");
    }
    let out = run_in(std::env::temp_dir().as_path(), &["help", "replace.rollback"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("snapshot.restore"));
    // 下划线别名也认
    let out = run_in(std::env::temp_dir().as_path(), &["replace_rollback", "--help"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("replace.rollback"));
}
