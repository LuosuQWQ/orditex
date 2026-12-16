//! 危险动作：清空当前用户 Orditex 痕迹并退出。仅 appdata、已知工程/文稿旁 exact `.orditex`、程序诊断日志。
//!
//! 安全约束（审计 AUD-B01 / AUD-M01 / AUD-M02）：
//! - 只删除**词法原始候选路径**；`canonicalize` 绝不用于删除路径（这里连去重也不跟随链接，只用词法键）。
//! - 重解析点（junction / 目录或文件符号链接 / 其它带 FILE_ATTRIBUTE_REPARSE_POINT 的项）永不跟随：
//!   目录链接只解除链接本身（remove_dir，失败才 remove_file），日志链接只删链接；appdata 本身若是重解析点则拒绝并报错。
//! - 普通目录逐项 `symlink_metadata` 后递归，嵌套重解析点同样只解除链接。
//! - 失败不提前丢弃内存草稿/工程、不停用正常持久化；目标清单首次确认即冻结，重试只处理尚未删成的原目标，
//!   只有原始目标全部删成才置 `clear_done_quit` 并提交不可逆的清空状态。
use std::path::{Component, Path, PathBuf};
use eframe::egui::{self, Align2, FontId, Id, Pos2, Rect, Sense, Vec2};
use crate::theme as t;
use eframe::egui::accesskit::Role;
use crate::app::{OrditexApp, ModalLayer};
use crate::ui::{a11y, kit};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClearTargets { pub dirs: Vec<PathBuf>, pub files: Vec<PathBuf> }
impl ClearTargets { pub fn total(&self) -> usize { self.dirs.len() + self.files.len() } }

/// 一次失败的真实位置：`target` 是冻结清单里的原始目标，`path` 是实际出错的那一项（可能是目录里的子项）。
#[derive(Clone, Debug)]
pub struct ClearFailure {
    pub target: PathBuf,
    pub path: PathBuf,
    pub reason: String,
    pub is_dir: bool,
}

/// 冻结的清空计划。首次确认时 `frozen == pending`；每次只处理 `pending`：
/// 彻底删除的原目标从 `pending` 移除，失败的原目标保留（连同必要父根就是它自己）；不重新收集新目标。
#[derive(Clone, Debug, Default)]
pub struct ClearPlan {
    pub frozen: ClearTargets,
    pub pending: ClearTargets,
    pub failures: Vec<ClearFailure>,
    /// 该计划执行期间是否已经真的删除过内容（即使某个目录根最后没删掉）。
    pub removed_any: bool,
}
impl ClearPlan {
    pub fn pending_total(&self) -> usize { self.pending.total() }
}

/// 只认真实父目录下文件名叫 `.orditex` 的目录本身；拒绝根盘/相对裸 `.orditex`/其它名字。
pub fn is_own_metadata_dir(path: &Path) -> bool {
    if path.file_name().and_then(|s| s.to_str()) != Some(".orditex") { return false; }
    let Some(parent) = path.parent() else { return false; };
    if parent.as_os_str().is_empty() { return false; }
    let mut has_place = false;
    for c in parent.components() { match c { Component::Prefix(_) | Component::RootDir => {}, Component::Normal(_) => has_place = true, Component::CurDir | Component::ParentDir => return false } }
    has_place
}

/// 是否重解析点：Rust 的 `is_symlink()` 覆盖符号链接与 junction；再叠加 Windows 属性位，
/// 对其它 reparse（例如占位/挂载类）同样一律按「不进入目标」的链接处理。
fn metadata_is_reparse(md: &std::fs::Metadata) -> bool {
    if md.file_type().is_symlink() { return true; }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 { return true; }
    }
    false
}
fn is_reparse_path(p: &Path) -> bool { std::fs::symlink_metadata(p).map(|m| metadata_is_reparse(&m)).unwrap_or(false) }

fn push_existing_dir(out: &mut Vec<PathBuf>, p: &Path) {
    if std::fs::symlink_metadata(p).map(|m| m.is_dir() || metadata_is_reparse(&m)).unwrap_or(false) { out.push(p.to_path_buf()); }
}
/// 日志：只认 `symlink_metadata` 里的普通文件或链接本身（不跟随链接看目标是不是文件）。
fn push_existing_file(out: &mut Vec<PathBuf>, p: &Path) {
    if std::fs::symlink_metadata(p).map(|m| m.is_file() || metadata_is_reparse(&m)).unwrap_or(false) { out.push(p.to_path_buf()); }
}
/// 词法候选：绝对路径原样保留；相对路径仅拼当前目录，不做 canonicalize（不解析任何链接）。
fn raw_candidate(p: &Path) -> PathBuf {
    if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().map(|c| c.join(p)).unwrap_or_else(|_| p.to_path_buf()) }
}
/// 仅用于去重/等价比较的词法键：折叠 `.`、`..` 与分隔符，大小写不敏感；绝不解析链接、绝不用于删除。
fn lexical_key(p: &Path) -> String {
    let abs = raw_candidate(p);
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// 收集并去重已知痕迹（不存在剔除）。只收 exact `.orditex`，不扫未知工程、不删普通文稿/其它隐藏目录。
/// 返回的一律是词法候选路径本身（链接就是链接的路径），不返回解析后的目标。
pub fn collect_user_data_targets(app: &OrditexApp, appdata_override: Option<&Path>, exe_dir_override: Option<&Path>) -> ClearTargets {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let appdata = appdata_override.map(|p| p.to_path_buf()).or_else(crate::config::appdata_dir);
    if let Some(dir) = appdata.as_deref() { push_existing_dir(&mut dirs, dir); }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = app.project.as_ref() { candidates.push(p.root().join(".orditex")); }
    for r in &app.recent { if !r.path.trim().is_empty() { candidates.push(PathBuf::from(&r.path).join(".orditex")); } }
    for f in &app.recent_files { if let Some(par) = Path::new(&f.path).parent().filter(|p| !p.as_os_str().is_empty()) { candidates.push(par.join(".orditex")); } }
    for d in app.docs.iter().filter(|d| d.stitch.is_none()).chain(app.detached.iter().map(|w| &w.doc)) {
        if let Some(p) = d.path.as_ref().and_then(|p| p.parent()).filter(|p| !p.as_os_str().is_empty()) { candidates.push(p.join(".orditex")); }
    }
    if let Some(b) = app.sidebar.browse.as_ref() { candidates.push(b.join(".orditex")); }
    for m in candidates { if is_own_metadata_dir(&m) { push_existing_dir(&mut dirs, &m); } }
    let mut files: Vec<PathBuf> = Vec::new();
    let exe_parent = exe_dir_override.map(|p| p.to_path_buf()).or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())));
    let mut log_dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = exe_parent { log_dirs.push(d); }
    let explicit_logs = ["ORDITEX_IPC_LOG", "ORDITEX_DRAG_LOG", "ORDITEX_EVENT_LOG", "ORDITEX_IME_LOG", "ORDITEX_DETACH_LOG", "ORDITEX_INPUT_LOG", "ORDITEX_RESIZE_LOG", "ORDITEX_DEBUG_WIDGETS"];
    if let Ok(cwd) = std::env::current_dir() {
        if explicit_logs.iter().any(|k| std::env::var_os(k).is_some()) && !log_dirs.iter().any(|d| d == &cwd) { log_dirs.push(cwd); }
    }
    for dir in log_dirs {
        // 日志目录本身若是 junction/符号链接，不跟随进去扫描（否则删除条目路径会穿过链接落到目标目录）。
        if std::fs::symlink_metadata(&dir).map(|m| metadata_is_reparse(&m)).unwrap_or(false) { continue; }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut found = Vec::new();
            for e in rd.flatten() {
                let name = e.file_name(); let Some(name) = name.to_str() else { continue; };
                if name == "orditex-crash.log" || (name.starts_with("orditex-") && name.ends_with(".log")) { push_existing_file(&mut found, &e.path()); }
            }
            found.sort(); files.extend(found);
        }
    }
    dirs.sort_by_key(|p| std::cmp::Reverse(raw_candidate(p).components().count()));
    let mut seen = std::collections::HashSet::new(); let mut dd = Vec::new();
    for p in dirs { let k = lexical_key(&p); if seen.insert(k) { dd.push(raw_candidate(&p)); } }
    let mut seen_f = std::collections::HashSet::new(); let mut ff = Vec::new();
    for p in files { let k = lexical_key(&p); if seen_f.insert(k) { ff.push(raw_candidate(&p)); } }
    ClearTargets { dirs: dd, files: ff }
}

/// 解除一个重解析点本身：目录 junction/目录符号链接用 remove_dir（绝不递归进目标），
/// 不行（例如文件符号链接）才 remove_file。目标内容一个字节都不碰。
fn unlink_reparse_point(path: &Path) -> std::io::Result<()> {
    let dir_err = match std::fs::remove_dir(path) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => e,
    };
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(file_err) => Err(std::io::Error::new(file_err.kind(), format!("无法解除链接（remove_dir: {dir_err}; remove_file: {file_err}）"))),
    }
}

/// 不跟随链接的删除：返回 Ok 表示该路径（含子树）已不存在；Err 给出实际失败位置与原因。
/// `removed_any` 记录本次是否真的删掉了东西——即使最终根目录失败，也据此如实报告「部分已删」。
fn remove_entry_no_follow(path: &Path, removed_any: &mut bool) -> Result<(), (PathBuf, String)> {
    let md = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err((path.to_path_buf(), e.to_string())),
    };
    if metadata_is_reparse(&md) {
        return match unlink_reparse_point(path) {
            Ok(()) => { *removed_any = true; Ok(()) }
            Err(e) => Err((path.to_path_buf(), e.to_string())),
        };
    }
    if md.is_dir() {
        // 先枚举并关闭目录句柄，再删子项与目录本身；枚举失败（权限/占用）直接报该目录。
        let mut children: Vec<PathBuf> = Vec::new();
        match std::fs::read_dir(path) {
            Ok(rd) => {
                for ent in rd {
                    match ent { Ok(e) => children.push(e.path()), Err(e) => return Err((path.to_path_buf(), e.to_string())) }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err((path.to_path_buf(), e.to_string())),
        }
        children.sort();
        for child in children { remove_entry_no_follow(&child, removed_any)?; }
        return match std::fs::remove_dir(path) {
            Ok(()) => { *removed_any = true; Ok(()) }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err((path.to_path_buf(), e.to_string())),
        };
    }
    match std::fs::remove_file(path) {
        Ok(()) => { *removed_any = true; Ok(()) }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err((path.to_path_buf(), e.to_string())),
    }
}

fn failure_message(zh: bool, partial: bool, pending_total: usize, fail: &ClearFailure) -> String {
    let item = if fail.is_dir { if zh { "目录" } else { "folder" } } else if zh { "文件" } else { "file" };
    let loc = if fail.target == fail.path {
        format!("{item} {}", fail.target.display())
    } else if zh {
        format!("{item} {}（失败位置：{}）", fail.target.display(), fail.path.display())
    } else {
        format!("{item} {} (failed at: {})", fail.target.display(), fail.path.display())
    };
    if zh {
        if partial {
            format!("已删除部分用户数据，但仍有 {} 项未能完全删除（{}：{}）。程序保持运行；未保存的草稿与已打开工程仍在内存中，可正常保存或另存到其他位置。请关闭占用后重试清空，或取消。", pending_total, loc, fail.reason)
        } else {
            format!("有 {} 项未能删除（{}：{}）。未删除任何用户内容，程序保持运行，内存中的草稿与工程仍在。请关闭占用后重试清空，或取消。", pending_total, loc, fail.reason)
        }
    } else if partial {
        format!("Some user data was already deleted, but {} item(s) could not be fully removed ({}: {}). Orditex is still running; unsaved drafts and open projects are still in memory and can be saved or saved elsewhere. Close programs using them and retry clearing, or cancel.", pending_total, loc, fail.reason)
    } else {
        format!("{} item(s) could not be deleted ({}: {}). Nothing was deleted; Orditex is still running with your drafts and projects intact. Close programs using them and retry clearing, or cancel.", pending_total, loc, fail.reason)
    }
}

impl OrditexApp {
    pub fn open_clear_data_dialog(&mut self) {
        if self.clear_done_quit { return; }
        self.clear_confirm_open = true;
        // 只有没有进行中的冻结重试计划时才清空旧错误；失败后再次打开仍显示上次原因并继续同一计划。
        if self.clear_plan.is_none() { self.clear_error = None; self.clear_failed.clear(); }
    }

    /// 确认执行 / 失败后重试。首次收集后冻结目标；只有原始目标全部删成才退出并提交清空状态。
    /// 失败：保留内存草稿、拆窗、工程句柄与所有正常写盘开关；如实记录已部分删除与失败位置；仅在成功后禁止写盘并退出。
    pub fn execute_clear_user_data(&mut self) -> bool {
        if self.clear_plan.is_none() {
            let targets = collect_user_data_targets(self, None, self.clear_exe_dir_override.as_deref());
            self.clear_plan = Some(ClearPlan { frozen: targets.clone(), pending: targets, ..Default::default() });
            self.clear_error = None; self.clear_failed.clear();
        }
        let mut plan = self.clear_plan.take().expect("clear plan");
        plan.failures.clear();
        let zh = self.lang == crate::i18n::Lang::Zh;
        let appdata_key = crate::config::appdata_dir().map(|p| lexical_key(&p));
        let mut remaining_dirs: Vec<PathBuf> = Vec::new();
        let mut remaining_files: Vec<PathBuf> = Vec::new();
        let mut deleted_now = false;
        for d in std::mem::take(&mut plan.pending.dirs) {
            let is_appdata = appdata_key.as_deref() == Some(lexical_key(&d).as_str());
            let mut removed = false;
            // appdata 本身是重解析点：拒绝删除并报错（连链接都不解除、绝不跟随）；.orditex 等目录链接只解除链接。
            let outcome: Result<(), (PathBuf, String)> = if is_appdata && is_reparse_path(&d) {
                Err((d.clone(), if zh { "appdata 本身是重解析点（junction/符号链接），拒绝删除，未跟随链接".to_string() } else { "appdata itself is a reparse point (junction/symlink); refusing to delete it and not following it".to_string() }))
            } else {
                remove_entry_no_follow(&d, &mut removed)
            };
            if removed { deleted_now = true; }
            match outcome {
                Ok(()) => {}
                Err((fail_path, reason)) => {
                    plan.failures.push(ClearFailure { target: d.clone(), path: fail_path, reason, is_dir: true });
                    remaining_dirs.push(d);
                }
            }
        }
        for f in std::mem::take(&mut plan.pending.files) {
            let mut removed = false;
            match remove_entry_no_follow(&f, &mut removed) {
                Ok(()) => {}
                Err((fail_path, reason)) => {
                    if removed { deleted_now = true; }
                    plan.failures.push(ClearFailure { target: f.clone(), path: fail_path, reason, is_dir: false });
                    remaining_files.push(f);
                }
            }
            if removed { deleted_now = true; }
        }
        plan.pending = ClearTargets { dirs: remaining_dirs, files: remaining_files };
        if deleted_now { plan.removed_any = true; }
        // 成功判定：冻结清单中的每个原目标都已彻底移除（pending 只减不增，空 == 全部覆盖）。
        if plan.pending.total() == 0 {
            self.clear_plan = None;
            self.clear_error = None; self.clear_failed.clear(); self.clear_partial = false;
            self.clear_done_quit = true; self.clear_confirm_open = false;
            // 只有此刻才提交不可逆的清空状态：丢文档/工程句柄并禁止一切再写盘。
            self.docs.clear(); self.detached.clear(); self.project = None; self.trash_entries = None;
            self.persist_to_disk = false; self.hot_exit = false; self.clear_writes_disabled = true; self.config.autosave_secs = 0;
            self.close_confirm = None; self.pending_intent = None;
            // 清后仍给无头/失败重试留一个内存空白稿（不落盘）；生产成功后 update 立即 exit(0)。
            self.active = 0; self.docs.push(crate::app::Document::untitled(self.lang));
            return true;
        }
        // 失败：不丢内存状态、不停用持久化；如实标出部分删除并保留原失败目标供重试。
        let partial = self.clear_partial || deleted_now || plan.removed_any;
        self.clear_partial = partial;
        self.clear_failed = plan.pending.dirs.iter().chain(plan.pending.files.iter()).cloned().collect();
        let pending_total = plan.pending.total();
        self.clear_error = Some(plan.failures.first().map(|f| failure_message(zh, partial, pending_total, f)).unwrap_or_else(|| failure_message(zh, partial, pending_total, &ClearFailure { target: plan.pending.dirs.first().or_else(|| plan.pending.files.first()).cloned().unwrap_or_default(), path: PathBuf::new(), reason: String::new(), is_dir: !plan.pending.dirs.is_empty() })));
        self.clear_done_quit = false;
        self.clear_confirm_open = true;
        self.clear_plan = Some(plan);
        false
    }
}

/// 用户明确取消（取消按钮 / × / Esc，且不在 IME 组合中）：释放重试计划、结束对话框；
/// 内存草稿/工程原样保留、正常持久化从未被停用。若已经部分删除，保留可见警告并允许保存/另存到其他位置。
pub fn close_without_clearing(app: &mut OrditexApp) {
    let zh = app.lang == crate::i18n::Lang::Zh;
    let had_work = app.clear_plan.is_some() || app.clear_error.is_some() || !app.clear_failed.is_empty();
    app.clear_plan = None;
    app.clear_error = None; app.clear_failed.clear();
    app.clear_confirm_open = false;
    app.clear_done_quit = false;
    if app.clear_partial {
        app.last_error = Some(if zh { "已取消清空：部分用户数据已被删除，但清空未完成。程序保持运行；未保存的草稿与已打开工程仍在内存中，可继续编辑、正常保存或另存到其他位置。剩余项目之后可从 Orditex 菜单再次清空。" } else { "Clear cancelled: some user data was already deleted and clearing is incomplete. Orditex is still running; unsaved drafts and open projects are still in memory and can be edited, saved, or saved elsewhere. You can retry clearing the remaining items from the Orditex menu later." }.into());
    } else if had_work {
        app.last_error = Some(if zh { "已取消清空：未删除任何用户内容。未保存的草稿与已打开工程仍在，可继续编辑并正常保存。" } else { "Clear cancelled: nothing was deleted. Your unsaved drafts and open projects are still here and can be edited and saved normally." }.into());
    }
}

#[derive(Clone, Debug)]
pub struct ClearHits { pub panel: Rect, pub cancel: Rect, pub confirm: Rect, pub close: Rect }
impl Default for ClearHits { fn default() -> Self { Self { panel: Rect::NOTHING, cancel: Rect::NOTHING, confirm: Rect::NOTHING, close: Rect::NOTHING } } }
pub fn hits(ctx: &egui::Context) -> Option<ClearHits> { ctx.data(|d| d.get_temp::<ClearHits>(Id::new("orditex_clear_data_hits"))) }

const PANEL_W: f32 = 560.0;
const PANEL_H: f32 = 408.0;

pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.clear_confirm_open {
        crate::ui::motion::reset_enter(ctx, Id::new("orditex_clear_data_enter"));
        ctx.data_mut(|d| d.remove::<ClearHits>(Id::new("orditex_clear_data_hits")));
        return;
    }
    app.replay_keys_for(ModalLayer::ClearData, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let title = if zh { "清空用户数据？" } else { "Clear user data?" };
    let body: [&str; 3] = if zh {
        ["将清空 Orditex 的设置、最近记录、界面缓存和应用数据，并删除已知工程与文稿旁的 .orditex 数据目录。",
         "其中的会话草稿、版本历史、归档和回收站内容会一并永久删除。你保存的原始 .md / .txt / .docx 等文稿文件不会删除。",
         "仅清理当前工程、最近记录及已打开文稿旁的已知位置，不扫描全盘。完成后程序退出，再删除 orditex.exe 与 orditex-cli.exe 即可移除程序。"]
    } else {
        ["Orditex settings, recent entries, UI cache and application data will be erased, together with the .orditex data folders beside known projects and documents.",
         "Session drafts, version history, archives and trash inside them will be permanently deleted. Your original .md / .txt / .docx documents will NOT be deleted.",
         "Only known locations (current project, recent entries and opened documents) are cleaned; the disk is not scanned. Orditex will quit afterwards. Delete orditex.exe and orditex-cli.exe to remove the programs."]
    };
    let cancel_label = if zh { "取消" } else { "Cancel" };
    let confirm_label = if zh { "清空并退出" } else { "Clear and quit" };
    let close_name = if zh { "关闭清空用户数据对话框" } else { "Close clear user data dialog" };
    let screen = ctx.screen_rect();
    let pos = Pos2::new((screen.center().x - PANEL_W * 0.5).max(screen.left() + 8.0), (screen.center().y - PANEL_H * 0.5).max(screen.top() + 8.0));
    let panel = Rect::from_min_size(pos, Vec2::new(PANEL_W.min(screen.width() - 16.0), PANEL_H.min(screen.height() - 16.0)));
    let alpha = crate::ui::motion::enter(ctx, Id::new("orditex_clear_data_enter"), true, crate::ui::motion::QUICK);
    egui::Area::new(Id::new("orditex_clear_data_scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        ui.set_opacity(alpha); let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click()); ui.painter().rect_filled(r, 0.0, crate::theme::scrim());
    });
    let mut h = ClearHits { panel, ..Default::default() };
    let mut do_cancel = false; let mut do_confirm = false;
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("orditex_clear_data_painter")));
    egui::Area::new(Id::new("orditex_clear_data_dialog")).order(egui::Order::Tooltip).fixed_pos(panel.min).show(ctx, |ui| {
        ui.set_opacity(alpha); ui.set_min_size(panel.size()); let _ = ui.allocate_rect(panel, Sense::click());
        p.rect_filled(panel.translate(Vec2::new(0.0, 2.0)).expand(1.0), egui::Rounding::same(t::RADIUS_CARD + 1.0), t::shadow());
        p.rect_filled(panel, egui::Rounding::same(t::RADIUS_CARD), t::paper());
        p.rect_stroke(panel, egui::Rounding::same(t::RADIUS_CARD), egui::Stroke::new(1.0_f32, t::line()));
        a11y::region(ui, panel, Id::new("orditex_clear_data_region"), Role::Dialog, title);
        let left = panel.left() + 24.0; let right = panel.right() - 24.0; let wrap = right - left;
        p.text(Pos2::new(left, panel.top() + 24.0), Align2::LEFT_TOP, title, FontId::new(18.0, egui::FontFamily::Proportional), t::ink());
        let cr = Rect::from_center_size(Pos2::new(right - 8.0, panel.top() + 32.0), Vec2::splat(26.0)); h.close = cr;
        let cresp = a11y::interact_with(ui, cr, Id::new("orditex_clear_close"), Sense::click(), Role::Button, close_name, |_| {});
        if cresp.hovered() || cresp.has_focus() { p.rect_filled(cr, egui::Rounding::same(t::RADIUS_SMALL), t::surface_2()); }
        if cresp.has_focus() { kit::focus_bar(&p, cr); }
        kit::paint_close_x(&p, cr.center(), 4.2, egui::Stroke::new(1.4_f32, if cresp.hovered() || cresp.has_focus() { t::ink() } else { t::ink_dim() }));
        if cresp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
        if kit::activated(ui, &cresp) { do_cancel = true; }
        let mut y = panel.top() + 68.0;
        for text in body {
            let g = p.layout(text.to_string(), FontId::new(13.2, egui::FontFamily::Proportional), t::ink(), wrap);
            let hgt = g.size().y; p.galley(Pos2::new(left, y), g, t::ink()); y += hgt + 10.0;
        }
        let retrying = app.clear_plan.is_some();
        let targets = if let Some(plan) = &app.clear_plan { plan.pending.clone() } else { collect_user_data_targets(app, None, app.clear_exe_dir_override.as_deref()) };
        let count = if retrying {
            if zh { format!("待重试：仍有 {} 个数据目录、{} 个诊断日志未清理。", targets.dirs.len(), targets.files.len()) } else { format!("Retry pending: {} data folder(s) and {} diagnostic log(s) still to remove.", targets.dirs.len(), targets.files.len()) }
        } else if zh { format!("将清理 {} 个数据目录、{} 个诊断日志。", targets.dirs.len(), targets.files.len()) } else { format!("{} data folder(s) and {} diagnostic log(s) will be removed.", targets.dirs.len(), targets.files.len()) };
        p.text(Pos2::new(left, y + 2.0), Align2::LEFT_TOP, count, FontId::new(11.5, egui::FontFamily::Proportional), t::ink_dim());
        if let Some(err) = app.clear_error.as_deref() {
            let g = p.layout(err.to_string(), FontId::new(12.5, egui::FontFamily::Proportional), t::danger(), wrap);
            p.galley(Pos2::new(left, y + 24.0), g, t::danger());
        }
        let bw = 32.0_f32;
        let confirm_w = (p.layout_no_wrap(confirm_label.to_string(), FontId::new(13.0, egui::FontFamily::Proportional), t::paper()).size().x + 34.0).max(130.0);
        let cancel_w = (p.layout_no_wrap(cancel_label.to_string(), FontId::new(13.0, egui::FontFamily::Proportional), t::ink()).size().x + 30.0).max(76.0);
        let by = panel.bottom() - 24.0 - bw;
        let confirm_rect = Rect::from_min_size(Pos2::new(right - confirm_w, by), Vec2::new(confirm_w, bw));
        let cancel_rect = Rect::from_min_size(Pos2::new(confirm_rect.left() - 10.0 - cancel_w, by), Vec2::new(cancel_w, bw));
        h.confirm = confirm_rect; h.cancel = cancel_rect;
        let r = kit::button(ui, cancel_rect, kit::Button { id: Id::new("orditex_clear_cancel"), label: cancel_label, kind: kit::ButtonKind::Secondary, on: t::paper(), enabled: true, busy: None, a11y: cancel_label, font: FontId::new(13.0, egui::FontFamily::Proportional) });
        if kit::activated(ui, &r) { do_cancel = true; }
        let font = FontId::new(13.0, egui::FontFamily::Proportional);
        let rr = a11y::interact_with(ui, confirm_rect, Id::new("orditex_clear_confirm"), Sense::click(), Role::Button, confirm_label, |_| {});
        let state = kit::state_of(&rr, false);
        let base = t::danger();
        let fill = match state { kit::State::Hover => t::mix(base, t::ink(), 0.12), kit::State::Pressed => t::mix(base, t::ink(), 0.22), kit::State::Focus => t::mix(base, t::paper(), 0.08), _ => base };
        if state == kit::State::Focus { p.rect_filled(confirm_rect.expand(2.0), egui::Rounding::same(t::RADIUS_SMALL + 2.0), t::accent_wash()); }
        p.rect_filled(confirm_rect, egui::Rounding::same(t::RADIUS_SMALL), fill);
        let g = p.layout_no_wrap(confirm_label.to_string(), font, t::paper());
        p.galley(Pos2::new(confirm_rect.center().x - g.size().x * 0.5, confirm_rect.center().y - g.size().y * 0.5), g, t::paper());
        if rr.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
        if kit::activated(ui, &rr) { do_confirm = true; }
    });
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() && app.ime_preedit_egui.is_empty() && !app.ime_active_egui;
    if do_cancel || esc { close_without_clearing(app); ctx.data_mut(|d| d.insert_temp(Id::new("orditex_clear_data_hits"), ClearHits::default())); return; }
    if do_confirm { let _ = app.execute_clear_user_data(); }
    ctx.data_mut(|d| d.insert_temp(Id::new("orditex_clear_data_hits"), h));
}
