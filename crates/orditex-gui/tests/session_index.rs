//! 最近工程索引（session.rs 的纯逻辑）验收：坏文件不崩、去重、排序、上限、清理、文案。
//!
//! 全部落在 `work/gui-logic/` 下的临时目录，不碰真实的 `%LOCALAPPDATA%\orditex\`。

use std::path::{Path, PathBuf};

use orditex_gui::session::{
    RECENT_MAX, RecentProject, index_path, load_at, load_recent, prune_at, prune_missing,
    recent_label, record_at, record_project,
};

fn wd(tag: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join(tag);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

// ---------------------------------------------------------------- 坏文件不崩

#[test]
fn e2_missing_empty_and_broken_index_load_empty() {
    let dir = wd("session-index-broken");
    // 文件根本不存在（首次启动）
    assert!(load_at(&dir.join("nope.json")).is_empty());

    // 0 字节文件（写一半断电 / 被别的工具 touch 出来）
    let empty = dir.join("empty.json");
    std::fs::write(&empty, b"").unwrap();
    assert!(load_at(&empty).is_empty());

    // 各种坏法都得退化成空列表，不接受 panic
    let cases: [(&str, &[u8]); 4] = [
        ("truncated.json", br#"[{"path":"d:\\a""#),
        ("object.json", br#"{"path":"d:\\a"}"#),
        ("numbers.json", b"[1,2,3]"),
        ("garbage.json", b"\x00\x01not json at all"),
    ];
    for (name, body) in cases {
        let f = dir.join(name);
        std::fs::write(&f, body).unwrap();
        assert!(load_at(&f).is_empty(), "{name} 应退化成空列表");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 排序

#[test]
fn e2_two_projects_ordered_newest_first() {
    let dir = wd("session-index-order");
    let f = dir.join("projects.json");
    let a = dir.join("工程甲");
    let b = dir.join("工程乙");

    // 故意先记新的、再记旧的：结果必须按 opened_at 倒序，与写入顺序无关。
    let l1 = record_at(&f, &a, "甲", 1, 1_700_000_100).unwrap();
    assert_eq!(l1.len(), 1);
    assert_eq!(l1[0].tabs, 1);

    let l2 = record_at(&f, &b, "乙", 2, 1_700_000_000).unwrap();
    assert_eq!(l2.len(), 2);
    assert_eq!(l2[0].title, "甲");
    assert_eq!(l2[1].title, "乙");

    // 返回值就是落盘内容：重读一遍顺序一致
    assert_eq!(load_at(&f), l2);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 去重

#[test]
fn e2_same_path_different_case_keeps_one() {
    let dir = wd("session-index-dedupe");
    let f = dir.join("projects.json");

    record_at(&f, Path::new("D:\\Work\\Book"), "旧标题", 1, 1_700_000_000).unwrap();
    // 大小写不同、分隔符换成 `/`、还带结尾斜杠：Windows 上仍是同一个工程，只能留一条。
    let list = record_at(&f, Path::new("d:/work/book/"), "新标题", 4, 1_700_000_500).unwrap();

    assert_eq!(list.len(), 1, "同一工程只该留一条: {list:?}");
    assert_eq!(list[0].title, "新标题");
    assert_eq!(list[0].opened_at, 1_700_000_500);
    assert_eq!(list[0].tabs, 4);
    // 显示用的 path 用最后一次给的写法（`/` 版），不做二次加工
    assert_eq!(list[0].path, "d:/work/book/");
    assert_eq!(load_at(&f).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 上限

#[test]
fn e2_index_is_capped_at_recent_max() {
    let dir = wd("session-index-cap");
    let f = dir.join("projects.json");

    let over = RECENT_MAX + 5;
    let mut last = Vec::new();
    for i in 0..over {
        let root = dir.join(format!("proj{i:02}"));
        last = record_at(&f, &root, &format!("工程{i}"), i, 1_700_000_000 + i as i64).unwrap();
        assert!(last.len() <= RECENT_MAX, "第 {i} 次记录就已经超过上限");
    }

    assert_eq!(last.len(), RECENT_MAX);
    // 留下最新的 12 个：proj16 在最前，第 12 新的 proj05 垫底，proj00..04 被丢掉。
    assert_eq!(last[0].title, format!("工程{}", over - 1));
    assert_eq!(last[RECENT_MAX - 1].title, "工程5");
    assert_eq!(load_at(&f).len(), RECENT_MAX);

    // 原子写失败会留下 .tmp：正常路径上一个都不该有
    let stray: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(stray.is_empty(), "临时文件没清掉: {stray:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 清理失效条目

#[test]
fn e2_prune_drops_missing_projects() {
    let dir = wd("session-index-prune");
    let f = dir.join("projects.json");
    record_at(&f, Path::new("D:\\a"), "A", 1, 1_700_000_003).unwrap();
    record_at(&f, Path::new("D:\\b"), "B", 2, 1_700_000_002).unwrap();
    record_at(&f, Path::new("D:\\c"), "C", 3, 1_700_000_001).unwrap();

    // 只剩 A、C 还在盘上（B 被用户删了）
    assert_eq!(prune_at(&f, |p| p == "D:\\a" || p == "D:\\c"), 1);
    let left = load_at(&f);
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].title, "A", "清理后仍要保序");
    assert!(left.iter().all(|r| r.title != "B"));

    // 再清一遍没东西可删，返回 0 且不写盘
    assert_eq!(prune_at(&f, |_| true), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 欢迎页文案

#[test]
fn e2_recent_label_has_title_tabs_and_minute_time() {
    // 1_700_000_000 = 2023-11-14 22:13:20 UTC → UTC+8 的次日 06:13
    let r = RecentProject {
        path: "D:\\书稿".into(),
        title: "书稿".into(),
        opened_at: 1_700_000_000,
        tabs: 3,
    };
    assert_eq!(recent_label(&r), "书稿 — 3 个标签 — 2023-11-15 06:13");

    // 标题空时退回目录名，不能出现一条没名字的行
    let anon = RecentProject {
        path: "D:\\书稿\\第二章".into(),
        title: String::new(),
        opened_at: 1_700_000_000,
        tabs: 1,
    };
    assert!(recent_label(&anon).starts_with("第二章 — 1 个标签 — 2023-11-15 06:13"));
}

// ---------------------------------------------------------------- 兼容老/手改文件

#[test]
fn e2_hand_edited_file_is_reconciled_on_load() {
    let dir = wd("session-index-hand-edit");
    let f = dir.join("projects.json");
    // 手写一份：乱序、同工程两种大小写、缺 tabs 字段、还有一条空路径。
    std::fs::write(
        &f,
        r#"[
            {"path":"D:\\A","title":"A老","opened_at":100},
            {"path":"d:/a/","title":"A新","opened_at":300,"tabs":5},
            {"path":"D:\\B","title":"B","opened_at":200,"tabs":2},
            {"path":"","title":"空路径","opened_at":999,"tabs":1}
        ]"#,
    )
    .unwrap();

    let list = load_at(&f);
    assert_eq!(list.len(), 2, "空路径与重复工程都该被收敛掉: {list:?}");
    assert_eq!(list[0].title, "A新", "同工程留时间更新的那条");
    assert_eq!(list[0].tabs, 5);
    assert_eq!(list[1].title, "B");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 首次运行建目录

#[test]
fn e2_record_creates_missing_parent_dir() {
    let dir = wd("session-index-mkdir");
    // 模拟 `%LOCALAPPDATA%\orditex\` 还不存在
    let f = dir.join("orditex").join("projects.json");
    let list = record_at(&f, &dir.join("新工程"), "", 2, 1_700_000_000).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].title, "新工程", "标题为空时用目录名兜底");
    assert!(f.is_file(), "父目录应被建出来");
    let _ = std::fs::remove_dir_all(&dir);
}
// ---------------------------------------------------------------- 签名契约

#[test]
fn e2_api_signatures_match_contract() {
    // Lead 按这份签名接线：把每个函数钉成确切的 fn 指针类型，
    // 谁改了参数/返回值这里先编译不过，而不是等到 app.rs 接线时才炸。
    assert_eq!(RECENT_MAX, 12);
    let _: fn() -> Option<PathBuf> = index_path;
    let _: fn(&Path) -> Vec<RecentProject> = load_at;
    let _: fn(&Path, &Path, &str, usize, i64) -> std::io::Result<Vec<RecentProject>> = record_at;
    let _: fn(&Path, fn(&str) -> bool) -> usize = prune_at;
    let _: fn(&Path, &str, usize) -> Option<Vec<RecentProject>> = record_project;
    let _: fn() -> Vec<RecentProject> = load_recent;
    let _: fn() -> usize = prune_missing;
    let _: fn(&RecentProject) -> String = recent_label;
}
#[test]
fn verbatim_and_normal_paths_collapse_to_one_recent_project_and_legacy_duplicates_are_cleaned() {
    let dir = wd("session-index-verbatim");
    let f = dir.join("projects.json");
    let normal = "D:\\Desktop\\长篇.orditex";
    let verbatim = "\\\\?\\D:\\Desktop\\长篇.orditex";
    // First recorded normally (older), then again through a canonicalized/verbatim path (newer).
    record_at(&f, Path::new(normal), "旧", 1, 1_700_000_000).unwrap();
    let list = record_at(&f, Path::new(verbatim), "新", 3, 1_700_000_500).unwrap();
    assert_eq!(list.len(), 1, "verbatim path is the same project, not a second recent row: {list:?}");
    assert_eq!(list[0].title, "新");
    assert_eq!(list[0].path, normal, "stored/display path drops the \\\\?\\ prefix");
    // Simulate an old on-disk index already containing both forms; loading prunes them immediately.
    let legacy = format!("[{{\"path\":\"{}\",\"title\":\"旧\",\"opened_at\":1,\"tabs\":1}},{{\"path\":\"{}\",\"title\":\"新\",\"opened_at\":2,\"tabs\":2}}]", normal.replace('\\', "\\\\"), verbatim.replace('\\', "\\\\"));
    std::fs::write(&f, legacy).unwrap();
    let loaded = load_at(&f);
    assert_eq!(loaded.len(), 1, "legacy duplicate rows must disappear on load: {loaded:?}");
    assert_eq!(loaded[0].path, normal);
    assert_eq!(loaded[0].title, "新");
    let _ = std::fs::remove_dir_all(&dir);
}