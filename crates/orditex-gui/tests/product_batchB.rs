//! 产品批 B 无头验收：原生 Save 新建工程守卫、幽灵标签全入口、欢迎最近卡片与开关、侧栏条↔图标间距、全屏/最大化恢复。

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
        // 让原生 hover tooltip 的 sizing pass 先稳定一帧，再按下点击。
        let _ = self.idle();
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

// ============================================================ 1. 工程模式：归档特殊箱回归，回收站节点不露出；尾标归档/锁定；右键归档文档可还原或真正删除
#[test]
fn project_mode_shows_archive_folder_and_tail_not_trash() {
    let dir = root("proj-archive");
    std::fs::write(dir.join("甲.md"), "# 甲\n\n正文\n").unwrap();
    std::fs::write(dir.join("乙.md"), "# 乙\n\n不许动\n").unwrap();
    let mut p = Project::create(&dir, "归档工程").unwrap();
    p.set_locked("乙.md", true).unwrap();
    p.save().unwrap();
    let project = Project::open(&dir).unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    h.app.sidebar_open = true;
    h.settle(5);
    // 工程底栏恢复归档按钮；只有一个归档特殊箱，工程内不再摆回收站节点。
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file", "new_dir", "archive", "lock"], "工程底栏应恢复归档");
    assert!(h.app.sidebar.rows.iter().any(|r| r.kind == orditex_gui::sidebar::RowKind::Archive && r.key == ".orditex/archive"), "工程侧应展示归档特殊文件夹：{:?}", h.app.sidebar.rows.iter().map(|r| (&r.key, r.kind)).collect::<Vec<_>>());
    assert!(!h.app.sidebar.rows.iter().any(|r| r.key.contains("trash") || r.key.contains("回收站")), "工程内不应再摆回收站节点");
    let _ = h.settle(3);
    // 未锁文档：悬停尾标是归档（不是回收站/移入回收站）。
    let row_a = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").map(|(_, r)| *r).expect("应有甲行");
    let _ = h.frame(vec![Event::PointerMoved(row_a.center())]);
    let _ = h.idle();
    let hit = h.app.sidebar.tail_hits.iter().find(|t| t.key == "甲.md").cloned().expect("悬停甲应有尾标");
    assert_eq!(hit.icon, orditex_gui::sidebar::actions::TailIcon::Archive, "工程尾标应是归档");
    let _ = h.click_at(hit.rect.center());
    h.settle(4);
    // 归档 = 移入工程内 `.orditex/archive/...` 保留内容，不是删除。
    let archived_abs = dir.join(".orditex/archive/甲.md");
    assert!(!dir.join("甲.md").exists(), "原正文位置不再有它");
    assert!(archived_abs.is_file(), "归档后文档应保存在工程内 .orditex/archive：{:?}", archived_abs);
    assert_eq!(std::fs::read_to_string(&archived_abs).unwrap(), "# 甲\n\n正文\n", "归档不是删除，内容完整保留");
    assert!(h.app.project.as_ref().unwrap().archived_docs().iter().any(|r| r.ends_with("甲.md")), "manifest 应记入归档");
    assert!(dir.join(".orditex/archive").is_dir());
    // 锁定文档：只显示锁，点击不能归档。
    let row_b = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "乙.md").map(|(_, r)| *r).expect("应有乙行");
    let _ = h.frame(vec![Event::PointerMoved(row_b.center())]);
    let _ = h.idle();
    let hit_b = h.app.sidebar.tail_hits.iter().find(|t| t.key == "乙.md").cloned().expect("锁定行应有锁尾标");
    assert_eq!(hit_b.icon, orditex_gui::sidebar::actions::TailIcon::Lock, "锁定的尾标是锁");
    let _ = h.click_at(hit_b.rect.center());
    h.settle(2);
    assert!(dir.join("乙.md").is_file(), "锁定文档不能归档/移动");
    assert!(h.app.project.as_ref().unwrap().archived_docs().iter().all(|r| !r.ends_with("乙.md")));
    // 右键规则：普通未锁=归档；锁定=解锁；归档文档=还原+删除；归档文件夹=清空归档+删除。
    let mk = |key: &str, kind: orditex_gui::sidebar::RowKind, archived: bool, locked: bool| orditex_gui::sidebar::Row { key: key.into(), title: key.into(), depth: 0, kind, has_children: false, expanded: false, label: None, status: None, words: 0, favorite: false, path: None, prev_sibling: None, archived, locked };
    use orditex_gui::sidebar::actions::{menu_for, MenuAction, TailIcon};
    let plain = mk("丙.md", orditex_gui::sidebar::RowKind::Doc, false, false);
    assert_eq!(menu_for(&plain, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock]);
    assert_eq!(TailIcon::Archive, hit.icon);
    let locked = mk("乙.md", orditex_gui::sidebar::RowKind::Doc, false, true);
    assert_eq!(menu_for(&locked, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::OpenInspector, MenuAction::Unlock]);
    let arch_doc = mk(".orditex/archive/甲.md", orditex_gui::sidebar::RowKind::Doc, true, false);
    assert_eq!(menu_for(&arch_doc, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::RestoreArchive, MenuAction::OpenInspector, MenuAction::Delete], "归档中的文档可还原、检查或右键删除");
    let arch_folder = mk(".orditex/archive", orditex_gui::sidebar::RowKind::Archive, false, false);
    assert_eq!(menu_for(&arch_folder, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::ClearArchive], "归档箱只能清空，不提供删除文件夹");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 文件模式：无尾标；右键普通文档删除（真删普通文件）+ 应用内 Ctrl+Z 撤销恢复原字节
#[test]
fn file_mode_has_no_tail_and_right_click_delete_is_undoable_in_app() {
    let base = root("file-delete-undo");
    let dir = base.join("notes");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("随手记.md"), "# 随手记\n\n要留住的内容\n").unwrap();
    std::fs::write(dir.join("只读.md"), "# 只读\n\n原件不动\n").unwrap();
    let mut h = H::new_editing();
    h.app.project = None;
    h.app.sidebar_open = true;
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    for _ in 0..80 {
        h.idle();
        if h.app.sidebar.row_hits.iter().any(|(k, _)| k == "随手记.md") && h.app.sidebar.row_hits.iter().any(|(k, _)| k == "只读.md") { break; }
    }
    let row = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "随手记.md").map(|(_, r)| *r).expect("应有随手记行");
    let _ = h.frame(vec![Event::PointerMoved(row.center())]);
    let _ = h.idle();
    assert!(h.app.sidebar.tail_hits.is_empty(), "文件模式不需要 Trash 尾标，右键即可：{:?}", h.app.sidebar.tail_hits);
    // 右键 → 菜单只有「删除」→ 确认卡片 → 确定。
    h.right_click_at(row.center());
    let menu_rect = h.app.sidebar.menu_hits.expect("右键应弹菜单");
    let menu = h.app.sidebar.menu.clone().expect("菜单状态");
    assert_eq!(menu.items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![orditex_gui::sidebar::actions::MenuAction::Open, orditex_gui::sidebar::actions::MenuAction::OpenInNewTab, orditex_gui::sidebar::actions::MenuAction::Rename, orditex_gui::sidebar::actions::MenuAction::OpenInspector, orditex_gui::sidebar::actions::MenuAction::Delete]);
    assert_eq!(menu.items[4].action.label(true), "删除");
    let first = Rect::from_min_size(egui::pos2(menu_rect.left() + 4.0, menu_rect.top() + 4.0 + 4.0 * orditex_gui::sidebar::actions::MENU_ROW_H), Vec2::new(orditex_gui::sidebar::actions::MENU_W - 8.0, orditex_gui::sidebar::actions::MENU_ROW_H));
    let _ = h.click_at(first.center());
    let hits = h.app.sidebar.confirm_hits.expect("删除应先确认");
    let _ = h.click_at(hits.ok.center());
    h.settle(3);
    // 真的普通删除，不造任何应用内/系统回收站目录。
    assert!(!dir.join("随手记.md").exists(), "文件应已普通删除");
    assert!(!dir.join(".orditex").exists() && !dir.join("回收站").exists(), "不创建任何应用内回收站文件夹");
    assert!(h.app.deleted_file_undo.is_some(), "删除成功应保留应用内撤销缓冲");
    let toast = h.app.sidebar.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(toast.contains("已删除") && toast.contains("Ctrl+Z"), "成功提示应告知可撤销：{toast}");
    // Ctrl+Z：原路径、原字节恢复。
    h.chord(ctrl(), Key::Z);
    h.settle(3);
    assert!(h.app.deleted_file_undo.is_none(), "撤销一次后缓冲消费");
    assert!(dir.join("随手记.md").is_file(), "Ctrl+Z 应把文件恢复到原路径");
    assert_eq!(std::fs::read_to_string(dir.join("随手记.md")).unwrap(), "# 随手记\n\n要留住的内容\n", "恢复内容应逐字节一致");
    assert!(!dir.join(".orditex").join("trash").exists(), "撤销也不该创建 .orditex/trash（打开文件自己的 locks 元数据不算回收站）");
    // 删除失败路径：目标读不到/删不掉（这里用不存在的文件键触发 NotFound）→ 可见错误、不登记撤销、不弹成功。
    h.app.toasts.clear();
    h.app.deleted_file_undo = None;
    let ok = orditex_gui::sidebar::actions::delete_row(&mut h.app, "不存在.md", h.t + 1.0);
    let _ = h.settle(2);
    assert!(!ok, "不存在的文件删除必须失败");
    assert!(h.app.deleted_file_undo.is_none(), "失败不得登记撤销");
    assert!(h.app.toasts.iter().any(|t| t.text.contains("删除失败")), "失败要可见错误：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert_eq!(std::fs::read_to_string(dir.join("只读.md")).unwrap(), "# 只读\n\n原件不动\n", "失败不影响同目录其它原件");
    h.app.deleted_file_undo = None;
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 3. 工程固定 Binder 单栏：无收起/展开/双栏切换；文件模式保留左按钮；无悬浮把手
#[test]
fn project_mode_is_fixed_binder_single_workspace_while_file_mode_keeps_sidebar_toggle() {
    // 文件模式：标签栏最左按钮存在，可收起/展开，Ctrl+B 有效。
    let mut f = H::new_editing();
    assert!(f.app.project.is_none());
    let _ = f.settle(2);
    let hit = f.app.sidebar_toggle_hit;
    assert!(hit.width() >= 24.0 && (hit.left() - (f.app.sidebar_w + 6.0)).abs() < 1.5, "文件模式展开时保留标签栏最左按钮（标签栏从侧栏右缘起）：{hit:?}");
    let _ = f.click_at(hit.center());
    let _ = f.settle(2);
    assert!(!f.app.sidebar_open, "文件模式按钮可收起");
    let hit2 = f.app.sidebar_toggle_hit;
    assert!(hit2.width() >= 24.0 && hit2.left() < 40.0, "文件模式收起后按钮仍在标签栏最左（窗口左缘）：{hit2:?}");
    let _ = f.click_at(hit2.center());
    let _ = f.settle(2);
    assert!(f.app.sidebar_open, "文件模式按钮可展开");
    f.chord(ctrl(), Key::B);
    assert!(!f.app.sidebar_open, "文件模式 Ctrl+B 仍可切换");
    f.chord(ctrl(), Key::B);
    assert!(f.app.sidebar_open);

    // 批 A：工程模式恢复同款侧栏按钮 + Ctrl+B；默认展开，可折叠成正文占满，再展开。欢迎页仍无按钮。
    let dir = root("single-project");
    std::fs::write(dir.join("章.md"), "# 章\n").unwrap();
    let project = Project::create(&dir, "唯一工程").unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar_open = true;
    h.app.sidebar.invalidate();
    let out = h.settle(4);
    assert!(h.app.sidebar_open, "工程默认展开 Binder");
    let th = h.app.sidebar_toggle_hit;
    assert!(th.width() >= 24.0 && (th.left() - (h.app.sidebar_w + 6.0)).abs() < 1.5, "工程模式标签栏最左画同款侧栏按钮：{th:?}");
    assert!(texts_in(&out, th.expand(2.0)).iter().any(|t| t == "‹"), "展开时按钮画收起箭头 ‹");
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file", "new_dir", "archive", "lock"], "工程 Binder 真实显示");
    let _ = h.click_at(th.center());
    let _ = h.settle(3);
    assert!(!h.app.sidebar_open, "点工程侧栏按钮应折叠成正文占满");
    let th2 = h.app.sidebar_toggle_hit;
    assert!(th2.width() >= 24.0 && th2.left() < 40.0, "折叠后按钮仍在标签栏最左（窗口左缘）：{th2:?}");
    let out = h.idle();
    assert!(texts_in(&out, th2.expand(2.0)).iter().any(|t| t == "›"), "折叠后按钮画展开箭头 ›");
    let nodes = a11y(&mut h, 4);
    assert!(nodes.iter().any(|n| n.name == "展开侧栏"), "折叠后 a11y 提供展开侧栏：{nodes:?}");
    let _ = h.click_at(th2.center());
    let _ = h.settle(3);
    assert!(h.app.sidebar_open, "再点工程侧栏按钮恢复 Binder");
    h.chord(ctrl(), Key::B);
    assert!(!h.app.sidebar_open, "工程模式 Ctrl+B 折叠");
    h.chord(ctrl(), Key::B);
    assert!(h.app.sidebar_open, "工程模式 Ctrl+B 再展开");
    // 仍无旧悬浮 hover 把手。
    let old_edge = Pos2::new(h.app.sidebar_w - 2.0, 180.0);
    let _ = h.frame(vec![Event::PointerMoved(old_edge)]);
    let _ = h.settle(2);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("sidebar_handle"))).is_none());
    // 欢迎页仍无家具/无按钮。
    let mut w = H::new();
    let _ = w.settle(3);
    assert!(w.app.doc().show_welcome && w.app.sidebar_toggle_hit == Rect::NOTHING);
    let _ = std::fs::remove_dir_all(&dir);
}


// ============================================================ 1. 新建工程 Save 规范化/守卫：自动补后缀、标题去后缀、已存在普通目录/工程、工程内、.orditex 元数据均拒绝零副作用；英文错误
#[test]
fn new_project_save_normalizes_and_rejects_existing_nested_and_metadata_targets() {
    use orditex_gui::dialog::new_project_default_basename;
    use orditex_gui::sidebar::Mode;
    assert_eq!(new_project_default_basename(true), "未命名工程.orditex");
    assert_eq!(new_project_default_basename(false), "Untitled project.orditex");
    let base = root("save-guards");
    // 无后缀 → 自动补；默认 Save 名字实际返回带后缀也接受。
    let selected = base.join("自动补名");
    let mut h = H::new_editing();
    h.app.new_project_at(&selected);
    let _ = h.settle(4);
    let made = base.join("自动补名.orditex");
    assert!(made.join(".orditex/project.json").is_file() && !selected.exists(), "未带后缀补 .orditex 并只建目标目录：{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(made.clone()));
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "自动补名");
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    assert!(h.app.doc().path.as_ref().map(|p| p.starts_with(&made) && p.is_file()).unwrap_or(false));
    // 已带后缀：不双写。
    let with_ext = base.join("已带后缀.ORDITEX");
    let mut w = H::new_editing();
    w.app.new_project_at(&with_ext);
    let _ = w.settle(4);
    assert!(w.app.project.as_ref().map(|p| p.root() == with_ext.as_path()).unwrap_or(false), "大小写 .ORDITEX 也识别不重复追加：{:?}", w.app.last_error);
    assert!(!base.join("已带后缀.ORDITEX.orditex").exists());
    assert_eq!(w.app.project.as_ref().unwrap().manifest().title, "已带后缀");

    // 已有普通非工程目录同名（传入带后缀路径存在）→ 明确已存在，不转换/不写 manifest。
    let plain = base.join("普通目录.orditex");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("keep.txt"), "keep").unwrap();
    let mut p = H::new_editing();
    p.app.new_project_at(&plain);
    let _ = p.settle(3);
    assert!(p.app.project.is_none() && !plain.join(".orditex").exists(), "普通目录同名不得暗地转换");
    assert_eq!(std::fs::read_to_string(plain.join("keep.txt")).unwrap(), "keep");
    assert!(p.app.toasts.iter().any(|t| t.error && t.text.contains("目标已存在") && t.text.contains("不会覆盖")), "应明确已存在错误：{:?}", p.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());

    // 目标本身已有 manifest → 明确已有工程错误，不打开不覆盖。
    let existing = base.join("已有工程.orditex");
    std::fs::create_dir_all(&existing).unwrap();
    let _seed = Project::create(&existing, "原工程").unwrap();
    let mf = existing.join(".orditex/project.json");
    let before = std::fs::read(&mf).unwrap();
    let mut e = H::new_editing();
    e.app.new_project_at(&existing);
    let _ = e.settle(3);
    assert!(e.app.project.is_none(), "不得暗地打开已有工程");
    assert_eq!(std::fs::read(&mf).unwrap(), before);
    assert!(e.app.toasts.iter().any(|t| t.error && t.text.contains("已经是一个 Orditex 工程")), "应明确已有工程：{:?}", e.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());

    // 所选路径/父目录已在任一工程内部（含新建、含已有子目录）→ 明确嵌套错误且零副作用。
    let outer = base.join("Outer.orditex");
    let _ = std::fs::create_dir_all(&outer).unwrap();
    let _ = Project::create(&outer, "Outer").unwrap();
    // Project::create 直接把 outer 当根；真实结构 outer/.orditex/project.json。
    let nested = outer.join("内层");
    let before_outer: Vec<_> = std::fs::read_dir(&outer).unwrap().flatten().map(|e| e.file_name()).collect();
    for lang in [orditex_gui::i18n::Lang::Zh, orditex_gui::i18n::Lang::En] {
        let mut n = H::new_editing();
        n.app.lang = lang;
        n.app.new_project_at(&nested);
        let _ = n.settle(3);
        assert!(n.app.project.is_none() && !outer.join("内层.orditex").exists(), "工程内不得嵌套新建");
        if lang == orditex_gui::i18n::Lang::Zh { assert!(n.app.toasts.iter().any(|t| t.error && t.text.contains("已经在工程") && t.text.contains("内部")), "{:?}", n.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()); }
        else { assert!(n.app.toasts.iter().any(|t| t.error && t.text.contains("inside the project") && !cjk(&t.text)), "{:?}", n.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()); }
    }
    let after_outer: Vec<_> = std::fs::read_dir(&outer).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before_outer.len(), after_outer.len(), "拒绝嵌套后外层工程零新增");

    // .orditex 元数据目录本身或其中路径（模拟 D:\Desktop\.orditex 异常根）→ 拒绝新建/打开，零改动。
    let weird = outer.join(".orditex");
    let before_meta: Vec<_> = std::fs::read_dir(&weird).unwrap().flatten().map(|e| e.file_name()).collect();
    for target in [weird.clone(), weird.join("Evil"), weird.join("nested.orditex")] {
        let mut m = H::new_editing();
        m.app.new_project_at(&target);
        let _ = m.settle(3);
        assert!(m.app.project.is_none(), "元数据路径不能当新工程：{target:?}");
        assert!(m.app.toasts.iter().any(|t| t.error && t.text.contains(".orditex 元数据目录")), "应明确元数据目录错误：{:?}", m.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
        assert!(!m.app.open_existing_project_at(&target), "元数据目录/其中路径不能当工程根打开：{target:?}");
    }
    let mutated: Vec<_> = std::fs::read_dir(&weird).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before_meta.len(), mutated.len(), ".orditex 元数据目录零新增（未误建 Evil.orditex/project.json）");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 2. 打开正常工程：Binder 不展示 locks/session 等 .orditex 元数据；首文档回归由原生打开用例覆盖
#[test]
fn opened_project_never_lists_metadata_as_documents() {
    use orditex_gui::sidebar::{Mode, RowKind};
    let dir = root("meta-not-doc");
    std::fs::create_dir_all(dir.join("章节")).unwrap();
    std::fs::write(dir.join("章节/真稿.md"), "# 真稿\n").unwrap();
    let _ = Project::create(&dir, "元数据过滤").unwrap();
    // 模拟异常根/杂项：把元数据文件与点目录塞进 .orditex，Binder 不得把它们当普通文档。
    std::fs::create_dir_all(dir.join(".orditex/locks")).unwrap();
    std::fs::write(dir.join(".orditex/locks/fake.md"), "# lock\n").unwrap();
    std::fs::write(dir.join(".orditex/session.json"), "{}").unwrap();
    std::fs::write(dir.join(".orditex/notes.md"), "# metadata\n").unwrap();
    let mut h = H::new_editing();
    h.app.native_dialog_test = Some((orditex_gui::dialog::Kind::OpenProjectFolder { zh: true }, Some(dir.clone())));
    h.app.open_project_prompt(&h.ctx);
    let _ = h.settle(3);
    h.app.sidebar.expanded.insert("章节".into());
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    let rows = &h.app.sidebar.rows;
    assert!(rows.iter().any(|r| r.key.contains("真稿")), "展开章节后真稿应可扫描：{:?}", rows.iter().map(|r| &r.key).collect::<Vec<_>>());
    for bad in ["locks", ".orditex/locks", ".orditex/notes.md", "session.json", "project.json", ".orditex/project.json"] {
        assert!(!rows.iter().any(|r| r.key == bad || r.key.ends_with(&format!("/{bad}")) || r.title == bad), "元数据 {bad} 不得成为 Binder 文档/节点：{:?}", rows.iter().map(|r| (&r.key, r.kind)).collect::<Vec<_>>());
    }
    assert!(rows.iter().all(|r| !r.key.contains("locks") && !r.key.ends_with("session.json") && !r.key.contains("notes.md") || r.kind == RowKind::Archive));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. 幽灵首标签回归：欢迎占位走 new / native open / recent startup / empty project → 恰一个真实工程标签；session 只写真实路径；真内容草稿不误删
#[test]
fn welcome_placeholder_never_becomes_ghost_tab_for_new_open_recent_or_empty_project() {
    let base = root("ghost-tabs");
    // (a) 欢迎占位 + r2 单层自绘 L4 新建工程（临时父目录 + Enter）。
    let new_parent = base.join("new-parent"); std::fs::create_dir_all(&new_parent).unwrap();
    let newp = new_parent.join("未命名工程.orditex");
    let mut a = H::new();
    assert!(a.app.doc().show_welcome && a.app.doc().path.is_none() && a.app.docs.len() == 1);
    a.app.new_project(&a.ctx); let _ = a.settle(3);
    a.app.new_project_dlg.location = new_parent.to_string_lossy().into_owned();
    a.app.new_project_dlg.name = "未命名工程.orditex".into();
    a.app.new_project_dlg.auto_suggested = None; a.app.new_project_dlg.notice = None;
    let _ = a.settle(3);
    a.tap(Key::Enter);
    let _ = a.settle(5);
    assert_eq!(a.app.docs.len(), 1, "新建成功只应有一个真实工程标签");
    let d = a.app.doc();
    assert!(!d.show_welcome && d.path.as_ref().map(|p| p.starts_with(&newp) && p.is_file()).unwrap_or(false) && a.app.active == 0, "active 应是工程根内真实空白稿：{:?}", d.path);
    let dpath = d.path.clone().unwrap();
    assert!(!a.app.docs.iter().any(|d| d.path.is_none()));
    a.app.hot_exit = true; a.app.save_session();
    let sess = orditex_gui::session::load(&newp, std::process::id()).expect("新工程会话应写出");
    assert_eq!(sess.tabs.len(), 1); assert_eq!(sess.tabs[0].path, dpath.to_string_lossy()); assert!(!sess.tabs[0].path.is_empty());

    // (b) 欢迎占位 + 原生打开已有首文档工程。
    let good = base.join("已有.orditex");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::write(good.join("第一章.md"), "# 第一章\n").unwrap();
    let _ = Project::create(&good, "已有").unwrap();
    let mut b = H::new();
    assert!(b.app.doc().show_welcome && b.app.doc().path.is_none());
    b.app.native_dialog_test = Some((orditex_gui::dialog::Kind::OpenProjectFolder { zh: true }, Some(good.clone())));
    b.app.open_project_prompt(&b.ctx);
    let _ = b.settle(5);
    assert_eq!(b.app.docs.len(), 1, "打开已有工程不应残留幽灵占位");
    let real = good.join("第一章.md");
    assert_eq!(b.app.doc().path.as_deref(), Some(real.as_path())); assert_eq!(b.app.active, 0);
    b.app.hot_exit = true; b.app.save_session();
    let sess = orditex_gui::session::load(&good, std::process::id()).expect("已有工程会话");
    assert_eq!(sess.tabs.len(), 1); assert_eq!(sess.tabs[0].path, real.to_string_lossy()); assert!(!sess.tabs.iter().any(|t| t.path.is_empty()));

    // (c) 欢迎占位 + 启动模式 Project 选最近工程。
    let mut c = H::new();
    c.app.config.set_startup(orditex_gui::config::StartupMode::Project);
    c.app.recent = vec![orditex_gui::session::RecentProject { path: good.to_string_lossy().into_owned(), title: "已有".into(), opened_at: 1, tabs: 1 }];
    c.app.apply_startup_mode_with_ctx(&c.ctx);
    let _ = c.settle(5);
    assert_eq!(c.app.docs.len(), 1, "最近工程启动不应有两个同名未命名");
    assert!(c.app.project.as_ref().map(|p| p.root() == good.as_path()).unwrap_or(false));
    assert!(c.app.doc().path.as_ref().map(|p| p.starts_with(&good) && p.is_file()).unwrap_or(false) && c.app.active == 0);
    c.app.hot_exit = true; c.app.save_session();
    let sess = orditex_gui::session::load(&good, std::process::id()).expect("最近启动会话");
    assert_eq!(sess.tabs.len(), 1); assert!(!sess.tabs[0].path.is_empty());

    // (d) 欢迎占位 + 原生打开空工程 → purge 后只生成/打开一个真实工程内未命名稿。
    let empty = base.join("空.orditex");
    std::fs::create_dir_all(&empty).unwrap();
    let _ = Project::create(&empty, "空").unwrap();
    let mut e = H::new();
    assert!(e.app.doc().show_welcome && e.app.doc().path.is_none());
    e.app.native_dialog_test = Some((orditex_gui::dialog::Kind::OpenProjectFolder { zh: true }, Some(empty.clone())));
    e.app.open_project_prompt(&e.ctx);
    let _ = e.settle(5);
    assert_eq!(e.app.docs.len(), 1, "空工程应恰一个真实空白稿");
    let ed = e.app.doc();
    assert!(!ed.show_welcome && ed.path.as_ref().map(|p| p.starts_with(&empty) && p.is_file()).unwrap_or(false) && !ed.readonly && e.app.active == 0 && ed.buffer.len_bytes() == 0);
    let edpath = ed.path.clone().unwrap();
    e.app.hot_exit = true; e.app.save_session();
    let sess = orditex_gui::session::load(&empty, std::process::id()).expect("空工程会话");
    assert_eq!(sess.tabs.len(), 1); assert_eq!(sess.tabs[0].path, edpath.to_string_lossy()); assert!(!sess.tabs[0].path.is_empty());

    // 安全：purge 只清空白干净无路径占位，不误删真正有内容的未保存草稿；已保存未命名稿(path Some)更不动。
    let keep_parent = base.join("keep-parent"); std::fs::create_dir_all(&keep_parent).unwrap();
    let _keep = keep_parent.join("未命名工程.orditex");
    let mut k = H::new();
    {
        let d = k.app.doc_mut(); d.show_welcome = false; d.dirty = true; d.buffer = DocBuffer::from_text("绝不能丢的正文".into());
    }
    k.app.new_project(&k.ctx); let _ = k.settle(3);
    k.app.new_project_dlg.location = keep_parent.to_string_lossy().into_owned();
    k.app.new_project_dlg.name = "未命名工程.orditex".into();
    k.app.new_project_dlg.auto_suggested = None; k.app.new_project_dlg.notice = None;
    let _ = k.settle(3);
    k.tap(Key::Enter);
    let _ = k.settle(5);
    let kept = k.app.docs.iter().find(|d| d.path.is_none() && d.buffer.slice(0..d.buffer.len_bytes()).to_string().contains("绝不能丢的正文"));
    assert!(kept.is_some(), "真正有内容的未保存草稿不得被 purge 误删：{:?}", k.app.docs.iter().map(|d| (&d.path, d.dirty, orditex_core::TextBuffer::len_bytes(&d.buffer))).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 4. 欢迎最近工程/文件卡片 + 独立开关 + 双语/缺失/点击真实打开
#[test]
fn welcome_recent_cards_filter_missing_click_open_honor_toggles_and_i18n() {
    use orditex_gui::config::Config;
    use orditex_gui::recent_files::RecentFile;
    let base = root("welcome-recent");
    let pdir = base.join("我的长篇.orditex");
    std::fs::create_dir_all(&pdir).unwrap();
    std::fs::write(pdir.join("开篇.md"), "# 开篇\n").unwrap();
    let _ = Project::create(&pdir, "我的长篇").unwrap();
    let f1 = base.join("独立笔记.md"); let f2 = base.join("另一篇.txt");
    std::fs::write(&f1, "# 笔记\n").unwrap(); std::fs::write(&f2, "plain\n").unwrap();
    // 配置缺字段默认两个开关都开；显式 false 往返。
    let old: Config = serde_json::from_str("{\"zoom\":1.0}").unwrap();
    assert!(old.show_recent_projects && old.show_recent_files, "旧配置缺欢迎开关默认开");
    let mut h = H::new();
    assert!(h.app.recent.is_empty() && h.app.recent_files.is_empty(), "new_for_test 不读真实最近列表");
    h.app.recent = vec![
        orditex_gui::session::RecentProject { path: pdir.to_string_lossy().into_owned(), title: "我的长篇".into(), opened_at: 20, tabs: 1 },
        orditex_gui::session::RecentProject { path: base.join("已删除工程").to_string_lossy().into_owned(), title: "已删除工程".into(), opened_at: 10, tabs: 3 },
    ];
    h.app.recent_files = vec![
        RecentFile { path: f1.to_string_lossy().into_owned(), title: "独立笔记.md".into(), dir: base.to_string_lossy().into_owned(), opened_at: 30 },
        RecentFile { path: base.join("不存在.md").to_string_lossy().into_owned(), title: "不存在.md".into(), dir: base.to_string_lossy().into_owned(), opened_at: 20 },
        RecentFile { path: f2.to_string_lossy().into_owned(), title: "另一篇.txt".into(), dir: base.to_string_lossy().into_owned(), opened_at: 10 },
    ];
    let out = h.settle(4);
    assert_eq!(h.app.recent.len(), 1, "缺失工程目录应从内存 recent 移除");
    assert_eq!(h.app.recent_files.len(), 2, "缺失文件应从内存最近文件移除");
    assert_eq!(h.app.recent[0].title, "我的长篇");
    let st = h.app.welcome.clone();
    assert_eq!((st.shown_projects, st.shown_files), (1, 2));
    assert_eq!(st.cards.len(), 3);
    let txt = painted(&out);
    for want in ["最近工程", "最近文件", "我的长篇", "独立笔记.md", "另一篇.txt"] { assert!(txt.contains(want), "欢迎卡片缺「{want}」：\n{txt}"); }
    assert!(!txt.contains("已删除工程") && !txt.contains("不存在.md"));
    let nodes = a11y(&mut h, 5);
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name.contains("我的长篇") && n.name.contains(&pdir.to_string_lossy().to_string())), "工程卡片应 Button + 标题/路径可读：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name.contains("独立笔记.md")), "文件卡片应 Button 可读：{nodes:?}");
    // 路径中间省略纯函数：保留头尾、长度受控、短串不变。
    let long = r"D:\非常非常长的文件夹\一层又一层\稿子\独立笔记.md";
    let el = orditex_gui::ui::welcome::elide_middle(long, 18);
    assert!(el.chars().count() <= 18 && el.contains('…') && el.starts_with("D:\\") && el.ends_with("独立笔记.md"));
    assert_eq!(orditex_gui::ui::welcome::elide_middle("短路径", 18), "短路径");
    // 两个开关独立即时：关工程→只剩文件；开工程关文件→只剩工程；全关→两区都无，主按钮仍在。
    h.app.config.show_recent_projects = false;
    let out = h.settle(3);
    let st = h.app.welcome.clone();
    assert_eq!((st.shown_projects, st.shown_files), (0, 2));
    let txt = painted(&out); assert!(!txt.contains("最近工程") && txt.contains("最近文件") && txt.contains("独立笔记.md"));
    h.app.config.show_recent_projects = true; h.app.config.show_recent_files = false;
    let out = h.settle(3);
    let st = h.app.welcome.clone(); assert_eq!((st.shown_projects, st.shown_files), (1, 0));
    let txt = painted(&out); assert!(txt.contains("最近工程") && !txt.contains("最近文件") && !txt.contains("独立笔记.md"));
    h.app.config.show_recent_projects = false;
    let out = h.settle(3);
    assert_eq!((h.app.welcome.shown_projects, h.app.welcome.shown_files), (0, 0));
    let txt = painted(&out); assert!(!txt.contains("最近工程") && !txt.contains("最近文件") && txt.contains("新建文本") && txt.contains("新建工程…"));
    // 英文：两标题/按钮英文、无中文泄漏；配置往返 false 保持。
    h.app.config.show_recent_projects = true; h.app.config.show_recent_files = true; h.app.lang = orditex_gui::i18n::Lang::En;
    let out = h.settle(4);
    let txt = painted(&out);
    for want in ["Recent projects", "Recent files", "My long read"] { let _ = want; }
    assert!(txt.contains("Recent projects") && txt.contains("Recent files") && txt.contains("独立笔记.md"));
    for cjk_bad in ["最近工程", "最近文件"] { assert!(!txt.contains(cjk_bad), "英文欢迎夹中文 {cjk_bad}"); }
    let mut c = Config::default(); c.show_recent_projects = false; c.show_recent_files = true;
    let round: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert!(!round.show_recent_projects && round.show_recent_files);

    // 真点击工程卡片：走最近工程路径，切 Binder、purgeless 恰一个真实项目文档。
    let mut pc = H::new();
    pc.app.recent = vec![orditex_gui::session::RecentProject { path: pdir.to_string_lossy().into_owned(), title: "我的长篇".into(), opened_at: 20, tabs: 1 }];
    let _ = pc.settle(4);
    let card = pc.app.welcome.cards.iter().find(|c| c.project).expect("工程卡片命中").rect;
    let _ = pc.click_at(card.center());
    let _ = pc.settle(4);
    assert!(pc.app.project.as_ref().map(|p| p.root() == pdir.as_path()).unwrap_or(false), "点工程卡片应打开该工程：{:?}", pc.app.last_error);
    assert_eq!(pc.app.docs.len(), 1);
    assert!(pc.app.doc().path.as_ref().map(|p| p.starts_with(&pdir) && p.is_file()).unwrap_or(false));
    assert_eq!(pc.app.sidebar.mode(), orditex_gui::sidebar::Mode::Binder);

    // 真点击文件卡片：走文件打开路由，当前文件模式，无工程，活动文档正是该文件。
    let mut fc = H::new();
    fc.app.recent_files = vec![RecentFile { path: f1.to_string_lossy().into_owned(), title: "独立笔记.md".into(), dir: base.to_string_lossy().into_owned(), opened_at: 30 }];
    fc.app.recent = vec![orditex_gui::session::RecentProject { path: pdir.to_string_lossy().into_owned(), title: "我的长篇".into(), opened_at: 20, tabs: 1 }];
    let _ = fc.settle(4);
    let card = fc.app.welcome.cards.iter().find(|c| !c.project).expect("文件卡片命中").rect;
    let out = fc.click_at(card.center());
    let _ = fc.settle(4);
    assert!(fc.app.project.is_none(), "文件卡片不应切进工程");
    assert_eq!(fc.app.doc().path.as_deref(), Some(f1.as_path()), "活动文档应是点击的独立文件");
    assert!(fc.app.doc().buffer.slice(0..fc.app.doc().buffer.len_bytes()).to_string().contains("# 笔记"));
    let txt = painted(&out);
    let _ = txt;
    // 缺失工程点击路径：可见错误、不崩、内存移除；缺失文件在绘制前过滤并移除。
    let mut mc = H::new();
    let gone = base.join("刚刚消失的工程");
    mc.app.recent = vec![orditex_gui::session::RecentProject { path: gone.to_string_lossy().into_owned(), title: "消失".into(), opened_at: 1, tabs: 1 }];
    mc.app.open_recent(&gone.to_string_lossy());
    let _ = mc.settle(2);
    assert!(mc.app.project.is_none() && mc.app.recent.is_empty(), "缺失工程：不崩，移除内存项");
    assert!(mc.app.toasts.iter().any(|t| t.error && t.text.contains("已经不在了")), "缺失工程应有可见错误：{:?}", mc.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 5. 首选项两个欢迎开关 UI：中文/英文标签可见、独立且即时；默认恢复复位
#[test]
fn prefs_shows_welcome_recent_toggles_in_both_languages() {
    let mut h = H::new_editing();
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 2u8));
    h.app.prefs_open = true;
    let out = h.settle(4);
    let zh = painted(&out);
    for want in ["欢迎页", "显示最近工程", "显示最近文件"] { assert!(zh.contains(want), "中文首选项缺「{want}」"); }
    h.app.config.show_recent_projects = false; h.app.config.show_recent_files = true;
    h.app.config = orditex_gui::config::Config::default();
    assert!(h.app.config.show_recent_projects && h.app.config.show_recent_files, "恢复默认两开关复位为开");
    h.app.config.show_recent_projects = false; h.app.config.show_recent_files = false;
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out = h.settle(3);
    let en = painted(&out);
    for want in ["Welcome page", "Show recent projects", "Show recent files"] { assert!(en.contains(want), "English prefs missing {want}"); }
    for bad in ["欢迎页", "显示最近工程", "显示最近文件"] { assert!(!en.contains(bad), "English prefs leaked {bad}"); }
}

// ============================================================ 6. 侧栏条↔文档图标净距：活动单选与 Ctrl 显式多选（stitch_on）同几何；Binder/文件模式统一；更深缩进仍保持
#[test]
fn sidebar_selected_and_multiselect_bar_has_clear_gap_to_doc_icon() {
    use orditex_gui::sidebar::view::{row_bar_icon_gap, row_bar_rect, row_doc_icon_slot, ROW_BAR_W};
    let base = root("bar-icon-gap");
    let dir = base.join("Proj.orditex");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("章.md"), "# 章\n").unwrap();
    let p = Project::create(&dir, "间距").unwrap();
    let mut h = H::new_editing();
    h.app.sidebar_w = 320.0;
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar_open = true;
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    let row = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "章.md").unwrap().1;
    // 活动单选：真实绘制更新 bar/icon probe；净距 ≥4（实际 6），旧几何为 0。
    h.app.sidebar.selected = Some("章.md".into());
    h.app.sidebar.stitch_selected.clear();
    let _ = h.settle(3);
    let bar = h.app.sidebar.row_bar_hit.expect("活动行应画出选中墨条");
    let (ik, icon) = h.app.sidebar.row_icon_hit.clone().expect("文档行应画出文件图标槽");
    assert_eq!(ik, "章.md");
    assert!((bar.width() - ROW_BAR_W).abs() < 0.01 && (bar.left() - (row.left() + 8.0)).abs() < 0.01);
    let gap_a = icon.left() - bar.right();
    assert!((ROW_BAR_W - 4.0).abs() < 0.01);
    assert!(gap_a >= 4.0, "活动单选条右缘到文档图标左缘应至少 4pt，实际 {gap_a}");
    assert!((gap_a - 6.0).abs() < 0.2, "目标净距 6pt，实际 {gap_a}");
    // Ctrl 显式多选行（stitch_on）：accent 蓝条同一几何，净距同样 ≥4。
    h.app.sidebar.selected = None;
    h.app.sidebar.stitch_selected = vec!["章.md".into()];
    let _ = h.settle(3);
    let bar_m = h.app.sidebar.row_bar_hit.expect("多选行应画出 accent 条");
    let (_, icon_m) = h.app.sidebar.row_icon_hit.clone().expect("多选行仍有图标槽");
    let gap_m = icon_m.left() - bar_m.right();
    assert!(gap_m >= 4.0 && (gap_m - gap_a).abs() < 0.05, "多选条与活动条同几何净距：{gap_m} vs {gap_a}");
    assert!(bar_m.height() > bar.height(), "多选可选中的条更高（既有差异），水平间距一致");
    // 纯几何跨 depth：每级缩进仅令图标更右移，条不动 → 深层净距≥6；归档宽图标仍≥4。
    for depth in [0u16, 1, 2, 5] {
        assert!(row_bar_icon_gap(row, depth, false) >= 6.0 - 0.001, "depth {depth} 文档净距");
        assert!(row_bar_icon_gap(row, depth, true) >= 4.0 - 0.001, "depth {depth} 归档宽图标净距");
    }
    assert_eq!(row_doc_icon_slot(row, 2).left() - row_doc_icon_slot(row, 0).left(), 2.0 * orditex_gui::sidebar::INDENT);
    let _ = row_bar_rect(row, true, 1.0);
    // 文件模式同款行布局/同款探针。
    let notes = base.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("散稿.md"), "# 散稿\n").unwrap();
    let mut f = H::new_editing();
    f.app.project = None;
    f.app.sidebar_w = 320.0;
    f.app.sidebar_open = true;
    f.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    f.app.sidebar.browse = Some(notes.clone());
    f.app.sidebar.selected = Some("散稿.md".into());
    f.app.sidebar.invalidate();
    let _ = f.settle(6);
    let fbar = f.app.sidebar.row_bar_hit.expect("文件模式选中行也画条");
    let (fk, ficon) = f.app.sidebar.row_icon_hit.clone().expect("文件模式文档图标槽");
    assert_eq!(fk, "散稿.md");
    let fgap = ficon.left() - fbar.right();
    assert!(fgap >= 4.0 && (fgap - 6.0).abs() < 0.2, "文件模式净距应与 Binder 同：{fgap}");
    let _ = std::fs::remove_dir_all(&base);
}
