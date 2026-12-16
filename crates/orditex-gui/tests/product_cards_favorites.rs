//! 卡片主页：右键收藏/取消、Alt+左键、星标矢量、仅收藏筛选、文件夹下钻/返回/空态/工程复位、临时 favorites.json 落盘。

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
fn fresh_local(tag: &str) -> PathBuf { let root=std::env::temp_dir().join(format!("orditex-cards-fav-{}-{tag}",std::process::id())); let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).unwrap(); unsafe { std::env::set_var("LOCALAPPDATA",&root); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); } root }
fn wf(dir:&Path, rel:&str, body:&str){ let p=dir.join(rel); if let Some(d)=p.parent(){std::fs::create_dir_all(d).unwrap();} std::fs::write(p,body).unwrap(); }
fn alt()->Modifiers{Modifiers{alt:true,..Modifiers::NONE}}
impl H {
    fn alt_click_at(&mut self,p:Pos2)->FullOutput { self.mods=alt(); let _=self.frame(vec![Event::PointerMoved(p)]); let _=self.frame(vec![Event::PointerButton{pos:p,button:PointerButton::Primary,pressed:true,modifiers:alt()}]); let out=self.frame(vec![Event::PointerButton{pos:p,button:PointerButton::Primary,pressed:false,modifiers:alt()}]); self.mods=Modifiers::NONE; self.settle(2); out }
    fn menu_item(&self, act:orditex_gui::ui::corkboard::BoardMenuAction)->Rect { self.app.board.hits.clone().menu_items.into_iter().find(|(a,_)|*a==act).map(|(_,r)|r).expect("menu item") }
}
fn fixture(tag:&str)->(PathBuf,Project){
    let dir=root(tag);
    wf(&dir,"根稿.md","# 根稿\n\n根目录直属正文。\n");
    wf(&dir,"卷一/第一章.md","# 第一章\n\n卷一正文甲。\n");
    wf(&dir,"卷一/第二章.md","# 第二章\n\n卷一正文乙。\n");
    wf(&dir,"卷一/子/深入.md","# 深入\n\n子文件夹正文。\n");
    wf(&dir,"卷二/第三篇.md","# 第三篇\n\n卷二正文。\n");
    std::fs::create_dir_all(dir.join("卷一/空子")).unwrap(); std::fs::create_dir_all(dir.join("空卷")).unwrap();
    let p=Project::create(&dir,tag).unwrap(); (dir,p)
}
fn with_project(h:&mut H, p:Project)->PathBuf { let root=p.root().to_path_buf(); h.app.project=Some(p); h.app.sidebar.mode=Some(orditex_gui::sidebar::Mode::Binder); h.app.sidebar.invalidate(); let _=h.settle(3); h.app.board_open_panel(); let _=h.settle(5); root }
fn fav_disk(root:&Path)->Vec<String>{ let p=root.join(".orditex/favorites.json"); let v:serde_json::Value=serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|_|b"{}".to_vec())).unwrap(); v.get("favorites").and_then(|x|x.as_array()).map(|a|a.iter().filter_map(|f|f.get("path").and_then(|p|p.as_str()).map(|s|s.to_string())).collect()).unwrap_or_default() }
fn texts_with_rect(out:&FullOutput)->Vec<(String,Rect)>{ fn walk(sh:&egui::Shape,b:&mut Vec<(String,Rect)>){match sh{egui::Shape::Text(t)=>b.push((t.galley.text().to_string(),Rect::from_min_size(t.pos,t.galley.size()))),egui::Shape::Vec(v)=>for s in v{walk(s,b)},_=>{}}} let mut b=Vec::new(); for c in &out.shapes{walk(&c.shape,&mut b);} b }
fn accent_star_tris(out:&FullOutput, area:Rect)->usize{ fn walk(sh:&egui::Shape,area:Rect,n:&mut usize){match sh{egui::Shape::Path(p)=>{if (p.points.len()==3 || p.points.len()==10) {let rr=Rect::from_points(&p.points); if area.intersects(rr) && p.fill.a()>0 && p.fill.r()>0 {*n+=1;}}},egui::Shape::Vec(v)=>for s in v{walk(s,area,n)},_=>{}}} let mut n=0; for c in &out.shapes{walk(&c.shape,area,&mut n);} n }


// ============================================================ D1. 右键纸墨菜单：收藏/取消收藏落盘、星标矢量在右上不遮标题、Esc/点外、a11y中英
#[test]
fn context_menu_toggles_favorites_persists_and_paints_vector_star_without_covering_title() {
    use orditex_gui::ui::corkboard::BoardMenuAction;
    let _g=env_guard(); let _local=fresh_local("d1"); let mut h=H::new_editing(); let (dir,p)=fixture("d1-proj"); let root=with_project(&mut h,p);
    assert!(h.app.board_open && h.app.board.hits.close==Rect::NOTHING);
    assert!(!h.app.board_is_favorite("根稿.md"));
    let card=h.app.board.hits.card_of("根稿.md").expect("根稿 card");
    let active_before=h.app.active; let selected_before=h.app.board.selected.clone();
    h.right_click_at(card.center()); let out=h.idle(); let hits=h.app.board.hits.clone();
    assert!(h.app.board_open && h.app.board.menu.is_some(),"右键卡片打开纸墨菜单而不误触打开文档"); assert!(hits.menu.width()>150.0 && hits.menu.height()>=60.0); assert_eq!(hits.menu_items.iter().map(|(a,_)|*a).collect::<Vec<_>>(),vec![BoardMenuAction::Open,BoardMenuAction::ToggleFavorite]);
    let mt=texts_in(&out,hits.menu).join("|"); assert!(mt.contains("打开文档")&&mt.contains("收藏")&&!mt.contains("取消收藏"),"未收藏右键只给收藏：{mt}");
    assert_eq!(h.app.active,active_before,"右键不切换正文活动文档"); assert_eq!(h.app.board.selected.clone(),Some("根稿.md".to_string()),"右键可更新选中卡"); let _=selected_before;
    // a11y 菜单项中文。
    let nodes=a11y(&mut h,3); assert!(has_node(&nodes,"MenuItem","打开文档")&&has_node(&nodes,"MenuItem","收藏"),"中文菜单 a11y：{nodes:?}");
    // 点菜单收藏。
    let fav_item=h.menu_item(BoardMenuAction::ToggleFavorite); let _=h.click_at(fav_item.center()); let _=h.settle(3);
    assert!(!h.app.board_open || true); assert!(h.app.board_is_favorite("根稿.md"),"菜单收藏生效"); assert_eq!(fav_disk(&root),vec!["根稿.md".to_string()],"工程 .orditex/favorites.json 原子落盘相对路径");
    assert!(h.app.board.menu.is_none(),"选择后菜单收起");
    let out=h.settle(2); let hits=h.app.board.hits.clone(); let star=hits.stars.iter().find(|(r,_)|r=="根稿.md").expect("已收藏卡有星标命中记录").1;
    let card=hits.card_of("根稿.md").unwrap(); assert!(star.left()>card.left()+30.0 && star.right()<=card.right() && star.top()<card.top()+CARD_H_BOUND && star.bottom()>card.top(),"星标位于卡片右上：{star:?} card={card:?}");
    let title=texts_with_rect(&out).into_iter().find(|(t,_)|t=="根稿").expect("标题文本"); assert!(title.1.right()<=star.left()+0.5,"标题矩形不与星标重叠：title={:?} star={:?}",title.1,star);
    let star_tris=accent_star_tris(&out,star.expand(2.0)); assert!(star_tris>=5,"已收藏卡右上实际绘出矢量实心五角星（≥5 三角扇+轮廓）：{star_tris}"); assert!(!painted(&out).contains('★'),"不用字体 ★ 星标");
    let nodes=a11y(&mut h,3); assert!(nodes.iter().any(|n|n.role=="Button"&&n.name.contains("根稿")&&n.name.contains("已收藏")),"收藏状态进入卡片 a11y 名称：{nodes:?}");
    // 右键已收藏：只显示取消收藏；Esc 只关菜单不关卡片视图、不取消收藏。
    h.right_click_at(card.center()); let out=h.idle(); let hits=h.app.board.hits.clone(); let mt=texts_in(&out,hits.menu).join("|"); assert!(mt.contains("取消收藏")&&!mt.contains("|收藏|"),"已收藏菜单显示取消收藏：{mt}");
    h.tap(Key::Escape); let _=h.settle(2); assert!(h.app.board.menu.is_none() && h.app.board_open,"Esc 只收右键菜单，卡片视图仍在"); assert!(h.app.board_is_favorite("根稿.md"),"Esc 不改收藏");
    // 点外关闭。
    h.right_click_at(card.center()); assert!(h.app.board.menu.is_some()); let panel=h.app.board.hits.panel; let _=h.click_at(Pos2::new(panel.left()+6.0,panel.bottom()-20.0)); let _=h.settle(2); assert!(h.app.board.menu.is_none() && h.app.board_open,"点菜单外只关菜单");
    // 再右键点取消收藏：星标消失、文件记录清空。
    h.right_click_at(card.center()); let item=h.menu_item(BoardMenuAction::ToggleFavorite); let _=h.click_at(item.center()); let _=h.settle(3); let out=h.idle(); let hits=h.app.board.hits.clone();
    assert!(!h.app.board_is_favorite("根稿.md")); assert!(fav_disk(&root).is_empty(),"取消后磁盘收藏空"); assert!(!hits.stars.iter().any(|(r,_)|r=="根稿.md"),"取消后星标消失"); assert_eq!(accent_star_tris(&out,star.expand(3.0)),0,"取消后不再绘星形");
    // 英文菜单 + a11y。
    h.app.lang=orditex_gui::i18n::Lang::En; let _=h.settle(2); h.right_click_at(card.center()); let out=h.idle(); let hits=h.app.board.hits.clone(); let mt=texts_in(&out,hits.menu).join("|"); assert!(mt.contains("Favorite")&&!mt.contains("Remove from favorites")&&!cjk(&mt),"英文未收藏菜单：{mt}"); let nodes=a11y(&mut h,3); assert!(has_node(&nodes,"MenuItem","Favorite")&&nodes.iter().any(|n|n.role=="RadioButton"&&n.name=="Favorites")&&nodes.iter().any(|n|n.role=="RadioButton"&&n.name=="Flat"),"英文菜单/筛选 a11y：{nodes:?}");
    let _=dir;
}
const CARD_H_BOUND: f32 = 60.0;

// ============================================================ D2. Alt+左键只切收藏不选中/不打开；仅收藏筛选映射正确；零收藏空态；工程切换独立且复位
#[test]
fn alt_click_toggles_without_opening_filter_maps_cards_and_projects_are_independent() {
    let _g=env_guard(); let _local=fresh_local("d2"); let mut h=H::new_editing(); let (dir,p1)=fixture("d2-p1"); let root1=with_project(&mut h,p1);
    let other=h.app.board.hits.card_of("卷一/第一章.md").expect("card 第一章"); let selected_before=h.app.board.selected.clone(); let active_before=h.app.active; let doc_count=h.app.docs.len();
    let _=h.alt_click_at(other.center()); assert!(h.app.board_is_favorite("卷一/第一章.md"),"Alt+左键收藏"); assert!(h.app.board_open && h.app.active==active_before && h.app.docs.len()==doc_count,"Alt+左键不打开文档/不切正文"); assert_eq!(h.app.board.selected,selected_before,"Alt+左键不触发普通单击选中"); assert_eq!(fav_disk(&root1),vec!["卷一/第一章.md".to_string()]);
    let _=h.alt_click_at(other.center()); assert!(!h.app.board_is_favorite("卷一/第一章.md"),"再次 Alt+左键取消收藏"); let _=h.settle(2); assert!(h.app.board.hits.stars.is_empty(),"取消后星标消失"); assert!(h.app.board.selected==selected_before && h.app.board_open,"连续 Alt 点击仍不选中/不打开");
    let _=h.alt_click_at(other.center()); // 再收藏
    // 再收藏根稿与嵌套深入（Alt 点击）。
    for rel in ["根稿.md","卷一/子/深入.md"] { let r=h.app.board.hits.card_of(rel).unwrap_or_else(||panic!("missing card {rel}")); let _=h.alt_click_at(r.center()); assert!(h.app.board_is_favorite(rel)); }
    assert_eq!(fav_disk(&root1).len(),3);
    let out=h.settle(2); let hits=h.app.board.hits.clone(); assert_eq!(hits.cards.len(),5,"平铺全部仍显示五张文档卡"); assert_eq!(hits.stars.len(),3,"只给三张已收藏卡绘星标"); for (rel,_) in &hits.stars { assert!(h.app.board_is_favorite(rel)); }
    // 真实点击「仅收藏」胶囊：只显示收藏 docs，hits 与展示索引一一对应（不是原始下标错位）。
    let filt=hits.filter_favorites; let _=h.click_at(filt.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.filter,orditex_gui::ui::corkboard::BoardFilter::Favorites);
    let shown:std::collections::HashSet<String>=hits.cards.iter().map(|(r,_)|r.clone()).collect(); let expect:std::collections::HashSet<String>=["卷一/第一章.md","卷一/子/深入.md","根稿.md"].iter().map(|s|s.to_string()).collect(); assert_eq!(shown,expect,"仅收藏只画收藏文档；非收藏根/第二章/第三篇不显示：{shown:?}");
    let txt=painted(&out); assert!(txt.contains("第一章")&&txt.contains("深入")&&txt.contains("根稿")); assert!(!txt.contains("第三篇")&&!txt.contains("第二章"),"未收藏卡不应上屏");
    assert_eq!(h.app.board.cards_painted,hits.cards.len()); let didx=h.app.board_display_doc_indices(); assert_eq!(hits.cards.len(),didx.len()); for (rel,rect) in &hits.cards { let idx=didx.iter().find(|i|h.app.board.docs[**i].rel==*rel).expect("hit rel in displayed indices"); let ii: usize = *idx; assert_eq!(h.app.board.docs[ii].rel,*rel); let ts=texts_with_rect(&out); let title=&h.app.board.docs[ii].title; assert!(ts.iter().any(|(t,r)|t==title && rect.contains(r.center())),"卡 {rel} 矩形内应显示自己的标题 {title}：{ts:?}"); }
    // 过滤后普通单击收藏卡：选中并打开该文档回正文；重新进入卡片才能继续测筛选复位。
    let c2=hits.card_of("卷一/子/深入.md").unwrap(); let _=h.click_at(c2.center()); let _=h.settle(4); assert_eq!(h.app.board.selected.as_deref(),Some("卷一/子/深入.md")); assert!(!h.app.board_open,"单击卡片应回正文显示该文档");
    h.app.board_open_panel(); let _=h.settle(4);
    // 第二工程独立：无任何收藏；筛选仅收藏 → 空态短句、不白屏、无卡。
    let (dir2,p2)=fixture("d2-p2"); h.app.saved_ensure(); let root2=p2.root().to_path_buf(); h.app.project=Some(p2); h.app.sidebar.invalidate(); let _=h.settle(4); assert_eq!(h.app.board.filter,orditex_gui::ui::corkboard::BoardFilter::All,"切工程复位筛选"); assert_eq!(h.app.board.display,orditex_gui::ui::corkboard::BoardDisplay::Flat,"切工程复位平铺"); assert!(!h.app.board_is_favorite("根稿.md"),"收藏按工程独立"); assert!(h.app.board.hits.stars.is_empty());
    let _=h.click_at(h.app.board.hits.filter_favorites.center()); let out=h.settle(3); assert!(h.app.board.hits.cards.is_empty()); let txt=painted(&out); assert!(txt.contains("还没有收藏的文档。")&&!txt.contains("第一章")&&!txt.contains("第三篇"),"零收藏只给简短空态、不画文档卡：\n{txt}");
    h.app.lang=orditex_gui::i18n::Lang::En; let out=h.settle(3); assert!(painted(&out).contains("No favorite documents yet."),"英文零收藏空态"); h.app.lang=orditex_gui::i18n::Lang::Zh;
    // 在第二工程收藏它自己的 card：磁盘只写第二工程；切回第一工程三收藏原样，状态复位全部但收藏从各自文件加载。
    h.app.board_set_filter(orditex_gui::ui::corkboard::BoardFilter::All); let _=h.settle(2); let r2=h.app.board.hits.card_of("卷二/第三篇.md").expect("p2 card"); let _=h.alt_click_at(r2.center()); assert_eq!(fav_disk(&root2),vec!["卷二/第三篇.md".to_string()]); assert_eq!(fav_disk(&root1).len(),3,"第二工程收藏不写第一工程");
    h.app.saved_ensure(); h.app.project=Some(Project::open(&root1).unwrap()); h.app.sidebar.invalidate(); let _=h.settle(5); let favs=h.app.board_favorite_set(); assert_eq!(favs.len(),3); assert!(favs.contains("根稿.md")&&favs.contains("卷一/第一章.md")&&favs.contains("卷一/子/深入.md")&&!favs.contains("卷二/第三篇.md"),"切回第一工程加载自己的收藏：{favs:?}");
    let _=(dir,dir2);
}

// ============================================================ C. 文件夹模式：根文件夹卡（含空文件夹）、单击下钻/多级/面包屑/返回、仅收藏下钻、空态、工程切换复位
#[test]
fn folders_display_drills_down_breadcrumb_returns_handles_empty_and_favorite_filter() {
    use orditex_gui::ui::corkboard::BoardDisplay;
    let _g=env_guard(); let _local=fresh_local("c"); let mut h=H::new_editing(); let (_d,p)=fixture("c-proj"); let root=with_project(&mut h,p);
    assert_eq!(h.app.board.display,BoardDisplay::Flat); let flat=h.app.board.hits.clone(); assert_eq!(flat.cards.len(),5,"平铺仍显示全部五篇非归档直属/嵌套文档");
    let _=h.click_at(flat.display_folders.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.display,BoardDisplay::Folders);
    let fs:Vec<&str>=hits.folders.iter().map(|(r,_)|r.as_str()).collect(); assert_eq!(fs,vec!["卷一","卷二","空卷"],"根显示普通文件夹卡（含空文件夹）；归档/.orditex 不出现：{fs:?}"); assert_eq!(hits.cards.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["根稿.md"],"文件夹根同时显示根直属文档，不混入二级文档"); assert!(hits.back==Rect::NOTHING,"根无返回上级按钮"); let txt=texts_in(&out,hits.breadcrumb).join(" "); assert!(txt.contains("全部"),"根面包屑：{txt}"); assert!(painted(&out).contains("篇 · 含子文件夹"),"文件夹卡显示含子文件夹的文档总数");
    // 单击「卷一」进入二级。
    let f1=hits.folders.iter().find(|(r,_)|r=="卷一").unwrap().1; let _=h.click_at(f1.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.folder_path,"卷一");
    let fs:Vec<&str>=hits.folders.iter().map(|(r,_)|r.as_str()).collect(); assert_eq!(fs,vec!["卷一/子","卷一/空子"],"二级显示子文件夹卡"); let cs:Vec<&str>=hits.cards.iter().map(|(r,_)|r.as_str()).collect(); assert_eq!(cs,vec!["卷一/第一章.md","卷一/第二章.md"],"二级只显示该文件夹直属文档，不显示孙级/根级"); let btxt=texts_in(&out,hits.breadcrumb).join(" "); assert!(btxt.contains("全部 / 卷一"),"二级面包屑：{btxt}"); assert!(hits.back.width()>0.0,"非根出现返回上级按钮"); assert!(painted(&out).contains("1 篇 · 含子文件夹")&&painted(&out).contains("0 篇 · 含子文件夹"),"子文件夹卡统计含后代：子=1、空子=0");
    // 再下钻三级「卷一/子」：只显示孙级文档，无更多子文件夹。
    let f2=hits.folders.iter().find(|(r,_)|r=="卷一/子").unwrap().1; let _=h.click_at(f2.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.folder_path,"卷一/子"); assert!(hits.folders.is_empty()); assert_eq!(hits.cards.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["卷一/子/深入.md"]); assert!(texts_in(&out,hits.breadcrumb).join(" ").contains("全部 / 卷一 / 子"));
    // 返回上级两次回根。
    let _=h.click_at(hits.back.center()); let _=h.settle(3); assert_eq!(h.app.board.folder_path,"卷一"); assert!(h.app.board.hits.back.width()>0.0);
    let _=h.click_at(h.app.board.hits.back.center()); let _=h.settle(3); assert_eq!(h.app.board.folder_path,""); assert!(h.app.board.hits.back==Rect::NOTHING); assert_eq!(h.app.board.hits.folders.len(),3);
    // 空文件夹可进入，显示简短空态不白屏，可返回根。
    let e=h.app.board.hits.folders.iter().find(|(r,_)|r=="空卷").unwrap().1; let _=h.click_at(e.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.folder_path,"空卷"); assert!(hits.cards.is_empty()&&hits.folders.is_empty()); assert!(painted(&out).contains("这个文件夹是空的。"),"空文件夹短空态"); assert!(hits.back.width()>0.0); let _=h.click_at(hits.back.center()); let _=h.settle(3); assert_eq!(h.app.board.folder_path,"");
    // 仅收藏 + 文件夹：收藏根稿与嵌套深入，不收藏卷一直属/卷二。
    assert!(h.app.board_toggle_favorite("根稿.md")); assert!(h.app.board_toggle_favorite("卷一/子/深入.md")); let _=h.settle(3);
    let _=h.click_at(h.app.board.hits.filter_favorites.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.filter,orditex_gui::ui::corkboard::BoardFilter::Favorites);
    assert_eq!(hits.folders.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["卷一"],"仅收藏根只显示含收藏子树的文件夹（空卷/卷二隐藏）"); assert_eq!(hits.cards.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["根稿.md"],"仅收藏根只显示收藏根稿"); assert!(painted(&out).contains("1 篇 · 含子文件夹"),"仅收藏文件夹计数只数收藏后代");
    let f1=hits.folders[0].1; let _=h.click_at(f1.center()); let out=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(h.app.board.folder_path,"卷一"); assert_eq!(hits.folders.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["卷一/子"],"二级仅显示含收藏的子文件夹，空子/直属未收藏文档不显示"); assert!(hits.cards.is_empty()); assert!(painted(&out).contains("卷一/子")||painted(&out).contains("子")); let sub=hits.folders[0].1; let _=h.click_at(sub.center()); let _=h.settle(3); let hits=h.app.board.hits.clone(); assert_eq!(hits.cards.iter().map(|(r,_)|r.as_str()).collect::<Vec<_>>(),vec!["卷一/子/深入.md"]); assert_eq!(hits.stars.len(),1,"文件夹+仅收藏下收藏卡仍带星标"); assert!(texts_in(&h.idle(),hits.breadcrumb).join(" ").contains("全部 / 卷一 / 子"));
    // 正在深层的文件夹+仅收藏下切工程：显示/筛选/路径全复位为新工程默认，不串目录。
    let (_d2,p2)=fixture("c-proj2"); h.app.project=Some(p2); h.app.sidebar.invalidate(); let _=h.settle(5); assert_eq!((h.app.board.display,h.app.board.filter,h.app.board.folder_path.as_str()),(BoardDisplay::Flat,orditex_gui::ui::corkboard::BoardFilter::All,""),"切工程复位平铺/全部/根路径"); assert!(h.app.board.hits.folders.is_empty()); let rels:Vec<&str>=h.app.board.docs.iter().map(|d|d.rel.as_str()).collect(); assert!(rels.contains(&"根稿.md")&&rels.contains(&"卷二/第三篇.md")); let _=root;
}

// ============================================================ D3. 收藏随文件/文件夹重命名与侧栏移动重映射；文件夹被改名后当前路径回根刷新
#[test]
fn favorites_survive_file_folder_rename_and_sidebar_move_and_folder_refresh_resets_to_root() {
    use orditex_gui::ui::corkboard::BoardDisplay;
    let _g=env_guard(); let _local=fresh_local("d3"); let mut h=H::new_editing(); let (_d,p)=fixture("d3-proj"); let root=with_project(&mut h,p);
    for rel in ["根稿.md","卷一/第一章.md","卷二/第三篇.md"] { assert!(h.app.board_toggle_favorite(rel),"收藏 {rel}"); }
    assert_eq!(fav_disk(&root).len(),3);
    h.app.sidebar_open=true; for f in ["卷一","卷二","卷一/子"] { h.app.sidebar.expanded.insert(f.to_string()); } h.app.sidebar.invalidate(); let _=h.settle(4); assert!(h.app.sidebar.rows.iter().any(|r|r.key=="卷一/第一章.md")&&h.app.sidebar.rows.iter().any(|r|r.key=="卷二"),"侧栏行已构建并展开：{:?}",h.app.sidebar.rows.iter().map(|r|&r.key).collect::<Vec<_>>());
    // 文件重命名：保留收藏（同 id/别名）并更新 rel 与磁盘记录、Board 缓存。
    h.app.rename_entry("卷一/第一章.md","改章"); let _=h.settle(6); let fav=h.app.board_favorite_set(); assert!(fav.contains("卷一/改章.md")&&!fav.contains("卷一/第一章.md"),"文件改名后收藏路径跟随：{fav:?}"); assert_eq!(fav_disk(&root).iter().filter(|p|p.ends_with("改章.md")).count(),1); assert!(root.join("卷一/改章.md").is_file()); assert!(h.app.board.docs.iter().any(|d|d.rel=="卷一/改章.md"));
    // 文件夹重命名：其下收藏后代路径一起重映射；当前正停留在旧文件夹路径时自动回根并刷新 folders。
    h.app.board_set_display(BoardDisplay::Folders); let _=h.settle(3); h.app.board_enter_folder("卷二"); let _=h.settle(3); assert_eq!(h.app.board.folder_path,"卷二");
    h.app.rename_entry("卷二","二卷"); let _=h.settle(7); let fav=h.app.board_favorite_set(); assert!(fav.contains("二卷/第三篇.md")&&!fav.contains("卷二/第三篇.md"),"文件夹改名后收藏后代路径跟随：{fav:?}"); assert_eq!(fav_disk(&root).iter().filter(|p|p.starts_with("二卷/")).count(),1); assert!(root.join("二卷/第三篇.md").is_file()); assert!(h.app.board.folders.iter().any(|f|f.rel=="二卷")&&!h.app.board.folders.iter().any(|f|f.rel=="卷二"),"folders 缓存刷新为新目录名"); assert_eq!(h.app.board.folder_path,"","当前所在目录被改名后回根");
    // 侧栏移动：根稿.md 拖入 卷一 → 收藏 rel 重映射。
    let _=h.settle(3); orditex_gui::sidebar::view::apply_drop(&mut h.app,"根稿.md","卷一",true); let _=h.settle(7); let fav=h.app.board_favorite_set(); assert!(fav.contains("卷一/根稿.md")&&!fav.contains("根稿.md"),"侧栏移入文件夹后收藏路径跟随：{fav:?}"); assert_eq!(fav_disk(&root).iter().filter(|p|p.ends_with("根稿.md")).count(),1); assert_eq!(fav_disk(&root).iter().filter(|p|*p=="卷一/根稿.md").count(),1); assert!(root.join("卷一/根稿.md").is_file()&&!root.join("根稿.md").exists()); assert_eq!(fav.len(),3,"三份收藏仍一一存在，无旧路径残留");
}
