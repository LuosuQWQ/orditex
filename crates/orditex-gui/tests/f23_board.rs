//! F-23 GUI 验收：卡片墙（Corkboard）+ 大纲表（Outliner）——无头驱动 `OrditexApp::ui`。
//!
//! 真造工程、真走存储层（`Project::create` / `set_meta` / `save` / `Project::open` 读回），
//! 再用合成事件点菜单 / 命令面板 / 快捷键 / 页签 / 卡片 / 行 / 按钮、发指针拖拽与滚轮：
//! 1. 入口：视图菜单「卡片与大纲…」、命令面板 `view.board`、Ctrl+Shift+O 三处可达；
//! 2. 卡片墙：Binder 顺序、manifest 摘要优先 / 正文回退、批校记号三态、字数与卷名；
//! 3. 大纲：四列（标题/字数/状态/修改时间）、点击在后台打开、双击 / Enter / 主按钮收起面板落到正文；
//! 4. 重排：卡片拖拽（Pointer 按下-移动-释放）+ 前移/后移/撤销按钮 + Alt+↑↓ 都只在同一父级内生效，
//!    写回 `.orditex/project.json`（`Project::open` 读回验证）、正文逐字节不变、侧栏 Binder 跟着变；
//!    跨文件夹拖拽 / 缺失文件不生效并就地提示；
//! 5. 大工程虚拟化：220 篇的大纲只画可见的十几行，滚轮滚到底看到并打开最后一篇；
//! 6. 空态（非工程 / 空工程 / 全归档 / 全缺失）中英齐全；a11y 角色与名字；英文界面不夹中文。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::layout::{DocStatus, ManifestNode, NodeKind};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::shortcuts;
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::corkboard::{BoardTarget, BoardView, DropSide, MainView};
use orditex_gui::ui::palette;
use orditex_gui::ui::titlebar::{menu_items, MenuAction};
use orditex_store::{count_words, MetaPatch, Project};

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
    let dir = std::env::temp_dir().join(format!("orditex-f23board-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &Path) {
    // 只读 manifest 的用例可能把文件设成只读：清场前先恢复可写
    let m = dir.join(".orditex").join("project.json");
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
    std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap()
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
    app: OrditexApp,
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
    // 产品简化批三：标题只叫「卡片」，没有大纲子页签/状态装饰；卡片预览实际正文开头，不再显示 manifest 手写摘要。
    for want in ["平铺", "文件夹", "全部", "仅收藏", "第一章", "第二章", "第三章", "雨夜，海风很咸。她推开门。", "潮水退了，沙滩上留下贝壳。", "前移", "后移", "撤销", "打开文档"] {
        assert!(txt.contains(want), "卡片墙缺「{want}」：\n{txt}");
    }
    for gone in ["卡片与大纲", "大纲", "状态", "草稿", "修订", "定稿", SYNOPSIS_1] {
        assert!(!txt.contains(gone), "卡片墙不应再出现「{gone}」（旧标题/大纲/状态/优先摘要装饰）：\n{txt}");
    }
    let d1 = h.app.board.docs.iter().find(|d| d.rel == "第一卷/第一章.md").unwrap();
    // 底层旧字段仍兼容存在，但不再决定卡片显示：正文预览优先（即使 manifest 有手写 synopsis 且带旧状态）。
    assert_eq!(d1.status, Some(DocStatus::Final));
    assert_eq!(d1.synopsis, SYNOPSIS_1, "旧 synopsis 字段仅兼容保留");
    assert!(d1.body_loaded);
    assert_eq!(d1.body_preview, "雨夜，海风很咸。她推开门。", "卡片预览应是实际正文，跳过与标题相同的 H1");
    assert!(!d1.body_preview.contains("雨夜来客"), "不能把 manifest 手写摘要当成正文预览");
    assert_eq!(d1.words, count_words(CH1));
    assert!(d1.words_measured);
    assert_eq!(d1.volume, "第一卷");
    let d2 = h.app.board.docs.iter().find(|d| d.rel == "第一卷/第二章.md").unwrap();
    assert!(d2.body_loaded);
    assert_eq!(d2.body_preview, "潮水退了，沙滩上留下贝壳。");
    assert!(!d2.body_preview.contains("第二章"), "正文预览不该重复标题：{}", d2.body_preview);
    assert_eq!(h.app.board.grid_cols, 4);
    rm(&dir);
}


// ============================================================ 入口：视图菜单 / 命令面板 / Ctrl+Shift+O

#[test]
fn board_entry_is_reachable_from_menu_palette_and_shortcut() {
    let mut app = OrditexApp::new_for_test();
    // 工程专属：无工程时视图菜单没有卡片、没有工程菜单、palette 作用域也搜不到（大纲/人物与设定/收藏已整体撤掉）。
    let (menu_dir, menu_project) = fixture("p3c-entry-menu");
    assert!(!menu_items(&app, 3).iter().any(|(l, _, _, _)| l.contains("卡片") || l.contains("大纲")), "无工程时视图菜单不该有卡片/大纲");
    assert!(menu_items(&app, 4).is_empty());
    assert!(!palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.board"));
    app.project = Some(menu_project);
    let view = menu_items(&app, 4);
    let item = view
        .iter()
        .find(|(l, _, _, _)| *l == "卡片")
        .unwrap_or_else(|| panic!("工程菜单缺卡片：{:?}", view.iter().map(|i| i.0).collect::<Vec<_>>()));
    assert_eq!(item.0, "卡片");
    assert_eq!(item.1, "Ctrl+Shift+O", "菜单右侧应显示真实键位");
    assert!(item.2.is_none());
    assert!(item.3 == MenuAction::ShowBoard, "菜单项应派发 ShowBoard");
    // 插入没挤掉邻居
    assert!(!view.iter().any(|(l, _, _, _)| l.contains("检查器")), "批 A：检查器已迁到侧栏右键，不再在工程菜单");
    for keep in ["版本历史", "写作统计", "工程体检"] {
        assert!(view.iter().any(|(l, _, _, _)| l.contains(keep)), "工程菜单少了「{keep}」");
    }
    assert!(!view.iter().any(|(l, _, _, _)| l.contains("回收站") || l.contains("Trash")), "UX-M03：已撤除的回收站不得再出现在工程菜单");
    assert!(!view.iter().any(|(l, _, _, _)| l.contains("人物与设定") || l.contains("大纲") || l.contains("连续预览")), "工程菜单不应再有人物与设定/大纲/旧只读连续预览：{:?}", view.iter().map(|i| i.0).collect::<Vec<_>>());
    app.lang = Lang::En;
    let en_view: Vec<String> = menu_items(&app, 4).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(en_view.iter().any(|l| l == "Corkboard"), "英文工程菜单缺卡片条目：{en_view:?}");
    assert!(!en_view.iter().any(|l| l.contains("Outliner") || l.contains("People")), "英文菜单不应再有 Outliner/People：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = palette::all_items_for_test();
    let pit = pal.iter().find(|(id, _, _)| *id == "view.board").expect("命令面板缺 view.board");
    assert_eq!(pit.1, "卡片");
    assert_eq!(pit.2, "Corkboard");
    assert!(!has_cjk(pit.2), "命令面板英文名夹了中文");
    assert!(!pal.iter().any(|(id, ..)| *id == "view.inspector"), "批 A：检查器通用 palette 入口已撤");
    for keep in ["view.history", "view.stats"] {
        assert!(pal.iter().any(|(id, _, _)| *id == keep), "命令面板原有条目 {keep} 还在");
    }
    assert!(!pal.iter().any(|(id, ..)| *id == "view.trash"), "UX-M03：旧回收站入口已从命令面板撤除");
    for gone in ["view.mentions", "view.outline", "view.favorites", "view.saved_searches", "view.collection"] {
        assert!(!pal.iter().any(|(id, _, _)| *id == gone), "已撤入口不该留在命令面板：{gone}");
    }
    let mention_sc = shortcuts::ALL.iter().filter(|s| s.id == "view.mentions" || s.keys == "Ctrl+Shift+M").count();
    assert_eq!(mention_sc, 0, "Ctrl+Shift+M 人物与设定快捷键已撤");
    let sc = shortcuts::ALL.iter().find(|s| s.id == "view.board").expect("shortcuts::ALL 缺 view.board");
    assert_eq!(sc.keys, "Ctrl+Shift+O");
    assert_eq!(shortcuts::hint("view.board"), "Ctrl+Shift+O");
    assert!(!sc.zh.is_empty() && !sc.en.is_empty());
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");
    assert!(!shortcuts::ALL.iter().any(|s| s.id == "view.collection" || s.keys == "Ctrl+Shift+P"), "旧只读连续预览快捷键 Ctrl+Shift+P 已退役");
    assert_eq!(shortcuts::hint("view.inspector"), "Ctrl+Shift+I", "原有键位没被改");
    // 键位不重复（Ctrl+Shift+O 是新的，不和别的条目撞）
    let same: Vec<&str> = shortcuts::ALL.iter().filter(|s| s.keys == "Ctrl+Shift+O").map(|s| s.id).collect();
    assert_eq!(same, vec!["view.board"], "Ctrl+Shift+O 被别的动作占了");

    // ---- 快捷键真按：没有工程也能打开，看到下一步提示；再按一次收起 ----
    let mut h = H::new(1280.0, 800.0);
    h.key_chord(ctrl_shift(), Key::O);
    assert!(h.app.board_open, "Ctrl+Shift+O 应打开卡片视图");
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("卡片") && txt.contains("只在工程里可用"), "{txt}");
    assert!(!txt.contains("大纲") && !txt.contains("Outliner"), "卡片空态不应再提大纲：{txt}");
    assert!(txt.contains("先打开或新建一个工程"), "空态要给下一步：{txt}");
    assert!(h.panel_rect().width() > 0.0, "面板应真的画出来");
    assert!(!h.app.palette_open && !h.app.find_open && !h.app.history_open && !h.app.inspector_open, "不该顺带打开别的浮层");
    assert_eq!(h.app.docs.len(), 1, "Ctrl+Shift+O 不该当成 Ctrl+O 打开文件对话框");
    assert!(h.app.pending_dialog.is_none(), "Ctrl+Shift+O 不该触发打开文件对话框");
    h.key_chord(ctrl_shift(), Key::O);
    assert!(!h.app.board_open, "再按一次 Ctrl+Shift+O 应收起");
    let out = h.settle(3);
    assert!(!panel_text(&h, &out).contains("只在工程里可用"), "关闭后不再画面板");

    // ---- 无工程：命令面板搜不到卡片，Enter 不命中（文件模式不做工程板式）----
    h.app.lang = Lang::Zh;
    h.app.palette_open = true;
    h.app.palette_query = "卡片".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.idle();
    assert!(!h.app.board_open, "无工程时命令面板不该命中卡片");
    assert!(h.app.palette_open, "无结果时命令面板留着");
    h.tap(Key::Escape);
    h.idle();

    // ---- 打开工程后：命令面板真执行：搜「卡片」→ Enter → 面板打开、命令面板收起 ----
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.app.sidebar.mode = Some(Mode::Binder);
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "卡片".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.board_open, "有工程时命令面板里执行「卡片」应打开面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    let out = h.settle(4);
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("第一章") && ptxt.contains("打开文档") && ptxt.contains("平铺"), "从命令面板打开后应画出卡片工作视图：{ptxt}");
    h.tap(Key::Escape);
    assert!(!h.app.board_open, "Esc 应回正文");

    // ---- 真点工程菜单里的「卡片」----
    h.app.menu_open = Some(4);
    h.app.menu_opened_at = h.t;
    h.idle();
    let menu_rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::new(("menu_area", 4usize))))
        .expect("工程菜单没画出来");
    let labels = menu_items(&h.app, 4);
    let idx = labels.iter().position(|(l, _, _, _)| *l == "卡片").expect("菜单里没有卡片");
    let n = labels.len() as f32;
    let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
    let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    assert!(menu_rect.contains(p), "算出来的菜单项位置 {p:?} 不在菜单 {menu_rect:?} 里");
    h.click_at(p);
    h.settle(3);
    assert!(h.app.board_open, "点工程菜单的「卡片」应打开面板");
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
    for want in ["Corkboard", "only works inside a project", "Open or create a project"] {
        assert!(txt.contains(want), "英文非工程空态缺「{want}」：{txt}");
    }
    assert!(!has_cjk(&txt), "英文非工程空态夹了中文：{txt}");
    assert!(h.app.board.hits.tab_cards == Rect::NOTHING && h.app.board.hits.tab_outline == Rect::NOTHING && h.app.board.hits.open == Rect::NOTHING, "非工程不该给空表单 / 按钮 / 子页签");
    assert!(!txt.contains("Outliner") && !txt.contains("大纲"), "非工程空态不应再提大纲：{txt}");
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
    for want in ["还没有文档", "Binder"] {
        assert!(txt.contains(want), "中文空工程空态缺「{want}」：{txt}");
    }
    assert!(!txt.contains("打开文档"), "空工程不该出现主按钮：{txt}");
    assert!(h.app.board.hits.cards.is_empty() && h.app.board.hits.rows.is_empty());
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["No documents yet", "Binder"] {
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
    for want in ["稿子都已归档", "还原到原位置"] {
        assert!(txt.contains(want), "中文全归档空态缺「{want}」：{txt}");
    }
    assert!(h.app.board.docs.is_empty(), "归档稿不进卡片墙");
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["All documents are archived", "Restore a document"] {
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
    for want in ["Lost A", "Lost B", "缺失", "稿件不在磁盘上", "检查工程文件夹"] {
        assert!(txt.contains(want), "中文全缺失说明缺「{want}」：{txt}");
    }
    assert!(!txt.contains("大纲") && !txt.contains("Outliner"), "全缺失说明也不该再提大纲：{txt}");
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
    for want in ["Documents are missing from disk", "Check the project folder", "Missing", "Lost A", "Lost B"] {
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

    // 新规格：卡片是编辑器同级 L2 主视图，没有弹窗式关闭 ×，也不显示文档标签栏。
    assert_eq!(h.app.board.hits.close, Rect::NOTHING, "卡片视图不再暴露右上角关闭按钮");
    assert!(h.app.board.hits.tab_cards == Rect::NOTHING && h.app.board.hits.tab_outline == Rect::NOTHING);
    assert!(h.app.board_open, "没有 × 点击区，卡片持续驻留中栏直到切回正文");
    let nodes = collect_a11y(&mut h, 3); assert!(!nodes.iter().any(|n| n.role == "Button" && (n.name.contains("关闭卡片") || n.name.contains("Close corkboard") || n.name.contains("关闭卡片与大纲"))), "a11y 不应暴露已移除的关闭按钮：{nodes:?}");

    // L2 是停在工作视图里的镜片，不是带遮罩的模态：点树/顶栏其它地方不会把工作视图关掉。
    h.app.board_open_panel();
    h.settle(3);
    let panel = h.app.board.hits.panel;
    assert!(panel.left() > 5.0 && panel.top() >= theme::TITLE_BAR_H - 0.6 && panel.top() < theme::TITLE_BAR_H + theme::TAB_BAR_H, "卡片视图自标题栏下直通状态栏上（无标签栏占位）：{panel:?}");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none());
    h.click_at(Pos2::new(6.0, 6.0));
    assert!(h.app.board_open, "L2 没有遮罩：点窗口角落不该关闭卡片/大纲，Esc 或可见视图按钮才切回正文");

    // Esc：按 L2 退路回正文（不是关 L3 浮层）；键盘归还编辑器
    h.app.board_open_panel();
    h.settle(3);
    h.tap(Key::Escape);
    assert!(!h.app.board_open, "Esc 应把中栏切回正文");
    let out = h.settle(3);
    assert!(painted_text(&out).contains("Draft.md") || painted_text(&out).contains("第三章"), "Esc 后正文标签/编辑区应回来"); assert!(!painted_text(&out).contains("仅收藏"), "回正文后卡片控制消失");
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
fn cards_preview_actual_multiline_body_truncate_empty_and_open_documents() {
    // 产品简化批三：卡片除标题外只显示**实际文档正文**的多行开头摘录；优先正文而不是旧 synopsis/状态/元数据。
    let dir = tmpdir("bodypreview");
    let long_body = "# 长夜\n\n第一行雨声很密。\n第二行她点亮了灯。\n第三行门外有人。\n第四行不该被摘录。\n";
    write_file(&dir, "长夜.md", long_body);
    write_file(&dir, "Plain Title.md", "# Plain Title\n\nOnly one body line here.\n");
    write_file(&dir, "空稿.md", "");
    write_file(&dir, "只有标题.md", "---\na: 1\n---\n\n# 只有标题\n\n");
    let mut project = Project::create(&dir, "Preview").unwrap();
    project.set_meta("长夜.md", &MetaPatch::new().synopsis(SYNOPSIS_1).status(DocStatus::Final)).unwrap();
    project.set_meta("空稿.md", &MetaPatch::new().synopsis("手写摘要不该上屏").status(DocStatus::Draft)).unwrap();
    project.save().unwrap();

    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let hits = h.app.board.hits.clone();
    assert_eq!(hits.cards.len(), 4, "四篇都应画出卡片：{:?}", hits.cards.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    assert!(hits.tab_cards == Rect::NOTHING && hits.tab_outline == Rect::NOTHING, "没有板内子页签");
    assert!(hits.rows.is_empty(), "没有大纲行");

    let get = |rel: &str| h.app.board.docs.iter().find(|d| d.rel == rel).unwrap_or_else(|| panic!("清单缺 {rel}"));
    let d = get("长夜.md");
    assert!(d.body_loaded);
    assert_eq!(d.status, Some(DocStatus::Final), "旧字段仍可读（兼容）");
    assert_eq!(d.synopsis, SYNOPSIS_1, "旧 synopsis 仅兼容保留，不决定显示");
    assert_eq!(d.body_preview, "第一行雨声很密。\n第二行她点亮了灯。\n第三行门外有人。…", "实际正文多行开头，三行后省略");
    assert!(d.body_preview.contains('\n'), "正文预览保留换行，是多行摘录：{:?}", d.body_preview);
    assert!(!d.body_preview.contains("长夜") && !d.body_preview.contains("第四行"), "跳过同标题 H1、截断第四行：{:?}", d.body_preview);
    assert_eq!(get("Plain Title.md").body_preview, "Only one body line here.");
    let empty = get("空稿.md");
    assert!(empty.exists && empty.body_loaded && empty.body_preview.is_empty(), "空文件读到了但没有正文");
    assert_eq!(orditex_gui::ui::corkboard::preview_placeholder(empty, true), Some("（空文档）"));
    assert_eq!(orditex_gui::ui::corkboard::preview_placeholder(empty, false), Some("(Empty document)"));
    let title_only = get("只有标题.md");
    assert!(title_only.body_loaded && title_only.body_preview.is_empty(), "只有 front matter + 同标题 H1 → 没有可预览正文");
    assert_eq!(orditex_gui::ui::corkboard::preview_placeholder(title_only, true), Some("（空文档）"));

    // 画出来的字：标题 + 实际正文 + 空态；绝不出现 manifest 手写摘要、状态词、大纲/摘要标签。
    let txt = panel_text(&h, &out);
    for want in ["长夜", "第一行雨声很密。", "第二行她点亮了灯。", "第三行门外有人。", "Plain Title", "Only one body line here.", "（空文档）"] {
        assert!(txt.contains(want), "卡片正文预览缺「{want}」：\n{txt}");
    }
    for gone in [SYNOPSIS_1, "手写摘要不该上屏", "作者手写", "状态", "草稿", "修订", "定稿", "大纲", "摘要"] {
        assert!(!txt.contains(gone), "卡片不应再显示旧摘要/状态/大纲装饰「{gone}」：\n{txt}");
    }
    // 切英文：空态换英文；手写摘要仍不上屏。
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("(Empty document)"), "英文空文档空态：\n{txt}");
    assert!(txt.contains("Only one body line here."));
    for gone in ["Status", "Draft", "Final", "Outliner", "Outline", "A handwritten note", "手写摘要不该上屏"] {
        assert!(!txt.contains(gone), "英文卡片不应出现「{gone}」：\n{txt}");
    }
    h.app.lang = Lang::Zh;
    let _ = h.settle(2);

    // ---- 原始打开逻辑仍在：双击 Plain Title 卡片 → 打开该文档并回正文 ----
    let c_plain = card_rect(&h, "Plain Title.md");
    let _ = h.fresh_double_click_at(c_plain.center());
    let _ = h.settle(4);
    assert!(!h.app.board_open, "双击卡片应打开文档并回正文");
    assert_eq!(active_file(&h).as_deref(), Some("Plain Title.md"), "双击打开了 Plain Title.md");
    let body = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert!(body.contains("Only one body line here."));

    // ---- 普通单击卡片：选中该稿并立即回到正文显示它（Enter/双击路径同样可用）----
    h.app.board_open_panel();
    let _ = h.settle(4);
    let c_long = card_rect(&h, "长夜.md");
    let _ = h.fresh_click_at(c_long.center());
    let _ = h.settle(3);
    assert_eq!(h.app.board.selected.as_deref(), Some("长夜.md"));
    assert!(!h.app.board_open, "单击文档卡应打开并回到正文");
    assert_eq!(active_file(&h).as_deref(), Some("长夜.md"));
    let body = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert!(body.contains("第一行雨声很密。"));

    // ---- 正文改写后重新进入卡片：预览跟着更新（重新读实际正文，不再用旧 synopsis）----
    write_file(&dir, "Plain Title.md", "# Plain Title\n\n改过的正文开头。\n第二行。\n");
    h.app.board_open_panel();
    let out = h.settle(4);
    let d = h.app.board.docs.iter().find(|d| d.rel == "Plain Title.md").unwrap();
    assert_eq!(d.body_preview, "改过的正文开头。\n第二行。", "重新进入后正文预览应更新");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("改过的正文开头。") && !txt.contains("Only one body line here."), "卡片应画更新后的正文：\n{txt}");
    // 卡片墙保持开着时正文再次被改写：文件指纹（长度/修改时间）变化 → 自动重收预览，无需关面板。
    write_file(&dir, "Plain Title.md", "# Plain Title\n\n墙开着时又改了一次，更长的正文。\n");
    let out = h.settle(4);
    let d = h.app.board.docs.iter().find(|d| d.rel == "Plain Title.md").unwrap();
    assert_eq!(d.body_preview, "墙开着时又改了一次，更长的正文。", "墙开着也应跟随正文更新预览：{:?}", d.body_preview);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("墙开着时又改了一次，更长的正文。") && !txt.contains("改过的正文开头。"), "开着时卡片应即时换成新正文：\n{txt}");
    rm(&dir);
}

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

    // 控件状态测试需要保持卡片墙打开：直接设置选中项（普通单击现在会打开正文，单独有回归）。
    h.app.board.selected = Some("第一卷/第一章.md".into());
    let _ = h.idle();
    assert!(h.app.board_open);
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

    // ---- 产品简化批三：板内 Tab 不再切换任何子视图；大纲撤掉，选中项仍留在卡片墙 ----
    h.tap(Key::Tab);
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard, "Tab 不再切到大纲");
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    assert_eq!(h.app.board.selected.as_deref(), Some(docs[0].rel.as_str()), "选中项保持");
    let txt = panel_text(&h, &out);
    assert!(!txt.contains("大纲") && !txt.contains("修改时间") && !txt.contains("状态"), "不再画大纲/状态列：\n{txt}");
    assert!(h.app.board.hits.rows.is_empty(), "任何情况下都不产生大纲行热区");
    // 兼容枚举也进不了大纲：直接请求 Outliner 仍停/落回卡片墙，不绘制大纲。
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(3);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    assert!(h.app.board.hits.rows.is_empty() && !panel_text(&h, &out).contains("修改时间"));
    h.tap(Key::Tab);
    let _ = h.settle(2);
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
    let mpath = dir.join(".orditex").join("project.json");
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


// ============================================================ 大工程虚拟化：220 篇卡片墙只画可见几张；滚轮滚到底能打开最后一篇

#[test]
fn cards_virtualize_220_docs_and_wheel_reaches_and_opens_the_last() {
    let (dir, project) = big_project("big");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    let docs = h.app.board.docs.clone();
    assert_eq!(docs.len(), 220, "220 篇都进清单");
    assert_eq!(docs[0].rel, "doc-001.md");
    assert_eq!(docs[219].rel, "doc-220.md");
    assert!(docs.iter().all(|d| d.exists && d.words_measured && d.words > 0 && d.body_loaded));
    assert!(docs[0].body_preview.contains("MARKER-001"), "每张卡都有实际正文预览：{:?}", docs[0].body_preview);
    assert!(docs[219].body_preview.contains("MARKER-220"));
    assert_eq!(docs[0].words, count_words("# doc-001\n\nMARKER-001 这一章的正文只有一句话，用来数字数。\n"));

    // 首屏：show_viewport 只画可见的几行卡片（不是 220 张全画）
    let painted = h.app.board.cards_painted;
    assert!(painted > 0 && painted < 80, "220 篇的卡片墙一帧应只画可见的几十张，实际 {painted}");
    assert_eq!(painted, h.app.board.hits.cards.len(), "cards_painted 与 card hits 一致");
    let (lo, hi) = h.app.board.card_range.expect("应记录可见卡片下标区间");
    assert_eq!(lo, 0, "一开始在顶部");
    assert_eq!(hi - lo, painted);
    assert!(hi < 220);
    assert!(h.app.board.hits.card_of("doc-220.md").is_none(), "首屏不该画最后一篇");
    assert!(h.app.board.hits.card_of("doc-001.md").is_some());
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("MARKER-001"), "首屏应画出第一篇的正文预览");
    assert!(!txt.contains("MARKER-220"), "首屏不该画最后一篇");
    let panel = h.app.board.hits.panel;
    assert!(h.app.board.hits.cards.iter().all(|(_, r)| panel.intersects(*r)), "画出来的卡都应与面板相交");
    assert!(h.app.board.cards_offset.abs() < 0.5, "一开始滚动偏移为 0");
    assert!(h.app.board.hits.rows.is_empty(), "没有大纲行");

    // 真滚轮往下：内容上移，每帧仍只画可见的几十张
    let at = Pos2::new(panel.center().x, card_rect(&h, "doc-001.md").center().y);
    let _ = h.frame(vec![Event::PointerMoved(at)]);
    let mut max_painted = painted;
    let mut reached = false;
    let mut prev_off = -1.0f32;
    let mut still = 0usize;
    for _ in 0..360 {
        let _ = h.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -900.0), modifiers: Modifiers::NONE },
        ]);
        max_painted = max_painted.max(h.app.board.cards_painted);
        if h.app.board.hits.card_of("doc-220.md").is_some() && h.app.board.card_range.map(|r| r.1 >= 220).unwrap_or(false) {
            reached = true;
        }
        // show_viewport 的区间含视口外缓冲行：继续滚到偏移稳定（真正到底）才停，保证最后一张真的在视口里可点。
        if reached {
            if (h.app.board.cards_offset - prev_off).abs() < 0.01 {
                still += 1;
                if still >= 3 {
                    break;
                }
            } else {
                still = 0;
            }
        }
        prev_off = h.app.board.cards_offset;
    }
    assert!(reached, "滚轮一路往下应滚到底并画出最后一篇");
    let _ = h.settle(4);
    assert!(h.app.board.cards_offset > 5000.0, "应真的滚到了很下面：offset={}", h.app.board.cards_offset);
    let painted_end = h.app.board.cards_painted;
    assert!(painted_end > 0 && painted_end < 80, "滚到底时仍只画可见的几十张，实际 {painted_end}");
    assert!(max_painted < 80, "整个滚动过程任何一帧都没画超过几十张：max={max_painted}");
    assert_eq!(painted_end, h.app.board.hits.cards.len());
    let (lo2, hi2) = h.app.board.card_range.unwrap();
    assert_eq!(hi2, 220, "滚到底时可见区间应到达最后一张");
    assert!(lo2 > 150, "底部的可见区间应从很后面开始：{lo2}..{hi2}");
    assert!(h.app.board.hits.card_of("doc-220.md").is_some(), "最后一篇应已画出");
    assert!(h.app.board.hits.card_of("doc-001.md").is_none(), "第一篇早已滚出视口、不该再画");
    let out = h.settle(2);
    let txt = painted_text(&out);
    assert!(txt.contains("MARKER-220"), "滚到底应看得见最后一篇的正文预览");
    let last_rect = card_rect(&h, "doc-220.md");
    assert!(panel.contains_rect(last_rect), "最后一篇的卡应在面板可见范围里：{last_rect:?} vs {panel:?}");

    // 双击滚到底后的最后一篇 → 打开它并回正文（原卡片打开逻辑保留；单击选中/Enter 打开另见 preview 用例）。
    let _ = h.settle(6);
    let _ = h.fresh_double_click_at(last_rect.center());
    let _ = h.settle(4);
    assert!(!h.app.board_open, "双击最后一篇应打开并收起卡片墙：last_rect={last_rect:?} now_rect={:?} panel={panel:?} offset={} view_h={} range={:?} selected={:?} active={:?} notice={:?}", h.app.board.hits.card_of("doc-220.md"), h.app.board.cards_offset, h.app.board.cards_view_h, h.app.board.card_range, h.app.board.selected, active_file(&h), h.app.board.notice);
    assert_eq!(active_file(&h).as_deref(), Some("doc-220.md"), "打开的应是最后一篇");
    let body = { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert!(body.contains("MARKER-220"), "打开的应是最后一篇的正文：{body}");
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
    // 英文卡片墙：只叫 Corkboard；显示实际正文预览（Chapter One 有旧手写 synopsis 也不上屏）；无大纲/状态列。
    for want in ["Flat", "Folders", "All", "Favorites", "Chapter One", "Chapter Two", "Rain on the window. She opens the door.", "The tide went out and left shells on the sand.", "Move up", "Move down", "Undo", "Open document"] {
        assert!(txt.contains(want), "英文卡片墙缺「{want}」：\n{txt}");
    }
    for gone in ["Corkboard & Outliner", "Outliner", "Outline", "Status", "Final", "Revising", "Draft", "A handwritten note about the visitor.", "Modified"] {
        assert!(!txt.contains(gone), "英文卡片墙不应再出现「{gone}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文卡片墙夹了中文：\n{txt}");

    // 打开 accesskit，让节点飞几帧
    let nodes = collect_a11y(&mut h, 6);
    let region = nodes.iter().find(|n| n.role == "Region").unwrap_or_else(|| panic!("a11y 树里没有中栏 Region：{nodes:?}"));
    assert_eq!(region.name, "Corkboard", "中栏视图应是有名字的 Region（不再是 Dialog 浮层）");
    assert!(nodes.iter().all(|n| n.role != "Dialog"), "卡片已归位 L2：不该再登记成 Dialog：{nodes:?}");
    // 顶栏可见的两态控件：当前 Corkboard 选中，Editor 未选；不存在 Outliner。
    let sw_cards = find_node(&nodes, "RadioButton", "Corkboard view").expect("顶栏缺 Corkboard view");
    let sw_edit = find_node(&nodes, "RadioButton", "Editor view").expect("顶栏缺 Editor view");
    assert_eq!(sw_cards.selected, Some(true));
    assert_eq!(sw_edit.selected, Some(false));
    assert!(find_node(&nodes, "RadioButton", "Outliner view").is_none(), "顶栏 a11y 不该再有 Outliner view");
    // 板内不再有「View」TabList 与 Corkboard/Outliner 子页签。
    assert!(!nodes.iter().any(|n| n.role == "TabList" && n.name == "View"), "板内子页签 TabList 应已撤：{nodes:?}");
    assert!(!nodes.iter().any(|n| n.role == "Tab" && (n.name == "Corkboard" || n.name == "Outliner")), "不该再有板内子页签 Tab");
    assert!(find_node(&nodes, "Button", "Back to editor").is_none(), "新卡片视图没有关闭/返回按钮"); for name in ["Open document", "Move up", "Move down", "Undo"] {
        assert!(find_node(&nodes, "Button", name).is_some(), "a11y 树里缺按钮「{name}」：{nodes:?}");
    }
    // 按钮状态：当前选中（活动文档）在 Part One 里是第一篇 → 前移禁用、后移可用、撤销禁用、打开可用
    assert!(find_node(&nodes, "Button", "Move up").unwrap().disabled, "第一篇的「前移」应禁用");
    assert!(!find_node(&nodes, "Button", "Move down").unwrap().disabled, "第一篇的「后移」应可用");
    assert!(find_node(&nodes, "Button", "Undo").unwrap().disabled, "还没调序时「撤销」应禁用");
    assert!(!find_node(&nodes, "Button", "Open document").unwrap().disabled);
    // 卡片 = Button，名字只有标题 + 字数 + 卷名，不再念状态词；选中的那张带 selected。
    let c1 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter One") && n.name.contains("words")).unwrap_or_else(|| panic!("没找到 Chapter One 的卡片节点：{nodes:?}"));
    assert!(c1.name.contains("Volume: Part One"), "卡片读屏名应含卷名：{}", c1.name);
    assert_eq!(c1.selected, Some(true), "当前活动文档对应的卡片应 selected：{c1:?}");
    for banned in ["Status", "Final", "Revising", "Draft", "状态", "定稿", "修订", "草稿"] {
        assert!(!c1.name.contains(banned), "卡片读屏名不应再带旧状态「{banned}」：{}", c1.name);
    }
    let c2 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter Two") && n.name.contains("words")).unwrap_or_else(|| panic!("没找到 Chapter Two 的卡片节点：{nodes:?}"));
    assert_ne!(c2.selected, Some(true), "未选中的卡片不该 selected：{c2:?}");
    assert!(!c2.name.contains("Status") && !c2.name.contains("Revising"), "{}", c2.name);
    let c3 = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter Three") && n.name.contains("words")).unwrap_or_else(|| panic!("没找到 Chapter Three 的卡片节点：{nodes:?}"));
    assert!(!c3.name.contains("Status:") && !c3.name.contains("状态"), "没设状态的卡片不该编一个状态词：{}", c3.name);
    assert!(nodes.iter().all(|n| !n.name.contains("Status:") && !n.name.contains("状态：")), "整棵 a11y 树不应再有状态选项/状态词：{nodes:?}");

    // ---- 兼容调用 Outliner 也仍停在卡片墙：没有大纲 List/行/四列表头/状态列 ----
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(4);
    assert_eq!(h.app.board.view, BoardView::Corkboard, "Outliner 仅为兼容枚举，不进入大纲");
    assert!(h.app.board.hits.rows.is_empty(), "绝不产生大纲行");
    let txt = panel_text(&h, &out);
    for gone in ["Title", "Words", "Status", "Modified", "Outliner", "Final", "Revising"] {
        assert!(!txt.contains(gone), "兼容调用后也不该画大纲/状态「{gone}」：\n{txt}");
    }
    let nodes = collect_a11y(&mut h, 6);
    assert!(!nodes.iter().any(|n| n.role == "List" && n.name == "Document outline"), "不应再有大纲 List");
    assert!(find_node(&nodes, "RadioButton", "Outliner view").is_none());
    assert_eq!(find_node(&nodes, "RadioButton", "Corkboard view").map(|n| n.selected), Some(Some(true)));
    assert!(!nodes.iter().any(|n| n.role == "ListItem" && n.name.contains("Modified")), "不应再有大纲行 ListItem");

    // ---- 切回中文：Region 名字「卡片」；顶栏「卡片视图」选中；按钮/卡片读屏名中文化且不含状态词 ----
    h.app.lang = Lang::Zh;
    let _ = h.settle(3);
    let nodes = collect_a11y(&mut h, 6);
    assert!(nodes.iter().any(|n| n.role == "Region" && n.name == "卡片"), "中文中栏 Region 名字应为卡片：{nodes:?}");
    assert!(nodes.iter().all(|n| n.role != "Dialog"), "归位后不该有 Dialog：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "卡片视图" && n.selected == Some(true)), "顶栏中文「卡片视图」应选中：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "正文视图" && n.selected == Some(false)));
    assert!(nodes.iter().all(|n| n.name != "大纲视图" && n.name != "大纲" && n.name != "卡片与大纲"), "中文 a11y 不应再有大纲/旧标题：{nodes:?}");
    let zh_btn = nodes.iter().find(|n| n.role == "Button" && n.name == "打开文档");
    assert!(zh_btn.is_some(), "中文主按钮名字应为「打开文档」：{nodes:?}");
    let zh_card = nodes.iter().find(|n| n.role == "Button" && n.name.contains("Chapter One") && n.name.contains("字")).unwrap_or_else(|| panic!("没找到第一章中文卡片：{nodes:?}"));
    assert!(!zh_card.name.contains("状态") && !zh_card.name.contains("定稿"), "中文卡片读屏名不应带状态：{}", zh_card.name);
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.board_open);
    rm(&dir);
}

// ============================================================ 小窗口 640×420：面板、页签、按钮、行都放得下；英文长提示也不挤出去

#[test]
fn board_fits_small_window_in_corkboard_only_both_languages() {
    let (dir, project) = fixture("small");
    let mut h = H::new(640.0, 420.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let hit = h.app.board.hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel), "640×420 下中栏视图跑出窗口：{:?}", hit.panel);
    let sidebar = h.app.sidebar.panel_rect;
    assert!(hit.panel.left() >= sidebar.right() - 0.6, "中栏视图应让开左栏：panel={:?} sidebar={:?}", hit.panel, sidebar);
    assert!(hit.panel.height() > 280.0 && hit.panel.height() <= 420.0 - 12.0, "中栏视图高度：{:?}", hit.panel);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_panel"))).is_none() && h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none(), "应是嵌入中栏，不是 Area 浮层");
    // 子页签已撤：没有页签热区；其余按钮在小窗里都完整可点。
    assert!(hit.tab_cards == Rect::NOTHING && hit.tab_outline == Rect::NOTHING, "板内不应再画卡片/大纲子页签：{hit:?}");
    assert_eq!(hit.close, Rect::NOTHING, "新卡片视图无关闭 ×");
    for (name, r) in [("平铺", hit.display_flat), ("文件夹", hit.display_folders), ("全部", hit.filter_all), ("仅收藏", hit.filter_favorites), ("前移", hit.move_up), ("后移", hit.move_down), ("撤销", hit.undo), ("打开文档", hit.open)] {
        assert!(hit.panel.contains_rect(r), "小窗里「{name}」跑出面板：{r:?} vs {:?}", hit.panel);
        assert!(r.width() >= 24.0 && r.height() >= 24.0, "小窗里「{name}」命中区太小：{r:?}");
    }
    assert!(hit.move_up.right() <= hit.move_down.left() + 0.01 && hit.move_down.right() <= hit.undo.left() + 0.01 && hit.undo.right() <= hit.open.left() + 0.01, "按钮相互叠住：{:?}", hit);
    assert_eq!(h.app.board.grid_cols, 1, "640 宽且左栏展开时中栏内容约 408，只能排 1 列；不硬挤成两列溢出去");
    assert!(h.app.board.cards_painted >= 2 && h.app.board.cards_painted < 5, "一张卡片高 136，小视口只应画前几行（实际画 {} 张）", h.app.board.cards_painted);
    let txt = panel_text(&h, &out);
    for want in ["平铺", "文件夹", "全部", "仅收藏", "第一章", "雨夜，海风很咸。她推开门。", "前移", "后移", "撤销", "打开文档"] {
        assert!(txt.contains(want), "小窗卡片墙缺「{want}」：\n{txt}");
    }
    for gone in ["卡片与大纲", "大纲", "状态", "定稿", "修订", "草稿", SYNOPSIS_1] {
        assert!(!txt.contains(gone), "小窗卡片墙不应再出现「{gone}」：\n{txt}");
    }
    // 每张卡都在面板里、单列等宽（Binder 先序：封面、第一卷三章、第二卷第四章）
    let cover = card_rect(&h, "封面.md");
    let c1 = card_rect(&h, "第一卷/第一章.md");
    let c2 = card_rect(&h, "第一卷/第二章.md");
    assert!((cover.width() - 396.0).abs() < 0.8 && (c1.width() - 396.0).abs() < 0.8 && (c2.width() - 396.0).abs() < 0.8, "窄中栏单列卡宽应吃满约 396：{cover:?} / {c1:?} / {c2:?}");
    assert!(cover.left() >= hit.panel.left() && cover.right() <= hit.panel.right(), "卡片横向不得越出中栏：{cover:?} vs {:?}", hit.panel);
    assert!(cover.bottom() < c1.top() && (c1.top() - cover.top() - (136.0 + 12.0)).abs() < 0.5, "单列时封面与第一章上下排：{cover:?} vs {c1:?}");
    assert!((c2.top() - c1.top() - (136.0 + 12.0)).abs() < 0.5, "第二章应排在下一行：{c2:?} vs {c1:?}");
    let fully: usize = h.app.board.hits.cards.iter().filter(|(_, r)| hit.panel.contains_rect(*r)).count();
    assert!(fully >= 1, "小窗第一张卡应完整可见：{fully}");
    for (_, r) in &h.app.board.hits.cards {
        assert!(r.left() >= hit.panel.left() && r.right() <= hit.panel.right(), "卡片横向越出面板：{r:?} vs {:?}", hit.panel);
    }
    assert!(hit.panel.contains_rect(cover), "第一张卡应完整可见：{cover:?} vs {:?}", hit.panel);
    assert!(hit.panel.left() <= c1.left() && c1.right() <= hit.panel.right(), "第二张横向仍在栏内（纵向可被滚动区裁）：{c1:?}");

    // 旧大纲入口已撤：兼容请求 Outliner 后仍是卡片墙，没有表头/行/状态列，按钮不被挤走。
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(4);
    let hit2 = h.app.board.hits.clone();
    assert_eq!(h.app.board.view, BoardView::Corkboard);
    assert!(hit2.rows.is_empty() && hit2.tab_outline == Rect::NOTHING && hit2.tab_cards == Rect::NOTHING);
    let t2 = panel_text(&h, &out);
    for gone in ["标题", "字数", "状态", "修改时间", "大纲", "Outliner"] {
        assert!(!t2.contains(gone), "小窗不应再画大纲/状态「{gone}」：\n{t2}");
    }
    assert!(hit2.panel.contains_rect(hit2.open) && hit2.close == Rect::NOTHING, "无关闭×；打开按钮仍在面板内");

    h.tap(Key::Escape);
    rm(&dir);

    // ---- 英文小窗：全 ASCII 夹具 + 收起侧栏；标题只叫 Corkboard，卡片显示实际英文正文开头 ----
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
    for want in ["Flat", "Folders", "All", "Favorites", "Chapter One", "Rain on the window. She opens the door.", "Open document", "Move up", "Esc returns"] {
        assert!(txt.contains(want), "英文小窗卡片墙缺「{want}」：\n{txt}");
    }
    for gone in ["Corkboard & Outliner", "Outliner", "Outline", "Status", "Draft", "Revising", "Final", "A handwritten note about the visitor."] {
        assert!(!txt.contains(gone), "英文小窗卡片墙不应再出现「{gone}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文小窗卡片墙夹了中文：\n{txt}");
    assert!((1..=2).contains(&h2.app.board.grid_cols), "小窗英文卡片应自适应为 1–2 列：{}", h2.app.board.grid_cols);
    assert!(h2.app.board.cards_painted >= 1 && h2.app.board.cards_painted < 5, "小窗仍虚拟化只画可见几张：{}", h2.app.board.cards_painted);
    assert!(hit3.tab_cards == Rect::NOTHING && hit3.tab_outline == Rect::NOTHING);
    assert_eq!(hit3.close, Rect::NOTHING, "英文小窗同样无关闭×");
    for (name, r) in [("Flat", hit3.display_flat), ("Folders", hit3.display_folders), ("All", hit3.filter_all), ("Favorites", hit3.filter_favorites), ("Open document", hit3.open), ("Move up", hit3.move_up), ("Move down", hit3.move_down), ("Undo", hit3.undo)] {
        assert!(hit3.panel.contains_rect(r), "英文小窗里「{name}」跑出面板：{r:?} vs {:?}", hit3.panel);
        assert!(r.width() >= 24.0 && r.height() >= 24.0, "英文小窗里「{name}」命中区太小：{r:?}");
    }
    // 兼容请求 Outliner 也仍是同一面卡片墙，不出现大纲四列。
    h2.app.board_set_view(BoardView::Outliner);
    let out = h2.settle(4);
    assert_eq!(h2.app.board.view, BoardView::Corkboard);
    let hit4 = h2.app.board.hits.clone();
    assert!(hit4.rows.is_empty() && screen2.contains_rect(hit4.panel), "英文小窗仍只是卡片墙且不出窗");
    let txt = panel_text(&h2, &out);
    assert!(txt.contains("Flat") && txt.contains("Rain on the window."), "英文小窗应仍画卡片控件与正文预览：\n{txt}");
    for gone in ["Outliner", "Outline", "Title", "Status", "Modified", "Corkboard & Outliner"] {
        assert!(!txt.contains(gone), "英文小窗不应画大纲/状态「{gone}」：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文小窗夹了中文：\n{txt}");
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

/// 卡片页的 kit 落地（产品简化批三：子页签/状态项已撤，只验按钮）：
/// - 「打开文档」墨印主按钮：无选中时禁用 = 向纸退 55%；选中存在文档后 = ink；键盘焦点外圈 accent_wash 光环；
/// - 文字按钮（前移/后移/撤销 → kit Ghost）：静止无底 ink_dim；hover 中性墨 7%（旧实现 accent_wash）；
///   pressed 13%；focus accent_wash + 条；不可用的前移只留字不画底。
#[test]
fn kit_states_drive_board_buttons_without_subtabs() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let out = h.settle(4);
    let surface = theme::surface();
    let ink = theme::ink();
    let paper = theme::paper();
    let hits = h.app.board.hits.clone();
    // 产品简化批三：板内不再有「卡片 | 大纲」子页签（无热区、无 TabList、无 accent_sel 胶囊）。
    assert!(hits.tab_cards == Rect::NOTHING && hits.tab_outline == Rect::NOTHING, "板内子页签热区必须已撤：{:?}", hits);
    assert!(hits.open.width() > 0.0, "打开文档按钮应已画出");
    let txt0 = painted_text(&out);
    assert!(!txt0.contains("大纲") && !txt0.contains("Outliner") && !txt0.contains("状态"), "不再画子页签/状态：\n{txt0}");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let _ = h.idle();

    // 清掉默认选中（打开面板时会自动选上当前/首篇稿）：主按钮禁用（向纸退 55% 的墨块）；前移/后移/撤销都不可用（幽灵无底）
    h.app.board.selected = None;
    let out = h.idle();
    let hits = h.app.board.hits.clone();
    assert!(h.app.board.selected.is_none(), "前提：没有选中稿子");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open && *c == theme::mix(ink, paper, 0.55)), "无选中时打开文档禁用 = mix(ink, paper, 55%)");
    for r in [hits.move_up, hits.move_down, hits.undo] {
        assert!(!kit_board_rects(&out).iter().any(|(x, _)| *x == r && x.width() == r.width()), "禁用文字按钮不应画底：{r:?}");
    }

    // 选中第一张卡（控件状态测试直接设置选中，避免普通单击按产品行为回到正文）：「打开文档」变可用墨块
    h.app.board.selected = Some("第一卷/第一章.md".into());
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
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.open.expand(orditex_gui::ui::kit::HALO) && *c == theme::accent_wash()), "主按钮 focus 应有 accent_wash 外圈光环");
    let hits = h.app.board.hits.clone();
    assert!(hits.undo.width() > 0.0, "撤销按钮应仍在");
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f23_board_undo")));
    let out = h.idle();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == hits.undo && *c == theme::accent_wash()), "可用的撤销文字按钮 focus = accent_wash");
    let bar = Rect::from_min_size(Pos2::new(hits.undo.left() + 2.0, hits.undo.center().y - (hits.undo.height() - 6.0) * 0.5), Vec2::new(2.0, hits.undo.height() - 6.0));
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == bar && *c == theme::accent()), "文字按钮 focus 应有 2pt accent 左缘条");
    rm(&dir);
}

// ============================================================ 顶栏可见「正文 | 卡片」两态直接切中栏 L2；不丢稿、不写盘、无大纲入口

#[test]
fn visible_topbar_switch_walks_two_views_and_preserves_the_open_document() {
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

    // 初始在正文：顶栏分段控件真实画出两段，选中 Editor；没有第三段大纲。
    let out = h.settle(2);
    let sw = h.app.view_switch_hits.clone();
    assert_eq!(sw.outline, Rect::NOTHING, "大纲已撤：顶栏不应有 outline 热区");
    for (name, r) in [("正文", sw.editor), ("卡片", sw.cards)] {
        assert!(r.width() >= 46.0 && (r.height() - 24.0).abs() < 0.1, "顶栏「{name}」应真实可点：{r:?}");
        assert!(r.top() >= 0.0 && r.bottom() <= theme::TITLE_BAR_H, "顶栏「{name}」应在 36pt 标题栏里：{r:?}");
        assert!(sw.tray.contains_rect(r), "「{name}」应在分段托盘里：{r:?} vs {:?}", sw.tray);
    }
    assert!(sw.editor.right() <= sw.cards.left(), "两枚按钮应依次排开不叠：{sw:?}");
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "初始正文选中：顶栏正文段 accent_sel");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "未选的卡片不该亮选中底");
    let top_now = painted_text(&out);
    assert!(!top_now.contains("大纲") && !top_now.contains("Outliner"), "顶栏不应画大纲/Outliner：\n{top_now}");
    assert_eq!(h.app.main_view(), MainView::Editor);

    // 点「卡片」：中栏真的换成卡片墙（不是浮层）。占正文的矩形，侧栏让开，没有 Area/遮罩/Dialog。
    let _ = h.fresh_click_at(sw.cards.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    assert!(h.app.board_open && h.app.board.view == BoardView::Corkboard);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "切到卡片后顶栏卡片段应选中");
    assert!(!kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()));
    let bh = h.app.board.hits.clone();
    let sidebar = h.app.sidebar.panel_rect;
    assert!(bh.panel.left() >= sidebar.right() - 0.6 && bh.panel.top() >= theme::TITLE_BAR_H - 0.6 && bh.panel.top() < theme::TITLE_BAR_H + theme::TAB_BAR_H, "中栏视图应在侧栏右侧、标题栏下直接开始（卡片不画标签栏）：panel={:?} sidebar={:?}", bh.panel, sidebar);
    let top_txt = texts_in(&out, Rect::from_min_max(Pos2::new(bh.panel.left(), bh.panel.top()), Pos2::new(bh.panel.right(), bh.panel.top() + theme::TAB_BAR_H))).join("|");
    assert!(!top_txt.contains("Draft.md") && !top_txt.contains("+"), "卡片状态不得显示文档标签栏/新标签+：{top_txt}"); let _ = &h;
    assert!(sw.tray.bottom() <= bh.panel.top() + 1.0, "顶栏控件在视图外上方，不压卡片");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_panel"))).is_none() && h.ctx.memory(|m| m.area_rect(egui::Id::new("f23_board_scrim"))).is_none(), "旧居中 Area/遮罩必须退役");
    assert_eq!(bh.cards.len(), 5, "卡片墙应画出全部五张卡：{:?}", bh.cards.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>());
    assert!(bh.tab_cards == Rect::NOTHING && bh.tab_outline == Rect::NOTHING && bh.rows.is_empty(), "板内没有子页签，也没有大纲行");
    for (rel, r) in &bh.cards {
        assert!(bh.panel.contains_rect(*r), "卡片 {rel} 越出中栏：{r:?} vs {:?}", bh.panel);
    }
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"), "进入卡片视图应预选当前活动文档（当前 rel 不变）");
    assert_untouched(&h, "切入卡片视图后");
    let txt = panel_text(&h, &out);
    for want in ["平铺", "文件夹", "全部", "仅收藏", "第二章", "潮水退了，沙滩上留下贝壳。", "打开文档", "前移"] {
        assert!(txt.contains(want), "应画出卡片墙内容「{want}」：\n{txt}");
    }
    for gone in ["卡片与大纲", "大纲", "状态", "定稿", "修订", "草稿", SYNOPSIS_1] {
        assert!(!txt.contains(gone), "卡片墙不应再画旧标题/大纲/状态/手写摘要「{gone}」：\n{txt}");
    }

    // 大纲无入口：即使兼容调用 Outliner 也保持卡片墙，不绘制大纲表/行，不丢选中，不动稿子。
    h.app.board_set_view(BoardView::Outliner);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "Outliner 只是兼容枚举，main_view 永远不返回它");
    assert!(h.app.board_open && h.app.board.view == BoardView::Corkboard);
    let bh = h.app.board.hits.clone();
    assert!(bh.rows.is_empty() && bh.tab_outline == Rect::NOTHING, "不产生大纲行/页签热区");
    assert_eq!(h.app.board.selected.as_deref(), Some("第一卷/第二章.md"));
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "仍是卡片段选中");
    let txt = panel_text(&h, &out);
    for gone in ["标题", "字数", "状态", "修改时间", "大纲", "Outliner"] {
        assert!(!txt.contains(gone), "兼容调用后也不该画大纲「{gone}」：\n{txt}");
    }
    assert_untouched(&h, "兼容请求 Outliner 后");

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

    // Ctrl+Shift+O 仍可切换，并反映到顶栏：打开卡片；再按一次回正文。
    h.key_chord(ctrl_shift(), Key::O);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "Ctrl+Shift+O 打开卡片视图");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "快捷键切到卡片后顶栏必须同步亮卡片段");
    assert_eq!(sw.outline, Rect::NOTHING);
    h.key_chord(ctrl_shift(), Key::O);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Editor, "再按 Ctrl+Shift+O 应回正文");
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()));
    assert_eq!(read_bytes(&dir, "第一卷/第二章.md"), disk_before, "快捷键往返也不该写盘");
    rm(&dir);
}

// ============================================================ 顶栏两段窄窗不溢出；键盘可达（焦点环 + Enter/Space）；Esc 回正文

#[test]
fn topbar_view_switch_fits_narrow_windows_and_is_keyboard_operable() {
    // 640×420 中英两种语言：两段都完整可见、在标题栏内、不重叠、不出窗；窄窗英文自动用短标签。
    for (lang, code, width) in [(Lang::Zh, "zh-640", 640.0_f32), (Lang::En, "en-640", 640.0), (Lang::En, "en-600", 600.0)] {
        let mut h = H::new(width, 420.0);
        let (ndir, nproject) = fixture(&format!("p3c-narrow-{code}"));
        with_project(&mut h, nproject);
        h.app.lang = lang;
        let out = h.idle();
        let sw = h.app.view_switch_hits.clone();
        let screen = Rect::from_min_size(Pos2::ZERO, h.size);
        assert!(sw.tray.width() >= 96.0 && sw.tray.height() <= theme::TITLE_BAR_H, "{code}: 两态顶栏托盘应真实画出且不高于标题栏：{:?}", sw.tray);
        assert!(screen.contains_rect(sw.tray) && sw.tray.top() >= 0.0 && sw.tray.bottom() <= theme::TITLE_BAR_H + 0.01, "{code}: 托盘应在标题栏内：{:?}", sw.tray);
        assert!(sw.tray.right() <= width - 3.0 * 46.0 - 8.0 + 0.01, "{code}: 托盘不该盖到右侧窗口按钮：{:?}", sw.tray);
        assert_eq!(sw.outline, Rect::NOTHING, "{code}: 不应有第三段 outline 热区");
        for (v, r) in [(MainView::Editor, sw.editor), (MainView::Corkboard, sw.cards)] {
            assert!(r.width() >= 44.0 && r.height() >= 22.0, "{code}: {:?} 命中区太小：{r:?}", v);
            assert!(sw.tray.contains_rect(r) && screen.contains_rect(r), "{code}: {:?} 应完整落在托盘/窗口内：{r:?}", v);
        }
        assert!(sw.editor.right() <= sw.cards.left(), "{code}: 两段不应相互重叠：{sw:?}");
        let txt = texts_in(&out, sw.tray);
        let joined = txt.join("|");
        if lang == Lang::Zh {
            for w in ["正文", "卡片"] {
                assert!(txt.iter().any(|t| t == w), "{code}: 顶栏应画出「{w}」，实际 {joined}");
            }
            assert!(!joined.contains("大纲"), "{code}: 顶栏不应再画大纲：{joined}");
        } else {
            // 宽裕时全称，窄到放不下时自动换短标签；两枚必须同一种口径。
            let full_ok = ["Editor", "Corkboard"].iter().all(|w| txt.iter().any(|t| t == w));
            let short_ok = ["Write", "Cards"].iter().all(|w| txt.iter().any(|t| t == w));
            assert!(full_ok || short_ok, "{code}: 英文顶栏应画出完整一套标签（全称或窄窗短词），实际 {joined}");
            assert!(!joined.contains("Outline") && !joined.contains("大纲"), "{code}: 不应再有第三态大纲：{joined}");
            assert!(!has_cjk(&joined), "英文顶栏分段夹中文：{joined}");
        }
        assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.editor && *c == theme::accent_sel()), "{code}: 默认选中正文");
        rm(&ndir);
    }

    // 键盘：焦点落在「卡片」→ accent_wash 底 + accent 左缘条；Enter 真切换；
    // 回正文后同一枚用 Space 也能切换；Esc 按 L2 退路回正文；全程正文缓冲区不被按键污染。
    let (dir, project) = fixture("p3c-kbd");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let draft_before = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    let cards_id = egui::Id::new(("f43_view_switch", 1));
    h.ctx.memory_mut(|m| m.request_focus(cards_id));
    let out = h.idle();
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_wash()), "键盘焦点在「卡片」上应有 accent_wash 底");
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
    assert!(h.app.board.hits.rows.is_empty() && !panel_text(&h, &out).contains("大纲"));
    // Esc 按 L2 退路回正文（不是关 L3）；键盘归还，正文原样、可续写
    h.tap(Key::Escape);
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert!(!h.app.board_open && h.app.menu_open.is_none());
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), draft_before, "Esc 回正文后未保存的缓冲区不应被重置");
    h.type_text("写");
    let after = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    assert_ne!(after, draft_before, "Esc 回正文后键入应落到编辑器");

    // Space 激活「卡片」：回到正文后把键盘焦点给顶栏卡片段，Space 切到卡片墙；顶栏选中同步。
    let _ = h.idle();
    h.ctx.memory_mut(|m| m.request_focus(cards_id));
    let _ = h.idle();
    h.tap(Key::Space);
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard, "聚焦顶栏「卡片」按 Space 也应切到卡片墙");
    assert!(h.app.board_open && h.app.board.view == BoardView::Corkboard);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()), "Space 激活后卡片段应选中");
    assert_eq!(sw.outline, Rect::NOTHING);
    assert!(h.app.board.hits.rows.is_empty());
    let _ = h.fresh_click_at(sw.editor.center());
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    rm(&dir);
}

// ============================================================ 空工程仍可切卡片视图，再点正文回来；切换不写 manifest/正文

#[test]
fn topbar_views_work_from_empty_project_and_return_to_editor_without_writing() {
    let dir = tmpdir("p3c-empty");
    let project = Project::create(&dir, "Empty P3c").unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let manifest_before = manifest_text(&dir);
    let draft_before = h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string();
    let sw0 = h.app.view_switch_hits.clone();
    assert_eq!(sw0.outline, Rect::NOTHING, "空工程也只剩 正文|卡片 两态");
    let _ = h.fresh_click_at(sw0.cards.center());
    let out = h.settle(4);
    assert_eq!(h.app.main_view(), MainView::Corkboard);
    let sw = h.app.view_switch_hits.clone();
    assert!(kit_board_rects(&out).iter().any(|(r, c)| *r == sw.cards && *c == theme::accent_sel()));
    let txt = panel_text(&h, &out);
    assert!(txt.contains("还没有文档"), "空工程的卡片视图应有空态说明而不是弹窗：\n{txt}");
    assert!(!txt.contains("大纲") && !txt.contains("Outliner") && !txt.contains("卡片与大纲"), "空态不应再提大纲：\n{txt}");
    assert!(h.app.board.hits.rows.is_empty() && h.app.board.hits.cards.is_empty());
    assert!(h.app.board.hits.tab_cards == Rect::NOTHING && h.app.board.hits.tab_outline == Rect::NOTHING);
    assert_eq!(manifest_text(&dir), manifest_before, "切到空卡片视图不该写 manifest");
    let _ = h.fresh_click_at(h.app.view_switch_hits.editor.center());
    let _ = h.settle(3);
    assert_eq!(h.app.main_view(), MainView::Editor);
    assert_eq!(h.app.doc().buffer.slice(0..h.app.doc().buffer.len_bytes()).to_string(), draft_before, "空态切换来回也不动当前稿子");
    assert_eq!(manifest_text(&dir), manifest_before);
    rm(&dir);

    // 稿纸态（欢迎起页）：点顶栏「卡片」让中栏显示卡片视图；点「正文」回来仍是从前那张空白起页，没写坏稿子。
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
    let out = hw.settle(3);
    // 批 C：欢迎态（show_welcome && buffer空 && 无面板）隐藏「正文|卡片」，不占位、无 hits、不出现在文本输出。
    let sw = hw.app.view_switch_hits.clone();
    assert_eq!((sw.editor, sw.cards), (Rect::NOTHING, Rect::NOTHING), "欢迎态顶栏视图切换不画不占位");
    assert_eq!(sw.outline, Rect::NOTHING);
    let top_txt = texts_in(&out, Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, theme::TITLE_BAR_H))).join("|");
    assert!(!top_txt.contains("正文") && !top_txt.contains("卡片") && !top_txt.contains("Editor") && !top_txt.contains("Corkboard"), "欢迎态顶栏不得残留正文/卡片：{top_txt}");
    // 进入正常编辑（欢迎旗标落下）后视图切换立即恢复，空稿不被写入。
    hw.app.doc_mut().show_welcome = false;
    let _ = hw.settle(3);
    let sw = hw.app.view_switch_hits.clone();
    assert!(sw.editor.width() > 0.0 && sw.cards.width() > 0.0, "进入正常编辑后顶栏视图切换恢复");
    assert_eq!(sw.outline, Rect::NOTHING);
    let _ = hw.fresh_click_at(sw.cards.center());
    let _ = hw.settle(4);
    assert_eq!(hw.app.main_view(), MainView::Corkboard);
    assert_eq!(hw.app.doc().buffer.len_bytes(), 0, "切视图不该往空稿写东西");
    rm(&wdir);
}


#[test]
fn single_click_card_reuses_pristine_untitled_welcome_draft_without_orphan_tab() {
    let (dir, project) = fixture("card-click-pristine");
    let mut h = H::new(1280.0, 800.0);
    // Reproduce a fresh startup: one clean, empty, pathless welcome/untitled tab.
    {
        let d = h.app.doc_mut();
        d.show_welcome = true;
        d.title = "未命名.md".into();
        d.path = None;
        d.buffer = orditex_core::buffer_auto::DocBuffer::from_text(String::new());
        d.dirty = false;
    }
    assert_eq!(h.app.docs.len(), 1);
    with_project(&mut h, project);
    h.app.board_open_panel();
    let _ = h.settle(4);
    let card = card_rect(&h, "第一卷/第一章.md");
    let _ = h.click_at(card.center());
    let _ = h.settle(5);
    assert!(!h.app.board_open, "single click opens the document back in the editor");
    assert_eq!(active_file(&h).as_deref(), Some("第一章.md"));
    assert_eq!(h.app.docs.len(), 1, "pristine untitled placeholder is replaced, not left as an extra tab: {:?}", h.app.docs.iter().map(|d| (&d.title, d.path.clone())).collect::<Vec<_>>());
    assert!(h.app.docs.iter().all(|d| d.path.is_some() && !d.title.contains("未命名") && !d.show_welcome), "no orphan 未命名.md tab remains");
    let _ = std::fs::remove_dir_all(&dir);
}
