//! P2 K：墨色状态 kit（`ui/kit.rs`）的确定性验证。
//!
//! 不依赖 GPU/真机：纯色公式按 docs/43 A6 的设计表逐项断言；再用 egui 0.29 的 headless
//! `Context::run` 真画一帧，检查落下来的 `RectShape.fill`（rest / hover / pressed / focus / disabled / busy / selected）。
//! theme 是全局状态：每个用例先拿本文件的互斥锁并重置为默认「宣纸·蓝黑」浅色，互不污染。

use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Color32, Event, FontId, Id, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_gui::theme::{self, Mode};
use orditex_gui::ui::kit::{self, Button, ButtonKind, Check, Pool, State, Tone};

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn reset_theme() {
    theme::set_mode(Mode::Light);
    assert!(theme::set_preset(theme::DEFAULT_PRESET), "默认预设必须存在");
}

const DT: f64 = 1.0 / 60.0;

struct H {
    ctx: egui::Context,
    t: f64,
    size: Vec2,
}

impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        Self { ctx, t: 0.0, size: Vec2::new(420.0, 320.0) }
    }

    fn frame<R>(&mut self, events: Vec<Event>, f: impl FnOnce(&mut egui::Ui) -> R) -> (egui::FullOutput, R) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let mut slot: Option<R> = None;
        let mut f = Some(f);
        let out = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(theme::surface()))
                .show(ctx, |ui| {
                    let f = f.take().expect("闭包只能调用一次");
                    slot = Some(f(ui));
                });
        });
        self.t += DT;
        (out, slot.expect("闭包应被调用一次"))
    }
}

fn moved(p: Pos2) -> Event {
    Event::PointerMoved(p)
}
fn press(p: Pos2) -> Event {
    Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }
}
fn release(p: Pos2) -> Event {
    Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }
}
fn key(k: Key) -> Vec<Event> {
    vec![
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]
}

/// 收集一帧里所有画出来的矩形填充（递归展开 Shape::Vec）。
fn painted_rects(out: &egui::FullOutput) -> Vec<(Rect, Color32)> {
    fn walk(shape: &egui::epaint::Shape, acc: &mut Vec<(Rect, Color32)>) {
        match shape {
            egui::epaint::Shape::Rect(r) => acc.push((r.rect, r.fill)),
            egui::epaint::Shape::Vec(v) => {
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

fn fills(out: &egui::FullOutput) -> Vec<Color32> {
    painted_rects(out).into_iter().map(|(_, c)| c).collect()
}

fn has_fill(out: &egui::FullOutput, rect: Rect, fill: Color32) -> bool {
    painted_rects(out).iter().any(|(r, c)| *r == rect && *c == fill)
}

/// 收集一帧里所有文字的 (内容, 颜色)。
fn painted_texts(out: &egui::FullOutput) -> Vec<(String, Color32)> {
    fn walk(shape: &egui::epaint::Shape, acc: &mut Vec<(String, Color32)>) {
        match shape {
            egui::epaint::Shape::Text(t) => acc.push((t.galley.text().to_string(), t.fallback_color)),
            egui::epaint::Shape::Vec(v) => {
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

fn has_text(out: &egui::FullOutput, text: &str, color: Color32) -> bool {
    painted_texts(out).iter().any(|(t, c)| t == text && *c == color)
}

fn font() -> FontId {
    FontId::new(12.5, egui::FontFamily::Proportional)
}

// ==================================================================== 纯色公式

#[test]
fn tint_neutral_table_matches_design_in_light_and_dark() {
    let _g = lock();
    reset_theme();
    for mode in [Mode::Light, Mode::Dark] {
        theme::set_mode(mode);
        let p = *theme::pal();
        for base in [p.paper, p.surface, p.surface_2, p.chrome, p.sidebar] {
            assert_eq!(kit::tint(base, State::Rest), base, "{mode:?} rest 应等于静止底色");
            assert_eq!(kit::tint(base, State::Hover), theme::mix(base, p.ink, 0.07), "{mode:?} hover = mix(base, ink, 7%)");
            assert_eq!(kit::tint(base, State::Pressed), theme::mix(base, p.ink, 0.13), "{mode:?} pressed = mix(base, ink, 13%)");
            assert_eq!(kit::tint(base, State::Disabled), theme::mix(base, p.paper, 0.55), "{mode:?} disabled = mix(base, paper, 55%)");
            assert_eq!(kit::tint(base, State::Focus), p.accent_wash, "{mode:?} 中性底 focus = accent_wash");
            assert_eq!(kit::tint(base, State::Selected), p.accent_sel, "{mode:?} selected = accent_sel");
        }
        // 对照 docs/43 §6：悬停方向随明暗自动反相（浅色变深、深色变亮）。
        let hovered_s2 = kit::tint(p.surface_2, State::Hover);
        if mode == Mode::Light {
            assert!(theme::luminance(hovered_s2) < theme::luminance(p.surface_2), "浅色 hover 应更暗");
        } else {
            assert!(theme::luminance(hovered_s2) > theme::luminance(p.surface_2), "深色 hover 应更亮");
        }
    }
    theme::set_mode(Mode::Light);
}

#[test]
fn tint_primary_ink_block_hydrates_toward_paper_and_keeps_fill_on_focus() {
    let _g = lock();
    reset_theme();
    for mode in [Mode::Light, Mode::Dark] {
        theme::set_mode(mode);
        let p = *theme::pal();
        assert_eq!(kit::tint(p.ink, State::Rest), p.ink);
        assert_eq!(kit::tint(p.ink, State::Hover), theme::mix(p.ink, p.paper, 0.08), "{mode:?} 墨印 hover 向纸 8%");
        assert_eq!(kit::tint(p.ink, State::Pressed), theme::mix(p.ink, p.paper, 0.16), "{mode:?} 墨印 pressed 向纸 16%");
        assert_eq!(kit::tint(p.ink, State::Disabled), theme::mix(p.ink, p.paper, 0.55), "{mode:?} 墨印 disabled 向纸 55%");
        // 墨印的 focus 不换底：底仍是墨，靠外圈 accent_wash 光环（画法在 button 里）。
        assert_eq!(kit::tint(p.ink, State::Focus), p.ink);
        // 它和中性表不同源：surface_2 的 pressed 走向 ink，ink 的 pressed 走向 paper。
        assert_ne!(kit::tint(p.ink, State::Pressed), theme::mix(p.ink, p.ink, 0.13));
    }
    theme::set_mode(Mode::Light);
}

#[test]
fn default_xuanzhi_reference_values_match_the_design_table() {
    let _g = lock();
    reset_theme();
    // 默认浅色一组人工可读的锚点（公式换肤不改；值以 theme::mix 为准）。
    assert_eq!(theme::color_to_hex(theme::surface()), "#F3F0EA");
    assert_eq!(theme::color_to_hex(theme::surface_2()), "#EAE7E2");
    assert_eq!(theme::color_to_hex(kit::tint(theme::paper(), State::Hover)), "#ECE9E4");
    assert_eq!(theme::color_to_hex(kit::tint(theme::surface_2(), State::Pressed)), "#D1CEC9");
    assert_eq!(theme::color_to_hex(kit::tint(theme::ink(), State::Hover)), "#3B352F");
    assert_eq!(theme::color_to_hex(kit::tint(theme::ink(), State::Disabled)), "#9D9993");
    // 前景表
    assert_eq!(kit::button_fg(ButtonKind::Primary, State::Rest), theme::paper());
    assert_eq!(kit::button_fg(ButtonKind::Primary, State::Disabled), theme::paper());
    assert_eq!(kit::button_fg(ButtonKind::Secondary, State::Disabled), theme::ink_faint());
    assert_eq!(kit::button_fg(ButtonKind::Ghost, State::Rest), theme::ink_dim());
    assert_eq!(kit::button_fg(ButtonKind::Ghost, State::Hover), theme::ink());
    assert_eq!(kit::button_fg(ButtonKind::Ghost, State::Disabled), theme::ink_faint());
}

#[test]
fn state_of_prefers_pressed_then_focus_then_hover_and_selected_outranks_them() {
    let _g = lock();
    reset_theme();
    let mut h = H::new();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let id = Id::new("f43_kit.state_of");
    let samples: std::cell::RefCell<Vec<(State, State)>> = std::cell::RefCell::new(Vec::new());
    let probe = |ui: &mut egui::Ui| {
        let resp = ui.interact(rect, id, egui::Sense::click());
        samples.borrow_mut().push((kit::state_of(&resp, false), kit::state_of(&resp, true)));
    };
    // rest
    let _ = h.frame(vec![], probe);
    // hover
    let _ = h.frame(vec![moved(rect.center())], probe);
    // pressed（指针按住）
    let _ = h.frame(vec![press(rect.center())], probe);
    let got = samples.borrow().clone();
    assert_eq!(got[0], (State::Rest, State::Selected), "静止：普通=Rest，声明选中=Selected");
    assert_eq!(got[1].0, State::Hover, "指针移入：Hover");
    assert_eq!(got[2].0, State::Pressed, "按住时即便 hovered 也优先 Pressed");
    // 释放并让指针离开，再给键盘焦点：focus
    let _ = h.frame(vec![release(rect.center())], probe);
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], probe);
    h.ctx.memory_mut(|m| m.request_focus(id));
    let _ = h.frame(vec![], probe);
    let got = samples.borrow().clone();
    let last = got.last().copied().unwrap();
    assert_eq!(last, (State::Focus, State::Selected), "键盘焦点：普通=Focus，但仍可声明 Selected 压过焦点");
    // 关键硬规则：声明 Selected 时，无论 hover 还是 focus 都保持 Selected（选中要留下来）。
    assert!(got.iter().skip(1).all(|(_, selected)| *selected == State::Selected));
}
// ==================================================================== 按钮：真画一帧看填充色

fn primary(_rect: Rect, id: Id) -> Button<'static> {
    Button {
        id,
        label: "Save",
        kind: ButtonKind::Primary,
        on: theme::surface(),
        enabled: true,
        busy: None,
        a11y: "Save",
        font: font(),
    }
}

#[test]
fn primary_button_rest_hover_pressed_focus_ring_and_disabled() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let id = Id::new("f43_kit.primary");
    let ink = theme::ink();
    let paper = theme::paper();
    let mut h = H::new();

    // rest：墨块
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, primary(rect, id)); });
    assert!(has_fill(&out, rect, ink), "主按钮静止应是墨块 ink");
    assert!(has_text(&out, "Save", paper), "主按钮文字应是 paper 色");

    // hover：墨被水化 8%
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, primary(rect, id)); });
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, primary(rect, id)); });
    assert!(has_fill(&out, rect, theme::mix(ink, paper, 0.08)), "主按钮 hover = mix(ink, paper, 8%)");
    assert!(!has_fill(&out, rect, ink), "hover 时不应还是静止墨色");

    // pressed：再水化到 16%；位置尺寸不变
    let (out, _) = h.frame(vec![press(rect.center())], |ui| { kit::button(ui, rect, primary(rect, id)); });
    assert!(has_fill(&out, rect, theme::mix(ink, paper, 0.16)), "主按钮 pressed = mix(ink, paper, 16%)");

    // 释放 → 指针离开 → 给键盘焦点：墨底不动 + 外圈 accent_wash 光环（expand 2.0）
    let _ = h.frame(vec![release(rect.center())], |ui| { kit::button(ui, rect, primary(rect, id)); });
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], |ui| { kit::button(ui, rect, primary(rect, id)); });
    h.ctx.memory_mut(|m| m.request_focus(id));
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, primary(rect, id)); });
    assert!(has_fill(&out, rect, ink), "主按钮 focus 时底仍是墨");
    assert!(
        has_fill(&out, rect.expand(kit::HALO), theme::accent_wash()),
        "主按钮 focus 外圈应有 accent_wash 色块（extend 2.0），不是描边"
    );

    // disabled：向纸退 55%，悬停也不动、不出手型不变色
    let mut h = H::new();
    let mut dis = primary(rect, id);
    dis.enabled = false;
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, primary(rect, id)); });
    let _ = h.frame(vec![], |ui| {
        let mut d = primary(rect, id);
        d.enabled = false;
        kit::button(ui, rect, d);
    });
    let (out, _) = h.frame(vec![moved(rect.center())], |ui| {
        let mut d = primary(rect, id);
        d.enabled = false;
        kit::button(ui, rect, d);
    });
    assert!(has_fill(&out, rect, theme::mix(ink, paper, 0.55)), "主按钮 disabled = mix(ink, paper, 55%)");
    assert!(has_text(&out, "Save", paper));
    let _ = &mut dis;
}

#[test]
fn secondary_and_ghost_buttons_use_neutral_hover_and_focus_wash_with_bar() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let id = Id::new("f43_kit.secondary");
    let ink = theme::ink();
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let mut h = H::new();
    let sec = |enabled: bool| Button {
        id,
        label: "Preview",
        kind: ButtonKind::Secondary,
        on: surface,
        enabled,
        busy: None,
        a11y: "Preview",
        font: font(),
    };
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, sec(true)); });
    assert!(has_fill(&out, rect, s2), "次按钮静止 = surface_2 色块");
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, sec(true)); });
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, sec(true)); });
    assert!(has_fill(&out, rect, theme::mix(s2, ink, 0.07)), "次按钮 hover 中性加深 7%");
    let (out, _) = h.frame(vec![press(rect.center())], |ui| { kit::button(ui, rect, sec(true)); });
    assert!(has_fill(&out, rect, theme::mix(s2, ink, 0.13)), "次按钮 pressed 13%");
    let _ = h.frame(vec![release(rect.center())], |ui| { kit::button(ui, rect, sec(true)); });
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], |ui| { kit::button(ui, rect, sec(true)); });
    h.ctx.memory_mut(|m| m.request_focus(id));
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, sec(true)); });
    assert!(has_fill(&out, rect, theme::accent_wash()), "次按钮 focus 整块换 accent_wash 托底");
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 2.0, rect.center().y - (rect.height() - 6.0) * 0.5), Vec2::new(kit::BAR_W, rect.height() - 6.0));
    assert!(has_fill(&out, bar, theme::accent()), "focus 应有 2pt accent 左缘条（非颜色线索）");

    // 次按钮 disabled：退纸 55% + ink_faint 字
    let mut h = H::new();
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, sec(false)); });
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, sec(false)); });
    assert!(has_fill(&out, rect, theme::mix(s2, theme::paper(), 0.55)), "次按钮 disabled 向纸退 55%");
    assert!(has_text(&out, "Preview", theme::ink_faint()));
}

#[test]
fn ghost_button_is_invisible_at_rest_warm_on_hover_and_never_blue() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let id = Id::new("f43_kit.ghost");
    let surface = theme::surface();
    let ink = theme::ink();
    let ghost = |enabled: bool| Button {
        id,
        label: "Select all",
        kind: ButtonKind::Ghost,
        on: surface,
        enabled,
        busy: None,
        a11y: "Select all",
        font: font(),
    };
    let mut h = H::new();
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, ghost(true)); });
    assert!(!painted_rects(&out).iter().any(|(r, _)| *r == rect), "幽灵按钮静止不画底");
    assert!(has_text(&out, "Select all", theme::ink_dim()), "幽灵静止字是 ink_dim");
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, ghost(true)); });
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, ghost(true)); });
    assert!(has_fill(&out, rect, theme::mix(surface, ink, 0.07)), "幽灵 hover = mix(所在底面, ink, 7%)");
    assert!(!has_fill(&out, rect, theme::accent_wash()), "幽灵 hover 绝对不许是 accent_wash");
    assert!(has_text(&out, "Select all", ink), "幽灵 hover 字加深到 ink");
    let (out, _) = h.frame(vec![press(rect.center())], |ui| { kit::button(ui, rect, ghost(true)); });
    assert!(has_fill(&out, rect, theme::mix(surface, ink, 0.13)), "幽灵 pressed 13% 中性墨");
    // 焦点：整块 accent_wash + 左条
    let _ = h.frame(vec![release(rect.center())], |ui| { kit::button(ui, rect, ghost(true)); });
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], |ui| { kit::button(ui, rect, ghost(true)); });
    h.ctx.memory_mut(|m| m.request_focus(id));
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, ghost(true)); });
    assert!(has_fill(&out, rect, theme::accent_wash()), "幽灵 focus = accent_wash 整块托底");
    let bar = Rect::from_min_size(Pos2::new(rect.left() + 2.0, rect.center().y - (rect.height() - 6.0) * 0.5), Vec2::new(kit::BAR_W, rect.height() - 6.0));
    assert!(has_fill(&out, bar, theme::accent()), "幽灵 focus 有左缘 accent 条");
    // disabled：无底、ink_faint
    let mut h = H::new();
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, ghost(false)); });
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, ghost(false)); });
    assert!(!painted_rects(&out).iter().any(|(r, _)| *r == rect), "幽灵 disabled 无底（不画褪纸块）");
    assert!(has_text(&out, "Select all", theme::ink_faint()));
}

#[test]
fn busy_button_keeps_width_and_fill_refuses_clicks_and_marks_a11y_busy() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let id = Id::new("f43_kit.busy");
    let ink = theme::ink();
    let paper = theme::paper();
    let mut h = H::new();
    let busy_btn = || Button {
        id,
        label: "Replace",
        kind: ButtonKind::Primary,
        on: theme::surface(),
        enabled: true,
        busy: Some("Replacing..."),
        a11y: "Replace",
        font: font(),
    };
    // 指针悬停在忙碌按钮上：底保持静止墨块（不水化），宽仍是调用方给的 rect
    let _ = h.frame(vec![moved(rect.center())], |ui| { kit::button(ui, rect, busy_btn()); });
    let (out, activated) = h.frame(vec![], |ui| {
        let r = kit::button(ui, rect, busy_btn());
        kit::activated(ui, &r)
    });
    assert!(!activated);
    assert!(has_fill(&out, rect, ink), "busy 主按钮底保持 ink（不灰、不 hover）");
    assert!(has_text(&out, "Replacing...", paper), "busy 画忙碌文案");
    assert!(!has_text(&out, "Replace", paper), "busy 不应再画静止文案");
    // 按下去再抬起：busy 用 Sense::hover，不会 clicked/activated
    let _ = h.frame(vec![press(rect.center())], |ui| { kit::button(ui, rect, busy_btn()); });
    let (_, activated) = h.frame(vec![release(rect.center())], |ui| {
        let r = kit::button(ui, rect, busy_btn());
        kit::activated(ui, &r)
    });
    assert!(!activated, "忙碌中不可重复点击");

    // a11y：busy + disabled
    h.ctx.enable_accesskit();
    let (out, _) = h.frame(vec![], |ui| { kit::button(ui, rect, busy_btn()); });
    let upd = out.platform_output.accesskit_update.clone().expect("应有 accesskit 更新");
    let node = upd.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some("Replace")).expect("Replace 节点");
    assert_eq!(format!("{:?}", node.role()), "Button");
    assert!(node.is_busy(), "busy 节点应标 busy");
    assert!(node.is_disabled(), "busy 节点同时不可用（不可重复触发）");
    assert!(node.description().unwrap_or_default().contains("Replacing"), "description 写忙碌文案：{:?}", node.description());
}
#[test]
fn capsule_selected_persists_under_hover_and_unselected_hover_is_neutral_not_accent() {
    let _g = lock();
    reset_theme();
    let sel = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(120.0, 30.0));
    let unsel = Rect::from_min_size(Pos2::new(40.0, 88.0), Vec2::new(120.0, 30.0));
    let id_sel = Id::new("f43_kit.capsule.sel");
    let id_unsel = Id::new("f43_kit.capsule.unsel");
    let surface = theme::surface();
    let ink = theme::ink();
    let mut h = H::new();
    let draw = |ui: &mut egui::Ui| {
        kit::capsule(ui, sel, id_sel, "Cards", true, surface, true, Role::Tab, "Cards");
        kit::capsule(ui, unsel, id_unsel, "Outline", false, surface, true, Role::Tab, "Outline");
    };
    // rest：选中项 accent_sel 实底 + accent 点；未选项无底
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, sel, theme::accent_sel()), "选中胶囊静止 = accent_sel");
    assert!(has_text(&out, "Cards", ink), "选中胶囊字 = ink");
    assert!(!painted_rects(&out).iter().any(|(r, _)| *r == unsel), "未选胶囊静止无底");
    assert!(has_text(&out, "Outline", theme::ink_dim()));
    // 悬停在未选项上：中性墨块，不是 accent_wash；已选项仍旧 accent_sel
    let _ = h.frame(vec![moved(unsel.center())], draw);
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, unsel, theme::mix(surface, ink, 0.07)), "未选胶囊 hover = mix(on, ink, 7%)");
    assert!(has_fill(&out, sel, theme::accent_sel()), "已选中的胶囊不因别项 hover 改变");
    assert!(has_text(&out, "Outline", ink), "未选 hover 字加深到 ink");
    assert!(!has_fill(&out, unsel, theme::accent_wash()), "未选 hover 不许用 accent_wash");
    // 指针移到已选项上：选中态仍是 accent_sel（选中压过 hover）
    let _ = h.frame(vec![moved(sel.center())], draw);
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, sel, theme::accent_sel()), "已选中的胶囊被 hover 时仍是 accent_sel");
    assert!(!has_fill(&out, sel, theme::mix(surface, ink, 0.07)), "已选中的胶囊 hover 不换中性底");
    // 键盘焦点在未选项：accent_wash + 左缘条
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], draw);
    h.ctx.memory_mut(|m| m.request_focus(id_unsel));
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, unsel, theme::accent_wash()), "未选胶囊 focus = accent_wash 托底");
    let bar = Rect::from_min_size(Pos2::new(unsel.left() + 2.0, unsel.center().y - (unsel.height() - 6.0) * 0.5), Vec2::new(kit::BAR_W, unsel.height() - 6.0));
    assert!(has_fill(&out, bar, theme::accent()), "未选胶囊 focus 有左缘 accent 条");
    assert!(has_fill(&out, sel, theme::accent_sel()));
}

#[test]
fn checkbox_blocks_paint_off_on_mixed_hover_and_activate_by_click_and_space() {
    let _g = lock();
    reset_theme();
    let r_off = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(180.0, 28.0));
    let r_on = Rect::from_min_size(Pos2::new(40.0, 80.0), Vec2::new(180.0, 28.0));
    let r_mix = Rect::from_min_size(Pos2::new(40.0, 120.0), Vec2::new(180.0, 28.0));
    let chk = |r: Rect| Rect::from_min_size(Pos2::new(r.left() + 4.0, r.center().y - kit::CHECK_SIZE * 0.5), Vec2::splat(kit::CHECK_SIZE));
    let mut h = H::new();
    let draw = |ui: &mut egui::Ui| {
        let _ = kit::checkbox(ui, r_off, Id::new("f43_kit.cb.off"), "Case sensitive", Check::Off, true, "Case sensitive");
        let _ = kit::checkbox(ui, r_on, Id::new("f43_kit.cb.on"), "Whole word", Check::On, true, "Whole word");
        let _ = kit::checkbox(ui, r_mix, Id::new("f43_kit.cb.mix"), "Partial", Check::Mixed, true, "Partial");
    };
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, chk(r_off), theme::surface_2()), "未选复选块 = surface_2 实心");
    assert!(!has_text(&out, "Case sensitive", theme::ink()), "未选静止标签是 ink_dim");
    assert!(has_fill(&out, chk(r_on), theme::accent()), "选中复选块 = accent 实心");
    assert!(has_text(&out, "Whole word", theme::ink()), "已选标签是 ink");
    assert!(has_fill(&out, chk(r_mix), theme::accent_wash()), "半选块底 = accent_wash");
    // 悬停未选项：整行中性墨 7%，块也深一档
    let _ = h.frame(vec![moved(r_off.center())], draw);
    let (out, _) = h.frame(vec![], draw);
    assert!(has_fill(&out, r_off, theme::mix(theme::surface(), theme::ink(), 0.07)), "整行 hover 中性加深 7%");
    assert!(has_fill(&out, chk(r_off), theme::mix(theme::surface_2(), theme::ink(), 0.07)), "未选块 hover 深 7%");
    assert!(has_text(&out, "Case sensitive", theme::ink()), "hover 标签变 ink");

    // 指针点击：抬起当帧返回 true（调用方据此翻转）
    let id_off = Id::new("f43_kit.cb.off");
    let mut h = H::new();
    let mut clicked = false;
    let _ = h.frame(vec![moved(r_off.center())], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    let _ = h.frame(vec![press(r_off.center())], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    let _ = h.frame(vec![release(r_off.center())], |ui| { clicked = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    assert!(clicked, "指针点击复选行应返回 true");
    // 键盘 Space：聚焦后按空格也返回 true（Enter 同样）
    let mut h = H::new();
    let _ = h.frame(vec![], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    h.ctx.memory_mut(|m| m.request_focus(id_off));
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    assert!(has_fill(&out, r_off, theme::accent_wash()), "键盘聚焦复选行应见 accent_wash 托底");
    let mut space_toggled = false;
    let _ = h.frame(key(Key::Space), |ui| { space_toggled = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, true, "Case sensitive"); });
    assert!(space_toggled, "聚焦复选行按 Space 应返回 true");
    // 禁用：不响应点击，字 ink_faint
    let mut h = H::new();
    let mut disabled_clicked = false;
    let _ = h.frame(vec![moved(r_off.center())], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, false, "Case sensitive"); });
    let _ = h.frame(vec![press(r_off.center())], |ui| { let _ = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, false, "Case sensitive"); });
    let (out, _) = h.frame(vec![release(r_off.center())], |ui| { disabled_clicked = kit::checkbox(ui, r_off, id_off, "Case sensitive", Check::Off, false, "Case sensitive"); });
    assert!(!disabled_clicked, "禁用复选不应激活");
    assert!(has_text(&out, "Case sensitive", theme::ink_faint()));
    assert!(has_fill(&out, chk(r_off), theme::mix(theme::surface_2(), theme::paper(), 0.55)), "禁用未选块向纸退 55%");
}
#[test]
fn ink_pool_rest_hover_focus_invalid_priority_and_typing_still_works() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(240.0, 32.0));
    let id = Id::new("f43_kit.pool");
    let s2 = theme::surface_2();
    let pool = |invalid: bool, error: Option<&'static str>| Pool {
        id,
        hint: "Search drafts",
        a11y: "Search drafts",
        font: FontId::new(13.0, egui::FontFamily::Proportional),
        enabled: true,
        invalid,
        error,
    };
    let mut h = H::new();
    let mut text = String::new();
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(false, None)); });
    assert!(has_fill(&out, rect, s2), "墨池静止 = surface_2 无框色块");
    // hover：只深 4%（不是按钮的 7%）
    let _ = h.frame(vec![moved(rect.center())], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(false, None)); });
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(false, None)); });
    assert!(has_fill(&out, rect, theme::mix(s2, theme::ink(), 0.04)), "墨池 hover = mix(surface_2, ink, 4%)");
    // focus：accent_wash；且原生输入仍然工作——打字真的进 value
    h.ctx.memory_mut(|m| m.request_focus(id));
    let (out, _) = h.frame(vec![Event::Text("abc".into())], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(false, None)); });
    assert!(has_fill(&out, rect, theme::accent_wash()), "墨池 focus = accent_wash 托底");
    assert_eq!(text, "abc", "墨池里的 TextEdit 必须还能正常输入");
    // invalid 压过 focus：即使仍聚焦，池底也必须是 alert_wash；错误期间不把字变红
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(true, Some("Accent needs 6 hex digits, like #2F5573."))); });
    assert!(has_fill(&out, rect, theme::alert_wash()), "出错字段聚焦时仍是 alert_wash（错误不因焦点消失）");
    assert!(!has_fill(&out, rect, theme::accent_wash()), "invalid 不得被 focus 的 accent_wash 覆盖");
    assert!(has_text(&out, "abc", theme::ink()), "错误时输入文字仍是 ink（只改池底，不改字色）");

    // a11y：name + invalid + 错误说明挂在 description（整句「哪里不对 + 怎么改」）
    h.ctx.enable_accesskit();
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::ink_pool(ui, rect, &mut text, pool(true, Some("Accent needs 6 hex digits, like #2F5573."))); });
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit 更新");
    let node = upd.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some("Search drafts")).expect("输入框节点应有 name");
    assert!(format!("{:?}", node.invalid()).contains("True"), "节点应标 invalid：{:?}", node.invalid());
    assert!(node.description().unwrap_or_default().contains("6 hex digits"), "说明应可被读屏读到：{:?}", node.description());
}

#[test]
fn switch_toggles_on_click_and_uses_accent_only_when_on() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(80.0, 28.0));
    let id = Id::new("f43_kit.switch");
    let track = Rect::from_center_size(rect.center(), Vec2::new(30.0, 18.0));
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let mut h = H::new();
    // 关：surface_2 轨道 + mix(ink, paper, .40) 墨钮
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::switch(ui, rect, id, false, true, "Focus mode"); });
    assert!(has_fill(&out, track, s2), "关时轨道 = surface_2");
    let knob = Rect::from_min_size(Pos2::new(track.left() + 3.0, track.center().y - 6.0), Vec2::splat(12.0));
    assert!(has_fill(&out, knob, theme::mix(ink, theme::paper(), 0.40)), "关时墨钮 = mix(ink, paper, 40%)");
    // hover 关：轨道中性加深 7%
    let _ = h.frame(vec![moved(rect.center())], |ui| { let _ = kit::switch(ui, rect, id, false, true, "Focus mode"); });
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::switch(ui, rect, id, false, true, "Focus mode"); });
    assert!(has_fill(&out, track, theme::mix(s2, ink, 0.07)), "关时 hover 轨道深 7%");
    // 点击：抬起当帧返回 true
    let _ = h.frame(vec![press(rect.center())], |ui| { let _ = kit::switch(ui, rect, id, false, true, "Focus mode"); });
    let mut toggled = false;
    let _ = h.frame(vec![release(rect.center())], |ui| { toggled = kit::switch(ui, rect, id, false, true, "Focus mode"); });
    assert!(toggled, "点击开关应返回 true（调用方据此翻转）");
    // 开：accent 轨道 + paper 墨钮
    let mut h = H::new();
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::switch(ui, rect, id, true, true, "Focus mode"); });
    assert!(has_fill(&out, track, theme::accent()), "开时轨道 = accent");
    let knob_on = Rect::from_min_size(Pos2::new(track.right() - 3.0 - 12.0, track.center().y - 6.0), Vec2::splat(12.0));
    assert!(has_fill(&out, knob_on, theme::paper()), "开时墨钮 = paper");
    // disabled：向纸退 55%，点击无效
    let mut h = H::new();
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::switch(ui, rect, id, true, false, "Focus mode"); });
    assert!(has_fill(&out, track, theme::mix(theme::accent(), theme::paper(), 0.55)), "禁用开轨道向纸退 55%");
}

#[test]
fn notice_tones_use_only_role_colors_and_error_paints_alert_wash() {
    let _g = lock();
    reset_theme();
    assert_eq!(kit::notice_colors(Tone::Info), (theme::surface_2(), theme::ink_dim()));
    assert_eq!(kit::notice_colors(Tone::Success), (theme::accent_wash(), theme::ink_dim()));
    assert_eq!(kit::notice_colors(Tone::Error), (theme::alert_wash(), theme::alert()));
    let mut h = H::new();
    let (out, _) = h.frame(vec![], |ui| {
        kit::notice(ui, 280.0, "Still usable", Tone::Error);
    });
    assert!(fills(&out).iter().any(|c| *c == theme::alert_wash()), "Error 提示块底 = alert_wash");
    assert!(painted_texts(&out).iter().any(|(t, _)| t == "Still usable"), "提示块应画出文字");
}

#[test]
fn solid_scroll_paints_native_scrollbar_in_thumb_colors_without_track() {
    let _g = lock();
    reset_theme();
    let mut h = H::new();
    h.size = Vec2::new(320.0, 240.0);
    let draw = |ui: &mut egui::Ui| {
        kit::solid_scroll(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("f43_kit_scroll")
                .auto_shrink([false, true])
                .max_height(100.0)
                .show(ui, |ui| {
                    for i in 0..40 {
                        ui.label(format!("row {i}"));
                    }
                });
        });
    };
    // egui 的滚动条出现有约 0.1s 的宽度/显隐动画（show_factor 0→1）：多跑几帧让它稳定到 bar_width。
    let mut out = h.frame(vec![], draw).0;
    for _ in 0..20 {
        out = h.frame(vec![], draw).0;
    }
    let fs = fills(&out);
    let thumb = theme::scroll_thumb();
    assert!(fs.iter().any(|c| *c == thumb), "原生 ScrollArea 的滑块应画成 scroll_thumb（40% 墨），实际填充色集合缺少它");
    // 轨道背景被 egui 用 extreme_bg_color 画成透明（不是旧的 surface 淡带）；面板本身的 surface 底另算。
    assert!(painted_rects(&out).iter().any(|(r, c)| *c == Color32::TRANSPARENT && r.width() <= 10.0 && r.height() > 20.0), "滚动条轨道背景应为透明 rect");
    let pale_tracks: Vec<_> = painted_rects(&out).into_iter().filter(|(r, c)| *c == theme::scroll_track() && r.width() <= 10.0 && r.height() > 20.0).collect();
    assert!(pale_tracks.is_empty(), "不应出现窄而长的浅色轨道块 scroll_track：{pale_tracks:?}");
    // 滑块矩形宽应约 6（非 floating 的 bar_width），不再是主题默认的 inactive 色 surface_2。
    let th = painted_rects(&out).into_iter().filter(|(_, c)| *c == thumb).map(|(r, _)| r).max_by(|a, b| a.width().partial_cmp(&b.width()).unwrap()).unwrap();
    assert!((th.width() - kit::SCROLL_BAR_W).abs() < 0.51, "滑块宽应约 6，实际 {}", th.width());
}
#[test]
fn icon_button_hover_is_neutral_and_focus_is_visible() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(24.0, 24.0));
    let id = Id::new("f43_kit.close");
    let surface = theme::surface();
    let ink = theme::ink();
    let mut h = H::new();
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::icon_button(ui, rect, id, "x", font(), surface, true, "Close"); });
    assert!(!painted_rects(&out).iter().any(|(r, _)| *r == rect), "图标幽灵静止无底");
    assert!(has_text(&out, "x", theme::ink_faint()), "静止图标是 ink_faint");
    let _ = h.frame(vec![moved(rect.center())], |ui| { let _ = kit::icon_button(ui, rect, id, "x", font(), surface, true, "Close"); });
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::icon_button(ui, rect, id, "x", font(), surface, true, "Close"); });
    assert!(has_fill(&out, rect, theme::mix(surface, ink, 0.07)), "图标 hover 中性墨块 7%");
    assert!(has_text(&out, "x", ink), "hover 图标变 ink");
    assert!(!has_fill(&out, rect, theme::accent_wash()), "图标 hover 不许是 accent_wash");
    let _ = h.frame(vec![moved(Pos2::new(400.0, 300.0))], |ui| { let _ = kit::icon_button(ui, rect, id, "x", font(), surface, true, "Close"); });
    h.ctx.memory_mut(|m| m.request_focus(id));
    let (out, _) = h.frame(vec![], |ui| { let _ = kit::icon_button(ui, rect, id, "x", font(), surface, true, "Close"); });
    assert!(has_fill(&out, rect, theme::accent_wash()), "图标 focus 有可见 accent_wash 托底（旧 × 的缺口）");
}

#[test]
fn accesskit_roles_names_and_states_are_attached() {
    let _g = lock();
    reset_theme();
    let r1 = Rect::from_min_size(Pos2::new(40.0, 30.0), Vec2::new(180.0, 28.0));
    let r2 = Rect::from_min_size(Pos2::new(40.0, 70.0), Vec2::new(180.0, 28.0));
    let r3 = Rect::from_min_size(Pos2::new(40.0, 120.0), Vec2::new(120.0, 30.0));
    let r4 = Rect::from_min_size(Pos2::new(180.0, 120.0), Vec2::new(120.0, 30.0));
    let r5 = Rect::from_min_size(Pos2::new(40.0, 170.0), Vec2::new(80.0, 28.0));
    let surface = theme::surface();
    let mut h = H::new();
    h.ctx.enable_accesskit();
    let (out, _) = h.frame(vec![], |ui| {
        let _ = kit::checkbox(ui, r1, Id::new("f43_kit.a11y.cb.on"), "Whole word", Check::On, true, "Whole word");
        let _ = kit::checkbox(ui, r2, Id::new("f43_kit.a11y.cb.off"), "Regex", Check::Off, false, "Regex");
        let _ = kit::capsule(ui, r3, Id::new("f43_kit.a11y.dark"), "Dark", true, surface, true, Role::RadioButton, "Dark");
        let _ = kit::capsule(ui, r4, Id::new("f43_kit.a11y.outline"), "Outline", false, surface, true, Role::Tab, "Outline");
        let _ = kit::switch(ui, r5, Id::new("f43_kit.a11y.sw"), true, true, "Typewriter");
        let _ = kit::icon_button(ui, Rect::from_min_size(Pos2::new(360.0, 30.0), Vec2::new(24.0, 24.0)), Id::new("f43_kit.a11y.close"), "x", font(), surface, true, "Close dialog");
    });
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit 树");
    let find = |name: &str| -> (String, Option<String>, Option<bool>, bool) {
        let node = upd.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some(name)).unwrap_or_else(|| panic!("缺少节点 {name}"));
        (
            format!("{:?}", node.role()),
            node.toggled().map(|t| format!("{:?}", t)),
            node.is_selected(),
            node.is_disabled(),
        )
    };
    let on = find("Whole word");
    assert_eq!(on.0, "CheckBox");
    assert_eq!(on.1.as_deref(), Some("True"), "已选复选 toggled=True");
    let off = find("Regex");
    assert_eq!(off.0, "CheckBox");
    assert_eq!(off.1.as_deref(), Some("False"));
    assert!(off.3, "禁用复选节点应标 disabled（读屏仍读到名字）");
    let dark = find("Dark");
    assert_eq!(dark.0, "RadioButton");
    assert_eq!(dark.1.as_deref(), Some("True"), "互斥选项选中应同时写 toggled");
    assert_eq!(dark.2, Some(true), "RadioButton 选中应写 selected");
    let outline = find("Outline");
    assert_eq!(outline.0, "Tab");
    assert_ne!(outline.2, Some(true), "未选 Tab selected 不应为 true");
    let sw = find("Typewriter");
    assert_eq!(sw.0, "Switch");
    assert_eq!(sw.1.as_deref(), Some("True"));
    let close = find("Close dialog");
    assert_eq!(close.0, "Button");
    assert!(!close.3);
}
#[test]
fn square_slider_uses_switch_palette_without_strokes_and_handles_pointer_keyboard_a11y() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(200.0, 28.0));
    let id = Id::new("f43_kit.slider");
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let accent = theme::accent();
    let paper = theme::paper();
    let track = Rect::from_min_max(
        Pos2::new(rect.left(), rect.center().y - 3.0),
        Pos2::new(rect.right(), rect.center().y + 3.0),
    );
    let knob_at = |t: f32| {
        let x = rect.left() + 6.0 + t * (rect.width() - 12.0);
        Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::splat(12.0))
    };
    let shapes = |out: &egui::FullOutput| -> Vec<(Rect, Color32, egui::Rounding, egui::Stroke)> {
        fn walk(s: &egui::epaint::Shape, acc: &mut Vec<(Rect, Color32, egui::Rounding, egui::Stroke)>) {
            match s {
                egui::epaint::Shape::Rect(r) => acc.push((r.rect, r.fill, r.rounding, r.stroke)),
                egui::epaint::Shape::Vec(v) => for x in v { walk(x, acc); },
                _ => {}
            }
        }
        let mut acc = Vec::new();
        for c in &out.shapes { walk(&c.shape, &mut acc); }
        acc
    };
    let same = |a: Rect, b: Rect| a.min.distance(b.min) < 0.02 && a.max.distance(b.max) < 0.02;

    // Rest, value 0: rail = inactive token (surface_2 on a plain page), square paper knob at the left end, no stroke.
    let mut h = H::new();
    let mut value = 0.0f32;
    let (out, _) = h.frame(vec![], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(has_fill(&out, track, s2), "rest rail uses the inactive surface token");
    let ss = shapes(&out);
    let knob = ss.iter().find(|(r, c, _, _)| same(*r, knob_at(0.0)) && *c == paper).expect("12x12 paper knob at the left end");
    assert_eq!(knob.2, egui::Rounding::same(2.0), "knob is a square with 2pt corners, not a circle");
    for (r, _, _, stroke) in &ss {
        if r.intersects(rect.expand(4.0)) {
            assert_eq!(stroke.width, 0.0, "slider paints no stroke/outline: {stroke:?} on {r:?}");
        }
    }

    // Value in the middle: filled half is accent, knob stays paper and centred, still no stroke.
    let mut h = H::new();
    let mut value = 50.0f32;
    let (out, changed) = h.frame(vec![], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(!changed, "idle frame does not report a change");
    let ss = shapes(&out);
    let filled = ss.iter().find(|(_, c, _, _)| *c == accent).expect("accent fill on the left half");
    assert!(filled.0.left() == track.left() && filled.0.right() <= knob_at(0.5).center().x + 6.01 && filled.0.height() == kit::SLIDER_RAIL_H);
    assert!(ss.iter().any(|(r, c, rounding, _)| same(*r, knob_at(0.5)) && *c == paper && *rounding == egui::Rounding::same(2.0)), "knob centred at 50%");
    for (r, _, _, stroke) in &ss {
        if r.intersects(rect.expand(4.0)) { assert_eq!(stroke.width, 0.0, "no stroke in active state either"); }
    }

    // Hover only deepens the unfilled track (neutral ink 7%), accent stays accent.
    let _ = h.frame(vec![moved(rect.center())], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    let (out, _) = h.frame(vec![], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(has_fill(&out, track, theme::mix(s2, ink, 0.07)), "hover track = mix(surface_2, ink, 7%) like other kit controls");

    // Pointer: click at 42% jumps to 42 and quantizes to 40; dragging to 26% yields 30; release keeps it.
    let at = |t: f32| Pos2::new(rect.left() + 6.0 + t * (rect.width() - 12.0), rect.center().y);
    let (_, changed) = h.frame(vec![press(at(0.42))], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(changed, "press on the rail edits the value");
    assert!((value - 40.0).abs() < 0.001, "42 quantizes to the nearest step 40, got {value}");
    let (_, changed) = h.frame(vec![Event::PointerMoved(at(0.26))], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(changed, "dragging while held keeps editing");
    assert!((value - 30.0).abs() < 0.001, "26% quantizes to 30, got {value}");
    let _ = h.frame(vec![release(at(0.26))], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!((value - 30.0).abs() < 0.001, "release keeps the dragged value");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(id), "clicking the slider hands it keyboard focus");

    // Keyboard: arrows step by the same quantization, Home/End go to both ends.
    let (_, changed) = h.frame(key(Key::ArrowRight), |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(changed && (value - 40.0).abs() < 0.001, "ArrowRight adds one step, got {value}");
    let (_, changed) = h.frame(key(Key::ArrowLeft), |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(changed && (value - 30.0).abs() < 0.001, "ArrowLeft subtracts one step, got {value}");
    let (_, _) = h.frame(key(Key::Home), |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!(value.abs() < 0.001, "Home goes to the minimum, got {value}");
    let (_, _) = h.frame(key(Key::End), |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    assert!((value - 100.0).abs() < 0.001, "End goes to the maximum, got {value}");

    // a11y: Role::Slider with a real numeric value, range, step and horizontal orientation.
    h.ctx.enable_accesskit();
    value = 50.0;
    let (out, _) = h.frame(vec![], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, true, "Weight"));
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit update");
    let node = upd.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some("Weight")).expect("slider node by accessible name");
    assert_eq!(node.role(), Role::Slider);
    assert_eq!(node.numeric_value(), Some(50.0));
    assert_eq!(node.min_numeric_value(), Some(0.0));
    assert_eq!(node.max_numeric_value(), Some(100.0));
    assert_eq!(node.numeric_value_step(), Some(10.0));

    // Disabled: both rail and accent fill fade toward paper, knob toward ink; clicking does nothing.
    let mut h = H::new();
    let mut value = 50.0f32;
    let (out, changed) = h.frame(vec![press(at(0.9))], |ui| kit::slider(ui, rect, id, &mut value, 0.0..=100.0, 10.0, false, "Weight"));
    assert!(!changed && (value - 50.0).abs() < 0.001, "disabled slider ignores pointer input");
    assert!(has_fill(&out, track, theme::mix(s2, paper, 0.55)), "disabled rail fades 55% toward paper");
    assert!(shapes(&out).iter().any(|(_, c, _, _)| *c == theme::mix(accent, paper, 0.55)), "disabled fill fades 55% toward paper");
    assert!(shapes(&out).iter().any(|(r, c, rounding, _)| same(*r, knob_at(0.5)) && *c == theme::mix(paper, ink, 0.38) && *rounding == egui::Rounding::same(2.0)), "disabled knob = mix(paper, ink, 38%)");
}

#[test]
fn stepped_slider_only_visits_real_stops_with_pointer_and_keys() {
    let _g = lock();
    reset_theme();
    let rect = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(200.0, 28.0));
    let id = Id::new("f43_kit.stepped_slider");
    let stops = [290u16, 400, 700];
    let paper = theme::paper();
    let accent = theme::accent();

    // Start at 400 (middle stop).
    let mut h = H::new();
    let mut value = 400u16;
    let (out, changed) = h.frame(vec![], |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert!(!changed && value == 400);
    // Knob centred at middle stop; two square ticks (at 0 and 1) visible; no strokes; knob is 12x12 paper.
    let knob = Rect::from_center_size(rect.center(), Vec2::splat(12.0));
    assert!(has_fill(&out, knob, paper), "middle-stop knob is a 12x12 paper square at centre");
    let ticks: Vec<Rect> = painted_rects(&out).into_iter().filter(|(r, _)| (r.width() - 2.0).abs() < 0.01 && (r.height() - 4.0).abs() < 0.01).map(|(r, _)| r).collect();
    assert_eq!(ticks.len(), 2, "three stops minus the current one = two visible square ticks: {ticks:?}");
    for (r, _, _, stroke) in [] as [(Rect, Color32, egui::Rounding, egui::Stroke); 0] { let _ = (r, stroke); }
    fn strokes_in(out: &egui::FullOutput) -> usize {
        fn walk(s: &egui::epaint::Shape, n: &mut usize) {
            match s {
                egui::epaint::Shape::Rect(r) => { if r.stroke.width > 0.0 { *n += 1; } }
                egui::epaint::Shape::Vec(v) => for x in v { walk(x, n); },
                _ => {}
            }
        }
        let mut n = 0;
        for c in &out.shapes { walk(&c.shape, &mut n); }
        n
    }
    assert_eq!(strokes_in(&out), 0, "stepped slider paints zero strokes");

    // Click the middle knob first: focuses the slider without changing the 400 value.
    let _ = h.frame(vec![press(rect.center())], |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    let _ = h.frame(vec![release(rect.center())], |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert_eq!(value, 400, "clicking current knob keeps value");
    // ArrowRight moves to the NEXT REAL stop (700), never an intermediate number.
    let (_, changed) = h.frame(key(Key::ArrowRight), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert!(changed && value == 700, "ArrowRight from 400 jumps straight to real stop 700, got {value}");
    let (_, changed) = h.frame(key(Key::ArrowRight), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert!(!changed && value == 700, "cannot go past the last real stop");
    let (_, _) = h.frame(key(Key::ArrowLeft), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert_eq!(value, 400, "ArrowLeft goes back to 400");
    let (_, _) = h.frame(key(Key::Home), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert_eq!(value, 290, "Home goes to the lightest real face (290)");
    let (_, _) = h.frame(key(Key::End), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert_eq!(value, 700, "End goes to the heaviest real face (700)");

    // Pointer click near the left quarter picks 290 or 400 (nearest real stop), never a value between them.
    let (_, changed) = h.frame(vec![press(Pos2::new(rect.left() + 6.0, rect.center().y))], |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert!(changed && value == 290, "click at far left picks first real stop 290, got {value}");
    let _ = h.frame(vec![release(Pos2::new(rect.left() + 6.0, rect.center().y))], |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));

    // Requested non-stop initial value (e.g. config had 600) snaps on keyboard navigation to adjacent real stop.
    value = 600;
    let (_, _) = h.frame(key(Key::ArrowRight), |ui| kit::stepped_slider(ui, rect, id, &mut value, &stops, true, "Base weight"));
    assert!(stops.contains(&value), "keyboard result is always an existing real stop: {value}");
    assert!(accent != paper);

    // Single-weight family: slider is disabled and value never changes.
    let one = [400u16];
    let mut h = H::new();
    let mut v = 400u16;
    let (_, changed) = h.frame(vec![press(rect.right_center())], |ui| kit::stepped_slider(ui, rect, id, &mut v, &one, true, "Weight"));
    assert!(!changed && v == 400, "a font with one real weight cannot be moved to an invented weight");
}
