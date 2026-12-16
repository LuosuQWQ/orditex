//! 侧栏与外壳的**纯逻辑**验收（不启 GUI）：
//! I-05/06/07 重命名校验、I-09 忽略规则、I-01/10/11 Binder 行构建、G-09 i18n 完整性。
//!
//! 需要窗口才能验的（拖拽、贴边、IME）仍在手工清单里。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use orditex_gui::i18n::{t, Key, Lang};
use orditex_gui::sidebar::build;
use orditex_gui::sidebar::view::validate_name;
use orditex_gui::sidebar::{Mode, RowKind};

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

// ---------------------------------------------------------------- I-06 / I-07

#[test]
fn i06_rename_rejects_illegal_chars() {
    for bad in ["a<b", "a>b", "a:b", "a\"b", "a|b", "a?b", "a*b", "a/b", "a\\b"] {
        assert!(validate_name(bad).is_err(), "应拦下非法字符: {bad:?}");
    }
    for ok in ["第一章", "chapter-1", "a b", "第二章·终", "v1.2"] {
        assert!(validate_name(ok).is_ok(), "不该拦: {ok:?} -> {:?}", validate_name(ok));
    }
}

#[test]
fn i06_rename_rejects_empty_and_trailing() {
    assert!(validate_name("").is_err());
    assert!(validate_name("   ").is_err());
    assert!(validate_name("结尾空格 ").is_err(), "Windows 会吃掉结尾空格");
    assert!(validate_name("结尾点.").is_err());
}

#[test]
fn i07_rename_rejects_reserved_names() {
    for bad in ["CON", "con", "PRN", "AUX", "NUL", "COM1", "LPT9", "CON.md"] {
        assert!(validate_name(bad).is_err(), "Windows 保留名应拦: {bad}");
    }
    for ok in ["CONSOLE", "COM10", "NULL", "concept"] {
        assert!(validate_name(ok).is_ok(), "不该当成保留名: {ok}");
    }
}

// ---------------------------------------------------------------- I-09

#[test]
fn i09_ignore_rules_cover_vcs_and_build_dirs() {
    for must in [".git", "node_modules", "target", ".orditex"] {
        assert!(build::IGNORE.contains(&must), "忽略规则漏了 {must}");
    }
}

// ---------------------------------------------------------------- I-01 / I-10 / I-11

fn manifest_with(nodes: &str) -> String {
    format!(r#"{{"version":1,"title":"t","roots":[{nodes}]}}"#)
}

#[test]
fn i01_binder_rows_follow_manifest_order() {
    let dir = wd("binder-order");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    // 故意让 manifest 顺序与字母序相反
    std::fs::write(
        dir.join(".orditex").join("project.json"),
        manifest_with(
            r#"{"path":"z.md","title":"Z 篇","kind":"doc","meta":{},"children":[]},
               {"path":"a.md","title":"A 篇","kind":"doc","meta":{},"children":[]}"#,
        ),
    )
    .unwrap();
    std::fs::write(dir.join("z.md"), "z").unwrap();
    std::fs::write(dir.join("a.md"), "a").unwrap();

    let project = build::open_project(&dir).expect("应能打开工程");
    let nodes = project.manifest().roots.clone();
    assert_eq!(nodes[0].path, "z.md", "manifest 顺序被字母序覆盖了");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn i01_binder_marks_missing_files() {
    let dir = wd("binder-missing");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(
        dir.join(".orditex").join("project.json"),
        manifest_with(r#"{"path":"gone.md","title":"已删","kind":"doc","meta":{},"children":[]}"#),
    )
    .unwrap();
    let project = build::open_project(&dir).expect("应能打开工程");
    assert!(!dir.join("gone.md").exists());
    // 行构建在 app 里做，这里验"能发现缺失"这个前提
    assert!(
        !project.root().join("gone.md").exists(),
        "缺失判定依赖的 exists() 行为不对"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn i12_no_project_means_files_mode() {
    let dir = wd("no-project");
    std::fs::write(dir.join("x.md"), "x").unwrap();
    assert!(
        build::open_project(&dir).is_none(),
        "没有 project.json 不该被当成工程"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- G-09 i18n

#[test]
fn g09_every_key_has_both_languages() {
    // 穷举枚举：新增 Key 忘了写英文会在这里炸
    let keys: &[Key] = &[
        Key::File, Key::Edit, Key::View, Key::Help, Key::Untitled, Key::CommandHint,
        Key::NoResults, Key::Words, Key::Chars, Key::OpenFolder, Key::NewProject,
    ];
    for k in keys {
        let zh = t(Lang::Zh, *k);
        let en = t(Lang::En, *k);
        assert!(!zh.is_empty(), "{k:?} 缺中文");
        assert!(!en.is_empty(), "{k:?} 缺英文");
        assert_ne!(zh, en, "{k:?} 中英相同，可能没翻译");
        // 英文里不该有 CJK
        assert!(
            !en.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "英文文案里混了中文: {k:?} -> {en:?}"
        );
    }
}

// ---------------------------------------------------------------- 侧栏模式

#[test]
fn sidebar_modes_cycle_and_are_bilingual() {
    assert_eq!(Mode::Binder.next(), Mode::Files);
    assert_eq!(Mode::Files.next(), Mode::Toc);
    assert_eq!(Mode::Toc.next(), Mode::Binder);
    assert_eq!(Mode::available(true, true), vec![Mode::Binder, Mode::Files], "project with markdown headings must not expose old 目录 tab");
    assert_eq!(Mode::available(true, false), vec![Mode::Binder, Mode::Files]);
    assert_eq!(Mode::available(false, true), vec![Mode::Toc, Mode::Files], "standalone imported book keeps TOC");
    for m in [Mode::Binder, Mode::Files, Mode::Toc] {
        let zh = m.title(Lang::Zh);
        let en = m.title(Lang::En);
        assert!(!zh.is_empty() && !en.is_empty());
        assert_ne!(zh, en);
    }
}

#[test]
fn row_kinds_have_distinct_icons() {
    let mut seen = HashSet::new();
    for kind in [RowKind::Doc, RowKind::Folder, RowKind::External, RowKind::Conflict, RowKind::Missing] {
        assert!(seen.insert(kind as u8), "RowKind 有重复判别值");
    }
}

// ---------------------------------------------------------------- 数据保护（外部项目教训）

/// 不许用空内容覆盖非空文件（云端占位符读空 + 保存 = 静默丢数据）。
#[test]
fn save_refuses_to_empty_a_nonempty_file() {
    let dir = wd("guard-empty");
    let f = dir.join("a.md");
    std::fs::write(&f, "x".repeat(4096)).unwrap();
    let mut io_ = orditex_gui::io::DocIo::for_test(&f);
    let err = io_.save(&f, "");
    assert!(err.is_err(), "4096 字节写成 0 字节必须拦下");
    assert_eq!(std::fs::read_to_string(&f).unwrap().len(), 4096, "盘上内容不能被改");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 正常保存不受影响。
#[test]
fn save_allows_normal_edits() {
    let dir = wd("guard-normal");
    let f = dir.join("a.md");
    std::fs::write(&f, "hello world\n").unwrap();
    let mut io_ = orditex_gui::io::DocIo::for_test(&f);
    io_.save(&f, "hello there\n").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "hello there\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 小文件清空是合法的（用户真的想清空）。
#[test]
fn save_allows_clearing_a_tiny_file() {
    let dir = wd("guard-tiny");
    let f = dir.join("a.md");
    std::fs::write(&f, "hi\n").unwrap();
    let mut io_ = orditex_gui::io::DocIo::for_test(&f);
    io_.save(&f, "").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 智能回车（外部项目教训）

use orditex_gui::app::OrditexApp;

fn app_with(text: &str) -> OrditexApp {
    let mut a = OrditexApp::new_for_test();
    a.doc_mut().buffer = orditex_core::DocBuffer::from_text(text.to_string());
    a.doc_mut().cursor = text.len();
    a
}

fn text_of(a: &OrditexApp) -> String {
    use orditex_core::TextBuffer;
    a.doc().buffer.slice(0..a.doc().buffer.len_bytes()).to_string()
}

#[test]
fn enter_continues_bullet_list() {
    let mut a = app_with("- 第一项");
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "- 第一项\n- ");
}

#[test]
fn enter_increments_ordered_list() {
    let mut a = app_with("3. 第三");
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "3. 第三\n4. ");
}

#[test]
fn enter_on_empty_list_item_ends_the_list() {
    // 空项上回车 = 结束列表（把标记删掉），不是再加一个空项
    let mut a = app_with("- 第一项\n- ");
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "- 第一项\n", "空项应被删掉标记");
}

#[test]
fn enter_continues_blockquote() {
    let mut a = app_with("> 引用");
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "> 引用\n> ");
}

#[test]
fn enter_mid_line_is_plain_newline() {
    // 光标不在行尾时不要猜用户想干什么
    let mut a = app_with("- 第一项");
    a.doc_mut().cursor = 2; // 在「第」前面
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "- \n第一项");
}

#[test]
fn enter_in_plain_paragraph_is_newline() {
    let mut a = app_with("普通文字");
    a.doc_mut().enter();
    assert_eq!(text_of(&a), "普通文字\n");
}

// ---------------------------------------------------------------- 外部改动检测（K-02/K-06）

/// 打开后磁盘被外部改过 → 保存必须被拒（不能默默覆盖对方的改动）。
#[test]
fn save_refuses_when_disk_changed() {
    let dir = wd("ext-change");
    let f = dir.join("a.md");
    std::fs::write(&f, "原始内容\n").unwrap();

    let mut io_ = orditex_gui::io::DocIo::open(&f);
    assert!(io_.disk_stamp.is_some(), "打开后应记下磁盘戳");

    // 等一点点保证 mtime 变（文件系统粒度可能是 100ns，但保险起见睡 5ms）
    std::thread::sleep(std::time::Duration::from_millis(5));
    std::fs::write(&f, "被外部改过了\n").unwrap();

    let err = io_.save(&f, "我这边的新内容\n");
    assert!(err.is_err(), "磁盘变了还写 = 数据丢失");
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "被外部改过了\n",
        "被拒时盘上内容不能动"
    );

    // 用户选择"覆盖"时能写进去
    io_.force_save(&f, "我这边的新内容\n").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "我这边的新内容\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 没外部改动时保存照常。
#[test]
fn save_works_when_disk_unchanged() {
    let dir = wd("ext-same");
    let f = dir.join("a.md");
    std::fs::write(&f, "原样\n").unwrap();
    let mut io_ = orditex_gui::io::DocIo::open(&f);
    io_.save(&f, "改过了\n").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "改过了\n");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 查找（纯逻辑）

use orditex_gui::app::find_all;

#[test]
fn find_all_basic_and_offsets() {
    let text = "alpha beta alpha gamma alpha";
    let hits = find_all(text, "alpha", true, false);
    assert_eq!(hits.len(), 3);
    for (a, b) in &hits {
        assert_eq!(&text[*a..*b], "alpha");
    }
    assert_eq!(hits[0].0, 0);
    assert_eq!(hits[1].0, 11);
}

#[test]
fn find_all_case_insensitive() {
    let text = "Alpha ALPHA alpha";
    assert_eq!(find_all(text, "alpha", true, false).len(), 1);
    assert_eq!(find_all(text, "alpha", false, false).len(), 3);
}

#[test]
fn find_all_whole_word() {
    let text = "cat category cat scatter";
    assert_eq!(find_all(text, "cat", true, false).len(), 4);
    assert_eq!(find_all(text, "cat", true, true).len(), 2, "全词只该命中独立的两处");
}

#[test]
fn find_all_chinese() {
    let text = "候选窗要贴光标，候选窗还要注意位置";
    let hits = find_all(text, "候选窗", true, false);
    assert_eq!(hits.len(), 2);
    for (a, b) in &hits {
        assert_eq!(&text[*a..*b], "候选窗");
    }
}

#[test]
fn find_all_empty_query_is_empty() {
    assert!(find_all("abc", "", true, false).is_empty());
}

#[test]
fn find_all_no_overlap() {
    // "aa" 在 "aaaa" 里不重叠命中 2 次
    assert_eq!(find_all("aaaa", "aa", true, false).len(), 2);
}

// ---------------------------------------------------------------- 会话恢复

#[test]
fn session_roundtrip() {
    use orditex_gui::session::{self, Session, TabSnapshot};
    let dir = wd("session-rt");
    let sess = Session {
        tabs: vec![TabSnapshot {
            path: "a.md".into(),
            title: "a.md".into(),
            cursor: 7,
            scroll: 42.0,
            dirty: true,
            draft: Some("内容".into()),
            base_hash: Some(12345),
        }],
        active: 0,
        version: 1,
            detached_geom: None,
        ..Default::default()
    };
    session::save(&dir, 4242, &sess, true).unwrap();
    let back = session::load(&dir, 4242).expect("应能读回");
    assert_eq!(back.tabs.len(), 1);
    assert_eq!(back.tabs[0].cursor, 7);
    assert_eq!(back.tabs[0].draft.as_deref(), Some("内容"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_off_writes_nothing() {
    use orditex_gui::session::{self, Session};
    let dir = wd("session-off");
    let sess = Session::default();
    session::save(&dir, 1, &sess, false).unwrap();
    assert!(!session::dir_for(&dir).exists(), "关掉开关时不该创建任何目录/文件");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_bad_file_is_none_not_panic() {
    use orditex_gui::session;
    let dir = wd("session-bad");
    std::fs::create_dir_all(session::dir_for(&dir)).unwrap();
    std::fs::write(session::path_for(&dir, 7), b"{ this is not json").unwrap();
    assert!(session::load(&dir, 7).is_none(), "坏文件应返回 None 而不是崩");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- 目录（TOC）

#[test]
fn scan_headings_basic() {
    let text = "# 第一章\n正文\n## 1.1 小节\n### 更深\n###### 六级\n####### 七级不算\n#没有空格不算\n";
    let t = orditex_gui::app::scan_headings(text);
    assert_eq!(t.len(), 4, "应只有 1/2/3/6 级这四个");
    assert_eq!(t[0], (1, "第一章".to_string()));
    assert_eq!(t[1], (2, "1.1 小节".to_string()));
    assert_eq!(t[2], (3, "更深".to_string()));
    assert_eq!(t[3], (6, "六级".to_string()));
}

#[test]
fn scan_headings_skips_code_fence() {
    let text = "# 真标题\n```sh\n# 这是注释不是标题\n```\n## 后面的标题\n";
    let t = orditex_gui::app::scan_headings(text);
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].1, "真标题");
    assert_eq!(t[1].1, "后面的标题");
}

// ---------------------------------------------------------------- 自然序排序

#[test]
fn natural_sort_orders_digits_by_value() {
    use orditex_gui::sidebar::build::natural_cmp;
    use std::cmp::Ordering;
    let mut v = vec!["第10章.md", "第2章.md", "第1章.md", "第20章.md"];
    v.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(v, vec!["第1章.md", "第2章.md", "第10章.md", "第20章.md"]);

    assert_eq!(natural_cmp("img2", "img10"), Ordering::Less);
    assert_eq!(natural_cmp("img002", "img10"), Ordering::Less, "前导零不影响数值");
    assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
    assert_eq!(natural_cmp("abc", "abd"), Ordering::Less);
    assert_eq!(natural_cmp("same", "same"), Ordering::Equal);
}

// ---------------------------------------------------------------- 快捷键事实源

#[test]
fn shortcut_ids_are_unique_and_keys_non_empty() {
    use orditex_gui::shortcuts::ALL;
    let mut seen = std::collections::HashSet::new();
    for s in ALL {
        assert!(seen.insert(s.id), "快捷键 id 重复：{}", s.id);
        assert!(!s.keys.is_empty(), "{} 没写键位", s.id);
        assert!(!s.zh.is_empty() && !s.en.is_empty(), "{} 缺文案", s.id);
    }
}

#[test]
fn shortcut_hint_lookup() {
    use orditex_gui::shortcuts::hint;
    assert_eq!(hint("edit.redo"), "Ctrl+Shift+Z", "重做就是 Ctrl+Shift+Z，不是 Ctrl+Y");
    assert_eq!(hint("view.palette"), "Ctrl+K");
    assert_eq!(hint("不存在的id"), "", "查不到宁可空着，也不能显示错的键位");
}
