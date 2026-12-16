//! 全界面文案减脂/术语规范化验收：设置外观/语言启动等表面无已撤废话、短标签与错误仍可见、a11y 保留、状态栏 hover 简短无括注、中英无泄漏。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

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



fn open_prefs_page(h: &mut H, page: u8) {
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page));
    h.app.prefs_open = true;
    let _ = h.settle(12);
}

// ============================================================ C1. 外观页：主题卡只留名称/使用中，右侧只留中性配色样张，自定义区无解释长句
#[test]
fn appearance_surface_shows_only_concise_theme_names_neutral_palette_samples_and_short_validation() {
    let mut h = H::new_editing();
    open_prefs_page(&mut h, 0);
    let out = h.settle(4);
    let txt = painted(&out);
    for want in ["设置", "外观", "宣纸·蓝黑", "夜读·灯下", "青瓷", "牛皮·铅笔", "白纸·黑墨", "原稿·赭石", "● 使用中", "自定四色", "纸", "墨", "强调", "警示", "应用", "示例文字", "正文文字", "次要文字", "强调文字", "主要按钮", "次要按钮", "输入文字", "未选中", "已选中", "标签", "警示文字", "恢复默认"] {
        assert!(txt.contains(want), "外观页缺必要短标签「{want}」：\n{txt}");
    }
    for gone in ["暖纸、蓝黑钢笔水", "朱笔改稿", "安静而有书卷气", "深暖黑纸", "一盏琥珀台灯", "松烟墨", "清凉干净", "手账感", "原教旨", "旧书稿味", "雨夜校稿", "纸很安静", "墨在灯下慢慢干", "第 2 稿", "1,280", "第三章 · 雨夜", "搜索手稿", "保存手稿", "导出副本", "引文出处找不到", "仅本章", "定稿", "草稿", "这四支是你自己选的", "改动任意一支颜色", "其余颜色由它们算出来", "应用这四色", "已朝墨色方向加深", "无需手动处理", "仍可使用；想更稳妥"] {
        assert!(!txt.contains(gone), "外观页仍出现已撤废话/伪故事「{gone}」：\n{txt}");
    }
    let nodes = a11y(&mut h, 5);
    assert!(nodes.iter().any(|n| n.role == "RadioButton" && n.name == "宣纸·蓝黑"), "主题卡读屏名只报标准主题名：{nodes:?}");
    assert!(nodes.iter().all(|n| !n.name.contains("暖纸") && !n.name.contains("钢笔水")), "读屏名字不应再朗读气质描述");
    assert!(nodes.iter().any(|n| n.name == "应用") && nodes.iter().any(|n| n.role == "RadioButton" && n.name == "青瓷"), "a11y 关键控件名字仍在：{nodes:?}");
    let msg = orditex_gui::ui::appearance::syntax_message(2, true);
    assert!(msg.contains("强调需填写 6 位十六进制颜色") && msg.contains("#2F5573") && msg.contains("当前仍使用上一次有效配色"));
    assert!(msg.chars().count() <= 55, "语法错误应短：{msg}");
    assert!(!msg.contains("样张会立刻") && !msg.contains("无需"), "校验提示不带安抚/推销尾句：{msg}");
    let mut e = H::new_editing(); e.app.lang = orditex_gui::i18n::Lang::En; open_prefs_page(&mut e, 0); let out = e.settle(4);
    let area = e.ctx.memory(|m| m.area_rect(egui::Id::new("prefs"))).expect("prefs area"); let txt = texts_in(&out, area).join("\n");
    for want in ["Settings", "Appearance", "Xuan Paper · Blue-Black", "Night Reading · Lamplight", "Celadon", "Kraft · Pencil", "White Paper · Black Ink", "Manuscript · Ochre", "● In use", "Custom colors", "Paper", "Ink", "Accent", "Alert", "Apply", "Sample text", "Body text", "Secondary text", "Accent text", "Primary", "Secondary", "Input text", "Unchecked", "Checked", "Tag", "Alert text"] { assert!(txt.contains(want), "English appearance missing「{want}」:\n{txt}"); }
    for gone in ["Warm paper", "blue-black fountain", "Night proofing", "The paper is quiet", "Ink dries slowly", "Draft 2", "Rainy Night", "Search drafts", "Save drafts", "Export", "Citation not found", "your own four", "The base color", "Errors, danger and destructive marks", "Apply these four", "This paper was too grey", "Nothing else to do"] { assert!(!txt.contains(gone), "English appearance still shows removed copy「{gone}」:\n{txt}"); }
    assert!(!cjk(&txt.replace("中文", "")), "English appearance leaked Chinese:\n{txt}");
}
// ============================================================ C2. 语言与启动 / 保存与恢复 / 崩溃日志 / 导入报告：只留标准短标签
#[test]
fn prefs_language_startup_save_recovery_crash_and_import_use_minimal_standard_labels() {
    let mut h = H::new_editing(); open_prefs_page(&mut h, 2); let out = h.settle(4); let txt = painted(&out);
    for want in ["界面语言", "启动时", "欢迎页", "文件模式", "工程模式", "界面动效", "跟随系统", "轻柔", "关闭", "显示最近工程", "显示最近文件", "保存", "恢复默认"] { assert!(txt.contains(want), "语言与启动缺短标签「{want}」：\n{txt}"); }
    for gone in ["默认文件模式", "空白未命名文档", "默认工程模式", "最近工程，或新建工程", "下次启动生效", "Takes effect", "轻柔：轻微", "不移动正文", "Windows「显示动画」", "关闭后全部即时显示", "只在欢迎页列出", "关闭后立即隐藏", "立即隐藏对应卡片区"] { assert!(!txt.contains(gone), "语言与启动仍出现已撤说明「{gone}」：\n{txt}"); }
    let nodes = a11y(&mut h, 5);
    for name in ["欢迎页", "文件模式", "工程模式", "跟随系统", "轻柔", "关闭", "显示最近工程", "显示最近文件"] { assert!(nodes.iter().any(|n| n.name == name), "a11y 缺选项「{name}」：{nodes:?}"); }
    let mut e = H::new_editing(); e.app.lang = orditex_gui::i18n::Lang::En; open_prefs_page(&mut e, 2); let out = e.settle(4);
    let area = e.ctx.memory(|m| m.area_rect(egui::Id::new("prefs"))).expect("prefs area"); let txt = texts_in(&out, area).join("\n");
    for want in ["Language", "On startup", "Welcome", "File", "Project", "Motion", "Follow Windows", "Gentle", "Off", "Welcome page", "Show recent projects", "Show recent files", "Save", "Reset"] { assert!(txt.contains(want), "English language/startup missing「{want}」:\n{txt}"); }
    for gone in ["File mode (blank", "Project mode (recent", "Takes effect on next launch", "Gentle: brief fades", "never moving document text", "Shown only on the welcome page", "turning one off hides", "blank untitled document", "Default project mode"] { assert!(!txt.contains(gone), "English prefs still shows removed copy「{gone}」:\n{txt}"); }
    assert!(!cjk(&txt.replace("中文", "")), "English prefs leaked Chinese:\n{txt}");
    let mut s = H::new_editing(); open_prefs_page(&mut s, 3); let txt = painted(&s.settle(4));
    for want in ["关闭时", "不保存", "保存会话", "保存会话和窗口布局", "自动保存"] { assert!(txt.contains(want), "保存与恢复缺短标签「{want}」：\n{txt}"); }
    for gone in ["不保存会话", "（关窗也保存）", "关窗也保存"] { assert!(!txt.contains(gone), "保存与恢复仍出现旧括注「{gone}」"); }
    let mut c = H::new_editing(); c.app.crash_open = true; c.app.crash_info = None; let out = c.settle(4); let txt = painted(&out);
    assert!(txt.contains("崩溃日志") && txt.contains("暂无崩溃记录"), "崩溃日志空态应短且清楚：\n{txt}");
    for gone in ["这是好事", "没有崩溃记录", "崩了去哪儿", "根本不知道该找什么"] { assert!(!txt.contains(gone), "崩溃日志仍有旧腔调「{gone}」"); }
    let mut i = H::new_editing(); i.app.import_report = Some(("导入报告".into(), "已导入 1 个文件".into(), "第 2 段：图片无法读取，已跳过。".into())); let out = i.settle(4); let txt = painted(&out);
    for want in ["导入报告", "已导入 1 个文件", "第 2 段：图片无法读取，已跳过。", "关闭"] { assert!(txt.contains(want), "导入报告缺必要信息「{want}」：\n{txt}"); }
    for gone in ["知道了", "哪一段丢了什么", "告诉用户"] { assert!(!txt.contains(gone), "导入报告仍有旧口语「{gone}」"); }
}
// ============================================================ C3. 状态栏 hover：只留控件名，无解释性括号、长度受控；a11y 带当前值仍保留
#[test]
fn statusbar_hover_hints_are_short_control_names_without_parenthetical_explanations_and_a11y_kept() {
    use orditex_gui::ui::statusbar;
    let mut h = H::new_editing(); let _ = h.settle(4);
    for (id, expected) in [("mode", "渲染档位"), ("enc", "编码"), ("eol", "行尾"), ("zoom", "缩放")] {
        let rect = match id { "mode" => h.app.status_hits.mode, "enc" => h.app.status_hits.enc, "eol" => h.app.status_hits.eol, "zoom" => h.app.status_hits.zoom, _ => None }.unwrap_or_else(|| panic!("状态栏缺热区 {id}"));
        let _ = h.frame(vec![Event::PointerMoved(rect.center())]); let _ = h.idle();
        assert_eq!(h.app.status_hits.hover_hint, Some(expected), "{id} hover 只报标准控件名");
        let hint = h.app.status_hits.hover_hint.unwrap();
        assert!(hint.chars().count() <= 8, "{id} hover 过长：{hint}");
        assert!(!hint.contains(['(', ')', '（', '）', '：', '；', '·']), "{id} hover 不应有解释性括号/长注：{hint}");
        assert!(!hint.contains("保存时") && !hint.contains("按它写回") && !hint.contains("左键") && !hint.contains("全显示 /"), "{id} hover 仍有解释尾巴：{hint}");
    }
    assert_eq!(statusbar::stats_hint(true), "写作统计"); assert_eq!(statusbar::stats_hint(false), "Statistics");
    assert_eq!(statusbar::dirty_hint(true), "未保存的改动 · 点击保存");
    for s in [statusbar::stats_hint(true), statusbar::stats_hint(false), statusbar::dirty_hint(true)] { assert!(!s.contains(['（', '）']), "非显然动作短提示不带括号：{s}"); assert!(s.chars().count() <= 16); }
    let out = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]); let txt = painted(&out);
    for want in ["UTF-8", "LF", "100%"] { assert!(txt.contains(want), "状态栏当前值仍显示：缺 {want}"); }
    let nodes = a11y(&mut h, 5);
    assert!(nodes.iter().any(|n| n.name == "编码：UTF-8") && nodes.iter().any(|n| n.name.starts_with("行尾风格：")) && nodes.iter().any(|n| n.name == "缩放：100%"), "状态栏 a11y 仍报控件+当前值：{nodes:?}");
}
// ============================================================ C4. 常用入口：palette/工具栏/关于/卡片/新建工程只留必要标签，关键冲突信息仍在
#[test]
fn palette_toolbar_about_board_and_new_project_drop_explanatory_copy_but_keep_labels_and_accessibility() {
    let pal = orditex_gui::ui::palette::all_items_for_test();
    let get = |id: &str| pal.iter().find(|(pid, _, _)| *pid == id).map(|(_, zh, en)| (*zh, *en)).unwrap();
    assert_eq!(get("ui.detach"), ("在新窗口打开", "Open in new window"));
    assert_eq!(get("ui.render_mode"), ("切换显示档位", "Switch view mode"));
    assert_eq!(get("doc.export_docx"), ("导出为 Word", "Export as Word"));
    assert_eq!(get("doc.import_docx"), ("导入 Word", "Import Word"));
    assert_eq!(get("ui.prefs"), ("首选项", "Preferences"));
    assert_eq!(get("ui.typewriter"), ("打字机模式", "Typewriter mode"));
    assert_eq!(get("view.history"), ("版本历史", "Version history"));
    assert_eq!(get("edit.project_replace"), ("项目内替换", "Replace in project"));
    assert_eq!(get("view.health"), ("工程体检 / 备份", "Project health & backup"));
    for removed in ["doc.close", "fmt.inline_code", "ui.import_report"] { assert!(!pal.iter().any(|(id, _, _)| *id == removed), "已撤入口 {removed} 不应留在 palette"); }
    for (id, zh, en) in &pal { assert!(!zh.contains(['（', '）']), "palette {id} 中文仍带解释性括号：{zh}"); assert!(!en.contains(['(', ')']), "palette {id} 英文仍带解释性括号：{en}"); assert!(!cjk(en), "palette {id} 英文夹中文：{en}"); assert!(!zh.contains("同一进程") && !zh.contains("全库替换")); }
    let mut h = H::new_editing(); let _ = h.settle(4); let nodes = a11y(&mut h, 5);
    let tb = |prefix: &str| nodes.iter().find(|n| n.role == "Button" && n.name.starts_with(prefix)).map(|n| n.name.clone());
    let bold = tb("粗体").expect("工具栏应有粗体按钮 a11y 名");
    assert!(bold.contains("Ctrl+Shift+B") && !bold.contains(['（', '）', '(', ')']), "粗体提示应为「粗体 Ctrl+Shift+B」短式：{bold}");
    for prefix in ["撤销", "重做", "斜体", "删除线", "行内代码", "无序列表", "有序列表"] { if let Some(name) = tb(prefix) { assert!(!name.contains(['（', '）', '(', ')']), "{prefix} 工具栏提示不应带括注：{name}"); assert!(name.chars().count() <= 24, "{prefix} 提示过长：{name}"); } }
    // 快捷键一览：全部动作说明只留标准名，无解释性括号/操作补充；实际面板保持标准标题与常见项。
    for sc in orditex_gui::shortcuts::ALL { assert!(!sc.zh.contains(['（', '）', '(', ')']), "快捷键 {} 中文仍有括注：{}", sc.id, sc.zh); assert!(!sc.en.contains(['(', ')']), "快捷键 {} 英文仍有括注：{}", sc.id, sc.en); assert!(!cjk(sc.en), "快捷键 {} 英文夹中文", sc.id); }
    let get_sc = |id: &str| orditex_gui::shortcuts::ALL.iter().find(|s| s.id == id).unwrap();
    assert_eq!(get_sc("view.typewriter").zh, "打字机模式"); assert_eq!(get_sc("view.history").zh, "版本历史"); assert_eq!(get_sc("view.inspector").zh, "检查器"); assert_eq!(get_sc("view.board").zh, "卡片"); assert_eq!(get_sc("edit.project_replace").zh, "项目内替换"); assert_eq!(get_sc("nav.close_find").zh, "关闭查找");
    let mut sk = H::new_editing(); sk.app.shortcuts_open = true; let txt = painted(&sk.settle(4));
    for want in ["快捷键", "新建文本文件", "打开文件", "撤销", "重做", "粗体", "折叠/展开侧栏", "命令面板", "切换界面语言"] { assert!(txt.contains(want), "快捷键面板缺标准动作名「{want}」：\n{txt}"); }
    let mut a = H::new_editing(); a.app.lang = orditex_gui::i18n::Lang::Zh; a.app.about_open = true; let txt = painted(&a.settle(4));
    assert!(txt.contains("关于 orditex") && txt.contains("本地 Markdown 编辑器") && txt.contains("构建"));
    for gone in ["一个写东西用的编辑器", "Rust + egui", "纯本地"] { assert!(!txt.contains(gone), "关于浮层仍有旧文案「{gone}」：\n{txt}"); }
    use orditex_gui::ui::corkboard::{MainView, all_archived_copy, all_missing_copy, empty_project_copy, hint_text, no_project_copy};
    assert_eq!(MainView::Editor.tip(true), "正文视图"); assert_eq!(MainView::Editor.tip(false), "Editor view"); assert_eq!(MainView::Corkboard.tip(true), "卡片视图"); assert_eq!(MainView::Corkboard.tip(false), "Corkboard view");
    let (_, d) = no_project_copy(true); assert_eq!(d, "先打开或新建一个工程。");
    let (_, d) = empty_project_copy(true); assert!(d.chars().count() <= 20 && d.contains("Binder"), "{d}");
    let (_, d) = all_archived_copy(false); assert!(d.chars().count() <= 44 && d.contains("archive"), "{d}");
    assert!(all_missing_copy(true).chars().count() <= 25 && all_missing_copy(false).chars().count() <= 70);
    assert!(!hint_text(orditex_gui::ui::corkboard::BoardView::Corkboard, true).contains(['（', '）']), "卡片操作提示去括注");
    assert!(hint_text(orditex_gui::ui::corkboard::BoardView::Corkboard, true).contains("Esc 返回"));
    let base = root("copy-new-project"); let mut n = H::new(); n.app.config.last_new_project_parent = Some(base.to_string_lossy().into_owned()); n.app.new_project(&n.ctx); let out = n.settle(4); let txt = painted(&out);
    for want in ["新建 Orditex 工程", "工程名称", "保存位置", "选择其他位置…", "将创建", base.join("未命名工程.orditex").display().to_string().as_str(), "新建工程", "取消"] { assert!(txt.contains(want), "新建工程缺关键标签/预览「{want}」：\n{txt}"); }
    for gone in ["给新工程起个名字", "旧工程不会被改动", "没写 .orditex 会自动补上", "不会重复追加", "无需", "这是好事"] { assert!(!txt.contains(gone), "新建工程仍有重复说明「{gone}」"); }
    std::fs::create_dir_all(base.join("未命名工程.orditex")).unwrap(); n.app.new_project_dlg.name = "未命名工程.orditex".into(); n.app.new_project_dlg.auto_suggested = None; let out = n.settle(3); let txt = painted(&out);
    for want in ["已存在同名工程或文件", "建议改用 未命名工程（1）.orditex", "使用建议名"] { assert!(txt.contains(want), "新建冲突关键信息不得被减掉「{want}」：\n{txt}"); }
    let _ = std::fs::remove_dir_all(&base);
}