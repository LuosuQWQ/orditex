//! F-27 CLI 集成测试：直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封与磁盘副作用。
//! 覆盖：mentions.terms 查看 / --add / --remove / --set / 去重 / 严格校验 / 坏 JSON 回退与重建；
//! mentions.find 的 --json 字段与精确计数、临时 --term、--count-only、--ignore-case、人读输出、
//! 帮助，以及空词 / 非工程的退出码。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

const DOC1: &str = "# 第一章\n\n沈青禾推开门。\n旧桥还在。\n沈青禾回头看了一眼。\n";
const DOC2: &str = "# 第二章\n\n雨里的旧桥。\n沈青禾在桥边。\n";
const DOC3: &str = "# 番外\n\n没有提到任何人。\n";
const NOTES: &str = "Mira met mira MIRA.\n";

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f27-cli-test");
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

fn ok_data(out: &Output) -> Value {
    let env = envelope(out);
    assert_eq!(env["ok"], true, "应成功: {env}");
    assert_eq!(env["code"], 0);
    env["data"].clone()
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
    let out = run_in(&dir, &["proj.new", ".", "--title", "F27 CLI 测试"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().unwrap_or_else(|| panic!("不是数组: {v}")).iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

/// 造带三篇正文 + 一篇拉丁文笔记的工程。
fn fixture(tag: &str) -> PathBuf {
    let dir = new_project(tag);
    write_file(&dir, "第一卷/第一章.md", DOC1);
    write_file(&dir, "第一卷/第二章.md", DOC2);
    write_file(&dir, "番外.md", DOC3);
    write_file(&dir, "notes.txt", NOTES);
    sync(&dir);
    dir
}

fn read_mentions_file(dir: &Path) -> Value {
    let raw = std::fs::read_to_string(dir.join(".orditex/mentions.json")).expect("应存在 .orditex/mentions.json");
    serde_json::from_str(&raw).expect("mentions.json 应是合法 JSON")
}

// ---------------------------------------------------------------- mentions.terms

#[test]
fn terms_view_add_remove_set_persist_and_validate() {
    let dir = fixture("terms");
    let file = dir.join(".orditex/mentions.json");

    // 1) 新工程：没有 mentions.json → 空词表，退出码 0
    let out = run_in(&dir, &["mentions.terms", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), Vec::<String>::new());
    assert_eq!(d["count"], 0);
    assert_eq!(d["changed"], false);
    assert!(d["warnings"].as_array().unwrap().is_empty());

    // 2) 添加：trim、去重、保序、落盘 UTF-8
    let out = run_in(&dir, &["mentions.terms", "--add", "沈青禾", "--add", " 旧桥 ", "--add", "沈青禾", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), vec!["沈青禾", "旧桥"]);
    assert_eq!(strings(&d["added"]), vec!["沈青禾", "旧桥"]);
    assert_eq!(d["changed"], true);
    assert_eq!(d["count"], 2);
    let v = read_mentions_file(&dir);
    assert_eq!(v["version"], 1);
    assert_eq!(strings(&v["terms"]), vec!["沈青禾", "旧桥"]);
    let raw = std::fs::read_to_string(&file).unwrap();
    assert!(raw.contains("沈青禾"), "UTF-8 应原样写入: {raw}");

    // 3) 只查看：读回同一份
    let d = ok_data(&run_in(&dir, &["mentions.terms", "--json"]));
    assert_eq!(strings(&d["terms"]), vec!["沈青禾", "旧桥"]);
    assert_eq!(d["changed"], false);

    // 4) 重复添加：不重复、不置 changed
    let out = run_in(&dir, &["mentions.terms", "--add", "旧桥", "--json"]);
    assert_eq!(code(&out), 0);
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), vec!["沈青禾", "旧桥"]);
    assert_eq!(d["changed"], false);
    assert!(d["added"].as_array().unwrap().is_empty());

    // 5) 移除
    let out = run_in(&dir, &["mentions.terms", "--remove", "旧桥", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), vec!["沈青禾"]);
    assert_eq!(strings(&d["removed"]), vec!["旧桥"]);
    assert_eq!(d["changed"], true);
    assert_eq!(strings(&read_mentions_file(&dir)["terms"]), vec!["沈青禾"]);
    // 移除本来没有的词：幂等，退出码 0、不改盘
    let d = ok_data(&run_in(&dir, &["mentions.terms", "--remove", "旧桥", "--json"]));
    assert_eq!(strings(&d["terms"]), vec!["沈青禾"]);
    assert_eq!(d["changed"], false);

    // 6) 人读：成功回执用同一个动词
    let out = run_in(&dir, &["mentions.terms", "--add", "阿蘅"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let human = stdout(&out);
    assert!(human.contains("已添加：阿蘅"), "{human}");
    assert!(human.contains("已保存词表"), "{human}");
    assert!(human.contains("沈青禾") && human.contains("阿蘅"), "{human}");

    // 7) --set：整表替换，去重保序
    let out = run_in(&dir, &["mentions.terms", "--set", "旧桥, 沈青禾，旧桥、阿蘅", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), vec!["旧桥", "沈青禾", "阿蘅"]);
    assert_eq!(strings(&read_mentions_file(&dir)["terms"]), vec!["旧桥", "沈青禾", "阿蘅"]);

    // 8) --set ""：清空成空表；人读空态给下一步
    let d = ok_data(&run_in(&dir, &["mentions.terms", "--set", "", "--json"]));
    assert_eq!(strings(&d["terms"]), Vec::<String>::new());
    assert_eq!(d["changed"], true);
    assert_eq!(strings(&read_mentions_file(&dir)["terms"]), Vec::<String>::new());
    let human = stdout(&run_in(&dir, &["mentions.terms"]));
    assert!(human.contains("（空）") && human.contains("--add"), "{human}");

    // 9) 非法词：退出码 1，原文件一个字节都不动
    let before = std::fs::read(&file).unwrap();
    let long = "长".repeat(65);
    for bad in [vec!["mentions.terms", "--add", "", "--json"], vec!["mentions.terms", "--add", "   ", "--json"], vec!["mentions.terms", "--remove", "", "--json"], vec!["mentions.terms", "--add", "坏\n词", "--json"], vec!["mentions.terms", "--add", &long, "--json"], vec!["mentions.terms", "--set", "好,坏\t词", "--json"]] {
        let out = run_in(&dir, &bad);
        assert_eq!(code(&out), 1, "应退出码 1: {bad:?} / stdout {} / stderr {}", stdout(&out), stderr(&out));
        let env = envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(env["code"], 1);
        let msg = env["message"].as_str().unwrap();
        assert!(msg.contains("不合法") || msg.contains("不能为空"), "错误应说清哪里不对: {msg}");
    }
    assert_eq!(std::fs::read(&file).unwrap(), before, "非法参数不能改动词表文件");
    let out = run_in(&dir, &["mentions.terms", "--add", "   "]);
    assert_eq!(code(&out), 1);
    assert!(stderr(&out).contains("不能为空"), "{}", stderr(&out));

    // 10) 超过 200 个词：第 201 个报错，已有 200 个保持
    let many: Vec<String> = (0..200).map(|i| format!("词{i}")).collect();
    let mut args: Vec<&str> = vec!["mentions.terms"];
    for t in &many {
        args.push("--add");
        args.push(t);
    }
    args.push("--json");
    let out = run_in(&dir, &args);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(ok_data(&out)["count"], 200);
    let out = run_in(&dir, &["mentions.terms", "--add", "多出来的一个", "--json"]);
    assert_eq!(code(&out), 1);
    assert!(envelope(&out)["message"].as_str().unwrap().contains("最多"));
    assert_eq!(ok_data(&run_in(&dir, &["mentions.terms", "--json"]))["count"], 200);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_mentions_json_falls_back_and_is_rebuilt() {
    let dir = fixture("damaged");
    let file = dir.join(".orditex/mentions.json");
    std::fs::write(&file, "{ definitely not json").unwrap();

    // 读：空表 + 警告，退出码 0，不崩
    let out = run_in(&dir, &["mentions.terms", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), Vec::<String>::new());
    assert!(!d["warnings"].as_array().unwrap().is_empty(), "坏文件应带 warning: {d}");
    let human = stdout(&run_in(&dir, &["mentions.terms"]));
    assert!(human.contains("注意：") && human.contains("mentions.json"), "{human}");

    // find 不传 --term 时也按空表：0 命中 + term_warnings
    let out = run_in(&dir, &["mentions.find", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), Vec::<String>::new());
    assert_eq!(d["total"], 0);
    assert!(!d["term_warnings"].as_array().unwrap().is_empty(), "{d}");

    // 显式加一个词：重建词表文件
    let out = run_in(&dir, &["mentions.terms", "--add", "沈青禾", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(strings(&d["terms"]), vec!["沈青禾"]);
    assert_eq!(d["changed"], true);
    assert!(!d["warnings"].as_array().unwrap().is_empty(), "重建时仍告知旧文件坏了: {d}");
    let v = read_mentions_file(&dir);
    assert_eq!(v["version"], 1);
    assert_eq!(strings(&v["terms"]), vec!["沈青禾"]);
    let d = ok_data(&run_in(&dir, &["mentions.terms", "--json"]));
    assert_eq!(strings(&d["terms"]), vec!["沈青禾"]);
    assert!(d["warnings"].as_array().unwrap().is_empty(), "重建后应干净: {d}");

    // 版本不认识 → 同样空表 + 警告
    std::fs::write(&file, r#"{"version":9,"terms":["旧桥"]}"#).unwrap();
    let d = ok_data(&run_in(&dir, &["mentions.terms", "--json"]));
    assert_eq!(strings(&d["terms"]), Vec::<String>::new());
    assert!(d["warnings"][0].as_str().unwrap().contains("版本 9"), "{d}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- mentions.find

#[test]
fn find_json_reports_totals_files_positions_and_snippets() {
    let dir = fixture("find");
    let out = run_in(&dir, &["mentions.terms", "--add", "沈青禾", "--add", "旧桥", "--add", "没出现的词", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let out = run_in(&dir, &["mentions.find", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["code"], 0);
    let d = &env["data"];
    assert_eq!(d["terms_source"], "project");
    assert_eq!(d["ignore_case"], false);
    assert_eq!(d["count_only"], false);
    assert_eq!(d["total"], 5);
    assert_eq!(d["docs_scanned"], 4, "三篇中文稿 + 一篇拉丁笔记");
    assert_eq!(d["docs_skipped"], 0);
    assert!(d["warnings"].as_array().unwrap().is_empty(), "{d}");
    assert!(d["term_warnings"].as_array().unwrap().is_empty());
    let terms = d["terms"].as_array().unwrap();
    assert_eq!(terms.len(), 3);
    assert_eq!(terms[0]["term"], "沈青禾");
    assert_eq!(terms[0]["total"], 3);
    assert_eq!(terms[1]["term"], "旧桥");
    assert_eq!(terms[1]["total"], 2);
    assert_eq!(terms[2]["term"], "没出现的词");
    assert_eq!(terms[2]["total"], 0);
    assert!(terms[2]["files"].as_array().unwrap().is_empty());

    let files = terms[0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["rel"], "第一卷/第一章.md");
    assert_eq!(files[0]["title"], "第一章");
    assert_eq!(files[0]["count"], 2);
    let occ = files[0]["occurrences"].as_array().unwrap();
    assert_eq!(occ.len(), 2);
    assert_eq!(occ[0]["line"], 3);
    assert_eq!(occ[0]["col"], 1);
    assert_eq!(occ[0]["byte"], DOC1.find("沈青禾").unwrap());
    assert_eq!(occ[1]["line"], 5);
    assert_eq!(occ[1]["col"], 1);
    assert_eq!(occ[1]["byte"], DOC1.rfind("沈青禾").unwrap());
    let sn = &occ[0]["snippet"];
    let text = sn["text"].as_str().unwrap();
    let hit = sn["hit_start"].as_u64().unwrap() as usize;
    let len = sn["hit_len"].as_u64().unwrap() as usize;
    assert_eq!(&text[hit..hit + len], "沈青禾");
    assert!(text.contains("推开门"), "{text}");
    assert_eq!(files[1]["rel"], "第一卷/第二章.md");
    assert_eq!(files[1]["count"], 1);
    assert_eq!(files[1]["occurrences"][0]["line"], 4);
    assert_eq!(files[1]["occurrences"][0]["col"], 1);
    assert_eq!(files[1]["occurrences"][0]["byte"], DOC2.find("沈青禾").unwrap());

    let old = terms[1]["files"].as_array().unwrap();
    assert_eq!(old.len(), 2);
    assert_eq!(old[0]["rel"], "第一卷/第一章.md");
    assert_eq!(old[0]["occurrences"][0]["line"], 4);
    assert_eq!(old[0]["occurrences"][0]["byte"], DOC1.find("旧桥").unwrap());
    assert_eq!(old[1]["rel"], "第一卷/第二章.md");
    assert_eq!(old[1]["occurrences"][0]["line"], 3);
    assert_eq!(old[1]["occurrences"][0]["col"], 4, "雨里的旧桥：旧是第 4 个字符");
    assert_eq!(old[1]["occurrences"][0]["byte"], DOC2.find("旧桥").unwrap());

    // 临时 --term：只查指定的词、不改词表；可重复、去重
    let out = run_in(&dir, &["mentions.find", "--term", "旧桥", "--term", " 旧桥 ", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(d["terms_source"], "flag");
    assert_eq!(d["terms"].as_array().unwrap().len(), 1);
    assert_eq!(d["terms"][0]["term"], "旧桥");
    assert_eq!(d["terms"][0]["total"], 2);
    assert_eq!(strings(&read_mentions_file(&dir)["terms"]), vec!["沈青禾", "旧桥", "没出现的词"]);

    // 临时查一个不在词表里的词：零命中仍出现
    let d = ok_data(&run_in(&dir, &["mentions.find", "--term", "阿蘅", "--json"]));
    assert_eq!(d["terms"][0]["term"], "阿蘅");
    assert_eq!(d["terms"][0]["total"], 0);
    assert_eq!(d["total"], 0);

    // --count-only：只回每词总数与文件数
    let out = run_in(&dir, &["mentions.find", "--count-only", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(d["count_only"], true);
    assert_eq!(d["total"], 5);
    assert_eq!(d["terms"][0]["term"], "沈青禾");
    assert_eq!(d["terms"][0]["total"], 3);
    assert_eq!(d["terms"][0]["files"], 2);
    assert!(d["terms"][0].get("occurrences").is_none());
    assert_eq!(d["terms"][2]["total"], 0);
    assert_eq!(d["terms"][2]["files"], 0);

    // 拉丁大小写：默认区分；--ignore-case 只折叠 ASCII
    let d = ok_data(&run_in(&dir, &["mentions.find", "--term", "Mira", "--json"]));
    assert_eq!(d["terms"][0]["total"], 1);
    assert_eq!(d["terms"][0]["files"][0]["rel"], "notes.txt");
    assert_eq!(d["terms"][0]["files"][0]["occurrences"][0]["byte"], NOTES.find("Mira").unwrap());
    let out = run_in(&dir, &["mentions.find", "--term", "Mira", "--ignore-case", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(d["ignore_case"], true);
    assert_eq!(d["terms"][0]["total"], 3);
    let bytes: Vec<u64> = d["terms"][0]["files"][0]["occurrences"].as_array().unwrap().iter().map(|o| o["byte"].as_u64().unwrap()).collect();
    assert_eq!(bytes, vec![NOTES.find("Mira").unwrap() as u64, NOTES.find("mira").unwrap() as u64, NOTES.find("MIRA").unwrap() as u64]);
    let sn = &d["terms"][0]["files"][0]["occurrences"][1]["snippet"];
    let text = sn["text"].as_str().unwrap();
    let hit = sn["hit_start"].as_u64().unwrap() as usize;
    assert_eq!(&text[hit..hit + 4], "mira", "片段保留原文大小写");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn find_human_output_groups_by_term_and_file() {
    let dir = fixture("human");
    let out = run_in(&dir, &["mentions.terms", "--add", "沈青禾", "--add", "旧桥", "--add", "没出现的词", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&dir, &["mentions.find"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let h = stdout(&out);
    assert!(h.contains("沈青禾  共 3 处（2 篇）"), "{h}");
    assert!(h.contains("第一卷/第一章.md  第一章  2 处"), "{h}");
    assert!(h.contains("第一卷/第二章.md  第二章  1 处"), "{h}");
    assert!(h.contains("第 3 行第 1 列"), "{h}");
    assert!(h.contains("推开门"), "{h}");
    assert!(h.contains("旧桥  共 2 处（2 篇）"), "{h}");
    assert!(h.contains("没出现的词  共 0 处（0 篇）"), "{h}");
    assert!(h.contains("（没有命中）"), "{h}");
    assert!(h.contains("合计 5 处 · 扫了 4 篇"), "{h}");
    // 不在词表里的词不会出现
    assert!(!h.contains("Mira"), "{h}");

    // 只查一个词：按词分组只剩它
    let h = stdout(&run_in(&dir, &["mentions.find", "--term", "旧桥"]));
    assert!(h.contains("旧桥  共 2 处"), "{h}");
    assert!(!h.contains("沈青禾  共"), "{h}");

    // --count-only 人读：一行一个词 + 合计
    let h = stdout(&run_in(&dir, &["mentions.find", "--count-only"]));
    assert!(h.contains("沈青禾  3 处"), "{h}");
    assert!(h.contains("旧桥  2 处"), "{h}");
    assert!(h.contains("没出现的词  0 处"), "{h}");
    assert!(h.contains("合计 5 处"), "{h}");
    assert!(!h.contains("第一卷/第一章.md"), "{h}");

    // 空词表：不扫盘、给下一步、退出码 0
    let empty = new_project("human-empty");
    let out = run_in(&empty, &["mentions.find"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(stdout(&out).contains("词表是空的") && stdout(&out).contains("--add"), "{}", stdout(&out));
    let d = ok_data(&run_in(&empty, &["mentions.find", "--json"]));
    assert_eq!(d["total"], 0);
    assert_eq!(d["docs_scanned"], 0, "空词表不读正文");
    let _ = std::fs::remove_dir_all(&empty);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 退出码 / 帮助

#[test]
fn find_rejects_bad_terms_with_exit_1_and_non_project_with_exit_2() {
    let dir = fixture("codes");
    for bad in [vec!["mentions.find", "--term", "", "--json"], vec!["mentions.find", "--term", "   ", "--json"], vec!["mentions.find", "--term", "坏\n词", "--json"]] {
        let out = run_in(&dir, &bad);
        assert_eq!(code(&out), 1, "坏词应退出码 1: {bad:?} / {}", stdout(&out));
        let env = envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(env["code"], 1);
        assert!(env["message"].as_str().unwrap().contains("不合法"), "{env}");
    }
    let long = "长".repeat(65);
    let out = run_in(&dir, &["mentions.find", "--term", &long, "--json"]);
    assert_eq!(code(&out), 1, "超长词应退出码 1");
    assert!(envelope(&out)["message"].as_str().unwrap().contains("太长"));
    let out = run_in(&dir, &["mentions.find", "--term", "坏\n词"]);
    assert_eq!(code(&out), 1);
    assert!(stderr(&out).contains("不合法"), "{}", stderr(&out));

    // 非工程：空目录里跑 → 退出码 2（find 与 terms 都是）
    let empty = tmpdir("not-a-project");
    for cmd in [vec!["mentions.find", "--json"], vec!["mentions.terms", "--json"], vec!["mentions.find"], vec!["mentions.terms", "--add", "沈青禾"]] {
        let out = run_in(&empty, &cmd);
        assert_eq!(code(&out), 2, "非工程应退出码 2: {cmd:?} / stdout {} / stderr {}", stdout(&out), stderr(&out));
    }
    let out = run_in(&empty, &["mentions.find", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 2);
    assert!(env["message"].as_str().unwrap().contains("不是 orditex 工程"), "{env}");
    let out = run_in(&empty, &["mentions.terms"]);
    assert!(stderr(&out).contains("不是 orditex 工程"), "{}", stderr(&out));
    // 非工程目录里没有偷偷建出 .orditex
    assert!(!empty.join(".orditex").exists(), "非工程不应被写入任何东西");

    // --dir 从别处指到工程：可用
    let proj_str = dir.to_string_lossy().to_string();
    let out = run_in(&empty, &["mentions.terms", "--dir", &proj_str, "--add", "沈青禾", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = run_in(&empty, &["mentions.find", "--dir", &proj_str, "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let d = ok_data(&out);
    assert_eq!(d["total"], 3);
    assert_eq!(d["terms"][0]["term"], "沈青禾");
    assert!(d["root"].as_str().unwrap().len() > 0);

    // 在工程子目录里跑也能往上找到工程根
    let sub = dir.join("第一卷");
    let out = run_in(&sub, &["mentions.find", "--term", "旧桥", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(ok_data(&out)["total"], 2);

    let _ = std::fs::remove_dir_all(&empty);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn help_covers_both_mentions_commands_and_json_stays_one_envelope() {
    for (args, needles) in [
        (vec!["mentions.find", "--help"], vec!["mentions.find", "用法", "--term", "--count-only", "--ignore-case", "--json", "mentions.json"]),
        (vec!["mentions.terms", "--help"], vec!["mentions.terms", "用法", "--add", "--remove", "--set", "--json", "mentions.json"]),
        (vec!["help", "mentions.find"], vec!["mentions.find", "用法", "--term"]),
        (vec!["help", "mentions.terms"], vec!["mentions.terms", "用法", "--add"]),
    ] {
        let out = run_in(&tmpdir("help"), &args);
        assert_eq!(code(&out), 0, "{args:?}: {}", stderr(&out));
        let h = stdout(&out);
        for n in &needles {
            assert!(h.contains(n), "帮助里缺 {n:?}: {h}");
        }
        assert!(h.contains("退出码"), "帮助应写清退出码: {h}");
    }
    // 未注册的 mentions.* 仍走「命令不存在」
    let out = run_in(&tmpdir("help"), &["mentions.nope"]);
    assert_ne!(code(&out), 0);

    // --json 时 stdout 只有一行信封（诊断不混进 stdout）
    let dir = fixture("jsonpure");
    let out = run_in(&dir, &["mentions.terms", "--add", "沈青禾", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let so = stdout(&out);
    assert_eq!(so.lines().count(), 1, "stdout 应只有一行信封: {so:?}");
    let _: Value = serde_json::from_str(so.trim()).expect("信封是合法 JSON");
    let out = run_in(&dir, &["mentions.find", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let so = stdout(&out);
    assert_eq!(so.lines().count(), 1, "stdout 应只有一行信封: {so:?}");
    let _ = std::fs::remove_dir_all(&dir);
}