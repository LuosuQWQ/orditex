//! 「新建文件」必须真的在磁盘上落一个文件（需求 A7.1「临时未命名 md」）。
//!
//! 之前 `new_doc()` 只造内存标签：用户点了"新建文件"，磁盘上什么都没有，
//! 看起来像"新建没生效"。现在改成在侧栏根建 `未命名.md`（重名加序号）再当普通文件打开。

use std::path::PathBuf;

use orditex_gui::app::OrditexApp;

/// 临时目录放在 `target/` 下：某些环境里 `%TEMP%` 不可写（`create_dir_all` 直接 PermissionDenied），
/// `target/` 一定在仓库里、一定可写，也不会污染源码树。
fn temp_dir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("tmp-newfile");
    let d = base.join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn first_new_file_is_untitled_md() {
    let d = temp_dir("a");
    let p = OrditexApp::unique_untitled_path(&d, "未命名");
    assert_eq!(p.file_name().unwrap(), "未命名.md");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn existing_file_is_not_overwritten() {
    let d = temp_dir("b");
    std::fs::write(d.join("未命名.md"), "别动我").unwrap();
    let p = OrditexApp::unique_untitled_path(&d, "未命名");
    assert_eq!(p.file_name().unwrap(), "未命名 2.md");
    assert_eq!(std::fs::read_to_string(d.join("未命名.md")).unwrap(), "别动我");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn numbers_keep_growing() {
    let d = temp_dir("c");
    std::fs::write(d.join("未命名.md"), "").unwrap();
    std::fs::write(d.join("未命名 2.md"), "").unwrap();
    let p = OrditexApp::unique_untitled_path(&d, "未命名");
    assert_eq!(p.file_name().unwrap(), "未命名 3.md");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn english_base_name_works_too() {
    let d = temp_dir("d");
    let p = OrditexApp::unique_untitled_path(&d, "Untitled");
    assert_eq!(p.file_name().unwrap(), "Untitled.md");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn returned_path_is_inside_the_dir() {
    let d = temp_dir("e");
    let p = OrditexApp::unique_untitled_path(&d, "未命名");
    assert_eq!(p.parent().unwrap(), d.as_path());
    let _ = std::fs::remove_dir_all(&d);
}
