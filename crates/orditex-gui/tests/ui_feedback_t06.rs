//! T06 / UX-01：提示反馈语义与模态避让。

use egui::{Pos2, RawInput, Rect, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;

fn ctx() -> egui::Context {
    let c = egui::Context::default();
    orditex_gui::fonts::install(&c);
    orditex_gui::theme::apply(&c);
    c
}

fn frame_at(ctx: &egui::Context, app: &mut OrditexApp, t: f64) {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(t),
        predicted_dt: 1.0 / 60.0,
        focused: true,
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.ui(c));
}

fn all_texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(s: &egui::Shape, v: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => v.push(t.galley.text().to_string()),
            egui::Shape::Vec(xs) => for x in xs { walk(x, v); },
            _ => {}
        }
    }
    let mut v = Vec::new();
    for c in &out.shapes { walk(&c.shape, &mut v); }
    v
}

#[test]
fn t06_normal_actions_do_not_push_error_toasts() {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.motion_override = Some(orditex_gui::ui::motion::Policy::Off);
    app.doc_mut().show_welcome = false;
    // 已经整齐的文本：不需要任何修改 -> 若是提示只能是中性 info
    app.doc_mut().buffer = DocBuffer::from_text("干净的一段话。\n".to_string());
    app.doc_mut().dirty = false;
    app.tidy_typography();
    assert!(app.last_error.is_none(), "排版整齐属正常结果，不得进入 last_error");
    assert!(app.toasts.iter().all(|t| !t.error), "排版整齐不得产生错误 toast");

    // 未保存草稿恢复 -> info，不是 error
    app.toasts.clear();
    app.notify_info("已恢复 1 份未保存的修改");
    assert!(app.toasts.iter().all(|t| !t.error), "恢复未保存稿应走 info 而非 error");
}

#[test]
fn t06_info_toast_deferred_during_modal_and_error_moves_top_right() {
    let ctx = ctx();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.motion_override = Some(orditex_gui::ui::motion::Policy::Off);
    app.doc_mut().show_welcome = false;

    // 1. 模态（设置）打开时：info 不画出，且不会被过期清除
    app.prefs_open = true;
    app.notify_info("普通信息回执");
    let t0 = 10.0;
    for k in 0..90 {
        frame_at(&ctx, &mut app, t0 + k as f64 / 60.0);
    }
    // 90 帧=1.5s 原 info 仍存活；模拟 4 秒模态打开（>3.5s 默认寿命）也不应过期
    let mut t = t0 + 1.5;
    let mut saw_info = false;
    for _ in 0..200 {
        t += 1.0 / 60.0;
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
        let out = ctx.run(raw, |c| app.ui(c));
        if all_texts(&out).iter().any(|s| s.contains("普通信息回执")) { saw_info = true; }
    }
    assert!(!saw_info, "模态打开期间普通 info 不应压在设置窗口上");
    assert!(app.toasts.iter().any(|t| t.text == "普通信息回执"), "被延后的 info 不应在模态期间过期");

    // 2. 模态打开期间发生真实错误：可见，但位于右上角、不进入设置面板底部区域
    app.last_error = Some("磁盘写入失败测试".to_string());
    for dt in [0.1, 0.2, 0.3] {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t + dt), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
        let _ = ctx.run(raw, |c| app.ui(c));
    }
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t + 0.4), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
    let out = ctx.run(raw, |c| app.ui(c));
    let found = all_texts(&out).iter().any(|s| s.contains("磁盘写入失败测试"));
    assert!(found, "真实错误在模态打开时仍必须可见");
    // 找到错误文本绘制位置（全输出 Text 形状里该文本的 pos）
    let pos = {
        fn find(s: &egui::Shape) -> Option<Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text().contains("磁盘写入失败测试") => Some(t.pos),
                egui::Shape::Vec(xs) => xs.iter().find_map(find),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|c| find(&c.shape)).expect("error text shape")
    };
    assert!(pos.x > 900.0, "错误提示应在右侧避开居中设置弹窗，实际 x={}", pos.x);
    assert!(pos.y < 120.0, "错误提示应在顶部而非底部，实际 y={}", pos.y);

    // 3. 关闭设置后：延后的 info 正常出现
    app.prefs_open = false;
    for _ in 0..6 { t += 1.0 / 60.0; frame_at(&ctx, &mut app, t); }
    // 直接渲染一帧收集文本
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t + 0.2), predicted_dt: 1.0 / 60.0, focused: true, ..Default::default() };
    let out = ctx.run(raw, |c| app.ui(c));
    assert!(all_texts(&out).iter().any(|s| s.contains("普通信息回执")), "模态关闭后延后的 info 应正常显示");
}
