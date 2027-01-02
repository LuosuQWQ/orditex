//! 侧栏绘制与交互：顶栏、虚拟滚动列表、空态、拖拽落点、Toast。
use eframe::egui::{self, Align2, Rect, Sense, Vec2};

use super::{DragState, MetaFilter, Mode, Row, RowKind, INDENT, ROW_H};
use crate::app::OrditexApp;
use orditex_core::layout::DocStatus;
use crate::theme;
use crate::ui::a11y;
use eframe::egui::accesskit::Role;

// ---------------------------------------------------------------- B3 文件类型图标

/// 行首能画的三种极简线性图标。
///
/// 只做"一眼分得出"的三类，不做一整套文件类型图鉴：侧栏是拿来扫读的，
/// 图标一多就从"提示"变成"噪音"，认不出的扩展名干脆不画（留白比乱画好）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// .md / .markdown：正文（矩形 + 两条横线）
    Doc,
    /// .txt：纯文本（矩形 + 一条横线）
    Plain,
    /// .pdf / .epub / .mobi：导入的只读文档（矩形 + 书脊竖线）
    Book,
    /// 文件夹：带页签的暖色线框文件夹（展开三角仍保留在它左侧）
    Folder,
}

// 尺寸按行内实测定：
// - 宽 10：行左 18 起算，图标左边缘正好落在 12，不会压到选中行的 4px 莫兰迪竖条（8..12）；
//   右边缘落在 22，离标题起点 26 留 4px 空隙，文字不会被挤。
// - 高 12：ROW_H 34，上下各留 11，和 13.5 的字视觉重心齐平。
pub const ICON_W: f32 = 10.0;
pub const ICON_H: f32 = 12.0;
/// 批 B：行左侧选中/多选墨条与内容槽的几何（绘制与无头 probe 共用同一真相源）。
/// 条：x=left+8，宽4 → right=left+12；文档图标槽中心 x0-1、宽 ICON_W=10 → left=x0-6。
/// x0 由旧 18 调到 24：文档图标左缘 left+18，与条右缘净距 6pt（原 0pt 相贴）；归档箱图标宽14 净距仍≥4pt。
/// 文件模式与 Binder 共用同一行布局，缩进/名称裁剪/命中仍整行由各自原逻辑计算。
pub const ROW_BAR_X: f32 = 8.0;
pub const ROW_BAR_W: f32 = 4.0;
pub const ROW_CONTENT_X: f32 = 24.0;
pub fn row_bar_rect(row_rect: Rect, stitch_on: bool, progress: f32) -> Rect {
    let full = if stitch_on { ROW_H - 10.0 } else { ROW_H - 14.0 };
    let h = (full * progress.clamp(0.0, 1.0)).max(0.0);
    Rect::from_min_size(egui::pos2(row_rect.left() + ROW_BAR_X, row_rect.center().y - h * 0.5), Vec2::new(ROW_BAR_W, h))
}
pub fn row_doc_icon_slot(row_rect: Rect, depth: u16) -> Rect {
    let x0 = row_rect.left() + ROW_CONTENT_X + depth as f32 * INDENT;
    Rect::from_center_size(egui::pos2(x0 - 1.0, row_rect.center().y), Vec2::new(ICON_W, ICON_H))
}
pub fn row_archive_icon_slot(row_rect: Rect, depth: u16) -> Rect {
    let x0 = row_rect.left() + ROW_CONTENT_X + depth as f32 * INDENT;
    Rect::from_center_size(egui::pos2(x0 - 1.0, row_rect.center().y), Vec2::new(ICON_W + 4.0, ICON_H + 2.0))
}
/// Ordinary folders use the same wide pictogram cell as the Archive box (14×14 instead of the narrow
/// 10×12 document outline). Extra left offset keeps the disclosure triangle clear between selected bar and icon.
pub const FOLDER_ICON_EXTRA: f32 = 6.0;
pub fn row_folder_icon_slot(row_rect: Rect, depth: u16) -> Rect {
    let cell = row_archive_icon_slot(row_rect, depth);
    cell.translate(Vec2::new(FOLDER_ICON_EXTRA, 0.0))
}
pub fn row_bar_icon_gap(row_rect: Rect, depth: u16, archive_icon: bool) -> f32 {
    let bar = row_bar_rect(row_rect, false, 1.0);
    let icon = if archive_icon { row_archive_icon_slot(row_rect, depth) } else { row_doc_icon_slot(row_rect, depth) };
    icon.left() - bar.right()
}
/// 线宽 1.2：再细在 1x 屏上会断，再粗这个尺寸就糊成一团。
pub const ICON_STROKE: f32 = 1.2;

/// 路径 + 行类型 → 该画哪个图标。
///
/// 为什么拆成纯函数而不是直接从 `&Row` 里取：映射规则（大小写、目录里的点、
/// 无扩展名、隐藏文件）全是边界条件，只有脱离 egui / OrditexApp 才测得动。
///
/// `kind` 也参与判断：
/// - 普通目录固定使用文件夹线框图标（有子项时左侧另有展开三角）；
/// - 章节标题行（Toc）是 `Doc` 但 `path` 为 None，自然画不出来；
/// - `Missing`（manifest 有、磁盘没了）已经有 danger 色，再叠图标只会更花。
pub fn icon_for(path: Option<&str>, kind: RowKind) -> Option<Icon> {
    match kind {
        // 归档区有自己的箱子图标（`list()` 里直接画）；普通文件夹统一用文件夹图标。
        RowKind::Folder => return Some(Icon::Folder),
        RowKind::Section | RowKind::Conflict | RowKind::Missing | RowKind::Archive => return None,
        // Doc 与 External 都按扩展名再分一层（pdf/epub/mobi 在 build.rs 里是 External）
        RowKind::Doc | RowKind::External => {}
    }
    let ext = ext_of(path?)?;
    // 统一小写再比：Windows 上 `README.MD` 和 `readme.md` 是同一类东西
    match ext.to_ascii_lowercase().as_str() {
        "md" | "markdown" => Some(Icon::Doc),
        "txt" => Some(Icon::Plain),
        "pdf" | "epub" | "mobi" => Some(Icon::Book),
        // 图片 / docx 等这一轮不画（本卡片只要求 md/txt/导入文档三类分得开）
        _ => None,
    }
}

/// 取扩展名：只看**文件名**里最后一个点之后那段。
///
/// 手写而不用 `Path::extension`，是因为输入是 `&str`（可能要来自 manifest 里的
/// 相对路径，分隔符两种都有）。两条规矩要明确：
/// - 目录名里的点不算：`notes.v2/a.md` → `md`
/// - 以点开头的隐藏文件不算有扩展名：`.md` 是人给文件起的名字，不是 Markdown
fn ext_of(path: &str) -> Option<&str> {
    let name = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        None
    } else {
        Some(ext)
    }
}

/// 图标颜色：默认比正文浅一档（图标是配角），选中那行才提到正文色。
fn icon_color(icon: Icon) -> egui::Color32 {
    match icon {
        Icon::Doc => theme::ink_dim(),
        Icon::Plain => theme::ink_faint(),
        // 书脊给莫兰迪第 5 号（偏暖的褐）：和"导入的只读文档"这个语义对得上，
        // 纸白 / 深色两套色板下都不会抢过标题。
        Icon::Book | Icon::Folder => theme::morandi(4),
    }
}

/// 画图标本身。全部用描边，不填任何色块——侧栏已经很满，实心块会显得吵。
fn paint_icon(p: &egui::Painter, rect: Rect, icon: Icon, color: egui::Color32) {
    let stroke = egui::Stroke::new(ICON_STROKE, color);
    if icon == Icon::Folder {
        // Wider 15px optical box shared with the Archive glyph. Tab on the upper-left, broad body below;
        // same 1.3px stroke weight as the Archive icon so folders don't look thinner/narrower than it.
        let r = Rect::from_center_size(rect.center(), Vec2::new(15.0, 15.0));
        let folder_stroke = egui::Stroke::new(1.3_f32, color);
        let l = r.left() + 0.75; let rr = r.right() - 0.75;
        let t = r.top() + 1.1; let b = r.bottom() - 0.9;
        let tab_base = t + 3.6;
        let pts = vec![
            egui::pos2(l, b - 1.2), egui::pos2(l, t + 1.0), egui::pos2(l + 1.0, t),
            egui::pos2(l + 4.45, t), egui::pos2(l + 6.0, tab_base), egui::pos2(rr - 1.0, tab_base),
            egui::pos2(rr, tab_base + 1.0), egui::pos2(rr, b - 1.2), egui::pos2(rr - 1.2, b),
            egui::pos2(l + 1.2, b),
        ];
        p.add(egui::Shape::closed_line(pts, folder_stroke));
        return;
    }
    p.rect_stroke(rect, egui::Rounding::same(1.5), stroke);
    match icon {
        Icon::Folder => {}
        Icon::Doc => {
            // 两条横线 = "有段落"，和 txt 的一条区分开
            for dy in [-2.2_f32, 2.2] {
                p.line_segment(
                    [
                        egui::pos2(rect.left() + 2.4, rect.center().y + dy),
                        egui::pos2(rect.right() - 2.4, rect.center().y + dy),
                    ],
                    stroke,
                );
            }
        }
        Icon::Plain => {
            p.line_segment(
                [
                    egui::pos2(rect.left() + 2.4, rect.center().y),
                    egui::pos2(rect.right() - 2.4, rect.center().y),
                ],
                stroke,
            );
        }
        Icon::Book => {
            // 书脊：靠左三分之一处一条竖线，读起来像一本合着的书
            let x = rect.left() + rect.width() * 0.32;
            p.line_segment(
                [egui::pos2(x, rect.top() + 1.0), egui::pos2(x, rect.bottom() - 1.0)],
                stroke,
            );
        }
    }
}

/// 顶栏：模式名 + 居中状态横条（2/3 宽）
pub fn header(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    let painter = ui.painter_at(rect);
    let h = theme::TAB_BAR_H;

    // 模式**自动出现**，不是靠点击循环（用户验收 I-13）：
    // 开工程→工程；有目录→目录；都没有→文件；两者都有→并排两个，点哪个用哪个。
    // Project precedence: markdown headings may drive in-editor TOC features, never a project sidebar tab.
    let available = Mode::available(app.project.is_some(), !app.doc().toc.is_empty());
    if !available.contains(&app.sidebar.mode()) {
        app.sidebar.mode = Some(available[0]);
        app.sidebar.invalidate();
    }

    let mut nav_left = false;
    let mut nav_right = false;
    // 目录历史按钮：**左侧 ‹ 返回上级、右侧 › 返回下级**（用户要求对称，
    // 且不占一行——单开一行太扎眼）。只有文件模式、且确实有上级/历史时才出现。
    if app.sidebar.mode() == Mode::Files {
        let root_now = app.sidebar.browse.clone().or_else(|| app.sidebar_root());
        let parent = root_now.clone().and_then(|r| r.parent().map(|p| p.to_path_buf()));
        let allow_up = match (&parent, app.project.as_ref().map(|p| p.root().to_path_buf())) {
            (Some(p), Some(pr)) => p.starts_with(&pr),
            (Some(_), None) => true,
            _ => false,
        };
        nav_left = allow_up;
        nav_right = !app.sidebar.forward.is_empty();
        let btn_h = h - 8.0;
        let chevron = |ui: &mut egui::Ui,
                       painter: &egui::Painter,
                       id: &'static str,
                       glyph: &'static str,
                       name: &'static str,
                       rect: Rect|
         -> bool {
            // 箭头本身没有文字：名字要说明它去哪（读屏器念「返回上级」）
            let resp = a11y::interact(ui, rect, egui::Id::new(id), Sense::click(), Role::Button, name);
            // 只在真的点中时记一行（每帧记会把日志刷满）
            if resp.clicked() && std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
                    let _ = writeln!(f, "chevron {id} clicked rect={:?}", rect);
                }
            }
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                glyph,
                theme::icon_font(),
                if resp.hovered() { theme::ink() } else { theme::ink_faint() },
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            resp.clicked()
        };
        if allow_up {
            let btn = Rect::from_min_size(egui::pos2(rect.left() + 6.0, rect.top() + 4.0), Vec2::new(18.0, btn_h));
            if chevron(
                ui,
                &painter,
                "sidebar_up",
                "‹",
                if app.lang == crate::i18n::Lang::Zh { "返回上级" } else { "Go up" },
                btn,
            ) {
                if let Some(p) = parent {
                    // 先把"我现在在哪"记进前进栈，再上去
                    if let Some(cur) = app.sidebar.browse.clone() {
                        app.sidebar.forward.push(cur);
                    }
                    app.sidebar.browse = Some(p);
                    app.sidebar.invalidate();
                }
            }
        }
        if !app.sidebar.forward.is_empty() {
            let btn = Rect::from_min_size(
                egui::pos2(rect.right() - 24.0, rect.top() + 4.0),
                Vec2::new(18.0, btn_h),
            );
            if chevron(
                ui,
                &painter,
                "sidebar_down",
                "›",
                if app.lang == crate::i18n::Lang::Zh { "返回下级" } else { "Go forward" },
                btn,
            ) {
                if let Some(target) = app.sidebar.forward.pop() {
                    app.sidebar.browse = Some(target);
                    app.sidebar.invalidate();
                }
            }
        }
    }

    if available.len() == 1 {
        painter.text(
            egui::pos2(rect.center().x, rect.top() + h * 0.5),
            Align2::CENTER_CENTER,
            available[0].title(app.lang),
            egui::FontId::new(14.0, egui::FontFamily::Proportional),
            theme::ink(),
        );
    } else {
        // 两个及以上：左右排开，当前那个用深色 + 下划条
        let n = available.len() as f32;
        let cell_w = rect.width() / n;
        for (i, m) in available.iter().enumerate() {
            let on = *m == app.sidebar.mode();
            let cx = rect.left() + cell_w * (i as f32 + 0.5);
            let mut hit = Rect::from_min_size(egui::pos2(cx - cell_w * 0.5, rect.top()), Vec2::new(cell_w, h));
            // 文件模式的左右返回箭头与模式页签共用顶栏两端：只在箭头实际出现的那一侧给对应边缘页签让位。
            if app.sidebar.mode() == Mode::Files {
                if i == 0 && nav_left { hit.min.x += 24.0; }
                if i + 1 == available.len() && nav_right { hit.max.x -= 24.0; }
            }
            // 模式页签（文件 / 目录 / 工程）：Tab + 名字 + 选中态
            let resp = a11y::interact_with(
                ui,
                hit,
                egui::Id::new(("sidebar_mode_tab", i)),
                Sense::click(),
                Role::Tab,
                m.title(app.lang),
                |b| b.set_selected(on),
            );
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let color = if on { theme::ink() } else { theme::ink_faint() };
            painter.text(
                egui::pos2(cx, rect.top() + h * 0.5),
                Align2::CENTER_CENTER,
                m.title(app.lang),
                egui::FontId::new(13.5, egui::FontFamily::Proportional),
                color,
            );
            if resp.clicked() && *m != app.sidebar.mode() {
                // 连续预览：切模式先离开预览（脏 → 保存/不保存/取消；取消则模式不变）。
                if app.stitch_try_leave(crate::stitch::StitchPending::SetMode(*m)) {
                    app.sidebar.mode = Some(*m);
                    app.sidebar.invalidate();
                }
            }
            if on {
                let bw = cell_w * 0.5;
                painter.rect_filled(
                    Rect::from_min_size(
                        egui::pos2(cx - bw * 0.5, rect.top() + h - 4.0),
                        Vec2::new(bw, 4.0),
                    ),
                    egui::Rounding::same(theme::RADIUS_SMALL),
                    theme::morandi(0),
                );
            }
        }
        return;
    }

    let bar_w = rect.width() * 2.0 / 3.0;
    painter.rect_filled(
        Rect::from_min_size(egui::pos2(rect.center().x - bar_w * 0.5, rect.top() + h - 4.0), Vec2::new(bar_w, 4.0)),
        egui::Rounding::same(theme::RADIUS_SMALL),
        theme::morandi(0),
    );
}

/// 列表：只画可见行
/// 底栏高度。**两种模式都有**（文件模式 3 个图标、工程模式 4 个），
/// 目录模式（epub 章节）没有可建可删的东西，不给。
pub const FOOTER_H: f32 = 26.0;

pub fn footer_h(app: &OrditexApp) -> f32 {
    match app.sidebar.mode() {
        // 用户 #1：这是**侧栏的**底栏（和侧栏同宽、贴侧栏最下方），不是页面底栏。
        // 用户 #4/#8：工程模式的底栏是 新建/新建/归档/锁定，没有删除。
        Mode::Files | Mode::Binder => FOOTER_H,
        Mode::Toc => 0.0,
    }
}

/// 侧栏某一行是否高亮。
///
/// 工程 Binder 的高亮跟随**当前编辑器里的活动文档**，而不是最后一次点击：
/// - 文档行：只有当前活动标签对应的那篇工程文档亮；
/// - 文件夹行：活动文档位于它的子树（`row.key/…`）里时亮——所以打开 `设定/政府.md` 时
///   `政府` 与祖先文件夹 `设定` 一起亮，兄弟文件夹/其它文档不亮；
/// - 归档箱：活动文档在 `.orditex/archive/` 下时亮；
/// - 临时未落盘标签（`path == None`）没有工程相对 key → 所有文件/文件夹都不亮，不残留上一次选中；
/// - 单击文件夹只展开/收起，`sidebar.selected` 可能记着该文件夹供底栏操作，但不会把活动文档的高亮顶掉。
/// 文件模式（Files 浏览）保留原语义：选中态由 `sidebar.selected` 决定（单击文件夹只选中、双击进入）。
pub fn sidebar_row_selected(app: &OrditexApp, row: &Row) -> bool {
    let binder = app.sidebar.mode() == Mode::Binder && app.project.is_some();
    if !binder {
        return app.sidebar.selected.as_deref() == Some(row.key.as_str());
    }
    let active = app.sidebar_active_doc_key();
    match row.kind {
        RowKind::Doc | RowKind::External | RowKind::Missing => active.as_deref() == Some(row.key.as_str()),
        RowKind::Folder => active
            .as_deref()
            .map(|k| k.strip_prefix(&format!("{}/", row.key)).is_some())
            .unwrap_or(false),
        RowKind::Archive => active.as_deref().map(orditex_store::project::is_archived_path).unwrap_or(false),
        _ => app.sidebar.selected.as_deref() == Some(row.key.as_str()),
    }
}

pub fn list(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    // 重命名输入框这一帧的矩形（用来判断"点到框外面了"）
    let mut rename_rect: Option<Rect> = None;
    // 单行 TextEdit 会把 Enter/Esc 从事件队列里消费掉，必须在它之前取
    let (enter_key, esc_key, f2_key) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::F2),
        )
    });
    // egui 一帧可能跑多趟（multipass），`key_pressed` 在两趟里都为真。
    // 只用"帧首状态"判断该不该提交，否则同一次按键会先进入、再立刻提交。
    let renaming_at_start = app.sidebar.renaming.clone();
    if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() && (f2_key || enter_key) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
            let _ = writeln!(f, "keys f2={f2_key} enter={enter_key} renaming={:?} selected={:?}",
                app.sidebar.renaming.as_ref().map(|(k, _)| k.clone()), app.sidebar.selected);
        }
    }
    // 产品简化批三：草稿/修订/定稿状态筛选控件整行撤掉。列表直接从标题栏下方开始（不再预留 FILTER_H）。
    app.sidebar.filter_hits.clear();
    let top = rect.top() + theme::TAB_BAR_H + 6.0;
    let area = Rect::from_min_max(egui::pos2(rect.left(), top), rect.max);

    // P3b：回收站是工程 Binder 树里的最后一个文件夹样式节点（不是独立浮层/固定区）。
    // 先量出它这一帧的高度（展开时同时按需从磁盘读条目），再接在普通行之后一起滚。
    // 最新方向：工程侧只保留一个归档特殊文件夹；回收站旧节点/代码保留兼容但产品上不再露出。
    let show_trash = false;
    let trash_plan = if show_trash {
        Some(crate::ui::trash::plan(ui, app, area.width()))
    } else {
        crate::ui::trash::sidebar_hidden(app);
        None
    };
    let trash_h = trash_plan.as_ref().map(|p| p.height).unwrap_or(0.0);
    let rows_empty = app.sidebar.rows.is_empty();

    // 空态：没有任何 Binder 行时照旧显示空态；若回收站节点在，就给它让出顶部一行（下面仍画空态提示）。
    if rows_empty {
        app.sidebar.row_hits.clear();
        app.sidebar.tail_hits.clear();
        app.sidebar.stitch_badges.clear();
        app.sidebar.drag_ghost_rect = None;
        if trash_h <= 0.0 {
            empty_state(ui, area, app);
            // 空列表空白处也允许根右键（新建文件/文件夹），但滚动条区域/头部/底栏除外。
            let blank_right = ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, .. } => Some(*pos),
                    _ => None,
                })
            }).filter(|p| area.contains(*p) && p.x < area.right() - 16.0);
            if let Some(pos) = blank_right { super::actions::open_root_menu(app, pos); }
            // 空白左键（无 Ctrl）：有拼接预览则按离开语义处理（脏则先问），否则只清多选高亮。
            let blank_left = ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers, .. }
                        if !(modifiers.ctrl || modifiers.command) => Some(*pos),
                    _ => None,
                })
            }).filter(|p| area.contains(*p) && p.x < area.right() - 16.0);
            if blank_left.is_some() { app.stitch_on_blank_click(); }
            return;
        }
    }

    // 没有任何 manifest 行时，空态提示（文案 + 打开/新建或「显示全部文档」）仍从原来的位置开始；
    // 回收站节点排在空态提示之后（仍在同一滚动流里），不遮按钮、不改既有空态的点击几何。
    let trash_top_rel = if rows_empty && trash_h > 0.0 {
        (area.height() * 0.18).clamp(24.0, 96.0) + 112.0
    } else {
        app.sidebar.rows.len() as f32 * ROW_H
    };
    let total_h = trash_top_rel + trash_h;
    let max_scroll = (total_h - area.height()).max(0.0);
    // P3b：视图菜单/命令面板/快捷键调出回收站时，把节点顶到可视区（展开内容多也先看到节点和最新几条）。
    if app.sidebar.trash_reveal && show_trash {
        app.sidebar.scroll = trash_top_rel.min(max_scroll);
        app.sidebar.trash_reveal = false;
    }
    let pointer_here = ui.rect_contains_pointer(area)
        || ui.input(|i| i.pointer.interact_pos().map(|p| area.contains(p)).unwrap_or(false));
    if pointer_here && !app.prefs_open {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            app.sidebar.scroll = (app.sidebar.scroll - dy).clamp(0.0, max_scroll);
        }
    }
    let mut scroll = app.sidebar.scroll.clamp(0.0, max_scroll);
    {
        // 视觉上还是细条，命中区放宽到 16px（审计 A03：10px 短边低于最小热区）
        let track = Rect::from_min_size(
            egui::pos2(area.right() - 16.0, area.top()),
            Vec2::new(16.0, area.height()),
        );
        scroll = crate::ui::scroll::vertical(ui, track, total_h, area.height(), scroll, "sidebar");
        app.sidebar.scroll = scroll;
    }

    let first = (scroll / ROW_H).floor().max(0.0) as usize;
    let visible = (area.height() / ROW_H).ceil() as usize + 1;
    let last = (first + visible).min(app.sidebar.rows.len());

    let painter = ui.painter_at(area);
    painter.rect_filled(area, egui::Rounding::ZERO, theme::sidebar());
    if rows_empty && trash_h > 0.0 {
        // 空工程：空态照旧画在整个列表区；回收站节点排在它下面（见 trash_top_rel）。
        empty_state(ui, area, app);
    }

    let mut clicked: Option<String> = None;
    let mut toggled: Option<String> = None;
    let mut drag_started: Option<(String, egui::Pos2)> = None;
    let mut drop_into: Option<(String, bool)> = None;
    let mut drop_feedback: Option<(String, Rect, bool, bool)> = None;
    // 本帧的行矩形 / 行尾图标热区（用例和截图脚本都按它定位，见 `SidebarState::row_hits`）
    app.sidebar.row_hits.clear();
    app.sidebar.tail_hits.clear();
        app.sidebar.stitch_badges.clear();
    app.sidebar.drag_ghost_rect = None;
    app.sidebar.row_bar_hit = None;
    app.sidebar.row_icon_hit = None;
    let binder_mode = app.sidebar.mode() == Mode::Binder && app.project.is_some();
    let mut tail_clicked: Option<String> = None;
    let mut right_clicked: Option<(Row, egui::Pos2)> = None;
    let mut stitch_clicked: Option<Row> = None;
    // A：文件模式文件夹「单击只选中、双击才进入目录」。工程 Binder 不设置这两个变量，仍按原逻辑展开/双击重命名。
    let mut file_select_only: Option<String> = None;
    let mut enter_file_dir: Option<Row> = None;
    let mut open_in_new_tab: Option<String> = None;
    let file_browser = app.sidebar.mode() == Mode::Files;

    for i in first..last {
        let row = app.sidebar.rows[i].clone();
        let y = area.top() + i as f32 * ROW_H - scroll;
        let row_rect = Rect::from_min_size(egui::pos2(area.left(), y), Vec2::new(area.width(), ROW_H));
        if !row_rect.intersects(area) {
            continue;
        }
        let selected = sidebar_row_selected(app, &row);
        // 连续预览多选态：Ctrl+左键选入的文档（与普通活动行 row_active 区分：accent_sel 底 + accent 左条）。
        let stitch_on = app.sidebar.stitch_selected.iter().any(|k| k == &row.key);
        // R3：当前有效拼接序列里的位置（1-based，含隐式基础；只读查询，不在这里改状态）。
        let stitch_order = app.stitch_badge_for(&row.key);
        app.sidebar.row_hits.push((row.key.clone(), row_rect));
        // 批 D：新建/新出现的侧栏文件行走 motion BASE 淡入（Off 首帧完整），仅绘制层 alpha，命中/布局不变。
        let row_enter = crate::ui::motion::enter(ui.ctx(), egui::Id::new(("sb_row_enter", row.key.as_str())), true, crate::ui::motion::BASE);
        let mut row_painter = painter.clone();
        row_painter.multiply_opacity(row_enter);
        let painter = row_painter;
        // 文件行 = ListItem：读屏名字是标题；显式追加补「已选入」，进入拼接的再补当前顺序位置。
        let mut row_name = row.title.clone();
        let zh_ui = app.lang == crate::i18n::Lang::Zh;
        if stitch_on {
            row_name.push_str(if zh_ui { "，已选入拼接预览" } else { ", selected for stitched preview" });
        }
        if let Some(order) = stitch_order {
            row_name.push_str(&if zh_ui { format!("，拼接顺序第{order}篇") } else { format!(", Position {order} in stitched preview") });
        }
        let resp = a11y::interact_with(
            ui,
            row_rect,
            egui::Id::new(("sbrow", &row.key)),
            Sense::click_and_drag(),
            Role::ListItem,
            row_name,
            |b| b.set_selected(selected || stitch_on),
        );
        // 行的"悬停"按**指针位置**算，不用 `resp.hovered()`：
        // 行尾的归档图标一冒出来就成了那一层最上面的控件，行的 `hovered()` 立刻变 false，
        // 于是图标在自己出现的下一帧就消失、点不到（表现为"悬停有图标，一点就没了"）。
        let pointer_in_row = ui
            .input(|i| i.pointer.hover_pos())
            .map(|p| row_rect.contains(p))
            .unwrap_or(false);
        let row_hovered = resp.hovered() || pointer_in_row;

        // 底色：hover 墨色 90ms 淡入淡出；selected 色块 90ms 过渡；左侧 4pt 墨条随选中在行内纵向生长（不占布局）。
        let bg_target = if stitch_on { theme::accent_sel() } else if selected { theme::row_active() } else if row_hovered { theme::hover() } else { theme::sidebar() };
        let bg = crate::ui::motion::color(ui.ctx(), egui::Id::new(("sb_row_bg", &row.key)), bg_target, crate::ui::motion::TICK);
        painter.rect_filled(row_rect.shrink2(Vec2::new(6.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), bg);
        let bar_on = selected || stitch_on;
        let bar_p = crate::ui::motion::t(ui.ctx(), egui::Id::new(("sb_row_bar", &row.key)), bar_on, crate::ui::motion::TICK);
        if bar_p > 0.001 {
            let bar = row_bar_rect(row_rect, stitch_on, bar_p);
            painter.rect_filled(
                bar,
                egui::Rounding::same(theme::RADIUS_SMALL),
                if stitch_on { theme::accent() } else { theme::morandi(0) },
            );
            app.sidebar.row_bar_hit = Some(bar);
        }

        let indent = row.depth as f32 * INDENT;
        let base_x0 = row_rect.left() + ROW_CONTENT_X + indent;
        // Ordinary folders reserve extra room for the wide fold pictogram; documents/archive retain their column.
        let x0 = base_x0 + if row.kind == RowKind::Folder { FOLDER_ICON_EXTRA } else { 0.0 };

        // 展开箭头
        let mut chevron_hit = false;
        if row.has_children && !file_browser {
            // Chevron stays immediately right of the selected-row bar; the widened folder pictogram begins after it.
            let chev = Rect::from_center_size(egui::pos2(base_x0 - 8.25, row_rect.center().y), Vec2::new(14.0, 14.0));
            // 展开三角：名字带文件名（一排三角分不清展的是哪一行），展开态也交给树
            let ch = a11y::interact_with(
                ui,
                chev,
                egui::Id::new(("chev", &row.key)),
                Sense::click(),
                Role::Button,
                format!("{}：{}", if row.expanded { "收起" } else { "展开" }, row.title),
                |b| b.set_expanded(row.expanded),
            );
            chevron(&painter, chev.center(), row.expanded, theme::ink_faint());
            if ch.clicked() {
                chevron_hit = true;
                toggled = Some(row.key.clone());
            }
        }

        // B3 文件类型图标。
        // 只在**没有**展开三角时画：两者抢同一个槽位（三角中心 x0-2，图标中心 x0-1），
        // 而 has_children 的行本来就是目录，按卡片要求"三角保持不变"。
        // 槽位宽度控制在标题起点（x0+8）左边，所以有没有图标的行文字起点都一样，
        // 缩进不会一深一浅地跳。
        if row.kind == RowKind::Archive {
            // 归档区：画成底栏那个"归档箱"，一眼分得出它不是普通目录
            let slot = row_archive_icon_slot(row_rect, row.depth);
            super::actions::paint_footer_icon(
                &painter,
                slot,
                super::actions::FooterBtn::Archive,
                if selected { theme::ink() } else { theme::morandi(4) },
            );
        } else if let Some(icon) = icon_for(row.path.as_ref().and_then(|p| p.to_str()), row.kind) {
            // Documents, imported books and ordinary folders all share one icon column. Folder rows keep
            // their expand chevron on the left and the pictogram here; empty folders get the icon too.
            let slot = if row.kind == RowKind::Folder { row_folder_icon_slot(row_rect, row.depth) } else { row_doc_icon_slot(row_rect, row.depth) };
            app.sidebar.row_icon_hit = Some((row.key.clone(), slot));
            // 选中行把图标提到正文色，其余时候它是配角
            let color = if selected { theme::ink() } else { icon_color(icon) };
            paint_icon(&painter, slot, icon, color);
        }

        // label：旧的颜色标记（红 / 绿 / 紫 / 青 / 米 或英文名）仍画成标题前的莫兰迪色点；
        // F-22 的卷 / 线标签是自由文本，不挤在标题前，作为页边小签放在行右侧（见下）。
        let mut text_x = x0 + 8.0;
        if let Some(label) = row.label.as_deref().filter(|l| is_color_label(l)) {
            let c = label_color(label);
            painter.circle_filled(egui::pos2(text_x + 3.0, row_rect.center().y), 3.5, c);
            text_x += 12.0;
        }

        // ---- 行右侧的「页边」——从右往左只有 字数 / 卷线小签 ----
        // 产品简化批三：状态批校记号与旧 status 自由文本都不再显示（manifest 的 meta.status 仍兼容读取，只是不上屏）。
        //
        // 行尾要放图标（归档 / 锁定）时，字要给它们让位——不然字压在图标的圈里，
        // 两个都看不清。让位宽度 = 图标 18 + 两侧留白。
        let tail_w = row_tail_width(&row, binder_mode, row_hovered);
        let cy = row_rect.center().y;
        let small_font = egui::FontId::new(10.5, egui::FontFamily::Proportional);
        // R3 顺序数字尾标：吃掉 tail 区自己的宽度（紧贴行右端内边距；有归档/锁图标时让在它左侧且保持间隔），
        // 后续字数/卷签/标题裁剪都从 badge 左边再留 6px，因此不会盖住或挤压标题正文。
        let badge_font_size = 10.5_f32;
        let badge_layout = stitch_order.map(|order| {
            let text = order.to_string();
            let galley = painter.layout_no_wrap(text.clone(), egui::FontId::new(badge_font_size, egui::FontFamily::Monospace), theme::accent());
            let bw = (galley.size().x + 10.0).max(18.0);
            let content_right = row_rect.right() - 12.0 - tail_w;
            let rect = Rect::from_min_size(egui::pos2(content_right - bw, cy - 9.0), Vec2::new(bw, 18.0));
            (order, text, galley, rect)
        });
        let mut margin_left = row_rect.right() - 12.0 - tail_w;
        if let Some((_, _, _, rect)) = &badge_layout {
            margin_left = rect.left() - 6.0;
        }
        let right_text = if row.words > 0 { format!("{}", row.words) } else { String::new() };
        let right_w = if right_text.is_empty() {
            0.0
        } else {
            painter.layout_no_wrap(right_text.clone(), small_font.clone(), theme::ink_faint()).size().x
        };
        let words_right = margin_left;
        if right_w > 0.0 {
            margin_left -= right_w + 8.0;
        }

        // 标题（裁到页边之前：页边有字 / 记号时标题不会压上去）
        let title_font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
        let title_color = match row.kind {
            RowKind::Missing => theme::danger_soft(),
            RowKind::Section => theme::ink_faint(),
            RowKind::External => theme::ink_dim(),
            _ => theme::ink(),
        };
        let clip_right = (margin_left - 6.0).max(text_x + 12.0);
        // 标题放不下时**收成省略号**，不再硬裁：硬裁会把最后一个字劈成半个（「灰尘」只剩「灰」），
        // 读者看不出是名字长还是被字数压住。truncate_at_width 自带「…」收尾（卷线小签用的就是这一招）。
        let title_room = (clip_right - text_x).max(12.0);
        let mut title_job = egui::text::LayoutJob::simple_singleline(row.title.clone(), title_font.clone(), title_color);
        title_job.wrap = egui::text::TextWrapping::truncate_at_width(title_room);
        let title_galley = painter.layout_job(title_job);
        let title_w = title_galley.size().x;
        painter.galley(egui::pos2(text_x, cy - title_galley.size().y * 0.5), title_galley, title_color);

        // F-22 卷 / 线小签：跟在标题后面，像稿纸上的行间小注（比标题小一号、浅一档，不是徽章 / 胶囊）。
        // 右缘不能越过页边（字数 / 记号 / 行尾图标的地盘）；标题太长没地方时整枚不画，
        // 放得下多少画多少（放不下用省略号收尾），全值在检查器里看。
        if let Some(tag) = row.label.as_deref().filter(|l| !l.trim().is_empty() && !is_color_label(l)) {
            let tag_x = text_x + title_w + 8.0;
            let avail = margin_left - 6.0 - tag_x;
            if avail >= 24.0 {
                let mut job = egui::text::LayoutJob::simple_singleline(tag.to_string(), small_font.clone(), theme::ink_faint());
                job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
                let galley = painter.layout_job(job);
                let gh = galley.size().y;
                painter.galley(egui::pos2(tag_x, cy - gh * 0.5), galley, theme::ink_faint());
            }
        }

        // 页边：只有字数（没有状态记号）
        if right_w > 0.0 {
            painter.text(egui::pos2(words_right, cy), Align2::RIGHT_CENTER, right_text, small_font.clone(), theme::ink_faint());
        }

        // ---- R3：行尾拼接顺序数字尾标（淡墨底小圆/胶囊 + accent 数字/细边，低调纸墨）----
        if let Some((order, text, galley, rect)) = badge_layout {
            let round = egui::Rounding::same(rect.height() * 0.5);
            let fill = theme::accent_wash();
            let ac = theme::accent();
            let border = theme::alpha(ac, 165);
            let text_color = theme::accent();
            painter.rect_filled(rect, round, fill);
            painter.rect_stroke(rect, round, egui::Stroke::new(1.0_f32, border));
            let gs = galley.size();
            let text_rect = Rect::from_min_size(egui::pos2(rect.center().x - gs.x * 0.5, rect.center().y - gs.y * 0.5), gs);
            painter.galley(text_rect.min, galley, text_color);
            app.sidebar.stitch_badges.push(crate::stitch::StitchBadge {
                key: row.key.clone(),
                order,
                text,
                rect,
                text_rect,
                fill,
                border,
                text_color,
                font_size: badge_font_size,
                title_clip_right: clip_right,
            });
        }

        // ---- 行尾图标（用户 #6 / #8）----
        //
        // - 锁着：**一直**显示锁（锁定状态要能一眼看见，不是悬停才有）
        // - 工程模式的普通文档：**悬停**才冒出归档图标，点一下即归档（#6 的原话）
        // - 锁着的文档不显示归档图标（#8：禁止归档），显示锁
        // - 已经在归档区里的不再显示归档图标（已经归过了）
        if let Some(icon) = tail_icon_for(&row, binder_mode, row_hovered) {
            let rect = Rect::from_center_size(
                egui::pos2(row_rect.right() - 21.0, row_rect.center().y),
                Vec2::new(18.0, 18.0),
            );
            let name = match icon {
                super::actions::TailIcon::Archive => {
                    if app.lang == crate::i18n::Lang::Zh { "归档这份文档" } else { "Archive this doc" }
                }
                super::actions::TailIcon::Lock => {
                    if app.lang == crate::i18n::Lang::Zh { "已锁定：不能编辑、不能归档" } else { "Locked: no editing or archiving" }
                }
            };
            // 锁只做显示（点它不动手）；归档图标是可点的。
            //
            // 命中判定用**原始指针**（按下→松开都在图标里才算一次点击）：
            // 图标是叠在行上面画的，`ui.interact` 的 clicked() 会被下面那一行的
            // `click_and_drag` 抢走（实测按下去图标就 hovered=false，永远点不动）。
            let tail_resp = if matches!(icon, super::actions::TailIcon::Archive) {
                let r = a11y::interact(ui, rect, egui::Id::new(("sbtail", &row.key)), Sense::click(), Role::Button, name);
                if r.hovered() {
                    painter.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let r = r.on_hover_text(name);
                let (pressed_now, released_now, inside) = ui.input(|i| {
                    let p = i.pointer.interact_pos();
                    (
                        i.pointer.any_pressed(),
                        i.pointer.any_released(),
                        p.map(|q| rect.contains(q)).unwrap_or(false),
                    )
                });
                // 按下和松开都落在图标里才算一次点击（松开那一帧 egui 已经把
                // `press_origin` 清成 None 了，所以按下这一帧自己记一笔）
                if pressed_now && inside {
                    app.sidebar.tail_pressed = Some(row.key.clone());
                }
                if released_now && inside && app.sidebar.tail_pressed.as_deref() == Some(row.key.as_str()) {
                    tail_clicked = Some(row.key.clone());
                }
                Some(r)
            } else {
                let r = a11y::interact(ui, rect, egui::Id::new(("sbtail", &row.key)), Sense::hover(), Role::Image, name);
                let _ = r.on_hover_text(name);
                None
            };
            let _ = tail_resp;
            let color = if row.locked {
                theme::danger_soft()
            } else if selected || row_hovered {
                theme::ink()
            } else {
                theme::ink_dim()
            };
            let btn = match icon {
                super::actions::TailIcon::Archive => super::actions::FooterBtn::Archive,
                super::actions::TailIcon::Lock => super::actions::FooterBtn::Lock,
            };
            super::actions::paint_footer_icon(&painter, rect, btn, color);
            app.sidebar.tail_hits.push(super::actions::TailHit {
                key: row.key.clone(),
                icon,
                rect,
            });
        }

        // 重命名态：这一行画输入框
        if let Some((rk, buf)) = app.sidebar.renaming.clone() {
            if rk == row.key {
                let edit_rect = Rect::from_min_size(egui::pos2(text_x, row_rect.top() + 5.0), Vec2::new(row_rect.right() - text_x - 12.0, ROW_H - 10.0));
                rename_rect = Some(edit_rect);
                let mut tmp = buf.clone();
                let out = ui.put(
                    edit_rect,
                    egui::TextEdit::singleline(&mut tmp)
                        // 显式 Id：ui.put 的自动 Id 由位置推出来，行号一变焦点就丢
                        .id_source("orditex_sidebar_rename")
                        .font(egui::FontId::new(13.0, egui::FontFamily::Proportional)),
                );
                a11y::name_input(
                    ui.ctx(),
                    out.id,
                    if app.lang == crate::i18n::Lang::Zh { "重命名文件" } else { "Rename file" },
                );
                // 焦点仲裁（这条被验收打过三次）：
                // - 只在**还没拿到过**焦点时抢一次
                // - 拿到过之后又失去焦点 = 用户点到别处 → 提交
                // 之前每帧无条件 request_focus，TextField 永远不会 lost_focus，
                // 于是"失焦提交"和"点外面提交"两条路都进不去。
                let had_focus = app.sidebar.rename_focused;
                if out.has_focus() {
                    app.sidebar.rename_focused = true;
                } else if !had_focus {
                    out.request_focus();
                } else {
                    // 曾经有焦点、现在没了 → 用户点击了别处
                    if validate_name(&tmp).is_ok() && !tmp.trim().is_empty() && tmp != row.title {
                        commit_rename(app, &rk, &tmp);
                    } else {
                        app.sidebar.renaming = None;
                        app.sidebar.rename_focused = false;
                    }
                    app.sidebar.rename_blurred = true;
                    continue;
                }
                app.sidebar.renaming = Some((rk.clone(), tmp.clone()));
                // 单行 TextEdit 会把 Enter/Esc 从事件里消费掉，所以用"它自己的"
                // lost_focus + 事件判定；另外在控件有焦点时直接读 key_pressed。
                let (enter, esc) = (enter_key, esc_key);
                if esc {
                    // Esc = 放弃
                    app.sidebar.renaming = None;
                    app.sidebar.rename_blurred = false;
                } else if enter {
                    // 只在这一帧**开始时**就已经在重命名才提交（防 multipass 同帧二次触发）
                    if renaming_at_start.is_some() {
                        commit_rename(app, &rk, &tmp);
                    }
                } else if out.lost_focus() {
                    // **失焦即提交**（大多数文件管理器都这样）。原来的实现要求按 Enter，
                    // 但 Enter 在无焦点窗口/远程桌面/注入输入这些场景下根本到不了 egui，
                    // 结果就是"字都打进去了却永远改不了名"（e2e-new 实测）。
                    // 提交失败（重名/非法）就退回编辑态，让用户继续改。
                    if validate_name(&tmp).is_ok() && !tmp.trim().is_empty() && tmp != row.title {
                        commit_rename(app, &rk, &tmp);
                    } else {
                        app.sidebar.renaming = None;
                        app.sidebar.rename_blurred = false;
                    }
                }
                continue;
            }
        }

        // F2 = 重命名当前选中行（Windows 资源管理器 / VS Code 的惯例）。
    // 双击也能进，但双击依赖 0.5s 内的两次点击，慢手和注入输入都会漏；F2 是稳定入口。
    if let (Some((rk, buf)), true) = (renaming_at_start.clone(), f2_key) {
        // 用户验收 T10：再按一次 F2 应该**提交**（当作"确定"），不是放弃
        if validate_name(&buf).is_ok() && !buf.trim().is_empty() {
            commit_rename(app, &rk, &buf);
        } else {
            app.sidebar.renaming = None;
            app.sidebar.rename_focused = false;
            app.sidebar.rename_blurred = false;
        }
    } else if app.sidebar.renaming.is_none() && f2_key {
        if let Some(key) = app.sidebar.selected.clone() {
            if let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key).cloned() {
                if matches!(row.kind, RowKind::Doc | RowKind::Folder) {
                    app.sidebar.renaming = Some((key, row.title.clone()));
                    app.sidebar.rename_blurred = false;
                    app.sidebar.rename_focused = false;
                }
            }
        }
    }

    // 几何兜底：本帧有按下且落在重命名框之外 → 提交
    // （egui 不会因为点别处就自动把焦点从 TextEdit 拿走，这条兜住"焦点没变"的情况）
    if let (Some((rk, buf)), Some(er)) = (renaming_at_start.clone(), rename_rect) {
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .map(|p| !er.expand(2.0).contains(p))
                    .unwrap_or(false)
        });
        if outside {
            if validate_name(&buf).is_ok() && !buf.trim().is_empty() {
                commit_rename(app, &rk, &buf);
            } else {
                app.sidebar.renaming = None;
                app.sidebar.rename_focused = false;
            }
        }
    }

    // 交互
        // 连续预览换路径：Binder 里 Ctrl+左键点击是 toggle 多选（不打开、不重命名、不计双击）。
        let ctrl_down = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
        if resp.clicked() && ctrl_down && binder_mode && !chevron_hit {
            stitch_clicked = Some(row.clone());
            app.sidebar.last_click_at = -10.0;
            continue;
        }
        // 双击判定**自己数**（0.5s 窗口），不用 egui 的 double_clicked：
        // egui 的窗口是 0.3s 且依赖它自己的 click 结算时机，注入输入/慢手都会漏。
        let mut is_double = false;
        if resp.clicked() {
            let now = ui.input(|i| i.time);
            if row.key == app.sidebar.last_click_key && now - app.sidebar.last_click_at <= 0.5 {
                is_double = true;
                app.sidebar.last_click_at = -10.0; // 消费掉，避免三击又触发一次
            } else {
                app.sidebar.last_click_key = row.key.clone();
                app.sidebar.last_click_at = now;
            }
        }
        // Double-click the visible title text of a document/folder -> inline rename. Double-click an icon or
        // blank part of a document row still opens a new tab; a file-browser folder icon still enters it.
        let click_on_label = ui.input(|i| i.pointer.interact_pos()).map(|p| {
            let label_right = (text_x + title_w).min(clip_right);
            row_rect.contains(p) && p.x >= text_x - 1.0 && p.x <= label_right + 2.0
        }).unwrap_or(false);
        let renameable_row = matches!(row.kind, RowKind::Doc | RowKind::External | RowKind::Folder) && !row.archived && !row.locked;
        if is_double && click_on_label && renameable_row {
            app.sidebar.last_click_at = -10.0;
            app.sidebar.last_click_key.clear();
            app.sidebar.renaming = Some((row.key.clone(), row.title.clone()));
            app.sidebar.rename_blurred = false;
            app.sidebar.rename_focused = false;
            continue;
        }
        // A：文件浏览器里文件夹图标/空白处双击 = 「进入目录」；文字部分已在上方优先进入重命名。
        if is_double && file_browser && row.kind == RowKind::Folder {
            app.sidebar.last_click_key.clear();
            enter_file_dir = Some(row.clone());
            continue;
        }
        if is_double && matches!(row.kind, RowKind::Doc | RowKind::External) {
            // 双击文档图标/行空白 = 在新标签中打开；单击只是导航。重命名走文字双击 / F2 / 右键。
            app.sidebar.last_click_at = -10.0;
            app.sidebar.last_click_key.clear();
            open_in_new_tab = Some(row.key.clone());
            continue;
        }
        if is_double && row.kind == RowKind::Folder {
            // 工程 Binder 的文件夹沿用原双击重命名；文件模式文件夹已在上面优先解释为进入目录/工程切换。
            let name = row.title.clone();
            app.sidebar.renaming = Some((row.key.clone(), name));
            app.sidebar.rename_blurred = false;
            app.sidebar.rename_focused = false;
            continue;
        } else if resp.clicked() && !chevron_hit {
            if file_browser && row.kind == RowKind::Folder {
                // 文件模式单击文件夹：仅 selected，不 open_row/toggle/改名/进入。
                file_select_only = Some(row.key.clone());
            } else {
                clicked = Some(row.key.clone());
            }
        }
        // 右键这一行：菜单内容由 `actions::menu_for` 决定（纯函数）
        if resp.secondary_clicked() {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                right_clicked = Some((row.clone(), p));
            }
        }
        // 可拖：普通未锁文档/外部文件（原有）；R3 归档里的普通文档也可拖出还原（归档无锁定概念）。
        let drag_archived_doc = row.kind == RowKind::Doc && row.archived;
        let drag_folder_to_archive = row.kind == RowKind::Folder && !row.archived && !row.locked;
        if resp.drag_started()
            && row.kind != RowKind::Archive
            && row.key != crate::ui::trash::TRASH_KEY
            && (drag_archived_doc || drag_folder_to_archive || (matches!(row.kind, RowKind::Doc | RowKind::External) && !row.archived && !row.locked))
        {
            drag_started = Some((row.key.clone(), row_rect.center()));
        }
        // 落点判定（拖动中）
        if let Some(drag) = &app.sidebar.drag {
            // Use stable pointer hit geometry, not resp.hovered(): while dragging, egui keeps the source row
            // hovered/captured, so target stayed stuck on the dragged row and the indicator never followed.
            if drag.active && drag.key != row.key && pointer_in_row {
                // 拖拽源分类：普通可归档文档 / 归档里待还原文档。
                let (src_archived_doc, src_normal, src_can_archive, src_folder) = app
                    .sidebar
                    .rows
                    .iter()
                    .find(|r| r.key == drag.key)
                    .map(|r| {
                        (
                            r.kind == RowKind::Doc && r.archived,
                            matches!(r.kind, RowKind::Doc | RowKind::External) && !r.archived && !r.locked,
                            r.kind == RowKind::Doc && !r.archived && !r.locked,
                            r.kind == RowKind::Folder && !r.archived && !r.locked,
                        )
                    })
                    .unwrap_or((false, false, false, false));
                // 普通非归档文件夹可作落点（空文件夹也可以）；回收站不作落点。
                let target_plain_folder = row.kind == RowKind::Folder && !row.archived && row.key != crate::ui::trash::TRASH_KEY;
                let target_archive = row.kind == RowKind::Archive && row.key == orditex_store::Project::archive_root();
                // 文件模式没有清单排序：只允许把文件拖进文件夹（或空白根区移回根）；工程 Binder 仍可插到文档前排序。
                let plain_files = app.project.is_none() && app.sidebar.mode() == Mode::Files;
                let target_orderable = !plain_files && matches!(row.kind, RowKind::Doc | RowKind::External) && !row.archived && !row.locked;
                // 文件夹也可是拖动源：不能放到自己或自己的子孙里；文件夹行的上/下边缘是「同级插到它前/后」，行中间才是「放进它内部」。
                let folder_cycle = src_folder
                    && (row.key == drag.key || row.key.strip_prefix(&format!("{}/", drag.key)).is_some());
                let src_movable = (src_normal || src_folder) && !folder_cycle;
                let dragging_down = app
                    .sidebar
                    .drag
                    .as_ref()
                    .and_then(|d| d.target.as_deref().map(|t| (d.key.as_str(), t)))
                    .and_then(|(src, t)| Some(app.sidebar.rows.iter().position(|r| r.key == src)? < app.sidebar.rows.iter().position(|r| r.key == t)?))
                    .unwrap_or(false);
                let mut into = target_plain_folder || (target_archive && (src_can_archive || src_folder));
                if src_folder && target_plain_folder {
                    if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                        let rel_y = (p.y - row_rect.top()) / row_rect.height().max(1.0);
                        // 只认“顺方向”的边缘：向下拖到目标文件夹底缘→插到它后面；向上拖到顶缘→插到它前面。
                        // 反方向边缘与行中间都按「放进该文件夹」处理，避免误把想放入的操作变成同级排序。
                        if (dragging_down && rel_y > 0.70) || (!dragging_down && rel_y < 0.30) {
                            into = false;
                        }
                    }
                }
                // R3：普通文档可拖入归档箱；归档文档只能拖到普通文件夹（还原），拖到根区另由 ROOT_DROP 处理。
                let valid_drop = if plain_files {
                    target_plain_folder && src_normal
                } else if src_archived_doc {
                    target_plain_folder
                } else {
                    (target_plain_folder && src_movable)
                        || (target_archive && (src_can_archive || src_folder))
                        || (target_orderable && src_movable)
                };
                // 进文件夹/归档箱都是「放入」描边；文档前排序才画插入线。归档内部其它节点不接受还原，不给提示。
                if valid_drop { drop_into = Some((row.key.clone(), into)); }
                // 落点提示线
                drop_feedback = Some((row.key.clone(), row_rect, into, dragging_down));
            }
        }
    }

    // Drop indicator is painted after all rows so it is never covered by the next row's background.
    // OUTSIDE/between siblings: warm morandi horizontal insertion line with a round start knob at the exact boundary.
    // INSIDE a folder/archive: rounded outline around the destination row + inner left bar and soft wash.
    if let Some((key, rr, into, down)) = drop_feedback {
        let fb_id = egui::Id::new(("sb_drop_feedback", key));
        let fb_t = crate::ui::motion::enter(ui.ctx(), fb_id, true, crate::ui::motion::TICK);
        let mut fp = painter.clone();
        fp.multiply_opacity(0.45 + 0.55 * fb_t);
        let ink = theme::morandi(0);
        if !into {
            let ly = if down { rr.bottom() - 1.0 } else { rr.top() + 1.0 };
            let x0 = rr.left() + 18.0; let x1 = rr.right() - 14.0;
            fp.line_segment([egui::pos2(x0, ly), egui::pos2(x1, ly)], egui::Stroke::new(2.5, ink));
            fp.circle_filled(egui::pos2(x0, ly), 3.0, ink);
        } else {
            let pill = rr.shrink2(Vec2::new(6.0, 2.0));
            fp.rect_filled(pill, egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::sidebar(), ink, 0.12));
            fp.rect_stroke(pill, egui::Rounding::same(theme::RADIUS_SMALL), egui::Stroke::new(1.6, ink));
            let bar = Rect::from_min_max(egui::pos2(rr.left() + 11.0, rr.top() + 7.0), egui::pos2(rr.left() + 14.5, rr.bottom() - 7.0));
            fp.rect_filled(bar, egui::Rounding::same(1.75), ink);
        }
    }

    // 批 A：拖动普通工程文档时绘制轻量纸片 ghost（仅绘制、不注册交互，永不挡命中）。
    // 位置 = 当前指针 + 固定偏移 1:1 跟手，没有拖尾/缓动/回弹；Off 时仍完整可见（enter 直接 1），只不做淡入。
    if let Some(drag) = app.sidebar.drag.clone() {
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if drag.active && pointer_down && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if let Some(ptr) = ui.input(|i| i.pointer.interact_pos()) {
                let title = app.sidebar.rows.iter().find(|r| r.key == drag.key).map(|r| r.title.clone()).unwrap_or_else(|| drag.key.clone());
                let ghost_id = egui::Id::new(("drag_ghost", drag.key.as_str()));
                let grow = crate::ui::motion::enter(ui.ctx(), ghost_id, true, crate::ui::motion::TICK);
                // 原行随 ghost 抬起 90ms 内从 1.0→0.62 渐淡；ghost 自身 0.55→1.0 渐入；位置始终 1:1 跟手无回弹。
                if let Some((_, src)) = app.sidebar.row_hits.iter().find(|(k, _)| k == &drag.key) {
                    let fade = theme::sidebar().gamma_multiply(1.0 - 0.38 * grow);
                    painter.rect_filled(*src, egui::Rounding::same(theme::RADIUS_SMALL), fade);
                }
                let mut gp = ui.painter_at(area);
                gp.multiply_opacity(0.55 + 0.45 * grow); // 首帧已可见，90ms 内到完整纸片浓度
                let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                let galley = gp.layout_no_wrap(title, font, theme::ink());
                let gw = (galley.size().x + 50.0).clamp(104.0, (area.width() - 20.0).max(80.0));
                let gh = ROW_H;
                let gx = (ptr.x + 14.0).clamp(area.left() + 6.0, (area.right() - gw - 6.0).max(area.left() + 6.0));
                let gy = (ptr.y - gh * 0.5).clamp(area.top() + 4.0, (area.bottom() - gh - 4.0).max(area.top() + 4.0));
                let gr = Rect::from_min_size(egui::pos2(gx, gy), Vec2::new(gw, gh));
                app.sidebar.drag_ghost_rect = Some(gr);
                // 略抬层级：一层很淡的纸边落影 + paper 纸片；不是玻璃/没有渐变。
                crate::ui::kit::paint_shadow(&gp, gr, theme::RADIUS_SMALL, true);
                gp.rect_filled(gr, egui::Rounding::same(theme::RADIUS_SMALL), theme::paper());
                gp.circle_filled(egui::pos2(gr.left() + 14.0, gr.center().y), 3.0, theme::morandi(0));
                let tp = gp.with_clip_rect(Rect::from_min_max(egui::pos2(gr.left() + 24.0, gr.top()), egui::pos2(gr.right() - 6.0, gr.bottom())));
                tp.galley(egui::pos2(gr.left() + 24.0, gr.center().y - galley.size().y * 0.5), galley, theme::ink());
            }
        }
    }

    // 根区域落点：拖动中指针在列表空白处（不在任何行上）→ 移到工程根（移出当前文件夹）。
    if let Some(drag) = &app.sidebar.drag {
        if drag.active {
            if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
                if area.contains(p) && p.x < area.right() - 16.0 && !app.sidebar.row_hits.iter().any(|(_, r)| r.contains(p)) {
                    drop_into = Some((super::view::ROOT_DROP.to_string(), false));
                }
            }
        }
    }
    if matches!(&drop_into, Some((t, _)) if t == super::view::ROOT_DROP) {
        let ly = (area.top() + app.sidebar.rows.len() as f32 * ROW_H - scroll).clamp(area.top() + 2.0, area.bottom() - 2.0);
        painter.line_segment([egui::pos2(area.left() + 12.0, ly), egui::pos2(area.right() - 12.0, ly)], egui::Stroke::new(2.0_f32, theme::morandi(0)));
    }

    // P3b：回收站段接在所有 manifest 行之后（同一视口、同一滚动偏移；不是浮层）。
    if let Some(plan) = &trash_plan {
        let ty = area.top() + trash_top_rel - scroll;
        crate::ui::trash::draw_embedded(ui, area, ty, app, plan);
    }

    // 处理交互结果
    if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
            let _ = writeln!(f, "frame: toggled={:?} clicked={:?} rows={} drag={:?}", toggled, clicked, app.sidebar.rows.len(), app.sidebar.drag.is_some());
        }
    }
    if let Some(row) = stitch_clicked {
        app.stitch_ctrl_click_row(&row);
    }
    if let Some(k) = file_select_only {
        app.sidebar.selected = Some(k);
    }
    if let Some(row) = enter_file_dir {
        enter_file_directory(app, &row);
    }
    if let Some(k) = open_in_new_tab {
        app.sidebar.selected = Some(k.clone());
        open_row_in_new_tab(app, &k);
    }
    if let Some(k) = toggled {
        // 折叠/展开视为离开预览上下文：脏则先问；取消时保持原展开态与预览。
        if app.stitch_try_leave(crate::stitch::StitchPending::ToggleFolder(k.clone())) {
            app.sidebar.toggle(&k);
        }
    }
    if let Some((k, pos)) = drag_started {
        app.sidebar.drag = Some(DragState { key: k, start: pos, active: false, target: None, into: false });
    }
    // Esc / 失焦 / 松键取消：拖拽状态与 ghost 当帧清除；正常松键只在按钮已松开时按当前有效落点提交。
    let drag_escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let pointer_down = ui.input(|i| i.pointer.any_down());
    let mut d = app.sidebar.drag.take();
    if drag_escape { d = None; }
    if let Some(mut d) = d.take() {
        let mut cancel = false;
        match ui.input(|i| i.pointer.interact_pos()) {
            Some(p) => { if p.distance(d.start) > 6.0 { d.active = true; } }
            None => { if d.active { cancel = true; } }
        }
        if let Some((t, into)) = drop_into { d.target = Some(t); d.into = into; } else { d.target = None; d.into = false; }
        if cancel {
            // 指针丢失：取消，不提交、不留 ghost。
        } else if !pointer_down {
            if d.active {
                if let Some(target) = d.target.take() {
                    if target != d.key {
                        crate::sidebar::view::apply_drop(app, &d.key, &target, d.into);
                    }
                }
            }
        } else {
            app.sidebar.drag = Some(d);
        }
    }

    if ui.input(|i| i.pointer.any_released()) {
        app.sidebar.tail_pressed = None;
    }
    // 行尾归档图标：工程模式点一下即归档进 .orditex/archive（文档保留在归档特殊箱里）。
    // 命中尾标这一下不再当成行点击打开文档。
    let tail_fired = tail_clicked.is_some();
    if let Some(k) = tail_clicked {
        let now = ui.input(|i| i.time);
        app.sidebar.selected = Some(k.clone());
        super::actions::archive_row(app, &k, now);
    }

    // 右键兜底：行里还有展开箭头、归档/锁定尾标等子控件，它们会先吃掉指针；
    // 只信 `resp.secondary_clicked()` 时，右键落在图标/文字边缘可能整行都没反应。
    // 直接在原始指针事件里拿右键松开的位置，再按本帧行矩形找所属行（与自绘菜单同一思路）。
    if right_clicked.is_none() {
        let released_at = ui.input(|i| {
            i.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        });
        if let Some(pos) = released_at {
            if let Some((key, _)) = app.sidebar.row_hits.iter().find(|(_, r)| r.contains(pos)) {
                if let Some(row) = app.sidebar.rows.iter().find(|r| &r.key == key) {
                    right_clicked = Some((row.clone(), pos));
                }
            }
        }
    }

    // 右键：工程模式给打开/重命名/归档/锁定/检查器等，归档区给还原/清空/删除，文件模式给打开/重命名/删除。
    if let Some((row, pos)) = right_clicked {
        app.sidebar.selected = Some(row.key.clone());
        super::actions::open_menu(app, &row, pos);
    } else {
        // 批 A：列表空白处（无行命中，含行下方空白；排除滚动条 16px 轨道）右键 → 根菜单（新建文件/文件夹）。
        let blank_right = ui.input(|i| {
            i.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        }).filter(|p| {
            area.contains(*p)
                && p.x < area.right() - 16.0
                && !app.sidebar.row_hits.iter().any(|(_, r)| r.contains(*p))
                && ui.rect_contains_pointer(area)
        });
        if let Some(pos) = blank_right { super::actions::open_root_menu(app, pos); }
    }

    if !tail_fired {
        if let Some(k) = clicked {
            // 再次普通点击侧栏任一文档：无未保存编辑 → 关预览清多选再打开；脏 → 保存/不保存/取消。
            // 取消（返回 false）时既不打开目标，也不改当前活动标签/sidebar.selected。
            if app.stitch_try_leave(crate::stitch::StitchPending::OpenRow(k.clone())) {
                app.sidebar.selected = Some(k.clone());
                open_row_in_current_tab(app, &k);
            } else {
                // 已弹离开提示：别让取消后紧接着的再次点击被误判成双击重命名。
                app.sidebar.last_click_at = -10.0;
            }
        }
    }
    // 列表空白处普通左键（无 Ctrl、非行内、非滚动条轨道）：
    if let Some(pos) = ui.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers, .. }
                if !(modifiers.ctrl || modifiers.command) => Some(*pos),
            _ => None,
        })
    }) {
        let blank = ui.rect_contains_pointer(area)
            && area.contains(pos)
            && pos.x < area.right() - 16.0
            && !app.sidebar.row_hits.iter().any(|(_, r)| r.contains(pos));
        if blank {
            app.stitch_on_blank_click();
        }
    }
}

/// 行尾图标的占位宽度（字要让开多少）
fn row_tail_width(row: &Row, binder_mode: bool, hovered: bool) -> f32 {
    if tail_icon_for(row, binder_mode, hovered).is_some() {
        26.0
    } else {
        0.0
    }
}

/// 这一行该不该在行尾画图标、画哪个（纯函数，用例直接测）。
///
/// - 锁着 → 锁（一直有，用户 #8：锁定状态在行尾显示锁定图标）
/// - 工程模式 + 可归档的文档 + 悬停 → 归档（用户 #6）
/// - 归档区里的、非文档的、文件模式的 → 不画
pub fn tail_icon_for(row: &Row, project_mode: bool, hovered: bool) -> Option<super::actions::TailIcon> {
    // 最新方向：工程模式普通文档悬停显示归档图标；锁定一直显示锁且不可点；文件模式不画尾标（右键删除即可）。
    if !project_mode {
        return None;
    }
    // 归档没有锁定概念：归档箱/归档内任何行（即使旧 Row 快照带 locked=true）不画锁/解锁尾标。
    if row.archived || row.kind == RowKind::Archive {
        return None;
    }
    if row.locked && matches!(row.kind, RowKind::Doc | RowKind::Missing | RowKind::External) {
        return Some(super::actions::TailIcon::Lock);
    }
    if row.kind == RowKind::Doc && !row.archived && hovered {
        return Some(super::actions::TailIcon::Archive);
    }
    None
}

/// Windows 文件名非法字符与保留名
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("名字不能为空".into());
    }
    if name.len() > 120 {
        return Err("名字太长（>120 字符）".into());
    }
    for c in ['<', '>', ':', '"', '|', '?', '*', '/', '\\'] {
        if name.contains(c) {
            return Err(format!("不能包含 {c}"));
        }
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err("结尾不能是空格或点".into());
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    const RESERVED: &[&str] = &["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];
    if RESERVED.contains(&stem.as_str()) {
        return Err(format!("{stem} 是 Windows 保留名"));
    }
    Ok(())
}

/// 提交重命名：改磁盘 + 改 manifest

/// 找第 `nth` 个标题的字节位置。同名标题靠序号区分。
fn find_heading_byte(text: &str, title: &str, nth: usize) -> Option<usize> {
    let mut seen = 0usize;
    let mut off = 0usize;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if hashes >= 1 && hashes <= 6 && t[hashes..].starts_with(' ') {
            let name = t[hashes..].trim().trim_end_matches('#').trim();
            if name == title {
                if seen == nth {
                    return Some(off + (line.len() - t.len()));
                }
                seen += 1;
            }
        }
        off += line.len();
    }
    None
}

pub(crate) fn commit_rename(app: &mut OrditexApp, key: &str, new_name: &str) {
    if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
            let _ = writeln!(f, "commit_rename key={key} new={new_name}");
        }
    }
    app.sidebar.renaming = None;
    if let Err(msg) = validate_name(new_name) {
        app.sidebar.toast(msg, ui_time(app));
        return;
    }
    let Some(row) = app.sidebar.rows.iter().find(|r| r.key == key).cloned() else {
        return;
    };
    // PROJ-M03：工程打开时 Files 投影里的受管文件不能在普通文件模式改名（会绕过锁定/归档并让 manifest 失配）。
    if app.project.is_some() && app.sidebar.mode() == Mode::Files {
        if let Some(rel) = super::actions::managed_project_rel(app, key) {
            let zh = app.lang == crate::i18n::Lang::Zh;
            let msg = if app.project.as_ref().map(|p| p.is_locked(&rel)).unwrap_or(false) { if zh { "不能从「文件」页重命名已锁定的受管文档：请先在 Binder 解锁。" } else { "A locked managed document cannot be renamed from the Files view. Unlock it in the Binder first." } } else if zh { "受工程管理的文件不能在「文件」页重命名：请回到 Binder 重命名以同步工程清单与保护规则。" } else { "Project-managed files cannot be renamed from the Files view. Rename in the Binder so the manifest and protections stay in sync." };
            app.last_error = Some(msg.to_string()); app.sidebar.toast(msg, ui_time(app)); return;
        }
    }
    // 没有工程也要能改名：用侧栏当前的根目录（用户验收 S10 就撞在这条上——
    // 单文件打开的窗口点 F2 什么都不发生，只弹一句"只有工程模式支持重命名"）。
    let root = match app.project.as_ref() {
        Some(p) => p.root().to_path_buf(),
        None => match app.sidebar_root() {
            Some(r) => r,
            None => {
                app.sidebar.toast("找不到文件所在目录", ui_time(app));
                return;
            }
        },
    };
    if row.title == new_name {
        return;
    }
    let old_rel = row.key.clone();
    let is_folder = row.kind == RowKind::Folder;
    let parent = old_rel.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
    let ext = if is_folder { String::new() } else { old_rel.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default() };
    let has_ext = new_name.contains('.');
    // Folders are never given a file extension or stripped at a dot in their name (e.g. "Vol.1" stays intact).
    let file_name = if is_folder || has_ext || ext.is_empty() { new_name.to_string() } else { format!("{new_name}.{ext}") };
    let new_rel = if parent.is_empty() { file_name.clone() } else { format!("{parent}/{file_name}") };
    let src = root.join(&old_rel);
    let dst = root.join(&new_rel);
    if dst.exists() {
        app.sidebar.toast(format!("已存在：{new_rel}"), ui_time(app));
        return;
    }
    // 改扩展名会影响"这个文件还是不是 Markdown"，提示合并到成功消息里
    // （侧栏只有一个 toast 槽，单独弹会被后面的"已重命名"覆盖掉）
    let new_ext = new_rel.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    let ext_note = if !ext.is_empty() && !new_ext.is_empty() && !new_ext.eq_ignore_ascii_case(&ext) {
        format!("（扩展名 .{ext} → .{new_ext}，可能不再被识别为 Markdown）")
    } else {
        String::new()
    };
    match std::fs::rename(&src, &dst) {
        Ok(_) => {
            fn rename_node(nodes: &mut Vec<orditex_core::layout::ManifestNode>, old: &str, new: &str, title: &str) -> bool {
                for n in nodes.iter_mut() {
                    if n.path == old {
                        let prefix = format!("{old}/");
                        n.path = new.to_string();
                        n.title = title.to_string();
                        fn fix_children(cs: &mut Vec<orditex_core::layout::ManifestNode>, prefix: &str, new: &str) {
                            for c in cs.iter_mut() {
                                if let Some(rest) = c.path.strip_prefix(prefix) {
                                    c.path = format!("{new}/{rest}");
                                }
                                fix_children(&mut c.children, prefix, new);
                            }
                        }
                        fix_children(&mut n.children, &prefix, new);
                        return true;
                    }
                    if rename_node(&mut n.children, old, new, title) {
                        return true;
                    }
                }
                false
            }
            // 文件/文件夹改名后同步收藏相对路径（保留 id/别名），并更新已打开标签路径。
            app.board_favorite_retarget(&src, &dst);
            super::actions::retarget_open_docs(app, &src, &dst);
            let stem = if is_folder { new_name.to_string() } else { new_name.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_else(|| new_name.to_string()) };
            // 有工程才更新 manifest；没有工程就只改磁盘文件名
            //
            // 落盘失败**不能吞**（ST-17）：以前 `let _ = project.save()`，磁盘上的 project.json 还是旧的，
            // 下次启动 rescan 会把这个文件当新文档补登记 —— 用户排好的顺序/自定义标题/字数全丢。
            let mut manifest_err: Option<String> = None;
            if let Some(project) = app.project.as_mut() {
                rename_node(&mut project.manifest_mut().roots, &old_rel, &new_rel, &stem);
                if let Err(e) = project.save() {
                    manifest_err = Some(format!("{e}"));
                }
            }
            app.sidebar.selected = Some(new_rel);
            app.sidebar.invalidate();
            match manifest_err {
                Some(e) => app.sidebar.toast(
                    format!("文件已改名，但工程清单没写进磁盘（{e}）：重启后顺序/标题可能丢"),
                    ui_time(app),
                ),
                None => app.sidebar.toast(format!("已重命名{ext_note}"), ui_time(app)),
            }
        }
        Err(e) => app.sidebar.toast(format!("重命名失败：{e}"), ui_time(app)),
    }
}
/// 小三角：字体里没有 ▸/▾ 的字形，直接画
pub(crate) fn chevron(p: &egui::Painter, c: egui::Pos2, open: bool, color: egui::Color32) {
    let s = 3.6;
    let pts = if open {
        vec![
            egui::pos2(c.x - s, c.y - s * 0.5),
            egui::pos2(c.x + s, c.y - s * 0.5),
            egui::pos2(c.x, c.y + s * 0.9),
        ]
    } else {
        vec![
            egui::pos2(c.x - s * 0.5, c.y - s),
            egui::pos2(c.x - s * 0.5, c.y + s),
            egui::pos2(c.x + s * 0.9, c.y),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}
/// A：文件模式双击文件夹 → 进入它为新的浏览根。旧根压进 `forward`（右侧 › 可返回），
/// 清选中/新根展开态并强制重扫；只换文件浏览器根，不关闭任何已打开标签、不改工程 manifest。
pub fn enter_file_directory(app: &mut OrditexApp, row: &Row) {
    if row.kind != RowKind::Folder || app.sidebar.mode() != Mode::Files {
        return;
    }
    let dest = row
        .path
        .clone()
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            let old = app.sidebar.browse.clone().or_else(|| app.sidebar_root()).unwrap_or_default();
            old.join(&row.key)
        });
    if !dest.is_dir() {
        app.last_error = Some(format!("文件夹不在了：{}", dest.display()));
        return;
    }
    // 文件浏览器双击一个 Orditex 原生工程目录：直接在当前窗口切到工程模式（保留窗口尺寸/位置），
    // 不把它当普通目录下钻，也不等点里面的 md 才另开一个工程窗口。
    if dest.join(".orditex").join("project.json").is_file() {
        app.sidebar.last_click_at = -10.0;
        app.sidebar.last_click_key.clear();
        app.sidebar.selected = None;
        app.open_folder_path(&dest);
        return;
    }
    let old_root = app.sidebar.browse.clone().or_else(|| app.sidebar_root());
    if let Some(old) = old_root {
        if old != dest {
            app.sidebar.forward.push(old);
        }
    }
    app.sidebar.browse = Some(dest);
    app.sidebar.selected = None;
    app.sidebar.expanded.clear();
    app.sidebar.renaming = None;
    app.sidebar.last_click_at = -10.0;
    app.sidebar.last_click_key.clear();
    app.sidebar.pending_rows = None;
    app.sidebar.scroll = 0.0;
    app.sidebar.invalidate();
}

/// Path of the clean on-disk document displaced by a single-click navigation.
/// No Document (and therefore no hidden edit lock) is retained: a second click that makes a
/// double-click reloads this saved file once the target tab owns the only lock for its own file.
pub struct SidebarNavSwap {
    pub slot: usize,
    pub path: std::path::PathBuf,
}

/// 打开一行：文档进标签，文件夹就展开。
/// 兼容旧调用：默认在新标签打开（等价双击）。单击导航走 `open_row_in_current_tab`。
pub fn open_row(app: &mut OrditexApp, key: &str) { open_row_in_new_tab(app, key); }
/// 双击文档 / 右键「在新标签中打开」：不替换当前标签；已打开同路径则聚焦已有标签。
pub fn open_row_in_new_tab(app: &mut OrditexApp, key: &str) { open_row_with_policy(app, key, true); }
/// 单击侧栏文档：若已打开则切到那个标签；否则复用当前活动标签（当前有未保存改动/拼接预览时保护性新开标签）。
pub fn open_row_in_current_tab(app: &mut OrditexApp, key: &str) { open_row_with_policy(app, key, false); }
fn open_row_with_policy(app: &mut OrditexApp, key: &str, force_new_tab: bool) {
    let row = app.sidebar.rows.iter().find(|r| r.key == key).cloned();
    if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
            let _ = writeln!(f, "open_row key={key} row={:?}", row.as_ref().map(|r| (r.kind, r.path.clone())));
        }
    }
    let Some(row) = row else { return };
    // 目录行：滚到对应标题（key 形如 __toc_3）
    if let Some(idx) = row.key.strip_prefix("__toc_").and_then(|s| s.parse::<usize>().ok()) {
        // 防抖期间目录可能还没追上刚编辑的缓冲：跳转前先校准，再用行标题校正可能漂移的下标。
        app.ensure_toc_fresh();
        let toc = app.doc().toc.clone();
        let want_title = row.title.clone();
        let idx = if toc.get(idx).map(|(_, t)| t == &want_title).unwrap_or(false) {
            idx
        } else {
            toc.iter().position(|(_, t)| t == &want_title).unwrap_or(idx)
        };
        let level = toc.get(idx).map(|(l, _)| *l).unwrap_or(1);
        let title = toc.get(idx).map(|(_, t)| t.clone()).unwrap_or_default();
        let _ = level;
        use orditex_core::TextBuffer;
        let text = {
            let d = app.doc();
            d.buffer.slice(0..d.buffer.len_bytes()).to_string()
        };
        if let Some(pos) = find_heading_byte(&text, &title, idx) {
            let d = app.doc_mut();
            d.cursor = pos;
            d.anchor = None;
            d.scroll_to_cursor();
        }
        return;
    }
    if matches!(row.kind, RowKind::Conflict) {
        // 冲突汇总行：把冲突清单报到提示条里（之前点了完全没反应）
        if let Some(p) = app.project.as_ref() {
            let rep = p.report();
            let msg = rep
                .conflict_summary()
                .unwrap_or_else(|| "没有冲突".to_string());
            app.last_error = Some(msg);
        }
        return;
    }
    match row.kind {
        // 归档区和普通目录一样：点一下展开/收起
        RowKind::Folder | RowKind::Archive => {
            app.sidebar.toggle(key);
        }
        RowKind::Doc | RowKind::External | RowKind::Missing => {
            let Some(rel) = row.path.clone() else { return };
            let abs = match app.project.as_ref() {
                Some(p) => p.root().join(&rel),
                None => app
                    .sidebar_root()
                    .map(|r| r.join(&rel))
                    .unwrap_or(rel.clone()),
            };
            // 模式隔离：文件模式点了属于某工程的 md → 另起工程主窗口；工程模式点了别的工程/普通 md → 也另起对应主窗口。
            if app.open_in_routed_window(&abs) { return; }
            // A single-click swap never keeps the displaced Document alive: only its on-disk path is remembered.
            // Drop that hint before any open/lock attempt, so revisiting the previous document cannot self-lock.
            let swap = app.sidebar_nav_swap.take();
            if force_new_tab {
                // Double-click: first click already replaced the clean previous tab with target. Restore previous
                // file as a normal locked tab, and keep target in its own tab (move it, preserving its lock).
                if let Some(b) = swap {
                    if b.slot < app.docs.len() && app.docs[b.slot].path.as_deref() == Some(abs.as_path()) {
                        let target_doc = app.docs.remove(b.slot);
                        match crate::app::Document::from_path(b.path.clone()) {
                            Some(restored) => {
                                app.docs.insert(b.slot, restored);
                                app.docs.push(target_doc);
                                app.active = app.docs.len() - 1;
                                app.sidebar.selected = Some(key.to_string());
                app.refresh_toc();
                                return;
                            }
                            None => app.docs.insert(b.slot, target_doc),
                        }
                    }
                }
            }
            // 已经开着就切过去，别再压一个重复标签（e2e-b / hv2 都报过）。
            // 注意必须在任何尝试拿锁之前判断：重复加载同一篇会与自己的锁冲突并弹只读警告。
            if let Some(i) = app.docs.iter().position(|d| d.path.as_deref() == Some(abs.as_path())) {
                app.active = i;
                if app.board_open { app.board_close(); }
                return;
            }
            let loaded = crate::app::Document::from_path(abs.clone());
            if std::env::var("ORDITEX_SIDEBAR_LOG").is_ok() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-sidebar.log") {
                    let _ = writeln!(f, "  abs={} exists={} loaded={}", abs.display(), abs.exists(), loaded.is_some());
                }
            }
            if let Some(mut doc) = loaded {
                if let Some(msg) = doc.io.lock_err.clone() {
                    doc.readonly = true;
                    app.last_error = Some(msg);
                }
                // PROJ-M02/M03：无论从 Binder 还是 Files 页打开，都按持久 manifest 回填锁；
                // Files 投影打开受管归档稿只读，不能借文件页绕过工程的归档保护。
                app.bind_persisted_lock_to_doc(&mut doc);
                if app.project.is_some() && app.sidebar.mode() == Mode::Files {
                    if let Some(p) = app.project.as_ref() {
                        if let Some(r) = crate::app::OrditexApp::rel_in_project(p.root(), &abs) {
                            if orditex_store::project::is_archived_path(&r) { doc.readonly = true; }
                        }
                    }
                }
                let active = app.active.min(app.docs.len().saturating_sub(1));
                let can_reuse = !force_new_tab
                    && app.docs.get(active).map(|d| !d.dirty && d.stitch.is_none()).unwrap_or(false);
                if can_reuse {
                    // Reuse current slot without increasing tab count. Drop the displaced clean Document now
                    // (releasing its edit lock); only remember its path for the possible second click of a double-click.
                    let old = std::mem::replace(&mut app.docs[active], doc);
                    let old_path = old.path.clone();
                    drop(old);
                    app.sidebar_nav_swap = old_path.map(|path| SidebarNavSwap { slot: active, path });
                    app.active = active;
                } else {
                    // Dirty current document or forced new tab: never discard it; open another tab.
                    app.sidebar_nav_swap = None;
                    app.docs.push(doc);
                    app.active = app.docs.len() - 1;
                }
                app.sidebar.selected = Some(key.to_string());
                app.refresh_toc();
                if app.board_open { app.board_close(); }
            }
        }
        _ => {}
    }
}

/// 工程根落点保留键：拖到根区域把文档移出当前文件夹，放到工程根。
pub const ROOT_DROP: &str = "__project_root__";

/// 拖拽落点：跨父级移动（进文件夹 / 移出到根 / 拖到另一文件夹的文档上归入该文件夹并排在其前）。
/// rename 磁盘 → 改 manifest → save；save 失败快照回滚 manifest 并把文件搬回；失败可见错误，成功后同步已开标签路径/标题。
pub fn apply_drop(app: &mut OrditexApp, src: &str, target: &str, into: bool) {
    use std::path::Path;
    let now = ui_time(app);
    if src == target { return; }
    // PROJ-M04：开着工程时 Files 页是工程的投影，不能把相对 key 当工程根拼路径去移动另一个根级同名文件。
    // 该投影统一禁用拖拽移动（Binder 才是工程内移动的受保护入口）；未开工程的文件模式仍走真实绝对路径移动。
    if app.sidebar.mode() == Mode::Files {
        if app.project.is_some() {
            let zh = app.lang == crate::i18n::Lang::Zh;
            let msg = if zh { "工程打开时，「文件」页不执行拖拽移动（避免把子目录相对路径当工程根而误移其它同名文件）。请切回 Binder 移动工程文档。" } else { "Drag-and-drop is disabled in the Files view while a project is open, so a relative path can never move a different same-named root file. Switch to the Binder to move managed documents." };
            app.last_error = Some(msg.to_string()); app.sidebar.toast(msg, now); return;
        }
        apply_drop_files(app, src, target, now);
        return;
    }
    if src == crate::ui::trash::TRASH_KEY || target == crate::ui::trash::TRASH_KEY {
        app.sidebar.toast("归档/回收站特殊节点不能拖拽", now);
        return;
    }
    let Some(src_row) = app.sidebar.rows.iter().find(|r| r.key == src).cloned() else { app.sidebar.toast("找不到要移动的文档", now); return; };
    // R3 归档拖入/拖出：先于普通移动的归档拒绝分流。
    if src_row.archived {
        // 只有归档里的普通文档可以拖出；目标是根区或普通非归档文件夹才处理，其它目的（普通文档/归档自身或内部）拒绝且零改动。
        if src_row.kind != RowKind::Doc {
            app.sidebar.toast("只有归档里的文档可以还原", now);
            return;
        }
        if target == ROOT_DROP {
            super::actions::restore_archived_to_drop(app, src, None, now);
            return;
        }
        let Some(trow) = app.sidebar.rows.iter().find(|r| r.key == target).cloned() else { app.sidebar.toast("找不到落点", now); return; };
        if trow.kind == RowKind::Folder && !trow.archived && !orditex_store::project::is_archived_path(target) {
            super::actions::restore_archived_to_drop(app, src, Some(target), now);
            return;
        }
        // 归档文档拖到归档自身/内部节点/普通文档/锁定节点：不是合法还原目的，明确拒绝（不弹落点，不改任何东西）。
        app.sidebar.toast("归档文档只能拖到普通文件夹或空白根区还原", now);
        return;
    }
    if orditex_store::project::is_archived_path(src) {
        app.sidebar.toast("归档/回收站特殊节点不能拖拽", now);
        return;
    }
    if target != ROOT_DROP {
        let Some(trow) = app.sidebar.rows.iter().find(|r| r.key == target).cloned() else { app.sidebar.toast("找不到落点", now); return; };
        if trow.kind == RowKind::Archive && trow.key == orditex_store::Project::archive_root() {
            // 普通未锁文档拖入归档箱 → 复用真实归档动作（移入 .orditex/archive、manifest archived/origins、rescan、标签跟随）。
            if matches!(src_row.kind, RowKind::Doc | RowKind::Folder) && !src_row.locked && !src_row.archived {
                super::actions::archive_row(app, src, now);
            }
            return;
        }
        if trow.locked || trow.archived || orditex_store::project::is_archived_path(target) {
            // 拖普通文档到归档内部普通文件/目录不归档，也不当作普通移动。
            app.sidebar.toast("不能移入锁定/归档的节点", now);
            return;
        }
    }
    if src_row.locked || src_row.archived || !matches!(src_row.kind, RowKind::Doc | RowKind::External | RowKind::Folder) {
        app.sidebar.toast("这份文档不能拖动（锁定/归档/未知类型）", now);
        return;
    }
    let src_is_folder = src_row.kind == RowKind::Folder;
    let is_root = target == ROOT_DROP;
    let mut target_is_folder = false;
    if !is_root {
        let Some(trow) = app.sidebar.rows.iter().find(|r| r.key == target).cloned() else { app.sidebar.toast("找不到落点", now); return; };
        target_is_folder = trow.kind == RowKind::Folder;
        // 文件夹不能搬进自己或自己的子孙（会把整棵子树弄丢/成环）。
        if src_is_folder && (target == src || target.strip_prefix(&format!("{src}/")).is_some()) {
            app.sidebar.toast("不能把文件夹移动到它自己或它的子文件夹里", now);
            return;
        }
    }
    let old_abs = app.project.as_ref().map(|p| p.root().join(src.replace('/', std::path::MAIN_SEPARATOR_STR)));
    let Some(project) = app.project.as_mut() else { app.sidebar.toast("只有工程模式支持拖拽移动", now); return; };
    let root = project.root().to_path_buf();
    let fname = file_name(src);
    // 同一父目录内拖到兄弟文档上 = 纯顺序调整：不改磁盘路径，只把 manifest 节点插到目标之前并落盘。
    // 以前这里因 new_rel == src 直接 return，导致同目录拖拽排序完全无效。
    // into=false 且目标是文件夹 = 拖到文件夹行的上/下边缘：作为同级插入到它前/后，而不是搬进它内部。
    if !is_root && (!target_is_folder || !into) {
        let src_parent = src.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        let target_parent = target.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        if src_parent == target_parent {
            let backup = project.clone();
            let src_row_idx = app.sidebar.rows.iter().position(|r| r.key == src);
            let target_row_idx = app.sidebar.rows.iter().position(|r| r.key == target);
            let insert_after = matches!((src_row_idx, target_row_idx), (Some(s), Some(t)) if s < t);
            let Some(node) = remove_node(&mut project.manifest_mut().roots, src) else { app.sidebar.toast("排序失败：清单里找不到源文档", now); return; };
            let inserted = if insert_after { insert_after_target(&mut project.manifest_mut().roots, target, node) } else { insert_near(&mut project.manifest_mut().roots, target, false, node) };
            if !inserted {
                *project = backup;
                app.sidebar.toast("排序失败：目标不在同一文件夹", now);
                return;
            }
            project.note_manifest_changed();
            if let Err(e) = project.save_if_dirty() {
                *project = backup;
                app.sidebar.toast(format!("排序没写进磁盘（{e}），已还原"), now);
                return;
            }
            app.last_error = None;
            app.sidebar.selected = Some(src.to_string());
            app.sidebar.invalidate();
            app.sidebar.toast("已调整顺序", now);
            return;
        }
    }
    let new_rel = if is_root {
        fname.clone()
    } else if target_is_folder && into {
        format!("{target}/{fname}")
    } else {
        let parent = target.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
        if parent.is_empty() { fname.clone() } else { format!("{parent}/{fname}") }
    };
    if new_rel == src { return; }
    let src_path = root.join(src.replace('/', std::path::MAIN_SEPARATOR_STR));
    let dest_path = root.join(new_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if dest_path.exists() { app.sidebar.toast(format!("目标已存在：{new_rel}"), now); return; }
    let created_parent = match dest_path.parent() {
        Some(dir) if !dir.exists() => { if let Err(e) = std::fs::create_dir_all(dir) { app.sidebar.toast(format!("移动失败：{e}"), now); return; } true }
        _ => false,
    };
    if let Err(e) = std::fs::rename(&src_path, &dest_path) {
        if created_parent { if let Some(dir) = dest_path.parent() { let _ = std::fs::remove_dir(dir); } }
        app.sidebar.toast(format!("移动失败：{e}"), now);
        return;
    }
    let backup = project.clone();
    let Some(mut node) = remove_node(&mut project.manifest_mut().roots, src) else {
        *project = backup;
        let _ = std::fs::rename(&dest_path, &src_path);
        app.sidebar.toast("移动失败：清单里找不到源文档", now);
        return;
    };
    // 文件夹搬家：根节点与整棵子树的 manifest 路径都要换成新前缀；文档搬家没有 children，等同只改自身。
    retarget_manifest_subtree(&mut node, src, &new_rel);
    node.title = Path::new(&new_rel).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| new_rel.clone());
    let inserted = if is_root {
        project.manifest_mut().roots.push(node);
        true
    } else {
        insert_near(&mut project.manifest_mut().roots, target, into, node)
    };
    if !inserted {
        *project = backup;
        let _ = std::fs::rename(&dest_path, &src_path);
        app.sidebar.toast("移动失败：清单落点无效，已还原", now);
        return;
    }
    if let Err(e) = project.save_if_dirty() {
        *project = backup;
        let _ = std::fs::rename(&dest_path, &src_path);
        let msg = format!("移动失败：工程清单没写进磁盘（{e}），已回滚");
        app.last_error = Some(msg.clone());
        app.sidebar.toast(msg, now);
        return;
    }
    if let Some(old_abs) = old_abs {
        super::actions::retarget_open_docs(app, &old_abs, &dest_path);
    }
    app.last_error = None;
    app.sidebar.selected = Some(new_rel);
    if !is_root { app.sidebar.expanded.insert(target.to_string()); }
    app.sidebar.invalidate();
    app.sidebar.toast("已移动", now);
}
/// 文件模式拖拽：只移动普通文件，落到文件夹内或浏览根；不覆盖、不创建目录、不碰工程 manifest。
/// 成功后同步已打开标签的路径/标题与最近文件索引，并让侧栏重新扫描磁盘。
fn apply_drop_files(app: &mut OrditexApp, src: &str, target: &str, now: f64) {
    use std::path::Path;
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(src_row) = app.sidebar.rows.iter().find(|r| r.key == src).cloned() else {
        app.sidebar.toast(if zh { "找不到要移动的文件" } else { "File to move was not found" }, now);
        return;
    };
    if !matches!(src_row.kind, RowKind::Doc | RowKind::External) {
        let msg = if zh { "只能拖动文件" } else { "Only files can be dragged" };
        app.last_error = Some(msg.to_string());
        app.sidebar.toast(msg, now);
        return;
    }
    let Some(src_path) = src_row.path.clone() else { return };
    if !src_path.is_file() {
        app.sidebar.toast(if zh { "文件不存在" } else { "File not found" }, now);
        return;
    }
    let root = app.sidebar.browse.clone().or_else(|| app.sidebar_root());
    let Some(root) = root else {
        app.sidebar.toast(if zh { "还没有打开文件夹" } else { "No folder open" }, now);
        return;
    };
    // 浏览根在拖拽途中被换掉/指向别处时宁可不移动，避免把文件搬出当前可视目录树。
    let old_key = src_path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
    let dest_dir = if target == ROOT_DROP {
        // 文件模式空白根区：回到进入子目录前的顶层浏览根（forward 里最早记录），没有历史时就是当前根。
        // 这样新扁平浏览模式下「双击进目录 → 把文件拖到空白处」仍能移回原来的顶层根，而不是原地 no-op。
        app.sidebar.forward.first().cloned().filter(|p| p.is_dir()).unwrap_or_else(|| root.clone())
    } else {
        let Some(trow) = app.sidebar.rows.iter().find(|r| r.key == target).cloned() else {
            app.sidebar.toast(if zh { "找不到目标文件夹" } else { "Destination folder was not found" }, now);
            return;
        };
        if trow.kind != RowKind::Folder {
            let msg = if zh { "只能拖到文件夹" } else { "Drop files onto a folder" };
            app.last_error = Some(msg.to_string());
            app.sidebar.toast(msg, now);
            return;
        }
        let Some(dir) = trow.path.clone() else { return };
        if !dir.is_dir() {
            app.sidebar.toast(if zh { "目标文件夹不存在" } else { "Destination folder does not exist" }, now);
            return;
        }
        dir
    };
    let Some(fname) = src_path.file_name() else { return };
    let dest_path = dest_dir.join(fname);
    if dest_path == src_path || src_path.parent() == Some(dest_dir.as_path()) {
        return; // 已经在这个文件夹里，无需移动
    }
    if dest_path.exists() {
        let msg = if zh { format!("目标已存在同名文件：{}", fname.to_string_lossy()) } else { format!("A file with that name already exists: {}", fname.to_string_lossy()) };
        app.last_error = Some(msg.clone());
        app.sidebar.toast(msg, now);
        return;
    }
    if let Err(e) = std::fs::rename(&src_path, &dest_path) {
        let msg = if zh { format!("移动失败：{e}") } else { format!("Move failed: {e}") };
        app.last_error = Some(msg.clone());
        app.sidebar.toast(msg, now);
        return;
    }
    // 已打开的标签跟随到新路径（不重建 Document、不丢撤销栈）；拆出窗口同样。
    crate::sidebar::actions::retarget_open_docs(app, &src_path, &dest_path);
    // 最近文件索引（内存 + 磁盘）也跟随；未记录过的文件不受影响。
    let old_s = src_path.to_string_lossy().to_lowercase();
    for r in app.recent_files.iter_mut() {
        if r.path.replace('/', "\\").to_lowercase() == old_s {
            r.path = dest_path.to_string_lossy().into_owned();
            r.title = fname.to_string_lossy().into_owned();
            r.dir = dest_dir.to_string_lossy().into_owned();
        }
    }
    let _ = crate::recent_files::move_file(&src_path, &dest_path);
    // 目标文件夹保持展开，让被移动的文件立刻可见；选中跟随到新相对 key。
    let new_rel = dest_path.strip_prefix(&root).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| src.to_string());
    if target != ROOT_DROP { app.sidebar.expanded.insert(target.to_string()); }
    if app.sidebar.selected.as_deref() == Some(src) || old_key.is_some() {
        app.sidebar.selected = Some(new_rel);
    }
    app.last_error = None;
    app.sidebar.invalidate();
    app.sidebar.toast(if zh { "已移动" } else { "Moved" }, now);
    let _ = Path::new(&src_path);
}

fn file_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_string()
}

/// 移动/改名文件夹后，把该节点及其整棵子树的 manifest `path` 从旧前缀换到新前缀。
fn retarget_manifest_subtree(node: &mut orditex_core::layout::ManifestNode, old: &str, new: &str) {
    if node.path == old {
        node.path = new.to_string();
    } else if let Some(rest) = node.path.strip_prefix(&format!("{old}/")) {
        node.path = format!("{new}/{rest}");
    }
    for c in node.children.iter_mut() {
        retarget_manifest_subtree(c, old, new);
    }
}

fn remove_node(roots: &mut Vec<orditex_core::layout::ManifestNode>, key: &str) -> Option<orditex_core::layout::ManifestNode> {
    fn walk(nodes: &mut Vec<orditex_core::layout::ManifestNode>, key: &str) -> Option<orditex_core::layout::ManifestNode> {
        if let Some(i) = nodes.iter().position(|n| n.path == key) {
            return Some(nodes.remove(i));
        }
        for n in nodes.iter_mut() {
            if let Some(found) = walk(&mut n.children, key) {
                return Some(found);
            }
        }
        None
    }
    walk(roots, key)
}

fn insert_near(
    roots: &mut Vec<orditex_core::layout::ManifestNode>,
    target: &str,
    into: bool,
    node: orditex_core::layout::ManifestNode,
) -> bool {
    fn walk(nodes: &mut Vec<orditex_core::layout::ManifestNode>, target: &str, into: bool, node: orditex_core::layout::ManifestNode) -> bool {
        if into {
            if let Some(t) = nodes.iter_mut().find(|n| n.path == target) {
                t.children.push(node);
                return true;
            }
        } else if let Some(i) = nodes.iter().position(|n| n.path == target) {
            nodes.insert(i, node);
            return true;
        }
        for n in nodes.iter_mut() {
            if walk(&mut n.children, target, into, node.clone()) {
                return true;
            }
        }
        false
    }
    walk(roots, target, into, node)
}

/// Insert a sibling immediately after target (downward drag reorder opening a hole below the target).
fn insert_after_target(roots: &mut Vec<orditex_core::layout::ManifestNode>, target: &str, node: orditex_core::layout::ManifestNode) -> bool {
    fn walk(nodes: &mut Vec<orditex_core::layout::ManifestNode>, target: &str, node: &orditex_core::layout::ManifestNode) -> bool {
        if let Some(i) = nodes.iter().position(|n| n.path == target) { nodes.insert(i + 1, node.clone()); return true; }
        for n in nodes.iter_mut() { if walk(&mut n.children, target, node) { return true; } }
        false
    }
    walk(roots, target, &node)
}

fn ui_time(app: &OrditexApp) -> f64 {
    app.sidebar.toast.as_ref().map(|(_, t)| *t).unwrap_or(0.0) + 2.0
}

pub fn toast(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    let Some((msg, at)) = app.sidebar.toast.clone() else { return };
    let now = ui.input(|i| i.time);
    if now - at > 3.0 {
        app.sidebar.toast = None;
        return;
    }
    // L5 侧栏内回执：160ms settle 淡入并自下 +6pt 落定；模型 at/过期逻辑完全不变，动画只作用绘制层。
    let mid = egui::Id::new(("sb_toast_enter", at.to_bits(), msg.as_str()));
    let alpha = crate::ui::motion::enter(ui.ctx(), mid, true, crate::ui::motion::BASE);
    let dy = crate::ui::motion::slide_in(ui.ctx(), mid, true, crate::ui::motion::BASE, crate::ui::motion::SLIDE_TOAST);
    let mut painter = ui.painter_at(rect);
    painter.multiply_opacity(alpha);
    let galley = painter.layout_no_wrap(msg.clone(), egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::ink());
    let r = Rect::from_min_size(
        egui::pos2(rect.left() + 8.0, rect.bottom() - galley.size().y - 16.0 + dy),
        Vec2::new((galley.size().x + 16.0).min(rect.width() - 16.0), galley.size().y + 8.0),
    );
    painter.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), theme::surface_2());
    painter.galley(egui::pos2(r.left() + 8.0, r.top() + 4.0), galley, theme::ink());
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
}

/// 空态两行文案：`(主文案, 操作提示)`。
///
/// 抽成纯函数是为了能测——B4 是"文案对齐设计稿"类验收，靠截图比对代价太高，
/// 钉住字符串就够，也免得哪天有人手滑把中文写进英文分支（G-09 只查 i18n.rs）。
///
/// 三种模式各说各的：空态最忌讳"未命名文件"这种系统口径，
/// 用户看到的是"我这儿什么都没有，接下来能干什么"。
///
/// 长度有硬约束：侧栏定宽 `WIDTH`（220），空态文案**不折行**，
/// 写长了后半句会被 clip 掉。英文比中文占宽更大，所以两行的英文都刻意写短——
/// sidebar_polish.rs 里有一条按字宽估算的守卫。
pub fn empty_copy(mode: Mode, zh: bool) -> (&'static str, &'static str) {
    match (mode, zh) {
        (Mode::Binder, true) => ("这个工程还没有章节", "Ctrl+N 新建，或把 .md 拖进来"),
        (Mode::Binder, false) => ("Nothing in this project", "Ctrl+N for a new chapter"),
        (Mode::Files, true) => ("这个文件夹里还没有 .md 文件", "Ctrl+N 新建 / 把文件拖进来"),
        (Mode::Files, false) => ("No .md files in this folder", "Ctrl+N, or drop a .md here"),
        // 目录模式：文档在，只是没写标题。这里**不能**再提 Ctrl+N——
        // 那会让人以为要新建文档，其实只是"该写个小标题"。
        (Mode::Toc, true) => ("这份文档还没有标题", "用 # 开头写一行，就会出现在这里"),
        (Mode::Toc, false) => ("No headings in this doc", "Start a line with # to add one"),
    }
}

/// F-22：状态筛选行的高度（只在 Binder + 有工程时占这一行）。
pub const FILTER_H: f32 = 30.0;
/// 侧栏行右侧状态记号的半径（点）；和 `inspector::MARK_R` 是同一枚记号。
pub const MARK_R: f32 = 4.0;

/// F-22：这一行该不该画状态批校记号、画哪一态（纯函数，用例直接测）。
///
/// 只有文档（含磁盘缺失的文档行）才画；没有状态、或状态是认不出的旧自由文本 → `None`（不打扰）。
/// 文件夹 / 归档区 / 外部资源 / 目录章节行一律不画。
#[allow(dead_code)]
pub fn row_doc_status(row: &Row) -> Option<DocStatus> {
    match row.kind {
        RowKind::Doc | RowKind::Missing => row.status.as_deref().and_then(DocStatus::parse),
        _ => None,
    }
}

/// 旧式「颜色标签」：红 / 绿 / 紫 / 青 / 米（或英文名）仍画成标题前的莫兰迪色点；
/// 其余自由文本是 F-22 的卷 / 线标签，画成行右侧的页边小签。
pub fn is_color_label(label: &str) -> bool {
    matches!(label, "红" | "red" | "绿" | "green" | "紫" | "purple" | "青" | "cyan" | "米" | "sand")
}

/// F-22：筛选后一行都没有时的两行文案（短句，不折行；和 `empty_copy` 同样的宽度约束）。
#[allow(dead_code)]
pub fn filtered_empty_copy(want: DocStatus, zh: bool) -> (&'static str, &'static str) {
    match (want, zh) {
        (DocStatus::Draft, true) => ("没有「草稿」的文档", "切回「全部」就能看到所有稿子"),
        (DocStatus::Revising, true) => ("没有「修订」的文档", "切回「全部」就能看到所有稿子"),
        (DocStatus::Final, true) => ("没有「定稿」的文档", "切回「全部」就能看到所有稿子"),
        (DocStatus::Draft, false) => ("No drafts in this project", "Choose All to see every document"),
        (DocStatus::Revising, false) => ("No revising documents", "Choose All to see every document"),
        (DocStatus::Final, false) => ("No final documents yet", "Choose All to see every document"),
    }
}

/// F-22：状态筛选行（全部 / 草稿 / 修订 / 定稿）。
///
/// 只改 `app.sidebar.filter`（侧栏显示哪几行），不碰 manifest、不丢数据。
/// 文字页签的形制和顶栏模式页签一致：选中 = 墨色字 + 底部一条琥珀批注线（不只靠颜色）+ 读屏「已选中」；
/// 未选中是 ink_faint；悬停 ink_dim + 手型光标。每个页签的 a11y 名字是「筛选：草稿」。
/// 本帧四个页签的矩形记在 `app.sidebar.filter_hits`（用例 / 截图脚本按它点）。
#[allow(dead_code)]
fn status_filter_row(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let painter = ui.painter_at(rect);
    app.sidebar.filter_hits.clear();
    let font = egui::FontId::new(11.5, egui::FontFamily::Proportional);
    let mut x = rect.left() + 12.0;
    let cy = rect.center().y;
    let mut clicked: Option<MetaFilter> = None;
    for opt in MetaFilter::ALL {
        let text = opt.label(zh);
        let tw = painter.layout_no_wrap(text.to_string(), font.clone(), theme::ink_faint()).size().x;
        let cell = Rect::from_min_size(egui::pos2(x, rect.top() + 1.0), Vec2::new(tw + 14.0, rect.height() - 2.0));
        let on = app.sidebar.filter == opt;
        let name = if zh { format!("筛选：{text}") } else { format!("Filter: {text}") };
        let resp = a11y::interact_with(
            ui,
            cell,
            egui::Id::new(("sb_filter", opt.key())),
            Sense::click(),
            Role::Tab,
            name,
            |b| {
                if on {
                    b.set_selected(true);
                }
            },
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let color = if on { theme::ink() } else if resp.hovered() { theme::ink_dim() } else { theme::ink_faint() };
        painter.text(egui::pos2(cell.center().x, cy), Align2::CENTER_CENTER, text, font.clone(), color);
        if resp.has_focus() {
            painter.rect_stroke(cell, egui::Rounding::same(theme::RADIUS_SMALL), egui::Stroke::new(1.0_f32, theme::accent()));
        }
        if on {
            let bw = (tw * 0.9).max(12.0);
            painter.rect_filled(
                Rect::from_min_size(egui::pos2(cell.center().x - bw * 0.5, cell.bottom() - 3.0), Vec2::new(bw, 2.0)),
                egui::Rounding::same(1.0),
                crate::ui::inspector::annot_color(),
            );
        }
        app.sidebar.filter_hits.push((opt, cell));
        if resp.clicked() && !on {
            clicked = Some(opt);
        }
        x = cell.right();
    }
    if let Some(f) = clicked {
        app.sidebar.set_filter(f);
    }
}

/// F-22：筛选后空态 —— 说清是「这一档一稿都没有」，并给下一步：
/// 一个「显示全部文档」按钮（上面的「全部」页签也点得回去）。
#[allow(dead_code)]
fn filtered_empty_state(ui: &mut egui::Ui, area: Rect, want: DocStatus, app: &mut OrditexApp) {
    let painter = ui.painter_at(area);
    let zh = app.lang == crate::i18n::Lang::Zh;
    painter.rect_filled(area, egui::Rounding::ZERO, theme::sidebar());
    let cx = area.center().x;
    let (main, hint) = filtered_empty_copy(want, zh);
    let top = area.top() + (area.height() * 0.18).clamp(24.0, 96.0);
    painter.text(
        egui::pos2(cx, top),
        Align2::CENTER_CENTER,
        main,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        theme::ink_dim(),
    );
    painter.text(
        egui::pos2(cx, top + 20.0),
        Align2::CENTER_CENTER,
        hint,
        egui::FontId::new(11.5, egui::FontFamily::Proportional),
        theme::ink_faint(),
    );
    let label = if zh { "显示全部文档" } else { "Show all documents" };
    let r = Rect::from_center_size(egui::pos2(cx, top + 50.0), Vec2::new(area.width() - 40.0, 28.0));
    let resp = a11y::interact(ui, r, egui::Id::new("sb_filter_clear"), Sense::click(), Role::Button, label);
    if resp.hovered() {
        painter.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    painter.text(
        r.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::new(12.5, egui::FontFamily::Proportional),
        theme::ink(),
    );
    if resp.clicked() {
        app.sidebar.set_filter(MetaFilter::All);
    }
}

/// 空态：两行文案 + 两个按钮（docs/25 B4；两个按钮是验收项 I-12，不能删）
fn empty_state(ui: &mut egui::Ui, area: Rect, app: &mut OrditexApp) {
    let painter = ui.painter_at(area);
    let cx = area.center().x;
    let (main, hint) = empty_copy(app.sidebar.mode(), app.lang == crate::i18n::Lang::Zh);

    // 上下留白：贴着顶栏画会像"列表被裁掉了"。用比例 + 上下限：
    // 侧栏被拉得很高时文案也不会飘到屏幕正中间，和下面的按钮散架。
    let top = area.top() + (area.height() * 0.18).clamp(24.0, 96.0);
    painter.text(
        egui::pos2(cx, top),
        Align2::CENTER_CENTER,
        main,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        theme::ink_dim(),
    );
    // 提示行再浅一档：它是"接下来能做什么"，不该和主文案争注意力
    painter.text(
        egui::pos2(cx, top + 20.0),
        Align2::CENTER_CENTER,
        hint,
        egui::FontId::new(11.5, egui::FontFamily::Proportional),
        theme::ink_faint(),
    );

    // 目录模式下这两个按钮（打开文件夹 / 新建项目）都答非所问：
    // 用户要的是"给这篇文档加个标题"，不是换一个工程。
    if app.sidebar.mode() == Mode::Toc {
        return;
    }

    for (i, label) in [
        if app.lang == crate::i18n::Lang::Zh { "打开文件夹" } else { "Open folder" },
        if app.lang == crate::i18n::Lang::Zh { "新建项目" } else { "New project" },
    ]
    .iter()
    .enumerate()
    {
        let r = Rect::from_center_size(egui::pos2(cx, top + 50.0 + i as f32 * 36.0), Vec2::new(area.width() - 40.0, 28.0));
        let resp = a11y::interact(ui, r, egui::Id::new(("sb_empty", i)), Sense::click(), Role::Button, *label);
        if resp.hovered() {
            painter.rect_filled(r, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        painter.text(r.center(), Align2::CENTER_CENTER, *label, egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink());
        if resp.clicked() {
            if i == 0 {
                app.open_folder(ui.ctx());
            } else {
                app.new_project(ui.ctx());
            }
        }
    }
}

fn label_color(label: &str) -> egui::Color32 {
    let idx = match label {
        "红" | "red" => 3,
        "绿" | "green" => 1,
        "紫" | "purple" => 2,
        "青" | "cyan" => 4,
        "米" | "sand" => 5,
        _ => 0,
    };
    theme::morandi(idx)
}



