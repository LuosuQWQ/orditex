//! Per-file snapshot timeline backed by the content-addressed [`HistoryStore`].
//!
//! Window: a fixed, non-draggable modal clamped to the app window. Two columns only:
//! left = project documents, right = snapshots of the selected file (newest first).
//! No "major version" concept: every entry is a real snapshot of one file, stored as
//! content-addressed chunks (unchanged chunks are shared automatically).
//!
//! Single click a snapshot expands its change details inline (only changed blocks; gaps between
//! non-contiguous blocks are labelled; long output is truncated with `…`). Double click opens a
//! modal listing every changed block with gap separators. Diffs are computed on the fly against
//! the previous snapshot of the same file; no diff patches are persisted.
use crate::app::{ModalLayer, OrditexApp};
use crate::theme;
use crate::ui::kit::{self, ButtonKind};
use eframe::egui::{self, Align, Color32, FontFamily, FontId, Layout, Rect, RichText, Vec2};
use orditex_core::TextBuffer;
use orditex_store::timeline::{HistoryStore, VersionMeta};

#[derive(Default, Clone)]
struct State {
    /// File selected in the left column (project-relative path).
    file: Option<String>,
    /// Snapshot selected in the right column (also used by restore/delete buttons).
    selected: Option<String>,
    /// Snapshot whose inline change details are expanded (single click).
    expanded: Option<String>,
    /// Snapshot whose full revision modal is open (double click).
    detail: Option<String>,
    pending_restore: Option<String>,
    pending_overwrite: Option<String>,
    pending_delete: Option<String>,
    status: Option<(String, bool)>,
    /// Search query: file name, folder, snapshot time or changed content.
    query: String,
    search_cache: Option<SearchCache>,
    /// Inline diff baseline: false = previous snapshot, true = current draft (including unsaved edits).
    compare_current: bool,
}
fn state(ctx: &egui::Context) -> State {
    ctx.data(|d| d.get_temp::<State>(egui::Id::new("orditex_timeline_ui_v3")).unwrap_or_default())
}
fn set_state(ctx: &egui::Context, s: State) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("orditex_timeline_ui_v3"), s));
}

fn ui_text(zh: bool, cn: &'static str, en: &'static str) -> &'static str {
    if zh { cn } else { en }
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm), shown in UTC+8.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
pub fn format_time(ms: u64) -> String {
    let secs = (ms / 1000 + 8 * 3600) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", s / 3600, (s % 3600) / 60)
}
fn format_bytes(n: u64) -> String {
    if n >= 1_048_576 { format!("{:.1} MB", n as f64 / 1_048_576.0) }
    else if n >= 1024 { format!("{:.1} KB", n as f64 / 1024.0) }
    else { format!("{n} B") }
}

fn rel_under(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    path.strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/"))
}

/// Current text of a project file as seen by the user: the open tab's buffer (including unsaved
/// edits) when a matching document is open in main or detached windows, otherwise the decoded disk
/// contents. Returns None if no tab matches and the file cannot be read.
pub fn current_draft_text_for(app: &OrditexApp, root: &std::path::Path, rel: &str) -> Option<String> {
    let rel_norm = rel.replace('\\', "/");
    for d in app.docs.iter().chain(app.detached.iter().map(|w| &w.doc)) {
        let Some(p) = d.path.as_deref() else { continue };
        if rel_under(root, p).as_deref() == Some(rel_norm.as_str()) {
            return Some(d.buffer.slice(0..d.buffer.len_bytes()).to_string());
        }
    }
    let bytes = std::fs::read(root.join(&rel_norm)).ok()?;
    Some(orditex_store::encoding::decode(&bytes).text)
}

fn current_draft_is_dirty(app: &OrditexApp, root: &std::path::Path, rel: &str) -> bool {
    let rel_norm = rel.replace('\\', "/");
    app.docs.iter().chain(app.detached.iter().map(|w| &w.doc)).any(|d| {
        d.path.as_deref().and_then(|p| rel_under(root, p)).as_deref() == Some(rel_norm.as_str()) && d.dirty
    })
}
fn managed_text(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".txt")
}

/// Snapshot kind label. Legacy `major` flag is intentionally ignored: no major versions in the new model.
fn version_title(e: &VersionMeta, zh: bool) -> String {
    if e.manual {
        match e.label.as_deref() {
            Some(l) if l == orditex_store::timeline::SAFETY_LABEL => {
                ui_text(zh, "恢复前保护点", "Pre-restore safety").to_string()
            }
            Some(l) if !l.is_empty() && l != "手动" && l != "Manual" && l != "manual" => {
                format!("{} · {l}", ui_text(zh, "手动快照", "Manual"))
            }
            _ => ui_text(zh, "手动快照", "Manual snapshot").to_string(),
        }
    } else {
        ui_text(zh, "自动快照", "Auto snapshot").to_string()
    }
}
fn stats_line(e: &VersionMeta, zh: bool) -> String {
    if e.bytes_added == 0 && e.bytes_removed == 0 {
        ui_text(zh, "内容未变化", "No content changes").to_string()
    } else if zh {
        format!("+{} / -{} 字节", e.bytes_added, e.bytes_removed)
    } else {
        format!("+{} / -{} bytes", e.bytes_added, e.bytes_removed)
    }
}

fn truncated_label(painter: &egui::Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(16.0));
    painter.layout_job(job)
}

/// kit 按钮：调用方给定唯一 key，自动按文案宽度分配。返回 true = 点击/键盘激活。
fn kit_btn(ui: &mut egui::Ui, key: &str, label: &str, kind: ButtonKind, enabled: bool) -> bool {
    let font = FontId::proportional(12.5);
    let w = (ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x + 30.0).max(72.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), egui::Sense::hover());
    let resp = kit::button(ui, rect, kit::Button {
        id: egui::Id::new(("orditex_timeline_button", key)),
        label,
        kind,
        on: theme::surface(),
        enabled,
        busy: None,
        a11y: label,
        font,
    });
    kit::activated(ui, &resp)
}

/// Small two-state capsule used for the inline-diff baseline switch (previous version vs current draft).
/// Width is measured with the same font kit::capsule actually paints with, so text never overhangs the hit rect.
fn compare_capsule_width(ui: &egui::Ui, label: &str) -> f32 {
    let font = FontId::new(kit::CAPSULE_FONT_PX, FontFamily::Proportional);
    let tw = ui.painter().layout_no_wrap(label.to_string(), font, theme::ink()).size().x;
    (tw + kit::CAPSULE_DOT + kit::CAPSULE_DOT_GAP + 22.0).max(72.0)
}

fn compare_capsule(ui: &mut egui::Ui, rect: Rect, label: &str, selected: bool, key: u8) -> bool {
    let resp = kit::capsule(
        ui,
        rect,
        egui::Id::new(("tl_compare_cap", key)),
        label,
        selected,
        theme::surface(),
        true,
        eframe::egui::accesskit::Role::RadioButton,
        label,
    );
    kit::activated(ui, &resp)
}

fn close_x(ui: &mut egui::Ui, on: Color32, zh: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::hover());
    let resp = kit::icon_button(
        ui,
        rect,
        egui::Id::new("orditex_timeline_close_x"),
        "×",
        FontId::new(17.0, FontFamily::Proportional),
        on,
        true,
        ui_text(zh, "关闭版本历史", "Close version history"),
    );
    kit::activated(ui, &resp)
}

// ============================================================ diff blocks

#[derive(Clone, Debug)]
struct DiffLine {
    kind: crate::ui::history::DiffKind,
    text: String,
    old_line: usize,
    new_line: usize,
}

#[derive(Clone, Debug)]
struct DiffBlock {
    /// Unchanged lines between the previous changed block and this one.
    gap_before: usize,
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
    old_count: usize,
    new_count: usize,
    context_before: Vec<DiffLine>,
    rows: Vec<DiffLine>,
    context_after: Vec<DiffLine>,
}
#[derive(Clone, Debug, Default)]
struct DiffSummary {
    blocks: Vec<DiffBlock>,
    added: usize,
    removed: usize,
}

/// Convert a line diff into changed blocks with old/new line ranges and up to two context lines
/// before/after each block. Equal lines are never part of `rows`; they only survive as context or
/// as the gap count between blocks.
fn build_blocks(old: &str, new: &str) -> DiffSummary {
    use crate::ui::history::DiffKind;
    let mut raw = crate::ui::history::line_diff(old, new);
    if old.is_empty() {
        // line_diff("", text) models the empty side as one empty line; for the first snapshot it must not count as a removal.
        raw.retain(|r| !(matches!(r.kind, DiffKind::Del | DiffKind::Add) && r.text.is_empty()));
    }
    // Attach 1-based old/new line numbers to every diff row.
    let mut rows: Vec<DiffLine> = Vec::with_capacity(raw.len());
    let (mut old_no, mut new_no) = (1usize, 1usize);
    for r in raw {
        rows.push(DiffLine { kind: r.kind, text: r.text, old_line: old_no, new_line: new_no });
        match r.kind {
            DiffKind::Same => { old_no += 1; new_no += 1; }
            DiffKind::Del => { old_no += 1; }
            DiffKind::Add => { new_no += 1; }
        }
    }
    let mut out = DiffSummary::default();
    let mut i = 0usize;
    let mut last_end = 0usize;
    while i < rows.len() {
        if matches!(rows[i].kind, DiffKind::Same) { i += 1; continue; }
        let start = i;
        while i < rows.len() && !matches!(rows[i].kind, DiffKind::Same) { i += 1; }
        let end = i;
        // Context only shows lines that actually have content: blank or whitespace-only lines are skipped.
        let context_before: Vec<DiffLine> = rows[last_end..start].iter().rev().filter(|r| matches!(r.kind, DiffKind::Same) && !r.text.trim().is_empty()).take(2).cloned().collect::<Vec<_>>().into_iter().rev().collect();
        let context_after: Vec<DiffLine> = rows[end..].iter().take_while(|r| matches!(r.kind, DiffKind::Same)).filter(|r| !r.text.trim().is_empty()).take(2).cloned().collect();
        let block_rows: Vec<DiffLine> = rows[start..end].to_vec();
        let (mut old_min, mut old_max, mut new_min, mut new_max) = (usize::MAX, 0usize, usize::MAX, 0usize);
        let (mut old_count, mut new_count) = (0usize, 0usize);
        for r in &block_rows {
            // Only removed rows belong to the old range and only added rows to the new range:
            // an added row still carries the old-side cursor, which must not widen the old range.
            match r.kind {
                DiffKind::Del => {
                    old_min = old_min.min(r.old_line);
                    old_max = old_max.max(r.old_line);
                    old_count += 1;
                    out.removed += 1;
                }
                DiffKind::Add => {
                    new_min = new_min.min(r.new_line);
                    new_max = new_max.max(r.new_line);
                    new_count += 1;
                    out.added += 1;
                }
                DiffKind::Same => {}
            }
        }
        out.blocks.push(DiffBlock {
            gap_before: start - last_end,
            old_start: old_min,
            old_end: old_max,
            new_start: new_min,
            new_end: new_max,
            old_count,
            new_count,
            context_before,
            rows: block_rows,
            context_after,
        });
        last_end = end;
    }
    out
}

fn snapshot_text(store: &HistoryStore, id: &str, rel: &str) -> Result<String, String> {
    match store.read_doc(id, rel) {
        Ok(Some(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Ok(None) => Err(format!("快照 #{id} 不含此文件")),
        Err(e) => Err(format!("读取快照失败：{e}")),
    }
}

/// Diff of snapshot `idx` (index into ascending `snaps`) against the previous snapshot of the same
/// file. The first snapshot is compared against empty content (all lines shown as added).
fn diff_for(store: &HistoryStore, snaps: &[VersionMeta], idx: usize, rel: &str) -> Result<DiffSummary, String> {
    let new = snapshot_text(store, &snaps[idx].id, rel)?;
    let old = if idx > 0 { snapshot_text(store, &snaps[idx - 1].id, rel).unwrap_or_default() } else { String::new() };
    Ok(build_blocks(&old, &new))
}

fn gap_label(zh: bool, gap: usize) -> String {
    if zh { format!("⋯ 未改动 {gap} 行 ⋯") } else { format!("⋯ {gap} unchanged line(s) ⋯") }
}

fn range_label(a: usize, b: usize) -> String {
    if a == b { format!("{a}") } else { format!("{a}–{b}") }
}

fn block_header(zh: bool, n: usize, b: &DiffBlock, old_label: &str, new_label: &str) -> String {
    if zh {
        if b.old_count == 0 {
            format!("块 {n} · {new_label}第 {} 行新增", range_label(b.new_start, b.new_end))
        } else if b.new_count == 0 {
            format!("块 {n} · {old_label}第 {} 行删除", range_label(b.old_start, b.old_end))
        } else {
            format!("块 {n} · {old_label}第 {} 行 → {new_label}第 {} 行", range_label(b.old_start, b.old_end), range_label(b.new_start, b.new_end))
        }
    } else if b.old_count == 0 {
        format!("Block {n} · added at {new_label} line {}", range_label(b.new_start, b.new_end))
    } else if b.new_count == 0 {
        format!("Block {n} · deleted from {old_label} line {}", range_label(b.old_start, b.old_end))
    } else {
        format!("Block {n} · {old_label} line {} → {new_label} line {}", range_label(b.old_start, b.old_end), range_label(b.new_start, b.new_end))
    }
}

fn compare_labels(zh: bool, compare_current: bool) -> (&'static str, &'static str) {
    match (zh, compare_current) {
        (true, false) => ("原", "本版"),
        (true, true) => ("版本", "当前稿"),
        (false, false) => ("old", "this version"),
        (false, true) => ("ver.", "draft"),
    }
}

/// Render one diff row with `old new │` line-number gutter and +/-/space prefix.
fn paint_diff_line(ui: &mut egui::Ui, row: &DiffLine, width: f32, font_size: f32) {
    use crate::ui::history::DiffKind;
    let surface = theme::surface();
    let (gutter, fg, bg) = match row.kind {
        DiffKind::Same => (format!("  {:>4} {:>4} │ ", row.old_line, row.new_line), theme::ink_faint(), Color32::TRANSPARENT),
        DiffKind::Del => (format!("- {:>4}      │ ", row.old_line), theme::danger(), theme::mix(surface, theme::danger(), 0.11)),
        DiffKind::Add => (format!("+      {:>4} │ ", row.new_line), theme::syn_string(), theme::mix(surface, theme::syn_string(), 0.13)),
    };
    let line = format!("{gutter}{}", row.text.replace('\t', "    "));
    let font = FontId::proportional(font_size);
    let g = truncated_label(ui.painter(), &line, font, fg, (width - 10.0).max(60.0));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, font_size + 7.0), egui::Sense::hover());
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, egui::Rounding::same(2.0), bg);
    }
    ui.painter().galley(egui::pos2(rect.left() + 5.0, rect.center().y - g.size().y * 0.5), g, fg);
}
// ============================================================ app actions

impl OrditexApp {
    /// Open the unified version history panel; legacy snapshots are migrated into the unified history store.
    pub fn open_version_history(&mut self) {
        self.history_open = false;
        if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
            let _ = orditex_store::SnapshotStore::new(&root).migrate_legacy();
            self.timeline_open = true;
        } else {
            self.last_error = Some(if self.lang == crate::i18n::Lang::Zh {
                "版本历史在工程中可用，请先打开工程。".into()
            } else {
                "Version history is available in a project. Open a project first.".into()
            });
        }
    }

    pub fn close_version_history(&mut self) {
        self.timeline_open = false;
        self.history_open = false;
    }

    pub fn toggle_version_history(&mut self) {
        if self.timeline_open || self.history_open {
            self.close_version_history();
        } else {
            self.open_version_history();
        }
    }

    /// 为指定工程文件建立一个手动快照。如果它是当前打开的活动文档，使用内存里的正文
    /// （因此包含尚未保存的修改）；否则读取磁盘上的文件。只影响这一篇文档。
    pub fn timeline_create_file_snapshot(&mut self, root: &std::path::Path, rel: &str) -> (String, bool, Option<String>) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let rel = rel.replace('\\', "/");
        if !managed_text(&rel) {
            return (ui_text(zh, "仅支持 Markdown / 纯文本。", "Markdown/plain text only.").into(), true, None);
        }
        let bytes: Vec<u8> = match self.doc().path.as_deref() {
            Some(p) if rel_under(root, p).as_deref() == Some(rel.as_str()) => {
                let d = self.doc();
                d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec()
            }
            _ => match std::fs::read(root.join(&rel)) {
                Ok(b) => b,
                Err(e) => return (format!("{}: {e}", ui_text(zh, "读取失败", "Read failed")), true, None),
            },
        };
        let label = if zh { "手动" } else { "Manual" };
        let history = HistoryStore::new(root);
        match history.create_file_snapshot(&rel, &bytes, true, Some(label.into())) {
            Ok(Some(m)) => {
                let policy = orditex_store::TimelinePolicy {
                    max_bytes: u64::from(self.config.timeline_max_mb.clamp(16, 8192)) * 1024 * 1024,
                    keep_days: u64::from(self.config.timeline_keep_days.clamp(1, 3650)),
                    keep_recent: self.config.timeline_keep_recent.clamp(1, 1000) as usize,
                    protect_manual: true,
                };
                let _ = history.prune(&policy);
                let short = m.id.trim_start_matches('0').to_string();
                let msg = if zh { format!("已建立快照 #{short}") } else { format!("Snapshot #{short} created") };
                (msg, false, Some(m.id))
            }
            Ok(None) => (ui_text(zh, "内容未变化", "Unchanged").into(), false, None),
            Err(e) => (format!("{}: {e}", ui_text(zh, "快照失败", "Snapshot failed")), true, None),
        }
    }

    /// Project menu「为当前文件建立快照」入口：按当前活动工程文档建立手动快照。
    pub fn timeline_create_major(&mut self, _ctx: &egui::Context) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.last_error = Some(ui_text(zh, "仅工程模式可用。", "Project mode only.").into());
            return;
        };
        let Some(path) = self.doc().path.clone() else {
            self.last_error = Some(ui_text(zh, "当前文档尚未保存。", "Save this document first.").into());
            return;
        };
        let Some(rel) = rel_under(&root, &path) else {
            self.last_error = Some(ui_text(zh, "当前文档不在工程内。", "This document is outside the project.").into());
            return;
        };
        let (msg, err, _id) = self.timeline_create_file_snapshot(&root, &rel);
        if err { self.last_error = Some(msg); } else { self.notify_info(msg); }
    }

    /// 将指定文件恢复到快照 `id`：有未保存修改的打开标签会阻止恢复；恢复前自动给当前磁盘内容
    /// 留一个固定的保护快照；只改这一篇文档，其他文件不动；打开的干净标签从磁盘重新载入。
    pub fn timeline_restore_file_confirmed(&mut self, root: &std::path::Path, store: &HistoryStore, rel: &str, id: &str) -> (String, bool) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let abs = root.join(rel);
        // 1) block if this file has unsaved edits in any open tab (main or detached)
        let mut blocker: Option<String> = None;
        for d in self.docs.iter().chain(self.detached.iter().map(|w| &w.doc)) {
            if d.path.as_deref() == Some(abs.as_path()) && (d.dirty || d.stitch.is_some()) {
                blocker = Some(d.title.clone());
                break;
            }
        }
        if let Some(title) = blocker {
            return (if zh {
                format!("「{title}」有未保存修改，请先保存或关闭。")
            } else {
                format!("Unsaved changes in {title}; save or close it first.")
            }, true);
        }
        // 2) atomic write of this one file + pre-restore safety snapshot of its current bytes
        let rep = match store.restore_file(rel, id) {
            Ok(r) => r,
            Err(e) => return (format!("{}: {e}", ui_text(zh, "恢复失败", "Restore failed")), true),
        };
        // 3) reload clean open tabs that show this file
        let mut skipped: Vec<String> = Vec::new();
        let raw = std::fs::read(&abs).ok();
        if let Some(raw) = raw.as_deref() {
            for d in self.docs.iter_mut().chain(self.detached.iter_mut().map(|w| &mut w.doc)) {
                if d.path.as_deref() == Some(abs.as_path()) && d.stitch.is_none() {
                    if !crate::ui::replace::refresh_doc_from_disk(d, &abs, raw) {
                        skipped.push(d.title.clone());
                    }
                }
            }
        }
        crate::sidebar::actions::rescan_project(self);
        self.refresh_toc();
        let safety = rep.safety_version.unwrap_or_default();
        let safety_short = safety.trim_start_matches('0').to_string();
        let msg = if zh {
            let mut m = format!("已覆盖 {rel}");
            if !safety.is_empty() { m.push_str(&format!(" · 保护点 #{safety_short}")); }
            if !skipped.is_empty() { m.push_str(&format!(" · 未重载：{}", skipped.join("、"))); }
            m
        } else {
            let mut m = format!("Overwrote {rel}");
            if !safety.is_empty() { m.push_str(&format!(" · safety #{safety_short}")); }
            if !skipped.is_empty() { m.push_str(&format!(" · not reloaded: {}", skipped.join(", "))); }
            m
        };
        (msg, false)
    }

    /// 把快照 `id` 的内容另存为原文件旁的新文件并打开，原文件保持不变。
    pub fn timeline_restore_file_as_new(&mut self, root: &std::path::Path, store: &HistoryStore, rel: &str, id: &str) -> (String, bool, Option<String>) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let tag = if zh { "快照" } else { "snapshot" };
        match store.restore_file_as_new(rel, id, tag) {
            Ok((new_rel, abs)) => {
                crate::sidebar::actions::rescan_project(self);
                self.refresh_toc();
                self.open_file_at(abs);
                let msg = if zh { format!("已新建 {new_rel}") } else { format!("Created {new_rel}") };
                (msg, false, Some(new_rel))
            }
            Err(e) => (format!("{}: {e}", ui_text(zh, "新建失败", "Could not create file")), true, None),
        }
    }
}
fn all_project_docs(store: &HistoryStore, active_rel: Option<&str>) -> Vec<String> {
    let mut docs = store.managed_docs().unwrap_or_default();
    if let Ok(entries) = store.list() {
        for e in entries {
            if let Some(d) = e.snapshot_doc { docs.push(d); }
            else if let Ok(ds) = store.docs_at(&e.id) { docs.extend(ds); }
        }
    }
    if let Some(a) = active_rel { docs.push(a.to_string()); }
    docs.retain(|d| managed_text(d));
    docs.sort();
    docs.dedup();
    docs
}

fn confirm_dialog(ctx: &egui::Context, zh: bool, key: &'static str, title: &str, body: &str, ok_label: &str) -> Option<bool> {
    let mut decision: Option<bool> = None;
    egui::Area::new(egui::Id::new(("orditex_timeline_confirm", key)))
        .order(egui::Order::Debug)
        .movable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::none().fill(theme::surface()).rounding(egui::Rounding::same(theme::RADIUS_CARD)).shadow(theme::floating_shadow()).inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                ui.set_width(430.0);
                ui.label(RichText::new(title).size(14.0).strong().color(theme::ink()));
                ui.add_space(8.0);
                ui.label(RichText::new(body).size(12.5).color(theme::ink_dim()));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let ok_key = format!("ok_{key}");
                    let cancel_key = format!("cancel_{key}");
                    if kit_btn(ui, &ok_key, ok_label, ButtonKind::Primary, true) { decision = Some(true); }
                    if kit_btn(ui, &cancel_key, ui_text(zh, "取消", "Cancel"), ButtonKind::Secondary, true) { decision = Some(false); }
                });
            });
        });
    decision
}

/// Choose how to restore: 0 = save as a new file, 1 = overwrite the existing file, 2 = cancel.
fn restore_choice_dialog(ctx: &egui::Context, zh: bool, short: &str, file: &str) -> Option<u8> {
    let mut decision: Option<u8> = None;
    egui::Area::new(egui::Id::new("orditex_timeline_restore_choice"))
        .order(egui::Order::Debug)
        .movable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::none().fill(theme::surface()).rounding(egui::Rounding::same(theme::RADIUS_CARD)).shadow(theme::floating_shadow()).inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                ui.set_width(430.0);
                ui.label(RichText::new(format!("{} #{short}", ui_text(zh, "恢复到快照", "Restore snapshot"))).size(14.0).strong().color(theme::ink()));
                ui.add_space(4.0);
                ui.label(RichText::new(file).size(12.0).color(theme::ink_dim()));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if kit_btn(ui, "restore_as_new", ui_text(zh, "另存为新文件", "Save as new file"), ButtonKind::Primary, true) { decision = Some(0); }
                    if kit_btn(ui, "restore_overwrite", ui_text(zh, "覆盖原文件…", "Overwrite original…"), ButtonKind::Secondary, true) { decision = Some(1); }
                    if kit_btn(ui, "restore_cancel", ui_text(zh, "取消", "Cancel"), ButtonKind::Ghost, true) { decision = Some(2); }
                });
            });
        });
    decision
}
/// One piece of an inline (intra-line) diff. `Same` is shared text, `Del` was removed from the
/// old line, `Add` was inserted in the new line.
#[derive(Clone, Debug)]
struct ChangeSeg {
    kind: crate::ui::history::DiffKind,
    text: String,
}

/// One visual line in a change block. A replaced line pairs old and new into a single row
/// (`kind = Same`, both line numbers present, segments carry the inline diff); pure deletions
/// and pure insertions keep their `Del` / `Add` kind.
#[derive(Clone, Debug)]
struct ChangeLine {
    kind: crate::ui::history::DiffKind,
    old_line: Option<usize>,
    new_line: Option<usize>,
    segments: Vec<ChangeSeg>,
}

/// Split a line into diff tokens: runs of ASCII word characters stay together, runs of spaces
/// stay together, every other character (CJK, punctuation) is its own token.
fn tokenize_line(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_alphanumeric() || c == '_' {
            let mut w = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_alphanumeric() || d == '_' { w.push(d); chars.next(); } else { break; }
            }
            out.push(w);
        } else if c == ' ' || c == '\t' {
            let mut w = String::new();
            while let Some(&d) = chars.peek() {
                if d == ' ' || d == '\t' { w.push(d); chars.next(); } else { break; }
            }
            out.push(w);
        } else {
            out.push(c.to_string());
            chars.next();
        }
    }
    out
}

fn push_seg(out: &mut Vec<ChangeSeg>, kind: crate::ui::history::DiffKind, text: &str) {
    if text.is_empty() { return; }
    if let Some(last) = out.last_mut() {
        if last.kind == kind { last.text.push_str(text); return; }
    }
    out.push(ChangeSeg { kind, text: text.to_string() });
}

/// Character/word-level diff between one old line and its paired new line. Adjacent tokens of
/// the same kind are merged, so removed text becomes one red strike-through run and inserted
/// text one green run.
fn inline_segments(old: &str, new: &str) -> Vec<ChangeSeg> {
    use crate::ui::history::DiffKind;
    let a = tokenize_line(old);
    let b = tokenize_line(new);
    let (n, m) = (a.len(), b.len());
    let mut out: Vec<ChangeSeg> = Vec::new();
    if n == 0 || m == 0 {
        for t in &a { push_seg(&mut out, DiffKind::Del, t); }
        for t in &b { push_seg(&mut out, DiffKind::Add, t); }
        return out;
    }
    if n.saturating_mul(m) > 250_000 {
        // Very long lines: common prefix/suffix only, replace the middle as a whole.
        let mut pre = 0usize;
        while pre < n && pre < m && a[pre] == b[pre] { pre += 1; }
        let mut suf = 0usize;
        while suf < n - pre && suf < m - pre && a[n - 1 - suf] == b[m - 1 - suf] { suf += 1; }
        for t in &a[..pre] { push_seg(&mut out, DiffKind::Same, t); }
        for t in &a[pre..n - suf] { push_seg(&mut out, DiffKind::Del, t); }
        for t in &b[pre..m - suf] { push_seg(&mut out, DiffKind::Add, t); }
        for t in &a[n - suf..] { push_seg(&mut out, DiffKind::Same, t); }
        return out;
    }
    // dp[i][j] = LCS length of a[i..] and b[j..].
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            push_seg(&mut out, DiffKind::Same, &a[i]);
            i += 1; j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            push_seg(&mut out, DiffKind::Del, &a[i]);
            i += 1;
        } else {
            push_seg(&mut out, DiffKind::Add, &b[j]);
            j += 1;
        }
    }
    while i < n { push_seg(&mut out, DiffKind::Del, &a[i]); i += 1; }
    while j < m { push_seg(&mut out, DiffKind::Add, &b[j]); j += 1; }
    out
}

/// Turn a block's raw delete/add rows into display lines: consecutive delete/add rows are paired
/// positionally and rendered as one inline-diff line; leftovers stay pure deletions/insertions.
fn build_change_lines(b: &DiffBlock) -> Vec<ChangeLine> {
    use crate::ui::history::DiffKind;
    let rows = &b.rows;
    let mut out: Vec<ChangeLine> = Vec::new();
    let mut i = 0usize;
    let mut emit = |out: &mut Vec<ChangeLine>, dels: &[DiffLine], adds: &[DiffLine]| {
        let n = dels.len().max(adds.len());
        for k in 0..n {
            match (dels.get(k), adds.get(k)) {
                (Some(d), Some(a)) => out.push(ChangeLine {
                    kind: DiffKind::Same,
                    old_line: Some(d.old_line),
                    new_line: Some(a.new_line),
                    segments: inline_segments(&d.text, &a.text),
                }),
                (Some(d), None) => out.push(ChangeLine { kind: DiffKind::Del, old_line: Some(d.old_line), new_line: None, segments: vec![ChangeSeg { kind: DiffKind::Del, text: d.text.clone() }] }),
                (None, Some(a)) => out.push(ChangeLine { kind: DiffKind::Add, old_line: None, new_line: Some(a.new_line), segments: vec![ChangeSeg { kind: DiffKind::Add, text: a.text.clone() }] }),
                (None, None) => {}
            }
        }
    };
    while i < rows.len() {
        if rows[i].kind == DiffKind::Del {
            let ds = i;
            while i < rows.len() && rows[i].kind == DiffKind::Del { i += 1; }
            let de = i;
            let as_ = i;
            while i < rows.len() && rows[i].kind == DiffKind::Add { i += 1; }
            emit(&mut out, &rows[ds..de], &rows[as_..i]);
        } else if rows[i].kind == DiffKind::Add {
            let as_ = i;
            while i < rows.len() && rows[i].kind == DiffKind::Add { i += 1; }
            let ae = i;
            let ds = i;
            while i < rows.len() && rows[i].kind == DiffKind::Del { i += 1; }
            emit(&mut out, &rows[ds..i], &rows[as_..ae]);
        } else {
            i += 1;
        }
    }
    out
}

/// Paint one change line. Replaced lines are a single row: shared text plain, removed runs in red
/// with strike-through on a light red background, inserted runs in green on a light green background.
fn paint_change_line(ui: &mut egui::Ui, line: &ChangeLine, width: f32, font_size: f32) {
    use crate::ui::history::DiffKind;
    let surface = theme::surface();
    let (gutter, gutter_fg, row_bg) = match line.kind {
        DiffKind::Same => (format!("~ {:>4} {:>4} │ ", line.old_line.unwrap_or(0), line.new_line.unwrap_or(0)), theme::ink_dim(), Color32::TRANSPARENT),
        DiffKind::Del => (format!("- {:>4}      │ ", line.old_line.unwrap_or(0)), theme::danger(), theme::mix(surface, theme::danger(), 0.10)),
        DiffKind::Add => (format!("+      {:>4} │ ", line.new_line.unwrap_or(0)), theme::syn_string(), theme::mix(surface, theme::syn_string(), 0.12)),
    };
    let font = FontId::proportional(font_size);
    let mut job = egui::text::LayoutJob::default();
    job.wrap = egui::text::TextWrapping::truncate_at_width((width - 10.0).max(60.0));
    job.append(&gutter, 0.0, egui::TextFormat { font_id: font.clone(), color: gutter_fg, ..Default::default() });
    for seg in &line.segments {
        if seg.text.is_empty() { continue; }
        let (fg, bg, strike) = match seg.kind {
            DiffKind::Same => (theme::ink(), Color32::TRANSPARENT, egui::Stroke::NONE),
            DiffKind::Del => {
                let c = theme::danger();
                (c, theme::mix(surface, c, 0.20), egui::Stroke::new(1.2_f32, c))
            }
            DiffKind::Add => {
                let c = theme::syn_string();
                (c, theme::mix(surface, c, 0.20), egui::Stroke::NONE)
            }
        };
        job.append(&seg.text, 0.0, egui::text::TextFormat { font_id: font.clone(), color: fg, background: bg, strikethrough: strike, ..Default::default() });
    }
    let g = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, font_size + 7.0), egui::Sense::hover());
    if row_bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, egui::Rounding::same(2.0), row_bg);
    }
    ui.painter().galley(egui::pos2(rect.left() + 5.0, rect.center().y - g.size().y * 0.5), g, gutter_fg);
}
fn detail_modal(ctx: &egui::Context, zh: bool, file: &str, snap: &VersionMeta, snaps: &[VersionMeta], store: &HistoryStore) -> bool {
    let mut close = false;
    let idx = snaps.iter().position(|e| e.id == snap.id).unwrap_or(0);
    let summary = diff_for(store, snaps, idx, file);
    let screen = ctx.screen_rect();
    let w = (screen.width() - 64.0).clamp(320.0, 840.0);
    let list_h = (screen.height() - 240.0).clamp(140.0, 520.0);
    let (added, removed) = match &summary { Ok(s) => (s.added, s.removed), Err(_) => (0, 0) };
    egui::Area::new(egui::Id::new("orditex_timeline_detail"))
        .order(egui::Order::Debug)
        .movable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::none().fill(theme::surface()).rounding(egui::Rounding::same(theme::RADIUS_CARD)).shadow(theme::floating_shadow()).inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                ui.set_width(w);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("修订 · {} · #{}", version_title(snap, zh), snap.id.trim_start_matches('0'))).size(14.0).strong().color(theme::ink()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_x(ui, theme::surface(), zh) { close = true; }
                    });
                });
                ui.add_space(2.0);
                let prev = if idx > 0 { format!("#{}", snaps[idx - 1].id.trim_start_matches('0')) } else { ui_text(zh, "首个快照", "first snapshot").to_string() };
                ui.label(RichText::new(format!("{file} · {} · 对比 {prev}", format_time(snap.ts_ms))).size(11.5).color(theme::ink_dim()));
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                let inner_w = (w - 8.0).max(220.0);
                egui::ScrollArea::vertical().id_salt(("tl_detail_scroll", snap.id.clone())).max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(inner_w);
                    match &summary {
                        Ok(s) => {
                            if s.blocks.is_empty() {
                                ui.label(RichText::new(ui_text(zh, "与上一快照相同。", "Identical to the previous snapshot.")).size(12.0).color(theme::ink_dim()));
                            } else {
                                for (bi, b) in s.blocks.iter().enumerate() {
                                    let next_gap = s.blocks.get(bi + 1).map(|n| n.gap_before).unwrap_or(usize::MAX);
                                    let show_cb = bi == 0 || b.gap_before > 2;
                                    let show_ca = next_gap > 2;
                                    if bi > 0 && b.gap_before > 0 {
                                        ui.label(RichText::new(gap_label(zh, b.gap_before)).size(10.5).color(theme::ink_faint()));
                                    }
                                    if show_cb { for c in &b.context_before { paint_diff_line(ui, c, inner_w, 12.5); } }
                                    let (old_label, new_label) = compare_labels(zh, false);
                                    ui.label(RichText::new(block_header(zh, bi + 1, b, old_label, new_label)).size(11.0).strong().color(theme::ink_dim()));
                                    for cl in &build_change_lines(b) { paint_change_line(ui, cl, inner_w, 12.5); }
                                    if show_ca { for c in &b.context_after { paint_diff_line(ui, c, inner_w, 12.5); } }
                                    ui.add_space(6.0);
                                }
                            }
                        }
                        Err(msg) => { ui.label(RichText::new(msg).size(12.0).color(theme::danger())); }
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("+{added} -{removed} 行")).size(11.5).color(theme::ink_dim()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if kit_btn(ui, "detail_close_btn", ui_text(zh, "关闭", "Close"), ButtonKind::Secondary, true) { close = true; }
                    });
                });
            });
        });
    close
}
#[derive(Clone, Debug)]
struct TreeRow {
    label: String,
    rel: Option<String>,
    depth: usize,
    is_dir: bool,
}

fn build_doc_tree(docs: &[String]) -> Vec<TreeRow> {
    use std::collections::BTreeMap;
    enum Node { Dir(BTreeMap<String, Node>), File(String) }
    fn insert(map: &mut BTreeMap<String, Node>, parts: &[&str], full: &str) {
        if parts.is_empty() { return; }
        if parts.len() == 1 {
            map.insert(parts[0].to_string(), Node::File(full.to_string()));
        } else {
            let entry = map.entry(parts[0].to_string()).or_insert_with(|| Node::Dir(BTreeMap::new()));
            if let Node::Dir(sub) = entry { insert(sub, &parts[1..], full); }
        }
    }
    fn walk(map: &BTreeMap<String, Node>, depth: usize, out: &mut Vec<TreeRow>) {
        for (name, node) in map.iter() {
            if let Node::Dir(sub) = node {
                out.push(TreeRow { label: name.clone(), rel: None, depth, is_dir: true });
                walk(sub, depth + 1, out);
            }
        }
        for (name, node) in map.iter() {
            if let Node::File(rel) = node {
                out.push(TreeRow { label: name.clone(), rel: Some(rel.clone()), depth, is_dir: false });
            }
        }
    }
    let mut root: BTreeMap<String, Node> = BTreeMap::new();
    for d in docs {
        let parts: Vec<&str> = d.split('/').filter(|s| !s.is_empty()).collect();
        insert(&mut root, &parts, d);
    }
    let mut out = Vec::new();
    walk(&root, 0, &mut out);
    out
}

#[derive(Clone, Debug)]
struct SearchHit {
    rel: String,
    meta: VersionMeta,
    /// First matching changed line (prefixed with `+ `/`- `) when the match came from content.
    snippet: Option<String>,
}

#[derive(Clone, Debug)]
struct SearchCache {
    query: String,
    sig: (usize, String, u64),
    hits: Vec<SearchHit>,
}

/// Global snapshot search over every file: matches file name / folder path, formatted snapshot time,
/// snapshot kind label, or the changed lines of that snapshot relative to the previous snapshot of
/// the same file. Hits are sorted newest first.
fn run_search(store: &HistoryStore, raw_query: &str, zh: bool) -> Vec<SearchHit> {
    use crate::ui::history::DiffKind;
    let raw = raw_query.trim().to_lowercase();
    if raw.is_empty() { return Vec::new(); }
    let compact_q: String = raw.chars().filter(|c| !matches!(c, '-' | ':' | '/' | ' ')).collect();
    let digits_only = !compact_q.is_empty() && compact_q.chars().all(|c| c.is_ascii_digit());
    let mut hits: Vec<SearchHit> = Vec::new();
    for rel in all_project_docs(store, None) {
        let rel_l = rel.to_lowercase();
        let path_match = rel_l.contains(&raw);
        let snaps = match store.file_snapshots(&rel) { Ok(s) => s, Err(_) => continue };
        for (idx, e) in snaps.iter().enumerate() {
            let label_l = format!("{} {}", version_title(e, zh), e.label.clone().unwrap_or_default()).to_lowercase();
            let title_match = label_l.contains(&raw);
            let time_full = format_time(e.ts_ms);
            let time_compact: String = time_full.chars().filter(|c| !matches!(c, '-' | ':' | '/' | ' ')).collect();
            let time_match = time_full.contains(&raw) || (digits_only && compact_q.len() >= 4 && time_compact.contains(&compact_q));
            let mut content_match = false;
            let mut snippet: Option<String> = None;
            if !(path_match || title_match || time_match) {
                if let Ok(summary) = diff_for(store, &snaps, idx, &rel) {
                    'outer: for b in &summary.blocks {
                        for r in &b.rows {
                            if r.text.to_lowercase().contains(&raw) {
                                content_match = true;
                                let prefix = match r.kind {
                                    DiffKind::Del => "- ",
                                    DiffKind::Add => "+ ",
                                    DiffKind::Same => "  ",
                                };
                                let trimmed = r.text.trim();
                                let mut s: String = trimmed.chars().take(80).collect();
                                if trimmed.chars().count() > 80 { s.push('…'); }
                                snippet = Some(format!("{prefix}{s}"));
                                break 'outer;
                            }
                        }
                    }
                }
            }
            if path_match || title_match || time_match || content_match {
                hits.push(SearchHit { rel: rel.clone(), meta: e.clone(), snippet });
                if hits.len() >= 500 { break; }
            }
        }
        if hits.len() >= 500 { break; }
    }
    hits.sort_by(|a, b| b.meta.ts_ms.cmp(&a.meta.ts_ms).then_with(|| a.rel.cmp(&b.rel)));
    hits
}

/// Inline change details for one snapshot (used by both the per-file list and global search hits).
fn inline_diff_ui(ui: &mut egui::Ui, app: &OrditexApp, root: &std::path::Path, store: &HistoryStore, snaps: &[VersionMeta], idx: usize, rel: &str, zh: bool, outer_w: f32, compare_current: bool) {
    let current = if compare_current { current_draft_text_for(app, root, rel) } else { None };
    let current_missing = compare_current && current.is_none();
    let dirty = compare_current && current.is_some() && current_draft_is_dirty(app, root, rel);
    let summary = if compare_current {
        match &current {
            Some(new) => snapshot_text(store, &snaps[idx].id, rel).map(|old| build_blocks(&old, new)),
            None => Ok(DiffSummary::default()),
        }
    } else {
        diff_for(store, snaps, idx, rel)
    };
    let (old_label, new_label) = compare_labels(zh, compare_current);
    egui::Frame::none().fill(theme::surface_2()).rounding(egui::Rounding::same(theme::RADIUS_SMALL)).inner_margin(egui::Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
        let dw = (outer_w - 24.0).max(120.0);
        ui.set_width(dw);
        if current_missing {
            ui.label(RichText::new(ui_text(zh, "当前文稿不存在，无法对比", "Current draft not found; cannot compare.")).size(11.5).color(theme::ink_dim()));
            return;
        }
        if compare_current {
            let tip_text = if dirty {
                ui_text(zh, "对比当前稿（含未保存修改）", "Comparing with current draft (unsaved edits)")
            } else {
                ui_text(zh, "对比当前稿（与磁盘一致）", "Comparing with current draft (saved)")
            };
            ui.label(RichText::new(tip_text).size(11.0).color(theme::ink_dim()));
        }
        match summary {
            Ok(s) => {
                if s.blocks.is_empty() {
                    let empty_text = if compare_current {
                        ui_text(zh, "与当前稿一致。", "Identical to the current draft.")
                    } else {
                        ui_text(zh, "与上一快照相同。", "Identical to the previous snapshot.")
                    };
                    ui.label(RichText::new(empty_text).size(11.5).color(theme::ink_faint()));
                } else {
                    let mut budget = 6usize;
                    let mut truncated = false;
                    'blocks: for (bi, b) in s.blocks.iter().enumerate() {
                        if budget == 0 { truncated = true; break; }
                        if bi > 0 && b.gap_before > 0 {
                            ui.label(RichText::new(gap_label(zh, b.gap_before)).size(10.5).color(theme::ink_faint()));
                            budget = budget.saturating_sub(1);
                            if budget == 0 { truncated = true; break; }
                        }
                        // One line of context before each block, then the block location header.
                        if let Some(c) = b.context_before.last() {
                            paint_diff_line(ui, c, dw, 11.5);
                            budget -= 1;
                            if budget == 0 { truncated = true; break; }
                        }
                        ui.label(RichText::new(block_header(zh, bi + 1, b, old_label, new_label)).size(10.5).strong().color(theme::ink_dim()));
                        budget = budget.saturating_sub(1);
                        if budget == 0 { truncated = true; break; }
                        for cl in &build_change_lines(b) {
                            if budget == 0 { truncated = true; break 'blocks; }
                            paint_change_line(ui, cl, dw, 12.0);
                            budget -= 1;
                        }
                    }
                    if truncated {
                        ui.label(RichText::new(ui_text(zh, "… 双击查看全部", "… double-click for all")).size(10.5).color(theme::ink_dim()));
                    } else {
                        ui.label(RichText::new(format!("+{} -{} 行", s.added, s.removed)).size(10.5).color(theme::ink_faint()));
                    }
                }
            }
            Err(msg) => { ui.label(RichText::new(msg).size(11.5).color(theme::danger())); }
        }
    });
}
/// Draw the timeline window and its dialogs when open.
pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.timeline_open { return; }
    // Keyboard belongs to this overlay while open (search field, Esc); editor must not see the events.
    app.replay_keys_for(ModalLayer::Timeline, ctx);
    let _ = kit::modal_scrim(ctx, "timeline_scrim", 1.0);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else {
        app.timeline_open = false;
        return;
    };
    let store = HistoryStore::new(&root);
    let mut st = state(ctx);
    let mut open = true;

    // Esc priority: detail modal > dialogs > search > window. Never while IME composing.
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty();
    if esc {
        if st.detail.is_some() { st.detail = None; }
        else if st.pending_overwrite.is_some() { st.pending_overwrite = None; }
        else if st.pending_restore.is_some() { st.pending_restore = None; }
        else if st.pending_delete.is_some() { st.pending_delete = None; }
        else if !st.query.is_empty() { st.query.clear(); st.search_cache = None; }
        else { open = false; }
    }

    let active_rel = app.doc().path.as_deref().and_then(|p| rel_under(&root, p));
    let all_docs = all_project_docs(&store, active_rel.as_deref());
    if st.file.as_ref().map(|f| !all_docs.iter().any(|d| d == f)).unwrap_or(true) {
        st.file = active_rel.clone().filter(|a| all_docs.iter().any(|d| d == a)).or_else(|| all_docs.first().cloned());
        st.selected = None; st.expanded = None; st.detail = None; st.compare_current = false;
    }
    let file_opt = st.file.clone();
    let snaps: Vec<VersionMeta> = file_opt.as_deref().map(|f| store.file_snapshots(f).unwrap_or_default()).unwrap_or_default();
    let sel_stale = st.selected.as_ref().map(|id| !snaps.iter().any(|e| &e.id == id)).unwrap_or(true);
    if sel_stale { st.selected = snaps.last().map(|e| e.id.clone()); }
    if st.expanded.as_ref().map(|id| !snaps.iter().any(|e| &e.id == id)).unwrap_or(false) { st.expanded = None; }
    if st.detail.as_ref().map(|id| !snaps.iter().any(|e| &e.id == id)).unwrap_or(false) { st.detail = None; }
    let entries_sig: (usize, String, u64) = store.list().ok().map(|l| {
        (l.len(), l.last().map(|e| e.id.clone()).unwrap_or_default(), l.last().map(|e| e.ts_ms).unwrap_or(0))
    }).unwrap_or((0, String::new(), 0));

    let mut act: Option<&'static str> = None;
    let surface = theme::surface();
    let screen = ctx.screen_rect();
    let w = (screen.width() - 32.0).clamp(300.0, 1120.0);
    let h = (screen.height() - 32.0).clamp(220.0, 800.0);
    let inner_w = w - 32.0;
    let inner_h = h - 32.0;

    if open {
        egui::Area::new(egui::Id::new("orditex_timeline_window"))
            // Foreground (not Debug): egui context menus render at Foreground, so a Debug window would sit above them and swallow clicks.
            .order(egui::Order::Foreground)
            .movable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Frame::none().fill(surface).rounding(egui::Rounding::same(theme::RADIUS_CARD)).shadow(theme::floating_shadow()).inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    // Header: title only, usage on the right.
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ui_text(zh, "版本历史", "Version history")).size(14.5).strong().color(theme::ink()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if close_x(ui, surface, zh) { act = Some("close"); }
                            if let Ok(u) = store.usage() {
                                let usage_text = if zh {
                                    format!("{} 个版本 · 已用 {}", u.versions, format_bytes(u.total_bytes))
                                } else {
                                    format!("{} versions · {} used", u.versions, format_bytes(u.total_bytes))
                                };
                                let usage_tip = if zh { format!("{} 个内容块", u.chunks) } else { format!("{} content chunks", u.chunks) };
                                ui.label(RichText::new(usage_text).size(11.5).color(theme::ink_dim())).on_hover_text(usage_tip);
                            }
                        });
                    });
                    ui.add_space(6.0);
                    // Toolbar: operations apply to the selected file / selected snapshot only.
                    ui.horizontal(|ui| {
                        let fl = file_opt.clone().unwrap_or_else(|| ui_text(zh, "未选择", "None").into());
                        ui.label(RichText::new(fl).strong().size(12.5).color(theme::ink()));
                        ui.add_space(10.0);
                        if kit_btn(ui, "new_file_snapshot", ui_text(zh, "建立快照", "New snapshot"), ButtonKind::Primary, file_opt.is_some()) { act = Some("create"); }
                        if kit_btn(ui, "restore_file", ui_text(zh, "恢复…", "Restore…"), ButtonKind::Secondary, file_opt.is_some() && st.selected.is_some()) { act = Some("restore"); }
                        if kit_btn(ui, "delete_snapshot", ui_text(zh, "删除…", "Delete…"), ButtonKind::Ghost, st.selected.is_some()) { act = Some("delete"); }
                    });
                    ui.add_space(6.0);
                    // Search box: file name/folder, snapshot time or changed content across all files.
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new(ui_text(zh, "搜索", "Search")).size(12.0).color(theme::ink_dim()));
                        egui::Frame::none().fill(theme::surface_2()).rounding(egui::Rounding::same(theme::RADIUS_SMALL)).inner_margin(egui::Margin::symmetric(8.0, 3.0)).show(ui, |ui| {
                            ui.add(egui::TextEdit::singleline(&mut st.query)
                                .id(egui::Id::new("orditex_timeline_search_input"))
                                .frame(false)
                                .margin(egui::Margin::symmetric(1.0, 4.0))
                                .font(FontId::proportional(12.5))
                                .text_color(theme::ink())
                                .hint_text(RichText::new(ui_text(zh, "搜索文件、时间、内容", "Search files, time, content")).color(theme::ink_faint()))
                                .desired_width((inner_w - 156.0).max(120.0)));
                        });
                        if kit_btn(ui, "clear_search", ui_text(zh, "清除", "Clear"), ButtonKind::Ghost, !st.query.is_empty()) {
                            st.query.clear();
                            st.search_cache = None;
                        }
                    });
                    ui.add_space(6.0);
                    // Resolve search hits for the current query (cached until query or index changes).
                    let q_trim = st.query.trim().to_string();
                    let hits: Vec<SearchHit> = if q_trim.is_empty() { Vec::new() } else {
                        let stale = st.search_cache.as_ref().map(|c| c.query != q_trim || c.sig != entries_sig).unwrap_or(true);
                        if stale {
                            let hs = run_search(&store, &q_trim, zh);
                            st.search_cache = Some(SearchCache { query: q_trim.clone(), sig: entries_sig.clone(), hits: hs });
                        }
                        st.search_cache.as_ref().map(|c| c.hits.clone()).unwrap_or_default()
                    };
                    let left_docs: Vec<String> = if q_trim.is_empty() {
                        all_docs.clone()
                    } else {
                        let mut v: Vec<String> = hits.iter().map(|h| h.rel.clone()).collect();
                        v.sort(); v.dedup(); v
                    };
                    let tree = build_doc_tree(&left_docs);

                    let bottom_h = 30.0;
                    let col_h = (ui.available_height() - bottom_h).max(90.0);
                    ui.horizontal_top(|ui| {
                        // LEFT: project documents in always-expanded folder hierarchy
                        ui.allocate_ui_with_layout(Vec2::new(220.0, col_h), Layout::top_down(Align::LEFT), |ui| {
                            ui.set_min_width(220.0);
                            let left_bg = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(220.0, col_h));
                            let left_bg_resp = ui.interact(left_bg, egui::Id::new("tl_left_bg"), egui::Sense::click());
                            let left_title = if q_trim.is_empty() {
                                ui_text(zh, "工程文档", "Documents").to_string()
                            } else {
                                format!("{} · {}", ui_text(zh, "工程文档", "Documents"), left_docs.len())
                            };
                            ui.label(RichText::new(left_title).size(12.0).color(theme::ink_dim()));
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical().id_salt("tl_docs_tree_v4").auto_shrink([false, false]).max_height((col_h - 24.0).max(60.0)).show(ui, |ui| {
                                ui.set_width(220.0);
                                if tree.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(if q_trim.is_empty() { ui_text(zh, "暂无文档。", "No documents.") } else { ui_text(zh, "无匹配文件。", "No files match.") }).size(12.0).color(theme::ink_faint()));
                                }
                                for row in &tree {
                                    let x = 8.0 + row.depth as f32 * 14.0;
                                    let (rect, resp) = if row.is_dir {
                                        let (r, resp) = ui.allocate_exact_size(Vec2::new(220.0, 28.0), egui::Sense::hover());
                                        (r, resp)
                                    } else {
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(220.0, 28.0), egui::Sense::hover());
                                        let id = egui::Id::new(("tl_doc_row", row.rel.clone().unwrap_or_default()));
                                        let resp = ui.interact(r, id, egui::Sense::click());
                                        (r, resp)
                                    };
                                    if row.is_dir {
                                        let fc = theme::ink_dim();
                                        let fold = egui::Rect::from_min_size(egui::pos2(rect.left() + x, rect.center().y - 3.5), Vec2::new(11.0, 8.0));
                                        ui.painter().rect_filled(fold, egui::Rounding::same(1.5), theme::mix(surface, fc, 0.70));
                                        let tab = egui::Rect::from_min_size(egui::pos2(rect.left() + x, rect.center().y - 5.5), Vec2::new(5.0, 3.0));
                                        ui.painter().rect_filled(tab, egui::Rounding::same(1.0), theme::mix(surface, fc, 0.70));
                                        let g = truncated_label(ui.painter(), &row.label, FontId::proportional(12.5), theme::ink(), (208.0 - x - 18.0).max(40.0));
                                        ui.painter().galley(egui::pos2(rect.left() + x + 16.0, rect.center().y - g.size().y * 0.5), g, theme::ink_dim());
                                    } else {
                                        let rel = row.rel.clone().unwrap_or_default();
                                        let chosen = st.file.as_deref() == Some(rel.as_str());
                                        let active = active_rel.as_deref() == Some(rel.as_str());
                                        let state = kit::state_of(&resp, chosen);
                                        let fill = if chosen { theme::accent_sel() } else { kit::tint(surface, state) };
                                        if fill != surface { ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), fill); }
                                        if chosen { kit::selected_bar(ui.painter(), rect); }
                                        let ty = if chosen || active { theme::ink() } else { theme::ink_dim() };
                                        let ic = egui::Rect::from_min_size(egui::pos2(rect.left() + x, rect.center().y - 6.0), Vec2::new(9.0, 12.0));
                                        ui.painter().rect_stroke(ic, egui::Rounding::same(1.5), egui::Stroke::new(1.2_f32, ty));
                                        let g = truncated_label(ui.painter(), &row.label, FontId::proportional(12.5), ty, (208.0 - x - 18.0).max(40.0));
                                        ui.painter().galley(egui::pos2(ic.right() + 6.0, rect.center().y - g.size().y * 0.5), g, ty);
                                        if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
                                        if resp.clicked() {
                                            if st.file.as_deref() != Some(rel.as_str()) {
                                                st.file = Some(rel.clone());
                                                st.selected = None; st.expanded = None; st.detail = None; st.status = None;
                                                st.compare_current = false;
                                            }
                                            if !st.query.is_empty() { st.query.clear(); st.search_cache = None; }
                                        }
                                        let latest = store.file_snapshots(&rel).ok().and_then(|v| v.last().map(|e| e.id.clone()));
                                        resp.context_menu(|ui| {
                                            st.file = Some(rel.clone());
                                            st.compare_current = false;
                                            st.selected = latest.clone();
                                            if ui.button(ui_text(zh, "建立快照", "New snapshot")).clicked() { act = Some("create"); ui.close_menu(); }
                                            if ui.add_enabled(latest.is_some(), egui::Button::new(ui_text(zh, "恢复最新快照…", "Restore latest…"))).clicked() {
                                                st.pending_restore = latest.clone();
                                                ui.close_menu();
                                            }
                                            if !st.query.is_empty() {
                                                ui.separator();
                                                if ui.button(ui_text(zh, "清除搜索", "Clear search")).clicked() { st.query.clear(); st.search_cache = None; ui.close_menu(); }
                                            }
                                        });
                                    }
                                }
                            });
                            left_bg_resp.context_menu(|ui| {
                                if ui.add_enabled(st.file.is_some(), egui::Button::new(ui_text(zh, "建立快照", "New snapshot"))).clicked() { act = Some("create"); ui.close_menu(); }
                                let latest = st.file.as_ref().and_then(|f| store.file_snapshots(f).ok()).and_then(|v| v.last().map(|e| e.id.clone()));
                                if ui.add_enabled(latest.is_some(), egui::Button::new(ui_text(zh, "恢复最新快照…", "Restore latest…"))).clicked() {
                                    st.selected = latest.clone();
                                    st.pending_restore = latest.clone();
                                    ui.close_menu();
                                }
                                if !st.query.is_empty() {
                                    ui.separator();
                                    if ui.button(ui_text(zh, "清除搜索", "Clear search")).clicked() { st.query.clear(); st.search_cache = None; ui.close_menu(); }
                                }
                            });
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                        // RIGHT: either global search results, or snapshots of the selected file
                        let right_w = (ui.available_width() - 2.0).max(160.0);
                        ui.allocate_ui_with_layout(Vec2::new(right_w, col_h), Layout::top_down(Align::LEFT), |ui| {
                            ui.set_min_width(right_w);
                            let right_bg = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(right_w, col_h));
                            let right_bg_resp = ui.interact(right_bg, egui::Id::new(("tl_right_bg", q_trim.is_empty())), egui::Sense::click());
                            let row_w = (right_w - 14.0).max(140.0);
                            if !q_trim.is_empty() {
                                ui.label(RichText::new(format!("{} · {}", ui_text(zh, "搜索结果", "Results"), hits.len())).size(12.0).color(theme::ink_dim()));
                                ui.add_space(4.0);
                                if hits.is_empty() {
                                    ui.add_space(20.0);
                                    ui.label(RichText::new(ui_text(zh, "无匹配快照。", "No matching snapshots.")).size(12.0).color(theme::ink_faint()));
                                } else {
                                    egui::ScrollArea::vertical().id_salt(("tl_search_results_v1", q_trim.clone())).auto_shrink([false, false]).max_height((col_h - 24.0).max(60.0)).show(ui, |ui| {
                                        ui.set_width(row_w);
                                        for h in &hits {
                                            let id = h.meta.id.clone();
                                            let selected = st.selected.as_deref() == Some(id.as_str()) && st.file.as_deref() == Some(h.rel.as_str());
                                            let expanded = st.expanded.as_deref() == Some(id.as_str());
                                            let row_h = if h.snippet.is_some() { 68.0 } else { 50.0 };
                                            let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, row_h), egui::Sense::hover());
                                            let resp = ui.interact(rect, egui::Id::new(("tl_search_hit_row", h.rel.clone(), id.clone())), egui::Sense::click());
                                            let state = kit::state_of(&resp, selected);
                                            let fill = if selected { theme::accent_sel() } else { kit::tint(surface, state) };
                                            if fill != surface { ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), fill); }
                                            if selected { kit::selected_bar(ui.painter(), rect); }
                                            let pt = egui::pos2(rect.left() + 18.0, rect.top() + 17.0);
                                            let col = if h.meta.manual { theme::accent() } else { theme::ink_dim() };
                                            if h.meta.manual {
                                                let d = 5.2_f32;
                                                ui.painter().add(egui::Shape::convex_polygon(vec![pt + Vec2::new(0.0, -d), pt + Vec2::new(d, 0.0), pt + Vec2::new(0.0, d), pt + Vec2::new(-d, 0.0)], col, egui::Stroke::NONE));
                                            } else {
                                                ui.painter().circle_stroke(pt, 3.6, egui::Stroke::new(1.4_f32, col));
                                            }
                                            let title = format!("{}  ·  {}  ·  #{}", h.rel, version_title(&h.meta, zh), id.trim_start_matches('0'));
                                            let g1 = truncated_label(ui.painter(), &title, FontId::proportional(12.5), theme::ink(), row_w - 48.0);
                                            ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.top() + 6.0), g1, theme::ink());
                                            let sub = format!("{}  ·  {}", format_time(h.meta.ts_ms), stats_line(&h.meta, zh));
                                            let g2 = truncated_label(ui.painter(), &sub, FontId::proportional(11.5), theme::ink_dim(), row_w - 48.0);
                                            ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.top() + 26.0), g2, theme::ink_dim());
                                            if let Some(sn) = &h.snippet {
                                                let g3 = truncated_label(ui.painter(), sn, FontId::proportional(11.0), theme::ink_dim(), row_w - 48.0);
                                                ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.top() + 45.0), g3, theme::ink_dim());
                                            }
                                            if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
                                            if resp.double_clicked() {
                                                st.file = Some(h.rel.clone());
                                                st.compare_current = false;
                                                st.selected = Some(id.clone());
                                                st.expanded = Some(id.clone());
                                                st.detail = Some(id.clone());
                                            } else if resp.clicked() {
                                                st.file = Some(h.rel.clone());
                                                st.compare_current = false;
                                                st.selected = Some(id.clone());
                                                if expanded { st.expanded = None; } else { st.expanded = Some(id.clone()); }
                                            }
                                            if expanded {
                                                let hs = store.file_snapshots(&h.rel).unwrap_or_default();
                                                if let Some(idx) = hs.iter().position(|e| e.id == id) {
                                                    inline_diff_ui(ui, app, &root, &store, &hs, idx, &h.rel, zh, row_w, false);
                                                    ui.add_space(4.0);
                                                }
                                            }
                                            let rel = h.rel.clone();
                                            resp.context_menu(|ui| {
                                                st.file = Some(rel.clone());
                                                st.compare_current = false;
                                                st.selected = Some(id.clone());
                                                if ui.button(ui_text(zh, "恢复为新文件", "Restore as new file")).clicked() { act = Some("restore_new"); ui.close_menu(); }
                                                if ui.button(ui_text(zh, "覆盖原文件…", "Overwrite original…")).clicked() { st.pending_overwrite = Some(id.clone()); ui.close_menu(); }
                                                ui.separator();
                                                if ui.button(ui_text(zh, "删除快照…", "Delete snapshot…")).clicked() { st.pending_delete = Some(id.clone()); ui.close_menu(); }
                                            });
                                        }
                                    });
                                }
                            } else {
                                let show_compare_caps = file_opt.is_some() && !snaps.is_empty();
                                // Fixed-height row placed with explicit rects on the full-width right pane, so
                                // both capsules keep the pane's full clip rect and the right half stays clickable.
                                let (heading_row, _) = ui.allocate_exact_size(Vec2::new(right_w, 24.0), egui::Sense::hover());
                                ui.painter().text(
                                    egui::pos2(heading_row.left(), heading_row.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    ui_text(zh, "快照", "Snapshots"),
                                    FontId::new(12.0, FontFamily::Proportional),
                                    theme::ink_dim(),
                                );
                                if show_compare_caps {
                                    let cur_label = ui_text(zh, "当前稿", "Current draft");
                                    let prev_label = ui_text(zh, "上一版本", "Previous");
                                    let cur_w = compare_capsule_width(ui, cur_label);
                                    let prev_w = compare_capsule_width(ui, prev_label);
                                    let cap_h = 22.0;
                                    let cap_gap = 6.0;
                                    let cur_rect = Rect::from_min_size(
                                        egui::pos2(heading_row.right() - cur_w, heading_row.center().y - cap_h * 0.5),
                                        Vec2::new(cur_w, cap_h),
                                    );
                                    let prev_rect = Rect::from_min_size(
                                        egui::pos2(cur_rect.left() - cap_gap - prev_w, cur_rect.top()),
                                        Vec2::new(prev_w, cap_h),
                                    );
                                    if compare_capsule(ui, cur_rect, cur_label, st.compare_current, 1) {
                                        st.compare_current = true;
                                    }
                                    if compare_capsule(ui, prev_rect, prev_label, !st.compare_current, 0) {
                                        st.compare_current = false;
                                    }
                                }
                                ui.add_space(4.0);
                                let Some(file) = file_opt.clone() else {
                                    ui.add_space(20.0);
                                    ui.label(RichText::new(ui_text(zh, "选择左侧文档。", "Select a document on the left.")).size(12.0).color(theme::ink_faint()));
                                    return;
                                };
                                if snaps.is_empty() {
                                    ui.add_space(20.0);
                                    ui.label(RichText::new(ui_text(zh, "暂无快照，保存时自动记录。", "No snapshots yet; saving records one.")).size(12.0).color(theme::ink_faint()));
                                    return;
                                }
                                let list_h = (col_h - if show_compare_caps { 28.0 } else { 24.0 }).max(60.0);
                                egui::ScrollArea::vertical().id_salt(("tl_snaps_v3", file.clone())).auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
                                    ui.set_width(row_w);
                                    for i in (0..snaps.len()).rev() {
                                        let e = &snaps[i];
                                        let id = e.id.clone();
                                        let selected = st.selected.as_deref() == Some(id.as_str());
                                        let expanded = st.expanded.as_deref() == Some(id.as_str());
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, 50.0), egui::Sense::hover());
                                        let resp = ui.interact(rect, egui::Id::new(("tl_snapshot_row", id.clone())), egui::Sense::click());
                                        let state = kit::state_of(&resp, selected);
                                        let fill = if selected { theme::accent_sel() } else { kit::tint(surface, state) };
                                        if fill != surface { ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), fill); }
                                        if selected { kit::selected_bar(ui.painter(), rect); }
                                        let pt = egui::pos2(rect.left() + 18.0, rect.top() + 17.0);
                                        let col = if e.manual { theme::accent() } else { theme::ink_dim() };
                                        if e.manual {
                                            let d = 5.2_f32;
                                            ui.painter().add(egui::Shape::convex_polygon(vec![pt + Vec2::new(0.0, -d), pt + Vec2::new(d, 0.0), pt + Vec2::new(0.0, d), pt + Vec2::new(-d, 0.0)], col, egui::Stroke::NONE));
                                        } else {
                                            ui.painter().circle_stroke(pt, 3.6, egui::Stroke::new(1.4_f32, col));
                                        }
                                        let title = format!("{}  ·  #{}", version_title(e, zh), e.id.trim_start_matches('0'));
                                        let g1 = truncated_label(ui.painter(), &title, FontId::proportional(13.0), theme::ink(), row_w - 50.0);
                                        ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.top() + 7.0), g1, theme::ink());
                                        let sub = format!("{}  ·  {}", format_time(e.ts_ms), stats_line(e, zh));
                                        let g2 = truncated_label(ui.painter(), &sub, FontId::proportional(11.5), theme::ink_dim(), row_w - 48.0);
                                        ui.painter().galley(egui::pos2(rect.left() + 34.0, rect.top() + 28.0), g2, theme::ink_dim());
                                        if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
                                        if resp.double_clicked() {
                                            st.selected = Some(id.clone());
                                            st.expanded = Some(id.clone());
                                            st.detail = Some(id.clone());
                                        } else if resp.clicked() {
                                            st.selected = Some(id.clone());
                                            if expanded { st.expanded = None; } else { st.expanded = Some(id.clone()); }
                                        }
                                        if expanded {
                                            inline_diff_ui(ui, app, &root, &store, &snaps, i, &file, zh, row_w, st.compare_current);
                                            ui.add_space(4.0);
                                        }
                                        resp.context_menu(|ui| {
                                            st.selected = Some(id.clone());
                                            if ui.button(ui_text(zh, "恢复为新文件", "Restore as new file")).clicked() { act = Some("restore_new"); ui.close_menu(); }
                                            if ui.button(ui_text(zh, "覆盖原文件…", "Overwrite original…")).clicked() { st.pending_overwrite = Some(id.clone()); ui.close_menu(); }
                                            ui.separator();
                                            if ui.button(ui_text(zh, "删除快照…", "Delete snapshot…")).clicked() { st.pending_delete = Some(id.clone()); ui.close_menu(); }
                                        });
                                    }
                                });
                            }
                            right_bg_resp.context_menu(|ui| {
                                if ui.add_enabled(st.file.is_some(), egui::Button::new(ui_text(zh, "建立快照", "New snapshot"))).clicked() { act = Some("create"); ui.close_menu(); }
                                let latest = snaps.last().map(|e| e.id.clone());
                                if ui.add_enabled(latest.is_some(), egui::Button::new(ui_text(zh, "恢复最新快照…", "Restore latest…"))).clicked() {
                                    st.selected = latest.clone();
                                    st.pending_restore = latest.clone();
                                    ui.close_menu();
                                }
                                if !st.query.is_empty() {
                                    ui.separator();
                                    if ui.button(ui_text(zh, "清除搜索", "Clear search")).clicked() { st.query.clear(); st.search_cache = None; ui.close_menu(); }
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                    if let Some((msg, is_err)) = &st.status {
                        ui.label(RichText::new(msg).size(11.5).color(if *is_err { theme::danger() } else { theme::ink_dim() }));
                    } else {
                        ui.label(RichText::new(ui_text(zh, "右键可建立、恢复或删除快照", "Right-click to create, restore or delete")).size(11.0).color(theme::ink_faint()));
                    }
                });
            });
    }

    app.timeline_open = open && act != Some("close");

    match act {
        Some("create") => {
            if let Some(rel) = st.file.clone() {
                let (msg, err, id) = app.timeline_create_file_snapshot(&root, &rel);
                st.status = Some((msg, err));
                if let Some(id) = id { st.selected = Some(id.clone()); st.expanded = Some(id); }
            }
        }
        Some("restore") => { if let Some(id) = st.selected.clone() { st.pending_restore = Some(id); } }
        Some("restore_new") => {
            if let (Some(id), Some(rel)) = (st.selected.clone(), st.file.clone()) {
                let (msg, err, new_rel) = app.timeline_restore_file_as_new(&root, &store, &rel, &id);
                st.status = Some((msg, err));
                if let Some(nr) = new_rel {
                    st.file = Some(nr);
                    st.compare_current = false;
                    st.selected = None; st.expanded = None; st.detail = None; st.search_cache = None;
                }
            }
        }
        Some("delete") => { if let Some(id) = st.selected.clone() { st.pending_delete = Some(id); } }
        _ => {}
    }

    // Restore step 1: choose between saving as a new file or overwriting the original.
    if let (Some(id), Some(rel)) = (st.pending_restore.clone(), st.file.clone()) {
        let short = id.trim_start_matches('0').to_string();
        match restore_choice_dialog(ctx, zh, &short, &rel) {
            Some(0) => {
                st.pending_restore = None;
                let (msg, err, new_rel) = app.timeline_restore_file_as_new(&root, &store, &rel, &id);
                st.status = Some((msg, err));
                if let Some(nr) = new_rel {
                    st.file = Some(nr);
                    st.compare_current = false;
                    st.selected = None; st.expanded = None; st.detail = None; st.search_cache = None;
                }
            }
            Some(1) => {
                st.pending_restore = None;
                st.pending_overwrite = Some(id.clone());
            }
            Some(_) => { st.pending_restore = None; }
            None => {}
        }
    }
    // Restore step 2: overwriting the original file needs explicit confirmation.
    if let (Some(id), Some(rel)) = (st.pending_overwrite.clone(), st.file.clone()) {
        let body = if zh {
            format!("{rel}\n当前内容会先存为保护快照。")
        } else {
            format!("{rel}\nThe current content is kept as a safety snapshot first.")
        };
        match confirm_dialog(ctx, zh, "overwrite", ui_text(zh, "覆盖原文件？", "Overwrite the original?"), &body, ui_text(zh, "覆盖", "Overwrite")) {
            Some(true) => {
                st.pending_overwrite = None;
                let (msg, err) = app.timeline_restore_file_confirmed(&root, &store, &rel, &id);
                st.status = Some((msg, err));
            }
            Some(false) => { st.pending_overwrite = None; }
            None => {}
        }
    }
    if let Some(id) = st.pending_delete.clone() {
        let short = id.trim_start_matches('0').to_string();
        let title = if zh { format!("删除快照 #{short}？") } else { format!("Delete snapshot #{short}?") };
        match confirm_dialog(ctx, zh, "delete", &title, ui_text(zh, "不可撤销。", "This cannot be undone."), ui_text(zh, "删除", "Delete")) {
            Some(true) => {
                st.pending_delete = None;
                match store.delete_version(&id) {
                    Ok(true) => {
                        if st.selected.as_deref() == Some(id.as_str()) { st.selected = None; }
                        if st.expanded.as_deref() == Some(id.as_str()) { st.expanded = None; }
                        if st.detail.as_deref() == Some(id.as_str()) { st.detail = None; }
                        st.search_cache = None;
                        st.status = Some((ui_text(zh, "已删除快照", "Snapshot deleted").into(), false));
                    }
                    Ok(false) => { st.status = Some((ui_text(zh, "快照已不存在", "Snapshot no longer exists").into(), true)); }
                    Err(e) => { st.status = Some((format!("{}: {e}", ui_text(zh, "删除失败", "Delete failed")), true)); }
                }
            }
            Some(false) => { st.pending_delete = None; }
            None => {}
        }
    }

    if let (Some(id), Some(file)) = (st.detail.clone(), st.file.clone()) {
        if let Some(snap) = snaps.iter().find(|e| e.id == id) {
            if detail_modal(ctx, zh, &file, snap, &snaps, &store) {
                st.detail = None;
            }
        } else {
            st.detail = None;
        }
    }

    if !app.timeline_open {
        st.expanded = None; st.detail = None; st.pending_restore = None; st.pending_overwrite = None; st.pending_delete = None;
    }
    set_state(ctx, st);
}#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps_render_as_readable_cst_dates() {
        assert_eq!(format_time(1_798_528_200_000), "2026-12-29 15:10");
        assert_eq!(format_time(0), "1970-01-01 08:00");
    }
    #[test]
    fn diff_blocks_group_contiguous_changes_and_count_gaps() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nB\nc\nd\ne\nf\ng\nh\nI\nj\n";
        let s = build_blocks(old, new);
        assert_eq!(s.blocks.len(), 2, "two non-contiguous change blocks");
        assert_eq!(s.added, 2);
        assert_eq!(s.removed, 2);
        assert_eq!(s.blocks[1].gap_before, 6, "b..h gap handled: lines c..h are 6 unchanged lines between blocks");
        assert!(s.blocks.iter().flat_map(|b| b.rows.iter()).all(|r| ["b", "B", "i", "I"].contains(&r.text.as_str())), "blocks contain only changed rows, never unchanged c..h");
    }
    #[test]
    fn first_snapshot_lists_every_line_as_added() {
        let s = build_blocks("", "one\ntwo\n");
        assert_eq!(s.blocks.len(), 1);
        assert_eq!(s.added, 2);
        assert_eq!(s.removed, 0);
    }
    #[test]
    fn inline_segments_mark_removed_and_added_text_within_one_line() {
        use crate::ui::history::DiffKind;
        let old = "她缓缓撑起身来，拍了拍身上的尘土，低123面，半天不吭声。";
        let new = "她缓缓撑起身来，拍了拍身上的尘土，低头盯着地面，半天不吭声。";
        let segs = inline_segments(old, new);
        let removed: String = segs.iter().filter(|s| s.kind == DiffKind::Del).map(|s| s.text.clone()).collect();
        let added: String = segs.iter().filter(|s| s.kind == DiffKind::Add).map(|s| s.text.clone()).collect();
        assert_eq!(removed, "123", "removed characters are isolated as delete runs");
        assert!(added.contains("头") && added.contains("地"), "inserted characters are isolated as add runs: {added}");
        assert_eq!(segs.iter().filter(|s| s.kind != DiffKind::Del).map(|s| s.text.clone()).collect::<String>(), new, "same + inserted segments read as the new line");
        let rebuilt_old: String = segs.iter().filter(|s| s.kind != DiffKind::Add).map(|s| s.text.clone()).collect();
        assert_eq!(rebuilt_old, old, "same + removed segments reconstruct the old line");
        let english_old = "The quick brown fox jumps over the lazy dog";
        let english_new = "The quick red fox jumped over a lazy dog";
        let es = inline_segments(english_old, english_new);
        assert_eq!(es.iter().filter(|s| s.kind != DiffKind::Add).map(|s| s.text.clone()).collect::<String>(), english_old);
        assert_eq!(es.iter().filter(|s| s.kind != DiffKind::Del).map(|s| s.text.clone()).collect::<String>(), english_new);
        assert!(es.iter().any(|s| s.kind == DiffKind::Del) && es.iter().any(|s| s.kind == DiffKind::Add));
    }
    #[test]
    fn change_lines_pair_replacements_and_keep_leftover_deletions() {
        use crate::ui::history::DiffKind;
        let old = "a\nold1\nold2\nz\n";
        let new = "a\nnew1\nz\n";
        let s = build_blocks(old, new);
        let lines = build_change_lines(&s.blocks[0]);
        assert_eq!(lines.len(), 2, "old1/new1 become one row; old2 is a pure deletion");
        assert_eq!(lines[0].kind, DiffKind::Same);
        assert_eq!((lines[0].old_line, lines[0].new_line), (Some(2), Some(2)));
        assert_eq!(lines[0].segments.iter().filter(|s| s.kind != DiffKind::Del).map(|s| s.text.clone()).collect::<String>(), "new1");
        assert_eq!(lines[0].segments.iter().filter(|s| s.kind == DiffKind::Del).map(|s| s.text.clone()).collect::<String>(), "old1", "removed text stays in the same row as a delete run");
        assert_eq!(lines[1].kind, DiffKind::Del);
        assert_eq!(lines[1].old_line, Some(3));
        assert_eq!(lines[1].segments.iter().map(|s| s.text.clone()).collect::<String>(), "old2");
    }
    #[test]
    fn context_lines_skip_blank_whitespace_only_lines() {
        let old = "keep-a\n\n   \n\nold\n\n\t\n\nkeep-b\n";
        let new = "keep-a\n\n   \n\nnew\n\n\t\n\nkeep-b\n";
        let s = build_blocks(old, new);
        let b = &s.blocks[0];
        let before: Vec<&str> = b.context_before.iter().map(|c| c.text.as_str()).collect();
        let after: Vec<&str> = b.context_after.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(before, vec!["keep-a"], "only non-empty lines are shown as context before");
        assert_eq!(after, vec!["keep-b"], "only non-empty lines are shown as context after");
        assert!(b.context_before.iter().all(|c| !c.text.trim().is_empty()) && b.context_after.iter().all(|c| !c.text.trim().is_empty()));
    }
}
