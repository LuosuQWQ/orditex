//! F-21 CLI 集成测试：直接跑 `orditex-cli` 二进制，断言退出码、JSON 信封、产物内容与源文件零改动。
//! 覆盖：默认 out/ 三格式 + Binder 顺序 + 源文件/manifest 哈希不变；--skip / --include / 字数汇总；
//! --out 目录 / 文件前缀；输出守卫（撞源文档 / .orditex / 已有文件 → 退出码 7）；--title/--author/前置页；
//! --heading-level / --no-subheadings / --no-front-matter；dry-run；归档与缺失文件；别名 / help / 向上找工程根。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_orditex-cli");

const CH1_BODY: &str = "# 清晨\n\n海风很咸。\n\n## 潮声\n\n- 拾贝\n\n```rust\n# 注释不动\n```\n";
const CH2_BODY: &str = "潮水退了。world 2026。\n";
const CH3_BODY: &str = "归途很长。\n";
const EXTRA_BODY: &str = "无卷章节。\n";
const ARCHIVED_BODY: &str = "这篇已经归档，不该进成稿。\n";

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f21-compile-test");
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

fn read_rel(dir: &Path, rel: &str) -> String {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    std::fs::read_to_string(&abs).unwrap_or_else(|e| panic!("读 {} 失败: {e}", abs.display()))
}

fn new_project(tag: &str, title: &str) -> PathBuf {
    let dir = tmpdir(tag);
    let out = run_in(&dir, &["proj.new", ".", "--title", title]);
    assert_eq!(code(&out), 0, "proj.new 失败: {}", stderr(&out));
    dir
}

fn sync(dir: &Path) {
    let out = run_in(dir, &["proj.open", ".", "--json"]);
    assert_eq!(code(&out), 0, "proj.open 失败: {}", stderr(&out));
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|e| panic!("canonicalize {} 失败: {e}", p.display()))
}

/// 整棵目录树快照：相对路径（`/` 分隔）→ 原始字节。用来证明「除了 out/ 产物，一个字节都没动」。
fn tree_snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(cur).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// 归档一份文档（走 store API，和 GUI 归档同一路径）。
fn archive_doc(dir: &Path, rel: &str) -> String {
    let mut p = orditex_store::Project::open(dir).expect("打开工程失败");
    let archived = p.archive(rel).expect("归档失败");
    p.save_if_dirty().expect("保存 manifest 失败");
    archived
}

/// 标准测试书：4 章（第一卷 2 章 + 第二卷 1 章 + 卷外番外 1 章）+ 1 篇已归档稿。
/// 字数：第一章 15、第二章 6、第三章 4、番外 4，合计 29。
fn setup_book(tag: &str) -> PathBuf {
    let dir = new_project(tag, "海风集");
    write_file(&dir, "第一卷/第一章.md", CH1_BODY);
    write_file(&dir, "第一卷/第二章.md", CH2_BODY);
    write_file(&dir, "第二卷/第三章.md", CH3_BODY);
    write_file(&dir, "番外.md", EXTRA_BODY);
    write_file(&dir, "第一卷/归档稿.md", ARCHIVED_BODY);
    sync(&dir);
    let archived = archive_doc(&dir, "第一卷/归档稿.md");
    assert_eq!(archived, ".orditex/archive/第一卷/归档稿.md");
    dir
}

fn out_dir(dir: &Path) -> PathBuf {
    dir.join("out")
}

fn only_file_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

// ---------------------------------------------------------------- 1. 默认 out/ 三格式 + 顺序 + 源不变

#[test]
fn default_compile_writes_three_formats_in_binder_order_and_never_touches_sources() {
    let dir = setup_book("default");
    let before = tree_snapshot(&dir);
    assert!(before.contains_key("第一卷/第一章.md") && before.contains_key("番外.md"));
    assert!(before.contains_key(".orditex/project.json"), "同步后应有 manifest");

    let out = run_in(&dir, &["compile", "--author", "张三", "--json"]);
    assert_eq!(code(&out), 0, "compile 失败: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["code"], 0);
    assert!(env["audit"].is_null(), "未接审计日志时 audit 为 null: {}", env["audit"]);
    let d = &env["data"];

    assert_eq!(d["book_title"], "海风集", "--title 缺省用工程标题");
    assert_eq!(d["author"], "张三");
    assert_eq!(d["heading_level"], 1);
    assert_eq!(d["front_matter"], true);
    assert_eq!(d["subheadings"], true);
    assert_eq!(d["dry_run"], false);
    assert_eq!(d["formats"], json!(["md", "docx", "html"]));
    assert_eq!(d["prefix"], "海风集");
    assert_eq!(canon(Path::new(d["root"].as_str().unwrap())), canon(&dir));
    assert_eq!(canon(Path::new(d["out_dir"].as_str().unwrap())), canon(&out_dir(&dir)));

    // 字数汇总：归档稿不进成稿、不计字数；顺序 = Binder 顺序（第一卷两章 → 第二卷 → 番外）。
    let stats = &d["stats"];
    assert_eq!(stats["chapters"], 4);
    assert_eq!(stats["volumes"], 2);
    assert_eq!(stats["total_words"], 29);
    assert_eq!(
        stats["total_chars"],
        CH1_BODY.chars().count() + CH2_BODY.chars().count() + CH3_BODY.chars().count() + EXTRA_BODY.chars().count()
    );
    let per = stats["per_chapter"].as_array().expect("per_chapter");
    assert_eq!(per.len(), 4);
    // 默认扫描顺序 = manifest 的 roots 顺序：番外.md（卷外）排在 第一卷 / 第二卷 之前；
    // 成稿必须严格照这个顺序（不是按章号/字数重排）。改 manifest 顺序的用例见 binder_order 测试。
    let titles: Vec<&str> = per.iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["番外", "第一章", "第二章", "第三章"]);
    let vols: Vec<&str> = per
        .iter()
        .map(|c| if c["volume"].is_null() { "<none>" } else { c["volume"].as_str().unwrap() })
        .collect();
    assert_eq!(vols, vec!["<none>", "第一卷", "第一卷", "第二卷"]);
    let paths: Vec<&str> = per.iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["番外.md", "第一卷/第一章.md", "第一卷/第二章.md", "第二卷/第三章.md"]);
    let words: Vec<u64> = per.iter().map(|c| c["words"].as_u64().unwrap()).collect();
    assert_eq!(words, vec![4, 15, 6, 4]);
    assert_eq!(per[0]["chars"], EXTRA_BODY.chars().count() as u64);
    assert_eq!(per[1]["chars"], CH1_BODY.chars().count() as u64);
    assert_eq!(d["skipped"], json!([]), "归档稿不算被筛选跳过，不进 skipped");
    assert_eq!(d["warnings"], json!([]));

    // outputs：md → docx → html，全部 written=true、字节数与磁盘一致。
    let outputs = d["outputs"].as_array().expect("outputs");
    assert_eq!(outputs.len(), 3);
    for (i, (fmt, name)) in [("md", "海风集.md"), ("docx", "海风集.docx"), ("html", "海风集.html")].into_iter().enumerate() {
        assert_eq!(outputs[i]["format"], fmt);
        assert_eq!(outputs[i]["written"], true);
        let p = PathBuf::from(outputs[i]["path"].as_str().unwrap());
        assert_eq!(canon(&p), canon(&out_dir(&dir).join(name)), "输出路径约定：out/<书名>.<ext>");
        let disk = std::fs::metadata(&p).unwrap_or_else(|e| panic!("产物不存在 {}: {e}", p.display())).len();
        assert_eq!(outputs[i]["bytes"].as_u64().unwrap(), disk, "JSON bytes 应等于落盘字节数");
        assert!(disk > 0);
    }
    assert_eq!(only_file_names(&out_dir(&dir)), vec!["海风集.docx", "海风集.html", "海风集.md"]);

    // ---- md 内容：前置页 → 卷 → 章 → 顺移后的正文；围栏里的 # 不动 ----
    let expected_md = r##"# 海风集

*作者：张三*

# 番外

无卷章节。

# 第一卷

# 第一章

## 清晨

海风很咸。

### 潮声

- 拾贝

```rust
# 注释不动
```

# 第二章

潮水退了。world 2026。

# 第二卷

# 第三章

归途很长。
"##;
    let md = read_rel(&dir, "out/海风集.md");
    assert_eq!(md, expected_md);
    assert!(!md.contains("归档"), "归档文档不得进成稿");
    assert!(md.ends_with('\n') && !md.ends_with("\n\n"));

    // ---- docx：合法 zip，正文含章标题文本、标题样式落对、含全部章节、不含归档 ----
    let docx = std::fs::read(out_dir(&dir).join("海风集.docx")).unwrap();
    let names = orditex_convert::docx::pkg::entry_names(&docx).expect("docx 应是合法 zip");
    assert!(names.iter().any(|n| n == "word/document.xml"));
    let document = String::from_utf8(orditex_convert::docx::pkg::read_entry(&docx, "word/document.xml").unwrap().unwrap()).unwrap();
    orditex_convert::xml::parse(&document).expect("document.xml 应是合法 XML");
    for needle in ["海风集", "张三", "第一卷", "第一章", "清晨", "潮声", "第二章", "第二卷", "第三章", "番外", "无卷章节。"] {
        assert!(document.contains(needle), "docx 里找不到 {needle:?}");
    }
    assert_eq!(document.matches("w:val=\"Heading1\"").count(), 7, "H1×7 = 书名 + 2 卷 + 4 章标题");
    assert_eq!(document.matches("w:val=\"Heading2\"").count(), 1, "章内 H1「清晨」顺移成 H2");
    assert_eq!(document.matches("w:val=\"Heading3\"").count(), 1, "章内 H2「潮声」顺移成 H3（代码块里的 # 不算标题）");
    assert!(!document.contains("这篇已经归档"), "归档文档不得进 docx");

    // ---- html：书名/卷/章/顺移后的章内标题各自落成 h1/h2/h3 ----
    let html = read_rel(&dir, "out/海风集.html");
    assert!(html.contains("<h1>海风集</h1>"));
    assert!(html.contains("<h1>第一卷</h1>") && html.contains("<h1>第二卷</h1>"));
    assert!(html.contains("<h1>第一章</h1>") && html.contains("<h1>第二章</h1>") && html.contains("<h1>第三章</h1>"));
    assert!(html.contains("<h2>清晨</h2>") && html.contains("<h3>潮声</h3>"), "章内 H1/H2 应顺移成 H2/H3");
    assert!(html.contains("<p>海风很咸。</p>") && html.contains("<p>无卷章节。</p>"));
    assert!(!html.contains("这篇已经归档"));

    // ---- 源文件 / manifest / 其余 .orditex 文件一个字节都没变；只多了 out/ 里三个产物 ----
    let after = tree_snapshot(&dir);
    for (rel, bytes) in &before {
        assert_eq!(after.get(rel), Some(bytes), "compile 改动了源/工程文件: {rel}");
    }
    let mut added: Vec<&String> = after.keys().filter(|k| !before.contains_key(*k)).collect();
    added.sort();
    assert_eq!(
        added.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        vec!["out/海风集.docx", "out/海风集.html", "out/海风集.md"],
        "除 out/ 产物外不应新增任何文件"
    );

    // ---- 人读输出：逐章字数 + 总字数 + 输出路径 ----
    let out = run_in(&dir, &["compile", "--author", "张三"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let human = stdout(&out);
    for needle in ["成稿「海风集」", "4 章 / 2 卷", "总字数 29", "第一章", "15 字", "番外", "4 字", "海风集.md", "海风集.docx", "海风集.html"] {
        assert!(human.contains(needle), "人读汇总缺 {needle:?}:\n{human}");
    }
}

// ---------------------------------------------------------------- 2. --skip / --include / 字数

#[test]
fn skip_include_filters_and_word_summary_follow_the_selection() {
    let dir = setup_book("filters");

    // 2.1 --skip 两个（路径 + 去扩展名文件名）：被 skip 的章不进成稿、不计字数。
    let out = run_in(&dir, &["compile", "--formats", "md", "--skip", "第一卷/第二章.md", "--skip", "番外", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["formats"], json!(["md"]));
    assert_eq!(d["stats"]["chapters"], 2);
    assert_eq!(d["stats"]["total_words"], 19, "15 + 4（第三章）");
    assert_eq!(d["stats"]["volumes"], 2, "第一卷有第一章在，第二卷第三章在");
    let titles: Vec<&str> = d["stats"]["per_chapter"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["第一章", "第三章"]);
    let skipped: Vec<(&str, &str)> = d["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap(), e["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(skipped, vec![("番外.md", "skip"), ("第一卷/第二章.md", "skip")]);
    let md = read_rel(&dir, "out/海风集.md");
    assert!(md.contains("# 第一章") && md.contains("# 第三章") && md.contains("归途很长。"));
    assert!(!md.contains("第二章") && !md.contains("潮水退了") && !md.contains("番外") && !md.contains("无卷章节"));
    assert_eq!(d["outputs"].as_array().unwrap().len(), 1, "只要 md");
    assert_eq!(only_file_names(&out_dir(&dir)), vec!["海风集.md"], "未请求的 docx/html 不应落盘");

    // 2.2 --include 是白名单：给一个顶层文件夹 = 只收这一卷。
    let out = run_in(&dir, &["compile", "--formats", "md", "--include", "第一卷", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["stats"]["chapters"], 2);
    assert_eq!(d["stats"]["total_words"], 21, "15 + 6");
    let titles: Vec<&str> = d["stats"]["per_chapter"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["第一章", "第二章"]);
    let skipped: Vec<(&str, &str)> = d["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap(), e["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(skipped, vec![("番外.md", "not_included"), ("第二卷/第三章.md", "not_included")], "out/ 旧产物不进 skipped");
    let md = read_rel(&dir, "out/海风集.md");
    assert!(md.contains("潮水退了。world 2026。") && !md.contains("第三章") && !md.contains("无卷章节"));

    // 2.3 --skip 优先于 --include。
    let out = run_in(
        &dir,
        &["compile", "--formats", "md", "--include", "第一卷", "--skip", "第一卷/第二章.md", "--json"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["stats"]["chapters"], 1);
    assert_eq!(d["stats"]["total_words"], 15);
    let skipped: Vec<(&str, &str)> = d["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap(), e["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(
        skipped,
        vec![("番外.md", "not_included"), ("第一卷/第二章.md", "skip"), ("第二卷/第三章.md", "not_included")]
    );
    let md = read_rel(&dir, "out/海风集.md");
    assert!(md.contains("# 第一章") && !md.contains("第二章") && !md.contains("第三章") && !md.contains("番外"));

    // 2.4 按标题 / 文件名匹配：--skip 第一章（文件名去扩展名）。
    let out = run_in(&dir, &["compile", "--formats", "md", "--skip", "第一章", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 3);
    assert_eq!(env["data"]["stats"]["total_words"], 14, "6 + 4 + 4");
    let titles: Vec<&str> = env["data"]["stats"]["per_chapter"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["番外", "第二章", "第三章"]);
    assert_eq!(env["data"]["skipped"].as_array().unwrap().len(), 1);
    assert_eq!(env["data"]["skipped"][0]["path"], "第一卷/第一章.md");

    // 2.5 按卷标题/路径包含：--include 第二卷 → 只有第三章。
    let out = run_in(&dir, &["compile", "--formats", "md", "--include", "第二卷", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 1);
    assert_eq!(env["data"]["stats"]["total_words"], 4);
    assert_eq!(env["data"]["stats"]["per_chapter"][0]["title"], "第三章");
    assert_eq!(env["data"]["stats"]["per_chapter"][0]["volume"], "第二卷");
    let md = read_rel(&dir, "out/海风集.md");
    assert!(md.contains("归途很长。") && !md.contains("海风很咸") && !md.contains("潮水退了"));

    // 2.6 多个 --include：按 Binder 顺序输出（第一章在前、番外在后），合计 19 字。
    let out = run_in(&dir, &["compile", "--formats", "md", "--include", "番外", "--include", "第一章", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    let titles: Vec<&str> = env["data"]["stats"]["per_chapter"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["番外", "第一章"], "排序仍按 Binder（番外.md 在 manifest 里排在 第一卷 之前），不按 --include 的书写顺序");
    assert_eq!(env["data"]["stats"]["total_words"], 19);

    // 2.7 未匹配任何节点的写法进 warnings，不改变纳入结果。
    let out = run_in(&dir, &["compile", "--formats", "md", "--skip", "不存在的章", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 4);
    let warnings: Vec<&str> = env["data"]["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(warnings.iter().any(|w| w.contains("--skip") && w.contains("不存在的章")), "应警告未匹配: {warnings:?}");
    assert_eq!(env["data"]["skipped"], json!([]));

    // 2.8 字数口径与既有 doc.stat 对齐：同一篇 words / chars 完全一致。
    let stat = run_in(&dir, &["doc.stat", "第一卷/第一章.md", "--json"]);
    assert_eq!(code(&stat), 0, "{}", stderr(&stat));
    let senv = envelope(&stat);
    assert_eq!(senv["data"]["words"], 15, "doc.stat 的 words");
    let out = run_in(&dir, &["compile", "--formats", "md", "--include", "第一卷/第一章.md", "--json"]);
    let env = envelope(&out);
    let c = &env["data"]["stats"]["per_chapter"][0];
    assert_eq!(c["words"], senv["data"]["words"], "compile words 与 doc.stat 同口径");
    assert_eq!(c["chars"], senv["data"]["chars"], "compile chars 与 doc.stat 同口径");
}

// ---------------------------------------------------------------- 3. --out / 前置页 / 标题级别 / 开关

#[test]
fn out_directory_file_prefix_title_author_and_heading_options() {
    let dir = new_project("out-options", "原始工程名");
    write_file(&dir, "第一章.md", "# 小节\n\n正文。\n");
    sync(&dir);
    let ext = tmpdir("out-ext-dir");

    // 3.1 --out 已有目录 + --title/--author/--heading-level：前缀用清洗后的书名。
    let out = run_in(
        &dir,
        &[
            "compile", "--formats", "md,html", "--title", "新书名: 副题", "--author", "李四", "--heading-level", "2",
            "--out", ext.to_str().unwrap(), "--json",
        ],
    );
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["book_title"], "新书名: 副题");
    assert_eq!(d["author"], "李四");
    assert_eq!(d["heading_level"], 2);
    assert_eq!(d["prefix"], "新书名_ 副题", "Windows 非法字符 : 应换成 _");
    assert_eq!(canon(Path::new(d["out_dir"].as_str().unwrap())), canon(&ext));
    assert_eq!(d["formats"], json!(["md", "html"]));
    assert_eq!(only_file_names(&ext), vec!["新书名_ 副题.html", "新书名_ 副题.md"]);
    let md_path = ext.join("新书名_ 副题.md");
    let md = std::fs::read_to_string(&md_path).unwrap();
    let expected = r##"# 新书名: 副题

*作者：李四*

## 第一章

### 小节

正文。
"##;
    assert_eq!(md, expected, "--title/--author 进前置页；H2 章标题；正文 H1→H3");
    let html = std::fs::read_to_string(ext.join("新书名_ 副题.html")).unwrap();
    assert!(html.contains("<h1>新书名: 副题</h1>") && html.contains("<h2>第一章</h2>") && html.contains("<h3>小节</h3>"));
    assert!(html.contains("<p>正文。</p>"));
    assert!(!out_dir(&dir).exists(), "指定 --out 后不应再写工程默认 out/");

    // 3.2 --out 带已知扩展名：当文件前缀（去掉扩展名，按格式换扩展名）；父目录自动创建。
    let ext2 = tmpdir("out-ext-prefix").join("交付");
    let target = ext2.join("终稿.docx");
    let out = run_in(&dir, &["compile", "--formats", "md,docx,html", "--out", target.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["prefix"], "终稿");
    assert_eq!(canon(Path::new(env["data"]["out_dir"].as_str().unwrap())), canon(&ext2));
    assert_eq!(only_file_names(&ext2), vec!["终稿.docx", "终稿.html", "终稿.md"]);
    assert_eq!(canon(Path::new(env["data"]["outputs"][0]["path"].as_str().unwrap())), canon(&ext2.join("终稿.md")));
    let md = std::fs::read_to_string(ext2.join("终稿.md")).unwrap();
    assert_eq!(md, "# 原始工程名\n\n# 第一章\n\n## 小节\n\n正文。\n", "--title 缺省用工程标题");

    // 3.3 --out 不带已知扩展名且不存在：当输出目录，文件名用书名（工程外新目录，不登记）。
    let ext3 = tmpdir("out-newdir").join("build");
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", ext3.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(canon(Path::new(env["data"]["out_dir"].as_str().unwrap())), canon(&ext3));
    assert_eq!(only_file_names(&ext3), vec!["原始工程名.md"]);
    assert!(!dir.join(".orditex").join("compile.json").exists(), "工程外 --out 不登记产物目录");

    // 3.3b 工程内自定义目录：首次写新目录 → 登记到 .orditex/compile.json；之后可重复覆盖，
    //      且旧产物不会被后续（默认 out/ 的）编译当成章节回灌。
    let local = dir.join("dist");
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", "dist", "--json"]);
    assert_eq!(code(&out), 0, "工程内新目录应允许写: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(canon(Path::new(env["data"]["out_dir"].as_str().unwrap())), canon(&local));
    assert_eq!(only_file_names(&local), vec!["原始工程名.md"]);
    let reg_path = dir.join(".orditex").join("compile.json");
    let reg: Value = serde_json::from_str(&std::fs::read_to_string(&reg_path).expect("应登记产物目录")).unwrap();
    assert_eq!(reg["artifact_dirs"], json!(["dist/"]));
    // 第二次 --out dist：可覆盖旧产物，且旧产物不算章节。
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", "dist", "--json"]);
    assert_eq!(code(&out), 0, "已登记的产物目录应可重复覆盖: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 1, "dist/ 里的旧产物不应被当成章节");
    assert_eq!(env["data"]["skipped"], json!([]));
    // 后续默认 out/ 编译也不把 dist/ 旧产物当章节。
    let out = run_in(&dir, &["compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 1);
    let titles: Vec<&str> = env["data"]["stats"]["per_chapter"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["第一章"], "dist/ 里生成的《原始工程名.md》不得回灌进成稿");
    // 经 proj.open 把 dist/ 产物登记进 manifest 后仍不受影响：登记的产物目录永远不进成稿。
    sync(&dir);
    let out = run_in(&dir, &["compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["stats"]["chapters"], 1);
    assert_eq!(env["data"]["stats"]["per_chapter"][0]["path"], "第一章.md");

    // 3.4 --heading-level 3：章 H3、卷 H2、正文 H1→H4。
    let ext4 = tmpdir("out-levels");
    let lv3 = ext4.join("lv3.md");
    let out = run_in(&dir, &["compile", "--formats", "md", "--heading-level", "3", "--out", lv3.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(std::fs::read_to_string(&lv3).unwrap(), "# 原始工程名\n\n### 第一章\n\n#### 小节\n\n正文。\n");
    // 非法级别：参数错 = 退出码 1，不写盘。
    for bad in ["4", "0", "abc"] {
        let out = run_in(&dir, &["compile", "--formats", "md", "--heading-level", bad, "--json"]);
        assert_eq!(code(&out), 1, "--heading-level {bad} 应退出码 1: {}", stdout(&out));
        let env = envelope(&out);
        assert_eq!(env["ok"], false);
        assert_eq!(env["code"], 1);
        assert!(env["message"].as_str().unwrap().contains("heading-level"), "{}", env["message"]);
    }
    // 不支持的格式：退出码 6（unsupported_format）。
    let out = run_in(&dir, &["compile", "--formats", "md,pdf", "--json"]);
    assert_eq!(code(&out), 6, "{}", stdout(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 6);
    assert_eq!(env["slug"], "unsupported_format");

    // 3.5 --no-front-matter：不出书名/作者行，章标题起头；--author 也一起不出现。
    let nf = ext4.join("nf.md");
    let out = run_in(
        &dir,
        &["compile", "--formats", "md", "--title", "书名", "--author", "李四", "--no-front-matter", "--out", nf.to_str().unwrap(), "--json"],
    );
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["front_matter"], false);
    let md = std::fs::read_to_string(&nf).unwrap();
    assert_eq!(md, "# 第一章\n\n## 小节\n\n正文。\n");
    assert!(!md.contains("书名") && !md.contains("作者"));
    // --front-matter false 等价。
    let nf2 = ext4.join("nf2.md");
    let out = run_in(&dir, &["compile", "--formats", "md", "--front-matter", "false", "--out", nf2.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(std::fs::read_to_string(&nf2).unwrap(), "# 第一章\n\n## 小节\n\n正文。\n");

    // 3.6 --no-subheadings：删掉章内标题行（只影响产物，不改源）。
    let ns = ext4.join("ns.md");
    let out = run_in(&dir, &["compile", "--formats", "md", "--no-subheadings", "--out", ns.to_str().unwrap(), "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["subheadings"], false);
    assert_eq!(std::fs::read_to_string(&ns).unwrap(), "# 原始工程名\n\n# 第一章\n\n正文。\n");
    assert_eq!(read_rel(&dir, "第一章.md"), "# 小节\n\n正文。\n", "源文件不得被改");
    // --include-subheadings false 等价。
    let ns2 = ext4.join("ns2.md");
    let out = run_in(&dir, &["compile", "--formats", "md", "--include-subheadings", "false", "--out", ns2.to_str().unwrap()]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(std::fs::read_to_string(&ns2).unwrap(), "# 原始工程名\n\n# 第一章\n\n正文。\n");
}

// ---------------------------------------------------------------- 4. 输出守卫 + dry-run

#[test]
fn output_guard_refuses_sources_manifest_and_existing_files_and_dry_run_writes_nothing() {
    let dir = new_project("guard", "源保护");
    write_file(&dir, "第一卷/第一章.md", "原始正文，绝不能被覆盖。\n");
    write_file(&dir, "notes/artifact.html", "old");
    let before = tree_snapshot(&dir);

    // 4.1 输出路径解析后正好等于源文档 → 退出码 7（Conflict），任何文件都不动。
    let out = run_in(&dir, &["compile", "--out", &format!("{}/第一卷/第一章.md", dir.display()), "--title", "第一章", "--json"]);
    assert_eq!(code(&out), 7, "撞源文档应退出码 7: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 7);
    assert_eq!(env["slug"], "conflict");
    assert!(env["message"].as_str().unwrap().contains("拒绝覆盖源"), "{}", env["message"]);
    assert_eq!(read_rel(&dir, "第一卷/第一章.md"), "原始正文，绝不能被覆盖。\n", "源文档必须原封不动");
    assert!(!dir.join("第一卷").join("第一章.docx").exists() && !dir.join("第一卷").join("第一章.html").exists(), "被拒时不得写任何产物");
    assert_eq!(tree_snapshot(&dir), before, "被拒后工程树一个字节都不应变化");

    // 4.2 相对路径只想写 .md 也被同样的守卫拦下（--formats md）。
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", "第一卷/第一章.md", "--title", "第一章", "--json"]);
    assert_eq!(code(&out), 7, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(read_rel(&dir, "第一卷/第一章.md"), "原始正文，绝不能被覆盖。\n");

    // 4.2b 工程内源稿区目录当 --out 目录 / 直接写工程根：即使文件名不撞，也拒绝（防止产物混进源稿区）。
    let out = run_in(&dir, &["compile", "--formats", "html", "--out", "第一卷", "--json"]);
    assert_eq!(code(&out), 7, "第一卷/ 有工程节点，作为输出目录应被拒: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["slug"], "conflict");
    assert!(env["message"].as_str().unwrap().contains("拒绝覆盖源"), "{}", env["message"]);
    assert!(!dir.join("第一卷").join("源保护.docx").exists() && !dir.join("第一卷").join("源保护.html").exists());
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", ".", "--json"]);
    assert_eq!(code(&out), 7, "直接写工程根应被拒: {} / {}", stdout(&out), stderr(&out));
    assert!(envelope(&out)["message"].as_str().unwrap().contains("工程根目录"));
    assert_eq!(tree_snapshot(&dir), before, "--out 指到源稿区/工程根被拒后工程树不得变化");

    // 4.3 输出落到 .orditex 数据区 → 拒绝。
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", &format!("{}/.orditex/x.md", dir.display()), "--json"]);
    assert_eq!(code(&out), 7, "{} / {}", stdout(&out), stderr(&out));
    assert!(envelope(&out)["message"].as_str().unwrap().contains(".orditex"));
    assert!(!dir.join(".orditex").join("x.md").exists());
    let out = run_in(&dir, &["compile", "--formats", "md", "--out", &format!("{}/.orditex", dir.display()), "--json"]);
    assert_eq!(code(&out), 7, "{} / {}", stdout(&out), stderr(&out));
    assert_eq!(tree_snapshot(&dir), before, ".orditex 与工程树不得变化");

    // 4.4 工程内 out/ 之外已存在的已有文件（哪怕不是 manifest 节点）→ 拒绝覆盖。
    let out = run_in(&dir, &["compile", "--formats", "html", "--out", &format!("{}/notes/artifact.html", dir.display()), "--json"]);
    assert_eq!(code(&out), 7, "{} / {}", stdout(&out), stderr(&out));
    assert!(envelope(&out)["message"].as_str().unwrap().contains("拒绝覆盖工程内已有文件"));
    assert_eq!(read_rel(&dir, "notes/artifact.html"), "old");
    assert_eq!(tree_snapshot(&dir), before);

    // 4.5 --dry-run：照常合成、给字数/字节/计划路径，但不创建目录、不写任何文件。
    let out = run_in(&dir, &["compile", "--author", "张三", "--dry-run", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["dry_run"], true);
    assert_eq!(d["stats"]["chapters"], 1);
    assert_eq!(d["stats"]["total_words"], 10, "原始正文(4) + 绝不能(3) + 被覆盖(3) = 10；标点只作分隔");
    let outputs = d["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 3);
    for o in outputs {
        assert_eq!(o["written"], false);
        assert!(o["bytes"].as_u64().unwrap() > 0, "dry-run 也要报告将写入的字节数");
    }
    assert!(!out_dir(&dir).exists(), "dry-run 不得创建 out/ 目录");
    assert_eq!(tree_snapshot(&dir), before, "dry-run 不得改任何文件");
    let out = run_in(&dir, &["compile", "--dry-run"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let human = stdout(&out);
    assert!(human.contains("[dry-run]") && human.contains("dry-run 未写盘") && human.contains("未写入"), "{human}");
    assert!(!out_dir(&dir).exists());
    // dry-run 也先过守卫：撞源仍然退出码 7。
    let out = run_in(&dir, &["compile", "--dry-run", "--out", &format!("{}/第一卷/第一章.md", dir.display()), "--title", "第一章", "--json"]);
    assert_eq!(code(&out), 7, "{} / {}", stdout(&out), stderr(&out));

    // 4.6 正常写盘：产物只进 out/，源不动；同名旧产物再跑一次可覆盖（标题/作者改了 → 内容跟着变）。
    let out = run_in(&dir, &["compile", "--author", "张三"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let human = stdout(&out);
    assert!(human.contains("成稿「源保护」") && human.contains("1 章 / 1 卷") && human.contains("总字数 10"), "{human}");
    assert!(human.contains("[卷] 第一卷") && human.contains("第一卷/第一章.md"), "顶层文件夹=卷，人读输出应标出卷名与来源路径:\n{human}");
    assert_eq!(only_file_names(&out_dir(&dir)), vec!["源保护.docx", "源保护.html", "源保护.md"]);
    let md1 = read_rel(&dir, "out/源保护.md");
    assert_eq!(md1, "# 源保护\n\n*作者：张三*\n\n# 第一卷\n\n# 第一章\n\n原始正文，绝不能被覆盖。\n");
    assert_eq!(read_rel(&dir, "第一卷/第一章.md"), "原始正文，绝不能被覆盖。\n");
    let out = run_in(&dir, &["compile", "--author", "王五", "--json"]);
    assert_eq!(code(&out), 0, "同名旧产物在 out/ 里应允许覆盖: {}", stderr(&out));
    let md2 = read_rel(&dir, "out/源保护.md");
    assert_eq!(md2, "# 源保护\n\n*作者：王五*\n\n# 第一卷\n\n# 第一章\n\n原始正文，绝不能被覆盖。\n");
    let after = tree_snapshot(&dir);
    for (rel, bytes) in &before {
        if rel.starts_with("out/") {
            continue;
        }
        assert_eq!(after.get(rel), Some(bytes), "写盘后源/工程文件被改动: {rel}");
    }
}

// ---------------------------------------------------------------- 5. 归档 / 缺失文件

#[test]
fn archived_docs_stay_out_and_missing_files_only_warn() {
    let dir = tmpdir("archived-missing");
    let out = run_in(&dir, &["proj.new", ".", "--title", "缺失与归档"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    write_file(&dir, "甲.md", "甲文。\n");
    write_file(&dir, "乙.md", "乙文。\n");
    write_file(&dir, "丙.md", "丙文。\n");
    sync(&dir);
    let archived = archive_doc(&dir, "乙.md");
    assert_eq!(archived, ".orditex/archive/乙.md");
    // manifest 里有丙.md，但磁盘上的文件被删了（模拟丢失）：应 warning + 跳过，不崩。
    std::fs::remove_file(dir.join("丙.md")).unwrap();

    let out = run_in(&dir, &["compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "缺失文件不应让编译失败: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    let d = &env["data"];
    assert_eq!(d["stats"]["chapters"], 1);
    assert_eq!(d["stats"]["total_words"], 2, "甲文 = 2");
    assert_eq!(d["stats"]["volumes"], 0);
    assert_eq!(d["stats"]["per_chapter"][0]["title"], "甲");
    assert_eq!(d["stats"]["per_chapter"][0]["path"], "甲.md");
    let skipped: Vec<(&str, &str)> = d["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["path"].as_str().unwrap(), e["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(skipped, vec![("丙.md", "read_failed")], "归档稿不列入 skipped；缺失文件列入 reason=read_failed");
    let warnings: Vec<&str> = d["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(warnings.iter().any(|w| w.contains("丙.md") && w.contains("读取失败")), "缺失文件应进 warnings: {warnings:?}");
    assert_eq!(d["outputs"].as_array().unwrap().len(), 1);
    let md = read_rel(&dir, "out/缺失与归档.md");
    assert_eq!(md, "# 缺失与归档\n\n# 甲\n\n甲文。\n");
    assert!(!md.contains("乙文") && !md.contains("丙文"), "归档稿与缺失稿都不进成稿");

    // 人读模式也把警告打出来。
    let out = run_in(&dir, &["compile", "--formats", "md"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let human = stdout(&out);
    assert!(human.contains("警告") && human.contains("丙.md") && human.contains("读取失败"), "{human}");
}

// ---------------------------------------------------------------- 6. 别名 / help / 从 cwd 向上找工程

#[test]
fn aliases_help_and_cwd_discovery() {
    let dir = new_project("cwd-alias", "别名工程");
    write_file(&dir, "第一卷/第一章.md", "正文。\n");
    sync(&dir);

    // 6.1 不给 --dir：从 cwd（工程子目录 第一卷/）向上找 .orditex/project.json。
    let sub = dir.join("第一卷");
    let out = run_in(&sub, &["compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "从子目录向上找工程根失败: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["data"]["book_title"], "别名工程");
    assert_eq!(canon(Path::new(env["data"]["root"].as_str().unwrap())), canon(&dir));
    assert_eq!(canon(Path::new(env["data"]["out_dir"].as_str().unwrap())), canon(&out_dir(&dir)));
    assert!(out_dir(&dir).join("别名工程.md").is_file(), "产物应落在工程根 out/ 而不是 cwd");
    assert_eq!(read_rel(&dir, "out/别名工程.md"), "# 别名工程\n\n# 第一卷\n\n# 第一章\n\n正文。\n");

    // 6.2 下划线 / 点分别名：book_compile / book.compile。
    let out = run_in(&dir, &["book_compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "book_compile 别名失败: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], true);
    assert_eq!(env["data"]["stats"]["chapters"], 1);
    let out = run_in(&dir, &["book.compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "book.compile 别名失败: {} / {}", stdout(&out), stderr(&out));
    assert_eq!(envelope(&out)["data"]["stats"]["total_words"], 2);

    // 6.3 --help / help compile 都退出 0 且带头部用法；全局 --help 里也列了 compile。
    for args in [&["compile", "--help"][..], &["help", "compile"][..], &["book.compile", "--help"][..], &["help", "book_compile"][..]] {
        let out = run_in(&dir, args);
        assert_eq!(code(&out), 0, "{args:?} 应退出 0: {}", stderr(&out));
        let h = stdout(&out);
        assert!(h.contains("compile") && h.contains("--heading-level") && h.contains("--include") && h.contains("--skip"), "{args:?} 帮助缺内容:\n{h}");
    }
    let out = run_in(&dir, &["--help"]);
    assert_eq!(code(&out), 0);
    let h = stdout(&out);
    assert!(h.contains("成稿 Compile") && h.contains("compile"), "全局帮助应列出 compile:\n{h}");

    // 6.4 不是工程 → 退出码 2（not_found），JSON 失败信封。
    let plain = tmpdir("not-a-project");
    let out = run_in(&plain, &["compile", "--json"]);
    assert_eq!(code(&out), 2, "非工程目录应退出码 2: {} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    assert_eq!(env["ok"], false);
    assert_eq!(env["code"], 2);
    assert!(env["message"].as_str().unwrap().contains(".orditex/project.json"), "{}", env["message"]);
    assert_eq!(only_file_names(&plain), Vec::<String>::new(), "失败时不得在非工程目录写任何东西");
}

// ---------------------------------------------------------------- 7. 严格按 manifest / Binder 顺序（含子项顺序）

#[test]
fn follows_manifest_binder_order_not_alphabetical_or_chapter_number() {
    let dir = setup_book("binder-order");
    // 默认扫描顺序下 manifest 是 [番外.md, 第一卷(第一章,第二章), 第二卷, .orditex/archive]；
    // 手工改 manifest（等价于 GUI 里拖 Binder）：第一卷挪到最前、第二卷挪到最后、第一卷内两章对调。
    let manifest_path = dir.join(".orditex").join("project.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    {
        let roots = v["roots"].as_array_mut().unwrap();
        let pos = |roots: &[Value], path: &str| roots.iter().position(|r| r["path"] == path).unwrap();
        let first = roots.remove(pos(roots, "第一卷"));
        roots.insert(0, first);
        let second = roots.remove(pos(roots, "第二卷"));
        roots.push(second);
        for r in roots.iter_mut() {
            if r["path"] == "第一卷" {
                r["children"].as_array_mut().unwrap().reverse();
            }
        }
    }
    std::fs::write(&manifest_path, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();

    let out = run_in(&dir, &["compile", "--formats", "md", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    let per = d["stats"]["per_chapter"].as_array().unwrap();
    let titles: Vec<&str> = per.iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["第二章", "第一章", "番外", "第三章"], "章序必须跟 manifest（第一卷内已对调，第二卷挪到最后）");
    let paths: Vec<&str> = per.iter().map(|c| c["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["第一卷/第二章.md", "第一卷/第一章.md", "番外.md", "第二卷/第三章.md"]);
    let vols: Vec<&str> = per.iter().map(|c| if c["volume"].is_null() { "<none>" } else { c["volume"].as_str().unwrap() }).collect();
    assert_eq!(vols, vec!["第一卷", "第一卷", "<none>", "第二卷"]);
    let words: Vec<u64> = per.iter().map(|c| c["words"].as_u64().unwrap()).collect();
    assert_eq!(words, vec![6, 15, 4, 4]);
    assert_eq!(d["stats"]["total_words"], 29);
    assert_eq!(d["stats"]["volumes"], 2);

    let md = read_rel(&dir, "out/海风集.md");
    let expected_md = r##"# 海风集

# 第一卷

# 第二章

潮水退了。world 2026。

# 第一章

## 清晨

海风很咸。

### 潮声

- 拾贝

```rust
# 注释不动
```

# 番外

无卷章节。

# 第二卷

# 第三章

归途很长。
"##;
    assert_eq!(md, expected_md);
}

// ---------------------------------------------------------------- 8. CLI 图片透传（F-14 管线）

fn b64_decode(s: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        if b == b'=' {
            break;
        }
        if b.is_ascii_whitespace() {
            continue;
        }
        let v = T.iter().position(|&c| c == b).unwrap_or_else(|| panic!("base64 非法字符 {:?}", b as char)) as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits).wrapping_sub(1);
        }
    }
    out
}

/// 1x1 真 PNG（RGBA）。
const DOT_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

#[test]
fn cli_compile_passes_image_context_into_docx_and_html() {
    let dir = new_project("images", "图文集");
    let png = b64_decode(DOT_PNG_B64);
    let img_abs = dir.join("images").join("dot.png");
    std::fs::create_dir_all(img_abs.parent().unwrap()).unwrap();
    std::fs::write(&img_abs, &png).unwrap();
    write_file(&dir, "第一章.md", "图文正文。\n\n![点](images/dot.png)\n\n收尾。\n");
    write_file(&dir, "第二章.md", "缺图章。\n\n![缺](images/nope.png)\n");
    sync(&dir);

    let out = run_in(&dir, &["compile", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];
    assert_eq!(d["stats"]["chapters"], 2);
    // 口径 = 源 md 原文上的 count_words（与 doc.stat 相同）：图片语法里的 URL 片段也算拉丁词。
    // 第一章：图文正文(4)+点(1)+images(1)+dot(1)+png(1)+收尾(2)=10；第二章：缺图章(3)+缺(1)+images+nope+png(3)=7。
    assert_eq!(d["stats"]["total_words"], 17);
    // 源 md 里的图片引用原样保留（不重写成绝对路径 / data URI）。
    let md = read_rel(&dir, "out/图文集.md");
    assert!(md.contains("![点](images/dot.png)") && md.contains("![缺](images/nope.png)"), "{md}");

    // docx：真图进 word/media（逐字节一致），缺图降级进 warnings（不失败）。
    let docx = std::fs::read(out_dir(&dir).join("图文集.docx")).unwrap();
    let names = orditex_convert::docx::pkg::entry_names(&docx).expect("docx 应是合法 zip");
    assert!(names.iter().any(|n| n == "word/media/image1.png"), "应有内嵌媒体: {names:?}");
    let media = orditex_convert::docx::pkg::read_entry(&docx, "word/media/image1.png").unwrap().unwrap();
    assert_eq!(media, png, "docx 内嵌图片应与工程里的源图逐字节一致");
    let document = String::from_utf8(orditex_convert::docx::pkg::read_entry(&docx, "word/document.xml").unwrap().unwrap()).unwrap();
    assert!(document.contains("<w:drawing>") && document.contains("<pic:pic>"));
    let warnings: Vec<&str> = d["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect();
    assert!(
        warnings.iter().any(|w| w.contains("nope.png") && w.contains("未导出")),
        "缺少的图片应并入 warnings: {warnings:?}"
    );
    assert!(!warnings.iter().any(|w| w.contains("dot.png")), "存在的图片不应告警: {warnings:?}");

    // html：好图内嵌 base64（解码 == 源图），缺图不产生坏 data URI。
    let html = read_rel(&dir, "out/图文集.html");
    let needle = "src=\"data:image/png;base64,";
    let start = html.find(needle).unwrap_or_else(|| panic!("html 未内嵌图片: {html}")) + needle.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("data URI 未闭合");
    assert_eq!(b64_decode(&rest[..end]), png, "html data URI 解码应与源图逐字节一致");
    assert!(html.contains("alt=\"点\"") && html.contains("<p>图文正文。</p>") && html.contains("<p>缺图章。</p>"));
    assert_eq!(html.matches("data:image/png;base64,").count(), 1, "缺图不应生成第二个 data URI");
    assert!(html.contains("<h1>图文集</h1>") && html.contains("<h1>第一章</h1>") && html.contains("<h1>第二章</h1>"));
}

#[test]
fn cli_compile_prefers_project_root_image_then_chapter_fallback() {
    let dir = new_project("images-chapter-dirs", "归图书");
    let base = b64_decode(DOT_PNG_B64);
    let mut root_png = base.clone();
    root_png.extend_from_slice(b"-ROOT");
    let mut vol1_png = base.clone();
    vol1_png.extend_from_slice(b"-VOL1");
    let mut vol2_png = base.clone();
    vol2_png.extend_from_slice(b"-VOL2");
    let mut local_png = base.clone();
    local_png.extend_from_slice(b"-VOL1LOCAL");
    std::fs::write(dir.join("img.png"), &root_png).unwrap();
    for (rel, bytes) in [("卷一/img.png", &vol1_png), ("卷二/img.png", &vol2_png), ("卷一/local.png", &local_png)] {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    write_file(&dir, "根章.md", "根图。\n\n![根图](img.png)\n");
    write_file(&dir, "卷一/第一章.md", "卷一图。\n\n![卷一图](img.png)\n");
    write_file(&dir, "卷二/第二章.md", "卷二图。\n\n![卷二图](img.png)\n");
    write_file(&dir, "卷一/第四章.md", "章节回退图。\n\n![章节本地](local.png)\n");
    sync(&dir);
    let out = run_in(&dir, &["compile", "--json"]);
    assert_eq!(code(&out), 0, "{} / {}", stdout(&out), stderr(&out));
    let env = envelope(&out);
    let d = &env["data"];

    let md = read_rel(&dir, "out/归图书.md");
    assert_eq!(md.matches("](img.png)").count(), 3, "三章源引用都应保留原相对路径: {md}");
    assert_eq!(md.matches("](local.png)").count(), 1, "章节回退引用也保留原相对路径: {md}");
    assert!(!md.contains("卷一/img.png") && !md.contains("卷二/img.png") && !md.contains("卷一/local.png"), "编译 Markdown 不写解析前缀: {md}");

    let docx = std::fs::read(out_dir(&dir).join("归图书.docx")).unwrap();
    let mut names: Vec<String> = orditex_convert::docx::pkg::entry_names(&docx).unwrap()
        .into_iter().filter(|n| n.starts_with("word/media/")).collect();
    names.sort();
    assert_eq!(names.len(), 4, "三章 img.png 加一章 local.png 共四张图: {names:?}");
    let mut got: Vec<Vec<u8>> = names.iter()
        .map(|n| orditex_convert::docx::pkg::read_entry(&docx, n).unwrap().unwrap()).collect();
    let mut want = vec![root_png.clone(), root_png.clone(), root_png.clone(), local_png.clone()];
    got.sort();
    want.sort();
    assert_eq!(got, want, "同名 img.png 按工程根优先都取根图；只有根目录没有的 local.png 才回退卷一章节目录");

    let html = read_rel(&dir, "out/归图书.html");
    let needle = "src=\"data:image/png;base64,";
    let mut embedded = Vec::new();
    let mut rest = html.as_str();
    while let Some(i) = rest.find(needle) {
        let after = &rest[i + needle.len()..];
        let end = after.find('"').expect("data URI 未闭合");
        embedded.push(b64_decode(&after[..end]));
        rest = &after[end + 1..];
    }
    embedded.sort();
    assert_eq!(embedded, want, "HTML 四张块图解码后应按工程根优先 + 章节回退");
    assert!(d["warnings"].as_array().unwrap().is_empty(), "四张图片都存在不应有缺图 warning: {}", d["warnings"]);
}