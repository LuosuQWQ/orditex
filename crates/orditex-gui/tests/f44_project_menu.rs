//! 实机反馈 3+7 + 新建工程入口：文件模式隐藏视图切换/工程菜单；工程专属动作归位「工程」菜单并收窄 palette 作用域；
//! 文件菜单顶部「新建工程…」与 palette `project.new` 在两种模式都可达，真正走自动建工程路径并切 Binder。

use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::DocBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::shortcuts;
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::corkboard::{MainView, ViewSwitchHits};
use orditex_gui::ui::palette;
use orditex_gui::ui::titlebar::{self, menu_items, MenuAction, PROJECT_MENU_SLOT};
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f44-project-menu-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Real project fixture with two docs; returns its root.
fn fixture(tag: &str) -> PathBuf {
    let dir = root(tag);
    std::fs::write(dir.join("第一章.md"), "# 第一章\n\n甲乙丙丁\n").unwrap();
    std::fs::write(dir.join("第二章.md"), "# 第二章\n\n戊己庚\n").unwrap();
    let _ = Project::create(&dir, "F44 作用域夹具").unwrap();
    dir
}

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

    fn attach(&mut self, dir: &Path) {
        self.app.project = Some(Project::open(dir).unwrap());
        self.app.sidebar.mode = Some(Mode::Binder);
        self.app.sidebar.invalidate();
        self.settle(3);
    }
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

fn painted_text(out: &FullOutput) -> String {
    texts_in(out, Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))).join("\n")
}

fn title_text(out: &FullOutput, width: f32) -> Vec<String> {
    texts_in(out, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, theme::TITLE_BAR_H))).into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn tray_empty(h: &ViewSwitchHits) -> bool {
    h.tray == Rect::NOTHING && h.editor == Rect::NOTHING && h.cards == Rect::NOTHING && h.outline == Rect::NOTHING
}

#[derive(Clone, Debug)]
struct A11yNode {
    role: String,
    name: String,
    selected: Option<bool>,
}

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
                    let node = A11yNode { role, name, selected: n.is_selected() };
                    if let Some(existing) = nodes.iter_mut().find(|x| x.role == node.role && x.name == node.name) {
                        *existing = node;
                    } else {
                        nodes.push(node);
                    }
                }
            }
        }
    }
    nodes
}

fn find_node<'a>(nodes: &'a [A11yNode], role: &str, name: &str) -> Option<&'a A11yNode> {
    nodes.iter().find(|n| n.role == role && n.name == name)
}
#[derive(Clone, Copy, Debug)]
struct Entry {
    menu_zh: &'static str,
    menu_en: &'static str,
    pal_id: &'static str,
    pal_zh: &'static str,
    pal_en: &'static str,
    shortcut: Option<&'static str>,
    action: titlebar::MenuAction,
}

const PROJECT_ONLY: &[Entry] = &[
    Entry { menu_zh: "在工程中查找…", menu_en: "Search in project…", pal_id: "ui.project_search", pal_zh: "在工程中查找", pal_en: "Search in project", shortcut: Some("nav.project_search"), action: titlebar::MenuAction::ProjectSearch },
    Entry { menu_zh: "项目内替换…", menu_en: "Replace in project…", pal_id: "edit.project_replace", pal_zh: "项目内替换", pal_en: "Replace in project", shortcut: Some("edit.project_replace"), action: titlebar::MenuAction::ShowReplace },
    Entry { menu_zh: "版本历史…", menu_en: "Version history…", pal_id: "view.history", pal_zh: "版本历史", pal_en: "Version history", shortcut: Some("view.history"), action: titlebar::MenuAction::ShowHistory },
    Entry { menu_zh: "快照时间轴…", menu_en: "Snapshot timeline…", pal_id: "view.timeline", pal_zh: "快照时间轴", pal_en: "Snapshot timeline", shortcut: None, action: titlebar::MenuAction::ShowTimeline },
    Entry { menu_zh: "为当前文件建立快照", menu_en: "Create snapshot for this file", pal_id: "edit.create_snapshot", pal_zh: "为当前文件建立快照", pal_en: "Create snapshot for this file", shortcut: None, action: titlebar::MenuAction::CreateSnapshot },
    Entry { menu_zh: "写作统计…", menu_en: "Writing stats…", pal_id: "view.stats", pal_zh: "写作统计", pal_en: "Writing stats", shortcut: None, action: titlebar::MenuAction::ShowStats },
    Entry { menu_zh: "卡片", menu_en: "Corkboard", pal_id: "view.board", pal_zh: "卡片", pal_en: "Corkboard", shortcut: Some("view.board"), action: titlebar::MenuAction::ShowBoard },
    Entry { menu_zh: "工程体检 / 备份…", menu_en: "Project health & backup…", pal_id: "view.health", pal_zh: "工程体检 / 备份", pal_en: "Project health & backup", shortcut: Some("view.health"), action: titlebar::MenuAction::ShowHealth },
];

impl H {
    /// Open the real top menu in slot and click the row whose visible label is `label`.
    fn click_menu_item(&mut self, slot: usize, label: &str) {
        self.app.menu_open = Some(slot);
        self.app.menu_opened_at = self.t;
        let _ = self.idle();
        let menu_rect = self
            .ctx
            .memory(|m| m.area_rect(egui::Id::new(("menu_area", slot))))
            .unwrap_or_else(|| panic!("menu {slot} was not painted"));
        let items = menu_items(&self.app, slot);
        let idx = items.iter().position(|(l, _, _, _)| *l == label).unwrap_or_else(|| panic!("menu {slot} missing {label}: {:?}", items.iter().map(|i| i.0).collect::<Vec<_>>()));
        let n = items.len() as f32;
        let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
        let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
        assert!(menu_rect.contains(p), "item {label} at {p:?} outside {menu_rect:?}");
        let _ = self.click_at(p);
        self.settle(2);
    }

    fn wait_health_job(&mut self) {
        for _ in 0..3000 {
            if self.app.health_ui.job.is_none() {
                self.settle(2);
                return;
            }
            let _ = self.idle();
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("health background job timeout");
    }
}

fn palette_ids(h: &H) -> Vec<&'static str> {
    palette::visible_items_for_test(&h.app).into_iter().map(|(id, _, _)| id).collect()
}
fn zh_menu_names(app: &OrditexApp) -> Vec<String> {
    menu_items(app, PROJECT_MENU_SLOT).into_iter().map(|i| i.0.to_string()).collect()
}
// ============================================================ 1. 文件模式（无工程）：一切工程专属入口都不出现、搜不到、点不中

#[test]
fn file_mode_hides_switch_project_menu_and_scoped_palette() {
    let mut h = H::new(1280.0, 800.0);
    assert!(h.app.project.is_none());
    let out = h.idle();
    assert!(tray_empty(&h.app.view_switch_hits), "无工程时顶栏视图三态的命中原语必须全空：{:?}", h.app.view_switch_hits);
    let top = title_text(&out, 1280.0).join("|");
    for w in ["正文", "卡片", "大纲", "工程"] {
        assert!(!top.contains(w), "文件模式标题栏不该画「{w}」：{top}");
    }
    for w in ["Orditex", "文件", "编辑", "视图"] {
        assert!(top.contains(w), "文件模式应保留通用菜单「{w}」：{top}");
    }
    assert!(menu_items(&h.app, PROJECT_MENU_SLOT).is_empty(), "无工程 menu_items(4) 应为空");
    let view_actions: Vec<MenuAction> = menu_items(&h.app, 3).into_iter().map(|i| i.3).collect();
    let edit_actions: Vec<MenuAction> = menu_items(&h.app, 2).into_iter().map(|i| i.3).collect();
    for e in PROJECT_ONLY {
        assert!(!view_actions.contains(&e.action) && !edit_actions.contains(&e.action), "无工程时通用编辑/视图菜单不该混入工程动作 {:?}", e.action);
    }
    for keep in [MenuAction::CycleMode, MenuAction::ToggleToolbar, MenuAction::ToggleLineNumbers, MenuAction::ToggleSidebar, MenuAction::Palette, MenuAction::ToggleFullscreen, MenuAction::ToggleTheme] {
        assert!(view_actions.contains(&keep), "视图菜单丢了通用项 {keep:?}");
    }
    for keep in [MenuAction::Undo, MenuAction::Redo, MenuAction::Find, MenuAction::Replace, MenuAction::NormalizeCjk, MenuAction::InsertImage] {
        assert!(edit_actions.contains(&keep), "编辑菜单丢了通用项 {keep:?}");
    }

    // 即使旧状态残留 menu_open=Some(4)，文件模式也不画并把状态清掉。
    h.app.menu_open = Some(PROJECT_MENU_SLOT);
    h.app.menu_opened_at = h.t;
    let _ = h.idle();
    assert!(h.app.menu_open.is_none(), "无工程时残留的工程菜单打开态应自动收起");

    // 命令面板作用域：工程专属全不在；通用项（含新的 project.new）都在。
    let ids = palette_ids(&h);
    for e in PROJECT_ONLY {
        assert!(!ids.contains(&e.pal_id), "无工程时命令面板不该出现工程动作 {}：{ids:?}", e.pal_id);
    }
    for keep in ["project.new", "project.open", "doc.new", "doc.open", "doc.save", "fmt.bold", "fmt.heading", "fmt.quote", "fmt.list_bullet", "ui.detach", "ui.toggle_sidebar", "ui.toggle_lang", "ui.render_mode", "ui.theme", "ui.prefs", "ui.typewriter", "edit.tidy_typography", "edit.insert_image", "doc.export_docx", "doc.import_docx"] {
        assert!(ids.contains(&keep), "无工程时命令面板丢了通用动作 {keep}：{ids:?}");
    }
    let all_schema = palette::all_items_for_test();
    assert!(all_schema.iter().any(|(id, ..)| *id == "project.new"));
    assert!(all_schema.iter().any(|(id, ..)| *id == "view.board"), "完整命令表仍供模式/文档测试检查");
    // 产品简化批三：人物与设定、收藏/保存的搜索、大纲都不再有命令面板入口（连全量表也没有）。
    for gone in ["view.mentions", "view.favorites", "view.saved_searches", "view.outline", "ui.favorite", "project.favorite", "ui.focus", "view.inspector", "view.collection"] {
        assert!(!all_schema.iter().any(|(id, ..)| *id == gone), "已撤功能不该留在命令表：{gone}");
    }
    assert!(!shortcuts::ALL.iter().any(|s| s.id == "view.mentions" || s.keys == "Ctrl+Shift+M"), "Ctrl+Shift+M 人物与设定快捷键已撤（Ctrl+M 换档仍保留）");
    assert!(shortcuts::ALL.iter().any(|s| s.id == "view.board" && s.keys == "Ctrl+Shift+O"), "卡片快捷键保留");
    let board_item = all_schema.iter().find(|(id, ..)| *id == "view.board").unwrap();
    assert_eq!((board_item.1, board_item.2), ("卡片", "Corkboard"), "命令面板只留卡片，不再叫卡片与大纲");

    // 真实打开面板逐条搜工程专属名字：候选里一个都不列出；Enter 也不会执行。
    h.chord(ctrl(), Key::K);
    assert!(h.app.palette_open, "Ctrl+K 应打开命令面板");
    for e in PROJECT_ONLY {
        h.app.palette_query = e.pal_zh.to_string();
        h.app.palette_index = 0;
        h.app.palette_armed = true;
        let out = h.idle();
        let pt = painted_text(&out);
        assert!(!pt.contains(e.pal_id), "无工程搜索「{}」不应命中 {}：\n{pt}", e.pal_zh, e.pal_id);
    }
    h.app.palette_query = "版本历史".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    let _ = h.idle();
    h.tap(Key::Enter);
    assert!(!h.app.history_open, "无工程时搜索版本历史按 Enter 不该打开任何面板");
    assert!(h.app.palette_open, "无结果时面板留着等改查询");
    h.tap(Key::Escape);
    let _ = h.idle();
    assert!(!h.app.palette_open);

    // 读屏：没有工程菜单节点、没有顶栏三枚 RadioButton。
    let nodes = collect_a11y(&mut h, 6);
    for menu in ["工程", "Project"] {
        assert!(find_node(&nodes, "MenuItem", menu).is_none(), "无工程 a11y 不该有 {menu} 菜单：{nodes:?}");
    }
    for radio in ["正文视图", "卡片视图", "大纲视图", "Editor view", "Corkboard view", "Outliner view"] {
        assert!(find_node(&nodes, "RadioButton", radio).is_none(), "无工程 a11y 不该有 {radio}：{nodes:?}");
    }

    // 英文文件模式同样只画 File/Edit/View，不画 Project，也不挂英文三态/短标签。
    h.app.lang = Lang::En;
    let out = h.idle();
    let top = title_text(&out, 1280.0).join("|");
    for w in ["File", "Edit", "View"] {
        assert!(top.contains(w), "英文文件模式应保留 {w}：{top}");
    }
    for w in ["Project", "工程", "Editor", "Corkboard", "Outliner", "Write", "Cards", "Outline", "正文", "卡片", "大纲"] {
        assert!(!top.contains(w), "英文文件模式不该画 {w}：{top}");
    }
    assert!(tray_empty(&h.app.view_switch_hits));
}

// ============================================================ 2. 工程模式：工程菜单出现、有效项归位且中英/键位/三入口名字一致；顶栏三态可见可点

#[test]
fn project_mode_menu_items_have_consistent_names_keys_and_two_state_view_switch() {
    let dir = fixture("project-visible");
    let mut h = H::new(1280.0, 800.0);
    h.attach(&dir);
    let out = h.idle();
    let sw = h.app.view_switch_hits.clone();
    assert!(!tray_empty(&sw), "工程模式顶栏两态应真实画出：{sw:?}");
    assert!(sw.tray.width() >= 100.0 && sw.tray.bottom() <= theme::TITLE_BAR_H, "两态托盘应紧凑但仍可点：{sw:?}");
    assert_eq!(sw.outline, Rect::NOTHING, "大纲已撤：不应有 outline 热区");
    let top = title_text(&out, 1280.0).join("|");
    for w in ["Orditex", "文件", "编辑", "视图", "工程", "正文", "卡片"] {
        assert!(top.contains(w), "中文工程模式标题栏缺「{w}」：{top}");
    }
    for banned in ["大纲", "人物与设定", "收藏", "保存的搜索"] {
        assert!(!top.contains(banned), "工程模式标题栏不该再画「{banned}」：{top}");
    }
    let tray_texts = texts_in(&out, sw.tray).join("|");
    for w in ["正文", "卡片"] {
        assert!(tray_texts.contains(w), "顶栏托盘应画出「{w}」：{tray_texts}");
    }
    assert!(!tray_texts.contains("大纲") && !tray_texts.contains("Outline"), "顶栏不再有第三态：{tray_texts}");
    // 人物与设定：菜单、命令面板、快捷键、模态栈里都不存在；Ctrl+Shift+M 不再开面板，也不误触发 Ctrl+M 换档。
    for gone in ["人物与设定", "People & places"] {
        assert!(!menu_items(&h.app, 3).iter().any(|i| i.0.contains(gone)) && !menu_items(&h.app, 2).iter().any(|i| i.0.contains(gone)), "视图/编辑菜单不该有 {gone}");
    }
    assert!(!zh_menu_names(&h.app).iter().any(|n| n.contains("人物与设定") || n.contains("大纲")), "工程菜单不应再有人物与设定/大纲");
    assert!(!palette_ids(&h).iter().any(|id| *id == "view.mentions"), "命令面板不应有人物与设定");
    let mode_before = h.app.render_mode;
    let cmd_shift = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
    h.chord(cmd_shift, Key::M);
    assert!(!h.app.mentions_open, "Ctrl+Shift+M 不应打开人物与设定");
    assert_eq!(h.app.render_mode, mode_before, "已撤的 Ctrl+Shift+M 也不该落进 Ctrl+M 去换显示档位");
    assert!(!h.app.modal_stack().contains(&orditex_gui::app::ModalLayer::Mentions), "Mentions 不再进入模态栈");
    assert!(!orditex_gui::app::ModalLayer::ORDER.contains(&orditex_gui::app::ModalLayer::Mentions), "ORDER 已移除 Mentions");
    let _ = h.settle(2);

    // 三个动作的归位：工程菜单恰好 10 项，顺序即表；视图/编辑只剩通用项。
    let zh_menu = menu_items(&h.app, PROJECT_MENU_SLOT);
    assert_eq!(zh_menu.len(), PROJECT_ONLY.len());
    let view_actions: Vec<MenuAction> = menu_items(&h.app, 3).into_iter().map(|i| i.3).collect();
    let edit_actions: Vec<MenuAction> = menu_items(&h.app, 2).into_iter().map(|i| i.3).collect();
    let pal = palette::visible_items_for_test(&h.app);
    for (i, e) in PROJECT_ONLY.iter().enumerate() {
        let (label, key, cmd, act) = zh_menu[i];
        assert_eq!(label, e.menu_zh, "工程菜单第 {i} 项中文名");
        assert_eq!(act, e.action, "工程菜单第 {i} 项动作");
        assert!(cmd.is_none(), "工程菜单项走各自既有入口方法，不假造 CommandId");
        let want_key = e.shortcut.map(shortcuts::hint).unwrap_or("");
        assert_eq!(key, want_key, "「{}」右侧键位应来自 shortcuts::ALL", e.menu_zh);
        if let Some(sid) = e.shortcut {
            let sc = shortcuts::ALL.iter().find(|s| s.id == sid).unwrap_or_else(|| panic!("shortcuts::ALL 缺 {sid}"));
            assert_eq!(sc.keys, want_key);
        }
        assert!(!view_actions.contains(&e.action) && !edit_actions.contains(&e.action), "工程动作 {:?} 不该还留在编辑/视图", e.action);
        let pit = pal.iter().find(|(id, ..)| *id == e.pal_id).unwrap_or_else(|| panic!("有工程时命令面板缺 {}", e.pal_id));
        assert_eq!(pit.1, e.pal_zh, "palette 中文名应统一为菜单同词根");
        assert_eq!(pit.2, e.pal_en, "palette 英文名应统一为菜单同词根");
        // 三入口名称一致：菜单去掉省略号后的核心词，必须出现在 palette 与快捷键说明里（描述性括号允许）。
        let zh_core = e.menu_zh.trim_end_matches('…');
        let en_core = e.menu_en.trim_end_matches('…');
        assert!(pit.1.starts_with(zh_core), "{} 菜单「{}」vs palette「{}」", e.pal_id, zh_core, pit.1);
        assert!(pit.2.starts_with(en_core), "{} menu「{}」vs palette「{}」", e.pal_id, en_core, pit.2);
        if let Some(sid) = e.shortcut {
            let sc = shortcuts::ALL.iter().find(|s| s.id == sid).unwrap();
            assert!(sc.zh.contains(zh_core), "{} 快捷键中文说明「{}」不含核心名「{}」", sid, sc.zh, zh_core);
            assert!(sc.en.contains(en_core), "{} shortcut en「{}」missing「{}」", sid, sc.en, en_core);
        }
    }
    for keep in [MenuAction::CycleMode, MenuAction::ToggleToolbar, MenuAction::ToggleLineNumbers, MenuAction::ToggleSidebar, MenuAction::Palette, MenuAction::ToggleFullscreen, MenuAction::ToggleTypewriter, MenuAction::ToggleSpell, MenuAction::ToggleTheme] {
        assert!(view_actions.contains(&keep), "有工程时视图仍应保留通用项 {keep:?}");
    }
    for keep in [MenuAction::Undo, MenuAction::Redo, MenuAction::Find, MenuAction::Replace, MenuAction::NormalizeCjk, MenuAction::InsertImage] {
        assert!(edit_actions.contains(&keep), "有工程时编辑仍应保留通用项 {keep:?}");
    }
    assert!(!view_actions.contains(&MenuAction::ToggleFocus), "批 A：专注模式入口已撤除");
    assert!(!menu_items(&h.app, 4).iter().any(|i| i.3 == MenuAction::ShowInspector), "批 A：检查器迁到侧栏右键");

    // 中文 a11y：工程菜单节点 + 顶栏三枚 RadioButton 及选中态。
    let nodes = collect_a11y(&mut h, 6);
    assert!(find_node(&nodes, "MenuItem", "工程").is_some(), "中文工程模式 a11y 缺「工程」菜单：{nodes:?}");
    for (name, sel) in [("正文视图", true), ("卡片视图", false)] {
        let n = find_node(&nodes, "RadioButton", name).unwrap_or_else(|| panic!("中文 a11y 缺顶栏 {name}：{nodes:?}"));
        assert_eq!(n.selected, Some(sel), "{name} 选中态");
    }
    assert!(find_node(&nodes, "RadioButton", "大纲视图").is_none(), "中文 a11y 不该再有大纲视图");

    // 英文工程模式：Project 菜单、菜单 10 项全英文且无中文；顶栏三态全称可见（1280 宽余量足）。
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let top = title_text(&out, 1280.0).join("|");
    for w in ["Orditex", "File", "Edit", "View", "Project"] {
        assert!(top.contains(w), "英文工程模式标题栏缺 {w}：{top}");
    }
    for w in ["Editor", "Corkboard"] {
        assert!(top.contains(w), "英文工程模式顶栏缺两态全称 {w}：{top}");
    }
    assert!(!top.contains("Outliner") && !top.contains("Outline"), "英文顶栏不该再有大纲/短标签：{top}");
    assert!(!has_cjk(&top), "英文工程模式标题栏夹了中文：{top}");
    let en_menu = menu_items(&h.app, PROJECT_MENU_SLOT);
    assert_eq!(en_menu.len(), PROJECT_ONLY.len());
    for (i, e) in PROJECT_ONLY.iter().enumerate() {
        assert_eq!(en_menu[i].0, e.menu_en, "英文工程菜单第 {i} 项");
        assert_eq!(en_menu[i].3, e.action);
        assert!(!has_cjk(en_menu[i].0), "英文菜单项夹中文：{}", en_menu[i].0);
    }
    let nodes = collect_a11y(&mut h, 6);
    assert!(find_node(&nodes, "MenuItem", "Project").is_some(), "英文 a11y 缺 Project 菜单：{nodes:?}");
    for (name, sel) in [("Editor view", true), ("Corkboard view", false)] {
        let n = find_node(&nodes, "RadioButton", name).unwrap_or_else(|| panic!("英文 a11y 缺顶栏 {name}：{nodes:?}"));
        assert_eq!(n.selected, Some(sel), "{name} selected");
        assert!(!has_cjk(name));
    }
    assert!(find_node(&nodes, "RadioButton", "Outliner view").is_none(), "英文 a11y 不该再有大纲视图");
    assert!(!find_node(&nodes, "RadioButton", "Corkboard view").unwrap().name.contains("Outliner"));
    // 返回中文，真点顶栏「卡片」→ 中栏进入 Corkboard；工程菜单仍在。
    h.app.lang = Lang::Zh;
    let _ = h.settle(3);
    let sw = h.app.view_switch_hits.clone();
    let _ = h.fresh_click_at(sw.cards.center());
    let _ = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    assert!(h.app.board_open && h.app.project.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
// ============================================================ 3. 工程菜单有效项逐一点击：每一项都打开自己真正的面板 / 动作

#[test]
fn every_project_menu_item_clicks_and_reaches_its_real_action() {
    let dir = fixture("click-all");
    let mut h = H::new(1280.0, 800.0);
    h.attach(&dir);
    for e in PROJECT_ONLY {
        assert!(h.app.menu_open.is_none());
        h.click_menu_item(PROJECT_MENU_SLOT, e.menu_zh);
        let _ = h.settle(2);
        match e.action {
            MenuAction::ProjectSearch => {
                assert!(h.app.project_open, "在工程中查找… 应打开工程搜索");
                h.app.project_open = false;
                h.app.project_focus_pending = false;
            }
            MenuAction::ShowReplace => {
                assert!(h.app.replace_open, "项目内替换… 应打开替换面板");
                h.app.replace_open = false;
            }
            MenuAction::ShowHistory => {
                assert!(h.app.history_open, "版本历史… 应打开版本历史");
                h.app.history_open = false;
            }
            MenuAction::ShowTimeline => {
                assert!(h.app.timeline_open, "快照时间轴… 应打开时间轴");
                h.app.timeline_open = false;
            }
            MenuAction::CreateSnapshot => {
                let feedback: String = h.app.toasts.iter().map(|t| t.text.clone()).chain(h.app.last_error.clone()).collect::<Vec<_>>().join(" | ");
                assert!(!feedback.is_empty() && (feedback.contains("快照") || feedback.contains("尚未保存") || feedback.to_lowercase().contains("save")), "为当前文件建立快照应给出结果反馈: {feedback:?}");
                h.app.last_error = None;
            }
            MenuAction::ShowTrash => panic!("UX-M03：已撤除的回收站不能作为可点击工程菜单项重新出现"),
            MenuAction::ShowInspector => {
                assert!(h.app.inspector_open, "检查器… 应打开检查器");
                h.app.inspector_open = false;
            }
            MenuAction::ShowStats => {
                assert!(h.app.stats_open, "写作统计… 应打开写作统计");
                h.app.stats_open = false;
            }
            MenuAction::ShowBoard => {
                assert!(h.app.board_open && h.app.main_view() == MainView::Corkboard, "卡片 应切到中栏卡片墙");
                assert_eq!(h.app.board.view, orditex_gui::ui::corkboard::BoardView::Corkboard, "只可能是卡片墙，不再有大纲");
                h.app.board_close();
            }
            MenuAction::ShowHealth => {
                assert!(h.app.health_open, "工程体检 / 备份… 应打开体检面板");
                h.wait_health_job();
                h.app.health_open = false;
            }
            other => panic!("unexpected project action {other:?}"),
        }
        assert!(h.app.menu_open.is_none(), "点完工程菜单项应收起：{}", e.menu_zh);
        let _ = h.settle(3);
    }
    // 全部点过之后仍是同一个工程、没有弹错误；顶栏三态仍可点回正文。
    assert!(h.app.project.is_some() && !h.app.board_open && h.app.main_view() == MainView::Editor);
    assert!(h.app.last_error.is_none(), "正常点击工程菜单不应报错：{:?}", h.app.last_error);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. 工程切走/关闭：顶栏三态与工程菜单立即隐藏；换一个工程又出现

#[test]
fn closing_or_switching_project_hides_then_restores_project_only_entries() {
    let a = fixture("switch-a");
    let b = fixture("switch-b");
    let mut h = H::new(1280.0, 800.0);
    h.attach(&a);
    let out = h.idle();
    assert!(!tray_empty(&h.app.view_switch_hits));
    let top = title_text(&out, 1280.0).join("|");
    assert!(top.contains("工程") && top.contains("正文"), "工程 A：{top}");
    assert_eq!(menu_items(&h.app, PROJECT_MENU_SLOT).len(), PROJECT_ONLY.len());
    assert!(palette_ids(&h).contains(&"view.history"));

    // 打开着工程菜单时工程被关闭：菜单收起，三态命中清空，标题栏不再画工程/三态。
    h.app.menu_open = Some(PROJECT_MENU_SLOT);
    h.app.menu_opened_at = h.t;
    let _ = h.idle();
    assert_eq!(h.app.menu_open, Some(PROJECT_MENU_SLOT), "夹具：工程菜单确实开着");
    h.app.project = None;
    let out = h.idle();
    assert!(h.app.menu_open.is_none(), "工程关闭后残留工程菜单应收起");
    assert!(tray_empty(&h.app.view_switch_hits), "工程关闭后顶栏三态命中必须全空：{:?}", h.app.view_switch_hits);
    let top = title_text(&out, 1280.0).join("|");
    for w in ["工程", "Project", "正文", "卡片", "大纲", "Editor", "Corkboard", "Outliner"] {
        assert!(!top.contains(w), "工程关闭后标题栏不该画 {w}：{top}");
    }
    assert!(menu_items(&h.app, PROJECT_MENU_SLOT).is_empty());
    let ids = palette_ids(&h);
    for e in PROJECT_ONLY {
        assert!(!ids.contains(&e.pal_id), "工程关闭后 palette 不该有 {}", e.pal_id);
    }
    assert!(ids.contains(&"project.new"), "无工程仍可新建工程");

    // 换开工程 B：菜单/三态/作用域重新出现，选中的是 B 的工程。
    h.attach(&b);
    let out = h.idle();
    assert!(!tray_empty(&h.app.view_switch_hits), "工程 B 打开后三态应恢复");
    let top = title_text(&out, 1280.0).join("|");
    assert!(top.contains("工程") && top.contains("正文"), "工程 B：{top}");
    assert_eq!(menu_items(&h.app, PROJECT_MENU_SLOT).len(), PROJECT_ONLY.len());
    assert!(palette_ids(&h).contains(&"view.board"));
    assert_eq!(h.app.project.as_ref().unwrap().root(), b.as_path());
    // 顶栏两态在 B 上真实可点：卡片 → 中栏卡片墙；没有 outline 热区、大纲不可进入/无绘制。
    let sw = h.app.view_switch_hits.clone();
    assert_eq!(sw.outline, Rect::NOTHING, "顶栏不再有 outline 热区");
    let _ = h.fresh_click_at(sw.cards.center());
    let _ = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    assert!(h.app.board_open);
    let out = h.settle(2);
    let btxt = painted_text(&out);
    assert!(!btxt.contains("大纲") && !btxt.contains("Outliner") && !btxt.contains("状态"), "卡片视图不再画大纲子页签/状态装饰：\n{btxt}");
    assert_eq!(h.app.board.hits.tab_outline, Rect::NOTHING, "旧大纲子页签热区必须为空");
    // 只保留两态：点顶栏「正文」回编辑器；强行调用兼容枚举 Outliner 也只落卡片墙，不绘制大纲。
    let sw = h.app.view_switch_hits.clone();
    let _ = h.fresh_click_at(sw.editor.center());
    let _ = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert!(!h.app.board_open);
    h.app.main_view_set(MainView::Outliner);
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "Outliner 只是兼容枚举，不成为可到达视图");
    assert_eq!(h.app.board.view, orditex_gui::ui::corkboard::BoardView::Corkboard);
    let _ = h.settle(2);
    assert!(h.app.board.hits.rows.is_empty(), "不再绘制大纲行");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

// ============================================================ 5. 批 A：新建工程入口→原生文件夹选择器（后台 rfd，经同 poll 结果注入）；旧自绘 L4 不再由产品入口打开

#[test]
fn new_project_entry_sits_atop_file_menu_and_creates_a_binder_project_from_file_mode() {
    
    let base = root("new-via-menu");
    let loc = base.join("documents-like");
    std::fs::create_dir_all(&loc).unwrap();
    let mut h = H::new(1280.0, 800.0);
    assert!(h.app.project.is_none());
    // 文件菜单：新建工程…居首，紧接「打开工程…」，再是原「新建」。
    let file = menu_items(&h.app, 1);
    assert_eq!(file[0].0, "新建工程…", "文件菜单顶部应是新建工程：{:?}", file.iter().map(|i| i.0).collect::<Vec<_>>());
    assert_eq!(file[0].3, MenuAction::NewProject);
    assert_eq!(file[1].0, "打开工程…");
    assert_eq!(file[1].3, MenuAction::OpenProject);
    assert_eq!(file[2].0, "新建", "原新建文本文件仍在且紧随其后");
    let schema = palette::all_items_for_test();
    let pit = schema.iter().find(|(id, ..)| *id == "project.new").expect("palette 缺 project.new");
    assert_eq!((pit.1, pit.2), ("新建工程", "New project"));
    let op = schema.iter().find(|(id, ..)| *id == "project.open").expect("palette 缺 project.open");
    assert_eq!((op.1, op.2), ("打开工程…", "Open project…"));
    let ids = palette_ids(&h);
    assert!(ids.contains(&"project.new") && ids.contains(&"project.open"), "文件模式命令面板应有新建/打开工程：{ids:?}");
    h.app.lang = Lang::En;
    assert_eq!(menu_items(&h.app, 1)[0].0, "New project…");
    assert_eq!(menu_items(&h.app, 1)[1].0, "Open project…");
    assert_eq!(menu_items(&h.app, 1)[1].3, MenuAction::OpenProject);
    assert_eq!(palette::all_items_for_test().iter().find(|(id, ..)| *id == "project.open").unwrap().2, "Open project…");
    h.app.lang = Lang::Zh;
    let target = loc.join("未命名工程.orditex");
    // r2：菜单「新建工程…」直接打开单层自绘 L4，不先调原生；把父目录设为临时 loc 后点主按钮创建。
    h.click_menu_item(1, "新建工程…");
    let _ = h.settle(4);
    assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "菜单新建应打开精致自绘 L4，提交前零创建");
    assert!(h.app.native_dialog_test.is_none(), "产品入口不得先调原生父目录选择");
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "未命名工程.orditex".into();
    h.app.new_project_dlg.auto_suggested = None; h.app.new_project_dlg.notice = None;
    let _ = h.settle(3);
    let create = h.app.new_project_dlg.hits.create;
    assert!(create.width() > 0.0 && h.app.new_project_dlg.can_submit);
    let _ = h.click_at(create.center());
    let _ = h.settle(5);
    assert!(!h.app.new_project_dlg.open, "成功提交后 L4 关闭");
    assert!(h.app.last_error.is_none(), "新建工程不该报错：{:?}", h.app.last_error);
    assert!(h.app.pending_dialog.is_none());
    let p = h.app.project.as_ref().expect("点主按钮后应创建工程");
    assert_eq!(p.root(), target.as_path());
    assert_eq!(p.manifest().title, "未命名工程", "默认工程标题");
    assert_eq!(h.app.sidebar.mode(), Mode::Binder, "建完应切到工程 Binder");
    assert!(h.app.sidebar_open, "新建后 Binder 默认展开");
    assert!(target.join(".orditex").join("project.json").is_file(), "manifest 应真实落盘");
    assert_eq!(Project::open(&target).unwrap().manifest().title, "未命名工程", "重开工程标题仍正确");
    assert!(!h.app.doc().show_welcome && { use orditex_core::TextBuffer; h.app.doc().buffer.len_bytes() == 0 }, "给可写空白稿，L4 已关闭");
    let out = h.settle(2);
    assert!(!tray_empty(&h.app.view_switch_hits), "新建工程成功后顶栏工作视图立即出现");
    let top = title_text(&out, 1280.0).join("|");
    assert!(top.contains("工程") && top.contains("正文"), "新建工程后的标题栏：{top}");
    assert_eq!(menu_items(&h.app, PROJECT_MENU_SLOT).len(), PROJECT_ONLY.len());
    assert_eq!(menu_items(&h.app, 1)[0].3, MenuAction::NewProject);
    let ids = palette_ids(&h);
    assert!(ids.contains(&"project.new") && ids.contains(&"view.board"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn palette_project_new_works_in_file_mode_and_reopens_existing_manifest_without_overwriting() {
    let base = root("new-via-palette");
    let loc = base.join("documents-like");
    std::fs::create_dir_all(&loc).unwrap();
    let mut h = H::new(1280.0, 800.0);
    assert!(h.app.project.is_none());
    let target = loc.join("未命名工程.orditex");
    h.chord(ctrl(), Key::K);
    assert!(h.app.palette_open);
    h.type_text("新建工程");
    let out = h.idle();
    assert!(painted_text(&out).contains("project.new"), "命令面板应列出 project.new：\n{}", painted_text(&out));
    h.tap(Key::Enter);
    let _ = h.settle(4);
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    assert!(h.app.new_project_dlg.open && h.app.project.is_none(), "project.new 打开自绘 L4，提交前不创建");
    assert!(h.app.native_dialog_test.is_none(), "不再先调原生父目录选择");
    h.app.new_project_dlg.location = loc.to_string_lossy().into_owned();
    h.app.new_project_dlg.name = "未命名工程.orditex".into();
    h.app.new_project_dlg.auto_suggested = None; h.app.new_project_dlg.notice = None;
    let _ = h.settle(3);
    assert!(h.app.new_project_dlg.can_submit);
    let _ = h.tap(Key::Enter);
    let _ = h.settle(5);
    assert!(!h.app.new_project_dlg.open, "{:?}", h.app.last_error);
    assert!(h.app.last_error.is_none(), "{:?}", h.app.last_error);
    let p = h.app.project.as_ref().expect("palette project.new 经 L4 Enter 提交后应创建工程");
    assert_eq!(p.root(), target.as_path());
    assert_eq!(p.manifest().title, "未命名工程");
    assert_eq!(h.app.sidebar.mode(), Mode::Binder);
    assert!(target.join(".orditex").join("project.json").is_file());
    assert!(!tray_empty(&h.app.view_switch_hits), "建成功后顶栏出现");
    assert_eq!(menu_items(&h.app, PROJECT_MENU_SLOT).len(), PROJECT_ONLY.len());

    // r2：L4 内输入已有工程根当父目录 → 实时内联错误、主按钮禁用、零改动（不再等到提交才撞回）。
    let existing = loc.join("Existing Novel.orditex");
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::write(existing.join("旧稿.md"), "# 旧稿\n\n原有内容\n").unwrap();
    let _seed = Project::create(&existing, "已有标题").unwrap();
    let manifest_path = existing.join(".orditex").join("project.json");
    let manifest_before = std::fs::read(&manifest_path).unwrap();
    let mut h2 = H::new(1280.0, 800.0);
    h2.chord(ctrl(), Key::K);
    h2.type_text("新建工程");
    h2.tap(Key::Enter);
    let _ = h2.settle(4);
    assert!(h2.app.new_project_dlg.open && !h2.app.palette_open);
    h2.app.new_project_dlg.location = existing.to_string_lossy().into_owned();
    h2.app.new_project_dlg.name = "未命名工程.orditex".into();
    let out2 = h2.settle(3);
    assert!(h2.app.project.is_none(), "已有 manifest 不得暗地打开/覆盖");
    let st = &h2.app.new_project_dlg;
    assert!(!st.can_submit && st.target.is_none(), "工程内父目录主按钮必须禁用");
    let er = st.error.clone().unwrap_or_default();
    assert!(er.contains("位于工程") && er.contains("请选择工程外的文件夹"), "应实时内联报位置在工程内部：{er:?}");
    assert!(painted_text(&out2).contains("位于工程"), "内联错误应真实可见");
    let create = st.hits.create;
    let _ = h2.click_at(create.center()); let _ = h2.settle(3);
    assert!(h2.app.project.is_none() && h2.app.new_project_dlg.open, "禁用主按钮点击/提交不创建且 L4 保留");
    assert_eq!(std::fs::read(&manifest_path).unwrap(), manifest_before, "不改已有 manifest 任何字节");
    assert_eq!(std::fs::read_to_string(existing.join("旧稿.md")).unwrap(), "# 旧稿\n\n原有内容\n");
    let _ = std::fs::remove_dir_all(&base);
}
