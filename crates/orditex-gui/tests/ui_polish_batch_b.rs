//! 第二批 UI/交互精修：菜单分组与开关勾选、工程名标题、非活动标签操作、标签配色稳定。

use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::ui::titlebar::{menu_items, menu_separators_after, menu_toggle_state, MenuAction, PROJECT_MENU_SLOT};
use orditex_gui::ui::tabs::tab_palette_slots;
use orditex_store::Project;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("ui-batch-b-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn menus_have_task_separators_and_consistent_toggle_state() {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(Project::create(tmpdir("menu"), "菜单测试工程").unwrap());

    for slot in [0usize, 1, 2, 3, PROJECT_MENU_SLOT] {
        let items = menu_items(&app, slot);
        let seps = menu_separators_after(&app, slot);
        assert!(!seps.is_empty(), "菜单 {slot} 应有任务分组分隔线");
        for &s in &seps {
            assert!(s < items.len() - 1, "分隔线不能在最后一条之后或越界：slot={slot}, sep={s}");
        }
        let mut sorted = seps.clone();
        sorted.sort();
        assert_eq!(sorted, seps, "分隔线位置应升序无重复");
    }

    // 视图开关都能给出勾选状态，且与真实字段一致
    app.sidebar_open = true;
    app.toolbar_open = true;
    app.line_numbers = true;
    app.spell_on = true;
    app.typewriter = false;
    assert_eq!(menu_toggle_state(&app, MenuAction::ToggleSidebar), Some(true));
    assert_eq!(menu_toggle_state(&app, MenuAction::ToggleToolbar), Some(true));
    assert_eq!(menu_toggle_state(&app, MenuAction::ToggleLineNumbers), Some(true));
    assert_eq!(menu_toggle_state(&app, MenuAction::ToggleSpell), Some(true));
    assert_eq!(menu_toggle_state(&app, MenuAction::ToggleTypewriter), Some(false));
    assert_eq!(menu_toggle_state(&app, MenuAction::Command), None);

    // 文件菜单首两项保持原有约定（兼容老测试与习惯）
    let f = menu_items(&app, 1);
    assert_eq!(f[0].3, MenuAction::NewProject);
    assert_eq!(f[1].3, MenuAction::OpenProject);
}

#[test]
fn window_title_carries_project_name_and_ends_with_orditex() {
    let dir = tmpdir("title");
    std::fs::write(dir.join("第一章.md"), "# 第一章\n\n正文。\n").unwrap();
    let proj = Project::create(&dir, "灯塔邮局").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(proj);
    app.open_file_at(dir.join("第一章.md"));
    let t = app.window_title_for(app.doc());
    assert_eq!(t, "第一章.md — 灯塔邮局 — Orditex", "{t}");
    assert!(t.to_lowercase().ends_with("orditex"), "必须保留 Orditex 后缀供单实例/对话框查找");

    app.project = None;
    assert_eq!(app.window_title_for(app.doc()), "第一章.md — Orditex");
}

#[test]
fn closing_or_detaching_background_tab_keeps_current_document() {
    let dir = tmpdir("tabs");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    let c = dir.join("c.md");
    std::fs::write(&a, "AAA\n").unwrap();
    std::fs::write(&b, "BBB\n").unwrap();
    std::fs::write(&c, "CCC\n").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.doc_mut().show_welcome = false;
    app.docs.clear();
    for p in [&a, &b, &c] { app.docs.push(orditex_gui::app::Document::from_path(p.clone()).unwrap()); }
    app.active = 1; // B 正在写

    // 关闭非活动干净标签 A（走真实标签栏关闭按钮点击，不预先切换活动标签）
    let run_frame = |ctx: &egui::Context, app: &mut OrditexApp, events: Vec<egui::Event>, time: &mut f64| {
        *time += 0.016;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(*time),
            predicted_dt: 0.016,
            focused: true,
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |c| app.ui(c));
    };
    let ctx = egui::Context::default();
    orditex_gui::fonts::install(&ctx);
    orditex_gui::theme::apply(&ctx);
    app.motion_override = Some(orditex_gui::ui::motion::Policy::Off);
    let mut t = 1.0;
    run_frame(&ctx, &mut app, vec![], &mut t);
    let mark = ctx.read_response(egui::Id::new(("tabclose", 0))).expect("tab 0 关闭热区").rect.center();
    run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(mark)], &mut t);
    run_frame(&ctx, &mut app, vec![egui::Event::PointerButton { pos: mark, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }], &mut t);
    run_frame(&ctx, &mut app, vec![egui::Event::PointerButton { pos: mark, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }], &mut t);
    assert_eq!(app.docs.len(), 2);
    assert_eq!(app.doc().title, "b.md", "关掉非活动标签 A 后仍停留在 B");

    // 拆出非活动标签（当前 B 下标 0，拆 C 下标 1）
    let c_idx = app.docs.iter().position(|d| d.path.as_deref() == Some(c.as_path())).unwrap();
    let b_serial = app.doc().serial;
    let vid = app.detach_tab_ex(c_idx).expect("拆出 C");
    assert_eq!(app.detached.len(), 1);
    assert!(app.detached.iter().any(|w| w.id == vid));
    assert_eq!(app.doc().serial, b_serial, "拆出后台标签 C 后，当前活动文档仍必须是 B");

    // 再测拆出「排在活动标签前面」的非活动标签：B 当前在下标 0？交换顺序使 C 在前面时同理
    app.close_active(); // 关掉 C? 关的是 B -> 剩下无或空，重建三标签测前序拆出
    app.docs.clear();
    app.detached.clear();
    app.active = 0;
    for p in [&a, &b, &c] { app.docs.push(orditex_gui::app::Document::from_path(p.clone()).unwrap()); }
    app.active = 2; // C 是活动标签，拆前面的 A（下标 0）
    let c_serial = app.doc().serial;
    app.detach_tab_ex(0).expect("拆出 A");
    assert_eq!(app.doc().serial, c_serial, "拆出排在前面的 A 后，活动文档 C 不应漂到 B 上");
}

#[test]
fn tab_palette_slots_stay_with_document_on_close_and_reorder() {
    let mut assigned = Vec::new();
    assert_eq!(tab_palette_slots(&[10, 20, 30], &mut assigned), vec![0, 1, 2]);
    // 关掉第一个，再把 30 挪到最前：20 仍是 1，30 仍是 2
    assert_eq!(tab_palette_slots(&[30, 20], &mut assigned), vec![2, 1]);
    // 新开 40 领到最小空闲 0，已有颜色不变
    assert_eq!(tab_palette_slots(&[30, 20, 40], &mut assigned), vec![2, 1, 0]);
}
