//! 动效落地无头验收：kit 色过渡、L3 菜单落位/命中、L4 新建工程淡入、L5 toast 入场、策略与配置。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
const DOC: &str = "# Draft\n\nbody\n";

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }
fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("product-batch1-{}", std::process::id())).join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct H { ctx: egui::Context, app: OrditexApp, t: f64, mods: Modifiers }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = OrditexApp::new_for_test();
        let mut h = Self { ctx, app, t: 0.0, mods: Modifiers::NONE };
        h.idle();
        h.idle();
        h
    }
    fn new_editing() -> Self {
        let mut h = Self::new();
        {
            let d = h.app.doc_mut();
            d.show_welcome = false;
            d.title = "Draft.md".into();
            d.buffer = DocBuffer::from_text(DOC.to_string());
        }
        h.settle(2);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: self.mods, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn button(&self, p: Pos2, pressed: bool) -> Event { Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }
    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![self.button(p, true)]);
        let out = self.frame(vec![self.button(p, false)]);
        self.settle(2);
        out
    }
    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event { Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods } }
    fn tap(&mut self, key: Key) { let _ = self.frame(vec![self.key_ev(key, true, Modifiers::NONE), self.key_ev(key, false, Modifiers::NONE)]); self.settle(2); }
    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let _ = self.frame(vec![self.key_ev(key, true, mods)]);
        let _ = self.frame(vec![self.key_ev(key, false, mods)]);
        self.mods = Modifiers::NONE;
        self.settle(2);
    }
    fn type_text(&mut self, s: &str) { let _ = self.frame(vec![Event::Text(s.to_string())]); self.settle(2); }
    fn doc_text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => { let r = Rect::from_min_size(t.pos, t.galley.size()); if r.intersects(area) { buf.push(t.galley.text().to_string()); } }
            egui::Shape::Vec(v) => { for s in v { walk(s, area, buf); } }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut buf); }
    buf
}
fn painted(out: &FullOutput) -> String { texts_in(out, Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))).join("\n") }
fn has_cmd(out: &FullOutput, pred: impl Fn(&ViewportCommand) -> bool) -> bool {
    out.viewport_output.values().any(|v| v.commands.iter().any(&pred))
}
fn cjk(s: &str) -> bool { s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) }

#[derive(Clone, Debug)]
struct Node { role: String, name: String }
fn a11y(h: &mut H, frames: usize) -> Vec<Node> {
    h.ctx.enable_accesskit();
    let mut out_nodes: Vec<Node> = Vec::new();
    for _ in 0..frames {
        let out = h.idle();
        if let Some(upd) = out.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let role = format!("{:?}", n.role());
                let name = n.name().unwrap_or_default().to_string();
                if !name.is_empty() {
                    let node = Node { role, name };
                    if let Some(x) = out_nodes.iter_mut().find(|x| x.role == node.role && x.name == node.name) { *x = node; } else { out_nodes.push(node); }
                }
            }
        }
    }
    out_nodes
}
fn has_node(nodes: &[Node], role: &str, name: &str) -> bool { nodes.iter().any(|n| n.role == role && n.name == name) }


fn text_pos(out: &FullOutput, needle: &str) -> Vec<Pos2> {
    fn walk(shape: &egui::Shape, needle: &str, buf: &mut Vec<Pos2>) {
        match shape {
            egui::Shape::Text(t) => { if t.galley.text() == needle { buf.push(t.pos); } }
            egui::Shape::Vec(v) => { for s in v { walk(s, needle, buf); } }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, needle, &mut buf); }
    buf
}
fn rect_fills(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(shape: &egui::Shape, buf: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) => buf.push((r.rect, r.fill)),
            egui::Shape::Vec(v) => { for s in v { walk(s, buf); } }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, &mut buf); }
    buf
}

// ============================================================ 1. kit 按钮 hover/pressed 色渐变：90ms 中途不是终值，到期稳定；Off 立即终态
struct KitH { ctx: egui::Context, t: f64 }
impl KitH {
    fn new(policy: orditex_gui::ui::motion::Policy) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        orditex_gui::ui::motion::install_policy(&ctx, policy);
        Self { ctx, t: 0.0 }
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 120.0))), time: Some(self.t), predicted_dt: DT as f32, events, focused: true, ..Default::default() };
        let out = self.ctx.run(raw, |ctx| {
            egui::Area::new(egui::Id::new("kit_motion_area")).fade_in(false).fixed_pos(Pos2::new(20.0, 20.0)).show(ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(120.0, 30.0));
                let _ = orditex_gui::ui::kit::button(ui, rect, orditex_gui::ui::kit::Button { id: egui::Id::new("motion_btn"), label: "保存", kind: orditex_gui::ui::kit::ButtonKind::Secondary, on: theme::surface(), enabled: true, busy: None, a11y: "保存", font: egui::FontId::new(13.0, egui::FontFamily::Proportional) });
            });
        });
        self.t += DT;
        out
    }
    fn fill(&mut self, events: Vec<Event>) -> egui::Color32 {
        let out = self.frame(events);
        rect_fills(&out).into_iter().find(|(r, _)| (r.width() - 120.0).abs() < 0.5 && (r.height() - 30.0).abs() < 0.5).map(|(_, c)| c).expect("kit button rect fill")
    }
}
#[test]
fn kit_button_hover_and_pressed_colors_tween_over_tick_and_off_is_immediate() {
    use orditex_gui::ui::kit;
    use orditex_gui::ui::motion::Policy;
    let rest = theme::surface_2();
    let hover = kit::tint(rest, kit::State::Hover);
    let pressed = kit::tint(rest, kit::State::Pressed);
    assert_ne!(rest, hover); assert_ne!(hover, pressed);
    let p = Pos2::new(80.0, 35.0);
    let mut h = KitH::new(Policy::Gentle);
    let _ = h.frame(Vec::new());
    assert_eq!(h.fill(Vec::new()), rest, "静止=surface_2");
    // 指针移入这一帧开始过渡：输出仍是起点色，不瞬间跳到 hover。
    assert_eq!(h.fill(vec![Event::PointerMoved(p)]), rest, "hover 首帧从 rest 起步");
    let mid = h.fill(Vec::new());
    assert!(mid != rest && mid != hover, "中途应是二者之间的墨色：rest={rest:?} mid={mid:?} hover={hover:?}");
    for _ in 0..6 { let _ = h.frame(Vec::new()); }
    assert_eq!(h.fill(Vec::new()), hover, "约 90ms 后稳定在 hover 目标（7% 墨）");
    // 按下：中途渐变到 13%，不位移不缩放。
    assert_eq!(h.fill(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]), hover, "pressed 首帧从 hover 起步");
    let pm = h.fill(Vec::new());
    assert!(pm != hover && pm != pressed, "pressed 中途应介于 hover/13% 之间");
    for _ in 0..6 { let _ = h.frame(Vec::new()); }
    assert_eq!(h.fill(Vec::new()), pressed, "到期稳定在 pressed 13% 墨");
    // Off：同一帧直接到终态，不产生中间色。
    let mut off = KitH::new(Policy::Off);
    let _ = off.frame(Vec::new());
    assert_eq!(off.fill(Vec::new()), rest);
    assert_eq!(off.fill(vec![Event::PointerMoved(p)]), hover, "Off 指针移入同帧即 hover 终色");
    assert_eq!(off.fill(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]), pressed, "Off pressed 同帧终色");
}

// ============================================================ 2. L5 toast：160ms 自下 +6→0 淡入；模型/关闭逻辑即时，到期位置稳定
#[test]
fn toast_enters_with_six_point_settle_and_is_immediately_in_model() {
    use orditex_gui::ui::motion::Policy;
    use orditex_gui::ui::toast::Toast;
    let mut h = H::new_editing();
    h.app.motion_override = Some(Policy::Gentle);
    let _ = h.idle();
    h.app.toasts.push(Toast::info("已保存回执", h.t));
    assert_eq!(h.app.toasts.len(), 1, "模型首帧即存在，不等动画");
    let born = h.t;
    // alpha=0 的纯首帧 egui 不发形状；从第一个可见帧起必须仍在向上收敛，不能一步到位。
    let mut seen: Vec<Pos2> = Vec::new();
    for _ in 0..7 {
        let o = h.idle();
        if let Some(p) = text_pos(&o, "已保存回执").into_iter().next() { seen.push(p); }
    }
    assert!(!seen.is_empty(), "160ms 内应出现可见回执文字");
    let first_y = seen[0].y;
    for w in seen.windows(2) { assert!(w[1].y <= w[0].y + 0.001, "入场只向上收敛不振荡：{}→{}", w[0].y, w[1].y); }
    h.t = born + 0.25;
    let o1 = h.idle();
    let p1 = text_pos(&o1, "已保存回执")[0];
    h.t = born + 0.5;
    let o2 = h.idle();
    let p2 = text_pos(&o2, "已保存回执")[0];
    assert_eq!(p1, p2, "截止后位置稳定");
    let rise = first_y - p1.y;
    assert!(rise > 0.2 && rise <= 6.01, "首可见帧到终态应自下而上收敛且总位移≤6pt，实测剩余上浮 {rise}；seen={seen:?} final={p1:?}");
    assert_eq!(h.app.toasts.len(), 1, "动画不提前销毁/复制回执");
}

// ============================================================ 3. L3 侧栏右键：120ms ≤4pt 落位；命中始终最终矩形；Esc 同帧关逻辑
#[test]
fn sidebar_menu_slides_in_but_hits_final_rect_and_escape_closes_immediately() {
    use orditex_gui::ui::motion::Policy;
    use orditex_gui::sidebar::actions;
    let dir = root("motion-menu");
    std::fs::write(dir.join("章.md"), "# 章\n").unwrap();
    let p = Project::create(&dir, "动效工程").unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    h.app.motion_override = Some(Policy::Gentle);
    let _ = h.idle();
    let row = h.app.sidebar.rows.iter().find(|r| r.key == "章.md").cloned().expect("章行");
    let at = Pos2::new(240.0, 180.0);
    actions::open_menu(&mut h.app, &row, at);
    let mut hits0: Option<Rect> = None;
    let mut seen: Vec<f32> = Vec::new();
    for _ in 0..7 {
        let o = h.idle();
        let hr = h.app.sidebar.menu_hits.expect("每帧都登记同一最终菜单矩形");
        match hits0 { None => hits0 = Some(hr), Some(prev) => assert_eq!(hr, prev, "入场中命中矩形不随视觉偏移移动") }
        if let Some(p) = text_pos(&o, "重命名").into_iter().next() { seen.push(p.y); }
    }
    let hits1 = hits0.expect("菜单矩形");
    assert!(!seen.is_empty(), "120ms 内应看到菜单文字渐显");
    for w in seen.windows(2) { assert!(w[1] <= w[0] + 0.001, "菜单只应向上落位不振荡：{}→{}", w[0], w[1]); }
    for _ in 0..6 { let _ = h.idle(); }
    let final_out = h.idle();
    let final_y = text_pos(&final_out, "重命名")[0].y;
    assert!(hits1.contains(Pos2::new(at.x + 10.0, at.y + 4.0 + orditex_gui::sidebar::actions::MENU_ROW_H * 0.5)), "最终命中矩形应在点击位置展开");
    let total = seen[0] - final_y;
    assert!(total > 0.2 && total <= 4.01, "首可见帧到终态落位应 ≤4pt，实测剩余 {total}；seen={seen:?} final={final_y}");
    assert_eq!(h.app.sidebar.menu_hits, Some(hits1), "终态仍同一最终矩形");
    // Esc 同帧关逻辑：key_pressed 的那帧还没 settle 就把 menu 清空，下一帧不残留菜单 Area/可交互层。
    let _ = h.frame(vec![h.key_ev(Key::Escape, true, Modifiers::NONE)]);
    assert!(h.app.sidebar.menu.is_none(), "Esc 立即清菜单模型，不等动画");
    let _ = h.idle();
    assert!(text_pos(&h.frame(Vec::new()), "重命名").is_empty(), "关闭后下一帧无菜单文字残留");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. L4 新建工程：220ms 淡入；中间不透明度介于两端；命中/字段位置首帧即最终，取消同帧
#[test]
fn new_project_dialog_fades_in_without_moving_hits_or_delaying_close() {
    use orditex_gui::ui::motion::Policy;
    let mut h = H::new_editing();
    h.app.motion_override = Some(Policy::Gentle);
    let _ = h.idle();
    // 批 A：产品新建工程改为原生选择器；这里直接打开保留的自绘组件，仅继续验证 L4 淡入动效能力。
    h.app.open_new_project_dialog();
    let _ = h.idle();
    let o0 = h.idle();
    let hits0 = h.app.new_project_dlg.hits.panel;
    assert!(hits0.width() > 0.0);
    // 用纸面 RectShape 的 alpha 观察淡入（egui set_opacity 会乘到填充色 alpha）。
    let paper_alpha = |out: &FullOutput| -> u8 {
        rect_fills(out).into_iter().filter(|(r, _)| (r.width() - hits0.width()).abs() < 1.5 && (r.height() - hits0.height()).abs() < 1.5 && (r.center().x - hits0.center().x).abs() < 2.0).map(|(_, c)| c.a()).max().unwrap_or(0)
    };
    let a0 = paper_alpha(&o0);
    assert!(a0 < 255, "首帧纸面不应直接满不透明：{a0}");
    let o1 = h.idle();
    let a1 = paper_alpha(&o1);
    assert!(a1 > a0 && a1 < 255, "中间帧 alpha 应递增且未到终值：{a0}→{a1}");
    assert_eq!(h.app.new_project_dlg.hits.panel, hits0, "淡入期间面板命中/字段位置不移动");
    for _ in 0..12 { let _ = h.idle(); }
    let of = h.idle();
    assert_eq!(paper_alpha(&of), 255, "约 220ms 后到达满不透明");
    assert_eq!(h.app.new_project_dlg.hits.panel, hits0, "终态同一矩形");
    // Esc 关闭同帧清逻辑；下一帧无对话框文字/无名输入。
    let _ = h.frame(vec![h.key_ev(Key::Escape, true, Modifiers::NONE)]);
    assert!(!h.app.new_project_dlg.open, "Esc 同帧关闭，不等待淡出");
    let _ = h.idle();
    assert!(painted(&h.idle()).find("选择文件夹…").is_none(), "关闭后无对话框残留");
}

// ============================================================ 5. 策略默认/配置三档 serde 兼容；new_for_test 默认 Off；显式 Gentle 才播；prefs 即时刷新
#[test]
fn config_motion_pref_serde_compat_and_default_policy_and_override() {
    use orditex_gui::config::{Config, MotionPref};
    use orditex_gui::ui::motion::{self, Policy};
    let old: Config = serde_json::from_str("{\"zoom\":1.0}").expect("旧配置缺 motion 应可读");
    assert_eq!(old.motion, MotionPref::System, "旧配置默认跟随系统");
    let mut c = Config::default();
    assert_eq!(c.motion, MotionPref::System);
    for (pref, wire) in [(MotionPref::System, "\"system\""), (MotionPref::Gentle, "\"gentle\""), (MotionPref::Off, "\"off\"")] {
        c.motion = pref;
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains(&format!("\"motion\":{wire}")), "wire 名固定：{j}");
        let back: Config = serde_json::from_str(&j).unwrap();
        assert_eq!(back.motion, pref, "三档可往返");
    }
    // new_for_test：即使配置是 Gentle/System，默认运行策略仍 Off，旧无头测试全部稳定。
    let mut h = H::new_editing();
    h.app.config.motion = MotionPref::Gentle;
    let _ = h.idle();
    assert_eq!(motion::policy(&h.ctx), Policy::Off, "new_for_test 默认 Off");
    // 显式开 motion 后同一帧时间下进入动画确实处于起点而非终值。
    h.app.motion_override = Some(Policy::Gentle);
    let _ = h.idle();
    assert_eq!(motion::policy(&h.ctx), Policy::Gentle, "测试显式开轻柔");
    h.app.toasts.push(orditex_gui::ui::toast::Toast::info("回执B", h.t));
    let o = h.idle();
    assert_eq!(h.app.toasts.len(), 1, "回执模型首帧即存在");
    let _ = h.idle();
    let mut shown = false;
    for _ in 0..8 { let out = h.idle(); if text_pos(&out, "回执B").len() == 1 { shown = true; break; } }
    assert!(shown, "Gentle 下回执在入场过程中可见");
    h.app.motion_override = Some(Policy::Off);
    let _ = h.idle();
    assert_eq!(motion::policy(&h.ctx), Policy::Off);
    // 系统关闭 → 即时终态（纯策略解析）。
    assert_eq!(motion::resolve(MotionPref::System, false, false, false), Policy::Off);
    assert_eq!(motion::resolve(MotionPref::Gentle, true, false, true), Policy::Off);
    assert_eq!(motion::resolve(MotionPref::Gentle, false, true, true), Policy::Off);
}


// ============================================================ 6. 设置页三档可见、双语、kit 风格页面不破版；配置切换即时刷新策略（生产 runtime 路径）
#[test]
fn prefs_exposes_three_motion_modes_in_both_languages_and_runtime_refreshes_immediately() {
    use orditex_gui::config::MotionPref;
    use orditex_gui::ui::motion::{self, Policy};
    let mut h = H::new_editing();
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 2u8));
    h.app.prefs_open = true;
    h.app.config.motion = MotionPref::Off;
    h.app.motion_runtime = true;
    h.app.motion_override = None;
    let out = h.settle(3);
    let zh = painted(&out);
    for want in ["界面动效", "跟随系统", "轻柔", "关闭"] { assert!(zh.contains(want), "中文设置缺「{want}」"); }
    assert_eq!(motion::policy(&h.ctx), Policy::Off, "runtime 关闭档立即 Off");
    // 生产入口按配置切档：立刻 Gentle；切回 Off 立刻 Off（无需重启）。
    motion::refresh(&h.ctx, MotionPref::Gentle);
    assert_eq!(motion::policy(&h.ctx), Policy::Gentle);
    h.app.config.motion = MotionPref::Gentle; // 对应设置页点击后写入 app.config 并 refresh：下一帧 runtime 仍 Gentle（不依赖本机系统开关）
    let out = h.idle();
    assert_eq!(motion::policy(&h.ctx), Policy::Gentle, "runtime 下持续保持 Gentle");
    h.app.config.motion = MotionPref::Off;
    motion::refresh(&h.ctx, MotionPref::Off);
    assert_eq!(motion::policy(&h.ctx), Policy::Off);
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out = h.idle();
    let en = painted(&out);
    for want in ["Motion", "Follow Windows", "Gentle", "Off"] { assert!(en.contains(want), "English prefs missing {want}"); }
    for want in ["界面动效", "跟随系统"] { assert!(!en.contains(want), "English prefs leaked Chinese {want}"); }
    let _ = out;
}
