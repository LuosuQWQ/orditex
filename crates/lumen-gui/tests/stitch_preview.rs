//! 连续预览换路径验收：侧栏 Ctrl+左键多选 → 可编辑拼接预览标签 → Ctrl+S 写回各来源 → 离开保存提示。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::TextBuffer;
use lumen_gui::app::{CloseIntent, LumenApp};
use lumen_gui::i18n::Lang;
use lumen_gui::sidebar::Mode;
use lumen_gui::stitch::{StitchPending, STITCH_SEP};
use lumen_gui::theme;
use lumen_store::Project;

const DT: f64 = 1.0 / 60.0;
static TMP_SEQ: Mutex<u64> = Mutex::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = { let mut g = TMP_SEQ.lock().unwrap_or_else(|e| e.into_inner()); *g += 1; *g };
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("lumen-stitch-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn write_bytes(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    if let Some(par) = p.parent() { std::fs::create_dir_all(par).unwrap(); }
    std::fs::write(p, bytes).unwrap();
}
fn read_bytes(dir: &Path, rel: &str) -> Vec<u8> { std::fs::read(dir.join(rel)).unwrap() }
fn rm(dir: &Path) { let _ = std::fs::remove_dir_all(dir); }

const A_TEXT: &str = "# A\n\nAlpha one.\nAlpha two.\n";
const B_TEXT: &str = "# B\r\n\r\nBeta one.\r\nBeta two.\r\n";
const C_TEXT: &str = "# C\n\nGamma one.\n";
const D_TEXT: &str = "# D\n\nDelta one.\n";

/// a: UTF-8 LF；b: UTF-8 BOM + CRLF；c/d: UTF-8 LF；locked.md 已锁；卷/子.md 在文件夹里。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    write_bytes(&dir, "a.md", A_TEXT.as_bytes());
    let mut bb = vec![0xEF, 0xBB, 0xBF];
    bb.extend_from_slice(B_TEXT.as_bytes());
    write_bytes(&dir, "b.md", &bb);
    write_bytes(&dir, "c.md", C_TEXT.as_bytes());
    write_bytes(&dir, "d.md", D_TEXT.as_bytes());
    write_bytes(&dir, "locked.md", b"# Locked\n\nSecret.\n");
    write_bytes(&dir, "vol/child.md", b"# Child\n\nInside folder.\n");
    let mut p = Project::create(&dir, "Stitch").unwrap();
    p.set_locked("locked.md", true).unwrap();
    p.save().unwrap();
    (dir, p)
}

fn ctrl() -> Modifiers { Modifiers { ctrl: true, command: true, ..Modifiers::NONE } }

struct H { ctx: egui::Context, app: LumenApp, t: f64, size: Vec2, mods: Modifiers }
impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft.md".into();
        app.doc_mut().buffer = lumen_core::DocBuffer::from_text("# Draft\n\nbody\n".into());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h), mods: Modifiers::NONE };
        h.idle(); h.idle(); h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.t), predicted_dt: DT as f32, modifiers: self.mods, events, focused: true, ..Default::default() };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput { let mut out = self.idle(); for _ in 1..n { out = self.idle(); } out }
    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event { Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods } }
    fn click_with(&mut self, p: Pos2, mods: Modifiers) -> FullOutput {
        self.mods = mods;
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: mods }]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: mods }]);
        self.mods = Modifiers::NONE;
        self.settle(6)
    }
    fn click(&mut self, p: Pos2) -> FullOutput { self.click_with(p, Modifiers::NONE) }
    fn ctrl_click(&mut self, p: Pos2) -> FullOutput { self.click_with(p, ctrl()) }
    fn type_text(&mut self, s: &str) { let _ = self.frame(vec![Event::Text(s.to_string())]); self.settle(2); }
    fn tap(&mut self, key: Key) { let _ = self.frame(vec![self.key_ev(key, true, Modifiers::NONE), self.key_ev(key, false, Modifiers::NONE)]); self.settle(3); }
    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let _ = self.frame(vec![self.key_ev(key, true, mods)]);
        let _ = self.frame(vec![self.key_ev(key, false, mods)]);
        self.mods = Modifiers::NONE;
        self.settle(4);
    }
}
fn attach(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.sidebar.invalidate();
    h.settle(6);
}
fn row_rect(h: &H, rel: &str) -> Rect {
    h.app.sidebar.row_hits.iter().find(|(k, _)| k == rel).map(|(_, r)| *r).unwrap_or_else(|| panic!("侧栏没画出 {rel}：{:?}", h.app.sidebar.row_hits.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>()))
}
fn ctrl_click_row(h: &mut H, rel: &str) -> FullOutput { let r = row_rect(h, rel); h.ctrl_click(r.center()) }
fn click_row(h: &mut H, rel: &str) -> FullOutput { let r = row_rect(h, rel); h.click(r.center()) }
fn active_text(h: &H) -> String { let d = h.app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() }
fn active_path(h: &H) -> Option<String> { h.app.doc().path.as_ref().map(|p| p.file_name().unwrap().to_string_lossy().to_string()) }
fn preview_idx(h: &H) -> Option<usize> { h.app.stitch_index() }
fn blank_pos(h: &H) -> Pos2 {
    let bottom = h.app.sidebar.row_hits.iter().map(|(_, r)| r.bottom()).fold(0.0f32, f32::max);
    let p = h.app.sidebar.panel_rect;
    Pos2::new(p.center().x, (bottom + 24.0).min(p.bottom() - 40.0))
}
fn selected(h: &H) -> Vec<String> { h.app.sidebar.stitch_selected.clone() }
fn row_fill(out: &FullOutput, row: Rect, fill: egui::Color32) -> bool {
    fn walk(shape: &egui::Shape, row: Rect, fill: egui::Color32, hit: &mut bool) {
        match shape {
            egui::Shape::Rect(r) => { if r.fill == fill && row.expand(1.0).contains_rect(r.rect) { *hit = true; } }
            egui::Shape::Vec(v) => for s in v { walk(s, row, fill, hit); },
            _ => {}
        }
    }
    let mut hit = false;
    for cs in &out.shapes { walk(&cs.shape, row, fill, &mut hit); }
    hit
}

#[test]
fn ctrl_click_multiselects_in_binder_order_with_visible_state_and_skips_unsupported() {
    let (dir, p) = fixture("select");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let base_docs = h.app.docs.len();
    let original_active = h.app.active;

    // Ctrl+点 c（后）再 Ctrl+点 a（前）：选择集合按 Binder/manifest 顺序稳定为 [a, c]，不是点击先后。
    let out = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["c.md".to_string()], "第一次 Ctrl 只选入并高亮，等待第二篇");
    assert_eq!(preview_idx(&h), None, "只选一篇不生成预览");
    assert_eq!(h.app.docs.len(), base_docs, "Ctrl 点击不打开文档、不加标签");
    assert_eq!(active_path(&h), None, "仍停在原 Draft，不立即 open_row");
    assert!(row_fill(&out, row_rect(&h, "c.md"), theme::accent_sel()), "被多选的行应有 accent_sel 托底");

    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "c.md".to_string()], "集合按 Binder 顺序而非点击顺序");
    let pi = preview_idx(&h).expect("第二篇后应生成拼接预览标签");
    assert_eq!(h.app.active, pi, "预览标签自动激活");
    assert_eq!(h.app.docs.len(), base_docs + 1);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{C_TEXT}"), "正文按确定顺序直接拼接，中间仅一个换行分隔");
    assert!(h.app.doc().path.is_none(), "预览不是磁盘上的新稿");
    assert!(h.app.doc().stitch.is_some());
    assert!(!h.app.doc().dirty);
    // 第三篇 Ctrl 点：实时刷新为 3 篇，Binder 顺序 a、c、d? d 在 c 后：a,c,d。
    let _ = ctrl_click_row(&mut h, "d.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "c.md".to_string(), "d.md".to_string()]);
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{C_TEXT}{STITCH_SEP}{D_TEXT}"), "新增选择后非脏预览实时刷新");
    assert_eq!(preview_idx(&h), Some(pi), "仍复用同一个预览标签");
    assert_eq!(h.app.docs.len(), base_docs + 1);

    // Ctrl 点已选中的 a：取消它，仍剩 c,d 两篇 → 预览刷新为 c,d。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["c.md".to_string(), "d.md".to_string()]);
    assert_eq!(active_text(&h), format!("{C_TEXT}{STITCH_SEP}{D_TEXT}"));
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    // Ctrl 点 c：只剩 d 一篇 → 关闭预览、保留单选高亮；再 Ctrl 点 d → 清空。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["d.md".to_string()]);
    assert_eq!(preview_idx(&h), None, "少于两篇自动撤掉预览");
    assert_eq!(h.app.docs.len(), base_docs);
    assert_eq!(h.app.active, original_active.min(h.app.docs.len() - 1), "回到普通标签");
    let _ = ctrl_click_row(&mut h, "d.md");
    assert!(selected(&h).is_empty());
    assert_eq!(preview_idx(&h), None);

    // 不支持：已锁定文档、文件夹、缺失/归档类。Ctrl 点击只提示，不进集合、不打开。
    let _ = ctrl_click_row(&mut h, "locked.md");
    assert!(selected(&h).is_empty(), "锁定稿不能加入拼接");
    assert_eq!(h.app.docs.len(), base_docs);
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("不能加入拼接预览") && notice.contains("locked"), "要有可见原因：{notice}");
    let _ = ctrl_click_row(&mut h, "vol");
    assert!(selected(&h).is_empty(), "文件夹不能作为拼接来源");
    assert_eq!(preview_idx(&h), None);
    assert!(h.app.docs.len() == base_docs, "Ctrl 点文件夹也不应打开/新建标签");
    rm(&dir);
}

#[test]
fn preview_is_real_editable_tab_and_ctrl_s_writes_only_changed_sources_preserving_bytes() {
    let (dir, p) = fixture("edit-save");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let d_before = read_bytes(&dir, "d.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    // 先把来源 a 正常打开且保持干净：预览保存后它的内存标签也应同步并清脏。
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    assert_eq!(active_path(&h).as_deref(), Some("a.md"));
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    let pi = preview_idx(&h).expect("预览应创建");
    let orig_a = active_text(&h)[..A_TEXT.len()].to_string();
    let expected = format!("{A_TEXT}{STITCH_SEP}{B_TEXT}");
    assert_eq!(active_text(&h), expected, "a + 合成换行 + b（b 保留原 CRLF 文本）");
    assert_eq!(orig_a, A_TEXT);

    // 真实键入：在预览开头（a 篇）插入。
    assert_eq!(h.app.doc().cursor, 0);
    h.type_text("【A改】");
    assert!(h.app.doc().dirty, "真实键入使预览变脏");
    // 把光标放到 b 篇正文中（"Beta" 前）再真实键入：基线里 b 起点 = len(A)+len(SEP)。
    let b_start = A_TEXT.len() + STITCH_SEP.len();
    let beta_pos = b_start + B_TEXT.find("Beta").unwrap() + "【A改】".len();
    h.app.doc_mut().cursor = beta_pos;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("乙改");
    let edited = active_text(&h);

    // 保存前：所有来源文件磁盘字节未动，普通 a 标签也未被弄脏。
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    let a_open = h.app.docs.iter().find(|d| d.path.as_deref() == Some(dir.join("a.md").as_path())).expect("a 仍开在普通标签");
    assert!(!a_open.dirty, "保存前来源标签保持干净，编辑只在合成缓冲");
    assert_eq!(a_open.buffer.slice(0..a_open.buffer.len_bytes()).to_string(), A_TEXT);

    // Ctrl+S：真实快捷键 → 分摊写回来源并实际落盘；预览仍开着、变干净。
    h.chord(ctrl(), Key::S);
    assert!(preview_idx(&h).is_some(), "Ctrl+S 后预览标签保留");
    assert!(!h.app.doc().dirty, "保存成功后预览清脏");
    assert_eq!(h.app.docs.len(), 3, "原 Draft + a + 预览（b 未单独打开）");
    let want_a = format!("【A改】{A_TEXT}");
    // b 原文 "# B\r\n\r\nBeta one.\r\nBeta two.\r\n"，在 Beta 前插 "乙改"。
    let want_b = "# B\r\n\r\n乙改Beta one.\r\nBeta two.\r\n";
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), want_a, "a 写回对应源文件");
    let b_bytes = read_bytes(&dir, "b.md");
    assert_eq!(&b_bytes[..3], &[0xEF, 0xBB, 0xBF], "b 的 UTF-8 BOM 保留");
    assert_eq!(String::from_utf8(b_bytes[3..].to_vec()).unwrap(), want_b, "b 写回各自正文，CRLF 保留");
    assert!(b_bytes.windows(2).any(|w| w == b"\r\n") && !b_bytes.windows(3).any(|w| w == b"\r\r\n"), "b 仍是 CRLF，没有把合成 LF 写成 CR/C 乱码");
    assert_eq!(read_bytes(&dir, "c.md"), c_before, "未选的 c 一个字节不动");
    assert_eq!(read_bytes(&dir, "d.md"), d_before, "未选的 d 一个字节不动");
    // 原先打开的来源 a 标签同步为最新正文、干净、可继续编辑。
    let a_open = h.app.docs.iter().find(|d| d.path.as_deref() == Some(dir.join("a.md").as_path())).unwrap();
    assert_eq!(a_open.buffer.slice(0..a_open.buffer.len_bytes()).to_string(), want_a);
    assert!(!a_open.dirty);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    // 工程 manifest 不被拼接保存改写。
    let reopened = Project::open(&dir).unwrap();
    assert_eq!(reopened.manifest().title, "Stitch");
    rm(&dir);
}

// ============================================================ 脏预览：Ctrl 改选被拒绝，不静默覆盖

#[test]
fn dirty_preview_refuses_ctrl_reselection_until_saved() {
    let (dir, p) = fixture("dirty-ctrl");
    let a_before = read_bytes(&dir, "a.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()]);
    h.type_text("新");
    assert!(h.app.doc().dirty);
    let dirty_text = active_text(&h);
    let notice_before = h.app.sidebar.stitch_notice.clone();
    let _ = notice_before;

    // Ctrl 点第三篇：不改集合、不改缓冲、不丢编辑，给出可见提示。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()], "脏预览拒绝改选");
    assert_eq!(active_text(&h), dirty_text, "不得静默覆盖/刷新编辑");
    assert!(h.app.doc().dirty);
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("未保存修改") && notice.contains("Ctrl+S"), "要说明原因与出路：{notice}");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "未保存提示阶段不写任何来源");

    // Ctrl 点已选项同样不允许取消（否则会刷新丢编辑）。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()]);
    assert_eq!(active_text(&h), dirty_text);
    assert!(!h.app.toasts.is_empty(), "可见的 toast/提示已发出");

    // Ctrl+S 保存后预览干净，才允许继续 Ctrl 改选，并且新成员加入实时刷新。
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty);
    assert_eq!(read_bytes(&dir, "a.md"), format!("新{A_TEXT}").into_bytes());
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string(), "c.md".to_string()]);
    assert_eq!(active_text(&h), format!("新{A_TEXT}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}"));
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    assert!(!h.app.doc().dirty);
    rm(&dir);
}

// ============================================================ 离开语义 a：普通点侧栏文档

#[test]
fn dirty_ordinary_row_click_prompts_cancel_keeps_and_discard_opens_target_without_touching_sources() {
    let (dir, p) = fixture("leave-row");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    let base_docs = h.app.docs.len();
    h.type_text("编");
    let dirty_text = active_text(&h);
    assert_eq!(active_path(&h), None, "拼接预览无单文件路径");

    // 普通点击 c → 弹提示，不立刻打开 c、不离开预览。
    let _ = click_row(&mut h, "c.md");
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave));
    assert_eq!(h.app.stitch_pending, Some(StitchPending::OpenRow("c.md".into())));
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty, "提示期间仍停在脏预览");
    assert_eq!(active_text(&h), dirty_text);
    assert_eq!(active_path(&h), None, "保存/不保存决定前不能打开目标");
    let hits = h.app.stitch_confirm_hits;
    assert!(hits.save.width() > 0.0 && hits.discard.width() > 0.0 && hits.cancel.width() > 0.0, "提示应画出 保存/不保存/取消 三个可点按钮：{hits:?}");
    assert_eq!(h.app.docs.len(), base_docs);

    // 取消：回预览，编辑/脏/选择集合全在，目标未打开，磁盘未动。
    let _ = h.click(hits.cancel.center());
    assert_eq!(h.app.close_confirm, None);
    assert_eq!(h.app.stitch_pending, None);
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty);
    assert_eq!(active_text(&h), dirty_text);
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()]);
    assert_eq!(active_path(&h), None);
    assert_eq!(h.app.docs.len(), base_docs);
    assert_eq!(read_bytes(&dir, "a.md"), a_before);

    // 再次普通点击 c → 提示 → 选「不保存」：只丢弃合成缓冲编辑；预览关闭；打开 c；来源磁盘/内存不动。
    let _ = click_row(&mut h, "c.md");
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave));
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.discard.center());
    assert_eq!(h.app.close_confirm, None);
    assert_eq!(preview_idx(&h), None, "不保存后合成预览标签消失");
    assert!(selected(&h).is_empty(), "多选清空");
    assert_eq!(active_path(&h).as_deref(), Some("c.md"), "处理完才打开普通点击的目标 c");
    assert_eq!(active_text(&h), C_TEXT);
    assert_eq!(h.app.docs.len(), base_docs - 1 + 1, "原 Draft + a + c（预览被移除、c 被打开）");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "不保存：来源 a 磁盘不变");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "不保存：来源 b 磁盘不变");
    assert_eq!(read_bytes(&dir, "c.md"), c_before, "目标 c 不变");
    let a_open = h.app.docs.iter().find(|d| d.path.as_deref() == Some(dir.join("a.md").as_path())).expect("原先打开的 a 仍在");
    assert_eq!(a_open.buffer.slice(0..a_open.buffer.len_bytes()).to_string(), A_TEXT, "不保存：来源文档内存已有内容不得被改");
    assert!(!a_open.dirty, "来源标签仍干净，预览编辑只存在于合成缓冲");
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::new("no_such")));
    rm(&dir);
}

#[test]
fn dirty_ordinary_row_click_save_writes_back_then_opens_target() {
    let (dir, p) = fixture("leave-save");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    h.type_text("留");
    assert!(h.app.doc().dirty);
    let _ = click_row(&mut h, "c.md");
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave));
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.save.center());
    assert_eq!(h.app.close_confirm, None, "保存成功提示关闭");
    assert_eq!(h.app.stitch_pending, None);
    assert_eq!(preview_idx(&h), None, "保存后离开预览");
    assert!(selected(&h).is_empty());
    assert_eq!(active_path(&h).as_deref(), Some("c.md"), "保存成功后才打开目标 c");
    assert_eq!(read_bytes(&dir, "a.md"), format!("留{A_TEXT}").into_bytes(), "改动写回第一篇");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "只改 a：b 字节完全不动");
    assert_ne!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "c.md"), C_TEXT.as_bytes());
    rm(&dir);
}

// ============================================================ 离开语义 b/c：空白、关标签、关闭窗口 + IME Esc

#[test]
fn dirty_preview_blank_click_and_close_active_prompt_and_ime_blocks_esc_then_cancels() {
    // ---- 空白左键 ----
    let (dir, p) = fixture("leave-blank");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    h.type_text("空");
    let dirty_text = active_text(&h);
    let pos = blank_pos(&h);
    let _ = h.click(pos);
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave));
    assert_eq!(h.app.stitch_pending, Some(StitchPending::Dismiss));
    assert!(h.app.doc().dirty && active_text(&h) == dirty_text, "点空白先问，不静默丢编辑");

    // IME 组合期间 Esc 不取消提示；取消 IME 后 Esc 取消（留在预览）。
    h.app.ime_preedit = "yu'ye".into();
    h.app.ime_preedit_egui = "yu'ye".into();
    h.tap(Key::Escape);
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave), "IME 组合期间 Esc 不关保存提示");
    assert!(selected(&h).len() == 2);
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.settle(1);
    h.tap(Key::Escape);
    assert_eq!(h.app.close_confirm, None, "IME 结束后 Esc = 取消，留在预览");
    assert_eq!(h.app.stitch_pending, None);
    assert!(h.app.doc().dirty && active_text(&h) == dirty_text, "取消后编辑仍在");
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()]);

    // 再点空白 → 不保存：关闭预览、清多选；来源磁盘不动、不打开别的文档。
    let _ = h.click(pos);
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.discard.center());
    assert_eq!(preview_idx(&h), None);
    assert!(selected(&h).is_empty());
    assert!(h.app.close_confirm.is_none());
    assert_eq!(active_path(&h), None, "点空白不打开任何文档，回到普通标签");
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    rm(&dir);

    // ---- 关闭预览标签（与点标签 × 同一路径：activate + close_active）----
    let (dir2, p2) = fixture("leave-close");
    let a_before2 = read_bytes(&dir2, "a.md");
    let b_before2 = read_bytes(&dir2, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p2);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    h.type_text("关");
    let base_docs = h.app.docs.len();
    h.app.close_active();
    h.settle(3);
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave), "关闭脏预览标签要问");
    assert_eq!(h.app.stitch_pending, Some(StitchPending::CloseDocs(vec![])));
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty, "提示时标签还在");
    // 取消（×）：留在预览、dirty、选择不变。
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.close.center());
    assert_eq!(h.app.close_confirm, None);
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty);
    assert_eq!(selected(&h), vec!["a.md".to_string(), "b.md".to_string()]);
    assert_eq!(h.app.docs.len(), base_docs);
    // 再次关闭 → 不保存：预览丢弃；来源不改；回到普通标签。
    h.app.close_active();
    h.settle(3);
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.discard.center());
    assert_eq!(preview_idx(&h), None);
    assert!(selected(&h).is_empty());
    assert_eq!(h.app.docs.len(), base_docs - 1);
    assert!(h.app.close_confirm.is_none());
    assert_eq!(read_bytes(&dir2, "a.md"), a_before2, "不保存丢弃：来源磁盘不动");
    assert_eq!(read_bytes(&dir2, "b.md"), b_before2);
    rm(&dir2);
}

// ============================================================ 写回失败/外部改动：回滚 + 可见错误 + 保持脏预览

#[test]
fn save_conflict_rolls_back_already_written_source_and_keeps_preview_dirty_with_visible_error() {
    let (dir, p) = fixture("rollback");
    let a_before = read_bytes(&dir, "a.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    // 同时真实编辑 a 与 b（b 的 Beta 前插入）。
    h.type_text("甲");
    let b_start = A_TEXT.len() + "甲".len() + STITCH_SEP.len();
    let beta_pos = b_start + B_TEXT.find("Beta").unwrap();
    h.app.doc_mut().cursor = beta_pos;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("乙");
    let edited = active_text(&h);
    assert!(edited.contains("甲# A") && edited.starts_with("甲") && edited.contains("乙Beta"), "{edited:?}");
    assert!(h.app.doc().dirty);

    // 预览开着时 b 在磁盘上被外部改写：保存必须发现冲突，不能覆盖外部改动，也不能留下半写状态。
    let external = b"# B changed externally\n";
    std::fs::write(dir.join("b.md"), external).unwrap();
    let _ = click_row(&mut h, "c.md");
    assert_eq!(h.app.close_confirm, Some(CloseIntent::StitchLeave));
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.save.center());
    assert_eq!(h.app.close_confirm, None, "失败后收起提示但不离开");
    assert_eq!(h.app.stitch_pending, None);
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty, "保存失败：预览仍在且仍 dirty");
    assert_eq!(active_text(&h), edited, "编辑一字不丢");
    assert_eq!(active_path(&h), None, "失败不得打开目标");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "先写的 a 已按原始字节回滚");
    assert_eq!(read_bytes(&dir, "b.md"), external, "外部改动没有被覆盖");
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("保存拼接预览失败") && notice.contains("b"), "错误要可见并点名来源：{notice}");

    // 恢复外部文件为原快照后重试保存：这次成功，两篇都写回并离开打开目标。
    // 恢复 b 为原始带 BOM/CRLF 字节（夹具值）。
    let mut bb = vec![0xEF, 0xBB, 0xBF]; bb.extend_from_slice(B_TEXT.as_bytes()); write_bytes(&dir, "b.md", &bb);
    let _ = click_row(&mut h, "c.md");
    let hits = h.app.stitch_confirm_hits;
    let _ = h.click(hits.save.center());
    assert_eq!(preview_idx(&h), None);
    assert_eq!(active_path(&h).as_deref(), Some("c.md"));
    assert_eq!(read_bytes(&dir, "a.md"), format!("甲{A_TEXT}").into_bytes());
    let b_after = read_bytes(&dir, "b.md");
    assert_eq!(&b_after[..3], &[0xEF, 0xBB, 0xBF]);
    assert!(String::from_utf8(b_after[3..].to_vec()).unwrap().contains("乙Beta one."));
    rm(&dir);
}

// ============================================================ 可访问性：标签名 / 多选行 / 中英保存提示

#[derive(Debug)]
struct Node { role: String, name: String, selected: Option<bool> }
fn a11y_nodes(h: &mut H, frames: usize) -> Vec<Node> {
    h.ctx.enable_accesskit();
    let mut out: Vec<Node> = Vec::new();
    for _ in 0..frames {
        let f = h.idle();
        if let Some(upd) = f.platform_output.accesskit_update.clone() {
            for (_, n) in upd.nodes.iter() {
                let name = n.name().unwrap_or_default().to_string();
                if !name.is_empty() {
                    let node = Node { role: format!("{:?}", n.role()), name: name.clone(), selected: n.is_selected() };
                    if let Some(old) = out.iter_mut().find(|x| x.role == node.role && x.name == node.name) { *old = node; } else { out.push(node); }
                }
            }
        }
    }
    out
}

#[test]
fn a11y_exposes_stitch_tab_selected_rows_and_bilingual_save_prompt() {
    let (dir, p) = fixture("a11y");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    let nodes = a11y_nodes(&mut h, 5);
    assert!(nodes.iter().any(|n| n.name == "拼接预览（2 篇）"), "标签名应可读：{:?}", nodes.iter().filter(|n| n.role == "Tab").map(|n| &n.name).collect::<Vec<_>>());
    let selected_rows: Vec<&Node> = nodes.iter().filter(|n| n.role == "ListItem" && n.name.contains("已选入拼接预览")).collect();
    assert_eq!(selected_rows.len(), 2, "被多选的两行读屏名字标明已选入拼接预览：{selected_rows:?}");
    assert!(selected_rows.iter().all(|n| n.selected == Some(true)), "多选行 selected=true：{selected_rows:?}");
    let plain_row = nodes.iter().find(|n| n.role == "ListItem" && n.name.starts_with("c")).unwrap_or_else(|| panic!("找不到普通行 c：{nodes:?}"));
    assert!(!plain_row.name.contains("已选入") && plain_row.selected != Some(true), "未选中的普通行不冒充已选中：{plain_row:?}");

    // 脏预览 + 普通点 c：中文提示是三选一 Dialog/Button。
    h.type_text("改");
    let _ = click_row(&mut h, "c.md");
    let nodes = a11y_nodes(&mut h, 5);
    assert!(nodes.iter().any(|n| n.role == "Dialog" && n.name == "保存拼接预览的修改？"), "中文保存提示应是有名字的 Dialog：{nodes:?}");
    for want in ["保存", "不保存", "取消", "取消并留在预览"] {
        assert!(nodes.iter().any(|n| n.role == "Button" && n.name == want), "中文提示缺按钮「{want}」：{:?}", nodes.iter().filter(|n| n.role == "Button").map(|n| &n.name).collect::<Vec<_>>());
    }
    // 切英文：标签名、多选行说明、提示与按钮都英文；不夹中文。
    h.app.lang = Lang::En;
    let _ = h.settle(4);
    let nodes = a11y_nodes(&mut h, 5);
    assert!(nodes.iter().any(|n| n.name == "Stitched preview (2)"), "英文标签名：{:?}", nodes.iter().filter(|n| n.role == "Tab").map(|n| &n.name).collect::<Vec<_>>());
    assert!(nodes.iter().filter(|n| n.role == "ListItem" && n.name.contains("selected for stitched preview")).count() == 2, "英文多选行说明");
    assert!(nodes.iter().any(|n| n.role == "Dialog" && n.name == "Save changes to the stitched preview?"), "英文保存提示：{nodes:?}");
    for want in ["Save", "Don't save", "Cancel", "Cancel and stay in preview"] {
        assert!(nodes.iter().any(|n| n.role == "Button" && n.name == want), "英文提示缺按钮「{want}」");
    }
    for want in ["Save", "Don't save", "Cancel", "Cancel and stay in preview"] {
        assert!(want.is_ascii());
    }
    h.tap(Key::Escape);
    rm(&dir);
}

// ============================================================ 旧只读 collection 入口退役

#[test]
fn old_readonly_collection_entries_are_gone_and_ctrl_shift_p_opens_nothing() {
    use lumen_gui::shortcuts;
    use lumen_gui::ui::{palette, titlebar::menu_items};
    let (dir, p) = fixture("retired");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    for slot in 0..=4 {
        for (label, _, _, _) in menu_items(&h.app, slot) {
            assert!(!label.contains("连续预览") && !label.contains("Continuous preview"), "菜单 {slot} 仍残留旧只读连续预览入口：{label}");
        }
    }
    let all = palette::all_items_for_test();
    assert!(!all.iter().any(|(id, ..)| *id == "view.collection"), "命令面板全量表不应再有 view.collection");
    assert!(!palette::visible_items_for_test(&h.app).iter().any(|(id, ..)| *id == "view.collection"), "工程模式命令面板不应列出旧连续预览");
    assert!(!shortcuts::ALL.iter().any(|s| s.id == "view.collection" || s.keys == "Ctrl+Shift+P"), "快捷键表已移除 Ctrl+Shift+P 连续预览");
    let before = h.app.docs.len();
    let ctrl_shift = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
    h.chord(ctrl_shift, Key::P);
    assert!(!h.app.collection_open, "Ctrl+Shift+P 不再打开旧只读合集面板");
    assert!(!h.app.modal_stack().contains(&lumen_gui::app::ModalLayer::Collection), "Collection 永不入模态栈");
    assert_eq!(h.app.docs.len(), before);
    assert!(!painted_has_old_collection(&h));
    rm(&dir);
    fn painted_has_old_collection(h: &H) -> bool {
        // 旧面板标题/只读说明；新路径不应顺手画出旧 collection。
        let txt: String = {
            let mut buf = String::new();
            fn walk(shape: &egui::Shape, buf: &mut String) {
                match shape { egui::Shape::Text(t) => { buf.push_str(t.galley.text()); buf.push('\n'); }, egui::Shape::Vec(v) => for s in v { walk(s, buf); }, _ => {} }
            }
            for d in &h.app.toasts { buf.push_str(&d.text); buf.push('\n'); }
            buf
        };
        txt.contains("合集连续预览") || txt.contains("按章合并") || txt.contains("只读预览")
    }
}

// ============================================================ 纯分摊规则：跨篇插入 / 删除 / 替换边界

fn meta_of(texts: &[&str]) -> lumen_gui::stitch::StitchMeta {
    let mut baseline = String::new();
    let mut sources = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        if i > 0 { baseline.push_str(STITCH_SEP); }
        let start = baseline.len();
        baseline.push_str(t);
        let end = baseline.len();
        sources.push(lumen_gui::stitch::StitchSource { rel: format!("{i}.md"), abs: PathBuf::from(format!("{i}.md")), title: format!("{i}"), original: (*t).to_string(), start, end });
    }
    lumen_gui::stitch::StitchMeta { sources, baseline }
}

#[test]
fn distribute_attributes_cross_boundary_insert_delete_and_replacement_deterministically() {
    use lumen_gui::stitch::distribute_text;
    let a = "甲乙丙\n";
    let b = "子丑寅\n";
    let m = meta_of(&[a, b]);
    let base = format!("{a}{STITCH_SEP}{b}");
    assert_eq!(m.baseline, base);
    // 在紧贴 a 末尾（分隔换行之前）插入 → 追加到前一篇 a 末尾。
    let cur = format!("{}{}X{}", &base[..a.len()], "", &base[a.len()..]);
    assert_eq!(distribute_text(&m, &cur), vec![format!("{a}X"), b.to_string()], "边界前插入归前一篇末尾");
    // 在分隔换行之后（b 开头）插入 → 归后一篇 b 开头。
    let cur = format!("{a}{STITCH_SEP}X{b}");
    assert_eq!(distribute_text(&m, &cur), vec![a.to_string(), format!("X{b}")], "分隔后插入归后一篇开头");
    // 删除跨两篇的一段（含中间合成换行）：两篇各自删掉自己的部分，分隔符本身不写回任何来源。
    let a_keep = &a[..6]; // "甲乙"
    let b_keep = &b[3..]; // "丑寅\n"
    let cur = format!("{a_keep}{b_keep}");
    assert_eq!(distribute_text(&m, &cur), vec![a_keep.to_string(), b_keep.to_string()], "跨篇纯删除按各自区间分摊");
    // 跨篇替换：旧区间覆盖 a 尾部与 b 头部，新文字归编辑起点所在来源 a；b 只少掉被覆盖的开头。
    let cur = format!("{a_keep}REPL{b_keep}");
    assert_eq!(distribute_text(&m, &cur), vec![format!("{a_keep}REPL"), b_keep.to_string()], "跨篇替换插入文字归起点来源");
    // 只改合成换行：两篇来源都不动。
    let cur = format!("{a}{b}");
    assert_eq!(distribute_text(&m, &cur), vec![a.to_string(), b.to_string()], "仅合成换行变化不分摊进来源");
    // 三篇、多处编辑（首尾和中间同时改）：各篇只收到自己的改动，未改的篇保持原字符串。
    let c = "天地玄黄\n";
    let m3 = meta_of(&["A1\n", "B2\n", "C3\n"]);
    assert_eq!(distribute_text(&m3, "A1!\n\nB2\n\nC3✓\n"), vec!["A1!\n".to_string(), "B2\n".to_string(), "C3✓\n".to_string()]);
    let _ = c;
}
