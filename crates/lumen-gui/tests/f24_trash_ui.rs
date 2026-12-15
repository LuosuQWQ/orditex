//! F-24 GUI 验收：回收站 + 归档还原（无头驱动 `LumenApp::ui`）。
//!
//! 真造工程、真走存储层（`TrashStore` / `Project::move_to_trash` / `restore_archived`），
//! 再用合成事件点面板上的按钮：删除进回收站 → 恢复 / 换名恢复 / 永久删除 / 清空，
//! 归档行右键还原，中英两套文案，以及两段式确认的一次点击不落盘。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::{Document, LumenApp};
use lumen_gui::i18n::Lang;
use lumen_gui::sidebar::actions::{self, MenuAction};
use lumen_gui::sidebar::{Mode, Row, RowKind};
use lumen_gui::theme;
use lumen_gui::ui::trash::{
    self, can_restore, count_text, empty_copy, format_deleted_at, format_size, no_project_copy,
    state_note, TrashConfirm,
};
use lumen_store::{Project, TrashEntry, TrashKind, TrashState, TrashStore};

const DT: f64 = 1.0 / 60.0;

static TMP_SEQ: Mutex<u64> = Mutex::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = {
        let mut g = TMP_SEQ.lock().unwrap_or_else(|e| e.into_inner());
        *g += 1;
        *g
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("lumen-f24ui-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rm(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

/// 造一个真工程：两章正文（在「第一卷/」里）+ 一份封面。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "# 第一章\n\n正文一\n").unwrap();
    std::fs::write(dir.join("第一卷/第二章.md"), "# 第二章\n\n正文二\n").unwrap();
    std::fs::write(dir.join("封面.md"), "# 封面\n").unwrap();
    let project = Project::create(&dir, "F-24").unwrap();
    (dir, project)
}

/// 只用 ASCII 文件名的工程：英文界面的错误 / 文案检查里，文件名不算「夹中文」。
fn fixture_ascii(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    std::fs::write(dir.join("notes.md"), "# Notes\n\nHello there.\n").unwrap();
    std::fs::write(dir.join("draft.md"), "# Draft\n\nSecond file.\n").unwrap();
    let project = Project::create(&dir, "F-24 EN").unwrap();
    (dir, project)
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c))
}

// ============================================================ 帧驱动 harness（照 ui51 / f20 的最小版）

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "Draft".to_string();
        app.doc_mut().buffer = DocBuffer::from_text("# Draft\n\nBody text\n".to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h) };
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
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

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let out = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(2);
        out
    }

    fn tap(&mut self, key: Key) {
        let down = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let up = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        self.frame(vec![down, up]);
        self.settle(2);
    }

    /// 鼠标悬停到某个点等两帧（悬停态 / tooltip 用）。
    fn hover_at(&mut self, p: Pos2) -> FullOutput {
        self.frame(vec![Event::PointerMoved(p)]);
        self.idle()
    }
}

/// 工程装进 app（Binder 模式、展开「第一卷」）。
fn with_project(h: &mut H, project: Project) {
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Binder);
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    h.idle();
    h.idle();
}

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

/// 回收站面板这一块里画出来的字（英文界面查「有没有夹中文」用；测试文档是全 ASCII 的）。
fn panel_text(h: &H, out: &FullOutput) -> String {
    texts_in(out, h.app.trash_hits.panel).join("\n")
}

fn toasts(h: &H) -> Vec<String> {
    h.app.toasts.iter().map(|t| t.text.clone()).collect()
}

fn sidebar_toast(h: &H) -> String {
    h.app.sidebar.toast.clone().map(|(m, _)| m).unwrap_or_default()
}

fn doc_text(d: &Document) -> String {
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn fake_row(key: &str, archived: bool, locked: bool) -> Row {
    Row {
        key: key.to_string(),
        title: key.to_string(),
        depth: 0,
        kind: RowKind::Doc,
        has_children: false,
        expanded: false,
        label: None,
        status: None,
        words: 0,
        favorite: false,
        path: None,
        prev_sibling: None,
        archived,
        locked,
    }
}

// ============================================================ 删除进回收站（工程模式）

#[test]
fn project_delete_moves_doc_to_trash_and_closes_its_tab() {
    let (dir, project) = fixture("del");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);

    // 打开「第一卷/第一章.md」，记下内容
    let abs = dir.join("第一卷").join("第一章.md");
    let bytes = std::fs::read(&abs).unwrap();
    let doc = Document::from_path(abs.clone()).expect("打开文档");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.idle();
    assert_eq!(h.app.docs[h.app.active].path.as_deref(), Some(abs.as_path()));

    let ok = actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0);
    assert!(ok, "工程里的文档删除应当成功：{:?}", h.app.last_error);

    // 原位置不再有它；回收站里有，且记录着原路径 / 内容大小 / Ready
    assert!(!abs.exists(), "原位置不该还留着文件");
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1, "回收站条目数不对：{list:?}");
    let e = &list[0];
    assert_eq!(e.original_path, "第一卷/第一章.md");
    assert_eq!(e.title, "第一章", "标题应沿用 manifest 里那个：{e:?}");
    assert_eq!(e.state, TrashState::Ready);
    assert_eq!(e.bytes, bytes.len() as u64);
    assert!(e.problem.is_none());

    // manifest 已落盘：重开工程看不到它，其它两篇还在
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("第一卷/第一章.md").is_none(), "重开工程后文档还登记着");
    assert_eq!(reopened.docs(), vec!["封面.md".to_string(), "第一卷/第二章.md".to_string()]);
    assert!(dir.join("第一卷/第二章.md").exists());
    assert!(dir.join("封面.md").exists());

    // 指向被删文件的标签被关掉（不会留着写回幽灵路径）
    assert!(
        h.app.docs.iter().all(|d| d.path.as_deref() != Some(abs.as_path())),
        "指向被删文件的标签没关：{:?}",
        h.app.docs.iter().map(|d| d.path.clone()).collect::<Vec<_>>()
    );
    assert!(h.app.active < h.app.docs.len());

    // 成功提示：走侧栏 toast，说清楚去了回收站（不是「已删除」）
    let msg = sidebar_toast(&h);
    assert!(msg.contains("回收站"), "成功提示应说移到回收站：{msg:?}");
    assert_eq!(msg, "已移到回收站");

    // 侧栏重扫后这一行消失
    h.settle(3);
    assert!(
        !h.app.sidebar.rows.iter().any(|r| r.key == "第一卷/第一章.md"),
        "删除后侧栏还挂着旧行：{:?}",
        h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>()
    );
    rm(&dir);
}

#[test]
fn deleting_the_last_open_tab_leaves_one_untitled_tab() {
    let (dir, project) = fixture("lasttab");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    // 只剩一个指向「封面.md」的标签
    let doc = Document::from_path(dir.join("封面.md")).unwrap();
    h.app.docs = vec![doc];
    h.app.active = 0;
    h.idle();
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    assert_eq!(h.app.docs.len(), 1, "删光后应补一个未命名标签");
    assert!(h.app.docs[0].path.is_none(), "补的应是未命名（没有磁盘路径）的标签");
    assert_eq!(h.app.active, 0);
    assert!(!dir.join("封面.md").exists());
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1);
    rm(&dir);
}

#[test]
fn project_folder_delete_trashes_subtree_and_closes_tabs_by_prefix() {
    let (dir, project) = fixture("deldir");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let ch2 = dir.join("第一卷").join("第二章.md");
    let cover = dir.join("封面.md");
    h.app.docs.push(Document::from_path(ch2.clone()).unwrap());
    h.app.docs.push(Document::from_path(cover.clone()).unwrap());
    h.app.active = 2;
    let bytes_ch2 = std::fs::read(&ch2).unwrap();
    h.settle(1);
    assert_eq!(h.app.docs[h.app.active].path.as_deref(), Some(cover.as_path()));

    // 侧栏里选中了文件夹里的一项：删文件夹后选中也要清掉
    h.app.sidebar.selected = Some("第一卷/第二章.md".to_string());
    let ok = actions::delete_row(&mut h.app, "第一卷", 2.0);
    assert!(ok, "工程里删文件夹应当成功：{:?}", h.app.last_error);

    assert!(!dir.join("第一卷").exists(), "文件夹应整个离开原位置");
    assert!(cover.exists(), "没删到的封面被动了");
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].kind, TrashKind::Folder, "应记成文件夹条目：{list:?}");
    assert_eq!(list[0].original_path, "第一卷");
    assert!(list[0].bytes >= bytes_ch2.len() as u64 + 1, "文件夹大小应含子树：{list:?}");

    // 子树的标签按前缀匹配全部关掉；封面那个标签还在、仍是活动标签
    assert!(
        h.app.docs.iter().all(|d| !d.path.as_ref().map(|p| p.starts_with(dir.join("第一卷"))).unwrap_or(false)),
        "文件夹里的标签没关干净：{:?}",
        h.app.docs.iter().map(|d| d.path.clone()).collect::<Vec<_>>()
    );
    assert!(
        h.app.docs.iter().any(|d| d.path.as_deref() == Some(cover.as_path())),
        "文件夹外的封面标签被误关了"
    );
    assert_eq!(h.app.docs[h.app.active].path.as_deref(), Some(cover.as_path()), "活动标签应落回封面上");
    assert!(h.app.sidebar.selected.is_none(), "选中项在被删的子树里，应清空：{:?}", h.app.sidebar.selected);

    // manifest 已落盘：重开工程只剩下封面
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("第一卷").is_none());
    assert!(reopened.node("第一卷/第二章.md").is_none());
    assert_eq!(reopened.docs(), vec!["封面.md".to_string()]);
    assert_eq!(sidebar_toast(&h), "已移到回收站");
    rm(&dir);
}

#[test]
fn file_mode_delete_without_project_is_unchanged_and_direct() {
    let dir = tmpdir("filemode");
    std::fs::write(dir.join("随手记.md"), "# 随手记\n").unwrap();
    std::fs::write(dir.join("留着.md"), "# 留着\n").unwrap();
    let mut h = H::new(1280.0, 800.0);
    h.app.project = None;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    for _ in 0..60 {
        h.idle();
        if h.app.sidebar.rows.iter().any(|r| r.key == "随手记.md") {
            break;
        }
    }
    assert!(h.app.sidebar.rows.iter().any(|r| r.key == "随手记.md"), "文件模式的行还没扫出来");

    let ok = actions::delete_row(&mut h.app, "随手记.md", 1.0);
    assert!(ok, "{:?}", h.app.last_error);
    assert!(!dir.join("随手记.md").exists(), "文件模式仍应直接删掉");
    assert!(dir.join("留着.md").exists(), "删错了文件");
    assert!(!dir.join(".lumen").exists(), "文件模式不该造出 .lumen/trash");
    assert_eq!(sidebar_toast(&h), "已删除", "文件模式删除的成功文案保持原样");
    rm(&dir);
}

#[test]
fn files_view_with_project_open_routes_project_docs_to_trash() {
    let (dir, project) = fixture("filesproj");
    let mut h = H::new(1280.0, 800.0);
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.expanded.insert("第一卷".to_string());
    h.app.sidebar.invalidate();
    for _ in 0..120 {
        h.idle();
        if h.app.sidebar.rows.iter().any(|r| r.key == "封面.md") {
            break;
        }
    }
    assert!(
        h.app.sidebar.rows.iter().any(|r| r.key == "封面.md"),
        "文件模式的行还没扫出来：{:?}",
        h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>()
    );
    let ok = actions::delete_row(&mut h.app, "封面.md", 1.0);
    assert!(ok, "开着工程时从「文件」视图删工程里的文档也应进回收站：{:?}", h.app.last_error);
    assert!(!dir.join("封面.md").exists());
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].original_path, "封面.md");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("封面.md").is_none(), "manifest 应已摘掉该文档并落盘");
    assert_eq!(sidebar_toast(&h), "已移到回收站");
    rm(&dir);
}

#[test]
fn locked_and_archived_docs_are_refused_without_touching_files() {
    // ---- 锁定的文档：拒绝，原件不动，回收站里不留条目 ----
    let (dir, mut project) = fixture("locked");
    project.set_locked("封面.md", true).unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let ok = actions::delete_row(&mut h.app, "封面.md", 1.0);
    assert!(!ok, "锁定的文档不该被删");
    assert!(dir.join("封面.md").exists(), "被拒绝的删除动了原件");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "被拒绝的删除不该留下半截条目");
    let err = h.app.last_error.clone().expect("被拒绝要给原因");
    assert!(err.contains("锁定"), "中文原因应说明锁定：{err}");
    assert_eq!(h.app.sidebar.toast, None, "失败不该弹成功 toast");
    assert!(!h.app.docs.iter().any(|d| d.path.is_some()), "标签不该受影响");

    // 英文界面：原因全英文、不夹中文
    h.app.lang = Lang::En;
    h.app.last_error = None;
    let ok = actions::delete_row(&mut h.app, "封面.md", 1.0);
    assert!(!ok);
    let err = h.app.last_error.clone().unwrap();
    assert!(err.contains("locked") && !has_cjk(&err), "英文错误夹了中文或没说锁定：{err}");
    assert!(dir.join("封面.md").exists(), "英文界面下被拒绝的删除也不能动原件");

    // ---- 归档区里的文档：不进回收站，提示先还原 ----
    h.app.lang = Lang::Zh;
    h.app.last_error = None;
    let mut p = h.app.project.take().unwrap();
    let archived_rel = p.archive("第一卷/第二章.md").unwrap();
    p.save().unwrap();
    h.app.project = Some(p);
    h.app.sidebar.expanded.insert(".lumen/archive".to_string());
    h.app.sidebar.invalidate();
    h.settle(2);
    let archived_abs = dir.join(".lumen").join("archive").join("第一卷").join("第二章.md");
    assert!(archived_abs.exists());
    let ok = actions::delete_row(&mut h.app, &archived_rel, 2.0);
    assert!(!ok, "归档区里的文档不该被删进回收站");
    assert!(archived_abs.exists(), "被拒绝的删除动了归档里的文件");
    let err = h.app.last_error.clone().expect("要给原因");
    assert!(err.contains("还原") || err.contains("归档"), "原因应指出去还原：{err}");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "归档文档被拒后回收站不该有条目");

    // ---- 归档文件夹本身（特殊行）：不走 delete_row 直接删盘 ----
    h.app.last_error = None;
    let ok = actions::delete_row(&mut h.app, ".lumen/archive", 2.0);
    assert!(!ok, "归档文件夹不能拿通用删除去动");
    assert!(dir.join(".lumen/archive").is_dir(), "归档文件夹被误删了");
    assert!(h.app.last_error.is_some(), "应说明去哪里删归档");
    rm(&dir);
}
// ============================================================ App 层：恢复 / 冲突 / 换名

fn only_entry(dir: &PathBuf) -> TrashEntry {
    let mut list = TrashStore::new(dir).list().unwrap();
    assert_eq!(list.len(), 1, "预期回收站里只有一条：{list:?}");
    list.remove(0)
}

#[test]
fn trash_restore_puts_file_back_byte_for_byte() {
    let (dir, project) = fixture("restore");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let abs = dir.join("第一卷").join("第一章.md");
    let bytes = std::fs::read(&abs).unwrap();
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let id = only_entry(&dir).id;

    let ok = h.app.trash_restore_entry(&id, false);
    assert!(ok, "恢复失败：{:?}", h.app.last_error);
    assert!(abs.exists(), "文件没回到原相对路径");
    assert_eq!(std::fs::read(&abs).unwrap(), bytes, "恢复后的内容不是逐字节一致");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "恢复成功后回收站应为空");
    assert!(h.app.last_error.is_none(), "成功后不该留错误：{:?}", h.app.last_error);
    assert!(h.app.trash_error.is_none() && h.app.trash_conflict.is_none());

    // manifest 落盘：重开工程能看到它，并且回到了原来的顺序（第一章、第二章）
    let reopened = Project::open(&dir).unwrap();
    let node = reopened.node("第一卷/第一章.md").expect("重开工程看不到恢复的文档");
    assert!(!node.meta.archived);
    assert_eq!(reopened.docs(), vec!["封面.md".to_string(), "第一卷/第一章.md".to_string(), "第一卷/第二章.md".to_string()]);

    // 侧栏能看到（Binder 行重建），并且被选中
    h.settle(3);
    assert!(
        h.app.sidebar.rows.iter().any(|r| r.key == "第一卷/第一章.md"),
        "恢复后侧栏没出现该文档：{:?}",
        h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>()
    );
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("第一卷/第一章.md"));

    // 成功提示：主动语态，和按钮「恢复」同一个词，带还原到哪
    let ts = toasts(&h);
    assert!(
        ts.iter().any(|t| t.contains("已恢复到") && t.contains("第一卷/第一章.md")),
        "恢复成功应有带路径的提示：{ts:?}"
    );
    assert!(h.app.trash_entries.is_none() || h.app.toasts.iter().any(|t| !t.error), "缓存应失效待重读");

    // 回收站面板若开着，下一帧重读后就是空状态
    h.app.open_trash();
    let out = h.settle(3);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站是空的"), "恢复后回收站面板应显示空状态：{pt}");
    assert!(h.app.trash_hits.restore.is_empty());
    rm(&dir);
}

#[test]
fn restore_conflict_does_not_overwrite_then_new_name_keeps_both() {
    let (dir, project) = fixture("conflict");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let abs = dir.join("第一卷").join("第一章.md");
    let orig_text = std::fs::read_to_string(&abs).unwrap();
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    // 原位置先放一个后来写的新文件
    let new_text = "# 新写的第一章\n\n这是我后来写的。\n";
    std::fs::write(&abs, new_text).unwrap();
    let id = only_entry(&dir).id;

    // ① 直接恢复：拒绝、不覆盖、条目还在、给出冲突原因
    let ok = h.app.trash_restore_entry(&id, false);
    assert!(!ok, "原位置被占用时不许覆盖");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text, "原位置的文件被覆盖或改动了");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "冲突失败后回收站条目必须还在");
    assert_eq!(h.app.trash_conflict.as_deref(), Some(id.as_str()), "应记下冲突条目，面板才能给「换个名字恢复」");
    let err = h.app.last_error.clone().expect("冲突要给原因");
    assert!(err.contains("已有") && err.contains("没有覆盖") && err.contains("换个名字恢复"), "冲突提示要说清原因与下一步：{err}");
    assert_eq!(h.app.trash_error.as_deref(), Some(err.as_str()), "面板内红字应与 last_error 一致");
    assert!(h.app.project.as_ref().unwrap().node("第一卷/第一章.md").is_none(), "冲突失败后 manifest 不该登记它");

    // ② 换个名字恢复：生成 第一章-2.md，原冲突文件原封不动
    let ok = h.app.trash_restore_entry(&id, true);
    assert!(ok, "换名恢复失败：{:?}", h.app.last_error);
    let renamed = dir.join("第一卷").join("第一章-2.md");
    assert!(renamed.exists(), "没有生成换名后的文件");
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), orig_text, "换名恢复的内容不对");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text, "原冲突文件被动了");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "换名恢复后回收站应为空");
    assert!(h.app.trash_conflict.is_none() && h.app.trash_error.is_none() && h.app.last_error.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已换名恢复到") && t.contains("第一卷/第一章-2.md")), "换名恢复应有对应提示：{ts:?}");

    // manifest：新名字登记了，原冲突文件不被擅自登记/覆盖
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("第一卷/第一章-2.md").is_some(), "换名恢复的文档没登记：{:?}", reopened.docs());
    // 原位置的新文件是真实存在的文档，重开工程时会被当成新增自然登记；关键是它从没被覆盖
    assert!(reopened.node("第一卷/第一章.md").is_some(), "重开工程应能看到原位置的新文档：{:?}", reopened.docs());
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text);
    rm(&dir);
}

#[test]
fn restore_refuses_when_original_path_is_open_with_unsaved_changes() {
    let (dir, project) = fixture("dirtytab");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let id = only_entry(&dir).id;

    // 用户在删掉之后又在原位置写了新文件并打开，改了还没保存
    let abs = dir.join("封面.md");
    std::fs::write(&abs, "# 新封面\n\n草稿\n").unwrap();
    let mut doc = Document::from_path(abs.clone()).unwrap();
    doc.insert_text("还没保存的改动");
    assert!(doc.dirty, "标签应是脏的");
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    let tab_before = doc_text(&h.app.docs[h.app.active]);

    let ok = h.app.trash_restore_entry(&id, false);
    assert!(!ok, "原路径有未保存的标签时不该恢复");
    let err = h.app.last_error.clone().expect("要说明为什么没恢复");
    assert!(err.contains("没保存") && err.contains("封面"), "原因应说清是哪个标签还没保存：{err}");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# 新封面\n\n草稿\n", "磁盘上的文件被动了");
    assert_eq!(doc_text(&h.app.docs[h.app.active]), tab_before, "脏标签里的内容被改了");
    assert!(h.app.docs[h.app.active].dirty, "标签的脏状态不该被清掉");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "被拒绝后条目应留在回收站");

    // 换个名字恢复写去新路径，不碰原路径的脏标签
    let ok = h.app.trash_restore_entry(&id, true);
    assert!(ok, "换名恢复不该被原路径的脏标签挡住：{:?}", h.app.last_error);
    assert!(dir.join("封面-2.md").exists(), "应换名恢复成 封面-2.md");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# 新封面\n\n草稿\n", "原路径的文件被动了");
    assert_eq!(doc_text(&h.app.docs[h.app.active]), tab_before, "脏标签内容被动了");
    rm(&dir);
}

#[test]
fn restore_english_messages_do_not_mix_chinese() {
    let (dir, project) = fixture_ascii("enrestore");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    assert_eq!(sidebar_toast(&h), "Moved to trash", "英文界面删除成功提示应为英文");
    let abs = dir.join("notes.md");
    std::fs::write(&abs, "new notes\n").unwrap();
    let id = only_entry(&dir).id;
    let ok = h.app.trash_restore_entry(&id, false);
    assert!(!ok);
    let err = h.app.last_error.clone().unwrap();
    assert!(err.contains("wasn't restored") && err.contains("Nothing was overwritten") && err.contains("Restore with a new name"), "英文冲突提示不对：{err}");
    assert!(!has_cjk(&err), "英文错误提示夹了中文：{err}");
    let ok = h.app.trash_restore_entry(&id, true);
    assert!(ok, "{:?}", h.app.last_error);
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t == "Restored as notes-2.md"), "英文换名恢复提示不对：{ts:?}");
    assert!(ts.iter().all(|t| !has_cjk(t)), "英文提示夹了中文：{ts:?}");
    rm(&dir);
}

// ============================================================ App 层：永久删除 / 清空

#[test]
fn trash_purge_entry_removes_only_that_entry() {
    let (dir, project) = fixture("purge");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    assert!(actions::delete_row(&mut h.app, "封面.md", 2.0));
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 2);
    let victim = list.iter().find(|e| e.original_path == "封面.md").unwrap().clone();
    let keep = list.iter().find(|e| e.original_path == "第一卷/第一章.md").unwrap().clone();
    let victim_dir = dir.join(".lumen/trash").join(&victim.id);
    let keep_dir = dir.join(".lumen/trash").join(&keep.id);
    assert!(victim_dir.is_dir() && keep_dir.is_dir());

    let ok = h.app.trash_purge_entry(&victim.id);
    assert!(ok, "永久删除失败：{:?}", h.app.last_error);
    assert!(!victim_dir.exists(), "被永久删除的条目目录应消失（含原件）");
    assert!(keep_dir.is_dir(), "没被点到的条目不该被动");
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, keep.id);
    assert!(h.app.trash_entries.is_none(), "成功后回收站缓存应失效待重读");
    assert!(h.app.last_error.is_none() && h.app.trash_error.is_none() && h.app.trash_confirm.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已永久删除") && t.contains("封面")), "永久删除应有提示：{ts:?}");
    // 工程里的其它文档不受影响
    assert!(dir.join("第一卷/第二章.md").exists());
    assert!(Project::open(&dir).unwrap().node("第一卷/第二章.md").is_some());
    rm(&dir);
}

#[test]
fn trash_empty_all_clears_multiple_entries_and_keeps_trash_dir() {
    let (dir, project) = fixture("emptyall");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    assert!(actions::delete_row(&mut h.app, "封面.md", 2.0));
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 2);

    let ok = h.app.trash_empty_all();
    assert!(ok, "清空失败：{:?}", h.app.last_error);
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "清空后列表应为空");
    assert!(dir.join(".lumen/trash").is_dir(), "清空后回收站目录应保留（空的）");
    let left: Vec<_> = std::fs::read_dir(dir.join(".lumen/trash")).unwrap().flatten().collect();
    assert!(left.is_empty(), "回收站目录里不该还剩东西：{left:?}");
    assert!(h.app.trash_entries.is_none());
    assert!(h.app.trash_confirm.is_none() && h.app.last_error.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("回收站已清空") && t.contains("2 条")), "清空提示应带条数：{ts:?}");

    // 三份文档都进了回收站又被清掉：工程里已无正文，但工程仍能打开、清单完好
    let reopened = Project::open(&dir).unwrap();
    assert_eq!(reopened.docs(), vec!["第一卷/第二章.md".to_string()], "清掉的应只是进过回收站的两份：{:?}", reopened.docs());
    assert!(reopened.report().missing.is_empty(), "重开工程不该把清掉的文档当缺失：{:?}", reopened.report().missing);

    // 再清一次空回收站：成功、不报错
    h.app.toasts.clear();
    let ok = h.app.trash_empty_all();
    assert!(ok, "空回收站再清一次也该成功：{:?}", h.app.last_error);
    assert!(toasts(&h).iter().any(|t| t == "回收站已清空"), "空回收站提示：{:?}", toasts(&h));
    rm(&dir);
}

#[test]
fn trash_actions_without_a_project_fail_cleanly() {
    let mut app = LumenApp::new_for_test();
    assert!(!app.trash_restore_entry("nope", false));
    assert!(app.last_error.as_deref().unwrap_or("").contains("先打开一个工程"), "{:?}", app.last_error);
    app.last_error = None;
    assert!(!app.trash_purge_entry("nope"));
    assert!(app.last_error.is_some());
    app.last_error = None;
    assert!(!app.trash_empty_all());
    assert!(app.last_error.is_some());
    app.lang = Lang::En;
    app.last_error = None;
    assert!(!app.trash_restore_entry("nope", false));
    assert!(app.last_error.as_deref().unwrap_or("").contains("Open a project first"));
}

// ============================================================ 归档还原（右键 / App 层）

#[test]
fn archived_doc_menu_offers_restore_but_archive_folder_does_not() {
    let archived_doc = Row {
        kind: RowKind::Doc,
        ..fake_row(".lumen/archive/第一卷/第一章.md", true, false)
    };
    let items = actions::menu_for(&archived_doc, true);
    assert_eq!(items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::RestoreArchive], "归档文档行的右键菜单应只有「还原到原位置」");
    assert!(items[0].enabled);
    assert_eq!(MenuAction::RestoreArchive.label(true), "还原到原位置");
    assert_eq!(MenuAction::RestoreArchive.label(false), "Restore to original location");
    assert!(!MenuAction::RestoreArchive.needs_confirm(), "还原不销毁内容，不需要二次确认");
    assert!(!has_cjk(MenuAction::RestoreArchive.label(false)));

    // 归档文件夹行：仍然是清空归档 / 删除，没有「还原」
    let arch_folder = Row { kind: RowKind::Archive, ..fake_row(".lumen/archive", false, false) };
    let items = actions::menu_for(&arch_folder, true);
    assert_eq!(items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::ClearArchive, MenuAction::DeleteArchive]);
    assert!(items.iter().all(|i| i.action != MenuAction::RestoreArchive), "归档文件夹行不该有还原");

    // 普通文档行：仍然只有归档（工程模式没有删除）
    let plain = fake_row("封面.md", false, false);
    assert_eq!(actions::menu_for(&plain, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Archive]);
    // 锁着的归档文档也能还原（还原不是编辑/删除）
    let locked_arch = Row { kind: RowKind::Doc, ..fake_row(".lumen/archive/封面.md", true, true) };
    assert_eq!(actions::menu_for(&locked_arch, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::RestoreArchive]);
    // 文件模式下归档文档行不给菜单
    assert!(actions::menu_for(&archived_doc, false).iter().all(|i| i.action != MenuAction::RestoreArchive), "文件模式不该出现归档还原");
}

#[test]
fn restore_archived_row_puts_doc_back_and_reopen_sees_it() {
    let (dir, mut project) = fixture("archrestore");
    let archived_rel = project.archive("第一卷/第一章.md").unwrap();
    project.save().unwrap();
    assert_eq!(archived_rel, ".lumen/archive/第一卷/第一章.md");
    let archived_abs = dir.join(".lumen/archive/第一卷/第一章.md");
    assert!(archived_abs.exists());
    assert!(!dir.join("第一卷/第一章.md").exists());

    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.sidebar.expanded.insert(".lumen/archive".to_string());
    h.app.sidebar.expanded.insert(".lumen/archive/第一卷".to_string());
    h.app.sidebar.invalidate();
    h.settle(3);
    let row = h.app.sidebar.rows.iter().find(|r| r.key == archived_rel).expect("侧栏应有归档行").clone();
    assert!(row.archived, "归档里的文档行 archived 应为真");
    let items = actions::menu_for(&row, true);
    assert_eq!(items.iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::RestoreArchive]);

    // 打开着的归档文档标签：还原后应跟着挪回原路径
    let doc = Document::from_path(archived_abs.clone()).expect("打开归档文档");
    let before_text = doc_text(&doc);
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    h.idle();

    // 走右键菜单同一条路：run_menu_action 把动作交回 App 层
    actions::run_menu_action(&mut h.app, &archived_rel, MenuAction::RestoreArchive, h.t + 1.0);
    assert!(h.app.last_error.is_none(), "还原失败：{:?}", h.app.last_error);

    let restored = dir.join("第一卷/第一章.md");
    assert!(restored.exists(), "文件没回到原相对路径");
    assert!(!archived_abs.exists(), "归档区里的文件应已搬走");
    assert_eq!(std::fs::read_to_string(&restored).unwrap(), "# 第一章\n\n正文一\n", "还原后的内容变了");
    assert!(h.app.docs.iter().any(|d| d.path.as_deref() == Some(restored.as_path())), "打开着的标签没从归档路径挪回原路径：{:?}", h.app.docs.iter().map(|d| d.path.clone()).collect::<Vec<_>>());
    assert!(h.app.docs.iter().all(|d| d.path.as_deref() != Some(archived_abs.as_path())), "标签还指着归档路径");
    assert_eq!(doc_text(&h.app.docs[h.app.active]), before_text, "标签内容被动过");

    // manifest 落盘：重开工程文档回到原处、不再是 archived、归档区里没有它
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.archived_docs().is_empty(), "归档区里不该还留着：{:?}", reopened.archived_docs());
    let node = reopened.node("第一卷/第一章.md").expect("重开工程看不到还原的文档");
    assert!(!node.meta.archived);
    assert_eq!(reopened.node(archived_rel.as_str()), None);
    assert!(reopened.docs().iter().any(|d| d == "第一卷/第一章.md"), "正文列表里应有它：{:?}", reopened.docs());

    // 提示：按钮叫「还原到原位置」，结果说「已还原到 …」
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已还原到") && t.contains("第一卷/第一章.md")), "还原成功应有提示：{ts:?}");

    // 侧栏：归档行没了，普通文档行回来了，并且被选中
    h.settle(4);
    assert!(h.app.sidebar.rows.iter().any(|r| r.key == "第一卷/第一章.md" && !r.archived), "还原后侧栏没出现普通文档行：{:?}", h.app.sidebar.rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>());
    assert!(h.app.sidebar.rows.iter().all(|r| r.key != archived_rel), "还原后归档行应消失");
    assert_eq!(h.app.sidebar.selected.as_deref(), Some("第一卷/第一章.md"));
    rm(&dir);
}

#[test]
fn archive_restore_conflict_keeps_both_and_explains_in_both_languages() {
    // 中文界面
    let (dir, mut project) = fixture("archconflict");
    let archived_rel = project.archive("封面.md").unwrap();
    project.save().unwrap();
    let archived_abs = dir.join(".lumen/archive/封面.md");
    std::fs::write(dir.join("封面.md"), "# 新的封面\n").unwrap();
    let archived_bytes = std::fs::read(&archived_abs).unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);

    let ok = h.app.restore_archived_row(&archived_rel);
    assert!(!ok, "目标冲突时不许覆盖");
    assert_eq!(std::fs::read_to_string(dir.join("封面.md")).unwrap(), "# 新的封面\n", "原位置的新文件被覆盖了");
    assert_eq!(std::fs::read(&archived_abs).unwrap(), archived_bytes, "归档区里的原稿被动了");
    let err = h.app.last_error.clone().expect("冲突要给原因");
    assert!(err.contains("已有文件") && err.contains("没有覆盖") && err.contains("封面.md") && err.contains("还原到原位置"), "冲突提示要说清原因、位置和下一步：{err}");
    assert!(h.app.project.as_ref().unwrap().archived_docs().contains(&archived_rel), "冲突后 manifest 不该动");
    assert!(h.app.toasts.is_empty(), "失败的还原不该弹成功提示");
    rm(&dir);

    // 英文界面 + ASCII 文件名：提示全英文
    let (dir, mut project) = fixture_ascii("archconflict-en");
    let archived_rel = project.archive("notes.md").unwrap();
    project.save().unwrap();
    let archived_abs = dir.join(&archived_rel);
    std::fs::write(dir.join("notes.md"), "new notes\n").unwrap();
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    let ok = h.app.restore_archived_row(&archived_rel);
    assert!(!ok);
    let err = h.app.last_error.clone().unwrap();
    assert!(err.contains("already exists") && err.contains("Nothing was overwritten") && err.contains("Restore to original location"), "英文冲突提示不对：{err}");
    assert!(!has_cjk(&err), "英文错误提示夹了中文：{err}");
    assert!(archived_abs.exists() && dir.join("notes.md").exists(), "冲突时两边都应原封不动");

    // 换名恢复回收站的英文提示 / 永久删除、清空的英文提示
    let (dir2, project2) = fixture_ascii("en-misc");
    let mut h2 = H::new(1280.0, 800.0);
    h2.app.lang = Lang::En;
    with_project(&mut h2, project2);
    assert!(actions::delete_row(&mut h2.app, "notes.md", 1.0));
    assert!(actions::delete_row(&mut h2.app, "draft.md", 1.0));
    let list = TrashStore::new(&dir2).list().unwrap();
    let n = list.iter().find(|e| e.original_path == "notes.md").unwrap().id.clone();
    let d = list.iter().find(|e| e.original_path == "draft.md").unwrap().id.clone();
    assert!(h2.app.trash_purge_entry(&n));
    assert!(h2.app.trash_empty_all());
    let ts = toasts(&h2);
    assert!(ts.iter().any(|t| t == "Deleted permanently: notes"), "英文永久删除提示：{ts:?}");
    assert!(ts.iter().any(|t| t == "Trash emptied (1 item)"), "英文清空提示：{ts:?}");
    assert!(ts.iter().all(|t| !has_cjk(t)), "英文提示夹了中文：{ts:?}");
    let _ = d;
    rm(&dir2);
}

#[test]
fn archive_restore_refuses_when_original_path_has_an_unsaved_tab() {
    let (dir, mut project) = fixture("archdirty");
    let archived_rel = project.archive("封面.md").unwrap();
    project.save().unwrap();
    let archived_abs = dir.join(".lumen/archive/封面.md");
    // 原位置被新文件占着，并且这个新文件开着一个脏标签
    let abs = dir.join("封面.md");
    std::fs::write(&abs, "# 新封面\n").unwrap();
    let mut doc = Document::from_path(abs.clone()).unwrap();
    doc.insert_text("未保存");
    assert!(doc.dirty);
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.docs.push(doc);
    h.app.active = h.app.docs.len() - 1;
    let before = doc_text(&h.app.docs[h.app.active]);
    let ok = h.app.restore_archived_row(&archived_rel);
    assert!(!ok, "原位置有未保存的标签时不该还原");
    let err = h.app.last_error.clone().expect("要给原因");
    assert!(err.contains("没保存") && err.contains("封面"), "原因应说清是哪个未保存的标签：{err}");
    assert!(archived_abs.exists(), "被拒绝的还原动了归档里的文件");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), "# 新封面\n", "被拒绝的还原动了磁盘上的文件");
    assert_eq!(doc_text(&h.app.docs[h.app.active]), before, "脏标签内容被动了");
    assert!(h.app.project.as_ref().unwrap().archived_docs().contains(&archived_rel));
    rm(&dir);
}
// ============================================================ 面板：可达、空态、条目录、点按钮

fn rects_filled_with(out: &FullOutput, area: Rect, color: egui::Color32) -> usize {
    fn walk(shape: &egui::Shape, area: Rect, color: egui::Color32, n: &mut usize) {
        match shape {
            egui::Shape::Rect(r) => {
                if r.fill == color && r.rect.intersects(area) {
                    *n += 1;
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, color, n);
                }
            }
            _ => {}
        }
    }
    let mut n = 0;
    for cs in &out.shapes {
        walk(&cs.shape, area, color, &mut n);
    }
    n
}

#[test]
fn trash_is_reachable_from_view_menu_and_command_palette() {
    let mut app = LumenApp::new_for_test();
    let view: Vec<String> = lumen_gui::ui::titlebar::menu_items(&app, 3)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(view.iter().any(|l| l == "回收站…"), "视图菜单缺回收站入口：{view:?}");
    app.lang = Lang::En;
    let en_view: Vec<String> = lumen_gui::ui::titlebar::menu_items(&app, 3)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(en_view.iter().any(|l| l == "Trash…"), "英文视图菜单缺入口：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = lumen_gui::ui::palette::all_items_for_test();
    let item = pal.iter().find(|(id, _, _)| *id == "view.trash").expect("命令面板缺 view.trash");
    assert_eq!(item.1, "回收站");
    assert_eq!(item.2, "Trash");
    assert!(!has_cjk(item.2), "命令面板英文名夹了中文");

    // 命令面板真执行：搜「回收站」→ Enter → 面板打开（没工程也能开，看到提示而不是崩）
    let mut h = H::new(1280.0, 800.0);
    h.app.palette_open = true;
    h.app.palette_query = "回收站".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.settle(3);
    assert!(h.app.trash_open, "命令面板执行「回收站」应打开面板");
    assert!(!h.app.palette_open, "执行后面板应收起");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站只在工程里可用"), "没工程时应给出提示：\n{pt}");
    assert!(!pt.contains("回收站是空的") && !pt.contains("随时恢复"), "没工程时不该显示空回收站的文案");
    assert!(h.app.trash_hits.restore.is_empty() && h.app.trash_hits.empty == Rect::NOTHING);
    // Esc 关
    h.tap(Key::Escape);
    assert!(!h.app.trash_open, "Esc 应关闭回收站面板");
    // 关掉后画面里不该再有面板
    let out = h.settle(3);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).is_none() || !texts_in(&out, h.app.trash_hits.panel).iter().any(|t| t == "回收站只在工程里可用"));

    // 英文命令面板：搜 Trash → Enter
    h.app.lang = Lang::En;
    h.app.palette_open = true;
    h.app.palette_query = "Trash".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.settle(3);
    assert!(h.app.trash_open, "英文命令面板执行 Trash 应打开面板");
    h.tap(Key::Escape);
    assert!(!h.app.trash_open);
}

#[test]
fn panel_shows_empty_and_no_project_copy_in_both_languages() {
    // ---- 中文 · 有工程 · 空回收站 ----
    let (dir, project) = fixture("panel");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.open_trash();
    let out = h.settle(4);
    let hit = h.app.trash_hits.clone();
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).expect("回收站 Area 没建出来");
    assert!(area.width() > 300.0 && area.height() > 80.0, "面板尺寸异常：{area:?}");
    assert!((area.width() - hit.panel.width()).abs() < 1.0, "hits.panel 应等于实际面板：{area:?} vs {:?}", hit.panel);
    assert!(Rect::from_min_size(Pos2::ZERO, h.size).contains_rect(hit.panel), "面板跑出窗口：{:?}", hit.panel);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站"), "面板缺标题：\n{pt}");
    assert!(pt.contains("回收站是空的"), "空回收站应显示空状态主句：\n{pt}");
    assert!(pt.contains("从侧栏删除的文档会先来到这里，可以随时恢复。"), "空状态应给下一步说明：\n{pt}");
    assert!(hit.restore.is_empty() && hit.purge.is_empty() && hit.restore_rename.is_empty(), "空回收站不该有条目按钮");
    assert!(hit.empty == Rect::NOTHING, "空回收站不该有「清空回收站」按钮");
    assert!(hit.close != Rect::NOTHING && hit.panel.contains_rect(hit.close), "缺关闭按钮：{:?}", hit.close);
    let _ = out;
    rm(&dir);

    // ---- 英文 · 有工程 · 空回收站 → 再看有条目时的英文标签 ----
    let (dir, project) = fixture_ascii("panel-en");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("Trash"), "英文面板缺标题：\n{pt}");
    assert!(pt.contains("Trash is empty"), "英文空状态主句缺失：\n{pt}");
    assert!(pt.contains("Docs you delete from the sidebar come here first, and you can restore them anytime."), "英文空状态说明缺失：\n{pt}");
    assert!(!has_cjk(&pt), "英文空面板夹了中文：\n{pt}");
    h.app.close_trash();
    h.settle(2);
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    for want in ["Trash", "1 item", "notes", "notes.md", "Restore", "Delete permanently", "Empty trash"] {
        assert!(pt.contains(want), "英文条目面板缺「{want}」：\n{pt}");
    }
    assert!(!pt.contains("恢复") && !pt.contains("永久删除") && !pt.contains("清空回收站"), "英文界面混入了中文按钮：\n{pt}");
    assert!(!has_cjk(&pt), "英文条目面板夹了中文：\n{pt}");
    let e = only_entry(&dir);
    assert!(h.app.trash_hits.restore_of(&e.id).is_some(), "英文界面也应有「Restore」按钮热区");
    h.app.close_trash();
    h.settle(2);
    rm(&dir);

    // ---- 中文 / 英文 · 没有工程 ----
    for (lang, head, hint) in [
        (Lang::Zh, "回收站只在工程里可用", "打开一个工程后，从侧栏删除的文档会先来到这里。"),
        (Lang::En, "Trash is only available in a project", "Open a project, and docs you delete from the sidebar will come here first."),
    ] {
        let mut h = H::new(1280.0, 800.0);
        h.app.lang = lang;
        h.app.project = None;
        h.app.sidebar_open = false;
        h.app.toolbar_open = false;
        h.app.open_trash();
        let out = h.settle(4);
        let pt = panel_text(&h, &out);
        assert!(pt.contains(head), "没工程提示缺主句（{lang:?}）：\n{pt}");
        assert!(pt.contains(hint), "没工程提示缺下一步（{lang:?}）：\n{pt}");
        if lang == Lang::En {
            assert!(!has_cjk(&pt), "英文没工程提示夹了中文：\n{pt}");
        }
        assert!(h.app.trash_hits.restore.is_empty() && h.app.trash_hits.empty == Rect::NOTHING);
        rm(&dir);
    }
    let _ = dir;
}

#[test]
fn panel_lists_an_entry_and_restore_button_works() {
    let (dir, project) = fixture("panelrestore");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let out = h.settle(4);
    let hit = h.app.trash_hits.clone();
    let pt = panel_text(&h, &out);
    let date = format_deleted_at(&e.deleted_at);
    let size = format_size(e.bytes);
    for want in ["回收站", "共 1 条", "第一章", "第一卷/第一章.md", "恢复", "永久删除", "清空回收站", date.as_str(), size.as_str()] {
        assert!(pt.contains(want), "面板里缺「{want}」：\n{pt}");
    }
    // 删除时间显示成 YYYY-MM-DD HH:MM（不是原始 RFC3339）
    assert_eq!(date.len(), 16, "日期格式应为 YYYY-MM-DD HH:MM：{date:?}");
    assert_eq!(&date[4..5], "-");
    assert_eq!(&date[7..8], "-");
    assert_eq!(&date[10..11], " ");
    assert_eq!(&date[13..14], ":");
    assert!(!pt.contains("T00:") && !pt.contains("Z\n"), "不该把 RFC3339 原样画出来：\n{pt}");

    // 按钮热区：都在面板内、互不重叠、命中高度 ≥ 24
    let restore = hit.restore_of(&e.id).expect("应有「恢复」按钮");
    let purge = hit.purge_of(&e.id).expect("应有「永久删除」按钮");
    assert!(hit.panel.contains_rect(restore) && hit.panel.contains_rect(purge), "按钮跑到面板外了：{restore:?} {purge:?} vs {:?}", hit.panel);
    assert!(restore.height() >= 24.0 - 0.01 && purge.height() >= 24.0 - 0.01, "命中高度不足 24：{restore:?} {purge:?}");
    assert!(!restore.intersects(purge), "「恢复」与「永久删除」热区重叠了");
    assert!(restore.left() < purge.left(), "「恢复」应在「永久删除」左边");
    assert!(hit.empty != Rect::NOTHING && hit.panel.contains_rect(hit.empty), "底栏应有「清空回收站」：{:?}", hit.empty);
    assert!(hit.rename_of(&e.id).is_none() && hit.cancel_of(&e.id).is_none(), "普通条目不该有换名 / 取消按钮");
    assert!(hit.close != Rect::NOTHING && hit.panel.contains_rect(hit.close));

    // 悬停「恢复」：整行用 theme::hover 令牌高亮（全篇唯一的高亮，克制、不分卡片）
    let before = rects_filled_with(&h.idle(), hit.panel, theme::hover());
    let out_h = h.hover_at(restore.center());
    let after = rects_filled_with(&out_h, hit.panel, theme::hover());
    assert!(after > before, "悬停按钮时整行应出现 hover 底色（before={before} after={after}）");

    // 点「恢复」：文件回原处、回收站空、面板还开着并变成空状态
    h.click_at(restore.center());
    h.settle(3);
    assert!(dir.join("第一卷/第一章.md").exists(), "点「恢复」后文件没回到原位置");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "恢复后回收站应为空");
    assert!(h.app.trash_open, "恢复后面板应还开着");
    assert!(h.app.trash_conflict.is_none() && h.app.trash_error.is_none() && h.app.last_error.is_none(), "{:?}", h.app.last_error);
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已恢复到") && t.contains("第一卷/第一章.md")), "恢复成功提示：{ts:?}");
    let out2 = h.settle(3);
    let pt2 = panel_text(&h, &out2);
    assert!(pt2.contains("回收站是空的"), "恢复完最后一条，面板应显示空状态：\n{pt2}");
    assert!(h.app.trash_hits.restore.is_empty() && h.app.trash_hits.purge.is_empty() && h.app.trash_hits.empty == Rect::NOTHING, "空状态不该还有条目 / 清空按钮");
    rm(&dir);
}

#[test]
fn panel_purge_is_two_step_and_cancel_keeps_the_entry() {
    let (dir, project) = fixture("panelpurge");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    let entry_dir = dir.join(".lumen/trash").join(&e.id);
    let payload = entry_dir.join("payload").join("封面.md");
    h.app.open_trash();
    h.settle(4);
    let purge = h.app.trash_hits.purge_of(&e.id).expect("应有「永久删除」按钮");

    // 第一次点：只把按钮变成问句，磁盘一个字节都不动
    h.click_at(purge.center());
    h.settle(2);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())), "第一次点「永久删除」应进入确认态");
    assert!(entry_dir.is_dir() && payload.exists(), "第一次点不该删任何东西");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1);
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("确认永久删除？"), "确认态应把按钮变成问句：\n{pt}");
    assert!(pt.contains("取消"), "确认态应有「取消」：\n{pt}");
    let hit = h.app.trash_hits.clone();
    let confirm_btn = hit.purge_of(&e.id).expect("确认态下「确认永久删除？」的矩形");
    let cancel_btn = hit.cancel_of(&e.id).expect("确认态下「取消」的矩形");
    assert!(!confirm_btn.intersects(cancel_btn), "确认与取消热区重叠了");
    assert!(hit.restore_of(&e.id).is_none(), "确认态下不再画「恢复」");
    assert!((confirm_btn.right() - purge.right()).abs() < 0.5, "确认按钮应落在原来「永久删除」的右缘上：{confirm_btn:?} vs {purge:?}");
    assert!(hit.panel.contains_rect(confirm_btn) && hit.panel.contains_rect(cancel_btn));
    assert!(confirm_btn.height() >= 24.0 - 0.01 && cancel_btn.height() >= 24.0 - 0.01);

    // 点「取消」：回到普通态，条目原封不动
    h.click_at(cancel_btn.center());
    h.settle(2);
    assert!(h.app.trash_confirm.is_none(), "取消后应退出确认态");
    assert!(entry_dir.is_dir() && payload.exists(), "取消后条目应原封不动");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("永久删除") && !pt.contains("确认永久删除？"), "取消后应回到普通态：\n{pt}");
    assert!(h.app.trash_hits.cancel_of(&e.id).is_none());

    // 再来一次：点「永久删除」→ 点「确认永久删除？」→ 才真的删
    let purge = h.app.trash_hits.purge_of(&e.id).expect("普通态的「永久删除」");
    h.click_at(purge.center());
    h.settle(2);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())));
    assert!(entry_dir.is_dir(), "第二次点「永久删除」也只是进确认态");
    let confirm_btn = h.app.trash_hits.purge_of(&e.id).expect("确认按钮");
    h.click_at(confirm_btn.center());
    h.settle(3);
    assert!(!entry_dir.exists(), "确认后条目目录（含原件）应被永久删除");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    assert!(h.app.trash_confirm.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已永久删除") && t.contains("封面")), "永久删除提示：{ts:?}");
    let out = h.settle(3);
    assert!(panel_text(&h, &out).contains("回收站是空的"), "删完最后一条应显示空状态");
    rm(&dir);
}

#[test]
fn panel_empty_trash_is_two_step_and_cancel_keeps_entries() {
    let (dir, project) = fixture("panelneed");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("共 2 条"), "副标题应显示条目数：\n{pt}");
    let empty = h.app.trash_hits.empty;
    assert!(empty != Rect::NOTHING, "有条目时底栏应有「清空回收站」");
    assert!(h.app.trash_hits.panel.contains_rect(empty));

    // 第一次点：只问，不清
    h.click_at(empty.center());
    h.settle(3);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Empty));
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 2, "第一次点「清空回收站」不该清空");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("确认清空回收站？") && pt.contains("取消"), "清空的确认态应显示问句与取消：\n{pt}");
    let hit = h.app.trash_hits.clone();
    assert!(hit.empty == Rect::NOTHING, "确认态下普通的「清空回收站」按钮不该还在");
    let confirm = hit.empty_confirm;
    let cancel = hit.empty_cancel;
    assert!(confirm != Rect::NOTHING && cancel != Rect::NOTHING, "确认态应画出确认与取消两个按钮");
    assert!(hit.panel.contains_rect(confirm) && hit.panel.contains_rect(cancel));
    assert!((confirm.right() - empty.right()).abs() < 0.5, "确认按钮应落在原来「清空回收站」的右缘：{confirm:?} vs {empty:?}");
    assert!(confirm.height() >= 24.0 - 0.01 && cancel.height() >= 24.0 - 0.01);

    // 取消：两个条目都还在
    h.click_at(cancel.center());
    h.settle(3);
    assert!(h.app.trash_confirm.is_none());
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 2, "点了取消却清空了回收站");
    assert!(h.app.trash_hits.empty != Rect::NOTHING, "取消后应回到普通态");
    assert!(h.app.trash_hits.empty_confirm == Rect::NOTHING && h.app.trash_hits.empty_cancel == Rect::NOTHING);

    // 再来一次并确认：清空，面板回到空状态、底栏按钮消失
    let empty = h.app.trash_hits.empty;
    h.click_at(empty.center());
    h.settle(3);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Empty));
    let confirm = h.app.trash_hits.empty_confirm;
    assert!(confirm != Rect::NOTHING);
    h.click_at(confirm.center());
    h.settle(4);
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "确认后应清空回收站");
    assert!(h.app.trash_confirm.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("回收站已清空") && t.contains("2 条")), "清空提示应带条数：{ts:?}");
    let out = h.settle(3);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站是空的"), "清空后应显示空状态：\n{pt}");
    assert!(h.app.trash_hits.empty == Rect::NOTHING && h.app.trash_hits.empty_confirm == Rect::NOTHING, "空时底栏不该再画清空按钮");
    rm(&dir);
}

#[test]
fn panel_conflict_swaps_restore_for_restore_with_a_new_name() {
    let (dir, project) = fixture("panelconflict");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    let abs = dir.join("第一卷/第一章.md");
    let orig = std::fs::read_to_string(&abs).unwrap();
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    let new_text = "# 新第一章\n\n后来写的。\n";
    std::fs::write(&abs, new_text).unwrap();

    h.app.open_trash();
    h.settle(4);
    let restore = h.app.trash_hits.restore_of(&e.id).expect("应有「恢复」");
    h.click_at(restore.center());
    h.settle(3);
    // 没覆盖、条目还在、冲突记下了、原因就地显示
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text, "点「恢复」不该覆盖原位置的新文件");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "冲突后条目应还在");
    assert_eq!(h.app.trash_conflict.as_deref(), Some(e.id.as_str()), "应记下冲突条目");
    assert!(h.app.last_error.is_none(), "错误已转成提示 / 面板红字，不该还挂在 last_error：{:?}", h.app.last_error);
    let terr = h.app.trash_error.clone().expect("面板内应有错误说明");
    assert!(terr.contains("没有覆盖") && terr.contains("换个名字恢复"), "面板错误要讲清原因与下一步：{terr}");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("换个名字恢复"), "冲突后应给出「换个名字恢复」：\n{pt}");
    assert!(pt.contains(terr.as_str()), "面板里应就地画出错误原因：\n{pt}");
    let hit = h.app.trash_hits.clone();
    assert!(hit.restore_of(&e.id).is_none(), "冲突后「恢复」应换成「换个名字恢复」");
    let rename = hit.rename_of(&e.id).expect("应有「换个名字恢复」按钮");
    assert!(hit.panel.contains_rect(rename), "换名按钮跑出面板：{rename:?}");
    assert!(hit.purge_of(&e.id).is_some(), "「永久删除」应还在");
    assert!(hit.cancel_of(&e.id).is_none());

    // 点「换个名字恢复」：生成 第一章-2.md，原冲突文件不动
    h.click_at(rename.center());
    h.settle(4);
    let renamed = dir.join("第一卷/第一章-2.md");
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), orig, "换名恢复的内容不对");
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text, "原冲突文件被动了");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    assert!(h.app.trash_conflict.is_none() && h.app.trash_error.is_none() && h.app.last_error.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已换名恢复到") && t.contains("第一卷/第一章-2.md")), "换名恢复提示：{ts:?}");
    let out = h.settle(3);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站是空的"), "恢复完面板应回到空状态：\n{pt}");
    assert!(!pt.contains("换个名字恢复"), "空状态不该还挂着换名按钮：\n{pt}");
    rm(&dir);
}

#[test]
fn panel_shows_a_damaged_entry_problem_and_offers_only_permanent_delete() {
    let (dir, project) = fixture("damaged");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    // 弄坏 meta.json：存储层把它降级成 Damaged（文件副本不丢、不自动猜路径恢复）
    std::fs::write(dir.join(".lumen/trash").join(&e.id).join("meta.json"), "{ not json").unwrap();
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1);
    let d = list[0].clone();
    assert_eq!(d.state, TrashState::Damaged, "夹具应造出 Damaged 条目：{d:?}");
    assert!(d.problem.is_some());
    assert!(!can_restore(&d));

    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    let hit = h.app.trash_hits.clone();
    assert!(hit.restore_of(&d.id).is_none(), "Damaged 条目不该画「恢复」按钮");
    assert!(hit.rename_of(&d.id).is_none(), "Damaged 条目也不该有换名恢复");
    assert!(hit.purge_of(&d.id).is_some(), "Damaged 条目仍可永久删除");
    assert!(pt.contains("共 1 条"));
    assert!(pt.contains("永久删除"), "Damaged 条目应还画着「永久删除」：\n{pt}");
    let note = state_note(&d, true).expect("Damaged 条目应有说明");
    assert!(pt.contains(note.trim()), "应显示存储层给的 problem 文案：\nwant: {note}\ngot:\n{pt}");
    // 文件副本还在（没有被顺手删掉）
    assert!(dir.join(".lumen/trash").join(&d.id).join("payload").is_dir());

    // 绕过按钮直接调 App 层也被拒绝，并说明为什么
    let ok = h.app.trash_restore_entry(&d.id, false);
    assert!(!ok, "Damaged 条目直接调恢复也应被拒绝");
    let err = h.app.last_error.clone().expect("要给出拒绝原因");
    assert!(err.contains("不能恢复"), "{err}");
    assert!(h.app.trash_error.is_some(), "面板内也应显示原因");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "被拒绝的恢复不该动条目");

    rm(&dir);

    // 英文界面 + ASCII 文件名：说明改成英文，不把中文的 problem 混进英文面板
    let (dir, project) = fixture_ascii("damaged-en");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    let e = only_entry(&dir);
    std::fs::write(dir.join(".lumen/trash").join(&e.id).join("meta.json"), "{ not json").unwrap();
    let d = TrashStore::new(&dir).list().unwrap().remove(0);
    assert_eq!(d.state, TrashState::Damaged);
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    let note_en = state_note(&d, false).expect("Damaged 英文说明");
    assert!(pt.contains(note_en.trim()), "英文界面应显示英文说明：\nwant: {note_en}\ngot:\n{pt}");
    assert!(pt.contains("Delete permanently") && pt.contains("1 item"), "英文 Damaged 面板缺英文按钮 / 条数：\n{pt}");
    assert!(!has_cjk(&pt), "英文 Damaged 面板夹了中文：\n{pt}");
    assert!(!pt.contains("恢复") && !pt.contains("永久删除"), "英文界面不该出现中文按钮：\n{pt}");
    assert!(h.app.trash_hits.restore_of(&d.id).is_none() && h.app.trash_hits.purge_of(&d.id).is_some());
    rm(&dir);
}

#[test]
fn panel_closes_on_close_button_outside_click_and_escape_without_leaking_input() {
    let (dir, project) = fixture("panelclose");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    h.settle(4);
    let panel = h.app.trash_hits.panel;

    // 点面板里的空白处（底栏左侧的合计文字附近）：不关
    let inside = Pos2::new(panel.left() + 34.0, panel.bottom() - 24.0);
    assert!(panel.contains(inside));
    h.click_at(inside);
    h.settle(1);
    assert!(h.app.trash_open, "点面板内部不该关闭回收站");

    // 点面板外（编辑区）：关闭回收站，且这一下不穿透到正文（光标不动）
    let cur = h.app.doc().cursor;
    let outside = Pos2::new((panel.right() + 40.0).min(h.size.x - 20.0), 420.0);
    assert!(!panel.contains(outside), "测试点应在面板外：{outside:?} vs {panel:?}");
    h.click_at(outside);
    assert!(!h.app.trash_open, "点面板外的遮罩应关闭回收站");
    assert_eq!(h.app.doc().cursor, cur, "关面板的这一下不该点穿到正文把光标挪走");
    let out = h.settle(3);
    assert!(!panel_text(&h, &out).contains("清空回收站"), "关掉后面板不该还在画");

    // × 关闭
    h.app.open_trash();
    h.settle(4);
    let close = h.app.trash_hits.close;
    assert!(close != Rect::NOTHING && h.app.trash_hits.panel.contains_rect(close));
    h.click_at(close.center());
    assert!(!h.app.trash_open, "点 × 应关闭回收站");
    h.settle(2);

    // Esc 关闭，并作废尚未确认的永久删除
    h.app.open_trash();
    h.settle(4);
    let purge = h.app.trash_hits.purge_of(&e.id).expect("「永久删除」按钮");
    h.click_at(purge.center());
    h.settle(2);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())), "夹具应进入确认态");
    h.tap(Key::Escape);
    assert!(!h.app.trash_open, "Esc 应关闭回收站");
    assert!(h.app.trash_confirm.is_none(), "关掉面板时未确认的永久删除应作废");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "Esc 关面板不该删掉条目");
    h.settle(2);
    assert!(h.app.toasts.iter().all(|t| !t.text.contains("已永久删除")), "取消掉的永久删除不该弹成功提示：{:?}", toasts(&h));
    rm(&dir);
}

// ============================================================ 纯函数：时间 / 大小 / 文案 / 状态

fn fake_entry(state: TrashState, problem: Option<&str>) -> TrashEntry {
    TrashEntry {
        id: "20261215-070000-abcd".to_string(),
        original_path: "notes.md".to_string(),
        title: "notes".to_string(),
        deleted_at: "2026-12-15T07:05:31Z".to_string(),
        bytes: 2048,
        reason: None,
        kind: TrashKind::Doc,
        state,
        problem: problem.map(str::to_string),
    }
}

#[test]
fn pure_formatters_and_copy() {
    // 删除时间：UTC RFC3339 → 本地（UTC+8）YYYY-MM-DD HH:MM
    assert_eq!(format_deleted_at("2026-12-15T07:05:31Z"), "2026-12-15 15:05");
    assert_eq!(format_deleted_at("2026-12-31T20:30:00Z"), "2027-01-01 04:30", "跨日要进位");
    assert_eq!(format_deleted_at(""), "—", "没有时间就画破折号，不编");
    assert_eq!(format_deleted_at("2026-12-15T07:05:31+00:00"), "2026-12-15 15:05");
    assert_eq!(format_deleted_at("not-a-date"), "not-a-date");

    // 大小：B / KB / MB 一位小数
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(1023), "1023 B");
    assert_eq!(format_size(1024), "1.0 KB");
    assert_eq!(format_size(2048), "2.0 KB");
    assert_eq!(format_size(1024 * 1024), "1.0 MB");
    assert_eq!(format_size(1024 * 1024 * 3 / 2), "1.5 MB");

    // 条目数
    assert_eq!(count_text(0, true), "共 0 条");
    assert_eq!(count_text(1, true), "共 1 条");
    assert_eq!(count_text(1, false), "1 item");
    assert_eq!(count_text(3, false), "3 items");

    // 空态 / 没工程：中英各一套，英文不夹中文，句子都有下一步
    for (zh, en) in [empty_copy(true), empty_copy(false), no_project_copy(true), no_project_copy(false)] {
        assert!(!zh.is_empty() && !zh.contains("  "));
        assert!(!en.is_empty() && !en.contains("  "));
    }
    assert_eq!(empty_copy(true), ("回收站是空的", "从侧栏删除的文档会先来到这里，可以随时恢复。"));
    for (en_main, en_hint) in [empty_copy(false), no_project_copy(false)] {
        assert!(!has_cjk(en_main) && !has_cjk(en_hint), "英文文案夹了中文：{en_main} / {en_hint}");
    }
    assert_eq!(trash::title_text(true), "回收站");
    assert_eq!(trash::title_text(false), "Trash");

    // 能不能恢复：只有 Ready 且没有 problem 的条目
    assert!(can_restore(&fake_entry(TrashState::Ready, None)));
    assert!(!can_restore(&fake_entry(TrashState::Pending, Some("删除未完成：原件仍在原位置"))));
    assert!(!can_restore(&fake_entry(TrashState::Damaged, Some("坏"))));
    assert!(!can_restore(&fake_entry(TrashState::Ready, Some("回收站里的文件副本不见了"))), "Ready 但副本不见了也不能恢复");
    assert!(state_note(&fake_entry(TrashState::Ready, None), true).is_none());

    // 不能恢复时把 problem 说清楚，且英文不夹中文
    let pending = fake_entry(TrashState::Pending, Some("删除未完成：原件仍在原位置"));
    let note = state_note(&pending, true).unwrap();
    assert!(note.contains("删除未完成：原件仍在原位置") && note.contains("永久删除"), "{note}");
    let note_en = state_note(&pending, false).unwrap();
    assert!(!has_cjk(&note_en) && note_en.contains("original"), "{note_en}");
    let damaged = fake_entry(TrashState::Damaged, Some("meta.json 解析失败（内容损坏或被截断）"));
    let note = state_note(&damaged, true).unwrap();
    assert!(note.contains("meta.json 解析失败"), "{note}");
    let note_en = state_note(&damaged, false).unwrap();
    assert!(!has_cjk(&note_en) && note_en.contains("damaged"), "{note_en}");
    let missing_copy = fake_entry(TrashState::Ready, Some("回收站里的文件副本不见了"));
    assert!(state_note(&missing_copy, true).unwrap().contains("文件副本不见了"));
    let note_en = state_note(&missing_copy, false).unwrap();
    assert!(!has_cjk(&note_en) && note_en.contains("missing"), "{note_en}");
}

// ============================================================ 无障碍：面板里的按钮 / 行都有可读的名字

#[test]
fn trash_panel_controls_have_accessible_names() {
    let (dir, project) = fixture("a11y");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    h.app.open_trash();
    h.settle(4);
    h.ctx.enable_accesskit();
    h.idle();
    let out = h.idle();
    let upd = out.platform_output.accesskit_update.clone().expect("accesskit 没生成树");
    let nodes: Vec<(String, String)> = upd
        .nodes
        .iter()
        .map(|(_, n)| (format!("{:?}", n.role()), n.name().unwrap_or_default().to_string()))
        .collect();
    let has = |needle: &str| nodes.iter().any(|(_, n)| n.contains(needle));
    for want in ["关闭回收站", "恢复：封面", "永久删除：封面", "清空回收站"] {
        assert!(has(want), "a11y 树里找不到「{want}」：{nodes:?}");
    }
    assert!(nodes.iter().any(|(r, n)| r == "Dialog" && n == "回收站"), "面板应登记成有名字的 Dialog：{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r == "ListItem" && n.contains("封面") && n.contains("封面.md")), "每条记录应是有名字的 ListItem（含标题、原路径、时间、大小）：{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r == "Button" && n.starts_with("恢复")), "恢复应是 Button 角色：{nodes:?}");
    assert!(nodes.iter().any(|(r, n)| r == "Button" && n.starts_with("永久删除")), "永久删除应是 Button 角色：{nodes:?}");

    // 确认态：同一个位置的按钮，名字变成问句（读屏器也能听出「再点一次才删」）
    let id = only_entry(&dir).id;
    h.app.trash_confirm = Some(TrashConfirm::Purge(id));
    let mut got = None;
    for _ in 0..3 {
        let out = h.idle();
        if let Some(u) = out.platform_output.accesskit_update.clone() {
            got = Some(u);
        }
    }
    let upd = got.expect("确认态 accesskit 树");
    let names: Vec<String> = upd.nodes.iter().filter_map(|(_, n)| n.name().map(|s| s.to_string())).collect();
    assert!(names.iter().any(|n| n.contains("确认永久删除？")), "确认态的可访问名字应是问句：{names:?}");
    assert!(names.iter().any(|n| n.starts_with("取消")), "确认态应有「取消」按钮：{names:?}");
    assert!(!names.iter().any(|n| n.starts_with("恢复：")), "确认态不该还有「恢复」：{names:?}");
    rm(&dir);
}
// ============================================================ 侧栏「文件」视图里的底栏删除：确认卡片也说移到回收站

#[test]
fn files_view_delete_confirm_says_trash_and_confirm_moves_it_there() {
    let (dir, project) = fixture("confirmtrash");
    let mut h = H::new(1280.0, 800.0);
    h.app.project = Some(project);
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.selected = Some("封面.md".to_string());
    h.app.sidebar.invalidate();
    for _ in 0..120 {
        h.idle();
        if h.app.sidebar.footer_hits.get("delete").is_some() && h.app.sidebar.rows.iter().any(|r| r.key == "封面.md") {
            break;
        }
    }
    let del = h.app.sidebar.footer_hits.get("delete").expect("文件模式底栏要有删除按钮");
    h.click_at(del.center());
    let confirm = h.app.sidebar.confirm.clone().expect("删除要先弹确认卡片");
    assert_eq!(confirm.kind, actions::ConfirmKind::DeleteRow("封面.md".to_string()));
    assert!(confirm.title.contains("回收站"), "开着工程时确认卡片应说移到回收站：{:?}", confirm.title);
    assert!(confirm.body.contains("回收站") && confirm.body.contains("恢复"), "确认卡片要说明去哪、能不能恢复：{:?}", confirm.body);
    assert!(!confirm.body.contains("找不回来"), "进了回收站能恢复，不该再说「找不回来」：{:?}", confirm.body);
    // 取消：文件和回收站都不动
    let hits = h.app.sidebar.confirm_hits.expect("确认卡片没画出来");
    h.click_at(hits.cancel.center());
    h.idle();
    assert!(dir.join("封面.md").exists(), "点了取消却动了文件");
    assert!(h.app.sidebar.confirm.is_none());
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    // 再来一次并确认：进回收站
    h.click_at(del.center());
    h.idle();
    let hits = h.app.sidebar.confirm_hits.expect("确认卡片没画出来");
    h.click_at(hits.ok.center());
    h.settle(3);
    assert!(!dir.join("封面.md").exists(), "确认后原位置不该还有它");
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 1, "确认后应进回收站");
    assert_eq!(list[0].original_path, "封面.md");
    assert!(sidebar_toast(&h).contains("回收站"), "成功提示应说移到回收站：{:?}", sidebar_toast(&h));
    rm(&dir);
}
// ============================================================ 条目多的时候：面板限高、内部滚动

#[test]
fn panel_caps_its_height_and_scrolls_when_the_trash_is_full() {
    let dir = tmpdir("many");
    for i in 0..24 {
        std::fs::write(dir.join(format!("稿{:02}.md", i + 1)), format!("# 稿{}\n\n正文\n", i + 1)).unwrap();
    }
    let mut project = Project::create(&dir, "F-24 many").unwrap();
    project.rescan().unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    for i in 0..24 {
        let rel = format!("稿{:02}.md", i + 1);
        assert!(actions::delete_row(&mut h.app, &rel, 1.0 + i as f64), "删除 {rel} 失败：{:?}", h.app.last_error);
    }
    let list = TrashStore::new(&dir).list().unwrap();
    assert_eq!(list.len(), 24);
    h.app.open_trash();
    let out = h.settle(5);
    let hit = h.app.trash_hits.clone();
    let pt = panel_text(&h, &out);
    assert!(pt.contains("共 24 条"), "副标题应显示 24 条：\n{pt}");
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).expect("回收站 Area 没建出来");
    assert!((area.width() - hit.panel.width()).abs() < 1.0);
    // 顶部 = max(12, 800*0.08)=56，底下留 14：面板不许超过这个高度，也不能把底栏挤出窗口
    assert!(area.height() <= 800.0 - 56.0 - 14.0 + 1.0, "条目多时面板应被限高并内部滚动，实际高度 {} > {}", area.height(), 800.0 - 56.0 - 14.0);
    assert!(area.height() >= 300.0, "面板不该被压扁：{area:?}");
    assert!(hit.empty != Rect::NOTHING && area.contains_rect(hit.empty), "底栏「清空回收站」应一直可见：{:?} vs {area:?}", hit.empty);
    assert!(hit.close != Rect::NOTHING && area.contains_rect(hit.close), "关闭按钮应一直可见");
    // 24 条不可能一屏放下：最下面那条一开始在可视区之外
    let bottom0 = hit.purge.iter().map(|(_, r)| r.bottom()).fold(0.0_f32, f32::max);
    assert!(bottom0 > area.bottom(), "夹具应多到需要滚动（最底按钮 {} 应在面板底 {} 之下）", bottom0, area.bottom());
    let first_id = list[0].id.clone();
    let top0 = hit.purge_of(&first_id).expect("最新一条的按钮").top();
    assert!(area.contains_rect(hit.purge_of(&first_id).unwrap()), "最新一条应在一打开就看得见的位置");

    // 在列表上滚轮往下：内容上移，能看到更下面的条目
    let center = Pos2::new(area.center().x, area.top() + 220.0);
    h.frame(vec![Event::PointerMoved(center)]);
    let mut out = h.idle();
    for _ in 0..12 {
        out = h.frame(vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: Vec2::new(0.0, -4.0), modifiers: Modifiers::NONE }]);
    }
    let hit2 = h.app.trash_hits.clone();
    let top1 = hit2.purge_of(&first_id).expect("滚动后最新一条仍在列表里").top();
    assert!(top1 < top0 - 20.0, "滚轮应让列表内容上移（top {top0} → {top1}）；输出里文字条数 {}", texts_in(&out, area).len());
    let bottom1 = hit2.purge.iter().map(|(_, r)| r.bottom()).fold(0.0_f32, f32::max);
    assert!(bottom1 < bottom0 - 20.0, "滚动后底部内容应整体上移：{bottom0} → {bottom1}");
    // 滚到底之后，列表最后一条的按钮落在面板可视范围里（能点到）
    for _ in 0..40 {
        h.frame(vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: Vec2::new(0.0, -8.0), modifiers: Modifiers::NONE }]);
    }
    let hit3 = h.app.trash_hits.clone();
    let last_id = list.last().unwrap().id.clone();
    let last_btn = hit3.purge_of(&last_id).expect("最后一条的按钮");
    assert!(hit3.panel.contains_rect(last_btn), "滚到底后最后一条应可见、可点：{last_btn:?} vs {:?}", hit3.panel);
    // 底栏始终固定（不随列表滚动）
    assert_eq!(hit3.empty, hit.empty, "滚动列表时底栏不该跟着动");
    rm(&dir);
}
// ============================================================ 小窗口（640×420）：面板完整落在窗口里，按钮不被挤出去

#[test]
fn panel_fits_a_small_window_including_a_wrapped_english_conflict() {
    // 中文 · 640×420 · 普通条目
    let (dir, project) = fixture("small");
    let mut h = H::new(640.0, 420.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let out = h.settle(4);
    let hit = h.app.trash_hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel), "640×420 下面板跑出窗口：{:?}", hit.panel);
    assert!(hit.panel.width() > 300.0 && hit.panel.height() > 80.0);
    let pt = panel_text(&h, &out);
    for want in ["回收站", "第一章", "恢复", "永久删除", "清空回收站"] {
        assert!(pt.contains(want), "小窗口面板里缺「{want}」：\n{pt}");
    }
    for (name, r) in [("恢复", hit.restore_of(&e.id)), ("永久删除", hit.purge_of(&e.id)), ("清空回收站", Some(hit.empty))] {
        let r = r.unwrap_or_else(|| panic!("小窗口里找不到「{name}」按钮"));
        assert!(hit.panel.contains_rect(r), "小窗口里「{name}」被挤出了面板：{r:?} vs {:?}", hit.panel);
        assert!(screen.contains_rect(r), "小窗口里「{name}」跑出窗口：{r:?}");
    }
    rm(&dir);

    // 英文 · 640×420 · 撞名冲突（长句要折行）：面板仍不超出窗口，换名按钮可点
    let (dir, project) = fixture_ascii("small-en");
    let mut h = H::new(640.0, 420.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    // 窄窗里侧栏会被面板盖住一部分：英文「不夹中文」只查面板这块 + ASCII 文档，先收起 chrome
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    let id = only_entry(&dir).id;
    std::fs::write(dir.join("notes.md"), "new notes\n").unwrap();
    h.app.open_trash();
    h.settle(4);
    h.app.trash_restore_entry(&id, false);
    h.settle(2);
    let out = h.idle();
    let hit = h.app.trash_hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel), "640×420 英文冲突态面板跑出窗口：{:?}", hit.panel);
    let pt = panel_text(&h, &out);
    for want in ["Trash", "Restore with a new name", "Delete permanently", "Empty trash", "Nothing was overwritten"] {
        assert!(pt.contains(want), "小窗口英文冲突面板缺「{want}」：\n{pt}");
    }
    let rename = hit.rename_of(&id).expect("应有「Restore with a new name」");
    let purge = hit.purge_of(&id).expect("应有「Delete permanently」");
    assert!(hit.panel.contains_rect(rename), "窄窗里换名按钮被挤出去了：{rename:?} vs {:?}", hit.panel);
    assert!(hit.panel.contains_rect(purge), "窄窗里永久删除按钮被挤出去了：{purge:?} vs {:?}", hit.panel);
    assert!(!rename.intersects(purge), "窄窗里两个按钮重叠了：{rename:?} {purge:?}");
    assert!(!has_cjk(&pt), "英文冲突面板夹了中文：\n{pt}");
    // 窗口只有 420 高：错误条折行后也要保证按钮仍然点得到
    h.click_at(rename.center());
    h.settle(4);
    assert!(dir.join("notes-2.md").exists(), "窄窗里点「Restore with a new name」应恢复成功：{:?}", h.app.last_error);
    assert_eq!(std::fs::read_to_string(dir.join("notes.md")).unwrap(), "new notes\n");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    rm(&dir);
}
// ============================================================ P2 墨色 kit：回收站旧浮层迁移验收（2026-12-15）

fn kit_trash_rects(out: &FullOutput) -> Vec<(Rect, egui::Color32)> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) => acc.push((r.rect, r.fill)),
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

/// 回收站：
/// - × → kit 图标幽灵：hover 中性墨 7%（旧 theme::hover），尺寸仍 24×24；
/// - 行内文字按钮（恢复/取消）→ kit Ghost 状态层：hover mix(surface,ink,7%)、pressed 13%；行本身的 theme::hover 高亮保留（旧断言不动）；
/// - 「清空回收站」危险声部保持 alert 朱批；悬停/按下时按钮自身的 kit 中性底 + 行/页脚几何不变。
#[test]
fn kit_states_drive_trash_close_restore_and_footer_buttons() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let out = h.settle(4);
    let surface = theme::surface();
    let ink = theme::ink();
    let has = |out: &FullOutput, rect: Rect, fill: egui::Color32| kit_trash_rects(out).iter().any(|(r, c)| *r == rect && *c == fill);

    let restore = h.app.trash_hits.restore_of(&e.id).expect("恢复按钮热区");
    let purge = h.app.trash_hits.purge_of(&e.id).expect("永久删除按钮热区");
    let empty = h.app.trash_hits.empty;
    let close = h.app.trash_hits.close;
    assert!(empty != Rect::NOTHING && close.width() >= 24.0, "底栏与关闭热区应已画出");
    // 静止：恢复按钮无底（幽灵）
    assert!(!kit_trash_rects(&out).iter().any(|(r, _)| *r == restore), "恢复按钮静止不画底（仍是行内文字动作）");

    // × hover：所在 surface 中性墨 7%（不再是 theme::hover 的 paper→ink 10%）
    let out_c = h.hover_at(close.center());
    assert!(has(&out_c, close, theme::mix(surface, ink, 0.07)), "× hover = mix(surface, ink, 7%)");
    assert_eq!(h.app.trash_hits.close, close, "× hover 不改热区 rect");

    // 悬停「恢复」：按钮自身出现 kit 中性底 7%；整行仍有 theme::hover 高亮（旧验收点保持）
    let out_r = h.hover_at(restore.center());
    assert!(has(&out_r, restore, theme::mix(surface, ink, 0.07)), "恢复 hover = mix(surface, ink, 7%)");
    assert!(!kit_trash_rects(&out_r).iter().any(|(r, c)| *r == restore && *c == theme::hover()), "按钮自身不再是旧 theme::hover");
    assert!(rects_filled_with(&out_r, h.app.trash_hits.panel, theme::hover()) > 0, "整行仍应按旧行为亮起 theme::hover");
    assert_eq!(h.app.trash_hits.restore_of(&e.id), Some(restore), "hover 不改恢复热区");
    assert_eq!(h.app.trash_hits.purge_of(&e.id), Some(purge), "hover 不改相邻按钮几何");

    // 危险动作「清空回收站」：悬停仍以 alert 朱批加下划线（不靠底色）；按下时按钮自身是 kit 中性 pressed 13%，抬起后两段式进入确认。
    let _ = h.hover_at(empty.center());
    let down = Event::PointerButton { pos: empty.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out_p = h.frame(vec![down]);
    assert!(has(&out_p, empty, theme::mix(surface, ink, 0.13)), "危险文字按钮按下时应有 kit pressed 中性底 13%");
    let up = Event::PointerButton { pos: empty.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(3);
    let cancel = h.app.trash_hits.empty_cancel;
    let confirm = h.app.trash_hits.empty_confirm;
    assert!(cancel != Rect::NOTHING && confirm != Rect::NOTHING, "确认态应有取消与确认清空按钮：{cancel:?} {confirm:?}");
    assert_eq!(h.app.trash_hits.close, close, "进入确认态后 × 热区不变");
    // 取消是普通语气：hover 中性 7%，pressed 13%，抬起后回到非确认态
    let out_ch = h.hover_at(cancel.center());
    assert!(has(&out_ch, cancel, theme::mix(surface, ink, 0.07)), "确认态取消 hover = mix(surface, ink, 7%)");
    let down = Event::PointerButton { pos: cancel.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out_cp = h.frame(vec![down]);
    assert!(has(&out_cp, cancel, theme::mix(surface, ink, 0.13)), "取消 pressed = mix(surface, ink, 13%)");
    let up = Event::PointerButton { pos: cancel.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(3);
    assert!(h.app.trash_hits.empty_confirm == Rect::NOTHING && h.app.trash_hits.empty != Rect::NOTHING, "取消后应回到普通态");
    // 确认按钮是危险强调声部：armed 时以 alert 文字 + 更粗的 alert 下划线示意（不是新的彩色实心块）。
    assert!(confirm.width() > 0.0, "确认按钮热区存在");
    assert_eq!(h.app.trash_hits.restore_of(&e.id), Some(restore), "整段交互后条目按钮几何不变");
    let _ = std::fs::remove_dir_all(&dir);
}