//! F-22 CLI 验收：`node.meta.get` / `node.meta.set` 的摘要 / 状态 / 标签 / 关键词。
//!
//! 真跑二进制：退出码、JSON 信封、磁盘上的 project.json、旧清单兼容、清空、非法状态不写盘。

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

fn tmpdir(tag: &str) -> PathBuf {
    let dir = base_dir().join(format!("it-f22-{tag}-{}", std::process::id()));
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
    child.stdin.as_mut().unwrap().write_all(stdin.as_bytes()).unwrap();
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

fn envelope(out: &Output) -> Value {
    let text = stdout(out);
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("stdout 里没有 JSON 行: {:?} / stderr {:?}", text, stderr(out)));
    serde_json::from_str(line).unwrap_or_else(|e| panic!("信封不是合法 JSON（{e}）: {line}"))
}

fn manifest(dir: &Path) -> Value {
    let raw = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    serde_json::from_str(&raw).unwrap()
}

fn manifest_text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap()
}

fn find_node<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    fn walk<'a>(nodes: &'a Value, path: &str) -> Option<&'a Value> {
        for n in nodes.as_array()? {
            if n["path"] == path {
                return Some(n);
            }
            if let Some(c) = n.get("children") {
                if let Some(found) = walk(c, path) {
                    return Some(found);
                }
            }
        }
        None
    }
    walk(&v["roots"], path)
}

/// 一个带文件夹 + 文档的真工程：`第一卷/第一章.md`、`封面.md`。
fn project(tag: &str) -> PathBuf {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", "F22 测试"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["node.create", "", "--title", "第一卷", "--kind", "folder", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["node.create", "第一卷", "--title", "第一章", "--kind", "doc", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["node.create", "", "--title", "封面", "--kind", "doc", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(dir.join("第一卷").join("第一章.md").is_file());
    dir
}

#[test]
fn meta_get_on_old_doc_shows_explicit_defaults() {
    let dir = project("defaults");
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let m = &env["data"]["meta"];
    assert_eq!(m["synopsis"], "");
    assert_eq!(m["status"], Value::Null, "没设过状态 → null（不是凭空 draft）");
    assert_eq!(m["label"], "");
    assert_eq!(m["keywords"], serde_json::json!([]));
    assert!(m.get("keywords").is_some(), "默认值要显式出现，调用方不用猜缺键");
    assert_eq!(m["favorite"], false);
    // 人读输出也把四件套写出来
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md"]);
    assert_eq!(code(&out), 0);
    let human = stdout(&out);
    assert!(human.contains("摘要：-") && human.contains("关键词：-"), "{human}");
    assert!(human.contains("status=-"), "{human}");
}

#[test]
fn meta_set_and_get_roundtrip_all_new_fields() {
    let dir = project("roundtrip");
    let synopsis = "雨夜重逢。\n第二行：她没认出他。";
    let out = run_in(
        &dir,
        &[
            "node.meta.set", "第一卷/第一章.md",
            "--synopsis", synopsis,
            "--status", "revising",
            "--label", "第一卷 · 主线",
            "--keywords", "伏笔,雨夜",
            "--keywords", "重逢，伏笔",
            "--json",
        ],
    );
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let m = &env["data"]["meta"];
    assert_eq!(m["synopsis"], synopsis, "中文多行摘要逐字保留");
    assert_eq!(m["status"], "revising");
    assert_eq!(m["label"], "第一卷 · 主线");
    assert_eq!(m["keywords"], serde_json::json!(["伏笔", "雨夜", "重逢"]), "多次 --keywords 合并、去重、保序");

    // get --json 读回同样的值
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["meta"]["synopsis"], synopsis);
    assert_eq!(env["data"]["meta"]["status"], "revising");
    assert_eq!(env["data"]["meta"]["label"], "第一卷 · 主线");
    assert_eq!(env["data"]["meta"]["keywords"], serde_json::json!(["伏笔", "雨夜", "重逢"]));

    // 磁盘上的 project.json：状态是稳定小写串；关键词是数组；人写的旧字段没被顺手改
    let v = manifest(&dir);
    let node = find_node(&v, "第一卷/第一章.md").expect("manifest 里应有节点");
    assert_eq!(node["meta"]["status"], "revising");
    assert_eq!(node["meta"]["synopsis"], synopsis);
    assert_eq!(node["meta"]["label"], "第一卷 · 主线");
    assert_eq!(node["meta"]["keywords"], serde_json::json!(["伏笔", "雨夜", "重逢"]));
    assert!(node["meta"].get("locked").is_none() && node["meta"].get("archived").is_none(), "没设的布尔项不该冒出来");
    // 另一份文档没被波及
    let other = find_node(&v, "封面.md").unwrap();
    assert!(other["meta"].get("keywords").is_none());
    assert!(other["meta"].get("synopsis").is_none());
    assert!(other["meta"].get("status").is_none());

    // 人读输出：带中文状态名、摘要和关键词
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md"]);
    let human = stdout(&out);
    assert!(human.contains("revising（修订）"), "{human}");
    assert!(human.contains("摘要：雨夜重逢。"), "{human}");
    assert!(human.contains("关键词：伏笔, 雨夜, 重逢"), "{human}");

    // 部分更新：只改状态，别的三项原样保留
    let out = run_in(&dir, &["node.meta.set", "第一卷/第一章.md", "--status", "final", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["meta"]["status"], "final");
    assert_eq!(env["data"]["meta"]["synopsis"], synopsis, "只给 --status 不该清掉摘要");
    assert_eq!(env["data"]["meta"]["label"], "第一卷 · 主线");
    assert_eq!(env["data"]["meta"]["keywords"], serde_json::json!(["伏笔", "雨夜", "重逢"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_accepts_chinese_aliases_and_case_variants() {
    let dir = project("aliases");
    for (given, want) in [("草稿", "draft"), ("修订", "revising"), ("定稿", "final"), ("Draft", "draft"), (" FINAL ", "final"), ("Revising", "revising")] {
        let out = run_in(&dir, &["node.meta.set", "封面.md", "--status", given, "--json"]);
        assert_eq!(code(&out), 0, "--status {given:?}: {}", stderr(&out));
        assert_eq!(envelope(&out)["data"]["meta"]["status"], want, "--status {given:?} 应写成 {want}");
        let v = manifest(&dir);
        assert_eq!(find_node(&v, "封面.md").unwrap()["meta"]["status"], want, "磁盘上只存稳定小写串");
    }
    // none 与空串都清空
    let out = run_in(&dir, &["node.meta.set", "封面.md", "--status", "none", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["meta"]["status"], Value::Null);
    run_in(&dir, &["node.meta.set", "封面.md", "--status", "draft"]);
    let out = run_in(&dir, &["node.meta.set", "封面.md", "--status", "", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["meta"]["status"], Value::Null);
    let v = manifest(&dir);
    assert!(find_node(&v, "封面.md").unwrap()["meta"].get("status").is_none(), "清空后不写 status 键");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_rejects_invalid_status_nonzero_without_writing() {
    let dir = project("badstatus");
    let before = manifest_text(&dir);
    // 非法状态 + 合法的其他旗标一起给：整个调用失败，一个字节都不写
    let out = run_in(
        &dir,
        &["node.meta.set", "第一卷/第一章.md", "--status", "已发表", "--synopsis", "不该被写进去", "--label", "不该写", "--json"],
    );
    assert_ne!(code(&out), 0, "非法状态必须非零退出");
    assert_eq!(code(&out), 1, "参数校验失败 → 退出码 1");
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 1);
    let combined = format!("{}{}", stdout(&out), stderr(&out));
    assert!(combined.contains("draft") && combined.contains("revising") && combined.contains("final"), "报错要说清可用值：{combined}");
    assert!(combined.contains("已发表"), "报错要带上收到的非法值：{combined}");
    assert_eq!(manifest_text(&dir), before, "非法状态不得写盘（连同同一次调用里的合法旗标也不生效）");
    // 之前没状态，现在仍是默认值
    let out = run_in(&dir, &["node.meta.get", "第一卷/第一章.md", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["meta"]["status"], Value::Null);
    assert_eq!(env["data"]["meta"]["synopsis"], "");
    assert_eq!(env["data"]["meta"]["label"], "");
    // 人读模式下也非零、不写盘
    let out = run_in(&dir, &["node.meta.set", "第一卷/第一章.md", "--status", "drafting"]);
    assert_eq!(code(&out), 1);
    assert!(stderr(&out).contains("--status"), "{}", stderr(&out));
    assert_eq!(manifest_text(&dir), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_clears_fields_with_empty_values() {
    let dir = project("clear");
    let out = run_in(
        &dir,
        &["node.meta.set", "封面.md", "--synopsis", "封面摘要", "--status", "draft", "--label", "线 A", "--keywords", "甲,乙", "--json"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(envelope(&out)["data"]["meta"]["keywords"], serde_json::json!(["甲", "乙"]));

    // 空串 / 全空白 / 空关键词 = 清空
    let out = run_in(&dir, &["node.meta.set", "封面.md", "--synopsis", "  ", "--label", "", "--keywords", "", "--status", "", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let m = &env["data"]["meta"];
    assert_eq!(m["synopsis"], "");
    assert_eq!(m["status"], Value::Null);
    assert_eq!(m["label"], "");
    assert_eq!(m["keywords"], serde_json::json!([]));
    let raw = manifest_text(&dir);
    let v: Value = serde_json::from_str(&raw).unwrap();
    let node = find_node(&v, "封面.md").unwrap();
    for k in ["synopsis", "status", "label", "keywords"] {
        assert!(node["meta"].get(k).is_none(), "清空后 {k} 不该再写进 manifest：{raw}");
    }
    let out = run_in(&dir, &["node.meta.get", "封面.md", "--json"]);
    let m = &envelope(&out)["data"]["meta"];
    assert_eq!(m["synopsis"], "");
    assert_eq!(m["status"], Value::Null);
    assert_eq!(m["keywords"], serde_json::json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_synopsis_dash_reads_multiline_stdin() {
    let dir = project("stdin");
    let text = "从标准输入来的摘要。\n第二段，带英文 comma, and 中文标点。\n";
    let out = run_stdin(&dir, &["node.meta.set", "封面.md", "--synopsis", "-", "--json"], text);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["meta"]["synopsis"], text, "stdin 里的换行原样保留");
    let out = run_in(&dir, &["node.meta.get", "封面.md", "--json"]);
    assert_eq!(envelope(&out)["data"]["meta"]["synopsis"], text);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn old_manifest_without_new_fields_is_readable_and_legacy_status_is_normalized_in_view() {
    let dir = tmpdir("oldmanifest");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(dir.join("旧章.md"), "旧稿正文。\n").unwrap();
    std::fs::write(dir.join("自由状态.md"), "状态不是三态之一。\n").unwrap();
    let old = r#"{
  "version": 1,
  "title": "旧工程",
  "created": "2026-01-01T00:00:00Z",
  "roots": [
    { "path": "旧章.md", "title": "旧章", "kind": "doc", "meta": { "label": "开场", "status": "草稿", "include_in_export": true, "words": 4 }, "children": [] },
    { "path": "自由状态.md", "title": "自由状态", "kind": "doc", "meta": { "status": "二校", "include_in_export": true, "words": 8 }, "children": [] }
  ]
}"#;
    std::fs::write(dir.join(".orditex").join("project.json"), old).unwrap();

    // 旧文档：新字段读到默认值；旧的中文 status 在视图里归一成稳定小写串
    let out = run_in(&dir, &["node.meta.get", "旧章.md", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let m = &env["data"]["meta"];
    assert_eq!(m["synopsis"], "");
    assert_eq!(m["keywords"], serde_json::json!([]));
    assert_eq!(m["label"], "开场");
    assert_eq!(m["status"], "draft", "旧稿里手写的 草稿 归一成 draft");
    // 认不出的自由文本原样给出，不硬塞进三态
    let out = run_in(&dir, &["node.meta.get", "自由状态.md", "--json"]);
    assert_eq!(envelope(&out)["data"]["meta"]["status"], "二校");
    let out = run_in(&dir, &["node.meta.get", "自由状态.md"]);
    assert!(stdout(&out).contains("status=二校"), "{}", stdout(&out));

    // 只加摘要：旧 status / label 的原始值原样留在磁盘上
    let out = run_in(&dir, &["node.meta.set", "旧章.md", "--synopsis", "补一个摘要", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let v = manifest(&dir);
    let node = find_node(&v, "旧章.md").unwrap();
    assert_eq!(node["meta"]["status"], "草稿", "没点状态就不该改写旧值");
    assert_eq!(node["meta"]["label"], "开场");
    assert_eq!(node["meta"]["synopsis"], "补一个摘要");
    assert!(node["meta"].get("keywords").is_none());
    assert!(find_node(&v, "自由状态.md").unwrap()["meta"].get("keywords").is_none(), "另一份旧文档不被波及");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_on_folder_or_missing_node_is_rejected_without_writing() {
    let dir = project("reject");
    let before = manifest_text(&dir);
    let out = run_in(&dir, &["node.meta.set", "第一卷", "--synopsis", "文件夹不能带摘要", "--json"]);
    assert_eq!(code(&out), 1, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    let msg = format!("{}{}", stdout(&out), stderr(&out));
    assert!(msg.contains("只有文档"), "{msg}");
    assert_eq!(manifest_text(&dir), before, "被拒绝的修改不得写盘");
    let out = run_in(&dir, &["node.meta.set", "不存在.md", "--status", "draft", "--json"]);
    assert_eq!(code(&out), 2, "不在工程里 → not_found(2)：{}", stdout(&out));
    assert_eq!(manifest_text(&dir), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meta_set_help_lists_new_flags() {
    let dir = tmpdir("help");
    let out = run_in(&dir, &["node.meta.set", "--help"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let h = stdout(&out);
    for flag in ["--synopsis", "--status", "--label", "--keywords"] {
        assert!(h.contains(flag), "--help 缺 {flag}：\n{h}");
    }
    assert!(h.contains("draft / revising / final"), "状态取值要写进帮助：\n{h}");
    assert!(h.contains("可重复"), "关键词可重复要给多次要写进帮助：\n{h}");
    let out = run_in(&dir, &["node.meta.set", "--help", "--json"]);
    assert_eq!(code(&out), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
