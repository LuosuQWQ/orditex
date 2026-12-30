//! 批 D 验收：kit 字体下拉、新建工程冲突两选项、菜单精简、品牌去点、原生标题栏移动、动画补齐。

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
const DOC: &str = "# Draft\n\nbody\n";

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }
fn root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("product-batch1-{}", std::process::id())).join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct H { ctx: egui::Context, app: OrditexApp, t: f64, mods: Modifiers }
impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let app = OrditexApp::new_for_test();
        let mut h = Self { ctx, app, t: 0.0, mods: Modifiers::NONE };
        h.idle();
        h.idle();
        h
    }
    fn new_editing() -> Self {
        let mut h = Self::new();
        {
            let d = h.app.doc_mut();
            d.show_welcome = false;
            d.title = "Draft.md".into();
            d.buffer = DocBuffer::from_text(DOC.to_string());
        }
        h.settle(2);
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: self.mods, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn button(&self, p: Pos2, pressed: bool) -> Event { Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE } }
    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![self.button(p, true)]);
        let out = self.frame(vec![self.button(p, false)]);
        self.settle(2);
        out
    }
    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event { Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods } }
    fn tap(&mut self, key: Key) { let _ = self.frame(vec![self.key_ev(key, true, Modifiers::NONE), self.key_ev(key, false, Modifiers::NONE)]); self.settle(2); }
    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let _ = self.frame(vec![self.key_ev(key, true, mods)]);
        let _ = self.frame(vec![self.key_ev(key, false, mods)]);
        self.mods = Modifiers::NONE;
        self.settle(2);
    }
    fn type_text(&mut self, s: &str) { let _ = self.frame(vec![Event::Text(s.to_string())]); self.settle(2); }
    fn doc_text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => { let r = Rect::from_min_size(t.pos, t.galley.size()); if r.intersects(area) { buf.push(t.galley.text().to_string()); } }
            egui::Shape::Vec(v) => { for s in v { walk(s, area, buf); } }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, area, &mut buf); }
    buf
}
fn painted(out: &FullOutput) -> String { texts_in(out, Rect::from_min_max(Pos2::new(-1.0e6, -1.0e6), Pos2::new(1.0e6, 1.0e6))).join("\n") }
fn has_cmd(out: &FullOutput, pred: impl Fn(&ViewportCommand) -> bool) -> bool {
    out.viewport_output.values().any(|v| v.commands.iter().any(&pred))
}
fn cjk(s: &str) -> bool { s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) }

#[derive(Clone, Debug)]
struct Node { role: String, name: String }
fn a11y(h: &mut H, frames: usize) -> Vec<Node> {
    h.ctx.enable_accesskit();
    let mut out_nodes: Vec<Node> = Vec::new();
    for _ in 0..frames {
        let out = h.idle();
        if let Some(upd) = out.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let role = format!("{:?}", n.role());
                let name = n.name().unwrap_or_default().to_string();
                if !name.is_empty() {
                    let node = Node { role, name };
                    if let Some(x) = out_nodes.iter_mut().find(|x| x.role == node.role && x.name == node.name) { *x = node; } else { out_nodes.push(node); }
                }
            }
        }
    }
    out_nodes
}
fn has_node(nodes: &[Node], role: &str, name: &str) -> bool { nodes.iter().any(|n| n.role == role && n.name == name) }

impl H {
    fn right_click_at(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
    }
}




// ============================================================ D1. 字体清单：注册表友好名、CJK/拉丁分流、无原始扩展名、无图标字体
#[test]
fn font_registry_lists_friendly_names_and_filters_cjk_latin_icon_fonts() {
    use orditex_gui::fonts::{cjk_font_files, font_display_name, latin_font_files, system_font_files};
    let all = system_font_files();
    assert!(!all.is_empty(), "Windows 字体目录/注册表应有可用字体");
    let cjk = cjk_font_files();
    let latin = latin_font_files();
    eprintln!("FONT_ALL={} CJK={} LATIN={}", all.len(), cjk.len(), latin.len());
    eprintln!("CJK_SAMPLE={:?}", cjk.iter().take(18).map(|(n, p)| format!("{n} [{}]", p.file_name().unwrap().to_string_lossy())).collect::<Vec<_>>());
    eprintln!("LATIN_SAMPLE={:?}", latin.iter().filter(|(n, _)| n.to_lowercase().contains("arial")).map(|(n, p)| format!("{n} [{}]", p.file_name().unwrap().to_string_lossy())).collect::<Vec<_>>());
    for (label, path) in &all {
        let lower = label.to_lowercase();
        assert!(!lower.ends_with(".ttf") && !lower.ends_with(".ttc") && !lower.ends_with(".otf"), "字体下拉不应直接显示扩展名文件名：{label} -> {path:?}");
        assert!(!label.trim().is_empty());
    }
    assert!(cjk.iter().any(|(n, _)| { let l = n.to_lowercase(); l.contains("yahei") || n.contains("雅黑") || l.contains("dengxian") || n.contains("等线") || l.contains("simsun") }), "CJK 下拉应含本机真实中文字体：{:?}", cjk.iter().map(|x| &x.0).take(20).collect::<Vec<_>>());
    for (label, _) in &cjk { let l = label.to_lowercase(); assert!(!l.contains("arial") && !l.contains("wingding") && !l.contains("webding") && !l.contains("segoe ui emoji"), "中文字体下拉不应混入无关拉丁/图标字体：{label}"); }
    let sample_latin = latin.iter().filter(|(_, p)| p.file_name().and_then(|x| x.to_str()).map(|s| s.eq_ignore_ascii_case("arial.ttf") || s.eq_ignore_ascii_case("arialn.ttf")).unwrap_or(false)).collect::<Vec<_>>();
    assert!(!sample_latin.is_empty() || latin.iter().any(|(n,_)| n.to_lowercase().contains("arial")), "英文字体下拉应列本机 Arial 系列（友好名）");
    // 共用字体库：中英两个角色都从同一份可选字体里挑，CJK 字体（含用户安装的汉仪旗黑）也能作为拉丁/英文角色的首选，
    // 拉丁字体同样出现在中文角色的选项里；只排除图标/符号字体。
    let shared = orditex_gui::fonts::selectable_font_files();
    assert_eq!(latin.len(), shared.len(), "拉丁角色与共享库是同一份列表");
    // cjk_font_files() is the legacy CJK-capability helper; the two preference roles both use
    // selectable_font_files() (same library, independent stored paths per role).
    assert!(cjk.iter().all(|x| shared.iter().any(|y| y.1 == x.1)), "共享库必须包含全部 CJK 能力字体");
    assert!(shared.iter().any(|(_, p)| p.file_name().and_then(|x| x.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("arial.ttf"))), "共享库同时包含纯拉丁字体");
    assert!(shared.iter().any(|(n, _)| { let l = n.to_lowercase(); l.contains("yahei") || l.contains("dengxian") || l.contains("simhei") }), "共享库应包含本机中文字体");
    assert!(shared.iter().any(|(n, _)| n.to_lowercase().contains("hanyi") || n.contains("汉仪") || n.to_lowercase().contains("qihei") || n.contains("旗黑")), "共享库应包含本机为用户安装的汉仪旗黑：{:?}", shared.iter().map(|x| &x.0).collect::<Vec<_>>());
    for (label, _) in &shared { let l = label.to_lowercase(); assert!(!l.contains("wingding") && !l.contains("webding") && !l.contains("marlett") && !l.contains("segmdl2") && !l.contains("segmdl2") && !l.contains("symbola") && !l.contains("fabric") && !l.contains("awesome"), "共享字体库不应混入符号/图标字体：{label}"); }
    if let Some((label, path)) = all.iter().find(|(_, p)| p.file_name().and_then(|x| x.to_str()).map(|s| s.eq_ignore_ascii_case("arialn.ttf")).unwrap_or(false)) {
        assert!(!label.to_lowercase().ends_with(".ttf") && label.to_lowercase().contains("arial"), "ARIALN.TTF 应显示注册表友好名：{label}");
        assert_eq!(font_display_name(path, &all), *label);
    }
}
fn open_prefs_page(h: &mut H, page: u8) { h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page)); h.app.prefs_open = true; let _ = h.settle(12); }
fn rect_fills(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(shape: &egui::Shape, buf: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) => buf.push((r.rect, r.fill)),
            egui::Shape::Vec(v) => for s in v { walk(s, buf); },
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, &mut buf); }
    buf
}

// ============================================================ D2. 字体下拉：kit 自绘受控弹层、友好名、分类、键盘/滚动/a11y、选择/关闭/即时 Off
#[test]
fn font_dropdown_is_kit_controlled_keyboard_scrollable_accessible_and_closes_cleanly() {
    use orditex_gui::fonts::selectable_font_files;
    use orditex_gui::ui::prefs::font_menu_is_open;
    // Both roles draw from one shared library; the CJK and Latin dropdowns expose the same options.
    let shared = selectable_font_files(); let cjk = shared.clone(); let latin = shared.clone();
    assert!(cjk.len() > 7 && latin.len() > 7);
    let mut h = H::new_editing(); open_prefs_page(&mut h, 1);
    let out = h.idle(); let txt = painted(&out);
    for want in ["字体与字号", "中文字体", "英文字体", "正文字号", "自动"] { assert!(txt.contains(want), "字体页缺「{want}」"); }
    for bad in [".ttf", ".TTF", ".ttc", ".TTC", ".otf", "ARIALN.TTF", "ARIALNB.TTF", "ariali.ttf"] { assert!(!txt.contains(bad), "字体页不应显示原始字体文件名：{bad}"); }
    let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK 字体自绘按钮").rect;
    assert!(cjk_rect.width() >= 220.0 && cjk_rect.height() >= 30.0, "下拉按钮应有稳定 kit 尺寸：{cjk_rect:?}");
    let _ = h.click_at(cjk_rect.center());
    assert!(font_menu_is_open(&h.ctx), "点击应打开受控字体弹层");
    let out = h.idle();
    let txt = painted(&out);
    let first_cjk = cjk[0].0.clone();
    assert!(txt.contains(&first_cjk), "打开 CJK 下拉应显示注册表友好名 {first_cjk}：\n{txt}");
    assert!(!txt.contains("ariali.ttf") && !txt.contains("ARIALN.TTF") && !txt.contains("Microsoft YaHei [") && !txt.contains("arial.ttf ["));
    // 读屏：组合框名字含字段+当前友好值；弹层是列表，选项是 ListBoxOption。
    let nodes = a11y(&mut h, 3);
    assert!(has_node(&nodes, "ComboBox", "中文字体：自动"), "a11y 缺 ComboBox 字段+当前值：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "ListBoxOption" && n.name == first_cjk), "a11y 缺 ListBoxOption {first_cjk}：{nodes:?}");
    assert!(nodes.iter().any(|n| n.role == "ListBox"), "a11y 缺 ListBox 容器：{nodes:?}");
    // 键盘 Down 移动活动项，Enter 采用 → 弹层收起，显示友好名并写回路径配置。
    h.tap(Key::ArrowDown);
    assert!(font_menu_is_open(&h.ctx), "Down 只移动不关闭");
    h.tap(Key::Enter);
    assert!(!font_menu_is_open(&h.ctx), "Enter 选择后立即关闭");
    assert_eq!(h.app.config.font_cjk, cjk[0].1.to_string_lossy(), "配置仍存真实字体路径");
    let out = h.settle(3); let txt = painted(&out);
    assert!(txt.contains(&first_cjk), "当前值应显示友好名 {first_cjk}");
    for bad in [".ttf", ".TTF", ".ttc", ".TTC", ".otf"] { assert!(!txt.contains(bad), "选后按钮/列表不应露原始扩展名：{bad}"); }
    let nodes = a11y(&mut h, 3);
    assert!(has_node(&nodes, "ComboBox", &format!("中文字体：{first_cjk}")), "选后 a11y 当前值应更新为友好名：{nodes:?}");
    // 拉丁下拉：点击锚点打开；滚轮滚动超过首屏，仍只显示拉丁字体（不混微软雅黑/图标字体）。
    let latin_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_latin"))).expect("拉丁字体按钮").rect;
    let _ = h.click_at(latin_rect.center());
    assert!(font_menu_is_open(&h.ctx));
    let out = h.idle(); let txt = painted(&out);
    assert!(txt.contains(&latin[0].0), "拉丁下拉首项友好名 {} 应可见：\n{txt}", latin[0].0);
    for bad in ["Wingdings", "Webdings", "Segoe MDL2", ".ttf", ".TTF", ".ttc", ".TTC"] { assert!(!txt.contains(bad), "共享字体弹层不应出现图标字体或原始文件名：{bad}"); }
    let pr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_latin")))).expect("拉丁弹层 Area");
    assert!(pr.width() <= 342.0, "弹层宽度应受控不溢出设置卡：{:?}", pr.width());
    assert!(pr.height() <= 7.0 * 30.0 + 10.0 + 22.0, "弹层最多 7 行可滚动 + 一行输入提示：{:?}", pr.height());
    assert!(pr.bottom() <= 800.0 && pr.left() >= 0.0 && pr.right() <= 1280.0, "弹层应留在屏幕内：{pr:?}");
    let hover_pt = Pos2::new(pr.center().x, pr.center().y);
    let _ = h.frame(vec![Event::PointerMoved(hover_pt)]);
    let out = h.frame(vec![Event::PointerMoved(hover_pt), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, -5.0), modifiers: Modifiers::NONE }]);
    let _ = h.idle(); let out_after = h.idle();
    let scrolled_texts = texts_in(&out_after, pr);
    assert!(!scrolled_texts.iter().any(|t| t == &latin[0].0), "滚轮应把首项滚出可视区（{:?}）：仍见 {:?}", latin[0].0, scrolled_texts);
    assert!(scrolled_texts.iter().any(|t| latin.iter().skip(7).take(10).any(|(n, _)| n == t)), "滚动后应显示后面的拉丁字体友好名：{scrolled_texts:?}");
    let _ = rect_fills(&out);
    // 点击首屏某可选项（滚回顶部后点第一条拉丁字体）→ 选中关闭并更新配置。
    let _ = h.frame(vec![Event::PointerMoved(hover_pt), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, 30.0), modifiers: Modifiers::NONE }]);
    let _ = h.idle(); let _ = h.idle();
    let pr2 = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_latin")))).expect("拉丁弹层 Area");
    let row1 = Pos2::new(pr2.left() + 60.0, pr2.top() + 4.0 + 30.0 + 15.0);
    let _ = h.click_at(row1);
    assert!(!font_menu_is_open(&h.ctx), "点选后立即收起");
    assert_eq!(h.app.config.font_latin, latin[0].1.to_string_lossy(), "拉丁配置写回所选字体真实路径");
    let out = h.settle(3); let txt = painted(&out);
    assert!(txt.contains(&latin[0].0) && txt.contains(&first_cjk), "两下拉当前值均为各自友好名");
    // Esc 先只收弹层，不关设置；再 Esc 才关设置。
    let _ = h.click_at(cjk_rect.center()); assert!(font_menu_is_open(&h.ctx));
    h.tap(Key::Escape); assert!(!font_menu_is_open(&h.ctx) && h.app.prefs_open, "Esc 仅关闭下拉");
    h.tap(Key::Escape); assert!(!h.app.prefs_open, "第二个 Esc 关闭设置");
    // 点外立即收起：设置仍开。
    open_prefs_page(&mut h, 1);
    let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK rect").rect;
    let _ = h.click_at(cjk_rect.center()); assert!(font_menu_is_open(&h.ctx));
    let _ = h.click_at(Pos2::new(12.0, 40.0));
    assert!(!font_menu_is_open(&h.ctx), "点击弹层外立即收起");
    // 跨页/关闭设置不残留：先切到外观页；再回字体页打开后直接关闭设置。
    let _ = h.click_at(cjk_rect.center()); assert!(font_menu_is_open(&h.ctx));
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 0u8)); let _ = h.settle(3);
    assert!(!font_menu_is_open(&h.ctx), "切页立即收起，不残留跨页");
    open_prefs_page(&mut h, 1); let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).unwrap().rect;
    let _ = h.click_at(cjk_rect.center()); assert!(font_menu_is_open(&h.ctx));
    h.app.prefs_open = false; let _ = h.settle(2);
    assert!(!font_menu_is_open(&h.ctx), "关闭设置立即收起弹层");
    // 英文：字段/当前值/a11y 用英文，仍为友好名无原始后缀。
    let mut e = H::new_editing(); e.app.lang = orditex_gui::i18n::Lang::En; open_prefs_page(&mut e, 1);
    let out = e.idle(); let txt = painted(&out);
    for want in ["Fonts & size", "CJK font", "Latin font", "Auto"] { assert!(txt.contains(want), "English fonts page missing {want}"); }
    for bad in [".ttf", ".ttc", ".otf"] { assert!(!txt.contains(bad)); }
    let er = e.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).unwrap().rect;
    let _ = e.click_at(er.center()); let out = e.idle(); let txt = painted(&out);
    assert!(txt.contains(&first_cjk), "English dropdown still friendly font name");
    let nodes = a11y(&mut e, 3);
    assert!(has_node(&nodes, "ComboBox", "CJK font: Auto"), "English a11y ComboBox: {nodes:?}");
}

// ============================================================ D3. 新建工程冲突两选项：直接打开已有合法工程 / 主按钮新建工程
#[test]
fn occupied_valid_project_offers_direct_open_or_create_numbered_without_touching_old() {
    use orditex_gui::ui::new_project::NewProjectState;
    let parent = root("batchD-newproject");
    let old = parent.join("未命名工程.orditex");
    let _p = Project::create(&old, "旧工程").unwrap();
    let old_doc = old.join("旧稿.md"); std::fs::write(&old_doc, "# 旧稿\n原有内容不变\n").unwrap();
    let _ = Project::open_and_sync(&old).expect("旧工程登记旧稿");
    let snap = |p: &Path| -> (Vec<u8>, std::time::SystemTime) { let m = std::fs::metadata(p).unwrap(); (std::fs::read(p).unwrap(), m.modified().unwrap()) };
    let root_dir_before = std::fs::metadata(&old).unwrap().modified().unwrap();
    let manifest_before = snap(&old.join(".orditex/project.json")); let doc_before = snap(&old_doc); let ignore_before = snap(&old.join(".gitignore"));
    // A. 打开已有工程：真实点击自绘次按钮；对话框关、旧工程内容不变、绝不创建（1）。
    let mut h = H::new(); h.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned());
    h.app.new_project(&h.ctx); let out = h.settle(4);
    let st: NewProjectState = h.app.new_project_dlg.clone();
    assert!(st.open && st.name == "未命名工程（1）.orditex" && st.notice.as_deref() == Some("已存在同名工程，已自动改用新名称。"));
    assert_eq!(st.existing_project.as_deref(), Some(old.as_path())); assert!(st.can_submit && st.auto_suggested.as_deref() == Some("未命名工程（1）.orditex"));
    assert!(st.hits.open_existing.width() >= 100.0 && st.hits.open_existing.height() >= 26.0, "打开已有工程按钮命中：{:?}", st.hits.open_existing);
    let txt = painted(&out);
    assert!(txt.contains("打开已有工程") && txt.contains("新建工程"), "两选项文案应明确：\n{txt}");
    assert!(!txt.contains("建议新名称") && !txt.contains("已建议改用") && !txt.contains("使用建议名"), "合法同名工程默认只给两简选项，不堆冗长建议提示：\n{txt}");
    let candidate = parent.join("未命名工程（1）.orditex"); assert!(!candidate.exists());
    let _ = h.click_at(st.hits.open_existing.center()); let _ = h.settle(4);
    assert!(!h.app.new_project_dlg.open, "直接打开成功应关对话框");
    assert_eq!(h.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(old.clone()), "当前工程=已有旧项目");
    assert!(!candidate.exists(), "直接打开不得新建编号目录");
    assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), root_dir_before, "旧工程根目录 mtime 不变");
    assert_eq!(snap(&old.join(".orditex/project.json")), manifest_before, "旧 manifest 字节/mtime 不变");
    assert_eq!(snap(&old_doc), doc_before, "旧稿字节/mtime 不变"); assert_eq!(snap(&old.join(".gitignore")), ignore_before);
    assert!(h.app.docs.iter().any(|d| d.path.as_deref() == Some(old_doc.as_path())), "旧稿应在标签里可见");
    // B. 主按钮默认即「新建工程」：一次点击/Enter直接创建唯一编号工程；旧目录/旧稿仍原样；新工程仅一个真实空白稿。
    let mut n = H::new(); n.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned());
    n.app.new_project(&n.ctx); let _ = n.settle(4); let st2 = n.app.new_project_dlg.clone();
    assert!(st2.open && st2.can_submit); assert_eq!(st2.notice.as_deref(), Some("已存在同名工程，已自动改用新名称。"));
    let _ = n.click_at(st2.hits.create.center()); let _ = n.settle(6);
    assert!(!n.app.new_project_dlg.open, "主按钮新建成功关闭对话框");
    assert!(candidate.is_dir() && orditex_store::project::manifest_path(&candidate).is_file(), "应创建编号（1）的真实工程");
    assert_eq!(n.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(candidate.clone()));
    assert_eq!(std::fs::metadata(&old).unwrap().modified().unwrap(), root_dir_before, "新建编号不得改旧工程根目录 mtime");
    assert_eq!(snap(&old.join(".orditex/project.json")), manifest_before, "旧 manifest 不变"); assert_eq!(snap(&old_doc), doc_before, "旧稿不变"); assert_eq!(snap(&old.join(".gitignore")), ignore_before);
    assert_eq!(n.app.docs.len(), 1, "新工程只打开一个真实空白稿，无幽灵占位");
    let nd = n.app.doc(); assert!(!nd.show_welcome && nd.buffer.len_bytes() == 0 && !nd.dirty, "新工程文档应是干净空白稿");
    let np = nd.path.clone().expect("新空白稿路径"); assert!(np.starts_with(&candidate) && np != old_doc, "空白稿位于新工程：{np:?}");
    // C. Enter 同样直接新建编号（普通文件同名场景已有 r2 覆盖；这里验证合法工程冲突）。
    let mut k = H::new(); k.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned()); k.app.new_project(&k.ctx); let _ = k.settle(4);
    let st3 = k.app.new_project_dlg.clone(); assert_eq!(st3.name, "未命名工程（2）.orditex"); let txt = painted(&k.idle()); assert!(txt.contains("打开已有工程") && txt.contains("新建工程"));
    let _ = k.frame(vec![k.key_ev(Key::Enter, true, Modifiers::NONE)]); let _ = k.frame(vec![k.key_ev(Key::Enter, false, Modifiers::NONE)]); let _ = k.settle(6);
    assert!(!k.app.new_project_dlg.open && parent.join("未命名工程（2）.orditex").join(".orditex/project.json").is_file(), "Enter 直接创建下一个编号");
    assert_eq!(k.app.project.as_ref().map(|p| p.root().to_path_buf()), Some(parent.join("未命名工程（2）.orditex")));
    assert_eq!(k.app.docs.len(), 1); assert!(k.app.doc().path.as_deref().map(|p| p.starts_with(parent.join("未命名工程（2）.orditex"))).unwrap_or(false));
    // D. 手动输入另一个已占用合法工程名：保留内联冲突+建议；直接打开按钮仍可用，主按钮回到普通新建（禁用）。
    let manual = parent.join("手动已有.orditex"); let _pm = Project::create(&manual, "手动已有").unwrap();
    let mut m = H::new(); m.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned()); m.app.new_project(&m.ctx); let _ = m.settle(4);
    m.app.new_project_dlg.name = "手动已有.orditex".into(); m.app.new_project_dlg.auto_suggested = None; m.app.new_project_dlg.notice = None; let out = m.settle(3);
    let stm = m.app.new_project_dlg.clone(); assert!(stm.error.is_some() && !stm.can_submit && stm.suggestion.is_some()); assert_eq!(stm.existing_project.as_deref(), Some(manual.as_path()));
    let txt = painted(&out); assert!(txt.contains("打开已有工程") && txt.contains("使用建议名") && txt.contains("新建工程"), "手动冲突保留原错误/建议流程与直接打开：\n{txt}");
    let _ = m.click_at(stm.hits.open_existing.center()); let _ = m.settle(4);
    assert!(!m.app.new_project_dlg.open && m.app.project.as_ref().map(|p| p.root().to_path_buf()) == Some(manual), "手动冲突也可直接打开该项目");
    // E. 英文冲突：极简说明 + Open existing project/New project，不夹中文。
    let _en_old = Project::create(&parent.join("Untitled project.orditex"), "Old project").unwrap();
    let mut en = H::new(); en.app.lang = orditex_gui::i18n::Lang::En; en.app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned()); en.app.new_project(&en.ctx); let out = en.settle(4);
    assert_eq!(en.app.new_project_dlg.notice.as_deref(), Some("That project name is taken; a new name is filled in.")); assert_eq!(en.app.new_project_dlg.name, "Untitled project (1).orditex");
    let txt = painted(&out); assert!(txt.contains("Open existing project") && txt.contains("New project") && !cjk(&txt), "英文两选项且不夹中文：\n{txt}");
}

// ============================================================ D4. 菜单精简 / 黑点移除 / 命中不偏 / Ctrl+W 与标签 × 仍可用
#[test]
fn menus_trimmed_brand_dot_removed_and_close_shortcuts_still_work() {
    use orditex_gui::shortcuts::ALL;
    let mut app = OrditexApp::new_for_test();
    for (zh, lang) in [(true, orditex_gui::i18n::Lang::Zh), (false, orditex_gui::i18n::Lang::En)] {
        app.lang = lang;
        let file: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 1).into_iter().map(|x| x.0.to_string()).collect();
        let edit: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 2).into_iter().map(|x| x.0.to_string()).collect();
        let views: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 3).into_iter().map(|x| x.0.to_string()).collect();
        for gone in if zh { ["关闭标签", "导入报告", "行内代码"] } else { ["Close tab", "Import report", "Inline code"] } {
            assert!(!file.iter().chain(edit.iter()).chain(views.iter()).any(|l| l.contains(gone)), "菜单仍含已撤入口「{gone}」: file={file:?} edit={edit:?}");
        }
        assert!(file.iter().any(|l| l.contains(if zh { "保存" } else { "Save" })), "文件菜单核心项保留：{file:?}");
        assert!(edit.iter().any(|l| l.contains(if zh { "撤销" } else { "Undo" })), "编辑菜单核心项保留：{edit:?}");
        let docx = file.iter().find(|l| l.contains("Word")).expect("Word 入口仍在"); assert!(!docx.contains("docx") && !docx.contains("存回"), "Word 入口无开发括注：{docx}");
    }
    let pal = orditex_gui::ui::palette::all_items_for_test();
    for gone in ["doc.close", "fmt.inline_code", "ui.import_report"] { assert!(!pal.iter().any(|(id, _, _)| *id == gone), "命令面板仍列已撤项 {gone}"); }
    for sc in ALL { assert!(!matches!(sc.id, "doc.close" | "fmt.inline_code" | "ui.import_report"), "快捷键列表仍列已撤项 {}", sc.id); assert!(!sc.zh.contains("关闭标签") && !sc.zh.contains("行内代码") && !sc.zh.contains("导入报告")); }
    // 去掉 orditex 左侧装饰方块：左上标题栏没有原 6x6 morandi 方点；品牌文字仍在，菜单命中左缘留白不贴角且真实可点。
    let mut h = H::new_editing(); let out = h.idle();
    let old_dot = theme::morandi(0);
    let top_left = Rect::from_min_size(Pos2::ZERO, Vec2::new(80.0, theme::TITLE_BAR_H));
    let dot = rect_fills(&out).into_iter().find(|(r, c)| *c == old_dot && (r.width() - 6.0).abs() < 0.6 && (r.height() - 6.0).abs() < 0.6 && top_left.intersects(*r));
    assert!(dot.is_none(), "orditex 左侧装饰小方块应已移除：{dot:?}");
    let orditex_pos = texts_in(&out, top_left).into_iter().any(|t| t == "Orditex"); assert!(orditex_pos, "品牌文字 Orditex 仍在");
    let menu_rect = h.ctx.read_response(egui::Id::new(("menu", 0))).expect("orditex 菜单命中").rect;
    assert!(menu_rect.left() >= 12.0, "品牌左移后菜单命中不贴窗口角落：{menu_rect:?}");
    let _ = h.click_at(menu_rect.center());
    assert_eq!(h.app.menu_open, Some(0), "点击 orditex 应打开应用菜单");
    let out = h.settle(2); let txt = texts_in(&out, Rect::from_min_size(Pos2::new(menu_rect.left(), theme::TITLE_BAR_H), Vec2::new(260.0, 200.0))).join("|");
    assert!(txt.contains("关于 Orditex") && txt.contains("首选项") && txt.contains("崩溃日志"), "应用菜单项仍可读：{txt}");
    h.tap(Key::Escape); assert_eq!(h.app.menu_open, None);
    // Ctrl+W 仍关闭当前标签（不依赖被移除的菜单入口）。
    let before = h.doc_text(); assert!(!before.is_empty());
    h.chord(ctrl(), Key::W);
    assert!(h.app.doc().show_welcome || h.app.doc().title != "Draft.md", "Ctrl+W 应关闭 Draft.md 标签");
    // 标签 × 仍可用：新建第二个标签后点其关闭矢量热区。
    let mut t = H::new_editing(); t.app.new_doc(); let _ = t.settle(3);
    let count = t.app.docs.len(); assert!(count >= 2, "新文件应打开第二个标签");
    let active = t.app.active; let close = t.ctx.read_response(egui::Id::new(("tabclose", active))).expect("活动标签 × 命中").rect;
    let _ = t.click_at(close.center()); let _ = t.settle(3);
    assert!(t.app.docs.len() < count || t.app.doc().title != "未命名.md", "点标签 × 应关闭标签（docs {}→{}）", count, t.app.docs.len());
}

// ============================================================ D5. 原生标题栏移动：普通/最大化/F11 后各一次；松键清理；双击第二击不误拖
#[test]
fn native_titlebar_move_probe_regular_max_fullscreen_cleanup_and_double_click() {
    let p = Pos2::new(700.0, 18.0);
    for maximized in [false, true] {
        let mut h = H::new_editing(); h.app.maximized = maximized;
        let _ = h.frame(vec![Event::PointerMoved(p)]);
        let out = h.frame(vec![h.button(p, true)]);
        assert!(!has_cmd(&out, |c| matches!(c, ViewportCommand::StartDrag | ViewportCommand::Maximized(_))), "maximized={maximized} 单纯按下不移动也不还原");
        let mut n_start = 0;
        for dx in [2.0, 8.0, 24.0, 36.0] {
            let mv = h.frame(vec![Event::PointerMoved(p + Vec2::new(dx, 8.0))]);
            assert!(!has_cmd(&mv, |c| matches!(c, ViewportCommand::Maximized(_))), "最大化还原交给 OS 原生 MoveSizeLoop，不抢发 Maximized(false)");
            if has_cmd(&mv, |c| matches!(c, ViewportCommand::StartDrag)) { n_start += 1; }
        }
        let idle = h.idle();
        if has_cmd(&idle, |c| matches!(c, ViewportCommand::StartDrag)) { n_start += 1; }
        assert_eq!(n_start, 1, "maximized={maximized} 一次按住只发一次 StartDrag");
        let _ = h.frame(vec![h.button(p, false)]); let _ = h.settle(3);
        assert!(h.app.titlebar_press_origin.is_none() && !h.app.suppress_drag_until_release && h.app.snap_drag.is_idle(), "松键后状态清理");
        h.settle(40);
        let _ = h.frame(vec![Event::PointerMoved(p)]); let _ = h.frame(vec![h.button(p, true)]);
        let mv2 = h.frame(vec![Event::PointerMoved(p + Vec2::new(28.0, 0.0))]);
        assert!(has_cmd(&mv2, |c| matches!(c, ViewportCommand::StartDrag)), "下一次按住拖动重新可发 StartDrag");
        let _ = h.frame(vec![h.button(p, false)]); let _ = h.settle(40);
    }
    // F11 全屏：单纯单击/双击不退出全屏；移动超阈值才退出并恢复进入前 bounds，下一帧普通窗口且仍按住恰好一次 StartDrag；释放清干净。
    let mut click_fs = H::new_editing(); click_fs.app.fullscreen = true;
    let _ = click_fs.click_at(p); let _ = click_fs.click_at(p); let _ = click_fs.settle(3);
    assert!(click_fs.app.fullscreen, "全屏下双击标题栏不误退全屏");

    let mut f = H::new_editing(); f.app.fullscreen = true;
    let inner = Rect::from_min_size(Pos2::new(100.0, 80.0), Vec2::new(1200.0, 760.0)); let outer = Rect::from_min_size(Pos2::new(80.0, 50.0), Vec2::new(1240.0, 820.0));
    f.app.fullscreen_restore = Some(orditex_gui::app::fullscreen_restore_from(Some(inner), Some(outer), false));
    let _ = f.frame(vec![Event::PointerMoved(p)]);
    let press = f.frame(vec![f.button(p, true)]);
    assert!(f.app.fullscreen && !has_cmd(&press, |c| matches!(c, ViewportCommand::Fullscreen(false) | ViewportCommand::StartDrag)), "全屏单纯按下不退出");
    let drag = f.frame(vec![Event::PointerMoved(p + Vec2::new(30.0, 6.0))]);
    assert!(has_cmd(&drag, |c| matches!(c, ViewportCommand::Fullscreen(false))), "拖动意图出现后先退出全屏");
    assert!(has_cmd(&drag, |c| matches!(c, ViewportCommand::InnerSize(sz) if (*sz - Vec2::new(1200.0, 760.0)).length() < 0.01)), "恢复进入前尺寸");
    assert!(has_cmd(&drag, |c| matches!(c, ViewportCommand::OuterPosition(pos) if (*pos - Pos2::new(80.0, 50.0)).length() < 0.01)), "恢复进入前位置");
    assert!(!has_cmd(&drag, |c| matches!(c, ViewportCommand::StartDrag)) && f.app.pending_drag_after_fullscreen);
    let next = f.frame(Vec::new());
    assert!(has_cmd(&next, |c| matches!(c, ViewportCommand::StartDrag)), "退出后下一帧仍按住→恰好一次 StartDrag");
    let after = f.idle();
    assert!(!has_cmd(&after, |c| matches!(c, ViewportCommand::StartDrag)), "StartDrag 不重试、不重复");
    let _ = f.frame(vec![f.button(p, false)]); let _ = f.settle(3);
    assert!(!f.app.pending_drag_after_fullscreen && !f.app.suppress_drag_until_release && f.app.snap_drag.is_idle() && f.app.titlebar_press_origin.is_none());
    // 双击：两次 press/release 都干净到达 egui，切换最大化且不夹杂 StartDrag。
    let mut d = H::new_editing();
    let mut cmds = Vec::new();
    for _ in 0..2 {
        cmds.extend(d.click_at(p).viewport_output.values().flat_map(|v| v.commands.clone()));
    }
    assert!(d.app.maximized && cmds.iter().any(|c| matches!(c, ViewportCommand::Maximized(true))), "双击最大化");
    assert!(!cmds.iter().any(|c| matches!(c, ViewportCommand::StartDrag)), "双击过程零 StartDrag");
    d.settle(80);
    let _ = d.click_at(p); let out = d.click_at(p);
    assert!(!d.app.maximized && has_cmd(&out, |c| matches!(c, ViewportCommand::Maximized(false))), "再双击还原");
}
// ============================================================ D6a. 字体弹层动效：Gentle 中间帧透明度/落位→终态；Off 首帧满不透明且无位移
#[test]
fn font_dropdown_gentle_fades_and_settles_then_off_is_immediate() {
    use orditex_gui::ui::motion::{Policy, QUICK, SLIDE_POPOVER};
    let surface = theme::surface();
    let popup_rect = |out: &FullOutput| -> Option<(Rect, u8)> {
        // 纸面弹层：宽 340、高 218（7×30+上下各4；T08 单击即筛选后已撤掉底部 22px 双击提示行）。
        rect_fills(out).into_iter().filter(|(r, _c)| (r.width() - 340.0).abs() < 1.5 && (r.height() - 218.0).abs() < 1.5).map(|(r, c)| (r, c)).max_by_key(|(_, c)| c.r() as u32 + c.g() as u32 + c.b() as u32).map(|(r, c)| (r, c.a()))
    };
    // Gentle：实际帧输出 alpha 从低到 255、top 从 base+~4 收到 base；没有缩放文字，仅 opacity+translate。
    let mut h = H::new_editing(); h.app.motion_override = Some(Policy::Gentle);
    let _ = h.settle(24); // 设置面板本身 BASE 淡入完成
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8)); h.app.prefs_open = true; let _ = h.settle(24);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK anchor").rect;
    let _ = h.frame(vec![Event::PointerMoved(anchor.center())]);
    let _ = h.frame(vec![h.button(anchor.center(), true)]);
    let _ = h.frame(vec![h.button(anchor.center(), false)]); // 打开帧：tween 从 0 起步
    let mut samples: Vec<(u8, f32)> = Vec::new();
    for _ in 0..18 {
        let out = h.idle();
        if let Some((r, a)) = popup_rect(&out) { samples.push((a, r.top())); }
        if samples.last().map(|(a, _)| *a == 255).unwrap_or(false) && samples.len() > 2 && (samples.last().unwrap().1 - samples[samples.len() - 2].1).abs() < 0.01 { break; }
    }
    assert!(samples.len() >= 3, "Gentle 应看到若干中间帧直到终态：{samples:?}");
    let (final_a, final_top) = *samples.last().unwrap();
    let (first_a, first_top) = samples[0];
    assert_eq!(final_a, 255, "终态纸面应完全不透明：{samples:?}");
    assert!(samples.iter().any(|(a, _)| *a > 0 && *a < 255), "应存在真实中间透明度帧（非跳变）：{samples:?}");
    assert!(first_a < final_a, "首帧应比终态更淡：{samples:?}");
    assert!((first_top - final_top) > 0.05 && (first_top - final_top) <= SLIDE_POPOVER + 0.05, "落位应自下向上 ≤4pt 收敛：{samples:?}");
    assert!(samples.windows(2).all(|w| w[1].0 >= w[0].0), "淡入透明度单调：{samples:?}");
    assert_eq!(theme::surface(), surface);
    assert!(QUICK > 0.0 && QUICK <= 0.16);
    // Off：第一帧即满不透明、top 就是最终位（无位移/无中间帧）。
    let mut o = H::new_editing(); assert_eq!(o.app.motion_override, None, "new_for_test 默认 Off");
    open_prefs_page(&mut o, 1);
    let anchor = o.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("anchor").rect;
    let _ = o.click_at(anchor.center()); let out = o.idle();
    let (ro, ao) = popup_rect(&out).expect("Off 打开后首帧弹层即绘出终态");
    assert_eq!(ao, 255, "Off 不下发透明度渐入");
    // Gentle 的最终 top 与 Off 同布局（动效不改最终布局）。
    assert!((ro.top() - final_top).abs() < 0.1, "Off/Gentle 终态位置应一致：off={} gentle={}", ro.top(), final_top);
}

// ============================================================ D6b. 新建文件/增加标签/新侧栏行：模型即时+命中即时；Gentle 新纸片中间帧→终态；Off 首帧终态；动画中输入不延迟
#[test]
fn new_file_tab_and_sidebar_row_animate_without_delaying_model_hits_or_typing() {
    use orditex_core::CommandId;
    use orditex_gui::ui::motion::{enter, Policy, BASE};
    let make = |tag: &str, gentle: bool| {
        let dir = root(tag); let _ = Project::create(&dir, "动效工程").unwrap();
        std::fs::write(dir.join("旧稿.md"), "# 旧稿\n").unwrap();
        let _ = Project::open_and_sync(&dir).unwrap();
        let mut h = H::new(); if gentle { h.app.motion_override = Some(Policy::Gentle); }
        assert!(h.app.open_existing_project_at(&dir), "打开真实工程 {tag}");
        let _ = h.settle(if gentle { 36 } else { 4 });
        h
    };
    // Gentle: + creates a pathless in-memory temp tab immediately; first save materialises it into the project root
    // and registers the Binder row. Both animations must not delay model hits or typing.
    let mut g = make("batchD-anim-gentle", true); let root_g = g.app.project.as_ref().unwrap().root().to_path_buf();
    let docs_before = g.app.docs.len(); let rows_before = g.app.sidebar.rows.len();
    g.app.new_doc();
    assert_eq!(g.app.docs.len(), docs_before + 1, "new_doc 返回即新增临时标签（不等动画）");
    let serial = g.app.doc().serial; let active = g.app.active;
    assert!(g.app.doc().path.is_none(), "new tab is temporary until explicitly saved");
    assert!(!root_g.join("未命名.md").exists(), "creating temp tab does not eagerly write");
    let _ = g.idle();
    let hit0 = g.ctx.read_response(egui::Id::new(("tab", active))).expect("新临时标签首帧已可命中").rect;
    let tab_id = egui::Id::new(("tab_enter", serial));
    let p_tab0 = enter(&g.ctx, tab_id, true, BASE);
    assert!(p_tab0 < 0.05, "首帧淡入从 0 起步：{p_tab0}");
    // Typing works immediately during the tab enter animation and marks the temp dirty.
    g.type_text("即时输入");
    assert!(g.doc_text().contains("即时输入"), "新标签入场动画期间键入不应延迟或丢失");
    assert!(g.app.doc().dirty);
    // Ctrl+S directly materialises into project root; the Binder row joins the model synchronously.
    g.chord(ctrl(), Key::S);
    let new_path = g.app.doc().path.clone().expect("Ctrl+S 后落盘工程根"); let rel = new_path.strip_prefix(&root_g).unwrap().to_string_lossy().replace('\\', "/");
    assert!(new_path.is_file() && g.app.sidebar.rows.len() >= rows_before + 1, "新文件在磁盘创建并同步进入侧栏模型");
    let row_id = egui::Id::new(("sb_row_enter", rel.as_str()));
    let _out_row = g.idle();
    assert!(g.app.sidebar.rows.iter().any(|r| r.key == rel) && g.app.sidebar.row_hits.iter().any(|(k, _)| k == &rel), "新侧栏行进入模型并登记命中（不等动画结束）");
    let p_row = enter(&g.ctx, row_id, true, BASE);
    assert!((0.0..=1.0).contains(&p_row), "新行入场进度有效，不会卡住：{p_row}");
    // Another + while animation runs adds a second temp immediately; first saved doc remains intact.
    g.app.new_doc(); assert_eq!(g.app.docs.len(), docs_before + 2, "动画期间再新建立即入模型");
    assert!(g.app.doc().path.is_none(), "second + is another temp");
    let _ = g.settle(24);
    let hit_end = g.ctx.read_response(egui::Id::new(("tab", active))).expect("终态仍命中").rect;
    assert!((hit_end.min - hit0.min).length() < 0.01 && (hit_end.width() - hit0.width()).abs() < 0.01, "入场不动画宽/位，命中矩形首帧=终态：{hit0:?}→{hit_end:?}");
    assert!(enter(&g.ctx, tab_id, true, BASE) > 0.999 && enter(&g.ctx, row_id, true, BASE) > 0.999, "收敛到终态1");
    // Off：首帧就是终态1；新标签纸面文字立即输出、命中存在，键入不等待。
    let mut o = make("batchD-anim-off", false); let root_o = o.app.project.as_ref().unwrap().root().to_path_buf();
    let before_o = o.app.docs.len(); o.app.new_doc(); assert_eq!(o.app.docs.len(), before_o + 1);
    let serial_o = o.app.doc().serial; let active_o = o.app.active;
    o.app.doc_mut().buffer = DocBuffer::from_text("Off 即时".into()); o.app.doc_mut().dirty = true;
    o.app.run_command(CommandId::DocSave);
    let path_o = o.app.doc().path.clone().expect("Off 保存后真实落盘"); let rel_o = path_o.strip_prefix(&root_o).unwrap().to_string_lossy().replace('\\', "/");
    assert!(path_o.is_file());
    let out_o = o.idle();
    assert_eq!(enter(&o.ctx, egui::Id::new(("tab_enter", serial_o)), true, BASE), 1.0, "Off 新标签首帧终态");
    assert_eq!(enter(&o.ctx, egui::Id::new(("sb_row_enter", rel_o.as_str())), true, BASE), 1.0, "Off 新侧栏行首帧终态");
    assert!(o.ctx.read_response(egui::Id::new(("tab", active_o))).is_some(), "Off 新标签首帧可命中");
    let title_o = o.app.doc().title.clone(); let txt_o = painted(&out_o);
    assert!(txt_o.contains(&title_o) && txt_o.contains("旧稿"), "Off 首帧应完整绘出新标签标题 {title_o} 与旧侧栏行：\n{txt_o}");
    assert!(o.app.sidebar.rows.iter().any(|r| r.key == rel_o), "Off 新行立即在侧栏");
    o.type_text("继续输入"); assert!(o.doc_text().contains("继续输入"), "Off 输入立即生效");
}

// ============================================================ D6c. 侧栏文档拖动：ghost 90ms 渐入、源行同步渐淡、始终 1:1 跟手无回弹；松键清理
#[test]
fn sidebar_drag_ghost_eases_in_while_following_pointer_one_to_one() {
    use orditex_gui::ui::motion::{enter, Policy, TICK};
    let dir = root("batchD-drag-motion"); std::fs::create_dir_all(dir.join("卷")).unwrap(); std::fs::write(dir.join("甲.md"), "# 甲\n").unwrap();
    let p = Project::create(&dir, "拖影动效").unwrap();
    let mut h = H::new_editing(); h.app.sidebar_w = 360.0; h.app.project = Some(p); h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Binder); h.app.sidebar_open = true; h.app.sidebar.invalidate();
    h.app.motion_override = Some(Policy::Gentle); let _ = h.settle(30);
    let r0 = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "甲.md").unwrap().1; let target = h.app.sidebar.row_hits.iter().find(|(k, _)| k == "卷").unwrap().1.center();
    let start = r0.center();
    let hold = Pos2::new(120.0, 240.0); // 侧栏内部空白处：x/y 都不触夹紧边界，便于精确验证 1:1
    let _ = h.frame(vec![Event::PointerMoved(start)]); let _ = h.frame(vec![h.button(start, true)]);
    let _ = h.frame(vec![Event::PointerMoved(hold)]);
    let ghost_id = egui::Id::new(("drag_ghost", "甲.md"));
    let mut ps: Vec<f32> = Vec::new(); let mut g_first: Option<Rect> = None; let mut g_hold = Rect::NOTHING;
    for _ in 0..8 {
        let _ = h.idle();
        if let Some(gr) = h.app.sidebar.drag_ghost_rect { if g_first.is_none() { g_first = Some(gr); } g_hold = gr; ps.push(enter(&h.ctx, ghost_id, true, TICK)); }
        if ps.last().map(|p| *p > 0.05 && *p < 0.90).unwrap_or(false) { break; } // 恰好处于渐入中途再测跟手
    }
    assert!(g_first.is_some(), "拖动开始后 ghost 几何出现（只动画透明度）");
    assert!(ps.iter().any(|p| *p > 0.0 && *p < 0.99), "ghost 应有 90ms 渐入真实中间帧：{ps:?}");
    assert!(ps.windows(2).all(|w| w[1] >= w[0] - 1e-4) && *ps.last().unwrap() > *ps.first().unwrap(), "透明度进度单调升：{ps:?}");
    assert!((g_hold.min - g_first.unwrap().min).length() < 0.01, "指针未动时 ghost 不回弹/不漂移");
    // 渐入尚未完全结束时移动指针：ghost 同帧同量 1:1 位移，不跟缓动尾巴。
    let step = Vec2::new(13.0, 9.0); let ptr2 = hold + step; let out = h.frame(vec![Event::PointerMoved(ptr2)]);
    let g_move = h.app.sidebar.drag_ghost_rect.expect("移动中 ghost");
    assert!(((g_move.min - g_hold.min) - step).length() < 0.01, "ghost 必须 1:1 跟手：{}→{} 步进 {:?} 期望 {step:?}", g_hold.min, g_move.min, g_move.min - g_hold.min);
    // ghost 纸片本身（paper 填充 alpha 从 0.55*255 渐入到满）与源行 overlay 在中间帧已真实绘制。
    let paper = theme::paper(); let mid_alpha = rect_fills(&out).into_iter().filter(|(r, c)| (r.width() - g_move.width()).abs() < 0.6 && (r.height() - g_move.height()).abs() < 0.6 && c.r() as u32 <= paper.r() as u32 + 2 && c.g() as u32 <= paper.g() as u32 + 2).map(|(_, c)| c.a()).max().unwrap_or(0);
    assert!(mid_alpha > 0, "移动中间帧 ghost 纸片可见（alpha={mid_alpha}）");
    let _ = h.frame(vec![Event::PointerMoved(target)]); let _ = h.frame(vec![h.button(target, false)]); let _ = h.settle(4);
    assert!(h.app.sidebar.drag.is_none() && h.app.sidebar.drag_ghost_rect.is_none(), "松键状态与 ghost 清理");
    assert!(dir.join("卷/甲.md").is_file(), "移到文件夹上松键仍按落点提交移动");
    let _ = h.settle(30);
    assert!(enter(&h.ctx, ghost_id, true, TICK) <= 1.0);
}

#[test]
fn font_dropdown_mouse_selects_cjk_rows_instead_of_falling_back_to_auto() {
    use orditex_gui::fonts::selectable_font_files;
    use orditex_gui::ui::prefs::font_menu_is_open;
    let cjk = selectable_font_files();
    assert!(cjk.len() > 2);
    let mut h = H::new_editing(); open_prefs_page(&mut h, 1);
    let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).unwrap().rect;
    let _ = h.click_at(cjk_rect.center());
    assert!(font_menu_is_open(&h.ctx), "open CJK popup");
    let _ = h.idle();
    let pr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).expect("CJK popup");
    // Row 1 (DengXian on this host) visually overlaps the Latin font button underneath.
    // The opened CJK popup must own the click; the non-open Latin control must not clear its state.
    let pick = Pos2::new(pr.left() + 70.0, pr.top() + 4.0 + 30.0 + 15.0);
    let _ = h.click_at(pick);
    assert!(!font_menu_is_open(&h.ctx), "click on first CJK row closes popup");
    assert_eq!(h.app.config.font_cjk, cjk[0].1.to_string_lossy(), "mouse click must store the picked CJK path, not Auto");
    assert_eq!(h.app.config.font_latin, "", "click through the CJK popup must not activate the Latin control underneath");
    let txt = painted(&h.settle(3));
    assert!(txt.contains(&cjk[0].0), "selected CJK friendly name should be shown");

    // Reopen, pick a lower row (not merely the first real option) to exercise row mapping.
    let _ = h.click_at(cjk_rect.center());
    assert!(font_menu_is_open(&h.ctx), "reopen CJK popup");
    let _ = h.idle();
    let pr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).unwrap();
    let third = Pos2::new(pr.left() + 70.0, pr.top() + 4.0 + 3.0 * 30.0 + 15.0);
    let _ = h.click_at(third);
    assert_eq!(h.app.config.font_cjk, cjk[2].1.to_string_lossy(), "third visible row selects third CJK option");
    assert!(painted(&h.settle(3)).contains(&cjk[2].0));

    // Selecting Auto explicitly still works and clears the override.
    let _ = h.click_at(cjk_rect.center()); let _ = h.idle();
    let pr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).unwrap();
    let _ = h.click_at(Pos2::new(pr.left() + 70.0, pr.top() + 4.0 + 15.0));
    assert!(h.app.config.font_cjk.is_empty(), "clicking Auto clears override");
}

#[test]
fn body_font_size_controls_zoom_from_the_fonts_page() {
    fn find_text(out: &FullOutput, want: &str) -> Option<Rect> {
        fn walk(s: &egui::Shape, want: &str) -> Option<Rect> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == want => Some(Rect::from_min_size(t.pos, t.galley.size())),
                egui::Shape::Vec(v) => v.iter().find_map(|x| walk(x, want)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|c| walk(&c.shape, want))
    }
    let mut h = H::new_editing(); open_prefs_page(&mut h, 1);
    let before = h.app.zoom;
    let out = h.settle(3);
    let plus = find_text(&out, "A+").expect("A+ button visible");
    let _ = h.click_at(plus.center());
    let out = h.settle(3);
    assert!(h.app.zoom > before, "clicking A+ must immediately enlarge body zoom: before={before} after={}", h.app.zoom);
    assert!((h.app.config.zoom - h.app.zoom).abs() < 1e-4);
    assert!(painted(&out).contains(&format!("{:.0}%", h.app.zoom * 100.0)));
    let minus = find_text(&out, "A-").expect("A- button visible");
    let _ = h.click_at(minus.center()); let _ = h.settle(2);
    assert!((h.app.zoom - before).abs() < 1e-4, "A- restores previous size");
}
fn text_entries(out: &FullOutput) -> Vec<(String, egui::FontFamily, f32)> {
    fn walk(s: &egui::Shape, v: &mut Vec<(String, egui::FontFamily, f32)>) {
        match s {
            egui::Shape::Text(t) => {
                let fam = t.galley.job.sections.first().map(|x| x.format.font_id.family.clone()).unwrap_or(egui::FontFamily::Proportional);
                let size = t.galley.job.sections.first().map(|x| x.format.font_id.size).unwrap_or(0.0);
                v.push((t.galley.text().to_string(), fam, size));
            }
            egui::Shape::Vec(v2) => for x in v2 { walk(x, v); },
            _ => {}
        }
    }
    let mut v = Vec::new(); for c in &out.shapes { walk(&c.shape, &mut v); } v
}

#[test]
fn open_font_dropdown_renders_each_visible_row_in_its_own_loaded_font_with_samples() {
    use orditex_gui::ui::prefs::font_menu_is_open;
    let mut h = H::new_editing(); open_prefs_page(&mut h, 1);
    let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).unwrap().rect;
    let _ = h.click_at(cjk_rect.center()); let _ = h.idle(); let out = h.idle();
    let entries = text_entries(&out);
    // The shared library contains CJK-capable and Latin-only faces. Each visible row renders a sample in
    // its own preview font; Chinese sample only for CJK-capable faces, English sample for the rest.
    let cjk_samples: Vec<_> = entries.iter().filter(|(t, f, _)| (t == "永字八法 Aa" || t == "Aa Bb Mm 123") && matches!(f, egui::FontFamily::Name(n) if n.starts_with("orditex-preview-"))).collect();
    assert!(cjk_samples.len() >= 5, "visible rows must each render a sample in their own preview font: {:?}", entries.iter().filter(|(t,_,_)| t.starts_with("永字") || t.starts_with("Aa Bb")).collect::<Vec<_>>());
    assert!(entries.iter().any(|(t, f, _)| t == "Aa Bb Mm 123" && matches!(f, egui::FontFamily::Name(n) if n.starts_with("orditex-preview-"))), "first visible rows on this host are Latin-only faces and show the English sample instead of tofu");
    // The paint list may contain the same sample twice (e.g. an overlay redraw); dedupe identical text+family pairs before checking distinctness.
    let mut pairs: Vec<(String, String)> = cjk_samples.iter().map(|(t, f, _)| (t.clone(), format!("{f:?}"))).collect();
    pairs.sort(); pairs.dedup();
    let names: Vec<_> = pairs.iter().map(|(_, f)| f.clone()).collect();
    assert!(names.len() >= 5 && names.len() == pairs.len(), "each visible row uses its own distinct preview family: {names:?}");
    assert!(entries.iter().any(|(t, f, _)| t == &cjk_font_files_test_first() && matches!(f, egui::FontFamily::Name(n) if n.starts_with("orditex-preview-"))), "font name label itself is drawn with that row's font");
    let latin_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_latin"))).unwrap().rect;
    let _ = h.click_at(latin_rect.center());
    if !font_menu_is_open(&h.ctx) { let _ = h.click_at(latin_rect.center()); }
    assert!(font_menu_is_open(&h.ctx), "Latin popup should be open");
    let _ = h.idle(); let _ = h.idle(); let out = h.idle();
    let entries = text_entries(&out);
    let latin_samples: Vec<_> = entries.iter().filter(|(t, f, _)| t == "Aa Bb Mm 123" && matches!(f, egui::FontFamily::Name(n) if n.starts_with("orditex-preview-"))).collect();
    assert!(latin_samples.len() >= 5, "visible Latin rows must each render an English sample in their own preview font");
    let mut pairs: Vec<(String, String)> = latin_samples.iter().map(|(t, f, _)| (t.clone(), format!("{f:?}"))).collect(); pairs.sort(); pairs.dedup();
    let names: Vec<_> = pairs.iter().map(|(_, f)| f.clone()).collect();
    assert!(names.len() >= 5 && names.len() == pairs.len(), "each visible Latin row uses its own distinct preview family: {names:?}");
}
fn cjk_font_files_test_first() -> String { orditex_gui::fonts::selectable_font_files()[0].0.clone() }
#[test]
fn choosing_latin_font_actually_changes_rendered_body_latin_and_zoom_changes_glyph_size() {
    let mut h = H::new_editing();
    let latin = orditex_gui::fonts::latin_font_files();
    let lookup = |file: &str| latin.iter().find(|(_, p)| p.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case(file))).map(|(_, p)| p.clone());
    let arial = lookup("arial.ttf").expect("Windows Arial regular");
    let courier = lookup("cour.ttf").expect("Windows Courier New regular");
    let body = egui::FontFamily::Name("body".into());
    let width = |ctx: &egui::Context, text: &str| ctx.fonts(|f| f.layout_no_wrap(text.to_string(), egui::FontId::new(24.0, body.clone()), theme::ink()).size().x);
    orditex_gui::fonts::install_tuned(&h.ctx, None, Some(&arial), false); let _ = h.idle();
    let w_arial = width(&h.ctx, "iiiiii WWWWWW mmmmmm 12345");
    let zh_arial = width(&h.ctx, "永远的中文正文");
    orditex_gui::fonts::install_tuned(&h.ctx, None, Some(&courier), false); let _ = h.idle();
    let w_courier = width(&h.ctx, "iiiiii WWWWWW mmmmmm 12345");
    assert!(zh_arial > 20.0, "Chinese glyphs must still fall back to CJK font when Latin is selected explicitly");
    assert!((w_arial - w_courier).abs() > 1.0, "Latin body must really use the selected font: Arial={w_arial}, Courier={w_courier}");
    // Rendered editor glyph size responds to the font-size control, not just the model field.
    orditex_gui::fonts::install_tuned(&h.ctx, None, None, false); let _ = h.idle();
    open_prefs_page(&mut h, 1);
    let out = h.settle(2);
    let rendered_size = |out: &FullOutput| -> f32 {
        fn walk(s: &egui::Shape) -> Option<f32> {
            match s {
                egui::Shape::Text(t) if t.galley.text().contains("body") => Some(t.galley.job.sections.first().map(|x| x.format.font_id.size).unwrap_or(0.0)),
                egui::Shape::Vec(v) => v.iter().find_map(walk), _ => None,
            }
        }
        out.shapes.iter().find_map(|c| walk(&c.shape)).unwrap_or(0.0)
    };
    let small = rendered_size(&out); assert!(small > 0.0, "editor body galley visible while prefs open");
    fn text_rect(out: &FullOutput, want: &str) -> Option<Rect> { fn walk(s: &egui::Shape, w: &str) -> Option<Rect> { match s { egui::Shape::Text(t) if t.galley.text() == w => Some(Rect::from_min_size(t.pos, t.galley.size())), egui::Shape::Vec(v) => v.iter().find_map(|x| walk(x, w)), _ => None } } out.shapes.iter().find_map(|c| walk(&c.shape, want)) }
    let plus = text_rect(&out, "A+").unwrap(); let _ = h.click_at(plus.center()); let out = h.settle(3);
    let big = rendered_size(&out);
    assert!(big > small + 0.5, "A+ must visibly enlarge editor glyphs: {small} -> {big}");
    let minus = text_rect(&out, "A-").unwrap(); let _ = h.click_at(minus.center()); let out = h.settle(3);
    let back = rendered_size(&out);
    assert!((back - small).abs() < 0.3, "A- restores glyph size: {small} -> {big} -> {back}");
}

#[test]
fn first_tab_has_rounded_top_left_corner_after_sidebar_toggle_reserve() {
    let mut h = H::new_editing();
    let out = h.settle(4);
    let tab = h.ctx.read_response(egui::Id::new(("tab", 0))).expect("first tab hit rect").rect;
    fn walk(s: &egui::Shape, tab: Rect, found: &mut Option<egui::Rounding>) {
        match s {
            egui::Shape::Rect(r) if (r.rect.min - tab.min).length() < 0.6 && (r.rect.max - tab.max).length() < 0.6 => { *found = Some(r.rounding); }
            egui::Shape::Vec(v) => for x in v { walk(x, tab, found); },
            _ => {}
        }
    }
    let mut rounding = None; for c in &out.shapes { walk(&c.shape, tab, &mut rounding); }
    let r = rounding.expect("active first tab outer rect shape must be painted");
    assert!(r.nw > 0.0, "first tab top-left corner must be rounded now that < button no longer touches it: {r:?}");
    assert_eq!(r.nw, r.ne, "first tab left/right top radii match: {r:?}");
    assert_eq!((r.sw, r.se), (0.0, 0.0), "tab stays open toward the page below: {r:?}");
}
// ============================================================ UI isolation: overlay wheel + scrollbar pointer capture
#[test]
fn prefs_font_dropdown_wheel_never_scrolls_editor_underneath() {
    use orditex_gui::ui::prefs::font_menu_is_open;
    let mut h = H::new_editing();
    let long: String = (0..260).map(|i| format!("第{i:03}行 正文内容用于滚动隔离测试。\n")).collect();
    h.app.doc_mut().buffer = DocBuffer::from_text(long);
    h.app.doc_mut().scroll = 0.0;
    h.settle(3);
    open_prefs_page(&mut h, 1);
    let cjk_rect = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("cjk anchor").rect;
    let _ = h.click_at(cjk_rect.center());
    assert!(font_menu_is_open(&h.ctx));
    let _ = h.idle();
    let pr = h.ctx.memory(|m| m.area_rect(egui::Id::new(("font_menu_popup", "font_cjk")))).expect("font popup");
    let editor_before = h.app.doc().scroll;
    let (cursor_before, anchor_before) = { let d = h.app.doc(); (d.cursor, d.anchor) };
    let pt = pr.center();
    let _ = h.frame(vec![Event::PointerMoved(pt)]);
    let _ = h.frame(vec![Event::PointerMoved(pt), Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: Vec2::new(0.0, -6.0), modifiers: Modifiers::NONE }]);
    let _ = h.idle(); let _ = h.idle();
    assert!(font_menu_is_open(&h.ctx), "wheel keeps dropdown open");
    let anchor_after = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("cjk anchor after").rect;
    assert_eq!(anchor_after, cjk_rect, "wheel over the open dropdown must not scroll the Preferences page behind it");
    assert_eq!(h.app.doc().scroll, editor_before, "wheel over font dropdown must not scroll editor underneath");
    let (cursor_after, anchor_after) = { let d = h.app.doc(); (d.cursor, d.anchor) };
    assert_eq!((cursor_after, anchor_after), (cursor_before, anchor_before), "menu wheel must not alter editor selection");
}

#[test]
fn dragging_editor_scrollbar_into_text_scrolls_without_changing_cursor_or_selection() {
    let mut h = H::new_editing();
    let long: String = (0..260).map(|i| format!("第{i:03}行 拖动滚动条时不应选中这一行。\n")).collect();
    h.app.doc_mut().buffer = DocBuffer::from_text(long);
    { let d = h.app.doc_mut(); d.scroll = 0.0; d.cursor = 0; d.anchor = Some(0); }
    h.settle(3);
    let rect = h.app.last_editor_rect;
    assert!(rect.height() > 100.0);
    let start = Pos2::new(rect.right() - 15.0, rect.top() + 12.0); // inside the full 16px bar hit band, not the right-14 band
    let _ = h.frame(vec![Event::PointerMoved(start)]); let _ = h.idle();
    let _ = h.frame(vec![h.button(start, true)]); let _ = h.idle();
    let inside = Pos2::new(rect.center().x, rect.top() + 132.0);
    let _ = h.frame(vec![Event::PointerMoved(start + Vec2::new(0.0, 6.0))]); let _ = h.idle();
    let _ = h.frame(vec![Event::PointerMoved(inside)]); let _ = h.idle(); let _ = h.idle();
    let d = h.app.doc();
    assert!(d.scroll > 0.0, "dragging the scrollbar must still scroll with pointer moving into the page (scroll={})", d.scroll);
    assert_eq!(d.cursor, 0, "scrollbar drag must not move the text cursor into the page");
    assert_eq!(d.anchor, Some(0), "scrollbar drag must not create/extend a text selection");
    let _ = h.frame(vec![h.button(inside, false)]); let _ = h.settle(2);
    let d = h.app.doc();
    assert_eq!((d.cursor, d.anchor), (0, Some(0)), "releasing over the page does not turn the scrollbar gesture into a text selection");
}

#[test]
fn wrapped_editor_text_respects_right_page_margin_and_scrollbar() {
    let mut h = H::new_editing();
    // Reproduce the reported proportional pairing: Song-style CJK (STSong) + Times New Roman Latin.
    let (song, times) = (std::path::Path::new(r"C:\Windows\Fonts\STSONG.TTF"), std::path::Path::new(r"C:\Windows\Fonts\times.ttf"));
    if song.is_file() && times.is_file() { orditex_gui::fonts::install_tuned(&h.ctx, Some(song), Some(times), true); let _ = h.idle(); }
    let paragraph = "雨夜的灯下，她把信纸慢慢折好，又在封口处画了一只小船。海风从窗缝里钻进来，钟声走过长街，故事仍在一行一行继续。";
    let long = format!("# 长街来信\n\n{}\n\n{}", paragraph.repeat(7), paragraph.repeat(5));
    h.app.doc_mut().buffer = DocBuffer::from_text(long);
    h.app.doc_mut().scroll = 0.0;
    h.app.wrap = true;
    let _ = h.settle(4);
    let rect = h.app.last_editor_rect;
    assert!(rect.width() > 300.0, "editor rect {rect:?}");
    let out = h.idle();
    fn walk(shape: &egui::Shape, rect: Rect, max_right: &mut f32, rows: &mut Vec<f32>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(rect) && t.galley.text().chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
                    *max_right = max_right.max(r.right());
                    rows.push(r.top());
                }
            }
            egui::Shape::Vec(v) => for x in v { walk(x, rect, max_right, rows); },
            _ => {}
        }
    }
    let mut max_right = f32::NEG_INFINITY; let mut rows = Vec::new();
    for cs in &out.shapes { walk(&cs.shape, rect, &mut max_right, &mut rows); }
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap()); rows.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    assert!(rows.len() >= 3, "long paragraph should wrap into several visual rows: {rows:?}");
    let clearance = rect.right() - max_right;
    assert!(clearance >= 24.0, "text right edge {max_right} must stay clear of scrollbar and right margin (pane right {})", rect.right());
    assert!(clearance <= h.app.page_margins.right + 2.0 && h.app.page_margins.right - clearance <= 26.0, "text right edge should track configured right margin {} (within ~1.5 chars wrap tolerance), actual clearance={clearance}", h.app.page_margins.right);
}


#[test]
fn arrow_up_on_first_line_goes_to_document_start_and_down_on_last_line_to_end() {
    let mut h = H::new_editing();
    let text = "第一行内容abc\n中间一行\n最后一行结尾xyz";
    h.app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
    h.app.doc_mut().cursor = "第一行".len(); h.app.doc_mut().anchor = Some(2);
    h.settle(2);
    h.tap(Key::ArrowUp); let _ = h.idle();
    assert_eq!(h.app.doc().cursor, 0, "Up on the first line goes to the very beginning");
    assert_eq!(h.app.doc().anchor, None);
    let last_start = text.rfind("最后").unwrap();
    h.app.doc_mut().cursor = last_start + 3; h.app.doc_mut().anchor = None; h.settle(2);
    h.tap(Key::ArrowDown); let _ = h.idle();
    assert_eq!(h.app.doc().cursor, text.len(), "Down on the last line goes to the end of that line/document");
    assert_eq!(h.app.doc().anchor, None);
    let _ = h.idle();
    assert_eq!(h.app.doc().cursor, text.len(), "stays at end on following frames");
}

#[test]
fn arrow_up_down_move_between_wrapped_visual_rows_of_one_logical_line() {
    let mut h = H::new_editing();
    let text = "春夏秋冬风花雪月山海邮局灯塔来信潮汐回音".repeat(28); // one logical line, several visual rows
    h.app.doc_mut().buffer = DocBuffer::from_text(text.clone());
    let original = text.char_indices().nth(4).map(|(b, _)| b).unwrap();
    h.app.doc_mut().cursor = original; h.app.doc_mut().anchor = None;
    h.app.doc_mut().scroll = 0.0;
    h.settle(4);
    let caret0 = h.app.ime_caret.expect("caret rect before vertical move");
    h.tap(Key::ArrowDown); let _ = h.idle();
    let below = h.app.doc().cursor;
    let caret1 = h.app.ime_caret.expect("caret rect after first Down");
    assert!(below > original && below < text.len(), "Down moves into a later wrapped segment of the same logical line, not doc end / next logical line: {original} -> {below}");
    assert_eq!(h.app.doc().buffer.byte_to_line_col(below).unwrap().0, 1, "still logical line 1");
    assert!(caret1.top() > caret0.top() + 5.0, "caret moved down a real visual row: {caret0:?} -> {caret1:?}");
    assert!((caret1.left() - caret0.left()).abs() < 2.0, "vertical move preserves the preferred x column: {caret0:?} -> {caret1:?}");
    h.tap(Key::ArrowUp); let _ = h.idle();
    assert_eq!(h.app.doc().cursor, original, "Up returns to the original wrapped row at the remembered x column");
    let mut downs = 0;
    while h.app.doc().cursor < text.len() && downs < 20 { h.tap(Key::ArrowDown); let _ = h.idle(); downs += 1; }
    assert!(downs >= 2, "fixture must wrap into multiple visual rows");
    assert_eq!(h.app.doc().cursor, text.len(), "Down on the final visual row lands at document end");
    assert_eq!(h.app.doc().buffer.byte_to_line_col(h.app.doc().cursor).unwrap().0, 1);
}
