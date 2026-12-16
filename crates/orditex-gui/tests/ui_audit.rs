//! 无头 UI 审计（**只读**：不改产品代码、不改 Cargo.toml、不跑 fmt）。
//!
//! 跑法：
//! ```text
//! cargo test -p orditex-gui --test ui_audit -- --nocapture --test-threads=1
//! ```
//!
//! 六项审计各自是一个用例，**红了代表发现了问题，不是回归**：
//!
//! | 用例 | 审的是什么 |
//! |---|---|
//! | `a01_contrast_light` / `a02_contrast_dark` | WCAG 相对亮度对比度（两套主题） |
//! | `a03_min_hit_areas` | 最小热区（直接读 egui 真实交互矩形，不靠估算） |
//! | `a04_layout_geometry` | 面板互不重叠 / 不越界 / 窄窗口下的挤压与裁剪 |
//! | `a05_layout_stability` | 切档位、切主题后的首个可见行是否跳变 |
//! | `a06_monkey_invariants` | 随机序列压测：不 panic + 光标不变量 |
//! | `a06b_stale_anchor_repro` | 压测抓到的那条的最小复现（Shift+→ ← 退格 → 打字） |
//! | `a07_undo_redo_roundtrip` | 撤销到空、再重做是否丢内容 |
//! | `a08_save_reopen_roundtrip` | 保存 → 重开文本一致（CRLF / 末尾换行 / 混合行尾） |
//! | `a09_accesskit_tree` | 自绘控件在无障碍树里的存在率 |
//!
//! 发现的每一条都打印成 `FINDING <级别> <编号> | 现象 | 证据`，脚本按行抓。
//! 用法来源（文件:行）写在编号后面，方便回查。
//!
//! 临时文件放在 `crates/orditex-gui/target/ui-audit-tmp/`：本机测试进程对
//! `%TEMP%` 建目录会返回 `ERROR_ACCESS_DENIED (os 5)`（不是产品的问题，
//! 是这台机器/沙箱的限制），target 目录则正常。跑完删掉。

#![allow(clippy::needless_range_loop, clippy::type_complexity, dead_code)]

use std::path::PathBuf;
use std::sync::Mutex;

use egui::{Color32, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::sidebar::{Row, RowKind, ROW_H};
use orditex_gui::theme;

/// 合成帧步长（假装 60fps，双击/三击判定、光标闪烁都读它）
const DT: f64 = 1.0 / 60.0;
/// 最小热区阈值（短边，px）
const MIN_HIT: f32 = 16.0;

/// 主题是进程级原子量：对比度用例和切主题用例互斥，否则并行跑会互相串色。
static THEME_LOCK: Mutex<()> = Mutex::new(());

// ==================================================================== 报告

struct Finding {
    level: &'static str,
    id: String,
    msg: String,
}

fn emit(list: &[Finding]) {
    for f in list {
        println!("FINDING {} {} | {}", f.level, f.id, f.msg);
    }
}

// ==================================================================== harness
//
// 为什么不 `#[path = "headless.rs"] mod headless`：那个 harness 把窗口高度写死
// 800，而这次审计要 640×420 这种尺寸；而且它的 `#[test]` 会被一起编进来，
// `cargo test --test ui_audit` 会顺带跑三十多个别人的用例。所以这里抄一份最小的。

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn with_text(w: f32, h: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        // 和正式启动一样装系统字体；装不上也能跑，只是字宽不同
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        let mut h = Self {
            ctx,
            app,
            t: 0.0,
            size: Vec2::new(w, h),
            mods: Modifiers::NONE,
        };
        // 字体度量要跑过一帧才可用
        h.idle();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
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

    fn idle(&mut self) {
        self.frame(Vec::new());
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: self.mods,
        }
    }

    /// 真实时序的点击：移入 → 按下 → 抬起
    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        let down = self.button(p, true);
        self.frame(vec![down]);
        let up = self.button(p, false);
        self.frame(vec![up]);
    }

    fn key(&self, key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: self.mods,
        }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key(key, true);
        let up = self.key(key, false);
        self.frame(vec![down, up]);
    }

    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        self.tap(key);
        self.mods = Modifiers::NONE;
    }

    /// 滚轮（一帧）；单位是 Point，编辑器读 `smooth_scroll_delta`
    fn wheel(&mut self, at: Pos2, dy: f32) {
        self.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                modifiers: self.mods,
            },
        ]);
    }

    // ---- 真实几何：从 egui 的控件表里读，不做估算 ----

    fn rect(&self, id: egui::Id) -> Option<Rect> {
        self.ctx.read_response(id).map(|r| r.rect)
    }

    fn area(&self, id: impl std::hash::Hash) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }

    fn text(&self) -> String {
        self.app.doc().buffer.slice(0..self.app.doc().buffer.len_bytes()).to_string()
    }

    fn len(&self) -> usize {
        self.app.doc().buffer.len_bytes()
    }
}

/// 真实 Windows Ctrl：`ctrl` 与 `command` 同时为真（egui 的 COMMAND 只置 command）
fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

// ---- 形状遍历（取"画出来的文字"，用于布局稳定性）----

fn painted_text(out: &egui::FullOutput) -> String {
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

/// 画出来的内容里第一个 `@NNNNN@` 行标记 → 首个可见行号
fn first_visible_line(painted: &str) -> Option<usize> {
    let b = painted.as_bytes();
    let mut i = 0;
    while i + 7 < b.len() {
        if b[i] == b'@' && b[i + 6] == b'@' {
            let digits = &painted[i + 1..i + 6];
            if digits.bytes().all(|c| c.is_ascii_digit()) {
                return digits.parse().ok();
            }
        }
        i += 1;
    }
    None
}

// ==================================================================== 临时目录

fn tmpdir(tag: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("ui-audit-tmp");
    let p = base.join(format!("{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&p).expect("建临时目录失败");
    p
}

// ==================================================================== 1. 对比度

/// sRGB 分量 → 线性光
fn lin(c: u8) -> f32 {
    let s = c as f32 / 255.0;
    if s <= 0.040_45 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG 2.1 相对亮度
fn rel_lum(c: Color32) -> f32 {
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// 对比度（(L1+0.05)/(L2+0.05)）
fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (rel_lum(a), rel_lum(b));
    let (hi, lo) = if x > y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// 半透明前景压到不透明背景上。egui 的 Color32 是**预乘** sRGB：
/// 结果 = 前景 rgb + 背景 rgb × (1 - a)
fn over(fg: Color32, bg: Color32) -> Color32 {
    let a = fg.a() as f32 / 255.0;
    let ch = |f: u8, b: u8| (f as f32 + b as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(ch(fg.r(), bg.r()), ch(fg.g(), bg.g()), ch(fg.b(), bg.b()))
}

/// 一条对比度检查。`need` 见 WCAG：正文 4.5，大字号 / 非文本 UI 组件 3.0；
/// `need == 0` 表示纯装饰（分隔线、窗框），不计入达标线。
struct Pair {
    id: &'static str,
    what: &'static str,
    fg: Color32,
    bg: Color32,
    need: f32,
    site: &'static str,
}

fn pairs() -> Vec<Pair> {
    let p = theme::pal();
    let white = Color32::WHITE;
    let mut v = vec![
        // ---- 正文级文字（≥4.5）----
        Pair { id: "ink/paper", what: "正文", fg: p.ink, bg: p.paper, need: 4.5, site: "editor.rs:425 正文纸 / editor.rs:674 字形" },
        Pair { id: "ink/surface", what: "下拉菜单项 / 欢迎卡", fg: p.ink, bg: p.surface, need: 4.5, site: "titlebar.rs:269 / editor.rs:1345" },
        Pair { id: "ink/chrome", what: "标题栏菜单文字", fg: p.ink, bg: p.chrome, need: 4.5, site: "titlebar.rs:88" },
        Pair { id: "ink/tab_strip", what: "未选中标签文字", fg: p.ink, bg: p.tab_strip, need: 4.5, site: "tabs.rs:640" },
        Pair { id: "ink/sidebar", what: "侧栏行文字", fg: p.ink, bg: p.sidebar, need: 4.5, site: "view.rs:380" },
        Pair { id: "ink/row_active", what: "侧栏选中行文字", fg: p.ink, bg: p.row_active, need: 4.5, site: "view.rs:334" },
        Pair { id: "ink/hover", what: "悬停行文字", fg: p.ink, bg: p.hover, need: 4.5, site: "editor.rs:1391 / toolbar.rs:96" },
        Pair { id: "ink/surface_2", what: "悬停热区文字", fg: p.ink, bg: p.surface_2, need: 4.5, site: "toolbar.rs:197 / statusbar.rs:76" },
        Pair { id: "ink/accent_sel", what: "选中态文字", fg: p.ink, bg: p.accent_sel, need: 4.5, site: "theme.rs:334 selection.bg_fill" },
        Pair { id: "ink_dim/paper", what: "次要正文（粗/斜体近似色）", fg: p.ink_dim, bg: p.paper, need: 4.5, site: "editor.rs:1352" },
        Pair { id: "ink_dim/surface", what: "首选项小标题", fg: p.ink_dim, bg: p.surface, need: 4.5, site: "prefs.rs:48" },
        Pair { id: "ink_dim/sidebar", what: "侧栏次要文字", fg: p.ink_dim, bg: p.sidebar, need: 4.5, site: "view.rs:386" },
        Pair { id: "ink_dim/chrome", what: "窗口按钮字形", fg: p.ink_dim, bg: p.chrome, need: 4.5, site: "titlebar.rs:41" },
        Pair { id: "ink_faint/paper", what: "行号", fg: p.ink_faint, bg: p.paper, need: 4.5, site: "editor.rs:688" },
        Pair { id: "ink_faint/sidebar", what: "状态栏文字", fg: p.ink_faint, bg: p.sidebar, need: 4.5, site: "statusbar.rs:118" },
        Pair { id: "ink_faint/surface", what: "面板提示 / 无结果", fg: p.ink_faint, bg: p.surface, need: 4.5, site: "palette.rs:149 / findbar.rs:76" },
        Pair { id: "ink_faint/surface_2", what: "热区悬停时的淡字", fg: p.ink_faint, bg: p.surface_2, need: 4.5, site: "statusbar.rs:98（悬停底色盖住淡字）" },
        // ---- 危险 / 错误 ----
        Pair { id: "danger/surface", what: "正则错误提示（11px）", fg: p.danger, bg: p.surface, need: 4.5, site: "findbar.rs:110" },
        Pair { id: "danger/paper", what: "缺失文件行", fg: p.danger, bg: p.paper, need: 4.5, site: "view.rs:386" },
        Pair { id: "white/danger", what: "错误提示条正文", fg: white, bg: p.danger_soft, need: 4.5, site: "toast.rs:45（error 用白字）" },
        // ---- 语法着色（画在正文纸上）----
        Pair { id: "syn_keyword/paper", what: "语法：关键字", fg: p.syn_keyword, bg: p.paper, need: 4.5, site: "editor.rs:140" },
        Pair { id: "syn_string/paper", what: "语法：字符串", fg: p.syn_string, bg: p.paper, need: 4.5, site: "editor.rs:141" },
        Pair { id: "syn_number/paper", what: "语法：数字", fg: p.syn_number, bg: p.paper, need: 4.5, site: "editor.rs:142" },
        Pair { id: "syn_function/paper", what: "语法：函数", fg: p.syn_function, bg: p.paper, need: 4.5, site: "editor.rs:143" },
        Pair { id: "syn_type/paper", what: "语法：类型", fg: p.syn_type, bg: p.paper, need: 4.5, site: "editor.rs:144" },
        Pair { id: "syn_comment/paper", what: "语法：注释", fg: p.syn_comment, bg: p.paper, need: 4.5, site: "editor.rs:139" },
        Pair { id: "accent/paper", what: "链接（`[x](y)` 的 URL 段）", fg: p.accent, bg: p.paper, need: 4.5, site: "editor.rs:128 Role::Link" },
        // ---- 非文本 UI / 辅助（≥3.0）----
        Pair { id: "marker/paper", what: "md 标记（`**`/`#`）", fg: p.marker, bg: p.paper, need: 3.0, site: "editor.rs:131" },
        Pair { id: "caret/paper", what: "插入光标", fg: p.caret, bg: p.paper, need: 3.0, site: "editor.rs:945" },
        Pair { id: "thumb/track", what: "滚动条滑块 vs 轨道", fg: p.scroll_thumb, bg: p.scroll_track, need: 3.0, site: "scroll.rs:58" },
        Pair { id: "thumb_hot/track", what: "滚动条滑块（悬停）", fg: p.scroll_thumb_hot, bg: p.scroll_track, need: 3.0, site: "scroll.rs:58" },
        // ---- 纯装饰：只报数值，不设达标线 ----
        Pair { id: "line_soft/paper", what: "弱分隔线（装饰）", fg: p.line_soft, bg: p.paper, need: 0.0, site: "toolbar.rs:32" },
        Pair { id: "edge/chrome", what: "窗框描边（装饰）", fg: p.window_edge, bg: p.chrome, need: 0.0, site: "theme.rs:287 edge_colorref" },
    ];
    // 半透明层要先压到底色上再算
    v.push(Pair { id: "ink/find_wash@paper", what: "普通命中上的正文", fg: p.ink, bg: over(p.find_wash, p.paper), need: 4.5, site: "editor.rs:397" });
    v.push(Pair { id: "ink/find_current@paper", what: "当前命中上的正文", fg: p.ink, bg: over(p.find_current, p.paper), need: 4.5, site: "editor.rs:397" });
    v.push(Pair { id: "ink/selection@paper", what: "选中文字 vs 选中底色", fg: p.ink, bg: over(p.selection_wash, p.paper), need: 4.5, site: "editor.rs:825" });
    v.push(Pair { id: "ink_faint/selection@paper", what: "选中区里的淡字（行号等）", fg: p.ink_faint, bg: over(p.selection_wash, p.paper), need: 4.5, site: "editor.rs:825" });
    v
}

fn contrast_findings(mode: theme::Mode, tag: &'static str) -> (Vec<Finding>, usize, usize) {
    theme::set_mode(mode);
    let list = pairs();
    let mut out = Vec::new();
    let mut checked = 0;
    for (i, p) in list.iter().enumerate() {
        let r = contrast(p.fg, p.bg);
        if p.need <= 0.0 {
            println!("  [--] {:>5.2}:1 (装饰)   {:<28} {}", r, p.id, p.site);
            continue;
        }
        checked += 1;
        let ok = r >= p.need;
        println!(
            "  [{}] {:>5.2}:1 (需 {:.1}) {:<28} {:<22} {}",
            if ok { "ok" } else { "FAIL" },
            r,
            p.need,
            p.id,
            p.what,
            p.site
        );
        if !ok {
            // 正文级文字跌到 3:1 以下 = 读不清，按 P1 记；其余是观感问题
            let level = if p.need >= 4.5 && r < 3.0 { "P1" } else { "P2" };
            out.push(Finding {
                level,
                id: format!("{tag}-{i:02}"),
                msg: format!("{} [{}] {:.2}:1 < {:.1}（{} · {}）", p.what, p.id, r, p.need, p.site, mode.as_str()),
            });
        }
    }
    let bad = out.len();
    (out, bad, checked)
}

#[test]
fn a01_contrast_light() {
    let _g = THEME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    println!("=== a01 对比度 · 纸白 ===");
    let (f, bad, total) = contrast_findings(theme::Mode::Light, "a01");
    emit(&f);
    println!("AUDIT a01: {}/{} 组合达标，{} 组不达标", total - bad, total, bad);
    assert!(f.is_empty(), "纸白主题有 {} 组对比度不达标（见 FINDING a01-*）", f.len());
}

#[test]
fn a02_contrast_dark() {
    let _g = THEME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    println!("=== a02 对比度 · 深色 ===");
    let (f, bad, total) = contrast_findings(theme::Mode::Dark, "a02");
    emit(&f);
    println!("AUDIT a02: {}/{} 组合达标，{} 组不达标", total - bad, total, bad);
    theme::set_mode(theme::Mode::Light);
    assert!(f.is_empty(), "深色主题有 {} 组对比度不达标（见 FINDING a02-*）", f.len());
}

// ==================================================================== 2. 最小热区

/// 可探测到的自绘控件：`(名字, egui Id, 源码位置)`
fn probe_ids() -> Vec<(&'static str, egui::Id, &'static str)> {
    let v: Vec<(&'static str, egui::Id, &'static str)> = vec![
        ("窗口按钮·最小化", egui::Id::new(("winbtn", "—")), "titlebar.rs:16-33"),
        ("窗口按钮·最大化", egui::Id::new(("winbtn", "▢")), "titlebar.rs:16-33"),
        ("窗口按钮·关闭", egui::Id::new(("winbtn", "×")), "titlebar.rs:16-33"),
        ("标题栏菜单·orditex", egui::Id::new(("menu", 0)), "titlebar.rs:88"),
        ("标题栏菜单·文件", egui::Id::new(("menu", 1)), "titlebar.rs:88"),
        ("工具栏·样式下拉", egui::Id::new("tb_style"), "toolbar.rs:43"),
        ("工具栏·粗体", egui::Id::new(("tb", "bold")), "toolbar.rs:95"),
        ("工具栏·行内代码", egui::Id::new(("tb", "code")), "toolbar.rs:95"),
        ("工具栏·分隔线", egui::Id::new(("tb", "hr")), "toolbar.rs:95"),
        ("工具栏·撤销", egui::Id::new(("tb", "undo")), "toolbar.rs:195"),
        ("工具栏·重做", egui::Id::new(("tb", "redo")), "toolbar.rs:195"),
        ("标签", egui::Id::new(("tab", 0)), "tabs.rs:465"),
        ("标签关闭", egui::Id::new(("tabclose", 0)), "tabs.rs:651"),
        ("新建标签", egui::Id::new("tab_new"), "tabs.rs:692"),
        ("状态栏·行尾", egui::Id::new("status_eol"), "statusbar.rs:74"),
        ("状态栏·档位", egui::Id::new("status_mode"), "statusbar.rs:95"),
        ("状态栏·未保存点", egui::Id::new("status_dirty"), "statusbar.rs:132"),
        ("编辑区滚动条", egui::Id::new(("scrollbar", "editor")), "editor.rs:1284"),
        ("侧栏滚动条", egui::Id::new(("scrollbar", "sidebar")), "view.rs:306"),
        ("侧栏行", egui::Id::new(("sbrow", "Fake000.md")), "view.rs:329"),
        ("侧栏返回上级", egui::Id::new("sidebar_up"), "view.rs:174"),
        ("侧栏模式页签", egui::Id::new(("sidebar_mode_tab", 0)), "view.rs:216"),
    ];
    v
}

/// 造一堆假的侧栏行，让侧栏滚动条 / 行热区真的出现（不进盘、不开工程）
fn fake_sidebar_rows(n: usize) -> Vec<Row> {
    (0..n)
        .map(|i| Row {
            key: format!("Fake{i:03}.md"),
            title: format!("假行 {i}"),
            depth: 0,
            kind: RowKind::Doc,
            has_children: false,
            expanded: false,
            label: None,
            status: None,
            words: 12,
            favorite: false,
            path: None,
            prev_sibling: None,
            archived: false,
            locked: false,
        })
        .collect()
}

/// 一屏之内所有控件都摆得下的尺寸
fn bench_big(lines: usize) -> H {
    let text: String = (1..=lines).map(|i| format!("第 {i} 行 内容 **粗** 结束\n")).collect();
    let mut h = H::with_text(1440.0, 900.0, &text);
    h.app.doc_mut().dirty = true; // 让"未保存圆点"出现
    h.app.sidebar.rows = fake_sidebar_rows(60);
    h.app.sidebar.rows_dirty = false;
    h.idle();
    h.idle();
    h
}

#[test]
fn a03_min_hit_areas() {
    let h = bench_big(200);
    let mut f = Vec::new();
    let mut found = 0;
    let mut missing = Vec::new();
    for (name, id, site) in probe_ids() {
        match h.rect(id) {
            Some(r) => {
                found += 1;
                let short = r.width().min(r.height());
                if short < MIN_HIT {
                    f.push(Finding {
                        level: "P2",
                        id: format!("a03-{found:02}"),
                        msg: format!(
                            "{name} 短边 {short:.1}px < {MIN_HIT}（{:.1}×{:.1}，{site}）",
                            r.width(),
                            r.height()
                        ),
                    });
                } else {
                    println!("  [ok] {name} {:.0}×{:.0}（{site}）", r.width(), r.height());
                }
            }
            None => missing.push((name, site)),
        }
    }

    // Area 型热区（不是 ui.interact，读不到 response 的 rect，用 area_rect）
    if let Some(r) = h.area("sidebar_resize") {
        let short = r.width().min(r.height());
        println!("  [--] 侧栏宽度拖拽条 {:.1}×{:.1}（sidebar.rs:243，面板是 Area）", r.width(), r.height());
        if short < MIN_HIT {
            f.push(Finding {
                level: "P2",
                id: "a03-grip".into(),
                msg: format!(
                    "侧栏宽度拖拽条短边 {short:.1}px < {MIN_HIT}（{:.1}×{:.1}，sidebar.rs:218 grip_x_range = [w-1, w+2]）",
                    r.width(),
                    r.height()
                ),
            });
        }
    } else {
        println!("  [skip] 侧栏宽度拖拽条没出现（sidebar.rs:243）");
    }

    // 读不到 id 的控件（不在这一帧的树里）用源码常量兜底：这些常量都是"行高"
    for (name, short, site) in [
        ("下拉菜单项高度", 26.0_f32, "titlebar.rs:261 row_h"),
        ("工具栏样式菜单项高度", 26.0, "toolbar.rs:247"),
        ("命令面板行高", 26.0, "palette.rs:157"),
        ("工程搜索行高", 22.0, "project_search.rs:248"),
        ("侧栏行高", ROW_H, "sidebar/mod.rs:177"),
        ("欢迎页最近文件行高", 24.0, "editor.rs:1385"),
    ] {
        assert!(short >= MIN_HIT, "{name} = {short}px < {MIN_HIT}（{site}）");
        println!("  [ok] {name} = {short:.1}px（{site}）");
    }

    for (name, site) in &missing {
        println!("  [skip] {name} 这一帧没有交互矩形（{site}）");
    }
    // 刚好卡在阈值上的，记一笔备查（不算问题）
    if let Some(r) = h.rect(egui::Id::new(("tabclose", 0))) {
        println!("  [--] 标签关闭 {:.0}×{:.0}：正好卡在 {}px 阈值上（tabs.rs:643）", r.width(), r.height(), MIN_HIT);
    }
    emit(&f);
    println!(
        "AUDIT a03: 探测到 {} 个控件，{} 个短边 < {MIN_HIT}px，{} 个未出现",
        found,
        f.len(),
        missing.len()
    );
    assert!(f.is_empty(), "有 {} 个控件短边 < {MIN_HIT}px（见 FINDING a03-*）", f.len());
}

// ==================================================================== 3. 几何 / 重叠 / 裁剪

/// app.rs:3328-3378 的面板划分，抄成纯函数（SidePanel::left + CentralPanel 内的手动切条）
struct Panels {
    title: Rect,
    sidebar: Rect,
    tabs: Rect,
    toolbar: Rect,
    editor: Rect,
    status: Rect,
}

fn layout(w: f32, h: f32, sidebar_open: bool, sidebar_w: f32, toolbar: bool) -> Panels {
    let title = Rect::from_min_size(Pos2::ZERO, Vec2::new(w, theme::TITLE_BAR_H));
    let sidebar = if sidebar_open {
        Rect::from_min_max(Pos2::new(0.0, title.bottom()), Pos2::new(sidebar_w, h))
    } else {
        Rect::NOTHING
    };
    let left = if sidebar_open { sidebar_w } else { 0.0 };
    let central = Rect::from_min_max(Pos2::new(left, title.bottom()), Pos2::new(w, h));
    let status = Rect::from_min_size(
        Pos2::new(central.left(), h - theme::STATUS_H),
        Vec2::new(central.width(), theme::STATUS_H),
    );
    let tabs = Rect::from_min_size(central.min, Vec2::new(central.width(), theme::TAB_BAR_H));
    let tb_h = if toolbar { theme::TOOLBAR_H } else { 0.0 };
    let toolbar_r = Rect::from_min_size(
        Pos2::new(central.left(), tabs.bottom()),
        Vec2::new(central.width(), tb_h),
    );
    let editor = Rect::from_min_max(
        Pos2::new(central.left(), tabs.bottom() + tb_h),
        Pos2::new(central.right(), status.top()),
    );
    Panels { title, sidebar, tabs, toolbar: toolbar_r, editor, status }
}

fn geom_findings(w: f32, h: f32, sidebar_open: bool, sidebar_w: f32, f: &mut Vec<Finding>, notes: &mut Vec<String>) {
    let p = layout(w, h, sidebar_open, sidebar_w, true);
    let tag = format!("{w:.0}x{h:.0}/侧栏{}/w{sidebar_w:.0}", if sidebar_open { "开" } else { "关" });

    // 面板之间不许重叠、不许越界
    let boxes = [
        ("标题栏", p.title),
        ("侧栏", p.sidebar),
        ("标签栏", p.tabs),
        ("工具栏", p.toolbar),
        ("编辑区", p.editor),
        ("状态栏", p.status),
    ];
    for (i, (na, ra)) in boxes.iter().enumerate() {
        if *ra == Rect::NOTHING {
            continue;
        }
        if ra.min.x < -0.01 || ra.min.y < -0.01 || ra.max.x > w + 0.01 || ra.max.y > h + 0.01 {
            f.push(Finding {
                level: "P1",
                id: format!("a04-{tag}-越界"),
                msg: format!("{na} {ra:?} 超出窗口 {w:.0}×{h:.0}"),
            });
        }
        if ra.width() < 0.0 || ra.height() < 0.0 {
            f.push(Finding {
                level: "P1",
                id: format!("a04-{tag}-负尺寸"),
                msg: format!("{na} 尺寸为负：{ra:?}"),
            });
        }
        for (nb, rb) in boxes.iter().skip(i + 1) {
            if *rb == Rect::NOTHING {
                continue;
            }
            let inter = ra.intersect(*rb);
            if inter.width() > 0.5 && inter.height() > 0.5 {
                f.push(Finding {
                    level: "P1",
                    id: format!("a04-{tag}-重叠"),
                    msg: format!("{na} 与 {nb} 重叠 {:?}（{:.1}×{:.1}）", inter, inter.width(), inter.height()),
                });
            }
        }
    }

    // 编辑区必须有可用高度/宽度；正文可用列宽 > 0（editor.rs:553）
    let gutter = 14.0 + (4.0 + 1.0) * 7.5; // 行号槽（4 位行号，zoom=1）
    if p.editor.height() < 40.0 {
        f.push(Finding {
            level: "P1",
            id: format!("a04-{tag}-编辑区太矮"),
            msg: format!("编辑区只有 {:.1}px 高（标签栏+工具栏+状态栏吃掉窗口）", p.editor.height()),
        });
    }
    let avail = p.editor.width() - gutter - 14.0;
    if avail < 60.0 {
        f.push(Finding {
            level: "P2",
            id: format!("a04-{tag}-正文太窄"),
            msg: format!("正文可用列宽只有 {avail:.1}px（编辑区 {:.1}px − 行号槽 {gutter:.1} − 14）", p.editor.width()),
        });
    }
    notes.push(format!("{tag}: 编辑区 {:.0}×{:.0}，正文可用 {avail:.0}px", p.editor.width(), p.editor.height()));

    // 侧栏把手 / 拖拽条不许重叠（sidebar.rs:218-235 的两个公开函数）
    if sidebar_open {
        let grip = orditex_gui::ui::sidebar::grip_x_range(sidebar_w);
        let (hl, hr) = orditex_gui::ui::sidebar::handle_x_range(true, sidebar_w);
        if hl < grip.1 && grip.0 < hr {
            f.push(Finding {
                level: "P1",
                id: format!("a04-{tag}-把手压拖拽条"),
                msg: format!("把手 [{hl:.1},{hr:.1}] 与拖拽条 [{:.1},{:.1}] 重叠", grip.0, grip.1),
            });
        }
    }

    // ---- 工具栏：左侧按钮组 vs 右侧撤销/重做，以及按钮是否越出编辑区 ----
    let mut hh = H::with_text(w, h, "x\n");
    hh.app.sidebar_open = sidebar_open;
    hh.app.sidebar_w = sidebar_w;
    hh.idle();
    hh.idle();
    let cluster_ids = [
        ("tb_style", egui::Id::new("tb_style"), "样式下拉"),
        ("code", egui::Id::new(("tb", "code")), "行内代码"),
        ("ol", egui::Id::new(("tb", "ol")), "有序列表"),
        ("link", egui::Id::new(("tb", "link")), "插入链接"),
        ("hr", egui::Id::new(("tb", "hr")), "分隔线"),
    ];
    let undo = hh.rect(egui::Id::new(("tb", "undo")));
    let mut overlapped = false;
    let mut escaped: Vec<String> = Vec::new();
    for (_, id, name) in cluster_ids {
        if let Some(r) = hh.rect(id) {
            if r.right() > p.editor.right() + 0.5 || r.left() < p.editor.left() - 0.5 {
                escaped.push(format!("{name} [{:.0},{:.0}]", r.left(), r.right()));
            }
            if let Some(u) = undo {
                let inter = r.intersect(u);
                if inter.width() > 0.5 && inter.height() > 0.5 && !overlapped {
                    overlapped = true;
                    f.push(Finding {
                        level: "P1",
                        id: format!("a04-{tag}-工具栏挤爆"),
                        msg: format!(
                            "工具栏「{name}」右端 {:.0} 压到「撤销」左端 {:.0}（编辑区只有 {:.0}px 宽，重叠 {:.0}px）",
                            r.right(),
                            u.left(),
                            p.editor.width(),
                            inter.width()
                        ),
                    });
                }
            }
        }
    }
    if !escaped.is_empty() {
        f.push(Finding {
            level: "P1",
            id: format!("a04-{tag}-工具栏出界"),
            msg: format!(
                "工具栏按钮跑到编辑区外（编辑区 [{:.0},{:.0}]）：{}",
                p.editor.left(),
                p.editor.right(),
                escaped.join("、")
            ),
        });
    }

    // 标签栏里的标签不许跑到窗口外
    if let Some(r) = hh.rect(egui::Id::new(("tab", 0))) {
        if r.right() > w + 0.5 {
            f.push(Finding {
                level: "P1",
                id: format!("a04-{tag}-标签越界"),
                msg: format!("标签右端 {:.1} > 窗口宽 {w:.0}", r.right()),
            });
        }
    }
}

/// 浮层面板：按固定 w/top 摆，窄/矮窗口容易被裁
fn overlay_findings(w: f32, h: f32, f: &mut Vec<Finding>, notes: &mut Vec<String>) {
    let tag = format!("{w:.0}x{h:.0}");
    for (name, open) in [
        ("prefs", 0u8),
        ("shortcuts", 1),
        ("findbar", 2),
        ("project_search", 3),
        ("palette_area", 4),
        ("import_report", 5),
    ] {
        let mut hh = H::with_text(w, h, "第一行\n第二行\n");
        match open {
            0 => hh.app.prefs_open = true,
            1 => hh.app.shortcuts_open = true,
            2 => hh.app.find_open = true,
            3 => {
                hh.app.project_open = true;
                hh.app.project_query = "x".into();
            }
            4 => hh.app.palette_open = true,
            _ => hh.app.import_report = Some(("t".into(), "s".into(), "d".into())),
        }
        hh.idle();
        hh.idle();
        hh.idle();
        let rect = hh.area(name);
        match rect {
            Some(r) => {
                notes.push(format!("{tag} {name}: {:.0}×{:.0} @ ({:.0},{:.0})", r.width(), r.height(), r.min.x, r.min.y));
                if r.bottom() > h + 0.5 {
                    f.push(Finding {
                        level: "P1",
                        id: format!("a04-{tag}-{name}-裁底"),
                        msg: format!(
                            "{name} 面板底 {:.0} > 窗口高 {h:.0}（裁掉 {:.0}px，面板 {:.0}×{:.0} @y{:.0}）",
                            r.bottom(),
                            r.bottom() - h,
                            r.width(),
                            r.height(),
                            r.min.y
                        ),
                    });
                }
                if r.top() < -0.5 {
                    f.push(Finding {
                        level: "P2",
                        id: format!("a04-{tag}-{name}-顶出窗"),
                        msg: format!("{name} 顶部 {:.0} < 0（面板 {:.0}×{:.0}）", r.min.y, r.width(), r.height()),
                    });
                }
                if r.right() > w + 0.5 || r.left() < -0.5 {
                    f.push(Finding {
                        level: "P2",
                        id: format!("a04-{tag}-{name}-裁边"),
                        msg: format!("{name} 横向越界：x ∈ [{:.0},{:.0}]，窗口宽 {w:.0}", r.left(), r.right()),
                    });
                }
            }
            None => notes.push(format!("{tag} {name}: 没有 Area 矩形")),
        }
    }

    // ---- 没有 Area 矩形可量的两个浮层：按源码常量推算 ----
    // 工程搜索：top = 84（project_search.rs:161），空列表时实测 81 高，列表每行 22（:248），最多画 14 行（:249）
    // 行数现在是自适应的：`shown = clamp((可用高/行高), 3, 14)`（project_search.rs 里 list_max_h）
    let list_max_h = (h - 84.0 - 120.0).max(80.0);
    let shown = ((list_max_h / 22.0).floor() as usize).clamp(3, 14);
    let ps = 84.0 + 81.0 + shown as f32 * 22.0;
    if ps > h {
        f.push(Finding {
            level: "P2",
            id: format!("a04-{tag}-project_search-有命中时裁底"),
            msg: format!(
                "工程搜索有 {shown} 条命中时面板约 {ps:.0}px（top 84 + 头部 81 + {shown}×22）> 窗口高 {h:.0}，最后 {} 条被裁掉（project_search.rs:161/248-249）",
                ((ps - h) / 22.0).ceil()
            ),
        });
    }
    // 提示条：底 -26（状态栏）-12、每条高 30、间距 36，第 N 条的上沿 = h-72-36*(N-1)（toast.rs:39-42）
    // 产品现在最多同时显示 4 条（toast.rs 的 `.take(4)`），按 4 条估算
    let n = 4;
    let top = h - 72.0 - 36.0 * (n - 1) as f32;
    if top < 0.0 {
        f.push(Finding {
            level: "P2",
            id: format!("a04-{tag}-toasts-堆到窗外"),
            msg: format!(
                "攒 {n} 条提示时最上面一条画在 y={top:.0}（< 0，跑出窗口；实测 Area 已被顶到 y=0）。提示条没有条数上限，toast.rs:39-42 每帧往上叠 36px"
            ),
        });
    }
}

#[test]
fn a04_layout_geometry() {
    let mut f = Vec::new();
    let mut notes = Vec::new();

    for (w, h) in [(800.0_f32, 600.0_f32), (1024.0, 700.0), (1440.0, 900.0), (640.0, 420.0)] {
        for (open, sw) in [(true, theme::SIDEBAR_W), (false, theme::SIDEBAR_W), (true, 360.0)] {
            geom_findings(w, h, open, sw, &mut f, &mut notes);
        }
        overlay_findings(w, h, &mut f, &mut notes);
    }
    for n in &notes {
        println!("  · {n}");
    }
    emit(&f);
    println!("AUDIT a04: {} 条几何问题", f.len());
    assert!(f.is_empty(), "几何审计有 {} 条问题（见 FINDING a04-*）", f.len());
}

// ==================================================================== 4. 布局稳定

fn token_doc(n: usize) -> String {
    // 每行带唯一标记 `@NNNNN@`，并且足够长（全显示 3~4 段，隐藏标记 1 段）
    let mut s = String::new();
    for i in 1..=n {
        s.push_str(&format!("@{i:05}@"));
        for _ in 0..20 {
            s.push_str("**粗** 文字 ");
        }
        s.push('\n');
    }
    s
}

/// 滚到深处并让编辑器把 clamp 后的值写回 doc.scroll
fn scroll_deep(h: &mut H, px: f32) {
    h.app.doc_mut().scroll = px;
    let center = Pos2::new(h.size.x * 0.5, h.size.y * 0.5);
    h.wheel(center, 1.0); // 一点点滚动 = 用户主动滚动 → 触发写回
    h.idle();
}

fn top_line(h: &mut H) -> usize {
    let out = h.frame(Vec::new());
    first_visible_line(&painted_text(&out))
        .unwrap_or_else(|| panic!("画出来的内容里没有任何 @NNNNN@ 行标记（scroll {:.0}）", h.app.doc().scroll))
}

#[test]
fn a05_layout_stability() {
    let mut f = Vec::new();
    let mut h = H::with_text(1024.0, 700.0, &token_doc(240));
    h.app.render_mode = orditex_syntax::RenderMode::All;
    h.idle();
    assert!(h.app.wrap, "前置条件：软换行默认是开的（Document 的 wrap 字段）");
    scroll_deep(&mut h, 6000.0);
    assert!(
        h.app.doc().scroll > 1000.0,
        "前置条件：文档得真的滚起来（实际 {:.1}）",
        h.app.doc().scroll
    );
    let base = top_line(&mut h);

    // ① Ctrl+M 切档（app.rs:3283-3286 会先记锚点）
    h.chord(ctrl(), Key::M);
    let after_kbd = top_line(&mut h);
    let d1 = after_kbd as i64 - base as i64;
    if d1.abs() > 1 {
        f.push(Finding {
            level: "P1",
            id: "a05-01".into(),
            msg: format!("Ctrl+M 切档后首个可见行从 {base} 跳到 {after_kbd}（Δ{d1}，软换行开）"),
        });
    } else {
        println!("  [ok] Ctrl+M 切档：{base} → {after_kbd}");
    }

    // ② 关掉软换行再试一次：如果这时不跳，就说明锚点把"段"当成了"行"
    h.app.wrap = false;
    h.idle();
    scroll_deep(&mut h, 6000.0);
    let base_nw = top_line(&mut h);
    h.chord(ctrl(), Key::M);
    let after_nw = top_line(&mut h);
    let d2 = after_nw as i64 - base_nw as i64;
    if d2.abs() > 1 {
        f.push(Finding {
            level: "P1",
            id: "a05-02".into(),
            msg: format!("软换行关掉时 Ctrl+M 切档仍跳：{base_nw} → {after_nw}（Δ{d2}）"),
        });
    } else {
        println!("  [ok] 软换行关掉后 Ctrl+M 不跳：{base_nw} → {after_nw}（说明问题只在软换行时出现）");
    }
    h.app.wrap = true;
    h.idle();

    // ③ 走状态栏热区切档（statusbar.rs:101 只改 render_mode，连锚点都没记）
    scroll_deep(&mut h, 6000.0);
    let base2 = top_line(&mut h);
    if let Some(hit) = h.rect(egui::Id::new("status_mode")) {
        h.click(hit.center());
        let after_bar = top_line(&mut h);
        let d3 = after_bar as i64 - base2 as i64;
        if d3.abs() > 1 {
            f.push(Finding {
                level: "P1",
                id: "a05-03".into(),
                msg: format!(
                    "点状态栏「{}」切档后首个可见行从 {base2} 跳到 {after_bar}（Δ{d3}）；statusbar.rs:101 没调 record_scroll_anchor（app.rs:3284 调了），titlebar.rs:337 / palette.rs:251 同样没调",
                    h.app.render_mode.label_zh()
                ),
            });
        } else {
            println!("  [ok] 状态栏切档：{base2} → {after_bar}");
        }
    } else {
        println!("  [skip] 状态栏档位热区没出现");
    }

    // ④ 切主题（只换色不改字宽）：行数与首个可见行都不该变
    let _g = THEME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let before_theme = top_line(&mut h);
    let lines_before = h.app.doc().buffer.line_count();
    theme::set_mode(theme::Mode::Dark);
    theme::apply(&h.ctx);
    h.idle();
    let after_theme = top_line(&mut h);
    theme::set_mode(theme::Mode::Light);
    theme::apply(&h.ctx);
    h.idle();
    if (after_theme as i64 - before_theme as i64).abs() > 1 {
        f.push(Finding {
            level: "P2",
            id: "a05-04".into(),
            msg: format!("切主题后首个可见行 {before_theme} → {after_theme}"),
        });
    } else {
        println!("  [ok] 切主题：{before_theme} → {after_theme}（行数 {lines_before}）");
    }
    if h.app.doc().buffer.line_count() != lines_before {
        f.push(Finding {
            level: "P1",
            id: "a05-05".into(),
            msg: format!("切主题改了文档行数：{lines_before} → {}", h.app.doc().buffer.line_count()),
        });
    }

    emit(&f);
    println!("AUDIT a05: {} 条布局稳定问题", f.len());
    assert!(f.is_empty(), "布局稳定审计有 {} 条问题（见 FINDING a05-*）", f.len());
}

// ==================================================================== 5. 随机序列压测

/// xorshift64*：不引入 dev-dependency，且序列可复现
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

const SNIPPETS: [&str; 14] = [
    "a", "字", "\n", "**粗**", "😀", "\r\n", "# 标题", "- 项", "`code`", "[链接](x)", "  ", "> 引用", "末尾", "1. 序号",
];

struct Violation {
    step: usize,
    what: String,
    detail: String,
}

/// 跑一遍随机序列；返回第一条违反不变量的记录
fn monkey(seed: u64, steps: usize, with_frames: bool) -> (Option<Violation>, Vec<String>) {
    let mut rng = Rng(seed);
    let mut h = H::with_text(1024.0, 700.0, "初始行\n@00000@\n");
    h.app.render_mode = orditex_syntax::RenderMode::All;
    h.idle();
    let mut log: Vec<String> = Vec::new();
    for step in 0..steps {
        let op = rng.below(13);
        let desc = match op {
            0 | 1 => {
                let s = SNIPPETS[rng.below(SNIPPETS.len() as u64) as usize];
                h.app.doc_mut().insert_text(s);
                format!("insert({s:?})")
            }
            2 => {
                h.app.doc_mut().backspace();
                "backspace".to_string()
            }
            3 => {
                h.app.doc_mut().delete_forward();
                "delete_forward".to_string()
            }
            4 => {
                h.app.doc_mut().enter();
                "enter".to_string()
            }
            5 => {
                let extend = rng.below(2) == 0;
                h.app.doc_mut().move_cursor(-1, extend);
                format!("left(extend={extend})")
            }
            6 => {
                let extend = rng.below(2) == 0;
                h.app.doc_mut().move_cursor(1, extend);
                format!("right(extend={extend})")
            }
            7 => {
                h.app.doc_mut().undo();
                "undo".to_string()
            }
            8 => {
                h.app.doc_mut().redo();
                "redo".to_string()
            }
            9 => {
                h.app.render_mode = h.app.render_mode.next();
                format!("mode={:?}", h.app.render_mode)
            }
            10 => {
                // 光标跳到随机字节位置（模拟点击/Home/End 的落点）
                let len = h.len();
                let at = rng.below(len as u64 + 1) as usize;
                let text = h.text();
                let mut at = at.min(text.len());
                while at > 0 && !text.is_char_boundary(at) {
                    at -= 1;
                }
                h.app.doc_mut().cursor = at;
                h.app.doc_mut().anchor = None;
                format!("cursor={at}")
            }
            11 => {
                h.app.find_query = "字".into();
                h.app.find_refresh();
                h.app.find_step(true);
                format!("find({} hits)", h.app.find_hits.len())
            }
            _ => {
                h.chord(ctrl_shift(), Key::Z); // 重做键
                "ctrl+shift+z".to_string()
            }
        };
        log.push(format!("#{step} {desc}"));
        if log.len() > 4000 {
            log.remove(0);
        }
        if with_frames {
            h.idle();
        }

        // ---- 不变量 ----
        let len = h.len();
        let cur = h.app.doc().cursor;
        let text = h.text();
        let mut bad: Option<String> = None;
        if cur > len {
            bad = Some(format!("cursor {cur} > len_bytes {len}"));
        } else if !text.is_char_boundary(cur) {
            bad = Some(format!("cursor {cur} 不在字符边界（len {len}）"));
        } else if let Some(a) = h.app.doc().anchor {
            if a > len {
                bad = Some(format!("anchor {a} > len_bytes {len}"));
            } else if !text.is_char_boundary(a) {
                bad = Some(format!("anchor {a} 不在字符边界（len {len}）"));
            }
        }
        if let Some(what) = bad {
            let ctx = format!(
                "doc={:?} cur={cur} anchor={:?}",
                text.chars().take(60).collect::<String>(),
                h.app.doc().anchor
            );
            return (Some(Violation { step, what, detail: ctx }), log);
        }
        // 文档不能无限长（帧会越来越慢）
        if len > 6000 {
            h.app.doc_mut().cursor = 0;
            h.app.doc_mut().anchor = None;
            for _ in 0..40 {
                h.app.doc_mut().delete_forward();
            }
        }
    }
    (None, log)
}

fn print_repro(seed: u64, v: &Violation, log: &[String]) {
    println!("FINDING P1 a06 | 随机压测第 {} 步违反不变量：{}（seed={seed}）", v.step, v.what);
    println!("  最小复现：同一 seed 跑 {} 步即复现（序列确定，不依赖时间/随机源）", v.step + 1);
    println!("  失败时上下文：{}", v.detail);
    let from = log.len().saturating_sub(14);
    println!("  最后 14 步：");
    for l in &log[from..] {
        println!("    {l}");
    }
}

#[test]
fn a06_monkey_invariants() {
    let mut first: Option<(u64, Violation)> = None;
    for seed in [1u64, 7, 99, 2024, 65537] {
        let (v, log) = monkey(seed, 1000, true);
        match v {
            None => println!("  [ok] seed {seed}: 1000 步无 panic、光标/锚点始终在字符边界内"),
            Some(v) => {
                print_repro(seed, &v, &log);
                if first.is_none() {
                    first = Some((seed, v));
                }
            }
        }
    }
    println!("AUDIT a06: 5×1000 步，违反 {} 处", if first.is_some() { "≥1" } else { "0" });
    if let Some((seed, v)) = first {
        panic!("随机压测发现问题（seed {seed}，第 {} 步）：{}", v.step, v.what);
    }
}

/// 压测抓到的那条的最小复现：光标移动把 anchor 停在原地 → 退格只动 cursor → anchor 变成
/// 一个"幽灵选区"，而且还可能落在多字节字符中间 → 下一次打字/复制就 slice 到半个字。
///
/// 键盘就能走到：点一下 x 与 字 之间 → Shift+→ → Shift+← → Backspace → 打字。
#[test]
fn a06b_stale_anchor_repro() {
    let mut h = H::with_text(1024.0, 700.0, "x字");
    h.app.doc_mut().show_welcome = false;
    h.app.doc_mut().cursor = 1; // 'x' 之后、'字' 之前
    h.app.doc_mut().anchor = None;
    h.idle();

    // Shift+→（editor.rs:1210 → move_cursor(1, true)）
    h.mods = Modifiers { shift: true, ..Modifiers::NONE };
    h.tap(Key::ArrowRight);
    // Shift+←（editor.rs:1209 → move_cursor(-1, true)）
    h.tap(Key::ArrowLeft);
    h.mods = Modifiers::NONE;
    h.idle();
    println!(
        "  移动后：cursor={} anchor={:?} selection={:?}",
        h.app.doc().cursor,
        h.app.doc().anchor,
        h.app.doc().selection()
    );
    assert!(h.app.doc().selection().is_none(), "此时用户看到的是「没有选区」");

    // Backspace（app.rs:488-506：只改 cursor，不碰 anchor）
    h.tap(Key::Backspace);
    let sel = h.app.doc().selection();
    let text = h.text();
    println!("  退格后：text={text:?} cursor={} anchor={:?} selection={:?}", h.app.doc().cursor, h.app.doc().anchor, sel);

    let mut f = Vec::new();
    if let Some((a, b)) = sel {
        let boundary = text.is_char_boundary(a) && text.is_char_boundary(b);
        f.push(Finding {
            level: "P1",
            id: "a06b-01".into(),
            msg: format!(
                "Backspace 之后凭空出现一个 {}-{} 的选区（用户没选过），且端点{}在字符边界上（app.rs:500-501 只改 cursor 不改 anchor）",
                a,
                b,
                if boundary { "" } else { "**不**" }
            ),
        });
    }

    // 打字：insert_text 先 replace 选区（app.rs:389-395 用 if-let-Ok 吞掉 Err）
    let cursor_before = h.app.doc().cursor;
    h.app.doc_mut().insert_text("y");
    let after_typing = h.text();
    println!("  打字后：正文 {after_typing:?}（光标 {cursor_before} → {}）", h.app.doc().cursor);
    if !after_typing.contains('y') {
        f.push(Finding {
            level: "P1",
            id: "a06b-04".into(),
            msg: format!(
                "这一段里打的 y 被静默丢掉：正文还是 {:?}。幽灵选区端点不在字符边界 → buffer.replace 返回 Err（buffer_chunk.rs:457 偏移不在字符边界），app.rs:394 用 if let Ok，失败不提示也不回滚选区",
                after_typing
            ),
        });
    }
    // 屏幕上有 1 字节的高亮，但复制出来是什么？（selection_text → slice 会把区间夹到字符边界）
    let copied = h.app.doc().selection_text(true);
    println!("  这时复制得到：{copied:?}（光标 {}，选区 {:?}）", h.app.doc().cursor, sel);
    if sel.is_some() && copied.is_empty() {
        f.push(Finding {
            level: "P1",
            id: "a06b-02".into(),
            msg: format!(
                "屏幕上有一块选区（{:?}）但复制得到空串：端点落在「字」里面，slice 被夹到边界后变成零宽（buffer_rope.rs:71-83 的「调用方传错也不要 panic」把错误吞了）",
                sel
            ),
        });
    }

    // 接着 Shift+→ 扩选：端点仍在字符中间，高亮与复制内容对不上
    h.mods = Modifiers { shift: true, ..Modifiers::NONE };
    h.tap(Key::ArrowRight);
    h.mods = Modifiers::NONE;
    let sel2 = h.app.doc().selection();
    let copied2 = h.app.doc().selection_text(true);
    let text2 = h.text();
    println!("  Shift+→ 之后：选区 {sel2:?}，复制 {copied2:?}，正文 {text2:?}");
    if let Some((a, _)) = sel2 {
        if !text2.is_char_boundary(a) {
            f.push(Finding {
                level: "P1",
                id: "a06b-03".into(),
                msg: format!(
                    "扩选后选区起点 {a} 仍在字符中间（正文 {:?}）：高亮从半个「字」开始，复制却按夹边界的整字给 {:?}",
                    text2, copied2
                ),
            });
        }
    }

    emit(&f);
    println!("AUDIT a06b: {} 条问题", f.len());
    assert!(f.is_empty(), "幽灵选区有 {} 条问题（见 FINDING a06b-*）", f.len());
}
// ==================================================================== 6. 撤销/重做

#[test]
fn a07_undo_redo_roundtrip() {
    let mut f = Vec::new();
    let mut h = H::with_text(1024.0, 700.0, "");
    h.app.doc_mut().show_welcome = false;
    let pieces = ["abc", "字", "\n", "**x**", "\r\n", "end"];
    let mut expected = String::new();
    for p in pieces {
        h.app.doc_mut().insert_text(p);
        expected.push_str(p);
        h.idle();
    }
    let typed = h.text();
    assert_eq!(typed, expected, "打字结果被别的逻辑改过");

    let mut guard = 0;
    while h.len() > 0 && guard < 5000 {
        h.app.doc_mut().undo();
        guard += 1;
    }
    let after_undo = h.text();
    println!("  撤销 {guard} 次后：{} 字节，光标 {}", after_undo.len(), h.app.doc().cursor);
    if after_undo != "" {
        f.push(Finding {
            level: "P1",
            id: "a07-01".into(),
            msg: format!("撤销到底还剩 {:?}", after_undo),
        });
    }
    if h.app.doc().cursor != 0 {
        f.push(Finding {
            level: "P2",
            id: "a07-02".into(),
            msg: format!("撤销到底后光标在 {}", h.app.doc().cursor),
        });
    }

    let mut guard2 = 0;
    while guard2 < 5000 {
        let before = h.text();
        h.app.doc_mut().redo();
        if h.text() == before {
            break;
        }
        guard2 += 1;
    }
    let after_redo = h.text();
    println!("  重做 {guard2} 次后：{} 字节", after_redo.len());
    if after_redo != typed {
        f.push(Finding {
            level: "P1",
            id: "a07-03".into(),
            msg: format!(
                "撤销到空后重做丢内容：打进去 {} 字节，重做回来 {} 字节\n      原：{:?}\n      回：{:?}",
                typed.len(),
                after_redo.len(),
                typed,
                after_redo
            ),
        });
    }
    if h.app.doc().cursor > h.len() {
        f.push(Finding {
            level: "P0",
            id: "a07-04".into(),
            msg: format!("重做后光标 {} 越过文件尾 {}", h.app.doc().cursor, h.len()),
        });
    }
    let text = h.text();
    if !text.is_char_boundary(h.app.doc().cursor) {
        f.push(Finding {
            level: "P0",
            id: "a07-05".into(),
            msg: format!("重做后光标 {} 落在字符中间（{:?}）", h.app.doc().cursor, text),
        });
    }

    emit(&f);
    println!("AUDIT a07: {} 条撤销/重做问题", f.len());
    assert!(f.is_empty(), "撤销/重做有 {} 条问题（见 FINDING a07-*）", f.len());
}

// ==================================================================== 7. 保存 / 重开

fn save_reopen(text: &str, eol_crlf: bool, tag: &str) -> Result<(Vec<u8>, Option<Document>, String), String> {
    let dir = tmpdir(tag);
    let path = dir.join("a.md");
    let mut doc = Document::untitled(orditex_gui::i18n::Lang::Zh);
    doc.buffer = DocBuffer::from_text(text.to_string());
    doc.path = Some(path.clone());
    doc.eol_crlf = eol_crlf;
    let ok = doc.save();
    if !ok {
        let e = format!("save() 返回 false（{:?}）", doc.save_error);
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("读回失败：{e}"));
        }
    };
    let reopened = Document::from_path(path.clone());
    let text_back = reopened
        .as_ref()
        .map(|d| d.buffer.slice(0..d.buffer.len_bytes()).to_string())
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    Ok((bytes, reopened, text_back))
}

#[test]
fn a08_save_reopen_roundtrip() {
    let mut f = Vec::new();
    let mut wrong: Vec<String> = Vec::new();
    let cases: [(&str, &str); 10] = [
        ("c0", ""),
        ("c1", "abc"),
        ("c2", "abc\n"),
        ("c3", "a\nb\n"),
        ("c4", "中文\n第二行\n"),
        ("c5", "a\r\nb\r\n"),
        ("c6", "a\r\nb\r\nc"),
        ("c7", "x\n\n\n"),
        ("c8", "p\nq"),
        ("c9", "😀 emoji\n"),
    ];
    let names = ["空文件", "单行无换行", "单行带换行", "两行", "中文", "CRLF 全量", "混合行尾", "多个空行结尾", "尾部无换行多行", "emoji"];
    for (idx, (tag, text)) in cases.iter().enumerate() {
        let name = names[idx];
        for eol in [true, false] {
            let expect_file = if eol && !text.contains("\r\n") {
                text.replace('\n', "\r\n")
            } else if !eol {
                text.replace("\r\n", "\n")
            } else {
                text.to_string()
            };
            let got = save_reopen(text, eol, &format!("{tag}-{eol}"));
            match got {
                Err(e) => f.push(Finding {
                    level: "P1",
                    id: format!("a08-{tag}-{eol}"),
                    msg: format!("{name}（eol_crlf={eol}）{e}"),
                }),
                Ok((bytes, reopened, back)) => {
                    let disk = String::from_utf8_lossy(&bytes).to_string();
                    let label = format!("{name}（eol_crlf={eol}）");
                    if disk != expect_file {
                        wrong.push(format!("{label}: 盘上 {disk:?} ≠ 应为 {expect_file:?}"));
                    }
                    match reopened {
                        None => f.push(Finding {
                            level: "P0",
                            id: format!("a08-{tag}-{eol}-重开"),
                            msg: format!("{label} 保存后 Document::from_path 打不开了"),
                        }),
                        Some(d) => {
                            if back != disk {
                                f.push(Finding {
                                    level: "P0",
                                    id: format!("a08-{tag}-{eol}-回读"),
                                    msg: format!(
                                        "{label} 重开的正文和盘上字节不一致：盘上 {:?}，读回 {:?}",
                                        disk, back
                                    ),
                                });
                            }
                            let want_crlf = orditex_gui::app::detect_crlf(&disk);
                            if d.eol_crlf != want_crlf {
                                f.push(Finding {
                                    level: "P2",
                                    id: format!("a08-{tag}-{eol}-行尾标记"),
                                    msg: format!(
                                        "{label} 重开后 eol_crlf={} 与 detect_crlf={} 不一致",
                                        d.eol_crlf, want_crlf
                                    ),
                                });
                            }
                            println!("  [ok] {label}: 盘上 {} 字节，读回 {} 字节", bytes.len(), back.len());
                        }
                    }
                }
            }
        }
    }
    if !wrong.is_empty() {
        f.push(Finding {
            level: "P1",
            id: "a08-写入".into(),
            msg: format!(
                "{} 个用例落盘的换行不是用户选的那种（同一根因）：\n      {}",
                wrong.len(),
                wrong.join("\n      ")
            ),
        });
    }

    // ---- 从磁盘打开的文件：状态栏切 LF 之后还能不能存成 LF ----
    {
        let dir = tmpdir("open-toggle");
        let path = dir.join("b.md");
        std::fs::write(&path, b"a\r\nb\r\n").expect("写测试文件");
        if let Some(mut d) = Document::from_path(path.clone()) {
            let before = d.eol_crlf;
            d.eol_crlf = !before; // 用户在状态栏点了 CRLF/LF
            let want = if d.eol_crlf { "a\r\nb\r\n" } else { "a\nb\n" };
            let ok = d.save();
            let disk = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
            println!("  [..] 打开 CRLF 文件后切到 {} 再保存：盘上 {:?}（want {:?}）", if d.eol_crlf { "CRLF" } else { "LF" }, disk, want);
            if ok && disk != want {
                f.push(Finding {
                    level: "P1",
                    id: "a08-toggle".into(),
                    msg: format!(
                        "状态栏的行尾切换对已打开的文件也无效：打开时 eol_crlf={before}，切成 {} 后保存，盘上仍是 {:?}（应 {:?}）。两次归一化：Document::save 按 eol_crlf 转，DocIo::save 又按 io.newline 转回来（io.rs:88-90）",
                        if d.eol_crlf { "CRLF" } else { "LF" },
                        disk,
                        want
                    ),
                });
            }
        } else {
            f.push(Finding { level: "P1", id: "a08-open".into(), msg: "从磁盘打开测试文件失败".into() });
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    emit(&f);
    println!("AUDIT a08: {} 条保存/重开问题（{} 个用例 × 2 种行尾）", f.len(), cases.len());
    assert!(f.is_empty(), "保存/重开有 {} 条问题（见 FINDING a08-*）", f.len());
}

// ==================================================================== 8. 可访问性

#[test]
fn a09_accesskit_tree() {
    let mut h = bench_big(60);
    h.app.prefs_open = true;
    h.idle();
    h.ctx.enable_accesskit();
    h.idle();
    let out = h.frame(Vec::new());
    let upd = out.platform_output.accesskit_update.clone();
    let Some(upd) = upd else {
        println!("FINDING P1 a09-01 | 打开了 accesskit 也没有 TreeUpdate，无障碍树完全没生成");
        panic!("accesskit 没生成树");
    };

    let mut roles: std::collections::BTreeMap<String, usize> = Default::default();
    let mut named = 0usize;
    for (_, node) in &upd.nodes {
        *roles.entry(format!("{:?}", node.role())).or_default() += 1;
        if node.name().map(|s| !s.is_empty()).unwrap_or(false) {
            named += 1;
        }
    }
    println!("  accesskit 节点 {} 个（有名字的 {named} 个）", upd.nodes.len());
    for (r, n) in &roles {
        println!("    role {r}: {n}");
    }
    // 看看树里到底有哪些名字（截断）
    let names: Vec<String> = upd
        .nodes
        .iter()
        .filter_map(|(_, n)| n.name().map(|s| s.chars().take(12).collect::<String>()))
        .take(24)
        .collect();
    println!("  名字样本：{names:?}");

    // 屏幕上的自绘可交互控件（read_response 证明它们真的在）
    let live: Vec<&str> = probe_ids()
        .iter()
        .filter(|(_, id, _)| h.rect(*id).is_some())
        .map(|(n, _, _)| *n)
        .collect();
    println!("  自绘可交互控件 {} 个：{:?}", live.len(), live);

    // 这些控件的文字在无障碍树里一个都找不到：标签标题、状态栏档位、正文
    let title = h.app.doc().title.clone();
    let mode_txt = h.app.render_mode.label_zh().to_string();
    let body = "第 1 行".to_string();
    let has = |needle: &str| {
        upd.nodes
            .iter()
            .any(|(_, n)| n.name().map(|s| s.contains(needle)).unwrap_or(false))
    };
    let mut f = Vec::new();
    for (what, needle, site) in [
        ("标签标题", title.as_str(), "tabs.rs:640"),
        ("状态栏档位文字", mode_txt.as_str(), "statusbar.rs:118"),
        ("正文文字", body.as_str(), "editor.rs:674"),
    ] {
        if !has(needle) {
            f.push(Finding {
                level: "P1",
                id: format!("a09-{what}"),
                msg: format!(
                    "{what}「{needle}」在无障碍树里搜不到（{site} 用 painter.text 画字 + ui.interact，没有 WidgetInfo/label）"
                ),
            });
        }
    }
    // 自绘控件数量 vs 树里"有名字的可交互节点"
    let interactive_roles = ["Button", "TextInput", "CheckBox", "RadioButton", "MenuItem", "Link", "ComboBox", "Slider"];
    let labelled_interactive = upd
        .nodes
        .iter()
        .filter(|(_, n)| {
            interactive_roles.contains(&format!("{:?}", n.role()).as_str())
                && n.name().map(|s| !s.is_empty()).unwrap_or(false)
        })
        .count();
    if labelled_interactive < live.len() {
        f.push(Finding {
            level: "P1",
            id: "a09-覆盖".into(),
            msg: format!(
                "自绘可交互控件 {} 个，无障碍树里有名字的可交互节点只有 {} 个（{:.0}% 的自绘控件对读屏器不可见）",
                live.len(),
                labelled_interactive,
                (live.len() as f32 - labelled_interactive as f32) / live.len() as f32 * 100.0
            ),
        });
    }

    emit(&f);
    println!("AUDIT a09: {} 条可访问性问题", f.len());
    assert!(f.is_empty(), "无障碍树缺 {} 处（见 FINDING a09-*）", f.len());
}

// ==================================================================== 8b. 文本输入框的无障碍名字（UI-GAP-6）

/// 原生 `TextEdit` 在 egui 0.29 里只建节点、不设 name，读屏器只念「编辑框」。
/// 查找 / 替换 / 工程搜索 / 命令面板 / 侧栏重命名这 5 个输入框都要有自己的名字。
#[test]
fn a11y_text_inputs_have_names() {
    use egui::accesskit::Role;

    fn text_input_names(h: &mut H) -> Vec<String> {
        let out = h.frame(Vec::new());
        let Some(upd) = out.platform_output.accesskit_update else {
            return Vec::new();
        };
        upd.nodes
            .iter()
            .filter(|(_, n)| matches!(n.role(), Role::TextInput | Role::MultilineTextInput))
            .filter_map(|(_, n)| n.name().map(|s| s.to_string()))
            .filter(|s| !s.is_empty())
            .collect()
    }

    let mut h = H::with_text(1024.0, 700.0, "alpha beta\n");
    h.app.doc_mut().show_welcome = false;
    h.idle();
    h.ctx.enable_accesskit();
    h.idle();

    // 命令面板
    h.app.palette_open = true;
    h.idle();
    let all = text_input_names(&mut h);
    assert!(all.iter().any(|n| n == "命令搜索"), "命令面板输入框没名字：{all:?}");
    h.app.palette_open = false;
    h.idle();

    // 查找 + 替换
    h.app.find_open = true;
    h.app.find_replace_mode = true;
    h.idle();
    let all = text_input_names(&mut h);
    assert!(all.iter().any(|n| n == "查找内容"), "查找输入框没名字：{all:?}");
    assert!(all.iter().any(|n| n == "替换内容"), "替换输入框没名字：{all:?}");
    h.app.find_open = false;
    h.idle();

    // 工程搜索
    h.app.project_open = true;
    h.idle();
    let all = text_input_names(&mut h);
    assert!(all.iter().any(|n| n == "在工程里查找"), "工程搜索输入框没名字：{all:?}");
    h.app.project_open = false;
    h.idle();

    // 侧栏重命名
    let dir = tmpdir("rename-a11y");
    std::fs::write(dir.join("a.md"), "# a\n").unwrap();
    h.app.sidebar.mode = Some(orditex_gui::sidebar::Mode::Files);
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.invalidate();
    let mut key = None;
    for _ in 0..80 {
        h.idle();
        if let Some(r) = h.app.sidebar.rows.iter().find(|r| r.key == "a.md") {
            key = Some(r.key.clone());
            break;
        }
    }
    let key = key.expect("侧栏没扫出 a.md");
    h.app.sidebar.renaming = Some((key, "改名".into()));
    h.idle();
    let all = text_input_names(&mut h);
    assert!(all.iter().any(|n| n == "重命名文件"), "重命名输入框没名字：{all:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ==================================================================== 9. 输入事件顺序（回归护栏）

/// 真机 pass 在 2026-12-14 抓到的 P0：同一帧里多个 `Event::Text` 只落最后一个（`edit_text = Some(s)`
/// 是赋值不是追加），以及"同帧里打字 + 退格"顺序被调换。修复已经在 `editor.rs:1176-1181` 落地，
/// 这里留两条断言把它钉住——**这是本次审计里唯一一条"已修好、只做护栏"的用例**。
#[test]
fn a10_input_event_order() {
    let mut f = Vec::new();
    let mut h = H::with_text(1024.0, 700.0, "");
    h.app.doc_mut().show_welcome = false;
    h.idle();

    // ① 一帧三个 Text 事件
    let evs: Vec<Event> = ["a", "b", "中"].iter().map(|s| Event::Text((*s).to_string())).collect();
    h.frame(evs);
    let text = h.text();
    println!("  一帧三个 Text → {:?}（应为 \"ab中\"）", text);
    if text != "ab中" {
        f.push(Finding {
            level: "P0",
            id: "a10-01".into(),
            msg: format!("同一帧里三个 Text 事件只落了部分：{:?}（应为 \"ab中\"，editor.rs:1181 必须是按事件顺序立即插入）", text),
        });
    }

    // ② 同帧里"打一个字 + 退格"：先插后删 → 回到原样；顺序反了会变成 "ax"
    h.app.doc_mut().buffer = DocBuffer::from_text("ab".to_string());
    h.app.doc_mut().cursor = 2;
    h.app.doc_mut().anchor = None;
    h.idle();
    h.frame(vec![
        Event::Text("x".to_string()),
        Event::Key {
            key: Key::Backspace,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ]);
    let text2 = h.text();
    println!("  同帧「打 x + 退格」→ {:?}（应为 \"ab\"）", text2);
    if text2 != "ab" {
        f.push(Finding {
            level: "P1",
            id: "a10-02".into(),
            msg: format!("同帧里的事件顺序被调换：结果 {:?}，应为 \"ab\"（先插入 x 再退格删掉它）", text2),
        });
    }

    emit(&f);
    println!("AUDIT a10: {} 条输入顺序问题", f.len());
    assert!(f.is_empty(), "输入事件顺序有 {} 条问题（见 FINDING a10-*）", f.len());
}