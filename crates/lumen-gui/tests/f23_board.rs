//! F-23 GUI 验收：卡片墙（Corkboard）+ 大纲表（Outliner）——无头驱动 `LumenApp::ui`。
//!
//! 真造工程、真走存储层（`Project::create` / `set_meta` / `save` / `Project::open` 读回），
//! 再用合成事件点菜单 / 命令面板 / 快捷键 / 页签 / 卡片 / 行 / 按钮、发指针拖拽与滚轮：
//! 1. 入口：视图菜单「卡片与大纲…」、命令面板 `view.board`、Ctrl+Shift+O 三处可达；
//! 2. 卡片墙：Binder 顺序、manifest 摘要优先 / 正文回退、批校记号三态、字数与卷名；
//! 3. 大纲：四列（标题/字数/状态/修改时间）、点击在后台打开、双击 / Enter / 主按钮收起面板落到正文；
//! 4. 重排：卡片拖拽（Pointer 按下-移动-释放）+ 前移/后移/撤销按钮 + Alt+↑↓ 都只在同一父级内生效，
//!    写回 `.lumen/project.json`（`Project::open` 读回验证）、正文逐字节不变、侧栏 Binder 跟着变；
//!    跨文件夹拖拽 / 缺失文件不生效并就地提示；
//! 5. 大工程虚拟化：220 篇的大纲只画可见的十几行，滚轮滚到底看到并打开最后一篇；
//! 6. 空态（非工程 / 空工程 / 全归档 / 全缺失）中英齐全；a11y 角色与名字；英文界面不夹中文。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::layout::{DocStatus, ManifestNode, NodeKind};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::{Document, LumenApp};
use lumen_gui::i18n::Lang;
use lumen_gui::shortcuts;
use lumen_gui::sidebar::Mode;
use lumen_gui::theme;
use lumen_gui::ui::corkboard::{BoardTarget, BoardView, DropSide, MainView};
use lumen_gui::ui::palette;
use lumen_gui::ui::titlebar::{menu_items, MenuAction};
use lumen_store::{count_words, MetaPatch, Project};

const DT: f64 = 1.0 / 60.0;

static TMP_SEQ: Mutex<u64> = Mutex::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = {
        let mut g = TMP_SEQ.lock().unwrap_or_else(|e| e.into_inner());
        *g += 1;
        *g
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("lumen-f23board-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &Path) {
    // 只读 manifest 的用例可能把文件设成只读：清场前先恢复可写
    let m = dir.join(".lumen").join("project.json");
    if m.exists() {
        if let Ok(md) = std::fs::metadata(&m) {
            let mut p = md.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = std::fs::set_permissions(&m, p);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn write_file(dir: &Path, rel: &str, text: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, text).unwrap();
}

fn read_bytes(dir: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap()
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{3000}'..='\u{303f}').contains(&c)
            || ('\u{ff00}'..='\u{ffef}').contains(&c)
    })
}

fn manifest_text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".lumen").join("project.json")).unwrap()
}

// ============================================================ 夹具

const CH1: &str = "# 第一章\n\n雨夜，海风很咸。她推开门。\n";
const CH2: &str = "# 第二章\n\n潮水退了，沙滩上留下贝壳。\n";
const CH3: &str = "# 第三章\n\n天亮了。\n";
const CH4: &str = "# 第四章\n\n风从北面来。\n";
const COVER: &str = "# 封面\n\n一本关于雨夜的书。\n";
const SYNOPSIS_1: &str = "作者手写的摘要：雨夜来客。";

/// 五篇稿子：第一卷三章、第二卷一章、根级封面。三态 + 未设状态齐全，manifest 摘要与正文回退各占一半。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "第一卷/第一章.md", CH1);
    write_file(&dir, "第一卷/第二章.md", CH2);
    write_file(&dir, "第一卷/第三章.md", CH3);
    write_file(&dir, "第二卷/第四章.md", CH4);
    write_file(&dir, "封面.md", COVER);
    let mut project = Project::create(&dir, "F-23").unwrap();
    project
        .set_meta("第一卷/第一章.md", &MetaPatch::new().synopsis(SYNOPSIS_1).status(DocStatus::Final))
        .unwrap();
    project
        .set_meta("第一卷/第二章.md", &MetaPatch::new().status(DocStatus::Revising))
        .unwrap();
    project
        .set_meta("第一卷/第三章.md", &MetaPatch::new().status(DocStatus::Draft))
        .unwrap();
    // 夹具把「第一卷」的 manifest 顺序摆成 第一 / 第二 / 第三 章（扫描默认按路径码点排，会把三排到二前面）
    {
        let rank = |path: &str| match path {
            "第一卷/第一章.md" => 0,
            "第一卷/第二章.md" => 1,
            "第一卷/第三章.md" => 2,
            _ => 3,
        };
        for n in project.manifest_mut().roots.iter_mut() {
            if n.path == "第一卷" {
                n.children.sort_by_key(|c| rank(&c.path));
            }
        }
    }
    project.save().unwrap();
    (dir, project)
}

fn ascii_fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "Part One/Chapter One.md", "# Chapter One\n\nRain on the window. She opens the door.\n");
    write_file(&dir, "Part One/Chapter Two.md", "# Chapter Two\n\nThe tide went out and left shells on the sand.\n");
    write_file(&dir, "Part Two/Chapter Three.md", "# Chapter Three\n\nMorning came quietly.\n");
    write_file(&dir, "Cover.md", "# Cover\n\nA short book about rain.\n");
    let mut project = Project::create(&dir, "F23 EN").unwrap();
    project
        .set_meta("Part One/Chapter One.md", &MetaPatch::new().synopsis("A handwritten note about the visitor.").status(DocStatus::Final))
        .unwrap();
    project
        .set_meta("Part One/Chapter Two.md", &MetaPatch::new().status(DocStatus::Revising))
        .unwrap();
    project.save().unwrap();
    (dir, project)
}

/// 220 篇根级文档的大工程（只有 ASCII 文件名；标题/正文带编号方便断言）。
fn big_project(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    for i in 1..=220 {
        let rel = format!("doc-{i:03}.md");
        let body = format!("# doc-{i:03}\n\nMARKER-{i:03} 这一章的正文只有一句话，用来数字数。\n");
        write_file(&dir, &rel, &body);
    }
    let project = Project::create(&dir, "F-23 Big").unwrap();
    (dir, project)
}

fn order_in(dir: &Path, parent: &str) -> Vec<String> {
    let p = Project::open(dir).unwrap();
    let nodes: &[ManifestNode] = if parent.is_empty() {
        &p.manifest().roots
    } else {
        &p.node(parent).unwrap_or_else(|| panic!("manifest 里没有父节点 {parent}")).children
    };
    nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Doc && !n.meta.archived)
        .map(|n| n.path.clone())
        .collect()
}

fn root_order(dir: &Path) -> Vec<String> {
    order_in(dir, "")
}

// ============================================================ 帧驱动 harness（照 f22 / f24 / f29 的写法）

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

fn alt() -> Modifiers {
    Modifiers { alt: true, ..Modifiers::NONE }
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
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

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn hover_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        self.idle()
    }

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.hover_at(p);
        let _ = self.frame(vec![self.button(p, true)]);
        let out = self.frame(vec![self.button(p, false)]);
        self.settle(2);
        out
    }

    /// 隔开 0.33s 再单击：避免前一次点别处（比如页签）被 egui 连成双击
    fn fresh_click_at(&mut self, p: Pos2) -> FullOutput {
        self.settle(20);
        self.click_at(p)
    }

    fn fresh_double_click_at(&mut self, p: Pos2) -> FullOutput {
        self.settle(20);
        self.double_click_at(p)
    }

    /// 两次真实时序的点击（间隔 5 帧 ≈ 0.083s，在 egui 双击阈值内）
    fn double_click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.click_at(p);
        let _ = self.hover_at(p);
        let _ = self.frame(vec![self.button(p, true)]);
        let _ = self.frame(vec![self.button(p, false)]);
        self.settle(3)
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

    fn panel_rect(&self) -> Rect {
        self.app.board.hits.panel
    }
}

/// 工程装进 app（Binder 模式、展开用到的卷）。
fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    for f in ["第一卷", "第二卷", "Part One", "Part Two"] {
        h.app.sidebar.expanded.insert(f.to_string());
    }
    h.app.sidebar.invalidate();
    h.idle();
}

fn open_doc(h: &mut H, dir: &Path, rel: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let doc = Document::from_path(abs).expect("打开文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.settle(2);
}

fn active_file(h: &H) -> Option<String> {
    let d = h.app.docs.get(h.app.active)?;
    let p = d.path.as_ref()?;
    Some(p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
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

fn panel_text(h: &H, out: &FullOutput) -> String {
    texts_in(out, h.panel_rect()).join("\n")
}

fn toast_texts(h: &H) -> Vec<String> {
    h.app.toasts.iter().map(|t| t.text.clone()).collect()
}

/// 画了多少块填充色恰为 accent 的小色块（书签条 / 插入指示条），且与 `area` 相交。
fn accent_blocks_in(out: &FullOutput, area: Rect) -> usize {
    fn walk(shape: &egui::Shape, area: Rect, n: &mut usize) {
        match shape {
            egui::Shape::Rect(r) => {
                if r.fill == theme::accent() && r.rect.intersects(area) {
                    *n += 1;
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, n);
                }
            }
            _ => {}
        }
    }
    let mut n = 0;
    for cs in &out.shapes {
        walk(&cs.shape, area, &mut n);
    }
    n
}

fn card_rect(h: &H, rel: &str) -> Rect {
    h.app.board.hits.card_of(rel).unwrap_or_else(|| {
        panic!("卡片墙里没画出 {rel}（画了：{:?}）", h.app.board.hits.cards.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>())
    })
}

fn row_rect(h: &H, rel: &str) -> Rect {
    h.app.board.hits.row_of(rel).unwrap_or_else(|| {
        panic!("大纲里没画出 {rel}（画了：{:?}）", h.app.board.hits.rows.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>())
    })
}

// ============================================================ 冒烟：打开面板就能画出来

#[test]
fn smoke_board_opens_and_paints_cards() {
    let (dir, project) = fixture("smoke");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let hit = h.app.board.hits.clone();
    assert!(hit.panel.width() > 900.0, "panel={:?}", hit.panel);
    assert_eq!(hit.cards.len(), 5, "五篇稿子都应画出：{:?}", hit.cards.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "卡片", "大纲", "第一章", "第二章", "第三章", SYNOPSIS_1, "潮水退了，沙滩上留下贝壳。", "前移", "后移", "撤销", "打开文档"] {
        assert!(txt.contains(want), "卡片墙缺「{want}」：\n{txt}");
    }
    let d1 = h.app.board.docs.iter().find(|d| d.rel == "第一卷/第一章.md").unwrap();
    assert_eq!(d1.status, Some(DocStatus::Final));
    assert!(!d1.synopsis_from_body);
    assert_eq!(d1.synopsis, SYNOPSIS_1);
    assert_eq!(d1.words, count_words(CH1));
    assert!(d1.words_measured);
    assert_eq!(d1.volume, "第一卷");
    let d2 = h.app.board.docs.iter().find(|d| d.rel == "第一卷/第二章.md").unwrap();
    assert!(d2.synopsis_from_body);
    assert_eq!(d2.synopsis, "潮水退了，沙滩上留下贝壳。");
    assert!(!d2.synopsis.contains("第二章"), "回退摘要不该重复标题：{}", d2.synopsis);
    assert_eq!(h.app.board.grid_cols, 4);
    rm(&dir);
}


// ============================================================ 入口：视图菜单 / 命令面板 / Ctrl+Shift+O

#[test]
fn board_entry_is_reachable_from_menu_palette_and_shortcut() {
    let mut app = LumenApp::new_for_test();
    // 工程专属：无工程时视图菜单没有卡片与大纲、没有工程菜单、palette 作用域也搜不到。
    let (menu_dir, menu_project) = fixture("p3c-entry-menu");
    assert!(!menu_items(&app, 3).iter().any(|(l, _, _, _)| l.contains("卡片与大纲")), "无工程时视图菜单不该有卡片与大纲");
    assert!(menu_items(&app, 4).is_empty());
    assert!(!palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.board"));
    app.project = Some(menu_project);
    let view = menu_items(&app, 4);
    let item = view
        .iter()
        .find(|(l, _, _, _)| l.contains("卡片与大纲"))
        .unwrap_or_else(|| panic!("工程菜单缺卡片与大纲：{:?}", view.iter().map(|i| i.0).collect::<Vec<_>>()));
    assert_eq!(item.0, "卡片与大纲…");
    assert_eq!(item.1, "Ctrl+Shift+O", "菜单右侧应显示真实键位");
    assert!(item.2.is_none());
    assert!(item.3 == MenuAction::ShowBoard, "菜单项应派发 ShowBoard");
    // 插入没挤掉邻居
    for keep in ["版本历史", "回收站", "检查器", "连续预览", "人物与设定", "写作统计"] {
        assert!(view.iter().any(|(l, _, _, _)| l.contains(keep)), "视图菜单少了「{keep}」");
    }
    app.lang = Lang::En;
    let en_view: Vec<String> = menu_items(&app, 4).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(en_view.iter().any(|l| l == "Corkboard & Outliner…"), "英文工程菜单缺条目：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = palette::all_items_for_test();
    let pit = pal.iter().find(|(id, _, _)| *id == "view.board").expect("命令面板缺 view.board");
    assert_eq!(pit.1, "卡片与大纲");
    assert_eq!(pit.2, "Corkboard & Outliner");
    assert!(!has_cjk(pit.2), "命令面板英文名夹了中文");
    for keep in ["view.history", "view.trash", "view.inspector", "view.collection", "view.stats", "view.mentions"] {
        assert!(pal.iter().any(|(id, _, _)| *id == keep), "命令面板原有条目 {keep} 还在");
    }
    let sc = shortcuts::ALL.iter().find(|s| s.id == "view.board").expect("shortcuts::ALL 缺 view.board");
    assert_eq!(sc.keys, "Ctrl+Shift+O");
    assert_eq!(shortcuts::hint("view.board"), "Ctrl+Shift+O");
    assert!(!sc.zh.is_empty() && !sc.en.is_empty());
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");
    assert_eq!(shortcuts::hint("view.collection"), "Ctrl+Shift+P", "原有键位没被改");
    assert_eq!(shortcuts::hint("view.inspector"), "Ctrl+Shift+I", "原有键位没被改");
    // 键位不重复（Ctrl+Shift+O 是新的，不和别的条目撞）
    let same: Vec<&str> = shortcuts::ALL.iter().filter(|s| s.keys == "Ctrl+Shift+O").map(|s| s.id).collect();
    assert_eq!(same, vec!["view.board"], "Ctrl+Shift+O 被别的动作占了");

    // ---- 快捷键真按：没有工程也能打开，看到下一步提示；再按一次收起 ----
    let mut h = H::new(1280.0, 800.0);
    h.key_chord(ctrl_shift(), Key::O);
    assert!(h.app.board_open, "Ctrl+Shift+O 应打开卡片与大纲");
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("卡片与大纲") && txt.contains("只在工程里可用"), "{txt}");
    assert!(txt.contains("打开文件夹"), "空态要给下一步：{txt}");
    assert!(h.panel_rect().width() > 0.0, "面板应真的画出来");
    assert!(!h.app.palette_open && !h.app.find_open && !h.app.history_open && !h.app.inspector_open, "不该顺带打开别的浮层");
    assert_eq!(h.app.docs.len(), 1, "Ctrl+Shift+O 不该当成 Ctrl+O 打开文件对话框");
    assert!(h.app.pending_dialog.is_none(), "Ctrl+Shift+O 不该触发打开文件对话框");
    h.key_chord(ctrl_shift(), Key::O);
    assert!(!h.app.board_open, "再按一次 Ctrl+Shift+O 应收起");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("卡片与大纲"), "关闭后不再画面板");

    // ---- 无工程：命令面板搜不到卡片与大纲，Enter 不命中（文件模式不做工程板式）----
    h.app.lang = Lang::Zh;
    h.app.palette_open = true;
    h.app.palette_query = "卡片与大纲".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.idle();
    assert!(!h.app.board_open, "无工程时命令面板不该命中卡片与大纲");
    assert!(h.app.palette_open, "无结果时命令面板留着");
    h.tap(Key::Escape);
    h.idle();

    // ---- 打开工程后：命令面板真执行：搜「卡片与大纲」→ Enter → 面板打开、命令面板收起 ----
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.app.sidebar.mode = Some(Mode::Binder);
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "卡片与大纲".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.board_open, "有工程时命令面板里执行「卡片与大纲」应打开面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    let out = h.settle(4);
    assert!(painted_text(&out).contains("卡片与大纲"), "从命令面板打开后应画出面板");
    h.tap(Key::Escape);
    assert!(!h.app.board_open, "Esc 应回正文");

    // ---- 真点工程菜单里的「卡片与大纲…」----
    h.app.menu_open = Some(4);
    h.app.menu_opened_at = h.t;
    h.idle();
    let menu_rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::new(("menu_area", 4usize))))
        .expect("工程菜单没画出来");
    let labels = menu_items(&h.app, 4);
    let idx = labels.iter().position(|(l, _, _, _)| *l == "卡片与大纲…").expect("菜单里没有卡片与大纲");
    let n = labels.len() as f32;
    let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
    let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    assert!(menu_rect.contains(p), "算出来的菜单项位置 {p:?} 不在菜单 {menu_rect:?} 里");
    h.click_at(p);
    h.settle(3);
    assert!(h.app.board_open, "点工程菜单的「卡片与大纲…」应打开面板");
    assert!(h.app.menu_open.is_none(), "点完菜单项应收起菜单");
    assert!(h.panel_rect().width() > 0.0);
    h.tap(Key::Escape);
    assert!(!h.app.board_open);
    rm(&menu_dir);
}

// ============================================================ 空态：非工程 / 空工程 / 全归档 / 全缺失（中英）

#[test]
fn board_empty_states_speak_both_languages_and_give_next_steps() {
    // ---- 非工程（英文）----
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    h.app.board_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["Corkboard & Outliner", "only work inside a project", "Open or create a project"] {
        assert!(txt.contains(want), "英文非工程空态缺「{want}」：{txt}");
    }
    assert!(!has_cjk(&txt), "英文非工程空态夹了中文：{txt}");
    assert!(h.app.board.hits.tab_cards == Rect::NOTHING && h.app.board.hits.open == Rect::NOTHING, "非工程不该给空表单 / 按钮");
    h.tap(Key::Escape);
    assert!(!h.app.board_open);

    // ---- 空工程（没有文档）----
    let dir = tmpdir("empty");
    let project = Project::create(&dir, "Empty").unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "还没有文档", "Binder"] {
        assert!(txt.contains(want), "中文空工程空态缺「{want}」：{txt}");
    }
    assert!(!txt.contains("打开文档"), "空工程不该出现主按钮：{txt}");
    assert!(h.app.board.hits.cards.is_empty() && h.app.board.hits.rows.is_empty());
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["Corkboard & Outliner", "No documents yet", "Binder"] {
        assert!(txt.contains(want), "英文空工程空态缺「{want}」：{txt}");
    }
    assert!(!has_cjk(&txt), "英文空工程空态夹了中文：{txt}");
    h.tap(Key::Escape);
    rm(&dir);

    // ---- 全归档：一句「都已归档」+ 怎么还原 ----
    let dir = tmpdir("allarch");
    write_file(&dir, "a.md", "# A\n\nfirst\n");
    write_file(&dir, "b.md", "# B\n\nsecond\n");
    let mut project = Project::create(&dir, "Arch").unwrap();
    project.archive("a.md").unwrap();
    project.archive("b.md").unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "稿子都已归档", "还原到原位置"] {
        assert!(txt.contains(want), "中文全归档空态缺「{want}」：{txt}");
    }
    assert!(h.app.board.docs.is_empty(), "归档稿不进卡片墙");
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["Corkboard & Outliner", "All documents are archived", "Restore one"] {
        assert!(txt.contains(want), "英文全归档空态缺「{want}」：{txt}");
    }
    assert!(!has_cjk(&txt), "英文全归档空态夹了中文：{txt}");
    h.tap(Key::Escape);
    rm(&dir);

    // ---- 全缺失：卡片还在（灰显标「缺失」）+ 一条说明为什么、下一步做什么 ----
    let dir = tmpdir("allmiss");
    write_file(&dir, "Lost A.md", "# Lost A\n\nfirst\n");
    write_file(&dir, "Lost B.md", "# Lost B\n\nsecond\n");
    let mut project = Project::create(&dir, "Missing").unwrap();
    project.save().unwrap();
    std::fs::remove_file(dir.join("Lost A.md")).unwrap();
    std::fs::remove_file(dir.join("Lost B.md")).unwrap();
    let project = Project::open(&dir).unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "Lost A", "Lost B", "缺失", "都不在磁盘上了", "重新切回卡片或大纲视图"] {
        assert!(txt.contains(want), "中文全缺失说明缺「{want}」：{txt}");
    }
    assert_eq!(h.app.board.docs.len(), 2);
    assert!(h.app.board.docs.iter().all(|d| !d.exists && !d.movable()));
    assert_eq!(h.app.board.hits.cards.len(), 2, "缺失稿也要画出卡片（灰显）");
    // 缺失的稿子不能调序：返回 false、写回执、manifest 原样
    let before = manifest_text(&dir);
    assert!(!h.app.board_move_doc("Lost A.md", BoardTarget::Index(0)), "缺失文件不能调序");
    let note = h.app.board.notice.clone().expect("缺失调序要给回执");
    assert!(!note.error || note.text.contains("缺失"), "{note:?}");
    assert!(note.text.contains("缺失"), "{note:?}");
    assert_eq!(manifest_text(&dir), before, "缺失文件被挪了 manifest");
    // 英文：说明和「Missing」都不夹中文（文件名本身是 ASCII）。先清掉上一步中文回执，看全缺失说明
    h.app.board.notice = None;
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["None of these documents are on disk", "Missing", "Lost A", "Lost B"] {
        assert!(txt.contains(want), "英文全缺失说明缺「{want}」：{txt}");
    }
    assert!(!has_cjk(&txt), "英文全缺失说明夹了中文：{txt}");
    h.tap(Key::Escape);
    rm(&dir);
}

// ============================================================ L2 退路：×/Esc 回正文；点栏外不关（不再有遮罩）；键入不漏进隐藏编辑器

#[test]
fn board_returns_to_editor_on_x_and_esc_without_scrim_and_traps_typing() {
    let (dir, project) = fixture("close");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第三章.md");
    let buf_before = {
        let d = h.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    };
    h.app.board_open_panel();
    let _ = h.settle(4);
    let panel = h.app.board.hits.panel;
    assert!(panel.width() > 900.0);
    assert!(h.app.board_open);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_panel"))).is_none(), "旧居中浮层 Area 已退役");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none(), "遮罩已随浮层退役");

    // 点面板内部空白处（左边距里）不关
    h.click_at(Pos2::new(panel.left() + 6.0, panel.center().y));
    assert!(h.app.board_open, "点面板内部不该关");
    // 选中的是第一篇对应的活动文档（第三章在清单里）
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第三章.md"), "打开面板应预选当前活动文档");

    // 在面板上打字 / 按 Backspace：键盘归面板，一个字符都不漏进正文
    h.type_text("leak");
    let _ = h.frame(vec![h.key_ev(Key::Backspace, true, Modifiers::NONE)]);
    let _ = h.frame(vec![h.key_ev(Key::Backspace, false, Modifiers::NONE)]);
    h.settle(2);
    assert!(h.app.board_open, "打字不该把面板关掉");
    let buf_after = {
        let d = h.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    };
    assert_eq!(buf_after, buf_before, "面板开着时键入漏进了正文");
    assert!(!h.app.doc().dirty, "面板开着时正文不该被弄脏");

    // × 关
    let close_rect = h.app.board.hits.close;
    assert!(panel.contains_rect(close_rect), "× 应在面板里：{close_rect:?} vs {panel:?}");
    assert!(close_rect.width() >= 24.0 && close_rect.height() >= 24.0, "× 命中区太小：{close_rect:?}");
    h.click_at(close_rect.center());
    assert!(!h.app.board_open, "点 × 应关闭面板");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("卡片与大纲"), "关闭后不应再画面板：\n{}", painted_text(&out));

    // L2 是停在工作视图里的镜片，不是带遮罩的模态：点树/顶栏其它地方不会把工作视图关掉。
    h.app.board_open_panel();
    h.settle(3);
    let panel = h.app.board.hits.panel;
    assert!(panel.left() > 5.0 && panel.top() > 5.0, "中栏视图在标签栏下、侧栏右侧：{panel:?}");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none());
    h.click_at(Pos2::new(6.0, 6.0));
    assert!(h.app.board_open, "L2 没有遮罩：点窗口角落不该关闭卡片/大纲，Esc 或可见视图按钮才切回正文");

    // Esc：按 L2 退路回正文（不是关 L3 浮层）；键盘归还编辑器
    h.app.board_open_panel();
    h.settle(3);
    h.tap(Key::Escape);
    assert!(!h.app.board_open, "Esc 应把中栏切回正文");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("卡片与大纲"));
    assert!(painted_text(&out).contains("Draft.md") || painted_text(&out).contains("第三章"), "Esc 后正文标签/编辑区应回来");
    // 面板关掉之后，键入照常回到正文（开关没有把编辑器卡死）
    h.type_text("!");
    let buf_after = {
        let d = h.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    };
    assert_ne!(buf_after, buf_before, "关掉面板后正文应恢复接收键入");
    rm(&dir);
}


// ============================================================ 大纲：四列 / 选中 / 点击后台打开 / Enter 与双击落到正文

fn buffer_of(h: &H, title_or_file: &str) -> Option<String> {
    let d = h.app.docs.iter().find(|d| {
        d.title.contains(title_or_file) || d.path.as_ref().map(|p| p.to_string_lossy().contains(title_or_file)).unwrap_or(false)
    })?;
    Some(d.buffer.slice(0..d.buffer.len_bytes()).to_string())
}

#[test]
fn outline_shows_four_columns_and_click_enter_double_click_open_documents() {
    let (dir, project) = fixture("outline");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第二章.md");
    h.app.board_open_panel();
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard, "默认视图是卡片墙");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"), "打开面板应预选当前活动文档");
    // 当前活动文档的卡片带 accent 书签条
    let sel_card = card_rect(&h, "第一卷/第二章.md");
    assert!(accent_blocks_in(&out, sel_card) >= 1, "选中卡片左缘应有 accent 条");

    // 点「大纲」页签切视图
    let tab_outline = h.app.board.hits.tab_outline;
    assert!(tab_outline.width() >= 40.0 && tab_outline.height() >= 24.0, "大纲页签命中区太小：{tab_outline:?}");
    h.click_at(tab_outline.center());
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Outliner, "点「大纲」应切到大纲表");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"), "切视图不该丢选中项");
    assert_eq!(h.app.board.docs.len(), 5);
    assert_eq!(h.app.board.hits.rows.len(), 5, "五篇都在一屏里：{:?}", h.app.board.hits.rows.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    assert_eq!(h.app.board.outline_painted, 5);
    assert_eq!(h.app.board.outline_range, Some((0, 5)));
    assert!(h.app.board.hits.cards.is_empty(), "大纲视图不该残留卡片热区");

    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "卡片", "大纲", "标题", "字数", "状态", "修改时间", "打开文档"] {
        assert!(txt.contains(want), "大纲缺「{want}」：\n{txt}");
    }
    // 状态文字三态 + 未设状态用「—」；字数 / 修改时间来自缓存
    let docs = h.app.board.docs.clone();
    let get = |rel: &str| docs.iter().find(|d| d.rel == rel).unwrap().clone();
    assert_eq!(get("第一卷/第一章.md").status, Some(DocStatus::Final));
    assert_eq!(get("第一卷/第二章.md").status, Some(DocStatus::Revising));
    assert_eq!(get("第一卷/第三章.md").status, Some(DocStatus::Draft));
    assert_eq!(get("第二卷/第四章.md").status, None);
    assert_eq!(get("封面.md").status, None);
    for want in ["定稿", "修订", "草稿", "—"] {
        assert!(txt.contains(want), "大纲缺状态文字「{want}」：\n{txt}");
    }
    for d in &docs {
        assert!(d.exists && d.words_measured, "{} 应读到正文并现场数了字", d.rel);
        assert_eq!(d.words, count_words(&match d.rel.as_str() {
            "第一卷/第一章.md" => CH1,
            "第一卷/第二章.md" => CH2,
            "第一卷/第三章.md" => CH3,
            "第二卷/第四章.md" => CH4,
            _ => COVER,
        }));
        let wtext = lumen_gui::ui::corkboard::words_text(d.words, d.words_measured, true);
        assert!(txt.contains(&wtext), "大纲缺字数「{wtext}」（{}）：\n{txt}", d.rel);
        assert!(txt.contains(&d.modified_text), "大纲缺修改时间「{}」：\n{txt}", d.modified_text);
        assert!(d.modified.is_some());
        assert!(d.modified_text.len() == 16 && d.modified_text.as_bytes()[4] == b'-' && d.modified_text.as_bytes()[10] == b' ', "时间格式应为 YYYY-MM-DD HH:MM：{}", d.modified_text);
    }
    // 行固定高 32、等距排下去；行在面板里
    let panel = h.app.board.hits.panel;
    let mut ys = Vec::new();
    for (i, d) in docs.iter().enumerate() {
        let r = row_rect(&h, &d.rel);
        assert!((r.height() - 32.0).abs() < 0.01, "行高应固定 32：{:?}", r);
        assert!(panel.contains_rect(r), "行 {i} 跑出面板：{r:?} vs {panel:?}");
        ys.push(r.top());
    }
    let mut sorted = ys.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(ys, sorted, "行应按 board.docs（Binder）顺序自上而下排：{ys:?}");
    assert!(ys.windows(2).all(|w| (w[1] - w[0] - 32.0).abs() < 0.01), "行距应等于行高 32：{ys:?}");
    // 选中的那一行有 accent 书签条
    let sel_row = row_rect(&h, "第一卷/第二章.md");
    assert!(accent_blocks_in(&out, sel_row) >= 1, "选中行应有 accent 条");
    assert_eq!(accent_blocks_in(&out, row_rect(&h, "封面.md")), 0, "没选中的行不该有 accent 条");

    // ---- 单击一行：在后台打开（active 文档变了），面板留着；不往正文塞任何字符 ----
    let rect3 = row_rect(&h, "第一卷/第三章.md");
    h.fresh_click_at(rect3.center());
    let out = h.settle(3);
    assert!(h.app.board_open, "大纲里单击只在后台打开，不关面板");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第三章.md"));
    assert_eq!(active_file(&h).as_deref(), Some("第三章.md"), "单击行应把该文档设为活动标签");
    assert_eq!(buffer_of(&h, "第三章").as_deref(), Some(CH3), "打开的正文应完好且没有被多插换行");
    assert_eq!(buffer_of(&h, "第二章").as_deref(), Some(CH2), "原来那篇正文一个字符都不该变");
    let cur_row = row_rect(&h, "第一卷/第三章.md");
    assert!(accent_blocks_in(&out, cur_row) >= 1, "点过的行应显示为选中");

    // ---- Enter：打开并收起面板，落到正文 ----
    h.tap(Key::Enter);
    h.settle(3);
    assert!(!h.app.board_open, "大纲里 Enter 应打开文档并收起面板");
    assert_eq!(active_file(&h).as_deref(), Some("第三章.md"));
    assert_eq!(buffer_of(&h, "第三章").as_deref(), Some(CH3));
    let out = h.idle();
    assert!(!painted_text(&out).contains("卡片与大纲"), "关闭后不该再画面板");

    // ---- 重新打开（快捷键）→ 记住大纲视图 + 预选活动文档；Tab 键切回卡片墙 ----
    h.key_chord(ctrl_shift(), Key::O);
    let out = h.settle(4);
    assert!(h.app.board_open && h.app.board.view == BoardView::Outliner, "再次打开应记住上次的大纲视图");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第三章.md"), "再次打开应预选活动文档");
    let _ = out;
    h.tap(Key::Tab);
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard, "Tab 应在大纲 → 卡片间切换");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第三章.md"), "切视图保留选中项");
    let _ = out;

    // ---- 卡片墙：单击只选中不打开；主按钮「打开文档」打开并收起 ----
    let active_before = active_file(&h);
    let card4 = card_rect(&h, "第二卷/第四章.md");
    let _ = h.settle(2);
    h.fresh_click_at(card4.center());
    let out = h.settle(3);
    assert!(h.app.board_open, "卡片墙单击只选中，不该关面板");
    assert_eq!(h.app.board.selected.as_deref(), Some("第二卷/第四章.md"));
    assert_eq!(active_file(&h), active_before, "卡片墙单击不该在后台切走活动文档");
    let sel_card = card_rect(&h, "第二卷/第四章.md");
    assert!(accent_blocks_in(&out, sel_card) >= 1, "选中卡片应有 accent 条");
    let open_rect = h.app.board.hits.open;
    assert!(open_rect.width() >= 64.0 && open_rect.height() >= 24.0, "主按钮命中区太小：{open_rect:?}");
    assert!(h.app.board.hits.panel.contains_rect(open_rect));
    let _ = out;
    h.fresh_click_at(open_rect.center());
    h.settle(3);
    assert!(!h.app.board_open, "点「打开文档」应打开并收起面板");
    assert_eq!(active_file(&h).as_deref(), Some("第四章.md"));
    assert_eq!(buffer_of(&h, "第四章").as_deref(), Some(CH4));

    // ---- 卡片墙双击：选中并打开、收起面板 ----
    h.app.board_open_panel();
    let _ = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    assert_eq!(h.app.board.selected.as_deref(), Some("第二卷/第四章.md"));
    let card1 = card_rect(&h, "第一卷/第一章.md");
    h.fresh_double_click_at(card1.center());
    h.settle(3);
    assert!(!h.app.board_open, "双击卡片应打开文档并收起面板");
    assert_eq!(active_file(&h).as_deref(), Some("第一章.md"));
    assert_eq!(buffer_of(&h, "第一章").as_deref(), Some(CH1), "双击打开的正文应正好是原文");
    assert_eq!(buffer_of(&h, "第四章").as_deref(), Some(CH4), "先前那篇正文不该被键入污染");

    // ---- 卡片墙方向键选择 + Enter 打开 ----
    h.app.board_open_panel();
    h.settle(4);
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"));
    let idx0 = h.app.board.docs.iter().position(|d| d.rel == "第一卷/第一章.md").unwrap();
    assert!(idx0 + 1 < h.app.board.docs.len());
    let next_rel = h.app.board.docs[idx0 + 1].rel.clone();
    h.tap(Key::ArrowRight);
    let _ = h.settle(2);
    assert_eq!(h.app.board.selected.as_deref(), Some(next_rel.as_str()), "方向键应选中下一张卡");
    h.tap(Key::Enter);
    h.settle(3);
    assert!(!h.app.board_open, "卡片墙上 Enter 应打开选中的稿子并收起面板");
    let next_file = next_rel.rsplit('/').next().unwrap().trim_end_matches(".md").to_string();
    assert_eq!(active_file(&h), Some(format!("{next_file}.md")));
    rm(&dir);
}


// ============================================================ 重排写回：manifest 顺序变了，正文与元数据一个字节不动，侧栏跟着变

#[test]
fn board_move_doc_writes_manifest_order_and_keeps_content_and_metadata() {
    let (dir, project) = fixture("move");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let orig = vec!["第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string()];
    assert_eq!(order_in(&dir, "第一卷"), orig, "夹具初始顺序");
    let root_before = root_order(&dir);
    let files = ["第一卷/第一章.md", "第一卷/第二章.md", "第一卷/第三章.md", "第二卷/第四章.md", "封面.md"];
    let bytes_before: Vec<Vec<u8>> = files.iter().map(|r| read_bytes(&dir, r)).collect();
    let raw_before = manifest_text(&dir);
    assert!(h.app.board.selected.is_none() || h.app.board.selected.is_some());

    // 把「第一章」挪到「第一卷」的最后（Index(3) = 第 3 个卡位之前，共 3 篇）
    assert!(h.app.board_move_doc("第一卷/第一章.md", BoardTarget::Index(3)), "同父级调序应成功");
    let after = vec!["第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string(), "第一卷/第一章.md".to_string()];
    assert_eq!(order_in(&dir, "第一卷"), after, "Project::open 从磁盘读回的新顺序");
    assert_eq!(root_order(&dir), root_before, "别的父级（根）顺序不受影响");
    assert_eq!(order_in(&dir, "第二卷"), vec!["第二卷/第四章.md".to_string()], "第二卷不受影响");
    assert_ne!(manifest_text(&dir), raw_before, "project.json 应真的被改写");
    for (i, rel) in files.iter().enumerate() {
        assert_eq!(read_bytes(&dir, rel), bytes_before[i], "{rel} 的正文被改了");
    }
    // 元数据跟着节点走，没有丢
    {
        let p = Project::open(&dir).unwrap();
        let n = p.node("第一卷/第一章.md").unwrap();
        assert_eq!(n.meta.synopsis_text(), SYNOPSIS_1);
        assert_eq!(n.meta.doc_status(), Some(DocStatus::Final));
        let n2 = p.node("第一卷/第二章.md").unwrap();
        assert_eq!(n2.meta.doc_status(), Some(DocStatus::Revising));
    }
    // 回执：面板一行 + info toast「已调整顺序」
    let note = h.app.board.notice.clone().expect("成功调序应留一行回执");
    assert!(!note.error, "{note:?}");
    assert!(note.text.contains("已调整顺序") && note.text.contains("第 3 位") && note.text.contains("3 篇"), "回执文案：{}", note.text);
    assert!(toast_texts(&h).iter().any(|t| t == "已调整顺序"), "toast：{:?}", toast_texts(&h));
    let undo = h.app.board.undo_move.clone().expect("成功调序后应可一步撤销");
    assert_eq!(undo.rel, "第一卷/第一章.md");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"), "调序后选中项跟着被挪的稿子");
    assert_eq!(h.app.board.docs.iter().filter(|d| d.parent == "第一卷").map(|d| d.rel.clone()).collect::<Vec<_>>(), after, "面板缓存顺序跟着变");

    // 再画几帧：卡片顺序跟着变；侧栏 Binder 也刷新成新顺序
    let out = h.settle(4);
    let card_order: Vec<String> = h.app.board.hits.cards.iter().map(|(r, _)| r.clone()).filter(|r| r.starts_with("第一卷/")).collect();
    assert_eq!(card_order, after, "卡片墙顺序应跟着 manifest 变");
    assert!(panel_text(&h, &out).contains("第 3 位"), "面板里应显示调序回执");
    let moved_card = card_rect(&h, "第一卷/第一章.md");
    let first_card = card_rect(&h, "第一卷/第二章.md");
    assert!(moved_card.left() > first_card.left() && (moved_card.top() - first_card.top()).abs() < 0.5, "挪到最后的卡应排在同一行更右边：{moved_card:?} vs {first_card:?}");
    let side_keys: Vec<String> = h.app.sidebar.rows.iter().filter(|r| r.key.starts_with("第一卷/")).map(|r| r.key.clone()).collect();
    assert_eq!(side_keys, after, "侧栏 Binder 顺序应跟着 manifest 变（sidebar.invalidate 生效）");

    // ---- 跨父级：Before / After 另一卷的稿子都不生效，提示写清规则，manifest 一个字节不变 ----
    let raw_after_move = manifest_text(&dir);
    h.app.toasts.clear();
    assert!(!h.app.board_move_doc("第一卷/第一章.md", BoardTarget::Before("第二卷/第四章.md".into())), "跨卷 Before 不该生效");
    let note = h.app.board.notice.clone().expect("跨卷要给提示");
    assert!(note.text.contains("同一文件夹"), "跨卷提示：{}", note.text);
    assert!(!note.error, "跨卷是规则提示而非错误崩溃：{note:?}");
    assert_eq!(manifest_text(&dir), raw_after_move, "跨卷 Before 改了 manifest");
    assert_eq!(order_in(&dir, "第一卷"), after);
    assert!(!h.app.board_move_doc("第一卷/第一章.md", BoardTarget::After("第二卷/第四章.md".into())), "跨卷 After 不该生效");
    assert_eq!(manifest_text(&dir), raw_after_move, "跨卷 After 改了 manifest");
    assert!(!h.app.board_move_doc("封面.md", BoardTarget::Before("第一卷/第一章.md".into())), "根级稿不能拖进卷里");
    assert_eq!(order_in(&dir, ""), root_before, "根级顺序不该被跨父级调用改动");
    assert_eq!(manifest_text(&dir), raw_after_move);
    assert!(!toast_texts(&h).iter().any(|t| t == "已调整顺序"), "失败的调序不该报喜");

    // ---- 一步撤销：挪回原位，也写回 manifest ----
    assert!(h.app.board_undo_move(), "撤销应成功");
    assert_eq!(order_in(&dir, "第一卷"), orig, "撤销后 manifest 回到原顺序");
    assert!(h.app.board.undo_move.is_none(), "撤销只有一步");
    assert!(!h.app.board_undo_move(), "没有可撤销的再调返回 false");
    let note = h.app.board.notice.clone().unwrap();
    assert!(!note.error && note.text == "已撤销调整", "{note:?}");
    assert!(toast_texts(&h).iter().any(|t| t == "已撤销调整"), "toast：{:?}", toast_texts(&h));
    for (i, rel) in files.iter().enumerate() {
        assert_eq!(read_bytes(&dir, rel), bytes_before[i], "{rel} 的正文在撤销后被改了");
    }
    let cards_after_undo = h.settle(4);
    let _ = cards_after_undo;
    let card_order: Vec<String> = h.app.board.hits.cards.iter().map(|(r, _)| r.clone()).filter(|r| r.starts_with("第一卷/")).collect();
    assert_eq!(card_order, orig, "撤销后卡片顺序也回到原样");
    rm(&dir);
}

// ============================================================ 按钮替代拖拽：前移 / 后移 / 撤销 / Alt+↑↓ / 方向键选择 / Tab 切视图

#[test]
fn board_move_buttons_keyboard_and_undo_work_without_a_mouse_drag() {
    let (dir, project) = fixture("buttons");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let orig = vec!["第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string()];
    assert_eq!(order_in(&dir, "第一卷"), orig);

    // 卡片墙单击只选中（不打开）：选中「第一章」
    let c1 = card_rect(&h, "第一卷/第一章.md");
    h.fresh_click_at(c1.center());
    let _ = h.settle(3);
    assert!(h.app.board_open, "卡片墙单击只选中");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"));
    assert_eq!(active_file(&h), None, "初始草稿没有路径；单击卡片不该在后台打开别的文档");
    let hits = h.app.board.hits.clone();
    assert!(hits.move_up.width() >= 24.0 && hits.move_down.width() >= 24.0 && hits.undo.width() >= 24.0, "按钮命中区太小：{hits:?}");
    assert!(hits.panel.contains_rect(hits.move_up) && hits.panel.contains_rect(hits.move_down) && hits.panel.contains_rect(hits.undo));

    // 「前移」此时禁用：点了什么都不变；「后移」可用
    h.fresh_click_at(hits.move_up.center());
    let _ = h.settle(3);
    assert_eq!(order_in(&dir, "第一卷"), orig, "第一篇点「前移」应无效");
    assert!(h.app.board.undo_move.is_none());
    assert!(!toast_texts(&h).iter().any(|t| t == "已调整顺序"));

    let hits = h.app.board.hits.clone();
    h.fresh_click_at(hits.move_down.center());
    let out = h.settle(4);
    assert!(h.app.board_open, "点「后移」后面板应还开着");
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第一章.md".to_string(), "第一卷/第三章.md".to_string()], "「后移」应把第一章挪到第二位");
    assert!(toast_texts(&h).iter().any(|t| t == "已调整顺序"));
    let note = h.app.board.notice.clone().unwrap();
    assert!(!note.error && note.text.contains("第 2 位"), "{note:?}");
    assert!(h.app.board.undo_move.is_some());
    assert!(panel_text(&h, &out).contains("第 2 位"));
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"), "调序后仍选中被挪的稿子");

    // 面板里的「撤销」按钮：一步挪回原位
    let hits = h.app.board.hits.clone();
    h.fresh_click_at(hits.undo.center());
    let _ = h.settle(4);
    assert!(h.app.board_open);
    assert_eq!(order_in(&dir, "第一卷"), orig, "点「撤销」应把顺序挪回原样");
    assert!(toast_texts(&h).iter().any(|t| t == "已撤销调整"), "toast：{:?}", toast_texts(&h));
    assert!(h.app.board.undo_move.is_none());
    let note = h.app.board.notice.clone().unwrap();
    assert_eq!(note.text, "已撤销调整");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"));

    // ---- 键盘替代：Alt+↓ 把选中的第一章逐格后移，到底不再动；Alt+↑ 挪回来 ----
    h.key_chord(alt(), Key::ArrowDown);
    let _ = h.settle(3);
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第一章.md".to_string(), "第一卷/第三章.md".to_string()], "Alt+↓ 应把第一章后移一位");
    assert!(h.app.board_open, "键盘调序不该关面板");
    h.key_chord(alt(), Key::ArrowDown);
    let _ = h.settle(3);
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string(), "第一卷/第一章.md".to_string()], "再按 Alt+↓ 应到本文件夹最后");
    let raw_at_end = manifest_text(&dir);
    h.key_chord(alt(), Key::ArrowDown);
    let _ = h.settle(3);
    assert_eq!(manifest_text(&dir), raw_at_end, "已经在最后再按 Alt+↓ 不该改 manifest");
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string(), "第一卷/第一章.md".to_string()]);
    h.key_chord(alt(), Key::ArrowUp);
    let _ = h.settle(3);
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第一章.md".to_string(), "第一卷/第三章.md".to_string()], "Alt+↑ 应挪回一位");
    // 清回原样（把第一章移到最前：Alt+↑ 一次）
    h.key_chord(alt(), Key::ArrowUp);
    let _ = h.settle(3);
    assert_eq!(order_in(&dir, "第一卷"), orig);

    // ---- 方向键选择（按 Binder 顺序逐篇移动），Home / End 首尾；不打开文档 ----
    let _ = h.settle(2);
    let docs = h.app.board.docs.clone();
    let idx = docs.iter().position(|d| d.rel == "第一卷/第一章.md").unwrap();
    assert!(idx + 1 < docs.len());
    h.tap(Key::ArrowRight);
    let _ = h.settle(2);
    assert_eq!(h.app.board.selected.as_deref(), Some(docs[idx + 1].rel.as_str()), "→ 应选中清单里的下一篇");
    assert!(h.app.board_open);
    h.tap(Key::End);
    let _ = h.settle(2);
    assert_eq!(h.app.board.selected.as_deref(), Some(docs.last().unwrap().rel.as_str()), "End 应选中最后一篇");
    h.tap(Key::Home);
    let _ = h.settle(2);
    assert_eq!(h.app.board.selected.as_deref(), Some(docs[0].rel.as_str()), "Home 应选中第一篇");
    assert!(h.app.board_open, "方向键选择不该关闭面板");
    assert_eq!(active_file(&h), None, "方向键选择不该在后台打开文档");

    // ---- Tab 切换 卡片 ↔ 大纲；选中项跨视图保留 ----
    h.tap(Key::Tab);
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Outliner);
    assert!(panel_text(&h, &out).contains("修改时间"));
    assert_eq!(h.app.board.selected.as_deref(), Some(docs[0].rel.as_str()));
    h.tap(Key::Tab);
    let _ = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    rm(&dir);
}

// ============================================================ 根级文档在同一组内也能调序；跨进文件夹不行

#[test]
fn root_level_docs_reorder_among_themselves_only() {
    let dir = tmpdir("rootmove");
    write_file(&dir, "Alpha.md", "# Alpha\n\nalpha body\n");
    write_file(&dir, "Beta.md", "# Beta\n\nbeta body\n");
    write_file(&dir, "Sub/Gamma.md", "# Gamma\n\ngamma body\n");
    let mut project = Project::create(&dir, "F23 Root").unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let before = root_order(&dir);
    assert_eq!(before.len(), 2, "根级应有两篇：{before:?}");
    assert_eq!(h.app.board.docs.iter().filter(|d| d.parent.is_empty()).count(), 2);
    let moving = before[1].clone();
    assert!(h.app.board_move_doc(&moving, BoardTarget::Before(before[0].clone())), "根级文档之间应能调序");
    assert_eq!(root_order(&dir), vec![before[1].clone(), before[0].clone()], "根级新顺序");
    assert_eq!(order_in(&dir, "Sub"), vec!["Sub/Gamma.md".to_string()], "文件夹里的稿不受影响");
    // 根级 → 文件夹（跨父级）不生效并提示
    let raw = manifest_text(&dir);
    let current = root_order(&dir);
    assert!(!h.app.board_move_doc(&current[0], BoardTarget::Before("Sub/Gamma.md".into())), "根级稿不能跨进文件夹");
    assert_eq!(manifest_text(&dir), raw);
    assert_eq!(root_order(&dir), current);
    let note = h.app.board.notice.clone().unwrap();
    assert!(note.text.contains("同一文件夹"), "{note:?}");
    // 文件夹里的稿 → 根级也不行
    assert!(!h.app.board_move_doc("Sub/Gamma.md", BoardTarget::After(current[0].clone())), "文件夹里的稿不能跨到根级");
    assert_eq!(manifest_text(&dir), raw);
    assert_eq!(root_order(&dir), current);
    rm(&dir);
}

// ============================================================ 写盘失败：顺序回滚、就地说明，不假装保存成功

#[test]
fn readonly_manifest_rolls_back_order_and_explains_in_panel() {
    let (dir, project) = fixture("readonly");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let orig = vec!["第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string()];
    let raw = manifest_text(&dir);
    let mpath = dir.join(".lumen").join("project.json");
    let mut perms = std::fs::metadata(&mpath).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&mpath, perms).unwrap();
    h.app.toasts.clear();

    let ok = h.app.board_move_doc("第一卷/第一章.md", BoardTarget::Index(3));
    assert!(!ok, "project.json 只读时调序必须失败");
    let note = h.app.board.notice.clone().expect("写盘失败要就地说明");
    assert!(note.error, "写盘失败应是错误回执：{note:?}");
    assert!(note.text.contains("没有写回工程") && note.text.contains("顺序已恢复"), "文案：{}", note.text);
    assert_eq!(manifest_text(&dir), raw, "只读 manifest 不该被改写");
    assert_eq!(order_in(&dir, "第一卷"), orig, "磁盘顺序仍是原样");
    // 内存里的工程也回到磁盘上的样子（不显示没写成的顺序）
    let mem: Vec<String> = h.app.project.as_ref().unwrap().node("第一卷").unwrap().children.iter().filter(|n| n.kind == NodeKind::Doc).map(|n| n.path.clone()).collect();
    assert_eq!(mem, orig, "内存 manifest 应回滚");
    assert_eq!(h.app.board.docs.iter().filter(|d| d.parent == "第一卷").map(|d| d.rel.clone()).collect::<Vec<_>>(), orig, "面板缓存应回到原顺序");
    assert!(h.app.board.undo_move.is_none(), "失败的动作不该留下撤销");
    assert!(!toast_texts(&h).iter().any(|t| t == "已调整顺序"), "失败不该报喜：{:?}", toast_texts(&h));
    let out = h.settle(3);
    assert!(panel_text(&h, &out).contains("没有写回工程"), "面板里应显示失败原因");
    h.app.board_move_doc("第一卷/第一章.md", BoardTarget::Index(3)); // 再失败一次也不该留下半截状态
    assert_eq!(order_in(&dir, "第一卷"), orig);
    rm(&dir);
    assert!(!dir.exists());
}


// ============================================================ 卡片拖拽：Pointer 按下 → 移动（插入指示条）→ 松开写回 manifest

fn accent_bar_rects_in(out: &FullOutput, area: Rect) -> Vec<Rect> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(r) => {
                if r.fill == theme::accent() && r.rect.intersects(area) {
                    buf.push(r.rect);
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

/// 从 `from` 按下，分 `steps` 帧挪到 `to`，不松手。
fn press_and_drag(h: &mut H, from: Pos2, to: Pos2, steps: usize) {
    let _ = h.frame(vec![Event::PointerMoved(from)]);
    h.idle();
    h.frame(vec![h.button(from, true)]);
    h.idle();
    for k in 1..=steps {
        let f = k as f32 / steps as f32;
        let p = Pos2::new(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        h.frame(vec![Event::PointerMoved(p)]);
    }
    h.idle();
}

#[test]
fn corkboard_pointer_drag_reorders_within_folder_and_paints_insertion_marker() {
    let (dir, project) = fixture("drag");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    let orig = vec!["第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string()];
    assert_eq!(order_in(&dir, "第一卷"), orig, "夹具初始顺序");
    let c1 = card_rect(&h, "第一卷/第一章.md");
    let c3 = card_rect(&h, "第一卷/第三章.md");
    assert!(c3.center().x > c1.center().x && (c3.center().y - c1.center().y).abs() < 1.0, "第一、三章应在同一行，三在右：{c1:?} vs {c3:?}");
    let raw_before = manifest_text(&dir);
    let bytes_before: Vec<Vec<u8>> = ["第一卷/第一章.md", "第一卷/第二章.md", "第一卷/第三章.md"].iter().map(|r| read_bytes(&dir, r)).collect();
    // 初始：只有选中卡（打开面板时预选第一篇 = 封面）有 accent 条，目标卡上没有
    assert!(accent_bar_rects_in(&out, c3).is_empty(), "拖拽前目标卡上不该有插入条");

    // 按住第一章卡片中心，向右拖到第三章卡片的右半（After）
    let from = c1.center();
    let to = Pos2::new(c3.right() - 18.0, c3.center().y);
    press_and_drag(&mut h, from, to, 8);

    // 拖拽中：进入拖拽态，落点 = 第三章之后（同父级）；此刻还没写盘
    let drag = h.app.board.drag.clone().expect("按住移动后应进入拖拽态（board.drag）");
    assert_eq!(drag.rel, "第一卷/第一章.md");
    assert_eq!(drag.target, Some(("第一卷/第三章.md".to_string(), DropSide::After)), "落点应是第三章的后缘：{drag:?}");
    assert!(!drag.cross_parent);
    assert_eq!(manifest_text(&dir), raw_before, "还没松手，manifest 不该被改写");
    assert!(h.app.board.undo_move.is_none());
    // 被拖的卡片选中并带 accent 书签条（左缘）；目标卡片右缘有 accent 插入指示条
    let out = h.idle();
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第一章.md"), "拖拽应同时选中被拖的卡");
    let src_bars = accent_bar_rects_in(&out, card_rect(&h, "第一卷/第一章.md"));
    assert!(src_bars.iter().any(|r| r.center().x < card_rect(&h, "第一卷/第一章.md").center().x), "被拖的卡应有左缘 accent 条：{src_bars:?}");
    let tgt = card_rect(&h, "第一卷/第三章.md");
    let tgt_bars = accent_bar_rects_in(&out, tgt);
    assert!(tgt_bars.iter().any(|r| r.center().x > tgt.center().x && r.height() > tgt.height() * 0.6), "目标卡片右缘应画 accent 插入指示条：{tgt_bars:?} vs {tgt:?}");
    // 拖拽提示换成了「松开即可」
    let hint_txt = panel_text(&h, &out);
    assert!(hint_txt.contains("松开即可调整顺序") || hint_txt.contains("拖到同一文件夹"), "拖拽中页脚应提示落点规则：\n{hint_txt}");
    assert!(h.app.board_open, "拖拽过程面板不该关");

    // 松手：写回 manifest，卡片顺序跟着变
    let _ = h.frame(vec![h.button(to, false)]);
    let out = h.settle(4);
    assert!(h.app.board.drag.is_none(), "松手后拖拽态应清掉");
    assert!(h.app.board_open, "松手调序后面板还开着");
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string(), "第一卷/第一章.md".to_string()], "拖到第三章之后 → 第一章应排到本卷最后");
    assert_ne!(manifest_text(&dir), raw_before);
    for (i, rel) in ["第一卷/第一章.md", "第一卷/第二章.md", "第一卷/第三章.md"].iter().enumerate() {
        assert_eq!(read_bytes(&dir, rel), bytes_before[i], "{rel} 的正文被拖拽改了");
    }
    assert!(toast_texts(&h).iter().any(|t| t == "已调整顺序"), "拖拽成功也走同一个回执：{:?}", toast_texts(&h));
    let note = h.app.board.notice.clone().unwrap();
    assert!(!note.error && note.text.contains("第 3 位"), "{note:?}");
    let order_cards: Vec<String> = h.app.board.hits.cards.iter().map(|(r, _)| r.clone()).filter(|r| r.starts_with("第一卷/")).collect();
    assert_eq!(order_cards, vec!["第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string(), "第一卷/第一章.md".to_string()], "重画后卡片顺序跟着变");
    let first = card_rect(&h, "第一卷/第二章.md");
    let moved = card_rect(&h, "第一卷/第一章.md");
    assert!(moved.left() > first.left() && (moved.top() - first.top()).abs() < 0.5);
    let _ = out;
    // 拖拽结束后插入条不再残留（目标卡上是选中？选中是被拖的第一章，第三章不该有 accent）
    let out = h.idle();
    assert!(accent_bar_rects_in(&out, card_rect(&h, "第一卷/第三章.md")).is_empty(), "松手后插入条应消失");
    // 一步撤销同样可用
    assert!(h.app.board_undo_move());
    assert_eq!(order_in(&dir, "第一卷"), orig, "撤销拖拽后顺序回到原样");
    rm(&dir);
}

#[test]
fn dragging_across_folders_shows_rule_hint_and_changes_nothing() {
    let (dir, project) = fixture("dragcross");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let raw = manifest_text(&dir);
    let c1 = card_rect(&h, "第一卷/第一章.md");
    let target_card = card_rect(&h, "第二卷/第四章.md");
    assert_ne!(c1.center().y.round(), target_card.center().y.round(), "夹具里第四章应在第二排卡（否则这个用例测不到跨文件夹）");
    let from = c1.center();
    let to = Pos2::new(target_card.right() - 16.0, target_card.center().y);
    press_and_drag(&mut h, from, to, 10);

    let drag = h.app.board.drag.clone().expect("按住移动应进入拖拽态");
    assert!(drag.cross_parent, "指针在别的文件夹的卡上应标为跨父级：{drag:?}");
    assert!(drag.target.is_none(), "跨父级不该给出合法落点：{drag:?}");
    // 拖拽中也给出规则提示（页脚）；目标卡上没有插入条
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("只能在同一文件夹内调整顺序"), "跨文件夹拖拽时应就地提示规则：\n{txt}");
    assert!(accent_bar_rects_in(&out, target_card).is_empty(), "跨父级目标卡上不该画插入条");
    assert_eq!(manifest_text(&dir), raw, "拖拽中 manifest 不动");

    // 松手：不生效，提示写清；manifest 一个字节不变
    let _ = h.frame(vec![h.button(to, false)]);
    let out = h.settle(4);
    assert!(h.app.board.drag.is_none());
    assert!(h.app.board_open);
    assert_eq!(manifest_text(&dir), raw, "跨文件夹拖拽不该写 manifest");
    assert_eq!(order_in(&dir, "第一卷"), vec!["第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string(), "第一卷/第三章.md".to_string()]);
    assert_eq!(order_in(&dir, "第二卷"), vec!["第二卷/第四章.md".to_string()]);
    let note = h.app.board.notice.clone().expect("跨文件夹松手要留回执");
    assert!(note.text.contains("同一文件夹") && note.text.contains("没有生效"), "{note:?}");
    assert!(!note.error, "{note:?}");
    assert!(!toast_texts(&h).iter().any(|t| t == "已调整顺序"), "失败的拖拽不该报喜：{:?}", toast_texts(&h));
    assert!(h.app.board.undo_move.is_none(), "失败的拖拽不该留下撤销");
    let _ = out;
    rm(&dir);
}


// ============================================================ 大工程虚拟化：220 篇大纲只画可见行；滚轮滚到底能打开最后一篇

#[test]
fn outline_virtualizes_220_docs_and_wheel_reaches_and_opens_the_last() {
    let (dir, project) = big_project("big");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    // 卡片墙也是按视口只画可见的几行（不是 220 张全画）
    let cards_painted = h.app.board.cards_painted;
    assert!(cards_painted > 0 && cards_painted < 220, "220 篇的卡片墙不该一帧全画：{cards_painted}");
    assert_eq!(cards_painted, h.app.board.hits.cards.len());

    // 切到大纲
    let tab_outline = h.app.board.hits.tab_outline;
    h.fresh_click_at(tab_outline.center());
    let _ = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Outliner);
    let docs = h.app.board.docs.clone();
    assert_eq!(docs.len(), 220, "220 篇都进清单");
    assert_eq!(docs[0].rel, "doc-001.md");
    assert_eq!(docs[219].rel, "doc-220.md");
    assert!(docs.iter().all(|d| d.exists && d.words_measured && d.words > 0));
    assert_eq!(docs[0].words, count_words("# doc-001\n\nMARKER-001 这一章的正文只有一句话，用来数字数。\n"));
    assert_eq!(docs[219].words, count_words("# doc-220\n\nMARKER-220 这一章的正文只有一句话，用来数字数。\n"));

    // 首屏：只画可见的十几行（远小于 220）
    let painted = h.app.board.outline_painted;
    assert!(painted > 0 && painted < 40, "220 篇的大纲一帧应只画可见的几十行，实际 {painted}");
    assert_eq!(painted, h.app.board.hits.rows.len(), "outline_painted 与 row_hits 一致");
    let (start, end) = h.app.board.outline_range.expect("应记录可见行区间");
    assert_eq!(start, 0);
    assert_eq!(end - start, painted);
    assert!(end < 220);
    assert!(h.app.board.hits.row_of("doc-220.md").is_none(), "首屏不该画最后一篇");
    assert!(h.app.board.hits.row_of("doc-001.md").is_some());
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("doc-001"), "首屏应画出第一篇");
    assert!(!txt.contains("doc-220"), "首屏不该画最后一篇");
    // 画出来的行等距 32、都在面板里；没画的行不产生热区
    let panel = h.app.board.hits.panel;
    let mut tops: Vec<f32> = h.app.board.hits.rows.iter().map(|(_, r)| r.top()).collect();
    let n_rows = tops.len();
    tops.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(n_rows, painted);
    assert!(tops.windows(2).all(|w| (w[1] - w[0] - 32.0).abs() < 0.01), "可见行行距应固定 32：{tops:?}");
    // show_rows 会多画一到两行缓冲（贴视口边、被滚动区裁掉），所以只要求每行与面板相交、绝大多数整行可见
    assert!(h.app.board.hits.rows.iter().all(|(_, r)| panel.intersects(*r)), "画出来的行都应与面板相交");
    let fully: usize = h.app.board.hits.rows.iter().filter(|(_, r)| panel.contains_rect(*r)).count();
    assert!(fully + 2 >= painted, "除最多两行视口缓冲外都应在面板里：{fully} / {painted}");
    assert!(h.app.board.outline_offset.abs() < 0.5, "一开始在顶部");

    // 真滚轮往下：内容上移，每帧仍只画可见的十几行
    let at = Pos2::new(panel.center().x, row_rect(&h, "doc-001.md").center().y);
    let _ = h.frame(vec![Event::PointerMoved(at)]);
    let mut max_painted = painted;
    let mut reached = false;
    for _ in 0..120 {
        let _ = h.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -900.0), modifiers: Modifiers::NONE },
        ]);
        max_painted = max_painted.max(h.app.board.outline_painted);
        if h.app.board.hits.row_of("doc-220.md").is_some() && h.app.board.outline_range.map(|r| r.1 >= 220).unwrap_or(false) {
            reached = true;
            break;
        }
    }
    assert!(reached, "滚轮一路往下应滚到底并画出最后一篇");
    h.settle(2);
    assert!(h.app.board.outline_offset > 5000.0, "应真的滚到了很下面：offset={}", h.app.board.outline_offset);
    let painted_end = h.app.board.outline_painted;
    assert!(painted_end > 0 && painted_end < 40, "滚到底时仍只画可见的几十行，实际 {painted_end}");
    assert!(max_painted < 40, "整个滚动过程任何一帧都没画超过几十行：max={max_painted}");
    assert_eq!(painted_end, h.app.board.hits.rows.len());
    let (s, e) = h.app.board.outline_range.unwrap();
    assert_eq!(e, 220, "滚到底时可见区间应到达最后一行");
    assert!(s > 150, "底部的可见区间应从很后面开始：{s}..{e}");
    assert!(h.app.board.hits.row_of("doc-220.md").is_some(), "最后一篇应已画出");
    assert!(h.app.board.hits.row_of("doc-001.md").is_none(), "第一篇早已滚出视口、不该再画");
    let out = h.settle(2);
    let txt = painted_text(&out);
    assert!(txt.contains("doc-220"), "滚到底应看得见最后一篇的标题");
    // （整屏文字里还混着浮层背后的侧栏 Binder，所以「第一篇不再画」用 row_hits / 可见区间断言，不拿整屏文字判断）
    assert!(h.app.board.hits.row_of("doc-001.md").is_none(), "滚到底后第一篇不该在 row_hits 里");
    let last_rect = row_rect(&h, "doc-220.md");
    assert!(panel.contains_rect(last_rect), "最后一篇的行应在面板可见范围里：{last_rect:?} vs {panel:?}");

    // 点最后一篇：后台打开（面板留着）；Enter 收起面板落到这篇正文
    h.fresh_click_at(last_rect.center());
    let _ = h.settle(3);
    assert!(h.app.board_open, "单击最后一篇只在后台打开");
    assert_eq!(h.app.board.selected.as_deref(), Some("doc-220.md"));
    assert_eq!(active_file(&h).as_deref(), Some("doc-220.md"), "点最后一篇应真的打开了最后一篇");
    let body = {
        let d = h.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    };
    assert!(body.contains("MARKER-220"), "打开的应是最后一篇的正文：{body}");
    h.tap(Key::Enter);
    h.settle(3);
    assert!(!h.app.board_open, "Enter 应打开并收起面板");
    assert_eq!(active_file(&h).as_deref(), Some("doc-220.md"));
    rm(&dir);
}


// ============================================================ 无障碍：Dialog / Tab / Button / ListItem + 名字带状态 / 字数 / 时间；英文不夹中文

#[derive(Clone, Debug)]
struct A11yNode {
    role: String,
    name: String,
    selected: Option<bool>,
    disabled: bool,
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
                    let node = A11yNode { role, name: name.clone(), selected: n.is_selected(), disabled: n.is_disabled() };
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

/// 按角色 + 完整名字精确找（工具栏里还有 "Undo（Ctrl+Z）" 之类名字含 Undo 的按钮，不能按包含匹配）
fn find_node<'a>(nodes: &'a [A11yNode], role: &str, name: &str) -> Option<&'a A11yNode> {
    nodes.iter().find(|n| n.role == role && n.name == name)
}

#[test]
fn board_exposes_accessible_roles_names_and_english_panel_has_no_chinese() {
    let (dir, project) = ascii_fixture("a11y");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "Part One/Chapter One.md");
    h.app.lang = Lang::En;
    h.app.board_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["Corkboard & Outliner", "Corkboard", "Outliner", "Chapter One", "Chapter Two", "A handwritten note about the visitor.", "The tide went out and left shells on the sand.", "Move up", "Move down", "Undo", "Open document"] {
        assert!(txt.contains(want), "英文卡片墙缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文卡片墙夹了中文：\n{txt}");

    // 打开 accesskit，让节点飞几帧
    let nodes = collect_a11y(&mut h, 6);
    let region = nodes.iter().find(|n| n.role == "Region").unwrap_or_else(|| panic!("a11y 树里没有中栏 Region：{nodes:?}"));
    assert_eq!(region.name, "Corkboard & Outliner", "中栏视图应是有名字的 Region（不再是 Dialog 浮层）");
    assert!(nodes.iter().all(|n| n.role != "Dialog"), "卡片/大纲已归位 L2：不该再登记成 Dialog：{nodes:?}");
    // 顶栏可见的三态控件：当前 Corkboard 选中，Editor/Outliner 未选
    let sw_cards = find_node(&nodes, "RadioButton", "Corkboard view").expect("顶栏缺 Corkboard view");
    let sw_edit = find_node(&nodes, "RadioButton", "Editor view").expect("顶栏缺 Editor view");
    let sw_outline = find_node(&nodes, "RadioButton", "Outliner view").expect("顶栏缺 Outliner view");
    assert_eq!(sw_cards.selected, Some(true));
    assert_eq!(sw_edit.selected, Some(false));
    assert_eq!(sw_outline.selected, Some(false));
    assert!(find_node(&nodes, "TabList", "View").is_some(), "页签组应有 TabList：{nodes:?}");
    let tab_cards = find_node(&nodes, "Tab", "Corkboard").expect("缺 Corkboard 页签");
    let tab_outline = find_node(&nodes, "Tab", "Outliner").expect("缺 Outliner 页签");
    assert_eq!(tab_cards.selected, Some(true), "当前视图页签应标 selected：{tab_cards:?}");
    assert_eq!(tab_outline.selected, Some(false), "另一个页签应为未选中：{tab_outline:?}");
    for name in ["Back to editor", "Open document", "Move up", "Move down", "Undo"] {
        assert!(find_node(&nodes, "Button", name).is_some(), "a11y 树里缺按钮「{name}」：{nodes:?}");
    }
    // 按钮状态：当前选中（活动文档）在 Part One 里是第一篇 → 前移禁用、后移可用、撤销禁用、打开可用
    assert!(find_node(&nodes, "Button", "Move up").unwrap().disabled, "第一篇的「前移」应禁用");
    assert!(!find_node(&nodes, "Button", "Move down").unwrap().disabled, "第一篇的「后移」应可用");
    assert!(find_node(&nodes, "Button", "Undo").unwrap().disabled, "还没调序时「撤销」应禁用");
    assert!(!find_node(&nodes, "Button", "Open document").unwrap().disabled);
    // 卡片 = Button，名字里有标题 + 状态词 + 字数 + 卷名；选中的那张带 selected
    let c1 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter One") && n.name.contains("Status: Final")).unwrap_or_else(|| panic!("没找到 Chapter One 的卡片节点：{nodes:?}"));
    assert!(c1.name.contains("words"), "卡片读屏名应含字数：{}", c1.name);
    assert!(c1.name.contains("Volume: Part One"), "卡片读屏名应含卷名：{}", c1.name);
    assert_eq!(c1.selected, Some(true), "当前活动文档对应的卡片应 selected：{c1:?}");
    let c2 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter Two") && n.name.contains("Status: Revising")).unwrap_or_else(|| panic!("没找到 Chapter Two 的卡片节点：{nodes:?}"));
    assert_ne!(c2.selected, Some(true), "未选中的卡片不该 selected：{c2:?}");
    let c3 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter Three")).unwrap_or_else(|| panic!("没找到 Chapter Three 的卡片节点：{nodes:?}"));
    assert!(!c3.name.contains("Status:"), "没设状态的卡片不该编一个状态词：{}", c3.name);

    // ---- 切到大纲：行 = ListItem，名字里有标题 / 状态 / 字数 / 修改时间 ----
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    for want in ["Title", "Words", "Status", "Modified", "Final", "Revising", "—", "Open document", "Move up"] {
        assert!(txt.contains(want), "英文大纲缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文大纲夹了中文：\n{txt}");
    let nodes = collect_a11y(&mut h, 6);
    assert!(find_node(&nodes, "List", "Document outline").is_some(), "大纲应有 List 容器：{nodes:?}");
    assert!(find_node(&nodes, "Tab", "Outliner").map(|n| n.selected == Some(true)).unwrap_or(false), "切到大纲后 Outliner 页签应 selected");
    assert!(find_node(&nodes, "RadioButton", "Outliner view").map(|n| n.selected == Some(true)).unwrap_or(false), "顶栏可见控件也应反映 Outliner 选中");
    assert_eq!(find_node(&nodes, "RadioButton", "Corkboard view").map(|n| n.selected), Some(Some(false)));
    // 侧栏 Binder 的行也是 ListItem（名字里没有 Modified），这里按我们大纲行的名字特征找
    let r1 = nodes.iter().find(|n| n.role == "ListItem" && n.name.contains("Chapter One") && n.name.contains("Modified")).unwrap_or_else(|| panic!("没找到 Chapter One 的大纲行：{nodes:?}"));
    for want in ["Status: Final", "words", "Modified 20"] {
        assert!(r1.name.contains(want), "大纲行读屏名缺「{want}」：{}", r1.name);
    }
    assert_eq!(r1.selected, Some(true), "当前文档对应的大纲行应 selected：{r1:?}");
    let r2 = nodes.iter().find(|n| n.role == "ListItem" && n.name.contains("Chapter Two") && n.name.contains("Modified")).unwrap_or_else(|| panic!("没找到 Chapter Two 的大纲行：{nodes:?}"));
    assert!(r2.name.contains("Status: Revising"), "大纲行读屏名缺状态词：{}", r2.name);
    assert_eq!(r2.selected, Some(false), "未选中的大纲行应明确 selected=false：{r2:?}");
    let r3 = nodes.iter().find(|n| n.role == "ListItem" && n.name.contains("Chapter Three") && n.name.contains("Modified")).unwrap_or_else(|| panic!("没找到 Chapter Three 的大纲行：{nodes:?}"));
    assert!(!r3.name.contains("Status:"), "没设状态的行不该编状态词：{}", r3.name);
    assert!(r3.name.contains("Modified 20"), "{}", r3.name);

    // ---- 切回中文：Dialog / 页签 / 行名字都有中文名字与状态词 ----
    h.app.lang = Lang::Zh;
    let _ = h.settle(3);
    let nodes = collect_a11y(&mut h, 6);
    assert!(nodes.iter().any(|n| n.role == "Region" && n.name == "卡片与大纲"), "中文中栏 Region 名字：{nodes:?}");
    assert!(nodes.iter().all(|n| n.role != "Dialog"), "归位后不该有 Dialog：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "Tab" && n.name == "大纲" && n.selected == Some(true)), "中文大纲页签应 selected");
    assert!(nodes.iter().any(|n| n.role == "Tab" && n.name == "卡片" && n.selected == Some(false)));
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "大纲视图" && n.selected == Some(true)), "顶栏中文「大纲视图」应选中：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "正文视图" && n.selected == Some(false)));
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "卡片视图" && n.selected == Some(false)));
    let zh_row = nodes.iter().find(|n| n.role == "ListItem" && n.name.contains("Chapter Two") && n.name.contains("状态：修订") && n.name.contains("修改于")).unwrap_or_else(|| panic!("没找到第二章中文大纲行：{nodes:?}"));
    assert!(zh_row.name.contains("状态：修订") && zh_row.name.contains("字") && zh_row.name.contains("修改于"), "中文大纲行读屏名：{}", zh_row.name);
    let zh_btn = nodes.iter().find(|n| n.role == "Button" && n.name == "打开文档");
    assert!(zh_btn.is_some(), "中文主按钮名字应为「打开文档」：{nodes:?}");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.board_open);
    rm(&dir);
}

// ============================================================ 小窗口 640×420：面板、页签、按钮、行都放得下；英文长提示也不挤出去

#[test]
fn board_fits_small_window_in_both_views_and_languages() {
    let (dir, project) = fixture("small");
    let mut h = H::new(640.0, 420.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let hit = h.app.board.hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel), "640×420 下中栏视图跑出窗口：{:?}", hit.panel);
    // P3c：它不再是浮层，而是侧栏右侧、标签栏下、状态栏上的那块中栏（640 宽 - 左栏 200 = 440）。
    let sidebar = h.app.sidebar.panel_rect;
    assert!(hit.panel.left() >= sidebar.right() - 0.6, "中栏视图应让开左栏：panel={:?} sidebar={:?}", hit.panel, sidebar);
    assert!(hit.panel.height() > 280.0 && hit.panel.height() <= 420.0 - 12.0, "中栏视图高度：{:?}", hit.panel);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_panel"))).is_none() && h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none(), "应是嵌入中栏，不是 Area 浮层");
    for (name, r) in [("关闭", hit.close), ("卡片页签", hit.tab_cards), ("大纲页签", hit.tab_outline), ("前移", hit.move_up), ("后移", hit.move_down), ("撤销", hit.undo), ("打开文档", hit.open)] {
        assert!(hit.panel.contains_rect(r), "小窗里「{name}」跑出面板：{r:?} vs {:?}", hit.panel);
        assert!(r.width() >= 24.0 && r.height() >= 24.0, "小窗里「{name}」命中区太小：{r:?}");
    }
    // 页签与右侧按钮之间、各按钮之间不叠
    assert!(hit.tab_outline.right() + 6.0 <= hit.move_up.left(), "页签压到按钮：{:?} vs {:?}", hit.tab_outline, hit.move_up);
    assert!(hit.move_up.right() <= hit.move_down.left() + 0.01 && hit.move_down.right() <= hit.undo.left() + 0.01 && hit.undo.right() <= hit.open.left() + 0.01, "按钮相互叠住：{:?}", hit);
    assert_eq!(h.app.board.grid_cols, 1, "640 宽且左栏展开时中栏内容约 408，只能排 1 列；不硬挤成两列溢出去");
    assert!(h.app.board.cards_painted >= 2 && h.app.board.cards_painted < 5, "一张卡片墙高 136，小视口只应画前几行（实际画 {} 张）", h.app.board.cards_painted);
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "第一章", "前移", "后移", "撤销", "打开文档"] {
        assert!(txt.contains(want), "小窗卡片墙缺「{want}」：\n{txt}");
    }
    // 每张卡都在面板里、两列等宽（Binder 先序：封面、第一卷三章、第二卷第四章）
    let cover = card_rect(&h, "封面.md");
    let c1 = card_rect(&h, "第一卷/第一章.md");
    let c2 = card_rect(&h, "第一卷/第二章.md");
    assert!((cover.width() - 396.0).abs() < 0.8 && (c1.width() - 396.0).abs() < 0.8 && (c2.width() - 396.0).abs() < 0.8, "窄中栏单列卡宽应吃满约 396：{cover:?} / {c1:?} / {c2:?}");
    assert!(cover.left() >= hit.panel.left() && cover.right() <= hit.panel.right(), "卡片横向不得越出中栏：{cover:?} vs {:?}", hit.panel);
    assert!(cover.bottom() < c1.top() && (c1.top() - cover.top() - (136.0 + 12.0)).abs() < 0.5, "单列时封面与第一章上下排：{cover:?} vs {c1:?}");
    assert!((c2.top() - c1.top() - (136.0 + 12.0)).abs() < 0.5, "第二章应排在下一行：{c2:?} vs {c1:?}");
    // 小窗里一屏放不下 5 张（2 列 × 3 排，要滚动）；卡片墙和 show_rows 一样多画一行视口缓冲（被滚动区裁掉）。
    // 整张落在面板里的可见卡至少是第一排两张（封面 + 第一章）；任何一张都不横向越出面板。
    let fully: usize = h.app.board.hits.cards.iter().filter(|(_, r)| hit.panel.contains_rect(*r)).count();
    assert!(fully >= 1, "小窗第一张卡应完整可见：{fully}");
    for (_, r) in &h.app.board.hits.cards {
        assert!(r.left() >= hit.panel.left() && r.right() <= hit.panel.right(), "卡片横向越出面板：{r:?} vs {:?}", hit.panel);
    }
    assert!(hit.panel.contains_rect(cover), "第一张卡应完整可见：{cover:?} vs {:?}", hit.panel);
    assert!(hit.panel.left() <= c1.left() && c1.right() <= hit.panel.right(), "第二张横向仍在栏内（纵向可被滚动区裁）：{c1:?}");

    // 大纲视图：五篇都在小窗里画得下，表头与按钮不被挤出去
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(4);
    let hit2 = h.app.board.hits.clone();
    assert!(screen.contains_rect(hit2.panel));
    for want in ["标题", "字数", "状态", "修改时间", "第一章", "定稿", "修订", "草稿"] {
        assert!(panel_text(&h, &out).contains(want), "小窗大纲缺「{want}」");
    }
    assert!(hit2.rows.len() >= 5, "小窗大纲至少首屏应见五篇（实际 {}）", hit2.rows.len());
    for (i, (_, r)) in hit2.rows.iter().enumerate() {
        assert!(hit2.panel.intersects(*r), "小窗大纲第 {i} 行超出面板：{r:?}");
    }
    assert!(hit2.panel.contains_rect(hit2.open) && hit2.panel.contains_rect(hit2.close));

    h.tap(Key::Escape);
    rm(&dir);

    // ---- 英文小窗：全 ASCII 夹具 + 收起会露出中文归档标题的侧栏；更长的页签与页脚提示会折行 ----
    let (dir2, project2) = ascii_fixture("small-en");
    let mut h2 = H::new(640.0, 420.0);
    with_project(&mut h2, project2);
    h2.app.sidebar_open = false;
    h2.app.lang = Lang::En;
    h2.app.board_open_panel();
    let out = h2.settle(4);
    let hit3 = h2.app.board.hits.clone();
    let screen2 = Rect::from_min_size(Pos2::ZERO, h2.size);
    assert!(screen2.contains_rect(hit3.panel), "英文小窗卡片墙面板跑出窗口：{:?}", hit3.panel);
    let txt = panel_text(&h2, &out);
    for want in ["Corkboard & Outliner", "Corkboard", "Outliner", "Chapter One", "A handwritten note about the visitor.", "Open document", "Move up", "Esc returns to the editor"] {
        assert!(txt.contains(want), "英文小窗卡片墙缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文小窗卡片墙夹了中文：\n{txt}");
    assert_eq!(h2.app.board.grid_cols, 2, "小窗英文卡片也是 2 列");
    // 点「Outliner」页签切到大纲：四列 + 页脚长提示都放得进小窗
    let tab_outline = hit3.tab_outline;
    h2.fresh_click_at(tab_outline.center());
    let out = h2.settle(4);
    assert_eq!(h2.app.board.view, BoardView::Outliner);
    let hit4 = h2.app.board.hits.clone();
    assert!(screen2.contains_rect(hit4.panel), "英文小窗大纲面板跑出窗口：{:?}", hit4.panel);
    for (name, r) in [("Close", hit4.close), ("Open document", hit4.open), ("Move up", hit4.move_up), ("Move down", hit4.move_down), ("Undo", hit4.undo), ("Corkboard tab", hit4.tab_cards), ("Outliner tab", hit4.tab_outline)] {
        assert!(hit4.panel.contains_rect(r), "英文小窗里「{name}」跑出面板：{r:?} vs {:?}", hit4.panel);
    }
    // 页签与按钮不叠（英文名字更长）
    assert!(hit4.tab_outline.right() + 4.0 <= hit4.move_up.left() + 0.01, "英文小窗页签压到按钮：{:?} vs {:?}", hit4.tab_outline, hit4.move_up);
    let txt = panel_text(&h2, &out);
    for want in ["Corkboard & Outliner", "Outliner", "Title", "Words", "Status", "Modified", "Open document", "Move up", "Esc returns to the editor"] {
        assert!(txt.contains(want), "英文小窗大纲缺「{want}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文小窗大纲夹了中文：\n{txt}");
    h2.tap(Key::Escape);
    rm(&dir2);
}


// ============================================================ IME 组合期间 Esc / Enter 不关面板、不提交（docs/44 J2）

#[test]
fn ime_composition_keeps_board_open_on_esc_and_enter() {
    let (dir, project) = fixture("ime");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let selected_before = h.app.board.selected.clone();
    // 模拟输入法正在组合（预编辑串非空）：Esc / Enter 应归 IME，面板不关、文档不打开
    // （无头环境没有真 IME：编辑器每帧从 ime_preedit_egui 续上预编辑串，两处都要设，才模拟得出「正在组合」）
    h.app.ime_preedit = "yu'ye".to_string();
    h.app.ime_preedit_egui = "yu'ye".to_string();
    h.tap(Key::Escape);
    assert!(h.app.board_open, "输入法组合期间 Esc 不该关闭面板");
    h.tap(Key::Enter);
    assert!(h.app.board_open, "输入法组合期间 Enter 不该提交 / 打开文档");
    assert_eq!(h.app.board.selected, selected_before);
    assert_eq!(active_file(&h), None, "组合中的 Enter 不该在后台打开任何稿子");
    assert!(!h.app.board.hits.cards.is_empty(), "面板应还在画");
    // 组合结束：Esc 恢复关闭
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.tap(Key::Escape);
    assert!(!h.app.board_open, "组合结束后 Esc 应正常关闭面板");
    rm(&dir);
}

// ============================================================ P2 墨色 kit 面板级验收（2026-12-15）

fn kit_board_rects(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) => acc.push((r.rect, r.fill)),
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

/// 卡片/大纲页的 kit 落地：
/// - 页签（kit::capsule）：选中 cards = accent_sel（悬停仍是 accent_sel）；未选 outline hover 是中性墨 7%
///   （旧实现是 accent_wash），focus 是 accent_wash + 左缘 2pt accent 条；
/// - 「打开文档」墨印主按钮：无选中时禁用 = 向纸退 55%；选中存在文档后 = ink；键盘焦点外圈 accent_wash 光环；
/// - 文字按钮（前移/后移/撤销 → kit Ghost）：静止无底 ink_dim；hover 中性墨 7%（旧实现 accent_wash）；
///   pressed 13%；focus accent_wash + 条；不可用的前移只留字不画底。
#[test]
fn kit_states_drive_board_tabs_primary_and_text_buttons() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let surface = theme::surface();
    let ink = theme::ink();
    let paper = theme::paper();
    let hits = h.app.board.hits.clone();
    assert!(hits.tab_cards.width() > 0.0 && hits.tab_outline.width() > 0.0, "页签应已画出");
    assert!(hits.open.width() > 0.0, "打开文档按钮应已画出");

    // 静止：默认选中「卡片」→ accent_sel；未选「大纲」无底
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_cards && *c == theme::accent_sel()), "选中页签静止 = accent_sel");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_outline && *c == theme::accent_sel()), "未选页签不应有选中底色");
    // 悬停未选「大纲」：中性墨 7%，绝不再是 accent_wash
    let out = h.hover_at(hits.tab_outline.center());
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_outline && *c == theme::mix(surface, ink, 0.07)), "未选页签 hover = mix(surface, ink, 7%)");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_outline && *c == theme::accent_wash()), "未选页签 hover 不许是 accent_wash");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_cards && *c == theme::accent_sel()), "悬停别项不冲掉已选页签的 accent_sel");
    // 悬停已选「卡片」：仍是 accent_sel（选中压过 hover）
    let out = h.hover_at(hits.tab_cards.center());
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_cards && *c == theme::accent_sel()), "已选页签被 hover 时仍是 accent_sel");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_cards && *c == theme::mix(surface, ink, 0.07)), "已选页签 hover 不换中性底");
    // 键盘焦点给未选「大纲」：accent_wash + 左缘 accent 条
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f23_board_tab_outline")));
    let out = h.idle();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_outline && *c == theme::accent_wash()), "未选页签 focus = accent_wash");
    let bar = Rect::from_min_size(Pos2::new(hits.tab_outline.left() + 2.0, hits.tab_outline.center().y - (hits.tab_outline.height() - 6.0) * 0.5), Vec2::new(2.0, hits.tab_outline.height() - 6.0));
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == bar && *c == theme::accent()), "未选页签 focus 应有 2pt accent 左缘条");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.tab_cards && *c == theme::accent_sel()), "焦点移到大纲不改变选中页签");

    // 清掉默认选中（打开面板时会自动选上当前/首篇稿）：主按钮禁用（向纸退 55% 的墨块）；前移/后移/撤销都不可用（幽灵无底）
    h.app.board.selected = None;
    let out = h.idle();
    let hits = h.app.board.hits.clone();
    assert!(h.app.board.selected.is_none(), "前提：没有选中稿子");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open && *c == theme::mix(ink, paper, 0.55)), "无选中时打开文档禁用 = mix(ink, paper, 55%)");
    for r in [hits.move_up, hits.move_down, hits.undo] {
        assert!(!kit_board_rects(&out).iter().any(|(x, _)| *x == r && x.width() == r.width()), "禁用文字按钮不应画底：{r:?}");
    }

    // 点第一张卡选中它：「打开文档」变可用墨块；前移不可用、后移可用；撤销仍不可用
    let first_card = card_rect(&h, "第一卷/第一章.md");
    let _ = h.click_at(first_card.center());
    let out = h.idle();
    let hits = h.app.board.hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open && *c == ink), "选中存在的稿子后打开文档 = 可用墨印主按钮");
    assert!(!kit_board_rects(&out).iter().any(|(r, _)| *r == hits.move_up), "第一张不能前移：幽灵禁用不画底");
    // 悬停「后移」：中性墨 7% + ink 字；旧实现是 accent_wash
    let out = h.hover_at(hits.move_down.center());
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.move_down && *c == theme::mix(surface, ink, 0.07)), "后移 hover = mix(surface, ink, 7%)");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == hits.move_down && *c == theme::accent_wash()), "后移 hover 不许是 accent_wash");
    // pressed：13% 中性墨；抬起执行一次真实下移（既有行为）
    let out = h.frame(vec![h.button(hits.move_down.center(), true)]);
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.move_down && *c == theme::mix(surface, ink, 0.13)), "后移 pressed = mix(surface, ink, 13%)");
    let _ = h.frame(vec![h.button(hits.move_down.center(), false)]);
    let _ = h.settle(4);
    assert!(h.app.board.undo_move.is_some(), "真实点「后移」仍应生效并留下可撤销记录");

    // 键盘焦点：给「打开文档」→ 墨底 ink + 外圈 accent_wash 光环（expand 2.0）；给可用文字按钮「撤销」→ accent_wash + 条
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let hits = h.app.board.hits.clone();
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f23_board_open")));
    let out = h.idle();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open && *c == ink), "主按钮 focus 时底仍为 ink");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open.expand(lumen_gui::ui::kit::HALO) && *c == theme::accent_wash()), "主按钮 focus 应有 accent_wash 外圈光环");
    let hits = h.app.board.hits.clone();
    assert!(hits.undo.width() > 0.0, "撤销按钮应仍在");
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f23_board_undo")));
    let out = h.idle();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.undo && *c == theme::accent_wash()), "可用的撤销文字按钮 focus = accent_wash");
    let bar = Rect::from_min_size(Pos2::new(hits.undo.left() + 2.0, hits.undo.center().y - (hits.undo.height() - 6.0) * 0.5), Vec2::new(2.0, hits.undo.height() - 6.0));
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == bar && *c == theme::accent()), "文字按钮 focus 应有 2pt accent 左缘条");
    rm(&dir);
}

// ============================================================ P3c：顶栏可见「正文 | 卡片 | 大纲」直接切中栏 L2；不丢稿、不写盘、操作仍有效

#[test]
fn visible_topbar_switch_walks_three_views_and_preserves_the_open_document() {
    let (dir, project) = fixture("p3c-switch");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第二章.md");
    // 在编辑器里有未保存改动：后面无论怎么切视图，字节/光标/选区/脏标志/当前文档都必须原样。
    h.type_text("添");
    assert!(h.app.doc().dirty, "夹具：先在正文里有一处未保存改动");
    let disk_before = read_bytes(&dir, "第一卷/第二章.md");
    assert_eq!(disk_before, CH2.as_bytes(), "夹具：未保存改动只应在内存");
    let d = h.app.doc();
    let before_text = d.buffer.slice(0..d.buffer.len_bytes()).to_string();
    let before_cursor = d.cursor;
    let before_anchor = d.anchor;
    let before_active = h.app.active;
    let before_title = d.title.clone();
    let before_dirty = d.dirty;
    let before_docs = h.app.docs.len();
    assert!(before_text.contains("添"), "未保存改动应已在缓冲区：{before_text:?}");
    let checkout = |h: &H| -> (String, usize, Option<usize>, usize, String, bool) {
        let d = h.app.doc();
        (
            d.buffer.slice(0..d.buffer.len_bytes()).to_string(),
            d.cursor,
            d.anchor,
            h.app.active,
            d.title.clone(),
            d.dirty,
        )
    };
    let expect = (before_text.clone(), before_cursor, before_anchor, before_active, before_title.clone(), before_dirty);
    let assert_untouched = |h: &H, when: &str| {
        assert_eq!(checkout(h), expect, "{when}：当前文档内容/光标/选区/active/标题/dirty 被视图切换动了");
        assert_eq!(read_bytes(&dir, "第一卷/第二章.md"), disk_before, "{when}：视图切换竟然写了磁盘");
        assert_eq!(h.app.docs.len(), before_docs, "{when}：视图切换不该增减标签");
    };

    // 初始在正文：顶栏分段控件真实画出三段，选中 Editor，几何在标题栏内、互不重叠。
    let out = h.settle(2);
    let sw = h.app.view_switch_hits.clone();
    for (name, r) in [("正文", sw.editor), ("卡片", sw.cards), ("大纲", sw.outline)] {
        assert!(r.width() >= 46.0 && (r.height() - 24.0).abs() < 0.1, "顶栏「{name}」应真实可点：{r:?}");
        assert!(r.top() >= 0.0 && r.bottom() <= theme::TITLE_BAR_H, "顶栏「{name}」应在 36pt 标题栏里：{r:?}");
        assert!(sw.tray.contains_rect(r), "「{name}」应在分段托盘里：{r:?} vs {:?}", sw.tray);
    }
    assert!(sw.editor.right() <= sw.cards.left() && sw.cards.right() <= sw.outline.left(), "三枚按钮应依次排开不叠：{sw:?}");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "初始正文选中：顶栏正文段 accent_sel");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| (*r == sw.cards || *r == sw.outline) && *c == theme::accent_sel()), "未选的卡片/大纲不该亮选中底");
    assert_eq!(h.app.main_view(), MainView::Editor);

    // 点「卡片」：中栏真的换成卡片墙（不是浮层）。它占正文的矩形，侧栏让开，没有 Area/遮罩/Dialog。
    let _ = h.fresh_click_at(sw.cards.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    assert!(h.app.board_open && h.app.board.view == BoardView::Corkboard);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "切到卡片后顶栏卡片段应选中");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()));
    let bh = h.app.board.hits.clone();
    let sidebar = h.app.sidebar.panel_rect;
    assert!(bh.panel.left() >= sidebar.right() - 0.6 && bh.panel.top() >= theme::TITLE_BAR_H + theme::TAB_BAR_H - 0.6, "中栏视图应在侧栏右侧、标签栏下：panel={:?} sidebar={:?}", bh.panel, sidebar);
    assert!(sw.tray.bottom() <= bh.panel.top() + 1.0, "顶栏控件在视图外上方，不压卡片");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_panel"))).is_none() && h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none(), "旧居中 Area/遮罩必须退役");
    assert_eq!(bh.cards.len(), 5, "卡片墙应画出全部五张卡：{:?}", bh.cards.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    for (rel, r) in &bh.cards {
        assert!(bh.panel.contains_rect(*r), "卡片 {rel} 越出中栏：{r:?} vs {:?}", bh.panel);
    }
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"), "进入卡片视图应预选当前活动文档（当前 rel 不变）");
    assert_untouched(&h, "切入卡片视图后");
    let full = painted_text(&out);
    assert!(full.contains("卡片与大纲") && full.contains("第二章"), "应画出卡片墙内容");

    // 点「大纲」：同一中栏换成四列大纲表；选中的还是当前文档；顶栏选中段跟着走。
    let _ = h.fresh_click_at(h.app.view_switch_hits.outline.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Outliner);
    assert!(h.app.board_open && h.app.board.view == BoardView::Outliner);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.outline && *c == theme::accent_sel()), "切到大纲后顶栏大纲段应选中");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "切走后卡片段不再选中");
    let bh = h.app.board.hits.clone();
    assert!(bh.rows.len() >= 5, "大纲表应画出五篇：{:?}", bh.rows.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"), "大纲视图保留同一个选中 rel");
    let txt = panel_text(&h, &out);
    for want in ["卡片与大纲", "大纲", "标题", "字数", "状态", "修改时间", "第二章"] {
        assert!(txt.contains(want), "中栏大纲缺「{want}」：\n{txt}");
    }
    assert_untouched(&h, "切到大纲视图后");

    // 中栏内部子页签仍可用：点「卡片」→ 回 Corkboard，同时顶栏选中也同步（两个入口同一真相源）。
    let tab_cards = h.app.board.hits.tab_cards;
    assert!(bh.panel.contains_rect(tab_cards));
    let _ = h.fresh_click_at(tab_cards.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "内部子页签与顶栏应读写同一个 board.view");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "内部切回卡片后顶栏卡片段也亮");
    assert_untouched(&h, "内部子页签切回卡片后");

    // 点「正文」：回编辑器，键盘归还；未保存改动一字未少，接着键入能续在原光标处；磁盘仍未动。
    let _ = h.fresh_click_at(h.app.view_switch_hits.editor.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert!(!h.app.board_open, "点顶栏正文应回编辑器");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "回正文后顶栏正文段选中");
    assert_untouched(&h, "切回正文后");
    h.type_text("续");
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert!(after.contains("续") && after.len() > before_text.len(), "回正文后键盘应归编辑器、能继续写：before={before_text:?} after={after:?}");
    assert!(h.app.doc().dirty, "仍是脏文档（没有因为切视图被保存/清理）");
    assert_eq!(read_bytes(&dir, "第一卷/第二章.md"), disk_before, "回到正文继续写也不该偷偷保存");

    // Ctrl+Shift+O 仍可切换，并反映到顶栏：上次的板式视图是卡片 → 打开卡片；再按一次回正文。
    h.key_chord(ctrl_shift(), Key::O);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "Ctrl+Shift+O 打开上次的板式视图（卡片）");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "快捷键切到卡片后顶栏必须同步亮卡片段");
    h.key_chord(ctrl_shift(), Key::O);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Editor, "再按 Ctrl+Shift+O 应回正文");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()));
    rm(&dir);
}
// ============================================================ P3c：顶栏三段窄窗不溢出；键盘可达（焦点环 + Enter/Space）；Esc 回正文

#[test]
fn topbar_view_switch_fits_narrow_windows_and_is_keyboard_operable() {
    // 640×420 中英两种语言：三段都完整可见、在标题栏内、不重叠、不出窗；窄窗英文自动用短标签。
    for (lang, code, width) in [(Lang::Zh, "zh-640", 640.0_f32), (Lang::En, "en-640", 640.0), (Lang::En, "en-600", 600.0)] {
        let mut h = H::new(width, 420.0);
        // 顶栏视图三态只在工程模式出现：窄窗测试也必须有真工程。
        let (ndir, nproject) = fixture(&format!("p3c-narrow-{code}"));
        with_project(&mut h, nproject);
        h.app.lang = lang;
        let out = h.idle();
        let sw = h.app.view_switch_hits.clone();
        let screen = Rect::from_min_size(Pos2::ZERO, h.size);
        assert!(sw.tray.width() >= 120.0 && sw.tray.height() <= theme::TITLE_BAR_H, "{code}: 顶栏分段托盘应真实画出且不高于标题栏：{:?}", sw.tray);
        assert!(screen.contains_rect(sw.tray) && sw.tray.top() >= 0.0 && sw.tray.bottom() <= theme::TITLE_BAR_H + 0.01, "{code}: 托盘应在标题栏内：{:?}", sw.tray);
        assert!(sw.tray.right() <= width - 3.0 * 46.0 - 8.0 + 0.01, "{code}: 托盘不该盖到右侧窗口按钮：{:?}", sw.tray);
        for (v, r) in [(MainView::Editor, sw.editor), (MainView::Corkboard, sw.cards), (MainView::Outliner, sw.outline)] {
            assert!(r.width() >= 44.0 && r.height() >= 22.0, "{code}: {:?} 命中区太小：{r:?}", v);
            assert!(sw.tray.contains_rect(r) && screen.contains_rect(r), "{code}: {:?} 应完整落在托盘/窗口内：{r:?}", v);
        }
        assert!(sw.editor.right() <= sw.cards.left() && sw.cards.right() <= sw.outline.left(), "{code}: 三段不应相互重叠：{sw:?}");
        let txt = texts_in(&out, sw.tray);
        let joined = txt.join("|");
        if lang == Lang::Zh {
            for w in ["正文", "卡片", "大纲"] {
                assert!(txt.iter().any(|t| t == w), "{code}: 顶栏应画出「{w}」，实际 {joined}");
            }
        } else {
            // 宽裕时全称，窄到放不下时自动换短标签；两种都算通过，但必须三枚完整、同一种口径。
            let full_ok = ["Editor", "Corkboard", "Outliner"].iter().all(|w| txt.iter().any(|t| t == w));
            let short_ok = ["Write", "Cards", "Outline"].iter().all(|w| txt.iter().any(|t| t == w));
            assert!(full_ok || short_ok, "{code}: 英文顶栏应画出完整一套标签（全称或窄窗短词），实际 {joined}");
            assert!(!has_cjk(&joined), "英文顶栏分段夹中文：{joined}");
        }
        assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "{code}: 默认选中正文");
        rm(&ndir);
    }

    // 键盘：焦点落在「卡片」→ accent_wash 底 + accent 左缘条；Enter 真切换；
    // 回正文后焦点落「大纲」→ Space 真切换；Esc 按 L2 退路回正文；全程正文缓冲区不被按键污染。
    let (dir, project) = fixture("p3c-kbd");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let draft_before = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    let cards_id = egui::Id::new(("f43_view_switch", 1));
    h.ctx.memory_mut(|m| m.request_focus(cards_id));
    let out = h.idle();
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_wash()), "键盘焦点在「卡片」上应有 accent_wash 底 + 左条");
    let bar = Rect::from_min_size(Pos2::new(sw.cards.left() + 2.0, sw.cards.center().y - (sw.cards.height() - 6.0) * 0.5), Vec2::new(2.0, sw.cards.height() - 6.0));
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == bar && *c == theme::accent()), "焦点应画 2pt accent 左缘条");
    h.tap(Key::Enter);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "聚焦顶栏「卡片」按 Enter 应切到卡片墙");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()));
    // 视图开着时键入仍由板式层收走，不落到隐藏编辑器
    let before_leak = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    h.type_text("漏");
    h.tap(Key::Backspace);
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), before_leak, "卡片视图激活时键入/退格不得漏进隐藏正文");
    // Esc 按 L2 退路回正文（不是关 L3）；键盘归还，正文原样、可续写
    h.tap(Key::Escape);
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert!(!h.app.board_open && h.app.menu_open.is_none());
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), draft_before, "Esc 回正文后未保存的缓冲区不应被重置");
    h.type_text("写");
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_ne!(after, draft_before, "Esc 回正文后键入应落到编辑器");

    // Space 激活「大纲」：回到正文后把键盘焦点给顶栏大纲段，Space 切到 Outliner；顶栏选中同步。
    let outline_id = egui::Id::new(("f43_view_switch", 2));
    h.ctx.memory_mut(|m| m.request_focus(outline_id));
    let _ = h.idle();
    h.tap(Key::Space);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Outliner, "聚焦顶栏「大纲」按 Space 应切到大纲表");
    assert!(h.app.board_open && h.app.board.view == BoardView::Outliner);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.outline && *c == theme::accent_sel()), "Space 激活后大纲段应选中");
    assert!(h.app.board.hits.rows.len() >= 4, "大纲表应有真实行：{:?}", h.app.board.hits.rows.len());
    let _ = h.fresh_click_at(sw.editor.center());
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    rm(&dir);
}

// ============================================================ P3c：空工程仍可切板式视图，再点正文回来；切换不写 manifest/正文

#[test]
fn topbar_views_work_from_empty_project_and_return_to_editor_without_writing() {
    let dir = tmpdir("p3c-empty");
    let project = Project::create(&dir, "Empty P3c").unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let manifest_before = manifest_text(&dir);
    let draft_before = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    let _ = h.fresh_click_at(h.app.view_switch_hits.outline.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Outliner);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.outline && *c == theme::accent_sel()));
    let txt = panel_text(&h, &out);
    assert!(txt.contains("还没有文档") && txt.contains("卡片与大纲"), "空工程在大纲视图也应有空态说明而不是弹窗：\n{txt}");
    assert!(h.app.board.hits.rows.is_empty() && h.app.board.hits.cards.is_empty());
    assert_eq!(manifest_text(&dir), manifest_before, "切到空大纲不该写 manifest");
    let _ = h.fresh_click_at(h.app.view_switch_hits.editor.center());
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), draft_before, "空态切换来回也不动当前稿子");
    assert_eq!(manifest_text(&dir), manifest_before);
    rm(&dir);

    // 稿纸态（欢迎起页）：点顶栏「卡片」先转工作室态并让中栏显示视图；点「正文」回来仍是从前那张空白起页，没写坏稿子。
    let mut hw = H::new(1280.0, 800.0);
    let (wdir, wproject) = fixture("p3c-welcome");
    with_project(&mut hw, wproject);
    {
        let d = hw.app.doc_mut();
        d.show_welcome = true;
        d.buffer = DocBuffer::from_text(String::new());
        d.title = "未命名.md".to_string();
        d.dirty = false;
    }
    let _ = hw.settle(3);
    let sw = hw.app.view_switch_hits.clone();
    assert!(sw.editor.width() > 0.0, "稿纸态也应有常显的顶栏视图切换");
    let _ = hw.fresh_click_at(sw.cards.center());
    let _ = hw.settle(4);
    assert_eq!(hw.app.main_view(), MainView::Corkboard, "稿纸态点顶栏卡片应切到工作室中栏视图");
    assert!(hw.app.board_open && hw.app.board.hits.panel.width() > 600.0);
    assert_eq!(hw.app.doc().buffer.len_bytes(), 0, "从稿纸态切视图不该往空白稿里写东西");
    let sw = hw.app.view_switch_hits.clone();
    let _ = hw.fresh_click_at(sw.editor.center());
    let _ = hw.settle(4);
    assert_eq!(hw.app.main_view(), MainView::Editor);
    assert!(hw.app.doc().show_welcome && hw.app.doc().buffer.len_bytes() == 0, "切回正文应还是那张空白起页");
    let sw = hw.app.view_switch_hits.clone();
    let out = hw.idle();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "回稿纸态顶栏正文段仍选中");
    rm(&wdir);
}
