//! 回归：① 文件模式侧栏「目录」顺序、换文件后保留与实时标题同步；② 「检查更新」弹窗与纯逻辑。
//! 默认全部离线；真网查询用 `cargo test -p orditex-gui --test update_check_and_toc -- --ignored` 手动执行。
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::{ModalLayer, OrditexApp};
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::titlebar::{menu_items, MenuAction};
use orditex_gui::ui::update_check::{
    compare_versions, has_pe_signature, parse_release_json, AssetInfo, DownloadState, ExeUpdateState, ReleaseInfo, UpdateCheckState, UpdateStatus,
    CURRENT_VERSION, RELEASES_URL,
};

static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    fn new() -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text("正文\n".into());
        app.doc_mut().show_welcome = false;
        app.sidebar_open = true;
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(1280.0, 860.0) };
        h.idle();
        h.idle();
        h
    }
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: (1.0 / 60.0) as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += 1.0 / 60.0;
        out
    }
    fn idle(&mut self) -> FullOutput { self.frame(Vec::new()) }
    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n { out = self.idle(); }
        out
    }
    fn click(&mut self, p: Pos2) {
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }
    fn tap(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }
}

fn all_text(out: &FullOutput) -> String {
    let mut acc = Vec::new();
    fn walk(s: &egui::Shape, acc: &mut Vec<String>) {
        match s {
            egui::Shape::Text(t) => acc.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => for s in v { walk(s, acc); },
            _ => {}
        }
    }
    for c in &out.shapes { walk(&c.shape, &mut acc); }
    acc.join("\n")
}

fn text_rect_in(out: &FullOutput, label: &str, region: Rect) -> Option<Rect> {
    let mut found = None;
    fn walk(s: &egui::Shape, label: &str, region: Rect, found: &mut Option<Rect>) {
        match s {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if t.galley.text() == label && r.intersects(region) { *found = Some(r); }
            }
            egui::Shape::Vec(v) => for s in v { walk(s, label, region, found); },
            _ => {}
        }
    }
    for c in &out.shapes { walk(&c.shape, label, region, &mut found); }
    found
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/verify/toc-update-tests").join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sample_release(tag: &str) -> ReleaseInfo {
    ReleaseInfo {
        tag: tag.to_string(),
        version: tag.trim_start_matches('v').to_string(),
        title: tag.to_string(),
        html_url: RELEASES_URL.to_string(),
        notes: "修复若干问题。".into(),
        asset: Some(AssetInfo {
            name: format!("orditex-{}-win64.zip", tag.trim_start_matches('v')),
            url: format!("https://github.com/LuosuQWQ/orditex/releases/download/{tag}/orditex-win64.zip"),
            size: 5_800_000,
        }),
        exe_asset: Some(AssetInfo {
            name: "orditex.exe".into(),
            url: format!("https://github.com/LuosuQWQ/orditex/releases/download/{tag}/orditex.exe"),
            size: 8_624_128,
        }),
    }
}

// ============================================================ 侧栏目录

#[test]
fn file_mode_toc_sits_right_of_files_and_survives_switching_files() {
    let _g = lock();
    theme::set_mode(theme::Mode::Light);
    let dir = tmp_dir("sidebar-toc");
    std::fs::write(dir.join("甲.md"), "# 甲\n\n## 甲一\n\n正文。\n").unwrap();
    std::fs::write(dir.join("乙.md"), "# 乙\n\n## 乙一\n\n### 乙深一层\n\n正文。\n").unwrap();
    std::fs::write(dir.join("无标题.md"), "没有标题的正文。\n").unwrap();

    let mut h = H::new();
    assert!(h.app.project.is_none(), "plain file mode (not a project)");
    h.app.open_file_at(dir.join("甲.md"));
    h.app.sidebar.browse = Some(dir.clone());
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.invalidate();
    let out = h.settle(16);

    let panel = h.app.sidebar.panel_rect;
    assert!(panel.width() > 1.0, "sidebar panel is laid out: {panel:?}");
    // 初始状态 Files 模式：目录页签应存在且位于「文件」右侧。
    let files_tab = text_rect_in(&out, "文件", panel).expect("Files tab visible");
    let toc_tab = text_rect_in(&out, "目录", panel).expect("Contents tab visible when doc has headings");
    assert!(toc_tab.left() > files_tab.right() - 2.0, "目录 must sit to the RIGHT of 文件: files={files_tab:?} toc={toc_tab:?}");
    assert_eq!(Mode::available(false, true), vec![Mode::Files, Mode::Toc]);

    // 在「文件」列表里单击另一个有标题的文件：目录页签不得消失，内容必须是新文件的标题。
    let row_yi = h.app.sidebar.rows.iter().find(|r| r.title == "乙.md").cloned().expect("乙.md row in file sidebar");
    let row_rect = text_rect_in(&out, "乙.md", panel).expect("乙.md painted in sidebar");
    let _ = row_yi;
    h.click(row_rect.center());
    let _ = h.settle(14);

    assert_eq!(h.app.doc().title, "乙.md", "clicking sidebar file switches active doc");
    assert!(!h.app.doc().toc.is_empty(), "sidebar-opened doc must have toc populated (the reported bug)");
    assert_eq!(h.app.sidebar.mode(), Mode::Files, "still in Files mode; Contents tab stays next to it");
    let out = h.settle(4);
    let files_tab = text_rect_in(&out, "文件", panel).expect("Files tab still visible");
    let toc_tab = text_rect_in(&out, "目录", panel).expect("Contents tab still visible after switching files");
    assert!(toc_tab.left() > files_tab.right() - 2.0, "目录 stays to the right of 文件 after switching");

    // 切到「目录」页签：显示乙.md 的多级标题（乙一、乙深一层），不残留甲的标题。
    h.click(toc_tab.center());
    let out = h.settle(6);
    assert_eq!(h.app.sidebar.mode(), Mode::Toc);
    let txt = all_text(&out);
    let sidebar_txt = {
        let mut parts = Vec::new();
        for line in txt.lines() {
            if !line.contains("##") { parts.push(line); }
        }
        parts.join("\n")
    };
    assert!(text_rect_in(&out, "乙一", panel).is_some(), "乙一 heading listed in sidebar TOC:\n{sidebar_txt}");
    assert!(text_rect_in(&out, "乙深一层", panel).is_some(), "乙深一层 nested heading listed in sidebar TOC");
    assert!(text_rect_in(&out, "甲一", panel).is_none(), "previous doc's heading 甲一 must not remain in TOC");

    // 切到「无标题」文件：目录页签消失（用户规则：没有多级结构就不需要目录，也不显示）。
    h.app.sidebar.mode = Some(Mode::Files);
    h.app.sidebar.invalidate();
    let out = h.settle(14);
    let row_plain = text_rect_in(&out, "无标题.md", panel).expect("无标题.md in sidebar");
    h.click(row_plain.center());
    let out = h.settle(10);
    assert!(h.app.doc().toc.is_empty(), "doc without headings has empty toc");
    assert_eq!(Mode::available(false, !h.app.doc().toc.is_empty()), vec![Mode::Files]);
    assert!(text_rect_in(&out, "目录", panel).is_none(), "目录 tab hidden for a document with no headings");

    // 在无标题文件里输入标题：版本号变化触发同步，目录页签重新出现且内容正确。
    {
        let d = h.app.doc_mut();
        let len = d.buffer.len_bytes();
        d.buffer.replace(len..len, "\n# 新加的标题\n").unwrap();
        d.dirty = true;
    }
    // 目录刷新尾随防抖 200ms；等停手后刷新，再断言目录页签出现（原 4 帧改为 16 帧，断言强度不变）。
    let out = h.settle(16);
    assert!(text_rect_in(&out, "目录", panel).is_some(), "adding a heading makes Contents tab appear live");
    h.app.sidebar.mode = Some(Mode::Toc);
    let out = h.settle(4);
    assert!(text_rect_in(&out, "新加的标题", panel).is_some(), "live edited heading appears in Contents");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_mode_still_uses_binder_and_files_without_toc_tab() {
    let _g = lock();
    assert_eq!(Mode::available(true, true), vec![Mode::Binder, Mode::Files]);
    assert_eq!(Mode::available(true, false), vec![Mode::Binder, Mode::Files]);
}

// ============================================================ 检查更新：纯逻辑

#[test]
fn semver_comparison_handles_tags_prereleases_and_build_metadata() {
    use std::cmp::Ordering::*;
    assert_eq!(compare_versions("0.1.2", "0.1.2"), Equal);
    assert_eq!(compare_versions("v0.1.2", "0.1.2"), Equal);
    assert_eq!(compare_versions("0.1", "0.1.0"), Equal);
    assert_eq!(compare_versions("0.1.10", "0.1.2"), Greater);
    assert_eq!(compare_versions("0.2.0", "0.10.0"), Less);
    assert_eq!(compare_versions("1.0.0+build.7", "1.0.0"), Equal);
    assert_eq!(compare_versions("0.2.0-alpha.1", "0.2.0"), Less);
    assert_eq!(compare_versions("0.2.0", "0.2.0-beta.1"), Greater);
    assert_eq!(compare_versions("1.0.0-beta.2", "1.0.0-beta.10"), Less);
    assert_eq!(compare_versions("1.0.0-alpha", "1.0.0-beta"), Less);
    assert_eq!(compare_versions("0.0.9", CURRENT_VERSION), Less, "test runs against a non-zero current version");
}

#[test]
fn release_json_parsing_selects_win64_zip_and_rejects_unsafe_assets() {
    let json = serde_json::json!({
        "tag_name": "v0.2.1",
        "name": "Orditex 0.2.1",
        "html_url": "https://github.com/LuosuQWQ/orditex/releases/tag/v0.2.1",
        "body": "## 修复\n\n- 修好目录刷新\n\n- 新增检查更新\n",
        "assets": [
            {"name": "orditex-0.2.1-macos.dmg", "browser_download_url": "https://github.com/LuosuQWQ/orditex/releases/download/v0.2.1/a.dmg", "size": 9000},
            {"name": "orditex-cli.exe", "browser_download_url": "https://github.com/LuosuQWQ/orditex/releases/download/v0.2.1/orditex-cli.exe", "size": 3097088},
            {"name": "orditex.exe", "browser_download_url": "https://github.com/LuosuQWQ/orditex/releases/download/v0.2.1/orditex.exe", "size": 8624128},
            {"name": "orditex-0.2.1-win64.zip", "browser_download_url": "https://github.com/LuosuQWQ/orditex/releases/download/v0.2.1/orditex-0.2.1-win64.zip", "size": 5800000}
        ]
    }).to_string();
    let r = parse_release_json(&json).expect("valid release json");
    assert_eq!(r.tag, "v0.2.1");
    assert_eq!(r.version, "0.2.1");
    let a = r.asset.expect("win64 zip asset found");
    assert_eq!(a.name, "orditex-0.2.1-win64.zip");
    assert_eq!(a.size, 5_800_000);
    assert!(a.url.starts_with("https://github.com/LuosuQWQ/orditex/releases/download/"));
    assert!(r.notes.contains("修好目录刷新"), "notes summary contains release body: {}", r.notes);
    let exe = r.exe_asset.expect("standalone orditex.exe update asset found");
    assert_eq!(exe.name, "orditex.exe");
    assert_eq!(exe.size, 8_624_128);
    assert!(exe.url.ends_with("/v0.2.1/orditex.exe"), "exe must come from the same release: {}", exe.url);

    let bad = serde_json::json!({
        "tag_name": "v9.0.0",
        "assets": [
            {"name": "../evil.zip", "browser_download_url": "https://github.com/LuosuQWQ/orditex/releases/download/v9.0.0/e.zip", "size": 1},
            {"name": "ok.zip", "browser_download_url": "https://evil.example/ok.zip", "size": 1}
        ]
    }).to_string();
    let rb = parse_release_json(&bad).expect("release still parses");
    assert!(rb.asset.is_none(), "untrusted download URL must not be offered as a direct download");
    assert!(rb.exe_asset.is_none(), "untrusted exe URL must also be rejected");

    let rate = serde_json::json!({"message": "API rate limit exceeded for 1.2.3.4", "documentation_url": "https://docs.github.com/rest"}).to_string();
    assert!(parse_release_json(&rate).is_err());
    assert!(parse_release_json("not json").is_err());
    assert!(parse_release_json("{}").is_err());
}

#[test]
fn update_menu_item_exists_in_orditex_menu_and_modal_layer_registered() {
    let _g = lock();
    let mut app = OrditexApp::new_for_test();
    app.lang = orditex_gui::i18n::Lang::Zh;
    let zh = menu_items(&app, 0);
    let about_pos = zh.iter().position(|i| i.0 == "关于 Orditex").expect("About item");
    let upd_pos = zh.iter().position(|i| i.0 == "检查更新…").expect("检查更新… item in Orditex menu");
    assert_eq!(upd_pos, about_pos + 1, "检查更新 sits right below 关于 Orditex");
    assert!(matches!(zh[upd_pos].3, MenuAction::CheckUpdate));

    app.lang = orditex_gui::i18n::Lang::En;
    let en = menu_items(&app, 0);
    assert!(en.iter().any(|i| i.0 == "Check for updates…"), "English menu has Check for updates…");

    assert!(ModalLayer::ORDER.contains(&ModalLayer::CheckUpdate));
    assert_eq!(ModalLayer::ORDER.len(), 24);
    assert!(ModalLayer::CheckUpdate.dismissible_on_esc() && ModalLayer::CheckUpdate.blocks_editor());
}

// ============================================================ 检查更新：弹窗状态与交互（全部离线预置状态）

fn open_dialog_with(h: &mut H, status: UpdateStatus, download: DownloadState) -> FullOutput {
    h.app.update_check.open = true;
    h.app.update_check.status = status;
    h.app.update_check.download = download;
    h.settle(5)
}

#[test]
fn update_dialog_renders_all_version_states_without_auto_download() {
    let _g = lock();
    let mut h = H::new();

    // Checking
    let out = open_dialog_with(&mut h, UpdateStatus::Checking, DownloadState::Idle);
    assert!(all_text(&out).contains("正在查询"), "Checking status visible");
    assert!(h.app.key_owner().layer() == Some(ModalLayer::CheckUpdate), "CheckUpdate layer owns keyboard while open");

    // UpToDate
    let rel = sample_release(&format!("v{CURRENT_VERSION}"));
    let out = open_dialog_with(&mut h, UpdateStatus::UpToDate { release: rel }, DownloadState::Idle);
    let txt = all_text(&out);
    assert!(txt.contains("当前已是最新版本"), "up-to-date text: {txt}");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "web"))).is_some(), "到项目地址下载 always available");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "retry"))).is_some(), "重新检查 available");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "update_exe"))).is_none(), "no update-exe button when up-to-date");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "full_package"))).is_none(), "no full-package button when up-to-date");

    // UpdateAvailable with asset
    let rel2 = sample_release("v99.0.0");
    let out = open_dialog_with(&mut h, UpdateStatus::UpdateAvailable { release: rel2 }, DownloadState::Idle);
    let txt = all_text(&out);
    assert!(txt.contains("发现新版本") && txt.contains("v99.0.0"), "update available banner: {txt}");
    assert!(txt.contains("更新说明"), "release notes section shown");
    assert!(txt.contains("更新 exe") && txt.contains("获取完整包") && txt.contains("到项目地址下载"), "three explicit choices are offered: {txt}");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "update_exe"))).is_some(), "更新 exe button present when release ships orditex.exe");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "full_package"))).is_some(), "获取完整包 button present");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "web"))).is_some(), "到项目地址下载 button present");
    assert!(txt.contains("不会自动更新"), "manual-only guarantee stated in dialog");

    // Saved state offers Open containing folder, not Download
    let saved = PathBuf::from(env!("TEMP")).join("orditex-test-pkg.zip");
    let out = open_dialog_with(&mut h, UpdateStatus::UpdateAvailable { release: sample_release("v99.0.0") }, DownloadState::Saved { path: saved });
    let txt = all_text(&out);
    assert!(txt.contains("已保存更新包") && txt.contains("未安装"), "saved notice makes clear nothing was installed: {txt}");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "folder"))).is_some());
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "update_exe"))).is_some(), "can still update exe after saving a full package");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "full_package"))).is_none(), "full-package button replaced by Open folder after saving");

    // No asset in release -> still offers project download page, no direct download button
    let mut no_asset = sample_release("v99.0.0");
    no_asset.asset = None;
    no_asset.exe_asset = None;
    let _ = open_dialog_with(&mut h, UpdateStatus::UpdateAvailable { release: no_asset }, DownloadState::Idle);
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "update_exe"))).is_none());
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "full_package"))).is_none());
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "web"))).is_some());
    // Zip-only release (like v0.1.2 before exe asset upload): exe update hidden with clear notice, full package offered.
    let mut zip_only = sample_release("v99.1.0");
    zip_only.exe_asset = None;
    let out = open_dialog_with(&mut h, UpdateStatus::UpdateAvailable { release: zip_only }, DownloadState::Idle);
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "update_exe"))).is_none(), "no exe asset -> no update-exe button");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "full_package"))).is_some(), "full package fallback offered");
    assert!(all_text(&out).contains("未发布独立的 orditex.exe"), "explains missing exe asset: {}", all_text(&out));

    // Failed -> shows message + retry + web
    let out = open_dialog_with(&mut h, UpdateStatus::Failed { message: "连接超时，请检查网络或代理".into() }, DownloadState::Idle);
    assert!(all_text(&out).contains("连接超时"), "error message visible");
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "retry"))).is_some());
    assert!(h.ctx.read_response(egui::Id::new(("update_check_btn", "web"))).is_some());

    // Esc closes only the update dialog
    h.tap(Key::Escape);
    assert!(!h.app.update_check.open, "Esc closes update dialog");
}

#[test]
fn update_dialog_default_startup_never_checks_in_background() {
    let _g = lock();
    let mut app = OrditexApp::new_for_test();
    assert!(!app.update_check.open);
    assert_eq!(app.update_check.status, UpdateStatus::Idle, "startup state is Idle: no automatic update check");
    assert_eq!(app.update_check.download, DownloadState::Idle, "no automatic download");
    assert_eq!(app.update_check.exe_update, ExeUpdateState::Idle, "no automatic exe update");
    // open_and_check is only invoked by explicit user click; status transitions to Checking synchronously.
    app.update_check.open_and_check();
    assert!(app.update_check.open);
    assert_eq!(app.update_check.status, UpdateStatus::Checking);
    app.update_check.close();
}

#[test]
#[ignore = "live network: run manually with --ignored"]
fn live_github_latest_release_fetch_works() {
    let mut st = UpdateCheckState::default();
    st.open_and_check();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
    while st.is_busy() && std::time::Instant::now() < deadline {
        st.poll();
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    st.poll();
    eprintln!("LIVE UPDATE CHECK RESULT: {:?}", st.status);
    match &st.status {
        UpdateStatus::UpToDate { release } | UpdateStatus::UpdateAvailable { release } => {
            assert!(release.version.contains('.'));
            eprintln!("tag={} asset={:?}", release.tag, release.asset);
        }
        other => panic!("live fetch did not return a release status: {other:?}"),
    }
}

#[test]
fn pe_signature_validation_accepts_only_real_windows_pe_headers() {
    let mut exe = vec![0u8; 0x100];
    exe[0] = b'M'; exe[1] = b'Z';
    exe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    exe[0x80..0x84].copy_from_slice(b"PE\0\0");
    assert!(has_pe_signature(&exe), "valid MZ + PE\\0\\0 header accepted");
    let mut bad = exe.clone(); bad[0x80] = b'X'; assert!(!has_pe_signature(&bad), "wrong PE signature rejected");
    let mut bad2 = exe.clone(); bad2[0x3C..0x40].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes()); assert!(!has_pe_signature(&bad2), "out-of-bounds e_lfanew rejected without panic");
    assert!(!has_pe_signature(b"<html>not an exe</html>"), "HTML error page rejected");
    assert!(!has_pe_signature(b"MZ"), "truncated header rejected");
}
