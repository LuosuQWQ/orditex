//! 视图选项按文件/工程模式独立记忆 + 卡片收藏/右键/星标/仅收藏/Alt点击 + 文件夹下钻。

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::Project;
use orditex_gui::config::Config;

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





static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn env_guard() -> std::sync::MutexGuard<'static, ()> { ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner()) }
fn fresh_local(tag: &str) -> PathBuf {
    let root=std::env::temp_dir().join(format!("orditex-viewprefs-{}-{tag}",std::process::id())); let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).unwrap();
    unsafe { std::env::set_var("LOCALAPPDATA",&root); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); } root
}
fn project_at(tag: &str) -> (PathBuf, Project) { let dir=root(tag); let p=Project::create(&dir, tag).unwrap(); (dir,p) }


// ============================================================ A1. 运行时按模式独立记忆 toolbar/line_numbers/render_mode/typewriter/spell；切换模式套对应组、另一组不丢
#[test]
fn view_prefs_are_remembered_separately_for_file_and_project_modes() {
    use orditex_syntax::RenderMode;
    let _g=env_guard(); let _root=fresh_local("modes");
    let mut h=H::new_editing(); h.app.persist_to_disk=true;
    assert!(h.app.project.is_none()); assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(true,true,RenderMode::CursorLine,false,true),"文件模式默认沿用现行默认");
    let baseline=(h.app.config.theme.clone(),h.app.config.lang.clone(),h.app.config.zoom,h.app.config.font_latin.clone(),h.app.config.font_cjk.clone());
    // 文件模式：全改到非默认。每次真实调用都写当前组并落盘。
    h.app.toggle_toolbar_view(); h.app.toggle_line_number_view(); h.app.cycle_render_mode(); h.app.cycle_render_mode(); h.app.toggle_typewriter(); h.app.toggle_spell_view();
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(false,false,RenderMode::Hidden,true,false),"文件模式实际运行值已修改");
    let f=h.app.config.effective_view_prefs(false); assert_eq!((f.toolbar_open,f.line_numbers,f.render_mode.as_str(),f.typewriter,f.spell_on),(false,false,"hidden",true,false));
    assert_eq!(h.app.config.view_file.as_ref().map(|v|v.render_mode.as_str()),Some("hidden"));
    assert_eq!((h.app.config.render_mode.as_str(),h.app.config.typewriter),("hidden",true),"旧字段镜像当前组兼容旧读者");
    fn load_disk()->orditex_gui::config::Config { orditex_gui::config::Config::load() }
    let disk=load_disk(); assert_eq!(disk.effective_view_prefs(false),(orditex_gui::config::ViewPrefs{toolbar_open:false,line_numbers:false,margin_guides:false,render_mode:"hidden".into(),typewriter:true,spell_on:false}));
    let _=disk;
    // 打开真实工程（空工程）→ 切入工程模式：应用工程组缺省（预设种子固定为默认），不继承文件组临时值。
    let (dir,_p)=project_at("vf-proj"); assert!(h.app.open_existing_project_at(&dir)); h.app.persist_to_disk=true;
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(true,true,RenderMode::CursorLine,false,true),"切入工程模式应用工程组默认");
    // 工程模式单独改：显示档位 Cursor→All；打字机开关两次回到 false；并确认文件组未被覆盖。
    h.app.cycle_render_mode(); assert_eq!(h.app.render_mode,RenderMode::All); h.app.toggle_typewriter(); assert!(h.app.typewriter); h.app.toggle_typewriter(); assert!(!h.app.typewriter);
    let pv=h.app.config.effective_view_prefs(true); assert_eq!((pv.toolbar_open,pv.line_numbers,pv.render_mode.as_str(),pv.typewriter,pv.spell_on),(true,true,"all",false,true));
    assert_eq!(h.app.config.effective_view_prefs(false),(orditex_gui::config::ViewPrefs{toolbar_open:false,line_numbers:false,margin_guides:false,render_mode:"hidden".into(),typewriter:true,spell_on:false}),"工程操作绝不覆盖文件组");
    assert_eq!((h.app.config.render_mode.as_str(),h.app.config.typewriter),("all",false),"旧字段镜像工程组");
    // 回文件模式（欢迎→新建文本入口）：应用文件组原值。
    h.app.welcome_begin_file_mode(); assert!(h.app.project.is_none());
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(false,false,RenderMode::Hidden,true,false),"切回文件模式恢复文件组");
    // 再进工程：工程组 All 仍记得。
    assert!(h.app.open_existing_project_at(&dir)); h.app.persist_to_disk=true;
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(true,true,RenderMode::All,false,true),"再进工程恢复工程组");
    let disk=load_disk(); assert_eq!(disk.effective_view_prefs(true),pv); assert_eq!(disk.effective_view_prefs(false),h.app.config.effective_view_prefs(false));
    // 全局外观/语言/字号不受影响。
    assert_eq!(baseline,(h.app.config.theme.clone(),h.app.config.lang.clone(),h.app.config.zoom,h.app.config.font_latin.clone(),h.app.config.font_cjk.clone()));
    // 磁盘 JSON 真有两组独立字段及旧字段；临时 LOCALAPPDATA。
    let cp=orditex_gui::config::Config::path().unwrap(); assert!(cp.starts_with(std::env::var("LOCALAPPDATA").unwrap()));
    let j:serde_json::Value=serde_json::from_slice(&std::fs::read(&cp).unwrap()).unwrap(); assert_eq!(j["view_file"]["render_mode"],"hidden"); assert_eq!(j["view_file"]["toolbar_open"],false); assert_eq!(j["view_project"]["render_mode"],"all"); assert_eq!(j["view_project"]["typewriter"],false);
}

// ============================================================ A2. 旧配置迁移种子 / JSON roundtrip / 重启套用对应组 / 菜单标准词
#[test]
fn view_prefs_legacy_migration_roundtrip_restart_and_menu_labels() {
    use orditex_gui::config::ViewPrefs; use orditex_syntax::RenderMode;
    let _g=env_guard(); let _root=fresh_local("migrate");
    let mut old=Config::default(); old.render_mode="all".into(); old.typewriter=true;
    let seeded=ViewPrefs{toolbar_open:true,line_numbers:true,margin_guides:false,render_mode:"all".into(),typewriter:true,spell_on:true};
    assert_eq!(old.effective_view_prefs(false),seeded); assert_eq!(old.effective_view_prefs(true),seeded,"旧配置两模式初值继承旧值");
    let j=serde_json::to_value(&old).unwrap(); assert!(j.get("view_file").is_none() && j.get("view_project").is_none(),"旧形态回写不强制生成新组");
    let mut back:Config=serde_json::from_value(j).unwrap(); assert_eq!(back.effective_view_prefs(true),seeded);
    let mut filep=seeded.clone(); filep.toolbar_open=false; filep.render_mode="hidden".into(); filep.typewriter=false; filep.spell_on=false;
    back.store_view_prefs(false,filep.clone()); assert!(back.view_file.is_some() && back.view_project.is_some());
    assert_eq!(back.effective_view_prefs(false),filep); assert_eq!(back.effective_view_prefs(true),seeded,"文件改值后工程未存的旧组仍是原旧值 all/true");
    let mut projp=seeded.clone(); projp.render_mode="cursor".into(); projp.line_numbers=false; projp.spell_on=false; back.store_view_prefs(true,projp.clone());
    let encoded=serde_json::to_string_pretty(&back).unwrap(); assert!(encoded.contains("\"view_file\"") && encoded.contains("\"view_project\"")); let rt:Config=serde_json::from_str(&encoded).unwrap();
    assert_eq!(rt.effective_view_prefs(false),filep); assert_eq!(rt.effective_view_prefs(true),projp); assert_eq!(rt.render_mode,"cursor"); assert_eq!(rt.typewriter,true);
    let mut copy=Config::default(); copy.view_file=Some(filep.clone()); copy.view_project=Some(projp.clone()); copy.render_mode="all".into(); copy.typewriter=true; copy.save().unwrap(); let disk=Config::load(); assert_eq!(disk.effective_view_prefs(false),filep); assert_eq!(disk.effective_view_prefs(true),projp);
    let mut h=H::new_editing(); h.app.config=disk; h.app.persist_to_disk=false; h.app.apply_view_prefs_for_current_mode();
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(false,true,RenderMode::Hidden,false,false),"文件模式套文件组");
    let (dir,_p)=project_at("vf-start-project"); assert!(h.app.open_existing_project_at(&dir)); h.app.persist_to_disk=false;
    assert_eq!((h.app.toolbar_open,h.app.line_numbers,h.app.render_mode,h.app.typewriter,h.app.spell_on),(true,false,RenderMode::CursorLine,true,false),"工程启动/打开套工程组");
    let mut app=OrditexApp::new_for_test(); app.lang=orditex_gui::i18n::Lang::Zh; let zh:Vec<&str>=orditex_gui::ui::titlebar::menu_items(&app,3).into_iter().map(|x|x.0).collect();
    assert!(zh.contains(&"切换显示档位")); assert!(!zh.iter().any(|x|x.contains("循环"))); assert!(zh.contains(&"隐藏工具栏") && zh.contains(&"隐藏行号")); assert!(zh.contains(&"打字机模式") && zh.contains(&"拼写检查"));
    app.lang=orditex_gui::i18n::Lang::En; let en:Vec<&str>=orditex_gui::ui::titlebar::menu_items(&app,3).into_iter().map(|x|x.0).collect(); assert!(en.contains(&"Switch display mode")); assert!(!en.iter().any(|x|x.contains("Cycle"))); assert!(en.contains(&"Hide toolbar") && en.contains(&"Hide line numbers"));
    let sc=orditex_gui::shortcuts::ALL.iter().find(|s|s.id=="view.render_mode").unwrap(); assert_eq!((sc.zh,sc.en),("切换显示档位","Switch display mode"));
}
