//! 侧栏打磨（docs/25 的 B3 文件类型图标 + B4 空态文案）的验收。
//!
//! 这两项都是"看着对不对"的东西，但**判定规则是纯的**：哪个扩展名配哪个图标、
//! 哪一句文案配哪种空态。所以这里只测规则，不截图——
//! 截图能证明配色，证明不了 `.MD` 和 `.md` 走的是同一条路。
//!
//! 几何也钉一下：图标槽位是硬编码坐标（行左 18 / 三角槽 x0-2 / 标题 x0+8），
//! 将来谁把 ICON_W 调大，文字被挤走之前先让这条测试红。

use orditex_gui::sidebar::view::{empty_copy, icon_for, row_archive_icon_slot, row_folder_icon_slot, Icon, ICON_H, ICON_STROKE, ICON_W};
use orditex_gui::sidebar::{Mode, RowKind, INDENT, ROW_H, WIDTH};

// ---------------------------------------------------------------- B3 图标映射

#[test]
fn b3_md_and_markdown_are_doc_icons() {
    for p in [
        "a.md",
        "a.markdown",
        "notes/ch01.md",
        r"notes\ch01.md",           // manifest 里两种分隔符都可能出现
        "deep/dir/ch01.markdown",   // 路径里的点不能当扩展名
        "notes.v2/a.md",
    ] {
        assert_eq!(icon_for(Some(p), RowKind::Doc), Some(Icon::Doc), "{p} 应该是文档图标");
    }
}

#[test]
fn b3_uppercase_and_mixed_case_extensions_match() {
    // Windows 上 README.MD 和 readme.md 是一回事，图标不能分家
    for p in ["README.MD", "A.MarkDown", "b.MARKDOWN", "c.Md"] {
        assert_eq!(icon_for(Some(p), RowKind::Doc), Some(Icon::Doc), "{p} 大小写应一视同仁");
    }
    assert_eq!(icon_for(Some("NOTES.TXT"), RowKind::Doc), Some(Icon::Plain));
    assert_eq!(icon_for(Some("BOOK.PDF"), RowKind::External), Some(Icon::Book));
}

#[test]
fn b3_txt_is_plain_icon() {
    assert_eq!(icon_for(Some("a.txt"), RowKind::Doc), Some(Icon::Plain));
    assert_eq!(icon_for(Some("dir/a.txt"), RowKind::Doc), Some(Icon::Plain));
    // .md 和 .txt 必须分得开，否则这个图标等于没画
    assert_ne!(icon_for(Some("a.md"), RowKind::Doc), icon_for(Some("a.txt"), RowKind::Doc));
}

#[test]
fn b3_imported_books_are_book_icon() {
    // build.rs 把 pdf/epub/mobi 归成 External（交给系统程序 / 只读导入），
    // 图标按扩展名给书形，和 Doc 的两条横线分得开
    for p in ["a.pdf", "a.epub", "a.mobi", "refs/Big Book.epub"] {
        assert_eq!(icon_for(Some(p), RowKind::External), Some(Icon::Book), "{p} 应该是书形");
    }
    assert_ne!(icon_for(Some("a.pdf"), RowKind::External), icon_for(Some("a.md"), RowKind::Doc));
}

#[test]
fn b3_folders_have_folder_icon() {
    // Folders now always show a vector folder pictogram; a non-empty folder keeps its chevron to the left.
    for p in ["notes", "notes/", "a.md"] {
        assert_eq!(icon_for(Some(p), RowKind::Folder), Some(Icon::Folder), "{p} as a folder row should use the folder icon");
    }
    assert_ne!(icon_for(Some("notes"), RowKind::Folder), icon_for(Some("a.md"), RowKind::Doc));
    assert_ne!(icon_for(Some("a.pdf"), RowKind::External), Some(Icon::Folder));
}

#[test]
fn b3_non_file_rows_have_no_icon() {
    // 冲突汇总行 / 缺失行 / 章节行都不是"文件行"
    assert_eq!(icon_for(Some("a.md"), RowKind::Conflict), None);
    assert_eq!(icon_for(Some("a.md"), RowKind::Missing), None);
    assert_eq!(icon_for(Some("a.md"), RowKind::Section), None);
    // 目录模式（Toc）的行是 Doc 但 path 为 None
    assert_eq!(icon_for(None, RowKind::Doc), None);
    assert_eq!(icon_for(None, RowKind::External), None);
}

#[test]
fn b3_unknown_extensions_stay_bare() {
    // 认不出来就用留白，不要拿一个"通用文件"图标糊上去——那只会让三类图标失效
    for p in [
        "a.rs", "a.docx", "a.png", "a.jpg", "a.json", "a.html",
        "README",            // 没扩展名
        ".md",               // 以点开头 = 隐藏文件，不是 Markdown
        "dir.with.dot/plain",
        "trailingdot.",
        "a.verylongextension",
    ] {
        assert_eq!(icon_for(Some(p), RowKind::Doc), None, "{p} 不该有图标");
    }
    // 图片暂时不画（B3 只要求 md/txt/导入文档三类）
    assert_eq!(icon_for(Some("shot.png"), RowKind::External), None);
}

#[test]
fn b3_icon_geometry_fits_the_row() {
    // 行内坐标（view.rs）：行左 18 → 三角槽中心 x0-2 → 图标中心 x0-1 → 标题 x0+8，
    // 选中行还会在 8..12 画一条 4px 的莫兰迪竖条。三件事都要让开：
    let x0 = 18.0_f32;
    let icon_left = x0 - 1.0 - ICON_W * 0.5;
    let icon_right = x0 - 1.0 + ICON_W * 0.5;
    let text_x = x0 + 8.0;
    assert!(icon_left >= 12.0, "图标压到选中行竖条了：left={icon_left}");
    assert!(icon_right + 3.0 <= text_x, "图标和标题贴太近：right={icon_right}");
    assert!(ICON_H <= ROW_H - 8.0, "图标在 {ROW_H} 行高里留不出上下白");
    assert!((1.0..=1.5).contains(&ICON_STROKE), "线宽超出可读范围（1x 屏会断 / 会糊）");
    // 缩进是按行算的，图标槽位不能跟着深度变宽
    assert!(INDENT > 0.0);
}

#[test]
fn folder_icon_uses_same_wide_cell_as_archive_not_narrow_document_cell() {
    let row = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(220.0, ROW_H));
    for depth in [0u16, 1, 2] {
        let folder = row_folder_icon_slot(row, depth);
        let archive = row_archive_icon_slot(row, depth);
        assert_eq!(folder.size(), archive.size(), "folder and archive pictograms share the same wide cell");
        assert_eq!(folder.size(), egui::vec2(ICON_W + 4.0, ICON_H + 2.0));
        assert_eq!(folder.center().y, row.center().y);
        assert!(folder.left() > archive.left(), "folder cell shifts right to leave the disclosure triangle room");
        assert!(folder.left() > row.left() + 12.0, "folder cell stays clear of the selected-row bar");
        assert!(folder.right() + 2.0 <= row.left() + 30.0 + depth as f32 * INDENT + 8.0, "widened icon still leaves title gap");
    }
}

// ---------------------------------------------------------------- 文案宽度粗估

/// 估算一行文案的显示宽度：CJK 一字 ≈ 1em，拉丁字符平均 ≈ 0.55em。
///
/// 这不是排版引擎，只用来挡"文案长到被侧栏裁掉"这类明显错误——
/// 空态文案不折行，宽度超标就是用户看不到后半句，而截图测试盯不住这个。
fn est_width(s: &str, font_px: f32) -> f32 {
    s.chars()
        .map(|c| if ('\u{4e00}'..='\u{9fff}').contains(&c) { font_px } else { font_px * 0.55 })
        .sum()
}

// ---------------------------------------------------------------- B4 空态文案

#[test]
fn b4_every_mode_has_two_lines_of_prose() {
    for mode in [Mode::Binder, Mode::Files, Mode::Toc] {
        let (main, hint) = empty_copy(mode, true);
        assert!(!main.trim().is_empty(), "{mode:?} 缺主文案");
        assert!(!hint.trim().is_empty(), "{mode:?} 缺操作提示");
        assert_ne!(main, hint, "{mode:?} 两行文案不能一模一样");
        assert!(!main.contains('\n') && !hint.contains('\n'), "{mode:?} 文案要单行，换行交给绘制");
        // 空态文案是 painter.text 直接画的，**不会折行**：超宽就顶到侧栏外被裁掉。
        // 侧栏定宽 220，这里按字宽粗估（见 est_width 注释），留 20px 边距。
        let limit = WIDTH - 20.0;
        assert!(est_width(main, 13.0) <= limit, "{mode:?} 主文案超宽（会被裁）：{main}");
        assert!(est_width(hint, 11.5) <= limit, "{mode:?} 提示行超宽（会被裁）：{hint}");
    }
}

#[test]
fn b4_english_copy_has_no_chinese() {
    // G-09 的不变式只扫 i18n.rs，侧栏这里是手写的中英分支，所以自己守一遍
    let cjk = |s: &str| s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    for mode in [Mode::Binder, Mode::Files, Mode::Toc] {
        let (main, hint) = empty_copy(mode, false);
        assert!(!cjk(main) && !cjk(hint), "{mode:?} 的英文分支里混进了中文");
        let (zh_main, zh_hint) = empty_copy(mode, true);
        assert!(cjk(zh_main) && cjk(zh_hint), "{mode:?} 的中文分支应该是中文");
    }
}

#[test]
fn b4_files_empty_state_names_the_shortcut() {
    // 空态的第二行必须给出**可执行**的下一步，否则就是一句废话
    let (main, hint) = empty_copy(Mode::Files, true);
    assert!(main.contains(".md"), "文件模式的主文案要点明找的是什么：{main}");
    assert!(hint.contains("Ctrl+N"), "提示行要给快捷键：{hint}");
    assert!(hint.contains("拖"), "提示行要给拖放这条路：{hint}");
}

#[test]
fn b4_toc_empty_state_does_not_suggest_new_document() {
    // 目录空 = 文档在、标题没写。这里提"新建"会把人带偏
    let (main, hint) = empty_copy(Mode::Toc, true);
    assert!(hint.contains('#'), "目录空应该提示用 # 写标题：{hint}");
    assert!(!hint.contains("Ctrl+N"), "目录空不该提新建：{hint}");
    assert!(!main.contains("文件夹"), "目录空说的是文档不是文件夹：{main}");
}

#[test]
fn b4_binder_empty_state_differs_from_files() {
    // 工程为空和文件夹为空是两件事，文案不能共用
    assert_ne!(empty_copy(Mode::Binder, true), empty_copy(Mode::Files, true));
    assert_ne!(empty_copy(Mode::Binder, false), empty_copy(Mode::Files, false));
}
