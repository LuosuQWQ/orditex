//! 基础开销探针：一个**最小**的 eframe 窗口（只画一行字），用来看
//! 「eframe + winit + GL 驱动 + 字体」本身要多少内存。
//!
//! 有它才能回答「168 MB 里哪些是 orditex 的、哪些是框架的地板」。
//! 跑法：`cargo run --release -p orditex-gui --example efloor`
//! 窗口出现 3 秒后自己打印一次并退出（不用外部采样，也不碰 CWD）。

use std::ffi::c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Pmc {
    cb: u32,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_np: usize,
    quota_np: usize,
    pagefile: usize,
    peak_pagefile: usize,
}

#[link(name = "psapi")]
unsafe extern "system" {
    fn GetProcessMemoryInfo(h: *mut c_void, p: *mut Pmc, cb: u32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
}

fn mem() -> (f64, f64) {
    let mut p = Pmc::default();
    p.cb = std::mem::size_of::<Pmc>() as u32;
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb);
    }
    (p.ws as f64 / 1048576.0, p.pagefile as f64 / 1048576.0)
}

struct Floor {
    frames: u32,
    fonts: bool,
    w: f32,
    h: f32,
}

impl eframe::App for Floor {
    fn update(&mut self, ctx: &eframe::egui::Context, _f: &mut eframe::Frame) {
        self.frames += 1;
        eframe::egui::CentralPanel::default().show(ctx, |ui| {
            ui.label(if self.fonts { "地板测试 hello 你好世界" } else { "floor" });
        });
        ctx.request_repaint();
        // 写到文件里：hd_launch 拿不到 stdout
        if self.frames == 2 || self.frames == 120 {
            let (ws, pv) = mem();
            let line = format!(
                "frames={:<4} fonts={} {:.0}x{:.0} ws={ws:6.1} MB priv={pv:6.1} MB\n",
                self.frames, self.fonts, self.w, self.h
            );
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("work/perf/floor.txt")
                .map(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
            if self.frames == 120 {
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let fonts = std::env::var("FLOOR_FONTS").is_ok();
    // 窗口尺寸也做成可配的：看「地板的账」是不是跟着像素数走
    let w: f32 = std::env::var("FLOOR_W").ok().and_then(|v| v.parse().ok()).unwrap_or(820.0);
    let h: f32 = std::env::var("FLOOR_H").ok().and_then(|v| v.parse().ok()).unwrap_or(520.0);
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([w, h])
            .with_title("floor"),
        ..Default::default()
    };
    eframe::run_native(
        "floor",
        opts,
        Box::new(move |cc| {
            if fonts {
                orditex_gui::fonts::install(&cc.egui_ctx);
            }
            // 无障碍树（accesskit）每帧都要建一棵，看看它值多少内存/CPU
            if std::env::var("FLOOR_NOA11Y").is_ok() {
                cc.egui_ctx.disable_accesskit();
            }
            Ok(Box::new(Floor { frames: 0, fonts, w, h }))
        }),
    )
}
