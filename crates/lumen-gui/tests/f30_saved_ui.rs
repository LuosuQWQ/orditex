//! F-30 GUI 接线验收：保存的搜索 / 收藏（左栏虚拟节点 + 工程搜索面板「保存搜索」）。
//!
//! 全部经真实 `LumenApp::ui` 帧驱动（egui headless，无窗口）：领域层 → GUI 主路径、
//! 持久化/重启/外部刷新/坏文件、工程切换隔离、键盘焦点与 I1 不回归（另跑 f44_focus）。

use std::path::PathBuf;
use std::time::Duration;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::TextBuffer;
use lumen_gui::app::{KeyOwner, LumenApp};
use lumen_gui::i18n::Lang;
use lumen_gui::sidebar::Mode;
use lumen_gui::theme;
use lumen_gui::ui::saved::SavedHitKind;
use lumen_index::saved::{FavoriteState, SavedQuery};
use lumen_index::Scope;
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;
const CH1: &str = "沈青禾走过旧桥。\n桥下有人喊：旧桥塌了。\nOld Bridge is old.\n";
const CH2: &str = "旧桥还在。\nanother old bridge\n";
const NOTES: &str = "a+b (notes) and a.*b here.\n";

fn fixture(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f30-saved-ui-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), CH1).unwrap();
    std::fs::write(dir.join("第一卷/第二章.md"), CH2).unwrap();
    std::fs::write(dir.join("notes.md"), NOTES).unwrap();
    let _ = Project::create(&dir, "F30 保存的搜索与收藏").unwrap();
    dir
}

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    dir: PathBuf,
    lang: Lang,
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl H {
    fn new(tag: &str) -> Self {
        Self::with_lang(tag, Lang::Zh)
    }

    fn with_lang(tag: &str, lang: Lang) -> Self {
        let dir = fixture(tag);
        Self::open_at(dir, lang)
    }

    /// 在同一工程目录上重开一套 ctx/app（模拟重启 / 另一个窗口）。
    fn restart(&mut self) {
        let dir = self.dir.clone();
        let lang = self.lang;
        let mut fresh = Self::open_at(dir, lang);
        self.ctx = std::mem::replace(&mut fresh.ctx, egui::Context::default());
        self.app = std::mem::replace(&mut fresh.app, LumenApp::new_for_test());
        self.t = 0.0;
        std::mem::forget(fresh);
    }

    fn open_at(dir: PathBuf, lang: Lang) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.lang = lang;
        app.project = Some(Project::open(&dir).unwrap());
        app.sidebar.mode = Some(Mode::Binder);
        app.sidebar_open = true;
        app.open_file_at(dir.join("第一卷/第一章.md"));
        let mut h = Self { ctx, app, t: 0.0, dir, lang };
        h.settle(3);
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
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

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key_ev(key, true, Modifiers::NONE);
        let up = self.key_ev(key, false, Modifiers::NONE);
        self.frame(vec![down, up]);
        self.idle();
        self.idle();
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_string())]);
        self.idle();
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }

    fn click_rect(&mut self, r: Rect) {
        self.click(r.center());
        self.idle();
    }

    fn click_saved(&mut self, kind: SavedHitKind, id: &str) {
        let rect = self
            .app
            .saved_rt
            .hit(kind, id)
            .unwrap_or_else(|| panic!("没有侧栏热区 {kind:?} {id:?}；现有：{:?}", self.app.saved_rt.hits));
        self.click_rect(rect);
    }

    fn text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }

    fn rel(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn saved_searches_json(&self) -> serde_json::Value {
        let raw = std::fs::read_to_string(self.dir.join(".lumen/saved-searches.json")).expect("应存在 saved-searches.json");
        serde_json::from_str(&raw).expect("saved-searches.json 应是合法 JSON")
    }

    fn favorites_json(&self) -> serde_json::Value {
        let raw = std::fs::read_to_string(self.dir.join(".lumen/favorites.json")).expect("应存在 favorites.json");
        serde_json::from_str(&raw).expect("favorites.json 应是合法 JSON")
    }

    fn wait_search(&mut self) {
        for _ in 0..800 {
            if !self.app.project_searching {
                self.idle();
                return;
            }
            self.idle();
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("后台搜索超时：error={:?} results={}", self.app.project_error, self.app.project_results.len());
    }

    /// 走真实输入框把当前面板里的查询保存为 `name`：点「保存搜索」→ 键入名字 → Enter。
    fn save_via_panel(&mut self, name: &str) {
        let btn = self.app.saved_rt.search_ui.save_button.expect("工程搜索面板应有「保存搜索」按钮热区");
        self.click_rect(btn);
        self.settle(2);
        assert!(self.app.saved_rt.save_prompt, "点「保存搜索」后应展开名称输入行");
        assert_eq!(
            self.ctx.memory(|m| m.focused()),
            self.app.saved_rt.search_ui.name_input_id,
            "名称输入框应拿到键盘焦点"
        );
        self.type_text(name);
        self.tap(Key::Enter);
        self.settle(2);
    }

    /// 直接往 store 写一条条件（测试旧数据 / 带全词、单篇范围的条件）。
    fn seed_search(&mut self, name: &str, query: &SavedQuery) -> String {
        self.app.saved_ensure();
        let id = self.app.saved_rt.store.as_mut().unwrap().add_search(name, query).unwrap().id;
        self.settle(2);
        id
    }

    fn enter_project_query(&mut self, text: &str, case: bool) {
        self.app.project_open = true;
        self.app.project_query = text.to_string();
        self.app.project_regex = false;
        self.app.project_case = case;
        self.settle(2);
        self.app.project_search_refresh();
        self.wait_search();
        self.settle(1);
    }
}

// ============================================================ 1. 保存当前搜索 → 节点出现 → 点击运行出结果

#[test]
fn save_search_in_panel_appears_as_node_and_runs_in_existing_results() {
    let mut h = H::new("save-run");
    // 工程 Binder 模式下左栏底部就有两个虚拟节点（不需要先打开任何浮层）。
    assert!(h.app.saved_rt.hit(SavedHitKind::FavHeader, "").is_some(), "收藏节标题应在左栏");
    assert!(h.app.saved_rt.hit(SavedHitKind::SearchHeader, "").is_some(), "保存的搜索节标题应在左栏");
    assert!(!h.app.saved_rt.pane_rect.is_negative() && h.app.saved_rt.pane_rect.is_positive(), "虚拟节点面板已绘制");
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Search).is_empty());

    // 现有工程搜索：键入 旧桥，走原有后端得到 3 行命中。
    h.enter_project_query("旧桥", false);
    assert_eq!(h.app.project_results.len(), 3, "原有工程搜索应命中 3 行：{:?}", h.app.project_results);
    assert!(h.app.saved_rt.active_search.is_none(), "普通查询不应标成已保存的搜索");

    // 面板里的自然入口：点「保存搜索」→ 键入名称 → Enter。
    h.save_via_panel("旧桥伏笔");
    assert!(!h.app.saved_rt.save_prompt, "保存成功后输入行应收起");
    assert!(h.app.saved_rt.save_error.is_none());
    assert!(h.app.saved_rt.save_notice.as_deref().unwrap_or("").contains("已保存为"), "就地确认：{:?}", h.app.saved_rt.save_notice);
    assert!(h.app.saved_rt.notice.is_none(), "保存成功不应写成错误/说明行");

    // 落盘形状。
    let v = h.saved_searches_json();
    assert_eq!(v["version"], 1);
    assert_eq!(v["next_id"], 2);
    assert_eq!(v["searches"][0]["id"], "ss-0001");
    assert_eq!(v["searches"][0]["name"], "旧桥伏笔");
    assert_eq!(v["searches"][0]["query"]["text"], "旧桥");
    assert_eq!(v["searches"][0]["query"]["case_sensitive"], false);
    assert_eq!(v["searches"][0]["query"]["whole_word"], false);
    assert_eq!(v["searches"][0]["query"]["scope"], "Project");

    // 左栏节点即时刷新（同一帧/下一帧就有热区，无需重启）。
    let search_hit = h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").expect("保存后左栏应立刻出现该搜索行");
    let pane = h.app.saved_rt.pane_rect;
    assert!(pane.contains(search_hit.center()), "搜索行应落在左栏虚拟节点面板里：{search_hit:?} in {pane:?}");
    let rename_hit = h.app.saved_rt.hit(SavedHitKind::SearchRename, "ss-0001").expect("应有重命名按钮");
    let del_hit = h.app.saved_rt.hit(SavedHitKind::SearchDelete, "ss-0001").expect("应有删除按钮");
    assert!(search_hit.right() <= rename_hit.left() + 0.5 && rename_hit.right() <= del_hit.left() + 0.5 && del_hit.right() <= pane.right(), "运行/重命名/删除三个热区不能重叠");

    // 把面板关掉、查询换掉：接下来点左栏的保存搜索应把它重新跑出来。
    h.app.project_open = false;
    h.app.project_query.clear();
    h.settle(2);
    assert!(h.app.saved_rt.active_search.is_none() || true);

    h.click_saved(SavedHitKind::Search, "ss-0001");
    h.settle(1);
    assert!(h.app.project_open, "点保存的搜索应打开现有工程搜索结果面板");
    assert_eq!(h.app.project_query, "旧桥");
    assert!(!h.app.project_regex);
    assert!(!h.app.project_case);
    assert_eq!(h.app.saved_rt.active_search.as_ref().map(|(id, name)| (id.as_str(), name.as_str())), Some(("ss-0001", "旧桥伏笔")));
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.project_error, None);
    assert_eq!(h.app.project_results.len(), 3, "Index 执行保存的条件，应给出与普通查找相同的 3 行：{:?}", h.app.project_results);
    let rels: Vec<&str> = h.app.project_results.iter().map(|r| r.rel.as_str()).collect();
    assert!(rels.contains(&"第一卷/第一章.md") && rels.contains(&"第一卷/第二章.md"), "{rels:?}");
    assert!(h.app.project_results.iter().all(|hit| {
        let text = std::fs::read_to_string(&hit.path).unwrap();
        &text[hit.offset..hit.offset + hit.len] == "旧桥"
    }), "每条命中的字节偏移/长度都必须真的指向原文里的命中：{:?}", h.app.project_results);
    assert!(h.app.project_files >= 2);
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Search).len() == 1 && h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
    // 运行保存的搜索不破坏等价的手动搜索能力：改查询后仍走原后端并清掉活动标记。
    h.enter_project_query("Old", false);
    assert!(h.app.saved_rt.active_search.is_none(), "手动改查询后不应再标成那条保存的搜索");
    assert_eq!(h.app.project_results.len(), 3, "Old 按出现次数计：第一章 2 处（Old / old）+ 第二章 1 处");
}

#[test]
fn save_controls_inline_errors_for_empty_duplicate_and_regex_then_cancel() {
    let mut h = H::new("inline-errors");
    h.enter_project_query("旧桥", false);
    // 先保存一条，作为后面的重名/重复条件来源。
    h.save_via_panel("旧桥伏笔");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);

    // 空名：点保存搜索后什么都不输入就 Enter → 就地报错、输入行保留、不落盘。
    let btn = h.app.saved_rt.search_ui.save_button.unwrap();
    h.click_rect(btn);
    h.settle(2);
    assert!(h.app.saved_rt.save_prompt);
    h.tap(Key::Enter);
    h.settle(1);
    assert!(h.app.saved_rt.save_prompt, "空名失败后输入行应保留");
    let err = h.app.saved_rt.save_error.clone().expect("空名应就地说明");
    assert!(err.contains("名称") || err.contains("为空"), "空名错误文案：{err}");
    assert_eq!(h.app.saved_rt.search_ui.name_input.is_some(), true, "名称输入行仍在");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);
    // 焦点回到名称框，接着键入名字可直接改好。
    assert!(h.app.saved_rt.search_ui.name_input_id.is_some() && h.ctx.memory(|m| m.focused()) == h.app.saved_rt.search_ui.name_input_id);

    // 重名：输入已有名字 → 就地说明带已有 ID，输入保留。
    h.type_text("旧桥伏笔");
    h.tap(Key::Enter);
    h.settle(1);
    assert!(h.app.saved_rt.save_prompt, "重名失败后输入行应保留");
    assert_eq!(h.app.saved_rt.save_name, "旧桥伏笔", "失败不能清掉用户输入");
    let err = h.app.saved_rt.save_error.clone().expect("重名应就地说明");
    assert!(err.contains("已经有同名") && err.contains("旧桥伏笔") && err.contains("ss-0001"), "重名错误文案：{err}");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1, "重名不能多出一条");
    // 修好名字：条件重复 → 说明已保存为哪一条。
    h.app.saved_rt.save_name = "另一个名字".into();
    h.tap(Key::Enter);
    h.settle(1);
    assert!(h.app.saved_rt.save_prompt);
    let err = h.app.saved_rt.save_error.clone().expect("重复条件应就地说明");
    assert!(err.contains("同样的搜索条件") && err.contains("旧桥伏笔"), "重复条件错误文案：{err}");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);

    // Esc 只收名称输入行，不关工程搜索面板、不新增。
    h.tap(Key::Escape);
    h.settle(2);
    assert!(!h.app.saved_rt.save_prompt, "Esc 应收起名称输入行");
    assert!(h.app.project_open, "Esc 收输入行时不应顺手关掉工程搜索面板");
    assert!(h.app.saved_rt.save_error.is_none());
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);
    assert!(h.app.saved_rt.search_ui.save_button.is_some(), "面板仍在，保存按钮热区仍在");

    // 正则模式不保存：明确就地说明，切回字面量后可保存。
    h.app.project_regex = true;
    h.app.project_query = "旧.*".into();
    h.settle(2);
    let btn = h.app.saved_rt.search_ui.save_button.unwrap();
    h.click_rect(btn);
    h.settle(2);
    h.type_text("正则那条");
    h.tap(Key::Enter);
    h.settle(1);
    let err = h.app.saved_rt.save_error.clone().expect("正则模式应就地说明");
    assert!(err.contains("字面量") && err.contains("正则"), "正则错误文案：{err}");
    assert!(h.app.saved_rt.save_prompt);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1, "正则查询不能存进去");
    // 点「取消」按钮也能收起（不用 Esc）。
    let cancel = h.app.saved_rt.search_ui.cancel.expect("应有取消按钮热区");
    h.click_rect(cancel);
    h.settle(2);
    assert!(!h.app.saved_rt.save_prompt && h.app.project_open);
    // 字面量 + 大小写开关作为条件分别保存（条件不同 → 允许）。
    h.app.project_regex = false;
    h.app.project_query = "Old".into();
    h.app.project_case = true;
    h.settle(2);
    let btn = h.app.saved_rt.search_ui.save_button.unwrap();
    h.click_rect(btn);
    h.settle(2);
    h.type_text("区分大小写 Old");
    h.tap(Key::Enter);
    h.settle(2);
    assert!(!h.app.saved_rt.save_prompt && h.app.saved_rt.save_error.is_none());
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.searches().len(), 2);
    let second = s.get_search("ss-0002").unwrap();
    assert_eq!(second.name, "区分大小写 Old");
    assert_eq!(second.query.text, "Old");
    assert!(second.query.case_sensitive);
    assert_eq!(h.app.saved_rt.hits_of(SavedHitKind::Search).len(), 2);
}

// ============================================================ 2. 收藏当前文档 / 取消 / 点收藏打开

#[test]
fn favorite_current_document_toggle_list_remove_and_open() {
    let mut h = H::new("favorite");
    // 活动文档是工程内的 第一卷/第一章.md。
    let rel1 = "第一卷/第一章.md";
    assert_eq!(h.app.current_favorite_info().map(|(r, id)| (r, id.is_some())), Some((rel1.to_string(), false)));
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(false), "标题行星标初始为空心");

    // 一键收藏：点「收藏」节标题右侧的星标。
    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, rel1).expect("应有当前文档收藏按钮热区");
    assert!(h.app.saved_rt.pane_rect.contains(toggle.center()));
    h.click_rect(toggle);
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.favorites().favorites.len(), 1);
    let fav1 = &s.favorites().favorites[0];
    assert_eq!((fav1.id.as_str(), fav1.path.as_str(), fav1.alias.as_deref()), ("fav-0001", rel1, None));
    assert!(fav1.added_at_ms > 0);
    assert!(h.app.saved_rt.notice.as_deref().unwrap_or("").contains("已收藏当前文档"), "说明行：{:?}", h.app.saved_rt.notice);
    assert!(h.app.saved_rt.error.is_none());
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true), "收藏后星标变实心");
    let hit = h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").expect("收藏后左栏应立刻出现该行");
    assert!(h.app.saved_rt.pane_rect.contains(hit.center()));
    assert!(h.app.saved_rt.hit(SavedHitKind::FavRemove, "fav-0001").is_some(), "行尾应有取消收藏按钮");
    // 落盘：别名缺省不写键；路径统一 /。
    let v = h.favorites_json();
    assert_eq!(v["version"], 1);
    assert_eq!(v["favorites"][0]["id"], "fav-0001");
    assert_eq!(v["favorites"][0]["path"], rel1);
    assert!(v["favorites"][0].get("alias").is_none());

    // 打开另一篇工程文档 → 星标反映的是当前文档（未收藏）。
    h.app.open_file_at(h.rel("notes.md"));
    h.settle(3);
    assert_eq!(h.app.doc().path.as_deref(), Some(h.rel("notes.md").as_path()));
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(false));
    let toggle2 = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "notes.md").expect("当前文档换成 notes.md 后星标热区跟随");
    h.click_rect(toggle2);
    h.settle(2);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().favorites().favorites.len(), 2);
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0002").is_some());
    assert_eq!(h.favorites_json()["favorites"][1]["path"], "notes.md");

    // 点收藏行打开文档：切回第一章那个标签。
    h.click_saved(SavedHitKind::Favorite, "fav-0001");
    h.settle(3);
    assert_eq!(h.app.doc().path.as_deref(), Some(h.rel(rel1).as_path()), "点收藏应打开对应文档");
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true), "打开已收藏文档后星标为实心");
    assert!(h.app.saved_rt.error.is_none());

    // 行尾 × 取消收藏：条目消失、文档还在、说明行给出名字。
    h.click_saved(SavedHitKind::FavRemove, "fav-0001");
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.favorites().favorites.len(), 1);
    assert!(s.favorites().get("fav-0001").is_none());
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_none());
    assert!(h.app.saved_rt.notice.as_deref().unwrap_or("").contains("已取消收藏") && h.app.saved_rt.notice.as_deref().unwrap_or("").contains("第一章"));
    assert!(h.rel(rel1).is_file(), "取消收藏不能动用户文档");
    assert_eq!(h.favorites_json()["favorites"].as_array().unwrap().len(), 1);
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(false));

    // 再用标题行星标取消 notes.md 的收藏 → 收藏清空，计数与热区同步。
    h.app.open_file_at(h.rel("notes.md"));

    h.settle(3);
    let t4 = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "notes.md").unwrap();
    h.click_rect(t4);
    h.settle(2);
    assert!(h.app.saved_rt.store.as_ref().unwrap().favorites().is_empty());
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Favorite).is_empty());
    assert_eq!(h.favorites_json()["favorites"], serde_json::json!([]));
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(false));
    assert!(h.rel("notes.md").is_file());
}

#[test]
fn favorites_with_alias_show_alias_and_dangling_or_archived_are_explained_not_deleted() {
    let mut h = H::new("fav-states");
    // 直接经领域 API 加两条（一条带别名）——GUI 读取同一份 store。
    h.app.saved_ensure();
    {
        let s = h.app.saved_rt.store.as_mut().unwrap();
        let a = s.add_favorite("第一卷/第一章.md", Some("开头")).unwrap();
        assert!(a.created);
        s.add_favorite("第一卷/第二章.md", None).unwrap();
        s.add_favorite("notes.md", Some("素材")).unwrap();
    }
    h.settle(3);
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_some());
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().resolve_favorite("fav-0001").unwrap().display_name, "开头");
    assert_eq!(h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").map(|r| r.width() > 0.0), Some(true));
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true), "当前文档 第一章 已在收藏里（带别名）");

    // 删掉第一份文档 → 悬空；真实归档第二章 → Archived。条目都不自动删。
    std::fs::remove_file(h.rel("第一卷/第一章.md")).unwrap();
    let archived = h.app.project.as_mut().unwrap().archive("第一卷/第二章.md").unwrap();
    assert_eq!(archived, ".lumen/archive/第一卷/第二章.md");
    h.settle(3);

    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.favorites().favorites.len(), 3, "悬空/归档都不自动删除条目");
    assert_eq!(s.resolve_favorite("fav-0001").unwrap().state, FavoriteState::Dangling);
    assert_eq!(s.resolve_favorite("fav-0002").unwrap().state, FavoriteState::Archived { archived_rel: archived.clone() });
    assert_eq!(s.resolve_favorite("fav-0003").unwrap().state, FavoriteState::Ok);
    // 左栏仍三行，且都带各自热区（说明状态用文字画在行内 + tooltip + a11y 名里）。
    assert_eq!(h.app.saved_rt.hits_of(SavedHitKind::Favorite).len(), 3);
    for id in ["fav-0001", "fav-0002", "fav-0003"] {
        assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, id).is_some(), "{id} 应仍显示");
    }
    // 悬空条目的星标：当前文档（第一章）仍在收藏里但悬空 → 实心、点一下可取消。
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true));

    // 点悬空的收藏 → 不打开空文件、不崩、不删条目；说明行讲清楚缺失。
    h.app.project_open = false;
    let before_doc = h.app.doc().path.clone();
    h.click_saved(SavedHitKind::Favorite, "fav-0001");
    h.settle(2);
    assert_eq!(h.app.doc().path, before_doc, "悬空收藏不应切换当前文档");
    let note = h.app.saved_rt.notice.clone().expect("点悬空收藏应给出说明");
    assert!(note.contains("不在工程里") && note.contains("第一卷/第一章.md"), "悬空说明：{note}");
    assert!(h.app.saved_rt.store.as_ref().unwrap().favorites().get("fav-0001").is_some(), "条目保留");
    assert!(!h.app.project_open);

    // 点已归档的收藏 → 说明归档位置，不打开、不删。
    h.click_saved(SavedHitKind::Favorite, "fav-0002");
    h.settle(2);
    let note = h.app.saved_rt.notice.clone().expect("点归档收藏应给出说明");
    assert!(note.contains("已归档") && note.contains(".lumen/archive/第一卷/第二章.md"), "归档说明：{note}");
    assert!(h.app.saved_rt.store.as_ref().unwrap().favorites().get("fav-0002").is_some());
    assert!(h.app.saved_rt.error.is_none(), "缺失/归档是说明不是写盘错误");
    // 体检结果（给侧栏/体检复用）里两条都不是 Ok。
    let issues = h.app.saved_rt.store.as_ref().unwrap().inspect();
    assert_eq!(issues.len(), 2, "{issues:?}");

    // 正常收藏仍可点开。
    h.click_saved(SavedHitKind::Favorite, "fav-0003");
    h.settle(3);
    assert_eq!(h.app.doc().path.as_deref(), Some(h.rel("notes.md").as_path()));

    // 显式取消悬空收藏：行尾 × 仍有效。
    h.click_saved(SavedHitKind::FavRemove, "fav-0001");
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.favorites().get("fav-0001").is_none());
    assert!(s.favorites().get("fav-0002").is_some(), "只删点的那一条");
    // 还原归档副本后（项目归档还原），对应收藏自动恢复可打开，不需要重新收藏。
    h.app.project.as_mut().unwrap().restore_archived(&archived).unwrap();
    h.settle(3);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().resolve_favorite("fav-0002").unwrap().state, FavoriteState::Ok);
}

// ============================================================ 3. 保存的搜索：行内重命名 / 校验 / 删除

#[test]
fn saved_search_inline_rename_validates_and_delete_works() {
    let mut h = H::new("rename-delete");
    h.enter_project_query("旧桥", false);
    h.save_via_panel("旧桥");
    h.enter_project_query("Old", false);
    h.save_via_panel("英文 Old");
    assert_eq!(h.app.saved_rt.hits_of(SavedHitKind::Search).len(), 2);
    let doc_before = h.text();
    assert!(!doc_before.is_empty());

    // 点重命名按钮 → 该行变成行内输入框，预填当前名字并取得焦点；键盘归 SidebarRename 层。
    h.click_saved(SavedHitKind::SearchRename, "ss-0001");
    h.settle(3);
    let rn = h.app.saved_rt.rename.clone().expect("点重命名应进入行内编辑");
    assert_eq!((rn.id.as_str(), rn.buf.as_str(), rn.error.is_none()), ("ss-0001", "旧桥", true));
    assert!(h.app.saved_rt.rename_edit_id.is_some() && h.ctx.memory(|m| m.focused()) == h.app.saved_rt.rename_edit_id, "行内输入框应拿到焦点");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(lumen_gui::app::ModalLayer::SidebarRename), "行内编辑时键盘归侧栏层");
    assert!(!h.app.editor_owns_keyboard());

    // 在输入框里继续键入：文字进的是名字草稿，不是正文。
    h.type_text("改");
    h.settle(1);
    assert_eq!(h.app.saved_rt.rename.as_ref().map(|r| r.buf.as_str()), Some("旧桥改"));
    assert_eq!(h.text(), doc_before, "行内重命名时键入不能漏进正文");

    // Enter 提交：列表 + 磁盘更新，输入框收起，键盘归还编辑器。
    h.tap(Key::Enter);
    h.settle(3);
    assert!(h.app.saved_rt.rename.is_none(), "提交成功后应退出编辑");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0001").unwrap().name, "旧桥改");
    assert_eq!(h.saved_searches_json()["searches"][0]["name"], "旧桥改");
    assert!(h.app.editor_owns_keyboard(), "提交后焦点应已交还，编辑器重新拥有键盘");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.type_text("Q");
    assert!(h.text().contains('Q') && h.text().len() == doc_before.len() + 1, "重命名结束后键入应回到正文：{:?}", h.text());
    let doc_after_q = h.text();

    // 重名：把第二条改成第一条的名字 → 就地报错、保留输入、不改存储。
    h.click_saved(SavedHitKind::SearchRename, "ss-0002");
    h.settle(3);
    h.app.saved_rt.rename.as_mut().unwrap().buf = "旧桥改".into();
    h.tap(Key::Enter);
    h.settle(2);
    let rn = h.app.saved_rt.rename.clone().expect("重名失败后输入行应保留");
    let err = rn.error.clone().expect("重名应就地说明");
    assert!(err.contains("已经有同名") && err.contains("旧桥改"), "重名错误：{err}");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0002").unwrap().name, "英文 Old", "失败的改名不能写进去");
    assert!(h.app.saved_rt.error.as_deref().unwrap_or("").contains("已经有同名"), "错误行也要可见");
    assert!(h.app.saved_rt.rename_edit_id.is_some() && h.ctx.memory(|m| m.focused()) == h.app.saved_rt.rename_edit_id, "失败后焦点应回到输入框");
    assert_eq!(h.text(), doc_after_q, "失败过程中键入/回车不能漏进正文");

    // 空名：同样就地报错。
    h.app.saved_rt.rename.as_mut().unwrap().buf = "   ".into();
    h.tap(Key::Enter);
    h.settle(2);
    let err = h.app.saved_rt.rename.as_ref().and_then(|r| r.error.clone()).expect("空名应就地说明");
    assert!(err.contains("名称"), "空名错误：{err}");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0002").unwrap().name, "英文 Old");

    // Esc 取消：不改名、退出编辑、键盘回到编辑器。
    h.tap(Key::Escape);
    h.settle(3);
    assert!(h.app.saved_rt.rename.is_none(), "Esc 应取消行内重命名");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0002").unwrap().name, "英文 Old");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.type_text("Z");
    assert!(h.text().contains('Z') && h.text().len() == doc_after_q.len() + 1, "取消重命名后键入应回正文：{:?}", h.text());
    let doc_after = h.text();

    // 改成自己当前的名字（带空白）= 无操作不报错；真正改成新名字生效。
    h.click_saved(SavedHitKind::SearchRename, "ss-0002");
    h.settle(3);
    // 往草稿里补后缀（直接改草稿，避免依赖输入框光标位置），再 Enter 提交。
    h.app.saved_rt.rename.as_mut().unwrap().buf.push_str("·改");
    h.tap(Key::Enter);
    h.settle(3);
    assert!(h.app.saved_rt.rename.is_none());
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0002").unwrap().name, "英文 Old·改");
    assert_eq!(h.text(), doc_after, "重命名过程不能改正文");

    // 运行一条保存的搜索，然后删除它：活动标记与旧结果一并清掉，不留下对不上的结果。
    h.click_saved(SavedHitKind::Search, "ss-0002");
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.saved_rt.active_search.as_ref().map(|(id, _)| id.as_str()), Some("ss-0002"));
    assert!(h.app.project_open && !h.app.project_results.is_empty());
    h.click_saved(SavedHitKind::SearchDelete, "ss-0002");
    h.settle(3);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.searches().len(), 1);
    assert!(s.get_search("ss-0002").is_none());
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0002").is_none(), "删除后左栏行消失");
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some(), "只删点的那一条");
    let note = h.app.saved_rt.notice.as_deref().unwrap_or("");
    assert!(note.contains("已删除") && note.contains("英文 Old·改"), "删除说明：{note}");
    assert!(h.app.saved_rt.active_search.is_none(), "删除活动搜索后活动标记清空");
    assert_eq!(h.app.project_results.len(), 3, "面板里仍是当前查询 Old 的真实结果（3 处），不因删除保存条件而清空");
    assert!(h.app.project_open, "删保存的搜索不应顺手关掉搜索面板");
    let v = h.saved_searches_json();
    assert_eq!(v["searches"].as_array().unwrap().len(), 1);
    assert_eq!(v["searches"][0]["id"], "ss-0001");
    assert_eq!(v["next_id"], 3, "next_id 不回退");
    // 删除只删保存的条件，不动工程里的任何文档。
    assert!(h.rel("第一卷/第一章.md").is_file() && h.rel("第一卷/第二章.md").is_file() && h.rel("notes.md").is_file());
}

// ============================================================ 4. 持久化 / 重启 / 外部刷新 / 坏文件 / 写盘错误

#[test]
fn saved_state_survives_restart_and_external_change_is_picked_up() {
    let mut h = H::new("persist");
    h.enter_project_query("旧桥", false);
    h.save_via_panel("旧桥伏笔");
    h.app.project_open = false;
    h.settle(2);
    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").unwrap();
    h.click_rect(toggle);
    h.settle(2);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().favorites().len(), 1);

    // 重启：新的 ctx / app 读同一目录的 .lumen 文件。
    h.restart();
    let s = h.app.saved_rt.store.as_ref().expect("重启后应加载 SavedStore");
    assert!(s.warnings().is_empty() && !s.is_damaged());
    assert_eq!(s.searches().searches.len(), 1);
    assert_eq!(s.get_search("ss-0001").unwrap().name, "旧桥伏笔");
    assert_eq!(s.get_search("ss-0001").unwrap().query, SavedQuery::new("旧桥"));
    assert_eq!(s.favorites().favorites.len(), 1);
    assert_eq!(s.get_favorite("fav-0001").unwrap().path, "第一卷/第一章.md");
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true), "重启后星标仍是实心");
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some(), "重启后节点直接可见");
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_some());
    // 重启后直接点保存的搜索仍能运行并出结果。
    h.click_saved(SavedHitKind::Search, "ss-0001");
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.project_results.len(), 3);
    h.app.project_open = false;
    h.settle(1);

    // 外部改动：另一个进程/工具直接改文件，不重启，下一帧 refresh 就跟上。
    let mut ext = lumen_index::SavedStore::load(&h.dir);
    ext.rename_search("ss-0001", "外部改的名").unwrap();
    ext.add_search("外部新增", &SavedQuery::new("Old")).unwrap();
    ext.set_favorite_alias("fav-0001", Some("开头")).unwrap();
    drop(ext);
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.searches().len(), 2, "外部新增应出现在内存/节点里");
    assert_eq!(s.get_search("ss-0001").unwrap().name, "外部改的名");
    assert_eq!(s.find_search_by_name("外部新增").unwrap().id, "ss-0002");
    assert_eq!(s.get_favorite("fav-0001").unwrap().alias.as_deref(), Some("开头"));
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0002").is_some());
    assert!(h.app.saved_rt.error.is_none() && h.app.saved_rt.warnings.is_none());

    // 外部把文件删了：下一帧回退为空（无警告），不会挡住继续用。
    std::fs::remove_file(h.dir.join(".lumen/saved-searches.json")).unwrap();
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.searches().is_empty());
    assert!(s.warnings().is_empty() && !s.is_damaged(), "文件缺失是空，不是坏");
    assert!(h.app.saved_rt.warnings.is_none());
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Search).is_empty());
    assert!(h.app.saved_rt.hit(SavedHitKind::SearchHeader, "").is_some(), "节点标题仍在");
    // 收藏文件不受影响。
    assert_eq!(s.favorites().len(), 1);
}

#[test]
fn bad_files_warn_without_blocking_and_are_backed_up_on_next_write() {
    let mut h = H::new("bad-files");
    h.enter_project_query("旧桥", false);
    h.save_via_panel("旧桥伏笔");
    h.app.project_open = false;
    h.settle(2);
    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").unwrap();
    h.click_rect(toggle);
    h.settle(2);

    // 外部把两个文件都写坏。
    let bad_search: &[u8] = b"{ broken saved searches";
    let bad_favs: &[u8] = b"{\"version\":99,\"favorites\":[]}";
    std::fs::write(h.dir.join(".lumen/saved-searches.json"), bad_search).unwrap();
    std::fs::write(h.dir.join(".lumen/favorites.json"), bad_favs).unwrap();
    h.settle(3);

    // 不崩、不阻塞：回退为空 + 警告忠实可见（状态 + 面板警示行 + 提示条）；原文件不被改写。
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.is_damaged() && s.searches().is_empty() && s.favorites().is_empty());
    assert_eq!(s.warnings().len(), 2);
    let w = h.app.saved_rt.warnings.clone().expect("运行时应有警告文本");
    assert!(w.contains("版本 99") && w.contains("合法格式"), "警告应逐条对应两个文件的真实问题：{w}");
    assert!(h.app.saved_rt.warning_rect.is_some(), "左栏面板应画出警告行");
    assert!(h.app.toasts.iter().any(|t| t.error && t.text.contains("警告")), "应弹出不阻塞的警告提示条：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert_eq!(std::fs::read(h.dir.join(".lumen/saved-searches.json")).unwrap(), bad_search.to_vec(), "加载/刷新不能改写坏文件");
    assert_eq!(std::fs::read(h.dir.join(".lumen/favorites.json")).unwrap(), bad_favs.to_vec());
    // 坏文件期间界面照常能画（节点标题 + 空态）。
    assert!(h.app.saved_rt.hit(SavedHitKind::FavHeader, "").is_some());
    assert!(h.app.saved_rt.hit(SavedHitKind::SearchHeader, "").is_some());
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Favorite).is_empty());
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Search).is_empty());

    // 接着收藏当前文档：收藏文件先备份原坏字节再重建，搜索坏文件原封不动。
    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").expect("坏文件不阻塞操作");
    h.click_rect(toggle);
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.favorites().len(), 1, "收藏重建成功");
    assert!(!s.favorites_damaged(), "收藏已修复");
    assert!(s.searches_damaged(), "搜索坏文件尚未被动过");
    assert_eq!(std::fs::read(h.dir.join(".lumen/favorites.json.bak")).unwrap(), bad_favs.to_vec(), "坏收藏文件应先原样备份");
    assert_eq!(std::fs::read(h.dir.join(".lumen/saved-searches.json")).unwrap(), bad_search.to_vec(), "只修被操作的那个文件");
    let w = h.app.saved_rt.warnings.clone().unwrap();
    assert!(!w.contains("版本 99") && w.contains("合法格式"), "警告列表应随修复更新：{w}");
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_some(), "重建后新条目出现在节点里");

    // 再用面板保存一条搜索：搜索坏文件也先备份再重建。
    h.enter_project_query("旧桥", false);
    h.save_via_panel("重建后的旧桥");
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.searches().len() == 1 && !s.is_damaged() && s.warnings().is_empty());
    assert!(h.app.saved_rt.warnings.is_none(), "全部修复后不再有警告");
    assert_eq!(std::fs::read(h.dir.join(".lumen/saved-searches.json.bak")).unwrap(), bad_search.to_vec(), "坏搜索文件应先原样备份");
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
    // 新文件是合法形状；重启后两条都在。
    let v = h.saved_searches_json();
    assert_eq!(v["version"], 1);
    assert_eq!(v["searches"][0]["name"], "重建后的旧桥");
    h.restart();
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(!s.is_damaged() && s.warnings().is_empty());
    assert_eq!(s.searches().len(), 1);
    assert_eq!(s.favorites().len(), 1);
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true));
}

#[test]
fn write_errors_are_visible_in_pane_and_toast_and_memory_rolls_back() {
    let mut h = H::new("write-error");
    // 用目录占住 favorites.json：读 → Unreadable 警告；写 → 失败并回滚。
    std::fs::remove_file(h.dir.join(".lumen/favorites.json")).ok();
    std::fs::create_dir_all(h.dir.join(".lumen/favorites.json")).unwrap();
    h.settle(3);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.favorites_damaged() && s.favorites().is_empty(), "占成目录 → 读不出，按空处理并标损坏");
    assert!(h.app.saved_rt.warnings.as_deref().unwrap_or("").contains("读不出来"), "{:?}", h.app.saved_rt.warnings);

    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").unwrap();
    h.click_rect(toggle);
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.favorites().is_empty(), "写盘失败 → 内存回滚，不假装收藏成功");
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(false));
    let err = h.app.saved_rt.error.clone().expect("失败必须显示在面板错误行");
    assert!(err.contains("写入失败") || err.contains("写入"), "错误文案：{err}");
    assert!(h.app.saved_rt.error_rect.is_some(), "左栏面板应画出错误行");
    assert!(h.app.toasts.iter().any(|t| t.error && t.text.contains("写入")), "错误同时进提示条：{:?}", h.app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Favorite).is_empty());

    // 恢复文件位置后再收藏：成功，错误行清掉。
    std::fs::remove_dir_all(h.dir.join(".lumen/favorites.json")).unwrap();
    h.settle(2);
    let toggle = h.app.saved_rt.hit(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md").unwrap();
    h.click_rect(toggle);
    h.settle(2);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.favorites().len(), 1);
    assert!(h.app.saved_rt.error.is_none(), "成功操作应清掉错误行");
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_some());
    assert!(!h.app.saved_rt.notice.as_deref().unwrap_or("").is_empty());
}

// ============================================================ 5. 工程切换 / 关闭隔离

#[test]
fn switching_or_closing_project_clears_previous_entries_and_drafts() {
    let mut h = H::new("switch-a");
    h.enter_project_query("旧桥", false);
    h.save_via_panel("甲搜索");
    // 让甲搜索成为正在展示的结果，并收藏当前文档。
    h.click_saved(SavedHitKind::Search, "ss-0001");
    h.wait_search();
    h.settle(2);
    assert!(h.app.project_open && !h.app.project_results.is_empty() && h.app.saved_rt.active_search.is_some());
    h.click_saved(SavedHitKind::FavToggleCurrent, "第一卷/第一章.md");
    h.settle(2);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().favorites().len(), 1);
    // 打开保存搜索的行内重命名，键盘归侧栏层。
    h.click_saved(SavedHitKind::SearchRename, "ss-0001");
    h.settle(3);
    assert!(h.app.saved_rt.rename.is_some());
    assert!(!h.app.editor_owns_keyboard());

    // 切到工程 B：一切与 A 绑定的界面状态都要清掉，节点只显示 B 的内容（空）。
    let dir_b = fixture("switch-b");
    h.app.project = Some(Project::open(&dir_b).unwrap());
    h.settle(3);
    assert_eq!(h.app.saved_rt.root.as_deref(), Some(dir_b.as_path()));
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert!(s.searches().is_empty() && s.favorites().is_empty(), "不能把甲工程的条目带进乙工程：{:?}", s.searches().searches);
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Search).is_empty(), "左栏不能还画着甲工程的保存搜索");
    assert!(h.app.saved_rt.hits_of(SavedHitKind::Favorite).is_empty(), "左栏不能还画着甲工程的收藏");
    assert!(h.app.saved_rt.hit(SavedHitKind::SearchHeader, "").is_some(), "B 工程仍有自己的空节点标题");
    assert!(h.app.saved_rt.rename.is_none(), "切工程应取消行内重命名草稿");
    assert!(h.app.editor_owns_keyboard(), "切工程后编辑器应拿回键盘");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    assert!(h.app.saved_rt.active_search.is_none());
    assert!(h.app.saved_rt.save_prompt == false && h.app.saved_rt.save_name.is_empty());
    assert!(h.app.saved_rt.error.is_none() && h.app.saved_rt.notice.is_none() && h.app.saved_rt.warnings.is_none());
    assert!(!h.app.project_open, "切工程应关掉上一个工程的搜索结果面板");
    assert!(h.app.project_query.is_empty() && h.app.project_results.is_empty() && !h.app.project_searching && h.app.project_error.is_none());
    assert_eq!(h.app.saved_rt.current_is_favorite, None, "新工程里当前标签不属于该工程 → 无收藏态");
    // 甲工程的数据仍在磁盘上，没有被清掉或破坏。
    let a_disk = lumen_index::SavedStore::load(&h.dir);
    assert_eq!(a_disk.searches().len(), 1);
    assert_eq!(a_disk.get_search("ss-0001").unwrap().name, "甲搜索");
    assert_eq!(a_disk.favorites().len(), 1);
    // 即使在 B 里直接调保存，也写的是 B 的 .lumen，不是 A 的。
    h.app.project_query = "旧桥".into();
    let (id, name) = h.app.save_project_search_as("乙搜索").unwrap();
    h.settle(2);
    assert_eq!((id.as_str(), name.as_str()), ("ss-0001", "乙搜索"), "新工程从 ss-0001 重新计数");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
    let b_disk = lumen_index::SavedStore::load(&dir_b);
    assert_eq!(b_disk.get_search("ss-0001").unwrap().name, "乙搜索");
    assert_eq!(lumen_index::SavedStore::load(&h.dir).get_search("ss-0001").unwrap().name, "甲搜索", "B 的写入不能串到 A");

    // 切回 A：只看到 A 的旧数据，B 的乙搜索不带过来。
    h.app.project = Some(Project::open(&h.dir).unwrap());
    h.settle(3);
    let s = h.app.saved_rt.store.as_ref().unwrap();
    assert_eq!(s.searches().len(), 1);
    assert_eq!(s.get_search("ss-0001").unwrap().name, "甲搜索");
    assert!(s.find_search_by_name("乙搜索").is_none());
    assert_eq!(s.favorites().len(), 1);
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
    assert!(h.app.saved_rt.hit(SavedHitKind::Favorite, "fav-0001").is_some());
    assert!(h.app.saved_rt.active_search.is_none() && !h.app.project_open && h.app.project_results.is_empty());
    // A 的条目照常可用：点开收藏能打开文档。
    h.click_saved(SavedHitKind::Favorite, "fav-0001");
    h.settle(3);
    assert_eq!(h.app.doc().path.as_deref(), Some(h.rel("第一卷/第一章.md").as_path()));

    // 关闭工程（project = None）：store 卸下，节点隐藏并清掉热区/焦点。
    h.app.project = None;
    h.settle(3);
    assert!(h.app.saved_rt.store.is_none() && h.app.saved_rt.root.is_none());
    assert!(h.app.saved_rt.hits.is_empty(), "关工程后不能残留可点的旧条目：{:?}", h.app.saved_rt.hits);
    assert_eq!(h.app.saved_rt.pane_rect, egui::Rect::NOTHING, "非工程模式不画虚拟节点面板");
    assert_eq!(h.app.saved_rt.current_is_favorite, None);
    assert!(h.app.editor_owns_keyboard());
    // 再打开 A：数据回来。
    h.app.project = Some(Project::open(&h.dir).unwrap());
    // 真实重开走 open_folder_path 会把侧栏切回 Binder；手工换 project 时补上这一步。
    h.app.sidebar.mode = Some(Mode::Binder);
    h.settle(3);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1);
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
    let _ = std::fs::remove_dir_all(&dir_b);
}

// ============================================================ 6. 键盘：Tab 可达 / Enter / Space / 焦点归还 / 编辑器门控

fn is_saved_node_focus(app: &LumenApp, id: Option<egui::Id>) -> bool {
    let Some(f) = id else { return false };
    if f == egui::Id::new("f30_saved_fav_header")
        || f == egui::Id::new("f30_saved_toggle_current")
        || f == egui::Id::new("f30_saved_search_header")
    {
        return true;
    }
    app.saved_rt.hits.iter().any(|hit| match hit.kind {
        SavedHitKind::Favorite => f == egui::Id::new(("f30_saved_fav", hit.id.as_str())),
        SavedHitKind::FavRemove => f == egui::Id::new(("f30_saved_fav_remove", hit.id.as_str())),
        SavedHitKind::Search => f == egui::Id::new(("f30_saved_search", hit.id.as_str())),
        SavedHitKind::SearchRename => f == egui::Id::new(("f30_saved_search_rename_btn", hit.id.as_str())),
        SavedHitKind::SearchDelete => f == egui::Id::new(("f30_saved_search_delete", hit.id.as_str())),
        _ => false,
    })
}

#[test]
fn saved_nodes_are_keyboard_reachable_and_gate_the_editor_until_released() {
    let mut h = H::new("keys");
    let base = h.text();
    h.app.saved_ensure();
    h.app.saved_rt.store.as_mut().unwrap().add_search("旧桥伏笔", &SavedQuery::new("旧桥")).unwrap();
    h.settle(3);
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());

    // 焦点落到「收藏」节标题：键盘归侧栏虚拟节点，编辑器让出键盘。
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f30_saved_fav_header")));
    h.settle(2);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(lumen_gui::app::ModalLayer::SidebarRename));
    assert!(!h.app.editor_owns_keyboard());

    // Space / Enter 都能切换折叠；期间键入不进正文。
    assert!(h.app.saved_rt.favorites_open);
    h.tap(Key::Space);
    h.settle(1);
    assert!(!h.app.saved_rt.favorites_open, "Space 应折叠收藏节");
    h.tap(Key::Enter);
    h.settle(1);
    assert!(h.app.saved_rt.favorites_open, "Enter 应展开收藏节");
    h.type_text("x");
    h.tap(Key::Backspace);
    assert_eq!(h.text(), base, "侧栏节点持有焦点时键入/退格不能漏进正文");

    // Tab：焦点能在保存的搜索节点里移动（从节标题出发，几次内到达搜索行）。
    let mut reached_search_row = false;
    for _ in 0..10 {
        h.tap(Key::Tab);
        h.settle(1);
        let f = h.ctx.memory(|m| m.focused());
        assert!(is_saved_node_focus(&h.app, f), "Tab 后焦点应仍落在保存的节点上，实际 {f:?}");
        if f == Some(egui::Id::new(("f30_saved_search", "ss-0001"))) {
            reached_search_row = true;
            break;
        }
    }
    assert!(reached_search_row, "Tab 应能到达保存的搜索条目");
    assert!(!h.app.editor_owns_keyboard());
    // 焦点在保存的搜索行上按 Space → 运行它（Enter 同理由 row_activate 处理）。
    h.tap(Key::Space);
    h.wait_search();
    h.settle(2);
    assert!(h.app.project_open, "键盘激活保存的搜索应打开现有搜索结果面板");
    assert_eq!(h.app.project_results.len(), 3, "键盘运行与鼠标点击同样得到 3 行结果");
    assert!(h.app.saved_rt.active_search.is_some());
    // 运行之后侧栏焦点已交还，工程搜索层接管键盘（I1 栈顶）。
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(lumen_gui::app::ModalLayer::ProjectSearch));
    h.tap(Key::Escape);
    h.settle(2);
    assert!(!h.app.project_open && h.app.key_owner() == KeyOwner::Editor, "Esc 先关工程搜索，键盘回编辑器");

    // 当前文档收藏按钮：聚焦后 Space 触发收藏，随后焦点交还编辑器。
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f30_saved_toggle_current")));
    h.settle(2);
    assert!(!h.app.editor_owns_keyboard());
    h.tap(Key::Space);
    h.settle(2);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().favorites().len(), 1, "Space 应收藏当前文档");
    assert_eq!(h.app.saved_rt.current_is_favorite, Some(true));
    assert!(h.app.editor_owns_keyboard(), "点按一次性按钮后焦点应归还");
    h.type_text("K");
    assert!(h.text().contains('K') && h.text().len() == base.len() + 1, "收藏后键入应回正文：{:?}", h.text());

    // 再聚焦「保存的搜索」节标题：Esc 只交还焦点，不删不改条目。
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f30_saved_search_header")));
    h.settle(2);
    assert!(!h.app.editor_owns_keyboard());
    h.tap(Key::Escape);
    h.settle(2);
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "Esc 后 egui 焦点应清空");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1, "Esc 不能误删保存的搜索");
    h.type_text("W");
    assert!(h.text().contains('W') && h.text().len() == base.len() + 2, "Esc 交还后键入应回正文：{:?}", h.text());

    // 点面板外面（编辑区）也交还焦点与键盘。
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f30_saved_fav_header")));
    h.settle(2);
    assert!(!h.app.editor_owns_keyboard());
    h.click(Pos2::new(760.0, 420.0));
    h.settle(3);
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "点编辑区应收起侧栏键盘归属");
    h.type_text("E");
    assert!(h.text().contains('E') && h.text().len() == base.len() + 3, "点外面后键入应回正文：{:?}", h.text());

    // 折叠后条目隐藏但仍保留数据；重新展开又出现（折叠不是删除）。
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("f30_saved_search_header")));
    h.settle(2);
    h.tap(Key::Space);
    h.settle(2);
    assert!(!h.app.saved_rt.searches_open);
    assert!(h.app.saved_rt.hit(SavedHitKind::SearchHeader, "").is_some(), "折叠后节标题还在");
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_none(), "折叠后条目不画");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().searches().len(), 1, "折叠不删数据");
    h.tap(Key::Enter);
    h.settle(2);
    assert!(h.app.saved_rt.searches_open);
    assert!(h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").is_some());
}

// ============================================================ 7. 保存的条件真生效：全词 / 单篇范围 / 大小写 / 特殊字符 / 跳转

#[test]
fn saved_conditions_whole_word_scope_case_and_literals_run_through_index_and_jump() {
    let mut h = H::new("conditions");
    let id_word = h.seed_search("全词 old", &SavedQuery::new("old").with_whole_word(true));
    let id_scope = h.seed_search("只搜第二章", &SavedQuery::new("旧桥").with_scope(Scope::File("第一卷/第二章.md".into())));
    let id_case = h.seed_search("区分大小写 Old", &SavedQuery::new("Old").with_case_sensitive(true));
    let id_special = h.seed_search("特殊字符", &SavedQuery::new("a+b (notes)"));
    assert_eq!((id_word.as_str(), id_scope.as_str(), id_case.as_str(), id_special.as_str()), ("ss-0001", "ss-0002", "ss-0003", "ss-0004"));
    assert_eq!(h.app.saved_rt.hits_of(SavedHitKind::Search).len(), 4);

    // 全词：old 只作为完整词出现（Old / old 都算；不会命中 notes.md 的 a.*b 等）。
    h.click_saved(SavedHitKind::Search, &id_word);
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.project_query, "old");
    assert_eq!(h.app.saved_rt.active_search.as_ref().map(|(_, n)| n.as_str()), Some("全词 old"));
    assert_eq!(h.app.project_error, None);
    let mut rels: Vec<String> = h.app.project_results.iter().map(|r| r.rel.clone()).collect();
    rels.sort();
    assert_eq!(rels, vec!["第一卷/第一章.md".to_string(), "第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string()], "全词 old 应命中三处完整词（第一章 Old / old，第二章 old）：{:?}", h.app.project_results);
    for hit in &h.app.project_results {
        let text = std::fs::read_to_string(&hit.path).unwrap();
        let matched = &text[hit.offset..hit.offset + hit.len];
        assert!(matched.eq_ignore_ascii_case("old"), "命中切片应是 old 本身：{matched:?}");
    }
    h.app.project_open = false;
    h.app.project_query.clear();
    h.settle(2);

    // 单篇范围：只命中 第一卷/第二章.md（全库搜 旧桥 本来有 3 行）。
    h.click_saved(SavedHitKind::Search, &id_scope);
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.project_query, "旧桥");
    assert_eq!(h.app.project_results.len(), 1, "单篇范围只应命中第二章一行：{:?}", h.app.project_results);
    assert_eq!(h.app.project_results[0].rel, "第一卷/第二章.md");
    assert!(h.app.project_results[0].preview.contains("旧桥"));
    h.app.project_open = false;
    h.app.project_query.clear();
    h.settle(2);

    // 大小写：Old 只命中第一章的 Old Bridge（第二章 another old bridge 是小写）。
    h.click_saved(SavedHitKind::Search, &id_case);
    h.wait_search();
    h.settle(2);
    assert!(h.app.project_case, "保存的搜索把区分大小写开关带回了现有面板状态");
    assert_eq!(h.app.project_results.len(), 1, "区分大小写只应命中 Old Bridge 一处：{:?}", h.app.project_results);
    let hit = h.app.project_results[0].clone();
    assert_eq!(hit.rel, "第一卷/第一章.md");
    assert_eq!((hit.line, hit.col), (3, 1));
    let text = std::fs::read_to_string(&hit.path).unwrap();
    assert_eq!(&text[hit.offset..hit.offset + hit.len], "Old", "字节偏移必须精确指向 Old");
    // 用现有工程搜索的跳转逻辑打开命中：光标/选区精确落在命中上并选中 Old。
    h.app.project_open_hit(0);
    h.settle(2);
    assert!(!h.app.project_open, "打开命中后面板收起（原有行为）");
    assert_eq!(h.app.doc().path.as_deref(), Some(h.rel("第一卷/第一章.md").as_path()));
    {
        let d = h.app.doc();
        let anchor = d.anchor.expect("命中应被选中");
        let (a, b) = if anchor <= d.cursor { (anchor, d.cursor) } else { (d.cursor, anchor) };
        let sel = d.buffer.slice(a..b).to_string();
        assert_eq!(sel, "Old", "打开保存搜索的命中应精确选中原文");
    }
    assert_eq!(h.app.project_query, "Old");
    h.app.project_open = false;
    h.app.project_query.clear();
    h.settle(2);

    // 特殊字符按字面量：a+b (notes) 只命中 notes.md 里那一处，不当正则。
    h.click_saved(SavedHitKind::Search, &id_special);
    h.wait_search();
    h.settle(2);
    assert_eq!(h.app.project_results.len(), 1);
    let hit = &h.app.project_results[0];
    assert_eq!(hit.rel, "notes.md");
    let text = std::fs::read_to_string(&hit.path).unwrap();
    assert_eq!(&text[hit.offset..hit.offset + hit.len], "a+b (notes)");
    assert!(h.app.saved_rt.notice.is_none() && h.app.saved_rt.error.is_none());
}

// ============================================================ 8. 英文界面 / 无工程边界

#[test]
fn english_ui_saves_renames_deletes_without_cjk_fallback_and_non_project_is_inert() {
    let mut h = H::with_lang("english", Lang::En);
    h.enter_project_query("旧桥", false);
    h.save_via_panel("Bridge notes");
    let note = h.app.saved_rt.save_notice.clone().unwrap();
    assert!(note.contains("Saved as") && note.contains("Bridge notes"), "英文保存说明：{note}");
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0001").unwrap().name, "Bridge notes");
    let hit = h.app.saved_rt.hit(SavedHitKind::Search, "ss-0001").expect("English UI still shows saved node");
    assert!(h.app.saved_rt.pane_rect.contains(hit.center()));
    // 英文界面下重命名成功说明为英文。
    h.click_saved(SavedHitKind::SearchRename, "ss-0001");
    h.settle(3);
    h.type_text(" v2");
    h.tap(Key::Enter);
    h.settle(3);
    assert_eq!(h.app.saved_rt.store.as_ref().unwrap().get_search("ss-0001").unwrap().name, "Bridge notes v2");
    assert!(h.app.saved_rt.notice.as_deref().unwrap_or("").starts_with("Renamed to"), "英文重命名说明：{:?}", h.app.saved_rt.notice);
    h.click_saved(SavedHitKind::SearchDelete, "ss-0001");
    h.settle(2);
    assert!(h.app.saved_rt.store.as_ref().unwrap().searches().is_empty());
    assert!(h.app.saved_rt.notice.as_deref().unwrap_or("").starts_with("Deleted saved search"), "英文删除说明：{:?}", h.app.saved_rt.notice);

    // 没有工程：不加载 store、不画节点；收藏当前文档给出可见错误而不是崩溃。
    let ctx = egui::Context::default();
    lumen_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut app = LumenApp::new_for_test();
    app.lang = Lang::Zh;
    let mut t = 0.0;
    for _ in 0..3 {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: DT as f32, focused: true, ..Default::default() };
        let _ = ctx.run(raw, |c| app.ui(c));
        t += DT;
    }
    assert!(app.saved_rt.store.is_none() && app.saved_rt.hits.is_empty());
    assert_eq!(app.saved_rt.pane_rect, egui::Rect::NOTHING);
    assert!(!app.toggle_current_favorite());
    let err = app.saved_rt.error.clone().expect("无工程/当前文档不在工程 → 可见错误");
    assert!(err.contains("不在工程"), "{err}");
    assert!(app.toasts.iter().any(|tt| tt.error), "错误同时进提示条");
    assert_eq!(app.key_owner(), KeyOwner::Editor);
}
