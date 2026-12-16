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

fn main() -> eframe::Result<()> {
    install_panic_logger();
    // G5 单实例：第二次启动在这里就把老窗口提到前台并 exit(0)，不再开新窗口。
    // 返回值必须绑到变量上——Guard 一 drop 就等于把名额交出去了。
    let _single = orditex_gui::single::single_instance_or_exit(orditex_gui::single::WINDOW_TITLE);

    // 窗口尺寸分两档（用户 2026-12-13）：单开一个 md/txt → 小窗；工程 / docx / epub → 大窗。
    // 两档都要**夹进屏幕**：宽度是按"点"给的，150% 缩放下 1280 点 = 1920 物理像素，
    // 在 1280×800 的屏幕上开着，右半边和下半截整个在屏幕外（真机截图确认过）。
    let (want, min) = match orditex_gui::app::startup_shell() {
        orditex_gui::app::Shell::Compact => ((820.0, 520.0), (400.0, 260.0)),
        orditex_gui::app::Shell::Full => ((1280.0, 800.0), (720.0, 480.0)),
    };
    let (w, h) = orditex_gui::win::fit_window(want, min);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([w, h])
            .with_min_inner_size([min.0.min(w), min.1.min(h)])
            .with_title("orditex"),
        ..Default::default()
    };

    eframe::run_native(
        "orditex",
        options,
        Box::new(|cc| Ok(Box::new(OrditexApp::new(cc)))),
    )
}
