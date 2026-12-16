//! 自绘控件的无障碍壳（accesskit 节点）。
//!
//! 为什么需要这一层：orditex 的外壳里没有一个 egui 原生控件，全是
//! `ui.interact(rect, id, sense)` + `painter` 自己画。egui 只给
//! `Sense::focusable` 的控件自动建节点（`Context::create_widget`），
//! 自绘控件不进那张表，所以打开 accesskit 之后树里一个都没有（审计 a09）。
//! 这里统一补 role / 名字 / 边界 / 状态，`Response` 原样交回调用方。
//!
//! accesskit 用 egui 重导出的那份（`egui::accesskit`），不额外引依赖。

use egui::accesskit;
use egui::{Rect, Response, Sense, Ui};

/// egui 的矩形 → accesskit 的矩形。
///
/// 坐标系跟 egui 自己填节点时一样（`Response::fill_accesskit_node_common`）：
/// 直接用逻辑点，不在这一层做 DPI 换算。
fn bounds(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.min.x as f64,
        y0: rect.min.y as f64,
        x1: rect.max.x as f64,
        y1: rect.max.y as f64,
    }
}

/// 登记一个节点：role + 名字 + 边界，剩下的交给 `extra`。
///
/// accesskit 没开时 `accesskit_node_builder` 返回 `None`，这里静默跳过——
/// 无障碍是旁路：读不读得到不影响控件能不能点。
fn put(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    role: accesskit::Role,
    name: impl Into<String>,
    extra: impl FnOnce(&mut accesskit::NodeBuilder),
) {
    let name = name.into();
    let b = bounds(rect);
    ui.ctx().accesskit_node_builder(id, |builder| {
        builder.set_role(role);
        builder.set_name(name);
        builder.set_bounds(b);
        extra(builder);
    });
}

/// 自绘控件：先 `interact`，再把同一个 Id 登记成节点。
///
/// 顺序不能反：新节点挂在"当前无障碍父节点"下（egui 的父栈顶），
/// 先 interact 才能保证它落在这一层 Ui 里，而不是上一层的节点里。
pub fn interact(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    sense: Sense,
    role: accesskit::Role,
    name: impl Into<String>,
) -> Response {
    interact_with(ui, rect, id, sense, role, name, |_| {})
}

/// 同上，另外让调用方补会变的状态（选中 / 展开 / 数值）。
///
/// 这些状态每帧都得重设：节点是每帧重建的，上一帧的 `selected` 不会留在树里。
pub fn interact_with(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    sense: Sense,
    role: accesskit::Role,
    name: impl Into<String>,
    extra: impl FnOnce(&mut accesskit::NodeBuilder),
) -> Response {
    let resp = ui.interact(rect, id, sense);
    put(ui, rect, id, role, name, |builder| {
        // 不填默认动作的话，读屏器只能念出名字、按下去没反应
        if sense.click {
            clickable(builder);
        }
        extra(builder);
    });
    resp
}

/// 补"按得下去"的动作。
///
/// 给 `Area` 里用 `allocate_exact_size` 建的控件用：那些控件不能再 `ui.interact`
/// 一次（同一个 Id 建两个控件会触发 egui 的 id clash 检查），所以只补动作。
pub fn clickable(builder: &mut accesskit::NodeBuilder) {
    // 0.16 里没有 `Action::Click`："默认动作"就是 click
    builder.add_action(accesskit::Action::Default);
    builder.set_default_action_verb(accesskit::DefaultActionVerb::Click);
}

/// 不是"可点控件"、但读屏器该看到的区域（正文、列表容器）：只登记 role/名字/边界。
pub fn region(ui: &Ui, rect: Rect, id: egui::Id, role: accesskit::Role, name: impl Into<String>) {
    region_with(ui, rect, id, role, name, |_| {})
}

/// 区域 + 附加状态（比如正文节点的 `description`、列表行的 `expanded`）。
pub fn region_with(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    role: accesskit::Role,
    name: impl Into<String>,
    extra: impl FnOnce(&mut accesskit::NodeBuilder),
) {
    put(ui, rect, id, role, name, extra);
}
/// 给 egui 原生 `TextEdit` 补无障碍名字。
///
/// egui 0.29 的 `TextEdit` 自己只建节点（role / 文本 / 选区），**不设 name**——读屏器
/// 只念「编辑框」（UI-GAP-6）。节点和 TextEdit 用同一个 id：accesskit 开着时那个节点
/// 已经在树里，这里合并一个 name；accesskit 没开时是空操作。
pub fn name_input(ctx: &egui::Context, id: egui::Id, name: impl Into<String>) {
    let name = name.into();
    ctx.accesskit_node_builder(id, |builder| builder.set_name(name));
}
