# 侧栏：把手与「拖动改宽度」不再打架

日期：2026-12-13 · 范围：`app.rs`、`ui/sidebar.rs`、新测试 `tests/sidebar_handle.rs`

## 症状（用户）

「悬浮把手和调节宽度有冲突：鼠标停在边界线上不出现左右箭头，也拖不动。」

## 原因

两块控件**重叠**：

| 控件 | 位置（逻辑 x） | 层 |
|---|---|---|
| 悬浮把手 `‹` | `[sidebar_w-28, sidebar_w]` | Tooltip（最高） |
| 宽度拖拽条 | `[sidebar_w-4, sidebar_w+2]` | 面板内部 |

把手在更高的层上，把边界那 6px 的 hover 全吃掉 → 拖拽条拿不到 `hovered()`，
既不出 `ResizeHorizontal` 光标，也收不到拖拽。

## 修法

1. **几何上分开**：把手右边缘收到 `sidebar_w - 1`（`SIDEBAR_GRAB`），
   拖拽条独占 **`[sidebar_w-1, sidebar_w+2]`（3px，用户指定的范围）**。
   两个范围都抽成纯函数（`handle_x_range` / `grip_x_range`），4 条测试钉住
   （不重叠、把手宽度恒为 28、收起时贴左边缘、拖拽条右端是 `w+2`）。
2. **拖拽条改成跨边界线的独立层**（`draw_resize_grip`，`Order::Foreground` 的 Area）。
   原来放在侧栏面板里会被裁到面板内侧，从正文那一侧（x > sidebar_w）根本够不到；
   现在 `w-1 .. w+2` 都能起拖、都显示左右箭头光标。
3. 仍然**不用** `SidePanel::resizable`：它会让面板宽度带上 egui 自己算的边距，
   正文 x 漂几个像素，headless 的点击用例会点到隔壁字符（踩过一次）。

## 验证

- `tests/sidebar_handle.rs` 4 条几何测试；
- laptop 上真拖：从边界拖 +63px，侧栏确实变宽（截图对比），说明拖拽链通；
- hover 截图在 laptop 上不可靠：**app 空闲不重绘**，`SetCursorPos` 挪动后如果不产生
  有效输入事件，画面不变 → 只能靠真机手感确认光标形状。

717 测试全绿、不变量全过、`out\orditex-0.1.0-win64.zip` 5.34 MB。
