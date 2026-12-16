//! 批 B：唯一允许落盘的最近列表持久化测试。整个二进制只有这一条用例；LOCALAPPDATA 指向临时目录并恢复，绝不碰真实用户 appdata。

#![cfg(windows)]
use orditex_gui::app::OrditexApp;
use orditex_gui::config::Config;
use orditex_gui::recent_files::{self, RECENT_FILES_MAX};
use orditex_gui::session;

struct Restore(Option<std::ffi::OsString>);
impl Drop for Restore {
    fn drop(&mut self) {
        unsafe {
            match &self.0 {
                Some(v) => std::env::set_var("LOCALAPPDATA", v),
                None => std::env::remove_var("LOCALAPPDATA"),
            }
        }
    }
}

#[test]
fn recent_projects_and_files_persist_atomically_with_temp_localappdata_only_and_test_default_never_writes() {
    let old = std::env::var_os("LOCALAPPDATA");
    let temp = std::env::temp_dir().join(format!("orditex-batchB-persist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).unwrap();
    unsafe { std::env::set_var("LOCALAPPDATA", &temp) };
    let _restore = Restore(old);
    let appdata = temp.join("orditex");
    let cfg_path = Config::path().expect("临时 LOCALAPPDATA 应有 config 路径");
    assert!(cfg_path.starts_with(&appdata), "测试配置必须在临时 appdata：{cfg_path:?}");

    // new_for_test 默认不落盘 config / projects / recent-files。
    let mut plain = OrditexApp::new_for_test();
    assert!(!plain.persist_to_disk, "new_for_test 默认不落盘");
    assert!(plain.persist_config(), "无盘模式返回成功但不写");
    assert!(!cfg_path.exists(), "new_for_test 不得写出真实/临时 config");
    let docs = temp.join("docs"); std::fs::create_dir_all(&docs).unwrap();
    let extra = docs.join("plain-only.md"); std::fs::write(&extra, "# x\n").unwrap();
    plain.touch_recent_file(&extra);
    assert!(plain.recent_files.iter().any(|r| r.path == extra.to_string_lossy()), "内存最近文件仍工作");
    assert!(!appdata.join("recent-files.json").exists() && !appdata.join("projects.json").exists(), "new_for_test 绝不写最近列表到盘");

    // 显式 allow-disk（仅此临时进程目录）：文件模式普通文档记录、去重、上限 8、原子文件落盘。
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = true;
    let f0 = docs.join("第一篇.md"); let f1 = docs.join("第二篇.md");
    std::fs::write(&f0, "# one\n").unwrap(); std::fs::write(&f1, "# two\n").unwrap();
    app.touch_recent_file(&f0); app.touch_recent_file(&f1);
    let rf = appdata.join("recent-files.json");
    assert!(rf.is_file(), "应写独立 recent-files.json：{:?}", std::fs::read_dir(&appdata).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    let on_disk = recent_files::load_recent();
    assert_eq!(on_disk.len(), 2);
    assert_eq!(on_disk[0].path, f1.to_string_lossy(), "最新在前");
    assert_eq!(on_disk[0].title, "第二篇.md");
    assert_eq!(on_disk[0].dir, docs.to_string_lossy());
    app.touch_recent_file(&f0);
    let on_disk = recent_files::load_recent();
    assert_eq!(on_disk.len(), 2, "重复打开同文件去重");
    assert_eq!(on_disk[0].path, f0.to_string_lossy(), "去重后移到最前");
    // 工程内部文档永不混进最近文件；打开/新建工程只写 projects.json。
    let books = temp.join("books"); std::fs::create_dir_all(&books).unwrap();
    let proj_target = books.join("长篇.orditex");
    app.new_project_at(&proj_target);
    assert!(app.project.is_some(), "临时工程应创建成功：{:?}", app.last_error);
    let before = recent_files::load_recent();
    let inside = proj_target.join("未命名.md");
    app.touch_recent_file(&inside);
    assert_eq!(recent_files::load_recent(), before, "工程内部 md 不进入最近文件");
    let projects = appdata.join("projects.json");
    assert!(projects.is_file() && session::load_recent().iter().any(|p| p.path == proj_target.to_string_lossy()), "工程写 projects.json");
    // 继续记录到超过上限：只保留最近 8，UTF-8 JSON 可读。
    for i in 0..10 { let p = docs.join(format!("批量-{i}.md")); std::fs::write(&p, "x").unwrap(); app.project = None; app.touch_recent_file(&p); }
    let listed = recent_files::load_recent();
    assert_eq!(listed.len(), RECENT_FILES_MAX, "上限 8");
    assert_eq!(listed[0].title, "批量-9.md");
    assert!(listed.iter().all(|r| r.title != "批量-0.md" && r.title != "批量-1.md"), "最旧被截掉");
    let raw = std::fs::read_to_string(&rf).unwrap();
    assert!(raw.trim_start().starts_with('[') && raw.contains("批量-9.md") && !raw.contains("plain-only.md"), "落盘 JSON 可读且无未授权测试条目");
    let leftovers: Vec<_> = std::fs::read_dir(&appdata).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains("tmp") || n.ends_with(".part")).collect();
    assert!(leftovers.is_empty(), "原子写不应留临时半截文件：{leftovers:?}");
    // r2：新建工程上次成功父目录是可选 config 字段；旧配置缺字段默认 None，写盘后重读保留（仅此临时 LOCALAPPDATA）。
    let old_cfg: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(old_cfg.last_new_project_parent, None, "旧配置缺字段兼容默认 None");
    app.config.last_new_project_parent = Some(books.to_string_lossy().into_owned());
    assert!(app.persist_config(), "显式 allow-disk 写临时 config 应成功");
    let reloaded = Config::load();
    assert_eq!(reloaded.last_new_project_parent.as_deref(), Some(books.to_string_lossy().as_ref()), "下次启动应记住上次成功创建父目录");
    let rt: Config = serde_json::from_str(&serde_json::to_string(&reloaded).unwrap()).unwrap();
    assert_eq!(rt.last_new_project_parent, reloaded.last_new_project_parent);
    let _ = std::fs::remove_dir_all(&temp);
}