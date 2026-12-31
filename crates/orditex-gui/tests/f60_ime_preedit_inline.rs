//! 微软拼音自绘预编辑串的行内排版回归：
//! 在行中间输入时，预编辑串必须真正占位——光标前正文原位、拼音画在空档、后续正文整体右移，
//! 不能再把拼音直接叠画在后面的文字上（用户截图反馈）。

use egui::{Event, FullOutput, Modifiers, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;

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
        app.doc_mut().cursor = 0;
        app.doc_mut().anchor = None;
        app.doc_mut().show_welcome = false;
        let mut h = Self { ctx, app, t: 0.0 };
        let _ = h.idle();
        let _ = h.idle();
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
}

fn texts(out: &FullOutput) -> Vec<(String, Pos2, egui::Rect, Vec2)> {
    fn shape(s: &egui::Shape, clip: egui::Rect, acc: &mut Vec<(String, Pos2, egui::Rect, Vec2)>) {
        match s {
            egui::Shape::Text(t) => acc.push((t.galley.text().to_string(), t.pos, clip, t.galley.size())),
            egui::Shape::Vec(v) => for x in v { shape(x, clip, acc); },
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes { shape(&cs.shape, cs.clip_rect, &mut acc); }
    acc
}

#[test]
fn self_drawn_preedit_in_middle_reserves_space_and_shifts_following_text() {
    let text = "但与之的灾兽迅速对人类文明";
    let mut h = H::new(text);
    let caret_byte = "但与之".len();
    h.app.doc_mut().cursor = caret_byte;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    let out_plain = h.idle();
    let base_x = texts(&out_plain).into_iter().find(|(t, _, _, _)| t == text).expect("无组合时正文 galley").1.x;

    // 微软拼音：IMM / egui 两条来路都能给的预编辑串；自绘路径应读到 "gaoji"。
    h.app.ime_preedit = "gaoji".to_string();
    h.app.ime_preedit_egui = "gaoji".to_string();
    let out = h.idle();
    assert_eq!(h.app.ime_preedit, "gaoji", "夹具：自绘预编辑串保持");
    let all = texts(&out);
    let pre = all.iter().find(|(t, _, _, _)| t == "gaoji").expect("预编辑串 gaoji 被自绘");
    let pre_w = pre.3.x;
    assert!(pre_w > 5.0, "预编辑串有实际宽度：{pre_w}");
    let body_shapes: Vec<_> = all.iter().filter(|(t, _, _, _)| t == text).collect();
    assert_eq!(body_shapes.len(), 2, "行中组合时正文分前后两片绘制（同一 galley 两次）: {all:?}");
    let prefix = body_shapes.iter().find(|(_, _, clip, _)| clip.right() <= pre.1.x + 0.05).expect("光标前正文片只画到插入点");
    let suffix = body_shapes.iter().find(|(_, _, clip, _)| clip.left() >= pre.1.x + pre_w - 0.05).expect("光标后正文片从预编辑串右侧开始");
    assert!((prefix.1.x - base_x).abs() < 0.05, "光标前正文原位不动");
    assert!((suffix.1.x - (base_x + pre_w)).abs() < 0.05, "光标后正文整体右移恰好一个预编辑串宽度：suffix={} base={} pre_w={}", suffix.1.x, base_x, pre_w);
    assert!((suffix.2.left() - (pre.1.x + pre_w)).abs() < 0.05, "右移后的后续正文从预编辑串右缘之后开始画，不叠在拼音下");
    assert!(prefix.2.right() <= pre.1.x + 0.05, "光标前正文不画进预编辑串空档");
    assert!(pre.1.x > base_x, "预编辑串位于光标处（行中，不在行首）");
    assert_eq!(h.app.doc().buffer.slice(0..text.len()).to_string(), text, "自绘预编辑不改正文");

    // 提交后（预编辑清空、正文插入）：只画一份正常正文，不再有前/后分片与预编辑串。
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.app.doc_mut().insert_text("高级");
    let out2 = h.idle();
    let submitted = "但与之高级的灾兽迅速对人类文明";
    let all2 = texts(&out2);
    assert!(all2.iter().any(|(t, _, _, _)| t == submitted), "提交后整行按新正文正常排版");
    assert!(!all2.iter().any(|(t, _, _, _)| t == "gaoji"), "提交后预编辑串消失");
    assert_eq!(all2.iter().filter(|(t, _, _, _)| t == submitted).count(), 1, "无组合时正文只画一份");
}
