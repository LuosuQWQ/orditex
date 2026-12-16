//! 启动形态（W1）：单开 md/txt 用小窗、不展开侧栏；工程/pdf/docx 用大窗。
//!
//! 这条决定"开一个 txt 占多大屏幕"，判错了用户会觉得"我就看个 txt 你给我一屏"。
//! 判据只有两条：扩展名 + 文件在不在某个 orditex 工程里（祖先目录有没有 `.orditex`）。
//!
//! 注意：**不能用临时目录造 fixture**——这台机器上 `%TEMP%` 不可写（PermissionDenied），
//! 而仓库根自己带一个 `.orditex/`，放在 target/ 下会被祖先判据认成"工程里的文件"。
//! 所以这里只用两种路径：仓库里的真实路径（一定在工程里）+ 不存在的盘符路径（一定不在）。

use std::path::Path;

use orditex_gui::app::{inside_project, startup_shell_of, Shell};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// 一处**一定不存在**的路径：盘符 Q 上没有 orditex 工程
fn bare(name: &str) -> String {
    format!(r"Q:\orditex-no-such-dir\{name}")
}

#[test]
fn bare_md_outside_a_project_is_compact() {
    assert_eq!(startup_shell_of(&s(&[&bare("随笔.md")])), Shell::Compact);
    assert_eq!(startup_shell_of(&s(&[&bare("note.txt")])), Shell::Compact);
    assert_eq!(startup_shell_of(&s(&[&bare("README.markdown")])), Shell::Compact);
    assert!(!inside_project(Path::new(&bare("a.md"))));
}

#[test]
fn md_inside_a_project_is_full() {
    // 造一个真工程：有 `.orditex/project.json` 才算（只有 `.orditex/` 不算，见 app::inside_project）
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join("shell-proj");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".orditex")).unwrap();
    std::fs::write(root.join(".orditex").join("project.json"), "{}").unwrap();
    let f = root.join("ch01.md");
    std::fs::write(&f, "x").unwrap();
    assert!(inside_project(&f));
    assert_eq!(startup_shell_of(&s(&[f.to_str().unwrap()])), Shell::Full);

    // 子目录里的文件也一样（祖先判据）
    let sub = root.join("notes");
    std::fs::create_dir_all(&sub).unwrap();
    let g = sub.join("deep.md");
    std::fs::write(&g, "x").unwrap();
    assert_eq!(startup_shell_of(&s(&[g.to_str().unwrap()])), Shell::Full);

    // 光有 `.orditex/session/` 不算工程：那是会话草稿，单独开 md 也会生成
    // 注意要放在工程**外面**（同级），否则祖先判据会先命中上面那个真工程
    let stray = root.parent().unwrap().join("shell-stray");
    std::fs::create_dir_all(stray.join(".orditex").join("session")).unwrap();
    let h = stray.join("solo.md");
    std::fs::write(&h, "x").unwrap();
    assert_eq!(
        startup_shell_of(&s(&[h.to_str().unwrap()])),
        Shell::Compact,
        "只有会话草稿目录时仍应是小窗（否则第一次开小窗、第二次变大窗）"
    );
}

#[test]
fn other_formats_and_no_args_are_full() {
    for name in ["a.pdf", "b.docx", "c.epub", "d.mobi"] {
        assert_eq!(
            startup_shell_of(&s(&[&bare(name)])),
            Shell::Full,
            "{name} 要给大窗（只读/转换都更需要横向空间）"
        );
    }
    assert_eq!(startup_shell_of(&[]), Shell::Full, "无参启动是欢迎页，给大窗");
    assert_eq!(startup_shell_of(&s(&["--prefs"])), Shell::Full);
    assert_eq!(startup_shell_of(&s(&[r"--project=C:\tmp\p"])), Shell::Full);
}

#[test]
fn unknown_flags_do_not_count_as_files() {
    // `--render=hidden` 在前：不能把它当成"文件名"去判扩展名
    let f = bare("x.md");
    let args = s(&["--render=hidden", &f]);
    assert_eq!(startup_shell_of(&args), Shell::Compact);
}

#[test]
fn fit_window_never_exceeds_the_screen_nor_the_minimum() {
    let min = (420.0f32, 300.0f32);
    let (w, h) = orditex_gui::win::fit_window((1280.0, 800.0), min);
    assert!(w >= min.0 && h >= min.1, "不能小于最小尺寸：{w}x{h}");
    let (w2, h2) = orditex_gui::win::fit_window((99_999.0, 99_999.0), min);
    assert!(w2 >= min.0 && h2 >= min.1, "夹到屏幕后也不能小于最小尺寸：{w2}x{h2}");
    assert!(w2 <= 99_999.0 && h2 <= 99_999.0);
    // 屏幕信息拿得到（拿不到会退回 1280×800，也不会 panic）
    let (sw, sh) = orditex_gui::win::screen_points();
    assert!(sw > 100.0 && sh > 100.0, "screen_points 应给出合理值：{sw}x{sh}");
}

#[test]
fn default_window_layout_is_portrait_for_file_mode_and_welcome_but_wide_for_projects() {
    use orditex_gui::app::{startup_window_layout_of, PORTRAIT_LAYOUT, PROJECT_LAYOUT};
    use orditex_gui::config::StartupMode;
    let bare_args = s(&[]);
    // 默认欢迎页与默认文件模式：纵向一页，而不是横向便签。
    assert_eq!(startup_window_layout_of(&bare_args, StartupMode::Welcome), PORTRAIT_LAYOUT);
    assert_eq!(startup_window_layout_of(&bare_args, StartupMode::File), PORTRAIT_LAYOUT);
    assert!(PORTRAIT_LAYOUT.want.1 > PORTRAIT_LAYOUT.want.0, "默认高必须大于宽");
    assert_eq!(PORTRAIT_LAYOUT.want, (720.0, 900.0));
    // 配置为默认工程模式：横向大窗。
    assert_eq!(startup_window_layout_of(&bare_args, StartupMode::Project), PROJECT_LAYOUT);
    // 单独打开一个 md/txt：纵向；工程内文件/其它格式/--project：横向。
    assert_eq!(startup_window_layout_of(&s(&[&bare("随笔.md")]), StartupMode::Welcome), PORTRAIT_LAYOUT);
    assert_eq!(startup_window_layout_of(&s(&[&bare("note.txt")]), StartupMode::Welcome), PORTRAIT_LAYOUT);
    assert_eq!(startup_window_layout_of(&s(&["C:\\tmp\\book\\a.docx"]), StartupMode::Welcome), PROJECT_LAYOUT);
    assert_eq!(startup_window_layout_of(&s(&["--project=C:\\tmp\\p"]), StartupMode::Project), PROJECT_LAYOUT);
}
