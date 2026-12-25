//! 主题 token · v7「四原色 → 派生一切」（docs/43 §2 / §5，P1）
//!
//! **所有颜色只在这个文件里出现**（`scripts/check-invariants.ps1` 的 G-12 会检查）。
//! 人只挑 4 个原色（`ThemeSpec`: paper / ink / accent / alert）+ 明暗档（`Mode`），
//! 其余 30+ 个角色全部由 `Pal::derive(spec, mode)` 按固定公式算出；换肤不改公式。
//!
//! 为什么要做成运行时函数而不是 `const`：主题要能当场切换（预设 / 自定义 / 深色模式），
//! 编译期常量换不了。当前色板算好后放进 `AtomicPtr<Pal>`，每个 token 是一次
//! relaxed load + 一次字段读，跟原来读常量在帧预算里没区别。
use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use egui::{Color32, FontFamily, FontId, Margin, Rounding, Stroke, TextStyle};

/// 明暗两档。不做"跟随系统"：Windows 的深色应用模式在 win10/11 上取值不稳，
/// 与其猜，不如让用户在视图菜单里点一下（配置里会记住）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub fn toggled(self) -> Mode {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Light => "light",
            Mode::Dark => "dark",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" | "纸白" => Some(Mode::Light),
            "dark" | "深色" => Some(Mode::Dark),
            _ => None,
        }
    }
}

static MODE: AtomicU8 = AtomicU8::new(0);

pub fn mode() -> Mode {
    if MODE.load(Ordering::Relaxed) == 1 { Mode::Dark } else { Mode::Light }
}

/// 切浅/深。当前预设（或自定义四色）不变：同一套原色在浅/深模式下各取一份 spec。
pub fn set_mode(m: Mode) {
    MODE.store(if m == Mode::Dark { 1 } else { 0 }, Ordering::Relaxed);
}

// ==================================================================== 四原色

/// 一套主题只由这 4 个原色决定。`mode` 是单独一维：预设各自带浅色版和深色版。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThemeSpec {
    pub paper: Color32,
    pub ink: Color32,
    pub accent: Color32,
    pub alert: Color32,
}

impl ThemeSpec {
    /// 四个原色直接给 Color32（只允许 theme.rs / 测试里用）。
    pub const fn from_colors(paper: Color32, ink: Color32, accent: Color32, alert: Color32) -> ThemeSpec {
        ThemeSpec { paper, ink, accent, alert }
    }

    /// 从 4 个 `#RRGGBB` 字符串构造，例如 `"#FBF8F3, #2A241E, #2F5573, #8E443D"`；
    /// 分隔符可以是逗号 / 分号 / 空白。任一色非法就整组返回 None（不崩、不猜）。
    pub fn from_hex(s: &str) -> Option<ThemeSpec> {
        let parts: Vec<&str> = s
            .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() != 4 { return None; }
        Self::from_hex4(parts[0], parts[1], parts[2], parts[3])
    }

    /// 四个独立 hex 串（配置 `theme_custom` 的四个字段走这里）。
    pub fn from_hex4(paper: &str, ink: &str, accent: &str, alert: &str) -> Option<ThemeSpec> {
        Some(ThemeSpec {
            paper: parse_hex(paper)?,
            ink: parse_hex(ink)?,
            accent: parse_hex(accent)?,
            alert: parse_hex(alert)?,
        })
    }

    /// 输出 4 个 `#RRGGBB`（大写），顺序 paper / ink / accent / alert。
    pub fn to_hex(self) -> [String; 4] {
        [color_to_hex(self.paper), color_to_hex(self.ink), color_to_hex(self.accent), color_to_hex(self.alert)]
    }
}

/// `#RRGGBB`（`#` 可省）→ Color32。只接受 6 位十六进制；alpha 固定 255。
/// 这是"颜色只在 theme.rs 出现"的入口：别的模块只传字符串，不自己造色值。
pub fn parse_hex(s: &str) -> Option<Color32> {
    let t = s.trim();
    let h = t.strip_prefix('#').unwrap_or(t);
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

/// Color32 → `#RRGGBB`（大写；忽略 alpha）。
pub fn color_to_hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

// ==================================================================== 预设色卡

/// 一套预设：只列 4 原色的浅/深两版 + 给人看的名字与一句气质。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub blurb_zh: &'static str,
    /// 英文界面用的「一句气质」（P5 外观页色卡；与 blurb_zh 同义，不是逐字直译）。
    pub blurb_en: &'static str,
    pub light: ThemeSpec,
    pub dark: ThemeSpec,
}

impl ThemePreset {
    pub fn spec(&self, mode: Mode) -> ThemeSpec {
        match mode {
            Mode::Light => self.light,
            Mode::Dark => self.dark,
        }
    }
}

/// 用户 2026-12-15 拍板的默认预设：宣纸·蓝黑。
pub const DEFAULT_PRESET: &str = "xuanzhi-lanhei";

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}

const fn spec4(paper: u32, ink: u32, accent: u32, alert: u32) -> ThemeSpec {
    ThemeSpec { paper: rgb(paper), ink: rgb(ink), accent: rgb(accent), alert: rgb(alert) }
}

/// 6 套预设。hex 以 docs/43 §2 色卡为起点；为过对比度护栏 / 现有 ui_audit 矩阵，
/// 个别浅色值做过微调（见各条注释），深色版与「夜读·灯下」浅色版是按同一套公式补的。
static PRESETS: [ThemePreset; 6] = [
    ThemePreset {
        id: "xuanzhi-lanhei",
        name_zh: "宣纸·蓝黑",
        name_en: "Xuan Paper · Blue-Black",
        blurb_zh: "暖纸、蓝黑钢笔水、朱笔改稿——安静而有书卷气",
        blurb_en: "Warm paper, blue-black fountain ink and vermilion corrections — quiet and bookish",
        light: spec4(0xFBF8F3, 0x2A241E, 0x2F5573, 0x8E443D),
        dark: spec4(0x1E1B18, 0xE8E1D5, 0x8FB4D0, 0xE08A7A),
    },
    ThemePreset {
        id: "yedu-dengxia",
        name_zh: "夜读·灯下",
        name_en: "Night Reading · Lamplight",
        blurb_zh: "深暖黑纸、象牙字、一盏琥珀台灯；浅色版是柔暖米纸配深琥珀",
        blurb_en: "Deep warm black paper, ivory type and an amber lamp; its light variant is soft cream paper.",
        // 深色是它的本色（docs/43 色卡）。浅色版为 P1 补给：暖白纸 + 深琥珀强调。
        light: spec4(0xFBF6EA, 0x2B241B, 0x7F560C, 0xA6392E),
        dark: spec4(0x1E1B18, 0xE8E1D5, 0xD9A441, 0xE08A7A),
    },
    ThemePreset {
        id: "qingci",
        name_zh: "青瓷",
        name_en: "Celadon",
        blurb_zh: "冷调浅青纸、松烟墨、青绿批注——清凉干净",
        blurb_en: "Cool pale celadon paper, pine-soot ink and green annotations — clear and clean",
        // 浅色微调：accent #3F6B5C→#3B6355、alert #A34A3A→#9B4232（在 chrome / accent_sel 上也要过 4.5）。
        light: spec4(0xEEF2EC, 0x1F2A26, 0x3B6355, 0x9B4232),
        dark: spec4(0x16201D, 0xDCE8E0, 0x86C2AC, 0xE68C78),
    },
    ThemePreset {
        id: "niupi-qianbi",
        name_zh: "牛皮·铅笔",
        name_en: "Kraft · Pencil",
        blurb_zh: "牛皮本、石墨、蓝灰铅笔——手账感",
        blurb_en: "Kraft paper, graphite and blue-grey pencil — a notebook feel",
        // 浅色微调：ink #2B2620→#29241E、accent #3D5A6C→#3B5769、alert #9B3F33→#973B2F
        // （让 ink_dim 在选中底上也 ≥4.5，accent / alert 在 chrome / 侧栏上够读）。
        light: spec4(0xE8DCC6, 0x29241E, 0x3B5769, 0x973B2F),
        dark: spec4(0x201C17, 0xE6DCCB, 0x8FB3C7, 0xE58A72),
    },
    ThemePreset {
        id: "baizhi-heimo",
        name_zh: "白纸·黑墨",
        name_en: "White Paper · Black Ink",
        blurb_zh: "类记事本：白纸近黑墨、低调灰蓝——原教旨 txt",
        blurb_en: "Like a notepad: white paper, near-black ink and understated slate blue — plain-text purism",
        light: spec4(0xFFFFFF, 0x1A1A1A, 0x3E5F8A, 0xB23A2E),
        dark: spec4(0x151413, 0xECE9E3, 0x8FB0D6, 0xE07A6E),
    },
    ThemePreset {
        id: "yuanzhi-zheshi",
        name_zh: "原稿·赭石",
        name_en: "Manuscript · Ochre",
        blurb_zh: "纯暖到底：赭石强调、砖红警示——旧书稿味",
        blurb_en: "Warm all the way: ochre accent and brick-red alert — the feel of an old manuscript",
        light: spec4(0xFBF8F3, 0x2A241E, 0x7A4A32, 0xA12F25),
        // 深色版把赭石提亮成金赭、警示提成朱橘，二者 RGB 距离 47（需 ≥40）。
        dark: spec4(0x201A16, 0xEADFD0, 0xD6AA6B, 0xEA7F6C),
    },
];

/// 全部预设，顺序即外观页色卡顺序（P5 用）。
pub fn presets() -> &'static [ThemePreset] {
    &PRESETS
}

/// 按 id 找预设（未知 id 返回 None，不猜）。
pub fn preset_by_id(id: &str) -> Option<&'static ThemePreset> {
    PRESETS.iter().find(|p| p.id == id.trim())
}

fn default_index() -> usize {
    PRESETS.iter().position(|p| p.id == DEFAULT_PRESET).unwrap_or(0)
}

// ==================================================================== 派生色板

/// 一整套色板。旧字段一个不少（调用方零改动）；新增 `alert_wash`（docs/43 的派生角色）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pal {
    // ---- 面（深 → 浅）----
    pub chrome: Color32,
    pub tab_strip: Color32,
    pub tab_hover: Color32,
    pub sidebar: Color32,
    pub row_active: Color32,
    pub hover: Color32,
    pub paper: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub code_bg: Color32,

    // ---- 字 ----
    pub ink: Color32,
    /// 插入光标：用 accent（和正文墨色区分开，纸白/深底上都 ≥3:1，不是纯黑）。
    pub caret: Color32,
    pub line_soft: Color32,
    pub ink_dim: Color32,
    pub ink_faint: Color32,
    pub selection_wash: Color32,

    // ---- 浮层 / 装饰 ----
    pub scrim: Color32,
    pub spell_underline: Color32,
    pub scroll_thumb: Color32,
    pub scroll_thumb_hot: Color32,
    pub scroll_track: Color32,
    /// 危险色**当底色**用（错误 toast 的底）：上面压白字，所以必须够深。
    pub danger_soft: Color32,
    /// 危险色**当文字**用。`danger` 旧名保留为 `alert` 的别名。
    pub danger: Color32,
    /// alert 的 10% 淡底（删去行 / 错误底 / 危险确认行）。
    pub alert_wash: Color32,
    pub marker: Color32,
    pub window_edge: Color32,

    // ---- 查找命中 ----
    pub find_wash: Color32,
    pub find_current: Color32,
    pub find_edge: Color32,

    // ---- 语法着色（可选扩展：独立于四原色，深浅两套默认值不变）----
    pub syn_keyword: Color32,
    pub syn_string: Color32,
    pub syn_number: Color32,
    pub syn_function: Color32,
    pub syn_type: Color32,
    pub syn_comment: Color32,

    // ---- 强调 / 选中 / 线 ----
    pub accent: Color32,
    pub accent_sel: Color32,
    pub accent_wash: Color32,
    pub line: Color32,
    pub line_strong: Color32,

    // ---- 标签识别色 ----
    pub morandi: [Color32; 6],
}

/// 浅底上的语法色（沿用 v6 定稿；默认浅色纸 #FBF8F3 上原样） 。
const SYN_LIGHT: [Color32; 6] = [
    rgb(0x6E5F7E), // keyword
    rgb(0x5A7560), // string
    rgb(0x8A6A54), // number
    rgb(0x5F7185), // function
    rgb(0x597585), // type
    rgb(0x766F66), // comment
];
/// 深底上的语法色（沿用 v6 定稿；默认深色纸 #1E1B18 上原样）。
const SYN_DARK: [Color32; 6] = [
    rgb(0xB49AC6),
    rgb(0x8FB39A),
    rgb(0xD5A07A),
    rgb(0x93AFC6),
    rgb(0x8FB4C4),
    rgb(0x8E887E),
];

/// 从粗到弱（或从弱到强）找第一个满足 `ok` 的混合比例；`from_pct → to_pct` 递减，
/// 每一档都是 `mix(ink, paper, pct/100)`。返回 `(pct, color)`。
fn mix_first_ok(ink: Color32, paper: Color32, from_pct: i32, to_pct: i32, ok: impl Fn(Color32) -> bool) -> Option<(i32, Color32)> {
    let mut pct = from_pct;
    while pct >= to_pct {
        let c = mix(ink, paper, pct as f32 / 100.0);
        if ok(c) { return Some((pct, c)); }
        pct -= 1;
    }
    None
}

/// 语法色保底：在纸面上不到 4.5:1 就朝 ink 混到过线（默认两套纸上是 0 步，颜色原样）。
fn readable_syn(base: Color32, paper: Color32, ink: Color32) -> Color32 {
    for step in 0..=25 {
        let c = mix(base, ink, (step as f32 * 0.04).min(1.0));
        if contrast(c, paper) >= 4.5 { return c; }
    }
    ink
}

impl Pal {
    /// 四原色 + 明暗档 → 整套色板。公式常量全部在这里，换肤不改公式。
    ///
    /// `mode` 不进入逐通道公式：`paper` 往 `ink` 混在浅色纸上变深、在深色纸上变亮，
    /// 本身就随 spec 的明暗自动反相；保留这个参数是为了和 docs/43 §5 的
    /// `Pal::derive(spec, mode)` 约定一致（预设按 mode 选 light / dark 两份 spec）。
    pub fn derive(spec: ThemeSpec, mode: Mode) -> Pal {
        let _ = mode;
        let ThemeSpec { paper, ink, accent, alert } = spec;

        // ---- 面：paper 向 ink 逐档混合（4% / 6% / 8% / 12%）----
        let surface = mix(paper, ink, 0.04);
        let sidebar = mix(paper, ink, 0.06);
        let surface_2 = mix(paper, ink, 0.08);
        let chrome = mix(paper, ink, 0.12);
        // 旧角色映射：标签条=侧栏档；标签悬停=hover；选中行=14% 中性块（比 chrome 重一档，
        // 且与 accent_sel 不同值——ui31 明确要求 widgets.active 用 accent_sel 而不是 row_active）。
        let tab_strip = sidebar;
        let tab_hover = mix(paper, ink, 0.10);
        let hover = tab_hover;
        let row_active = mix(paper, ink, 0.14);
        // code_bg 归入 surface 家族；线全部是纸→墨的淡版，不另起色相。
        let code_bg = surface;
        let line = sidebar;
        let line_strong = chrome;
        let line_soft = row_active;

        // ---- 强调 / 警示的淡底 ----
        let accent_sel = mix(paper, accent, 0.14);
        let accent_wash = mix(paper, accent, 0.07);
        let selection_wash = mix(paper, accent, 0.18);
        let alert_wash = mix(paper, alert, 0.10);

        // ---- 查找命中：accent 家族（淡底 / 更实的当前命中 / 边框=accent）----
        let find_wash = mix(paper, accent, 0.10);
        let find_current = mix(paper, accent, 0.24);
        let find_edge = accent;
        let caret = accent;
        let spell_underline = alert;

        // ---- 墨色三级：ink 原色 / ink_dim 24% / ink_faint 38% ----
        // 护栏在派生里兜底：纸→墨的反方向混合按 1% 递减，找到刚好过线的最弱档。
        // 预设在 24% / 38% 附近都能过，只有更弱的纸（或自定义）才会被收拢。
        let (ink_dim_pct, ink_dim) = mix_first_ok(ink, paper, 24, 0, |c| {
            [paper, surface, sidebar, chrome].iter().all(|bg| contrast(c, *bg) >= 4.5)
        })
        .unwrap_or((0, ink));
        let ink_faint = mix_first_ok(ink, paper, 38, ink_dim_pct, |c| {
            [paper, surface, sidebar, surface_2, accent_sel, selection_wash].iter().all(|bg| contrast(c, *bg) >= 4.5)
        })
        .map(|(_, c)| c)
        .unwrap_or(ink_dim);

        // ---- 滚动条 / 标记 ----
        let scroll_thumb = mix(ink, paper, 0.40);
        let scroll_thumb_hot = mix(ink, paper, 0.22);
        let scroll_track = surface;
        // 行号等标记：55% 起，纸面上不到 3:1 就朝 ink 收一点。
        let marker = mix_first_ok(ink, paper, 55, 0, |c| contrast(c, paper) >= 3.0)
            .map(|(_, c)| c)
            .unwrap_or(ink);

        // ---- 危险底：alert 要够深（白字 ≥4.5），不够就朝 ink/paper 中较暗的那个混 ----
        let anchor = if luminance(ink) < luminance(paper) { ink } else { paper };
        let mut danger_soft = alert;
        for step in 0..=25 {
            let c = mix(alert, anchor, (step as f32 * 0.04).min(1.0));
            if contrast(Color32::WHITE, c) >= 4.5 { danger_soft = c; break; }
        }
        let danger = alert;

        // ---- 遮罩 / 窗框 ----
        let scrim = Color32::from_rgba_unmultiplied(ink.r(), ink.g(), ink.b(), 89); // ink 35% alpha
        let window_edge = mix(paper, ink, 0.20);

        // ---- 语法着色：按纸的明暗选浅/深一套，纸面不足 4.5 时朝 ink 微调 ----
        let syn = if luminance(paper) < 0.5 { SYN_DARK } else { SYN_LIGHT };
        let syn_keyword = readable_syn(syn[0], paper, ink);
        let syn_string = readable_syn(syn[1], paper, ink);
        let syn_number = readable_syn(syn[2], paper, ink);
        let syn_function = readable_syn(syn[3], paper, ink);
        let syn_type = readable_syn(syn[4], paper, ink);
        let syn_comment = readable_syn(syn[5], paper, ink);

        // ---- 标签识别色：accent / alert / ink 三者的冷暖中间调 ----
        let morandi = [
            mix(accent, ink, 0.30),
            mix(alert, ink, 0.25),
            mix(ink, paper, 0.45),
            mix(accent, paper, 0.30),
            mix(alert, accent, 0.50),
            mix(ink, accent, 0.40),
        ];

        Pal {
            chrome, tab_strip, tab_hover, sidebar, row_active, hover, paper, surface, surface_2, code_bg,
            ink, caret, line_soft, ink_dim, ink_faint, selection_wash,
            scrim, spell_underline, scroll_thumb, scroll_thumb_hot, scroll_track, danger_soft, danger, alert_wash, marker, window_edge,
            find_wash, find_current, find_edge,
            syn_keyword, syn_string, syn_number, syn_function, syn_type, syn_comment,
            accent, accent_sel, accent_wash, line, line_strong,
            morandi,
        }
    }
}

// ==================================================================== 当前主题（全局状态）

#[derive(Clone, Copy)]
struct Active {
    /// 当前预设下标（仅当 custom 为 None 时生效）。
    preset: usize,
    /// 用户自定义四原色（原样保存/生效）；Some 时优先于预设，二者不混用。
    custom: Option<ThemeSpec>,
    /// 当前 custom 来自用户保存预设时的稳定 id；None = 未保存自定义色。
    user: Option<&'static str>,
}

fn state() -> &'static Mutex<Active> {
    static STATE: OnceLock<Mutex<Active>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(Active { preset: default_index(), custom: None, user: None })
    })
}

fn lock_state() -> std::sync::MutexGuard<'static, Active> {
    state().lock().unwrap_or_else(|e| e.into_inner())
}

fn spec_of(active: &Active, mode: Mode) -> ThemeSpec {
    if let Some(c) = active.custom { return c; }
    PRESETS[active.preset.min(PRESETS.len() - 1)].spec(mode)
}

/// 自定义 / 用户保存的四原色只有一组（浅深共用），不像内置预设那样各有浅/深两份色卡。
/// 朝向与目标模式一致时原样使用；相反时交换纸/墨角色（暗稿的纸 = 浅稿的墨，暗稿的墨 = 浅稿的纸），
/// 再把强调 / 警示朝新墨方向逐步靠拢，直到在新纸面上达到正文级的 4.5:1——和内置深色版把强调、警示提亮的取法一致。
/// 只影响派生出的色板，不改用户存下来的四个值（current_spec() / 外观页草稿仍拿原样四色）。
pub fn custom_for_mode(spec: ThemeSpec, mode: Mode) -> ThemeSpec {
    let light_oriented = luminance(spec.paper) >= luminance(spec.ink);
    if light_oriented == (mode == Mode::Light) {
        return spec;
    }
    let paper = spec.ink;
    let ink = spec.paper;
    let readable = |c: Color32| -> Color32 {
        for step in 0..=23 {
            let x = mix(c, ink, step as f32 * 0.04);
            if contrast(x, paper) >= 4.5 {
                return x;
            }
        }
        ink
    };
    ThemeSpec { paper, ink, accent: readable(spec.accent), alert: readable(spec.alert) }
}

/// 当前主题算好的两套色板（浅 / 深各一份，任何切换都同时重算）。
/// 读端无锁；写入时 leak 旧值（每次切换 ~2×sizeof(Pal)，有界且极小）。
static PTR_LIGHT: AtomicPtr<Pal> = AtomicPtr::new(std::ptr::null_mut());
static PTR_DARK: AtomicPtr<Pal> = AtomicPtr::new(std::ptr::null_mut());
static REFRESH_LOCK: Mutex<()> = Mutex::new(());

fn refresh() {
    let _g = REFRESH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (light_spec, dark_spec) = {
        let st = lock_state();
        // 「自定义四色」和用户保存的预设只存了一组 spec（spec_of 对两者返回同一个值），不像内置预设那样有浅/深两份色卡。
        // 浅稿切到深色、深稿切到浅色时按朝向派生；否则深色模式拿到的还是同一组浅色四色，界面纹丝不动（用户报的「深色模式无效」）。
        // current_spec() 仍返回用户原样存的四色（外观页草稿 / 写回配置都用它）。
        let adapt = |s: ThemeSpec, m: Mode| if st.custom.is_some() { custom_for_mode(s, m) } else { s };
        (adapt(spec_of(&st, Mode::Light), Mode::Light), adapt(spec_of(&st, Mode::Dark), Mode::Dark))
    };
    let lp = Box::into_raw(Box::new(Pal::derive(light_spec, Mode::Light)));
    let dp = Box::into_raw(Box::new(Pal::derive(dark_spec, Mode::Dark)));
    PTR_LIGHT.store(lp, Ordering::Release);
    PTR_DARK.store(dp, Ordering::Release);
}

/// 当前模式下的色板。第一次访问时按默认预设（宣纸·蓝黑）惰性初始化。
pub fn pal() -> &'static Pal {
    let slot = if mode() == Mode::Dark { &PTR_DARK } else { &PTR_LIGHT };
    let mut p = slot.load(Ordering::Acquire);
    if p.is_null() {
        refresh();
        p = slot.load(Ordering::Acquire);
    }
    if p.is_null() {
        // 理论上到不了（refresh 一定写入）；兜底用默认预设，绝不返回空指针。
        let pal = Box::into_raw(Box::new(Pal::derive(PRESETS[default_index()].light, Mode::Light)));
        PTR_LIGHT.store(pal, Ordering::Release);
        p = pal;
    }
    // SAFETY: 指针只由 refresh 写入 Box::into_raw 的堆对象，对象永不释放；
    // 读端拿到的是 &'static Pal（旧版本故意泄漏，换主题后旧引用仍有效）。
    unsafe { &*p }
}

/// 切预设。空串按 `DEFAULT_PRESET`；未知 id 返回 false 且**不改任何状态**。
/// 成功会清掉自定义（预设与自定义二选一）；当前浅/深档不变。
pub fn set_preset(id: &str) -> bool {
    let trimmed = id.trim();
    let want = if trimmed.is_empty() { DEFAULT_PRESET } else { trimmed };
    let Some(idx) = PRESETS.iter().position(|p| p.id == want) else { return false; };
    {
        let mut st = lock_state();
        st.preset = idx;
        st.custom = None;
        st.user = None;
    }
    refresh();
    true
}

/// 当前主题 id：预设的 id，或自定义时的 `"custom"`。
pub fn preset_id() -> &'static str {
    let st = lock_state();
    if st.custom.is_some() { return st.user.unwrap_or("custom"); }
    PRESETS[st.preset.min(PRESETS.len() - 1)].id
}
/// 当前活动用户预设 id；未保存自定义/内置返回 None。
pub fn active_user_id() -> Option<&'static str> { lock_state().user }
/// 应用用户保存预设：四色存入同一 custom（浅/深共用），不改 PRESETS 静态。
pub fn set_user_preset(id: &str, spec: ThemeSpec) -> bool {
    let id = id.trim(); if id.is_empty() || PRESETS.iter().any(|p| p.id == id) { return false; }
    let leaked: &'static str = Box::leak(id.to_string().into_boxed_str());
    { let mut st = lock_state(); st.custom = Some(spec); st.user = Some(leaked); }
    refresh();
    true
}

/// 当前模式下的四原色（预设按 mode 取 light/dark；自定义同一组四色）。
pub fn current_spec() -> ThemeSpec {
    let st = lock_state();
    spec_of(&st, mode())
}

/// 当前若为自定义主题，返回用户选择并原样生效的四原色。
pub fn custom_spec() -> Option<ThemeSpec> {
    lock_state().custom
}

/// 应用用户自定义四原色：**完全按输入生效，不校验、不修正、不警告**。对比度/色相 advisory 只保留在纯函数
/// `validate` 里供内部审计或测试使用，绝不改写用户的颜色。返回空报告以兼容既有调用签名。
pub fn set_custom(spec: ThemeSpec) -> ThemeCheck {
    {
        let mut st = lock_state();
        st.custom = Some(spec);
        st.user = None;
    }
    refresh();
    ThemeCheck { warnings: Vec::new(), adjusted: None, issues: Vec::new() }
}

/// docs/43 §5 里提到的名字：`theme::set_spec` 重算 Pal。与 `set_custom` 同义。
pub fn set_spec(spec: ThemeSpec) -> ThemeCheck {
    set_custom(spec)
}

/// 启动时按配置应用主题：`theme_custom` 能解析就用它（优先），否则用 `theme_preset`
/// （空 / 未知 → 默认「宣纸·蓝黑」）。浅/深档由 `set_mode` 另行决定。
pub fn apply_config(config: &crate::config::Config) {
    if let Some(uid) = config.theme_active_user.as_deref() {
        if let Some(u) = config.theme_user_presets.iter().find(|u| u.id == uid) {
            if let Some(spec) = u.spec() { let _ = set_user_preset(&u.id, spec); return; }
        }
    }
    if config.theme_active_user.is_none() {
        if let Some(custom) = config.theme_custom.as_ref() {
            if let Some(spec) = custom.to_spec() { let _ = set_custom(spec); return; }
        }
    }
    let id = config.theme_preset.trim();
    if let Some(u) = config.theme_user_presets.iter().find(|u| u.id == id) {
        if let Some(spec) = u.spec() { let _ = set_user_preset(&u.id, spec); return; }
    }
    let hidden = |pid: &str| config.theme_hidden_presets.iter().any(|h| h == pid);
    if let Some(p) = preset_by_id(id) { if !hidden(p.id) { let _ = set_preset(p.id); return; } }
    if let Some(p) = PRESETS.iter().find(|p| !hidden(p.id)) { let _ = set_preset(p.id); return; }
    if let Some(u) = config.theme_user_presets.iter().find(|u| u.spec().is_some()) {
        if let Some(spec) = u.spec() { let _ = set_user_preset(&u.id, spec); return; }
    }
    let _ = set_preset(DEFAULT_PRESET);
}

// ==================================================================== 对比度护栏与校验

/// 四原色里的哪一支（P5 外观页做本地化说明 / 逐格标记用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeRole {
    Paper,
    Ink,
    Accent,
    Alert,
}

/// `InkDimFaint` 里「在哪块底上读不清」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceName {
    Paper,
    Surface,
    Sidebar,
}

/// `SurfaceStepClose` 里相邻面色阶的一对（由浅到深的 order：paper → surface → surface_2 → chrome）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePair {
    PaperSurface,
    SurfaceSurface2,
    Surface2Chrome,
}

/// `validate` 的结构化结果（加法式：`warnings` 仍保留原来的中文句子，`issues` 供 UI 本地化/逐色定位）。
///
/// 比例一律用 `ratio_bp = WCAG 对比度 × 100` 的整数（例如 4.50:1 → 450），色相距离用
/// `distance_bp = RGB 欧氏距离 × 100` 的整数；不出现 f32，保持 `Eq` 可断言。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeIssue {
    /// ink 在 paper 上不足 7:1。`ratio_bp` 是修正前实测；`fixed_ink` / `fixed_paper`
    /// 为 `Some((修正前, 修正后))`。两者都 None 表示自动修正后仍到不了 7:1（需换纸）。
    InkContrast {
        ratio_bp: u32,
        fixed_ink: Option<(Color32, Color32)>,
        fixed_paper: Option<(Color32, Color32)>,
    },
    /// accent 在 paper / surface / sidebar 上不足 4.5:1；`ratio_bp` 取三块底里最差的那个。
    /// 已朝 ink 按 8% 步进混合到过线（`from` → `to`）。
    AccentContrast { ratio_bp: u32, from: Color32, to: Color32 },
    /// alert 在 paper / surface 上不足 4.5:1；`ratio_bp` 取两块底里最差的那个。已朝 ink 修正。
    AlertContrast { ratio_bp: u32, from: Color32, to: Color32 },
    /// accent 与 alert 的色相太近（RGB 距离不足 40）。只报告，不改色相；配色仍可用。
    AccentAlertClose { distance_bp: u32 },
    /// 相邻面色阶差不足（RGB 距离 < 6）。只报告；配色仍可用。
    SurfaceStepClose { pair: SurfacePair, distance_bp: u32 },
    /// ink_dim 在某块底上不足 4.5:1（derive 的兜底后仍不够）。只报告。
    InkDimFaint { bg: SurfaceName, ratio_bp: u32 },
}

/// 浮点对比度/距离 → 整数基点（×100，四舍五入）。只在本文件内部与单测用。
fn ratio_bp(v: f32) -> u32 {
    (v * 100.0).round().max(0.0) as u32
}

/// `validate` 的报告。预设/合格的自定义：`warnings` 空、`adjusted` None、`issues` 空。
/// 不合格时：`adjusted` 给出可用的修正候选，`warnings` 逐条说明调了哪个色以及为什么；
/// `issues` 是同一批问题的结构化版本（一一对应、同顺序），供 P5 外观页做本地化与逐格提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeCheck {
    pub warnings: Vec<String>,
    pub adjusted: Option<ThemeSpec>,
    /// 与 `warnings` 一一对应的结构化问题；`warnings` 的旧字段/旧文案完整保留。
    pub issues: Vec<ThemeIssue>,
}

impl ThemeCheck {
    /// 完全通过：无警告、无需修正。
    pub fn ok(&self) -> bool {
        self.warnings.is_empty() && self.adjusted.is_none()
    }
    /// 实际应采用的 spec（有修正用修正，否则用输入）。
    pub fn applied(&self, input: ThemeSpec) -> ThemeSpec {
        self.adjusted.unwrap_or(input)
    }
}

fn srgb_to_linear(v: u8) -> f32 {
    let s = v as f32 / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

/// WCAG 相对亮度（忽略 alpha；只看 r/g/b）。对比度用。
pub fn luminance(c: Color32) -> f32 {
    0.2126 * srgb_to_linear(c.r()) + 0.7152 * srgb_to_linear(c.g()) + 0.0722 * srgb_to_linear(c.b())
}

/// WCAG 对比度 `(L_hi + 0.05) / (L_lo + 0.05)`，范围 1.0–21.0。
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    let (hi, lo) = if x > y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// 两色 RGB 欧氏距离（0–441）。用来简单判定 accent 与 alert 是否分得开（≥40）。
pub fn rgb_distance(a: Color32, b: Color32) -> f32 {
    let dr = a.r() as f32 - b.r() as f32;
    let dg = a.g() as f32 - b.g() as f32;
    let db = a.b() as f32 - b.b() as f32;
    (dr * dr + dg * dg + db * db).sqrt()
}

/// docs/43 §2 护栏校验（纯函数，不改全局状态）：
/// - `ink` 在 `paper` 上 ≥ 7.0:1；
/// - `ink_dim` 在 paper / surface / sidebar 上 ≥ 4.5:1（derive 会朝 ink 收拢，这里复核）；
/// - `accent` 在 paper / surface / sidebar 上 ≥ 4.5:1（不足就朝 ink 按 8% 步进混合到过线）；
/// - `alert` 在 paper（以及浮层 surface）上 ≥ 4.5:1，且与 accent 的 RGB 距离 ≥ 40（只报告）；
/// - 相邻面色阶 paper→surface→surface_2→chrome 的 RGB 距离 ≥ 6（只报告）。
///
/// 全过：`warnings` 空、`adjusted` None；有可修正项：`adjusted` 为修正后的四原色；
/// 只剩"色相太近 / 阶差太小"这类不可自动改的：`adjusted` None 但 `warnings` 非空。
pub fn validate(spec: ThemeSpec, mode: Mode) -> ThemeCheck {
    let mut warnings: Vec<String> = Vec::new();
    let mut issues: Vec<ThemeIssue> = Vec::new();
    let mut out = spec;

    // ---- 1) 正文：ink / paper ≥ 7.0 ----
    let c0 = contrast(out.ink, out.paper);
    if c0 < 7.0 {
        let before = out;
        // 先把 ink 朝离 paper 更远的端点（黑或白）推
        let target_ink = if contrast(Color32::BLACK, before.paper) >= contrast(Color32::WHITE, before.paper) {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        for pct in (4..=100).step_by(4) {
            let ink = mix(before.ink, target_ink, pct as f32 / 100.0);
            if contrast(ink, before.paper) >= 7.0 { out.ink = ink; break; }
        }
        // 纸卡在中灰带里：任何 ink 都到不了 7，只能连 paper 一起朝白/黑推
        if contrast(out.ink, out.paper) < 7.0 {
            let target_paper = if target_ink == Color32::BLACK { Color32::WHITE } else { Color32::BLACK };
            'fix_paper: for pct in (2..=80).step_by(2) {
                let paper = mix(before.paper, target_paper, pct as f32 / 100.0);
                for ip in (0..=100).step_by(4) {
                    let ink = mix(before.ink, target_ink, ip as f32 / 100.0);
                    if contrast(ink, paper) >= 7.0 {
                        out.paper = paper;
                        out.ink = ink;
                        break 'fix_paper;
                    }
                }
            }
        }
        let fixed_ink = if out.ink != before.ink { Some((before.ink, out.ink)) } else { None };
        let fixed_paper = if out.paper != before.paper { Some((before.paper, out.paper)) } else { None };
        issues.push(ThemeIssue::InkContrast { ratio_bp: ratio_bp(c0), fixed_ink, fixed_paper });
        if contrast(out.ink, out.paper) >= 7.0 {
            warnings.push(format!(
                "正文与纸面对比度只有 {:.2}:1（需 ≥7.0）：ink {} → {}，paper {} → {}，已自动修正",
                c0, color_to_hex(before.ink), color_to_hex(out.ink), color_to_hex(before.paper), color_to_hex(out.paper)
            ));
        } else {
            warnings.push(format!(
                "正文与纸面对比度只有 {:.2}:1，自动修正后仍到不了 7.0：请换一张更浅或更深的纸",
                c0
            ));
        }
    }

    // 纸/浮层/侧栏三块的底色（只由 paper→ink 决定，后面的 accent/alert 修正不影响它们）
    let s_paper = out.paper;
    let s_surface = mix(out.paper, out.ink, 0.04);
    let s_sidebar = mix(out.paper, out.ink, 0.06);

    // ---- 2) 强调色：paper / surface / sidebar ≥ 4.5 ----
    let accent_ok = |a: Color32| {
        contrast(a, s_paper) >= 4.5 && contrast(a, s_surface) >= 4.5 && contrast(a, s_sidebar) >= 4.5
    };
    if !accent_ok(out.accent) {
        let before = out.accent;
        let worst = contrast(before, s_paper).min(contrast(before, s_surface)).min(contrast(before, s_sidebar));
        let mut hit: Option<(usize, Color32)> = None;
        for step in 1..=13 {
            let cand = mix(before, out.ink, (step as f32 * 0.08).min(1.0));
            if accent_ok(cand) { hit = Some((step, cand)); break; }
        }
        let (steps, cand) = hit.unwrap_or((13, out.ink));
        out.accent = cand;
        issues.push(ThemeIssue::AccentContrast { ratio_bp: ratio_bp(worst), from: before, to: cand });
        warnings.push(format!(
            "强调色在纸面/浮层/侧栏上不足 4.5:1：accent {} → {}（朝 ink 按 8% 步进混合 {} 次）",
            color_to_hex(before), color_to_hex(cand), steps
        ));
    }

    // ---- 3) 警示色：paper / surface ≥ 4.5 ----
    let alert_ok = |a: Color32| contrast(a, s_paper) >= 4.5 && contrast(a, s_surface) >= 4.5;
    if !alert_ok(out.alert) {
        let before = out.alert;
        let worst = contrast(before, s_paper).min(contrast(before, s_surface));
        let mut hit: Option<(usize, Color32)> = None;
        for step in 1..=13 {
            let cand = mix(before, out.ink, (step as f32 * 0.08).min(1.0));
            if alert_ok(cand) { hit = Some((step, cand)); break; }
        }
        let (steps, cand) = hit.unwrap_or((13, out.ink));
        out.alert = cand;
        issues.push(ThemeIssue::AlertContrast { ratio_bp: ratio_bp(worst), from: before, to: cand });
        warnings.push(format!(
            "警示色在纸面/浮层上不足 4.5:1：alert {} → {}（朝 ink 按 8% 步进混合 {} 次）",
            color_to_hex(before), color_to_hex(cand), steps
        ));
    }

    // ---- 4) accent 与 alert 的色相可分性（RGB 距离；只报告，不自动改色相）----
    let d = rgb_distance(out.accent, out.alert);
    if d < 40.0 {
        issues.push(ThemeIssue::AccentAlertClose { distance_bp: ratio_bp(d) });
        warnings.push(format!(
            "强调色与警示色太接近（RGB 距离 {:.0}，需 ≥40）：危险态可能和普通强调混在一起，建议换一个色相",
            d
        ));
    }

    // ---- 5) 派生结果复核：相邻面色阶 + ink_dim ----
    let p = Pal::derive(out, mode);
    for (pair, na, a, nb, b) in [
        (SurfacePair::PaperSurface, "paper", p.paper, "surface", p.surface),
        (SurfacePair::SurfaceSurface2, "surface", p.surface, "surface_2", p.surface_2),
        (SurfacePair::Surface2Chrome, "surface_2", p.surface_2, "chrome", p.chrome),
    ] {
        let dist = rgb_distance(a, b);
        if dist < 6.0 {
            issues.push(ThemeIssue::SurfaceStepClose { pair, distance_bp: ratio_bp(dist) });
            warnings.push(format!(
                "相邻面色阶 {na} / {nb} 几乎一样（RGB 距离 {:.1}，需 ≥6）：纸/浮层/顶栏会塌成一块，请拉开 paper 与 ink 的明暗",
                dist
            ));
        }
    }
    for (bg_name, name, bg) in [
        (SurfaceName::Paper, "paper", s_paper),
        (SurfaceName::Surface, "surface", s_surface),
        (SurfaceName::Sidebar, "sidebar", s_sidebar),
    ] {
        let r = contrast(p.ink_dim, bg);
        if r < 4.5 {
            issues.push(ThemeIssue::InkDimFaint { bg: bg_name, ratio_bp: ratio_bp(r) });
            warnings.push(format!("次级墨色 ink_dim 在 {name} 上只有 {:.2}:1（需 ≥4.5）", r));
        }
    }

    let adjusted = if out != spec { Some(out) } else { None };
    ThemeCheck { warnings, adjusted, issues }
}

// ==================================================================== 取色函数

pub fn chrome() -> Color32 { pal().chrome }
pub fn tab_strip() -> Color32 { pal().tab_strip }
pub fn tab_hover() -> Color32 { pal().tab_hover }
pub fn sidebar() -> Color32 { pal().sidebar }
pub fn row_active() -> Color32 { pal().row_active }
pub fn hover() -> Color32 { pal().hover }
pub fn paper() -> Color32 { pal().paper }
pub fn surface() -> Color32 { pal().surface }
pub fn surface_2() -> Color32 { pal().surface_2 }
pub fn code_bg() -> Color32 { pal().code_bg }

pub fn ink() -> Color32 { pal().ink }
/// 很浅的分隔线（工具栏分组、面板内部）——比 `line()` 弱一档
pub fn line_soft() -> Color32 { pal().line_soft }
pub fn caret() -> Color32 { pal().caret }
pub fn ink_dim() -> Color32 { pal().ink_dim }
pub fn ink_faint() -> Color32 { pal().ink_faint }
pub fn selection_wash() -> Color32 { pal().selection_wash }

/// 正文选区叠加在文字**之上**的半透明 accent 膜（编辑器在字画完之后画它，必须透出墨色）。
/// 不透明的选区底色用 `selection_wash()`；这里用 accent 约 23% alpha：浅色下叠在纸/墨上都不遮字。
/// 2026-12-15 真机复验修：P1 把 selection_wash 从不透明半透明暗膜换成派生实色后，
/// 编辑器仍拿它盖在字上 → 选中文字整段消失；改为此函数。
pub fn selection_overlay() -> Color32 {
    let a = pal().accent;
    Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 0x3A)
}

/// 两色混合（t=0 -> a，t=1 -> b）。专注模式的降明度也走它，别在调用点写死色值。
/// Theme-owned RGBA constructor for translucent ink/borders and color-math tests.
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(r, g, b, a) }
/// Same RGB hue, explicit alpha (unmultiplied color -> premultiplied Color32).
pub fn alpha(c: Color32, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a) }
/// Premultiplied-channel color interpolation including alpha, owned by the palette layer.
pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()), ch(a.a(), b.a()))
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), 255)
}

/// F-02 专注模式：把文字朝纸面色揉 62%（只动文字颜色，不动几何）。
pub fn dimmed(c: Color32) -> Color32 {
    mix(c, paper(), 0.62)
}

/// 模态遮罩。浅色下是墨的 35% 淡膜（Pal::scrim）；深色下墨是亮的，遮罩要的是「压暗」而不是「提亮」，
/// 所以深色用纯黑的淡膜。
pub fn scrim() -> Color32 {
    match mode() {
        Mode::Light => pal().scrim,
        Mode::Dark => Color32::from_black_alpha(110),
    }
}
pub fn spell_underline() -> Color32 { pal().spell_underline }
pub fn scroll_thumb() -> Color32 { pal().scroll_thumb }
pub fn scroll_thumb_hot() -> Color32 { pal().scroll_thumb_hot }
pub fn scroll_track() -> Color32 { pal().scroll_track }
pub fn danger_soft() -> Color32 { pal().danger_soft }

/// 危险色（当**文字**用）。底色请用 `danger_soft()`。`alert` 是新名，`danger` 是旧别名。
pub fn danger() -> Color32 { pal().danger }
/// docs/43 的新名：警示 / 朱笔。与 `danger()` 同值。
pub fn alert() -> Color32 { pal().danger }
/// alert 的 10% 淡底（删去行 / 错误底）。
pub fn alert_wash() -> Color32 { pal().alert_wash }
pub fn marker() -> Color32 { pal().marker }
pub fn window_edge() -> Color32 { pal().window_edge }

pub fn find_wash() -> Color32 { pal().find_wash }
pub fn find_current() -> Color32 { pal().find_current }
pub fn find_edge() -> Color32 { pal().find_edge }

pub fn syn_keyword() -> Color32 { pal().syn_keyword }
pub fn syn_string() -> Color32 { pal().syn_string }
pub fn syn_number() -> Color32 { pal().syn_number }
pub fn syn_function() -> Color32 { pal().syn_function }
pub fn syn_type() -> Color32 { pal().syn_type }
pub fn syn_comment() -> Color32 { pal().syn_comment }

pub fn accent() -> Color32 { pal().accent }
pub fn accent_sel() -> Color32 { pal().accent_sel }
pub fn accent_wash() -> Color32 { pal().accent_wash }
pub fn line() -> Color32 { pal().line }
pub fn line_strong() -> Color32 { pal().line_strong }

/// 8 个契约令牌（名字 → 当前模式下的值），顺序即 `docs/31` 的表序。
///
/// **唯一用途**：让"只允许这 8 个颜色进 egui style"这条规矩可以被用例检查
/// （`ui31_widget_slots_come_only_from_the_eight_tokens`），而不是靠人眼比对截图。
pub fn tokens() -> [(&'static str, Color32); 8] {
    let p = pal();
    [
        ("paper", p.paper),
        ("surface", p.surface),
        ("surface_2", p.surface_2),
        ("hover", p.hover),
        ("accent_sel", p.accent_sel),
        ("ink", p.ink),
        ("ink_dim", p.ink_dim),
        ("ink_faint", p.ink_faint),
    ]
}

/// 浮层阴影色：由 `ink` 推出来的 18% 透明。
///
/// **不许**在这里起新的字面色值：阴影是"正文色的淡版"，换主题时要跟着走。
pub fn shadow() -> Color32 {
    match mode() {
        Mode::Light => {
            let c = ink();
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 46)
        }
        // 深色下墨是亮的：拿它当影子，会在浮层四周画出一圈光晕。深色的影子只能是黑。
        Mode::Dark => Color32::from_black_alpha(96),
    }
}

/// 面板 / 对话框的投影（docs/43 A1：四周留空 → 圆角 + 一层很轻的投影；§10：模糊 24–32、y 偏移 6–10）。
pub fn floating_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: egui::vec2(0.0, 8.0),
        blur: 28.0,
        spread: 0.0,
        color: shadow(),
    }
}

/// 菜单 / toast / 拖拽纸片等小浮层：投影更近、更轻。
pub fn popover_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: egui::vec2(0.0, 4.0),
        blur: 14.0,
        spread: 0.0,
        color: shadow(),
    }
}

pub fn morandi(i: usize) -> Color32 {
    let p = pal();
    p.morandi[i % p.morandi.len()]
}

/// 交给 DWM 的边框色（COLORREF = 0x00BBGGRR）。切换主题时要重新设一次，
/// 否则深色正文配浅色描边，像套了个别人的窗框。
pub fn edge_colorref() -> u32 {
    let c = window_edge();
    ((c.b() as u32) << 16) | ((c.g() as u32) << 8) | c.r() as u32
}

// ---- 尺寸（不随主题变）----
pub const TITLE_BAR_H: f32 = 36.0;
pub const TAB_BAR_H: f32 = 34.0;
pub const STATUS_H: f32 = 26.0;
pub const SIDEBAR_W: f32 = 200.0;
pub const SIDEBAR_MIN: f32 = 160.0;
pub const SIDEBAR_MAX: f32 = 360.0;
/// 悬浮把手的宽度：**展开/收起都用它**。
/// 用户要求"比原来展开那条 14px 的竖列宽一倍"→ 28。只在悬浮时出现，所以不占布局。
pub const SIDEBAR_HANDLE_W: f32 = 28.0;

/// 单行格式工具栏高度（和 `ui::toolbar::H` 保持一致）
pub const TOOLBAR_H: f32 = 38.0;

// 只有两档圆角：行/条 = 4，面 = 8
pub const RADIUS_CARD: f32 = 8.0;
pub const RADIUS_PANEL: f32 = 8.0;
pub const RADIUS_SMALL: f32 = 4.0;

pub const MARKER_OPACITY: f32 = 0.30;

pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    // 颜色**只从这里来**。以前这下面还有一段"再压一遍选中态"的补丁，
    // 和 `visuals()` 各写一次同一个槽位——两处一旦写的是不同令牌（`accent_sel` vs
    // `row_active`），最后生效的就是后者，选中态看起来像没选中（UI-31 的根因）。
    style.visuals = visuals();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.text_styles = [
        (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    ctx.set_style(style);
}

pub fn visuals() -> egui::Visuals {
    let p = pal();
    let mut v = match mode() {
        Mode::Light => egui::Visuals::light(),
        Mode::Dark => egui::Visuals::dark(),
    };
    v.override_text_color = Some(p.ink);
    v.panel_fill = p.surface;
    v.window_fill = p.paper;
    v.extreme_bg_color = p.paper;
    v.faint_bg_color = p.surface;
    // 代码底色（egui 自己的 monospace 标签底）：令牌 `surface_2`，比卡片深一档
    v.code_bg_color = p.surface_2;
    v.window_stroke = Stroke::new(1.0_f32, p.surface_2);
    v.window_rounding = Rounding::same(RADIUS_PANEL);
    // 浮层阴影：颜色**由 `ink` 推**（18% 透明），不新起一个色值——换主题时阴影跟着走
    v.window_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 6.0),
        blur: 16.0,
        spread: 0.0,
        color: shadow(),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 4.0),
        blur: 10.0,
        spread: 0.0,
        color: shadow(),
    };
    // 滑块拖尾：不开的话滑杆是"灰轨道 + 一个点"，看不出当前值从哪到哪
    v.slider_trailing_fill = true;
    // 选中态（选区 / selectable_label / radio / 复选框选中）= `accent_sel`
    v.selection.bg_fill = p.accent_sel;
    v.selection.stroke = Stroke::new(1.0_f32, p.ink);
    v.hyperlink_color = p.ink;

    // ---- 五个控件槽位：全部取 8 令牌，一个默认灰/蓝都不许漏 ----
    // 顺序也是回归点：`active` 只在**这里**写一次（以前中间写过 row_active，
    // 最后又被覆盖，选中态看起来像没选中 —— UI-31 用户报的那片蓝/灰）。
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.weak_bg_fill = p.surface;
    // 分隔线 / 窗口外框：用 `hover`（比卡片深一档的暖色）而不是 `ink_faint`——
    // 后者画 `ui.separator()` 是一条近乎黑的硬线，和"内部零分割线"的观感打架
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.hover);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.ink_dim);
    v.widgets.inactive.bg_fill = p.surface_2;
    v.widgets.inactive.weak_bg_fill = p.surface_2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.surface_2);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.ink);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.ink_faint);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.ink);
    v.widgets.active.bg_fill = p.accent_sel;
    v.widgets.active.weak_bg_fill = p.accent_sel;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent_sel);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.ink);
    // 展开中的按钮（ComboBox 下拉打开时）用卡片色，和弹出的窗口同一层
    v.widgets.open.bg_fill = p.surface;
    v.widgets.open.weak_bg_fill = p.surface;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.ink_faint);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.ink);
    v
}

pub fn window_margin() -> Margin {
    Margin::same(0.0)
}

pub fn icon_font() -> FontId {
    FontId::new(12.0, FontFamily::Proportional)
}

pub fn label_font() -> FontId {
    FontId::new(12.5, FontFamily::Proportional)
}

// ==================================================================== 纯逻辑单测（不碰全局状态）

#[cfg(test)]
mod tests {
    use super::*;

    fn base_light() -> ThemeSpec {
        preset_by_id(DEFAULT_PRESET).unwrap().light
    }

    #[test]
    fn hex_round_trip_and_rejects_junk() {
        let c = parse_hex("#FBF8F3").unwrap();
        assert_eq!((c.r(), c.g(), c.b()), (0xFB, 0xF8, 0xF3));
        assert_eq!(parse_hex("2a241e").unwrap(), Color32::from_rgb(0x2A, 0x24, 0x1E));
        assert_eq!(color_to_hex(c), "#FBF8F3");
        for bad in ["", "#FFF", "#GGGGGG", "FBF8F", "#FBF8F3FF", "zzzzzz"] {
            assert!(parse_hex(bad).is_none(), "非法 hex 必须返回 None：{bad:?}");
        }
        let spec = base_light();
        let [p, i, a, l] = spec.to_hex();
        assert_eq!(ThemeSpec::from_hex4(&p, &i, &a, &l), Some(spec));
        assert_eq!(ThemeSpec::from_hex(&format!("#{},{},{},{}", &p[1..], &i[1..], &a[1..], &l[1..])), Some(spec));
        assert!(ThemeSpec::from_hex4(&p, &i, &a, "nope").is_none());
        assert!(ThemeSpec::from_hex("one two three").is_none());
    }

    #[test]
    fn mix_endpoints_and_midpoint() {
        let a = Color32::from_rgb(0, 100, 200);
        let b = Color32::from_rgb(200, 0, 100);
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), Color32::from_rgb(100, 50, 150));
        assert_eq!(mix(a, b, 2.0), b, "超界按 clamp 处理");
        assert_eq!(mix(a, b, -1.0), a);
    }

    #[test]
    fn contrast_known_values() {
        let r = contrast(Color32::WHITE, Color32::BLACK);
        assert!((r - 21.0).abs() < 0.01, "黑白对比度应为 21，实际 {r}");
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 1e-6);
        assert!((contrast(Color32::WHITE, Color32::BLACK) - contrast(Color32::BLACK, Color32::WHITE)).abs() < 1e-6, "对称");
        // 默认浅色：正文 14.47、强调 7.43（docs/43 的数字）
        let s = base_light();
        let c = contrast(s.ink, s.paper);
        assert!(c > 14.0 && c < 15.0, "宣纸浅色正文对比度应约 14.5，实际 {c:.2}");
    }

    #[test]
    fn derive_follows_doc_formulas_for_default() {
        let s = base_light();
        let p = Pal::derive(s, Mode::Light);
        assert_eq!(p.surface, mix(s.paper, s.ink, 0.04));
        assert_eq!(p.sidebar, mix(s.paper, s.ink, 0.06));
        assert_eq!(p.surface_2, mix(s.paper, s.ink, 0.08));
        assert_eq!(p.chrome, mix(s.paper, s.ink, 0.12));
        assert_eq!(p.ink_dim, mix(s.ink, s.paper, 0.24));
        assert_eq!(p.accent_sel, mix(s.paper, s.accent, 0.14));
        assert_eq!(p.accent_wash, mix(s.paper, s.accent, 0.07));
        assert_eq!(p.selection_wash, mix(s.paper, s.accent, 0.18));
        assert_eq!(p.alert_wash, mix(s.paper, s.alert, 0.10));
        assert_eq!(p.scroll_thumb, mix(s.ink, s.paper, 0.40));
        assert_eq!(p.scroll_thumb_hot, mix(s.ink, s.paper, 0.22));
        assert_eq!(p.caret, s.accent);
        assert_eq!(p.danger, s.alert);
        assert_eq!(p.scrim.a(), 89, "scrim = ink 35% alpha");
        assert_eq!(p.ink_faint.a(), 255, "faint 不透明");
        assert!(contrast(p.ink_faint, p.paper) >= 4.5);
    }

    #[test]
    fn validate_flags_low_contrast_accent_and_returns_usable_candidate() {
        // 浅纸 + 很淡的蓝：在纸/浮层/侧栏上都到不了 4.5
        let weak = ThemeSpec::from_hex4("#FBF8F3", "#2A241E", "#B8C8E8", "#8E443D").unwrap();
        let before = contrast(weak.accent, weak.paper);
        assert!(before < 2.0, "测试前提：这个 accent 很淡（{before:.2}）");
        let check = validate(weak, Mode::Light);
        let fixed = check.adjusted.expect("低对比 accent 必须给出修正候选");
        assert!(!check.warnings.is_empty(), "必须写明调了什么");
        assert!(check.warnings.iter().any(|w| w.contains("accent")), "警告里要点名 accent：{:?}", check.warnings);
        let p = Pal::derive(fixed, Mode::Light);
        for bg in [fixed.paper, p.surface, p.sidebar] {
            assert!(contrast(fixed.accent, bg) >= 4.5, "修正后的 accent 必须过线");
        }
        assert!(check.ok() == false);
        // 对修正后的候选再校验一次：应完全干净（修正有效、不再循环调）
        let again = validate(fixed, Mode::Light);
        assert!(again.ok(), "修正候选再校验应干净：{:?}", again.warnings);
        assert!(again.adjusted.is_none());
    }

    #[test]
    fn validate_flags_close_accent_and_alert_without_changing_hue() {
        let murky = ThemeSpec::from_hex4("#FBF8F3", "#2A241E", "#8E443D", "#8A4039").unwrap();
        let check = validate(murky, Mode::Light);
        assert!(check.adjusted.is_none(), "两个色都能过对比度，不该自动改色");
        assert!(check.warnings.iter().any(|w| w.contains("太接近")), "{:?}", check.warnings);
    }

    #[test]
    fn validate_fixes_mid_gray_paper_too() {
        // 中灰纸：任何 ink 都到不了 7:1，必须连纸一起推
        let gray = ThemeSpec::from_hex4("#808080", "#606060", "#2F5573", "#8E443D").unwrap();
        let check = validate(gray, Mode::Light);
        let fixed = check.adjusted.expect("中灰纸应被修正");
        assert!(contrast(fixed.ink, fixed.paper) >= 7.0, "修正后正文必须 ≥7:1");
        assert!(fixed.paper != gray.paper, "paper 必须被推离中灰带");
        assert!(!check.warnings.is_empty());
    }

    #[test]
    fn all_presets_are_clean_in_both_modes() {
        for preset in presets() {
            for m in [Mode::Light, Mode::Dark] {
                let spec = preset.spec(m);
                let check = validate(spec, m);
                assert!(
                    check.ok(),
                    "预设 {} {m:?} 应零警告零修正：warnings={:?} adjusted={:?}",
                    preset.id, check.warnings, check.adjusted.map(|s| s.to_hex())
                );
            }
        }
        assert_eq!(presets().len(), 6);
    }

    #[test]
    fn custom_light_preset_gets_a_dark_variant_and_reverses() {
        // 用户保存的浅色稿（晴空苏打）：白纸、藏蓝墨、天蓝强调、陶土警示
        let sunny = ThemeSpec::from_hex4("#FFFFFF", "#16324D", "#66CCFF", "#B04B3A").unwrap();
        assert_eq!(custom_for_mode(sunny, Mode::Light), sunny, "浅稿在浅色模式原样用");
        let dark = custom_for_mode(sunny, Mode::Dark);
        assert_eq!(dark.paper, Color32::from_rgb(0x16, 0x32, 0x4D), "暗稿的纸 = 浅稿的墨");
        assert_eq!(dark.ink, Color32::from_rgb(0xFF, 0xFF, 0xFF), "暗稿的墨 = 浅稿的纸");
        assert!(luminance(dark.paper) < 0.08, "派生出的纸面确实是深色");
        assert!(contrast(dark.accent, dark.paper) >= 4.5, "强调色在暗纸上能当小字用");
        assert!(contrast(dark.alert, dark.paper) >= 4.5, "警示色在暗纸上能当小字用");
        let p = Pal::derive(dark, Mode::Dark);
        assert!(luminance(p.paper) < 0.08);
        assert!(contrast(p.ink, p.paper) >= 7.0);
        // 深色稿反过来：深色模式原样，浅色模式互换并压深强调 / 警示
        let night = ThemeSpec::from_hex4("#1E1B18", "#E8E1D5", "#D9A441", "#E08A7A").unwrap();
        assert_eq!(custom_for_mode(night, Mode::Dark), night);
        let light = custom_for_mode(night, Mode::Light);
        assert!(luminance(light.paper) > 0.6);
        assert!(contrast(light.accent, light.paper) >= 4.5);
        assert!(contrast(light.alert, light.paper) >= 4.5);
    }
}
