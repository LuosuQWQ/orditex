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
        clear_help(ctx);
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
    if !picker_open && !crate::ui::appearance::preset_form_open(ctx) && !font_menu_is_open(ctx) && !help_bubble_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }

    // 用 Area + Frame，不用 egui::Window —— 实测 Window 在我们的绘制顺序里画不出来
    let screen = ctx.screen_rect();
    let w = (screen.width() - 24.0).clamp(320.0, crate::ui::appearance::MAX_W);
    // 面板最多吃到窗口高度的 88%，上下居中；矮窗（640×420）内容滚动，底栏始终在窗内。
    // （留 12pt 上下呼吸，1280×800 时刚好能一眼看到「自定四色」开头，其余靠滚轮。）
    let max_h = (screen.height() * 0.88).max(160.0).min((screen.height() - 24.0).max(160.0));
    // 1280×800 下 max_h=704：四页共用同一固定外框高度，切标签不再忽大忽小；矮屏自动收缩。
    let top = ((screen.height() - max_h) * 0.5).max(4.0);
    let inner_w = w - 32.0;
    let mut page: u8 = ctx.data(|d| d.get_temp::<u8>(page_id).unwrap_or(0)).min(3);
    let page_before = page;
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
                    ui.add_space(6.0);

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
                    ui.add_space(6.0);

                    if page != 1 { clear_font_menu(ctx); }
                    if page != page_before { clear_help(ctx); }
                    // ---- 内容区：固定高度（四页切换外框高度恒定）；超高时仅当前页滚动 ----
                    // 底栏 = 间距 8 + 单行 28；外框内边距上下共 32，标题行 24 + 上距 6，分类行 tabs_h + 上距 6。
                    let footer_block_h = 36.0;
                    let content_max_h = (max_h - 32.0 - 30.0 - (tabs_h + 6.0) - footer_block_h).max(48.0);
                    ui.allocate_ui_with_layout(egui::vec2(inner_w, content_max_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(inner_w);
                        ui.set_min_height(content_max_h);
                        ui.set_max_height(content_max_h);
                        egui::ScrollArea::vertical()
                            .id_salt(("f43_prefs_content", page))
                            .auto_shrink([false, false])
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
                    });
                    ui.add_space(8.0);

                    // ---- 底栏：恢复本页默认 + 「更改已自动保存」说明（配置路径收进悬停，不占一整行）----
                    // 各页改动均在变更或提交时直接落盘（外观点「应用」/失焦提交），不再有重复的原生灰「保存」按钮。
                    let (footer_rect, _) = ui.allocate_exact_size(egui::vec2(inner_w, 28.0), egui::Sense::hover());
                    let reset_label = if zh { "恢复本页默认" } else { "Reset page" };
                    let rw = (p.layout_no_wrap(reset_label.to_string(), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink()).size().x + 28.0).max(104.0);
                    let reset_rect = egui::Rect::from_min_size(footer_rect.min, egui::vec2(rw, 28.0));
                    let rresp = crate::ui::kit::button(ui, reset_rect, crate::ui::kit::Button {
                        id: egui::Id::new("prefs_footer_reset_page"),
                        label: reset_label,
                        kind: crate::ui::kit::ButtonKind::Ghost,
                        on: theme::surface(),
                        enabled: true,
                        busy: None,
                        a11y: reset_label,
                        font: egui::FontId::new(12.5, egui::FontFamily::Proportional),
                    });
                    if crate::ui::kit::activated(ui, &rresp) {
                        reset_prefs_page(app, ctx, page);
                        clear_help(ctx);
                        changed = true;
                    }
                    let full_path = crate::config::Config::path().map(|p| p.display().to_string()).unwrap_or_default();
                    let note = if page == 0 {
                        if zh { "更改已自动保存" } else { "Save: automatic when applied" }
                    } else {
                        if zh { "更改已自动保存" } else { "Save: automatic" }
                    };
                    let note_g = p.layout_no_wrap(note.to_string(), egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::ink_faint());
                    let note_pos = egui::pos2(reset_rect.right() + 14.0, footer_rect.center().y - note_g.size().y * 0.5);
                    p.galley(note_pos, note_g, theme::ink_faint());
                    if !full_path.is_empty() {
                        let hover_r = egui::Rect::from_min_size(note_pos, egui::vec2(inner_w - rw - 14.0, 28.0));
                        ui.interact(hover_r, egui::Id::new("prefs_footer_config_tip"), egui::Sense::hover())
                            .on_hover_text(if zh { format!("配置文件：{full_path}") } else { format!("Config file: {full_path}") });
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
        crate::fonts::install_tuned_weighted_with_previews(ctx, cjk.as_deref(), latin.as_deref(), &previews, app.config.font_weight);
        let key = format!("{:?}|{:?}|{:?}|w{}", cjk, latin, previews, app.config.font_weight);
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(FONT_INSTALL_KEY), key));
    }
    // Preview fonts are submitted at end-of-frame so egui applies the new definitions and the registered path slots together on the next frame.
    if open { ensure_prefs_fonts(ctx, app); }
    if !open {
        app.prefs_open = false;
        clear_font_menu(ctx);
        clear_help(ctx);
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
    /// 单击打开即进入输入筛选态（可直接打字/拼音筛选，无需双击）。
    filter_active: bool,
    /// 刚进入筛选态：下一帧把真实的 egui 焦点交给筛选 TextEdit（只有它拿到焦点，系统才会送字符/输入法事件）。
    focus_pending: bool,
    /// 筛选查询（字体显示名 / 文件名 / 拼音全拼 / 拼音首字母）；打开或关闭时清空。
    query: String,
    active: usize,
    scroll: f32,
    anchor: egui::Rect,
    popup: egui::Rect,
}
impl Default for FontMenuState { fn default() -> Self { Self { open: None, filter_active: false, focus_pending: false, query: String::new(), active: 0, scroll: 0.0, anchor: egui::Rect::NOTHING, popup: egui::Rect::NOTHING } } }
fn font_menu_state(ctx: &egui::Context) -> FontMenuState { ctx.data(|d| d.get_temp::<FontMenuState>(egui::Id::new(FONT_MENU_STATE)).unwrap_or_default()) }
fn set_font_menu_state(ctx: &egui::Context, st: FontMenuState) { ctx.data_mut(|d| d.insert_temp(egui::Id::new(FONT_MENU_STATE), st)); }
fn font_menu_enter_id(id: &'static str) -> egui::Id { egui::Id::new(("font_menu_enter", id)) }
pub fn font_menu_is_open(ctx: &egui::Context) -> bool { font_menu_state(ctx).open.is_some() }
fn close_font_menu(ctx: &egui::Context, st: &mut FontMenuState) { if let Some(id) = st.open.take() { crate::ui::motion::reset_enter(ctx, font_menu_enter_id(id)); ctx.memory_mut(|m| m.surrender_focus(egui::Id::new(("font_filter_input", id)))); } st.filter_active = false; st.focus_pending = false; st.query.clear(); st.active = 0; st.scroll = 0.0; st.popup = egui::Rect::NOTHING; }

/// 字体名 → (无声调全拼连写, 拼音首字母)。非汉字字母数字原样保留，供 `hanyi` / `han yi` / `hyqh` 等查询命中汉字名称。
fn font_pinyin_keys(label: &str) -> (String, String) {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (String, String)>>> = OnceLock::new();
    if let Some(hit) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().ok().and_then(|m| m.get(label).cloned()) {
        return hit;
    }
    use pinyin::ToPinyin;
    let (mut full, mut initials) = (String::new(), String::new());
    for ch in label.chars() {
        if let Some(py) = ch.to_pinyin() {
            let plain = py.plain();
            full.push_str(plain);
            if let Some(first) = plain.chars().next() { initials.push(first); }
        } else if ch.is_ascii_alphanumeric() {
            let lower = ch.to_ascii_lowercase();
            full.push(lower);
            initials.push(lower);
        }
    }
    // 常见中文字体的注册表英文族名 → 用户会输入的拼音别名（汉字标签本身已由上面转写）。
    let hay = format!("{} {}", label.to_lowercase(), "");
    for (needle, extra_full, extra_initial) in [
        ("microsoft yahei", "weiruanyahei", "wryh"),
        ("microsoft jhenghei", "weiruanzhenghei", "wrz h"),
        ("simsun", "songti", "st"),
        ("nsimsun", "songti", "st"),
        ("simhei", "heiti", "ht"),
        ("fangsong", "fangsong", "fs"),
        ("kaiti", "kaiti", "kt"),
        ("dengxian", "dengxian", "dx"),
        ("source han sans", "siyuanheiti", "syht"),
        ("source han serif", "siyuansongti", "syst"),
        ("noto sans sc", "siyuanheiti", "syht"),
        ("noto serif sc", "siyuansongti", "syst"),
        ("hanyiqihei", "hanyiqihei", "hyqh"),
        ("hyzhonghei", "hanyizhonghei", "hyzh"),
    ] {
        if hay.contains(needle) {
            full.push('|'); full.push_str(extra_full);
            initials.push('|'); initials.push_str(&extra_initial.replace(' ', ""));
        }
    }
    let keys = (full, initials);
    if let Ok(mut m) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        if m.len() > 4096 { m.clear(); }
        m.insert(label.to_string(), keys.clone());
    }
    keys
}

/// 下拉筛选：显示名/文件名直接子串匹配 + 汉字名称的无声调全拼与首字母匹配。
/// 查询里的空格、撇号在拼音匹配时忽略（`wei ruan`、`wryh`、`weiruan` 都能找到「微软雅黑」）。
pub(crate) fn font_matches(label: &str, path: &std::path::Path, query: &str) -> bool {
    let raw = query.trim().to_lowercase();
    if raw.is_empty() { return true; }
    if label.to_lowercase().contains(&raw) { return true; }
    let file = path.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
    if file.contains(&raw) { return true; }
    let compact: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '\'' && *c != '\u{2019}').collect();
    if compact.is_empty() { return true; }
    let (label_full, label_initials) = font_pinyin_keys(label);
    if compact.bytes().all(|b| b.is_ascii_alphanumeric()) {
        // 直接键入拼音字母（如 weiruan / wryh）。
        if label_full.contains(&compact) || label_initials.contains(&compact) { return true; }
    } else if compact.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
        // 中文输入法把拼音上屏成了汉字（如「微软」）：把查询也转成拼音再比，
        // 这样即使字体注册名是英文 Microsoft YaHei，输入「微软」/「微」也能命中。
        let (qf, qi) = font_pinyin_keys(&compact);
        let qf = qf.split('|').next().unwrap_or("");
        let qi = qi.split('|').next().unwrap_or("");
        if !qf.is_empty() && (label_full.contains(qf) || (!qi.is_empty() && label_initials.contains(qi))) { return true; }
    }
    false
}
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
    let key = format!("{:?}|{:?}|{:?}|w{}", cjk, latin, previews, app.config.font_weight);
    let id = egui::Id::new(FONT_INSTALL_KEY);
    if ctx.data(|d| d.get_temp::<String>(id).as_deref() == Some(key.as_str())) { return; }
    crate::fonts::install_tuned_weighted_with_previews(ctx, cjk.as_deref(), latin.as_deref(), &previews, app.config.font_weight);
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
///
/// 筛选：**双击字段**后，字段内部放一个真正的 egui `TextEdit` 并请求键盘焦点（因此窗口/egui 认为
/// 正在输入，系统才会送字符、退格、粘贴与输入法组合事件）；键入名称、文件名、无声调全拼或拼音首字母
/// 实时过滤列表。单开列表时只是一个绘画按钮，不拦截按键。
fn font_select(ui: &mut egui::Ui, ctx: &egui::Context, id: &'static str, field_label: &str, selected: Option<&std::path::Path>, all_options: &[(String, std::path::PathBuf)], zh: bool) -> Option<Option<std::path::PathBuf>> {
    let mut st = font_menu_state(ctx);
    let was_open = st.open == Some(id);
    let filtering_before = was_open && st.filter_active;
    let filtered: Vec<(String, std::path::PathBuf)> = if filtering_before {
        all_options.iter().filter(|(l, p)| font_matches(l, p, &st.query)).cloned().collect()
    } else {
        all_options.to_vec()
    };
    let options: &[(String, std::path::PathBuf)] = &filtered;
    let auto_label = if zh { "自动" } else { "Auto" };
    let selected_pos = selected.and_then(|p| options.iter().position(|(_, q)| q == p || q.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy()))).map(|i| i + 1);
    let selected_idx = if filtering_before { selected_pos.unwrap_or(usize::MAX) } else { selected_pos.unwrap_or(0) };
    let rows = options.len() + 1;
    let label_at = |idx: usize| -> String { if idx == 0 { auto_label.to_string() } else { options.get(idx - 1).map(|(n, _)| n.clone()).unwrap_or_default() } };
    let field_w = (ui.available_width() - 2.0).clamp(220.0, 340.0);
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(field_w, FONT_FIELD_H), egui::Sense::hover());
    let tx = rect.left() + 12.0;
    let arrow_x = rect.right() - 16.0;
    let tw = (arrow_x - 10.0 - tx).max(40.0);
    let access_name = if zh { format!("{field_label}：{}", label_at(if selected_pos.is_some() { selected_pos.unwrap_or(0) } else { 0 })) } else { format!("{field_label}: {}", label_at(if selected_pos.is_some() { selected_pos.unwrap_or(0) } else { 0 })) };
    // 筛选态也登记同名只悬停区域（不接管点击/焦点），保证锚点矩形与无障碍展开状态在打开前后始终可查询。
    if filtering_before {
        let _ = crate::ui::a11y::interact_with(ui, rect, egui::Id::new(("font_select", id)), egui::Sense::hover(), eframe::egui::accesskit::Role::ComboBox, access_name.as_str(), |b| { b.set_expanded(was_open); });
    }
    let resp_opt = if filtering_before {
        None
    } else {
        Some(crate::ui::a11y::interact_with(ui, rect, egui::Id::new(("font_select", id)), egui::Sense::click(), eframe::egui::accesskit::Role::ComboBox, access_name.as_str(), |b| { b.set_expanded(was_open); }))
    };
    let mut picked: Option<Option<std::path::PathBuf>> = None;
    if let Some(resp) = &resp_opt {
        // 单击（或键盘 Enter/Space 激活）直接打开即可筛选：复用字段内部的 TextEdit，不额外加搜索框。
        if resp.clicked() || crate::ui::kit::activated(ui, resp) {
            st.query.clear();
            st.filter_active = true;
            st.focus_pending = true;
            st.open = Some(id);
            st.active = selected_idx;
            st.scroll = 0.0;
            font_scroll_to_active(&mut st, rows);
            st.anchor = rect;
        }
    }
    let now_open = st.open == Some(id);
    let filtering_now = now_open && st.filter_active;
    let state = resp_opt.as_ref().map(|r| crate::ui::kit::state_of(r, false)).unwrap_or(crate::ui::kit::State::Rest);
    let rest_bg = theme::surface_2();
    let target_bg = if filtering_now { theme::paper() } else {
        match state {
            crate::ui::kit::State::Hover | crate::ui::kit::State::Pressed => crate::ui::kit::tint(rest_bg, state),
            crate::ui::kit::State::Focus => theme::accent_wash(),
            _ => rest_bg,
        }
    };
    let bg = if state == crate::ui::kit::State::Focus || filtering_now { crate::ui::motion::snap_color(ctx, egui::Id::new(("font_select_bg", id)), target_bg) } else { crate::ui::motion::color(ctx, egui::Id::new(("font_select_bg", id)), target_bg, crate::ui::motion::TICK) };
    {
        let p = ui.painter();
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), bg);
        let border = if filtering_now || state == crate::ui::kit::State::Focus { theme::accent() } else if resp_opt.as_ref().map(|r| r.hovered()).unwrap_or(false) || was_open { theme::line_strong() } else { theme::line() };
        p.rect_stroke(rect, egui::Rounding::same(theme::RADIUS_SMALL), egui::Stroke::new(1.0_f32, border));
        if state == crate::ui::kit::State::Focus && !filtering_now { crate::ui::kit::focus_bar(p, rect); }
        let c = egui::pos2(arrow_x, rect.center().y);
        let ac = if filtering_now || resp_opt.as_ref().map(|r| r.hovered()).unwrap_or(false) || state == crate::ui::kit::State::Focus { theme::ink() } else { theme::ink_dim() };
        let st_arrow = egui::Stroke::new(1.35_f32, ac);
        if was_open {
            p.line_segment([egui::pos2(c.x - 4.0, c.y + 2.0), c], st_arrow);
            p.line_segment([c, egui::pos2(c.x + 4.0, c.y + 2.0)], st_arrow);
        } else {
            p.line_segment([egui::pos2(c.x - 4.0, c.y - 2.0), c], st_arrow);
            p.line_segment([c, egui::pos2(c.x + 4.0, c.y - 2.0)], st_arrow);
        }
    }
    if filtering_now {
        // 真正的输入框：焦点由 egui 管理，winit 才会送 Event::Text / Paste / Ime，退格/光标/选区也都真实可用。
        let input_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + 9.0, rect.top() + 3.0), egui::pos2(arrow_x - 6.0, rect.bottom() - 3.0));
        let filter_id = egui::Id::new(("font_filter_input", id));
        let hint = if zh { "输入字体名或拼音" } else { "Type name or pinyin" };
        let te = egui::TextEdit::singleline(&mut st.query)
            .id(filter_id)
            .frame(false)
            .margin(egui::Margin::symmetric(1.0, 5.0))
            .font(egui::FontId::new(13.0, egui::FontFamily::Proportional))
            .text_color(theme::ink())
            .hint_text(egui::RichText::new(hint).color(theme::ink_faint()))
            .desired_width(input_rect.width());
        let te_resp = ui.put(input_rect, te);
        if st.focus_pending {
            te_resp.request_focus();
            st.focus_pending = false;
        }
        if te_resp.changed() {
            st.scroll = 0.0;
            let has = all_options.iter().any(|(l, p)| font_matches(l, p, &st.query));
            st.active = if has { 1 } else { 0 };
        }
        if te_resp.has_focus() {
            ctx.memory_mut(|m| m.request_focus(filter_id));
        }
    } else {
        let current_label = label_at(if selected_pos.is_some() { selected_pos.unwrap_or(0) } else { 0 });
        let p = ui.painter();
        let mut job = egui::text::LayoutJob::simple_singleline(current_label.clone(), egui::FontId::new(13.0, egui::FontFamily::Proportional), theme::ink());
        job.wrap = egui::text::TextWrapping::truncate_at_width(tw);
        let galley = p.layout_job(job);
        p.galley(egui::pos2(tx, rect.center().y - galley.size().y * 0.5), galley, theme::ink());
        if resp_opt.as_ref().map(|r| r.hovered()).unwrap_or(false) { ctx.set_cursor_icon(egui::CursorIcon::PointingHand); }
    }

    if now_open {
        st.anchor = rect;
        if was_open {
            // 键盘：Esc 收下拉；Up/Down 移动活动项；Enter 采用。筛选态下文字由上面的 TextEdit 真正接收。
            // 中文输入法组合/上屏期的 Esc/Enter 已由 app 层统一拦截（ime_enter_blocked / ime_esc_blocked）。
            let (esc, up, down, enter) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter)));
            if esc { close_font_menu(ctx, &mut st); }
            else {
                if up { st.active = if st.active == 0 || st.active == usize::MAX { rows - 1 } else { st.active - 1 }; font_scroll_to_active(&mut st, rows); }
                if down { st.active = if st.active == usize::MAX || st.active + 1 >= rows { 0 } else { st.active + 1 }; font_scroll_to_active(&mut st, rows); }
                if enter {
                    let idx = st.active.min(rows - 1);
                    picked = Some(if idx == 0 { None } else { options.get(idx - 1).map(|x| x.1.clone()) });
                    close_font_menu(ctx, &mut st);
                }
            }
        }
        if st.open == Some(id) {
            let visible_rows = rows.min(FONT_MAX_ROWS).max(1);
            let pad = 4.0_f32;
            let hint_h = 0.0_f32;
            let view_h = visible_rows as f32 * FONT_ROW_H;
            let popup_h = view_h + pad * 2.0 + hint_h;
            let screen = ctx.screen_rect();
            let below = rect.bottom() + 4.0;
            let top = if below + popup_h <= screen.bottom() - 8.0 { below } else { (rect.top() - 4.0 - popup_h).max(screen.top() + 8.0) };
            let popup_x = rect.left().min(screen.right() - field_w - 8.0).max(screen.left() + 8.0);
            let base = egui::Rect::from_min_size(egui::pos2(popup_x, top), egui::vec2(field_w, popup_h));
            if let Some(ptr) = ctx.input(|i| i.pointer.hover_pos()) {
                if base.contains(ptr) {
                    let dy = ctx.input_mut(|i| { let d = i.raw_scroll_delta.y; if d.abs() > 0.1 { i.raw_scroll_delta.y = 0.0; i.smooth_scroll_delta.y = 0.0; } d });
                    if dy.abs() > 0.1 { let max_scroll = (rows as f32 * FONT_ROW_H - view_h).max(0.0); st.scroll = (st.scroll - dy).clamp(0.0, max_scroll); }
                }
            }
            let enter_id = font_menu_enter_id(id);
            let alpha = crate::ui::motion::enter(ctx, enter_id, true, crate::ui::motion::QUICK);
            let dy = crate::ui::motion::slide_in(ctx, enter_id, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);
            let draws = base.translate(egui::vec2(0.0, dy));
            // 必须高于设置面板本身（面板是 Tooltip 层，同层子浮层会被父面板盖住、真实窗口里看不见）。
            egui::Area::new(egui::Id::new(("font_menu_popup", id))).order(egui::Order::Debug).fixed_pos(draws.min).show(ctx, |ui| {
                ui.set_opacity(alpha);
                ui.set_min_size(base.size());
                let pr = egui::Rect::from_min_size(draws.min, base.size());
                let _ = ui.allocate_rect(pr, egui::Sense::hover());
                crate::ui::a11y::region(ui, pr, egui::Id::new(("font_menu_list", id)), eframe::egui::accesskit::Role::ListBox, field_label);
                let pp = ui.painter();
                crate::ui::kit::paint_shadow(&pp, pr, theme::RADIUS_CARD, true);
                pp.rect_filled(pr, egui::Rounding::same(theme::RADIUS_CARD), theme::surface());
                let content = egui::Rect::from_min_size(egui::pos2(pr.left() + 4.0, pr.top() + pad), egui::vec2(pr.width() - 8.0, view_h));
                let clip = pp.with_clip_rect(content);
                let first = (st.scroll / FONT_ROW_H).floor().max(0.0) as usize;
                let last = ((st.scroll + view_h) / FONT_ROW_H).ceil() as usize + 1;
                let mut hovered_idx: Option<usize> = None;
                for idx in first..last.min(rows) {
                    let row_y = content.top() - st.scroll + idx as f32 * FONT_ROW_H;
                    let row_rect = egui::Rect::from_min_size(egui::pos2(content.left(), row_y), egui::vec2(content.width(), FONT_ROW_H));
                    let rr = row_rect.intersect(content);
                    if rr.height() <= 0.5 { continue; }
                    let r = crate::ui::a11y::interact_with(ui, rr, egui::Id::new(("font_option", id, idx)), if was_open { egui::Sense::click() } else { egui::Sense::hover() }, eframe::egui::accesskit::Role::ListBoxOption, label_at(idx).as_str(), |b| { b.set_selected(idx == selected_idx); });
                    if r.hovered() { hovered_idx = Some(idx); }
                    if r.clicked() && was_open {
                        picked = Some(if idx == 0 { None } else { options.get(idx - 1).map(|x| x.1.clone()) });
                        close_font_menu(ctx, &mut st);
                    }
                }
                if let Some(h) = hovered_idx { if st.open == Some(id) && h != st.active { st.active = h; } }
                for idx in first..last.min(rows) {
                    let row_y = content.top() - st.scroll + idx as f32 * FONT_ROW_H;
                    let row_rect = egui::Rect::from_min_size(egui::pos2(content.left(), row_y), egui::vec2(content.width(), FONT_ROW_H));
                    if !row_rect.intersects(content) { continue; }
                    if idx == selected_idx {
                        clip.rect_filled(row_rect.shrink2(egui::vec2(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_sel());
                        clip.rect_filled(egui::Rect::from_min_size(egui::pos2(row_rect.left() + 4.0, row_rect.center().y - 8.0), egui::vec2(2.0, 16.0)), egui::Rounding::same(1.0), theme::accent());
                    } else if idx == st.active {
                        clip.rect_filled(row_rect.shrink2(egui::vec2(0.0, 1.0)), egui::Rounding::same(theme::RADIUS_SMALL), theme::mix(theme::surface(), theme::ink(), 0.07));
                    }
                    let lc = if idx == st.active || idx == selected_idx { theme::ink() } else { theme::ink_dim() };
                    let preview_family = if idx > 0 { options.get(idx - 1).and_then(|(_, path)| crate::fonts::preview_family_for(ctx, path)) } else { None };
                    let cjk_capable = idx > 0 && options.get(idx - 1).is_some_and(|(n, path)| crate::fonts::is_cjk_font(n, path));
                    let sample = if id == "font_cjk" && cjk_capable { "永字八法 Aa" } else { "Aa Bb Mm 123" };
                    let sample_g = preview_family.as_ref().map(|family| pp.layout_no_wrap(sample.to_string(), egui::FontId::new(12.0, family.clone()), theme::ink_dim()));
                    let reserve = sample_g.as_ref().map(|g| g.size().x + 16.0).unwrap_or(0.0);
                    let family = preview_family.unwrap_or(egui::FontFamily::Proportional);
                    let mut j = egui::text::LayoutJob::simple_singleline(label_at(idx), egui::FontId::new(12.5, family), lc);
                    j.wrap = egui::text::TextWrapping::truncate_at_width((row_rect.width() - 24.0 - reserve).max(30.0));
                    let g = pp.layout_job(j);
                    clip.galley(egui::pos2(row_rect.left() + 12.0, row_rect.center().y - g.size().y * 0.5), g, lc);
                    if let Some(sg) = sample_g {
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
    if st.open == Some(id) || was_open {
        set_font_menu_state(ctx, st);
    }
    picked
}
// ============================================================ 设置分块 / 帮助气泡 / 分页默认

#[derive(Clone, Debug)]
struct HelpState {
    open: Option<&'static str>,
    /// 上一帧气泡矩形（屏幕坐标）：用于点外即关。
    bubble: egui::Rect,
}
impl Default for HelpState { fn default() -> Self { Self { open: None, bubble: egui::Rect::NOTHING } } }
fn help_state(ctx: &egui::Context) -> HelpState {
    ctx.data(|d| d.get_temp::<HelpState>(egui::Id::new("orditex_prefs_help_v1")).unwrap_or_default())
}
fn set_help_state(ctx: &egui::Context, st: HelpState) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("orditex_prefs_help_v1"), st));
}
pub(crate) fn help_bubble_open(ctx: &egui::Context) -> bool { help_state(ctx).open.is_some() }
fn clear_help(ctx: &egui::Context) { set_help_state(ctx, HelpState::default()); }

/// 软件独有功能的说明入口：尾部圆圈问号按钮，反馈沿用 kit 六态（hover/pressed 淡墨、focus accent_wash + 左缘条、
/// open=accent_sel 常态高亮、禁用/离开即时回落，动效 TICK），点击开/关一张与设置同纸面、同圆角、带浮层阴影的说明气泡；
/// 点外面或 Esc 关闭，读屏名包含功能标题与说明。
fn help_button(ui: &mut egui::Ui, ctx: &egui::Context, key: &'static str, subject: &str, text_zh: &str, text_en: &str, zh: bool) -> bool {
    let surface = theme::surface_2();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
    let a11y_name = if zh { format!("{subject}说明") } else { format!("About {subject}") };
    let mut st = help_state(ctx);
    let expanded_before = st.open == Some(key);
    let resp = crate::ui::a11y::interact_with(ui, rect, egui::Id::new(("orditex_help_button", key)), egui::Sense::click(), eframe::egui::accesskit::Role::Button, a11y_name.as_str(), |b| { b.set_expanded(expanded_before); });
    let mut open = st.open == Some(key);
    // Press outside the previous bubble and outside this button closes.
    if let Some(pos) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
        if st.open.is_some() && !rect.contains(pos) && !st.bubble.contains(pos) {
            open = false;
        }
    }
    if crate::ui::kit::activated(ui, &resp) { open = !open; }
    // Esc 先收气泡：外层 draw_prefs 看到气泡仍开着时不会关整个设置，由这里消费这一下 Esc。
    if open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) { open = false; }
    let state = if open { crate::ui::kit::State::Selected } else { crate::ui::kit::state_of(&resp, false) };
    let p = ui.painter();
    let c = rect.center();
    let on = surface;
    // 普通的无圈问号：静止只是一枚很淡的 ?，hover/pressed 才浮出极淡的底，focus 用 accent_wash + 左缘条，
    // 打开时 accent_wash + accent 字色。没有常显圆圈/描边，不再抢滑杆的注意力。
    let fill_target = match state {
        crate::ui::kit::State::Rest | crate::ui::kit::State::Selected => on,
        crate::ui::kit::State::Disabled => crate::ui::kit::tint(on, state),
        crate::ui::kit::State::Focus => theme::accent_wash(),
        other => crate::ui::kit::tint(on, other),
    };
    let fill = if matches!(state, crate::ui::kit::State::Focus | crate::ui::kit::State::Disabled) {
        crate::ui::motion::snap_color(ctx, egui::Id::new(("orditex_help_fill", key)), fill_target)
    } else {
        crate::ui::motion::color(ctx, egui::Id::new(("orditex_help_fill", key)), fill_target, crate::ui::motion::TICK)
    };
    if fill != on {
        p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), fill);
    }
    if state == crate::ui::kit::State::Focus { crate::ui::kit::focus_bar(p, rect); }
    let fg_target = match state {
        crate::ui::kit::State::Rest | crate::ui::kit::State::Disabled => theme::ink_faint(),
        crate::ui::kit::State::Selected | crate::ui::kit::State::Focus => theme::accent(),
        _ => theme::ink(),
    };
    let fg = if matches!(state, crate::ui::kit::State::Focus | crate::ui::kit::State::Disabled | crate::ui::kit::State::Selected) {
        crate::ui::motion::snap_color(ctx, egui::Id::new(("orditex_help_fg", key)), fg_target)
    } else {
        crate::ui::motion::color(ctx, egui::Id::new(("orditex_help_fg", key)), fg_target, crate::ui::motion::TICK)
    };
    let g = p.layout_no_wrap("?".to_string(), egui::FontId::proportional(12.5), fg);
    p.galley(c - g.size() * 0.5 + egui::vec2(0.0, 0.5), g, fg);
    if resp.hovered() {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    st.open = if open { Some(key) } else if st.open == Some(key) { None } else { st.open };
    if open {
        let text = if zh { text_zh } else { text_en };
        let screen = ctx.screen_rect();
        let bw = 296.0_f32.min((screen.width() - 24.0).max(180.0));
        let font = egui::FontId::proportional(12.0);
        let job = egui::text::LayoutJob::simple(text.to_string(), font, theme::ink(), bw - 24.0);
        let galley = ctx.fonts(|f| f.layout_job(job));
        let bh = galley.size().y + 20.0;
        let x = (rect.left() - 8.0).clamp(screen.left() + 12.0, (screen.right() - bw - 12.0).max(screen.left() + 12.0));
        let below = rect.bottom() + 8.0;
        let y = if below + bh <= screen.bottom() - 8.0 { below } else { (rect.top() - bh - 8.0).max(screen.top() + 8.0) };
        let enter_id = egui::Id::new(("orditex_help_enter", key));
        let alpha = crate::ui::motion::enter(ctx, enter_id, true, crate::ui::motion::QUICK);
        let dy = crate::ui::motion::slide_in(ctx, enter_id, true, crate::ui::motion::QUICK, crate::ui::motion::SLIDE_POPOVER);
        let draws = egui::pos2(x, y + dy);
        egui::Area::new(egui::Id::new(("orditex_help_bubble", key))).order(egui::Order::Debug).fixed_pos(draws).show(ctx, |ui| {
            ui.set_opacity(alpha);
            let bubble = egui::Rect::from_min_size(draws, egui::vec2(bw, bh));
            let _ = ui.allocate_rect(bubble, egui::Sense::hover());
            crate::ui::a11y::region(ui, bubble, egui::Id::new(("orditex_help_region", key)), eframe::egui::accesskit::Role::Tooltip, text);
            let pp = ui.painter();
            crate::ui::kit::paint_shadow(&pp, bubble, theme::RADIUS_CARD, true);
            pp.rect_filled(bubble, egui::Rounding::same(theme::RADIUS_CARD), theme::surface());
            pp.rect_stroke(bubble, egui::Rounding::same(theme::RADIUS_CARD), egui::Stroke::new(1.0_f32, theme::line_soft()));
            pp.galley(egui::pos2(bubble.left() + 12.0, bubble.top() + 10.0), galley, theme::ink());
        });
        st.bubble = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(bw, bh));
    } else {
        st.bubble = egui::Rect::NOTHING;
    }
    set_help_state(ctx, st);
    open
}

/// 设置分块：纸面微抬的圆角卡片 + 标题 + 可选问号说明 + 右侧「默认」按钮（只恢复本块参数）。
/// 返回 true 表示本帧点了这一块的默认按钮。
fn prefs_block<R>(ui: &mut egui::Ui, zh: bool, key: &'static str, title: &str, help: Option<(&'static str, &'static str, &'static str)>, add: impl FnOnce(&mut egui::Ui) -> R) -> (bool, R) {
    let mut reset = false;
    let outer_w = ui.available_width();
    let on = theme::surface_2();
    let ctx = ui.ctx().clone();
    let inner = egui::Frame::none()
        .fill(on)
        .stroke(egui::Stroke::new(1.0_f32, theme::line_soft()))
        .rounding(egui::Rounding::same(theme::RADIUS_CARD))
        .inner_margin(egui::Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_width((outer_w - 28.0).max(120.0));
            // 卡片底色是 surface_2；egui 滑条轨道直接用 widgets.inactive.bg_fill（默认也是 surface_2）→ 会与卡底同色消失。
            // 只在分块内部把控件静止底色朝墨色偏一档：轨道、按钮、勾选框在纸面卡上都清晰可见（深浅主题通吃）。
            let vis = &mut ui.style_mut().visuals;
            vis.widgets.inactive.bg_fill = theme::mix(on, theme::ink(), 0.24);
            vis.widgets.inactive.weak_bg_fill = theme::mix(on, theme::ink(), 0.08);
            vis.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, theme::line_strong());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).size(13.0).strong().color(theme::ink()));
                if let Some((hkey, zh_text, en_text)) = help {
                    help_button(ui, &ctx, hkey, title, zh_text, en_text, zh);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if zh { "默认" } else { "Default" };
                    let font = egui::FontId::proportional(12.0);
                    let w = (ui.painter().layout_no_wrap(label.to_string(), font.clone(), theme::ink()).size().x + 22.0).max(54.0);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::hover());
                    let resp = crate::ui::kit::button(ui, r, crate::ui::kit::Button { id: egui::Id::new(("prefs_block_default", key)), label, kind: crate::ui::kit::ButtonKind::Ghost, on, enabled: true, busy: None, a11y: if zh { "恢复本块默认" } else { "Reset block" }, font });
                    if crate::ui::kit::activated(ui, &resp) { reset = true; }
                });
            });
            ui.add_space(6.0);
            add(ui)
        });
    ui.add_space(10.0);
    (reset, inner.inner)
}

fn prefs_small_label(ui: &mut egui::Ui, zh: bool, cn: &'static str, en: &'static str) {
    ui.label(egui::RichText::new(if zh { cn } else { en }).size(12.0).color(theme::ink_dim()));
}
/// 首选项统一滑条：方形手柄、accent/paper 主题色、无描边（颜色与开关同一套角色）。`key` 决定稳定 Id 与动效缓存；
/// `reserve` 是同一行里滑条后面还要放的值/按钮/问号的总宽，用来把滑条宽度自适应到剩余空间。
fn prefs_kit_slider(ui: &mut egui::Ui, key: &'static str, value: &mut f32, range: std::ops::RangeInclusive<f32>, step: f32, reserve: f32, a11y: &str) -> bool {
    let width = (ui.available_width() - reserve).clamp(72.0, 256.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    crate::ui::kit::slider(ui, rect, egui::Id::new(("prefs_slider", key)), value, range, step, true, a11y)
}
/// 多档字重滑条：只在当前字体真实存在的字重档位之间切换（不产生中间值）。
fn prefs_stepped_slider(ui: &mut egui::Ui, key: &'static str, value: &mut u16, stops: &[u16], reserve: f32, a11y: &str) -> bool {
    let width = (ui.available_width() - reserve).clamp(72.0, 256.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    crate::ui::kit::stepped_slider(ui, rect, egui::Id::new(("prefs_slider", key)), value, stops, true, a11y)
}
const PREF_LABEL_W: f32 = 84.0;
const PREF_VALUE_W: f32 = 64.0;

/// 固定宽度的参数名（让每行滑条从同一 X 起点出发，不再因标签长短错位）。
fn prefs_grid_label(ui: &mut egui::Ui, label: &str, width: f32) {
    let p = ui.painter().clone();
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    p.text(egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink());
}

/// 固定宽度、右对齐的数值读数（小数点对齐；预留槽位让后方问号位置稳定）。
fn prefs_value_label(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Rect {
    let p = ui.painter().clone();
    let (r, _) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::hover());
    p.text(egui::pos2(r.right(), r.center().y), egui::Align2::RIGHT_CENTER, text, egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::ink_dim());
    r
}

/// 互斥选项胶囊行（替代原生 selectable_label / radio，统一纸墨组件语言，自动折行）。
fn prefs_choice_row<T: Copy + PartialEq>(ui: &mut egui::Ui, id_key: &'static str, options: &[(T, &str)], cur: T) -> Option<T> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        for (i, (val, label)) in options.iter().enumerate() {
            let tw = ui.painter().layout_no_wrap((*label).to_string(), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink()).size().x;
            let w = (tw + crate::ui::kit::CAPSULE_DOT + crate::ui::kit::CAPSULE_DOT_GAP + 24.0).max(64.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::hover());
            let resp = crate::ui::kit::capsule(ui, rect, egui::Id::new((id_key, i)), label, cur == *val, theme::surface(), true, eframe::egui::accesskit::Role::RadioButton, label);
            if crate::ui::kit::activated(ui, &resp) && cur != *val {
                picked = Some(*val);
            }
        }
    });
    picked
}

fn prefs_slider_row(ui: &mut egui::Ui, zh: bool, key: &'static str, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, step: f32, suffix: &str, fmt: impl Fn(f32) -> String) -> bool {
    let before = *value;
    let a11y = if zh { format!("{label}{}", suffix.trim()) } else { format!("{label}{suffix}") };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        prefs_grid_label(ui, label, PREF_LABEL_W);
        prefs_kit_slider(ui, key, value, range, step, 80.0, &a11y);
        ui.add_space(8.0);
        let val = fmt(*value);
        prefs_value_label(ui, &val, PREF_VALUE_W);
    });
    (*value - before).abs() > 1e-6
}

/// 页面底部「恢复本页默认」：只复位当前页的全部参数并同步运行时；不碰其它页。
fn reset_prefs_page(app: &mut OrditexApp, ctx: &egui::Context, page: u8) -> bool {
    match page {
        0 => {
            app.config.reset_appearance_page();
            crate::ui::appearance::clear_state(ctx);
            theme::set_mode(app.config.theme_mode());
            theme::apply_config(&app.config);
            theme::apply(ctx);
            crate::win::set_border_color("orditex");
            ctx.request_repaint();
        }
        1 => {
            app.config.reset_fonts_page();
            app.zoom = app.config.zoom;
            // 页边距也属于本页：按当前编辑区尺寸恢复对应档位（小窗 top 0 / 大窗 top 35），
            // 立即重算运行时显示值并写回当前档默认，而不是一律写大窗默认 top 35。
            app.reset_page_margins();
        }
        2 => {
            app.config.reset_language_page();
            app.lang = crate::i18n::Lang::Zh;
            crate::ui::motion::refresh(ctx, app.config.motion);
        }
        _ => {
            app.config.reset_save_page();
            app.hot_exit = app.config.hot_exit != HotExit::Off;
        }
    }
    true
}

/// 「字体与字号」页：字体选择直接排在页面上（不加块）；只有「正文排版」是一张独立设置卡，可单独恢复本块默认。
fn prefs_page_fonts(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    let ctx = ui.ctx().clone();
    let cjk_fonts = crate::fonts::selectable_font_files();
    let latin_fonts = cjk_fonts.clone();
    // 点击弹层外任意位置先收起下拉（命中用上一帧最终矩形；弹层自身/锚点内交给后续处理）。
    {
        let mut st = font_menu_state(&ctx);
        if let Some(_open_id) = st.open {
            if let Some(pos) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
                if !st.anchor.contains(pos) && !st.popup.contains(pos) {
                    close_font_menu(&ctx, &mut st);
                    set_font_menu_state(&ctx, st);
                }
            }
        }
    }

    // ---- 字体（普通页面内容，不是设置块）----
    prefs_small_label(ui, zh, "中文字体", "CJK font");
    let cjk_sel = if app.config.font_cjk.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_cjk)) };
    if let Some(pick) = font_select(ui, &ctx, "font_cjk", if zh { "中文字体" } else { "CJK font" }, cjk_sel.as_deref(), &cjk_fonts, zh) {
        match pick { Some(p) => app.config.font_cjk = p.to_string_lossy().into_owned(), None => app.config.font_cjk.clear() }
        *changed = true;
    }
    ui.add_space(8.0);
    prefs_small_label(ui, zh, "英文字体", "Latin font");
    let latin_sel = if app.config.font_latin.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_latin)) };
    if let Some(pick) = font_select(ui, &ctx, "font_latin", if zh { "英文字体" } else { "Latin font" }, latin_sel.as_deref(), &latin_fonts, zh) {
        match pick { Some(p) => app.config.font_latin = p.to_string_lossy().into_owned(), None => app.config.font_latin.clear() }
        *changed = true;
    }
    // 字重档位来自刚选定的中文字体族（Auto 时是默认字族）。换字体后旧字重若不存在，吸附到最近的真实档位。
    let weight_base: Option<std::path::PathBuf> = if app.config.font_cjk.is_empty() { None } else { Some(std::path::PathBuf::from(&app.config.font_cjk)) };
    let weight_stops = crate::fonts::available_weights(weight_base.as_deref());
    let snapped_weight = crate::fonts::nearest_weight(&weight_stops, app.config.font_weight);
    if snapped_weight != app.config.font_weight {
        app.config.font_weight = snapped_weight;
        *changed = true;
    }
    ui.add_space(16.0);

    // ---- 设置卡：正文排版（唯一需要成块的排版区域）----
    let (reset_typo, _) = prefs_block(ui, zh, "fonts-typography", if zh { "正文排版" } else { "Body typography" }, None, |ui| {
        let mut zoom = app.config.zoom;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            prefs_grid_label(ui, if zh { "正文字号" } else { "Body text size" }, PREF_LABEL_W);
            let mut zoom_v = zoom;
            if prefs_kit_slider(ui, "fonts_zoom", &mut zoom_v, 0.7..=2.0, 0.05, 80.0, if zh { "正文字号" } else { "Body text size" }) {
                zoom = (zoom_v * 100.0).round() / 100.0;
                *changed = true;
            }
            ui.add_space(8.0);
            prefs_value_label(ui, &format!("{:.0}%", zoom * 100.0), PREF_VALUE_W);
            ui.add_space(6.0);
            let minus_box = ui.allocate_exact_size(egui::vec2(28.0, 24.0), egui::Sense::hover()).0;
            let mresp = crate::ui::kit::button(ui, minus_box, crate::ui::kit::Button { id: egui::Id::new("prefs_zoom_minus"), label: "A-", kind: crate::ui::kit::ButtonKind::Ghost, on: theme::surface_2(), enabled: true, busy: None, a11y: "A-", font: egui::FontId::new(11.5, egui::FontFamily::Proportional) });
            if crate::ui::kit::activated(ui, &mresp) { zoom = (zoom - 0.1).max(0.7); *changed = true; }
            ui.add_space(4.0);
            let plus_box = ui.allocate_exact_size(egui::vec2(28.0, 24.0), egui::Sense::hover()).0;
            let presp = crate::ui::kit::button(ui, plus_box, crate::ui::kit::Button { id: egui::Id::new("prefs_zoom_plus"), label: "A+", kind: crate::ui::kit::ButtonKind::Ghost, on: theme::surface_2(), enabled: true, busy: None, a11y: "A+", font: egui::FontId::new(11.5, egui::FontFamily::Proportional) });
            if crate::ui::kit::activated(ui, &presp) { zoom = (zoom + 0.1).min(2.0); *changed = true; }
        });
        if (zoom - app.config.zoom).abs() > 0.001 { app.config.zoom = zoom; app.zoom = zoom; *changed = true; }

        // 字重：多档滑条，只列出当前字体真实存在的字重面（字体自身没有的中间值不生成、不合成）。
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            prefs_grid_label(ui, if zh { "基础字重" } else { "Base weight" }, PREF_LABEL_W);
            let mut weight = app.config.font_weight;
            if prefs_stepped_slider(ui, "font_weight", &mut weight, &weight_stops, 104.0, if zh { "基础字重" } else { "Base weight" }) {
                if weight != app.config.font_weight {
                    app.config.font_weight = weight;
                    *changed = true;
                }
            }
            ui.add_space(8.0);
            prefs_value_label(ui, &format!("{}", app.config.font_weight), PREF_VALUE_W);
            ui.add_space(4.0);
            help_button(ui, &ctx, "prefs_weight_help", if zh { "基础字重" } else { "Base weight" },
                "滑条的每一档都是当前字体真实存在的字重（读取字体的字重表），不合成字体没有的中间值。Markdown 粗体使用同族已有的真实粗体档；字族没有更重档位时保持当前档，不再描边或膨胀。",
                "Each stop is a real weight present in the current font family (read from its weight table); missing intermediate weights are never synthesized. Markdown bold switches to a heavier real face in the same family, or stays at the current weight when none exists — no outline or bitmap emboldening.", zh);
        });
        ui.add_space(8.0);
        let mut line_spacing = app.config.line_spacing;
        if prefs_slider_row(ui, zh, "line_spacing", if zh { "行距" } else { "Line spacing" }, &mut line_spacing, 1.0..=2.6, 0.02, "", |v| format!("{v:.2}×")) {
            app.config.line_spacing = (line_spacing * 100.0).round() / 100.0;
            *changed = true;
        }
        ui.add_space(8.0);
        let mut cjk_sp = app.config.cjk_letter_spacing;
        if prefs_slider_row(ui, zh, "cjk_tracking", if zh { "中文字距" } else { "CJK tracking" }, &mut cjk_sp, -1.0..=8.0, 0.1, " pt", |v| format!("{v:+.1} pt")) {
            app.config.cjk_letter_spacing = (cjk_sp * 10.0).round() / 10.0;
            *changed = true;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            prefs_grid_label(ui, if zh { "英文字距" } else { "Latin tracking" }, PREF_LABEL_W);
            let mut v = app.config.latin_letter_spacing;
            if prefs_kit_slider(ui, "latin_tracking", &mut v, -1.0..=8.0, 0.1, 112.0, if zh { "英文字距 pt" } else { "Latin tracking pt" }) {
                app.config.latin_letter_spacing = (v * 10.0).round() / 10.0;
                *changed = true;
            }
            ui.add_space(8.0);
            prefs_value_label(ui, &format!("{:+.1} pt", app.config.latin_letter_spacing), PREF_VALUE_W);
            ui.add_space(4.0);
            help_button(ui, &ctx, "prefs_latin_tracking_help", if zh { "英文字距" } else { "Latin tracking" },
                "只调英文单词内部字母之间的距离，不影响汉字，也不改变词间空格。",
                "Adjusts spacing between letters inside English words only; Chinese text and word gaps are untouched.", zh);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            prefs_grid_label(ui, if zh { "英文词距" } else { "Word spacing" }, PREF_LABEL_W);
            let mut v = app.config.latin_word_spacing;
            if prefs_kit_slider(ui, "word_spacing", &mut v, -2.0..=16.0, 0.1, 112.0, if zh { "英文词距 pt" } else { "Word spacing pt" }) {
                app.config.latin_word_spacing = (v * 10.0).round() / 10.0;
                *changed = true;
            }
            ui.add_space(8.0);
            prefs_value_label(ui, &format!("{:+.1} pt", app.config.latin_word_spacing), PREF_VALUE_W);
            ui.add_space(4.0);
            help_button(ui, &ctx, "prefs_word_spacing_help", if zh { "英文词距" } else { "Word spacing" },
                "只增减英文单词之间空格的宽度，不拆散单词；中文没有词距概念，不受影响。",
                "Only widens or tightens the spaces between English words; letters stay together and Chinese text is unaffected.", zh);
        });

        // 实时预览：与编辑器共用同一 Typography + layout_plain_text（中文只吃中文字距，英文单词吃英文字距，
        // 词间空格吃词距），所见即所得。
        ui.add_space(12.0);
        let typo = crate::ui::editor::Typography::for_app(app);
        let ppp = ctx.pixels_per_point().max(1.0);
        let px = (15.0 * typo.zoom * ppp).round().max(8.0) / ppp;
        let pfont = egui::FontId::new(px, egui::FontFamily::Name("body".into()));
        let prow_h = ctx.fonts(|f| f.row_height(&pfont));
        let pline_h = prow_h * typo.line_spacing;
        let samples: [(&str, bool); 3] = [
            ("春风又绿江南岸，明月何时照我还。", false),
            ("The quick brown fox jumps over 13 lazy dogs.", false),
            ("重点：基础字重与 Markdown 粗体叠加。", true),
        ];
        let box_w = (ui.available_width() - 2.0).clamp(240.0, 620.0);
        let pad = 14.0;
        let box_h = pline_h * samples.len() as f32 + pad * 2.0;
        let (prect, _) = ui.allocate_exact_size(egui::vec2(box_w, box_h), egui::Sense::hover());
        let pp = ui.painter();
        pp.rect_filled(prect, egui::Rounding::same(theme::RADIUS_CARD), theme::surface());
        pp.rect_stroke(prect, egui::Rounding::same(theme::RADIUS_CARD), egui::Stroke::new(1.0_f32, theme::line_soft()));
        for (i, (text, strong)) in samples.iter().enumerate() {
            let pf = egui::FontId::new(px, egui::FontFamily::Name(if *strong { "body-bold".into() } else { "body".into() }));
            let pl = crate::ui::editor::layout_plain_text(text, &pf, theme::ink(), &typo);
            let galley = ctx.fonts(|f| f.layout_job(pl.job));
            let row_top = prect.top() + pad + i as f32 * pline_h;
            let pos = egui::pos2(prect.left() + pad + 1.0, row_top + (pline_h - galley.size().y) * 0.5);
            pp.galley(pos, galley, theme::ink());
        }
    });
    if reset_typo {
        app.config.reset_typography_block();
        app.zoom = app.config.zoom;
        *changed = true;
    }

    // ---- 页边距：独立设置卡，右上角「默认」只恢复这一组页边距参数（局部复位，不动字号/行距/字体）----
    // 卡内每个滑条/开关走 app.set_page_margin_*（内部已持久化并同步运行时），不置 `*changed` 避免每帧重装字体。
    ui.add_space(8.0);
    let (reset_margins, _) = prefs_block(
        ui,
        zh,
        "page-margins",
        if zh { "页边距" } else { "Page margins" },
        Some((
            "prefs_margins_help",
            "默认正文版心自动居中（左右留白对称、最低各 30pt），下边距 100pt；上边距随编辑区宽度自动取值：窄窗 0pt、宽窗（≥1200pt）35pt。重置按当前编辑区尺寸恢复对应档位的默认边距。可拖动正文里的页边轮廓手柄，或用这里的滑条手拉调整数值，改动自动保存。手动调整上边距后固定为手调值；手动调整左、右边距后退出自动居中；窗口空间不足放不下设定边距时，优先保住正文版心大小，把边距向内挤压并保留最低边距（左右各 30pt、上下各 20pt）。右上角「默认」只恢复本组页边距，不影响字号、行距等其它设置。",
            "By default the text column is auto-centered (symmetric side margins, minimum 30pt each) with a 100pt bottom margin. The top margin follows the editor width: 0pt in narrow windows and 35pt in wide windows (1200pt or more). Resetting restores the defaults for the current editor width. Drag the margin guides on the page or use these sliders; changes are saved automatically. Adjusting the top margin fixes it at the dragged value; adjusting left or right margins turns off auto-centering. When window space is insufficient, margins squeeze inward to preserve the text body size while retaining minimum margins. The Default button here resets only these margins and leaves font size and line spacing untouched.",
        )),
        |ui| {
            let mut av = app.config.page_margins.auto_x;
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(30.0, 24.0), egui::Sense::hover());
                if crate::ui::kit::switch(ui, rect, egui::Id::new("prefs_margin_auto_x"), av, true, if zh { "自动居中" } else { "Auto-center" }) { av = !av; }
                ui.add_space(6.0);
                ui.label(egui::RichText::new(if zh { "自动居中" } else { "Auto-center" }).size(12.0).color(theme::ink()));
            });
            if av != app.config.page_margins.auto_x {
                app.set_page_margin_auto_x(av);
            }
            ui.add_space(8.0);
            let mut ml = app.page_margins.left;
            if prefs_slider_row(ui, zh, "margin_left_pt", if zh { "左页边距" } else { "Left margin" }, &mut ml, 0.0..=800.0, 1.0, " pt", |v| format!("{v:.0} pt")) {
                app.set_page_margin_manual(crate::ui::editor::MarginEdge::Left, ml);
            }
            ui.add_space(8.0);
            let mut mr = app.page_margins.right;
            if prefs_slider_row(ui, zh, "margin_right_pt", if zh { "右页边距" } else { "Right margin" }, &mut mr, 0.0..=800.0, 1.0, " pt", |v| format!("{v:.0} pt")) {
                app.set_page_margin_manual(crate::ui::editor::MarginEdge::Right, mr);
            }
            ui.add_space(8.0);
            let mut mt = app.page_margins.top;
            if prefs_slider_row(ui, zh, "margin_top_pt", if zh { "上边距" } else { "Top margin" }, &mut mt, 0.0..=200.0, 1.0, " pt", |v| format!("{v:.0} pt")) {
                app.set_page_margin_manual(crate::ui::editor::MarginEdge::Top, mt);
            }
            ui.add_space(8.0);
            let mut mb = app.page_margins.bottom;
            if prefs_slider_row(ui, zh, "margin_bottom_pt", if zh { "下边距" } else { "Bottom margin" }, &mut mb, 0.0..=240.0, 1.0, " pt", |v| format!("{v:.0} pt")) {
                app.set_page_margin_manual(crate::ui::editor::MarginEdge::Bottom, mb);
            }
        },
    );
    if reset_margins {
        app.reset_page_margins();
    }
}

/// 「语言与启动」页：普通页面排版（不加块）；整页默认由底栏「恢复本页默认」负责。
fn prefs_page_language_startup(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    prefs_small_label(ui, zh, "界面语言", "Language");
    ui.add_space(4.0);
    if let Some(l) = prefs_choice_row(ui, "prefs_lang_choice", &[(crate::i18n::Lang::Zh, "中文"), (crate::i18n::Lang::En, "English")], app.lang) {
        app.lang = l;
        app.config.lang = l.as_config().to_string();
        *changed = true;
    }
    ui.add_space(20.0);
    prefs_small_label(ui, zh, "启动时", "On startup");
    use crate::config::StartupMode;
    ui.add_space(4.0);
    let modes: Vec<(StartupMode, &str)> = vec![
        (StartupMode::Welcome, if zh { "欢迎页" } else { "Welcome" }),
        (StartupMode::File, if zh { "文件模式" } else { "File" }),
        (StartupMode::Project, if zh { "工程模式" } else { "Project" }),
    ];
    if let Some(mode) = prefs_choice_row(ui, "prefs_startup_choice", &modes, app.config.startup()) {
        app.config.set_startup(mode);
        *changed = true;
    }
    ui.add_space(20.0);
    prefs_small_label(ui, zh, "界面动效", "Motion");
    use crate::config::MotionPref;
    ui.add_space(4.0);
    let opts: Vec<(MotionPref, &str)> = vec![
        (MotionPref::System, if zh { "跟随系统" } else { "Follow Windows" }),
        (MotionPref::Gentle, if zh { "轻柔" } else { "Gentle" }),
        (MotionPref::Off, if zh { "关闭" } else { "Off" }),
    ];
    if let Some(m) = prefs_choice_row(ui, "prefs_motion_choice", &opts, app.config.motion) {
        app.config.motion = m;
        crate::ui::motion::refresh(ui.ctx(), m);
        *changed = true;
    }
    ui.add_space(20.0);
    prefs_small_label(ui, zh, "欢迎页", "Welcome page");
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

/// 「保存与恢复」页：会话与自动保存是普通页面内容；只有「版本历史」成块并带自己的「默认」，长说明收进问号气泡。
fn prefs_page_save_recover(ui: &mut egui::Ui, app: &mut OrditexApp, zh: bool, changed: &mut bool) {
    // ---- 会话与自动保存：普通页面内容，不加块（保持原来的紧凑排布）----
    prefs_small_label(ui, zh, "关闭时", "On exit");
    ui.add_space(4.0);
    let exit_modes: Vec<(HotExit, &str)> = vec![
        (HotExit::Off, if zh { "不保存" } else { "Off" }),
        (HotExit::OnExit, if zh { "保存会话" } else { "Save session" }),
        (HotExit::OnExitAndWindowClose, if zh { "保存会话和窗口布局" } else { "Save session and window layout" }),
    ];
    if let Some(mode) = prefs_choice_row(ui, "prefs_hot_exit_choice", &exit_modes, app.config.hot_exit) {
        app.config.hot_exit = mode;
        app.hot_exit = mode != HotExit::Off;
        *changed = true;
        if mode == HotExit::Off {
            if let Some(root) = app.session_root() {
                crate::session::clear(&root, std::process::id(), true);
            }
        }
    }
    ui.add_space(16.0);
    prefs_small_label(ui, zh, "自动保存", "Autosave");
    let mut secs = app.config.autosave_secs;
    ui.horizontal(|ui| {
        let mut secsf = secs as f32;
        if prefs_kit_slider(ui, "autosave_secs", &mut secsf, 0.0..=300.0, 15.0, 52.0, if zh { "自动保存间隔" } else { "Autosave interval" }) {
            secs = secsf.round().clamp(0.0, 300.0) as u32;
        }
        let readout = if secs == 0 { if zh { "关".to_string() } else { "off".to_string() } } else { format!("{secs} s") };
        ui.label(egui::RichText::new(readout).size(11.5).color(theme::ink_faint()));
    });
    if secs != app.config.autosave_secs {
        app.config.autosave_secs = secs;
        *changed = true;
    }
    ui.add_space(18.0);

    // ---- 设置卡：版本历史（仅工程模式）——页面上唯一需要成块的保存/恢复项 ----
    let help_zh = "仅工程模式。保存时内容有变化自动记录快照，手动「建立快照」包含未保存修改。自动快照超过保留时间、且已有保留数量的更新自动快照时清理；手动快照与保护点不自动清理。入口：工程 → 版本历史。";
    let help_en = "Projects only. Saving records a snapshot when content changed; New snapshot includes unsaved edits. Automatic snapshots older than the retention time are pruned once enough newer ones remain (retention count). Manual snapshots and safety points are never pruned. Open via Project → Version history.";
    let (reset_timeline, _) = prefs_block(ui, zh, "save-timeline", if zh { "版本历史 · 仅工程" } else { "Version history · projects" }, Some(("prefs_timeline_help", help_zh, help_en)), |ui| {
        let enabled = app.config.timeline_enabled;
        let cb_label = if zh { "保存时自动记录该文件快照" } else { "Record this file's snapshot on save" };
        let cb_w = ui.painter().layout_no_wrap(cb_label.to_string(), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink()).size().x + 34.0;
        let (cb_rect, _) = ui.allocate_exact_size(egui::vec2(cb_w, 24.0), egui::Sense::hover());
        if crate::ui::kit::checkbox(ui, cb_rect, egui::Id::new("prefs_timeline_enabled_cb"), cb_label, if enabled { crate::ui::kit::Check::On } else { crate::ui::kit::Check::Off }, true, cb_label) {
            app.config.timeline_enabled = !enabled;
            *changed = true;
        }
        if app.config.timeline_enabled {
            ui.add_space(6.0);
            let mut mb = app.config.timeline_max_mb;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let label = if zh { "快照容量上限" } else { "Snapshot size limit" };
                prefs_grid_label(ui, label, 100.0);
                let mut vf = mb as f32;
                if prefs_kit_slider(ui, "timeline_max_mb", &mut vf, 32.0..=2048.0, 32.0, 100.0, label) {
                    let v = vf.round().clamp(32.0, 2048.0) as u32;
                    if v != app.config.timeline_max_mb {
                        mb = v;
                        app.config.timeline_max_mb = v;
                        *changed = true;
                    }
                }
                ui.add_space(8.0);
                prefs_value_label(ui, &format!("{mb} MB"), 72.0);
            });
            let mut days = app.config.timeline_keep_days;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let label = if zh { "快照保留时间" } else { "Snapshot retention time" };
                prefs_grid_label(ui, label, 100.0);
                let mut vf = days as f32;
                if prefs_kit_slider(ui, "timeline_keep_days", &mut vf, 1.0..=365.0, 1.0, 100.0, label) {
                    let v = vf.round().clamp(1.0, 365.0) as u32;
                    if v != app.config.timeline_keep_days {
                        days = v;
                        app.config.timeline_keep_days = v;
                        *changed = true;
                    }
                }
                ui.add_space(8.0);
                prefs_value_label(ui, &format!("{days} {}", if zh { "天" } else { "d" }), 72.0);
            });
            let mut recent = app.config.timeline_keep_recent;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let label = if zh { "快照保留数量" } else { "Snapshot retention count" };
                prefs_grid_label(ui, label, 100.0);
                let mut vf = recent as f32;
                if prefs_kit_slider(ui, "timeline_keep_recent", &mut vf, 4.0..=200.0, 1.0, 100.0, label) {
                    let v = vf.round().clamp(4.0, 200.0) as u32;
                    if v != app.config.timeline_keep_recent {
                        recent = v;
                        app.config.timeline_keep_recent = v;
                        *changed = true;
                    }
                }
                ui.add_space(8.0);
                prefs_value_label(ui, &format!("{recent} {}", if zh { "个" } else { "kept" }), 72.0);
            });
            ui.add_space(6.0);
            if let Some(root) = app.project.as_ref().map(|p| p.root().to_path_buf()) {
                let store = orditex_store::timeline::HistoryStore::new(&root);
                if let Ok(u) = store.usage() {
                    let usage_text = if zh {
                        format!("已用 {} · {} 个历史版本", crate::ui::format_kb_or_mb(u.total_bytes), u.versions)
                    } else {
                        format!("Using {} · {} versions", crate::ui::format_kb_or_mb(u.total_bytes), u.versions)
                    };
                    let ur = ui.allocate_exact_size(egui::vec2(ui.available_width().min(420.0), 20.0), egui::Sense::hover()).0;
                    ui.painter().text(egui::pos2(ur.left(), ur.center().y), egui::Align2::LEFT_CENTER, usage_text, egui::FontId::new(11.5, egui::FontFamily::Proportional), theme::ink_dim());
                    ui.interact(ur, egui::Id::new("prefs_timeline_usage_tip"), egui::Sense::hover())
                        .on_hover_text(if zh { format!("内容存储块共 {} 个", u.chunks) } else { format!("{} content chunks", u.chunks) });
                }
                ui.add_space(4.0);
                let prune_label = if zh { "立即清理" } else { "Prune now" };
                let pw = (ui.painter().layout_no_wrap(prune_label.to_string(), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink()).size().x + 28.0).max(84.0);
                let (prect, _) = ui.allocate_exact_size(egui::vec2(pw, 28.0), egui::Sense::hover());
                let pbtn = crate::ui::kit::button(ui, prect, crate::ui::kit::Button {
                    id: egui::Id::new("prefs_timeline_prune_now"),
                    label: prune_label,
                    kind: crate::ui::kit::ButtonKind::Secondary,
                    on: theme::surface_2(),
                    enabled: true,
                    busy: None,
                    a11y: prune_label,
                    font: egui::FontId::new(12.5, egui::FontFamily::Proportional),
                });
                if crate::ui::kit::activated(ui, &pbtn) {
                    let policy = orditex_store::TimelinePolicy { max_bytes: u64::from(app.config.timeline_max_mb) * 1024 * 1024, keep_days: app.config.timeline_keep_days as u64, keep_recent: app.config.timeline_keep_recent as usize, protect_manual: true };
                    match store.prune(&policy) {
                        Ok(r) => app.notify_info(if zh {
                            format!("已清理 {} 个旧版本，释放 {}；当前共占用 {}", r.removed_versions, crate::ui::format_kb_or_mb(r.freed_bytes), crate::ui::format_kb_or_mb(r.remaining_bytes))
                        } else {
                            format!("Removed {} old versions, freed {}; now using {}", r.removed_versions, crate::ui::format_kb_or_mb(r.freed_bytes), crate::ui::format_kb_or_mb(r.remaining_bytes))
                        }),
                        Err(e) => app.last_error = Some(format!("清理失败：{e}")),
                    }
                }
            }
        }
    });
    if reset_timeline {
        app.config.reset_timeline_block();
        *changed = true;
    }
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

#[cfg(test)]
mod font_filter_tests {
    use super::font_matches;
    use std::path::Path;
    #[test]
    fn pinyin_full_initials_and_spaces_match_chinese_font_names() {
        let p = Path::new("C:/Windows/Fonts/simhei.ttf");
        assert!(font_matches("微软雅黑", p, "weiruan"));
        assert!(font_matches("微软雅黑", p, "weiruanyahei"));
        assert!(font_matches("微软雅黑", p, "wei ruan"));
        assert!(font_matches("微软雅黑", p, "wryh"));
        assert!(font_matches("微软雅黑", p, "yahei"));
        assert!(font_matches("汉仪旗黑 35简", p, "hanyiqihei"));
        assert!(font_matches("汉仪旗黑 35简", p, "hyqh"));
        assert!(font_matches("华文中宋", p, "huawen"));
        assert!(font_matches("华文中宋", p, "hwzs"));
        assert!(font_matches("方正中黑", p, "fangzheng"));
        assert!(font_matches("Microsoft YaHei & Microsoft YaHei UI", p, "weiruan"));
        assert!(font_matches("Microsoft YaHei & Microsoft YaHei UI", p, "wryh"));
        assert!(font_matches("Microsoft YaHei & Microsoft YaHei UI", p, "微软"), "IME may commit Chinese for pinyin input");
        assert!(font_matches("Microsoft YaHei & Microsoft YaHei UI", p, "微"), "partial Chinese commit still matches by pinyin");
        assert!(font_matches("SimSun & NSimSun", p, "songti"));
        assert!(font_matches("Source Han Sans SC", p, "siyuanheiti"));
        assert!(!font_matches("微软雅黑", p, "weiruans"));
        assert!(!font_matches("微软雅黑", p, "abcdef"));
        // Direct display/filename matches still work for Latin names and extensions.
        assert!(font_matches("Cascadia Mono", Path::new("C:/x/cascadiamono.ttf"), "cascadia"));
        assert!(font_matches("Some Font", Path::new("C:/x/qihei-35.ttf"), "qihei"));
        assert!(font_matches("Arial", p, "  "));
    }
}
