//! P3a 验收：写作统计常显在编辑器底栏（状态栏）**水平正中**、整段可点 → 打开现有详情弹窗。
//!
//! docs/45 §2/§4 用户 2026-12-15 拍板；docs/43 A6 状态语法。
//! 全部无头真实绘制（egui::Context::run + 真字体排版 + 合成指针/键盘事件），不依赖窗口。
//!
//! 覆盖：
//! 1. `layout_stats` 纯几何降级阶梯（整组居中 → 舍墨条 · 文字居中 → 文字在空带内让位 → 整段省略）；
//! 2. 宽窗 1280：Zh 读数 + 墨条整组视觉中心 == 状态栏中心；墨条在文字右 10pt、56×3.5；
//! 3. 中英界面 / 长数字 / 有目标 / 无目标 / 0 字 / 超额 ✓；
//! 4. hover = kit 中性墨托底 + 字加深 + PointingHand + tooltip；真实点击文字区与墨条区都开面板；正文逐字节不变、不泄漏键盘；
//! 5. 窄窗 820 / 720 / 620 三档真实字体宽度下的降级，绝不与左串/右串/脏点重叠；英文更宽自然更早省略；
//! 6. 脏点回到左串之后锚定、与统计热区互不相交；深色预设下配色走 theme/kit 角色；
//! 7. a11y：Button 名字保留今日字数/日目标；有目标时另有 ProgressIndicator（数值范围）。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::sidebar::Mode as SidebarMode;
use orditex_gui::theme::{self, Mode as ThemeMode};
use orditex_gui::ui::statusbar::{self, StatusHits};
use orditex_gui::ui::kit;
use orditex_store::{count_words, Project, StatsGoals};

const DT: f64 = 1.0 / 60.0;
const WIN_H: f32 = 800.0;
const DAY: &str = "2026-12-15";

static TMP_SEQ: Mutex<u64> = Mutex::new(0);
/// theme 的当前模式/预设是进程级全局状态：本文件的用例各自读写主题，全部串行执行。
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 每个用例从默认浅色预设开始；无论测试怎么结束（含 panic），Drop 都恢复默认，绝不把主题漏给下一个用例。
struct DefaultTheme;
impl DefaultTheme {
    fn new() -> Self {
        theme::set_mode(ThemeMode::Light);
        assert!(theme::set_preset(theme::DEFAULT_PRESET), "默认预设必须存在");
        Self
    }
}
impl Drop for DefaultTheme {
    fn drop(&mut self) {
        theme::set_mode(ThemeMode::Light);
        let _ = theme::set_preset(theme::DEFAULT_PRESET);
    }
}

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
    let dir = std::env::temp_dir().join(format!("orditex-f43statusbar-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 第一章：标题 3 字 + 130 个「雨」= 133 词（与 f25_stats_ui 同一口径）。
fn first_text() -> String {
    format!("# 第一章\n\n{}", "雨".repeat(130))
}

fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    std::fs::write(dir.join("第一章.md"), first_text()).unwrap();
    let project = Project::create(&dir, "P3a").unwrap();
    (dir, project)
}

// ============================================================ harness（与 f25_stats_ui 同构）

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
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

    fn hover(&mut self, p: Pos2) -> FullOutput {
        self.frame(vec![Event::PointerMoved(p)])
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
    h.app.sidebar.mode = Some(SidebarMode::Binder);
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

fn open_doc(h: &mut H, dir: &PathBuf, rel: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    let doc = Document::from_path(abs.clone()).expect("打开文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.idle();
    h.idle();
}

/// 真实工程 + 真文档 + 注入日期 + 设定日目标 + 注入今日已写字数（经 StatsStore 的 record_for_test，增量口径）。
fn stage(w: f32, lang: Lang, goal: u32, today: u32, tag: &str) -> (H, PathBuf) {
    let (dir, project) = fixture(tag);
    let mut h = H::with_size(w, WIN_H);
    h.app.stats_override_day(Some(DAY));
    h.app.lang = lang;
    with_project(&mut h, project);
    open_doc(&mut h, &dir, "第一章.md");
    if goal > 0 {
        h.app.stats_rt.store.as_mut().expect("工程里应有 store").set_goals(StatsGoals::new(goal, 0, 0));
        assert!(h.app.stats_flush_now(DAY), "目标应落盘成功");
    }
    if today > 0 {
        let base = count_words(&first_text());
        assert_eq!(base, 133);
        assert_eq!(h.app.stats_record_for_test(DAY, base + today), today as i64, "今日增量应正好是注入值");
    }
    h.idle();
    h.idle();
    (h, dir)
}

fn doc_bytes(h: &H) -> Vec<u8> {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec()
}

// ============================================================ 画出来的东西

fn approx(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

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

/// 一帧里所有画出来的文字（按绘制顺序：底栏左/右/统计 → tooltip → 浮层…）。
#[derive(Clone, Debug)]
struct TextDraw {
    text: String,
    pos: Pos2,
    size: Vec2,
    color: Color32,
}

fn text_draws(out: &FullOutput) -> Vec<TextDraw> {
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk_text(&cs.shape, &mut |t| {
            acc.push(TextDraw {
                text: t.galley.text().to_string(),
                pos: t.pos,
                size: t.galley.size(),
                color: t.fallback_color,
            });
        });
    }
    acc
}

fn painted_text(out: &FullOutput) -> String {
    let mut buf = String::new();
    for t in text_draws(out) {
        buf.push_str(&t.text);
        buf.push('\n');
    }
    buf
}

fn find_text(out: &FullOutput, s: &str) -> Option<TextDraw> {
    text_draws(out).into_iter().find(|t| t.text == s)
}

/// 只取底栏这一行里的文字（整帧还有侧栏/工具栏/正文，会干扰「界面语言」「基础信息」的判断）。
fn statusbar_text(out: &FullOutput, hits: &StatusHits) -> String {
    let bar = hits.bar;
    let mut buf = String::new();
    for t in text_draws(out) {
        if t.pos.y >= bar.top() - 1.0 && t.pos.y < bar.bottom() {
            buf.push_str(&t.text);
            buf.push('\n');
        }
    }
    buf
}

/// 中文底栏的左右基础信息仍在（P3a 不改它们的文案/位置）：左串 + 档位/编码/行尾/缩放。
fn assert_zh_base(sb: &str) {
    assert!(sb.contains("Markdown"), "左串格式名丢了：\n{sb}");
    assert!(sb.contains("字符") && sb.contains("133 字"), "左串字数/字符数丢了：\n{sb}");
    assert!(sb.contains("1:1"), "左串光标行列丢了：\n{sb}");
    assert!(sb.contains("UTF-8") && sb.contains("LF") && sb.contains("100%"), "右串编码/行尾/缩放丢了：\n{sb}");
    assert!(sb.contains("仅当前行") || sb.contains("全显示"), "右串渲染档位丢了：\n{sb}");
}

/// 英文底栏的左右基础信息仍在。
fn assert_en_base(sb: &str) {
    assert!(sb.contains("Markdown") && sb.contains("words") && sb.contains("chars"), "英文左串丢了：\n{sb}");
    assert!(sb.contains("UTF-8") && sb.contains("LF") && sb.contains("100%"), "英文右串丢了：\n{sb}");
    assert!(!sb.contains("今日") && !sb.contains("写作"), "英文底栏不该夹中文统计：\n{sb}");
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

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

/// 宽窗「整组居中」的共用硬断言：返回 (读数文字矩形, 热区, 墨条底槽, 填充块?)。
fn assert_full_group_centered(h: &H, out: &FullOutput, seg: &str) -> (Rect, Rect, Rect, Option<Rect>) {
    let hits: StatusHits = h.app.status_hits.clone();
    let r = hits.stats.unwrap_or_else(|| panic!("应有统计读数文字矩形：{hits:?}"));
    let zone = hits.stats_zone.expect("统计整组应有可点热区");
    let track = hits.stats_bar.expect("整组模式应有墨条底槽");
    let fill = hits.stats_fill;
    assert_eq!(hits.get("stats"), Some(zone), "按名字取热区 stats 应指向整组热区");
    assert_eq!(hits.get("stats_text"), None, "不暴露未定义的名字");

    // ① 热区（左右对称内边距）中心 == 状态栏水平中心
    assert!(
        approx(zone.center().x, hits.bar.center().x, 0.01),
        "统计热区中心应在底栏正中：zone={zone:?} bar={:?}",
        hits.bar
    );
    // ② 可见组（读数文字左缘 … 墨条底槽右缘）的几何中心 == 状态栏水平中心
    let group_center = (r.left() + track.right()) * 0.5;
    assert!(
        approx(group_center, hits.bar.center().x, 0.01),
        "文字+墨条整组中心应居中：group_center={group_center} bar_center={} r={r:?} track={track:?}",
        hits.bar.center().x
    );
    // ③ 墨条相对文字：紧跟在读数右边 STATS_BAR_GAP，56 × 3.5pt，垂直轴与底栏中心对齐
    assert!(approx(track.left() - r.right(), statusbar::STATS_BAR_GAP, 0.01), "墨条应在文字右侧 {}pt：r={r:?} track={track:?}", statusbar::STATS_BAR_GAP);
    assert!(approx(track.width(), statusbar::STATS_BAR_W, 0.01), "墨条宽应为 {}：{track:?}", statusbar::STATS_BAR_W);
    assert!(approx(track.height(), statusbar::STATS_BAR_H, 0.01), "墨条高应为 {}：{track:?}", statusbar::STATS_BAR_H);
    assert!(approx(track.center().y, hits.bar.center().y, 0.01), "墨条垂直居中于底栏：{track:?} vs {:?}", hits.bar);
    assert!(approx(r.center().y, hits.bar.center().y, 0.01), "读数文字垂直居中：{r:?} vs {:?}", hits.bar);
    // ④ 热区把文字 + 墨条都包住，左右各多 STATS_PAD_X（对称 → 热区中心 == 组中心）
    assert!(approx(r.left() - zone.left(), statusbar::STATS_PAD_X, 0.01), "读数左侧内边距应 {}：r={r:?} zone={zone:?}", statusbar::STATS_PAD_X);
    assert!(approx(zone.right() - track.right(), statusbar::STATS_PAD_X, 0.01), "墨条右侧内边距应 {}：track={track:?} zone={zone:?}", statusbar::STATS_PAD_X);
    assert!(approx(zone.width(), (track.right() - r.left()) + 2.0 * statusbar::STATS_PAD_X, 0.01), "热区宽=组宽+两侧内边距：zone={zone:?}");
    // ⑤ 不压左右两串、也不压脏点
    assert!(zone.left() >= hits.left_text.right() + statusbar::STATS_CLEAR - 0.01, "热区压到左串：zone={zone:?} left={:?}", hits.left_text);
    assert!(zone.right() <= hits.right_text.left() - statusbar::STATS_CLEAR + 0.01, "热区压到右串：zone={zone:?} right={:?}", hits.right_text);
    if let Some(dot) = hits.dirty {
        assert!(!dot.expand(2.0).intersects(zone), "脏点悬停块与统计热区相交：{dot:?} vs {zone:?}");
        assert!(dot.left() >= hits.left_text.right() + 2.0, "脏点应锚在左串之后：{dot:?} vs {:?}", hits.left_text);
    }

    // ⑥ 文字真的画在 r 里：内容、左缘、宽度、静止色 ink_dim
    let td = find_text(out, seg).unwrap_or_else(|| panic!("这一帧应画出统计读数「{seg}」：\n{}", painted_text(out)));
    assert!(approx(td.pos.x, r.left(), 0.05), "读数应从 r.left 起画：td={td:?} r={r:?}");
    assert!(approx(td.size.x, r.width(), 0.05), "读数 galley 宽应等于 r 宽：td={td:?} r={r:?}");
    assert_eq!(td.color, theme::ink_dim(), "统计读数静止色沿用 F-25 的 ink_dim");
    assert!(hits.hover.is_none(), "未悬停不应有 hover 态");
    // ⑦ 墨条配色：底槽 surface_2、填充 accent（只给进度的一点朱）
    assert!(has_filled(out, track, theme::surface_2()), "墨条底槽应是 theme::surface_2()");
    if let Some(f) = fill {
        assert!(has_filled(out, f, theme::accent()), "墨条填充应是 theme::accent()");
        assert!(approx(f.left(), track.left(), 0.01) && approx(f.height(), track.height(), 0.01), "填充从底槽左缘起、同高：fill={f:?} track={track:?}");
        assert!(f.right() <= track.right() + 0.01 && f.width() >= track.height() - 0.01, "填充夹在底槽内且至少一个圆角宽：fill={f:?}");
    }
    (r, zone, track, fill)
}

// ============================================================ 1. 纯几何：降级阶梯

#[test]
fn layout_ladder_is_full_center_then_drop_bar_then_band_shift_then_omit() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (cx, cy) = (500.0f32, 400.0f32);
    let pad = statusbar::STATS_PAD_X;
    let gap = statusbar::STATS_BAR_GAP;
    let bar_w = statusbar::STATS_BAR_W;

    // ① 整组（文字+间距+墨条+两侧内边距）居中放得下 → 带墨条、中心 == 底栏中心
    let (zone, with_bar) = statusbar::layout_stats(cx, cy, 300.0, 700.0, 100.0, true).expect("整组应放得下");
    assert!(with_bar, "有目标且整组居中放得下 → 应画墨条");
    assert!(approx(zone.center().x, cx, 0.001), "整组热区中心应==底栏中心：{zone:?}");
    assert!(approx(zone.center().y, cy, 0.001));
    assert!(approx(zone.height(), statusbar::STATS_HOT_H, 0.001));
    assert!(approx(zone.width(), 100.0 + gap + bar_w + 2.0 * pad, 0.001), "热区宽=文字+间距+墨条+两侧内边距：{zone:?}");
    assert!(zone.left() >= 300.0 && zone.right() <= 700.0);

    // ② 没设日目标 → 纯文字，仍居中（无墨条、热区只包文字）
    let (zone, with_bar) = statusbar::layout_stats(cx, cy, 300.0, 700.0, 58.0, false).expect("无目标文字应居中");
    assert!(!with_bar, "没目标不画墨条");
    assert!(approx(zone.center().x, cx, 0.001));
    assert!(approx(zone.width(), 58.0 + 2.0 * pad, 0.001));

    // ③ 整组居中差一点放不下 → 第一次降级：先舍墨条、文字仍居中（即使整组挪一挪其实塞得进空带，也不挪）
    let (zone, with_bar) = statusbar::layout_stats(cx, cy, 300.0, 585.0, 100.0, true).expect("只留文字应放得下");
    assert!(!with_bar, "整组居中放不下 → 先舍墨条只留文字");
    assert!(approx(zone.center().x, cx, 0.001), "舍条后文字仍应居中：{zone:?}");
    assert!(approx(zone.width(), 100.0 + 2.0 * pad, 0.001));
    assert!(zone.left() >= 300.0 && zone.right() <= 585.0);

    // ④ 文字在正中心也放不下（左侧被挤）→ 第二次降级：只留文字，在左右障碍间的空带里对称让位
    let (zone, with_bar) = statusbar::layout_stats(cx, cy, 450.0, 580.0, 100.0, true).expect("空带里应还放得下文字");
    assert!(!with_bar, "让位档也不画墨条");
    assert!(approx(zone.center().x, 515.0, 0.001), "应在 [450,580] 空带正中（中心 515，向右让 15）：{zone:?}");
    assert!(zone.center().x > cx + 14.0, "确实离开了正中心：{zone:?}");
    assert!(zone.left() >= 450.0 && zone.right() <= 580.0, "让位不越界：{zone:?}");
    assert!(approx(zone.left() - 450.0, 580.0 - zone.right(), 0.001), "让位后在空带内左右净距相等：{zone:?}");
    assert!(approx(zone.width(), 100.0 + 2.0 * pad, 0.001), "让位仍只留文字");

    // ⑤ 边界：文字热区正好贴住两侧允许边沿（含等号）仍可用，且居中
    let (zone, with_bar) = statusbar::layout_stats(cx, cy, 442.0, 558.0, 100.0, true).expect("正好贴边应可用");
    assert!(!with_bar);
    assert!(approx(zone.center().x, cx, 0.001));
    assert!(approx(zone.left(), 442.0, 0.001) && approx(zone.right(), 558.0, 0.001));

    // ⑥ 空带连一段文字热区都塞不下 → 整段省略（None：不画、不注册、不留空热区）
    assert!(statusbar::layout_stats(cx, cy, 450.0, 560.0, 100.0, true).is_none(), "空带只有 110pt，放不下 116pt 的文字热区 → 省略");
    // ⑦ 数字更长 → 文字更宽 → 更早省略
    assert!(statusbar::layout_stats(cx, cy, 421.0, 580.0, 300.0, true).is_none(), "长数字读数 300pt 宽，空带 159pt 放不下 → 省略");
}

// ============================================================ 2. 宽窗：整组正中 + 墨条相对位置

#[test]
fn wide_window_stats_group_is_centered_with_ink_bar_and_accent_fill_proportional() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (mut h, dir) = stage(1280.0, Lang::Zh, 1000, 300, "wide");
    let out = h.idle();
    let hits = h.app.status_hits.clone();
    assert!(hits.bar.width() > 1000.0, "1280 窗宽（含默认展开的左侧栏）底栏仍应是宽窗：{:?}", hits.bar);
    assert!(approx(hits.bar.center().y, WIN_H - theme::STATUS_H * 0.5, 0.5), "底栏贴着窗口底部：{:?}", hits.bar);
    let (r, zone, track, fill) = assert_full_group_centered(&h, &out, "今日 300 / 1000 字");
    let fill = fill.expect("今日 300 > 0 应有填充");
    // 整组视觉中心 ≈ 状态栏水平中心（实测误差 0.0px；这里给 0.01px 容差只因浮点舍入）
    assert!(approx(zone.center().x, hits.bar.center().x, 0.01));
    assert!(approx((r.left() + track.right()) * 0.5, hits.bar.center().x, 0.01));
    // 读数确实落在底栏中线右侧（不是旧实现那样贴在左串之后）：距左串远大于距右串
    assert!(r.left() - hits.left_text.right() > 150.0, "统计不应再贴左：r={r:?} left={:?}", hits.left_text);
    // 墨条比例 = 今日/目标（300/1000=30% → 16.8pt），从底槽左缘起
    let ratio = fill.width() / track.width();
    assert!(approx(ratio, 0.30, 0.005), "填充比例应约 300/1000=30%：{ratio} fill={fill:?} track={track:?}");
    assert!(approx(fill.width(), 16.8, 0.1), "56×30%=16.8pt：{fill:?}");
    // 无 ✓（未达目标）
    let txt = painted_text(&out);
    assert!(txt.contains("今日 300 / 1000 字"));
    assert!(!txt.contains('✓'), "未达目标不应出现 ✓：{txt}");
    // 其它状态项仍在原位（左-词/字符/Markdown，右-档位/编码/行尾/缩放）
    for id in ["mode", "enc", "eol", "zoom"] {
        assert!(hits.get(id).is_some(), "{id} 热区不应消失");
    }
    assert_zh_base(&statusbar_text(&out, &hits));
    // 静止时热区没有底色（没有隐藏的常驻高亮）
    assert!(!has_filled(&out, zone, kit::tint(theme::sidebar(), kit::State::Hover)));
    assert!(!has_filled(&out, zone, theme::accent_wash()));
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. 英文 / 长数字 / 非工程对照

#[test]
fn english_interface_and_long_numbers_center_as_one_group() {
    let _g = lock();
    let _theme = DefaultTheme::new();

    // ---- 英文 + 目标：Today N / M words + 墨条整组居中（英文比中文长，仍应完整居中） ----
    {
        let (mut h, dir) = stage(1280.0, Lang::En, 1000, 300, "en-wide");
        let out = h.idle();
        let (r, zone, track, fill) = assert_full_group_centered(&h, &out, "Today 300 / 1000 words");
        assert!(approx((r.left() + track.right()) * 0.5, h.app.status_hits.bar.center().x, 0.01));
        let fill = fill.expect("英文界面 300 字也应有填充");
        assert!(approx(fill.width() / track.width(), 0.30, 0.005));
        let txt = painted_text(&out);
        assert!(!txt.contains("今日") && !txt.contains("写作统计") && !txt.contains("字"), "英文界面底栏统计不应夹中文：{txt}");
        assert!(zone.width() > 200.0, "英文整组（含条）应比中文宽：{zone:?}");
        assert!(!has_filled(&out, zone, theme::accent_wash()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 长数字（七位 / 八位）：中文读数变宽，仍整组居中、不压左右、比例正确 ----
    {
        let (mut h, dir) = stage(1280.0, Lang::Zh, 12_345_678, 1_234_567, "long");
        let out = h.idle();
        let seg = "今日 1234567 / 12345678 字";
        let (r, zone, track, fill) = assert_full_group_centered(&h, &out, seg);
        assert!(r.width() > 150.0, "长数字读数应明显变宽（实测约 162pt）：{r:?}");
        assert!(zone.width() > 230.0, "长数字整组热区（实测约 244pt）：{zone:?}");
        let fill = fill.expect("长数字今日 >0 应有填充");
        let want = 1_234_567.0 / 12_345_678.0;
        assert!(approx(fill.width() / track.width(), want, 0.003), "填充比例=今日/目标≈{want}：{fill:?} {track:?}");
        assert!(fill.width() > statusbar::STATS_BAR_H, "长数字比例 > 圆角下限，不再是最小值：{fill:?}");
        assert!(!painted_text(&out).contains('✓'), "1,234,567 < 12,345,678 未达成，不应 ✓");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 非工程：同一份文档、同一窗宽，统计完全不出现；其余状态项位置逐像素不变 ----
    {
        let (mut proj, dir) = stage(1280.0, Lang::Zh, 1000, 300, "cmp-project");
        let p = proj.app.status_hits.clone();
        let out_p = proj.idle();
        assert!(p.stats.is_some());

        let mut bare = H::with_size(1280.0, WIN_H);
        open_doc(&mut bare, &dir, "第一章.md");
        let out_b = bare.idle();
        let b = bare.app.status_hits.clone();
        assert!(b.stats.is_none() && b.stats_zone.is_none() && b.stats_bar.is_none() && b.stats_fill.is_none(), "非工程不显示统计：{b:?}");
        let txt = painted_text(&out_b);
        assert!(!txt.contains("今日") && !txt.contains("写作统计"), "非工程状态栏不该出现统计文案：{txt}");
        assert!(b.left_text == p.left_text && b.right_text == p.right_text, "非工程左右两串文字矩形应与工程完全一致：{:?}/{:?} vs {:?}/{:?}", b.left_text, b.right_text, p.left_text, p.right_text);
        for id in ["mode", "enc", "eol", "zoom"] {
            assert_eq!(b.get(id), p.get(id), "非工程 {id} 热区应与工程原位一致");
        }
        // 非工程脏点也仍绘制在左串后原位（与工程同一锚点）
        bare.app.doc_mut().dirty = true;
        let _ = bare.idle();
        let bd = bare.app.status_hits.clone();
        assert!(bd.dirty.is_some(), "非工程脏点照旧显示");
        assert!(bd.dirty.unwrap().left() >= bd.left_text.right() + 2.0 && bd.dirty.unwrap().right() <= bd.right_text.left() - 2.0);
        let _ = painted_text(&out_p);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ============================================================ 4. 今日状态全表：中英 × 0 字 / 无目标 / 有目标 / 超额

#[test]
fn today_readout_states_are_complete_bilingual_without_accent_abuse() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    // (lang, goal, today, 期望读数文字, 有无墨条, 有无填充, 是否达成 ✓)
    let cases: &[(Lang, u32, u32, &str, bool, bool, bool)] = &[
        (Lang::Zh, 100, 0, "今日 0 / 100 字", true, false, false),
        (Lang::Zh, 100, 120, "今日 120 / 100 字 ✓", true, true, true),
        (Lang::Zh, 0, 0, "今日 0 字", false, false, false),
        (Lang::Zh, 0, 30, "今日 30 字", false, false, false),
        (Lang::En, 100, 0, "Today 0 / 100 words", true, false, false),
        (Lang::En, 100, 120, "Today 120 / 100 words ✓", true, true, true),
        (Lang::En, 0, 0, "Today 0 words", false, false, false),
        (Lang::En, 0, 30, "Today 30 words", false, false, false),
    ];
    for &(lang, goal, today, seg, want_bar, want_fill, met) in cases {
        let (mut h, dir) = stage(1280.0, lang, goal, today, "states");
        let out = h.idle();
        let txt = painted_text(&out);
        assert!(txt.contains(seg), "{lang:?} goal={goal} today={today}：底栏应显示「{seg}」：\n{txt}");
        assert_eq!(txt.contains('✓'), met, "{lang:?} goal={goal} today={today}：✓ 只在达成时出现：\n{txt}");
        let hits = h.app.status_hits.clone();
        assert!(hits.stats.is_some() && hits.stats_zone.is_some(), "{lang:?}/{goal}/{today}：应有可点统计区");
        assert_eq!(hits.stats_bar.is_some(), want_bar, "{lang:?} goal={goal}：墨条只在设了日目标时画");
        assert_eq!(hits.stats_fill.is_some(), want_fill, "{lang:?} goal={goal} today={today}：0 字不画填充；超额有填充");
        if want_bar {
            let (_r, zone, track, fill) = assert_full_group_centered(&h, &out, seg);
            assert!(!has_filled(&out, zone, theme::accent_wash()), "静止不应有 accent_wash：{seg}");
            if want_fill {
                let f = fill.expect("应有填充");
                if today >= goal {
                    assert!(approx(f.width(), track.width(), 0.01), "超额时填充应饱和到整条：{f:?} {track:?}");
                }
            } else {
                assert!(fill.is_none(), "0 字只有底槽，没有填充块");
            }
        } else {
            // 无目标：只有读数文字，热区仍居中、只包文字
            let r = hits.stats.unwrap();
            let zone = hits.stats_zone.unwrap();
            assert!(hits.stats_fill.is_none());
            assert!(approx(zone.center().x, hits.bar.center().x, 0.01), "无目标读数仍应居中：{zone:?} vs {:?}", hits.bar);
            assert!(approx(zone.width(), r.width() + 2.0 * statusbar::STATS_PAD_X, 0.01), "无目标热区=文字宽+两侧内边距：{zone:?} {r:?}");
            assert!(approx((r.left() + r.right()) * 0.5, hits.bar.center().x, 0.01), "无目标文字视觉中心应居中：{r:?}");
            let td = find_text(&out, seg).expect("无目标读数应画出");
            assert!(approx(td.pos.x, r.left(), 0.05) && approx(td.size.x, r.width(), 0.05));
            assert_eq!(td.color, theme::ink_dim());
            assert!(zone.left() >= hits.left_text.right() && zone.right() <= hits.right_text.left(), "无目标热区不压左右");
            assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ============================================================ 5. hover / tooltip / 真实点击开现有弹窗

#[test]
fn hover_tooltip_and_real_clicks_open_stats_panel_without_touching_document_or_leaking_keys() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (mut h, dir) = stage(1280.0, Lang::Zh, 100, 30, "hover-click");
    let out0 = h.idle();
    let hits = h.app.status_hits.clone();
    let r = hits.stats.expect("统计读数矩形");
    let zone = hits.stats_zone.expect("统计整组热区");
    let track = hits.stats_bar.expect("墨条底槽");
    let seg = "今日 30 / 100 字";

    // ---- 记录点击前的正文与周边状态 ----
    let before_bytes = doc_bytes(&h);
    let before_dirty = h.app.doc().dirty;
    assert!(!before_dirty);
    let before_cursor = h.app.doc().cursor;
    let before_anchor = h.app.doc().anchor;
    let before_bom = h.app.doc().io.had_bom;
    let before_eol = h.app.doc().eol_crlf;
    let before_zoom = h.app.zoom;
    let before_mode = h.app.render_mode;
    assert_eq!(find_text(&out0, seg).expect("静止读数").color, theme::ink_dim());

    // ---- hover：整组热区铺 kit 中性墨 7%（不是 accent、不是旧 role hover），字加深到 ink，手型 ----
    let _ = h.hover(zone.center());
    let out = h.idle();
    let hh = h.app.status_hits.clone();
    let on = theme::sidebar();
    let want_hover = kit::tint(on, kit::State::Hover);
    assert_eq!(want_hover, theme::mix(on, theme::ink(), kit::HOVER_T), "kit Hover = mix(所在底, ink, 7%)");
    assert_eq!(hh.hover, Some("stats"), "悬停整段统计（含墨条/间隙）应被认作 stats：{:?}", hh.hover);
    assert_eq!(hh.hover_hint, Some(statusbar::stats_hint(true)));
    assert_eq!(statusbar::stats_hint(true), "写作统计");
    assert_eq!(hh.hover_fill, Some(want_hover), "hover_fill 应报告实际铺的 kit 中性墨底");
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand, "悬停统计应换手型");
    assert!(has_filled(&out, zone, want_hover), "整组热区（文字+墨条+内边距）应铺 hover 托底");
    assert!(!has_filled(&out, zone, theme::accent_wash()), "hover 不是焦点，不应铺 accent_wash");
    assert!(!has_filled(&out, zone, theme::accent()), "hover 不应新增 accent 面积（accent 只画在墨条填充里）");
    let td = find_text(&out, seg).expect("悬停时读数仍在");
    assert_eq!(td.color, theme::ink(), "悬停时读数向 ink 加深一档（A6）");
    // 托底只覆盖统计组，不越界到左右串
    assert!(!zone.intersects(hh.left_text) && !zone.intersects(hh.right_text));
    // 悬停墨条/文字交界附近也仍属整组：取靠近墨条的位置再确认一次
    let _ = h.hover(track.center());
    let out = h.idle();
    assert_eq!(h.app.status_hits.hover, Some("stats"), "悬停墨条本体也应命中整组热区");
    assert!(has_filled(&out, zone, want_hover), "悬停墨条时托底仍覆盖整组");
    let away = Pos2::new(4.0, 4.0);
    let _ = h.hover(away);
    let out = h.idle();
    assert_ne!(h.app.status_hits.hover, Some("stats"), "指针离开热区后不应还报 stats：zone={zone:?} away={away:?} bar={:?} cursor={:?}", hits.bar, out.platform_output.cursor_icon);
    assert!(!has_filled(&out, zone, want_hover), "指针离开后统计托底应消失");

    // ---- tooltip：悬停停留一会儿，提示文字真的画出来 ----
    let _ = h.hover(r.center());
    let _ = h.idle();
    let out = h.settle(70);
    let tip = painted_text(&out);
    assert!(tip.contains(statusbar::stats_hint(true)), "悬停应弹出 tooltip「写作统计」：\n{tip}");
    assert_eq!(h.app.status_hits.hover, Some("stats"), "停留期间仍是 hover");

    // ---- 真实点击文字区：打开现有写作统计详情弹窗 ----
    let _ = h.click_at(r.center());
    assert!(h.app.stats_open, "点击统计读数文字应打开 stats 面板");
    let out = h.settle(2);
    let after_click = painted_text(&out);
    assert!(after_click.contains("写作统计"), "弹出的应是现有写作统计详情弹窗：\n{after_click}");
    assert_eq!(doc_bytes(&h), before_bytes, "点击统计后正文必须逐字节不变");
    {
        let d = h.app.doc();
        assert_eq!(d.dirty, before_dirty, "点统计不应把正文弄脏");
        assert_eq!(d.cursor, before_cursor, "点统计不应移动光标");
        assert_eq!(d.anchor, before_anchor, "点统计不应改选区");
        assert_eq!(d.io.had_bom, before_bom);
        assert_eq!(d.eol_crlf, before_eol);
    }
    assert_eq!(h.app.zoom, before_zoom, "点统计不应改缩放");
    assert_eq!(h.app.render_mode, before_mode, "点统计不应改渲染档位");

    // ---- 弹窗开着时敲键盘/打字：复用 I1 的键盘主人机制，一个字节都不能漏进正文 ----
    let daily_before = h.app.stats_ui.daily.clone();
    h.type_text("泄漏abc");
    h.tap(Key::Enter);
    h.tap(Key::Space);
    h.tap(Key::Backspace);
    let _ = h.settle(2);
    assert!(h.app.stats_open, "打开后仍应是统计弹窗");
    assert_eq!(doc_bytes(&h), before_bytes, "弹窗开着时键入绝不能漏进正文");
    {
        let d = h.app.doc();
        assert!(!d.dirty, "没有漏字 → 正文仍不该变脏");
        assert_eq!(d.cursor, before_cursor, "光标不应被泄漏的键挪动");
        assert_eq!(d.anchor, before_anchor);
    }
    assert_eq!(h.app.stats_ui.daily, daily_before, "没聚焦任何输入框，键入不应改目标表单");
    assert_eq!(h.app.stats_rt.store.as_ref().unwrap().goals(), StatsGoals::new(100, 0, 0));

    // ---- 用现有方法关掉面板，再点整组的另一头：墨条本体同样可点 ----
    h.app.stats_close_panel();
    let _ = h.settle(3);
    assert!(!h.app.stats_open);
    let _ = h.hover(track.center());
    let _ = h.idle();
    m_hover_is_stats(&h);
    let _ = h.click_at(track.center());
    assert!(h.app.stats_open, "点击墨条本体也应打开同一详情弹窗（整组一个热区）");
    assert_eq!(doc_bytes(&h), before_bytes, "点墨条后正文仍逐字节不变");
    assert!(!h.app.doc().dirty);
    assert_eq!(h.app.doc().cursor, before_cursor);
    let _ = std::fs::remove_dir_all(&dir);
}

fn m_hover_is_stats(h: &H) {
    assert_eq!(h.app.status_hits.hover, Some("stats"), "悬停墨条时应命中 stats 整组热区");
}

// ============================================================ 5b. 键盘边界：热区不占焦点、键盘不能误激活（更不会顺手改正文）

#[test]
fn stats_hotzone_is_pointer_and_assistive_only_and_never_takes_keyboard_focus() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (mut h, dir) = stage(1280.0, Lang::Zh, 100, 30, "kbd");
    let stats_id = egui::Id::new(statusbar::STATS_ID);
    let r = h.app.status_hits.stats.expect("读数");
    let zone = h.app.status_hits.stats_zone.expect("热区");
    assert_ne!(h.ctx.memory(|m| m.focused()), Some(stats_id), "静止时焦点不在统计上");

    // 指针点击：打开详情；且不把键盘焦点留在底栏控件上（不会让下一次 Enter/Space 被它当成 fake click）
    let _ = h.click_at(r.center());
    assert!(h.app.stats_open, "指针点击照常打开详情");
    assert_ne!(h.ctx.memory(|m| m.focused()), Some(stats_id), "点统计不应把键盘焦点留在统计上");
    h.app.stats_close_panel();
    let _ = h.settle(3);
    assert_ne!(h.ctx.memory(|m| m.focused()), Some(stats_id), "关掉面板后焦点也不在统计上");
    let _ = h.hover(Pos2::new(4.0, 4.0));
    let _ = h.idle();

    // 即使外部硬把 egui 焦点请求到热区 Id：focusable:false 的控件不会被 egui 接受为键盘焦点，
    // 不画 accent_wash，也不会因 Enter/Space 收到 egui 的 fake primary click。
    h.ctx.memory_mut(|m| m.request_focus(stats_id));
    let out = h.idle();
    assert_ne!(h.ctx.memory(|m| m.focused()), Some(stats_id), "focusable:false：热区不占键盘焦点");
    assert_eq!(h.app.status_hits.hover, None);
    assert!(!has_filled(&out, zone, theme::accent_wash()), "不进键盘焦点绘态（无 accent_wash 托底）");
    assert_eq!(find_text(&out, "今日 30 / 100 字").expect("静止读数").color, theme::ink_dim());
    // 这时按 Enter/Space 是普通正文编辑：键盘主人仍是编辑器；统计不会把它们当成激活（不会"多开一个弹窗"）
    h.tap(Key::Enter);
    h.tap(Key::Space);
    assert!(!h.app.stats_open, "键盘事件不得通过 fake click 误激活统计热区");
    // 指针点击才是（除读屏器 Default 动作外的）激活路径——重新验证一次仍有效
    let r2 = h.app.status_hits.stats.expect("仍有读数");
    let _ = h.click_at(r2.center());
    assert!(h.app.stats_open, "键盘路径被隔离后，指针点击仍能打开详情");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 6. 窄窗（中文）：820 舍条居中 / 720 让位 / 620 省略

#[test]
fn narrow_chinese_windows_follow_the_degrade_ladder_and_never_overlap() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let seg = "今日 30 / 1000 字";

    // ---- 820：整组居中差一点点 → 先舍墨条，只留文字且仍居中（实测全组需 181pt 热区，左沿差 1.5px） ----
    {
        let (mut h, dir) = stage(820.0, Lang::Zh, 1000, 30, "n820");
        let out = h.idle();
        let hits = h.app.status_hits.clone();
        let r = hits.stats.expect("820：应保留读数文字");
        let zone = hits.stats_zone.expect("820：文字仍可点");
        assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none(), "820：整组放不下时先舍墨条（底槽/填充都不画）：{hits:?}");
        assert_eq!(hits.get("stats"), Some(zone));
        assert!(approx(zone.center().x, hits.bar.center().x, 0.01), "820：舍条后文字热区仍以底栏中心居中：zone={zone:?} bar={:?}", hits.bar);
        assert!(approx((r.left() + r.right()) * 0.5, hits.bar.center().x, 0.01), "820：可见文字视觉中心==底栏中心：{r:?}");
        assert!(approx(zone.width(), r.width() + 2.0 * statusbar::STATS_PAD_X, 0.01));
        let txt = painted_text(&out);
        assert!(txt.contains(seg), "820：降级档仍应显示「{seg}」：\n{txt}");
        assert_eq!(find_text(&out, seg).expect("820 读数").color, theme::ink_dim());
        // 不重叠：热区与左右串至少 STATS_CLEAR 净距
        assert!(zone.left() - hits.left_text.right() >= statusbar::STATS_CLEAR - 0.01, "820：压左串 {zone:?} {:?}", hits.left_text);
        assert!(hits.right_text.left() - zone.right() >= statusbar::STATS_CLEAR - 0.01, "820：压右串 {zone:?} {:?}", hits.right_text);
        assert!(!has_filled(&out, zone, kit::tint(theme::sidebar(), kit::State::Hover)), "820：静止无 hover 底");
        // 左右关键信息仍在
        assert_zh_base(&statusbar_text(&out, &hits));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 720：正中心连文字也放不下（左侧被挤）→ 只留文字，在左右障碍之间的空带里对称让位 ----
    {
        let (mut h, dir) = stage(720.0, Lang::Zh, 1000, 30, "n720");
        let out = h.idle();
        let hits = h.app.status_hits.clone();
        let r = hits.stats.expect("720：空带里还放得下文字，应显示（不省略）");
        let zone = hits.stats_zone.expect("720：让位后的文字仍可点");
        assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none(), "720：让位档只留文字，不带墨条");
        let c = hits.bar.center().x;
        let left_limit = hits.left_text.right() + statusbar::STATS_CLEAR;
        let right_limit = hits.right_text.left() - statusbar::STATS_CLEAR;
        assert!(zone.center().x > c + 1.0, "720：正中心放不下，应向右让位：zone={zone:?} c={c}");
        assert!(approx(zone.center().x, c + 20.5, 0.05), "720：让位量约 20.5pt（实测）：zone={zone:?} c={c}");
        assert!(c - zone.width() * 0.5 < left_limit, "720：正中心左沿确实越界（{c} - {} < {left_limit}）", zone.width() * 0.5);
        assert!(zone.left() >= left_limit - 0.01 && zone.right() <= right_limit + 0.01, "720：让位不得越界：zone={zone:?} limits=({left_limit},{right_limit})");
        assert!(approx(zone.left() - left_limit, right_limit - zone.right(), 0.01), "720：让位后在空带内左右对称：zone={zone:?} limits=({left_limit},{right_limit})");
        assert!(approx((r.left() + r.right()) * 0.5, zone.center().x, 0.01), "720：文字随热区一起居中于空带");
        assert!(approx(zone.left() - hits.left_text.right(), 8.0, 0.01), "720：与左串净距 8pt（实测）");
        assert!(approx(hits.right_text.left() - zone.right(), 8.0, 0.01), "720：与右串净距 8pt（实测）");
        let txt = painted_text(&out);
        assert!(txt.contains(seg), "720：让位后读数仍可见：\n{txt}");
        assert_zh_base(&statusbar_text(&out, &hits));
        assert!(!zone.intersects(hits.left_text) && !zone.intersects(hits.right_text));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 620：左右串之间只剩 31pt，空带连文字热区（115pt）都放不下 → 整段省略；左右基础信息照旧 ----
    {
        let (mut h, dir) = stage(620.0, Lang::Zh, 1000, 30, "n620");
        let out = h.idle();
        let hits = h.app.status_hits.clone();
        assert!(hits.stats.is_none() && hits.stats_zone.is_none(), "620：放不下应整段省略（不画半截、不留空热区）：{hits:?}");
        assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none());
        assert_eq!(hits.get("stats"), None);
        let txt = painted_text(&out);
        assert!(!txt.contains("今日") && !txt.contains(seg) && !txt.contains("500 字"), "620：省略就不该画出任何统计文字：\n{txt}");
        assert!(hits.left_text.right() <= hits.right_text.left(), "620：左右两串本身不重叠（实测净距 31pt）");
        assert_zh_base(&statusbar_text(&out, &hits));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ============================================================ 7. 英文更长：自然更早降级 / 省略

#[test]
fn english_labels_are_wider_so_they_degrade_and_omit_earlier_without_overlap() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let seg = "Today 30 / 1000 words";

    // 1280：整组居中（英文读数 134pt 比中文 99pt 宽）
    {
        let (mut h, dir) = stage(1280.0, Lang::En, 1000, 30, "en1280");
        let out = h.idle();
        let (r, zone, _t, _f) = assert_full_group_centered(&h, &out, seg);
        assert!(r.width() > 125.0, "英文读数应明显宽于中文：{r:?}");
        assert!(zone.width() > 210.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
    // 900：整组放不下 → 只留文字仍正中（实测居中误差 0）
    {
        let (mut h, dir) = stage(900.0, Lang::En, 1000, 30, "en900");
        let out = h.idle();
        let hits = h.app.status_hits.clone();
        let r = hits.stats.expect("900 英文：应保留读数文字");
        let zone = hits.stats_zone.expect("热区");
        assert!(hits.stats_bar.is_none() && hits.stats_fill.is_none(), "900 英文：先舍墨条只留文字");
        assert!(approx(zone.center().x, hits.bar.center().x, 0.01), "900 英文：文字仍居中：{zone:?} {:?}", hits.bar);
        assert!(approx((r.left() + r.right()) * 0.5, hits.bar.center().x, 0.01));
        assert!(zone.left() >= hits.left_text.right() + statusbar::STATS_CLEAR - 0.01 && zone.right() <= hits.right_text.left() - statusbar::STATS_CLEAR + 0.01);
        let txt = painted_text(&out);
        assert!(txt.contains(seg), "900 英文：读数仍可见：\n{txt}");
        let sb = statusbar_text(&out, &hits);
        assert_en_base(&sb);
        assert!(sb.contains(seg), "900 英文：读数在底栏里：\n{sb}");
        assert!(!has_cjk(&sb), "英文底栏整行不应夹中文：\n{sb}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    // 820：英文左右串各 235pt，中间只剩 126pt；文字热区 150pt 放不下 → 整段省略（比中文更早）
    {
        let (mut h, dir) = stage(820.0, Lang::En, 1000, 30, "en820");
        let out = h.idle();
        let hits = h.app.status_hits.clone();
        assert!(hits.stats.is_none() && hits.stats_zone.is_none() && hits.stats_bar.is_none() && hits.stats_fill.is_none(), "820 英文：整段省略：{hits:?}");
        assert!(hits.left_text.right() <= hits.right_text.left(), "820 英文：左右串本身不重叠（实测净距 126pt）");
        let txt = painted_text(&out);
        assert!(!txt.contains("Today 30") && !txt.contains("Today "), "820 英文：省略后不应画统计读数：\n{txt}");
        let sb = statusbar_text(&out, &hits);
        assert_en_base(&sb);
        assert!(!sb.contains("Today"), "820 英文：底栏不应再有统计读数：\n{sb}");
        assert!(!has_cjk(&sb), "820 英文：底栏不应夹中文：\n{sb}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ============================================================ 8. 脏点：回左串之后锚定；给统计让位；悬停优先级不串

#[test]
fn dirty_dot_anchors_after_left_text_yields_space_to_stats_and_keeps_its_own_hover() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (mut h, dir) = stage(1280.0, Lang::Zh, 1000, 30, "dirty-wide");
    h.app.doc_mut().dirty = true;
    let out = h.idle();
    let hits = h.app.status_hits.clone();
    let dot = hits.dirty.expect("脏文档应画脏点");
    // 新锚点：左串之后 12pt 处为圆心（旧默认锚点），不再跟着统计读数跑
    assert!(approx(dot.center().x, hits.left_text.right() + 12.0, 0.01), "脏点圆心应在左串之后 12pt：{dot:?} left={:?}", hits.left_text);
    assert!(approx(dot.left(), hits.left_text.right() + 4.0, 0.01));
    assert!(dot.width() == 16.0 && dot.height() == 16.0);
    let r = hits.stats.expect("宽窗脏文档统计仍应完整显示");
    let zone = hits.stats_zone.expect("热区");
    let track = hits.stats_bar.expect("墨条");
    // 仍然整组居中（脏点出现不把统计挤离中心）
    assert!(approx(zone.center().x, hits.bar.center().x, 0.01), "脏点出现后统计仍居中：zone={zone:?} bar={:?}", hits.bar);
    assert!(approx((r.left() + track.right()) * 0.5, hits.bar.center().x, 0.01));
    // 让位净距：热区左沿 >= 脏点悬停外扩块(expand 2) + STATS_CLEAR
    assert!(zone.left() >= dot.right() + 2.0 + statusbar::STATS_CLEAR - 0.01, "统计热区应给脏点悬停块让路：zone={zone:?} dot={dot:?}");
    assert!(!dot.intersects(zone) && !dot.expand(2.0).intersects(zone), "脏点与统计热区不得相交");
    let txt = painted_text(&out);
    assert!(txt.contains("今日 30 / 1000 字") && txt.contains("Markdown"));
    assert!(has_filled(&out, track, theme::surface_2()));

    // 悬停脏点：命中 dirty（旧 theme::hover 底、旧提示），不被更大的 stats 热区抢走
    let _ = h.hover(dot.center());
    let out = h.idle();
    let hd = h.app.status_hits.clone();
    assert_eq!(hd.hover, Some("dirty"), "悬停脏点应命中 dirty 而不是 stats：{:?}", hd.hover);
    assert_eq!(hd.hover_fill, Some(theme::hover()), "脏点沿用旧 theme::hover() 底（ui31/UI-37 约定不变）");
    assert_eq!(hd.hover_hint, Some(statusbar::dirty_hint(true)));
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    assert_eq!(hd.dirty, Some(dot));

    // 悬停统计：命中 stats，托底是 kit 中性墨
    let _ = h.hover(zone.center());
    let out = h.idle();
    assert_eq!(h.app.status_hits.hover, Some("stats"));
    let want = kit::tint(theme::sidebar(), kit::State::Hover);
    assert_eq!(h.app.status_hits.hover_fill, Some(want));
    assert!(has_filled(&out, zone, want));
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);

    // 脏着点统计：开面板、不保存、不改正文、不动 dirty 与光标
    let before = doc_bytes(&h);
    let cursor = h.app.doc().cursor;
    let _ = h.click_at(zone.center());
    assert!(h.app.stats_open, "脏文档点统计也应打开详情");
    assert!(h.app.doc().dirty, "点统计不是保存：正文仍应是未保存状态");
    assert_eq!(doc_bytes(&h), before);
    assert_eq!(h.app.doc().cursor, cursor);
    let _ = std::fs::remove_dir_all(&dir);

    // 更窄的 720：脏点仍贴左串可见，但它占掉悬停宽度后空带只剩 97pt，连文字热区(115pt)都放不下 → 统计整段省略，基础信息照旧
    {
        let (mut h2, dir2) = stage(720.0, Lang::Zh, 1000, 30, "dirty-720");
        h2.app.doc_mut().dirty = true;
        let out = h2.idle();
        let hh = h2.app.status_hits.clone();
        let dot = hh.dirty.expect("720：脏点仍应显示");
        assert!(approx(dot.center().x, hh.left_text.right() + 12.0, 0.01));
        assert!(dot.right() <= hh.right_text.left() - 2.0);
        assert!(hh.stats.is_none() && hh.stats_zone.is_none() && hh.stats_bar.is_none(), "720+脏点：统计应整段省略不硬挤：{hh:?}");
        let txt = painted_text(&out);
        assert!(!txt.contains("今日") , "省略后不画统计：\n{txt}");
        assert_zh_base(&statusbar_text(&out, &hh));
        let _ = std::fs::remove_dir_all(&dir2);
    }
}

// ============================================================ 9. 深色预设 sanity：配色只走 theme/kit 角色

#[test]
fn dark_preset_sanity_neutral_hover_and_bar_tokens_follow_theme() {
    let _g = lock();
    let _theme = DefaultTheme::new();
    let (mut h, dir) = stage(1280.0, Lang::Zh, 100, 30, "dark");
    let seg = "今日 30 / 100 字";
    let _ = h.idle();
    let hits = h.app.status_hits.clone();
    let zone = hits.stats_zone.expect("热区");
    let track = hits.stats_bar.expect("墨条");
    let fill = hits.stats_fill.expect("填充");
    let light_hover = kit::tint(theme::sidebar(), kit::State::Hover);
    let light_bg = theme::sidebar();
    let _ = h.hover(zone.center());
    let out = h.idle();
    assert!(has_filled(&out, zone, light_hover), "浅色默认：hover 底 = kit 中性墨");

    // 切到深色预设「夜读·灯下」
    theme::set_mode(ThemeMode::Dark);
    assert!(theme::set_preset("yedu-dengxia"), "深色预设 yedu-dengxia 应存在");
    assert_eq!(theme::mode(), ThemeMode::Dark);
    let _ = h.hover(zone.center());
    let out = h.idle();
    let hits2 = h.app.status_hits.clone();
    let dark_bg = theme::sidebar();
    let dark_hover = kit::tint(dark_bg, kit::State::Hover);
    assert_ne!(dark_bg, light_bg, "深色预设的底栏底色应与浅色不同");
    assert_ne!(dark_hover, light_hover, "深色下 hover 托底应随角色重算");
    assert!(has_filled(&out, hits2.bar, dark_bg), "底栏整行底色 = 深色 theme::sidebar()");
    assert!(has_filled(&out, zone, dark_hover), "深色下 hover 底 = mix(深色 sidebar, 深色 ink, 7%)");
    assert!(!has_filled(&out, zone, light_hover), "深色下不应残留浅色 hover");
    assert!(!has_filled(&out, zone, theme::accent_wash()) && !has_filled(&out, zone, theme::accent()));
    assert!(has_filled(&out, track, theme::surface_2()), "深色下墨条底槽仍是 theme::surface_2()");
    assert!(has_filled(&out, fill, theme::accent()), "深色下进度填充仍是 theme::accent()");
    assert_eq!(find_text(&out, seg).expect("深色读数").color, theme::ink(), "深色下悬停文字向（亮）ink 加深");
    assert_eq!(hits2.hover, Some("stats"));
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    assert!(approx(zone.center().x, hits2.bar.center().x, 0.01), "深色下几何仍居中");
    assert!(painted_text(&out).contains(seg));
    let _ = std::fs::remove_dir_all(&dir);
    // _theme Drop：恢复浅色 + 默认预设
}

// ============================================================ 10. 无障碍：Button + 字数/目标 + ProgressIndicator

#[test]
fn accessibility_stats_is_a_button_with_counts_and_a_progress_indicator_bilingual() {
    let _g = lock();
    let _theme = DefaultTheme::new();

    // ---- 中文 有目标：Button 名字保留今日已写/日目标；另有 ProgressIndicator + 数值范围 ----
    {
        let (mut h, dir) = stage(1280.0, Lang::Zh, 100, 30, "a11y-zh");
        h.ctx.enable_accesskit();
        let out = h.settle(2);
        let nodes = accesskit_nodes(&out);
        let want_btn = "写作统计：今日已写 30 字，日目标 100 字";
        assert!(
            nodes.iter().any(|(r, n)| *r == Role::Button && n == want_btn),
            "统计段应是 Button，名字含今日字数与日目标「{want_btn}」：{:?}",
            nodes.iter().filter(|(_, n)| n.contains("统计") || n.contains("进度")).collect::<Vec<_>>()
        );
        assert!(!nodes.iter().any(|(r, n)| *r == Role::Label && n.starts_with("写作统计：")), "不应再是旧的 Label 节点");
        let upd = out.platform_output.accesskit_update.clone().expect("accesskit_update");
        let btn = upd.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.name().as_deref() == Some(want_btn)).expect("button node");
        assert!(btn.1.supports_action(egui::accesskit::Action::Default), "Button 应带默认（点击）动作，读屏器才按得下去");
        let pg = upd
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ProgressIndicator && n.name().unwrap_or("").starts_with("写作进度："))
            .expect("有日目标时应有 ProgressIndicator 节点");
        assert_eq!(pg.1.name().unwrap_or(""), "写作进度：今日已写 30 字 / 日目标 100 字");
        assert_eq!(pg.1.numeric_value(), Some(30.0), "进度数值=今日已写");
        assert_eq!(pg.1.min_numeric_value(), Some(0.0));
        assert_eq!(pg.1.max_numeric_value(), Some(100.0), "进度上限=日目标");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 英文 有目标：名字英文、无中文残留 ----
    {
        let (mut h, dir) = stage(1280.0, Lang::En, 100, 30, "a11y-en");
        h.ctx.enable_accesskit();
        let out = h.settle(2);
        let nodes = accesskit_nodes(&out);
        let want_btn = "Writing stats: 30 words today, daily goal 100 words";
        assert!(nodes.iter().any(|(r, n)| *r == Role::Button && n == want_btn), "英文 Button 名字：{:?}", nodes.iter().filter(|(_, n)| n.contains("stats") || n.contains("progress")).collect::<Vec<_>>());
        let upd = out.platform_output.accesskit_update.clone().expect("accesskit_update");
        let pg = upd
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::ProgressIndicator && n.name().unwrap_or("").starts_with("Writing progress:"))
            .expect("英文 ProgressIndicator");
        assert_eq!(pg.1.name().unwrap_or(""), "Writing progress: 30 of 100 words today");
        assert!(!has_cjk(pg.1.name().unwrap_or("")), "英文进度名不应夹中文");
        assert_eq!(pg.1.numeric_value(), Some(30.0));
        assert_eq!(pg.1.max_numeric_value(), Some(100.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 中文 超额：进度名带「已达成」，数值可超过目标（120/100） ----
    {
        let (mut h, dir) = stage(1280.0, Lang::Zh, 100, 120, "a11y-met");
        h.ctx.enable_accesskit();
        let out = h.settle(2);
        let upd = out.platform_output.accesskit_update.clone().expect("accesskit_update");
        let btn = upd.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.name().unwrap_or("").starts_with("写作统计：")).expect("Button");
        assert_eq!(btn.1.name().unwrap_or(""), "写作统计：今日已写 120 字，日目标 100 字");
        let pg = upd.nodes.iter().find(|(_, n)| n.role() == Role::ProgressIndicator && n.name().unwrap_or("").starts_with("写作进度：")).expect("ProgressIndicator");
        assert_eq!(pg.1.name().unwrap_or(""), "写作进度：今日已写 120 字 / 日目标 100 字，已达成");
        assert_eq!(pg.1.numeric_value(), Some(120.0));
        assert_eq!(pg.1.max_numeric_value(), Some(100.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 中文 无目标：Button 名字仍念今日字数（无日目标后缀）；不挂 ProgressIndicator ----
    {
        let (mut h, dir) = stage(1280.0, Lang::Zh, 0, 30, "a11y-nogoal");
        h.ctx.enable_accesskit();
        let out = h.settle(2);
        let nodes = accesskit_nodes(&out);
        assert!(nodes.iter().any(|(r, n)| *r == Role::Button && n == "写作统计：今日已写 30 字"), "无目标 Button 名字应只有今日字数：{:?}", nodes.iter().filter(|(_, n)| n.contains("统计") || n.contains("进度")).collect::<Vec<_>>());
        assert!(!nodes.iter().any(|(r, n)| (*r == Role::ProgressIndicator && (n.contains("写作进度") || n.contains("Writing progress"))) || n.contains("日目标")), "无目标不应有进度节点或日目标字样：{nodes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 非工程：不注册统计 Button，也没有进度节点 ----
    {
        let mut h = H::with_size(1280.0, WIN_H);
        h.ctx.enable_accesskit();
        let out = h.settle(2);
        let nodes = accesskit_nodes(&out);
        assert!(!nodes.iter().any(|(_, n)| n.contains("写作统计") || n.contains("写作进度") || n.contains("Writing stats") || n.contains("Writing progress")), "非工程不应有统计 a11y 节点：{:?}", nodes.iter().filter(|(_, n)| n.contains("统计") || n.contains("进度")).collect::<Vec<_>>());
        // 底栏其它按钮式热区照旧存在（不回归）
        assert!(nodes.iter().any(|(r, n)| *r == Role::Button && n.starts_with("渲染档位：")), "原有档位按钮 a11y 仍在");
    }
}
