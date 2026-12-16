//! 侧栏把手与「拖动改宽度」窄条的几何关系。
//!
//! 这两块必须**严格不重叠**：重叠时把手（Tooltip 层）会把 drag 的 hover 吃掉，
//! 鼠标停在边界线上既看不到左右箭头、也拖不动（用户实测反馈过）。

use orditex_gui::theme;
use orditex_gui::ui::sidebar::{grip_x_range, handle_x_range, SIDEBAR_GRAB};

#[test]
fn handle_never_covers_the_drag_strip() {
    for w in [180.0f32, 200.0, 263.0, 400.0] {
        let (_, right) = handle_x_range(true, w);
        let (strip_left, strip_right) = grip_x_range(w);
        // 判定区现在是 `[w-6, w+18]`（24pt，IX-09：边界线左边也要抓得到）：
        // 视觉那条仍是 3px（[w-1, w+2]）。
        assert!(
            (strip_left - (w - 6.0)).abs() < 0.001 && (strip_right - (w + 18.0)).abs() < 0.001,
            "拖拽条判定区应为 [w-6, w+18]（24pt），实际 [{strip_left}, {strip_right}]"
        );
        assert!(
            right <= strip_left + 0.001,
            "把手右边缘 {right} 压到了拖拽条（{strip_left}..{w}）"
        );
    }
}

#[test]
fn handle_keeps_its_width() {
    for w in [180.0f32, 200.0, 400.0] {
        let (left, right) = handle_x_range(true, w);
        assert!(
            (right - left - theme::SIDEBAR_HANDLE_W).abs() < 0.001,
            "宽度应恒为 SIDEBAR_HANDLE_W，实际 {}",
            right - left
        );
        assert!(left >= 0.0, "左边缘不该跑到窗口外：{left}");
    }
}

#[test]
fn collapsed_handle_sits_at_the_left_edge() {
    let (left, right) = handle_x_range(false, 200.0);
    assert_eq!(left, 0.0);
    assert!((right - theme::SIDEBAR_HANDLE_W).abs() < 0.001);
}

#[test]
fn drag_strip_starts_where_handle_ends() {
    // 把手右边缘必须正好贴着拖拽条判定区的左边界（两者不能有缝、更不能重叠）
    let (_, right) = handle_x_range(true, 240.0);
    let (strip_left, _) = grip_x_range(240.0);
    assert!((right - (strip_left - 1.0)).abs() < 0.001, "把手 {right} 应紧贴拖拽条 {strip_left} 的左侧");
    // 顺带守住「把手还在侧栏里」这条：不能因为让位跑到边界线外面去
    assert!(right < 240.0 - SIDEBAR_GRAB, "把手不该跨过边界线");
}
