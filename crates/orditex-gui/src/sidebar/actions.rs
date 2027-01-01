//! 侧栏底栏（纯图标）、归档 / 锁定动作、右键菜单与「确认 / 取消」卡片。
//!
//! 分工（docs/32）：
//! - **布局**：底栏只属于侧栏（`footer_buttons` 给的按钮 + 自己的矩形），页面没有底栏这一说；
//! - **动作**：归档 / 锁定 / 删除 都在这里落到 `Project`（持久化）和 `Document`（拦住编辑）；
//! - **菜单**：菜单项是纯函数 `menu_for`，用例直接断言内容，不必截图认字；
//! - **确认**：删除类动作一律走 `ConfirmState` + 这张两键卡片（防误删）。

use eframe::egui::{self, Align2, Color32, Rect, Sense, Vec2};
use eframe::egui::accesskit::Role;

use super::{Mode, Row, RowKind};
use crate::app::OrditexApp;
use crate::theme;
use crate::ui::a11y;

// ================================================================ 底栏按钮

/// 侧栏底栏上的一个图标按钮（**两种模式都只画图标**，文字只在 tooltip 里）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterBtn {
    NewFile,
    NewDir,
    Delete,
    Archive,
    Lock,
    Unlock,
}

impl FooterBtn {
    pub fn id(self) -> &'static str {
        match self {
            FooterBtn::NewFile => "new_file",
            FooterBtn::NewDir => "new_dir",
            FooterBtn::Delete => "delete",
            FooterBtn::Archive => "archive",
            FooterBtn::Lock => "lock",
            FooterBtn::Unlock => "unlock",
        }
    }

    /// 悬浮提示 = 读屏器名字。**只说是做什么的**，不写「（点击切换）」这类废话（用户 #10）。
    pub fn hint(self, zh: bool) -> &'static str {
        match (self, zh) {
            (FooterBtn::NewFile, true) => "新建文件",
            (FooterBtn::NewFile, false) => "New file",
            (FooterBtn::NewDir, true) => "新建文件夹",
            (FooterBtn::NewDir, false) => "New folder",
            (FooterBtn::Delete, true) => "删除选中的文件或文件夹",
            (FooterBtn::Delete, false) => "Delete the selected file or folder",
            (FooterBtn::Archive, true) => "把选中的文档归档到「归档」",
            (FooterBtn::Archive, false) => "Move the selected doc to Archive",
            (FooterBtn::Lock, true) => "锁定选中的文档：锁上后不能编辑、也不能归档",
            (FooterBtn::Lock, false) => "Lock the selected doc (no editing, no archiving)",
            (FooterBtn::Unlock, true) => "解锁选中的文档：解除锁定后可以编辑",
            (FooterBtn::Unlock, false) => "Unlock the selected doc",
        }
    }
}

/// 某种模式下底栏有哪几个按钮（左→右）。
///
/// - 文件模式：新建文件 / 新建文件夹 / **删除**（用户 #3：原来的"刷新"改成删除；刷新本来
///   就是摆设——`build::stamp` 一变列表就重建，每次重建都重新扫盘）
/// - 工程模式：新建文件 / 新建文件夹 / **归档** / **锁定**（#4 底栏不设删除；#8 底栏有锁定）
/// - 目录模式（epub 章节）：一个都不给——这里没有可建可删的东西
pub fn footer_buttons(mode: Mode, locked_selected: bool) -> Vec<FooterBtn> {
    footer_buttons_for(mode, locked_selected, false)
}

/// 带归档态过滤的底栏按钮表：归档根或归档文档被选中时 `hide_lock=true`，
/// 工程模式只保留 新建文件/新建目录/归档，**不出现 Lock/Unlock**；普通文档/普通文件夹仍走原四按钮。
pub fn footer_buttons_for(mode: Mode, locked_selected: bool, hide_lock: bool) -> Vec<FooterBtn> {
    match mode {
        Mode::Files => vec![FooterBtn::NewFile, FooterBtn::NewDir, FooterBtn::Delete],
        // 最新方向：工程模式恢复归档——底栏提供归档按钮（文件模式只有新建/删除）。
        Mode::Binder => {
            let mut v = vec![FooterBtn::NewFile, FooterBtn::NewDir, FooterBtn::Archive];
            if !hide_lock {
                v.push(if locked_selected { FooterBtn::Unlock } else { FooterBtn::Lock });
            }
            v
        }
        Mode::Toc => Vec::new(),
    }
}

/// 行尾那个小图标是什么（用户 #6 / #8）：归档 = 悬停才出现，锁 = 锁着就一直有。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailIcon {
    /// 工程模式悬停时出现：把文档归档进 `.orditex/archive`；文件模式不画尾标。
    Archive,
    Lock,
}

/// 行尾图标这一帧的热区（用例/截图脚本按它点）。
#[derive(Clone, Debug)]
pub struct TailHit {
    pub key: String,
    pub icon: TailIcon,
    pub rect: Rect,
}

/// 底栏这一帧的热区（用例/截图脚本共用；和 `StatusHits` 一个路子）。
#[derive(Clone, Debug)]
pub struct FooterHits {
    /// 底栏矩形（必须完全落在侧栏面板里）
    pub bar: Rect,
    /// (按钮 id, 热区矩形)
    pub buttons: Vec<(&'static str, Rect)>,
    /// 本帧悬停在哪个按钮上
    pub hover: Option<&'static str>,
    /// 本帧的 tooltip 文案（一行）
    pub hint: Option<&'static str>,
    /// 悬停底色（必须是 `theme::hover()`）
    pub hover_fill: Option<Color32>,
}

impl Default for FooterHits {
    fn default() -> Self {
        Self {
            bar: Rect::NOTHING,
            buttons: Vec::new(),
            hover: None,
            hint: None,
            hover_fill: None,
        }
    }
}

impl FooterHits {
    pub fn get(&self, id: &str) -> Option<Rect> {
        self.buttons.iter().find(|(i, _)| *i == id).map(|(_, r)| *r)
    }
    pub fn ids(&self) -> Vec<&'static str> {
        self.buttons.iter().map(|(i, _)| *i).collect()
    }
}

// ================================================================ 矢量图标

/// 底栏图标：全部**矢量自绘**（docs 4.5 条：中文字体常缺 🗑/🔒 这类字形，
/// 真机上直接是方框；`sidebar/view.rs` 的 `ICON_*` 和工具栏的矢量分支都是这个路子）。
pub fn paint_footer_icon(p: &egui::Painter, cell: Rect, btn: FooterBtn, color: Color32) {
    let s = egui::Stroke::new(1.3_f32, color);
    let c = cell.center();
    // 统一画在 16×16 的方框里：视觉重量一致，按行高 26 也放得下
    let r = Rect::from_center_size(c, Vec2::new(15.0, 15.0));
    match btn {
        FooterBtn::NewFile => {
            // 纸 + 右下角加号（纸的右下角留口，加号才不糊）
            let page = Rect::from_min_max(
                egui::pos2(r.left() + 1.0, r.top()),
                egui::pos2(r.right() - 4.0, r.bottom() - 1.0),
            );
            p.rect_stroke(page, egui::Rounding::same(1.5), s);
            for dy in [-2.0_f32, 0.5] {
                p.line_segment(
                    [
                        egui::pos2(page.left() + 2.0, page.center().y + dy),
                        egui::pos2(page.right() - 2.0, page.center().y + dy),
                    ],
                    egui::Stroke::new(1.0_f32, color),
                );
            }
            let plus = egui::pos2(r.right() - 3.0, r.bottom() - 3.0);
            p.line_segment([egui::pos2(plus.x - 3.0, plus.y), egui::pos2(plus.x + 3.0, plus.y)], s);
            p.line_segment([egui::pos2(plus.x, plus.y - 3.0), egui::pos2(plus.x, plus.y + 3.0)], s);
        }
        FooterBtn::NewDir => {
            // 文件夹（带标签）+ 右下角加号
            let body = Rect::from_min_max(
                egui::pos2(r.left(), r.top() + 3.0),
                egui::pos2(r.right() - 3.0, r.bottom() - 1.0),
            );
            p.rect_stroke(body, egui::Rounding::same(1.5), s);
            p.line_segment(
                [
                    egui::pos2(body.left(), body.top() + 2.0),
                    egui::pos2(body.left() + 5.0, body.top() + 2.0),
                ],
                s,
            );
            let plus = egui::pos2(r.right() - 3.0, r.bottom() - 3.0);
            p.line_segment([egui::pos2(plus.x - 3.0, plus.y), egui::pos2(plus.x + 3.0, plus.y)], s);
            p.line_segment([egui::pos2(plus.x, plus.y - 3.0), egui::pos2(plus.x, plus.y + 3.0)], s);
        }
        FooterBtn::Delete => {
            // 垃圾桶：盖 + 桶身 + 两条竖纹
            let lid_y = r.top() + 2.5;
            p.line_segment(
                [egui::pos2(r.left() + 2.0, lid_y), egui::pos2(r.right() - 2.0, lid_y)],
                s,
            );
            p.line_segment(
                [egui::pos2(c.x - 2.5, lid_y - 1.8), egui::pos2(c.x + 2.5, lid_y - 1.8)],
                s,
            );
            let body = Rect::from_min_max(
                egui::pos2(r.left() + 3.5, lid_y + 1.2),
                egui::pos2(r.right() - 3.5, r.bottom()),
            );
            p.line_segment([body.left_top(), egui::pos2(body.left() + 0.6, body.bottom())], s);
            p.line_segment([body.right_top(), egui::pos2(body.right() - 0.6, body.bottom())], s);
            p.line_segment([body.left_bottom(), body.right_bottom()], s);
            for dx in [-1.6_f32, 1.6] {
                p.line_segment(
                    [
                        egui::pos2(c.x + dx, lid_y + 3.2),
                        egui::pos2(c.x + dx, r.bottom() - 1.6),
                    ],
                    egui::Stroke::new(1.0_f32, color),
                );
            }
        }
        FooterBtn::Archive => {
            // 归档箱：箱体 + 盖线 + 向下的箭头（"收进去"）
            let body = Rect::from_min_max(
                egui::pos2(r.left() + 0.5, r.top() + 4.0),
                egui::pos2(r.right() - 0.5, r.bottom()),
            );
            p.rect_stroke(body, egui::Rounding::same(1.5), s);
            // 盖：箱体上沿一条稍长的横线
            p.line_segment(
                [
                    egui::pos2(body.left() - 0.8, body.top()),
                    egui::pos2(body.right() + 0.8, body.top()),
                ],
                egui::Stroke::new(1.6_f32, color),
            );
            // 箭头（收进箱子）
            p.line_segment(
                [egui::pos2(c.x, body.top() + 2.6), egui::pos2(c.x, body.bottom() - 3.6)],
                egui::Stroke::new(1.0_f32, color),
            );
            p.line_segment(
                [
                    egui::pos2(c.x - 2.4, body.bottom() - 5.6),
                    egui::pos2(c.x, body.bottom() - 3.2),
                ],
                egui::Stroke::new(1.0_f32, color),
            );
            p.line_segment(
                [
                    egui::pos2(c.x + 2.4, body.bottom() - 5.6),
                    egui::pos2(c.x, body.bottom() - 3.2),
                ],
                egui::Stroke::new(1.0_f32, color),
            );
        }
        FooterBtn::Lock | FooterBtn::Unlock => {
            // 锁：锁体 + 锁梁（解锁时锁梁右移、开口朝右上）
            let body = Rect::from_min_max(
                egui::pos2(c.x - 4.0, c.y - 1.0),
                egui::pos2(c.x + 4.0, c.y + 6.0),
            );
            p.rect_stroke(body, egui::Rounding::same(1.5), s);
            p.circle_filled(egui::pos2(c.x, c.y + 2.2), 1.3, color);
            let (cx, cy, rad) = (c.x - 1.2, c.y - 3.0, 3.2);
            let open = matches!(btn, FooterBtn::Unlock);
            let a0 = if open { -0.35 } else { 0.0 };
            let a1 = std::f32::consts::PI + if open { -0.35 } else { 0.0 };
            let n = 10;
            let mut prev: Option<egui::Pos2> = None;
            for i in 0..=n {
                let t = a0 + (a1 - a0) * (i as f32 / n as f32);
                let pt = egui::pos2(cx + rad * t.cos(), cy - rad * t.sin());
                if let Some(q) = prev {
                    p.line_segment([q, pt], s);
                }
                prev = Some(pt);
            }
            if open {
                // 解锁：锁梁右侧断开，补一小段往上翘的头
                p.line_segment(
                    [egui::pos2(cx + rad - 0.4, cy - 1.2), egui::pos2(cx + rad - 2.4, cy - 3.4)],
                    s,
                );
            }
        }
    }
}

/// 画底栏（**只在侧栏里**，宽度 = 侧栏宽度，位置 = 侧栏最下方）。
///
/// 用户 #1：这是**侧边栏的底栏**，不是页面底栏；#2：不要分隔线；
/// #9：两种模式都不许出现文字，全部图标 + 悬浮提示。
pub fn footer(ui: &mut egui::Ui, rect: Rect, h: f32, app: &mut OrditexApp) {
    if h <= 0.0 {
        return;
    }
    let painter = ui.painter_at(rect);
    let bar = Rect::from_min_size(
        egui::pos2(rect.left(), rect.bottom() - h),
        Vec2::new(rect.width(), h),
    );
    // 底栏自己的底色：和列表同一个 `theme::sidebar()`，靠位置分家，**不画分隔线**。
    painter.rect_filled(bar, egui::Rounding::ZERO, theme::sidebar());

    let zh = app.lang == crate::i18n::Lang::Zh;
    // 选中的那一行锁没锁：决定第 4 个按钮是「锁定」还是「解锁」
    // 归档没有锁定概念：选中归档根或归档里的文档时，底栏不出现 Lock/Unlock（普通节点仍按原锁定态切换）。
    let archive_selected = app
        .sidebar
        .selected
        .as_ref()
        .map(|k| {
            app.sidebar.rows.iter().find(|r| &r.key == k).map(|r| r.archived || r.kind == RowKind::Archive).unwrap_or(false)
                || orditex_store::project::is_archived_path(k)
        })
        .unwrap_or(false);
    let locked_selected = !archive_selected
        && app
            .sidebar
            .selected
            .as_ref()
            .and_then(|k| app.project.as_ref().map(|p| p.is_locked(k)))
            .unwrap_or(false);
    let buttons = footer_buttons_for(app.sidebar.mode(), locked_selected, archive_selected);
    let mut hits = FooterHits { bar, ..Default::default() };
    if buttons.is_empty() {
        app.sidebar.footer_hits = hits;
        return;
    }
    let cw = bar.width() / buttons.len() as f32;
    // 按钮画成方形的图标格：横向均分，垂直居中
    let side = h.min(cw) - 4.0;
    let mut clicked: Option<FooterBtn> = None;
    for (i, btn) in buttons.iter().enumerate() {
        let cell = Rect::from_center_size(
            egui::pos2(bar.left() + cw * (i as f32 + 0.5), bar.center().y),
            Vec2::new(cw, h),
        );
        let icon_rect = Rect::from_center_size(cell.center(), Vec2::new(side.max(18.0), side.max(18.0)));
        let resp = a11y::interact(
            ui,
            cell,
            egui::Id::new(("sb_footer", btn.id())),
            Sense::click(),
            Role::Button,
            btn.hint(zh),
        );
        if resp.hovered() {
            painter.rect_filled(
                icon_rect.shrink(1.0),
                egui::Rounding::same(theme::RADIUS_SMALL),
                theme::hover(),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            hits.hover = Some(btn.id());
            hits.hint = Some(btn.hint(zh));
            hits.hover_fill = Some(theme::hover());
        }
        let color = if resp.hovered() { theme::ink() } else { theme::ink_dim() };
        paint_footer_icon(&painter, cell, *btn, color);
        // 悬浮提示：**只说做什么**（用户 #10）
        let resp = resp.on_hover_text(btn.hint(zh));
        if resp.clicked() {
            clicked = Some(*btn);
        }
        hits.buttons.push((btn.id(), cell));
    }
    app.sidebar.footer_hits = hits;
    if let Some(btn) = clicked {
        run_footer(ui, app, btn);
    }
}

/// 底栏按钮按下去做什么。
pub fn run_footer(ui: &mut egui::Ui, app: &mut OrditexApp, btn: FooterBtn) {
    match btn {
        FooterBtn::NewFile | FooterBtn::NewDir => {
            let is_dir = matches!(btn, FooterBtn::NewDir);
            if let Some(path) = new_entry(app, is_dir) {
                if !is_dir {
                    if let Some(doc) = crate::app::Document::from_path(path) {
                        app.docs.push(doc);
                        app.active = app.docs.len() - 1;
                    }
                }
                app.sidebar.invalidate();
            }
        }
        FooterBtn::Delete => {
            // 删除一律先问一次（和归档区的「清空归档 / 删除」同一张卡片）
            if let Some(key) = app.sidebar.selected.clone() {
                if let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key).cloned() {
                    ask_confirm(app, ConfirmKind::DeleteRow(row.key.clone()), ui.input(|i| i.time));
                }
            }
        }
        FooterBtn::Archive => {
            if let Some(key) = app.sidebar.selected.clone() {
                archive_row(app, &key, ui.input(|i| i.time));
            }
        }
        FooterBtn::Lock | FooterBtn::Unlock => {
            if let Some(key) = app.sidebar.selected.clone() {
                let locked = matches!(btn, FooterBtn::Lock);
                set_locked(app, &key, locked, ui.input(|i| i.time));
            }
        }
    }
}

/// 在浏览根里造一个不重名的文件/文件夹（工程模式下就是工程根）。
pub fn new_entry(app: &mut OrditexApp, is_dir: bool) -> Option<std::path::PathBuf> {
    new_entry_at(app, is_dir, None)
}

/// 在指定的行文件夹里新建（右键文件夹→新建文件/文件夹）；不传则沿用底栏默认根。
pub fn new_entry_at(app: &mut OrditexApp, is_dir: bool, base: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let root = if let Some(b) = base {
        b.to_path_buf()
    } else {
        match app.sidebar.mode() {
            Mode::Binder => app.project.as_ref().map(|p| p.root().to_path_buf()),
            _ => app.sidebar.browse.clone(),
        }
        .or_else(|| app.sidebar.browse.clone())
        .or_else(|| app.sidebar_root())?
    };
    let mut path = root.join(if is_dir { "新建文件夹" } else { "未命名.md" });
    let mut n = 0u32;
    while path.exists() && n < 999 {
        n += 1;
        path = root.join(if is_dir {
            format!("新建文件夹 {n}")
        } else {
            format!("未命名 {n}.md")
        });
    }
    let res = if is_dir {
        std::fs::create_dir(&path).map(|_| ())
    } else {
        std::fs::write(&path, b"").map(|_| ())
    };
    match res {
        Ok(()) => {
            app.sidebar.invalidate();
            if app.project.is_some() {
                rescan_project(app);
            }
            Some(path)
        }
        Err(e) => {
            app.last_error = Some(format!("新建失败：{e}"));
            None
        }
    }
}

/// F5 / explicit sidebar refresh: merge new files from disk and forget externally deleted folders (except
/// paths holding unsaved dirty tabs). In Files mode just invalidate the listing.
pub fn refresh_sidebar_from_disk(app: &mut OrditexApp) {
    let Some(project) = app.project.as_mut() else { app.sidebar.invalidate(); return; };
    if let Err(e) = project.rescan() { app.last_error = Some(format!("刷新失败：{e}")); return; }
    let protected: Vec<String> = app.docs.iter().filter(|d| d.dirty).filter_map(|d| d.path.as_ref().and_then(|p| OrditexApp::rel_in_project(project.root(), p))).collect();
    let added = !project.report().added.is_empty();
    let removed = project.forget_missing_folders_except(&protected);
    // 明确刷新是同步点：rescan 为保留用户元数据不会重算既有节点字数；这里只对磁盘现值重算元数据，
    // 不读入/覆盖未保存缓冲、不建快照、不逐帧扫描。缺失/超过计字上限的文件保留旧值。
    let words_changed = project.refresh_word_counts();
    if removed > 0 || added || words_changed > 0 {
        if let Err(e) = project.save_if_dirty() { app.last_error = Some(format!("清单落盘失败：{e}")); }
    }
    app.sidebar.invalidate();
    if app.board_open { app.board_sync(true); }
}

/// Lightweight event-based refresh for the Cards view: check manifest folders against disk and drop only
/// disappeared directory subtrees. No full rescan/write when nothing changed (keeps missing-doc warnings).
pub fn refresh_board_from_disk(app: &mut OrditexApp) {
    let Some(project) = app.project.as_mut() else { return; };
    let protected: Vec<String> = app.docs.iter().filter(|d| d.dirty).filter_map(|d| d.path.as_ref().and_then(|p| OrditexApp::rel_in_project(project.root(), p))).collect();
    let removed = project.forget_missing_folders_except(&protected);
    if removed > 0 {
        if let Err(e) = project.save_if_dirty() { app.last_error = Some(format!("清单落盘失败：{e}")); }
        app.sidebar.invalidate();
        app.board_sync(true);
    }
}

/// 重新与磁盘合并 + 落盘（归档/锁定/新建之后都要走这一下，manifest 才是真源）。
pub fn rescan_project(app: &mut OrditexApp) {
    let Some(project) = app.project.as_mut() else { return };
    if let Err(e) = project.rescan() {
        app.last_error = Some(format!("重新扫描失败：{e}"));
        return;
    }
    if let Err(e) = project.save_if_dirty() {
        app.last_error = Some(format!("清单落盘失败：{e}"));
    }
    app.sidebar.invalidate();
}

// ================================================================ 动作

fn toast(app: &mut OrditexApp, msg: impl Into<String>, now: f64) {
    app.sidebar.toast(msg, now);
}

/// 把打开着的文档从旧路径挪到新路径（归档/文件夹改名会让文件或其父目录搬家，标签页不能指向不存在的老路径）。
/// 路径按组件做前缀映射：改名普通文件命中它本身，改名文件夹同时重定位其中所有已打开的文档与后台会话。
pub(crate) fn retarget_open_docs(app: &mut OrditexApp, old: &std::path::Path, new: &std::path::Path) {
    app.board_favorite_retarget(old, new);
    let mapped = |path: &std::path::Path| -> Option<std::path::PathBuf> {
        if path == old { return Some(new.to_path_buf()); }
        let rest = path.strip_prefix(old).ok()?;
        if rest.as_os_str().is_empty() { Some(new.to_path_buf()) } else { Some(new.join(rest)) }
    };
    let mut errors: Vec<String> = Vec::new();
    for d in app.docs.iter_mut() {
        if let Some(np) = d.path.as_deref().and_then(mapped) {
            // F-重命名WAL：文件/文件夹改名或移动后，标签路径只是显示；DocIo 的锁、WAL key、基准哈希必须
            // 一起迁到新路径。以前只改 path+refresh_stamp，旧 doc_key 下的 WAL 留在原名，之后同名新文件
            // 会读到旧基准 → replay_err「WAL 所基于的磁盘版本已变化」并永久拒绝保存。
            // save_as_commit 会：把当前内存正文（含未保存修改）原子写到新路径、收尾旧 WAL/锁、以新路径
            // 重新绑定 io（新 doc_key 按工程相对路径）。成功后 dirty=false，内容不丢。
            match d.save_as_commit(&np) {
                Ok(()) => {
                    if let Some(name) = np.file_name() { d.title = name.to_string_lossy().into_owned(); }
                }
                Err(e) => {
                    errors.push(format!("{}：{e}", np.display()));
                    // 保存失败也不能把标签指回已不存在的旧路径；保留内存正文/脏标记，后续可重试保存。
                    d.path = Some(np.clone());
                    if let Some(name) = np.file_name() { d.title = name.to_string_lossy().into_owned(); }
                    d.io.refresh_stamp(&np);
                }
            }
        }
    }
    for w in app.detached.iter_mut() {
        if let Some(np) = w.doc.path.as_deref().and_then(mapped) {
            match w.doc.save_as_commit(&np) {
                Ok(()) => {
                    if let Some(name) = np.file_name() { w.doc.title = name.to_string_lossy().into_owned(); }
                }
                Err(e) => {
                    errors.push(format!("{}：{e}", np.display()));
                    w.doc.path = Some(np.clone());
                    if let Some(name) = np.file_name() { w.doc.title = name.to_string_lossy().into_owned(); }
                    w.doc.io.refresh_stamp(&np);
                }
            }
        }
    }
    if !errors.is_empty() {
        app.last_error = Some(format!("文档已改名/移动，但同步保存到新路径失败（内容仍保留在当前标签重试保存）：{}", errors.join("；")));
    }
    if let Some(swap) = app.sidebar_nav_swap.as_mut() {
        if let Some(np) = mapped(&swap.path) { swap.path = np; }
    }
}

/// 归档一份文档（用户 #6：悬停图标点一下 / 右键菜单都走这里）。
pub fn archive_row(app: &mut OrditexApp, key: &str, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    if app.project.is_none() {
        app.last_error = Some(if zh { "先打开一个工程".into() } else { "No project open".to_string() });
        return false;
    }
    if orditex_store::project::is_archived_path(key) {
        app.last_error = Some(if zh { "这份文档已经在归档里".into() } else { "This document is already archived".to_string() });
        return false;
    }
    // 先在 manifest 里确认这一行是能归档的文档
    let (ok, why) = {
        let p = app.project.as_ref().expect("project");
        match p.node(key) {
            None => (false, if zh { "找不到这一项".to_string() } else { "Not found".to_string() }),
            Some(n) if n.meta.locked => (
                false,
                if zh {
                    "这份文档已锁定，先解锁才能归档".to_string()
                } else {
                    "Locked: unlock before archiving".to_string()
                },
            ),
            Some(n) if !matches!(n.kind, orditex_core::layout::NodeKind::Doc | orditex_core::layout::NodeKind::Folder) => (
                false,
                if zh { "只有文档或普通文件夹能归档".to_string() } else { "Only documents and ordinary folders can be archived".to_string() },
            ),
            Some(_) => (true, String::new()),
        }
    };
    if !ok {
        app.last_error = Some(why.clone());
        toast(app, why, now);
        return false;
    }
    let old_abs = app.project.as_ref().map(|p| p.root().join(key.replace('/', std::path::MAIN_SEPARATOR_STR)));
    let res = app.project.as_mut().expect("project").archive(key);
    match res {
        Ok(new_rel) => {
            let new_abs = app
                .project
                .as_ref()
                .and_then(|p| p.doc_path(&new_rel).ok());
            if let (Some(o), Some(n)) = (old_abs, new_abs) {
                retarget_open_docs(app, &o, &n);
            }
            rescan_project(app);
            app.sidebar.selected = Some(new_rel);
            app.sidebar.invalidate();
            toast(
                app,
                if zh { "已归档".to_string() } else { "Archived".to_string() },
                now,
            );
            true
        }
        Err(e) => {
            app.last_error = Some(format!("归档失败：{e}"));
            false
        }
    }
}

/// 把归档文档拖出还原到指定普通目录（`None` = 工程根）。成功：文件真实移位、manifest 脱离归档并追加到目标父节点末尾、
/// origins 清理、旧空目录收掉、已开标签 retarget、rescan/保存、目标文件夹展开、选中新位置。
/// 失败（尤其目标同名冲突）：底层零改动，这里只给可见错误/提示，不覆盖任何已有文件。
pub fn restore_archived_to_drop(app: &mut OrditexApp, key: &str, dest_dir: Option<&str>, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else {
        app.last_error = Some(if zh { "先打开一个工程".into() } else { "No project open".to_string() });
        return false;
    };
    let old_abs = root.join(key.replace('/', std::path::MAIN_SEPARATOR_STR));
    let res = app.project.as_mut().expect("project").restore_archived_to(key, dest_dir);
    match res {
        Ok(rest) => {
            let new_abs = root.join(rest.path.replace('/', std::path::MAIN_SEPARATOR_STR));
            if old_abs != new_abs {
                retarget_open_docs(app, &old_abs, &new_abs);
            }
            app.last_error = None;
            rescan_project(app);
            if let Some(dir) = dest_dir {
                if !dir.is_empty() {
                    app.sidebar.expanded.insert(dir.to_string());
                }
            }
            app.sidebar.selected = Some(rest.path.clone());
            app.sidebar.invalidate();
            toast(
                app,
                if zh { format!("已从归档还原到 {}", rest.path) } else { format!("Restored from Archive to {}", rest.path) },
                now,
            );
            true
        }
        Err(e) => {
            let msg = if zh { format!("无法从归档还原：{e}") } else { format!("Could not restore from Archive: {e}") };
            app.last_error = Some(msg.clone());
            toast(app, msg, now);
            false
        }
    }
}

/// 锁 / 解锁一份文档（用户 #8）。锁上之后：不能编辑、不能归档。
pub fn set_locked(app: &mut OrditexApp, key: &str, locked: bool, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    if app.project.is_none() {
        app.last_error = Some(if zh { "先打开一个工程".into() } else { "No project open".to_string() });
        return false;
    }
    let archive_target = {
        let p = app.project.as_ref().expect("project");
        orditex_store::project::is_archived_path(key)
            || p.node(key).map(|n| n.meta.archived).unwrap_or(false)
            || app.sidebar.rows.iter().find(|r| r.key == key).map(|r| r.archived || r.kind == RowKind::Archive).unwrap_or(false)
    };
    if archive_target {
        let msg = if zh {
            "归档中的内容没有锁定状态，不能锁定或解锁".to_string()
        } else {
            "Archived items have no lock state and cannot be locked or unlocked".to_string()
        };
        app.last_error = Some(msg.clone());
        toast(app, msg, now);
        return false;
    }
    let root = app.project.as_ref().expect("project").root().to_path_buf();
    let abs = app.project.as_ref().expect("project").doc_path(key).ok();
    // ARCH-M03：先改内存并尝试落盘；写盘失败立即把内存锁定态回滚并从磁盘重载，绝不更新 docs/detached 或报成功。
    let outcome: Result<(), (bool, orditex_core::OrditexError)> = {
        let project = app.project.as_mut().expect("project");
        match project.set_locked(key, locked) {
            Err(e) => Err((false, e)),
            Ok(()) => match project.save_if_dirty() {
                Ok(_) => Ok(()),
                Err(e) => { let _ = project.set_locked(key, !locked); Err((true, e)) }
            },
        }
    };
    match outcome {
        Ok(()) => {
            if let Some(abs) = abs {
                for d in app.docs.iter_mut() { if d.path.as_deref() == Some(abs.as_path()) { d.locked = locked; } }
                for w in app.detached.iter_mut() { if w.doc.path.as_deref() == Some(abs.as_path()) { w.doc.locked = locked; } }
            }
            app.last_error = None;
            app.sidebar.invalidate();
            toast(app, if locked { if zh { "已锁定".to_string() } else { "Locked".to_string() } } else if zh { "已解锁".to_string() } else { "Unlocked".to_string() }, now);
            true
        }
        Err((wrote_disk, e)) => {
            if wrote_disk { if let Ok(fresh) = orditex_store::Project::open(&root) { app.project = Some(fresh); } }
            let msg = if zh { format!("{}未生效：工程清单写盘失败（{e}）。文档保持原来的锁定状态，未改动正文。", if locked { "锁定" } else { "解锁" }) } else { format!("{} did not take effect: writing the project manifest failed ({e}). The document keeps its previous lock state; no text was changed.", if locked { "Lock" } else { "Unlock" }) };
            app.last_error = Some(msg.clone());
            toast(app, msg, now);
            app.sidebar.invalidate();
            false
        }
    }
}

/// 这一行若属于当前工程的 manifest，返回它的工程相对路径（`/` 分隔）。
///
/// - 工程模式（Binder）：`key` 本身就是 manifest 相对路径；
/// - 文件模式但开着工程：行的 `path` 是绝对路径，换算成相对工程根的路径，且**只有 manifest
///   认得的节点**才算工程的（散落在工程目录里、还没登记的杂项文件仍按文件模式直接删）；
/// - 归档文件夹本身不是普通目录（它有自己的「清空归档 / 删除」）、目录模式、没工程 → `None`。
fn project_trash_rel(app: &OrditexApp, key: &str) -> Option<String> {
    let project = app.project.as_ref()?;
    match app.sidebar.mode() {
        Mode::Binder => {
            let rel = key.replace('\\', "/");
            if rel.is_empty() || orditex_store::project::is_archive_path(&rel) {
                return None;
            }
            if let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key) {
                if !matches!(row.kind, RowKind::Doc | RowKind::Folder | RowKind::External | RowKind::Missing) {
                    return None;
                }
            }
            if project.node(&rel).is_none() {
                return None;
            }
            Some(rel)
        }
        // 最新方向：工程模式归档在 Binder；文件模式（即使还开着工程）一律走普通文件删除 + 应用内撤销。
        Mode::Files => None,
        Mode::Toc => None,
    }
}

/// 侧栏一行对应的真实绝对路径（Files 页键可能是相对浏览根/子目录；优先用行自带绝对 path）。
fn sidebar_row_abs(app: &OrditexApp, key: &str) -> Option<std::path::PathBuf> {
    if let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key) {
        if let Some(p) = row.path.as_ref() {
            if p.is_absolute() { return Some(p.clone()); }
            let base = app.sidebar.browse.clone().or_else(|| app.sidebar_root())?;
            return Some(base.join(p));
        }
    }
    let kp = std::path::Path::new(key);
    if kp.is_absolute() { return Some(kp.to_path_buf()); }
    let base = app.sidebar.browse.clone().or_else(|| app.sidebar_root())?;
    Some(base.join(key.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// PROJ-M03/M04：把任意投影（Binder 或 Files）的侧栏行归一到当前工程的受管相对路径。
/// 只有 manifest 登记节点或归档区路径才算受管；工程目录里未登记的散项仍按普通文件处理。
pub(crate) fn managed_project_rel(app: &OrditexApp, key: &str) -> Option<String> {
    let p = app.project.as_ref()?;
    match app.sidebar.mode() {
        Mode::Binder => {
            let rel = key.replace('\\', "/").trim_end_matches('/').to_string();
            if rel.is_empty() { return None; }
            if p.node(&rel).is_some() || orditex_store::project::is_archived_path(&rel) { Some(rel) } else { None }
        }
        Mode::Files => {
            let abs = sidebar_row_abs(app, key)?;
            let rel = crate::app::OrditexApp::rel_in_project(p.root(), &abs)?;
            if rel.is_empty() { return None; }
            if p.node(&rel).is_some() || orditex_store::project::is_archived_path(&rel) { Some(rel) } else { None }
        }
        Mode::Toc => None,
    }
}

/// ARCH-M01：归档永久删除/清空成功后，把两个窗口里指向已删归档文件的标签转为无路径的未保存草稿。
/// 保留用户内存里的文字；清掉普通保存路径，任何 Ctrl+S/自动保存都不可能写回已删除的 `.orditex/archive/...` 复活孤儿。
fn orphan_deleted_archive_tabs(app: &mut OrditexApp, root: &std::path::Path, abs: &std::path::Path, whole_archive: bool) -> usize {
    let archive_dir = root.join(OrditexStoreProjectArchiveDir);
    let hit = |p: &std::path::Path| -> bool {
        if whole_archive { p.starts_with(&archive_dir) } else { p == abs || std::fs::canonicalize(p).ok().zip(std::fs::canonicalize(abs).ok()).map(|(a, b)| a == b).unwrap_or(false) }
    };
    fn orphan(doc: &mut crate::app::Document) -> bool {
        if doc.stitch.is_some() { return false; }
        doc.path = None; doc.dirty = true; doc.locked = false; doc.readonly = false; doc.save_error = None; doc.io = crate::io::DocIo::scratch(); true
    }
    let mut n = 0usize;
    for d in app.docs.iter_mut() { if d.path.as_deref().map(&hit).unwrap_or(false) && orphan(d) { n += 1; } }
    for w in app.detached.iter_mut() { if w.doc.path.as_deref().map(&hit).unwrap_or(false) && orphan(&mut w.doc) { n += 1; } }
    n
}
const OrditexStoreProjectArchiveDir: &str = ".orditex/archive";

/// ARCH-M02 GUI 侧补偿：破坏性归档操作前快照整个归档目录（含 origins 元数据），失败时把仍缺失的原文件还原。
struct ArchiveSnapshot { files: Vec<(std::path::PathBuf, Vec<u8>)>, origins: Option<Vec<u8>> }
fn snapshot_dir_files(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, Vec<u8>)>) -> std::io::Result<()> {
    if !dir.exists() { return Ok(()); }
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() { snapshot_dir_files(&p, out)?; } else if p.is_file() { out.push((p.clone(), std::fs::read(&p)?)); }
    }
    Ok(())
}
fn take_archive_snapshot(app: &mut OrditexApp) -> Option<ArchiveSnapshot> {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let root = app.project.as_ref()?.root().to_path_buf();
    let mut files = Vec::new();
    if let Err(e) = snapshot_dir_files(&root.join(OrditexStoreProjectArchiveDir), &mut files) {
        app.last_error = Some(if zh { format!("归档操作未开始：无法读取归档备份快照（{e}）。没有删除任何文件。") } else { format!("Archive operation did not start: could not snapshot files for rollback ({e}). Nothing was deleted.") });
        return None;
    }
    let op = root.join(".orditex/archive-origins.json");
    let origins = if op.is_file() { match std::fs::read(&op) { Ok(b) => Some(b), Err(e) => { app.last_error = Some(format!("归档操作未开始：无法备份 origins（{e}）。没有删除任何文件。")); return None; } } } else { None };
    Some(ArchiveSnapshot { files, origins })
}
fn restore_archive_snapshot(root: &std::path::Path, snap: &ArchiveSnapshot) -> Vec<String> {
    let mut errors = Vec::new();
    for (p, bytes) in &snap.files {
        if !p.starts_with(root) { continue; } // 绝不写到工程根之外
        if p.exists() { continue; }
        if let Some(parent) = p.parent() { if let Err(e) = std::fs::create_dir_all(parent) { errors.push(format!("{}: {e}", p.display())); continue; } }
        if let Err(e) = std::fs::write(p, bytes) { errors.push(format!("{}: {e}", p.display())); }
    }
    if let Some(orig) = &snap.origins {
        let op = root.join(".orditex/archive-origins.json");
        if let Some(parent)=op.parent(){ let _=std::fs::create_dir_all(parent); }
        if let Err(e) = std::fs::write(&op, orig) { errors.push(format!("{}: {e}", op.display())); }
    }
    errors
}
fn reopen_project_disk(app: &mut OrditexApp, root: &std::path::Path) -> bool {
    match orditex_store::Project::open(root) { Ok(fresh) => { app.project = Some(fresh); app.sidebar.invalidate(); true }, Err(_) => false }
}

/// 工程里的节点删除 = 移进回收站（F-24）：move_to_trash → 落盘 → 关标签 → rescan → toast。
/// 原件此时在 `.orditex/trash/<id>/payload/…`，原位置不再有它；回收站面板里可以恢复。
fn delete_row_to_trash(app: &mut OrditexApp, rel: &str, row_key: &str, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else { return false };
    let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    // 先挡两类存储层也会拒绝的情况：自己先判断，中文 / 英文都能说清「为什么」和「怎么修」
    if let Some(node) = app.project.as_ref().and_then(|p| p.node(rel)) {
        if node.meta.locked {
            app.last_error = Some(if zh {
                "没有删除：这份文档已锁定。先解锁，再删除。".to_string()
            } else {
                "Couldn't delete it: the document is locked. Unlock it first.".to_string()
            });
            return false;
        }
        if node.meta.archived || orditex_store::project::is_archived_path(rel) {
            app.last_error = Some(if zh {
                "没有删除：归档区里的文档不进回收站。先用右键「还原到原位置」把它还原成正文，再删除。".to_string()
            } else {
                "Couldn't delete it: archived docs don't go to the trash. Use \"Restore to original location\" first, then delete it.".to_string()
            });
            return false;
        }
    }
    let entry = match app.project.as_mut().expect("project").move_to_trash(rel, None) {
        Ok(e) => e,
        Err(e) => {
            let why = crate::ui::trash::error_reason(&e, zh);
            app.last_error = Some(if zh {
                format!("没有删除，没能移到回收站：{why}")
            } else {
                format!("Couldn't move it to the trash: {why}.")
            });
            return false;
        }
    };
    // 清单落盘（rescan_project 里还会再 save_if_dirty 一次，失败会在那里留 last_error）
    if let Err(e) = app.project.as_mut().expect("project").save_if_dirty() {
        let why = crate::ui::trash::error_reason(&e, zh);
        app.last_error = Some(if zh {
            format!("文件已移到回收站，但工程清单没写进磁盘：{why}")
        } else {
            format!("The file went to the trash, but the project manifest couldn't be saved: {why}")
        });
    }
    // 关掉指向被删文件（或文件夹子树）的标签：文件已经不在了，留着只会让「保存」写回幽灵路径
    let is_folder = entry.kind == orditex_store::TrashKind::Folder;
    app.docs.retain(|d| match d.path.as_deref() {
        Some(p) if is_folder => !p.starts_with(&abs),
        Some(p) => p != abs.as_path(),
        None => true,
    });
    if app.docs.is_empty() {
        app.docs.push(crate::app::Document::untitled(app.lang));
    }
    app.active = app.active.min(app.docs.len().saturating_sub(1));
    // 选中的若是被删的这一项（或文件夹里的某一项）就清空选中
    if let Some(sel) = app.sidebar.selected.as_deref() {
        let subtree = format!("{rel}/");
        let subtree_row = format!("{row_key}/");
        if sel == row_key || sel == rel || (is_folder && (sel.starts_with(&subtree) || sel.starts_with(&subtree_row))) {
            app.sidebar.selected = None;
        }
    }
    rescan_project(app);
    app.sidebar.invalidate();
    // 回收站面板缓存失效：下次打开重新读盘
    app.trash_entries = None;
    toast(app, if zh { "已移到回收站".to_string() } else { "Moved to trash".to_string() }, now);
    true
}

/// 从归档中右键删除一份文档：先快照，再删文件，最后摘 manifest 并落盘；任一步失败补偿回滚，不伪成功（ARCH-M01/M02）。
fn delete_archived_doc(app: &mut OrditexApp, key: &str, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else { return false; };
    let abs = root.join(key.replace('/', std::path::MAIN_SEPARATOR_STR));
    let before_manifest = app.project.as_ref().and_then(|p| p.node(key).cloned());
    if before_manifest.is_none() { app.last_error = Some(if zh { "归档里找不到这份文档".into() } else { "Not found in the archive".to_string() }); return false; }
    let Some(snap) = take_archive_snapshot(app) else { return false; };
    fn drop_node(nodes: &mut Vec<orditex_core::layout::ManifestNode>, key: &str) -> bool {
        if let Some(pos) = nodes.iter().position(|n| n.path == key) { nodes.remove(pos); return true; }
        for n in nodes.iter_mut() { if drop_node(&mut n.children, key) { return true; } }
        false
    }
    // 先删磁盘文件（有快照可还原）；失败时 manifest 尚未改。
    if abs.is_file() {
        if let Err(e) = std::fs::remove_file(&abs) {
            app.last_error = Some(if zh { format!("删除归档文档失败：{e}；清单与其它归档文件未改动") } else { format!("Could not delete archived document: {e}; manifest and other archived files were not changed") });
            return false;
        }
    }
    let outcome: Result<(), orditex_core::OrditexError> = (|| {
        let p = app.project.as_mut().expect("project");
        if !drop_node(&mut p.manifest_mut().roots, key) { return Err(orditex_core::OrditexError::general("归档里找不到这份文档")); }
        p.save_if_dirty().map(|_| ())
    })();
    if let Err(e) = outcome {
        let restore_errs = restore_archive_snapshot(&root, &snap);
        let reopened = reopen_project_disk(app, &root);
        let mut msg = if zh { format!("删除归档文档失败（manifest 未写入）：{e}；已尝试恢复原归档文件与清单") } else { format!("Could not delete archived document (manifest not written): {e}; attempted to restore archived files and manifest") };
        if !restore_errs.is_empty() { msg.push_str(&format!("；未能恢复：{}", restore_errs.join("; "))); }
        if !reopened { msg.push_str("；磁盘工程清单未能重载，请重开工程核对"); }
        app.last_error = Some(msg);
        return false;
    }
    let orphaned = orphan_deleted_archive_tabs(app, &root, &abs, false);
    if app.docs.is_empty() { app.docs.push(crate::app::Document::untitled(app.lang)); }
    app.active = app.active.min(app.docs.len().saturating_sub(1));
    if app.sidebar.selected.as_deref() == Some(key) { app.sidebar.selected = None; }
    rescan_project(app);
    app.sidebar.invalidate();
    let mut msg = if zh { "已从归档删除".to_string() } else { "Deleted from archive".to_string() };
    if orphaned > 0 { msg.push_str(&if zh { format!("；{orphaned} 个已打开标签转为未保存草稿，不会写回已删除文件") } else { format!("; {orphaned} open tab(s) became unsaved drafts and will not write back to the deleted file") }); }
    toast(app, msg, now);
    true
}

/// 删除一个文件/文件夹。
/// - 工程 Binder：归档文档走 delete_archived_doc；普通节点按既有 move_to_trash 兼容逻辑（GUI 不再暴露普通删除）。
/// - 文件模式（以及目录模式下非工程节点）：普通文件系统删除；普通文件删除前把原字节读进内存，成功后登记应用内撤销一次，
///   不创建任何 in-app 回收站目录、不调用系统回收站。失败原件不动。
pub fn delete_row(app: &mut OrditexApp, key: &str, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    // PROJ-M03：开着工程时的 Files 页也是工程的投影，受管节点（锁定/归档/普通）绝不能落入普通文件删除绕过保护。
    if app.project.is_some() && app.sidebar.mode() == Mode::Files {
        if let Some(rel) = managed_project_rel(app, key) {
            let p = app.project.as_ref().expect("project");
            let archived = orditex_store::project::is_archived_path(&rel) || p.node(&rel).map(|n| n.meta.archived).unwrap_or(false);
            let locked = p.is_locked(&rel);
            let msg = if archived { if zh { "不能从「文件」页删除受管归档稿：请在 Binder 的归档节点里按归档流程处理。文件与清单均未改动。".to_string() } else { "Managed archived documents cannot be deleted from the Files view. Use the Archive node in the Binder; nothing was changed.".to_string() } }
                else if locked { if zh { "没有删除：这份受管文档已锁定。请先在 Binder 解锁，不能从「文件」页绕过工程锁。文件与清单均未改动。".to_string() } else { "Not deleted: this managed document is locked. Unlock it in the Binder first; the Files view cannot bypass project locks. Nothing was changed.".to_string() } }
                else { if zh { "「文件」页不能直接删除工程受管文档：请回到 Binder 按工程保护流程处理，以免绕过归档/回收站与清单同步。文件与清单均未改动。".to_string() } else { "Project-managed documents cannot be deleted directly from the Files view. Use the Binder so archive/project protection and manifest stay in sync. Nothing was changed.".to_string() } };
            app.last_error = Some(msg.clone()); toast(app, msg, now); return false;
        }
    }
    if app.project.is_some()
        && app.sidebar.mode() == Mode::Binder
        && orditex_store::project::is_archived_path(key)
        && key.replace('\\', "/").trim_end_matches('/') != orditex_store::Project::archive_root()
    {
        return delete_archived_doc(app, key, now);
    }
    if let Some(rel) = project_trash_rel(app, key) {
        return delete_row_to_trash(app, &rel, key, now);
    }
    if app.project.is_some() && app.sidebar.mode() == Mode::Binder {
        app.last_error = Some(if zh {
            "这一项不能直接删除：请对归档文件夹右键「清空归档 / 删除」，或对归档中的文档右键删除。".to_string()
        } else {
            "This item can't be deleted here. Right-click the Archive folder for Clear archive / Delete, or right-click an archived document.".to_string()
        });
        return false;
    }
    // ---- 文件模式：普通删除 + 应用内撤销一次 ----
    let Some(root) = app.sidebar.browse.clone().or_else(|| app.sidebar_root()) else {
        app.last_error = Some(if zh { "还没有打开文件夹".into() } else { "No folder open".to_string() });
        return false;
    };
    let rel = key.replace('\\', "/");
    let path = if let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key) {
        row.path.clone().unwrap_or_else(|| root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)))
    } else {
        root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
    };
    let backup = if path.is_file() {
        match std::fs::read(&path) {
            Ok(b) => Some(b),
            Err(e) => {
                app.last_error = Some(if zh { format!("删除失败，读不到原文件：{e}") } else { format!("Delete failed; could not read original file: {e}") });
                return false;
            }
        }
    } else { None };
    let res = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    match res {
        Ok(()) => {
            let can_undo = backup.is_some() && (app.project.is_none() || app.sidebar.mode() == Mode::Files);
            if can_undo {
                app.deleted_file_undo = backup.map(|bytes| crate::app::DeletedFileUndo { path: path.clone(), bytes });
            } else {
                app.deleted_file_undo = None;
            }
            app.docs.retain(|d| d.path.as_deref() != Some(path.as_path()));
            if app.docs.is_empty() {
                app.docs.push(crate::app::Document::untitled(app.lang));
            }
            app.active = app.active.min(app.docs.len().saturating_sub(1));
            if app.sidebar.selected.as_deref() == Some(key) {
                app.sidebar.selected = None;
            }
            rescan_project(app);
            app.sidebar.invalidate();
            let msg = if can_undo {
                if zh { "已删除 · Ctrl+Z 可撤销".to_string() } else { "Deleted · Ctrl+Z to undo".to_string() }
            } else if zh { "已删除".to_string() } else { "Deleted".to_string() };
            toast(app, msg, now);
            true
        }
        Err(e) => {
            app.last_error = Some(if zh { format!("删除失败：{e}") } else { format!("Delete failed: {e}") });
            false
        }
    }
}
/// 清空归档（保留归档文件夹）。ARCH-M01/M02：成功才把打开的归档标签转孤稿；失败按快照补偿恢复已删文件与磁盘清单，绝不伪成功。
pub fn clear_archive(app: &mut OrditexApp, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else { return false; };
    let Some(snap) = take_archive_snapshot(app) else { return false; };
    let outcome: Result<(usize, Option<orditex_core::OrditexError>), orditex_core::OrditexError> = {
        let project = app.project.as_mut().expect("project");
        match project.clear_archive() {
            Err(e) => Err(e),
            Ok(n) => match project.save_if_dirty() { Ok(_) => Ok((n, None)), Err(e) => Ok((n, Some(e))) },
        }
    };
    match outcome {
        Ok((n, None)) => {
            let orphaned = orphan_deleted_archive_tabs(app, &root, &root.join(OrditexStoreProjectArchiveDir), true);
            app.trash_entries = None;
            app.sidebar.invalidate();
            let mut msg = if zh { format!("归档已清空（{n} 份）") } else { format!("Archive cleared ({n})") };
            if orphaned > 0 { msg.push_str(&if zh { format!("；{orphaned} 个已打开标签转为未保存草稿，不会写回已删除文件") } else { format!("; {orphaned} open tab(s) became unsaved drafts and will not write back to deleted files") }); }
            toast(app, msg, now);
            true
        }
        other => {
            let (why, during_save) = match other { Ok((_, Some(e))) => (format!("{e}"), true), Err(e) => (format!("{e}"), false), Ok((_, None)) => unreachable!() };
            let restore_errs = restore_archive_snapshot(&root, &snap);
            let reopened = reopen_project_disk(app, &root);
            let mut msg = if during_save { if zh { format!("清空归档未生效：工程清单写盘失败（{why}）。已尝试恢复所有已删除的归档文件与原清单。") } else { format!("Clearing the archive did not take effect: saving the manifest failed ({why}). Attempted to restore every deleted archived file and the previous manifest.") } } else { if zh { format!("清空归档失败：{why}。已尝试恢复先前已删除的归档文件，清单保持原样。") } else { format!("Clearing the archive failed: {why}. Attempted to restore files deleted before the failure; the manifest is unchanged.") } };
            if !restore_errs.is_empty() { msg.push_str(&format!("；未能恢复：{}", restore_errs.join("; "))); }
            if !reopened { msg.push_str("；磁盘工程清单未能重载，请重开工程核对"); }
            app.sidebar.invalidate();
            app.last_error = Some(msg.clone());
            toast(app, msg, now);
            false
        }
    }
}

/// 删除归档文件夹（连内容一起）。GUI 菜单已不暴露；直接调用也走快照补偿与真实结果，不伪成功。
pub fn delete_archive(app: &mut OrditexApp, now: f64) -> bool {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else { return false; };
    let Some(snap) = take_archive_snapshot(app) else { return false; };
    let outcome: Result<(usize, Option<orditex_core::OrditexError>), orditex_core::OrditexError> = {
        let project = app.project.as_mut().expect("project");
        match project.delete_archive() {
            Err(e) => Err(e),
            Ok(n) => match project.save_if_dirty() { Ok(_) => Ok((n, None)), Err(e) => Ok((n, Some(e))) },
        }
    };
    match outcome {
        Ok((n, None)) => {
            let orphaned = orphan_deleted_archive_tabs(app, &root, &root.join(OrditexStoreProjectArchiveDir), true);
            app.trash_entries = None;
            app.sidebar.invalidate();
            let mut msg = if zh { format!("归档文件夹已删除（{n} 份）") } else { format!("Archive folder deleted ({n})") };
            if orphaned > 0 { msg.push_str(&if zh { format!("；{orphaned} 个已打开标签转为未保存草稿，不会写回已删除文件") } else { format!("; {orphaned} open tab(s) became unsaved drafts and will not write back to deleted files") }); }
            toast(app, msg, now);
            true
        }
        other => {
            let (why, during_save) = match other { Ok((_, Some(e))) => (format!("{e}"), true), Err(e) => (format!("{e}"), false), Ok((_, None)) => unreachable!() };
            let restore_errs = restore_archive_snapshot(&root, &snap);
            let reopened = reopen_project_disk(app, &root);
            let mut msg = if during_save { if zh { format!("删除归档文件夹未生效：工程清单写盘失败（{why}）。已尝试恢复归档目录与原清单。") } else { format!("Deleting the archive folder did not take effect: saving the manifest failed ({why}). Attempted to restore the archive folder and previous manifest.") } } else { if zh { format!("删除归档文件夹失败：{why}。已尝试恢复被部分删除的归档文件，清单保持原样。") } else { format!("Deleting the archive folder failed: {why}. Attempted to restore partially deleted archived files; the manifest is unchanged.") } };
            if !restore_errs.is_empty() { msg.push_str(&format!("；未能恢复：{}", restore_errs.join("; "))); }
            if !reopened { msg.push_str("；磁盘工程清单未能重载，请重开工程核对"); }
            app.sidebar.invalidate();
            app.last_error = Some(msg.clone());
            toast(app, msg, now);
            false
        }
    }
}

// ================================================================ 右键菜单

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    OpenInNewTab,
    Rename,
    NewFile,
    NewFolder,
    Archive,
    Lock,
    Unlock,
    ClearArchive,
    DeleteArchive,
    Delete,
    /// F-24：把归档区里的文档还原回原相对位置
    RestoreArchive,
    /// 批 A：检查器入口迁到侧栏文档右键（打开该文档并打开检查器浮层）。
    OpenInspector,
    /// 排序（悬停展开二级菜单；仅工程 Binder 的文件夹行与空白根区提供）。
    Sort,
}

impl MenuAction {
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (MenuAction::Open, true) => "打开",
            (MenuAction::Open, false) => "Open",
            (MenuAction::OpenInNewTab, true) => "在新标签中打开",
            (MenuAction::OpenInNewTab, false) => "Open in new tab",
            (MenuAction::Rename, true) => "重命名",
            (MenuAction::Rename, false) => "Rename",
            (MenuAction::NewFile, true) => "新建文件",
            (MenuAction::NewFile, false) => "New file",
            (MenuAction::NewFolder, true) => "新建文件夹",
            (MenuAction::NewFolder, false) => "New folder",
            (MenuAction::Archive, true) => "归档",
            (MenuAction::Archive, false) => "Archive",
            (MenuAction::Lock, true) => "锁定",
            (MenuAction::Lock, false) => "Lock",
            (MenuAction::Unlock, true) => "解锁",
            (MenuAction::Unlock, false) => "Unlock",
            (MenuAction::ClearArchive, true) => "清空归档",
            (MenuAction::ClearArchive, false) => "Clear archive",
            (MenuAction::DeleteArchive, true) => "删除",
            (MenuAction::DeleteArchive, false) => "Delete",
            (MenuAction::Delete, true) => "删除",
            (MenuAction::Delete, false) => "Delete",
            (MenuAction::RestoreArchive, true) => "还原到原位置",
            (MenuAction::RestoreArchive, false) => "Restore to original location",
            (MenuAction::OpenInspector, true) => "检查器…",
            (MenuAction::OpenInspector, false) => "Inspector…",
            (MenuAction::Sort, true) => "排序",
            (MenuAction::Sort, false) => "Sort",
        }
    }
    /// 会不会弹「确认 / 取消」卡片（删除类都要二次确认）。
    pub fn needs_confirm(self) -> bool {
        matches!(self, MenuAction::ClearArchive | MenuAction::DeleteArchive | MenuAction::Delete)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub action: MenuAction,
    pub enabled: bool,
}

/// 右键菜单内容（纯函数：用例直接断言，不必截图认字）。
///
/// - **工程模式**：文档行只给「归档」（锁着的给「解锁」——它是归档的出路）；
///   归档文件夹给「清空归档」「删除」。**没有删除文档这一项**（用户 #4）。
/// - **文件模式**：给「删除」（和底栏那个删除按钮一致）。
pub fn menu_for(row: &Row, project_mode: bool) -> Vec<MenuItem> {
    let inspect = MenuItem { action: MenuAction::OpenInspector, enabled: true };
    if project_mode {
        match row.kind {
            // 批 A：归档箱只可清空；不可删除归档文件夹本身（底层 DeleteArchive 保留但 GUI 不再给出/调用）。
            RowKind::Archive => vec![MenuItem { action: MenuAction::ClearArchive, enabled: true }],
            // 归档中的文档：可还原、可检查、可右键真正删除。
            RowKind::Doc if row.archived => vec![
                MenuItem { action: MenuAction::Open, enabled: true },
                MenuItem { action: MenuAction::OpenInNewTab, enabled: true },
                MenuItem { action: MenuAction::RestoreArchive, enabled: true },
                inspect,
                MenuItem { action: MenuAction::Delete, enabled: true },
            ],
            RowKind::Doc if row.locked => vec![
                MenuItem { action: MenuAction::Open, enabled: true },
                MenuItem { action: MenuAction::OpenInNewTab, enabled: true },
                inspect,
                MenuItem { action: MenuAction::Unlock, enabled: true },
            ],
            RowKind::Doc => vec![
                MenuItem { action: MenuAction::Open, enabled: true },
                MenuItem { action: MenuAction::OpenInNewTab, enabled: true },
                MenuItem { action: MenuAction::Rename, enabled: true },
                inspect,
                MenuItem { action: MenuAction::Archive, enabled: true },
                MenuItem { action: MenuAction::Lock, enabled: true },
            ],
            RowKind::Folder if row.archived => vec![
                MenuItem { action: MenuAction::Open, enabled: true },
                MenuItem { action: MenuAction::RestoreArchive, enabled: true },
                MenuItem { action: MenuAction::Delete, enabled: true },
            ],
            RowKind::Folder => vec![
                MenuItem { action: MenuAction::Open, enabled: true },
                MenuItem { action: MenuAction::Rename, enabled: true },
                MenuItem { action: MenuAction::NewFile, enabled: true },
                MenuItem { action: MenuAction::NewFolder, enabled: true },
                MenuItem { action: MenuAction::Sort, enabled: true },
                MenuItem { action: MenuAction::Archive, enabled: true },
            ],
            _ => Vec::new(),
        }
    } else if matches!(row.kind, RowKind::Doc | RowKind::External) {
        vec![
            MenuItem { action: MenuAction::Open, enabled: true },
            MenuItem { action: MenuAction::OpenInNewTab, enabled: true },
            MenuItem { action: MenuAction::Rename, enabled: true },
            inspect,
            MenuItem { action: MenuAction::Delete, enabled: true },
        ]
    } else if row.kind == RowKind::Folder {
        vec![
            MenuItem { action: MenuAction::Open, enabled: true },
            MenuItem { action: MenuAction::Rename, enabled: true },
            MenuItem { action: MenuAction::NewFile, enabled: true },
            MenuItem { action: MenuAction::NewFolder, enabled: true },
            MenuItem { action: MenuAction::Delete, enabled: true },
        ]
    } else {
        Vec::new()
    }
}

/// 侧栏列表空白处（无行 key）的工程/文件浏览根动作：新建文件 / 新建文件夹。服务端用 ROOT_MENU_KEY 表示无行根。
pub const ROOT_MENU_KEY: &str = "__sidebar_root__";

pub fn root_menu_for(project_mode: bool) -> Vec<MenuItem> {
    let mut items = vec![
        MenuItem { action: MenuAction::NewFile, enabled: true },
        MenuItem { action: MenuAction::NewFolder, enabled: true },
    ];
    if project_mode { items.push(MenuItem { action: MenuAction::Sort, enabled: true }); }
    items
}

/// 工程 Binder 的持久排序方式：只重排所选作用域的 manifest 子节点顺序，不改名、不移动磁盘文件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode { NameAsc, NameDesc, Newest, Oldest, WordsDesc, WordsAsc }
impl SortMode {
    pub const ALL: [SortMode; 6] = [SortMode::NameAsc, SortMode::NameDesc, SortMode::Newest, SortMode::Oldest, SortMode::WordsDesc, SortMode::WordsAsc];
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (SortMode::NameAsc, true) => "名称 A → Z", (SortMode::NameAsc, false) => "Name A → Z",
            (SortMode::NameDesc, true) => "名称 Z → A", (SortMode::NameDesc, false) => "Name Z → A",
            (SortMode::Newest, true) => "修改时间：新 → 旧", (SortMode::Newest, false) => "Modified: newest first",
            (SortMode::Oldest, true) => "修改时间：旧 → 新", (SortMode::Oldest, false) => "Modified: oldest first",
            (SortMode::WordsDesc, true) => "字数：多 → 少", (SortMode::WordsDesc, false) => "Words: most first",
            (SortMode::WordsAsc, true) => "字数：少 → 多", (SortMode::WordsAsc, false) => "Words: fewest first",
        }
    }
}

/// 对文件夹内（或工程根，key=ROOT_MENU_KEY）的直属子节点持久排序；目录始终成组排在前，组内按所选方式。
pub fn sort_project_children(app: &mut OrditexApp, key: &str, mode: SortMode) -> bool {
    let Some(project) = app.project.as_mut() else { return false; };
    if app.sidebar.mode() != Mode::Binder { return false; }
    let root = project.root().to_path_buf();
    fn find_mut<'a>(nodes: &'a mut Vec<orditex_core::layout::ManifestNode>, key: &str) -> Option<&'a mut Vec<orditex_core::layout::ManifestNode>> {
        for n in nodes.iter_mut() {
            if n.path == key { return Some(&mut n.children); }
            if let Some(v) = find_mut(&mut n.children, key) { return Some(v); }
        }
        None
    }
    let backup = project.clone();
    let children = if key == ROOT_MENU_KEY { &mut project.manifest_mut().roots } else {
        let Some(found) = find_mut(&mut project.manifest_mut().roots, key) else { return false; };
        if !found.is_empty() {}
        found
    };
    // key 若指向文档也会找到其空 children；调用方只从文件夹/根菜单进入，二次保护路径存在且为目录。
    if key != ROOT_MENU_KEY && !root.join(key).is_dir() { return false; }
    use orditex_core::layout::NodeKind;
    children.sort_by(|a, b| {
        let folder_cmp = (a.kind != NodeKind::Folder).cmp(&(b.kind != NodeKind::Folder));
        if folder_cmp != std::cmp::Ordering::Equal { return folder_cmp; }
        let name = |n: &orditex_core::layout::ManifestNode| { let t = if n.title.is_empty() { n.path.rsplit('/').next().unwrap_or(&n.path) } else { &n.title }; t.to_lowercase() };
        let mtime = |n: &orditex_core::layout::ManifestNode| std::fs::metadata(root.join(&n.path)).ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let word = |n: &orditex_core::layout::ManifestNode| n.meta.words;
        let ord = match mode {
            SortMode::NameAsc => super::natural_sort::natural_cmp(&name(a), &name(b)),
            SortMode::NameDesc => super::natural_sort::natural_cmp(&name(b), &name(a)),
            SortMode::Newest => mtime(b).cmp(&mtime(a)),
            SortMode::Oldest => mtime(a).cmp(&mtime(b)),
            SortMode::WordsDesc => word(b).cmp(&word(a)),
            SortMode::WordsAsc => word(a).cmp(&word(b)),
        };
        ord.then_with(|| super::natural_sort::natural_cmp(&name(a), &name(b))).then_with(|| a.path.cmp(&b.path))
    });
    project.note_manifest_changed();
    if let Err(e) = project.save_if_dirty() {
        *project = backup;
        app.last_error = Some(format!("排序未保存：{e}"));
        return false;
    }
    app.sidebar.invalidate();
    true
}

/// 菜单这一帧的状态（`Some` = 菜单开着）
#[derive(Clone, Debug)]
pub struct MenuState {
    pub key: String,
    pub at: egui::Pos2,
    pub items: Vec<MenuItem>,
    /// Secondary sort flyout stays open after clicking/hovering its parent row.
    pub sort_open: bool,
}

/// 菜单尺寸（自绘，不用 egui 默认右键菜单：那套自带方框和灰底，和本体配色两个画风）
pub const MENU_W: f32 = 132.0;
pub const MENU_ROW_H: f32 = 28.0;

pub fn menu_rect(state: &MenuState, screen: Rect) -> Rect {
    let h = state.items.len() as f32 * MENU_ROW_H + 8.0;
    let mut min = state.at;
    // 贴边时往回收，别跑出窗口
    if min.x + MENU_W > screen.right() {
        min.x = (screen.right() - MENU_W).max(screen.left());
    }
    if min.y + h > screen.bottom() {
        min.y = (screen.bottom() - h).max(screen.top());
    }
    Rect::from_min_size(min, Vec2::new(MENU_W, h))
}

/// 画右键菜单；返回被点中的动作。
pub fn draw_menu(ctx: &egui::Context, app: &mut OrditexApp) -> Option<(String, MenuAction)> {
    let Some(state) = app.sidebar.menu.clone() else {
        crate::ui::motion::reset_enter(ctx, egui::Id::new("sb_menu_enter"));
        return None;
    };
    let screen = ctx.screen_rect();
    let rect = menu_rect(&state, screen);
    let mut picked: Option<MenuAction> = None;
    let mut picked_sort: Option<SortMode> = None;
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut closed = false;
    let mut sort_open = state.sort_open;
    // Second-level sort menu shown beside its parent row; flips to the left near the screen edge.
    let sort_idx = state.items.iter().position(|i| i.action == MenuAction::Sort && i.enabled);
    let sort_w = 188.0_f32;
    let sort_rect = sort_idx.map(|idx| {
        let h = SortMode::ALL.len() as f32 * MENU_ROW_H + 8.0;
        let mut x = rect.right();
        if x + sort_w > screen.right() { x = rect.left() - sort_w; }
        Rect::from_min_size(egui::pos2(x.max(screen.left()), rect.top() + 4.0 + idx as f32 * MENU_ROW_H), Vec2::new(sort_w, h))
    });
    // L3 菜单：页面/命中始终用最终 rect；仅绘制层 opacity + ≤4pt 落位，120ms QUICK settle。
    let mid = egui::Id::new("sb_menu_enter");
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::QUICK);
    let dy = crate::ui::motion::slide_in(ctx, mid, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);
    let paint_rect = rect.translate(egui::vec2(0.0, dy));
    egui::Area::new(egui::Id::new("sb_ctx_menu"))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let p = ui.painter();
            // 无框线（和标题栏菜单/关闭确认一个画风）：靠 surface 底色区分层；视觉层可滑入，命中层不动。
            crate::ui::kit::paint_shadow(&p, paint_rect, 8.0, true);
            p.rect_filled(paint_rect, egui::Rounding::same(8.0), theme::surface());
            // 吃掉菜单上的点击，别让它穿到下面的行
            let _ = ui.interact(rect, egui::Id::new("sb_ctx_menu_panel"), Sense::click());
            // 命中判定直接吃**原始指针**：菜单是自绘的、叠在侧栏行上面，
            // 用 widget 的 `clicked()` 会被下面那一行抢走（实测点不动）。
            let ptr = ui.ctx().input(|i| i.pointer.interact_pos());
            let released = ui.ctx().input(|i| i.pointer.any_released());
            let over_sort_zone = sort_rect.map(|sr| ptr.map(|q| {
                let parent_row = Rect::from_min_size(egui::pos2(rect.left() + 4.0, sr.top() - 4.0), Vec2::new(rect.width() - 8.0, MENU_ROW_H));
                parent_row.contains(q) || sr.contains(q)
            }).unwrap_or(false)).unwrap_or(false);
            if over_sort_zone { sort_open = true; }
            let show_sort = sort_rect.is_some() && (sort_open || over_sort_zone);
            let mut y = rect.top() + 4.0;
            for item in &state.items {
                let row = Rect::from_min_size(
                    egui::pos2(rect.left() + 4.0, y),
                    Vec2::new(rect.width() - 8.0, MENU_ROW_H),
                );
                let vrow = row.translate(egui::vec2(0.0, dy));
                let hovered = item.enabled && ptr.map(|q| row.contains(q)).unwrap_or(false);
                let row_active = hovered || (item.action == MenuAction::Sort && show_sort);
                if row_active {
                    p.rect_filled(vrow, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                p.text(
                    egui::pos2(vrow.left() + 10.0, vrow.center().y),
                    Align2::LEFT_CENTER,
                    item.action.label(zh),
                    egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    if row_active { theme::ink() } else { theme::ink_dim() },
                );
                if item.action == MenuAction::Sort {
                    // Vector chevron instead of a Unicode glyph (▸ is missing from some UI fonts).
                    let cx = vrow.right() - 13.0; let cy = vrow.center().y;
                    let col = if row_active { theme::ink() } else { theme::ink_dim() };
                    p.line_segment([egui::pos2(cx - 2.5, cy - 4.5), egui::pos2(cx + 2.5, cy)], egui::Stroke::new(1.35, col));
                    p.line_segment([egui::pos2(cx + 2.5, cy), egui::pos2(cx - 2.5, cy + 4.5)], egui::Stroke::new(1.35, col));
                }
                if hovered && released && item.action != MenuAction::Sort {
                    picked = Some(item.action);
                }
                y += MENU_ROW_H;
            }
            if show_sort {
                if let Some(sr) = sort_rect {
                    p.rect_filled(sr, egui::Rounding::same(8.0), theme::surface());
                    p.rect_stroke(sr, egui::Rounding::same(8.0), egui::Stroke::new(1.0, theme::line()));
                    let mut sy = sr.top() + 4.0;
                    for mode in SortMode::ALL {
                        let srow = Rect::from_min_size(egui::pos2(sr.left() + 4.0, sy), Vec2::new(sr.width() - 8.0, MENU_ROW_H));
                        let sh = ptr.map(|q| srow.contains(q)).unwrap_or(false);
                        if sh {
                            p.rect_filled(srow, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        p.text(egui::pos2(srow.left() + 10.0, srow.center().y), Align2::LEFT_CENTER, mode.label(zh), egui::FontId::new(12.5, egui::FontFamily::Proportional), if sh { theme::ink() } else { theme::ink_dim() });
                        if sh && released { picked_sort = Some(mode); }
                        sy += MENU_ROW_H;
                    }
                }
            }
            app.sidebar.menu_hits = Some(rect);
        });
    // 点别处 / Esc 关掉
    let outside_click = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .map(|p| !rect.contains(p) && sort_rect.map(|sr| !sr.contains(p)).unwrap_or(true))
                .unwrap_or(false)
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || outside_click {
        closed = true;
    }
    if let Some(mode) = picked_sort {
        app.sidebar.menu = None;
        let key = state.key.clone();
        let _ = sort_project_children(app, &key, mode);
        return None;
    }
    if let Some(action) = picked {
        closed = true;
        app.sidebar.menu = None;
        return Some((state.key.clone(), action));
    }
    if closed {
        app.sidebar.menu = None;
    } else if let Some(m) = app.sidebar.menu.as_mut() {
        m.sort_open = sort_open;
    }
    None
}

// ================================================================ 二次确认

/// 要确认的动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    /// 文件模式删除某一行
    DeleteRow(String),
    /// 清空归档（保留归档文件夹）
    ClearArchive,
    /// 删除归档文件夹（连内容）
    DeleteArchive,
}

#[derive(Clone, Debug)]
pub struct ConfirmState {
    pub kind: ConfirmKind,
    pub title: String,
    pub body: String,
    pub asked_at: f64,
}

/// 确认卡片这一帧的几何（用例/截图脚本用）
#[derive(Clone, Copy, Debug)]
pub struct ConfirmHits {
    pub panel: Rect,
    pub ok: Rect,
    pub cancel: Rect,
}

impl Default for ConfirmHits {
    fn default() -> Self {
        Self { panel: Rect::NOTHING, ok: Rect::NOTHING, cancel: Rect::NOTHING }
    }
}

/// 弹「确认 / 取消」卡片。**删除类动作的唯一入口**（防误删，用户 #7）。
pub fn ask_confirm(app: &mut OrditexApp, kind: ConfirmKind, now: f64) {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let (title, body) = match &kind {
        ConfirmKind::DeleteRow(key) => {
            let name = key.rsplit('/').next().unwrap_or(key).to_string();
            if app.project.is_some() && app.sidebar.mode() == Mode::Binder && key.starts_with(".orditex/archive/") {
                (
                    if zh { "从工程中删除这份归档文档吗？" } else { "Delete this archived document from the project?" }.to_string(),
                    if zh { format!("「{name}」会从归档和工程文件夹里真正删除，无法还原。") }
                    else { format!("\"{name}\" will be permanently removed from the archive and project folder.") },
                )
            } else if project_trash_rel(app, key).is_some() {
                (
                    if zh { "移到回收站吗？" } else { "Move to trash?" }.to_string(),
                    if zh { format!("「{name}」会从工程里移进回收站。") }
                    else { format!("\"{name}\" will move from the project to the trash.") },
                )
            } else {
                (
                    if zh { "要删除吗？" } else { "Delete?" }.to_string(),
                    if zh { format!("「{name}」会被删除；可用 Ctrl+Z 撤销一次删除（原文件内容会恢复）。") }
                    else { format!("\"{name}\" will be deleted. Press Ctrl+Z to undo this deletion once; the original file will be restored.") },
                )
            }
        }
        ConfirmKind::ClearArchive => {
            let n = app.project.as_ref().map(|p| p.archived_docs().len()).unwrap_or(0);
            (
                if zh { "要清空归档吗？" } else { "Clear the archive?" }.to_string(),
                if zh {
                    format!("归档里的 {n} 份文档会被删掉，归档文件夹保留。删了找不回来。")
                } else {
                    format!("{n} archived doc(s) will be deleted. The folder stays.")
                },
            )
        }
        ConfirmKind::DeleteArchive => {
            let n = app.project.as_ref().map(|p| p.archived_docs().len()).unwrap_or(0);
            (
                if zh { "要删除归档文件夹吗？" } else { "Delete the archive folder?" }.to_string(),
                if zh {
                    format!("归档文件夹和里面的 {n} 份文档会一起删掉，删了找不回来。")
                } else {
                    format!("The folder and {n} archived doc(s) will be deleted.")
                },
            )
        }
    };
    app.sidebar.confirm = Some(ConfirmState { kind, title, body, asked_at: now });
    app.sidebar.menu = None;
}

/// 画确认卡片（样式照 `dialog.rs` 的关闭确认：surface 底 / 圆角 / 无框线 /
/// 动作是"文字 + 一条莫兰迪下横线"，按 Esc 或点 × = 取消）。
pub fn draw_confirm(ctx: &egui::Context, app: &mut OrditexApp) {
    let Some(state) = app.sidebar.confirm.clone() else { return };
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let size = Vec2::new(420.0, 168.0);
    let rect = Rect::from_center_size(screen.center(), size);
    let mut action: Option<bool> = None; // Some(true)=确认 / Some(false)=取消
    // Esc = 取消（键盘用户唯一的退路）
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        action = Some(false);
    }
    let pad = 24.0;
    // L4 危险确认：220ms settle 淡入；层级/命中/焦点/Esc 仍按最终 rect 与同帧逻辑，不缩放、不延迟确认。
    let mid = egui::Id::new(("sb_confirm_enter", state.title.as_str(), state.body.as_str()));
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::CALM);
    egui::Area::new(egui::Id::new("sb_confirm"))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let _ = ui.interact(rect, egui::Id::new("sb_confirm_panel"), Sense::click());
            if ui
                .ctx()
                .input(|i| i.pointer.hover_pos())
                .map(|p| rect.contains(p))
                .unwrap_or(false)
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            let p = ui.painter();
            crate::ui::kit::paint_shadow(&p, rect, 12.0, false);
            p.rect_filled(rect, egui::Rounding::same(12.0), theme::surface());
            p.text(
                egui::pos2(rect.left() + pad, rect.top() + 30.0),
                Align2::LEFT_CENTER,
                &state.title,
                egui::FontId::new(15.0, egui::FontFamily::Proportional),
                theme::ink(),
            );
            // 右上角 ×：也是"取消"
            let close_box = Rect::from_center_size(
                egui::pos2(rect.right() - 24.0, rect.top() + 30.0),
                Vec2::new(24.0, 24.0),
            );
            let close_resp = ui.interact(close_box, egui::Id::new("sb_confirm_x"), Sense::click());
            p.text(
                close_box.center(),
                Align2::CENTER_CENTER,
                "×",
                egui::FontId::new(17.0, egui::FontFamily::Proportional),
                if close_resp.hovered() { theme::ink() } else { theme::ink_faint() },
            );
            if close_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if close_resp.clicked() {
                action = Some(false);
            }
            // 正文
            p.text(
                egui::pos2(rect.left() + pad, rect.top() + 66.0),
                Align2::LEFT_CENTER,
                &state.body,
                egui::FontId::new(12.5, egui::FontFamily::Proportional),
                theme::ink_dim(),
            );
            // 两个动作：确认 / 取消（文字 + 下横线，整体居中）
            let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
            let by = rect.bottom() - 30.0;
            let labels = [(true, if zh { "确认" } else { "Confirm" }), (false, if zh { "取消" } else { "Cancel" })];
            let gap = 48.0;
            let widths: Vec<f32> = labels
                .iter()
                .map(|(_, l)| {
                    ui.ctx()
                        .fonts(|f| f.layout_no_wrap((*l).to_string(), font.clone(), theme::ink_dim()))
                        .size()
                        .x
                })
                .collect();
            let total: f32 = widths.iter().sum::<f32>() + gap * (labels.len() as f32 - 1.0);
            let mut x = rect.center().x - total * 0.5;
            let mut hits = ConfirmHits { panel: rect, ..Default::default() };
            for (k, (ok, label)) in labels.iter().enumerate() {
                let text = (*label).to_string();
                let galley = ui.ctx().fonts(|f| f.layout_no_wrap(text, font.clone(), theme::ink_dim()));
                let w = widths[k];
                let hit = Rect::from_min_size(egui::pos2(x - 6.0, by - 13.0), Vec2::new(w + 12.0, 28.0));
                let resp = ui.interact(hit, egui::Id::new(("sb_confirm_btn", k)), Sense::click());
                let color = if resp.hovered() { theme::ink() } else { theme::ink_dim() };
                p.galley(egui::pos2(x, by - galley.size().y * 0.5), galley.clone(), color);
                let bar_w = w.max(28.0);
                let bar_y = by + galley.size().y * 0.5 + 6.0;
                p.rect_filled(
                    Rect::from_min_size(egui::pos2(x, bar_y), Vec2::new(bar_w, 3.0)),
                    egui::Rounding::same(1.5),
                    if resp.hovered() { theme::ink_dim() } else { theme::morandi(0) },
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    action = Some(*ok);
                }
                if *ok {
                    hits.ok = hit;
                } else {
                    hits.cancel = hit;
                }
                x += w + gap;
            }
            app.sidebar.confirm_hits = Some(hits);
        });
    match action {
        Some(true) => {
            app.sidebar.confirm = None;
            app.sidebar.confirm_hits = None;
            let now = ctx.input(|i| i.time);
            match state.kind {
                ConfirmKind::DeleteRow(key) => {
                    delete_row(app, &key, now);
                }
                ConfirmKind::ClearArchive => {
                    clear_archive(app, now);
                }
                ConfirmKind::DeleteArchive => {
                    delete_archive(app, now);
                }
            }
        }
        Some(false) => {
            app.sidebar.confirm = None;
            app.sidebar.confirm_hits = None;
        }
        None => {}
    }
}

/// 菜单动作落到具体操作（右键菜单点完之后调）。
pub fn run_menu_action(app: &mut OrditexApp, key: &str, action: MenuAction, now: f64) {
    match action {
        MenuAction::Open => {
            super::view::open_row_in_current_tab(app, key);
        }
        MenuAction::OpenInNewTab => {
            super::view::open_row_in_new_tab(app, key);
        }
        MenuAction::Rename => {
            let title = app.sidebar.rows.iter().find(|r| r.key == key).map(|r| r.title.clone()).unwrap_or_else(|| key.rsplit('/').next().unwrap_or(key).to_string());
            app.sidebar.selected = Some(key.to_string());
            app.sidebar.renaming = Some((key.to_string(), title));
            app.sidebar.rename_blurred = false;
            app.sidebar.rename_focused = false;
        }
        MenuAction::NewFile | MenuAction::NewFolder => {
            let is_dir = matches!(action, MenuAction::NewFolder);
            let is_root = key == ROOT_MENU_KEY;
            let is_project_folder = app.project.is_some() && app.sidebar.mode() == Mode::Binder;
            let target_row = app.sidebar.rows.iter().find(|r| r.key == key && r.kind == RowKind::Folder).cloned();
            let base: Option<std::path::PathBuf> = if is_root && is_project_folder {
                app.project.as_ref().map(|p| p.root().to_path_buf())
            } else if is_root {
                // 文件模式空白处：建在当前浏览根；没有显式 browse 时用 sidebar_root 的兜底根。
                app.sidebar.browse.clone().or_else(|| app.sidebar_root())
            } else if is_project_folder {
                app.project.as_ref().map(|p| p.root().join(key.replace('/', std::path::MAIN_SEPARATOR_STR)))
            } else {
                target_row.and_then(|r| r.path).map(|p| if p.is_file() { p.parent().map(|x| x.to_path_buf()).unwrap_or(p) } else { p })
            };
            if let Some(path) = new_entry_at(app, is_dir, base.as_deref()) {
                if !is_dir { if let Some(doc) = crate::app::Document::from_path(path) { app.docs.push(doc); app.active = app.docs.len()-1; } }
                app.sidebar.invalidate();
            }
        }
        MenuAction::Archive => {
            archive_row(app, key, now);
        }
        MenuAction::Lock => {
            set_locked(app, key, true, now);
        }
        MenuAction::Unlock => {
            set_locked(app, key, false, now);
        }
        MenuAction::Delete => ask_confirm(app, ConfirmKind::DeleteRow(key.to_string()), now),
        MenuAction::ClearArchive => ask_confirm(app, ConfirmKind::ClearArchive, now),
        // 批 A：归档文件夹本身不可从 GUI 删除；即使旧测试/调用者直接派发也不触发确认或删盘。底层 Project::delete_archive 仍保留。
        MenuAction::DeleteArchive => {}
        MenuAction::RestoreArchive => {
            app.restore_archived_row(key);
        }
        MenuAction::OpenInspector => {
            // 先打开这份文档（有未保存改动时保护性新开标签），再打开现有检查器浮层。
            super::view::open_row_in_current_tab(app, key);
            app.inspector_open_panel();
        }
        // Sort 由二级菜单派发动作，本身不直接执行。
        MenuAction::Sort => {}
    }
}

/// 右键某一行：算出菜单内容并打开。
/// 列表空白处右键：不带行 key 的根动作（工程根/文件浏览根 新建文件、新建文件夹）。
pub fn open_root_menu(app: &mut OrditexApp, at: egui::Pos2) {
    let project_mode = app.project.is_some() && app.sidebar.mode() == Mode::Binder;
    let has_root = if project_mode { app.project.is_some() } else if app.sidebar.mode() == Mode::Files { app.sidebar.browse.clone().or_else(|| app.sidebar_root()).map(|p| p.is_dir()).unwrap_or(false) } else { false };
    if !has_root {
        app.sidebar.menu = None;
        return;
    }
    let items = root_menu_for(project_mode);
    app.sidebar.menu = Some(MenuState { key: ROOT_MENU_KEY.to_string(), at, items, sort_open: false });
}

pub fn open_menu(app: &mut OrditexApp, row: &Row, at: egui::Pos2) {
    let project_mode = app.project.is_some() && app.sidebar.mode() == Mode::Binder;
    let items = menu_for(row, project_mode);
    if items.is_empty() {
        app.sidebar.menu = None;
        return;
    }
    app.sidebar.menu = Some(MenuState { key: row.key.clone(), at, items, sort_open: false });
}
