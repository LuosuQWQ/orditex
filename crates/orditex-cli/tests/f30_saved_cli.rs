//! F-30 CLI 集成测试：`saved.*` / `saved.favorite.*`（保存的搜索与收藏文档）。
//! 直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封、人读输出与磁盘副作用（与 GUI 同一份 .orditex 文件）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

const CH1: &str = "沈青禾走过旧桥。\n桥下有人喊：旧桥塌了。\nOld Bridge is old.\n";
const CH2: &str = "旧桥还在。\nanother old bridge\n";
const NOTES: &str = "a+b (notes) and a.*b here.\n";

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f30-cli-test");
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

fn ok_data(out: &Output) -> Value {
    assert_eq!(code(out), 0, "应成功: stdout={:?} stderr={:?}", stdout(out), stderr(out));
    let env = envelope(out);
    assert_eq!(env["ok"], true, "应成功: {env}");
    assert_eq!(env["code"], 0);
    env["data"].clone()
}

fn fail_env(out: &Output, want_code: i32) -> Value {
    assert_eq!(code(out), want_code, "退出码应为 {want_code}: stdout={:?} stderr={:?}", stdout(out), stderr(out));
    let env = envelope(out);
    assert_eq!(env["ok"], false, "应是失败信封: {env}");
    assert_eq!(env["code"], want_code, "{env}");
    env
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
    let out = run_in(&dir, &["proj.new", ".", "--title", "F30 CLI 测试工程"]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn fixture(tag: &str) -> PathBuf {
    let dir = new_project(tag);
    write_file(&dir, "第一卷/第一章.md", CH1);
    write_file(&dir, "第一卷/第二章.md", CH2);
    write_file(&dir, "notes.md", NOTES);
    sync(&dir);
    dir
}

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("读不出 {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{} 不是合法 JSON（{e}）: {raw}", path.display()))
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).collect()
}

// ============================================================ 帮助 / 别名 / 契约表不动

#[test]
fn help_aliases_and_command_table_untouched() {
    let tmp = tmpdir("help");
    for (cmd, needle) in [
        ("saved", "保存的搜索与收藏文档"),
        ("saved.list", "列出保存的搜索"),
        ("saved.add", "新建保存的搜索"),
        ("saved.remove", "删除保存的搜索"),
        ("saved.rename", "重命名保存的搜索"),
        ("saved.run", "运行保存的搜索"),
        ("saved.favorite.list", "列出收藏文档"),
        ("saved.favorite.add", "收藏文档 / Add a favorite document"),
        ("saved.favorite.remove", "取消收藏 / Remove a favorite"),
        ("saved.favorite.toggle", "切换收藏状态"),
    ] {
        let out = run_in(&tmp, &["help", cmd]);
        assert_eq!(code(&out), 0, "help {cmd}: {}", stderr(&out));
        assert!(stdout(&out).contains(needle), "help {cmd} 缺关键词 {needle:?}：{}", stdout(&out));
        let out2 = run_in(&tmp, &[cmd, "--help"]);
        assert_eq!(code(&out2), 0, "{cmd} --help: {}", stderr(&out2));
        assert!(stdout(&out2).contains(needle), "{cmd} --help 缺关键词 {needle:?}：{}", stdout(&out2));
    }
    // 裸 saved = 组帮助，列出全部子命令；退出码 0
    let out = run_in(&tmp, &["saved"]);
    assert_eq!(code(&out), 0);
    let text = stdout(&out);
    for c in ["saved.list", "saved.add", "saved.remove", "saved.rename", "saved.run", "saved.favorite.list", "saved.favorite.add", "saved.favorite.remove", "saved.favorite.toggle"] {
        assert!(text.contains(c), "saved 帮助缺 {c}：{text}");
    }
    assert!(text.contains("退出码") && text.contains("saved-searches.json") && text.contains("favorites.json"));

    // 帮助里说明的下划线/复数别名都真的路由到同一命令（空工程上结果一致）
    let dir = fixture("alias");
    let base = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    for alias in ["saved_search_list", "saved.searches.list", "saved_search_list"] {
        let d = ok_data(&run_in(&dir, &[alias, "--json"]));
        assert_eq!(d["count"], base["count"]);
        assert_eq!(d["next_id"], 1);
    }
    let fav_base = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    for alias in ["saved_favorite_list", "saved.favorites.list", "saved.fav.list", "favorites.list", "favorite_list"] {
        let d = ok_data(&run_in(&dir, &[alias, "--json"]));
        assert_eq!(d["count"], fav_base["count"]);
        assert_eq!(d["favorites"], serde_json::json!([]));
    }
    // 下划线写法的写命令：saved_add 与 saved.favorite.add / saved.favorite.toggle
    let d = ok_data(&run_in(&dir, &["saved_add", "下划线", "旧桥", "--json"]));
    assert_eq!(d["id"], "ss-0001");
    let d = ok_data(&run_in(&dir, &["saved_favorite_add", "notes.md", "--json"]));
    assert_eq!(d["id"], "fav-0001");
    let d = ok_data(&run_in(&dir, &["saved.favorites.toggle", "notes.md", "--json"]));
    assert_eq!(d["favorited"], false);
    assert_eq!(d["count"], 0);

    // 未知 saved.* 子命令：not_found 退出码 2
    let out = run_in(&dir, &["saved.nope", "--json"]);
    let env = fail_env(&out, 2);
    assert!(env["message"].as_str().unwrap().contains("命令不存在"), "{env}");

    // 既有 42 条契约命令表不动；全局帮助里有 saved.* 也没有挤掉别人的表外命令
    let cmds = ok_data(&run_in(&dir, &["commands", "--json"]));
    assert_eq!(cmds["commands"].as_array().unwrap().len(), 42);
    let gh = stdout(&run_in(&dir, &["--help"]));
    assert!(gh.contains("saved.list / saved.add / saved.remove / saved.rename / saved.run"));
    assert!(gh.contains("saved.favorite.list / .add / .remove / .toggle"));
    for keep in ["trash.list", "compile", "stats.show", "archive.list"] {
        assert!(gh.contains(keep), "全局帮助缺既有表外命令 {keep}");
    }
    // 非工程目录：not_found 退出码 2（saved 与 saved.favorite 都是）
    let empty = tmpdir("not-a-project");
    for args in [vec!["saved.list", "--json"], vec!["saved.run", "ss-0001", "--json"], vec!["saved.favorite.list", "--json"], vec!["saved.favorite.toggle", "notes.md", "--json"]] {
        let out = run_in(&empty, &args);
        let env = fail_env(&out, 2);
        assert!(env["message"].as_str().unwrap().contains("不是 orditex 工程"), "{args:?}: {env}");
    }
}

// ============================================================ 保存的搜索：add / list / rename / remove round-trip

#[test]
fn saved_search_roundtrip_validate_conflict_and_persist() {
    let dir = fixture("search-roundtrip");
    let file = dir.join(".orditex/saved-searches.json");

    // 新工程：文件缺失 = 空，不建文件、不写盘
    let out = run_in(&dir, &["saved.list", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["count"], 0);
    assert_eq!(d["next_id"], 1);
    assert_eq!(d["sort"], "created");
    assert_eq!(d["searches"], serde_json::json!([]));
    assert_eq!(d["damaged"], false);
    assert_eq!(d["warnings"], serde_json::json!([]));
    assert!(!file.exists(), "只读 list 不应创建文件");
    let human = stdout(&run_in(&dir, &["saved.list"]));
    assert!(human.contains("保存的搜索  共 0 条") && human.contains("（空）"), "{human}");

    // 1) 位置参数 + Unicode 名称（首尾空白 trim；文本保留）+ 默认条件
    let out = run_in(&dir, &["saved.add", "  旧桥·伏笔 ", "旧桥", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0001");
    assert_eq!(d["name"], "旧桥·伏笔");
    assert_eq!(d["search"]["query"]["text"], "旧桥");
    assert_eq!(d["search"]["query"]["case_sensitive"], false);
    assert_eq!(d["search"]["query"]["whole_word"], false);
    assert_eq!(d["search"]["query"]["scope"], "Project");
    assert_eq!(d["search"]["query"]["limit"], 10000);
    assert_eq!(d["count"], 1);
    assert_eq!(d["damaged_at_load"], false);
    assert_eq!(d["repaired"], false);
    assert!(d["backup"].is_null());
    assert!(d["search"]["created_at_ms"].as_u64().unwrap() > 0);
    let human = stdout(&run_in(&dir, &["saved.add", "第二条人类可读", "新桥"]));
    assert!(human.contains("已保存搜索：ss-0002") && human.contains("第二条人类可读") && human.contains("「新桥」"), "{human}");

    // 2) 旗标：区分大小写 + 全词 + 单篇范围（工程内绝对路径自动换成相对）+ 上限
    let abs_ch2 = dir.join("第一卷").join("第二章.md");
    let abs_ch2_s = abs_ch2.to_string_lossy().to_string();
    let out = run_in(&dir, &["saved.add", "英文 Old", "Old", "--case-sensitive", "--whole-word", "--file", &abs_ch2_s, "--limit", "7", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0003");
    assert_eq!(d["search"]["query"]["case_sensitive"], true);
    assert_eq!(d["search"]["query"]["whole_word"], true);
    assert_eq!(d["search"]["query"]["scope"], serde_json::json!({"File": "第一卷/第二章.md"}));
    assert_eq!(d["search"]["query"]["limit"], 7);
    assert_eq!(d["count"], 3);

    // 3) 特殊字符原样保存（不解释成正则）；--name/--query 旗标形式与位置参数等价
    let out = run_in(&dir, &["saved.add", "Alpha 特殊", "a+b (notes)", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0004");
    assert_eq!(d["search"]["query"]["text"], "a+b (notes)");
    assert_eq!(d["search"]["query"]["limit"], 10000, "缺省上限是 DEFAULT_LIMIT");
    let out = run_in(&dir, &["saved.add", "--name", "旗标形式", "--query", "flag", "--json"]);
    let d = ok_data(&out);
    assert_eq!((d["id"].as_str().unwrap(), d["name"].as_str().unwrap()), ("ss-0005", "旗标形式"));
    assert_eq!(d["search"]["query"]["text"], "flag");
    let out = run_in(&dir, &["saved.add", "--name", "只给名字旗标", "位置里的query", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0006");
    assert_eq!(d["search"]["query"]["text"], "位置里的query");

    // 磁盘形状：与 GUI 同一份文件；UTF-8 中文原样；next_id 只增
    let v = read_json(&file);
    assert_eq!(v["version"], 1);
    assert_eq!(v["next_id"], 7);
    assert_eq!(ids(&v["searches"]), vec!["ss-0001", "ss-0002", "ss-0003", "ss-0004", "ss-0005", "ss-0006"]);
    assert_eq!(v["searches"][0]["name"], "旧桥·伏笔");
    let raw = fs::read_to_string(&file).unwrap();
    assert!(raw.contains("旧桥·伏笔") && raw.contains("Alpha 特殊"), "中文应原样写入: {raw}");
    assert_eq!(v["searches"][2]["query"]["scope"]["File"], "第一卷/第二章.md");

    // list：默认创建顺序；--sort name 按 trim+小写名称；缺省不写盘
    let before = fs::read(&file).unwrap();
    let d = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    assert_eq!(d["count"], 6);
    assert_eq!(ids(&d["searches"]), vec!["ss-0001", "ss-0002", "ss-0003", "ss-0004", "ss-0005", "ss-0006"]);
    let d = ok_data(&run_in(&dir, &["saved.list", "--sort", "name", "--json"]));
    assert_eq!(d["sort"], "name");
    let names: Vec<&str> = d["searches"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    let mut sorted = names.clone();
    sorted.sort_by_key(|n| n.trim().to_lowercase());
    assert_eq!(names, sorted, "名称排序应稳定：ASCII 小写在前，再按 Unicode 码点（旧 < 英）");
    assert_eq!(ids(&d["searches"]), vec!["ss-0004", "ss-0006", "ss-0005", "ss-0001", "ss-0002", "ss-0003"]);
    assert_eq!(fs::read(&file).unwrap(), before, "list 不能改盘");
    let bad = run_in(&dir, &["saved.list", "--sort", "nope", "--json"]);
    let env = fail_env(&bad, 1);
    assert!(env["message"].as_str().unwrap().contains("--sort"), "{env}");
    let human = stdout(&run_in(&dir, &["saved.list"]));
    assert!(human.contains("保存的搜索  共 6 条") && human.contains("ss-0003  英文 Old  「Old」"), "{human}");
    assert!(human.contains("区分大小写") && human.contains("全词") && human.contains("单篇：第一卷/第二章.md") && human.contains("上限=7"), "{human}");

    // 冲突：重名（trim + ASCII 大小写不敏感）→ 退出码 7；消息带已有 ID；不落盘
    let _before = fs::read(&file).unwrap();
    let out = run_in(&dir, &["saved.add", "  旧桥·伏笔 ", "别的查询", "--json"]);
    let env = fail_env(&out, 7);
    assert_eq!(env["slug"], "conflict");
    let msg = env["message"].as_str().unwrap();
    assert!(msg.contains("已经有同名") && msg.contains("旧桥·伏笔") && msg.contains("ss-0001"), "{msg}");
    let out = run_in(&dir, &["saved.add", "alpha 特殊", "别的查询", "--json"]);
    let env = fail_env(&out, 7);
    assert!(env["message"].as_str().unwrap().contains("已经有同名"), "{env}");
    // 重复条件（四个字段完全相同）→ 退出码 7；消息带已有名字
    let out = run_in(&dir, &["saved.add", "另一个名字", "旧桥", "--json"]);
    let env = fail_env(&out, 7);
    let msg = env["message"].as_str().unwrap();
    assert!(msg.contains("同样的搜索条件") && msg.contains("旧桥·伏笔"), "{msg}");
    // 条件任一字段不同 → 允许（case-sensitive 不同）
    let d = ok_data(&run_in(&dir, &["saved.add", "旧桥区分大小写", "旧桥", "--case-sensitive", "--json"]));
    assert_eq!(d["id"], "ss-0007");
    let _before = fs::read(&file).unwrap();

    let human_err = run_in(&dir, &["saved.add", "旧桥·伏笔", "还有一个"]);
    assert_eq!(code(&human_err), 7);
    assert!(stderr(&human_err).contains("错误[7 conflict]"), "stderr={}", stderr(&human_err));
    assert!(stderr(&human_err).contains("已经有同名"), "stderr={}", stderr(&human_err));

    // 校验：全部由领域层负责 → 退出码 1，消息是领域人话，条数不变
    let long_name = "名".repeat(81);
    let cases: Vec<Vec<String>> = vec![
        vec!["saved.add".into(), "--name=".into(), "旧桥".into()], // 空名称（--name= 显式空值；Windows 上 Rust Command 传空位置参数会被壳层吃成引号）
        vec!["saved.add".into(), "   ".into(), "旧桥".into()],
        vec!["saved.add".into(), "坏\n名字".into(), "旧桥".into()],
        vec!["saved.add".into(), long_name,
             "旧桥".into()],
        vec!["saved.add".into(), "合法名".into(), "   ".into()],
        vec!["saved.add".into(), "合法名".into(), "a\nb".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--limit".into(), "1000001".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--limit".into(), "abc".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--file".into(), "../x.md".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--file".into(), "/etc/passwd".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--file".into(), "a/../../b.md".into()],
        vec!["saved.add".into(), "合法名".into(), "旧桥".into(), "--file".into(), "C:\\x.md".into()],
        vec!["saved.add".into(), "合法名".into(), "--json".to_string()],
        vec!["saved.add".into(), "--query".into(), "x".into(), "--json".to_string()],
        vec!["saved.add".into(), "--json".to_string()],
    ];
    for case in &cases {
        let mut refs: Vec<&str> = case.iter().map(|s| s.as_str()).collect();
        refs.push("--json");
        let out = run_in(&dir, &refs);
        let env = fail_env(&out, 1);
        let msg = env["message"].as_str().unwrap_or("");
        assert!(!msg.is_empty(), "校验失败要有人话：{case:?}");
        // `--limit abc` 是 CLI 解析错误；其余是领域校验
        assert!(matches!(env["slug"].as_str(), Some("general")), "{case:?}: {env}");
    }
    let _ = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    let after_invalid = read_json(&file);
    assert_eq!(after_invalid["searches"].as_array().unwrap().len(), 7, "所有校验失败都不能多出条目: {after_invalid}");
    assert_eq!(after_invalid["next_id"], 8, "只有校验通过的合法新增才推进 next_id");

    // rename：trim、更新时间、磁盘同步；改成自己名字=无操作
    let before_created = after_invalid["searches"][0]["created_at_ms"].as_u64().unwrap();
    let out = run_in(&dir, &["saved.rename", "ss-0001", "  旧桥·新名  ", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["name"], "旧桥·新名");
    assert_eq!(d["search"]["created_at_ms"].as_u64().unwrap(), before_created);
    assert!(d["search"]["updated_at_ms"].as_u64().unwrap() >= before_created);
    assert_eq!(read_json(&file)["searches"][0]["name"], "旧桥·新名");
    let out = run_in(&dir, &["saved.rename", "ss-0001", "旧桥·新名", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["name"], "旧桥·新名");
    let out = run_in(&dir, &["saved.rename", "--id", "ss-0002", "--name", "第二条·改", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["name"], "第二条·改");
    // 重名/空名/不存在
    let before = fs::read(&file).unwrap();
    let out = run_in(&dir, &["saved.rename", "ss-0002", "旧桥·新名", "--json"]);
    let env = fail_env(&out, 7);
    assert!(env["message"].as_str().unwrap().contains("已经有同名") && env["message"].as_str().unwrap().contains("ss-0001"), "{env}");
    let out = run_in(&dir, &["saved.rename", "ss-0002", "   ", "--json"]);
    let env = fail_env(&out, 1);
    assert!(env["message"].as_str().unwrap().contains("名称"), "{env}");
    let out = run_in(&dir, &["saved.rename", "ss-9999", "新名字", "--json"]);
    let env = fail_env(&out, 2);
    assert!(env["message"].as_str().unwrap().contains("ss-9999"), "{env}");
    let out = run_in(&dir, &["saved.rename", "--json"]);
    let _ = fail_env(&out, 1);
    assert_eq!(fs::read(&file).unwrap(), before, "失败的 rename 不能改盘");
    let human = stdout(&run_in(&dir, &["saved.rename", "ss-0003", "英文 Old·改"]));
    assert!(human.contains("已重命名：ss-0003 → 英文 Old·改"), "{human}");

    // remove：按 ID；不存在 → 2；next_id 不回退；只删保存的条件
    let out = run_in(&dir, &["saved.remove", "ss-0002", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0002");
    assert_eq!(d["removed"]["name"], "第二条·改");
    assert_eq!(d["count"], 6);
    assert!(read_json(&file)["searches"].as_array().unwrap().iter().all(|s| s["id"] != "ss-0002"));
    for args in [vec!["saved.remove", "ss-9999", "--json"], vec!["saved.remove", "ss-0002", "--json"], vec!["saved.remove", "--json"]] {
        let want = if args.len() == 2 { 1 } else { 2 };
        let out = run_in(&dir, &args);
        let env = fail_env(&out, want);
        if want == 2 {
            assert!(env["message"].as_str().unwrap().contains("找不到"), "{env}");
        }
    }
    // 下一条新 ID 不复用 ss-0002，也不复用任何旧号
    let d = ok_data(&run_in(&dir, &["saved.add", "删后重加", "旧桥", "--whole-word", "--json"]));
    assert_eq!(d["id"], "ss-0008", "next_id 只增不减（前面已有 ss-0007）");
    assert_eq!(d["count"], 7);
    assert_eq!(read_json(&file)["next_id"], 9);
    // 工程里的稿件一个都不少
    for rel in ["第一卷/第一章.md", "第一卷/第二章.md", "notes.md"] {
        assert!(dir.join(rel).is_file(), "保存搜索的增删不能动稿件 {rel}");
    }
}

// ============================================================ saved.run：条件生效 / 命中字段 / 跳转偏移

fn locate(file_text: &str, byte: usize, len: usize) -> (usize, usize, String) {
    let before = &file_text[..byte];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let col = file_text[line_start..byte].chars().count() + 1;
    let line_end = file_text[byte..].find('\n').map(|i| byte + i).unwrap_or(file_text.len());
    let _ = len;
    (line, col, file_text[line_start..line_end].trim_end_matches('\r').to_string())
}

fn check_hits(dir: &Path, d: &Value) -> Vec<Value> {
    let hits = d["hits"].as_array().cloned().unwrap_or_else(|| panic!("hits 应是数组: {d}"));
    assert_eq!(d["count"].as_u64().unwrap() as usize, hits.len(), "count 应等于 hits 条数");
    let mut prev: Option<(String, u64)> = None;
    let mut files: Vec<String> = Vec::new();
    for h in &hits {
        let path = h["path"].as_str().unwrap();
        assert!(!path.contains('\\') && !path.starts_with('/'), "path 应是 / 分隔的工程内相对路径: {path}");
        let byte = h["byte"].as_u64().unwrap() as usize;
        let len = h["len"].as_u64().unwrap() as usize;
        let line = h["line"].as_u64().unwrap() as usize;
        let col = h["col"].as_u64().unwrap() as usize;
        let text = fs::read_to_string(dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap();
        let matched = &text[byte..byte + len];
        assert_eq!(h["match"].as_str().unwrap(), matched, "match 必须等于文件在 byte..byte+len 的切片：{h}");
        let (want_line, want_col, want_text) = locate(&text, byte, len);
        assert_eq!((line, col), (want_line, want_col), "行/列（1 基，列按字符）必须精确：{h}");
        assert_eq!(h["text"].as_str().unwrap(), want_text, "text 应是该行原文（去行尾 \\r）：{h}");
        let key = (path.to_string(), byte as u64);
        if let Some(p) = &prev {
            assert!(p <= &key, "命中应按 path 再按 byte 升序：{p:?} 在 {key:?} 之前");
        }
        prev = Some(key);
        if !files.iter().any(|f| f == path) {
            files.push(path.to_string());
        }
    }
    assert_eq!(d["files"].as_u64().unwrap() as usize, files.len(), "files 应等于有命中的文件数");
    hits
}

fn run_saved(dir: &Path, id: &str) -> Value {
    let out = run_in(dir, &["saved.run", id, "--json"]);
    ok_data(&out)
}

#[test]
fn saved_run_executes_saved_conditions_and_reports_exact_offsets() {
    let dir = fixture("run");
    for (name, query, extra) in [
        ("旧桥", "旧桥", vec![]),
        ("全词old", "old", vec!["--whole-word"]),
        ("只搜第二章", "旧桥", vec!["--file", "第一卷/第二章.md"]),
        ("大小写Old", "Old", vec!["--case-sensitive"]),
        ("特殊字符", "a+b (notes)", vec![]),
        ("只取一条", "旧桥", vec!["--limit", "1"]),
        ("不存在词", "不存在的词", vec![]),
    ] {
        let mut args = vec!["saved.add", name, query];
        args.extend(extra);
        args.push("--json");
        ok_data(&run_in(&dir, &args));
    }

    // 1) 普通字面量：全库 3 处 / 2 个文件；字段与 `search` 对齐且偏移精确
    let d = run_saved(&dir, "ss-0001");
    assert_eq!(d["id"], "ss-0001");
    assert_eq!(d["name"], "旧桥");
    assert_eq!(d["query"], "旧桥");
    assert_eq!(d["saved_query"]["text"], "旧桥");
    assert_eq!(d["saved_query"]["case_sensitive"], false);
    assert_eq!(d["saved_query"]["whole_word"], false);
    assert_eq!(d["saved_query"]["scope"], "Project");
    assert_eq!(d["regex"], false);
    assert_eq!(d["files"], 2);
    assert_eq!(d["count"], 3);
    assert_eq!(d["truncated"], false);
    assert!(d["docs_scanned"].as_u64().unwrap() >= 3, "应报告扫了几篇: {d}");
    assert!(d["total_docs"].as_u64().unwrap() >= 3);
    assert!(d["candidate_docs"].is_u64());
    assert!(d["elapsed_us"].is_u64());
    assert_eq!(d["damaged"], false);
    assert_eq!(d["warnings"], serde_json::json!([]));
    let hits = check_hits(&dir, &d);
    let paths: Vec<&str> = hits.iter().map(|h| h["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["第一卷/第一章.md", "第一卷/第一章.md", "第一卷/第二章.md"]);
    assert!(hits.iter().all(|h| h["match"] == "旧桥" && h["len"] == "旧桥".len()));
    // 命中行在结果里可见：第一章第 1 行、第 2 行，第二章第 1 行
    assert_eq!((hits[0]["line"].as_u64().unwrap(), hits[1]["line"].as_u64().unwrap(), hits[2]["line"].as_u64().unwrap()), (1, 2, 1));
    // 与既有 search 命令同字段口径（人工交叉核对：同样三处命中在同一 byte）
    let sr = ok_data(&run_in(&dir, &["search", "旧桥", "--json"]));
    let mut sr_pairs: Vec<(String, u64, u64)> = sr["hits"].as_array().unwrap().iter().map(|h| (h["path"].as_str().unwrap().to_string(), h["byte"].as_u64().unwrap(), h["len"].as_u64().unwrap())).collect();
    sr_pairs.sort();
    let mut saved_pairs: Vec<(String, u64, u64)> = hits.iter().map(|h| (h["path"].as_str().unwrap().to_string(), h["byte"].as_u64().unwrap(), h["len"].as_u64().unwrap())).collect();
    saved_pairs.sort();
    assert_eq!(saved_pairs, sr_pairs, "saved.run 的字节偏移/长度应与既有 search 命令一致");

    // 2) 全词：old 只中完整词（第一章 Old / old，第二章 old），不中 notes
    let d = run_saved(&dir, "ss-0002");
    let hits = check_hits(&dir, &d);
    assert_eq!(d["count"], 3, "全词 old 应命中 3 处: {hits:?}");
    let paths: Vec<&str> = hits.iter().map(|h| h["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["第一卷/第一章.md", "第一卷/第一章.md", "第一卷/第二章.md"]);
    let ms: Vec<&str> = hits.iter().map(|h| h["match"].as_str().unwrap()).collect();
    assert_eq!(ms, vec!["Old", "old", "old"]);
    assert!(hits.iter().all(|h| h["match"].as_str().unwrap().eq_ignore_ascii_case("old")));
    assert_eq!(d["files"], 2);
    assert_eq!(d["saved_query"]["whole_word"], true);

    // 3) 单篇范围：只命中第二章（全库搜 旧桥 本来 3 处）
    let d = run_saved(&dir, "ss-0003");
    let hits = check_hits(&dir, &d);
    assert_eq!(d["count"], 1);
    assert_eq!(d["files"], 1);
    assert_eq!(hits[0]["path"], "第一卷/第二章.md");
    assert_eq!(hits[0]["match"], "旧桥");
    assert_eq!(d["saved_query"]["scope"], serde_json::json!({"File": "第一卷/第二章.md"}));

    // 4) 区分大小写：Old 只中第一章 Old Bridge（line 3 col 1）
    let d = run_saved(&dir, "ss-0004");
    let hits = check_hits(&dir, &d);
    assert_eq!(d["count"], 1, "区分大小写 Old 只应命中 Old Bridge: {hits:?}");
    assert_eq!(hits[0]["path"], "第一卷/第一章.md");
    assert_eq!((hits[0]["line"].as_u64().unwrap(), hits[0]["col"].as_u64().unwrap()), (3, 1));
    assert_eq!(hits[0]["match"], "Old");
    assert_eq!(hits[0]["byte"].as_u64().unwrap() as usize, CH1.find("Old").unwrap());
    assert_eq!(d["saved_query"]["case_sensitive"], true);

    // 5) 特殊字符按字面量，不当正则
    let d = run_saved(&dir, "ss-0005");
    let hits = check_hits(&dir, &d);
    assert_eq!(d["count"], 1);
    assert_eq!(hits[0]["path"], "notes.md");
    assert_eq!(hits[0]["match"], "a+b (notes)");
    assert_eq!(hits[0]["text"], NOTES.trim_end());

    // 6) 保存的上限生效：limit=1 → 只回一条，truncated=true
    let d = run_saved(&dir, "ss-0006");
    let hits = check_hits(&dir, &d);
    assert_eq!(d["count"], 1, "limit=1 只应回 1 处: {hits:?}");
    assert_eq!(d["truncated"], true, "被上限截断要标明");
    assert_eq!(d["saved_query"]["limit"], 1);
    assert_eq!(hits[0]["match"], "旧桥");

    // 7) 没有命中：退出码 0、count=0、hits=[]；人读明说没有命中
    let out = run_in(&dir, &["saved.run", "ss-0007", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["count"], 0);
    assert_eq!(d["hits"], serde_json::json!([]));
    assert_eq!(d["files"], 0);
    assert_eq!(d["truncated"], false);
    let human = stdout(&run_in(&dir, &["saved.run", "ss-0007"]));
    assert!(human.contains("saved.run  ss-0007  不存在词  「不存在的词」"), "{human}");
    assert!(human.contains("（没有命中「不存在的词」）"), "{human}");

    // 人读输出：头行 + 命中行（与 search 同格式）+ 统计尾行
    let human = stdout(&run_in(&dir, &["saved.run", "ss-0001"]));
    assert!(human.contains("saved.run  ss-0001  旧桥  「旧桥」  不区分大小写 · 全库 · 上限=10000"), "{human}");
    assert!(human.lines().any(|l| l.starts_with("第一卷/第一章.md:1:") && l.contains("沈青禾走过旧桥。")), "{human}");
    assert!(human.lines().any(|l| l.starts_with("第一卷/第二章.md:1:") && l.contains("旧桥还在。")), "{human}");
    assert!(human.contains("共 3 处 / 2 个文件 · 扫了"), "{human}");
    assert!(human.contains("用时") && human.contains("ms"), "{human}");

    // 找不到 ID → 2；缺 ID → 1；运行不修改保存的条件/文件
    let before = fs::read(dir.join(".orditex/saved-searches.json")).unwrap();
    let env = fail_env(&run_in(&dir, &["saved.run", "ss-9999", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("ss-9999"), "{env}");
    let _ = fail_env(&run_in(&dir, &["saved.run", "--json"]), 1);
    let _ = fail_env(&run_in(&dir, &["saved.run", "旧桥", "--json"]), 2);
    assert_eq!(fs::read(dir.join(".orditex/saved-searches.json")).unwrap(), before, "run 不能改保存的搜索文件");
    // 运行不会改稿件
    for (rel, body) in [("第一卷/第一章.md", CH1), ("第一卷/第二章.md", CH2), ("notes.md", NOTES)] {
        assert_eq!(fs::read_to_string(dir.join(rel)).unwrap(), body, "run 不能改稿 {rel}");
    }
    // 别名 saved.search.run 同样可用
    let d = ok_data(&run_in(&dir, &["saved.search.run", "ss-0001", "--json"]));
    assert_eq!(d["count"], 3);
}

// ============================================================ 收藏：add / list / toggle / remove round-trip

#[test]
fn favorites_roundtrip_validate_idempotent_toggle_remove_and_persist() {
    let dir = fixture("fav-roundtrip");
    let file = dir.join(".orditex/favorites.json");

    // 空：不建文件、无警告
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(d["count"], 0);
    assert_eq!(d["favorites"], serde_json::json!([]));
    assert_eq!(d["damaged"], false);
    assert_eq!(d["warnings"], serde_json::json!([]));
    assert!(!file.exists(), "只读 list 不应创建 favorites.json");
    let human = stdout(&run_in(&dir, &["saved.favorite.list"]));
    assert!(human.contains("收藏文档  共 0 条") && human.contains("（空）"), "{human}");

    // 1) 收藏带别名：trim；解除歧义；JSON 形状；磁盘与 GUI 同文件
    let out = run_in(&dir, &["saved.favorite.add", "第一卷/第一章.md", "--alias", "  开头  ", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "fav-0001");
    assert_eq!(d["created"], true);
    assert_eq!(d["count"], 1);
    assert_eq!(d["favorite"]["path"], "第一卷/第一章.md");
    assert_eq!(d["favorite"]["alias"], "开头");
    assert_eq!(d["resolved"]["display_name"], "开头");
    assert_eq!(d["resolved"]["state"], "ok");
    assert!(d["resolved"]["abs_path"].as_str().unwrap().ends_with("第一章.md"), "{d}");
    assert_eq!(d["damaged_at_load"], false);
    assert_eq!(d["repaired"], false);
    assert!(d["backup"].is_null());
    let human = stdout(&run_in(&dir, &["saved.favorite.add", "notes.md"]));
    assert!(human.contains("已收藏：notes（fav-0002） → notes.md  [ok]"), "{human}");

    // 2) 同文件不同写法（./、//、反斜杠、工程内绝对路径）→ 幂等：原 ID、原别名、不改盘
    let before = fs::read(&file).unwrap();
    for raw in ["./第一卷//第一章.md", "第一卷\\第一章.md", "第一卷/第一章.md"] {
        let d = ok_data(&run_in(&dir, &["saved.favorite.add", raw, "--alias", "别名二", "--json"]));
        assert_eq!(d["id"], "fav-0001", "写法 {raw:?} 应命中原收藏");
        assert_eq!(d["created"], false);
        assert_eq!(d["favorite"]["alias"], "开头", "幂等返回不能改别名");
        assert_eq!(d["count"], 2, "此时已有 fav-0001 与 fav-0002 两条");
    }
    let abs = dir.join("第一卷").join("第一章.md").to_string_lossy().to_string();
    let d = ok_data(&run_in(&dir, &["saved.favorite.add", &abs, "--json"]));
    assert_eq!((d["id"].as_str().unwrap(), d["created"].as_bool().unwrap()), ("fav-0001", false), "工程内绝对路径应换成相对并幂等");
    assert_eq!(fs::read(&file).unwrap(), before, "幂等收藏不能写盘");

    // 3) 更多收藏 + 磁盘形状
    let d = ok_data(&run_in(&dir, &["saved.favorite.add", "第一卷/第二章.md", "--alias", "第二章", "--json"]));
    assert_eq!((d["id"].as_str().unwrap(), d["created"].as_bool().unwrap()), ("fav-0003", true));
    let v = read_json(&file);
    assert_eq!(v["version"], 1);
    assert_eq!(v["next_id"], 4);
    assert_eq!(ids(&v["favorites"]), vec!["fav-0001", "fav-0002", "fav-0003"]);
    assert_eq!(v["favorites"][1]["path"], "notes.md");
    assert!(v["favorites"][1].get("alias").is_none(), "无别名不写键");
    assert!(v["favorites"][0]["added_at_ms"].as_u64().unwrap() > 0);

    // 4) list：created 顺序 / name 排序 / 状态字段 / 人读
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(ids(&d["favorites"]), vec!["fav-0001", "fav-0002", "fav-0003"]);
    assert_eq!(d["favorites"][1]["display_name"], "notes");
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--sort", "name", "--json"]));
    assert_eq!(d["sort"], "name");
    assert_eq!(ids(&d["favorites"]), vec!["fav-0002", "fav-0001", "fav-0003"], "notes < 开头 < 第二章");
    let _ = fail_env(&run_in(&dir, &["saved.favorite.list", "--sort", "bad", "--json"]), 1);
    let human = stdout(&run_in(&dir, &["saved.favorite.list"]));
    assert!(human.contains("收藏文档  共 3 条"), "{human}");
    assert!(human.contains("fav-0001  开头  →  第一卷/第一章.md  [可打开]"), "{human}");
    assert!(human.contains("fav-0002  notes  →  notes.md  [可打开]"), "{human}");

    // 5) 非法目标/别名：领域校验原样冒泡 → 退出码；不写盘
    let before = fs::read(&file).unwrap();
    let env = fail_env(&run_in(&dir, &["saved.favorite.add", "missing.md", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("不在工程里"), "{env}");
    let env = fail_env(&run_in(&dir, &["saved.favorite.add", "第一卷", "--json"]), 1);
    assert!(env["message"].as_str().unwrap().contains("目录"), "{env}");
    for bad in ["../outside.md", "/etc/passwd", ".orditex/project.json", ".git/config", "第一卷/../../x.md", "C:\\Windows\\win.ini"] {
        let env = fail_env(&run_in(&dir, &["saved.favorite.add", bad, "--json"]), 1);
        let msg = env["message"].as_str().unwrap_or("");
        assert!(!msg.is_empty() && env["slug"] == "general", "{bad}: {env}");
    }
    let long_alias = "名".repeat(81);
    let env = fail_env(&run_in(&dir, &["saved.favorite.add", "notes.md", "--alias", &long_alias, "--json"]), 1);
    assert!(env["message"].as_str().unwrap().contains("别名"), "{env}");
    let _ = fail_env(&run_in(&dir, &["saved.favorite.add", "--json"]), 1);
    assert_eq!(fs::read(&file).unwrap(), before, "失败的收藏不能改盘");
    assert_eq!(read_json(&file)["favorites"].as_array().unwrap().len(), 3);

    // 6) toggle：已收藏 → 取消；未收藏 → 新增（别名只在新增时生效）；别名/路径规范化
    let out = run_in(&dir, &["saved.favorite.toggle", "notes.md", "--alias", "不该生效", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["favorited"], false);
    assert_eq!(d["id"], "fav-0002");
    assert_eq!(d["target"], "notes.md");
    assert_eq!(d["count"], 2);
    assert!(d["favorite"].is_null());
    assert!(read_json(&file)["favorites"].as_array().unwrap().iter().all(|f| f["id"] != "fav-0002"));
    let d = ok_data(&run_in(&dir, &["saved.favorite.toggle", "notes.md", "--alias", "素材", "--json"]));
    assert_eq!(d["favorited"], true);
    assert_eq!(d["id"], "fav-0004", "取消后再收藏分配新 ID，不复用");
    assert_eq!(d["target"], "notes.md");
    assert_eq!(d["count"], 3);
    assert_eq!(d["favorite"]["alias"], "素材");
    assert_eq!(d["favorite"]["display_name"], "素材");
    // 别名写法 + 反斜杠/./ 命中同一收藏 → 取消
    let human = stdout(&run_in(&dir, &["saved.favorite.toggle", ".\\notes.md"]));
    assert!(human.contains("已取消收藏：notes.md（fav-0004）"), "{human}");
    let d = ok_data(&run_in(&dir, &["saved.favorite.toggle", "notes.md", "--alias", "素材", "--json"]));
    assert_eq!(d["favorited"], true);
    assert_eq!(d["id"], "fav-0005");
    let human = stdout(&run_in(&dir, &["saved.favorite.toggle", "notes.md"]));
    assert!(human.contains("已取消收藏：notes.md（fav-0005）"), "{human}");
    // 未收藏且目标不存在 → TargetMissing（退出码 2），不变
    let env = fail_env(&run_in(&dir, &["saved.favorite.toggle", "ghost.md", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("ghost.md"), "{env}");
    let _ = fail_env(&run_in(&dir, &["saved.favorite.toggle", "../x.md", "--json"]), 1);
    let _ = fail_env(&run_in(&dir, &["saved.favorite.toggle", "--json"]), 1);
    // 当前：fav-0001 (CH1, 开头)、fav-0003 (CH2, 第二章)
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(ids(&d["favorites"]), vec!["fav-0001", "fav-0003"]);

    // 7) remove：按 ID / 按路径（位置参数或 --path）；找不到 → 2；不删用户文档；ID 不复用
    let d = ok_data(&run_in(&dir, &["saved.favorite.remove", "fav-0003", "--json"]));
    assert_eq!(d["id"], "fav-0003");
    assert_eq!(d["removed"]["path"], "第一卷/第二章.md");
    assert_eq!(d["count"], 1);
    let d = ok_data(&run_in(&dir, &["saved.favorite.remove", "第一卷/第一章.md", "--json"]));
    assert_eq!(d["id"], "fav-0001");
    assert_eq!(d["count"], 0);
    let human = stdout(&run_in(&dir, &["saved.favorite.add", "notes.md", "--alias", "回加"]));
    assert!(human.contains("已收藏：回加（fav-0006） → notes.md"), "ID 不复用：{human}");
    let d = ok_data(&run_in(&dir, &["saved.favorite.remove", "--path", "./notes.md", "--json"]));
    assert_eq!(d["id"], "fav-0006");
    let before = fs::read(&file).unwrap();
    let env = fail_env(&run_in(&dir, &["saved.favorite.remove", "fav-9999", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("fav-9999"), "{env}");
    for args in [vec!["saved.favorite.remove", "nope.md", "--json"], vec!["saved.favorite.remove", "--path", "nope.md", "--json"], vec!["saved.favorite.remove", "--path", "../x.md", "--json"]] {
        let out = run_in(&dir, &args);
        let want = if args.contains(&"../x.md") { 1 } else { 2 };
        let _ = fail_env(&out, want);
    }
    let _ = fail_env(&run_in(&dir, &["saved.favorite.remove", "--json"]), 1);
    assert_eq!(fs::read(&file).unwrap(), before, "失败的 remove 不能改盘");
    assert_eq!(read_json(&file)["favorites"], serde_json::json!([]));
    assert_eq!(read_json(&file)["next_id"], 7, "next_id 只增不减");
    for (rel, body) in [("第一卷/第一章.md", CH1), ("第一卷/第二章.md", CH2), ("notes.md", NOTES)] {
        assert_eq!(fs::read_to_string(dir.join(rel)).unwrap(), body, "收藏的增删不能动稿 {rel}");
    }
}

#[test]
fn favorites_report_dangling_and_archived_without_deleting_entries() {
    let dir = fixture("fav-states");
    ok_data(&run_in(&dir, &["saved.favorite.add", "第一卷/第一章.md", "--alias", "开头", "--json"]));
    ok_data(&run_in(&dir, &["saved.favorite.add", "notes.md", "--alias", "素材", "--json"]));
    ok_data(&run_in(&dir, &["saved.favorite.add", "第一卷/第二章.md", "--json"]));

    // 删掉第一章（不是归档）；把 notes.md 挪进归档区（按保留目录结构推导归档来源）
    fs::remove_file(dir.join("第一卷/第一章.md")).unwrap();
    fs::create_dir_all(dir.join(".orditex/archive")).unwrap();
    fs::rename(dir.join("notes.md"), dir.join(".orditex/archive/notes.md")).unwrap();

    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(d["count"], 3, "缺失/归档不自动删除条目");
    let favs = d["favorites"].as_array().unwrap();
    assert_eq!(favs[0]["id"], "fav-0001");
    assert_eq!(favs[0]["state"], "dangling");
    assert!(favs[0]["abs_path"].is_null());
    assert!(favs[0]["archived_rel"].is_null());
    assert_eq!(favs[0]["display_name"], "开头");
    assert_eq!(favs[1]["id"], "fav-0002");
    assert_eq!(favs[1]["state"], "archived");
    assert_eq!(favs[1]["archived_rel"], ".orditex/archive/notes.md");
    assert!(favs[1]["abs_path"].is_null());
    assert_eq!(favs[1]["display_name"], "素材");
    assert_eq!(favs[2]["state"], "ok");
    assert!(favs[2]["abs_path"].as_str().unwrap().ends_with("第二章.md"));
    let human = stdout(&run_in(&dir, &["saved.favorite.list"]));
    assert!(human.contains("fav-0001  开头  →  第一卷/第一章.md  [文档缺失（条目保留，可显式移除）]"), "{human}");
    assert!(human.contains("fav-0002  素材  →  notes.md  [已归档：.orditex/archive/notes.md]"), "{human}");
    assert!(human.contains("fav-0003  第二章  →  第一卷/第二章.md  [可打开]"), "{human}");

    // 悬空收藏也能 toggle 取消（不要求文件存在）
    let d = ok_data(&run_in(&dir, &["saved.favorite.toggle", "第一卷/第一章.md", "--json"]));
    assert_eq!((d["favorited"].as_bool().unwrap(), d["id"].as_str().unwrap()), (false, "fav-0001"));
    assert_eq!(d["count"], 2);
    // 未收藏已不存在的文件 → 2
    let env = fail_env(&run_in(&dir, &["saved.favorite.toggle", "第一卷/第一章.md", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("不在工程里"), "{env}");
    // 还原归档后对应收藏自动恢复 ok，无需重新收藏
    fs::rename(dir.join(".orditex/archive/notes.md"), dir.join("notes.md")).unwrap();
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    let favs = d["favorites"].as_array().unwrap();
    assert_eq!(ids(&d["favorites"]), vec!["fav-0002", "fav-0003"]);
    assert_eq!(favs[0]["state"], "ok");
    assert!(favs[0]["archived_rel"].is_null());
    assert!(favs[0]["abs_path"].as_str().unwrap().ends_with("notes.md"));
}

// ============================================================ 坏文件：告警但不阻塞；第一次写先备份再重建；写盘失败可见

#[test]
fn bad_files_warn_without_blocking_and_are_backed_up_before_rebuild() {
    let dir = fixture("bad-files");
    let sf = dir.join(".orditex/saved-searches.json");
    let ff = dir.join(".orditex/favorites.json");
    let bad_s: &[u8] = b"{ broken saved searches";
    let bad_f: &[u8] = br#"{"version":99,"favorites":[]}"#;
    fs::write(&sf, bad_s).unwrap();
    fs::write(&ff, bad_f).unwrap();

    // 1) list 只读：退出码 0，回退为空 + warnings 说明真实原因 + damaged；原文件字节不动
    let d = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    assert_eq!(d["count"], 0);
    assert_eq!(d["searches"], serde_json::json!([]));
    assert_eq!(d["damaged"], true);
    let w = d["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 2, "搜索与收藏两个坏文件各一条警告: {d}");
    assert!(w.iter().any(|x| x.as_str().unwrap().contains("合法格式")) && w.iter().any(|x| x.as_str().unwrap().contains("版本 99")), "{w:?}");
    let human = stdout(&run_in(&dir, &["saved.list"]));
    assert!(human.contains("保存的搜索  共 0 条") && human.contains("注意：") && human.contains("合法格式"), "{human}");
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(d["count"], 0);
    assert_eq!(d["damaged"], true);
    let w = d["warnings"].as_array().unwrap();
    assert!(w.len() == 2 && w.iter().any(|x| x.as_str().unwrap().contains("版本 99")), "{w:?}");
    assert_eq!(fs::read(&sf).unwrap(), bad_s.to_vec(), "加载/列清单不能改写坏搜索文件");
    assert_eq!(fs::read(&ff).unwrap(), bad_f.to_vec(), "加载/列清单不能改写坏收藏文件");
    assert!(!dir.join(".orditex/favorites.json.bak").exists(), "只读不能产生备份");

    // 2) 坏文件上的按 ID 操作：找不到（回退为空）→ 退出码 2，错误里带上加载时警告；原文件仍不动
    for args in [vec!["saved.remove", "ss-0001", "--json"], vec!["saved.run", "ss-0001", "--json"], vec!["saved.rename", "ss-0001", "新名", "--json"]] {
        let out = run_in(&dir, &args);
        let env = fail_env(&out, 2);
        let msg = env["message"].as_str().unwrap();
        assert!(msg.contains("ss-0001") && msg.contains("加载时警告") && msg.contains("合法格式"), "{args:?}: {env}");
        assert_eq!(env["data"]["warnings"].as_array().unwrap().len(), 2, "{env}");
    }
    let env = fail_env(&run_in(&dir, &["saved.favorite.remove", "fav-0001", "--json"]), 2);
    assert!(env["message"].as_str().unwrap().contains("加载时警告") && env["message"].as_str().unwrap().contains("版本 99"), "{env}");
    assert_eq!(fs::read(&sf).unwrap(), bad_s.to_vec());
    assert_eq!(fs::read(&ff).unwrap(), bad_f.to_vec());

    // 3) 在坏收藏文件上收藏：本次载入两个文件都坏 → warnings 2 条；只修收藏文件，搜索坏文件原封不动
    let out = run_in(&dir, &["saved.favorite.add", "第一卷/第一章.md", "--alias", "开头", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "fav-0001");
    assert_eq!(d["created"], true);
    assert_eq!(d["damaged_at_load"], true);
    assert_eq!(d["repaired"], true);
    assert_eq!(d["backup"], ".orditex/favorites.json.bak");
    assert_eq!(d["count"], 1);
    assert_eq!(d["damaged"], true, "搜索坏文件还没修，整体仍 damaged");
    let w = d["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w.iter().any(|x| x.as_str().unwrap().contains("合法格式")));
    assert!(w.iter().any(|x| x.as_str().unwrap().contains("版本 99")));
    assert_eq!(d["resolved"]["state"], "ok");
    assert_eq!(fs::read(dir.join(".orditex/favorites.json.bak")).unwrap(), bad_f.to_vec(), "备份必须等于原坏字节");
    let fv = read_json(&ff);
    assert_eq!(fv["version"], 1);
    assert_eq!(fv["favorites"][0]["id"], "fav-0001");
    assert_eq!(fv["favorites"][0]["alias"], "开头");
    assert_eq!(fs::read(&sf).unwrap(), bad_s.to_vec(), "修收藏不能动搜索坏文件");
    let human = stdout(&run_in(&dir, &["saved.favorite.list"]));
    assert!(human.contains("fav-0001  开头  →  第一卷/第一章.md  [可打开]"), "重建后新条目立即可用: {human}");

    // 4) 再在坏搜索文件上新增：载入时只剩搜索文件的警告；备份原坏字节后重建；两文件都干净
    let out = run_in(&dir, &["saved.add", "重建后的旧桥", "旧桥", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0001");
    assert_eq!(d["damaged_at_load"], true);
    assert_eq!(d["repaired"], true);
    assert_eq!(d["backup"], ".orditex/saved-searches.json.bak");
    assert_eq!(d["damaged"], false, "两个文件都修好后不再 damaged");
    let w = d["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].as_str().unwrap().contains("合法格式"), "{w:?}");
    assert_eq!(fs::read(dir.join(".orditex/saved-searches.json.bak")).unwrap(), bad_s.to_vec());
    assert_eq!(d["count"], 1);
    let sv = read_json(&sf);
    assert_eq!(sv["version"], 1);
    assert_eq!(sv["searches"][0]["id"], "ss-0001");
    assert_eq!(sv["searches"][0]["name"], "重建后的旧桥");
    assert_eq!(sv["next_id"], 2);
    let human = stdout(&run_in(&dir, &["saved.add", "第二条", "Old"]));
    assert!(human.contains("已保存搜索：ss-0002"), "{human}");

    // 5) 修复后：list 干净无警告、数据都在；后续写入不再覆盖备份（备份始终是最初坏字节）
    let d = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    assert_eq!(d["damaged"], false);
    assert_eq!(d["warnings"], serde_json::json!([]));
    assert_eq!(ids(&d["searches"]), vec!["ss-0001", "ss-0002"]);
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(d["damaged"], false);
    assert_eq!(ids(&d["favorites"]), vec!["fav-0001"]);
    ok_data(&run_in(&dir, &["saved.rename", "ss-0002", "第二条·改", "--json"]));
    ok_data(&run_in(&dir, &["saved.favorite.add", "notes.md", "--json"]));
    assert_eq!(fs::read(dir.join(".orditex/saved-searches.json.bak")).unwrap(), bad_s.to_vec(), "备份不被后续正常写入覆盖");
    assert_eq!(fs::read(dir.join(".orditex/favorites.json.bak")).unwrap(), bad_f.to_vec());

    // 6) 重建后的保存搜索可正常 run
    let d = ok_data(&run_in(&dir, &["saved.run", "ss-0001", "--json"]));
    assert_eq!(d["count"], 3);
}

#[test]
fn write_failures_are_visible_errors_and_do_not_corrupt_other_state() {
    let dir = fixture("write-fail");
    // 把 favorites.json 位置占成目录：读不出（警告 Unreadable）+ 写入必然失败
    fs::create_dir_all(dir.join(".orditex/favorites.json")).unwrap();
    let d = ok_data(&run_in(&dir, &["saved.favorite.list", "--json"]));
    assert_eq!(d["count"], 0);
    assert_eq!(d["damaged"], true);
    let w = d["warnings"].as_array().unwrap();
    assert!(w.len() == 1 && w[0].as_str().unwrap().contains("读不出来"), "{w:?}");

    let out = run_in(&dir, &["saved.favorite.add", "notes.md", "--json"]);
    let env = fail_env(&out, 1);
    assert_eq!(env["slug"], "general");
    let msg = env["message"].as_str().unwrap();
    assert!(msg.contains("写入失败"), "写盘失败必须明说: {msg}");
    assert!(msg.contains("加载时警告") && msg.contains("读不出来"), "错误里保留读入警告: {msg}");
    assert_eq!(env["data"]["warnings"].as_array().unwrap().len(), 1, "{env}");
    assert!(dir.join(".orditex/favorites.json").is_dir(), "失败的写入不能把占位目录删掉/改名");
    // 人读模式：错误走 stderr，退出码仍 1，stdout 无成功结果
    let human = run_in(&dir, &["saved.favorite.toggle", "notes.md"]);
    assert_eq!(code(&human), 1);
    assert!(stderr(&human).contains("错误[1 general]") && stderr(&human).contains("写入失败"), "stderr={}", stderr(&human));
    // 坏收藏目录不影响搜索文件：搜索照常可写、可运行
    let d = ok_data(&run_in(&dir, &["saved.add", "照常", "旧桥", "--json"]));
    assert_eq!(d["id"], "ss-0001");
    assert!(d["repaired"].as_bool().unwrap() == false);
    assert_eq!(fs::read_to_string(dir.join(".orditex/favorites.json")).is_err(), true);
    let d = ok_data(&run_in(&dir, &["saved.run", "ss-0001", "--json"]));
    assert_eq!(d["count"], 3);
    assert!(d["damaged"].as_bool().unwrap(), "收藏文件仍不可读 → 整体 damaged");
}

#[test]
fn semantically_bad_entries_are_sanitized_and_reported() {
    let dir = fixture("sanitize");
    let sf = dir.join(".orditex/saved-searches.json");
    let raw = r#"{
 "version": 1,
 "next_id": 2,
 "searches": [
  {"id":"ss-0005","name":" 甲 ","query":{"text":"one"}},
  {"id":"ss-0005","name":"重复ID","query":{"text":"two"}},
  {"id":"ss-0008","name":"甲","query":{"text":"four"}},
  {"id":"ss-0009","name":"重复条件","query":{"text":"one"}},
  {"id":"ss-0010","name":"非法范围","query":{"text":"six","scope":{"File":"../x.md"}}},
  {"id":"ss-0014","name":"好条目","query":{"text":"json 正常","scope":{"File":"./a\\b.md"},"limit":7}}
 ]
}"#;
    fs::write(&sf, raw.as_bytes()).unwrap();
    let d = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    assert_eq!(d["damaged"], true);
    let w = d["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 4, "重复ID / 重名 / 重复条件 / 非法范围各一条：{w:?}");
    assert!(w.iter().all(|x| x.as_str().unwrap().len() > 4));
    assert_eq!(d["count"], 2);
    assert_eq!(ids(&d["searches"]), vec!["ss-0005", "ss-0014"]);
    assert_eq!(d["searches"][0]["name"], "甲", "名字被 trim");
    assert_eq!(d["searches"][1]["query"]["scope"], serde_json::json!({"File": "a/b.md"}), "范围路径被规范化");
    assert_eq!(d["next_id"], 15, "next_id 至少为最大序号 + 1，防撞号");
    assert_eq!(fs::read(&sf).unwrap(), raw.as_bytes(), "只读 list 不改写原文件");
    let human = stdout(&run_in(&dir, &["saved.list"]));
    assert!(human.contains("注意：") && human.contains("第 2 条") || human.contains("第 1 条"), "{human}");

    // 第一次写：先备份含坏条目的原文件，再写规范化后的内容；新 ID 不撞号
    let out = run_in(&dir, &["saved.add", "新搜索", "seven", "--json"]);
    let d = ok_data(&out);
    assert_eq!(d["id"], "ss-0015");
    assert_eq!(d["repaired"], true);
    assert_eq!(d["backup"], ".orditex/saved-searches.json.bak");
    assert_eq!(d["damaged_at_load"], true);
    assert_eq!(d["damaged"], false);
    assert_eq!(d["warnings"].as_array().unwrap().len(), 4);
    assert_eq!(fs::read(dir.join(".orditex/saved-searches.json.bak")).unwrap(), raw.as_bytes());
    let v = read_json(&sf);
    assert_eq!(ids(&v["searches"]), vec!["ss-0005", "ss-0014", "ss-0015"]);
    assert_eq!(v["next_id"], 16);
    let d = ok_data(&run_in(&dir, &["saved.list", "--json"]));
    assert_eq!(d["warnings"], serde_json::json!([]));
    assert_eq!(d["damaged"], false);
}
