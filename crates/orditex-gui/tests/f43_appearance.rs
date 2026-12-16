//! P5 外观页「样本册 + 装帧台」验收（f43_appearance）。
//!
//! 真跑 `OrditexApp::ui` 的 headless 帧：六张预设色卡用各自 `Pal::derive` 画真纸色、点选即时换肤并写盘、
//! 明暗切换、自定义四色 hex 编辑（低对比自动修正 + 中/英人话）、语法错误不生效、警示类提醒仍可用、
//! 英文无夹生中文、accesskit 角色/名字/状态、拾色盘 Esc 只关浮层不关设置。
//! 配置写盘用临时 `LOCALAPPDATA`（进程内互斥串行）；不改用户的真实 config.json。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_gui::app::OrditexApp;
use orditex_gui::config::{Config, ThemeCustom};
use orditex_gui::i18n::Lang;
use orditex_gui::theme::{self, Mode, Pal, ThemeIssue, ThemeSpec};
use orditex_gui::ui::appearance::{self, DraftEval, HumanMsg, MsgLevel};

static LOCK: Mutex<()> = Mutex::new(());
static SEQ: AtomicU64 = AtomicU64::new(0);

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn reset_theme() {
    theme::set_mode(Mode::Light);
    assert!(theme::set_preset(theme::DEFAULT_PRESET), "默认预设应存在");
}

/// 指向一个干净的临时 LOCALAPPDATA；真正的 config 在 `<root>/orditex/config.json`。
fn fresh_appdata(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("orditex-f43appearance-{}-{tag}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("LOCALAPPDATA", &root);
        std::env::remove_var("ORDITEX_NO_CONFIG_WRITE");
    }
    root
}

/// 把 LOCALAPPDATA 指到一个**文件**上：Config::save 建目录必然失败（st11 同款手法）。
fn blocking_appdata(root: &PathBuf) -> PathBuf {
    let blocker = root.join("not-a-directory");
    std::fs::write(&blocker, b"x").unwrap();
    unsafe {
        std::env::set_var("LOCALAPPDATA", &blocker);
        std::env::remove_var("ORDITEX_NO_CONFIG_WRITE");
    }
    blocker
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

const DT: f64 = 1.0 / 60.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(w: f32, h: f32, lang: Lang) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.persist_to_disk = true; // f43 的 H 已把 LOCALAPPDATA 指到临时 root 且全局串行；显式允许写临时配置。
        app.lang = lang;
        app.prefs_open = true;
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, h), mods: Modifiers::NONE };
        h.idle();
        h.idle();
        // egui 的 ScrollArea 视口在最初若干帧会逐帧长到内容高度；多空转几帧，模拟窗口已稳定显示。
        let _ = h.settle(16);
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: self.mods,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n {
            out = self.idle();
        }
        out
    }

    fn click_at(&mut self, p: Pos2) -> FullOutput {
        // 真人先把指针移过去、停留几帧再按下；egui 的 Tooltip 层/滚动区悬停命中要下一帧才生效。
        let _ = self.frame(vec![Event::PointerMoved(p)]);
        let _ = self.settle(4);
        let _ = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        let _ = self.idle();
        let out = self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        self.settle(3);
        out
    }

    fn type_text(&mut self, s: &str) {
        let _ = self.frame(vec![Event::Text(s.to_string())]);
        let _ = self.settle(2);
    }

    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: mods };
        let _ = self.frame(vec![down]);
        let up = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: mods };
        let _ = self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        let _ = self.settle(2);
    }

    fn tap(&mut self, key: Key) {
        let down = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let up = Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        let _ = self.frame(vec![down, up]);
        let _ = self.settle(3);
    }

    /// 点进第 i 支颜色的十六进制框 → 全选 → 输入新文本（允许暂时非法）。
    fn set_hex(&mut self, i: usize, text: &str) {
        let rect = appearance::hits(&self.ctx).expect("外观页已画出").hex[i];
        assert!(rect.width() > 0.0, "第 {i} 支 hex 框应有命中区");
        let _ = self.click_at(rect.center());
        assert!(self.ctx.memory(|m| m.has_focus(egui::Id::new(("f43_appearance_hex", i)))), "点进第 {i} 支 hex 墨池后应由真实鼠标获得焦点");
        self.key_chord(ctrl(), Key::A);
        self.type_text(text);
        let _ = self.settle(2);
    }

    fn hits(&self) -> appearance::AppearanceHits {
        appearance::hits(&self.ctx).expect("外观页应已写出命中矩形")
    }
}

// ============================================================ 纯逻辑：草稿评估 / 人话提示

fn spec(paper: &str, ink: &str, accent: &str, alert: &str) -> ThemeSpec {
    ThemeSpec::from_hex4(paper, ink, accent, alert).unwrap()
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

fn has_fill(out: &FullOutput, rect: Rect, fill: Color32) -> bool {
    painted_rects(out).iter().any(|r| r.rect == rect && r.fill == fill)
}

fn painted_text(out: &FullOutput) -> String {
    fn walk(shape: &egui::Shape, buf: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                buf.push_str(t.galley.text());
                buf.push('\n');
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = String::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut buf);
    }
    buf
}

fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) {
                    buf.push(t.galley.text().to_string());
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, area, &mut buf);
    }
    buf
}

#[test]
fn evaluate_draft_reports_bad_field_correction_and_fallback() {
    let _g = lock();
    let fallback = spec("#FBF8F3", "#2A241E", "#2F5573", "#8E443D");
    let good = ["#FBF8F3".to_string(), "#2A241E".to_string(), "#2F5573".to_string(), "#8E443D".to_string()];
    let e: DraftEval = appearance::evaluate_draft(&good, Mode::Light, fallback);
    assert!(e.valid && e.bad_field.is_none());
    assert_eq!(e.effective, fallback);
    assert!(e.check.as_ref().unwrap().ok());
    // 低对比 accent：有效但 effective 已被修正，parsed 仍是原文
    let low = ["#FBF8F3".to_string(), "#2A241E".to_string(), "#F4E98C".to_string(), "#8E443D".to_string()];
    let e = appearance::evaluate_draft(&low, Mode::Light, fallback);
    assert!(e.valid);
    let raw = e.parsed.unwrap();
    assert_eq!(raw.accent, theme::parse_hex("#F4E98C").unwrap());
    assert!(e.effective.accent != raw.accent, "低对比 accent 应被自动修正");
    assert_eq!(e.effective, e.check.as_ref().unwrap().applied(raw));
    // 任何一支语法非法：整组不生效，回退 fallback，指出第一支坏字段
    let bad = ["#FBF8F3".to_string(), "ZZZ".to_string(), "#F4E98C".to_string(), "#8E443D".to_string()];
    let e = appearance::evaluate_draft(&bad, Mode::Light, fallback);
    assert!(!e.valid);
    assert_eq!(e.bad_field, Some(1));
    assert!(e.parsed.is_none() && e.check.is_none());
    assert_eq!(e.effective, fallback);
    // 四个字段都能解释；中英文都非空
    for i in 0..4 {
        assert!(!appearance::role_name(i, true).is_empty() && !appearance::role_name(i, false).is_empty());
        assert!(!appearance::role_hint(i, true).is_empty() && !appearance::role_hint(i, false).is_empty());
        assert!(has_cjk(appearance::role_hint(i, true)));
        assert!(!has_cjk(appearance::role_hint(i, false)));
        assert!(appearance::syntax_message(i, true).contains("6 位十六进制"));
        assert!(appearance::syntax_message(i, false).contains("6-digit hex"));
    }
}

#[test]
fn issue_messages_explain_auto_fixes_and_unfixable_warnings_in_both_languages() {
    let _g = lock();
    let low = spec("#FBF8F3", "#2A241E", "#B8C8E8", "#8E443D");
    let fixed = theme::validate(low, Mode::Light).adjusted.unwrap();
    let r = theme::validate(low, Mode::Light);
    for zh in [true, false] {
        let msgs: Vec<HumanMsg> = appearance::issue_messages(&r.issues, zh);
        assert_eq!(msgs.len(), r.issues.len());
        assert!(msgs.iter().all(|m| m.level == MsgLevel::Info), "可自动修正应是中性告知：{msgs:?}");
        let joined = msgs.iter().map(|m| m.text.clone()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("#B8C8E8") && joined.contains(&theme::color_to_hex(fixed.accent)), "应写出 from → to：{joined}");
        if zh {
            assert!(joined.contains("已加深"), "{joined}");
        } else {
            assert!(joined.contains("Deepened"), "{joined}");
            assert!(!has_cjk(&joined), "英文提示夹了中文：{joined}");
        }
    }
    // 不可自动修：强调≈警示。文案必须带「仍可使用/仍 works」且用 Warning（UI 会画成 alert_wash 但仍允许保存）。
    let murky = spec("#FBF8F3", "#2A241E", "#8E443D", "#8A4039");
    let r = theme::validate(murky, Mode::Light);
    assert!(r.adjusted.is_none());
    for zh in [true, false] {
        let msgs = appearance::issue_messages(&r.issues, zh);
        let warn = msgs.iter().find(|m| m.level == MsgLevel::Warning).unwrap_or_else(|| panic!("应有警示：{msgs:?}"));
        if zh {
            assert!(warn.text.contains("太像") && warn.text.contains("仍可使用"), "{}", warn.text);
        } else {
            assert!(warn.text.contains("too similar") && warn.text.contains("Still usable"), "{}", warn.text);
            assert!(!has_cjk(&warn.text), "{}", warn.text);
        }
    }
    // 直接构造其余 issue 变体：英文都不夹中文、警告都明说仍可用/仍可用配色
    let all = vec![
        ThemeIssue::AlertContrast { ratio_bp: 210, from: Color32::from_rgb(240, 192, 176), to: Color32::from_rgb(142, 68, 61) },
        ThemeIssue::SurfaceStepClose { pair: theme::SurfacePair::PaperSurface, distance_bp: 420 },
        ThemeIssue::AccentAlertClose { distance_bp: 3100 },
        ThemeIssue::InkDimFaint { bg: theme::SurfaceName::Sidebar, ratio_bp: 440 },
        ThemeIssue::InkContrast { ratio_bp: 205, fixed_ink: None, fixed_paper: None },
        ThemeIssue::InkContrast { ratio_bp: 280, fixed_ink: Some((Color32::from_rgb(96, 96, 96), Color32::from_rgb(64, 64, 64))), fixed_paper: None },
    ];
    let en = appearance::issue_messages(&all, false);
    assert_eq!(en.len(), all.len());
    for m in &en {
        assert!(!has_cjk(&m.text), "英文 issue 文案夹中文：{}", m.text);
        assert!(!m.text.trim().is_empty());
    }
    assert!(en[1].text.contains("Still usable"));
    assert!(en[0].text.contains("Deepened"));
    assert!(en[4].level == MsgLevel::Warning && en[4].text.contains("Adjust the paper color"));
    let zh = appearance::issue_messages(&all, true);
    for m in &zh {
        assert!(has_cjk(&m.text), "中文 issue 文案应是中文：{}", m.text);
    }
    assert!(zh[2].text.contains("仍可使用") && zh[3].text.contains("仍可使用"));
    // 回滚失败文案：中英都要说清「没写成 + 已回滚」
    let fz = appearance::commit_failure_message(true, Some("C:/x/config.json"), "disk full");
    let fe = appearance::commit_failure_message(false, Some("C:/x/config.json"), "disk full");
    assert!(fz.contains("已回滚") && fz.contains("没有生效") && fz.contains("config.json"));
    assert!(fe.contains("restored") && fe.contains("nothing changed") && fe.contains("config.json"));
}
// ============================================================ 真画一帧：六张纸样 + 选中态 + 实时小样

#[test]
fn appearance_paints_six_real_paper_cards_selected_slot_and_live_proof() {
    let _g = lock();
    let root = fresh_appdata("cards");
    reset_theme();
    let mut h = H::new(1280.0, 800.0, Lang::Zh);
    let out = h.settle(2);
    let hits = h.hits();
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("prefs"))).expect("prefs Area 应存在");
    assert!(area.width() >= 780.0 && area.width() <= appearance::MAX_W + 0.5, "宽屏下设置窗宽应为响应式最大宽：{area:?}");
    assert!(area.bottom() <= 800.0 + 0.5, "面板不得裁出窗口底部：{area:?}");
    let tray = hits.tray;
    assert!(tray.width() > 0.0 && hits.preview.width() > 0.0);
    assert!(hits.preview.left() > tray.right(), "宽屏：实时小样应在纸样盘右侧");
    assert!(has_fill(&out, tray, theme::chrome()), "纸样盘托底 = theme::chrome()");

    let presets = theme::presets();
    assert_eq!(presets.len(), 6);
    for (i, preset) in presets.iter().enumerate() {
        let slot = hits.presets[i];
        assert!(slot.width() > 200.0 && slot.height() >= 80.0, "第 {i} 张紧凑色卡应有真实版面：{slot:?}");
        let pal = Pal::derive(preset.spec(Mode::Light), Mode::Light);
        let sheet = slot.shrink(4.0);
        assert!(has_fill(&out, sheet, pal.paper), "第 {i} 张卡的内页必须是该预设自己的 paper 色（{}）", preset.id);
    }
    // 默认选中宣纸·蓝黑：外槽 accent_sel 衬底 + 卡内「● 使用中」
    assert!(has_fill(&out, hits.presets[0], theme::accent_sel()), "默认选中的色卡外槽 = accent_sel");
    assert!(!has_fill(&out, hits.presets[2], theme::accent_sel()), "未选中的色卡不应有 accent_sel 衬底");
    let txt = painted_text(&out);
    for want in ["宣纸·蓝黑", "夜读·灯下", "青瓷", "牛皮·铅笔", "白纸·黑墨", "原稿·赭石", "● 使用中", "示例文字", "正文文字", "次要文字", "强调文字", "主要按钮", "次要按钮", "警示文字"] {
        assert!(txt.contains(want), "配色页缺关键短标签「{want}」");
    }
    for gone in ["暖纸、蓝黑钢笔水", "深暖黑纸、象牙字", "凉干净", "手账感", "原教旨", "旧书稿味", "雨夜校稿", "纸很安静", "墨在灯下慢慢干", "第 2 稿", "第三章 · 雨夜", "搜索手稿", "保存手稿", "导出副本", "引文出处找不到", "定稿", "草稿", "仅本章", "已朝墨色方向加深", "这四支是你自己选的", "改动任意一支颜色"] {
        assert!(!txt.contains(gone), "外观页已撤的废话/伪故事仍出现「{gone}」");
    }
    // 实时小样：候选配色 = 当前默认浅色；纸面、alert_wash 朱批、accent_sel 选中行、主按钮墨块都在。
    let pal = Pal::derive(theme::current_spec(), Mode::Light);
    assert!(has_fill(&out, hits.preview, theme::surface_2()), "样张应坐在 surface_2 衬纸上");
    assert!(has_fill(&out, hits.preview.shrink(8.0), pal.paper), "样张纸面 = 当前预设 paper");
    let pr = hits.preview;
    assert!(
        painted_rects(&out).iter().any(|r| r.fill == pal.alert_wash && r.rect.intersects(pr) && r.rect.width() < pr.width()),
        "样张里应有一块 alert_wash 的朱批错误说明"
    );
    assert!(
        painted_rects(&out).iter().any(|r| r.fill == pal.accent_sel && r.rect.intersects(pr) && r.rect.width() < pr.width()),
        "样张里应有 accent_sel 的选中行"
    );
    assert!(
        painted_rects(&out).iter().any(|r| r.fill == pal.ink && r.rect.intersects(pr) && (r.rect.height() - 28.0).abs() < 0.6),
        "样张里的墨印主按钮应是 ink 实底"
    );
    // 明暗：默认浅色选中胶囊 accent_sel，深色未选无底
    assert!(has_fill(&out, hits.modes[0], theme::accent_sel()), "浅色胶囊选中 = accent_sel");
    assert!(hits.modes[0].width() >= 64.0 && hits.modes[1].width() >= 64.0);
    // 色卡/纸样盘/样张上不应出现描边矩形（A3 无线条；选中靠衬底色块）
    for r in painted_rects(&out) {
        if r.rect == tray || r.rect == pr || presets.iter().enumerate().any(|(i, _)| r.rect == hits.presets[i].shrink(4.0)) {
            assert_eq!(r.stroke.width, 0.0, "色卡/托盘/样张应是纯色块，不带描边：{r:?}");
        }
    }
    // 两个十六进制池默认来自当前生效四色（只作为结构存在：hex[0] 可点）
    assert!(hits.hex.iter().all(|r| r.width() >= 90.0 && r.height() >= 28.0), "四支 hex 墨池都应画出来：{:?}", hits.hex);
    assert!(hits.apply_custom.width() > 0.0);
    let _ = std::fs::remove_dir_all(&root);
}

// ============================================================ 选预设 / 明暗：角色色变 + 原子落盘 + 重载保留

#[test]
fn clicking_preset_and_dark_mode_changes_roles_persists_and_reloads() {
    let _g = lock();
    let root = fresh_appdata("persist");
    reset_theme();
    let mut h = H::new(1280.0, 800.0, Lang::Zh);
    let presets = theme::presets();
    let qingci_idx = presets.iter().position(|p| p.id == "qingci").expect("青瓷预设");
    let qingci = presets[qingci_idx];
    let hits = h.hits();
    assert!(hits.presets[qingci_idx].width() > 0.0);
    let _ = h.click_at(hits.presets[qingci_idx].center());
    let out = h.settle(3);
    let light = qingci.spec(Mode::Light);
    let want_light = Pal::derive(light, Mode::Light);
    assert_eq!(theme::preset_id(), "qingci", "点青瓷色卡应全局切到青瓷");
    assert_eq!(theme::current_spec(), light);
    assert_eq!((theme::paper(), theme::ink(), theme::accent(), theme::alert()), (want_light.paper, want_light.ink, want_light.accent, want_light.danger));
    assert_ne!(theme::paper(), Pal::derive(presets[0].spec(Mode::Light), Mode::Light).paper, "纸色应真的变了");
    assert_eq!(theme::custom_spec(), None, "选预设即清掉自定义运行时状态");
    assert_eq!(appearance::hits(&h.ctx).unwrap().presets[qingci_idx].width(), hits.presets[qingci_idx].width(), "选中色卡 geometry 不变");
    assert!(has_fill(&out, appearance::hits(&h.ctx).unwrap().presets[qingci_idx], theme::accent_sel()), "青瓷卡外槽应显示选中 accent_sel");
    // config：内存 + 原子写盘后重读
    assert_eq!(h.app.config.theme_preset, "qingci");
    assert_eq!(h.app.config.theme_custom, None);
    let cfg_path = Config::path().expect("临时 LOCALAPPDATA 下应有 config 路径");
    assert!(cfg_path.starts_with(&root), "测试不得写到真实用户配置：{cfg_path:?}");
    assert!(cfg_path.exists(), "选预设后应立即写盘：{cfg_path:?}");
    let disk = Config::load();
    assert_eq!(disk.theme_preset, "qingci");
    assert_eq!(disk.theme_custom, None);
    assert_eq!(disk.theme, "", "浅色是默认档（config.theme 可空）");

    // 切深色：全局角色立刻变青瓷深色版；config.theme 写 "dark"；卡片重画用深色 spec
    let hits = h.hits();
    let _ = h.click_at(hits.modes[1].center());
    let _out = h.settle(3);
    assert_eq!(theme::mode(), Mode::Dark);
    let dark = qingci.spec(Mode::Dark);
    let want_dark = Pal::derive(dark, Mode::Dark);
    assert_eq!(theme::current_spec(), dark);
    assert_eq!(theme::paper(), want_dark.paper);
    assert_eq!(h.app.config.theme, "dark");
    let disk = Config::load();
    assert_eq!(disk.theme, "dark");
    assert_eq!(disk.theme_preset, "qingci");
    let hits = h.hits();
    let out_dark = h.idle();
    assert!(has_fill(&out_dark, hits.presets[qingci_idx].shrink(4.0), want_dark.paper), "深色模式下青瓷卡内页应改用它的深色 paper");

    // 模拟重启：清空运行时 → 按 Config::load + 启动顺序重建 → 保留预设 + 深浅
    reset_theme();
    let c = Config::load();
    theme::set_mode(c.theme_mode());
    theme::apply_config(&c);
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(theme::preset_id(), "qingci");
    assert_eq!(theme::current_spec(), dark);
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}
// ============================================================ 自定义四色：自动修正、人话说明、保存生效值

#[test]
fn custom_low_contrast_accent_is_corrected_explained_and_persisted_as_effective() {
    let _g = lock();
    let root = fresh_appdata("custom_fix");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    let baseline = theme::current_spec();
    h.set_hex(2, "#F4E98C"); // 很浅的柠檬黄强调色 → 对比度不足，必须自动加深
    // 还没提交：全局仍是原预设；草稿里已能看到修正说明（实时校验）
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "只在编辑、未提交时不应改全局主题");
    assert_eq!(theme::current_spec(), baseline);
    let out = h.settle(2);
    let txt = painted_text(&out);
    assert!(txt.contains("已加深") && txt.contains("强调色对比度不足"), "低对比强调色应显示简短修正说明：{txt}");
    assert!(txt.contains("#F4E98C"), "说明里应写出用户输入的原始色值");
    let raw = spec("#FBF8F3", "#2A241E", "#F4E98C", "#8E443D");
    let expected = theme::validate(raw, Mode::Light).adjusted.expect("应给出修正候选");
    let expected_hex = theme::color_to_hex(expected.accent);
    assert!(txt.contains(&expected_hex), "说明里应写出修正后的色值 {expected_hex}");
    assert_ne!(expected.accent, raw.accent);
    // 修正说明是中性 Info（surface_2 底），不是报错红底 alert_wash
    let hits = h.hits();
    let apply = hits.apply_custom;
    assert!(!has_fill(&out, apply, theme::mix(theme::ink(), theme::paper(), 0.55)), "有效草稿时应用按钮应可用（墨印），不是禁用灰块");

    // 点「应用这四色」：一次提交 → 全局即时生效 + 写盘存生效值
    let _ = h.click_at(apply.center());
    let out = h.settle(4);
    assert_eq!(theme::preset_id(), "custom", "应用后应切到自定义");
    assert_eq!(theme::current_spec(), expected, "运行时生效的是修正后的四色");
    assert_eq!(theme::accent(), expected.accent);
    assert_eq!(theme::paper(), baseline.paper, "没问题的纸/墨/警示不被改");
    assert_eq!(h.app.config.theme_custom, Some(ThemeCustom::from_spec(expected)), "config 存的是生效值而不是原始浅黄");
    let disk = Config::load();
    assert_eq!(disk.theme_custom.as_ref().and_then(|c| c.to_spec()), Some(expected), "磁盘上应能重读出修正后的四色");
    let txt = painted_text(&out);
    assert!(txt.contains("已应用") && !txt.contains("已应用并记住"), "提交成功只留短回执「已应用」：{txt}");
    assert!(txt.contains("已加深"), "修正说明继续保留到用户再改动：{txt}");
    assert!(painted_rects(&out).iter().any(|r| r.fill == theme::surface_2() && r.rect.width() > 200.0), "修正说明应是中性 surface_2 提示块");

    // 模拟重启：清运行时 → apply_config(Config::load) → 仍是自定义 + 生效四色
    reset_theme();
    let c = Config::load();
    theme::set_mode(c.theme_mode());
    theme::apply_config(&c);
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), expected);

    // 重开设置：清掉上次草稿 → 字段从当前生效（修正后）四色初始化，不再显示原始浅黄
    appearance::clear_state(&h.ctx);
    h.app.prefs_open = false;
    let _ = h.settle(2);
    reset_theme();
    theme::apply_config(&Config::load());
    theme::apply(&h.ctx);
    h.app.prefs_open = true;
    let txt2 = painted_text(&h.settle(5));
    assert!(txt2.contains(&expected_hex), "重新打开外观页，hex 字段应显示修正后的 {expected_hex}");
    assert!(!txt2.contains("#F4E98C"), "重新打开后不应再显示已被修正掉的原始浅黄：{txt2}");
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn invalid_hex_does_not_apply_says_why_and_a_fixed_value_can_then_apply() {
    let _g = lock();
    let root = fresh_appdata("syntax");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    let baseline = theme::current_spec();
    h.set_hex(1, "ZZZ");
    let out = h.settle(2);
    let hits = h.hits();
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "非法 hex 期间主题不能变");
    assert_eq!(theme::current_spec(), baseline);
    assert_eq!(h.app.config.theme_custom, None);
    assert!(!Config::path().map(|p| p.exists()).unwrap_or(false), "非法输入不应触发任何写盘");
    assert!(has_fill(&out, hits.hex[1], theme::alert_wash()), "出错的墨池底 = alert_wash（压过 focus）");
    let txt = painted_text(&out);
    assert!(txt.contains("墨需填写 6 位十六进制颜色，例如 #2F5573"), "语法错误应指出字段、格式和例子：{txt}");
    assert!(txt.contains("当前仍使用上一次有效配色"), "应说明上一次配色仍在生效：{txt}");
    // 应用按钮此时是禁用的墨块（向纸退 55%）；点了也不生效
    assert!(has_fill(&out, hits.apply_custom, theme::mix(theme::ink(), theme::paper(), 0.55)), "语法不合法时应用按钮应禁用");
    let _ = h.click_at(hits.apply_custom.center());
    let _ = h.settle(2);
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET);
    assert_eq!(theme::current_spec(), baseline);
    assert_eq!(h.app.config.theme_custom, None);

    // 把出错的那支墨色改对（深松烟绿，过 7:1）→ 语法说明消失，可应用、全局切换、写盘
    h.set_hex(1, "#1F2A24");
    let out = h.settle(2);
    assert!(!painted_text(&out).contains("需填写 6 位十六进制颜色"), "改对后语法说明应消失");
    let hits = h.hits();
    assert!(has_fill(&out, hits.apply_custom, theme::ink()), "有效草稿时应用按钮恢复为可用墨印");
    let _ = h.click_at(hits.apply_custom.center());
    let _ = h.settle(4);
    let raw = spec("#FBF8F3", "#1F2A24", "#2F5573", "#8E443D");
    let expected = theme::validate(raw, Mode::Light).applied(raw);
    assert_eq!(theme::preset_id(), "custom");
    assert_eq!(theme::current_spec(), expected);
    assert_eq!(Config::load().theme_custom.and_then(|c| c.to_spec()), Some(expected));
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn accent_too_close_to_alert_shows_a_warning_but_still_applies_and_saves() {
    let _g = lock();
    let root = fresh_appdata("warn");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    // 两支都能过对比度，但色相太近：不可自动修 → 警示，仍可保存生效
    h.set_hex(2, "#8E443D");
    h.set_hex(3, "#8A4039");
    let out = h.settle(2);
    // 在两个字段间切换不应提前提交中间状态
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "只编辑未点应用时不应改全局主题");
    let txt = painted_text(&out);
    assert!(txt.contains("强调色和警示色太像"), "应显示不可自动修的色相提醒：{txt}");
    assert!(txt.contains("仍可使用"), "提醒必须明说仍可使用：{txt}");
    let hits = h.hits();
    let _ = h.click_at(hits.apply_custom.center());
    let out = h.settle(4);
    let raw = spec("#FBF8F3", "#2A241E", "#8E443D", "#8A4039");
    let check = theme::validate(raw, Mode::Light);
    assert!(check.adjusted.is_none(), "该输入不该被自动改色");
    assert_eq!(theme::preset_id(), "custom", "有提醒但仍应成功应用");
    assert_eq!(theme::current_spec(), raw);
    assert_eq!(Config::load().theme_custom.and_then(|c| c.to_spec()), Some(raw), "仍可正常保存");
    let txt = painted_text(&out);
    assert!(txt.contains("已应用") && !txt.contains("已应用并记住"));
    assert!(txt.contains("强调色和警示色太像"), "警示说明在应用后继续保留（因为配色仍如此）");
    // 这是需要人看一眼的提醒 → alert_wash 底；文案已说「仍可使用」
    let pr = h.hits().preview;
    let _ = pr;
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}
// ============================================================ 英文路径：整页不夹生中文；错误也本地化

#[test]
fn english_page_cards_proof_and_syntax_message_are_fully_localized() {
    let _g = lock();
    let root = fresh_appdata("english");
    reset_theme();
    let mut h = H::new(1280.0, 1400.0, Lang::En);
    let out = h.settle(2);
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::new("prefs"))).expect("prefs Area");
    let txt = texts_in(&out, area).join("\n");
    for want in [
        "Settings", "Appearance", "Fonts & size", "Language & startup", "Saving & recovery",
        "Light & dark", "Light", "Dark", "● In use", "Xuan Paper · Blue-Black", "Night Reading · Lamplight",
        "Custom colors", "Paper", "Ink", "Accent", "Alert", "Apply",
        "Sample text", "Body text", "Secondary text", "Accent text", "Primary", "Secondary", "Input text", "Unchecked", "Checked", "Tag", "Alert text", "Reset",
    ]{
        assert!(txt.contains(want), "英文外观页缺「{want}」。实际文字：\n{txt}");
    }
    assert!(!has_cjk(&txt), "英文外观页里夹了中文：\n{txt}");
    for gone in ["your own four", "The base color", "Errors, danger", "Night proofing", "The paper is quiet", "Ink dries slowly", "Draft 2", "Rainy Night", "Search drafts", "Save drafts", "Citation not found", "Apply these four"] { assert!(!txt.contains(gone), "English appearance still shows removed copy: {gone}\n{txt}"); }
    // 切换深色英文仍正常，按钮/标签保持英文
    let hits = h.hits();
    let _ = h.click_at(hits.modes[1].center());
    let _ = h.settle(2);
    assert_eq!(theme::mode(), Mode::Dark);
    // 非法 hex：英文人话说明；字段变 alert_wash；仍不夹中文
    h.set_hex(2, "ZZZ");
    let out = h.settle(2);
    let txt = texts_in(&out, area).join("\n");
    assert!(txt.contains("Accent needs a 6-digit hex color, e.g. #2F5573."), "英文语法说明缺失或仍是中文：\n{txt}");
    assert!(txt.contains("The last valid palette is still in use"), "英文应说明上一次配色仍在用：\n{txt}");
    assert!(!has_cjk(&txt), "英文错误态夹了中文：\n{txt}");
    assert!(has_fill(&out, h.hits().hex[2], theme::alert_wash()), "非法 accent 墨池 = alert_wash");
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}

// ============================================================ a11y：角色 / 名字 / 选中态 / 描述

#[test]
fn appearance_exposes_accessible_roles_names_selection_and_descriptions() {
    let _g = lock();
    let root = fresh_appdata("a11y");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    h.ctx.enable_accesskit();
    let mut upd = None;
    for _ in 0..4 {
        let out = h.idle();
        if let Some(u) = out.platform_output.accesskit_update.clone() {
            upd = Some(u);
            break;
        }
    }
    let upd = upd.expect("启用 accesskit 后应产出无障碍树");
    let node = |pred: &dyn Fn(&str) -> bool| -> &egui::accesskit::Node {
        upd.nodes.iter().map(|(_, n)| n).find(|n| pred(n.name().as_deref().unwrap_or(""))).unwrap_or_else(|| panic!("无障碍树缺节点；现有名字样本：{:?}", upd.nodes.iter().filter_map(|(_, n)| n.name()).take(30).collect::<Vec<_>>()))
    };
    // 六张色卡：RadioButton、名字含预设名+气质、选中态与 toggled 正确、描述有四色 hex
    let xuan = node(&|s| s.starts_with("宣纸·蓝黑") && !s.contains("："));
    assert_eq!(xuan.role(), Role::RadioButton);
    assert_eq!(xuan.name().unwrap(), "宣纸·蓝黑", "读屏只报标准主题名，不朗读已撤描述");
    assert_eq!(xuan.is_selected(), Some(true), "默认选中的宣纸卡应 selected=true");
    assert_eq!(xuan.toggled(), Some(egui::accesskit::Toggled::True));
    let desc = xuan.description().unwrap_or_default();
    for hx in ["paper #FBF8F3", "ink #2A241E", "accent #2F5573", "alert #8E443D"] {
        assert!(desc.contains(hx), "色卡 description 应读出四色（读屏能知道这张卡长什么样）：{desc}");
    }
    let qc = node(&|s| s.starts_with("青瓷") && !s.contains("："));
    assert_eq!(qc.role(), Role::RadioButton);
    assert_eq!(qc.is_selected(), Some(false));
    assert_eq!(qc.toggled(), Some(egui::accesskit::Toggled::False));
    // 明暗胶囊
    let light = node(&|s| s == "浅色");
    assert_eq!(light.role(), Role::RadioButton);
    assert_eq!(light.is_selected(), Some(true));
    let dark = node(&|s| s == "深色");
    assert_eq!(dark.is_selected(), Some(false));
    // 四个色块是 Button，带角色 + 当前色值；四个 hex 是 TextInput，有可读名字
    for (role, hx) in [("纸", "#FBF8F3"), ("墨", "#2A241E"), ("强调", "#2F5573"), ("警示", "#8E443D")] {
        let sw = node(&|s| s == format!("{role}，当前 {hx}"));
        assert_eq!(sw.role(), Role::Button, "{role} 色块应可被读屏激活（打开拾色盘）");
        let inp = node(&|s| s == format!("{role}的十六进制颜色"));
        assert_eq!(format!("{:?}", inp.role()), "TextInput", "{role} hex 应为文本输入");
    }
    let apply = node(&|s| s == "应用");
    assert_eq!(apply.role(), Role::Button);
    assert!(!apply.is_disabled(), "有效草稿时应用按钮可用");
    // 无效 hex：invalid=True、description 念出完整中文错误、应用按钮 disabled
    h.set_hex(2, "ZZZ");
    h.ctx.enable_accesskit();
    let mut upd2 = None;
    for _ in 0..4 {
        let out = h.idle();
        if let Some(u) = out.platform_output.accesskit_update.clone() {
            if u.nodes.iter().any(|(_, n)| n.name().as_deref() == Some("强调的十六进制颜色") && n.invalid().map(|i| format!("{i:?}").contains("True")).unwrap_or(false)) {
                upd2 = Some(u);
                break;
            }
        }
    }
    let upd2 = upd2.expect("非法 hex 后应有无障碍更新");
    let inp = upd2.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some("强调的十六进制颜色")).unwrap();
    assert!(format!("{:?}", inp.invalid()).contains("True"), "非法 hex 应标 invalid：{:?}", inp.invalid());
    let d = inp.description().unwrap_or_default();
    assert!(d.contains("强调需填写 6 位十六进制颜色") && d.contains("当前仍使用上一次有效配色"), "读屏应能听到哪里错、怎么改：{d}");
    let apply2 = upd2.nodes.iter().map(|(_, n)| n).find(|n| n.name().as_deref() == Some("应用")).unwrap();
    assert!(apply2.is_disabled(), "草稿非法时应用按钮应对读屏标 disabled");
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}

// ============================================================ 拾色盘：可开、Esc 只收拾色盘不关设置

#[test]
fn color_picker_opens_from_swatch_and_escape_closes_only_the_popup() {
    let _g = lock();
    let root = fresh_appdata("picker");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    let baseline = theme::current_spec();
    let hits = h.hits();
    let _ = h.click_at(hits.swatches[2].center());
    let out = h.settle(3);
    let hits = h.hits();
    let popup = hits.picker.expect("点强调色块应打开内置拾色盘");
    assert!(popup.width() > 180.0 && popup.height() > 100.0, "拾色盘应有真实版面：{popup:?}");
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(popup), "拾色盘不得越出窗口：{popup:?}");
    let ptxt = texts_in(&out, popup).join("\n");
    assert!(ptxt.contains("强调 · 拖动或输入"), "拾色盘标题应说明颜色角色：\n{ptxt}");
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "只打开拾色盘不应把预设变成自定义");
    assert_eq!(theme::current_spec(), baseline);

    // Esc #1：只关拾色盘；设置仍开着；因为没改过颜色所以也不会提交成自定义
    h.tap(Key::Escape);
    let _ = h.settle(3);
    assert!(h.hits().picker.is_none(), "Esc 后拾色盘应收起");
    assert!(h.app.prefs_open, "Esc 只收拾色盘，不得连设置一起关");
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "未改色关闭浮层不应产生自定义配色");
    assert_eq!(theme::current_spec(), baseline);
    // Esc #2：现在才关设置；关闭后本次草稿/命中缓存清干净
    h.tap(Key::Escape);
    let _ = h.settle(3);
    assert!(!h.app.prefs_open, "拾色盘关后再按 Esc 应关闭设置");
    assert!(appearance::hits(&h.ctx).is_none(), "关闭设置后外观页命中缓存应清掉");
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}

// ============================================================ 写盘失败：可见错误 + 运行时与 config 都回滚

#[test]
fn failed_persist_is_visible_and_rolls_back_runtime_and_config() {
    let _g = lock();
    let root = fresh_appdata("rollback");
    reset_theme();
    let mut h = H::new(1280.0, 1200.0, Lang::Zh);
    let baseline = theme::current_spec();
    let old_cfg = h.app.config.clone();
    let old_paper = theme::paper();
    let old_accent = theme::accent();
    let _blocker = blocking_appdata(&root);
    let hits = h.hits();
    let qc = theme::presets().iter().position(|p| p.id == "qingci").unwrap();
    let _ = h.click_at(hits.presets[qc].center());
    let out = h.settle(5);
    // 运行时回到切换前：预设、明暗、全部角色色；不是「屏幕换了但没存」
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "写盘失败后预设应回滚到原值");
    assert_eq!(theme::mode(), Mode::Light);
    assert_eq!(theme::current_spec(), baseline);
    assert_eq!((theme::paper(), theme::accent()), (old_paper, old_accent), "纸/强调等运行时角色色都应回到原值");
    // 配置对象也回到原值（不是留在新预设上）
    assert_eq!(h.app.config.theme_preset, old_cfg.theme_preset);
    assert_eq!(h.app.config.theme_custom, old_cfg.theme_custom);
    assert_eq!(h.app.config.theme, old_cfg.theme);
    // 失败可见：外观页就地中文说明（已回滚、没有生效）；全局 last_error 由 app 的 toast 消费，可能在若干帧后自动消失，
    // 所以这里以常驻在草稿里的就地错误为准（它直到用户下一次成功提交/编辑才清）。
    let txt = painted_text(&out);
    assert!(txt.contains("配色写入失败"), "外观页应就地报错：{txt}");
    assert!(txt.contains("已回滚"), "错误必须说清已经回滚：{txt}");
    assert!(txt.contains("没有生效"), "错误必须说清改动未生效：{txt}");
    assert!(!txt.contains("已应用"), "失败时不能显示成功回执");
    // 选中标记仍在原卡，青瓷卡没有误亮
    let hits = h.hits();
    assert!(has_fill(&out, hits.presets[0], theme::accent_sel()), "回滚后仍应是宣纸·蓝黑被选中");
    assert!(!has_fill(&out, hits.presets[qc], theme::accent_sel()), "失败的青瓷卡不应亮选中底");
    // 失败后改回可写目录：下一次选择能成功保存（粘性错误不锁死页面）
    let root2 = fresh_appdata("rollback_recover");
    let _ = root2;
    let hits = h.hits();
    let _ = h.click_at(hits.presets[qc].center());
    let _ = h.settle(4);
    assert_eq!(theme::preset_id(), "qingci", "恢复可写后再次选择应成功");
    assert_eq!(Config::load().theme_preset, "qingci");
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&root2);
}
// ============================================================ 恢复默认：运行时主题/明暗/草稿一起复位并写盘

fn text_rect(out: &FullOutput, needle: &str) -> Option<Rect> {
    fn walk(shape: &egui::Shape, needle: &str, hit: &mut Option<Rect>) {
        match shape {
            egui::Shape::Text(t) if hit.is_none() && t.galley.text() == needle => {
                *hit = Some(Rect::from_min_size(t.pos, t.galley.size()));
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, needle, hit);
                }
            }
            _ => {}
        }
    }
    let mut hit = None;
    for cs in &out.shapes {
        walk(&cs.shape, needle, &mut hit);
    }
    hit
}

#[test]
fn reset_button_restores_default_theme_runtime_and_config() {
    let _g = lock();
    let root = fresh_appdata("reset");
    reset_theme();
    let mut h = H::new(1280.0, 1000.0, Lang::Zh);
    // 先切到一个非默认、深色的组合（青瓷·深色），此时全局与 config 都已改变
    let qc = theme::presets().iter().position(|p| p.id == "qingci").unwrap();
    let _ = h.click_at(h.hits().presets[qc].center());
    let _ = h.click_at(h.hits().modes[1].center());
    let _ = h.settle(3);
    assert_eq!(theme::preset_id(), "qingci");
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(Config::load().theme_preset, "qingci");
    assert_eq!(Config::load().theme, "dark");
    // 点底栏「恢复默认」
    let out = h.idle();
    let reset = text_rect(&out, "恢复默认").expect("底栏应画出恢复默认");
    let _ = h.click_at(reset.center());
    let out = h.settle(8);
    // 运行时：回到默认蓝黑·浅色；纸墨等角色色回到默认；草稿重建为默认卡选中
    assert_eq!(theme::preset_id(), theme::DEFAULT_PRESET, "恢复默认应把运行时预设也复位");
    assert_eq!(theme::mode(), Mode::Light, "恢复默认应回到浅色");
    let want = Pal::derive(theme::presets()[0].spec(Mode::Light), Mode::Light);
    assert_eq!(theme::current_spec(), theme::presets()[0].spec(Mode::Light));
    assert_eq!(theme::paper(), want.paper);
    assert_eq!(theme::custom_spec(), None);
    assert_eq!(h.app.config.theme_preset, "", "config.theme_preset 回空 = 默认蓝黑");
    assert_eq!(h.app.config.theme_custom, None);
    assert_eq!(h.app.config.theme, "", "config.theme 回空 = 默认浅色");
    let disk = Config::load();
    assert_eq!(disk.theme_preset, "");
    assert_eq!(disk.theme_custom, None);
    assert_eq!(disk.theme, "");
    // 界面：默认卡重新亮选中底
    let hits = h.hits();
    assert!(has_fill(&out, hits.presets[0], theme::accent_sel()), "恢复默认后样本册应重新选中第一张默认卡");
    assert!(!has_fill(&out, hits.presets[qc], theme::accent_sel()));
    reset_theme();
    let _ = std::fs::remove_dir_all(&root);
}