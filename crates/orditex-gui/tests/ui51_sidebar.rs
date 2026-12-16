//! UI-51..55：侧栏底栏、归档、锁定（docs/32）。
//!
//! 用户口径（2026-12-14，逐条见 docs/32）：
//! - UI-51 底栏归属：三个按钮是**侧栏**的底栏，不是页面底栏；去分隔线；纯图标 + tooltip
//! - UI-52 归档区 `.orditex/archive/`，悬停行尾归档图标 / 右键归档，写进 manifest
//! - UI-53 归档文件夹的右键：「清空归档」「删除」都要二次确认
//! - UI-54 锁定：禁止编辑、禁止归档，行尾锁图标，manifest 持久化
//! - UI-55 tooltip 去掉「（点击切换）」这类废话
//!
//! 为什么要真驱动一遍 `app.ui(ctx)`：这些是"位置 / 有没有画 / 点了会怎样"，
//! 纯逻辑测不到；但判定规则尽量抽成纯函数（`footer_buttons` / `tail_icon_for` / `menu_for`），
//! 几何只在最后一步断言。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{CommandId, DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::sidebar::actions::{
    self, ConfirmKind, FooterBtn, MenuAction, TailIcon,
};
use orditex_gui::sidebar::view::{footer_h, tail_icon_for, FOOTER_H};
use orditex_gui::sidebar::{Mode, RowKind};
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;

// ============================================================ 临时工程夹具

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
    let dir = std::env::temp_dir().join(format!("orditex-ui5x-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

/// 造一个真工程：两章正文 + 一个素材目录。
fn fixture(tag: &str) -> (PathBuf, orditex_store::Project) {
    let dir = tmpdir(tag);
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "# 第一章\n\n正文一\n").unwrap();
    std::fs::write(dir.join("第一卷/第二章.md"), "# 第二章\n\n正文二\n").unwrap();
    std::fs::write(dir.join("封面.md"), "# 封面\n").unwrap();
    let project = orditex_store::Project::create(&dir, "UI-5x").unwrap();
    (dir, project)
}

// ============================================================ 帧驱动 harness

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().buffer = DocBuffer::from_text("# 甲\n\n正文\n".to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h) };
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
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

    fn idle(&mut self) -> egui::FullOutput {
        self.frame(Vec::new())
    }

    fn hover(&mut self, p: Pos2) -> egui::FullOutput {
        self.frame(vec![Event::PointerMoved(p)])
    }

    fn click_at(&mut self, p: Pos2) -> egui::FullOutput {
        self.hover(p);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }])
    }

    fn right_click_at(&mut self, p: Pos2) -> egui::FullOutput {
        self.hover(p);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }])
    }

    fn row(&self, key: &str) -> Rect {
        self.app
            .sidebar
            .row_hits
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("侧栏里没有这一行：{key}"))
    }
}

/// 画出来的文字（带位置）
fn texts_in(out: &egui::FullOutput, area: Rect) -> Vec<String> {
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

/// 落在 area 里的**非文字**形状数（矢量图标就是靠这个证明确实画了）
fn shapes_in(out: &egui::FullOutput, area: Rect) -> usize {
    fn walk(shape: &egui::Shape, area: Rect, n: &mut usize) {
        match shape {
            egui::Shape::Text(_) => {}
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, n);
                }
            }
            egui::Shape::LineSegment { points, .. } => {
                let r = Rect::from_two_pos(points[0], points[1]);
                if r.intersects(area) {
                    *n += 1;
                }
            }
            egui::Shape::Rect(r) => {
                if r.rect.intersects(area) {
                    *n += 1;
                }
            }
            egui::Shape::Circle(c) => {
                if Rect::from_center_size(c.center, Vec2::splat(c.radius)).intersects(area) {
                    *n += 1;
                }
            }
            egui::Shape::Path(p) => {
                if p.visual_bounding_rect().intersects(area) {
                    *n += 1;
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

/// 附录：工程装进 app（Binder 模式、归档区展开）
fn with_project(h: &mut H, project: orditex_store::Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.sidebar.expanded.insert(".orditex/archive".to_string());
    // 夹具里的正文在「第一卷/」下面：不展开就看不见（`walk_manifest` 只走展开的分支）
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

// ============================================================ UI-51 底栏归属

#[test]
fn sidebar_footer_is_inside_the_sidebar() {
    let (dir, project) = fixture("inside");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);

    let panel = h.app.sidebar.panel_rect;
    let bar = h.app.sidebar.footer_hits.bar;
    assert!(panel.width() > 0.0 && panel.height() > 0.0, "侧栏面板没登记：{panel:?}");
    assert!(bar.width() > 0.0, "工程模式下底栏没画出来");
    // ① 完全落在侧栏面板里
    assert!(
        panel.contains_rect(bar),
        "底栏跑出侧栏了：bar={bar:?} panel={panel:?}"
    );
    // ② 和侧栏同宽、贴侧栏最下方（不是"页面底栏"）
    assert!((bar.width() - panel.width()).abs() < 0.5, "底栏宽度 {} ≠ 侧栏宽度 {}", bar.width(), panel.width());
    assert!((bar.right() - panel.right()).abs() < 0.5, "底栏右缘 {} 不是侧栏右缘 {}", bar.right(), panel.right());
    assert!((bar.bottom() - panel.bottom()).abs() < 0.5, "底栏不在侧栏最下方");
    assert!((bar.height() - FOOTER_H).abs() < 0.5, "底栏高度 {} ≠ {FOOTER_H}", bar.height());
    // ③ 底栏不压行：所有行都在它上面
    for (key, r) in h.app.sidebar.row_hits.clone() {
        assert!(r.bottom() <= bar.top() + 0.5, "行 {key} 被底栏压住了：{r:?} vs {bar:?}");
    }
    // ④ 底栏右边就是编辑区：它不可能"横跨整个页面"
    assert!(bar.right() <= h.app.sidebar_w + 0.5, "底栏越过侧栏右缘（{} > {}）", bar.right(), h.app.sidebar_w);
    // ⑤ 文件模式同样是侧栏底栏
    h.app.project = None;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
    let panel = h.app.sidebar.panel_rect;
    let bar = h.app.sidebar.footer_hits.bar;
    assert!(panel.contains_rect(bar), "文件模式：底栏跑出侧栏了 bar={bar:?} panel={panel:?}");
    assert!((bar.bottom() - panel.bottom()).abs() < 0.5, "文件模式：底栏不在侧栏最下方");
    assert_eq!(footer_h(&h.app), FOOTER_H, "文件模式该有底栏");
    rm(&dir);
}

/// 底栏去掉了分隔线（用户 #2）：底栏上沿不许有一条横贯整条的线。
#[test]
fn footer_has_no_separator_line() {
    let (dir, project) = fixture("nosep");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let out = h.idle();
    let bar = h.app.sidebar.footer_hits.bar;
    // 底栏上沿上下各 1px 的窄条里，找"宽度接近整条"的横线
    let probe = Rect::from_min_size(
        egui::pos2(bar.left(), bar.top() - 1.0),
        Vec2::new(bar.width(), 2.0),
    );
    let mut offenders = 0;
    fn walk(shape: &egui::Shape, probe: Rect, bar: Rect, n: &mut usize) {
        match shape {
            egui::Shape::LineSegment { points, .. } => {
                let r = Rect::from_two_pos(points[0], points[1]);
                if r.intersects(probe) && r.width() > bar.width() * 0.8 && r.height() < 3.0 {
                    *n += 1;
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, probe, bar, n);
                }
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        walk(&cs.shape, probe, bar, &mut offenders);
    }
    assert_eq!(offenders, 0, "底栏上方还有一条分隔线（用户要求去掉）");
    rm(&dir);
}

// ============================================================ UI-51/55 图标 + tooltip

#[test]
fn footer_uses_icons_and_tooltips_without_click_hints() {
    let (dir, project) = fixture("icons");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);

    // 工程模式：新建 / 新建 / 归档 / 锁定 —— **没有删除**（用户 #4）
    let ids = h.app.sidebar.footer_hits.ids();
    assert_eq!(ids, vec!["new_file", "new_dir", "archive", "lock"], "工程模式底栏按钮不对：{ids:?}");
    assert!(!ids.contains(&"refresh"), "「刷新」应该已经被删除按钮替代（用户 #3）");
    assert!(!ids.contains(&"delete"), "工程模式底栏不许有删除（用户 #4）");

    // 每个按钮：悬停有提示、提示里没有「点击切换」这类废话、格子里确实画了矢量图标
    for id in ids.clone() {
        let cell = h.app.sidebar.footer_hits.get(id).expect("按钮热区");
        let out = h.hover(cell.center());
        assert_eq!(h.app.sidebar.footer_hits.hover, Some(id), "{id}：悬停没被认出来");
        let hint = h.app.sidebar.footer_hits.hint.unwrap_or_default();
        assert!(!hint.is_empty(), "{id}：没有 tooltip");
        assert!(!hint.contains('\n'), "{id}：tooltip 要一行");
        for bad in ["点击切换", "点击", "单击", "click", "Click", "（点"] {
            assert!(!hint.contains(bad), "{id}：tooltip 里有废话「{bad}」：{hint}");
        }
        assert_eq!(h.app.sidebar.footer_hits.hover_fill, Some(theme::hover()), "{id}：悬停底色不对");
        assert!(shapes_in(&out, cell) >= 2, "{id}：格子里没画出矢量图标");
        // 文字：底栏区域里不许有字（用户 #9：全部图标）
        let texts = texts_in(&out, h.app.sidebar.footer_hits.bar);
        assert!(texts.is_empty(), "{id}：底栏出现了文字 {texts:?}");
    }

    // 文件模式：新建 / 新建 / 删除
    h.app.project = None;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
    let ids = h.app.sidebar.footer_hits.ids();
    assert_eq!(ids, vec!["new_file", "new_dir", "delete"], "文件模式底栏按钮不对：{ids:?}");
    let out = h.idle();
    assert!(texts_in(&out, h.app.sidebar.footer_hits.bar).is_empty(), "文件模式底栏也不许出现文字");

    // 目录模式（epub 章节）没有底栏
    h.app.sidebar.mode = Some(Mode::Toc);
    assert_eq!(footer_h(&h.app), 0.0, "目录模式不该有底栏");
    rm(&dir);
}

/// 底栏按钮表是纯函数：两种模式各自几个、都是谁。
#[test]
fn footer_button_table_is_pure() {
    assert_eq!(
        actions::footer_buttons(Mode::Files, false),
        vec![FooterBtn::NewFile, FooterBtn::NewDir, FooterBtn::Delete]
    );
    assert_eq!(
        actions::footer_buttons(Mode::Binder, false),
        vec![FooterBtn::NewFile, FooterBtn::NewDir, FooterBtn::Archive, FooterBtn::Lock]
    );
    // 选中的文档已经锁着 → 第 4 个按钮变「解锁」
    assert_eq!(actions::footer_buttons(Mode::Binder, true).last().copied(), Some(FooterBtn::Unlock));
    assert!(actions::footer_buttons(Mode::Toc, false).is_empty());
    // 每个按钮的提示都是一句话、不带点击废话
    for b in [FooterBtn::NewFile, FooterBtn::NewDir, FooterBtn::Delete, FooterBtn::Archive, FooterBtn::Lock, FooterBtn::Unlock] {
        for zh in [true, false] {
            let h = b.hint(zh);
            assert!(!h.is_empty());
            assert!(!h.contains("点击") && !h.contains("click"), "{} 的提示有废话：{h}", b.id());
        }
    }
}

// ============================================================ UI-52 归档

#[test]
fn archive_moves_file_and_persists() {
    let (dir, mut project) = fixture("archive");
    let rel = "第一卷/第一章.md";
    let before = project.root().join("第一卷").join("第一章.md");
    assert!(before.exists());

    let new_rel = project.archive(rel).expect("归档失败");
    assert_eq!(new_rel, ".orditex/archive/第一卷/第一章.md", "归档落点要保留原相对路径");
    // 磁盘：旧位置没了，归档区里有
    assert!(!before.exists(), "归档后原文件应该不在了");
    let archived_abs = dir.join(".orditex").join("archive").join("第一卷").join("第一章.md");
    assert!(archived_abs.exists(), "归档区里没有这份文件：{}", archived_abs.display());
    assert_eq!(std::fs::read_to_string(&archived_abs).unwrap(), "# 第一章\n\n正文一\n", "内容不能变");

    // manifest：节点挪进归档区 + archived: true
    project.save().unwrap();
    let json = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    assert!(json.contains("\"archived\": true"), "manifest 里没记 archived：{json}");
    assert!(json.contains(".orditex/archive/第一卷/第一章.md"), "manifest 里没有归档路径：{json}");

    // rescan / 重开：归档区仍然认得出来，**不报磁盘缺失**，也不重新登记成普通文档
    let reopened = orditex_store::Project::open(&dir).unwrap();
    assert!(reopened.report().missing.is_empty(), "归档被当成磁盘缺失了：{:?}", reopened.report().missing);
    assert!(reopened.report().added.is_empty(), "归档件被当成新增了：{:?}", reopened.report().added);
    assert_eq!(reopened.archived_docs(), vec!["第一卷/第一章.md".to_string()].iter().map(|s| format!(".orditex/archive/{s}")).collect::<Vec<_>>());
    assert!(
        !reopened.docs().iter().any(|d| d.contains("第一章")),
        "归档件不该出现在正文列表里（导出/索引会把它算进去）：{:?}",
        reopened.docs()
    );
    assert_eq!(reopened.docs().len(), 2, "剩下两篇正文：{:?}", reopened.docs());
    // 归档区是 manifest 里的显式节点（rescan 认它是"归档区"而不是普通目录）
    let root = reopened.node(orditex_store::Project::archive_root()).expect("manifest 里没有归档区节点");
    assert_eq!(root.kind, orditex_core::layout::NodeKind::Folder);
    assert_eq!(root.children.len(), 1);

    // 再归档一份同名文件：不许互相覆盖
    std::fs::create_dir_all(dir.join("第二卷")).unwrap();
    std::fs::write(dir.join("第二卷/第一章.md"), "# 另一个第一章\n").unwrap();
    let mut p2 = orditex_store::Project::open(&dir).unwrap();
    p2.rescan().unwrap();
    let r2 = p2.archive("第二卷/第一章.md").unwrap();
    assert_eq!(r2, ".orditex/archive/第二卷/第一章.md");
    rm(&dir);
}

/// 新建工程就**自然有**归档区（用户 #5）：目录 + manifest 节点都在。
#[test]
fn new_project_has_the_archive_folder() {
    let dir = tmpdir("newproj");
    let project = orditex_store::Project::create(&dir, "新工程").unwrap();
    assert!(dir.join(".orditex").join("archive").is_dir(), "新建工程没有 .orditex/archive/");
    let node = project.node(orditex_store::Project::archive_root()).expect("manifest 里没有归档区");
    assert_eq!(node.kind, orditex_core::layout::NodeKind::Folder);
    // 归档区是"特殊目录"：rescan 之后还在，而且不会被算成正文
    let reopened = orditex_store::Project::open(&dir).unwrap();
    assert!(reopened.node(".orditex/archive").is_some());
    assert!(reopened.docs().is_empty());
    assert!(reopened.report().is_clean(), "归档区不该让工程变成「不干净」：{:?}", reopened.report());
    rm(&dir);
}

/// 老工程（manifest 里没有 archived/locked 这两个键）照旧能读，默认 false。
#[test]
fn old_manifest_without_new_fields_still_loads() {
    let dir = tmpdir("oldman");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(
        dir.join(".orditex/project.json"),
        r#"{"version":1,"title":"老工程","roots":[{"path":"a.md","title":"a","kind":"doc","meta":{"favorite":true,"words":3},"children":[]}]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("a.md"), "abc").unwrap();
    let p = orditex_store::Project::open(&dir).unwrap();
    let node = p.node("a.md").expect("老节点要读得出来");
    assert!(!node.meta.archived);
    assert!(!node.meta.locked);
    assert!(node.meta.favorite, "老字段不能被新字段挤掉");
    rm(&dir);
}

/// 归档图标：**只有**工程模式 + 普通文档 + 悬停时才出现在行尾（用户 #6）。
#[test]
fn archive_icon_shows_on_row_hover_in_project_mode_only() {
    let (dir, project) = fixture("hover");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let row = h.row("第一卷/第一章.md");
    // 没悬停：没有行尾图标
    assert!(h.app.sidebar.tail_hits.is_empty(), "没悬停就冒出图标了：{:?}", h.app.sidebar.tail_hits);
    // 悬停：冒归档图标，且在行的右端
    h.hover(row.center());
    let hit = h
        .app
        .sidebar
        .tail_hits
        .iter()
        .find(|t| t.key == "第一卷/第一章.md")
        .cloned()
        .expect("悬停后行尾应该有归档图标");
    assert_eq!(hit.icon, TailIcon::Archive);
    assert!(hit.rect.right() <= row.right(), "行尾图标跑到行外面了");
    assert!(hit.rect.left() > row.center().x, "归档图标要在行尾（右半边），实际 {:?}", hit.rect);
    // 点它 = 直接归档（用户 #6 的原话）
    h.click_at(hit.rect.center());
    h.idle();
    assert!(
        h.app.project.as_ref().unwrap().archived_docs().contains(&".orditex/archive/第一卷/第一章.md".to_string()),
        "点行尾归档图标没归档：{:?}",
        h.app.project.as_ref().unwrap().archived_docs()
    );
    // 文件模式：不画行尾图标（归档是工程语义）
    h.app.project = None;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    // 文件模式的行是**后台线程**走的目录（`build::rows_async` 每帧最多等 20ms）：
    // 并行跑用例时一帧不一定建得完，多给几帧，别把"还没建完"当成"行没了"。
    for _ in 0..40 {
        h.idle();
        if h.app.sidebar.row_hits.iter().any(|(k, _)| k == "封面.md") {
            break;
        }
    }
    let row = h.row("封面.md");
    h.hover(row.center());
    assert!(h.app.sidebar.tail_hits.is_empty(), "文件模式不该有归档图标");
    rm(&dir);
}

// ============================================================ UI-54 锁定

#[test]
fn locked_file_cannot_be_edited_or_archived() {
    let (dir, mut project) = fixture("lock");
    let rel = "封面.md";
    project.set_locked(rel, true).unwrap();
    project.save().unwrap();

    // ① manifest 持久化
    let json = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    assert!(json.contains("\"locked\": true"), "manifest 里没记 locked：{json}");
    let mut reopened = orditex_store::Project::open(&dir).unwrap();
    assert!(reopened.is_locked(rel), "重开工程锁就丢了");

    // ② 锁定后禁止归档（用户 #8）
    let err = reopened.archive(rel).unwrap_err();
    assert!(err.to_string().contains("锁定"), "归档应该被拒绝并说明原因：{err}");
    assert!(dir.join(rel).exists(), "被拒绝的归档不许动文件");

    // ③ 锁定后禁止任何编辑
    let mut doc = orditex_gui::app::Document::from_path(dir.join(rel)).expect("打开文档");
    assert!(doc.editable(), "刚打开的文档应该是可编辑的");
    doc.locked = true;
    let before = doc.buffer.slice(0..doc.buffer.len_bytes()).to_string();
    doc.insert_text("硬改");
    assert_eq!(doc.buffer.slice(0..doc.buffer.len_bytes()).to_string(), before, "锁定的文档还能插入");
    doc.backspace();
    doc.delete_forward();
    assert_eq!(doc.buffer.slice(0..doc.buffer.len_bytes()).to_string(), before, "锁定的文档还能删除");
    doc.anchor = Some(0);
    doc.cursor = 1;
    doc.delete_selection();
    assert_eq!(doc.buffer.slice(0..doc.buffer.len_bytes()).to_string(), before, "锁定的文档还能删选区");
    assert_eq!(doc.undo.undo(&mut doc.buffer).unwrap_or(None), None, "锁定的文档还能撤销");
    // 保存也拦（锁定的文档不该产生磁盘写入）
    assert!(!doc.save(), "锁定的文档还能保存");
    assert!(doc.save_error.is_some(), "保存被拦了要给原因");
    // 解锁之后一切恢复
    doc.locked = false;
    doc.insert_text("可以改");
    assert_ne!(doc.buffer.slice(0..doc.buffer.len_bytes()).to_string(), before, "解锁之后应该能改");

    // ④ 锁定的行显示锁图标（一直显示，不是悬停才有）
    assert_eq!(tail_icon_for(&fake_row(rel, false, true), true, false), Some(TailIcon::Lock));
    // 锁着的时候不给归档图标（禁止归档）
    assert_eq!(tail_icon_for(&fake_row(rel, false, true), true, true), Some(TailIcon::Lock));
    // 没锁的普通文档悬停才给归档图标
    assert_eq!(tail_icon_for(&fake_row(rel, false, false), true, true), Some(TailIcon::Archive));
    assert_eq!(tail_icon_for(&fake_row(rel, false, false), true, false), None);
    rm(&dir);
}

fn fake_row(key: &str, archived: bool, locked: bool) -> orditex_gui::sidebar::Row {
    orditex_gui::sidebar::Row {
        key: key.to_string(),
        title: key.to_string(),
        depth: 0,
        kind: RowKind::Doc,
        has_children: false,
        expanded: false,
        label: None,
        status: None,
        words: 0,
        favorite: false,
        path: None,
        prev_sibling: None,
        archived,
        locked,
    }
}

/// 底栏的「锁定」按钮：锁上 → 打开着的标签立刻变成不可编辑；再点变「解锁」。
#[test]
fn footer_lock_button_locks_the_selected_doc() {
    let (dir, project) = fixture("lockbtn");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    // 打开封面.md，并选中它
    let doc = orditex_gui::app::Document::from_path(dir.join("封面.md")).unwrap();
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.app.sidebar.selected = Some("封面.md".to_string());
    h.idle();
    let lock = h.app.sidebar.footer_hits.get("lock").expect("锁定按钮");
    h.click_at(lock.center());
    h.idle();
    assert!(h.app.project.as_ref().unwrap().is_locked("封面.md"), "底栏锁定没写进 manifest");
    assert!(h.app.docs[h.app.active].locked, "打开着的标签没跟着锁上");
    // 锁着的时候按钮变「解锁」
    assert!(h.app.sidebar.footer_hits.get("unlock").is_some(), "锁定之后第 4 个按钮应该是「解锁」");
    let unlock = h.app.sidebar.footer_hits.get("unlock").unwrap();
    h.click_at(unlock.center());
    h.idle();
    assert!(!h.app.project.as_ref().unwrap().is_locked("封面.md"), "解锁没生效");
    assert!(!h.app.docs[h.app.active].locked);
    rm(&dir);
}

// ============================================================ UI-53 归档区右键

#[test]
fn archive_folder_context_menu_has_clear_and_delete_with_confirm() {
    // ---- ① 菜单内容（纯函数）----
    let archive_row = orditex_gui::sidebar::Row {
        kind: RowKind::Archive,
        ..fake_row(".orditex/archive", false, false)
    };
    let items = actions::menu_for(&archive_row, true);
    let names: Vec<MenuAction> = items.iter().map(|i| i.action).collect();
    assert_eq!(names, vec![MenuAction::ClearArchive], "批 A：归档箱右键只清空，不可删除文件夹本身：{names:?}");
    assert_eq!(MenuAction::ClearArchive.label(true), "清空归档");
    assert_eq!(MenuAction::DeleteArchive.label(true), "删除");
    // 两个都要二次确认
    assert!(MenuAction::ClearArchive.needs_confirm());
    assert!(MenuAction::DeleteArchive.needs_confirm());
    // 工程模式的普通文档：只给归档，**没有删除**（用户 #4）
    let doc_menu = actions::menu_for(&fake_row("封面.md", false, false), true);
    assert_eq!(doc_menu.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock]);
    assert!(
        !doc_menu.iter().any(|i| matches!(i.action, MenuAction::Delete)),
        "工程模式右键不许有删除（用户 #4）"
    );
    // 锁着 → 只给解锁（它是归档的出路）
    assert_eq!(
        actions::menu_for(&fake_row("封面.md", false, true), true)
            .iter()
            .map(|i| i.action)
            .collect::<Vec<_>>(),
        vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::OpenInspector, MenuAction::Unlock]
    );

    // ---- ② 点「清空归档」→ 弹确认卡片；点「取消」什么都不删 ----
    let (dir, mut project) = fixture("menu");
    project.archive("第一卷/第一章.md").unwrap();
    project.save().unwrap();
    let archived = dir.join(".orditex/archive/第一卷/第一章.md");
    assert!(archived.exists());
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let row = h.row(".orditex/archive");
    h.right_click_at(row.center());
    h.idle();
    let menu_rect = h.app.sidebar.menu_hits.expect("右键没弹出菜单");
    assert!(h.app.sidebar.menu.is_some(), "菜单状态没记下");
    let m = h.app.sidebar.menu.clone().unwrap();
    assert_eq!(m.items.len(), 1, "批 A：归档区菜单只有清空一项");
    // 点第一项（清空归档）
    let first = Rect::from_min_size(
        egui::pos2(menu_rect.left() + 4.0, menu_rect.top() + 4.0),
        Vec2::new(actions::MENU_W - 8.0, actions::MENU_ROW_H),
    );
    h.click_at(first.center());
    h.idle();
    let confirm = h.app.sidebar.confirm.clone().expect("「清空归档」要二次确认");
    assert_eq!(confirm.kind, ConfirmKind::ClearArchive);
    let hits = h.app.sidebar.confirm_hits.expect("确认卡片没画出来");
    // 取消：文件必须还在
    h.click_at(hits.cancel.center());
    h.idle();
    assert!(h.app.sidebar.confirm.is_none(), "点取消之后卡片要关掉");
    assert!(archived.exists(), "点了取消却把归档删了");
    // 再来一次，这次点确认
    h.right_click_at(row.center());
    h.idle();
    let menu_rect = h.app.sidebar.menu_hits.expect("右键没弹出菜单");
    let first = Rect::from_min_size(
        egui::pos2(menu_rect.left() + 4.0, menu_rect.top() + 4.0),
        Vec2::new(actions::MENU_W - 8.0, actions::MENU_ROW_H),
    );
    h.click_at(first.center());
    h.idle();
    let hits = h.app.sidebar.confirm_hits.expect("确认卡片没画出来");
    h.click_at(hits.ok.center());
    h.idle();
    assert!(!archived.exists(), "确认之后归档区里的文件应该被删掉");
    assert!(
        h.app.project.as_ref().unwrap().archived_docs().is_empty(),
        "清空归档之后 manifest 里不该还留着归档件"
    );
    // 归档文件夹本身保留（用户 #7 的「清空」只清内容）
    assert!(dir.join(".orditex/archive").is_dir(), "「清空归档」不该把文件夹也删了");
    // 清空之后底栏/侧栏仍然能用（没有 panic、没有半截状态）
    h.idle();
    // R3 归档无锁定：归档箱/清空归档后选中归档根，底栏只有三按钮，不再出现 lock/unlock。
    assert_eq!(h.app.sidebar.footer_hits.ids(), vec!["new_file", "new_dir", "archive"]);
    rm(&dir);
}

/// 批 A：归档文件夹右键只可清空；GUI 不再调用 DeleteArchive，即使直接派发也无确认/不删盘；底层 Project API 仍兼容。
#[test]
fn archive_folder_gui_has_no_delete_entry_and_dispatching_it_is_noop() {
    let (dir, mut project) = fixture("delarch");
    project.archive("封面.md").unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let row = h.row(".orditex/archive");
    h.right_click_at(row.center());
    h.idle();
    let menu = h.app.sidebar.menu.clone().expect("右键归档箱应弹菜单");
    assert_eq!(menu.items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::ClearArchive], "只有清空归档，不再有删除项");
    let menu_rect = h.app.sidebar.menu_hits.expect("菜单矩形");
    assert!((menu_rect.height() - (actions::MENU_ROW_H + 8.0)).abs() < 0.5, "单行菜单高度");
    // 即使旧调用方直接派发 DeleteArchive：GUI 入口是 no-op，不弹确认、不删目录、不摘节点。
    actions::run_menu_action(&mut h.app, ".orditex/archive", MenuAction::DeleteArchive, h.t);
    h.idle();
    assert!(h.app.sidebar.confirm.is_none(), "不再弹删除归档确认");
    assert!(dir.join(".orditex/archive").is_dir(), "归档文件夹仍在");
    assert!(h.app.project.as_ref().unwrap().node(".orditex/archive").is_some(), "manifest 归档节点仍在");
    // 底层 orditex-store API 保留兼容：直接调用才可删。
    let mut p = orditex_store::Project::open(&dir).unwrap();
    let n = p.delete_archive().unwrap();
    p.save().unwrap();
    assert!(n >= 1 && !dir.join(".orditex/archive").exists(), "底层 delete_archive 仍可用");
    rm(&dir);
}

/// R3：归档件可拖出还原到普通文件夹；普通文档可拖入归档箱（都真实搬文件 + 更新 manifest）。
#[test]
fn archived_rows_take_part_in_new_archive_drag_and_drop() {
    let (dir, mut project) = fixture("drag");
    project.archive("第一卷/第一章.md").unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    // 归档文档拖到普通文件夹「第一卷」→ 真正移到该目录，归档清单空、磁盘文件归位。
    orditex_gui::sidebar::view::apply_drop(
        &mut h.app,
        ".orditex/archive/第一卷/第一章.md",
        "第一卷",
        true,
    );
    h.idle();
    assert!(h.app.project.as_ref().unwrap().archived_docs().is_empty(), "归档文档应已从归档拖出");
    assert!(dir.join("第一卷/第一章.md").exists(), "拖出后文件真实落到普通文件夹");
    assert!(!dir.join(".orditex/archive/第一卷/第一章.md").exists(), "归档区旧文件移走");
    // 普通文档拖进归档箱 → 走 archive_row 真归档。
    orditex_gui::sidebar::view::apply_drop(&mut h.app, "第一卷/第二章.md", ".orditex/archive", true);
    h.idle();
    assert!(!dir.join("第一卷/第二章.md").exists(), "普通文档应真实移入归档区");
    let moved = dir.join(".orditex/archive/第一卷/第二章.md");
    assert!(moved.exists(), "归档后文件在 .orditex/archive 下");
    assert!(h.app.project.as_ref().unwrap().node(".orditex/archive/第一卷/第二章.md").is_some());
    rm(&dir);
}

/// 文件模式的底栏「删除」（用户 #3：原来的刷新）：先问一次，确认才删，取消不删。
#[test]
fn file_mode_footer_delete_asks_then_deletes() {
    let dir = tmpdir("filedel");
    std::fs::write(dir.join("要删的.md"), "# 要删\n").unwrap();
    std::fs::write(dir.join("留着.md"), "# 留着\n").unwrap();
    let mut h = H::new(1280.0, 800.0);
    h.app.project = None;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.selected = Some("要删的.md".to_string());
    h.app.sidebar.invalidate();
    // 等**行**出来，而不只是等底栏画出来：底栏第一帧就在，行是后台线程扫出来的；
    // 只看底栏会在行还没到时点删除 → `run_footer` 找不到选中的行，什么都不弹
    // （2026-12-15 抓到的偶发红：14 次里红 1 次）。
    for _ in 0..80 {
        h.idle();
        if h.app.sidebar.footer_hits.get("delete").is_some()
            && h.app.sidebar.rows.iter().any(|r| r.key == "要删的.md")
        {
            break;
        }
    }
    assert!(
        h.app.sidebar.rows.iter().any(|r| r.key == "要删的.md"),
        "侧栏行还没扫出来：{:?}",
        h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>()
    );
    let del = h.app.sidebar.footer_hits.get("delete").expect("文件模式底栏要有删除按钮");
    h.click_at(del.center());
    h.idle();
    let hits = h.app.sidebar.confirm_hits.expect("删除要先弹确认卡片");
    // 取消：文件还在
    h.click_at(hits.cancel.center());
    h.idle();
    assert!(dir.join("要删的.md").exists(), "点了取消却把文件删了");
    // 再来一次，确认
    h.click_at(del.center());
    h.idle();
    let hits = h.app.sidebar.confirm_hits.expect("删除要先弹确认卡片");
    h.click_at(hits.ok.center());
    h.idle();
    assert!(!dir.join("要删的.md").exists(), "确认之后文件没被删");
    assert!(dir.join("留着.md").exists(), "删错了文件");
    rm(&dir);
}

// ============================================================ 编辑命令也拦

/// 格式命令（粗体/列表）在锁定的文档上什么都不做，并给出原因。
#[test]
fn format_commands_on_a_locked_doc_do_nothing() {
    let (dir, project) = fixture("fmt");
    let mut h = H::new(1280.0, 800.0);
    let project = {
        let mut p = project;
        p.set_locked("封面.md", true).unwrap();
        p
    };
    with_project(&mut h, project);
    let doc = orditex_gui::app::Document::from_path(dir.join("封面.md")).unwrap();
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.app.docs[h.app.active].locked = true;
    let before = h.app.docs[h.app.active].buffer.slice(0..h.app.docs[h.app.active].buffer.len_bytes()).to_string();
    h.app.docs[h.app.active].anchor = Some(0);
    h.app.docs[h.app.active].cursor = 3;
    h.app.run_command(CommandId::FmtBold);
    h.app.run_command(CommandId::FmtListBullet);
    let after = h.app.docs[h.app.active].buffer.slice(0..h.app.docs[h.app.active].buffer.len_bytes()).to_string();
    assert_eq!(after, before, "锁定的文档被格式命令改了：{after:?}");
    assert!(h.app.last_error.is_some(), "被拦住要给一句原因");
    rm(&dir);
}
