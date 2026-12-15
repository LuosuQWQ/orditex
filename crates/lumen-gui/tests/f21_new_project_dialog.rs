//! F-21 续：L4 自绘「新建工程」对话框无头验收：真实 Known Folder 默认位置、默认名/全选改名、名称规则、内联校验、
//! 父目录确认、冲突不覆盖/直接打开已有工程、失败不切工程、I1 键盘门控与 IME/Esc/Enter、中英与 a11y。

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, ImeEvent, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::{KeyOwner, LumenApp, ModalLayer};
use lumen_gui::i18n::Lang;
use lumen_gui::theme;
use lumen_gui::ui::new_project::{self, default_documents_dir, known_folder_documents, name_input_id, normalize_project_name, NameError, DEFAULT_NAME};
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }

fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f21-new-project-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn existing_project(tag: &str, title: &str) -> PathBuf {
    let dir = root(tag);
    std::fs::write(dir.join("旧稿.md"), "# 旧稿\n\n原有内容\n").unwrap();
    let _ = Project::create(&dir, title).unwrap();
    dir
}

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft.md".to_string();
        app.doc_mut().buffer = DocBuffer::from_text("# Draft\n\nbody\n".to_string());
        let mut s = Self { ctx, app, t: 0.0, size: Vec2::new(w, h), mods: Modifiers::NONE };
        s.idle();
        s.idle();
        s
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: self.mods,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n { out = self.idle(); }
        out
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![self.button(p, true)]);
        let out = self.frame(vec![self.button(p, false)]);
        self.settle(2);
        out
    }

    fn fresh_click_at(&mut self, p: Pos2) -> FullOutput {
        self.settle(20);
        self.click_at(p)
    }

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let _ = self.frame(vec![self.key_ev(key, true, Modifiers::NONE), self.key_ev(key, false, Modifiers::NONE)]);
        self.settle(2);
    }

    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let _ = self.frame(vec![self.key_ev(key, true, mods)]);
        let _ = self.frame(vec![self.key_ev(key, false, mods)]);
        self.mods = Modifiers::NONE;
        self.settle(2);
    }

    fn type_text(&mut self, s: &str) {
        let _ = self.frame(vec![Event::Text(s.to_string())]);
        self.settle(2);
    }

    fn open(&mut self) -> FullOutput {
        // 批 A：产品入口已改为原生文件夹选择器；这批自绘 L4 用例保留为退役组件的回归，直接调旧打开器。
        self.app.open_new_project_dialog();
        self.settle(3)
    }

    fn doc_text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) { buf.push(t.galley.text().to_string()); }
            }
            egui::Shape::Vec(v) => { for s in v { walk(s, area, buf); } }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut buf); }
    buf
}

fn painted_text(out: &FullOutput) -> String {
    texts_in(out, Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))).join("\n")
}

#[derive(Clone, Debug)]
struct A11yNode { role: String, name: String }

fn collect_a11y(h: &mut H, frames: usize) -> Vec<A11yNode> {
    h.ctx.enable_accesskit();
    let mut nodes: Vec<A11yNode> = Vec::new();
    for _ in 0..frames {
        let out = h.idle();
        if let Some(upd) = out.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let role = format!("{:?}", n.role());
                let name = n.name().unwrap_or_default().to_string();
                if !name.is_empty() {
                    let node = A11yNode { role, name };
                    if let Some(x) = nodes.iter_mut().find(|x| x.role == node.role && x.name == node.name) { *x = node; } else { nodes.push(node); }
                }
            }
        }
    }
    nodes
}

fn has_role(nodes: &[A11yNode], role: &str, name: &str) -> bool {
    nodes.iter().any(|n| n.role == role && n.name == name)
}

fn manifest_bytes(dir: &Path) -> Vec<u8> { std::fs::read(dir.join(".lumen").join("project.json")).unwrap() }
// ============================================================ 1. 名称规则与真实 Known Folder 默认位置

#[test]
fn names_normalize_suffix_and_default_location_is_the_real_documents_known_folder() {
    let p = normalize_project_name("我的小说").unwrap();
    assert_eq!((p.title.as_str(), p.folder.as_str()), ("我的小说", "我的小说.lumen"));
    let p = normalize_project_name("My Novel").unwrap();
    assert_eq!((p.title.as_str(), p.folder.as_str()), ("My Novel", "My Novel.lumen"));
    let p = normalize_project_name("My Novel.lumen").unwrap();
    assert_eq!((p.title.as_str(), p.folder.as_str()), ("My Novel", "My Novel.lumen"), "已有后缀不能补两遍");
    let p = normalize_project_name("  My.Novel.v2.LUMEN  ").unwrap();
    assert_eq!((p.title.as_str(), p.folder.as_str()), ("My.Novel.v2", "My.Novel.v2.lumen"), "大小写后缀统一成小写 .lumen，内部点号保留");
    let p = normalize_project_name("中文 英文 混合 123").unwrap();
    assert_eq!(p.folder, "中文 英文 混合 123.lumen");
    // 默认名本身合法，规范化后原样保留。
    let d = normalize_project_name(DEFAULT_NAME).unwrap();
    assert_eq!((d.title.as_str(), d.folder.as_str()), ("未命名工程", "未命名工程.lumen"));

    assert_eq!(normalize_project_name(""), Err(NameError::Empty));
    assert_eq!(normalize_project_name("   \t "), Err(NameError::Empty));
    assert_eq!(normalize_project_name(".lumen"), Err(NameError::Empty));
    assert_eq!(normalize_project_name("."), Err(NameError::DotOnly));
    assert_eq!(normalize_project_name("..."), Err(NameError::DotOnly));
    assert_eq!(normalize_project_name(".."), Err(NameError::DotOnly));
    for bad in ['<', '>', ':', '"', '/', '\\', '|', '?', '*'] {
        assert_eq!(normalize_project_name(&format!("坏{bad}名字")), Err(NameError::IllegalChar(bad)), "应拒绝 {bad:?}");
    }
    assert_eq!(normalize_project_name("换\n行"), Err(NameError::IllegalChar('\n')));
    for r in ["CON", "con", "PRN", "AUX", "NUL", "COM1", "com9", "LPT1", "lpt9", "CON.txt", " nul ", "CLOCK$"] {
        assert_eq!(normalize_project_name(r), Err(NameError::Reserved), "应拒绝 Windows 保留名 {r:?}");
    }
    for ok in ["CONSOLE", "COM10", "LPT0", "我的CON"] {
        assert!(normalize_project_name(ok).is_ok(), "{ok:?} 不是保留设备名，应允许");
    }
    let max = "a".repeat(249);
    let ok = normalize_project_name(&max).unwrap();
    assert_eq!(ok.folder.len(), 255);
    assert_eq!(normalize_project_name(&"a".repeat(250)), Err(NameError::TooLong), "加 .lumen 后 256 字符超限");
    // 错误信息中英且是人话。
    assert!(new_project::name_error_text(&NameError::Reserved, true).contains("保留"));
    assert!(new_project::name_error_text(&NameError::Reserved, false).contains("reserved"));
    assert!(new_project::name_error_text(&NameError::IllegalChar('?'), true).contains("Windows"));
    assert!(!new_project::name_error_text(&NameError::TooLong, true).contains("TooLong"));

    let docs = default_documents_dir();
    assert!(docs.is_dir(), "默认位置应指向真实存在的目录：{docs:?}");
    if cfg!(windows) {
        let known = known_folder_documents().expect("Windows 上 SHGetKnownFolderPath(FOLDERID_Documents) 应返回真实文档目录");
        assert!(known.is_dir(), "Known Folder 返回的文档目录应存在：{known:?}");
        assert_eq!(docs, known, "可写时默认位置必须是 Windows Known Folder Documents，不是猜出来的兄弟目录");
    }
    assert_ne!(docs, PathBuf::from(""));
}

// ============================================================ 2. 打开默认值 / 默认焦点全选 / 真键入改名 / 真编辑路径 / Enter 创建 / a11y

#[test]
fn dialog_opens_with_default_name_real_documents_focus_select_all_and_creates_renamed_project() {
    let base = root("happy");
    let loc = base.join("Docs Here");
    std::fs::create_dir_all(&loc).unwrap();
    let mut h = H::new(1280.0, 800.0);
    let doc_before = h.doc_text();
    let out = h.open();
    assert!(h.app.new_project_dlg.open);
    assert_eq!(h.app.new_project_dlg.name, "未命名工程.lumen", "默认文件夹名");
    assert_eq!(h.app.new_project_dlg.location, default_documents_dir().to_string_lossy(), "默认位置 = 真实文档 Known Folder");
    assert!(h.app.new_project_dlg.error.is_none() && h.app.new_project_dlg.existing_project.is_none() && h.app.new_project_dlg.pending_parent.is_none());
    let hits = h.app.new_project_dlg.hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hits.panel) && hits.panel.width() > 400.0 && hits.panel.height() > 220.0, "对话框应在窗内：{:?}", hits.panel);
    for (name, r) in [("name", hits.name), ("location", hits.location), ("create", hits.create), ("cancel", hits.cancel)] {
        assert!(r.width() > 20.0 && r.height() > 20.0 && hits.panel.contains_rect(r), "{name} 命中区应在面板内：{r:?} vs {:?}", hits.panel);
    }
    assert!(hits.name.top() < hits.location.top() && hits.location.bottom() < hits.create.top(), "名称、位置、操作区自上而下");
    // 默认焦点在名称，且整段默认名被全选。
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(name_input_id()), "打开后焦点应在名称输入框");
    let ts = egui::widgets::text_edit::TextEditState::load(&h.ctx, name_input_id()).expect("名称输入框应有编辑状态");
    let range = ts.cursor.char_range().expect("默认名应被全选");
    let len = DEFAULT_NAME.chars().count() as usize;
    assert_eq!((range.primary.index, range.secondary.index), (len, 0), "默认名应从头到尾全选：{range:?}");
    let txt = painted_text(&out);
    for want in ["新建工程", "工程名称", "保存位置", ".lumen", "未命名工程.lumen", "创建工程", "取消"] {
        assert!(txt.contains(want), "中文对话框缺「{want}」：\n{txt}");
    }
    let nodes = collect_a11y(&mut h, 6);
    assert!(has_role(&nodes, "Dialog", "新建工程"), "a11y 应有 Dialog 新建工程：{nodes:?}");
    assert!(has_role(&nodes, "Button", "创建工程") && has_role(&nodes, "Button", "取消"), "a11y 应有两个操作按钮：{nodes:?}");
    assert!(has_role(&nodes, "TextInput", "工程名称"), "名称输入框应有 a11y 名字：{nodes:?}");
    assert!(has_role(&nodes, "TextInput", "保存位置"), "位置输入框应有 a11y 名字：{nodes:?}");

    // 默认已全选：直接键入中文新名会整体替换默认名，而不是追加。
    h.type_text("我的小说");
    assert_eq!(h.app.new_project_dlg.name, "我的小说", "默认全选后键入应替换整段默认名");
    assert_eq!(h.doc_text(), doc_before, "在对话框里键入绝不能漏进背后正文");

    // 位置输入框可直接用鼠标聚焦 + Ctrl+A + 键入新路径（不走任何原生 picker）。
    let loc_rect = h.app.new_project_dlg.hits.location;
    let _ = h.click_at(loc_rect.center());
    h.chord(ctrl(), Key::A);
    h.type_text(&loc.to_string_lossy());
    assert_eq!(h.app.new_project_dlg.location, loc.to_string_lossy(), "位置文本应可真实编辑");
    assert_eq!(h.doc_text(), doc_before, "编辑路径也不漏进正文");
    assert!(h.app.project.is_none(), "确认前还没有工程");

    h.tap(Key::Enter);
    let _ = h.settle(4);
    let target = loc.join("我的小说.lumen");
    assert!(!h.app.new_project_dlg.open, "Enter 创建成功后对话框关闭");
    assert!(h.app.last_error.is_none(), "创建不应报错：{:?}", h.app.last_error);
    assert!(h.app.pending_dialog.is_none(), "全程没有原生对话框排队");
    let p = h.app.project.as_ref().expect("创建成功后应有工程");
    assert_eq!(p.root(), target.as_path(), "应在 <位置>/<改名>.lumen 自动建目录");
    assert_eq!(p.manifest().title, "我的小说", "Project::create(title) 用去掉 .lumen 的显示名");
    assert!(target.is_dir() && target.join(".lumen").join("project.json").is_file() && target.join(".gitignore").is_file(), "工程目录、manifest、.gitignore 应真实落盘");
    assert!(!loc.join("我的小说").exists(), "不该另建一个没有后缀的目录");
    let reopened = Project::open(&target).expect("Project::open 应能重新打开");
    assert_eq!(reopened.manifest().title, "我的小说");
    assert_eq!(h.app.sidebar.mode(), lumen_gui::sidebar::Mode::Binder, "成功后切到工程 Binder");
    // 批一 C：建工程成功后 active 立即是未命名空白可编辑稿（非欢迎页），原欢迎草稿仍留在后台标签不被改写。
    {
        let d = h.app.doc();
        assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()).to_string(), "", "新工程后 active 应是空白未命名稿");
        let draft = d.path.as_ref().expect("工程里的未命名稿应直接落盘");
        assert!(draft.starts_with(&target) && draft.is_file(), "active 稿应在工程根内真实存在：{draft:?}");
        assert_eq!(std::fs::read_to_string(draft).unwrap(), "", "落盘的未命名稿为空");
        assert!(!d.show_welcome, "active 非欢迎页");
        assert!(!d.readonly && !d.locked);
        assert_eq!(h.app.docs.len(), 2, "原欢迎草稿保留在后台标签，新开了活动空白稿");
        assert_eq!(h.app.docs[0].buffer.slice(0..h.app.docs[0].buffer.len_bytes()).to_string(), doc_before, "原草稿内容不改");
    }
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "对话框关闭后键盘归还编辑器");
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "关闭后不应残留对话框输入焦点");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 3. 取消 / 空名 / 非法字符 / 保留名 / 非空非工程 / 同名文件 / 已有工程不受影响；空目录允许

#[test]
fn cancel_and_invalid_names_or_unsafe_targets_show_inline_errors_and_never_touch_existing_project() {
    let base = root("validation");
    let loc = base.join("location");
    std::fs::create_dir_all(&loc).unwrap();
    let a = existing_project("existing-a", "原工程");
    let a_manifest = manifest_bytes(&a);
    let mut h = H::new(1280.0, 800.0);
    h.app.project = Some(Project::open(&a).unwrap());
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    let _ = h.settle(2);
    let assert_old_intact = |h: &H, when: &str| {
        assert_eq!(h.app.project.as_ref().unwrap().root(), a.as_path(), "{when}：不该切走原工程");
        assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "原工程", "{when}：原标题不变");
        assert_eq!(manifest_bytes(&a), a_manifest, "{when}：原工程 manifest 一字节都不能动");
        assert!(h.app.last_error.is_none(), "{when}：内联错误不该写全局 last_error：{:?}", h.app.last_error);
    };

    // 取消：Esc 不创建任何目录、不换工程。
    let _ = h.open();
    h.app.new_project_dlg.name = "将被取消".into();
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.tap(Key::Escape);
    assert!(!h.app.new_project_dlg.open, "Esc 应取消对话框");
    assert!(!loc.join("将被取消.lumen").exists());
    assert_old_intact(&h, "Esc 取消后");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "取消后键盘归还");

    // 取消按钮同样。
    let _ = h.open();
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    let cancel = h.app.new_project_dlg.hits.cancel.center();
    let _ = h.fresh_click_at(cancel);
    assert!(!h.app.new_project_dlg.open, "点取消应关闭");
    assert!(!loc.join("未命名工程.lumen").exists());
    assert_old_intact(&h, "点取消后");

    let _ = h.open();
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    // 空名 / 纯空白。
    for blank in ["", "   "] {
        h.app.new_project_dlg.name = blank.into();
        h.tap(Key::Enter);
        assert!(h.app.new_project_dlg.open, "空名应按 Enter 后留在原地说明");
        let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
        assert!(err.contains("不能为空"), "空名应给内联人话：{err}");
        assert_old_intact(&h, "空名被拒后");
    }
    let out = h.idle();
    assert!(painted_text(&out).contains("不能为空"), "错误应画在对话框里：\n{}", painted_text(&out));
    // 非法字符。
    h.app.new_project_dlg.name = "bad/name".into();
    h.tap(Key::Enter);
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("Windows") && err.contains('/'), "非法字符应就地解释：{err}");
    assert!(h.app.new_project_dlg.open && !loc.join("bad").exists());
    // 保留设备名。
    for reserved in ["CON", "nul", "COM1"] {
        h.app.new_project_dlg.name = reserved.into();
        h.tap(Key::Enter);
        let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
        assert!(err.contains("保留"), "{reserved} 应被拒为保留设备名：{err}");
        assert!(!loc.join(format!("{reserved}.lumen")).exists());
        assert_old_intact(&h, "保留设备名被拒后");
    }
    // 非空、非工程的同名文件夹：拒绝覆盖，里面文件原封不动。
    let occupied = loc.join("占用.lumen");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("keep.txt"), "do not touch").unwrap();
    h.app.new_project_dlg.name = "占用.lumen".into();
    h.tap(Key::Enter);
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("不是空文件夹") && err.contains("不覆盖"), "非空非工程应解释拒绝原因：{err}");
    assert!(h.app.new_project_dlg.open && h.app.new_project_dlg.existing_project.is_none());
    assert_eq!(std::fs::read_to_string(occupied.join("keep.txt")).unwrap(), "do not touch");
    assert!(!occupied.join(".lumen").exists(), "拒绝后不得往里面写 manifest/半截工程");
    assert_old_intact(&h, "非空目录冲突后");
    // 同名文件。
    std::fs::write(loc.join("foo.lumen"), "i am a file").unwrap();
    h.app.new_project_dlg.name = "foo".into();
    h.tap(Key::Enter);
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("同名位置已经有一个文件"), "同名文件应被拒：{err}");
    assert_eq!(std::fs::read_to_string(loc.join("foo.lumen")).unwrap(), "i am a file");
    assert_old_intact(&h, "同名文件冲突后");
    // 位置本身是文件。
    let loc_file = base.join("plain-file");
    std::fs::write(&loc_file, "file not folder").unwrap();
    h.app.new_project_dlg.location = loc_file.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "书".into();
    h.tap(Key::Enter);
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("是一个文件"), "位置是文件应被拒：{err}");
    assert_old_intact(&h, "位置为文件被拒后");

    // 英文界面内联错误也是英文。
    h.app.lang = Lang::En;
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "   ".into();
    h.tap(Key::Enter);
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("cannot be empty"), "英文空名提示：{err}");
    h.app.lang = Lang::Zh;

    // 已存在的空目录允许直接用：Project::create 在空目录里落 manifest，标题仍是显示名；原工程文件不被碰。
    let empty_dir = loc.join("空目录.lumen");
    std::fs::create_dir_all(&empty_dir).unwrap();
    h.app.new_project_dlg.name = "空目录".into();
    h.tap(Key::Enter);
    let _ = h.settle(4);
    assert!(!h.app.new_project_dlg.open, "空目录应可作为新工程目录并成功");
    assert!(h.app.last_error.is_none(), "{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().unwrap().root(), empty_dir.as_path());
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "空目录");
    assert!(empty_dir.join(".lumen").join("project.json").is_file());
    assert_eq!(manifest_bytes(&a), a_manifest, "换到新工程也不动旧工程 manifest");
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&a);
}

// ============================================================ 4. 默认名冲突策略：保留默认名 + 内联提示（不自动改名）；可改名另建，旧工程原样保留

#[test]
fn default_name_collision_keeps_default_with_inline_hint_and_rename_creates_next_to_it_without_overwrite() {
    let base = root("default-conflict");
    let loc = base.join("docs");
    std::fs::create_dir_all(&loc).unwrap();
    let old = loc.join("未命名工程.lumen");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("旧稿.md"), "# 旧默认工程\n\n不可覆盖\n").unwrap();
    let _ = Project::create(&old, "旧默认工程").unwrap();
    let old_manifest = manifest_bytes(&old);
    let mut h = H::new(1280.0, 800.0);
    let _ = h.open();
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    assert_eq!(h.app.new_project_dlg.name, "未命名工程.lumen");
    h.tap(Key::Enter);
    let _ = h.settle(2);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "默认名重名时留在对话框，不自动建/不自动开");
    assert_eq!(h.app.new_project_dlg.name, "未命名工程.lumen", "明确策略：保留默认名，让用户决定改名或打开，不偷偷递增");
    assert_eq!(h.app.new_project_dlg.existing_project.as_deref(), Some(old.as_path()));
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("已经有一个工程") && err.contains("未命名工程.lumen"), "应内联说明同名已有工程：{err}");
    assert!(h.app.new_project_dlg.hits.open_existing.width() > 0.0, "应提供直接打开已有工程按钮");
    assert_eq!(manifest_bytes(&old), old_manifest, "冲突时旧 manifest 原样");
    // 改名：真实全选+键入；输入变化即清掉冲突提示，再 Enter 建新名字、旧工程仍在。
    let name_rect = h.app.new_project_dlg.hits.name;
    let _ = h.click_at(name_rect.center());
    h.chord(ctrl(), Key::A);
    h.type_text("新名字");
    assert_eq!(h.app.new_project_dlg.name, "新名字");
    assert!(h.app.new_project_dlg.error.is_none() && h.app.new_project_dlg.existing_project.is_none(), "改名后旧冲突提示应清掉");
    h.tap(Key::Enter);
    let _ = h.settle(4);
    let new_dir = loc.join("新名字.lumen");
    assert!(!h.app.new_project_dlg.open && h.app.last_error.is_none());
    assert_eq!(h.app.project.as_ref().unwrap().root(), new_dir.as_path());
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "新名字");
    assert!(new_dir.join(".lumen").join("project.json").is_file());
    assert_eq!(manifest_bytes(&old), old_manifest, "改名另建后旧默认工程 manifest 完全未变");
    assert_eq!(std::fs::read_to_string(old.join("旧稿.md")).unwrap(), "# 旧默认工程\n\n不可覆盖\n");
    assert_eq!(Project::open(&old).unwrap().manifest().title, "旧默认工程");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 5. 父目录缺失：第一次 Enter 只给确认提示；再次确认才创建父目录并建工程；失败不切工程

#[test]
fn missing_parent_needs_confirm_then_creates_and_uncreatable_location_leaves_no_half_project() {
    let base = root("parents");
    let loc = base.join("missing").join("nested");
    assert!(!base.join("missing").exists());
    let a = existing_project("parent-existing", "原工程");
    let a_manifest = manifest_bytes(&a);
    let mut h = H::new(1280.0, 800.0);
    h.app.project = Some(Project::open(&a).unwrap());
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    let _ = h.settle(2);
    let _ = h.open();
    h.type_text("新书");
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.tap(Key::Enter);
    let _ = h.settle(2);
    assert!(h.app.new_project_dlg.open, "父目录缺失第一次不创建，只提示确认");
    assert!(!base.join("missing").exists(), "确认前绝不能在磁盘上创建父目录");
    assert_eq!(h.app.new_project_dlg.pending_parent.as_deref(), Some(loc.as_path()));
    let err = h.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("还不存在") && err.contains("确认后才会创建"), "应说明需确认才创建父目录：{err}");
    assert_eq!(h.app.project.as_ref().unwrap().root(), a.as_path());
    let create_label = if h.app.lang == Lang::Zh { "创建文件夹并继续" } else { "Create folders & continue" };
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains(create_label), "确认阶段主按钮文案应变为「{create_label}」：\n{txt}");
    h.tap(Key::Enter);
    let _ = h.settle(4);
    let target = loc.join("新书.lumen");
    assert!(!h.app.new_project_dlg.open, "第二次确认后应创建成功");
    assert!(h.app.last_error.is_none(), "{:?}", h.app.last_error);
    assert!(loc.is_dir() && target.is_dir() && target.join(".lumen").join("project.json").is_file() && target.join(".gitignore").is_file());
    assert_eq!(h.app.project.as_ref().unwrap().root(), target.as_path());
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "新书");
    assert_eq!(h.app.sidebar.mode(), lumen_gui::sidebar::Mode::Binder);
    assert_eq!(manifest_bytes(&a), a_manifest, "原工程未受影响");

    // 父路径无法创建（Windows 非法路径字符）：确认后失败也只给内联错误，不切工程、留不下半个新工程。
    let h_other = existing_project("parent-failure", "失败时仍在的工程");
    let other_manifest = manifest_bytes(&h_other);
    let mut hf = H::new(1280.0, 800.0);
    hf.app.project = Some(Project::open(&h_other).unwrap());
    hf.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    let _ = hf.settle(2);
    let _ = hf.open();
    hf.app.new_project_dlg.name = "坏路径工程".into();
    let bad_loc = base.join("cannot:create");
    hf.app.new_project_dlg.location = bad_loc.to_string_lossy().into_owned();
    hf.tap(Key::Enter);
    assert!(hf.app.new_project_dlg.open && hf.app.new_project_dlg.pending_parent.is_some(), "第一次只提示");
    hf.tap(Key::Enter);
    let _ = hf.settle(3);
    assert!(hf.app.new_project_dlg.open, "创建父目录失败后留在对话框给错误");
    let err = hf.app.new_project_dlg.error.clone().unwrap_or_default();
    assert!(err.contains("没法创建保存位置") && err.contains("当前工程没有改动"), "失败应人话说明且不切工程：{err}");
    assert!(hf.app.project.as_ref().map(|p| p.root() == h_other.as_path()).unwrap_or(false));
    assert_eq!(manifest_bytes(&h_other), other_manifest);
    assert!(!bad_loc.join("坏路径工程.lumen").exists() || bad_loc.join("坏路径工程.lumen").read_dir().map(|mut i| i.next().is_none()).unwrap_or(true), "失败后不能留下半截工程内容");
    assert!(hf.app.last_error.is_none(), "内联错误不写全局 last_error");
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&h_other);
}

// ============================================================ 6. I1 键盘门控 + IME 组合期 Esc/Enter 不误触；提交帧回车守卫；关闭还焦点

#[test]
fn ime_composition_blocks_esc_and_enter_typing_never_leaks_and_commit_frame_enter_is_guarded() {
    let mut h = H::new(1280.0, 800.0);
    let doc_before = h.doc_text();
    let _ = h.open();
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::NewProject), "新模态层应是键盘主人");
    assert!(h.app.modal_stack().contains(&ModalLayer::NewProject));
    // 组合中：Esc 不关对话框、Enter 不提交。
    let _ = h.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("ming".into()))]);
    let _ = h.settle(2);
    assert_eq!(h.app.ime_preedit_egui, "ming", "夹具：egui 收到预编辑串");
    h.tap(Key::Escape);
    assert!(h.app.new_project_dlg.open, "IME 组合期间 Esc 只取消候选/组合，不得关对话框");
    h.tap(Key::Enter);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "IME 组合期间 Enter 不得提交创建");
    assert_eq!(h.doc_text(), doc_before, "对话框激活时组合键/Backspace 等编辑输入不得漏进正文");
    h.tap(Key::Backspace);
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), doc_before, "Backspace / Ctrl+Z 也不能碰到背后正文或撤销栈");
    // 组合期间 egui TextEdit 把预编辑串显示在名称框里（不是漏进正文）；结束组合后 Esc 才取消。
    assert_eq!(h.doc_text(), doc_before, "预编辑串不能漏进正文");
    let _ = h.frame(vec![Event::Ime(ImeEvent::Disabled)]);
    let _ = h.settle(2);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none());
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.new_project_dlg.open, "组合结束后 Esc 才取消对话框");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    assert_eq!(h.doc_text(), doc_before);

    // 提交帧同一次物理回车不得既上屏又提交创建：Commit + Enter 同帧 → 对话框留着；超过守卫窗口后再 Enter 才创建。
    let base = root("ime-guard");
    let loc = base.join("docs");
    std::fs::create_dir_all(&loc).unwrap();
    let mut g = H::new(1280.0, 800.0);
    let g_doc = g.doc_text();
    let _ = g.open();
    g.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    let _ = g.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("pinyin".into()))]);
    let _ = g.settle(1);
    let enter_down = g.key_ev(Key::Enter, true, Modifiers::NONE);
    let enter_up = g.key_ev(Key::Enter, false, Modifiers::NONE);
    let _ = g.frame(vec![Event::Ime(ImeEvent::Preedit(String::new())), Event::Ime(ImeEvent::Commit("书名".into())), enter_down, enter_up]);
    let _ = g.settle(1);
    assert!(g.app.new_project_dlg.open && g.app.project.is_none(), "IME 提交帧的 Enter 应被守卫吞掉，不能当第二次提交");
    assert!(g.app.new_project_dlg.name.contains("书名"), "候选字应已进名称框：{:?}", g.app.new_project_dlg.name);
    assert_eq!(g.doc_text(), g_doc, "提交字不进正文");
    g.settle(8);
    g.tap(Key::Enter);
    let _ = g.settle(4);
    assert!(!g.app.new_project_dlg.open, "守卫过期后单独 Enter 应能创建");
    assert!(g.app.last_error.is_none(), "{:?}", g.app.last_error);
    let root = g.app.project.as_ref().expect("应创建成功").root().to_path_buf();
    assert_eq!(root.parent(), Some(loc.as_path()));
    assert!(root.file_name().unwrap().to_string_lossy().ends_with(".lumen"));
    // 批一 C：建完 active 是空白未命名稿（非欢迎），原来那张草稿仍在后台标签、内容原样。
    assert_eq!(g.doc_text(), "", "新工程后 active 是空白可写稿");
    let gdraft = g.app.doc().path.clone().expect("工程里的未命名稿应直接落盘");
    assert!(gdraft.starts_with(&root) && gdraft.is_file());
    assert_eq!(std::fs::read_to_string(&gdraft).unwrap(), "");
    assert!(!g.app.doc().show_welcome && !g.app.doc().readonly && !g.app.doc().locked);
    assert_eq!(g.app.docs[0].buffer.slice(0..g.app.docs[0].buffer.len_bytes()).to_string(), g_doc, "原草稿内容不改");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 7. 英文界面与 a11y（Dialog / 输入名 / 操作按钮 / 错误文字）

#[test]
fn english_dialog_is_fully_translated_and_exposes_dialog_inputs_buttons_to_a11y() {
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    let out = h.open();
    let txt = painted_text(&out);
    for want in ["New project", "Project name", "Location", ".lumen", "Create project", "Cancel", "Documents"] {
        assert!(txt.contains(want), "English dialog missing {want}: \n{txt}");
    }
    for cjk in ["新建工程", "工程名称", "保存位置", "创建工程", "取消"] {
        assert!(!txt.contains(cjk), "English dialog leaked Chinese {cjk}: \n{txt}");
    }
    let nodes = collect_a11y(&mut h, 6);
    assert!(has_role(&nodes, "Dialog", "New project"), "English a11y Dialog: {nodes:?}");
    assert!(has_role(&nodes, "Button", "Create project") && has_role(&nodes, "Button", "Cancel"), "English a11y buttons: {nodes:?}");
    assert!(has_role(&nodes, "TextInput", "Project name"), "English name input a11y: {nodes:?}");
    assert!(has_role(&nodes, "TextInput", "Location"), "English location input a11y: {nodes:?}");
    assert!(nodes.iter().all(|n| n.role != "Dialog" || !n.name.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))));
    // 英文错误也画在对话框内并暴露成可读文本/节点。
    h.app.new_project_dlg.name = "   ".into();
    h.tap(Key::Enter);
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("cannot be empty"), "English inline error should be painted: \n{txt}");
    let nodes = collect_a11y(&mut h, 4);
    assert!(nodes.iter().any(|n| n.role == "Label" && n.name.contains("cannot be empty")), "error text should be an accessible Label: {nodes:?}");
    h.tap(Key::Escape);
    assert!(!h.app.new_project_dlg.open);
    // 模态顺序：NewProject 在 Palette 之上、确认框之下；Esc 可退；阻编辑器键入。
    let order = ModalLayer::ORDER;
    let pos = |l: ModalLayer| order.iter().position(|x| *x == l).unwrap();
    assert!(pos(ModalLayer::Palette) < pos(ModalLayer::NewProject) && pos(ModalLayer::NewProject) < pos(ModalLayer::ConflictConfirm));
    assert_eq!(order.len(), 21, "ORDER 含 L4 NewProject（批三撤 Mentions 后 21 层）且与枚举一致");
    assert!(ModalLayer::NewProject.blocks_editor() && ModalLayer::NewProject.dismissible_on_esc());
}
