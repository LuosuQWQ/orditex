//! 极简欢迎页（产品批一）：只有「新建文本」「新建工程…」两个主操作，不展示模板/样张/长说明。
//! 欢迎态时 app.draw_window 还会隐藏侧栏、把手、标签栏、工具栏、状态栏，起页就像纯文本编辑器。

use eframe::egui::{self, Align2, FontFamily, FontId, Pos2, Rect, RichText, Vec2};

use crate::app::LumenApp;
use crate::theme;
use crate::ui::kit;

#[derive(Clone, Debug)]
pub struct WelcomeState {
    pub scroll: f32,
    pub content_h: f32,
    pub view: Rect,
    pub new_text_hit: Rect,
    pub new_project_hit: Rect,
}

impl Default for WelcomeState {
    fn default() -> Self {
        Self { scroll: 0.0, content_h: 0.0, view: Rect::NOTHING, new_text_hit: Rect::NOTHING, new_project_hit: Rect::NOTHING }
    }
}

pub fn title_text(_zh: bool) -> &'static str { "lumen" }
pub fn new_text_label(zh: bool) -> &'static str { if zh { "新建文本" } else { "New text" } }
pub fn new_project_label(zh: bool) -> &'static str { if zh { "新建工程…" } else { "New project…" } }

/// 画极简欢迎页。返回 false = 本帧刚点了「新建文本」，调用方立刻接着画编辑区。
pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut LumenApp) -> bool {
    let ctx = ui.ctx().clone();
    let zh = app.lang == crate::i18n::Lang::Zh;
    // 极简欢迎页仍像文稿纸：没点按钮、焦点也不在两个主操作上时直接键入/粘贴/退格 → 立刻收起欢迎页，
    // 同帧把输入交给编辑器（不丢字）。只读事件，不 consume。
    let on_control = matches!(ctx.memory(|m| m.focused()), Some(id) if id == egui::Id::new("welcome_new_text") || id == egui::Id::new("welcome_new_project"));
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
    let mut state = WelcomeState::default();
    state.view = rect;
    let btn_w = 188.0_f32;
    let btn_h = 42.0_f32;
    let gap = 12.0_f32;
    let horizontal = rect.width() >= btn_w * 2.0 + gap + 24.0;
    let total_btns_h = if horizontal { btn_h } else { btn_h * 2.0 + gap };
    let heading_h = 40.0_f32;
    let content_h = heading_h + 20.0 + total_btns_h;
    state.content_h = content_h;
    let top = (rect.center().y - content_h * 0.5).max(rect.top() + 16.0);
    let p = ui.painter();
    p.text(
        Pos2::new(rect.center().x, top + 18.0),
        Align2::CENTER_CENTER,
        title_text(zh),
        FontId::new(28.0, FontFamily::Proportional),
        theme::ink(),
    );
    let row_top = top + heading_h + 20.0;
    let (text_rect, project_rect) = if horizontal {
        let left = rect.center().x - (btn_w * 2.0 + gap) * 0.5;
        (
            Rect::from_min_size(Pos2::new(left, row_top), Vec2::new(btn_w, btn_h)),
            Rect::from_min_size(Pos2::new(left + btn_w + gap, row_top), Vec2::new(btn_w, btn_h)),
        )
    } else {
        let left = rect.center().x - btn_w * 0.5;
        (
            Rect::from_min_size(Pos2::new(left, row_top), Vec2::new(btn_w, btn_h)),
            Rect::from_min_size(Pos2::new(left, row_top + btn_h + gap), Vec2::new(btn_w, btn_h)),
        )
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
    app.welcome = state;
    // 简单一行品牌下的小字只留空：不教用户怎么用。
    let _ = RichText::new("");
    if click_project {
        app.new_project(&ctx);
        return true;
    }
    if click_text {
        app.welcome_begin_file_mode();
        app.new_doc_from_template(crate::templates::TemplateKind::Blank);
        return false;
    }
    true
}