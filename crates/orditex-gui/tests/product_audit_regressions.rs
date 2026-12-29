//! 独立审计 GUI/窗口 Major 回归：退出确认重复 Close、设置窗超长路径、Ctrl+M 按模式持久化、卡片不泄漏拆窗/拼接禁止拆出、撤除回收站入口。

use std::path::{Path, PathBuf};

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






static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn env_guard() -> std::sync::MutexGuard<'static, ()> { ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner()) }
fn local_root(tag: &str) -> PathBuf { let root=std::env::temp_dir().join(format!("orditex-audit-gui-{}-{tag}",std::process::id())); let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).unwrap(); root }
fn cancelled(out:&FullOutput)->bool { out.viewport_output.values().any(|v|v.commands.iter().any(|c|matches!(c,ViewportCommand::CancelClose))) }
impl H {
    fn native_close(&mut self)->FullOutput { let mut raw=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1280.0,800.0))),time:Some(self.t),predicted_dt:DT as f32,modifiers:self.mods,events:Vec::new(),focused:true,..Default::default()}; raw.viewports.get_mut(&egui::ViewportId::ROOT).expect("ROOT viewport").events.push(egui::ViewportEvent::Close); let Self{ctx,app,..}=self; let out=ctx.run(raw,|c|app.ui(c)); self.t+=DT; out }
    fn detached_text(&mut self,text:&str)->FullOutput {
        for _ in 0..2 { let raw=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1280.0,800.0))),time:Some(self.t),predicted_dt:DT as f32,modifiers:Modifiers::NONE,events:Vec::new(),focused:true,..Default::default()}; let _=self.ctx.run(raw,|c|self.app.draw_detached_doc(c,0)); self.t+=DT; }
        let mut raw=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(1280.0,800.0))),time:Some(self.t),predicted_dt:DT as f32,modifiers:Modifiers::NONE,events:vec![Event::Text(text.to_string())],focused:true,..Default::default()};
        // 在拆窗编辑器客户区落一次真实左键，让它成为焦点（同一 egui Context 内主窗之前占着焦点）。
        let pt=Pos2::new(360.0,300.0);
        for evs in [vec![Event::PointerMoved(pt)],vec![Event::PointerButton{pos:pt,button:PointerButton::Primary,pressed:true,modifiers:Modifiers::NONE}],vec![Event::PointerButton{pos:pt,button:PointerButton::Primary,pressed:false,modifiers:Modifiers::NONE}]] { raw.events=evs; raw.time=Some(self.t); let _=self.ctx.run(raw.clone(),|c|self.app.draw_detached_doc(c,0)); self.t+=DT; }
        raw.events=vec![Event::Text(text.to_string())]; raw.time=Some(self.t);
        let mut out=self.ctx.run(raw.clone(),|c|self.app.draw_detached_doc(c,0)); self.t+=DT;
        raw.events.clear(); for _ in 0..2 { raw.time=Some(self.t); out=self.ctx.run(raw.clone(),|c|self.app.draw_detached_doc(c,0)); self.t+=DT; }
        out
    }
}
fn dirty_new_doc(title:&str, body:&str)->orditex_gui::app::Document { let mut d=orditex_gui::app::Document::untitled(orditex_gui::i18n::Lang::Zh); d.title=title.to_string(); d.buffer=DocBuffer::from_text(body.to_string()); d.show_welcome=false; d.dirty=true; d }


// ============================================================ GUI-M01 退出确认：每次未获准原生 Close 都取消；确认/保存中/拆窗未决不覆盖；仅一次性批准放行
#[test]
fn gui_m01_repeated_native_close_never_bypasses_dirty_confirmation() {
    use orditex_gui::app::CloseIntent;
    let _g=env_guard(); let _local=local_root("gm01");
    let mut h=H::new_editing(); h.app.persist_to_disk=false; h.app.doc_mut().dirty=true; h.app.doc_mut().show_welcome=false; h.app.doc_mut().buffer=DocBuffer::from_text("UNSAVED-CLOSE.md 内存里不能丢".into());
    let body_before=h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    // 第一下 Close：先 CancelClose 再开确认。
    let out=h.native_close(); assert!(cancelled(&out),"首次未获准 Close 必须发 CancelClose"); assert_eq!(h.app.close_confirm,Some(CloseIntent::Quit)); assert!(h.app.docs[h.app.active].dirty); let victims=h.app.close_victims.clone(); assert!(!victims.is_empty());
    // 第二下 Close（确认框还开着）：仍必须 CancelClose；不能覆盖确认/丢内存稿。
    for _ in 0..3 { let out=h.native_close(); assert!(cancelled(&out),"确认未决时重复原生 Close 每次都必须 CancelClose"); assert_eq!(h.app.close_confirm,Some(CloseIntent::Quit)); assert_eq!(h.app.close_victims,victims); assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()),body_before); }
    // 已进入保存队列/等待另存为时 Close：取消且不擦 pending/awaiting。
    h.app.close_confirm=None; h.app.pending_intent=Some(CloseIntent::Quit); h.app.save_queue.push(h.app.active); let out=h.native_close(); assert!(cancelled(&out),"保存中 Close 要取消"); assert_eq!(h.app.pending_intent,Some(CloseIntent::Quit)); assert!(!h.app.save_queue.is_empty()); assert!(h.app.docs[h.app.active].dirty);
    h.app.pending_intent=None; h.app.save_queue.clear(); h.app.awaiting_save=Some(h.app.active); let out=h.native_close(); assert!(cancelled(&out),"另存为等待 Close 要取消"); assert_eq!(h.app.awaiting_save,Some(h.app.active));
    // 未经批准（无令牌）的 Close 仍重新拦截并保留内容。
    h.app.awaiting_save=None; h.app.close_confirm=None; let out=h.native_close(); assert!(cancelled(&out)); assert_eq!(h.app.close_confirm,Some(CloseIntent::Quit)); assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()),body_before);
    // 一次性批准令牌：只有明确获准路径放行一次，交还后若进程仍存活且脏，再次 Close 必须重新 Cancel。
    h.app.close_confirm=None; h.app.approve_close_once(); let out=h.native_close(); assert!(!cancelled(&out),"明确获准的 Close 才不发 CancelClose"); assert!(!h.app.close_approved_for_quit,"令牌一次性消费");
    let out=h.native_close(); assert!(cancelled(&out),"批准已消费后再次 Close 仍拦截"); assert_eq!(h.app.close_confirm,Some(CloseIntent::Quit));
    // 保存队列真正清空时由统一路径发批准并请求 Close；下一帧原生事件放行。
    h.app.close_confirm=None; h.app.close_victims.clear(); h.app.pending_intent=Some(CloseIntent::Quit); h.app.save_queue.clear(); h.app.process_save_queue(&h.ctx); assert!(h.app.close_approved_for_quit); assert!(h.app.pending_intent.is_none()); let out=h.native_close(); assert!(!cancelled(&out),"保存队列完成后获批关闭"); assert!(!h.app.close_approved_for_quit);
}
#[test]
fn gui_m01_dirty_detached_confirmation_pending_main_close_cancels_without_stealing_state() {
    use orditex_gui::app::CloseIntent;
    let _g=env_guard();
    let mut h=H::new_editing(); h.app.doc_mut().dirty=false;
    h.app.docs.push(dirty_new_doc("Child.md","拆窗里未保存的内容")); let idx=h.app.docs.len()-1; let vid=h.app.detach_tab_ex(idx).expect("普通脏文档可拆窗"); assert!(h.app.detached[0].doc.dirty);
    let docs_n=h.app.docs.len(); assert!(!h.app.request_close_detached(vid),"脏拆窗请求关闭返回 false 等用户选"); assert_eq!(h.app.close_confirm,Some(CloseIntent::Detached(vid)));
    for _ in 0..2 { let out=h.native_close(); assert!(cancelled(&out),"拆窗确认未决时主窗原生 Close 要 CancelClose"); assert_eq!(h.app.close_confirm,Some(CloseIntent::Detached(vid)),"不覆盖已有拆窗确认"); assert_eq!(h.app.detached.len(),1,"未获准前不提前拆回/销毁拆窗文档"); assert_eq!(h.app.docs.len(),docs_n); assert!(h.app.detached[0].doc.dirty); }
}

// ============================================================ UI-M02 真实 Ctrl+M 走统一 cycle_render_mode：文件/工程各自写组、镜像、落盘、切换/重启回读
#[test]
fn ui_m02_ctrl_m_uses_mode_aware_persistent_view_prefs() {
    use orditex_gui::config::Config; use orditex_syntax::RenderMode;
    let _g=env_guard(); let local=local_root("uim02"); unsafe { std::env::set_var("LOCALAPPDATA",&local); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    let mut h=H::new_editing(); h.app.persist_to_disk=true; assert_eq!(h.app.render_mode,RenderMode::CursorLine);
    // 文件模式：两次真实 Ctrl+M（cycle: CursorLine→All→Hidden）。
    for _ in 0..2 { h.chord(ctrl(),Key::M); } let _=h.settle(2);
    assert_eq!(h.app.render_mode,RenderMode::Hidden,"真实 Ctrl+M 改变运行时档位"); let disk=Config::load(); let fv=disk.effective_view_prefs(false); assert_eq!(fv.render_mode,"hidden","Ctrl+M 后磁盘文件组已记住"); assert_eq!(disk.view_file.as_ref().map(|v|v.render_mode.as_str()),Some("hidden")); assert_eq!(disk.render_mode,"hidden","旧字段镜像文件组"); assert_eq!(disk.effective_view_prefs(true).render_mode,"cursor","未改的工程组仍默认");
    // 切入真实工程：工程组默认 CursorLine；一次 Ctrl+M → All，只写工程组。
    let dir=local.join("project"); std::fs::create_dir_all(&dir).unwrap(); let _p=Project::create(&dir,"Audit").unwrap(); assert!(h.app.open_existing_project_at(&dir)); h.app.persist_to_disk=true; let _=h.settle(1); assert_eq!(h.app.render_mode,RenderMode::CursorLine);
    h.chord(ctrl(),Key::M); let _=h.settle(1); assert_eq!(h.app.render_mode,RenderMode::All,"真实 Ctrl+M 在工程模式生效"); let disk=Config::load(); assert_eq!(disk.effective_view_prefs(true).render_mode,"all","工程组落盘 All"); assert_eq!(disk.effective_view_prefs(false).render_mode,"hidden","工程 Ctrl+M 不覆盖文件组"); assert_eq!(disk.render_mode,"all","旧镜像跟当前工程组");
    // 切回文件模式恢复 Hidden；再开工程恢复 All；全新 Config::load 回读仍一致。
    h.app.welcome_begin_file_mode(); assert_eq!(h.app.render_mode,RenderMode::Hidden,"回文件模式恢复其 Ctrl+M 记忆"); assert!(h.app.open_existing_project_at(&dir)); h.app.persist_to_disk=true; assert_eq!(h.app.render_mode,RenderMode::All,"再进工程恢复其 Ctrl+M 记忆");
    let rt=Config::load(); assert_eq!((rt.effective_view_prefs(false).render_mode.as_str(),rt.effective_view_prefs(true).render_mode.as_str()),("hidden","all"));
}

// ============================================================ UX-M03 已撤除回收站：中英工程菜单/命令面板不再宣传或提供空入口，有效项保留
#[test]
fn ux_m03_retired_trash_is_not_advertised_in_project_menu_or_palette() {
    let _g=env_guard(); let local=local_root("uxm03"); let dir=local.join("project"); std::fs::create_dir_all(&dir).unwrap(); let p=Project::create(&dir,"Audit").unwrap();
    let mut app=OrditexApp::new_for_test(); app.project=Some(p); app.lang=orditex_gui::i18n::Lang::Zh;
    let view=orditex_gui::ui::titlebar::menu_items(&app,orditex_gui::ui::titlebar::PROJECT_MENU_SLOT); let zh:Vec<&str>=view.iter().map(|x|x.0).collect(); assert!(!zh.iter().any(|l|l.contains("回收站")||l.contains("Trash")||l.contains("垃圾箱")),"中文工程菜单不得再列已撤除回收站：{zh:?}"); for keep in ["版本历史…","写作统计…","卡片","工程体检 / 备份…"] { assert!(zh.iter().any(|l|*l==keep),"有效工程菜单项仍在「{keep}」：{zh:?}"); }
    let pal=orditex_gui::ui::palette::visible_items_for_test(&app); assert!(!pal.iter().any(|(id,zh,en)| *id=="view.trash"||zh.contains("回收站")||(*en).eq_ignore_ascii_case("Trash")),"中文可见命令集不得含回收站：{pal:?}"); for keep in ["view.history","view.stats","view.board"] { assert!(pal.iter().any(|(id,..)|*id==keep),"有效命令仍在「{keep}」"); }
    for q in ["回收站","trash","回收","Trash"] { app.palette_query=q.into(); let hits=orditex_gui::ui::palette::visible_items_for_test(&app); assert!(hits.iter().all(|(id,zh,en)| *id!="view.trash"&&!zh.contains("回收站")&&!(*en).eq_ignore_ascii_case("Trash")),"搜索「{q}」不应给已撤除入口：{hits:?}"); }
    app.lang=orditex_gui::i18n::Lang::En; let ev:Vec<&str>=orditex_gui::ui::titlebar::menu_items(&app,orditex_gui::ui::titlebar::PROJECT_MENU_SLOT).iter().map(|x|x.0).collect(); assert!(!ev.iter().any(|l|l.contains("Trash")||l.contains("Recycle")),"英文工程菜单不得列 Trash：{ev:?}"); for keep in ["Version history…","Writing stats…","Corkboard","Project health & backup…"] { assert!(ev.iter().any(|l|*l==keep),"英文有效工程项仍在「{keep}」：{ev:?}"); }
}

fn frame_at(h:&mut H,w:f32,hgt:f32)->FullOutput { let raw=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(w,hgt))),time:Some(h.t),predicted_dt:DT as f32,modifiers:Modifiers::NONE,events:Vec::new(),focused:true,..Default::default()}; let out=h.ctx.run(raw,|c|h.app.ui(c)); h.t+=DT; out }

// ============================================================ UI-M01 设置窗外框不被超长/中文带空格配置路径撑宽，1280 与 640×420 均合法且关键控件可见
#[test]
fn ui_m01_prefs_geometry_stays_bounded_with_ultra_long_unicode_config_path() {
    let _g=env_guard();
    let huge = format!("C:\\Users\\审计 用户\\AppData\\Local\\{}\\orditex","超长配置目录-".repeat(48));
    assert!(huge.chars().count()>300,"夹具路径必须足够长"); unsafe { std::env::set_var("LOCALAPPDATA",&huge); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    let full=orditex_gui::config::Config::path().unwrap().display().to_string(); assert!(full.len()>340,"实际配置路径超过340字节：{}",full.len());
    let mut h=H::new_editing(); h.app.persist_to_disk=false; h.app.prefs_open=true;
    let _=frame_at(&mut h,1280.0,800.0); let _=frame_at(&mut h,1280.0,800.0); let out=frame_at(&mut h,1280.0,800.0);
    let ar=h.ctx.memory(|m|m.area_rect(egui::Id::new("prefs"))).expect("prefs area"); assert!(ar.width()<=820.5,"1280宽窗设置外框应≤820，不被路径撑成 {:?}",ar); assert!(ar.left()>=-0.5&&ar.right()<=1280.5,"外框在屏内 {:?}",ar);
    let txt=texts_in(&out,ar).join("|"); for want in ["设置","保存","恢复本页默认"] { assert!(txt.contains(want),"宽窗设置关键控件「{want}」可见：{txt}"); }
    // 窄窗 640×420：Area 合法居中且不越界，保存/恢复默认仍可见。
    let mut h2=H::new_editing(); h2.app.persist_to_disk=false; h2.app.prefs_open=true; for _ in 0..4 { let _=frame_at(&mut h2,640.0,420.0); } let narrow=frame_at(&mut h2,640.0,420.0); let ar2=h2.ctx.memory(|m|m.area_rect(egui::Id::new("prefs"))).expect("narrow prefs area");
    assert!(ar2.left()>=-0.5 && ar2.right()<=640.5,"640×420 设置外框横向越界：{ar2:?}"); assert!(ar2.width()<=640.5,"窄窗设置外框宽应≤窗口：{ar2:?}"); assert!(ar2.top()>=-0.5 && ar2.bottom()<=420.5,"窄窗设置外框纵向越界：{ar2:?}");
    let nt=texts_in(&narrow,ar2).join("|"); for want in ["设置","保存","恢复本页默认"] { assert!(nt.contains(want),"窄窗设置关键控件「{want}」可见：{nt}"); }
}

// ============================================================ CARD-M01 卡片只在主窗激活文档；拆窗继续编辑器并吃自己的键入，不覆盖主窗 board 选中/热区
#[test]
fn card_m01_main_board_does_not_leak_into_detached_window_or_steal_its_keyboard() {
    let _g=env_guard(); let local=local_root("cardm01"); let dir=local.join("project"); std::fs::create_dir_all(&dir).unwrap(); std::fs::write(dir.join("a.md"),"# A\n\n主窗卡片正文\n").unwrap(); let p=Project::create(&dir,"Audit").unwrap();
    let mut h=H::new_editing(); h.app.project=Some(p); h.app.sidebar.mode=Some(orditex_gui::sidebar::Mode::Binder); h.app.sidebar.invalidate(); let _=h.settle(3); h.app.board_open_panel(); let _=h.settle(4);
    assert!(h.app.board_open && h.app.in_child==false); assert_eq!(h.app.board.selected.as_deref(),Some("a.md"),"主窗预选活动工程稿"); let hits_before=h.app.board.hits.clone(); assert!(hits_before.cards.iter().any(|(r,_)|r=="a.md")); assert!(h.app.key_owner().is_editor()==false,"主窗卡片时键盘归卡片层");
    let main_before=h.doc_text(); let main_active=h.app.active; let main_serial=h.app.docs[h.app.active].serial;
    let mut child=dirty_new_doc("Child.md","CHILD-ORIGINAL"); child.dirty=false; let ci=h.app.docs.len(); h.app.docs.push(child); let vid=h.app.detach_tab_ex(ci).expect("普通文档拆出"); assert!(h.app.detached.iter().any(|w|w.id==vid)); let sel_before=h.app.board.selected.clone(); let board_cards_before=h.app.board.hits.cards.len();
    // 模拟焦点在拆窗：主窗 board_open 仍为真，但子窗只能画普通编辑器并接收 Text。
    let out=h.detached_text("XYZ"); let child_body=h.app.detached[0].doc.buffer.slice(0..h.app.detached[0].doc.buffer.len_bytes()).to_string(); assert!(child_body.contains("CHILD-ORIGINALXYZ"),"拆窗键入应进入自己的活动文档：{child_body:?}"); assert_eq!(h.doc_text(),main_before,"拆窗键入不得进主窗正文"); assert!(!out.shapes.is_empty());
    let child_txt=painted(&out); assert!(child_txt.contains("CHILD-ORIGINALXYZ"),"拆窗画面是自己的编辑器正文：{child_txt}"); assert!(!child_txt.contains("仅收藏")&&!child_txt.contains("文件夹")&&!child_txt.contains("拖动或 Alt"),"拆窗不得画主窗卡片控件/页脚：{child_txt}");
    assert_eq!(h.app.board.selected,sel_before,"拆窗键入不改主窗卡片选中"); assert_eq!(h.app.board.hits.cards.len(),board_cards_before,"拆窗不得记主窗卡片热区"); assert!(h.app.detached.iter().any(|w|w.id==vid&&w.doc.dirty),"拆窗文档自身保持可编辑/脏状态"); assert!(h.app.board_open);
    assert!(h.app.key_owner().is_editor(),"拆出视口时即使主窗 board_open，键盘也必须归编辑器而不是 Corkboard：{:?}",h.app.key_owner());
    // 回主窗下一帧：卡片重新拥有键盘，拆窗内容仍在。
    let _=h.idle(); assert_eq!(h.app.in_child,false); assert!(!h.app.key_owner().is_editor(),"回主窗卡片仍持有自己的键盘层"); assert_eq!(h.app.active,main_active); assert_eq!(h.app.docs[h.app.active].serial,main_serial); assert!(h.app.detached[0].doc.buffer.slice(0..h.app.detached[0].doc.buffer.len_bytes()).contains("CHILD-ORIGINALXYZ"));
}

// ============================================================ CARD-M01 拼接预览禁止进入通用拆窗生命周期（保留专用来源写回/三选一/基线指纹语义）
#[test]
fn card_m01_stitched_preview_cannot_be_detached_or_lose_source_save_semantics() {
    let _g=env_guard(); let mut h=H::new_editing(); let n=h.app.docs.len(); let active_before=h.app.active; let body_before=h.doc_text();
    let mut s=dirty_new_doc("拼接预览","PREVIEW-ONLY\n不写来源"); s.stitch=Some(orditex_gui::stitch::StitchMeta{sources:Vec::new(),baseline:"".into(),live_ranges:Vec::new(),live_version:0}); let serial=s.serial; h.app.docs.push(s); let idx=n;
    let id=h.app.detach_tab_ex(idx); assert!(id.is_none(),"拼接预览不得拆出为独立窗口"); assert!(h.app.detached.is_empty(),"没有新增拆窗"); assert_eq!(h.app.docs.len(),n+1,"预览仍在原标签，不丢不合并"); assert_eq!(h.app.docs[idx].serial,serial); assert!(h.app.docs[idx].stitch.is_some()&&h.app.docs[idx].dirty,"拼接来源元数据/脏态保持，专用保存流程仍可接管"); assert!(h.app.docs[idx].buffer.slice(0..h.app.docs[idx].buffer.len_bytes()).contains("PREVIEW-ONLY")); assert_eq!(h.app.active,active_before,"拒绝拆出不改变活动文档"); let msg=h.app.last_error.clone().unwrap_or_default(); assert!(msg.contains("拼接预览不能拆"),"给出清晰原因而非静默失败：{msg}"); assert_eq!(h.doc_text(),body_before);
    // 即便预览当前不脏也拒绝：整套生命周期不支持的文档不进入通用拆窗。
    h.app.docs[idx].dirty=false; assert!(h.app.detach_tab_ex(idx).is_none()); assert!(h.app.detached.is_empty()); assert!(h.app.docs[idx].stitch.is_some());
}

// ============================================================ NAT-M03 原生移动不再同步进入系统模态：纯门控/无效 HWND 安全失败；生产路径只异步投递（真机拖动残余）
#[test]
fn nat_m03_native_move_gate_rejects_invalid_or_nonphysical_press_and_async_entry_fails_safe() {
    assert!(!orditex_gui::win::native_move_gate(false,true,false),"无效/已销毁窗口拒绝");
    assert!(!orditex_gui::win::native_move_gate(true,false,false),"物理左键未按下（合成/触控/松键丢失）拒绝");
    assert!(!orditex_gui::win::native_move_gate(true,true,true),"已有在途移动拒绝重复投递，防同步/递归模态");
    assert!(!orditex_gui::win::native_move_gate(false,false,true));
    assert!(orditex_gui::win::native_move_gate(true,true,false),"仅窗口有效+左键确实按下+无在途时才允许");
    assert!(!orditex_gui::win::begin_native_move(0),"零句柄失败");
    let t=std::time::Instant::now(); assert!(!orditex_gui::win::begin_native_move(isize::MAX),"伪造/已销毁 HWND 由 IsWindow 拒绝"); assert!(t.elapsed()<std::time::Duration::from_millis(500),"失败路径不进入系统模态阻塞");
    // 生产入口静态保证：begin_native_move 不含同步 SendMessageW；仅 ReleaseCapture+PostMessageW 立即返回。
    let src=include_str!("../src/win.rs"); let a=src.find("pub fn begin_native_move").unwrap(); let body=&src[a..a+src[a..].find("\n}\n").unwrap()+3]; assert!(body.contains("PostMessageW")&&!body.contains("SendMessageW(hwnd, WM_NCLBUTTONDOWN"),"原生移动入口必须异步投递，不再同步 SendMessage"); assert!(!body.contains("show_viewport_immediate")&&!body.contains("app."),"启动函数不接触 egui/App 借用");
}
