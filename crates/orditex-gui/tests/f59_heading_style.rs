//! 段落样式（工具栏下拉与 Ctrl+1..6 快捷键）统一入口与撤销回归：
//! - 工具栏下拉改标题/正文可 Ctrl+Z 撤回、Ctrl+Shift+Z 重做（修复旧 apply_style 裸调 buffer.replace 不进撤销栈）；
//! - Ctrl+1..6 设置标题 1..6、同级再按切回正文、异级直接换级（H1 按 Ctrl+2 → H2）；
//! - 每次格式变更是单个原子撤销步，无多余空撤销步；保留 CRLF 与缩进、只改当前行、不动文本光标语义错误；
//! - 只读/锁定守卫、IME 组合与模态层 / 输入框 / Ctrl+Shift 组合不误触发；shortcuts::ALL 事实源登记完整。

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::shortcuts::{self, Group};
use orditex_gui::theme;

const DT: f64 = 1.0 / 60.0;

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }
fn ctrl_shift() -> Modifiers { Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE } }

struct H { ctx: egui::Context, app: OrditexApp, t: f64, mods: Modifiers }
impl H {
    fn with_text(text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.persist_to_disk = false;
        {
            let d = app.doc_mut();
            d.show_welcome = false;
            d.title = "Style.md".into();
            d.buffer = DocBuffer::from_text(text.to_string());
            d.cursor = 0;
            d.anchor = None;
        }
        let mut h = Self { ctx, app, t: 0.0, mods: Modifiers::NONE };
        h.settle(4);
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
        self.settle(3);
        out
    }
    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event { Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods } }
    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let _ = self.frame(vec![self.key_ev(key, true, mods)]);
        let _ = self.frame(vec![self.key_ev(key, false, mods)]);
        self.mods = Modifiers::NONE;
        self.settle(2);
    }
    fn doc_text(&self) -> String { let d = self.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
    fn cursor_on_line(&mut self, line1: usize, offset_in_line: usize) {
        use orditex_core::TextBuffer;
        let base = self.app.doc().buffer.line_to_byte(line1).unwrap_or(0);
        self.app.doc_mut().cursor = base + offset_in_line;
        self.app.doc_mut().anchor = None;
        self.app.sel_memo = None;
        self.settle(2);
    }
    fn pick_toolbar_style(&mut self, label: &str) {
        let tb = self.app.toolbar_open;
        assert!(tb, "工具栏默认开启");
        let srect = self.ctx.read_response(egui::Id::new("tb_style")).expect("段落样式下拉控件存在").rect;
        let _ = self.click_at(srect.center());
        assert!(self.app.style_menu, "点击后段落样式菜单已打开");
        let _ = self.settle(8);
        let area = self.ctx.memory(|m| m.area_rect(egui::Id::new("tb_style_menu"))).expect("样式菜单 Area 矩形");
        let out = self.idle();
        let pos = text_pos_in(&out, area, label).unwrap_or_else(|| panic!("样式菜单里没找到「{label}」"));
        let _ = self.click_at(pos2_inside_text(&out, area, label, pos));
        assert!(!self.app.style_menu, "选择后样式菜单关闭");
        self.settle(2);
    }
}

fn text_pos_in(out: &FullOutput, area: Rect, label: &str) -> Option<Pos2> {
    fn walk(s: &egui::Shape, area: Rect, label: &str) -> Option<Pos2> {
        match s {
            egui::Shape::Text(t) => {
                if t.galley.text() == label && Rect::from_min_size(t.pos, t.galley.size()).intersects(area) { Some(t.pos) } else { None }
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, area, label)),
            _ => None,
        }
    }
    for cs in &out.shapes {
        if let Some(p) = walk(&cs.shape, area, label) { return Some(p); }
    }
    None
}
fn pos2_inside_text(out: &FullOutput, area: Rect, label: &str, fallback: Pos2) -> Pos2 {
    fn find(s: &egui::Shape, area: Rect, label: &str) -> Option<Pos2> {
        match s {
            egui::Shape::Text(t) => {
                if t.galley.text() == label && Rect::from_min_size(t.pos, t.galley.size()).intersects(area) {
                    Some(Pos2::new(t.pos.x + 4.0, t.pos.y + t.galley.size().y * 0.5))
                } else { None }
            }
            egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, area, label)),
            _ => None,
        }
    }
    for cs in &out.shapes {
        if let Some(p) = find(&cs.shape, area, label) { return p; }
    }
    fallback
}

#[test]
fn ctrl_shortcut_keys_num1_to_num6_explicit_table() {
    let keys = [(Key::Num1, 1u8), (Key::Num2, 2), (Key::Num3, 3), (Key::Num4, 4), (Key::Num5, 5), (Key::Num6, 6)];
    // 1) 正文 → Ctrl+1 → Ctrl+2 → ... → Ctrl+6 → Ctrl+2：逐级替换、切级不残留旧 #
    let mut h = H::with_text("本行正文测试\n第二行不动\n");
    h.cursor_on_line(1, 3);
    for (k, lv) in keys {
        h.chord(ctrl(), k);
        let want = format!("{} 本行正文测试", "#".repeat(lv as usize));
        assert_eq!(h.doc_text(), format!("{want}\n第二行不动\n"), "正文直接按 Ctrl+{lv} 变为标题 {lv}");
    }
    // H6 按 Ctrl+2 → H2；再按 Ctrl+2 → 正文（同键撤销格式）
    h.chord(ctrl(), Key::Num2);
    assert_eq!(h.doc_text(), "## 本行正文测试\n第二行不动\n", "H6 按 Ctrl+2 切换为 H2，只改本行");
    h.chord(ctrl(), Key::Num2);
    assert_eq!(h.doc_text(), "本行正文测试\n第二行不动\n", "H2 重复按 Ctrl+2 切回正文");

    // 2) 每个级别各自按同键都切回正文；H1 按 Ctrl+2 → H2
    for (k, lv) in keys {
        let src = format!("{} 标题文字", "#".repeat(lv as usize));
        let mut h2 = H::with_text(&format!("{src}\n"));
        h2.cursor_on_line(1, 4);
        h2.chord(ctrl(), k);
        assert_eq!(h2.doc_text(), "标题文字\n", "已是标题 {lv} 的行按 Ctrl+{lv} 变回正文（src={src}）");
        h2.chord(ctrl(), Key::Num1);
        assert_eq!(h2.doc_text(), "# 标题文字\n", "正文再按 Ctrl+1 变标题 1");
    }

    // 3) 用户点名场景：对标题 1 按 Ctrl+2 变更为标题 2；对标题 1 按 Ctrl+1 变回正文
    let mut h3 = H::with_text("# 第一章 编剧的目标\n");
    h3.cursor_on_line(1, 5);
    h3.chord(ctrl(), Key::Num2);
    assert_eq!(h3.doc_text(), "## 第一章 编剧的目标\n", "对标题 1 按 Ctrl+2 变为标题 2");
    h3.chord(ctrl(), Key::Num1);
    assert_eq!(h3.doc_text(), "# 第一章 编剧的目标\n", "对标题 2 按 Ctrl+1 变为标题 1");
    h3.chord(ctrl(), Key::Num1);
    assert_eq!(h3.doc_text(), "第一章 编剧的目标\n", "对标题 1 按 Ctrl+1 变回正文");
}

#[test]
fn ctrl_shortcut_undo_redo_exact_atomic_steps() {
    let mut h = H::with_text("原文内容\n");
    h.cursor_on_line(1, 2);
    h.chord(ctrl(), Key::Num1); // step1: "# 原文内容"
    assert_eq!(h.doc_text(), "# 原文内容\n");
    h.chord(ctrl(), Key::Num2); // step2: "## 原文内容"
    assert_eq!(h.doc_text(), "## 原文内容\n");
    h.chord(ctrl(), Key::Num1); // step3: "# 原文内容"
    assert_eq!(h.doc_text(), "# 原文内容\n");

    h.chord(ctrl(), Key::Z); // undo step3
    assert_eq!(h.doc_text(), "## 原文内容\n", "第 1 次 Ctrl+Z 回到上一步 ## ");
    h.chord(ctrl(), Key::Z); // undo step2
    assert_eq!(h.doc_text(), "# 原文内容\n", "第 2 次 Ctrl+Z 回到上一步 # ");
    h.chord(ctrl(), Key::Z); // undo step1
    assert_eq!(h.doc_text(), "原文内容\n", "第 3 次 Ctrl+Z 回到最初正文（恰好 3 步、无空撤销步）");
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), "原文内容\n", "第 4 次 Ctrl+Z 不应再多撤销出别的东西");

    h.chord(ctrl_shift(), Key::Z); // redo 1
    assert_eq!(h.doc_text(), "# 原文内容\n", "重做第 1 步");
    h.chord(ctrl_shift(), Key::Z); // redo 2
    assert_eq!(h.doc_text(), "## 原文内容\n", "重做第 2 步");

    // 正文菜单「撤销」/ app.undo_last() 同样一步撤回
    h.app.undo_last();
    assert_eq!(h.doc_text(), "# 原文内容\n", "undo_last() 也一步撤回样式变更");
}

#[test]
fn toolbar_dropdown_change_heading_is_undoable_and_redoable() {
    let mut h = H::with_text("需要设置标题的文字\n");
    h.cursor_on_line(1, 4);

    // 真实鼠标点击工具栏段落样式下拉 → 选「标题 2」
    h.pick_toolbar_style("标题 2");
    assert_eq!(h.doc_text(), "## 需要设置标题的文字\n", "工具栏下拉选中「标题 2」写入 ## 前缀");

    // 真实 Ctrl+Z 撤回（修复前这里撤不掉！）
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), "需要设置标题的文字\n", "工具栏改标题后按 Ctrl+Z 必须撤回为正文");

    // 真实 Ctrl+Shift+Z 重做
    h.chord(ctrl_shift(), Key::Z);
    assert_eq!(h.doc_text(), "## 需要设置标题的文字\n", "重做后恢复为标题 2");

    // 下拉选「正文」剥掉标题前缀，再 Ctrl+Z 撤回恢复标题 2
    h.pick_toolbar_style("正文");
    assert_eq!(h.doc_text(), "需要设置标题的文字\n", "下拉选正文去掉标题标记");
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), "## 需要设置标题的文字\n", "正文→标题操作也能用 Ctrl+Z 撤回");

    // 工具栏菜单调用同样覆盖：列表前缀换成标题前缀可一步撤回
    let mut h2 = H::with_text("- 列表项甲\n");
    h2.cursor_on_line(1, 3);
    h2.app.apply_toolbar_paragraph_style(3);
    assert_eq!(h2.doc_text(), "### 列表项甲\n", "旧列表标记替换成标题 3，不残留 `- `");
    assert!(h2.app.doc().undo.can_undo(), "存在可撤销记录");
    h2.app.undo_last();
    assert_eq!(h2.doc_text(), "- 列表项甲\n", "一步撤销恢复原来的列表行");
}

#[test]
fn keyboard_preserves_crlf_indent_other_lines_and_ignores_stale_sel_memo() {
    let mut h = H::with_text("第一行\r\n  ## 第二行\r\n第三行\r\n");
    // 把光标放到第 2 行正文里，同时塞一个第 1 行的陈旧 sel_memo（键盘快捷键绝不能误改 sel_memo 的旧行）
    let line2_start = h.app.doc().buffer.line_to_byte(2).unwrap();
    h.app.doc_mut().cursor = line2_start + 2 + 3 + 3; // "  ## " 之后的中文位置（保证字节在字符边界：取 line(2) 内字符边界）
    h.cursor_on_line(2, 6); // 落在第二行内
    h.app.sel_memo = Some((0, 3)); // 伪造旧选区指向第 1 行

    h.chord(ctrl(), Key::Num3);
    assert_eq!(h.doc_text(), "第一行\r\n  ### 第二行\r\n第三行\r\n", "只改光标所在行、替换旧标记、保留缩进与 CRLF、忽略旧 sel_memo");
    let l2s = h.app.doc().buffer.line_to_byte(2).unwrap();
    assert!(h.app.doc().cursor >= l2s + 6, "设为新标题后光标落在新标记之后（{} >= {}）", h.app.doc().cursor, l2s + 6);

    h.chord(ctrl(), Key::Num3); // 切回正文
    assert_eq!(h.doc_text(), "第一行\r\n  第二行\r\n第三行\r\n", "同键切回正文保留缩进与 CRLF、其它行不动");

    // 下拉路径允许用 sel_memo：选区选中第 1 行后模拟焦点到工具栏导致 selection 清空，sel_memo 仍在
    let mut h2 = H::with_text("第一行文字\n第二行文字\n");
    h2.app.doc_mut().cursor = 0;
    h2.app.doc_mut().anchor = Some("第一行文字".len());
    h2.settle(2);
    h2.app.doc_mut().anchor = None;
    // selection() 已清空，但编辑器 sel_memo 逻辑在真实点击工具栏时保留：这里显式设定并点下拉
    h2.app.sel_memo = Some((0, "第一行文字".len()));
    h2.app.apply_toolbar_paragraph_style(2);
    assert_eq!(h2.doc_text(), "## 第一行文字\n第二行文字\n", "工具栏路径用 sel_memo 应用到原选中行");
}

#[test]
fn guards_for_modal_ime_locked_readonly_and_shift_combinations() {
    // Ctrl+Shift+1 不得触发
    let mut h = H::with_text("普通行\n");
    h.cursor_on_line(1, 2);
    h.chord(ctrl_shift(), Key::Num1);
    assert_eq!(h.doc_text(), "普通行\n", "Ctrl+Shift+1 不误触发标题 1");

    // IME 组合中不得触发
    h.app.ime_preedit = "zhongwen".into();
    h.chord(ctrl(), Key::Num1);
    assert_eq!(h.doc_text(), "普通行\n", "输入法组合中按 Ctrl+1 不改标题（留给 IME）");
    h.app.ime_preedit.clear();
    h.settle(2);

    // 模态层（首选项）打开时键盘归模态层，不得改正文
    h.app.prefs_open = true;
    h.settle(3);
    h.chord(ctrl(), Key::Num1);
    assert_eq!(h.doc_text(), "普通行\n", "首选项模态打开时 Ctrl+1 不落到正文标题");
    h.app.prefs_open = false;
    h.settle(3);

    // 锁定文档：工具栏与快捷键都拒绝，并给出可见提示（在后续 UI 帧把 last_error 消费成 toast 之前检查）
    h.app.doc_mut().locked = true;
    h.app.apply_toolbar_paragraph_style(1);
    assert_eq!(h.doc_text(), "普通行\n", "锁定文档不被工具栏改格式");
    assert!(h.app.last_error.is_some(), "锁定拒绝写入可见错误提示");
    h.app.last_error = None;
    h.chord(ctrl(), Key::Num1);
    assert_eq!(h.doc_text(), "普通行\n", "锁定文档不被快捷键改格式");
    h.app.doc_mut().locked = false;
    h.app.last_error = None;

    // 只读文档：拒绝修改且不产生撤销步
    h.app.doc_mut().readonly = true;
    h.app.apply_toolbar_paragraph_style(1);
    h.chord(ctrl(), Key::Num1);
    assert_eq!(h.doc_text(), "普通行\n", "只读文档不被修改格式");
    h.app.doc_mut().readonly = false;

    // 恢复原正常态还能正常改、正常撤（确保守卫是动态的，不是把功能永久关掉）
    h.chord(ctrl(), Key::Num4);
    assert_eq!(h.doc_text(), "#### 普通行\n");
    h.chord(ctrl(), Key::Z);
    assert_eq!(h.doc_text(), "普通行\n");
}

#[test]
fn shortcuts_fact_source_and_dropdown_hints_show_ctrl1_to_6() {
    for lv in 1..=6u8 {
        let id = format!("fmt.h{lv}");
        assert_eq!(shortcuts::hint(&id), format!("Ctrl+{lv}"), "快捷键事实源 {id} 对应 Ctrl+{lv}");
        let sc = shortcuts::ALL.iter().find(|s| s.id == id).unwrap();
        assert_eq!(sc.group, Group::Edit, "{id} 归属编辑组");
        assert_eq!(sc.zh, format!("标题 {lv}"));
        assert_eq!(sc.en, format!("Heading {lv}"));
        assert_eq!(sc.keys, format!("Ctrl+{lv}"));
    }

    // 下拉菜单里画出 Ctrl+1..Ctrl+6 提示文字
    let mut h = H::with_text("行\n");
    h.app.style_menu = true;
    h.app.style_menu_at = -100.0;
    let _ = h.settle(8);
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("tb_style_menu"))).expect("样式菜单 area");
    let out = h.idle();
    let mut texts = Vec::new();
    fn walk(s: &egui::Shape, area: Rect, acc: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => if Rect::from_min_size(t.pos, t.galley.size()).intersects(area) { acc.push(t.galley.text().to_string()); },
            egui::Shape::Vec(v) => for x in v { walk(x, area, acc); },
            _ => {}
        }
    }
    for cs in &out.shapes { walk(&cs.shape, area, &mut texts); }
    for lv in 1..=6u8 {
        let want = format!("Ctrl+{lv}");
        assert!(texts.contains(&want), "样式下拉右侧应显示键位提示 {want}：{texts:?}");
    }
}
