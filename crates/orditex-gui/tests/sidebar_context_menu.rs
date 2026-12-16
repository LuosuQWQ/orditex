//! 实机回归：侧栏行（含标题区和悬停尾标等子控件区域）右键必须真的弹出菜单并保持可见。

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::Project;

fn frame(ctx: &egui::Context, app: &mut OrditexApp, t: &mut f64, events: Vec<Event>) -> FullOutput {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(*t), predicted_dt: 1.0 / 60.0, modifiers: Modifiers::NONE,
        events, focused: true, ..Default::default()
    };
    let out = ctx.run(raw, |c| app.ui(c));
    *t += 1.0 / 60.0;
    out
}

fn setup(tag: &str) -> (egui::Context, OrditexApp, f64) {
    let dir = std::env::temp_dir().join(format!("orditex-rclick-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.md"), "# A\n\nbody\n").unwrap();
    std::fs::write(dir.join("b.md"), "# B\n").unwrap();
    let p = Project::create(&dir, "Right").unwrap();
    let ctx = egui::Context::default();
    orditex_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut app = OrditexApp::new_for_test();
    let mut t = 0.0;
    app.project = Some(p);
    app.doc_mut().show_welcome = false;
    app.sidebar_open = true;
    app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    app.sidebar.invalidate();
    for _ in 0..14 { let _ = frame(&ctx, &mut app, &mut t, vec![]); }
    (ctx, app, t)
}

fn right_click(ctx: &egui::Context, app: &mut OrditexApp, t: &mut f64, p: Pos2) {
    let _ = frame(ctx, app, t, vec![Event::PointerMoved(p)]);
    let _ = frame(ctx, app, t, vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
    let _ = frame(ctx, app, t, vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
}

fn texts(out: &FullOutput) -> Vec<String> {
    fn walk(s: &egui::Shape, v: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => v.push(t.galley.text().to_string()),
            egui::Shape::Vec(x) => for s in x { walk(s, v); },
            _ => {}
        }
    }
    let mut v = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, &mut v); }
    v
}

#[test]
fn right_click_on_row_title_and_tail_icon_really_shows_menu() {
    let (ctx, mut app, mut t) = setup("title");
    let row = app.sidebar.row_hits.iter().find(|(k, _)| k == "a.md").expect("row a.md").1;
    right_click(&ctx, &mut app, &mut t, Pos2::new(row.left() + 70.0, row.center().y));
    assert!(app.sidebar.menu.is_some(), "右键行标题区后菜单状态应打开");
    let out = frame(&ctx, &mut app, &mut t, vec![]);
    let labels: Vec<String> = app.sidebar.menu.as_ref().unwrap().items.iter().map(|i| i.action.label(true).to_string()).collect();
    assert_eq!(labels, vec!["打开", "在新标签中打开", "重命名", "检查器…", "归档", "锁定"]);
    assert!(app.sidebar.menu_hits.is_some());
    let drawn = texts(&out);
    for want in ["打开", "在新标签中打开", "重命名", "检查器…", "归档", "锁定"] {
        assert!(drawn.iter().any(|s| s == want), "菜单项 {want} 必须真的绘制，实际文字 {drawn:?}");
    }
    // Esc 关闭
    let _ = frame(&ctx, &mut app, &mut t, vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    let _ = frame(&ctx, &mut app, &mut t, vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
    let _ = frame(&ctx, &mut app, &mut t, vec![]);
    assert!(app.sidebar.menu.is_none(), "Esc 应关闭侧栏右键菜单");

    // 悬停让行尾归档图标出现，右键直接落在尾标控件上也要弹出同一行菜单。
    let _ = frame(&ctx, &mut app, &mut t, vec![Event::PointerMoved(Pos2::new(row.right() - 24.0, row.center().y))]);
    let _ = frame(&ctx, &mut app, &mut t, vec![]);
    let tail = app.sidebar.tail_hits.iter().find(|h| h.key == "a.md").map(|h| h.rect).unwrap_or_else(|| Rect::from_center_size(Pos2::new(row.right() - 24.0, row.center().y), Vec2::new(18.0, 18.0)));
    right_click(&ctx, &mut app, &mut t, tail.center());
    assert_eq!(app.sidebar.menu.as_ref().map(|m| m.key.as_str()), Some("a.md"), "右键行尾图标必须命中该行菜单");
    let out = frame(&ctx, &mut app, &mut t, vec![]);
    assert!(texts(&out).iter().any(|s| s == "打开"));
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("orditex-rclick-title-{}", std::process::id())));
}

