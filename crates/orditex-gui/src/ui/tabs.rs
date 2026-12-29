//! 标签条 v16：
//! · 贯彻「接触即方」：底部彻底直角（不再有肩部），顶部圆角 8px；
//!   第一个标签贴左 → 左上角也方，形成左方右圆。
//! · 彩条用同心内缩：先铺彩条色，再用正文色（下移 3px、圆角减 3px）盖回。
//! · `+` 按标签实际右边界排布，不再与标签重叠。
//! · **UI-43**：`+` 跟在「这一帧最右的那条标签」右缘（`plus_rect` 纯函数）。拖动重排的
//!   插值动画里也一起走 —— 以前它只按槽位数静态推算，拖动时钉在原地不动。
//! · **拖拽排序**：按住标签横向拖动 → 被拖标签跟手位移，其余标签让位，
//!   松手才落位；拖动过程中不触发点击切换。落点算法是纯函数 `reorder`，可脱离 GUI 单测。
//!   **不画落点竖线**（UI-44：用户不要那根竖条，落点由"让出来的洞"表达）。
//! · **C17 拖动动画**：跟手量夹在标签条的可用范围里（两端各留 `DRAG_MARGIN`），
//!   拖到两端改由标签条自己横向滚动；其余标签按位次解析（`squeeze_slot`）逐帧插值
//!   让位（`step_toward`：指数逼近 + 死区吸附，保证松手后一定收敛、不抖）。
//!   位次、每帧位置、插值全是纯函数，单测钉在 `tests/tabs_drag.rs`。
//! · **右键菜单**：菜单项、顺序、禁用态都是纯函数（`menu_items` / `menu_entries` /
//!   `MenuCmd::enabled`），不启窗口就能单测；菜单闭包里只记动作，循环外才执行。
use eframe::egui::{self, Align2, Pos2, Rect, Rounding, Sense, Vec2};

use crate::app::OrditexApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::{a11y, kit};
use eframe::egui::accesskit::Role;

/// 标签栏最左侧的侧栏展开/收起按钮占位（图标按钮 24×24 + 两侧呼吸）。
pub const SIDEBAR_TOGGLE_ROOM: f32 = 36.0;
pub const SIDEBAR_TOGGLE_SIZE: f32 = 24.0;

/// 批 A：活动/非活动标签左侧识别圆点与墨条/文字的呼吸间距（只调标签内部绘制基准，不改标签宽度/高度/命中）。
pub const TAB_DOT_INSET: f32 = 16.0;
pub const TAB_DOT_RADIUS: f32 = 3.5;
/// 文字起点；与圆点右缘的净间距 = TAB_TEXT_X - (TAB_DOT_INSET + TAB_DOT_RADIUS) = 10.5pt。
pub const TAB_TEXT_X: f32 = 30.0;
pub const TAB_DOT_TEXT_GAP: f32 = TAB_TEXT_X - (TAB_DOT_INSET + TAB_DOT_RADIUS);

const R_TOP: f32 = 8.0;
const BAR_H: f32 = 3.0;
const TAB_GAP: f32 = 2.0;
/// 标签最小/最大宽度（统一宽度在此区间内取值）
const MIN_TAB_W: f32 = 72.0;
const MAX_TAB_W: f32 = 260.0;
/// 拖回标签条时那条插入竖线的半宽（比排序落点线粗：它是「松手就发生」的提示）
const DROP_BAR_HALF_W: f32 = 3.0;
/// 标签条右边给 `+` 让出的宽度（几何裁剪与拖动范围共用同一个数）
const PLUS_ROOM: f32 = 44.0;
/// `+` 的边长（绘制与命中区是**同一块**矩形，别各算一份）
pub const PLUS_SIZE: f32 = 24.0;
/// `+` 左缘与最右标签右缘之间的距离：= 标签间的缝 + 4。
/// 抽成常量是因为它既要给几何（`plus_rect`）用、又要给用例断言用；
/// 数值保持 `TAB_GAP + 4`，和旧版静态位置（`x + 4.0`）逐像素一致。
pub const PLUS_GAP: f32 = TAB_GAP + 4.0;
/// 一个标签都没有时，`+` 离标签条左缘的距离
pub const PLUS_EDGE: f32 = 6.0;
/// 被拖标签左右各留的余量：拖到头也留一点，看得出它还在条里（不是贴边飞出去）
const DRAG_MARGIN: f32 = 6.0;
/// 拖到边上多近才开始自己滚（px）
const EDGE_BAND: f32 = 28.0;
/// 自动滚动每帧最多挪多少（px）：60fps 下满速约 300px/s
const EDGE_STEP: f32 = 5.0;
/// 挤让动画的时间常数（秒）：越小越脆，0.085 ≈ 三四帧走完大半
pub const ANIM_TAU: f32 = 0.085;
/// 动画死区（px）：小于这个距离直接吸附到目标位次。
/// **收敛靠它**——只留指数逼近的话尾巴无限长，每帧都还在"动一点点"，
/// `request_repaint` 就永远停不下来，观感就是松手以后一直在抖。
pub const ANIM_EPS: f32 = 0.35;

fn tab_rounding(round_left: bool, r_top: f32) -> Rounding {
    Rounding {
        nw: if round_left { r_top } else { 0.0 },
        ne: r_top,
        sw: 0.0,
        se: 0.0,
    }
}

fn fill_tab(p: &egui::Painter, rect: Rect, round_left: bool, r_top: f32, color: egui::Color32) {
    p.rect_filled(rect, tab_rounding(round_left, r_top), color);
}

fn tab_with_bar(p: &egui::Painter, rect: Rect, round_left: bool, fill: egui::Color32, bar: egui::Color32) {
    fill_tab(p, rect, round_left, R_TOP, bar);
    let inner = Rect::from_min_max(Pos2::new(rect.left(), rect.top() + BAR_H), rect.max);
    fill_tab(p, inner, round_left, (R_TOP - BAR_H).max(0.0), fill);
}

/// 活动标签的顶部墨条：轻柔模式下从中心向两端生长 120ms（只在标签自身顶部绘制，文字/内容不动）；
/// 完成（或 Off/Reduced 立即 progress=1）后走原 `tab_with_bar` 形状，截图/命中/标签宽度完全不变。
fn tab_with_bar_progress(p: &egui::Painter, rect: Rect, round_left: bool, fill: egui::Color32, bar: egui::Color32, progress: f32) {
    if progress >= 0.999 {
        tab_with_bar(p, rect, round_left, fill, bar);
        return;
    }
    fill_tab(p, rect, round_left, R_TOP, fill);
    if progress > 0.001 {
        let w = (rect.width() * progress).max(2.0);
        let br = Rect::from_min_size(Pos2::new(rect.center().x - w * 0.5, rect.top()), Vec2::new(w, BAR_H));
        p.rect_filled(br, Rounding::same(BAR_H * 0.5), bar);
    }
}

// ------------------------------------------------------------------ 拖拽排序

/// 把「旧下标排列」算成新顺序：返回的 `order[k]` = 新位置 k 上应当放**原来**的哪个下标。
///
/// 这是拖拽排序的唯一真相：`from`/`to` 一律夹进 `0..len`，越界不 panic。
/// `len == 0` 返回空；`from == to` 返回恒等排列。
/// 会话内标签配色槽位：新出现的文档按顺序领最小空闲槽位，之后关闭、拆出、重排都不改变其余文档的颜色。
/// 纯函数，不写入配置或工程数据。
pub fn tab_palette_slots(serials: &[u64], assigned: &mut Vec<(u64, usize)>) -> Vec<usize> {
    assigned.retain(|(s, _)| serials.contains(s));
    let mut out = Vec::with_capacity(serials.len());
    for &serial in serials {
        let slot = match assigned.iter().find(|(s, _)| *s == serial) {
            Some((_, slot)) => *slot,
            None => {
                let mut candidate = 0usize;
                while assigned.iter().any(|(_, used)| *used == candidate) {
                    candidate += 1;
                }
                assigned.push((serial, candidate));
                candidate
            }
        };
        out.push(slot);
    }
    out
}

pub fn reorder(len: usize, from: usize, to: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    if len == 0 {
        return order;
    }
    let from = from.min(len - 1);
    let to = to.min(len - 1);
    if from == to {
        return order;
    }
    let moved = order.remove(from);
    order.insert(to, moved);
    order
}

// --------------------------------------------- 位次解析与每帧位置（C17，纯函数）
//
// 这一节全部是"输入几何 + 指针 → 输出位次 / 每帧 x"的纯函数，不碰 `Ui`、不碰 `app`，
// 所以真机上看不见的东西（跟手夹取、挤让位次、插值收敛）都能在单测里钉死。

/// 第 `slot` 个槽位的左边界 x。
///
/// 槽位等宽等距，位置就是一个线性式子。把它收成一个函数，
/// 画标签、算挤让目标、画拖回插入位用的都是同一个式子，不会各算各的、差半个 gap。
pub fn slot_x(first_left: f32, tab_w: f32, gap: f32, slot: usize) -> f32 {
    first_left + slot as f32 * (tab_w + gap)
}

/// 拖动中：原位次 `i` 的标签这一帧该占哪个槽。
/// `None` = 它就是被拖的那个：跟手走、不占槽。
///
/// 做法是"抽掉被拖的那个 → 在缝上开一个洞 → 洞右边的统统右移一格"。
/// `hole` 是**全局**缝位次（0..=n），所以标签条滚动之后也对得上。
pub fn squeeze_slot(n: usize, from: usize, hole: usize, i: usize) -> Option<usize> {
    if n == 0 || i >= n {
        return None;
    }
    let from = from.min(n - 1);
    if i == from {
        return None;
    }
    let to = gap_to_target(from, hole, n);
    // 在"抽掉被拖标签"之后的列表里，i 的位置：它前面少了一个邻居
    let k = if i > from { i - 1 } else { i };
    Some(if k >= to { k + 1 } else { k })
}

/// 缝位次 → 落位目标位次。`move_tab(from, to)` 用的是"先摘掉再插入"的下标，
/// 所以 `from` 右边的缝要减 1（缝 3 其实还落在原第 2 号位上）。
pub fn gap_to_target(from: usize, hole: usize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let from = from.min(len - 1);
    if hole > from { hole - 1 } else { hole }.min(len - 1)
}

/// 这道缝会让顺序真的变吗？落在自己左右那两道缝 = 原地（不画竖线、不落位）
pub fn gap_changes_order(from: usize, hole: usize) -> bool {
    hole != from && hole != from + 1
}

/// 没人被拖时的目标位置：第 i 个标签落在第 i 个槽
pub fn rest_targets(first_left: f32, tab_w: f32, gap: f32, n: usize) -> Vec<f32> {
    (0..n).map(|slot| slot_x(first_left, tab_w, gap, slot)).collect()
}

/// 拖动中的目标位置：被拖的那个 = `drag_left`（已经夹过），其余按挤让位次落槽
pub fn drag_targets(
    first_left: f32,
    tab_w: f32,
    gap: f32,
    n: usize,
    from: usize,
    hole: usize,
    drag_left: f32,
) -> Vec<f32> {
    (0..n)
        .map(|i| match squeeze_slot(n, from, hole, i) {
            Some(slot) => slot_x(first_left, tab_w, gap, slot),
            None => drag_left,
        })
        .collect()
}

/// 被拖标签的左边界夹进标签条的可用范围：两端各留 `margin`。
///
/// 允许无限横拖是很坏的观感：手指还在拖，标签已经跑到窗口外面看不见了，
/// 松手到底落在哪一道缝上也全凭运气。夹住之后越界的那段位移不再生效，
/// 改由 [`edge_scroll`] 把整条滚起来——"还能往右拖"由滚动表达，而不是让标签飞出去。
pub fn clamp_drag_left(
    usable_left: f32,
    usable_right: f32,
    tab_w: f32,
    desired_left: f32,
    margin: f32,
) -> f32 {
    let lo = usable_left + margin;
    // 条窄到装不下"标签 + 两边余量"时也不许翻负：下限永远赢
    let hi = (usable_right - margin - tab_w).max(lo);
    desired_left.clamp(lo, hi)
}

/// 拖到两端时这一帧自动滚多少（px/帧）：中间一段返回 0，进左带为负、进右带为正，
/// 越靠边越快（线性到 `max_step`）。滚不滚由调用方看还有没有可滚的余量。
pub fn edge_scroll(px: f32, left: f32, right: f32, band: f32, max_step: f32) -> f32 {
    if band <= 0.0 || max_step <= 0.0 {
        return 0.0;
    }
    let l = ((left + band - px) / band).clamp(0.0, 1.0);
    let r = ((px - (right - band)) / band).clamp(0.0, 1.0);
    r * max_step - l * max_step
}

/// 一帧的插值：每个位置朝它的目标位次逼近一步。
///
/// 返回 `(这一帧的位置, 还在动吗)`。用指数逼近（`k = e^(-dt/τ)`）而不是线性 lerp：
/// 帧率变了观感不变，且越接近目标越慢，收尾自然。**死区吸附**（[`ANIM_EPS`]）
/// 保证有限帧内停住——停在死区外的话每帧都还要再 `request_repaint` 一次。
pub fn step_toward(cur: &[f32], targets: &[f32], dt: f32, tau: f32) -> (Vec<f32>, bool) {
    if cur.len() != targets.len() {
        // 数量对不上（刚开/关过标签）：插值没有意义，直接落位
        return (targets.to_vec(), false);
    }
    if !(dt > 0.0) || !(tau > 0.0) {
        // 首帧或时钟没走：位置不动，但别谎报"已经不用再画了"
        let moving = cur.iter().zip(targets).any(|(c, t)| (c - t).abs() > ANIM_EPS);
        return (cur.to_vec(), moving);
    }
    let k = (-dt / tau).exp();
    let mut out = Vec::with_capacity(cur.len());
    let mut moving = false;
    for (&c, &t) in cur.iter().zip(targets) {
        if (c - t).abs() <= ANIM_EPS {
            out.push(t); // 吸附：不留亚像素尾巴
        } else {
            out.push(t + (c - t) * k);
            moving = true;
        }
    }
    (out, moving)
}

/// 落位后把"每帧位置"按同一个排列搬一遍：新数组第 `k` 格取旧数组第 `order[k]` 格。
///
/// `move_tab` 之后每条标签都换了下标，不搬的话动画会从"别人的位置"起步、目标全乱，
/// 看起来是几条标签交叉乱飞。搬过之后每条标签都从自己刚才停的地方滑到新槽位，
/// 松手落位就是一段短滑行。
pub fn permute(cur: &[f32], order: &[usize]) -> Vec<f32> {
    if order.len() != cur.len() {
        return cur.to_vec();
    }
    order.iter().map(|&old| cur.get(old).copied().unwrap_or(0.0)).collect()
}

/// `+`（新建标签）这一帧该落在哪：**最右那条标签的右缘 + `gap`**。
///
/// 入参是这一帧**实际画出来的**标签矩形：静止时是槽位，拖动重排时是被拖那条的
/// 跟手位 + 其余标签插值的让位。所以拖动动画里 `+` 是跟着"此刻最右的那个标签"走的，
/// 而不是按"标签数 × 固定宽度"静态推算（那样拖动时它会钉在原地 —— UI-43）。
///
/// 两条边界：
/// · 没有标签 → 贴标签条左缘（`PLUS_EDGE`，保持旧行为）；
/// · 标签条太窄 / 标签被压缩 → 夹进条内，`right` 不越过 `strip.right()`
///   （越过去会被 `painter_at(rect)` 裁掉，看着在那儿、其实点不到）。
///
/// 标签条右侧**没有**「⋯」溢出菜单、也没有窗口按钮（窗口键在标题栏那个 panel 里，
/// 高度上是分开的），所以这里不用再给谁让位；将来加的话把 `strip` 传窄即可。
pub fn plus_rect(tab_rects: &[Rect], strip: Rect, gap: f32) -> Rect {
    // 取"最右"，不是"最后一条"：拖动中被拖那条可能已经跑到别的下标前面去了
    let right = tab_rects
        .iter()
        .fold(f32::NEG_INFINITY, |acc, r| acc.max(r.right()));
    let left = if right.is_finite() {
        right + gap
    } else {
        strip.left() + PLUS_EDGE
    };
    // 右边先让出 `PLUS_SIZE`，再夹：条比按钮还窄时退化成贴左缘，不让 clamp 的 min>max
    let hi = (strip.right() - PLUS_SIZE).max(strip.left());
    let left = left.clamp(strip.left(), hi);
    Rect::from_min_size(
        Pos2::new(left, strip.center().y - PLUS_SIZE * 0.5),
        Vec2::splat(PLUS_SIZE),
    )
}

/// 跨帧保存的拖拽状态（放 egui 临时内存里，不给 app 加字段）
#[derive(Clone, Copy, Default)]
struct DragState {
    /// 被拖标签的原下标；None = 没在拖
    from: Option<usize>,
    /// 按下点相对标签左边的偏移，用来跟手
    grab_dx: f32,
    /// 落点「缝」：0..=n（0 = 最左，n = 最右）。**全局位次**，标签条滚过也不变
    hole: usize,
    /// 这一帧夹好之后的左边界（跟手 x，已经夹进条内）——绘制与落位动画都认它
    left: f32,
}

impl DragState {
    /// 缝 → 落位目标下标（见 [`gap_to_target`]）
    fn target(&self, len: usize) -> Option<(usize, usize)> {
        let from = self.from?;
        if len == 0 {
            return None;
        }
        Some((from.min(len - 1), gap_to_target(from, self.hole, len)))
    }

    /// 这次拖动真的会改变顺序吗？（见 [`gap_changes_order`]）
    fn moves(&self) -> bool {
        self.from.is_some_and(|f| gap_changes_order(f, self.hole))
    }
}

/// 指针横坐标落在第几道「缝」上：0..=n，**全局位次**。
///
/// `spans` 是当前**可见**标签的 `(全局下标, 中心 x)`。滚动之后可见的第一个不一定还是
/// 0 号，所以这里返回标签的全局下标而不是可视窗口里的序号——`from` 与缝位次要能
/// 直接比大小，否则一滚动，落位就错到别人的缝上。
pub fn gap_at_x(spans: &[(usize, f32)], n: usize, px: f32) -> usize {
    for &(i, cx) in spans {
        if px < cx {
            return i.min(n);
        }
    }
    // 指针在所有可见标签右边：落在最后一个可见标签的右缝
    spans.last().map(|&(i, _)| (i + 1).min(n)).unwrap_or(n)
}

// ------------------------------------------- 子窗口拖回标签条（UI-41）
//
// 判定必须是**纯几何**的：拖动窗口边框是系统在管（`StartDrag` 进的是模态移动循环），
// egui 这一路根本收不到那次拖动，只能每帧读子窗口外框自己算。

/// 主窗口顶部的「标签条区域」（**屏幕**坐标）：标题栏 + 标签条那一条带子。
///
/// 为什么连标题栏一起算：标签条本身只有 34pt 高，子窗口的外框要压上它，
/// 指针得正对着窄窄一条；把标题栏也算进来，落点区就有 70pt，拖回来不用瞄准。
pub fn strip_band(main_outer: Rect) -> Rect {
    let h = theme::TITLE_BAR_H + theme::TAB_BAR_H;
    Rect::from_min_size(main_outer.min, Vec2::new(main_outer.width(), h))
}

/// 子窗口拖回到标签条上了吗：外框与标签条区域**有重叠**，且中心点**落在主窗口里**。
///
/// 两个条件缺一不可：只看重叠的话，窗口贴到主窗口左上角外面一点也算中；
/// 只看中心的话，窗口压在编辑区正中间（中心当然在主窗口里）也会被收走。
pub fn drop_hits_strip(child_outer: Rect, main_outer: Rect) -> bool {
    strip_band(main_outer).intersects(child_outer) && main_outer.contains(child_outer.center())
}

/// 松手会插到第几道缝（0..=n）：按子窗口中心的横坐标找最近的缝。
///
/// 只用来画高亮（"会插到这儿"），不参与收回之后的排序 —— 收回一律放回它原来那个标签位。
pub fn drop_slot(spans: &[(usize, f32)], n: usize, center_x: f32) -> usize {
    gap_at_x(spans, n, center_x)
}

// ---------------------------------------------------------------- 右键菜单

/// 标签右键菜单里的动作。
///
/// **只描述"要做什么"，不带任何状态**：菜单闭包只把它记进一个局部 `Option`，
/// 等这一帧的标签循环走完再统一执行——闭包里若直接关标签，正在遍历的
/// `geoms` 下标立刻错位，后面几条会画到别人的文档上。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuCmd {
    Close,
    CloseOthers,
    CloseRight,
    ClearTabs,
    CopyPath,
    Reveal,
    /// 拆到独立窗口（**同进程立即视口**，不新起进程）
    Detach,
}

/// 菜单项从前到后的顺序（改这里就改了整张菜单）
const MENU_ORDER: [MenuCmd; 7] = [
    MenuCmd::Close,
    MenuCmd::CloseOthers,
    MenuCmd::CloseRight,
    MenuCmd::ClearTabs,
    MenuCmd::Detach,
    MenuCmd::CopyPath,
    MenuCmd::Reveal,
];

/// 一条菜单项：动作 + 文案 + 能不能点
#[derive(Clone, Copy, Debug)]
pub struct MenuItem {
    pub cmd: MenuCmd,
    pub label: &'static str,
    pub enabled: bool,
}

/// 菜单项的**数量与顺序**（唯一真相）。禁用态见 [`MenuCmd::enabled`]：
/// "是不是未命名标签"这个条件不在签名里，只能拆两半——这里管"有哪些、什么顺序"，
/// 那边管"能不能点"。
pub fn menu_items(len: usize, i: usize, zh: bool) -> Vec<MenuCmd> {
    // 顺序与标签有没有落盘无关，所以这里的 `named` 只是占位
    menu_entries(len, i, true, zh).into_iter().map(|e| e.cmd).collect()
}

/// 画菜单用的完整条目表：顺序来自 [`MENU_ORDER`]，禁用态来自 [`MenuCmd::enabled`]。
pub fn menu_entries(len: usize, i: usize, named: bool, zh: bool) -> Vec<MenuItem> {
    // 下标夹住：菜单每帧重建，这一刻的 i 可能跟着拖拽/关标签变了
    let i = i.min(len.saturating_sub(1));
    MENU_ORDER
        .iter()
        .map(|&cmd| MenuItem { cmd, label: cmd.label(zh), enabled: cmd.enabled(len, i, named) })
        .collect()
}

impl MenuCmd {
    /// 中英两套文案。五条不值得再进 i18n 表（那张表是给成百条命令面板用的），
    /// 就地写完反而少一处来回。
    pub fn label(self, zh: bool) -> &'static str {
        match self {
            MenuCmd::Close => if zh { "关闭" } else { "Close" },
            MenuCmd::CloseOthers => if zh { "关闭其他" } else { "Close others" },
            MenuCmd::CloseRight => if zh { "关闭右侧" } else { "Close to the right" },
            MenuCmd::ClearTabs => if zh { "清空标签栏" } else { "Clear tabs" },
            MenuCmd::CopyPath => if zh { "复制路径" } else { "Copy path" },
            MenuCmd::Reveal => if zh { "在资源管理器中显示" } else { "Show in Explorer" },
            MenuCmd::Detach => if zh { "在新窗口打开" } else { "Open in new window" },
        }
    }

    /// 这条命令对"共 `len` 个标签里的第 `i` 个、且已落盘（`named`）"能不能点。
    ///
    /// 做不到的事宁可灰着：右键菜单最容易误触，灰掉说明"这里没东西可关 /
    /// 没有路径可复制"，比点了毫无反应强。
    pub fn enabled(self, len: usize, i: usize, named: bool) -> bool {
        match self {
            // 自己不存在就关不掉（i 越界说明这一帧的 geoms 已经过期）
            MenuCmd::Close => i < len,
            // 只剩一个标签，"关闭其他"关不掉任何东西
            MenuCmd::CloseOthers => len > 1,
            // 已经是最后一个，右边空着
            MenuCmd::CloseRight => i + 1 < len,
            MenuCmd::ClearTabs => len > 0,
            // 未命名标签没有磁盘路径，复制/定位都无意义
            MenuCmd::CopyPath | MenuCmd::Reveal => named,
            // 只剩一个标签也能拆：拆完主窗口会补一个空白页
            MenuCmd::Detach => true,
        }
    }
}

/// `(指针在窗口内的位置, 窗口外框)` → 指针在屏幕上的坐标
trait ScreenPos {
    fn pipe_screen(self) -> Option<Pos2>;
}

impl ScreenPos for (Option<Pos2>, Option<Rect>) {
    fn pipe_screen(self) -> Option<Pos2> {
        match self {
            (Some(p), Some(outer)) => Some(outer.min + p.to_vec2()),
            _ => None,
        }
    }
}

pub fn draw(ui: &mut egui::Ui, rect: Rect, app: &mut OrditexApp) {
    let painter = ui.painter_at(rect);
    // 拖回提示（UI-41）：有子窗口压在标签条上 → 整条换成 accent_wash 的底。
    // **必须铺在标签下面**：铺在上面会把标签名、彩色点、`✕` 一起盖掉（实测过一张）。
    let strip_fill = if app.drag_back_rect.is_some() { theme::accent_wash() } else { theme::tab_strip() };
    painter.rect_filled(rect, Rounding::ZERO, strip_fill);

    // 批 A：撤销「工程固定单栏」——工程与文件两模式统一用标签栏最左侧的侧栏按钮（欢迎页不画标签栏故无按钮）。
    let toggle_rect = Rect::from_center_size(
        Pos2::new(rect.left() + SIDEBAR_TOGGLE_ROOM * 0.5, rect.center().y),
        Vec2::splat(SIDEBAR_TOGGLE_SIZE),
    );
    let toggle_name = if app.sidebar_open {
        if app.lang == Lang::Zh { "收起侧栏" } else { "Collapse sidebar" }
    } else if app.lang == Lang::Zh { "展开侧栏" } else { "Expand sidebar" };
    let toggle_glyph = if app.sidebar_open { "‹" } else { "›" };
    let toggle_resp = kit::icon_button(
        ui,
        toggle_rect,
        egui::Id::new("tabs_sidebar_toggle"),
        toggle_glyph,
        egui::FontId::new(18.0, egui::FontFamily::Proportional),
        strip_fill,
        true,
        toggle_name,
    );
    let toggle_resp = toggle_resp.on_hover_text(toggle_name);
    if kit::activated(ui, &toggle_resp) {
        app.sidebar_open = !app.sidebar_open;
    }
    app.sidebar_toggle_hit = toggle_rect;
    // 后续标签/加号/拖拽算法全部在按钮右侧的内容区运行，不遮挡第一标签。
    let rect = Rect::from_min_max(Pos2::new(rect.left() + SIDEBAR_TOGGLE_ROOM, rect.top()), rect.max);

    let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
    let tab_h = rect.height();

    // An empty project is represented internally by one hidden sentinel Document; draw only the bar + plus.
    // Empty project tabs are virtual and never painted/clickable.
    let texts: Vec<f32> = if app.is_project_empty() { Vec::new() } else {
        app.docs.iter().map(|d| painter.layout_no_wrap(d.title.clone(), font.clone(), theme::ink()).size().x).collect()
    };
    let n = texts.len();
    let avail = rect.width() - 52.0; // 给 `+` 留位
    // 默认宽度与侧栏对齐（初始进去时标签宽度 = 侧栏宽度）
    let sidebar_w = app.sidebar_w.clamp(theme::SIDEBAR_MIN, theme::SIDEBAR_MAX);
    let mut w = (texts.iter().cloned().fold(0.0_f32, f32::max) + 72.0).max(sidebar_w);
    w = w.clamp(MIN_TAB_W, MAX_TAB_W);
    // 批二：即使只有一个标签，也要给左侧侧栏按钮让位后按可用宽度收缩（不再固定顶到最大宽越窗）。
    if n > 0 && n as f32 * (w + TAB_GAP) - TAB_GAP > avail {
        w = ((avail - (n as f32 - 1.0) * TAB_GAP) / n as f32).max(MIN_TAB_W);
    }

    // 放不下就横向滚动（而不是把后面的标签直接丢掉）
    let total_w = n as f32 * (w + TAB_GAP) - TAB_GAP;
    let max_scroll = (total_w - avail).max(0.0);

    let drag_id = egui::Id::new("orditex_tabs_drag");
    let mut drag: DragState = ui.ctx().data_mut(|d| d.get_temp(drag_id).unwrap_or_default());

    let scroll_before = app.tab_scroll;
    if ui.rect_contains_pointer(rect) && max_scroll > 0.0 {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            app.tab_scroll = (app.tab_scroll - dy * 1.6).clamp(0.0, max_scroll);
        }
    }
    // 让当前标签滚进视野——**只在这一帧换过标签时才管**。
    // 每帧都管的话，滚轮往右滚、或者拖动时往右自动滚，都会因为"最左边那个标签
    // 露出来的部分少了"被立刻拽回 0：滚动看着就是死的，C17 的边缘滚动也白做。
    let act_id = egui::Id::new("orditex_tabs_act");
    if ui.ctx().data_mut(|d| d.get_temp(act_id)) != Some(app.active) {
        let active_x = app.active as f32 * (w + TAB_GAP);
        if active_x < app.tab_scroll {
            app.tab_scroll = active_x;
        } else if active_x + w > app.tab_scroll + avail {
            app.tab_scroll = (active_x + w - avail).clamp(0.0, max_scroll);
        }
        ui.ctx().data_mut(|d| d.insert_temp(act_id, app.active));
    }
    app.tab_scroll = app.tab_scroll.clamp(0.0, max_scroll);

    // 被拖标签的可用横向范围：两端各留 DRAG_MARGIN，右边再给 `+` 留位。
    // 拖到头是"贴边停住 + 整条自己滚"，而不是飞出标签条。
    let usable_left = rect.left();
    let usable_right = (rect.right() - PLUS_ROOM).max(usable_left + w);

    // 拖到两端 → 标签条自己滚起来，省得用户还要腾另一只手去滚滚轮
    if drag.from.is_some() && max_scroll > 0.0 {
        if let Some(px) = ui.input(|i| i.pointer.interact_pos()).map(|p| p.x) {
            let d = edge_scroll(px, usable_left, usable_right, EDGE_BAND, EDGE_STEP);
            if d != 0.0 {
                app.tab_scroll = (app.tab_scroll + d).clamp(0.0, max_scroll);
                ui.ctx().request_repaint(); // 手指不松就一直滚
            }
        }
    }

    let first_left = rect.left() - app.tab_scroll;
    let mut geoms: Vec<(usize, Rect, bool)> = Vec::new();
    let mut x = first_left;
    for i in 0..n {
        // 完全在可视区之外就跳过（不再 break，否则后面的永远画不出来）
        if x + w < rect.left() {
            x += w + TAB_GAP;
            continue;
        }
        if x > rect.right() - PLUS_ROOM {
            break;
        }
        // The sidebar toggle button (< or >) always occupies SIDEBAR_TOGGLE_ROOM before the first tab,
        // so even the first tab is a free-standing pill-like sheet: round its top-left corner too.
        geoms.push((
            i,
            Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, tab_h)),
            true,
        ));
        x += w + TAB_GAP;
    }
    let vis = geoms.len();

    // ---- 第一遍：交互 + 拖拽状态机 ----
    // 拆两遍是为了"先知道这一帧的位次，再按位次画"：其余标签的挤让位置要是等画完
    // 才算出来，就只能慢一帧回落。`ui.interact` 同一个 id 一帧只该调一次，
    // 所以先把 Response 收进 Vec，第二遍只管画。
    // Right-click on empty tab-bar space: offer Clear tabs when at least one real tab exists.
    let mut bar_clear_tabs = false;
    if n > 0 {
        let bar_resp = ui.interact(rect, egui::Id::new("tab_bar_background_menu"), Sense::click());
        bar_resp.context_menu(|ui| {
            ui.set_min_width(168.0);
            if ui.button(if app.lang == Lang::Zh { "清空标签栏" } else { "Clear tabs" }).clicked() {
                bar_clear_tabs = true;
                ui.close_menu();
            }
        });
    }

    let mut resps: Vec<egui::Response> = Vec::with_capacity(vis);
    for (i, tab, _) in &geoms {
        // 标签：Tab + 文档标题当名字，选中态跟 app.active 走（读屏器靠它报"第几个标签"）
        let title = app.docs.get(*i).map(|d| d.title.clone()).unwrap_or_default();
        let active = *i == app.active;
        resps.push(a11y::interact_with(
            ui,
            *tab,
            egui::Id::new(("tab", *i)),
            Sense::click_and_drag(),
            Role::Tab,
            title,
            |b| b.set_selected(active),
        ));
    }

    // 可视标签的 (全局下标, 中心 x)：缝的解析只认这两样
    let spans: Vec<(usize, f32)> = geoms.iter().map(|(i, r, _)| (*i, r.center().x)).collect();

    let mut drop_to: Option<(usize, usize)> = None;
    // 拖到窗口外 → 变成独立窗口（轻量方案：交给新进程）
    let mut detach_req: Option<usize> = None;
    // 这一帧发生过拖动/刚松手 → 不要把它当成点击
    let mut dragged_now = false;
    // 刚松手那一帧的拖动状态：这一帧**仍按拖动中的位次算目标**，理由见下面的 `held`
    let mut released: Option<DragState> = None;

    for (k, (i, tab, _)) in geoms.iter().enumerate() {
        let i = *i;
        let resp = &resps[k];
        if resp.drag_started() {
            let px = resp.interact_pointer_pos().map(|p| p.x).unwrap_or(tab.center().x);
            drag = DragState {
                from: Some(i),
                grab_dx: px - tab.left(),
                hole: i,
                left: clamp_drag_left(usable_left, usable_right, w, tab.left(), DRAG_MARGIN),
            };
        }
        if resp.dragged() && drag.from == Some(i) {
            dragged_now = true;
            // 指针偶尔读不到（拖到窗口边缘外）就沿用上一帧，别让标签跳一下
            let px = resp.interact_pointer_pos().map(|p| p.x).unwrap_or(drag.left + drag.grab_dx);
            drag.left = clamp_drag_left(usable_left, usable_right, w, px - drag.grab_dx, DRAG_MARGIN);
            drag.hole = gap_at_x(&spans, n, px);
        }
        if resp.drag_stopped() {
            dragged_now = true;
            let outside = ui
                .ctx()
                .input(|i| i.pointer.interact_pos())
                .map(|p| !ui.ctx().screen_rect().expand(24.0).contains(p))
                .unwrap_or(false);
            if outside {
                detach_req = Some(i);
            } else if drag.moves() {
                drop_to = drag.target(n);
            }
            released = Some(drag);
            drag = DragState::default();
        }
    }

    // ---- 拖出标签栏 3px：当场甩出一个独立窗口（不等松手） ----
    //
    // 用户口径：「手势就是直接拖，离开标签栏 3px 之后就拖拽出一个窗口；
    // 不影响原动画，动画还是只在标签栏」。所以：
    //   · 还在条内 → 照旧走挤让动画（drag 状态不动）
    //   · 一出条 → 立刻拆窗口，并把标签栏的拖动状态清掉（这条不再参与挤让）
    let mut drag_out_from: Option<(usize, f32)> = None;
    if detach_req.is_none() && drag.from.is_some() {
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let gone = p.y < rect.top() - 3.0
                || p.y > rect.bottom() + 3.0
                || p.x < rect.left() - 3.0
                || p.x > rect.right() + 3.0;
            if gone {
                drag_out_from = drag.from.map(|i| (i, drag.grab_dx));
                dragged_now = true; // 这一帧别再当点击处理
                drag = DragState::default();
            }
        }
    }

    // ---- 每帧位置：目标 = 位次解析结果，逐帧逼近（松手后自己收敛） ----
    let anim_id = egui::Id::new("orditex_tabs_anim");
    let mut xs: Vec<f32> = ui.ctx().data_mut(|d| d.get_temp(anim_id).unwrap_or_default());
    if xs.len() != n {
        // 开/关过标签：数量对不上就别插值了，直接落位（否则是从别人的位置起飞）
        xs = rest_targets(first_left, w, TAB_GAP, n);
    }
    // 滚动是"立刻生效"的：不拖的时候整条一起平移，别让滚轮滚动带出一层橡皮筋
    let dscroll = app.tab_scroll - scroll_before;
    if dscroll != 0.0 && drag.from.is_none() {
        for v in xs.iter_mut() {
            *v -= dscroll;
        }
    }
    // 目标位次用的拖动状态：还在拖就是当前状态；**松手这一帧用快照**。
    // 为什么不能直接退回静止位次：这一帧文档顺序还没改（`move_tab` 在函数末尾），
    // 退回静止位次会让"刚被让出去的那几个标签"先朝旧槽位抽一下，紧接着 permute
    // 又把它们映射到新下标，于是松手瞬间有个几像素的回头抖动。
    // 按拖动中的位次算完再 permute，每条标签的下一帧目标正好等于它已经在的位置。
    let held = if drag.from.is_some() { Some(drag) } else { released };
    let targets = match held.and_then(|st| st.from.map(|f| (f, st.hole, st.left))) {
        Some((f, hole, left)) if f < n => drag_targets(first_left, w, TAB_GAP, n, f, hole, left),
        _ => rest_targets(first_left, w, TAB_GAP, n),
    };
    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
    // 批 D：重排挤让插值纳入 motion 策略；Off/Reduced 立即落位不突跳、不排帧。
    let (mut next_xs, moving) = if crate::ui::motion::enabled(ui.ctx()) {
        step_toward(&xs, &targets, dt, ANIM_TAU)
    } else {
        (targets.clone(), false)
    };
    // 被拖的那个直接用跟手 x，别让它跟在插值后面拖泥带水
    if let Some(st) = held {
        if let Some(v) = st.from.and_then(|f| next_xs.get_mut(f)) {
            *v = st.left;
        }
    }
    if moving {
        ui.ctx().request_repaint(); // 还在动就接着要下一帧，停了自然就不画了
    }

    let mut close_req: Option<usize> = None;
    let mut activate: Option<usize> = None;
    // 右键菜单点中的动作。**不当场执行**：这一帧还在遍历 geoms，
    // 关标签会让后面的下标错位，统一留到循环外。
    let mut menu_cmd: Option<(usize, MenuCmd)> = None;
    let zh = app.lang == Lang::Zh;

    // 这一帧**真正画出来**的标签矩形（拖动跟手位 + 挤让插值位之后的）。
    // `+` 的落点只认它（UI-43）：拖动重排时标签还在插值，静态推算会让 `+` 钉在原地。
    let mut drawn: Vec<Rect> = Vec::with_capacity(vis);
    let color_map_id = egui::Id::new(("orditex_tab_palette_slots", ui.ctx().viewport_id()));
    let serials: Vec<u64> = app.docs.iter().map(|d| d.serial).collect();
    let palette_slots = ui.ctx().data_mut(|d| {
        let mut assigned: Vec<(u64, usize)> = d.get_temp(color_map_id).unwrap_or_default();
        let slots = tab_palette_slots(&serials, &mut assigned);
        d.insert_temp(color_map_id, assigned);
        slots
    });
    let tab_color = |idx: usize| theme::morandi(palette_slots.get(idx).copied().unwrap_or(idx));

    for (k, (i, tab, round_left)) in geoms.iter().enumerate() {
        let i = *i;
        let resp = &resps[k];
        let active = i == app.active;
        let dirty = app.docs[i].dirty;

        // ---- 右键菜单：闭包里只记动作 ----
        // `named`/`zh` 提前取好，闭包就不再碰 `app`，省得和外面的可变借用打架
        let named = app.docs.get(i).is_some_and(|d| d.path.is_some());
        resp.context_menu(|ui| {
            ui.set_min_width(168.0);
            for entry in menu_entries(n, i, named, zh) {
                // 关闭类 / 路径类分两组：误触代价差得远
                if entry.cmd == MenuCmd::CopyPath {
                    ui.separator();
                }
                if ui.add_enabled(entry.enabled, egui::Button::new(entry.label)).clicked() {
                    menu_cmd = Some((i, entry.cmd));
                    ui.close_menu();
                }
            }
        });

        // ---- 绘制：被拖的跟手（已经夹在条内），其余按位次插值落槽 ----
        let dragging = drag.from == Some(i);
        let left = if dragging { drag.left } else { next_xs.get(i).copied().unwrap_or(tab.left()) };
        let draw_rect = Rect::from_min_size(Pos2::new(left, tab.top()), tab.size());
        drawn.push(draw_rect);

        let doc_serial = app.docs[i].serial;
        // 批 D：新出现的标签纸片淡入（BASE 160ms），Off 首帧即满不透明；最终宽度/位置/命中不变。
        let tab_alpha = crate::ui::motion::enter(ui.ctx(), egui::Id::new(("tab_enter", doc_serial)), true, crate::ui::motion::BASE);
        let mut tab_painter = painter.clone();
        tab_painter.multiply_opacity(tab_alpha);
        let painter = tab_painter;
        let bar_mark = egui::Id::new(("tab_active_bar", doc_serial));
        if !active && !dragging { crate::ui::motion::reset_enter(ui.ctx(), bar_mark); }
        if dragging {
            // 「抬起来」：先抹平条底（压住底下的邻位标签），再垫 2px 阴影，最后铺面
            fill_tab(&painter, draw_rect.expand(2.0), *round_left, R_TOP, theme::tab_strip());
            let lift = Rect::from_center_size(draw_rect.center(), draw_rect.size() + Vec2::splat(2.0));
            crate::ui::kit::paint_shadow(&painter, lift, R_TOP, true);
            tab_with_bar(&painter, lift, *round_left, theme::surface(), tab_color(i));
        } else if active {
            // 120ms quicksettle：新活动标签的墨条在自身顶部从中心生长；Off/Reduced 直接原形状。（不移动文字/宽度）
            let bar_p = crate::ui::motion::enter(ui.ctx(), bar_mark, true, crate::ui::motion::QUICK);
            tab_with_bar_progress(&painter, draw_rect, *round_left, theme::paper(), tab_color(i), bar_p);
        } else if resp.hovered() {
            fill_tab(&painter, draw_rect, *round_left, R_TOP, theme::tab_hover());
        }

        // 标签识别点（莫兰迪色，按序轮换）。连续预览换路径：拼接预览是空心环 + 中间短横，普通稿仍是实心点。
        let dot_c = Pos2::new(draw_rect.left() + TAB_DOT_INSET, rect.center().y);
        if app.docs[i].stitch.is_some() {
            let col = tab_color(i);
            painter.circle_stroke(dot_c, TAB_DOT_RADIUS + 0.6, egui::Stroke::new(1.2_f32, col));
            painter.line_segment([Pos2::new(dot_c.x - 1.6, dot_c.y), Pos2::new(dot_c.x + 1.6, dot_c.y)], egui::Stroke::new(1.2_f32, col));
        } else {
            painter.circle_filled(dot_c, TAB_DOT_RADIUS, tab_color(i));
        }

        // 圆点右缘到文字起点留 10.5pt 呼吸（原 8.5pt 太挤）；文字裁剪起点随之前移，右缘/关闭键/标签宽完全不变。
        let text_clip = Rect::from_min_max(
            Pos2::new(draw_rect.left() + TAB_TEXT_X - 4.0, draw_rect.top()),
            Pos2::new(draw_rect.right() - 28.0, draw_rect.bottom()),
        );
        painter.with_clip_rect(text_clip).text(
            Pos2::new(draw_rect.left() + TAB_TEXT_X, rect.center().y),
            Align2::LEFT_CENTER,
            app.docs[i].title.clone(),
            font.clone(),
            if active { theme::ink() } else { theme::ink_dim() },
        );

        // 命中区留在原位（动画途中不必再点叉）
        let mark = Rect::from_center_size(
            Pos2::new(tab.right() - 16.0, rect.center().y),
            Vec2::new(16.0, 16.0),
        );
        let mark_draw = Rect::from_center_size(
            Pos2::new(draw_rect.right() - 16.0, rect.center().y),
            Vec2::new(16.0, 16.0),
        );
        // 关闭键：名字带上标签标题，否则一排"关闭"分不清关的是哪一个
        let mark_resp = a11y::interact(
            ui,
            mark,
            egui::Id::new(("tabclose", i)),
            Sense::click(),
            Role::Button,
            format!("{}：{}", if zh { "关闭标签" } else { "Close tab" }, app.docs[i].title),
        );
        // 批 C：关闭键是两条圆头矢量线段的自绘 ×（旧字体 ✕ 缺字显示豆腐框）；脏稿未 hover 仍显示莫兰迪小圆点。
        let close_hovered = mark_resp.hovered() || (resp.hovered() && !dirty);
        if close_hovered {
            painter.circle_filled(mark_draw.center(), 8.0, theme::hover());
            crate::ui::kit::paint_close_x(&painter, mark_draw.center(), 4.4, egui::Stroke::new(1.4_f32, theme::ink_dim()));
        } else if dirty {
            painter.circle_filled(mark_draw.center(), 2.5, tab_color(i));
        }

        if mark_resp.clicked() {
            close_req = Some(i);
        } else if resp.clicked() {
            activate = Some(i);
        }
        // 中键关标签（B-04）：浏览器 / VS Code 的通用手势。`Sense::click()` 只认主键。
        if close_req.is_none()
            && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Middle))
            && ui
                .input(|i| i.pointer.interact_pos())
                .map(|p| tab.contains(p))
                .unwrap_or(false)
        {
            close_req = Some(i);
        }

    }

    // ---- UI-44：拖动重排**不画落点竖线** ----
    // 用户口径（2026-12-14，看真机截图点的名）：「那个拖动超过范围时出现的那个竖条不要让它出现」。
    // 原来这里按 `drag.hole` 在槽位边界画一根 2.5pt 的莫兰迪竖线当前插位提示；问题是拖到
    // 最右（超出其它标签的范围）时它正好落在最后一个标签右边那段空白里，看着像一根孤零零的
    // 杂线，反而分不清是"插入位"还是绘图残留。落点其实已经由**其余标签让出来的洞**表达了，
    // 所以整根去掉（不留条件分支，免得"某个角度还会冒出来"）。
    // 拖回提示（UI-41，下面那段 `DROP_BAR_HALF_W` 的 accent 竖条）是另一回事，保留。

    // ---- 拖回提示（UI-41）：有子窗口压在标签条上 → 松手就收回这里 ----
    //
    // 两层：整条换成极淡的底色（在函数开头铺、压在标签下面），这里再在插入位画
    // 一条竖直短条（「会插到这儿」）。颜色走主题令牌 `accent_wash` / `accent_sel`。
    // 判定与取数在 `app.rs::drag_back_tick`：这里只画，`drag_back_rect` 已经是换算到
    // **本窗口坐标**的子窗口外框。
    if let Some(hit) = app.drag_back_rect {
        if n > 0 {
            let slot = drop_slot(&spans, n, hit.center().x);
            let line_x = slot_x(first_left, w, TAB_GAP, slot.min(n)) - TAB_GAP * 0.5;
            let bar = Rect::from_min_max(
                Pos2::new(line_x - DROP_BAR_HALF_W, rect.top() + 3.0),
                Pos2::new(line_x + DROP_BAR_HALF_W, rect.bottom() - 3.0),
            );
            painter.rect_filled(bar, Rounding::same(DROP_BAR_HALF_W), theme::accent_sel());
        }
        // 手指还按着的时候主窗口收不到输入（系统在模态移动循环里），得自己续帧，
        // 否则「靠近标签条」的高亮要等下一次输入才出现，看着就是没反应。
        ui.ctx().request_repaint();
    }

    // 新建按钮：跟在**这一帧最右那条标签**的右缘（`PLUS_GAP` 沿用标签间的缝）。
    // 拖动重排动画里跟着一起走：`drawn` 里放的就是这一帧画出来的那些矩形。
    // 命中区和绘制区是同一个 `plus`，不存在"看着在那儿、点不到"。
    let plus = plus_rect(&drawn, rect, PLUS_GAP);
    let plus_resp = a11y::interact(
        ui,
        plus,
        egui::Id::new("tab_new"),
        Sense::click(),
        Role::Button,
        if zh { "新建标签" } else { "New tab" },
    );
    if plus_resp.hovered() {
        painter.rect_filled(plus, Rounding::same(5.0), theme::tab_hover());
    }
    painter.text(
        plus.center(),
        Align2::CENTER_CENTER,
        "+",
        egui::FontId::new(14.0, egui::FontFamily::Proportional),
        theme::ink_dim(),
    );
    if plus_resp.clicked() {
        app.new_doc();
    }

    if bar_clear_tabs { app.clear_tabs(); }

    // 拖拽状态写回：拖完（或中途被抢走）就清掉，绝不遗留
    if drag.from.is_some() {
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, drag));
    } else {
        ui.ctx().data_mut(|d| d.remove::<DragState>(drag_id));
    }

    // 落位先于点击：拖动不切换、松手不切换
    if let Some(i) = detach_req {
        app.detach_tab(i);
    }
    if let Some((i, grab_dx)) = drag_out_from {
        // 指针在屏幕上的位置 = 窗口外框左上角 + 指针
        let screen = ui
            .ctx()
            .input(|inp| (inp.pointer.interact_pos(), inp.viewport().outer_rect))
            .pipe_screen();
        if let (Some(vid), Some(screen)) = (app.detach_tab_ex(i), screen) {
            // 抓点放在标题栏高度上，窗口就像被"拎着"一样跟着走
            let grab = Vec2::new(grab_dx.clamp(0.0, w), 12.0);
            app.drag_out = Some((vid, grab, screen));
        }
    }
    if let Some((from, to)) = drop_to {
        // 先把"每帧位置"按同一个排列搬一遍，再改文档顺序：这样每条标签都从自己
        // 刚才停的地方滑到新槽位，而不是从下标的旧值起飞（那是交叉乱飞）
        let order = reorder(app.docs.len(), from, to);
        next_xs = permute(&next_xs, &order);
        app.move_tab(from, to);
    }

    // ---- 菜单动作统一执行：循环已走完，改 docs 不会打乱任何在用下标 ----
    if let Some((i, cmd)) = menu_cmd {
        let i = i.min(app.docs.len().saturating_sub(1));
        match cmd {
            // 复用"关当前标签"那条路：脏文档先落盘的策略只写在一处
            MenuCmd::Close => {
                app.close_tab_indices(&[i]);
            }
            MenuCmd::CloseOthers => app.close_tabs_except(i),
            // 关掉几个不弹提示：菜单上已经写明"右侧"，用户预期就是右边全没，
            // 再报"关掉了 N 个"纯属啰嗦
            MenuCmd::CloseRight => {
                app.close_tabs_right(i);
            }
            MenuCmd::ClearTabs => app.clear_tabs(),
            MenuCmd::CopyPath => {
                // 复制完整路径而不是文件名：粘到命令行/聊天框里都能直接用
                if let Some(p) = app.tab_path_of(i) {
                    ui.ctx().copy_text(p.display().to_string());
                }
            }
            // 失败原因由 app 记进 last_error，这里不重复报
            MenuCmd::Reveal => {
                app.reveal_tab(i);
            }
            MenuCmd::Detach => app.detach_tab(i),
        }
    }

    if let Some(i) = close_req {
        app.close_tab_indices(&[i]);
    } else if let Some(i) = activate {
        if !dragged_now {
            // 走 `activate_doc`：它会丢掉正在进行的输入法组合（IX-10）
            app.activate_doc(i);
        }
    }

    // 每帧位置写回：松手后的那段落位收敛也靠它（收敛了就没人再 request_repaint）
    ui.ctx().data_mut(|d| d.insert_temp(anim_id, next_xs));
}
