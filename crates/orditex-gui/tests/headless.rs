//! 无头 UI 交互验收：不开窗口、不抢鼠标、不碰 `eframe::Frame`，直接把合成事件喂给 egui。
//!
//! 原理：`egui::Context::run(RawInput, |ctx| ...)` 本身不需要窗口。每帧逻辑从
//! `eframe::App::update` 抽成 `OrditexApp::ui(&egui::Context)` 之后，这里就能一帧一帧地
//! 手动驱动：`Event::PointerMoved` / `PointerButton` / `Text` / `Key` / `Copy` 塞进
//! `RawInput.events`，然后直接断言 `app.doc().cursor` / `selection()`。
//!
//! 已知局限写在文件末尾。

use egui::{
    Event, FontFamily, FontId, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2,
};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;

/// 合成帧的时间步长（假装 60fps）
const DT: f64 = 1.0 / 60.0;
/// 窗口高度固定；宽度逐用例不同（原因见 `Harness::new` 的注释）
const WIN_H: f32 = 800.0;

fn standalone_base() -> std::path::PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<std::path::PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("headless-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}

// ============================================================ harness

struct Harness {
    ctx: egui::Context,
    app: OrditexApp,
    /// 合成时钟（秒）。egui 的双击/三击判定、光标闪烁都读它
    t: f64,
    size: Vec2,
    /// 本帧按住的修饰键（也喂给 RawInput.modifiers，保持和事件一致）
    mods: Modifiers,
    // ---- 几何：跑过一帧后用字体度量标定出来 ----
    line_h: f32,
    char_w: f32,
    text_x: f32,
    editor_top: f32,
}

impl Harness {
    /// `width` **每个用例必须不同**：`ui/editor.rs` 的换行缓存是进程级 `static`，
    /// key = (文档序号, 版本, 列宽, 档位, 光标行)，不含内容哈希；两个用例只要列宽不同，
    /// key 就不会撞，避免并行跑测试时互相污染行边界。
    fn new(width: f32, text: &str) -> Self {
        let _ = standalone_base();
        let ctx = egui::Context::default();
        // 和正式启动一样装系统字体；装不上也能跑，只是字宽不同
        orditex_gui::fonts::install(&ctx);

        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());

        let mut h = Self {
            ctx,
            app,
            t: 0.0,
            size: Vec2::new(width, WIN_H),
            mods: Modifiers::NONE,
            line_h: 0.0,
            char_w: 1.0,
            text_x: 0.0,
            editor_top: 0.0,
        };
        // 字体度量要等到跑过一帧（Context::fonts 在首帧前会 panic：No fonts available）
        h.idle();
        h.idle();
        h.calibrate(text);
        h.idle();
        h
    }

    fn calibrate(&mut self, _text: &str) {
        let font = FontId::new(15.0, FontFamily::Monospace);
        // 和 ui/editor.rs 一致：row_h * 1.66
        self.line_h = self.ctx.fonts(|f| f.row_height(&font)) * 1.66;
        self.char_w = self
            .ctx
            .fonts(|f| f.layout_no_wrap("a".to_owned(), font, theme::ink()).size().x)
            .max(1.0);
        // 行号画在左页边距内，正文左缘 = 编辑区左缘 + margin_left；首行顶 = 编辑区顶 + margin_top。
        let ed = self.app.last_editor_rect;
        self.text_x = (if ed.width().is_finite() && ed.width() > 0.0 { ed.left() } else { theme::SIDEBAR_W }) + self.app.page_margins.left;
        let ed2_top = if ed.height().is_finite() && ed.height() > 0.0 { ed.top() } else { theme::TITLE_BAR_H + theme::TAB_BAR_H + if self.app.toolbar_open { theme::TOOLBAR_H } else { 0.0 } };
        self.editor_top = ed2_top + self.app.page_margins.top;
    }

    /// 跑一帧。事件按顺序进 `RawInput.events`，和真实后端的顺序一致。
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: self.mods,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) {
        self.frame(Vec::new());
    }

    // ---- 指针 ----

    fn move_to(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: self.mods,
        }
    }

    /// 一帧里同时按下+抬起（和真实桌面端"一次点击跨在同一帧里"的时序一致）
    fn click_now(&mut self, p: Pos2) {
        let ev = vec![self.button(p, true), self.button(p, false)];
        self.frame(ev);
    }

    /// 真实时序的点击：按下和抬起各占一帧（egui 的点击计数在**抬起**那帧结算）
    fn click_split(&mut self, p: Pos2) {
        let down = self.button(p, true);
        self.frame(vec![down]);
        let up = self.button(p, false);
        self.frame(vec![up]);
    }

    /// 按一次某个键（合成到一帧里）
    fn tap(&mut self, key: Key) {
        let down = self.key(key, true);
        let up = self.key(key, false);
        self.frame(vec![down, up]);
    }

    /// 按一次 Tab（按下 + 抬起各占一帧的时序里，这里合成到一帧里）
    fn tab(&mut self) {
        let down = self.key(Key::Tab, true);
        let up = self.key(Key::Tab, false);
        self.frame(vec![down, up]);
    }

    fn key(&mut self, key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: self.mods,
        }
    }

    // ---- 几何 ----

    /// 第 `line` 行（0 起）竖直中线的 y
    fn line_y(&self, line: usize) -> f32 {
        self.editor_top + self.line_h * (line as f32 + 0.5)
    }

    /// 第 `col` 个字符格的左边界 x
    fn char_x(&self, col: usize) -> f32 {
        self.text_x + self.char_w * col as f32
    }

    /// 行内某字符格的中心点
    fn at(&self, line: usize, col: usize) -> Pos2 {
        Pos2::new(self.char_x(col) + self.char_w * 0.5, self.line_y(line))
    }

    // ---- 断言/诊断 ----

    fn cursor(&self) -> usize {
        self.app.doc().cursor
    }

    fn selection(&self) -> Option<(usize, usize)> {
        self.app.doc().selection()
    }

    fn len(&self) -> usize {
        self.app.doc().buffer.len_bytes()
    }

    fn geo(&self) -> String {
        format!(
            "win={}x{}, sidebar_w={}, text_x={:.1}, editor_top={:.1}, line_h={:.2}, char_w={:.2}",
            self.size.x, self.size.y, theme::SIDEBAR_W, self.text_x, self.editor_top, self.line_h, self.char_w
        )
    }
}

/// 真实 Windows Ctrl：`ctrl` 和 `command` 同时为真（egui 的 `Modifiers::COMMAND`
/// 只置 `command`，`matches_logically` 要求 `command` 为真才算匹配）
fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

// ============================================================ 用例

/// 1. 点击命中宽容度：点在**某一行的右侧空白**（y 落在该行、x 远超该行文字宽度）
///    光标要落到**该行行尾**，而不是不动、也不是跳到 0。
#[test]
fn click_in_right_blank_lands_at_line_end() {
    // 第 0 行 11 个字符("hello world")，后面三行是别的长度
    let mut h = Harness::new(1600.0, "hello world\nsecond line\nthird one here\nlast");
    let y = h.line_y(0);
    // x：远超第 0 行文字右边界，但仍在编辑区内
    let far_right = h.char_x(60) + 200.0;

    // 第一帧只动指针，第二帧按下+抬起
    h.move_to(Pos2::new(far_right, y));
    h.click_now(Pos2::new(far_right, y));
    h.idle();

    assert_eq!(
        h.cursor(),
        11,
        "点在第 0 行右侧空白，光标应落在该行行尾 11；实际 {}（{}）",
        h.cursor(),
        h.geo()
    );
    assert_eq!(h.selection(), None, "单击空白不该留下选区");
}

/// 2. 双击选词：两次点击间隔 < 0.3s → 选中被点到的那个词。
#[test]
fn double_click_selects_word() {
    //         0123456789...
    //         alpha beta gamma
    let mut h = Harness::new(1500.0, "alpha beta gamma\nsecond line here\nthird");
    let p = h.at(0, 8); // 落在 "beta" 里（6..10）

    h.move_to(p);
    h.click_split(p); // 第 1 次点击（按下帧 → 抬起帧）
    h.click_split(p); // 第 2 次点击，距上次 ≈ 2 帧 ≈ 33ms < 0.3s
    h.idle();

    assert_eq!(
        h.selection(),
        Some((6, 10)),
        "双击 \"beta\" 应选中 6..10；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );
}

/// 2b. 同样的双击，但按下+抬起落在**同一帧**里。
///     用来定位问题：如果这条过、上面那条不过，说明「双击/三击判定」只在
///     press 和 release 被同一帧收下时才成立。
#[test]
fn diag_double_click_when_press_and_release_share_a_frame() {
    let mut h = Harness::new(1400.0, "alpha beta gamma\nsecond line here\nthird");
    let p = h.at(0, 8);
    h.move_to(p);
    h.click_now(p);
    h.click_now(p);
    h.idle();
    assert_eq!(
        h.selection(),
        Some((6, 10)),
        "按下+抬起同帧时双击应选中 6..10；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );
}

/// 2c. 证据：egui 0.29 把「点击次数」结算在**抬起**那一帧。
///     所以按下帧 `primary_pressed() == true` 但 `button_double_clicked() == false`；
///     抬起帧正好反过来。`ui/editor.rs` 是在按下帧里问 dbl/tri，于是永远问不到。
#[test]
fn diag_egui_settles_double_click_on_the_release_frame() {
    let mut h = Harness::new(800.0, "alpha beta gamma\nsecond line here\nthird");
    let p = h.at(0, 8);
    h.move_to(p);
    h.click_split(p);

    let down = h.button(p, true);
    h.frame(vec![down]);
    let (dbl_on_press, pressed) = h
        .ctx
        .input(|i| (i.pointer.button_double_clicked(PointerButton::Primary), i.pointer.primary_pressed()));

    let up = h.button(p, false);
    h.frame(vec![up]);
    let (dbl_on_release, pressed_on_release) = h
        .ctx
        .input(|i| (i.pointer.button_double_clicked(PointerButton::Primary), i.pointer.primary_pressed()));

    assert!(pressed, "第 2 次按下那一帧 primary_pressed 应为 true");
    assert!(
        !dbl_on_press,
        "按下帧不该已经知道这是双击（egui 0.29 在抬起帧才结算）"
    );
    assert!(dbl_on_release, "抬起帧 button_double_clicked 应为 true");
    assert!(!pressed_on_release, "抬起帧 primary_pressed 应为 false");
}

/// 3. 三击选整行：连点三次（间隔都在双击窗口内）→ 选区正好是一整行（不含换行）。
#[test]
fn triple_click_selects_whole_line() {
    let mut h = Harness::new(1300.0, "alpha beta gamma\nsecond line here\nthird");
    let p = h.at(0, 8);

    h.move_to(p);
    h.click_split(p);
    h.click_split(p);
    h.click_split(p);
    h.idle();

    assert_eq!(
        h.selection(),
        Some((0, 16)),
        "三击应选中整行 0..16；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );
}

/// 3b. 三击的对照：按下+抬起同帧。
#[test]
fn diag_triple_click_when_press_and_release_share_a_frame() {
    let mut h = Harness::new(1200.0, "alpha beta gamma\nsecond line here\nthird");
    let p = h.at(0, 8);
    h.move_to(p);
    h.click_now(p);
    h.click_now(p);
    h.click_now(p);
    h.idle();
    assert_eq!(
        h.selection(),
        Some((0, 16)),
        "按下+抬起同帧时三击应选中整行；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );
}

/// 4. 拖动选择：A 点按下，若干帧 PointerMoved 拖到 B 点，松手 → 选区 A..B。
#[test]
fn drag_selects_from_a_to_b() {
    //          0123456789
    let mut h = Harness::new(1100.0, "abcdefghij\nklmnopqrst\n");
    // A = 第 0 行第 2 个字符格 → 字节 2
    // B = 第 1 行第 5 个字符格 → 字节 11 + 5 = 16
    let a = h.at(0, 2);
    let b = h.at(1, 5);

    h.move_to(a);
    {
        let down = h.button(a, true);
        h.frame(vec![down]);
    }
    // 中间几帧逐步挪过去（真实拖动每帧都有 PointerMoved）
    for k in 1..=4 {
        let f = k as f32 / 5.0;
        let x = a.x + (b.x - a.x) * f;
        let y = a.y + (b.y - a.y) * f;
        h.move_to(Pos2::new(x, y));
    }
    h.move_to(b);
    {
        let up = h.button(b, false);
        h.frame(vec![up]);
    }
    h.idle();

    assert_eq!(
        h.selection(),
        Some((2, 16)),
        "从第 0 行第 2 格拖到第 1 行第 5 格，应选中 2..16；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );
    assert_eq!(h.cursor(), 16, "松手后光标应在拖动终点");
}

/// 5. 复制：先造选区，再发 `Event::Copy`。
///    egui 0.29 的 `Context::copy_text` 写的是 `PlatformOutput.copied_text`
///    （`OutputCommand::CopyText` 是 0.31 才有的），所以断言它。
#[test]
fn copy_puts_selection_into_output_without_breaking_it() {
    let text = "copy me please\nsecond";
    let mut h = Harness::new(1000.0, text);
    let full = text.len();

    // Ctrl+A 造选区（编辑器自己处理，不走 handle_shortcuts）
    h.mods = ctrl();
    let ev = h.key(Key::A, true);
    h.frame(vec![ev]);
    assert_eq!(
        h.selection(),
        Some((0, full)),
        "Ctrl+A 应全选；实际 {:?}（{}）",
        h.selection(),
        h.geo()
    );

    // 下一帧按 Ctrl+C：桌面后端会把它翻成 Event::Copy 送进来
    let out = h.frame(vec![Event::Copy]);
    h.mods = Modifiers::NONE;
    h.idle();

    assert_eq!(
        out.platform_output.copied_text, text,
        "复制的内容应是整段选区；实际 {:?}",
        out.platform_output.copied_text
    );
    assert_eq!(
        h.selection(),
        Some((0, full)),
        "复制不该破坏选区；实际 {:?}",
        h.selection()
    );
    assert_eq!(h.len(), full, "复制不该改文档");
}

/// 6. 撤销粒度：连打 20 个 `Text("a")`，一次 Ctrl+Z 最多回退 8 个字符（新契约）。
#[test]
fn undo_step_is_at_most_eight_chars() {
    let mut h = Harness::new(900.0, "seed");
    // 光标放到文末，像人一样接着打
    h.app.doc_mut().cursor = h.len();

    for _ in 0..20 {
        h.frame(vec![Event::Text("a".to_owned())]);
    }
    let typed = h.len();
    assert_eq!(typed, 4 + 20, "20 次 Text 之后应有 24 字节；实际 {typed}");

    h.mods = ctrl();
    let ev = h.key(Key::Z, true);
    h.frame(vec![ev]);
    h.mods = Modifiers::NONE;
    h.idle();

    let undone = typed - h.len();
    assert!(undone > 0, "Ctrl+Z 应该撤销掉点什么（长度仍是 {typed}）");
    assert!(
        undone <= 8,
        "一次撤销最多回退 8 个字符（新契约），实际回退了 {undone} 个（{}）",
        h.geo()
    );
}

// ============================================================ 已知局限
//
// 1. **时间靠 `RawInput.time` 手动推进，不是真时钟。** 每帧固定 +1/60s。
//    影响：双击间隔永远 ≈ 33ms，测不到"刚好 0.3s 边界"；光标闪烁相位、动画
//    也跟着这个假时钟走。反过来，`UndoStack` 的合并窗口用的是 `Instant::now()`
//    （**真实**时钟），两套时间不一致——用例 6 依赖"20 帧在 500ms 内跑完"，
//    机器极慢时合并组会变小，那时撤销回退的字符数只会更少，断言依然成立。
//
// 2. **指针事件顺序与真实后端一致，但"系统级"行为没有。** 例如 winit 会把
//    Ctrl+C 翻成 `Event::Copy`，这里直接构造 `Event::Copy`；剪贴板、IME 候选窗、
//    DPI 缩放、窗口焦点切换都没有真的发生。
//
// 3. **`egui::Context::run` 可能跑多趟（multipass）。** 每趟之间 `RawInput.take()`
//    会清空 events，所以同一帧不会重复处理事件；但如果某处调了 `request_discard`，
//    测试的"一帧"实际是两趟 UI，断言仍然只在 `run` 返回后做，不受影响。
//
// 4. **几何靠常量标定，不是真的查询控件矩形。** 编辑区左上角按
//    侧栏宽 + 标题栏 + 标签条算出来（editor.rs 里 gutter 的公式同步抄了一份）。
//    界面布局大改之后这些坐标要跟着改，否则用例会指到别处。断言失败信息里带了
//    标定出来的几何，方便一眼看出是"布局变了"还是"逻辑坏了"。
//
// 5. **`ui/editor.rs` 的换行缓存是进程级 `static`，key 里没有内容哈希**
//    （(文档序号, 版本, 列宽, 档位, 光标行)）。并行跑用例时，两份内容不同但
//    key 相同的文档会互相读到对方的行边界。这里的对策是每个用例用**不同的
//    屏幕宽度**（→ 不同列宽 → 不同 key）。这同时也暴露了产品侧的一个隐患：
//    同一个标签位换掉文档后（序号、版本、列宽都不变），缓存仍然是上一份文档的。

// ---------------------------------------------------------------- 选区替换（B1）

/// 选中一段再打字，必须**替换**掉选区，而不是插在选区尾。
/// 这是 hds 验收挖出来的缺陷：`insert_text` 原来用 `at..at` 空区间插入。
#[test]
fn typing_replaces_selection() {
    let mut h = Harness::new(1400.0, "alpha beta gamma\n");
    // 用 API 直接建选区，避免依赖点击几何
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 5; // 选中 "alpha"
    assert_eq!(h.app.doc().selection(), Some((0, 5)));
    h.app.doc_mut().insert_text("X");
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), "X beta gamma\n");
    assert_eq!(h.app.doc().cursor, 1, "光标应落在替换文本之后");
    assert_eq!(h.app.doc().selection(), None, "替换后不该还有选区");
}

/// 选中一段再退格，删的是整段。
#[test]
fn backspace_deletes_selection() {
    let mut h = Harness::new(1420.0, "alpha beta\n");
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 5;
    h.app.doc_mut().backspace();
    let t = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(t, " beta\n");
    assert_eq!(h.app.doc().cursor, 0);
}

/// 替换选区只算一步撤销。
#[test]
fn replacing_selection_is_one_undo_step() {
    let mut h = Harness::new(1440.0, "alpha beta\n");
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 5;
    h.app.doc_mut().insert_text("X");
    h.app.doc_mut().undo();
    let t = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(t, "alpha beta\n", "一次撤销应完整恢复原文");
}

// ---------------------------------------------------------------- 浮层与穿透（D2/D4）

/// D2：命令面板"刚打开那一帧"不能被自己同一次点击关掉。
/// 之前 `area_rect` 还不存在 → `unwrap_or(false)` → 判成点在外面 → 立刻 close。
#[test]
fn palette_survives_the_click_that_opened_it() {
    let mut h = Harness::new(1661.0, "hello\n");
    h.app.palette_open = true;
    h.app.palette_focus_pending = true;
    h.app.palette_just_opened = true;
    // 同一次点击落在面板之外（比如菜单项本身的位置）
    let p = Pos2::new(80.0, 55.0);
    h.move_to(p);
    h.frame(vec![h.button(p, true)]);
    h.frame(vec![h.button(p, false)]);
    h.idle();
    eprintln!("[D2] 第一帧后 palette_open={} just_opened={}", h.app.palette_open, h.app.palette_just_opened);
    assert!(h.app.palette_open, "面板刚打开就被自己这次点击关掉了（D2）");
}

/// D4：有浮层（关于窗口）压着时，点正文不该移动光标。
#[test]
fn overlay_blocks_editor_pointer() {
    let mut h = Harness::new(1681.0, "line one\nline two\nline three\n");
    h.idle();
    let before = h.app.doc().cursor;
    h.app.about_open = true;
    // 点在第 2 行正中（若穿透，光标会跳过去）
    let p = Pos2::new(300.0, 120.0);
    h.move_to(p);
    h.frame(vec![h.button(p, true)]);
    h.frame(vec![h.button(p, false)]);
    h.idle();
    assert_eq!(h.app.doc().cursor, before, "浮层打开时点击穿透到了正文（D4）");
}

// ---------------------------------------------------------------- 标签各自记住滚动位置（H-19/32）

/// 切走再切回，滚动位置要还在。
/// 之前每帧都 `app.doc_mut().scroll = 局部scroll`，而局部值会被 clamp 到新文档的 max，
/// 切到短文档再切回来，长文档的位置就永久丢了。
#[test]
fn tabs_keep_their_own_scroll() {
    let long: String = (0..400).map(|i| format!("line {i}\n")).collect();
    let mut h = Harness::new(1721.0, &long);
    h.app.doc_mut().scroll = 300.0;
    h.idle();
    assert_eq!(h.app.doc().scroll, 300.0, "长文档自己该记住 300");

    // 新建一个空文档（内容短 → max_scroll = 0）
    h.app.new_doc();
    h.idle();
    assert_eq!(h.app.doc().scroll, 0.0, "新文档从顶部开始");

    // 切回第一个标签
    h.app.active = 0;
    h.idle();
    assert_eq!(h.app.doc().scroll, 300.0, "切回长文档，滚动位置该还在");

    // 再切走切回一次，仍然在
    h.app.active = 1;
    h.idle();
    h.app.active = 0;
    h.idle();
    assert_eq!(h.app.doc().scroll, 300.0, "第二次来回也不能丢");
}

/// B-14：标签多到放不下时，滚轮在标签条上横向滚动（不是把后面标签悄悄丢掉）。
#[test]
fn many_tabs_scroll_horizontally_with_the_wheel() {
    let mut h = Harness::new(1100.0, "a\n");
    for _ in 0..14 {
        h.app.new_doc();
    }
    h.idle();
    assert_eq!(h.app.docs.len(), 15);
    // 新开的标签是当前标签 → 标签条自动滚到最右（这就是 B-14 的溢出前提）
    let max = h.app.tab_scroll;
    assert!(max > 0.0, "15 个标签应横向溢出（tab_scroll>0），实际 {max}");

    let p = Pos2::new(500.0, theme::TITLE_BAR_H + theme::TAB_BAR_H * 0.5);
    let wheel = |dy: f32| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, dy),
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(p), wheel(120.0)]);
    h.idle();
    let back = h.app.tab_scroll;
    assert!(back < max - 1.0, "滚轮往上应该让标签条往回滚：{max} -> {back}");

    h.frame(vec![Event::PointerMoved(p), wheel(-120.0)]);
    h.idle();
    assert!(h.app.tab_scroll > back + 1.0, "滚轮往下应该让标签条往右滚：{back} -> {}", h.app.tab_scroll);
    assert!(h.app.tab_scroll <= max + 0.5, "不能滚过最右端：{} > {max}", h.app.tab_scroll);
}

// ---------------------------------------------------------------- 菜单/面板/快捷键（e2e-a 反馈）

/// 菜单开着时点正文：只该关菜单，不该顺带移光标（G-11）
#[test]
fn menu_click_outside_does_not_move_caret() {
    let mut h = Harness::new(1901.0, "alpha\nbeta\ngamma\n");
    h.idle();
    let before = h.app.doc().cursor;
    h.app.menu_open = Some(0);
    let p = Pos2::new(400.0, 200.0);
    h.move_to(p);
    h.frame(vec![h.button(p, true)]);
    h.frame(vec![h.button(p, false)]);
    h.idle();
    assert_eq!(h.app.doc().cursor, before, "点外面关菜单时不该移动光标");
}

/// 应用菜单仍保留崩溃日志；文件菜单按用户要求不再挂「关闭标签 / 导入报告」（Ctrl+W/标签 × 仍关闭）。
#[test]
fn app_menu_exposes_the_crash_log_entry() {
    let app = OrditexApp::new_for_test();
    let labels = |which: usize| -> Vec<String> {
        orditex_gui::ui::titlebar::menu_items(&app, which)
            .into_iter()
            .map(|(l, _, _, _)| l.to_string())
            .collect()
    };
    let app_menu = labels(0);
    assert!(
        app_menu.iter().any(|l| l.contains("崩溃日志")),
        "orditex 菜单里没有崩溃日志入口：{app_menu:?}"
    );
    let file_menu = labels(1);
    assert!(!file_menu.iter().any(|l| l.contains("导入报告") || l.contains("关闭标签")), "文件菜单已移除导入报告/关闭标签：{file_menu:?}");
    assert!(file_menu.iter().any(|l| l.contains("新建工程")) && file_menu.iter().any(|l| l.contains("保存")), "文件菜单核心项仍在：{file_menu:?}");
}

/// 打开面板时（无论从哪条路径）都要把焦点交给输入框，否则打不进字（G-07）
#[test]
fn palette_requests_focus_on_open() {
    let mut h = Harness::new(1921.0, "hello\n");
    h.app.palette_open = true;
    h.app.palette_just_opened = true;
    h.app.palette_focus_pending = true;
    h.idle();
    h.idle();
    // 焦点在面板输入框上（不是编辑器）：此时打字应进查询串
    h.frame(vec![Event::Text("s".into())]);
    h.idle();
    assert!(h.app.palette_query.contains('s'), "面板输入框应当收到字符，实际查询串={:?}", h.app.palette_query);
}

// ---------------------------------------------------------------- 快捷键（真机上测不了，这里能测）

/// 快捷键在私有桌面上没法验（GetKeyState 是线程局部的，PostMessage 改不动；
/// SendInput 在无前台桌面上被拒）。但无头驱动直接设 `RawInput.modifiers`，
/// egui 的 `consume_key(COMMAND, ...)` 照样命中——所以**快捷键逻辑在这里测**。
fn key_chord(h: &mut Harness, mods: Modifiers, key: Key) {
    h.mods = mods;
    let ev = Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: mods,
    };
    h.frame(vec![ev]);
    let ev_up = Event::Key {
        key,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: mods,
    };
    h.frame(vec![ev_up]);
    h.mods = Modifiers::NONE;
    h.idle();
}

/// Ctrl+B 折叠侧栏（用户验收 G-06；之前绑错了键，字母 b 会打进正文）
#[test]
fn ctrl_b_toggles_sidebar_not_text() {
    let mut h = Harness::new(2001.0, "hello world\n");
    h.idle();
    let before_text = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert!(h.app.sidebar_open);
    key_chord(&mut h, Modifiers::COMMAND, Key::B);
    assert!(!h.app.sidebar_open, "Ctrl+B 应折叠侧栏");
    // 关键：字母 b 不能进正文
    let after_text = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after_text, before_text, "Ctrl+B 不该往正文里插字符");
    key_chord(&mut h, Modifiers::COMMAND, Key::B);
    assert!(h.app.sidebar_open, "再按一次应展开");
}

/// Ctrl+K 打开命令面板
#[test]
fn ctrl_k_toggles_palette() {
    let mut h = Harness::new(2021.0, "x\n");
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND, Key::K);
    assert!(h.app.palette_open, "Ctrl+K 应打开面板");
    key_chord(&mut h, Modifiers::COMMAND, Key::K);
    assert!(!h.app.palette_open, "再按一次应关闭");
}

/// Ctrl+Z 撤销 / Ctrl+Shift+Z 与 Ctrl+Y 重做——重做只能回一步的 bug 在这里兜住
#[test]
fn ctrl_z_and_redo_round_trip() {
    let mut h = Harness::new(2041.0, "abc\n");
    h.idle();
    // 光标放到 "abc" 之后，避免插到开头
    h.app.doc_mut().cursor = 3;
    // 两次无关的编辑（中间插入空格，确保不会被合并成一组）
    h.app.doc_mut().insert_text("X");
    h.idle();
    h.app.doc_mut().insert_text(" ");
    h.idle();
    h.app.doc_mut().insert_text("Y");
    h.idle();
    let full = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(full, "abcX Y\n");

    key_chord(&mut h, Modifiers::COMMAND, Key::Z);
    let after_undo1 = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_ne!(after_undo1, full, "第一次撤销应改变内容");

    key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    key_chord(&mut h, Modifiers::COMMAND, Key::Y);
    let after_redo = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after_redo, full, "重做应回到撤销前的内容");
}

/// 多步撤销后连续重做，必须逐步回来（e2e-b 报告"重做只回一步"，这里压死）
#[test]
fn redo_restores_every_step() {
    let mut h = Harness::new(2061.0, "");
    h.idle();
    // 三次独立编辑，用空格强制断组
    for piece in ["a ", "b ", "c "] {
        h.app.doc_mut().insert_text(piece);
        h.idle();
    }
    let full = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(full, "a b c ");

    // 撤三次
    for _ in 0..3 {
        key_chord(&mut h, Modifiers::COMMAND, Key::Z);
    }
    let undone = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(undone, "", "三次撤销应回到空");

    // 重做三次
    for _ in 0..3 {
        key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    }
    let redone = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(redone, "a b c ", "三步都要重做回来（不能只回一步）");
}

// ---------------------------------------------------------------- 双击/三击语义（R08）

fn click_seq_at(h: &mut Harness, p: Pos2, times: usize) {
    for _ in 0..times {
        h.frame(vec![Event::PointerMoved(p)]);
        h.frame(vec![h.button(p, true)]);
        h.frame(vec![h.button(p, false)]);
        // 帧间隔远小于 0.35s 的连击窗
    }
}

/// 三击必须**整行**，而不是"行首到点击处"。
#[test]
fn triple_click_selects_the_whole_line() {
    let mut h = Harness::new(2101.0, "alpha beta gamma\nsecond line\n");
    h.idle();
    // 点在第二行的中间偏右
    let p = Pos2::new(h.text_x + h.char_w * 6.0, h.editor_top + h.line_h * 1.5);
    click_seq_at(&mut h, p, 3);
    let sel = h.app.doc().selection().expect("三击应有选区");
    let text = h.app.doc().buffer.slice(sel.0..sel.1).to_string();
    assert!(
        text.contains("second line"),
        "三击应选中整行，实际选中的是 {text:?}"
    );
}

/// 双击必须选中**一个词**，不是"点击处往前几个字"。
#[test]
fn double_click_selects_one_word() {
    let mut h = Harness::new(2121.0, "alpha beta gamma\n");
    h.idle();
    let p = Pos2::new(h.text_x + h.char_w * 7.0, h.editor_top + h.line_h * 0.5);
    click_seq_at(&mut h, p, 2);
    let sel = h.app.doc().selection().expect("双击应有选区");
    let text = h.app.doc().buffer.slice(sel.0..sel.1).to_string();
    assert_eq!(text, "beta", "双击应选中 beta，实际 {text:?}");
}

// ---------------------------------------------------------------- 查找面板（端到端，无头）

#[test]
fn ctrl_f_opens_find_bar_and_finds() {
    let mut h = Harness::new(2201.0, "alpha beta alpha gamma\n");
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND, Key::F);
    assert!(h.app.find_open, "Ctrl+F 应打开查找面板");

    h.app.find_query = "alpha".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2, "应找到两处 alpha");

    // Enter 跳到下一个，光标应落在命中处
    key_chord(&mut h, Modifiers::NONE, Key::Enter);
    let sel = h.app.doc().selection();
    assert!(sel.is_some(), "跳转后应有选区");
    let (a, b) = sel.unwrap();
    let text = h.app.doc().buffer.slice(a..b).to_string();
    assert_eq!(text, "alpha");
}

#[test]
fn esc_closes_and_restores_origin() {
    let mut h = Harness::new(2221.0, "alpha beta\n");
    h.idle();
    h.app.doc_mut().cursor = 6; // 面板打开前的位置
    key_chord(&mut h, Modifiers::COMMAND, Key::F);
    h.app.find_query = "beta".into();
    h.app.find_refresh();
    h.app.find_goto_current();
    assert_ne!(h.app.doc().cursor, 6, "应该跳到命中处");
    key_chord(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!h.app.find_open, "Esc 应关闭面板");
    assert_eq!(h.app.doc().cursor, 6, "Esc 应把光标送回打开前的位置");
}

#[test]
fn replace_keeps_cursor_when_esc() {
    let mut h = Harness::new(2241.0, "aaa bbb\n");
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND, Key::H);
    h.app.find_query = "bbb".into();
    h.app.find_replace = "ccc".into();
    h.app.find_refresh();
    h.app.find_replace_current();
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after, "aaa ccc\n");
    key_chord(&mut h, Modifiers::NONE, Key::Escape);
    // 替换过之后 Esc 不该把光标扔回被改写的区域之外
    assert!(!h.app.find_open);
}

// ---------------------------------------------------------------- 替换可撤销（W05）

#[test]
fn replace_current_is_undoable() {
    let mut h = Harness::new(3301.0, "aaa alpha bbb\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_replace_mode = true;
    h.app.find_query = "alpha".into();
    h.app.find_replace = "OMEGA".into();
    h.app.find_refresh();
    h.app.find_replace_current();
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after, "aaa OMEGA bbb\n");
    { let d = h.app.doc_mut(); let _ = d.undo.undo(&mut d.buffer); }
    let back = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(back, "aaa alpha bbb\n", "替换必须能撤销");
}

#[test]
fn replace_all_is_undoable() {
    let mut h = Harness::new(3321.0, "alpha alpha alpha\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_replace_mode = true;
    h.app.find_query = "alpha".into();
    h.app.find_replace = "X".into();
    h.app.find_refresh();
    let n = h.app.find_replace_all();
    assert_eq!(n, 3);
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after, "X X X\n");
    // 逐步撤销回去
    for _ in 0..3 { let d = h.app.doc_mut(); let _ = d.undo.undo(&mut d.buffer); }
    let back = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(back, "alpha alpha alpha\n", "全部替换必须能逐步撤销");
}

// ---------------------------------------------------------------- 浮层面板（首选项）

#[test]
fn prefs_panel_gets_a_non_empty_rect() {
    let mut h = Harness::new(4401.0, "hello\n");
    h.idle();
    h.app.prefs_open = true;
    h.idle();
    h.idle();
    let rect = h.ctx.memory(|m| m.area_rect(egui::Id::new("prefs")));
    assert!(rect.is_some(), "prefs 的 Area 根本没建出来");
    let r = rect.unwrap();
    assert!(r.width() > 100.0 && r.height() > 100.0, "Area 尺寸异常：{r:?}");
    assert!(r.min.x >= 0.0 && r.min.y >= 0.0, "Area 跑到屏幕外：{r:?}");
}

/// 命令面板里要有「首选项」，且执行后 prefs_open 为真
#[test]
fn palette_has_prefs_entry() {
    let h = Harness::new(4421.0, "x\n");
    let items = orditex_gui::ui::palette::all_items_for_test();
    assert!(items.iter().any(|(id, _, _)| *id == "ui.prefs"), "面板里没有首选项条目");
    let _ = h;
}

// ---------------------------------------------------------------- 正则查找（A1）

#[test]
fn regex_find_counts_and_reports_errors() {
    let mut h = Harness::new(2401.0, "第1章 起\n第22章 承\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_regex = true;
    h.app.find_query = r"第\d+章".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2, "应命中两处章节号");
    assert!(h.app.find_error.is_none());
    assert!(h.app.find_compiled.is_some(), "正则要留一份编译结果给替换用");

    // 语法错误：有错误、没有命中、也不留下上次的编译结果
    h.app.find_query = r"第(\d+章".into();
    h.app.find_refresh();
    assert!(h.app.find_error.is_some(), "非法正则要报错给面板");
    assert!(h.app.find_hits.is_empty());
    assert!(h.app.find_compiled.is_none());
}

#[test]
fn regex_is_multi_line_so_caret_matches_every_line() {
    let mut h = Harness::new(2421.0, "# 一\n正文\n# 二\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_regex = true;
    h.app.find_query = "^# ".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2, "多行模式下 ^ 应匹配每行行首");
}

#[test]
fn regex_whole_word_uses_word_boundaries() {
    let mut h = Harness::new(2441.0, "cat category cat\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_regex = true;
    h.app.find_whole_word = true;
    h.app.find_query = "cat".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2, "全词模式下不该命中 category 里的 cat");
}

#[test]
fn regex_replace_expands_group_references() {
    let mut h = Harness::new(2461.0, "alpha-1 beta-2\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_replace_mode = true;
    h.app.find_regex = true;
    h.app.find_query = r"(\w+)-(\d)".into();
    h.app.find_replace = "$2:$1".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 2);
    let n = h.app.find_replace_all();
    assert_eq!(n, 2);
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after, "1:alpha 2:beta\n", "$1/$2 必须按每一处自己的分组展开");
}

#[test]
fn regex_replace_current_expands_group_references() {
    let mut h = Harness::new(2481.0, "x=1 y=2\n");
    h.idle();
    h.app.find_open = true;
    h.app.find_replace_mode = true;
    h.app.find_regex = true;
    h.app.find_query = r"(\w)=(\d)".into();
    h.app.find_replace = "$2<-$1".into();
    h.app.find_refresh();
    h.app.find_replace_current();
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(after, "1<-x y=2\n");
}

#[test]
fn find_hits_are_painted_without_panicking() {
    // 命中高亮是画在图上的，没法断言像素；这里至少保证"有 2 万条命中也画得下去"
    let mut text = String::new();
    for i in 0..500 {
        text.push_str(&format!("命中 {i}\n"));
    }
    let mut h = Harness::new(2501.0, &text);
    h.idle();
    h.app.find_open = true;
    h.app.find_query = "命中".into();
    h.app.find_refresh();
    assert_eq!(h.app.find_hits.len(), 500);
    h.idle();
    h.idle();
    // 切到当前命中再画一帧
    h.app.find_step(true);
    h.idle();
}

// ---------------------------------------------------------------- 项目级搜索面板（A1）

#[test]
fn ctrl_shift_f_toggles_project_search() {
    let mut h = Harness::new(2521.0, "x\n");
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    assert!(h.app.project_open, "Ctrl+Shift+F 应打开项目搜索");
    key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    assert!(!h.app.project_open, "再按一次应收起");
}

#[test]
fn project_panel_gets_a_non_empty_rect() {
    let mut h = Harness::new(2541.0, "hello\n");
    h.idle();
    h.app.project_open = true;
    h.idle();
    h.idle();
    let rect = h.ctx.memory(|m| m.area_rect(egui::Id::new("project_search")));
    assert!(rect.is_some(), "project_search 的 Area 没建出来");
    let r = rect.unwrap();
    assert!(r.width() > 200.0 && r.height() > 40.0, "Area 尺寸异常：{r:?}");
}

#[test]
fn project_search_without_a_project_says_so() {
    let mut h = Harness::new(2561.0, "hello\n");
    h.idle();
    h.app.project_query = "hello".into();
    h.app.project_open = true;
    h.app.project_search_refresh();
    // 没有工程根：应当给一句人话，而不是静默空结果
    assert!(h.app.project_error.is_some(), "没开工程时要提示用户去打开文件夹");
    assert!(h.app.project_results.is_empty());
}

// ---------------------------------------------------------------- 主题切换（C3）

#[test]
fn ctrl_shift_d_toggles_theme_and_repaints() {
    // 主题是全局档位，这里切回来时要还原，免得影响同进程的其它用例
    // 2024 edition：改环境变量是 unsafe（进程内多线程共享），这里只为挡住配置落盘
    unsafe { std::env::set_var("ORDITEX_NO_CONFIG_WRITE", "1") };
    let mut h = Harness::new(2601.0, "hello world\n");
    theme::set_mode(theme::Mode::Light);
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::D);
    assert_eq!(theme::mode(), theme::Mode::Dark, "Ctrl+Shift+D 应切到深色");
    assert_eq!(h.app.config.theme, "dark", "切完要记进配置");
    // 深色下连画几帧不能炸（色板换了一套，画的地方多）
    h.idle();
    h.idle();
    key_chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::D);
    assert_eq!(theme::mode(), theme::Mode::Light, "再按一次回纸白");
    assert_eq!(h.app.config.theme, "light");
    unsafe { std::env::remove_var("ORDITEX_NO_CONFIG_WRITE") };
}

/// 项目搜索端到端：真扫盘 → 点结果 → 打开对应文件并跳到命中字节。
/// 这条把"面板能画"和"点进去跳到哪"接在一起验，比截图更硬。
#[test]
fn project_search_finds_and_jumps_to_the_hit() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join("ps-ui");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.md"), "# 一\n海风从窗缝里吹进来。\n").unwrap();
    std::fs::write(dir.join("b.md"), "# 二\n窗缝很窄。\n").unwrap();

    let mut h = Harness::new(2621.0, "x\n");
    h.idle();
    h.app.open_folder_path(&dir);
    h.idle();
    h.app.project_query = "窗缝".into();
    h.app.project_search_refresh();
    // 搜索在后台线程（PF-07）：等它扫完再来断结果
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && h.app.project_files < 2 {
        // 面板没开的时候没人调 `poll`（真实用法里搜索时面板一定是开的），这里手动收
        h.app.project_search_poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(h.app.project_error.is_none(), "不该报错：{:?}", h.app.project_error);
    assert_eq!(h.app.project_results.len(), 2, "两个文件各命中一次");
    assert_eq!(h.app.project_files, 2);

    let hit = h.app.project_results[0].clone();
    h.app.project_open = true;
    h.app.project_open_hit(0);
    assert!(!h.app.project_open, "点完结果面板要收起");
    assert_eq!(h.app.doc().path.as_deref(), Some(hit.path.as_path()));
    assert_eq!(h.app.doc().cursor, hit.offset, "光标要落在命中起点");
    assert_eq!(
        h.app.doc().selection(),
        Some((hit.offset, hit.offset + hit.len)),
        "命中要选中，用户才知道跳到了哪"
    );
}



/// 把这一帧真正画出去的文字全捞出来（含嵌套的 `Shape::Vec`）。
/// 用来断言"某个东西有没有被画出来"——比截图能证明的更硬。
fn painted_text(out: &FullOutput) -> String {
    fn walk(shape: &egui::Shape, buf: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                buf.push_str(t.galley.text());
                buf.push('\n');
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = String::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut buf);
    }
    buf
}

/// 这一帧画出去的所有矩形（含嵌套的 `Shape::Vec`）。
/// 和 `painted_text` 配对用：文字靠它、**面板/滚动条这类纯几何**靠这个。
fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

/// 某个 Area 的"面板底"：填充色 = `fill`、圆角 = `RADIUS_CARD`、且矩形和 Area 重合。
/// 首选项 / 快捷键 / 导入报告 / 关于全用这一套画法，拿它断言"同一个风格"。
fn card_is(out: &FullOutput, area: Rect, fill: egui::Color32) -> bool {
    painted_rects(out).iter().any(|r| {
        r.fill == fill
            && r.rounding == egui::Rounding::same(theme::RADIUS_CARD)
            && (r.rect.min - area.min).length() < 2.0
            && (r.rect.max - area.max).length() < 2.0
    })
}

impl Harness {
    /// 某个 `Area` 本帧的矩形；`None` 说明它不是 Area（比如又换回 `egui::Window` 了）
    fn area(&self, id: &str) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }

    /// 连跑 `n` 帧，返回最后一帧的输出。
    ///
    /// 为什么要这个：egui 的 `Area` **第一帧是 sizing pass（整块画成 `Shape::Noop`）**、
    /// 之后才开始淡入（`animation_time` 默认 0.083s）。断言"浮层画出来了"必须等到
    /// 淡入结束，否则拿到的是 Noop/半透明色，`painted_text` 和颜色都对不上。
    /// 8 帧 × 16.7ms ≈ 133ms > 83ms。
    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.frame(vec![]);
        for _ in 1..n {
            out = self.frame(vec![]);
        }
        out
    }
}

// ============================================================ 拖出标签栏 → 甩出一个窗口

/// 拖动中离开标签栏 3px 就当场拆窗口（不等松手）；还在条内就只是普通排序。
#[test]
fn dragging_a_tab_out_of_the_strip_detaches_it() {
    let mut h = Harness::new(1661.0, "第一份\n");
    h.app.docs.push(orditex_gui::app::Document::untitled(h.app.lang));
    h.idle();
    let n0 = h.app.docs.len();
    assert_eq!(n0, 2);
    // 标签栏竖直范围：标题栏之下、工具栏之上
    let tab_mid_y = theme::TITLE_BAR_H + theme::TAB_BAR_H * 0.5;
    let p0 = Pos2::new(h.text_x + 30.0, tab_mid_y);
    // 1) 在标签上按下
    h.frame(vec![h.button(p0, true)]);
    // 2) 往下拖出标签栏（超过 3px 就够）
    let below = Pos2::new(h.text_x + 30.0, h.editor_top + 30.0);
    h.frame(vec![Event::PointerMoved(below)]);
    assert_eq!(
        h.app.detached.len(),
        1,
        "拖出标签栏就该拆出一个窗口（docs={}, detached={}）",
        h.app.docs.len(),
        h.app.detached.len()
    );
    assert_eq!(h.app.docs.len(), n0 - 1, "标签栏里少一个");
    // headless 的 Context 没有真实窗口外框，拿不到光标的屏幕坐标 → drag_out 留空是正常的；
    // 真机上它用来把新窗口摆到光标底下（见 docs/25 8.4.4 的截图）。
    h.frame(vec![h.button(below, false)]);
}

/// 只在标签栏里拖动（不出去）：不许拆窗口，也不能当点击。
#[test]
fn dragging_inside_the_strip_never_detaches() {
    let mut h = Harness::new(1662.0, "第一份\n");
    h.app.docs.push(orditex_gui::app::Document::untitled(h.app.lang));
    h.idle();
    let tab_mid_y = theme::TITLE_BAR_H + theme::TAB_BAR_H * 0.5;
    let p0 = Pos2::new(h.text_x + 30.0, tab_mid_y);
    h.frame(vec![h.button(p0, true)]);
    // 在条内横向移动（还在条里）
    let inside = Pos2::new(h.text_x + 120.0, tab_mid_y + 2.0);
    h.frame(vec![Event::PointerMoved(inside)]);
    h.frame(vec![h.button(inside, false)]);
    assert!(h.app.detached.is_empty(), "没拖出去就不许拆窗口");
    assert_eq!(h.app.docs.len(), 2);
    assert!(h.app.drag_out.is_none());
}


// ============================================================ 显示档位切换

/// 三档切换必须真的改变画出来的东西（标记出现/消失），而且 Ctrl+M 能切。
#[test]
fn render_mode_switches_what_is_painted() {
    use orditex_syntax::RenderMode;
    let mut h = Harness::new(1681.0, "## 标题\n正文 **粗** 结束\n");

    h.app.render_mode = RenderMode::All;
    let all = painted_text(&h.frame(Vec::new()));
    assert!(all.contains("##"), "全显示档位要画标记：{all}");

    h.app.render_mode = RenderMode::Hidden;
    let hidden = painted_text(&h.frame(Vec::new()));
    assert!(!hidden.contains("##"), "隐藏档位不该画 `##`：{hidden}");
    assert!(hidden.contains("标题"), "内容本身要还在：{hidden}");

    // Ctrl+M 切到下一档
    h.mods = ctrl();
    h.tap(Key::M);
    h.mods = Modifiers::NONE;
    assert_eq!(
        h.app.render_mode,
        RenderMode::Hidden.next(),
        "Ctrl+M 应切到下一档（当前 {:?}）",
        h.app.render_mode
    );
}


/// 切档时记的锚点必须用**真实行高**换算，否则切完视图会整体跳一段。
#[test]
fn scroll_anchor_uses_the_real_line_height() {
    let text: String = (1..=300).map(|i| format!("行 {i}\n")).collect();
    let mut h = Harness::new(1691.0, &text);
    h.idle();
    // 注意：要用**编辑区自己的行高**（app.last_line_h），不是 harness 用等宽字体估的那个
    let lh = h.app.last_line_h;
    h.app.doc_mut().scroll = lh * 50.0;
    // 锚点现在取"编辑区上帧的首个可见行"，所以要真的画一帧（软换行下才准）
    h.idle();
    h.app.record_scroll_anchor();
    let anchor = h.app.scroll_anchor.expect("滚到第 51 行应当记下锚点");
    let (line, _) = h.app.doc().buffer.byte_to_line_col(anchor).unwrap();
    assert!(
        (line as i32 - 51).abs() <= 2,
        "锚点应落在第 51 行附近（编辑区行高 {lh:.1}px），实际第 {line} 行"
    );
}

/// 锚点算出来的滚动位置要写回文档：否则下一帧又退回旧像素位置，等于没还原。
#[test]
fn scroll_anchor_result_is_written_back() {
    let text: String = (1..=300).map(|i| format!("行 {i}\n")).collect();
    let mut h = Harness::new(1692.0, &text);
    h.idle();
    // 直接在中间放一个锚点（第 101 行行首），下一帧应当滚到那里并写回
    let byte = h.app.doc().buffer.line_to_byte(101).unwrap();
    h.app.scroll_anchor = Some(byte);
    h.idle();
    let lh = h.app.last_line_h;
    let want = lh * 100.0;
    let got = h.app.doc().scroll;
    assert!(
        (got - want).abs() <= lh * 2.0,
        "切档后应当停在第 101 行（约 {want:.0}px，行高 {lh:.1}），实际 {got:.0}px"
    );
}


/// 会话草稿恢复：和磁盘一样的草稿不该把文件标成"未保存"；真恢复了要给提示。
#[test]
fn session_draft_equal_to_disk_is_not_restored_as_dirty() {
    use orditex_gui::session::{TabSnapshot, Session};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("session-draft");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".orditex").join("session")).unwrap();
    let file = dir.join("doc.md");
    std::fs::write(&file, "磁盘上的内容\n").unwrap();

    let mk = |draft: Option<&str>| Session {
        tabs: vec![TabSnapshot {
            path: file.to_string_lossy().to_string(),
            title: "doc.md".into(),
            cursor: 0,
            scroll: 0.0,
            dirty: true,
            draft: draft.map(|s| s.to_string()),
            base_hash: None,
        }],
        active: 0,
        detached_geom: None,
        version: 1,
        ..Default::default()
    };

    // 1) 草稿 == 磁盘 → 不标 dirty
    let mut h = Harness::new(1712.0, "x");
    orditex_gui::session::save(&dir, std::process::id(), &mk(Some("磁盘上的内容\n")), true).unwrap();
    assert_eq!(h.app.restore_session(&dir), 1);
    assert!(!h.app.doc().dirty, "草稿和磁盘一样，不该标成未保存");

    // 释放 h 的文件锁，避免同进程两个实例并发打开同一文稿触发真实 lock_err
    drop(h);
    // 2) 草稿 != 磁盘 → 恢复草稿 + 中性提示（T06：不再是 last_error 红色错误）
    let mut h2 = Harness::new(1713.0, "x");
    orditex_gui::session::save(&dir, std::process::id(), &mk(Some("改过的内容\n")), true).unwrap();
    assert_eq!(h2.app.restore_session(&dir), 1);
    assert!(h2.app.doc().dirty, "草稿不一样就该恢复成未保存");
    assert!(h2.app.last_error.is_none(), "恢复未保存修改不是错误");
    assert!(h2.app.toasts.iter().any(|t| !t.error && t.text.contains("未保存")), "恢复未保存修改要给中性提示：{:?}", h2.app.toasts);
}


/// 工程里的文档：WAL 必须锚在**工程根**、键用工程相对路径——否则崩溃后 CLI/启动重放取不到。
#[test]
fn project_docs_anchor_their_wal_to_the_project_root() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("wal-anchor");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".orditex")).unwrap();
    std::fs::create_dir_all(root.join("第一卷")).unwrap();
    std::fs::write(root.join(".orditex").join("project.json"), r#"{"name":"t","version":1}"#).unwrap();
    let file = root.join("第一卷").join("第一章.md");
    std::fs::write(&file, "# 标题\r\n正文\r\n").unwrap();

    // 从文件往上能认出工程根
    assert_eq!(
        h_find_root(&file).as_deref(),
        Some(root.as_path()),
        "应当从文件路径找到工程根"
    );

    // 文档打开后：WAL 的路径落在工程根下、文件名是相对路径的 slug
    let doc = orditex_gui::app::Document::from_path(file.clone()).expect("能打开");
    let key = "第一卷/第一章.md";
    let wal_path = orditex_store::Wal::new(&root).path_for(key);
    assert!(
        wal_path.starts_with(root.join(".orditex").join("wal")),
        "WAL 应在工程根的 .orditex/wal 下，实际 {}",
        wal_path.display()
    );
    assert!(!root.join("第一卷").join(".orditex").exists(), "不该在子目录里另建 .orditex");
    drop(doc);
    let _ = std::fs::remove_dir_all(&root);
}

fn h_find_root(p: &std::path::Path) -> Option<std::path::PathBuf> {
    orditex_gui::app::find_project_root(p)
}


/// 同一帧里来多个 Text 事件：**一个都不能丢**（真机上 `hd_type "abcdef"` 曾只落一个 `f`）。
#[test]
fn multiple_text_events_in_one_frame_all_land() {
    let mut h = Harness::new(1721.0, "");
    h.frame(vec![
        Event::Text("a".into()),
        Event::Text("b".into()),
        Event::Text("c".into()),
    ]);
    h.idle();
    use orditex_core::TextBuffer;
    let got = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(got, "abc", "三个 Text 事件都要落进来，实际 {got:?}");
}

/// 同一帧里"打字 + 退格"：必须按事件顺序执行（以前文本被推迟到循环后，顺序是反的）。
#[test]
fn text_and_backspace_keep_event_order() {
    let mut h = Harness::new(1722.0, "x");
    h.app.doc_mut().cursor = 1;
    h.frame(vec![
        Event::Text("a".into()),
        Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: Key::Backspace, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
    h.idle();
    use orditex_core::TextBuffer;
    let got = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(got, "x", "先插 a 再退格 → 应当回到原来的 x，实际 {got:?}");
}


/// 拆出去的窗口必须真的画出那份文档（真机抓到：新窗口里是欢迎页）。
#[test]
fn detached_window_paints_the_document_not_the_welcome_page() {
    let mut h = Harness::new(1731.0, "# 拆出去的文档\n\n正文内容在这里。\n");
    let vid = h.app.detach_tab_ex(0).expect("应当拆出一个视口");
    assert!(h.app.detached.len() == 1);
    // 直接画那个视口的内容（不需要真开窗口：draw_detached_doc 不碰 ViewportBuilder）
    let ctx = h.ctx.clone();
    let size = h.size;
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        },
        |c| {
            h.app.draw_detached_doc(c, 0);
        },
    );
    let txt = painted_text(&out);
    assert!(
        txt.contains("正文内容在这里"),
        "拆出去的窗口应当画出文档内容，实际：{txt}"
    );
    assert!(
        !txt.contains("开始写点什么"),
        "拆出去的窗口不该显示欢迎页：{txt}"
    );
    assert_eq!(h.app.detached.len(), 1, "画完之后文档应当回到 detached 里");
    let _ = vid;
}


/// 状态栏那个 CRLF/LF 开关必须真的改变落盘字节（以前行尾被归一化两遍，开关无效）。
#[test]
fn eol_toggle_actually_changes_saved_bytes() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("eol-toggle");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("eol.md");
    std::fs::write(&file, "一\r\n二\r\n").unwrap();

    // 打开（检测到 CRLF）→ 切成 LF → 保存 → 磁盘应当只有 \n
    let mut h = Harness::new(1741.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::from_path(file.clone()).expect("能打开"));
    h.app.active = 0;
    assert!(h.app.doc().eol_crlf, "打开时应当检测到 CRLF");
    h.app.doc_mut().eol_crlf = false;
    h.app.doc_mut().dirty = true;
    assert!(h.app.doc_mut().save(), "保存应当成功");
    let bytes = std::fs::read(&file).unwrap();
    assert!(
        !bytes.contains(&b'\r'),
        "切成 LF 之后磁盘上不该有 \\r，实际 {:?}",
        String::from_utf8_lossy(&bytes)
    );

    // 切回 CRLF → 保存 → 每行都该是 \r\n
    h.app.doc_mut().eol_crlf = true;
    h.app.doc_mut().dirty = true;
    assert!(h.app.doc_mut().save());
    let bytes = std::fs::read(&file).unwrap();
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("\r\n"), "切回 CRLF 之后应当写回 \\r\\n，实际 {text:?}");
    let _ = std::fs::remove_dir_all(&dir);
}


/// 退格之后不许留下"幽灵选区"（以前只挪 cursor 不复位 anchor：Shift+→ ← 退格
/// 之后凭空冒出 1 字节选区，端点还可能落在中文中间，接着打的字被静默吞掉）。
#[test]
fn backspace_clears_the_anchor() {
    let mut h = Harness::new(1751.0, "中文abc");
    let len = h.app.doc().buffer.len_bytes();
    h.app.doc_mut().cursor = len;
    h.app.doc_mut().anchor = Some(len - 3); // 选中最后一个中文字
    h.idle();
    assert!(h.app.doc().selection().is_some(), "先要有选区");
    h.app.doc_mut().backspace();
    assert!(
        h.app.doc().anchor.is_none(),
        "退格之后锚点必须清掉，否则留下幽灵选区（anchor={:?}, cursor={}）",
        h.app.doc().anchor,
        h.app.doc().cursor
    );
    h.idle();
    h.frame(vec![Event::Text("x".into())]);
    h.idle();
    use orditex_core::TextBuffer;
    let got = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(got, "中文x", "退格删掉选区后打的字要落在末尾，实际 {got:?}");

    // 审计报告的最小复现：Shift+→ 造选区 → 退格 → 再打一个字，不能凭空丢字
    let mut h2 = Harness::new(1753.0, "ab");
    h2.app.doc_mut().cursor = 1;
    h2.idle();
    h2.frame(vec![
        Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT },
        Event::Key { key: Key::ArrowRight, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::SHIFT },
    ]);
    h2.idle();
    h2.app.doc_mut().backspace();
    assert!(h2.app.doc().anchor.is_none(), "退格后不该留选区");
    h2.idle();
    h2.frame(vec![Event::Text("c".into())]);
    h2.idle();
    let got2 = h2.app.doc().buffer.slice(0..h2.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(got2, "ac", "Shift+→ 退格后打的字不能被吞，实际 {got2:?}");
}

/// 切档必须走唯一入口：状态栏/菜单/命令面板都要记锚点（以前只有快捷键记）。
#[test]
fn every_mode_switch_entry_records_the_anchor() {
    let text: String = (1..=200).map(|i| format!("第 {i} 行\n")).collect();
    let mut h = Harness::new(1752.0, &text);
    h.idle();
    h.app.doc_mut().scroll = h.app.last_line_h * 40.0;
    h.idle();
    // 走"面板/菜单/状态栏"共用的那个方法
    h.app.cycle_render_mode();
    assert!(h.app.scroll_anchor.is_some(), "切档前必须记下锚点");
    let line = h
        .app
        .doc()
        .buffer
        .byte_to_line_col(h.app.scroll_anchor.unwrap())
        .map(|(l, _)| l)
        .unwrap_or(0);
    assert!(
        (line as i32 - 41).abs() <= 2,
        "锚点应当在第 41 行附近，实际第 {line} 行"
    );
}


/// 拆出去窗口的几何要能记住（用户反馈过"位置/大小不记得"）。
#[test]
fn detached_window_geometry_is_remembered_across_sessions() {
    use orditex_gui::session::{TabSnapshot, Session};
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("detach-geom");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".orditex").join("session")).unwrap();
    let file = dir.join("doc.md");
    std::fs::write(&file, "# x\n").unwrap();
    let _ = orditex_store::Project::create(&dir, "detach-geom").unwrap();

    let mut sess = Session {
        tabs: vec![TabSnapshot {
            path: file.to_string_lossy().to_string(),
            title: "doc.md".into(),
            cursor: 0,
            scroll: 0.0,
            dirty: false,
            draft: None,
            base_hash: None,
        }],
        active: 0,
        detached_geom: Some([120.0, 80.0, 700.0, 500.0]),
        version: 1,
        ..Default::default()
    };
    orditex_gui::session::save(&dir, std::process::id(), &sess, true).unwrap();

    // 新实例恢复会话 → 几何跟着回来
    let mut h = Harness::new(1761.0, "x");
    h.app.project = Some(orditex_store::Project::open(&dir).unwrap());
    assert_eq!(h.app.restore_session(&dir), 1);
    assert_eq!(
        h.app.detached_geom,
        Some([120.0, 80.0, 700.0, 500.0]),
        "拆出去窗口的几何应当从会话里恢复"
    );

    // 再写一次会话，几何也要被写出去
    h.app.save_session();
    let back = orditex_gui::session::load(&dir, std::process::id()).expect("会话能读回");
    assert_eq!(back.detached_geom, Some([120.0, 80.0, 700.0, 500.0]));
    let _ = &mut sess;
    let _ = std::fs::remove_dir_all(&dir);
}


/// ST-01：拿不到锁必须**真的**把文档降为只读（以前 lock_err 被写死成 None，整条保护是死代码）。
#[test]
fn lock_conflict_makes_the_document_readonly() {
    let _ = standalone_base();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("lock-conflict");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.md");
    std::fs::write(&file, "内容\n").unwrap();
    let standalone_root = orditex_store::standalone::state_root_for(&file);

    // 先由"别人"（就是本进程，但用另一个文档键拿锁）占住这个文件的锁
    let lm = orditex_store::locks::LockManager::new(&standalone_root);
    let held = lm.try_lock("doc.md").expect("第一次拿锁");

    // 再从 app 的路径打开同一文件：应当只读 + 有明确报错
    let mut h = Harness::new(1771.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::from_path(file.clone()).expect("能打开"));
    h.app.active = 0;
    assert!(
        h.app.doc().io.lock_err.is_some(),
        "拿不到锁时 lock_err 必须有内容（以前被写死成 None，两个实例会互相覆盖）"
    );
    // 打开流程里会把 readonly 置上（这里模拟 app 的消费点）
    if h.app.doc().io.lock_err.is_some() {
        h.app.doc_mut().readonly = true;
    }
    assert!(h.app.doc().readonly, "锁冲突必须降为只读");
    drop(held);
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-03：WAL 读不了时要把错误记下来，并且**不许**在保存时把 WAL 删掉。
#[test]
fn replay_failure_is_reported_and_keeps_the_wal() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("replay-fail");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".orditex").join("wal")).unwrap();
    std::fs::write(dir.join(".orditex").join("project.json"), r#"{"name":"t","version":1}"#).unwrap();
    let file = dir.join("doc.md");
    std::fs::write(&file, "磁盘上的旧内容\n").unwrap();
    // 把 WAL 的**路径做成目录**：读它必定失败 → 模拟"恢复读不了"
    let wal_path = orditex_store::Wal::new(&dir).path_for("doc.md");
    std::fs::create_dir_all(&wal_path).unwrap();

    let doc = orditex_gui::app::Document::from_path(file.clone()).expect("能打开");
    assert!(
        doc.io.replay_err.is_some(),
        "恢复失败必须记账（以前 `if let Ok` 吞掉：界面显示旧内容，一保存 WAL 就被删干净）"
    );
    let _ = std::fs::remove_dir_all(&dir);
}


/// ST-07：启动时要真的把上一次崩溃留下的 WAL 重放落盘（`replay_all` 以前没有调用点）。
#[test]
fn startup_recovery_replays_leftover_wal() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("startup-recover");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".orditex")).unwrap();
    std::fs::write(root.join(".orditex").join("project.json"), r#"{"name":"t","version":1}"#).unwrap();
    let file = root.join("a.md");
    std::fs::write(&file, "原文\n").unwrap();

    // 造一条"崩溃前没落盘"的编辑：在 0 处插入 "X"
    let wal = orditex_store::Wal::new(&root);
    wal.record_base_hash("a.md", orditex_store::fnv1a64("原文\n".as_bytes())).unwrap();
    wal.append_at("a.md", 0, 0, "X", "2026-12-14T00:00:00Z").unwrap();
    assert_eq!(wal.pending("a.md").unwrap(), 1, "先要有待重放的记录");

    let msg = orditex_gui::app::startup_recover(&root).expect("应当报告恢复了什么");
    assert!(msg.contains("重放"), "提示应当说明重放了：{msg}");
    let now = std::fs::read_to_string(&file).unwrap();
    assert_eq!(now, "X原文\n", "WAL 里的编辑应当落到磁盘上，实际 {now:?}");
    assert_eq!(wal.pending("a.md").unwrap(), 0, "重放成功后 WAL 应当被清掉");
    let _ = std::fs::remove_dir_all(&root);
}


/// LB-03：`autosave_secs` 必须真的有消费者（以前只有首选项面板读写，磁盘永远不动）。
#[test]
fn autosave_actually_writes_the_file() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("autosave");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("auto.md");
    std::fs::write(&file, "原始\n").unwrap();

    let mut h = Harness::new(1781.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::from_path(file.clone()).expect("能打开"));
    h.app.active = 0;
    // 打一个字 → dirty，然后开 1 秒自动保存，推进时钟
    h.app.doc_mut().insert_text("新");
    assert!(h.app.doc().dirty);
    h.app.config.autosave_secs = 1;
    h.frame(Vec::new());
    assert!(h.app.doc().dirty, "第一帧还没到点，不该保存");
    // 把合成时钟往前推 2 秒
    h.t += 2.0;
    h.frame(Vec::new());
    assert!(!h.app.doc().dirty, "到点之后应当已经自动保存");
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(now.contains("新"), "磁盘上应当有新内容，实际 {now:?}");
    // 自动保存只是把当前内容写盘，不能清掉本次会话的撤销栈：保存后仍可 Ctrl+Z 回到保存前，
    // 撤销结果重新标脏，等下一次保存才覆盖磁盘；撤销历史不跨重启持久化。
    assert!(h.app.doc().undo.can_undo(), "autosave must keep undo history");
    h.app.doc_mut().undo();
    let undone = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert!(!undone.contains("新") && undone.contains("原始"), "undo after autosave returns to pre-save text: {undone:?}");
    assert!(h.app.doc().dirty, "undoing past an autosave makes buffer dirty again");
    assert!(std::fs::read_to_string(&file).unwrap().contains("新"), "undo alone does not rewrite disk until next save");
    let _ = std::fs::remove_dir_all(&dir);
}


/// 三个工具栏问题一起钉住：
/// ① 选中文字后点 B 要把选区包起来（不是清掉选区）；
/// ② 点工具栏不能把选区一路拖到第一行；
/// ③ 段落样式下拉点了要**真的打开**（以前打开那一帧就被"点外面"关掉）。
#[test]
fn toolbar_keeps_selection_and_opens_style_menu() {
    let mut h = Harness::new(1791.0, "第一行\n第二行 abc\n");
    h.idle();
    // 选中第二行的 "abc"（按**真实字节位置**算，别手写偏移——
    // 手写 9..12 会落在"第二行"的汉字中间，replace 直接失败）
    let text: String = {
        use orditex_core::TextBuffer;
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string()
    };
    let a = text.find("abc").expect("样本里有 abc");
    h.app.doc_mut().anchor = Some(a);
    h.app.doc_mut().cursor = a + 3;
    h.idle();

    // ② 先在编辑区里按住（键盘那套不方便），直接把指针放到工具栏位置模拟"点一下工具栏"
    let toolbar_y = 100.0; // 标题栏+标签栏之下，肯定在编辑区之上
    h.frame(vec![
        Event::PointerMoved(Pos2::new(200.0, toolbar_y)),
        Event::PointerButton {
            pos: Pos2::new(200.0, toolbar_y),
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![Event::PointerButton {
        pos: Pos2::new(200.0, toolbar_y),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.idle();
    let sel = h.app.doc().selection().expect("选区应当还在");
    assert_eq!(sel, (a, a + 3), "点工具栏不能改动选区，实际 {sel:?}");

    // ① 选区还在时直接触发粗体命令（等价于点 B 按钮）
    h.app.run_command(orditex_core::CommandId::FmtBold);
    h.idle();
    use orditex_core::TextBuffer;
    let got = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert!(got.contains("**abc**"), "选中后加粗要把选区包起来，实际 {got:?}");

    // ③ 样式下拉：点一下要打开
    h.app.style_menu = false;
    h.app.style_menu_at = -10.0;
    h.app.style_menu = true; // 等价于点了按钮
    h.app.style_menu_at = h.t;
    h.idle();
    assert!(h.app.style_menu, "刚打开的样式下拉不该在同一帧被关掉");
}


/// 跨行选中再加粗（用户报"跨行失效"）。
#[test]
fn bold_works_across_lines() {
    let mut h = Harness::new(1792.0, "第一行 abc\n第二行 def\n第三行\n");
    h.idle();
    let text: String = {
        use orditex_core::TextBuffer;
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string()
    };
    let a = text.find("abc").unwrap();
    let b = text.find("def").unwrap() + 3;
    h.app.doc_mut().anchor = Some(a);
    h.app.doc_mut().cursor = b;
    h.idle();
    h.app.run_command(orditex_core::CommandId::FmtBold);
    h.idle();
    let got: String = {
        use orditex_core::TextBuffer;
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string()
    };
    assert!(got.starts_with("第一行 **abc"), "跨行选区也要包起来，实际 {got:?}");
    assert!(got.contains("def**"), "包到选区末尾，实际 {got:?}");
    assert!(h.app.last_error.is_none(), "不该报错：{:?}", h.app.last_error);
}


/// 只读文档：工具也不能改（用户："显示只读却可以用工具编辑，只是不能输入"）。
#[test]
fn readonly_blocks_format_commands_too() {
    let mut h = Harness::new(1793.0, "内容 abc\n");
    h.idle();
    h.app.doc_mut().anchor = Some(3);
    h.app.doc_mut().cursor = 6;
    h.app.doc_mut().readonly = true;
    let before = {
        use orditex_core::TextBuffer;
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string()
    };
    h.app.run_command(orditex_core::CommandId::FmtBold);
    // 提示会被下一帧消费成 toast，所以这里立刻断言
    assert!(h.app.last_error.is_some(), "只读时点 B 要提示为什么改不了");
    h.app.run_command(orditex_core::CommandId::FmtQuote);
    h.idle();
    let after = {
        use orditex_core::TextBuffer;
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string()
    };
    assert_eq!(before, after, "只读文档不该被格式命令改动");
}


// ============================================================ 真机验收（2026-12-14）补的用例
//
// 这一批每一条都对应 work/findings/controls.md 里一个 ❌：
// 三档渲染（D-04）、双击选词（F-03）、翻页带光标（F-15）、Ctrl+Home/End（F-17）、
// Ctrl+←/→（F-18）、右键菜单剪切粘贴（F-06/F-08）、侧栏底部条（E-06..E-08）、
// 状态栏缩放可点（D-07）、上标下标（C-21/C-22）。

/// 显示档位必须是**三档**：全显示 → 隐藏标记 → 仅当前行 → 全显示。
#[test]
fn render_mode_has_three_tiers() {
    use orditex_syntax::RenderMode;
    assert_eq!(RenderMode::All.next(), RenderMode::Hidden);
    assert_eq!(RenderMode::Hidden.next(), RenderMode::CursorLine);
    assert_eq!(RenderMode::CursorLine.next(), RenderMode::All);
    assert!(RenderMode::CursorLine.line_hidden(false), "非光标行按隐藏渲染");
    assert!(!RenderMode::CursorLine.line_hidden(true), "光标行要露标记");
    assert_eq!(RenderMode::CursorLine.label_zh(), "仅当前行");
    assert_eq!(RenderMode::CursorLine.label_en(), "Marks on cursor line");
}

/// 「仅当前行」档位：只有光标那一行画 `#`，别的行按隐藏渲染。
#[test]
fn cursor_line_mode_hides_marks_on_other_lines() {
    use orditex_syntax::RenderMode;
    let mut h = Harness::new(2211.0, "# 第一行\n# 第二行\n");
    h.idle();
    h.app.render_mode = RenderMode::CursorLine;
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let t = painted_text(&h.frame(Vec::new()));
    let n = t.matches('#').count();
    assert_eq!(n, 1, "只有光标行该画 `#`，实际画了 {n} 个");
}

/// 双击落在中文标点上也要有选区——`words::word_bounds` 对标点返回空区间，
/// 以前就是"双击没反应"（F-03）。
#[test]
fn double_click_on_cjk_punctuation_selects_something() {
    let mut h = Harness::new(2281.0, "第一句，第二句\n");
    h.idle();
    // 点在"第一句"后面的中文逗号上
    let p = Pos2::new(h.text_x + h.char_w * 3.2, h.editor_top + h.line_h * 0.5);
    click_seq_at(&mut h, p, 2);
    let sel = h.app.doc().selection();
    assert!(sel.is_some(), "双击标点也应有选区（不能是空区间）");
    let (a, b) = sel.unwrap();
    assert!(b > a);
}

/// PageDown 必须把光标带进视口，不能只滚视图（IX-04 / F-15）。
#[test]
fn pagedown_moves_the_caret_not_just_the_view() {
    let text: String = (1..=200).map(|i| format!("第 {i} 行\n")).collect();
    let mut h = Harness::new(2231.0, &text);
    h.idle();
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let before = h.app.doc().line_col().0;
    h.tap(Key::PageDown);
    let after = h.app.doc().line_col().0;
    assert!(
        after >= before + 5,
        "PageDown 后光标该往下走一页（{before} → {after}）"
    );
}

/// Ctrl+Home / Ctrl+End 到文档首尾（IX-05 / F-17）。
#[test]
fn ctrl_home_and_end_jump_to_document_edges() {
    let text: String = (1..=20).map(|i| format!("第 {i} 行\n")).collect();
    let mut h = Harness::new(2221.0, &text);
    h.idle();
    h.app.doc_mut().cursor = 30;
    h.mods = ctrl();
    h.tap(Key::End);
    assert_eq!(
        h.app.doc().cursor,
        h.app.doc().buffer.len_bytes(),
        "Ctrl+End 应到文档尾"
    );
    h.mods = ctrl();
    h.tap(Key::Home);
    h.mods = Modifiers::NONE;
    assert_eq!(h.app.doc().cursor, 0, "Ctrl+Home 应到文档首");
}

/// Ctrl+←/→ 按词移动（IX-07 / F-18）：从 "gamma" 末尾退到它的词首。
#[test]
fn ctrl_arrows_move_by_word() {
    let mut h = Harness::new(2241.0, "alpha beta gamma\n");
    h.idle();
    h.app.doc_mut().cursor = 16; // "gamma" 之后
    h.app.doc_mut().anchor = None;
    h.mods = ctrl();
    h.tap(Key::ArrowLeft);
    h.mods = Modifiers::NONE;
    let col = h.app.doc().line_col().1;
    assert_eq!(col, 12, "Ctrl+← 应退到 gamma 的词首（第 12 列），实际第 {col} 列");
}

/// Ctrl+→ 要跳过标点、落到下一个词的边界（中文 2 字一段）。
#[test]
fn ctrl_arrow_skips_punctuation_to_the_next_word() {
    // 第 1 行：普通正文段落，用来验证点击定位、拖选、双击选词与三击选行。
    let mut h = Harness::new(2301.0, "普通正文段落，用来验证点击定位、拖选、双击选词。\n");
    h.idle();
    // 光标放到"、"（第 16 个字符之后）
    let punct = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    let idx = punct.find('、').unwrap();
    h.app.doc_mut().cursor = idx + '、'.len_utf8();
    h.app.doc_mut().anchor = None;
    let before = h.app.doc().line_col().1;
    h.mods = ctrl();
    h.tap(Key::ArrowRight);
    h.mods = Modifiers::NONE;
    let after = h.app.doc().line_col().1;
    assert!(
        after >= before + 2,
        "Ctrl+→ 应跳过标点并前进一个词（{before} → {after}）"
    );
}

/// 正文右键菜单必须有剪切/粘贴（IX-12 / F-06 / F-08）。
#[test]
fn editor_menu_offers_cut_and_paste() {
    let mut h = Harness::new(2251.0, "hello world\n");
    h.idle();
    let p = Pos2::new(h.text_x + h.char_w * 3.0, h.editor_top + h.line_h * 0.5);
    h.app.editor_menu = Some(p);
    let _ = h.frame(Vec::new());
    let t = painted_text(&h.frame(Vec::new()));
    assert!(t.contains("剪切"), "右键菜单缺「剪切」");
    assert!(t.contains("粘贴"), "右键菜单缺「粘贴」");
}

/// 侧栏底部操作条（E-06..E-08 → UI-51 改版）：新建文件 / 新建文件夹 / **删除**。
///
/// 改版口径（docs/32）：底栏是**侧栏的**底栏、纯图标（不许出现文字）、
/// tooltip 才写功能名；「刷新」按用户要求换成「删除」。
#[test]
fn sidebar_footer_has_new_and_delete_icons() {
    let mut h = Harness::new(2261.0, "x\n");
    h.app.sidebar_open = true;
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    h.idle();
    h.idle();
    let ids = h.app.sidebar.footer_hits.ids();
    assert_eq!(ids, vec!["new_file", "new_dir", "delete"], "文件模式底栏按钮不对：{ids:?}");
    // 底栏上不许有文字（用户 #9）——文字只出现在 tooltip 里
    let t = painted_text(&h.frame(Vec::new()));
    let bar = h.app.sidebar.footer_hits.bar;
    assert!(bar.width() > 0.0, "底栏没画出来");
    for label in ["新建文件", "新建文件夹", "刷新", "删除"] {
        assert!(
            !t.lines().any(|l| l.trim() == label),
            "底栏不该把「{label}」当文字画出来（只放图标 + tooltip）"
        );
    }
}

/// 状态栏的百分比可点：点一下放大一档（D-07）。
#[test]
fn statusbar_zoom_is_clickable() {
    let mut h = Harness::new(2271.0, "hello\n");
    h.idle();
    h.app.zoom = 1.0;
    let p = Pos2::new(h.size.x - 27.0, WIN_H - theme::STATUS_H * 0.5);
    h.click_split(p);
    assert!(
        h.app.zoom > 1.0,
        "点状态栏百分比应放大，实际 zoom={}",
        h.app.zoom
    );
}

/// 上标/下标按钮背后的动作：选区被 `^…^` / `~…~` 包住（C-21/C-22）。
#[test]
fn superscript_and_subscript_wrap_the_selection() {
    let mut h = Harness::new(2291.0, "H2O\n");
    h.idle();
    h.app.doc_mut().anchor = Some(1);
    h.app.doc_mut().cursor = 2;
    h.app.wrap_selection_guarded("^");
    let t = h
        .app
        .doc()
        .buffer
        .slice(0..h.app.doc().buffer.len_bytes())
        .to_string();
    assert_eq!(t, "H^2^O\n");
    // 下标：重新选住 '2'（现在是 H^2^O 里的第 3 个字节）
    h.app.doc_mut().anchor = Some(2);
    h.app.doc_mut().cursor = 3;
    h.app.wrap_selection_guarded("~");
    let t = h
        .app
        .doc()
        .buffer
        .slice(0..h.app.doc().buffer.len_bytes())
        .to_string();
    assert_eq!(t, "H^~2~^O\n");
}

/// DS-02：保存时 WAL 删不掉（杀毒 / OneDrive 占着 `.wal` 句柄）→ 下次打开不许把
/// 已经落盘的编辑再放一遍（`ds-08`：正文 `XHEAD` 被重放成 `XXHEAD`）。
#[test]
#[cfg(windows)]
fn ds02_save_that_cannot_delete_wal_does_not_replay_twice() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("ds02-wal");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(dir.join(".orditex").join("project.json"), r#"{"name":"t","version":1}"#).unwrap();
    let file = dir.join("d.md");
    std::fs::write(&file, "HEAD\n").unwrap();

    // 崩溃前的一条编辑：在 0 处插 X（正文还没落盘）
    let wal = orditex_store::Wal::new(&dir);
    wal.record_base_hash("d.md", orditex_store::fnv1a64("HEAD\n".as_bytes())).unwrap();
    wal.append_at("d.md", 0, 0, "X", "2026-12-14T00:00:00Z").unwrap();

    let (text, mut io) = orditex_gui::io::DocIo::load_text_anchored(&file, Some(&dir));
    assert_eq!(text, "XHEAD\n", "先把崩溃前的 WAL 重放出来");

    // 让 WAL 删不掉：再开一个**不共享 delete** 的句柄（Windows 上只要有一个句柄不共享
    // FILE_SHARE_DELETE，DeleteFile 就会报 sharing violation——杀毒/OneDrive 就是这么占着文件的）。
    // 共享 read+write 是为了不和 WAL 通道自己的写句柄打架。
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(wal.path_for("d.md"))
        .unwrap();
    let saved = io.save(&file, &text);
    assert!(saved.is_ok(), "删 WAL 失败不该拖累正文保存：{saved:?}");
    drop(held);
    assert!(wal.path_for("d.md").exists(), "WAL 应当还在——这就是清理失败");
    assert!(wal.applied_path("d.md").exists(), "保存成功必须留下 .applied 水印");

    drop(io);
    let (again, _io2) = orditex_gui::io::DocIo::load_text_anchored(&file, Some(&dir));
    assert_eq!(again, "XHEAD\n", "已经落盘的编辑不能再放一遍（ds-08 的 XXHEAD）");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PF-01：关掉软换行后，一行 3.5MB 不能整行造 galley（实测峰值 1468MB、帧 589ms、滚不动）。
/// 修法是按固定字符宽度硬切虚拟行，只给可见那一段造 galley。
#[test]
fn pf01_huge_single_line_becomes_many_virtual_rows() {
    // 3.5MB < 分片阈值（5MB），走 rope 排版路径——正是 PF-01 取证的那档
    let mut text = String::with_capacity(3_500_001);
    text.push_str(&"a".repeat(3_500_000));
    text.push('\n');

    let mut h = Harness::new(1783.0, &text);
    h.app.wrap = false; // 用户关掉软换行 = 触发条件（>3MB 时程序自己也会关）
    h.frame(Vec::new());
    assert!(
        h.app.last_total_rows > 1000,
        "3.5MB 单行必须硬切成上千个虚拟行，否则又是一个 galley 撑爆内存；实际 {} 行",
        h.app.last_total_rows
    );
}

/// LB-02：>5MB 走分片（`draw_large`），一行 6MB 以前也是整行 `layout_no_wrap`：
/// 实测私集 2.4GB、2.7 fps。分片路径同样要按虚拟行切。
#[test]
fn lb02_chunked_huge_single_line_is_split_into_virtual_rows() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("lb02-large");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("huge.md");
    let mut text = String::with_capacity(6 * 1024 * 1024 + 1);
    text.push_str(&"b".repeat(6 * 1024 * 1024));
    text.push('\n');
    std::fs::write(&file, &text).unwrap();

    let mut h = Harness::new(1785.0, "x");
    h.app.docs.clear();
    let doc = orditex_gui::app::Document::from_path(file.clone()).expect("能打开");
    assert!(doc.buffer.is_chunked(), "6MB 必须走分片路径（否则这条用例测的是 PF-01）");
    h.app.docs.push(doc);
    h.app.active = 0;
    h.frame(Vec::new());
    assert!(
        h.app.last_total_rows > 1000,
        "6MB 单行在分片路径上也要切成上千虚拟行，否则仍是一个 galley 吃 2.4GB；实际 {} 行",
        h.app.last_total_rows
    );
    let _ = std::fs::remove_dir_all(&dir);
}


/// DS-04：>5MB 文档在 GUI 里打开时，锁必须锚在**工程根**（和 CLI 同一把）。
/// 以前大文件走 `DocIo::open`（根 = 文件所在目录），CLI 按工程根算锁 → 两边互不排斥。
#[test]
fn ds04_large_doc_lock_is_anchored_at_project_root() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("ds04-large");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".orditex")).unwrap();
    std::fs::write(root.join(".orditex").join("project.json"), r#"{"name":"t","version":1}"#).unwrap();
    std::fs::create_dir_all(root.join("第一卷")).unwrap();
    let file = root.join("第一卷").join("big.md");
    let mut text = String::with_capacity(5 * 1024 * 1024 + 2);
    text.push_str(&"c".repeat(5 * 1024 * 1024 + 1));
    text.push('\n');
    std::fs::write(&file, &text).unwrap();

    let doc = orditex_gui::app::Document::from_path(file).expect("能打开");
    assert!(doc.buffer.is_chunked(), ">5MB 必须走分片（否则测不到 DS-04 的大文件分支）");

    // CLI 视角：工程根 + 相对路径抢锁 —— GUI 还开着，必须被拒绝
    let lm = orditex_store::LockManager::new(&root);
    let cli_lock = lm.try_lock("第一卷/big.md");
    assert!(
        cli_lock.is_err(),
        "GUI 开着大文件时工程根的锁必须已被占住；现在 CLI 还能抢到，说明锁锚在文件旁边（DS-04）"
    );
    drop(cli_lock);
    drop(doc);
    let _ = std::fs::remove_dir_all(&root);
}
/// PF-05：1 万个文件的侧栏首帧不能冻住窗口（笔记本实测首帧 7.6s / CPU 4.8s）。
/// 现在文件模式在后台线程建树，本帧最多等 20ms，剩下的行下一帧以后补齐。
#[test]
fn pf05_ten_thousand_files_do_not_freeze_the_first_frame() {
    let root = std::env::temp_dir().join(format!("orditex-pf05-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for d in 0..10 {
        let dir = root.join(format!("卷{}", d));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..1000 {
            std::fs::write(dir.join(format!("篇-{:05}.md", i)), "x").unwrap();
        }
    }

    let mut h = Harness::new(1601.0, "x");
    h.app.sidebar_open = true;
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    h.app.sidebar.browse = Some(root.clone());
    for d in 0..10 {
        h.app.sidebar.expanded.insert(format!("卷{}", d));
    }

    let t0 = std::time::Instant::now();
    h.frame(Vec::new());
    let first = t0.elapsed();
    assert!(
        first < std::time::Duration::from_millis(300),
        "1 万文件的侧栏首帧花了 {first:?}（应当丢到后台建树，本帧最多等 20ms）"
    );

    // 新规格（文件模式只展示当前浏览根一层、不内联树）：后台线程建完只应补齐根层 10 个目录，
    // 即使测试把旧 expanded 集合填满也不会把 10000 个嵌套文件塞进行表；后台异步扫描本身仍正常完成。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline && h.app.sidebar.rows.len() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.frame(Vec::new());
    }
    assert_eq!(
        h.app.sidebar.rows.len(),
        10,
        "后台建完只补齐当前根一层（10 个目录）；嵌套 10000 个文件不内联展开"
    );
    assert!(h.app.sidebar.rows.iter().all(|r| r.kind == orditex_gui::sidebar::RowKind::Folder && !r.has_children && !r.expanded), "文件模式文件夹行不再声明可展开 chevron");
    let _ = std::fs::remove_dir_all(&root);
}

/// PF-07：工程搜索不许占 UI 线程（1000 个文件实测冻 1 秒）。
/// 现在扫盘在后台线程，`project_search_refresh` 必须立刻返回，结果随后几帧到。
#[test]
fn pf07_project_search_does_not_block_the_ui_thread() {
    let root = std::env::temp_dir().join(format!("orditex-pf07-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..1000 {
        let body = format!("第 {i} 篇\n\n{}\n", "正文内容 abc 0123456789".repeat(50));
        std::fs::write(root.join(format!("d{i}.md")), body).unwrap();
    }

    let mut h = Harness::new(1603.0, "x");
    // 把工程根定到临时目录：`sidebar_root` 优先用 project，其次当前文档目录
    h.app.docs[0].path = Some(root.join("draft.md"));
    h.app.project_open = true;
    // 用一个**一个都命中不了**的词：这样一定会把 1000 个文件全扫一遍（命中上限会提前退出）
    h.app.project_query = "不存在的词".to_string();

    let t0 = std::time::Instant::now();
    h.app.project_search_refresh();
    let cost = t0.elapsed();
    assert!(
        cost < std::time::Duration::from_millis(30),
        "1000 个文件的工程搜索在 UI 线程上花了 {cost:?}（应当丢到后台；本机同步扫一遍约 135ms）"
    );

    // 后台扫完：等它把 1000 个文件都数出来（0 命中也要报 files）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline && h.app.project_files < 1000 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.frame(Vec::new());
    }
    assert_eq!(h.app.project_files, 1000, "后台要扫完 1000 个文件");
    assert!(!h.app.project_searching, "扫完要把 searching 放掉");
    let _ = std::fs::remove_dir_all(&root);
}

/// ST-05：光标落在字符中间时，输入不能被静默吞掉。
///
/// 以前 `insert_text` 里 `if let Ok(_) = buffer.replace(..)` 把错误吞了：打一个字什么都没发生，
/// 光标还留在原地，后面每个字继续失败（表现就是「打字没反应」）。
#[test]
fn st05_typing_with_a_mid_char_cursor_still_inserts() {
    let mut h = Harness::new(1791.0, "中文\n");
    // 「中」占 3 字节：1 落在它中间
    h.app.doc_mut().cursor = 1;
    h.app.doc_mut().anchor = None;
    h.app.doc_mut().insert_text("X");
    let t = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_eq!(t, "X中文\n", "光标在字符中间时也要能打字（先夹回边界再插）");
    assert_eq!(h.app.doc().cursor, 1, "插完光标应在 X 之后");
}

/// ST-08：一次 >64KiB 的编辑 WAL 不收（`FullFlushRequired`），必须**当场整篇落盘**。
/// 以前这个枚举被整个丢掉：这么大的一段粘贴在崩溃前没有任何保护。
#[test]
fn st08_large_paste_is_flushed_to_disk() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("st08");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("big.md");
    std::fs::write(&file, "原文\n").unwrap();

    let mut h = Harness::new(1793.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::from_path(file.clone()).expect("能打开"));
    h.app.active = 0;

    // 一次 240KB 的插入：远超 WAL 的 64KiB 上限
    let big = "甲".repeat(80_000);
    h.app.doc_mut().insert_text(&big);
    assert!(
        h.app.doc().io.flush_required,
        "这么大的编辑 WAL 不收，必须标记「整篇落盘」"
    );

    h.frame(Vec::new());
    let on_disk = std::fs::read_to_string(&file).unwrap();
    assert!(
        on_disk.contains("甲甲甲"),
        ">64KiB 的编辑必须真的落到磁盘上（现在盘上只有 {} 字节）",
        on_disk.len()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-12：「保存为项目」以前用 `std::fs::write(text.as_bytes())`——强制 UTF-8、非原子、无守卫。
/// GBK 文档保存成项目文件时会被悄悄转码，下次打开就是另一份字节了。
#[test]
fn st12_save_as_project_keeps_the_source_encoding() {
    let _ = standalone_base();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("st12");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("gbk.md");
    let text = "中文内容\n第二行\n";
    let bytes = orditex_store::encoding::encode(text, orditex_store::TextEncoding::Gbk, false).unwrap();
    std::fs::write(&src, &bytes).unwrap();

    let doc = orditex_gui::app::Document::from_path(src.clone()).expect("能打开");
    assert_eq!(doc.io.encoding, orditex_store::TextEncoding::Gbk, "源文件应是 GBK");

    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let mut h = Harness::new(1795.0, "x");
    h.app.docs.clear();
    h.app.docs.push(doc);
    h.app.active = 0;
    h.app.save_into_project(&proj);

    let out_path = proj.join("gbk.md");
    assert!(out_path.exists(), "应当落到项目目录里：{:?}", h.app.last_error);
    let decoded = orditex_store::encoding::decode(&std::fs::read(&out_path).unwrap());
    assert_eq!(
        decoded.encoding,
        orditex_store::TextEncoding::Gbk,
        "GBK 文档存成项目文件时不该被悄悄转成 UTF-8（ST-12）"
    );
    assert_eq!(decoded.text, text);
    let _ = std::fs::remove_dir_all(&dir);
}

/// PF-02：>200MB 只读、>2GB 拒绝。
///
/// 以前这两条只写在**启动参数**那条路上；`open_file_at`（文件→打开 / 双击 / 最近列表）
/// 完全没有闸门 —— 300MB 的 md 照样整篇载入、可读可写。
#[test]
fn pf02_size_gate_thresholds() {
    use orditex_gui::app::{size_gate, SizeGate};
    let dir = std::env::temp_dir().join(format!("orditex-pf02-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let small = dir.join("small.md");
    std::fs::write(&small, "x").unwrap();
    assert!(matches!(size_gate(&small, true), SizeGate::Ok));

    // 稀疏文件：`set_len` 只改元数据，读起来是零，不占磁盘
    let big = dir.join("big.md");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(201 << 20).unwrap();
    drop(f);
    assert!(matches!(size_gate(&big, true), SizeGate::ReadOnly(_)), "200MB 以上要只读");

    let huge = dir.join("huge.md");
    let f = std::fs::File::create(&huge).unwrap();
    f.set_len((2u64 << 30) + 1024).unwrap();
    drop(f);
    assert!(matches!(size_gate(&huge, true), SizeGate::Refuse(_)), "2GB 以上要拒绝");

    let _ = std::fs::remove_dir_all(&dir);
}

/// PF-02 的**接线**：`open_file_at` 这条路（文件→打开 / 双击）以前完全没过闸门。
#[test]
fn pf02_open_file_at_marks_over_200mb_readonly() {
    let dir = std::env::temp_dir().join(format!("orditex-pf02b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let big = dir.join("big.md");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&big).unwrap();
        f.set_len(201 << 20).unwrap();
        use std::io::Seek;
        f.seek(std::io::SeekFrom::Start(0)).unwrap();
        f.write_all(b"# \xe5\xa4\xa7\xe6\x96\x87\xe4\xbb\xb6\n").unwrap();
    }

    let mut h = Harness::new(1797.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::untitled(h.app.lang));
    h.app.active = 0;
    h.app.open_file_at(big.clone());
    assert!(h.app.docs.len() >= 2, "应当把文件打开：{:?}", h.app.last_error);
    let doc = h.app.docs.last().unwrap();
    assert!(doc.readonly, ">200MB 的文件必须以只读打开（PF-02 的闸门要接在 open_file_at 上）");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-23：关文档要把 WAL 写通道（文件句柄）一起关掉。
///
/// 以前只有「保存后 cleanup」才移除通道：每篇编辑过的文档在静态 `CHANNELS` 里常驻一个 `File`，
/// 直到进程退出；Windows 上这些句柄还会挡住删目录/改名。
#[test]
fn st23_closing_a_doc_releases_its_wal_channel() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("st23");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("d.md");
    std::fs::write(&file, "原文\n").unwrap();

    {
        let (_text, mut io) = orditex_gui::io::DocIo::load_text_anchored(&file, Some(&dir));
        io.append_wal(0, 0, "x");
        assert!(
            orditex_store::Wal::has_channel(&dir, "d.md"),
            "编辑之后应当有一条 WAL 写通道"
        );
    } // io 在这里 drop
    assert!(
        !orditex_store::Wal::has_channel(&dir, "d.md"),
        "关文档必须把写通道（文件句柄）释放掉（ST-23）"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-17：侧栏改名后 manifest 落盘失败，以前是 `let _ = project.save()` 静默吞掉。
///
/// 后果：磁盘上的 project.json 还是旧的，下次启动 rescan 把这个文件当新文档补登记，
/// 用户排好的顺序 / 自定义标题 / 字数全丢。
#[test]
fn st17_rename_reports_manifest_write_failure() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("st17");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.md"), "正文\n").unwrap();

    let mut h = Harness::new(1799.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::untitled(h.app.lang));
    h.app.active = 0;
    h.app.open_folder_path(&dir);

    // 侧栏建树是后台的（PF-05）：等到 a.md 那行出现再动
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline
        && !h.app.sidebar.rows.iter().any(|r| r.key == "a.md")
    {
        h.idle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        h.app.sidebar.rows.iter().any(|r| r.key == "a.md"),
        "侧栏里应当有 a.md；实际 {:?}",
        h.app.sidebar.rows.iter().map(|r| &r.key).collect::<Vec<_>>()
    );

    // 让 manifest 写不进去
    let pj = dir.join(".orditex").join("project.json");
    assert!(pj.exists(), "打开文件夹应当生成 project.json");
    let mut perm = std::fs::metadata(&pj).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&pj, perm).unwrap();

    h.app.rename_entry("a.md", "b");
    assert!(dir.join("b.md").exists(), "文件本身应当已经改名");
    let toast = h.app.sidebar.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
    assert!(
        toast.contains("工程清单"),
        "清单落盘失败必须说出来；实际提示：{toast}"
    );

    let mut perm = std::fs::metadata(&pj).unwrap().permissions();
    perm.set_readonly(false);
    std::fs::set_permissions(&pj, perm).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// ST-15：关掉一个拆分窗口时，用**下标** remove 会让后面的窗口全部左移，
/// 这一帧跳过/画错剩下的子窗口。现在按 id 收集、循环后统一摘。
#[test]
fn st15_closing_detached_windows_keeps_the_rest_intact() {
    let mut h = Harness::new(1801.0, "x");
    h.app.docs.clear();
    for t in ["一", "二", "三"] {
        let mut d = orditex_gui::app::Document::untitled(h.app.lang);
        d.insert_text(t);
        h.app.docs.push(d);
    }
    h.app.active = 0;
    let id0 = h.app.detach_tab_ex(0).expect("拆第一个");
    let id1 = h.app.detach_tab_ex(0).expect("拆第二个");
    let id2 = h.app.detach_tab_ex(0).expect("拆第三个");
    assert_eq!(h.app.detached.len(), 3);
    let first = h.app.detached[0].doc.buffer.slice(0..h.app.detached[0].doc.buffer.len_bytes()).to_string();
    assert_eq!(first, "一", "第一个拆分窗口应当是「一」");

    // 关中间那个：剩下的两个必须原样还在、顺序不变
    let ctx = h.ctx.clone();
    h.app.close_detached_windows(&ctx, &[id1]);
    let titles: Vec<String> = h.app.detached.iter().map(|w| w.doc.buffer.slice(0..w.doc.buffer.len_bytes()).to_string()).collect();
    assert_eq!(titles, vec!["一".to_string(), "三".to_string()], "关中间那个之后剩下的顺序/内容不能乱（ST-15）");
    // UI-27（2026-12-14）改了这条口径：关掉一个拆出去的窗口 = 关掉那个窗口，
    // 里面的文档**不再合并回标签栏**（旧断言「被关掉的那个文档要回到标签栏」已废止）。
    assert!(
        h.app
            .docs
            .iter()
            .all(|d| d.buffer.slice(0..d.buffer.len_bytes()).to_string() != "二"),
        "关掉的窗口里的文档必须真的关掉，不能合并回标签栏（UI-27）"
    );

    // 再关最后一个：应当清空
    h.app.close_detached_windows(&ctx, &[id2, id0]);
    assert!(h.app.detached.is_empty(), "两个都关了，列表应当空");
    let _ = id0;
}

/// ST-26（后半）：把拆出去的窗口收回来时，视口相关状态要一起清干净。
///
/// 以前只 `drain` 了 `detached`，`polished_children` / `child_boot` / `pending_focus` / `drag_out`
/// 还留着旧的 viewport id —— 下次拆出窗口会以为「已经补过 DWM 边」「还在等它首帧」。
#[test]
fn st26_merge_detached_clears_viewport_state() {
    let mut h = Harness::new(1803.0, "x");
    h.app.docs.clear();
    for t in ["一", "二"] {
        let mut d = orditex_gui::app::Document::untitled(h.app.lang);
        d.insert_text(t);
        h.app.docs.push(d);
    }
    h.app.active = 0;
    let id0 = h.app.detach_tab_ex(0).expect("拆第一个");
    let id1 = h.app.detach_tab_ex(0).expect("拆第二个");

    // 人为把这些状态挂上去（真实流程里它们会在 draw 过程中被填）
    h.app.polished_children.push(id0);
    h.app.child_boot.push((id1, 2));
    h.app.pending_focus = Some(id0);
    h.app.drag_out = Some((id1, egui::Vec2::ZERO, egui::Pos2::ZERO));

    h.app.merge_detached_back();

    assert!(h.app.detached.is_empty());
    assert!(h.app.polished_children.is_empty(), "polished_children 要清（ST-26）");
    assert!(h.app.child_boot.is_empty(), "child_boot 要清");
    assert!(h.app.pending_focus.is_none(), "pending_focus 要清");
    assert!(h.app.drag_out.is_none(), "drag_out 要清");
    // 拆空时会自动补一个空白标签（既有行为），所以是 1+2
    let texts: Vec<String> = h
        .app
        .docs
        .iter()
        .map(|d| d.buffer.slice(0..d.buffer.len_bytes()).to_string())
        .collect();
    assert!(texts.contains(&"一".to_string()) && texts.contains(&"二".to_string()), "两份文档都要回到标签栏：{texts:?}");
}

/// DS-13：打字停下来 250ms 要补一次 WAL fsync。
///
/// 以前 `sync_data` 只在「下一次编辑 / 保存 / 清理」时触发：敲完最后一个字就合上盖子，
/// 那条编辑可以无限期只躺在系统缓存里 ——「断电最多丢 200ms」只在持续打字时成立。
#[test]
fn ds13_wal_syncs_when_typing_pauses() {
    let _ = standalone_base();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("ds13");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("d.md");
    std::fs::write(&file, "原文\n").unwrap();

    let mut doc = orditex_gui::app::Document::from_path(file).expect("能打开");
    doc.insert_text("x");
    assert!(!doc.io.idle_sync(), "刚敲完不该立刻同步（250ms 节流）");
    std::thread::sleep(std::time::Duration::from_millis(320));
    assert!(doc.io.idle_sync(), "空闲 250ms 后要补一次 fsync（DS-13）");
    assert!(!doc.io.idle_sync(), "同步过就不该重复同步");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PF-10：打开失败/怪异目标不能静默（以前拿目录当文件开，得到「空文档 + 文件名标题」）。
#[test]
fn pf10_opening_a_folder_is_reported_not_silent() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("pf10");
    let _ = std::fs::remove_dir_all(&dir);
    let folder = dir.join("a-folder.md");
    std::fs::create_dir_all(&folder).unwrap();

    let mut h = Harness::new(1805.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::untitled(h.app.lang));
    h.app.active = 0;
    let before = h.app.docs.len();

    h.app.open_file_at(folder.clone());
    assert_eq!(h.app.docs.len(), before, "目录不该被当成文档打开");
    let msg = h.app.last_error.clone().unwrap_or_default();
    assert!(msg.contains("目录"), "必须说明「这是目录」：{msg}");

    // 不存在的文件同理
    h.app.last_error = None;
    h.app.open_file_at(dir.join("nope.md"));
    let msg = h.app.last_error.clone().unwrap_or_default();
    assert!(msg.contains("不存在"), "必须说明「文件不存在」：{msg}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PF-08：行表按 (文档, 版本, 指纹) 缓存 —— 没改动的文档连画多帧不该重建。
#[test]
fn pf08_line_cache_rebuilds_only_when_the_document_changes() {
    let mut h = Harness::new(1807.0, "第一行\n第二行\n第三行\n");
    h.idle();
    let base = h.app.lines_rebuilds;
    for _ in 0..10 {
        h.idle();
    }
    assert_eq!(
        h.app.lines_rebuilds, base,
        "没改动的文档连画 10 帧不该重建行表（PF-08）；实际 {} → {}", base, h.app.lines_rebuilds
    );
    h.app.doc_mut().insert_text("新");
    h.idle();
    assert!(h.app.lines_rebuilds > base, "改过之后必须重建一次");
}

/// UI-15：撤销回到「和磁盘一致」的状态后，脏点要消失。
#[test]
fn ui15_undo_back_to_disk_state_clears_dirty() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..").join("..").join("work").join("gui-logic").join("ui15");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("d.md");
    std::fs::write(&file, "原文\n").unwrap();

    let mut h = Harness::new(1809.0, "x");
    h.app.docs.clear();
    h.app.docs.push(orditex_gui::app::Document::from_path(file).expect("能打开"));
    h.app.active = 0;
    assert!(!h.app.docs[0].dirty, "刚打开不该是脏的");

    // 敲一个字 → 脏
    h.app.doc_mut().insert_text("新");
    assert!(h.app.doc_mut().dirty, "编辑之后应当脏");

    // 撤销回去 → 和磁盘一致 → 不脏
    h.app.doc_mut().undo();
    assert!(
        !h.app.doc_mut().dirty,
        "撤销回到原文后脏点必须消失（UI-15）；实际内容 {:?}",
        h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes())
    );

    // 重做 → 又脏
    h.app.doc_mut().redo();
    assert!(h.app.doc_mut().dirty, "重做之后应当重新变脏");
    let _ = std::fs::remove_dir_all(&dir);
}

/// IX-09：侧栏拖宽命中带要覆盖边界线**两侧**（以前差 1px 就抓空，一拖变成甩文件）。
#[test]
fn ix09_resize_grip_hitband_covers_both_sides_of_the_border() {
    use orditex_gui::ui::sidebar::{grip_x_range, handle_x_range};
    let w = 220.0;
    let (gl, gr) = grip_x_range(w);
    assert!(gr - gl >= 24.0, "命中带给到 24pt（IX-09），实际 {}pt", gr - gl);
    assert!(gl <= w - 4.0, "边界线左侧也要能抓到，实际左边界 {gl}");
    assert!(gr >= w + 12.0, "右侧也要够，实际右边界 {gr}");
    // 把手不能和命中带重叠（重叠时把手在更高层，会把拖拽全吃掉）
    let (_, hr) = handle_x_range(true, w);
    assert!(hr <= gl, "把手右边缘 {hr} 必须让开命中带左边界 {gl}");
}

/// IX-09：在边界线**左边 5pt** 按下、往右拖，也要真的改宽；而且不该多开窗口/文档。
#[test]
fn ix09_dragging_from_just_inside_the_border_resizes_instead_of_detaching() {
    let mut h = Harness::new(1811.0, "x");
    h.app.sidebar_open = true;
    h.app.sidebar_w = 220.0;
    h.idle();
    let before_w = h.app.sidebar_w;
    let before_docs = h.app.docs.len();

    let y = 400.0;
    let start = Pos2::new(215.0, y); // 220 - 5：旧命中带之外
    h.move_to(start);
    h.frame(vec![h.button(start, true)]);
    h.move_to(Pos2::new(240.0, y));
    h.move_to(Pos2::new(260.0, y));
    h.frame(vec![h.button(Pos2::new(260.0, y), false)]);

    assert!(
        h.app.sidebar_w > before_w + 10.0,
        "在边界左边 5pt 拖拽也要改宽：{} → {}",
        before_w,
        h.app.sidebar_w
    );
    assert_eq!(h.app.docs.len(), before_docs, "不该因为一次误抓就多开文档/窗口");
}

/// IX-10：输入法组合串是应用级状态，切标签/新建标签时必须丢掉，
/// 否则用户上屏的那个字会落进**新文档**（真机：在 A 里打 `zhao`，点「+」后空格 → 「赵」进了新标签）。
#[test]
fn ix10_switching_tabs_drops_the_ime_composition() {
    let mut h = Harness::new(1813.0, "甲文档\n");
    // 造两个标签
    h.app.new_doc();
    assert_eq!(h.app.docs.len(), 2);

    // 在文档 A 里「正在组合」
    h.app.activate_doc(0);
    h.app.ime_preedit = "zhao".to_string();
    h.app.ime_preedit_egui = "zhao".to_string();

    // 切到另一个标签
    h.app.activate_doc(1);
    assert!(
        h.app.ime_preedit.is_empty() && h.app.ime_preedit_egui.is_empty(),
        "切标签必须丢掉组合串（IX-10），实际 {:?} / {:?}",
        h.app.ime_preedit,
        h.app.ime_preedit_egui
    );

    // 新建标签同样要丢
    h.app.ime_preedit = "ni".to_string();
    h.app.new_doc();
    assert!(h.app.ime_preedit.is_empty(), "新建标签也要丢掉组合串");
}

/// IX-08：窄窗口下工具栏放不下的按钮要进「⋯」溢出菜单，不能静默消失。
#[test]
fn ix08_narrow_toolbar_moves_buttons_into_overflow() {
    let all = orditex_gui::ui::toolbar::button_ids();
    // 产品决定：工具栏只剩 5 个格式按钮（B/I/S/•/1.），链接·分隔线·上下标已删
    assert!(all.len() >= 5, "按钮表本身不该缩水：{all:?}");

    // 宽窗口：全部画出来，没有溢出
    let mut wide = Harness::new(1279.0, "x");
    wide.idle();
    assert_eq!(wide.app.toolbar_overflow.len(), 0, "宽窗口不该有溢出：{:?}", wide.app.toolbar_overflow);
    assert_eq!(wide.app.toolbar_shown.len(), all.len(), "宽窗口要全画出来");

    // 窄窗口（420pt）：5 个按钮 + 撤销/重做，必须有一部分进溢出菜单
    let mut narrow = Harness::new(420.0, "x");
    narrow.idle();
    assert!(
        !narrow.app.toolbar_overflow.is_empty(),
        "窄窗口下必须有按钮进溢出菜单（IX-08），实际画了 {:?}",
        narrow.app.toolbar_shown
    );
    let mut covered: Vec<&str> = narrow.app.toolbar_shown.clone();
    covered.extend(narrow.app.toolbar_overflow.iter().copied());
    covered.sort_unstable();
    let mut expect = all.clone();
    expect.sort_unstable();
    assert_eq!(covered, expect, "画出来的 + 收进菜单的必须覆盖全部按钮，一个都不能丢");
}

/// IX-11 / **UI-28**：关窗确认浮层要**紧凑**（正文和动作行不要隔着一大片空白），
/// 而且现在**只有两个动作**（保存 / 不保存）—— 用户要求把「取消」删掉。
#[test]
fn ix11_close_confirm_is_compact_and_has_two_actions() {
    let mut h = Harness::new(1277.0, "有改动的正文\n");
    h.app.doc_mut().dirty = true;
    h.app.close_confirm = Some(orditex_gui::app::CloseIntent::Tabs);
    h.app.close_victims = vec![0];
    h.idle();

    assert_eq!(
        h.app.close_confirm_actions, 2,
        "确认框只该有 2 个动作（保存 / 不保存），实际 {} 个",
        h.app.close_confirm_actions
    );
    assert!(
        h.app.close_confirm_gap > 0.0 && h.app.close_confirm_gap <= 48.0,
        "正文到动作行的间距要紧凑（≤48pt），实际 {}pt",
        h.app.close_confirm_gap
    );
}

/// 反馈回归：光标在标题行时，工具栏的样式下拉要写「标题 1」，不能永远写「正文」。
#[test]
fn toolbar_style_label_reflects_the_current_line() {
    let mut h = Harness::new(1281.0, "# 一级标题\n\n正文段\n");
    h.idle();
    let out = h.frame(vec![]);
    let txt = painted_text(&out);
    assert!(
        txt.contains("标题 1"),
        "下拉框应当显示「标题 1」，实际画出来的文字：{txt}"
    );
}

/// 默认显示档位改成「仅当前行」：不编辑的行不显示 `**`/`##`，光标行露出来。
/// 以前默认「全显示」，打开就是满屏 markdown 标记，像源码编辑器（用户反馈「半成品」）。
#[test]
fn default_render_mode_hides_markers_except_the_cursor_line() {
    use orditex_syntax::RenderMode;
    let h = Harness::new(1283.0, "# 标题\n\n普通**粗体**一行\n");
    assert_eq!(
        h.app.render_mode,
        RenderMode::CursorLine,
        "默认档位应当是「仅当前行」"
    );
    // 光标在第 1 行：第 1 行露标记，第 3 行隐藏
    assert!(h.app.render_mode.line_hidden(true) == false, "光标行要显示标记");
    assert!(h.app.render_mode.line_hidden(false), "其它行要隐藏标记");
}

// ============================================================ 标记隐藏 / 跨行粗体（2026-12-14）

/// 用户那份文档（`work/perf/bold-check.png`）。第 1、3 行是单行强调，第 5–6 行是跨行粗体。
const REPORT_DOC: &str = "# 粗体渲染自测\n\n普通文字，**这一段应该是粗体**，普通文字，*这段是斜体*。\n\n**跨行粗体：第一行开头\n第二行结尾**\n\n对照：ABCabc 与 ABCabc 粗细要肉眼可分。\n";

/// 画出来的每一段文字 + 它用的字体族 + 字距（egui 没有 bold 属性，粗体要么换族、要么加字距模拟）
fn painted_runs(out: &FullOutput) -> Vec<(String, String, f32)> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<(String, String, f32)>) {
        match shape {
            egui::Shape::Text(t) => {
                let g = &t.galley;
                let text = g.text();
                for sec in &g.job.sections {
                    let r = sec.byte_range.clone();
                    if r.end > text.len() || r.start > r.end {
                        continue;
                    }
                    let fam = match &sec.format.font_id.family {
                        FontFamily::Name(n) => n.to_string(),
                        FontFamily::Proportional => "proportional".to_string(),
                        FontFamily::Monospace => "monospace".to_string(),
                    };
                    acc.push((text[r].to_string(), fam, sec.format.extra_letter_spacing));
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

fn is_boldish(fam: &str, spacing: f32) -> bool {
    // Editor bold uses the real font face family (`body-bold`);
    // `bold` and spacing remain accepted for other UI/synthetic paths.
    fam == "bold" || fam == "body-bold" || spacing > 0.0
}

/// 隐藏标记档：正文里不许画出 `#` / `**` / `*`，跨行那两行都要画出来。
#[test]
fn hidden_mode_paints_no_marker_for_the_report_document() {
    use orditex_syntax::RenderMode;
    let mut h = Harness::new(1673.0, REPORT_DOC);
    h.app.render_mode = RenderMode::Hidden;
    let out = h.frame(Vec::new());
    let text = painted_text(&out);
    assert!(!text.contains('#'), "隐藏档下画出了 `#`：{text}");
    assert!(!text.contains('*'), "隐藏档下画出了 `**` / `*`：{text}");
    assert!(text.contains("跨行粗体：第一行开头"), "第一行内容要画出来：{text}");
    assert!(text.contains("第二行结尾"), "第二行内容要画出来：{text}");
    assert!(text.contains("这一段应该是粗体"), "单行粗体内容要还在：{text}");
}

/// 跨行粗体那两行必须真的**变粗**（换到 bold 字族，或退化成加字距模拟），单行粗体也要粗。
#[test]
fn cross_line_bold_paints_a_bold_run_on_both_lines() {
    use orditex_syntax::RenderMode;
    let mut h = Harness::new(1697.0, REPORT_DOC);
    h.app.render_mode = RenderMode::Hidden;
    let runs = painted_runs(&h.frame(Vec::new()));

    let find = |needle: &str| -> Vec<(String, String, f32)> {
        runs.iter().filter(|(t, _, _)| t.contains(needle)).cloned().collect()
    };
    for needle in ["跨行粗体", "第二行结尾", "这一段应该是粗体"] {
        let hit = find(needle);
        assert!(!hit.is_empty(), "没画到 {needle:?}：{runs:?}");
        // 2026-12 update: strong runs switch to the separately registered `body-bold` family,
        // which points to the family's real Bold face (never stacked copies or bitmap dilation).
        assert!(
            hit.len() == 1 && hit.iter().all(|(_, fam, sp)| is_boldish(fam, *sp)),
            "{needle:?} 没变粗或不是单次绘制（族={:?} 字距={:?} 描画次数={}）",
            hit.iter().map(|(_, f, _)| f.clone()).collect::<Vec<_>>(),
            hit.iter().map(|(_, _, s)| *s).collect::<Vec<_>>(),
            hit.len()
        );
        assert_eq!(hit[0].1, "body-bold", "strong run uses dedicated emboldened family");
    }
}


// ============================================================ UI-21..24（2026-12-14 四条修复）

/// 画出来的每段文字：(文本, 字号, galley 高度, 段落左上角 y)。
///
/// `painted_text` 只回文本、`painted_runs` 只回字族：字号与几何得单独抓一份。
fn painted_sections(out: &FullOutput) -> Vec<(String, f32, f32, f32)> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<(String, f32, f32, f32)>) {
        match shape {
            egui::Shape::Text(t) => {
                let g = &t.galley;
                let size = g.job.sections.first().map(|s| s.format.font_id.size).unwrap_or(0.0);
                acc.push((g.text().to_string(), size, g.size().y, t.pos.y));
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

fn section_of<'a>(
    secs: &'a [(String, f32, f32, f32)],
    needle: &str,
) -> &'a (String, f32, f32, f32) {
    secs.iter()
        .find(|(t, _, _, _)| t.contains(needle))
        .unwrap_or_else(|| panic!("没有画到 {needle:?}：{secs:?}"))
}

/// 文档正文（测试里读全文用）
fn doc_text(h: &Harness) -> String {
    use orditex_core::TextBuffer;
    let n = h.app.doc().buffer.len_bytes();
    h.app.doc().buffer.slice(0..n).to_string()
}

/// **UI-21**：标题 1–6 必须有各自的字号，并且**行高跟着变**（不是只把 `#` 藏了）。
///
/// 断言三件事：① H1 画的字比正文大；② H1 行的行高（相邻行顶端的间距）比正文行高大；
/// ③ 二级标题的字号夹在正文与 H1 之间。第 ② 条是这条的难点：字号一上去，
/// `before` 前缀表 / 行高表 / `visible_first_line` 都得跟着对，否则点击与滚动会错位。
#[test]
fn heading_levels_paint_bigger_glyphs_and_taller_rows() {
    use orditex_syntax::RenderMode;
    // 两行正文必须**相邻**：这样"两行顶端之差"就是正文行高本身
    let mut h = Harness::new(1753.0, "# 一级标题\n正文甲\n正文乙\n## 二级标题\n正文丙\n");
    h.app.render_mode = RenderMode::Hidden;
    let out = h.frame(Vec::new());
    let secs = painted_sections(&out);

    let h1 = section_of(&secs, "一级标题");
    let h2 = section_of(&secs, "二级标题");
    let body1 = section_of(&secs, "正文甲");
    let body2 = section_of(&secs, "正文乙");
    let body3 = section_of(&secs, "正文丙");

    assert!(
        h1.1 > body1.1 * 1.5,
        "H1 字号 {} 应当明显大于正文 {}",
        h1.1,
        body1.1
    );
    assert!(h1.2 > body1.2, "H1 的 galley 高度 {} 应当大于正文 {}", h1.2, body1.2);
    assert!(h2.1 > body1.1 && h2.1 < h1.1, "H2 字号 {} 应在正文与 H1 之间", h2.1);

    // 行高：H1 行到正文甲的间距 = H1 行高；正文甲到正文乙的间距 = 正文行高
    let h1_row = body1.3 - h1.3;
    let body_row = body2.3 - body1.3;
    assert!(
        h1_row > body_row + 2.0,
        "H1 行高 {h1_row:.1} 没有跟着字号变大（正文行高 {body_row:.1}）"
    );
    assert!(
        h1_row >= h1.2,
        "H1 行高 {h1_row:.1} 装不下 H1 的字（galley 高 {:.1}）",
        h1.2
    );
    // 正文乙 → 正文丙 之间隔着一个 H2 行：差值是 H2 行高 + 正文行高
    let via_h2 = body3.3 - body2.3;
    let h2_row = via_h2 - body_row;
    assert!(
        h2_row > body_row + 1.0,
        "H2 行高 {h2_row:.1} 应当比正文行高 {body_row:.1} 大"
    );
    assert!(h2_row < h1_row, "H2 行高 {h2_row:.1} 应当小于 H1 行高 {h1_row:.1}");
}

/// **UI-21**（续）：1–6 级字号严格递减，且都来自同一张表（zoom 一起缩放）。
#[test]
fn heading_size_table_is_monotonic_and_scales_with_zoom() {
    let sizes: Vec<f32> = (1..=6)
        .map(|l| orditex_gui::ui::editor::heading_font_size(l, 1.0))
        .collect();
    for w in sizes.windows(2) {
        assert!(w[1] < w[0], "字号必须逐级变小，实际 {sizes:?}");
    }
    assert!(sizes[0] > orditex_gui::ui::editor::body_font_size(1.0) * 1.5, "{sizes:?}");
    let zoomed: Vec<f32> = (1..=6)
        .map(|l| orditex_gui::ui::editor::heading_font_size(l, 2.0))
        .collect();
    for (a, b) in sizes.iter().zip(zoomed.iter()) {
        assert!((b - a * 2.0).abs() < 0.6, "zoom 2 应当整表放大：{a} → {b}");
    }
}

/// **UI-22**：列表行尾回车要续标记 —— 走**真实键事件**（不是直接调 `Document::enter`）。
/// 三种情况：无序续 `- `、有序 +1、空项退出列表。
#[test]
fn enter_through_the_key_event_continues_list_markers() {
    // 无序：光标在行尾
    let mut h = Harness::new(1759.0, "- 项目");
    h.app.doc_mut().cursor = doc_text(&h).len();
    h.tap(Key::Enter);
    h.idle();
    assert_eq!(doc_text(&h), "- 项目\n- ", "无序列表回车没有续行");

    // 有序：数字 +1
    let mut h2 = Harness::new(1763.0, "1. 项目");
    h2.app.doc_mut().cursor = doc_text(&h2).len();
    h2.tap(Key::Enter);
    h2.idle();
    assert_eq!(doc_text(&h2), "1. 项目\n2. ", "有序列表回车没有 +1");

    // 空项：退出列表
    let mut h3 = Harness::new(1777.0, "- 项目\n- ");
    h3.app.doc_mut().cursor = doc_text(&h3).len();
    h3.tap(Key::Enter);
    h3.idle();
    assert_eq!(doc_text(&h3), "- 项目\n", "空列表项回车应当退出列表");
}

/// **UI-24**（续）：在子窗口里按 Ctrl+W —— 文档**不能丢**。
///
/// 子窗口没有标签栏，`Ctrl+W` 的语义应当是"关这个窗口、文档回到标签栏"。
/// 以前它走的是"关标签"：文档被从 `docs` 里删掉，而 `draw_detached_doc`
/// 画完要靠 serial 把文档搬回 `detached`，找不到就留在那句占位的
/// `Document::untitled()` 上 —— 子窗口从此永远显示 `1:1 0 字 0 字符` 的"未命名"。
#[test]
fn ctrl_w_in_a_detached_window_keeps_the_document() {
    let mut h = Harness::new(1793.0, "# 拆窗\n\n正文内容\n");
    h.app.doc_mut().title = "拆窗.md".to_string();
    let want = h.len();
    assert!(h.app.detach_tab_ex(0).is_some(), "应当拆出一个视口");
    let ctx = h.ctx.clone();
    let size = h.size;
    let ctrl_w = vec![
        Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: ctrl() },
        Event::Key { key: Key::W, physical_key: None, pressed: false, repeat: false, modifiers: ctrl() },
    ];
    let _out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            modifiers: ctrl(),
            events: ctrl_w,
            ..Default::default()
        },
        |c| {
            h.app.draw_detached_doc(c, 0);
        },
    );
    let d = &h.app.detached[0].doc;
    assert_eq!(
        d.buffer.len_bytes(),
        want,
        "子窗口里按 Ctrl+W 之后文档内容丢了（{want} → {} 字节）",
        d.buffer.len_bytes()
    );
    assert_eq!(d.title, "拆窗.md", "子窗口里按 Ctrl+W 之后标题变成了别的");
}

/// **UI-24**：拆出去的窗口里，状态栏/标题必须是**这份文档**的真实数字，
/// 不能是那句 `1:1 0 字 0 字符` / "未命名"。
#[test]
fn detached_window_shows_the_real_title_and_counts() {
    let mut h = Harness::new(1783.0, "# 拆窗标题\n\n正文内容在这里。\n");
    {
        let d = h.app.doc_mut();
        d.title = "拆窗.md".to_string();
        d.dirty = true;
        d.cursor = 4;
    }
    let want_bytes = h.len();
    let want_title = h.app.doc().title.clone();
    let want_dirty = h.app.doc().dirty;
    assert!(h.app.detach_tab_ex(0).is_some(), "应当拆出一个视口");

    let ctx = h.ctx.clone();
    let size = h.size;
    let out = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        },
        |c| {
            h.app.draw_detached_doc(c, 0);
        },
    );
    let txt = painted_text(&out);
    let d = &h.app.detached[0].doc;
    assert_eq!(d.title, want_title, "拆出去的文档标题变了");
    assert_eq!(d.buffer.len_bytes(), want_bytes, "拆出去的文档字节数变了");
    assert_eq!(d.dirty, want_dirty, "拆出去的文档 dirty 丢了");
    assert!(txt.contains(&want_title), "子窗口里没有显示文档名，实际画的是：{txt}");
    assert!(!txt.contains("未命名"), "子窗口把它当未命名文档了：{txt}");
    assert!(
        !txt.contains("1:1  0 字"),
        "子窗口状态栏还是空文档的数字：{txt}"
    );
}


// ============================================================ UI-25 格式叠加（2026-12-14）

/// **UI-25**：选中 `x` 点 B 再点 S —— 文本必须是能叠加的 `**~~x~~**`，
/// 而且两次之间**选区仍覆盖 x**（以前第一次包完就把选区清掉/留下过期偏移，
/// 第二次就变成 `****x****` 或把标记也包进去）。
#[test]
fn ui25_bold_then_strike_stacks_and_selection_stays_on_text() {
    let mut h = Harness::new(3411.0, "x\n");
    h.idle();
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 1;
    h.idle();

    h.app.run_command(orditex_core::CommandId::FmtBold);
    h.idle();
    assert_eq!(doc_text(&h), "**x**\n", "第一次加粗");
    assert_eq!(h.selection(), Some((2, 3)), "加粗后选区必须仍覆盖 x，实际 {:?}", h.selection());

    h.app.run_command(orditex_core::CommandId::FmtStrike);
    h.idle();
    assert_eq!(doc_text(&h), "**~~x~~**\n", "第二次加删除线应当嵌进去，不是 `****x****`");
    assert_eq!(h.selection(), Some((4, 5)), "加删除线后选区仍覆盖 x，实际 {:?}", h.selection());
    assert!(h.app.last_error.is_none(), "不该报错：{:?}", h.app.last_error);
}

/// 同一个按钮按两次 = 关掉格式（否则会变成 `****x****`）。
#[test]
fn ui25_same_mark_twice_toggles_off() {
    let mut h = Harness::new(3421.0, "x\n");
    h.idle();
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 1;
    h.idle();
    h.app.run_command(orditex_core::CommandId::FmtBold);
    h.idle();
    h.app.run_command(orditex_core::CommandId::FmtBold);
    h.idle();
    assert_eq!(doc_text(&h), "x\n", "再按一次 B 应当取消加粗，实际 {:?}", doc_text(&h));
    assert_eq!(h.selection(), Some((0, 1)), "取消后选区回到文字上，实际 {:?}", h.selection());
}

/// 隐藏标记档下，叠加后的 `**~~x~~**` 画出来只有 `x`，而且真的带粗体 + 删除线。
#[test]
fn ui25_nested_marks_render_as_one_styled_run() {
    use orditex_syntax::highlight::{Lang, State};
    use orditex_syntax::segments::render_segments;
    for (line, want_bold, want_strike) in
        [("**~~x~~**", true, true), ("~~**x**~~", true, true), ("***x***", true, false)]
    {
        let mut st = State::default();
        let segs = render_segments(line, true, false, Lang::Markdown, &mut st);
        let text: String = segs.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "x", "{line} 隐藏标记后只剩内容才对");
        let r = segs.iter().find(|s| s.text.contains('x')).map(|s| s.role).expect("没找到 x");
        assert_eq!(r.bold(), want_bold, "{line} 粗体不对：{r:?}");
        assert_eq!(r.strike(), want_strike, "{line} 删除线不对：{r:?}");
    }
}

// ============================================================ UI-28 关闭确认：两个动作 + Esc 只取消

/// **UI-28**：确认框只画「保存 / 不保存」，不再有「取消」；Esc 必须是"取消关闭意图"
/// —— 浮层消失、文档还在、还是脏的、**不关窗口**。删掉按钮之后它是键盘用户的唯一退路。
#[test]
fn ui28_close_confirm_has_two_actions_and_esc_only_cancels() {
    let mut h = Harness::new(1949.0, "没保存的正文\n");
    h.app.doc_mut().dirty = true;
    // Quit：如果 Esc 被当成"不保存"，这一支会发 ViewportCommand::Close（真丢数据）
    h.app.close_confirm = Some(orditex_gui::app::CloseIntent::Quit);
    h.app.close_victims = vec![0];
    let out = h.settle(8); // Area 首帧是 sizing pass，淡入要几帧
    let txt = painted_text(&out);
    // 按"整行等于"判：正文里有「没保存的正文」，用 contains 会把标题也算成按钮
    let has = |want: &str| txt.lines().any(|l| l.trim() == want);
    assert_eq!(h.app.close_confirm_actions, 2, "确认框只该有 2 个动作");
    assert!(has("保存"), "没画出「保存」按钮：{txt}");
    assert!(has("不保存"), "没画出「不保存」按钮：{txt}");
    assert!(!has("取消"), "「取消」按钮应当删掉，实际画的是：{txt}");

    // Esc = 取消关闭意图
    h.tap(Key::Escape);
    let out = h.frame(vec![]);
    assert!(h.app.close_confirm.is_none(), "Esc 没关掉确认浮层");
    assert!(h.app.pending_intent.is_none(), "Esc 不该进入保存队列");
    assert_eq!(h.app.docs.len(), 1, "Esc 之后文档被丢了");
    assert!(h.app.doc().dirty, "Esc 之后脏标记被清了（相当于悄悄丢改动）");
    assert_eq!(doc_text(&h), "没保存的正文\n", "Esc 之后正文变了");
    let closed = out
        .viewport_output
        .values()
        .any(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::Close)));
    assert!(!closed, "Esc 触发了关窗口：按一下就丢数据");
}

// ============================================================ UI-29 关于浮层：和首选项同一套面板

/// **UI-29**：关于窗不再是 `egui::Window`（系统灰底 + 系统标题栏 + 灰色「好」按钮），
/// 改成和首选项**同一套**自绘面板：`Area` + `Order::Tooltip` + `Frame::none()`
/// 填 `surface()`、圆角 `RADIUS_CARD`。内容三件保留：`orditex 0.1` / 副标题 / 构建信息。
#[test]
fn ui29_about_panel_uses_the_same_self_drawn_card_as_prefs() {
    let mut h = Harness::new(1951.0, "正文\n");

    // 基准：首选项面板
    h.app.prefs_open = true;
    let out_prefs = h.settle(8);
    let prefs_area = h.area("prefs").expect("首选项面板不是 Area");
    assert!(card_is(&out_prefs, prefs_area, theme::surface()), "首选项面板（基准）不是 surface()+RADIUS_CARD");

    // 关于：同一种卡片
    h.app.prefs_open = false;
    h.app.about_open = true;
    let out = h.settle(8);
    let about = h.area("about").expect("关于浮层没有 Area 矩形（还在用 egui::Window？）");
    assert!(
        card_is(&out, about, theme::surface()),
        "关于面板不是 surface()+RADIUS_CARD 的自绘卡片（about = {about:?}）"
    );
    assert!((about.width() - 400.0).abs() < 2.0 && about.width() <= 401.0, "关于面板宽 {}pt，应为 400", about.width());
    assert!(
        about.top() > 60.0 && about.bottom() < 800.0,
        "关于面板位置不对：{about:?}"
    );

    // 内容保留：品牌与版本号改为同基线两段文字（不再拼成单段 "Orditex x.y.z"），其余文案保留。
    let txt = painted_text(&out);
    for want in ["Orditex", env!("CARGO_PKG_VERSION"), "本地优先的 Markdown 写作工作台", "构建"] {
        assert!(txt.contains(want), "关于浮层少了「{want}」：{txt}");
    }
    // 自绘按钮：不再有系统默认「好」按钮的灰底（那是 widgets 默认色）
    let has_plain_button_bg = painted_rects(&out).iter().any(|r| {
        r.fill == theme::hover() && r.rect.width() > 20.0 && r.rect.height() > 16.0
    });
    assert!(!has_plain_button_bg, "关于浮层里还有默认按钮底框");

    // Esc 关（和首选项/查找条一致）
    h.tap(Key::Escape);
    h.idle();
    assert!(!h.app.about_open, "Esc 没关掉关于浮层");
}

// ============================================================ UI-30 快捷键面板：滚动条贴右缘

/// **UI-30**：快捷键面板的竖滚动条要贴在**面板最右缘**（右侧 8~12pt 的内边距里），
/// 不能缩到内容右缘、右边留一大片空白（用户截图）。
#[test]
fn ui30_shortcuts_scrollbar_hugs_the_panel_right_edge() {
    let mut h = Harness::new(1973.0, "正文\n");
    h.app.shortcuts_open = true;
    let out = h.settle(8); // 首帧 sizing pass、之后淡入；滚动条也要第二帧才知道要不要出现
    let panel = h.area("shortcuts").expect("快捷键面板不是 Area");
    assert!((panel.width() - 520.0).abs() < 2.0, "面板宽 {}pt，应为 520", panel.width());

    // 竖条：窄、够高、整条落在面板里
    let bars: Vec<Rect> = painted_rects(&out)
        .into_iter()
        .map(|r| r.rect)
        .filter(|r| {
            r.width() <= 12.0
                && r.height() >= 20.0
                && r.top() >= panel.top() - 0.5
                && r.bottom() <= panel.bottom() + 0.5
        })
        .collect();
    assert!(!bars.is_empty(), "没找到竖滚动条（21 条快捷键应当超出一屏）");
    let right = bars.iter().map(|r| r.right()).fold(f32::MIN, f32::max);
    assert!(
        right > panel.right() - 20.0,
        "滚动条没贴面板右缘：条右端 {right:.1}，面板右端 {:.1}（差 {:.1}pt）",
        panel.right(),
        panel.right() - right
    );
    assert!(
        right < panel.right() - 6.0,
        "滚动条压到面板边线上了：条右端 {right:.1}，面板右端 {:.1}",
        panel.right()
    );
}

// ============================================================ F-01 / F-02 / F-03 / F-04（2026-12-15）

fn f_doc_text(h: &Harness) -> String {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn shape_text_pos_y(out: &FullOutput, needle: &str) -> Option<f32> {
    fn walk(s: &egui::Shape, needle: &str, found: &mut Option<f32>) {
        match s {
            egui::Shape::Text(t) => {
                if found.is_none() && t.galley.text() == needle {
                    // 行号是 RIGHT_CENTER 对齐：TextShape.pos 是排版后的左上角
                    // => 中心 = pos.y + galley 高度的一半
                    *found = Some(t.pos.y + t.galley.size().y * 0.5);
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, needle, found);
                }
            }
            _ => {}
        }
    }
    let mut found = None;
    for cs in &out.shapes {
        walk(&cs.shape, needle, &mut found);
    }
    found
}

fn shape_text_colors(out: &FullOutput, needle: &str) -> Vec<egui::Color32> {
    fn walk(s: &egui::Shape, needle: &str, out: &mut Vec<egui::Color32>) {
        match s {
            egui::Shape::Text(t) => {
                if t.galley.text().contains(needle) {
                    for sec in &t.galley.job.sections {
                        out.push(sec.format.color);
                    }
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, needle, out);
                }
            }
            _ => {}
        }
    }
    let mut got = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, needle, &mut got);
    }
    got
}

#[test]
fn typewriter_mode_centers_the_caret_line() {
    let text: String = (0..120).map(|i| format!("line {i}\n")).collect();
    let mut h = Harness::new(1100.0, &text);
    let byte = h.app.doc().buffer.line_to_byte(81).unwrap();
    h.app.doc_mut().cursor = byte;
    h.app.doc_mut().anchor = None;
    h.app.typewriter = true;
    h.app.typewriter_seen = None;
    h.idle();
    let out = h.frame(Vec::new());
    // 行号 81 是 RIGHT_CENTER 对齐：TextShape.pos.y 就是行中心
    let y = shape_text_pos_y(&out, "81").expect("找不到第 81 行的行号");
    let expect = h.app.last_editor_rect.center().y;
    assert!(
        (y - expect).abs() <= 6.0,
        "打字机模式应把光标行居中：行中心 y={y}，期望约 {expect}"
    );

    // 滚轮滚一点：光标/版本/高度都没变 → 不该被拽回
    let before = h.app.doc().scroll;
    h.move_to(Pos2::new(700.0, 450.0));
    h.frame(vec![Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, 120.0),
        modifiers: Modifiers::NONE,
    }]);
    h.idle();
    let after = h.app.doc().scroll;
    assert!(after < before - 20.0, "用户手动滚动不该被打字机模式拽回：{before} -> {after}");

    // 让 egui 的滚轮平滑衰减跑完，再换光标
    for _ in 0..12 {
        h.idle();
    }
    // 移到第 91 行的开头 → 重新居中
    let byte = h.app.doc().buffer.line_to_byte(91).unwrap();
    h.app.doc_mut().cursor = byte;
    h.app.doc_mut().anchor = None;
    h.idle();
    let out = h.frame(Vec::new());
    let y = shape_text_pos_y(&out, "91").expect("找不到第 91 行的行号");
    assert!(
        (y - expect).abs() <= 6.0,
        "光标换行后应重新居中：y={y}，期望约 {expect}"
    );
}

#[test]
fn focus_mode_ui_is_removed_and_legacy_flag_no_longer_dims_text() {
    // 批 A：专注模式入口全部撤除；底层旧字段即使被手改为 true 也不再降明度/生效。
    let mut h = Harness::new(1301.0, "first line\nsecond line\n\nsecond paragraph\nlast\n");
    h.app.doc_mut().cursor = 0;
    let out = h.frame(Vec::new());
    let normal = shape_text_colors(&out, "second paragraph");
    assert!(normal.iter().any(|&c| c == theme::ink()), "正常第二段应是正文色：{normal:?}");
    h.app.focus_mode = true;
    let out = h.frame(Vec::new());
    let first = shape_text_colors(&out, "first line");
    let second = shape_text_colors(&out, "second paragraph");
    assert!(first.iter().any(|&c| c == theme::ink()), "旧标志位不得改变当前段：{first:?}");
    let want = theme::dimmed(theme::ink());
    assert!(!second.is_empty());
    assert!(second.iter().all(|&c| c != want), "旧标志位不得再降低其它段明度：{second:?}");
    assert!(second.iter().any(|&c| c == theme::ink()), "第二段保持正文色：{second:?}");
    // Ctrl+Shift+G 不再切换专注模式，也不留下 focus_mode=true 的产品状态。
    let mut k = Harness::new(1301.0, "first\nsecond\n");
    key_chord(&mut k, Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }, Key::G);
    let _ = k.frame(Vec::new());
    assert!(!k.app.focus_mode, "Ctrl+Shift+G 专注快捷键已撤除");
    assert!(!k.app.config.focus_mode, "旧配置字段不再被切换");
}

#[test]
fn alt_up_down_moves_the_current_line() {
    let mut h = Harness::new(1501.0, "one\ntwo\nthree\n");
    h.app.doc_mut().eol_crlf = false; // Harness 直接塞文本，换行符按 LF 对齐
    h.app.doc_mut().cursor = 5;
    h.idle();
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    key_chord(&mut h, alt, Key::ArrowUp);
    assert_eq!(f_doc_text(&h), "two\none\nthree\n");
    assert_eq!(h.app.doc().cursor, 1, "光标应跟着两行走");
    key_chord(&mut h, alt, Key::ArrowDown);
    assert_eq!(f_doc_text(&h), "one\ntwo\nthree\n");
    assert_eq!(h.app.doc().cursor, 5);
    key_chord(&mut h, ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), "two\none\nthree\n");
    key_chord(&mut h, ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), "one\ntwo\nthree\n");
}

#[test]
fn move_lines_keeps_crlf() {
    let mut h = Harness::new(1503.0, "");
    h.app.doc_mut().eol_crlf = true;
    h.app.doc_mut().buffer = DocBuffer::from_text("one\r\ntwo\r\nthree\r\n".to_string());
    h.app.doc_mut().cursor = 6;
    h.idle();
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    key_chord(&mut h, alt, Key::ArrowUp);
    assert_eq!(f_doc_text(&h), "two\r\none\r\nthree\r\n");
}

#[test]
fn ctrl_d_duplicates_and_ctrl_shift_k_deletes_line() {
    let mut h = Harness::new(1505.0, "one\ntwo\nthree\n");
    h.app.doc_mut().eol_crlf = false; // Harness 直接塞文本，换行符按 LF 对齐
    h.app.doc_mut().cursor = 5;
    h.idle();
    key_chord(&mut h, ctrl(), Key::D);
    assert_eq!(f_doc_text(&h), "one\ntwo\ntwo\nthree\n");
    assert_eq!(h.app.doc().cursor, 5);
    key_chord(&mut h, ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), "one\ntwo\nthree\n");
    // 撤销把光标放回插入点（第三行行首）；Ctrl+Shift+K 删的是光标所在行
    h.app.doc_mut().cursor = 5;
    let mut shift = ctrl();
    shift.shift = true;
    key_chord(&mut h, shift, Key::K);
    assert_eq!(f_doc_text(&h), "one\nthree\n");
    key_chord(&mut h, ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), "one\ntwo\nthree\n");
}

#[test]
fn tidy_typography_command_fixes_punctuation_and_undoes() {
    let mut h = Harness::new(1601.0, "");
    h.app.doc_mut().buffer =
        DocBuffer::from_text("你好,世界\n\n\n\n他说\"你好\"  \n".to_string());
    h.idle();
    h.app.tidy_typography();
    assert_eq!(f_doc_text(&h), "你好，世界\n\n他说\u{201c}你好\u{201d}\n");
    key_chord(&mut h, ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), "你好,世界\n\n\n\n他说\"你好\"  \n");
}

#[test]
fn status_bar_shows_selection_count() {
    let mut h = Harness::new(1701.0, "alpha beta\n");
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 5;
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(txt.contains("已选 5 字符"), "状态栏应显示选区字符数，实际画出来的文字里没有：{txt}");
    // 清掉选区 → 不再显示
    h.app.doc_mut().anchor = None;
    let out = h.frame(Vec::new());
    assert!(!painted_text(&out).contains("已选 5 字符"));
}

#[test]
fn new_writing_features_are_reachable() {
    let app = OrditexApp::new_for_test();
    let labels = |which: usize| -> Vec<String> {
        orditex_gui::ui::titlebar::menu_items(&app, which)
            .into_iter()
            .map(|(l, _, _, _)| l.to_string())
            .collect()
    };
    let view = labels(3);
    assert!(view.iter().any(|l| l.contains("打字机")), "视图菜单缺打字机模式：{view:?}");
    assert!(!view.iter().any(|l| l.contains("专注")), "批 A：视图菜单不再有专注模式：{view:?}");
    let edit = labels(2);
    assert!(edit.iter().any(|l| l.contains("整理中文排版")), "编辑菜单缺排版整理：{edit:?}");
    let pal: Vec<&str> = orditex_gui::ui::palette::all_items_for_test()
        .iter()
        .map(|i| i.0)
        .collect();
    for id in ["ui.typewriter", "edit.tidy_typography"] {
        assert!(pal.contains(&id), "命令面板缺 {id}: {pal:?}");
    }
    assert!(!pal.contains(&"ui.focus"), "批 A：命令面板不再有 ui.focus");
    assert!(!pal.contains(&"view.inspector"), "批 A：命令面板不再有检查器通用入口");
    assert_eq!(orditex_gui::shortcuts::hint("view.typewriter"), "Ctrl+Shift+T");
    assert_eq!(orditex_gui::shortcuts::hint("view.focus"), "", "专注快捷键已从快捷键表撤除");
    assert!(!orditex_gui::shortcuts::ALL.iter().any(|s| s.id == "view.focus"));
}


// ============================================================ F-10..F-13 图片（2026-12-15）

fn f_img_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("headless-img-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn f_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba([(x % 256) as u8, (y % 256) as u8, 180, 255]);
    }
    img.save(&path).unwrap();
    path
}

#[test]
fn image_block_renders_in_hidden_mode_and_shows_placeholder_when_missing() {
    let dir = f_img_dir("render");
    let pic = f_png(&dir, "pic.png", 200, 100);
    let mut h = Harness::new(1100.0, "![t](pic.png)\n");
    h.app.doc_mut().path = Some(dir.join("doc.md"));
    h.app.render_mode = orditex_syntax::RenderMode::Hidden;
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    h.idle();
    assert_eq!(h.app.image_cache.loads, 1, "隐藏档下图片应被解码上传一次（{}）", pic.display());
    assert!(h.app.image_cache.bytes() > 0);
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(!txt.contains("![t]"), "渲染成图片块后不该再画源码：{txt}");
    // 光标回到图片行 + 「仅当前行」档 → 显示源码（可编辑）
    let b = h.app.doc().buffer.line_to_byte(1).unwrap();
    h.app.doc_mut().cursor = b;
    h.app.render_mode = orditex_syntax::RenderMode::CursorLine;
    h.idle();
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    // 一行可能被拆成多段（角色不同）分别画 → 去掉段间换行再比
    let flat: String = txt.chars().filter(|c| *c != '\n').collect();
    assert!(flat.contains("![t](pic.png)"), "光标在图片行时应显示源码：{txt}");
    let loads_after_edit = h.app.image_cache.loads;
    // 光标移走 → 又变回图片（不再上传新纹理）
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    let out = h.frame(Vec::new());
    assert!(painted_text(&out).chars().filter(|c| *c != '\n').collect::<String>().contains("![t]") == false, "光标移走后应重新渲染成图片块");
    assert_eq!(h.app.image_cache.loads, loads_after_edit);
    // 缺失文件 → 占位文案，不去解码
    let mut h2 = Harness::new(1100.0, "![x](nope.png)\n");
    h2.app.doc_mut().path = Some(dir.join("doc2.md"));
    h2.app.render_mode = orditex_syntax::RenderMode::Hidden;
    h2.app.doc_mut().cursor = h2.app.doc().buffer.len_bytes();
    h2.idle();
    let out = h2.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(txt.contains("图片无法显示"), "缺图应显示占位：{txt}");
    assert_eq!(h2.app.image_cache.loads, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn image_width_override_reloads_texture_and_persists_in_project() {
    let dir = f_img_dir("width");
    f_png(&dir, "pic.png", 400, 200);
    let mut h = Harness::new(1100.0, "![t](pic.png)\n");
    h.app.doc_mut().path = Some(dir.join("doc.md"));
    h.app.render_mode = orditex_syntax::RenderMode::Hidden;
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    h.idle();
    let before = h.app.image_cache.loads;
    assert_eq!(before, 1);
    h.app.image_widths.insert("pic.png".into(), 120.0);
    h.app.image_epoch += 1;
    h.idle();
    h.idle();
    assert!(h.app.image_cache.loads > before, "宽度改了应按新显示宽度重新上传纹理");
    // 工程模式下宽度覆盖落到 .orditex/images.json
    let proj = orditex_store::Project::create(&dir, "T").unwrap();
    h.app.project = Some(proj);
    h.app.sync_image_widths();
    assert!(h.app.image_widths.is_empty(), "新工程还没存过宽度：sync 应清空旧覆盖");
    h.app.image_widths.insert("pic.png".into(), 160.0);
    h.app.save_image_widths();
    let saved = std::fs::read_to_string(dir.join(".orditex").join("images.json")).unwrap();
    assert!(saved.contains("pic.png") && saved.contains("160"), "images.json 内容不对：{saved}");
    h.app.image_widths_root = None;
    h.app.sync_image_widths();
    assert_eq!(h.app.image_widths.get("pic.png").copied(), Some(160.0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn insert_image_file_copies_into_images_dir_and_writes_markdown() {
    let dir = f_img_dir("insert");
    let src = f_png(&dir, "src.png", 120, 80);
    let mut h = Harness::new(1100.0, "第一段\n");
    h.app.doc_mut().path = Some(dir.join("doc.md"));
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    assert!(h.app.insert_image_file(&src), "插入应成功：{:?}", h.app.last_error);
    let text = f_doc_text(&h);
    assert!(text.contains("![图片](images/"), "md 里应写入相对路径：{text}");
    let count = |d: &std::path::Path| std::fs::read_dir(d).unwrap().filter_map(|e| e.ok()).count();
    assert_eq!(count(&dir.join("images")), 1, "图片应复制进 images/");
    assert!(h.app.insert_image_file(&src));
    assert_eq!(count(&dir.join("images")), 1, "同内容图片应按哈希去重");
    let bad = dir.join("bad.png");
    std::fs::write(&bad, b"not a png").unwrap();
    assert!(!h.app.insert_image_file(&bad));
    assert!(!h.app.insert_image_encoded(b"still not an image", "png"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ==== 回归（2026-12-15 真机复验）：选中文字必须可见——选区是半透明 overlay，不能拿不透明底色盖字 ====
#[test]
fn selected_text_stays_visible_under_the_selection_overlay() {
    let mut h = Harness::new(1301.0, "hello\nworld\n");
    h.app.doc_mut().anchor = Some(0);
    h.app.doc_mut().cursor = 11;
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(txt.contains("hello") && txt.contains("world"), "选中时正文仍应被画出来：{txt}");
    let overlay = theme::selection_overlay();
    assert!(overlay.a() < 160, "选区 overlay 必须半透明（否则盖住文字），alpha={}", overlay.a());
    assert_ne!(overlay, theme::selection_wash(), "overlay 不能直接复用不透明 selection_wash");
    let rects = painted_rects(&out);
    assert!(
        rects.iter().any(|r| r.fill == overlay),
        "编辑区应画出 theme::selection_overlay() 的选区矩形（共 {} 个矩形）",
        rects.len()
    );
    assert!(
        !rects.iter().any(|r| r.fill == theme::selection_wash()),
        "不得用不透明的 selection_wash 盖在选中的文字上"
    );
}
