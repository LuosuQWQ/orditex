//! UI-31..37：2026-12-14 用户新报 7 条的验收（先红后绿）。
//!
//! 编号口径（和 `docs/25` §十、`NOTES/2026-12-14-列表编号-格式反馈-底栏-配色.md` 一致）：
//! - UI-31 首选项配色（用户点名最重要，先修，截图就叫 `UI-31-prefs-*`）
//! - UI-32 多行有序列表编号递增（并从已有编号续）
//! - UI-33 块级标记是**替换**不是叠加
//! - UI-34 光标在格式里时再点同一按钮 = 拆掉这层
//! - UI-35 工具栏回报光标处的「已生效」格式
//! - UI-36 底栏脏点：只在脏时画 + 有提示 + 不压文字
//! - UI-37 底栏四个热区都有 hover 反馈
//!
//! 为什么单开一个文件：`headless.rs` 的 harness 把窗口高度写死 800、宽高也固定；
//! 这里要按需换宽度（430 窄窗验"脏点不压字"），所以抄一份最小的驱动。

use std::sync::Mutex;

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{CommandId, DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme::{self, Mode};
use orditex_gui::ui::{prefs, statusbar, toolbar};

const DT: f64 = 1.0 / 60.0;

// ============================================================ 纯逻辑辅助

fn app_with(text: &str) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
    app.doc_mut().show_welcome = false;
    app.doc_mut().cursor = 0;
    app.doc_mut().anchor = None;
    app
}

fn text_of(app: &OrditexApp) -> String {
    app.doc().buffer.slice(0..app.doc().buffer.len_bytes()).to_string()
}

fn select_all(app: &mut OrditexApp) {
    let n = app.doc().buffer.len_bytes();
    app.doc_mut().anchor = Some(0);
    app.doc_mut().cursor = n;
}

/// 主题档位是全局量：同一进程里并行跑的用例会互相踩，串起来。
static MODE_LOCK: Mutex<()> = Mutex::new(());

fn with_mode<T>(m: Mode, f: impl FnOnce() -> T) -> T {
    let _guard = MODE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = theme::mode();
    theme::set_mode(m);
    let out = f();
    theme::set_mode(old);
    out
}

/// 取一个颜色是不是「8 令牌之一」（只比 RGB：阴影/淡色是令牌加 alpha 得来的）
fn is_token_rgb(c: egui::Color32) -> bool {
    theme::tokens().iter().any(|(_, t)| t.r() == c.r() && t.g() == c.g() && t.b() == c.b())
}

// ============================================================ UI-32 有序列表编号

#[test]
fn ui32_ordered_list_numbers_each_line() {
    let mut app = app_with("alpha\nbeta\ngamma");
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(
        text_of(&app),
        "1. alpha\n2. beta\n3. gamma",
        "三行选区点有序列表：每行要 1./2./3.，不能全是 1."
    );
}

#[test]
fn ui32_ordered_list_continues_from_existing_number() {
    let mut app = app_with("5. five\nsix\nseven");
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(
        text_of(&app),
        "5. five\n6. six\n7. seven",
        "选区从已有的 5. 起，编号要接着往上数"
    );
}

#[test]
fn ui32_bullet_list_stays_one_dash_per_line() {
    let mut app = app_with("alpha\nbeta\ngamma");
    select_all(&mut app);
    app.run_command(CommandId::FmtListBullet);
    assert_eq!(text_of(&app), "- alpha\n- beta\n- gamma", "无序列表照旧每行 `- `");
}

#[test]
fn ui32_single_line_ordered_uses_one() {
    let mut app = app_with("alpha");
    app.doc_mut().cursor = 3;
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(text_of(&app), "1. alpha");
    assert_eq!(app.doc().cursor, 3, "光标要落在标记后面（内容仍可继续打）");
}

#[test]
fn ui32_crlf_document_keeps_its_line_endings() {
    // 行尾符必须原样保留：CRLF 文档点一下列表就变成 LF 是不可接受的（会脏化整份文件）
    let mut app = app_with("alpha\r\nbeta\r\n");
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(text_of(&app), "1. alpha\r\n2. beta\r\n");
}

// ============================================================ UI-33 标记替换

#[test]
fn ui33_block_markers_are_replaced_not_stacked() {
    // (原文, 命令, 期望)：四种组合各断言"只剩一种标记"
    let cases: [(&str, CommandId, &str, &str); 6] = [
        ("1. x", CommandId::FmtListBullet, "- x", "有序 → 无序"),
        ("- x", CommandId::FmtListOrdered, "1. x", "无序 → 有序"),
        ("## x", CommandId::FmtListBullet, "- x", "标题 → 无序"),
        ("- x", CommandId::FmtHeading, "# x", "无序 → 标题"),
        ("> x", CommandId::FmtListBullet, "- x", "引用 → 无序"),
        ("1. x", CommandId::FmtQuote, "> x", "有序 → 引用"),
    ];
    for (src, cmd, want, what) in cases {
        let mut app = app_with(src);
        let len = src.len();
        app.doc_mut().cursor = len;
        app.run_command(cmd);
        assert_eq!(text_of(&app), want, "{what}：`{src}` 加标记后残留了两个标记");
    }
}

#[test]
fn ui33_ordered_after_heading_does_not_keep_hashes() {
    let mut app = app_with("## 标题\n正文");
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(text_of(&app), "1. 标题\n2. 正文", "标题标记要先去掉再编号");
}

// ============================================================ UI-34 光标处取消格式

#[test]
fn ui34_bold_toggles_off_when_cursor_is_inside() {
    for cursor in [2usize, 3] {
        let mut app = app_with("**x**");
        app.doc_mut().cursor = cursor;
        app.run_command(CommandId::FmtBold);
        assert_eq!(text_of(&app), "x", "光标在 {cursor}（x 处）再点 B 应当只去掉这层标记");
        assert_eq!(app.doc().cursor, cursor.saturating_sub(2), "光标要留在内容上");
    }
}

#[test]
fn ui34_italic_and_strike_toggle_off_at_cursor() {
    for (src, cmd) in [("*x*", CommandId::FmtItalic), ("~~x~~", CommandId::FmtStrike)] {
        let mut app = app_with(src);
        app.doc_mut().cursor = 2;
        app.run_command(cmd);
        assert_eq!(text_of(&app), "x", "`{src}` 光标在内容里再点一次应当拆掉");
    }
}

#[test]
fn ui34_plain_text_still_gets_wrapped() {
    // 反向护栏：不在格式里时点 B 仍然要"插一对标记"，不能误伤成删除
    let mut app = app_with("abc");
    app.doc_mut().cursor = 1;
    app.run_command(CommandId::FmtBold);
    assert_eq!(text_of(&app), "a****bc");
}

// ============================================================ UI-35 工具栏已生效反馈

#[test]
fn ui35_toolbar_reports_active_marks_at_cursor() {
    let cases: [(&str, usize, &[&str]); 8] = [
        ("**x**", 3, &["bold"]),
        ("**x**", 2, &["bold"]),
        ("*y*", 2, &["italic"]),
        ("~~z~~", 3, &["strike"]),
        ("- item", 4, &["ul"]),
        ("1. item", 4, &["ol"]),
        ("plain", 2, &[]),
        ("**~~w~~**", 4, &["bold", "strike"]),
    ];
    for (src, cursor, want) in cases {
        let mut app = app_with(src);
        app.doc_mut().cursor = cursor;
        assert_eq!(
            toolbar::active_marks(&app),
            want.to_vec(),
            "`{src}` 光标 {cursor} 处的已生效格式不对"
        );
    }
}

#[test]
fn ui35_only_toolbar_buttons_are_reported() {
    // 工具栏只有 B/I/S/•/1. 五个按钮（产品决定），回报的 id 不能超出这张表
    let ids = toolbar::button_ids();
    assert_eq!(ids, vec!["bold", "italic", "strike", "ul", "ol"], "工具栏只许 5 个按钮");
    let mut app = app_with("`code`");
    app.doc_mut().cursor = 2;
    for m in toolbar::active_marks(&app) {
        assert!(ids.contains(&m), "回报了没有按钮的格式：{m}");
    }
}

// ============================================================ 帧驱动 harness（底栏两条）

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new(w: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().show_welcome = false;
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(w, 800.0) };
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) {
        self.frame(Vec::new());
    }

    fn hover(&mut self, p: Pos2) -> egui::FullOutput {
        self.frame(vec![Event::PointerMoved(p)])
    }

    fn click(&mut self, p: Pos2) {
        self.hover(p);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        self.frame(vec![Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
    }
}

// ============================================================ UI-36 脏点

#[test]
fn ui36_dirty_dot_only_when_dirty_and_never_covers_text() {
    for width in [1100.0f32, 430.0] {
        let mut h = H::new(width, "hello world\nsecond line");
        h.idle();
        assert!(
            h.app.status_hits.dirty.is_none(),
            "{width}pt 宽：干净文档不该画脏点（用户说「不知道是什么」）"
        );

        h.app.doc_mut().dirty = true;
        h.idle();
        let hits = h.app.status_hits.clone();
        let Some(dot) = hits.dirty else {
            // 窄窗里放不下就不画——但不能压着字画
            assert!(width < 600.0, "{width}pt 宽：脏点应当画出来");
            continue;
        };
        assert!(dot.width() > 0.0 && dot.height() > 0.0);
        assert!(
            dot.left() >= hits.left_text.right() + 2.0,
            "{width}pt：脏点压到了左边「…Markdown」那段文字"
        );
        assert!(
            dot.right() <= hits.right_text.left() - 2.0,
            "{width}pt：脏点压到了右边「UTF-8 / CRLF / 缩放」那段文字"
        );
    }
}

#[test]
fn ui36_dirty_dot_hover_shows_the_save_hint() {
    let mut h = H::new(1100.0, "hello");
    h.app.doc_mut().dirty = true;
    h.idle();
    let dot = h.app.status_hits.dirty.expect("脏的时候要有脏点");
    let out = h.hover(dot.center());
    assert_eq!(h.app.status_hits.hover, Some("dirty"), "悬停脏点要认得出来");
    assert_eq!(
        h.app.status_hits.hover_hint,
        Some(statusbar::dirty_hint(true)),
        "悬停提示必须是「未保存的改动 · 点击保存」"
    );
    assert_eq!(statusbar::dirty_hint(true), "未保存的改动 · 点击保存");
    assert_eq!(h.app.status_hits.hover_fill, Some(theme::hover()));
    assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
}

// ============================================================ UI-37 底栏热区 hover

#[test]
fn ui37_every_status_hot_zone_gives_hover_feedback() {
    let mut h = H::new(1100.0, "hello");
    h.idle();
    // 四个热区都要有：档位 / 编码 / 行尾 / 缩放
    for id in ["mode", "enc", "eol", "zoom"] {
        let rect = h.app.status_hits.get(id).unwrap_or_else(|| panic!("{id} 热区没登记"));
        let out = h.hover(rect.center());
        assert_eq!(h.app.status_hits.hover, Some(id), "{id}：悬停没被认出来");
        assert_eq!(
            h.app.status_hits.hover_fill,
            Some(theme::hover()),
            "{id}：悬停底色必须是 theme::hover()"
        );
        let hint = h.app.status_hits.hover_hint.unwrap_or_default();
        assert!(!hint.is_empty(), "{id}：悬停要有一行提示文案");
        assert!(!hint.contains('\n'), "{id}：提示只要一行");
        assert_eq!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::PointingHand,
            "{id}：可点热区要换成手型"
        );
    }
}

#[test]
fn ui37_encoding_zone_toggles_utf8_bom() {
    // 用户以为「编码」能点：那就真的能点（UTF-8 ↔ UTF-8 BOM）
    let mut h = H::new(1100.0, "hello");
    h.idle();
    let enc = h.app.status_hits.enc.expect("编码热区");
    assert!(!h.app.doc().io.had_bom);
    h.click(enc.center());
    assert!(h.app.doc().io.had_bom, "点编码应当在 UTF-8 / UTF-8 BOM 之间切");
    assert!(h.app.doc().dirty, "改编码算未保存改动");
    h.click(enc.center());
    assert!(!h.app.doc().io.had_bom, "再点一次切回 UTF-8");
}

// ============================================================ UI-31 配色令牌

#[test]
fn ui31_widget_slots_come_only_from_the_eight_tokens() {
    for m in [Mode::Light, Mode::Dark] {
        with_mode(m, || {
            let v = theme::visuals();
            for (name, w) in [
                ("noninteractive", &v.widgets.noninteractive),
                ("inactive", &v.widgets.inactive),
                ("hovered", &v.widgets.hovered),
                ("active", &v.widgets.active),
                ("open", &v.widgets.open),
            ] {
                for (slot, c) in [
                    ("bg_fill", w.bg_fill),
                    ("weak_bg_fill", w.weak_bg_fill),
                    ("bg_stroke", w.bg_stroke.color),
                    ("fg_stroke", w.fg_stroke.color),
                ] {
                    assert!(
                        is_token_rgb(c),
                        "{m:?} 的 widgets.{name}.{slot} 不在 8 令牌里：{c:?}（又在用字面色值了）"
                    );
                }
            }
            for (slot, c) in [
                ("selection.bg_fill", v.selection.bg_fill),
                ("selection.stroke", v.selection.stroke.color),
                ("code_bg_color", v.code_bg_color),
                ("window_fill", v.window_fill),
                ("extreme_bg_color", v.extreme_bg_color),
                ("faint_bg_color", v.faint_bg_color),
            ] {
                assert!(is_token_rgb(c), "{m:?} 的 {slot} 不在 8 令牌里：{c:?}");
            }
            // 滑块拖尾：不开的话滑杆还是"灰轨道 + 一个点"
            assert!(v.slider_trailing_fill, "{m:?}：slider_trailing_fill 必须开");
            // 阴影也必须是令牌推出来的（否则默认是 egui 的蓝黑硬阴影）。
            // 阴影是「ink 的淡版」：预乘后每个通道都不该超过 ink，而且必须是半透明。
            assert_eq!(v.window_shadow.color, theme::shadow(), "{m:?}：window_shadow 不是 theme::shadow()");
            assert_eq!(v.popup_shadow.color, theme::shadow(), "{m:?}：popup_shadow 不是 theme::shadow()");
            let (sh, ink) = (theme::shadow(), theme::ink());
            assert!(sh.a() > 0 && sh.a() < 255, "{m:?}：阴影得是半透明的");
            assert!(
                sh.r() <= ink.r() && sh.g() <= ink.g() && sh.b() <= ink.b(),
                "{m:?}：阴影不是 ink 的淡版（{sh:?} vs {ink:?}）"
            );
        });
    }
}

#[test]
fn ui31_selected_state_uses_accent_sel_not_row_active() {
    for m in [Mode::Light, Mode::Dark] {
        with_mode(m, || {
            let v = theme::visuals();
            assert_eq!(
                v.widgets.active.bg_fill,
                theme::accent_sel(),
                "{m:?}：选中态被 row_active 覆盖了（看起来像没选中）"
            );
            assert_eq!(v.widgets.active.weak_bg_fill, theme::accent_sel());
            // 深色下 accent_sel 与 row_active 恰好同值，只有在纸白下这条才有区分度
            if m == Mode::Light {
                assert_ne!(
                    v.widgets.active.bg_fill,
                    theme::row_active(),
                    "{m:?}：widgets.active 是给 egui 控件的，row_active 留给自绘侧栏"
                );
            }
            assert_eq!(v.selection.bg_fill, theme::accent_sel());
        });
    }
}

#[test]
fn ui31_token_table_has_the_eight_contract_colors() {
    let names: Vec<&str> = theme::tokens().iter().map(|(n, _)| *n).collect();
    assert_eq!(
        names,
        vec!["paper", "surface", "surface_2", "hover", "accent_sel", "ink", "ink_dim", "ink_faint"],
        "契约就是这 8 个（docs/31）"
    );
    for m in [Mode::Light, Mode::Dark] {
        with_mode(m, || {
            for (n, c) in theme::tokens() {
                assert!(c.a() > 0, "{m:?} 的 {n} 是全透明的");
            }
        });
    }
}

#[test]
fn ui31_prefs_uses_the_shared_style() {
    // 首选项里那些 egui 自带控件（ComboBox / Slider / selectable_label / radio）
    // 必须整套走 theme::visuals()，不许有自己的样式
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    assert_eq!(prefs::themed_style(&ctx).visuals, theme::visuals());
}

#[test]
fn ui31_prefs_widgets_paint_only_token_colors() {
    // 真正画一遍：ComboBox / Slider / selectable_label / radio 落下来的每个颜色
    // 都必须是 8 令牌之一（RGB 相同即算：淡色/阴影是令牌加 alpha）。
    let ctx = egui::Context::default();
    orditex_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut checked = 0usize;
    let mut bad: Vec<String> = Vec::new();
    let mut slider_v = 0.5f32;
    let mut run = |ctx: &egui::Context| {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 600.0))),
            time: Some(0.0),
            predicted_dt: DT as f32,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(theme::surface()))
                .show(ctx, |ui| {
                    ui.set_style(prefs::themed_style(ctx));
                    ui.selectable_label(true, "选中项");
                    ui.radio(true, "单选");
                    ui.radio(false, "未选");
                    ui.add(egui::Slider::new(&mut slider_v, 0.0..=1.0));
                    egui::ComboBox::from_id_salt("ui31_cb")
                        .selected_text("下拉")
                        .show_ui(ui, |ui| {
                            ui.selectable_label(true, "选项");
                        });
                    if ui.button("按钮").clicked() {}
                });
        })
    };
    let out = run(&ctx);
    // 收集所有填充/描边/文字色
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Color32>) {
        use egui::epaint::{ColorMode, Shape as S};
        match shape {
            S::Vec(v) => {
                for s in v {
                    walk(s, out);
                }
            }
            S::Rect(r) => {
                out.push(r.fill);
                out.push(r.stroke.color);
            }
            S::Circle(c) => {
                out.push(c.fill);
                out.push(c.stroke.color);
            }
            S::Text(t) => out.push(t.fallback_color),
            S::LineSegment { stroke, .. } => {
                if let ColorMode::Solid(c) = stroke.color {
                    out.push(c);
                }
            }
            S::Path(p) => {
                out.push(p.fill);
                if let ColorMode::Solid(c) = p.stroke.color {
                    out.push(c);
                }
            }
            S::Mesh(m) => {
                for v in &m.vertices {
                    out.push(v.color);
                }
            }
            _ => {}
        }
    }
    let mut colors = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut colors);
    }
    for c in colors {
        if c.a() == 0 {
            continue;
        }
        checked += 1;
        if !is_token_rgb(c) {
            let hex = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
            if !bad.contains(&hex) {
                bad.push(hex);
            }
        }
    }
    assert!(checked > 20, "根本没画出来东西（只收到 {checked} 个颜色）");
    assert!(bad.is_empty(), "首选项控件里又出现了非令牌颜色：{bad:?}");
}

// ============================================================ 截图场景（--demo=）自检
//
// 截图是"命令执行结果"的证据，所以场景本身也要有用例钉住：
// 否则改了命令而忘了改截图脚本，图就会开始骗人。

#[test]
fn demo_scenarios_produce_the_pixels_we_screenshot() {
    let mut app = app_with("");
    app.demo_setup("ol3");
    assert_eq!(text_of(&app), "1. alpha\n2. beta\n3. gamma");
    app.demo_setup("olcont");
    assert_eq!(text_of(&app), "5. five\n6. six\n7. seven");
    app.demo_setup("markers");
    assert_eq!(
        text_of(&app),
        "- 有序变无序\n1. 无序变有序\n- 标题变无序\n# 列表变标题",
        "四种组合各自只留一种标记"
    );
    app.demo_setup("boldtoggle");
    assert_eq!(text_of(&app), "x");
    app.demo_setup("boldactive");
    assert_eq!(toolbar::active_marks(&app), vec!["bold", "strike"]);
    app.demo_setup("dirty");
    assert!(app.doc().dirty);
}

// ============================================================ 2026-12-15 实机反馈：列表按钮再点一次 = 取消列表

#[test]
fn list_buttons_toggle_off_when_already_the_same_list() {
    for (src, cmd, want) in [
        ("- alpha", CommandId::FmtListBullet, "alpha"),
        ("1. alpha", CommandId::FmtListOrdered, "alpha"),
        ("> alpha", CommandId::FmtQuote, "alpha"),
        ("# alpha", CommandId::FmtHeading, "alpha"),
    ] {
        let mut app = app_with(src);
        app.doc_mut().cursor = src.len();
        app.run_command(cmd);
        assert_eq!(text_of(&app), want, "`{src}` 已有同种标记，再按一次应取消");
        assert_eq!(app.doc().cursor, want.len(), "取消后光标留在原正文位置，不应跳回行首");
        assert!(app.doc().dirty);
    }
}

#[test]
fn list_toggle_off_multiline_keeps_text_and_endings() {
    let mut app = app_with("- one\r\n- two\r\n");
    select_all(&mut app);
    app.run_command(CommandId::FmtListBullet);
    assert_eq!(text_of(&app), "one\r\ntwo\r\n", "多行同种列表再点一次应整体取消，行尾不动");
}

#[test]
fn list_toggle_mixed_selection_still_applies_the_mark() {
    let mut app = app_with("- one\ntwo");
    select_all(&mut app);
    app.run_command(CommandId::FmtListBullet);
    assert_eq!(text_of(&app), "- one\n- two", "混合选区不是取消，而是统一成列表");
    // 已全部是列表再按同类命令 → 取消；再按异类命令 → 直接换成另一种列表
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(text_of(&app), "1. one\n2. two");
    select_all(&mut app);
    app.run_command(CommandId::FmtListOrdered);
    assert_eq!(text_of(&app), "one\ntwo");
}
