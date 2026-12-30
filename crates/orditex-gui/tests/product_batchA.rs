//! 产品批 A 无头验收：原生新建/打开工程、侧栏空白根菜单、归档置底、双模式侧栏折叠、标签指示间距、拖拽 ghost、全屏恢复计划。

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

impl H {
    fn right_click_here(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
    }
}
fn text_sizes(out: &FullOutput, needle: &str) -> Vec<Rect> {
    fn walk(s: &egui::Shape, needle: &str, v: &mut Vec<Rect>) {
        match s {
            egui::Shape::Text(t) if t.galley.text() == needle => v.push(Rect::from_min_size(t.pos, t.galley.size())),
            egui::Shape::Vec(x) => for s in x { walk(s, needle, v); },
            _ => {}
        }
    }
    let mut v = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, needle, &mut v); }
    v
}
fn circles_in(out: &FullOutput, area: Rect) -> Vec<(Pos2, f32)> {
    fn walk(s: &egui::Shape, area: Rect, v: &mut Vec<(Pos2, f32)>) {
        match s {
            egui::Shape::Circle(c) if area.contains(c.center) => v.push((c.center, c.radius)),
            egui::Shape::Vec(x) => for s in x { walk(s, area, v); },
            _ => {}
        }
    }
    let mut v = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut v); }
    v
}

// ============================================================ 1. 打开工程：原生目录（同 poll 注入）；有 manifest 打开并先开已有首文档，无 manifest 明确报错不新建；取消无副作用
#[test]
fn open_project_native_valid_invalid_cancel_and_first_doc() {
    use orditex_gui::dialog::Kind;
    use orditex_gui::sidebar::Mode;
    let base = root("open-project-native");
    // 有效工程：有两篇文档，打开后保持原 manifest 字节、打开已有首文档而不是新建空稿。
    let good = base.join("Good");
    std::fs::create_dir_all(&good).unwrap();
    std::fs::write(good.join("A.md"), "# A\n\n第一篇\n").unwrap();
    std::fs::write(good.join("B.md"), "# B\n").unwrap();
    let _ = Project::create(&good, "已有好工程").unwrap();
    let manifest = good.join(".orditex/project.json");
    let before = std::fs::read(&manifest).unwrap();
    let mut h = H::new_editing();
    h.app.sidebar_open = true;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.native_dialog_test = Some((Kind::OpenProjectFolder { zh: true }, Some(good.clone())));
    h.app.open_project_prompt(&h.ctx);
    assert!(!h.app.new_project_dlg.open, "打开工程不弹旧自绘");
    let _ = h.settle(4);
    assert!(h.app.last_error.is_none(), "{:?}", h.app.last_error);
    let p = h.app.project.as_ref().expect("有效工程应打开");
    assert_eq!(p.root(), good.as_path());
    assert_eq!(p.manifest().title, "已有好工程", "保留原标题");
    assert_eq!(h.app.sidebar.mode(), Mode::Binder, "成功后 Binder");
    assert!(h.app.sidebar_open, "成功后工程侧栏展开");
    let d = h.app.doc();
    assert_eq!(d.path.as_deref(), Some(good.join("A.md").as_path()), "应打开已有首个文档");
    assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), "# A\n\n第一篇\n", "内容是已有文档");
    assert_eq!(std::fs::read(&manifest).unwrap(), before, "打开已有工程不改写 manifest/不新建草稿");
    assert!(!good.join("Draft.md").exists());

    // 取消：当前工程/文档/字节完全不变，不报错。
    h.app.native_dialog_test = Some((Kind::OpenProjectFolder { zh: true }, None));
    h.app.open_project_prompt(&h.ctx);
    let _ = h.settle(3);
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(good.clone()));
    assert_eq!(h.app.doc().path.as_deref(), Some(good.join("A.md").as_path()));
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
    assert!(h.app.last_error.is_none() && h.app.toasts.is_empty(), "取消无副作用无报错");
    assert!(h.app.native_dialog_test.is_none());

    // 非工程目录：明确可见错误；不创建 .orditex/project.json、不暗地新建、已有工程状态不被替换。
    let bad = base.join("NotAProject");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("note.txt"), "keep").unwrap();
    h.app.native_dialog_test = Some((Kind::OpenProjectFolder { zh: true }, Some(bad.clone())));
    h.app.open_project_prompt(&h.ctx);
    let _ = h.settle(3);
    assert!(!bad.join(".orditex").exists(), "不得在非工程目录创建 .orditex");
    assert_eq!(std::fs::read_dir(&bad).unwrap().count(), 1, "不创建任何文件");
    let errs: Vec<String> = h.app.toasts.iter().filter(|t| t.error).map(|t| t.text.clone()).collect();
    assert!(errs.iter().any(|m| m.contains("不是 Orditex 工程") && m.contains("没有新建或改动")), "应明确提示不是工程：{errs:?}");
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(good.clone()), "拒绝时保留原工程");
    // 英文错误：全英文可见，不含中文。
    let mut e = H::new_editing();
    e.app.lang = orditex_gui::i18n::Lang::En;
    e.app.native_dialog_test = Some((Kind::OpenProjectFolder { zh: false }, Some(bad.clone())));
    e.app.open_project_prompt(&e.ctx);
    let _ = e.settle(3);
    assert!(e.app.project.is_none() && !bad.join(".orditex").exists());
    let errs: Vec<String> = e.app.toasts.iter().filter(|t| t.error).map(|t| t.text.clone()).collect();
    assert!(errs.iter().any(|m| m.contains("isn't a Orditex project") && !cjk(m)), "英文错误应可见无中文：{errs:?}");

    // 有效但空工程：没有可打开文档 → 给工程内未命名空白稿（可写）并最近工程记录。
    let empty = base.join("EmptyProj");
    std::fs::create_dir_all(&empty).unwrap();
    let _ = Project::create(&empty, "空工程").unwrap();
    let mut z = H::new_editing();
    z.app.native_dialog_test = Some((Kind::OpenProjectFolder { zh: true }, Some(empty.clone())));
    z.app.open_project_prompt(&z.ctx);
    let _ = z.settle(4);
    assert!(z.app.project.as_ref().map(|p| p.root() == empty.as_path()).unwrap_or(false));
    let zd = z.app.doc();
    assert!(!zd.show_welcome && zd.buffer.len_bytes() == 0 && !zd.readonly, "空工程应给可写空白稿");
    assert!(zd.path.as_ref().map(|p| p.starts_with(&empty) && p.is_file()).unwrap_or(false), "空白稿落在工程根：{:?}", zd.path);
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 2. 侧栏空白右键：工程根/文件浏览根新建文件、文件夹；不误伤行/滚动条/底栏
#[test]
fn sidebar_blank_right_click_creates_at_project_root_and_file_browse_root() {
    use orditex_gui::sidebar::actions::{self, MenuAction, ROOT_MENU_KEY};
    let base = root("blank-root-menu");
    let dir = base.join("Proj");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("根.md"), "# 根\n").unwrap();
    let p = Project::create(&dir, "根菜单工程").unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar_open = true;
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    let panel = h.app.sidebar.panel_rect;
    let footer_top = h.app.sidebar.footer_hits.bar.top();
    let last_row_bottom = h.app.sidebar.row_hits.iter().map(|(_, r)| r.bottom()).fold(0.0_f32, f32::max);
    let blank = Pos2::new(panel.left() + 70.0, ((last_row_bottom + 16.0).min(footer_top - 16.0)).max(panel.top() + 80.0));
    assert!(blank.y > last_row_bottom && blank.y < footer_top, "选在行下方、底栏上方空白：{blank:?} last={last_row_bottom} footer={footer_top}");
    // 滚动条区域右键不应弹根菜单。
    h.right_click_here(Pos2::new(panel.right() - 5.0, blank.y));
    assert!(h.app.sidebar.menu.is_none(), "滚动条轨道右键不弹根菜单");
    // 空白处右键 → 根菜单（无行 key）。
    h.right_click_here(blank);
    let m = h.app.sidebar.menu.clone().expect("空白处右键应弹根菜单");
    assert_eq!(m.key, ROOT_MENU_KEY);
    assert!(h.app.sidebar.row_hits.iter().all(|(_, r)| !r.contains(blank)));
    assert_eq!(m.items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::NewFile, MenuAction::NewFolder, MenuAction::Sort]);
    assert_eq!(MenuAction::NewFile.label(true), "新建文件");
    assert_eq!(MenuAction::NewFolder.label(false), "New folder");
    let mr = h.app.sidebar.menu_hits.expect("根菜单矩形");
    let row0 = Rect::from_min_size(Pos2::new(mr.left() + 4.0, mr.top() + 4.0), Vec2::new(actions::MENU_W - 8.0, actions::MENU_ROW_H));
    let _ = h.click_at(row0.center());
    let _ = h.settle(4);
    let new_file = dir.join("未命名.md");
    assert!(new_file.is_file(), "工程根空白→新建文件应建在工程根：{:?}", std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    assert_eq!(h.app.doc().path.as_deref(), Some(new_file.as_path()), "新文件应打开为活动文档");
    assert!(h.app.sidebar.rows.iter().any(|r| r.key == "未命名.md"), "侧栏应刷新出新文件行");
    // 再右键（重新计算：新建文件后行数增加）空白，选第二项新建文件夹。
    let last2 = h.app.sidebar.row_hits.iter().map(|(_, r)| r.bottom()).fold(0.0_f32, f32::max);
    let blank2 = Pos2::new(panel.left() + 70.0, ((last2 + 16.0).min(footer_top - 16.0)).max(panel.top() + 80.0));
    assert!(blank2.y > last2 && blank2.y < footer_top, "新行后仍有空白根区：{blank2:?} last={last2}");
    h.right_click_here(blank2);
    let mr = h.app.sidebar.menu_hits.expect("第二次根菜单矩形");
    let row1 = Rect::from_min_size(Pos2::new(mr.left() + 4.0, mr.top() + 4.0 + actions::MENU_ROW_H), Vec2::new(actions::MENU_W - 8.0, actions::MENU_ROW_H));
    let _ = h.click_at(row1.center());
    let _ = h.settle(4);
    assert!(dir.join("新建文件夹").is_dir(), "工程根空白→新建文件夹应建在工程根");
    assert!(h.app.sidebar.rows.iter().any(|r| r.key == "新建文件夹"), "侧栏刷新出新文件夹行");
    // 行右键仍走行菜单，不是根菜单。
    let rr = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "根.md").unwrap().1;
    h.right_click_here(rr.center());
    let m = h.app.sidebar.menu.clone().unwrap();
    assert_eq!(m.key, "根.md");
    assert!(!m.items.iter().any(|i| i.action == MenuAction::NewFile), "行菜单不串成根新建菜单");
    let _ = h.frame(vec![h.key_ev(Key::Escape, true, Modifiers::NONE)]);
    let _ = h.idle();

    // 文件模式：浏览根为空（rows_empty 早返回路径）也能空白右键新建文件/文件夹到该浏览根，不碰工程/不造 .orditex。
    let notes = base.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    let mut f = H::new_editing();
    f.app.project = None;
    f.app.sidebar_open = true;
    f.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    f.app.sidebar.browse = Some(notes.clone());
    f.app.sidebar.invalidate();
    let _ = f.settle(6);
    let fp = f.app.sidebar.panel_rect;
    let fblank = Pos2::new(fp.left() + 60.0, fp.bottom() - 90.0);
    f.right_click_here(fblank);
    let fm = f.app.sidebar.menu.clone().expect("文件模式空浏览根空白右键应弹根菜单");
    assert_eq!(fm.key, ROOT_MENU_KEY);
    assert_eq!(fm.items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::NewFile, MenuAction::NewFolder]);
    let fr = f.app.sidebar.menu_hits.expect("文件模式根菜单矩形");
    let frow0 = Rect::from_min_size(Pos2::new(fr.left() + 4.0, fr.top() + 4.0), Vec2::new(actions::MENU_W - 8.0, actions::MENU_ROW_H));
    let _ = f.click_at(frow0.center());
    let _ = f.settle(5);
    assert!(notes.join("未命名.md").is_file(), "文件模式根空白→新建文件落浏览根");
    assert_eq!(f.app.doc().path.as_deref(), Some(notes.join("未命名.md").as_path()), "新文件打开");
    assert!(!notes.join(".orditex/project.json").exists() && !notes.join(".orditex/archive").exists() && f.app.project.is_none(), "文件模式根新建不创建工程（打开文件自己的 locks 元数据不算工程）");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 3. 归档固定 Binder 最下方（即使旧 manifest 归档在中间）；归档内部展开仍随其后
#[test]
fn archive_folder_is_forced_to_bottom_of_binder_rows() {
    use orditex_gui::sidebar::RowKind;
    let dir = root("archive-bottom");
    std::fs::write(dir.join("甲.md"), "# 甲\n").unwrap();
    std::fs::write(dir.join("乙.md"), "# 乙\n").unwrap();
    let mut p = Project::create(&dir, "归档置底").unwrap();
    p.archive("乙.md").unwrap();
    // 人为把归档节点挪到 roots 最前，模拟旧 manifest 顺序；Binder 仍必须把它排最后。
    {
        let roots = &mut p.manifest_mut().roots;
        if let Some(pos) = roots.iter().position(|n| orditex_store::project::is_archive_path(&n.path)) {
            let node = roots.remove(pos);
            roots.insert(0, node);
        }
    }
    p.save().unwrap();
    let mut h = H::new_editing();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.expanded.insert(".orditex/archive".into());
    h.app.sidebar_open = true;
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    let rows = &h.app.sidebar.rows;
    let pos = rows.iter().position(|r| r.kind == RowKind::Archive && r.key == ".orditex/archive").expect("应有归档特殊箱");
    assert_eq!(rows[pos].depth, 0);
    assert!(rows[..pos].iter().all(|r| !r.archived && r.kind != RowKind::Archive), "归档箱前只能是普通文件夹/文档：{:?}", rows[..pos].iter().map(|r| (&r.key, r.kind)).collect::<Vec<_>>());
    assert!(rows[..pos].iter().any(|r| r.key == "甲.md"), "普通文档仍在归档前");
    assert!(rows[pos + 1..].iter().all(|r| r.archived), "归档箱后的展开行都是归档内部文档：{:?}", rows[pos+1..].iter().map(|r| (&r.key, r.archived)).collect::<Vec<_>>());
    assert!(rows[pos + 1..].iter().any(|r| r.key.ends_with("乙.md")), "旧归档文档仍可展开显示在归档箱下");
    assert_eq!(rows.last().map(|r| r.key.as_str()), Some(".orditex/archive/乙.md"));
    // 归档箱右键只有清空；没有重命名/删除；run DeleteArchive 仍 no-op 已在 ui51 覆盖。
    let am = orditex_gui::sidebar::actions::menu_for(&rows[pos], true);
    assert_eq!(am.iter().map(|i| i.action).collect::<Vec<_>>(), vec![orditex_gui::sidebar::actions::MenuAction::ClearArchive]);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. 标签活动指示间距 + 顶栏视图切换去圆点
#[test]
fn tab_dot_breathing_gap_and_view_switch_has_no_dots_but_other_capsules_still_do() {
    use orditex_gui::ui::tabs::{TAB_DOT_INSET, TAB_DOT_RADIUS, TAB_DOT_TEXT_GAP, TAB_TEXT_X};
    assert_eq!(TAB_DOT_INSET, 16.0);
    assert_eq!(TAB_DOT_RADIUS, 3.5);
    assert_eq!(TAB_TEXT_X, 30.0);
    assert!((TAB_DOT_TEXT_GAP - 10.5).abs() < 0.001, "圆点右缘到文字净距 10.5pt（原 8.5 太挤）");
    let mut h = H::new_editing();
    let out = h.idle();
    let band = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, theme::TITLE_BAR_H + theme::TAB_BAR_H));
    let dots = circles_in(&out, band);
    let texts = text_sizes(&out, "Draft.md");
    assert_eq!(texts.len(), 1, "应画出活动标签标题");
    let dot = dots.iter().find(|(c, r)| (*r - 3.5).abs() < 0.01 && (c.y - texts[0].center().y).abs() < 1.0).unwrap_or_else(|| panic!("找不到活动标签圆点：{dots:?}"));
    let gap = texts[0].left() - (dot.0.x + dot.1);
    assert!((gap - 10.5).abs() < 0.8, "真实绘制圆点右缘→文字净距应约10.5pt，实测 {gap}");
    // 顶栏「正文 | 卡片」：选中胶囊内不再画 accent 圆点；仍有 accent_sel 底色选中反馈。
    let dir = root("no-view-dots");
    let p = Project::create(&dir, "无点工程").unwrap();
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.invalidate();
    let out = h.settle(3);
    let hits = h.app.view_switch_hits;
    assert!(hits.tray.width() > 0.0 && hits.editor.width() > 0.0 && hits.cards.width() > 0.0, "工程模式应画视图切换：{hits:?}");
    assert!(circles_in(&out, hits.editor).is_empty(), "正文选项不应再有前置圆点：{:?}", circles_in(&out, hits.editor));
    assert!(circles_in(&out, hits.cards).is_empty(), "卡片选项不应再有前置圆点：{:?}", circles_in(&out, hits.cards));
    // 普通带点 capsule 不受影响：独立小画面中选中胶囊仍画 accent 圆点。
    let ctx = egui::Context::default();
    orditex_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut out = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(260.0, 100.0))), time: Some(0.0), predicted_dt: DT as f32, focused: true, ..Default::default() }, |ctx| {
        egui::Area::new(egui::Id::new("dot_probe")).fade_in(false).fixed_pos(Pos2::new(20.0, 20.0)).show(ctx, |ui| {
            let r = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(120.0, 24.0));
            let _ = orditex_gui::ui::kit::capsule(ui, r, egui::Id::new("dot_capsule"), "带点", true, theme::surface(), true, egui::accesskit::Role::RadioButton, "带点");
        });
    });
    out = ctx.run(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(260.0, 100.0))), time: Some(DT), predicted_dt: DT as f32, focused: true, ..Default::default() }, |ctx| {
        egui::Area::new(egui::Id::new("dot_probe")).fade_in(false).fixed_pos(Pos2::new(20.0, 20.0)).show(ctx, |ui| {
            let r = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(120.0, 24.0));
            let _ = orditex_gui::ui::kit::capsule(ui, r, egui::Id::new("dot_capsule"), "带点", true, theme::surface(), true, egui::accesskit::Role::RadioButton, "带点");
        });
    });
    let all_circles = circles_in(&out, Rect::from_min_max(Pos2::ZERO, Pos2::new(1000.0, 1000.0)));
    assert!(all_circles.iter().any(|(_, r)| (*r - orditex_gui::ui::kit::CAPSULE_DOT * 0.5).abs() < 0.01), "普通选中 capsule 仍保留 accent 圆点：{all_circles:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 5. 拖拽 ghost：Off 首帧即可见完整、1:1 跟手不平滑；松键提交并清 ghost；Esc 取消清 ghost 不移动
#[test]
fn drag_ghost_is_visible_off_follows_pointer_one_to_one_and_clears_on_drop_and_escape() {
    let dir = root("drag-ghost");
    std::fs::create_dir_all(dir.join("卷")).unwrap();
    std::fs::write(dir.join("甲.md"), "# 甲\n").unwrap();
    std::fs::write(dir.join("乙.md"), "# 乙\n").unwrap();
    let p = Project::create(&dir, "拖影工程").unwrap();
    let mut h = H::new_editing();
    h.app.sidebar_w = 360.0;
    h.app.project = Some(p);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar_open = true;
    h.app.sidebar.invalidate();
    let _ = h.settle(4);
    assert_eq!(h.app.motion_override, None, "new_for_test 默认 Off");
    let r0 = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").unwrap().1;
    let target = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "卷").unwrap().1.center();
    let start = r0.center();
    let _ = h.frame(vec![Event::PointerMoved(start)]);
    let _ = h.frame(vec![h.button(start, true)]);
    let _ = h.frame(vec![Event::PointerMoved(target)]);
    let out = h.idle(); // held at target: ghost fully visible under Off, no fade-in wait
    let g1 = h.app.sidebar.drag_ghost_rect.expect("Off 拖拽中 ghost 仍必须显示");
    assert!(g1.width() >= 96.0 && g1.height() > 30.0, "轻量纸片尺寸合理：{g1:?}");
    assert!(h.app.sidebar.drag.as_ref().map(|d| d.active).unwrap_or(false), "应已进入 active 拖拽");
    let copies = text_sizes(&out, "甲");
    assert!(copies.iter().any(|t| g1.contains(t.center()) || (t.left() >= g1.left() && t.left() <= g1.right())), "ghost 内应真的画出文件名副本：ghost={g1:?} texts={copies:?}");
    // 指针再移动任意增量：ghost 的位置同帧同量变化（1:1，无拖尾/延迟）。
    let step = Vec2::new(11.0, -7.0);
    let ptr2 = target + step;
    let out = h.frame(vec![Event::PointerMoved(ptr2)]);
    let g2 = h.app.sidebar.drag_ghost_rect.expect("移动中 ghost 仍在");
    assert!(((g2.min - g1.min) - step).length() < 0.01, "ghost 应 1:1 跟手：{}→{} 位移 {:?} 期望 {step:?}", g1.min, g2.min, g2.min - g1.min);
    let _ = out;
    // 松键：当帧不再画 ghost、状态清除，随后文件真正移入 卷/，ghost 不会残留遮挡。
    let rel = h.frame(vec![Event::PointerButton { pos: ptr2, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    assert_eq!(h.app.sidebar.drag_ghost_rect, None, "松开当帧清 ghost");
    let _ = h.settle(4);
    assert!(h.app.sidebar.drag.is_none() && h.app.sidebar.drag_ghost_rect.is_none());
    assert!(dir.join("卷/甲.md").is_file() && !dir.join("甲.md").exists(), "松键仍按落点提交移入文件夹：{:?}", h.app.sidebar.toast);
    let _ = rel;
    // Esc 取消：拖动中按 Esc 当帧清状态与 ghost，后续松开不移动。
    let e0 = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "乙.md").unwrap().1.center();
    let _ = h.frame(vec![Event::PointerMoved(e0)]);
    let _ = h.frame(vec![h.button(e0, true)]);
    let _ = h.frame(vec![Event::PointerMoved(target)]);
    let _ = h.idle();
    assert!(h.app.sidebar.drag_ghost_rect.is_some(), "乙拖拽中 ghost 可见");
    let out_esc = h.frame(vec![h.key_ev(Key::Escape, true, Modifiers::NONE)]);
    assert_eq!(h.app.sidebar.drag_ghost_rect, None, "Esc 当帧清 ghost");
    assert!(h.app.sidebar.drag.is_none(), "Esc 当帧清 drag 状态");
    let _ = out_esc;
    let _ = h.frame(vec![h.button(e0, false)]);
    let _ = h.settle(3);
    assert!(dir.join("乙.md").is_file() && !dir.join("卷/乙.md").exists(), "Esc 取消不得移动文件");
    assert!(h.app.sidebar.drag_ghost_rect.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 6. 全屏：恢复几何纯逻辑、拖动退出命令顺序/下一帧 StartDrag、图标与 a11y 区分、F11 保持
#[test]
fn fullscreen_restore_plan_drag_exit_commands_icon_and_f11() {
    use egui::ViewportCommand as Cmd;
    use orditex_gui::app::{fullscreen_drag_restore_plan, fullscreen_restore_from, FullscreenRestore};
    let inner = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(1200.0, 760.0));
    let outer = Rect::from_min_size(Pos2::new(80.0, 50.0), Vec2::new(1240.0, 820.0));
    let r = fullscreen_restore_from(Some(inner), Some(outer), false);
    assert_eq!(r.inner_size, Vec2::new(1200.0, 760.0));
    assert_eq!(r.outer_pos, Some(Pos2::new(80.0, 50.0)));
    let rm = fullscreen_restore_from(Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0))), Some(outer), true);
    assert_eq!(rm.inner_size, Vec2::new(1180.0, 760.0), "从最大化进全屏不用屏幕尺寸充当小窗，落合理默认");
    let rn = fullscreen_restore_from(None, None, false);
    assert_eq!(rn, FullscreenRestore { inner_size: Vec2::new(1180.0, 760.0), outer_pos: None });
    let plan = fullscreen_drag_restore_plan(Some(&r));
    assert!(matches!(plan.get(0), Some(Cmd::Fullscreen(false))));
    assert!(matches!(plan.get(1), Some(Cmd::Maximized(false))));
    assert!(matches!(plan.get(2), Some(Cmd::InnerSize(sz)) if *sz == Vec2::new(1200.0, 760.0)));
    assert!(matches!(plan.get(3), Some(Cmd::OuterPosition(p)) if *p == Pos2::new(80.0, 50.0)));
    assert_eq!(plan.len(), 4, "restore plan 不含 StartDrag；StartDrag 留到下一帧，避免窗口尚未退出全屏时卡死");
    let fallback_plan = fullscreen_drag_restore_plan(None);
    assert!(matches!(fallback_plan.get(2), Some(Cmd::InnerSize(sz)) if *sz == Vec2::new(1180.0, 760.0)));
    assert!(!fallback_plan.iter().any(|c| matches!(c, Cmd::OuterPosition(_))));

    // 全屏下单纯单击不退出全屏；移动超阈值才退出/还原/恢复尺寸位置，下一帧系统视口普通且仍按住→恰好一次 StartDrag。
    let mut hc = H::new_editing();
    hc.app.fullscreen = true;
    hc.app.fullscreen_restore = Some(r.clone());
    let pc = Pos2::new(700.0, 18.0);
    let _ = hc.frame(vec![Event::PointerMoved(pc)]);
    let press_c = hc.frame(vec![hc.button(pc, true)]);
    let click_c = hc.frame(vec![hc.button(pc, false)]);
    assert!(hc.app.fullscreen && !press_c.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::Fullscreen(false)))) && !click_c.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::Fullscreen(false)))), "全屏单击不退出全屏");

    let mut h = H::new_editing();
    h.app.fullscreen = true;
    h.app.fullscreen_restore = Some(r.clone());
    let p = Pos2::new(700.0, 18.0);
    let _ = h.frame(vec![Event::PointerMoved(p)]);
    let out = h.frame(vec![h.button(p, true)]);
    assert!(h.app.fullscreen && !h.app.suppress_drag_until_release && h.app.snap_drag.is_idle(), "全屏单纯按下不退出全屏、不进恢复等待");
    let out_drag = h.frame(vec![Event::PointerMoved(p + Vec2::new(30.0, 5.0))]);
    let cmds: Vec<Cmd> = out_drag.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Fullscreen(false))), "拖动超阈值后应先退出全屏：{cmds:?}");
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Maximized(false))), "应取消最大化：{cmds:?}");
    assert!(cmds.iter().any(|c| matches!(c, Cmd::InnerSize(sz) if *sz == Vec2::new(1200.0, 760.0))), "应恢复进入前 inner size：{cmds:?}");
    assert!(cmds.iter().any(|c| matches!(c, Cmd::OuterPosition(pos) if *pos == Pos2::new(80.0, 50.0))), "应恢复位置：{cmds:?}");
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::StartDrag)), "退出全屏当帧不发 StartDrag：{cmds:?}");
    assert!(!h.app.fullscreen && h.app.pending_drag_after_fullscreen && h.app.suppress_drag_until_release);
    let out2 = h.frame(Vec::new());
    let cmds2: Vec<Cmd> = out2.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert_eq!(cmds2.iter().filter(|c| matches!(c, Cmd::StartDrag)).count(), 1, "下一帧普通窗口且仍按住→恰好一次 StartDrag：{cmds2:?}");
    assert!(!h.app.pending_drag_after_fullscreen);
    let out3 = h.idle();
    assert!(!out3.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::StartDrag))), "StartDrag 不重试");
    let _ = h.frame(vec![h.button(p, false)]);
    let _ = h.settle(3);
    assert!(!h.app.suppress_drag_until_release && h.app.snap_drag.is_idle(), "松键清理全屏拖动状态");
    // 批 B 图标：灰墨矢量，普通单方框；全屏/最大化两错位重叠圆角方框 restore（无 ▢/❐ 字形、无 accent 大底）。
    use orditex_gui::ui::titlebar::window_max_glyph_rects;
    let max_button = Rect::from_min_size(Pos2::new(1280.0 - 46.0 * 2.0, 0.0), Vec2::new(46.0, theme::TITLE_BAR_H));
    let normal_shapes = window_max_glyph_rects(max_button, false, false);
    assert_eq!(normal_shapes.len(), 1, "正常窗口=单方框");
    assert!((normal_shapes[0].width() - 9.0).abs() < 0.01 && (normal_shapes[0].height() - 8.0).abs() < 0.01);
    let fs_shapes = window_max_glyph_rects(max_button, true, false);
    let mx_shapes = window_max_glyph_rects(max_button, false, true);
    assert_eq!(fs_shapes, mx_shapes, "F11 全屏与系统最大化同款 restore 图标");
    assert_eq!(fs_shapes.len(), 2, "restore=两个错位重叠圆角方框");
    for sq in &fs_shapes { assert!((sq.width() - 9.0).abs() < 0.01 && (sq.height() - 9.0).abs() < 0.01 && max_button.contains_rect(*sq)); }
    assert!(((fs_shapes[0].center() - fs_shapes[1].center()) - Vec2::new(3.0, -3.0)).length() < 0.01, "双框各错位 (3,-3) 可见重叠层级");
    let mut fs = H::new_editing();
    fs.app.fullscreen = true;
    let out = fs.settle(3);
    let top = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, theme::TITLE_BAR_H));
    let txt = texts_in(&out, top).join("|");
    assert!(!txt.contains("❐") && !txt.contains("▢"), "窗口控制键不再用 ❐/▢ 文字字形：{txt}");
    let nodes = a11y(&mut fs, 5);
    assert!(has_node(&nodes, "Button", "退出全屏"), "全屏时 a11y/tooltip 名字应为退出全屏：{nodes:?}");
    // 退出全屏 → 单方框 + 最大化名字。
    fs.app.fullscreen = false;
    let out = fs.settle(3);
    let txt = texts_in(&out, top).join("|");
    assert!(!txt.contains("▢") && !txt.contains("❐"), "退出后仍是矢量单方框而非旧字形：{txt}");
    let nodes = a11y(&mut fs, 5);
    assert!(has_node(&nodes, "Button", "最大化") && !has_node(&nodes, "Button", "退出全屏"));
    // 实际最大化（含 OS Snap 同步后的状态）→ restore 双方框 + 「还原」名字。
    fs.app.maximized = true;
    let _ = fs.settle(3);
    let nodes = a11y(&mut fs, 5);
    assert!(has_node(&nodes, "Button", "还原") && !has_node(&nodes, "Button", "最大化"), "最大化应显示 restore/还原：{nodes:?}");
    fs.app.maximized = false;
    // OS 真实最大化状态同步纯逻辑：宽限帧保护自绘按钮乐观值；之后接受系统真相（Snap/Win+Up）。
    let mut st = H::new_editing();
    st.app.maximized = false;
    st.app.maximize_cmd_grace = 2;
    for _ in 0..2 { st.app.apply_viewport_maximized(Some(true)); }
    assert!(!st.app.maximized, "命令宽限帧内不被旧视口 false 覆盖");
    st.app.apply_viewport_maximized(Some(true));
    assert!(st.app.maximized, "宽限后读到 OS 最大化=true → 同步 restore 图标状态");
    st.app.apply_viewport_maximized(Some(false));
    assert!(!st.app.maximized, "退出最大化同步回单框");
    // 最大化标题栏：按下沿不还原也不移动；拖动超阈值发一次 StartDrag（还原小窗跟随由 OS 原生 MoveSizeLoop 负责），松键清理。
    let mut m = H::new_editing();
    m.app.maximized = true;
    let mp = Pos2::new(700.0, 18.0);
    let _ = m.frame(vec![Event::PointerMoved(mp)]);
    let press = m.frame(vec![m.button(mp, true)]);
    let pc: Vec<Cmd> = press.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert!(!pc.iter().any(|c| matches!(c, Cmd::Maximized(false) | Cmd::StartDrag)), "最大化单纯按下不还原也不发 StartDrag：{pc:?}");
    let moved = m.frame(vec![Event::PointerMoved(mp + Vec2::new(24.0, 12.0))]);
    assert_eq!(moved.viewport_output.values().flat_map(|v| v.commands.clone()).filter(|c| matches!(c, Cmd::StartDrag)).count(), 1, "拖动超阈值发一次 StartDrag");
    assert!(!moved.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::Maximized(false)))));
    let idle_m = m.idle();
    assert!(!idle_m.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::StartDrag))));
    let _ = m.frame(vec![m.button(mp, false)]);
    let _ = m.settle(3);
    assert!(!m.app.pending_drag_after_fullscreen && !m.app.suppress_drag_until_release && m.app.titlebar_press_origin.is_none(), "松键清理状态");
    // 普通窗口单纯按下也不发 StartDrag。
    let mut n = H::new_editing();
    let _ = n.frame(vec![Event::PointerMoved(mp)]);
    let np = n.frame(vec![n.button(mp, true)]);
    assert!(!np.viewport_output.values().any(|v| v.commands.iter().any(|c| matches!(c, Cmd::StartDrag))), "普通窗口按下沿不发 StartDrag");
    let _ = n.frame(vec![n.button(mp, false)]); let _ = n.settle(3);
    // F11 仍切换全屏；退出清理 pending，不遗留拖动。
    let mut k = H::new_editing();
    let out = k.frame(vec![k.key_ev(Key::F11, true, Modifiers::NONE)]);
    let cmds: Vec<Cmd> = out.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert!(k.app.fullscreen && cmds.iter().any(|c| matches!(c, Cmd::Fullscreen(true))), "F11 进入全屏：{cmds:?}");
    assert!(k.app.fullscreen_restore.is_some(), "进入时记录恢复快照");
    let _ = k.frame(vec![k.key_ev(Key::F11, false, Modifiers::NONE)]);
    let out = k.frame(vec![k.key_ev(Key::F11, true, Modifiers::NONE)]);
    let cmds: Vec<Cmd> = out.viewport_output.values().flat_map(|v| v.commands.clone()).collect();
    assert!(!k.app.fullscreen && cmds.iter().any(|c| matches!(c, Cmd::Fullscreen(false))), "F11 再按退出：{cmds:?}");
    assert!(!k.app.pending_drag_after_fullscreen && !k.app.suppress_drag_until_release, "正常退出不遗留拖动状态");
}
