//! 批 C：Snap / 最大化（及全屏恢复）拖动纯状态机。
use eframe::egui::{Pos2, ViewportCommand};
pub const DRAG_INTENT_PX: f32 = 4.5;
pub const RESTORE_TIMEOUT_FRAMES: u8 = 12;
pub const STARTDRAG_RETRIES: u8 = 2;
/// 首次发送后隔 1 帧再允许重试（相邻尝试相距 2 帧）。
pub const RETRY_INTERVAL_FRAMES: u8 = 1;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind { Fullscreen, Maximized }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapPhase {
    Idle,
    Tracking { origin: Pos2, kind: DragKind },
    Waiting { kind: DragKind, waited: u8 },
    Sent { retries_left: u8, cooldown: u8 },
}
#[derive(Clone, Copy, Debug)]
pub struct SnapFrame { pub pointer_down: bool, pub pointer_pos: Option<Pos2>, pub drag_started: bool, pub viewport_maximized: Option<bool> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapAction { RestoreMaximized, StartDrag }
#[derive(Clone, Copy, Debug)]
pub struct SnapDrag { pub phase: SnapPhase }
impl Default for SnapDrag { fn default() -> Self { Self { phase: SnapPhase::Idle } } }
impl SnapDrag {
    pub fn is_idle(&self) -> bool { matches!(self.phase, SnapPhase::Idle) }
    pub fn is_busy(&self) -> bool { !self.is_idle() }
    pub fn is_waiting(&self) -> bool { matches!(self.phase, SnapPhase::Waiting { .. }) }
    pub fn cancel(&mut self) { self.phase = SnapPhase::Idle; }
    /// 最大化窗口按下沿：只记 origin，不立即恢复。
    pub fn begin_tracking(&mut self, origin: Pos2, kind: DragKind) { if self.is_idle() { self.phase = SnapPhase::Tracking { origin, kind }; } }
    /// 全屏恢复命令已由调用方发出，进入等待真实视口。
    pub fn enter_waiting(&mut self, kind: DragKind) { self.phase = SnapPhase::Waiting { kind, waited: 0 }; }
    pub fn step(&mut self, f: SnapFrame) -> Vec<SnapAction> {
        match self.phase {
            SnapPhase::Idle => Vec::new(),
            SnapPhase::Tracking { origin, kind } => {
                if !f.pointer_down { self.phase = SnapPhase::Idle; return Vec::new(); }
                let moved = f.drag_started || f.pointer_pos.map(|p| p.distance(origin) > DRAG_INTENT_PX).unwrap_or(false);
                if moved { self.phase = SnapPhase::Waiting { kind, waited: 0 }; vec![SnapAction::RestoreMaximized] } else { Vec::new() }
            }
            SnapPhase::Waiting { kind, mut waited } => {
                if !f.pointer_down { self.phase = SnapPhase::Idle; return Vec::new(); }
                let restored = matches!(f.viewport_maximized, Some(false) | None);
                if restored || waited >= RESTORE_TIMEOUT_FRAMES {
                    self.phase = SnapPhase::Sent { retries_left: STARTDRAG_RETRIES, cooldown: RETRY_INTERVAL_FRAMES };
                    vec![SnapAction::StartDrag]
                } else { waited = waited.saturating_add(1); self.phase = SnapPhase::Waiting { kind, waited }; Vec::new() }
            }
            SnapPhase::Sent { mut retries_left, mut cooldown } => {
                if !f.pointer_down { self.phase = SnapPhase::Idle; return Vec::new(); }
                if cooldown > 0 { cooldown -= 1; self.phase = SnapPhase::Sent { retries_left, cooldown }; Vec::new() }
                else if retries_left > 0 { retries_left -= 1; self.phase = SnapPhase::Sent { retries_left, cooldown: RETRY_INTERVAL_FRAMES }; vec![SnapAction::StartDrag] }
                else { Vec::new() }
            }
        }
    }
}
pub fn actions_to_commands(actions: &[SnapAction]) -> Vec<ViewportCommand> {
    actions.iter().map(|a| match a { SnapAction::RestoreMaximized => ViewportCommand::Maximized(false), SnapAction::StartDrag => ViewportCommand::StartDrag }).collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn down(p: Pos2) -> SnapFrame { SnapFrame { pointer_down: true, pointer_pos: Some(p), drag_started: false, viewport_maximized: Some(false) } }
    #[test]
    fn threshold_then_restore_then_wait_viewport_then_send_and_retry_and_release() {
        let o = Pos2::new(100.0, 18.0);
        let mut m = SnapDrag::default();
        m.begin_tracking(o, DragKind::Maximized);
        for dx in [0.0, 1.0, 2.0, 3.0, 4.4] { assert!(m.step(down(Pos2::new(100.0 + dx, 18.0))).is_empty(), "dx={dx} 未过阈值不应动作"); assert!(matches!(m.phase, SnapPhase::Tracking { .. })); }
        let a = m.step(down(Pos2::new(106.0, 18.0)));
        assert_eq!(a, vec![SnapAction::RestoreMaximized]); assert_eq!(actions_to_commands(&a), vec![ViewportCommand::Maximized(false)]);
        assert!(matches!(m.phase, SnapPhase::Waiting { kind: DragKind::Maximized, .. }));
        let still = SnapFrame { viewport_maximized: Some(true), ..down(Pos2::new(106.0, 18.0)) };
        for w in 0..RESTORE_TIMEOUT_FRAMES { assert!(m.step(still).is_empty(), "仍最大化第{w}帧应等待"); assert_eq!(m.phase, SnapPhase::Waiting { kind: DragKind::Maximized, waited: w + 1 }); }
        assert_eq!(m.step(still), vec![SnapAction::StartDrag]);
        assert!(matches!(m.phase, SnapPhase::Sent { retries_left: 2, cooldown: 1 }));
        assert!(m.step(SnapFrame { pointer_down: false, pointer_pos: None, drag_started: false, viewport_maximized: Some(true) }).is_empty());
        assert!(m.is_idle());
        let mut m = SnapDrag::default(); m.begin_tracking(o, DragKind::Maximized);
        assert_eq!(m.step(down(Pos2::new(107.0, 18.0))), vec![SnapAction::RestoreMaximized]);
        let restored = SnapFrame { viewport_maximized: Some(false), ..down(Pos2::new(107.0, 18.0)) };
        assert_eq!(m.step(restored), vec![SnapAction::StartDrag], "viewport 报告 false 才发首次");
        let mut starts = 1;
        for _ in 0..8 { let acts = m.step(restored); if acts == vec![SnapAction::StartDrag] { starts += 1; if let SnapPhase::Sent { retries_left, .. } = m.phase { assert_eq!(retries_left, STARTDRAG_RETRIES + 1 - starts); } else { panic!("应为 Sent") } } else { assert!(acts.is_empty()); } }
        assert_eq!(starts, 3, "首次 + 2 次有限重试；不无限连发");
        assert!(m.step(restored).is_empty(), "重试用尽后仍按住不再发");
        assert!(m.is_busy(), "直到松键前仍抑制重复拖动/视图同步");
        assert!(m.step(SnapFrame { pointer_down: false, ..restored }).is_empty()); assert!(m.is_idle());
    }
    #[test]
    fn below_threshold_release_and_doubleclick_never_restore_or_drag() {
        let o = Pos2::new(50.0, 18.0); let mut m = SnapDrag::default(); m.begin_tracking(o, DragKind::Maximized);
        assert!(m.step(down(Pos2::new(52.0, 19.0))).is_empty());
        assert!(m.step(SnapFrame { pointer_down: false, pointer_pos: Some(Pos2::new(52.0, 19.0)), drag_started: false, viewport_maximized: Some(true) }).is_empty());
        assert!(m.is_idle(), "松键未拖动 → 不恢复，让双击逻辑正常切换最大化");
        let mut d = SnapDrag::default(); d.begin_tracking(o, DragKind::Maximized);
        let f = SnapFrame { pointer_down: true, pointer_pos: Some(o), drag_started: true, viewport_maximized: Some(true) };
        assert_eq!(d.step(f), vec![SnapAction::RestoreMaximized]);
        assert!(d.step(SnapFrame { pointer_down: false, ..f }).is_empty()); assert!(d.is_idle());
    }
}