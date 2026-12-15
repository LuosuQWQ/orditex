//! F-22 GUI 验收：文档元数据 + 检查器 + 侧栏状态记号 + 状态筛选（无头驱动 `LumenApp::ui`）。
//!
//! 真造工程、真走存储层（`Project::set_meta` / `Project::open` 读回磁盘），再用合成事件
//! 点菜单 / 命令面板 / 快捷键 / 表单 / 按钮：写摘要、选状态、填标签和关键词 → 保存 → 重开工程字段都在；
//! 锁定 / 只读文档字段可看、保存被拒且 manifest 不变；非工程给明确下一步；
//! 侧栏行右侧的批校记号三态形状不同、旧文档不画；筛选只影响侧栏显示、切回全部还原。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::layout::DocStatus;
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::{Document, LumenApp};
use lumen_gui::i18n::Lang;
use lumen_gui::shortcuts;
use lumen_gui::sidebar::view::{row_doc_status, MARK_R};
use lumen_gui::sidebar::{MetaFilter, Mode, Row};
use lumen_gui::theme;
use lumen_gui::ui::inspector::{self, status_color, status_tip, InspectorState};
use lumen_gui::ui::palette;
use lumen_gui::ui::titlebar::{menu_items, MenuAction};
use lumen_store::{MetaPatch, Project};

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
    let dir = std::env::temp_dir().join(format!("lumen-f22ui-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

fn write_file(dir: &std::path::Path, rel: &str, text: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, text).unwrap();
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{3000}'..='\u{303f}').contains(&c)
            || ('\u{ff00}'..='\u{ffef}').contains(&c)
    })
}

/// 真工程：两章正文（在「第一卷/」里）+ 一份封面。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "第一卷/第一章.md", "# 第一章\n\n雨夜，海风很咸。她推开门。\n");
    write_file(&dir, "第一卷/第二章.md", "# 第二章\n\n潮水退了。\n");
    write_file(&dir, "封面.md", "# 封面\n\n一本关于雨夜的书。\n");
    let project = Project::create(&dir, "F-22").unwrap();
    (dir, project)
}

/// 只用 ASCII 文件名的工程（英文界面查「有没有夹中文」用）。
fn fixture_ascii(tag: &str, rels: &[(&str, &str)]) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    for (rel, body) in rels {
        write_file(&dir, rel, body);
    }
    let project = Project::create(&dir, "F22 EN").unwrap();
    (dir, project)
}

fn manifest_text(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join(".lumen").join("project.json")).unwrap()
}

fn meta_of(dir: &std::path::Path, rel: &str) -> lumen_core::layout::NodeMeta {
    Project::open(dir).unwrap().node(rel).expect("重开工程后节点还在").meta.clone()
}

// ============================================================ 帧驱动 harness（照 f24 / f20 的最小版）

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

    fn hover_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        self.idle()
    }

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.hover_at(p);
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

    fn area(&self, id: &str) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }
}

/// 工程装进 app（Binder 模式、展开「第一卷」）。
fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

/// 真从磁盘打开一份文档并设为活动标签。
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
    texts_in(out, h.app.inspector.hits.panel).join("\n")
}

fn sidebar_text(h: &H, out: &FullOutput) -> String {
    texts_in(out, h.app.sidebar.panel_rect).join("\n")
}

fn toast_texts(h: &H) -> Vec<String> {
    h.app.toasts.iter().map(|t| t.text.clone()).collect()
}

/// 区域里画了哪些记号形状：(圆环/圆点总数, 实心圆数, 多边形路径数)。
/// 草稿 = 空心圈 (1,0,0)；修订 = 圈 + 右半圆路径 (1,0,1)；定稿 = 实心圆 (1,1,0)；没有状态 = (0,0,0)。
fn marks_in(out: &FullOutput, area: Rect) -> (usize, usize, usize) {
    // 只看行右侧 60px 的页边槽：行首的展开三角（也是个 Path）/ 图标不算记号
    let area = Rect::from_min_max(Pos2::new(area.right() - 60.0, area.top()), area.max);
    fn walk(shape: &egui::Shape, area: Rect, circles: &mut usize, filled: &mut usize, paths: &mut usize) {
        match shape {
            egui::Shape::Circle(c) => {
                if area.contains(c.center) {
                    *circles += 1;
                    if c.fill != egui::Color32::TRANSPARENT && c.fill.a() > 0 {
                        *filled += 1;
                    }
                }
            }
            egui::Shape::Path(p) => {
                if !p.points.is_empty() {
                    let cx = p.points.iter().map(|q| q.x).sum::<f32>() / p.points.len() as f32;
                    let cy = p.points.iter().map(|q| q.y).sum::<f32>() / p.points.len() as f32;
                    if area.contains(Pos2::new(cx, cy)) {
                        *paths += 1;
                    }
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, circles, filled, paths);
                }
            }
            _ => {}
        }
    }
    let (mut c, mut f, mut p) = (0, 0, 0);
    for cs in &out.shapes {
        walk(&cs.shape, area, &mut c, &mut f, &mut p);
    }
    (c, f, p)
}

fn row_rect(h: &H, key: &str) -> Rect {
    h.app
        .sidebar
        .row_hits
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("侧栏里没有这一行：{key}（有：{:?}）", h.app.sidebar.row_hits.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()))
}

fn row_of<'a>(h: &'a H, key: &str) -> &'a Row {
    h.app.sidebar.rows.iter().find(|r| r.key == key).unwrap_or_else(|| panic!("rows 里没有 {key}"))
}

fn filter_rect(h: &H, f: MetaFilter) -> Rect {
    h.app
        .sidebar
        .filter_hits
        .iter()
        .find(|(k, _)| *k == f)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("筛选行里没有 {f:?}（有：{:?}）", h.app.sidebar.filter_hits.iter().map(|(k, _)| *k).collect::<Vec<_>>()))
}

fn status_rect(h: &H, st: DocStatus) -> Rect {
    h.app
        .inspector
        .hits
        .status_opts
        .iter()
        .find(|(s, _)| *s == st)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| panic!("检查器里没有状态选项 {st:?}"))
}

fn rel_lum(c: egui::Color32) -> f32 {
    fn ch(v: u8) -> f32 {
        let s = v as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let (la, lb) = (rel_lum(a), rel_lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

// ============================================================ 入口：菜单 / 命令面板 / 快捷键

#[test]
fn inspector_entry_is_reachable_from_menu_palette_and_shortcut() {
    // ---- 菜单项 / 命令面板 / 快捷键表：中英两套 ----
    let mut app = LumenApp::new_for_test();
    let (menu_dir, menu_project) = fixture("entry-menu");
    // 工程专属：无工程时视图菜单不含检查器、也没有工程菜单；命令面板作用域里也搜不到。
    let flat_view = menu_items(&app, 3);
    assert!(!flat_view.iter().any(|(l, _, _, _)| l.contains("检查器")), "无工程时视图菜单不该有检查器：{:?}", flat_view.iter().map(|i| i.0).collect::<Vec<_>>());
    assert!(menu_items(&app, 4).is_empty());
    assert!(!palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.inspector"));
    app.project = Some(menu_project);
    let view = menu_items(&app, 4);
    let zh_item = view.iter().find(|(l, _, _, _)| *l == "检查器…").expect("工程菜单缺「检查器…」");
    assert!(matches!(zh_item.3, MenuAction::ShowInspector), "菜单动作应是 ShowInspector");
    assert_eq!(zh_item.1, "Ctrl+Shift+I", "菜单右侧的键位提示来自 shortcuts::ALL");
    let view3 = menu_items(&app, 3);
    assert!(!view3.iter().any(|(_, _, _, a)| *a == MenuAction::ShowInspector), "检查器应从视图菜单移入工程菜单");
    app.lang = Lang::En;
    let en_view = menu_items(&app, 4);
    let en_item = en_view.iter().find(|(l, _, _, _)| *l == "Inspector…").expect("英文工程菜单缺 Inspector…");
    assert!(matches!(en_item.3, MenuAction::ShowInspector));
    assert!(!en_view.iter().any(|(l, _, _, _)| has_cjk(l)), "英文视图菜单夹了中文：{:?}", en_view.iter().map(|i| i.0).collect::<Vec<_>>());

    let pal = palette::all_items_for_test();
    let item = pal.iter().find(|(id, _, _)| *id == "view.inspector").expect("命令面板缺 view.inspector");
    assert_eq!(item.1, "检查器（文档元数据）");
    assert_eq!(item.2, "Inspector (document metadata)");
    assert!(!has_cjk(item.2), "命令面板英文名夹了中文");
    assert_eq!(shortcuts::hint("view.inspector"), "Ctrl+Shift+I");
    let sc = shortcuts::ALL.iter().find(|s| s.id == "view.inspector").expect("shortcuts::ALL 缺 view.inspector");
    assert_eq!(sc.keys, "Ctrl+Shift+I");
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");
    // 同表里原有的条目没被顶掉
    assert!(pal.iter().any(|(id, ..)| *id == "view.history"));
    assert!(pal.iter().any(|(id, ..)| *id == "view.trash"));
    assert!(shortcuts::hint("view.history") == "Ctrl+Shift+H", "Ctrl+Shift+I 不该动 Ctrl+Shift+H");

    // ---- 快捷键：无工程也能开面板，看到的是下一步提示而不是空表单；再按一次收起 ----
    let mut h = H::new(1280.0, 800.0);
    h.key_chord(ctrl_shift(), Key::I);
    assert!(h.app.inspector_open, "Ctrl+Shift+I 应打开检查器");
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("检查器") && txt.contains("检查器只对工程里的文档生效"), "{txt}");
    assert!(txt.contains("先打开或新建一个工程"), "空态要给下一步：{txt}");
    assert!(h.app.inspector.hits.save.is_none() && h.app.inspector.hits.synopsis.is_none(), "非工程不给空表单 / 保存按钮");
    h.key_chord(ctrl_shift(), Key::I);
    assert!(!h.app.inspector_open, "再按一次 Ctrl+Shift+I 应收起");

    // ---- 无工程：命令面板搜「检查器」搜不到，不打开面板 ----
    h.app.lang = Lang::Zh;
    h.app.palette_open = true;
    h.app.palette_query = "检查器".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.settle(2);
    assert!(!h.app.inspector_open, "无工程时命令面板不该命中检查器");
    h.tap(Key::Escape);
    h.idle();

    // ---- 打开工程后：命令面板真执行：搜「检查器」→ Enter → 面板打开、面板收起 ----
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.app.sidebar.mode = Some(Mode::Binder);
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "检查器".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.settle(2);
    assert!(h.app.inspector_open, "有工程时命令面板里执行「检查器」应打开面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    assert!(h.app.inspector.hits.panel.width() > 0.0, "面板应真的画出来了");
    h.tap(Key::Escape);
    assert!(!h.app.inspector_open, "Esc 关闭");

    // ---- 真点工程菜单里的「检查器…」----
    h.app.menu_open = Some(4);
    h.app.menu_opened_at = h.t;
    h.idle();
    let menu_rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::new(("menu_area", 4usize))))
        .expect("工程菜单没画出来");
    let idx = menu_items(&h.app, 4).iter().position(|(l, _, _, _)| *l == "检查器…").expect("工程菜单里没有检查器");
    let n = menu_items(&h.app, 4).len() as f32;
    // 菜单行高 26，行间还有 egui 的 item_spacing（不是 0）：用整块菜单高度反推实际行距
    let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
    let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    assert!(menu_rect.contains(p), "算出来的菜单项位置 {p:?} 不在菜单 {menu_rect:?} 里");
    h.click_at(p);
    h.settle(2);
    assert!(h.app.inspector_open, "点工程菜单的「检查器…」应打开面板");
    assert!(h.app.menu_open.is_none(), "点完菜单项应收起菜单");
    assert!(h.app.inspector.hits.panel.width() > 0.0);
    let _ = std::fs::remove_dir_all(&menu_dir);
}

// ============================================================ 打字 → 保存 → 重开工程 → 侧栏记号

#[test]
fn inspector_saves_typed_metadata_to_manifest_and_sidebar_rows_reflect_it() {
    // 产品简化批三：状态三选一/清除不再存在于检查器；保存摘要/标签/关键词时也不发送 status patch。
    // 旧 manifest 里已存在的 meta.status 兼容读入、原样保留、不上屏、不进侧栏读屏名/记号。
    let (dir, mut project) = fixture("save");
    project.set_meta("第一卷/第一章.md", &MetaPatch::new().status(DocStatus::Revising)).unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    h.app.sidebar_w = 300.0; // 默认 200 宽时小签会按省略号收尾；这里拉宽看全值
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");

    h.app.inspector_open_panel();
    let out = h.settle(3);
    assert!(h.app.inspector_open);
    let hits = h.app.inspector.hits.clone();
    assert!(hits.panel.width() > 300.0 && hits.panel.height() > 300.0, "{:?}", hits.panel);
    assert!(hits.panel.width() <= 480.0, "面板是安静的一列，不是满屏仪表盘：{:?}", hits.panel);
    assert!(hits.status_opts.is_empty(), "状态三选一 UI 已整段撤掉，不留热区");
    assert!(hits.save.is_some() && hits.save_enabled, "可编辑文档的保存按钮应可点");
    assert!(hits.synopsis.is_some() && hits.label.is_some() && hits.keywords.is_some());
    assert!(hits.panel.center().x > h.app.sidebar.panel_rect.right(), "检查器不该挤在侧栏里");

    let txt = panel_text(&h, &out);
    for want in ["检查器", "第一章.md", "第一卷/第一章.md", "字数", "字符", "修改于", "摘要", "标签", "关键词", "保存到工程"] {
        assert!(txt.contains(want), "检查器面板里缺「{want}」：{txt}");
    }
    for gone in ["状态", "草稿", "修订", "定稿", "Revising", "Final"] {
        assert!(!txt.contains(gone), "检查器面板不应再出现状态 UI/文案「{gone}」：{txt}");
    }
    assert!(!txt.lines().any(|l| l == "Draft"), "检查器面板不应有 Draft 状态选项：{txt}");
    let words = h.app.doc().word_count();
    let chars = h.app.doc().buffer.len_chars();
    let painted = texts_in(&out, hits.panel);
    assert!(painted.iter().any(|t| *t == words.to_string()), "面板应显示字数 {words}：{painted:?}");
    assert!(painted.iter().any(|t| *t == chars.to_string()), "面板应显示字符数 {chars}：{painted:?}");
    assert!(
        painted.iter().any(|t| t.len() == 16 && t.as_bytes()[4] == b'-' && t.as_bytes()[10] == b' '),
        "面板应显示修改时间 YYYY-MM-DD HH:MM：{painted:?}"
    );
    // 兼容读取仍在：旧状态读入表单内部字段，但既不上屏也不会被写回。
    assert_eq!(h.app.inspector.status, Some(DocStatus::Revising));
    assert!(h.app.inspector.synopsis.is_empty());
    assert!(h.app.inspector.label.is_empty() && h.app.inspector.keywords.is_empty());

    // ---- 摘要：点进去真打字，多行（回车换行，不触发保存）----
    let r = hits.synopsis.unwrap();
    h.click_at(r.center());
    h.type_text("雨夜重逢。");
    h.tap(Key::Enter);
    assert!(h.app.inspector_open, "多行摘要里回车只该换行，不该关面板也不该提交");
    assert_eq!(h.app.inspector.synopsis, "雨夜重逢。\n", "摘要框里回车应插入换行");
    assert!(h.app.inspector.status_line.is_none(), "回车换行不该触发保存");
    h.type_text("第二行：她没认出他。");
    assert_eq!(h.app.inspector.synopsis, "雨夜重逢。\n第二行：她没认出他。");

    // ---- 标签 ----
    let r = h.app.inspector.hits.label.unwrap();
    h.click_at(r.center());
    h.type_text("第一卷 · 主线");
    assert_eq!(h.app.inspector.label, "第一卷 · 主线");
    // ---- 关键词：半角逗号 / 全角逗号 / 顿号 / 空格都认，重复的保存时去掉 ----
    let r = h.app.inspector.hits.keywords.unwrap();
    h.click_at(r.center());
    h.type_text("伏笔, 雨夜，重逢、伏笔 主线");
    assert_eq!(h.app.inspector.keywords, "伏笔, 雨夜，重逢、伏笔 主线");

    // 保存之前：磁盘上的 manifest 一个字段都没变（不是边打字边偷偷写）
    let before = Project::open(&dir).unwrap();
    let m0 = &before.node("第一卷/第一章.md").unwrap().meta;
    assert_eq!(m0.doc_status(), Some(DocStatus::Revising), "旧状态原样还在");
    assert_eq!(m0.synopsis_text(), "");
    assert_eq!(m0.label_text(), "");
    assert!(m0.keywords.is_empty());

    // ---- 在关键词单行框里回车 = 保存到工程 ----
    h.tap(Key::Enter);
    assert!(h.app.inspector_open, "保存后检查器还开着（结果就地可见）");
    let note = h.app.inspector.status_line.clone().expect("保存后应有一行结果");
    assert!(!note.error, "应成功：{note:?}");
    assert_eq!(note.text, "已保存到工程");
    assert!(toast_texts(&h).iter().any(|t| t == "已保存到工程"), "toast 和按钮同一个词：{:?}", toast_texts(&h));
    let out = h.settle(2);
    assert!(panel_text(&h, &out).contains("已保存到工程"), "保存结果要就地写在面板里：{}", panel_text(&h, &out));

    // ---- 重开工程：摘要/标签/关键词在磁盘上；旧 status 没被清也没被改 ----
    let reopened = Project::open(&dir).unwrap();
    let m = &reopened.node("第一卷/第一章.md").unwrap().meta;
    assert_eq!(m.synopsis_text(), "雨夜重逢。\n第二行：她没认出他。");
    assert_eq!(m.doc_status(), Some(DocStatus::Revising), "保存其它字段不得顺手改写或清除旧状态");
    assert_eq!(m.status.as_deref(), Some("revising"), "旧 manifest 的稳定小写串原样保留");
    assert_eq!(m.label_text(), "第一卷 · 主线");
    assert_eq!(m.keywords, vec!["伏笔".to_string(), "雨夜".to_string(), "重逢".to_string(), "主线".to_string()]);
    let raw = manifest_text(&dir);
    assert!(raw.contains("\"status\": \"revising\""), "{raw}");
    let other = &reopened.node("封面.md").unwrap().meta;
    assert_eq!(other.doc_status(), None);
    assert!(other.keywords.is_empty());

    // ---- 侧栏行：新字段进 Row；旧 status 仍兼容读入 Row，但不画记号、不念状态词、不显示状态文本 ----
    let out = h.settle(3);
    let row = row_of(&h, "第一卷/第一章.md").clone();
    assert_eq!(row.status.as_deref(), Some("revising"), "Row 仍兼容携带状态供底层读取");
    assert_eq!(row_doc_status(&row), Some(DocStatus::Revising), "纯解析函数兼容保留");
    assert_eq!(row.label.as_deref(), Some("第一卷 · 主线"));
    let rr = row_rect(&h, "第一卷/第一章.md");
    let (circles, filled, paths) = marks_in(&out, rr);
    assert_eq!((circles, filled, paths), (0, 0, 0), "侧栏行不再画状态批校记号");
    let stxt = sidebar_text(&h, &out);
    assert!(stxt.contains("第一卷 · 主线"), "侧栏应有卷 / 线小签：{stxt}");
    for gone in ["状态", "草稿", "修订", "定稿", "revising", "draft", "final"] {
        assert!(!stxt.contains(gone), "侧栏不应显示状态词/存储串「{gone}」：{stxt}");
    }

    // ---- 再点一次「保存到工程」：没有改动就不白写盘，明确说「没有需要保存的改动」----
    let raw_before = manifest_text(&dir);
    let save = h.app.inspector.hits.save.expect("保存按钮");
    h.click_at(save.center());
    let note = h.app.inspector.status_line.clone().unwrap();
    assert!(!note.error);
    assert_eq!(note.text, "没有需要保存的改动");
    assert_eq!(manifest_text(&dir), raw_before, "没有改动时不该重写 manifest");
    assert_eq!(h.app.inspector.synopsis, "雨夜重逢。\n第二行：她没认出他。", "表单保持原样");

    // ---- Esc 关闭；再打开时表单从 manifest 重新载入（旧状态仍只在底层，不上屏）----
    h.tap(Key::Escape);
    assert!(!h.app.inspector_open);
    h.app.inspector_open_panel();
    let out = h.settle(2);
    assert!(h.app.inspector.hits.status_opts.is_empty());
    assert_eq!(h.app.inspector.synopsis, "雨夜重逢。\n第二行：她没认出他。");
    assert_eq!(h.app.inspector.status, Some(DocStatus::Revising));
    assert_eq!(h.app.inspector.label, "第一卷 · 主线");
    assert_eq!(h.app.inspector.keywords, "伏笔, 雨夜, 重逢, 主线");
    let txt = panel_text(&h, &out);
    assert!(!txt.contains("状态") && !txt.contains("修订"), "重新打开检查器也不该出现状态 UI：{txt}");
    rm(&dir);
}

#[test]
fn inspector_closes_on_x_and_scrim_click_but_not_on_panel_clicks() {
    let (dir, project) = fixture("close");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.inspector_open_panel();
    h.settle(3);
    let panel = h.app.inspector.hits.panel;
    // 点面板里的标题文字：面板不关
    h.click_at(Pos2::new(panel.left() + 30.0, panel.top() + 20.0));
    assert!(h.app.inspector_open, "点面板内部不该关掉检查器");

    // 点遮罩（面板外、窗口左下角）：关
    h.click_at(Pos2::new(12.0, 780.0));
    assert!(!h.app.inspector_open, "点遮罩应关闭检查器");
    let out = h.idle();
    assert!(h.app.inspector.hits.panel == Rect::NOTHING, "关掉后热区清空");

    // × 按钮：关
    h.app.inspector_open_panel();
    h.settle(2);
    let close = h.app.inspector.hits.close.expect("× 热区");
    h.click_at(close.center());
    assert!(!h.app.inspector_open, "点 × 应关闭检查器");
    let _ = out;
    rm(&dir);
}

// ============================================================ 锁定 / 只读：字段可看、保存被拒、manifest 不变

#[test]
fn locked_doc_fields_are_visible_but_save_is_refused_and_manifest_is_untouched() {
    let (dir, mut project) = fixture("locked");
    project.set_locked("封面.md", true).unwrap();
    project.save().unwrap();
    let raw_before = manifest_text(&dir);

    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "封面.md");
    h.app.inspector_open_panel();
    let out = h.settle(3);

    // 字段都在、可看
    let hits = h.app.inspector.hits.clone();
    assert!(hits.synopsis.is_some() && hits.label.is_some() && hits.keywords.is_some(), "锁定的文档字段仍要能看");
    assert!(hits.status_opts.is_empty(), "状态三选一 UI 已撤，不再占位/热区");
    // 保存按钮禁用 + 就地说明为什么、怎么解锁
    assert!(!hits.save_enabled, "锁定文档的保存按钮应禁用");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已锁定") && txt.contains("解锁"), "要说明原因和解法：{txt}");
    assert!(txt.contains("保存到工程"), "按钮还在，只是禁用");

    // 字段仍可输入（只是存不进去）
    let r = hits.synopsis.unwrap();
    h.click_at(r.center());
    h.type_text("锁定的稿子也想写点摘要");
    assert_eq!(h.app.inspector.synopsis, "锁定的稿子也想写点摘要");
    // 点那个禁用的按钮：什么也不发生
    let save = hits.save.unwrap();
    h.click_at(save.center());
    assert!(h.app.inspector.status_line.is_none(), "禁用按钮点了不应报「已保存」");
    assert_eq!(manifest_text(&dir), raw_before, "锁定文档的 manifest 一个字节都不能变");

    // 直接调保存：明确被拒，原因就地留着，表单内容不丢
    assert!(!h.app.inspector_save(), "锁定文档的保存必须被拒");
    let note = h.app.inspector.status_line.clone().expect("被拒要有原因");
    assert!(note.error, "{note:?}");
    assert!(note.text.contains("已锁定") && note.text.contains("解锁"), "被拒原因要能指导下一步：{}", note.text);
    assert_eq!(meta_of(&dir, "封面.md").synopsis_text(), "");
    assert_eq!(manifest_text(&dir), raw_before, "被拒后 manifest 仍是原样");
    assert_eq!(h.app.inspector.synopsis, "锁定的稿子也想写点摘要", "表单里打的字不能被吞");
    let out = h.settle(2);
    assert!(panel_text(&h, &out).contains("已锁定"), "被拒原因要画在面板里，不自动消失");

    // 解锁之后（同一份表单）就能存进去
    h.app.project.as_mut().unwrap().set_locked("封面.md", false).unwrap();
    assert!(h.app.inspector_save(), "解锁后应能保存：{:?}", h.app.inspector.status_line);
    let m = meta_of(&dir, "封面.md");
    assert_eq!(m.synopsis_text(), "锁定的稿子也想写点摘要");
    assert!(!m.locked, "元数据保存不该顺手解锁");
    rm(&dir);
}

#[test]
fn readonly_doc_is_refused_with_reason_and_manifest_untouched() {
    let (dir, project) = fixture("readonly");
    let raw_before = manifest_text(&dir);
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.doc_mut().readonly = true;
    h.app.inspector_open_panel();
    let out = h.settle(3);
    assert!(!h.app.inspector.hits.save_enabled, "只读文档的保存按钮应禁用");
    let txt = panel_text(&h, &out);
    assert!(txt.contains("只读") && txt.contains("不能保存"), "{txt}");
    h.app.inspector.status = Some(DocStatus::Final);
    h.app.inspector.synopsis = "只读文档改不了".into();
    assert!(!h.app.inspector_save(), "只读文档保存必须被拒");
    let note = h.app.inspector.status_line.clone().unwrap();
    assert!(note.error && note.text.contains("只读"), "{note:?}");
    assert_eq!(manifest_text(&dir), raw_before, "只读文档的 manifest 不能被写");
    let m = meta_of(&dir, "第一卷/第一章.md");
    assert_eq!(m.doc_status(), None);
    assert_eq!(m.synopsis_text(), "");
    rm(&dir);
}

// ============================================================ 非工程 / 未保存进工程 / 工程外：说清原因和下一步

#[test]
fn inspector_gives_clear_next_step_outside_a_project() {
    // ---- 没有工程 ----
    let mut h = H::new(1280.0, 800.0);
    h.app.inspector_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("检查器") && txt.contains("检查器只对工程里的文档生效"), "{txt}");
    assert!(txt.contains("先打开或新建一个工程"), "{txt}");
    assert!(h.app.inspector.hits.save.is_none() && h.app.inspector.hits.synopsis.is_none());
    assert!(!h.app.inspector_save(), "非工程保存应失败");
    assert!(h.app.inspector.status_line.as_ref().map(|n| n.error).unwrap_or(false));
    h.tap(Key::Escape);
    assert!(!h.app.inspector_open);

    // ---- 有工程，但这份文档还没保存进工程（未命名标签）----
    let (dir_a, proj_a) = fixture_ascii("nopath", &[("notes.md", "hello\n")]);
    let mut h = H::new(1280.0, 800.0);
    h.app.project = Some(proj_a);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.inspector_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("这份文档还没有保存到工程里"), "{txt}");
    assert!(txt.contains("保存为项目"), "要说清下一步怎么存进工程：{txt}");
    assert!(h.app.inspector.hits.save.is_none());
    h.tap(Key::Escape);

    // ---- 开着工程，但活动文档在工程目录之外 ----
    let dir_b = tmpdir("outside");
    write_file(&dir_b, "elsewhere.md", "not in the project\n");
    let doc = Document::from_path(dir_b.join("elsewhere.md")).unwrap();
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.settle(2);
    h.app.inspector_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("这份文档不在当前打开的工程里"), "{txt}");
    assert!(h.app.inspector.hits.save.is_none());
    assert!(!h.app.inspector_save());
    rm(&dir_a);
    rm(&dir_b);
}

// ============================================================ 状态筛选：只影响侧栏显示

/// 带三态状态的工程：第一卷/第一章.md = 草稿，第一卷/第二章.md = 修订，封面.md = 定稿，附记.md = 没有状态。
fn three_status_project(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_file(&dir, "第一卷/第一章.md", "# 第一章\n\n雨夜。\n");
    write_file(&dir, "第一卷/第二章.md", "# 第二章\n\n潮水。\n");
    write_file(&dir, "封面.md", "# 封面\n");
    write_file(&dir, "附记.md", "# 附记\n\n没有状态的一篇。\n");
    let mut p = Project::create(&dir, "F-22 筛选").unwrap();
    p.set_meta("第一卷/第一章.md", &MetaPatch::new().status(DocStatus::Draft)).unwrap();
    p.set_meta("第一卷/第二章.md", &MetaPatch::new().status(DocStatus::Revising)).unwrap();
    p.set_meta("封面.md", &MetaPatch::new().status(DocStatus::Final)).unwrap();
    p.save().unwrap();
    (dir, p)
}

#[test]
fn status_filter_ui_and_row_marks_are_gone_while_legacy_manifest_stays_readable() {
    let (dir, project) = three_status_project("nofilterui");
    let raw = manifest_text(&dir);
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let out = h.settle(2);

    // 筛选行整段撤掉：没有热区、没有页签文案；Binder 始终正常树形展示。
    assert!(h.app.sidebar.filter_hits.is_empty(), "侧栏状态筛选热区应全空：{:?}", h.app.sidebar.filter_hits);
    assert_eq!(h.app.sidebar.filter, MetaFilter::All);
    let stxt = sidebar_text(&h, &out);
    for gone in ["全部", "草稿", "修订", "定稿", "All", "Draft", "Revising", "Final"] {
        assert!(!stxt.contains(gone), "侧栏不应再画状态筛选/状态词「{gone}」：{stxt}");
    }
    let keys: Vec<String> = h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect();
    for want in ["第一卷/第一章.md", "第一卷/第二章.md", "封面.md", "附记.md"] {
        assert!(keys.contains(&want.to_string()), "无论旧状态是什么都应正常显示 {want}：{keys:?}");
    }
    // 底层仍兼容读取：Row 与纯解析函数还能看到旧状态；但每一行右侧都不再画任何批校记号。
    assert_eq!(row_doc_status(row_of(&h, "第一卷/第一章.md")), Some(DocStatus::Draft));
    assert_eq!(row_doc_status(row_of(&h, "第一卷/第二章.md")), Some(DocStatus::Revising));
    assert_eq!(row_doc_status(row_of(&h, "封面.md")), Some(DocStatus::Final));
    assert_eq!(row_doc_status(row_of(&h, "附记.md")), None);
    for key in ["第一卷/第一章.md", "第一卷/第二章.md", "封面.md", "附记.md", "第一卷"] {
        assert_eq!(marks_in(&out, row_rect(&h, key)), (0, 0, 0), "不应再画状态记号：{key}");
        let rtxt = texts_in(&out, row_rect(&h, key)).join(" ");
        for gone in ["草稿", "修订", "定稿", "draft", "revising", "final"] {
            assert!(!rtxt.contains(gone), "{key} 行里不应出现状态字样「{gone}」：{rtxt}");
        }
    }
    // 只读展示不改 manifest：三个旧状态一个字节都没被清掉。
    assert_eq!(manifest_text(&dir), raw, "显示/不显示都不该改写 manifest");
    let p = Project::open(&dir).unwrap();
    assert_eq!(p.node("第一卷/第一章.md").unwrap().meta.status.as_deref(), Some("draft"));
    assert_eq!(p.node("第一卷/第二章.md").unwrap().meta.status.as_deref(), Some("revising"));
    assert_eq!(p.node("封面.md").unwrap().meta.status.as_deref(), Some("final"));
    rm(&dir);
}

// ============================================================ 旧 manifest：能打开、不画记号、不凭空加字段

#[test]
fn old_manifest_without_meta_fields_opens_and_draws_no_status_marks() {
    let dir = tmpdir("oldmanifest");
    std::fs::create_dir_all(dir.join(".lumen")).unwrap();
    write_file(&dir, "old-chapter.md", "# Old\n\nplain text\n");
    write_file(&dir, "second.md", "# Second\n");
    let old = r#"{
  "version": 1,
  "title": "Old Project",
  "created": "2026-01-01T00:00:00Z",
  "roots": [
    { "path": "old-chapter.md", "title": "old-chapter", "kind": "doc", "meta": { "include_in_export": true, "words": 3 }, "children": [] },
    { "path": "second.md", "title": "second", "kind": "doc", "meta": { "include_in_export": true, "words": 2 }, "children": [] }
  ]
}"#;
    std::fs::write(dir.join(".lumen").join("project.json"), old).unwrap();
    let project = Project::open(&dir).expect("旧 manifest 应能照常打开");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let out = h.idle();
    for key in ["old-chapter.md", "second.md"] {
        let row = row_of(&h, key);
        assert!(row.status.is_none(), "旧文档没有 status：{row:?}");
        assert!(row.label.is_none());
        assert_eq!(row_doc_status(row), None, "旧文档不该被认成三态之一");
        assert_eq!(marks_in(&out, row_rect(&h, key)), (0, 0, 0), "旧文档不该画状态记号：{key}");
    }
    for key in ["old-chapter.md", "second.md"] {
        let rtxt = texts_in(&out, row_rect(&h, key)).join(" ");
        assert!(!rtxt.contains("草稿") && !rtxt.contains("draft") && !rtxt.contains("Draft"), "旧文档行里不该出现状态字样：{rtxt}");
    }

    // 检查器能打开：表单空、没有预选状态、按钮可点；不保存就绝不重写旧 manifest
    let raw_before = manifest_text(&dir);
    open_doc(&mut h, &dir, "old-chapter.md");
    h.app.inspector_open_panel();
    let out = h.settle(3);
    let hits = h.app.inspector.hits.clone();
    assert!(hits.save_enabled && hits.save.is_some());
    assert_eq!(h.app.inspector.status, None, "旧文档没有状态：三个选项都不预选");
    assert!(h.app.inspector.synopsis.is_empty() && h.app.inspector.label.is_empty() && h.app.inspector.keywords.is_empty());
    let txt = panel_text(&h, &out);
    for want in ["old-chapter.md", "摘要", "标签", "关键词", "保存到工程"] {
        assert!(txt.contains(want), "旧文档的检查器缺「{want}」：{txt}");
    }
    for gone in ["状态", "草稿", "修订", "定稿"] {
        assert!(!txt.contains(gone), "旧文档的检查器也不该再出现状态 UI「{gone}」：{txt}");
    }
    assert!(hits.status_opts.is_empty(), "旧文档同样没有状态选项");
    let save = hits.save.unwrap();
    h.click_at(save.center());
    assert_eq!(h.app.inspector.status_line.as_ref().map(|n| n.text.clone()), Some("没有需要保存的改动".to_string()));
    assert_eq!(manifest_text(&dir), raw_before, "旧 manifest 没改动就不该被重写");
    h.tap(Key::Escape);

    // 旧文档没有状态：筛选 UI 已撤，两行照常都在；旧 manifest 全程一个字节都没被改。
    let out = h.idle();
    assert!(h.app.sidebar.filter_hits.is_empty(), "旧工程也没有状态筛选行");
    let keys: Vec<String> = h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect();
    assert!(keys.contains(&"old-chapter.md".to_string()) && keys.contains(&"second.md".to_string()), "{keys:?}");
    let _ = out;
    assert_eq!(manifest_text(&dir), raw_before, "旧 manifest 全程一个字节都没被改");
    let _ = rm(&dir);
}

// ============================================================ 面板开着时换文档：表单跟着换

#[test]
fn inspector_form_follows_active_doc_switch() {
    let (dir, mut project) = fixture("switch");
    project.set_meta("封面.md", &MetaPatch::new().synopsis("封面已有的摘要").status(DocStatus::Final)).unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    let first = h.app.active;
    h.app.inspector_open_panel();
    h.settle(3);
    assert_eq!(h.app.inspector.status, None);
    assert!(h.app.inspector.synopsis.is_empty());
    // 在第一章里打了一半没保存
    let r = h.app.inspector.hits.synopsis.unwrap();
    h.click_at(r.center());
    h.type_text("没保存的草稿摘要");
    assert_eq!(h.app.inspector.synopsis, "没保存的草稿摘要");

    // 切到封面：表单换成封面的（不是空表单，也不是上一篇的字）
    open_doc(&mut h, &dir, "封面.md");
    let out = h.settle(2);
    assert_eq!(h.app.inspector.synopsis, "封面已有的摘要", "换文档后表单要重新载入");
    assert_eq!(h.app.inspector.status, Some(DocStatus::Final));
    assert!(panel_text(&h, &out).contains("封面.md"));
    // 切回第一章：载入的是工程里的值（空），没保存的输入不会偷偷留下，更不会写到别的文档上
    h.app.active = first;
    let out = h.settle(2);
    assert_eq!(h.app.inspector.synopsis, "", "没保存的输入在换文档时丢弃，不串台");
    assert_eq!(h.app.inspector.status, None);
    assert!(panel_text(&h, &out).contains("第一章.md"));
    let reopened = Project::open(&dir).unwrap();
    assert_eq!(reopened.node("第一卷/第一章.md").unwrap().meta.synopsis_text(), "", "没点保存就绝不能写盘");
    assert_eq!(reopened.node("封面.md").unwrap().meta.synopsis_text(), "封面已有的摘要");
    rm(&dir);
}

// ============================================================ 无障碍：控件 / 选项 / 侧栏行 / 筛选页签都有名字和角色

#[test]
fn inspector_controls_and_sidebar_rows_expose_accessible_names() {
    let (dir, mut project) = fixture("a11y");
    project.set_meta("第一卷/第一章.md", &MetaPatch::new().status(DocStatus::Revising)).unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.inspector_open_panel();
    h.settle(3);
    h.ctx.enable_accesskit();
    let mut nodes: Vec<(String, String)> = Vec::new();
    for _ in 0..5 {
        let out = h.idle();
        if let Some(upd) = out.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let role = format!("{:?}", n.role());
                let name = n.name().unwrap_or_default().to_string();
                if !name.is_empty() {
                    nodes.push((role, name));
                }
            }
        }
    }
    let has = |needle: &str| nodes.iter().any(|(_, n)| n.contains(needle));
    for want in ["检查器", "摘要", "标签", "关键词", "保存到工程", "关闭检查器"] {
        assert!(has(want), "a11y 树里找不到「{want}」：{nodes:?}");
    }
    assert!(nodes.iter().any(|(r, n)| r == "Dialog" && n == "检查器"), "面板应是有名字的 Dialog：{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r == "MultilineTextInput" && n == "摘要"), "摘要应是有名字的多行输入框：{nodes:?}");
    for field in ["标签", "关键词"] {
        assert!(nodes.iter().any(|(r, n)| r == "TextInput" && n == field), "输入框 {field} 应是带名字的 TextInput：{nodes:?}");
    }
    // 产品简化批三：状态三选的 RadioButton、筛选页签全部消失；侧栏旧状态不进读屏名字。
    assert!(nodes.iter().any(|(r, n)| r == "ListItem" && n == "第一章"), "侧栏行仍是有名字的 ListItem：{nodes:?}");
    for (role, name) in &nodes {
        assert!(!name.contains("状态：") && !name.contains("Status:"), "读屏树不应再有状态选项/状态词：{role} {name}");
        assert!(!name.starts_with("筛选：") && !name.starts_with("Filter:"), "读屏树不应再有筛选页签：{role} {name}");
        if role == "ListItem" && name.contains("第一章") {
            assert!(!name.contains("修订") && !name.contains("状态"), "侧栏行读屏名字不应带旧状态：{name}");
        }
    }
    rm(&dir);
}

// ============================================================ 英文界面不夹中文；两套主题下记号对比度够

#[test]
fn english_inspector_has_no_chinese_and_no_status_ui() {
    let (dir, mut project) = fixture_ascii("english", &[("notes.md", "hello there\n"), ("draft.md", "another one\n")]);
    project.set_meta("notes.md", &MetaPatch::new().status(DocStatus::Draft).label("Thread A")).unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.lang = Lang::En;
    open_doc(&mut h, &dir, "notes.md");
    h.app.inspector_open_panel();
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    for want in ["Inspector", "notes.md", "Words", "Characters", "Modified", "Synopsis", "Label", "Keywords", "Save to project"] {
        assert!(txt.contains(want), "英文检查器面板缺「{want}」：{txt}");
    }
    for gone in ["Status", "Revising", "Final", "状态", "草稿", "修订", "定稿"] {
        assert!(!txt.contains(gone), "英文检查器面板不应再有状态 UI「{gone}」：{txt}");
    }
    assert!(!txt.lines().any(|l| l == "Draft"), "英文检查器不应再有 Draft 状态项：{txt}");
    assert!(!has_cjk(&txt), "英文检查器面板夹了中文：{txt}");
    // 侧栏筛选行整段撤掉：没有热区、英文界面也不再有 All / Draft / Revising / Final 页签。
    assert!(h.app.sidebar.filter_hits.is_empty(), "英文界面同样没有状态筛选热区");
    let stxt = sidebar_text(&h, &out);
    for gone in ["All", "Draft", "Revising", "Final"] {
        assert!(!stxt.contains(gone), "英文侧栏不应再有状态筛选/状态词「{gone}」：{stxt}");
    }
    // 侧栏行：卷 / 线小签照常显示；两行英文文档的标题 / 字数 / 小签都不夹中文，也不带旧状态词。
    let ntxt = texts_in(&out, row_rect(&h, "notes.md")).join(" ");
    assert!(ntxt.contains("notes") && ntxt.contains("Thread A"), "英文侧栏行缺小签：{ntxt}");
    assert!(!ntxt.contains("Draft") && !ntxt.contains("Status"), "英文行右侧不应显示旧状态：{ntxt}");
    assert!(!has_cjk(&ntxt), "英文文档行夹了中文：{ntxt}");
    let dtxt = texts_in(&out, row_rect(&h, "draft.md")).join(" ");
    assert!(!has_cjk(&dtxt), "英文文档行夹了中文：{dtxt}");
    assert!(!dtxt.contains("Revising") && !dtxt.contains("Final"));
    // 切回中文：面板/侧栏都不再出现状态文字，小签仍在。
    h.app.lang = Lang::Zh;
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    for want in ["检查器", "摘要", "标签", "关键词", "保存到工程"] {
        assert!(txt.contains(want), "中文检查器面板缺「{want}」：{txt}");
    }
    for gone in ["状态", "草稿", "修订", "定稿"] {
        assert!(!txt.contains(gone), "中文检查器面板不应再有状态 UI「{gone}」：{txt}");
    }
    let stxt = sidebar_text(&h, &out);
    assert!(stxt.contains("Thread A"), "中文侧栏小签仍在：{stxt}");
    for gone in ["全部", "草稿", "修订", "定稿"] {
        assert!(!stxt.contains(gone), "中文侧栏不应再有状态筛选/状态词「{gone}」：{stxt}");
    }
    h.tap(Key::Escape);
    rm(&dir);
}

#[test]
fn inspector_state_and_filter_copy_are_pure_and_sane() {
    let s = InspectorState::default();
    assert!(!s.was_open && s.loaded.is_none() && s.status.is_none() && s.status_line.is_none());
    assert!(!s.enter_armed);
    assert!(s.hits.panel == Rect::NOTHING && s.hits.save.is_none());
    // 筛选纯函数
    assert!(MetaFilter::All.shows(None) && MetaFilter::All.shows(Some(DocStatus::Draft)));
    assert!(MetaFilter::Status(DocStatus::Draft).shows(Some(DocStatus::Draft)));
    assert!(!MetaFilter::Status(DocStatus::Draft).shows(Some(DocStatus::Final)));
    assert!(!MetaFilter::Status(DocStatus::Draft).shows(None), "没有状态的文档不属于任何一档");
    assert_eq!(MetaFilter::ALL.map(|f| f.key()), ["all", "draft", "revising", "final"]);
    // 行状态判定：只有文档行认三态；中文别名也认；认不出的自由文本不画
    let mut row = Row {
        key: "a.md".into(),
        title: "a".into(),
        depth: 0,
        kind: lumen_gui::sidebar::RowKind::Doc,
        has_children: false,
        expanded: false,
        label: None,
        status: Some("定稿".into()),
        words: 0,
        favorite: false,
        path: None,
        prev_sibling: None,
        archived: false,
        locked: false,
    };
    assert_eq!(row_doc_status(&row), Some(DocStatus::Final), "旧稿里手写的中文状态也画记号");
    row.status = Some("二校".into());
    assert_eq!(row_doc_status(&row), None);
    row.kind = lumen_gui::sidebar::RowKind::Folder;
    row.status = Some("draft".into());
    assert_eq!(row_doc_status(&row), None, "文件夹不画");
    // 四种空态文案：短句、双语、英文不夹中文
    for st in DocStatus::ALL {
        let (zh_h, zh_hint) = lumen_gui::sidebar::view::filtered_empty_copy(st, true);
        let (en_h, en_hint) = lumen_gui::sidebar::view::filtered_empty_copy(st, false);
        assert!(zh_h.contains(st.label(true)) && zh_hint.contains("全部"));
        assert!(!has_cjk(en_h) && !has_cjk(en_hint), "英文空态夹了中文：{en_h} / {en_hint}");
        assert!(en_h.len() <= 27 && en_hint.len() <= 36, "侧栏 220px 不折行，英文空态要短：{en_h} / {en_hint}");
    }
    // 记号半径：侧栏 8px 直径的小点，不改行高
    assert_eq!(MARK_R, inspector::MARK_R);
    assert_eq!(MARK_R, 4.0);
}

// ============================================================ P2 墨色 kit：检查器旧浮层迁移验收（2026-12-15）

fn kit_meta_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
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

/// 检查器：
/// - 单行字段「标签 / 关键词」→ kit 墨池：rest surface_2、焦点 accent_wash；hover 只深 4%；
/// - 状态三选一：未选 hover 中性墨 7%（旧 surface_2）、选中持续 accent_sel + 琥珀批注线；focus 改 accent_wash + 左条（无描边）；
/// - 主按钮「保存到工程」→ kit 墨印：rest ink → hover 向纸 8% → pressed 16%；只读时禁用退纸 55%；全程无 rect_stroke。
#[test]
fn kit_states_drive_inspector_pools_and_save_button_without_status_options() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一卷/第一章.md");
    h.app.inspector_open_panel();
    let _ = h.settle(4);
    let hits = h.app.inspector.hits.clone();
    assert!(hits.status_opts.is_empty(), "状态三选一 UI 已撤（本用例只保留墨池与保存按钮的 kit 验收）");
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let paper = theme::paper();
    let has = |out: &FullOutput, rect: Rect, fill: egui::Color32| kit_meta_rects(out).iter().any(|r| r.rect == rect && r.fill == fill);

    let label = hits.label.expect("标签墨池");
    let kw = hits.keywords.expect("关键词墨池");
    let save = hits.save.expect("保存按钮");
    assert!(label.height() >= 28.0 && kw.height() >= 28.0, "单行字段应保持墨池高度：{label:?} {kw:?}");
    // 静止：两池 surface_2；保存主按钮可用 = ink
    let out = h.idle();
    assert!(has(&out, label, s2), "标签墨池静止 = surface_2");
    assert!(has(&out, kw, s2), "关键词墨池静止 = surface_2");
    assert!(has(&out, save, ink), "可编辑文档：保存按钮静止 = ink 实底");
    assert!(h.app.inspector.hits.save_enabled);

    // 点标签框：墨池变 accent_wash；几何不变
    let _ = h.click_at(label.center());
    let out = h.idle();
    let label2 = h.app.inspector.hits.label.unwrap();
    assert_eq!(label2, label, "聚焦不应改变墨池 rect");
    assert!(has(&out, label2, theme::accent_wash()), "聚焦的标签墨池应为 accent_wash");
    // 悬停关键词（未聚焦）：只深 4%（墨池专用刻度），标签仍保持焦点色
    let _ = h.frame(vec![Event::PointerMoved(kw.center())]);
    let out = h.idle();
    assert!(has(&out, kw, theme::mix(s2, ink, 0.04)), "关键词墨池 hover = mix(surface_2, ink, 4%)");
    assert!(has(&out, label2, theme::accent_wash()), "别的池 hover 不应抢走标签的焦点底");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);

    // 保存主按钮：hover 向纸 8% → pressed 16%，rect 不变
    let _ = h.frame(vec![Event::PointerMoved(save.center())]);
    let out = h.idle();
    assert!(has(&out, save, theme::mix(ink, paper, 0.08)), "保存主按钮 hover = mix(ink, paper, 8%)");
    assert_eq!(h.app.inspector.hits.save, Some(save), "hover 不改按钮 rect");
    let down = Event::PointerButton { pos: save.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![down]);
    assert!(has(&out, save, theme::mix(ink, paper, 0.16)), "保存主按钮 pressed = mix(ink, paper, 16%)");
    let up = Event::PointerButton { pos: save.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(3);

    // 只读后：同一个按钮矩形（或重新排版后的保存热区）禁用 = 向纸退 55%，无描边、不可点
    h.app.doc_mut().readonly = true;
    let out = h.settle(3);
    let save_ro = h.app.inspector.hits.save.expect("只读时保存按钮仍在（禁用可见）");
    assert!(!h.app.inspector.hits.save_enabled);
    assert!(has(&out, save_ro, theme::mix(ink, paper, 0.55)), "只读时保存按钮禁用 = mix(ink, paper, 55%)");
    let _ = std::fs::remove_dir_all(&dir);
}