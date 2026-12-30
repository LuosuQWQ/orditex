//! 全局配置：字号、会话恢复策略、自动保存间隔。
//!
//! 放 `%LOCALAPPDATA%\orditex\config.json`——**跟机器走，不跟工程走**。
//! 工程相关的（比如 manifest）在 `.orditex/`，两者别混。

use serde::{Deserialize, Deserializer, Serialize};
use std::path::PathBuf;

/// 自定义主题的四原色（`config.json` 里存 4 个 `#RRGGBB` 字符串）。
///
/// 只做数据搬运与 hex 解析；校验 / 自动修正由 `theme::set_custom` 负责。
/// 任何一个色串不合法，`to_spec()` 就返回 None（加载时静默回退到预设，不崩）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeCustom {
    #[serde(default)]
    pub paper: String,
    #[serde(default)]
    pub ink: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub alert: String,
}

impl ThemeCustom {
    /// 四原色 → 可存盘的 4 个 hex 串。
    pub fn from_spec(spec: crate::theme::ThemeSpec) -> Self {
        let [paper, ink, accent, alert] = spec.to_hex();
        Self { paper, ink, accent, alert }
    }

    /// 4 个 hex 串 → 四原色；任一非法返回 None。
    pub fn to_spec(&self) -> Option<crate::theme::ThemeSpec> {
        crate::theme::ThemeSpec::from_hex4(&self.paper, &self.ink, &self.accent, &self.alert)
    }

    pub fn is_valid(&self) -> bool {
        self.to_spec().is_some()
    }
}


/// 用户自存主题预设：稳定 id、用户命名、同一套四色（浅/深共用）。仅 UI/配置持有，不改 theme::PRESETS。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeUserPreset {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub colors: ThemeCustom,
}
impl ThemeUserPreset {
    pub fn spec(&self) -> Option<crate::theme::ThemeSpec> { self.colors.to_spec() }
}
pub const MAX_USER_THEME_PRESETS: usize = 32;
pub const MAX_THEME_PRESET_NAME_CHARS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeNameError { Empty, TooLong, Control, Duplicate, Limit }
impl ThemeNameError {
    pub fn message(self, zh: bool) -> String {
        match (self, zh) {
            (ThemeNameError::Empty, true) => "预设名称不能为空。".into(),
            (ThemeNameError::Empty, false) => "Preset name cannot be empty.".into(),
            (ThemeNameError::TooLong, true) => format!("预设名称最多 {MAX_THEME_PRESET_NAME_CHARS} 个字符。"),
            (ThemeNameError::TooLong, false) => format!("Preset name can be at most {MAX_THEME_PRESET_NAME_CHARS} characters."),
            (ThemeNameError::Control, true) => "预设名称不能包含控制字符。".into(),
            (ThemeNameError::Control, false) => "Preset name cannot contain control characters.".into(),
            (ThemeNameError::Duplicate, true) => "已有同名预设，请换一个名称。".into(),
            (ThemeNameError::Duplicate, false) => "A preset with that name already exists. Choose another name.".into(),
            (ThemeNameError::Limit, true) => format!("最多保存 {MAX_USER_THEME_PRESETS} 个自定义预设。"),
            (ThemeNameError::Limit, false) => format!("You can save up to {MAX_USER_THEME_PRESETS} custom presets."),
        }
    }
}
/// 校验新预设名称：trim、1–24字符、禁控制字符、与内置中英显示名及已有用户预设忽略大小写/首尾空白重名、上限32。
pub fn validate_user_preset_name(raw: &str, existing: &[ThemeUserPreset]) -> Result<String, ThemeNameError> {
    let name = raw.trim();
    if name.is_empty() { return Err(ThemeNameError::Empty); }
    if name.chars().any(|c| c.is_control()) { return Err(ThemeNameError::Control); }
    let norm = name.to_lowercase();
    if crate::theme::presets().iter().any(|p| p.name_zh.trim().to_lowercase() == norm || p.name_en.trim().to_lowercase() == norm) { return Err(ThemeNameError::Duplicate); }
    if existing.iter().any(|p| p.name.trim().to_lowercase() == norm) { return Err(ThemeNameError::Duplicate); }
    if name.chars().count() > MAX_THEME_PRESET_NAME_CHARS { return Err(ThemeNameError::TooLong); }
    if existing.len() >= MAX_USER_THEME_PRESETS { return Err(ThemeNameError::Limit); }
    Ok(name.to_string())
}
/// 下一个稳定唯一 id（user-1, user-2…），与已有/内置 id 不冲突；改名不换 id。
pub fn next_user_preset_id(existing: &[ThemeUserPreset]) -> String {
    for n in 1..=u32::MAX { let id = format!("user-{n}"); if !existing.iter().any(|p| p.id == id) && crate::theme::preset_by_id(&id).is_none() { return id; } }
    "user-fallback".into()
}

/// 去掉 UTF-8 BOM。
///
/// 用户拿记事本改配置、或者别的工具写文件，都会带 BOM；`serde_json` 见到 BOM 直接报
/// "expected value at line 1"，而我们的策略是**解析不了就用默认值**——
/// 于是整个配置（含主题）静默失效，用户只会觉得"设置没生效"。
/// 真机验收就撞到过：config.json 是 PowerShell 的 `Set-Content -Encoding UTF8` 写的，
/// 带 BOM，切深色怎么都不生效。
pub fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes)
}

/// 会话恢复三态（调研结论：`off` 必须真的一个字节都不写）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotExit {
    Off,
    OnExit,
    OnExitAndWindowClose,
}

impl Default for HotExit {
    fn default() -> Self {
        HotExit::OnExit
    }
}

/// UI 动效偏好（motion 落地）：旧配置缺字段时默认跟随系统；关闭/系统减少动画即时终态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPref {
    /// 跟随系统「显示动画」：系统关闭时即时终态，否则轻柔动效。
    System,
    /// 始终轻柔动效（仍受 ORDITEX_NO_ANIM / 截图模式强制终态约束）。
    Gentle,
    /// 关闭：全部即时终态，状态色/焦点仍保留。
    Off,
}

impl Default for MotionPref {
    fn default() -> Self { MotionPref::System }
}

/// 启动时先看到什么：欢迎页（极简双入口）/ 默认文件模式（直接空白未命名文档）/ 默认工程模式（最近工程，否则新建工程对话框）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupMode {
    Welcome,
    File,
    Project,
    /// 手改坏了的未知值：不崩，读回时按旧 show_welcome 规则回退。
    #[serde(other)]
    Unknown,
}

/// Typora 1.14 默认 GitHub 主题的最低侧留白（`#write { padding-left/right: 30px }`）。
pub const TYPORA_MIN_SIDE_X: f32 = 30.0;
/// 被动挤压时单边最低保留边距（水平 30pt，垂直 20pt；用户明确设为 0 的边不强行抬高）。
pub const MARGIN_FLOOR_X: f32 = 30.0;
pub const MARGIN_FLOOR_Y: f32 = 20.0;
/// 自动上边距（`auto_top = true`）：按编辑区宽度响应式取值——窄窗 0pt、宽窗 35pt；
/// 分界宽窗阈值 1200pt（编辑区宽度，不是外框）：默认 720 小窗（约 692pt）与日常非最大化恢复窗
/// （如内宽 1044pt，编辑区约 1044pt）落窄档 top=0；1280 窗（约 1252pt）、更宽窗与最大化/全屏落宽档 top=35。
pub const AUTO_TOP_NARROW: f32 = 0.0;
pub const AUTO_TOP_WIDE: f32 = 35.0;
pub const AUTO_TOP_WIDE_MIN_PANE_W: f32 = 1200.0;

/// 一对边距的被动适配：先保留各自设定大小，仅当总和超出 `max_sum`（或单边超 `max_each`）时向内挤压。
/// 挤压采用「地板 + 超出部分等比水位分配」：两边都向内让位（绝不左先吃满右被挤死）、保留地板 `min(orig, f)`、
/// 且输出严格满足幂等（再次传入自身结果返回完全相同的值）。
fn fit_pair(a: f32, b: f32, max_each: f32, max_sum: f32, floor_pref: f32) -> (f32, f32) {
    let max_sum = max_sum.max(0.0);
    let max_each = max_each.max(0.0).min(max_sum);
    if max_sum <= 0.0 { return (0.0, 0.0); }
    let a = a.clamp(0.0, max_each);
    let b = b.clamp(0.0, max_each);
    if a + b <= max_sum + 1e-4 { return (a, b); }
    let f = floor_pref.min(max_sum * 0.25).max(0.0);
    let fa = f.min(a);
    let fb = f.min(b);
    let r = (max_sum - fa - fb).max(0.0);
    let ex_a = (a - fa).max(0.0);
    let ex_b = (b - fb).max(0.0);
    let ex_sum = ex_a + ex_b;
    if ex_sum <= 1e-6 { return (fa, fb); }
    let a2 = (fa + ex_a * (r / ex_sum)).clamp(fa, a);
    let b2 = (max_sum - a2).max(0.0);
    (a2, b2)
}

/// 正文四边页边距（逻辑点 pt，不随字号 zoom 缩放）。全局排版偏好，放 `config.json` 跟机器走。
///
/// 默认参数按 Typora（默认 GitHub 主题）：
/// - 水平为自动居中（`auto_x = true`，对应 CSS `margin: 0 auto`）：正文目标内容宽按 Typora 断点取
///   800 / 964 / 1140 pt（`max-width` 860 / 1024 / 1200 减去左右各 30px 内边距），左右留白对称且不小于 30pt。
/// - 上边距默认响应式（`auto_top = true`）：窄窗（编辑区宽 < 1200pt，如默认 720 小窗或 1044pt 宽的日常窗）默认 `0pt`，
///   大窗（编辑区宽 ≥ 1200pt，如 1280 宽窗/最大化/全屏）默认 `35pt`；`top` 字段存的是固定模式值或 `35` 的默认基线。
/// - 下边距固定留白 `bottom = 100`（Typora `padding-bottom:100px`）。
///
/// 用户拖动左右手柄或调整左右 px 滑条会把 `auto_x` 切为 `false`（固定 px 边距，手拉多少就是多少）；
/// 手动拖上边距或调整上边距滑条会把 `auto_top` 切为 `false`（固定 px 上边距，手拉多少就是多少）；
/// 手动设定的值在空间够时原样保留，只在窗口空间不足以保住正文版心最小大小时向内挤压。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PageMargins {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    /// 水平自动居中（`margin: 0 auto`）。字段缺省为 `false`（旧版显式存过四边数值的 config 保留其固定值）；
    /// `PageMargins::default()` 显式给出 `true`（全新配置默认 Typora 自动居中）。
    pub auto_x: bool,
    /// 上边距自动响应宽度（窄窗 `AUTO_TOP_NARROW`、宽窗 `AUTO_TOP_WIDE`）。
    /// 手调上边距（拖轮廓/上滑条）后为 `false`，固定使用 `top`；点「默认」/重置恢复 `true`。
    pub auto_top: bool,
}
impl Default for PageMargins {
    fn default() -> Self { Self { left: 30.0, right: 30.0, top: AUTO_TOP_WIDE, bottom: 100.0, auto_x: true, auto_top: true } }
}

/// 手写反序列化（`auto_top` 是后加字段，需要区分「缺省」与显式 `false`）：
/// - 全新/缺 `page_margins`：由 `Config` 的 `#[serde(default)]` 落到 `PageMargins::default()`（`auto_top = true`）。
/// - 旧版没有 `auto_top` 的 config：
///   - 显式四边数值的旧手调配置（`auto_x = false`，例如 50/50/0/32）→ `auto_top = false`，原样保留用户手调 top；
///   - v0.2.2 自动居中配置（`auto_x = true`）且 `top` 仍是旧默认 `44`（或新默认 `35`）→ `auto_top = true`，
///     让从没手调过上边距的旧配置直接获得新的「小窗 0 / 大窗 35」默认；
///   - `auto_x = true` 但 `top` 是用户手拖过的其它值（如 80）→ `auto_top = false`，保留用户手调 top。
impl<'de> Deserialize<'de> for PageMargins {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default)]
        struct Raw {
            left: f32,
            right: f32,
            top: f32,
            bottom: f32,
            // 字段级 default：缺 auto_x 的旧四边显式配置必须落 false（不能用 PageMargins 的新默认 true）。
            #[serde(default)]
            auto_x: bool,
            auto_top: Option<bool>,
        }
        impl Default for Raw {
            fn default() -> Self {
                let d = PageMargins::default();
                Self { left: d.left, right: d.right, top: d.top, bottom: d.bottom, auto_x: d.auto_x, auto_top: None }
            }
        }
        let r = Raw::deserialize(d)?;
        let legacy_auto_top = r.auto_x
            && ((r.top - 44.0).abs() < 1e-3 || (r.top - AUTO_TOP_WIDE).abs() < 1e-3);
        Ok(Self {
            left: r.left,
            right: r.right,
            top: r.top,
            bottom: r.bottom,
            auto_x: r.auto_x,
            auto_top: r.auto_top.unwrap_or(legacy_auto_top),
        })
    }
}
impl PageMargins {
    /// 响应式默认上边距：编辑区宽 `< 1200pt`（小窗）为 `0pt`，`>= 1200pt`（大窗）为 `35pt`。
    pub fn auto_top_for_pane(pane_w: f32) -> f32 {
        if pane_w >= AUTO_TOP_WIDE_MIN_PANE_W { AUTO_TOP_WIDE } else { AUTO_TOP_NARROW }
    }

    /// Typora 默认 GitHub 主题在当前宽度下对应的正文目标内容宽（`max-width` 断点换算成去掉 2×30 内边距后的内容宽）。
    pub fn typora_target_text_width(width: f32) -> f32 {
        if width >= 1800.0 { 1140.0 } else if width >= 1400.0 { 964.0 } else { 800.0 }
    }

    /// 配置读入清洗：非有限数回对应默认值，其余夹在 0..=1200（防手改坏配置塞入极端大数；实际显示另按窗格尺寸约束）；保留 `auto_x` / `auto_top` 开关。
    pub fn sanitized_values(&self) -> Self {
        let d = Self::default();
        let clean = |v: f32, dv: f32| if v.is_finite() { v.clamp(0.0, 1200.0) } else { dv };
        Self {
            left: clean(self.left, d.left),
            right: clean(self.right, d.right),
            top: clean(self.top, d.top),
            bottom: clean(self.bottom, d.bottom),
            auto_x: self.auto_x,
            auto_top: self.auto_top,
        }
    }

    /// 硬安全边界（版心绝对下限：宽 160pt、高 120pt，窄窗退一半；单边 ≤ pane 的 42%）。
    /// 返回 `(max_each_x, max_each_y, max_sum_x, max_sum_y)`。
    pub fn hard_limits(pane_w: f32, pane_h: f32) -> (f32, f32, f32, f32) {
        let (pw, ph) = (pane_w.max(0.0), pane_h.max(0.0));
        let max_sum_x = (pw - (160.0_f32).min(pw * 0.5)).max(0.0);
        let max_each_x = (pw * 0.42).min(max_sum_x);
        let max_sum_y = (ph - (120.0_f32).min(ph * 0.5)).max(0.0);
        let max_each_y = (ph * 0.42).min(max_sum_y);
        (max_each_x, max_each_y, max_sum_x, max_sum_y)
    }

    /// 几何硬夹紧（只保证版心非退化与四边非负；不做舒适度挤压，因此用户拖好或首选项改好的值在松手后 1:1 保持、不弹回）。
    pub fn clamped_hard_for_pane(&self, pane_w: f32, pane_h: f32) -> Self {
        let v = self.sanitized_values();
        let (max_each_x, max_each_y, max_sum_x, max_sum_y) = Self::hard_limits(pane_w, pane_h);
        let mut l = v.left.min(max_each_x);
        let mut r = v.right.min(max_each_x);
        if l + r > max_sum_x + 1e-4 && l + r > 0.0 {
            let k = max_sum_x / (l + r);
            l *= k;
            r = (max_sum_x - l).max(0.0);
        }
        let mut t = v.top.min(max_each_y);
        let mut b = v.bottom.min(max_each_y);
        if t + b > max_sum_y + 1e-4 && t + b > 0.0 {
            let k = max_sum_y / (t + b);
            t *= k;
            b = (max_sum_y - t).max(0.0);
        }
        Self { left: l, right: r, top: t, bottom: b, auto_x: v.auto_x, auto_top: v.auto_top }
    }

    /// 被动按窗格尺寸适配（Typora 式「保正文版心大小、空间不足才向内挤压边距、保留最低边距」）：
    /// - `auto_x = true`：左右对称自动居中，正文目标宽按 Typora 断点（800/964/1140pt），左右留白最低 30pt。
    /// - `auto_x = false`：保留固定设定边距；当设定边距会把正文宽压到舒适下限 `min(420pt, 0.6*pane_w)`（或正文高 `min(280pt, 0.5*pane_h)`）以下时，
    ///   才把边距向内挤压（左右对称水位压缩、最低保留左右各 30pt / 上下各 20pt，用户自己设成 0 的边保持 0）。
    /// - `auto_top = true`：上边距取响应式默认——编辑区宽 `pw < 1200pt` 为 `0pt`，`pw >= 1200pt` 为 `35pt`，
    ///   再与下边距一起按高度做被动挤压；`auto_top = false`：上边距固定用 `v.top`。
    /// 纯函数、幂等；不会比传入值更大（只会向内缩小或不变）。
    pub fn fitted_for_pane(&self, pane_w: f32, pane_h: f32) -> Self {
        let v = self.sanitized_values();
        let (pw, ph) = (pane_w.max(0.0), pane_h.max(0.0));

        let min_body_h = 280.0_f32.min(ph * 0.5);
        let max_sum_y = (ph - min_body_h).max(0.0);
        let max_each_y = (ph * 0.42).min(max_sum_y);
        let top_want = if v.auto_top { Self::auto_top_for_pane(pw) } else { v.top };
        let (top, bottom) = fit_pair(top_want, v.bottom, max_each_y, max_sum_y, MARGIN_FLOOR_Y);

        let (left, right) = if v.auto_x {
            let target_w = Self::typora_target_text_width(pw);
            let raw = TYPORA_MIN_SIDE_X.max((pw - target_w) * 0.5);
            let (hx, _, hsx, _) = Self::hard_limits(pw, ph);
            let m = raw.min(hx).min((hsx * 0.5).max(0.0)).max(0.0);
            (m, m)
        } else {
            let min_body_w = 420.0_f32.min(pw * 0.6);
            let max_sum_x = (pw - min_body_w).max(0.0);
            let max_each_x = (pw * 0.42).min(max_sum_x);
            fit_pair(v.left, v.right, max_each_x, max_sum_x, MARGIN_FLOOR_X)
        };

        Self { left, right, top, bottom, auto_x: v.auto_x, auto_top: v.auto_top }
    }

    /// 兼容入口：等同 `fitted_for_pane`（被动按窗格尺寸适配）。
    pub fn clamped_for_pane(&self, pane_w: f32, pane_h: f32) -> Self {
        self.fitted_for_pane(pane_w, pane_h)
    }

    /// 四边数值是否一致（忽略 `auto_x` / `auto_top` 标志；用于区分「单击未移动」与「真正拖动修改了数值」）。
    pub fn pos_eq(&self, other: &Self) -> bool {
        (self.left - other.left).abs() < 1e-3
            && (self.right - other.right).abs() < 1e-3
            && (self.top - other.top).abs() < 1e-3
            && (self.bottom - other.bottom).abs() < 1e-3
    }
}

/// 工作区呈现开关（按文件模式 / 工程模式各存一份）。全局外观（主题/语言/字号）不在其中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewPrefs {
    pub toolbar_open: bool,
    pub line_numbers: bool,
    /// 「视图 → 页边轮廓」开关：默认关，随文件/工程模式各自记忆。
    pub margin_guides: bool,
    /// "hidden" / "all" / "cursor"（空=默认仅当前行）。
    pub render_mode: String,
    pub typewriter: bool,
    pub spell_on: bool,
}
impl Default for ViewPrefs {
    fn default() -> Self { Self { toolbar_open: true, line_numbers: true, margin_guides: false, render_mode: String::new(), typewriter: false, spell_on: true } }
}
impl ViewPrefs {
    pub fn normalized_render(&self) -> &'static str { match self.render_mode.as_str() { "hidden" => "hidden", "all" => "all", _ => "cursor" } }
    pub fn normalized(mut self) -> Self { self.render_mode = self.normalized_render().to_string(); self }
    pub fn from_legacy(c: &Config) -> Self {
        let mut v = Self::default();
        v.render_mode = c.render_mode.clone(); v.typewriter = c.typewriter; v.normalized()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 正文字号缩放（0.8–2.0）
    pub zoom: f32,
    /// 正文四边页边距（pt）。
    #[serde(default)]
    pub page_margins: PageMargins,
    pub hot_exit: HotExit,
    /// 自动保存间隔（秒），0 = 关
    pub autosave_secs: u32,
    /// 工程时间轴：只记录工程内文档，独立文件模式不参与。
    pub timeline_enabled: bool,
    pub timeline_max_mb: u32,
    pub timeline_keep_days: u32,
    pub timeline_keep_recent: u32,
    /// 距上一个大版本（含手动快照）多少分钟后，下一次自动保存升级为自动大版本。
    pub timeline_major_minutes: u32,
    /// 正文基础字重（CSS 式数值 400 常规 … 900 最粗，可连续调节）。独立于 Markdown `**粗体**`。
    /// 基础字重：渲染时吸附到当前字体族真实存在的字重档位（OS/2 usWeightClass），不做合成/位图膨胀。
    pub font_weight: u16,
    /// 正文行距倍率：行高 = 字体行高 × 该系数。默认 1.66，与旧版一致。
    pub line_spacing: f32,
    /// 中文字距（逻辑点，随缩放等比）。只作用于汉字/全角标点，不扩散到英文单词。
    #[serde(alias = "letter_spacing")]
    pub cjk_letter_spacing: f32,
    /// 英文（拉丁）字距：只作用于英文单词内部的字母之间，不改变中文。
    pub latin_letter_spacing: f32,
    /// 英文词距：在英文单词之间的空格上额外增加的宽度（逻辑点，随缩放等比）。中文没有词距概念，不受影响。
    pub latin_word_spacing: f32,
    /// 界面语言：`zh` / `en`，空/认不出 = 中文（默认档，和旧行为一致）
    pub lang: String,
    /// 界面主题：`light` / `dark`，空 = 纸白（默认）。只管明暗档，不管四原色。
    pub theme: String,
    /// 主题预设 id（docs/43 §5）：`xuanzhi-lanhei` / `yedu-dengxia` / `qingci` /
    /// `niupi-qianbi` / `baizhi-heimo` / `yuanzhi-zheshi`。空 = 默认「宣纸·蓝黑」。
    /// 只管四原色；明暗仍由上面的 `theme` 决定。
    pub theme_preset: String,
    /// 自定义主题四原色；Some 时优先于 `theme_preset`（预设与自定义二选一）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_custom: Option<ThemeCustom>,
    /// 用户保存的主题预设（创建顺序）。旧配置缺字段 = 空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme_user_presets: Vec<ThemeUserPreset>,
    /// 被用户删除/隐藏的内置预设 id（只隐藏，不改 theme::PRESETS；可恢复）。默认空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme_hidden_presets: Vec<String>,
    /// 当前活动选择是某个用户预设时的稳定 id；None = 内置或未保存的自定义色。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_active_user: Option<String>,
    /// 中文字体文件（绝对路径）。空 = 自动挑系统里最好看的那个。
    pub font_cjk: String,
    /// 拉丁/英文字体文件（绝对路径）。空 = 自动。
    pub font_latin: String,
    /// 旧版开关（保留兼容）：true=欢迎页，false=文件模式。新配置以 startup_mode 为准；旧配置缺该字段时由它推导。
    pub show_welcome: bool,
    /// 启动行为：`welcome` / `file` / `project`。None = 旧配置，按 show_welcome 推导。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_mode: Option<StartupMode>,
    /// 输入法候选窗的垂直偏移（像素，正数 = 往上）。
    /// `-999` = 自动（按输入法/DPI 推算）；用户可以在首选项里拖。
    pub ime_pad: i32,
    /// 打字机模式：光标行垂直居中（F-01，2026-12-15）。
    pub typewriter: bool,
    /// 专注模式：非当前段落降明度（F-02，2026-12-15）。
    pub focus_mode: bool,
    /// 显示档位：`hidden` / `all` / `cursor`（空 = 默认「仅当前行」）。
    ///
    /// 为什么要存：用户切到「隐藏标记」之后，下次启动又回到全显示，等于白切。
    pub render_mode: String,
    /// 文件模式（欢迎/文件/单开文档）独立视图偏好；None=旧配置，用 render_mode/typewriter 旧值迁移。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_file: Option<ViewPrefs>,
    /// 工程模式独立视图偏好；None=旧配置迁移；写回后以此为准，旧 render_mode/typewriter 仅镜像当前组。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_project: Option<ViewPrefs>,
    /// 动效偏好：`system`（默认，跟随 Windows 显示动画）/ `gentle`（始终轻柔）/ `off`（关闭即时）。旧配置缺省=跟随系统。
    pub motion: MotionPref,
    /// 欢迎页显示「最近工程」卡片（默认开；旧配置缺省开）。
    pub show_recent_projects: bool,
    /// 欢迎页显示「最近文件」卡片（默认开；旧配置缺省开）。
    pub show_recent_files: bool,
    /// 上次成功新建工程所用父目录；下次打开新建对话框优先作为默认位置，缺失/失效回退 Documents。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_new_project_parent: Option<String>,
    /// 文件模式（欢迎页/单开文档）的主窗口几何 [外框x, 外框y, 内宽, 内高]，所有文件共用一份。
    /// 仅在「保存会话和窗口布局」开启时写入与恢复；与工程各自的 workspace.json 互不影响。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_window_geom: Option<[f32; 4]>,
    /// 文件模式上次关闭时主窗口是否最大化。
    #[serde(default)]
    pub file_window_maximized: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            page_margins: PageMargins::default(),
            hot_exit: HotExit::OnExit,
            autosave_secs: 0,
            timeline_enabled: true,
            timeline_max_mb: 256,
            timeline_keep_days: 30,
            timeline_keep_recent: 24,
            timeline_major_minutes: 5,
            font_weight: 400,
            line_spacing: 1.66,
            cjk_letter_spacing: 0.0,
            latin_letter_spacing: 0.0,
            latin_word_spacing: 0.0,
            lang: String::new(),
            theme: String::new(),
            theme_preset: String::new(),
            theme_custom: None,
            theme_user_presets: Vec::new(),
            theme_hidden_presets: Vec::new(),
            theme_active_user: None,
            font_cjk: String::new(),
            font_latin: String::new(),
            show_welcome: true,
            startup_mode: Some(StartupMode::Welcome),
            ime_pad: -999,
            typewriter: false,
            focus_mode: false,
            render_mode: String::new(),
            view_file: None,
            view_project: None,
            motion: MotionPref::System,
            show_recent_projects: true,
            show_recent_files: true,
            last_new_project_parent: None,
            file_window_geom: None,
            file_window_maximized: false,
        }
    }
}

/// 应用数据目录 `<LOCALAPPDATA>\orditex`，带兜底。
///
/// 为什么需要兜底：`LOCALAPPDATA` 不是每个进程环境里都有（服务、精简 shell、
/// 从某些自动化工具里拉起来的进程都可能没有）。拿不到时退回
/// `%USERPROFILE%\AppData\Local`，再不行就当它不存在。
///
/// 这个 bug 是真撞出来的：测试脚本里 `LOCALAPPDATA` 为空 → 配置文件、GUI 状态文件
/// 全都不落盘，看起来像"配置不生效"。
pub fn appdata_dir() -> Option<PathBuf> {
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(base).join("orditex"));
    }
    let profile = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(profile).join("AppData").join("Local").join("orditex"))
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        Some(appdata_dir()?.join("config.json"))
    }

    /// 读配置。读不到 / 坏文件都退回默认值——配置坏了不能让程序起不来。
    pub fn load() -> Self {
        let Some(p) = Self::path() else { return Self::default() };
        let Ok(bytes) = std::fs::read(&p) else { return Self::default() };
        serde_json::from_slice(strip_bom(&bytes)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(p) = Self::path() else { return Ok(()) };
        if let Some(dir) = p.parent() {
            // 带上路径：只抛 "拒绝访问。(os error 5)" 的话，用户/我们根本不知道是哪个目录
            // （真机验收撞到过：%LOCALAPPDATA%\orditex 建不出来，提示里一个路径都没有）
            std::fs::create_dir_all(dir).map_err(|e| {
                std::io::Error::new(e.kind(), format!("{}: {e}", dir.display()))
            })?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // 原子写：`std::fs::write` 直写的话，断电/崩溃会留下半截 JSON，
        // 下次 load 解析失败 → 主题/字号/字体/自动保存**全部静默回默认**（静态审读 ST-11）。
        orditex_store::write_atomic(&p, &bytes).map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, e.to_string())
        })
    }

    /// 生效的启动行为（兼容旧配置：没有 startup_mode 时由 show_welcome 推导）。
    pub fn startup(&self) -> StartupMode {
        match self.startup_mode {
            Some(StartupMode::Welcome) | Some(StartupMode::File) | Some(StartupMode::Project) => self.startup_mode.unwrap(),
            _ => if self.show_welcome { StartupMode::Welcome } else { StartupMode::File },
        }
    }

    /// 首选项切换启动行为时同时写新字段与旧 show_welcome（旧版本/旧测试读它仍一致）。
    pub fn set_startup(&mut self, mode: StartupMode) {
        let mode = match mode { StartupMode::Unknown => StartupMode::Welcome, m => m };
        self.startup_mode = Some(mode);
        self.show_welcome = mode == StartupMode::Welcome;
    }

    /// 配置里的主题字符串 → 主题档位。认不出的值一律回纸白，
    /// 不因为配置文件被手改坏就把界面搞成没见过的东西。
    pub fn theme_mode(&self) -> crate::theme::Mode {
        crate::theme::Mode::parse(&self.theme).unwrap_or(crate::theme::Mode::Light)
    }

    /// 夹到合法范围（手改坏了文件也不至于把界面搞崩）
    /// 当前模式取有效视图偏好：已有该组持久字段优先；旧配置缺失时用旧 render_mode/typewriter 作种子（两模式继承旧值）。
    pub fn effective_view_prefs(&self, project_mode: bool) -> ViewPrefs {
        let stored = if project_mode { self.view_project.as_ref() } else { self.view_file.as_ref() };
        if let Some(v) = stored { return v.clone().normalized(); }
        // 只有旧配置（两组都缺）才用旧 render_mode/typewriter 迁移；一组已存另一组缺失时用合理默认，绝不拿镜像串组。
        if self.view_file.is_none() && self.view_project.is_none() { Self::from_legacy(self) } else { ViewPrefs::default() }
    }
    /// 写入当前组的视图偏好，并镜像旧字段供旧版本读取；另一组保持原样。
    pub fn store_view_prefs(&mut self, project_mode: bool, mut prefs: ViewPrefs) {
        prefs = prefs.normalized();
        // 首次只写一组时，先把另一组从旧迁移种子固定下来，防旧镜像随后被当前组覆盖导致串值。
        if self.view_file.is_none() && self.view_project.is_none() {
            let seed = Self::from_legacy(self); self.view_file = Some(seed.clone()); self.view_project = Some(seed);
        } else {
            let seed = Self::from_legacy(self);
            if self.view_file.is_none() { self.view_file = Some(seed.clone()); }
            if self.view_project.is_none() { self.view_project = Some(seed); }
        }
        self.render_mode = prefs.render_mode.clone();
        self.typewriter = prefs.typewriter;
        if project_mode { self.view_project = Some(prefs); } else { self.view_file = Some(prefs); }
    }
    fn from_legacy(c: &Config) -> ViewPrefs {
        let mut v = ViewPrefs::default(); v.render_mode = c.render_mode.clone(); v.typewriter = c.typewriter; v.normalized()
    }

    // ---- 分块 / 分页恢复默认：每个方法只碰自己那一组参数，不牵连别的页面。----

    /// 外观页整页：主题明暗、预设选择、自定义四色、隐藏的内置预设。用户另存的预设属于数据，不删除。
    pub fn reset_appearance_page(&mut self) {
        let d = Self::default();
        self.theme = d.theme;
        self.theme_preset = d.theme_preset;
        self.theme_custom = d.theme_custom;
        self.theme_active_user = d.theme_active_user;
        self.theme_hidden_presets = d.theme_hidden_presets;
    }

    /// 字体块：中英两个角色都交回「自动」挑选，各自存的文件路径清空。
    pub fn reset_font_family_block(&mut self) {
        self.font_cjk.clear();
        self.font_latin.clear();
    }

    /// 正文排版块：字号、字重、行距、中文字距、英文字距、英文词距。
    pub fn reset_typography_block(&mut self) {
        let d = Self::default();
        self.zoom = d.zoom;
        self.font_weight = d.font_weight;
        self.line_spacing = d.line_spacing;
        self.cjk_letter_spacing = d.cjk_letter_spacing;
        self.latin_letter_spacing = d.latin_letter_spacing;
        self.latin_word_spacing = d.latin_word_spacing;
    }

    /// 字体与字号整页（含页边距卡）。
    pub fn reset_fonts_page(&mut self) {
        self.reset_font_family_block();
        self.reset_typography_block();
        self.page_margins = PageMargins::default();
    }

    /// 界面语言块。
    pub fn reset_language_block(&mut self) {
        self.lang = Self::default().lang;
    }

    /// 启动与欢迎页块：启动落点 + 欢迎页两张最近卡片。
    pub fn reset_startup_block(&mut self) {
        let d = Self::default();
        self.show_welcome = d.show_welcome;
        self.startup_mode = d.startup_mode;
        self.show_recent_projects = d.show_recent_projects;
        self.show_recent_files = d.show_recent_files;
    }

    /// 界面动效块。
    pub fn reset_motion_block(&mut self) {
        self.motion = Self::default().motion;
    }

    /// 语言与启动整页。
    pub fn reset_language_page(&mut self) {
        self.reset_language_block();
        self.reset_startup_block();
        self.reset_motion_block();
    }

    /// 会话与自动保存块。
    pub fn reset_session_block(&mut self) {
        let d = Self::default();
        self.hot_exit = d.hot_exit;
        self.autosave_secs = d.autosave_secs;
    }

    /// 快照时间轴块：开关、自动大版本间隔与清理策略。
    pub fn reset_timeline_block(&mut self) {
        let d = Self::default();
        self.timeline_enabled = d.timeline_enabled;
        self.timeline_max_mb = d.timeline_max_mb;
        self.timeline_keep_days = d.timeline_keep_days;
        self.timeline_keep_recent = d.timeline_keep_recent;
        self.timeline_major_minutes = d.timeline_major_minutes;
    }

    /// 保存与恢复整页。
    pub fn reset_save_page(&mut self) {
        self.reset_session_block();
        self.reset_timeline_block();
    }

    pub fn sanitize(&mut self) {
        if let Some(v) = self.view_file.take() { self.view_file = Some(v.normalized()); }
        if let Some(v) = self.view_project.take() { self.view_project = Some(v.normalized()); }
        if !(-200..=200).contains(&self.ime_pad) {
            self.ime_pad = -999;
        }
        if crate::theme::Mode::parse(&self.theme).is_none() {
            self.theme.clear();
        }
        // 预设 id：认不出就清空（= 默认蓝黑），不因为手改坏配置就换到没见过的主题
        let pid = self.theme_preset.trim().to_string();
        let pid_is_user = self.theme_user_presets.iter().any(|u| u.id == pid && u.spec().is_some());
        if pid.is_empty() || (crate::theme::preset_by_id(&pid).is_none() && !pid_is_user) {
            self.theme_preset.clear();
        } else {
            self.theme_preset = pid;
        }
        // 自定义四色：任一个 hex 非法就整组丢掉，回退到预设
        if self.theme_custom.as_ref().map(|c| !c.is_valid()).unwrap_or(false) {
            self.theme_custom = None;
        }
        // 用户预设：丢非法/重复 id/重复名/坏色，截断到32；不因手改坏配置崩溃。
        let mut seen_ids = std::collections::HashSet::new();
        let mut seen_names = std::collections::HashSet::new();
        let mut keep = Vec::new();
        for mut u in std::mem::take(&mut self.theme_user_presets) {
            u.id = u.id.trim().to_string(); u.name = u.name.trim().to_string();
            let norm = u.name.to_lowercase();
            if u.id.is_empty() || u.id == "custom" || crate::theme::preset_by_id(&u.id).is_some() { continue; }
            if !keep.is_empty() && keep.len() >= MAX_USER_THEME_PRESETS { break; }
            if validate_user_preset_name(&u.name, &[]).is_err() || u.colors.to_spec().is_none() { continue; }
            if seen_ids.contains(&u.id) || seen_names.contains(&norm) { continue; }
            seen_ids.insert(u.id.clone()); seen_names.insert(norm); keep.push(u);
        }
        self.theme_user_presets = keep;
        let mut hk = Vec::new();
        for id in std::mem::take(&mut self.theme_hidden_presets) { let id = id.trim().to_string(); if crate::theme::preset_by_id(&id).is_some() && !hk.contains(&id) { hk.push(id); } }
        self.theme_hidden_presets = hk;
        if let Some(uid) = self.theme_active_user.clone() { if !self.theme_user_presets.iter().any(|u| u.id == uid) { self.theme_active_user = None; } }
        if !(0.6..=2.5).contains(&self.zoom) || self.zoom.is_nan() {
            self.zoom = 1.0;
        }
        self.page_margins = self.page_margins.sanitized_values();
        // 排版与时间轴：手改坏的配置回退到安全的默认档，不让异常值进入布局。
        // 字重和字号一样是连续数值，只钳制到可合成的 400..=900，不再吸附到整百档。
        self.font_weight = self.font_weight.clamp(100, 900);
        if !self.line_spacing.is_finite() || !(0.8..=3.5).contains(&self.line_spacing) {
            self.line_spacing = if self.line_spacing.is_finite() && self.line_spacing > 0.0 { self.line_spacing.clamp(0.8, 3.5) } else { 1.66 };
        }
        for v in [&mut self.cjk_letter_spacing, &mut self.latin_letter_spacing] {
            if !v.is_finite() || !(-2.0..=16.0).contains(v) {
                *v = if v.is_finite() { v.clamp(-2.0, 16.0) } else { 0.0 };
            }
        }
        if !self.latin_word_spacing.is_finite() || !(-2.0..=24.0).contains(&self.latin_word_spacing) {
            self.latin_word_spacing = if self.latin_word_spacing.is_finite() { self.latin_word_spacing.clamp(-2.0, 24.0) } else { 0.0 };
        }
        self.timeline_major_minutes = self.timeline_major_minutes.clamp(1, 1440);
        self.timeline_max_mb = self.timeline_max_mb.clamp(16, 8192);
        self.timeline_keep_days = self.timeline_keep_days.clamp(1, 3650);
        self.timeline_keep_recent = self.timeline_keep_recent.clamp(1, 1000);
    }
}
