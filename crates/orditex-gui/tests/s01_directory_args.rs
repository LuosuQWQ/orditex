//! S01：目录不是文稿。启动位置参数与已有实例转发在进入加载/锁/WAL/会话/最近列表前分类。
//! 仅使用临时合成工程和 OrditexApp::new_for_test（persist_to_disk=false），不启动真实 GUI。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{classify_path_arg, startup_shell_of, Document, OrditexApp, PathArgKind, Shell};
use orditex_store::Project;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn standalone_base() -> PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("s01-standalone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let _ = fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}

fn tmp(tag: &str) -> PathBuf {
    let _ = standalone_base();
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-s01-{tag}-{}-{stamp}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn fresh_app() -> OrditexApp {
    let mut a = OrditexApp::new_for_test();
    a.persist_to_disk = false;
    a.hot_exit = false;
    a.recent.clear();
    a.recent_files.clear();
    a
}

fn doc_text(app: &OrditexApp) -> String {
    let d = app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn snapshot(root: &Path) -> Vec<(String, bool, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, bool, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                out.push((rel, true, Vec::new()));
                walk(base, &p, out);
            } else {
                out.push((rel, false, fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

fn make_project(root: &Path, title: &str, files: &[(&str, &str)]) {
    fs::create_dir_all(root).unwrap();
    for (rel, content) in files {
        let p = root.join(rel);
        if let Some(par) = p.parent() { fs::create_dir_all(par).unwrap(); }
        fs::write(p, content).unwrap();
    }
    let _ = Project::create(root, title).unwrap();
}

fn manifest_bytes(root: &Path) -> Vec<u8> {
    fs::read(root.join(".orditex").join("project.json")).unwrap()
}

#[test]
fn s01_classifier_matrix_is_read_only_and_distinguishes_every_kind() {
    use std::os::windows::fs::OpenOptionsExt;
    let base = tmp("classify");
    let proj = base.join("我的 书稿");
    make_project(&proj, "我的 书稿", &[("章节/一章.md", "# 一章\n\n正文。\n")]);
    let ordinary = base.join("普通目录");
    fs::create_dir_all(&ordinary).unwrap();
    let sub = proj.join("章节").join("子目录");
    fs::create_dir_all(&sub).unwrap();
    let md_folder = base.join("资料.md");
    fs::create_dir_all(&md_folder).unwrap();
    let metadata_dir = proj.join(".orditex");
    let metadata_file = metadata_dir.join("project.json");
    let bad = base.join("坏清单");
    fs::create_dir_all(bad.join(".orditex")).unwrap();
    fs::write(bad.join(".orditex").join("project.json"), b"{ not-json").unwrap();
    let valid_file = proj.join("章节").join("一章.md");
    let standalone = base.join("独立.md");
    fs::write(&standalone, "独立正文\n").unwrap();
    let missing = base.join("不存在.md");

    let before = snapshot(&base);
    assert_eq!(classify_path_arg(&proj), PathArgKind::ProjectRoot, "有效工程根（中文/空格）");
    assert_eq!(classify_path_arg(&ordinary), PathArgKind::Directory, "普通目录");
    assert_eq!(classify_path_arg(&sub), PathArgKind::Directory, "工程子目录不是文稿");
    assert_eq!(classify_path_arg(&md_folder), PathArgKind::Directory, "名为资料.md的文件夹是目录");
    assert_eq!(classify_path_arg(&metadata_dir), PathArgKind::Metadata, ".orditex 元数据目录");
    assert_eq!(classify_path_arg(&metadata_file), PathArgKind::Metadata, "元数据内文件");
    assert_eq!(classify_path_arg(&bad), PathArgKind::BrokenProject, "损坏清单工程");
    assert_eq!(classify_path_arg(&valid_file), PathArgKind::File, "有效普通文件");
    assert_eq!(classify_path_arg(&standalone), PathArgKind::File, "独立有效文件");
    assert_eq!(classify_path_arg(&missing), PathArgKind::Unavailable, "不存在路径");
    assert_eq!(snapshot(&base), before, "分类本身不得写入工程/目录/损坏清单");
    assert!(Document::from_path(proj.clone()).is_none(), "Document::from_path 不得把工程根构造成空稿");
    assert!(Document::from_path(ordinary.clone()).is_none(), "Document::from_path 不得把普通目录构造成空稿");
    assert!(Document::from_path(md_folder.clone()).is_none(), "Document::from_path 不得把资料.md文件夹构造成空稿");
    assert!(Document::from_path(bad.clone()).is_none(), "Document::from_path 不得把损坏工程目录构造成空稿");

    assert_eq!(startup_shell_of(&[md_folder.to_string_lossy().into_owned()]), Shell::Full, "名为 .md 的文件夹不是小窗文稿");
    assert_eq!(startup_shell_of(&[valid_file.to_string_lossy().into_owned()]), Shell::Full, "工程内有效文件仍大窗");
    assert_eq!(startup_shell_of(&[standalone.to_string_lossy().into_owned()]), Shell::Compact, "独立有效 md 文件仍小窗");

    let locked = base.join("锁住.md");
    fs::write(&locked, "锁住正文").unwrap();
    let guard = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&locked).unwrap();
    assert_eq!(classify_path_arg(&locked), PathArgKind::Unavailable, "被独占占用/不可读文件不能分类为 File");
    assert!(Document::from_path(locked.clone()).is_none(), "读取失败不能构造空稿");
    drop(guard);
    assert_eq!(fs::read(&locked).unwrap(), "锁住正文".as_bytes(), "不可读文件原字节不变");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_cold_start_valid_project_root_with_chinese_space_opens_like_explicit_project() {
    let base = tmp("valid-root");
    let root = base.join("我的 书稿");
    make_project(&root, "我的 书稿", &[("第一章.md", "# 第一章\n\n正文。\n")]);
    let file_path = root.join("第一章.md");
    let file_before = fs::read(&file_path).unwrap();
    let manifest_before = manifest_bytes(&root);
    let parent_before: Vec<_> = { let mut v: Vec<_> = fs::read_dir(&base).unwrap().flatten().map(|e| e.file_name()).collect(); v.sort(); v };

    let mut app = fresh_app();
    let out = app.apply_startup_path_requests(&[root.clone()], None);
    assert!(out.explicit_start);
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(root.clone()), "位置有效工程根应打开工程");
    assert_eq!(app.docs.len(), 1, "应只打开工程首个真实稿，不能留下同名假文稿");
    assert_eq!(app.doc().path.as_deref(), Some(file_path.as_path()));
    assert!(app.docs.iter().all(|d| d.path.as_deref() != Some(root.as_path())), "工程根目录不得成为文稿");
    assert_eq!(doc_text(&app), "# 第一章\n\n正文。\n");
    assert!(app.last_error.is_none(), "正常打开工程不应报错: {:?}", app.last_error);
    assert!(app.recent_files.is_empty(), "工程打开不应产生文件最近项");
    app.touch_recent();
    assert_eq!(app.recent.len(), 1);
    assert_eq!(app.recent[0].path, root.to_string_lossy(), "最近工程只记工程根，不记假文稿");
    assert_eq!(fs::read(&file_path).unwrap(), file_before, "正文原字节不变");
    assert_eq!(manifest_bytes(&root), manifest_before, "清单原字节不变");
    let parent_after: Vec<_> = { let mut v: Vec<_> = fs::read_dir(&base).unwrap().flatten().map(|e| e.file_name()).collect(); v.sort(); v };
    assert_eq!(parent_before, parent_after, "打开工程不得在父目录误建 .orditex/project.json");
    let startup_docs: Vec<_> = app.docs.iter().map(|d| (d.path.clone(), d.title.clone())).collect();
    drop(app);

    let mut explicit = fresh_app();
    assert!(explicit.open_existing_project_at(&root), "显式打开同一已有工程应成功");
    assert_eq!(explicit.project.as_ref().map(|p| p.root().to_path_buf()), Some(root.clone()));
    let explicit_docs: Vec<_> = explicit.docs.iter().map(|d| (d.path.clone(), d.title.clone())).collect();
    assert_eq!(startup_docs, explicit_docs, "位置工程根打开的文稿应与显式打开该工程一致");
    drop(explicit);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_cold_start_directories_never_become_documents_projects_or_recent() {
    let base = tmp("cold-dirs");
    let plain = base.join("普通目录");
    fs::create_dir_all(&plain).unwrap();
    let proj = base.join("书稿");
    make_project(&proj, "书稿", &[("一章.md", "# 正\n")]);
    let sub = proj.join("章节");
    fs::create_dir_all(&sub).unwrap();
    let md_folder = base.join("资料.md");
    fs::create_dir_all(&md_folder).unwrap();

    for (tag, target) in [("plain", plain.clone()), ("project-subdir", sub.clone()), ("md-folder", md_folder.clone())] {
        let before = snapshot(&base);
        let mut app = fresh_app();
        let out = app.apply_startup_path_requests(&[target.clone()], None);
        assert!(out.explicit_start, "{tag}: 无效路径请求也应阻挡欢迎/最近工程自动启动");
        assert!(app.project.is_none(), "{tag}: 普通目录不得成为工程");
        assert_eq!(app.docs.len(), 1, "{tag}: 不得新增假文稿");
        assert!(app.doc().path.is_none() && app.doc().buffer.len_bytes() == 0 && app.doc().show_welcome, "{tag}: 应保持欢迎占位稿");
        assert!(app.recent.is_empty() && app.recent_files.is_empty(), "{tag}: 不得产生假最近项");
        let err = app.last_error.clone().unwrap_or_default();
        assert!(err.contains("目录"), "{tag}: 应给出目录错误: {err}");
        assert_eq!(snapshot(&base), before, "{tag}: 目录参数不得在目录、父级或工程元数据产生误写");
        drop(app);
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_cold_start_metadata_corrupt_manifest_missing_and_unreadable_preserve_bytes_and_work() {
    use std::os::windows::fs::OpenOptionsExt;
    let base = tmp("cold-invalid");
    let proj = base.join("书稿");
    make_project(&proj, "书稿", &[("一章.md", "# 正\n")]);
    let metadata_dir = proj.join(".orditex");
    let metadata_file = metadata_dir.join("project.json");
    let bad = base.join("坏清单");
    fs::create_dir_all(bad.join(".orditex")).unwrap();
    fs::write(bad.join(".orditex").join("project.json"), b"{ broken manifest").unwrap();
    fs::write(bad.join("章节.md"), "# 不应被打开\n").unwrap();
    let missing = base.join("不存在.md");

    for (tag, target, want_err) in [
        ("metadata-dir", metadata_dir.clone(), ".orditex"),
        ("metadata-file", metadata_file.clone(), ".orditex"),
        ("corrupt-manifest", bad.clone(), "打开工程失败"),
        ("missing", missing.clone(), "文件不存在"),
    ] {
        let before = snapshot(&base);
        let manifest_before = manifest_bytes(&bad);
        let mut app = fresh_app();
        let out = app.apply_startup_path_requests(&[target.clone()], None);
        assert!(out.explicit_start, "{tag}: 无效请求不应触发默认启动工程");
        assert!(app.project.is_none(), "{tag}: 不得把无效路径挂成工程");
        assert_eq!(app.docs.len(), 1, "{tag}: 不得构造假文稿");
        assert!(app.doc().path.is_none() && app.doc().buffer.len_bytes() == 0 && app.doc().show_welcome, "{tag}: 保留原工作占位状态");
        assert!(app.recent.is_empty() && app.recent_files.is_empty(), "{tag}: 不得产生最近项");
        let err = app.last_error.clone().unwrap_or_default();
        assert!(err.contains(want_err), "{tag}: 应走既有失败提示（期望含 {want_err}）: {err}");
        assert_eq!(snapshot(&base), before, "{tag}: 原文件/清单/目录必须逐字节保持");
        assert_eq!(manifest_bytes(&bad), manifest_before, "{tag}: 损坏清单不得被重建或修复");
        drop(app);
    }

    let locked = base.join("锁住.md");
    fs::write(&locked, "锁住正文").unwrap();
    let before = snapshot(&base);
    let guard = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&locked).unwrap();
    let mut app = fresh_app();
    let out = app.apply_startup_path_requests(&[locked.clone()], None);
    assert!(out.explicit_start);
    assert!(app.project.is_none());
    assert_eq!(app.docs.len(), 1, "不可读/被占用文件不得构造空稿");
    assert!(app.doc().path.is_none() && app.doc().buffer.len_bytes() == 0);
    assert!(app.recent.is_empty() && app.recent_files.is_empty());
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("打不开"), "不可读文件应走既有打开失败提示: {err}");
    drop(app);
    drop(guard);
    assert_eq!(fs::read(&locked).unwrap(), "锁住正文".as_bytes(), "不可读文件原字节不变");
    assert_eq!(snapshot(&base), before, "不可读路径请求不得改动目录/其他文件");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_cold_start_files_and_mixed_invalid_keep_valid_docs_and_explicit_project_behavior() {
    let base = tmp("cold-files");
    let one = base.join("one.md");
    let two = base.join("two.md");
    fs::write(&one, "ONE\n").unwrap();
    fs::write(&two, "TWO\n").unwrap();
    let invalid_parent = base.join("invalid");
    fs::create_dir_all(&invalid_parent).unwrap();
    let dir = invalid_parent.join("杂项目录");
    fs::create_dir_all(&dir).unwrap();
    let proj = base.join("书稿");
    make_project(&proj, "书稿", &[("一章.md", "# 正\n")]);
    let proj_doc = proj.join("一章.md");
    let one_before = fs::read(&one).unwrap();
    let two_before = fs::read(&two).unwrap();
    let proj_doc_before = fs::read(&proj_doc).unwrap();
    let dir_before = snapshot(&invalid_parent);

    // 多个普通文件：正常打开、不重复、焦点在最后一个有效文件。
    let mut app = fresh_app();
    let out = app.apply_startup_path_requests(&[one.clone(), two.clone()], None);
    assert_eq!(out.opened, 2);
    assert!(app.project.is_none(), "独立普通文件仍留文件模式");
    assert_eq!(app.docs.len(), 2, "两个有效文件不能丢或重开");
    assert_eq!(app.docs[0].path.as_deref(), Some(one.as_path()));
    assert_eq!(app.docs[1].path.as_deref(), Some(two.as_path()));
    assert_eq!(app.active, 1, "焦点停在最后一个有效文件");
    assert_eq!(doc_text(&app), "TWO\n");
    assert_eq!(fs::read(&one).unwrap(), one_before);
    assert_eq!(fs::read(&two).unwrap(), two_before);
    assert!(app.last_error.is_none(), "正常文件不应报错: {:?}", app.last_error);
    drop(app);

    // 文件与目录混合：有效文件不丢，目录不产生假文稿，也不改动目录。
    let mut app = fresh_app();
    let out = app.apply_startup_path_requests(&[one.clone(), dir.clone(), two.clone()], None);
    assert_eq!(out.opened, 2);
    assert!(app.project.is_none());
    let paths: Vec<_> = app.docs.iter().map(|d| d.path.clone()).collect();
    assert_eq!(paths, vec![Some(one.clone()), Some(two.clone())], "混合请求只保留有效文件");
    assert_eq!(app.active, 1, "无效尾项不抢焦点");
    assert!(app.docs.iter().all(|d| d.path.as_deref() != Some(dir.as_path())));
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("目录"), "混合请求的目录项应给出可见错误: {err}");
    assert_eq!(snapshot(&invalid_parent), dir_before, "目录及其父级不得产生误写");
    assert_eq!(app.recent_files.len(), 0, "启动文件参数不得凭空白增最近文件");
    drop(app);

    // 显式工程参数 + 工程内文件 + 混入目录：保留显式工程与有效文件，目录只报错。
    let mut app = fresh_app();
    let out = app.apply_startup_path_requests(&[proj_doc.clone(), dir.clone()], Some(proj.as_path()));
    assert_eq!(out.opened, 1);
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(proj.clone()), "显式工程参数保持有效");
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.doc().path.as_deref(), Some(proj_doc.as_path()));
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("目录"), "显式工程 + 混合目录应报目录错误: {err}");
    assert_eq!(fs::read(&proj_doc).unwrap(), proj_doc_before);
    assert_eq!(snapshot(&invalid_parent), dir_before);
    drop(app);

    // 显式 --project 指向无清单目录：保持旧行为（用户显式要求，可建工程），位置参数则绝不建（见上一测试）。
    let explicit_new = base.join("显式新工程");
    fs::create_dir_all(&explicit_new).unwrap();
    let mut app = fresh_app();
    let _ = app.apply_startup_path_requests(&[], Some(explicit_new.as_path()));
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(explicit_new.clone()), "显式工程参数无清单时仍按旧行为创建");
    assert!(explicit_new.join(".orditex").join("project.json").is_file(), "显式工程应创建清单");
    drop(app);

    // 显式 --project 指向损坏清单目录：不得借创建分支重建/修复清单或改动原稿。
    let explicit_bad = base.join("显式坏清单");
    fs::create_dir_all(explicit_bad.join(".orditex")).unwrap();
    fs::write(explicit_bad.join(".orditex").join("project.json"), b"{ explicit broken").unwrap();
    fs::write(explicit_bad.join("原稿.md"), "# 原稿
").unwrap();
    let bad_before = snapshot(&explicit_bad);
    let mut app = fresh_app();
    let _ = app.apply_startup_path_requests(&[], Some(explicit_bad.as_path()));
    assert!(app.project.is_none(), "损坏清单不得被挂成工程");
    assert_eq!(snapshot(&explicit_bad), bad_before, "显式损坏清单不得被重建或修复，原稿保持不变");
    drop(app);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_cold_start_multiple_projects_and_explicit_conflict_report_without_overwrite() {
    let base = tmp("cold-multi-project");
    let a = base.join("书稿 A");
    let b = base.join("书稿 B");
    make_project(&a, "书稿 A", &[("甲.md", "# A\n")]);
    make_project(&b, "书稿 B", &[("乙.md", "# B\n")]);
    let a_manifest = manifest_bytes(&a);
    let b_manifest = manifest_bytes(&b);
    let b_snapshot = snapshot(&b);

    // 两个位置有效工程根：没有既有规则可决定选哪一个，必须报告且不擅自打开/覆盖。
    let mut app = fresh_app();
    let _ = app.apply_startup_path_requests(&[a.clone(), b.clone()], None);
    assert!(app.project.is_none(), "多个位置工程根不得静默选一个");
    assert_eq!(app.docs.len(), 1);
    assert!(app.doc().path.is_none() && app.doc().buffer.len_bytes() == 0, "不得产生任一工程的假文稿");
    assert!(app.recent.is_empty() && app.recent_files.is_empty());
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("多个工程") || err.contains("无法自动选择"), "应明确报告多工程歧义: {err}");
    assert_eq!(manifest_bytes(&a), a_manifest);
    assert_eq!(manifest_bytes(&b), b_manifest);
    assert_eq!(snapshot(&b), b_snapshot, "多工程歧义报告不得写入任一工程");
    drop(app);

    // 显式工程 A + 位置工程 B：显式参数优先，不打开/不切换位置 B。
    let mut app = fresh_app();
    let _ = app.apply_startup_path_requests(&[b.clone()], Some(a.as_path()));
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(a.clone()), "显式工程参数必须保留");
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.doc().path.as_deref(), Some(a.join("甲.md").as_path()), "应打开显式工程 A 的文稿");
    assert!(app.docs.iter().all(|d| d.path.as_deref().map(|p| p.starts_with(&b)).unwrap_or(false) == false), "位置工程 B 不得成为文稿");
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("不一致") || err.contains("显式工程"), "显式与位置工程冲突应报告: {err}");
    assert_eq!(manifest_bytes(&b), b_manifest);
    assert_eq!(snapshot(&b), b_snapshot, "冲突时不得触碰位置工程 B");
    drop(app);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_forwarded_project_root_and_file_use_receiver_classification_and_protect_dirty_work() {
    let base = tmp("forward-valid");
    let a = base.join("书稿 A");
    let b = base.join("书稿 B");
    make_project(&a, "书稿 A", &[("甲.md", "# A\n")]);
    make_project(&b, "书稿 B", &[("乙.md", "# B\n")]);
    let standalone = base.join("独立.md");
    fs::write(&standalone, "独立正文\n").unwrap();

    // 接收方（已有实例）收到有效工程根：走既有安全工程打开，结果与显式 open_existing_project_at 一致。
    let mut app = fresh_app();
    app.handle_forwarded_paths(vec![a.clone()]);
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(a.clone()), "转发有效工程根应打开工程");
    assert_eq!(app.docs.len(), 1);
    assert_eq!(app.doc().path.as_deref(), Some(a.join("甲.md").as_path()));
    assert!(app.docs.iter().all(|d| d.path.as_deref() != Some(a.as_path())), "转发工程根不得产生同名假文稿");
    let recv_docs: Vec<_> = app.docs.iter().map(|d| (d.path.clone(), d.title.clone())).collect();
    drop(app);
    let mut explicit = fresh_app();
    assert!(explicit.open_existing_project_at(&a));
    assert_eq!(explicit.project.as_ref().map(|p| p.root().to_path_buf()), Some(a.clone()));
    let explicit_docs: Vec<_> = explicit.docs.iter().map(|d| (d.path.clone(), d.title.clone())).collect();
    assert_eq!(recv_docs, explicit_docs, "接收方开工程结果应与既有显式打开一致");
    drop(explicit);

    // 接收方收到普通有效文件：正常打开；同一文件再次转发不重开。
    let mut app = fresh_app();
    app.handle_forwarded_paths(vec![standalone.clone()]);
    assert!(app.project.is_none());
    let got = app.docs.iter().find(|d| d.path.as_deref() == Some(standalone.as_path())).expect("转发文件应打开");
    assert_eq!(got.buffer.slice(0..got.buffer.len_bytes()).to_string(), "独立正文\n");
    assert!(!got.dirty);
    let docs_count = app.docs.len();
    app.handle_forwarded_paths(vec![standalone.clone()]);
    assert_eq!(app.docs.len(), docs_count, "同一文件再次转发不得重复开稿");
    drop(app);

    // 同一工程已打开且有未保存修改：再次转发同一工程根不能重开/扰动当前稿。
    let mut app = fresh_app();
    app.handle_forwarded_paths(vec![a.clone()]);
    let docs_before = app.docs.len();
    app.doc_mut().buffer = DocBuffer::from_text("当前未保存".into());
    app.doc_mut().dirty = true;
    let text_before = doc_text(&app);
    let a_manifest = manifest_bytes(&a);
    app.handle_forwarded_paths(vec![a.clone()]);
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(a.clone()));
    assert_eq!(app.docs.len(), docs_before, "同工程再次转发不得重开/多开");
    assert_eq!(doc_text(&app), text_before, "当前未保存内容必须保留");
    assert!(app.doc().dirty, "脏态必须保留");
    assert_eq!(manifest_bytes(&a), a_manifest, "同工程重复转发不得改写清单");
    drop(app);

    // 已有实例处于工程 A 且有未保存稿，转发另一个工程 B：既有切换安全规则应拒绝，A 保持，B 不写。
    let mut app = fresh_app();
    app.handle_forwarded_paths(vec![a.clone()]);
    app.doc_mut().buffer = DocBuffer::from_text("A 的未保存改动".into());
    app.doc_mut().dirty = true;
    let text_before = doc_text(&app);
    let docs_before = app.docs.len();
    let b_snapshot = snapshot(&b);
    app.handle_forwarded_paths(vec![b.clone()]);
    assert_eq!(app.project.as_ref().map(|p| p.root().to_path_buf()), Some(a.clone()), "脏工程存在时不得切换到 B");
    assert_eq!(app.docs.len(), docs_before, "拒绝切换不得丢/换当前文档");
    assert_eq!(doc_text(&app), text_before, "当前未保存正文必须保留");
    assert!(app.doc().dirty, "脏态必须保留");
    assert_eq!(snapshot(&b), b_snapshot, "被拒绝的工程 B 文件/清单/目录必须原样");
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("未保存") || err.contains("Cannot switch"), "拒绝切换应有可见原因: {err}");
    drop(app);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn s01_forwarded_invalid_paths_never_create_documents_projects_or_recent() {
    use std::os::windows::fs::OpenOptionsExt;
    let base = tmp("forward-invalid");
    let current = base.join("当前工作稿.md");
    fs::write(&current, "当前内容\n").unwrap();
    let plain = base.join("普通目录");
    fs::create_dir_all(&plain).unwrap();
    let md_folder = base.join("资料.md");
    fs::create_dir_all(&md_folder).unwrap();
    let bad = base.join("坏清单");
    fs::create_dir_all(bad.join(".orditex")).unwrap();
    fs::write(bad.join(".orditex").join("project.json"), b"{ still broken").unwrap();
    let proj = base.join("带元数据工程");
    make_project(&proj, "带元数据工程", &[("一章.md", "# 正\n")]);
    let metadata_dir = proj.join(".orditex");
    let missing = base.join("不存在.md");
    let locked = base.join("锁住.md");
    fs::write(&locked, "锁住正文").unwrap();

    // 已有实例处于文件模式，当前有一份脏稿；转发一批无效路径只能走失败提示，不能改变当前工作区。
    let mut app = fresh_app();
    app.apply_startup_path_requests(&[current.clone()], None);
    assert!(app.project.is_none());
    assert!(app.docs.iter().any(|d| d.path.as_deref() == Some(current.as_path())), "当前工作稿应已打开");
    app.doc_mut().buffer = DocBuffer::from_text("当前未保存工作".into());
    app.doc_mut().dirty = true;
    let text_before = doc_text(&app);
    let docs_before = app.docs.len();
    let active_before = app.active;
    let recent_files_before: Vec<_> = app.recent_files.iter().map(|r| r.path.clone()).collect();
    let recent_before: Vec<_> = app.recent.iter().map(|r| r.path.clone()).collect();
    let before = snapshot(&base);
    let guard = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&locked).unwrap();
    app.handle_forwarded_paths(vec![
        plain.clone(), md_folder.clone(), metadata_dir.clone(), bad.clone(), missing.clone(), locked.clone(),
    ]);
    assert_eq!(app.docs.len(), docs_before, "无效转发不得新增假文稿");
    assert_eq!(app.active, active_before, "无效转发不得改变活动稿");
    assert_eq!(doc_text(&app), text_before, "当前未保存正文必须保留");
    assert!(app.doc().dirty, "当前脏态必须保留");
    assert!(app.project.is_none(), "无效转发不得挂成工程");
    assert_eq!(app.recent_files.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), recent_files_before, "不得产生假最近文件");
    assert_eq!(app.recent.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), recent_before, "不得产生假最近工程");
    assert!(app.docs.iter().all(|d| d.path.as_deref() != Some(plain.as_path()) && d.path.as_deref() != Some(md_folder.as_path())), "目录不得成为文稿");
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("打不开"), "最后一项不可读文件应走失败提示: {err}");
    drop(guard);
    assert_eq!(snapshot(&base), before, "无效转发不得改动原文件/损坏清单/元数据/目录");
    drop(app);
    let _ = fs::remove_dir_all(&base);
}
