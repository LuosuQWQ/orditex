//! docs/44 I1 焦点与键盘门控：无头回归。
//!
//! 每个会抢键盘的层（较老四浮层 / 新面板 / 命令面板 / 查找条 / 工程搜索 / 对话框 / 确认框）
//! 打开后向输入队列发键入、Backspace/Delete、Ctrl+Z、Ctrl+D、Alt+↑/↓ 等编辑输入与快捷键：
//! 编辑器文档必须逐字节不变、光标与选区不动；Esc 只关最上层；关闭后键入回到编辑器；
//! IME 组合期间 Esc 不误关；面板打开把焦点给输入框、关闭后交还编辑器。

use std::path::PathBuf;

use egui::{Event, FullOutput, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::{CloseIntent, Document, KeyOwner, LumenApp, ModalLayer};
use lumen_gui::i18n::Lang;
use lumen_gui::theme;
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;
const BASE: &str = "# 第一章\n\n甲乙丙丁\n";

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}
fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}
fn alt() -> Modifiers {
    Modifiers { alt: true, ..Modifiers::NONE }
}

/// 真工程夹具：每用例独占 `target/f44-focus-<pid>/<tag>/`。
fn fixture(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f44-focus-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("第一章.md"), BASE).unwrap();
    std::fs::write(dir.join("第二章.md"), "# 第二章\n\n戊己庚\n").unwrap();
    let _ = Project::create(&dir, "F44 焦点").unwrap();
    dir
}

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    mods: Modifiers,
    dir: PathBuf,
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl H {
    /// 真工程 + 活动文档 = 第一章；先经编辑器键入一个字，让撤销栈非空（Ctrl+Z 泄漏会看得出来）。
    fn fresh(tag: &str) -> Self {
        let dir = fixture(tag);
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.lang = Lang::Zh;
        app.project = Some(Project::open(&dir).unwrap());
        app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
        {
            let d = app.doc_mut();
            d.path = Some(dir.join("第一章.md"));
            d.title = "第一章.md".to_string();
            d.buffer = DocBuffer::from_text(BASE.to_string());
            d.disk_hash = lumen_store::fnv1a64(BASE.as_bytes());
            d.disk_text_hash = None;
            d.dirty = false;
            d.readonly = false;
            d.locked = false;
            d.show_welcome = false;
            d.cursor = BASE.len();
            d.anchor = None;
        }
        let mut h = Self { ctx, app, t: 0.0, mods: Modifiers::NONE, dir };
        h.idle();
        h.idle();
        assert_eq!(h.app.key_owner(), KeyOwner::Editor);
        // 在编辑器里真敲一个字：文档变成 BASE+"起"，撤销栈深度 1。
        h.type_text("起");
        assert_eq!(h.text(), format!("{BASE}起"), "夹具：编辑器里应能正常键入");
        assert_eq!(h.app.doc().cursor, BASE.len() + "起".len());
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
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

    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
        self.idle();
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_string())]);
        self.idle();
    }

    fn paste(&mut self, s: &str) {
        self.frame(vec![Event::Paste(s.to_string())]);
        self.idle();
    }

    fn text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }

    fn bytes(&self) -> Vec<u8> {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec()
    }

    fn snapshot(&self) -> (Vec<u8>, usize, Option<usize>, String) {
        let d = self.app.doc();
        (
            d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec(),
            d.cursor,
            d.anchor,
            self.text(),
        )
    }

    fn is_open(&self, layer: ModalLayer) -> bool {
        self.app.modal_stack().contains(&layer)
    }

    /// 用真实的打开入口把层打开（面板自带方法 / 与菜单相同的状态位 / 真实快捷键）。
    fn open(&mut self, layer: ModalLayer) {
        match layer {
            ModalLayer::About => self.app.about_open = true,
            ModalLayer::Findbar => self.chord(ctrl(), Key::F),
            ModalLayer::Prefs => self.app.prefs_open = true,
            ModalLayer::Shortcuts => self.app.shortcuts_open = true,
            ModalLayer::Crash => self.app.crash_open = true,
            ModalLayer::ImportReport => {
                self.app.import_report = Some(("导入降级报告".into(), "降级 1 处".into(), "细节".into()))
            }
            ModalLayer::History => self.app.history_open_panel(),
            ModalLayer::Trash => self.app.open_trash(),
            ModalLayer::Inspector => self.app.inspector_open_panel(),
            ModalLayer::Collection => self.app.collection_open_panel(),
            ModalLayer::Corkboard => self.app.board_open_panel(),
            ModalLayer::Replace => self.app.replace_open_panel(),
            ModalLayer::Stats => self.app.stats_open_panel(),
            ModalLayer::ProjectSearch => self.chord(ctrl_shift(), Key::F),
            ModalLayer::Palette => self.chord(ctrl(), Key::K),
            other => panic!("open() 不支持确认框/重命名层：{other:?}"),
        }
        self.settle(4);
    }
}

/// 向当前最上层发一整串编辑输入与编辑快捷键：键入、粘贴、退格、删除、方向、全选、
/// 撤销/重做、复制行、上下移段、删行。任何一项漏到编辑器，文档/光标/选区就会变。
fn inject_edit_keys(h: &mut H) {
    h.type_text("x");
    h.paste("粘贴");
    h.tap(Key::Backspace);
    h.tap(Key::Delete);
    h.tap(Key::ArrowDown);
    h.tap(Key::ArrowUp);
    h.chord(ctrl(), Key::A);
    h.chord(ctrl(), Key::Z);
    h.chord(ctrl_shift(), Key::Z);
    h.chord(ctrl(), Key::D);
    h.chord(alt(), Key::ArrowUp);
    h.chord(alt(), Key::ArrowDown);
    h.chord(ctrl_shift(), Key::K);
    h.settle(2);
}

fn assert_no_leak(h: &H, layer: ModalLayer, before: &(Vec<u8>, usize, Option<usize>, String)) {
    let after = h.snapshot();
    assert_eq!(after.0, before.0, "{layer:?} 打开时编辑输入泄漏到了文档（逐字节应不变）");
    assert_eq!(after.3, before.3, "{layer:?} 打开时文档文本变了");
    assert_eq!(after.1, before.1, "{layer:?} 打开时底层光标被移动了");
    assert_eq!(after.2, before.2, "{layer:?} 打开时底层选区被改了");
}

/// 仍是临时浮层/面板的三位老成员（History/Inspector/Collection）。回收站 P3b 已搬到左栏 L1，
/// 不再是模态层；它的键盘规则改由下面 `trash_furniture_is_l1_confirm_is_gated_and_escape_returns_keyboard` 覆盖。
const OLDER_PANELS: [ModalLayer; 3] = [
    ModalLayer::History,
    ModalLayer::Inspector,
    ModalLayer::Collection,
];

const NEW_LAYERS: [ModalLayer; 11] = [
    ModalLayer::Palette,
    ModalLayer::Findbar,
    ModalLayer::ProjectSearch,
    ModalLayer::Replace,
    ModalLayer::Stats,
    ModalLayer::Corkboard,
    ModalLayer::About,
    ModalLayer::Prefs,
    ModalLayer::Shortcuts,
    ModalLayer::Crash,
    ModalLayer::ImportReport,
];

/// 1) 较老三浮层（历史/检查器/合集）：打开后底层光标不再跟着方向键走，
///    编辑输入与快捷键全部被挡住；Esc 关闭；关闭后键入回到编辑器。
///    （回收站已归位为 L1 左栏家具，不在此列——见下方专门用例。）
#[test]
fn older_panels_gate_editor_and_return_focus() {
    for layer in OLDER_PANELS {
        let mut h = H::fresh(&format!("old4-{layer:?}"));
        h.open(layer);
        assert!(h.is_open(layer), "{layer:?} 应已打开");
        assert_eq!(h.app.key_owner(), KeyOwner::Layer(layer), "{layer:?} 应是键盘主人");
        assert_eq!(h.app.esc_target(), Some(layer));
        let before = h.snapshot();

        inject_edit_keys(&mut h);

        assert_no_leak(&h, layer, &before);
        assert!(h.is_open(layer), "{layer:?} 不该被编辑键/方向键关掉");

        // Esc 只关这一层；键盘归还编辑器。
        h.tap(Key::Escape);
        assert!(!h.is_open(layer), "{layer:?}：Esc 应关闭面板");
        assert_eq!(h.app.key_owner(), KeyOwner::Editor, "{layer:?} 关闭后键盘应回编辑器");
        h.type_text("Z");
        assert_eq!(h.text(), format!("{BASE}起Z"), "{layer:?} 关闭后键入应回到编辑器");
    }
}

/// 2) 全部新层（命令面板/查找条/工程搜索/替换/统计/卡片/五个对话框；人物与设定已撤，不在此列也不入栈）：
///    打开后编辑输入与快捷键不落到编辑器，面板自身仍活着；Esc 关闭后键入回到编辑器。
#[test]
fn new_layers_gate_editor_and_return_focus() {
    for layer in NEW_LAYERS {
        let mut h = H::fresh(&format!("new-{layer:?}"));
        h.open(layer);
        assert!(h.is_open(layer), "{layer:?} 应已打开");
        assert_eq!(h.app.key_owner(), KeyOwner::Layer(layer), "{layer:?} 应是键盘主人");
        assert_eq!(h.app.esc_target(), Some(layer));
        let before = h.snapshot();

        inject_edit_keys(&mut h);

        assert_no_leak(&h, layer, &before);
        assert!(h.is_open(layer), "{layer:?} 不该被编辑键/方向键关掉");

        h.tap(Key::Escape);
        assert!(!h.is_open(layer), "{layer:?}：Esc 应关闭面板");
        assert_eq!(h.app.key_owner(), KeyOwner::Editor, "{layer:?} 关闭后键盘应回编辑器");
        h.type_text("Z");
        assert_eq!(h.text(), format!("{BASE}起Z"), "{layer:?} 关闭后键入应回到编辑器");
    }
}

/// 3) Esc 栈：命令面板压在历史之上时，Esc 只关命令面板；再按一次才关历史；
///    键盘逐层归还，最后回到编辑器。
#[test]
fn esc_pops_topmost_layer_only() {
    let mut h = H::fresh("stack-palette-history");
    h.open(ModalLayer::History);
    // 在历史层之上再开命令面板（正常入口 Ctrl+K 在模态层打开时被门控挡住；
    // 这里直接置状态构造两层叠放，验证栈的归属与 Esc 次序）。
    h.app.palette_open = true;
    h.app.palette_query.clear();
    h.app.palette_index = 0;
    h.app.palette_armed = false;
    h.app.palette_focus_pending = true;
    h.settle(4);
    assert_eq!(h.app.modal_stack(), vec![ModalLayer::History, ModalLayer::Palette]);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Palette));
    assert_eq!(h.app.esc_target(), Some(ModalLayer::Palette));

    let before = h.snapshot();
    inject_edit_keys(&mut h);
    assert_no_leak(&h, ModalLayer::Palette, &before);
    assert!(h.is_open(ModalLayer::Palette) && h.is_open(ModalLayer::History));

    // 第一次 Esc：只关最上面的命令面板，历史还在、仍是键盘主人。
    h.tap(Key::Escape);
    assert!(!h.is_open(ModalLayer::Palette), "Esc 应关掉最上面的命令面板");
    assert!(h.is_open(ModalLayer::History), "第一次 Esc 绝不能顺手关掉下面的历史");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::History));
    assert_eq!(h.app.esc_target(), Some(ModalLayer::History));

    // 历史仍挡着编辑器。
    h.type_text("X");
    h.chord(ctrl(), Key::Z);
    h.tap(Key::ArrowDown);
    h.settle(2);
    assert_no_leak(&h, ModalLayer::History, &before);

    // 第二次 Esc：关历史，键盘回到编辑器。
    h.tap(Key::Escape);
    assert!(!h.is_open(ModalLayer::History), "第二次 Esc 应关掉历史");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.type_text("Z");
    assert_eq!(h.text(), format!("{BASE}起Z"), "逐层关闭后键入应回到编辑器");
}

/// 4) 确认框优先于下层：关闭确认压住历史，Esc 只取消确认不动历史、不关文档；
///    IME 组合期间 Esc 归输入法，确认框不关；组合结束后 Esc 才取消。
#[test]
fn close_confirm_sits_above_panels_and_respects_ime() {
    let mut h = H::fresh("confirm-close-over-history");
    h.open(ModalLayer::History);
    h.app.close_confirm = Some(CloseIntent::Tabs);
    h.settle(3);
    assert_eq!(h.app.modal_stack(), vec![ModalLayer::History, ModalLayer::CloseConfirm]);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::CloseConfirm));
    assert_eq!(h.app.esc_target(), Some(ModalLayer::CloseConfirm));

    let before = h.snapshot();
    inject_edit_keys(&mut h);
    assert_no_leak(&h, ModalLayer::CloseConfirm, &before);
    assert!(h.app.close_confirm.is_some(), "编辑键不该关掉确认框");
    assert!(h.is_open(ModalLayer::History), "确认框开着时历史还在下面");

    // IME 组合中：Esc 归输入法，不取消确认、不关历史、不动文档。
    h.app.ime_preedit = "ni".to_string();
    h.app.ime_preedit_egui = "ni".to_string();
    h.tap(Key::Escape);
    assert!(h.app.close_confirm.is_some(), "IME 组合期间 Esc 不该关掉关闭确认框");
    assert!(h.is_open(ModalLayer::History), "IME 组合期间 Esc 不该顺手关历史");
    assert_no_leak(&h, ModalLayer::CloseConfirm, &before);

    // 组合结束：Esc 取消确认（安全项），历史仍在；文档还在、没被当成丢弃。
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.settle(1);
    h.tap(Key::Escape);
    assert!(h.app.close_confirm.is_none(), "组合结束后 Esc 应取消关闭确认");
    assert!(h.is_open(ModalLayer::History), "取消确认不应关掉下层历史");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::History));
    assert_eq!(h.text(), before.3, "取消关闭后文档原样还在");

    // 第二次 Esc 才关历史；关闭后键入回编辑器。
    h.tap(Key::Escape);
    assert!(!h.is_open(ModalLayer::History));
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.type_text("Z");
    assert_eq!(h.text(), format!("{BASE}起Z"));
}

/// 5) 「全部替换」确认压住查找条：Esc 先取消确认、查找条仍在；IME 组合中 Esc 两者都不关。
#[test]
fn replace_all_confirm_sits_above_findbar() {
    let mut h = H::fresh("confirm-replace-all");
    h.open(ModalLayer::Findbar);
    h.app.find_confirm_all = true;
    h.settle(3);
    assert_eq!(h.app.modal_stack(), vec![ModalLayer::Findbar, ModalLayer::ReplaceAllConfirm]);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::ReplaceAllConfirm));
    assert!(ModalLayer::ReplaceAllConfirm.dismissible_on_esc());

    let before = h.snapshot();
    inject_edit_keys(&mut h);
    assert_no_leak(&h, ModalLayer::ReplaceAllConfirm, &before);
    assert!(h.app.find_confirm_all && h.app.find_open, "编辑键不该关掉确认或查找条");

    h.app.ime_preedit = "pin".to_string();
    h.app.ime_preedit_egui = "pin".to_string();
    h.tap(Key::Escape);
    assert!(h.app.find_confirm_all, "IME 组合期间 Esc 不该取消全部替换确认");
    assert!(h.app.find_open, "IME 组合期间 Esc 不该关查找条");

    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.settle(1);
    h.tap(Key::Escape);
    assert!(!h.app.find_confirm_all, "Esc 应先取消全部替换确认");
    assert!(h.app.find_open, "取消确认后查找条仍开着（只关最上面一层）");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Findbar));

    // 查找条仍挡编辑器；再 Esc 才关它。
    let before_find = h.snapshot();
    h.type_text("不会进正文");
    h.settle(2);
    assert_no_leak(&h, ModalLayer::Findbar, &before_find);
    h.tap(Key::Escape);
    assert!(!h.app.find_open);
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.type_text("Z");
    assert_eq!(h.text(), format!("{BASE}起Z"));
}

/// 6) 磁盘冲突确认不可被 Esc 误关（必须明确三选一）；它同样挡住下面的编辑输入。
#[test]
fn conflict_confirm_is_topmost_and_not_dismissed_by_esc() {
    assert!(!ModalLayer::ConflictConfirm.dismissible_on_esc());
    let mut h = H::fresh("confirm-conflict");
    h.open(ModalLayer::History);
    h.app.doc_mut().conflict = true;
    h.settle(3);
    assert_eq!(h.app.modal_stack(), vec![ModalLayer::History, ModalLayer::ConflictConfirm]);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::ConflictConfirm));
    let before = h.snapshot();
    inject_edit_keys(&mut h);
    h.tap(Key::Escape);
    assert_no_leak(&h, ModalLayer::ConflictConfirm, &before);
    assert!(h.app.doc().conflict, "磁盘冲突必须明确选择，Esc 不该把它关掉");
    assert!(h.is_open(ModalLayer::History), "Esc 不该越过冲突确认去关历史");
}

/// 7) IME 组合期间 Esc 不误关任何自绘层；组合结束后 Esc 恢复关闭。
#[test]
fn ime_composition_blocks_esc_on_every_layer() {
    let mut layers: Vec<ModalLayer> = OLDER_PANELS.to_vec();
    layers.extend(NEW_LAYERS.iter().copied());
    for layer in layers {
        let mut h = H::fresh(&format!("ime-{layer:?}"));
        h.open(layer);
        assert!(h.is_open(layer));
        let before = h.snapshot();
        // 无头环境没有真 IME：预编辑串两处都设，编辑器每帧从 ime_preedit_egui 续上。
        h.app.ime_preedit = "yu'ye".to_string();
        h.app.ime_preedit_egui = "yu'ye".to_string();
        h.tap(Key::Escape);
        assert!(h.is_open(layer), "{layer:?}：IME 组合期间 Esc 不该关闭面板");
        assert_eq!(h.app.key_owner(), KeyOwner::Layer(layer), "{layer:?}：组合期间键盘仍归它");
        h.tap(Key::ArrowDown);
        h.tap(Key::Backspace);
        assert_no_leak(&h, layer, &before);
        // 组合结束：Esc 恢复关闭。
        h.app.ime_preedit.clear();
        h.app.ime_preedit_egui.clear();
        h.settle(1);
        h.tap(Key::Escape);
        assert!(!h.is_open(layer), "{layer:?}：组合结束后 Esc 应正常关闭");
        h.type_text("Z");
        assert_eq!(h.text(), format!("{BASE}起Z"), "{layer:?}：关闭后键入应回编辑器");
    }
}

/// 8) 焦点请求与归还：带输入框的层打开时把 egui 焦点给输入框；关闭后焦点清掉、键盘回编辑器。
#[test]
fn input_layers_take_focus_and_return_it_to_editor() {
    for layer in [
        ModalLayer::Palette,
        ModalLayer::Findbar,
        ModalLayer::ProjectSearch,
        ModalLayer::Replace,
    ] {
        let mut h = H::fresh(&format!("focus-{layer:?}"));
        h.open(layer);
        assert!(h.is_open(layer));
        assert!(
            h.ctx.memory(|m| m.focused()).is_some(),
            "{layer:?} 打开后应把焦点交给面板里的输入框"
        );
        let before = h.snapshot();
        h.type_text("x");
        h.settle(1);
        assert_no_leak(&h, layer, &before);
        h.tap(Key::Escape);
        assert!(!h.is_open(layer), "{layer:?}：Esc 应关闭");
        h.settle(2);
        assert_eq!(h.app.key_owner(), KeyOwner::Editor);
        assert!(
            h.ctx.memory(|m| m.focused()).is_none(),
            "{layer:?} 关闭后层里残留的 egui 焦点应已交还（实际 {:?}）",
            h.ctx.memory(|m| m.focused())
        );
        h.type_text("Z");
        assert_eq!(h.text(), format!("{BASE}起Z"), "{layer:?}：关闭后键入应进编辑器");
    }
}

/// 9) 历史层自己的 Ctrl+Z（撤销刚发生的快照恢复，docs/44 §4）保留，但不恢复成全局泄漏：
///    历史开着、没有发生恢复时 Ctrl+Z 不碰文档；恢复之后同一条 Ctrl+Z 才撤销这次恢复。
/// 9) P3b：回收站归位为左栏 Binder 文件夹节点（L1 家具）。
///    - 仅展开节点：不占 modal_stack / 仍是 Editor 键盘主人，正文照常键入；Esc 不收起节点；
///    - 进入两段式永久删除确认：才暂由 Trash 层困住编辑输入（文档逐字节不变）；IME 组合期 Esc 不误退；
///    - Esc 只退确认（节点仍开、磁盘不动），下一帧键盘回编辑器，键入照常落到正文。
#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/两段确认 UI 不再露出；底层 trash API 保留"]
fn trash_furniture_is_l1_confirm_is_gated_and_escape_returns_keyboard() {
    use lumen_gui::sidebar::actions;
    use lumen_gui::ui::trash::TrashConfirm;
    use lumen_store::TrashStore;

    let mut h = H::fresh("trash-l1");
    assert!(actions::delete_row(&mut h.app, "第二章.md", 2.0), "夹具：先删一篇让回收站有条目：{:?}", h.app.last_error);
    let entry_id = TrashStore::new(&h.dir).list().unwrap()[0].id.clone();
    h.app.open_trash();
    h.settle(4);
    assert!(h.app.trash_open, "open_trash 应展开左栏节点");
    assert!(h.app.sidebar_open && h.app.sidebar.mode() == lumen_gui::sidebar::Mode::Binder, "open_trash 应调出工程左栏");
    assert_eq!(h.app.modal_stack(), Vec::<ModalLayer>::new(), "L1 家具展开本身不进模态/Esc 栈");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "打开回收站不抢编辑器键盘");
    assert_eq!(h.app.esc_target(), None);

    // 展开着照常写作：键入/粘贴/撤销/方向都归编辑器
    h.type_text("写");
    h.idle();
    assert_eq!(h.text(), format!("{BASE}起写"), "回收站展开时编辑器应照常接收键入");
    // Esc 在 L1 无浮层可退时不收起节点、不夺键盘
    h.tap(Key::Escape);
    assert!(h.app.trash_open, "L1 的 Esc 不该收起回收站节点");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);

    // 进入两段式永久删除确认：只有这时暂收键盘
    h.app.trash_confirm = Some(TrashConfirm::Purge(entry_id.clone()));
    h.settle(2);
    assert_eq!(h.app.modal_stack(), vec![ModalLayer::Trash], "确认态暂由 Trash 层持有键盘");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Trash));
    assert_eq!(h.app.esc_target(), Some(ModalLayer::Trash));
    let before = h.snapshot();
    inject_edit_keys(&mut h);
    assert_no_leak(&h, ModalLayer::Trash, &before);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(entry_id.clone())), "编辑键不该动确认态");
    assert!(h.app.trash_open);

    // IME 组合期间 Esc 不误退确认；组合结束后 Esc 才取消确认并归还键盘，节点仍开、磁盘条目仍在
    h.app.ime_preedit = "yu'ye".to_string();
    h.app.ime_preedit_egui = "yu'ye".to_string();
    h.tap(Key::Escape);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(entry_id.clone())), "IME 组合期 Esc 不该取消确认");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Trash));
    h.tap(Key::ArrowDown);
    h.tap(Key::Backspace);
    assert_no_leak(&h, ModalLayer::Trash, &before);
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.settle(1);
    h.tap(Key::Escape);
    assert!(h.app.trash_confirm.is_none(), "Esc 应先退掉未确认的永久删除");
    assert!(h.app.trash_open, "Esc 只退确认，不收起回收站节点、不关侧栏");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "退确认后键盘应回编辑器");
    assert_eq!(h.app.modal_stack(), Vec::<ModalLayer>::new());
    assert_eq!(TrashStore::new(&h.dir).list().unwrap().len(), 1, "取消掉的永久删除不得删盘");
    h.type_text("Z");
    assert_eq!(h.text(), format!("{BASE}起写Z"), "退确认后键入应回到编辑器");
}

#[test]
fn history_undo_restore_shortcut_is_layer_owned() {
    let mut h = H::fresh("history-undo-armed");
    // 直接在工程里造一份快照（早于当前内容）。
    let store = lumen_store::SnapshotStore::new(&h.dir);
    let snap = store.create("第一章.md", "更早的版本\n", Some("手动")).unwrap();
    h.open(ModalLayer::History);
    assert!(h.is_open(ModalLayer::History));
    let before = h.snapshot();
    // 没发生恢复：Ctrl+Z 不该撤销夹具里那一步键入。
    h.chord(ctrl(), Key::Z);
    assert_no_leak(&h, ModalLayer::History, &before);
    // 恢复选中的快照 → 历史层武装它自己的 Ctrl+Z。
    assert!(h.app.history_restore(&snap.id), "应恢复到快照");
    assert_eq!(h.text(), "更早的版本\n");
    h.settle(2);
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.text(), format!("{BASE}起"), "恢复之后历史层的 Ctrl+Z 应撤销整次恢复");
    // 撤销已用掉：再按 Ctrl+Z 不再作用于文档（不泄漏成编辑器的多步撤销）。
    let after_undo = h.snapshot();
    h.chord(ctrl(), Key::Z);
    h.settle(1);
    assert_no_leak(&h, ModalLayer::History, &after_undo);
    // 文档类型与字段自检（防夹具漂移）：Document 仍带着工程路径。
    let _: &Document = h.app.doc();
}
