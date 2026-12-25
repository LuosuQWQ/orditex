//! F-43 P1：四原色 → 派生一切（docs/43 §2 / §5）。
//!
//! 两层验收：
//! 1. 纯逻辑：6 预设 × 2 模式全部过护栏；派生角色逐项等于公式；对比度实测值打印并断言。
//! 2. 全局状态：默认=宣纸·蓝黑；切预设 / 切自定义 / 切深浅；config → startup 生效。
//!    全局状态是进程级单例，改动它的用例都用 `SWITCH` 串行，进出都还原默认。

use std::sync::Mutex;

use egui::Color32;
use orditex_gui::config::{Config, ThemeCustom};
use orditex_gui::theme::{self, Mode, Pal, ThemeSpec};

static SWITCH: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    SWITCH.lock().unwrap_or_else(|e| e.into_inner())
}

fn reset_theme() {
    let _ = theme::set_preset(theme::DEFAULT_PRESET);
    theme::set_mode(Mode::Light);
}

fn spec(p: &str, i: &str, a: &str, l: &str) -> ThemeSpec {
    ThemeSpec::from_hex4(p, i, a, l).expect("test hex must parse")
}

// ==================================================================== 1. 纯逻辑：预设 × 模式

#[test]
fn presets_have_the_documented_ids_names_and_six_cards() {
    let ps = theme::presets();
    assert_eq!(ps.len(), 6);
    let ids: Vec<&str> = ps.iter().map(|p| p.id).collect();
    assert_eq!(ids, ["xuanzhi-lanhei", "yedu-dengxia", "qingci", "niupi-qianbi", "baizhi-heimo", "yuanzhi-zheshi"]);
    let zh: Vec<&str> = ps.iter().map(|p| p.name_zh).collect();
    assert_eq!(zh, ["宣纸·蓝黑", "夜读·灯下", "青瓷", "牛皮·铅笔", "白纸·黑墨", "原稿·赭石"]);
    for p in ps {
        assert!(!p.name_en.is_empty(), "{} 缺英文名", p.id);
        assert!(!p.blurb_zh.is_empty(), "{} 缺气质一句", p.id);
        assert!(p.light.paper != p.dark.paper, "{} 的浅/深纸色应不同", p.id);
        assert_eq!(theme::preset_by_id(p.id).map(|x| x.id), Some(p.id));
        assert_eq!(theme::preset_by_id("no-such-preset").map(|x| x.id), None);
    }
    assert_eq!(theme::DEFAULT_PRESET, "xuanzhi-lanhei");
    // 默认预设的 8 个值就是用户拍板的蓝黑（浅 / 深）
    let d = theme::preset_by_id(theme::DEFAULT_PRESET).unwrap();
    assert_eq!(d.light.to_hex(), ["#FBF8F3", "#2A241E", "#2F5573", "#8E443D"]);
    assert_eq!(d.dark.to_hex(), ["#1E1B18", "#E8E1D5", "#8FB4D0", "#E08A7A"]);
}

#[test]
fn six_presets_two_modes_pass_guardrails_and_formulas() {
    let white = Color32::WHITE;
    for preset in theme::presets() {
        for m in [Mode::Light, Mode::Dark] {
            let s = preset.spec(m);
            let p = Pal::derive(s, m);

            // ---- 护栏校验：预设必须零警告、零修正 ----
            let check = theme::validate(s, m);
            assert!(
                check.warnings.is_empty() && check.adjusted.is_none() && check.ok(),
                "预设 {} {m:?} 必须原样通过 validate：warnings={:?} adjusted={:?}",
                preset.id, check.warnings, check.adjusted.map(|x| x.to_hex())
            );

            // ---- 派生公式（docs/43 §2）----
            assert_eq!(p.paper, s.paper);
            assert_eq!(p.ink, s.ink);
            assert_eq!(p.accent, s.accent);
            assert_eq!(p.danger, s.alert, "danger 是 alert 的别名");
            assert_eq!(p.surface, theme::mix(s.paper, s.ink, 0.04), "{} {m:?} surface", preset.id);
            assert_eq!(p.sidebar, theme::mix(s.paper, s.ink, 0.06), "{} {m:?} sidebar", preset.id);
            assert_eq!(p.surface_2, theme::mix(s.paper, s.ink, 0.08), "{} {m:?} surface_2", preset.id);
            assert_eq!(p.chrome, theme::mix(s.paper, s.ink, 0.12), "{} {m:?} chrome", preset.id);
            assert_eq!(p.ink_dim, theme::mix(s.ink, s.paper, 0.24), "{} {m:?} ink_dim", preset.id);
            assert_eq!(p.accent_sel, theme::mix(s.paper, s.accent, 0.14), "{} {m:?} accent_sel", preset.id);
            assert_eq!(p.accent_wash, theme::mix(s.paper, s.accent, 0.07), "{} {m:?} accent_wash", preset.id);
            assert_eq!(p.selection_wash, theme::mix(s.paper, s.accent, 0.18), "{} {m:?} selection_wash", preset.id);
            assert_eq!(p.alert_wash, theme::mix(s.paper, s.alert, 0.10), "{} {m:?} alert_wash", preset.id);
            assert_eq!(p.scroll_thumb, theme::mix(s.ink, s.paper, 0.40), "{} {m:?} scroll_thumb", preset.id);
            assert_eq!(p.scroll_thumb_hot, theme::mix(s.ink, s.paper, 0.22), "{} {m:?} scroll_thumb_hot", preset.id);
            assert_eq!(p.caret, s.accent, "{} {m:?} caret 用 accent", preset.id);
            assert_eq!(p.scrim.a(), 89, "{} {m:?} scrim = ink 35% alpha", preset.id);
            // ink_faint 从 38% 起、向 ink 收拢到过线；绝不比 ink_dim 更强，也不弱于纸面 4.5
            let faint = p.ink_faint;
            assert!(theme::contrast(faint, p.paper) >= 4.5, "{} {m:?} ink_faint 纸面对比度不足", preset.id);
            assert!(theme::luminance(faint) != theme::luminance(p.paper));
            // 每个旧角色都有值（alpha > 0）；标签色 6 个都能循环取
            for (name, c) in [
                ("chrome", p.chrome), ("tab_strip", p.tab_strip), ("tab_hover", p.tab_hover),
                ("sidebar", p.sidebar), ("row_active", p.row_active), ("hover", p.hover),
                ("paper", p.paper), ("surface", p.surface), ("surface_2", p.surface_2), ("code_bg", p.code_bg),
                ("ink", p.ink), ("caret", p.caret), ("line_soft", p.line_soft), ("ink_dim", p.ink_dim),
                ("ink_faint", p.ink_faint), ("selection_wash", p.selection_wash), ("scrim", p.scrim),
                ("spell_underline", p.spell_underline), ("scroll_thumb", p.scroll_thumb),
                ("scroll_thumb_hot", p.scroll_thumb_hot), ("scroll_track", p.scroll_track),
                ("danger_soft", p.danger_soft), ("danger", p.danger), ("alert_wash", p.alert_wash),
                ("marker", p.marker), ("window_edge", p.window_edge),
                ("find_wash", p.find_wash), ("find_current", p.find_current), ("find_edge", p.find_edge),
                ("syn_keyword", p.syn_keyword), ("syn_string", p.syn_string), ("syn_number", p.syn_number),
                ("syn_function", p.syn_function), ("syn_type", p.syn_type), ("syn_comment", p.syn_comment),
                ("accent", p.accent), ("accent_sel", p.accent_sel), ("accent_wash", p.accent_wash),
                ("line", p.line), ("line_strong", p.line_strong),
            ] {
                assert!(c.a() > 0, "{} {m:?} 角色 {name} 是全透明", preset.id);
            }
            for i in 0..12 {
                assert!(p.morandi[i % 6].a() > 0, "{} {m:?} morandi({i}) 应循环有值", preset.id);
            }

            // ---- 对比度实测（打印 + 断言）----
            let ink_paper = theme::contrast(p.ink, p.paper);
            let dim_paper = theme::contrast(p.ink_dim, p.paper);
            let dim_surface = theme::contrast(p.ink_dim, p.surface);
            let dim_sidebar = theme::contrast(p.ink_dim, p.sidebar);
            let acc_paper = theme::contrast(p.accent, p.paper);
            let acc_surface = theme::contrast(p.accent, p.surface);
            let acc_sidebar = theme::contrast(p.accent, p.sidebar);
            let alert_paper = theme::contrast(p.danger, p.paper);
            let alert_surface = theme::contrast(p.danger, p.surface);
            let white_danger = theme::contrast(white, p.danger_soft);
            let marker_paper = theme::contrast(p.marker, p.paper);
            let caret_paper = theme::contrast(p.caret, p.paper);
            let thumb_track = theme::contrast(p.scroll_thumb, p.scroll_track);
            let hot_track = theme::contrast(p.scroll_thumb_hot, p.scroll_track);
            let acc_alert_dist = theme::rgb_distance(p.accent, p.danger);

            assert!(ink_paper >= 7.0, "{} {m:?} ink/paper {ink_paper:.2} < 7", preset.id);
            for (tag, r) in [("paper", dim_paper), ("surface", dim_surface), ("sidebar", dim_sidebar)] {
                assert!(r >= 4.5, "{} {m:?} ink_dim/{tag} {r:.2} < 4.5", preset.id);
            }
            for (tag, r) in [("paper", acc_paper), ("surface", acc_surface), ("sidebar", acc_sidebar)] {
                assert!(r >= 4.5, "{} {m:?} accent/{tag} {r:.2} < 4.5", preset.id);
            }
            assert!(alert_paper >= 4.5, "{} {m:?} alert/paper {alert_paper:.2} < 4.5", preset.id);
            assert!(alert_surface >= 4.5, "{} {m:?} alert/surface {alert_surface:.2} < 4.5", preset.id);
            assert!(acc_alert_dist >= 40.0, "{} {m:?} accent 与 alert 太近：{acc_alert_dist:.1}", preset.id);
            assert!(white_danger >= 4.5, "{} {m:?} 白字压在 danger_soft 上只有 {white_danger:.2}", preset.id);
            assert!(marker_paper >= 3.0, "{} {m:?} marker/paper {marker_paper:.2} < 3", preset.id);
            assert!(caret_paper >= 3.0, "{} {m:?} caret/paper {caret_paper:.2} < 3", preset.id);
            assert!(thumb_track >= 3.0, "{} {m:?} thumb/track {thumb_track:.2} < 3", preset.id);
            assert!(hot_track >= 3.0, "{} {m:?} thumb_hot/track {hot_track:.2} < 3", preset.id);

            // ink 在所有面上；淡字在常驻的四个底上；危险字在纸/浮层/侧栏上
            for (tag, bg) in [
                ("paper", p.paper), ("surface", p.surface), ("chrome", p.chrome), ("tab_strip", p.tab_strip),
                ("sidebar", p.sidebar), ("row_active", p.row_active), ("hover", p.hover),
                ("surface_2", p.surface_2), ("accent_sel", p.accent_sel),
            ] {
                let r = theme::contrast(p.ink, bg);
                assert!(r >= 4.5, "{} {m:?} ink/{tag} {r:.2} < 4.5", preset.id);
            }
            for (tag, bg) in [
                ("paper", p.paper), ("sidebar", p.sidebar), ("surface", p.surface),
                ("surface_2", p.surface_2), ("accent_sel", p.accent_sel),
            ] {
                let r = theme::contrast(p.ink_faint, bg);
                assert!(r >= 4.5, "{} {m:?} ink_faint/{tag} {r:.2} < 4.5", preset.id);
            }
            for (tag, bg) in [("paper", p.paper), ("surface", p.surface), ("sidebar", p.sidebar)] {
                let r = theme::contrast(p.danger, bg);
                assert!(r >= 4.5, "{} {m:?} danger/{tag} {r:.2} < 4.5", preset.id);
            }
            // 语法着色是可选扩展，但默认值在每套预设的纸上都要读得清（derive 只做保底微调）
            for (tag, c) in [
                ("keyword", p.syn_keyword), ("string", p.syn_string), ("number", p.syn_number),
                ("function", p.syn_function), ("type", p.syn_type), ("comment", p.syn_comment),
            ] {
                let r = theme::contrast(c, p.paper);
                assert!(r >= 4.5, "{} {m:?} syn_{tag} 在纸上只有 {r:.2}", preset.id);
            }
            // 相邻面色阶可见
            for (na, a, nb, b) in [
                ("paper", p.paper, "surface", p.surface),
                ("surface", p.surface, "surface_2", p.surface_2),
                ("surface_2", p.surface_2, "chrome", p.chrome),
            ] {
                let d = theme::rgb_distance(a, b);
                assert!(d >= 6.0, "{} {m:?} {na}/{nb} 阶差 {d:.1} 太小", preset.id);
            }

            println!(
                "{:<15} {:<5} ink/paper={:5.2} ink_dim/paper={:4.2} ink_dim/surface={:4.2} ink_dim/sidebar={:4.2} accent/paper={:4.2} accent/surface={:4.2} accent/sidebar={:4.2} alert/paper={:4.2} alert/surface={:4.2} white/danger_soft={:4.2} marker/paper={:4.2} caret/paper={:4.2} thumb/track={:4.2} accent~alert dist={:5.1}",
                preset.id, m.as_str(), ink_paper, dim_paper, dim_surface, dim_sidebar, acc_paper, acc_surface, acc_sidebar, alert_paper, alert_surface, white_danger, marker_paper, caret_paper, thumb_track, acc_alert_dist
            );
        }
    }
}

#[test]
fn tokens_stay_the_eight_contract_names_and_morandi_cycles() {
    let names: Vec<&str> = theme::tokens().iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["paper", "surface", "surface_2", "hover", "accent_sel", "ink", "ink_dim", "ink_faint"]);
    assert_eq!(theme::morandi(0), theme::morandi(6));
    for i in 0..20 {
        assert!(theme::morandi(i).a() > 0);
    }
}

// ==================================================================== 2. 全局状态

#[test]
fn default_is_pristine_xuanzhi_lanhei_light_then_switches_and_restores() {
    let _g = lock();
    // 所有会改全局状态的用例离开时都还原默认；这里不再 reset，直接验证"开箱默认"
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "不配主题时必须默认宣纸·蓝黑");
    assert_eq!(theme::mode(), Mode::Light);
    let xuan = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    assert_eq!(theme::current_spec(), xuan);
    assert_eq!(theme::paper(), xuan.paper);
    assert_eq!(theme::ink(), xuan.ink);
    assert_eq!(theme::accent(), xuan.accent);
    assert_eq!(theme::danger(), xuan.alert);
    assert_eq!(theme::alert(), xuan.alert, "alert() 是 danger 的新名，同值");
    // 全局取色函数 = 默认 spec 的派生值
    let p = Pal::derive(xuan, Mode::Light);
    assert_eq!(theme::surface(), p.surface);
    assert_eq!(theme::chrome(), p.chrome);
    assert_eq!(theme::sidebar(), p.sidebar);
    assert_eq!(theme::accent_sel(), p.accent_sel);
    assert_eq!(theme::alert_wash(), p.alert_wash);
    // tokens 的 8 个值与派生色板一一对应
    for ((n, c), expect) in theme::tokens().into_iter().zip([
        p.paper, p.surface, p.surface_2, p.hover, p.accent_sel, p.ink, p.ink_dim, p.ink_faint,
    ]) {
        assert_eq!(c, expect, "token {n} 必须取派生值");
    }
    assert_eq!(theme::shadow(), Color32::from_rgba_unmultiplied(xuan.ink.r(), xuan.ink.g(), xuan.ink.b(), 46));
    assert_eq!(theme::edge_colorref(), ((p.window_edge.b() as u32) << 16) | ((p.window_edge.g() as u32) << 8) | p.window_edge.r() as u32);

    // ---- 切到白纸·黑墨：角色 / current_spec 变，preset_id 跟着变 ----
    assert!(theme::set_preset("baizhi-heimo"));
    assert_eq!(theme::preset_id(), "baizhi-heimo");
    let bai = spec("#FFFFFF", "#1A1A1A", "#3E5F8A", "#B23A2E");
    assert_eq!(theme::current_spec(), bai);
    assert_eq!(theme::paper(), Color32::WHITE);
    assert_eq!(theme::accent(), bai.accent);
    assert_eq!(theme::surface(), theme::mix(bai.paper, bai.ink, 0.04));
    let baizhi_light_paper = theme::paper();
    let baizhi_light_accent = theme::accent();

    // ---- 未知 id：false 且状态一点不变 ----
    let before_id = theme::preset_id();
    let before_spec = theme::current_spec();
    let before_paper = theme::paper();
    assert!(!theme::set_preset("nope"));
    assert!(!theme::set_preset("xuanzhi_lanhei"), "不许把近似拼写猜成别的预设");
    assert_eq!(theme::preset_id(), before_id);
    assert_eq!(theme::current_spec(), before_spec);
    assert_eq!(theme::paper(), before_paper);

    // ---- 同预设切深色：自动换深色 spec；预设 id 不变 ----
    theme::set_mode(Mode::Dark);
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(theme::preset_id(), "baizhi-heimo");
    let bai_dark = spec("#151413", "#ECE9E3", "#8FB0D6", "#E07A6E");
    assert_eq!(theme::current_spec(), bai_dark);
    assert_ne!(theme::paper(), baizhi_light_paper);
    assert_ne!(theme::accent(), baizhi_light_accent);
    assert_eq!(theme::paper(), bai_dark.paper);
    assert_eq!(theme::ink(), bai_dark.ink);
    assert_eq!(theme::surface(), theme::mix(bai_dark.paper, bai_dark.ink, 0.04));

    // ---- 切回浅色：原样恢复 ----
    theme::set_mode(Mode::Light);
    assert_eq!(theme::preset_id(), "baizhi-heimo");
    assert_eq!(theme::current_spec(), bai);
    assert_eq!(theme::paper(), baizhi_light_paper);
    assert_eq!(theme::accent(), baizhi_light_accent);

    // ---- 空 id 视为默认（docs/43 §5：theme_preset 空 = DEFAULT）；再回默认 ----
    assert!(theme::set_preset(""));
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::current_spec(), xuan);
    reset_theme();
}

#[test]
fn custom_is_validated_auto_adjusted_and_applied() {
    let _g = lock();
    reset_theme();

    // ---- 低对比 accent：validate 给修正候选，set_custom 采用它 ----
    let low = spec("#FBF8F3", "#2A241E", "#B8C8E8", "#8E443D");
    assert!(theme::contrast(low.accent, low.paper) < 2.0, "前提：这个 accent 很淡");
    let report = theme::validate(low, Mode::Light);
    let fixed = report.adjusted.expect("低对比 accent 必须给出 adjusted");
    assert!(!report.warnings.is_empty());
    assert!(report.warnings.iter().any(|w| w.contains("accent")), "报告要点名 accent：{:?}", report.warnings);
    assert!(fixed.accent != low.accent);
    assert_eq!(fixed.paper, low.paper);
    assert_eq!(fixed.ink, low.ink);
    assert_eq!(fixed.alert, low.alert);
    let fixed_pal = Pal::derive(fixed, Mode::Light);
    for bg in [fixed.paper, fixed_pal.surface, fixed_pal.sidebar] {
        assert!(theme::contrast(fixed.accent, bg) >= 4.5, "adjusted 的 accent 必须过线");
    }

    // 自动修正只存在于纯函数 validate（advisory）；真正应用时用户颜色原样生效。
    let applied_report = theme::set_custom(low);
    assert!(applied_report.ok(), "set_custom must not emit adjustment/warning");
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), low, "生效的是用户原始四原色");
    assert_eq!(theme::accent(), low.accent);
    assert_eq!(theme::paper(), low.paper);

    // 自定义下切深浅（v0.1.2 规格变更）：仍是 custom，存下来的四原色不变；
    // 但浅色稿切到深色时必须按朝向派生暗稿（纸墨互换，强调/警示提到在暗纸上可读），
    // 不能沿用浅色纸——否则深色模式对自定义/用户预设完全无效。
    theme::set_mode(Mode::Dark);
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), low, "存下来的四原色不变");
    assert_eq!(theme::paper(), low.ink, "深色模式的纸 = 浅色稿的墨");
    assert_ne!(theme::paper(), low.paper, "深色模式必须真的变深");
    assert!(theme::contrast(theme::accent(), theme::paper()) >= 4.5, "强调色在新纸上可读");
    assert!(theme::contrast(theme::alert(), theme::paper()) >= 4.5, "警示色在新纸上可读");
    assert_ne!(theme::alert(), low.alert, "暗底上不够读的警示色会被提到 4.5:1");
    // 切回浅色：用户原样四色（过淡的 accent 仍原样生效，verbatim 承诺只在原朝向成立）
    theme::set_mode(Mode::Light);
    assert_eq!(theme::paper(), low.paper);
    assert_eq!(theme::accent(), low.accent);
    // 未知 id 不能把自定义顶掉
    assert!(!theme::set_preset("nope"));
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), low);
    theme::set_mode(Mode::Light);

    // ---- 合法的深色四原色：深色档原样零警告生效；浅色档按朝向派生出浅稿（v0.1.2 规格变更）----
    let dark_spec = spec("#1E1B18", "#E8E1D5", "#8FB4D0", "#E08A7A");
    let r2 = theme::set_custom(dark_spec);
    assert!(r2.ok(), "合格的深色四原色不该被改：{:?}", r2.warnings);
    assert_eq!(r2.adjusted, None);
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), dark_spec, "存下来的仍是用户那组深色四原色");
    // 此刻仍是 Light 档：派生浅稿（纸 = 原来的墨），正文对比度仍 ≥ 7:1
    assert_eq!(theme::paper(), dark_spec.ink, "浅色模式的纸 = 深色稿的墨");
    assert_eq!(theme::ink(), dark_spec.paper, "浅色模式的墨 = 深色稿的纸");
    assert!(theme::contrast(theme::ink(), theme::paper()) >= 7.0);
    assert!(theme::contrast(theme::accent(), theme::paper()) >= 4.5);
    assert!(theme::contrast(theme::alert(), theme::paper()) >= 4.5);
    // 切到深色档：原样用用户的深色四色
    theme::set_mode(Mode::Dark);
    assert_eq!(theme::paper(), dark_spec.paper);
    assert_eq!(theme::ink(), dark_spec.ink);
    assert_eq!(theme::accent(), dark_spec.accent);
    theme::set_mode(Mode::Light);

    // ---- 选回预设：自定义被清掉 ----
    assert!(theme::set_preset("qingci"));
    assert_eq!(theme::preset_id(), "qingci");
    assert_eq!(theme::custom_spec(), None);
    assert_eq!(theme::current_spec(), theme::preset_by_id("qingci").unwrap().light);
    reset_theme();
    assert_eq!(theme::custom_spec(), None);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
}

#[test]
fn custom_with_already_good_colors_is_not_rewritten() {
    let _g = lock();
    reset_theme();
    let good = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    let r = theme::set_custom(good);
    assert!(r.ok(), "合格自定义应零警告、无 adjusted：{:?}", r.warnings);
    assert_eq!(theme::current_spec(), good);
    reset_theme();
}

// ==================================================================== 3. 非法 hex / config 兼容

#[test]
fn invalid_hex_parses_to_none_and_never_panics() {
    for bad in ["", "#", "#FFF", "#GGGGGG", "#12345", "#1234567", "rgb(1,2,3)", "  ", "#FBF8F3 "] {
        if bad == "#FBF8F3 " { continue; } // 后面的 trim 语义单独测
        assert!(theme::parse_hex(bad).is_none(), "非法色 {bad:?} 必须是 None");
    }
    assert!(theme::parse_hex("  #fbf8f3  ").is_some(), "允许前后空白与大小写");
    assert!(ThemeSpec::from_hex("#FBF8F3").is_none(), "只有 1 个色不够");
    assert!(ThemeSpec::from_hex("#FBF8F3,#2A241E,#2F5573").is_none());
    assert!(ThemeSpec::from_hex("#FBF8F3,#2A241E,#2F5573,#8E443D,#000000").is_none());
    assert!(ThemeSpec::from_hex("#FBF8F3,#2A241E,#2F5573,#ZZZZZZ").is_none());
    let c = ThemeCustom { paper: "#FBF8F3".into(), ink: "#2A241E".into(), accent: "#2F5573".into(), alert: "oops".into() };
    assert!(c.to_spec().is_none(), "一个色非法整组 None");
    assert!(!c.is_valid());
    let good = ThemeCustom::from_spec(spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D"));
    assert_eq!(good.to_spec(), Some(spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D")));
}

#[test]
fn config_old_json_loads_and_new_fields_round_trip() {
    // 旧配置（没有 theme_preset / theme_custom）读取正常，默认值对
    let old: Config = serde_json::from_str(r#"{"zoom":1.2,"hot_exit":"off","autosave_secs":30,"lang":"zh","theme":"dark"}"#).unwrap();
    assert_eq!(old.theme_preset, "", "旧配置缺 theme_preset = 空 = 默认蓝黑");
    assert_eq!(old.theme_custom, None);
    assert_eq!(old.theme_mode(), Mode::Dark);
    assert_eq!(old.zoom, 1.2);
    let empty: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.theme_preset, "");
    assert_eq!(empty.theme_custom, None);
    assert_eq!(empty.theme_mode(), Mode::Light);
    let d = Config::default();
    assert_eq!(d.theme_preset, "");
    assert_eq!(d.theme_custom, None);

    // 新字段 round-trip
    let mut c = Config::default();
    c.theme = "dark".into();
    c.theme_preset = "qingci".into();
    let s = serde_json::to_string(&c).unwrap();
    assert!(s.contains("\"theme_preset\":\"qingci\""));
    assert!(!s.contains("theme_custom"), "None 时不写 theme_custom：{s}");
    let back: Config = serde_json::from_str(&s).unwrap();
    assert_eq!(back.theme, "dark");
    assert_eq!(back.theme_preset, "qingci");
    assert_eq!(back.theme_custom, None);
    assert_eq!(back.theme_mode(), Mode::Dark);

    let custom_spec = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    let mut c2 = Config::default();
    c2.theme_custom = Some(ThemeCustom::from_spec(custom_spec));
    let s2 = serde_json::to_string(&c2).unwrap();
    assert!(s2.contains("\"theme_custom\""));
    for key in ["paper", "ink", "accent", "alert"] {
        assert!(s2.contains(&format!("\"{key}\":\"#")), "序列化里应有 {key} 的 #RRGGBB：{s2}");
    }
    let back2: Config = serde_json::from_str(&s2).unwrap();
    assert_eq!(back2.theme_custom.as_ref().and_then(|x| x.to_spec()), Some(custom_spec));

    // sanitize：认不出的预设清空；合法预设去空白保留；非法自定义整组丢掉
    let mut c3 = Config::default();
    c3.theme_preset = "  qingci  ".into();
    c3.theme_custom = Some(ThemeCustom::from_spec(custom_spec));
    c3.sanitize();
    assert_eq!(c3.theme_preset, "qingci");
    assert!(c3.theme_custom.is_some());
    c3.theme_preset = "not-a-preset".into();
    c3.theme_custom = Some(ThemeCustom { paper: "#FBF8F3".into(), ink: "bad".into(), accent: "#2F5573".into(), alert: "#8E443D".into() });
    c3.sanitize();
    assert_eq!(c3.theme_preset, "", "认不出的预设 = 清空回默认");
    assert_eq!(c3.theme_custom, None, "非法自定义整组丢掉");
}

// ==================================================================== 4. config → 启动路径（app 里那一行调用本函数）

fn cfg(json: &str) -> Config {
    let mut c: Config = serde_json::from_str(json).unwrap();
    c.sanitize();
    c
}

/// 模拟 `OrditexApp::new` 的启动顺序：先按 config.theme 定深浅，再 `theme::apply_config`。
fn boot_with(json: &str) -> Config {
    let c = cfg(json);
    theme::set_mode(c.theme_mode());
    theme::apply_config(&c);
    c
}

#[test]
fn startup_with_qingci_preset_selects_it() {
    let _g = lock();
    reset_theme();
    let _c = boot_with(r#"{"theme":"light","theme_preset":"qingci"}"#);
    assert_eq!(theme::preset_id(), "qingci");
    assert_eq!(theme::mode(), Mode::Light);
    let q = theme::preset_by_id("qingci").unwrap();
    assert_eq!(theme::current_spec(), q.light);
    assert_eq!(theme::paper(), q.light.paper);
    assert_eq!(theme::accent(), q.light.accent);
    assert_eq!(theme::surface(), theme::mix(q.light.paper, q.light.ink, 0.04));
    reset_theme();
}

#[test]
fn startup_without_preset_uses_xuanzhi_and_dark_mode_takes_dark_four_colors() {
    let _g = lock();
    reset_theme();
    // theme:"dark" + 无 theme_preset → 深色蓝黑
    let _c = boot_with(r#"{"theme":"dark"}"#);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::mode(), Mode::Dark);
    let d = theme::preset_by_id(theme::DEFAULT_PRESET).unwrap().dark;
    assert_eq!(theme::current_spec(), d);
    assert_eq!(theme::paper(), d.paper);
    assert_eq!(theme::ink(), d.ink);
    assert_eq!(theme::accent(), d.accent);
    assert_eq!(theme::danger(), d.alert);
    assert_eq!(theme::paper(), spec("#1E1B18", "#E8E1D5", "#8FB4D0", "#E08A7A").paper);
    // 默认（无 theme）浅色 → 浅色蓝黑
    let _c2 = boot_with("{}");
    assert_eq!(theme::mode(), Mode::Light);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::current_spec(), theme::preset_by_id(theme::DEFAULT_PRESET).unwrap().light);
    assert_eq!(theme::paper(), spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D").paper);
    // theme:"dark" + 夜读·灯下 → 它的深色四原色（琥珀 accent）
    let _c3 = boot_with(r#"{"theme":"dark","theme_preset":"yedu-dengxia"}"#);
    assert_eq!(theme::preset_id(), "yedu-dengxia");
    assert_eq!(theme::mode(), Mode::Dark);
    let y = theme::preset_by_id("yedu-dengxia").unwrap();
    assert_eq!(theme::current_spec(), y.dark);
    assert_eq!(theme::accent(), spec("#1E1B18", "#E8E1D5", "#D9A441", "#E08A7A").accent);
    // 未知预设 → 回默认蓝黑，不崩
    let _c4 = boot_with(r#"{"theme":"light","theme_preset":"no-such-preset"}"#);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::current_spec(), theme::preset_by_id(theme::DEFAULT_PRESET).unwrap().light);
    reset_theme();
}

#[test]
fn startup_custom_four_colors_override_preset_and_get_adjusted() {
    let _g = lock();
    reset_theme();
    // 合法自定义 + 同时给了 preset：自定义优先（预设与自定义二选一）
    let custom_json = r##"{"theme":"light","theme_preset":"qingci","theme_custom":{"paper":"#FBF8F3","ink":"#2A241E","accent":"#2F5573","alert":"#8E443D"}}"##;
    let _c = boot_with(custom_json);
    assert_eq!(theme::preset_id(), "custom", "theme_custom 存在时优先于 theme_preset");
    let want = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    assert_eq!(theme::current_spec(), want);
    assert_eq!(theme::paper(), want.paper);
    assert_eq!(theme::accent(), want.accent);

    // 低对比自定义：启动时校验/自动修正后生效，过线
    let low_json = r##"{"theme":"light","theme_custom":{"paper":"#FBF8F3","ink":"#2A241E","accent":"#B8C8E8","alert":"#8E443D"}}"##;
    let low = spec("#FBF8F3", "#2A241E", "#B8C8E8", "#8E443D");
    let _c2 = boot_with(low_json);
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), low, "startup must keep the user's saved low-contrast custom colors verbatim");
    assert_eq!(theme::accent(), low.accent, "low-contrast accent is allowed; no auto adjustment");

    // 自定义里有非法 hex：整组忽略，回退到 theme_preset（qingci）
    let bad_json = r##"{"theme":"light","theme_preset":"qingci","theme_custom":{"paper":"#FBF8F3","ink":"#2A241E","accent":"oops","alert":"#8E443D"}}"##;
    let _c3 = boot_with(bad_json);
    assert_eq!(theme::preset_id(), "qingci", "非法自定义应被忽略并回退预设");
    assert_eq!(theme::current_spec(), theme::preset_by_id("qingci").unwrap().light);

    // 非法自定义 + 空预设 → 默认蓝黑
    let bad_only = r##"{"theme":"light","theme_custom":{"paper":"#FBF8F3","ink":"#2A241E","accent":"#XYZXYZ","alert":"#8E443D"}}"##;
    let _c4 = boot_with(bad_only);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::current_spec(), theme::preset_by_id(theme::DEFAULT_PRESET).unwrap().light);
    reset_theme();
}

#[test]
fn app_startup_wires_apply_config_after_mode_and_before_apply() {
    // OrditexApp::new 需要 eframe::CreationContext（私有窗口句柄字段）与真实 GL 环境，不能无头构造；
    // 这里静态锁定 app.rs 里的锚定接线顺序：set_mode → apply_config → apply。
    let src = include_str!("../src/app.rs");
    let mode_at = src
        .find("theme::set_mode(theme_arg.unwrap_or_else(|| config.theme_mode()));")
        .expect("app.rs 启动处应有 theme::set_mode(...)");
    let cfg_at = src
        .find("theme::apply_config(&config);")
        .expect("app.rs 启动处必须调用 theme::apply_config(&config)（docs/43 P1 接线）");
    let apply_at = src
        .find("theme::apply(&cc.egui_ctx);")
        .expect("app.rs 启动处应有 theme::apply(&cc.egui_ctx)");
    assert!(mode_at < cfg_at, "先定深浅档，再应用预设/自定义四原色");
    assert!(cfg_at < apply_at, "apply_config 必须在 theme::apply 之前：否则首帧还是旧预设");
    assert!(cfg_at - mode_at < 400, "接线应紧邻 set_mode，别漂到别的函数里");
}
// ==================================================================== 6. P2/P5 加法：英文气质句 + 结构化 ThemeIssue（2026-12-15，与 f43_kit 同批）

#[test]
fn presets_all_carry_an_english_blurb_for_appearance_cards() {
    let _g = lock();
    for p in theme::presets() {
        assert!(!p.blurb_en.trim().is_empty(), "预设 {} 缺 blurb_en（P5 英文色卡）", p.id);
        assert!(!p.name_en.trim().is_empty(), "预设 {} 缺 name_en", p.id);
        assert!(
            !p.blurb_en.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
            "blurb_en 不能夹中文：{} → {}",
            p.id,
            p.blurb_en
        );
        assert_ne!(p.blurb_en, p.blurb_zh, "blurb_en 应是英文气质句，不是中文原样");
    }
}

#[test]
fn clean_presets_and_good_custom_have_empty_issues() {
    let _g = lock();
    for p in theme::presets() {
        for m in [Mode::Light, Mode::Dark] {
            let c = theme::validate(p.spec(m), m);
            assert!(c.issues.is_empty(), "预设 {} {m:?} 不该有结构化问题：{:?}", p.id, c.issues);
            assert!(c.warnings.is_empty());
            assert_eq!(c.adjusted, None);
        }
    }
    let good = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    let c = theme::validate(good, Mode::Light);
    assert!(c.ok());
    assert!(c.issues.is_empty());
}

#[test]
fn low_contrast_accent_reports_structured_issue_with_worst_ratio_and_adjusted_colors() {
    let _g = lock();
    let low = spec("#FBF8F3", "#2A241E", "#B8C8E8", "#8E443D");
    let r = theme::validate(low, Mode::Light);
    let fixed = r.adjusted.expect("低对比 accent 应给 adjusted");
    // 旧字段/旧文案保持
    assert!(r.warnings.iter().any(|w| w.contains("accent")), "旧 warnings 文案保持：{:?}", r.warnings);
    assert_eq!(r.issues.len(), r.warnings.len(), "issues 与 warnings 一一对应、同顺序");
    // 新结构：点名 AccentContrast，ratio_bp 取 paper/surface/sidebar 三块底里最差的那个 ×100
    let pal = Pal::derive(low, Mode::Light);
    let worst = theme::contrast(low.accent, low.paper)
        .min(theme::contrast(low.accent, pal.surface))
        .min(theme::contrast(low.accent, pal.sidebar));
    let expect_bp = (worst * 100.0).round() as u32;
    assert!(expect_bp < 450, "前提：这个 accent 最差对比度不足 4.50，实际 {expect_bp}");
    assert!(
        r.issues.iter().any(|i| matches!(i, theme::ThemeIssue::AccentContrast { ratio_bp, from, to } if *ratio_bp == expect_bp && *from == low.accent && *to == fixed.accent)),
        "应有一条 AccentContrast 指出 accent 从哪到哪、最差对比度多少：{:?}",
        r.issues
    );
    // Pure validate still reports advisory contrast; applying is unrestricted and keeps raw colors.
    let applied = theme::set_custom(low);
    assert!(applied.ok());
    assert_eq!(theme::current_spec(), low);
    assert_eq!(theme::accent(), low.accent);
    reset_theme();
}

#[test]
fn low_contrast_alert_reports_structured_alert_issue() {
    let _g = lock();
    let low = spec("#FBF8F3", "#2A241E", "#2F5573", "#F0C0B0");
    let r = theme::validate(low, Mode::Light);
    let fixed = r.adjusted.expect("过浅的 alert 应被自动加深");
    assert!(fixed.alert != low.alert);
    assert_eq!(r.issues.len(), r.warnings.len());
    let pal = Pal::derive(low, Mode::Light);
    let worst = theme::contrast(low.alert, low.paper).min(theme::contrast(low.alert, pal.surface));
    let expect_bp = (worst * 100.0).round() as u32;
    assert!(expect_bp < 450, "前提：alert 在纸/浮层上不足 4.50，实际 {expect_bp}");
    assert!(
        r.issues.iter().any(|i| matches!(i, theme::ThemeIssue::AlertContrast { ratio_bp, from, to } if *ratio_bp == expect_bp && *from == low.alert && *to == fixed.alert)),
        "应有一条 AlertContrast：{:?}",
        r.issues
    );
}

#[test]
fn low_contrast_ink_reports_structured_ink_issue_with_fix() {
    let _g = lock();
    let dim = spec("#FBF8F3", "#999999", "#2F5573", "#8E443D");
    let c0 = theme::contrast(dim.ink, dim.paper);
    assert!(c0 < 7.0, "前提：这个墨色在纸上不到 7:1");
    let r = theme::validate(dim, Mode::Light);
    let fixed = r.adjusted.expect("过淡的墨应被自动加深");
    assert!(theme::contrast(fixed.ink, fixed.paper) >= 7.0);
    assert_eq!(fixed.paper, dim.paper, "纸本身没问题时不该动纸");
    assert_eq!(r.issues.len(), r.warnings.len());
    let expect_bp = (c0 * 100.0).round() as u32;
    assert!(
        r.issues.iter().any(|i| matches!(i, theme::ThemeIssue::InkContrast { ratio_bp, fixed_ink: Some((from, to)), fixed_paper: None } if *ratio_bp == expect_bp && *from == dim.ink && *to == fixed.ink)),
        "应有一条 InkContrast 写明修正前对比度与 ink 前后值：{:?}",
        r.issues
    );
}

#[test]
fn mid_gray_paper_reports_that_both_paper_and_ink_were_moved() {
    let _g = lock();
    let gray = spec("#808080", "#606060", "#2F5573", "#8E443D");
    let c0 = theme::contrast(gray.ink, gray.paper);
    let r = theme::validate(gray, Mode::Light);
    let fixed = r.adjusted.expect("中灰纸必须连纸一起推");
    assert!(theme::contrast(fixed.ink, fixed.paper) >= 7.0);
    assert!(fixed.paper != gray.paper && fixed.ink != gray.ink);
    assert_eq!(r.issues.len(), r.warnings.len());
    let expect_bp = (c0 * 100.0).round() as u32;
    assert!(
        r.issues.iter().any(|i| matches!(i, theme::ThemeIssue::InkContrast { ratio_bp, fixed_ink: Some((fi, ti)), fixed_paper: Some((fp, tp)) } if *ratio_bp == expect_bp && *fi == gray.ink && *ti == fixed.ink && *fp == gray.paper && *tp == fixed.paper)),
        "InkContrast 应同时报告 ink 与 paper 的修正前后：{:?}",
        r.issues
    );
}

#[test]
fn too_close_accent_and_alert_is_reported_as_unfixable_issue_but_not_adjusted() {
    let _g = lock();
    let murky = spec("#FBF8F3", "#2A241E", "#8E443D", "#8A4039");
    let r = theme::validate(murky, Mode::Light);
    assert_eq!(r.adjusted, None, "两个色都能过对比度，不该自动改色");
    assert!(r.warnings.iter().any(|w| w.contains("太接近")), "{:?}", r.warnings);
    assert_eq!(r.issues.len(), r.warnings.len());
    let dist_bp = (theme::rgb_distance(murky.accent, murky.alert) * 100.0).round() as u32;
    assert!(
        r.issues.iter().any(|i| matches!(i, theme::ThemeIssue::AccentAlertClose { distance_bp } if *distance_bp == dist_bp)),
        "应有一条 AccentAlertClose，只报告不改色相：{:?}",
        r.issues
    );
}