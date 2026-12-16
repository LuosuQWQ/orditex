//! 截图驱动（**只给验收用**，不进安装包）。
//!
//! 为什么不用"外部脚本抢焦点 + PrintWindow"：这台机器上没有第二块真实输入桌面时，
//! 私有桌面上的 egui 窗口是 GPU 合成的，PrintWindow 抓回来是空白。这里改成
//! **进程内驱动**——同一份 `OrditexApp`，合成 `RawInput` 事件，最后让 eframe 读自己的
//! GL framebuffer（`ViewportCommand::Screenshot`），存盘退出。
//!
//! 用法（窗口开在私有桌面上，用户看不到）：
//! ```text
//! ORDITEX_NO_CONFIG_WRITE=1 ORDITEX_SHOT=<场景> ORDITEX_SHOT_OUT=<out.bmp> \
//!   ui_shot --project=D:\path\to\proj --sidebar=binder
//! ```
//! 场景：`footer` / `hover-archive` / `lock` / `archive-folder` / `ctx-menu` / `confirm`
//! （docs/32 §五、`work/verify/ui51.ps1` 一键驱动）。

use eframe::egui;
use orditex_gui::app::OrditexApp;

struct Drv {
    app: OrditexApp,
    frame: u32,
    scenario: String,
    out: String,
    done: bool,
}

/// 场景要做几步：返回 (要注入的事件, 是否在下一帧请求截图)
fn step(scenario: &str, frame: u32, app: &OrditexApp) -> (Vec<egui::Event>, bool) {
    let row = |key: &str| {
        app.sidebar
            .row_hits
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, r)| r.center())
            .unwrap_or(egui::pos2(120.0, 160.0))
    };
    let move_to = |p: egui::Pos2| egui::Event::PointerMoved(p);
    match (scenario, frame) {
        // 底栏图标：静止状态，第 3 帧就够（字体/行缓存都建好了）
        ("footer", 3) => (vec![], true),
        // 悬停文件行 → 行尾冒出归档图标（要在行缓存建好之后：第 3 帧再移指针）
        ("hover-archive", 4) => (vec![move_to(row("第一卷/第二章.md"))], false),
        ("hover-archive", 8) => (vec![move_to(row("第一卷/第二章.md"))], false),
        ("hover-archive", 12) => (vec![], true),
        // 锁定的行：锁图标一直在（不需要悬停）
        ("lock", 3) => (vec![], true),
        // 归档文件夹 + 里面的一份归档稿
        ("archive-folder", 3) => (vec![], true),
        // 右键归档文件夹 → 菜单
        ("ctx-menu", 3) => {
            let p = row(".orditex/archive");
            (
                vec![
                    move_to(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                false,
            )
        }
        ("ctx-menu", 6) => (vec![], true),
        // 点菜单第一项「清空归档」→ 二次确认卡片
        ("confirm", 3) => {
            let p = row(".orditex/archive");
            (
                vec![
                    move_to(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                false,
            )
        }
        ("confirm", 6) => {
            // 菜单第一项的位置：菜单左上角 + 4 + 半行高
            let (x, y) = match app.sidebar.menu_hits {
                Some(r) => (r.left() + 4.0 + 60.0, r.top() + 4.0 + 14.0),
                None => (160.0, 190.0),
            };
            let p = egui::pos2(x, y);
            (
                vec![
                    move_to(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                false,
            )
        }
        ("confirm", 9) => (vec![], true),
        _ => (vec![], false),
    }
}

impl eframe::App for Drv {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // 上一帧请求的截图回来了 → 存 BMP 退出
        for e in raw.events.iter() {
            if let egui::Event::Screenshot { image, .. } = e {
                write_bmp(&self.out, image);
                self.done = true;
            }
        }
        if self.done {
            std::process::exit(0);
        }
        raw.focused = true;
        let (events, _) = step(&self.scenario, self.frame, &self.app);
        raw.events.extend(events);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.update(ctx, frame);
        let (_, shoot) = step(&self.scenario, self.frame, &self.app);
        self.frame += 1;
        if shoot {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }
}

/// 24 位 BMP（无压缩）：不引依赖，PowerShell 转 PNG 一步。
fn write_bmp(path: &str, img: &egui::ColorImage) {
    let (w, h) = (img.width() as u32, img.height() as u32);
    let row_bytes = (w * 3).div_ceil(4) * 4;
    let data_size = row_bytes * h;
    let file_size = 54 + data_size;
    let mut buf: Vec<u8> = Vec::with_capacity(file_size as usize);
    buf.extend_from_slice(b"BM");
    buf.extend_from_slice(&file_size.to_le_bytes());
    buf.extend_from_slice(&[0, 0, 0, 0]);
    buf.extend_from_slice(&54u32.to_le_bytes());
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(w as i32).to_le_bytes());
    buf.extend_from_slice(&(h as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&24u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf.extend_from_slice(&data_size.to_le_bytes());
    buf.extend_from_slice(&[0u8; 16]);
    for y in (0..h).rev() {
        let mut written = 0u32;
        for x in 0..w {
            let c = img.pixels[(y * w + x) as usize];
            buf.extend_from_slice(&[c.b(), c.g(), c.r()]);
            written += 3;
        }
        while written < row_bytes {
            buf.push(0);
            written += 1;
        }
    }
    std::fs::write(path, &buf).expect("写 BMP 失败");
}

fn main() -> eframe::Result<()> {
    let scenario = std::env::var("ORDITEX_SHOT").unwrap_or_else(|_| "footer".into());
    let out = std::env::var("ORDITEX_SHOT_OUT").unwrap_or_else(|_| "shot.bmp".into());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1280.0, 800.0])
            .with_title("orditex-shot"),
        ..Default::default()
    };
    eframe::run_native(
        "orditex-shot",
        options,
        Box::new(move |cc| {
            let mut app = OrditexApp::new(cc);
            // 归档区默认收起：截图要看到里面的归档稿，先展开
            if scenario == "archive-folder" || scenario == "ctx-menu" || scenario == "confirm" {
                app.sidebar.expanded.insert(".orditex/archive".to_string());
            }
            if scenario == "hover-archive" {
                // 要悬停的正文在「第一卷」下面：先展开
                app.sidebar.expanded.insert("第一卷".to_string());
            }
            app.sidebar.invalidate();
            Ok(Box::new(Drv { app, frame: 0, scenario, out, done: false }))
        }),
    )
}
