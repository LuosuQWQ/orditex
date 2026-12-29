pub mod a11y;
pub mod clear_data;
pub mod appearance;
pub mod about;
pub mod update_check;
pub mod collection;
pub mod corkboard;
pub mod editor;
pub mod findbar;
pub mod history;
pub mod glass;
pub mod health;
pub mod imageblock;
pub mod inspector;
pub mod kit;
pub mod mentions;
pub mod motion;
pub mod new_project;
pub mod palette;
pub mod prefs;
pub mod project_search;
pub mod replace;
pub mod saved;
pub mod scroll;
pub mod sidebar;
pub mod snap_drag;
pub mod stats;
pub mod statusbar;
pub mod tabs;
pub mod toolbar;
pub mod titlebar;
pub mod toast;
pub mod trash;
pub mod timeline;
pub mod welcome;

/// 历史占用大小的简短可读格式（小于 1 MB 用 KB，其余用 MB）。
pub fn format_kb_or_mb(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(if bytes > 0 { 1.0 } else { 0.0 }))
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}


