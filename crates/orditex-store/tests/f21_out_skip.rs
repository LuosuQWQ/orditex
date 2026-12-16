//! F-21 存储层验收：成稿产物目录（顶层 `out/` 与 `.orditex/compile.json` 的 `artifact_dirs`）
//! 不参与工程扫描登记。
//!
//! 只走公开 API：Project::create / open / rescan / save / docs / node / report。
//! 覆盖：create / open / rescan / 落盘后重开；正常源稿不被误伤；嵌套产物目录；
//! 坏 JSON / 类型不对 / 越界与绝对路径条目；旧 manifest 已被产物污染时的保留与报告。

use std::path::{Path, PathBuf};

use orditex_core::layout::{ManifestNode, NodeKind, NodeMeta};
use orditex_store::{remove_dir_all_force, Project};

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f21-out-skip");
    let _ = std::fs::create_dir_all(&base);
    let dir = base.join(format!("{tag}-{}", std::process::id()));
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(dir: &Path, rel: &str, body: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, body).unwrap();
}

fn registry_path(dir: &Path) -> PathBuf {
    dir.join(".orditex").join("compile.json")
}

fn write_registry(dir: &Path, json: &str) {
    write_file(dir, ".orditex/compile.json", json);
}

fn manifest_raw(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn docs_sorted(list: &[&str]) -> Vec<String> {
    sorted(list.iter().map(|s| s.to_string()).collect())
}

fn is_out_path(rel: &str) -> bool {
    rel == "out" || rel.starts_with("out/")
}

// ---------------------------------------------------------------- 顶层 out/

#[test]
fn top_level_out_is_never_registered_on_create_open_and_rescan() {
    let dir = tmpdir("out");
    // 正常源稿：根目录 / 子目录 / 子目录里名叫 out 的普通文件夹 / outline.md / outline/ 都不该被误伤
    write_file(&dir, "序章.md", "# 序章\n");
    write_file(&dir, "第一卷/第一章.md", "# 第一章\n");
    write_file(&dir, "第一卷/out/番外.md", "# 番外\n");
    write_file(&dir, "outline.md", "# 大纲\n");
    write_file(&dir, "outline/说明.md", "# 说明\n");
    // 成稿产物：create 时磁盘上已经有 out/（工程先建、产物后写 -> 下一次 create/open 都必须跳过）
    write_file(&dir, "out/成稿.md", "# 成稿\n");
    write_file(&dir, "out/成稿.docx", "PK-docx");
    write_file(&dir, "out/sub/更深.md", "# 更深\n");
    write_file(&dir, "out/sub/封面.png", "png");

    let normal_docs = docs_sorted(&[
        "outline.md",
        "outline/说明.md",
        "序章.md",
        "第一卷/out/番外.md",
        "第一卷/第一章.md",
    ]);
    let mut p = Project::create(&dir, "海风集").unwrap();
    assert_eq!(
        p.docs(),
        normal_docs,
        "正常源稿（含 第一卷/out/ 与 outline.md）要照常登记，顶层 out/ 不登记"
    );
    for rel in [
        "out",
        "out/成稿.md",
        "out/成稿.docx",
        "out/sub",
        "out/sub/更深.md",
        "out/sub/封面.png",
    ] {
        assert!(p.node(rel).is_none(), "out 产物不该成为节点: {rel}");
    }
    assert!(
        p.report().added.iter().all(|a| !is_out_path(a)),
        "create 的 added 混进了 out: {:?}",
        p.report().added
    );
    assert_eq!(
        sorted(p.report().added.clone()),
        docs_sorted(&[
            "outline",
            "outline.md",
            "outline/说明.md",
            "序章.md",
            "第一卷",
            "第一卷/out",
            "第一卷/out/番外.md",
            "第一卷/第一章.md",
        ])
    );
    assert_eq!(p.report().docs, 5);
    assert_eq!(p.report().folders, 3, "outline / 第一卷 / 第一卷/out 三个普通文件夹");
    assert_eq!(p.report().externals, 0, "out 里的 docx / png 不算外部资源");
    assert!(!registry_path(&dir).exists(), "存储层不创建 compile.json");
    let raw = manifest_raw(&dir);
    for needle in ["成稿", "更深", "封面.png", "out/sub", "\"path\": \"out\""] {
        assert!(!raw.contains(needle), "manifest 不应写入 out 产物 {needle}: {raw}");
    }
    p.save().unwrap();

    // 编译出成稿之后：再 open（等价于 open_and_sync 的读取阶段）不再补登记产物
    write_file(&dir, "out/海风集.md", "# 海风集\n");
    write_file(&dir, "out/海风集.docx", "PK-docx2");
    write_file(&dir, "out/第二卷/新章.md", "# 新章\n");
    write_file(&dir, "out/插图/封面.png", "png");
    let mut p = Project::open(&dir).unwrap();
    assert!(p.report().added.is_empty(), "out 产物进了 added: {:?}", p.report().added);
    assert!(p.report().missing.is_empty(), "missing: {:?}", p.report().missing);
    assert!(p.report().is_clean(), "{:?}", p.report());
    assert_eq!(p.docs(), normal_docs);
    for rel in [
        "out",
        "out/海风集.md",
        "out/海风集.docx",
        "out/第二卷",
        "out/第二卷/新章.md",
        "out/插图",
        "out/插图/封面.png",
    ] {
        assert!(p.node(rel).is_none(), "新产物不该成为节点: {rel}");
    }
    assert_eq!(p.report().docs, 5);
    assert_eq!(p.report().externals, 0);

    // 同进程 rescan：同样不新增
    p.rescan().unwrap();
    assert!(p.report().added.is_empty(), "rescan 的 added 混进产物: {:?}", p.report().added);
    assert!(p.report().missing.is_empty());
    assert_eq!(p.docs(), normal_docs);

    // out 里继续落新产物 + 正常区域新增一章：added 只报正常节点（含新文件夹）
    write_file(&dir, "out/再版.md", "# 再版\n");
    write_file(&dir, "out/第三卷/插图.png", "png");
    write_file(&dir, "第二卷/第一章.md", "# 第一章\n");
    p.rescan().unwrap();
    assert_eq!(
        sorted(p.report().added.clone()),
        docs_sorted(&["第二卷", "第二卷/第一章.md"])
    );
    assert!(p.report().added.iter().all(|a| !is_out_path(a)));
    let mut expected = normal_docs.clone();
    expected.extend(docs_sorted(&["第二卷/第一章.md"]));
    let expected = sorted(expected);
    assert_eq!(p.docs(), expected);
    assert!(p.node("out/再版.md").is_none());
    assert!(p.node("out/第三卷").is_none());
    assert!(p.node("out/第三卷/插图.png").is_none());
    p.save().unwrap();

    // 落盘后重新打开：manifest 干净、不反弹
    let raw = manifest_raw(&dir);
    for needle in [
        "成稿",
        "海风集.md",
        "海风集.docx",
        "再版",
        "新章",
        "更深",
        "out/sub",
        "out/第二卷",
        "out/插图",
        "out/第三卷",
        "\"path\": \"out\"",
    ] {
        assert!(!raw.contains(needle), "manifest 不应写入 out 产物 {needle}: {raw}");
    }
    let p = Project::open(&dir).unwrap();
    assert!(p.report().is_clean(), "{:?}", p.report());
    assert_eq!(p.docs(), expected);
    assert!(!registry_path(&dir).exists(), "整个流程都不该由存储层创建 compile.json");
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- compile.json 的 artifact_dirs

#[test]
fn compile_json_artifact_dirs_are_skipped_as_a_whole_tree() {
    let dir = tmpdir("dist");
    // 建工程时产物目录还没登记：只有普通源稿目录
    write_file(&dir, "正文/第一章.md", "# 第一章\n");
    write_file(&dir, "build/说明.md", "# 说明\n");
    write_file(&dir, "distro/发行说明.md", "# 发行\n");
    let p = Project::create(&dir, "海风集").unwrap();
    assert_eq!(
        p.docs(),
        docs_sorted(&["build/说明.md", "distro/发行说明.md", "正文/第一章.md"])
    );
    assert_eq!(p.node("build").map(|n| n.kind), Some(NodeKind::Folder));

    // 模拟 orditex compile --out dist 成功后由 compile 登记（存储层只读不写）
    let registry = "{\n  \"version\": 1,\n  \"artifact_dirs\": [\"dist/\", \"build/out/\"]\n}\n";
    write_registry(&dir, registry);

    // 产物落盘：顶层 dist/ 整棵、嵌套 build/out/ 整棵；里面 md / docx / png / 多级子目录都有
    write_file(&dir, "dist/成稿.md", "# 成稿\n");
    write_file(&dir, "dist/成稿.docx", "PK-docx");
    write_file(&dir, "dist/sub/深层.md", "# 深层\n");
    write_file(&dir, "dist/sub/封面.png", "png");
    write_file(&dir, "build/out/成稿.md", "# 成稿\n");
    write_file(&dir, "build/out/成稿.docx", "PK-docx");
    write_file(&dir, "build/out/a/b/c/很深.md", "# 很深\n");
    // 非产物目录照常登记：build/ 本身是普通目录（只跳过它的 out/ 子树），
    // 名字以 dist 开头的 distro/ 也不能被误伤
    write_file(&dir, "build/第二章.md", "# 第二章\n");
    write_file(&dir, "drafts/草稿.md", "# 草稿\n");

    let mut p = Project::open(&dir).unwrap();
    let expected = docs_sorted(&[
        "build/第二章.md",
        "build/说明.md",
        "drafts/草稿.md",
        "distro/发行说明.md",
        "正文/第一章.md",
    ]);
    assert_eq!(p.docs(), expected);
    for rel in [
        "dist",
        "dist/成稿.md",
        "dist/成稿.docx",
        "dist/sub",
        "dist/sub/深层.md",
        "dist/sub/封面.png",
        "build/out",
        "build/out/成稿.md",
        "build/out/成稿.docx",
        "build/out/a",
        "build/out/a/b",
        "build/out/a/b/c",
        "build/out/a/b/c/很深.md",
    ] {
        assert!(p.node(rel).is_none(), "产物目录里的东西不该成为节点: {rel}");
    }
    assert_eq!(p.node("build").map(|n| n.kind), Some(NodeKind::Folder));
    assert!(p.node("build/第二章.md").is_some());
    assert_eq!(
        p.node("distro").map(|n| n.kind),
        Some(NodeKind::Folder),
        "distro/ 不是 dist/ 的前缀匹配"
    );
    let is_artifact = |rel: &str| {
        rel == "dist" || rel.starts_with("dist/") || rel == "build/out" || rel.starts_with("build/out/")
    };
    assert!(
        p.report().added.iter().all(|a| !is_artifact(a)),
        "added 混进产物: {:?}",
        p.report().added
    );
    assert_eq!(
        sorted(p.report().added.clone()),
        docs_sorted(&["build/第二章.md", "drafts", "drafts/草稿.md"])
    );
    assert!(p.report().missing.is_empty(), "{:?}", p.report().missing);
    assert_eq!(p.report().docs, 5);
    assert_eq!(p.report().folders, 4, "build / distro / drafts / 正文");
    assert_eq!(p.report().externals, 0);
    p.save().unwrap();

    // 存储层只读 compile.json：一个字节都没动
    assert_eq!(std::fs::read_to_string(registry_path(&dir)).unwrap(), registry);
    let raw = manifest_raw(&dir);
    for needle in ["成稿", "深层", "很深", "封面.png", "\"path\": \"dist\"", "dist/", "build/out"] {
        assert!(!raw.contains(needle), "manifest 不应写入产物 {needle}: {raw}");
    }

    // 重新打开：已落盘的 manifest 稳定，不补登记
    let mut p = Project::open(&dir).unwrap();
    assert!(p.report().is_clean(), "{:?}", p.report());
    assert_eq!(p.docs(), expected);

    // 再编译出新产物 + 正常区域新增源稿 -> rescan 只报正常源稿
    write_file(&dir, "dist/再版.docx", "PK");
    write_file(&dir, "dist/再版/插图.png", "png");
    write_file(&dir, "dist/新的一卷/章.md", "# 章\n");
    write_file(&dir, "build/out/再版.md", "# 再版\n");
    write_file(&dir, "build/out/新目录/sub/再深.md", "# 再深\n");
    write_file(&dir, "build/第三章.md", "# 第三章\n");
    write_file(&dir, "正文/第二章.md", "# 第二章\n");
    p.rescan().unwrap();
    assert_eq!(
        sorted(p.report().added.clone()),
        docs_sorted(&["build/第三章.md", "正文/第二章.md"])
    );
    assert!(p.report().added.iter().all(|a| !is_artifact(a)));
    let expected2 = docs_sorted(&[
        "build/第二章.md",
        "build/第三章.md",
        "build/说明.md",
        "drafts/草稿.md",
        "distro/发行说明.md",
        "正文/第一章.md",
        "正文/第二章.md",
    ]);
    assert_eq!(p.docs(), expected2);
    for rel in [
        "dist/再版.docx",
        "dist/再版",
        "dist/再版/插图.png",
        "dist/新的一卷",
        "dist/新的一卷/章.md",
        "build/out/再版.md",
        "build/out/新目录",
        "build/out/新目录/sub",
        "build/out/新目录/sub/再深.md",
    ] {
        assert!(p.node(rel).is_none(), "新产物不该成为节点: {rel}");
    }
    assert_eq!(p.report().docs, 7);
    assert_eq!(p.report().externals, 0);
    p.save().unwrap();
    assert_eq!(std::fs::read_to_string(registry_path(&dir)).unwrap(), registry);

    // 再 rescan 一次：没有新东西，added 为空
    p.rescan().unwrap();
    assert!(p.report().added.is_empty(), "{:?}", p.report().added);
    assert!(p.report().missing.is_empty());
    let p = Project::open(&dir).unwrap();
    assert!(p.report().is_clean(), "{:?}", p.report());
    assert_eq!(p.docs(), expected2);
    remove_dir_all_force(&dir);
}

#[test]
fn artifact_dir_entries_are_normalized_safely() {
    let dir = tmpdir("normalize");
    write_file(&dir, "正文.md", "# 正文\n");
    let _ = Project::create(&dir, "海风集").unwrap();
    // 手写登记的小变体：带 ./ 前缀、漏尾 /、Windows 反斜杠、大小写混写、中文嵌套 —— 都按目录认
    let registry = r#"{"version":1,"artifact_dirs":["./dist/","build\\out","笔记/草稿/","ARCHIVE/Sub/"]}"#;
    write_registry(&dir, registry);
    write_file(&dir, "dist/成稿.md", "# 成稿\n");
    write_file(&dir, "dist/子/深.md", "# 深\n");
    write_file(&dir, "build/out/成稿.md", "# 成稿\n");
    write_file(&dir, "build/源.md", "# 源\n");
    write_file(&dir, "笔记/草稿/废稿.md", "# 废稿\n");
    write_file(&dir, "笔记/正式/稿.md", "# 稿\n");
    write_file(&dir, "Archive/Sub/产物.md", "# 产物\n");
    write_file(&dir, "Archive/普通.md", "# 普通\n");

    let p = Project::open(&dir).unwrap();
    assert_eq!(
        p.docs(),
        docs_sorted(&["build/源.md", "Archive/普通.md", "笔记/正式/稿.md", "正文.md"])
    );
    for rel in [
        "dist",
        "dist/成稿.md",
        "dist/子",
        "dist/子/深.md",
        "build/out",
        "build/out/成稿.md",
        "笔记/草稿",
        "笔记/草稿/废稿.md",
        "Archive/Sub",
        "Archive/Sub/产物.md",
    ] {
        assert!(p.node(rel).is_none(), "应整棵跳过的产物目录节点: {rel}");
    }
    assert_eq!(p.node("笔记").map(|n| n.kind), Some(NodeKind::Folder));
    assert!(p.node("Archive/普通.md").is_some(), "只跳过登记的 Archive/Sub，不跳过父目录 Archive");
    assert!(p.report().missing.is_empty());
    assert_eq!(std::fs::read_to_string(registry_path(&dir)).unwrap(), registry);
    remove_dir_all_force(&dir);
}

#[test]
fn missing_or_bad_compile_json_is_ignored_without_error() {
    // 没有 compile.json：dist/ 只是普通目录（没登记就不是产物目录）
    let dir = tmpdir("no-registry");
    write_file(&dir, "正文.md", "# 正文\n");
    let _ = Project::create(&dir, "海风集").unwrap();
    write_file(&dir, "dist/成稿.md", "# 成稿\n");
    let p = Project::open(&dir).unwrap();
    assert_eq!(p.docs(), docs_sorted(&["dist/成稿.md", "正文.md"]));
    assert!(p.node("dist").is_some());
    assert!(!registry_path(&dir).exists(), "存储层不创建 compile.json");
    remove_dir_all_force(&dir);

    // 坏文件 / 类型不对：当成没登记，不报错、不挡打开、不改写原文件
    let cases: &[(&str, &str)] = &[
        ("broken", "{ not json"),
        ("empty", ""),
        ("array", "[]"),
        ("null", "null"),
        ("string", "\"dist/\""),
        ("missing-field", "{\"version\":1}"),
        ("dirs-string", "{\"version\":1,\"artifact_dirs\":\"dist/\"}"),
        ("dirs-object", "{\"version\":1,\"artifact_dirs\":{\"dist\":\"/\"}}"),
        ("dirs-null", "{\"version\":1,\"artifact_dirs\":null}"),
        ("empty-array", "{\"version\":1,\"artifact_dirs\":[]}"),
        (
            "non-strings",
            "{\"version\":1,\"artifact_dirs\":[123,null,true,[\"dist/\"],{\"d\":\"dist/\"}]}",
        ),
        ("truncated", "{\"version\":1,\"artifact_dirs\":[\"dist/\"\""),
    ];
    for (tag, registry) in cases {
        let dir = tmpdir(&format!("bad-{tag}"));
        write_file(&dir, "正文.md", "# 正文\n");
        let _ = Project::create(&dir, "海风集").unwrap();
        write_registry(&dir, registry);
        write_file(&dir, "dist/成稿.md", "# 成稿\n");
        write_file(&dir, "dist/成稿.docx", "PK-docx");
        let mut p = Project::open(&dir)
            .unwrap_or_else(|e| panic!("坏 compile.json（{tag}）挡住了 open: {e:?}"));
        assert_eq!(
            p.docs(),
            docs_sorted(&["dist/成稿.md", "正文.md"]),
            "case {tag}: 坏登记应被忽略，dist 照常登记"
        );
        assert_eq!(
            p.node("dist/成稿.docx").map(|n| n.kind),
            Some(NodeKind::External),
            "case {tag}"
        );
        assert_eq!(
            sorted(p.report().added.clone()),
            docs_sorted(&["dist", "dist/成稿.docx", "dist/成稿.md"]),
            "case {tag}"
        );
        assert!(p.report().missing.is_empty(), "case {tag}");
        p.save().unwrap();
        assert_eq!(
            std::fs::read_to_string(registry_path(&dir)).unwrap(),
            *registry,
            "case {tag}: 存储层改写了 compile.json"
        );
        let p = Project::open(&dir).unwrap();
        assert!(p.report().is_clean(), "case {tag}: {:?}", p.report());
        assert_eq!(p.docs(), docs_sorted(&["dist/成稿.md", "正文.md"]), "case {tag}");
        remove_dir_all_force(&dir);
    }
}

#[test]
fn forged_artifact_dirs_are_ignored_and_never_escape_or_skip_unrelated_dirs() {
    let dir = tmpdir("forged");
    let base = dir.parent().unwrap().to_path_buf();
    let outside_name = format!("outside-{}", std::process::id());
    let outside = base.join(&outside_name);
    remove_dir_all_force(&outside);
    write_file(&outside, "外界.md", "# 工程外\n");
    write_file(&dir, "正文.md", "# 正文\n");
    let _ = Project::create(&dir, "海风集").unwrap();

    let forged = serde_json::json!({
        "version": 1,
        "artifact_dirs": [
            "../",
            format!("../{outside_name}/"),
            "../../",
            "/abs/",
            "C:/Windows/",
            "C:\\Windows\\",
            "\\\\server\\share\\",
            "a/../../b/",
            "稿/../书稿/",
            "./",
            "",
            ".orditex/",
            "ok/",
            123,
            null,
            ["dist/"],
            "Dist/sub/"
        ]
    });
    let registry = format!("{}\n", serde_json::to_string_pretty(&forged).unwrap());
    write_registry(&dir, &registry);

    // 注册表写好之后才落盘的源稿 / 产物
    write_file(&dir, "dist/成稿.md", "# 成稿\n"); // 登记的只有 Dist/sub/：dist/ 本身照常登记
    write_file(&dir, "书稿/源稿.md", "# 源稿\n"); // 稿/../书稿/ 必须整条忽略，不能折叠成 书稿/
    write_file(&dir, "a/b/稿.md", "# 稿\n"); // a/../../b/ 同理
    write_file(&dir, "ok/产物.md", "# 产物\n"); // 合法项 ok/ 与伪造项混在一起仍生效：整棵跳过
    write_file(&dir, "ok/子/深.md", "# 深\n");
    write_file(&dir, "ok/成稿.docx", "PK");
    write_file(&dir, "Dist/sub/产物.md", "# 产物\n"); // 小写归一后等于登记项 dist/sub
    write_file(&dir, "dist/普通.md", "# 普通\n"); // dist/ 本身不是产物目录：只跳过登记的 dist/sub

    let normal_docs = docs_sorted(&[
        "a/b/稿.md",
        "dist/成稿.md",
        "dist/普通.md",
        "书稿/源稿.md",
        "正文.md",
    ]);
    let mut p = Project::open(&dir).unwrap();
    assert_eq!(p.docs(), normal_docs);
    for rel in [
        "ok",
        "ok/产物.md",
        "ok/子",
        "ok/子/深.md",
        "ok/成稿.docx",
        "Dist/sub",
        "Dist/sub/产物.md",
    ] {
        assert!(p.node(rel).is_none(), "合法产物目录里的东西不该登记: {rel}");
    }
    assert!(p.node("a/b/稿.md").is_some(), "越界条目不能折叠成 b/ 来误伤");
    assert!(p.node("书稿/源稿.md").is_some(), "带 .. 的条目整条忽略");
    // 工程外文件从未进入 manifest，也没有被改动
    let raw = manifest_raw(&dir);
    assert!(!raw.contains("外界"), "工程外文件被扫进了 manifest: {raw}");
    assert_eq!(std::fs::read_to_string(outside.join("外界.md")).unwrap(), "# 工程外\n");
    // added 里只有正常新增，没有 ok/ 与 Dist/sub
    assert!(
        p.report().added.iter().all(|a| !(a == "ok"
            || a.starts_with("ok/")
            || a == "Dist/sub"
            || a.starts_with("Dist/sub/"))),
        "added: {:?}",
        p.report().added
    );
    for rel in ["书稿/源稿.md", "a/b/稿.md", "dist/成稿.md", "dist/普通.md"] {
        assert!(p.report().added.iter().any(|a| a == rel), "正常源稿漏登记 {rel}: {:?}", p.report().added);
    }
    assert!(p.report().missing.is_empty());
    p.save().unwrap();
    assert_eq!(
        std::fs::read_to_string(registry_path(&dir)).unwrap(),
        registry,
        "存储层只读 compile.json"
    );
    let p = Project::open(&dir).unwrap();
    assert!(p.report().is_clean(), "{:?}", p.report());
    assert_eq!(p.docs(), normal_docs);
    remove_dir_all_force(&dir);
    remove_dir_all_force(&outside);
}

// ---------------------------------------------------------------- 旧 manifest 已被污染

fn mk(path: &str, kind: NodeKind, children: Vec<ManifestNode>) -> ManifestNode {
    let title = path.rsplit('/').next().unwrap().to_string();
    ManifestNode { path: path.to_string(), title, kind, meta: NodeMeta::default(), children }
}

#[test]
fn legacy_polluted_manifest_nodes_are_preserved_and_not_reported_as_missing() {
    let dir = tmpdir("legacy");
    write_file(&dir, "第一章.md", "海风很咸。\n");
    write_file(&dir, "第二章.md", "潮水退了。\n");
    let mut p = Project::create(&dir, "旧工程").unwrap();
    {
        let first = p.manifest_mut().roots.iter_mut().find(|n| n.path == "第一章.md").unwrap();
        first.title = "第一章·起风".into();
        first.meta.label = Some("进行中".into());
    }
    // 模拟旧版本（F-21 修复前）被产物污染过的 manifest：out/ 根节点与 dist/ 产物节点
    p.manifest_mut().roots.push(mk(
        "out",
        NodeKind::Folder,
        vec![
            mk("out/成稿.md", NodeKind::Doc, vec![]),
            mk("out/成稿.docx", NodeKind::External, vec![]),
            mk("out/sub", NodeKind::Folder, vec![mk("out/sub/更深.md", NodeKind::Doc, vec![])]),
        ],
    ));
    p.manifest_mut().roots.push(mk(
        "dist",
        NodeKind::Folder,
        vec![
            mk("dist/成稿.md", NodeKind::Doc, vec![]),
            mk("dist/成稿.docx", NodeKind::External, vec![]),
        ],
    ));
    p.save().unwrap();

    // 旧工程磁盘上的产物还在；dist/ 已由 compile 登记为自定义产物目录
    write_file(&dir, "out/成稿.md", "# 成稿\n");
    write_file(&dir, "out/成稿.docx", "PK");
    write_file(&dir, "out/sub/更深.md", "# 更深\n");
    write_file(&dir, "dist/成稿.md", "# 成稿\n");
    write_file(&dir, "dist/成稿.docx", "PK");
    write_registry(&dir, "{\"version\":1,\"artifact_dirs\":[\"dist/\"]}\n");

    let mut again = Project::open(&dir)
        .unwrap_or_else(|e| panic!("旧 manifest 里的产物节点不该让 open 失败: {e:?}"));
    assert!(
        again.report().added.is_empty(),
        "旧产物节点被当成新增/重新登记: {:?}",
        again.report().added
    );
    assert!(
        again.report().missing.is_empty(),
        "产物目录下的旧节点被误报 missing: {:?}",
        again.report().missing
    );
    assert!(again.report().is_clean(), "{:?}", again.report());
    // 旧节点原样保留（不自动删除用户数据 / 旧数据）
    for rel in [
        "out",
        "out/成稿.md",
        "out/成稿.docx",
        "out/sub",
        "out/sub/更深.md",
        "dist",
        "dist/成稿.md",
        "dist/成稿.docx",
    ] {
        assert!(again.node(rel).is_some(), "旧节点被自动删了: {rel}");
    }
    assert_eq!(again.node("out").map(|n| n.kind), Some(NodeKind::Folder));
    assert_eq!(again.node("out").unwrap().children.len(), 3);
    assert_eq!(again.node("out/sub").unwrap().children.len(), 1);
    assert_eq!(again.node("out/成稿.docx").map(|n| n.kind), Some(NodeKind::External));
    assert_eq!(again.node("dist").unwrap().children.len(), 2);
    // 别的节点与用户改过的数据原封不动
    let first = again.node("第一章.md").unwrap();
    assert_eq!(first.title, "第一章·起风");
    assert_eq!(first.meta.label.as_deref(), Some("进行中"));
    assert!(again.node("第二章.md").is_some());
    // 保留的旧产物节点仍在 docs() 里（保留不动）；新扫描不再新增
    assert!(again.docs().contains(&"out/成稿.md".to_string()));
    again.save().unwrap();
    let raw = manifest_raw(&dir);
    for needle in [
        "\"path\": \"out\"",
        "out/成稿.md",
        "out/成稿.docx",
        "out/sub/更深.md",
        "\"path\": \"dist\"",
        "dist/成稿.md",
        "dist/成稿.docx",
        "第一章·起风",
        "进行中",
        "第二章.md",
    ] {
        assert!(raw.contains(needle), "落盘后旧数据丢了 {needle}: {raw}");
    }

    // 旧工程之后新编译出的产物：不再登记（out/ 与 dist/ 都按产物目录整棵跳过）
    write_file(&dir, "out/新成稿.md", "# 新成稿\n");
    write_file(&dir, "out/新目录/稿.md", "# 稿\n");
    write_file(&dir, "out/新图.png", "png");
    write_file(&dir, "dist/新版.md", "# 新版\n");
    write_file(&dir, "dist/新版.docx", "PK");
    let mut third = Project::open(&dir).unwrap();
    assert!(third.report().added.is_empty(), "新产物又被登记了: {:?}", third.report().added);
    assert!(third.report().missing.is_empty(), "{:?}", third.report().missing);
    for rel in [
        "out/新成稿.md",
        "out/新目录",
        "out/新目录/稿.md",
        "out/新图.png",
        "dist/新版.md",
        "dist/新版.docx",
    ] {
        assert!(third.node(rel).is_none(), "新产物不该登记: {rel}");
    }
    for rel in [
        "out",
        "out/成稿.md",
        "out/成稿.docx",
        "out/sub/更深.md",
        "dist",
        "dist/成稿.md",
        "dist/成稿.docx",
        "第一章.md",
        "第二章.md",
    ] {
        assert!(third.node(rel).is_some(), "旧节点丢了: {rel}");
    }
    third.rescan().unwrap();
    assert!(third.report().added.is_empty(), "rescan: {:?}", third.report().added);
    assert!(third.report().missing.is_empty(), "rescan: {:?}", third.report().missing);
    third.save().unwrap();
    let raw = manifest_raw(&dir);
    for needle in ["新成稿", "新目录", "新图", "新版"] {
        assert!(!raw.contains(needle), "manifest 写进了新产物 {needle}");
    }
    remove_dir_all_force(&dir);
}
