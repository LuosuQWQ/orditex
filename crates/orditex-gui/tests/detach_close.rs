//! UI-27：拆出去的窗口被关掉 = **像普通窗口一样关掉**，不合并回主窗口。
//!
//! 用户口径："拆出去的窗口按 Alt+F4 / 点 × 时，应该像普通窗口那样关；有未保存改动就弹
//! 保存确认，没有就直接关，**不要**把文档塞回主窗口的标签栏。"
//! 主窗口关掉时"合并所有拆窗"的退出流程仍然保留（那条在 `merge_detached_back` 里）。

use orditex_gui::app::{CloseIntent, OrditexApp};

fn app_with(n: usize) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    while app.docs.len() < n {
        app.docs.push(orditex_gui::app::Document::untitled(app.lang));
    }
    app
}

fn ctx_run<T>(mut f: impl FnMut(&egui::Context) -> T) -> T {
    let ctx = egui::Context::default();
    // F-31 欢迎页用 bold 字族：测试 ctx 要像真 app 一样装字体，否则 epaint 报 FontFamily::Name("bold") is not bound
    orditex_gui::fonts::install(&ctx);
    let mut out = None;
    let _ = ctx.run(egui::RawInput::default(), |c| {
        out = Some(f(c));
    });
    out.expect("跑过一帧")
}

/// 干净文档：直接关，**不合并**回标签栏（以前 `close_detached_windows` 会 push 回 docs）。
#[test]
fn ui27_closing_a_clean_detached_window_does_not_merge_back() {
    let mut app = app_with(2);
    app.detach_tab(1);
    assert_eq!(app.detached.len(), 1);
    let before = app.docs.len();
    let vid = app.detached[0].id;

    let keep = app.request_close_detached(vid);
    assert!(keep, "干净文档应当直接关掉");
    ctx_run(|c| app.close_detached_windows(c, &[vid]));

    assert!(app.detached.is_empty(), "窗口应当没了");
    assert_eq!(app.docs.len(), before, "文档不该被合并回标签栏（{before} → {}）", app.docs.len());
}

/// 脏文档：先问（挂 `CloseIntent::Detached`），窗口留住。
#[test]
fn ui27_closing_a_dirty_detached_window_asks_first() {
    let mut app = app_with(2);
    app.detach_tab(1);
    let vid = app.detached[0].id;
    app.detached[0].doc.insert_text("脏内容");
    assert!(app.detached[0].doc.dirty);

    let keep = app.request_close_detached(vid);
    assert!(!keep, "有未保存改动时不能直接关");
    assert_eq!(app.close_confirm, Some(CloseIntent::Detached(vid)), "要弹保存确认");
    assert_eq!(app.detached.len(), 1, "用户还没选，窗口必须留着");
    assert!(app.detached[0].doc.dirty, "内容还在");
}

/// 用户选了「不保存」：文档**真正丢弃**，不能静默合并回主窗口。
#[test]
fn ui27_dont_save_really_drops_the_document() {
    let mut app = app_with(2);
    app.detach_tab(1);
    let vid = app.detached[0].id;
    let serial = app.detached[0].doc.serial;
    app.detached[0].doc.insert_text("不要了");
    let before = app.docs.len();
    let _ = app.request_close_detached(vid);

    // 「不保存」那条按钮做的事（dialog.rs 里 Detached 分支）
    app.close_confirm = None;
    app.clear_detached_prompt();
    ctx_run(|c| app.close_detached_windows(c, &[vid]));

    assert!(app.detached.is_empty(), "窗口关掉");
    assert_eq!(app.docs.len(), before, "不保存 = 丢掉，不是塞回标签栏");
    assert!(app.docs.iter().all(|d| d.serial != serial), "这份文档必须真的没了");
}

/// 主窗口退出的"合并所有拆窗"必须保留（退出流程，不是子窗关闭）。
#[test]
fn ui27_quitting_the_main_window_still_merges_detached_docs() {
    let mut app = app_with(3);
    app.detach_tab(1);
    app.detach_tab(1);
    assert_eq!(app.detached.len(), 2);
    let before = app.docs.len();
    app.merge_detached_back();
    assert!(app.detached.is_empty());
    assert_eq!(app.docs.len(), before + 2, "退出时要把两份都收回来");
}

/// 已经有一次关闭确认挂着时，再来一次关闭请求不要把它顶掉（否则用户选到一半就变了）。
#[test]
fn ui27_second_close_request_does_not_clobber_the_prompt() {
    let mut app = app_with(3);
    app.detach_tab(1);
    app.detach_tab(1);
    let (v1, v2) = (app.detached[0].id, app.detached[1].id);
    app.detached[0].doc.insert_text("a");
    app.detached[1].doc.insert_text("b");
    let _ = app.request_close_detached(v1);
    let _ = app.request_close_detached(v2);
    assert_eq!(app.close_confirm, Some(CloseIntent::Detached(v1)), "第一次的确认不能被顶掉");
}

// ---------------------------------------------------------------- UI-41 / UI-42

/// 主窗口在屏幕上的位置（点）。用例里不真开窗口，外框由用例给。
fn main_outer() -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(300.0, 200.0), egui::vec2(820.0, 520.0))
}

/// 子窗口外框。`x/y` 是它在屏幕上的左上角。
fn child_outer(x: f32, y: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(560.0, 380.0))
}

/// 文档正文（`Document` 里真正的内容，用来证明"收回来的是同一份、不是空壳"）。
fn body_of(d: &orditex_gui::app::Document) -> String {
    use orditex_core::TextBuffer;
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

/// UI-41：子窗口拖回主窗口的**标签条**上松手 → 文档变回主窗口的标签（内容不能丢）。
///
/// 三步走，和真机上的手势一一对应：
/// ① 在标签条外面按下（窗口停在下面）→ 没有高亮；
/// ② 拖到标签条上（还按着）→ 有"松手会收回"的高亮，但**不许**收；
/// ③ 松手那一帧 → 收回：`detached` 少一个、`docs` 多一个、内容原样。
#[test]
fn drag_back_over_tab_strip_merges_the_doc() {
    let mut app = app_with(3);
    app.docs[1].title = "beta.md".to_string();
    app.docs[1].insert_text("# beta 的正文\n第二行\n");
    let serial = app.docs[1].serial;
    let body = body_of(&app.docs[1]);
    assert!(!body.is_empty(), "用例自己得先有内容，否则'不能是空的'这条断言没意义");
    app.detach_tab(1);
    assert_eq!(app.detached.len(), 1);
    assert_eq!(app.detached[0].doc.serial, serial);
    let vid = app.detached[0].id;
    let before = app.docs.len();
    let main = main_outer();

    // ① 在标签条外面按下
    app.child_rects = vec![(vid, child_outer(420.0, 780.0))];
    ctx_run(|c| app.drag_back_tick_at(c, true, Some(main)));
    assert!(app.drag_back_rect.is_none(), "窗口还在下面，不该出收回高亮");
    assert_eq!(app.detached.len(), 1);

    // ② 拖到标签条上（外框和主窗口顶上那条带子重叠、中心也在主窗口里），还按着
    app.child_rects = vec![(vid, child_outer(420.0, 210.0))];
    ctx_run(|c| app.drag_back_tick_at(c, true, Some(main)));
    assert!(app.drag_back_rect.is_some(), "压在标签条上要给'松手会收回'的高亮");
    assert_eq!(app.detached.len(), 1, "还按着的时候不能收 —— 一进入就收等于把窗口从手里抢走");

    // ③ 松手
    let merged = ctx_run(|c| app.drag_back_tick_at(c, false, Some(main)));
    assert_eq!(merged, Some(vid), "松手那一帧应当收回");
    assert!(app.detached.is_empty(), "拆窗口应当没了");
    assert_eq!(app.docs.len(), before + 1, "标签栏多一个");
    let pos = app
        .docs
        .iter()
        .position(|d| d.serial == serial)
        .expect("收回来的必须是原来那份文档");
    assert_eq!(body_of(&app.docs[pos]), body, "内容不能变空、也不能变样");
    assert_eq!(app.active, pos, "收回来要聚焦这个标签");
    assert_eq!(pos, 1, "放回它原来那个标签位");
}

/// UI-41：外框不压标签条 → 不收，窗口留在原地。
#[test]
fn drag_away_does_not_merge() {
    let mut app = app_with(2);
    app.docs[1].title = "gamma.md".to_string();
    app.detach_tab(1);
    let vid = app.detached[0].id;
    let before = app.docs.len();
    let main = main_outer();

    app.child_rects = vec![(vid, child_outer(420.0, 900.0))];
    ctx_run(|c| app.drag_back_tick_at(c, true, Some(main)));
    // 往下拖得更远：外框整个在主窗口下面
    app.child_rects = vec![(vid, child_outer(1400.0, 820.0))];
    let merged = ctx_run(|c| app.drag_back_tick_at(c, false, Some(main)));
    assert_eq!(merged, None, "没压在标签条上就不能收");
    assert!(app.drag_back_rect.is_none(), "离开就消失");
    assert_eq!(app.detached.len(), 1, "窗口留着");
    assert_eq!(app.docs.len(), before);
}

/// UI-41：外框碰到标签条、但**中心落在主窗口外** → 也不算收回（右侧边缘擦到不算）。
#[test]
fn drag_strip_touch_with_center_outside_does_not_merge() {
    let mut app = app_with(2);
    app.docs[1].title = "delta.md".to_string();
    app.detach_tab(1);
    let vid = app.detached[0].id;

    let main = main_outer(); // 300..1120
    // 左下角擦到标签条（y 240..270 有重叠），但中心 x = 900+280 = 1180 > 1120
    app.child_rects = vec![(vid, child_outer(900.0, 240.0))];
    ctx_run(|c| app.drag_back_tick_at(c, true, Some(main)));
    assert!(app.drag_back_rect.is_none(), "中心在主窗口外不算落点");
    let merged = ctx_run(|c| app.drag_back_tick_at(c, false, Some(main)));
    assert_eq!(merged, None);
    assert_eq!(app.detached.len(), 1, "窗口留着");
}

/// UI-42：关主窗口时**先**把拆窗文档收回标签栏，确认列表里要**点名**它们。
#[test]
fn closing_main_window_lists_detached_docs_in_confirm() {
    let mut app = app_with(2);
    app.docs[1].title = "beta.md".to_string();
    app.detach_tab(1);
    app.detached[0].doc.insert_text("还没保存的内容");
    assert!(app.detached[0].doc.dirty, "用例要构造脏文档");
    let n_docs = app.docs.len();

    // 主窗口收到 close_requested（eframe 就是这么喂进来的：ROOT 视口一条 Close 事件）
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
        time: Some(1.0),
        focused: true,
        ..Default::default()
    };
    raw.viewports
        .get_mut(&egui::ViewportId::ROOT)
        .expect("ROOT 视口信息")
        .events
        .push(egui::ViewportEvent::Close);
    let ctx = egui::Context::default();
    // F-31 欢迎页用 bold 字族：测试 ctx 要像真 app 一样装字体，否则 epaint 报 FontFamily::Name("bold") is not bound
    orditex_gui::fonts::install(&ctx);
    let _ = ctx.run(raw, |c| app.ui(c));

    assert!(app.detached.is_empty(), "关主窗口时先把拆窗文档收回标签栏");
    assert_eq!(app.docs.len(), n_docs + 1, "收回来的就是多出来的那个标签");
    assert_eq!(app.close_confirm, Some(CloseIntent::Quit), "有没保存的文档 → 弹确认");
    let titles = app.close_confirm_titles();
    assert!(
        titles.iter().any(|t| t.contains("beta.md") && t.contains("拆出窗口")),
        "确认列表里要能认出这份文档是刚从拆窗收回来的：{titles:?}"
    );

    // 用户按 Esc（= 取消关闭）：文档**仍然**留在标签栏里，别把收回来的状态弄丢
    app.close_confirm = None;
    app.close_victims.clear();
    assert!(app.detached.is_empty());
    assert!(
        app.docs.iter().any(|d| d.title == "beta.md" && body_of(d).contains("还没保存")),
        "取消关闭也不能把收回来的文档弄丢"
    );
}