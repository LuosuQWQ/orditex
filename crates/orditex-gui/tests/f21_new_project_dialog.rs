//! 产品批 C 无头验收：原生选父目录+应用自动命名/同名确认、欢迎态隐藏视图切换、SnapDrag状态机、纸墨toast、矢量关闭×。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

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


// ============================================================ F-21 r2：名称规范 / 真实 Documents 默认 / 聚焦全选 / 内联预览与按钮状态

#[test]
fn r2_names_normalize_and_dialog_opens_with_real_documents_default_focused_selected() {
    use orditex_gui::ui::new_project::{self, known_folder_documents, name_input_id, normalize_project_name, NameError, DEFAULT_NAME, DEFAULT_NAME_EN};
    assert_eq!(normalize_project_name("  我的小说  ").unwrap().title, "我的小说");
    assert_eq!(normalize_project_name("  我的小说  ").unwrap().folder, "我的小说.orditex");
    assert_eq!(normalize_project_name("Already.ORDITEX").unwrap().folder, "Already.orditex", "后缀大小写不双写并规范小写");
    assert_eq!(normalize_project_name("a.b").unwrap().title, "a.b");
    assert_eq!(normalize_project_name("  .orditex "), Err(NameError::Empty));
    assert_eq!(normalize_project_name(""), Err(NameError::Empty));
    assert_eq!(normalize_project_name("   "), Err(NameError::Empty));
    assert!(matches!(normalize_project_name("a/b"), Err(NameError::IllegalChar('/'))));
    assert!(matches!(normalize_project_name("a:b"), Err(NameError::IllegalChar(':'))));
    assert_eq!(normalize_project_name("CON.orditex"), Err(NameError::Reserved));
    assert_eq!(DEFAULT_NAME, "未命名工程.orditex"); assert_eq!(DEFAULT_NAME_EN, "Untitled project.orditex");
    let docs = new_project::default_documents_dir();
    assert!(docs.is_dir(), "默认 Documents 必须真实存在：{docs:?}");
    if let Some(k) = known_folder_documents() { assert_eq!(docs, k, "KnownFolder 可用时默认必须取真实 Documents：{docs:?}"); }
    // 不写入真实 Documents：仅打开读默认，随后把字段指到临时父目录做交互断言。
    let mut h = H::new();
    h.app.config.last_new_project_parent = None;
    h.app.open_new_project_dialog();
    let opened_location = h.app.new_project_dlg.location.clone();
    assert_eq!(PathBuf::from(&opened_location), docs, "打开即默认真实 KnownFolder Documents");
    let expected_docs_name = new_project::first_available_project_name(&docs, true).unwrap();
    assert_eq!(h.app.new_project_dlg.name, expected_docs_name, "真实 Documents 若已有同名项，打开即预填首个可用编号（本机既有默认名时不再撞车）");
    let _ = h.settle(2);
    if expected_docs_name != DEFAULT_NAME { assert!(h.app.new_project_dlg.notice.is_some() && h.app.new_project_dlg.can_submit, "预填可用编号应有轻说明并可直接提交"); }
    // 不写入真实 Documents：改用空的临时父目录作为记住位置重新打开，验证默认名空闲时的标准路径/聚焦/全选。
    let temp = root("f21-focus");
    h.app.config.last_new_project_parent = Some(temp.to_string_lossy().into_owned());
    h.app.open_new_project_dialog();
    let _ = h.settle(4);
    let st = &h.app.new_project_dlg;
    assert!(st.open, "L4 打开");
    assert_eq!(st.name, "未命名工程.orditex"); assert_eq!(st.auto_suggested, None); assert!(st.notice.is_none());
    assert_eq!(st.preview, temp.join("未命名工程.orditex").display().to_string());
    assert!(st.can_submit && st.error.is_none());
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(name_input_id()), "进入时焦点在工程名输入框");
    let ts = egui::widgets::text_edit::TextEditState::load(&h.ctx, name_input_id()).expect("名称 TextEdit state");
    let sel = ts.cursor.char_range().expect("名称输入应已全选，直接键入可替换默认名");
    let (lo, hi) = (sel.primary.index.min(sel.secondary.index), sel.primary.index.max(sel.secondary.index));
    assert_eq!((lo, hi), (0, st.name.chars().count()), "进入时应全选默认工程名（方向不限）");
    let out = h.idle(); let txt = painted(&out);
    for want in ["新建 Orditex 工程", "工程名称", "保存位置", "选择其他位置…", "将创建", "新建工程", "取消"] { assert!(txt.contains(want), "中文对话框缺「{want}」：\n{txt}"); }
    let nodes = a11y(&mut h, 5);
    assert!(nodes.iter().any(|n| n.role == "Dialog" && n.name == "新建 Orditex 工程"), "Dialog a11y：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name == "新建工程"));
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name == "取消"));
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name == "关闭新建工程"));
    assert!(nodes.iter().any(|n| n.name == "工程名称"), "工程名输入框应有可读名字：{nodes:?}");
    assert!(nodes.iter().any(|n| n.name == "保存位置"), "保存位置输入框应有可读名字");
    // Esc 关闭同帧逻辑，零创建。
    h.tap(Key::Escape); assert!(!h.app.new_project_dlg.open && h.app.project.is_none());
    // 英文：完整英文标题/字段/按钮，不泄漏中文。
    let mut en = H::new(); en.app.lang = orditex_gui::i18n::Lang::En;
    let temp_en = root("f21-en"); en.app.open_new_project_dialog(); en.app.new_project_dlg.location = temp_en.to_string_lossy().into_owned();
    let out = en.settle(4); let txt = painted(&out);
    for want in ["New Orditex project", "Project name", "Save location", "Choose another location…", "Will create", "New project", "Cancel"] { assert!(txt.contains(want), "English dialog missing {want}:\n{txt}"); }
    for bad in ["新建 Orditex 工程", "工程名称", "保存位置", "选择其他位置…", "将创建", "新建工程", "取消"] { assert!(!txt.contains(bad), "English dialog leaked {bad}"); }
    assert_eq!(en.app.new_project_dlg.name, "Untitled project.orditex");
    let nodes = a11y(&mut en, 5);
    assert!(nodes.iter().any(|n| n.role == "Dialog" && n.name == "New Orditex project"));
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name == "New project"));
    assert!(nodes.iter().any(|n| n.role == "Button" && n.name == "Cancel"));
    assert!(nodes.iter().any(|n| n.name == "Project name") && nodes.iter().any(|n| n.name == "Save location"), "英文输入框 a11y 名字：{nodes:?}");
    let _ = std::fs::remove_dir_all(&temp); let _ = std::fs::remove_dir_all(&temp_en);
}

#[test]
fn r2_secondary_picker_only_changes_parent_and_cancel_keeps_location() {
    let a = root("f21-pick-a"); let b = root("f21-pick-b");
    let mut h = H::new(); h.app.open_new_project_dialog();
    h.app.new_project_dlg.location = a.to_string_lossy().into_owned();
    let _ = h.settle(3);
    let before_name = h.app.new_project_dlg.name.clone();
    // 点「选择其他位置…」，注入取消 None：不改变父目录/名称/预览，不建任何东西。
    h.app.new_project_dlg.pick_folder_override = Some(None);
    let hit = h.app.new_project_dlg.hits.pick_folder; assert!(hit.width() > 0.0);
    let _ = h.click_at(hit.center()); let _ = h.settle(3);
    assert_eq!(h.app.new_project_dlg.location, a.to_string_lossy(), "取消原生父目录选择不改当前位置");
    assert_eq!(h.app.new_project_dlg.name, before_name);
    assert!(h.app.new_project_dlg.pick_folder_override.is_none(), "注入已消费");
    assert!(!a.join("未命名工程.orditex").exists());
    // 再点并注入选中 b：仅回填父目录，预览立即更新；不自动创建。
    h.app.new_project_dlg.pick_folder_override = Some(Some(b.clone()));
    let hit = h.app.new_project_dlg.hits.pick_folder;
    let _ = h.click_at(hit.center()); let _ = h.settle(3);
    assert_eq!(h.app.new_project_dlg.location, b.to_string_lossy());
    assert_eq!(h.app.new_project_dlg.preview, b.join("未命名工程.orditex").display().to_string());
    assert!(h.app.new_project_dlg.can_submit);
    assert!(!b.join("未命名工程.orditex").exists(), "选父目录只更新位置，提交前不创建");
    let _ = std::fs::remove_dir_all(&a); let _ = std::fs::remove_dir_all(&b);
}