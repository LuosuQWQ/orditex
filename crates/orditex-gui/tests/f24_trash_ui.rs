//! F-24 GUI 验收：回收站 + 归档还原（无头驱动 `OrditexApp::ui`）。
//!
//! 真造工程、真走存储层（`TrashStore` / `Project::move_to_trash` / `restore_archived`），
//! 再用合成事件点面板上的按钮：删除进回收站 → 恢复 / 换名恢复 / 永久删除 / 清空，
//! 归档行右键还原，中英两套文案，以及两段式确认的一次点击不落盘。

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, KeyOwner, OrditexApp, ModalLayer};
use orditex_gui::i18n::Lang;
use orditex_gui::sidebar::actions::{self, MenuAction};
use orditex_gui::sidebar::{Mode, Row, RowKind};
use orditex_gui::theme;
use orditex_gui::ui::trash::{
    self, can_restore, count_text, empty_copy, format_deleted_at, format_size, no_project_copy,
    state_note, TrashConfirm,
};
use orditex_store::{Project, TrashEntry, TrashKind, TrashState, TrashStore};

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
    let dir = std::env::temp_dir().join(format!("orditex-f24ui-{tag}-{stamp}-{n}"));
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
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new(w: f32, h: f32) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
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
fn file_mode_delete_without_project_uses_system_recycle_bin_not_dot_orditex() {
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
    assert!(!dir.join("随手记.md").exists(), "文件模式应普通删除文件");
    assert!(dir.join("留着.md").exists(), "删错了文件");
    assert!(!dir.join(".orditex").exists(), "文件模式不该造出 .orditex/trash 或回收站目录");
    assert!(h.app.deleted_file_undo.is_some(), "应保留应用内撤销缓冲");
    let ts = sidebar_toast(&h);
    assert!(ts.contains("已删除") && ts.contains("Ctrl+Z"), "文件模式成功文案应提示可撤销：{ts}");
    rm(&dir);
}

#[test]
fn files_view_with_project_open_cannot_bypass_project_delete_protection() {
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
    assert!(!ok, "PROJ-M03：工程打开时 Files 页不能绕过工程保护直接删除受管稿");
    assert!(dir.join("封面.md").is_file(), "受管原稿必须仍在磁盘");
    assert!(h.app.project.as_ref().unwrap().node("封面.md").is_some(), "manifest 节点仍在");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "未执行任何删除/不进隐藏回收站");
    assert!(h.app.deleted_file_undo.is_none(), "受管稿绝不进普通文件删除撤销路径");
    assert!(h.app.last_error.clone().unwrap_or_default().contains("文件") || sidebar_toast(&h).contains("不能"), "有明确保护提示：{:?} / {}", h.app.last_error, sidebar_toast(&h));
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

    // ---- 归档区里的文档：右键删除 = 真正从归档和工程文件中移除（不是进回收站） ----
    h.app.lang = Lang::Zh;
    h.app.last_error = None;
    let mut p = h.app.project.take().unwrap();
    let archived_rel = p.archive("第一卷/第二章.md").unwrap();
    p.save().unwrap();
    h.app.project = Some(p);
    h.app.sidebar.expanded.insert(".orditex/archive".to_string());
    h.app.sidebar.invalidate();
    h.settle(2);
    let archived_abs = dir.join(".orditex").join("archive").join("第一卷").join("第二章.md");
    assert!(archived_abs.exists());
    let ok = actions::delete_row(&mut h.app, &archived_rel, 2.0);
    assert!(ok, "右键删除归档中的文档应把它从工程里真正删除：{:?}", h.app.last_error);
    assert!(!archived_abs.exists(), "归档中的文件应被移除");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node(&archived_rel).is_none(), "manifest 归档节点应摘掉");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "归档删除不建立回收站条目");

    // ---- 归档文件夹本身（特殊行）：不走 delete_row 直接删盘 ----
    h.app.last_error = None;
    let ok = actions::delete_row(&mut h.app, ".orditex/archive", 2.0);
    assert!(!ok, "归档文件夹不能拿通用删除去动");
    assert!(dir.join(".orditex/archive").is_dir(), "归档文件夹被误删了");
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

    // 最新方向：工程侧不再展示回收站节点/面板；后端恢复仍成功且列表为空。
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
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
    let victim_dir = dir.join(".orditex/trash").join(&victim.id);
    let keep_dir = dir.join(".orditex/trash").join(&keep.id);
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
    assert!(dir.join(".orditex/trash").is_dir(), "清空后回收站目录应保留（空的）");
    let left: Vec<_> = std::fs::read_dir(dir.join(".orditex/trash")).unwrap().flatten().collect();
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
    let mut app = OrditexApp::new_for_test();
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
        ..fake_row(".orditex/archive/第一卷/第一章.md", true, false)
    };
    // 最新方向：归档文档右键给「还原到原位置」+「删除」（从归档/工程中真正移除）；归档箱给清空/删除。
    assert_eq!(actions::menu_for(&archived_doc, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::RestoreArchive, MenuAction::OpenInspector, MenuAction::Delete]);
    let arch_folder = Row { kind: RowKind::Archive, ..fake_row(".orditex/archive", false, false) };
    assert_eq!(actions::menu_for(&arch_folder, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::ClearArchive]);
    // 普通文档行：工程模式右键归档；锁定只能解锁。
    let plain = fake_row("封面.md", false, false);
    assert_eq!(actions::menu_for(&plain, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::Rename, MenuAction::OpenInspector, MenuAction::Archive, MenuAction::Lock]);
    let locked = Row { kind: RowKind::Doc, ..fake_row("封面.md", false, true) };
    assert_eq!(actions::menu_for(&locked, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::OpenInspector, MenuAction::Unlock]);
    assert_eq!(MenuAction::RestoreArchive.label(true), "还原到原位置");
    assert_eq!(MenuAction::Delete.label(true), "删除");
}

#[test]
fn archived_restore_backend_still_works_for_legacy_data_though_gui_hides_archive() {
    let (dir, mut project) = fixture("archrestore");
    let archived_rel = project.archive("第一卷/第一章.md").unwrap();
    project.save().unwrap();
    assert_eq!(archived_rel, ".orditex/archive/第一卷/第一章.md");
    let archived_abs = dir.join(".orditex/archive/第一卷/第一章.md");
    assert!(archived_abs.exists());
    assert!(!dir.join("第一卷/第一章.md").exists());

    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.sidebar.expanded.insert(".orditex/archive".to_string());
    h.app.sidebar.expanded.insert(".orditex/archive/第一卷".to_string());
    h.app.sidebar.invalidate();
    h.settle(3);
    let row = h.app.sidebar.rows.iter().find(|r| r.key == archived_rel).expect("侧栏归档特殊箱里应展示归档行").clone();
    assert!(row.archived, "归档里的文档行 archived 应为真");
    assert_eq!(actions::menu_for(&row, true).iter().map(|i| i.action).collect::<Vec<_>>(), vec![MenuAction::Open, MenuAction::OpenInNewTab, MenuAction::RestoreArchive, MenuAction::OpenInspector, MenuAction::Delete]);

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
    let archived_abs = dir.join(".orditex/archive/封面.md");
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
    let archived_abs = dir.join(".orditex/archive/封面.md");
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

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn trash_is_reachable_from_view_menu_and_command_palette() {
    let mut app = OrditexApp::new_for_test();
    let (menu_dir, menu_project) = fixture("reach-menu");
    assert!(!orditex_gui::ui::titlebar::menu_items(&app, 3).iter().any(|(l, _, _, _)| *l == "回收站…"), "无工程时视图菜单不该有回收站");
    assert!(orditex_gui::ui::titlebar::menu_items(&app, 4).is_empty());
    assert!(!orditex_gui::ui::palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.trash"), "无工程时命令面板不应出现回收站");
    app.project = Some(menu_project);
    let view: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 4)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(view.iter().any(|l| l == "回收站…"), "工程菜单缺回收站入口：{view:?}");
    assert!(!orditex_gui::ui::titlebar::menu_items(&app, 3).iter().any(|(l, _, _, _)| *l == "回收站…"), "回收站应从视图菜单移入工程菜单");
    app.lang = Lang::En;
    let en_view: Vec<String> = orditex_gui::ui::titlebar::menu_items(&app, 4)
        .into_iter()
        .map(|(l, _, _, _)| l.to_string())
        .collect();
    assert!(en_view.iter().any(|l| l == "Trash…"), "英文工程菜单缺入口：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = orditex_gui::ui::palette::all_items_for_test();
    let item = pal.iter().find(|(id, _, _)| *id == "view.trash").expect("命令面板缺 view.trash");
    assert_eq!(item.1, "回收站");
    assert_eq!(item.2, "Trash");
    assert!(!has_cjk(item.2), "命令面板英文名夹了中文");

    // 没工程：命令面板作用域里根本没有回收站——搜索不命中，Enter 不执行、不弹 Toast；面板留着等改查询。
    let mut h = H::new(1280.0, 800.0);
    h.app.palette_open = true;
    h.app.palette_query = "回收站".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    let pt0 = texts_in(&h.idle(), Rect::from_min_size(Pos2::ZERO, h.size)).join("\n");
    assert!(!pt0.contains("view.trash"), "无工程命令面板不该列出 view.trash：\n{pt0}");
    h.tap(Key::Enter);
    h.settle(3);
    assert!(!h.app.trash_open, "没工程时命令面板不该命中回收站（文件模式也不显示节点）");
    assert!(h.app.palette_open, "无结果时命令面板留着");
    assert!(toasts(&h).is_empty(), "没命中任何命令就不该弹回执：{:?}", toasts(&h));
    h.tap(Key::Escape);
    h.idle();
    assert!(h.app.trash_hits.node == Rect::NOTHING && h.app.trash_hits.panel == Rect::NOTHING);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).is_none(), "旧居中浮层已退役，不该再有 f24_trash_panel");

    // 有工程：哪怕此刻是文件模式且侧栏收起，命令面板执行也能切回工作室左栏、工程 Binder、展开节点并聚焦到它。
    let (dir, project) = fixture("reach");
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    h.app.sidebar_open = false;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.selected = None;
    h.app.palette_open = true;
    h.app.palette_query = "回收站".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    let out = h.settle(4);
    assert!(!h.app.palette_open, "执行后面板应收起");
    assert!(h.app.trash_open, "有工程时命令面板执行「回收站」应展开左栏节点");
    assert!(h.app.sidebar_open && h.app.sidebar.mode() == Mode::Binder, "应调出左栏并切回工程 Binder");
    assert_eq!(h.app.sidebar.selected.as_deref(), Some(trash::TRASH_KEY), "节点应被选中（聚焦）");
    let hit = h.app.trash_hits.clone();
    assert!(hit.node.width() > 0.0 && h.app.sidebar.panel_rect.contains_rect(hit.node), "节点应真实画在左栏内：{:?} vs {:?}", hit.node, h.app.sidebar.panel_rect);
    let pt = texts_in(&out, hit.panel).join("\n");
    assert!(pt.contains("回收站") && pt.contains("封面"), "展开后应列出回收站条目：\n{pt}");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "open_trash 是 L1 家具：调出不抢键盘");

    // 英文命令面板：搜 Trash → Enter；展开的仍是同一个左栏节点，文案全英文（换 ASCII 工程/文件名，免得把稿件标题当界面文案）。
    rm(&dir);
    let (dir, project) = fixture_ascii("reach-en");
    with_project(&mut h, project);
    h.app.lang = Lang::En;
    h.app.close_trash();
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    h.app.sidebar_open = false;
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.palette_open = true;
    h.app.palette_query = "Trash".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    let out = h.settle(4);
    assert!(h.app.trash_open && h.app.sidebar_open && h.app.sidebar.mode() == Mode::Binder);
    let pt = texts_in(&out, h.app.trash_hits.panel).join("\n");
    for want in ["Trash", "1 item", "Restore", "Delete", "Empty trash"] {
        assert!(pt.contains(want), "英文回收站节点缺「{want}」：\n{pt}");
    }
    assert!(!has_cjk(&pt), "英文回收站节点夹了中文：\n{pt}");
    h.app.close_trash();
    h.tap(Key::Escape);
    h.settle(2);
    rm(&dir);
    rm(&menu_dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn panel_shows_empty_and_no_project_copy_in_both_languages() {
    // ---- 中文 · 有工程 · 空回收站：左栏节点展开，就地空态 ----
    let (dir, project) = fixture("panel");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.open_trash();
    let out = h.settle(4);
    let hit = h.app.trash_hits.clone();
    assert!(hit.node.width() > 0.0 && hit.node.height() >= 32.0, "节点尺寸异常：{:?}", hit.node);
    assert!(h.app.sidebar.panel_rect.contains_rect(hit.node), "节点必须在左栏内：{:?} vs {:?}", hit.node, h.app.sidebar.panel_rect);
    assert!(hit.node.width() <= 400.0 && hit.node.left() >= h.app.sidebar.panel_rect.left() - 0.5, "节点宽度应随左栏（180–400），不是居中浮层");
    assert!(hit.panel.contains_rect(hit.node) && hit.panel.height() > hit.node.height(), "展开段应包含节点和下面的空态");
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).is_none(), "旧回收站浮层应已退役");
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站"), "节点缺标题：\n{pt}");
    assert!(pt.contains("回收站是空的"), "空回收站应显示空状态主句：\n{pt}");
    assert!(pt.contains("从侧栏删除的文档会先来到这里，可以随时恢复。"), "空状态应给下一步说明：\n{pt}");
    assert!(hit.restore.is_empty() && hit.purge.is_empty() && hit.restore_rename.is_empty(), "空回收站不该有条目按钮");
    assert!(hit.empty == Rect::NOTHING, "空回收站不该有「清空回收站」按钮");
    assert!(hit.close == Rect::NOTHING, "L1 节点没有浮层关闭按钮");
    rm(&dir);

    // ---- 英文 · 有工程 · 空回收站 → 再看有条目时的英文标签（侧栏收起也会被 open_trash 调出） ----
    let (dir, project) = fixture_ascii("panel-en");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    h.app.open_trash();
    let out = h.settle(4);
    assert!(h.app.sidebar_open, "open_trash 要把收起的侧栏调出来");
    let pt = panel_text(&h, &out);
    assert!(pt.contains("Trash"), "英文节点缺标题：\n{pt}");
    assert!(pt.contains("Trash is empty"), "英文空状态主句缺失：\n{pt}");
    assert!(pt.contains("Docs you delete from the sidebar come here first, and you can restore them anytime."), "英文空状态说明缺失：\n{pt}");
    assert!(!has_cjk(&pt), "英文空节点夹了中文：\n{pt}");
    h.app.close_trash();
    h.settle(2);
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    for want in ["Trash", "1 item", "notes", "notes.md", "Restore", "Delete", "Empty trash"] {
        assert!(pt.contains(want), "英文条目节点缺「{want}」：\n{pt}");
    }
    assert!(!pt.contains("恢复") && !pt.contains("永久删除") && !pt.contains("清空回收站"), "英文界面混入了中文按钮：\n{pt}");
    assert!(!has_cjk(&pt), "英文条目节点夹了中文：\n{pt}");
    let e = only_entry(&dir);
    assert!(h.app.trash_hits.restore_of(&e.id).is_some(), "英文界面也应有「Restore」按钮热区");
    h.app.close_trash();
    h.settle(2);
    rm(&dir);

    // ---- 中文 / 英文 · 没有工程：文件模式不显示该节点；调出只给错误回执，不画空态/浮层 ----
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
        assert!(!h.app.trash_open && !h.app.sidebar_open, "没工程不该打开节点/侧栏");
        assert!(h.app.trash_hits.node == Rect::NOTHING && h.app.trash_hits.panel == Rect::NOTHING);
        let ts = toasts(&h);
        assert!(ts.iter().any(|t| t.contains(head) && t.contains(hint)), "没工程错误 Toast 缺主句/下一步（{lang:?}）：{ts:?}");
        if lang == Lang::En {
            assert!(ts.iter().all(|t| !has_cjk(t)), "英文错误 Toast 夹了中文：{ts:?}");
        }
        assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).is_none());
        let _ = out;
        rm(&dir);
    }
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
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
        assert!(pt.contains(want), "左栏节点里缺「{want}」：\n{pt}");
    }
    assert_eq!(date.len(), 16, "日期格式应为 YYYY-MM-DD HH:MM：{date:?}");
    assert_eq!(&date[4..5], "-");
    assert_eq!(&date[7..8], "-");
    assert_eq!(&date[10..11], " ");
    assert_eq!(&date[13..14], ":");
    assert!(!pt.contains("T00:") && !pt.contains("Z\n"), "不该把 RFC3339 原样画出来：\n{pt}");

    // 几何：节点是左栏的一行；条目卡片缩进在节点下；按钮在各自卡片里、互不重叠、高 26
    let sidebar = h.app.sidebar.panel_rect;
    assert!(sidebar.contains_rect(hit.node) && sidebar.contains_rect(hit.panel), "回收站段应在左栏内：{:?} / {:?}", hit.node, hit.panel);
    let card = hit.entry_of(&e.id).expect("应有条目卡片矩形");
    assert!(hit.panel.contains_rect(card) && card.top() >= hit.node.bottom(), "条目卡片应在节点下方：{card:?} vs {:?}", hit.node);
    let restore = hit.restore_of(&e.id).expect("应有「恢复」按钮");
    let purge = hit.purge_of(&e.id).expect("应有「永久删除」按钮");
    assert!(card.contains_rect(restore) && card.contains_rect(purge), "按钮应在各自条目的退稿签内：{restore:?} {purge:?} vs {card:?}");
    assert!(restore.height() >= 25.9 && purge.height() >= 25.9, "命中高度不足 26：{restore:?} {purge:?}");
    assert!(!restore.intersects(purge), "「恢复」与「永久删除」热区重叠了");
    assert!(restore.left() < purge.left(), "「恢复」应在「永久删除」左边");
    assert!(hit.empty != Rect::NOTHING && hit.panel.contains_rect(hit.empty), "应画「清空回收站」：{:?}", hit.empty);
    assert!(hit.rename_of(&e.id).is_none() && hit.cancel_of(&e.id).is_none(), "普通条目不该有换名 / 取消按钮");
    assert!(hit.close == Rect::NOTHING, "L1 没有 × 浮层关闭");

    // 悬停「恢复」：kit Secondary 底色 surface_2 → 向 ink 7%（不再靠整行 theme::hover 的浮层高亮）
    let rest_fill = theme::surface_2();
    let hover_fill = theme::mix(theme::surface_2(), theme::ink(), 0.07);
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *r == restore && *c == rest_fill), "恢复按钮静止应是 kit Secondary surface_2 实底");
    let out_h = h.hover_at(restore.center());
    assert!(kit_trash_rects(&out_h).iter().any(|(r, c)| *r == restore && *c == hover_fill), "恢复按钮 hover 应变为 mix(surface_2, ink, 7%)");

    // 点「恢复」：文件回原处、回收站空、节点仍展开并就地变空状态 + 成功回执
    h.click_at(restore.center());
    h.settle(3);
    assert!(dir.join("第一卷/第一章.md").exists(), "点「恢复」后文件没回到原位置");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty(), "恢复后回收站应为空");
    assert!(h.app.trash_open, "恢复后左栏节点应还展开着");
    assert!(h.app.trash_conflict.is_none() && h.app.trash_error.is_none() && h.app.last_error.is_none(), "{:?}", h.app.last_error);
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已恢复到") && t.contains("第一卷/第一章.md")), "恢复成功提示：{ts:?}");
    assert!(h.app.trash_notice.as_deref().unwrap_or("").contains("已恢复到"), "页内回执也应保留同一句：{:?}", h.app.trash_notice);
    let out2 = h.settle(3);
    let pt2 = panel_text(&h, &out2);
    assert!(pt2.contains("回收站是空的"), "恢复完最后一条，节点应显示空状态：\n{pt2}");
    assert!(pt2.contains("已恢复到"), "页内成功回执应清楚可见：\n{pt2}");
    assert!(h.app.trash_hits.restore.is_empty() && h.app.trash_hits.purge.is_empty() && h.app.trash_hits.empty == Rect::NOTHING, "空状态不该还有条目 / 清空按钮");
    rm(&dir);
}
#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn panel_purge_is_two_step_and_cancel_keeps_the_entry() {
    let (dir, project) = fixture("panelpurge");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    let entry_dir = dir.join(".orditex/trash").join(&e.id);
    let payload = entry_dir.join("payload").join("封面.md");
    h.app.open_trash();
    let first = h.settle(4);
    let purge = h.app.trash_hits.purge_of(&e.id).expect("应有「永久删除」按钮");
    let card = h.app.trash_hits.entry_of(&e.id).expect("条目卡片");
    // 普通态：危险文字按钮无底（alert 墨字），确认态才有 alert_wash 常驻底。
    assert!(!kit_trash_rects(&first).iter().any(|(r, c)| *r == purge && *c == theme::alert_wash()), "普通删除按钮不该常驻红底");

    // 第一次点：只把按钮变成问句，磁盘一个字节都不动；「恢复」让位给确认/取消
    h.click_at(purge.center());
    h.settle(3);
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
    assert!(hit.entry_of(&e.id).expect("卡片仍在").contains_rect(confirm_btn) && hit.entry_of(&e.id).unwrap().contains_rect(cancel_btn), "确认/取消应仍在条目卡片内");
    assert!(confirm_btn.height() >= 25.9 && cancel_btn.height() >= 25.9);
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *r == confirm_btn && *c == theme::alert_wash()), "armed 确认按钮应常驻 alert_wash 底 + 问句，不只靠颜色表意");

    // 点「取消」：回到普通态，条目原封不动
    h.click_at(cancel_btn.center());
    h.settle(3);
    assert!(h.app.trash_confirm.is_none(), "取消后应退出确认态");
    assert!(entry_dir.is_dir() && payload.exists(), "取消后条目应原封不动");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("永久删除") && !pt.contains("确认永久删除？"), "取消后应回到普通态：\n{pt}");
    assert!(h.app.trash_hits.cancel_of(&e.id).is_none());
    assert!(h.app.trash_hits.restore_of(&e.id).is_some(), "取消后「恢复」应回来");

    // 再来一次：点「永久删除」→ 点「确认永久删除？」→ 才真的删
    let purge = h.app.trash_hits.purge_of(&e.id).expect("普通态的「永久删除」");
    h.click_at(purge.center());
    h.settle(3);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())));
    assert!(entry_dir.is_dir(), "第二次点「永久删除」也只是进确认态");
    let confirm_btn = h.app.trash_hits.purge_of(&e.id).expect("确认按钮");
    h.click_at(confirm_btn.center());
    h.settle(4);
    assert!(!entry_dir.exists(), "确认后条目目录（含原件）应被永久删除");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    assert!(h.app.trash_confirm.is_none());
    let ts = toasts(&h);
    assert!(ts.iter().any(|t| t.contains("已永久删除") && t.contains("封面")), "永久删除提示：{ts:?}");
    assert!(h.app.trash_notice.as_deref().unwrap_or("").contains("已永久删除"), "页内回执：{:?}", h.app.trash_notice);
    let out = h.settle(3);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站是空的"), "删完最后一条应显示空状态：\n{pt}");
    assert!(h.app.trash_open, "永久删除后节点仍留在左栏展开");
    let _ = card;
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn panel_empty_trash_is_two_step_and_cancel_keeps_entries() {
    let (dir, project) = fixture("panelneed");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("共 2 条"), "节点展开后的计数行应显示条目数：\n{pt}");
    let hit = h.app.trash_hits.clone();
    let empty = hit.empty;
    assert!(empty != Rect::NOTHING, "有条目时展开段底部应有「清空回收站」");
    assert!(hit.panel.contains_rect(empty), "清空按钮应在这段家具的范围内");
    assert!(hit.entries.len() == 2 && hit.restore.len() == 2, "两条都应画出退稿签与恢复动作");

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
    assert!(!confirm.intersects(cancel), "确认与取消不该重叠");
    assert!(confirm.height() >= 25.9 && cancel.height() >= 25.9);
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *r == confirm && *c == theme::alert_wash()), "确认清空按钮 armed 时 alert_wash 底");

    // 取消：两个条目都还在
    h.click_at(cancel.center());
    h.settle(3);
    assert!(h.app.trash_confirm.is_none());
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 2, "点了取消却清空了回收站");
    assert!(h.app.trash_hits.empty != Rect::NOTHING, "取消后应回到普通态");
    assert!(h.app.trash_hits.empty_confirm == Rect::NOTHING && h.app.trash_hits.empty_cancel == Rect::NOTHING);

    // 再来一次并确认：清空，节点回到空状态、底部按钮消失，回执带条数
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
    assert!(h.app.trash_notice.as_deref().unwrap_or("").contains("回收站已清空"), "页内回执：{:?}", h.app.trash_notice);
    let out = h.settle(3);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("回收站是空的"), "清空后应显示空状态：\n{pt}");
    assert!(h.app.trash_hits.empty == Rect::NOTHING && h.app.trash_hits.empty_confirm == Rect::NOTHING, "空时不该再画清空按钮");
    assert!(h.app.trash_open, "清空后节点仍在左栏");
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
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
    let _ = h.settle(4);
    let restore = h.app.trash_hits.restore_of(&e.id).expect("应有「恢复」");
    h.click_at(restore.center());
    h.settle(3);
    // 没覆盖、条目还在、冲突记下了、原因就地显示在上方通知块里
    assert_eq!(std::fs::read_to_string(&abs).unwrap(), new_text, "点「恢复」不该覆盖原位置的新文件");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "冲突后条目应还在");
    assert_eq!(h.app.trash_conflict.as_deref(), Some(e.id.as_str()), "应记下冲突条目");
    assert!(h.app.last_error.is_none(), "错误已转成提示 / 节点红字，不该还挂在 last_error：{:?}", h.app.last_error);
    let terr = h.app.trash_error.clone().expect("节点内应有错误说明");
    assert!(terr.contains("没有覆盖") && terr.contains("换个名字恢复"), "错误要讲清原因与下一步：{terr}");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains("换个名字恢复"), "冲突后应给出「换个名字恢复」：\n{pt}");
    assert!(pt.contains(terr.as_str()), "节点里应就地画出错误原因：\n{pt}");
    let hit = h.app.trash_hits.clone();
    assert!(hit.restore_of(&e.id).is_none(), "冲突后「恢复」应换成「换个名字恢复」");
    let rename = hit.rename_of(&e.id).expect("应有「换个名字恢复」按钮");
    let card = hit.entry_of(&e.id).expect("冲突条目的卡片");
    assert!(card.contains_rect(rename), "换名按钮应在条目卡片内：{rename:?} vs {card:?}");
    assert!(hit.purge_of(&e.id).is_some(), "「永久删除」应还在");
    assert!(hit.cancel_of(&e.id).is_none());
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *r == rename && *c == theme::surface_2()), "换名恢复是 kit Secondary 实底按钮");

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
    assert!(pt.contains("回收站是空的"), "恢复完节点应回到空状态：\n{pt}");
    assert!(!pt.contains("换个名字恢复"), "空状态不该还挂着换名按钮：\n{pt}");
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn panel_shows_a_damaged_entry_problem_and_offers_only_permanent_delete() {
    let (dir, project) = fixture("damaged");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    // 弄坏 meta.json：存储层把它降级成 Damaged（文件副本不丢、不自动猜路径恢复）
    std::fs::write(dir.join(".orditex/trash").join(&e.id).join("meta.json"), "{ not json").unwrap();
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
    assert!(dir.join(".orditex/trash").join(&d.id).join("payload").is_dir());
    // 异常说明块是 alert_wash 淡底，不用描边卡片
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *c == theme::alert_wash() && hit.entry_of(&d.id).map(|card| card.contains_rect(*r)).unwrap_or(false)), "problem 应在卡片内用 alert_wash 块标出");

    // 绕过按钮直接调 App 层也被拒绝，并说明为什么
    let ok = h.app.trash_restore_entry(&d.id, false);
    assert!(!ok, "Damaged 条目直接调恢复也应被拒绝");
    let err = h.app.last_error.clone().expect("要给出拒绝原因");
    assert!(err.contains("不能恢复"), "{err}");
    assert!(h.app.trash_error.is_some(), "节点内也应显示原因");
    let out = h.settle(2);
    let pt = panel_text(&h, &out);
    assert!(pt.contains(err.as_str()), "App 层拒绝原因应显示在节点内：\n{pt}");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "被拒绝的恢复不该动条目");
    rm(&dir);

    // 英文界面 + ASCII 文件名：说明改成英文，不把中文的 problem 混进英文节点
    let (dir, project) = fixture_ascii("damaged-en");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_open = false;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    let e = only_entry(&dir);
    std::fs::write(dir.join(".orditex/trash").join(&e.id).join("meta.json"), "{ not json").unwrap();
    let d = TrashStore::new(&dir).list().unwrap().remove(0);
    assert_eq!(d.state, TrashState::Damaged);
    h.app.open_trash();
    let out = h.settle(4);
    let pt = panel_text(&h, &out);
    let note_en = state_note(&d, false).expect("Damaged 英文说明");
    assert!(pt.contains(note_en.trim()), "英文界面应显示英文说明：\nwant: {note_en}\ngot:\n{pt}");
    assert!(pt.contains("Delete permanently") && pt.contains("1 item"), "英文 Damaged 节点缺英文按钮 / 条数：\n{pt}");
    assert!(!has_cjk(&pt), "英文 Damaged 节点夹了中文：\n{pt}");
    assert!(!pt.contains("恢复") && !pt.contains("永久删除"), "英文界面不该出现中文按钮：\n{pt}");
    assert!(h.app.trash_hits.restore_of(&d.id).is_none() && h.app.trash_hits.purge_of(&d.id).is_some());
    rm(&dir);
}
#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn furniture_stays_open_while_editing_and_escape_cancels_confirm_only() {
    let (dir, project) = fixture("panelclose");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    let entry_dir = dir.join(".orditex/trash").join(&e.id);
    h.app.open_trash();
    let _ = h.settle(4);
    let sidebar = h.app.sidebar.panel_rect;
    let node = h.app.trash_hits.node;

    // 点节点/条目间的空白（计数行附近）：只是普通 L1 家具，不会像浮层那样吞掉整窗点击。
    h.click_at(Pos2::new(node.left() + 34.0, node.bottom() + 11.0));
    h.settle(1);
    assert!(h.app.trash_open, "点节点内容空白处不该关闭/收起回收站");

    // 点编辑器：左栏仍开着（老浮层的点外关闭已退役），正文照常拿到指针/键盘。
    let outside = Pos2::new((sidebar.right() + 160.0).min(h.size.x - 40.0), 360.0);
    assert!(!sidebar.contains(outside));
    h.click_at(outside);
    let before = doc_text(h.app.doc());
    h.frame(vec![Event::Text("写".to_string())]);
    let _ = h.settle(2);
    assert!(h.app.trash_open, "左栏回收站展开时点正文/写正文，节点不该自动收起");
    assert!(doc_text(h.app.doc()) != before || h.app.doc().cursor != 0, "回收站展开时编辑器仍应能输入（L1 不阻塞工作流）");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "无确认/无控件焦点时键盘归编辑器");

    // 点「永久删除」进入两段式：只有这时才暂收键盘，Esc 只取消确认（节点仍展开、条目原封不动）
    let purge = h.app.trash_hits.purge_of(&e.id).expect("「永久删除」按钮");
    h.click_at(purge.center());
    h.settle(3);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())), "夹具应进入确认态");
    assert!(entry_dir.is_dir(), "第一下只问不删");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Trash), "确认态才由 Trash 层暂收键盘");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(h.app.trash_confirm.is_none(), "Esc 应先退掉未确认的永久删除");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "Esc 退确认后键盘应回编辑器");
    assert!(h.app.trash_open, "Esc 只退确认，不收起节点/不关侧栏");
    assert!(entry_dir.is_dir(), "Esc 取消不该删条目");
    assert!(toasts(&h).iter().all(|t| !t.contains("已永久删除")), "取消掉的永久删除不该弹成功提示：{:?}", toasts(&h));

    // 没有确认时再按 Esc：L1 不进 Esc 层栈，节点保持展开，键盘仍归编辑器。
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(h.app.trash_open, "没有可退的确认/焦点时，Esc 不该收起回收站节点");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);

    // 点文件夹节点本身：折叠（仍留在左栏末尾可见）→ 再点展开并重读条目。
    h.click_at(h.app.trash_hits.node.center());
    let out = h.settle(3);
    assert!(!h.app.trash_open, "点节点应收起");
    let hit = h.app.trash_hits.clone();
    assert!(hit.node.width() > 0.0 && hit.panel == hit.node, "收起后只剩一行文件夹节点：panel={:?} node={:?}", hit.panel, hit.node);
    assert!(hit.restore.is_empty() && hit.purge.is_empty() && hit.empty == Rect::NOTHING, "收起态不该残留条目动作");
    assert!(panel_text(&h, &out).contains("回收站"));
    h.click_at(h.app.trash_hits.node.center());
    let _ = h.settle(4);
    assert!(h.app.trash_open, "再点节点应重新展开");
    assert!(h.app.trash_hits.restore_of(&e.id).is_some(), "重新展开应重读并列出条目");
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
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
    let find = |role: &str, needle: &str| nodes.iter().find(|(r, n)| r == role && n.contains(needle)).cloned();
    let node = nodes
        .iter()
        .find(|(r, n)| r == "Button" && n.starts_with("回收站"))
        .cloned()
        .unwrap_or_else(|| panic!("折叠节点应是有名字的 Button：{nodes:?}"));
    assert!(node.1.contains("共 1 条") && node.1.contains("已展开"), "节点名字应读出展开态与条数：{}", node.1);
    assert!(find("Button", "恢复：封面").is_some(), "恢复应是 Button：{nodes:?}");
    assert!(find("Button", "永久删除：封面").is_some(), "永久删除应是 Button：{nodes:?}");
    assert!(find("Button", "清空回收站").is_some(), "清空应是 Button：{nodes:?}");
    let row = find("ListItem", "封面").unwrap_or_else(|| panic!("每条回收记录应是有名字的 ListItem：{nodes:?}"));
    for want in ["封面.md", "删除时间", "大小"] {
        assert!(row.1.contains(want), "条目 ListItem 名字应含标题、原路径、时间、大小；缺「{want}」：{}", row.1);
    }
    assert!(nodes.iter().all(|(_, n)| !n.contains("关闭回收站")), "L1 没有浮层关闭按钮：{nodes:?}");
    assert!(!nodes.iter().any(|(r, _)| r == "Dialog"), "回收站不再是 Dialog 浮层：{nodes:?}");

    // 确认态：同一个位置的按钮，名字变成问句（读屏器也能听出「再点一次才删」），恢复让位
    let id = only_entry(&dir).id;
    h.app.trash_confirm = Some(TrashConfirm::Purge(id));
    let mut got = None;
    for _ in 0..5 {
        let out = h.idle();
        if let Some(u) = out.platform_output.accesskit_update.clone() {
            got = Some(u);
        }
    }
    let upd = got.expect("确认态 accesskit 树");
    let names: Vec<String> = upd.nodes.iter().filter_map(|(_, n)| n.name().map(|s| s.to_string())).collect();
    assert!(names.iter().any(|n| n.contains("确认永久删除「封面」？")), "确认态的可访问名字应是完整问句：{names:?}");
    assert!(names.iter().any(|n| n == "取消：封面"), "确认态应有具名的「取消：封面」：{names:?}");
    assert!(!names.iter().any(|n| n.starts_with("恢复：")), "确认态不该还有「恢复」：{names:?}");
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn long_trash_scrolls_with_binder_instead_of_growing_a_modal() {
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
    assert!(pt.contains("共 24 条"), "展开后的计数行应显示 24 条：\n{pt}");
    let sidebar = h.app.sidebar.panel_rect;
    assert!(hit.panel.height() > sidebar.height(), "24 条退稿签应让 Binder 内容比可视区高，由左栏自身滚动：panel_h={} sidebar_h={}", hit.panel.height(), sidebar.height());
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::new("f24_trash_panel"))).is_none(), "不该再出现独立回收站 Area");
    assert_eq!(hit.entries.len(), 24, "计划里应排出 24 条记录");
    let first_id = list[0].id.clone();
    let top0 = hit.node.top();
    let scroll0 = h.app.sidebar.scroll;
    assert!(top0 >= sidebar.top() && top0 < sidebar.top() + 300.0, "open_trash 应把节点滚到可视区上方：{top0} in {sidebar:?}");

    // 在左栏列表上滚轮往下：整段回收站与普通行一起上移（同一个 Binder 滚动偏移）
    let center = Pos2::new(sidebar.center().x, sidebar.top() + 220.0);
    h.frame(vec![Event::PointerMoved(center)]);
    let mut out = h.idle();
    for _ in 0..16 {
        out = h.frame(vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: Vec2::new(0.0, -4.0), modifiers: Modifiers::NONE }]);
    }
    h.idle();
    let hit2 = h.app.trash_hits.clone();
    let scroll1 = h.app.sidebar.scroll;
    assert!(scroll1 > scroll0 + 1.0, "滚轮应推动左栏自己的滚动偏移（{scroll0} → {scroll1}）；输出文字 {} 条", texts_in(&out, sidebar).len());
    assert!(hit2.node.top() < top0 - 10.0, "内容应随滚动上移：node.top {top0} → {}", hit2.node.top());
    assert_eq!(hit2.panel.height(), hit.panel.height(), "滚动只移动位置，不改变内容总高");
    // 一直滚到底：最老那条的按钮与「清空回收站」都落进左栏可视区，可点
    for _ in 0..60 {
        h.frame(vec![Event::MouseWheel { unit: MouseWheelUnit::Line, delta: Vec2::new(0.0, -8.0), modifiers: Modifiers::NONE }]);
    }
    let _ = h.settle(2);
    let hit3 = h.app.trash_hits.clone();
    let last_id = list.last().unwrap().id.clone();
    let last_btn = hit3.purge_of(&last_id).expect("最后一条（最老）的永久删除按钮");
    assert!(sidebar.contains_rect(last_btn), "滚到底后最后一条应可见、可点：{last_btn:?} vs {sidebar:?}");
    assert!(hit3.empty != Rect::NOTHING && sidebar.contains_rect(hit3.empty), "滚到底后清空按钮应可见：{:?} vs {sidebar:?}", hit3.empty);
    assert!(hit3.purge_of(&first_id).is_some(), "最新一条的命中仍在计划里（滚出屏幕而已）");
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn narrow_sidebar_180_fits_actions_and_conflict_copy_in_both_languages() {
    // 中文 · 640×800 · 左栏拉到最小 180：条目、恢复/永久删除、换名/清空都排得下，不横向溢出。
    let (dir, project) = fixture("small");
    let mut h = H::new(640.0, 800.0);
    with_project(&mut h, project);
    h.app.sidebar_w = 180.0;
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let out = h.settle(5);
    let hit = h.app.trash_hits.clone();
    let sidebar = h.app.sidebar.panel_rect;
    assert!((sidebar.width() - 180.0).abs() < 0.6, "侧栏应真的在最小宽 180：{sidebar:?}");
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel) && sidebar.contains_rect(hit.node), "窄栏里节点不应横向/纵向溢出");
    let pt = panel_text(&h, &out);
    for want in ["回收站", "第一章", "恢复", "永久删除", "清空回收站"] {
        assert!(pt.contains(want), "180pt 中文节点缺「{want}」：\n{pt}");
    }
    let card = hit.entry_of(&e.id).expect("条目卡片");
    for (name, r) in [("恢复", hit.restore_of(&e.id)), ("永久删除", hit.purge_of(&e.id)), ("清空回收站", Some(hit.empty))] {
        let r = r.unwrap_or_else(|| panic!("180pt 里找不到「{name}」按钮"));
        assert!(screen.contains_rect(r) && hit.panel.contains_rect(r), "180pt 里「{name}」挤出面板/窗口：{r:?} vs panel {:?} screen {screen:?}", hit.panel);
        assert!(r.left() >= sidebar.left() && r.right() <= sidebar.right() + 0.01, "180pt 里「{name}」横向越出左栏：{r:?} vs {sidebar:?}");
    }
    assert!(card.contains_rect(hit.restore_of(&e.id).unwrap()) && card.contains_rect(hit.purge_of(&e.id).unwrap()));
    assert!(!hit.restore_of(&e.id).unwrap().intersects(hit.purge_of(&e.id).unwrap()), "180pt 里两个动作重叠了");
    rm(&dir);

    // 英文 · 180 · 撞名冲突长句：折行后仍留在栏内；窄时动作自动用短词（Restore as new / Delete），点得动。
    let (dir, project) = fixture_ascii("small-en");
    let mut h = H::new(640.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_w = 180.0;
    h.app.toolbar_open = false;
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    let id = only_entry(&dir).id;
    std::fs::write(dir.join("notes.md"), "new notes\n").unwrap();
    h.app.open_trash();
    h.settle(4);
    h.app.trash_restore_entry(&id, false);
    let out = h.settle(3);
    let hit = h.app.trash_hits.clone();
    let sidebar = h.app.sidebar.panel_rect;
    let pt = panel_text(&h, &out);
    for want in ["Trash", "Restore as new", "Delete", "Empty trash", "Nothing was overwritten"] {
        assert!(pt.contains(want), "180pt 英文冲突节点缺「{want}」：\n{pt}");
    }
    assert!(!has_cjk(&pt), "英文冲突节点夹了中文：\n{pt}");
    let rename = hit.rename_of(&id).expect("应有换名恢复");
    let purge = hit.purge_of(&id).expect("应有永久删除");
    let card = hit.entry_of(&id).expect("冲突卡片");
    assert!(sidebar.contains_rect(card), "窄栏里冲突卡片越出左栏：{card:?} vs {sidebar:?}");
    assert!(card.contains_rect(rename) && card.contains_rect(purge), "窄栏里换名/删除挤出卡片：{rename:?} {purge:?} vs {card:?}");
    assert!(!rename.intersects(purge), "窄栏里两个按钮重叠了：{rename:?} {purge:?}");
    assert!(hit.panel.contains_rect(hit.empty), "空按钮应在段落内");
    // 窗口窄高只有 800：英文错误长句折行后按钮仍点得到（动作竖排时自然往下推，滚动区里可见）
    h.click_at(rename.center());
    h.settle(4);
    assert!(dir.join("notes-2.md").exists(), "180pt 里点「Restore as new」应恢复成功：{:?} {:?}", h.app.last_error, h.app.trash_error);
    assert_eq!(std::fs::read_to_string(dir.join("notes.md")).unwrap(), "new notes\n");
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    rm(&dir);

    // 英文 · 400（最宽）：空间够时恢复全称，不牺牲文案完整性。
    let (dir, project) = fixture_ascii("wide-en");
    let mut h = H::new(1280.0, 800.0);
    h.app.lang = Lang::En;
    with_project(&mut h, project);
    h.app.sidebar_w = 400.0;
    assert!(actions::delete_row(&mut h.app, "notes.md", 1.0));
    let id = only_entry(&dir).id;
    std::fs::write(dir.join("notes.md"), "new notes\n").unwrap();
    h.app.open_trash();
    h.settle(4);
    h.app.trash_restore_entry(&id, false);
    let out = h.settle(3);
    let hit = h.app.trash_hits.clone();
    let pts = panel_text(&h, &out);
    assert!(pts.contains("Restore with a new name") && pts.contains("Delete permanently"), "400pt 宽栏应显示全称动作：\n{pts}");
    assert!(!hit.rename_of(&id).unwrap().intersects(hit.purge_of(&id).unwrap()));
    assert!(h.app.sidebar.panel_rect.contains_rect(hit.panel));
    assert!((h.app.sidebar.panel_rect.width() - 400.0).abs() < 0.6);
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn unreadable_trash_shows_error_and_retry_recovers_in_place() {
    let (dir, project) = fixture("readfail");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "第一卷/第一章.md", 1.0));
    let e = only_entry(&dir);
    // 注：TrashStore::list 对「目录不存在/不是目录」走容错空列表；真正的 read_dir 失败（权限/IO）
    // 在无头里难稳定制造，这里直接注入 trash_reload 失败时写下的同一组状态（entries=None + trash_error），
    // 验证节点就地显示错误+重试；点重试会真的走 trash_reload 读盘恢复。
    h.app.open_trash();
    h.settle(4);
    let msg = "没有读出回收站：模拟目录无法读取".to_string();
    h.app.trash_entries = None;
    h.app.trash_error = Some(msg.clone());
    h.app.last_error = Some(msg);
    let out = h.settle(3);
    let hit = h.app.trash_hits.clone();
    let pt = panel_text(&h, &out);
    assert!(pt.contains("没有读出回收站"), "读盘失败应在左栏就地说明：\n{pt}");
    assert!(!pt.contains("回收站是空的"), "读失败不能伪装成空状态：\n{pt}");
    assert!(h.app.trash_error.is_some() && h.app.trash_entries.is_none());
    assert!(hit.restore.is_empty() && hit.purge.is_empty() && hit.empty == Rect::NOTHING, "读失败时不该有正常条目动作");
    assert!(hit.retry != Rect::NOTHING && hit.panel.contains_rect(hit.retry), "读失败时应给「重试」按钮：{:?}", hit.retry);
    assert!(pt.contains("重试"), "重试按钮文案缺失：\n{pt}");
    assert!(h.app.trash_open && h.app.key_owner() == KeyOwner::Editor, "读失败也是 L1 家具，错误不抢键盘");
    // 错误提示是 alert_wash + alert，不是裸红字
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *c == theme::alert_wash() && hit.panel.contains_rect(*r) && r.height() > 20.0), "错误应是 alert_wash 提示块");

    // 点「重试」：真的重新读盘，读回条目，错误消失，恢复/永久删除可用
    let retry = hit.retry;
    h.click_at(retry.center());
    let out = h.settle(4);
    assert!(h.app.trash_error.is_none(), "重试成功应清错误：{:?}", h.app.trash_error);
    assert!(h.app.trash_entries.as_ref().map(|l| l.len()) == Some(1));
    let pt = panel_text(&h, &out);
    assert!(!pt.contains("没有读出回收站"), "重试成功后错误说明应消失：\n{pt}");
    for want in ["第一章", "恢复", "永久删除"] {
        assert!(pt.contains(want), "重试成功后应列出条目与动作「{want}」：\n{pt}");
    }
    assert!(h.app.trash_hits.restore_of(&e.id).is_some() && h.app.trash_hits.retry == Rect::NOTHING);
    rm(&dir);
}
// ============================================================ P3b kit：左栏节点的真实绘制状态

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

/// 回收站归位后的 kit 状态：
/// - 文件夹节点打开时选中（accent_sel 槽 + accent 左条）；去掉选中后 hover 是 sidebar→ink 7%；
/// - 「恢复」= kit Secondary：rest surface_2 → hover 7% → pressed 13%（不改变条目，没有漏触发）；
/// - 「永久删除/清空」= danger 文字按钮：rest 无底 → hover/pressed 中性墨块 → armed alert_wash 常驻底；
/// - 确认态「取消」= kit Ghost on sidebar：hover 7% → pressed 13%；Esc/取消后回到普通态、条目原封不动。
#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn kit_states_drive_trash_node_restore_and_danger_buttons() {
    let (dir, project) = fixture("kitstates");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let out = h.settle(4);
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let sidebar = theme::sidebar();
    let hit = h.app.trash_hits.clone();
    let restore = hit.restore_of(&e.id).expect("恢复按钮");
    let purge = hit.purge_of(&e.id).expect("永久删除按钮");
    let node_inner = hit.node.shrink2(Vec2::new(4.0, 1.0));
    let has = |out: &FullOutput, rect: Rect, fill: egui::Color32| kit_trash_rects(out).iter().any(|(r, c)| *r == rect && *c == fill);
    // 节点：open_trash 选中它 → accent_sel 槽 + accent 竖条；标题「回收站」真实画出
    assert!(has(&out, node_inner, theme::accent_sel()), "打开的回收站节点应是 kit Selected accent_sel 槽");
    assert!(kit_trash_rects(&out).iter().any(|(r, c)| *c == theme::accent() && r.width() <= 3.0 && node_inner.contains_rect(*r)), "选中节点应有 accent 左缘竖条（非颜色线索）");
    assert!(panel_text(&h, &out).contains("回收站"));
    // 恢复 Secondary：rest surface_2 → hover 向 ink 7% → pressed 13%（按住不松开会触发？不，松开前不动作）
    assert!(has(&out, restore, s2), "恢复按钮静止 = kit Secondary surface_2");
    let out_h = h.hover_at(restore.center());
    assert!(has(&out_h, restore, theme::mix(s2, ink, 0.07)), "恢复 hover = mix(surface_2, ink, 7%)");
    let _ = h.idle();
    let down = Event::PointerButton { pos: restore.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out_p = h.frame(vec![down]);
    assert!(has(&out_p, restore, theme::mix(s2, ink, 0.13)), "恢复 pressed = mix(surface_2, ink, 13%)");
    // 松开前把指针移出按钮再 release：取消这次点击，不应恢复文件（保护后续 kit 断言夹具）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(restore.center().x + 260.0, restore.center().y))]);
    let up = Event::PointerButton { pos: restore.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(3);
    assert!(TrashStore::new(&dir).list().unwrap().len() == 1, "按下后移出再松手不应恢复条目");
    let _ = h.idle();
    // 已画出的恢复按钮矩形不因状态而移动
    let hit = h.app.trash_hits.clone();
    let restore = hit.restore_of(&e.id).expect("恢复仍在");
    assert_eq!(restore, h.app.trash_hits.restore_of(&e.id).unwrap());

    // 永久删除（danger 文字按钮）：rest 无底；hover 中性 7%；pressed 13%；松开→进入两段确认（不删盘）
    let out_rest = h.hover_at(Pos2::new(hit.node.center().x, hit.node.center().y));
    assert!(!kit_trash_rects(&out_rest).iter().any(|(r, c)| *r == purge && (*c == theme::alert_wash() || *c == sidebar || *c == theme::mix(sidebar, ink, 0.07))), "普通态永久删除无底（不是按钮块）");
    let _ = h.idle();
    let out_h = h.hover_at(purge.center());
    assert!(has(&out_h, purge, theme::mix(sidebar, ink, 0.07)), "永久删除 hover = mix(sidebar, ink, 7%)");
    let _ = h.idle();
    let down = Event::PointerButton { pos: purge.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out_p = h.frame(vec![down]);
    assert!(has(&out_p, purge, theme::mix(sidebar, ink, 0.13)), "永久删除 pressed = mix(sidebar, ink, 13%)");
    let up = Event::PointerButton { pos: purge.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let out_armed = h.settle(3);
    assert_eq!(h.app.trash_confirm, Some(TrashConfirm::Purge(e.id.clone())), "松开后只进入确认态");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "确认前条目原封不动");
    let hit = h.app.trash_hits.clone();
    let confirm_btn = hit.purge_of(&e.id).expect("armed 确认按钮");
    let cancel_btn = hit.cancel_of(&e.id).expect("armed 取消按钮");
    assert!(has(&out_armed, confirm_btn, theme::alert_wash()), "armed 确认按钮常驻 alert_wash 底");
    assert!(has(&out_armed, cancel_btn, sidebar) || kit_trash_rects(&out_armed).iter().all(|(r, c)| !(*r == cancel_btn && *c == theme::hover())), "取消是幽灵/无声朱批，不套旧 theme::hover 实底");
    // 取消：hover 7% → pressed 13% → 松开清确认
    let _ = h.idle();
    let out_ch = h.hover_at(cancel_btn.center());
    assert!(has(&out_ch, cancel_btn, theme::mix(sidebar, ink, 0.07)), "取消 hover = mix(sidebar, ink, 7%)");
    let _ = h.idle();
    let down = Event::PointerButton { pos: cancel_btn.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out_cp = h.frame(vec![down]);
    assert!(has(&out_cp, cancel_btn, theme::mix(sidebar, ink, 0.13)), "取消 pressed = mix(sidebar, ink, 13%)");
    let up = Event::PointerButton { pos: cancel_btn.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(3);
    assert!(h.app.trash_confirm.is_none(), "取消后退出确认态");
    assert_eq!(TrashStore::new(&dir).list().unwrap().len(), 1, "取消后条目仍在、未删盘");
    // 去掉节点选中后 hover：中性墨 7%，不再是旧 theme::hover/row_active
    h.app.sidebar.selected = None;
    let _ = h.settle(1);
    let out_n = h.hover_at(hit.node.center());
    assert!(has(&out_n, node_inner, theme::mix(sidebar, ink, 0.07)), "未选中节点 hover = mix(sidebar, ink, 7%)");
    assert!(!has(&out_n, node_inner, theme::hover()), "未选中节点不再是旧 theme::hover");
    let _ = surface;
    rm(&dir);
}

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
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

// ============================================================ 纯函数：时间 / 大小 / 文案 / 状态（P2b 归位后原样保留）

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

// ============================================================ P3b 键盘可达：焦点落到回收站控件时才暂收键盘，Enter 激活、Esc 先还焦点给编辑器

#[test]
#[ignore = "最新产品方向：工程侧只保留归档特殊文件夹，回收站旧节点/面板不再露出；底层 trash API 仍保留"]
fn keyboard_focus_on_trash_controls_activates_with_enter_and_escape_returns_to_editor() {
    let (dir, project) = fixture("kbd");
    let mut h = H::new(1280.0, 800.0);
    with_project(&mut h, project);
    assert!(actions::delete_row(&mut h.app, "封面.md", 1.0));
    let e = only_entry(&dir);
    h.app.open_trash();
    let _ = h.settle(4);
    // 正常展开不抢键盘：key_owner 仍是 Editor（即使节点被选中高亮）
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    // 让键盘焦点真正落到文件节点上（Tab 导航最终会聚焦这个 Button）：下一帧起才由 Trash 层暂收
    let node_id = egui::Id::new("f43_trash_node");
    h.ctx.memory_mut(|m| m.request_focus(node_id));
    let _ = h.idle();
    let _ = h.idle();
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Trash), "焦点在节点上时由 Trash 层暂管 Enter/Space");
    h.tap(Key::Enter);
    let _ = h.settle(3);
    assert!(!h.app.trash_open, "键盘 Enter 应激活节点：收起");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "激活收起后键盘归还编辑器");

    // 重新展开，把焦点落到「恢复」按钮：Esc 先退控件焦点（不恢复、不收起），Enter 才真的恢复
    h.app.open_trash();
    let _ = h.settle(4);
    let rid = egui::Id::new(("f43_trash_restore", e.id.as_str()));
    h.ctx.memory_mut(|m| m.request_focus(rid));
    let _ = h.idle();
    let _ = h.idle();
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Trash), "焦点在恢复按钮上时暂由 Trash 层持有键盘");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "Esc 先退掉回收站控件的键盘焦点");
    assert!(h.app.trash_open, "Esc 退焦点不收起节点");
    assert!(dir.join("封面.md").exists() == false && TrashStore::new(&dir).list().unwrap().len() == 1, "Esc 不应触发恢复");
    // 再次聚焦并按 Enter：按钮真的被键盘激活 → 恢复成功、回执/Toast 同词
    h.ctx.memory_mut(|m| m.request_focus(rid));
    let _ = h.idle();
    let _ = h.idle();
    h.tap(Key::Enter);
    let _ = h.settle(4);
    assert!(dir.join("封面.md").exists(), "键盘 Enter 应激活「恢复」按钮把文件放回原处：{:?} {:?}", h.app.last_error, h.app.trash_error);
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    assert!(h.app.trash_notice.as_deref().unwrap_or("").contains("已恢复到"), "键盘恢复也应有回执：{:?}", h.app.trash_notice);
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "动作完成后键盘回编辑器（节点仍展开）");
    assert!(h.app.trash_open);
    rm(&dir);
}