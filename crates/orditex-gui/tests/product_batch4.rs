//! 产品批四无头验收：侧栏纵深缩进、跨目录拖拽移入移出/撤销一致性、右键菜单补齐。

use std::path::PathBuf;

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

// ============================================================ 1. 纵深缩进：每级 18pt，子项标题真实右移，命中/尾部仍整行对齐
#[test]
fn binder_depth_indentation_is_real_and_aligned() {
    assert_eq!(orditex_gui::sidebar::INDENT, 18.0, "每级缩进 18pt");
    let dir = root("indent");
    std::fs::create_dir_all(dir.join("卷/子卷")).unwrap();
    std::fs::write(dir.join("根.md"), "# 根\n").unwrap();
    std::fs::write(dir.join("卷/子.md"), "# 子\n").unwrap();
    std::fs::write(dir.join("卷/子卷/孙.md"), "# 孙\n").unwrap();
    let p = Project::create(&dir, "缩进工程").unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.expanded.insert("卷".into());
    h.app.sidebar.expanded.insert("卷/子卷".into());
    h.app.sidebar.invalidate();
    let out = h.settle(5);
    let mut xs: Vec<(String, f32)> = Vec::new();
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos.x)),
            egui::Shape::Vec(v) => { for s in v { walk(s, out); } }
            _ => {}
        }
    }
    for cs in &out.shapes { walk(&cs.shape, &mut xs); }
    let find = |name: &str| xs.iter().find(|(t, _)| t == name).map(|(_, x)| *x).unwrap_or_else(|| panic!("应画出标题 {name}: {xs:?}"));
    let (xr, xc, xg) = (find("根"), find("子"), find("孙"));
    assert!((xc - xr - 18.0).abs() < 0.8, "一级子项应比根右移18：根={xr} 子={xc}");
    assert!((xg - xc - 18.0).abs() < 0.8, "二级孙项应再右移18：子={xc} 孙={xg}");
    // 行命中仍整行同宽（缩进只影响内容，不改变点击行区域/尾部对齐）。
    let root_row = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "根.md").unwrap().1;
    let grand_row = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "卷/子卷/孙.md").unwrap().1;
    assert!((root_row.left() - grand_row.left()).abs() < 0.1 && (root_row.width() - grand_row.width()).abs() < 0.1, "各深度行命中整行等宽：{:?} vs {:?}", root_row, grand_row);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 跨父级拖拽：移入文件夹 / 拖到根移出 / 跨目录落到文档前 / 锁定归档拒绝；标签与磁盘/manifest 同步
#[test]
fn cross_parent_drag_into_folder_out_to_root_reorders_and_syncs_tabs() {
    use orditex_gui::sidebar::view::{apply_drop, ROOT_DROP};
    let dir = root("drag-cross");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::create_dir_all(dir.join("空箱")).unwrap();
    std::fs::write(dir.join("甲.md"), "# 甲\n\n甲正文不能丢\n").unwrap();
    std::fs::write(dir.join("丁.md"), "# 丁\n\n移入卷\n").unwrap();
    std::fs::write(dir.join("卷/乙.md"), "# 乙\n\n乙正文\n").unwrap();
    std::fs::write(dir.join("卷/丙.md"), "# 丙\n\n丙正文\n").unwrap();
    let p = Project::create(&dir, "拖拽工程").unwrap();
    let mut h = H::new_editing();
    let doc = orditex_gui::app::Document::from_path(dir.join("甲.md")).unwrap();
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.expanded.insert("卷".into());
    h.app.sidebar.invalidate();
    let _ = h.settle(5);
    // 移入：根 甲.md → 卷（拖到文件夹行，into=true，空文件夹也可落）。
    apply_drop(&mut h.app, "甲.md", "卷", true);
    let _ = h.settle(3);
    assert!(!dir.join("甲.md").exists() && dir.join("卷/甲.md").is_file(), "甲应移入卷/甲.md");
    assert_eq!(std::fs::read_to_string(dir.join("卷/甲.md")).unwrap(), "# 甲\n\n甲正文不能丢\n", "磁盘内容逐字不变");
    let disk = Project::open(&dir).unwrap();
    assert!(disk.node("卷/甲.md").is_some() && disk.node("甲.md").is_none(), "manifest 应更新为卷/甲.md：{:?}", disk.docs());
    assert!(h.app.sidebar.selected.as_deref() == Some("卷/甲.md"));
    let d = h.app.doc();
    assert_eq!(d.path.as_deref(), Some(dir.join("卷/甲.md").as_path()), "已打开标签路径应跟随移动");
    assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), "# 甲\n\n甲正文不能丢\n", "已打开标签内容不丢");
    assert_eq!(d.title, "甲.md");
    // 移出到根：卷/乙.md → 根区域 ROOT_DROP。
    apply_drop(&mut h.app, "卷/乙.md", ROOT_DROP, false);
    let _ = h.settle(3);
    assert!(dir.join("乙.md").is_file() && !dir.join("卷/乙.md").exists(), "乙应移出到工程根");
    let disk = Project::open(&dir).unwrap();
    assert!(disk.node("乙.md").is_some() && disk.node("卷/乙.md").is_none(), "manifest 根级应有乙");
    // 跨父级拖到另一文件夹里的文档上：根 丁.md 拖到 卷/丙.md → 移入卷并排在丙前。
    apply_drop(&mut h.app, "丁.md", "卷/丙.md", false);
    let _ = h.settle(3);
    assert!(dir.join("卷/丁.md").is_file() && !dir.join("丁.md").exists(), "丁应移入卷并保留磁盘内容");
    assert_eq!(std::fs::read_to_string(dir.join("卷/丁.md")).unwrap(), "# 丁\n\n移入卷\n");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("卷/丁.md").is_some(), "manifest 卷/丁.md 存在");
    // 锁定文档不能拖：仍留原处、内容不变、manifest 不变。
    let mut p2 = h.app.project.take().unwrap();
    p2.set_locked("卷/丁.md", true).unwrap();
    p2.save().unwrap();
    h.app.project = Some(p2);
    h.app.sidebar.invalidate();
    let _ = h.settle(3);
    apply_drop(&mut h.app, "卷/丁.md", ROOT_DROP, false);
    let _ = h.settle(2);
    assert!(dir.join("卷/丁.md").is_file() && !dir.join("丁.md").exists(), "锁定文档不能拖出");
    assert!(h.app.sidebar.toast.as_ref().map(|(m, _)| m.contains("不能拖动")).unwrap_or(false), "拒绝应可见：{:?}", h.app.sidebar.toast);
    // R3 新规：真实归档节点可拖出到根区还原（由 product_archive_drag 专项覆盖）；不存在的幽灵归档路径仍必须被拒绝且可见提示。
    apply_drop(&mut h.app, ".orditex/archive/x.md", ROOT_DROP, false);
    assert!(h.app.sidebar.toast.as_ref().map(|(m, _)| m.contains("找不到") || m.contains("不能") || m.contains("无法")).unwrap_or(false), "{:?}", h.app.sidebar.toast);
    assert!(!dir.join("x.md").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. 右键菜单补齐：侧栏打开/重命名/归档锁定/文件夹新建；编辑器撤销重做查找；标签已有基础
#[test]
fn sidebar_and_editor_context_menus_expose_complete_actions_and_run_core_ones() {
    use orditex_gui::sidebar::actions::{menu_for, run_menu_action, MenuAction};
    let mk = |key: &str, kind: orditex_gui::sidebar::RowKind, archived: bool, locked: bool| orditex_gui::sidebar::Row { key: key.into(), title: key.into(), depth: 0, kind, has_children: false, expanded: false, label: None, status: None, words: 0, favorite: false, path: None, prev_sibling: None, archived, locked };
    let acts = |r: &orditex_gui::sidebar::Row, p: bool| menu_for(r, p).into_iter().map(|i| i.action).collect::<Vec<_>>();
    let doc = mk("章.md", orditex_gui::sidebar::RowKind::Doc, false, false);
    assert_eq!(acts(&doc, true), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock], "工程普通文档右键齐全");
    let locked = mk("锁.md", orditex_gui::sidebar::RowKind::Doc, false, true);
    assert_eq!(acts(&locked, true), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::OpenInspector, MenuAction::Unlock]);
    let arch = mk(".orditex/archive/章.md", orditex_gui::sidebar::RowKind::Doc, true, false);
    assert_eq!(acts(&arch, true), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::RestoreArchive, MenuAction::OpenInspector, MenuAction::Delete]);
    let folder = mk("卷", orditex_gui::sidebar::RowKind::Folder, false, false);
    assert_eq!(acts(&folder, true), vec![MenuAction::Open, MenuAction::Rename, MenuAction::NewFile, MenuAction::NewFolder, MenuAction::Sort, MenuAction::Archive]);
    assert_eq!(acts(&doc, false), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Delete], "文件模式文档右键打开/重命名/检查/删除");
    assert_eq!(acts(&folder, false), vec![MenuAction::Open, MenuAction::Rename, MenuAction::NewFile, MenuAction::NewFolder, MenuAction::Delete]);
    for a in [MenuAction::Open, MenuAction::Rename, MenuAction::NewFile, MenuAction::NewFolder, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock, MenuAction::Unlock, MenuAction::Delete] {
        assert!(!a.label(true).is_empty() && !a.label(false).is_empty() && a.label(true) != a.label(false).chars().next().unwrap().to_string() || a.label(false).is_ascii());
    }
    // 真实动作：重命名进入内联态；文件夹右键新建文件真的建在该文件夹内并打开；打开动作切入文档。
    let dir = root("menus");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::write(dir.join("卷/章.md"), "# 章\n").unwrap();
    let p = Project::create(&dir, "菜单工程").unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.expanded.insert("卷".into());
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    run_menu_action(&mut h.app, "卷/章.md", MenuAction::Rename, h.t + 1.0);
    assert_eq!(h.app.sidebar.renaming.as_ref().map(|(k, _)| k.as_str()), Some("卷/章.md"), "重命名应进入内联编辑态");
    h.app.sidebar.renaming = None;
    run_menu_action(&mut h.app, "卷", MenuAction::NewFile, h.t + 1.0);
    let _ = h.settle(2);
    let new_in_folder = dir.join("卷").join("未命名.md");
    assert!(new_in_folder.is_file(), "右键卷→新建文件应真的建在 卷/ 内：{:?}", std::fs::read_dir(dir.join("卷")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    assert!(h.app.doc().path.as_deref() == Some(new_in_folder.as_path()), "新建文件应打开为活动文档");
    run_menu_action(&mut h.app, "卷/章.md", MenuAction::Open, h.t + 1.0);
    let _ = h.settle(2);
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("卷/章.md").as_path()), "右键打开应切到章.md");
    // 标签右键基础仍在：关闭/关闭其他/关闭右侧/复制路径/资源管理器/新窗口。
    let zh: Vec<_> = orditex_gui::ui::tabs::menu_items(3, 0, true).into_iter().map(|c| c.label(true)).collect();
    for want in ["关闭", "关闭其他", "关闭右侧", "复制路径", "在资源管理器中显示", "在新窗口打开"] {
        assert!(zh.contains(&want), "标签右键缺 {want}: {zh:?}");
    }
    // 编辑器右键：有撤销/重做/剪切/复制/粘贴/全选/查找；Esc 关闭；点撤销真实生效。
    let mut e = H::new_editing();
    e.type_text("修改");
    let before = e.doc_text();
    assert!(before.contains("修改"));
    e.app.editor_menu = Some(Pos2::new(420.0, 220.0));
    let _ = e.idle();
    let out = e.idle();
    let txt = painted(&out);
    for want in ["撤销", "重做", "剪切", "复制", "粘贴", "全选", "查找…"] {
        assert!(txt.contains(want), "编辑器右键缺「{want}」：\n{txt}");
    }
    // 第一项 = 撤销（Area pos 420,220 + margin4 + row_h26/2）。
    let _ = e.click_at(Pos2::new(420.0 + 40.0, 220.0 + 4.0 + 13.0));
    e.settle(2);
    assert!(e.app.editor_menu.is_none(), "点菜单项后应收起");
    assert_eq!(e.doc_text(), DOC, "点撤销应真实撤销刚输入的 修改");
    e.app.editor_menu = Some(Pos2::new(420.0, 220.0));
    let _ = e.idle();
    e.tap(Key::Escape);
    assert!(e.app.editor_menu.is_none(), "Esc 应关闭编辑器右键菜单");
    let _ = std::fs::remove_dir_all(&dir);
}
