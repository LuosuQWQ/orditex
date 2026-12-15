//! 产品批二无头验收：回收站取代归档（工程尾标/底栏/右键 + 文件模式系统回收站注入与失败回滚）、侧栏按钮入口。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::LumenApp;
use lumen_gui::theme;
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;
const DOC: &str = "# Draft\n\nbody\n";

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }
fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("product-batch1-{}", std::process::id())).join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct H { ctx: egui::Context, app: LumenApp, t: f64, mods: Modifiers }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = LumenApp::new_for_test();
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
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    h.app.sidebar_open = true;
    h.settle(5);
    // 工程底栏恢复归档按钮；只有一个归档特殊箱，工程内不再摆回收站节点。
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file", "new_dir", "archive", "lock"], "工程底栏应恢复归档");
    assert!(h.app.sidebar.rows.iter().any(|r| r.kind == lumen_gui::sidebar::RowKind::Archive && r.key == ".lumen/archive"), "工程侧应展示归档特殊文件夹：{:?}", h.app.sidebar.rows.iter().map(|r| (&r.key, r.kind)).collect::<Vec<_>>());
    assert!(!h.app.sidebar.rows.iter().any(|r| r.key.contains("trash") || r.key.contains("回收站")), "工程内不应再摆回收站节点");
    let _ = h.settle(3);
    // 未锁文档：悬停尾标是归档（不是回收站/移入回收站）。
    let row_a = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").map(|(_, r)| *r).expect("应有甲行");
    let _ = h.frame(vec![Event::PointerMoved(row_a.center())]);
    let _ = h.idle();
    let hit = h.app.sidebar.tail_hits.iter().find(|t| t.key == "甲.md").cloned().expect("悬停甲应有尾标");
    assert_eq!(hit.icon, lumen_gui::sidebar::actions::TailIcon::Archive, "工程尾标应是归档");
    let _ = h.click_at(hit.rect.center());
    h.settle(4);
    // 归档 = 移入工程内 `.lumen/archive/...` 保留内容，不是删除。
    let archived_abs = dir.join(".lumen/archive/甲.md");
    assert!(!dir.join("甲.md").exists(), "原正文位置不再有它");
    assert!(archived_abs.is_file(), "归档后文档应保存在工程内 .lumen/archive：{:?}", archived_abs);
    assert_eq!(std::fs::read_to_string(&archived_abs).unwrap(), "# 甲\n\n正文\n", "归档不是删除，内容完整保留");
    assert!(h.app.project.as_ref().unwrap().archived_docs().iter().any(|r| r.ends_with("甲.md")), "manifest 应记入归档");
    assert!(dir.join(".lumen/archive").is_dir());
    // 锁定文档：只显示锁，点击不能归档。
    let row_b = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "乙.md").map(|(_, r)| *r).expect("应有乙行");
    let _ = h.frame(vec![Event::PointerMoved(row_b.center())]);
    let _ = h.idle();
    let hit_b = h.app.sidebar.tail_hits.iter().find(|t| t.key == "乙.md").cloned().expect("锁定行应有锁尾标");
    assert_eq!(hit_b.icon, lumen_gui::sidebar::actions::TailIcon::Lock, "锁定的尾标是锁");
    let _ = h.click_at(hit_b.rect.center());
    h.settle(2);
    assert!(dir.join("乙.md").is_file(), "锁定文档不能归档/移动");
    assert!(h.app.project.as_ref().unwrap().archived_docs().iter().all(|r| !r.ends_with("乙.md")));
    // 右键规则：普通未锁=归档；锁定=解锁；归档文档=还原+删除；归档文件夹=清空归档+删除。
    let mk = |key: &str, kind: lumen_gui::sidebar::RowKind, archived: bool, locked: bool| lumen_gui::sidebar::Row { key: key.into(), title: key.into(), depth: 0, kind, has_children: false, expanded: false, label: None, status: None, words: 0, favorite: false, path: None, prev_sibling: None, archived, locked };
    use lumen_gui::sidebar::actions::{menu_for, MenuAction, TailIcon};
    let plain = mk("丙.md", lumen_gui::sidebar::RowKind::Doc, false, false);
    assert_eq!(menu_for(&plain, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock]);
    assert_eq!(TailIcon::Archive, hit.icon);
    let locked = mk("乙.md", lumen_gui::sidebar::RowKind::Doc, false, true);
    assert_eq!(menu_for(&locked, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInspector, MenuAction::Unlock]);
    let arch_doc = mk(".lumen/archive/甲.md", lumen_gui::sidebar::RowKind::Doc, true, false);
    assert_eq!(menu_for(&arch_doc, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::RestoreArchive, MenuAction::OpenInspector, MenuAction::Delete], "归档中的文档可还原、检查或右键删除");
    let arch_folder = mk(".lumen/archive", lumen_gui::sidebar::RowKind::Archive, false, false);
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
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Files);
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
    assert_eq!(menu.items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![lumen_gui::sidebar::actions::MenuAction::Open, lumen_gui::sidebar::actions::MenuAction::Rename, lumen_gui::sidebar::actions::MenuAction::OpenInspector, lumen_gui::sidebar::actions::MenuAction::Delete]);
    assert_eq!(menu.items[3].action.label(true), "删除");
    let first = Rect::from_min_size(egui::pos2(menu_rect.left() + 4.0, menu_rect.top() + 4.0 + 3.0 * lumen_gui::sidebar::actions::MENU_ROW_H), Vec2::new(lumen_gui::sidebar::actions::MENU_W - 8.0, lumen_gui::sidebar::actions::MENU_ROW_H));
    let _ = h.click_at(first.center());
    let hits = h.app.sidebar.confirm_hits.expect("删除应先确认");
    let _ = h.click_at(hits.ok.center());
    h.settle(3);
    // 真的普通删除，不造任何应用内/系统回收站目录。
    assert!(!dir.join("随手记.md").exists(), "文件应已普通删除");
    assert!(!dir.join(".lumen").exists() && !dir.join("回收站").exists(), "不创建任何应用内回收站文件夹");
    assert!(h.app.deleted_file_undo.is_some(), "删除成功应保留应用内撤销缓冲");
    let toast = h.app.sidebar.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(toast.contains("已删除") && toast.contains("Ctrl+Z"), "成功提示应告知可撤销：{toast}");
    // Ctrl+Z：原路径、原字节恢复。
    h.chord(ctrl(), Key::Z);
    h.settle(3);
    assert!(h.app.deleted_file_undo.is_none(), "撤销一次后缓冲消费");
    assert!(dir.join("随手记.md").is_file(), "Ctrl+Z 应把文件恢复到原路径");
    assert_eq!(std::fs::read_to_string(dir.join("随手记.md")).unwrap(), "# 随手记\n\n要留住的内容\n", "恢复内容应逐字节一致");
    assert!(!dir.join(".lumen").join("trash").exists(), "撤销也不该创建 .lumen/trash（打开文件自己的 locks 元数据不算回收站）");
    // 删除失败路径：目标读不到/删不掉（这里用不存在的文件键触发 NotFound）→ 可见错误、不登记撤销、不弹成功。
    h.app.toasts.clear();
    h.app.deleted_file_undo = None;
    let ok = lumen_gui::sidebar::actions::delete_row(&mut h.app, "不存在.md", h.t + 1.0);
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
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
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

// ============================================================ 4. 批 B：新建工程走原生 Save File（同 poll 注入）；默认名/扩展名、未带后缀自动补、标题去后缀、给空白稿、取消无副作用；旧自绘不打开
#[test]
fn new_project_uses_native_save_picker_and_never_opens_legacy_dialog() {
    assert_eq!(lumen_gui::dialog::new_project_default_file_name(true), "未命名工程.lumen");
    assert_eq!(lumen_gui::dialog::new_project_default_file_name(false), "Untitled project.lumen");
    assert_eq!(lumen_gui::dialog::NEW_PROJECT_FILTER_EXT, &["lumen"]);
    let base = root("native-new-project");
    // 模拟用户在 Save 对话框把默认名改成「我选的新工程」但没写后缀：业务层补 .lumen 并新建该目录。
    let selected = base.join("我选的新工程");
    let target = base.join("我选的新工程.lumen");
    let mut h = H::new_editing();
    h.app.last_error = Some("旧错误".into());
    h.app.native_dialog_test = Some((lumen_gui::dialog::Kind::NewProjectSave { zh: true }, Some(selected.clone())));
    h.app.new_project(&h.ctx);
    assert!(!h.app.new_project_dlg.open, "产品入口不得再打开旧自绘 L4");
    let _ = h.settle(4);
    assert!(h.app.project.as_ref().map(|p| p.root() == target.as_path()).unwrap_or(false), "未带 .lumen 应自动补后缀且建在该目录：{:?} err={:?}", h.app.project.as_ref().map(|p| p.root().to_path_buf()), h.app.last_error);
    assert!(target.join(".lumen/project.json").is_file(), "manifest 应真实落盘在 .lumen 目录式工程包：{:?}", std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    assert!(!selected.exists(), "不能在未带后缀的原始路径额外建目录");
    assert!(h.app.last_error.is_none());
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "我选的新工程", "标题去掉 .lumen 后缀");
    assert!(h.app.sidebar_open && h.app.sidebar.mode() == lumen_gui::sidebar::Mode::Binder);
    assert!(!h.app.doc().show_welcome && h.app.doc().buffer.len_bytes() == 0 && !h.app.doc().readonly, "应给可写空白稿");
    assert!(h.app.doc().path.as_ref().map(|p| p.starts_with(&target) && p.is_file()).unwrap_or(false), "空白稿落进新工程");
    // 已带后缀：不重复追加。
    let with_ext = base.join("第二本.lumen");
    let mut d = H::new_editing();
    d.app.native_dialog_test = Some((lumen_gui::dialog::Kind::NewProjectSave { zh: true }, Some(with_ext.clone())));
    d.app.new_project(&d.ctx);
    let _ = d.settle(4);
    assert!(with_ext.join(".lumen/project.json").is_file(), "已带后缀保持，不产生 .lumen.lumen：{:?}", d.app.last_error);
    assert_eq!(d.app.project.as_ref().map(|p| p.manifest().title.clone()), Some("第二本".into()));
    // 取消（None）：不创建任何东西、不报错、不改旧工程状态。
    let base2 = root("native-cancel");
    let target_c = base2.join("取消不应创建");
    let mut c = H::new_editing();
    c.app.native_dialog_test = Some((lumen_gui::dialog::Kind::NewProjectSave { zh: true }, None));
    c.app.new_project(&c.ctx);
    let _ = c.settle(3);
    assert!(c.app.project.is_none() && !target_c.exists() && !base2.join("取消不应创建.lumen").exists(), "取消不建工程");
    assert!(!c.app.new_project_dlg.open && c.app.last_error.is_none());
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&base2);
}
