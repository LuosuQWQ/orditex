//! 界面巡检截图驱动（**只给验收用**，不进安装包）。
//!
//! 为什么不用 `EFRAME_SCREENSHOT_TO`：eframe 0.29 的 wgpu 后端没实现那个环境变量（直接 assert）。
//! 这里和 `ui_shot` 一样走**进程内驱动**：同一份 `OrditexApp`，合成 `RawInput` 事件，
//! 最后让 eframe 读回自己的帧缓冲（`ViewportCommand::Screenshot`），存 PNG 退出。
//!
//! 用法：
//! ```text
//! ORDITEX_TOUR=<场景> ORDITEX_TOUR_OUT=<out.png> \
//!   [ORDITEX_TOUR_AT=x,y] [ORDITEX_TOUR_CLICK=1] [ORDITEX_TOUR_EXPAND=1] [ORDITEX_TOUR_HIDDEN=1] \
//!   ui_tour --project=<工程根> [文档.md] [--theme=dark] [--render=hidden]
//! ```
//! 场景：`editor` / `cards` / `prefs[:页]` / `palette` / `find` / `inspector` / `history` /
//! `stats` / `toast` / `menu:<槽位>` / `shortcuts` / `hover-row:<key 子串>` /
//! `hover-status:<id>` / `hover-view:<editor|cards>` / `click-view:<editor|cards>`。

use eframe::egui;
use orditex_gui::app::OrditexApp;

struct Drv {
    app: OrditexApp,
    frame: u32,
    scenario: String,
    out: String,
    at: Option<egui::Pos2>,
    click: bool,
    expand: bool,
    done: bool,
}

/// 把场景摆出来（第 2 帧做一次就够）。
fn setup(app: &mut OrditexApp, ctx: &egui::Context, scenario: &str) {
    use orditex_gui::ui::corkboard::MainView;
    let (name, arg) = scenario.split_once(':').unwrap_or((scenario, ""));
    match name {
        // 复现/验证：从 UI 手势切换深色（会走 persist_config → 写真实 config.json）
        "toggle-theme" => app.set_theme(orditex_gui::theme::Mode::Dark, ctx),
        "cards" => app.main_view_set(MainView::Corkboard),
        "prefs" => {
            app.prefs_open = true;
            if let Ok(p) = arg.parse::<u8>() {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), p));
            }
        }
        "palette" => app.palette_open = true,
        "find" => {
            app.find_open = true;
            if app.find_query.is_empty() {
                app.find_query = "钟楼".into();
            }
        }
        "inspector" => app.inspector_open = true,
        "history" => app.history_open = true,
        "stats" => app.stats_open = true,
        "shortcuts" => app.shortcuts_open = true,
        "menu" => app.menu_open = arg.parse::<usize>().ok(),
        "toast" => {
            let now = ctx.input(|i| i.time);
            app.toasts.push(orditex_gui::ui::toast::Toast::info("已保存到「第一卷·停摆的城」", now));
            app.toasts.push(orditex_gui::ui::toast::Toast::error("写盘失败：目标被占用，稿子仍在内存里", now));
        }
        _ => {}
    }
}

/// 悬停目标：优先用场景自带的定位（行 / 底栏 / 视图按钮），否则用 `ORDITEX_TOUR_AT`。
fn pointer_target(app: &OrditexApp, scenario: &str, at: Option<egui::Pos2>) -> Option<egui::Pos2> {
    let (name, arg) = scenario.split_once(':').unwrap_or((scenario, ""));
    match name {
        "hover-row" | "click-row" => app
            .sidebar
            .row_hits
            .iter()
            .find(|(k, _)| k.contains(arg))
            .map(|(_, r)| r.center()),
        "hover-status" | "click-status" => app.status_hits.get(arg).map(|r| r.center()),
        "hover-view" | "click-view" => {
            let h = &app.view_switch_hits;
            Some(if arg == "cards" { h.cards.center() } else { h.editor.center() })
        }
        _ => at,
    }
}

fn want_click(scenario: &str, click: bool) -> bool {
    click || scenario.starts_with("click-")
}

impl eframe::App for Drv {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        for e in raw.events.iter() {
            if let egui::Event::Screenshot { image, .. } = e {
                write_png(&self.out, image);
                self.done = true;
            }
        }
        if self.done {
            std::process::exit(0);
        }
        raw.focused = true;
        let click = want_click(&self.scenario, self.click);
        if let Some(p) = pointer_target(&self.app, &self.scenario, self.at) {
            match self.frame {
                4 | 8 => raw.events.push(egui::Event::PointerMoved(p)),
                6 if click => raw.events.push(egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }),
                7 if click => raw.events.push(egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }),
                _ => {}
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.frame == 2 {
            setup(&mut self.app, ctx, &self.scenario);
        }
        if self.expand && self.frame < 8 {
            let mut changed = false;
            for row in self.app.sidebar.rows.iter() {
                if row.kind == orditex_gui::sidebar::RowKind::Folder
                    && row.has_children
                    && !row.expanded
                    && !self.app.sidebar.expanded.contains(&row.key)
                {
                    self.app.sidebar.expanded.insert(row.key.clone());
                    changed = true;
                }
            }
            if changed {
                self.app.sidebar.invalidate();
            }
        }
        self.app.update(ctx, frame);
        self.frame += 1;
        let shoot_frame = if want_click(&self.scenario, self.click) { 16 } else { 12 };
        if self.frame == shoot_frame {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }
}

fn write_png(path: &str, img: &egui::ColorImage) {
    let (w, h) = (img.width() as u32, img.height() as u32);
    let mut buf: Vec<u8> = Vec::with_capacity((w * h * 4) as usize);
    for c in &img.pixels {
        buf.extend_from_slice(&[c.r(), c.g(), c.b(), 255]);
    }
    if let Some(parent) = std::path::Path::new(path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    image::save_buffer(path, &buf, w, h, image::ColorType::Rgba8).expect("写 PNG 失败");
}

fn main() -> eframe::Result<()> {
    let scenario = std::env::var("ORDITEX_TOUR").unwrap_or_else(|_| "editor".into());
    let out = std::env::var("ORDITEX_TOUR_OUT").unwrap_or_else(|_| "tour.png".into());
    let at = std::env::var("ORDITEX_TOUR_AT").ok().and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
    });
    let click = std::env::var("ORDITEX_TOUR_CLICK").is_ok();
    let expand = std::env::var("ORDITEX_TOUR_EXPAND").is_ok();
    let hidden = std::env::var("ORDITEX_TOUR_HIDDEN").is_ok();
    let size: Vec<f32> = std::env::var("ORDITEX_TOUR_SIZE")
        .ok()
        .and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(vec![x.trim().parse().ok()?, y.trim().parse().ok()?])
        })
        .unwrap_or_else(|| vec![1280.0, 800.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_visible(!hidden)
            .with_inner_size([size[0], size[1]])
            .with_title("orditex-tour"),
        ..Default::default()
    };
    eframe::run_native(
        "orditex-tour",
        options,
        Box::new(move |cc| {
            let app = OrditexApp::new(cc);
            Ok(Box::new(Drv { app, frame: 0, scenario, out, at, click, expand, done: false }))
        }),
    )
}
