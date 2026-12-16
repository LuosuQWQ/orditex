//! 主题（明暗两套）的**纯逻辑**验收。
//!
//! 截图只能证明"看着还行"，证明不了"深色下注释文字还读得出来"。
//! 所以这里算 WCAG 对比度：正文 ≥ 4.5，小字/注释 ≥ 4.5（我们的 faint 也要够）。

use std::sync::Mutex;

use egui::Color32;
use orditex_gui::config::Config;
use orditex_gui::theme::{self, Mode};

/// 主题档位是全局状态，同一进程里的测试并行跑会互相踩——用锁把它们串起来。
static SWITCH: Mutex<()> = Mutex::new(());

fn srgb_to_linear(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: egui::Color32) -> f64 {
    0.2126 * srgb_to_linear(c.r()) + 0.7152 * srgb_to_linear(c.g()) + 0.0722 * srgb_to_linear(c.b())
}

fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn with_mode<T>(m: Mode, f: impl FnOnce() -> T) -> T {
    let _guard = SWITCH.lock().unwrap_or_else(|e| e.into_inner());
    let old = theme::mode();
    theme::set_mode(m);
    let out = f();
    theme::set_mode(old);
    out
}

#[test]
fn default_is_light_and_parse_is_tolerant() {
    assert_eq!(Mode::parse("light"), Some(Mode::Light));
    assert_eq!(Mode::parse(" DARK "), Some(Mode::Dark));
    assert_eq!(Mode::parse("深色"), Some(Mode::Dark));
    assert_eq!(Mode::parse("blue"), None, "认不出的值不能瞎猜");
    assert_eq!(Mode::Light.toggled(), Mode::Dark);
    assert_eq!(Mode::Dark.toggled(), Mode::Light);
}

#[test]
fn mode_switches_tokens_and_restores() {
    // 注意：`with_mode` 里拿的是不可重入的锁，**不能在它里面再套一层**（同线程自死锁，
    // 这一条踩过一次）。要来回切就直接调 set_mode，离开作用域时 with_mode 会还原。
    with_mode(Mode::Light, || {
        assert_eq!(theme::mode(), Mode::Light);
        let light_paper = theme::paper();
        let light_ink = theme::ink();
        theme::set_mode(Mode::Dark);
        assert_eq!(theme::mode(), Mode::Dark);
        assert_ne!(theme::paper(), light_paper, "深色的纸必须换色");
        assert_ne!(theme::ink(), light_ink, "深色的字必须换色");
        assert_ne!(theme::sidebar(), light_paper, "侧栏也要跟着走");
        // 回到浅色后取值必须和进来时一模一样（不能把色板改坏）
        theme::set_mode(Mode::Light);
        assert_eq!(theme::paper(), light_paper);
        assert_eq!(theme::ink(), light_ink);
    });
}

#[test]
fn text_is_readable_in_both_themes() {
    for m in [Mode::Light, Mode::Dark] {
        with_mode(m, || {
            let paper = theme::paper();
            assert!(contrast(theme::ink(), paper) >= 7.0, "{m:?} 正文对比度太低");
            assert!(
                contrast(theme::ink_dim(), paper) >= 4.5,
                "{m:?} 次级文字（路径/行号）对比度低于 4.5"
            );
            assert!(
                contrast(theme::ink_faint(), paper) >= 4.5,
                "{m:?} 弱化文字（状态栏）对比度低于 4.5"
            );
            // 语法着色里最暗的那个也不能糊
            for (name, c) in [
                ("keyword", theme::syn_keyword()),
                ("string", theme::syn_string()),
                ("number", theme::syn_number()),
                ("function", theme::syn_function()),
                ("type", theme::syn_type()),
                ("comment", theme::syn_comment()),
            ] {
                assert!(contrast(c, paper) >= 4.5, "{m:?} 的 {name} 色调对比度不足 4.5");
            }
            // 当前行高亮压在纸面上要能看出层次，但不能盖住字
            assert!(contrast(theme::surface(), paper) < 6.0, "{m:?} 当前行高亮太抢眼");
            // 插入光标：要看得见（≥3:1 就够，它不是文字），但也不能是纯黑那种扎眼
            let caret = contrast(theme::caret(), paper);
            assert!(caret >= 3.0, "{m:?} 光标太淡，看不清（{caret:.2}）");
            assert!(theme::caret() != Color32::BLACK, "{m:?} 光标不该用纯黑");
        });
    }
}

#[test]
fn dark_and_light_palettes_cover_the_same_roles() {
    // 每个角色都得有两套值，漏一个就会出现"切到深色后某个块还是纸白"
    with_mode(Mode::Light, || {
        let light: Vec<egui::Color32> = vec![
            theme::chrome(), theme::tab_strip(), theme::sidebar(), theme::paper(),
            theme::surface(), theme::code_bg(), theme::ink(), theme::selection_wash(),
            theme::scroll_track(), theme::marker(), theme::window_edge(),
            theme::find_wash(), theme::find_current(), theme::find_edge(),
        ];
        for (i, l) in light.iter().enumerate() {
            assert!(l.a() > 0, "浅色第 {i} 个 token 是全透明的");
        }
    });
    with_mode(Mode::Dark, || {
        let dark: Vec<egui::Color32> = vec![
            theme::chrome(), theme::tab_strip(), theme::sidebar(), theme::paper(),
            theme::surface(), theme::code_bg(), theme::ink(), theme::selection_wash(),
            theme::scroll_track(), theme::marker(), theme::window_edge(),
            theme::find_wash(), theme::find_current(), theme::find_edge(),
        ];
        for (i, d) in dark.iter().enumerate() {
            assert!(d.a() > 0, "深色第 {i} 个 token 是全透明的");
        }
    });
}

#[test]
fn morandi_identifiers_stay_in_range() {
    with_mode(Mode::Dark, || {
        // 标签超过 6 个要循环取色，不能越界
        for i in 0..32 {
            let c = theme::morandi(i);
            assert!(c.a() > 0);
        }
        assert_eq!(theme::morandi(0), theme::morandi(6));
    });
}

#[test]
fn edge_colorref_is_bbggrr_of_window_edge() {
    for m in [Mode::Light, Mode::Dark] {
        with_mode(m, || {
            let c = theme::window_edge();
            let expect = ((c.b() as u32) << 16) | ((c.g() as u32) << 8) | c.r() as u32;
            assert_eq!(theme::edge_colorref(), expect, "DWM 要的是 0x00BBGGRR，别按 RGB 拼");
        });
    }
}

#[test]
fn config_keeps_known_theme_and_drops_junk() {
    let mut c = Config::default();
    assert_eq!(c.theme_mode(), Mode::Light, "空字符串 = 纸白");

    c.theme = "dark".into();
    c.sanitize();
    assert_eq!(c.theme, "dark");
    assert_eq!(c.theme_mode(), Mode::Dark);

    c.theme = "紫色".into();
    c.sanitize();
    assert_eq!(c.theme, "", "认不出的值要清掉，回默认");
    assert_eq!(c.theme_mode(), Mode::Light);
}

#[test]
fn config_json_round_trips_theme() {
    let mut c = Config::default();
    c.theme = "dark".into();
    c.zoom = 1.2;
    let s = serde_json::to_string(&c).unwrap();
    let back: Config = serde_json::from_str(&s).unwrap();
    assert_eq!(back.theme, "dark");
    // 老配置文件没有 theme 字段时不能解析失败（serde(default) 兜着）
    let old: Config = serde_json::from_str(r#"{"zoom":1.0,"hot_exit":"on_exit","autosave_secs":0,"lang":""}"#).unwrap();
    assert_eq!(old.theme, "");
    assert_eq!(old.theme_mode(), Mode::Light);
}

/// 真机验收撞到的：`config.json` 带 UTF-8 BOM（PowerShell 的 `Set-Content -Encoding UTF8`
/// 就会写 BOM，记事本也会），`serde_json` 直接报错，于是**整个配置静默失效**——
/// 用户看到的现象是"切深色没反应"。BOM 必须在解析前吃掉。
#[test]
fn config_with_bom_still_loads() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("gui-logic")
        .join("cfg-bom");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.json");

    let body = r#"{"zoom":1.3,"hot_exit":"off","autosave_secs":30,"lang":"zh","theme":"dark"}"#;
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.as_bytes());
    std::fs::write(&file, &bytes).unwrap();

    let raw = std::fs::read(&file).unwrap();
    let stripped = orditex_gui::config::strip_bom(&raw);
    let c: Config = serde_json::from_slice(stripped).unwrap();
    assert_eq!(c.theme, "dark");
    assert_eq!(c.theme_mode(), Mode::Dark);
    assert_eq!(c.zoom, 1.3);
    assert!((c.zoom - 1.3).abs() < 0.001, "其它字段也要跟着读出来，不能只救回主题");
    assert_eq!(c.autosave_secs, 30);
}
