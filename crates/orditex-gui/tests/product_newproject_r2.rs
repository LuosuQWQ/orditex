//! 新建工程自绘回归 r2：单层 L4、Documents/上次父目录、自动编号建议、实时内联验证、主按钮唯一路径、取消零副作用、Enter/Esc/X/a11y。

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
    fn right_click_at(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
    }
}


// ============================================================ r2-1. 打开即真实 Documents/未命名工程.orditex；已占用即预填首个可用编号+轻说明；记住成功父目录并失效回退

#[test]
fn dialog_opens_default_documents_or_remembers_valid_parent_and_autosuggests_available_name() {
    use orditex_gui::ui::new_project::{default_documents_dir, default_project_basename, first_available_project_name, known_folder_documents};
    let docs = default_documents_dir();
    assert!(docs.is_dir());
    if let Some(k) = known_folder_documents() { assert_eq!(docs, k, "KnownFolder 可用时必须是真实 Documents（不猜 USERPROFILE）"); }
    // 默认 Documents：只读打开，不改真实 Documents。若其中已有同名项（本机既有），必须打开即预填首个可用编号并显示轻说明，而不是默名撞车。
    let mut d = H::new(); d.app.config.last_new_project_parent = None; d.app.new_project(&d.ctx); let out = d.settle(4);
    let st = &d.app.new_project_dlg;
    assert!(st.open && d.app.project.is_none() && d.app.native_dialog_test.is_none());
    assert_eq!(PathBuf::from(&st.location), docs, "默认位置=真实 Documents KnownFolder");
    let expect = first_available_project_name(&docs, true).expect("可用名称");
    assert_eq!(st.name, expect, "打开即预填该父目录首个可用名");
    if std::fs::symlink_metadata(docs.join(default_project_basename(true))).is_ok() {
        assert_ne!(st.name, default_project_basename(true));
        assert!(st.name.starts_with("未命名工程（") && st.name.ends_with("）.orditex"), "全角中文编号：{}", st.name);
        assert_eq!(st.auto_suggested.as_deref(), Some(st.name.as_str()));
        let notice = st.notice.clone().unwrap_or_default();
        let default_valid = docs.join(default_project_basename(true)).join(".orditex").join("project.json").is_file();
        if default_valid {
            assert_eq!(notice, "已存在同名工程，已自动改用新名称。", "已有合法工程时文案极简");
            assert_eq!(st.existing_project.as_deref(), Some(docs.join(default_project_basename(true)).as_path()), "检测到可直接打开的已有工程");
            let txt = painted(&out);
            assert!(txt.contains("打开已有工程") && txt.contains("新建工程"), "应提供打开已有工程/新建为编号两选项：\n{txt}");
        } else { assert!(notice.contains("已有同名工程或文件，已自动改用新名称") && notice.contains(&st.name), "轻说明：{notice}"); }
        assert!(st.can_submit && st.error.is_none(), "预填可用名主按钮直接可用，无需再点确认");
        assert!(painted(&out).contains(&st.name), "预填名/路径应真实画出");
    } else { assert_eq!(st.name, "未命名工程.orditex"); assert!(st.auto_suggested.is_none() && st.notice.is_none()); }
    d.tap(Key::Escape); assert!(!d.app.new_project_dlg.open && d.app.project.is_none(), "仅打开后取消不改真实 Documents");

    // 临时空父目录（模拟空 Documents）：上次成功父目录优先，默认名空闲直接「未命名工程.orditex」，无提示无需编号。
    let base = root("r2-open"); let empty = base.join("empty-docs"); std::fs::create_dir_all(&empty).unwrap();
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(empty.to_string_lossy().into_owned());
    h.app.new_project(&h.ctx); let out = h.settle(4);
    let st = &h.app.new_project_dlg;
    assert_eq!(PathBuf::from(&st.location), empty, "上次成功父目录优先于 Documents");
    assert_eq!(st.name, "未命名工程.orditex"); assert!(st.auto_suggested.is_none() && st.notice.is_none() && st.error.is_none());
    assert_eq!(st.preview, empty.join("未命名工程.orditex").display().to_string());
    assert!(st.can_submit);
    let txt = painted(&out);
    for want in ["新建 Orditex 工程", "工程名称", "保存位置", "选择其他位置…", "将创建", st.preview.as_str(), "新建工程", "取消"] { assert!(txt.contains(want), "对话框缺「{want}」"); }
    // 上次父目录失效（不存在）/被改成文件/进入工程内部：回退 Documents。
    let gone = base.join("deleted-parent");
    for bad in [gone.to_string_lossy().into_owned(), {
        let file = base.join("plain-file"); std::fs::write(&file, "x").unwrap(); file.to_string_lossy().into_owned()
    }] {
        let mut f = H::new(); f.app.config.last_new_project_parent = Some(bad); f.app.new_project(&f.ctx); let _ = f.settle(3);
        assert_eq!(PathBuf::from(&f.app.new_project_dlg.location), docs, "失效记住位置必须回退 Documents");
        assert_eq!(f.app.new_project_dlg.name, first_available_project_name(&docs, true).unwrap());
        f.tap(Key::Escape);
    }
    let outer = base.join("Outer.orditex"); std::fs::create_dir_all(&outer).unwrap(); let _ = Project::create(&outer, "Outer").unwrap();
    let mut g = H::new(); g.app.config.last_new_project_parent = Some(outer.to_string_lossy().into_owned()); g.app.new_project(&g.ctx); let _ = g.settle(3);
    assert_eq!(PathBuf::from(&g.app.new_project_dlg.location), docs, "记住位置已在工程内→回退 Documents");
    g.tap(Key::Escape);
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ r2-2. 默认名已存在目录/普通文件：打开即建议（1）/（2），旧项字节+mtime不动；Enter/主按钮直接建唯一真实稿

#[test]
fn existing_default_directory_or_regular_file_autosuggests_number_and_enter_creates_only_unique_real_doc() {
    let base = root("r2-auto-number");
    // 已有默认目录：含文件，mtime/字节必须原样；下一次建议（1）。
    let p1 = base.join("default-dir"); std::fs::create_dir_all(p1.join("未命名工程.orditex")).unwrap();
    let old = p1.join("未命名工程.orditex"); let keep = old.join("旧稿.md"); std::fs::write(&keep, "# 旧稿\n原有内容\n").unwrap();
    let dm = std::fs::metadata(&old).unwrap().modified().unwrap(); let fm = std::fs::metadata(&keep).unwrap().modified().unwrap();
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(p1.to_string_lossy().into_owned());
    h.app.new_project(&h.ctx); let out = h.settle(4);
    let st = h.app.new_project_dlg.clone();
    assert_eq!(st.location, p1.to_string_lossy()); assert_eq!(st.name, "未命名工程（1）.orditex");
    assert_eq!(st.auto_suggested.as_deref(), Some("未命名工程（1）.orditex")); assert_eq!(st.notice.as_deref().map(|n| n.contains("已有同名工程或文件，已自动改用新名称") && n.contains("（1）")), Some(true)); assert!(st.existing_project.is_none() && st.hits.open_existing == Rect::NOTHING, "普通非工程目录不提供打开项目");
    assert!(st.can_submit && st.error.is_none()); assert_eq!(st.target, Some(p1.join("未命名工程（1）.orditex")));
    assert!(!p1.join("未命名工程（1）.orditex").exists(), "打开/预填阶段绝不预先创建候选");
    let txt = painted(&out);
    assert!(txt.contains("未命名工程（1）.orditex") && txt.contains("已有同名工程或文件，已自动改用新名称") && txt.contains("新建工程"), "轻说明/候选/动态主按钮需可见"); assert!(!txt.contains("打开已有工程"), "普通非工程目录没有打开项目选项");
    assert_eq!(String::from_utf8(std::fs::read(&keep).unwrap()).unwrap(), "# 旧稿\n原有内容\n"); assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), dm); assert_eq!(std::fs::metadata(&keep).unwrap().modified().unwrap(), fm);
    // 正常路径零额外点击：预填可用名，直接 Enter 即创建真实（1），恰好一个真实空白稿无 ghost。
    h.tap(Key::Enter); let _ = h.settle(5);
    let made = p1.join("未命名工程（1）.orditex");
    assert!(!h.app.new_project_dlg.open && h.app.project.as_ref().map(|p| p.root() == made.as_path()).unwrap_or(false), "Enter 应直接创建预填唯一路径：{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "未命名工程（1）");
    assert_eq!(h.app.docs.len(), 1); let d = h.app.doc();
    assert!(!d.show_welcome && d.buffer.len_bytes() == 0 && !d.dirty && h.app.active == 0 && d.path.as_ref().map(|p| p.starts_with(&made) && p.is_file()).unwrap_or(false));
    assert!(!h.app.docs.iter().any(|d| d.path.is_none()), "不得残留欢迎占位 ghost");
    assert_eq!(String::from_utf8(std::fs::read(&keep).unwrap()).unwrap(), "# 旧稿\n原有内容\n"); assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), dm, "旧目录 mtime 不变"); assert_eq!(std::fs::metadata(&keep).unwrap().modified().unwrap(), fm, "旧稿 mtime 不变");
    assert!(!old.join(".orditex").exists(), "不把旧目录转成工程");
    assert_eq!(h.app.config.last_new_project_parent.as_deref(), Some(p1.to_string_lossy().as_ref()), "成功记住父目录（内存；new_for_test 不落盘）");

    // 默认与（1）都已有目录 → 打开即建议（2）。
    let p2 = base.join("two-taken"); std::fs::create_dir_all(p2.join("未命名工程.orditex")).unwrap(); std::fs::create_dir_all(p2.join("未命名工程（1）.orditex")).unwrap();
    let mut n = H::new(); n.app.config.last_new_project_parent = Some(p2.to_string_lossy().into_owned());
    n.app.new_project(&n.ctx); let _ = n.settle(4);
    assert_eq!(n.app.new_project_dlg.name, "未命名工程（2）.orditex");
    assert!(n.app.new_project_dlg.can_submit && n.app.new_project_dlg.notice.as_deref().unwrap_or("").contains("（2）"));
    assert!(!p2.join("未命名工程（2）.orditex").exists());
    n.tap(Key::Escape); assert!(n.app.project.is_none() && !p2.join("未命名工程（2）.orditex").exists(), "取消零创建");

    // 同名普通【文件】也算占用：文件字节/mtime不变，建议（1），Enter 成功建目录式工程（1）。
    let p3 = base.join("regular-file"); std::fs::create_dir_all(&p3).unwrap(); let blocker = p3.join("未命名工程.orditex"); std::fs::write(&blocker, "ordinary file bytes").unwrap();
    let bm = std::fs::metadata(&blocker).unwrap().modified().unwrap();
    let mut f = H::new(); f.app.config.last_new_project_parent = Some(p3.to_string_lossy().into_owned());
    f.app.new_project(&f.ctx); let _ = f.settle(4);
    assert_eq!(f.app.new_project_dlg.name, "未命名工程（1）.orditex"); assert!(f.app.new_project_dlg.notice.is_some() && f.app.new_project_dlg.can_submit);
    f.tap(Key::Enter); let _ = f.settle(5);
    assert_eq!(f.app.project.as_ref().map(|q| q.root().to_path_buf()), Some(p3.join("未命名工程（1）.orditex")), "{:?}", f.app.last_error);
    assert!(blocker.is_file() && std::fs::read_to_string(&blocker).unwrap() == "ordinary file bytes"); assert_eq!(std::fs::metadata(&blocker).unwrap().modified().unwrap(), bm, "占用普通文件 mtime 不变");
    assert_eq!(f.app.project.as_ref().unwrap().manifest().title, "未命名工程（1）");
    // 英文：同名目录占用 → 打开即建议半角编号 Untitled project (1).orditex，轻说明英文。
    let p4 = base.join("english-taken"); std::fs::create_dir_all(p4.join("Untitled project.orditex")).unwrap();
    let mut e = H::new(); e.app.lang = orditex_gui::i18n::Lang::En; e.app.config.last_new_project_parent = Some(p4.to_string_lossy().into_owned());
    e.app.new_project(&e.ctx); let out_en = e.settle(4);
    assert_eq!(e.app.new_project_dlg.name, "Untitled project (1).orditex");
    let notice_en = e.app.new_project_dlg.notice.clone().unwrap_or_default(); assert!(notice_en.contains("name is taken") && notice_en.contains("a new name is filled in") && notice_en.contains("(1)"), "{notice_en}");
    assert!(e.app.new_project_dlg.can_submit);
    let etxt = painted(&out_en); for bad in ["未命名工程", "已有同名工程", "（"] { assert!(!etxt.contains(bad), "英文对话框泄漏中文/全角 {bad}"); }
    e.tap(Key::Enter); let _ = e.settle(5);
    assert_eq!(e.app.project.as_ref().map(|q| q.manifest().title.clone()), Some("Untitled project (1)".into()));
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ r2-3. 手动输入：自动补后缀/不双写/英文；空名非法字符保留名禁用；手动重名内联错误+建议按钮采用后唯一创建

#[test]
fn manual_input_validates_inline_offers_suggestion_button_and_never_overwrites_occupied_target() {
    let base = root("r2-manual"); let parent = base.join("parent"); std::fs::create_dir_all(&parent).unwrap();
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned()); h.app.new_project(&h.ctx); let _ = h.settle(4);
    assert_eq!(h.app.new_project_dlg.name, "未命名工程.orditex");
    let set_name = |h: &mut H, name: &str| { h.app.new_project_dlg.name = name.to_string(); h.app.new_project_dlg.auto_suggested = None; h.app.new_project_dlg.notice = None; h.settle(2) };
    // 自动补后缀/不双写/标题去后缀：最终预览与 target 同步。
    let _ = set_name(&mut h, "我的小说");
    let st = &h.app.new_project_dlg;
    assert_eq!(st.preview, parent.join("我的小说.orditex").display().to_string()); assert_eq!(st.target, Some(parent.join("我的小说.orditex"))); assert!(st.can_submit);
    let _ = set_name(&mut h, "Already.ORDITEX");
    assert_eq!(h.app.new_project_dlg.preview, parent.join("Already.orditex").display().to_string(), "大小写后缀不双写且规范小写"); assert!(h.app.new_project_dlg.can_submit);
    assert!(!parent.join("我的小说.orditex").exists() && !parent.join("Already.orditex").exists(), "仅输入/预览绝不创建");
    // 非法：空/纯空白/仅后缀/非法字符/保留设备名 → 实时内联错误、主按钮禁用、目标 None；点击主按钮/Enter 都零创建。
    for (bad, needle) in [("", "不能为空"), ("   ", "不能为空"), (".orditex", "不能为空"), ("a/b", "不能包含"), ("a:b", "不能包含"), ("bad?name", "不能包含"), ("CON", "保留名称")] {
        let out = set_name(&mut h, bad);
        let st = &h.app.new_project_dlg;
        assert!(!st.can_submit && st.target.is_none() && st.suggestion.is_none(), "非法名必须禁用主按钮：{bad:?}");
        let err = st.error.clone().unwrap_or_default(); assert!(err.contains(needle), "非法名 {bad:?} 内联错误应含 {needle}：{err}");
        assert!(painted(&out).contains(needle), "内联错误应真实绘制：{bad:?}");
    }
    let create = h.app.new_project_dlg.hits.create; let _ = h.click_at(create.center()); let _ = h.settle(3);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none() && std::fs::read_dir(&parent).unwrap().next().is_none(), "非法态点禁用主按钮零创建");
    h.tap(Key::Enter); assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "非法态 Enter 零创建");
    // 手动改成已占用自定义名：内联错误含建议，主按钮禁用；点「使用建议名」→ 填入建议且可提交；Enter 只创建唯一建议路径，旧目录零改动。
    let occupied = parent.join("我的小说.orditex"); std::fs::create_dir_all(&occupied).unwrap(); let keep = occupied.join("keep.txt"); std::fs::write(&keep, "existing novel bytes").unwrap();
    let om = std::fs::metadata(&occupied).unwrap().modified().unwrap(); let km = std::fs::metadata(&keep).unwrap().modified().unwrap();
    let out = set_name(&mut h, "我的小说");
    let st = &h.app.new_project_dlg;
    assert_eq!(st.suggestion.as_deref(), Some("我的小说（1）.orditex"), "手动重名建议沿用键入 stem 编号");
    let err = st.error.clone().unwrap_or_default(); assert!(err.contains("已存在同名工程或文件") && err.contains("我的小说（1）.orditex"), "{err}");
    assert!(!st.can_submit && st.hits.suggestion.width() > 0.0);
    let txt = painted(&out); assert!(txt.contains("使用建议名") && txt.contains("已存在同名工程或文件") && txt.contains("我的小说（1）.orditex"), "内联错误/建议按钮可见：{txt}");
    let _ = h.click_at(st.hits.create.center()); let _ = h.settle(3);
    assert!(h.app.project.is_none() && h.app.new_project_dlg.open && !parent.join("我的小说（1）.orditex").exists(), "冲突态点禁用主按钮不创建、不自动采用、不额外跳一次错误");
    let sug_hit = h.app.new_project_dlg.hits.suggestion; let _ = h.click_at(sug_hit.center()); let _ = h.settle(3);
    assert_eq!(h.app.new_project_dlg.name, "我的小说（1）.orditex"); assert!(h.app.new_project_dlg.error.is_none() && h.app.new_project_dlg.suggestion.is_none() && h.app.new_project_dlg.can_submit);
    h.tap(Key::Enter); let _ = h.settle(5);
    let made = parent.join("我的小说（1）.orditex");
    assert!(!h.app.new_project_dlg.open && h.app.project.as_ref().map(|q| q.root() == made.as_path()).unwrap_or(false), "{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "我的小说（1）");
    assert_eq!(h.app.docs.len(), 1); assert!(h.app.doc().path.as_ref().map(|p| p.starts_with(&made) && p.is_file()).unwrap_or(false));
    assert_eq!(std::fs::read_to_string(&keep).unwrap(), "existing novel bytes"); assert_eq!(std::fs::metadata(&occupied).unwrap().modified().unwrap(), om); assert_eq!(std::fs::metadata(&keep).unwrap().modified().unwrap(), km, "旧目录/旧稿 mtime 不变");
    assert!(!occupied.join(".orditex").exists());
    // 英文手动重名：英文内联错误+半角建议+英文按钮，采用后标题/路径正确。
    let en = root("r2-manual-en"); let olden = en.join("My Book.orditex"); std::fs::create_dir_all(&olden).unwrap(); std::fs::write(olden.join("old.md"), "old").unwrap();
    let mut eh = H::new(); eh.app.lang = orditex_gui::i18n::Lang::En; eh.app.config.last_new_project_parent = Some(en.to_string_lossy().into_owned()); eh.app.new_project(&eh.ctx); let _ = eh.settle(4);
    eh.app.new_project_dlg.name = "My Book".into(); let out = eh.settle(3);
    let st = &eh.app.new_project_dlg; assert_eq!(st.suggestion.as_deref(), Some("My Book (1).orditex"));
    let er = st.error.clone().unwrap_or_default(); assert!(er.contains("already exists") && er.contains("My Book (1).orditex"), "{er}");
    assert!(!st.can_submit && painted(&out).contains("Use suggested name"));
    let hit = eh.app.new_project_dlg.hits.suggestion; let _ = eh.click_at(hit.center()); let _ = eh.settle(3);
    assert_eq!(eh.app.new_project_dlg.name, "My Book (1).orditex"); assert!(eh.app.new_project_dlg.can_submit);
    eh.tap(Key::Enter); let _ = eh.settle(5);
    assert_eq!(eh.app.project.as_ref().map(|q| q.manifest().title.clone()), Some("My Book (1)".into()), "{:?}", eh.app.last_error);
    assert_eq!(std::fs::read_to_string(olden.join("old.md")).unwrap(), "old");
    let _ = std::fs::remove_dir_all(&base); let _ = std::fs::remove_dir_all(&en);
}
// ============================================================ r2-4. 父目录非法（不存在/文件/工程根/工程子目录/.orditex元数据）→ 内联禁用主按钮，Enter/点击零副作用

#[test]
fn invalid_parent_disables_primary_inline_and_zero_side_effects() {
    let base = root("r2-invalid-parent");
    let outer = base.join("Outer.orditex"); std::fs::create_dir_all(&outer).unwrap(); let _ = Project::create(&outer, "Outer").unwrap();
    let sub = outer.join("sub"); std::fs::create_dir_all(&sub).unwrap(); let meta = outer.join(".orditex"); let locks = meta.join("locks"); std::fs::create_dir_all(&locks).unwrap();
    let file_as_parent = base.join("notdir.txt"); std::fs::write(&file_as_parent, "x").unwrap();
    let missing = base.join("missing-parent");
    let outer_before: Vec<_> = std::fs::read_dir(&outer).unwrap().flatten().map(|e| e.file_name()).collect();
    let meta_before: Vec<_> = std::fs::read_dir(&meta).unwrap().flatten().map(|e| e.file_name()).collect();
    for (loc, needle) in [("", "保存位置不能为空"), (missing.to_string_lossy().as_ref(), "保存位置不存在或不是文件夹"), (file_as_parent.to_string_lossy().as_ref(), "保存位置不存在或不是文件夹"), (outer.to_string_lossy().as_ref(), "位于工程"), (sub.to_string_lossy().as_ref(), "位于工程"), (meta.to_string_lossy().as_ref(), ".orditex 元数据目录"), (locks.to_string_lossy().as_ref(), ".orditex 元数据目录")] {
        let mut h = H::new(); h.app.config.last_new_project_parent = Some(base.to_string_lossy().into_owned()); h.app.new_project(&h.ctx); let _ = h.settle(3);
        h.app.new_project_dlg.location = loc.to_string(); let out = h.settle(3);
        let st = &h.app.new_project_dlg;
        assert!(st.open && !st.can_submit && st.target.is_none(), "非法父目录必须禁用主按钮：{loc:?}");
        let err = st.error.clone().unwrap_or_default(); assert!(err.contains(needle), "父目录 {loc:?} 错误应含 {needle}：{err}");
        assert!(painted(&out).contains(needle), "内联父目录错误应实际可见：{loc:?}");
        let create = st.hits.create; let _ = h.click_at(create.center()); let _ = h.settle(3);
        h.tap(Key::Enter); let _ = h.settle(3);
        assert!(h.app.new_project_dlg.open && h.app.project.is_none() && h.app.last_error.is_none(), "禁用态点击/Enter 均零创建：{loc:?}");
    }
    assert!(missing.symlink_metadata().is_err(), "缺失父目录不会被偷偷 create_dir_all");
    let outer_after: Vec<_> = std::fs::read_dir(&outer).unwrap().flatten().map(|e| e.file_name()).collect();
    let meta_after: Vec<_> = std::fs::read_dir(&meta).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(outer_before, outer_after, "工程根零新增"); assert_eq!(meta_before, meta_after, "元数据目录零新增");
    assert_eq!(std::fs::read_to_string(&file_as_parent).unwrap(), "x");
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ r2-5. Esc/取消/右上矢量 X 零创建零改配置；次级选择器取消不改位置，选中仅回填，提交前不建

#[test]
fn cancel_escape_x_zero_side_effects_and_secondary_picker_cancel_or_select_only_updates_parent() {
    let base = root("r2-cancel-pick"); let a = base.join("parent-a"); let b = base.join("parent-b"); std::fs::create_dir_all(&a).unwrap(); std::fs::create_dir_all(&b).unwrap();
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(a.to_string_lossy().into_owned()); h.app.new_project(&h.ctx); let _ = h.settle(4);
    assert_eq!(h.app.new_project_dlg.location, a.to_string_lossy());
    // 右上角矢量 X：关闭逻辑，零创建、不改配置记住位置。
    let x = h.app.new_project_dlg.hits.close_x; assert_eq!(x.size(), Vec2::new(24.0, 24.0), "24×24 矢量关闭命中");
    let _ = h.click_at(x.center()); let out = h.settle(3);
    assert!(!h.app.new_project_dlg.open && h.app.project.is_none() && h.app.config.last_new_project_parent.as_deref() == Some(a.to_string_lossy().as_ref()), "X 取消零创建零改配置");
    assert!(std::fs::read_dir(&a).unwrap().next().is_none()); assert!(!painted(&out).contains("新建 Orditex 工程"));
    // Esc 零创建。
    h.app.new_project(&h.ctx); let _ = h.settle(3); h.tap(Key::Escape);
    assert!(!h.app.new_project_dlg.open && h.app.project.is_none() && std::fs::read_dir(&a).unwrap().next().is_none());
    assert_eq!(h.app.config.last_new_project_parent.as_deref(), Some(a.to_string_lossy().as_ref()));
    // 点「取消」次级按钮零创建。
    h.app.new_project(&h.ctx); let _ = h.settle(3); let cancel = h.app.new_project_dlg.hits.cancel; let _ = h.click_at(cancel.center()); let _ = h.settle(3);
    assert!(!h.app.new_project_dlg.open && h.app.project.is_none() && std::fs::read_dir(&a).unwrap().next().is_none());
    // 次级「选择其他位置…」注入取消 None：位置/名称/预览不变。
    h.app.new_project(&h.ctx); let _ = h.settle(3); let before = h.app.new_project_dlg.clone(); let pick = before.hits.pick_folder; assert!(pick.width() > 0.0);
    h.app.new_project_dlg.pick_folder_override = Some(None); let _ = h.click_at(pick.center()); let _ = h.settle(3);
    let st = &h.app.new_project_dlg; assert_eq!(st.location, before.location); assert_eq!(st.name, before.name); assert_eq!(st.preview, before.preview); assert!(st.pick_folder_override.is_none()); assert!(st.can_submit);
    assert!(std::fs::read_dir(&a).unwrap().next().is_none());
    // 注入选中 b：仅回填父目录/名称按新父目录预填/预览即时更新；尚未创建。
    h.app.new_project_dlg.pick_folder_override = Some(Some(b.clone())); let pick2 = h.app.new_project_dlg.hits.pick_folder; let _ = h.click_at(pick2.center()); let _ = h.settle(3);
    let st = &h.app.new_project_dlg;
    assert_eq!(PathBuf::from(&st.location), b); assert_eq!(st.name, "未命名工程.orditex"); assert_eq!(st.preview, b.join("未命名工程.orditex").display().to_string()); assert!(st.can_submit && st.pick_folder_override.is_none());
    assert!(!b.join("未命名工程.orditex").exists(), "只选父目录不自动创建");
    assert_eq!(h.app.config.last_new_project_parent.as_deref(), Some(a.to_string_lossy().as_ref()), "成功前不改记住位置");
    h.tap(Key::Escape);
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ r2-6. 实际提交瞬间竞态：验证通过后候选被抢 → new_project_at 不覆盖，清 toast 改内联重算建议；采用后唯一创建

#[test]
fn submit_race_reports_inline_resuggestion_and_next_confirmation_creates_only_unique_path() {
    let base = root("r2-submit-race"); let parent = base.join("parent"); std::fs::create_dir_all(&parent).unwrap();
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned()); h.app.new_project(&h.ctx); let _ = h.settle(4);
    let target = parent.join("未命名工程.orditex");
    assert_eq!(h.app.new_project_dlg.target, Some(target.clone())); assert!(h.app.new_project_dlg.can_submit);
    // 注入：提交函数已通过实时验证，在调用 new_project_at 前一刻别的进程占用了候选（真实 create_dir，含文件）。
    h.app.new_project_dlg.race_inject_occupy = Some(target.clone());
    h.tap(Key::Enter); let _ = h.settle(4);
    assert!(h.app.new_project_dlg.open, "竞态被占应保持对话框提示，不关闭不创建错误路径");
    assert!(h.app.project.is_none(), "不得覆盖/进入被抢目录，也不得创建其它未确认路径");
    assert_eq!(std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name()).count(), 0, "注入的占用目录保持原样");
    std::fs::write(target.join("winner.txt"), "occupied by someone else").unwrap();
    let st = h.app.new_project_dlg.clone();
    assert_eq!(st.name, "未命名工程.orditex", "不静默改名/提交；保留用户输入等确认");
    assert_eq!(st.suggestion.as_deref(), Some("未命名工程（1）.orditex"), "重新建议下一个可用编号");
    let err = st.error.clone().unwrap_or_default(); assert!(err.contains("已存在同名工程或文件") && err.contains("未命名工程（1）.orditex"), "内联提示应重算建议：{err}");
    assert!(!st.can_submit && st.target == Some(target.clone()) && st.hits.suggestion.width() > 0.0);
    assert!(h.app.last_error.is_none(), "竞态走内联提示，不叠砖红 toast/不重复弹窗");
    assert!(!parent.join("未命名工程（1）.orditex").exists(), "未确认前不偷偷创建（1）");
    let txt = painted(&h.idle()); assert!(txt.contains("已存在同名工程或文件") && txt.contains("使用建议名") && txt.contains("未命名工程（1）.orditex"));
    // 点「使用建议名」→ 可提交；Enter 才创建（1），被抢目录零改动。
    let sug = h.app.new_project_dlg.hits.suggestion; let _ = h.click_at(sug.center()); let _ = h.settle(3);
    assert_eq!(h.app.new_project_dlg.name, "未命名工程（1）.orditex"); assert!(h.app.new_project_dlg.can_submit && h.app.new_project_dlg.error.is_none());
    h.tap(Key::Enter); let _ = h.settle(5);
    let made = parent.join("未命名工程（1）.orditex");
    assert!(!h.app.new_project_dlg.open && h.app.project.as_ref().map(|q| q.root() == made.as_path()).unwrap_or(false), "{:?}", h.app.last_error);
    assert_eq!(h.app.project.as_ref().unwrap().manifest().title, "未命名工程（1）");
    assert_eq!(std::fs::read_to_string(target.join("winner.txt")).unwrap(), "occupied by someone else", "被抢旧目录零改动");
    assert_eq!(h.app.docs.len(), 1); assert!(h.app.doc().path.as_ref().map(|p| p.starts_with(&made) && p.is_file()).unwrap_or(false));
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ r2-7. 欢迎占位 Enter 成功：唯一真实空白稿、无 ghost；成功记住父目录使下次打开预填（1）；session 只写真实路径
#[test]
fn enter_success_from_welcome_opens_one_real_blank_doc_remembers_parent_and_next_open_suggests_increment() {
    let base = root("r2-success"); let parent = base.join("My Projects （测试） 很长的父目录名"); std::fs::create_dir_all(&parent).unwrap();
    let mut h = H::new(); assert!(h.app.doc().show_welcome && h.app.doc().path.is_none() && h.app.docs.len() == 1);
    h.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned());
    h.app.new_project(&h.ctx); let _ = h.settle(4);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none()); assert_eq!(h.app.new_project_dlg.name, "未命名工程.orditex");
    h.tap(Key::Enter); let _ = h.settle(5);
    let made = parent.join("未命名工程.orditex");
    assert!(!h.app.new_project_dlg.open && h.app.new_project_dlg.hits.panel == Rect::NOTHING, "成功后面板命中清空");
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(made.clone()), "{:?}", h.app.last_error);
    assert!(h.app.project.as_ref().unwrap().manifest().title == "未命名工程");
    assert_eq!(h.app.docs.len(), 1, "欢迎占位清理后只应一个真实工程标签，不是 ghost 双标签"); assert_eq!(h.app.active, 0);
    let d = h.app.doc(); assert!(!d.show_welcome && d.buffer.len_bytes() == 0 && !d.dirty && !d.readonly && d.path.as_ref().map(|p| p.starts_with(&made) && p.is_file()).unwrap_or(false));
    assert!(!h.app.docs.iter().any(|d| d.path.is_none()));
    assert_eq!(h.app.config.last_new_project_parent.as_deref(), Some(parent.to_string_lossy().as_ref()), "成功记住父目录");
    let real_path = d.path.clone().unwrap(); h.app.hot_exit = true; h.app.save_session();
    let sess = orditex_gui::session::load(&made, std::process::id()).expect("真实工程会话"); assert_eq!(sess.tabs.len(), 1); assert_eq!(sess.tabs[0].path, real_path.to_string_lossy()); assert!(sess.tabs.iter().all(|t| !t.path.is_empty()));
    // 再次打开：记住的父目录优先，默认名已被自己占用 → 打开即建议（1）并说明；Esc 不改刚建好的工程和父目录。
    h.app.new_project(&h.ctx); let out = h.settle(4);
    let st = h.app.new_project_dlg.clone(); assert_eq!(PathBuf::from(&st.location), parent); assert_eq!(st.name, "未命名工程（1）.orditex"); assert_eq!(st.notice.as_deref(), Some("已存在同名工程，已自动改用新名称。")); assert_eq!(st.existing_project.as_deref(), Some(made.as_path())); assert!(st.can_submit);
    let txt = painted(&out); assert!(txt.contains("未命名工程（1）.orditex") && txt.contains("打开已有工程") && txt.contains("新建工程"));
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(made.clone()), "再次打开对话框不改当前工程");
    h.tap(Key::Escape);
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(made.clone())); assert!(!parent.join("未命名工程（1）.orditex").exists());
    let _ = std::fs::remove_dir_all(&base);
}
// ============================================================ r2-8. I1 模态键盘层：IME 组合中 Esc/Enter 不关/不提交；提交字不上屏到正文且提交帧 Enter 守卫；结束后 Enter 正常创建
#[test]
fn ime_composition_and_commit_frame_enter_are_guarded_for_self_drawn_new_project() {
    use egui::ImeEvent;
    let base = root("r2-ime"); let loc = base.join("docs"); std::fs::create_dir_all(&loc).unwrap();
    let mut h = H::new_editing(); let doc_before = h.doc_text();
    h.app.new_project(&h.ctx); let _ = h.settle(4);
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "未命名工程.orditex".into(); h.app.new_project_dlg.auto_suggested = None; h.app.new_project_dlg.notice = None;
    let _ = h.settle(3);
    assert_eq!(h.app.key_owner(), orditex_gui::app::KeyOwner::Layer(orditex_gui::app::ModalLayer::NewProject), "新工程 L4 应是键盘主人");
    assert!(h.app.modal_stack().contains(&orditex_gui::app::ModalLayer::NewProject));
    let _ = h.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("ming".into()))]); let _ = h.settle(2);
    assert_eq!(h.app.ime_preedit_egui, "ming");
    h.tap(Key::Escape); assert!(h.app.new_project_dlg.open, "IME 组合期间 Esc 不得关闭 L4");
    h.tap(Key::Enter); assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "IME 组合期间 Enter 不得提交");
    h.tap(Key::Backspace); h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), doc_before, "对话框激活时输入/Backspace/Ctrl+Z 不得漏进背后正文或撤销栈");
    let _ = h.frame(vec![Event::Ime(ImeEvent::Disabled)]); let _ = h.settle(2);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none());
    h.tap(Key::Escape); let _ = h.settle(2);
    assert!(!h.app.new_project_dlg.open && h.app.key_owner() == orditex_gui::app::KeyOwner::Editor, "组合结束后 Esc 才取消并归还键盘");
    assert_eq!(h.doc_text(), doc_before); assert!(std::fs::read_dir(&loc).unwrap().next().is_none(), "IME 取消零创建");

    let mut g = H::new_editing(); let g_doc = g.doc_text(); g.app.new_project(&g.ctx); let _ = g.settle(4);
    g.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    g.app.new_project_dlg.name = "未命名工程.orditex".into(); g.app.new_project_dlg.auto_suggested = None; g.app.new_project_dlg.notice = None;
    let _ = g.frame(vec![Event::Ime(ImeEvent::Enabled), Event::Ime(ImeEvent::Preedit("pinyin".into()))]); let _ = g.settle(1);
    let down = g.key_ev(Key::Enter, true, Modifiers::NONE); let up = g.key_ev(Key::Enter, false, Modifiers::NONE);
    let _ = g.frame(vec![Event::Ime(ImeEvent::Preedit(String::new())), Event::Ime(ImeEvent::Commit("书名".into())), down, up]); let _ = g.settle(1);
    assert!(g.app.new_project_dlg.open && g.app.project.is_none(), "IME 提交帧 Enter 应被守卫，不得当第二次提交");
    assert!(g.app.new_project_dlg.name.contains("书名"), "提交字应进名称框：{:?}", g.app.new_project_dlg.name);
    assert_eq!(g.doc_text(), g_doc, "提交字不进正文");
    g.settle(8); g.tap(Key::Enter); let _ = g.settle(5);
    assert!(!g.app.new_project_dlg.open && g.app.project.is_some(), "守卫窗口后再 Enter 应成功创建：{:?}", g.app.last_error);
    assert_eq!(g.app.project.as_ref().unwrap().root().parent(), Some(loc.as_path()));
    assert!(!g.app.doc().show_welcome && g.doc_text().is_empty()); let new_root=g.app.project.as_ref().unwrap().root().to_path_buf(); assert!(g.app.docs.iter().all(|d|d.path.as_ref().map(|p|p.starts_with(&new_root)).unwrap_or(false)),"PROJ-M05：新建工程后只保留新工程内有效本，旧文件模式干净标签已关闭"); assert!(!g.app.docs.iter().any(|d|g_doc==d.buffer.slice(0..d.buffer.len_bytes())),"旧后台 Draft 不混入新工程会话");
    let _ = std::fs::remove_dir_all(&base);
}
// r2-9：默认名撞上已有有效工程时，冲突确认框也必须能直接打开旧工程，绝不新建编号目录或改旧稿。
#[test]
fn collision_confirmation_offers_direct_open_of_existing_project_without_creating_anything() {
    let base = root("r2-confirm-open-existing"); let parent = base.join("parent"); std::fs::create_dir_all(&parent).unwrap();
    let old = parent.join("未命名工程.orditex"); std::fs::create_dir_all(&old).unwrap(); std::fs::write(old.join("旧稿.md"), "# 旧稿\n\n不可改动").unwrap();
    let _p = orditex_store::Project::create(&old, "旧工程").unwrap();
    let before: Vec<_> = std::fs::read_dir(&parent).unwrap().flatten().map(|e| e.file_name()).collect();
    let mut h = H::new(); h.app.begin_new_project_in_parent(&parent);
    assert!(h.app.new_project_confirm.is_some(), "同名有效工程应进入冲突确认");
    let out = h.settle(4);
    let txt = painted(&out);
    assert!(txt.contains("打开已有工程") && txt.contains("新建工程") && txt.contains("未命名工程（1）.orditex"), "确认框应提供直接打开/新建编号两路：{txt}");
    let hit = h.app.new_project_confirm.as_ref().unwrap().open_existing_hit;
    assert!(hit.width() > 0.0 && hit.height() > 0.0, "打开已有工程按钮必须有真实命中区");
    let _ = h.click_at(hit.center()); let _ = h.settle(6);
    assert!(h.app.project.as_ref().map(|p| p.root() == old.as_path()).unwrap_or(false), "应直接打开原工程：{:?}", h.app.last_error);
    assert!(h.app.new_project_confirm.is_none(), "打开成功后确认框关闭");
    let after: Vec<_> = std::fs::read_dir(&parent).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before, after, "不能偷偷创建（1）目录或其它文件");
    assert!(!parent.join("未命名工程（1）.orditex").exists());
    assert_eq!(std::fs::read_to_string(old.join("旧稿.md")).unwrap(), "# 旧稿\n\n不可改动");
    let _ = std::fs::remove_dir_all(&base);
}