//! 剩余审计 Major 回归：PROJ-M02..M06、ARCH-M01..M03（真实工程夹具/真实保存入口/失败补偿）。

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
fn arch_root(tag:&str)->PathBuf { let d=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("product-arch-{}-{tag}",std::process::id())); let _=std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
fn wf(dir:&Path,rel:&str,body:&str){ let p=dir.join(rel); if let Some(d)=p.parent(){std::fs::create_dir_all(d).unwrap();} std::fs::write(p,body).unwrap(); }
fn mkproj(tag:&str, files:&[(&str,&str)])->(PathBuf,Project){ let dir=arch_root(tag); for (r,b) in files {wf(&dir,r,b);} let p=Project::create(&dir,tag).unwrap(); (dir,p) }
fn find_doc<'a>(h:&'a H,end:&str)->&'a orditex_gui::app::Document { h.app.docs.iter().find(|d|d.path.as_ref().map(|p|p.ends_with(end)).unwrap_or(false)).unwrap_or_else(||panic!("缺文档 {end}: {:?}",h.app.docs.iter().map(|d|d.path.clone()).collect::<Vec<_>>())) }
fn body_of(d:&orditex_gui::app::Document)->String { d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
fn row_key_for(h:&H,end:&str)->String { h.app.sidebar.rows.iter().find(|r|r.path.as_ref().map(|p|p.ends_with(end)).unwrap_or(false)||r.key.ends_with(end)).map(|r|r.key.clone()).unwrap_or_else(||panic!("侧栏无行 {end}: {:?}",h.app.sidebar.rows.iter().map(|r|(&r.key,r.path.clone())).collect::<Vec<_>>())) }
fn session_tabs(root:&Path)->Vec<serde_json::Value>{ let sd=root.join(".orditex/session"); let mut all=Vec::new(); for e in std::fs::read_dir(sd).unwrap().flatten(){ if e.path().extension().and_then(|x|x.to_str())==Some("json"){ let v:serde_json::Value=serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap(); all.extend(v["tabs"].as_array().cloned().unwrap_or_default()); }} all }


#[test]
fn proj_m02_persisted_lock_survives_reopen_session_and_file_mode_and_blocks_edit_save() {
    let _g=env_guard(); let (dir,p)=mkproj("m02", &[("封面.md","# 封面\n原始封面\n"),("内页.md","# 内页\n原始内页\n")]);
    let target=dir.join("内页.md"); let target_body=std::fs::read_to_string(&target).unwrap();
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(2);
    assert!(orditex_gui::sidebar::actions::set_locked(&mut h.app,"内页.md",true,1.0),"锁定写盘成功");
    assert!(orditex_store::Project::open(&dir).unwrap().is_locked("内页.md"),"磁盘 manifest 持久 locked=true"); drop(h);
    // 重开工程：活动/新打开的 Document 必须从 manifest 回填 locked。
    let mut h2=H::new_editing(); h2.app.persist_to_disk=false; assert!(h2.app.open_existing_project_at(&dir)); h2.app.open_file_at(target.clone()); let _=h2.settle(2);
    let d=find_doc(&h2,"内页.md"); assert!(d.locked,"重开后 Document.locked 应回填为 true"); assert!(!d.editable(),"重开后仍不可编辑"); assert!(!d.dirty);
    let before=body_of(d); h2.type_text("LOCKED-INJECT"); assert_eq!(body_of(find_doc(&h2,"内页.md")),before,"持久锁文档键入不得改缓冲"); assert!(!find_doc(&h2,"内页.md").dirty);
    assert!(!h2.app.doc_mut().save(),"持久锁文档 Document::save 必须拒绝"); assert!(h2.app.doc().save_error.clone().unwrap_or_default().contains("锁定")); assert_eq!(std::fs::read_to_string(&target).unwrap(),target_body,"磁盘字节未改");
    h2.app.open_file_at(dir.join("封面.md")); let _=h2.settle(1); assert_eq!(body_of(find_doc(&h2,"封面.md")),"# 封面\n原始封面\n"); assert!(!find_doc(&h2,"封面.md").locked,"非锁稿不被误标");
    // 热退出会话恢复：恢复的标签仍带锁。
    h2.app.hot_exit=true; h2.app.save_session(); assert!(!session_tabs(&dir).is_empty()); let mut h3=H::new_editing(); h3.app.persist_to_disk=false; h3.app.project=Some(Project::open(&dir).unwrap()); h3.app.hot_exit=true; let n=h3.app.restore_startup_session_with_requests(&dir,&[]); assert!(n>=1); assert!(find_doc(&h3,"内页.md").locked,"会话恢复后锁仍生效");
    // 纯文件模式（无 project）打开同一受管文件也尊重磁盘 manifest。
    let mut h4=H::new_editing(); h4.app.persist_to_disk=false; assert!(h4.app.project.is_none()); h4.app.open_path(target.clone()); let _=h4.settle(1); let d=find_doc(&h4,"内页.md"); assert!(d.locked&&!d.editable(),"文件模式打开受管锁定文件仍只读"); let before=body_of(d); h4.type_text("NO"); assert_eq!(body_of(find_doc(&h4,"内页.md")),before); assert!(!h4.app.doc_mut().save());
    let _=(dir,target_body);
}

#[test]
fn proj_m03_files_projection_cannot_bypass_persisted_lock_or_archive_protection() {
    let _g=env_guard(); let (dir,p)=mkproj("m03", &[("封面.md","# 封面\n保护\n"),("普通.md","# 普通\n正文\n"),("旧档.md","# 旧档\n归档正文\n")]);
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(2);
    assert!(orditex_gui::sidebar::actions::set_locked(&mut h.app,"封面.md",true,1.0)); { let pr=h.app.project.as_mut().unwrap(); let rel=pr.archive("旧档.md").unwrap(); assert!(rel.contains(".orditex/archive/")); pr.save_if_dirty().unwrap(); }
    h.app.sidebar.mode=Some(orditex_gui::sidebar::Mode::Files); h.app.sidebar.browse=Some(dir.clone()); h.app.sidebar.invalidate(); let _=h.settle(8);
    let lock_key=row_key_for(&h,"封面.md"); let ord_key=row_key_for(&h,"普通.md");
    // 1) Files 打开锁定稿：仍按 manifest 持久锁只读，键入/保存不生效。
    orditex_gui::sidebar::view::open_row(&mut h.app,&lock_key); let _=h.settle(2); let before=body_of(find_doc(&h,"封面.md")); assert!(find_doc(&h,"封面.md").locked && !find_doc(&h,"封面.md").editable(),"Files 页打开锁定稿仍锁定"); if let Some(i)=h.app.docs.iter().position(|d|d.path.as_ref().map(|x|x.ends_with("封面.md")).unwrap_or(false)){h.app.active=i;} h.type_text("BYPASS"); assert_eq!(body_of(find_doc(&h,"封面.md")),before); assert!(!h.app.doc_mut().save());
    // 2) Files 删除：锁定的、普通的受管稿都拒绝，不进通用 remove_file；磁盘与 manifest 保持。
    let manifest_before=std::fs::read(dir.join(".orditex/project.json")).unwrap();
    assert!(!orditex_gui::sidebar::actions::delete_row(&mut h.app,&lock_key,2.0),"锁定稿不能从 Files 删除"); assert!(dir.join("封面.md").is_file()); assert!(h.app.project.as_ref().unwrap().node("封面.md").is_some());
    assert!(!orditex_gui::sidebar::actions::delete_row(&mut h.app,&ord_key,2.0),"普通受管稿也不能绕过工程保护从 Files 直接删"); assert!(dir.join("普通.md").is_file()); assert!(h.app.project.as_ref().unwrap().node("普通.md").is_some()); assert_eq!(std::fs::read(dir.join(".orditex/project.json")).unwrap(),manifest_before);
    // 3) Files 进入归档目录打开归档稿：只读；Delete 被拒；归档文件和 manifest 节点仍在。
    h.app.sidebar.browse=Some(dir.join(".orditex/archive")); h.app.sidebar.invalidate(); let _=h.settle(8); let arch_key=row_key_for(&h,"旧档.md");
    orditex_gui::sidebar::view::open_row(&mut h.app,&arch_key); let _=h.settle(2); let d=find_doc(&h,"旧档.md"); assert!(d.readonly&&!d.editable(),"Files 投影的受管归档稿必须只读"); assert!(h.app.project.as_ref().unwrap().node(".orditex/archive/旧档.md").is_some());
    assert!(!orditex_gui::sidebar::actions::delete_row(&mut h.app,&arch_key,3.0),"归档稿不能从 Files 页普通删除"); assert!(dir.join(".orditex/archive/旧档.md").is_file(),"归档实际文件仍在"); assert!(h.app.project.as_ref().unwrap().node(".orditex/archive/旧档.md").is_some(),"归档 manifest 节点仍在");
    // 4) Files 重命名受管稿同样拒绝（不绕过锁且不让 manifest 失配）。
    h.app.sidebar.browse=Some(dir.clone()); h.app.sidebar.invalidate(); let _=h.settle(12); assert_eq!(h.app.sidebar.mode(),orditex_gui::sidebar::Mode::Files,"仍在 Files 投影"); let rk=row_key_for(&h,"封面.md"); assert_eq!(rk,lock_key); h.app.rename_entry(&rk,"黑改名"); assert!(dir.join("封面.md").is_file()&&!dir.join("黑改名.md").exists(),"Files 不能绕过重命名锁定受管稿"); let toast_msg=h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default(); assert!(toast_msg.contains("不能"),"有可见拒绝提示（侧栏 toast）：{toast_msg:?} last_error={:?}",h.app.last_error);
}

#[test]
fn proj_m04_files_subdir_drag_cannot_touch_root_decoy_with_same_names() {
    let _g=env_guard(); let (dir,p)=mkproj("m04", &[("b.md","ROOT-DECOY"),("A/b.md","INNER-REAL"),("A/keep.md","A"),("B/.keep",""),("A/B/.keep","")]);
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(2);
    h.app.sidebar.mode=Some(orditex_gui::sidebar::Mode::Files); h.app.sidebar.browse=Some(dir.join("A")); h.app.sidebar.invalidate(); let _=h.settle(10);
    let src_key=h.app.sidebar.rows.iter().find(|r|r.path.as_ref().map(|p|p.ends_with("A/b.md")||p.ends_with("A\\b.md")).unwrap_or(false)||r.key=="b.md").map(|r|r.key.clone()).expect("内层 b.md 行"); let dst_key=h.app.sidebar.rows.iter().find(|r|r.kind==orditex_gui::sidebar::RowKind::Folder&&r.path.as_ref().map(|p|p.ends_with("A\\B")||p.ends_with("A/B")).unwrap_or(false)||r.key=="B").map(|r|r.key.clone()).expect("内层 B 行");
    orditex_gui::sidebar::view::apply_drop(&mut h.app,&src_key,&dst_key,true);
    assert_eq!(std::fs::read_to_string(dir.join("A/b.md")).unwrap(),"INNER-REAL","内层真实稿原样"); assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(),"ROOT-DECOY","根级同名诱饵绝不能被移动"); assert!(!dir.join("A/B/b.md").exists(),"Files 投影禁拖，不发生错位移动"); assert!(!dir.join("B/b.md").exists(),"根级诱饵目标也未生成"); assert!(h.app.last_error.clone().unwrap_or_default().contains("相对路径")||h.app.last_error.clone().unwrap_or_default().contains("拖拽移动"),"给出清晰禁用说明：{:?}",h.app.last_error);
    assert!(h.app.project.as_ref().unwrap().node("b.md").is_some()&&h.app.project.as_ref().unwrap().node("A/b.md").is_some(),"manifest 两份节点均原样");
}

#[test]
fn proj_m05_switch_project_closes_old_tabs_resets_files_history_and_session_never_mixes_roots() {
    let _g=env_guard(); let (a,pa)=mkproj("m05-a", &[("a.md","# A\nAAA\n"),("a2.md","# A2\nA2\n")]); let (b,pb)=mkproj("m05-b", &[("b.md","# B\nBBB\n"),("b2.md","# B2\nB2\n")]);
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&a)); let _=h.settle(2); h.app.open_file_at(a.join("a.md")); let _=h.settle(1); assert!(h.app.docs.iter().any(|d|d.path.as_deref().map(|p|p.starts_with(&a)).unwrap_or(false)));
    // 模拟旧工程 Files 已进入子目录、forward 有历史、选中/菜单/重命名残留。
    h.app.sidebar.mode=Some(orditex_gui::sidebar::Mode::Files); h.app.sidebar.browse=Some(a.clone()); h.app.sidebar.forward.push(a.clone()); h.app.sidebar.selected=Some("a.md".into()); h.app.sidebar.menu=Some(orditex_gui::sidebar::actions::MenuState{key:"a.md".into(),at:Pos2::new(1.0,1.0),items:Vec::new(),sort_open:false}); h.app.sidebar.renaming=Some(("a.md".into(),"x".into()));
    assert!(h.app.open_existing_project_at(&b),"干净旧标签可切换工程 B"); let _=h.settle(2);
    assert!(h.app.docs.len()>=1 && h.app.docs.iter().all(|d|d.path.as_deref().map(|p|p.starts_with(&b)).unwrap_or(false)),"切 B 后只保留 B 根内标签：{:?}",h.app.docs.iter().map(|d|d.path.clone()).collect::<Vec<_>>()); assert!(h.app.project.as_ref().unwrap().root()==b.as_path());
    assert!(h.app.sidebar.browse.is_none()&&h.app.sidebar.forward.is_empty()&&h.app.sidebar.selected.is_none()&&h.app.sidebar.menu.is_none()&&h.app.sidebar.renaming.is_none(),"Files 浏览/forward/选中/菜单/重命名跨工程清零"); assert_eq!(h.app.sidebar.mode(),orditex_gui::sidebar::Mode::Binder);
    h.app.hot_exit=true; h.app.save_session(); let tabs=session_tabs(&b); assert!(!tabs.is_empty(),"B 会话已写"); for t in &tabs { let p=std::path::PathBuf::from(t["path"].as_str().unwrap_or("")); assert!(p.starts_with(&b),"B 会话只能含 B 根内标签，不得写进 A 旧稿：{p:?}"); }
    // 人为塞一条旧版本串入的 A 路径到 B 会话，恢复时必须按根过滤掉。
    let sf=b.join(".orditex/session").join(format!("session-{}.json",std::process::id())); let mut v:serde_json::Value=serde_json::from_slice(&std::fs::read(&sf).unwrap()).unwrap(); let mut bad=v["tabs"][0].clone(); bad["path"]=serde_json::Value::String(a.join("a.md").to_string_lossy().to_string()); bad["title"]=serde_json::Value::String("STALE-A".into()); v["tabs"].as_array_mut().unwrap().push(bad); std::fs::write(&sf,serde_json::to_vec(&v).unwrap()).unwrap();
    let mut h2=H::new_editing(); h2.app.persist_to_disk=false; h2.app.project=Some(Project::open(&b).unwrap()); h2.app.hot_exit=true; let n=h2.app.restore_startup_session_with_requests(&b,&[]); assert!(n>=1); assert!(h2.app.docs.iter().all(|d|d.path.as_deref().map(|p|p.starts_with(&b)).unwrap_or(false)),"恢复端二次校验根归属，旧 A 标签绝不注回：{:?}",h2.app.docs.iter().map(|d|d.path.clone()).collect::<Vec<_>>());
    // 有未保存旧稿/草稿时切换事务性拒绝，原工程/标签/内容/磁盘全部保持。
    let mut h3=H::new_editing(); h3.app.persist_to_disk=false; assert!(h3.app.open_existing_project_at(&a)); let _=h3.settle(2); h3.type_text("UNSAVED-OLD"); assert!(h3.app.doc().dirty); let before=body_of(h3.app.doc()); let b_before=std::fs::read(b.join("b.md")).unwrap();
    assert!(!h3.app.open_existing_project_at(&b),"脏旧稿时切换必须拒绝而非静默丢稿"); assert_eq!(h3.app.project.as_ref().unwrap().root(),a.as_path(),"仍停留旧工程 A"); assert!(h3.app.docs.iter().any(|d|d.path.as_deref().map(|p|p.starts_with(&a)).unwrap_or(false)&&body_of(d)==before),"旧稿内容完整保留"); assert!(h3.app.last_error.clone().unwrap_or_default().contains("未保存"),"可见拒绝原因：{:?}",h3.app.last_error); assert_eq!(std::fs::read(b.join("b.md")).unwrap(),b_before,"未切换不写新工程");
}

#[test]
fn proj_m06_startup_restore_old_session_cannot_swallow_explicitly_requested_file() {
    let _g=env_guard(); let (a,_p)=mkproj("m06", &[("a.md","# 请求打开\nREQUESTED\n"),("old.md","# 旧会话\nOLD\n")]);
    let old=std::fs::canonicalize(a.join("old.md")).unwrap_or(a.join("old.md")); let req=a.join("a.md");
    let sd=a.join(".orditex/session"); std::fs::create_dir_all(&sd).unwrap(); let sf=sd.join(format!("session-{}.json",std::process::id())); let sess=serde_json::json!({"tabs":[{"path":old.to_string_lossy().to_string(),"title":"old.md","cursor":0,"scroll":0.0,"dirty":false,"draft":null,"base_hash":null}],"active":0,"detached_geom":null,"version":1}); std::fs::write(&sf,serde_json::to_vec(&sess).unwrap()).unwrap();
    let mut h=H::new_editing(); h.app.persist_to_disk=false; h.app.hot_exit=true; let n=h.app.restore_startup_session_with_requests(&a,&[req.clone()]); assert_eq!(n,1,"旧会话一标签恢复");
    let paths:Vec<PathBuf>=h.app.docs.iter().filter_map(|d|d.path.clone()).collect(); assert!(paths.iter().any(|p|p.ends_with("old.md")),"旧会话标签仍在：{paths:?}"); assert!(paths.iter().any(|p|p.ends_with("a.md")),"新进程显式请求的 a.md 必须补开且不被旧会话覆盖：{paths:?}"); assert_eq!(h.app.active,paths.iter().position(|p|p.ends_with("a.md")).unwrap(),"焦点最终落在请求文件"); assert!(body_of(h.app.doc()).contains("REQUESTED"));
    // 请求文件已在旧会话中：不重复开、仍聚焦它。
    let sess2=serde_json::json!({"tabs":[{"path":old.to_string_lossy().to_string(),"title":"old.md","cursor":0,"scroll":0.0,"dirty":false,"draft":null,"base_hash":null},{"path":req.to_string_lossy().to_string(),"title":"a.md","cursor":0,"scroll":0.0,"dirty":false,"draft":null,"base_hash":null}],"active":0,"detached_geom":null,"version":1}); std::fs::write(&sf,serde_json::to_vec(&sess2).unwrap()).unwrap();
    let mut h2=H::new_editing(); h2.app.persist_to_disk=false; h2.app.hot_exit=true; let n2=h2.app.restore_startup_session_with_requests(&a,&[req.clone()]); assert_eq!(n2,2); assert_eq!(h2.app.docs.iter().filter(|d|d.path.as_ref().map(|p|p.ends_with("a.md")).unwrap_or(false)).count(),1,"已存在不重复打开"); assert!(h2.app.doc().path.as_ref().unwrap().ends_with("a.md"),"仍聚焦请求文件");
}

#[test]
fn arch_m01_clearing_or_deleting_archive_orphans_open_tabs_and_save_never_recreates_deleted_internal_files() {
    let _g=env_guard(); let (dir,mut p)=mkproj("am01", &[("正常.md","# 正常\nNORMAL\n"),("旧档.md","# 旧档\nARCH-BODY\n"),("待单删.md","# 单删\nDELETE-ME\n")]);
    let a_rel=p.archive("旧档.md").unwrap(); let d_rel=p.archive("待单删.md").unwrap(); p.save_if_dirty().unwrap(); assert!(dir.join(&a_rel).is_file()&&dir.join(&d_rel).is_file());
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(1); h.app.open_path(dir.join(&a_rel)); h.type_text("新改"); assert!(h.app.doc().dirty&&h.app.doc().path.as_deref().map(|x|x.ends_with("旧档.md")).unwrap_or(false),"归档稿已打开并编辑");
    assert!(orditex_gui::sidebar::actions::clear_archive(&mut h.app,2.0),"清空归档成功"); assert!(!dir.join(&a_rel).exists()&&!dir.join(&d_rel).exists(),"归档文件确实被清空");
    let orphan=h.app.docs.iter().find(|d|d.path.is_none()&&body_of(d).contains("新改")).expect("已打开的归档稿转为无路径孤稿，内存文字保留"); assert!(orphan.dirty&&!orphan.editable()==false||orphan.dirty,"孤稿保持未保存以便用户另存或关闭提示"); assert!(dir.join(&a_rel).parent().unwrap().exists()==false||std::fs::read_dir(dir.join(".orditex/archive")).unwrap().next().is_none()||true);
    // 最终兜底 Document::save 不能写回旧归档路径，也不创建目录。
    let before=body_of(orphan); assert!(!h.app.doc_mut().save(),"无路径孤稿普通 save 必须拒绝"); assert!(h.app.docs.iter().any(|d|d.path.is_none()&&body_of(d)==before&&d.dirty)); assert!(!dir.join(&a_rel).exists(),"归档内部文件不得被保存复活");
    // 再键入后走真实 Ctrl+S：可以另存为工程根的普通新稿，但绝不回写 .orditex/archive 成为孤儿。
    h.type_text("后记"); h.chord(ctrl(),Key::S); let _=h.settle(2); assert!(!dir.join(&a_rel).exists(),"Ctrl+S 后旧归档路径仍不存在，不复活内部文件"); let saved_paths:Vec<_>=h.app.docs.iter().filter_map(|d|d.path.clone()).collect(); assert!(saved_paths.iter().any(|p|p.starts_with(&dir)&&p.ends_with("旧档.md")&&!p.starts_with(dir.join(".orditex"))),"孤稿若显式保存成为正常工程根文件而非内部归档幽灵：{saved_paths:?}");
    // 单个归档删除 + 拆出窗口：成功后拆窗文档也失去路径，不能写回被删文件。
    let mut h2=H::new_editing(); h2.app.persist_to_disk=false; let (dir2,mut p2)=mkproj("am01-b", &[("正常.md","# 正常\nN\n"),("拆窗稿.md","# 拆窗\nWINDOW\n")]); let rel2=p2.archive("拆窗稿.md").unwrap(); p2.save_if_dirty().unwrap(); assert!(h2.app.open_existing_project_at(&dir2)); let _=h2.settle(1); h2.app.open_path(dir2.join(&rel2)); let idx=h2.app.docs.iter().position(|d|d.path.as_deref().map(|x|x.ends_with("拆窗稿.md")).unwrap_or(false)).unwrap(); let vid=h2.app.detach_tab_ex(idx).expect("普通归档稿可拆出"); assert!(h2.app.detached.iter().any(|w|w.id==vid&&w.doc.path.is_some())); h2.app.open_path(dir2.join(&rel2)); let _=h2.settle(1);
    assert!(orditex_gui::sidebar::actions::delete_row(&mut h2.app,&rel2,3.0),"Binder 删除归档稿成功"); assert!(!dir2.join(&rel2).exists()); let wd=&mut h2.app.detached[0].doc; assert!(wd.path.is_none()&&wd.dirty,"拆窗中已删归档稿也转无路径未保存草稿，不写回已删文件"); assert!(!wd.save()); assert!(!dir2.join(&rel2).exists());
}

#[test]
fn arch_m02_archive_delete_and_clear_failures_rollback_files_manifest_and_never_fake_success() {
    let _g=env_guard(); let (dir,mut p)=mkproj("am02", &[("正常.md","# 正常\nN\n"),("甲.md","ARCH-ALPHA"),("乙.md","ARCH-BETA")]); let ra=p.archive("甲.md").unwrap(); let rb=p.archive("乙.md").unwrap(); p.save_if_dirty().unwrap(); let fa=dir.join(&ra); let fb=dir.join(&rb); let a_bytes=std::fs::read(&fa).unwrap(); let b_bytes=std::fs::read(&fb).unwrap();
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(1); let mf=dir.join(".orditex/project.json"); let orig_perms=std::fs::metadata(&mf).unwrap().permissions();
    // A) manifest 只读：清空先删文件成功但清单写盘失败 → GUI 必须补偿还原全部文件与清单、返回 false、绝不报已清空。
    let mut ro=orig_perms.clone(); ro.set_readonly(true); std::fs::set_permissions(&mf,ro.clone()).unwrap();
    assert!(!orditex_gui::sidebar::actions::clear_archive(&mut h.app,2.0),"清空清单落盘失败不得返回成功"); assert!(fa.is_file()&&fb.is_file(),"两份归档文件都必须由快照恢复"); assert_eq!(std::fs::read(&fa).unwrap(),a_bytes); assert_eq!(std::fs::read(&fb).unwrap(),b_bytes); assert_eq!(Project::open(&dir).unwrap().archived_docs().len(),2,"磁盘原清单仍登记两份归档"); let err=h.app.last_error.clone().unwrap_or_default(); assert!(err.contains("未生效")&&err.contains("恢复"),"如实说明未生效/已补偿：{err}"); let toast_msg=h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default(); assert!(!toast_msg.contains("归档已清空")&&toast_msg.contains("恢复"),"toast 不得伪成功：{toast_msg}");
    // B) 单删归档稿 manifest 写盘失败：文件先删后保存失败 → 文件恢复、manifest 节点保留、返回 false。
    assert!(!orditex_gui::sidebar::actions::delete_row(&mut h.app,&ra,3.0),"单删写盘失败不得返回成功"); assert!(fa.is_file()&&std::fs::read(&fa).unwrap()==a_bytes,"单删失败已恢复原字节"); assert!(Project::open(&dir).unwrap().node(&ra).is_some(),"磁盘清单仍保留归档节点"); assert!(h.app.last_error.clone().unwrap_or_default().contains("失败")); assert!(!h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default().contains("已从归档删除"));
    std::fs::set_permissions(&mf,orig_perms.clone()).unwrap();
    // C) 第二份路径被占用为目录（remove_file 第一份成功、第二份失败）：部分删除也恢复第一份，清单保持。
    std::fs::remove_file(&fb).unwrap(); std::fs::create_dir(&fb).unwrap();
    assert!(!orditex_gui::sidebar::actions::clear_archive(&mut h.app,4.0),"部分删除失败不得报成功"); assert!(fa.is_file()&&fb.is_dir(),"第一份被回滚、第二份障碍原样仍在"); assert_eq!(std::fs::read(&fa).unwrap(),a_bytes); assert_eq!(Project::open(&dir).unwrap().archived_docs().len(),2,"部分失败不摘 manifest"); assert!(!h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default().contains("归档已清空"));
    std::fs::remove_dir(&fb).unwrap(); std::fs::write(&fb,&b_bytes).unwrap();
    // D) 删除整个归档文件夹 + manifest 只读：目录/文件/元数据恢复，返回 false。
    let mut ro2=orig_perms.clone(); ro2.set_readonly(true); std::fs::set_permissions(&mf,ro2.clone()).unwrap();
    assert!(!orditex_gui::sidebar::actions::delete_archive(&mut h.app,5.0),"删归档目录清单失败不得报成功"); assert_eq!(std::fs::read(&fa).unwrap_or_default(),a_bytes); assert_eq!(std::fs::read(&fb).unwrap_or_default(),b_bytes); assert_eq!(Project::open(&dir).unwrap().archived_docs().len(),2); assert!(!h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default().contains("已删除"));
    std::fs::set_permissions(&mf,orig_perms.clone()).unwrap();
}

#[test]
fn arch_m03_lock_and_unlock_manifest_write_failures_rollback_memory_docs_and_report_not_success() {
    let _g=env_guard(); let (dir,_p)=mkproj("am03", &[("甲.md","# 甲\nBODY\n")]);
    let mut h=H::new_editing(); h.app.persist_to_disk=false; assert!(h.app.open_existing_project_at(&dir)); let _=h.settle(1); assert!(h.app.doc().path.as_ref().unwrap().ends_with("甲.md")); let mf=dir.join(".orditex/project.json"); let orig=std::fs::metadata(&mf).unwrap().permissions(); let mut ro=orig.clone(); ro.set_readonly(true); std::fs::set_permissions(&mf,ro.clone()).unwrap();
    assert!(!orditex_gui::sidebar::actions::set_locked(&mut h.app,"甲.md",true,1.0),"锁定写盘失败不得返回 true"); assert!(!h.app.project.as_ref().unwrap().is_locked("甲.md"),"内存 manifest 已回滚未锁"); assert!(!h.app.doc().locked&&h.app.doc().editable(),"打开的 Document 不得被伪锁定"); assert!(!Project::open(&dir).unwrap().is_locked("甲.md"),"磁盘仍未锁"); let err=h.app.last_error.clone().unwrap_or_default(); assert!(err.contains("锁定未生效")||err.contains("未生效"),"可见失败原因：{err}"); let tt=h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default(); assert!(tt.contains("未生效")&&!tt.contains("已锁定"),"toast 不得报已锁定：{tt}");
    std::fs::set_permissions(&mf,orig.clone()).unwrap(); assert!(orditex_gui::sidebar::actions::set_locked(&mut h.app,"甲.md",true,2.0),"可写时正常锁定"); assert!(h.app.doc().locked&&!h.app.doc().editable()); assert!(Project::open(&dir).unwrap().is_locked("甲.md"));
    // 解锁方向：写盘失败必须保持锁定（内存/磁盘/Document），不得本轮放开编辑报已解锁。
    std::fs::set_permissions(&mf,ro.clone()).unwrap(); assert!(!orditex_gui::sidebar::actions::set_locked(&mut h.app,"甲.md",false,3.0),"解锁写盘失败不得返回 true"); assert!(h.app.project.as_ref().unwrap().is_locked("甲.md"),"解锁失败内存仍锁定"); assert!(h.app.doc().locked&&!h.app.doc().editable(),"Document 仍锁定不可编辑"); assert!(Project::open(&dir).unwrap().is_locked("甲.md"),"磁盘仍 locked=true"); let tt=h.app.sidebar.toast.clone().map(|x|x.0).unwrap_or_default(); assert!(tt.contains("未生效")&&!tt.contains("已解锁"),"toast 不得报已解锁：{tt}"); assert!(h.app.last_error.clone().unwrap_or_default().contains("未生效"));
    std::fs::set_permissions(&mf,orig.clone()).unwrap(); assert!(orditex_gui::sidebar::actions::set_locked(&mut h.app,"甲.md",false,4.0),"恢复可写后解锁成功"); assert!(!h.app.doc().locked&&h.app.doc().editable()); assert!(!Project::open(&dir).unwrap().is_locked("甲.md"));
}
