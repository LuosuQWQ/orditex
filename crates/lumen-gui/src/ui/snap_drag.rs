//! 批 D：全屏退出后的「确认已成为普通窗口再交由 Windows 原生移动」纯状态机。
//! 普通窗口/最大化已改为标题栏按下沿直接 `win::begin_native_move`；这里只保留 F11 全屏先恢复 bounds、
//! 等真实 viewport 报告不再是全屏/最大化（或有限帧超时）后触发**一次**原生移动。原生 SendMessage 模态循环会阻塞到松键，不重试。

use eframe::egui::Pos2;

pub const DRAG_INTENT_PX: f32 = 4.5;
pub const RESTORE_TIMEOUT_FRAMES: u8 = 12;
/// 兼容旧常量；原生移动不重试。
pub const STARTDRAG_RETRIES: u8 = 0;
pub const RETRY_INTERVAL_FRAMES: u8 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind { Fullscreen, Maximized }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapPhase {
    Idle,
    /// 旧兼容：仅纯测试观察最小移动阈值；生产普通/最大化不再走此路径。
    Tracking { origin: Pos2, kind: DragKind },
    Waiting { kind: DragKind, waited: u8 },
    Done,
}

#[derive(Clone, Copy, Debug)]
pub struct SnapFrame {
    pub pointer_down: bool,
    pub pointer_pos: Option<Pos2>,
    pub drag_started: bool,
    pub viewport_maximized: Option<bool>,
    pub viewport_fullscreen: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapAction { RestoreMaximized, NativeMove }

#[derive(Clone, Copy, Debug)]
pub struct SnapDrag { pub phase: SnapPhase }
impl Default for SnapDrag { fn default() -> Self { Self { phase: SnapPhase::Idle } } }

impl SnapDrag {
    pub fn is_idle(&self) -> bool { matches!(self.phase, SnapPhase::Idle) }
    pub fn is_busy(&self) -> bool { !self.is_idle() }
    pub fn is_waiting(&self) -> bool { matches!(self.phase, SnapPhase::Waiting { .. }) }
    pub fn cancel(&mut self) { self.phase = SnapPhase::Idle; }
    pub fn begin_tracking(&mut self, origin: Pos2, kind: DragKind) { if self.is_idle() { self.phase = SnapPhase::Tracking { origin, kind }; } }
    pub fn enter_waiting(&mut self, kind: DragKind) { self.phase = SnapPhase::Waiting { kind, waited: 0 }; }
    pub fn step(&mut self, f: SnapFrame) -> Vec<SnapAction> {
        match self.phase {
            SnapPhase::Idle => Vec::new(),
            SnapPhase::Done => { if !f.pointer_down { self.phase = SnapPhase::Idle; } Vec::new() },
            SnapPhase::Tracking { origin, kind } => {
                if !f.pointer_down { self.phase = SnapPhase::Idle; return Vec::new(); }
                let moved = f.drag_started || f.pointer_pos.map(|p| p.distance(origin) > DRAG_INTENT_PX).unwrap_or(false);
                if moved { self.phase = SnapPhase::Waiting { kind, waited: 0 }; vec![SnapAction::RestoreMaximized] } else { Vec::new() }
            }
            SnapPhase::Waiting { kind, mut waited } => {
                if !f.pointer_down { self.phase = SnapPhase::Idle; return Vec::new(); }
                let max_off = matches!(f.viewport_maximized, Some(false) | None);
                let fs_off = matches!(f.viewport_fullscreen, Some(false) | None);
                if (max_off && fs_off) || waited >= RESTORE_TIMEOUT_FRAMES {
                    // 原生移动仅触发一次；系统模态循环期间不重试，完成后等松键/下一帧回到 Idle。
                    self.phase = SnapPhase::Done;
                    vec![SnapAction::NativeMove]
                } else { waited = waited.saturating_add(1); self.phase = SnapPhase::Waiting { kind, waited }; Vec::new() }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn down(p: Pos2) -> SnapFrame { SnapFrame { pointer_down: true, pointer_pos: Some(p), drag_started: false, viewport_maximized: Some(false), viewport_fullscreen: Some(false) } }
    #[test]
    fn waits_until_viewport_reports_normal_or_timeout_then_one_native_move_no_retry() {
        let mut m = SnapDrag::default(); m.enter_waiting(DragKind::Fullscreen);
        let still_fs = SnapFrame { viewport_fullscreen: Some(true), ..down(Pos2::new(10.0, 10.0)) };
        for _ in 0..3 { assert!(m.step(still_fs).is_empty(), "仍全屏不发原生移动"); assert!(m.is_waiting()); }
        let still_max = SnapFrame { viewport_maximized: Some(true), ..down(Pos2::new(10.0, 10.0)) };
        assert!(m.step(still_max).is_empty(), "仍最大化不切换");
        let normal = down(Pos2::new(10.0, 10.0));
        assert_eq!(m.step(normal), vec![SnapAction::NativeMove], "系统报告普通窗口后才 native move 一次");
        for _ in 0..10 { assert!(m.step(normal).is_empty(), "原生移动不重试"); }
        assert_eq!(m.phase, SnapPhase::Done);
        assert!(m.step(SnapFrame { pointer_down: false, ..normal }).is_empty()); assert!(m.is_idle());
    }
    #[test]
    fn timeout_fallback_still_emits_once_and_tracking_threshold_remains_pure_compat() {
        let o = Pos2::new(100.0, 18.0); let mut m = SnapDrag::default(); m.begin_tracking(o, DragKind::Maximized);
        for dx in [0.0, 2.0, 4.4] { assert!(m.step(SnapFrame { viewport_fullscreen: Some(false), ..down(Pos2::new(100.0 + dx, 18.0)) }).is_empty()); }
        assert_eq!(m.step(down(Pos2::new(106.0, 18.0))), vec![SnapAction::RestoreMaximized]);
        let still = SnapFrame { viewport_fullscreen: Some(false), viewport_maximized: Some(true), ..down(Pos2::new(106.0, 18.0)) };
        for _ in 0..RESTORE_TIMEOUT_FRAMES { assert!(m.step(still).is_empty()); }
        assert_eq!(m.step(still), vec![SnapAction::NativeMove]);
        assert!(m.step(still).is_empty());
    }
}