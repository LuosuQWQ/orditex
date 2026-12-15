//! 2026-12-15 实机 IME 三项修复的无头回归：
//! ① 搜狗组合（读不到 preedit 串）期间 Backspace/Delete/Enter/方向键不落正文；
//! ② 微软拼音自绘预编辑串与正文 galley / 光标顶端对齐（不再偏下）；
//! ③ 回车提交英文：Commit 与同一次回车的 Key::Enter 同帧或紧邻一帧到达时不额外插换行；
//! 无组合时 Backspace / Enter 必须照常工作（守卫不永久禁用）。

use egui::{Event, FullOutput, ImeEvent, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::LumenApp;
use lumen_gui::theme;
use lumen_gui::ui::editor::ime_preedit_top;

const DT: f64 = 1.0 / 60.0;

fn ev_key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

fn ime(ev: ImeEvent) -> Event {
    Event::Ime(ev)
}

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
}

impl H {
    fn new(text: &str) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().cursor = text.len();
        app.doc_mut().anchor = None;
        app.doc_mut().show_welcome = false;
        let mut h = Self { ctx, app, t: 0.0 };
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 800.0))),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n {
            out = self.idle();
        }
        out
    }

    /// 按下 + 抬起同帧的一击（egui 按键判定看 pressed:true）。
    fn tap(&mut self, key: Key) {
        self.frame(vec![key_ev(key, true), key_ev(key, false)]);
        self.idle();
    }

    fn text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }

    fn cursor(&self) -> usize {
        self.app.doc().cursor
    }
}

fn key_ev(key: Key, pressed: bool) -> Event {
    ev_key(key, pressed)
}

/// ① - A：搜狗式「读不到 preedit 串」的组合：只有 winit 的 Enabled 组合态。
/// 组合期间 Backspace/Delete/Enter/方向键都不许碰正文或光标；结束后Backspace/Enter 立刻恢复。
#[test]
fn composing_without_readable_preedit_blocks_backspace_delete_enter_and_arrows() {
    let mut h = H::new("正文");
    h.frame(vec![ime(ImeEvent::Enabled)]);
    h.idle();
    assert!(h.app.ime_preedit.is_empty(), "夹具：搜狗式组合读不到预编辑串");
    assert!(!h.app.ime_preedit_egui.is_empty() == false, "夹具：egui 备用串也为空");
    assert!(h.app.ime_is_composing(), "winit 组合态为真时 ime_is_composing 必须为真");

    let before = h.text();
    let cur = h.cursor();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), before, "组合中按 Backspace 删拼音，绝不能同时删正文");
    assert_eq!(h.cursor(), cur, "组合中 Backspace 不该动正文光标");
    h.tap(Key::Delete);
    assert_eq!(h.text(), before, "组合中 Delete 不该删正文");
    h.tap(Key::Enter);
    assert_eq!(h.text(), before, "组合中 Enter 不该往正文插换行");
    h.tap(Key::ArrowLeft);
    h.tap(Key::ArrowRight);
    h.tap(Key::ArrowUp);
    h.tap(Key::ArrowDown);
    assert_eq!(h.cursor(), cur, "组合中方向键归输入法，不该移动正文光标");
    assert_eq!(h.text(), before);

    // 组合结束（取消）：无 preedit 串、无组合态 → Backspace / Enter 必须立刻恢复正常。
    h.frame(vec![ime(ImeEvent::Disabled)]);
    h.settle(2);
    assert!(!h.app.ime_is_composing(), "Disabled 后不应还在组合态（不能永久禁用编辑键）");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "正", "组合结束后 Backspace 应正常删除最后一个字");
    h.tap(Key::Enter);
    assert_eq!(h.text(), "正\n", "组合结束后 Enter 应正常换行");
}

/// ① - B：结束组合的 Commit 帧（选词上屏，不是回车提交）：Commit 之后 Backspace/Enter 正常。
#[test]
fn after_space_commit_backspace_and_enter_work_normally() {
    let mut h = H::new("base");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("ni".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing());
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "base", "有可读 preedit 时 Backspace 也只归输入法，不删正文");

    // 空格选词上屏：同帧带 Key::Space（非回车键）→ 不武装吞 Enter 的守卫。
    h.frame(vec![
        ev_key(Key::Space, true),
        ev_key(Key::Space, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("你".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "base你", "Commit 应把上屏文字插到正文");
    assert!(!h.app.ime_is_composing(), "提交后组合态应结束");
    assert!(
        !h.app.ime_commit_enter_pending(h.t),
        "空格选词提交（同帧有非回车键）不该武装吞 Enter 守卫"
    );
    // 紧接着的回车是用户真的要换行，必须生效。
    h.tap(Key::Enter);
    assert_eq!(h.text(), "base你\n", "选词提交后的正常回车必须换行");
    // 随后的退格照常删。
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "base你", "无组合时退格必须正常删除");
}

/// ③ - A：回车提交英文，Commit 与同一次回车的 Key::Enter 同帧（Commit 在前）→ 只留英文，不多换行。
#[test]
fn enter_commit_same_frame_commit_before_enter_inserts_no_extra_newline() {
    let mut h = H::new("hello");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("abc".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing(), "组合中");
    assert_eq!(h.text(), "hello", "预编辑阶段不写正文");

    h.frame(vec![
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("abc".into())),
        ime(ImeEvent::Disabled),
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
    ]);
    h.idle();
    assert_eq!(h.text(), "helloabc", "回车提交英文：保留 abc，但同一次回车的 Key::Enter 不得再插换行");
    assert!(!h.text().contains('\n'), "正文不该多出换行");
    assert!(!h.app.ime_is_composing(), "提交后回到正常编辑态");
    assert!(!h.app.ime_commit_enter_pending(h.t), "守卫应已被这一次回车消费");

    // 过一小会儿用户真的按回车：必须正常换行（守卫是一次性的，不永久吞 Enter）。
    h.settle(6);
    h.tap(Key::Enter);
    assert_eq!(h.text(), "helloabc\n", "之后正常回车仍应换行");
}

/// ③ - B：同一帧里 Key::Enter 事件排在 Commit 之前（winit 消息顺序反过来）也不多换行。
#[test]
fn enter_commit_same_frame_enter_before_commit_still_no_extra_newline() {
    let mut h = H::new("hello");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("xyz".into()))]);
    h.idle();
    h.frame(vec![
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("xyz".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "helloxyz", "Enter 先于 Commit 到达也只保留英文，不插换行");
}

/// ③ - C：Commit 帧没有 Key::Enter，同一次回车的 Key::Enter 落在紧随的下一帧 → 仍被一次性吞掉。
#[test]
fn enter_commit_next_frame_enter_is_swallowed_once_then_normal_enter_works() {
    let mut h = H::new("hello");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("raw".into()))]);
    h.idle();
    // 提交帧：没有 Key::Enter。
    h.frame(vec![
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("raw".into())),
        ime(ImeEvent::Disabled),
    ]);
    assert_eq!(h.text(), "helloraw", "提交串上屏");
    assert!(h.app.ime_commit_enter_pending(h.t + DT), "提交后极短窗口内守卫应待命");
    // 紧邻下一帧，多余的 Key::Enter 才到。
    h.frame(vec![ev_key(Key::Enter, true), ev_key(Key::Enter, false)]);
    h.idle();
    assert_eq!(h.text(), "helloraw", "紧邻下一帧的同一次回车也不该多插换行");
    assert!(!h.app.ime_commit_enter_pending(h.t), "守卫只生效一次");
    // 之后正常回车仍工作。
    h.settle(6);
    h.tap(Key::Enter);
    assert_eq!(h.text(), "helloraw\n", "窗口过期后回车恢复正常换行");
}

/// ③ - D：守卫不是永久禁用：正常无 IME 的回车与退格立刻可用；超时后提交后的回车也恢复。
#[test]
fn no_ime_enter_and_backspace_work_immediately() {
    let mut h = H::new("abc");
    h.tap(Key::Enter);
    assert_eq!(h.text(), "abc\n", "无 IME 时 Enter 立即换行");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "abc", "无 IME 时 Backspace 立即删除");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "ab", "连续退格正常");
}

/// ②：微软拼音自绘预编辑串顶端与正文 galley / 光标顶端对齐（真实渲染帧的形状位置断言）。
#[test]
fn self_drawn_preedit_aligns_with_body_galley_top_and_caret_top() {
    // 纯函数：等高时等于正文 galley 顶端（旧公式会再加一次行高居中 → 更低）；更矮的串在正文高度内居中。
    assert_eq!(ime_preedit_top(100.0, 18.0, 18.0), 100.0);
    assert!((ime_preedit_top(100.0, 20.0, 16.0) - 102.0).abs() < 1e-4);
    assert_eq!(ime_preedit_top(42.5, 19.0, 19.0), 42.5);

    let mut h = H::new("hello");
    // 微软拼音：IMM/egui 串非空 → 自绘预编辑串；光标在行尾。
    h.app.ime_preedit = "nihao".to_string();
    h.app.ime_preedit_egui = "nihao".to_string();
    h.idle();
    assert_eq!(h.app.ime_preedit, "nihao", "夹具：自绘预编辑串保持");
    let out = h.idle();

    fn collect(shape: &egui::Shape, acc: &mut Vec<(String, Pos2)>) {
        match shape {
            egui::Shape::Text(t) => acc.push((t.galley.text().to_string(), t.pos)),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut texts = Vec::new();
    for cs in &out.shapes {
        collect(&cs.shape, &mut texts);
    }
    let body = texts
        .iter()
        .find(|(t, _)| t == "hello")
        .unwrap_or_else(|| panic!("没找到正文 hello 的文字形状：{texts:?}"));
    let pre = texts
        .iter()
        .find(|(t, _)| t == "nihao")
        .unwrap_or_else(|| panic!("没找到自绘预编辑串 nihao 的文字形状：{texts:?}"));
    assert!(
        (pre.1.y - body.1.y).abs() < 0.05,
        "预编辑串顶端应和正文 galley 顶端/光标顶端对齐：body_y={} preedit_y={}（差 {}）",
        body.1.y,
        pre.1.y,
        pre.1.y - body.1.y
    );
    // 与旧公式对照：旧 gy = (body_y - 2) + (line_h - pre_h)/2 明显更低；修好后不得再低于正文。
    assert!(pre.1.y <= body.1.y + 0.05, "预编辑串不能画到正文基线下方");
    assert!(pre.1.x > body.1.x, "预编辑串仍跟在正文与光标处（x 在正文之后）");
}

/// 切标签/新建时 clear_ime 也要清掉 winit 组合态，否则搜狗式组合取消后编辑键会一直被吞。
#[test]
fn clear_ime_resets_winit_active_state_so_backspace_still_works() {
    let mut h = H::new("xy");
    h.frame(vec![ime(ImeEvent::Enabled)]);
    h.idle();
    assert!(h.app.ime_is_composing());
    h.app.clear_ime();
    assert!(!h.app.ime_is_composing(), "clear_ime 后不应残留组合态");
    assert!(!h.app.ime_active_egui);
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "x", "clear_ime 之后 Backspace 必须正常删除");
}
