// orditex-gui 入口
#![windows_subsystem = "windows"]

use eframe::egui;
use orditex_gui::app::OrditexApp;

/// 崩溃也要留证据：debug 构建没有控制台窗口，panic 会被直接吞掉。
fn install_panic_logger() {
    std::panic::set_hook(Box::new(|info| {
        let path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("orditex-crash.log")))
            .unwrap_or_else(|| std::path::PathBuf::from("orditex-crash.log"));
        let bt = std::backtrace::Backtrace::force_capture();
        let text = format!("=== panic ===\n{info}\n\n{bt}\n");
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = f.write_all(text.as_bytes());
        }
    }));
}

/// 任务栏/Alt+Tab 使用的窗口图标：eframe 默认会画它自己的 egui 标；
/// 这里显式从随程序编译的应用 PNG 解码，保证与 exe 资源图标一致。
fn app_window_icon() -> egui::IconData {
    const PNG: &[u8] = include_bytes!("../../../assets/orditex-icon-256.png");
    match image::load_from_memory(PNG) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData { rgba: rgba.into_raw(), width, height }
        }
        Err(_) => {
            // 内嵌 PNG 在构建期固定，解码不应失败；保底留透明 1x1，绝不让启动崩溃。
            egui::IconData { rgba: vec![0, 0, 0, 0], width: 1, height: 1 }
        }
    }
}

#[cfg(windows)]
fn set_app_user_model_id() {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    // 让 Windows 把主窗与后续窗口归为同一个 Orditex 任务栏分组。
    let id: Vec<u16> = "Luosu.Orditex.Desktop\0".encode_utf16().collect();
    unsafe { let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr()); }
}

fn main() -> eframe::Result<()> {
    // 批D自包含：--install/--register、--uninstall/--unregister 在 eframe/单实例前直接走原生注册表，不启动窗口。
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = orditex_gui::associate::dispatch_args(&args) { std::process::exit(code); }
    // 更新助手模式：被 --apply-update 拉起时在单实例/界面启动前直接完成替换与重启。
    if let Some(code) = orditex_gui::ui::update_check::dispatch_apply_update(&args) { std::process::exit(code); }
    install_panic_logger();
    #[cfg(windows)]
    set_app_user_model_id();
    // G5 单实例：第二次启动在这里就把老窗口提到前台并 exit(0)，不再开新窗口。
    // 返回值必须绑到变量上——Guard 一 drop 就等于把名额交出去了。
    let _single = orditex_gui::single::single_instance_or_exit(orditex_gui::single::WINDOW_TITLE);

    // 窗口尺寸分两档（用户 2026-12-13）：单开一个 md/txt → 小窗；工程 / docx / epub → 大窗。
    // 两档都要**夹进屏幕**：宽度是按"点"给的，150% 缩放下 1280 点 = 1920 物理像素，
    // 在 1280×800 的屏幕上开着，右半边和下半截整个在屏幕外（真机截图确认过）。
    // 文件模式 / 欢迎页默认纵向 720×900（像一页竖放的手稿）；工程模式仍横向大窗。
    let layout = orditex_gui::app::startup_window_layout();
    let (want, min) = (layout.want, layout.min);
    let (w, h) = orditex_gui::win::fit_window(want, min);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([w, h])
            .with_min_inner_size([min.0.min(w), min.1.min(h)])
            .with_icon(std::sync::Arc::new(app_window_icon()))
            .with_title("Orditex"),
        // NVIDIA's desktop OpenGL path on Windows can stall frame presentation/input for ~1s (especially
        // Optimus high-performance GPU and throttled processes). Use DirectX 12 through wgpu instead, with a
        // single queued frame and uncapped present to keep clicks and titlebar dragging responsive.
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            supported_backends: eframe::wgpu::Backends::DX12,
            present_mode: eframe::wgpu::PresentMode::AutoNoVsync,
            desired_maximum_frame_latency: Some(1),
            power_preference: eframe::wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        },
        ..Default::default()
    };

    eframe::run_native(
        "Orditex",
        options,
        Box::new(|cc| Ok(Box::new(OrditexApp::new(cc)))),
    )
}
