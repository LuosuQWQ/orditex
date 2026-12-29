//! `ui/kit.rs` — 墨色状态 kit（docs/43 A6 · P2 核心，2026-12-15）。
//!
//! 一套函数面，四件事各归各：
//! - **hover** 是中性墨色加深（`mix(B, ink, 7%)`）：鼠标经过只会「沉一点」，不会发蓝；
//! - **pressed** 再深一档（13%）；**disabled** 向纸退 55%；都只改颜色，不位移、不缩放、不撑行高；
//! - **focus** 是 `accent_wash` 的整块托底（幽灵/次按钮再加 2pt accent 左缘条）；
//!   墨印主按钮例外：墨底不动，外面垫一圈 `accent_wash` 光环（是色块，不是描边）；
//! - **selected** 是持续留下的 `accent_sel` 托底，由调用方声明，不会被 hover 冲掉。
//!
//! 颜色只从 `theme::pal()` 的现有角色 + `theme::mix` 来；本文件不出现任何 `Color32::from_rgb*`
//! 字面色（`scripts/check-invariants.ps1` G-12 会抓）。公式常量集中在这里，换肤不改公式。
//!
//! 用法要点：
//! - 一律画进调用方已分配好的 `Rect`（不隐式分配、不改间距）——布局尺寸由各面板自己说了算；
//! - 状态从 `Response` 读：`enabled()` / `is_pointer_button_down_on()` / `has_focus()` / `hovered()`；
//! - `Ghost` 必须传 `on`：它真正所在的那块底面（浮层里是 `surface`，底栏/顶栏是 `chrome`，行里是 `sidebar`）。
//!   不要再用全局的 `theme::hover()` 判 hover——那是另一套 10% 的旧刻度。
//! - 键盘激活统一 `kit::activated(ui, &resp)`（指针 clicked，或聚焦时 Enter/Space）。

use eframe::egui::accesskit::{Invalid, Role, Toggled};
use eframe::egui::{
    self, Color32, FontId, Id, Key, Margin, Painter, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2,
};

use crate::theme;
use crate::ui::a11y;
use crate::ui::motion;

// ==================================================================== 常量（全局唯一刻度）

/// 中性块 hover：向 ink 混 7%（A6 的 6–8% 取中）。
pub const HOVER_T: f32 = 0.07;
/// 中性块 pressed：向 ink 混 13%（A6 的 12–14% 取中）。
pub const PRESSED_T: f32 = 0.13;
/// 墨印主按钮 hover：墨向纸水化 8%。
pub const INK_HOVER_T: f32 = 0.08;
/// 墨印主按钮 pressed：再水化一档到 16%（stats/replace/corkboard 三处独立实现已经收敛到的值）。
pub const INK_PRESSED_T: f32 = 0.16;
/// 实底控件 disabled：向 paper 退 55%。
pub const FADE_T: f32 = 0.55;
/// 输入墨池 hover：surface_2 向 ink 混 4%（docs/43 §4 组件表原文）。
pub const POOL_HOVER_T: f32 = 0.04;
/// 墨印主按钮 focus 光环外扩量（垫在下面的第二块 accent_wash，不是描边）。
pub const HALO: f32 = 2.0;

/// 左缘功能性墨条宽（焦点/选中）。
pub const BAR_W: f32 = 2.0;
/// 复选色块边长。
pub const CHECK_SIZE: f32 = 16.0;
/// 胶囊选中点直径与其到文字的距离。
pub const CAPSULE_DOT: f32 = 4.4;
pub const CAPSULE_DOT_GAP: f32 = 6.0;
/// 胶囊默认字号（沿用 corkboard 的页签字号）。
pub const CAPSULE_FONT_PX: f32 = 13.0;
/// 实心滚动条滑块宽 / 圆角 / 最短长度。
pub const SCROLL_BAR_W: f32 = 6.0;
pub const SCROLL_RADIUS: f32 = 3.0;
pub const SCROLL_MIN_LEN: f32 = 24.0;

// ==================================================================== 状态与纯色函数

/// 墨色六态（A6）。`Selected` 由调用方声明；其余从 `Response` 读。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Rest,
    Hover,
    Pressed,
    Focus,
    Selected,
    Disabled,
}

/// 按钮三种体量：墨印主按钮 / `surface_2` 次按钮 / 无底幽灵。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
}

/// 状态判定（优先级自上而下）：disabled > selected > pressed > focus > hover > rest。
///
/// 注意：自定义绘制的控件若想靠 `resp.enabled()` 判禁用，必须像 [`button`]/[`checkbox`] 那样
/// 把 `resp.enabled` 如实设为调用方的 `enabled && !busy`（egui 的 `Response.enabled` 是 pub 字段）。
pub fn state_of(resp: &Response, selected: bool) -> State {
    if !resp.enabled() {
        return State::Disabled;
    }
    if selected {
        return State::Selected;
    }
    if resp.is_pointer_button_down_on() {
        return State::Pressed;
    }
    if resp.has_focus() {
        return State::Focus;
    }
    if resp.hovered() {
        return State::Hover;
    }
    State::Rest
}

/// 给定静止底色 `base` 与状态，返回该状态下的填充色。纯函数（只读当前主题的 Pal）。
///
/// - 普通控件 `base` 是 `paper / surface / surface_2 / chrome / sidebar` 之一：
///   Hover `mix(base, ink, .07)`、Pressed `mix(base, ink, .13)`、Disabled `mix(base, paper, .55)`、
///   Focus `accent_wash`、Selected `accent_sel`。
/// - 墨印主按钮 `base == theme::ink()` 自动走另一支：Hover `mix(ink, paper, .08)`、
///   Pressed `mix(ink, paper, .16)`、Disabled `mix(ink, paper, .55)`；Focus 时墨底不动（返回 ink），
///   由画的人另垫外圈光环。
///
/// 深色主题不需要另写分支：`ink` 是亮色，往 ink 混就是变亮一档；`paper` 是深色，往 paper 退就是沉进纸里。
pub fn tint(base: Color32, state: State) -> Color32 {
    let p = theme::pal();
    let ink_block = base == p.ink;
    match state {
        State::Rest => base,
        State::Disabled => theme::mix(base, p.paper, FADE_T),
        State::Selected => p.accent_sel,
        State::Focus if ink_block => base,
        State::Focus => p.accent_wash,
        State::Pressed if ink_block => theme::mix(base, p.paper, INK_PRESSED_T),
        State::Pressed => theme::mix(base, p.ink, PRESSED_T),
        State::Hover if ink_block => theme::mix(base, p.paper, INK_HOVER_T),
        State::Hover => theme::mix(base, p.ink, HOVER_T),
    }
}

/// docs/43 点名的入口：`tint(base, state_of(resp, false))`。
pub fn state_tint(base: Color32, resp: &Response) -> Color32 {
    tint(base, state_of(resp, false))
}

/// 可声明选中态（页签/胶囊/列表行/复选标签）的版本：`selected=true` 时底色恒为 `accent_sel`，
/// 不会被 hover 冲掉。
pub fn state_tint_sel(base: Color32, resp: &Response, selected: bool) -> Color32 {
    tint(base, state_of(resp, selected))
}

/// kit 色过渡统一入口：hover/press/selected 用 tick 90ms；focus / disabled（以及错误）必须即时可见，直接落到目标并重置记忆。
fn motion_fill(ui: &Ui, id: Id, target: Color32, state: State) -> Color32 {
    if matches!(state, State::Focus | State::Disabled) {
        motion::snap_color(ui.ctx(), id, target)
    } else {
        motion::color(ui.ctx(), id, target, motion::TICK)
    }
}

/// 按钮前景（文字/图标）色，对应 §1.2 表：
/// 主按钮恒 `paper`；次按钮禁用 `ink_faint` 否则 `ink`；幽灵静止 `ink_dim`、悬停/焦点 `ink`、禁用 `ink_faint`。
pub fn button_fg(kind: ButtonKind, state: State) -> Color32 {
    match (kind, state) {
        (ButtonKind::Primary, _) => theme::paper(),
        (_, State::Disabled) => theme::ink_faint(),
        (ButtonKind::Secondary, _) => theme::ink(),
        (ButtonKind::Ghost, State::Rest) => theme::ink_dim(),
        (ButtonKind::Ghost, _) => theme::ink(),
    }
}

/// 键盘/指针激活：指针 clicked，或持有键盘焦点时按了 Enter / Space。
/// 不吞输入框的回车——焦点在按钮上时不会有组合输入；输入框自己的回车逻辑（如 mentions）不要并进这里。
pub fn activated(ui: &Ui, resp: &Response) -> bool {
    resp.clicked()
        || (resp.has_focus()
            && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space)))
}

// ==================================================================== 记号（功能性墨迹）

/// 2pt 宽、上下各缩 3、圆角 1 的 `accent` 左缘条：键盘焦点 / 选中行的非颜色线索。
pub fn focus_bar(p: &Painter, rect: Rect) {
    let h = (rect.height() - 6.0).max(2.0);
    let bar = Rect::from_min_size(
        egui::pos2(rect.left() + 2.0, rect.center().y - h * 0.5),
        Vec2::new(BAR_W, h),
    );
    p.rect_filled(bar, Rounding::same(1.0), theme::accent());
}

/// 选中行持续留下的 accent 左缘条（与焦点条同一形状语汇；调用方用 `accent_sel` 铺行底）。
pub fn selected_bar(p: &Painter, rect: Rect) {
    focus_bar(p, rect);
}

// ==================================================================== 按钮

/// 一枚按钮的全部输入。`font` 沿用调用点现有字号（12.0/12.5…），kit 不统一改字阶。
pub struct Button<'a> {
    pub id: Id,
    /// 静止文案；**宽度按它算**。
    pub label: &'a str,
    pub kind: ButtonKind,
    /// `Ghost` 真正所在的底面；Primary/Secondary 忽略。
    pub on: Color32,
    pub enabled: bool,
    /// 加载中文案（如「正在替换…」）。`Some` = busy：不可重复点、不换手型、底保持不变；占位仍按静止 `rect`。
    pub busy: Option<&'a str>,
    /// 可读名字（读屏器念的）。
    pub a11y: &'a str,
    pub font: FontId,
}

/// 画进调用方已分配的 `rect`：不分配、不改布局、不撑高。
///
/// 返回值在 busy/disabled 时 `enabled()==false`、`clicked()==false`；激活请用 [`activated`]。
/// busy 时 accesskit 节点标 `busy + disabled`；disabled 时不挂 click 动作（`Sense::hover`）。
pub fn button(ui: &mut Ui, rect: Rect, b: Button<'_>) -> Response {
    let live = b.enabled && b.busy.is_none();
    let sense = if live { Sense::click() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, b.id, sense, Role::Button, b.a11y, |n| {
        if let Some(busy_label) = b.busy {
            n.set_busy();
            n.set_description(busy_label);
        }
        if !live {
            n.set_disabled();
        }
    });
    // Response.enabled 是 pub 字段：让 resp.enabled()/state_of 与真实可交互性一致。
    resp.enabled = live;

    let rounding = Rounding::same(theme::RADIUS_SMALL);
    // 墨印主按钮的填充单独判：它即使持有键盘焦点，也还要照常显示 hover/pressed 的「水化」。
    let state = if b.kind == ButtonKind::Primary {
        let ink_state = if b.busy.is_some() {
            State::Rest
        } else if !b.enabled {
            State::Disabled
        } else if resp.is_pointer_button_down_on() {
            State::Pressed
        } else if resp.hovered() {
            State::Hover
        } else if resp.has_focus() {
            State::Focus
        } else {
            State::Rest
        };
        // 只用于纯颜色/前景计算；focus 的墨印前景仍是 paper。
        ink_state
    } else if b.busy.is_some() {
        State::Rest
    } else {
        state_of(&resp, false)
    };

    let p = ui.painter().clone();
    if b.kind == ButtonKind::Primary && live && resp.has_focus() {
        // 键盘焦点：墨块外面垫一圈 accent_wash 色块（不是描边）。未聚焦/禁用/忙碌不画。
        p.rect_filled(
            rect.expand(HALO),
            Rounding::same(theme::RADIUS_SMALL + HALO),
            theme::accent_wash(),
        );
    }

    // 所有按钮都画一块会 tween 的底色：静止/禁用 Ghost 的目标色就是它所在底面 on，因此视觉上仍是「无底」；
    // hover 进入与离开都在 90ms 内完成墨色浓淡，focus 整块强调底色则同帧到位。
    let base_fill = match b.kind {
        ButtonKind::Primary => theme::ink(),
        ButtonKind::Secondary => theme::surface_2(),
        ButtonKind::Ghost => b.on,
    };
    // 静止也必须走一次 motion_fill：记下底面颜色作为 hover 渐变的起点（画底面本色不可见）。
    {
        // Ghost 的静止/禁用/选中目标就是底面本色：只喂给 tween 记起点，不额外画一块底（hover 离开时中间色仍会继续淡出）。
        let ghost_plain = b.kind == ButtonKind::Ghost && matches!(state, State::Rest | State::Disabled | State::Selected);
        let target = if ghost_plain { base_fill } else { tint(base_fill, state) };
        let fill = motion_fill(ui, b.id.with("kb_fill"), target, state);
        if !(ghost_plain && fill == base_fill) {
            p.rect_filled(rect, rounding, fill);
        }
        if matches!(b.kind, ButtonKind::Secondary | ButtonKind::Ghost) && state == State::Focus {
            focus_bar(&p, rect);
        }
    }

    let fg = button_fg(b.kind, state);
    let text = b.busy.unwrap_or(b.label);
    let g = p.layout_no_wrap(text.to_string(), b.font.clone(), fg);
    p.galley(rect.center() - g.size() * 0.5, g, fg);
    if live && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// 纯图标幽灵（关闭 ×、底栏/行尾图标动作）：静止无底 `ink_faint`，hover 中性墨块 + `ink`，
/// pressed 再深一档，focus `accent_wash` + 左缘条；disabled 不响应、不出手型。
pub fn icon_button(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    glyph: &str,
    font: FontId,
    on: Color32,
    enabled: bool,
    a11y: &str,
) -> Response {
    let live = enabled;
    let sense = if live { Sense::click() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, Role::Button, a11y, |n| {
        if !live {
            n.set_disabled();
        }
    });
    resp.enabled = live;
    let state = state_of(&resp, false);
    let p = ui.painter().clone();
    let rounding = Rounding::same(theme::RADIUS_SMALL);
    // hover/pressed 墨块淡入淡出 90ms；静止底色=on（不可见）；focus 同帧 accent_wash+左条；disabled 无底。
    if state != State::Disabled {
        // Rest 目标=底面 on：仅记 tween 起点不画底；hover 进入/离开的中间色才绘制，focus 同帧实底。
        let fill = motion_fill(ui, id.with("ki_fill"), tint(on, state), state);
        if state != State::Rest || fill != on {
            p.rect_filled(rect, rounding, fill);
        }
        if state == State::Focus {
            focus_bar(&p, rect);
        }
    }
    let fg_target = match state {
        State::Rest | State::Disabled => theme::ink_faint(),
        _ => theme::ink(),
    };
    let fg = if matches!(state, State::Focus | State::Disabled) {
        motion::snap_color(ui.ctx(), id.with("ki_fg"), fg_target)
    } else {
        motion::color(ui.ctx(), id.with("ki_fg"), fg_target, motion::TICK)
    };
    if matches!(glyph, "×" | "✕" | "✖") {
        // 批 C：所有走 kit 图标幽灵的关闭/清除键统一矢量圆头 ×（字体缺字不再出豆腐框）；hit/a11y/焦点/hover 状态原样。
        paint_close_x(&p, rect.center(), (rect.height() * 0.20).clamp(4.2, 5.0), egui::Stroke::new(1.5_f32, fg));
    } else {
        let g = p.layout_no_wrap(glyph.to_string(), font, fg);
        p.galley(rect.center() - g.size() * 0.5, g, fg);
    }
    if live && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
// ==================================================================== 墨池（输入）

/// 输入墨池的配置。池的底永远由 kit 画（无描边）：静止 `surface_2`，hover 深 4%，focus `accent_wash`；
/// `invalid`（错误）用 `alert_wash` **压过 focus**——错误不因聚焦而消失，焦点由 accent 光标继续可见。
pub struct Pool<'a> {
    pub id: Id,
    /// 占位文字（`ink_faint`）。
    pub hint: &'a str,
    /// TextEdit 的可读名字（`a11y::name_input`）。
    pub a11y: &'a str,
    /// 沿用调用点的字号（13.0 / 13.5…）。
    pub font: FontId,
    pub enabled: bool,
    /// 是否处于错误态（池底 alert_wash）。由调用方在池下常驻一行 alert 说明并传 `error`。
    pub invalid: bool,
    /// 错误说明：「哪里不对 + 怎么改」。invalid 时应为 Some；会挂到 accesskit 的 invalid + description（0.16 的 error_message 只收 NodeId）。
    pub error: Option<&'a str>,
}

/// 输入墨池：在 `rect` 内放一个无框原生 `TextEdit`（保留 egui 的编辑/IME/选区/读屏行为），
/// 底色由 kit 画。
///
/// 同帧着色的关键：先用 `Painter::add(Shape::Noop)` 占住 z 序，`ui.put` 拿到 `Response` 后
/// 再 `Painter::set(bg, …)` 回填底色——底永远在字下面，且 `has_focus()/hovered()` 是**这一帧**的，
/// 不需要像旧 replace 那样传上一帧的 `focused_now/hovered_last`。
///
/// 注意：`rect` 是整块墨池（含内边距）；文字区向内收 `(10, 4)`。
pub fn ink_pool(ui: &mut Ui, rect: Rect, value: &mut String, p: Pool<'_>) -> Response {
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = rect.shrink2(Vec2::new(10.0, 4.0));
    let text_color = if p.enabled { theme::ink() } else { theme::ink_faint() };
    let hint = egui::RichText::new(p.hint).color(theme::ink_faint());
    let edit = egui::TextEdit::singleline(value)
        .id(p.id)
        .frame(false)
        .margin(Margin::same(0.0))
        .desired_width(f32::INFINITY)
        .font(p.font.clone())
        .text_color(text_color)
        .hint_text(hint)
        .interactive(p.enabled);
    let resp = ui.put(inner, edit);

    let pointer_over = ui.rect_contains_pointer(rect);
    let fill_target = if !p.enabled {
        theme::mix(theme::surface_2(), theme::paper(), FADE_T)
    } else if p.invalid {
        theme::alert_wash()
    } else if resp.has_focus() {
        theme::accent_wash()
    } else if resp.hovered() || pointer_over {
        theme::mix(theme::surface_2(), theme::ink(), POOL_HOVER_T)
    } else {
        theme::surface_2()
    };
    // hover 墨池 90ms 渐变；focus / error / disabled 即时到位（错误/焦点不能淡入慢半拍）。
    let fill = if !p.enabled || p.invalid || resp.has_focus() {
        motion::snap_color(ui.ctx(), p.id.with("kp_fill"), fill_target)
    } else {
        motion::color(ui.ctx(), p.id.with("kp_fill"), fill_target, motion::TICK)
    };
    ui.painter().set(
        bg,
        egui::Shape::rect_filled(rect, Rounding::same(theme::RADIUS_SMALL), fill),
    );

    a11y::name_input(ui.ctx(), p.id, p.a11y);
    ui.ctx().accesskit_node_builder(p.id, |n| {
        if p.invalid {
            n.set_invalid(Invalid::True);
            if let Some(err) = p.error {
                // accesskit 0.16 的 error_message 要的是另一个节点的 NodeId；这里把整句说明
                // 挂到输入框自己的 description 上，读屏聚焦即可念出「哪里不对 + 怎么改」。
                n.set_description(err);
            }
        } else {
            n.clear_invalid();
            n.clear_description();
        }
        if !p.enabled {
            n.set_disabled();
        }
    });
    if p.enabled && (resp.has_focus() || resp.hovered() || pointer_over) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    resp
}

// ==================================================================== 复选块 / 开关块

/// 复选三态：未选 / 选中 / 半选（半选 = accent_wash 块 + accent 短横）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Off,
    On,
    Mixed,
}

/// 画一个复选色块（16×16，圆角 3）到 `box_rect`。
///
/// - 未选：`surface_2` 实心浅面；hover 7%、pressed 13%、disabled 向纸退 55%；
/// - 选中：`accent` 实心 + 纸上色勾（两段 1.8pt 短线是「勾」这一功能性墨迹，不是描边）；
///   hover 保持 accent（深色主题里不再把亮 accent 变亮而压掉深色勾），pressed 向 ink 12%，disabled 退纸 55%；
/// - 半选：`accent_wash` 块 + accent 短横；
/// - `row_state == Focus` 时框体保持未选浅面（整行托底 accent_wash 由 [`checkbox`] 负责；这里只画框）。
fn paint_check_block(ui: &Ui, id: Id, p: &Painter, chk: Rect, checked: Check, row_state: State, enabled: bool) {
    let cid = id.with("kc_block");
    let rounding = Rounding::same(3.0);
    let pressed = enabled && row_state == State::Pressed;
    let hovered = enabled && matches!(row_state, State::Hover | State::Pressed);
    let accent = theme::accent();
    let paper = theme::paper();
    match checked {
        Check::On => {
            let fill = if !enabled {
                theme::mix(accent, paper, FADE_T)
            } else if pressed {
                theme::mix(accent, theme::ink(), 0.12)
            } else {
                accent
            };
            let fill = if !enabled { motion::snap_color(ui.ctx(), cid, fill) } else { motion::color(ui.ctx(), cid, fill, motion::TICK) };
            p.rect_filled(chk, rounding, fill);
            let w = chk.width();
            let tick = Stroke::new(1.8_f32, paper);
            let a = egui::pos2(chk.left() + w * 0.22, chk.top() + w * 0.52);
            let b = egui::pos2(chk.left() + w * 0.43, chk.top() + w * 0.73);
            let c = egui::pos2(chk.left() + w * 0.79, chk.top() + w * 0.28);
            p.line_segment([a, b], tick);
            p.line_segment([b, c], tick);
        }
        Check::Mixed => {
            let wash = if enabled { theme::accent_wash() } else { theme::mix(theme::accent_wash(), paper, FADE_T) };
            let wash = if enabled { motion::color(ui.ctx(), cid, wash, motion::TICK) } else { motion::snap_color(ui.ctx(), cid, wash) };
            p.rect_filled(chk, rounding, wash);
            let dash_color = if enabled { accent } else { theme::mix(accent, paper, FADE_T) };
            let dash = Rect::from_center_size(chk.center(), Vec2::new(chk.width() * 0.5, 2.0));
            p.rect_filled(dash, Rounding::same(1.0), dash_color);
        }
        Check::Off => {
            let fill = if !enabled {
                theme::mix(theme::surface_2(), paper, FADE_T)
            } else if hovered {
                // hovered 包含 pressed；Pressed 再深一档（.13 vs .07）
                theme::mix(theme::surface_2(), theme::ink(), if pressed { PRESSED_T } else { HOVER_T })
            } else {
                theme::surface_2()
            };
            let fill = if enabled { motion::color(ui.ctx(), cid, fill, motion::TICK) } else { motion::snap_color(ui.ctx(), cid, fill) };
            p.rect_filled(chk, rounding, fill);
        }
    }
}

/// 整行复选块（色块 + 标签一个命中区）：返回 `true` = 用户点了它 / 聚焦时按了 Enter 或 Space，
/// 调用方自己翻转状态。整行 focus 垫 `accent_wash` + 左缘 accent 条；hover/pressed 垫中性墨色；
/// 标签静止 `ink_dim`、hover/focus/已选变 `ink`、禁用 `ink_faint`。
///
/// a11y：`Role::CheckBox`，`toggled` 三态，disabled 时 `set_disabled()` 且不给 click 动作。
/// 标签字号 12.5（沿用 replace 的复选行）；`rect` 由调用方按原布局给，不在这里分配。
pub fn checkbox(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    label: &str,
    checked: Check,
    enabled: bool,
    a11y: &str,
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, Role::CheckBox, a11y, |n| {
        n.set_toggled(match checked {
            Check::Off => Toggled::False,
            Check::On => Toggled::True,
            Check::Mixed => Toggled::Mixed,
        });
        if !enabled {
            n.set_disabled();
        }
    });
    resp.enabled = enabled;
    let state = if enabled { state_of(&resp, false) } else { State::Disabled };
    let p = ui.painter().clone();
    let rounding = Rounding::same(theme::RADIUS_SMALL);
    // 整行托底：focus 同帧 accent_wash+左条；hover/pressed 中性墨色 90ms 淡入淡出（rest/disabled 底色=surface 不可见）。
    let row_target = match state {
        State::Focus => theme::accent_wash(),
        State::Hover | State::Pressed => tint(theme::surface(), state),
        _ => theme::surface(),
    };
    let row_fill = motion_fill(ui, id.with("kc_row"), row_target, state);
    if state == State::Focus || state == State::Hover || state == State::Pressed || row_fill != theme::surface() {
        p.rect_filled(rect, rounding, row_fill);
    }
    if state == State::Focus { focus_bar(&p, rect); }
    let chk = Rect::from_min_size(
        egui::pos2(rect.left() + 4.0, rect.center().y - CHECK_SIZE * 0.5),
        Vec2::splat(CHECK_SIZE),
    );
    paint_check_block(ui, id, &p, chk, checked, state, enabled);
    let fg = if !enabled {
        theme::ink_faint()
    } else if checked != Check::Off || matches!(state, State::Hover | State::Pressed | State::Focus) {
        theme::ink()
    } else {
        theme::ink_dim()
    };
    let font = FontId::new(12.5, egui::FontFamily::Proportional);
    let g = p.layout_no_wrap(label.to_string(), font, fg);
    p.galley(
        egui::pos2(chk.right() + 8.0, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && activated(ui, &resp)
}

/// 开关块（30×18 轨道、圆角 4；12×12 墨钮、圆角 2）。返回 `true` = 应翻转 `on`。
///
/// 关：轨道 `surface_2`，钮 `mix(ink, paper, .40)`（同滚动条滑块浓度）；开：轨道 `accent`，钮 `paper`；
/// hover/pressed 只加深轨道（开时保持 accent，按下向 ink 12%）；键盘焦点在轨道外垫 `accent_wash` 光环；
/// disabled 全部向纸退 55%。`rect` 是≥24 高的命中区，轨道在其中居中（不改变分配尺寸）。
pub fn switch(ui: &mut Ui, rect: Rect, id: Id, on: bool, enabled: bool, a11y: &str) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, Role::Switch, a11y, |n| {
        n.set_toggled(if on { Toggled::True } else { Toggled::False });
        if !enabled {
            n.set_disabled();
        }
    });
    resp.enabled = enabled;
    let state = if enabled { state_of(&resp, false) } else { State::Disabled };
    let p = ui.painter().clone();
    let track = Rect::from_center_size(rect.center(), Vec2::new(30.0, 18.0));
    let rounding = Rounding::same(theme::RADIUS_SMALL);
    if state == State::Focus {
        p.rect_filled(
            track.expand(HALO),
            Rounding::same(theme::RADIUS_SMALL + HALO),
            theme::accent_wash(),
        );
    }
    let fill_state = match state {
        State::Focus => State::Rest,
        s => s,
    };
    let pressed = state == State::Pressed;
    let track_fill = if !enabled {
        if on {
            theme::mix(theme::accent(), theme::paper(), FADE_T)
        } else {
            theme::mix(theme::surface_2(), theme::paper(), FADE_T)
        }
    } else if on {
        if pressed {
            theme::mix(theme::accent(), theme::ink(), 0.12)
        } else {
            theme::accent()
        }
    } else {
        tint(theme::surface_2(), fill_state)
    };
    let track_fill = motion_fill(ui, id.with("ks_track"), track_fill, state);
    p.rect_filled(track, rounding, track_fill);
    let knob_size = 12.0;
    let knob_x = if on { track.right() - 3.0 - knob_size } else { track.left() + 3.0 };
    let knob = Rect::from_min_size(
        egui::pos2(knob_x, track.center().y - knob_size * 0.5),
        Vec2::splat(knob_size),
    );
    let knob_fill = if on {
        if enabled { theme::paper() } else { theme::mix(theme::paper(), theme::ink(), 0.38) }
    } else if enabled {
        theme::mix(theme::ink(), theme::paper(), 0.40)
    } else {
        theme::mix(theme::mix(theme::ink(), theme::paper(), 0.40), theme::paper(), FADE_T)
    };
    p.rect_filled(knob, Rounding::same(2.0), knob_fill);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && activated(ui, &resp)
}
// ==================================================================== 方形滑条

/// 滑条轨道高 / 方形手柄边长（手柄与开关的 12×12 墨钮同尺寸、同圆角）。
pub const SLIDER_RAIL_H: f32 = 6.0;
pub const SLIDER_KNOB: f32 = 12.0;

/// 方形手柄滑条：颜色与 [`switch`] 同一套主题角色，**没有描边**。
///
/// - 轨道：已走过部分 `accent`（按下向 ink 12%），未走过部分取当前控件的静止底色
///   `widgets.inactive.bg_fill`（普通页面是 `surface_2`；`surface_2` 卡片内由调用方把该令牌向墨色抬一档，
///   因此轨道不会和卡底融在一起）；
/// - 手柄：12×12 方形、圆角 2、`paper` 实心，不画描边/阴影；disabled 时轨道向纸退 55%、手柄向墨退 38%；
/// - 键盘焦点在轨道外垫 `accent_wash` 色块（与开关同一规则，是色块不是描边）；
/// - 指针：点击轨道任意位置直接跳到该值，按住左右拖动连续更新；步长量化在值域里进行，不会越过两端；
/// - 键盘：聚焦后 ←/↓ 减一步、→/↑ 加一步、Home/End 到两端；a11y `Role::Slider` + 当前值/最小值/最大值/步长。
///
/// `rect` 是已分配的命中区（建议高 24），轨道在垂直方向居中，手柄中心在 `rect.x_range()` 两端各缩进 6pt。
/// 返回 `true` 表示本帧值被用户改变（`*value` 已写入量化后的新值）。
pub fn slider(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    enabled: bool,
    a11y: &str,
) -> bool {
    let lo = *range.start();
    let hi = *range.end();
    if !(hi > lo) || !value.is_finite() {
        return false;
    }
    let before = *value;
    let step = if step.is_finite() && step > 0.0 { step } else { 0.0 };
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, Role::Slider, a11y, |n| {
        n.set_numeric_value(*value as f64);
        n.set_min_numeric_value(lo as f64);
        n.set_max_numeric_value(hi as f64);
        if step > 0.0 {
            n.set_numeric_value_step(step as f64);
        }
        n.set_orientation(eframe::egui::accesskit::Orientation::Horizontal);
        if !enabled {
            n.set_disabled();
        }
    });
    resp.enabled = enabled;
    // A slider that only senses drag is not automatically focused by egui on pointer press; request it
    // explicitly so arrow keys/Home/End keep working right after clicking or dragging.
    if enabled && (resp.is_pointer_button_down_on() || resp.clicked() || resp.dragged()) {
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }

    let quantize = |v: f32| -> f32 {
        let clamped = v.clamp(lo, hi);
        if step > 0.0 {
            (lo + ((clamped - lo) / step).round() * step).clamp(lo, hi)
        } else {
            clamped
        }
    };

    let keyboard_step = if step > 0.0 { step } else { (hi - lo) / 100.0 };
    let mut next = *value;
    if enabled {
        if resp.has_focus() {
            ui.ctx().memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
        }
        // 指针：按下即定位，拖动时每帧按指针位置重算（包含首帧点击）。
        if let Some(pos) = resp.interact_pointer_pos() {
            let travel = (rect.width() - SLIDER_KNOB).max(1.0);
            let t = ((pos.x - (rect.left() + SLIDER_KNOB * 0.5)) / travel).clamp(0.0, 1.0);
            next = quantize(lo + t * (hi - lo));
        } else if resp.has_focus() {
            let (left, right, up, down, home, end) = ui.input(|i| {
                (
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::Home),
                    i.key_pressed(Key::End),
                )
            });
            if home {
                next = lo;
            } else if end {
                next = hi;
            } else {
                let delta = (if right || up { keyboard_step } else { 0.0 })
                    - (if left || down { keyboard_step } else { 0.0 });
                if delta != 0.0 {
                    next = quantize(next + delta);
                }
            }
        }
    }
    let changed = (next - before).abs() > f32::EPSILON;
    if changed {
        *value = next;
        // 节点每帧由 interact_with 重建，这里补写交互后的最新数值。
        ui.ctx()
            .accesskit_node_builder(id, |n| n.set_numeric_value(*value as f64));
    }

    let state = if enabled { state_of(&resp, false) } else { State::Disabled };
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    paint_slider(ui, rect, id, t, state, enabled, &[]);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    changed
}

/// 多档位滑条：只接受 `stops` 里真实存在的档位，指针/键盘都在相邻档位之间吸附，不产生中间值。
///
/// 与 [`slider`] 同一外观（方形纸色手柄、accent 已选段、无描边），并在每个非当前档位画一个
/// 2×4 的小方形刻度（不是圆点）。指针点击/拖动按轨道位置选最近的一档；聚焦后 ←/↓ 上一档、
/// →/↑ 下一档、Home/End 到首尾。`stops` 必须升序非空；返回 `true` 表示选中的档位发生变化。
pub fn stepped_slider(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    value: &mut u16,
    stops: &[u16],
    enabled: bool,
    a11y: &str,
) -> bool {
    if stops.is_empty() {
        return false;
    }
    let before = *value;
    let last = stops.len() - 1;
    let mut index = stops.iter().enumerate().min_by(|(_, a), (_, b)| {
        a.abs_diff(before).cmp(&b.abs_diff(before)).then_with(|| b.cmp(a))
    }).map(|(i, _)| i).unwrap_or(0);
    let sense = if enabled && last > 0 { Sense::click_and_drag() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, Role::Slider, a11y, |n| {
        n.set_numeric_value(stops[index] as f64);
        n.set_min_numeric_value(stops[0] as f64);
        n.set_max_numeric_value(stops[last] as f64);
        n.set_orientation(eframe::egui::accesskit::Orientation::Horizontal);
        if !enabled || last == 0 {
            n.set_disabled();
        }
    });
    resp.enabled = enabled && last > 0;
    if resp.enabled && (resp.is_pointer_button_down_on() || resp.clicked() || resp.dragged()) {
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }
    if resp.enabled {
        if resp.has_focus() {
            ui.ctx().memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
        }
        if let Some(pos) = resp.interact_pointer_pos() {
            let travel = (rect.width() - SLIDER_KNOB).max(1.0);
            let t = ((pos.x - (rect.left() + SLIDER_KNOB * 0.5)) / travel).clamp(0.0, 1.0);
            index = ((t * last as f32).round() as usize).min(last);
        } else if resp.has_focus() {
            let (left, right, up, down, home, end) = ui.input(|i| {
                (
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                    i.key_pressed(Key::ArrowUp),
                    i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::Home),
                    i.key_pressed(Key::End),
                )
            });
            if home {
                index = 0;
            } else if end {
                index = last;
            } else if (right || up) && index < last {
                index += 1;
            } else if (left || down) && index > 0 {
                index -= 1;
            }
        }
    }
    let next = stops[index];
    let changed = next != before;
    if changed {
        *value = next;
        ui.ctx().accesskit_node_builder(id, |n| n.set_numeric_value(next as f64));
    }
    let state = if enabled && last > 0 { state_of(&resp, false) } else { State::Disabled };
    let t = if last == 0 { 0.5 } else { index as f32 / last as f32 };
    let ticks: Vec<f32> = if last == 0 { Vec::new() } else { (0..=last).map(|i| i as f32 / last as f32).collect() };
    paint_slider(ui, rect, id, t, state, enabled, &ticks);
    if enabled && last > 0 && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    changed
}

/// 两种滑条共用的绘制：6pt 轨道 + accent 填充 + 12×12 方形纸色手柄 + 可选方形刻度；全程无描边。
fn paint_slider(ui: &Ui, rect: Rect, id: Id, t: f32, state: State, enabled: bool, ticks: &[f32]) {
    let p = ui.painter().clone();
    let cy = rect.center().y;
    let track = Rect::from_min_max(
        egui::pos2(rect.left(), cy - SLIDER_RAIL_H * 0.5),
        egui::pos2(rect.right(), cy + SLIDER_RAIL_H * 0.5),
    );
    let rail_rounding = Rounding::same(SLIDER_RAIL_H * 0.5);
    if state == State::Focus {
        p.rect_filled(track.expand(HALO), Rounding::same(SLIDER_RAIL_H * 0.5 + HALO), theme::accent_wash());
    }
    let rest_track = ui.visuals().widgets.inactive.bg_fill;
    let fill_state = match state { State::Focus => State::Rest, s => s };
    let bg_target = if enabled { tint(rest_track, fill_state) } else { theme::mix(rest_track, theme::paper(), FADE_T) };
    let bg = motion_fill(ui, id.with("ks_slider_rail"), bg_target, state);
    p.rect_filled(track, rail_rounding, bg);

    let t = t.clamp(0.0, 1.0);
    let travel = (rect.width() - SLIDER_KNOB).max(0.0);
    let knob_x = rect.left() + SLIDER_KNOB * 0.5 + t * travel;
    let fill_target = if !enabled {
        theme::mix(theme::accent(), theme::paper(), FADE_T)
    } else if state == State::Pressed {
        theme::mix(theme::accent(), theme::ink(), 0.12)
    } else {
        theme::accent()
    };
    let fill = motion_fill(ui, id.with("ks_slider_fill"), fill_target, state);
    let fill_right = (knob_x + SLIDER_KNOB * 0.5).min(track.right());
    if fill_right > track.left() {
        let filled = Rect::from_min_max(track.min, egui::pos2(fill_right, track.max.y));
        p.rect_filled(filled, rail_rounding, fill);
    }
    // 档位刻度：当前档被手柄遮住，其它档在轨道上显示为小方块缺口（已走过/未走过各取对比色）。
    for &tt in ticks {
        if (tt - t).abs() < 0.001 { continue; }
        let x = rect.left() + SLIDER_KNOB * 0.5 + tt.clamp(0.0, 1.0) * travel;
        let color = if tt < t {
            if enabled { theme::mix(fill, theme::paper(), 0.45) } else { theme::mix(fill, theme::paper(), 0.55) }
        } else if enabled {
            theme::mix(bg, theme::ink(), 0.35)
        } else {
            theme::mix(bg, theme::paper(), 0.55)
        };
        p.rect_filled(Rect::from_center_size(egui::pos2(x, cy), Vec2::new(2.0, 4.0)), Rounding::same(1.0), color);
    }
    let knob_fill = if enabled { theme::paper() } else { theme::mix(theme::paper(), theme::ink(), 0.38) };
    p.rect_filled(Rect::from_center_size(egui::pos2(knob_x, cy), Vec2::splat(SLIDER_KNOB)), Rounding::same(2.0), knob_fill);
}
// ==================================================================== 分段 / 选中胶囊

/// 分段控件里的选中胶囊（也用于互斥选项，如外观页明暗）。
///
/// - 选中：`accent_sel` 圆角色块 + 墨字 + 左起 `accent` 实心小圆点（直径 4.4，离字 6）；点槽位始终预留，切换不跳字；
/// - 未选：无底、`ink_dim`；hover `mix(on, ink, .07)`、pressed `.13`（中性墨，**不用 accent_wash**）；
/// - 键盘焦点（未选）：`accent_wash` 底 + 左缘 2pt accent 条；选中项聚焦仍 accent_sel + 点；
/// - 禁用：无底/无点、`ink_faint`。
///
/// `role`：视图/页签用 `Role::Tab`；互斥选项用 `Role::RadioButton`（额外写 toggled）。
/// 组内方向键 roving focus 属于 I3 的组级键盘管理，本函数只保证单个可聚焦、可激活、状态齐。
/// 返回的 `Response` 用 [`activated`] 判激活。圆角 `RADIUS_SMALL`（orditex 的圆角只有 4/8 两档；
/// 全圆角只留给非交互的计数徽章与进度条端头）。
pub fn capsule(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    label: &str,
    selected: bool,
    on: Color32,
    enabled: bool,
    role: Role,
    a11y: &str,
) -> Response {
    capsule_impl(ui, rect, id, label, selected, on, enabled, role, a11y, true)
}

/// 无前置圆点的胶囊（仅顶栏「正文 | 卡片」工作视图切换使用）：选中只靠底色/文字墨色，不堆叠圆点；
/// 其它带点的页签/单选/列表仍用 [`capsule`]，不受影响。宽度由调用方按无点版重新称量。
pub fn capsule_no_dot(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    label: &str,
    selected: bool,
    on: Color32,
    enabled: bool,
    role: Role,
    a11y: &str,
) -> Response {
    capsule_impl(ui, rect, id, label, selected, on, enabled, role, a11y, false)
}

fn capsule_impl(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    label: &str,
    selected: bool,
    on: Color32,
    enabled: bool,
    role: Role,
    a11y: &str,
    show_dot: bool,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let mut resp = a11y::interact_with(ui, rect, id, sense, role, a11y, |n| {
        n.set_selected(selected);
        if matches!(role, Role::RadioButton) {
            n.set_toggled(if selected { Toggled::True } else { Toggled::False });
        }
        if !enabled {
            n.set_disabled();
        }
    });
    resp.enabled = enabled;
    let state = state_of(&resp, selected);
    let p = ui.painter().clone();
    let rounding = Rounding::same(theme::RADIUS_SMALL);
    // 选中胶囊/活动标签：底色 90ms 过渡（手起→选中），hover/pressed 墨色渐变；focus 同帧强调底色+2pt 墨条。
    let fill_target = match state {
        State::Selected => theme::accent_sel(),
        State::Hover | State::Pressed => tint(on, state),
        State::Focus => theme::accent_wash(),
        State::Rest | State::Disabled => on,
    };
    let fill = motion_fill(ui, id.with("kp_capsule"), fill_target, state);
    if state != State::Rest || fill != fill_target || selected || on != fill_target {
        // Rest 且已淡回底面本色时不画额外底（保持旧行为：未选无底）；hover/选中/淡出中间帧照常绘制。
        if fill != on || matches!(state, State::Selected | State::Focus) { p.rect_filled(rect, rounding, fill); }
    }
    if state == State::Focus {
        focus_bar(&p, rect);
    }
    let font = FontId::new(CAPSULE_FONT_PX, egui::FontFamily::Proportional);
    let fg = if !enabled {
        theme::ink_faint()
    } else if selected || matches!(state, State::Hover | State::Pressed | State::Focus) {
        theme::ink()
    } else {
        theme::ink_dim()
    };
    let g = p.layout_no_wrap(label.to_string(), font, fg);
    let dot_w = if show_dot { CAPSULE_DOT + CAPSULE_DOT_GAP } else { 0.0 };
    let content_w = dot_w + g.size().x;
    let start_x = rect.center().x - content_w * 0.5;
    if show_dot && selected && enabled {
        p.circle_filled(
            egui::pos2(start_x + CAPSULE_DOT * 0.5, rect.center().y),
            CAPSULE_DOT * 0.5,
            theme::accent(),
        );
    }
    p.galley(
        egui::pos2(start_x + dot_w, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

// ==================================================================== 提示块

/// 就地提示的三种语气：Info（普通说明/已自动处理）、Success（成功回执）、Error（错误与警示，文案须带下一步）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    Error,
}

/// `notice` 的（底, 字）配色。Success 沿用 mentions 回执的 `accent_wash + ink_dim`（很淡，不抢戏）；
/// Error 用 `alert_wash + alert`；Info 是中性 `surface_2 + ink_dim`。不自动消失、不叠 toast，由调用方替换/清除。
pub fn notice_colors(tone: Tone) -> (Color32, Color32) {
    match tone {
        Tone::Info => (theme::surface_2(), theme::ink_dim()),
        Tone::Success => (theme::accent_wash(), theme::ink_dim()),
        Tone::Error => (theme::alert_wash(), theme::alert()),
    }
}

/// 标准提示块：圆角 4 的淡色底 + 12pt 文字，左右内边 10、上下 7。宽度按 `width` 折行。
/// 返回内部标签的 `Response`。注意：警告复用 [`Tone::Error`] 的色，但文案必须写明「仍可继续 / 目前仍可使用」。
pub fn notice(ui: &mut Ui, width: f32, text: &str, tone: Tone) -> Response {
    let (bg, fg) = notice_colors(tone);
    let inner = egui::Frame::none()
        .fill(bg)
        .rounding(Rounding::same(theme::RADIUS_SMALL))
        .inner_margin(Margin::symmetric(10.0, 7.0))
        .show(ui, |ui| {
            ui.set_max_width((width - 20.0).max(40.0));
            ui.label(egui::RichText::new(text).size(12.0).color(fg))
        });
    inner.inner
}

// ==================================================================== 实心滚动条

/// 在一个作用域里把 egui 原生 `ScrollArea` 的滚动条改成 orditex 的实心墨条：
/// - 滑块 `scroll_thumb`（40% 墨），悬停/拖动 `scroll_thumb_hot`（22% 墨），宽 6、圆角 3、最短 24；
/// - 轨道 `extreme_bg_color = TRANSPARENT`（无浅色底带），非浮动（不盖内容、不引入淡出动画）；
/// - 只改本作用域的 `widgets.{inactive,hovered,active}.bg_fill/rounding` 与 `spacing.scroll`。
///
/// 用法：`kit::solid_scroll(ui, |ui| { egui::ScrollArea::vertical().show(ui, …) })`。
/// 因为作用域内 `widgets.*.bg_fill` 被借给了滚动条，**闭包里只放自绘内容**；若同一滚动区还含
/// egui 原生按钮/下拉/滑杆，它们会吃到滚动条配色，请等这些控件迁到 kit 或单独处理。
pub fn solid_scroll<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        {
            let s = &mut ui.spacing_mut().scroll;
            s.floating = false;
            s.bar_width = SCROLL_BAR_W;
            s.handle_min_length = SCROLL_MIN_LEN;
            s.bar_inner_margin = 2.0;
            s.bar_outer_margin = 0.0;
            s.foreground_color = false;
        }
        {
            let v = ui.visuals_mut();
            v.extreme_bg_color = Color32::TRANSPARENT;
            let thumb = theme::scroll_thumb();
            let hot = theme::scroll_thumb_hot();
            let r = Rounding::same(SCROLL_RADIUS);
            v.widgets.inactive.bg_fill = thumb;
            v.widgets.inactive.rounding = r;
            v.widgets.hovered.bg_fill = hot;
            v.widgets.hovered.rounding = r;
            v.widgets.active.bg_fill = hot;
            v.widgets.active.rounding = r;
        }
        add(ui)
    })
    .inner
}
// ============================================================ 批 C：统一矢量关闭 ×（不用字体 ✕/×，避免缺字豆腐框）
/// 两条对称的 × 线段的端点（中心、半边长）；供 tabs / toast / 可安全统一的浮层关闭共用，也供几何 probe。
pub fn close_x_segments(center: egui::Pos2, half: f32) -> [(egui::Pos2, egui::Pos2); 2] {
    [(egui::pos2(center.x - half, center.y - half), egui::pos2(center.x + half, center.y + half)),
     (egui::pos2(center.x + half, center.y - half), egui::pos2(center.x - half, center.y + half))]
}

/// 画清晰、抗锯齿的矢量关闭 ×：两条等长对角线段 + 端点圆帽（半径=线宽一半，圆头）。
pub fn paint_close_x(painter: &egui::Painter, center: egui::Pos2, half: f32, stroke: egui::Stroke) {
    for (a, b) in close_x_segments(center, half) {
        painter.line_segment([a, b], stroke);
        let r = stroke.width * 0.5;
        painter.circle_filled(a, r, stroke.color);
        painter.circle_filled(b, r, stroke.color);
    }
}

// ============================================================ 浮层：投影 / 遮罩（docs/43 A1）

/// 给**自绘**浮层垫一层柔和投影（Frame::shadow 只管 Frame；自绘面板 / toast / 拖拽纸片走这里）。
/// popover = true 用小浮层那档更近更轻的投影。
pub fn paint_shadow(p: &Painter, rect: Rect, rounding: f32, popover: bool) {
    let s = if popover { theme::popover_shadow() } else { theme::floating_shadow() };
    p.add(egui::Shape::Rect(s.as_shape(rect, Rounding::same(rounding))));
}

/// 模态遮罩：Foreground 层一整块可点区域，挡住下面正文的指针事件。返回「点了面板外面」。
/// alpha 跟面板的入场透明度走，面板淡入时遮罩一起淡入。
pub fn modal_scrim(ctx: &egui::Context, id: impl Into<Id>, alpha: f32) -> bool {
    let screen = ctx.screen_rect();
    let mut clicked = false;
    egui::Area::new(id.into())
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(rect, Rounding::ZERO, theme::scrim());
            clicked = resp.clicked();
        });
    clicked
}
