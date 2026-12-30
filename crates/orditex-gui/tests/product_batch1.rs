//! 产品批一无头验收：标题栏拖拽/双击、极简欢迎页与隐藏家具、启动模式配置、新建/空工程后直接空白编辑并可 Ctrl+S。

use std::path::PathBuf;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{KeyOwner, OrditexApp};
use orditex_gui::config::{Config, StartupMode};
use orditex_gui::i18n::Lang;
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
// ============================================================ A. 标题栏空白区：原地单击/双击不进原生移动；拖超阈值发一次 StartDrag；双击最大化/还原
#[test]
fn titlebar_blank_press_emits_startdrag_and_double_click_still_toggles_maximize() {
    let mut h = H::new_editing();
    let p = Pos2::new(700.0, 18.0);
    let _ = h.frame(vec![Event::PointerMoved(p)]);
    let out = h.frame(vec![h.button(p, true)]);
    assert!(!has_cmd(&out, |c| matches!(c, ViewportCommand::StartDrag | ViewportCommand::Maximized(_))), "按下沿不启动移动也不改最大化");
    assert!(h.app.titlebar_press_origin.is_some(), "记录按下起点等待判断拖动意图");
    let out_up = h.frame(vec![h.button(p, false)]);
    assert!(!has_cmd(&out_up, |c| matches!(c, ViewportCommand::StartDrag | ViewportCommand::Maximized(_))), "原地单击不发 StartDrag/最大化");
    assert!(h.app.titlebar_press_origin.is_none());
    h.settle(40);

    // 按下后移动超过阈值：恰好一次 StartDrag，不重复、不最大化；松手清理，下次按下可再拖。
    let _ = h.frame(vec![Event::PointerMoved(p)]);
    let _ = h.frame(vec![h.button(p, true)]);
    let mut drag_cmds = 0;
    for dx in [3.0, 9.0, 20.0, 40.0] {
        let out = h.frame(vec![Event::PointerMoved(p + Vec2::new(dx, 2.0))]);
        assert!(!has_cmd(&out, |c| matches!(c, ViewportCommand::Maximized(_))));
        if has_cmd(&out, |c| matches!(c, ViewportCommand::StartDrag)) { drag_cmds += 1; }
    }
    let out_idle = h.idle();
    if has_cmd(&out_idle, |c| matches!(c, ViewportCommand::StartDrag)) { drag_cmds += 1; }
    assert_eq!(drag_cmds, 1, "一次按住拖动只发一次 StartDrag");
    let _ = h.frame(vec![h.button(p, false)]);
    assert!(h.app.titlebar_press_origin.is_none() && !h.app.suppress_drag_until_release, "松手后拖动状态清干净");

    let mut d = H::new_editing();
    assert!(!d.app.maximized);
    let mut all_cmds: Vec<ViewportCommand> = Vec::new();
    for _ in 0..2 {
        all_cmds.extend(d.frame(vec![Event::PointerMoved(p)]).viewport_output.values().flat_map(|v| v.commands.clone()));
        all_cmds.extend(d.frame(vec![d.button(p, true)]).viewport_output.values().flat_map(|v| v.commands.clone()));
        all_cmds.extend(d.frame(vec![d.button(p, false)]).viewport_output.values().flat_map(|v| v.commands.clone()));
    }
    assert!(d.app.maximized, "空白区双击应切换最大化状态");
    assert_eq!(all_cmds.iter().filter(|c| matches!(c, ViewportCommand::StartDrag)).count(), 0, "双击绝不触发 StartDrag：{all_cmds:?}");
    assert_eq!(all_cmds.iter().filter(|c| matches!(c, ViewportCommand::Maximized(true))).count(), 1, "一次双击只发一次 Maximized(true)");
    d.settle(80);
    let mut out2 = d.idle();
    for evs in [vec![Event::PointerMoved(p)], vec![d.button(p, true)], vec![d.button(p, false)], vec![Event::PointerMoved(p)], vec![d.button(p, true)], vec![d.button(p, false)]] {
        out2 = d.frame(evs);
        assert!(!has_cmd(&out2, |c| matches!(c, ViewportCommand::StartDrag)), "还原双击也不发 StartDrag");
    }
    assert!(!d.app.maximized && has_cmd(&out2, |c| matches!(c, ViewportCommand::Maximized(false))), "再双击还原并发 Maximized(false)");
}

// ============================================================ B. 极简欢迎页：仅两个主操作，无模板/长说明，家具全隐藏；点击入口真实可用
#[test]
fn welcome_is_minimal_two_actions_without_templates_or_furniture_and_buttons_work() {
    let mut h = H::new();
    assert!(h.app.doc().show_welcome, "夹具：欢迎起页");
    let out = h.settle(3);
    let w = h.app.welcome.clone();
    // 整块标题栏下方直到窗底，没有侧栏/状态栏占位。
    assert!((w.view.left() - 0.0).abs() < 0.6 && (w.view.right() - 1280.0).abs() < 0.6, "欢迎页应占满整个窗口宽度（无侧栏）：{:?}", w.view);
    assert!((w.view.top() - theme::TITLE_BAR_H).abs() < 0.8 && (w.view.bottom() - 800.0).abs() < 0.8, "欢迎页应从标题栏下到窗口底（无标签/工具栏/状态栏）：{:?}", w.view);
    for (name, r) in [("新建文本", w.new_text_hit), ("新建工程…", w.new_project_hit)] {
        assert!(r.width() >= 150.0 && r.height() >= 40.0 && w.view.contains_rect(r), "主操作「{name}」应是清楚的大按钮：{r:?}");
    }
    let txt = painted(&out);
    for want in ["Orditex", "新建文本", "新建工程…"] {
        assert!(txt.contains(want), "欢迎页缺「{want}」：\n{txt}");
    }
    for old in ["先铺一张稿纸", "挑一个样子", "空白文档", "小说章节", "人物卡", "会议纪要", "周报", "打开文件…", "命令面板", "纯文本"] {
        assert!(!txt.contains(old), "极简欢迎页不该再有旧模板/长说明「{old}」：\n{txt}");
    }
    let nodes = a11y(&mut h, 6);
    assert!(has_node(&nodes, "Button", "新建文本") && has_node(&nodes, "Button", "新建工程…"), "两个主操作应暴露为 Button：{nodes:?}");
    for old in ["空白文档", "小说章节", "人物卡", "会议纪要", "周报", "打开文件…", "命令面板"] {
        assert!(!nodes.iter().any(|n| n.name == old), "a11y 不该还有模板/旧页脚入口「{old}」：{nodes:?}");
    }
    for furniture in ["Splitter", "Tab", "Bold", "Italic", "Encoding：UTF-8", "Zoom：100%", "Writing stats: 0 words today"] {
        assert!(!nodes.iter().any(|n| n.role == furniture || n.name.contains(furniture)), "欢迎页不该展开家具 {furniture}：{nodes:?}");
    }

    // 英文欢迎：仍然只有两个动作，旧模板/说明不出现，界面无中文。
    let mut en = H::new();
    en.app.lang = Lang::En;
    let out = en.settle(3);
    let txt = painted(&out);
    for want in ["Orditex", "New text", "New project…"] { assert!(txt.contains(want), "English welcome missing {want}: \n{txt}"); }
    for old in ["Start with a fresh sheet", "Pick a starting point", "Blank document", "Novel chapter", "Character card", "Meeting notes", "Weekly report", "Open file…", "Command palette"] {
        assert!(!txt.contains(old), "English minimal welcome still paints old「{old}」:\n{txt}");
    }
    assert!(!cjk(&txt), "English welcome should not contain Chinese:\n{txt}");

    // 点「新建文本」：留在同一张空白草稿，欢迎消失、可编辑。
    let mut a = H::new();
    let r = a.app.welcome.new_text_hit;
    let _ = a.click_at(r.center());
    let _ = a.settle(3);
    assert!(!a.app.doc().show_welcome, "点新建文本后应离开欢迎页");
    assert_eq!(a.app.doc().buffer.len_bytes(), 0);
    assert!(a.app.doc().path.is_none() && !a.app.doc().readonly && !a.app.doc().locked, "应是可写空白未命名稿");
    assert_eq!(a.app.docs.len(), 1, "复用欢迎草稿，不多开隐藏标签");
    a.type_text("直接写");
    let d = a.app.doc();
    assert!(d.buffer.slice(0..d.buffer.len_bytes()).to_string().contains("直接写"), "编辑器应立即可写");
    assert!(a.app.welcome.new_text_hit == Rect::NOTHING, "离开欢迎页后热区应清空");

    // r2：点「新建工程…」直接打开单层精致自绘 L4（不再先调原生 picker）；未提交前零创建零副作用。
    let mut b = H::new();
    let r = b.app.welcome.new_project_hit;
    let _ = b.click_at(r.center());
    let out = b.settle(4);
    assert!(b.app.new_project_dlg.open, "欢迎页新建工程应打开自绘 L4");
    assert!(b.app.native_dialog_test.is_none() && b.app.pending_dialog.is_none(), "正常路径不先调原生父目录选择");
    assert!(b.app.project.is_none() && b.app.last_error.is_none(), "仅打开对话框，零创建");
    assert!(painted(&out).contains("新建 Orditex 工程"), "欢迎点击后真实显示自绘新建面板");
    b.tap(Key::Escape);
    assert!(!b.app.new_project_dlg.open && b.app.project.is_none(), "Esc 取消零创建");
}

// ============================================================ B. 启动模式配置：默认欢迎、三档读写、旧 show_welcome 兼容、真实 save/load
#[test]
fn startup_mode_config_roundtrips_persists_and_old_show_welcome_still_works() {
    let mut c = Config::default();
    assert_eq!(c.startup(), StartupMode::Welcome, "默认仍是欢迎页");
    assert!(c.show_welcome);
    c.set_startup(StartupMode::File);
    assert!(!c.show_welcome, "旧字段同步为 false 供旧读者");
    assert_eq!(c.startup(), StartupMode::File);
    let json = serde_json::to_string(&c).unwrap();
    assert!(json.contains("\"startup_mode\":\"file\""), "新字段应落成 file：{json}");
    let back: Config = serde_json::from_str(&json).unwrap();
    assert_eq!(back.startup(), StartupMode::File);
    c.set_startup(StartupMode::Project);
    assert!(!c.show_welcome);
    let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back.startup(), StartupMode::Project);
    // 旧配置没有 startup_mode：false→文件模式，true→欢迎页。
    let old_off: Config = serde_json::from_str("{\"show_welcome\":false}").unwrap();
    assert_eq!(old_off.startup_mode, None);
    assert_eq!(old_off.startup(), StartupMode::File);
    let old_on: Config = serde_json::from_str("{\"show_welcome\":true}").unwrap();
    assert_eq!(old_on.startup(), StartupMode::Welcome);
    let old_missing: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(old_missing.startup(), StartupMode::Welcome, "全缺省仍欢迎页");
    let bad: Config = serde_json::from_str("{\"show_welcome\":false,\"startup_mode\":\"banana\"}").unwrap();
    assert_eq!(bad.startup(), StartupMode::File, "认不出的值按旧开关兜底不崩");

    // 真实写盘/读回（临时 LOCALAPPDATA，不碰用户配置）。
    let tmp = root("cfg");
    let prev = std::env::var_os("LOCALAPPDATA");
    unsafe { std::env::set_var("LOCALAPPDATA", &tmp) };
    let mut w = Config::default();
    w.set_startup(StartupMode::Project);
    w.save().expect("配置应写入临时 appdata");
    let on_disk = tmp.join("orditex").join("config.json");
    assert!(on_disk.is_file());
    let raw = std::fs::read_to_string(&on_disk).unwrap();
    assert!(raw.contains("\"startup_mode\": \"project\""), "{raw}");
    assert_eq!(Config::load().startup(), StartupMode::Project, "Config::load 应读回工程模式");
    match prev { Some(v) => unsafe { std::env::set_var("LOCALAPPDATA", v) }, None => unsafe { std::env::remove_var("LOCALAPPDATA") } }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn startup_modes_apply_to_real_app_state_welcome_file_project_recent_and_dialog_fallback() {
    // Welcome：保持欢迎起页。
    let mut w = H::new();
    w.app.config.set_startup(StartupMode::Welcome);
    w.app.apply_startup_mode();
    let _ = w.settle(2);
    assert!(w.app.doc().show_welcome, "欢迎模式仍是欢迎起页");
    assert!(w.app.project.is_none());

    // File：直接空白未命名可编辑文档、文件模式、非欢迎页。
    let mut f = H::new();
    f.app.config.set_startup(StartupMode::File);
    f.app.apply_startup_mode();
    let out = f.settle(3);
    assert!(!f.app.doc().show_welcome, "文件模式不显示欢迎页");
    assert_eq!(f.doc_text(), "" , "直接空白文档");
    assert!(f.app.doc().path.is_none() && !f.app.doc().readonly && !f.app.doc().locked);
    assert!(f.app.project.is_none() && f.app.docs.len() == 1, "文件模式无工程、复用同一空白稿");
    assert!(!f.app.sidebar_open, "文件模式起页默认收起侧栏");
    assert_eq!(f.app.main_view(), orditex_gui::ui::corkboard::MainView::Editor);
    assert!(f.app.welcome.new_text_hit == Rect::NOTHING);
    assert_eq!(f.app.key_owner(), KeyOwner::Editor);
    f.type_text("文件模式直接写");
    assert!(f.doc_text().contains("文件模式直接写"), "文件模式能立刻编辑");
    let _ = out;

    // Project：没有可用最近工程 → 直接打开单层自绘 L4（r2），不调原生；未提交零创建。
    let mut p = H::new();
    p.app.native_dialog_test = None;
    p.app.config.set_startup(StartupMode::Project);
    p.app.recent = vec![];
    p.app.apply_startup_mode_with_ctx(&p.ctx);
    let _ = p.settle(2);
    assert!(p.app.project.is_none() && p.app.new_project_dlg.open, "无最近工程应直接打开精致自绘 L4");
    assert!(p.app.native_dialog_test.is_none() && p.app.pending_dialog.is_none() && p.app.last_error.is_none(), "不先调原生、零错误零创建");
    p.tap(Key::Escape); assert!(!p.app.new_project_dlg.open && p.app.project.is_none());

    // Project：有可用最近工程（空工程无文档）→ 直接打开它，并给空白未命名稿；Ctrl+S 直接存进该工程。
    let dir = root("recent-empty");
    let _ = Project::create(&dir, "最近空工程").unwrap();
    let mut q = H::new();
    q.app.config.set_startup(StartupMode::Project);
    q.app.recent = vec![orditex_gui::session::RecentProject { path: dir.to_string_lossy().into_owned(), title: "最近空工程".into(), opened_at: 9, tabs: 0 }];
    q.app.apply_startup_mode();
    let _ = q.settle(3);
    assert!(q.app.project.as_ref().map(|p| p.root() == dir.as_path()).unwrap_or(false), "应打开最近工程");
    assert!(!q.app.new_project_dlg.open);
    let recent_path = q.app.doc().path.clone().expect("工程模式的未命名稿应直接落进工程根");
    assert!(!q.app.doc().show_welcome && q.doc_text().is_empty(), "空工程应给空白编辑稿而非欢迎页");
    assert!(recent_path.starts_with(&dir) && recent_path.is_file(), "未命名稿件应已真实建在工程里：{recent_path:?}");
    assert_eq!(std::fs::read_to_string(&recent_path).unwrap(), "");
    q.type_text("最近工程直接写");
    q.chord(ctrl(), Key::S);
    let _ = q.settle(3);
    let d = q.app.doc();
    let path = d.path.clone().expect("工程内空白稿 Ctrl+S 应落盘");
    assert!(path.starts_with(&dir) && path.file_name().unwrap().to_string_lossy().ends_with(".md"), "应保存在工程根内：{path:?}");
    assert!(!d.dirty);
    assert!(std::fs::read_to_string(&path).unwrap().contains("最近工程直接写"));
    let _ = std::fs::remove_dir_all(&dir);

    // 最近记录只有死链 → 视作没有可用最近工程，落回新建工程对话框。
    let mut dead = H::new();
    dead.app.native_dialog_test = None;
    dead.app.config.set_startup(StartupMode::Project);
    dead.app.recent = vec![orditex_gui::session::RecentProject { path: "Z:\\definitely-missing-orditex-dir".into(), title: "不在".into(), opened_at: 1, tabs: 0 }];
    dead.app.apply_startup_mode_with_ctx(&dead.ctx);
    let _ = dead.settle(2);
    assert!(dead.app.project.is_none() && dead.app.new_project_dlg.open, "死链最近工程不应崩/卡住，应落回自绘新建 L4");
    assert!(dead.app.native_dialog_test.is_none() && dead.app.last_error.is_none(), "不调原生、无错误；Esc 取消零创建");
    dead.tap(Key::Escape); assert!(!dead.app.new_project_dlg.open && dead.app.project.is_none());
}

// ============================================================ C. 新建工程成功 → active 立即空白未命名、非欢迎、可编辑、Ctrl+S 存进新工程
#[test]
fn new_project_success_opens_blank_editable_active_doc_and_ctrl_s_saves_inside_project() {
    let base = root("new-then-edit");
    let loc = base.join("docs");
    std::fs::create_dir_all(&loc).unwrap();
    let mut h = H::new(); // 欢迎起页
    assert!(h.app.doc().show_welcome);
    // r2：单层自绘 L4 填临时父目录 loc、默认名称，按 Enter 提交后建「未命名工程.orditex」并给空白稿。
    let root_dir = loc.join("未命名工程.orditex");
    h.app.new_project(&h.ctx);
    let _ = h.settle(3);
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "未命名工程.orditex".into();
    h.app.new_project_dlg.auto_suggested = None; h.app.new_project_dlg.notice = None;
    let _ = h.settle(3);
    assert!(h.app.new_project_dlg.can_submit && h.app.project.is_none());
    h.tap(Key::Enter);
    let _ = h.settle(5);
    let out = h.settle(2);
    assert!(h.app.project.as_ref().map(|p| p.root() == root_dir.as_path()).unwrap_or(false), "工程应建好：{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "未命名工程", "默认 basename 去 .orditex 后缀");
    assert!(!h.app.new_project_dlg.open && h.app.native_dialog_test.is_none(), "提交后 L4 关闭；全程未走原生选择");
    assert_eq!(h.app.config.last_new_project_parent.as_deref(), Some(loc.to_string_lossy().as_ref()), "成功创建后记住父目录");
    // 直接是空白未命名编辑稿，不是欢迎页，也不是旧草稿。
    let d = h.app.doc();
    assert!(!d.show_welcome, "建完工程应清欢迎页");
    assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), "", "active 应是空白未命名稿");
    let draft_path = d.path.clone().expect("新工程里的未命名稿应直接落盘");
    assert!(draft_path.starts_with(&root_dir) && draft_path.is_file(), "草稿应在工程根里：{draft_path:?}");
    assert_eq!(std::fs::read_to_string(&draft_path).unwrap(), "", "落盘的是空白未命名稿");
    assert!(!d.readonly && !d.locked);
    assert_eq!(h.app.active, h.app.docs.len() - 1);
    assert!(h.app.welcome.new_text_hit == Rect::NOTHING && h.app.welcome.new_project_hit == Rect::NOTHING, "欢迎页热区应清空");
    let txt = painted(&out);
    assert!(!txt.contains("新建文本") && !txt.contains("新建工程…"), "右侧应直接是编辑器/工作室，不再是欢迎双入口：\n{txt}");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "键盘立即归编辑器");
    // 直接写，Ctrl+S 落进新工程根目录。
    h.type_text("第一章正文");
    let d = h.app.doc();
    assert!(d.buffer.slice(0..d.buffer.len_bytes()).to_string().contains("第一章正文"));
    assert!(d.dirty, "键入后应为脏文档");
    h.chord(ctrl(), Key::S);
    let _ = h.settle(4);
    let d = h.app.doc();
    let path = d.path.clone().expect("Ctrl+S 后应有真实路径");
    assert!(path.starts_with(&root_dir), "Ctrl+S 应存在新工程根目录里而不是系统另存为目录：{path:?} vs {root_dir:?}");
    assert_eq!(path.parent(), Some(root_dir.as_path()));
    assert!(path.file_name().unwrap().to_string_lossy().ends_with(".md"));
    assert!(!d.dirty && d.save_error.is_none(), "保存后应干净无错：{:?}", d.save_error);
    assert!(h.app.pending_dialog.is_none(), "不应弹原生另存为框");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "第一章正文", "磁盘内容应与编辑器一致");
    assert!(root_dir.join(".orditex").join("project.json").is_file());
    let _ = std::fs::remove_dir_all(&base);
}
// ============================================================ 实机：欢迎页点新建文本必须进入文件模式，不能落进残留工程
#[test]
fn welcome_new_text_and_typing_enter_file_mode_even_if_project_context_lingered() {
    let base = root("welcome-file-mode");
    let proj = base.join("残留工程.orditex");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("未命名.md"), "").unwrap();
    let _ = Project::create(&proj, "残留工程").unwrap();

    let mut h = H::new();
    assert!(h.app.doc().show_welcome);
    h.app.project = Some(Project::open(&proj).unwrap());
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    let out = h.settle(3);
    let r = h.app.welcome.new_text_hit;
    assert!(r.width() > 0.0 && r.height() > 0.0, "欢迎页应有新建文本按钮");
    let _ = painted(&out);
    let _ = h.click_at(r.center());
    assert!(h.app.project.is_none(), "点新建文本后必须是文件模式，不能保留工程");
    assert!(!h.app.sidebar_open, "文件模式默认收起侧栏，不显示工程 Binder");
    assert_eq!(h.app.sidebar.mode(), orditex_gui::sidebar::Mode::Files);
    assert_eq!(h.app.docs.len(), 1);
    let d = h.app.doc();
    assert!(!d.show_welcome);
    assert!(d.path.is_none() && !d.dirty, "应是内存里的文件模式未命名稿，而不是工程里的 未命名.md");
    let md_count = std::fs::read_dir(&proj).unwrap().flatten().filter(|e| e.path().extension().map(|x| x == "md").unwrap_or(false)).count();
    assert_eq!(md_count, 1, "工程目录不应多出新建文件");
    h.type_text("普通文本");
    assert_eq!(h.doc_text(), "普通文本");
    assert!(h.app.project.is_none() && h.app.doc().path.is_none(), "继续输入仍是文件模式临时稿");

    // 直接在欢迎页键入也应进入文件模式（不只是在点按钮时）。
    let mut k = H::new();
    k.app.project = Some(Project::open(&proj).unwrap());
    k.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    let _ = k.settle(3);
    let _ = k.frame(vec![Event::Text("直接写".into())]);
    let _ = k.settle(2);
    assert!(k.app.project.is_none(), "欢迎页直接键入也要切到文件模式");
    assert!(!k.app.sidebar_open, "直接键入进入文件模式同样收起侧栏");
    assert!(k.app.doc().path.is_none() && !k.app.doc().show_welcome);
    assert!(k.doc_text().contains("直接写"));
    let _ = std::fs::remove_dir_all(&base);
}
