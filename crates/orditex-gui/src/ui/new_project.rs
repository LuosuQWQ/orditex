//! 精致版单层 L4 自绘「新建 Orditex 工程 / New Orditex project」：
//! 名称/父目录实时验证 + 完整路径预览 + 打开即自动建议唯一可用编号，主按钮仅对唯一可用路径启用。
//! 只把「选择其他位置…」交给原生 rfd pick_folder 选父目录（取消不改输入）；不在正常路径先开任何原生对话框。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, FontFamily, FontId, Margin, Rect, RichText, Rounding, Sense, Vec2};
use eframe::egui::accesskit::Role;

use crate::app::{OrditexApp, ModalLayer};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::{a11y, kit};

pub const SUFFIX: &str = ".orditex";
pub const DEFAULT_NAME: &str = "未命名工程.orditex";
pub const DEFAULT_NAME_EN: &str = "Untitled project.orditex";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError { Empty, DotOnly, IllegalChar(char), Reserved, TooLong }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName {
    /// Project::create 的显示标题：去掉 `.orditex` 后缀。
    pub title: String,
    /// 磁盘上的文件夹名：一定以小写 `.orditex` 结尾。
    pub folder: String,
}

pub fn name_error_text(err: &NameError, zh: bool) -> String {
    match err {
        NameError::Empty => if zh { "工程名称不能为空。".into() } else { "Project name cannot be empty.".into() },
        NameError::DotOnly => if zh { "名称不能只含点号。".into() } else { "Name cannot contain only dots.".into() },
        NameError::IllegalChar(c) => if zh { format!("工程名不能包含 {c:?}；Windows 不允许 < > : \" / \\ | ? * 或控制字符。") } else { format!("Name cannot contain {c:?}; Windows does not allow < > : \" / \\ | ? * or control characters.") },
        NameError::Reserved => if zh { "这是 Windows 保留名称，请换一个。".into() } else { "That is a reserved Windows name; choose another.".into() },
        NameError::TooLong => if zh { "名称过长（最多 255 个字符）。".into() } else { "Name is too long (maximum 255 characters).".into() },
    }
}

/// 规范化名称：去首尾空白，不区分大小写地识别已有 `.orditex`、不双写，统一成小写后缀；返回标题（去后缀）与文件夹名。
pub fn normalize_project_name(raw: &str) -> Result<ProjectName, NameError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return Err(NameError::Empty); }
    let lower = trimmed.to_ascii_lowercase();
    let base_raw = if lower.ends_with(SUFFIX) { &trimmed[..trimmed.len() - SUFFIX.len()] } else { trimmed };
    let base = base_raw.trim();
    if base.is_empty() { return Err(NameError::Empty); }
    if base == "." || base == ".." || base.chars().all(|c| c == '.') { return Err(NameError::DotOnly); }
    if let Some(c) = base.chars().find(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')) { return Err(NameError::IllegalChar(c)); }
    let stem = base.split('.').next().unwrap_or("").trim().to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "clock$")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if reserved { return Err(NameError::Reserved); }
    let folder = format!("{base}{SUFFIX}");
    if folder.encode_utf16().count() > 255 { return Err(NameError::TooLong); }
    Ok(ProjectName { title: base.to_string(), folder })
}

pub fn default_project_basename(zh: bool) -> &'static str { if zh { DEFAULT_NAME } else { DEFAULT_NAME_EN } }

/// 给定已规范 folder（含 .orditex）生成编号建议：中文全角括号、英文半角括号。
pub fn numbered_from_folder(folder: &str, n: u32, zh: bool) -> String {
    let stem = folder.strip_suffix(SUFFIX).unwrap_or(folder);
    if zh { format!("{stem}（{n}）{SUFFIX}") } else { format!("{stem} ({n}){SUFFIX}") }
}

fn occupied(parent: &Path, folder: &str) -> bool { std::fs::symlink_metadata(parent.join(folder)).is_ok() }

pub fn first_available_numbered(parent: &Path, folder: &str, zh: bool) -> Option<String> {
    for n in 1..=9999u32 { let cand = numbered_from_folder(folder, n, zh); if !occupied(parent, &cand) { return Some(cand); } }
    None
}

/// 打开对话框时给父目录的第一个可用名称：默认名空闲→默认；已占用（文件/目录/链接）→直接首个可用编号。
pub fn first_available_project_name(parent: &Path, zh: bool) -> Option<String> {
    let default = default_project_basename(zh);
    if !occupied(parent, default) { return Some(default.to_string()); }
    first_available_numbered(parent, default, zh)
}

/// Windows Known Folder FOLDERID_Documents；不猜 USERPROFILE。
#[cfg(windows)]
pub fn known_folder_documents() -> Option<PathBuf> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)] struct Guid { data1: u32, data2: u16, data3: u16, data4: [u8; 8] }
    #[link(name = "shell32")] unsafe extern "system" { fn SHGetKnownFolderPath(rfid: *const Guid, dwflags: u32, htoken: *mut c_void, ppsz_path: *mut *mut u16) -> i32; }
    #[link(name = "ole32")] unsafe extern "system" { fn CoTaskMemFree(pv: *const c_void); }
    let folder = Guid { data1: 0xFDD3_9AD0, data2: 0x238F, data3: 0x46AF, data4: [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7] };
    let mut ptr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&folder, 0, std::ptr::null_mut(), &mut ptr) };
    if hr != 0 || ptr.is_null() { return None; }
    let mut len = 0usize; unsafe { while *ptr.add(len) != 0 { len += 1; } }
    let wide = unsafe { std::slice::from_raw_parts(ptr, len) };
    let os = OsString::from_wide(wide); unsafe { CoTaskMemFree(ptr.cast()); }
    let p = PathBuf::from(os); if p.as_os_str().is_empty() { None } else { Some(p) }
}
#[cfg(not(windows))] pub fn known_folder_documents() -> Option<PathBuf> { None }

/// 默认保存位置：Windows 真实 Documents KnownFolder；取不到/不存在则 USERPROFILE\Documents、USERPROFILE、cwd、临时目录。
pub fn default_documents_dir() -> PathBuf {
    if let Some(docs) = known_folder_documents() { if docs.is_dir() { return docs; } }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) {
        let docs = home.join("Documents"); if docs.is_dir() { return docs; } if home.is_dir() { return home; }
    }
    if let Ok(cwd) = std::env::current_dir() { if cwd.is_dir() { return cwd; } if let Some(parent) = cwd.parent() { if parent.is_dir() { return parent.to_path_buf(); } } }
    std::env::temp_dir()
}

#[derive(Debug, Clone)]
pub struct NewProjectHits {
    pub panel: Rect,
    pub name: Rect,
    pub location: Rect,
    pub pick_folder: Rect,
    pub create: Rect,
    pub cancel: Rect,
    pub close_x: Rect,
    pub preview: Rect,
    pub error: Rect,
    pub notice: Rect,
    pub suggestion: Rect,
    pub open_existing: Rect,
}
impl Default for NewProjectHits {
    fn default() -> Self { Self { panel: Rect::NOTHING, name: Rect::NOTHING, location: Rect::NOTHING, pick_folder: Rect::NOTHING, create: Rect::NOTHING, cancel: Rect::NOTHING, close_x: Rect::NOTHING, preview: Rect::NOTHING, error: Rect::NOTHING, notice: Rect::NOTHING, suggestion: Rect::NOTHING, open_existing: Rect::NOTHING } }
}

#[derive(Debug, Clone)]
pub struct NewProjectState {
    pub open: bool,
    /// 名称输入（可含或不含 .orditex；预览/提交自动补且不双写）。
    pub name: String,
    /// 父目录（Documents 或上次成功父目录；可编辑，也可由「选择其他位置…」原生选父目录回填）。
    pub location: String,
    /// 无头测试注入：Some(None)=模拟取消选父目录；Some(Some(dir))=模拟选中该目录；None=真实 rfd pick_folder。
    pub pick_folder_override: Option<Option<PathBuf>>,
    pub focus_pending: bool,
    /// 打开时因默认名占用而预填的可用编号名；只要输入仍是它，就显示轻说明「已有同名工程，已自动改用新名称」。
    pub auto_suggested: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub suggestion: Option<String>,
    /// 手动/默认同名且该路径是有效 Orditex 工程（有 manifest）：对话框内可直接打开。
    pub existing_project: Option<PathBuf>,
    pub preview: String,
    pub target: Option<PathBuf>,
    pub can_submit: bool,
    /// 仅无头回归注入：在验证通过后、真正 create_dir 前占用该路径，稳定模拟确认提交瞬间的竞争条件。
    pub race_inject_occupy: Option<PathBuf>,
    pub hits: NewProjectHits,
}
impl Default for NewProjectState {
    fn default() -> Self { Self { open: false, name: String::new(), location: String::new(), pick_folder_override: None, focus_pending: false, auto_suggested: None, notice: None, error: None, suggestion: None, existing_project: None, preview: String::new(), target: None, can_submit: false, race_inject_occupy: None, hits: NewProjectHits::default() } }
}

fn resolve_parent(raw: &str) -> Option<PathBuf> {
    let t = raw.trim().trim_matches('"').trim();
    if t.is_empty() || t.contains('\0') { return None; }
    let p = PathBuf::from(t);
    Some(if p.is_absolute() { p } else { std::env::current_dir().unwrap_or_default().join(p) })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProjectValidation {
    pub parent: Option<PathBuf>,
    pub normalized: Option<ProjectName>,
    pub target: Option<PathBuf>,
    pub preview: String,
    pub error: Option<String>,
    pub suggestion: Option<String>,
    pub existing_project: Option<PathBuf>,
    pub can_submit: bool,
}

fn conflict_text(folder: &str, suggestion: Option<&str>, zh: bool) -> String {
    match suggestion {
        Some(s) => if zh { format!("已存在同名工程或文件：{folder}。建议改用 {s}。") } else { format!("A project or file with that name already exists: {folder}. Suggested name: {s}.") },
        None => if zh { format!("已存在同名工程或文件：{folder}，且找不到可用编号，请换一个名称。") } else { format!("A project or file with that name already exists: {folder}, and no free numbered name was found. Please choose another name.") },
    }
}

/// 纯实时验证：父目录真实存在/是目录/非 .orditex 元数据/不在任何工程内；名称非空合法；目标全类型占用（文件或目录）→内联冲突+可用编号建议、主按钮禁用。
pub fn validate_new_project(parent_raw: &str, name_raw: &str, zh: bool) -> NewProjectValidation {
    let mut v = NewProjectValidation::default();
    let pname_res = normalize_project_name(name_raw);
    let preview_name = pname_res.as_ref().map(|n| n.folder.clone()).unwrap_or_else(|_| name_raw.trim().to_string());
    let parent = resolve_parent(parent_raw);
    v.preview = match &parent { Some(p) => p.join(&preview_name).display().to_string(), None => format!("{}\\{}", parent_raw.trim(), preview_name) };
    let Some(parent) = parent else { v.error = Some(if zh { "保存位置不能为空。".into() } else { "Save location cannot be empty.".into() }); return v; };
    v.parent = Some(parent.clone());
    if !parent.is_dir() {
        v.error = Some(if zh { format!("保存位置不存在或不是文件夹：{}", parent.display()) } else { format!("Save location does not exist or is not a folder: {}", parent.display()) });
        return v;
    }
    if crate::app::has_orditex_metadata_component(&parent) {
        v.error = Some(if zh { format!("保存位置不能在 .orditex 元数据目录中：{}", parent.display()) } else { format!("Save location cannot be inside a .orditex metadata folder: {}", parent.display()) });
        return v;
    }
    let enclosing = if orditex_store::project::manifest_path(&parent).exists() { Some(parent.clone()) } else { crate::app::enclosing_project_root_for_target(&parent) };
    if let Some(root) = enclosing {
        v.error = Some(if zh { format!("保存位置位于工程 {} 内部，请选择工程外的文件夹。", root.display()) } else { format!("Save location is inside project {}. Choose a folder outside it.", root.display()) });
        return v;
    }
    let pname = match pname_res { Ok(n) => n, Err(e) => { v.error = Some(name_error_text(&e, zh)); return v; } };
    let target = parent.join(&pname.folder);
    v.preview = target.display().to_string();
    if occupied(&parent, &pname.folder) {
        let sugg = first_available_numbered(&parent, &pname.folder, zh);
        v.error = Some(conflict_text(&pname.folder, sugg.as_deref(), zh));
        v.suggestion = sugg;
        if orditex_store::project::manifest_path(&target).exists() { v.existing_project = Some(target.clone()); }
        v.normalized = Some(pname);
        v.target = Some(target);
        return v;
    }
    v.target = Some(target);
    v.normalized = Some(pname);
    v.can_submit = true;
    v
}

pub fn name_input_id() -> egui::Id { egui::Id::new("new_project_name") }
pub fn location_input_id() -> egui::Id { egui::Id::new("new_project_location") }
fn create_id() -> egui::Id { egui::Id::new("new_project_create") }
fn cancel_id() -> egui::Id { egui::Id::new("new_project_cancel") }
fn close_id() -> egui::Id { egui::Id::new("new_project_close") }
fn pick_folder_id() -> egui::Id { egui::Id::new("new_project_pick_folder") }
fn suggestion_id() -> egui::Id { egui::Id::new("new_project_use_suggestion") }

fn saved_parent_valid(p: &Path) -> bool {
    // 只接受仍存在、非 .orditex 元数据、非工程根/子目录的父目录；任何失效/删除都回退 Documents。
    p.is_dir() && !crate::app::has_orditex_metadata_component(p) && !orditex_store::project::manifest_path(p).exists() && crate::app::enclosing_project_root_for_target(p).is_none()
}

fn prefill_for_parent(parent: &Path, zh: bool) -> (String, Option<String>, Option<String>, Option<PathBuf>) {
    let default = default_project_basename(zh);
    let default_path = parent.join(default);
    let existing_project = if occupied(parent, default) && orditex_store::project::manifest_path(&default_path).exists() { Some(default_path) } else { None };
    match first_available_project_name(parent, zh) {
        Some(name) if name != default => {
            let notice = if existing_project.is_some() {
                if zh { "已存在同名工程，已自动改用新名称。".to_string() } else { "That project name is taken; a new name is filled in.".to_string() }
            } else if zh { format!("已有同名工程或文件，已自动改用新名称：{name}") } else { format!("That project or file name is taken; a new name is filled in: {name}") };
            (name.clone(), Some(name), Some(notice), existing_project)
        }
        Some(name) => (name, None, None, None),
        None => (default.to_string(), None, None, None),
    }
}

impl OrditexApp {
    /// 入口（文件菜单/palette/欢迎/启动无最近）：单层自绘 L4，不再调用任何原生对话框选父目录。
    pub fn open_new_project_dialog(&mut self) {
        let zh = self.lang == Lang::Zh;
        let fallback = default_documents_dir();
        let parent = self.config.last_new_project_parent.as_deref().map(PathBuf::from).filter(|p| saved_parent_valid(p)).unwrap_or(fallback);
        let (name, auto_suggested, notice, existing_project) = prefill_for_parent(&parent, zh);
        self.new_project_dlg = NewProjectState { open: true, name, location: parent.to_string_lossy().into_owned(), auto_suggested, notice, existing_project, focus_pending: true, ..Default::default() };
    }
}

fn close_dialog(app: &mut OrditexApp, ctx: &egui::Context) {
    app.new_project_dlg.open = false;
    app.new_project_dlg.focus_pending = false;
    app.new_project_dlg.error = None;
    app.new_project_dlg.notice = None;
    app.new_project_dlg.suggestion = None;
    app.new_project_dlg.auto_suggested = None;
    app.new_project_dlg.existing_project = None;
    app.new_project_dlg.hits = NewProjectHits::default();
    ctx.memory_mut(|m| { m.surrender_focus(name_input_id()); m.surrender_focus(location_input_id()); m.surrender_focus(create_id()); m.surrender_focus(cancel_id()); });
}
fn adopt_parent(st: &mut NewProjectState, dir: PathBuf, zh: bool) {
    st.location = dir.to_string_lossy().into_owned();
    let default = default_project_basename(zh);
    let current_folder = normalize_project_name(&st.name).ok().map(|n| n.folder);
    let still_default = st.auto_suggested.is_some() || current_folder.as_deref().map(|f| f.eq_ignore_ascii_case(default)).unwrap_or(false);
    if still_default {
        let (name, auto_suggested, notice, existing_project) = prefill_for_parent(&dir, zh);
        st.name = name; st.auto_suggested = auto_suggested; st.notice = notice; st.existing_project = existing_project;
    } else { st.auto_suggested = None; st.notice = None; st.existing_project = None; }
    st.error = None; st.suggestion = None;
}

/// 提交：仅当实时验证唯一可用路径。成功走 new_project_at（已含幽灵清理/回滚）并记住父目录；竞态被占→重新建议并保持对话框提示。
fn submit_new_project(app: &mut OrditexApp, ctx: &egui::Context) {
    let zh = app.lang == Lang::Zh;
    let val = validate_new_project(&app.new_project_dlg.location, &app.new_project_dlg.name, zh);
    if !val.can_submit { app.new_project_dlg.error = val.error; app.new_project_dlg.suggestion = val.suggestion; app.new_project_dlg.can_submit = false; return; }
    let Some(target) = val.target.clone() else { return; };
    let Some(parent) = val.parent.clone() else { return; };
    let folder = val.normalized.as_ref().map(|n| n.folder.clone()).unwrap_or_default();
    app.new_project_dlg.error = None; app.new_project_dlg.suggestion = None; app.new_project_dlg.notice = None;
    if let Some(occupy) = app.new_project_dlg.race_inject_occupy.take() { let _ = std::fs::create_dir_all(occupy); }
    app.new_project_at(&target);
    let ok = app.project.as_ref().map(|p| p.root() == target.as_path()).unwrap_or(false) && target.join(".orditex").join("project.json").is_file();
    if ok {
        close_dialog(app, ctx);
        // 仅成功才记住父目录并持久化（new_for_test persist_to_disk=false 不写真实配置）。
        app.config.last_new_project_parent = Some(parent.to_string_lossy().into_owned());
        let _ = app.persist_config();
        return;
    }
    let mut st = app.new_project_dlg.clone();
    st.auto_suggested = None; st.notice = None;
    if target.exists() {
        // 确认到 create_dir 之间候选被竞争占用：new_project_at 的 AlreadyExists 没有改任何旧项；清 toast，改内联重算建议。
        app.last_error = None;
        let sugg = first_available_numbered(&parent, &folder, zh);
        st.error = Some(conflict_text_fallback(&folder, sugg.as_deref(), zh));
        st.suggestion = sugg;
        st.can_submit = false;
    } else {
        let msg = app.last_error.take().unwrap_or_else(|| if zh { "创建工程失败，未改动任何文件。".into() } else { "Could not create the project: nothing was created and the current project was not changed.".into() });
        st.error = Some(msg); st.suggestion = None; st.can_submit = false;
    }
    app.new_project_dlg = st;
}

fn conflict_text_fallback(folder: &str, suggestion: Option<&str>, zh: bool) -> String {
    match suggestion {
        Some(s) => if zh { format!("已存在同名工程或文件：{folder}。建议改用 {s}。") } else { format!("A project or file with that name already exists: {folder}. Suggested name: {s}.") },
        None => if zh { format!("已存在同名工程或文件：{folder}，且找不到可用编号，请换一个名称。") } else { format!("A project or file with that name already exists: {folder}, and no free numbered name was found. Please choose another name.") },
    }
}

/// L4 纸墨卡片绘制（每帧调用；关闭立即返回）。CALM 淡入只作用于可视 alpha，命中从首帧就在最终位置。
pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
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
    let width_outer = 560.0_f32.min((screen.width() - 32.0).max(300.0));
    let inner_w = width_outer - 40.0;
    let alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::CALM);
    let name_id = name_input_id(); let loc_id = location_input_id();

    egui::Area::new(egui::Id::new("new_project_scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.set_opacity(alpha);
        ui.painter().rect_filled(r, Rounding::ZERO, theme::scrim());
    });

    let mut act_create = false; let mut act_cancel = false; let mut act_x = false; let mut act_pick = false; let mut act_use_suggestion = false; let mut act_open_existing = false;
    let title = if zh { "新建 Orditex 工程" } else { "New Orditex project" };
    let area = egui::Area::new(egui::Id::new("new_project_dialog_area")).order(egui::Order::Tooltip).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
        ui.set_opacity(alpha);
        egui::Frame::none().fill(theme::paper()).rounding(Rounding::same(theme::RADIUS_CARD)).shadow(theme::floating_shadow()).inner_margin(Margin::same(20.0)).show(ui, |ui| {
            ui.set_width(inner_w);
            a11y::region(ui, ui.max_rect(), egui::Id::new("new_project_dialog"), Role::Dialog, title);
            let st = &mut app.new_project_dlg;
            st.hits = NewProjectHits::default();
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(17.0).strong().color(theme::ink()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (xr, xa) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
                    let x_name = if zh { "关闭新建工程" } else { "Close new project" };
                    let xresp = kit::icon_button(ui, xr, xa.id, "×", FontId::new(17.0, FontFamily::Proportional), theme::paper(), true, x_name);
                    st.hits.close_x = xr;
                    if kit::activated(ui, &xresp) { act_x = true; }
                });
            });
            ui.add_space(12.0);
            ui.label(RichText::new(if zh { "工程名称" } else { "Project name" }).size(12.5).strong().color(theme::ink()));
            ui.add_space(4.0);
            let name_frame = egui::Frame::none().fill(theme::surface_2()).rounding(Rounding::same(theme::RADIUS_SMALL)).inner_margin(Margin::symmetric(10.0, 7.0)).show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut st.name).id(name_id).frame(false).desired_width(f32::INFINITY).font(FontId::new(14.0, FontFamily::Proportional)))
            });
            st.hits.name = name_frame.response.rect;
            a11y::name_input(ctx, name_id, if zh { "工程名称" } else { "Project name" });
            let name_changed = name_frame.inner.changed();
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
            ui.add_space(10.0);
            ui.label(RichText::new(if zh { "保存位置" } else { "Save location" }).size(12.5).strong().color(theme::ink()));
            ui.add_space(4.0);
            let loc_frame = egui::Frame::none().fill(theme::surface_2()).rounding(Rounding::same(theme::RADIUS_SMALL)).inner_margin(Margin::symmetric(10.0, 7.0)).show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut st.location).id(loc_id).frame(false).desired_width(f32::INFINITY).font(FontId::new(13.5, FontFamily::Proportional)))
            });
            st.hits.location = loc_frame.response.rect;
            a11y::name_input(ctx, loc_id, if zh { "保存位置" } else { "Save location" });
            if loc_frame.inner.changed() { st.auto_suggested = None; st.notice = None; }
            ui.add_space(5.0);
            let pick_label = if zh { "选择其他位置…" } else { "Choose another location…" };
            let pfont = FontId::new(12.5, FontFamily::Proportional);
            let pw = (ui.painter().layout_no_wrap(pick_label.to_string(), pfont.clone(), theme::ink()).size().x + 30.0).max(112.0);
            let (prow, _) = ui.allocate_exact_size(Vec2::new(inner_w, 28.0), Sense::hover());
            let pick_rect = Rect::from_min_size(prow.left_top(), Vec2::new(pw, 28.0));
            st.hits.pick_folder = pick_rect;
            let presp = kit::button(ui, pick_rect, kit::Button { id: pick_folder_id(), label: pick_label, kind: kit::ButtonKind::Ghost, on: theme::paper(), enabled: true, busy: None, a11y: pick_label, font: pfont });
            if kit::activated(ui, &presp) { act_pick = true; }
            let _ = name_changed;

            // ---- 实时验证（同帧）：预览最终完整路径、内联错误/建议、主按钮可用性。 ----
            let val = validate_new_project(&st.location, &st.name, zh);
            let auto_active = val.error.is_none() && st.auto_suggested.as_deref().is_some() && st.auto_suggested.as_deref() == val.normalized.as_ref().map(|n| n.folder.as_str());
            let previous_blocked_project = if auto_active { st.existing_project.clone() } else { None };
            st.error = val.error.clone();
            st.suggestion = val.suggestion.clone();
            st.existing_project = val.existing_project.clone().or(previous_blocked_project);
            st.preview = val.preview.clone();
            st.target = val.target.clone();
            st.can_submit = val.can_submit;
            let cand_folder = val.normalized.as_ref().map(|n| n.folder.as_str());
            st.notice = if auto_active {
                let c = cand_folder.unwrap_or("");
                Some(if st.existing_project.is_some() {
                    if zh { "已存在同名工程，已自动改用新名称。".to_string() } else { "That project name is taken; a new name is filled in.".to_string() }
                } else if zh { format!("已有同名工程或文件，已自动改用新名称：{c}") } else { format!("That project or file name is taken; a new name is filled in: {c}") })
            } else { None };

            ui.add_space(10.0);
            ui.label(RichText::new(if zh { "将创建" } else { "Will create" }).size(11.5).color(theme::ink_dim()));
            ui.add_space(3.0);
            let preview_frame = egui::Frame::none().fill(theme::surface()).rounding(Rounding::same(theme::RADIUS_SMALL)).inner_margin(Margin::symmetric(10.0, 7.0)).show(ui, |ui| {
                ui.set_width((inner_w - 20.0).max(40.0));
                let resp = ui.add(egui::Label::new(RichText::new(st.preview.clone()).size(12.5).color(theme::ink())).truncate());
                resp.on_hover_text(st.preview.clone())
            });
            st.hits.preview = preview_frame.response.rect;
            if let Some(notice) = st.notice.as_deref() {
                ui.add_space(10.0);
                let r = kit::notice(ui, inner_w, notice, kit::Tone::Info);
                st.hits.notice = r.rect;
            }
            if st.existing_project.is_some() {
                ui.add_space(6.0);
                let open_label = if zh { "打开已有工程" } else { "Open existing project" };
                let ofont = FontId::new(12.5, FontFamily::Proportional);
                let ow = (ui.painter().layout_no_wrap(open_label.to_string(), ofont.clone(), theme::ink()).size().x + 30.0).max(108.0);
                let (orr, _) = ui.allocate_exact_size(Vec2::new(ow, 28.0), Sense::hover());
                st.hits.open_existing = orr;
                let oresp = kit::button(ui, orr, kit::Button { id: egui::Id::new("new_project_open_existing"), label: open_label, kind: kit::ButtonKind::Secondary, on: theme::paper(), enabled: true, busy: None, a11y: open_label, font: ofont });
                if kit::activated(ui, &oresp) { act_open_existing = true; }
            }
            if let Some(err) = st.error.as_deref() {
                ui.add_space(10.0);
                let r = kit::notice(ui, inner_w, err, kit::Tone::Error);
                st.hits.error = r.rect;
                if let Some(_sug) = st.suggestion.clone() {
                    ui.add_space(6.0);
                    let use_label = if zh { "使用建议名" } else { "Use suggested name" };
                    let ufont = FontId::new(12.5, FontFamily::Proportional);
                    let uw = (ui.painter().layout_no_wrap(use_label.to_string(), ufont.clone(), theme::ink()).size().x + 30.0).max(108.0);
                    let (ur, _) = ui.allocate_exact_size(Vec2::new(uw, 28.0), Sense::hover());
                    st.hits.suggestion = ur;
                    let uresp = kit::button(ui, ur, kit::Button { id: suggestion_id(), label: use_label, kind: kit::ButtonKind::Secondary, on: theme::paper(), enabled: true, busy: None, a11y: use_label, font: ufont });
                    if kit::activated(ui, &uresp) { act_use_suggestion = true; }
                }
            }
            ui.add_space(16.0);
            let (row, _) = ui.allocate_exact_size(Vec2::new(inner_w, 32.0), Sense::hover());
            let font = FontId::new(13.0, FontFamily::Proportional);
            let measure = |label: &str| -> f32 { (ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x + 34.0).max(92.0) };
            let create_label = if zh { "新建工程".to_string() } else { "New project".to_string() };
            let cancel_label = if zh { "取消" } else { "Cancel" };
            let cw = measure(&create_label); let kw = measure(cancel_label);
            let create_rect = Rect::from_min_size(egui::pos2(row.right() - cw, row.top()), Vec2::new(cw, 32.0));
            let cancel_rect = Rect::from_min_size(egui::pos2(create_rect.left() - 10.0 - kw, row.top()), Vec2::new(kw, 32.0));
            st.hits.create = create_rect; st.hits.cancel = cancel_rect;
            let cresp = kit::button(ui, cancel_rect, kit::Button { id: cancel_id(), label: cancel_label, kind: kit::ButtonKind::Ghost, on: theme::paper(), enabled: true, busy: None, a11y: cancel_label, font: font.clone() });
            if kit::activated(ui, &cresp) { act_cancel = true; }
            let can_submit = st.can_submit;
            let nresp = kit::button(ui, create_rect, kit::Button { id: create_id(), label: &create_label, kind: kit::ButtonKind::Primary, on: theme::paper(), enabled: can_submit, busy: None, a11y: &create_label, font });
            if kit::activated(ui, &nresp) { act_create = true; }
        });
    });
    app.new_project_dlg.hits.panel = area.response.rect;

    if act_pick {
        let zh_now = app.lang == Lang::Zh;
        let picked = if let Some(v) = app.new_project_dlg.pick_folder_override.take() { v } else {
            let cur = PathBuf::from(app.new_project_dlg.location.trim().trim_matches('"'));
            let mut dlg = rfd::FileDialog::new().set_title(if zh_now { "选择其他工程保存位置" } else { "Choose another location for the new project" });
            if cur.is_dir() { dlg = dlg.set_directory(&cur); }
            dlg.pick_folder()
        };
        if let Some(dir) = picked { adopt_parent(&mut app.new_project_dlg, dir, zh_now); ctx.memory_mut(|m| m.request_focus(name_id)); }
        // 取消（None）不改当前位置、不改名称/提示/工程；只消费注入器。
        return;
    }
    if esc_early && !composing { close_dialog(app, ctx); return; }
    if act_cancel || act_x { close_dialog(app, ctx); return; }
    if act_use_suggestion {
        if let Some(sug) = app.new_project_dlg.suggestion.take() {
            app.new_project_dlg.name = sug; app.new_project_dlg.auto_suggested = None; app.new_project_dlg.notice = None; app.new_project_dlg.error = None;
            ctx.memory_mut(|m| m.request_focus(name_id));
        }
        return;
    }
    if act_open_existing {
        if let Some(path) = app.new_project_dlg.existing_project.clone() {
            if app.open_existing_project_at(&path) { close_dialog(app, ctx); }
            else { app.new_project_dlg.error = app.last_error.take().or_else(|| Some(if app.lang == Lang::Zh { "无法打开该工程。" } else { "Could not open the project." }.into())); }
        }
        return;
    }
    let focused_button = focused == Some(create_id()) || focused == Some(cancel_id()) || focused == Some(close_id()) || focused == Some(suggestion_id()) || focused == Some(pick_folder_id()) || focused == Some(egui::Id::new("new_project_open_existing"));
    let valid_now = app.new_project_dlg.can_submit;
    if (act_create || (enter_early && !composing && !app.ime_commit_enter_pending(now) && !focused_button)) && valid_now {
        submit_new_project(app, ctx);
    }
}
// ============================================================ 批 C：原生选父目录后的同名冲突确认（克制 L4，不恢复旧新建表单）

/// 父目录下默认工程名已被占用时的待确认状态：应用内确认后才创建第一个可用编号；旧项只读不改。
#[derive(Debug, Clone, PartialEq)]
pub struct NewProjectConfirm {
    pub parent: PathBuf,
    /// 占用默认名字的工程/文件夹（默认 basename 或当前阻塞名）。
    pub blocked_name: String,
    /// 当前建议的唯一候选 basename（含 .orditex），随竞争条件重算更新。
    pub candidate_name: String,
    pub notice: Option<String>,
    pub panel: Rect,
    pub ok_hit: Rect,
    pub cancel_hit: Rect,
    pub x_hit: Rect,
    /// 「打开已有工程」命中区（仅阻塞项是带 manifest 的有效 Orditex 工程时存在）。
    pub open_existing_hit: Rect,
}

/// 纯函数：给定默认 basename 与序号，生成带编号的工程 basename（中文全角括号，英文半角）。
pub fn numbered_project_basename(zh: bool, n: u32) -> String {
    if zh { format!("未命名工程（{n}）.orditex") } else { format!("Untitled project ({n}).orditex") }
}

/// L4 同名确认：paper 卡片 + scrim，与新建工程旧 L4 一致的 CALM 淡入；Esc 取消 / Enter 确认；I1 由 ModalLayer::NewProject replay。
pub fn draw_parent_confirm(ctx: &egui::Context, app: &mut OrditexApp) {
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
    let mut act_open_existing = false;
    let title = if zh { "新建工程" } else { "New project" };
    let candidate = st.candidate_name.clone();
    let blocked = st.blocked_name.clone();
    let blocked_path = st.parent.join(&blocked);
    let can_open_existing = orditex_store::project::manifest_path(&blocked_path).is_file();
    let notice = st.notice.clone();
    let mut ok_hit = Rect::NOTHING;
    let mut cancel_hit = Rect::NOTHING;
    let mut x_hit = Rect::NOTHING;
    let mut open_existing_hit = Rect::NOTHING;
    let area = egui::Area::new(egui::Id::new("new_project_confirm_area"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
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
                    ui.label(RichText::new(if zh { format!("是否新建 {candidate}？") } else { format!("Create {candidate} instead?") }).size(13.5).strong().color(theme::ink()));
                    if let Some(n) = notice.as_deref() {
                        ui.add_space(8.0);
                        ui.label(RichText::new(n).size(12.0).color(theme::alert()));
                    }
                    ui.add_space(18.0);
                    let ok_label = if zh { "新建工程".to_string() } else { "New project".to_string() };
                    let cancel_label = if zh { "取消" } else { "Cancel" };
                    let font = FontId::new(13.0, FontFamily::Proportional);
                    let ok_w = (ui.painter().layout_no_wrap(ok_label.clone(), font.clone(), theme::paper()).size().x + 34.0).max(128.0);
                    let cancel_w = (ui.painter().layout_no_wrap(cancel_label.to_string(), font.clone(), theme::ink()).size().x + 34.0).max(76.0);
                    ui.horizontal(|ui| {
                        let (ok_rect, _) = ui.allocate_exact_size(Vec2::new(ok_w, 32.0), Sense::hover());
                        let ok_resp = kit::button(ui, ok_rect, kit::Button { id: egui::Id::new("new_project_confirm_ok"), label: &ok_label, kind: kit::ButtonKind::Primary, on: theme::surface(), enabled: true, busy: None, a11y: &ok_label, font: font.clone() });
                        ok_hit = ok_rect;
                        if kit::activated(ui, &ok_resp) { act_ok = true; }
                        if can_open_existing {
                            ui.add_space(8.0);
                            let open_label = if zh { "打开已有工程" } else { "Open existing project" };
                            let open_w = (ui.painter().layout_no_wrap(open_label.to_string(), font.clone(), theme::ink()).size().x + 34.0).max(128.0);
                            let (open_rect, _) = ui.allocate_exact_size(Vec2::new(open_w, 32.0), Sense::hover());
                            let open_resp = kit::button(ui, open_rect, kit::Button { id: egui::Id::new("new_project_confirm_open_existing"), label: open_label, kind: kit::ButtonKind::Secondary, on: theme::surface(), enabled: true, busy: None, a11y: open_label, font: font.clone() });
                            open_existing_hit = open_rect;
                            if kit::activated(ui, &open_resp) { act_open_existing = true; }
                        }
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
    st.open_existing_hit = open_existing_hit;
    app.new_project_confirm = Some(st.clone());
    if act_open_existing && can_open_existing {
        if app.open_existing_project_at(&blocked_path) {
            app.new_project_confirm = None;
            motion::reset_enter(ctx, mid);
            return;
        }
        // 打开失败：留在确认框并显示原因，绝不新建或改动旧工程。
        st.notice = app.last_error.take().or_else(|| Some(if zh { "无法打开已有工程。" } else { "Could not open the existing project." }.into()));
        app.new_project_confirm = Some(st);
        return;
    }
    if act_cancel || esc {
        app.new_project_confirm = None;
        motion::reset_enter(ctx, mid);
        return;
    }
    if act_ok || enter {
        app.confirm_new_project_candidate();
    }
}