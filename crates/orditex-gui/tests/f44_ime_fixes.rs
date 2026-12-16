//! 2026-12-15 实机 IME 三项修复的无头回归：
//! ① 搜狗组合（读不到 preedit 串）期间 Backspace/Delete/Enter/方向键不落正文；
//! ② 微软拼音自绘预编辑串与正文 galley / 光标顶端对齐（不再偏下）；
//! ③ 回车提交英文：Commit 与同一次回车的 Key::Enter 同帧或紧邻一帧到达时不额外插换行；
//! 无组合时 Backspace / Enter 必须照常工作（守卫不永久禁用）。

use egui::{Event, FullOutput, ImeEvent, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_gui::ui::editor::ime_preedit_top;

const DT: f64 = 1.0 / 60.0;

fn ev_key(key: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

fn ime(ev: ImeEvent) -> Event {
    Event::Ime(ev)
}

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
}

impl H {
    fn new(text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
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

// ============================================================ 第二轮实机反馈：连续退格删拼音到最后一个

/// ① 微软拼音场景：组合中连续退格删拼音，删到最后一个那一帧组合结束（Disabled/空 Preedit）
/// 与同一次物理 Backspace 同帧到达 → 首个 Backspace 被吞，正文里上一个字符绝不能被连带删掉；
/// 之后无组合的 Backspace 立刻恢复正常。
#[test]
fn backspace_ending_composition_same_frame_does_not_delete_body_before_it() {
    let mut h = H::new("正文");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("n".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing());

    // 组合结束 + 同一次物理 Backspace 同帧（Backspace 事件排在 IME 事件之前也要挡住）。
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Disabled),
    ]);
    assert_eq!(h.text(), "正文", "删最后一个拼音的那一下 Backspace 绝不能连带删正文上一个字符");
    assert_eq!(h.cursor(), "正文".len(), "光标也不该被这枚守卫外的退格移动");
    assert!(!h.app.ime_is_composing(), "Disabled 后已不在组合态");
    assert!(!h.app.ime_backspace_pending(h.t), "结束守卫被这一下 Backspace 一次性消费");

    // 下一帧再按 Backspace 是用户真要删正文：必须正常删除。
    h.idle();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "正", "守卫之后的正常 Backspace 必须删除正文最后一个字");
}

/// 同一场景，事件顺序反过来（IME 的 Preedit("")/Disabled 在前、Key::Backspace 在后）同样只吞这一下。
#[test]
fn backspace_ending_composition_same_frame_ime_events_first_also_swallowed() {
    let mut h = H::new("甲乙");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("ni".into()))]);
    h.idle();
    h.frame(vec![
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Disabled),
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
    ]);
    assert_eq!(h.text(), "甲乙", "IME 事件在前时同帧 Backspace 也被结束守卫吞掉");
    h.idle();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲", "随后正常退格恢复");
}

/// 组合结束帧没有 Backspace；紧邻的下一帧才到 Key::Backspace → 仍被一次性吞掉，再下一次正常。
#[test]
fn backspace_next_frame_after_composition_end_is_swallowed_once_then_normal() {
    let mut h = H::new("abc");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("xyz".into()))]);
    h.idle();
    // 组合结束时没有按键（例如点了别处/输入法自己结束）。
    h.frame(vec![ime(ImeEvent::Preedit(String::new())), ime(ImeEvent::Disabled)]);
    assert_eq!(h.text(), "abc");
    assert!(h.app.ime_backspace_pending(h.t + DT), "组合刚结束：下一帧的 Backspace 守卫应待命");
    // 紧邻下一帧的 Backspace：被吞一次。
    h.frame(vec![ev_key(Key::Backspace, true), ev_key(Key::Backspace, false)]);
    assert_eq!(h.text(), "abc", "紧邻下一帧的首个 Backspace 仍属组合结束余波，不得删正文");
    assert!(!h.app.ime_backspace_pending(h.t), "守卫只生效一次");
    // 再下一次 Backspace 正常删除。
    h.idle();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "ab", "守卫消费后 Backspace 正常删除");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "a", "连续正常退格持续有效");
}

/// 上一帧并未观察到组合，但本帧事件里组合「刚开始就结束」（Preedit→Disabled）且同帧 Backspace：
/// 仍按「本帧曾处于组合/刚结束」武装守卫，吞掉这一下（不能只看上一帧布尔）。
#[test]
fn composition_start_and_end_within_same_frame_still_guards_backspace() {
    let mut h = H::new("XY");
    h.frame(vec![
        ime(ImeEvent::Preedit("n".into())),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Disabled),
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
    ]);
    assert_eq!(h.text(), "XY", "同帧内开始又结束的组合带出的 Backspace 不删正文");
    h.idle();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "X", "之后正常退格恢复");
}

/// 回车/空格提交不是「退格结束组合」：不能误武装 Backspace 守卫，紧随其后的正常退格必须立刻生效。
#[test]
fn enter_or_space_commit_does_not_arm_backspace_guard() {
    // 回车提交英文：紧接 Backspace 立即可删正文最后一个字母。
    let mut h = H::new("hello");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("abc".into()))]);
    h.idle();
    h.frame(vec![
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("abc".into())),
        ime(ImeEvent::Disabled),
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
    ]);
    h.idle();
    assert_eq!(h.text(), "helloabc");
    assert!(!h.app.ime_backspace_pending(h.t + DT), "回车提交不武装 Backspace 守卫");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "helloab", "回车提交后紧接的 Backspace 必须正常删除");

    // 空格选词提交：同帧含非回车键，也不武装 Backspace 守卫。
    let mut h = H::new("base");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("ni".into()))]);
    h.idle();
    h.frame(vec![
        ev_key(Key::Space, true),
        ev_key(Key::Space, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Commit("你".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "base你");
    assert!(!h.app.ime_backspace_pending(h.t + DT), "空格选词提交不武装 Backspace 守卫");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "base", "选词提交后紧接的 Backspace 必须正常删除刚上屏的字");
}

/// 守卫窗口过期后自动失效：不会长期吞掉正常 Backspace。
#[test]
fn backspace_guard_expires_and_normal_backspace_never_disabled() {
    let mut h = H::new("xyz");
    // 纯正常输入（无任何 IME 事件）：一次性连退三下，全部生效。
    h.tap(Key::Backspace);
    h.tap(Key::Backspace);
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "", "无 IME 时连续 Backspace 正常删空");
    let mut h = H::new("mn");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("a".into()))]);
    h.idle();
    h.frame(vec![ime(ImeEvent::Preedit(String::new())), ime(ImeEvent::Disabled)]);
    h.settle(4); // 超过 35ms 守卫窗口
    assert!(!h.app.ime_backspace_pending(h.t), "守卫应按时间过期");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "m", "守卫过期后 Backspace 正常删除");
}


// ============================================================ 第三轮实机反馈：搜狗（TSF）组合期间 Backspace 仍删正文

use orditex_gui::ime::{ime_consumed_key_matches, is_ime_processkey_keydown, note_ime_consumed_key, vk_for_egui_key};

/// 实机（搜狗 16.7 / Win11）原始消息：组合中的字母与 Backspace 全是 `WM_KEYDOWN wp=0xE5`，
/// 期间没有任何 WM_IME_START/END/COMPOSITION，也没有 egui Ime 事件。窗口过程观察者把这些
/// keydown 按还原出的虚拟键码记入队列；编辑器必须把对应的 `Key{pressed:true}` 当输入法已消费。
#[test]
fn sogou_processkey_letters_and_backspaces_never_touch_body_then_normal_backspace_deletes() {
    let mut h = H::new("甲乙丙");
    assert!(!h.app.ime_is_composing(), "搜狗夹具：组合期间应用侧组合态本来就是 false");

    // 打 nihao：5 个 keydown 都被 VK_PROCESSKEY 接管（0x4E/0x49/0x48/0x41/0x4F）。
    for (vk, key) in [(0x4E, Key::N), (0x49, Key::I), (0x48, Key::H), (0x41, Key::A), (0x4F, Key::O)] {
        note_ime_consumed_key(vk);
        h.frame(vec![ev_key(key, true), ev_key(key, false)]);
        assert_eq!(h.text(), "甲乙丙", "拼音字母只是 Key 事件，绝不能写进正文");
        assert_eq!(h.cursor(), "甲乙丙".len());
    }
    h.idle();
    assert!(!h.app.ime_is_composing(), "搜狗组合中应用侧四路组合态都读不到");
    assert!(!h.app.ime_backspace_pending(h.t), "不该武装任何守卫");

    // 连续按 Backspace 删拼音：字母 o→a→h→i→n 五下全部是 VK_PROCESSKEY + Backspace(0x08)。
    for n in 1..=5 {
        note_ime_consumed_key(0x08);
        h.frame(vec![ev_key(Key::Backspace, true), ev_key(Key::Backspace, false)]);
        h.idle();
        assert_eq!(h.text(), "甲乙丙", "第 {n} 下删拼音的 Backspace 不得删正文");
        assert_eq!(h.cursor(), "甲乙丙".len(), "第 {n} 下也不得移动正文光标");
    }
    // 拼音删空后，下一次 Backspace 不再被输入法接管：正常删正文最后一个字。
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙", "退出组合后的普通 Backspace 必须正常删正文一字");
    assert_eq!(h.cursor(), "甲乙".len());
}

/// 搜狗空格选词：Space keydown 被接管（0x20），上屏走 IME Commit；Commit 必须照常插入，Space 不多插空格，
/// 随后普通 Backspace 立即删掉刚上屏的字。
#[test]
fn sogou_processkey_space_commit_inserts_text_and_next_backspace_deletes_normally() {
    let mut h = H::new("甲乙丙");
    for (vk, key) in [(0x4E, Key::N), (0x49, Key::I), (0x48, Key::H), (0x41, Key::A), (0x4F, Key::O)] {
        note_ime_consumed_key(vk);
        h.frame(vec![ev_key(key, true), ev_key(key, false)]);
    }
    h.idle();
    assert_eq!(h.text(), "甲乙丙");

    // 实机事件顺序：Key::Space(pressed) 先到，随后 Ime Enabled/Disabled/Commit("你好")/Disabled。
    note_ime_consumed_key(0x20);
    h.frame(vec![
        ev_key(Key::Space, true),
        ev_key(Key::Space, false),
        ime(ImeEvent::Enabled),
        ime(ImeEvent::Disabled),
        ime(ImeEvent::Commit("你好".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "甲乙丙你好", "选词上屏的 Commit 必须落进正文");
    assert!(!h.app.ime_is_composing(), "提交后无残留组合态");
    assert_eq!(h.app.ime_backspace_until, 0.0, "空格选词不武装退格守卫");

    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙丙你", "提交后普通 Backspace 立即删正文一字");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙丙", "继续退格正常");
}

/// 搜狗回车提交英文：Enter keydown 被接管（0x0D），上屏走 Ime Commit("nihao")。
/// 只上屏文本、不多插换行；守卫在这一次被接管的 Enter 上就地消费，紧接着的真实回车立刻恢复换行。
#[test]
fn sogou_processkey_enter_commit_no_extra_newline_and_guard_consumed() {
    let mut h = H::new("甲乙丙");
    for (vk, key) in [(0x4E, Key::N), (0x49, Key::I), (0x48, Key::H), (0x41, Key::A), (0x4F, Key::O)] {
        note_ime_consumed_key(vk);
        h.frame(vec![ev_key(key, true), ev_key(key, false)]);
    }
    h.idle();
    note_ime_consumed_key(0x0D);
    h.frame(vec![
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
        ime(ImeEvent::Enabled),
        ime(ImeEvent::Disabled),
        ime(ImeEvent::Commit("nihao".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "甲乙丙nihao", "回车提交的英文要上屏");
    assert!(!h.text().contains('\n'), "被接管的 Enter 不能再插一个换行");
    assert_eq!(h.app.ime_commit_until, 0.0, "Enter 守卫已被这次接管的 Enter 消费掉");
    assert!(!h.app.ime_commit_enter_pending(h.t), "守卫不残留");

    // 紧接下一帧用户真的按回车（<60ms）：必须正常换行，不能被残留守卫误吞。
    h.tap(Key::Enter);
    assert_eq!(h.text(), "甲乙丙nihao\n", "提交后的正常回车立即生效");
}

/// 微软拼音回归：组合中 Backspace 同时是 VK_PROCESSKEY(0x08) 且有 Ime Preedit/Disabled 事件。
/// 删到最后一个拼音那一下组合结束、守卫被武装，但这一下已被「输入法接管」跳过，守卫必须就地消费，
/// 紧接的真实 Backspace 才能立即删正文；新路径不得破坏第二轮已修好的行为。
#[test]
fn ms_pinyin_processkey_backspace_ending_composition_consumes_guard_and_next_deletes() {
    let mut h = H::new("甲乙丙");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("ni".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing());

    // 第一下：删 i，串变 n。被接管 + Preedit 更新，正文不动。
    note_ime_consumed_key(0x08);
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        ime(ImeEvent::Preedit("n".into())),
    ]);
    h.idle();
    assert_eq!(h.text(), "甲乙丙", "删拼音的 Backspace 不删正文");
    assert!(h.app.ime_is_composing(), "仍有拼音 n，组合继续");

    // 第二下：删 n，Preedit 清空 + Disabled，组合结束；同一次物理 Backspace 仍带 VK_PROCESSKEY。
    note_ime_consumed_key(0x08);
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Disabled),
    ]);
    assert_eq!(h.text(), "甲乙丙", "删最后一个拼音的那一下绝不能连带删正文上一个字符");
    assert_eq!(h.cursor(), "甲乙丙".len());
    assert!(!h.app.ime_is_composing(), "Disabled 后组合结束");
    assert_eq!(h.app.ime_backspace_until, 0.0, "结束守卫被这次被接管的 Backspace 消费，不残留");

    // 紧接下一帧（两帧内，<35ms）用户真实按 Backspace：必须立刻删正文一字。
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙", "守卫之后的正常 Backspace 必须删除正文最后一个字");
}

/// 队列对账是保守的：只有虚拟键码对得上才吞；残留的无关标记（例如 winit 没产出事件的扩展键）
/// 绝不能把紧随其后的真实 Backspace 一起吞掉。非 Key 事件（Text/IME Commit）不受队列影响。
#[test]
fn stale_or_mismatched_consumed_marker_never_swallows_real_backspace_or_text() {
    // 窗口消息分类纯函数（真机日志归纳）：只有 VK_PROCESSKEY 的 keydown 才算被输入法接管。
    assert!(is_ime_processkey_keydown(0x0100, 0xE5), "WM_KEYDOWN + VK_PROCESSKEY");
    assert!(is_ime_processkey_keydown(0x0104, 0xE5), "WM_SYSKEYDOWN + VK_PROCESSKEY");
    assert!(!is_ime_processkey_keydown(0x0100, 0x08), "组合结束后的普通 Backspace（wp=0x08）必须归应用");
    assert!(!is_ime_processkey_keydown(0x0101, 0xE5), "keyup 不记入队列");
    assert!(!is_ime_processkey_keydown(0x0102, 0xE5), "WM_CHAR 不是按键接管");

    // 纯函数对账表。
    assert_eq!(vk_for_egui_key(Key::Backspace), Some(0x08));
    assert_eq!(vk_for_egui_key(Key::Enter), Some(0x0D));
    assert_eq!(vk_for_egui_key(Key::N), Some(0x4E));
    let mut q = std::collections::VecDeque::from(vec![0x4E]);
    assert!(!ime_consumed_key_matches(&mut q, Key::Backspace), "标记是 N、事件是 Backspace → 不匹配");
    assert!(q.is_empty(), "不匹配的队列项被丢弃，不留给后续按键");
    let mut q = std::collections::VecDeque::from(vec![0x08]);
    assert!(ime_consumed_key_matches(&mut q, Key::Backspace));
    assert!(!ime_consumed_key_matches(&mut q, Key::Backspace), "队列空后一律按普通按键处理");

    // 残留标记 0x4E（没有对应的 egui Key 事件）＋ 真实 Backspace：正文必须被删。
    let mut h = H::new("甲乙丙");
    note_ime_consumed_key(0x4E);
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙", "无关残留标记不能吞掉真实 Backspace");

    // 无标准 IME 事件的帧（搜狗式）：Backspace 被吞，但同帧到达的 Text 仍照常插入。
    let mut h = H::new("甲乙丙");
    note_ime_consumed_key(0x08);
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        Event::Text("好".into()),
    ]);
    h.idle();
    assert_eq!(h.text(), "甲乙丙好", "队列只作用于 Key{{pressed:true}}，Text 上屏不受影响");

    // 标准 IME 事件帧（微软式 Commit）：不启用 PROCESSKEY 兜底，Commit 照常上屏。
    let mut h = H::new("甲乙丙");
    note_ime_consumed_key(0x0D);
    h.frame(vec![
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
        ime(ImeEvent::Enabled),
        ime(ImeEvent::Preedit("hello".into())),
        ime(ImeEvent::Commit("hello".into())),
        ime(ImeEvent::Disabled),
    ]);
    h.idle();
    assert_eq!(h.text(), "甲乙丙hello", "标准 IME 的 Commit 不受 PROCESSKEY 兜底影响、无额外换行");
}

// ============================================================ 第四轮：微软拼音回归隔离（PROCESSKEY 兜底只给没有标准 IME 事件的搜狗式帧）

/// 微软拼音等标准 IME 正在报告组合态时，即使窗口过程同时看到了 VK_PROCESSKEY keydown，
/// 也绝不启用兜底队列：`app.ime_consumed_frame` 必须为空，编辑路径完全交回第二轮的组合/守卫逻辑。
#[test]
fn native_ime_active_frame_ignores_processkey_queue() {
    let mut h = H::new("甲乙丙");
    h.frame(vec![ime(ImeEvent::Enabled), ime(ImeEvent::Preedit("ni".into()))]);
    h.idle();
    assert!(h.app.ime_is_composing());

    // 微软拼音组合中的 Backspace：窗口过程记了 PROCESSKEY(0x08)，但 winit 的 Ime 事件才是真相来源。
    note_ime_consumed_key(0x08);
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        ime(ImeEvent::Preedit("n".into())),
    ]);
    assert!(h.app.ime_consumed_frame.is_empty(), "标准 IME 活跃帧必须忽略 PROCESSKEY 队列");
    assert_eq!(h.text(), "甲乙丙", "组合中仍由既有组合分支保护正文");
    assert!(h.app.ime_is_composing());

    // 组合结束（空 Preedit + Disabled）同帧：仍由第二轮守卫接管，队列不参与。
    note_ime_consumed_key(0x08);
    h.frame(vec![
        ev_key(Key::Backspace, true),
        ev_key(Key::Backspace, false),
        ime(ImeEvent::Preedit(String::new())),
        ime(ImeEvent::Disabled),
    ]);
    assert!(h.app.ime_consumed_frame.is_empty(), "结束帧有 Ime 事件，同样不走兜底");
    assert_eq!(h.text(), "甲乙丙", "删最后一个拼音的 Backspace 不删正文");
    assert_eq!(h.app.ime_backspace_until, 0.0, "第二轮守卫已消费");
    h.idle();
    h.tap(Key::Backspace);
    assert_eq!(h.text(), "甲乙", "随后普通 Backspace 立即删正文");
}

/// 有标准 Ime 事件的单帧（即使上一帧没在组合，例如微软标点/数字选词/提交）也不启用兜底；
/// 同帧的 PROCESSKEY 标记不会让任何编辑键被兜底吞掉。
#[test]
fn frame_with_ime_event_never_uses_processkey_fallback_even_if_prev_frame_idle() {
    let mut h = H::new("甲乙丙");
    assert!(!h.app.ime_is_composing());
    note_ime_consumed_key(0x0D);
    h.frame(vec![
        ev_key(Key::Enter, true),
        ev_key(Key::Enter, false),
        ime(ImeEvent::Enabled),
        ime(ImeEvent::Commit("的".into())),
        ime(ImeEvent::Disabled),
    ]);
    assert!(h.app.ime_consumed_frame.is_empty(), "含 Ime 事件的帧不启用兜底");
    assert_eq!(h.text(), "甲乙丙的", "标准 Commit 上屏，Enter 不多插换行");
    h.idle();
    h.tap(Key::Enter);
    assert_eq!(h.text(), "甲乙丙的\n", "之后真实回车正常换行");
}

/// Ctrl/Alt 快捷键不属于输入法文本消费：即使 TSF 把 Ctrl+A 的 keydown 包成 VK_PROCESSKEY，
/// 在搜狗式兜底生效的帧里也必须放行，Ctrl+A 正常全选。
#[test]
fn ctrl_shortcut_is_never_swallowed_by_processkey_fallback() {
    let mut h = H::new("abc");
    note_ime_consumed_key(0x41);
    let ctrl_a = Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: false,
        modifiers: Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
    };
    h.frame(vec![ctrl_a, Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: false,
        repeat: false,
        modifiers: Modifiers { ctrl: true, command: true, ..Modifiers::NONE },
    }]);
    assert_eq!(h.app.doc().anchor, Some(0), "Ctrl+A 在全选起点");
    assert_eq!(h.cursor(), 3, "Ctrl+A 光标到文末（全选生效，没有被 PROCESSKEY 兜底吞掉）");
    h.idle();
    assert_eq!(h.text(), "abc", "快捷键不改正文");
}

/// 队列对账：遇到不属于当前 egui 键的队首（例如 winit 不发 Key 事件的修饰键/扩展键）要跳过并继续找，
/// 不能让它挡住后面真正匹配的 Backspace；也不能把不匹配的真实按键误吞。
#[test]
fn queue_matching_skips_non_key_entries_and_finds_backspace() {
    let mut q = std::collections::VecDeque::from(vec![0xA2, 0x08]);
    assert!(ime_consumed_key_matches(&mut q, Key::Backspace), "跳过修饰键条目后找到 Backspace");
    assert!(q.is_empty());
    let mut q = std::collections::VecDeque::from(vec![0xA2, 0x08]);
    assert!(!ime_consumed_key_matches(&mut q, Key::S), "Ctrl+S 的 S 与残留 Backspace 不对应");
    assert!(q.is_empty(), "不匹配的条目全部丢弃，不留给下一帧");
    let mut q = std::collections::VecDeque::from(vec![0x25, 0x08]);
    assert!(ime_consumed_key_matches(&mut q, Key::Backspace), "未知/不匹配条目不阻塞后续匹配");
}

/// 第五轮：窗口观察者只入队原始 lParam；虚拟键码必须在 UI 线程取队列时才换算。
/// 这里直接验证原始扫描码路径：Backspace=扫描码0x0E，N=0x31。
#[test]
fn raw_processkey_lparam_is_translated_outside_window_proc() {
    use orditex_gui::ime::{note_ime_raw_processkey, take_ime_consumed_keys};
    let _ = take_ime_consumed_keys();
    note_ime_raw_processkey(0x000E_0001); // Backspace keydown, repeat=1
    note_ime_raw_processkey(0x0031_0001); // N keydown
    assert_eq!(take_ime_consumed_keys(), vec![0x08, 0x4E], "原始 lParam 在取队列时换算为 VK_BACK/VK_N");
    assert!(take_ime_consumed_keys().is_empty(), "取走后队列清空");
}
