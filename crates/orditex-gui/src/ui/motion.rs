//! UI 动效 tokens 与统一策略（docs/43 A5 · 纸墨动效，克制 Productive）。
//!
//! 只动绘制层：颜色、透明度、≤6pt 的浮层落位；正文/行高/列宽/光标/选区永不经过这里。
//! 策略存 egui ctx 临时数据：生产入口 `refresh` 读配置 + Windows 系统开关；无头测试/截图默认 Off 直接终态。

use eframe::egui::{Color32, Context, Id};

/// 时长 tokens（秒）。
pub const INSTANT: f32 = 0.0;
pub const TICK: f32 = 0.090;
pub const QUICK: f32 = 0.120;
pub const BASE: f32 = 0.160;
pub const CALM: f32 = 0.220;

/// 最大浮层落位/位移幅度（逻辑 pt）。主面板/提示不超过 6；微浮层建议 3–4。
pub const SLIDE_PANEL: f32 = 6.0;
pub const SLIDE_POPOVER: f32 = 4.0;
pub const SLIDE_DIALOG: f32 = 3.0;
pub const SLIDE_TOAST: f32 = 6.0;

/// 有效策略：Gentle=轻柔动效；Off=直接最终可见态（含 Reduced/系统关/ORDITEX_NO_ANIM/截图/测试默认）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Off,
    Gentle,
}

#[derive(Clone, Copy)]
struct Cache { pref: crate::config::MotionPref, policy: Policy, next_query: f64 }

/// 把偏好与环境/系统状态解析成有效策略（纯函数，便于测试）。
/// `no_anim_env`=ORDITEX_NO_ANIM；`screenshot_env`=EFRAME_SCREENSHOT_TO；`system_enabled`=Windows SPI_GETCLIENTAREAANIMATION。
pub fn resolve(pref: crate::config::MotionPref, no_anim_env: bool, screenshot_env: bool, system_enabled: bool) -> Policy {
    use crate::config::MotionPref;
    if no_anim_env || screenshot_env {
        return Policy::Off;
    }
    match pref {
        MotionPref::Off => Policy::Off,
        MotionPref::Gentle => Policy::Gentle,
        MotionPref::System => if system_enabled { Policy::Gentle } else { Policy::Off },
    }
}

#[cfg(windows)]
fn system_animations_enabled() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(ui_action: u32, ui_param: u32, pv_param: *mut core::ffi::c_void, win_ini: u32) -> i32;
    }
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut enabled: i32 = 1;
    // 失败保守按开（true），不因为查询失败就悄悄关掉用户期待的轻柔动效。
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut enabled as *mut i32 as *mut core::ffi::c_void, 0) };
    ok == 0 || enabled != 0
}

#[cfg(not(windows))]
fn system_animations_enabled() -> bool { true }

/// 生产/显式刷新策略。System 偏好每秒最多查询一次系统开关；配置档位一改立即重算。
pub fn refresh(ctx: &Context, pref: crate::config::MotionPref) {
    let now = ctx.input(|i| i.time);
    if let Some(c) = ctx.data(|d| d.get_temp::<Cache>(Id::new("orditex_motion_policy"))) {
        if c.pref == pref && (pref != crate::config::MotionPref::System || now < c.next_query) {
            return;
        }
    }
    let no_anim = std::env::var_os("ORDITEX_NO_ANIM").is_some();
    let shot = std::env::var_os("EFRAME_SCREENSHOT_TO").is_some();
    let sys = if pref == crate::config::MotionPref::System { system_animations_enabled() } else { true };
    let policy = resolve(pref, no_anim, shot, sys);
    ctx.data_mut(|d| d.insert_temp(Id::new("orditex_motion_policy"), Cache { pref, policy, next_query: now + 1.0 }));
}

/// 无头测试显式切到指定策略（生产由 `refresh` 管理）。
pub fn install_policy(ctx: &Context, policy: Policy) {
    ctx.data_mut(|d| d.insert_temp(Id::new("orditex_motion_policy"), Cache { pref: crate::config::MotionPref::Gentle, policy, next_query: f64::INFINITY }));
}

/// 当前有效策略；未安装一律 Off（保护无头/单元测试不产生中间帧）。
pub fn policy(ctx: &Context) -> Policy {
    ctx.data(|d| d.get_temp::<Cache>(Id::new("orditex_motion_policy")).map(|c| c.policy).unwrap_or(Policy::Off))
}

pub fn enabled(ctx: &Context) -> bool { policy(ctx) == Policy::Gentle }

/// 按策略取有效动画时长（Off/Reduced→0）。
pub fn duration(ctx: &Context, secs: f32) -> f32 { if enabled(ctx) { secs } else { 0.0 } }

// ==================================================================== cubic-bezier 数学（纯函数）

/// 一维 cubic-bezier：P0=0，P1=(x1,y1)，P2=(x2,y2)，P3=1。对给定 x 用二分/牛顿求参数再取 y。
fn bezier_axis(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
}
fn bezier_axis_d(t: f32, p1: f32, p2: f32) -> f32 {
    let u = 1.0 - t;
    3.0 * u * u * p1 + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
}
fn cubic(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 { return 0.0; }
    if x >= 1.0 { return 1.0; }
    // 牛顿迭代 + 夹紧；控制点 x 单调时可靠，失败由二分兜底。
    let mut t = x;
    for _ in 0..8 {
        let err = bezier_axis(t, x1, x2) - x;
        if err.abs() < 1e-6 { break; }
        let d = bezier_axis_d(t, x1, x2);
        if d.abs() < 1e-6 { break; }
        t = (t - err / d).clamp(0.0, 1.0);
    }
    if (bezier_axis(t, x1, x2) - x).abs() > 1e-5 {
        let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
        for _ in 0..20 {
            t = (lo + hi) * 0.5;
            if bezier_axis(t, x1, x2) < x { lo = t; } else { hi = t; }
        }
    }
    bezier_axis(t, y1, y2)
}

/// 进入/停稳：cubic-bezier(0.2, 0, 0, 1)（M3 standard/emphasized）。
pub fn ease_out(x: f32) -> f32 { cubic(x, 0.2, 0.0, 0.0, 1.0) }
/// 退出/离开：cubic-bezier(0.3, 0, 1, 1)（M3 standard accelerate）。
pub fn ease_in(x: f32) -> f32 { cubic(x, 0.3, 0.0, 1.0, 1.0) }
/// 可逆移动：cubic-bezier(0.4, 0, 0.2, 1)（M3 legacy standard）。
pub fn ease_in_out(x: f32) -> f32 { cubic(x, 0.4, 0.0, 0.2, 1.0) }

/// 语义化曲线名（tokens）。
pub fn curve_out(x: f32) -> f32 { ease_out(x) }
pub fn curve_in(x: f32) -> f32 { ease_in(x) }
pub fn curve_carry(x: f32) -> f32 { ease_in_out(x) }

// ==================================================================== 统一进度 helper

/// 进入用 settle、退出用 leave 的可见度/透明度进度：target=true 从0→1；false 从1→0。
/// Off/Reduced 直接返终值；开启时用 egui 的时间插值并仅动画期间请求重绘；首次见到的 id 直接返回当前目标。
pub fn t(ctx: &Context, id: Id, target: bool, secs: f32) -> f32 {
    if !enabled(ctx) || secs <= 0.0 {
        return if target { 1.0 } else { 0.0 };
    }
    let raw = ctx.animate_value_with_time(id, if target { 1.0 } else { 0.0 }, secs);
    if target { ease_out(raw) } else { 1.0 - ease_in(1.0 - raw) }
}

#[derive(Clone, Copy, Debug)]
struct ScalarTween { from: f32, to: f32, start: f64, dur: f64 }

fn eval_scalar(tw: &ScalarTween, now: f64) -> f32 {
    if tw.dur <= 0.0 || now <= tw.start { return if tw.dur <= 0.0 { tw.to } else { tw.from }; }
    let p = ((now - tw.start) / tw.dur).clamp(0.0, 1.0) as f32;
    tw.from + (tw.to - tw.from) * p
}

/// 入场进度：第一次可见从 0→1（settle），隐藏后重置，下次重新入场会再播；Off/不可见直接终态/0。
/// 用独立的上下文标量 tween（egui 0.29 animate_value 首次调用会直接返回目标值，不能用来播首帧入场）。
pub fn enter(ctx: &Context, id: Id, visible: bool, secs: f32) -> f32 {
    if !visible { 
        let now = ctx.input(|i| i.time);
        ctx.data_mut(|d| d.insert_temp(id.with("orditex_enter"), ScalarTween { from: 0.0, to: 0.0, start: now, dur: 0.0 }));
        return 0.0;
    }
    if !enabled(ctx) { return 1.0; }
    let now = ctx.input(|i| i.time);
    let key = id.with("orditex_enter");
    let mut tw = ctx.data(|d| d.get_temp::<ScalarTween>(key)).unwrap_or(ScalarTween { from: 0.0, to: 0.0, start: now, dur: 0.0 });
    if tw.to < 1.0 {
        let cur = eval_scalar(&tw, now);
        tw = ScalarTween { from: cur, to: 1.0, start: now, dur: secs.max(0.001) as f64 };
    }
    let raw = eval_scalar(&tw, now).clamp(0.0, 1.0);
    let remain = tw.start + tw.dur - now;
    if remain > 0.0 { ctx.request_repaint_after(std::time::Duration::from_secs_f64(remain)); }
    ctx.data_mut(|d| d.insert_temp(key, tw));
    ease_out(raw)
}

/// 浮层关闭/销毁时清掉该 id 的入场 tween，下次打开从 0 重新播（不保留任何 ghost/交互层）。
pub fn reset_enter(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove::<ScalarTween>(id.with("orditex_enter"));
        d.remove::<ScalarTween>(id.with("orditex_slide").with("orditex_enter"));
    });
}

/// 从下/上落位的绘制偏移量：返回距离终点的剩余 pt（进入时从 distance 收敛到0）。
pub fn slide_in(ctx: &Context, id: Id, visible: bool, secs: f32, distance: f32) -> f32 {
    (1.0 - enter(ctx, id.with("orditex_slide"), visible, secs)) * distance
}

// ==================================================================== 颜色 tween

#[derive(Clone, Copy, Debug)]
struct ColorTween { from: Color32, to: Color32, start: f64, dur: f64 }

fn eval_color(tw: &ColorTween, now: f64) -> Color32 {
    if tw.dur <= 0.0 { return tw.to; }
    if now <= tw.start { return tw.from; }
    let p = ((now - tw.start) / tw.dur).clamp(0.0, 1.0) as f32;
    if p >= 1.0 { return tw.to; }
    mix_color(tw.from, tw.to, ease_out(p))
}

/// sRGB 各通道线性混合（含 alpha），纯函数。
pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    // egui Color32 内部是预乘 alpha；按预乘通道插值再做普通预乘构造，不会二次乘 alpha。
    Color32::from_rgba_premultiplied(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()), ch(a.a(), b.a()))
}

/// 把一个绘制颜色平滑过渡到 target（默认 tick 90ms），上下文缓存上一渲染颜色；Off 直接 target。
/// 返回要画的颜色，并仅在未到终值时请求下一帧重绘。焦点/错误等需即时的调用方用 `snap_color`。
pub fn color(ctx: &Context, id: Id, target: Color32, secs: f32) -> Color32 {
    let now = ctx.input(|i| i.time);
    let key = id.with("orditex_motion_color");
    let mut tw = ctx.data(|d| d.get_temp::<ColorTween>(key)).unwrap_or(ColorTween { from: target, to: target, start: now, dur: 0.0 });
    if tw.to != target {
        let cur = eval_color(&tw, now);
        tw = ColorTween { from: cur, to: target, start: now, dur: if enabled(ctx) { secs as f64 } else { 0.0 } };
    }
    let out = eval_color(&tw, now);
    if enabled(ctx) && tw.dur > 0.0 {
        let remain = tw.start + tw.dur - now;
        if remain > 0.0 { ctx.request_repaint_after(std::time::Duration::from_secs_f64(remain)); }
    }
    ctx.data_mut(|d| d.insert_temp(key, tw));
    out
}

/// 立即落到 target，并把该 id 的颜色记忆更新为 target（焦点/禁用/错误/主题重置用）。
pub fn snap_color(ctx: &Context, id: Id, target: Color32) -> Color32 {
    let now = ctx.input(|i| i.time);
    ctx.data_mut(|d| d.insert_temp(id.with("orditex_motion_color"), ColorTween { from: target, to: target, start: now, dur: 0.0 }));
    target
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MotionPref;

    #[test]
    fn tokens_are_ordered_and_within_restrained_budget() {
        assert_eq!(INSTANT, 0.0);
        assert!(INSTANT < TICK && TICK < QUICK && QUICK < BASE && BASE < CALM);
        assert_eq!((TICK, QUICK, BASE, CALM), (0.090, 0.120, 0.160, 0.220));
        assert!(CALM <= 0.25, "不用 300ms+ 的慢转场");
        assert!(SLIDE_POPOVER <= SLIDE_PANEL && SLIDE_DIALOG <= SLIDE_POPOVER && SLIDE_TOAST <= SLIDE_PANEL);
    }

    #[test]
    fn curves_hit_endpoints_are_monotonic_and_never_overshoot() {
        for (name, f) in [("out", ease_out as fn(f32) -> f32), ("in", ease_in), ("carry", ease_in_out)] {
            assert_eq!(f(0.0), 0.0, "{name}(0)");
            assert!((f(1.0) - 1.0).abs() < 1e-5, "{name}(1)");
            let mut prev = -1.0;
            for i in 0..=100 {
                let t = i as f32 / 100.0;
                let y = f(t);
                assert!((0.0..=1.0).contains(&y), "{name}({t}) overshoot {y}");
                assert!(y >= prev - 1e-5, "{name} not monotonic at {t}: {prev}→{y}");
                prev = y;
            }
            assert!(f(0.25) < 0.8, "{name} should ease not linear-jump");
        }
        // 进入比线性更快到终点；退出开始较缓；clamp 输入。
        assert!(ease_out(0.25) > 0.25);
        assert_eq!(ease_out(-3.0), 0.0);
        assert_eq!(ease_out(9.0), 1.0);
        assert!(ease_out(0.5) > ease_in_out(0.5) && ease_out(0.5) > ease_in(0.5));
    }

    #[test]
    fn policy_resolution_off_env_screenshot_system_and_gentle() {
        use MotionPref::*;
        // 用户关闭/系统关/环境变量/截图 → Off（即时终态）。
        assert_eq!(resolve(Off, false, false, true), Policy::Off);
        assert_eq!(resolve(System, false, false, false), Policy::Off);
        assert_eq!(resolve(Gentle, true, false, true), Policy::Off);
        assert_eq!(resolve(System, false, true, true), Policy::Off);
        // 跟随系统且系统开 / 显式轻柔 → Gentle；环境约束仍可强制关。
        assert_eq!(resolve(System, false, false, true), Policy::Gentle);
        assert_eq!(resolve(Gentle, false, false, false), Policy::Gentle);
        assert_eq!(resolve(Gentle, false, false, true), Policy::Gentle);
    }

    #[test]
    fn color_math_endpoints_alpha_and_midpoint() {
        let a = Color32::from_rgba_unmultiplied(0, 0, 0, 255);
        let b = Color32::from_rgba_unmultiplied(255, 100, 50, 255);
        assert_eq!(mix_color(a, b, 0.0), a);
        assert_eq!(mix_color(a, b, 1.0), b);
        let m = mix_color(a, b, 0.5);
        assert!((m.r() as i32 - 128).abs() <= 1 && (m.g() as i32 - 50).abs() <= 1 && (m.b() as i32 - 25).abs() <= 1 && m.a() == 255);
        assert_eq!(mix_color(a, b, -1.0), a);
        assert_eq!(mix_color(a, b, 2.0), b);
        // 淡入/淡出：同色从 alpha255→0，中点预乘通道约减半，alpha≈128；终点完全透明。
        let solid = Color32::from_rgba_unmultiplied(200, 100, 50, 255);
        let clear = Color32::from_rgba_unmultiplied(200, 100, 50, 0);
        let mid = mix_color(solid, clear, 0.5);
        assert!((mid.a() as i32 - 128).abs() <= 1 && (mid.r() as i32 - 100).abs() <= 1 && (mid.g() as i32 - 50).abs() <= 1);
        assert_eq!(mix_color(solid, clear, 1.0).a(), 0);
    }
}