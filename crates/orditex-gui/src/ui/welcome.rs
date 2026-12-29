//! 极简欢迎页（产品批一/批三）：标题 +「新建文本」「新建工程…」两个主操作；下方低调的最近工程/最近文件卡片区。
//! 欢迎态时 app.draw_window 仍隐藏侧栏、把手、标签栏、工具栏、状态栏，起页像纯文本编辑器。

use eframe::egui::{self, accesskit::Role, Align2, Color32, FontFamily, FontId, Pos2, Rect, Sense, Vec2};
use eframe::egui::text::LayoutJob;

use crate::app::OrditexApp;
use crate::theme;
use crate::ui::{a11y, kit, motion};

/// 欢迎页最近卡片本帧命中（用例与截图脚本共用；path 原样用于打开）。
#[derive(Clone, Debug, PartialEq)]
pub struct RecentCardHit {
    pub project: bool,
    pub path: String,
    pub rect: Rect,
}

#[derive(Clone, Debug)]
pub struct WelcomeState {
    pub scroll: f32,
    pub content_h: f32,
    pub view: Rect,
    pub new_text_hit: Rect,
    pub new_project_hit: Rect,
    /// 批 B：最近工程/最近文件卡片动态命中（空=未显示/无条目）。
    pub cards: Vec<RecentCardHit>,
    /// 卡片实际画出的最近工程/最近文件数量（可断言独立开关）。
    pub shown_projects: usize,
    pub shown_files: usize,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self { scroll: 0.0, content_h: 0.0, view: Rect::NOTHING, new_text_hit: Rect::NOTHING, new_project_hit: Rect::NOTHING, cards: Vec::new(), shown_projects: 0, shown_files: 0 }
    }
}

pub fn title_text(_zh: bool) -> &'static str { "Orditex" }
pub fn new_text_label(zh: bool) -> &'static str { if zh { "新建文本" } else { "New text" } }
pub fn new_project_label(zh: bool) -> &'static str { if zh { "新建工程…" } else { "New project…" } }
pub fn recent_projects_heading(zh: bool) -> &'static str { if zh { "最近工程" } else { "Recent projects" } }
pub fn recent_files_heading(zh: bool) -> &'static str { if zh { "最近文件" } else { "Recent files" } }

/// 超长路径中间省略（保留开头盘符/上级与末尾目录名），短串原样。按 Unicode char 计数，不切坏多字节。
pub fn elide_middle(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 { return s.to_string(); }
    let head = (max_chars - 1) * 2 / 5;
    let tail = max_chars - 1 - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

fn paint_elided(p: &egui::Painter, text: &str, font: FontId, color: Color32, pos: Pos2, max_w: f32) {
    if max_w <= 4.0 { return; }
    let mut job = LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(8.0));
    let g = p.layout_job(job);
    p.galley(pos, g, color);
}

fn paint_card_icon(p: &egui::Painter, c: Pos2, project: bool, color: Color32) {
    let st = egui::Stroke::new(1.15_f32, color);
    if project {
        // 小文件夹：两段圆角轮廓，低对比、不用 emoji。
        let body = Rect::from_center_size(Pos2::new(c.x, c.y + 1.0), Vec2::new(13.0, 9.0));
        p.rect_stroke(body, egui::Rounding::same(1.6), st);
        p.line_segment([Pos2::new(c.x - 5.0, c.y - 4.0), Pos2::new(c.x + 0.5, c.y - 4.0)], st);
        p.line_segment([Pos2::new(c.x - 5.0, c.y - 4.0), Pos2::new(c.x - 5.0, c.y - 2.5)], st);
        p.line_segment([Pos2::new(c.x + 0.5, c.y - 4.0), Pos2::new(c.x + 2.5, c.y - 2.5)], st);
    } else {
        // 小纸页：圆角外框 + 两条短墨线。
        let page = Rect::from_center_size(c, Vec2::new(10.0, 13.0));
        p.rect_stroke(page, egui::Rounding::same(1.6), st);
        p.line_segment([Pos2::new(c.x - 2.4, c.y - 1.5), Pos2::new(c.x + 2.4, c.y - 1.5)], st);
        p.line_segment([Pos2::new(c.x - 2.4, c.y + 1.5), Pos2::new(c.x + 1.0, c.y + 1.5)], st);
    }
}

/// 画极简欢迎页。返回 false = 本帧刚点了「新建文本」或已从最近卡片打开文档/工程，调用方立刻接着画编辑区。
pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) -> bool {
    let ctx = ui.ctx().clone();
    let zh = app.lang == crate::i18n::Lang::Zh;
    // 批 B：最近列表仅过滤真实存在的项；缺失目录/文件从内存列表移除（生产持久列表随 prune 重写）。
    let before_p = app.recent.len();
    app.recent.retain(|r| std::path::Path::new(&r.path).is_dir());
    if app.persist_to_disk && app.recent.len() != before_p {
        let _ = crate::session::prune_missing();
        app.recent = crate::session::load_recent();
    }
    let before_f = app.recent_files.len();
    app.recent_files.retain(|r| std::path::Path::new(&r.path).is_file());
    if app.persist_to_disk && app.recent_files.len() != before_f {
        let _ = crate::recent_files::prune_missing();
        app.recent_files = crate::recent_files::load_recent();
    }
    let show_p = app.config.show_recent_projects;
    let show_f = app.config.show_recent_files;
    let projects: Vec<(String, String)> = if show_p {
        app.recent.iter().filter(|r| std::path::Path::new(&r.path).is_dir()).take(6).map(|r| {
            let title = if r.title.trim().is_empty() { std::path::Path::new(&r.path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| r.path.clone()) } else { r.title.clone() };
            (title, r.path.clone())
        }).collect()
    } else { Vec::new() };
    let files: Vec<(String, String, String)> = if show_f {
        app.recent_files.iter().filter(|r| std::path::Path::new(&r.path).is_file()).take(crate::recent_files::RECENT_FILES_MAX).map(|r| {
            let p = std::path::Path::new(&r.path);
            let name = if r.title.trim().is_empty() { p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| r.path.clone()) } else { r.title.clone() };
            let dir = if r.dir.trim().is_empty() { p.parent().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { r.dir.clone() };
            (name, dir, r.path.clone())
        }).collect()
    } else { Vec::new() };

    let card_ids: Vec<egui::Id> = projects.iter().map(|(_, p)| egui::Id::new(("welcome_recent_card", true, p.as_str()))).chain(files.iter().map(|(_, _, p)| egui::Id::new(("welcome_recent_card", false, p.as_str())))).collect();
    // 极简欢迎页仍像文稿纸：没点按钮/卡片、焦点也不在控件上时直接键入/粘贴/退格 → 立刻收起欢迎页，同帧把输入交给编辑器。
    let on_control = matches!(ctx.memory(|m| m.focused()), Some(id) if id == egui::Id::new("welcome_new_text") || id == egui::Id::new("welcome_new_project") || card_ids.contains(&id));
    let typing = ctx.input(|i| i.events.iter().any(|e| match e {
        egui::Event::Text(t) => !t.is_empty(),
        egui::Event::Key { pressed: true, key, .. } => match key {
            egui::Key::Enter | egui::Key::Space => !on_control,
            egui::Key::Backspace => true,
            _ => false,
        },
        egui::Event::Paste(t) => !t.is_empty(),
        _ => false,
    }));
    if typing {
        app.welcome_begin_file_mode();
        app.doc_mut().show_welcome = false;
        return false;
    }

    let btn_w = 188.0_f32;
    let btn_h = 42.0_f32;
    let gap = 12.0_f32;
    // 720 宽的竖窗仍横排；更窄（如 640）竖排居中。
    let horizontal = rect.width() >= 700.0;
    let total_btns_h = if horizontal { btn_h } else { btn_h * 2.0 + gap };
    // ---- 一条共同内容栏：上方按钮组与下方最近卡共用左右两条竖向栅格线 ----
    let col_w = if horizontal { btn_w * 2.0 + gap } else { btn_w };
    let col_left = rect.center().x - col_w * 0.5;
    let col_center_x = rect.center().x;
    // ---- 纵向节奏：预算与绘制共用同一组常量，state.content_h 与 cursor_y 推进严格一致 ----
    let heading_h = 36.0_f32;
    let heading_gap = 26.0_f32;
    let after_btns_gap = 30.0_f32;
    let card_h = 54.0_f32;
    let card_gap = 10.0_f32;
    let sec_head_h = 20.0_f32;
    let sec_head_gap = 8.0_f32;
    let sec_gap = 20.0_f32;
    let cards_h = |n: usize| if n == 0 { 0.0 } else { n as f32 * card_h + (n - 1) as f32 * card_gap };
    let sec_h = |n: usize| if n == 0 { 0.0 } else { sec_head_h + sec_head_gap + cards_h(n) };
    let section_count = (!projects.is_empty() as usize) + (!files.is_empty() as usize);
    let content_h = heading_h + heading_gap + total_btns_h
        + if section_count > 0 { after_btns_gap } else { 0.0 }
        + sec_h(projects.len()) + sec_h(files.len())
        + if section_count > 1 { sec_gap * (section_count as f32 - 1.0) } else { 0.0 };
    // 滚轮（仅内容超出时）：欢迎页仍只有这一块极简区域；卡片区超出可滚，不把主按钮滚丢。
    let max_scroll = (content_h + 32.0 - rect.height()).max(0.0);
    let pointer_in = ctx.input(|i| i.pointer.hover_pos().map(|p| rect.contains(p)).unwrap_or(false));
    if pointer_in {
        let dy = ctx.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 { app.welcome.scroll = (app.welcome.scroll - dy).clamp(0.0, max_scroll); }
    }
    let scroll = app.welcome.scroll.clamp(0.0, max_scroll);
    let mut state = WelcomeState { scroll, content_h, view: rect, ..Default::default() };
    let top = (rect.top() + (rect.height() - content_h) * 0.38).max(rect.top() + 20.0) - scroll;
    let p = ui.painter_at(rect);
    p.text(Pos2::new(col_center_x, top + heading_h * 0.5), Align2::CENTER_CENTER, title_text(zh), FontId::new(29.5, FontFamily::Proportional), theme::ink());
    let row_top = top + heading_h + heading_gap;
    let (text_rect, project_rect) = if horizontal {
        let left = col_left;
        (Rect::from_min_size(Pos2::new(left, row_top), Vec2::new(btn_w, btn_h)), Rect::from_min_size(Pos2::new(left + btn_w + gap, row_top), Vec2::new(btn_w, btn_h)))
    } else {
        let left = col_center_x - btn_w * 0.5;
        (Rect::from_min_size(Pos2::new(left, row_top), Vec2::new(btn_w, btn_h)), Rect::from_min_size(Pos2::new(left, row_top + btn_h + gap), Vec2::new(btn_w, btn_h)))
    };
    let font = FontId::new(14.5, FontFamily::Proportional);
    let text_label = new_text_label(zh);
    let project_label = new_project_label(zh);
    let r1 = kit::button(ui, text_rect, kit::Button { id: egui::Id::new("welcome_new_text"), label: text_label, kind: kit::ButtonKind::Primary, on: theme::paper(), enabled: true, busy: None, a11y: text_label, font: font.clone() });
    let r2 = kit::button(ui, project_rect, kit::Button { id: egui::Id::new("welcome_new_project"), label: project_label, kind: kit::ButtonKind::Secondary, on: theme::paper(), enabled: true, busy: None, a11y: project_label, font });
    let click_text = kit::activated(ui, &r1);
    let click_project = kit::activated(ui, &r2);
    state.new_text_hit = text_rect;
    state.new_project_hit = project_rect;

    // ---- 低调纸墨卡片：单列通栏，宽严格等于 col_w，左右缘与上方按钮组两条竖线对齐。 ----
    let mut clicked_card: Option<(bool, String)> = None;
    let mut cursor_y = row_top + total_btns_h + if section_count > 0 { after_btns_gap } else { 0.0 };
    let draw_section = |heading: &str, is_project: bool, items: &[(String, String, String)], cursor_y: &mut f32, state: &mut WelcomeState, clicked_card: &mut Option<(bool, String)>| {
        if items.is_empty() { return; }
        p.text(Pos2::new(col_left + 2.0, *cursor_y + sec_head_h * 0.5), Align2::LEFT_CENTER, heading, FontId::new(12.0, FontFamily::Proportional), theme::ink_dim());
        *cursor_y += sec_head_h + sec_head_gap;
        for (idx, (title, sub, path)) in items.iter().enumerate() {
            let cr = Rect::from_min_size(Pos2::new(col_left, *cursor_y + idx as f32 * (card_h + card_gap)), Vec2::new(col_w, card_h));
            state.cards.push(RecentCardHit { project: is_project, path: path.clone(), rect: cr });
            if cr.bottom() < rect.top() - 2.0 || cr.top() > rect.bottom() + 2.0 { continue; }
            let id = egui::Id::new(("welcome_recent_card", is_project, path.as_str()));
            let full_name = if is_project { format!("{}，{}", title, path) } else { format!("{}，{}", title, sub) };
            let focus_name = full_name.clone();
            let resp = a11y::interact_with(ui, cr, id, Sense::click(), Role::Button, full_name.as_str(), |_| {})
                .on_hover_text(if is_project { path.clone() } else { format!("{} — {}", title, sub) });
            let focused = resp.has_focus() || resp.is_pointer_button_down_on() || resp.hovered();
            if resp.hovered() || resp.is_pointer_button_down_on() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
            let _ = focus_name;
            let ink = theme::ink();
            let target = if resp.has_focus() { theme::accent_wash() } else if resp.is_pointer_button_down_on() { theme::mix(theme::surface(), ink, 0.12) } else if resp.hovered() { theme::mix(theme::surface(), ink, 0.07) } else { theme::surface() };
            let bg = if resp.has_focus() { motion::snap_color(&ctx, id.with("card_bg"), target) } else { motion::color(&ctx, id.with("card_bg"), target, motion::TICK) };
            p.rect_filled(cr, egui::Rounding::same(theme::RADIUS_CARD), bg);
            if resp.has_focus() { kit::focus_bar(&p, cr); }
            let icon_col = if focused { theme::ink_dim() } else { theme::ink_faint() };
            paint_card_icon(&p, Pos2::new(cr.left() + 19.0, cr.center().y), is_project, icon_col);
            let tx = cr.left() + 36.0;
            let tw = (cr.right() - 12.0 - tx).max(20.0);
            paint_elided(&p, title, FontId::new(13.0, FontFamily::Proportional), theme::ink(), Pos2::new(tx, cr.top() + 10.0), tw);
            let sub_shown = elide_middle(sub, 46);
            paint_elided(&p, &sub_shown, FontId::new(11.0, FontFamily::Proportional), theme::ink_faint(), Pos2::new(tx, cr.top() + 31.0), tw);
            if kit::activated(ui, &resp) { *clicked_card = Some((is_project, path.clone())); }
        }
        *cursor_y += cards_h(items.len());
    };
    let proj_items: Vec<(String, String, String)> = projects.iter().map(|(t, p)| (t.clone(), p.clone(), p.clone())).collect();
    let file_items: Vec<(String, String, String)> = files.clone();
    draw_section(recent_projects_heading(zh), true, &proj_items, &mut cursor_y, &mut state, &mut clicked_card);
    if !proj_items.is_empty() && !file_items.is_empty() { cursor_y += sec_gap; }
    draw_section(recent_files_heading(zh), false, &file_items, &mut cursor_y, &mut state, &mut clicked_card);
    debug_assert!(((cursor_y - top) - content_h).abs() < 0.1, "content_h {} 应与实际游标推进 {} 一致", content_h, cursor_y - top);
    state.shown_projects = projects.len();
    state.shown_files = files.len();
    app.welcome = state;

    if click_project {
        app.new_project(&ctx);
        return true;
    }
    if click_text {
        app.welcome_begin_file_mode();
        app.new_doc_from_template(crate::templates::TemplateKind::Blank);
        return false;
    }
    if let Some((is_project, path)) = clicked_card {
        if is_project {
            app.open_recent(&path);
            let opened = app.project.is_some() && !app.doc().show_welcome;
            return !opened;
        } else if std::path::Path::new(&path).is_file() {
            app.open_any(std::path::PathBuf::from(&path));
            return app.doc().show_welcome;
        } else {
            // 绘制前刚过滤过但仍缺失（竞态）：可见错误 + 移除内存条目，不崩。
            app.last_error = Some(if zh { format!("最近文件已不存在：{}", path) } else { format!("Recent file no longer exists: {}", path) });
            app.recent_files.retain(|r| r.path != path);
            if app.persist_to_disk { let _ = crate::recent_files::prune_missing(); app.recent_files = crate::recent_files::load_recent(); }
            return true;
        }
    }
    true
}
