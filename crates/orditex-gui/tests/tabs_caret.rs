//! UI-44：拖动重排时**不许再画落点竖线**。
//!
//! 用户口径（2026-12-14，看着真机截图点的名）：「那个拖动超过范围时出现的那个竖条不要让它出现」，
//! 指的是拖标签时按 `drag.hole` 在槽位边界画的那根 2.5pt 莫兰迪竖线：拖到最右（超出其它标签的
//! 范围）时它正好落在最后一段空白里，看着就是一根孤零零的杂线。
//!
//! 这个用例从**画出来的形状**里找：拖动中、且拖到了最右（`+` 已经跟到最右 = 真的"超过范围"），
//! 标签条范围内不许有任何"细长竖直矩形"。老代码那条 2.5 × 28 的竖线正好落进这个筛选，
//! 所以这条用例当时就是红的。拖回提示（UI-41 的 accent 粗竖条）是另一条路（拖子窗口回来），
//! 不在这个状态里出现，不受影响。

use egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Shape, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::ui::tabs::PLUS_SIZE;

const DT: f64 = 1.0 / 60.0;
/// 细长竖直矩形的判定：宽 <= 这个、高 >= 这个（老竖线是 2.5 × 28）
const THIN_W: f32 = 4.0;
const TALL_H: f32 = 20.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn with_three_tabs() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text("第一份\n".to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(1200.0, 800.0) };
        h.idle();
        for k in 1..3 {
            h.app.new_doc();
            h.app.doc_mut().buffer = DocBuffer::from_text(format!("第 {} 份\n", k + 1));
        }
        h.idle();
        h.idle();
        h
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
        self.t += DT;
        out
    }

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn rect(&self, id: egui::Id) -> Option<Rect> {
        self.ctx.read_response(id).map(|r| r.rect)
    }

    fn tab_rects(&self) -> Vec<Rect> {
        (0..self.app.docs.len())
            .filter_map(|i| self.rect(egui::Id::new(("tab", i))))
            .collect()
    }

    fn plus(&self) -> Rect {
        self.rect(egui::Id::new("tab_new")).expect("`+` 这一帧没有交互矩形")
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
}

/// 标签条范围里所有"细长竖直矩形"（宽 <= THIN_W 且高 >= TALL_H），带尺寸便于打印
fn thin_vertical_rects(out: &FullOutput, strip: Rect) -> (Vec<Rect>, usize) {
    fn walk(shape: &Shape, strip: Rect, acc: &mut Vec<Rect>, n: &mut usize) {
        match shape {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, strip, acc, n)),
            Shape::Rect(r) => {
                let q = r.rect;
                // 只算完全落在标签条竖直范围里的（编辑区滚动条、状态栏那些不算）
                if q.top() >= strip.top() - 1.0 && q.bottom() <= strip.bottom() + 1.0 {
                    *n += 1;
                    if q.width() <= THIN_W && q.height() >= TALL_H {
                        acc.push(q);
                    }
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    let mut n = 0;
    // egui 0.29：`FullOutput.shapes` 是 `ClippedShape`（形状 + 自己的裁剪矩形）
    out.shapes.iter().for_each(|c| walk(&c.shape, strip, &mut acc, &mut n));
    (acc, n)
}

#[test]
fn no_drop_caret_is_painted_while_dragging_a_tab() {
    let mut h = H::with_three_tabs();
    h.idle();
    let tabs = h.tab_rects();
    assert_eq!(tabs.len(), 3);
    let strip = Rect::from_min_max(
        Pos2::new(tabs[0].left(), tabs[0].top()),
        Pos2::new(h.size.x, tabs[0].bottom()),
    );
    let rest_plus = h.plus();

    // 静止时先确认"扫不到东西"不是因为没有矩形
    let (thin, scanned) = thin_vertical_rects(&h.idle(), strip);
    assert!(scanned > 3, "标签条里只扫到 {scanned} 个矩形，扫描口径不对");
    assert!(thin.is_empty(), "静止时就不该有竖条：{thin:?}");

    // 按住第 1 个标签一路拖到最右（超出其它标签的范围）
    let p0 = tabs[0].center();
    h.frame(vec![h.button(p0, true)]);
    let mut last_p = p0;
    let mut out = None;
    for k in 1..=50 {
        last_p = Pos2::new(p0.x + 14.0 * k as f32, p0.y);
        out = Some(h.frame(vec![Event::PointerMoved(last_p)]));
    }
    // 补一帧空闲：egui 的交互比指针晚一帧
    let out2 = h.idle();
    drop(out);

    // 前提：真的拖到最右了（`+` 跟着跟手标签跑到了右边），否则这条用例是空转
    let plus = h.plus();
    assert!(
        plus.left() > rest_plus.left() + 200.0,
        "没真拖到最右（+ 还在 {}），用例前提不成立",
        plus.left()
    );

    for (tag, o) in [("拖动中", &out2)] {
        let (thin, scanned) = thin_vertical_rects(o, strip);
        assert!(scanned > 3, "{tag}只扫到 {scanned} 个矩形");
        assert!(
            thin.is_empty(),
            "{tag}不该画落点竖条，扫到：{thin:?}（老代码是 2.5×{} 那根）",
            strip.height() - 6.0
        );
    }

    // 松手不 panic、落位正常
    h.frame(vec![h.button(last_p, false)]);
    for _ in 0..60 {
        h.idle();
    }
    let after = h.plus();
    assert!((after.width() - PLUS_SIZE).abs() < 0.51, "`+` 尺寸变了：{after:?}");
}
