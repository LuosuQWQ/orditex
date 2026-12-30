//! 生产收尾：清空用户数据确认→清除→退出原语、路径安全/真实临时落盘、英文/a11y/IME；双 exe 自包含与注册表计划。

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
/// 只收集画在弹窗面板不透明背景「之后」的文本（面板下方被盖住的编辑器正文文字不属于弹窗自身文案）。
fn texts_on_panel(out: &FullOutput, panel: Rect) -> Vec<String> {
    let mut start_idx = 0usize;
    for (i, cs) in out.shapes.iter().enumerate() {
        if let egui::Shape::Rect(r) = &cs.shape {
            if r.rect.width() >= panel.width() - 4.0 && r.rect.height() >= panel.height() - 4.0 && r.rect.intersects(panel) {
                start_idx = i;
            }
        }
    }
    let mut buf = Vec::new();
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => { let r = Rect::from_min_size(t.pos, t.galley.size()); if r.intersects(area) { buf.push(t.galley.text().to_string()); } }
            egui::Shape::Vec(v) => { for s in v { walk(s, area, buf); } }
            _ => {}
        }
    }
    for cs in out.shapes.iter().skip(start_idx) { walk(&cs.shape, panel, &mut buf); }
    buf
}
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





use orditex_gui::ui::clear_data::{self, ClearTargets};
use orditex_gui::sidebar::actions::rescan_project;
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn env_guard() -> std::sync::MutexGuard<'static, ()> { ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner()) }
fn base(tag: &str) -> PathBuf {
    let b = std::env::temp_dir().join(format!("orditex-clear-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&b); std::fs::create_dir_all(&b).unwrap(); b
}
fn temp_local(b: &Path) -> PathBuf { let root=b.join("local"); std::fs::create_dir_all(root.join("orditex")).unwrap(); unsafe { std::env::set_var("LOCALAPPDATA", &root); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); } root }
struct Pop { appdata:PathBuf, current:PathBuf, recent_proj:PathBuf, recent_doc:PathBuf, doc_paren:PathBuf, detached_paren:PathBuf, browse:PathBuf, unknown:PathBuf, bin:PathBuf, keep_files:Vec<PathBuf>, meta_dirs:Vec<PathBuf>, logs:Vec<PathBuf> }

fn write_file(p: &Path, bytes: &[u8]) { if let Some(d)=p.parent(){std::fs::create_dir_all(d).unwrap();} std::fs::write(p,bytes).unwrap(); }
fn metadata_dir(root: &Path, marker: &str) -> PathBuf {
    let m=root.join(".orditex");
    write_file(&m.join("session.json"),format!("{{\"draft\":\"{marker}\"}}").as_bytes());
    write_file(&m.join("history/1.ver.json"),format!("{{\"history\":\"{marker}\"}}").as_bytes());
    write_file(&m.join("archive/旧归档.md"),format!("# {marker} 归档\n").as_bytes());
    write_file(&m.join("project.json"),b"{\"roots\":[]}\n");
    m
}
fn populate(h: &mut H, tag: &str) -> Pop {
    let b=base(tag); let local=temp_local(&b); let appdata=local.join("orditex");
    for (name,body) in [("config.json","{\"zoom\":1.0}"),("projects.json","[]"),("recent-files.json","[]"),("gui-status.json","{\"pid\":1}"),("probe/nested.dat","probe"),("cache/ui.bin","cache")] { write_file(&appdata.join(name),body.as_bytes()); }
    let current=b.join("当前工程"); write_file(&current.join("正文.md"),"# 原稿正文\n不能删\n".as_bytes()); write_file(&current.join("notes.txt"),b"plain notes"); write_file(&current.join("插图.png"),b"pngbytes"); write_file(&current.join(".notes/user.txt"),b"user own hidden"); write_file(&current.join(".gitignore"),b".orditex/\n");
    let cp=current.join(".orditex"); let _=metadata_dir(&current,"current"); let _=orditex_store::Project::create(&current,"当前工程");
    let recent_proj=b.join("最近工程"); let rp=metadata_dir(&recent_proj,"recent-project"); write_file(&recent_proj.join("稿件.md"),b"recent project body");
    let recent_doc_dir=b.join("最近文件"); let rpd=metadata_dir(&recent_doc_dir,"recent-file"); let recent_doc=recent_doc_dir.join("paper.docx"); write_file(&recent_doc,b"docx user bytes");
    let doc_dir=b.join("当前文稿"); let dp=metadata_dir(&doc_dir,"current-doc"); let current_doc=doc_dir.join("main.md"); write_file(&current_doc,"# 当前正文\n".as_bytes());
    let det_dir=b.join("拆窗文稿"); let detp=metadata_dir(&det_dir,"detached-doc"); let detached_doc=det_dir.join("side.md"); write_file(&detached_doc,"# 拆窗正文\n".as_bytes());
    let browse=b.join("浏览目录"); let bp=metadata_dir(&browse,"browse"); write_file(&browse.join("普通笔记.md"),b"browse body");
    let unknown=b.join("未知孤立工程/.orditex"); write_file(&unknown.join("project.json"),b"{\"keep\":true}"); write_file(&b.join("未知孤立工程/unknown.md"),b"unknown");
    let bin=b.join("fake-bin"); for n in ["orditex.exe","orditex-cli.exe","orditex-crash.log","orditex-drag.log","orditex-ime.log","keep.txt","other-app.log","orditex-not-a-log.txt"] { write_file(&bin.join(n),format!("file {n}").as_bytes()); }
    let _=std::fs::remove_file(current.join(".orditex").join("project.json")); // 当前 store 的 create 不再覆盖已有 manifest；清掉夹具占位后建真实工程
    h.app.project=Some(orditex_store::Project::create(&current,"当前工程").unwrap());
    h.app.docs[0].path=Some(current_doc.clone()); h.app.docs[0].show_welcome=false; h.app.docs[0].title="main.md".into();
    h.app.docs[0].buffer=DocBuffer::from_text("# 当前正文\n".into()); h.app.docs[0].dirty=true;
    let mut dd=orditex_gui::app::Document::untitled(h.app.lang); dd.path=Some(detached_doc.clone()); dd.show_welcome=false; dd.title="side.md".into(); dd.buffer=DocBuffer::from_text("# 拆窗正文\n".into()); dd.dirty=true;
    h.app.detached.push(orditex_gui::app::DetachedWin{id:egui::ViewportId::from_hash_of("clear-data-detached"),doc:dd,origin:0});
    h.app.recent=vec![orditex_gui::session::RecentProject{path:recent_proj.to_string_lossy().into_owned(),title:"最近工程".into(),opened_at:1,tabs:1}, orditex_gui::session::RecentProject{path:b.join("不存在工程").to_string_lossy().into_owned(),title:"missing".into(),opened_at:0,tabs:0}];
    h.app.recent_files=vec![orditex_gui::recent_files::RecentFile{path:recent_doc.to_string_lossy().into_owned(),title:"paper.docx".into(),dir:recent_doc_dir.to_string_lossy().into_owned(),opened_at:1}];
    h.app.sidebar.browse=Some(browse.clone()); h.app.clear_exe_dir_override=Some(bin.clone());
    let meta_dirs=vec![appdata.clone(),cp,rp,rpd,dp,detp,bp]; let logs=vec![bin.join("orditex-crash.log"),bin.join("orditex-drag.log"),bin.join("orditex-ime.log")];
    let keep_files=vec![current.join("正文.md"),current.join("notes.txt"),current.join("插图.png"),current.join(".notes/user.txt"),current.join(".gitignore"),recent_proj.join("稿件.md"),recent_doc.clone(),current_doc,detached_doc,browse.join("普通笔记.md"),unknown.join("project.json"),b.join("未知孤立工程/unknown.md"),bin.join("orditex.exe"),bin.join("orditex-cli.exe"),bin.join("keep.txt"),bin.join("other-app.log"),bin.join("orditex-not-a-log.txt")];
    Pop{appdata,current,recent_proj,recent_doc,doc_paren:doc_dir,detached_paren:det_dir,browse,unknown,bin,keep_files,meta_dirs,logs}
}

// ============================================================ 1. 仅 app 菜单入口 + 纸墨危险确认；Esc/取消/×/IME 零删除；中英/a11y
#[test]
fn clear_menu_opens_confirm_and_cancel_paths_never_touch_any_data() {
    let _g=env_guard(); let mut h=H::new(); let pop=populate(&mut h,"confirm");
    let zh:Vec<&str>=orditex_gui::ui::titlebar::menu_items(&h.app,0).into_iter().map(|x|x.0).collect();
    let ci=zh.iter().position(|x|x.contains("清空用户数据")).expect("app菜单应有清空用户数据"); assert!(ci>zh.iter().position(|x|x.contains("崩溃日志")).unwrap_or(0) && ci+1==zh.len()-1,"位于崩溃日志之后退出之前: ci={ci}"); assert_eq!(zh.last().copied(),Some("退出"));
    assert!(!orditex_gui::ui::palette::all_items_for_test().iter().any(|(id,_,_)|id.contains("clear")||id.contains("reset")), "常用命令面板不放危险清空");
    h.app.lang=orditex_gui::i18n::Lang::En; let en:Vec<&str>=orditex_gui::ui::titlebar::menu_items(&h.app,0).into_iter().map(|x|x.0).collect(); assert!(en.contains(&"Clear user data…")); h.app.lang=orditex_gui::i18n::Lang::Zh; let _=h.idle();
    // 真实点击 orditex 菜单 → 点新项。
    let menu=h.ctx.read_response(egui::Id::new(("menu",0))).expect("orditex menu hit").rect; let _=h.click_at(menu.center()); assert_eq!(h.app.menu_open,Some(0));
    let _=h.idle(); let area=h.ctx.memory(|m|m.area_rect(egui::Id::new(("menu_area",0)))).expect("app menu area");
    let mout=h.idle(); let mut positions=vec![]; fn walk(shape:&egui::Shape,ps:&mut Vec<(String,egui::Pos2)>){match shape{egui::Shape::Text(t)=>ps.push((t.galley.text().to_string(),t.pos)),egui::Shape::Vec(v)=>for x in v{walk(x,ps)},_=>{}}} for cs in &mout.shapes{walk(&cs.shape,&mut positions);} let clear_pos=positions.iter().find(|(n,_)|n=="清空用户数据…").expect("菜单实际绘出新项").1; let item=Pos2::new(clear_pos.x+20.0,clear_pos.y+9.0); let _area_check=area; let _=h.click_at(item); let out=h.settle(2);
    assert!(h.app.clear_confirm_open,"点清空用户数据应打开自绘危险确认"); assert_eq!(h.app.menu_open,None);
    let hits=clear_data::hits(&h.ctx).expect("confirm hits"); assert!(hits.panel.width()>=500.0 && hits.panel.height()>=320.0 && hits.confirm.width()>=120.0 && hits.cancel.width()>=70.0 && hits.close.width()>=24.0, "确认按钮/热区：{hits:?}");
    let txt=painted(&out);
    for want in ["清空用户数据？","取消","清空并退出",".orditex","会话草稿","版本历史","归档","不会删除",".md",".txt",".docx","完成后程序退出","orditex.exe","orditex-cli.exe"] { assert!(txt.contains(want),"确认文案缺关键范围/选项「{want}」：\n{txt}"); }
    assert!(txt.contains("将清理 7 个数据目录、3 个诊断日志") || txt.contains("将清理 7 个数据目录、3 个诊断日志。"),"显示已知位置数量：{txt}");
    let nodes=a11y(&mut h,3);
    assert!(has_node(&nodes,"Dialog","清空用户数据？"),"a11y Dialog: {nodes:?}"); assert!(has_node(&nodes,"Button","清空并退出")&&has_node(&nodes,"Button","取消")&&has_node(&nodes,"Button","关闭清空用户数据对话框"));
    // 英文重绘：同样范围/危险按钮翻译，不泄漏中文。
    h.app.lang=orditex_gui::i18n::Lang::En; let out=h.idle(); let txt=painted(&out);
    for want in ["Clear user data?","Clear and quit","Cancel","will NOT be deleted",".orditex","Session drafts","version history","archives","Orditex will quit","orditex.exe","orditex-cli.exe","7 data folder(s) and 3 diagnostic log(s)"] { assert!(txt.contains(want),"English confirm missing {want}: {txt}"); }
    let ptx=texts_on_panel(&out,clear_data::hits(&h.ctx).unwrap().panel.expand(2.0)); assert!(!cjk(&ptx.join(" ")),"英文确认面板泄漏中文：{ptx:?}"); let nodes=a11y(&mut h,3); assert!(has_node(&nodes,"Button","Clear and quit")&&has_node(&nodes,"Button","Cancel")&&has_node(&nodes,"Dialog","Clear user data?"));
    h.app.lang=orditex_gui::i18n::Lang::Zh;
    let intact=|p:&Pop|->bool{ p.meta_dirs.iter().all(|d|d.exists()) && p.logs.iter().all(|f|f.exists()) };
    // Esc 零删除。
    h.tap(Key::Escape); assert!(!h.app.clear_confirm_open && h.app.clear_error.is_none() && intact(&pop),"Esc 取消零删除且返回正常");
    // 取消按钮零删除。
    h.app.open_clear_data_dialog(); let _=h.settle(2); let hits=clear_data::hits(&h.ctx).unwrap(); let _=h.click_at(hits.cancel.center()); assert!(!h.app.clear_confirm_open && intact(&pop),"取消按钮零删除");
    // 矢量 × 零删除。
    h.app.open_clear_data_dialog(); let _=h.settle(2); let hits=clear_data::hits(&h.ctx).unwrap(); let _=h.click_at(hits.close.center()); assert!(!h.app.clear_confirm_open && intact(&pop),"× 零删除");
    // IME 组合中 Esc 不关闭/不删除；清组合后 Esc 才关闭。
    h.app.open_clear_data_dialog(); let _=h.settle(2); h.app.ime_preedit="pinyin".into(); h.app.ime_preedit_egui="pinyin".into(); h.tap(Key::Escape);
    assert!(h.app.clear_confirm_open && intact(&pop),"IME composing Esc 不取消危险确认也不删除"); h.app.ime_preedit.clear(); h.app.ime_preedit_egui.clear(); let _=h.idle(); h.tap(Key::Escape); assert!(!h.app.clear_confirm_open && intact(&pop));
    assert!(!h.app.clear_done_quit && h.app.exit_on_clear==false,"new_for_test 不真退出");
}

// ============================================================ 2. 确认后真实清理（临时 LOCALAPPDATA/工程）：appdata 整目录、已知 .orditex、诊断日志；保留用户原稿/未知目录/非日志；不重写、可重试、幂等
#[test]
fn confirmed_clear_removes_all_known_traces_keeps_user_docs_and_never_rewrites_appdata() {
    let _g=env_guard(); let mut h=H::new(); let pop=populate(&mut h,"execute");
    assert!(clear_data::is_own_metadata_dir(&pop.current.join(".orditex"))); assert!(!clear_data::is_own_metadata_dir(Path::new(".orditex"))); assert!(!clear_data::is_own_metadata_dir(Path::new(r"C:\.orditex"))); assert!(!clear_data::is_own_metadata_dir(&pop.current.join(".git"))); assert!(!clear_data::is_own_metadata_dir(&pop.appdata));
    let targets=clear_data::collect_user_data_targets(&h.app,None,Some(&pop.bin));
    assert_eq!(targets.dirs.len(),7,"appdata+当前工程+最近工程+最近文件旁+当前文稿旁+拆窗旁+browse：{:?}",targets.dirs); assert_eq!(targets.files.len(),3,"仅三个 orditex-*.log：{:?}",targets.files); assert_eq!(targets.total(),10);
    assert!(!targets.dirs.iter().any(|d|d.starts_with(&h.app.sidebar.browse.clone().unwrap().parent().unwrap().join("未知孤立工程"))),"未知工程不扫");
    assert!(!targets.files.iter().any(|f|f.ends_with("orditex.exe")||f.ends_with("orditex-cli.exe")||f.ends_with("other-app.log")||f.ends_with("orditex-not-a-log.txt")));
    let keep_bytes:Vec<(PathBuf,Vec<u8>)>=pop.keep_files.iter().map(|p|(p.clone(),std::fs::read(p).unwrap())).collect();
    let cfg_file=pop.appdata.join("config.json"); assert!(cfg_file.exists()); let cfg_bytes=std::fs::read(&cfg_file).unwrap();
    assert!(h.app.doc().dirty && h.app.detached.len()==1 && h.app.project.is_some(),"清前有打开工程/脏稿/拆窗");
    h.app.open_clear_data_dialog(); let out=h.settle(3); let txt=painted(&out); assert!(txt.contains("清空用户数据？") && txt.contains("清空并退出"));
    let hits=clear_data::hits(&h.ctx).expect("hits"); let _=h.click_at(hits.confirm.center()); let _=h.settle(3);
    assert!(h.app.clear_done_quit,"全部删除成功才置退出请求"); assert!(h.app.clear_error.is_none() && h.app.clear_failed.is_empty() && !h.app.clear_partial); assert!(!h.app.persist_to_disk && !h.app.hot_exit && h.app.clear_writes_disabled,"禁止退出前再持久化"); assert!(!h.app.clear_confirm_open);
    assert_eq!(h.app.exit_on_clear,false,"测试构建不真 process::exit");
    assert!(h.app.project.is_none() && h.app.detached.is_empty() && h.app.docs.len()==1 && h.app.doc().path.is_none() && h.app.doc().buffer.len_bytes()==0,"工程/拆窗/旧稿缓冲已丢，只剩内存空白稿");
    assert!(!pop.appdata.exists(),"整个 %LOCALAPPDATA%/orditex 应不存在"); assert!(!pop.appdata.join("config.json").exists()); assert!(!cfg_file.exists());
    for d in &pop.meta_dirs[1..] { assert!(!d.exists(),"已知 .orditex 应删除：{d:?}"); }
    for l in &pop.logs { assert!(!l.exists(),"exe 旁诊断日志应删除：{l:?}"); }
    for (p,b) in &keep_bytes { assert_eq!(&std::fs::read(p).unwrap_or_else(|_|panic!("用户/非目标文件被删 {p:?}")),b,"原文件字节不应变化：{p:?}"); }
    assert!(pop.unknown.join("project.json").exists(),"未知孤立工程的 .orditex 不属于已知位置，不误删");
    assert!(!matches!(std::fs::read(&cfg_file),Ok(b) if b==cfg_bytes));
    // 清后即使主动/自动持久化调用也绝不能重建 appdata 或任何日志/备份/回执。
    let _=h.settle(5); assert!(h.app.persist_config()); h.app.write_gui_status(99.0); h.app.save_session(); let _=h.settle(2);
    assert!(!pop.appdata.exists(),"已清 appdata 不得被 persist_config/gui-status/session 重建"); assert!(!pop.appdata.exists()); assert!(!pop.appdata.join("config.json").exists());
    for l in &pop.logs { assert!(!l.exists()); }
    // 幂等：再次清空不崩、仍成功，不触碰保留文件。
    assert!(h.app.execute_clear_user_data(),"再次清空空集合也应成功"); assert!(h.app.clear_done_quit);
    for (p,b) in &keep_bytes { assert_eq!(&std::fs::read(p).unwrap(),b); }
    // 真实用户目录未被测试改写：本测试 LOCALAPPDATA 仅临时 root；删除临时根收尾。
    let local=std::env::var("LOCALAPPDATA").unwrap(); assert!(Path::new(&local).starts_with(std::env::temp_dir()),"LOCALAPPDATA 被隔离到临时目录：{local}"); let _=std::fs::remove_dir_all(std::env::temp_dir().join(format!("orditex-clear-{}-execute",std::process::id())));
}

// ============================================================ 3. 双 exe 自包含：内嵌拼写词表与文件加载同词数/同判定；注册/卸载纯计划；GUI 默认拼写非空
#[test]
fn embedded_dictionary_and_builtin_association_plan_are_self_contained() {
    use orditex_spell::SpellChecker;
    let dict=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../orditex-spell/dict");
    let from_file=SpellChecker::load(&dict); let embedded=SpellChecker::from_embedded();
    assert!(embedded.word_count()>3000,"内嵌常用词表应非空：{}",embedded.word_count()); assert_eq!(embedded.word_count(),from_file.word_count(),"内嵌与 en_common.dic 文件加载词条数一致");
    for good in ["the","project","computer","language"] { assert!(embedded.is_known(good),"内嵌应认识 {good}"); }
    for bad in ["teh","heloo","qzxv"] { let hits=embedded.check(&format!("This is {bad} test")); assert!(hits.iter().any(|m|m.word.eq_ignore_ascii_case(bad)),"内嵌应标记错词 {bad}: {hits:?}"); assert_eq!(embedded.is_known(bad),from_file.is_known(bad)); }
    let mut h=H::new(); assert_eq!(h.app.spell.word_count(),embedded.word_count(),"GUI 默认加载的拼写器词表非空且与内嵌一致（无外置资源也可用）");
    use orditex_gui::associate::{self,AssocAction,RegData};
    assert_eq!(associate::parse_action(&["--install".into()]),Some(AssocAction::Install)); assert_eq!(associate::parse_action(&["--register".into()]),Some(AssocAction::Install));
    assert_eq!(associate::parse_action(&["--uninstall".into()]),Some(AssocAction::Uninstall)); assert_eq!(associate::parse_action(&["--unregister".into()]),Some(AssocAction::Uninstall));
    assert_eq!(associate::parse_action(&[]),None); assert_eq!(associate::parse_action(&["file.md".into()]),None,"普通文件参数仍交给GUI");
    let exe=PathBuf::from(r"C:\Apps\orditex\orditex.exe"); let entries=associate::install_entries(&exe); assert_eq!(entries.len(),9);
    let get=|key:&str,val:Option<&str>|entries.iter().find(|e|e.key==key&&e.value.as_deref()==val).map(|e|match &e.data{RegData::Sz(s)=>s.as_str()});
    assert_eq!(get("Orditex.md",None),Some("Markdown 文档")); assert_eq!(get("Orditex.md\\DefaultIcon",None),Some(r"C:\Apps\orditex\orditex.exe,0"));
    assert_eq!(get("Orditex.md\\shell\\open\\command",None),Some("\"C:\\Apps\\orditex\\orditex.exe\" \"%1\""));
    assert_eq!(get("Applications\\orditex.exe\\shell\\open\\command",None),Some("\"C:\\Apps\\orditex\\orditex.exe\" \"%1\""));
    for ext in [".md",".markdown"] { assert_eq!(get(&format!("{ext}\\OpenWithProgids"),Some("Orditex.md")),Some(""),"OpenWithProgids {ext}"); }
    for ext in [".md",".markdown",".txt"] { assert_eq!(get("Applications\\orditex.exe\\SupportedTypes",Some(ext)),Some(""),"SupportedTypes {ext}"); }
    assert_eq!(associate::uninstall_keys(),["Orditex.md","Applications\\orditex.exe"]); assert_eq!(associate::uninstall_values(),[(".md\\OpenWithProgids","Orditex.md"),(".markdown\\OpenWithProgids","Orditex.md")]);
    // 本测试不调 install/uninstall，真实注册表零写入；仅验证内建参数计划。
    let script=std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/package.ps1")).unwrap();
    assert!(script.contains("$staged.Count -ne 2") && script.contains("orditex-cli.exe") && !script.contains("Copy-Item \"assets\\orditex.ico\"") && !script.contains("Copy-Item $installPath"),"package.ps1 只打两个自包含exe");
}


// ============================================================ AUD-B01 回归：重解析点永不跟随（appdata / .orditex / 日志 / 嵌套 junction）
fn mklink_junction(link: &Path, target: &Path) {
    if let Some(p) = link.parent() { std::fs::create_dir_all(p).unwrap(); }
    let out = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().expect("run mklink /J");
    assert!(out.status.success(), "mklink /J 失败 link={link:?} target={target:?}: {}", String::from_utf8_lossy(&out.stderr));
    let md = std::fs::symlink_metadata(link).unwrap();
    assert!(md.file_type().is_symlink(), "junction 必须被 symlink_metadata 识别为链接：{link:?}");
}
fn sentinel_files(dir: &Path) -> (Vec<u8>, Vec<u8>) {
    let a = b"DO-NOT-DELETE: precious sentinel outside known scope\n\x00\xff".to_vec();
    let b = vec![0x5Au8; 4096];
    write_file(&dir.join("precious.txt"), &a);
    write_file(&dir.join("nested/archive.bin"), &b);
    (a, b)
}
fn assert_sentinels(dir: &Path, a: &[u8], b: &[u8], who: &str) {
    assert_eq!(std::fs::read(dir.join("precious.txt")).unwrap_or_else(|e| panic!("{who}: 哨兵 precious.txt 被删/动：{e}")), a, "{who}: precious.txt 字节必须不变");
    assert_eq!(std::fs::read(dir.join("nested/archive.bin")).unwrap_or_else(|e| panic!("{who}: 哨兵 archive.bin 被删/动：{e}")), b, "{who}: nested/archive.bin 字节必须不变");
}

#[test]
fn clear_never_follows_reparse_points_for_appdata_orditex_and_logs() {
    let _g = env_guard();
    let b = base("reparse");

    // ---- 1) appdata 本身是 junction：拒绝删除并报错，不解除也不跟随；零删除不标 partial。
    let victim_app = b.join("victim-appdata-direct");
    let (va, vb) = sentinel_files(&victim_app);
    let local1 = b.join("local1"); std::fs::create_dir_all(&local1).unwrap();
    let appdata_link = local1.join("orditex");
    mklink_junction(&appdata_link, &victim_app);
    unsafe { std::env::set_var("LOCALAPPDATA", &local1); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    let mut h = H::new();
    let bin_empty = b.join("fake-bin-empty"); std::fs::create_dir_all(&bin_empty).unwrap();
    h.app.clear_exe_dir_override = Some(bin_empty.clone());
    let targets = clear_data::collect_user_data_targets(&h.app, None, Some(&bin_empty));
    assert_eq!(targets.dirs, vec![appdata_link.clone()], "采集结果必须是 appdata 链接的词法路径本身，不能 canonicalize 成 junction 目标");
    assert!(!targets.dirs.iter().any(|p| p.ends_with("victim-appdata-direct")), "采集不能返回解析后的目标");
    let before_cwd = std::env::current_dir().unwrap();
    assert!(!h.app.execute_clear_user_data(), "appdata 是重解析点：清空必须失败，不能当成已清空退出");
    assert!(!h.app.clear_done_quit && !h.app.clear_partial, "拒绝跟随且未删任何东西：不应置退出/部分完成");
    let err = h.app.clear_error.clone().unwrap_or_default();
    assert!(err.contains("appdata") && (err.contains("重解析") || err.contains("junction") || err.contains("链接")), "错误应说明 appdata 是重解析点被拒绝：{err}");
    assert!(err.contains("未删除任何用户内容"), "零删除时错误文案应如实说未删除任何内容：{err}");
    assert_eq!(h.app.clear_failed, vec![appdata_link.clone()], "失败项应是链接路径本身");
    assert!(std::fs::symlink_metadata(&appdata_link).is_ok(), "appdata 链接本身也必须保留（拒绝删除，不是解除链接）");
    assert_sentinels(&victim_app, &va, &vb, "appdata 本身是 junction");
    assert!(!h.app.execute_clear_user_data(), "重试仍须拒绝跟随 appdata 重解析点");
    assert_sentinels(&victim_app, &va, &vb, "appdata junction 重试后");
    // 明确取消：显示零删除警告、释放计划、内存保持可用。
    h.app.open_clear_data_dialog(); let _ = h.settle(2); h.tap(Key::Escape);
    assert!(!h.app.clear_confirm_open && h.app.clear_plan.is_none() && !h.app.clear_partial);
    let out = h.idle();
    assert!(h.app.toasts.iter().any(|t| t.error && t.text.contains("未删除任何用户内容")), "取消后应有可见的零删除说明：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    let _ = painted(&out);
    assert_eq!(std::env::current_dir().unwrap(), before_cwd);
    std::fs::remove_dir(&appdata_link).expect("解除测试自建 appdata junction 本身");
    assert_sentinels(&victim_app, &va, &vb, "解除测试 junction 后");

    // ---- 2) 普通 appdata 里嵌套 junction + .orditex 本身是 junction + 日志是文件符号链接：
    // 只解除链接本身、绝不动目标；普通自有内容与普通日志正常删除；原稿保留。
    let victim_nested = b.join("victim-appdata-nested");
    let (na, nb) = sentinel_files(&victim_nested);
    let local2 = b.join("local2"); let appdata = local2.join("orditex"); std::fs::create_dir_all(&appdata).unwrap();
    write_file(&appdata.join("config.json"), b"{\"zoom\":1.0}");
    write_file(&appdata.join("cache/ui.bin"), b"cache");
    mklink_junction(&appdata.join("pin"), &victim_nested);

    let proj = b.join("proj-with-junction"); std::fs::create_dir_all(&proj).unwrap();
    let original = "# 原稿正文\n不能删\n".as_bytes().to_vec(); write_file(&proj.join("原稿.md"), &original);
    let victim_meta = b.join("victim-meta"); let (ma, mb) = sentinel_files(&victim_meta);
    let meta_link = proj.join(".orditex");
    mklink_junction(&meta_link, &victim_meta);

    let bin = b.join("fake-bin-links"); std::fs::create_dir_all(&bin).unwrap();
    for n in ["orditex-crash.log", "orditex-ipc.log", "keep.txt", "other-app.log"] { write_file(&bin.join(n), format!("file {n}").as_bytes()); }
    let log_target = b.join("outside-log-sentinel.txt");
    let log_bytes = b"SENTINEL-LOG-TARGET-DO-NOT-DELETE\x00\xff".to_vec(); write_file(&log_target, &log_bytes);
    let log_link = bin.join("orditex-drag.log");
    // 优先真实文件符号链接；若当前测试令牌没有 SeCreateSymbolicLinkPrivilege（os error 1314），
    // 退回同名目录 junction —— 对 symlink_metadata/push_existing_file/unlink 而言都是重解析点，同样验证不跟随。
    let mut file_link_ok = std::os::windows::fs::symlink_file(&log_target, &log_link).is_ok();
    if !file_link_ok {
        // 某些未提权测试令牌下 Rust CreateSymbolicLink 返回 1314；借 PowerShell 的 New-Item 建真实文件符号链接再验证。
        let script = format!("New-Item -ItemType SymbolicLink -Path '{}' -Target '{}' -Force | Out-Null", log_link.display(), log_target.display());
        file_link_ok = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false) && std::fs::symlink_metadata(&log_link).is_ok();
    }
    let (log_check_path, log_check_bytes) = if file_link_ok {
        (log_target.clone(), log_bytes.clone())
    } else {
        let log_dir = b.join("outside-log-dir-sentinel");
        write_file(&log_dir.join("precious.bin"), &log_bytes);
        mklink_junction(&log_link, &log_dir);
        (log_dir.join("precious.bin"), log_bytes.clone())
    };
    assert!(std::fs::symlink_metadata(&log_link).unwrap().file_type().is_symlink());

    unsafe { std::env::set_var("LOCALAPPDATA", &local2); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    h.app.clear_exe_dir_override = Some(bin.clone());
    h.app.recent = vec![orditex_gui::session::RecentProject { path: proj.to_string_lossy().into_owned(), title: "proj".into(), opened_at: 1, tabs: 0 }];
    let targets = clear_data::collect_user_data_targets(&h.app, None, Some(&bin));
    assert_eq!(targets.dirs.len(), 2, "应命中 appdata 与 .orditex 两个目录目标：{:?}", targets.dirs);
    assert!(targets.dirs.contains(&appdata), "appdata 词法路径：{:?}", targets.dirs);
    assert!(targets.dirs.contains(&meta_link), ".orditex 词法链接路径：{:?}", targets.dirs);
    assert!(!targets.dirs.iter().any(|p| p.ends_with("victim-appdata-nested") || p.ends_with("victim-meta")), "目录目标绝不能是 junction 解析后的哨兵目录：{:?}", targets.dirs);
    assert_eq!(targets.files.len(), 3, "普通日志 2 + 日志链接本身 1：{:?}", targets.files);
    assert!(targets.files.contains(&log_link), "日志链接按链接本身入列：{:?}", targets.files);
    assert!(!targets.files.contains(&log_target) && !targets.files.contains(&log_check_path), "日志链接目标不得入列");
    assert!(h.app.execute_clear_user_data(), "全部原目标已处理（含只解除链接的项）应成功：{:?}", h.app.clear_error);
    assert!(h.app.clear_done_quit && h.app.clear_error.is_none() && !h.app.clear_partial);
    assert!(!appdata.exists(), "普通 appdata 根应删除");
    assert!(std::fs::symlink_metadata(&meta_link).is_err(), ".orditex junction 应只解除链接本身");
    assert_eq!(std::fs::read(proj.join("原稿.md")).unwrap(), original, "原稿字节不变");
    assert_sentinels(&victim_nested, &na, &nb, "appdata 内嵌套 junction");
    assert_sentinels(&victim_meta, &ma, &mb, ".orditex junction");
    assert!(std::fs::symlink_metadata(&log_link).is_err(), "日志符号链接本身应解除");
    assert_eq!(std::fs::read(&log_check_path).unwrap(), log_check_bytes, "日志链接目标文件字节必须不变");
    assert!(!bin.join("orditex-crash.log").exists() && !bin.join("orditex-ipc.log").exists(), "普通 orditex 日志应删除");
    assert!(bin.join("keep.txt").exists() && bin.join("other-app.log").exists(), "非目标文件保留");
    let _ = std::fs::remove_dir_all(&b);
}

// ============================================================ AUD-M01 回归：失败保留内存草稿/正常保存与持久化、部分删除如实报告、取消可见警告
fn fail_fixture(b: &Path, tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let local = b.join(format!("{tag}-local"));
    let appdata = local.join("orditex"); std::fs::create_dir_all(&appdata).unwrap();
    write_file(&appdata.join("config.json"), b"{\"zoom\":1.0}");
    write_file(&appdata.join("keep.dat"), b"existing user data in appdata");
    write_file(&appdata.join("cache/ui.bin"), b"cache-bytes");
    let proj = b.join(format!("{tag}-proj"));
    write_file(&proj.join("原稿.md"), "# 原稿正文\n不能删\n".as_bytes());
    let _ = orditex_store::Project::create(&proj, "原稿工程").unwrap();
    let bin = b.join(format!("{tag}-bin")); std::fs::create_dir_all(&bin).unwrap();
    write_file(&bin.join("orditex-crash.log"), b"crash log");
    write_file(&bin.join("keep.txt"), b"not ours");
    unsafe { std::env::set_var("LOCALAPPDATA", &local); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    (local, appdata, proj, bin)
}

#[test]
fn clear_failure_keeps_dirty_draft_and_partial_truth_then_cancel_stays_visible() {
    let _g = env_guard();
    let b = base("fail-cancel");
    let orig_cwd = std::env::current_dir().unwrap();
    let (_local, appdata, proj, bin) = fail_fixture(&b, "m01");
    let original_doc = std::fs::read(proj.join("原稿.md")).unwrap();
    let mut h = H::new();
    h.app.persist_to_disk = true;
    h.app.clear_exe_dir_override = Some(bin.clone());
    h.app.docs[0].show_welcome = false;
    h.app.docs[0].title = "未保存草稿.md".into();
    h.app.docs[0].buffer = DocBuffer::from_text("UNSAVED-SENSITIVE-草稿-7f3a".into());
    h.app.docs[0].dirty = true;
    h.app.project = Some(Project::open(&proj).unwrap());
    h.app.recent = vec![orditex_gui::session::RecentProject { path: proj.to_string_lossy().into_owned(), title: "原稿工程".into(), opened_at: 1, tabs: 1 }];
    let before_text = h.doc_text();
    assert_eq!(before_text, "UNSAVED-SENSITIVE-草稿-7f3a");

    // 进程 cwd 进入 appdata 根：子项可删，但根目录本身不能删除（真实 Windows 目录占用，不是注入假标志）。
    unsafe { std::env::set_current_dir(&appdata).unwrap(); }
    let ok = h.app.execute_clear_user_data();
    unsafe { std::env::set_current_dir(&orig_cwd).unwrap(); }
    assert!(!ok && !h.app.clear_done_quit, "根目录未能删除：不能宣称成功或退出");
    // ---- 内存草稿/工程与正常持久化能力必须保留
    assert_eq!(h.doc_text(), before_text, "失败后内存中的 dirty 草稿文本必须逐字保留");
    assert!(h.app.doc().dirty && h.app.doc().title == "未保存草稿.md" && h.app.doc().path.is_none(), "失败不能丢标题、不能清 dirty");
    assert!(h.app.project.is_some(), "失败后工程句柄应保留");
    assert!(h.app.persist_to_disk, "失败不应停用正常持久化 persist_to_disk");
    assert!(!h.app.clear_writes_disabled, "失败不应永久禁止写盘");
    let after_fail_text = h.doc_text();
    // ---- 如实报告：config.json/keep.dat/cache 已经被删，只是根目录删不掉 => 部分已删且列出失败位置
    assert!(!appdata.join("config.json").exists() && !appdata.join("keep.dat").exists() && !appdata.join("cache").exists(), "夹具前提：子项确已删除");
    assert!(appdata.exists(), "夹具前提：appdata 根目录仍存在");
    assert!(h.app.clear_partial, "子项已删但根失败：clear_partial 必须为 true，不能谎称整项未删");
    assert_eq!(h.app.clear_failed, vec![appdata.clone()], "失败项/重试待办应包含原 appdata 根路径");
    let err = h.app.clear_error.clone().unwrap_or_default();
    assert!(err.contains("已删除部分用户数据") && err.contains("未能完全删除"), "中文错误文案应如实说明部分已删：{err}");
    assert!(err.contains(&appdata.to_string_lossy().replace('/', "\\").to_string()) || err.contains("orditex"), "错误文案应给出失败路径：{err}");
    assert!(!proj.join(".orditex").exists(), "原目标中未失败的部分（.orditex）应已删除");
    assert!(!bin.join("orditex-crash.log").exists() && bin.join("keep.txt").exists(), "原日志目标应删除，非目标保留");
    assert_eq!(std::fs::read(proj.join("原稿.md")).unwrap(), original_doc, "用户原稿字节不变");
    let plan = h.app.clear_plan.as_ref().expect("失败后应保留冻结计划");
    assert_eq!(plan.pending.dirs, vec![appdata.clone()], "pending 只保留原始失败目标");
    assert!(plan.pending.files.is_empty(), "已成功的日志目标不得留在 pending");
    assert!(plan.frozen.total() > plan.pending.total(), "frozen 是完整原目标集合");
    // ---- 失败后正常保存/持久化仍可用：配置可写回（之前被删的 config.json 可重建）且 dirty 草稿可另存到别处
    assert!(h.app.persist_config(), "失败后配置持久化应仍可用");
    assert!(appdata.join("config.json").exists(), "persist_config 应能正常写回 config.json");
    // 打开对话框：仍显示同一失败错误 + 待重试计数；随后明确取消（Esc）
    h.app.open_clear_data_dialog(); let out = h.settle(3); let txt = painted(&out);
    assert!(txt.contains("已删除部分用户数据"), "重试对话框应保留可见错误：{txt}");
    assert!(txt.contains("待重试：仍有 1 个数据目录、0 个诊断日志未清理"), "重试应显示冻结的待办数量：{txt}");
    h.tap(Key::Escape);
    assert!(!h.app.clear_confirm_open && h.app.clear_plan.is_none() && h.app.clear_failed.is_empty() && h.app.clear_error.is_none(), "明确取消后释放重试 UI 状态");
    assert!(h.app.clear_partial, "已部分删除的历史事实在取消后仍应保留标记");
    let out = h.settle(2); let txt = painted(&out);
    assert!(h.app.toasts.iter().any(|t| t.error && t.text.contains("已取消清空") && t.text.contains("部分用户数据已被删除") && t.text.contains("另存")), "取消应产生可见的部分清除警告：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert!(txt.contains("部分用户数据已被删除"), "警告必须实际画在屏幕上：{txt}");
    assert_eq!(h.doc_text(), after_fail_text, "取消后内存草稿仍在");
    assert!(h.app.doc().dirty && h.app.project.is_some(), "取消后 dirty 状态与工程句柄仍在");
    assert!(h.app.persist_to_disk && !h.app.clear_writes_disabled, "取消后持久化未被停用");
    // 取消后允许保存到别处（正常 Save 通路，能落盘并清 dirty）
    let elsewhere = b.join("saved-elsewhere.md");
    h.app.doc_mut().path = Some(elsewhere.clone());
    assert!(h.app.doc_mut().save(), "取消后 dirty 草稿应能正常另存：{:?}", h.app.doc().save_error);
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "UNSAVED-SENSITIVE-草稿-7f3a");
    assert!(!h.app.doc().dirty);
    assert_eq!(std::fs::read(proj.join("原稿.md")).unwrap(), original_doc, "用户原稿字节始终不变");
    let _ = std::fs::remove_dir_all(&b);
}

// ============================================================ AUD-M02 回归：冻结目标/只重试原失败集合/不依赖已清空的 docs/recent/覆盖全部原目标
#[test]
fn clear_retry_uses_frozen_pending_not_recollected_clues_and_requires_all_original_targets() {
    use std::os::windows::fs::OpenOptionsExt;
    let _g = env_guard();
    let b = base("retry-frozen");
    let (_local, appdata, proj, bin) = fail_fixture(&b, "m02");
    let original_doc = std::fs::read(proj.join("原稿.md")).unwrap();
    let mut h = H::new();
    h.app.lang = orditex_gui::i18n::Lang::En;
    h.app.persist_to_disk = true;
    h.app.clear_exe_dir_override = Some(bin.clone());
    h.app.docs[0].show_welcome = false;
    h.app.docs[0].title = "UNSAVED-RETRY.md".into();
    h.app.docs[0].buffer = DocBuffer::from_text("UNSAVED-RETRY-SENSITIVE-CONTENT".into());
    h.app.docs[0].dirty = true;
    // 关键 M02 场景：这个 .orditex 只由「已打开文稿的 path」发现，recent 里没有它，project 句柄也不指向它。
    h.app.docs[0].path = Some(proj.join("原稿.md"));
    h.app.recent.clear();
    // 用独占读句柄锁住 .orditex/project.json：第一次删它一定失败；其余目标（appdata、日志）会成功/部分成功。
    let locked_file = proj.join(".orditex").join("project.json");
    assert!(locked_file.is_file(), "Project::create 应生成 project.json");
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked_file).unwrap();

    let ok = h.app.execute_clear_user_data();
    assert!(!ok && !h.app.clear_done_quit, "仍有原目标未删成：不得成功退出");
    assert!(h.app.clear_partial, "appdata 与日志已实际删除：必须标部分完成");
    assert_eq!(h.app.clear_failed, vec![proj.join(".orditex")], "失败项应仅为被锁的 .orditex 原目标");
    let err = h.app.clear_error.clone().unwrap_or_default();
    assert!(err.contains("Some user data was already deleted") && err.contains("could not be fully removed"), "英文部分删除错误文案：{err}");
    assert!(err.contains("failed at:") && err.contains("project.json"), "English error should include actual failure path project.json: {err}");
    assert!(err.contains("saved elsewhere") && err.contains("cancel"), "English error should mention save elsewhere/cancel options: {err}");
    // 失败后的内存状态：草稿仍逐字保留、dirty、仍可正常保存；持久化开关未停用。
    assert_eq!(h.doc_text(), "UNSAVED-RETRY-SENSITIVE-CONTENT");
    assert!(h.app.doc().dirty && h.app.persist_to_disk && !h.app.clear_writes_disabled);
    assert_eq!(h.app.clear_plan.as_ref().unwrap().pending.dirs, vec![proj.join(".orditex")], "pending 只含原始失败目标");
    assert!(!appdata.exists(), "夹具前提：首次 appdata 已整目录成功删除");
    assert!(!bin.join("orditex-crash.log").exists(), "夹具前提：首次日志已成功删除");
    assert!(locked_file.exists(), "夹具前提：.orditex/project.json 仍被独占句柄锁住");
    // 模拟第一次失败后「只存在于打开文稿路径的线索消失」：清掉 path/title（草稿正文与 dirty 保留）、recent 仍为空。
    h.app.docs[0].path = None;
    h.app.docs[0].title = "UNSAVED-RETRY.md".into();
    h.app.recent.clear();
    // 解锁；此时原失败项 .orditex 已没有任何 app 线索可重新收集。
    drop(lock);
    // 重试期间新增/重现的目标（不在冻结清单里）：重试绝不能重新收集并顺带删除它们。
    write_file(&appdata.join("new-after-failure.dat"), b"recreated appdata after failure - not in frozen plan");
    let late = b.join("late-project"); write_file(&late.join("late.md"), b"# late\n");
    let late_meta = late.join(".orditex"); write_file(&late_meta.join("project.json"), b"{\"late\":true}");
    h.app.recent.push(orditex_gui::session::RecentProject { path: late.to_string_lossy().into_owned(), title: "late".into(), opened_at: 2, tabs: 0 });
    let late_log = bin.join("orditex-late.log"); write_file(&late_log, b"late log created after first failure");
    // 真正重试：只处理冻结的 pending（原 .orditex），不重收新目标。
    assert!(h.app.execute_clear_user_data(), "解除占用后重试应成功：{:?}", h.app.clear_error);
    assert!(h.app.clear_done_quit && h.app.clear_error.is_none() && h.app.clear_failed.is_empty() && !h.app.clear_partial, "全部原目标覆盖后才置成功并清掉部分标记");
    assert!(h.app.clear_plan.is_none(), "成功后释放冻结计划");
    assert!(!proj.join(".orditex").exists(), "原失败目标 .orditex 必须在重试中被删除（即使 docs.path/recent 已无线索）");
    assert_eq!(std::fs::read(proj.join("原稿.md")).unwrap(), original_doc, "原稿字节不变");
    assert!(appdata.join("new-after-failure.dat").exists(), "重试只处理 pending；失败后重现的 appdata 不在原冻结清单，不应被新收集删除");
    assert!(late_meta.join("project.json").exists(), "重试不得重新收集 recent 里的新 .orditex 目标");
    assert!(late_log.exists(), "重试不得重新收集新日志目标");
    assert!(bin.join("keep.txt").exists(), "非目标保留");
    // 成功后此刻才提交：草稿被清空为空白稿；测试构建不 process::exit。
    assert_eq!(h.app.docs.len(), 1);
    assert!(h.app.doc().buffer.len_bytes() == 0 && h.app.doc().path.is_none(), "成功后才清空内存稿并置空白稿");
    assert!(h.app.clear_writes_disabled && !h.app.persist_to_disk, "成功后才停用持久化");
    let _ = std::fs::remove_dir_all(&b);
}


// ============================================================ AUD-M01/M02 补充：cwd 占用根目录 -> 解除后重试只删原失败根，最终无原目标
#[test]
fn clear_root_lock_retry_after_release_finishes_original_targets_and_commits_only_then() {
    let _g = env_guard();
    let b = base("retry-root");
    let orig_cwd = std::env::current_dir().unwrap();
    let (_local, appdata, proj, bin) = fail_fixture(&b, "root");
    let original_doc = std::fs::read(proj.join("原稿.md")).unwrap();
    let mut h = H::new();
    h.app.persist_to_disk = true;
    h.app.clear_exe_dir_override = Some(bin.clone());
    h.app.docs[0].show_welcome = false;
    h.app.docs[0].title = "ROOT-LOCK-DRAFT.md".into();
    h.app.docs[0].buffer = DocBuffer::from_text("ROOT-LOCK-SENSITIVE-保持到重试成功".into());
    h.app.docs[0].dirty = true;
    unsafe { std::env::set_current_dir(&appdata).unwrap(); }
    let ok = h.app.execute_clear_user_data();
    unsafe { std::env::set_current_dir(&orig_cwd).unwrap(); }
    assert!(!ok && !h.app.clear_done_quit);
    assert!(h.app.clear_partial && h.app.clear_failed == vec![appdata.clone()]);
    assert!(appdata.exists() && !appdata.join("keep.dat").exists(), "根目录留下、子项已删（真实部分完成）");
    assert_eq!(h.doc_text(), "ROOT-LOCK-SENSITIVE-保持到重试成功");
    assert!(h.app.doc().dirty && h.app.persist_to_disk && !h.app.clear_writes_disabled && !h.app.clear_done_quit, "失败期间未提交清空：草稿/写盘仍在");
    // 解除 cwd 占用后直接重试：只处理 pending 的原 appdata 根，不再碰其他已成功/新出现的目标。
    write_file(&bin.join("orditex-after-unlock.log"), b"new log not in frozen plan");
    assert!(h.app.execute_clear_user_data(), "解除占用后重试应成功：{:?}", h.app.clear_error);
    assert!(h.app.clear_done_quit && h.app.clear_error.is_none() && h.app.clear_failed.is_empty() && !h.app.clear_partial && h.app.clear_plan.is_none());
    assert!(!appdata.exists(), "原失败根必须在重试中删除，最终无原目标残留");
    assert!(bin.join("orditex-after-unlock.log").exists(), "重试不重新收集新目标");
    assert!(bin.join("keep.txt").exists());
    assert_eq!(std::fs::read(proj.join("原稿.md")).unwrap(), original_doc, "用户原稿字节不变");
    // 成功后才提交：dirty 草稿被清空为内存空白稿，持久化停用，测试构建不真退出。
    assert_eq!(h.app.docs.len(), 1);
    assert!(h.app.doc().buffer.len_bytes() == 0 && h.app.doc().path.is_none() && !h.app.doc().dirty);
    assert!(h.app.clear_writes_disabled && !h.app.persist_to_disk);
    let _ = std::fs::remove_dir_all(&b);
}
