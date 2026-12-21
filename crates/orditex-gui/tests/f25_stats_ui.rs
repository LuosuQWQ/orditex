//! F-25 GUI 验收：写作统计（状态栏读数与墨条 / 浮动面板 / 逐章字数表 / 目标设置 / 跨日 / 非工程）。
//!
//! 真造工程、真打开文档、真打字：字数从编辑增量喂进 `StatsStore`，落盘到 `.orditex/stats.json`。
//! 日期一律注入（`stats_override_day`），不依赖今天几号。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::stats::{
    self, NoteKind, ID_CHAPTER, ID_DAILY, ID_SESSION, MAX_SCAN_DOCS, PANEL_W, SAVE_INTERVAL_SECS,
};
use orditex_gui::ui::titlebar::{menu_items, MenuAction};
use orditex_store::{count_words, Project, StatsGoals};

const DT: f64 = 1.0 / 60.0;
const WIN_W: f32 = 1280.0;
const WIN_H: f32 = 800.0;
const DAY1: &str = "2026-12-15";
const DAY2: &str = "2026-12-16";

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
    let dir = std::env::temp_dir().join(format!("orditex-f25ui-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

// ---------------------------------------------------------------- 正文（字数由 content 决定）

/// 第一章：标题 3 字 + 130 个「雨」= 133 词
fn first_text() -> String {
    format!("# 第一章\n\n{}", "雨".repeat(130))
}
/// 第二章：3 + 87 = 90 词
fn second_text() -> String {
    format!("# 第二章\n\n{}", "风".repeat(87))
}
/// 第一卷/第三章：3 + 40 = 43 词
fn third_text() -> String {
    format!("# 第三章\n\n{}", "云".repeat(40))
}

fn stats_file(dir: &PathBuf) -> PathBuf {
    dir.join(".orditex").join("stats.json")
}

fn disk(dir: &PathBuf) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(stats_file(dir)).expect("stats.json 应已落盘")).expect("stats.json 应是合法 JSON")
}

/// 真工程：三篇正文（其中一篇在「第一卷/」里）。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一章.md"), first_text()).unwrap();
    std::fs::write(dir.join("第二章.md"), second_text()).unwrap();
    std::fs::write(dir.join("第一卷").join("第三章.md"), third_text()).unwrap();
    let project = Project::create(&dir, "F-25").unwrap();
    (dir, project)
}

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new() -> Self {
        Self::with_size(WIN_W, WIN_H)
    }

    fn with_size(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.lang = Lang::Zh;
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft".to_string();
        app.doc_mut().buffer = DocBuffer::from_text("# Draft\n\nBody text\n".to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h) };
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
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

    fn tap(&mut self, key: Key) {
        let down = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let up = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![down, up]);
        self.settle(2);
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_string())]);
        self.settle(1);
    }
}

fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

/// 打开工程里的一篇真文档并设为活动标签（光标停在开头）。
fn open_doc(h: &mut H, dir: &PathBuf, rel: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let doc = Document::from_path(abs.clone()).expect("打开文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.idle();
    h.idle();
}

fn doc_text(h: &H) -> String {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

// ---------------------------------------------------------------- 画出来的东西

fn walk_text<F: FnMut(&egui::epaint::TextShape)>(shape: &egui::Shape, f: &mut F) {
    match shape {
        egui::Shape::Text(t) => f(t),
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
        walk_text(&cs.shape, &mut |t| {
            buf.push_str(t.galley.text());
            buf.push('\n');
        });
    }
    buf
}

/// 落在 `area` 里的文字（面板 / 行内）。
fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    let mut buf = Vec::new();
    for cs in &out.shapes {
        walk_text(&cs.shape, &mut |t| {
            let r = Rect::from_min_size(t.pos, t.galley.size());
            if r.intersects(area) {
                buf.push(t.galley.text().to_string());
            }
        });
    }
    buf
}

fn panel_text(h: &H, out: &FullOutput) -> String {
    // 读数行里大数字与小号的目标是两段文字（大小不同），用空格拼起来才像人读到的样子
    texts_in(out, h.app.stats_ui.hits.panel).join(" ")
}

fn walk_rect<F: FnMut(&egui::epaint::RectShape)>(shape: &egui::Shape, f: &mut F) {
    match shape {
        egui::Shape::Rect(r) => f(r),
        egui::Shape::Vec(v) => {
            for s in v {
                walk_rect(s, f);
            }
        }
        _ => {}
    }
}

fn rect_shapes(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk_rect(&cs.shape, &mut |r| acc.push(*r));
    }
    acc
}

/// 有没有一块「矩形正好是 r、填充色正好是 fill」的实心色块。
fn has_filled(out: &FullOutput, r: Rect, fill: Color32) -> bool {
    rect_shapes(out).iter().any(|s| s.rect == r && s.fill == fill)
}

fn accesskit_nodes(out: &FullOutput) -> Vec<(Role, String)> {
    let upd = out.platform_output.accesskit_update.clone().expect("已 enable_accesskit，帧输出里应有 accesskit_update");
    upd.nodes.iter().map(|(_, n)| (n.role(), n.name().unwrap_or("").to_string())).collect()
}

fn set_goals(h: &mut H, goals: StatsGoals, day: &str) {
    h.app.stats_rt.store.as_mut().expect("工程里应有 store").set_goals(goals);
    assert!(h.app.stats_flush_now(day), "目标应落盘成功");
    h.idle();
}

// ============================================================ 1. 字数采集 + 状态栏

#[test]
fn typing_feeds_stats_and_statusbar_shows_today_goal_and_accent_bar() {
    let (dir, project) = fixture("status");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    assert!(h.app.stats_rt.store.is_some(), "工程里统计应已启用");
    open_doc(&mut h, &dir, "第一章.md");

    // 打开即立基线：字数 = count_words 口径（3 + 130 = 133），不算今天写的；基线已落盘
    let base = count_words(&first_text());
    assert_eq!(base, 133);
    let st = h.app.stats_rt.store.as_ref().unwrap();
    assert_eq!(st.doc_words("第一章.md"), Some(base));
    assert_eq!(st.today_words(DAY1), 0);
    assert!(stats_file(&dir).is_file(), "基线应已写进 .orditex/stats.json");
    assert_eq!(disk(&dir)["docs"]["第一章.md"]["words"], 133);

    // 没有目标：状态栏只显示今日字数，没有墨条
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("今日 0 字"), "状态栏应显示今日字数：{txt}");
    assert!(h.app.status_hits.stats.is_some());
    assert!(h.app.status_hits.stats_bar.is_none(), "没设日目标不画空条");
    assert!(h.app.status_hits.stats_fill.is_none());

    // 设日目标 100，落盘
    set_goals(&mut h, StatsGoals::new(100, 0, 0), DAY1);
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("今日 0 / 100 字"), "应显示 今日 已写 / 目标：{txt}");
    let hits = h.app.status_hits.clone();
    let track = hits.stats_bar.expect("有目标应画底槽");
    assert!(hits.stats_fill.is_none(), "0 字不画填充");
    assert!((track.height() - 3.5).abs() < 0.01, "墨条 3.5pt 高：{:?}", track);
    assert!(track.width() > 40.0 && track.width() <= 60.0, "极小的色块进度条：{:?}", track);
    assert!(has_filled(&out, track, theme::surface_2()), "底槽用 surface_2");
    // 不压左侧基础文字，也不压右侧信息
    assert!(hits.stats.unwrap().left() >= hits.left_text.right() + 8.0);
    assert!(hits.stats.unwrap().right() <= hits.right_text.left(), "统计读数不能压到右侧信息");

    // 在正文里打 10 个字（光标在开头，插在标题前）：增量 +10 → 今日 10 / 100
    assert_eq!(h.app.doc().cursor, 0);
    h.type_text(&"雨".repeat(10));
    h.settle(2);
    let st = h.app.stats_rt.store.as_ref().unwrap();
    assert_eq!(st.today_words(DAY1), 10, "今日已写只算增量");
    assert_eq!(st.session_words(), 10, "本次会话同步累计");
    assert_eq!(st.doc_words("第一章.md"), Some(base + 10));
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("今日 10 / 100 字"), "状态栏应即时反映增量：{txt}");
    let hits = h.app.status_hits.clone();
    let track = hits.stats_bar.expect("底槽");
    let fill = hits.stats_fill.expect("写了 10 字应有填充块");
    assert!(has_filled(&out, track, theme::surface_2()), "底槽 = theme::surface_2()");
    assert!(has_filled(&out, fill, theme::accent()), "填充 = theme::accent()（一点朱只给进度）");
    let ratio = fill.width() / track.width();
    assert!((ratio - 0.10).abs() < 0.02, "进度比例应约 10/100：{ratio}");
    assert!(fill.height() <= 4.0 && fill.height() >= 3.0, "墨条高 3–4pt：{:?}", fill);

    // 原文确实被改了（不是只记了数）
    assert_eq!(doc_text(&h), format!("{}{}", "雨".repeat(10), first_text()));

    // 英文界面：同一读数换英文说法
    h.app.lang = Lang::En;
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("Today 10 / 100 words"), "英文状态栏：{txt}");
    assert!(!txt.contains("今日 10"), "英文界面不应夹中文读数");
    h.app.lang = Lang::Zh;

    // 落盘：脏文档节流 0.8s。刚打完的几帧内还不该写（上次落盘刚发生）
    let before = disk(&dir)["days"].get(DAY1).and_then(|d| d["words"].as_u64()).unwrap_or(0);
    assert_eq!(before, 0, "打字后不到 0.8s 还不落盘");
    assert!(h.app.stats_rt.store.as_ref().unwrap().needs_save());
    // 等过 0.8 秒（节流间隔）→ 自动落盘
    let frames = (SAVE_INTERVAL_SECS / DT).ceil() as usize + 4;
    h.settle(frames);
    let d = disk(&dir);
    assert_eq!(d["days"][DAY1]["words"], 10, "超过节流间隔后今日增量落盘");
    assert_eq!(d["docs"]["第一章.md"]["words"], 143);
    assert_eq!(d["goals"]["daily"], 100);
    // 源稿没被统计改动（正文还是我们刚打进去的那份）
    assert_eq!(std::fs::read_to_string(dir.join("第一章.md")).unwrap(), first_text());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saved_document_flushes_immediately_and_deleting_reduces_today() {
    let (dir, project) = fixture("flush");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    // 打字 → 脏 → 0.8s 内不落盘
    h.type_text(&"雨".repeat(6));
    h.settle(2);
    assert_eq!(disk(&dir)["days"].get(DAY1), None, "节流期间不写");
    // 手动保存（Ctrl+S 走 DocSave）→ 文档变干净 → 下一帧立即落盘，不等 0.8s
    h.app.run_command(orditex_core::CommandId::DocSave);
    h.idle();
    h.idle();
    assert!(!h.app.doc().dirty, "文档应已保存");
    assert_eq!(disk(&dir)["days"][DAY1]["words"], 6, "保存后统计立即落盘");
    // 输入后删掉 2 个字：今日净增必须同步从 6 扣到 4，状态栏立即显示 4。
    h.tap(Key::Backspace);
    h.tap(Key::Backspace);
    let st = h.app.stats_rt.store.as_ref().unwrap();
    assert_eq!(st.today_words(DAY1), 4, "删字从今日字数扣除");
    assert_eq!(st.doc_words("第一章.md"), Some(133 + 6 - 2));
    let out = h.idle();
    assert!(painted_text(&out).contains("今日 4 字"), "状态栏显示删除后的今日 4 字");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 入口：视图菜单 / 命令面板

#[test]
fn view_menu_and_command_palette_both_reach_the_stats_panel() {
    let (dir, project) = fixture("entry");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    assert!(!h.app.stats_open);

    // ---- 工程菜单：中文 / 英文标签都在，别人的目录项没丢；视图菜单不再挂这项 ----
    let view_items = menu_items(&h.app, 3);
    assert!(!view_items.iter().any(|(_, _, _, a)| *a == MenuAction::ShowStats), "写作统计应从视图移入工程菜单");
    let zh_items = menu_items(&h.app, 4);
    let item = zh_items.iter().find(|(_, _, _, a)| *a == MenuAction::ShowStats).expect("工程菜单应有写作统计");
    assert_eq!(item.0, "写作统计…");
    assert!(zh_items.iter().any(|(l, _, _, a)| *a == MenuAction::ShowHistory && l.contains("版本历史")), "别人的菜单项不能被挤掉");
    assert!(!zh_items.iter().any(|(_, _, _, a)| *a == MenuAction::ShowTrash), "UX-M03：工程菜单不再列已撤除的回收站");
    assert!(!zh_items.iter().any(|(_, _, _, a)| *a == MenuAction::ShowInspector), "批 A：检查器迁到侧栏右键，不再在工程菜单");
    assert!(!zh_items.iter().any(|(l, _, _, _)| l.contains("连续预览")), "旧只读连续预览入口已退役，工程菜单不再列出");
    h.app.lang = Lang::En;
    let en_items = menu_items(&h.app, 4);
    let en = en_items.iter().find(|(_, _, _, a)| *a == MenuAction::ShowStats).unwrap();
    assert_eq!(en.0, "Writing stats…");
    h.app.lang = Lang::Zh;
    h.idle();

    // ---- 打开工程菜单，真的点中那一项（行位置按菜单整块高度反推，同 f22/f26）----
    h.app.menu_open = Some(4);
    h.app.menu_opened_at = h.t;
    h.idle();
    let menu_rect = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::new(("menu_area", 4usize))))
        .expect("工程菜单没画出来");
    let items = menu_items(&h.app, 4);
    let idx = items.iter().position(|(l, _, _, a)| *l == "写作统计…" && *a == MenuAction::ShowStats).expect("菜单里没有写作统计…");
    let n = items.len() as f32;
    // 菜单行高 26，行间还有 egui 的 item_spacing（不是 0）：用整块菜单高度反推实际行距
    let pitch = ((menu_rect.height() - 8.0) / n).max(26.0);
    let p = Pos2::new(menu_rect.left() + 30.0, menu_rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    assert!(menu_rect.contains(p), "算出来的菜单项位置 {p:?} 不在菜单 {menu_rect:?} 里");
    h.click_at(p);
    h.settle(2);
    assert!(h.app.stats_open, "点工程菜单的「写作统计…」应打开面板");
    assert!(h.app.menu_open.is_none(), "点完菜单项应收起菜单");
    assert!(h.app.stats_ui.hits.panel.width() > 0.0, "面板应真的画出来");

    // ---- Esc 关 ----
    h.tap(Key::Escape);
    assert!(!h.app.stats_open, "Esc 应关闭写作统计面板");
    let out = h.idle();
    assert!(!panel_text(&h, &out).contains("写作统计"), "关掉后不该还画着面板");
    assert!(h.app.stats_ui.hits.panel == Rect::NOTHING, "关掉后热区清空");

    // ---- 命令面板：view.stats 条目 + 搜索「写作统计」回车打开 ----
    let all = orditex_gui::ui::palette::all_items_for_test();
    let it = all.iter().find(|(id, _, _)| *id == "view.stats").expect("命令面板应有 view.stats");
    assert_eq!(it.1, "写作统计");
    assert_eq!(it.2, "Writing stats");
    // 别人的条目还在
    assert!(!all.iter().any(|(i, ..)| *i == "view.inspector"), "批 A：检查器通用 palette 入口已撤");
    for id in ["view.history"] {
        assert!(all.iter().any(|(i, _, _)| *i == id), "命令面板丢了 {id}");
    }
    assert!(!all.iter().any(|(i, ..)| *i == "view.trash"), "UX-M03：已撤除的回收站不再出现在命令面板");
    assert!(!all.iter().any(|(i, ..)| *i == "view.collection"), "旧只读连续预览命令入口已退役");
    h.app.palette_open = true;
    h.app.palette_focus_pending = true;
    h.app.palette_query.clear();
    h.app.palette_index = 0;
    h.app.palette_armed = false;
    h.idle();
    h.type_text("写作统计");
    assert_eq!(h.app.palette_query, "写作统计");
    let out = h.idle();
    let pt = painted_text(&out);
    assert!(pt.contains("view.stats"), "面板里应列出 view.stats：{pt}");
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.stats_open, "命令面板里回车「写作统计」应打开面板");
    assert!(!h.app.palette_open, "执行后面板收起");
    let out = h.idle();
    assert!(h.app.stats_ui.hits.panel.width() > 300.0);
    assert!(panel_text(&h, &out).contains("写作统计"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. 面板内容：进度 / 逐章表 / a11y

#[test]
fn panel_shows_today_session_chapter_progress_and_manifest_ordered_chapter_table() {
    let (dir, project) = fixture("panel");
    let manifest_order = {
        fn walk(nodes: &[orditex_core::layout::ManifestNode], out: &mut Vec<String>) {
            for n in nodes {
                if n.kind == orditex_core::layout::NodeKind::Doc && !n.meta.archived {
                    out.push(n.path.clone());
                }
                walk(&n.children, out);
            }
        }
        let mut v = Vec::new();
        walk(&project.manifest().roots, &mut v);
        v
    };
    assert_eq!(manifest_order.len(), 3, "{manifest_order:?}");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);

    // 三篇依次上报：真实基线 → 再写一点
    open_doc(&mut h, &dir, "第一章.md"); // 基线 133（自然字数）
    assert_eq!(h.app.stats_record_for_test(DAY1, 143), 10); // 再写 10 个
    h.idle();
    open_doc(&mut h, &dir, "第二章.md"); // 基线 90（自然字数）
    assert_eq!(h.app.stats_record_for_test(DAY1, 90), 0, "同字数不重复计");
    h.idle();
    open_doc(&mut h, &dir, "第一卷/第三章.md"); // 基线 43，不增长
    h.idle();
    // 当前章回到第二章（最近一次上报）：90 / 100
    open_doc(&mut h, &dir, "第二章.md");
    assert_eq!(h.app.stats_record_for_test(DAY1, 90), 0);
    h.idle();
    set_goals(&mut h, StatsGoals::new(12, 10, 100), DAY1);
    let st = h.app.stats_rt.store.as_ref().unwrap();
    let sum = st.summary(DAY1);
    assert_eq!((sum.today_words, sum.session_words, sum.current_chapter_words), (10, 10, 90));
    assert_eq!(sum.current_rel.as_deref(), Some("第二章.md"));

    // 状态栏：今日 10 / 12，未达成不带勾
    let out = h.idle();
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 10 / 12 字"), "{stxt}");
    assert!(!stxt.contains("今日 10 / 12 字 ✓"), "未达成不该打勾");

    // 直接置 stats_open（等价于入口动作）：面板应自己初始化
    h.app.stats_open = true;
    h.idle();
    h.idle();
    let out = h.idle();
    let hits = h.app.stats_ui.hits.clone();
    assert!(hits.panel.width() > 300.0 && hits.panel.height() > 300.0, "面板应真的画出来：{:?}", hits.panel);
    assert!(hits.panel.width() <= PANEL_W + 0.5, "面板宽不应超过设定");
    assert!(hits.panel.width() <= h.size.x - 40.0 + 0.5);
    assert!(hits.daily.is_some() && hits.session.is_some() && hits.chapter.is_some(), "三个目标输入框都要在");
    assert!(hits.save.is_some(), "保存按钮要在");
    assert_eq!(h.app.stats_ui.daily, "12");
    assert_eq!(h.app.stats_ui.session, "10");
    assert_eq!(h.app.stats_ui.chapter, "100");

    let txt = panel_text(&h, &out);
    for want in [
        "写作统计", "今日已写", "10", "/ 12 字", "还差 2 字", "本次会话", "10 / 10 字", "本次目标已达成",
        "当前章", "第二章", "90 / 100 字", "按章字数", "3 篇", "目标设置", "保存目标", "日目标", "本次目标", "章节目标", "0 = 不设目标",
    ] {
        assert!(txt.contains(want), "面板里应有「{want}」：\n{txt}");
    }
    assert!(!txt.contains("今日目标已达成"), "10 < 12 不该说达成");

    // ---- 进度条：今日 = accent；会话 / 章节 = 墨色细条（把一点朱留给今日）----
    let track = hits.today_track.expect("今日底槽");
    let fill = hits.today_fill.expect("今日填充");
    assert!(has_filled(&out, track, theme::surface_2()));
    assert!(has_filled(&out, fill, theme::accent()), "今日进度条填充必须是 accent 实心块");
    assert!((fill.width() / track.width() - 10.0 / 12.0).abs() < 0.015, "今日比例 10/12：{}", fill.width() / track.width());
    let s_track = hits.session_track.expect("会话底槽");
    let s_fill = hits.session_fill.expect("会话填充");
    assert!(has_filled(&out, s_track, theme::surface_2()));
    assert!(has_filled(&out, s_fill, theme::ink_dim()), "会话条用墨色，不抢 accent");
    assert!((s_fill.width() / s_track.width() - 1.0).abs() < 0.001, "10 >= 10 应画满");
    let c_track = hits.chapter_track.expect("章节底槽");
    let c_fill = hits.chapter_fill.expect("章节填充");
    assert!(has_filled(&out, c_track, theme::surface_2()));
    assert!(has_filled(&out, c_fill, theme::ink_dim()));
    assert!((c_fill.width() / c_track.width() - 0.9).abs() < 0.02, "章节比例 90/100");
    // 整张面板里 accent 实心块只有今日那一条（A4 一点朱）
    let accent = theme::accent();
    let accent_blocks: Vec<_> = rect_shapes(&out).into_iter().filter(|r| r.fill == accent && r.rect.intersects(hits.panel)).collect();
    assert_eq!(accent_blocks.len(), 1, "面板里只该有一个 accent 实心块：{accent_blocks:?}");
    assert_eq!(accent_blocks[0].rect, fill);

    // ---- 逐章表：manifest 树序 + 字数 + 状态记号 ----
    assert_eq!(hits.rows.len(), 3, "逐章表应列出三篇：{:?}", hits.rows);
    let got_order: Vec<String> = hits.rows.iter().map(|(r, _)| r.clone()).collect();
    assert_eq!(got_order, manifest_order, "逐章表必须按 manifest 的树序");
    let words_by_rel: Vec<(String, u32)> = vec![
        ("第一章.md".into(), 143),
        ("第二章.md".into(), 90),
        ("第一卷/第三章.md".into(), 43),
    ];
    for (rel, rect) in &hits.rows {
        let row_txt = texts_in(&out, rect.expand(1.0)).join("|");
        let want = words_by_rel.iter().find(|(r, _)| r == rel).unwrap().1;
        assert!(row_txt.contains(&format!("{want} 字")), "{rel} 行应显示 {want} 字：{row_txt}");
        let mark = stats::chapter_mark(Some(want), 100);
        assert!(row_txt.contains(mark), "{rel} 行应有状态记号 {mark}：{row_txt}");
    }
    // 第一章 143 ≥ 100 → ●；第二章 90 < 100 → ◐；第三章 43 < 100 → ◐
    assert_eq!(stats::chapter_mark(Some(143), 100), "●");
    assert_eq!(stats::chapter_mark(Some(90), 100), "◐");
    assert_eq!(stats::chapter_mark(Some(0), 100), "○");
    assert_eq!(stats::chapter_mark(None, 100), "○");
    assert_eq!(stats::chapter_mark(Some(5), 0), "◐", "没设章节目标：写过就是 ◐");
    let row3 = hits.row_rect("第一卷/第三章.md").unwrap();
    assert!(texts_in(&out, row3.expand(1.0)).join("|").contains("第三章"));
    // 图例
    assert!(txt.contains("○ 未动笔") && txt.contains("◐ 在写") && txt.contains("● 已达章节目标"), "应有记号图例：{txt}");
    // 当前章那一行铺了 surface_2 底（只此一行）
    let row2 = hits.row_rect("第二章.md").unwrap();
    let shaded: Vec<_> = rect_shapes(&out).into_iter().filter(|r| r.fill == theme::surface_2() && (r.rect == row2 || r.rect == hits.row_rect("第一章.md").unwrap() || r.rect == row3)).collect();
    assert_eq!(shaded.len(), 1, "只有当前章那一行铺底：{shaded:?}");
    assert_eq!(shaded[0].rect, row2);

    // ---- 英文界面：面板不夹中文 ----
    h.app.lang = Lang::En;
    let out = h.settle(2);
    let hits = h.app.stats_ui.hits.clone();
    let etxt = texts_in(&out, hits.panel).join("\n");
    for want in ["Writing stats", "Written today", "/ 12 words", "2 words to go", "This session", "Session goal reached", "Current chapter", "Words by chapter", "3 chapters", "Goals", "Save goals", "Daily goal", "Session goal", "Chapter goal", "Not started", "In progress", "Chapter goal reached"] {
        assert!(etxt.contains(want), "英文面板缺「{want}」：\n{etxt}");
    }
    // 面板是半透明以外的浮层，但底下的正文 / 标签名（中文稿件）仍会被画出来并落在同一块矩形里：
    // 只核对面板自己的文案不夹中文（正文不算）。
    for zh_only in ["写作统计", "今日已写", "今日目标", "还差", "本次会话", "本次目标", "当前章", "按章字数", "目标设置", "保存目标", "日目标", "本次目标", "章节目标", "未动笔", "在写", "已达章节目标", "不设目标"] {
        assert!(!etxt.contains(zh_only), "英文面板夹了中文 UI 文案「{zh_only}」：\n{etxt}");
    }
    h.app.lang = Lang::Zh;
    let _ = h.idle();

    // ---- 无障碍：对话框 / 输入框名字 / 按钮 / 进度 / 列表行 ----
    h.ctx.enable_accesskit();
    let out = h.settle(2);
    let nodes = accesskit_nodes(&out);
    let has = |role: Role, name: &str| nodes.iter().any(|(r, n)| *r == role && n == name);
    assert!(has(Role::Dialog, "写作统计"), "应有名为写作统计的 Dialog：{:?}", nodes.iter().filter(|(r, _)| *r == Role::Dialog).collect::<Vec<_>>());
    for name in ["日目标（字）", "本次目标（字）", "章节目标（字）"] {
        assert!(nodes.iter().any(|(_, n)| n == name), "输入框缺 a11y 名字「{name}」：{:?}", nodes.iter().filter(|(_, n)| n.contains("目标（")).collect::<Vec<_>>());
    }
    assert!(has(Role::Button, "保存目标"), "保存按钮要有名字与 Button 角色");
    assert!(has(Role::Button, "关闭写作统计"), "关闭按钮要有名字");
    let bar = nodes.iter().find(|(r, n)| *r == Role::ProgressIndicator && n.contains("今日进度")).expect("今日进度条应有 ProgressIndicator 节点");
    assert!(bar.1.contains("10 / 12"), "进度节点要念出 10 / 12：{}", bar.1);
    let items: Vec<&String> = nodes.iter().filter(|(r, _)| *r == Role::ListItem).map(|(_, n)| n).collect();
    assert!(items.iter().any(|n| n.contains("第一章") && n.contains("143 字") && n.contains("已达章节目标")), "逐章行应是带字数与状态的 ListItem：{items:?}");
    assert!(items.iter().any(|n| n.contains("第二章") && n.contains("90 字") && n.contains("在写") && n.contains("当前章")), "{items:?}");
    h.ctx.disable_accesskit();
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. 改目标：保存 / 落盘 / 状态栏即时刷新 / 重开保留

#[test]
fn editing_goals_typing_does_not_leak_into_doc_and_save_persists_and_refreshes_statusbar() {
    let (dir, project) = fixture("goals");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md"); // 基线 133（自然字数）
    assert_eq!(h.app.stats_record_for_test(DAY1, 143), 10); // 再写 10 个
    h.idle();
    h.app.stats_open_panel();
    h.idle();
    h.idle();
    assert!(h.app.stats_open);
    let hits = h.app.stats_ui.hits.clone();
    let before_text = doc_text(&h);
    assert!(before_text.starts_with("# 第一章"));
    assert!(h.app.doc().path.as_ref().unwrap().ends_with("第一章.md"));

    // ---- 日目标：点进去，退格删掉 "0"，打 120 ----
    let daily = hits.daily.expect("日目标输入框");
    h.click_at(daily.center());
    h.tap(Key::Backspace);
    h.type_text("120");
    assert_eq!(h.app.stats_ui.daily, "120", "日目标框应收到键入的 120");
    assert_eq!(doc_text(&h), before_text, "往目标框里打数字绝不能同时写进正文");
    assert!(!h.app.doc().dirty, "正文没被碰过，不该变脏");
    assert_eq!(h.app.stats_rt.store.as_ref().unwrap().doc_words("第一章.md"), Some(143), "正文字数也不该被目标框的数字带偏");

    // ---- 本次目标 50、章节目标 200 ----
    let session = h.app.stats_ui.hits.session.expect("本次目标输入框");
    h.click_at(session.center());
    h.tap(Key::Backspace);
    h.type_text("50");
    assert_eq!(h.app.stats_ui.session, "50");
    let chapter = h.app.stats_ui.hits.chapter.expect("章节目标输入框");
    h.click_at(chapter.center());
    h.tap(Key::Backspace);
    h.type_text("200");
    assert_eq!(h.app.stats_ui.chapter, "200");
    assert_eq!(doc_text(&h), before_text, "三个框都打完，正文仍一字未动");
    // 还没点保存：磁盘上目标一个都没变，状态栏也还没变
    assert!(!stats_file(&dir).exists() || disk(&dir)["goals"]["daily"].as_u64().unwrap_or(0) == 0, "没点保存不该写目标");
    let out = h.idle();
    assert!(painted_text(&out).contains("今日 10 字"), "没保存前状态栏不显示未保存的目标");

    // ---- 点「保存目标」 ----
    let save = h.app.stats_ui.hits.save.expect("保存按钮");
    h.click_at(save.center());
    h.settle(2);
    let note = h.app.stats_ui.note.clone().expect("保存后应有就地回执");
    assert_eq!(note.kind, NoteKind::Ok, "{note:?}");
    assert_eq!(note.text, stats::saved_note(true));
    let d = disk(&dir);
    assert_eq!(d["goals"]["daily"], 120);
    assert_eq!(d["goals"]["session"], 50);
    assert_eq!(d["goals"]["chapter"], 200);
    assert_eq!(d["days"][DAY1]["words"], 10, "统计与目标同在一个文件，互不覆盖");
    assert_eq!(d["docs"]["第一章.md"]["words"], 143);
    assert!(h.app.stats_open, "保存后面板留着，结果就地可见");
    // 状态栏立即刷新（下一帧就是新目标）
    let out = h.settle(2);
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 10 / 120 字"), "保存后状态栏应立刻显示新目标：{stxt}");
    let hits2 = h.app.status_hits.clone();
    let track = hits2.stats_bar.expect("有日目标应有底槽");
    let fill = hits2.stats_fill.expect("有进度应有填充");
    assert!(has_filled(&out, fill, theme::accent()));
    assert!((fill.width() / track.width() - 10.0 / 120.0).abs() < 0.02, "状态栏比例跟随新目标");
    // 面板里的读数也刷新了
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("10 / 120 字"), "{ptxt}");
    assert!(ptxt.contains("10 / 50 字"), "{ptxt}");
    assert!(ptxt.contains("143 / 200 字"), "{ptxt}");
    assert!(ptxt.contains("已保存目标"), "{ptxt}");
    let ac = h.app.stats_ui.hits.today_fill.expect("今日填充");
    assert!(has_filled(&out, ac, theme::accent()));

    // ---- 没改动再点保存：回执「目标没有变化」，不写盘 ----
    let bytes_before = std::fs::read(stats_file(&dir)).unwrap();
    let save = h.app.stats_ui.hits.save.expect("保存按钮");
    h.click_at(save.center());
    h.settle(2);
    let note = h.app.stats_ui.note.clone().unwrap();
    assert_eq!(note.kind, NoteKind::Info, "{note:?}");
    assert_eq!(note.text, "目标没有变化");
    assert_eq!(bytes_before, std::fs::read(stats_file(&dir)).unwrap(), "没有变化不写盘");
    let out = h.idle();
    assert!(panel_text(&h, &out).contains("目标没有变化"), "回执要画在面板里");

    // ---- 非法输入：就地报错、一个字节都不写、状态栏不变 ----
    let bytes_before = std::fs::read(stats_file(&dir)).unwrap();
    let daily = h.app.stats_ui.hits.daily.expect("日目标输入框");
    h.click_at(daily.center());
    h.type_text("x");
    assert_ne!(h.app.stats_ui.daily, "120", "不该还是合法的 120");
    assert!(h.app.stats_ui.daily.contains('x') && h.app.stats_ui.daily.len() <= 4, "键入的 x 进了输入框：{:?}", h.app.stats_ui.daily);
    let bad_raw = h.app.stats_ui.daily.clone();
    assert_eq!(doc_text(&h), before_text, "正文仍然不动");
    let save = h.app.stats_ui.hits.save.expect("保存按钮");
    h.click_at(save.center());
    h.settle(2);
    let note = h.app.stats_ui.note.clone().unwrap();
    assert_eq!(note.kind, NoteKind::Error, "{note:?}");
    assert!(note.text.contains("日目标") && note.text.contains(&bad_raw), "错误要说清哪个字段、收到了什么：{} / {:?}", note.text, bad_raw);
    assert_eq!(bytes_before, std::fs::read(stats_file(&dir)).unwrap(), "非法输入不写盘");
    assert_eq!(h.app.stats_rt.store.as_ref().unwrap().goals(), StatsGoals::new(120, 50, 200), "内存里的目标也不变");
    let out = h.idle();
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("日目标要填 0 或正整数"), "错误应画在面板里：{ptxt}");
    assert!(painted_text(&out).contains("今日 10 / 120 字"), "状态栏仍是旧目标");

    // ---- 重开工程（新进程 / 新 app）：目标与今日字数都还在，本次会话归零 ----
    let h2_project = Project::open(&dir).unwrap();
    let mut h2 = H::new();
    h2.app.stats_override_day(Some(DAY1));
    with_project(&mut h2, h2_project);
    open_doc(&mut h2, &dir, "第一章.md");
    h2.settle(2);
    let st = h2.app.stats_rt.store.as_ref().expect("重开后应载入 stats.json");
    assert_eq!(st.goals(), StatsGoals::new(120, 50, 200), "重开保留目标");
    let sum = st.summary(DAY1);
    // 重开时磁盘基线 143 回落到真实 133：今日净增同样扣 10，会话已在新进程从 0 起算，夹到 0。
    assert_eq!((sum.today_words, sum.session_words, sum.current_chapter_words), (0, 0, 133));
    let out = h2.idle();
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 0 / 120 字"), "重开后状态栏显示扣除后的今日进度：{stxt}");
    h2.app.stats_open_panel();
    let out = h2.settle(2);
    assert_eq!(h2.app.stats_ui.daily, "120");
    assert_eq!(h2.app.stats_ui.session, "50");
    assert_eq!(h2.app.stats_ui.chapter, "200");
    let ptxt = panel_text(&h2, &out);
    assert!(ptxt.contains("0 / 120 字") && ptxt.contains("0 / 50 字") && ptxt.contains("133 / 200 字"), "重开后净额扣除后的读数：{ptxt}");
    assert!(ptxt.contains("133 字"), "逐章表字数来自 docs 缓存（重开后不必扫正文）：{ptxt}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enter_in_goal_field_saves_and_goal_met_copy_and_fill_saturate() {
    let (dir, project) = fixture("met");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md"); // 基线 133
    assert_eq!(h.app.stats_record_for_test(DAY1, 153), 20); // 今日写到 153：+20
    h.idle();
    h.app.stats_open_panel();
    h.settle(2);
    // 日目标：退格删 0 → 打 "15" → 回车 = 保存
    let daily = h.app.stats_ui.hits.daily.expect("日输入框");
    h.click_at(daily.center());
    h.tap(Key::Backspace);
    h.type_text("15");
    assert_eq!(h.app.stats_ui.daily, "15");
    h.tap(Key::Enter);
    h.settle(2);
    let note = h.app.stats_ui.note.clone().expect("回车保存后应有回执");
    assert_eq!(note.kind, NoteKind::Ok, "单行框回车应保存：{note:?}");
    assert!(h.app.stats_open, "保存后面板仍开着");
    assert_eq!(disk(&dir)["goals"]["daily"], 15);
    assert_eq!(h.app.stats_rt.store.as_ref().unwrap().goals(), StatsGoals::new(15, 0, 0));

    // 20 ≥ 15：面板说「今日目标已达成」，墨条画满 accent，状态栏带 ✓
    let out = h.settle(2);
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("今日目标已达成"), "{ptxt}");
    assert!(!ptxt.contains("还差"), "达成后不再说还差：{ptxt}");
    let hits = h.app.stats_ui.hits.clone();
    let track = hits.today_track.expect("底槽");
    let fill = hits.today_fill.expect("满条");
    assert!((fill.width() - track.width()).abs() < 0.01, "超额时进度条画满");
    assert!(has_filled(&out, fill, theme::accent()));
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 20 / 15 字 ✓"), "达成时状态栏带勾（不只靠颜色）：{stxt}");
    // 英文
    h.app.lang = Lang::En;
    let out = h.settle(2);
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("Today's goal reached"), "{ptxt}");
    assert!(painted_text(&out).contains("Today 20 / 15 words ✓"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 5. 跨日

#[test]
fn injected_day_switch_zeroes_today_and_session_and_starts_a_new_bucket() {
    let (dir, project) = fixture("days");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md"); // 基线 133
    assert_eq!(h.app.stats_record_for_test(DAY1, 140), 7);
    h.idle();
    set_goals(&mut h, StatsGoals::new(50, 40, 0), DAY1);
    let out = h.idle();
    assert!(painted_text(&out).contains("今日 7 / 50 字"));
    assert!(h.app.status_hits.stats_fill.is_some());
    h.app.stats_open_panel();
    let out = h.settle(2);
    assert!(panel_text(&h, &out).contains("7 / 50 字"));
    assert!(panel_text(&h, &out).contains("7 / 40 字"));
    assert!(panel_text(&h, &out).contains("还差 43 字"));

    // 注入第二天：今日归零、会话归零；昨天那一桶还在
    h.app.stats_override_day(Some(DAY2));
    let out = h.settle(2);
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 0 / 50 字"), "新的一天今日已写归零：{stxt}");
    assert!(h.app.status_hits.stats_fill.is_none(), "0 字不画填充");
    let st = h.app.stats_rt.store.as_ref().unwrap();
    assert_eq!(st.today_words(DAY2), 0);
    assert_eq!(st.summary(DAY2).session_words, 0, "会话不跨日延续");
    assert_eq!(st.today_words(DAY1), 7, "昨天的桶保留");
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("0 / 50 字") && ptxt.contains("0 / 40 字"), "面板读数跟着新一天：{ptxt}");

    // 第二天再写 5 个：只进第二天的桶，会话重新起算
    assert_eq!(h.app.stats_record_for_test(DAY2, 145), 5);
    let out = h.settle(2);
    let stxt = painted_text(&out);
    assert!(stxt.contains("今日 5 / 50 字"), "{stxt}");
    let st = h.app.stats_rt.store.as_ref().unwrap();
    assert_eq!((st.today_words(DAY2), st.session_words(), st.today_words(DAY1)), (5, 5, 7));
    assert!(h.app.stats_flush_now(DAY2));
    let d = disk(&dir);
    assert_eq!(d["days"][DAY1]["words"], 7);
    assert_eq!(d["days"][DAY2]["words"], 5);
    assert_eq!(d["docs"]["第一章.md"]["words"], 145);
    let out = h.idle();
    let ptxt = panel_text(&h, &out);
    assert!(ptxt.contains("5 / 50 字") && ptxt.contains("5 / 40 字") && ptxt.contains("145"), "{ptxt}");

    // 再切回第一天：那天的读数原样回来（今日 7，会话属于第二天所以为 0）
    h.app.stats_override_day(Some(DAY1));
    let out = h.settle(2);
    assert!(painted_text(&out).contains("今日 7 / 50 字"));
    let sum = h.app.stats_rt.store.as_ref().unwrap().summary(DAY1);
    assert_eq!((sum.today_words, sum.session_words), (7, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 6. 非工程：不显示、不写盘

#[test]
fn without_project_stats_are_disabled_silent_and_never_written() {
    let dir = tmpdir("nonproj");
    std::fs::write(dir.join("孤立.md"), "# 孤立\n\n孤零零的一段。\n").unwrap();
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    // 没有 project：单独打开一个工程外的文件
    let doc = Document::from_path(dir.join("孤立.md")).expect("打开孤立文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.idle();
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(!txt.contains("今日 0 字") && !txt.contains("今日 "), "非工程状态栏不该出现今日统计：{txt}");
    assert!(!txt.contains("写作统计"), "非工程不该画出统计面板");
    assert!(h.app.status_hits.stats.is_none() && h.app.status_hits.stats_bar.is_none() && h.app.status_hits.stats_fill.is_none());
    assert!(h.app.stats_rt.store.is_none(), "非工程不建 store");

    // 打字 + 等过所有节流窗口 + 保存：一个字节都不该落到磁盘（不写 .orditex，更不写 stats.json）
    h.type_text(&"字".repeat(12));
    h.settle((SAVE_INTERVAL_SECS / DT).ceil() as usize + 10);
    h.app.run_command(orditex_core::CommandId::DocSave);
    h.settle(4);
    assert!(h.app.stats_rt.store.is_none());
    assert!(!stats_file(&dir).exists(), "非工程不写 stats.json");
    let out = h.idle();
    assert!(!painted_text(&out).contains("今日 "), "非工程绝不显示目标进度");
    // 文档本身照常保存（统计不干扰正常写作）
    assert!(std::fs::read_to_string(dir.join("孤立.md")).unwrap().contains("字字"));

    // 非工程也能打开面板：给空态提示 + 下一步，不给表单 / 保存按钮 / 逐章表
    h.app.stats_open_panel();
    let out = h.settle(2);
    let hits = h.app.stats_ui.hits.clone();
    assert!(hits.panel.width() > 200.0, "面板本身要画出来（给提示）");
    assert!(hits.close.width() > 0.0, "× 仍可关");
    assert!(hits.daily.is_none() && hits.session.is_none() && hits.chapter.is_none(), "非工程不给空表单");
    assert!(hits.save.is_none(), "非工程不给保存按钮");
    assert!(hits.today_track.is_none() && hits.rows.is_empty());
    let ptxt = panel_text(&h, &out);
    let (head, hint) = stats::no_project_copy(true);
    assert!(ptxt.contains("写作统计"), "{ptxt}");
    assert!(ptxt.contains(head), "空态应说清发生了什么：{ptxt}");
    assert!(ptxt.contains(hint), "空态应给下一步：{ptxt}");
    assert!(!ptxt.contains("保存目标") && !ptxt.contains("按章字数"), "非工程不该画表单与表格：{ptxt}");
    h.app.lang = Lang::En;
    let out = h.settle(2);
    let etxt = panel_text(&h, &out);
    let (eh, ehint) = stats::no_project_copy(false);
    assert!(etxt.contains("Writing stats") && etxt.contains(eh) && etxt.contains(ehint), "{etxt}");
    for zh_only in ["写作统计只在工程里可用", "先打开或新建一个工程", "保存目标", "按章字数", "目标设置", "关闭写作统计"] {
        assert!(!etxt.contains(zh_only), "英文空态夹中文 UI 文案「{zh_only}」：{etxt}");
    }
    h.app.lang = Lang::Zh;
    // 关掉后仍什么都没写
    h.tap(Key::Escape);
    assert!(!h.app.stats_open);
    assert!(!stats_file(&dir).exists(), "非工程全程不写 stats.json");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 7. 关闭路径 + 空态 + 窄窗

#[test]
fn panel_closes_on_esc_close_button_and_scrim_click_but_not_inside_clicks() {
    let (dir, project) = fixture("close");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");

    // Esc
    h.app.stats_open_panel();
    h.settle(2);
    assert!(h.app.stats_open);
    h.tap(Key::Escape);
    assert!(!h.app.stats_open, "Esc 关闭");
    assert!(h.app.stats_ui.hits.panel == Rect::NOTHING);
    assert!(h.app.stats_ui.note.is_none());

    // ×
    h.app.stats_open_panel();
    h.settle(2);
    let x = h.app.stats_ui.hits.close;
    assert!(x.width() >= 20.0 && x.height() >= 20.0, "× 可点热区够大：{x:?}");
    h.click_at(x.center());
    assert!(!h.app.stats_open, "× 关闭");
    let out = h.idle();
    assert!(!painted_text(&out).contains("目标设置"), "关掉后不再画面板内容");

    // 点面板里的空白（标题左侧）不关
    h.app.stats_open_panel();
    h.settle(2);
    let panel = h.app.stats_ui.hits.panel;
    h.click_at(Pos2::new(panel.left() + 40.0, panel.top() + 24.0));
    h.idle();
    assert!(h.app.stats_open, "点在面板里的空白处不该关");
    // 点遮罩（面板外）= 关
    h.click_at(Pos2::new(12.0, h.size.y * 0.5));
    h.idle();
    assert!(!h.app.stats_open, "点遮罩关闭");

    // 再打开：表单重新从 store 读（没保存的输入不会留下）
    h.app.stats_open_panel();
    h.settle(2);
    let daily = h.app.stats_ui.hits.daily.unwrap();
    h.click_at(daily.center());
    h.type_text("999");
    assert!(h.app.stats_ui.daily.contains("999"));
    h.tap(Key::Escape);
    assert!(!h.app.stats_open);
    assert!(!stats_file(&dir).exists() || disk(&dir)["goals"]["daily"].as_u64().unwrap_or(0) == 0, "没点保存的输入不落盘");
    h.app.stats_open_panel();
    h.settle(2);
    assert_eq!(h.app.stats_ui.daily, "0", "重新打开：表单回到 store 里的目标");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn narrow_window_omits_status_stats_gracefully_and_never_overlaps() {
    let (dir, project) = fixture("narrow");
    // 窄到放不下：今日读数整段省略，基础状态栏文字 / 右侧信息不重叠、不回归
    let mut h = H::with_size(560.0, 620.0);
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    // Create 30 real CJK words so the live recount is +30 (synthetic jumps would now be corrected downward).
    h.type_text(&"字".repeat(30)); h.settle(2);
    h.idle();
    set_goals(&mut h, StatsGoals::new(1000, 0, 0), DAY1);
    let out = h.idle();
    let hits = h.app.status_hits.clone();
    let txt = painted_text(&out);
    if let Some(r) = hits.stats {
        // 若还放得下：也不能压到右侧
        assert!(r.right() <= hits.right_text.left(), "统计读数压到了右侧信息：{r:?} vs {:?}", hits.right_text);
    } else {
        assert!(!txt.contains("今日 30 / 1000 字"), "放不下就该整段省略，而不是画一半");
        assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none());
        // 基础状态栏仍在
        assert!(txt.contains("字符") && txt.contains("Markdown"), "基础状态栏文字不能丢：{txt}");
        assert!(txt.contains("仅当前行") || txt.contains("全显示"), "右侧信息仍在：{txt}");
    }
    // 宽窗里同一份数据必须显示且不重叠
    let mut w = H::new();
    w.app.stats_override_day(Some(DAY1));
    w.app.project = Some(Project::open(&dir).unwrap());
    w.app.sidebar.mode = Some(Mode::Binder);
    w.idle();
    w.idle();
    open_doc(&mut w, &dir, "第一章.md");
    w.settle(2);
    let out = w.idle();
    let hits = w.app.status_hits.clone();
    assert!(hits.stats.is_some(), "宽窗应有统计读数");
    let r = hits.stats.unwrap();
    assert!(r.left() >= hits.left_text.right(), "不能压左侧基础文字");
    assert!(r.right() <= hits.right_text.left(), "不能压右侧信息");
    let txt = painted_text(&out);
    assert!(txt.contains("今日 30 / 1000 字"), "宽窗显示：{txt}");
    // 脏文档 + 有统计：脏点也不能压到统计读数或右侧信息
    w.app.doc_mut().dirty = true;
    let out = w.settle(2);
    let hits = w.app.status_hits.clone();
    if let Some(dot) = hits.dirty {
        // P3a（2026-12-15）：统计段搬到状态栏正中后，脏点回到左串之后的原锚点（它属于左侧「文档状态」），
        // 不再跟在统计读数右边。这里只更新坐标推导，断言不放宽：仍夹在左串与右串之间，
        // 且与统计读数、统计可点热区（含脏点自己的悬停外扩）都不得相交。
        assert!(
            dot.left() >= hits.left_text.right() + 2.0,
            "脏点压到了左侧基础文字：{dot:?} vs {:?}",
            hits.left_text
        );
        assert!(!dot.intersects(r), "脏点不能压到统计读数：{dot:?} vs {r:?}");
        if let Some(zone) = hits.stats_zone {
            assert!(!dot.expand(2.0).intersects(zone), "脏点的悬停块不能压到统计热区：{dot:?} vs {zone:?}");
        }
        assert!(dot.right() <= hits.right_text.left() - 2.0, "脏点不能压到右侧信息");
    }
    let _ = painted_text(&out);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 8. 纯函数 / 面板边界

#[test]
fn copy_and_parse_helpers_are_bilingual_and_strict() {
    // 目标输入：空 = 0；纯数字 = 值；其余一律拒绝（负数 / 小数 / 符号 / 中文 / 溢出）
    assert_eq!(stats::parse_goal_field(""), Ok(0));
    assert_eq!(stats::parse_goal_field("   "), Ok(0));
    assert_eq!(stats::parse_goal_field("0"), Ok(0));
    assert_eq!(stats::parse_goal_field(" 1000 "), Ok(1000));
    assert_eq!(stats::parse_goal_field("00120"), Ok(120));
    assert_eq!(stats::parse_goal_field("4294967295"), Ok(u32::MAX));
    for bad in ["-5", "-0", "+5", "1.5", "1 000", "abc", "120x", "一千", "4294967296", "99999999999999999999", "1e3"] {
        assert!(stats::parse_goal_field(bad).is_err(), "{bad:?} 不该被接受");
    }
    let zh_err = stats::goal_field_error(0, "120x", true);
    assert!(zh_err.contains("日目标") && zh_err.contains("120x") && zh_err.contains("0 或正整数"), "{zh_err}");
    let en_err = stats::goal_field_error(1, "-5", false);
    assert!(en_err.contains("Session goal") && en_err.contains("-5"), "{en_err}");
    assert!(!has_cjk(&en_err));

    // 记号与状态随目标有无而变；英文文案不夹中文
    assert_eq!(stats::chapter_status(Some(120), 100, true), "已达章节目标");
    assert_eq!(stats::chapter_status(Some(90), 100, true), "在写");
    assert_eq!(stats::chapter_status(Some(0), 100, true), "未动笔");
    assert_eq!(stats::chapter_status(None, 100, true), "未动笔");
    assert_eq!(stats::chapter_status(Some(10), 0, true), "在写");
    for f in [stats::title, stats::today_label, stats::session_label, stats::chapter_label, stats::chapters_heading, stats::goals_heading, stats::save_label, stats::saved_note, stats::unchanged_note, stats::met_today_label, stats::met_session_label, stats::met_chapter_label, stats::no_daily_goal_hint, stats::first_words_hint, stats::field_unit_hint] {
        assert!(!f(true).is_empty());
        assert!(!f(false).is_empty());
        assert!(!has_cjk(f(false)), "英文文案夹了中文：{}", f(false));
    }
    assert!(has_cjk(stats::legend(true, true)) && !has_cjk(stats::legend(false, true)) && !has_cjk(stats::legend(false, false)));
    let en_texts: Vec<String> = vec![
        stats::title(false).to_string(),
        stats::today_label(false).to_string(),
        stats::session_label(false).to_string(),
        stats::chapter_label(false).to_string(),
        stats::chapters_heading(false).to_string(),
        stats::goals_heading(false).to_string(),
        stats::save_label(false).to_string(),
        stats::saved_note(false).to_string(),
        stats::unchanged_note(false).to_string(),
        stats::met_today_label(false).to_string(),
        stats::met_session_label(false).to_string(),
        stats::met_chapter_label(false).to_string(),
        stats::no_daily_goal_hint(false).to_string(),
        stats::first_words_hint(false).to_string(),
        stats::legend(false, true).to_string(),
        stats::legend(false, false).to_string(),
        stats::save_error_text("disk full", false),
        stats::remaining_text(1, false),
        stats::count_text(1, false),
        stats::count_text(2, false),
        stats::goal_field_error(0, "x", false),
    ];
    for s in &en_texts {
        assert!(!has_cjk(s), "英文文案夹了中文：{s}");
        assert!(!s.is_empty());
    }
    assert!(stats::save_error_text("disk full", true).contains("disk full"));
    assert!(stats::save_error_text("disk full", false).contains("disk full"));
    assert_eq!(stats::remaining_text(3, true), "还差 3 字");
    assert_eq!(stats::remaining_text(1, false), "1 word to go");
    assert_eq!(stats::count_text(1, true), "1 篇");
    assert_eq!(stats::count_text(2, false), "2 chapters");
    let (h1, h2) = stats::no_project_copy(true);
    assert!(h1.contains("工程") && h2.contains("工程"), "非工程空态要说人话并给下一步");
    let (e1, e2) = stats::no_project_copy(false);
    assert!(!has_cjk(e1) && !has_cjk(e2));
    assert_eq!(stats::saved_note(true), "已保存目标");
    assert_eq!(stats::unchanged_note(true), "目标没有变化");
    assert_eq!(stats::title(true), "写作统计");
    assert_eq!(stats::title(false), "Writing stats");
    assert_eq!(ID_DAILY, "f25_stats_goal_daily");
    assert_eq!(ID_SESSION, "f25_stats_goal_session");
    assert_eq!(ID_CHAPTER, "f25_stats_goal_chapter");
    assert!(MAX_SCAN_DOCS >= 100);
}

#[test]
fn empty_project_panel_gives_guidance_and_works_without_any_stats_file() {
    // 没有任何正文的工程
    let dir = tmpdir("empty");
    let project = Project::create(&dir, "空工程").unwrap();
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    h.idle();
    assert!(!stats_file(&dir).exists(), "只打开空工程不写 stats.json");
    h.app.stats_open_panel();
    let out = h.settle(2);
    let hits = h.app.stats_ui.hits.clone();
    let txt = panel_text(&h, &out);
    assert!(hits.rows.is_empty());
    let (h1, h2) = stats::no_chapters_copy(true);
    assert!(txt.contains(h1) && txt.contains(h2), "没有章节要给空态与下一步：\n{txt}");
    assert!(txt.contains("还没有字数记录"), "当前章空态：\n{txt}");
    assert!(hits.today_track.is_none(), "没设日目标不画空条");
    assert!(hits.daily.is_some() && hits.save.is_some(), "空工程仍可设目标");
    // 设一个目标 → 写盘 → 文件重建出来，源稿目录仍为空工程
    let save = hits.save.unwrap();
    h.click_at(save.center());
    h.settle(2);
    assert!(h.app.stats_ui.note.as_ref().map(|n| n.kind == NoteKind::Info).unwrap_or(false), "三个 0 → 0 没变化");
    let daily = h.app.stats_ui.hits.daily.unwrap();
    h.click_at(daily.center());
    h.tap(Key::Backspace);
    h.type_text("300");
    let save = h.app.stats_ui.hits.save.unwrap();
    h.click_at(save.center());
    h.settle(2);
    assert_eq!(disk(&dir)["goals"]["daily"], 300);
    assert!(disk(&dir)["docs"].as_object().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleting_stats_file_rebuilds_from_scratch_on_next_run() {
    let (dir, project) = fixture("rebuild");
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    assert_eq!(h.app.stats_record_for_test(DAY1, 143), 10);
    h.idle();
    set_goals(&mut h, StatsGoals::new(100, 0, 0), DAY1);
    assert_eq!(disk(&dir)["goals"]["daily"], 100);

    // 用户删了 .orditex/stats.json：下一次打开工程自动从基线重建，不崩、不报错
    std::fs::remove_file(stats_file(&dir)).unwrap();
    let mut h2 = H::new();
    h2.app.stats_override_day(Some(DAY1));
    with_project(&mut h2, Project::open(&dir).unwrap());
    open_doc(&mut h2, &dir, "第一章.md");
    h2.settle(2);
    let st = h2.app.stats_rt.store.as_ref().unwrap();
    assert_eq!(st.goals(), StatsGoals::default(), "文件删了，目标也回到未设");
    assert_eq!(st.today_words(DAY1), 0);
    assert_eq!(st.doc_words("第一章.md"), Some(133), "重新立基线（自然字数 133）");
    assert!(stats_file(&dir).is_file(), "打开文档后下一次保存应重建 stats.json");
    let out = h2.idle();
    let txt = painted_text(&out);
    assert!(txt.contains("今日 0 字"), "状态栏按空统计显示，不报错：{txt}");
    assert!(h2.app.stats_rt.save_error.is_none());
    // 再写 3 个字：又正常计数
    h2.type_text("雨雨雨");
    h2.settle((SAVE_INTERVAL_SECS / DT).ceil() as usize + 6);
    assert_eq!(disk(&dir)["days"][DAY1]["words"], 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn damaged_stats_file_falls_back_to_empty_and_recovers_on_save() {
    let (dir, project) = fixture("damaged");
    std::fs::write(stats_file(&dir), b"{ not json").unwrap();
    let mut h = H::new();
    h.app.stats_override_day(Some(DAY1));
    with_project(&mut h, project);
    {
        let st = h.app.stats_rt.store.as_ref().expect("坏文件也应有空 store");
        assert!(st.damaged_on_load(), "坏文件应标出来（此刻还没保存，标记还在）");
        assert_eq!(st.goals(), StatsGoals::default());
        assert_eq!(st.summary(DAY1).today_words, 0);
    }
    open_doc(&mut h, &dir, "第一章.md");
    h.settle(2);
    assert!(!h.app.stats_rt.store.as_ref().unwrap().damaged_on_load(), "写一次就重建干净");
    // 基线写入 → 重建出合法文件
    assert!(stats_file(&dir).is_file());
    let d = disk(&dir);
    assert_eq!(d["docs"]["第一章.md"]["words"], 133);
    assert!(h.app.stats_rt.save_error.is_none(), "坏文件静默回退，不该弹错");
    let out = h.idle();
    assert!(painted_text(&out).contains("今日 0 字"));
    let _ = std::fs::remove_dir_all(&dir);
}
// ==================================================================== P2 墨色 kit 面板级验收（2026-12-15）

/// 统计页的 kit 落地：× hover 是中性墨（不是旧 10% 的 theme::hover）；主按钮 hover/pressed/focus 光环走 kit 刻度；
/// 非法目标字段**保持键盘焦点时池底仍是 alert_wash**（旧实现 focus 会把错误红底盖成 accent_wash，本用例直接抓回归）。
#[test]
fn kit_tokens_drive_stats_close_save_and_invalid_field_stays_alert_while_focused() {
    let (dir, project) = fixture("kitstats");
    let mut h = H::new();
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    h.idle();
    h.app.stats_open_panel();
    h.idle();
    h.idle();
    assert!(h.app.stats_open);
    let hits = h.app.stats_ui.hits.clone();
    let surface = theme::surface();
    let ink = theme::ink();
    let paper = theme::paper();

    // ① ×：hover 底 = mix(surface, ink, 7%)，不再是旧的 theme::hover()（paper→ink 10%）。
    let close = hits.close;
    assert!(close.width() >= 24.0 && close.height() >= 24.0, "× 的命中区不应小于 24×24");
    let _ = h.frame(vec![Event::PointerMoved(close.center())]);
    let out = h.idle();
    assert!(has_filled(&out, close, theme::mix(surface, ink, 0.07)), "× hover 应是所在 surface 上的中性墨 7%");
    assert!(!has_filled(&out, close, theme::hover()), "× hover 不应再是旧 role hover（10%）");
    // 移开指针：× 回静止（无底）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    assert!(!has_filled(&out, close, theme::mix(surface, ink, 0.07)));

    // ② 墨印主按钮：rest ink → hover 向纸 8% → pressed 16% → focus 外圈 accent_wash 光环 + 底仍墨。
    let save = hits.save.expect("保存按钮");
    let out = h.idle();
    assert!(has_filled(&out, save, ink), "静止：墨印主按钮 = ink 实底");
    let _ = h.frame(vec![Event::PointerMoved(save.center())]);
    let out = h.idle();
    assert!(has_filled(&out, save, theme::mix(ink, paper, 0.08)), "主按钮 hover = mix(ink, paper, 8%)");
    let press = Event::PointerButton { pos: save.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![press]);
    assert!(has_filled(&out, save, theme::mix(ink, paper, 0.16)), "主按钮 pressed = mix(ink, paper, 16%)");
    let release = Event::PointerButton { pos: save.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![release]);
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f25_stats_save_btn")));
    let out = h.idle();
    assert!(has_filled(&out, save, ink), "focus 时墨印底不变（仍是 ink）");
    assert!(has_filled(&out, save.expand(orditex_gui::ui::kit::HALO), theme::accent_wash()), "focus 应在外圈垫 accent_wash 色块 halo=2");

    // ③ 非法目标 + 仍是键盘焦点：池底 alert_wash，绝不能被 focus 的 accent_wash 盖掉。
    h.app.stats_ui.daily = "12x".to_string();
    let daily = h.app.stats_ui.hits.daily.expect("日目标输入框");
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new(ID_DAILY)));
    let out = h.idle();
    assert!(has_filled(&out, daily, theme::alert_wash()), "非法目标字段聚焦时池底仍应是 alert_wash");
    assert!(!has_filled(&out, daily, theme::accent_wash()), "invalid 必须压过 focus：不得染成 accent_wash");
    assert!(!h.app.stats_ui.daily.is_empty());
}