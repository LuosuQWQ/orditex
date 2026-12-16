//! 外观预设库：用户命名保存 + 内置可隐藏/恢复 + 持久化/重启/删除 fallback/a11y/键盘。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, ViewportCommand};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::Project;
use orditex_gui::config::{Config, ThemeCustom};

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
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 1800.0))), time: Some(self.t), predicted_dt: DT as f32, modifiers: self.mods, events, focused: true, ..Default::default() };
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
fn rect_fills(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(shape: &egui::Shape, buf: &mut Vec<(Rect, egui::Color32)>) { match shape { egui::Shape::Rect(r) => buf.push((r.rect, r.fill)), egui::Shape::Vec(v) => for s in v { walk(s, buf); }, _ => {} } }
    let mut buf = Vec::new(); for cs in &out.shapes { walk(&cs.shape, &mut buf); } buf
}

impl H {
    fn right_click_at(&mut self, p: Pos2) {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
    }
}





fn open_prefs_page(h: &mut H, page: u8) { h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page)); h.app.prefs_open = true; let _ = h.settle(12); }
static PRESET_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn guard() -> std::sync::MutexGuard<'static, ()> { PRESET_LOCK.lock().unwrap_or_else(|e| e.into_inner()) }
fn fresh_appdata(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("orditex-theme-presets-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).unwrap();
    unsafe { std::env::set_var("LOCALAPPDATA", &root); std::env::remove_var("ORDITEX_NO_CONFIG_WRITE"); }
    root
}
fn reset_theme() { theme::set_mode(orditex_gui::theme::Mode::Light); assert!(theme::set_preset(theme::DEFAULT_PRESET)); }
fn start(tag: &str) -> H {
    let _ = fresh_appdata(tag); reset_theme(); let mut h = H::new_editing(); h.app.persist_to_disk = true; open_prefs_page(&mut h, 0); h
}
impl H {
    fn hits(&self) -> orditex_gui::ui::appearance::AppearanceHits { orditex_gui::ui::appearance::hits(&self.ctx).expect("appearance hits") }
    fn set_hex(&mut self, i: usize, text: &str) {
        let rect = self.hits().hex[i]; assert!(rect.width() > 0.0);
        let _ = self.click_at(rect.center());
        assert!(self.ctx.memory(|m| m.has_focus(egui::Id::new(("f43_appearance_hex", i)))));
        self.chord(ctrl(), Key::A); self.type_text(text); let _ = self.settle(2);
    }
    fn delete_preset(&mut self, id: &str) { let r = self.hits().delete_presets.iter().find(|(k, _)| k == id).unwrap_or_else(|| panic!("no delete hit {id}")).1; let _ = self.click_at(r.center()); let _ = self.settle(3); }
    fn save_preset_open(&mut self) { let r = self.hits().save_preset; let _ = self.click_at(r.center()); let _ = self.settle(3); }
    fn type_name_and_save(&mut self, name: &str) { let id = egui::Id::new(("f43_appearance_preset_name", 0)); let _ = id; self.type_text(name); self.tap(Key::Enter); let _ = self.settle(3); }
}


// ============================================================ 1. 保存命名用户预设：新卡同一网格、使用中、实际生效、自动修正生效值、JSON落盘/重启回读
#[test]
fn save_named_user_preset_appears_in_same_tray_applies_effective_colors_and_survives_restart() {
    let _g = guard();
    let mut h = start("save");
    let hits = h.hits(); assert_eq!(hits.user_presets.len(), 0);
    for i in 0..6 { assert!(hits.presets[i].width() > 0.0 && hits.tray.contains_rect(hits.presets[i]), "默认六张内置卡都在托盘同一容器内"); }
    assert_eq!(hits.restore_builtins, Rect::NOTHING, "无隐藏内置时不显示恢复按钮");
    h.set_hex(2, "#F4E98C"); // 浅柠檬黄强调 → 自动加深后的 effective 才允许保存
    let raw = theme::ThemeSpec::from_hex4("#FBF8F3", "#2A241E", "#F4E98C", "#8E443D").unwrap();
    let expected = theme::validate(raw, orditex_gui::theme::Mode::Light).adjusted.expect("应有自动修正值");
    assert_ne!(expected.accent, raw.accent);
    h.save_preset_open();
    assert!(orditex_gui::ui::appearance::preset_form_open(&h.ctx), "点保存为预设展开内联命名行");
    assert!(h.ctx.memory(|m| m.has_focus(egui::Id::new("f43_appearance_preset_name"))), "名称输入自动聚焦");
    let out = h.idle(); let txt = painted(&out);
    let hits = h.hits(); assert!(hits.preset_name.width() > 120.0 && hits.preset_confirm.width() > 0.0 && hits.preset_cancel.width() > 0.0);
    assert!(txt.contains("保存为预设") && txt.contains("保存") && txt.contains("取消"));
    h.type_text("夕照手记"); h.tap(Key::Enter); let _ = h.settle(3);
    assert_eq!(h.app.config.theme_user_presets.len(), 1, "Enter 保存一个用户预设");
    let u = h.app.config.theme_user_presets[0].clone();
    assert_eq!((u.id.as_str(), u.name.as_str()), ("user-1", "夕照手记"));
    assert_eq!(u.colors, ThemeCustom::from_spec(expected), "保存的是自动修正后的有效四色，不是原始浅黄");
    assert_eq!(theme::preset_id(), "user-1", "保存后用户卡立即使用中"); assert_eq!(theme::active_user_id(), Some("user-1"));
    assert_eq!(theme::current_spec(), expected); assert_eq!(theme::accent(), expected.accent, "全局真实应用该配色");
    assert_eq!(h.app.config.theme_active_user.as_deref(), Some("user-1")); assert_eq!(h.app.config.theme_custom, Some(ThemeCustom::from_spec(expected)));
    assert!(!orditex_gui::ui::appearance::preset_form_open(&h.ctx), "保存后收起输入");
    let out = h.settle(2); let txt = painted(&out); let hits = h.hits();
    assert_eq!(hits.user_presets.len(), 1); let (uid, card) = &hits.user_presets[0]; assert_eq!(uid, "user-1");
    assert!(hits.tray.contains_rect(*card), "用户预设卡排在上方同一个托盘容器中");
    assert!(card.top() > hits.presets[5].bottom() - 1.0 && (card.width() - hits.presets[0].width()).abs() < 0.1 && (card.height() - hits.presets[0].height()).abs() < 0.1, "同纸墨卡尺寸，排在六张内置之后：{card:?}");
    assert!(txt.contains("夕照手记") && txt.contains("● 使用中") && txt.contains("已保存为预设"), "新卡名/使用中/短回执真实可见：\n{txt}");
    assert!(hits.delete_presets.iter().any(|(id, r)| id == "user-1" && card.contains_rect(*r)), "用户卡有低调删除热区");
    // 配置真实 JSON 临时目录落盘回读。
    let cfg_path = Config::path().unwrap(); assert!(cfg_path.starts_with(std::env::var("LOCALAPPDATA").unwrap()), "只写临时配置：{cfg_path:?}");
    let raw_json: serde_json::Value = serde_json::from_slice(&std::fs::read(&cfg_path).unwrap()).unwrap();
    assert_eq!(raw_json["theme_user_presets"][0]["name"], "夕照手记"); assert_eq!(raw_json["theme_user_presets"][0]["id"], "user-1");
    let disk = Config::load(); assert_eq!(disk.theme_user_presets, h.app.config.theme_user_presets); assert_eq!(disk.theme_active_user.as_deref(), Some("user-1")); assert_eq!(disk.theme_preset, "user-1");
    assert_eq!(disk.theme_custom.as_ref().and_then(|c| c.to_spec()), Some(expected));
    // 模拟重启：清运行时回默认，再 apply_config(disk) → 找到用户预设并应用保存的四色、active 仍对应用户卡。
    reset_theme(); assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET); theme::apply_config(&disk);
    assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::active_user_id(), Some("user-1")); assert_eq!(theme::current_spec(), expected);
    // 重启后真实 UI：新 H 沿用临时配置环境，用户卡仍标使用中。
    let mut h2 = H::new_editing(); h2.app.config = Config::load(); h2.app.persist_to_disk = true; open_prefs_page(&mut h2, 0);
    let out = h2.settle(2); let txt = painted(&out); let hits2 = h2.hits();
    assert_eq!(hits2.user_presets.len(), 1); assert!(txt.contains("夕照手记") && txt.contains("● 使用中")); assert_eq!(theme::preset_id(), "user-1");
}

// ============================================================ 2. 名称/颜色校验：空、空白、超长、控制字符、重名（内置中英/已有用户忽略大小写）、上限、非法色不落盘保持输入
#[test]
fn invalid_names_or_colors_are_rejected_inline_without_writing_and_keep_input() {
    use orditex_gui::config::{validate_user_preset_name, ThemeNameError, ThemeUserPreset, MAX_USER_THEME_PRESETS};
    let _g = guard();
    assert_eq!(validate_user_preset_name("", &[]), Err(ThemeNameError::Empty));
    assert_eq!(validate_user_preset_name("  \t ", &[]), Err(ThemeNameError::Empty));
    assert_eq!(validate_user_preset_name("甲\n乙", &[]), Err(ThemeNameError::Control));
    assert_eq!(validate_user_preset_name(&"长".repeat(25), &[]), Err(ThemeNameError::TooLong));
    assert_eq!(validate_user_preset_name("青瓷", &[]), Err(ThemeNameError::Duplicate));
    let en = theme::presets()[0].name_en; assert_eq!(validate_user_preset_name(&en.to_uppercase(), &[]), Err(ThemeNameError::Duplicate), "内置英文显示名忽略大小写冲突 {en}");
    let many: Vec<ThemeUserPreset> = (0..MAX_USER_THEME_PRESETS).map(|i| ThemeUserPreset { id: format!("user-x{i}"), name: format!("名{i}"), colors: ThemeCustom::from_spec(theme::current_spec()) }).collect();
    assert_eq!(validate_user_preset_name("新名字", &many), Err(ThemeNameError::Limit));
    assert_eq!(validate_user_preset_name("  暮色  ", &[]).as_deref(), Ok("暮色"));
    let mut h = start("names");
    let form_open = |h: &H| orditex_gui::ui::appearance::preset_form_open(&h.ctx);
    h.save_preset_open(); assert!(form_open(&h));
    h.tap(Key::Enter); let _ = h.settle(2);
    assert!(form_open(&h) && h.hits().preset_name.width() > 0.0, "空名称错误后表单保持输入");
    let txt = painted(&h.idle()); assert!(txt.contains("预设名称不能为空"), "空名短错误可见：\n{txt}");
    h.type_text("   "); h.tap(Key::Enter);
    let txt = painted(&h.idle()); assert!(txt.contains("预设名称不能为空"), "纯空白 trim 后仍空：\n{txt}");
    h.tap(Key::Escape); assert!(!form_open(&h) && h.app.prefs_open, "Esc 只取消保存行不清空输入后的设置");
    h.save_preset_open(); h.type_text(&"长".repeat(25)); h.tap(Key::Enter);
    let txt = painted(&h.idle()); assert!(txt.contains("最多 24 个字符"), "超长短错误可见：\n{txt}");
    h.tap(Key::Escape); h.save_preset_open(); h.type_text("青瓷"); h.tap(Key::Enter);
    let txt = painted(&h.idle()); assert!(txt.contains("已有同名预设"), "与内置中文名重名拒绝：\n{txt}");
    h.tap(Key::Escape); h.save_preset_open(); h.type_text(&theme::presets()[1].name_en.to_uppercase()); h.tap(Key::Enter);
    let txt = painted(&h.idle()); assert!(txt.contains("已有同名预设"), "与内置英文名忽略大小写重名拒绝：\n{txt}");
    assert_eq!(h.app.config.theme_user_presets.len(), 0, "全部非法输入都不保存");
    let cfg_path = Config::path().unwrap(); assert!(!cfg_path.exists(), "校验失败从未落盘任何配置：{cfg_path:?}");
    // 合法但带首尾空白 → trim 保存；再存同名（不同大小写/空白）拒绝且不追加。
    h.tap(Key::Escape); h.save_preset_open(); h.type_text("  Starry Night  "); h.tap(Key::Enter); let _ = h.settle(3);
    assert_eq!(h.app.config.theme_user_presets.len(), 1); assert_eq!(h.app.config.theme_user_presets[0].name, "Starry Night", "名称 trim 后保存");
    assert_eq!(validate_user_preset_name(" starry night ", &h.app.config.theme_user_presets), Err(ThemeNameError::Duplicate), "与已有自定义预设重名忽略大小写/空白拒绝");
    assert_eq!(h.app.config.theme_user_presets.len(), 1);
    assert_eq!(Config::load().theme_user_presets.len(), 1, "磁盘保持仅原有效预设");
    // 语法非法色：保存按钮禁用、短原因可见、不弹表单不写盘。
    let mut b = start("badcolor");
    b.set_hex(2, "#12"); let out = b.settle(3); let txt = painted(&out);
    assert!(txt.contains("修正颜色格式后可保存"), "无效色时保存按钮旁给短原因：\n{txt}");
    let _ = b.click_at(b.hits().save_preset.center()); let _ = b.settle(3);
    assert!(!form_open(&b), "非法颜色时不能展开保存表单"); assert!(b.app.config.theme_user_presets.is_empty());
    assert!(!Config::path().unwrap().exists(), "坏色不写盘");
    // 中文错误与英文错误均有短句。
    for e in [ThemeNameError::Empty, ThemeNameError::TooLong, ThemeNameError::Control, ThemeNameError::Duplicate, ThemeNameError::Limit] {
        let (z, y) = (e.message(true), e.message(false)); assert!(!z.trim().is_empty() && !y.trim().is_empty() && cjk(&z) && !cjk(&y), "双语错误：{z} / {y}");
    }
}

// ============================================================ 3. 多个用户预设：创建顺序排列、点选切换/持久化；编辑自定色切到未保存 custom，不改写已存预设
#[test]
fn multiple_user_presets_order_select_restore_and_custom_edits_never_mutate_saved_ones() {
    let _g = guard();
    let mut h = start("multi");
    let base = theme::current_spec();
    h.save_preset_open(); h.type_text("晨雾"); h.tap(Key::Enter); let _ = h.settle(3);
    assert_eq!(h.app.config.theme_user_presets.len(), 1); let u1 = h.app.config.theme_user_presets[0].clone();
    assert_eq!(u1.colors.to_spec(), Some(base)); assert_eq!(theme::preset_id(), "user-1"); let saved1 = theme::current_spec();
    // 改自定色并应用：从已选用户预设切到未保存 custom；配置活动标记清空，已存用户预设定义不变。
    h.set_hex(2, "#2E7D32"); let hits = h.hits(); let _ = h.click_at(hits.apply_custom.center()); let _ = h.settle(4);
    let expected2 = theme::current_spec(); assert_ne!(expected2, saved1, "应真实改到另一套有效强调色");
    assert_eq!(theme::preset_id(), "custom", "编辑自定色并应用→未保存自定义状态"); assert_eq!(theme::active_user_id(), None);
    assert_eq!(h.app.config.theme_active_user, None); assert_eq!(h.app.config.theme_user_presets[0], u1, "不隐式改写已保存的晨雾预设");
    assert_eq!(h.app.config.theme_user_presets[0].colors.to_spec(), Some(saved1));
    // 保存第二个（用当前有效的绿色系）→ 追加在后，自动成为使用中。
    h.save_preset_open(); h.type_text("晚风"); h.tap(Key::Enter); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_user_presets.len(), 2); let u2 = h.app.config.theme_user_presets[1].clone();
    assert_eq!((u2.id.as_str(), u2.name.as_str()), ("user-2", "晚风")); assert_eq!(u2.colors.to_spec(), Some(expected2));
    assert_eq!(theme::preset_id(), "user-2"); assert_eq!(theme::active_user_id(), Some("user-2")); assert_eq!(theme::current_spec(), expected2);
    let out = h.settle(2); let txt = painted(&out); let hits = h.hits();
    assert_eq!(hits.user_presets.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), vec!["user-1", "user-2"], "按创建顺序排在六张内置之后");
    let (c1, c2) = (hits.user_presets[0].1, hits.user_presets[1].1);
    assert!(hits.tray.contains_rect(c1) && hits.tray.contains_rect(c2)); assert!(c2.left() > c1.right(), "同一行从左到右按创建顺序");
    assert!(c1.top() > hits.presets[5].bottom() - 1.0);
    assert!(txt.contains("晨雾") && txt.contains("晚风") && txt.contains("● 使用中"));
    // 点回第一张用户卡：整套恢复 saved1，第二张定义不变，磁盘记住选择。
    let _ = h.click_at(c1.center()); let _ = h.settle(4);
    assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::active_user_id(), Some("user-1")); assert_eq!(theme::current_spec(), saved1);
    assert_eq!((h.app.config.theme_preset.as_str(), h.app.config.theme_active_user.as_deref()), ("user-1", Some("user-1")));
    assert_eq!(h.app.config.theme_user_presets[1], u2, "选择第一张不改写第二张");
    let out = h.settle(2); let rs = rect_fills(&out); let sel = theme::accent_sel();
    assert!(rs.iter().any(|(r, c)| r == &c1 && *c == sel), "被选用户卡外槽 accent_sel 使用中");
    assert!(!rs.iter().any(|(r, c)| r == &c2 && *c == sel), "未选用户卡不亮使用中");
    let disk = Config::load(); assert_eq!((disk.theme_preset.as_str(), disk.theme_active_user.as_deref()), ("user-1", Some("user-1"))); assert_eq!(disk.theme_user_presets, h.app.config.theme_user_presets);
    // 重启：活动 user-1 四色 saved1。
    reset_theme(); theme::apply_config(&disk); assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::current_spec(), saved1);
    // 点第二张 → expected2；两次保存的颜色互不污染。
    let _ = h.click_at(c2.center()); let _ = h.settle(4);
    assert_eq!(theme::preset_id(), "user-2"); assert_eq!(theme::current_spec(), expected2);
    assert_eq!(h.app.config.theme_user_presets[0].colors.to_spec(), Some(saved1)); assert_eq!(Config::load().theme_user_presets[0].colors.to_spec(), Some(saved1));
}

// ============================================================ 4. 内置预设删除=仅隐藏、活动 fallback、跨重启持久化、恢复六张原顺序/位置且保留当前
#[test]
fn builtin_presets_hide_persist_fallback_and_restore_in_original_order_without_touching_runtime_data() {
    let _g = guard();
    let mut h = start("builtins");
    let ids: Vec<&str> = theme::presets().iter().map(|p| p.id).collect();
    let static_before: Vec<orditex_gui::theme::ThemeSpec> = theme::presets().iter().map(|p| p.light).collect();
    h.delete_preset("qingci"); // 非活动
    assert_eq!(h.app.config.theme_hidden_presets, vec!["qingci".to_string()]);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "删非活动内置不改当前主题");
    assert_eq!(h.hits().presets[2], Rect::NOTHING, "隐藏卡不再占网格槽"); assert!(h.hits().presets[1].width() > 0.0);
    assert!(!painted(&h.idle()).contains("青瓷"));
    assert!(h.hits().restore_builtins.width() > 0.0, "hidden 非空显示恢复内置预设");
    let disk = Config::load(); assert_eq!(disk.theme_hidden_presets, vec!["qingci".to_string()]);
    reset_theme(); theme::apply_config(&disk); assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    // 删当前活动 default：自动切到原顺序下一个可见内置 yedu（跳过已隐藏 qingci）。
    h.delete_preset(ids[0]);
    assert_eq!(theme::preset_id(), ids[1], "活动内置被删→下一个可见内置"); assert_eq!(theme::current_spec(), theme::presets()[1].spec(orditex_gui::theme::Mode::Light));
    assert_eq!((h.app.config.theme_preset.as_str(), h.app.config.theme_custom.is_none(), h.app.config.theme_active_user.is_none()), (ids[1], true, true));
    assert_eq!(h.app.config.theme_hidden_presets, vec![ids[2].to_string(), ids[0].to_string()]);
    h.delete_preset(ids[1]); assert_eq!(theme::preset_id(), ids[3], "继续删活动→跳过所有隐藏找下一个可见（青瓷隐藏→牛皮铅笔）");
    assert_eq!(Config::load().theme_hidden_presets, vec![ids[2], ids[0], ids[1]]);
    // 模拟重启：隐藏仍持久化，不显示已删卡，当前主题 y 仍是持久化的活动 id（牛皮铅笔）。
    reset_theme(); theme::apply_config(&Config::load());
    assert_eq!(theme::preset_id(), ids[3]);
    let mut h2 = H::new_editing(); h2.app.config = Config::load(); h2.app.persist_to_disk = true; open_prefs_page(&mut h2, 0); let out = h2.settle(2); let txt = painted(&out); let hh = h2.hits();
    for &(idx, gone) in &[(0usize, "宣纸·蓝黑"), (1, "夜读·灯下"), (2, "青瓷")] { assert_eq!(hh.presets[idx], Rect::NOTHING, "重启后隐藏卡 {gone} 不显示"); assert!(!txt.contains(gone)); }
    for &(idx, stay) in &[(3usize, "牛皮·铅笔"), (4, "白纸·黑墨"), (5, "原稿·赭石")] { assert!(hh.presets[idx].width() > 0.0 && txt.contains(stay)); }
    assert!(hh.restore_builtins.width() > 0.0);
    // 点恢复：六个全部按原固定顺序/位置回来；当前选择（用户可改为别的）保持。
    let _ = h2.click_at(hits_restore(&h2)); let _ = h2.settle(4);
    assert!(h2.app.config.theme_hidden_presets.is_empty()); assert_eq!(theme::preset_id(), ids[3], "恢复内置不改当前选择"); assert!(Config::load().theme_hidden_presets.is_empty());
    let out = h2.settle(2); let txt = painted(&out); let hh = h2.hits();
    for (i, p) in theme::presets().iter().enumerate() { assert!(hh.presets[i].width() > 0.0 && hh.tray.contains_rect(hh.presets[i]), "恢复第 {i} 张"); assert!(txt.contains(p.name_zh)); }
    for w in hh.presets.windows(2) { assert!(w[1].min.x > w[0].min.x || w[1].min.y > w[0].min.y, "原固定顺序从左上到右下：{:?}", hh.presets); }
    for (i, p) in theme::presets().iter().enumerate() { assert_eq!(p.light, static_before[i], "PRESETS 静态浅色未改"); assert_eq!(p.id, ids[i]); }
    assert_eq!(hh.restore_builtins, Rect::NOTHING, "全部恢复后恢复按钮隐藏");
}
fn hits_restore(h: &H) -> Pos2 { h.hits().restore_builtins.center() }

// ============================================================ 5. 删除 fallback 全路径 / 用户预设真删 / 全部隐藏或无用户极端仍保证可用主题 / 恢复保留用户
#[test]
fn user_preset_delete_fallbacks_all_hidden_extremes_and_restore_preserve_users() {
    let _g = guard();
    let ids: Vec<&str> = theme::presets().iter().map(|p| p.id).collect();
    let mut h = start("fallback");
    // 保存一个用户预设（默认配色即可）→ 当前 user-1；再点回默认内置。
    h.save_preset_open(); h.type_text("保底"); h.tap(Key::Enter); let _ = h.settle(4);
    let saved = theme::current_spec(); assert_eq!(theme::preset_id(), "user-1");
    let default_rect = h.hits().presets[0]; let _ = h.click_at(default_rect.center()); let _ = h.settle(3);
    assert_eq!(theme::preset_id(), ids[0], "点内置卡回到内置，用户预设定义保留");
    // 非活动内置逐个隐藏五个，只留下活动的默认。
    for id in ids.iter().skip(1) { h.delete_preset(id); assert_eq!(theme::preset_id(), ids[0], "删非活动内置不动当前内置"); }
    assert_eq!(h.app.config.theme_hidden_presets.len(), 5); let hh = h.hits();
    for i in 1..6 { assert_eq!(hh.presets[i], Rect::NOTHING); } assert!(hh.presets[0].width() > 0.0 && hh.user_presets.len() == 1);
    // 删除唯一可见且活动的内置：无可见内置 → 自动切到第一个用户预设；六个内置全隐藏仍合法可用，可持久化重启。
    h.delete_preset(ids[0]); let _ = h.settle(4);
    assert_eq!(theme::preset_id(), "user-1", "无可见内置→首个用户预设接管"); assert_eq!(theme::active_user_id(), Some("user-1")); assert_eq!(theme::current_spec(), saved);
    assert_eq!(h.app.config.theme_hidden_presets.len(), 6); assert_eq!(h.app.config.theme_active_user.as_deref(), Some("user-1"));
    let disk = Config::load(); assert_eq!(disk.theme_hidden_presets.len(), 6); assert_eq!(disk.theme_active_user.as_deref(), Some("user-1")); assert_eq!(disk.theme_user_presets.len(), 1);
    reset_theme(); theme::apply_config(&disk); assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::current_spec(), saved);
    assert!(h.hits().restore_builtins.width() > 0.0, "全隐藏时仍有恢复入口");
    let out = h.settle(2); let txt = painted(&out); for p in theme::presets() { assert!(!txt.contains(p.name_zh)); } assert!(txt.contains("保底") && txt.contains("恢复内置预设"));
    // 恢复：六张内置回原顺序，用户预设和当前使用中不变。
    let r = h.hits().restore_builtins.center(); let _ = h.click_at(r); let _ = h.settle(4);
    assert!(h.app.config.theme_hidden_presets.is_empty()); assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::active_user_id(), Some("user-1")); assert_eq!(theme::current_spec(), saved);
    let out = h.settle(2); let txt = painted(&out); let hh = h.hits(); for (i, p) in theme::presets().iter().enumerate() { assert!(hh.presets[i].width() > 0.0 && txt.contains(p.name_zh), "恢复后第{i}张可见"); }
    assert_eq!(hh.user_presets.len(), 1); assert_eq!(h.app.config.theme_user_presets[0].name, "保底");
    // 再存第二个用户预设（活动 user-2）。删非活动 user-1 → 只移除它，活动 user-2 不变；再删活动 user-2 → 有可见内置则回落首个可见内置默认。
    let save_r = h.hits().save_preset; let _ = h.click_at(save_r.center()); let _ = h.settle(3); h.type_text("备选"); h.tap(Key::Enter); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_user_presets.len(), 2); assert_eq!(theme::preset_id(), "user-2");
    h.delete_preset("user-1"); assert_eq!(h.app.config.theme_user_presets.len(), 1); assert_eq!(h.app.config.theme_user_presets[0].id, "user-2"); assert_eq!(theme::preset_id(), "user-2", "删非活动用户预设不改当前");
    h.delete_preset("user-2"); let _ = h.settle(4);
    assert!(h.app.config.theme_user_presets.is_empty()); assert_eq!(theme::preset_id(), ids[0], "活动用户预设删除→回落可见内置默认"); assert_eq!(theme::active_user_id(), None);
    assert!(h.app.config.theme_custom.is_none() && h.app.config.theme_active_user.is_none()); assert!(h.hits().user_presets.is_empty());
    let disk = Config::load(); assert!(disk.theme_user_presets.is_empty()); assert_eq!(disk.theme_preset, ids[0]); assert_eq!(disk.theme_active_user, None);
    // 极端全删：活动用户预设 + 六个内置全被隐藏，删最后一个用户预设且无其它用户 → 恢复默认内置并应用，其它五个仍可恢复。
    let mut z = start("allgone"); z.save_preset_open(); z.type_text("孤本"); z.tap(Key::Enter); let _ = z.settle(4); assert_eq!(theme::preset_id(), "user-1");
    for id in &ids { z.delete_preset(id); assert_eq!(theme::preset_id(), "user-1", "删非活动内置不改活动用户预设"); }
    assert_eq!(z.app.config.theme_hidden_presets.len(), 6); assert!(z.hits().restore_builtins.width() > 0.0);
    z.delete_preset("user-1"); let _ = z.settle(4);
    assert!(z.app.config.theme_user_presets.is_empty()); assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "全删极端→自动恢复默认内置并应用");
    assert_eq!(z.app.config.theme_hidden_presets.len(), 5); assert!(!z.app.config.theme_hidden_presets.iter().any(|h| h == theme::DEFAULT_PRESET)); assert!(z.app.config.theme_custom.is_none());
    let hh = z.hits(); assert!(hh.presets[0].width() > 0.0); for i in 1..6 { assert_eq!(hh.presets[i], Rect::NOTHING); } assert!(hh.restore_builtins.width() > 0.0);
    assert_eq!(Config::load().theme_preset, "", "恢复默认内置按旧约定 theme_preset 空=默认蓝黑"); assert_eq!(Config::load().theme_hidden_presets.len(), 5);
    let r = hh.restore_builtins.center(); let _ = z.click_at(r); let _ = z.settle(4);
    assert!(z.app.config.theme_hidden_presets.is_empty()); let hh = z.hits(); for i in 0..6 { assert!(hh.presets[i].width() > 0.0); } assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
}

// ============================================================ 6. 英文/a11y、自动聚焦、Esc/点外取消、IME 守护、保存行动效 Gentle中间帧→终态/Off首帧终态
#[test]
fn preset_library_english_a11y_focus_escape_outside_ime_and_save_form_motion() {
    use orditex_gui::ui::motion::{enter, Policy, QUICK};
    let _g = guard(); let _ = fresh_appdata("i18n"); reset_theme();
    let mut h = H::new_editing(); h.app.persist_to_disk = true; h.app.lang = orditex_gui::i18n::Lang::En; h.app.motion_override = Some(Policy::Gentle); open_prefs_page(&mut h, 0); let _ = h.settle(30);
    let out = h.idle(); let txt = painted(&out);
    for want in ["Custom colors", "Apply", "Save as preset", "Custom colors"] { assert!(txt.contains(want), "English appearance missing {want}: {txt}"); }
    let nodes = a11y(&mut h, 3);
    assert!(has_node(&nodes, "Button", "Save as preset"), "a11y missing Save as preset: {nodes:?}");
    for p in theme::presets() { assert!(has_node(&nodes, "Button", &format!("Delete preset: {}", p.name_en)), "a11y delete name missing for {}: {nodes:?}", p.name_en); assert!(has_node(&nodes, "RadioButton", p.name_en), "a11y radio {} missing", p.name_en); }
    // Gentle：真实点击保存，表单 tween 有中间透明度→终态；Off 另测首帧终态。
    let save = h.hits().save_preset; let _ = h.frame(vec![Event::PointerMoved(save.center())]); let _ = h.frame(vec![h.button(save.center(), true)]); let _ = h.frame(vec![h.button(save.center(), false)]);
    let fid = egui::Id::new("f43_appearance_save_form"); let mut ps: Vec<f32> = Vec::new();
    for _ in 0..14 { ps.push(enter(&h.ctx, fid, true, QUICK)); let _ = h.idle(); if ps.last().map(|p| *p >= 0.999).unwrap_or(false) { break; } }
    assert!(ps.iter().any(|p| *p > 0.0 && *p < 0.999), "保存行 Gentle 应有中间淡入帧：{ps:?}"); assert!(ps.windows(2).all(|w| w[1] >= w[0] - 1e-4), "保存行淡入单调：{ps:?}");
    assert!(orditex_gui::ui::appearance::preset_form_open(&h.ctx)); assert!(h.ctx.memory(|m| m.has_focus(egui::Id::new("f43_appearance_preset_name"))), "form auto-focused");
    let out = h.idle(); let txt = painted(&out);
    assert!(txt.contains("Preset name") && txt.contains("Save") && txt.contains("Cancel"), "English hints/buttons: {txt}");
    // IME 组合中 Enter/Esc 不保存不取消。
    h.app.ime_preedit = "ye".into(); h.app.ime_preedit_egui = "ye".into();
    let _ = h.frame(vec![h.key_ev(Key::Enter, true, Modifiers::NONE), h.key_ev(Key::Enter, false, Modifiers::NONE)]); let _ = h.settle(2);
    assert!(orditex_gui::ui::appearance::preset_form_open(&h.ctx) && h.app.config.theme_user_presets.is_empty(), "IME composing Enter must not save");
    let _ = h.frame(vec![h.key_ev(Key::Escape, true, Modifiers::NONE), h.key_ev(Key::Escape, false, Modifiers::NONE)]); let _ = h.settle(2);
    assert!(orditex_gui::ui::appearance::preset_form_open(&h.ctx) && h.app.prefs_open, "IME composing Esc must not cancel/close settings");
    h.app.ime_preedit.clear(); h.app.ime_preedit_egui.clear(); let _ = h.idle();
    // Esc：只取消保存行，输入清空，设置仍开。
    h.type_text("Draft Name"); h.tap(Key::Escape); let _ = h.settle(3);
    assert!(!orditex_gui::ui::appearance::preset_form_open(&h.ctx) && h.app.prefs_open, "Esc cancels inline form only");
    assert!(h.app.config.theme_user_presets.is_empty());
    // 重开自动聚焦；点外取消且清空；不残留。
    let save = h.hits().save_preset; let _ = h.click_at(save.center()); let _ = h.settle(12);
    assert!(h.ctx.memory(|m| m.has_focus(egui::Id::new("f43_appearance_preset_name")))); h.type_text("Outside"); let _ = h.click_at(Pos2::new(h.hits().tray.left() + 4.0, h.hits().tray.top() + 4.0)); let _ = h.settle(3);
    assert!(!orditex_gui::ui::appearance::preset_form_open(&h.ctx) && h.app.prefs_open && h.app.config.theme_user_presets.is_empty(), "outside click cancels and does not save");
    // 再开输入英文名保存：成功、回执与卡片英文、a11y 用户删除名；Off 表单首帧满终态。
    let save = h.hits().save_preset; let _ = h.click_at(save.center()); let _ = h.settle(12); h.type_text("Evening Ink"); h.tap(Key::Enter); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_user_presets.len(), 1); assert_eq!(h.app.config.theme_user_presets[0].name, "Evening Ink");
    let out = h.settle(2); let txt = painted(&out);
    assert!(txt.contains("Evening Ink") && txt.contains("● In use") && txt.contains("Saved as preset") && !txt.contains("已保存为预设")); assert_eq!(theme::preset_id(), "user-1");
    let nodes = a11y(&mut h, 3);
    assert!(has_node(&nodes, "Button", "Delete preset: Evening Ink"), "user delete a11y English: {nodes:?}");
    assert!(has_node(&nodes, "Button", "Restore built-in presets") == false);
    // 英文空名错误保持输入（不落新预设）。
    let _ = h.click_at(h.hits().save_preset.center()); let _ = h.settle(12); h.tap(Key::Enter); let _ = h.settle(2);
    let txt = painted(&h.idle()); assert!(txt.contains("Preset name cannot be empty.") && cjk("Preset name cannot be empty.") == false, "English inline validation: {txt}"); assert_eq!(h.app.config.theme_user_presets.len(), 1);
    h.tap(Key::Escape);
    // 删除内置后的英文恢复按钮/a11y。
    h.delete_preset("qingci"); let _ = h.settle(3); let out = h.idle(); let txt = painted(&out);
    assert!(txt.contains("Restore built-in presets") && txt.contains("Evening Ink")); let nodes = a11y(&mut h, 3); assert!(has_node(&nodes, "Button", "Restore built-in presets"), "English restore a11y: {nodes:?}");
    assert_eq!(theme::preset_id(), "user-1", "删非活动内置保留活动用户预设");
    // Off：新表单打开后首帧 enter=1（即时终态），真实绘出英文输入提示/按钮与自动焦点。
    let mut o = H::new_editing(); o.app.persist_to_disk = true; o.app.lang = orditex_gui::i18n::Lang::En; let _ = fresh_appdata("off-form"); reset_theme(); open_prefs_page(&mut o, 0); let _ = o.settle(2);
    let save = o.hits().save_preset; let _ = o.click_at(save.center()); let out = o.idle();
    assert_eq!(enter(&o.ctx, fid, true, QUICK), 1.0, "Off save form first frame terminal"); assert!(orditex_gui::ui::appearance::preset_form_open(&o.ctx));
    assert!(o.ctx.memory(|m| m.has_focus(egui::Id::new("f43_appearance_preset_name")))); let txt = painted(&out);
    assert!(txt.contains("Preset name") && txt.contains("Save") && txt.contains("Cancel"), "Off first frame draws full save row: {txt}");
}

// ============================================================ 7. 写盘失败事务回滚：保存/删除用户/隐藏内置/恢复都只成功才落盘，失败恢复配置+运行时+卡片并可见短错误
#[test]
fn preset_library_persist_failures_roll_back_runtime_config_and_cards() {
    let _g = guard();
    let mut h = start("persist"); let root = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap());
    let blocker = root.join("not-a-directory"); std::fs::write(&blocker, b"x").unwrap();
    // 1) 保存用户预设失败：不新增卡、不切自定义，界面/运行时回滚默认，表单保留名称+短错误。
    unsafe { std::env::set_var("LOCALAPPDATA", &blocker); }
    h.save_preset_open(); h.type_text("不能落下"); h.tap(Key::Enter); let _ = h.settle(4);
    assert!(h.app.config.theme_user_presets.is_empty(), "写盘失败不能留用户预设定义"); assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET); assert_eq!(theme::active_user_id(), None);
    assert!(orditex_gui::ui::appearance::preset_form_open(&h.ctx), "保存失败保留输入可重试");
    let out = h.settle(2); let txt = painted(&out); assert!(txt.contains("保存失败") && txt.contains("原配色已恢复"), "短写盘失败说明可见：\n{txt}");
    assert!(h.hits().user_presets.is_empty()); assert!(!root.join("orditex/config.json").exists(), "失败路径绝无部分 config 残留");
    // 恢复临时配置目录，真实保存一个预设到磁盘，记录字节。
    unsafe { std::env::set_var("LOCALAPPDATA", &root); }
    h.tap(Key::Escape); let _ = h.settle(2); h.save_preset_open(); h.type_text("保留"); h.tap(Key::Enter); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_user_presets.len(), 1); assert_eq!(theme::preset_id(), "user-1"); let saved_spec = theme::current_spec();
    let cfg_file = root.join("orditex/config.json"); let bytes_before = std::fs::read(&cfg_file).unwrap();
    // 2) 删活动用户预设写盘失败：配置/运行时/卡片全回滚，活动仍 user-1。
    unsafe { std::env::set_var("LOCALAPPDATA", &blocker); }
    h.delete_preset("user-1"); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_user_presets.len(), 1, "删除失败保留用户定义"); assert_eq!(theme::preset_id(), "user-1"); assert_eq!(theme::active_user_id(), Some("user-1")); assert_eq!(theme::current_spec(), saved_spec);
    let out = h.settle(2); let txt = painted(&out); assert!(txt.contains("已回滚") && txt.contains("config.json"), "删除失败短回滚说明：\n{txt}");
    let hh = h.hits(); assert_eq!(hh.user_presets.len(), 1); assert!(hh.delete_presets.iter().any(|(id, _)| id == "user-1"), "失败后卡与删除热区仍在");
    // 3) 隐藏内置写盘失败：hidden 回滚空、青瓷卡仍在、活动用户不变。
    h.delete_preset("qingci"); let _ = h.settle(4);
    assert!(h.app.config.theme_hidden_presets.is_empty() && h.hits().presets[2].width() > 0.0 && h.hits().restore_builtins == Rect::NOTHING);
    assert_eq!(theme::preset_id(), "user-1");
    // 4) 先成功隐藏一个内置，再阻断写盘做恢复失败：hidden 保持 [qingci]、恢复按钮/隐藏卡状态回滚、当前仍 user-1。
    unsafe { std::env::set_var("LOCALAPPDATA", &root); } h.delete_preset("qingci"); assert_eq!(h.app.config.theme_hidden_presets, vec!["qingci".to_string()]); let hidden_bytes = std::fs::read(&cfg_file).unwrap();
    unsafe { std::env::set_var("LOCALAPPDATA", &blocker); }
    let rr = h.hits().restore_builtins.center(); let _ = h.click_at(rr); let _ = h.settle(4);
    assert_eq!(h.app.config.theme_hidden_presets, vec!["qingci".to_string()], "恢复失败 hidden 回滚不变"); assert_eq!(theme::preset_id(), "user-1", "当前用户预设保持"); assert!(h.hits().restore_builtins.width() > 0.0 && h.hits().presets[2] == Rect::NOTHING, "界面仍保持隐藏/可恢复状态");
    let out = h.settle(2); let txt = painted(&out); assert!(txt.contains("已回滚") && txt.contains("没有生效"), "恢复失败可见短错误：\n{txt}");
    assert_eq!(std::fs::read(&cfg_file).unwrap(), hidden_bytes, "失败不改磁盘：仍是隐藏青瓷后的有效配置"); assert_ne!(bytes_before, hidden_bytes);
    unsafe { std::env::set_var("LOCALAPPDATA", &root); }
    let disk = Config::load(); assert_eq!(disk.theme_hidden_presets, vec!["qingci".to_string()]); assert_eq!(disk.theme_user_presets.len(), 1); assert_eq!(disk.theme_active_user.as_deref(), Some("user-1"));
}
