//! 批 C 仍保留的产品级验收：欢迎态隐藏视图切换、纸墨 toast 真实 galley 换行、矢量圆头关闭 ×（新建工程回归见 product_newproject_r2）。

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

impl H {
    fn right_click_at(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
    }
}


// ============================================================ 2. 欢迎态隐藏顶栏「正文|卡片」且不占位；进入真实文档恢复

#[test]
fn welcome_after_closing_last_project_tab_hides_view_switch_and_restores_drag_region() {
    use eframe::egui::ViewportCommand;
    use orditex_gui::sidebar::Mode;
    use orditex_gui::templates::TemplateKind;
    let base = root("c-welcome-titlebar");
    let dir = base.join("工程.orditex"); std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("正文.md"), "# 正文\n").unwrap();
    let _ = Project::create(&dir, "工程").unwrap();
    let mut h = H::new();
    h.app.native_dialog_test = Some((orditex_gui::dialog::Kind::OpenProjectFolder { zh: true }, Some(dir.clone())));
    h.app.open_project_prompt(&h.ctx);
    let _ = h.settle(5);
    assert!(h.app.project.is_some() && h.app.sidebar.mode() == Mode::Binder);
    assert!(h.app.view_switch_hits.editor.width() > 0.0 && h.app.view_switch_hits.cards.width() > 0.0, "打开工程真实文档后应显示正文|卡片");
    let top_area = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, theme::TITLE_BAR_H));
    let before = texts_in(&h.idle(), top_area).join("|");
    assert!(before.contains("正文") && before.contains("卡片"), "编辑态顶栏应有切换：{before}");
    // 关闭最后一个（干净、已保存）标签 → 退回欢迎占位。
    h.app.close_active();
    let out = h.settle(4);
    assert!(h.app.project.is_some(), "关闭标签不必丢工程上下文");
    assert!(h.app.docs.len() == 1 && h.app.doc().show_welcome && h.app.doc().buffer.len_bytes() == 0 && h.app.doc().path.is_none(), "最后标签关闭后是空白欢迎起页");
    let sw = h.app.view_switch_hits.clone();
    assert_eq!((sw.editor, sw.cards, sw.outline), (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING), "欢迎态 app.view_switch_hits 必须清零不占位");
    let top = texts_in(&out, top_area).join("|");
    assert!(!top.contains("正文") && !top.contains("卡片") && !top.contains("Editor") && !top.contains("Corkboard"), "欢迎态顶栏实际输出不得含正文/卡片：{top}");
    // 原切换托盘所在的中部整段恢复为标题栏拖动区：按下即触发一次 Windows 原生移动（不再发 StartDrag）。
    let p = Pos2::new(640.0, 18.0);
    let before_native = h.app.native_move_calls.len();
    let _ = h.frame(vec![Event::PointerMoved(p)]);
    let out_press = h.frame(vec![h.button(p, true)]);
    let cmds: Vec<ViewportCommand> = out_press.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert_eq!(h.app.native_move_calls.len(), before_native + 1, "欢迎态标题栏中间整段应恢复可拖动：{:?}", h.app.native_move_calls);
    assert!(!cmds.iter().any(|c| matches!(c, ViewportCommand::StartDrag)));
    let _ = h.frame(vec![h.button(p, false)]);
    let _ = h.settle(3);
    // 新建真实文本后恢复切换。
    h.app.new_doc_from_template(TemplateKind::Blank);
    let out2 = h.settle(4);
    assert!(!h.app.doc().show_welcome && h.app.project.is_some(), "new template: show_welcome={} buffer={} project={} docs={} path={:?}", h.app.doc().show_welcome, h.app.doc().buffer.len_bytes(), h.app.project.is_some(), h.app.docs.len(), h.app.doc().path);
    assert!(h.app.view_switch_hits.editor.width() > 0.0 && h.app.view_switch_hits.cards.width() > 0.0, "新建文档后正文|卡片应恢复：show_welcome={} len={} project={} hits={:?} runtime={}", h.app.doc().show_welcome, h.app.doc().buffer.len_bytes(), h.app.project.is_some(), h.app.view_switch_hits, h.app.motion_runtime);
    let top2 = texts_in(&out2, top_area).join("|");
    assert!(top2.contains("正文") && top2.contains("卡片"), "恢复后顶栏实际输出：{top2}");
    // 再次关掉真实文本回到欢迎，然后走真实文件打开路由 → 同样恢复。
    h.app.close_active(); let _ = h.settle(4);
    assert!(h.app.doc().show_welcome && h.app.view_switch_hits.editor == Rect::NOTHING);
    let outside = base.join("独立.md"); std::fs::write(&outside, "# 独立\n").unwrap();
    let _ = outside;
    h.app.open_file_at(dir.join("正文.md")); let out3 = h.settle(4);
    assert!(!h.app.doc().show_welcome && h.app.view_switch_hits.editor.width() > 0.0, "open existing real doc: welcome={} buffer={} project={} docs={} active={} hits={:?} path={:?}", h.app.doc().show_welcome, h.app.doc().buffer.len_bytes(), h.app.project.is_some(), h.app.docs.len(), h.app.active, h.app.view_switch_hits, h.app.doc().path);
    let top3 = texts_in(&out3, top_area).join("|");
    assert!(top3.contains("正文") && top3.contains("卡片"), "打开真实文档后恢复顶栏：{top3}");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 4. Toast 纸墨色 + 真实 galley 宽高换行不裁字；close 区不叠字且可关

fn luminance(c: egui::Color32) -> f32 {
    fn ch(v: u8) -> f32 { let s = v as f32 / 255.0; if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) } }
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}
fn contrast(a: egui::Color32, b: egui::Color32) -> f32 { let (x, y) = (luminance(a), luminance(b)); (x.max(y) + 0.05) / (x.min(y) + 0.05) }

#[test]
fn toast_theme_paper_ink_colors_real_galley_wrap_all_text_and_close_hit_never_overlaps() {
    use orditex_gui::ui::toast::{self, Toast};
    let ec = toast::toast_colors(true);
    let ic = toast::toast_colors(false);
    assert_eq!(ec.bg, theme::paper(), "错误态用暖纸底（theme API）");
    assert_eq!(ec.border, theme::alert()); assert_eq!(ec.bar, Some(theme::alert())); assert_eq!(ec.icon, Some(theme::alert()));
    assert_eq!(ec.text, theme::ink());
    assert_ne!(ec.bg, theme::danger_soft(), "不再整块深红 danger_soft 底");
    assert_ne!(ec.text, egui::Color32::WHITE, "不再白字");
    let cr = contrast(ec.text, ec.bg); assert!(cr >= 7.0, "正文 ink/paper 对比应高：{cr}");
    let cr_alert = contrast(ec.border, ec.bg); assert!(cr_alert >= 1.8, "alert 细边/图标可辨但不刺眼：{cr_alert}");
    assert_eq!(ic.bg, theme::surface_2()); assert_eq!(ic.text, theme::ink()); assert_eq!(ic.border, theme::line_soft()); assert_eq!(ic.bar, None);
    assert!(contrast(ic.text, ic.bg) >= 7.0);
    assert_eq!(ec.close, theme::ink_dim()); assert_eq!(ec.close_hover, theme::ink());
    let mut h = H::new_editing();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));
    let bottom = 800.0 - theme::STATUS_H - 12.0;
    // 短消息：单行完整自然宽，矩形随实际字体宽度（非 char*7.2），close 区不覆盖文字。
    let short = "已保存回执";
    let sl = toast::layout_toast(&h.ctx, short, false, screen, bottom);
    assert_eq!(sl.galley.text(), short);
    assert_eq!(sl.galley.rows.len(), 1);
    assert!(sl.rect.contains_rect(Rect::from_min_size(sl.text_pos, sl.galley.size())));
    assert!(sl.text_pos.x + sl.galley.size().x <= sl.close_hit.left() - 4.0, "短消息文字与 close 命中留白");
    // 用户提到的中文长文案：绝不能裁字/越出 rect；单行放不下应换行高度自适应。
    let zh = "没有选择保存位置，已取消关闭工程。请重新选择工程保存位置后再试，或在首选项里把启动行为改为欢迎页；已有工程和原稿没有被修改。没有选择保存位置，已取消关闭工程。请重新选择工程保存位置后再试，或在首选项里把启动行为改为欢迎页；已有工程和原稿没有被修改。";
    let natural = h.ctx.fonts(|f| f.layout_no_wrap(zh.to_string(), toast::toast_font(), ec.text)).size().x;
    assert!(natural > 1280.0 - 80.0 - 80.0, "此消息专门超过单行可用宽：{natural}");
    let lay = toast::layout_toast(&h.ctx, zh, true, screen, bottom);
    assert_eq!(lay.galley.text(), zh, "galley 必须保留完整中文消息");
    assert!(lay.galley.rows.len() > 1, "超宽消息应实际换行为多行，rows={}", lay.galley.rows.len());
    assert!(lay.rect.width() <= screen.width() - 80.0 + 0.01, "宽度不超过可用最大宽 screen-80：{}", lay.rect.width());
    let glyphs: usize = lay.galley.rows.iter().map(|r| r.glyphs.len()).sum();
    assert!(glyphs >= zh.chars().count(), "所有字符都应实际排版为字形：{glyphs} vs {}", zh.chars().count());
    let text_rect = Rect::from_min_size(lay.text_pos, lay.galley.size());
    assert!(lay.rect.contains_rect(text_rect), "多行文字矩形必须完全在 toast 内：text={text_rect:?} rect={:?}", lay.rect);
    assert!(lay.text_pos.x + lay.galley.size().x <= lay.close_hit.left() - 4.0, "多行文字右侧仍在 close 命中之外：text_right={} close_left={}", lay.text_pos.x + lay.galley.size().x, lay.close_hit.left());
    assert!(lay.close_hit.width() == 18.0 && lay.close_hit.height() == 18.0 && lay.rect.contains_rect(lay.close_hit), "close 命中 18×18 留在最终矩形内且靠右");
    assert!(lay.rect.height() > toast::TOAST_MIN_H, "多行高度自适应大于单行最小高：{}", lay.rect.height());
    // 实际绘制：输出含完整 galley 文本；错误绘制 Rect 底色 paper + alert 1px 边/3px 条；没有 danger_soft 大底/白字。
    h.app.motion_override = Some(orditex_gui::ui::motion::Policy::Off);
    let _ = h.idle();
    h.app.toasts.clear();
    h.app.toasts.push(Toast::error(zh, h.t));
    let out = h.settle(12);
    let mut gtexts = Vec::new(); let mut rects = Vec::new();
    fn walk(s: &egui::Shape, texts: &mut Vec<String>, rects: &mut Vec<egui::epaint::RectShape>) {
        match s {
            egui::Shape::Text(t) => texts.push(t.galley.text().to_string()),
            egui::Shape::Rect(r) => rects.push(r.clone()),
            egui::Shape::Vec(v) => for x in v { walk(x, texts, rects); },
            _ => {}
        }
    }
    for c in &out.shapes { walk(&c.shape, &mut gtexts, &mut rects); }
    assert!(gtexts.iter().any(|t| t == zh), "实际输出应画出完整中文长文案 galley：toasts={} lens={:?} want={} got={:?}", h.app.toasts.len(), gtexts.iter().map(|t| t.chars().count()).collect::<Vec<_>>(), zh.chars().count(), gtexts);
    assert!(!gtexts.iter().any(|t| t.trim() == "×" || t.contains('✕')), "toast 关闭键不用字体 ×/✕");
    let bg = rects.iter().find(|r| (r.fill == theme::paper() || r.fill == theme::surface_2()) && (r.rect.width() - lay.rect.width()).abs() < 1.0 && r.rect.height() >= lay.rect.height() - 0.5).expect("应找到 toast 纸底 Rect");
    assert_eq!(bg.fill, theme::paper());
    let border = rects.iter().find(|r| r.stroke.color == theme::alert() && (r.stroke.width - 1.0).abs() < 0.01 && (r.rect.width() - lay.rect.width()).abs() < 1.0 && r.rect.height() >= lay.rect.height() - 0.5).expect("应有同尺寸 1px alert 细边 RectShape");
    assert_eq!(border.stroke.color, theme::alert()); assert_eq!(border.fill, egui::Color32::TRANSPARENT);
    assert!(rects.iter().any(|r| r.fill == theme::alert() && (r.rect.width() - 3.0).abs() < 0.01), "左缘 3px alert 竖条");
    assert!(!rects.iter().any(|r| r.fill == theme::danger_soft() && r.rect.width() > 100.0), "不得有整块 danger_soft 深红底");
    // 信息态保持 surface_2 + ink；close 可真实点击立即移除（命中最终矩形）。
    h.app.toasts.clear(); h.app.toasts.push(Toast::info("信息回执", h.t));
    let out = h.settle(12);
    let il = toast::layout_toast(&h.ctx, "信息回执", false, screen, bottom);
    let info_bg = { let mut rs = Vec::new(); let mut ts = Vec::new(); for c in &out.shapes { fn w(s:&egui::Shape,rs:&mut Vec<egui::epaint::RectShape>,ts:&mut Vec<String>){match s{egui::Shape::Rect(r)=>rs.push(r.clone()),egui::Shape::Text(t)=>ts.push(t.galley.text().to_string()),egui::Shape::Vec(v)=>for x in v{w(x,rs,ts)},_=>{}}} w(&c.shape,&mut rs,&mut ts); } rs };
    assert!(info_bg.iter().any(|r| r.fill == theme::surface_2() && (r.rect.width() - il.rect.width()).abs() < 1.0), "信息 toast surface_2 底");
    let _ = h.click_at(il.close_hit.center());
    assert!(h.app.toasts.is_empty(), "点矢量 close 命中应即时移除信息 toast");
    // 至多4条 + 过期即时仍保持：5条只画最新4；已过期在 draw 立即 retain 掉。
    h.app.toasts.clear();
    for k in 0..5 { h.app.toasts.push(Toast::info(format!("批量回执 {k}"), h.t)); }
    let out = h.settle(12);
    let mut all = Vec::new(); for c in &out.shapes { fn wt(s:&egui::Shape,v:&mut Vec<String>){match s{egui::Shape::Text(t)=>v.push(t.galley.text().to_string()),egui::Shape::Vec(x)=>for y in x{wt(y,v)},_=>{}}} wt(&c.shape,&mut all); }
    assert!(all.iter().any(|t| t.contains("批量回执 4")) && all.iter().any(|t| t.contains("批量回执 1")) && !all.iter().any(|t| t.contains("批量回执 0")), "最多显示最新4条：{all:?}");
    h.app.toasts.push(Toast { text: "过期".into(), until: h.t - 1.0, error: false, born: h.t - 10.0 });
    let _ = h.idle(); assert!(h.app.toasts.iter().all(|t| t.text != "过期"), "过期即时清除");
}
// ============================================================ 5. 标签关闭键：hover 自绘圆头矢量 ×（两条对称对角线段+圆帽），非字体 ✕；dirty dot/命中/行为保留

#[test]
fn tab_close_hover_is_round_capped_vector_x_and_dirty_dot_and_close_behavior_stay() {
    use orditex_gui::ui::kit;
    // 纯几何：两条等长、中心对称、对角交叉的线段。
    let center = Pos2::new(100.0, 50.0); let half = 4.4_f32;
    let segs = kit::close_x_segments(center, half);
    for (a, b) in segs { assert!((a.to_vec2() - b.to_vec2()).length() > 0.0); assert!(((a + (b - a) * 0.5) - center).length() < 0.001, "每条线段中点=中心"); assert!((((b - a).length()) - half * 2.0 * 2.0_f32.sqrt()).abs() < 0.001); }
    assert!(((segs[0].0.x - center.x) - (center.x - segs[1].0.x)).abs() < 0.001 && ((segs[0].0.y - center.y) - (segs[1].0.y - center.y)).abs() < 0.001, "端点坐标关于中心对称");
    let mut h = H::new_editing();
    h.app.doc_mut().dirty = true;
    let _ = h.settle(4);
    let mark = h.ctx.read_response(egui::Id::new(("tabclose", 0))).expect("tab close 交互矩形应存在").rect;
    assert_eq!(mark.size(), Vec2::new(16.0, 16.0), "命中区保持 16×16 原位");
    // 指针移开：脏稿未 hover → 中心仍是 2.5pt 莫兰迪小圆点，无 ×。
    let away = Pos2::new(8.0, 500.0);
    let out_dirty = h.frame(vec![Event::PointerMoved(away)]);
    let mut dirty_dots = 0;
    fn walk_dirty(s: &egui::Shape, c: Pos2, dots: &mut usize) {
        match s {
            egui::Shape::Circle(ci) => { if (ci.center - c).length() < 0.01 && (ci.radius - 2.5).abs() < 0.01 && ci.fill == theme::morandi(0) { *dots += 1; } }
            egui::Shape::Vec(v) => for x in v { walk_dirty(x, c, dots); },
            _ => {}
        }
    }
    for c in &out_dirty.shapes { walk_dirty(&c.shape, mark.center(), &mut dirty_dots); }
    assert_eq!(dirty_dots, 1, "脏稿未 hover 小圆点逻辑保留（半径2.5，莫兰迪色）");
    // hover：出现矢量 ×；整个输出不含字体 ✕/✖ 字形。
    let out = h.frame(vec![Event::PointerMoved(mark.center())]);
    let mut lines: Vec<([Pos2; 2], egui::Color32, f32)> = Vec::new();
    let mut caps: Vec<(Pos2, f32, egui::Color32)> = Vec::new();
    let mut wash = 0;
    let mut glyph_x = Vec::new();
    fn walk_hover(s: &egui::Shape, c: Pos2, lines: &mut Vec<([Pos2; 2], egui::Color32, f32)>, caps: &mut Vec<(Pos2, f32, egui::Color32)>, wash: &mut usize, glyphs: &mut Vec<String>) {
        match s {
            egui::Shape::LineSegment { points, stroke } => { if ((points[0] + (points[1] - points[0]) * 0.5) - c).length() < 12.0 && (stroke.width - 1.4).abs() < 0.01 { let sc = match stroke.color { egui::epaint::ColorMode::Solid(c) => c, _ => egui::Color32::TRANSPARENT }; lines.push((*points, sc, stroke.width)); } }
            egui::Shape::Circle(ci) => {
                if ci.fill == theme::hover() && (ci.radius - 8.0).abs() < 0.01 && (ci.center - c).length() < 0.01 { *wash += 1; }
                if ci.fill == theme::ink_dim() && (ci.radius - 0.7).abs() < 0.02 && (ci.center - c).length() <= 4.5 * 2.0_f32.sqrt() + 0.05 { caps.push((ci.center, ci.radius, ci.fill)); }
            }
            egui::Shape::Text(t) => glyphs.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => for x in v { walk_hover(x, c, lines, caps, wash, glyphs); },
            _ => {}
        }
    }
    for c in &out.shapes { walk_hover(&c.shape, mark.center(), &mut lines, &mut caps, &mut wash, &mut glyph_x); }
    assert!(glyph_x.iter().all(|t| !t.contains('✕') && !t.contains('✖') && !t.contains('×')), "hover 关闭键不再输出任何字体缺字/乘号字形：{glyph_x:?}");
    assert_eq!(lines.len(), 2, "应恰有两条对角矢量线段，实际 {:?}", lines);
    assert_eq!(wash, 1, "hover 淡墨圆底存在且居中");
    let mut mids = Vec::new();
    for ([a, b], color, width) in &lines {
        assert!((((*b - *a).length()) - 4.4 * 2.0 * 2.0_f32.sqrt()).abs() < 0.02, "半边长约4.4pt");
        assert_eq!(*color, theme::ink_dim(), "hover × 用 ink_dim");
        assert!((*width - 1.4).abs() < 0.02, "线宽约1.4pt");
        let mid = *a + (*b - *a) * 0.5; assert!((mid - mark.center()).length() < 0.02, "两条线居中于关闭键 mark_draw"); mids.push(mid);
        for p in [a, b] { assert!(Rect::from_center_size(mark.center(), Vec2::splat(10.0)).contains(*p), "端点 ±4.4pt 对称在 mark 内：{p:?}"); }
    }
    assert!(((mids[0] - mids[1]).length()) < 0.001);
    // 圆头：每条线两端各有半径=线宽一半(0.7)的圆帽，共4个，颜色同 ink_dim。
    assert_eq!(caps.len(), 4, "两条线四个圆头端点：{caps:?}");
    for p in [lines[0].0[0], lines[0].0[1], lines[1].0[0], lines[1].0[1]] { assert!(caps.iter().any(|(c, _, _)| (*c - p).length() < 0.02), "端点 {p:?} 应有圆帽"); }
    // 命中/关闭行为不变：变干净后真实点击同一 mark → 最后标签关闭回欢迎占位。
    h.app.doc_mut().dirty = false;
    let _ = h.settle(3);
    let mark2 = h.ctx.read_response(egui::Id::new(("tabclose", 0))).unwrap().rect;
    assert_eq!(mark, mark2, "静态命中区不漂移");
    let _ = h.click_at(mark2.center());
    let _ = h.settle(4);
    assert!(h.app.doc().show_welcome, "点关闭 × 仍真实关闭标签（回欢迎占位）");
    // 其余走 kit 图标幽灵的浮层关闭（如设置）统一矢量：实际输出不出现字体 ×。
    let mut p = H::new_editing(); p.app.prefs_open = true; let out_p = p.settle(4);
    let ptext = painted(&out_p);
    assert!(!ptext.lines().any(|l| l.trim() == "×" || l.contains('✕')), "设置/浮层关闭键统一走矢量，不再有字体 ×");
    assert!(ptext.contains("设置") || ptext.contains("Settings"));
}