//! 连续预览换路径验收：侧栏 Ctrl+左键多选 → 可编辑拼接预览标签 → Ctrl+S 写回各来源 → 离开保存提示。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::{CloseIntent, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::sidebar::Mode;
use orditex_gui::stitch::{StitchPending, STITCH_SEP};
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
static TMP_SEQ: Mutex<u64> = Mutex::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = { let mut g = TMP_SEQ.lock().unwrap_or_else(|e| e.into_inner()); *g += 1; *g };
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orditex-stitch-{tag}-{stamp}-{n}"));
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

struct H { ctx: egui::Context, app: OrditexApp, t: f64, size: Vec2, mods: Modifiers }
impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft.md".into();
        app.doc_mut().buffer = orditex_core::DocBuffer::from_text("# Draft\n\nbody\n".into());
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
fn effective(h: &H) -> Vec<String> { h.app.stitch_effective_selection() }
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
fn ctrl_click_multiselects_in_click_order_with_visible_state_and_skips_unsupported() {
    let (dir, p) = fixture("select");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let base_docs = h.app.docs.len();
    let original_active = h.app.active;

    // R3：先 Ctrl+点 c（Binder 较后）再 Ctrl+点 a（Binder 较前）：顺序保持点击先后 [c, a]，不按 Binder 重排。
    let out = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["c.md".to_string()], "第一次 Ctrl 只选入并高亮，等待第二篇");
    assert_eq!(preview_idx(&h), None, "只选一篇不生成预览");
    assert_eq!(h.app.docs.len(), base_docs, "Ctrl 点击不打开文档、不加标签");
    assert_eq!(active_path(&h), None, "仍停在原 Draft，不立即 open_row");
    assert!(row_fill(&out, row_rect(&h, "c.md"), theme::accent_sel()), "被多选的行应有 accent_sel 托底");

    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["c.md".to_string(), "a.md".to_string()], "选择集合/预览顺序是点击先后 c,a，而非 Binder 的 a,c");
    assert_eq!(effective(&h), vec!["c.md".to_string(), "a.md".to_string()]);
    let pi = preview_idx(&h).expect("第二篇后应生成拼接预览标签");
    assert_eq!(h.app.active, pi, "预览标签自动激活");
    assert_eq!(h.app.docs.len(), base_docs + 1);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    assert_eq!(active_text(&h), format!("{C_TEXT}{STITCH_SEP}{A_TEXT}"), "正文按点击顺序 c,a 直接拼接，中间为合成空白分隔");
    assert!(h.app.doc().path.is_none(), "预览不是磁盘上的新稿");
    assert!(h.app.doc().stitch.is_some());
    assert!(!h.app.doc().dirty);
    // 第三篇 Ctrl 点 d：追加到末尾 → 点击顺序 c,a,d（Binder 顺序本应 a,c,d），实时刷新为 3 篇。
    let _ = ctrl_click_row(&mut h, "d.md");
    assert_eq!(selected(&h), vec!["c.md".to_string(), "a.md".to_string(), "d.md".to_string()]);
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    assert_eq!(active_text(&h), format!("{C_TEXT}{STITCH_SEP}{A_TEXT}{STITCH_SEP}{D_TEXT}"), "新增选择追加末尾，非脏预览实时刷新");
    assert_eq!(preview_idx(&h), Some(pi), "仍复用同一个预览标签");
    assert_eq!(h.app.docs.len(), base_docs + 1);

    // Ctrl 点已选中的中间项 a：取消它，其余相对点击顺序不变 c,d → 预览刷新为 c,d。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["c.md".to_string(), "d.md".to_string()]);
    assert_eq!(active_text(&h), format!("{C_TEXT}{STITCH_SEP}{D_TEXT}"), "取消中间项不重排剩余项");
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
    // R2：当前普通工程稿 a 自动作为隐式基础；直接 Ctrl+点 b 即可拼成两篇，不再先 Ctrl a。
    assert_eq!(effective(&h), vec!["a.md".to_string()], "仅当前活动稿是单篇隐式候选，不生成预览");
    assert_eq!(preview_idx(&h), None, "没有显式追加时不突然弹预览");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["b.md".to_string()], "只有显式追加的 b 显示/记入多选，a 是隐式基础");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string()], "有效选择按 Binder 顺序含 a+b");
    let _pi = preview_idx(&h).expect("预览应创建");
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
    let _edited = active_text(&h);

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
    // R2：a 是当前活动普通工程稿 → 自动基础；只 Ctrl 显式追加 b。
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["b.md".to_string()]);
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string()]);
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
    assert_eq!(selected(&h), vec!["b.md".to_string()], "取消提示后显式追加集合仍在");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string()], "取消提示后隐式基础+显式追加仍完整");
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
    use orditex_gui::shortcuts;
    use orditex_gui::ui::{palette, titlebar::menu_items};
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
    assert!(!h.app.modal_stack().contains(&orditex_gui::app::ModalLayer::Collection), "Collection 永不入模态栈");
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

fn meta_of(texts: &[&str]) -> orditex_gui::stitch::StitchMeta {
    let mut baseline = String::new();
    let mut sources = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        if i > 0 { baseline.push_str(orditex_gui::stitch::stitch_sep_for(texts[i - 1])); }
        let start = baseline.len();
        baseline.push_str(t);
        let end = baseline.len();
        sources.push(orditex_gui::stitch::StitchSource { rel: format!("{i}.md"), abs: PathBuf::from(format!("{i}.md")), title: format!("{i}"), original: (*t).to_string(), start, end });
    }
    let live_ranges = sources.iter().map(|s| (s.start, s.end)).collect();
    orditex_gui::stitch::StitchMeta { sources, baseline, live_ranges, live_version: 0 }
}

#[test]
fn distribute_attributes_cross_boundary_insert_delete_and_replacement_deterministically() {
    use orditex_gui::stitch::distribute_text;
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

// ============================================================ R2：当前标签自动纳入 + 显式 toggle 的边界规则

#[test]
fn r2_active_project_doc_is_implicit_base_and_direct_ctrl_second_creates_ordered_preview() {
    let (dir, p) = fixture("r2-auto-base");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    // 用户在普通标签里正在看 a.md（工程普通、未锁、非归档）。
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    assert_eq!(active_path(&h).as_deref(), Some("a.md"));
    assert!(selected(&h).is_empty(), "还没有任何显式 Ctrl 选择");
    assert_eq!(effective(&h), vec!["a.md".to_string()], "当前活动工程稿是单篇隐式候选");
    assert_eq!(preview_idx(&h), None, "没有显式选择时当前普通稿不应突然出现预览");
    let f0 = h.idle();
    assert!(!row_fill(&f0, row_rect(&h, "a.md"), theme::accent_sel()), "隐式基础保留普通 active 态，不显示成已 Ctrl 选的多选 accent");

    // 直接 Ctrl+左键 b：无需先 Ctrl a，立刻得到 a+b 两篇预览。
    let out = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["b.md".to_string()], "只有显式追加的 b 记入多选集合");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string()], "有效选择 = 隐式当前稿 a + 显式 b，按 Binder 顺序");
    let pi = preview_idx(&h).expect("直接 Ctrl 第二篇就生成预览");
    assert_eq!(h.app.active, pi);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "b.md"]);
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}"), "正文精确包含 a + 两行合成空白 + b");
    assert!(row_fill(&out, row_rect(&h, "b.md"), theme::accent_sel()), "显式追加的 b 显示多选 accent");
    assert!(!row_fill(&out, row_rect(&h, "a.md"), theme::accent_sel()), "隐式基础 a 不冒充显式多选");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "生成预览不改来源 a 字节");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "生成预览不改来源 b 字节");

    // 预览自身成为 active 后，Ctrl 第三篇 c 仍按有效选择 [a(隐式), b(显式), c(显式)] 排序更新。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()], "显式追加集合 b,c");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string(), "c.md".to_string()]);
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "b.md", "c.md"], "三篇按 Binder 顺序而非点击顺序");
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}"));
    assert_eq!(preview_idx(&h), Some(pi), "复用同一个预览标签");

    // Ctrl 再点显式追加的 b：只移除 b；隐式基础 a 与显式 c 仍在 → [a,c] 两篇继续预览。
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["c.md".to_string()]);
    assert_eq!(effective(&h), vec!["a.md".to_string(), "c.md".to_string()]);
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "c.md"]);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{C_TEXT}"));
    assert!(!h.app.doc().dirty, "未编辑的选择刷新保持干净");
    rm(&dir);
}
#[test]
fn r2_ctrl_current_base_excludes_without_readding_and_explicit_readd_then_remove_sticks() {
    // ---- 场景 A：当前普通稿 a 直接 Ctrl 排除 → 不会自动加回；之后显式选 b,c 只拼 b,c ----
    let (dir, p) = fixture("r2-exclude-first");
    let a_before = read_bytes(&dir, "a.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    assert_eq!(effective(&h), vec!["a.md".to_string()]);
    let _ = ctrl_click_row(&mut h, "a.md");
    assert!(selected(&h).is_empty(), "排除隐式基础不把它记成显式追加");
    assert!(h.app.sidebar.stitch_base_excluded, "排除标记已记住");
    assert!(effective(&h).is_empty(), "有效选择为空");
    assert_eq!(preview_idx(&h), None, "排除后不应反而出现预览");
    assert_eq!(active_path(&h).as_deref(), Some("a.md"), "activity 仍是普通稿 a");
    h.settle(20);
    assert!(effective(&h).is_empty(), "多帧后也不会自动把被排除的当前稿加回来");
    assert_eq!(preview_idx(&h), None);

    // Ctrl 点 b：a 仍被排除，只显式加入 b → 有效选择仅 1 篇，不生成预览、不高亮成多选两项。
    let out_b = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["b.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string()], "被排除的 a 不参与");
    assert_eq!(preview_idx(&h), None, "单篇不足以拼接");
    assert!(row_fill(&out_b, row_rect(&h, "b.md"), theme::accent_sel()), "显式加入的 b 即使暂无预览也显示多选高亮");
    assert!(!row_fill(&out_b, row_rect(&h, "a.md"), theme::accent_sel()), "被排除的 a 不显示多选态");
    h.settle(12);
    assert_eq!(effective(&h), vec!["b.md".to_string()], "等待多帧后 a 仍未被自动加回");
    assert_eq!(preview_idx(&h), None);

    // Ctrl 点 c：显式 b,c 两篇 → 生成预览，只含 b,c（不含被排除的 a）。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["b.md", "c.md"]);
    assert_eq!(active_text(&h), format!("{B_TEXT}{STITCH_SEP}{C_TEXT}"));
    assert!(!active_text(&h).contains(A_TEXT), "被排除的 a 正文完全不进预览");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "a 磁盘原样");

    // 用户想重新加入 a：Ctrl 点被排除的 a → R3 按这次点击时刻追加到末尾，显式顺序 [b,c,a]（不回到 Binder 首位），并显示多选 accent。
    let out_a = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string(), "a.md".to_string()], "重新加入排在末尾的显式集合");
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string(), "a.md".to_string()]);
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["b.md", "c.md", "a.md"], "重新加入按点击时刻排末尾而非回第一篇");
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    assert!(row_fill(&out_a, row_rect(&h, "a.md"), theme::accent_sel()), "用户显式重新加入后 a 显示多选 accent");
    assert_eq!(active_text(&h), format!("{B_TEXT}{STITCH_SEP}{C_TEXT}{STITCH_SEP}{A_TEXT}"));

    // 再 Ctrl 点 a：一次点击就移除，且不会因它仍是存储基础而自动加回。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["b.md", "c.md"], "移除显式重新加入的 a 后回到 b,c");
    h.settle(15);
    assert_eq!(h.app.doc().title, "拼接预览（2 篇）");
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()], "多帧后没有自动加回的死循环");
    assert!(!active_text(&h).contains(A_TEXT));
    rm(&dir);
}
#[test]
fn r2_excluding_current_base_from_three_keeps_explicit_others_editable_and_savable() {
    let (dir, p) = fixture("r2-exclude-three");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    // 直接 Ctrl b、再 Ctrl c：有效选择 [a(隐式), b, c]。
    let _ = ctrl_click_row(&mut h, "b.md");
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string(), "c.md".to_string()]);
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    let pi = preview_idx(&h).unwrap();

    // Ctrl 点已纳入的当前篇 a：把它从有效选择排除；明确选中的其余 b,c 仍有两篇 → 预览保留并更新为 [b,c]。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(preview_idx(&h), Some(pi), "排除 a 后 b,c 仍够两篇，继续用同一预览标签");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["b.md", "c.md"]);
    assert_eq!(active_text(&h), format!("{B_TEXT}{STITCH_SEP}{C_TEXT}"), "预览只含明确选中的其余两篇");
    assert!(!h.app.doc().dirty);
    h.settle(15);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()], "被排除的当前篇不会自动加回");
    assert_eq!(preview_idx(&h), Some(pi));

    // 继续编辑这个不含 a 的预览：在 b 开头真实键入，Ctrl+S 只写回 b；a,c 原始字节不变。
    assert_eq!(h.app.doc().cursor, 0);
    h.type_text("只改乙");
    assert!(h.app.doc().dirty);
    assert!(active_text(&h).starts_with(&format!("只改乙{B_TEXT}")));
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "保存后预览清脏");
    assert_eq!(preview_idx(&h), Some(pi));
    let b_after = read_bytes(&dir, "b.md");
    assert_eq!(&b_after[..3], &[0xEF, 0xBB, 0xBF], "b 的 BOM 保留");
    assert_eq!(String::from_utf8(b_after[3..].to_vec()).unwrap(), format!("只改乙{B_TEXT}"), "b 写回且保留原文本");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "被排除的 a 磁盘不变");
    assert_eq!(read_bytes(&dir, "c.md"), c_before, "未编辑的 c 磁盘不变");
    assert_ne!(read_bytes(&dir, "b.md"), b_before);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()], "保存后依旧不把 a 自动加回");
    rm(&dir);
}
// ============================================================ R2：可编辑拼接预览的可见分界（纯绘制装饰）

fn shape_texts(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::Shape::Vec(v) => for s in v { shape_texts(s, out); },
        _ => {}
    }
}
fn shape_lines(shape: &egui::Shape, out: &mut Vec<([Pos2; 2], f32)>) {
    match shape {
        egui::Shape::LineSegment { points, stroke } => out.push((*points, stroke.width)),
        egui::Shape::Vec(v) => for s in v { shape_lines(s, out); },
        _ => {}
    }
}

#[test]
fn r2_editor_dividers_are_painted_between_sources_only_and_survive_edit_save_language() {
    let (dir, p) = fixture("r2-dividers");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    // 纯显式多选（activity 还是无路径 Draft）：先拼 a,b 两篇。
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(preview_idx(&h).is_some(), true);
    let before_text = active_text(&h);
    let f = h.idle();
    let divs = h.app.stitch_dividers.clone();
    assert_eq!(divs.len(), 1, "两篇之间应恰有 1 条分界：{divs:?}");
    let meta = h.app.doc().stitch.as_ref().unwrap().clone();
    let title_a = meta.sources[0].title.clone();
    let title_b = meta.sources[1].title.clone();
    let d = &divs[0];
    assert_eq!(d.index, 0);
    assert_eq!(d.upper_title, title_a);
    assert_eq!(d.lower_title, title_b);
    assert_eq!(d.upper_label, format!("↑ 上篇：{title_a}"));
    assert_eq!(d.lower_label, format!("↓ 下篇：{title_b}"));
    assert!(d.upper_label.contains(&title_a) && d.lower_label.contains(&title_b), "标签含上下两篇标题");
    assert!(d.upper_label_right_aligned && d.lower_label_left_aligned);
    assert_eq!(d.upper_anchor.x, d.line_x1, "上篇名右对齐到分界线右端");
    assert_eq!(d.lower_anchor.x, d.line_x0, "下篇名左对齐到分界线左端");
    assert!(d.upper_anchor.y < d.line_y && d.line_y < d.lower_anchor.y, "上篇名在线上方、下篇名在线下方：{d:?}");
    assert!(d.gap_top < d.upper_anchor.y && d.upper_anchor.y < d.line_y, "上篇名落在两篇之间的上空白行");
    assert!(d.line_y < d.lower_anchor.y && d.lower_anchor.y < d.gap_bottom, "下篇名落在下空白行");
    assert!(d.gap_top < d.line_y && d.line_y < d.gap_bottom, "hairline 位于两篇正文之间的合成空白区");
    let er = h.app.last_editor_rect;
    assert!(d.line_x0 > er.left() + 18.0, "分界线左端随正文列内缩，不从窗口最左边起：{:?} {:?}", d.line_x0, er);
    assert!(d.line_x1 < er.right() - 20.0, "分界线右端不到滚动条/窗口边：{:?} {:?}", d.line_x1, er);
    assert!(d.line_x1 - d.line_x0 > 200.0, "覆盖正文列但不贯穿整窗");
    // 纯装饰：帧后缓冲、dirty、磁盘字节完全不变；标签不在正文/保存文本里。
    assert_eq!(active_text(&h), before_text, "画分界不改变 buffer");
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}"));
    assert!(!h.app.doc().dirty, "纯绘制不弄脏文档");
    assert!(!before_text.contains("上篇：") && !before_text.contains("下篇：") && !before_text.contains('↑') && !before_text.contains('↓'), "装饰标题/箭头不写进正文");
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    // 无头输出确有装饰文字形状与 1px 低对比线形状（不是只存 probe）。
    let mut texts = Vec::new();
    let mut lines = Vec::new();
    for cs in &f.shapes { shape_texts(&cs.shape, &mut texts); shape_lines(&cs.shape, &mut lines); }
    assert!(texts.iter().any(|t| t == &d.upper_label), "实际 painter 输出应含上篇装饰标签：{:?}", texts.iter().filter(|t| t.contains("篇：")).collect::<Vec<_>>());
    assert!(texts.iter().any(|t| t == &d.lower_label), "实际 painter 输出应含下篇装饰标签");
    assert!(lines.iter().any(|(pts, w)| (pts[0].x - d.line_x0).abs() < 0.01 && (pts[1].x - d.line_x1).abs() < 0.01 && (pts[0].y - d.line_y).abs() < 0.01 && (pts[1].y - d.line_y).abs() < 0.01 && *w <= 1.01), "实际 painter 输出应含约 1px 的 hairline：{:?}", lines.iter().filter(|(p, _)| (p[0].y - p[1].y).abs() < 0.01).map(|(p, w)| (p[0], p[1], w)).collect::<Vec<_>>());
    // 加第三篇 c：3 篇应有 2 条分界，按序上/下标题分别是 a↔b、b↔c，纵向依次向下。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    let f3 = h.idle();
    let divs3 = h.app.stitch_dividers.clone();
    assert_eq!(divs3.len(), 2, "三篇之间应有 2 条分界：{divs3:?}");
    let meta3 = h.app.doc().stitch.as_ref().unwrap().clone();
    let titles: Vec<String> = meta3.sources.iter().map(|s| s.title.clone()).collect();
    for k in 0..2 {
        assert_eq!(divs3[k].index, k);
        assert_eq!(divs3[k].upper_title, titles[k], "第 {k} 条上方标题");
        assert_eq!(divs3[k].lower_title, titles[k + 1], "第 {k} 条下方标题");
        assert!(divs3[k].upper_label.contains(&titles[k]) && divs3[k].lower_label.contains(&titles[k + 1]));
        assert!(divs3[k].gap_top < divs3[k].line_y && divs3[k].line_y < divs3[k].gap_bottom);
    }
    assert!(divs3[1].line_y > divs3[0].gap_bottom, "第二条分界在第二篇正文之后，位于第一条下方：{:?}", divs3.iter().map(|d| d.line_y).collect::<Vec<_>>());
    assert!(divs3[1].line_x0 > h.app.last_editor_rect.left() + 18.0 && divs3[1].line_x1 < h.app.last_editor_rect.right() - 20.0);
    let mut texts3 = Vec::new();
    for cs in &f3.shapes { shape_texts(&cs.shape, &mut texts3); }
    for k in 0..2 {
        assert!(texts3.iter().any(|t| t == &divs3[k].upper_label), "三篇时第 {k} 条上篇标签实画");
        assert!(texts3.iter().any(|t| t == &divs3[k].lower_label), "三篇时第 {k} 条下篇标签实画");
    }
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}"), "分隔装饰不改变三篇拼接正文");

    // 切英文：同一帧重画后标签变英文，标题仍准确，正文不变。
    h.app.lang = Lang::En;
    let _ = h.settle(2);
    let divs_en = h.app.stitch_dividers.clone();
    assert_eq!(divs_en.len(), 2);
    assert_eq!(divs_en[0].upper_label, format!("↑ Above: {}", titles[0]));
    assert_eq!(divs_en[0].lower_label, format!("↓ Below: {}", titles[1]));
    assert_eq!(divs_en[1].upper_label, format!("↑ Above: {}", titles[1]));
    assert_eq!(divs_en[1].lower_label, format!("↓ Below: {}", titles[2]));
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}"), "换语言重画不碰正文");
    h.app.lang = Lang::Zh;
    let _ = h.settle(2);
    let old_y0 = h.app.stitch_dividers[0].line_y;
    let old_y1 = h.app.stitch_dividers[1].line_y;

    // 在第一篇中间真实插入一行（直接编辑器插入接口，同一 Document 路径）：缓冲区增长后 live ranges 重映射，分界向下跟随后文，标题仍正确。
    h.app.doc_mut().cursor = 4; // "# A\n" 之后
    h.app.doc_mut().anchor = None;
    h.app.doc_mut().insert_text("新增行\n");
    let _ = h.settle(2);
    let expected_edited = format!("# A\n新增行\n{}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}", &A_TEXT[4..]);
    assert_eq!(active_text(&h), expected_edited, "编辑后的缓冲仍是三篇原文（第一篇多一行）+合成空白");
    let after_edit = h.app.stitch_dividers.clone();
    assert_eq!(after_edit.len(), 2, "编辑后分界仍为 2 条：{after_edit:?}");
    assert!(after_edit[0].line_y > old_y0 + 4.0, "第一篇插入一行后第一条分界向下移动：old={old_y0} new={}", after_edit[0].line_y);
    assert!(after_edit[1].line_y > old_y1 + 4.0, "第二条分界也跟随下移：old={old_y1} new={}", after_edit[1].line_y);
    assert_eq!(after_edit[0].upper_title, titles[0]);
    assert_eq!(after_edit[0].lower_title, titles[1]);
    assert_eq!(after_edit[1].upper_title, titles[1]);
    assert_eq!(after_edit[1].lower_title, titles[2]);
    assert!(after_edit[0].gap_top < after_edit[0].line_y && after_edit[0].line_y < after_edit[0].gap_bottom);
    assert!(after_edit[1].gap_top < after_edit[1].line_y && after_edit[1].line_y < after_edit[1].gap_bottom);
    let dirty_buf = active_text(&h);
    assert!(!dirty_buf.contains("上篇：") && !dirty_buf.contains("下篇：") && !dirty_buf.contains("↑") && !dirty_buf.contains("↓"));
    assert!(h.app.doc().dirty);
    // Ctrl+S：写回只含真实编辑，不把 hairline 标签/合成分隔写进任何来源；保存后分界探针仍 2 条且几何仍在空白行。
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "保存后预览清脏");
    assert!(preview_idx(&h).is_some(), "预览标签仍在");
    let saved_a = String::from_utf8(read_bytes(&dir, "a.md")).unwrap();
    assert_eq!(saved_a, format!("# A\n新增行\n{}", &A_TEXT[4..]), "a 写回真实编辑，不含装饰标签/合成空白");
    for bad in ["上篇：", "下篇：", "↑", "↓", "Above:", "Below:"] {
        assert!(!saved_a.contains(bad), "保存字节不应含装饰文字 {bad}");
    }
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "b 未编辑，原始字节不动");
    assert_eq!(read_bytes(&dir, "c.md"), c_before, "c 未编辑，原始字节不动");
    let _ = h.settle(2);
    let saved_divs = h.app.stitch_dividers.clone();
    assert_eq!(saved_divs.len(), 2, "保存后分界仍随三篇显示");
    assert_eq!(saved_divs[0].upper_title, titles[0]);
    assert_eq!(saved_divs[0].lower_title, titles[1]);
    assert!(saved_divs[0].line_y > after_edit[0].gap_top && saved_divs[0].line_y < after_edit[0].gap_bottom);
    assert!(!active_text(&h).contains("上篇：") && !active_text(&h).contains("下篇："));
    assert_eq!(active_text(&h), expected_edited, "保存不改可见正文/不插入装饰文本");

    // 极端：删掉第一处边界的两枚合成换行（两篇直接相邻，没有空白行）。不得崩溃；该处安全跳过，其余分界仍正常。
    let gap_start = h.app.doc().stitch.as_ref().unwrap().sources[0].end;
    let gap_end = h.app.doc().stitch.as_ref().unwrap().sources[1].start;
    assert_eq!(gap_end - gap_start, STITCH_SEP.len(), "第一处合成空白应是两枚换行");
    h.app.doc_mut().anchor = Some(gap_start);
    h.app.doc_mut().cursor = gap_end;
    h.app.doc_mut().delete_selection();
    let _ = h.settle(3);
    let deg = h.app.stitch_dividers.clone();
    assert_eq!(deg.len(), 1, "边界空白被删除的那条安全跳过，另一条仍画：{deg:?}");
    assert_eq!(deg[0].index, 1, "剩下的是 b↔c 的第二条分界");
    assert_eq!(deg[0].upper_title, titles[1]);
    assert_eq!(deg[0].lower_title, titles[2]);
    assert!(deg[0].gap_top < deg[0].line_y && deg[0].line_y < deg[0].gap_bottom);
    assert_eq!(active_text(&h), format!("# A\n新增行\n{}{B_TEXT}{STITCH_SEP}{C_TEXT}", &A_TEXT[4..]), "删边界换行后仅少合成空白，不丢任何正文");
    // 撤销可恢复边界与分界装饰（同一 UndoStack/version 路径）。
    h.chord(ctrl(), Key::Z);
    let _ = h.settle(2);
    assert_eq!(h.app.stitch_dividers.len(), 2, "撤销后第一处空白回来，两条分界恢复");
    rm(&dir);
}
#[test]
fn r2_stitch_join_reserves_two_blank_rows_with_or_without_trailing_newline() {
    use orditex_gui::stitch::{stitch_join, stitch_sep_for, STITCH_SEP, STITCH_SEP_NO_EOL};
    assert_eq!(STITCH_SEP, "\n\n");
    assert_eq!(STITCH_SEP_NO_EOL, "\n\n\n");
    assert_eq!(stitch_sep_for("甲\n"), STITCH_SEP, "已换行的上一篇补两枚换行 → 两行空白");
    assert_eq!(stitch_sep_for("甲\r\n"), STITCH_SEP);
    assert_eq!(stitch_sep_for("甲"), STITCH_SEP_NO_EOL, "未换行的上一篇第一枚只结束本行，共补三枚 → 同样两行空白");
    let a = "甲\n".to_string();
    let b = "乙".to_string();
    let c = "丙\n".to_string();
    assert_eq!(stitch_join(&[a.clone(), b.clone(), c.clone()]), "甲\n\n\n乙\n\n\n丙\n", "规范拼接始终在相邻正文间留两行空白");
    // 两种上一篇结尾在预览里的可见效果相同：正文末行与下一篇首行之间正好两行空白。
    let no_eol = stitch_join(&["甲".to_string(), "乙\n".to_string()]);
    assert_eq!(no_eol, "甲\n\n\n乙\n");
    assert_eq!(stitch_join(&["甲\n".to_string(), "乙\n".to_string()]), "甲\n\n\n乙\n");
}
// ============================================================ R3：点击顺序（追加末尾）+ 三篇乱序编辑写回

#[test]
fn r3_click_order_appends_to_tail_and_shuffled_three_source_edits_save_correctly() {
    let (dir, p) = fixture("r3-order-save");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    // 正在 a：a 是隐式基础第 1 篇。先 Ctrl c（Binder 较后）→ [a,c]；再 Ctrl b（Binder 居中）→ [a,c,b]。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["c.md".to_string()], "显式首篇 c");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "c.md".to_string()]);
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{C_TEXT}"), "两篇按点击顺序 a,c");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(selected(&h), vec!["c.md".to_string(), "b.md".to_string()], "新增 b 追加末尾，不按 Binder 的 b,c 排");
    assert_eq!(effective(&h), vec!["a.md".to_string(), "c.md".to_string(), "b.md".to_string()], "三篇实际点击顺序 a,c,b");
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "c.md", "b.md"], "预览 sources 实际顺序 a,c,b，而非 Binder a,b,c");
    assert_eq!(h.app.doc().title, "拼接预览（3 篇）");
    let base_text = format!("{A_TEXT}{STITCH_SEP}{C_TEXT}{STITCH_SEP}{B_TEXT}");
    assert_eq!(active_text(&h), base_text);
    let ta = active_text(&h);
    assert!(ta.find(A_TEXT).unwrap() < ta.find(C_TEXT).unwrap() && ta.find(C_TEXT).unwrap() < ta.find("# B\r\n").unwrap(), "正文顺序 a 在 c 前、c 在 b 前");

    // 在乱序预览里分别真实编辑三篇：a 开头加「甲改」、c 的 Gamma 前加「丙改」、b 的 Beta 前加「乙改」。
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("甲改");
    let pos_c = active_text(&h).find("Gamma").unwrap();
    h.app.doc_mut().cursor = pos_c;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("丙改");
    let pos_b = active_text(&h).find("Beta").unwrap();
    h.app.doc_mut().cursor = pos_b;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("乙改");
    let edited = active_text(&h);
    assert!(edited.contains("甲改# A") && edited.contains("丙改Gamma") && edited.contains("乙改Beta"), "三篇各自收到真实键入：{edited:?}");
    assert!(edited.find("甲改# A").unwrap() < edited.find("丙改Gamma").unwrap() && edited.find("丙改Gamma").unwrap() < edited.find("乙改Beta").unwrap());
    assert!(h.app.doc().dirty);
    // 保存前磁盘全部原样。
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    assert_eq!(read_bytes(&dir, "c.md"), c_before);

    // Ctrl+S：按实际预览顺序 [a,c,b] 的 ranges 把三处编辑分别写回正确来源文件，互不串错。
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "三篇写回成功后预览清脏");
    assert!(preview_idx(&h).is_some(), "保存后预览仍在");
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), format!("甲改{A_TEXT}"), "第一篇 a 收到自己的编辑");
    assert_eq!(String::from_utf8(read_bytes(&dir, "c.md")).unwrap(), "# C\n\n丙改Gamma one.\n", "第二篇 c 收到自己的编辑");
    let b_after = read_bytes(&dir, "b.md");
    assert_eq!(&b_after[..3], &[0xEF, 0xBB, 0xBF], "第三篇 b 仍保留 UTF-8 BOM");
    assert_eq!(String::from_utf8(b_after[3..].to_vec()).unwrap(), "# B\r\n\r\n乙改Beta one.\r\nBeta two.\r\n", "第三篇 b 收到自己的编辑并保留 CRLF");
    assert_ne!(read_bytes(&dir, "a.md"), a_before);
    assert_ne!(read_bytes(&dir, "c.md"), c_before);
    assert_ne!(read_bytes(&dir, "b.md"), b_before);
    // 保存后顺序/来源映射仍是 a,c,b，不因写盘回退成 Binder 序。
    let rels: Vec<String> = h.app.doc().stitch.as_ref().unwrap().sources.iter().map(|s| s.rel.clone()).collect();
    assert_eq!(rels, vec!["a.md", "c.md", "b.md"]);
    assert_eq!(active_text(&h), edited, "保存保持当前可见正文");
    // 数字尾标按实际顺序 a=1,c=2,b=3，保存后保持。
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("c.md"), Some(2));
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(3));
    rm(&dir);
}
#[test]
fn r3_remove_keeps_relative_order_and_readd_appends_after_remaining_items() {
    let (dir, p) = fixture("r3-reorder");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    // a 隐式第 1；显式点击 c 再 b → [a,c,b]。
    let _ = ctrl_click_row(&mut h, "c.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert_eq!(effective(&h), vec!["a.md", "c.md", "b.md"]);
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("c.md"), Some(2));
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(3));

    // 取消中间项 c：剩余 [a,b] 相对点击顺序不变；c 无尾标序号。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["b.md".to_string()]);
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string()]);
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}"), "取消 c 后 a,b 保序");
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(2));
    assert_eq!(h.app.stitch_badge_for("c.md"), None);

    // 重新 Ctrl 加回 c：追加到末尾 → [a,b,c]（不是原先的 [a,c,b]）；b,c 相对顺序随重新点击时刻变化。
    let _ = ctrl_click_row(&mut h, "c.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["a.md".to_string(), "b.md".to_string(), "c.md".to_string()]);
    assert_eq!(active_text(&h), format!("{A_TEXT}{STITCH_SEP}{B_TEXT}{STITCH_SEP}{C_TEXT}"), "重新加回排末尾");
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(2));
    assert_eq!(h.app.stitch_badge_for("c.md"), Some(3));

    // 排除隐式基础 a：显式 [b,c] 仍两篇 → 预览保留 [b,c]，编号重排 b=1,c=2，a 无序号。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string()]);
    assert_eq!(active_text(&h), format!("{B_TEXT}{STITCH_SEP}{C_TEXT}"));
    assert_eq!(h.app.stitch_badge_for("a.md"), None);
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("c.md"), Some(2));

    // 重新 Ctrl 加入 a：按这次点击时刻排末尾 → [b,c,a]，b=1,c=2,a=3。
    let _ = ctrl_click_row(&mut h, "a.md");
    assert_eq!(selected(&h), vec!["b.md".to_string(), "c.md".to_string(), "a.md".to_string()]);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string(), "a.md".to_string()]);
    assert_eq!(active_text(&h), format!("{B_TEXT}{STITCH_SEP}{C_TEXT}{STITCH_SEP}{A_TEXT}"));
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(3));
    assert_eq!(h.app.stitch_badge_for("b.md"), Some(1));
    assert_eq!(h.app.stitch_badge_for("c.md"), Some(2));
    let _ = h.settle(8);
    assert_eq!(effective(&h), vec!["b.md".to_string(), "c.md".to_string(), "a.md".to_string()], "稳定后不回退为 Binder 或首次点击顺序");
    rm(&dir);
}
// ============================================================ R3：侧栏行尾顺序数字尾标（几何/样式/a11y/状态）

fn shape_text_runs(shape: &egui::Shape, out: &mut Vec<(String, Pos2, egui::Color32)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos, t.fallback_color)),
        egui::Shape::Vec(v) => for s in v { shape_text_runs(s, out); },
        _ => {}
    }
}
fn shape_filled_rects(shape: &egui::Shape, out: &mut Vec<(Rect, egui::Color32)>) {
    match shape {
        egui::Shape::Rect(r) => out.push((r.rect, r.fill)),
        egui::Shape::Vec(v) => for s in v { shape_filled_rects(s, out); },
        _ => {}
    }
}
fn badge_of(h: &H, key: &str) -> Option<orditex_gui::stitch::StitchBadge> {
    h.app.sidebar.stitch_badges.iter().find(|b| b.key == key).cloned()
}
fn point_away_from_sidebar(h: &mut H) -> FullOutput {
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(900.0, 420.0))]);
    h.settle(3)
}

#[test]
fn r3_sidebar_order_badges_visible_only_when_engaged_geometry_style_a11y_and_clear_on_exit() {
    let (dir, p) = fixture("r3-badges");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    h.app.open_file_at(dir.join("a.md"));
    h.settle(5);
    let _f0 = point_away_from_sidebar(&mut h);
    // 未 Ctrl 触发：a 只是普通 active 隐式候选，不显示任何数字尾标/探针/读屏顺序。
    assert!(h.app.sidebar.stitch_badges.is_empty(), "只有普通 active 当前稿、尚未进入拼接时不画数字尾标");
    assert_eq!(h.app.stitch_badge_for("a.md"), None);
    assert_eq!(h.app.stitch_badge_for("b.md"), None);
    let ra = row_rect(&h, "a.md");
    // 原锁定尾标仍在且锁定稿永不参与顺序尾标。
    assert!(h.app.sidebar.tail_hits.iter().any(|t| t.key == "locked.md"), "原有锁图标尾标仍保留");
    assert_eq!(h.app.stitch_badge_for("locked.md"), None);

    // 直接 Ctrl c → 预览 [a,c]：隐式基础 a 普通 active 态 + 数字尾标 1；显式 c 多选 accent + 尾标 2。
    let _ = ctrl_click_row(&mut h, "c.md");
    let f = point_away_from_sidebar(&mut h);
    let rows_snapshot: Vec<(String, Rect)> = [("a.md", row_rect(&h, "a.md")), ("c.md", row_rect(&h, "c.md"))].iter().map(|(k, _)| (k.to_string(), row_rect(&h, k))).collect();
    let ba = badge_of(&h, "a.md").expect("隐式基础 a 应有数字尾标 1");
    let bc = badge_of(&h, "c.md").expect("显式 c 应有数字尾标 2");
    assert_eq!((ba.order, ba.text.as_str()), (1, "1"));
    assert_eq!((bc.order, bc.text.as_str()), (2, "2"));
    assert!(badge_of(&h, "b.md").is_none(), "未纳入的 b 无尾标");
    assert!(h.app.sidebar.stitch_badges.len() == 2, "只画已纳入且可见的两行：{:?}", h.app.sidebar.stitch_badges.iter().map(|b| &b.key).collect::<Vec<_>>());
    // 隐式基础仍普通 active 背景、不是多选 accent；显式 c 仍是 accent_sel 多选高亮。
    assert!(!row_fill(&f, ra, theme::accent_sel()), "隐式基础 a 不应变成 accent 多选背景");
    assert!(row_fill(&f, row_rect(&h, "c.md"), theme::accent_sel()), "显式追加 c 保持多选高亮");

    let mut runs = Vec::new();
    let mut rects = Vec::new();
    for cs in &f.shapes { shape_text_runs(&cs.shape, &mut runs); shape_filled_rects(&cs.shape, &mut rects); }
    for (b, (_, rr)) in [(&ba, &rows_snapshot[0]), (&bc, &rows_snapshot[1])] {
        assert!((b.rect.right() - (rr.right() - 12.0)).abs() < 0.75, "尾标右对齐到行右端内边距 12px：badge={:?} row={:?}", b.rect, rr);
        assert!((b.rect.center().y - rr.center().y).abs() < 0.75, "尾标与行垂直居中");
        assert!(b.rect.left() > rr.center().x, "尾标在行右端 tail 区，不跑左侧标题起点");
        assert!(b.rect.top() >= rr.top() && b.rect.bottom() <= rr.bottom(), "尾标高度不越出行");
        assert!((b.rect.height() - 18.0).abs() < 0.01 && b.rect.width() >= 18.0 && b.rect.width() <= 28.0, "小圆/短胶囊约 18px 高：{:?}", b.rect);
        assert!(b.font_size >= 10.0 && b.font_size <= 11.0, "数字字号约 10–11：{}", b.font_size);
        assert!(b.text_rect.center().distance(b.rect.center()) < 0.75, "数字在尾标内居中");
        assert!(b.rect.expand(0.5).contains_rect(b.text_rect), "数字文字完全在尾标内");
        assert_eq!(b.text_color, theme::accent(), "数字用 accent 墨色");
        assert_eq!(b.fill, theme::accent_wash(), "尾标用淡墨/淡 accent 底");
        assert!(b.border.a() > 0 && b.border.a() < 255, "尾标细边为半透明 accent，不抢正文");
        assert!(b.title_clip_right <= b.rect.left() - 4.0, "标题布局裁剪右界为尾标让出空间，不画到数字下面：clip={} badge_left={}", b.title_clip_right, b.rect.left());
        assert!(b.title_clip_right > rr.left() + 60.0, "标题仍有正文可用宽度，不是被挤没");
        // 实际无头输出：确有该数字文字形状（位置/颜色对应）和该圆角底矩形。
        assert!(runs.iter().any(|(txt, pos, col)| txt == &b.text && (*pos - b.text_rect.min).length() < 0.75 && *col == b.text_color), "实际 painter 文本应含尾标 {}：{:?}", b.text, runs.iter().filter(|(t, _, _)| t == &b.text).collect::<Vec<_>>());
        assert!(rects.iter().any(|(rect, fill)| *fill == b.fill && (rect.min - b.rect.min).abs().max_elem() < 0.75 && (rect.max - b.rect.max).abs().max_elem() < 0.75), "实际 painter 应画出尾标底色矩形：{:?}", b.rect);
    }
    // a11y：隐式基础只有顺序说明，显式 c 保留旧「已选入拼接预览」+ 新顺序说明，旧匹配仍可测。
    let nodes = a11y_nodes(&mut h, 4);
    let node_a = nodes.iter().find(|n| n.role == "ListItem" && n.name.starts_with("a")).expect("a row a11y");
    assert!(node_a.name.contains("拼接顺序第1篇") && !node_a.name.contains("已选入拼接预览"), "隐式基础 a 读屏只报顺序1：{}", node_a.name);
    let node_c = nodes.iter().find(|n| n.role == "ListItem" && n.name.starts_with("c")).expect("c row a11y");
    assert!(node_c.name.contains("已选入拼接预览") && node_c.name.contains("拼接顺序第2篇"), "显式 c 保留旧后缀并报顺序2：{}", node_c.name);
    let _ = h.idle();
    // 悬停普通可拼行：原归档图标照常出现在最右端，数字尾标让在它左侧留间隔，不替代原尾标。
    let ar_now = row_rect(&h, "a.md");
    let _ = h.frame(vec![Event::PointerMoved(ar_now.center())]);
    let fh = h.settle(4);
    let ba_hover = badge_of(&h, "a.md").expect("悬停时 a 的尾标 1 仍在");
    assert_eq!((ba_hover.order, ba_hover.text.as_str()), (1, "1"));
    let tail_a = h.app.sidebar.tail_hits.iter().find(|t| t.key == "a.md").expect("悬停 a 时原归档尾标仍应出现");
    assert!(ba_hover.rect.right() <= tail_a.rect.left() - 4.0, "尾标在归档图标左侧并留间隔、不重叠：badge={:?} tail={:?}", ba_hover.rect, tail_a.rect);
    assert!(ba_hover.rect.left() > ar_now.center().x && ba_hover.title_clip_right < ba_hover.rect.left(), "悬停时仍与标题裁剪隔离");
    let lock_tail = h.app.sidebar.tail_hits.iter().find(|t| t.key == "locked.md").expect("原锁尾标仍在");
    assert!(lock_tail.rect.right() > ar_now.right() - 100.0);
    assert!(badge_of(&h, "locked.md").is_none(), "锁定稿不因原有锁图标而获得数字");
    let mut runs_h = Vec::new();
    for cs in &fh.shapes { shape_text_runs(&cs.shape, &mut runs_h); }
    assert!(runs_h.iter().any(|(txt, pos, _)| txt == "1" && (*pos - ba_hover.text_rect.min).length() < 0.75), "悬停后实际重画尾标文字 1 在新位置");

    // Ctrl 追加第三篇 b（Binder 在 c 前，但点击在 c 后）：顺序 a=1,c=2,b=3；三篇各有低调数字尾标。
    let _ = ctrl_click_row(&mut h, "b.md");
    let f3 = point_away_from_sidebar(&mut h);
    let expect3 = [("a.md", 1usize, "1"), ("c.md", 2, "2"), ("b.md", 3, "3")];
    let mut runs3 = Vec::new();
    for cs in &f3.shapes { shape_text_runs(&cs.shape, &mut runs3); }
    for (k, n, txt) in expect3 {
        let b = badge_of(&h, k).unwrap_or_else(|| panic!("三篇时 {k} 应有尾标"));
        assert_eq!((b.order, b.text.as_str()), (n, txt), "尾标数字=当前点击顺序");
        assert!((b.rect.right() - (row_rect(&h, k).right() - 12.0)).abs() < 0.75);
        assert!(runs3.iter().any(|(t, pos, col)| t == txt && (*pos - b.text_rect.min).length() < 0.75 && *col == theme::accent()), "实际输出含数字 {txt}");
    }
    assert!(h.app.sidebar.stitch_badges.iter().all(|b| b.key != "拼接预览（3 篇）"), "预览标签自身不在侧栏行/不画尾标");
    assert_eq!(h.app.stitch_badge_for("拼接预览（3 篇）"), None);

    // 排除隐式基础 a：有效选择 [c,b] 仍两篇 → 重排 c=1,b=2；a 的尾标数字消失。
    let _ = ctrl_click_row(&mut h, "a.md");
    let f2 = point_away_from_sidebar(&mut h);
    assert_eq!(effective(&h), vec!["c.md", "b.md"]);
    assert!(badge_of(&h, "a.md").is_none(), "被排除的 a 无尾标");
    assert_eq!(badge_of(&h, "c.md").map(|b| (b.order, b.text)), Some((1, "1".into())));
    assert_eq!(badge_of(&h, "b.md").map(|b| (b.order, b.text)), Some((2, "2".into())));
    assert!(h.app.sidebar.stitch_badges.len() == 2);
    assert!(row_fill(&f2, row_rect(&h, "a.md"), theme::accent_sel()) == false, "被排除的 a 既无 accent 也无数字");

    // 重新 Ctrl 加入 a：按这次点击排末尾 → 有效 [c,b,a]：c=1,b=2,a=3；a 此时为显式追加，有多选 accent 和尾标3。
    let out_readd = ctrl_click_row(&mut h, "a.md");
    let _ = point_away_from_sidebar(&mut h);
    assert_eq!(effective(&h), vec!["c.md", "b.md", "a.md"]);
    assert!(row_fill(&out_readd, row_rect(&h, "a.md"), theme::accent_sel()), "显式重新加入的 a 显示多选 accent");
    let expect_re = [("c.md", 1usize, "1"), ("b.md", 2, "2"), ("a.md", 3, "3")];
    for (k, n, txt) in expect_re {
        let b = badge_of(&h, k).unwrap_or_else(|| panic!("重排后 {k} 应有尾标"));
        assert_eq!((b.order, b.text.as_str()), (n, txt), "重新加入/排除后编号按当前点击顺序重排");
    }
    // a11y 重新加入后 a 同时带旧多选后缀与新顺序位置 3。
    let nodes_re = a11y_nodes(&mut h, 4);
    let node_a3 = nodes_re.iter().find(|n| n.role == "ListItem" && n.name.starts_with("a")).expect("a row a11y re");
    assert!(node_a3.name.contains("已选入拼接预览") && node_a3.name.contains("拼接顺序第3篇"), "重新加入后 a 读屏说明：{}", node_a3.name);

    // 编辑并 Ctrl+S 保存后：状态保持、编号仍 c=1,b=2,a=3（不因保存/语言同步清空或重排）。
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("序");
    assert!(h.app.doc().dirty);
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "预览保存成功");
    assert_eq!(String::from_utf8(read_bytes(&dir, "c.md")).unwrap(), format!("序{C_TEXT}"), "当前第一篇 c 收到编辑");
    assert_ne!(read_bytes(&dir, "c.md"), c_before);
    let _ = point_away_from_sidebar(&mut h);
    for (k, n, txt) in expect_re {
        let b = badge_of(&h, k).unwrap_or_else(|| panic!("保存后 {k} 尾标仍在"));
        assert_eq!((b.order, b.text.as_str()), (n, txt), "预览保存后仍保持正确重排编号");
    }
    assert_eq!(h.app.stitch_badge_for("a.md"), Some(3));

    // 关闭预览标签退出拼接状态：尾标探针与查询全部清空，不再显示数字；来源文件状态不受影响。
    h.app.close_active();
    let _ = h.settle(4);
    let _ = point_away_from_sidebar(&mut h);
    assert_eq!(preview_idx(&h), None, "干净预览关闭后标签移除");
    assert!(h.app.sidebar.stitch_badges.is_empty(), "关闭预览退出状态后行尾数字尾标全部清空：{:?}", h.app.sidebar.stitch_badges);
    for k in ["a.md", "b.md", "c.md", "locked.md"] {
        assert_eq!(h.app.stitch_badge_for(k), None, "退出后 {k} 无拼接顺序");
    }
    rm(&dir);
}

// ============================================================ 2026-12-16 独立审计 STITCH-M01/M02/M04/M05/M06 回归

/// STITCH-M01：CRLF+BOM 来源里按真实 Enter 插入换行 → 第一次保存（磁盘/内存基线统一规范为 CRLF）
/// → 再改一次 → 第二次保存必须成功、不被误判成外部冲突；LF 来源进多个真实换行仍是 LF；只写改过的来源。
/// 覆盖 b 未打开 / b 同时作为普通标签打开 两分支。
#[test]
fn audit_m01_crlf_enter_repeated_save_keeps_baseline_and_source_tabs_in_sync() {
    for open_b in [false, true] {
        let tag = if open_b { "m01-crlf-open" } else { "m01-crlf-closed" };
        let (dir, p) = fixture(tag);
        let mut h = H::new(1280.0, 800.0);
        attach(&mut h, p);
        let c_before = read_bytes(&dir, "c.md");
        let d_before = read_bytes(&dir, "d.md");
        if open_b {
            // b 与 a 都作为普通标签打开，最后激活 a（隐式基础）；b 仍开在普通标签里。
            h.app.open_file_at(dir.join("b.md"));
            h.settle(4);
            h.app.open_file_at(dir.join("a.md"));
            h.settle(4);
            let _ = ctrl_click_row(&mut h, "b.md");
        } else {
            let _ = ctrl_click_row(&mut h, "a.md");
            let _ = ctrl_click_row(&mut h, "b.md");
        }
        assert!(preview_idx(&h).is_some(), "预览应创建");
        let a_before = read_bytes(&dir, "a.md");
        let b_start = A_TEXT.len() + STITCH_SEP.len();
        // 在 CRLF 来源 b 的正文里按真实 Enter（编辑器插入裸 LF，与 CRLF 原文混排）。
        let cur = b_start + B_TEXT.find("Beta one.").unwrap() + "Beta one.".len();
        h.app.doc_mut().cursor = cur;
        h.app.doc_mut().anchor = None;
        let _ = h.idle();
        h.tap(Key::Enter);
        assert!(h.app.doc().dirty, "真实 Enter 使预览变脏");
        let edited = active_text(&h);
        assert!(edited.contains("Beta one.\n\r\n"), "编辑器插入的是裸 LF，与 CRLF 混排：{edited:?}");

        // 第一次保存：磁盘 b 被规范为全 CRLF；预览基线/original/已打开标签同步为同一规范文本。
        h.chord(ctrl(), Key::S);
        assert!(preview_idx(&h).is_some(), "首次保存后预览仍开着");
        assert!(!h.app.doc().dirty, "首次保存成功并清脏");
        let want_b = "# B\r\n\r\nBeta one.\r\n\r\nBeta two.\r\n";
        let mut want_bytes = vec![0xEF, 0xBB, 0xBF];
        want_bytes.extend_from_slice(want_b.as_bytes());
        assert_eq!(read_bytes(&dir, "b.md"), want_bytes, "b 首次保存：BOM 保留 + 全部 CRLF（含新回车）");
        assert_eq!(read_bytes(&dir, "a.md"), a_before, "只改 b：a 原始字节一个不动");
        assert_eq!(read_bytes(&dir, "c.md"), c_before);
        assert_eq!(read_bytes(&dir, "d.md"), d_before);
        let meta = h.app.doc().stitch.clone().expect("preview meta");
        assert_eq!(meta.sources[1].original, want_b, "首次保存后内存 original 必须是规范化后的 CRLF 文本");
        assert_eq!(meta.baseline, format!("{A_TEXT}{STITCH_SEP}{want_b}"), "baseline 同步为规范文本");
        assert!(h.app.sidebar.stitch_notice.is_none(), "首次保存后不应残留错误：{:?}", h.app.sidebar.stitch_notice);
        if open_b {
            let b_open = h.app.docs.iter().find(|d| d.stitch.is_none() && d.path.as_deref() == Some(dir.join("b.md").as_path())).expect("b 普通标签还在");
            assert_eq!(b_open.buffer.slice(0..b_open.buffer.len_bytes()).to_string(), want_b, "b 的普通标签同步为规范化后的 CRLF 文本");
            assert!(!b_open.dirty, "b 标签写回后干净");
            assert_eq!(b_open.disk_hash, orditex_store::fnv1a64(want_b.as_bytes()), "b 标签 disk_hash 与磁盘解码文本一致");
        }

        // 第二次保存：再改 b 一个字，不应再报「内容已变化」冲突。
        let pos = active_text(&h).find("Beta two.").unwrap() + "Beta two.".len();
        h.app.doc_mut().cursor = pos;
        h.app.doc_mut().anchor = None;
        let _ = h.idle();
        h.type_text("二改");
        assert!(h.app.doc().dirty);
        h.chord(ctrl(), Key::S);
        assert!(!h.app.doc().dirty, "CRLF 来源第二次保存必须成功：{:?}", h.app.sidebar.stitch_notice);
        assert!(h.app.sidebar.stitch_notice.is_none(), "第二次保存不应有冲突/错误提示：{:?}", h.app.sidebar.stitch_notice);
        let want_b2 = "# B\r\n\r\nBeta one.\r\n\r\nBeta two.二改\r\n";
        let mut want_bytes2 = vec![0xEF, 0xBB, 0xBF];
        want_bytes2.extend_from_slice(want_b2.as_bytes());
        assert_eq!(read_bytes(&dir, "b.md"), want_bytes2, "第二次保存把新改动按 CRLF+BOM 写回");
        assert_eq!(read_bytes(&dir, "a.md"), a_before, "第二次仍只写 b，a 不动");
        let meta = h.app.doc().stitch.clone().unwrap();
        assert_eq!(meta.sources[1].original, want_b2);

        // 再在 LF 来源 a 里按真实 Enter：写回仍是纯 LF（无任何 \r），且只写 a，b 保持上一步结果。
        let b_bytes_before_a = read_bytes(&dir, "b.md");
        let a_cur = active_text(&h).find("Alpha one.").unwrap() + "Alpha one.".len();
        h.app.doc_mut().cursor = a_cur;
        h.app.doc_mut().anchor = None;
        let _ = h.idle();
        h.tap(Key::Enter);
        let _ = h.idle();
        h.chord(ctrl(), Key::S);
        assert!(!h.app.doc().dirty, "LF 来源 Enter 后保存成功：{:?}", h.app.sidebar.stitch_notice);
        let want_a = "# A\n\nAlpha one.\n\nAlpha two.\n";
        assert_eq!(read_bytes(&dir, "a.md"), want_a.as_bytes(), "LF 来源写回保持纯 LF，含新增真实换行");
        assert!(!read_bytes(&dir, "a.md").contains(&b'\r'), "LF 来源绝不能被写成 CRLF");
        assert_eq!(read_bytes(&dir, "b.md"), b_bytes_before_a, "只改 a 的这一轮不写 b");
        rm(&dir);
    }
}

/// STITCH-M01（混合行尾）：多数派为 LF 的混合行尾来源改写后按保存策略规范为全 LF、连续两次保存成功，
/// 未改来源（b）原始 BOM+CRLF 字节不动。
#[test]
fn audit_m01_mixed_line_endings_normalize_and_save_twice() {
    let (dir, p) = fixture("m01-mixed");
    let mixed = "# A\r\n\r\nAlpha one.\nAlpha two.\n";
    write_bytes(&dir, "a.md", mixed.as_bytes());
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert!(preview_idx(&h).is_some());
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("改");
    assert!(h.app.doc().dirty);
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "混合行尾来源首次保存成功：{:?}", h.app.sidebar.stitch_notice);
    let want_a1 = "改# A\n\nAlpha one.\nAlpha two.\n";
    assert_eq!(read_bytes(&dir, "a.md"), want_a1.as_bytes(), "多数派 LF 的混合行尾统一成 LF");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "未改的 CRLF+BOM 来源 b 逐字节不动");
    // 再改一次：基线已同步规范文本，第二次保存成功。
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("再");
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "混合行尾来源第二次保存成功：{:?}", h.app.sidebar.stitch_notice);
    assert_eq!(read_bytes(&dir, "a.md"), "再改# A\n\nAlpha one.\nAlpha two.\n".as_bytes());
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    rm(&dir);
}

/// STITCH-M02（纯函数）：分隔符首/中/尾的插入、删除、替换一律不归任何来源，plan 报告 separator_touched；
/// 来源边界（紧贴前篇末尾/后篇开头）插入仍按既有合同归属；正文三篇独立修改各自正确归属。
#[test]
fn audit_m02_separator_internal_edits_stay_unattributed_and_body_edits_map_exactly() {
    use orditex_gui::stitch::plan_distribution;
    let a = "甲\n";
    let b = "乙\n";
    let m = meta_of(&[a, b]);
    let base = m.baseline.clone();
    assert_eq!(base, "甲\n\n\n乙\n");
    assert_eq!((m.sources[0].start, m.sources[0].end), (0, 4));
    assert_eq!((m.sources[1].start, m.sources[1].end), (6, 10));
    assert_eq!(m.sources[0].end + 2, m.sources[1].start, "合成区 = 4..6 两枚换行");
    let seps = [
        ("替换第二枚合成换行", format!("{}X{}", &base[..5], &base[6..])),
        ("替换第一枚合成换行", format!("{}Y{}", &base[..4], &base[5..])),
        ("分隔中间插入", format!("{}X{}", &base[..5], &base[5..])),
        ("分隔开头插入", format!("{}X{}", &base[..4], &base[4..])),
        ("分隔末尾插入", format!("{}X{}", &base[..6], &base[6..])),
        ("删除第二枚合成换行", format!("{}{}", &base[..5], &base[6..])),
        ("删除第一枚合成换行", format!("{}{}", &base[..4], &base[5..])),
        ("删除整段分隔", format!("{}{}", &base[..4], &base[6..])),
        ("整段分隔替换为 XY", format!("{}XY{}", &base[..4], &base[6..])),
    ];
    for (name, cur) in &seps {
        let plan = plan_distribution(&m, cur);
        // 注意：「分隔开头插入」在字节4=上一篇末尾边界，按既有合同其实归前篇 A —— 单独断言。
        if *name == "分隔开头插入" {
            assert!(!plan.separator_touched, "{name}: 紧贴上一篇末尾边界插入按合同归前篇");
            assert_eq!(plan.texts, vec![format!("{a}X"), b.to_string()], "{name}");
            continue;
        }
        if *name == "分隔末尾插入" {
            assert!(!plan.separator_touched, "{name}: 紧贴下一篇开头插入按合同归后篇");
            assert_eq!(plan.texts, vec![a.to_string(), format!("X{b}")], "{name}");
            continue;
        }
        assert!(plan.separator_touched, "{name}: 改合成区分隔必须报告 separator_touched，cur={cur:?}");
        assert_eq!(plan.texts, vec![a.to_string(), b.to_string()], "{name}: 分隔符内部修改不得归给任何来源（cur={cur:?}）");
        assert_eq!(orditex_gui::stitch::distribute_text(&m, cur), vec![a.to_string(), b.to_string()], "{name}: distribute_text 不得把文字挪进后篇末尾");
    }
    // 三篇正文各自修改：分隔符不参与归属，未改的 B 原样。
    let m3 = meta_of(&["A1\n", "B2\n", "C3✓\n"]);
    let plan = plan_distribution(&m3, "A1!\n\n\nB2\n\n\nC3✓?\n");
    assert!(!plan.separator_touched);
    assert_eq!(plan.texts, vec!["A1!\n".to_string(), "B2\n".to_string(), "C3✓?\n".to_string()]);
    // 正文跨篇替换（起点在真实来源内、跨过分隔到后篇）：保留既有合同——插入归起点来源 A，B 只少被覆盖前缀。
    let m2 = meta_of(&["甲乙丙\n", "子丑寅\n"]);
    let plan = plan_distribution(&m2, "甲乙REPL丑寅\n");
    assert!(!plan.separator_touched);
    assert_eq!(plan.texts, vec!["甲乙REPL".to_string(), "丑寅\n".to_string()]);
}

/// STITCH-M02（真实帧保存）：在预览里选中分隔符换行替换成文字 → Ctrl+S 被拒绝、来源一字节不写、
/// 预览保持脏并显示可见提示；撤销分隔修改后正常正文编辑仍可保存且只写改过的来源。
#[test]
fn audit_m02_separator_edit_rejects_save_with_visible_notice_and_no_source_writes() {
    let (dir, p) = fixture("m02-ui");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let c_before = read_bytes(&dir, "c.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert!(preview_idx(&h).is_some());
    let meta = h.app.doc().stitch.clone().unwrap();
    let gap_start = meta.sources[0].end;
    let gap_end = meta.sources[1].start;
    // 真实编辑路径：选中两枚合成换行并输入 X（替换合成区）。
    h.app.doc_mut().anchor = Some(gap_start);
    h.app.doc_mut().cursor = gap_end;
    let _ = h.idle();
    h.type_text("X");
    assert!(h.app.doc().dirty);
    let tampered = active_text(&h);
    assert!(!tampered.contains(&format!("{A_TEXT}{STITCH_SEP}{B_TEXT}")), "合成空白确实被改");
    h.chord(ctrl(), Key::S);
    assert!(preview_idx(&h).is_some(), "拒绝保存后预览仍在");
    assert!(h.app.doc().dirty, "拒绝保存后预览保持脏");
    assert_eq!(active_text(&h), tampered, "拒绝保存不改可见缓冲、不静默挪字/重置");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "分隔修改被拒绝：a 一字节不写");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "分隔修改被拒绝：b 一字节不写");
    assert_eq!(read_bytes(&dir, "c.md"), c_before);
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("保存拼接预览失败") && notice.contains("合成换行"), "要有明确可见提示：{notice}");

    // 撤销分隔修改，回到正常正文；再在 A 正文里改一个字 → 保存成功，只写 A。
    h.chord(ctrl(), Key::Z);
    h.app.doc_mut().cursor = 0;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("甲改");
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "撤销分隔修改后的正常正文保存应成功：{:?}", h.app.sidebar.stitch_notice);
    assert_eq!(read_bytes(&dir, "a.md"), format!("甲改{A_TEXT}").into_bytes());
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "只改 A：B 原始 BOM+CRLF 字节仍不动");
    rm(&dir);
}

/// STITCH-M05：大稿（两篇共 ~100000 字符）+ 连续 1000 字未保存键入，分摊/diff 内存有界、没有卡死；
/// 全选替换（整篇不同）走有界退化仍快速返回且编辑应用回旧文本精确等于新文本。
/// P0-01 合同变更：跨两章的全选替换不再允许全归起点来源 A 作为保存分摊；
/// 它必须显式报告 attribution_uncertain，由保存入口整批拒绝，只有单来源内的退化才可继续归属。
#[test]
fn audit_m05_large_unsaved_run_and_full_replace_are_bounded_and_correct() {
    use orditex_gui::stitch::{diff_edits, diff_edits_checked, distribute_text, plan_distribution, Edit};
    fn apply(old: &str, edits: &[Edit]) -> String {
        let mut out = String::with_capacity(old.len() + 4096);
        let mut pos = 0usize;
        for e in edits {
            assert!(pos <= e.start && e.start <= e.end && e.end <= old.len(), "edits 必须按旧位置升序、互不重叠");
            assert!(old.is_char_boundary(e.start) && old.is_char_boundary(e.end));
            out.push_str(&old[pos..e.start]);
            out.push_str(&e.insert);
            pos = e.end;
        }
        out.push_str(&old[pos..]);
        out
    }
    // 小输入仍与旧实现一样细粒度（公共前后缀裁剪不改变最小编辑脚本的落点）。
    let old_small = "abcXYZdef";
    let new_small = "abc123def";
    let es = diff_edits(old_small, new_small);
    assert_eq!(apply(old_small, &es), new_small);
    assert!(es.iter().any(|e| e.start == 3 && e.end == 6 && e.insert == "123"), "{es:?}");

    // ~100000 字符的两篇来源（各 5 万 ASCII 字符 + 换行）。
    let a = format!("{}\n", "a".repeat(50_000));
    let b = format!("{}\n", "b".repeat(50_000));
    let meta = meta_of(&[&a, &b]);
    let baseline = meta.baseline.clone();
    assert!(baseline.len() > 100_000);
    let insert_at = baseline.find(&"b".repeat(100)).unwrap() + 5_000;
    let mut current = baseline.clone();
    let t0 = std::time::Instant::now();
    let mut last_len = 0usize;
    for k in 0..1000usize {
        // 模拟实时分摊：每键入一个字都从固定 baseline 调一次 distribute_text。
        current.insert(insert_at + k, 'X');
        let texts = distribute_text(&meta, &current);
        assert_eq!(texts[0], a, "只改 B：A 始终原样");
        assert_eq!(texts[1].len(), b.len() + k + 1, "第 {} 次键入后 B 应恰好多 {} 个字符", k + 1, k + 1);
        last_len = texts[1].len();
    }
    let elapsed = t0.elapsed();
    // 正确性：B 的结果 = 原 B 在相对位置插入 1000 个 X。
    let rel = insert_at - (a.len() + STITCH_SEP.len());
    let mut want_b = b.clone();
    want_b.insert_str(rel, &"X".repeat(1000));
    let final_texts = distribute_text(&meta, &current);
    assert_eq!(final_texts[0], a);
    assert_eq!(final_texts[1], want_b);
    assert_eq!(last_len, want_b.len());
    assert!(
        elapsed < std::time::Duration::from_secs(20),
        "100000 字符基线 + 1000 字连续未保存的 1000 次分摊耗时过长（{:?}），可能仍是无界 Myers",
        elapsed
    );
    eprintln!("audit_m05: 1000 次大稿分摊耗时 {elapsed:?}");

    // 全选替换：新文本与旧文本几乎每个字符都不同（旧实现会克隆 O(N) 行 trace → 数 GB / 卡死）。
    let z = "Z".repeat(baseline.len());
    let t1 = std::time::Instant::now();
    let outcome = diff_edits_checked(&baseline, &z);
    assert!(outcome.degraded, "跨两章全量替换应显式报告预算/步数退化");
    let edits = outcome.edits;
    assert_eq!(apply(&baseline, &edits), z, "有界退化后编辑应用回旧文本仍精确等于新文本");
    // P0-01 合同变更：跨两章的退化不再把全部新文字归给 A；plan 必须标成不可证，保存入口拒绝。
    let plan = plan_distribution(&meta, &z);
    assert!(plan.attribution_uncertain, "跨两章全量替换不再允许全归 A，必须报告归属不可证");
    assert!(!plan.separator_touched);
    assert_eq!(plan.texts, vec![a.clone(), b.clone()], "不可证时不把新文字塞进任何来源；保存入口必须整批拒绝");
    assert_eq!(distribute_text(&meta, &z), vec![a.clone(), b.clone()]);
    let replace_elapsed = t1.elapsed();
    assert!(
        replace_elapsed < std::time::Duration::from_secs(10),
        "100000 字符全选替换的有界 diff/分摊耗时过长（{replace_elapsed:?}）"
    );
    eprintln!("audit_m05: 100000 字符全选替换 diff+分摊耗时 {replace_elapsed:?}, edits={}", edits.len());
}

/// STITCH-M04：预览建立后再把来源 B 锁定（manifest/工程状态已锁定，B 没开普通标签）→ Ctrl+S 必须拒绝，
/// 且预检在任何写入之前完成：同次也改了 A，A 的磁盘字节同样一个都不动；解锁后重试才写回。
#[test]
fn audit_m04_dynamic_lock_after_preview_blocks_save_before_any_write() {
    let (dir, p) = fixture("m04-dynamic-lock");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert!(preview_idx(&h).is_some());
    // 同时真实编辑 A 与 B（B 未作为普通标签打开）。
    h.type_text("甲");
    let b_pos = active_text(&h).find("Beta one.").unwrap();
    h.app.doc_mut().cursor = b_pos;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("乙");
    let edited = active_text(&h);
    // 预览建立之后才在工程里锁定 B（与侧栏右键锁定同一工程 manifest 状态）。
    h.app.project.as_mut().unwrap().set_locked("b.md", true).unwrap();
    h.app.sidebar.invalidate();
    let _ = h.settle(2);
    h.chord(ctrl(), Key::S);
    assert!(preview_idx(&h).is_some() && h.app.doc().dirty, "动态锁定后保存必须失败：预览仍在且仍脏");
    assert_eq!(active_text(&h), edited, "失败不得丢编辑");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "预检在写入前完成：同次改过的 A 也不能先写一半");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "被锁定的 B 绝不能被覆盖");
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("保存拼接预览失败") && notice.contains("锁定"), "错误应可见并点明锁定：{notice}");
    // 解锁后重试：两篇都写回，保存成功。
    h.app.project.as_mut().unwrap().set_locked("b.md", false).unwrap();
    h.app.sidebar.invalidate();
    let _ = h.settle(2);
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "解锁后重试应保存成功：{:?}", h.app.sidebar.stitch_notice);
    assert_eq!(read_bytes(&dir, "a.md"), format!("甲{A_TEXT}").into_bytes());
    let b_after = read_bytes(&dir, "b.md");
    let mut b_txt = String::from_utf8(b_after.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b_after).to_vec()).unwrap();
    if b_after.starts_with(&[0xEF, 0xBB, 0xBF]) { /* 已剥离 */ } else { b_txt = String::from_utf8(b_after.clone()).unwrap(); }
    assert!(b_txt.contains("乙Beta one."), "解锁后 B 写回：{b_txt:?}");
    rm(&dir);
}

/// STITCH-M03 / M06（stitch.rs 可提供的保护 API）：普通「另存为 / 保存为项目 / 拆窗保存」入口
/// 必须先调用 `stitch_refuse_foreign_save`：对预览返回 true、可见提示、不产生任何文件、预览仍脏且无路径。
#[test]
fn audit_m03_foreign_save_guard_api_refuses_preview_and_keeps_it_dirty() {
    let (dir, p) = fixture("m03-guard");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    h.type_text("甲改");
    assert!(h.app.doc().dirty);
    let before_files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    // 保护 API：等同接在 save_as / save_into_project / detach_tab_ex 入口。
    assert!(h.app.stitch_refuse_foreign_save("另存为"), "拼接预览必须拒绝普通另存入口");
    assert!(h.app.stitch_refuse_foreign_save("保存为项目"), "拼接预览必须拒绝保存为项目入口");
    assert!(preview_idx(&h).is_some(), "拒绝后预览仍在");
    assert!(h.app.doc().dirty, "拒绝后预览仍脏（不能像旧 bug 一样被清脏）");
    assert_eq!(active_path(&h), None, "预览必须保持无磁盘路径");
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("不能用于拼接预览") && notice.contains("Ctrl+S"), "应有可见引导：{notice}");
    let after_files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    assert_eq!(before_files.len(), after_files.len(), "没有任何新文件（尤其没有合并稿/预览标题文件）");
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    // 随后真正的 Ctrl+S 仍走拼接写回：只写改过的 A。
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty);
    assert_eq!(read_bytes(&dir, "a.md"), format!("甲改{A_TEXT}").into_bytes());
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    rm(&dir);
}


#[test]
fn audit_m03_real_foreign_save_entries_and_document_save_fallback_refuse_stitch() {
    let (dir, p) = fixture("m03-wired");
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    h.type_text("接线改");
    assert!(h.app.doc().dirty && h.app.doc().stitch.is_some() && h.app.doc().path.is_none());
    let before_files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    // 1) 实际「保存为项目」入口：在任何写盘/open_folder 前拒绝。
    let out_dir = dir.join("merged-project-out");
    h.app.save_into_project(&out_dir);
    assert!(!out_dir.exists(), "保存为项目不得为预览创建工程目录或合并稿");
    assert!(h.app.doc().dirty, "保存为项目拒绝后预览仍脏");
    assert!(active_path(&h).is_none(), "拒绝后仍无普通文件路径");
    let n1 = h.app.sidebar.stitch_notice.clone().unwrap_or_default(); assert!(n1.contains("保存为项目") && n1.contains("不能用于拼接预览") && n1.contains("没有写入任何文件"), "保存为项目应有可见拒绝说明：{n1}");
    // 2) 最终兜底 Document::save：任何未来普通保存入口也不能写合并稿/清脏/改路径。
    assert!(!h.app.doc_mut().save(), "Document::save 必须拒绝 stitch 预览");
    assert!(h.app.doc().dirty, "兜底拒绝后 dirty 保持");
    assert!(h.app.doc().path.is_none(), "兜底拒绝不授予普通路径");
    let se = h.app.doc().save_error.clone().unwrap_or_default(); assert!(se.contains("拼接预览不能直接保存") && se.contains("Ctrl+S"), "save_error 可见且引导专用写回：{se}");
    // 3) 实际「另存为」命令入口（菜单/Ctrl+Shift+S 走 run_command）：不开普通另存、不写、仍脏。
    h.app.run_command(orditex_core::CommandId::DocSaveAs);
    assert!(h.app.doc().dirty && active_path(&h).is_none(), "另存为命令拒绝后仍脏且无路径");
    let n2 = h.app.sidebar.stitch_notice.clone().unwrap_or_default(); assert!(n2.contains("拼接预览不另存为新文件") && n2.contains("Ctrl+S"), "另存为命令有可见提示：{n2}");
    // 4) 项目 SaveAs 命令（DocSaveAs 的另一分支/同命令）：再次确认无输出；目录原有文件数/来源字节均不变。
    let after_files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    assert_eq!(before_files.len(), after_files.len(), "所有普通保存入口均不得在来源目录或别处落下合并稿/预览标题文件");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "拒绝路径不得改来源 A"); assert_eq!(read_bytes(&dir, "b.md"), b_before, "拒绝路径不得改来源 B");
    // 5) 之后专用 Ctrl+S 仍把修改写回来源并清脏（拒绝没有破坏预览状态）。
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "专用写回仍正常工作");
    assert_eq!(read_bytes(&dir, "a.md"), format!("接线改{A_TEXT}").into_bytes());
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    rm(&dir);
}


// ============================================================ P0-01：预算退化后的跨来源归属不可证

/// P0-01 纯函数：最小用例（甲尾/乙尾，甲后 5000 x + 乙后 y）退化为跨两章的大替换，
/// plan 必须报告 attribution_uncertain 且不向任何来源分摊；正常小改、预算内明确跨来源替换、
/// 完全落在单一来源内的大替换仍保持既有合同。
#[test]
fn p0_01_degraded_cross_source_attribution_uncertain_but_normal_and_single_source_remain() {
    use orditex_gui::stitch::{diff_edits_checked, plan_distribution};
    let a = "甲尾";
    let b = "乙尾";
    let m = meta_of(&[a, b]);
    let cur = format!("甲{}尾\n\n\n乙y尾", "x".repeat(5000));
    let outcome = diff_edits_checked(&m.baseline, &cur);
    assert!(outcome.degraded, "最小用例应显式报告退化");
    assert_eq!(outcome.edits.len(), 1);
    assert_eq!((outcome.edits[0].start, outcome.edits[0].end), (3, 12), "退化编辑跨 A/B 边界：{:?}", outcome.edits);
    assert!(outcome.edits[0].insert.contains("\n\n\n") && outcome.edits[0].insert.contains("乙y"));
    let plan = plan_distribution(&m, &cur);
    assert!(plan.attribution_uncertain, "跨来源退化必须报告归属不可证");
    assert!(!plan.separator_touched, "起点在 A 正文内，不属于单纯分隔符修改");
    assert_eq!(plan.texts, vec![a.to_string(), b.to_string()], "不可证时两篇来源保持原快照，不归给 A");

    // 正常小改：预算内 A/B 各自改字，仍逐章正确。
    let small = plan_distribution(&m, "甲改尾\n\n\n乙改尾");
    assert!(!small.attribution_uncertain);
    assert!(!small.separator_touched);
    assert_eq!(small.texts, vec!["甲改尾".to_string(), "乙改尾".to_string()]);

    // 预算内明确跨来源替换：既有合同仍归编辑起点 A，B 只少被覆盖前缀，不报不可证。
    let m2 = meta_of(&["甲乙丙\n", "子丑寅\n"]);
    let p2 = plan_distribution(&m2, "甲乙REPL丑寅\n");
    assert!(!p2.attribution_uncertain);
    assert_eq!(p2.texts, vec!["甲乙REPL".to_string(), "丑寅\n".to_string()]);

    // 完全落在单一来源 A 内的大替换：触发退化，但 edit 完整落在 A 的区间内，应继续归属 A。
    let a2 = format!("甲{}尾", "a".repeat(10000));
    let b2 = "乙尾".to_string();
    let m3 = meta_of(&[&a2, &b2]);
    let cur3 = format!("甲{}尾\n\n\n乙尾", "Z".repeat(10000));
    let outcome3 = diff_edits_checked(&m3.baseline, &cur3);
    assert!(outcome3.degraded, "A 内 10000 字替换应触达预算/步数上限而退化");
    let p3 = plan_distribution(&m3, &cur3);
    assert!(!p3.attribution_uncertain, "退化但完整落在单一来源 A 内，不能误拒");
    assert_eq!(p3.texts, vec![format!("甲{}尾", "Z".repeat(10000)), b2]);
}

/// P0-01 纯函数边界：三章、空章、CRLF、重复段落、跨来源边界删除在退化后都不能错分给起点章节。
#[test]
fn p0_01_attribution_uncertain_covers_three_empty_crlf_repeat_and_boundary_delete() {
    use orditex_gui::stitch::plan_distribution;
    // 三章：A/B/C 都改，5000 x 插入使整体退化；不能把 B/C 的内容塞进 A。
    let m3 = meta_of(&["甲尾", "乙尾", "丙尾"]);
    let cur3 = format!("甲{}尾\n\n\n乙y尾\n\n\n丙z尾", "x".repeat(5000));
    let p3 = plan_distribution(&m3, &cur3);
    assert!(p3.attribution_uncertain, "三章跨来源退化应不可证");
    assert_eq!(p3.texts, vec!["甲尾".to_string(), "乙尾".to_string(), "丙尾".to_string()]);

    // 空章：中间来源为空，两段合成分隔相邻；退化替换仍不得向空章或起点章分摊。
    let m_empty = meta_of(&["甲尾", "", "丙尾"]);
    let cur_empty = format!("甲{}尾\n\n\n\n\n\n丙z尾", "x".repeat(5000));
    let p_empty = plan_distribution(&m_empty, &cur_empty);
    assert!(p_empty.attribution_uncertain, "含空章的跨来源退化应不可证");
    assert_eq!(p_empty.texts, vec!["甲尾".to_string(), String::new(), "丙尾".to_string()]);

    // CRLF 来源：退化不得把 B 的「乙y」或 CRLF/LF 合成分隔写进 A。
    let m_crlf = meta_of(&["甲\r\n", "乙\r\n"]);
    let cur_crlf = format!("甲{}\r\n\n\n乙y\r\n", "x".repeat(5000));
    let p_crlf = plan_distribution(&m_crlf, &cur_crlf);
    assert!(p_crlf.attribution_uncertain, "CRLF 来源退化应不可证");
    assert_eq!(p_crlf.texts, vec!["甲\r\n".to_string(), "乙\r\n".to_string()]);

    // 重复段落：A/B 都有重复「尾尾尾」，退化后仍不得靠字符串重定位猜归属。
    let m_repeat = meta_of(&["甲尾尾尾", "乙尾尾尾"]);
    let cur_repeat = format!("甲{}尾尾尾\n\n\n乙y尾尾尾", "x".repeat(5000));
    let p_repeat = plan_distribution(&m_repeat, &cur_repeat);
    assert!(p_repeat.attribution_uncertain, "重复段落跨来源退化仍应不可证");
    assert_eq!(p_repeat.texts, vec!["甲尾尾尾".to_string(), "乙尾尾尾".to_string()]);

    // 边界删除：在 A 后插入 5000 x，同时删掉跨边界的 B 前缀「乙」；退化后不得把 B 余下内容挪到 A。
    let m_boundary = meta_of(&["甲尾", "乙尾"]);
    let cur_boundary = format!("甲{}尾\n\n\n尾", "x".repeat(5000));
    let p_boundary = plan_distribution(&m_boundary, &cur_boundary);
    assert!(p_boundary.attribution_uncertain, "跨来源边界删除 + 大插入退化应不可证");
    assert_eq!(p_boundary.texts, vec!["甲尾".to_string(), "乙尾".to_string()]);
}

/// P0-01 纯函数超内存：验证 32 MiB 的两种退化路径（单行 v 就超预算、累计 trace 超预算）都显式报告 degraded，
/// 且跨来源时 plan 报告 attribution_uncertain；不修改生产常量、不提高预算。
#[test]
fn p0_01_attribution_uncertain_for_single_row_and_accumulated_trace_budgets() {
    use orditex_gui::stitch::{diff_edits_checked, plan_distribution};
    // 单行超预算：各约 60 万 ASCII 字符，改 A 首字符和 B 末字符（D 很小，但 old_mid+new_mid 的 row_bytes > 32 MiB）。
    let a = format!("A{}", "a".repeat(600_000));
    let b = format!("{}B", "b".repeat(600_000));
    let m = meta_of(&[&a, &b]);
    let cur = format!("X{}\n\n\n{}Y", "a".repeat(600_000), "b".repeat(600_000));
    let outcome = diff_edits_checked(&m.baseline, &cur);
    assert!(outcome.degraded, "单行 trace 超过 32 MiB 应显式报告退化");
    assert_eq!(outcome.edits.len(), 1);
    let plan = plan_distribution(&m, &cur);
    assert!(plan.attribution_uncertain, "单行超内存退化跨来源应不可证");
    assert_eq!(plan.texts, vec![a.clone(), b.clone()]);

    // 累计 trace 超预算：各 11 万 ASCII 字符、只做首尾 2+2 字符插入（D=4、row_bytes 约 7 MB，5 行 > 32 MiB）。
    let a2 = "a".repeat(110_000);
    let b2 = "b".repeat(110_000);
    let m2 = meta_of(&[&a2, &b2]);
    let cur2 = format!("QQ{}RR", m2.baseline);
    let outcome2 = diff_edits_checked(&m2.baseline, &cur2);
    assert!(outcome2.degraded, "累计 trace 超过 32 MiB 应显式报告退化");
    let plan2 = plan_distribution(&m2, &cur2);
    assert!(plan2.attribution_uncertain, "累计超内存退化跨来源应不可证");
    assert_eq!(plan2.texts, vec![a2.clone(), b2.clone()]);
}

/// P0-01 无头真实 Ctrl+S：最小用例必须整批拒绝，A/B 原字节不变，预览正文、dirty、撤销栈保留并可用。
#[test]
fn p0_01_degraded_cross_source_ctrl_s_rejects_all_sources_and_preserves_edit_and_undo() {
    let dir = tmpdir("p0-01-degraded");
    write_bytes(&dir, "a.md", "甲尾".as_bytes());
    write_bytes(&dir, "b.md", "乙尾".as_bytes());
    let p = Project::create(&dir, "Stitch").unwrap();
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert!(preview_idx(&h).is_some());
    let a_before = read_bytes(&dir, "a.md");
    let b_before = read_bytes(&dir, "b.md");
    let baseline = active_text(&h);
    assert_eq!(baseline, "甲尾\n\n\n乙尾");
    // 真实编辑路径：在「甲」后插入 5000 个 x。
    h.app.doc_mut().cursor = "甲".len();
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text(&"x".repeat(5000));
    // 再在「乙」后插入 y。
    let y_pos = active_text(&h).find("乙").unwrap() + "乙".len();
    h.app.doc_mut().cursor = y_pos;
    h.app.doc_mut().anchor = None;
    let _ = h.idle();
    h.type_text("y");
    let edited = active_text(&h);
    assert_eq!(edited, format!("甲{}尾\n\n\n乙y尾", "x".repeat(5000)));
    assert!(h.app.doc().dirty);

    h.chord(ctrl(), Key::S);
    assert!(preview_idx(&h).is_some(), "拒绝保存后预览仍在");
    assert!(h.app.doc().dirty, "拒绝保存后仍为未保存");
    assert_eq!(active_text(&h), edited, "拒绝保存后预览正文一字不丢");
    assert_eq!(read_bytes(&dir, "a.md"), a_before, "拒绝保存：A 原字节不变");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "拒绝保存：B 原字节不变");
    let notice = h.app.sidebar.stitch_notice.clone().unwrap_or_default();
    assert!(notice.contains("保存拼接预览失败") && notice.contains("无法确认") && notice.contains("没有写入"), "应有可见错误：{notice}");

    // 撤销栈仍可用，且撤销期间来源字节仍不变。
    h.chord(ctrl(), Key::Z);
    assert_eq!(active_text(&h), format!("甲{}尾\n\n\n乙尾", "x".repeat(5000)), "先撤销 y");
    h.chord(ctrl(), Key::Z);
    assert_eq!(active_text(&h), baseline, "再撤销 5000 x 回到基线");
    assert_eq!(read_bytes(&dir, "a.md"), a_before);
    assert_eq!(read_bytes(&dir, "b.md"), b_before);
    rm(&dir);
}

/// P0-01 无头真实 Ctrl+S：完全落在单一来源 A 内的大替换虽然触发退化，但归属明确，仍应正常写回 A，
/// 未改的 B 字节保持不变。
#[test]
fn p0_01_single_source_large_replacement_still_saves_on_ctrl_s() {
    let dir = tmpdir("p0-01-single-source");
    let gui_a = format!("甲{}尾", "a".repeat(10000));
    let gui_b = "乙尾";
    write_bytes(&dir, "a.md", gui_a.as_bytes());
    write_bytes(&dir, "b.md", gui_b.as_bytes());
    let p = Project::create(&dir, "Stitch").unwrap();
    let mut h = H::new(1280.0, 800.0);
    attach(&mut h, p);
    let _ = ctrl_click_row(&mut h, "a.md");
    let _ = ctrl_click_row(&mut h, "b.md");
    assert!(preview_idx(&h).is_some());
    let b_before = read_bytes(&dir, "b.md");
    // 选中 A 中的 10000 个 a，替换成 10000 个 Z。
    let a_start = "甲".len();
    let a_end = a_start + 10000;
    h.app.doc_mut().anchor = Some(a_start);
    h.app.doc_mut().cursor = a_end;
    let _ = h.idle();
    h.type_text(&"Z".repeat(10000));
    let edited = active_text(&h);
    assert_eq!(edited, format!("甲{}尾\n\n\n乙尾", "Z".repeat(10000)));
    assert!(h.app.doc().dirty);
    h.chord(ctrl(), Key::S);
    assert!(!h.app.doc().dirty, "单来源大替换应正常保存：{:?}", h.app.sidebar.stitch_notice);
    assert_eq!(read_bytes(&dir, "a.md"), format!("甲{}尾", "Z".repeat(10000)).as_bytes(), "A 写回替换后的正文");
    assert_eq!(read_bytes(&dir, "b.md"), b_before, "未改的 B 逐字节不变");
    rm(&dir);
}
