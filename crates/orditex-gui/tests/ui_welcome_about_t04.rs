//! T04 欢迎页（纸墨扉页）与关于框视觉精修验收。

use std::path::PathBuf;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::recent_files::RecentFile;
use orditex_gui::session::RecentProject;
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
const BTN_W: f32 = 188.0;
const BTN_H: f32 = 42.0;
const BTN_GAP: f32 = 12.0;
const COL_W_WIDE: f32 = BTN_W * 2.0 + BTN_GAP;
const CARD_H: f32 = 54.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(width: f32, height: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = OrditexApp::new_for_test();
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, height), mods: Modifiers::NONE };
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
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n { out = self.idle(); }
        out
    }
    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        // 让原生 hover tooltip 的 sizing pass 先稳定一帧，再按下点击。
        let _ = self.idle();
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let out = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
        out
    }
    fn tap(&mut self, key: Key) {
        let ev = |pressed: bool| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let _ = self.frame(vec![ev(true), ev(false)]);
        self.settle(2);
    }
}

fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("ui-t04-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn recent_project(dir: &PathBuf, title: &str, opened_at: i64) -> RecentProject {
    RecentProject { path: dir.to_string_lossy().into_owned(), title: title.to_string(), opened_at, tabs: 1 }
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) { buf.push(t.galley.text().to_string()); }
            }
            egui::Shape::Vec(v) => for s in v { walk(s, area, buf); },
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut buf); }
    buf
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.min.x >= outer.min.x - 0.5
        && inner.min.y >= outer.min.y - 0.5
        && inner.max.x <= outer.max.x + 0.5
        && inner.max.y <= outer.max.y + 0.5
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.intersects(b) && a.intersect(b).width() > 0.5 && a.intersect(b).height() > 0.5
}

// ============================================================ 1. 720×900：同一内容栏，单条最近工程也是整宽横卡

#[test]
fn portrait_single_recent_project_aligns_with_button_column() {
    let base = root("portrait-one");
    let pdir = base.join("唯一工程.orditex");
    std::fs::create_dir_all(&pdir).unwrap();
    let mut h = H::new(720.0, 900.0);
    h.app.recent = vec![recent_project(&pdir, "唯一工程", 10)];
    h.app.recent_files.clear();
    let out = h.settle(10);
    let w = h.app.welcome.clone();
    assert_eq!((w.shown_projects, w.shown_files), (1, 0));
    assert_eq!(w.cards.len(), 1, "1 条最近工程应画出 1 张卡片");
    let screen_center = 360.0_f32;
    let col_left = screen_center - COL_W_WIDE * 0.5;
    let (t, p) = (w.new_text_hit, w.new_project_hit);
    assert!((t.width() - BTN_W).abs() < 0.5 && (t.height() - BTN_H).abs() < 0.5, "新建文本按钮尺寸：{t:?}");
    assert!((p.width() - BTN_W).abs() < 0.5 && (p.height() - BTN_H).abs() < 0.5, "新建工程按钮尺寸：{p:?}");
    assert!((t.top() - p.top()).abs() < 0.5, "720 宽应横排：{t:?} {p:?}");
    // 按钮组整体关于屏幕中心水平对称
    assert!(((t.left() + p.right()) * 0.5 - screen_center).abs() < 0.6, "按钮组未以屏幕中心对称：{t:?} {p:?}");
    assert!((p.left() - (t.right() + BTN_GAP)).abs() < 0.6, "两按钮间距应为 12：{t:?} {p:?}");
    // 按钮组总外框 = col_w，左缘 = col_left
    assert!((t.left() - col_left).abs() < 0.6, "新建文本左缘应等于 col_left={col_left}：{t:?}");
    assert!((p.right() - (col_left + COL_W_WIDE)).abs() < 0.6, "新建工程右缘应等于 col_left+col_w：{p:?}");
    // 卡片单列通栏：左缘/右缘/宽度与按钮组两条竖线完全对齐
    let card = w.cards[0].rect;
    assert!((card.left() - t.left()).abs() < 1.0, "卡片左缘应与新建文本左缘对齐：card={card:?} btn={t:?}");
    assert!((card.left() - col_left).abs() < 1.0, "卡片左缘应等于 col_left：{card:?}");
    assert!((card.right() - p.right()).abs() < 1.0, "卡片右缘应与新建工程右缘对齐：card={card:?} btn={p:?}");
    assert!((card.width() - COL_W_WIDE).abs() < 0.5, "卡片宽应严格等于 col_w={COL_W_WIDE}：{card:?}");
    assert!((card.height() - CARD_H).abs() < 0.5, "卡片高应为 54：{card:?}");
    let txt = texts_in(&out, w.view).join("\n");
    assert!(txt.contains("最近工程") && txt.contains("唯一工程"), "欢迎页应画出分区标题与卡片：\n{txt}");
    let _ = std::fs::remove_dir_all(&base);

    // 0 条最近工程/文件：不画「最近工程」标题，cards 为空
    let mut empty = H::new(720.0, 900.0);
    empty.app.recent.clear();
    empty.app.recent_files.clear();
    let out = empty.settle(8);
    let w = empty.app.welcome.clone();
    assert_eq!((w.shown_projects, w.shown_files), (0, 0));
    assert!(w.cards.is_empty(), "0 条最近时 cards 应为空");
    let txt = texts_in(&out, w.view).join("\n");
    assert!(!txt.contains("最近工程") && !txt.contains("最近文件"), "0 条最近时不应画分区标题：\n{txt}");
    assert!(txt.contains("Orditex") && txt.contains("新建文本") && txt.contains("新建工程…"));
}

// ============================================================ 2. 宽窗 2–3 条与窄窗 640×520 竖排

#[test]
fn wide_and_narrow_welcome_hits_stay_in_view_non_overlapping_and_share_edges() {
    let base = root("wide-narrow");
    let mut projects = Vec::new();
    for i in 0..3 {
        let dir = base.join(format!("工程{i}.orditex"));
        std::fs::create_dir_all(&dir).unwrap();
        projects.push(recent_project(&dir, &format!("工程{i}"), 30 - i as i64));
    }
    let mut files = Vec::new();
    for i in 0..2 {
        let f = base.join(format!("笔记{i}.md"));
        std::fs::write(&f, format!("# 笔记{i}\n")).unwrap();
        files.push(RecentFile {
            path: f.to_string_lossy().into_owned(),
            title: format!("笔记{i}.md"),
            dir: base.to_string_lossy().into_owned(),
            opened_at: 20 - i as i64,
        });
    }

    // 1280×800 宽窗：2–3 条最近，全部单列通栏、共用按钮区左右边界
    let mut wide = H::new(1280.0, 800.0);
    wide.app.recent = projects[..3].to_vec();
    wide.app.recent_files = files.clone();
    let _ = wide.settle(10);
    let w = wide.app.welcome.clone();
    assert_eq!((w.shown_projects, w.shown_files), (3, 2));
    assert_eq!(w.cards.len(), 5);
    assert!((w.new_text_hit.top() - w.new_project_hit.top()).abs() < 0.5, "宽窗按钮应横排");
    let col_left = 640.0 - COL_W_WIDE * 0.5;
    let col_right = col_left + COL_W_WIDE;
    let mut hits = vec![w.new_text_hit, w.new_project_hit];
    for c in &w.cards {
        assert!(inside(w.view, c.rect), "卡片应在欢迎页 view 内：card={:?} view={:?}", c.rect, w.view);
        assert!((c.rect.left() - col_left).abs() < 1.0, "卡片左缘应与内容栏对齐：{c:?}");
        assert!((c.rect.right() - col_right).abs() < 1.0, "卡片右缘应与内容栏对齐：{c:?}");
        assert!((c.rect.width() - COL_W_WIDE).abs() < 0.5, "卡片宽应等于 388：{:?}", c.rect);
        hits.push(c.rect);
    }
    for r in [w.new_text_hit, w.new_project_hit] {
        assert!(inside(w.view, r), "按钮应在欢迎页 view 内：{r:?} view={:?}", w.view);
    }
    for i in 0..hits.len() {
        for j in (i + 1)..hits.len() {
            assert!(!overlap(hits[i], hits[j]), "欢迎页热区不应重叠：{:?} vs {:?}", hits[i], hits[j]);
        }
    }

    // 640×520 窄窗：按钮竖排居中，卡片宽 = btn_w 且与按钮共用左右边界
    let mut narrow = H::new(640.0, 520.0);
    narrow.app.recent = projects[..2].to_vec();
    narrow.app.recent_files = files[..1].to_vec();
    let _ = narrow.settle(10);
    let w = narrow.app.welcome.clone();
    assert_eq!((w.shown_projects, w.shown_files), (2, 1));
    assert!((w.new_text_hit.center().x - 320.0).abs() < 0.6, "竖排按钮应居中于屏幕中心：{:?}", w.new_text_hit);
    assert!((w.new_project_hit.center().x - 320.0).abs() < 0.6, "竖排按钮应居中于屏幕中心：{:?}", w.new_project_hit);
    assert!(w.new_project_hit.top() >= w.new_text_hit.bottom() + 11.0, "640 宽应竖排且间距 12：{:?} {:?}", w.new_text_hit, w.new_project_hit);
    assert!((w.new_text_hit.width() - BTN_W).abs() < 0.5 && (w.new_project_hit.width() - BTN_W).abs() < 0.5);
    let mut hits = vec![w.new_text_hit, w.new_project_hit];
    let left_edge = w.new_text_hit.left();
    let right_edge = w.new_text_hit.right();
    for c in &w.cards {
        assert!(inside(w.view, c.rect), "窄窗卡片应在 view 内：{:?}", c.rect);
        assert!((c.rect.width() - BTN_W).abs() < 0.5, "窄窗卡片宽应等于 btn_w=188：{:?}", c.rect);
        assert!((c.rect.center().x - 320.0).abs() < 0.6, "窄窗卡片应居中：{:?}", c.rect);
        assert!((c.rect.left() - left_edge).abs() < 0.6 && (c.rect.right() - right_edge).abs() < 0.6, "窄窗卡片应与按钮共用左右边界：card={:?} btn={:?}", c.rect, w.new_text_hit);
        hits.push(c.rect);
    }
    for r in [w.new_text_hit, w.new_project_hit] {
        assert!(inside(w.view, r), "窄窗按钮应在 view 内：{r:?} view={:?}", w.view);
    }
    for i in 0..hits.len() {
        for j in (i + 1)..hits.len() {
            assert!(!overlap(hits[i], hits[j]), "窄窗热区不应重叠：{:?} vs {:?}", hits[i], hits[j]);
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 3. 直接键入仍进入文件模式

#[test]
fn typing_on_welcome_still_enters_file_mode_immediately() {
    let mut h = H::new(720.0, 900.0);
    let _ = h.settle(4);
    assert!(h.app.doc().show_welcome, "夹具：欢迎页");
    let _ = h.frame(vec![Event::Text("直接输入".into())]);
    let _ = h.settle(2);
    assert!(!h.app.doc().show_welcome, "欢迎页直接输入应立即离开欢迎页");
    assert!(h.app.project.is_none(), "应进入文件模式而非工程模式");
    let d = h.app.doc();
    let text = d.buffer.slice(0..d.buffer.len_bytes()).to_string();
    assert!(text.contains("直接输入"), "输入应落入正文：{text}");
    assert!(h.app.welcome.new_text_hit == Rect::NOTHING && h.app.welcome.new_project_hit == Rect::NOTHING, "离开欢迎页后热区应清空");
}

#[test]
fn recent_project_card_click_opens_the_project() {
    let base = root("card-click");
    let pdir = base.join("点开工程.orditex");
    std::fs::create_dir_all(&pdir).unwrap();
    let _ = Project::create(&pdir, "点开工程").unwrap();
    std::fs::write(pdir.join("开篇.md"), "# 开篇\n").unwrap();
    let mut h = H::new(1280.0, 800.0);
    h.app.recent = vec![recent_project(&pdir, "点开工程", 99)];
    h.app.recent_files.clear();
    let _ = h.settle(6);
    let card = h.app.welcome.cards.iter().find(|c| c.project).expect("工程卡片命中").rect;
    let _ = h.click_at(card.center());
    let _ = h.settle(4);
    assert!(
        h.app.project.as_ref().map(|p| p.root() == pdir.as_path()).unwrap_or(false),
        "点工程卡片应打开该工程：card={card:?} welcome_cards={:?} err={:?}",
        h.app.welcome.cards,
        h.app.last_error
    );
    let _ = std::fs::remove_dir_all(&base);
}

// ============================================================ 4. 关于框：居中偏上、内容齐全、Esc 关闭

#[test]
fn about_card_is_vertically_centered_with_version_headline_tagline_and_esc_close() {
    for zh in [true, false] {
        let mut h = H::new(1280.0, 800.0);
        h.app.doc_mut().show_welcome = false;
        h.app.lang = if zh { Lang::Zh } else { Lang::En };
        h.app.about_open = true;
        let out = h.settle(20);
        let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("about"))).expect("about Area");
        assert!(area.width() <= 401.0, "关于框宽应 <=401：{area:?}");
        assert!((area.width() - 400.0).abs() < 1.5, "关于框宽应为 400：{area:?}");
        assert!(area.top() >= 15.5 && area.bottom() <= 800.0 + 0.5, "关于框应在屏内：{area:?}");
        let ratio = area.center().y / 800.0;
        assert!((0.38..=0.56).contains(&ratio), "关于框垂直中心应落在屏高 38%–56%，实际 {:.3}：{area:?}", ratio);
        let txt = texts_in(&out, area).join("\n");
        assert!(txt.contains(env!("CARGO_PKG_VERSION")), "关于框应含版本号：\n{txt}");
        assert!(txt.contains("Orditex"), "关于框应含品牌名：\n{txt}");
        if zh {
            for want in ["关于 Orditex", "本地优先的 Markdown 写作工作台", "把灵感写成书，把书当成工程。", "构建", "好"] {
                assert!(txt.contains(want), "中文关于框缺「{want}」：\n{txt}");
            }
        } else {
            for want in ["About Orditex", "Local-first Markdown writing studio.", "Write the spark. Build the book.", "Build", "OK"] {
                assert!(txt.contains(want), "English about missing「{want}」：\n{txt}");
            }
            assert!(!txt.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "English about leaked Chinese：\n{txt}");
        }
        h.tap(Key::Escape);
        h.idle();
        assert!(!h.app.about_open, "Esc 应关闭关于框（zh={zh}）");
    }
}

#[test]
fn about_ok_button_also_closes() {
    let mut h = H::new(1280.0, 800.0);
    h.app.doc_mut().show_welcome = false;
    h.app.about_open = true;
    let _ = h.settle(20);
    let ok = h.ctx.read_response(egui::Id::new("about_ok")).expect("关于框应有 kit 按钮 about_ok").rect;
    assert!((ok.width() - 64.0).abs() < 0.5 && (ok.height() - 28.0).abs() < 0.5, "好按钮应为 64×28：{ok:?}");
    let _ = h.click_at(ok.center());
    assert!(!h.app.about_open, "点「好」应关闭关于框");
}
