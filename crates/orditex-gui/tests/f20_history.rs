//! F-20：版本历史（快照）浮层的无头验收。
//!
//! 真造一个工程 + 真写快照文件（`SnapshotStore`），再把合成事件喂给 `OrditexApp::ui`：
//! 列表 / diff / 拍快照 / 恢复 / 恢复前自动快照 / 撤销 / 关闭 / 双语 / 入口可达。

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::i18n::Lang;
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::history::{
    format_size_kb, format_snapshot_time, DIFF_SHOW_ROWS, MANUAL_LABEL,
    UNSAVED_SAFETY_LABEL,
};
use orditex_store::{Project, SnapshotStore, RESTORE_LABEL};

const DT: f64 = 1.0 / 60.0;
const WIN_H: f32 = 800.0;

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

impl H {
    fn new(width: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, WIN_H), mods: Modifiers::NONE };
        h.idle();
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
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
        let mut out = self.frame(vec![]);
        for _ in 1..n {
            out = self.frame(vec![]);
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
    }

    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
    }

    /// 真实时序的一击：按下占一帧、抬起占一帧（egui 在抬起那帧结算 clicked）。
    fn click(&mut self, p: Pos2) {
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }

    fn area(&self, id: &str) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }
}

fn walk_text<F: FnMut(&str)>(shape: &egui::Shape, f: &mut F) {
    match shape {
        egui::Shape::Text(t) => f(t.galley.text()),
        egui::Shape::Vec(v) => {
            for s in v {
                walk_text(s, f);
            }
        }
        _ => {}
    }
}

fn painted_text(out: &FullOutput) -> String {
    let mut buf = String::new();
    for cs in &out.shapes {
        walk_text(&cs.shape, &mut |s| {
            buf.push_str(s);
            buf.push('\n');
        });
    }
    buf
}

/// 只取落在 `area` 里的文字（用来检查英文面板里有没有夹中文，正文里的中文不算）。
fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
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

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c as u32, 0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
    })
}

fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

/// 和 about/prefs 同一套卡片：surface 底 + RADIUS_CARD，矩形与 Area 重合。
fn card_is(out: &FullOutput, area: Rect, fill: egui::Color32) -> bool {
    painted_rects(out).iter().any(|r| {
        r.fill == fill
            && r.rounding == egui::Rounding::same(theme::RADIUS_CARD)
            && (r.rect.min - area.min).length() < 2.0
            && (r.rect.max - area.max).length() < 2.0
    })
}

fn f_doc_text(h: &H) -> String {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

// ============================================================ 夹具

/// 每个用例独占 `target/f20-history-<pid>/<tag>/`（先删再建）。
fn tmp_root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f20-history-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 把 Harness 的初始文档挂到工程里的 `rel` 上（正文 = `text`，且与磁盘一致、不脏）。
fn attach(h: &mut H, dir: &Path, rel: &str, text: &str) {
    h.app.project = Some(Project::open(dir).unwrap());
    let d = h.app.doc_mut();
    d.path = Some(dir.join(rel));
    d.title = rel.rsplit('/').next().unwrap_or(rel).to_string();
    d.buffer = DocBuffer::from_text(text.to_string());
    d.disk_hash = orditex_store::fnv1a64(text.as_bytes());
    d.disk_text_hash = None;
    d.dirty = false;
    d.readonly = false;
    d.locked = false;
    d.show_welcome = false;
    h.idle();
}

// ============================================================ 用例

#[test]
fn history_lists_diffs_restores_undoes_and_closes() {
    let dir = tmp_root("restore");
    let file = dir.join("章.md");
    let current = "旧文本\n新第二行\n";
    std::fs::write(&file, current).unwrap();
    let _ = Project::create(&dir, "F20 测试").unwrap();
    let store = SnapshotStore::new(&dir);
    let auto = store.create("章.md", "最初\n", None).unwrap();
    let manual = store.create("章.md", "旧文本\n第二行\n", Some("手动")).unwrap();
    assert!(manual.id > auto.id);

    let mut h = H::new(1481.0, "");
    attach(&mut h, &dir, "章.md", current);
    h.app.history_open = true;
    let out = h.settle(8);

    // 1) 列表：标题、标签（手动 / 空 → 自动）、时间、大小；新的在上
    let txt = painted_text(&out);
    assert!(txt.contains("版本历史"), "面板标题没画出来：{txt}");
    assert!(txt.contains("手动"), "{txt}");
    assert!(txt.contains("自动"), "{txt}");
    let t_manual = format_snapshot_time(&manual);
    assert!(t_manual.len() == 16 && t_manual.as_bytes()[4] == b'-' && t_manual.as_bytes()[13] == b':', "时间格式：{t_manual}");
    assert!(txt.contains(&t_manual), "列表缺时间 {t_manual}：{txt}");
    assert!(txt.contains(&format_size_kb(manual.bytes)), "列表缺大小：{txt}");
    let ids: Vec<String> = h.app.history.metas.iter().map(|m| m.id.clone()).collect();
    assert_eq!(ids, vec![manual.id.clone(), auto.id.clone()], "新的应在上面");
    let area = h.area("history").expect("history Area 不存在");
    assert!(card_is(&out, area, theme::surface()), "不是 surface()+RADIUS_CARD 卡片：{area:?}");
    assert!(area.width() <= 730.0 && area.width() >= 400.0, "面板宽异常：{area:?}");

    // 2) 点第一行（真实点击）→ 选中，右侧出现行级 diff
    let row = h
        .app
        .history
        .row_rects
        .iter()
        .find(|(id, _)| id == &manual.id)
        .expect("列表行没有命中区")
        .1;
    h.click(row.center());
    assert_eq!(h.app.history.selected.as_deref(), Some(manual.id.as_str()));
    let out = h.settle(4);
    let txt = painted_text(&out);
    assert!(txt.contains("与当前内容对比"), "{txt}");
    assert!(txt.contains("-第二行"), "diff 缺删除行：{txt}");
    assert!(txt.contains("+新第二行"), "diff 缺新增行：{txt}");
    assert!(txt.contains(" 旧文本"), "相同行应淡显但仍画出来：{txt}");
    let d = h.app.history.diff.as_ref().expect("diff 未计算");
    assert_eq!(d.added, 1);
    assert_eq!(d.removed, 1);
    assert!(!d.degraded);

    // 3) 点「恢复此快照」（真实点击按钮）
    let rr = h.app.history.restore_rect.expect("恢复按钮没有命中区");
    h.click(rr.center());
    assert_eq!(f_doc_text(&h), "旧文本\n第二行\n", "buffer 应换成快照正文");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "旧文本\n第二行\n", "磁盘也应写回快照正文");
    assert!(!h.app.doc().dirty, "恢复后文档应标记为已保存");
    let after = store.list("章.md").unwrap();
    assert_eq!(after.len(), 3, "应多出一条恢复前自动快照：{after:?}");
    let newest = after.last().unwrap();
    assert_eq!(newest.label.as_deref(), Some(RESTORE_LABEL), "恢复前自动的标签应为 RESTORE_LABEL");
    assert_eq!(newest.doc, "章.md");
    assert_eq!(h.app.history.metas.len(), 3, "面板列表应已刷新");
    assert_eq!(h.app.history.metas[0].label.as_deref(), Some(RESTORE_LABEL), "新安全快照排最上面");
    assert_eq!(h.app.history.selected.as_deref(), Some(manual.id.as_str()));
    let out = h.settle(4);
    let txt = painted_text(&out);
    assert!(txt.contains("已恢复到"), "要有成功提示：{txt}");
    assert!(txt.contains(RESTORE_LABEL), "列表里应出现恢复前自动：{txt}");
    assert!(txt.contains("与当前内容完全相同"), "恢复后与选中的快照应无差异：{txt}");
    assert_eq!(h.app.doc().cursor, 0);
    assert!(h.app.doc().anchor.is_none());

    // 4) 整次恢复一步撤销
    h.key_chord(ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), current, "Ctrl+Z 应撤销整次恢复");

    // 5) Esc 关闭，帧里不再有面板
    h.tap(Key::Escape);
    assert!(!h.app.history_open, "Esc 没关掉版本历史");
    let out = h.settle(4);
    // egui 的 memory 里可能还留着上一次的 area_rect，所以断言「帧里没画」而不是「memory 里没有」。
    assert!(!painted_text(&out).contains("版本历史"), "关闭后还画着面板标题");
    assert!(h.app.history.metas.is_empty() && h.app.history.selected.is_none(), "关闭后应清掉面板缓存");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_take_snapshot_captures_buffer_including_unsaved() {
    let dir = tmp_root("take");
    let file = dir.join("新章.md");
    std::fs::write(&file, "磁盘旧内容\n").unwrap();
    let _ = Project::create(&dir, "F20").unwrap();
    let store = SnapshotStore::new(&dir);

    let mut h = H::new(1493.0, "");
    let unsaved = "未保存的新内容\n第二行\n";
    attach(&mut h, &dir, "新章.md", unsaved);
    // 磁盘上还是旧内容：编辑器里有未保存改动。
    h.app.doc_mut().disk_hash = orditex_store::fnv1a64("磁盘旧内容\n".as_bytes());
    h.app.doc_mut().dirty = true;
    h.idle();

    h.app.history_open = true;
    let out = h.settle(8);
    let txt = painted_text(&out);
    assert!(txt.contains("还没有快照"), "空状态提示缺失：{txt}");
    assert!(txt.contains("拍一份快照"), "空状态应有拍快照按钮：{txt}");

    let take = h.app.history.take_rect.expect("拍快照按钮没有命中区");
    h.click(take.center());
    let out = h.settle(4);
    let txt = painted_text(&out);
    assert!(txt.contains("已拍快照"), "成功后应有状态提示：{txt}");
    let metas = store.list("新章.md").unwrap();
    assert_eq!(metas.len(), 1, "应真的创建一条快照");
    let m = &metas[0];
    assert_eq!(m.label.as_deref(), Some(MANUAL_LABEL));
    assert_eq!(m.bytes as usize, unsaved.len());
    assert_eq!(store.read_body(m).unwrap(), unsaved, "快照应拍当前 buffer（含未保存改动）");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "磁盘旧内容\n", "拍快照不应改写正文文件");
    assert!(h.app.doc().dirty, "拍快照不应改变文档的脏标记");
    assert_eq!(h.app.history.metas.len(), 1);
    assert_eq!(h.app.history.selected.as_deref(), Some(m.id.as_str()));
    assert!(txt.contains(&format_snapshot_time(m)), "状态/列表缺时间：{txt}");
    assert!(txt.contains(&format_size_kb(m.bytes)), "列表缺大小：{txt}");
    assert!(txt.contains("完全相同"), "刚拍的快照与当前内容应无差异：{txt}");

    // 直接调方法再拍一份：列表 +1。
    assert!(h.app.history_take_snapshot());
    assert_eq!(store.list("新章.md").unwrap().len(), 2);
    assert_eq!(h.app.history.metas.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_outside_project_shows_clear_hints_in_both_languages() {
    // 无工程（Harness::new 默认没有 project）
    let mut h = H::new(1511.0, "未命名草稿\n");
    h.app.history_open = true;
    let out = h.settle(6);
    let txt = painted_text(&out);
    assert!(txt.contains("版本历史"), "{txt}");
    assert!(txt.contains("只在工程里可用"), "非工程文档应看到提示：{txt}");
    assert!(h.area("history").is_some());
    assert!(h.app.history.metas.is_empty());
    // 没有工程时动作返回 false 并给出同一条人话，不 panic
    assert!(!h.app.history_take_snapshot());
    assert!(!h.app.history_restore("20261215-000000"));
    let txt = painted_text(&h.settle(2));
    assert!(txt.contains("只在工程里可用"), "失败原因应显示在面板里：{txt}");

    // 英文：面板内不夹中文
    h.app.lang = Lang::En;
    let out = h.settle(4);
    let area = h.area("history").unwrap();
    let joined = texts_in(&out, area).join("\n");
    assert!(joined.contains("Version history"), "{joined}");
    assert!(joined.contains("available in projects only"), "{joined}");
    assert!(!has_cjk(&joined), "英文面板里夹了中文：{joined}");

    // 有工程，但文档还没保存进工程（没有 path）
    let dir = tmp_root("gates");
    let _ = Project::create(&dir, "F20").unwrap();
    h.app.project = Some(Project::open(&dir).unwrap());
    h.idle();
    let out = h.settle(3);
    let joined = texts_in(&out, h.area("history").unwrap()).join("\n");
    assert!(joined.contains("has not been saved"), "未保存文档提示缺失：{joined}");
    assert!(!has_cjk(&joined), "英文面板里夹了中文：{joined}");

    // 有 path，但不在打开的工程根之下
    let other = tmp_root("gates-outside");
    let outside = other.join("外部.md");
    std::fs::write(&outside, "外部\n").unwrap();
    h.app.doc_mut().path = Some(outside.clone());
    h.idle();
    let out = h.settle(3);
    let joined = texts_in(&out, h.area("history").unwrap()).join("\n");
    assert!(joined.contains("outside the open project"), "工程外文档提示缺失：{joined}");
    assert!(!has_cjk(&joined), "英文面板里夹了中文：{joined}");

    // 中文对应文案
    h.app.lang = Lang::Zh;
    let out = h.settle(3);
    let joined = texts_in(&out, h.area("history").unwrap()).join("\n");
    assert!(joined.contains("不在打开的工程中"), "{joined}");
    assert!(!joined.contains("Version history"));

    h.tap(Key::Escape);
    assert!(!h.app.history_open, "Esc 应能关掉提示态面板");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

#[test]
fn history_english_ui_has_no_chinese_with_snapshots() {
    let dir = tmp_root("english");
    let file = dir.join("chapter.md");
    let current = "alpha\nbeta\n";
    std::fs::write(&file, current).unwrap();
    let _ = Project::create(&dir, "F20").unwrap();
    let store = SnapshotStore::new(&dir);
    let _ = store.create("chapter.md", "alpha\nold beta\n", Some("手动")).unwrap();
    let _ = store.create("chapter.md", "alpha\nolder\n", None).unwrap();
    let mut h = H::new(1520.0, "");
    attach(&mut h, &dir, "chapter.md", current);
    h.app.lang = Lang::En;
    h.idle();
    h.app.history_open = true;
    let out = h.settle(8);
    let joined = texts_in(&out, h.area("history").unwrap()).join("\n");
    for want in ["Version history", "Manual", "Auto", "KB", "Take snapshot", "Restore this snapshot", "Compared with current text"] {
        assert!(joined.contains(want), "英文面板缺「{want}」：{joined}");
    }
    assert!(!has_cjk(&joined), "英文面板里夹了中文：{joined}");
    // 选中一条（英文状态）→ diff 前缀仍是 + / -，状态为英文
    assert!(h.app.history_select(0));
    let out = h.settle(4);
    let joined = texts_in(&out, h.area("history").unwrap()).join("\n");
    assert!(joined.contains("+old beta") || joined.contains("+beta") || joined.contains("+new"), "{joined}");
    assert!(!has_cjk(&joined), "英文 diff 面板里夹了中文：{joined}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_restore_with_unsaved_edits_saves_buffer_first() {
    let dir = tmp_root("dirty");
    let file = dir.join("稿.md");
    std::fs::write(&file, "磁盘上的版本\n").unwrap();
    let _ = Project::create(&dir, "F20").unwrap();
    let store = SnapshotStore::new(&dir);
    let target = store.create("稿.md", "更早的版本\n", None).unwrap();

    let mut h = H::new(1523.0, "");
    let unsaved = "编辑器里还没保存的改动\n";
    attach(&mut h, &dir, "稿.md", unsaved);
    // 磁盘上还是「磁盘上的版本」，编辑器里有未保存改动。
    h.app.doc_mut().dirty = true;
    h.idle();
    h.app.history_open = true;
    h.settle(6);
    assert!(h.app.history_select(0));
    assert_eq!(h.app.history.selected.as_deref(), Some(target.id.as_str()));
    assert!(h.app.history_restore_selected());

    assert_eq!(f_doc_text(&h), "更早的版本\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "更早的版本\n");
    assert!(!h.app.doc().dirty);
    let metas = store.list("稿.md").unwrap();
    assert_eq!(metas.len(), 3, "原快照 + 未保存改动快照 + 恢复前自动：{metas:?}");
    let restore_safety: Vec<_> = metas.iter().filter(|m| m.label.as_deref() == Some(RESTORE_LABEL)).collect();
    assert_eq!(restore_safety.len(), 1, "store 的恢复前自动应恰好一条");
    assert_eq!(store.read_body(restore_safety[0]).unwrap(), "磁盘上的版本\n", "store 的恢复前自动拍的是磁盘状态");
    let unsaved_safety: Vec<_> = metas.iter().filter(|m| m.label.as_deref() == Some(UNSAVED_SAFETY_LABEL)).collect();
    assert_eq!(unsaved_safety.len(), 1, "未保存改动应另存一条快照");
    assert_eq!(store.read_body(unsaved_safety[0]).unwrap(), unsaved, "未保存的改动必须先存进快照");
    let status = h.app.history.status.clone().expect("状态行应有成功提示");
    assert!(!status.error);
    assert!(status.text.contains("未保存的改动"), "状态行要告诉用户未保存改动也存了：{}", status.text);
    let txt = painted_text(&h.settle(3));
    assert!(txt.contains("已恢复到"), "{txt}");
    assert!(txt.contains(UNSAVED_SAFETY_LABEL), "列表里应看到未保存改动的快照：{txt}");

    // 撤销回到未保存的编辑器状态（内容不丢）
    h.key_chord(ctrl(), Key::Z);
    assert_eq!(f_doc_text(&h), unsaved);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_restore_failure_keeps_buffer_and_explains() {
    let dir = tmp_root("fail");
    let file = dir.join("章.md");
    let current = "当前内容\n";
    std::fs::write(&file, current).unwrap();
    let _ = Project::create(&dir, "F20").unwrap();
    let store = SnapshotStore::new(&dir);
    let s1 = store.create("章.md", "快照内容\n", Some("手动")).unwrap();

    let mut h = H::new(1531.0, "");
    attach(&mut h, &dir, "章.md", current);
    h.app.history_open = true;
    h.settle(6);
    assert!(h.app.history_select(0));

    // 锁定 → 拒绝恢复，不改 buffer，不产生快照
    h.app.doc_mut().locked = true;
    assert!(!h.app.history_restore_selected());
    assert_eq!(f_doc_text(&h), current);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), current);
    let st = h.app.history.status.clone().unwrap();
    assert!(st.error && st.text.contains("已锁定"), "{:?}", st);
    let txt = painted_text(&h.settle(3));
    assert!(txt.contains("已锁定"), "面板里应显示错误原因：{txt}");
    assert_eq!(store.list("章.md").unwrap().len(), 1, "被拒绝的恢复不该产生快照");
    h.app.doc_mut().locked = false;

    // 只读 → 拒绝恢复
    h.app.doc_mut().readonly = true;
    assert!(!h.app.history_restore_selected());
    let st = h.app.history.status.clone().unwrap();
    assert!(st.error && st.text.contains("只读"), "{:?}", st);
    assert_eq!(f_doc_text(&h), current);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), current);
    assert_eq!(store.list("章.md").unwrap().len(), 1);
    h.app.doc_mut().readonly = false;

    // 快照正文丢了 → 选中时读到明确错误；恢复失败不改 buffer、不改磁盘
    let blob = orditex_store::HistoryStore::new(&dir).doc_blob(&s1.id, "章.md").unwrap().unwrap();
    let object = dir.join(".orditex/history/objects").join(&blob.chunks[0].hash[..2]).join(&blob.chunks[0].hash);
    std::fs::remove_file(object).unwrap();
    assert!(h.app.history_select(0), "选中本身应成功（错误记在 diff_error）");
    assert!(h.app.history.diff.is_none());
    let err = h.app.history.diff_error.clone().expect("应记下读正文失败");
    assert!(err.contains("读取快照失败"), "{err}");
    let txt = painted_text(&h.settle(3));
    assert!(txt.contains("读取快照失败"), "{txt}");
    assert!(!h.app.history_restore_selected());
    assert_eq!(f_doc_text(&h), current, "恢复失败时 buffer 不能动");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), current, "恢复失败时磁盘不能动");
    let st = h.app.history.status.clone().unwrap();
    assert!(st.error && st.text.contains("恢复失败"), "{:?}", st);
    assert_eq!(store.list("章.md").unwrap().len(), 1, "读不到正文时 store 在拍安全快照之前就失败了");

    // 没选中就恢复 → 明确提示，不崩
    h.app.history.selected = None;
    assert!(!h.app.history_restore_selected());
    let st = h.app.history.status.clone().unwrap();
    assert!(st.error && st.text.contains("先在左侧选择"), "{:?}", st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_entry_is_reachable_from_menu_palette_and_shortcut() {
    let mut app = OrditexApp::new_for_test();
    // 工程专属：无工程时视图菜单没有它、命令面板也搜不到；打开工程才出现在「工程」菜单（槽位 4）。
    let menu_dir = tmp_root("project-menu");
    let view_plain: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 3).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(!view_plain.iter().any(|l| l.contains("版本历史")), "无工程时视图菜单不该挂工程专属的版本历史：{view_plain:?}");
    assert!(orditex_gui::ui::titlebar::menu_items(&app, 4).is_empty(), "无工程时没有工程菜单");
    let visible_plain = orditex_gui::ui::palette::visible_items_for_test(&app);
    assert!(!visible_plain.iter().any(|(id, ..)| *id == "view.history"), "无工程时命令面板不该出现版本历史");
    let _p = Project::create(&menu_dir, "F20 入口").unwrap();
    app.project = Some(Project::open(&menu_dir).unwrap());
    let view: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 4)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(view.iter().any(|l| l == "版本历史…"), "工程菜单缺版本历史：{view:?}");
    let view3: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 3).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(!view3.iter().any(|l| l.contains("版本历史")), "版本历史应从视图菜单移走：{view3:?}");
    assert!(!view.iter().any(|l| l == "快照时间轴…"), "旧的快照时间轴菜单项应删除：{view:?}");
    app.lang = Lang::En;
    let en_view: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 4)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(en_view.iter().any(|l| l == "Version history…"), "英文工程菜单缺条目：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = orditex_gui::ui::palette::all_items_for_test();
    let item = pal.iter().find(|(id, _, _)| *id == "view.history").expect("命令面板缺 view.history");
    assert_eq!(item.1, "版本历史");
    assert_eq!(item.2, "Version history");
    assert!(!has_cjk(item.2), "命令面板英文名夹了中文");
    assert!(!pal.iter().any(|(id, ..)| *id == "view.timeline"), "命令面板不再保留重复的 view.timeline");
    let visible_proj = orditex_gui::ui::palette::visible_items_for_test(&app);
    assert!(visible_proj.iter().any(|(id, ..)| *id == "view.history"), "有工程时命令面板应出现版本历史");
    assert_eq!(orditex_gui::shortcuts::hint("view.history"), "Ctrl+Shift+H");
    let sc = orditex_gui::shortcuts::ALL.iter().find(|s| s.id == "view.history").expect("shortcuts::ALL 缺 view.history");
    assert_eq!(sc.keys, "Ctrl+Shift+H");
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");

    // Ctrl+H 仍然只开替换（Ctrl+Shift+H 不能被宽松匹配成替换）
    let mut h = H::new(1543.0, "正文\n");
    h.key_chord(ctrl(), Key::H);
    assert!(h.app.find_open && h.app.find_replace_mode, "Ctrl+H 应仍是替换");
    assert!(!h.app.history_open, "Ctrl+H 不该打开版本历史");
    h.app.find_open = false;
    h.app.find_replace_mode = false;
    h.idle();

    // Ctrl+Shift+H：无工程时不打开面板，而是给出可读提示（正常入口只开统一版本历史面板）
    h.app.last_error = None;
    h.key_chord(ctrl_shift(), Key::H);
    assert!(!h.app.history_open && !h.app.timeline_open, "无工程时 Ctrl+Shift+H 不开面板");
    assert!(!h.app.find_open, "Ctrl+Shift+H 不该同时打开查找/替换");
    let feedback = h.app.last_error.clone().unwrap_or_default() + " " + &h.app.toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>().join(" | ");
    assert!(feedback.contains("版本历史") && feedback.contains("工程"), "无工程时应说明版本历史需在工程中打开：{feedback:?}");

    // 无工程：命令面板搜「版本历史」搜不到，Enter 不能打开工程专属动作。
    h.app.lang = Lang::Zh;
    h.app.palette_open = true;
    h.app.palette_query = "版本历史".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.idle();
    assert!(!h.app.history_open && !h.app.timeline_open, "无工程时命令面板不该命中版本历史");
    assert!(h.app.palette_open, "无结果时命令面板留着等改查询");
    h.tap(Key::Escape);
    h.idle();
    // 有工程：命令面板真执行：搜「版本历史」→ Enter → 面板打开
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.app.sidebar.mode = Some(Mode::Binder);
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "版本历史".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.timeline_open && !h.app.history_open, "有工程时命令面板里执行版本历史应打开统一面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    h.tap(Key::Escape);
    assert!(!h.app.timeline_open && !h.app.history_open);
    let _ = std::fs::remove_dir_all(&menu_dir);
}

#[test]
fn history_follows_active_doc_and_project_root() {
    let dir_a = tmp_root("switch-a");
    let dir_b = tmp_root("switch-b");
    for (dir, tag) in [(&dir_a, "甲工程快照"), (&dir_b, "乙工程快照")] {
        std::fs::write(dir.join("章.md"), "甲文\n").unwrap();
        let _ = Project::create(dir, "F20").unwrap();
        let _ = SnapshotStore::new(dir).create("章.md", "旧\n", Some(tag)).unwrap();
    }
    std::fs::write(dir_a.join("另一章.md"), "乙文\n").unwrap();
    let _ = SnapshotStore::new(&dir_a).create("另一章.md", "另一旧\n", Some("另一章标签")).unwrap();

    let mut h = H::new(1553.0, "");
    attach(&mut h, &dir_a, "章.md", "甲文\n");
    h.app.history_open = true;
    let txt = painted_text(&h.settle(6));
    assert!(txt.contains("甲工程快照"), "{txt}");
    assert!(!txt.contains("乙工程快照") && !txt.contains("另一章标签"), "只该列当前文档的快照：{txt}");

    // 同一工程里切到另一个标签（另一份文档）→ 列表换成它的
    h.app.docs.push(Document::untitled(h.app.lang));
    let idx = h.app.docs.len() - 1;
    {
        let d = &mut h.app.docs[idx];
        d.path = Some(dir_a.join("另一章.md"));
        d.title = "另一章.md".into();
        d.buffer = DocBuffer::from_text("另一新文\n".into());
        d.show_welcome = false;
    }
    h.app.active = idx;
    let txt = painted_text(&h.settle(6));
    assert!(txt.contains("另一章标签"), "切标签后应刷新为新文档的快照：{txt}");
    assert!(!txt.contains("甲工程快照"), "旧文档的快照不该残留：{txt}");
    assert!(h.app.history.selected.is_none());

    // 换成另一个工程根（相对路径同名 章.md）→ 列表跟着工程换
    h.app.project = Some(Project::open(&dir_b).unwrap());
    {
        let d = h.app.doc_mut();
        d.path = Some(dir_b.join("章.md"));
        d.title = "章.md".into();
        d.buffer = DocBuffer::from_text("甲文\n".into());
    }
    let txt = painted_text(&h.settle(6));
    assert!(txt.contains("乙工程快照"), "换工程后应列新工程的快照：{txt}");
    assert!(!txt.contains("另一章标签") && !txt.contains("甲工程快照"), "旧工程/旧文档的快照不该残留：{txt}");
    assert!(h.app.history.selected.is_none());
    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}

#[test]
fn history_diff_view_caps_rows_and_reports_hidden() {
    let dir = tmp_root("limit");
    let file = dir.join("长文.md");
    let old: String = (0..900).map(|i| format!("旧行{i}")).collect::<Vec<_>>().join("\n");
    let new: String = (0..900).map(|i| format!("新行{i}")).collect::<Vec<_>>().join("\n");
    std::fs::write(&file, &new).unwrap();
    let _ = Project::create(&dir, "F20").unwrap();
    let store = SnapshotStore::new(&dir);
    let m = store.create("长文.md", &old, Some("手动")).unwrap();

    let mut h = H::new(1561.0, "");
    attach(&mut h, &dir, "长文.md", &new);
    h.app.history_open = true;
    h.settle(6);
    assert!(h.app.history_select(0));
    let d = h.app.history.diff.as_ref().expect("diff 未计算");
    assert_eq!(d.added, 900);
    assert_eq!(d.removed, 900);
    assert!(!d.degraded);
    assert_eq!(d.rows.len(), 1800);
    let hidden = d.rows.len() - DIFF_SHOW_ROWS;
    assert_eq!(hidden, 1000);

    let out = h.settle(4);
    let txt = painted_text(&out);
    assert!(txt.contains(&format!("还有 {hidden} 行未显示")), "超出显示上限要有提示（应有「还有 {hidden} 行未显示」）");
    assert!(txt.contains("-旧行0"), "第一条应是删除行");
    assert!(txt.contains(&format_snapshot_time(&m)));
    // 第 800 行之后的改动不画（800 个展示行 = 前 800 条删除；最后一条 Add 在展示上限之外）
    assert!(!txt.contains("+新行899"), "上限之外的行不该画出来");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ P2 墨色 kit：旧浮层迁移后的状态/几何验收（2026-12-15）

/// 版本历史：
/// - × hover 为 kit 中性墨 `mix(surface,ink,7%)`（旧实现只有变字色，没有底）；
/// - 列表行 hover 也是中性墨；选中行持续 accent_sel；几何不变；
/// - 底部「拍一份快照」次按钮 rest surface_2 → hover 中性墨 7% → pressed 13%（旧实现 hover 是 surface+line_soft 描边）；
/// - 「恢复此快照」在未选中时禁用为向纸退 55% 的墨块，选中后是可用墨印 ink，hover 向纸 8%；不再有任何 rect_stroke。
#[test]
fn kit_states_drive_history_rows_and_action_buttons() {
    let dir = tmp_root("kitstates");
    let file = dir.join("章.md");
    let current = "旧文本\n新第二行\n";
    std::fs::write(&file, current).unwrap();
    let _ = Project::create(&dir, "F20 kit").unwrap();
    let store = SnapshotStore::new(&dir);
    let auto = store.create("章.md", "最初\n", None).unwrap();
    let manual = store.create("章.md", "旧文本\n第二行\n", Some("手动")).unwrap();
    let mut h = H::new(1481.0, "");
    attach(&mut h, &dir, "章.md", current);
    h.app.history_open = true;
    let _ = h.settle(8);
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let paper = theme::paper();
    let has = |out: &FullOutput, rect: Rect, fill: egui::Color32| painted_rects(out).iter().any(|r| r.rect == rect && r.fill == fill);

    let (take, restore, close) = (
        h.app.history.take_rect.expect("拍快照按钮热区"),
        h.app.history.restore_rect.expect("恢复按钮热区"),
        h.app.history.close_rect.expect("关闭热区"),
    );
    assert_eq!((close.width(), close.height()), (22.0, 22.0), "× 仍保持历史浮层原有 22×22 热区");

    // ×：hover = mix(surface, ink, 7%)（旧实现只换字色不垫底）
    let _ = h.frame(vec![Event::PointerMoved(close.center())]);
    let out_c = h.idle();
    assert!(has(&out_c, close, theme::mix(surface, ink, 0.07)), "× hover 应是所在 surface 上的中性墨 7%");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let _ = h.idle();

    // 行 hover：未选中行是中性墨 7%，不是旧 theme::hover()；行 rect 不因 hover 改变。
    h.app.history.selected = None;
    let out = h.idle();
    let _ = out;
    let row = h.app.history.row_rects.iter().find(|(id, _)| id == &manual.id).expect("手动快照行").1;
    let _ = h.frame(vec![Event::PointerMoved(row.center())]);
    let out = h.idle();
    assert!(has(&out, row, theme::mix(surface, ink, 0.07)), "未选中行 hover = mix(surface, ink, 7%)");
    assert!(!has(&out, row, theme::accent_sel()), "未选中行 hover 不应是 accent_sel");
    let row_hover_rect = h.app.history.row_rects.iter().find(|(id, _)| id == &manual.id).unwrap().1;
    assert_eq!(row_hover_rect, row, "hover 不改变行几何");
    assert!(h.app.history.selected.is_none(), "hover 不应改变选中");

    // 点选该行：选中底色 accent_sel 持续留下；行 rect 逐像素不变。
    h.click(row.center());
    let out = h.settle(4);
    let row_sel = h.app.history.row_rects.iter().find(|(id, _)| id == &manual.id).expect("选中后仍在").1;
    assert_eq!(row_sel, row, "选中前后行 rect 必须一致");
    assert_eq!(h.app.history.selected.as_deref(), Some(manual.id.as_str()));
    assert!(has(&out, row_sel, theme::accent_sel()), "选中行底 = accent_sel");

    // 恢复按钮：未选中时禁用墨块 → 选中后可用 ink；hover 向纸 8%；按钮热区不变。
    assert_eq!(h.app.history.restore_rect, Some(restore), "恢复按钮 rect 不随列表状态漂移");
    let out = h.idle();
    assert!(has(&out, restore, ink), "选中快照后恢复按钮应为可用墨印 ink");
    let _ = h.frame(vec![Event::PointerMoved(restore.center())]);
    let out = h.idle();
    assert!(has(&out, restore, theme::mix(ink, paper, 0.08)), "恢复主按钮 hover = mix(ink, paper, 8%)");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let _ = h.idle();
    assert_eq!(h.app.history.restore_rect, Some(restore), "hover 不改变按钮几何");

    // 次按钮「拍一份快照」：rest surface_2 → hover 中性 7% → pressed 13%；不再出现描边矩形（stroke 非零）。
    let out = h.idle();
    assert!(has(&out, take, s2), "拍快照次按钮静止 = surface_2 实底");
    let _ = h.frame(vec![Event::PointerMoved(take.center())]);
    let out = h.idle();
    assert!(has(&out, take, theme::mix(s2, ink, 0.07)), "次按钮 hover = mix(surface_2, ink, 7%)");
    let down = Event::PointerButton { pos: take.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![down]);
    assert!(has(&out, take, theme::mix(s2, ink, 0.13)), "次按钮 pressed = mix(surface_2, ink, 13%)");
    let up = Event::PointerButton { pos: take.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(4);
    assert!(h.app.history.metas.iter().any(|m| m.label.as_deref() == Some("拍快照") || m.id == auto.id), "已有快照仍在；真实点击行为由既有用例覆盖");
    // 所有落在 take/restore 两枚按钮上的矩形都不带描边（kit 无 stroke；焦点用色块光环/左条）。
    let live_out = h.idle();
    for r in painted_rects(&live_out) {
        for b in [take, restore] {
            if r.rect.intersects(b) && r.rect.width() <= b.width() + 8.0 && r.rect.height() <= b.height() + 8.0 {
                assert_eq!(r.stroke.width, 0.0, "kit 按钮不应再用描边：{r:?}");
            }
        }
    }
    let _ = manual;
    let _ = std::fs::remove_dir_all(&dir);
}
