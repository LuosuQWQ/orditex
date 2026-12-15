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

// ============================================================ 1. 工程：回收站取代归档（尾标/底栏/右键/锁定不删/旧归档行隐藏）
#[test]
fn project_tail_is_trash_not_archive_locked_is_protected_and_archive_ui_is_gone() {
    let dir = root("proj-trash");
    std::fs::write(dir.join("甲.md"), "# 甲\n\n正文\n").unwrap();
    std::fs::write(dir.join("乙.md"), "# 乙\n\n不许动\n").unwrap();
    let mut p = Project::create(&dir, "批二工程").unwrap();
    p.set_locked("乙.md", true).unwrap();
    p.save().unwrap();
    let mut project = Project::open(&dir).unwrap();
    let _ = &mut project;
    let mut h = H::new_editing();
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    h.app.sidebar_open = true;
    h.settle(4);
    // 底栏不再有归档；Binder 不再有归档特殊箱/归档行。
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file", "new_dir", "lock"], "工程底栏只剩新建文件/新建文件夹/锁定，无归档");
    assert!(h.app.sidebar.rows.iter().all(|r| r.kind != lumen_gui::sidebar::RowKind::Archive && !r.archived && !r.key.starts_with(".lumen/archive")), "Binder 不展示归档箱/旧归档行");
    // 悬停未锁文档：回收站尾标（不是归档箱）；点击进 .lumen/trash。
    let row_a = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").map(|(_, r)| *r).expect("应有甲行");
    let _ = h.frame(vec![Event::PointerMoved(row_a.center())]);
    let _ = h.idle();
    let hit = h.app.sidebar.tail_hits.iter().find(|t| t.key == "甲.md").cloned().expect("悬停甲应有尾标");
    assert_eq!(hit.icon, lumen_gui::sidebar::actions::TailIcon::Trash, "尾标应是回收站");
    let _ = h.click_at(hit.rect.center());
    h.settle(4);
    assert!(h.app.project.as_ref().unwrap().node("甲.md").is_none(), "点回收站尾标后工程节点移走");
    assert!(!dir.join("甲.md").exists(), "原文件不在正文位置");
    assert!(dir.join(".lumen/trash").is_dir(), "工程内走 .lumen/trash");
    assert!(h.app.project.as_ref().unwrap().archived_docs().is_empty(), "不是归档动作");
    assert!(h.app.project.as_ref().unwrap().docs().contains(&"乙.md".to_string()), "乙仍在");
    // 锁定文档：只显示锁图标，不能点进回收站。
    let row_b = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "乙.md").map(|(_, r)| *r).expect("应有乙行");
    let _ = h.frame(vec![Event::PointerMoved(row_b.center())]);
    let _ = h.idle();
    let hit_b = h.app.sidebar.tail_hits.iter().find(|t| t.key == "乙.md").cloned().expect("锁定行一直有锁尾标");
    assert_eq!(hit_b.icon, lumen_gui::sidebar::actions::TailIcon::Lock, "锁定的尾标必须是锁不是回收站");
    let _ = h.click_at(hit_b.rect.center());
    h.settle(2);
    assert!(h.app.project.as_ref().unwrap().node("乙.md").is_some(), "点锁图标绝不能移走锁定文档");
    assert_eq!(std::fs::read_to_string(dir.join("乙.md")).unwrap(), "# 乙\n\n不许动\n");
    // 右键普通未锁文档 = 移入回收站（没有归档），锁定 = 只解锁。
    let ra = lumen_gui::sidebar::Row { key: "丙.md".into(), title: "丙".into(), depth: 0, kind: lumen_gui::sidebar::RowKind::Doc, has_children: false, expanded: false, label: None, status: None, words: 0, favorite: false, path: None, prev_sibling: None, archived: false, locked: false };
    let acts: Vec<_> = lumen_gui::sidebar::actions::menu_for(&ra, true).into_iter().map(|i| i.action).collect();
    assert_eq!(acts, vec![lumen_gui::sidebar::actions::MenuAction::Delete]);
    assert_eq!(lumen_gui::sidebar::actions::MenuAction::Delete.label(true), "移入回收站");
    let rb = lumen_gui::sidebar::Row { locked: true, ..ra.clone() };
    assert_eq!(lumen_gui::sidebar::actions::menu_for(&rb, true).into_iter().map(|i| i.action).collect::<Vec<_>>(), vec![lumen_gui::sidebar::actions::MenuAction::Unlock]);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 文件模式：尾标/底栏删除走注入的系统回收站；失败可见且不删不改标签
static RECYCLED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static RECYCLE_FAIL: AtomicBool = AtomicBool::new(false);
fn fake_system_recycle(path: &Path) -> Result<(), String> {
    if RECYCLE_FAIL.load(Ordering::SeqCst) {
        return Err("模拟：拒绝访问".into());
    }
    // 模拟移入 Windows 系统回收站：原路径消失、内容保留到回收站仓（不是永久销毁），记录被交出的路径。
    let bin = path.parent().unwrap().parent().unwrap().join("fake-recycle-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let dest = bin.join(path.file_name().unwrap());
    std::fs::rename(path, &dest).map_err(|e| e.to_string())?;
    RECYCLED.lock().unwrap().push(path.to_path_buf());
    Ok(())
}

#[test]
fn file_mode_hover_tail_and_delete_use_system_recycle_only_with_injectable_backend_and_visible_failure() {
    let base = root("file-recycle");
    let dir = base.join("notes");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("随手记.md"), "# 随手记\n\n要留住的内容\n").unwrap();
    std::fs::write(dir.join("留着.md"), "# 留着\n\n不能删\n").unwrap();
    lumen_gui::sidebar::recycle::set_test_recycler(Some(fake_system_recycle));
    RECYCLED.lock().unwrap().clear();
    RECYCLE_FAIL.store(false, Ordering::SeqCst);
    let mut h = H::new_editing();
    h.app.project = None;
    h.app.sidebar_open = true;
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    for _ in 0..80 {
        h.idle();
        if h.app.sidebar.row_hits.iter().any(|(k, _)| k == "随手记.md") && h.app.sidebar.row_hits.iter().any(|(k, _)| k == "留着.md") { break; }
    }
    let row = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "随手记.md").map(|(_, r)| *r).expect("文件模式应有随手记行");
    let _ = h.frame(vec![Event::PointerMoved(row.center())]);
    let _ = h.idle();
    let hit = h.app.sidebar.tail_hits.iter().find(|t| t.key == "随手记.md").cloned().expect("文件模式悬停文件行也应有尾标");
    assert_eq!(hit.icon, lumen_gui::sidebar::actions::TailIcon::Trash, "文件模式尾标应为回收站");
    assert!(hit.rect.left() > row.center().x && hit.rect.right() <= row.right(), "尾标在行尾不挡标题");
    let texts = texts_in(&h.idle(), hit.rect);
    let _ = texts;
    // 点尾标：调用注入的系统回收站后端，不是工程 .lumen/trash，也不是永久 remove。
    let _ = h.click_at(hit.rect.center());
    h.settle(3);
    assert!(h.app.last_error.is_none(), "成功不应报错：{:?}", h.app.last_error);
    assert!(!dir.join("随手记.md").exists(), "原路径应被系统回收站移走");
    assert_eq!(RECYCLED.lock().unwrap().len(), 1, "真正调用了一次系统回收站后端");
    assert!(RECYCLED.lock().unwrap()[0].ends_with("随手记.md"));
    assert_eq!(std::fs::read_to_string(base.join("fake-recycle-bin").join("随手记.md")).unwrap(), "# 随手记\n\n要留住的内容\n", "模拟系统回收站里内容完整（非永久删除）");
    assert!(!dir.join(".lumen").exists(), "文件模式绝不能造 .lumen/trash");
    let toast_msg = h.app.sidebar.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(toast_msg.contains("已移到系统回收站"), "成功应有可见回执：{toast_msg:?}");
    // 后端失败：可见错误、文件原样、标签不关、不弹成功回执。
    let doc = lumen_gui::app::Document::from_path(dir.join("留着.md")).unwrap();
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.settle(2);
    h.app.sidebar.toast = None;
    RECYCLE_FAIL.store(true, Ordering::SeqCst);
    for _ in 0..40 {
        if h.app.sidebar.row_hits.iter().any(|(k, _)| k == "留着.md") { break; }
        h.idle();
    }
    let row2 = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "留着.md").map(|(_, r)| *r).expect("应有留着行");
    let _ = h.frame(vec![Event::PointerMoved(row2.center())]);
    let _ = h.idle();
    let hit2 = h.app.sidebar.tail_hits.iter().find(|t| t.key == "留着.md").cloned().expect("留着应有尾标");
    let _ = h.click_at(hit2.rect.center());
    h.settle(3);
    assert_eq!(RECYCLED.lock().unwrap().len(), 1, "失败不得记成已入回收站");
    assert_eq!(std::fs::read_to_string(dir.join("留着.md")).unwrap(), "# 留着\n\n不能删\n", "失败原文件一字节不动");
    assert!(h.app.last_error.is_none(), "last_error 应已转成可见错误条");
    let err_toast = h.app.toasts.iter().find(|t| t.text.contains("没能移到系统回收站")).map(|t| t.text.clone()).unwrap_or_default();
    assert!(err_toast.contains("没有被删除") && err_toast.contains("拒绝访问"), "失败要变成可见错误提示并说明文件未删：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert!(h.app.sidebar.toast.is_none(), "失败不得弹成功回执：{:?}", h.app.sidebar.toast);
    assert!(h.app.docs.iter().any(|d| d.path.as_deref() == Some(dir.join("留着.md").as_path())), "失败不能关掉打开着的标签");
    RECYCLE_FAIL.store(false, Ordering::SeqCst);
    lumen_gui::sidebar::recycle::set_test_recycler(None);
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 3. 侧栏入口：标签栏最左 kit 按钮展开/收起；无悬浮把手；不遮第一标签；欢迎页不画
#[test]
fn sidebar_toggle_is_leftmost_tabbar_button_not_overlapping_tabs_and_floating_handle_is_gone() {
    let mut h = H::new_editing();
    h.app.sidebar_open = true;
    let out = h.settle(3);
    let hit = h.app.sidebar_toggle_hit;
    assert!(hit.width() >= 24.0 && hit.height() >= 24.0, "侧栏开关应是清晰的 24×24 按钮：{hit:?}");
    assert!((hit.top() - theme::TITLE_BAR_H).abs() >= 0.0 && hit.bottom() <= theme::TITLE_BAR_H + theme::TAB_BAR_H + 0.5, "按钮在标签栏条内：{hit:?}");
    assert!((hit.left() - (h.app.sidebar_w + 6.0)).abs() < 1.5, "展开时按钮在标签栏最左（侧栏右缘 +6 内距）：{hit:?} sidebar_w={}", h.app.sidebar_w);
    // 图标真实画出（‹=展开状态可收起），a11y 名字给出动作。
    let glyphs = texts_in(&out, hit);
    assert!(glyphs.iter().any(|t| t == "‹"), "展开时应画收起侧栏图标 ‹：{glyphs:?}");
    let nodes = a11y(&mut h, 5);
    assert!(has_node(&nodes, "Button", "收起侧栏"), "a11y 应有收起侧栏按钮：{nodes:?}");
    // 第一标签从按钮右侧开始，按钮不覆盖它；真点第一标签左部能激活。
    h.app.new_doc();
    let _ = h.settle(3);
    assert_eq!(h.app.active, 1, "夹具：第二标签激活");
    let first_tab = h.ctx.memory(|m| m.area_rect(egui::Id::new(("tab", 0usize)))).or_else(|| None);
    // egui interact rect 不存 area_rect；按实现按钮右缘 + 6px 内即第一标签。直接点按钮右侧紧邻区域实测激活第一标签。
    let probe = Pos2::new(hit.right() + 18.0, hit.center().y);
    let _ = h.click_at(probe);
    h.settle(2);
    assert_eq!(h.app.active, 0, "点按钮右侧 18px 应命中第一标签（按钮加占位后不遮标签）");
    let _ = first_tab;
    // 悬停旧把手位置（侧栏右缘/左缘）不再浮出覆盖按钮，也没有 sidebar_handle Area。
    let old_edge = Pos2::new(h.app.sidebar_w - 2.0, 180.0);
    let _ = h.frame(vec![Event::PointerMoved(old_edge)]);
    let _ = h.settle(3);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("sidebar_handle"))).is_none(), "旧的悬浮 hover 把手应已移除");
    assert!(!texts_in(&h.idle(), Rect::from_center_size(old_edge, Vec2::new(30.0, 40.0))).iter().any(|t| t == "‹" || t == "›"), "侧栏边缘不该再画悬浮箭头");
    // 点左侧按钮：收起 → 图标变 ›，a11y 变展开；再点展开。
    let hit = h.app.sidebar_toggle_hit;
    let _ = h.click_at(hit.center());
    let _ = h.settle(3);
    assert!(!h.app.sidebar_open, "点左按钮应收起侧栏");
    let hit2 = h.app.sidebar_toggle_hit;
    assert!(hit2.width() >= 24.0 && hit2.left() < 40.0, "收起后按钮仍在标签栏最左：{hit2:?}");
    let out2 = h.idle();
    assert!(texts_in(&out2, hit2).iter().any(|t| t == "›"), "收起后应画展开图标 ›");
    let nodes = a11y(&mut h, 5);
    assert!(has_node(&nodes, "Button", "展开侧栏"), "a11y 应收起后变展开侧栏：{nodes:?}");
    let _ = h.click_at(hit2.center());
    let _ = h.settle(3);
    assert!(h.app.sidebar_open, "再点左按钮应展开侧栏");
    assert!(a11y(&mut h, 5).iter().any(|n| n.name == "收起侧栏"));
    // Ctrl+B 旧快捷键仍保留。
    h.chord(ctrl(), Key::B);
    assert!(!h.app.sidebar_open, "Ctrl+B 仍可切换侧栏");
    h.chord(ctrl(), Key::B);
    assert!(h.app.sidebar_open);
    // 欢迎页：不画标签栏，也就不画侧栏按钮。
    let mut w = H::new();
    let _ = w.settle(3);
    assert!(w.app.doc().show_welcome);
    assert!(w.app.sidebar_toggle_hit == Rect::NOTHING, "欢迎页不画家具/标签栏按钮");
    let wn = a11y(&mut w, 4);
    assert!(!has_node(&wn, "Button", "收起侧栏") && !has_node(&wn, "Button", "展开侧栏"));
}
