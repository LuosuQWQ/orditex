//! Project-wide snapshot timeline backed by the unified content-addressed [`HistoryStore`].
//!
//! The window has three columns: documents present in the selected version, the checkpoint /
//! revision list (or graph), and a line diff between the historical text and the current draft.
//! Every destructive action asks for a second confirmation. Restores reload clean open tabs,
//! refuse to run over unsaved project edits, and keep a protective version made before writing.
use crate::app::OrditexApp;
use crate::theme;
use crate::ui::kit::{self, ButtonKind};
use eframe::egui::{self, Color32, FontId, RichText};
use orditex_core::TextBuffer;
use orditex_store::timeline::{HistoryStore, VersionMeta};

#[derive(Default, Clone)]
struct State {
    selected: Option<String>,
    graph: bool,
    doc: Option<String>,
    pending_delete: Option<String>,
    pending_overwrite: Option<String>,
    pending_restore: Option<String>,
    status: Option<(String, bool)>,
}
fn state(ctx: &egui::Context) -> State {
    ctx.data(|d| {
        d.get_temp::<State>(egui::Id::new("orditex_timeline_ui_v2"))
            .unwrap_or_default()
    })
}
fn set_state(ctx: &egui::Context, s: State) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("orditex_timeline_ui_v2"), s));
}

fn ui_text(zh: bool, cn: &'static str, en: &'static str) -> &'static str {
    if zh { cn } else { en }
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm). History timestamps are
/// shown in China Standard Time, the timezone this desktop build has always formatted them in.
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
fn format_time(ms: u64) -> String {
    let secs = (ms / 1000 + 8 * 3600) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        s / 3600,
        (s % 3600) / 60
    )
}
fn short_time(ms: u64) -> String {
    let full = format_time(ms);
    full.get(5..).unwrap_or(&full).to_string()
}

fn rel_under(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}
fn managed_text(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".txt")
}
fn version_title(e: &VersionMeta, zh: bool) -> String {
    if let Some(doc) = e.snapshot_doc.as_deref() {
        // Legacy-compatible per-document snapshot stored in the unified history: not a project state.
        let kind = ui_text(zh, "文档快照", "Document snapshot");
        return match e.label.as_deref() {
            Some(l) if !l.is_empty() && l != "手动" && l != "Manual" && l != "manual" => {
                format!("{kind} · {l}")
            }
            _ => format!("{kind} · {doc}"),
        };
    }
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
    } else if e.major {
        ui_text(zh, "自动大版本", "Automatic checkpoint").to_string()
    } else {
        ui_text(zh, "修订点", "Revision").to_string()
    }
}
fn stats_line(e: &VersionMeta, zh: bool) -> String {
    if e.docs_changed == 0 {
        ui_text(zh, "内容未变化", "No content changes").to_string()
    } else if zh {
        format!(
            "{} 个文件 · +{} / -{} 字节",
            e.docs_changed, e.bytes_added, e.bytes_removed
        )
    } else {
        format!(
            "{} file(s) · +{} / -{} bytes",
            e.docs_changed, e.bytes_added, e.bytes_removed
        )
    }
}

fn truncated_label(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(16.0));
    painter.layout_job(job)
}

/// kit 按钮：调用方给定唯一 key，自动按文案宽度分配。返回 true = 点击/键盘激活。
fn kit_btn(ui: &mut egui::Ui, key: &str, label: &str, kind: ButtonKind, enabled: bool) -> bool {
    let font = FontId::proportional(12.5);
    let w = (ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), theme::ink())
        .size()
        .x
        + 30.0)
        .max(72.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::hover());
    let resp = kit::button(
        ui,
        rect,
        kit::Button {
            id: egui::Id::new(("orditex_timeline_button", key)),
            label,
            kind,
            on: theme::surface(),
            enabled,
            busy: None,
            a11y: label,
            font,
        },
    );
    kit::activated(ui, &resp)
}

impl OrditexApp {
    /// Edit → Create snapshot, and the timeline's own "new snapshot" button.
    pub fn timeline_create_major(&mut self, _ctx: &egui::Context) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            self.last_error = Some(
                ui_text(
                    zh,
                    "建立快照只在工程模式可用。",
                    "Snapshots are available in project mode only.",
                )
                .into(),
            );
            return;
        };
        let label = if zh { "手动" } else { "Manual" };
        match HistoryStore::new(&root).create_major(Some(label.into())) {
            Ok(m) => {
                self.last_error = Some(if zh {
                    format!(
                        "已建立工程快照 {} · {} 个文档发生变化",
                        m.id, m.docs_changed
                    )
                } else {
                    format!(
                        "Created project snapshot {} ({} documents changed)",
                        m.id, m.docs_changed
                    )
                });
            }
            Err(e) => {
                self.last_error = Some(format!(
                    "{}: {e}",
                    ui_text(zh, "快照失败", "Snapshot failed")
                ))
            }
        }
    }

    /// Restore the whole project after the user confirmed. Refuses to overwrite unsaved project
    /// edits; clean open tabs are reloaded from the restored files, tabs whose documents no
    /// longer exist in the target version are closed through the normal close path.
    fn timeline_restore_confirmed(
        &mut self,
        root: &std::path::Path,
        store: &HistoryStore,
        id: &str,
    ) -> (String, bool) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let mut blockers: Vec<String> = Vec::new();
        for d in self.docs.iter().chain(self.detached.iter().map(|w| &w.doc)) {
            let Some(rel) = d.path.as_deref().and_then(|p| rel_under(root, p)) else {
                continue;
            };
            if d.stitch.is_some() {
                if !blockers.contains(&d.title) {
                    blockers.push(if d.title.is_empty() {
                        rel
                    } else {
                        d.title.clone()
                    });
                }
            } else if d.dirty && !blockers.contains(&d.title) {
                blockers.push(if d.title.is_empty() {
                    rel
                } else {
                    d.title.clone()
                });
            }
        }
        if !blockers.is_empty() {
            return (
                if zh {
                    format!(
                        "没有还原：{} 有未保存的修改或预览。请先保存（Ctrl+S）或关闭这些标签，再还原到工程。",
                        blockers.join("、")
                    )
                } else {
                    format!(
                        "Not restored: save or close the unsaved/preview tab(s) first: {}",
                        blockers.join(", ")
                    )
                },
                true,
            );
        }
        let rep = match store.restore_project(id) {
            Ok(r) => r,
            Err(e) => {
                return (
                    format!(
                        "{}: {e}",
                        ui_text(
                            zh,
                            "还原失败，磁盘未被改动",
                            "Restore failed; nothing was changed"
                        )
                    ),
                    true,
                );
            }
        };
        // Reload clean open documents that still exist; defer closing stale tabs until all
        // refreshes are done so indices stay stable.
        let mut stale: Vec<usize> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for i in 0..self.docs.len() {
            let Some(path) = self.docs[i].path.clone() else {
                continue;
            };
            let Some(rel) = rel_under(root, &path) else {
                continue;
            };
            if self.docs[i].stitch.is_some() || !managed_text(&rel) {
                continue;
            }
            if !path.is_file() {
                stale.push(i);
                continue;
            }
            match std::fs::read(&path) {
                Ok(raw)
                    if crate::ui::replace::refresh_doc_from_disk(
                        &mut self.docs[i],
                        &path,
                        &raw,
                    ) => {}
                _ => skipped.push(self.docs[i].title.clone()),
            }
        }
        for win in self.detached.iter_mut() {
            let Some(path) = win.doc.path.clone() else {
                continue;
            };
            let Some(rel) = rel_under(root, &path) else {
                continue;
            };
            if win.doc.stitch.is_some() || !managed_text(&rel) {
                continue;
            }
            if !path.is_file() {
                skipped.push(win.doc.title.clone());
                continue;
            }
            match std::fs::read(&path) {
                Ok(raw) if crate::ui::replace::refresh_doc_from_disk(&mut win.doc, &path, &raw) => {
                }
                _ => skipped.push(win.doc.title.clone()),
            }
        }
        if !stale.is_empty() {
            self.close_tab_indices(&stale);
        }
        crate::sidebar::actions::rescan_project(self);
        self.refresh_toc();
        let skipped_note = if skipped.is_empty() {
            String::new()
        } else if zh {
            format!(
                " 以下标签未能自动重载，请手动关闭后重开：{}。",
                skipped.join("、")
            )
        } else {
            format!(" Reload these tabs manually: {}.", skipped.join(", "))
        };
        (
            if zh {
                format!(
                    "已还原到版本 {}：写入 {} 篇，移除 {} 篇；关闭了 {} 个失效标签；恢复前状态保存为保护版本 {}。{}",
                    rep.version,
                    rep.written.len(),
                    rep.removed.len(),
                    stale.len(),
                    rep.safety_version.clone().unwrap_or_default(),
                    skipped_note
                )
            } else {
                format!(
                    "Restored version {}: {} written, {} removed, {} stale tab(s) closed; protective version {}.{}",
                    rep.version,
                    rep.written.len(),
                    rep.removed.len(),
                    stale.len(),
                    rep.safety_version.clone().unwrap_or_default(),
                    skipped_note
                )
            },
            false,
        )
    }

    /// Overwrite the active in-memory document with historical text. The disk file is untouched
    /// until the user saves; the replacement is recorded as one undoable edit whenever the
    /// buffer can replace its whole range.
    fn timeline_overwrite_confirmed(
        &mut self,
        root: &std::path::Path,
        store: &HistoryStore,
        id: &str,
    ) -> (String, bool) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let Some((abs, rel)) = self
            .doc()
            .path
            .clone()
            .and_then(|p| rel_under(root, &p).map(|r| (p, r)))
        else {
            return (
                ui_text(
                    zh,
                    "当前稿不属于这个工程，未覆盖。",
                    "The current draft is outside this project; nothing was overwritten.",
                )
                .into(),
                true,
            );
        };
        if !managed_text(&rel) {
            return (
                ui_text(
                    zh,
                    "只有工程里的 Markdown/纯文本文本稿可以覆盖。",
                    "Only managed Markdown/plain-text drafts can be overwritten.",
                )
                .into(),
                true,
            );
        }
        if self.doc().buffer.is_chunked() {
            return (ui_text(zh, "当前稿是大文件分片缓冲，请在阅读/关闭该标签后操作，未覆盖。", "The active draft uses the large-file chunked buffer; close it first. Nothing was overwritten.").into(), true);
        }
        let new = match store.overwrite_text(id, &rel) {
            Ok(Some(t)) => t,
            Ok(None) => {
                return (
                    if zh {
                        format!("版本 {id} 里没有这篇文档，未覆盖。")
                    } else {
                        format!(
                            "Version {id} does not contain this document; nothing was overwritten."
                        )
                    },
                    true,
                );
            }
            Err(e) => {
                return (
                    format!(
                        "{}: {e}",
                        ui_text(
                            zh,
                            "读取历史正文失败，未覆盖",
                            "Could not read historical text; nothing was overwritten"
                        )
                    ),
                    true,
                );
            }
        };
        let old = {
            let d = self.doc();
            d.buffer.slice(0..d.buffer.len_bytes()).to_string()
        };
        if old == new {
            return (
                ui_text(
                    zh,
                    "当前稿与该版本一致，无需覆盖。",
                    "The draft already matches this version.",
                )
                .into(),
                false,
            );
        }
        let mut undoable = true;
        let d = self.doc_mut();
        let len = d.buffer.len_bytes();
        if d.buffer.replace(0..len, &new).is_err() {
            d.buffer = orditex_core::DocBuffer::from_text(new.clone());
            d.undo = orditex_core::UndoStack::default();
            undoable = false;
        } else {
            d.undo.record(0, &old, &new);
        }
        d.dirty = true;
        d.cursor = 0;
        d.anchor = None;
        d.scroll = 0.0;
        d.spell_hits.clear();
        d.save_error = None;
        let _ = abs;
        (
            if zh {
                if undoable {
                    "已用该版本覆盖当前内存稿（磁盘尚未改动）：Ctrl+S 保存，Ctrl+Z 可撤销这次覆盖。"
                        .into()
                } else {
                    "已用该版本覆盖当前内存稿（磁盘尚未改动）：正文过大未能记录撤销，保存前请确认内容。".into()
                }
            } else if undoable {
                "Draft overwritten in memory (disk untouched). Ctrl+S saves; Ctrl+Z undoes the overwrite.".into()
            } else {
                "Draft overwritten in memory (disk untouched). Undo could not be recorded; review before saving.".into()
            },
            false,
        )
    }
}

/// Draw the timeline window and its confirmation dialogs when open.
pub fn draw(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.timeline_open {
        return;
    }
    let zh = app.lang == crate::i18n::Lang::Zh;
    let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) else {
        app.timeline_open = false;
        return;
    };
    let store = HistoryStore::new(&root);
    let mut st = state(ctx);
    let entries = match store.list() {
        Ok(e) => e,
        Err(e) => {
            st.status = Some((
                format!(
                    "{}: {e}",
                    ui_text(zh, "读取时间轴失败", "Could not read timeline")
                ),
                true,
            ));
            Vec::new()
        }
    };
    if st
        .selected
        .as_deref()
        .map(|id| entries.iter().all(|e| e.id != id))
        .unwrap_or(true)
    {
        st.selected = entries.last().map(|e| e.id.clone());
    }
    let mut open = app.timeline_open;
    let mut act: Option<&'static str> = None;
    let surface = theme::surface();
    let win = egui::Window::new(ui_text(zh, "快照时间轴", "Snapshot timeline"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([1180.0, 740.0])
        .min_width(920.0)
        .min_height(560.0)
        .frame(
            egui::Frame::window(&ctx.style())
                .fill(surface)
                .inner_margin(egui::Margin::same(16.0)),
        );
    win.show(ctx, |ui| {
        // ---------- header: what this store is + live accounted usage ----------
        ui.horizontal(|ui| {
            ui.label(RichText::new(ui_text(zh, "工程级内容寻址历史", "Project-wide content-addressed history")).strong().color(theme::ink()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Ok(u) = store.usage() {
                    let txt = if zh {
                        format!("{} 个版本 · {} 个手动/保护 · {} 个内容块 · {:.1} KB", u.versions, u.manual, u.chunks, u.total_bytes as f64 / 1024.0)
                    } else {
                        format!("{} versions · {} manual/safety · {} blocks · {:.1} KB", u.versions, u.manual, u.chunks, u.total_bytes as f64 / 1024.0)
                    };
                    ui.label(RichText::new(txt).size(11.5).color(theme::ink_dim()));
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if kit_btn(ui, "new_major", ui_text(zh, "建立快照", "New snapshot"), ButtonKind::Primary, true) { act = Some("create"); }
            let has = st.selected.is_some();
            let selected_is_project = st.selected.as_deref().and_then(|id| entries.iter().find(|e| e.id == id)).map(|e| e.snapshot_doc.is_none()).unwrap_or(false);
            if kit_btn(ui, "restore", ui_text(zh, "还原到工程…", "Restore project…"), ButtonKind::Secondary, has && selected_is_project) { if let Some(id) = &st.selected { st.pending_restore = Some(id.clone()); } }
            if kit_btn(ui, "overwrite", ui_text(zh, "覆盖当前稿…", "Overwrite draft…"), ButtonKind::Secondary, has) { if let Some(id) = &st.selected { st.pending_overwrite = Some(id.clone()); } }
            if kit_btn(ui, "delete", ui_text(zh, "删除版本…", "Delete version…"), ButtonKind::Ghost, has) { if let Some(id) = &st.selected { st.pending_delete = Some(id.clone()); } }
        });
        ui.add_space(10.0);
        let col_h = (ui.available_height() - 12.0).max(300.0);
        // ---------- three columns ----------
        ui.horizontal_top(|ui| {
            // LEFT: documents present in the selected version
            ui.allocate_ui_with_layout(egui::vec2(196.0, col_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_min_width(196.0);
                ui.label(RichText::new(ui_text(zh, "工程文档", "Documents")).size(12.0).color(theme::ink_dim()));
                ui.add_space(6.0);
                let docs = st.selected.as_ref().and_then(|id| store.docs_at(id).ok()).unwrap_or_default();
                let active_rel = app.doc().path.as_deref().and_then(|p| rel_under(&root, p));
                if st.doc.as_deref().map(|d| !docs.iter().any(|x| x == d)).unwrap_or(true) {
                    st.doc = active_rel.clone().filter(|a| docs.iter().any(|x| x == a)).or_else(|| docs.first().cloned());
                }
                if docs.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(ui_text(zh, "还没有版本", "No revisions yet")).size(12.0).color(theme::ink_faint()));
                } else {
                    egui::ScrollArea::vertical().id_salt("tl_left_v2").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(190.0);
                        for d in docs {
                            let chosen = st.doc.as_deref() == Some(d.as_str());
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(190.0, 30.0), egui::Sense::click());
                            let state = kit::state_of(&resp, chosen);
                            let fill = if chosen { theme::accent_sel() } else { kit::tint(surface, state) };
                            if fill != surface { ui.painter().rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), fill); }
                            if chosen { kit::selected_bar(ui.painter(), rect); }
                            let ty = if d == active_rel.as_deref().unwrap_or("") { theme::ink() } else if chosen { theme::ink() } else { theme::ink_dim() };
                            // small page glyph (vector, no emoji font dependency)
                            let ic = egui::Rect::from_min_size(egui::pos2(rect.left() + 11.0, rect.center().y - 6.0), egui::vec2(9.0, 12.0));
                            ui.painter().rect_stroke(ic, egui::Rounding::same(1.5), egui::Stroke::new(1.2_f32, ty));
                            let g = truncated_label(ui.painter(), &d, FontId::proportional(12.5), ty, 156.0);
                            ui.painter().galley(egui::pos2(ic.right() + 7.0, rect.center().y - g.size().y * 0.5), g, ty);
                            if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
                            if resp.clicked() { st.doc = Some(d); }
                        }
                    });
                }
            });
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            // MIDDLE: list or graph of checkpoints / revisions
            ui.allocate_ui_with_layout(egui::vec2(392.0, col_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_min_width(392.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ui_text(zh, "大版本与修订点", "Checkpoints & revisions")).size(12.0).color(theme::ink_dim()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let toggle = if st.graph { ui_text(zh, "列表", "List") } else { ui_text(zh, "图形", "Graph") };
                        if kit_btn(ui, "toggle_view", toggle, ButtonKind::Ghost, true) { st.graph = !st.graph; }
                    });
                });
                ui.add_space(6.0);
                if entries.is_empty() {
                    ui.add_space(28.0);
                    ui.label(RichText::new(ui_text(zh,
                        "还没有历史版本。\n保存工程文档，或在「编辑 → 建立快照」创建第一个大版本。",
                        "No history yet.\nSave a project document, or use Edit → Create snapshot.")).color(theme::ink_faint()));
                    return;
                }
                if st.graph {
                    let row_step = 30.0_f32;
                    let content_h = entries.len() as f32 * row_step + 24.0;
                    egui::ScrollArea::vertical().id_salt("tl_graph_v2").auto_shrink([false, false]).show(ui, |ui| {
                        let (resp, p) = ui.allocate_painter(egui::vec2(378.0, content_h), egui::Sense::click());
                        let r = resp.rect;
                        let rail_x = r.left() + 24.0;
                        p.rect_filled(r, egui::Rounding::same(theme::RADIUS_CARD), theme::surface_2());
                        p.line_segment([egui::pos2(rail_x, r.top() + 18.0), egui::pos2(rail_x, r.bottom() - 18.0)], egui::Stroke::new(1.2_f32, theme::line_strong()));
                        let mut hits: Vec<(egui::Pos2, String)> = Vec::new();
                        for (i, e) in entries.iter().enumerate().rev() {
                            let y = r.top() + 18.0 + i as f32 * row_step;
                            let pt = egui::pos2(rail_x, y);
                            let selected = st.selected.as_deref() == Some(e.id.as_str());
                            let col = if e.manual { theme::accent() } else if e.major { theme::ink() } else { theme::ink_dim() };
                            if e.manual {
                                let d = 6.0_f32;
                                p.add(egui::Shape::convex_polygon(vec![pt + egui::vec2(0.0, -d), pt + egui::vec2(d, 0.0), pt + egui::vec2(0.0, d), pt + egui::vec2(-d, 0.0)], col, egui::Stroke::NONE));
                            } else if e.major {
                                p.circle_filled(pt, 5.5, col);
                            } else {
                                p.circle_filled(pt, 4.0, theme::surface_2());
                                p.circle_stroke(pt, 3.2, egui::Stroke::new(1.4_f32, col));
                            }
                            if selected {
                                p.circle_stroke(pt, 10.0, egui::Stroke::new(1.6_f32, theme::accent()));
                                p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 38.0, y - 11.0), egui::vec2(r.width() - 46.0, 22.0)), egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_sel());
                            }
                            let txt = format!("{}  {}", short_time(e.ts_ms), version_title(e, zh));
                            let tc = if selected { theme::ink() } else { theme::ink_dim() };
                            let g = truncated_label(&p, &txt, FontId::proportional(12.5), tc, r.width() - 92.0);
                            p.galley(egui::pos2(rail_x + 16.0, y - g.size().y * 0.5), g, tc);
                            hits.push((pt, e.id.clone()));
                        }
                        if resp.clicked() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                if let Some((_, id)) = hits.into_iter().filter(|(pt, _)| (pt.y - pos.y).abs() <= row_step * 0.5 && pos.x >= rail_x - 14.0).min_by(|a, b| (a.0.y - pos.y).abs().partial_cmp(&(b.0.y - pos.y).abs()).unwrap_or(std::cmp::Ordering::Equal)) {
                                    st.selected = Some(id);
                                }
                            }
                        }
                    });
                } else {
                    egui::ScrollArea::vertical().id_salt("tl_list_v2").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(384.0);
                        for e in entries.iter().rev() {
                            let selected = st.selected.as_deref() == Some(e.id.as_str());
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(384.0, 54.0), egui::Sense::click());
                            let state = kit::state_of(&resp, selected);
                            let fill = if selected { theme::accent_sel() } else { kit::tint(surface, state) };
                            if fill != surface { ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), fill); }
                            if selected { kit::selected_bar(ui.painter(), rect); }
                            // marker
                            let pt = egui::pos2(rect.left() + 20.0, rect.top() + 17.0);
                            let col = if e.manual { theme::accent() } else if e.major { theme::ink() } else { theme::ink_dim() };
                            if e.manual {
                                let d = 5.5_f32;
                                ui.painter().add(egui::Shape::convex_polygon(vec![pt + egui::vec2(0.0, -d), pt + egui::vec2(d, 0.0), pt + egui::vec2(0.0, d), pt + egui::vec2(-d, 0.0)], col, egui::Stroke::NONE));
                            } else if e.major {
                                ui.painter().circle_filled(pt, 4.8, col);
                            } else {
                                ui.painter().circle_stroke(pt, 3.2, egui::Stroke::new(1.4_f32, col));
                            }
                            let title = format!("{}  ·  #{}", version_title(e, zh), e.id.trim_start_matches('0'));
                            let g1 = truncated_label(ui.painter(), &title, FontId::proportional(13.0), theme::ink(), 346.0);
                            ui.painter().galley(egui::pos2(rect.left() + 36.0, rect.top() + 8.0), g1, theme::ink());
                            let sub = format!("{}  ·  {}", format_time(e.ts_ms), stats_line(e, zh));
                            let g2 = truncated_label(ui.painter(), &sub, FontId::proportional(11.5), theme::ink_dim(), 338.0);
                            ui.painter().galley(egui::pos2(rect.left() + 36.0, rect.top() + 30.0), g2, theme::ink_dim());
                            if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
                            if resp.clicked() { st.selected = Some(e.id.clone()); }
                            resp.context_menu(|ui| {
                                ui.set_min_width(170.0);
                                if ui.button(ui_text(zh, "打开预览", "Open preview")).clicked() { st.selected = Some(e.id.clone()); ui.close_menu(); }
                                if e.snapshot_doc.is_none() {
                                    if ui.button(ui_text(zh, "还原到工程…", "Restore project…")).clicked() { st.selected = Some(e.id.clone()); st.pending_restore = Some(e.id.clone()); ui.close_menu(); }
                                }
                                if ui.button(ui_text(zh, "覆盖当前稿…", "Overwrite current draft…")).clicked() { st.selected = Some(e.id.clone()); st.pending_overwrite = Some(e.id.clone()); ui.close_menu(); }
                                if ui.button(ui_text(zh, "删除此版本…", "Delete this version…")).clicked() { st.selected = Some(e.id.clone()); st.pending_delete = Some(e.id.clone()); ui.close_menu(); }
                            });
                        }
                    });
                }
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(10.0);
            // RIGHT: line diff between the historical document and the current draft/disk file
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width().max(240.0), col_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new(ui_text(zh, "修改内容 · 旧 → 当前稿", "Changes · snapshot → current")).size(12.0).color(theme::ink_dim()));
                ui.add_space(6.0);
                let Some(id) = st.selected.clone() else {
                    ui.weak("—");
                    return;
                };
                let docs = store.docs_at(&id).unwrap_or_default();
                let Some(doc) = st.doc.clone().filter(|d| docs.contains(d)) else {
                    ui.label(RichText::new(ui_text(zh, "从左侧选一篇文档查看差异", "Choose a document at left")).color(theme::ink_faint()));
                    return;
                };
                let old = match store.read_doc(&id, &doc) {
                    Ok(Some(bytes)) => String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                    Ok(None) => {
                        ui.label(RichText::new(ui_text(zh, "该版本里还没有这篇文档。", "This document is absent from this revision.")).color(theme::ink_faint()));
                        return;
                    }
                    Err(e) => {
                        ui.label(RichText::new(format!("{}: {e}", ui_text(zh, "历史内容块校验失败", "History block failed integrity check"))).color(theme::danger()));
                        return;
                    }
                };
                let open = app.docs.iter().find(|d| d.path.as_deref().and_then(|p| rel_under(&root, p)).as_deref() == Some(doc.as_str())).or_else(|| app.detached.iter().find(|w| w.doc.path.as_deref().and_then(|p| rel_under(&root, p)).as_deref() == Some(doc.as_str())).map(|w| &w.doc));
                let (cur, source_note) = if let Some(d) = open {
                    (d.buffer.slice(0..d.buffer.len_bytes()).to_string(), if d.dirty { ui_text(zh, "与打开的当前稿（含未保存修改）比较", "against the open draft (including unsaved edits)") } else { ui_text(zh, "与打开的当前稿比较", "against the open draft") })
                } else {
                    match std::fs::read(root.join(doc.replace('/', std::path::MAIN_SEPARATOR_STR))) {
                        Ok(b) => (String::from_utf8_lossy(&b).into_owned(), ui_text(zh, "与磁盘上的当前文件比较", "against the file on disk")),
                        Err(_) => (String::new(), ui_text(zh, "当前工程已无此文件：历史全文视为被删除", "file no longer in the project: all historical lines count as deleted")),
                    }
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("文档  {doc}")).strong().color(theme::ink()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(source_note).size(11.0).color(theme::ink_faint()));
                    });
                });
                ui.add_space(4.0);
                if old == cur {
                    ui.label(RichText::new(ui_text(zh, "与当前稿一致，没有差异。", "Identical to the current draft.")).color(theme::ink_dim()));
                    return;
                }
                let rows = crate::ui::history::line_diff(&old, &cur);
                let added = rows.iter().filter(|r| matches!(r.kind, crate::ui::history::DiffKind::Add)).count();
                let removed = rows.iter().filter(|r| matches!(r.kind, crate::ui::history::DiffKind::Del)).count();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("+{added}")).size(11.5).color(theme::syn_string()));
                    ui.label(RichText::new(format!("-{removed}")).size(11.5).color(theme::danger()));
                    ui.label(RichText::new(if zh { "红底为历史有、当前无；绿底为当前新增。" } else { "Red: removed since snapshot. Green: added since snapshot." }).size(11.0).color(theme::ink_faint()));
                });
                ui.add_space(4.0);
                egui::ScrollArea::both().id_salt("tl_diff_v5").auto_shrink([false, false]).show(ui, |ui| {
                    let font = FontId::monospace(12.5);
                    for row in &rows {
                        let (prefix, fg, bg) = match row.kind {
                            crate::ui::history::DiffKind::Same => ("  ", theme::ink_dim(), Color32::TRANSPARENT),
                            crate::ui::history::DiffKind::Del => ("- ", theme::danger(), theme::mix(surface, theme::danger(), 0.11)),
                            crate::ui::history::DiffKind::Add => ("+ ", theme::syn_string(), theme::mix(surface, theme::syn_string(), 0.13)),
                        };
                        let line = format!("{prefix}{}", row.text.replace('\t', "    "));
                        let g = ctx.fonts(|f| f.layout_no_wrap(line, font.clone(), fg));
                        let w = (g.size().x + 16.0).max(ui.available_width());
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
                        if bg != Color32::TRANSPARENT {
                            ui.painter().rect_filled(rect, egui::Rounding::same(2.0), bg);
                        }
                        ui.painter().galley(egui::pos2(rect.left() + 6.0, rect.top() + (20.0 - g.size().y) * 0.5), g, fg);
                    }
                });
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        if let Some((msg, is_err)) = &st.status {
            let col = if *is_err { theme::danger() } else { theme::ink_dim() };
            ui.horizontal_wrapped(|ui| { ui.label(RichText::new(msg).size(12.0).color(col)); });
        } else {
            ui.label(RichText::new(ui_text(zh, "右键版本可预览、还原、覆盖或删除。所有破坏性操作都需要二次确认。", "Right-click a version to preview, restore, overwrite or delete. Destructive actions need confirmation.")).size(11.5).color(theme::ink_faint()));
        }
    });
    app.timeline_open = open;

    match act {
        Some("create") => match store.create_major(Some(if zh { "手动" } else { "Manual" }.into()))
        {
            Ok(m) => {
                st.selected = Some(m.id.clone());
                st.status = Some((
                    if zh {
                        format!(
                            "已建立手动大版本 {}（{} 个文件发生变化）；计时从这里重新开始。",
                            m.id, m.docs_changed
                        )
                    } else {
                        format!(
                            "Manual major snapshot {} created ({} file(s) changed); the interval restarts now.",
                            m.id, m.docs_changed
                        )
                    },
                    false,
                ));
            }
            Err(e) => {
                st.status = Some((
                    format!("{}: {e}", ui_text(zh, "建立快照失败", "Snapshot failed")),
                    true,
                ))
            }
        },
        _ => {}
    }

    // ---------- second confirmations ----------
    if let Some(id) = st.pending_restore.clone() {
        let mut yes = false;
        let mut cancel = false;
        let title = store
            .meta(&id)
            .map(|m| format!("{} · {}", format_time(m.ts_ms), version_title(&m, zh)))
            .unwrap_or_else(|_| id.clone());
        egui::Window::new(ui_text(zh, "确认还原到工程", "Confirm project restore")).collapsible(false).resizable(false).frame(egui::Frame::window(&ctx.style()).fill(surface)).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.label(RichText::new(title).strong().color(theme::ink()));
            ui.add_space(6.0);
            ui.label(if zh {
                "将把磁盘上的工程文档整体还原到这个版本：该版本里的文档被写回，版本里不存在的受管 Markdown/纯文本会被移除；已打开的干净标签会重新载入，失效标签会关闭。\n\n不会包含未保存的内存修改——如有未保存修改，还原会被拒绝。开始前会自动保存一个「恢复前自动」保护版本。"
            } else {
                "The project's managed text documents on disk will be restored to this version: documents in the version are written back and managed Markdown/plain text absent from it is removed. Clean open tabs reload; stale tabs close.\n\nUnsaved in-memory edits are not included and will block the restore. A protective \"pre-restore\" version is saved first."
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if kit_btn(ui, "confirm_restore", ui_text(zh, "确认还原", "Restore"), ButtonKind::Primary, true) { yes = true; }
                if kit_btn(ui, "cancel_restore", ui_text(zh, "取消", "Cancel"), ButtonKind::Secondary, true) { cancel = true; }
            });
        });
        if cancel {
            st.pending_restore = None;
        }
        if yes {
            st.pending_restore = None;
            let (msg, err) = app.timeline_restore_confirmed(&root, &store, &id);
            st.status = Some((msg, err));
            st.doc = None;
        }
    }
    if let Some(id) = st.pending_overwrite.clone() {
        let mut yes = false;
        let mut cancel = false;
        egui::Window::new(ui_text(zh, "确认覆盖当前稿", "Confirm overwrite")).collapsible(false).resizable(false).frame(egui::Frame::window(&ctx.style()).fill(surface)).show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.label(if zh {
                format!("将用版本 {id} 的正文替换当前打开的内存稿。\n\n未保存的修改会被替换（多数情况下可用 Ctrl+Z 撤销这次覆盖）；磁盘文件在 Ctrl+S 之前不会改变。\n若只想恢复整个工程，请改用「还原到工程」。")
            } else {
                format!("Replace the active in-memory draft with the text from version {id}.\n\nUnsaved edits are replaced (Ctrl+Z normally undoes this overwrite). The file on disk is untouched until Ctrl+S.\nUse \"Restore project\" to restore the whole project instead.")
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if kit_btn(ui, "confirm_overwrite", ui_text(zh, "确认覆盖当前稿", "Overwrite draft"), ButtonKind::Primary, true) { yes = true; }
                if kit_btn(ui, "cancel_overwrite", ui_text(zh, "取消", "Cancel"), ButtonKind::Secondary, true) { cancel = true; }
            });
        });
        if cancel {
            st.pending_overwrite = None;
        }
        if yes {
            st.pending_overwrite = None;
            let (msg, err) = app.timeline_overwrite_confirmed(&root, &store, &id);
            st.status = Some((msg, err));
        }
    }
    if let Some(id) = st.pending_delete.clone() {
        let mut yes = false;
        let mut cancel = false;
        egui::Window::new(ui_text(zh, "确认删除版本", "Delete version")).collapsible(false).resizable(false).frame(egui::Frame::window(&ctx.style()).fill(surface)).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(if zh {
                format!("删除版本 {id}？\n\n未被其他版本引用的内容块会一并回收；此操作不可撤销。")
            } else {
                format!("Delete version {id}?\n\nContent blocks not referenced by any other version are collected. This cannot be undone.")
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if kit_btn(ui, "confirm_delete", ui_text(zh, "删除", "Delete"), ButtonKind::Primary, true) { yes = true; }
                if kit_btn(ui, "cancel_delete", ui_text(zh, "取消", "Cancel"), ButtonKind::Secondary, true) { cancel = true; }
            });
        });
        if cancel {
            st.pending_delete = None;
        }
        if yes {
            st.pending_delete = None;
            match store.delete_version(&id) {
                Ok(true) => {
                    if st.selected.as_deref() == Some(id.as_str()) {
                        st.selected = store
                            .list()
                            .ok()
                            .and_then(|l| l.last().map(|e| e.id.clone()));
                        st.doc = None;
                    }
                    st.status = Some((
                        ui_text(
                            zh,
                            "已删除版本并回收无引用内容块。",
                            "Version deleted; unreachable blocks collected.",
                        )
                        .into(),
                        false,
                    ));
                }
                Ok(false) => {
                    st.status = Some((
                        format!(
                            "{}: {id}",
                            ui_text(zh, "版本已不存在", "Version no longer exists")
                        ),
                        true,
                    ))
                }
                Err(e) => {
                    st.status = Some((
                        format!("{}: {e}", ui_text(zh, "删除失败", "Delete failed")),
                        true,
                    ))
                }
            }
        }
    }
    set_state(ctx, st);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamps_render_as_readable_cst_dates() {
        // 2026-12-29 07:10:00 UTC == 15:10 in UTC+8
        assert_eq!(format_time(1_798_528_200_000), "2026-12-29 15:10");
        assert_eq!(format_time(0), "1970-01-01 08:00");
        assert_eq!(short_time(1_798_528_200_000), "12-29 15:10");
    }
}
