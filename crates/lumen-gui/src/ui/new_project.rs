//! L4 自绘「新建工程」对话框：不调用原生文件夹选择器，默认在当前用户真实文档目录创建可改名的 `未命名工程.lumen` 文件夹。
//! 名称非法/保留设备名/重名冲突/父目录不存在都在原地用人话说明；父目录只在再次确认后创建；已有工程可一键打开且绝不覆盖。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, FontFamily, FontId, Margin, Rect, RichText, Rounding, Sense, Vec2};
use eframe::egui::accesskit::Role;

use crate::app::{LumenApp, ModalLayer};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::{a11y, kit};

pub const SUFFIX: &str = ".lumen";
pub const DEFAULT_NAME: &str = "未命名工程.lumen";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    Empty,
    DotOnly,
    IllegalChar(char),
    Reserved,
    TooLong,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName {
    /// Project::create 的显示标题：去掉 `.lumen` 后缀。
    pub title: String,
    /// 磁盘上的文件夹名：一定以 `.lumen` 结尾。
    pub folder: String,
}

pub fn name_error_text(err: &NameError, zh: bool) -> String {
    match err {
        NameError::Empty => if zh { "请给工程起个名字：名称不能为空。".into() } else { "Please name the project: the name cannot be empty.".into() },
        NameError::DotOnly => if zh { "名称不能只是点号，请写一个真正的名字。".into() } else { "A name made only of dots is not allowed.".into() },
        NameError::IllegalChar(c) => if zh {
            format!("工程名里不能有 {c:?}。Windows 文件夹名不允许 < > : \" / \\ | ? * 或控制字符，换一个字符吧。")
        } else {
            format!("The name cannot contain {c:?}. Windows folder names do not allow < > : \" / \\ | ? * or control characters.")
        },
        NameError::Reserved => if zh { "这是 Windows 保留的设备名（如 CON、NUL、COM1），不能当文件夹名；请换一个名字。".into() } else { "That is a reserved Windows device name (such as CON, NUL or COM1) and cannot be a folder name. Please choose another.".into() },
        NameError::TooLong => if zh { "名字太长了：连同 .lumen 后缀最多 255 个字符，请缩短一些。".into() } else { "The name is too long: including the .lumen suffix it may be at most 255 characters.".into() },
    }
}

/// 规范化用户输入的名称：去首尾空白，自动补 `.lumen` 后缀（已有则不再重复补；大小写不敏感并规范成小写后缀），
/// 返回显示标题（去掉后缀）与磁盘文件夹名。保留中文/英文/空格/内部点号；拒绝空、纯点、Windows 非法字符、保留设备名、超长。
pub fn normalize_project_name(raw: &str) -> Result<ProjectName, NameError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NameError::Empty);
    }
    let lower = trimmed.to_ascii_lowercase();
    let base_raw = if lower.ends_with(SUFFIX) { &trimmed[..trimmed.len() - SUFFIX.len()] } else { trimmed };
    let base = base_raw.trim();
    if base.is_empty() {
        return Err(NameError::Empty);
    }
    if base == "." || base == ".." || base.chars().all(|c| c == '.') {
        return Err(NameError::DotOnly);
    }
    if let Some(c) = base.chars().find(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')) {
        return Err(NameError::IllegalChar(c));
    }
    let stem = base.split('.').next().unwrap_or("").trim().to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "clock$")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        return Err(NameError::Reserved);
    }
    let folder = format!("{base}{SUFFIX}");
    if folder.encode_utf16().count() > 255 {
        return Err(NameError::TooLong);
    }
    Ok(ProjectName { title: base.to_string(), folder })
}

/// Windows Known Folder `FOLDERID_Documents`（FDD39AD0-238F-46AF-ADB4-6C85480369C7）；不是猜 USERPROFILE\Documents。
#[cfg(windows)]
pub fn known_folder_documents() -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid { data1: u32, data2: u16, data3: u16, data4: [u8; 8] }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(rfid: *const Guid, dwflags: u32, htoken: *mut c_void, ppsz_path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(pv: *const c_void);
    }
    let folder = Guid { data1: 0xFDD3_9AD0, data2: 0x238F, data3: 0x46AF, data4: [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7] };
    let mut ptr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&folder, 0, std::ptr::null_mut(), &mut ptr) };
    if hr != 0 || ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 { len += 1; }
    }
    let wide = unsafe { std::slice::from_raw_parts(ptr, len) };
    let os = OsString::from_wide(wide);
    unsafe { CoTaskMemFree(ptr.cast()); }
    let p = PathBuf::from(os);
    if p.as_os_str().is_empty() { None } else { Some(p) }
}

#[cfg(not(windows))]
pub fn known_folder_documents() -> Option<PathBuf> { None }

/// 新建工程默认位置：Windows 真实 Known Folder Documents；取不到/目录不存在才依次回退 USERPROFILE\Documents、
/// USERPROFILE、当前目录/其父目录、系统临时目录。不读取注册表猜测，也不把字面量 USERPROFILE\Documents 当首选。
pub fn default_documents_dir() -> PathBuf {
    if let Some(docs) = known_folder_documents() {
        if docs.is_dir() { return docs; }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) {
        let docs = home.join("Documents");
        if docs.is_dir() { return docs; }
        if home.is_dir() { return home; }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.is_dir() { return cwd; }
        if let Some(parent) = cwd.parent() {
            if parent.is_dir() { return parent.to_path_buf(); }
        }
    }
    std::env::temp_dir()
}

#[derive(Debug, Clone)]
pub struct NewProjectHits {
    pub panel: Rect,
    pub name: Rect,
    pub location: Rect,
    /// 可视化「选择文件夹…」按钮热区。
    pub pick_folder: Rect,
    pub create: Rect,
    pub cancel: Rect,
    pub open_existing: Rect,
    pub error: Rect,
}

impl Default for NewProjectHits {
    fn default() -> Self {
        Self { panel: Rect::NOTHING, name: Rect::NOTHING, location: Rect::NOTHING, pick_folder: Rect::NOTHING, create: Rect::NOTHING, cancel: Rect::NOTHING, open_existing: Rect::NOTHING, error: Rect::NOTHING }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NewProjectState {
    pub open: bool,
    /// Name input: full folder name including optional `.lumen` suffix.
    pub name: String,
    /// Editable parent directory text；可视化「选择文件夹…」选中后也回填到这里。
    pub location: String,
    /// 无头测试注入：Some(None)=模拟取消选择器；Some(Some(dir))=模拟选中该目录；None=真实 rfd 文件夹选择框。
    pub pick_folder_override: Option<Option<PathBuf>>,
    /// Human-readable inline error / prompt in current UI language.
    pub error: Option<String>,
    /// Set when target dir already has a manifest: offers "Open existing project" without overwriting.
    pub existing_project: Option<PathBuf>,
    /// Set after first Create/Enter when parent dir is missing; second confirm actually creates parent dirs.
    pub pending_parent: Option<PathBuf>,
    /// One-shot: focus the name input and select all text.
    pub focus_pending: bool,
    pub hits: NewProjectHits,
}

pub fn name_input_id() -> egui::Id { egui::Id::new("new_project_name") }
pub fn location_input_id() -> egui::Id { egui::Id::new("new_project_location") }
fn create_id() -> egui::Id { egui::Id::new("new_project_create") }
fn cancel_id() -> egui::Id { egui::Id::new("new_project_cancel") }
fn open_existing_id() -> egui::Id { egui::Id::new("new_project_open_existing") }
fn pick_folder_id() -> egui::Id { egui::Id::new("new_project_pick_folder") }
impl LumenApp {
    /// 打开 L4 自绘新建工程对话框：默认名 `未命名工程.lumen`，默认位置真实文档目录，名称聚焦并全选。
    pub fn open_new_project_dialog(&mut self) {
        let mut st = NewProjectState::default();
        st.open = true;
        st.name = DEFAULT_NAME.to_string();
        st.location = default_documents_dir().to_string_lossy().into_owned();
        st.focus_pending = true;
        self.new_project_dlg = st;
    }
}

fn close_dialog(app: &mut LumenApp, ctx: &egui::Context) {
    app.new_project_dlg.open = false;
    app.new_project_dlg.focus_pending = false;
    app.new_project_dlg.error = None;
    app.new_project_dlg.existing_project = None;
    app.new_project_dlg.pending_parent = None;
    app.new_project_dlg.hits = NewProjectHits::default();
    ctx.memory_mut(|m| {
        m.surrender_focus(name_input_id());
        m.surrender_focus(location_input_id());
    });
}

fn install_project(app: &mut LumenApp, project: lumen_store::Project) {
    app.project = Some(project);
    app.last_error = None;
    app.sidebar.browse = None;
    app.sidebar.forward.clear();
    app.sidebar.mode = Some(crate::sidebar::Mode::Binder);
    app.sidebar.expanded.clear();
    app.sidebar.invalidate();
    app.board.was_open = false;
    app.sidebar.trash_reveal = false;
    app.trash_confirm = None;
    app.touch_recent();
    // 成功建工程后直接进入可写状态：拉起/复用一张空白未命名文档并清欢迎页，右侧就是编辑器。
    app.ensure_blank_editing_doc();
}

enum Attempt {
    Created(lumen_store::Project),
    Failed,
}

fn attempt_create(app: &mut LumenApp, ctx: &egui::Context) {
    let zh = app.lang == Lang::Zh;
    let outcome = {
        let st = &mut app.new_project_dlg;
        if !st.open { return; }
        st.error = None;
        st.existing_project = None;
        let pname = match normalize_project_name(&st.name) {
            Ok(p) => p,
            Err(e) => { st.error = Some(name_error_text(&e, zh)); return; }
        };
        let raw_loc = st.location.trim().trim_matches('"').trim().to_string();
        if raw_loc.is_empty() {
            st.error = Some(if zh { "请填写保存位置：可以输入或粘贴一个文件夹路径。".into() } else { "Please enter a location: type or paste a folder path.".into() });
            return;
        }
        if raw_loc.contains('\0') {
            st.error = Some(if zh { "保存位置里有非法字符，请检查路径。".into() } else { "The location contains an invalid character.".into() });
            return;
        }
        let loc_typed = PathBuf::from(&raw_loc);
        let loc = if loc_typed.is_absolute() { loc_typed } else { std::env::current_dir().unwrap_or_default().join(loc_typed) };
        st.location = loc.to_string_lossy().into_owned();
        if loc.exists() && !loc.is_dir() {
            st.error = Some(if zh { "这个保存位置是一个文件，不是文件夹。请把它改成一个文件夹路径。".into() } else { "The location is a file, not a folder. Please choose a folder path.".into() });
            return;
        }
        let target = loc.join(&pname.folder);
        let manifest = lumen_store::project::manifest_path(&target);
        let mut target_existed = false;
        let mut target_was_empty = false;
        if target.exists() {
            if !target.is_dir() {
                st.error = Some(if zh { "同名位置已经有一个文件，不能当工程文件夹。请换个名字或位置。" .into() } else { "A file with that name already exists there and cannot become a project folder. Choose another name or location.".into() });
                return;
            }
            target_existed = true;
            if manifest.exists() {
                st.pending_parent = None;
                st.existing_project = Some(target.clone());
                st.error = Some(if zh {
                    format!("同名文件夹「{}」里已经有一个工程，为避免覆盖没有新建。可以改个名字，或直接打开已有工程。", pname.folder)
                } else {
                    format!("The folder \"{}\" already contains a project; nothing was overwritten. Rename it, or open the existing project.", pname.folder)
                });
                return;
            }
            match std::fs::read_dir(&target) {
                Ok(mut it) => {
                    if it.next().is_some() {
                        st.error = Some(if zh { "同名文件夹已经存在，而且里面有其它文件，不是空文件夹。为了不覆盖你的内容，请换个名字或位置。" .into() } else { "A non-empty folder with that name already exists and is not a project. Nothing was touched; choose another name or location.".into() });
                        return;
                    }
                    target_was_empty = true;
                }
                Err(e) => {
                    st.error = Some(if zh { format!("读不了同名文件夹，无法确认它是否为空：{e}") } else { format!("Could not inspect the existing folder: {e}") });
                    return;
                }
            }
        }
        let mut missing: Vec<PathBuf> = Vec::new();
        if !loc.exists() {
            if st.pending_parent.is_none() {
                st.pending_parent = Some(loc.clone());
                st.error = Some(if zh {
                    format!("保存位置「{}」还不存在。确认后才会创建缺少的文件夹并继续；不想这样请改路径或取消。", loc.display())
                } else {
                    format!("The location \"{}\" does not exist yet. Confirm to create the missing folders and continue; edit the path or cancel otherwise.", loc.display())
                });
                return;
            }
            st.pending_parent = None;
            let mut cur = loc.as_path();
            loop {
                if cur.exists() { break; }
                missing.push(cur.to_path_buf());
                match cur.parent() { Some(p) if p != cur => cur = p, _ => break }
            }
            if let Err(e) = std::fs::create_dir_all(&loc) {
                for d in &missing { let _ = std::fs::remove_dir(d); }
                st.error = Some(if zh { format!("没法创建保存位置「{}」：{e}。当前工程没有改动。", loc.display()) } else { format!("Could not create the location \"{}\": {e}. The current project was not changed.", loc.display()) });
                return;
            }
        }
        match lumen_store::Project::create(&target, &pname.title) {
            Ok(p) => Attempt::Created(p),
            Err(e) => {
                // 失败不留下半个工程：只清理本次新建的空工程目录 / 自动生成的 .lumen 与 .gitignore 以及刚补的父目录。
                if !target_existed {
                    let _ = std::fs::remove_dir_all(&target);
                } else if target_was_empty {
                    let _ = std::fs::remove_dir_all(target.join(".lumen"));
                    let _ = std::fs::remove_file(target.join(".gitignore"));
                }
                for d in &missing { let _ = std::fs::remove_dir(d); }
                st.error = Some(if zh { format!("创建工程失败：{e}。没有改动当前打开的工程。") } else { format!("Could not create the project: {e}. The currently open project was not changed.") });
                Attempt::Failed
            }
        }
    };
    if let Attempt::Created(project) = outcome {
        install_project(app, project);
        close_dialog(app, ctx);
    }
}

fn open_existing(app: &mut LumenApp, ctx: &egui::Context, target: &Path) {
    app.open_folder_path(target);
    if app.project.as_ref().map(|p| p.root() == target).unwrap_or(false) {
        app.last_error = None;
        close_dialog(app, ctx);
    } else if app.new_project_dlg.open {
        app.new_project_dlg.existing_project = Some(target.to_path_buf());
        let zh = app.lang == Lang::Zh;
        app.new_project_dlg.error = Some(if zh { "没能打开这个已有工程（manifest 可能损坏）。原工程没有被覆盖，可以改个名字另建。" .into() } else { "Could not open the existing project (its manifest may be damaged). Nothing was overwritten; choose another name.".into() });
    }
}
/// L4 overlay draw: call every frame (returns immediately when closed). Replays stashed keyboard events for this layer.
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    let mid = egui::Id::new("new_project_dialog_enter");
    if !app.new_project_dlg.open { crate::ui::motion::reset_enter(ctx, mid); return; }
    app.replay_keys_for(ModalLayer::NewProject, ctx);
    let now = ctx.input(|i| i.time);
    let composing = app.ime_is_composing() || !app.ime_preedit_egui.is_empty();
    let enter_early = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let esc_early = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let focused = ctx.memory(|m| m.focused());
    let zh = app.lang == Lang::Zh;
    let screen = ctx.screen_rect();
    let width_outer = 540.0_f32.min((screen.width() - 32.0).max(300.0));
    let inner_w = width_outer - 40.0;
    // L4 新建工程：纸面与遮罩同时 220ms settle 淡入；不缩放不位移，字段/按钮/确认框从首帧就在最终位置可交互。
    let dlg_alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::CALM);
    let name_id = name_input_id();
    let loc_id = location_input_id();

    // Dim + swallow clicks behind the modal (does not dismiss on outside click).
    egui::Area::new(egui::Id::new("new_project_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.set_opacity(dlg_alpha);
            ui.painter().rect_filled(r, Rounding::ZERO, theme::scrim());
        });

    let mut act_create = false;
    let mut act_cancel = false;
    let mut act_open = false;
    let mut act_pick = false;
    let title = if zh { "新建工程" } else { "New project" };
    let area = egui::Area::new(egui::Id::new("new_project_dialog_area"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_opacity(dlg_alpha);
            egui::Frame::none()
                .fill(theme::paper())
                .rounding(Rounding::same(theme::RADIUS_CARD))
                .inner_margin(Margin::same(20.0))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    a11y::region(ui, ui.max_rect(), egui::Id::new("new_project_dialog"), Role::Dialog, title);
                    let st = &mut app.new_project_dlg;
                    st.hits = NewProjectHits::default();
                    ui.label(RichText::new(title).size(17.0).strong().color(theme::ink()));
                    ui.add_space(5.0);
                    ui.label(RichText::new(if zh { "在文档文件夹里新建工程。" } else { "Creates a project folder in Documents." }).size(12.0).color(theme::ink_dim()));
                    ui.add_space(12.0);
                    ui.label(RichText::new(if zh { "工程名称" } else { "Project name" }).size(12.5).strong().color(theme::ink()));
                    ui.add_space(4.0);
                    let mut changed = false;
                    let name_frame = egui::Frame::none()
                        .fill(theme::surface())
                        .rounding(Rounding::same(theme::RADIUS_SMALL))
                        .inner_margin(Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            ui.add(egui::TextEdit::singleline(&mut st.name).id(name_id).frame(false).desired_width(f32::INFINITY).font(FontId::new(14.0, FontFamily::Proportional)))
                        });
                    st.hits.name = name_frame.response.rect;
                    a11y::name_input(ctx, name_id, if zh { "工程名称" } else { "Project name" });
                    if name_frame.inner.changed() { changed = true; }
                    if st.focus_pending {
                        let chars = st.name.chars().count();
                        let loaded = egui::widgets::text_edit::TextEditState::load(ctx, name_id);
                        let mut ts = loaded.unwrap_or_default();
                        ts.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(chars))));
                        ts.store(ctx, name_id);
                        name_frame.inner.request_focus();
                        ctx.memory_mut(|m| m.request_focus(name_id));
                        st.focus_pending = false;
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(if zh { "可改名；没写 .lumen 会自动补上。" } else { "Rename freely; .lumen is added if missing." }).size(11.5).color(theme::ink_dim()));
                    ui.add_space(10.0);
                    ui.label(RichText::new(if zh { "保存位置" } else { "Location" }).size(12.5).strong().color(theme::ink()));
                    ui.add_space(4.0);
                    let loc_frame = egui::Frame::none()
                        .fill(theme::surface())
                        .rounding(Rounding::same(theme::RADIUS_SMALL))
                        .inner_margin(Margin::symmetric(10.0, 7.0))
                        .show(ui, |ui| {
                            ui.add(egui::TextEdit::singleline(&mut st.location).id(loc_id).frame(false).desired_width(f32::INFINITY).font(FontId::new(13.5, FontFamily::Proportional)))
                        });
                    st.hits.location = loc_frame.response.rect;
                    a11y::name_input(ctx, loc_id, if zh { "保存位置" } else { "Location" });
                    if loc_frame.inner.changed() { changed = true; }
                    // 可视化选择保存文件夹（原生 rfd 选择框；取消不改输入，选中回填上面的路径文本框）。
                    ui.add_space(6.0);
                    let pick_label = if zh { "选择文件夹…" } else { "Choose folder…" };
                    let pfont = FontId::new(12.5, FontFamily::Proportional);
                    let pw = (ui.painter().layout_no_wrap(pick_label.to_string(), pfont.clone(), theme::ink()).size().x + 30.0).max(112.0);
                    let (prow, _) = ui.allocate_exact_size(Vec2::new(inner_w, 28.0), Sense::hover());
                    let pick_rect = Rect::from_min_size(prow.left_top(), Vec2::new(pw, 28.0));
                    st.hits.pick_folder = pick_rect;
                    let presp = kit::button(ui, pick_rect, kit::Button { id: pick_folder_id(), label: pick_label, kind: kit::ButtonKind::Secondary, on: theme::surface(), enabled: true, busy: None, a11y: pick_label, font: pfont });
                    if kit::activated(ui, &presp) { act_pick = true; }
                    if changed {
                        st.error = None;
                        st.existing_project = None;
                        st.pending_parent = None;
                    }
                    if let Some(err) = st.error.as_deref() {
                        ui.add_space(10.0);
                        let tone = if st.pending_parent.is_some() { kit::Tone::Info } else { kit::Tone::Error };
                        let r = kit::notice(ui, inner_w, err, tone);
                        st.hits.error = r.rect;
                    }
                    ui.add_space(14.0);
                    let (row, _) = ui.allocate_exact_size(Vec2::new(inner_w, 30.0), Sense::hover());
                    let font = FontId::new(13.0, FontFamily::Proportional);
                    let measure = |label: &str| -> f32 {
                        (ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x + 30.0).max(68.0)
                    };
                    let create_label = if st.pending_parent.is_some() {
                        if zh { "创建文件夹并继续" } else { "Create folders & continue" }
                    } else if zh { "创建工程" } else { "Create project" };
                    let cancel_label = if zh { "取消" } else { "Cancel" };
                    let open_label = if zh { "直接打开已有工程" } else { "Open existing project" };
                    let cw = measure(create_label);
                    let kw = measure(cancel_label);
                    let ow = if st.existing_project.is_some() { measure(open_label) + 8.0 } else { 0.0 };
                    let create_rect = Rect::from_min_size(egui::pos2(row.right() - cw, row.top()), Vec2::new(cw, 30.0));
                    let cancel_rect = Rect::from_min_size(egui::pos2(create_rect.left() - 10.0 - kw, row.top()), Vec2::new(kw, 30.0));
                    let open_rect = if st.existing_project.is_some() {
                        Rect::from_min_size(egui::pos2(cancel_rect.left() - 10.0 - ow, row.top()), Vec2::new(ow, 30.0))
                    } else { Rect::NOTHING };
                    st.hits.create = create_rect;
                    st.hits.cancel = cancel_rect;
                    st.hits.open_existing = open_rect;
                    if st.existing_project.is_some() {
                        let resp = kit::button(ui, open_rect, kit::Button { id: open_existing_id(), label: open_label, kind: kit::ButtonKind::Secondary, on: theme::surface(), enabled: true, busy: None, a11y: open_label, font: font.clone() });
                        if kit::activated(ui, &resp) { act_open = true; }
                    }
                    let resp = kit::button(ui, cancel_rect, kit::Button { id: cancel_id(), label: cancel_label, kind: kit::ButtonKind::Ghost, on: theme::surface(), enabled: true, busy: None, a11y: cancel_label, font: font.clone() });
                    if kit::activated(ui, &resp) { act_cancel = true; }
                    let resp = kit::button(ui, create_rect, kit::Button { id: create_id(), label: create_label, kind: kit::ButtonKind::Primary, on: theme::surface(), enabled: true, busy: None, a11y: create_label, font: font.clone() });
                    if kit::activated(ui, &resp) { act_create = true; }
                });
        });
    app.new_project_dlg.hits.panel = area.response.rect;

    if act_pick {
        let picked = if let Some(v) = app.new_project_dlg.pick_folder_override.take() {
            v
        } else {
            let cur = std::path::PathBuf::from(app.new_project_dlg.location.trim().trim_matches('"'));
            let mut dlg = rfd::FileDialog::new().set_title(if zh { "选择工程保存位置" } else { "Choose project location" });
            if cur.is_dir() { dlg = dlg.set_directory(&cur); }
            dlg.pick_folder()
        };
        if let Some(dir) = picked {
            let st = &mut app.new_project_dlg;
            st.location = dir.to_string_lossy().into_owned();
            st.error = None;
            st.existing_project = None;
            st.pending_parent = None;
            ctx.memory_mut(|m| m.request_focus(loc_id));
        }
        // 取消（None）不改变 location 与任何已填输入。
    }

    if esc_early && !composing {
        close_dialog(app, ctx);
        return;
    }
    if act_cancel {
        close_dialog(app, ctx);
        return;
    }
    if act_open {
        if let Some(target) = app.new_project_dlg.existing_project.clone() {
            open_existing(app, ctx, &target);
        }
        return;
    }
    let focused_button = focused == Some(create_id()) || focused == Some(cancel_id()) || focused == Some(open_existing_id());
    if act_create || (enter_early && !composing && !app.ime_commit_enter_pending(now) && !focused_button) {
        attempt_create(app, ctx);
    }
}
// ============================================================ 批 C：原生选父目录后的同名冲突确认（克制 L4，不恢复旧新建表单）

/// 父目录下默认工程名已被占用时的待确认状态：应用内确认后才创建第一个可用编号；旧项只读不改。
#[derive(Debug, Clone, PartialEq)]
pub struct NewProjectConfirm {
    pub parent: PathBuf,
    /// 占用默认名字的工程/文件夹（默认 basename 或当前阻塞名）。
    pub blocked_name: String,
    /// 当前建议的唯一候选 basename（含 .lumen），随竞争条件重算更新。
    pub candidate_name: String,
    pub notice: Option<String>,
    pub panel: Rect,
    pub ok_hit: Rect,
    pub cancel_hit: Rect,
    pub x_hit: Rect,
}

/// 纯函数：给定默认 basename 与序号，生成带编号的工程 basename（中文全角括号，英文半角）。
pub fn numbered_project_basename(zh: bool, n: u32) -> String {
    if zh { format!("未命名工程（{n}）.lumen") } else { format!("Untitled project ({n}).lumen") }
}

/// L4 同名确认：paper 卡片 + scrim，与新建工程旧 L4 一致的 CALM 淡入；Esc 取消 / Enter 确认；I1 由 ModalLayer::NewProject replay。
pub fn draw_parent_confirm(ctx: &egui::Context, app: &mut LumenApp) {
    use crate::ui::motion;
    let mid = egui::Id::new("new_project_confirm_enter");
    let Some(mut st) = app.new_project_confirm.clone() else {
        motion::reset_enter(ctx, mid);
        return;
    };
    app.replay_keys_for(ModalLayer::NewProject, ctx);
    let zh = app.lang == Lang::Zh;
    let composing = app.ime_is_composing() || !app.ime_preedit_egui.is_empty();
    let now = ctx.input(|i| i.time);
    let esc = !composing && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let enter = !composing && ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !app.ime_commit_enter_pending(now);
    let alpha = motion::enter(ctx, mid, true, motion::CALM);
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("new_project_confirm_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.set_opacity(alpha);
            ui.painter().rect_filled(r, Rounding::ZERO, theme::scrim());
        });
    let mut act_ok = false;
    let mut act_cancel = false;
    let title = if zh { "新建工程" } else { "New project" };
    let candidate = st.candidate_name.clone();
    let blocked = st.blocked_name.clone();
    let notice = st.notice.clone();
    let mut ok_hit = Rect::NOTHING;
    let mut cancel_hit = Rect::NOTHING;
    let mut x_hit = Rect::NOTHING;
    let area = egui::Area::new(egui::Id::new("new_project_confirm_area"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(Rounding::same(theme::RADIUS_CARD))
                .inner_margin(Margin::same(24.0))
                .show(ui, |ui| {
                    let w = (screen.width() - 80.0).clamp(360.0, 580.0);
                    ui.set_width(w);
                    a11y::region(ui, ui.max_rect(), egui::Id::new("new_project_confirm_region"), Role::Dialog, title);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(15.0).strong().color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (xr, xa) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
                            let x_name = if zh { "关闭确认" } else { "Close confirmation" };
                            let xr_resp = kit::icon_button(ui, xr, xa.id, "×", FontId::new(17.0, FontFamily::Proportional), theme::surface(), true, x_name);
                            x_hit = xr;
                            if kit::activated(ui, &xr_resp) { act_cancel = true; }
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new(if zh { format!("已存在同名工程或文件夹：{blocked}") } else { format!("A project or folder with that name already exists: {blocked}") }).size(13.0).color(theme::ink_dim()));
                    ui.add_space(6.0);
                    ui.label(RichText::new(if zh { format!("是否新建为 {candidate}？") } else { format!("Create the new project as {candidate}?") }).size(13.5).strong().color(theme::ink()));
                    if let Some(n) = notice.as_deref() {
                        ui.add_space(8.0);
                        ui.label(RichText::new(n).size(12.0).color(theme::alert()));
                    }
                    ui.add_space(18.0);
                    let ok_label = if zh { format!("新建为 {candidate}") } else { format!("Create as {candidate}") };
                    let cancel_label = if zh { "取消" } else { "Cancel" };
                    let font = FontId::new(13.0, FontFamily::Proportional);
                    let ok_w = (ui.painter().layout_no_wrap(ok_label.clone(), font.clone(), theme::paper()).size().x + 34.0).max(128.0);
                    let cancel_w = (ui.painter().layout_no_wrap(cancel_label.to_string(), font.clone(), theme::ink()).size().x + 34.0).max(76.0);
                    ui.horizontal(|ui| {
                        let (ok_rect, _) = ui.allocate_exact_size(Vec2::new(ok_w, 32.0), Sense::hover());
                        let ok_resp = kit::button(ui, ok_rect, kit::Button { id: egui::Id::new("new_project_confirm_ok"), label: &ok_label, kind: kit::ButtonKind::Primary, on: theme::surface(), enabled: true, busy: None, a11y: &ok_label, font: font.clone() });
                        ok_hit = ok_rect;
                        if kit::activated(ui, &ok_resp) { act_ok = true; }
                        ui.add_space(8.0);
                        let (cancel_rect, _) = ui.allocate_exact_size(Vec2::new(cancel_w, 32.0), Sense::hover());
                        let cancel_resp = kit::button(ui, cancel_rect, kit::Button { id: egui::Id::new("new_project_confirm_cancel"), label: cancel_label, kind: kit::ButtonKind::Secondary, on: theme::surface(), enabled: true, busy: None, a11y: cancel_label, font });
                        cancel_hit = cancel_rect;
                        if kit::activated(ui, &cancel_resp) { act_cancel = true; }
                    });
                });
        });
    st.panel = area.response.rect;
    st.ok_hit = ok_hit;
    st.cancel_hit = cancel_hit;
    st.x_hit = x_hit;
    app.new_project_confirm = Some(st);
    if act_cancel || esc {
        app.new_project_confirm = None;
        motion::reset_enter(ctx, mid);
        return;
    }
    if act_ok || enter {
        app.confirm_new_project_candidate();
    }
}