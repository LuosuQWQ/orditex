//! F-26 GUI 验收：项目内替换浮层（无头驱动 `OrditexApp::ui`）。
//!
//! 真造工程、真走存储层（预览只读 / 先快照后事务写盘），用合成键盘与指针事件走主路径：
//! 入口（编辑菜单 / 命令面板 / Ctrl+Shift+R）→ 真输入查找与替换 → 预览按文件分组 →
//! 取消勾选某文件 → 替换所选 → 磁盘字节 / 快照 / 报告行 / 打开标签刷新 / 关闭不清报告；
//! 另测非法正则就地红字且不写盘、无命中空态、脏标签只提醒不刷新、英文界面不夹中文、accesskit 名字与键盘激活。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_gui::ui::palette;
use orditex_gui::ui::titlebar::{menu_items, MenuAction};
use orditex_gui::shortcuts;
use orditex_store::{Project, SnapshotStore};

const DT: f64 = 1.0 / 60.0;
static SEQ: AtomicU64 = AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("orditex-f26ui-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

fn write_file(dir: &std::path::Path, rel: &str, body: &[u8]) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, body).unwrap();
}

fn read_file(dir: &std::path::Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap()
}

fn manifest(dir: &std::path::Path) -> Vec<u8> {
    std::fs::read(dir.join(".orditex").join("project.json")).unwrap()
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c))
}

/// 真工程：两章有「老周」（3 + 1 处）、封面没有，另有 out/ 产物与归档不进扫描。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "第一卷/第一章.md", "老周推开门。\r\n老周说：老周来了。\r\n最后一行没有名字。\r\n".as_bytes());
    write_file(&dir, "第二章.md", "# 第二章\n\n只有老周一个人。\n".as_bytes());
    write_file(&dir, "封面.md", "# 封面\n\n没有名字。\n".as_bytes());
    write_file(&dir, "out/成稿.md", "老周在成稿里。\n".as_bytes());
    let project = Project::create(&dir, "F-26").unwrap();
    (dir, project)
}

fn fixture_ascii(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "notes.md", "zhou opens the door.\nzhou sits down.\n".as_bytes());
    write_file(&dir, "draft.md", "only zhou here.\n".as_bytes());
    let project = Project::create(&dir, "F-26 EN").unwrap();
    (dir, project)
}

// ============================================================ 帧驱动 harness（照 f22 / f24）

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft.md".to_string();
        app.doc_mut().buffer = DocBuffer::from_text("# Draft\n\nBody text\n".to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h), mods: Modifiers::NONE };
        h.idle();
        h.idle();
        h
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

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n {
            out = self.idle();
        }
        out
    }

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let out = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
        out
    }

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key_ev(key, true, Modifiers::NONE);
        let up = self.key_ev(key, false, Modifiers::NONE);
        let _ = self.frame(vec![down, up]);
        self.settle(2);
    }

    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        let _ = self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        let _ = self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.settle(2);
    }

    fn type_text(&mut self, s: &str) {
        let _ = self.frame(vec![Event::Text(s.to_string())]);
        self.settle(1);
    }

    /// 后台线程：轮询到条件成立或超时（每次先走一帧让 UI 去 try_recv）。
    fn wait_until(&mut self, mut pred: impl FnMut(&Self) -> bool) -> FullOutput {
        let start = Instant::now();
        loop {
            let out = self.idle();
            if pred(self) {
                return out;
            }
            if start.elapsed() > Duration::from_secs(10) {
                panic!("等待后台结果超时");
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder);
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

fn open_doc(h: &mut H, dir: &std::path::Path, rel: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let doc = Document::from_path(abs).expect("打开文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.settle(2);
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) {
                    buf.push(t.galley.text().to_string());
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, area, &mut buf);
    }
    buf
}

fn panel_text(h: &H, out: &FullOutput) -> String {
    texts_in(out, h.app.replace_ui.hits.panel).join("\n")
}

fn doc_text(d: &Document) -> String {
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn find_doc<'a>(h: &'a H, name: &str) -> &'a Document {
    h.app
        .docs
        .iter()
        .find(|d| d.path.as_ref().map(|p| p.file_name().and_then(|n| n.to_str()).map(|s| s == name).unwrap_or(false)).unwrap_or(false))
        .unwrap_or_else(|| panic!("没打开 {name}"))
}

// ============================================================ 入口

#[test]
fn replace_entry_is_reachable_from_edit_menu_palette_and_shortcut() {
    let mut app = OrditexApp::new_for_test();
    // 工程专属：无工程时编辑菜单不再挂它、也没有工程菜单、palette 作用域不含它。
    let flat_edit = menu_items(&app, 2);
    assert!(!flat_edit.iter().any(|(_, _, _, a)| *a == MenuAction::ShowReplace), "无工程时编辑菜单不该有项目内替换");
    assert!(menu_items(&app, 4).is_empty());
    assert!(!palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "edit.project_replace"));
    let (menu_dir, menu_project) = fixture("entry-menu");
    app.project = Some(menu_project);
    let edit = menu_items(&app, 4);
    let item = edit.iter().find(|(l, _, _, _)| *l == "项目内替换…").expect("工程菜单缺「项目内替换…」");
    assert!(matches!(item.3, MenuAction::ShowReplace));
    assert_eq!(item.1, "Ctrl+Shift+R");
    let edit2 = menu_items(&app, 2);
    assert!(!edit2.iter().any(|(_, _, _, a)| *a == MenuAction::ShowReplace), "项目内替换应从编辑菜单移走");
    app.lang = Lang::En;
    let en_edit = menu_items(&app, 4);
    let en_item = en_edit.iter().find(|(l, _, _, _)| *l == "Replace in project…").expect("英文工程菜单缺 Replace in project…");
    assert!(matches!(en_item.3, MenuAction::ShowReplace));
    assert!(!en_edit.iter().any(|(l, _, _, _)| has_cjk(l)), "英文工程菜单夹了中文");

    let pal = palette::all_items_for_test();
    let pitem = pal.iter().find(|(id, _, _)| *id == "edit.project_replace").expect("命令面板缺 edit.project_replace");
    assert_eq!(pitem.1, "项目内替换");
    assert!(!has_cjk(pitem.2), "命令面板英文名夹了中文");
    assert_eq!(shortcuts::hint("edit.project_replace"), "Ctrl+Shift+R");
    let sc = shortcuts::ALL.iter().find(|s| s.id == "edit.project_replace").expect("shortcuts::ALL 缺 edit.project_replace");
    assert_eq!(sc.keys, "Ctrl+Shift+R");
    assert!(!has_cjk(sc.en));
    // 原有入口没被顶掉
    assert!(pal.iter().any(|(id, ..)| *id == "view.history"));
    assert!(pal.iter().any(|(id, ..)| *id == "ui.project_search"));
    assert_eq!(shortcuts::hint("view.history"), "Ctrl+Shift+H");

    // 快捷键：没有工程也能开，看到下一步提示而不是空表单；再按一次收起
    let mut h = H::new(1280.0, 800.0);
    h.key_chord(ctrl_shift(), Key::R);
    assert!(h.app.replace_open, "Ctrl+Shift+R 应打开项目内替换");
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["项目内替换", "只在工程里可用", "先打开或新建一个工程"] {
        assert!(txt.contains(want), "非工程提示缺「{want}」：\n{txt}");
    }
    assert_eq!(h.app.replace_ui.hits.pattern, Rect::NOTHING, "非工程不画空表单");
    assert_eq!(h.app.replace_ui.hits.apply, Rect::NOTHING);
    h.key_chord(ctrl_shift(), Key::R);
    assert!(!h.app.replace_open, "再按一次应收起");

    // 命令面板真执行：搜「项目内替换」→ Enter
    let (dir, project) = fixture("entry");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.palette_open = true;
    h.app.palette_query = "项目内替换".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.settle(2);
    assert!(h.app.replace_open, "命令面板里执行应打开面板");
    assert!(!h.app.palette_open, "执行后面板应收起");
    assert!(h.app.replace_ui.hits.panel.width() > 0.0 && h.app.replace_ui.hits.pattern.width() > 0.0, "面板与输入框应真的画出来了");
    h.tap(Key::Escape);
    assert!(!h.app.replace_open, "Esc 关闭");

    // 真点工程菜单里的「项目内替换…」
    h.app.menu_open = Some(4);
    h.app.menu_opened_at = h.t;
    h.idle();
    let menu_rect = h.ctx.memory(|m| m.area_rect(egui::Id::new(("menu_area", 4usize)))).expect("工程菜单没画出来");
    let items = menu_items(&h.app, 4);
    let idx = items.iter().position(|(l, _, _, _)| *l == "项目内替换…").expect("菜单里没有项目内替换");
    let n = items.len() as f32;
    let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
    let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    assert!(menu_rect.contains(p), "{p:?} 不在菜单 {menu_rect:?}");
    h.click_at(p);
    h.settle(2);
    assert!(h.app.replace_open, "点工程菜单的「项目内替换…」应打开面板");
    assert!(h.app.menu_open.is_none(), "点完菜单项应收起菜单");
    rm(&dir);
    let _ = std::fs::remove_dir_all(&menu_dir);
}

// ============================================================ 主线：预览 → 勾选 → 替换 → 快照 → 报告

#[test]
fn preview_checks_apply_snapshots_report_and_refreshes_clean_tabs() {
    let (dir, project) = fixture("flow");
    let manifest_before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let b_before = read_file(&dir, "第二章.md");
    let c_before = read_file(&dir, "封面.md");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    open_doc(&mut h, &dir, "第二章.md");

    h.app.replace_open_panel();
    h.settle(3);
    // 打开后焦点在查找框：真打字进去
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::new("f26_replace_pattern")), "打开面板后焦点应落在查找框");
    h.type_text("老周");
    assert_eq!(h.app.replace_ui.pattern, "老周", "真输入应写进查找框");
    // 点替换为墨池再真打字
    let rr = h.app.replace_ui.hits.replacement;
    assert!(rr.width() > 100.0, "替换为输入框应画出来了");
    h.click_at(rr.center());
    h.type_text("林晚");
    assert_eq!(h.app.replace_ui.replacement, "林晚", "真输入应写进替换为输入框");
    assert!(h.app.replace_ui.preview.is_none(), "没点预览前不应有结果");
    assert!(!dir.join(".orditex").join("snapshots").exists(), "预览前不能拍快照");

    // 点「预览」→ 等后台结果
    let preview_btn = h.app.replace_ui.hits.preview;
    h.click_at(preview_btn.center());
    let out = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    let out = {
        let _ = out;
        h.settle(2)
    };
    let txt = panel_text(&h, &out);
    for want in [
        "命中 4 处 · 2 个文件 · 已选 4 处",
        "替换所选（4 处）",
        "第一卷/第一章.md",
        "第一章",
        "3 处",
        "第二章.md",
        "1 处",
        "推开门。",
        "老周说：",
        "来了。",
        "只有",
        "一个人。",
    ] {
        assert!(txt.contains(want), "预览面板缺「{want}」：\n{txt}");
    }
    assert!(!txt.contains("封面.md"), "没命中的文件不进结果：\n{txt}");
    assert!(!txt.contains("成稿.md"), "out/ 产物目录不参与：\n{txt}");
    let p = h.app.replace_ui.preview.clone().unwrap();
    assert_eq!(p.total_hits, 4);
    assert_eq!(p.file_count, 2);
    assert_eq!(p.files[0].rel, "第一卷/第一章.md");
    assert_eq!(h.app.replace_ui.hits.file_checks.len(), 2, "每个文件头一个复选色块");
    // 预览只读
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before);
    assert_eq!(read_file(&dir, "第二章.md"), b_before);
    assert_eq!(manifest(&dir), manifest_before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "预览不能拍快照");

    // 取消勾选「第二章.md」→ 已选 3 处
    let chk = h.app.replace_ui.hits.file_checks.iter().find(|(r, _)| r == "第二章.md").expect("缺第二章的复选").1;
    h.click_at(chk.center());
    let out = h.settle(2);
    assert!(h.app.replace_ui.unchecked.contains("第二章.md"), "点复选应取消勾选");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("命中 4 处 · 2 个文件 · 已选 3 处"), "取消一个文件后已选数应变化：\n{txt}");
    assert!(txt.contains("替换所选（3 处）"), "按钮上的 K 应跟着变：\n{txt}");

    // 点「替换所选（3 处）」→ 等后台写盘
    let apply_btn = h.app.replace_ui.hits.apply;
    h.click_at(apply_btn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.apply_pending && h.app.replace_ui.report.is_some());
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["已替换 3 处，涉及 1 个文件，已创建 1 份安全快照。", "版本历史", "替换前自动"] {
        assert!(txt.contains(want), "成功报告缺「{want}」：\n{txt}");
    }
    // 磁盘：只改勾选的文件里的全部命中；未勾选 / 没命中的不动；manifest 一字节不变
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), "林晚推开门。\r\n林晚说：林晚来了。\r\n最后一行没有名字。\r\n".as_bytes());
    assert_eq!(read_file(&dir, "第二章.md"), b_before, "取消勾选的文件不能动");
    assert_eq!(read_file(&dir, "封面.md"), c_before);
    assert_eq!(read_file(&dir, "out/成稿.md"), "老周在成稿里。\n".as_bytes(), "out/ 产物不参与替换");
    assert_eq!(manifest(&dir), manifest_before, "manifest 不增不删不改");
    let report = h.app.replace_ui.report.clone().unwrap();
    assert!(report.all_ok);
    assert_eq!(report.total_replaced, 3);
    assert_eq!(report.file_count, 1);
    assert_eq!(report.snapshot_count, 1);
    assert_eq!(report.files[0].rel, "第一卷/第一章.md");
    assert_eq!(report.files[0].replaced, 3);
    assert_eq!(report.files[0].hits, vec![0, 1, 2]);
    // 快照：被改文件有「替换前自动」且正文是替换前原文；没改的没有
    let store = SnapshotStore::new(&dir);
    let metas = store.list("第一卷/第一章.md").unwrap();
    assert_eq!(metas.len(), 1);
    assert_eq!(metas[0].label.as_deref(), Some("替换前自动"));
    assert_eq!(metas[0].id, report.files[0].snapshot_id);
    assert_eq!(store.read_body(&metas[0]).unwrap().as_bytes(), a_before.as_slice(), "快照里应是替换前原文（含 CRLF）");
    assert!(store.list("第二章.md").unwrap().is_empty(), "没改的文件不该拍快照");
    // 打开的干净标签被就地刷新
    let da = find_doc(&h, "第一章.md");
    assert_eq!(doc_text(da), "林晚推开门。\r\n林晚说：林晚来了。\r\n最后一行没有名字。\r\n", "干净的打开标签应同步为替换后的内容");
    assert!(!da.dirty, "刷新后仍是干净标签");
    assert_eq!(da.disk_hash, orditex_store::fnv1a64(doc_text(da).as_bytes()), "磁盘指纹同步更新");
    let db = find_doc(&h, "第二章.md");
    assert_eq!(doc_text(db), "# 第二章\n\n只有老周一个人。\n", "未被替换的标签内容不变");
    assert!(!db.dirty);
    // 预览清空、按钮回到 0
    assert!(h.app.replace_ui.preview.is_none());
    assert!(txt.contains("替换所选（0 处）"), "成功后应清空结果：\n{txt}");

    // Esc 关闭：写过的结果不清
    h.tap(Key::Escape);
    assert!(!h.app.replace_open, "Esc 应关闭");
    assert!(h.app.replace_ui.report.is_some(), "关闭不应清掉已写结果 / 报告");
    // 重开：报告仍在
    h.app.replace_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已替换 3 处，涉及 1 个文件，已创建 1 份安全快照。"), "重开后报告行仍应在：\n{txt}");
    rm(&dir);
}

// ============================================================ 错误 / 空态

#[test]
fn invalid_regex_shows_inline_error_and_writes_nothing_then_valid_regex_captures_work() {
    let (dir, project) = fixture("regex");
    let manifest_before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let b_before = read_file(&dir, "第二章.md");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.replace_open_panel();
    h.settle(3);
    // 打查找内容，点「正则」开关，再打替换为
    h.type_text("(");
    let regex_rect = h.app.replace_ui.hits.regex;
    h.click_at(regex_rect.center());
    assert!(h.app.replace_ui.regex, "点「正则」复选应打开正则模式");
    let rr = h.app.replace_ui.hits.replacement;
    h.click_at(rr.center());
    h.type_text("x");
    assert_eq!(h.app.replace_ui.pattern, "(");
    assert_eq!(h.app.replace_ui.replacement, "x");
    // 点预览：非法正则在预览时就报错（就地，不写盘）
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let out = h.settle(3);
    let err = h.app.replace_ui.error.clone().expect("非法正则应就地报错");
    assert!(err.contains("正则表达式无效"), "错误应指出是正则语法问题：{err}");
    assert!(err.contains("请检查正则语法"), "错误应给出下一步：{err}");
    assert!(h.app.replace_ui.preview.is_none() && !h.app.replace_ui.preview_pending, "出错不应留下预览");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("正则表达式无效"), "错误要画在面板里：\n{txt}");
    assert!(txt.contains("请检查正则语法"), "面板里也要有下一步：\n{txt}");
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before, "出错不写盘");
    assert_eq!(read_file(&dir, "第二章.md"), b_before);
    assert_eq!(manifest(&dir), manifest_before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "出错不拍快照");
    assert!(h.app.replace_ui.report.is_none());

    // 改对正则（捕获组展开）：同样的输入框重新预览 → 替换全部
    h.app.replace_ui.pattern = "(老周)".into();
    h.app.replace_ui.replacement = "$1老师".into();
    h.settle(1);
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    let out = h.settle(2);
    assert!(h.app.replace_ui.error.is_none(), "条件改对后旧的错误应清掉");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("命中 4 处 · 2 个文件 · 已选 4 处"), "正则预览计数：\n{txt}");
    let abtn = h.app.replace_ui.hits.apply;
    h.click_at(abtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.apply_pending && h.app.replace_ui.report.is_some());
    h.settle(2);
    assert_eq!(
        read_file(&dir, "第一卷/第一章.md"),
        "老周老师推开门。\r\n老周老师说：老周老师来了。\r\n最后一行没有名字。\r\n".as_bytes(),
        "正则 $1 捕获应展开"
    );
    assert_eq!(read_file(&dir, "第二章.md"), "# 第二章\n\n只有老周老师一个人。\n".as_bytes());
    let report = h.app.replace_ui.report.clone().unwrap();
    assert_eq!(report.total_replaced, 4);
    assert_eq!(report.snapshot_count, 2);
    rm(&dir);
}

#[test]
fn empty_pattern_disables_preview_and_no_hits_shows_clear_empty_state() {
    let (dir, project) = fixture("empty");
    let manifest_before = manifest(&dir);
    let a_before = read_file(&dir, "第一卷/第一章.md");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.replace_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["项目内替换", "预览", "替换所选（0 处）", "此时不会改动文稿"] {
        assert!(txt.contains(want), "初始状态缺「{want}」：\n{txt}");
    }
    // 查找为空：点预览（禁用）什么都不发生
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let out = h.settle(2);
    assert!(!h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_none() && h.app.replace_ui.error.is_none(), "空查找不能开始预览");
    let txt = panel_text(&h, &out);
    assert!(!txt.contains("正在预览"), "空查找不应出现忙碌态：\n{txt}");

    // 输入一个不存在的词 → 预览 → 无命中空态
    let pr = h.app.replace_ui.hits.pattern;
    h.click_at(pr.center());
    h.type_text("无此人");
    assert_eq!(h.app.replace_ui.pattern, "无此人");
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    for want in ["命中 0 处 · 0 个文件 · 已选 0 处", "没有找到匹配", "请更换关键词", "区分大小写"] {
        assert!(txt.contains(want), "无命中空态缺「{want}」：\n{txt}");
    }
    assert_eq!(h.app.replace_ui.preview.as_ref().unwrap().total_hits, 0);
    assert!(h.app.replace_ui.error.is_none(), "无命中不是错误");
    // 「替换所选（0 处）」禁用：点它不启动后台、不写盘、不拍快照
    let abtn = h.app.replace_ui.hits.apply;
    h.click_at(abtn.center());
    h.settle(3);
    assert!(!h.app.replace_ui.apply_pending && h.app.replace_ui.report.is_none(), "K=0 时替换按钮应禁用");
    assert_eq!(read_file(&dir, "第一卷/第一章.md"), a_before);
    assert_eq!(manifest(&dir), manifest_before);
    assert!(!dir.join(".orditex").join("snapshots").exists());
    // 全不选 / 全选 文字按钮在有命中时工作（换一个有命中的查询）
    h.app.replace_ui.pattern = "老周".into();
    h.settle(1);
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    for want in ["全选", "全不选", "命中 4 处 · 2 个文件 · 已选 4 处"] {
        assert!(txt.contains(want), "有命中时缺「{want}」：\n{txt}");
    }
    let none = h.app.replace_ui.hits.select_none;
    h.click_at(none.center());
    let out = h.settle(2);
    assert!(panel_text(&h, &out).contains("命中 4 处 · 2 个文件 · 已选 0 处"), "全不选后已选应为 0");
    let all = h.app.replace_ui.hits.select_all;
    h.click_at(all.center());
    let out = h.settle(2);
    assert!(panel_text(&h, &out).contains("已选 4 处"), "全选后应回到 4 处");
    rm(&dir);
}

#[test]
fn dirty_tab_is_not_refreshed_and_gets_inline_warning() {
    let (dir, project) = fixture("dirty");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    {
        let d = h.app.doc_mut();
        d.buffer = DocBuffer::from_text("还没保存的草稿，不能覆盖。".to_string());
        d.dirty = true;
    }
    h.app.replace_open_panel();
    h.settle(2);
    h.app.replace_ui.pattern = "老周".into();
    h.app.replace_ui.replacement = "林晚".into();
    h.settle(1);
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    h.settle(1);
    let abtn = h.app.replace_ui.hits.apply;
    h.click_at(abtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.apply_pending && h.app.replace_ui.report.is_some());
    let out = h.settle(3);
    // 磁盘已经替换；但脏标签的 buffer 原样保留、仍脏，并在面板里点名提醒
    assert!(String::from_utf8(read_file(&dir, "第一卷/第一章.md")).unwrap().contains("林晚"));
    let d = find_doc(&h, "第一章.md");
    assert_eq!(doc_text(d), "还没保存的草稿，不能覆盖。", "有未保存改动的标签不能被磁盘内容覆盖");
    assert!(d.dirty);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("没有自动刷新"), "要就地提醒哪些标签没刷新：\n{txt}");
    assert!(txt.contains("第一章.md"), "提醒要点名标签：\n{txt}");
    assert!(txt.contains("已替换 4 处，涉及 2 个文件，已创建 2 份安全快照。"), "报告行仍在：\n{txt}");
    rm(&dir);
}

// ============================================================ 关闭方式：× / 遮罩 / Esc

#[test]
fn close_by_x_and_scrim_and_esc() {
    let (dir, project) = fixture("close");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.replace_open_panel();
    let _out = h.settle(3);
    let close = h.app.replace_ui.hits.close;
    assert!(close.width() > 0.0 && h.app.replace_ui.hits.panel.contains(close.center()));
    let out2 = h.click_at(close.center());
    let txt = texts_in(&out2, h.app.replace_ui.hits.panel).join("\n");
    assert!(!h.app.replace_open, "点 × 应关闭面板");
    let _ = txt;
    // 点遮罩（面板外）
    h.app.replace_open_panel();
    let _out = h.settle(3);
    let panel = h.app.replace_ui.hits.panel;
    assert!(panel.width() > 0.0, "面板应已画出");
    let outside = Pos2::new((panel.left() - 12.0).max(2.0), (panel.top() + 40.0).min(780.0));
    assert!(!panel.contains(outside), "选的点要在面板外：{outside:?} / {panel:?}");
    h.click_at(outside);
    assert!(!h.app.replace_open, "点遮罩应关闭面板");
    // Esc
    h.app.replace_open_panel();
    let _ = h.settle(2);
    h.tap(Key::Escape);
    assert!(!h.app.replace_open, "Esc 应关闭");
    // 关闭后不再画面板
    let out = h.settle(2);
    assert!(!out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "项目内替换")), "关闭后不应残留面板文字");
    let _ = out;
    rm(&dir);
}

// ============================================================ 键盘 / 英文界面 / 无障碍

#[test]
fn keyboard_focus_activation_regex_toggle_and_preview() {
    let (dir, project) = fixture("keyboard");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.replace_open_panel();
    h.settle(3);
    let pattern_id = egui::Id::new("f26_replace_pattern");
    let repl_id = egui::Id::new("f26_replace_replacement");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(pattern_id), "打开后焦点在查找框");
    h.type_text("老周");
    assert_eq!(h.app.replace_ui.pattern, "老周");
    // Tab 到下一个输入框
    h.tap(Key::Tab);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(repl_id), "Tab 应从查找框走到替换为输入框");
    h.type_text("林晚");
    assert_eq!(h.app.replace_ui.replacement, "林晚", "Tab 之后键入应落在替换为输入框");
    // 把焦点放到「正则」复选上，空格切换
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f26_replace_regex")));
    h.idle();
    h.tap(Key::Space);
    assert!(h.app.replace_ui.regex, "焦点在「正则」上按空格应切换复选");
    h.tap(Key::Space);
    assert!(!h.app.replace_ui.regex, "再按空格应切回");
    // 焦点放到「预览」按钮上，Enter 触发预览
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f26_replace_preview_btn")));
    h.idle();
    h.tap(Key::Enter);
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    assert!(h.app.replace_ui.preview.is_some(), "焦点在预览按钮上按 Enter 应开始预览");
    assert_eq!(h.app.replace_ui.preview.as_ref().unwrap().total_hits, 4);
    rm(&dir);
}

#[test]
fn fields_and_buttons_expose_accessible_names_and_states() {
    let (dir, project) = fixture("a11y");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.replace_open_panel();
    h.settle(3);
    h.ctx.enable_accesskit();
    let mut nodes: Vec<(String, String, Option<String>)> = Vec::new();
    for _ in 0..6 {
        let out = h.idle();
        if let Some(upd) = out.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let role = format!("{:?}", n.role());
                let name = n.name().unwrap_or_default().to_string();
                let toggled = n.toggled().map(|t| format!("{:?}", t));
                if !name.is_empty() {
                    nodes.push((role, name, toggled));
                }
            }
        }
    }
    let has_role = |nodes: &Vec<(String, String, Option<String>)>, role: &str, needle: &str| {
        nodes.iter().any(|(r, n, _)| r == role && n.contains(needle))
    };
    assert!(has_role(&nodes, "Dialog", "项目内替换"), "面板应是有名字的 Dialog：{nodes:?}");
    assert!(has_role(&nodes, "TextInput", "查找内容"), "查找框应是有名字的 TextInput：{nodes:?}");
    assert!(has_role(&nodes, "TextInput", "替换为"), "替换为应是有名字的 TextInput：{nodes:?}");
    assert!(has_role(&nodes, "CheckBox", "正则"), "正则应是 CheckBox：{nodes:?}");
    assert!(has_role(&nodes, "CheckBox", "区分大小写"), "区分大小写应是 CheckBox：{nodes:?}");
    assert!(has_role(&nodes, "Button", "预览"), "预览应是 Button：{nodes:?}");
    assert!(has_role(&nodes, "Button", "替换所选（0 处）"), "替换所选应是带数量的 Button：{nodes:?}");
    assert!(has_role(&nodes, "Button", "关闭项目内替换"), "× 应有名字：{nodes:?}");
    assert!(
        nodes.iter().any(|(r, n, t)| r == "CheckBox" && n == "区分大小写" && t.as_deref() == Some("True")),
        "区分大小写默认勾选，读屏应读得到 Toggled=True：{nodes:?}"
    );
    assert!(
        nodes.iter().any(|(r, n, t)| r == "CheckBox" && n == "正则" && t.as_deref() == Some("False")),
        "正则默认未勾选，读屏应读得到 Toggled=False：{nodes:?}"
    );

    // 预览之后：文件复选、统计旁的 全选/全不选 都进树；取消勾选后 toggled 变 False
    h.app.replace_ui.pattern = "老周".into();
    h.app.replace_ui.replacement = "林晚".into();
    h.settle(1);
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    h.settle(2);
    let collect = |h: &mut H, nodes: &mut Vec<(String, String, Option<String>)>| {
        for _ in 0..4 {
            let out = h.idle();
            if let Some(upd) = out.platform_output.accesskit_update.clone() {
                for (_, n) in upd.nodes.iter() {
                    let role = format!("{:?}", n.role());
                    let name = n.name().unwrap_or_default().to_string();
                    let toggled = n.toggled().map(|t| format!("{:?}", t));
                    if !name.is_empty() {
                        nodes.push((role, name, toggled));
                    }
                }
            }
        }
    };
    collect(&mut h, &mut nodes);
    assert!(has_role(&nodes, "CheckBox", "选择文件 第一卷/第一章.md（3 处命中）"), "文件头应是带名字与数量的 CheckBox：{nodes:?}");
    assert!(has_role(&nodes, "CheckBox", "选择文件 第二章.md（1 处命中）"), "文件头应是带名字与数量的 CheckBox：{nodes:?}");
    assert!(has_role(&nodes, "Button", "全选") && has_role(&nodes, "Button", "全不选"), "全选/全不选应是 Button：{nodes:?}");
    assert!(has_role(&nodes, "Button", "替换所选（4 处）"), "预览后按钮名字应带已选数：{nodes:?}");
    assert!(
        nodes.iter().any(|(r, n, t)| r == "CheckBox" && n.contains("第一卷/第一章.md") && t.as_deref() == Some("True")),
        "默认全勾：读屏应读得到 Toggled=True：{nodes:?}"
    );
    // 真点复选取消第二章：读屏状态应更新成 False
    let chk = h.app.replace_ui.hits.file_checks.iter().find(|(r, _)| r == "第二章.md").unwrap().1;
    h.click_at(chk.center());
    nodes.clear();
    collect(&mut h, &mut nodes);
    assert!(
        nodes.iter().any(|(r, n, t)| r == "CheckBox" && n.contains("第二章.md") && t.as_deref() == Some("False")),
        "取消勾选后读屏应读得到 Toggled=False：{nodes:?}"
    );
    rm(&dir);
}

#[test]
fn english_panel_has_no_chinese_and_applies_with_english_receipt() {
    let (dir, project) = fixture_ascii("english");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.lang = Lang::En;
    open_doc(&mut h, &dir, "notes.md");
    h.app.replace_open_panel();
    h.settle(3);
    h.app.replace_ui.pattern = "zhou".into();
    h.app.replace_ui.replacement = "lin".into();
    h.settle(1);
    let pbtn = h.app.replace_ui.hits.preview;
    h.click_at(pbtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.preview_pending && h.app.replace_ui.preview.is_some());
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    for want in [
        "Replace in project",
        "Find",
        "Replace",
        "Regex",
        "Case sensitive",
        "Preview",
        "Replace selected (3)",
        "Select all",
        "Select none",
        "3 hits · 2 files · 3 selected",
        "notes.md",
        "draft.md",
        "opens the door.",
        "2 hits",
        "1 hits",
    ] {
        assert!(txt.contains(want), "英文面板缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文面板夹了中文：\n{txt}");
    // 取消 draft.md，替换 notes.md
    let chk = h.app.replace_ui.hits.file_checks.iter().find(|(r, _)| r == "draft.md").unwrap().1;
    h.click_at(chk.center());
    let out = h.settle(2);
    assert!(!has_cjk(&panel_text(&h, &out)), "英文面板取消勾选后夹了中文：\n{}", panel_text(&h, &out));
    let abtn = h.app.replace_ui.hits.apply;
    h.click_at(abtn.center());
    let _ = h.wait_until(|h| !h.app.replace_ui.apply_pending && h.app.replace_ui.report.is_some());
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["Replaced 2 occurrence(s) in 1 file(s); 1 safety snapshot(s) created.", "Version history"] {
        assert!(txt.contains(want), "英文报告缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文报告夹了中文：\n{txt}");
    assert_eq!(read_file(&dir, "notes.md"), "lin opens the door.\nlin sits down.\n".as_bytes());
    assert_eq!(read_file(&dir, "draft.md"), "only zhou here.\n".as_bytes());
    let d = find_doc(&h, "notes.md");
    assert_eq!(doc_text(d), "lin opens the door.\nlin sits down.\n");
    rm(&dir);
}

// ============================================================ P2 墨色 kit 面板级验收（2026-12-15）

fn kit_painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

/// 项目内替换页的 kit 落地：
/// - 墨池 rest surface_2 → hover +4%；失焦后不再误染 accent_wash；
/// - 复选整行 hover 中性墨 7%（不是 accent）、focus accent_wash + accent 左条；选中块 accent 实心；
/// - 预览主按钮 rest ink；未预览时「替换所选」禁用为向纸退 55% 的墨块；
/// - 手动置 preview_pending：忙碌文案换掉、宽度/位置逐像素不变、底保持 ink、悬停不水化、点击不重入。
#[test]
fn kit_states_drive_pools_checkbox_and_busy_preview_button() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.replace_open_panel();
    h.settle(3);
    let pattern_id = egui::Id::new("f26_replace_pattern");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(pattern_id), "打开后焦点在查找框");
    h.type_text("老周");
    assert_eq!(h.app.replace_ui.pattern, "老周");
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let paper = theme::paper();

    // 焦点在查找框：池底 accent_wash
    let pattern = h.app.replace_ui.hits.pattern;
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == pattern && r.fill == theme::accent_wash()), "聚焦的查找墨池应 accent_wash");
    // 让出焦点、指针移开：回静止 surface_2；再悬停：只深 4%（墨池专用刻度）
    h.ctx.memory_mut(|m| m.surrender_focus(pattern_id));
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == pattern && r.fill == s2), "失焦的查找墨池应回 surface_2");
    let _ = h.frame(vec![Event::PointerMoved(pattern.center())]);
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == pattern && r.fill == theme::mix(s2, ink, 0.04)), "墨池 hover 应只深 4%");

    // 复选「正则」：先置为已选，指针悬停整行 → 中性墨 7%，块本身 accent 实心 + paper 勾
    h.app.replace_ui.regex = true;
    let regex = h.app.replace_ui.hits.regex;
    let _ = h.frame(vec![Event::PointerMoved(regex.center())]);
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == regex && r.fill == theme::mix(surface, ink, 0.07)), "复选整行 hover = mix(surface, ink, 7%)");
    let chk = Rect::from_min_size(Pos2::new(regex.left() + 4.0, regex.center().y - 8.0), Vec2::splat(16.0));
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == chk && r.fill == theme::accent()), "已选复选块 = accent 实心");
    assert!(!kit_painted_rects(&out).iter().any(|r| r.rect == regex && r.fill == theme::accent_wash()), "悬停未聚焦时整行不应是 accent_wash");
    // 键盘焦点压过悬停：整行 accent_wash + 2pt accent 左条（左条从 rect.left()+2 起，上下缩 3）
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f26_replace_regex")));
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == regex && r.fill == theme::accent_wash()), "聚焦的复选整行应 accent_wash 托底");
    let bar = Rect::from_min_size(Pos2::new(regex.left() + 2.0, regex.center().y - (regex.height() - 6.0) * 0.5), Vec2::new(2.0, regex.height() - 6.0));
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == bar && r.fill == theme::accent()), "复选焦点应有 accent 左缘条");
    // 空格仍能切换（键盘行为保持；aria toggled 由既有 a11y 用例守）
    h.tap(Key::Space);
    assert!(!h.app.replace_ui.regex, "聚焦复选按空格应切换");

    // 按钮：未预览时预览为墨印主按钮（enabled），替换所选是禁用主按钮（向纸退 55%）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    let preview = h.app.replace_ui.hits.preview;
    let apply = h.app.replace_ui.hits.apply;
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == preview && r.fill == ink), "预览（未 fresh）应是可用墨印主按钮");
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == apply && r.fill == theme::mix(ink, paper, 0.55)), "未预览时替换所选禁用 = mix(ink, paper, 55%)");

    // 忙碌态：底保持 ink；hover 不水化；文案换「正在预览…」；rect 与静止完全一致；点击不重入
    h.app.replace_ui.preview_pending = true;
    let out = h.idle();
    assert_eq!(h.app.replace_ui.hits.preview, preview, "进入忙碌前后预览按钮 rect 必须逐像素一致");
    assert_eq!(h.app.replace_ui.hits.apply, apply, "忙碌时相邻按钮也不能被挤动");
    assert!(panel_text(&h, &out).contains("正在预览…"), "忙碌时应改画「正在预览…」：{}", panel_text(&h, &out));
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == preview && r.fill == ink), "忙碌主按钮底保持 ink（不灰不 hover）");
    let _ = h.frame(vec![Event::PointerMoved(preview.center())]);
    let out = h.idle();
    assert!(kit_painted_rects(&out).iter().any(|r| r.rect == preview && r.fill == ink), "忙碌时悬停不应出现 hover 水化色");
    h.click_at(preview.center());
    assert!(h.app.replace_ui.preview_pending, "忙碌中点击不得重入/改变状态");
    h.app.replace_ui.preview_pending = false;
    let _ = h.settle(2);
    rm(&dir);
}