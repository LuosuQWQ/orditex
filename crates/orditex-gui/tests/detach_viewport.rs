//! 拆窗口的**记账**验收（不开窗口）：文档进出 docs/detached 时不能丢、不能重。
//!
//! 真正的"同进程第二个窗口"要 eframe 后端才建得出来（headless 的 Context 会退化成
//! 内嵌视口），所以这里只钉住最容易出错的那半：**文档的归属与顺序**。
//! 窗口能不能开、关掉会不会回来，走真机验收（见 docs/25 8.4.4 的截图）。

use orditex_gui::app::OrditexApp;

fn app_with(n: usize) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    while app.docs.len() < n {
        app.docs.push(orditex_gui::app::Document::untitled(app.lang));
    }
    app
}

#[test]
fn detach_moves_the_document_out_of_the_tab_bar() {
    let mut app = app_with(3);
    let titles: Vec<String> = app.docs.iter().map(|d| d.title.clone()).collect();
    app.detach_tab(1);
    assert_eq!(app.docs.len(), 2, "标签栏少一个");
    assert_eq!(app.detached.len(), 1, "多了一个拆出去的窗口");
    assert_eq!(app.detached[0].doc.title, titles[1], "拆出去的必须是那一份");
    // 原来的下标 1 不在 docs 里了，剩下的是 0 和 2
    let rest: Vec<String> = app.docs.iter().map(|d| d.title.clone()).collect();
    assert_eq!(rest, vec![titles[0].clone(), titles[2].clone()]);
    assert!(app.active < app.docs.len(), "active 不能越界");
}

#[test]
fn merging_detached_back_keeps_every_document_exactly_once() {
    let mut app = app_with(3);
    let before: Vec<u64> = app.docs.iter().map(|d| d.serial).collect();
    app.detach_tab(0);
    app.detach_tab(0);
    assert_eq!(app.detached.len(), 2);
    app.merge_detached_back();
    assert!(app.detached.is_empty(), "收完就没有拆出去的窗口了");
    let mut after: Vec<u64> = app.docs.iter().map(|d| d.serial).collect();
    after.sort_unstable();
    let mut want = before.clone();
    want.sort_unstable();
    assert_eq!(after, want, "每一份文档都要在，且只出现一次");
}

#[test]
fn detaching_the_last_tab_leaves_a_placeholder_tab() {
    let mut app = app_with(1);
    app.detach_tab(0);
    assert_eq!(app.detached.len(), 1);
    assert_eq!(app.docs.len(), 1, "主窗口不能没有标签（否则没地方点）");
    assert_eq!(app.active, 0);
}

#[test]
fn detach_out_of_range_is_a_no_op() {
    let mut app = app_with(1);
    app.detach_tab(9);
    assert!(app.detached.is_empty());
    assert_eq!(app.docs.len(), 1);
}


// ---------------------------------------------------------------- 外部双击文件 → 新窗口

fn tmp_md(tag: &str, body: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join(format!("open-win-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("doc.md");
    std::fs::write(&p, body).unwrap();
    p
}

/// 双击文件（= 另一个进程把路径转发过来）→ **开新窗口**，不塞进标签栏、也不起新进程。
#[test]
fn opening_a_file_from_outside_uses_a_new_window() {
    let mut app = app_with(1);
    let p = tmp_md("a", "# 外面点开的\n正文\n");
    assert!(app.open_in_new_window(p.clone()));
    assert_eq!(app.detached.len(), 1, "应当拆出一个新窗口");
    assert_eq!(app.docs.len(), 1, "不该顺手塞进标签栏");
    assert_eq!(app.detached[0].doc.path.as_deref(), Some(p.as_path()));
    assert!(app.pending_focus.is_some(), "新窗口要抢到前台");
}

/// 同一个文件再点一次：不再开第二个窗口，把已开的那个提到前面。
#[test]
fn opening_the_same_file_again_focuses_instead_of_duplicating() {
    let mut app = app_with(1);
    let p = tmp_md("b", "# 只开一次\n");
    assert!(app.open_in_new_window(p.clone()));
    assert!(app.open_in_new_window(p.clone()));
    assert_eq!(app.detached.len(), 1, "同一份文件不该开两个窗口");
}

/// 标签里已经开着的文件，从外面再点一次：不新开窗口，切到那个标签。
#[test]
fn opening_a_file_that_is_already_a_tab_focuses_the_tab() {
    let mut app = app_with(1);
    let p = tmp_md("c", "# 已经在标签里\n");
    app.open_any(p.clone());
    let n = app.docs.len();
    let _ = app.open_in_new_window(p.clone());
    assert!(app.detached.is_empty(), "已经在标签里就不开新窗口");
    assert_eq!(app.docs.len(), n, "也不该多开一个标签");
}

/// pdf / docx 这类要转换或只读的：不开新窗口，走原来的标签路径。
#[test]
fn other_formats_still_open_as_tabs() {
    let mut app = app_with(1);
    let p = tmp_md("d", "x").with_extension("pdf");
    std::fs::write(&p, b"%PDF-1.4\n").unwrap();
    let _ = app.open_in_new_window(p);
    assert!(app.detached.is_empty(), "pdf 不该开新窗口");
}
