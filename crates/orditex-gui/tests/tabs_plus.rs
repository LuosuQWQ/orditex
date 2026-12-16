//! UI-43：`+`（新建标签）必须跟在**最右侧那条标签**的右边，拖动重排动画里也一起走。
//!
//! 分两段：
//! 1. **纯几何**（`plus_rect`）：静止/拖动插值中间帧/空标签/窄条夹取，直接喂矩形断言；
//! 2. **无头 GUI**：真跑 `app.ui()`，从 egui 的控件表里读 `+` 和标签的**真实交互矩形**，
//!    断言「位置 = 最右标签右缘 + 缝」「绘制用的 `+` 字形就在命中区中心」「拖动中它在往右走」。
//!    命中区和绘制区是同一个 `plus`，所以这两条一起过 = 不存在"看着在那儿、点不到"。

use egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::ui::tabs::{
    drag_targets, plus_rect, rest_targets, slot_x, step_toward, PLUS_GAP, PLUS_SIZE, ANIM_TAU,
};

// 纯几何基准：第一个槽位从 100 起，标签宽 120、缝 2 → 槽位 100/222/344
const FL: f32 = 100.0;
const TW: f32 = 120.0;
const GP: f32 = 2.0;
const TAB_H: f32 = 34.0;
const DT: f32 = 1.0 / 60.0;

fn tabs_at(xs: &[f32]) -> Vec<Rect> {
    xs.iter()
        .map(|&x| Rect::from_min_size(Pos2::new(x, 0.0), Vec2::new(TW, TAB_H)))
        .collect()
}

fn strip(left: f32, width: f32) -> Rect {
    Rect::from_min_size(Pos2::new(left, 0.0), Vec2::new(width, TAB_H))
}

// ================================================================== 纯几何

/// 静止：3 个标签 → `+` 左缘 = 第 3 个标签右缘 + 缝。
#[test]
fn plus_sits_right_of_the_last_tab() {
    let rest = rest_targets(FL, TW, GP, 3);
    let r = tabs_at(&rest);
    let plus = plus_rect(&r, strip(FL, 900.0), PLUS_GAP);
    assert!(
        (plus.left() - (r[2].right() + PLUS_GAP)).abs() < 1e-3,
        "静止时应贴第 3 个标签右缘：plus.left={} 期望={}",
        plus.left(),
        r[2].right() + PLUS_GAP
    );
    // 尺寸 / 竖直居中
    assert!((plus.width() - PLUS_SIZE).abs() < 1e-3 && (plus.height() - PLUS_SIZE).abs() < 1e-3);
    assert!((plus.center().y - strip(FL, 900.0).center().y).abs() < 1e-3);
}

/// 拖动重排：中间帧的位置是插值出来的 → `+` 跟着**这一帧最右那个标签**，不是静态槽位。
#[test]
fn plus_follows_the_rightmost_tab_mid_animation() {
    let rest = rest_targets(FL, TW, GP, 3);
    let rest_plus = plus_rect(&tabs_at(&rest), strip(FL, 900.0), PLUS_GAP);

    // 把第 1 个标签拖到第 3 位之后（缝 3 = 末尾），跟手位落在第 2 槽右边一点
    let drag_left = slot_x(FL, TW, GP, 2) + 30.0;
    let targets = drag_targets(FL, TW, GP, 3, 0, 3, drag_left);
    let (mid, moving) = step_toward(&rest, &targets, DT, ANIM_TAU);
    assert!(moving, "这一帧应该是动着的（否则没验到插值）");
    let (mut mid, again) = step_toward(&mid, &targets, DT, ANIM_TAU);
    assert!(again);
    mid[0] = drag_left; // 被拖那条直接跟手，不信插值

    let r = tabs_at(&mid);
    let plus = plus_rect(&r, strip(FL, 900.0), PLUS_GAP);
    let rightmost = r.iter().fold(f32::NEG_INFINITY, |a, t| a.max(t.right()));
    assert!(
        (plus.left() - (rightmost + PLUS_GAP)).abs() < 1e-3,
        "中途帧也要贴最右标签：plus.left={} 最右 right={}",
        plus.left(),
        rightmost
    );
    // 被拖的那条这时就是最右的 → `+` 已经往右挪了
    assert!(plus.left() > rest_plus.left() + 1.0, "拖动中 `+` 得跟着动");
    // 拿"标签数 × 固定宽度"静态推算会得到另一个位置 —— 正是 UI-43 的老毛病
    let static_left = FL + 3.0 * (TW + GP) + PLUS_GAP;
    assert!(
        (plus.left() - static_left).abs() > 1.0,
        "不能退回静态槽位推算（static={static_left}）"
    );
}

/// 没有标签：`+` 贴条左缘（旧行为）。
#[test]
fn plus_at_left_edge_when_no_tabs() {
    let s = strip(FL, 900.0);
    let plus = plus_rect(&[], s, PLUS_GAP);
    assert!((plus.left() - (s.left() + 6.0)).abs() < 1e-3, "空标签条 `+` 贴左缘");
    assert_eq!(plus.width(), PLUS_SIZE);
}

/// 标签条太窄 / 标签被压缩溢出：`+` 夹在条内，不越到主窗口外。
#[test]
fn plus_is_clamped_inside_a_narrow_strip() {
    // 条宽都 >= 按钮宽（真机上标签条占满中央区，只有这么窄才不会真的出现，
    // 真窄到 20px 时 24px 的按钮塞不进去，退化处理是"贴左缘"）
    for (tab_right, width) in [(400.0_f32, 60.0_f32), (400.0, 24.0), (100.0, 40.0)] {
        let s = strip(0.0, width);
        let tabs = vec![Rect::from_min_size(
            Pos2::new(-200.0, 0.0),
            Vec2::new(tab_right + 200.0, TAB_H),
        )];
        let plus = plus_rect(&tabs, s, PLUS_GAP);
        assert!(plus.left() >= s.left() - 1e-3, "左边越界：{plus:?} strip={s:?}");
        assert!(
            plus.right() <= s.right() + 1e-3,
            "右边越界（会被 painter_at 裁掉，点不到）：plus={plus:?} strip={s:?}"
        );
    }
    // 条被压到比按钮还窄：只要求贴左缘，不要求塞得下
    let s = strip(0.0, 20.0);
    let tabs = vec![Rect::from_min_size(Pos2::new(-60.0, 0.0), Vec2::new(200.0, TAB_H))];
    assert!((plus_rect(&tabs, s, PLUS_GAP).left() - s.left()).abs() < 1e-3);
}

// ================================================================== 无头 GUI

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    /// 3 个标签的窗口。宽度逐用例不同：`ui/editor.rs` 的换行缓存是进程级 static。
    fn with_three_tabs(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text("第一份\n".to_string());
        let mut s = Self { ctx, app, t: 0.0, size: Vec2::new(w, h) };
        s.idle();
        for k in 1..3 {
            s.app.new_doc();
            s.app.doc_mut().buffer = DocBuffer::from_text(format!("第 {} 份\n", k + 1));
        }
        s.idle();
        s.idle();
        s
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            focused: true,
            events,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT as f64;
        out
    }

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn rect(&self, id: egui::Id) -> Option<Rect> {
        self.ctx.read_response(id).map(|r| r.rect)
    }

    /// 这一帧标签的**真实交互矩形**（静止时 = 槽位）
    fn tab_rects(&self) -> Vec<Rect> {
        (0..self.app.docs.len())
            .filter_map(|i| self.rect(egui::Id::new(("tab", i))))
            .collect()
    }

    fn plus(&self) -> Rect {
        self.rect(egui::Id::new("tab_new")).expect("`+` 这一帧没有交互矩形")
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }
}

/// 把所有画出来的 `+` 字形矩形找出来（只认落在标签条里的那些）
fn plus_glyphs(out: &FullOutput, strip: Rect) -> Vec<Rect> {
    fn walk(shape: &egui::Shape, strip: Rect, acc: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, strip, acc)),
            egui::Shape::Text(t) if t.galley.text() == "+" => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.center().y >= strip.top() && r.center().y <= strip.bottom() {
                    acc.push(r);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    // egui 0.29：`FullOutput.shapes` 是 `ClippedShape`（形状 + 自己的裁剪矩形）
    out.shapes.iter().for_each(|c| walk(&c.shape, strip, &mut acc));
    acc
}

/// 3 个标签静止时：`+` 的交互矩形 = 第 3 个标签右缘 + 缝，且 `+` 字形就画在它中心。
#[test]
fn gui_plus_rect_matches_last_tab_and_its_glyph() {
    let mut h = H::with_three_tabs(1200.0, 800.0);
    let out = h.idle();
    let tabs = h.tab_rects();
    assert_eq!(tabs.len(), 3, "应该有 3 个标签的交互矩形");
    let plus = h.plus();
    let want = tabs[2].right() + PLUS_GAP;
    assert!(
        (plus.left() - want).abs() < 0.51,
        "`+` 左缘 {} 应该 = 第 3 个标签右缘 {}+{PLUS_GAP}",
        plus.left(),
        tabs[2].right()
    );
    assert!((plus.width() - PLUS_SIZE).abs() < 0.51, "命中区宽 {}", plus.width());

    // 绘制位置：字形矩形要落在命中区里（中心对齐）
    let strip = Rect::from_min_max(
        Pos2::new(tabs[0].left(), tabs[0].top()),
        Pos2::new(tabs[2].right() + 200.0, tabs[0].bottom()),
    );
    let glyphs = plus_glyphs(&out, strip);
    assert!(!glyphs.is_empty(), "这一帧没画 `+` 字形");
    let g = glyphs[0];
    assert!(
        (g.center() - plus.center()).length() < 1.0,
        "字形中心 {:?} 和命中区中心 {:?} 对不上",
        g.center(),
        plus.center()
    );
    assert!(plus.contains_rect(g), "字形 {g:?} 应该在命中区 {plus:?} 里");
}

/// 拖动第 1 个标签往右：`+` 必须跟着**这一帧最右那条**走 ——
/// 邻位标签被挤走时它跟着收，被拖那条成了最右的之后它就贴上去；松手落位后再贴最右那条。
///
/// 这条是 UI-43 的正面证据：老代码用"标签数 × 固定宽度"静态推算，拖动全程都停在
/// 810（= 第 3 个标签右缘 804 + 6），下面第一条断言就会红。
#[test]
fn gui_plus_follows_the_tab_while_dragging() {
    let mut h = H::with_three_tabs(1201.0, 800.0);
    h.idle();
    let tabs = h.tab_rects();
    let rest_plus = h.plus();
    assert!(
        (rest_plus.left() - (tabs[2].right() + PLUS_GAP)).abs() < 0.51,
        "起始位置就该贴最右标签"
    );
    let grab = tabs[0].center().x - tabs[0].left();

    // 按住第 1 个标签往右拖（只改 x，留在标签条里 → 不会拆窗口）。
    // 步长取小一点：egui 的交互比指针晚一帧，步长大了一帧误差就是几十像素，没法断言精确值。
    let p0 = tabs[0].center();
    h.frame(vec![h.button(p0, true)]);
    let mut xs: Vec<f32> = Vec::new();
    let mut last_p = p0;
    for k in 1..=50 {
        last_p = Pos2::new(p0.x + 14.0 * k as f32, p0.y);
        h.frame(vec![Event::PointerMoved(last_p)]);
        xs.push(h.plus().left());
    }

    // 1) 拖动动画里它在动（不是钉在原地）：老代码这里全程恒等于 810
    let lowest = xs.iter().cloned().fold(f32::INFINITY, f32::min);
    let highest = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        lowest < rest_plus.left() - 5.0,
        "拖动动画里 `+` 没跟上去（静止 {}，全程最低 {lowest}）",
        rest_plus.left()
    );
    assert!(
        highest > rest_plus.left() + 200.0,
        "被拖那条成了最右的之后 `+` 要跟到右边（全程最高 {highest}）"
    );
    // 2) 全程留在标签条里（越界会被 painter_at 裁掉 = 点不到）
    let strip = Rect::from_min_max(
        Pos2::new(tabs[0].left(), tabs[0].top()),
        Pos2::new(1201.0, tabs[0].bottom()),
    );
    for &x in &xs {
        assert!(
            x >= strip.left() - 1e-3 && x + PLUS_SIZE <= strip.right() + 1e-3,
            "`+` 出条了：{x}"
        );
    }
    // 3) 被拖那条成了最右的之后，`+` 就贴在它的右缘上。
    //    egui 的交互比指针晚一帧、`read_response` 又只读到上一帧登记的那份，
    //    所以补几帧空闲让它收敛，误差容一格步长。
    let want = last_p.x - grab + tabs[0].width() + PLUS_GAP;
    let mut got = h.plus().left();
    for _ in 0..6 {
        h.idle();
        let cur = h.plus().left();
        if (cur - got).abs() < 0.01 {
            got = cur;
            break;
        }
        got = cur;
    }
    assert!(
        (got - want).abs() < 16.0,
        "拖到最右时 `+` 应贴跟手标签右缘 + 缝：got={got} want={want}（容一格步长）"
    );
    assert!(got > rest_plus.left() + 100.0, "拖到右边时 `+` 要跟着往右：{got}");

    // 4) 松手 + 收敛：又贴回最右标签（落位动画要走完，约十几帧）
    h.frame(vec![h.button(last_p, false)]);
    // 落位动画要走完：tau=0.085 的指数逼近 + 0.35px 死区，约 30 帧内停住
    for _ in 0..60 {
        h.idle();
    }
    let a = h.plus().left();
    for _ in 0..10 {
        h.idle();
    }
    let b = h.plus().left();
    assert!((a - b).abs() < 0.01, "落位动画没停：{a} → {b}");
    let tabs2 = h.tab_rects();
    let plus = h.plus();
    let rightmost = tabs2.iter().fold(f32::NEG_INFINITY, |a, t| a.max(t.right()));
    assert!(
        (plus.left() - (rightmost + PLUS_GAP)).abs() < 0.51,
        "落位后 `+` 应该贴新的最右标签：plus.left={} 最右 right={rightmost}",
        plus.left()
    );
}
