use std::path::{Path, PathBuf};
use eframe::egui::{self, Event, FullOutput, Modifiers, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::{actions, Mode, RowKind};
use orditex_gui::sidebar::view::{self, apply_drop, ROOT_DROP};
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-archdrag-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rm(d: &Path) { let _ = std::fs::remove_dir_all(d); }
fn write(d: &Path, rel: &str, s: &str) { let p=d.join(rel); if let Some(par)=p.parent(){std::fs::create_dir_all(par).unwrap();} std::fs::write(p,s).unwrap(); }
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write(&dir, "笔记.md", "# 笔记\n\n根文档正文。\n");
    write(&dir, "卷/一.md", "# 一\n\n第一卷正文。\n");
    write(&dir, "卷/二.md", "# 二\n\n第二卷正文。\n");
    let p = Project::create(&dir, "ArchiveDrag").unwrap();
    (dir, p)
}
struct H { ctx: egui::Context, app: OrditexApp, t: f64 }
impl H {
    fn new(project: Project) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx); theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.project = Some(project);
        app.sidebar_open = true;
        app.sidebar.mode = Some(Mode::Binder);
        app.sidebar.expanded.insert(".orditex/archive".into());
        app.sidebar.invalidate();
        let mut h = Self { ctx, app, t: 0.0 };
        h.settle(12); h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0,800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: Modifiers::NONE, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT; out
    }
    fn idle(&mut self) -> FullOutput { self.frame(vec![]) }
    fn settle(&mut self, n: usize) { for _ in 0..n { let _ = self.idle(); } }
    fn click(&mut self, p: Pos2) { let _=self.frame(vec![Event::PointerMoved(p)]); let _=self.frame(vec![Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed:true,modifiers:Modifiers::NONE}]); let _=self.frame(vec![Event::PointerButton{pos:p,button:egui::PointerButton::Primary,pressed:false,modifiers:Modifiers::NONE}]); self.settle(10); }
    fn row(&self, key:&str) -> Option<orditex_gui::sidebar::Row> { self.app.sidebar.rows.iter().find(|r|r.key==key).cloned() }
    fn center(&self,key:&str)->Pos2{self.app.sidebar.row_hits.iter().find(|(k,_)|k==key).map(|(_,r)|r.center()).unwrap_or_else(||panic!("no row {key}: {:?}",self.app.sidebar.row_hits.iter().map(|(k,_)|k.clone()).collect::<Vec<_>>()))}
}
fn origins(dir:&Path)->String { std::fs::read_to_string(dir.join(".orditex/archive-origins.json")).unwrap_or_default() }
fn body(h:&H)->String { let d=h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }

#[test]
fn ordinary_doc_drags_into_archive_moves_real_file_manifest_origins_rows_and_tab() {
    let (dir, p) = fixture("in");
    let p = { let mut p=p; let _=p.save_if_dirty(); p };
    let mut h = H::new(p);
    let old_abs = dir.join("笔记.md");
    h.app.open_file_at(old_abs.clone()); h.settle(4);
    let original = std::fs::read(&old_abs).unwrap();
    assert!(h.row(".orditex/archive").map(|r|r.kind==RowKind::Archive).unwrap_or(false), "Binder 有归档特殊箱行");
    assert!(h.row("笔记.md").is_some());
    apply_drop(&mut h.app, "笔记.md", ".orditex/archive", true);
    h.app.sidebar.expanded.insert("卷".into());
    h.settle(8);
    let new_rel = ".orditex/archive/笔记.md";
    let new_abs = dir.join(".orditex/archive/笔记.md");
    assert!(!old_abs.exists(), "原位置磁盘文件移走");
    assert_eq!(std::fs::read(&new_abs).unwrap(), original, "归档区文件字节不变");
    let proj = h.app.project.as_ref().unwrap();
    let node = proj.node(new_rel).expect("归档 manifest 节点");
    assert!(node.meta.archived && !node.meta.locked, "归档节点 archived=true 且 locked=false");
    assert!(proj.archived_docs().iter().any(|k|k==new_rel));
    assert!(!proj.is_locked(new_rel));
    let og = origins(&dir);
    assert!(og.contains(new_rel) && og.contains("笔记.md"), "origins 记录新路径与原路径：{og}");
    assert!(h.row("笔记.md").is_none(), "原普通行消失");
    let ar = h.row(new_rel).expect("归档内部出现该文档行");
    assert!(ar.archived && ar.kind==RowKind::Doc && !ar.locked, "归档行 archived=true、显示不锁");
    let d = h.app.docs.iter().find(|d|d.path.as_deref()==Some(new_abs.as_path())).expect("已开标签跟随新路径");
    assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), String::from_utf8(original).unwrap());
    assert_eq!(d.title, "笔记.md");
    assert_eq!(h.app.last_error, None);
    // 普通文件夹/普通文档顺序没有被归档动作破坏。
    let keys:Vec<String>=h.app.sidebar.rows.iter().filter(|r|!r.archived && r.kind!=RowKind::Archive).map(|r|r.key.clone()).collect();
    assert_eq!(keys, vec!["卷","卷/一.md","卷/二.md"], "其它普通节点保持原顺序");
    rm(&dir);
}

#[test]
fn archived_doc_drags_out_to_named_folder_and_root_success_with_manifest_order_origins_and_tabs() {
    let (dir, mut p) = fixture("out");
    let rel_one = p.archive("卷/一.md").unwrap();
    let rel_note = p.archive("笔记.md").unwrap();
    p.save().unwrap();
    assert_eq!(rel_one, ".orditex/archive/卷/一.md");
    assert_eq!(rel_note, ".orditex/archive/笔记.md");
    let original_one = std::fs::read_to_string(dir.join(&rel_one)).unwrap();
    let original_note = std::fs::read_to_string(dir.join(&rel_note)).unwrap();
    let mut h = H::new(p);
    h.app.open_file_at(dir.join(&rel_one)); h.settle(3);
    h.app.open_file_at(dir.join(&rel_note)); h.settle(4);
    assert!(h.row(&rel_one).is_some() && h.row(&rel_note).is_some(), "展开归档能看到两份归档文档");

    // 归档 → 普通文件夹「卷」：不是原路 restore，而是移动到指定目录并追加到该父节点末尾。
    apply_drop(&mut h.app, &rel_one, "卷", true);
    h.settle(10);
    let new_one = dir.join("卷/一.md");
    assert!(!dir.join(&rel_one).exists(), "归档区旧文件移走");
    assert_eq!(std::fs::read_to_string(&new_one).unwrap(), original_one, "文件实际落到目标文件夹，字节不变");
    assert!(!dir.join(".orditex/archive/卷").exists(), "归档内旧空目录收掉");
    let proj = h.app.project.as_ref().unwrap();
    let node = proj.node("卷/一.md").expect("还原后的 manifest 节点");
    assert!(!node.meta.archived && !node.meta.locked && node.kind==orditex_core::layout::NodeKind::Doc);
    assert!(!proj.is_locked("卷/一.md"));
    assert!(proj.node(&rel_one).is_none());
    let folder = proj.manifest().roots.iter().find(|n|n.path=="卷").unwrap();
    let order:Vec<String>=folder.children.iter().map(|n|n.path.clone()).collect();
    assert_eq!(order, vec!["卷/二.md","卷/一.md"], "追加到目标文件夹 children 末尾");
    let og = origins(&dir);
    assert!(!og.contains(&rel_one), "origins 清掉已还原条目：{og}");
    assert!(og.contains(&rel_note), "其它归档条目记录保留");
    assert!(!h.app.docs.iter().any(|d|d.path.as_deref()==Some(dir.join(&rel_one).as_path())), "旧归档路径标签已 retarget");
    let d = h.app.docs.iter().find(|d|d.path.as_deref()==Some(new_one.as_path())).expect("打开标签指向新文件夹路径");
    assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), original_one);
    assert_eq!(d.title, "一.md");
    assert!(h.app.sidebar.expanded.contains("卷"), "还原后目标文件夹展开");
    assert!(h.row("卷/一.md").is_some() && h.app.sidebar.selected.as_deref()==Some("卷/一.md"));
    assert_eq!(h.app.last_error, None);
    assert!(!h.app.project.as_ref().unwrap().is_dirty(), "还原结果已保存到 manifest");

    // 归档 → ROOT_DROP：还原到工程根 roots 末尾；标签跟随、origins 条目清空。
    apply_drop(&mut h.app, &rel_note, ROOT_DROP, false);
    h.settle(10);
    let root_note = dir.join("笔记.md");
    assert_eq!(std::fs::read_to_string(&root_note).unwrap(), original_note);
    assert!(!dir.join(&rel_note).exists());
    let proj = h.app.project.as_ref().unwrap();
    let root_order:Vec<String>=proj.manifest().roots.iter().map(|n|n.path.clone()).collect();
    assert_eq!(root_order.last().map(|s|s.as_str()), Some("笔记.md"), "根区还原追加到 roots 末尾：{root_order:?}");
    assert!(proj.archived_docs().is_empty(), "归档清单已空");
    let note_node = proj.node("笔记.md").unwrap();
    assert!(!note_node.meta.archived && !note_node.meta.locked);
    let og2 = origins(&dir);
    assert!(!og2.contains(&rel_note), "最后一条 origins 也清除：{og2}");
    assert!(!og2.contains("\"original_path\""), "entries 已空");
    let dn = h.app.docs.iter().find(|d|d.path.as_deref()==Some(root_note.as_path())).expect("根区标签 retarget");
    assert_eq!(dn.buffer.slice(0..dn.buffer.len_bytes()).to_string(), original_note);
    assert!(h.row("笔记.md").is_some() && h.row(&rel_note).is_none());
    assert!(dir.join(".orditex/archive").is_dir(), "归档根目录保留");
    rm(&dir);
}

#[test]
fn archive_restore_conflict_and_invalid_destinations_leave_everything_untouched() {
    let dir = tmpdir("conflict");
    write(&dir, "冲突.md", "ROOT EXISTING 根已有");
    write(&dir, "卷/冲突.md", "ARCHIVED 归档件");
    write(&dir, "卷/普通.md", "普通目标文档");
    let mut p = Project::create(&dir, "Conflict").unwrap();
    let rel = p.archive("卷/冲突.md").unwrap();
    p.save().unwrap();
    assert_eq!(rel, ".orditex/archive/卷/冲突.md");
    let archived_abs = dir.join(&rel);
    let orig_archived = std::fs::read(&archived_abs).unwrap();
    let orig_root = std::fs::read(dir.join("冲突.md")).unwrap();
    let orig_manifest = std::fs::read(dir.join(".orditex/project.json")).unwrap();
    let orig_og = origins(&dir);
    let mut h = H::new(p);
    // 同名冲突：拖到根区，目标 冲突.md 已存在 → 拒绝覆盖、零改动、错误可见。
    apply_drop(&mut h.app, &rel, ROOT_DROP, false);
    h.settle(3);
    assert_eq!(std::fs::read(&archived_abs).unwrap(), orig_archived, "归档文件原样");
    assert_eq!(std::fs::read(dir.join("冲突.md")).unwrap(), orig_root, "已有同名文件没被覆盖");
    assert_eq!(std::fs::read(dir.join(".orditex/project.json")).unwrap(), orig_manifest, "manifest 零改动");
    assert_eq!(origins(&dir), orig_og, "origins 零改动");
    let err = format!("{:?} {:?}", h.app.last_error, h.app.toasts.iter().map(|t|t.text.clone()).collect::<Vec<_>>());
    assert!(err.contains("无法从归档还原") && err.contains("拒绝覆盖"), "冲突错误清晰可见：{err}");
    assert!(h.app.project.as_ref().unwrap().node(&rel).is_some(), "节点仍在归档");

    // 非法目的 1：归档文档拖到普通文档（不是文件夹）→ 拒绝。
    apply_drop(&mut h.app, &rel, "卷/普通.md", true);
    h.settle(2);
    assert_eq!(std::fs::read(&archived_abs).unwrap(), orig_archived);
    assert!(h.row(&rel).is_some() && h.app.project.as_ref().unwrap().node(&rel).is_some());
    // 非法目的 2：归档文档拖到归档箱自身/已归档自身 → no-op/拒绝。
    apply_drop(&mut h.app, &rel, ".orditex/archive", true);
    apply_drop(&mut h.app, &rel, &rel, true);
    // 普通文档拖到归档内部普通文件：不归档、不移动。
    let normal_abs = dir.join("卷/普通.md");
    let normal_before = std::fs::read(&normal_abs).unwrap();
    apply_drop(&mut h.app, "卷/普通.md", &rel, true);
    h.settle(3);
    assert_eq!(std::fs::read(&normal_abs).unwrap(), normal_before, "普通文档拖到归档内部文件保持原位");
    assert!(h.app.project.as_ref().unwrap().node("卷/普通.md").is_some());
    assert_eq!(std::fs::read(&archived_abs).unwrap(), orig_archived);
    assert_eq!(origins(&dir), orig_og);
    assert_eq!(std::fs::read(dir.join("冲突.md")).unwrap(), orig_root);
    rm(&dir);
}
fn set_archive_locked_json(v: &mut serde_json::Value, archived_parent: bool) {
    if let Some(arr) = v.as_array_mut() {
        for node in arr {
            let path = node.get("path").and_then(|p|p.as_str()).unwrap_or("").to_string();
            let is_arch = archived_parent || path == ".orditex/archive" || path.starts_with(".orditex/archive/");
            if is_arch {
                if !node.get("meta").map(|m|m.is_object()).unwrap_or(false) { node["meta"] = serde_json::json!({}); }
                node["meta"]["locked"] = serde_json::json!(true);
                node["meta"]["archived"] = serde_json::json!(true);
            }
            if let Some(ch) = node.get_mut("children") { set_archive_locked_json(ch, is_arch); }
        }
    }
}

#[test]
fn archive_has_no_lock_entry_tail_footer_api_and_normal_lock_still_works() {
    use orditex_gui::sidebar::actions::{footer_buttons_for, FooterBtn, MenuAction, TailIcon};
    use orditex_gui::sidebar::actions::menu_for;
    let (dir, mut p) = fixture("lock");
    let rel = p.archive("卷/一.md").unwrap();
    p.save().unwrap();
    let mut h = H::new(p);
    h.app.sidebar.expanded.insert("卷".into());
    h.settle(8);
    let ar = h.row(".orditex/archive").unwrap();
    let ad = h.row(&rel).unwrap();
    assert!(ad.archived && !ad.locked);
    for row in [&ar, &ad] {
        let actions_list: Vec<MenuAction> = menu_for(row, true).into_iter().map(|m|m.action).collect();
        assert!(!actions_list.iter().any(|a|matches!(a, MenuAction::Lock|MenuAction::Unlock)), "归档行菜单绝不能有 Lock/Unlock：{actions_list:?}");
        assert_eq!(view::tail_icon_for(row, true, true), None, "归档行即使悬停/旧快照 locked=true 也不画锁或归档尾标");
        assert_eq!(view::tail_icon_for(row, true, false), None);
    }
    assert!(!menu_for(&ar,true).iter().any(|m|matches!(m.action,MenuAction::Lock|MenuAction::Unlock)));
    // 构造旧 Row 快照带 locked=true：显示仍不能表现出锁尾标。
    let mut stale = ar.clone(); stale.locked = true;
    assert_eq!(view::tail_icon_for(&stale,true,true),None);

    // 选中归档箱/归档文档：底栏都没有 Lock/Unlock，只保留工程三按钮（普通四按钮顺序不变）。
    assert_eq!(footer_buttons_for(Mode::Binder,false,true), vec![FooterBtn::NewFile,FooterBtn::NewDir,FooterBtn::Archive]);
    assert_eq!(actions::footer_buttons(Mode::Binder,false), vec![FooterBtn::NewFile,FooterBtn::NewDir,FooterBtn::Archive,FooterBtn::Lock], "普通未锁仍是原四按钮");
    assert_eq!(actions::footer_buttons(Mode::Binder,true), vec![FooterBtn::NewFile,FooterBtn::NewDir,FooterBtn::Archive,FooterBtn::Unlock]);
    h.app.sidebar.selected = Some(".orditex/archive".into()); h.settle(3);
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file","new_dir","archive"], "选归档箱底栏隐藏锁");
    h.app.sidebar.selected = Some(rel.clone()); h.settle(3);
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file","new_dir","archive"], "选归档文档底栏隐藏锁");
    h.app.sidebar.selected = Some("卷/二.md".into()); h.settle(3);
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file","new_dir","archive","lock"], "普通文档底栏仍有锁定");

    // 动作与底层 API 对归档根/归档文档锁请求均拒绝且零副作用（含解锁）。
    let mf = dir.join(".orditex/project.json");
    let before = std::fs::read(&mf).unwrap();
    let og_before = origins(&dir);
    for key in [".orditex/archive", rel.as_str()] {
        let now = h.t + 1.0;
        assert!(!actions::set_locked(&mut h.app, key, true, now));
        assert!(!actions::set_locked(&mut h.app, key, false, now));
        assert!(!h.app.project.as_ref().unwrap().is_locked(key));
        assert!(!h.app.project.as_ref().unwrap().node(key).map(|n|n.meta.locked).unwrap_or(false));
        assert!(!h.app.project.as_ref().unwrap().is_dirty(), "拒绝锁请求不置 dirty");
        assert!(!h.app.sidebar.rows.iter().find(|r|r.key==key).unwrap().locked);
    }
    assert_eq!(std::fs::read(&mf).unwrap(), before, "拒绝请求不写 manifest");
    assert_eq!(origins(&dir), og_before);
    assert!(h.app.toasts.iter().any(|t|t.text.contains("归档")) || h.app.last_error.is_some() || h.app.sidebar.toast.is_some(), "拒绝原因可见");

    // 普通文档锁定仍工作：锁后底栏变 Unlock、尾标 Lock、拒绝归档、拒绝删除；解锁恢复。
    let now = h.t + 2.0;
    assert!(actions::set_locked(&mut h.app, "卷/二.md", true, now));
    h.settle(6);
    let proj = h.app.project.as_ref().unwrap();
    assert!(proj.is_locked("卷/二.md") && proj.node("卷/二.md").unwrap().meta.locked);
    let row2 = h.row("卷/二.md").unwrap();
    assert!(row2.locked);
    assert_eq!(view::tail_icon_for(&row2,true,true), Some(TailIcon::Lock));
    h.app.sidebar.selected = Some("卷/二.md".into()); h.settle(3);
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file","new_dir","archive","unlock"], "锁定普通文档底栏显示 Unlock");
    let locked_bytes = std::fs::read(dir.join("卷/二.md")).unwrap();
    apply_drop(&mut h.app, "卷/二.md", ".orditex/archive", true); h.settle(3);
    assert!(dir.join("卷/二.md").exists(), "锁定普通文档拒绝归档、文件仍在原位");
    assert_eq!(std::fs::read(dir.join("卷/二.md")).unwrap(), locked_bytes);
    assert!(h.app.project.as_ref().unwrap().node("卷/二.md").map(|n|!n.meta.archived).unwrap_or(false));
    assert!(h.app.project.as_mut().unwrap().move_to_trash("卷/二.md", None).is_err(), "锁定普通文档仍受删除保护");
    assert!(actions::set_locked(&mut h.app, "卷/二.md", false, now + 1.0));
    h.settle(6);
    assert!(!h.app.project.as_ref().unwrap().is_locked("卷/二.md"));
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file","new_dir","archive","lock"], "解锁后恢复 Lock 按钮");
    rm(&dir);
}

#[test]
fn legacy_archived_locked_manifest_is_normalized_on_open_display_restore_and_persisted() {
    let (dir, mut p) = fixture("legacy");
    let rel = p.archive("笔记.md").unwrap();
    p.save().unwrap();
    // 手工注入旧版本残留：归档根 + 归档文档 meta.locked/archived = true。
    let mf = dir.join(".orditex/project.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&mf).unwrap()).unwrap();
    set_archive_locked_json(&mut v["roots"], false);
    std::fs::write(&mf, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let injected: serde_json::Value = serde_json::from_slice(&std::fs::read(&mf).unwrap()).unwrap();
    assert!(injected.to_string().contains("\"locked\":true"));
    // Project::open：加载规范化把归档 locked 清为 false，并只针对该自愈落盘。
    let reopened = Project::open(&dir).unwrap();
    assert!(!reopened.is_locked(".orditex/archive"));
    assert!(!reopened.is_locked(&rel));
    assert!(!reopened.node(".orditex/archive").unwrap().meta.locked);
    assert!(!reopened.node(&rel).unwrap().meta.locked);
    assert!(!reopened.is_dirty(), "自愈结果已落盘，之后 dirty 清");
    let after: serde_json::Value = serde_json::from_slice(&std::fs::read(&mf).unwrap()).unwrap();
    assert!(!after.to_string().contains("\"locked\":true"), "磁盘 manifest 不再残留归档 locked=true");
    // GUI 打开显示/尾标/底栏/动作都按未锁；还原到文件夹后同样未锁且清单不再写回 true。
    let mut h = H::new(reopened);
    let row = h.row(&rel).expect("归档文档行仍在");
    assert!(row.archived && !row.locked);
    assert_eq!(view::tail_icon_for(&row,true,true), None);
    h.app.sidebar.selected = Some(rel.clone()); h.settle(3);
    assert!(!h.app.sidebar.footer_hits.ids().iter().any(|id| *id=="lock"||*id=="unlock"));
    assert!(!actions::set_locked(&mut h.app,&rel,true,h.t+1.0));
    apply_drop(&mut h.app, &rel, "卷", true); h.settle(8);
    let new_node = h.app.project.as_ref().unwrap().node("卷/笔记.md").expect("还原成功");
    assert!(!new_node.meta.locked && !new_node.meta.archived);
    assert!(!h.app.project.as_ref().unwrap().is_locked("卷/笔记.md"));
    assert!(dir.join("卷/笔记.md").exists() && !dir.join(&rel).exists());
    rm(&dir);
}