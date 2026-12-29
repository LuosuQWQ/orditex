//! F-25 CLI 集成测试：直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封、人读输出与磁盘副作用。
//! 覆盖：stats.show / stats.goal / stats.record 的口径、校验、跨日、损坏回退与帮助路由。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");
const D1: &str = "2026-12-15";
const D2: &str = "2026-12-16";

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f25-cli-test");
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
    let out = run_in(&dir, &["proj.new", ".", "--title", "F25 CLI 测试"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn stats_path(dir: &Path) -> PathBuf {
    dir.join(".orditex").join("stats.json")
}

/// 两章 + 一篇空稿的工程（manifest 登记顺序：按路径排序）。
fn project_with_docs(tag: &str) -> PathBuf {
    let dir = new_project(tag);
    write_file(&dir, "第一章.md", "# 第一章\n\n雨夜重逢。\n");
    write_file(&dir, "第二章.md", "# 第二章\n\n她没认出他。\n");
    write_file(&dir, "空白.md", "");
    write_file(&dir, "第一卷/序.md", "# 序\n\n海风很咸。\n");
    sync(&dir);
    dir
}

fn chapter_rels(env: &Value) -> Vec<String> {
    env["data"]["chapters"]
        .as_array()
        .expect("chapters 应是数组")
        .iter()
        .map(|c| c["rel"].as_str().unwrap_or("").to_string())
        .collect()
}

// ---------------------------------------------------------------- stats.show / stats.record

#[test]
fn empty_project_then_records_then_show_json_and_human() {
    let dir = project_with_docs("show");
    let doc_before = std::fs::read(dir.join("第一章.md")).unwrap();
    let manifest_before = std::fs::read(dir.join(".orditex").join("project.json")).unwrap();

    // 空工程：退出码 0，不创建 stats.json，不崩
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let d = &env["data"];
    assert_eq!(d["day"], D1);
    assert_eq!(d["today_words"], 0);
    assert_eq!(d["daily_goal"], 0);
    assert_eq!(d["session_words"], 0);
    assert_eq!(d["current_rel"], Value::Null);
    assert_eq!(d["damaged"], false);
    assert_eq!(d["goals"], serde_json::json!({"daily":0,"session":0,"chapter":0}));
    assert!(!stats_path(&dir).exists(), "只读的 stats.show 不该创建文件");
    let rels = chapter_rels(&env);
    assert_eq!(rels.len(), 4, "逐章表要列出 manifest 里全部正文文档：{rels:?}");
    for want in ["第一章.md", "第二章.md", "空白.md", "第一卷/序.md"] {
        assert!(rels.contains(&want.to_string()), "逐章表缺 {want}: {rels:?}");
    }
    // 顺序 = manifest 里 roots 的树序（不是 docs 缓存的字典序，也不是按字数排序）
    let manifest: Value = serde_json::from_slice(&std::fs::read(dir.join(".orditex").join("project.json")).unwrap()).unwrap();
    fn walk(v: &Value, out: &mut Vec<String>) {
        for n in v.as_array().unwrap() {
            if n["kind"] == "doc" || n["kind"].is_null() {
                out.push(n["path"].as_str().unwrap().to_string());
            }
            if let Some(ch) = n["children"].as_array() {
                walk(&Value::Array(ch.clone()), out);
            }
        }
    }
    let mut want: Vec<String> = Vec::new();
    walk(&manifest["roots"], &mut want);
    assert_eq!(rels, want, "逐章表必须按 manifest 的树序");
    assert_eq!(rels.len(), 4);
    // 登记时有内容的文档用 manifest 字数兜底；空稿为未知
    let blank = d["chapters"].as_array().unwrap().iter().find(|c| c["rel"] == "空白.md").unwrap();
    assert_eq!(blank["words"], Value::Null);
    assert_eq!(blank["source"], "none");
    let first = d["chapters"].as_array().unwrap().iter().find(|c| c["rel"] == "第一章.md").unwrap();
    assert_eq!(first["source"], "manifest");
    assert!(first["words"].as_u64().unwrap() > 0);

    // 人读
    let out = run_in(&dir, &["stats.show", "--day", D1]);
    assert_eq!(code(&out), 0);
    let h = stdout(&out);
    assert!(h.contains("今日已写  0 字（未设日目标）"), "{h}");
    assert!(h.contains("本次会话  0 字"), "{h}");
    assert!(h.contains("按章字数（4 篇"), "{h}");
    assert!(h.contains("第一章.md"), "{h}");

    // stats.record：第一次 = 基线
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "100", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["baseline"], true);
    assert_eq!(d["delta"], 0);
    assert_eq!(d["today_words"], 0);
    assert_eq!(d["session_words"], 0, "命令行不累计会话");
    assert_eq!(d["saved"], true);
    assert!(stats_path(&dir).is_file(), "基线应落盘到 .orditex/stats.json");
    let on_disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(on_disk["version"], 1);
    assert_eq!(on_disk["docs"]["第一章.md"]["words"], 100);
    assert!(on_disk["docs"]["第一章.md"]["updated"].as_str().unwrap().ends_with('Z'));
    assert!(on_disk["days"].as_object().unwrap().is_empty(), "基线不算今日已写");

    // 增长 → 正增量计入当天
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "160", "--day", D1, "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["baseline"], false);
    assert_eq!(env["data"]["delta"], 60);
    assert_eq!(env["data"]["today_words"], 60);
    // 同字数不重复计、不写盘
    let before = std::fs::read(stats_path(&dir)).unwrap();
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "160", "--day", D1, "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["delta"], 0);
    assert_eq!(env["data"]["saved"], false);
    assert_eq!(env["data"]["today_words"], 60);
    assert_eq!(before, std::fs::read(stats_path(&dir)).unwrap(), "没变化不写盘");

    // 另一篇基线（用反斜杠写法：同一篇）
    let out = run_in(&dir, &["stats.record", "--rel", "第一卷\\序.md", "--words", "40", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["baseline"], true);
    assert_eq!(env["data"]["rel"], "第一卷/序.md", "相对路径要规范成 / 分隔");
    assert_eq!(env["data"]["today_words"], 60, "基线不加今日");

    // 人读的 record 输出
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "175", "--day", D1]);
    assert_eq!(code(&out), 0);
    let h = stdout(&out);
    assert!(h.contains("delta +15"), "{h}");
    assert!(h.contains("今日已写 75 字"), "{h}");

    // show：数字对得上
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["today_words"], 75);
    assert_eq!(d["session_words"], 0);
    assert_eq!(d["current_chapter_words"], 175);
    assert_eq!(d["current_rel"], "第一章.md", "最近一次上报的是第一章");
    assert_eq!(d["chapter_goal"], 0);
    let chapters = d["chapters"].as_array().unwrap();
    let c1 = chapters.iter().find(|c| c["rel"] == "第一章.md").unwrap();
    assert_eq!(c1["words"], 175);
    assert_eq!(c1["source"], "stats");
    assert_eq!(c1["title"], "第一章");
    let p0 = chapters.iter().find(|c| c["rel"] == "第一卷/序.md").unwrap();
    assert_eq!(p0["words"], 40, "docs 缓存的字数优先于 manifest 登记时的字数");
    assert_eq!(p0["source"], "stats");

    // 另一天：今日归零，但章节字数仍来自 docs 缓存
    let out = run_in(&dir, &["stats.show", "--day", D2, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["today_words"], 0);
    assert_eq!(d["current_chapter_words"], 175);

    // 删字：负增量从今日已写里扣除（饱和到 0，不出现负的今日字数）；基线降到当前字数。
    // 这是 v0.1.2 起的行为（fix(stats): deletions subtract from today and session word totals with saturating floor）。
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "150", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["delta"], -25);
    assert_eq!(d["today_words"], 50, "删字从今日已写里扣 25：75 -> 50");
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["today_words"], 50);
    assert_eq!(d["current_chapter_words"], 150);
    // 从新基线再写回去：净增量再计一次，今日已写随之回升。
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "160", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["delta"], 10);
    assert_eq!(d["today_words"], 60);

    // 统计是派生数据：源稿与 manifest 一字未动
    assert_eq!(doc_before, std::fs::read(dir.join("第一章.md")).unwrap());
    assert_eq!(manifest_before, std::fs::read(dir.join(".orditex").join("project.json")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn records_bucket_by_day() {
    let dir = project_with_docs("days");
    let rec = |words: &str, day: &str| -> Value {
        let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", words, "--day", day, "--json"]);
        assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
        envelope(&out)["data"].clone()
    };
    let d = rec("100", D1);
    assert_eq!(d["delta"], 0);
    let d = rec("150", D1);
    assert_eq!(d["delta"], 50);
    assert_eq!(d["today_words"], 50);
    let d = rec("180", D2);
    assert_eq!(d["delta"], 30);
    assert_eq!(d["today_words"], 30, "第二天的桶只算第二天的增量");
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["today_words"], 50, "昨天的桶不被今天改动");
    assert_eq!(d["current_chapter_words"], 180);
    let out = run_in(&dir, &["stats.show", "--day", "2026-12-17", "--json"]);
    assert_eq!(envelope(&out)["data"]["today_words"], 0);
    let on_disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(on_disk["days"][D1]["words"], 50);
    assert_eq!(on_disk["days"][D2]["words"], 30);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- stats.goal

#[test]
fn goal_sets_partially_updates_clears_and_reports_unchanged() {
    let dir = project_with_docs("goal");
    let doc_before = std::fs::read(dir.join("第一章.md")).unwrap();
    let manifest_before = std::fs::read(dir.join(".orditex").join("project.json")).unwrap();

    let out = run_in(&dir, &["stats.goal", "--daily", "1000", "--session", "300", "--chapter", "2500", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["changed"], true);
    assert_eq!(env["data"]["saved"], true);
    assert_eq!(env["data"]["goals"], serde_json::json!({"daily":1000,"session":300,"chapter":2500}));
    assert!(stats_path(&dir).is_file());
    let disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(disk["goals"]["daily"], 1000);
    assert_eq!(disk["goals"]["session"], 300);
    assert_eq!(disk["goals"]["chapter"], 2500);

    // show 读回目标
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["daily_goal"], 1000);
    assert_eq!(d["session_goal"], 300);
    assert_eq!(d["chapter_goal"], 2500);
    assert_eq!(d["daily_met"], false);
    let out = run_in(&dir, &["stats.show", "--day", D1]);
    let h = stdout(&out);
    assert!(h.contains("今日已写  0 / 1000 字（还差 1000 字）"), "{h}");
    assert!(h.contains("本次会话  0 / 300 字"), "{h}");
    assert!(h.contains("目标      日 1000 字 · 本次 300 字 · 章节 2500 字"), "{h}");

    // 只给 --chapter：其余两项保持原值
    let out = run_in(&dir, &["stats.goal", "--chapter", "3000", "--json"]);
    let env = envelope(&out);
    assert_eq!(env["data"]["changed"], true);
    assert_eq!(env["data"]["goals"], serde_json::json!({"daily":1000,"session":300,"chapter":3000}));
    assert_eq!(env["data"]["before"]["daily"], 1000);

    // 目标没变：不写盘、changed=false
    let before = std::fs::read(stats_path(&dir)).unwrap();
    let out = run_in(&dir, &["stats.goal", "--daily", "1000", "--json"]);
    assert_eq!(code(&out), 0);
    let env = envelope(&out);
    assert_eq!(env["data"]["changed"], false);
    assert_eq!(env["data"]["saved"], false);
    assert_eq!(before, std::fs::read(stats_path(&dir)).unwrap(), "目标没变不该写盘");
    let out = run_in(&dir, &["stats.goal", "--daily", "1000"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("目标没有变化"), "{}", stdout(&out));

    // 0 = 清除该目标，其余保留
    let out = run_in(&dir, &["stats.goal", "--daily", "0", "--json"]);
    assert_eq!(code(&out), 0);
    let env = envelope(&out);
    assert_eq!(env["data"]["changed"], true);
    assert_eq!(env["data"]["goals"], serde_json::json!({"daily":0,"session":300,"chapter":3000}));
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!((d["daily_goal"].as_u64(), d["session_goal"].as_u64(), d["chapter_goal"].as_u64()), (Some(0), Some(300), Some(3000)));
    let out = run_in(&dir, &["stats.goal", "--session", "0", "--chapter", "0"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("已保存目标"), "{}", stdout(&out));
    let disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(disk["goals"], serde_json::json!({"daily":0,"session":0,"chapter":0}));

    // 源稿 / manifest 不动
    assert_eq!(doc_before, std::fs::read(dir.join("第一章.md")).unwrap());
    assert_eq!(manifest_before, std::fs::read(dir.join(".orditex").join("project.json")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn goal_rejects_bad_values_without_writing_a_byte() {
    let dir = project_with_docs("badgoal");
    let out = run_in(&dir, &["stats.goal", "--daily", "1000", "--json"]);
    assert_eq!(code(&out), 0);
    let good = std::fs::read(stats_path(&dir)).unwrap();
    let cases: &[(&[&str], &str)] = &[
        (&["stats.goal", "--daily", "-5", "--json"], "负数"),
        (&["stats.goal", "--session", "-1", "--json"], "负数"),
        (&["stats.goal", "--daily", "100", "--chapter", "-3", "--json"], "一个非法就整体拒绝（--daily 也不写）"),
        (&["stats.goal", "--daily", "abc", "--json"], "非整数"),
        (&["stats.goal", "--chapter", "1.5", "--json"], "小数"),
        (&["stats.goal", "--daily", "", "--json"], "空串"),
        (&["stats.goal", "--daily", "99999999999999999999", "--json"], "溢出 i64"),
        (&["stats.goal", "--daily", "4294967296", "--json"], "超出 u32"),
        (&["stats.goal", "--daily", "--json"], "缺值"),
        (&["stats.goal", "--json"], "一项都不给"),
        (&["stats.goal", "--json"], "无参数"),
    ];
    for (args, why) in cases {
        let out = run_in(&dir, args);
        assert_eq!(code(&out), 1, "{why}: {:?} / {}", args, stdout(&out));
        let env = envelope(&out);
        assert_eq!(env["ok"], false, "{why}: {env}");
        assert_eq!(env["code"], 1, "{why}: {env}");
        assert_eq!(good, std::fs::read(stats_path(&dir)).unwrap(), "{why}: 非法输入不该改动 stats.json");
    }
    // 人读的错误也要说清楚
    let out = run_in(&dir, &["stats.goal", "--daily", "-5"]);
    assert_eq!(code(&out), 1);
    assert!(stderr(&out).contains("不能是负数") || stdout(&out).contains("不能是负数"), "{} / {}", stdout(&out), stderr(&out));
    // 恢复正常
    let out = run_in(&dir, &["stats.goal", "--daily", "1200"]);
    assert_eq!(code(&out), 0);
    let disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(disk["goals"]["daily"], 1200);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- stats.record 校验 / 损坏 / 边界

#[test]
fn record_rejects_bad_input_and_buckets_only_real_days() {
    let dir = project_with_docs("badrec");
    let cases: &[(&[&str], &str)] = &[
        (&["stats.record", "--rel", "第一章.md", "--words", "-1", "--day", D1, "--json"], "负字数"),
        (&["stats.record", "--rel", "第一章.md", "--words", "abc", "--day", D1, "--json"], "非整数"),
        (&["stats.record", "--rel", "第一章.md", "--words", "4294967296", "--day", D1, "--json"], "溢出 u32"),
        (&["stats.record", "--words", "10", "--day", D1, "--json"], "缺 --rel"),
        (&["stats.record", "--rel", "", "--words", "10", "--day", D1, "--json"], "空 --rel"),
        (&["stats.record", "--rel", "第一章.md", "--day", D1, "--json"], "缺 --words"),
        (&["stats.record", "--rel", "第一章.md", "--words", "10", "--day", "2026-13-01", "--json"], "月份非法"),
        (&["stats.record", "--rel", "第一章.md", "--words", "10", "--day", "2026-02-30", "--json"], "不存在的日期"),
        (&["stats.record", "--rel", "第一章.md", "--words", "10", "--day", "2026-2-3", "--json"], "格式不对"),
        (&["stats.record", "--rel", "第一章.md", "--words", "10", "--day", "not-a-day", "--json"], "乱写日期"),
        (&["stats.record", "--rel", "../逃出.md", "--words", "10", "--day", D1, "--json"], "越界路径"),
    ];
    for (args, why) in cases {
        let out = run_in(&dir, args);
        assert_eq!(code(&out), 1, "{why}: {:?} / {} / {}", args, stdout(&out), stderr(&out));
        let env = envelope(&out);
        assert_eq!(env["ok"], false, "{why}: {env}");
        assert!(!stats_path(&dir).exists(), "{why}: 非法输入不该创建 stats.json");
    }
    // 合法日期（含闰日）都能记
    for day in ["2024-02-29", "2026-02-28", "2026-12-31"] {
        let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "5", "--day", day, "--json"]);
        assert_eq!(code(&out), 0, "{day}: {} / {}", stdout(&out), stderr(&out));
        assert_eq!(envelope(&out)["data"]["day"], day);
    }
    // 缺省 --day = 本机本地日期（形如 YYYY-MM-DD），不写死具体哪一天
    let out = run_in(&dir, &["stats.record", "--rel", "第二章.md", "--words", "9", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let day = envelope(&out)["data"]["day"].as_str().unwrap().to_string();
    assert_eq!(day.len(), 10, "{day}");
    assert_eq!(&day[4..5], "-");
    assert_eq!(&day[7..8], "-");
    assert!(day.chars().all(|c| c.is_ascii_digit() || c == '-'), "{day}");
    let out = run_in(&dir, &["stats.show", "--day", &day, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["current_rel"], "第二章.md");
    assert_eq!(d["current_chapter_words"], 9);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_stats_json_falls_back_to_empty_and_goal_save_rebuilds_it() {
    let dir = project_with_docs("damaged");
    std::fs::write(stats_path(&dir), b"{ not json at all").unwrap();
    // show 不崩、退出码 0、按空统计显示
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["damaged"], true);
    assert_eq!(d["today_words"], 0);
    assert_eq!(d["daily_goal"], 0);
    assert_eq!(d["chapters"].as_array().unwrap().len(), 4, "逐章表仍从 manifest 来");
    let out = run_in(&dir, &["stats.show", "--day", D1]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("读不出来"), "{}", stdout(&out));
    assert_eq!(std::fs::read(stats_path(&dir)).unwrap(), b"{ not json at all", "只读的 show 不改坏文件");

    // 下一次保存（stats.goal）重建一份干净的
    let out = run_in(&dir, &["stats.goal", "--daily", "800", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let disk: Value = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
    assert_eq!(disk["version"], 1);
    assert_eq!(disk["goals"]["daily"], 800);
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["damaged"], false);
    assert_eq!(d["daily_goal"], 800);

    // stats.record 也能从损坏里重建
    std::fs::write(stats_path(&dir), b"[]").unwrap();
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "10", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    assert_eq!(envelope(&out)["data"]["damaged"], false);

    // 删掉 stats.json：回到零，再写一次就重建
    std::fs::remove_file(stats_path(&dir)).unwrap();
    let out = run_in(&dir, &["stats.show", "--day", D1, "--json"]);
    let d = &envelope(&out)["data"];
    assert_eq!(d["damaged"], false);
    assert_eq!(d["today_words"], 0);
    assert_eq!(d["daily_goal"], 0);
    let out = run_in(&dir, &["stats.record", "--rel", "第一章.md", "--words", "30", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0);
    assert!(stats_path(&dir).is_file(), "删掉后下一次记录应重建文件");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 帮助 / 路由 / 工程外

#[test]
fn stats_commands_have_help_and_clear_errors() {
    let dir = tmpdir("help");
    let out = run_in(&dir, &["--help"]);
    assert_eq!(code(&out), 0);
    let text = stdout(&out);
    assert!(text.contains("42"), "原有 42 条命令表说明应保留");
    assert!(text.contains("trash.list") && text.contains("compile"), "别人的表外命令不能被挤掉");
    for c in ["stats.show", "stats.goal", "stats.record"] {
        assert!(text.contains(c), "全局帮助缺表外命令 {c}");
        let out = run_in(&dir, &[c, "--help"]);
        assert_eq!(code(&out), 0, "{c} --help 退出码不对: {}", stderr(&out));
        let h = stdout(&out);
        assert!(h.contains(c), "{c} 帮助没写命令名: {h}");
        assert!(h.contains("用法："), "{c} 帮助没写用法");
    }
    let out = run_in(&dir, &["help", "stats.show"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("--day"), "{}", stdout(&out));
    let out = run_in(&dir, &["help", "stats.goal"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("--daily") && stdout(&out).contains("--chapter"), "{}", stdout(&out));
    let out = run_in(&dir, &["help", "stats.record"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("--rel") && stdout(&out).contains("--words"), "{}", stdout(&out));
    // 下划线写法也认
    let out = run_in(&dir, &["stats_show", "--help"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("stats.show"), "{}", stdout(&out));
    let out = run_in(&dir, &["stats_goal", "--help"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains("stats.goal"), "{}", stdout(&out));

    // 不在工程里：明确 not_found(2)，不创建任何东西
    for args in [
        vec!["stats.show", "--json"],
        vec!["stats.goal", "--daily", "100", "--json"],
        vec!["stats.record", "--rel", "a.md", "--words", "1", "--json"],
    ] {
        let out = run_in(&dir, &args);
        assert_eq!(code(&out), 2, "{args:?}: {} / {}", stdout(&out), stderr(&out));
        assert_eq!(envelope(&out)["slug"], "not_found");
        assert!(!dir.join(".orditex").join("stats.json").exists(), "{args:?}: 非工程不写盘");
    }

    // 命令表（commands）不因表外命令而变：stats.* 不进 42 条
    let proj = project_with_docs("route");
    let out = run_in(&proj, &["commands", "--json"]);
    assert_eq!(code(&out), 0);
    let env = envelope(&out);
    let cmds = env["data"]["commands"].as_array().unwrap();
    assert!(cmds.iter().all(|c| !c["id"].as_str().unwrap().starts_with("stats.")), "stats.* 不该进命令表");

    // --dir 指向工程：在任意当前目录都能操作
    let out = run_in(&dir, &["stats.goal", "--dir", proj.to_str().unwrap(), "--daily", "777", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["data"]["goals"]["daily"], 777);
    let out = run_in(&dir, &["stats.record", "--dir", proj.to_str().unwrap(), "--rel", "第一章.md", "--words", "20", "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["data"]["delta"], 0);
    let out = run_in(&dir, &["stats.show", "--dir", proj.to_str().unwrap(), "--day", D1, "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let d = &envelope(&out)["data"];
    assert_eq!(d["daily_goal"], 777);
    assert_eq!(d["current_chapter_words"], 20);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&proj);
}