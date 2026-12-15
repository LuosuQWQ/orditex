//! F-27 GUI 验收：人物与设定（提及表）无头驱动。
//!
//! 真造工程、真写正文与 `.lumen/mentions.json`，用合成事件喂 `LumenApp::ui`：
//! 入口三件套（菜单 / 命令面板 / 快捷键）、面板内容（词名 + 总次数 + 文件标题/次数 + 命中高亮）、
//! 输入框回车添加并落盘、重复/空/非法提示、chip 点击与键盘移除、点击文件行/命中跳转并定位光标
//! （含文档被编辑后的重找/夹取）、缓存不在每帧重扫、空态 / 非工程 / 坏 JSON 回退与重建、
//! 中英双语不夹中文、accesskit 角色与名字。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::LumenApp;
use lumen_gui::i18n::Lang;
use lumen_gui::shortcuts::{self, Group};
use lumen_gui::theme;
use lumen_gui::ui::mentions::{self, Feedback, INPUT_ID, PANEL_ID};
use lumen_gui::ui::palette::all_items_for_test;
use lumen_gui::ui::titlebar::{menu_items, MenuAction};
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

const CH1: &str = "# 第一章\n\n沈青禾推开门。\n旧桥还在。\n沈青禾回头看了一眼。\n";
const CH2: &str = "# 第二章\n\n雨里的旧桥。\n沈青禾在桥边。\n";
const EXTRA: &str = "# 番外\n\n没有提到任何人。\n";
const EN1: &str = "Chapter One\n\nMira opened the door.\nThe old bridge waited.\n";
const EN2: &str = "Chapter Two\n\nRain on the old bridge.\nMira stood by the water.\n";

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

impl H {
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "draft.md".to_string();
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, height), mods: Modifiers::NONE };
        h.idle();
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
        let mut out = self.frame(Vec::new());
        for _ in 1..n {
            out = self.frame(Vec::new());
        }
        out
    }

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key_ev(key, true, Modifiers::NONE);
        let up = self.key_ev(key, false, Modifiers::NONE);
        self.frame(vec![down, up]);
        self.idle();
    }

    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
    }

    /// 真实时序的一击：移过去、按下占一帧、抬起占一帧（egui 在抬起那帧结算 clicked）。
    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_string())]);
        self.idle();
        self.idle();
    }

    fn area(&self, id: &str) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }
}

fn walk_text<F: FnMut(&str)>(shape: &egui::Shape, f: &mut F) {
    match shape {
        egui::Shape::Text(t) => f(t.galley.text()),
        egui::Shape::Vec(v) => {
            for s in v {
                walk_text(s, f);
            }
        }
        _ => {}
    }
}

fn painted_text(out: &FullOutput) -> String {
    let mut buf = String::new();
    for cs in &out.shapes {
        walk_text(&cs.shape, &mut |s| {
            buf.push_str(s);
            buf.push('\n');
        });
    }
    buf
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

/// 落在 `area` 里的文字及其颜色。
fn text_colors_in(out: &FullOutput, area: Rect) -> Vec<(String, egui::Color32)> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<(String, egui::Color32)>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) {
                    let color = t
                        .galley
                        .job
                        .sections
                        .first()
                        .map(|s| s.format.color)
                        .unwrap_or(t.fallback_color);
                    buf.push((t.galley.text().to_string(), color));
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

fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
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

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c as u32, 0x2E80..=0x303F | 0x3040..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
    })
}

fn panel_text(h: &H, out: &FullOutput) -> String {
    texts_in(out, h.app.mentions_ui.hits.panel).join("\n")
}

fn doc_text(d: &lumen_gui::app::Document) -> String {
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

// ============================================================ 夹具

fn tmp_root(tag: &str) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::SeqCst);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("lumen-f27ui-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_project(tag: &str, docs: &[(&str, &str)]) -> (PathBuf, Project) {
    let dir = tmp_root(tag);
    for (rel, text) in docs {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, text.as_bytes()).unwrap();
    }
    let project = Project::create(&dir, "F-27 测试").unwrap();
    (dir, project)
}

fn write_terms(dir: &Path, terms: &[&str]) {
    let list: Vec<String> = terms.iter().map(|s| s.to_string()).collect();
    let body = lumen_index::mentions::terms_to_json(&list);
    std::fs::create_dir_all(dir.join(".lumen")).unwrap();
    std::fs::write(dir.join(".lumen/mentions.json"), body).unwrap();
}

fn disk_terms(dir: &Path) -> Vec<String> {
    let raw = std::fs::read_to_string(dir.join(".lumen/mentions.json")).expect("应存在 mentions.json");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("mentions.json 应是合法 JSON");
    assert_eq!(v["version"], 1, "版本号：{raw}");
    v["terms"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

fn zh_fixture(tag: &str) -> (PathBuf, Project) {
    make_project(tag, &[("第一卷/第一章.md", CH1), ("第一卷/第二章.md", CH2), ("番外.md", EXTRA)])
}

fn en_fixture(tag: &str) -> (PathBuf, Project) {
    make_project(tag, &[("chapter-one.md", EN1), ("chapter-two.md", EN2)])
}

fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.idle();
    h.idle();
}

fn open_panel(h: &mut H) -> FullOutput {
    h.app.mentions_open_panel();
    let out = h.settle(4);
    if h.app.project.is_some() {
        assert!(h.app.mentions_ui.loaded, "小工程应同步统计完：scanning={}", h.app.mentions_ui.scanning);
    }
    out
}

// ============================================================ 入口三件套

#[test]
fn entries_menu_palette_and_shortcut_open_and_close() {
    let mut app = LumenApp::new_for_test();
    let (menu_dir, menu_project) = make_project("menu-entry", &[]);
    // 工程专属：无工程不在视图菜单 / 命令面板作用域；有工程出现在槽位 4 的工程菜单。
    assert!(!menu_items(&app, 3).iter().any(|(l, _, _, _)| l.contains("人物与设定")));
    assert!(menu_items(&app, 4).is_empty());
    assert!(!all_items_for_test().is_empty());
    assert!(!lumen_gui::ui::palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.mentions"));
    app.project = Some(menu_project);
    let view = menu_items(&app, 4);
    let item = view
        .iter()
        .find(|(l, _, _, _)| l.contains("人物与设定"))
        .unwrap_or_else(|| panic!("工程菜单缺人物与设定：{:?}", view.iter().map(|i| i.0).collect::<Vec<_>>()));
    assert_eq!(item.0, "人物与设定…");
    assert_eq!(item.1, "Ctrl+Shift+M", "菜单右侧显示 shortcuts::ALL 里的真实键位");
    assert!(item.2.is_none());
    assert!(item.3 == MenuAction::ShowMentions, "菜单项应派发 ShowMentions");
    // 没挤掉邻居
    for keep in ["版本历史", "回收站", "检查器", "连续预览"] {
        assert!(view.iter().any(|(l, _, _, _)| l.contains(keep)), "视图菜单缺原有条目 {keep}");
    }
    let mut en_app = LumenApp::new_for_test();
    en_app.lang = Lang::En;
    en_app.project = Some(Project::open(&menu_dir).unwrap());
    let en_view: Vec<String> = menu_items(&en_app, 4).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(en_view.iter().any(|l| l == "People & places…"), "英文工程菜单缺条目：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = all_items_for_test();
    let pit = pal.iter().find(|(id, _, _)| *id == "view.mentions").expect("命令面板缺 view.mentions");
    assert_eq!(pit.1, "人物与设定");
    assert_eq!(pit.2, "People & places");
    assert!(!has_cjk(pit.2), "命令面板英文名夹了中文");
    assert!(pal.iter().any(|(id, _, _)| *id == "view.history"), "命令面板原有条目还在");
    assert!(pal.iter().any(|(id, _, _)| *id == "view.collection"), "命令面板原有条目还在");

    let sc = shortcuts::ALL.iter().find(|s| s.id == "view.mentions").expect("shortcuts::ALL 缺 view.mentions");
    assert_eq!(sc.keys, "Ctrl+Shift+M");
    assert_eq!(sc.group, Group::View);
    assert!(!sc.zh.is_empty() && !sc.en.is_empty());
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");
    assert_eq!(shortcuts::hint("view.mentions"), "Ctrl+Shift+M");
    assert_eq!(shortcuts::hint("view.history"), "Ctrl+Shift+H", "原有键位没被改");
    assert_eq!(shortcuts::hint("view.collection"), "Ctrl+Shift+P", "原有键位没被改");

    // ---- 快捷键真按：Ctrl+Shift+M 开，再按关；不连带触发显示档位切换 / 别的浮层 ----
    let mut h = H::new(1280.0, 800.0, "plain draft\n");
    let mode_before = h.app.render_mode;
    h.key_chord(ctrl_shift(), Key::M);
    assert!(h.app.mentions_open, "Ctrl+Shift+M 应打开人物与设定");
    assert_eq!(h.app.render_mode, mode_before, "Ctrl+Shift+M 不该顺带切显示档位");
    assert!(!h.app.palette_open && !h.app.find_open && !h.app.history_open && !h.app.inspector_open && !h.app.collection_open && !h.app.prefs_open, "不该顺带打开别的浮层");
    let txt = painted_text(&h.settle(5));
    assert!(txt.contains("人物与设定"), "应画出面板：{txt}");
    assert!(txt.contains("只在工程里可用"), "没工程应看到说明：{txt}");
    h.key_chord(ctrl_shift(), Key::M);
    assert!(!h.app.mentions_open, "再按一次 Ctrl+Shift+M 应收起");
    let txt = painted_text(&h.settle(3));
    assert!(!txt.contains("人物与设定"), "关闭后不再画面板");
    // 普通 Ctrl+M 仍是显示档位切换，不开面板
    let mode_before = h.app.render_mode;
    h.key_chord(ctrl(), Key::M);
    assert!(!h.app.mentions_open, "Ctrl+M 不该打开人物与设定");
    assert_ne!(h.app.render_mode, mode_before, "Ctrl+M 应仍切显示档位");

    // 无工程：命令面板搜不到人物与设定，Enter 不命中。
    h.app.palette_open = true;
    h.app.palette_query = "人物与设定".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.idle();
    assert!(!h.app.mentions_open, "无工程时命令面板不该命中人物与设定");
    h.tap(Key::Escape);
    h.idle();

    // ---- 打开工程后：命令面板真执行：搜「人物与设定」→ Enter → 面板打开，命令面板收起 ----
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "人物与设定".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.mentions_open, "有工程时命令面板里执行人物与设定应打开面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    let txt = painted_text(&h.settle(5));
    assert!(txt.contains("人物与设定") && !txt.contains("只在工程里可用"), "{txt}");

    // ---- Esc / × / 点遮罩 三种关闭 ----
    h.tap(Key::Escape);
    assert!(!h.app.mentions_open, "Esc 应关闭面板");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("人物与设定"), "Esc 后不再画面板");

    open_panel(&mut h);
    let close = h.app.mentions_ui.hits.close;
    h.click(close.center());
    h.settle(2);
    assert!(!h.app.mentions_open, "点 × 应关闭面板");

    open_panel(&mut h);
    h.click(Pos2::new(8.0, 8.0));
    h.settle(2);
    assert!(!h.app.mentions_open, "点遮罩（面板外）应关闭面板");
    let _ = std::fs::remove_dir_all(&menu_dir);
}

// ============================================================ 面板内容：次数 / 标题 / 上下文 / 高亮

#[test]
fn panel_lists_terms_totals_files_and_highlights_hits() {
    let (dir, project) = zh_fixture("content");
    write_terms(&dir, &["沈青禾", "旧桥", "没出现的词"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    let out = open_panel(&mut h);

    let txt = panel_text(&h, &out);
    assert!(txt.contains("人物与设定"), "面板标题：{txt}");
    assert!(txt.contains("只统计你指定的名字和词"), "顶部说明：{txt}");
    assert!(txt.contains("正文保持纯文本，不需要任何特殊标记"), "说明里应讲清不需要特殊标记：{txt}");
    for t in ["沈青禾", "旧桥", "没出现的词"] {
        assert!(txt.contains(t), "词表 chip 应列出 {t}：{txt}");
    }
    // 总次数（每个词一枚小印记）
    assert!(txt.contains("共 3 处"), "沈青禾总次数 3：{txt}");
    assert!(txt.contains("共 2 处"), "旧桥总次数 2：{txt}");
    assert!(txt.contains("共 0 处"), "零命中词仍显示 0：{txt}");
    // 文件行：标题 + 相对路径 + 次数
    assert!(txt.contains("第一章") && txt.contains("第一卷/第一章.md"), "{txt}");
    assert!(txt.contains("第二章") && txt.contains("第一卷/第二章.md"), "{txt}");
    assert!(txt.contains("2 处"), "第一章里沈青禾 2 处：{txt}");
    assert!(txt.contains("1 处"), "第二章里沈青禾 1 处：{txt}");
    assert!(txt.contains("没有命中"), "零命中词给一句安静说明：{txt}");
    // 上下文
    assert!(txt.contains("推开门。"), "第一条命中的上下文：{txt}");
    assert!(txt.contains("回头看了一眼。"), "第二条命中的上下文：{txt}");
    assert!(txt.contains("雨里的"), "第二章 旧桥 的前文：{txt}");
    assert!(txt.contains("已扫 3 篇"), "状态行有统计摘要：{txt}");
    assert!(!txt.contains("番外"), "没命中的文档不进结果：{txt}");

    // 结果缓存与热区
    let st = &h.app.mentions_ui;
    assert_eq!(st.result.terms.iter().map(|t| t.total).collect::<Vec<_>>(), vec![3, 2, 0]);
    assert_eq!(st.docs_scanned, 3);
    assert_eq!(st.docs_skipped, 0);
    assert!(st.hits.jumps.iter().filter(|j| j.is_file_row()).count() == 4, "四个有命中的文件行：{:?}", st.hits.jumps);
    // 沈青禾(3) : 第一章 文件行 + 2 条命中；第二章 文件行 + 1 条命中 → 5；旧桥(2)：2 文件行 + 2 命中 → 4；共 9
    assert_eq!(st.hits.jumps.len(), 9, "结果行热区数：{:?}", st.hits.jumps.iter().map(|j| j.target()).collect::<Vec<_>>());
    assert!(st.hits.file_row(0, 0).is_some() && st.hits.occ_row(0, 0, 0).is_some() && st.hits.occ_row(0, 0, 1).is_some());
    assert!(st.hits.file_row(0, 1).is_some() && st.hits.occ_row(0, 1, 0).is_some());
    assert!(st.hits.file_row(1, 0).is_some() && st.hits.file_row(1, 1).is_some());

    // 命中高亮：accent 字 + accent_wash 底（落在某条命中行的矩形里）
    let orect = st.hits.occ_row(0, 0, 0).unwrap();
    let colors = text_colors_in(&out, orect);
    assert!(
        colors.iter().any(|(s, c)| s == "沈青禾" && *c == theme::accent()),
        "命中词应以 accent 色画出：{colors:?}"
    );
    assert!(
        colors.iter().any(|(s, c)| s.contains("推开门") && *c == theme::ink_dim()),
        "上下文应以 ink_dim 画出：{colors:?}"
    );
    assert!(
        painted_rects(&out).iter().any(|r| r.fill == theme::accent_wash() && r.rect.intersects(orect) && r.rect.width() < orect.width()),
        "命中词底下应有一块 accent_wash 色块"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 添加：输入 / 回车 / 落盘 / 提示 / 不泄漏到正文

#[test]
fn add_via_input_and_enter_persists_to_disk_and_never_leaks_into_the_draft() {
    let (dir, project) = zh_fixture("add");
    let mut h = H::new(1280.0, 800.0, "draft body\n");
    with_project(&mut h, project);
    let before = doc_text(h.app.doc());
    let out = open_panel(&mut h);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("还没有设定词"), "空词表引导：{txt}");
    assert!(txt.contains("按回车添加"), "空态给下一步：{txt}");
    assert!(!dir.join(".lumen/mentions.json").exists(), "还没添加时不该写文件");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::new(INPUT_ID)), "打开后焦点应落在输入框");

    // 1) 打字：只进输入框，草稿一个字节都不变
    h.type_text("沈青禾");
    assert_eq!(h.app.mentions_ui.input, "沈青禾");
    assert_eq!(doc_text(h.app.doc()), before, "浮层打开时键入不能漏进正文");
    assert_eq!(h.app.doc().cursor, 0, "光标也不该被键盘事件挪动");

    // 2) 回车 = 添加：落盘 + 结果出现 + 清空输入 + 焦点回输入框
    h.tap(Key::Enter);
    h.settle(2);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾"]);
    assert_eq!(h.app.mentions_ui.input, "", "添加成功后清空输入");
    assert_eq!(disk_terms(&dir), vec!["沈青禾"]);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(".lumen/mentions.json")).unwrap()).unwrap();
    assert_eq!(v["version"], 1);
    let raw = std::fs::read_to_string(dir.join(".lumen/mentions.json")).unwrap();
    assert!(raw.contains("沈青禾"), "UTF-8 原样落盘：{raw}");
    assert_eq!(h.app.mentions_ui.feedback, Some(Feedback::Added("沈青禾".into())));
    assert!(h.app.mentions_ui.loaded);
    assert_eq!(h.app.mentions_ui.result.terms[0].total, 3);
    let out = h.settle(3);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已添加「沈青禾」并保存"), "结果型回执：{txt}");
    assert!(txt.contains("共 3 处"), "添加后结果出现：{txt}");
    assert!(txt.contains("第一章") && txt.contains("推开门。"), "{txt}");
    assert_eq!(doc_text(h.app.doc()), before, "回车也不能漏进正文");

    // 3) 再用按钮添加第二个词（输入框重新拿到焦点后打字，点墨印「添加」）
    h.type_text("旧桥");
    assert_eq!(h.app.mentions_ui.input, "旧桥");
    let add_rect = h.app.mentions_ui.hits.add;
    h.click(add_rect.center());
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"]);
    assert_eq!(disk_terms(&dir), vec!["沈青禾", "旧桥"]);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已添加「旧桥」并保存"), "{txt}");
    assert!(txt.contains("共 2 处"), "{txt}");
    assert_eq!(doc_text(h.app.doc()), before);

    // 4) 重复：提示、不重复加、不写盘、输入留着方便改
    h.type_text("旧桥");
    h.tap(Key::Enter);
    h.settle(2);
    assert_eq!(h.app.mentions_ui.feedback, Some(Feedback::Duplicate("旧桥".into())));
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"]);
    assert_eq!(disk_terms(&dir), vec!["沈青禾", "旧桥"]);
    assert_eq!(h.app.mentions_ui.input, "旧桥", "重复时输入保留");
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已经在词表里了"), "{txt}");
    assert!(painted_rects(&out).iter().any(|r| r.fill == theme::alert_wash() && r.rect.intersects(h.app.mentions_ui.hits.input)), "出错时输入墨池染 alert_wash");
    assert_eq!(doc_text(h.app.doc()), before);

    // 5) 改输入 → 错误提示让位
    h.app.mentions_ui.input.clear();
    h.idle();
    h.type_text("阿蘅");
    assert!(h.app.mentions_ui.feedback.is_none(), "重新输入后清掉旧的输入类报错");
    assert_eq!(h.app.mentions_ui.input, "阿蘅");
    h.app.mentions_ui.input.clear();
    h.settle(2);

    // 6) 空输入按回车：提示先输入，不写盘
    h.tap(Key::Enter);
    h.settle(2);
    assert_eq!(h.app.mentions_ui.feedback, Some(Feedback::EmptyInput));
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"]);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("先输入一个名字或词"), "{txt}");

    // 7) 超长词：就地报错，不改盘
    let long = "长".repeat(65);
    h.type_text(&long);
    h.tap(Key::Enter);
    h.settle(2);
    assert!(matches!(h.app.mentions_ui.feedback, Some(Feedback::InvalidTerm(lumen_index::mentions::TermError::TooLong { .. }))), "{:?}", h.app.mentions_ui.feedback);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"]);
    assert_eq!(disk_terms(&dir), vec!["沈青禾", "旧桥"]);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("词太长了"), "{txt}");
    // 直接调方法：换行等控制字符同样被拒
    assert!(!h.app.mentions_add_term("坏\n词"));
    assert!(matches!(h.app.mentions_ui.feedback, Some(Feedback::InvalidTerm(lumen_index::mentions::TermError::ControlChar))));
    assert_eq!(disk_terms(&dir), vec!["沈青禾", "旧桥"]);
    assert_eq!(doc_text(h.app.doc()), before, "这一串输入从未进入草稿");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 移除：chip 点击 / 键盘 / 焦点可见

#[test]
fn remove_via_chip_click_and_via_keyboard_enter_with_visible_focus() {
    let (dir, project) = zh_fixture("remove");
    write_terms(&dir, &["沈青禾", "旧桥"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    let out = open_panel(&mut h);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("旧桥") && txt.contains("共 2 处"), "{txt}");
    let chip = h.app.mentions_ui.hits.chip_of("旧桥").expect("旧桥 chip 热区");
    // 静止：surface_2 实底色块（不是描边）
    assert!(painted_rects(&out).iter().any(|r| r.fill == theme::surface_2() && (r.rect.min - chip.min).length() < 1.0 && (r.rect.max - chip.max).length() < 1.0), "chip 应是 surface_2 色块");

    // 1) 鼠标点 chip → 移除、落盘、结果与 chip 都消失
    h.click(chip.center());
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾"]);
    assert_eq!(disk_terms(&dir), vec!["沈青禾"]);
    assert_eq!(h.app.mentions_ui.feedback, Some(Feedback::Removed("旧桥".into())));
    assert_eq!(h.app.mentions_ui.result.terms.len(), 1);
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    assert!(h.app.mentions_ui.hits.chip_of("旧桥").is_none(), "移除后不再有旧桥 chip");
    assert!(!txt.contains("共 2 处") && !txt.contains("雨里的"), "移除后旧桥的统计与上下文都不再画：{txt}");
    assert!(txt.contains("已移除「旧桥」并保存"), "{txt}");
    assert!(txt.contains("共 3 处"), "剩下沈青禾的统计：{txt}");

    // 2) 键盘：把焦点给 chip → 焦点块可见（accent_wash + 左缘 accent 条）→ Enter 移除
    h.ctx.memory_mut(|m| m.request_focus(mentions::chip_id("沈青禾")));
    let _ = h.idle();
    let out = h.idle();
    let chip2 = h.app.mentions_ui.hits.chip_of("沈青禾").expect("沈青禾 chip 热区");
    let rects = painted_rects(&out);
    assert!(rects.iter().any(|r| r.fill == theme::accent_wash() && (r.rect.min - chip2.min).length() < 1.0 && (r.rect.max - chip2.max).length() < 1.0), "键盘焦点应整块 accent_wash 托底");
    assert!(rects.iter().any(|r| r.fill == theme::accent() && r.rect.intersects(chip2) && r.rect.width() <= 3.0), "焦点块左缘应有 accent 条");
    h.tap(Key::Enter);
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, Vec::<String>::new());
    assert_eq!(disk_terms(&dir), Vec::<String>::new());
    assert_eq!(h.app.mentions_ui.feedback, Some(Feedback::Removed("沈青禾".into())));
    assert!(h.app.mentions_ui.loaded);
    assert!(h.app.mentions_ui.result.terms.is_empty());
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已移除「沈青禾」并保存"), "{txt}");
    assert!(txt.contains("还没有设定词"), "移除到空表应回到引导态：{txt}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 跳转：点击结果行 → 打开文档 / 光标定位 / 关闭面板

#[test]
fn clicking_rows_opens_the_doc_places_caret_at_hit_and_closes_panel() {
    let (dir, project) = zh_fixture("jump");
    write_terms(&dir, &["沈青禾", "旧桥"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    open_panel(&mut h);
    let result = h.app.mentions_ui.result.clone();
    let ch1 = dir.join("第一卷").join("第一章.md");
    let ch2 = dir.join("第一卷").join("第二章.md");

    // 1) 点「沈青禾 / 第一章 / 第二条命中」→ 打开第一章，光标落在旧字节（文档未改，字节精确）
    let occ = result.terms[0].files[0].occurrences[1].clone();
    let rect = h.app.mentions_ui.hits.occ_row(0, 0, 1).expect("第二条命中的热区");
    h.click(rect.center());
    h.settle(3);
    assert!(!h.app.mentions_open, "跳转后关闭面板，把键盘交还正文");
    assert_eq!(h.app.doc().path.as_deref(), Some(ch1.as_path()), "活动文档应是第一章");
    assert_eq!(h.app.active, h.app.docs.len() - 1, "新开的标签成为当前标签");
    assert_eq!(h.app.doc().cursor, occ.byte, "光标应落在命中字节");
    assert!(h.app.doc().anchor.is_none(), "anchor=None（只放光标，不选中）");
    let d = h.app.doc();
    assert_eq!(&doc_text(d)[d.cursor..d.cursor + "沈青禾".len()], "沈青禾");
    assert_eq!(occ.line, 5, "这是第 5 行那处命中");
    let txt = painted_text(&h.settle(2));
    assert!(!txt.contains("只统计你指定的名字和词"), "关闭后不再画面板");

    // 2) 重新打开：点「旧桥 / 第二章」的文件行 → 切到第二章并落到第一处（第 3 行第 4 列）
    open_panel(&mut h);
    let old = result.terms[1].files[1].occurrences[0].clone();
    assert_eq!(result.terms[1].files[1].rel, "第一卷/第二章.md");
    let rect = h.app.mentions_ui.hits.file_row(1, 1).expect("旧桥 第二章 文件行热区");
    h.click(rect.center());
    h.settle(3);
    assert!(!h.app.mentions_open);
    assert_eq!(h.app.doc().path.as_deref(), Some(ch2.as_path()), "活动文档应切到第二章");
    assert_eq!(h.app.doc().cursor, old.byte);
    assert!(h.app.doc().anchor.is_none());
    assert_eq!((old.line, old.col), (3, 4));
    assert_eq!(&doc_text(h.app.doc())[h.app.doc().cursor..h.app.doc().cursor + "旧桥".len()], "旧桥");
    assert_eq!(h.app.docs.len(), 3, "草稿 + 第一章 + 第二章，不重复开标签");

    // 3) 已在标签里的文档：再点「沈青禾 / 第二章」命中 → 切回第二章（不新开标签），光标在第 4 行
    open_panel(&mut h);
    let occ2 = result.terms[0].files[1].occurrences[0].clone();
    let rect = h.app.mentions_ui.hits.occ_row(0, 1, 0).expect("沈青禾 第二章 命中热区");
    h.click(rect.center());
    h.settle(3);
    assert!(!h.app.mentions_open);
    assert_eq!(h.app.doc().path.as_deref(), Some(ch2.as_path()));
    assert_eq!(h.app.doc().cursor, occ2.byte);
    assert!(h.app.doc().anchor.is_none());
    assert_eq!((occ2.line, occ2.col), (4, 1));
    assert_eq!(h.app.docs.len(), 3, "已在标签里就切过去，不新开");

    // 4) 直接调 app 方法：越界返回 false 且不关面板；合法则 true
    open_panel(&mut h);
    assert!(!h.app.mentions_jump(99, 0, 0));
    assert!(!h.app.mentions_jump(0, 99, 0));
    assert!(!h.app.mentions_jump(0, 0, 99));
    assert!(h.app.mentions_open, "越界跳转不该关面板");
    let occ0 = result.terms[0].files[0].occurrences[0].clone();
    assert!(h.app.mentions_jump(0, 0, 0));
    assert!(!h.app.mentions_open, "成功跳转后关闭面板");
    h.settle(2);
    assert_eq!(h.app.doc().path.as_deref(), Some(ch1.as_path()));
    assert_eq!(h.app.doc().cursor, occ0.byte);
    assert!(h.app.doc().anchor.is_none());
    assert_eq!(occ0.line, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn jump_after_document_was_edited_refinds_the_term_or_clamps_safely() {
    // 纯函数：三种情形
    assert_eq!(mentions::resolve_jump_target("沈青禾推开门。", "沈青禾", 0, 0), 0, "命中仍在原字节：不动");
    let prefix = "新增的开头。\n";
    let edited = format!("{prefix}{CH2}");
    let new_byte = mentions::resolve_jump_target(&edited, "沈青禾", CH2.find("沈青禾").unwrap(), 0);
    assert_eq!(new_byte, prefix.len() + CH2.find("沈青禾").unwrap(), "旧字节处已不是这个词：在当前正文里重找到位移后的同一处");
    assert_eq!(&edited[new_byte..new_byte + "沈青禾".len()], "沈青禾");
    let gone = "这里已经没有那个名字了。";
    let clamped = mentions::resolve_jump_target(gone, "沈青禾", 999, 0);
    assert!(clamped <= gone.len() && gone.is_char_boundary(clamped));
    assert_eq!(mentions::resolve_jump_target("😀abc", "x", 2, 0), 0, "旧字节落在多字节字符中间：夹到字符边界");

    // 真文档：先在面板里建索引，再编辑已打开的标签，再跳
    let (dir, project) = zh_fixture("edited");
    write_terms(&dir, &["沈青禾"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    open_panel(&mut h);
    let old = h.app.mentions_ui.result.terms[0].files[1].occurrences[0].clone();
    assert_eq!(h.app.mentions_ui.result.terms[0].files[1].rel, "第一卷/第二章.md");
    h.app.mentions_close();
    let ch2 = dir.join("第一卷").join("第二章.md");
    h.app.open_file_at(ch2.clone());
    h.idle();
    assert_eq!(h.app.doc().path.as_deref(), Some(ch2.as_path()));

    // 情形 A：在命中之前插了字（未保存的内存修改）→ 重找同一序号，光标落在新位置
    let prefix = "新增的开头。\n";
    let edited = format!("{prefix}{CH2}");
    h.app.doc_mut().buffer = DocBuffer::from_text(edited.clone());
    h.app.doc_mut().dirty = true;
    assert!(h.app.mentions_jump(0, 1, 0));
    h.settle(2);
    assert!(!h.app.mentions_open);
    assert_eq!(h.app.doc().path.as_deref(), Some(ch2.as_path()), "已在标签里：切过去，保留内存里的修改");
    assert_eq!(h.app.doc().cursor, old.byte + prefix.len());
    assert_eq!(&doc_text(h.app.doc())[h.app.doc().cursor..h.app.doc().cursor + "沈青禾".len()], "沈青禾");
    assert!(h.app.doc().anchor.is_none());
    assert!(h.app.doc().dirty, "跳转不改动/不保存用户的草稿");

    // 情形 B：那个词被整段删掉了 → 返回 true 打开文档，光标夹到合法的字符边界，不崩
    let gone = "这里已经没有那个名字了。\n还有一行。\n";
    h.app.doc_mut().buffer = DocBuffer::from_text(gone.to_string());
    let expect = mentions::resolve_jump_target(gone, "沈青禾", old.byte, 0);
    assert!(h.app.mentions_jump(0, 1, 0));
    h.settle(2);
    assert!(h.app.doc().cursor <= gone.len() && gone.is_char_boundary(h.app.doc().cursor));
    assert_eq!(h.app.doc().cursor, expect);
    assert!(h.app.doc().anchor.is_none());
    assert!(!h.app.mentions_open);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 空态 / 非工程 / 坏 JSON / 中英双语

#[test]
fn empty_states_bilingual_and_damaged_file_recovery() {
    // ---- 非工程 ----
    let mut h = H::new(1280.0, 800.0, "plain draft\n");
    h.app.mentions_open_panel();
    let out = h.settle(4);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("人物与设定") && txt.contains("只在工程里可用"), "{txt}");
    assert!(txt.contains("打开一个工程后"), "给下一步：{txt}");
    assert_eq!(h.app.mentions_ui.hits.input, Rect::NOTHING, "非工程不给空输入框");
    assert!(h.area(PANEL_ID).is_some());
    h.app.lang = Lang::En;
    let out = h.settle(3);
    let joined = texts_in(&out, h.app.mentions_ui.hits.panel).join("\n");
    assert!(joined.contains("People & places") && joined.contains("works inside a project"), "{joined}");
    assert!(!has_cjk(&joined), "英文面板夹了中文：{joined}");
    h.tap(Key::Escape);
    assert!(!h.app.mentions_open);

    // ---- 英文工程：空词表 → 加词（零命中）→ 加词（有命中）；全程不夹中文 ----
    let (dir_en, project_en) = en_fixture("en");
    let mut h = H::new(1280.0, 800.0, "plain draft\n");
    h.app.lang = Lang::En;
    with_project(&mut h, project_en);
    let out = open_panel(&mut h);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("People & places"), "{txt}");
    assert!(txt.contains("Only the names and terms you add are counted"), "{txt}");
    assert!(txt.contains("No terms yet"), "{txt}");
    assert!(txt.contains("Type a name or place above and press Enter to add it"), "{txt}");
    assert!(!has_cjk(&txt), "英文空态夹了中文：{txt}");
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::new(INPUT_ID)));

    // 加一个不存在的词：零命中空态
    assert!(h.app.mentions_add_term("Nobody"));
    h.settle(2);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("Added \"Nobody\" and saved"), "{txt}");
    assert!(txt.contains("No mentions yet"), "{txt}");
    assert!(txt.contains("Check that the term is in the list, or look for a typo."), "零命中空态给下一步：{txt}");
    assert!(!has_cjk(&txt), "英文零命中空态夹了中文：{txt}");

    // 加 Mira：有命中，次数 / 标题 / 上下文 / 高亮全英文
    assert!(h.app.mentions_add_term("Mira"));
    h.settle(2);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("Added \"Mira\" and saved"), "{txt}");
    assert!(txt.contains("2 mentions"), "总次数：{txt}");
    assert!(txt.contains("chapter-one.md") && txt.contains("chapter-two.md"), "文件名（用户内容）应出现：{txt}");
    assert!(txt.contains("opened the door."), "上下文：{txt}");
    assert!(txt.contains("Scanned 2 docs"), "摘要：{txt}");
    assert!(!has_cjk(&txt), "英文结果面板夹了中文：{txt}");

    // 英文重复提示也不夹中文
    h.app.mentions_ui.input = "Mira".into();
    let _ = h.settle(2);
    assert!(!h.app.mentions_add_term("Mira"));
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("\"Mira\" is already in the list."), "{txt}");
    assert!(!has_cjk(&txt), "英文重复提示夹了中文：{txt}");
    let _ = std::fs::remove_dir_all(&dir_en);

    // ---- 坏 mentions.json：空表 + 警告 + 不崩；加一个词就重建 ----
    let (dir, project) = zh_fixture("damaged");
    std::fs::create_dir_all(dir.join(".lumen")).unwrap();
    std::fs::write(dir.join(".lumen/mentions.json"), "{ this is not json").unwrap();
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    let out = open_panel(&mut h);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("人物与设定"), "{txt}");
    assert!(txt.contains("不是合法的 mentions.json"), "坏文件应就地警告：{txt}");
    assert!(txt.contains("先按空词表处理"), "{txt}");
    assert!(txt.contains("会重建词表文件"), "告诉用户怎么修：{txt}");
    assert!(h.app.mentions_ui.terms.is_empty());
    assert!(!h.app.mentions_ui.load_warnings.is_empty());
    // 直接键入 + 回车：重建
    h.type_text("旧桥");
    h.tap(Key::Enter);
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["旧桥"]);
    assert_eq!(disk_terms(&dir), vec!["旧桥"], "保存后文件已是合法的 mentions.json");
    let out = h.settle(2);
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已添加「旧桥」并保存"), "{txt}");
    assert!(!txt.contains("不是合法的 mentions.json"), "重建后旧警告不再挂着：{txt}");
    assert!(txt.contains("共 2 处"), "{txt}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 缓存：只在打开 / 词表变 / 刷新 / 换工程时重算

#[test]
fn results_are_cached_and_only_refreshed_on_open_terms_change_refresh_or_project_change() {
    let (dir, project) = zh_fixture("cache");
    write_terms(&dir, &["沈青禾"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    open_panel(&mut h);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾"]);
    assert_eq!(h.app.mentions_ui.result.terms[0].total, 3);
    assert_eq!(h.app.mentions_ui.docs_scanned, 3);

    // 磁盘上的词表被外部改了：不点刷新就不重读、不重扫
    write_terms(&dir, &["沈青禾", "旧桥"]);
    let _ = h.settle(8);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾"], "每帧重读词表是不对的");
    assert_eq!(h.app.mentions_ui.result.terms.len(), 1, "每帧重扫全文是不对的");

    // 点「刷新」按钮：重读词表 + 重算，回执说明扫了几篇
    let refresh = h.app.mentions_ui.hits.refresh;
    h.click(refresh.center());
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"]);
    assert_eq!(h.app.mentions_ui.result.terms.iter().map(|t| t.total).collect::<Vec<_>>(), vec![3, 2]);
    assert!(matches!(h.app.mentions_ui.feedback, Some(Feedback::Refreshed { docs: 3, .. })), "{:?}", h.app.mentions_ui.feedback);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("已刷新：扫了 3 篇"), "{txt}");
    assert!(txt.contains("旧桥") && txt.contains("共 2 处"), "{txt}");

    // 外部再改词表 + 直接调 mentions_refresh：同样生效
    write_terms(&dir, &["旧桥"]);
    h.settle(4);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥"], "不刷新不跟着变");
    assert!(h.app.mentions_refresh());
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["旧桥"]);
    assert_eq!(h.app.mentions_ui.result.total(), 2);
    assert!(matches!(h.app.mentions_ui.feedback, Some(Feedback::Refreshed { docs: 3, .. })));

    // 换工程：面板开着也自动跟着换词表与统计
    let (dir_b, project_b) = make_project("cache-b", &[("乙.md", "旧桥边。\n"), ("丙.md", "没有。\n")]);
    write_terms(&dir_b, &["旧桥"]);
    h.app.project = Some(project_b);
    h.settle(4);
    assert_eq!(h.app.mentions_ui.terms, vec!["旧桥"]);
    assert_eq!(h.app.mentions_ui.result.total(), 1, "新工程只有乙.md 里那一处旧桥");
    assert_eq!(h.app.mentions_ui.docs_scanned, 2);
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("乙") && txt.contains("乙.md") && txt.contains("共 1 处"), "结果换成新工程的：{txt}");
    assert!(!txt.contains("共 3 处") && !txt.contains("第一卷/第一章.md"), "旧工程的统计结果不应残留：{txt}");
    assert!(h.app.mentions_ui.hits.chip_of("沈青禾").is_none(), "旧工程的词表 chip 不应残留");

    // 关掉工程：回到非工程提示，词表清空
    h.app.project = None;
    h.settle(3);
    assert!(h.app.mentions_ui.terms.is_empty());
    let out = h.idle();
    let txt = panel_text(&h, &out);
    assert!(txt.contains("只在工程里可用"), "{txt}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ============================================================ 大工程：后台统计 + 轮询

#[test]
fn large_project_scans_in_background_and_polls_to_completion() {
    // 每篇都够大（约 300 KB、1.2 万处命中），保证后台线程不会在第一帧前就悄悄跑完，
    // 这样「正在统计…」的进行中状态能被真实断言到。
    const REPEATS: usize = 12_000;
    let mut docs: Vec<(String, String)> = Vec::new();
    for i in 0..(mentions::SYNC_DOC_LIMIT + 8) {
        docs.push((format!("第{i:02}章.md"), format!("第 {i} 篇。\n{}", "沈青禾在灯下读书。\n".repeat(REPEATS))));
    }
    let refs: Vec<(&str, &str)> = docs.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (dir, project) = make_project("large", &refs);
    write_terms(&dir, &["沈青禾"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    h.app.mentions_open_panel();
    // 超过同步阈值：返回时正在后台统计，界面先给「正在统计…」而不是冻结
    assert!(h.app.mentions_ui.scanning, "大工程应走后台线程");
    assert!(!h.app.mentions_ui.loaded);
    // Area 第一帧只量尺寸不落墨，第三帧起画出来；这时后台统计仍在跑（每篇约 30 万字节）
    let out = h.settle(3);
    let txt = painted_text(&out);
    assert!(h.app.mentions_ui.scanning, "三帧后应仍在后台统计");
    assert!(txt.contains("正在统计"), "进行中要有进度感：{txt}");
    assert!(txt.contains("正在读工程里的稿件"), "进行中给一句说明：{txt}");
    // 轮询到完成
    let mut done = false;
    for _ in 0..600 {
        h.idle();
        if h.app.mentions_ui.loaded && !h.app.mentions_ui.scanning {
            done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(done, "后台统计应在合理时间内完成");
    let docs_n = mentions::SYNC_DOC_LIMIT + 8;
    assert_eq!(h.app.mentions_ui.docs_scanned, docs_n);
    assert_eq!(h.app.mentions_ui.result.terms[0].total, docs_n * REPEATS);
    let out = h.settle(3);
    let txt = painted_text(&out);
    assert!(txt.contains(&format!("共 {} 处", docs_n * REPEATS)), "完成后结果上屏：{txt}");
    assert!(txt.contains(&format!("已扫 {docs_n} 篇")), "{txt}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 无障碍：accesskit 真实树

#[test]
fn accesskit_tree_exposes_dialog_input_buttons_chips_and_result_rows() {
    let (dir, project) = zh_fixture("a11y");
    write_terms(&dir, &["沈青禾"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    open_panel(&mut h);
    h.settle(3);
    h.ctx.enable_accesskit();
    let _ = h.idle();
    let out = h.idle();
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit 没生成树");
    let nodes: Vec<(String, String)> = upd
        .nodes
        .iter()
        .map(|(_, n)| (format!("{:?}", n.role()), n.name().unwrap_or_default().to_string()))
        .collect();
    let has = |role: &str, needle: &str| nodes.iter().any(|(r, n)| r == role && n.contains(needle));
    let any = |needle: &str| nodes.iter().any(|(_, n)| n.contains(needle));
    assert!(has("Dialog", "人物与设定"), "整张面板应是有名字的 Dialog：{nodes:?}");
    assert!(any("添加人物或设定词"), "输入框应有 a11y 名字：{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r.contains("Text") && n == "添加人物或设定词"), "输入框应是文本输入角色：{nodes:?}");
    assert!(has("Button", "添加"), "添加按钮：{nodes:?}");
    assert!(has("Button", "刷新提及索引"), "刷新按钮：{nodes:?}");
    assert!(has("Button", "移除「沈青禾」"), "chip 移除按钮：{nodes:?}");
    assert!(has("Heading", "沈青禾 共 3 处"), "词分组标题带总次数：{nodes:?}");
    assert!(has("Button", "跳到「沈青禾」在《第一章》"), "文件行的可访问名字：{nodes:?}");
    assert!(has("Button", "2 处"), "文件行的可访问名字应含次数：{nodes:?}");
    assert!(has("Button", "「沈青禾」在《第一章》第 3 行第 1 列"), "命中行的可访问名字（行/列）：{nodes:?}");
    assert!(has("Button", "「沈青禾」在《第一章》第 5 行第 1 列"), "第二条命中：{nodes:?}");
    assert!(has("Button", "第一卷/第一章.md"), "文件行名字含相对路径：{nodes:?}");

    // 英文界面：角色名与自己的文案都换英文
    h.app.lang = Lang::En;
    let _ = h.idle();
    let out = h.idle();
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit 树");
    let nodes: Vec<(String, String)> = upd
        .nodes
        .iter()
        .map(|(_, n)| (format!("{:?}", n.role()), n.name().unwrap_or_default().to_string()))
        .collect();
    let has = |role: &str, needle: &str| nodes.iter().any(|(r, n)| r == role && n.contains(needle));
    assert!(has("Dialog", "People & places"), "{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r.contains("Text") && n == "Add a person or setting term"), "{nodes:?}");
    assert!(has("Button", "Add"), "{nodes:?}");
    assert!(has("Button", "Refresh mentions"), "{nodes:?}");
    assert!(has("Button", "Remove 沈青禾"), "{nodes:?}");
    assert!(has("Button", "Go to 沈青禾 in 第一章"), "{nodes:?}");
    assert!(has("Button", "line 3, column 1"), "英文命中行名字：{nodes:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 纯键盘：Tab 走遍面板，方向键选行，Enter 跳转

#[test]
fn keyboard_tab_walks_input_add_chips_refresh_and_rows_and_enter_jumps() {
    let (dir, project) = zh_fixture("keyboard");
    write_terms(&dir, &["沈青禾", "旧桥"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    open_panel(&mut h);

    let focused = |h: &H| h.ctx.memory(|m| m.focused());
    assert_eq!(focused(&h), Some(egui::Id::new(INPUT_ID)), "打开后焦点在输入框");
    let mut order: Vec<egui::Id> = vec![egui::Id::new(INPUT_ID)];
    for _ in 0..14 {
        h.tap(Key::Tab);
        let Some(id) = focused(&h) else { break };
        if order.last() == Some(&id) {
            break;
        }
        order.push(id);
    }
    let want = [
        egui::Id::new("f27_mentions_add"),
        mentions::chip_id("沈青禾"),
        mentions::chip_id("旧桥"),
        egui::Id::new("f27_mentions_refresh"),
        egui::Id::new(("f27_file_row", 0usize, 0usize)),
        egui::Id::new(("f27_occ_row", 0usize, 0usize, 0usize)),
        egui::Id::new(("f27_occ_row", 0usize, 0usize, 1usize)),
        egui::Id::new(("f27_file_row", 0usize, 1usize)),
        egui::Id::new(("f27_occ_row", 0usize, 1usize, 0usize)),
    ];
    let pos = |id: egui::Id| order.iter().position(|x| *x == id);
    for id in want {
        assert!(pos(id).is_some(), "Tab 走不到 {id:?}；实际顺序：{order:?}");
    }
    assert!(pos(want[0]) < pos(want[1]) && pos(want[1]) < pos(want[2]) && pos(want[2]) < pos(want[3]), "Tab 顺序应是 添加 → 词表 chips → 刷新：{order:?}");
    assert!(pos(want[3]) < pos(want[4]) && pos(want[4]) < pos(want[5]), "刷新之后进入结果行：{order:?}");
    let _ = order;

    // 焦点回到输入框 → Tab 到「添加」→ 回车 = 添加（纯键盘加词）
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new(INPUT_ID)));
    h.settle(2);
    h.type_text("阿蘅");
    assert_eq!(h.app.mentions_ui.input, "阿蘅");
    h.tap(Key::Tab);
    assert_eq!(focused(&h), Some(egui::Id::new("f27_mentions_add")), "Tab 进到添加按钮");
    h.tap(Key::Enter);
    h.settle(3);
    assert_eq!(h.app.mentions_ui.terms, vec!["沈青禾", "旧桥", "阿蘅"], "焦点在添加按钮上按回车应加词");
    assert_eq!(disk_terms(&dir), vec!["沈青禾", "旧桥", "阿蘅"]);

    // 焦点放到某条命中行：方向键 ↑↓ 在结果行之间移动焦点，Enter 跳到那一处
    let f1 = egui::Id::new(("f27_occ_row", 0usize, 0usize, 1usize)); // 沈青禾 / 第一章 / 第 2 处（第 5 行）
    h.ctx.memory_mut(|m| m.request_focus(f1));
    let _ = h.idle();
    assert_eq!(focused(&h), Some(f1));
    let occ0 = egui::Id::new(("f27_occ_row", 0usize, 0usize, 0usize));
    h.tap(Key::ArrowUp);
    assert_eq!(focused(&h), Some(occ0), "↑ 从第 2 条命中移到上一条命中行");
    h.tap(Key::ArrowDown);
    assert_eq!(focused(&h), Some(f1), "↓ 移回下一条命中行");
    h.tap(Key::ArrowUp);
    h.tap(Key::ArrowUp);
    let up2 = focused(&h);
    assert_ne!(up2, Some(occ0), "继续 ↑ 离开命中行，在结果区里移动：{up2:?}");
    assert!(up2 == Some(egui::Id::new(("f27_file_row", 0usize, 0usize))) || up2 == Some(egui::Id::new("f27_mentions_refresh")) || up2 == Some(mentions::chip_id("旧桥")), "↑ 应朝画面上方走（文件行 / 刷新 / chip）：{up2:?}");
    h.tap(Key::ArrowDown);
    h.tap(Key::ArrowDown);
    let down2 = focused(&h);
    assert_ne!(down2, None, "↓ 继续在面板里移动焦点：{down2:?}");
    // 回到第二条命中并按 Enter：跳到第一章第 5 行那处
    h.ctx.memory_mut(|m| m.request_focus(f1));
    let _ = h.idle();
    let expect = h.app.mentions_ui.result.terms[0].files[0].occurrences[1].byte;
    h.tap(Key::Enter);
    h.settle(3);
    assert!(!h.app.mentions_open, "结果行上按 Enter 应跳转并关闭面板");
    assert_eq!(h.app.doc().path.as_deref(), Some(dir.join("第一卷").join("第一章.md").as_path()));
    assert_eq!(h.app.doc().cursor, expect, "光标落在第二条命中的字节");
    assert!(h.app.doc().anchor.is_none());
    // 跳转后键入回到正文编辑器（键盘主人归还）
    let before = doc_text(h.app.doc());
    h.type_text("Z");
    let mut want = before.clone();
    want.insert(expect, 'Z');
    assert_eq!(doc_text(h.app.doc()), want, "关闭浮层后键入应回到正文编辑器（插在跳过去的光标处）");
    assert_eq!(h.app.doc().cursor, expect + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 小窗口（640×420）：面板完整落在窗口里

#[test]
fn panel_fits_a_small_window_and_still_offers_input_and_refresh() {
    let (dir, project) = zh_fixture("small");
    write_terms(&dir, &["沈青禾", "旧桥"]);
    let mut h = H::new(640.0, 420.0, "draft\n");
    with_project(&mut h, project);
    let out = open_panel(&mut h);
    let p = h.app.mentions_ui.hits.panel;
    assert!(p.width() > 300.0 && p.height() > 160.0, "面板尺寸异常：{p:?}");
    assert!(p.min.x >= 0.0 && p.min.y >= 0.0 && p.max.x <= 640.5 && p.max.y <= 420.5, "面板应完整落在 640×420 窗口里：{p:?}");
    let hits = &h.app.mentions_ui.hits;
    for (name, r) in [("input", hits.input), ("add", hits.add), ("refresh", hits.refresh), ("close", hits.close)] {
        assert!(r.width() > 0.0 && r.height() > 0.0, "{name} 热区无效：{r:?}");
        assert!(p.contains(r.min) && p.contains(r.max), "{name} 应在面板内：{r:?} / {p:?}");
    }
    let txt = panel_text(&h, &out);
    assert!(txt.contains("人物与设定") && txt.contains("共 3 处"), "小窗口仍画出标题与结果：{txt}");
    assert!(h.area(PANEL_ID).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
// ============================================================ P2 墨色 kit 面板级验收（2026-12-15）

/// 人物与设定页的 kit 落地：
/// - 墨印「添加」hover 向纸 8%；次按钮「刷新」hover 是中性墨 7%（旧实现 6%）、pressed 13%（旧 12%）、
///   focus 整块 accent_wash + 2pt accent 左条；disabled（扫描中）退纸 55%；
/// - chip hover 走中性墨 7%（旧 6%），不再出现「hover 就是 accent_wash」；
/// - 墨池静止 surface_2 / hover +4% / focus accent_wash。
#[test]
fn kit_states_drive_add_refresh_chip_and_scanning_disabled() {
    let (dir, project) = zh_fixture("kitstates");
    write_terms(&dir, &["沈青禾"]);
    let mut h = H::new(1280.0, 800.0, "draft\n");
    with_project(&mut h, project);
    let out = open_panel(&mut h);
    let add = h.app.mentions_ui.hits.add;
    let refresh = h.app.mentions_ui.hits.refresh;
    let input = h.app.mentions_ui.hits.input;
    let chip = h.app.mentions_ui.hits.chips.iter().find(|(t, _)| t == "沈青禾").expect("沈青禾 chip").1;
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let paper = theme::paper();
    let rects = &out;
    let has = |rect: Rect, fill: egui::Color32| {
        painted_rects(rects).iter().any(|r| r.rect == rect && r.fill == fill)
    };

    // 静止：添加 = 墨印；刷新 = 次按钮色块；chip = surface_2 实底；墨池按当前焦点是 accent_wash 或 surface_2。
    assert!(has(add, ink), "添加按钮静止 = ink 实底");
    assert!(has(refresh, s2), "刷新按钮静止 = surface_2 色块");
    let input_id = egui::Id::new(INPUT_ID);
    if h.ctx.memory(|m| m.has_focus(input_id)) {
        assert!(has(input, theme::accent_wash()), "打开即聚焦的墨池应 accent_wash");
    } else {
        assert!(has(input, s2), "未聚焦的墨池静止 = surface_2 色块");
    }
    assert!(has(chip, s2), "chip 静止 = surface_2 实底色块");

    // 明确让墨池失焦后再看两态：静止 surface_2；hover 只深 4%（不是按钮的 7%）。
    h.ctx.memory_mut(|m| m.surrender_focus(input_id));
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == input && r.fill == s2), "墨池静止 = surface_2 无框色块");
    let _ = h.frame(vec![Event::PointerMoved(input.center())]);
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == input && r.fill == theme::mix(s2, ink, 0.04)), "墨池 hover = mix(surface_2, ink, 4%)");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);

    // hover 添加：墨向纸水化 8%
    let _ = h.frame(vec![Event::PointerMoved(add.center())]);
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == add && r.fill == theme::mix(ink, paper, 0.08)), "添加 hover = mix(ink, paper, 8%)");

    // hover 刷新：中性墨 7%，绝不是 accent_wash / accent_sel
    let _ = h.frame(vec![Event::PointerMoved(refresh.center())]);
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::mix(s2, ink, 0.07)), "刷新 hover = mix(surface_2, ink, 7%)");
    assert!(!painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::accent_wash()), "刷新 hover 不许是 accent_wash");

    // pressed 刷新：再深到 13%；抬起结算 clicked → 触发一次刷新（旧行为保留）
    let press = Event::PointerButton { pos: refresh.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![press]);
    assert!(painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::mix(s2, ink, 0.13)), "刷新 pressed = mix(surface_2, ink, 13%)");
    let release = Event::PointerButton { pos: refresh.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![release]);
    let _ = h.settle(3);
    assert!(h.app.mentions_ui.loaded, "点刷新后应重新统计完成");
    let refresh = h.app.mentions_ui.hits.refresh; // 刷新回执插入后状态行下移，热区要重新读

    // hover chip：中性墨 7%（旧实现 6%），不是 accent_wash
    let chip2 = h.app.mentions_ui.hits.chips.iter().find(|(t, _)| t == "沈青禾").expect("刷新后 chip 仍在").1;
    let _ = h.frame(vec![Event::PointerMoved(chip2.center())]);
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == chip2 && r.fill == theme::mix(s2, ink, 0.07)), "chip hover = mix(surface_2, ink, 7%)");
    assert!(!painted_rects(&out).iter().any(|r| r.rect == chip2 && r.fill == theme::accent_wash()), "chip hover 不许是 accent_wash");

    // 键盘焦点给刷新：整块 accent_wash + 左缘 2pt accent 条（未选不画中性 hover 底）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f27_mentions_refresh")));
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::accent_wash()), "刷新 focus = 整块 accent_wash 托底");
    let bar = Rect::from_min_size(Pos2::new(refresh.left() + 2.0, refresh.center().y - (refresh.height() - 6.0) * 0.5), Vec2::new(2.0, refresh.height() - 6.0));
    assert!(painted_rects(&out).iter().any(|r| r.rect == bar && r.fill == theme::accent()), "刷新 focus 应有 2pt accent 左缘条");

    // 扫描中：刷新禁用 → 向纸退 55%，且不再响应点击（保持 scanning 状态由应用层决定）
    h.app.mentions_ui.scanning = true;
    let out = h.idle();
    assert!(painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::mix(s2, paper, 0.55)), "扫描中刷新按钮 disabled = mix(surface_2, paper, 55%)");
    assert!(!painted_rects(&out).iter().any(|r| r.rect == refresh && r.fill == theme::accent_wash()), "禁用时不得仍画 focus accent_wash");
    // 收尾：让状态回到可再统计，避免后台轮询悬着
    h.app.mentions_ui.scanning = false;
    let _ = h.idle();
}