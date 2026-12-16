//! 内存分阶段探针：不开窗口，只把「orditex + egui 自己的内存」一段一段量出来。
//!
//! 为什么需要它：用户看到「一个窗口 168 MB」，但这个数字里混着显卡驱动、输入法 DLL、
//! 窗口帧缓冲等跟窗口强相关的东西。先量出**进程内我们自己的部分**，才知道该砍哪儿。
//!
//! 跑法：`cargo run --release -p orditex-gui --example memprobe [-- <要打开的 md 路径>]`
//! 输出每一步的工作集 / 私有提交（MB）。

use std::ffi::c_void;

use orditex_gui::app::OrditexApp;
use eframe::egui;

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
    (
        p.ws as f64 / 1048576.0,
        p.pagefile as f64 / 1048576.0,
    )
}

fn step(label: &str, base: Option<(f64, f64)>) {
    let (ws, priv_) = mem();
    match base {
        Some((bws, bpr)) => println!(
            "{label:<44} ws={ws:7.1} MB (Δ{:+.1})  priv={priv_:7.1} MB (Δ{:+.1})",
            ws - bws,
            priv_ - bpr
        ),
        None => println!("{label:<44} ws={ws:7.1} MB  priv={priv_:7.1} MB"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let doc = args.first().cloned();

    step("[0] 进程刚进来", None);
    let base = mem();

    // 1) egui 上下文（不做任何字体设置）
    let ctx = egui::Context::default();
    step("[1] egui::Context::default()", Some(base));
    let base = mem();

    // 2) 装系统字体（CJK 约 19 MB 进内存）
    orditex_gui::fonts::install(&ctx);
    step("[2] fonts::install（含 CJK 字体字节）", Some(base));
    let base = mem();

    // 3) 造 app（配置 / 词表 / 会话索引）
    let mut app = OrditexApp::new_for_test();
    step("[3] OrditexApp::new_for_test", Some(base));
    let base = mem();

    // 4) 跑若干空帧：字形栅格化 + 字体图集 + 纹理管理器
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(860.0, 520.0))),
        time: Some(0.0),
        focused: true,
        ..Default::default()
    };
    // 逐帧打印：一步跳上去 = 一次性分配（字体图集之类）；
    // 每帧都涨 = 每帧都在漏（缓存无上限之类）。两种病治法完全不同。
    let mut prev = mem();
    for i in 0..12 {
        let mut r = raw.clone();
        r.time = Some(i as f64 / 60.0);
        ctx.run(r, |c| app.ui(c));
        let now = mem();
        let atlas = ctx.fonts(|f| {
            let a = f.texture_atlas();
            let g = a.lock();
            let [w, h] = g.size();
            (w, h, g.fill_ratio())
        });
        println!(
            "    atlas {}x{} = {:.1} MB (fill {:.2})",
            atlas.0,
            atlas.1,
            (atlas.0 * atlas.1 * 4) as f64 / 1048576.0,
            atlas.2
        );
        if i < 4 || i % 4 == 0 || (now.1 - prev.1).abs() > 4.0 {
            println!(
                "    帧 {i:>2}: ws={:6.1} priv={:6.1}  (dpriv {:+.1})",
                now.0, now.1, now.1 - prev.1
            );
        }
        prev = now;
    }
    step("[4] 12 帧（空文档 / 欢迎页）", Some(base));
    let base = mem();

    // 5) 打开真正的文档（公式 + 表格 + 中文），再跑几帧
    if let Some(p) = doc {
        app.open_any(std::path::PathBuf::from(&p));
        for i in 0..8 {
            let mut r = raw.clone();
            r.time = Some(i as f64 / 60.0);
            ctx.run(r, |c| app.ui(c));
        }
        step("[5] 打开文档 + 8 帧", Some(base));
        let _base = mem();
    }

    // 6) 切一次深色主题（新颜色 = 新缓存条目 + 新纹理）
    orditex_gui::theme::set_mode(orditex_gui::theme::Mode::Dark);
    orditex_gui::theme::apply(&ctx);
    for i in 0..8 {
        let mut r = raw.clone();
        r.time = Some(i as f64 / 60.0);
        ctx.run(r, |c| app.ui(c));
    }
    step("[6] 切深色 + 8 帧（两套颜色的纹理都在缓存里）", Some(base));

    let end = mem();
    println!(
        "\n合计：ws={:.1} MB／priv={:.1} MB（这部分是「进程内我们自己的」，不含窗口与 GL）",
        end.0, end.1
    );
}

