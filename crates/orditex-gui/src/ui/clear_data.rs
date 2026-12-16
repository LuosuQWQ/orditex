//! 危险动作：清空当前用户 Orditex 痕迹并退出。仅 appdata、已知工程/文稿旁 exact `.orditex`、程序诊断日志。
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use eframe::egui::{self, Align2, FontId, Id, Pos2, Rect, Sense, Vec2};
use crate::theme as t;
use eframe::egui::accesskit::Role;
use orditex_core::TextBuffer;
use crate::app::{OrditexApp, ModalLayer};
use crate::ui::{a11y, kit};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClearTargets { pub dirs: Vec<PathBuf>, pub files: Vec<PathBuf> }
impl ClearTargets { pub fn total(&self) -> usize { self.dirs.len() + self.files.len() } }

/// 只认真实父目录下文件名叫 `.orditex` 的目录本身；拒绝根盘/相对裸 `.orditex`/其它名字。
pub fn is_own_metadata_dir(path: &Path) -> bool {
    if path.file_name().and_then(|s| s.to_str()) != Some(".orditex") { return false; }
    let Some(parent) = path.parent() else { return false; };
    if parent.as_os_str().is_empty() { return false; }
    let mut has_place = false;
    for c in parent.components() { match c { Component::Prefix(_) | Component::RootDir => {}, Component::Normal(_) => has_place = true, Component::CurDir | Component::ParentDir => return false } }
    has_place
}
fn push_existing_dir(out: &mut Vec<PathBuf>, p: &Path) {
    if std::fs::symlink_metadata(p).map(|m| m.is_dir() || m.file_type().is_symlink()).unwrap_or(false) { out.push(p.to_path_buf()); }
}
fn push_existing_file(out: &mut Vec<PathBuf>, p: &Path) {
    if std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false) { out.push(p.to_path_buf()); }
}

/// 收集并去重已知痕迹（不存在剔除）。只收 exact `.orditex`，不扫未知工程、不删普通文稿/其它隐藏目录。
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
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut found = Vec::new();
            for e in rd.flatten() {
                let name = e.file_name(); let Some(name) = name.to_str() else { continue; };
                if name == "orditex-crash.log" || (name.starts_with("orditex-") && name.ends_with(".log")) { push_existing_file(&mut found, &e.path()); }
            }
            found.sort(); files.extend(found);
        }
    }
    let key = |p: &Path| -> String { let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()); c.to_string_lossy().replace('/', "\\").to_lowercase() };
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    let mut seen = std::collections::HashSet::new(); let mut dd = Vec::new();
    for p in dirs { let k = key(&p); if seen.insert(k) { dd.push(std::fs::canonicalize(&p).unwrap_or(p)); } }
    let mut seen_f = std::collections::HashSet::new(); let mut ff = Vec::new();
    for p in files { let k = key(&p); if seen_f.insert(k) { ff.push(std::fs::canonicalize(&p).unwrap_or(p)); } }
    ClearTargets { dirs: dd, files: ff }
}
fn remove_retry(path: &Path, dir: bool) -> std::io::Result<()> {
    let mut last = Ok(());
    for attempt in 0..3 {
        let r = if dir { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        match r { Ok(()) => return Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()), Err(e) => { last = Err(e); if attempt < 2 { std::thread::sleep(Duration::from_millis(40)); } } }
    }
    last
}

impl OrditexApp {
    pub fn open_clear_data_dialog(&mut self) {
        if self.clear_done_quit { return; }
        self.clear_confirm_open = true;
        if !self.clear_partial { self.clear_error = None; self.clear_failed.clear(); }
    }
    /// 确认执行：先丢文档/工程句柄+禁止一切再写盘，再删目标。成功置 clear_done_quit；失败保留/记录未删项可重试，不设退出标记。
    pub fn execute_clear_user_data(&mut self) -> bool {
        let targets = collect_user_data_targets(self, None, self.clear_exe_dir_override.as_deref());
        // 释放可能占用 .orditex 的缓冲/工程句柄，再禁止退出前写回；不创建备份/回执/日志。
        self.docs.clear(); self.detached.clear(); self.project = None; self.trash_entries = None;
        self.persist_to_disk = false; self.hot_exit = false; self.clear_writes_disabled = true; self.config.autosave_secs = 0;
        self.close_confirm = None; self.pending_intent = None;
        let mut removed = 0usize; let mut failed: Vec<PathBuf> = Vec::new();
        for d in &targets.dirs { match remove_retry(d, true) { Ok(()) => removed += 1, Err(_) if std::fs::symlink_metadata(d).is_err() => removed += 1, Err(_) => failed.push(d.clone()) } }
        for f in &targets.files { match remove_retry(f, false) { Ok(()) => removed += 1, Err(_) if std::fs::metadata(f).is_err() => removed += 1, Err(_) => failed.push(f.clone()) } }
        // 清后仍给无头/失败重试留一个内存空白稿（不落盘）；生产成功后 update 立即 exit(0)。
        self.active = 0; self.docs.push(crate::app::Document::untitled(self.lang));
        if failed.is_empty() {
            self.clear_error = None; self.clear_failed.clear(); self.clear_done_quit = true; self.clear_confirm_open = false; true
        } else {
            if removed > 0 { self.clear_partial = true; }
            let zh = self.lang == crate::i18n::Lang::Zh; let first = failed[0].display();
            self.clear_error = Some(if zh { format!("有 {} 项未能删除（例如 {}）。已停止退出，可重试；请先关闭占用这些文件的程序。", failed.len(), first) } else { format!("{} item(s) could not be deleted (e.g. {}). Quit was stopped; close programs using them and retry.", failed.len(), first) });
            self.clear_failed = failed; self.clear_done_quit = false; false
        }
    }
}

pub fn close_without_clearing(app: &mut OrditexApp) {
    let zh = app.lang == crate::i18n::Lang::Zh;
    if app.clear_partial {
        app.last_error = Some(if zh { "已部分清除用户数据；仍有项目未能删除。程序保持运行，你可以从 Orditex 菜单重试。" } else { "Some user data was already cleared, but some items remain. The app is still running; retry from the Orditex menu." }.into());
        app.clear_error = None; app.clear_failed.clear();
    } else { app.clear_error = None; app.clear_failed.clear(); }
    app.clear_confirm_open = false;
}

#[derive(Clone, Debug)]
pub struct ClearHits { pub panel: Rect, pub cancel: Rect, pub confirm: Rect, pub close: Rect }
impl Default for ClearHits { fn default() -> Self { Self { panel: Rect::NOTHING, cancel: Rect::NOTHING, confirm: Rect::NOTHING, close: Rect::NOTHING } } }
pub fn hits(ctx: &egui::Context) -> Option<ClearHits> { ctx.data(|d| d.get_temp::<ClearHits>(Id::new("orditex_clear_data_hits"))) }

const PANEL_W: f32 = 560.0;
const PANEL_H: f32 = 372.0;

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
        let targets = collect_user_data_targets(app, None, app.clear_exe_dir_override.as_deref());
        let count = if zh { format!("将清理 {} 个数据目录、{} 个诊断日志。", targets.dirs.len(), targets.files.len()) } else { format!("{} data folder(s) and {} diagnostic log(s) will be removed.", targets.dirs.len(), targets.files.len()) };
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
