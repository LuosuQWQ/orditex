//! 首选项窗口（Ctrl+,）与导入降级报告窗口。

use eframe::egui;
use crate::app::OrditexApp;
use crate::config::HotExit;
use crate::theme;

/// 首选项面板里所有 egui 自带控件用的样式：**唯一来源**是 `theme::visuals()`。
///
/// ComboBox / Slider / selectable_label / radio 都吃这一套，面板里不许再有自己的
/// 颜色（用户报的"蓝/灰色块"就是 egui 默认视觉漏出来的，见 docs/31）。
pub fn themed_style(ctx: &egui::Context) -> egui::Style {
    let mut st = (*ctx.style()).clone();
    st.visuals = crate::theme::visuals();
    st
}

pub fn draw_prefs(ctx: &egui::Context, app: &mut OrditexApp) {
    if std::env::var("ORDITEX_PREFS_LOG").is_ok() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-prefs.log") {
            let _ = writeln!(f, "draw_prefs called open={}", app.prefs_open);
        }
    }
    let mid = egui::Id::new("prefs_dialog_enter");
    if !app.prefs_open {
        clear_font_menu(ctx);
        crate::ui::motion::reset_enter(ctx, mid);
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）。
    app.replay_keys_for(crate::app::ModalLayer::Prefs, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut open = app.prefs_open;
    let mut changed = false;
    let page_id = egui::Id::new("f43_prefs_page");
    // Esc = 关闭；但拾色浮层开着时 Esc 只收拾色盘（由 appearance 消费），不关整个设置；IME 组合期不抢 Esc。
    let picker_open = crate::ui::appearance::picker_open(ctx);
    if !picker_open && !crate::ui::appearance::preset_form_open(ctx) && !font_menu_is_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }

    // 用 Area + Frame，不用 egui::Window —— 实测 Window 在我们的绘制顺序里画不出来
    let screen = ctx.screen_rect();
    let w = (screen.width() - 24.0).clamp(320.0, crate::ui::appearance::MAX_W);
    // 面板最多吃到窗口高度的 88%，上下居中；矮窗（640×420）内容滚动，底栏始终在窗内。
    // （留 12pt 上下呼吸，1280×800 时刚好能一眼看到「自定四色」开头，其余靠滚轮。）
    let max_h = (screen.height() * 0.88).max(160.0).min((screen.height() - 24.0).max(160.0));
    let top = ((screen.height() - max_h) * 0.5).max(4.0);
    let inner_w = w - 32.0;
    let mut page: u8 = ctx.data(|d| d.get_temp::<u8>(page_id).unwrap_or(0)).min(3);
    // L4 设置：与新建工程同族，220ms settle 纯透明度淡入，不缩放/不位移，控件首帧即可命中。
    let dlg_alpha = crate::ui::motion::enter(ctx, mid, true, crate::ui::motion::CALM);
    // 模态遮罩：设置开着时，下面正文的指针事件不该穿透（点外面不关——四色草稿可能还没提交）
    let _ = crate::ui::kit::modal_scrim(ctx, "prefs_scrim", dlg_alpha);
    egui::Area::new(egui::Id::new("prefs"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + top))
        .show(ctx, |ui| {
            ui.set_opacity(dlg_alpha);
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(16.0))
                .show(ui, |ui| {
                    // 面板里所有 egui 自带控件（ComboBox / Slider / selectable_label / radio）都按 8 令牌那套画。
                    ui.set_style(themed_style(ctx));
                    ui.set_width(inner_w);
                    let p = ui.painter().clone();

                    // ---- 标题行：设置 + 右上角 ×（kit 图标幽灵，24×24，有键盘焦点态） ----------------
                    ui.horizontal(|ui| {
                        let title_g = p.layout_no_wrap(if zh { "设置" } else { "Settings" }.to_string(), egui::FontId::new(15.0, egui::FontFamily::Proportional), theme::ink());
                        let (tr, _) = ui.allocate_exact_size(egui::vec2(title_g.size().x + 6.0, 24.0), egui::Sense::hover());
                        p.galley(egui::pos2(tr.left(), tr.center().y - title_g.size().y * 0.5), title_g, theme::ink());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (rect, allocated) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                            let x_name = if zh { "关闭设置" } else { "Close settings" };
                            let resp = crate::ui::kit::icon_button(
                                ui,
                                rect,
                                allocated.id,
                                "×",
                                egui::FontId::new(17.0, egui::FontFamily::Proportional),
                                theme::surface(),
                                true,
                                x_name,
                            );
                            if crate::ui::kit::activated(ui, &resp) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    // ---- 分类胶囊：外观 / 字体与字号 / 语言与启动 / 保存与恢复；窄窗自动折两行 ----
                    let labels: [&str; 4] = if zh {
                        ["外观", "字体与字号", "语言与启动", "保存与恢复"]
                    } else {
                        ["Appearance", "Fonts & size", "Language & startup", "Saving & recovery"]
                    };
                    let tab_font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                    let widths: Vec<f32> = labels
                        .iter()
                        .map(|l| {
                            let tw = p.layout_no_wrap(l.to_string(), tab_font.clone(), theme::ink()).size().x;
                            (tw + crate::ui::kit::CAPSULE_DOT + crate::ui::kit::CAPSULE_DOT_GAP + 28.0).max(64.0)
                        })
                        .collect();
                    let mut placed: Vec<(f32, f32, f32)> = Vec::with_capacity(4);
                    let (mut tx, mut ty) = (0.0_f32, 0.0_f32);
                    for tw in &widths {
                        if tx > 0.0 && tx + *tw > inner_w {
                            tx = 0.0;
                            ty += 28.0 + 8.0;
                        }
                        placed.push((tx, ty, *tw));
                        tx += *tw + 8.0;
                    }
                    let tabs_h = ty + 28.0;
                    let (_, tabs_rect) = ui.allocate_space(egui::vec2(inner_w, tabs_h));
                    for (i, (l, (px, py, pw))) in labels.iter().zip(placed.iter()).enumerate() {
                        let rect = egui::Rect::from_min_size(egui::pos2(tabs_rect.left() + *px, tabs_rect.top() + *py), egui::vec2(*pw, 28.0));
                        let resp = crate::ui::kit::capsule(
                            ui,
                            rect,
                            egui::Id::new(("f43_prefs_tab", i)),
                            l,
                            page as usize == i,
                            theme::surface(),
                            true,
                            eframe::egui::accesskit::Role::Tab,
                            l,
                        );
                        if crate::ui::kit::activated(ui, &resp) {
                            page = i as u8;
                        }
                    }
                    ui.add_space(8.0);

                    if page != 1 { clear_font_menu(ctx); }
                    // ---- 内容区：只滚当前页；标题/分类/底栏固定 ----
                    let frame_inner_max = max_h - 32.0;
                    let content_max_h = (frame_inner_max - 24.0 - 8.0 - tabs_h - 8.0 - 8.0 - 50.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt("f43_prefs_content")
                        .auto_shrink([false, true])
                        .max_height(content_max_h)
                        .show(ui, |ui| {
                            ui.set_width(inner_w);
                            match page {
                                0 => crate::ui::appearance::draw_page(ui, app, ctx, zh, inner_w),
                                1 => prefs_page_fonts(ui, app, zh, &mut changed),
                                2 => prefs_page_language_startup(ui, app, zh, &mut changed),
                                _ => prefs_page_save_recover(ui, app, zh, &mut changed),
                            }
                        });
                    ui.add_space(8.0);

                    // ---- 底栏：保存 / 恢复默认；配置路径单独一行、限宽省略、可选中复制、悬停看完整路径 ----
                    ui.horizontal(|ui| {
                        if ui.button(if zh { "保存" } else { "Save" }).clicked() {
                            app.persist_config();
                        }
                        if ui.button(if zh { "恢复默认" } else { "Reset" }).clicked() {
                            let keep_lang = app.config.lang.clone();
                            app.config = crate::config::Config::default();
                            app.config.lang = keep_lang;
                            app.zoom = app.config.zoom;
                            app.hot_exit = app.config.hot_exit != HotExit::Off;
                            app.apply_view_prefs_for_current_mode();
                            // P5：恢复默认也要把运行时主题/明暗/外观草稿一起复位（以前只改 config，屏幕不变到重启）。
                            crate::ui::appearance::clear_state(ctx);
                            theme::set_mode(app.config.theme_mode());
                            theme::apply_config(&app.config);
                            theme::apply(ctx);
                            crate::win::set_border_color("orditex");
                            ctx.request_repaint();
                            page = 0;
                            changed = true;
                        }
                    });
                    ui.add_space(3.0);
                    let full_path = crate::config::Config::path().map(|p| p.display().to_string()).unwrap_or_default();
                    if !full_path.is_empty() {
                        ui.allocate_ui_with_layout(egui::vec2(inner_w, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_width(inner_w);
                            ui.set_max_width(inner_w);
                            let resp = ui.add(
                                egui::Label::new(egui::RichText::new(&full_path).size(10.5).color(theme::ink_faint()))
                                    .truncate()
                                    .selectable(true),
                            );
                            resp.on_hover_text(full_path.clone());
                        });
                    }
                });
        });

    if ctx.data(|d| d.get_temp::<u8>(page_id)) != Some(page) {
        ctx.data_mut(|d| d.insert_temp(page_id, page));
    }
    if changed {
        // 改完立刻落盘：用户不会记得再点保存（写不进去要弹提示，ST-11）
        app.persist_config();
        // 字体选择/字号立刻生效（egui 允许随时 set_fonts）。预览样例只取当前打开的可见行。
        let cjk = if app.config.font_cjk.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_cjk)) };
        let latin = if app.config.font_latin.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_latin)) };
        let previews = visible_font_preview_paths(ctx);
        crate::fonts::install_tuned_with_previews(ctx, cjk.as_deref(), latin.as_deref(), &previews);
        let key = format!("{:?}|{:?}|{:?}", cjk, latin, previews);
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(FONT_INSTALL_KEY), key));
    }
    // Preview fonts are submitted at end-of-frame so egui applies the new definitions and the registered path slots together on the next frame.
    if open { ensure_prefs_fonts(ctx, app); }
    if !open {
        app.prefs_open = false;
        clear_font_menu(ctx);
        // 每次关闭设置清掉页签选择与外观草稿/拾色态：下次打开回到「外观」页、从当前生效四色重建。
        ctx.data_mut(|d| d.remove::<u8>(page_id));
        crate::ui::appearance::clear_state(ctx);
        // Drop preview-only font faces once settings are closed; keep only the real UI/body fonts.
        ensure_prefs_fonts(ctx, app);
    }
}
// ============================================================ 批 D：kit 风格受控字体下拉（纸面/细边/阴影/动画/键盘/滚动/a11y）
const FONT_MENU_STATE: &str = "orditex_font_menu_state_v1";
const FONT_ROW_H: f32 = 30.0;
const FONT_MAX_ROWS: usize = 7;
const FONT_FIELD_H: f32 = 32.0;

#[derive(Clone, Debug)]
struct FontMenuState {
    open: Option<&'static str>,
    /// Type-to-filter query; cleared whenever a dropdown opens or closes.
    query: String,
    active: usize,
    scroll: f32,
    anchor: egui::Rect,
    popup: egui::Rect,
}
impl Default for FontMenuState { fn default() -> Self { Self { open: None, query: String::new(), active: 0, scroll: 0.0, anchor: egui::Rect::NOTHING, popup: egui::Rect::NOTHING } } }
fn font_menu_state(ctx: &egui::Context) -> FontMenuState { ctx.data(|d| d.get_temp::<FontMenuState>(egui::Id::new(FONT_MENU_STATE)).unwrap_or_default()) }
fn set_font_menu_state(ctx: &egui::Context, st: FontMenuState) { ctx.data_mut(|d| d.insert_temp(egui::Id::new(FONT_MENU_STATE), st)); }
fn font_menu_enter_id(id: &'static str) -> egui::Id { egui::Id::new(("font_menu_enter", id)) }
pub fn font_menu_is_open(ctx: &egui::Context) -> bool { font_menu_state(ctx).open.is_some() }
fn close_font_menu(ctx: &egui::Context, st: &mut FontMenuState) { if let Some(id) = st.open.take() { crate::ui::motion::reset_enter(ctx, font_menu_enter_id(id)); } st.query.clear(); st.active = 0; st.scroll = 0.0; st.popup = egui::Rect::NOTHING; }
fn font_matches(label: &str, path: &std::path::Path, query: &str) -> bool { let q = query.trim().to_lowercase(); q.is_empty() || label.to_lowercase().contains(&q) || path.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase().contains(&q) }
const FONT_INSTALL_KEY: &str = "orditex_fonts_install_key_v2";

/// 当前字体下拉里真正可见的行（不含 Auto）：只为这些行加载样例字体，随滚动替换。
fn visible_font_preview_paths(ctx: &egui::Context) -> Vec<std::path::PathBuf> {
    let st = font_menu_state(ctx);
    let Some(id) = st.open else { return Vec::new(); };
    let options: Vec<(String, std::path::PathBuf)> = crate::fonts::selectable_font_files().into_iter().filter(|(label, path)| font_matches(label, path, &st.query)).collect();
    let rows = options.len() + 1;
    let visible = rows.min(FONT_MAX_ROWS).max(1);
    let first = (st.scroll / FONT_ROW_H).floor().max(0.0) as usize;
    let mut out = Vec::new();
    for idx in first..(first + visible).min(rows) {
        if idx > 0 { if let Some((_, path)) = options.get(idx - 1) { out.push(path.clone()); } }
    }
    out
}

fn ensure_prefs_fonts(ctx: &egui::Context, app: &OrditexApp) {
    let cjk = if app.config.font_cjk.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_cjk)) };
    let latin = if app.config.font_latin.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_latin)) };
    let previews = visible_font_preview_paths(ctx);
    let key = format!("{:?}|{:?}|{:?}", cjk, latin, previews);
    let id = egui::Id::new(FONT_INSTALL_KEY);
    if ctx.data(|d| d.get_temp::<String>(id).as_deref() == Some(key.as_str())) { return; }
    crate::fonts::install_tuned_with_previews(ctx, cjk.as_deref(), latin.as_deref(), &previews);
    ctx.data_mut(|d| d.insert_temp(id, key));
}

fn clear_font_menu(ctx: &egui::Context) { let mut st = font_menu_state(ctx); close_font_menu(ctx, &mut st); st.anchor = egui::Rect::NOTHING; set_font_menu_state(ctx, st); }

fn font_scroll_to_active(st: &mut FontMenuState, rows: usize) {
    let visible_rows = rows.min(FONT_MAX_ROWS).max(1);
    let top = st.active as f32 * FONT_ROW_H;
    let bottom = top + FONT_ROW_H;
    let view_h = visible_rows as f32 * FONT_ROW_H;
    if top < st.scroll { st.scroll = top; }
    if bottom > st.scroll + view_h { st.scroll = bottom - view_h; }
    let max_scroll = (rows as f32 * FONT_ROW_H - view_h).max(0.0);
    st.scroll = st.scroll.clamp(0.0, max_scroll);
}

/// 自绘字体选择器：按钮 surface_2/细边/hover 淡墨/focus accent_wash；弹层 surface+细边+shadow、最多7行可滚动、
/// QUICK 淡入+4pt 落位（Off 即时）、键盘 Up/Down/Enter/Esc、点外关闭、a11y ComboBox/ListBoxOption。
fn font_select(ui: &mut egui::Ui, ctx: &egui::Context, id: &'static str, field_label: &str, selected: Option<&std::path::Path>, all_options: &[(String, std::path::PathBuf)], zh: bool) -> Option<Option<std::path::PathBuf>> {
    let mut st = font_menu_state(ctx);
    // Type-to-filter: when open, ordinary text events edit the query; Backspace removes one character.
    if st.open == Some(id) {
        let events = ctx.input(|i| i.events.clone());
        let mut edited = false;
        for ev in events {
            match ev {
                egui::Event::Text(t) if !t.is_empty() && !t.chars().any(|c| c.is_control()) => { st.query.push_str(&t); edited = true; }
                egui::Event::Paste(t) => { st.query.extend(t.chars().filter(|c| !c.is_control())); edited = true; }
                egui::Event::Key { key: egui::Key::Backspace, pressed: true, .. } => { st.query.pop(); edited = true; }
                _ => {}
            }
        }
        if edited { st.scroll = 0.0; st.active = if all_options.iter().any(|(l,p)| font_matches(l,p,&st.query)) {1} else {0}; }
    }
    let filtered: Vec<(String, std::path::PathBuf)> = all_options.iter().filter(|(l,p)| font_matches(l,p,&st.query)).cloned().collect();
    let options: &[(String, std::path::PathBuf)] = &filtered;
    let auto_label = if zh { "自动" } else { "Auto" };
    let selected_idx = selected.and_then(|p| options.iter().position(|(_, q)| q == p || q.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()))).map(|i| i + 1).unwrap_or(0);
    let rows = options.len() + 1;
    let label_at = |idx: usize| -> String { if idx == 0 { auto_label.to_string() } else { options.get(idx - 1).map(|(n, _)| n.clone()).unwrap_or_default() } };
    let was_open = st.open == Some(id);
    let current_label = if was_open && !st.query.is_empty() { format!("{}▏", st.query) } else { label_at(selected_idx) };
    let field_w = (ui.available_width() - 2.0).clamp(220.0, 340.0);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(field_w, FONT_FIELD_H), egui::Sense::hover());
    let was_open = st.open == Some(id);
    let access_name = if zh { format!("{field_label}：{current_label}") } else { format!("{field_label}: {current_label}") };
    let resp = crate::ui::a11y::interact_with(ui, rect, egui::Id::new(("font_select", id)), egui::Sense::click(), eframe::egui::accesskit::Role::ComboBox, access_name.as_str(), |b| { b.set_expanded(was_open); });
    let state = crate::ui::kit::state_of(&resp, false);
    let rest_bg = theme::surface_2();
    let target_bg = match state {
        crate::ui::kit::State::Hover | crate::ui::kit::State::Pressed => crate::ui::kit::tint(rest_bg, state),
        crate::ui::kit::State::Focus => theme::accent_wash(),
        _ => rest_bg,
    };
    let bg = if state == crate::ui::kit::State::Focus { crate::ui::motion::snap_color(ctx, egui::Id::new(("font_select_bg", id)), target_bg) } else { crate::ui::motion::color(ctx, egui::Id::new(("font_select_bg", id)), target_bg, crate::ui::motion::TICK) };
    let p = ui.painter();
    p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), bg);
    let border = if state == crate::ui::kit::State::Focus { theme::accent() } else if resp.hovered() || was_open { theme::line_strong() } else { theme::line() };
    p.rect_stroke(rect, egui::Rounding::same(theme::RADIUS_SMALL), egui::Stroke::new(1.0_f32, border));
    if state == crate::ui::kit::State::Focus { crate::ui::kit::focus_bar(p, rect); }
    let tx = rect.left() + 12.0;
    let arrow_x = rect.right() - 16.0;
    let tw = (arrow_x - 10.0 - tx).max(40.0);
    let mut job = egui::text::LayoutJob::simple_singleline(current_label.clone(), egui::FontId::new(13.0, egui::FontFamily::Proportional), theme::ink());
    job.wrap = egui::text::TextWrapping::truncate_at_width(tw);
    let galley = p.layout_job(job);
    p.galley(egui::pos2(tx, rect.center().y - galley.size().y * 0.5), galley, theme::ink());
    let c = egui::pos2(arrow_x, rect.center().y);
    let ac = if resp.hovered() || state == crate::ui::kit::State::Focus { theme::ink() } else { theme::ink_dim() };
    let st_arrow = egui::Stroke::new(1.35_f32, ac);
    if was_open {
        p.line_segment([egui::pos2(c.x - 4.0, c.y + 2.0), c], st_arrow);
        p.line_segment([c, egui::pos2(c.x + 4.0, c.y + 2.0)], st_arrow);
    } else {
        p.line_segment([egui::pos2(c.x - 4.0, c.y - 2.0), c], st_arrow);
        p.line_segment([c, egui::pos2(c.x + 4.0, c.y - 2.0)], st_arrow);
    }
    if resp.hovered() { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }

    let mut picked: Option<Option<std::path::PathBuf>> = None;
    if resp.clicked() {
        // A double-click keeps the menu open for typing; a second single click still toggles it closed.
        if was_open && !resp.double_clicked() { close_font_menu(ctx, &mut st); }
        else {
            if !was_open { st.query.clear(); }
            st.open = Some(id); st.active = if st.query.is_empty() { selected_idx } else if rows > 1 { 1 } else { 0 }; st.scroll = 0.0; font_scroll_to_active(&mut st, rows);
            st.anchor = rect;
        }
    } else if !was_open && crate::ui::kit::activated(ui, &resp) {
        st.query.clear(); st.open = Some(id); st.active = selected_idx; st.scroll = 0.0; font_scroll_to_active(&mut st, rows); st.anchor = rect;
    }
    let now_open = st.open == Some(id);
    if now_open {
        st.anchor = rect;
        if was_open {
            // 键盘：Esc 只收下拉不关设置；Up/Down 移动活动项并滚动可视；Enter 采用。
            let (esc, up, down, enter) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter)));
            if esc { close_font_menu(ctx, &mut st); }
            else {
                if up { st.active = if st.active == 0 { rows - 1 } else { st.active - 1 }; font_scroll_to_active(&mut st, rows); }
                if down { st.active = (st.active + 1) % rows; font_scroll_to_active(&mut st, rows); }
                if enter {
                    let idx = st.active.min(rows - 1);
                    picked = Some(if idx == 0 { None } else { Some(options[idx - 1].1.clone()) });
                    close_font_menu(ctx, &mut st);
                }
            }
        }
        if st.open == Some(id) {
            let visible_rows = rows.min(FONT_MAX_ROWS).max(1);
            let pad = 4.0_f32;
            let view_h = visible_rows as f32 * FONT_ROW_H;
            let popup_h = view_h + pad * 2.0;
            let screen = ctx.screen_rect();
            let below = rect.bottom() + 4.0;
            let top = if below + popup_h <= screen.bottom() - 8.0 { below } else { (rect.top() - 4.0 - popup_h).max(screen.top() + 8.0) };
            let popup_x = rect.left().min(screen.right() - field_w - 8.0).max(screen.left() + 8.0);
            let base = egui::Rect::from_min_size(egui::pos2(popup_x, top), egui::vec2(field_w, popup_h));
            // 滚轮只在弹层上滚选项，最多7行；活动项始终跟随键盘。
            if let Some(ptr) = ctx.input(|i| i.pointer.hover_pos()) {
                if base.contains(ptr) {
                    // 只让弹层消费滚轮，不在背后同时滚动设置页。
                    let dy = ctx.input_mut(|i| { let d = i.raw_scroll_delta.y; if d.abs() > 0.1 { i.raw_scroll_delta.y = 0.0; i.smooth_scroll_delta.y = 0.0; } d });
                    if dy.abs() > 0.1 { let max_scroll = (rows as f32 * FONT_ROW_H - view_h).max(0.0); st.scroll = (st.scroll - dy).clamp(0.0, max_scroll); }
                }
            }
            let enter_id = font_menu_enter_id(id);
            let alpha = crate::ui::motion::enter(ctx, enter_id, true, crate::ui::motion::QUICK);
            let dy = crate::ui::motion::slide_in(ctx, enter_id, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);
            let draws = base.translate(egui::vec2(0.0, dy));
            // 动画期间命中仍用最终矩形 base；点击选项用 screen 坐标。
            egui::Area::new(egui::Id::new(("font_menu_popup", id))).order(egui::Order::Tooltip).fixed_pos(draws.min).show(ctx, |ui| {
                ui.set_opacity(alpha);
                ui.set_min_size(base.size());
                let pr = egui::Rect::from_min_size(draws.min, base.size());
                let _ = ui.allocate_rect(pr, egui::Sense::hover());
                crate::ui::a11y::region(ui, pr, egui::Id::new(("font_menu_list", id)), eframe::egui::accesskit::Role::ListBox, field_label);
                let pp = ui.painter();
                crate::ui::kit::paint_shadow(&pp, pr, theme::RADIUS_CARD, true);
                pp.rect_filled(pr, egui::Rounding::same(theme::RADIUS_CARD), theme::surface());
                let content = pr.shrink2(egui::vec2(4.0, pad));
                let clip = pp.with_clip_rect(content);
                let first = (st.scroll / FONT_ROW_H).floor().max(0.0) as usize;
                let last = ((st.scroll + view_h) / FONT_ROW_H).ceil() as usize + 1;
                let _pointer = ctx.input(|i| i.pointer.hover_pos());
                let mut hovered_idx: Option<usize> = None;
                for idx in first..last.min(rows) {
                    let row_y = content.top() - st.scroll + idx as f32 * FONT_ROW_H;
                    let row_rect = egui::Rect::from_min_size(egui::pos2(content.left(), row_y), egui::vec2(content.width(), FONT_ROW_H));
                    let rr = row_rect.intersect(content);
                    if rr.height() <= 0.5 { continue; }
                    let screen_rect = egui::Rect::from_min_size(egui::pos2(pr.left() + rr.left() - pr.left(), rr.top()), rr.size());
                    let r = crate::ui::a11y::interact_with(ui, screen_rect, egui::Id::new(("font_option", id, idx)), egui::Sense::click(), eframe::egui::accesskit::Role::ListBoxOption, label_at(idx).as_str(), |b| { b.set_selected(idx == selected_idx); });
                    if r.hovered() { hovered_idx = Some(idx); }
                    if r.clicked() && was_open {
                        picked = Some(if idx == 0 { None } else { Some(options[idx - 1].1.clone()) });
                        close_font_menu(ctx, &mut st);
                    }
                }
                if let Some(h) = hovered_idx { if st.open == Some(id) && h != st.active { st.active = h; } }
                for idx in first..last.min(rows) {
                    let row_y = content.top() - st.scroll + idx as f32 * FONT_ROW_H;
                    let row_rect = egui::Rect::from_min_size(egui::pos2(content.left(), row_y), egui::vec2(content.width(), FONT_ROW_H));
                    if !row_rect.intersects(content) { continue; }
                    // 选中项始终保留 accent_sel + 左墨条；鼠标/键盘活动项即使不是选中项也有淡墨 hover 底，两者清晰区分。
                    if idx == selected_idx {
                        clip.rect_filled(row_rect.shrink2(egui::vec2(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_sel());
                        clip.rect_filled(egui::Rect::from_min_size(egui::pos2(row_rect.left() + 4.0, row_rect.center().y - 8.0), egui::vec2(2.0, 16.0)), egui::Rounding::same(1.0), theme::accent());
                    } else if idx == st.active {
                        clip.rect_filled(row_rect.shrink2(egui::vec2(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::surface(), theme::ink(), 0.07));
                    }
                    let lc = if idx == st.active || idx == selected_idx { theme::ink() } else { theme::ink_dim() };
                    let preview_family = if idx > 0 { options.get(idx - 1).and_then(|(_, path)| crate::fonts::preview_family_for(ctx, path)) } else { None };
                    let sample = if id == "font_cjk" { "永字八法 Aa" } else { "Aa Bb Mm 123" };
                    let sample_g = preview_family.as_ref().map(|family| pp.layout_no_wrap(sample.to_string(), egui::FontId::new(12.0, family.clone()), theme::ink_dim()));
                    let reserve = sample_g.as_ref().map(|g| g.size().x + 16.0).unwrap_or(0.0);
                    let family = preview_family.unwrap_or(egui::FontFamily::Proportional);
                    let mut j = egui::text::LayoutJob::simple_singleline(label_at(idx), egui::FontId::new(12.5, family), lc);
                    j.wrap = egui::text::TextWrapping::truncate_at_width((row_rect.width() - 24.0 - reserve).max(30.0));
                    let g = pp.layout_job(j);
                    clip.galley(egui::pos2(row_rect.left() + 12.0, row_rect.center().y - g.size().y * 0.5), g, lc);
                    if let Some(sg) = sample_g {
                        // 样例右对齐：名称本身也以该字体绘制，右侧再给出中/英文字形实样。
                        let sx = row_rect.right() - 12.0 - sg.size().x;
                        clip.galley(egui::pos2(sx, row_rect.center().y - sg.size().y * 0.5), sg, theme::ink_dim());
                    }
                }
                st.popup = pr;
                let _ = base;
            });
            if picked.is_some() { close_font_menu(ctx, &mut st); }
        }
    } else {
        st.popup = egui::Rect::NOTHING;
    }
    // 页面里有两个下拉。处理非当前打开的那个时，绝不能把另一个下拉的 open/popup 状态覆盖成空。
    // 只有本控件拥有（刚打开/刚关闭）或刚刚持有打开菜单时才写回全局状态。
    if st.open == Some(id) || was_open {
        set_font_menu_state(ctx, st);
    }
    picked
}
/// 「字体与字号」页：中/英文字体下拉 + 正文字号（旧首选项控件原样搬入，egui 原生控件走 themed_style）。
fn prefs_page_fonts(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    // 字体下拉只显示标准字体族/字重名（系统注册表友好名），不再是 ariali.ttf / ARIALN.TTF 原始文件名。
    // 中文字体只列 CJK 能力字体，英文字体只列可用于拉丁正文的字体并过滤符号/图标字体；统一 kit 自绘受控弹层。
    let ctx = ui.ctx().clone();
    // 中英两个角色共用一份可选字体库：中文字体也能作为拉丁字形的主字体。
    let cjk_fonts = crate::fonts::selectable_font_files();
    let latin_fonts = cjk_fonts.clone();
    // 点击弹层外任意位置先收起下拉（命中用上一帧最终矩形；弹层自身/锚点内交给后续处理）。
    {
        let mut st = font_menu_state(&ctx);
        if let Some(open_id) = st.open {
            if let Some(pos) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
                if !st.anchor.contains(pos) && !st.popup.contains(pos) {
                    close_font_menu(&ctx, &mut st); set_font_menu_state(&ctx, st);
                    let _ = open_id;
                }
            }
        }
    }
    ui.label(egui::RichText::new(if zh { "中文字体" } else { "CJK font" }).size(12.0).color(theme::ink_dim()));
    let cjk_sel = if app.config.font_cjk.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_cjk)) };
    if let Some(pick) = font_select(ui, &ctx, "font_cjk", if zh { "中文字体" } else { "CJK font" }, cjk_sel.as_deref(), &cjk_fonts, zh) {
        match pick { Some(p) => app.config.font_cjk = p.to_string_lossy().into_owned(), None => app.config.font_cjk.clear() }
        *changed = true;
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new(if zh { "英文字体" } else { "Latin font" }).size(12.0).color(theme::ink_dim()));
    let latin_sel = if app.config.font_latin.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_latin)) };
    if let Some(pick) = font_select(ui, &ctx, "font_latin", if zh { "英文字体" } else { "Latin font" }, latin_sel.as_deref(), &latin_fonts, zh) {
        match pick { Some(p) => app.config.font_latin = p.to_string_lossy().into_owned(), None => app.config.font_latin.clear() }
        *changed = true;
    }
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "正文字号" } else { "Body text size" }).size(12.0).color(theme::ink_dim()));
    let mut zoom = app.config.zoom;
    ui.horizontal(|ui| {
        if ui.button("A-").clicked() { zoom = (zoom - 0.1).max(0.7); *changed = true; }
        ui.add(egui::Slider::new(&mut zoom, 0.7..=2.0).step_by(0.05).show_value(false));
        if ui.button("A+").clicked() { zoom = (zoom + 0.1).min(2.0); *changed = true; }
        ui.label(egui::RichText::new(format!("{:.0}%", zoom * 100.0)).size(11.5).color(theme::ink_faint()));
    });
    if (zoom - app.config.zoom).abs() > 0.001 { app.config.zoom = zoom; app.zoom = zoom; *changed = true; }

    // ---- 基础排版：字重 / 行距 / 字距。独立于 Markdown 的 **粗体**、标题字号与 # 标记显隐，
    // 编辑器的主路径、硬切长行与大文件路径都实时读取同一份 Config。----
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "基础字重" } else { "Base weight" }).size(12.0).color(theme::ink_dim()));
    let weights: [(u16, &str, &str); 6] = [
        (400, "常规", "Regular"), (500, "中等", "Medium"), (600, "半粗", "Semibold"),
        (700, "粗", "Bold"), (800, "很粗", "Heavy"), (900, "特粗", "Black"),
    ];
    ui.horizontal_wrapped(|ui| {
        for (w, cn, en) in weights {
            if ui.selectable_label(app.config.font_weight == w, if zh { cn } else { en }).clicked() && app.config.font_weight != w {
                app.config.font_weight = w;
                *changed = true;
            }
        }
    });
    ui.add_space(10.0);
    ui.label(egui::RichText::new(if zh { "行距" } else { "Line spacing" }).size(12.0).color(theme::ink_dim()));
    let mut line_spacing = app.config.line_spacing;
    ui.horizontal(|ui| {
        if ui.add(egui::Slider::new(&mut line_spacing, 1.0..=2.6).step_by(0.02).show_value(false)).changed() {
            app.config.line_spacing = (line_spacing * 100.0).round() / 100.0;
            *changed = true;
        }
        ui.label(egui::RichText::new(format!("{:.2}×", app.config.line_spacing)).size(11.5).color(theme::ink_faint()));
    });
    ui.add_space(10.0);
    ui.label(egui::RichText::new(if zh { "字距" } else { "Letter spacing" }).size(12.0).color(theme::ink_dim()));
    let mut letter_spacing = app.config.letter_spacing;
    ui.horizontal(|ui| {
        if ui.add(egui::Slider::new(&mut letter_spacing, -0.5..=5.0).step_by(0.1).show_value(false)).changed() {
            app.config.letter_spacing = (letter_spacing * 10.0).round() / 10.0;
            *changed = true;
        }
        ui.label(egui::RichText::new(format!("{:+.1} pt", app.config.letter_spacing)).size(11.5).color(theme::ink_faint()));
        if ui.small_button(if zh { "归零" } else { "Reset" }).clicked() { app.config.letter_spacing = 0.0; *changed = true; }
    });
    ui.label(egui::RichText::new(if zh { "字重是对所有正文生效的基础档位；Markdown 的 **粗体** 在它之上再加粗一档，两者可同时生效。行距/字距只作用于编辑器正文，不影响界面控件。" } else { "Base weight applies to all body text; Markdown **bold** stacks another step on top. Spacing only affects the editor body, not UI chrome." }).size(11.5).color(theme::ink_faint()));

    // 实时预览：与编辑器共用同一份 Typography 计算和合成加粗描画，滑杆一动下一帧即反映。
    ui.add_space(10.0);
    let typo = crate::ui::editor::Typography::for_app(app);
    let ppp = ctx.pixels_per_point().max(1.0);
    let px = (15.0 * typo.zoom * ppp).round().max(8.0) / ppp;
    let pfont = egui::FontId::new(px, egui::FontFamily::Name("body".into()));
    let prow_h = ctx.fonts(|f| f.row_height(&pfont));
    let pline_h = prow_h * typo.line_spacing;
    let samples: [(&str, bool); 3] = [
        ("春风又绿江南岸，明月何时照我还。", false),
        ("The quick brown fox jumps over 13 lazy dogs.", false),
        ("重点句：基础字重与 Markdown 粗体叠加。", true),
    ];
    let box_w = (ui.available_width() - 2.0).clamp(240.0, 620.0);
    let pad = 14.0;
    let box_h = pline_h * samples.len() as f32 + pad * 2.0;
    let (prect, _) = ui.allocate_exact_size(egui::vec2(box_w, box_h), egui::Sense::hover());
    let pp = ui.painter();
    pp.rect_filled(prect, egui::Rounding::same(theme::RADIUS_CARD), theme::surface_2());
    pp.rect_stroke(prect, egui::Rounding::same(theme::RADIUS_CARD), egui::Stroke::new(1.0_f32, theme::line_soft()));
    let spacing = typo.letter_spacing_pt();
    for (i, (text, strong)) in samples.iter().enumerate() {
        let mut job = egui::text::LayoutJob::default();
        job.append(text, 0.0, egui::text::TextFormat { font_id: pfont.clone(), color: theme::ink(), extra_letter_spacing: spacing, ..Default::default() });
        let galley = ctx.fonts(|f| f.layout_job(job));
        let row_top = prect.top() + pad + i as f32 * pline_h;
        let pos = egui::pos2(prect.left() + pad + 1.0, row_top + (pline_h - galley.size().y) * 0.5);
        crate::ui::editor::paint_weighted(pp, pos, galley, typo.weight_radius(*strong));
    }
}

/// 「语言与启动」页：界面语言两选 + 启动时显示欢迎页 / 直接新建。
fn prefs_page_language_startup(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    ui.label(egui::RichText::new(if zh { "界面语言" } else { "Language" }).size(12.0).color(theme::ink_dim()));
    ui.horizontal(|ui| {
        let cur = app.lang;
        for (l, label) in [(crate::i18n::Lang::Zh, "中文"), (crate::i18n::Lang::En, "English")] {
            if ui.selectable_label(cur == l, label).clicked() && cur != l {
                app.lang = l;
                app.config.lang = l.as_config().to_string();
                *changed = true;
            }
        }
    });
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "启动时" } else { "On startup" }).size(12.0).color(theme::ink_dim()));
    use crate::config::StartupMode;
    let cur = app.config.startup();
    let modes = [
        (StartupMode::Welcome, if zh { "欢迎页" } else { "Welcome" }),
        (StartupMode::File, if zh { "文件模式" } else { "File" }),
        (StartupMode::Project, if zh { "工程模式" } else { "Project" }),
    ];
    ui.horizontal_wrapped(|ui| {
        for (mode, label) in modes {
            if ui.selectable_label(cur == mode, label).clicked() && cur != mode {
                app.config.set_startup(mode);
                *changed = true;
            }
        }
    });
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "界面动效" } else { "Motion" }).size(12.0).color(theme::ink_dim()));
    use crate::config::MotionPref;
    let cur_m = app.config.motion;
    let opts = [
        (MotionPref::System, if zh { "跟随系统" } else { "Follow Windows" }),
        (MotionPref::Gentle, if zh { "轻柔" } else { "Gentle" }),
        (MotionPref::Off, if zh { "关闭" } else { "Off" }),
    ];
    ui.horizontal_wrapped(|ui| {
        for (m, label) in opts {
            if ui.selectable_label(cur_m == m, label).clicked() && cur_m != m {
                app.config.motion = m;
                // 即时生效：本帧就刷新 ctx 策略，不等重启也不等保存。
                crate::ui::motion::refresh(ui.ctx(), m);
                *changed = true;
            }
        }
    });
    // 批 B：欢迎页最近卡片独立开关（默认开；旧配置 serde 默认 true；即时生效，changed→persist）。
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "欢迎页" } else { "Welcome page" }).size(12.0).color(theme::ink_dim()));
    let toggle_row = |ui: &mut egui::Ui, id: &str, label: &str, value: bool| -> bool {
        let mut v = value;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(30.0, 24.0), egui::Sense::hover());
            if crate::ui::kit::switch(ui, rect, egui::Id::new(id), v, true, label) { v = !v; }
            ui.label(egui::RichText::new(label).size(12.0).color(theme::ink()));
        });
        v
    };
    let vp = toggle_row(ui, "prefs_show_recent_projects", if zh { "显示最近工程" } else { "Show recent projects" }, app.config.show_recent_projects);
    if vp != app.config.show_recent_projects { app.config.show_recent_projects = vp; *changed = true; }
    ui.add_space(2.0);
    let vf = toggle_row(ui, "prefs_show_recent_files", if zh { "显示最近文件" } else { "Show recent files" }, app.config.show_recent_files);
    if vf != app.config.show_recent_files { app.config.show_recent_files = vf; *changed = true; }
}

/// 「保存与恢复」页：关闭时会话三态 + 自动保存间隔。
fn prefs_page_save_recover(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    ui.label(egui::RichText::new(if zh { "关闭时" } else { "On exit" }).size(12.0).color(theme::ink_dim()));
    for (mode, label) in [
        (HotExit::Off, if zh { "不保存" } else { "Off" }),
        (HotExit::OnExit, if zh { "保存会话" } else { "Save session" }),
        (HotExit::OnExitAndWindowClose, if zh { "保存会话和窗口布局" } else { "Save session and window layout" }),
    ] {
        if ui.radio(app.config.hot_exit == mode, label).clicked() {
            app.config.hot_exit = mode;
            app.hot_exit = mode != HotExit::Off;
            *changed = true;
            if mode == HotExit::Off {
                // off 必须真的不写盘：顺手把已有的会话文件删掉
                if let Some(root) = app.session_root() {
                    crate::session::clear(&root, std::process::id(), true);
                }
            }
        }
    }
    ui.add_space(16.0);
    ui.label(egui::RichText::new(if zh { "自动保存" } else { "Autosave" }).size(12.0).color(theme::ink_dim()));
    let mut secs = app.config.autosave_secs;
    ui.horizontal(|ui| {
        ui.add(egui::Slider::new(&mut secs, 0..=300).step_by(15.0).suffix(" s"));
        if secs == 0 {
            ui.label(egui::RichText::new(if zh { "关" } else { "off" }).size(11.5).color(theme::ink_faint()));
        }
    });
    if secs != app.config.autosave_secs {
        app.config.autosave_secs = secs;
        *changed = true;
    }
    ui.add_space(18.0);
    ui.label(egui::RichText::new(if zh { "快照时间轴（仅工程模式）" } else { "Snapshot timeline (projects only)" }).size(12.0).color(theme::ink_dim()));
    let mut enabled = app.config.timeline_enabled;
    if ui.checkbox(&mut enabled, if zh { "保存时自动记录修订点与大版本" } else { "Record revisions automatically on save" }).changed() { app.config.timeline_enabled = enabled; *changed = true; }
    if app.config.timeline_enabled {
        let mut mb = app.config.timeline_max_mb;
        let mut days = app.config.timeline_keep_days;
        let mut recent = app.config.timeline_keep_recent;
        let mut major_minutes = app.config.timeline_major_minutes;
        ui.horizontal(|ui| { ui.label(if zh { "自动大版本间隔" } else { "Auto major interval" }); if ui.add(egui::Slider::new(&mut major_minutes, 1..=120).suffix(if zh { " 分钟" } else { " min" })).changed() { app.config.timeline_major_minutes = major_minutes; *changed = true; } });
        ui.label(egui::RichText::new(if zh { "期间的每次实际保存记为内部修订点；到点后的下一次保存升级为自动大版本。手动快照总是大版本，并重新开始计时。" } else { "Each real save in between is an internal revision; the first save after the interval becomes an automatic major. Manual snapshots are always majors and restart the timer." }).size(11.5).color(theme::ink_faint()));
        ui.horizontal(|ui| { ui.label(if zh { "总内容库上限" } else { "Total store budget" }); if ui.add(egui::Slider::new(&mut mb, 32..=2048).step_by(32.0).suffix(" MB")).changed() { app.config.timeline_max_mb = mb; *changed = true; } });
        ui.horizontal(|ui| { ui.label(if zh { "自动版本保留天数" } else { "Keep automatic days" }); if ui.add(egui::Slider::new(&mut days, 1..=365).suffix(if zh { " 天" } else { " d" })).changed() { app.config.timeline_keep_days = days; *changed = true; } });
        ui.horizontal(|ui| { ui.label(if zh { "至少保留最近" } else { "Keep recent" }); if ui.add(egui::Slider::new(&mut recent, 4..=200).suffix(if zh { " 个自动版本" } else { " automatic" })).changed() { app.config.timeline_keep_recent = recent; *changed = true; } });
        ui.label(egui::RichText::new(if zh { "手动快照永久保护，不参与自动清理。达到上限时按整组自动版本清理并回收孤儿块；手动版本本身超过上限时只提示，不自动删除。" } else { "Manual snapshots are protected. Automatic revisions are pruned in groups and orphan blocks collected; manual-only overflow is reported, never deleted." }).size(11.5).color(theme::ink_faint()));
        if let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) {
            let store = orditex_store::timeline::HistoryStore::new(&root);
            if let Ok(u) = store.usage() { ui.label(egui::RichText::new(format!("{} · {} KB · {} blocks / {} versions", if zh { "当前时间轴" } else { "Current timeline" }, u.total_bytes / 1024, u.chunks, u.versions)).size(11.5).color(theme::ink_dim())); }
            if ui.button(if zh { "立即按以上规则清理" } else { "Prune now" }).clicked() {
                let policy = orditex_store::TimelinePolicy { max_bytes: u64::from(mb) * 1024 * 1024, keep_days: days as u64, keep_recent: recent as usize, protect_manual: true };
                match store.prune(&policy) { Ok(r) => app.last_error = Some(format!("清理完成：删除 {} 个版本、{} 个块，释放 {:.1} KB；剩余 {:.1} KB", r.removed_versions, r.removed_chunks, r.freed_bytes as f64 / 1024.0, r.remaining_bytes as f64 / 1024.0)), Err(e) => app.last_error = Some(format!("清理失败：{e}")) }
            }
        }
    }
    ui.add_space(8.0);
    ui.label(egui::RichText::new(if zh { "恢复入口：编辑 → 建立快照；文件 → 快照时间轴。独立文件模式不记录工程历史。" } else { "Create: Edit → Create snapshot. Browse: File → Snapshot timeline. Standalone files are not versioned." }).size(11.5).color(theme::ink_faint()));
}
/// 批 C：报告/快捷键/崩溃日志等浮层的关闭键统一为矢量圆头 ×（kit 图标幽灵，22×22，hover/focus/a11y 保留）。
fn prefs_close_button(ui: &mut egui::Ui, name: &str) -> bool {
    let (rect, allocated) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
    let resp = crate::ui::kit::icon_button(ui, rect, allocated.id, "×", egui::FontId::new(17.0, egui::FontFamily::Proportional), theme::surface(), true, name);
    crate::ui::kit::activated(ui, &resp)
}

/// 导入报告：标题、摘要、明细。
pub fn draw_import_report(ctx: &egui::Context, app: &mut OrditexApp) {
    let Some((title, summary, detail)) = app.import_report.clone() else { return };
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 知道了（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::ImportReport, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    // 和首选项/快捷键/崩溃日志**同一套面板**：无框线、surface 底、右上角 ×。
    // （原来用 `egui::Window`，自带系统灰底和标题栏，和本体完全两个画风）
    let screen = ctx.screen_rect();
    let w = 520.0_f32;
    egui::Area::new(egui::Id::new("import_report"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 80.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.set_style(themed_style(ctx));
                    ui.set_width(w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "导入报告" } else { "Import report" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(4.0);
            ui.label(egui::RichText::new(&title).size(13.0).color(theme::ink()));
            ui.label(egui::RichText::new(&summary).size(12.0).color(theme::ink_dim()));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&detail)
                            .size(11.5)
                            .family(egui::FontFamily::Monospace),
                    )
                    .wrap(),
                );
            });
            ui.add_space(8.0);
            if ui.button(if zh { "关闭" } else { "Close" }).clicked() {
                app.import_report = None;
            }
                });
        });
    if !open {
        app.import_report = None;
    }
}


/// 快捷键面板的内边距（UI-30）：右边单独 10pt，滚动条就落在这条带子里。
const MARGIN_L: f32 = 14.0;
const MARGIN_R: f32 = 10.0;
/// 给浮动滚动条让出的宽度（egui 0.29 默认 `ScrollStyle::floating`，条宽 10pt、不占布局）
const SCROLL_RESERVE: f32 = 10.0;

/// 快捷键一览：**从 `shortcuts::ALL` 生成**，不再手写（手写过一次就和真实绑定脱节）
///
/// UI-30（用户截图）：竖滚动条卡在面板**中间**，右边留一大片空白。根因是
/// `ScrollArea` 默认 `auto_shrink = [true, true]` —— 横轴会**缩到内容宽度**，滚动条
/// 就贴在内容右缘，而不是面板右缘。三处一起改：
/// ①`auto_shrink([false, true])` 让视口横向撑满；
/// ②内容 `set_min_width(available_width())`，行宽不写死；
/// ③右边距单独收到 `MARGIN_R`（10pt），滚动条正好落在面板最右边 8~12pt 里。
pub fn draw_shortcuts(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.shortcuts_open {
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 关闭（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::Shortcuts, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let w = 520.0_f32;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    egui::Area::new(egui::Id::new("shortcuts"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 70.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin {
                    left: MARGIN_L,
                    right: MARGIN_R,
                    top: 14.0,
                    bottom: 14.0,
                })
                .show(ui, |ui| {
                    ui.set_style(themed_style(ctx));
                    ui.set_width(w - MARGIN_L - MARGIN_R);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "快捷键" } else { "Shortcuts" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    // 列表高度跟着窗口走：矮窗（640×420）下 440 会裁掉底部几行
                    let list_h = (screen.height() - 190.0).clamp(160.0, 440.0);
                    // UI-30②：egui 0.29 的浮动滑块**不悬停时透明度是 0**（等于不存在），
                    // 用户看不出"这面板还能往下滚"。只在本面板作用域里把它调成常显：
                    // 细条（floating 2pt）+ 墨色 45%，悬停时加深加粗。
                    {
                        let s = &mut ui.style_mut().spacing.scroll;
                        s.dormant_handle_opacity = 0.45;
                        s.active_handle_opacity = 0.75;
                        s.interact_handle_opacity = 1.0;
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .max_height(list_h)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            // 行宽 = 视口宽 - 滚动条让位（u 浮动条宽 10pt，不占布局，得自己避）
                            let row_w = (ui.available_width() - SCROLL_RESERVE).max(120.0);
                            // 键位列按视口宽的比例取，1280 宽窗下不会把说明挤成省略号
                            let k_w = (row_w * 0.34).clamp(96.0, 176.0);
                            let d_w = (row_w - k_w - ui.spacing().item_spacing.x).max(80.0);
                            let mut last: Option<crate::shortcuts::Group> = None;
                            for sc in crate::shortcuts::ALL {
                                if last != Some(sc.group) {
                                    if last.is_some() {
                                        ui.add_space(8.0);
                                    }
                                    ui.label(
                                        egui::RichText::new(sc.group.label(zh))
                                            .size(11.5)
                                            .color(theme::ink_faint()),
                                    );
                                    last = Some(sc.group);
                                }
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [k_w, 16.0],
                                        egui::Label::new(
                                            egui::RichText::new(sc.keys)
                                                .size(12.0)
                                                .family(egui::FontFamily::Monospace)
                                                .color(theme::ink_dim()),
                                        ),
                                    );
                                    ui.add_sized(
                                        [d_w, 16.0],
                                        egui::Label::new(
                                            egui::RichText::new(if zh { sc.zh } else { sc.en })
                                                .size(12.5)
                                                .color(theme::ink()),
                                        )
                                        .truncate(),
                                    );
                                });
                            }
                        });
                });
        });
    if !open {
        app.shortcuts_open = false;
    }
}


/// 崩溃日志窗口：显示日志路径与最后 200 行。
/// 之前只有 panic hook 写文件，界面上没有任何入口——用户根本不知道该找什么。
pub fn draw_crash(ctx: &egui::Context, app: &mut OrditexApp) {
    if !app.crash_open {
        return;
    }
    // docs/44 I1：键盘事件只交给最上层（这里是它）；Esc = 关闭（IME 组合期间不抢）。
    app.replay_keys_for(crate::app::ModalLayer::Crash, ctx);
    let zh = app.lang == crate::i18n::Lang::Zh;
    let screen = ctx.screen_rect();
    let w = 620.0_f32;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }
    egui::Area::new(egui::Id::new("crash"))
        .order(egui::Order::Tooltip)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + 80.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.set_width(w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(if zh { "崩溃日志" } else { "Crash log" }).size(14.0).color(theme::ink()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if prefs_close_button(ui, if zh { "关闭" } else { "Close" }) {
                                open = false;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    match &app.crash_info {
                        Some((path, body)) => {
                            ui.label(egui::RichText::new(path).size(11.0).color(theme::ink_faint()));
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(body).size(11.0).family(egui::FontFamily::Monospace),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(if zh {
                                    "暂无崩溃记录"
                                } else {
                                    "No crash logs"
                                })
                                .size(12.5)
                                .color(theme::ink_dim()),
                            );
                        }
                    }
                });
        });
    if !open {
        app.crash_open = false;
    }
}

/// 读崩溃日志：没有就返回 None
pub fn read_crash_log() -> Option<(String, String)> {
    let path = std::env::current_exe()
        .ok()?
        .parent()?
        .join("orditex-crash.log");
    let body = std::fs::read_to_string(&path).ok()?;
    // 只摆最后 200 行，别让一个巨大的日志把界面拖死
    let tail: Vec<&str> = body.lines().rev().take(200).collect();
    let mut text: String = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
    if text.is_empty() {
        text = "(空)".into();
    }
    Some((path.display().to_string(), text))
}
