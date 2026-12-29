//! 文件对话框：**必须在后台线程弹**。
//!
//! `rfd::FileDialog::pick_file()` 是阻塞调用，在 Windows 上直接在 UI 线程调会
//! 把整个窗口冻住（egui 官方讨论 #5621 的老问题）；rfd #189 还报告过某些情况下
//! （"打开"按钮的右键菜单）会**永久阻塞**。所以统一改成：
//! 后台线程弹框 → 结果放全局槽 → 主线程每帧取一次。
//!
//! 另外这里还放着**「有未保存的修改」自绘确认浮层**（`draw_close_confirm`）：它和原生
//! 文件对话框是同一件事的两端（关之前先问），所以归在同一个模块；但它是 `egui::Area`
//! 自绘的，既不是 `egui::Window`，也不是原生框。

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::app::{CloseIntent, OrditexApp};
use crate::i18n::Lang;
use crate::theme;

/// 批 C：原生新建工程只选父目录，由应用自动命名/处理同名确认。默认工程 basename（含 .orditex）。
pub fn new_project_default_basename(zh: bool) -> &'static str { if zh { "未命名工程.orditex" } else { "Untitled project.orditex" } }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    OpenFile,
    OpenFolder,
    ImportDocx,
    /// F-10：选一张图片插到当前文档
    InsertImage,
    /// F-15 第二半：点了缺图占位块 → 重新选一张图，替换第 `line` 行（0 起）里旧的 `old_src`。
    /// 带数据，所以 `Kind` 不再 `Copy`（用 `clone()` / 引用即可）。
    ReselectImage { line: usize, old_src: String },
    ExportWord,
    ExportHtml,
    ExportPlain,
    SaveAs,
    /// 「保存为项目」：先选一个目录
    SaveProjectFolder,
    /// 原生「新建工程」：只选父目录；应用自动命名与同名确认，不再用 Save File 误入同名目录。
    NewProjectParent { zh: bool },
    /// 原生「打开工程」：选已有工程文件夹，必须含 `.orditex/project.json`，否则明确提示不是工程。
    OpenProjectFolder { zh: bool },
}

/// one dialog result carrying its request ticket.
#[derive(Clone, Debug)]
pub struct DialogResult {
    pub ticket: u64,
    pub kind: Kind,
    pub picked: Option<PathBuf>,
}

static SLOT: Mutex<Option<DialogResult>> = Mutex::new(None);
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);
static ACTIVE_SAVE_TICKET: AtomicU64 = AtomicU64::new(0);
/// 「另存为」的默认文件名（新建的临时文档没有名字，得给它一个 `.md` 的默认名）
static SAVE_AS_NAME: Mutex<Option<String>> = Mutex::new(None);
/// 另存为的默认起始目录（当前文件所在目录 / 工程根）。只影响起始位置，不限制用户改选别处。
static SAVE_AS_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static BUSY: Mutex<bool> = Mutex::new(false);

/// 主窗口句柄：原生对话框的 **owner**（UI-GAP-4 / H-01）。
///
/// 以前 `FileDialog` 不设 parent，Windows 上弹出来的是没有所有者的独立顶层窗；
/// 主窗口一被激活就把它压到下面，看着像"程序卡住了"。rfd 0.14 的 `set_parent`
/// 在 Windows 上直接传给 `IFileDialog::Show(owner)`，系统负责把它始终压在主窗之上。
static OWNER: AtomicIsize = AtomicIsize::new(0);

/// 主窗口一认出来就记下（`OrditexApp` 里 `win::polish` 返回的那个 hwnd）。
pub fn set_owner_hwnd(hwnd: isize) {
    if hwnd != 0 {
        OWNER.store(hwnd, Ordering::Relaxed);
    }
}

/// 拼一个带 owner 的 `FileDialog`。owner 还没记下时按标题现认一次（窗口已经在了）。
pub(crate) fn file_dialog() -> rfd::FileDialog {
    let d = rfd::FileDialog::new();
    let mut hwnd = OWNER.load(Ordering::Relaxed);
    if hwnd == 0 {
        hwnd = crate::win::find_window_suffix("orditex");
        set_owner_hwnd(hwnd);
    }
    #[cfg(windows)]
    if let Some(hwnd) = std::num::NonZeroIsize::new(hwnd) {
        struct Owner(std::num::NonZeroIsize);
        impl raw_window_handle::HasWindowHandle for Owner {
            fn window_handle(
                &self,
            ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
                // hwnd 是主窗口的有效句柄（`win::polish` / `find_window_suffix` 传来的）。
                // 这里只把它包成 raw handle 交给 rfd 读 `hwnd` 字段，不转移所有权。
                let raw = raw_window_handle::RawWindowHandle::Win32(
                    raw_window_handle::Win32WindowHandle::new(self.0),
                );
                Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
            }
        }
        return d.set_parent(&Owner(hwnd));
    }
    d
}

/// 是否已经有一个对话框在弹（避免连点弹出一堆）
///
/// 锁中毒也要能读：探测线程 panic 过之后，那把锁就永久中毒了。
pub fn busy() -> bool {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_busy(v: bool) {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// 「对话框正在弹」的守卫：**线程 panic 也会复位**。
///
/// 以前是线程末尾手动 `*b = false`：rfd 内部 panic 一次，`BUSY` 就永远是 true，
/// 之后所有文件对话框都打不开、也没有任何提示（ST-26）。
struct BusyGuard;

impl Drop for BusyGuard {
    fn drop(&mut self) {
        set_busy(false);
    }
}

/// 设置下一次「另存为」的默认目录（不存在就忽略，退回系统默认）。
pub fn set_save_as_dir(dir: Option<PathBuf>) {
    if let Ok(mut d) = SAVE_AS_DIR.lock() {
        *d = dir;
    }
}

/// 「另存为」并指定默认文件名（不含路径）。`name` 为空则用 "未命名.md"。
pub fn spawn_save_as(ctx: egui::Context, name: Option<String>) {
    let _ = spawn_save_as_tracked(ctx, name);
}

/// 启动另存为并把本次请求的票据交回给调用方；没有真正启动（已有对话框）时返回 None。
pub fn spawn_save_as_tracked(ctx: egui::Context, name: Option<String>) -> Option<u64> {
    if busy() { return None; }
    if let Ok(mut n) = SAVE_AS_NAME.lock() { *n = name; }
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    ACTIVE_SAVE_TICKET.store(ticket, Ordering::Relaxed);
    if spawn_inner(Kind::SaveAs, ctx, ticket) { Some(ticket) } else { None }
}

/// 无头测试注入（不启动原生线程）：为 SaveAs 分配当前票据并写入同一结果槽。
pub fn inject_save_as_tracked(picked: Option<PathBuf>, ctx: &egui::Context) -> u64 {
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    ACTIVE_SAVE_TICKET.store(ticket, Ordering::Relaxed);
    inject_result_for(ticket, Kind::SaveAs, picked, ctx);
    ticket
}

/// 把一个已经决定的结果放进结果槽，走与后台原生框完全相同的 poll 路径。
pub fn inject_result(kind: Kind, picked: Option<PathBuf>, ctx: &egui::Context) {
    let ticket = if kind == Kind::SaveAs { ACTIVE_SAVE_TICKET.load(Ordering::Relaxed) } else { 0 };
    inject_result_for(ticket, kind, picked, ctx);
}

pub fn inject_result_for(ticket: u64, kind: Kind, picked: Option<PathBuf>, ctx: &egui::Context) {
    *SLOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(DialogResult { ticket, kind, picked });
    ctx.request_repaint();
}

/// 弹一个对话框（不阻塞）。`ctx` 用来在结果回来时唤醒重绘。
pub fn spawn(kind: Kind, ctx: egui::Context) {
    let _ = spawn_inner(kind, ctx, 0);
}

fn spawn_inner(kind: Kind, ctx: egui::Context, ticket: u64) -> bool {
    if busy() {
        return false;
    }
    set_busy(true);
    // 测试钩子：在**调用线程**读一次环境变量，避免「线程起来时变量已经被删掉」的竞态
    let injected_panic =
        cfg!(debug_assertions) && std::env::var_os("ORDITEX_TEST_DIALOG_PANIC").is_some();
    std::thread::spawn(move || {
        let _guard = BusyGuard;
        if injected_panic {
            panic!("对话框线程 panic（测试注入）");
        }
        let picked = match kind {
            Kind::OpenFile => file_dialog()
                .add_filter("Markdown", &["md", "markdown", "txt"])
                .pick_file(),
            Kind::OpenFolder => file_dialog().pick_folder(),
            Kind::SaveProjectFolder => file_dialog().pick_folder(),
            Kind::NewProjectParent { zh } => file_dialog()
                .set_title(if zh { "选择新工程保存位置" } else { "Choose where to save the new project" })
                .pick_folder(),
            Kind::OpenProjectFolder { zh } => file_dialog()
                .set_title(if zh { "选择已有 Orditex 工程文件夹" } else { "Choose an existing Orditex project folder" })
                .pick_folder(),
            Kind::ImportDocx => file_dialog().add_filter("Word", &["docx"]).pick_file(),
            Kind::InsertImage | Kind::ReselectImage { .. } => {
                file_dialog().add_filter("Images", &["png", "jpg", "jpeg"]).pick_file()
            }
            Kind::ExportWord => file_dialog()
                .add_filter("Word", &["docx"])
                .set_file_name("导出.docx")
                .save_file(),
            Kind::ExportHtml => file_dialog()
                .add_filter("HTML", &["html"])
                .set_file_name("导出.html")
                .save_file(),
            Kind::ExportPlain => file_dialog()
                .add_filter("纯文本", &["txt"])
                .set_file_name("导出.txt")
                .save_file(),
            Kind::SaveAs => {
                let name = SAVE_AS_NAME
                    .lock()
                    .ok()
                    .and_then(|mut n| n.take())
                    .unwrap_or_else(|| "未命名.md".to_string());
                let mut d = file_dialog()
                    .add_filter("Markdown", &["md", "markdown", "txt"])
                    .set_file_name(&name);
                if let Some(dir) = SAVE_AS_DIR.lock().ok().and_then(|mut g| g.take()) {
                    if dir.is_dir() {
                        d = d.set_directory(dir);
                    }
                }
                d.save_file()
            }
        };
        *SLOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(DialogResult { ticket, kind, picked });
        ctx.request_repaint();
    });
    true
}

/// 「要不要保存」的确认浮层：**只有两个动作**（保存 / 不保存）。
///
/// 需求 A7.1：新建的是**临时**文档，真落盘只发生在用户明确保存（并选了路径）的时候。
/// 所以关标签、关窗口都必须先问一次，绝不替用户决定。
///
/// UI-28：原来还有第三个「取消」，用户要求删掉（二选一）。删掉之后"取消关闭意图"
/// 由 Esc 和右上角 × 承担，两者都**不动文档**。
pub fn draw_close_confirm(ctx: &egui::Context, app: &mut OrditexApp) {
    let Some(intent) = app.close_confirm else { return };
    // 连续预览换路径：拼接预览的保存提示是专用三选一（保存写回来源 / 不保存丢弃 / 取消留在预览）。
    if intent == CloseIntent::StitchLeave {
        crate::stitch::draw_confirm(ctx, app);
        return;
    }
    // 拆窗的关闭确认只画在**那个窗口里**（UI-27），别跑到主窗口去问
    if let CloseIntent::Detached(vid) = intent {
        if ctx.viewport_id() != vid {
            return;
        }
    }
    if app.pending_intent.is_some() {
        return; // 已经进入"保存中"，不再显示确认窗
    }
    // 标题：关标签看 `close_victims`，关**拆出去的窗口**看那个视口里的文档（UI-27）
    let titles: Vec<String> = match intent {
        CloseIntent::Detached(vid) => app
            .detached
            .iter()
            .find(|w| w.id == vid)
            .map(|w| vec![w.doc.title.clone()])
            .unwrap_or_default(),
        // 一律走 `app.close_confirm_titles()`：从拆窗收回来的那几份会带「（拆出窗口）」
        // 标记（UI-42），别在这里另拼一份列表。
        _ => app.close_confirm_titles(),
    };
    let zh = app.lang == Lang::Zh;
    let mut action: Option<u8> = None; // 1 保存 / 2 不保存 / 3 × 或 Esc（都只是"取消"）
    // Esc = **取消这次关闭意图**（UI-28）。删掉「取消」按钮之后这是键盘用户的唯一退路，
    // 而且它绝不能落到"不保存关闭"上——那等于按一下 Esc 就丢数据。
    // 输入法组合期间 Esc 归 IME：不取消关闭、不误关这张确认框（docs/44 J2）。
    // 确认框在最上层（`ModalLayer::CloseConfirm`）：键盘事件只在这里交给它。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        action = Some(3);
    }

    // **不用 `egui::Window`**：它自带系统灰底、立体边和按钮底框，跟本体的纸面配色
    // 完全是两个画风（用户贴图吐槽过）。这里自绘一块无框面板：
    // 面板色 = `theme::surface()`，圆角，无描边；动作做成"文字 + 一条下横线"。
    let screen = ctx.screen_rect();
    // 面板高度**按内容算**（IX-11）：以前写死 200pt，只有一行文件名时中间空出近 200px，
    // 正文贴顶、按钮沉底，看着像两块不相干的东西。
    let shown_lines = titles.len().min(3) + usize::from(titles.len() > 3);
    let body_h = 24.0 + shown_lines as f32 * 20.0;
    let h: f32 = (62.0 + body_h + 34.0 + 22.0).max(150.0);
    let size = egui::Vec2::new(460.0, h);
    let rect = egui::Rect::from_center_size(screen.center(), size);
    let pad = 26.0;

    egui::Area::new(egui::Id::new("close_confirm"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            // 吃掉整块面板上的点击，别让它穿到底下的正文里
            let _ = ui.interact(rect, egui::Id::new("close_confirm_panel"), egui::Sense::click());
            // 指针在面板上时是**普通箭头**：编辑区每帧都会把整块正文设成 I-beam，
            // 这里不盖回来的话，鼠标停在按钮上也还是"待输入"光标（用户反馈）。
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

            // 标题
            p.text(
                egui::pos2(rect.left() + pad, rect.top() + 30.0),
                egui::Align2::LEFT_CENTER,
                if zh { "有未保存的修改" } else { "Unsaved changes" },
                egui::FontId::new(15.5, egui::FontFamily::Proportional),
                theme::ink(),
            );

            // 右上角 ×：这就是"取消"
            let close_box = egui::Rect::from_center_size(
                egui::pos2(rect.right() - 26.0, rect.top() + 30.0),
                egui::Vec2::new(24.0, 24.0),
            );
            let close_resp = ui.interact(close_box, egui::Id::new("close_confirm_x"), egui::Sense::click());
            crate::ui::kit::paint_close_x(p, close_box.center(), 4.8, egui::Stroke::new(1.5_f32, if close_resp.hovered() { theme::ink() } else { theme::ink_faint() }));
            if close_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if close_resp.clicked() {
                action = Some(3);
            }

            // 正文
            let mut y = rect.top() + 62.0;
            p.text(
                egui::pos2(rect.left() + pad, y),
                egui::Align2::LEFT_CENTER,
                if zh {
                    format!("这 {} 个文档还没保存到文件：", titles.len())
                } else {
                    format!("{} document(s) not saved to a file:", titles.len())
                },
                egui::FontId::new(12.5, egui::FontFamily::Proportional),
                theme::ink_dim(),
            );
            y += 24.0;
            for t in titles.iter().take(3) {
                p.text(
                    egui::pos2(rect.left() + pad + 10.0, y),
                    egui::Align2::LEFT_CENTER,
                    format!("· {t}"),
                    egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    theme::ink_dim(),
                );
                y += 20.0;
            }
            if titles.len() > 3 {
                p.text(
                    egui::pos2(rect.left() + pad + 10.0, y),
                    egui::Align2::LEFT_CENTER,
                    format!("… 还有 {} 个", titles.len() - 3),
                    egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    theme::ink_faint(),
                );
            }

            // 底部动作：文字 + 下横线（不要按钮底框），**整体居中**
            let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
            let by = rect.bottom() - 32.0;
            app.close_confirm_gap = by - y;
            let gap = 48.0;
            // UI-28：**只有两个动作**（保存 / 不保存）。用户要求删掉「取消」——
            // 二选一就够；误触的出口是右上角 × 和 Esc。
            let labels = [
                (1u8, if zh { "保存" } else { "Save" }),
                (2, if zh { "不保存" } else { "Don't save" }),
            ];
            app.close_confirm_actions = labels.len();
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
            for (k, (idx, label)) in labels.iter().enumerate() {
                let text = (*label).to_string();
                let galley = ui.ctx().fonts(|f| f.layout_no_wrap(text.clone(), font.clone(), theme::ink_dim()));
                let w = widths[k];
                let hit = egui::Rect::from_min_size(
                    egui::pos2(x - 4.0, by - 12.0),
                    egui::Vec2::new(w + 8.0, 26.0),
                );
                let resp = ui.interact(hit, egui::Id::new(("close_confirm_btn", *idx)), egui::Sense::click());
                let color = if resp.hovered() { theme::ink() } else { theme::ink_dim() };
                p.galley(egui::pos2(x, by - galley.size().y * 0.5), galley.clone(), color);
                // 下划线做成"文件"标题下面那条的样子：莫兰迪色、3px、两端圆角，
                // 离字底留 6px（之前是 1px 细线贴着字，看着像划掉的删改线）
                let bar_w = w.max(28.0);
                let bar_y = by + galley.size().y * 0.5 + 6.0;
                p.rect_filled(
                    egui::Rect::from_min_size(
                        egui::pos2(x, bar_y),
                        egui::Vec2::new(bar_w, 3.0),
                    ),
                    egui::Rounding::same(1.5),
                    if resp.hovered() { theme::ink_dim() } else { theme::morandi(0) },
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    action = Some(*idx);
                }
                x += w + gap;
            }
        });

    match action {
        Some(1) => {
            // 拆窗：保存的是**那个窗口里的文档**，不进主窗口的保存队列（UI-27）
            if let CloseIntent::Detached(vid) = intent {
                app.close_confirm = None;
                app.clear_detached_prompt();
                app.save_then_close_detached(ctx, vid);
                return;
            }
            app.pending_intent = Some(intent);
            app.close_confirm = None;
            app.save_queue = app.close_victims.clone();
            app.awaiting_save = None;
        }
        Some(2) => {
            // 拆窗：用户选了「不保存」→ 文档**真正丢弃**（不合并回主窗口）
            if let CloseIntent::Detached(vid) = intent {
                app.close_confirm = None;
                app.clear_detached_prompt();
                app.close_detached_windows(ctx, &[vid]);
                return;
            }
            let victims = app.close_victims.clone();
            app.close_confirm = None;
            app.close_victims.clear();
            // 统一经由可校验的放弃入口：只清本次会话 WAL，失败则保留文档，成功后同步会话草稿。
            app.discard_tabs_after_confirm(&victims, intent == CloseIntent::Quit, ctx);
        }
        Some(3) => {
            app.close_confirm = None;
            app.close_victims.clear();
        }
        _ => {}
    }
}


/// 主线程每帧取一次带请求票据的结果；没有就返回 None。
pub fn poll_ticket() -> Option<DialogResult> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// 兼容不带票据的调用方。
pub fn poll() -> Option<(Kind, Option<PathBuf>)> {
    poll_ticket().map(|r| (r.kind, r.picked))
}
