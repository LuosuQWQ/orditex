//! 全局配置：字号、会话恢复策略、自动保存间隔。
//!
//! 放 `%LOCALAPPDATA%\lumen\config.json`——**跟机器走，不跟工程走**。
//! 工程相关的（比如 manifest）在 `.lumen/`，两者别混。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 自定义主题的四原色（`config.json` 里存 4 个 `#RRGGBB` 字符串）。
///
/// 只做数据搬运与 hex 解析；校验 / 自动修正由 `theme::set_custom` 负责。
/// 任何一个色串不合法，`to_spec()` 就返回 None（加载时静默回退到预设，不崩）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// 始终轻柔动效（仍受 LUMEN_NO_ANIM / 截图模式强制终态约束）。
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 正文字号缩放（0.8–2.0）
    pub zoom: f32,
    pub hot_exit: HotExit,
    /// 自动保存间隔（秒），0 = 关
    pub autosave_secs: u32,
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
    /// 动效偏好：`system`（默认，跟随 Windows 显示动画）/ `gentle`（始终轻柔）/ `off`（关闭即时）。旧配置缺省=跟随系统。
    pub motion: MotionPref,
    /// 欢迎页显示「最近工程」卡片（默认开；旧配置缺省开）。
    pub show_recent_projects: bool,
    /// 欢迎页显示「最近文件」卡片（默认开；旧配置缺省开）。
    pub show_recent_files: bool,
    /// 上次成功新建工程所用父目录；下次打开新建对话框优先作为默认位置，缺失/失效回退 Documents。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_new_project_parent: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            hot_exit: HotExit::OnExit,
            autosave_secs: 0,
            lang: String::new(),
            theme: String::new(),
            theme_preset: String::new(),
            theme_custom: None,
            font_cjk: String::new(),
            font_latin: String::new(),
            show_welcome: true,
            startup_mode: Some(StartupMode::Welcome),
            ime_pad: -999,
            typewriter: false,
            focus_mode: false,
            render_mode: String::new(),
            motion: MotionPref::System,
            show_recent_projects: true,
            show_recent_files: true,
            last_new_project_parent: None,
        }
    }
}

/// 应用数据目录 `<LOCALAPPDATA>\lumen`，带兜底。
///
/// 为什么需要兜底：`LOCALAPPDATA` 不是每个进程环境里都有（服务、精简 shell、
/// 从某些自动化工具里拉起来的进程都可能没有）。拿不到时退回
/// `%USERPROFILE%\AppData\Local`，再不行就当它不存在。
///
/// 这个 bug 是真撞出来的：测试脚本里 `LOCALAPPDATA` 为空 → 配置文件、GUI 状态文件
/// 全都不落盘，看起来像"配置不生效"。
pub fn appdata_dir() -> Option<PathBuf> {
    if let Some(base) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(base).join("lumen"));
    }
    let profile = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(profile).join("AppData").join("Local").join("lumen"))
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
            // （真机验收撞到过：%LOCALAPPDATA%\lumen 建不出来，提示里一个路径都没有）
            std::fs::create_dir_all(dir).map_err(|e| {
                std::io::Error::new(e.kind(), format!("{}: {e}", dir.display()))
            })?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // 原子写：`std::fs::write` 直写的话，断电/崩溃会留下半截 JSON，
        // 下次 load 解析失败 → 主题/字号/字体/自动保存**全部静默回默认**（静态审读 ST-11）。
        lumen_store::write_atomic(&p, &bytes).map_err(|e| {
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
    pub fn sanitize(&mut self) {
        if !(-200..=200).contains(&self.ime_pad) {
            self.ime_pad = -999;
        }
        if crate::theme::Mode::parse(&self.theme).is_none() {
            self.theme.clear();
        }
        // 预设 id：认不出就清空（= 默认蓝黑），不因为手改坏配置就换到没见过的主题
        let pid = self.theme_preset.trim().to_string();
        if pid.is_empty() || crate::theme::preset_by_id(&pid).is_none() {
            self.theme_preset.clear();
        } else {
            self.theme_preset = pid;
        }
        // 自定义四色：任一个 hex 非法就整组丢掉，回退到预设
        if self.theme_custom.as_ref().map(|c| !c.is_valid()).unwrap_or(false) {
            self.theme_custom = None;
        }
        if !(0.6..=2.5).contains(&self.zoom) || self.zoom.is_nan() {
            self.zoom = 1.0;
        }
    }
}
