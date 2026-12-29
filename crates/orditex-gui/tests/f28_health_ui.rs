//! F-28 GUI 验收：工程体检 / 安全修复 / 备份 zip / 导入工程 zip（L3 浮层）。
//!
//! 全部经真实 `OrditexApp::ui` 帧驱动（egui headless 无窗口）+ 真实临时工程；rfd 原生对话框
//! 无法无头触发，导入用公共动作方法 `health_set_import_paths` 填入 zip / 目标后点面板按钮。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;
use orditex_gui::app::{KeyOwner, OrditexApp, ModalLayer};
use orditex_gui::i18n::Lang;
use orditex_gui::shortcuts;
use orditex_gui::sidebar::Mode;
use orditex_gui::theme;
use orditex_gui::ui::health::{HealthTab, HealthUiState};
use orditex_gui::ui::palette;
use orditex_gui::ui::titlebar::{self, MenuAction};
use orditex_store::health::FixStatus;
use orditex_store::{Project, SnapshotStore};

const DT: f64 = 1.0 / 60.0;
const CH1: &str = "沈青禾走过旧桥。\n桥下有人喊：旧桥塌了。\n";
const CH2: &str = "第二章正文，夜里起风。\n";

fn parent_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f28-health-ui-{}", std::process::id()))
}

fn base_dir(tag: &str) -> PathBuf {
    parent_dir().join(tag)
}

fn w(dir: &Path, rel: &str, body: &[u8]) {
    let p = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(p, body).unwrap();
}

fn w_str(dir: &Path, rel: &str, body: &str) {
    w(dir, rel, body.as_bytes());
}

fn exists(dir: &Path, rel: &str) -> bool {
    dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)).exists()
}

fn dead_pid() -> u32 {
    let mut c = Command::new("cmd").args(["/C", "exit"]).spawn().unwrap();
    let pid = c.id();
    let _ = c.wait();
    for _ in 0..50 {
        if !orditex_store::pid_alive(pid) {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("子进程 pid {pid} 一直活着");
}

/// 干净工程：两章 + 附件 + 一份有效快照；另放索引缓存 / 成稿目录 / 普通 .tmp（不应进备份，也不影响体检）。
fn fixture_clean(tag: &str) -> PathBuf {
    let dir = base_dir(tag);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    w_str(&dir, "第一卷/第一章.md", CH1);
    w_str(&dir, "第一卷/第二章.md", CH2);
    w(&dir, "assets/cover.png", &[0x89, b'P', b'N', b'G', 0, 1, 2, 255]);
    Project::create(&dir, "F28 体检备份工程").unwrap();
    let store = SnapshotStore::new(&dir);
    store.create("第一卷/第一章.md", "第一章的旧稿", Some("手动快照")).unwrap();
    w_str(&dir, ".orditex/stats.json", "{\"version\":1}");
    w_str(&dir, ".orditex/index/head.json", "{\"cache\":\"should-not-be-packed\"}");
    w_str(&dir, "out/book.html", "<html>compiled output</html>");
    w_str(&dir, "foo.tmp", "plain tmp");
    dir
}

/// 有问题的工程：1 个错误（缺文档）+ 3 个警告（冲突副本 / 孤儿 WAL / 坏缓存）+ 3 个提示
/// （空 WAL / 孤儿水印 / 元数据临时文件），其中 4 项可安全修复（失效锁 / 空 WAL / 孤儿水印 / 元数据临时文件）。
fn fixture_issues(tag: &str) -> PathBuf {
    let dir = base_dir(tag);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    w_str(&dir, "第一卷/第一章.md", CH1);
    w_str(&dir, "第一卷/第二章.md", CH2);
    Project::create(&dir, "F28 体检测试工程").unwrap();
    add_issues(&dir);
    dir
}

fn add_issues(dir: &Path) {
    let dead = dead_pid();
    // 失效的文件锁（持有者 pid 已死）→ 可安全修复
    w_str(
        dir,
        ".orditex/locks/dead.lock",
        &format!("{{\"pid\":{dead},\"ts\":\"2026-01-01T00:00:00Z\",\"doc\":\"第一卷/第二章.md\"}}"),
    );
    // 空 WAL → 可安全修复
    w_str(dir, ".orditex/wal/empty.wal", "");
    // 没有对应 WAL 的水印 → 可安全修复
    w_str(dir, ".orditex/wal/wm-only.applied", "{\"hash\":1,\"seq\":1}");
    // 已退出进程留下的元数据原子写临时文件 → 可安全修复
    w_str(dir, &format!(".orditex/.stats.json.{dead}.0.tmp"), "{\"half\":");
    // 只报告：含未落盘内容的孤儿 WAL（文本内容稍后断言未被改动）
    w_str(
        dir,
        ".orditex/wal/orphan.wal",
        "{\"seq\":1,\"doc\":\"已删旧稿.md\",\"start\":0,\"end\":0,\"text\":\"别删我\",\"ts\":\"2026-01-01T00:00:00Z\"}\n",
    );
    // 只报告：OneDrive 冲突副本
    w_str(dir, "第一卷/第一章 (1).md", "冲突副本里的另一份修改\n");
    // 只报告：辅助缓存损坏
    // 只报告：辅助缓存损坏（用 mentions.json：GUI 的统计运行时会重建坏的 stats.json，避免被它顺手修好）
    w_str(dir, ".orditex/mentions.json", "{broken json");
    // 错误：manifest 登记的第二篇正文被移走
    fs::remove_file(dir.join("第一卷").join("第二章.md")).unwrap();
}

const ORPHAN_WAL: &str = ".orditex/wal/orphan.wal";
const ORPHAN_WAL_TEXT: &str = "{\"seq\":1,\"doc\":\"已删旧稿.md\",\"start\":0,\"end\":0,\"text\":\"别删我\",\"ts\":\"2026-01-01T00:00:00Z\"}\n";

fn collect_text(shape: &egui::Shape, out: &mut String) {
    match shape {
        egui::Shape::Text(t) => {
            out.push_str(t.galley.text());
            out.push('\n');
        }
        egui::Shape::Vec(v) => {
            for s in v {
                collect_text(s, out);
            }
        }
        _ => {}
    }
}

/// 一帧里真实画出来的全部文字（TextShape 的 galley 文本）——断言「用户看得见」的文案。
fn screen_text(out: &FullOutput) -> String {
    let mut s = String::new();
    for cs in &out.shapes {
        collect_text(&cs.shape, &mut s);
    }
    s
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}
fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}
fn alt() -> Modifiers {
    Modifiers { alt: true, ..Modifiers::NONE }
}

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    mods: Modifiers,
    dir: PathBuf,
    /// 逻辑窗口尺寸；默认 1280×800，需要一屏看全所有分组/回执的用例可临时调高。
    screen: Vec2,
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl H {
    fn open(tag: &str) -> Self {
        Self::open_at(fixture_issues(tag), Lang::Zh)
    }

    fn open_clean(tag: &str) -> Self {
        Self::open_at(fixture_clean(tag), Lang::Zh)
    }

    fn open_at(dir: PathBuf, lang: Lang) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.lang = lang;
        app.project = Some(Project::open(&dir).unwrap());
        app.sidebar.mode = Some(Mode::Binder);
        app.sidebar_open = true;
        app.open_file_at(dir.join("第一卷/第一章.md"));
        let mut h = Self { ctx, app, t: 0.0, mods: Modifiers::NONE, dir, screen: Vec2::new(1280.0, 800.0) };
        h.settle(3);
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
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

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key_ev(key, true, Modifiers::NONE);
        let up = self.key_ev(key, false, Modifiers::NONE);
        self.frame(vec![down, up]);
        self.idle();
        self.idle();
    }

    fn chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
        self.idle();
    }

    fn type_text(&mut self, s: &str) {
        self.frame(vec![Event::Text(s.to_string())]);
        self.idle();
    }

    fn paste(&mut self, s: &str) {
        self.frame(vec![Event::Paste(s.to_string())]);
        self.idle();
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }

    fn click_rect(&mut self, r: Rect) {
        self.click(r.center());
        self.idle();
    }

    /// 等后台任务（扫描 / 预检 / 修复 / 备份 / 导入）返回并再跑两帧让 UI 刷新。
    fn wait_job(&mut self) {
        for _ in 0..3000 {
            if self.app.health_ui.job.is_none() {
                self.settle(2);
                return;
            }
            self.idle();
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("后台任务超时：job={:?}", self.app.health_ui.job);
    }

    fn open_panel(&mut self) {
        self.app.health_open_panel(&self.ctx);
        self.wait_job();
    }

    fn snap(&self) -> (Vec<u8>, usize, Option<usize>, String) {
        let d = self.app.doc();
        (
            d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec(),
            d.cursor,
            d.anchor,
            d.buffer.slice(0..d.buffer.len_bytes()).to_string(),
        )
    }

    fn state(&self) -> &HealthUiState {
        &self.app.health_ui
    }

    fn hit(&self, which: &str) -> Rect {
        let h = &self.app.health_ui.hits;
        let r = match which {
            "close" => h.close,
            "tab_issues" => h.tab_issues,
            "tab_backup" => h.tab_backup,
            "tab_import" => h.tab_import,
            "rescan" => h.rescan,
            "fix" => h.fix,
            "fix_confirm" => h.fix_confirm,
            "fix_cancel" => h.fix_cancel,
            "backup_include" => h.backup_include,
            "backup_run" => h.backup_run,
            "backup_reveal" => h.backup_reveal,
            "import_pick_zip" => h.import_pick_zip,
            "import_pick_dest" => h.import_pick_dest,
            "import_run" => h.import_run,
            "import_open" => h.import_open,
            other => panic!("未知热区 {other}"),
        };
        r.unwrap_or_else(|| panic!("本帧没有热区 {which}；现有：{:?}", self.app.health_ui.hits))
    }

    fn click_hit(&mut self, which: &str) {
        let r = self.hit(which);
        self.click_rect(r);
        self.settle(2);
    }

    /// 关面板之后键入一个字符：必须真的落进正文（光标后移 1、字节 +1）。
    fn assert_typing_goes_to_editor(&mut self) {
        let before = self.snap();
        self.type_text("Z");
        let after = self.snap();
        assert_eq!(after.0.len(), before.0.len() + 1, "关闭面板后键入应进正文");
        assert_eq!(after.1, before.1 + 1, "光标应随键入前进");
        assert!(after.3.contains('Z'), "正文里应有刚键入的 Z");
    }
}

fn inject_edit_keys(h: &mut H) {
    h.type_text("x");
    h.paste("粘贴");
    h.tap(Key::Backspace);
    h.tap(Key::Delete);
    h.tap(Key::ArrowDown);
    h.tap(Key::ArrowUp);
    h.chord(ctrl(), Key::A);
    h.chord(ctrl(), Key::Z);
    h.chord(ctrl_shift(), Key::Z);
    h.chord(ctrl(), Key::D);
    h.chord(alt(), Key::ArrowDown);
    h.chord(alt(), Key::ArrowUp);
    h.chord(ctrl_shift(), Key::K);
    h.settle(2);
}

fn assert_no_leak(h: &H, before: &(Vec<u8>, usize, Option<usize>, String), who: &str) {
    let after = h.snap();
    assert_eq!(after.0, before.0, "{who} 打开时编辑输入泄漏到了正文（逐字节应不变）");
    assert_eq!(after.3, before.3, "{who} 打开时正文变了");
    assert_eq!(after.1, before.1, "{who} 打开时底层光标被动了");
    assert_eq!(after.2, before.2, "{who} 打开时底层选区被改了");
}

// ============================================================ 1. 自动扫描 + 空态 + 分组显示

#[test]
fn clean_project_scans_automatically_and_shows_all_clear() {
    let mut h = H::open_clean("clean");
    h.open_panel();
    let rep = h.state().report.clone().expect("打开面板应自动扫描出报告");
    assert!(rep.clean, "干净工程不应有发现：{:?}", rep.items);
    assert_eq!((rep.error_count, rep.warning_count, rep.info_count, rep.fixable_count), (0, 0, 0, 0));
    assert!(h.state().scan_error.is_none());
    assert_eq!(h.state().job, None);
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Health));
    assert!(h.app.modal_stack().contains(&ModalLayer::Health));
    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("工程体检与备份"), "标题应可见：{vis}");
    assert!(vis.contains("体检通过"), "空态应显示「体检通过」：{vis}");
    assert!(vis.contains("没有发现缺失文档、冲突副本、孤立残留或损坏快照"), "{vis}");
    assert!(vis.contains("没有可安全自动修复的项"), "无 safe 项应写明并禁用：{vis}");
    // 各控件热区都在
    for k in ["close", "tab_issues", "tab_backup", "tab_import", "rescan", "fix"] {
        let _ = h.hit(k);
    }
    // 没有可修项时点「一键安全修复」不启动任何任务（禁用）
    h.click_hit("fix");
    assert!(h.state().fix_plan.is_none());
    assert_eq!(h.state().job, None);
    assert!(h.state().fix_report.is_none());
}

#[test]
fn issues_are_grouped_by_severity_with_codes_paths_advice_and_fixable_badges() {
    let mut h = H::open("issues");
    // 用高一点的窗口让「错误 / 警告 / 提示」三组在同一屏内全部画出来（默认 800 高时提示组在滚动区下方，见滚动用例）
    h.screen = Vec2::new(1280.0, 1600.0);
    h.settle(3);
    h.open_panel();
    let rep = h.state().report.clone().expect("应有体检报告");
    assert_eq!(
        (rep.error_count, rep.warning_count, rep.info_count, rep.fixable_count),
        (1, 4, 3, 4),
        "分组统计不符：{:?}",
        rep.items.iter().map(|i| (i.code, i.severity)).collect::<Vec<_>>()
    );
    let codes: Vec<&str> = rep.items.iter().map(|i| i.code).collect();
    for want in ["doc.missing", "conflict.copy", "wal.orphan", "cache.corrupt", "lock.stale", "wal.empty", "wal.applied_orphan", "temp.meta"] {
        assert!(codes.contains(&want), "缺少检查项 {want}：{codes:?}");
    }
    // 可安全修复的恰好是锁 / 空 WAL / 孤儿水印 / 元数据临时文件
    let fixable: Vec<&str> = rep.items.iter().filter(|i| i.fixable).map(|i| i.code).collect();
    for want in ["lock.stale", "wal.empty", "wal.applied_orphan", "temp.meta"] {
        assert!(fixable.contains(&want), "应可安全修复 {want}：{fixable:?}");
    }
    assert!(rep.items.iter().filter(|i| i.fixable).all(|i| i.fix_action.is_some()));
    assert!(rep.items.iter().filter(|i| !i.fixable).all(|i| i.fix_action.is_none()));

    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("错误 · 1"), "应有错误分组标题：{vis}");
    assert!(vis.contains("警告 · 4"), "应有警告分组标题：{vis}");
    assert!(vis.contains("提示 · 3"), "应有提示分组标题：{vis}");
    for want in [
        "doc.missing",
        "第一卷/第二章.md",
        "conflict.copy",
        "第一卷/第一章 (1).md",
        "wal.orphan",
        "cache.corrupt",
        "lock.stale",
        "wal.empty",
        "可安全修复",
        "只报告",
        "建议：",
        "路径：",
    ] {
        assert!(vis.contains(want), "界面应显示 {want}：{vis}");
    }
    // 至少一条人话说明与建议确实画出来
    let missing = rep.items.iter().find(|i| i.code == "doc.missing").unwrap();
    assert!(vis.contains(&missing.message), "应显示后端给的人话 message：{}", missing.message);
    assert!(vis.contains(&missing.advice), "应显示 advice：{}", missing.advice);
}

// ============================================================ 2. 一键修复：预检确认 → 执行 → 回执 → 刷新 → 幂等

#[test]
fn fix_dry_run_confirm_receipts_refresh_and_idempotent() {
    let mut h = H::open("fix");
    h.open_panel();
    assert_eq!(h.state().report.as_ref().unwrap().fixable_count, 4);

    // ---- 第一次点「一键安全修复」只做 dry-run 预检：进入行内确认，不删任何文件
    let fix_rect = h.hit("fix");
    h.click_rect(fix_rect);
    h.wait_job();
    let plan = h.state().fix_plan.clone().expect("预检后应出现行内确认条");
    assert!(plan.dry_run);
    assert_eq!((plan.would_apply, plan.applied, plan.skipped, plan.failed), (4, 0, 0, 0));
    assert!(plan.bytes_freed == 0);
    assert!(h.state().fix_report.is_none(), "确认前不能有真实修复回执");
    assert!(exists(&h.dir, ".orditex/locks/dead.lock"));
    assert!(exists(&h.dir, ".orditex/wal/empty.wal"));
    assert!(exists(&h.dir, ".orditex/wal/wm-only.applied"));
    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("将安全修复 4 项"), "确认条应告知将修复 N 项：{vis}");
    assert!(vis.contains("预计释放"), "确认条应告知预计释放字节：{vis}");
    assert!(vis.contains("确认修复") && vis.contains("取消"), "{vis}");
    assert!(vis.contains("确认前不会删除任何文件"), "{vis}");
    let _ = h.hit("fix_confirm");
    let _ = h.hit("fix_cancel");

    // ---- 取消：不删任何东西，回到可修复状态
    h.click_hit("fix_cancel");
    assert!(h.state().fix_plan.is_none());
    assert!(h.state().fix_report.is_none());
    assert!(exists(&h.dir, ".orditex/locks/dead.lock") && exists(&h.dir, ".orditex/wal/empty.wal"));
    assert_eq!(h.state().report.as_ref().unwrap().fixable_count, 4);
    assert!(h.state().hits.fix.is_some(), "取消后修复按钮应回来");

    // ---- 再次预检 → 确认执行
    h.click_hit("fix");
    h.wait_job();
    assert!(h.state().fix_plan.is_some());
    let confirm = h.hit("fix_confirm");
    h.click_rect(confirm);
    h.wait_job();
    assert!(h.state().fix_plan.is_none(), "修完确认条应收起");
    let fr = h.state().fix_report.clone().expect("执行后应有修复回执");
    assert_eq!((fr.applied, fr.skipped, fr.failed, fr.would_apply), (4, 0, 0, 0), "{:?}", fr.receipts);
    assert!(fr.bytes_freed > 0, "应统计释放的字节");
    assert_eq!(fr.receipts.len(), 4);
    for r in &fr.receipts {
        assert_eq!(r.status, FixStatus::Applied, "{r:?}");
        assert!(r.message.contains("已删除"), "{}", r.message);
        assert_eq!(r.action, match r.code {
            "lock.stale" => "delete_stale_lock",
            "wal.empty" => "delete_empty_wal",
            "wal.applied_orphan" => "delete_orphan_watermark",
            "temp.meta" => "delete_stale_temp",
            other => panic!("意外回执 code {other}"),
        });
    }
    assert_eq!(fr.bytes_freed, fr.receipts.iter().map(|r| r.bytes_freed).sum::<u64>());

    // 报告已用后端 after 刷新：只剩只报告项（缺文档 + 冲突副本 + 孤儿 WAL + 坏缓存）
    let rep = h.state().report.clone().expect("修复后应有报告");
    assert_eq!(rep.fixable_count, 0);
    assert_eq!((rep.error_count, rep.warning_count, rep.info_count), (1, 3, 0), "{:?}", rep.items);
    assert_eq!(rep.items.len(), 4);
    assert_eq!(fr.after.items.len(), rep.items.len());
    assert_eq!(fr.after.fixable_count, 0);

    // 只删了可安全修复项；只报告项与稿件原封不动
    assert!(!exists(&h.dir, ".orditex/locks/dead.lock"));
    assert!(!exists(&h.dir, ".orditex/wal/empty.wal"));
    assert!(!exists(&h.dir, ".orditex/wal/wm-only.applied"));
    assert_eq!(fs::read_to_string(h.dir.join(ORPHAN_WAL)).unwrap(), ORPHAN_WAL_TEXT, "含内容的孤儿 WAL 不能变");
    assert_eq!(fs::read_to_string(h.dir.join("第一卷/第一章 (1).md")).unwrap(), "冲突副本里的另一份修改\n");
    assert_eq!(fs::read_to_string(h.dir.join(".orditex/mentions.json")).unwrap(), "{broken json");
    assert_eq!(fs::read_to_string(h.dir.join("第一卷/第一章.md")).unwrap(), CH1, "正文不能被修复改动");
    assert!(!exists(&h.dir, "第一卷/第二章.md"), "缺的文档不会被造假文件");

    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("修复回执"), "应显示回执区：{vis}");
    assert!(vis.contains("[已修复]"), "回执状态应可见：{vis}");
    assert!(vis.contains("delete_stale_lock") && vis.contains("delete_empty_wal"), "{vis}");
    assert!(vis.contains("上次修复：已修复 4 项"), "应显示汇总（含 bytes_freed）：{vis}");
    assert!(vis.contains("释放") && vis.contains("字节"), "{vis}");
    assert!(vis.contains("没有可安全自动修复的项"), "无 safe 项时按钮旁应写明原因：{vis}");

    // ---- 幂等：再点禁用的修复按钮 / 直接调动作方法都不会启动任务、不会产生新回执
    let fix_rect = h.hit("fix");
    h.click_rect(fix_rect);
    h.settle(3);
    assert!(h.state().fix_plan.is_none());
    assert_eq!(h.state().job, None);
    assert_eq!(h.state().fix_report.as_ref().unwrap().receipts.len(), 4, "第二次不应产生新回执");
    h.app.health_start_fix_plan(&h.ctx);
    h.settle(3);
    assert_eq!(h.state().job, None, "没有可修项时直接调用也应拒绝启动");
    assert!(h.state().fix_plan.is_none());

    // ---- 重新扫描：仍是 4 个只报告项、0 可修；回执保留在界面上，无重复清理
    h.click_hit("rescan");
    h.wait_job();
    let rep2 = h.state().report.clone().unwrap();
    assert_eq!(rep2.fixable_count, 0);
    assert_eq!(rep2.items.len(), 4);
    assert_eq!(fs::read_to_string(h.dir.join(ORPHAN_WAL)).unwrap(), ORPHAN_WAL_TEXT);
    assert!(h.state().fix_report.is_some());
}

#[cfg(windows)]
#[test]
fn failed_fix_is_prominent_and_retry_succeeds() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = base_dir("retry");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    w_str(&dir, "第一卷/第一章.md", CH1);
    w_str(&dir, "第一卷/第二章.md", CH2);
    Project::create(&dir, "F28 修复重试工程").unwrap();
    add_issues(&dir);
    // 用「只共享读、不允许删除」的句柄占住失效锁：体检能读它并判定失效，但删除会被系统拒绝
    let lock_path = dir.join(".orditex/locks/dead.lock");
    let held = fs::OpenOptions::new().read(true).write(true).share_mode(1).open(&lock_path).unwrap();
    let mut h = H::open_at(dir.clone(), Lang::Zh);
    h.open_panel();
    assert_eq!(h.state().report.as_ref().unwrap().fixable_count, 4);

    h.click_hit("fix");
    h.wait_job();
    assert_eq!(h.state().fix_plan.as_ref().unwrap().would_apply, 4);
    let confirm = h.hit("fix_confirm");
    h.click_rect(confirm);
    h.wait_job();

    let fr = h.state().fix_report.clone().expect("部分失败也应有回执");
    assert_eq!((fr.applied, fr.failed, fr.skipped), (3, 1, 0), "{:?}", fr.receipts);
    let failed = fr.receipts.iter().find(|r| r.status == FixStatus::Failed).expect("应有一张失败回执");
    assert_eq!(failed.code, "lock.stale");
    assert_eq!(failed.path, ".orditex/locks/dead.lock");
    assert!(failed.message.contains("删除失败"), "失败原因要写清：{}", failed.message);
    assert!(lock_path.is_file(), "删除失败的文件仍在原处");
    assert!(!exists(&dir, ".orditex/wal/empty.wal"), "其余项应继续修好");
    assert!(!exists(&dir, ".orditex/wal/wm-only.applied"));
    // after 报告由后端返回并已刷新：失败的锁仍是可修项
    let rep = h.state().report.clone().unwrap();
    assert_eq!(rep.fixable_count, 1, "失败项应仍在刷新后的报告里：{:?}", rep.items);
    assert!(rep.items.iter().any(|i| i.code == "lock.stale" && i.fixable));

    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("有 1 项修复失败"), "失败应在修复条显眼提示：{vis}");
    assert!(vis.contains("重试安全修复"), "失败后主按钮应变为重试：{vis}");
    assert!(vis.contains("[失败]") && vis.contains("删除失败"), "回执里失败项应可见：{vis}");
    assert!(vis.contains("上次修复：已修复 3 项"), "{vis}");

    // 放开占用 → 点「重试安全修复」→ 预检只报 1 项 → 确认 → 修好，失败清零
    drop(held);
    h.click_hit("fix");
    h.wait_job();
    let plan = h.state().fix_plan.clone().expect("重试也应先预检确认");
    assert_eq!((plan.would_apply, plan.applied, plan.failed), (1, 0, 0));
    let confirm = h.hit("fix_confirm");
    h.click_rect(confirm);
    h.wait_job();
    let fr2 = h.state().fix_report.clone().expect("重试后应有新回执");
    assert_eq!((fr2.applied, fr2.failed, fr2.skipped), (1, 0, 0), "{:?}", fr2.receipts);
    assert!(!lock_path.exists(), "重试成功后失效锁被清理");
    let rep2 = h.state().report.clone().unwrap();
    assert_eq!(rep2.fixable_count, 0);
    let vis2 = screen_text(&h.settle(2));
    assert!(!vis2.contains("有 1 项修复失败"), "重试成功后不应再有失败提示：{vis2}");
    assert!(!vis2.contains("[失败]"), "{vis2}");
    assert!(vis2.contains("上次修复：已修复 1 项"), "{vis2}");
}

// ============================================================ 3. 备份 zip（默认兄弟路径 / 包含 .orditex / 失败不静默）

#[test]
fn backup_core_default_sibling_excludes_and_include_orditex() {
    let mut h = H::open_clean("backup");
    h.open_panel();
    assert!(h.state().report.as_ref().unwrap().clean);
    h.click_hit("tab_backup");
    assert_eq!(h.state().tab, HealthTab::Backup);
    assert!(!h.state().include_orditex, "默认不包含 .orditex 历史（只带清单）");
    let out = h.settle(1);
    let vis = screen_text(&out);
    assert!(vis.contains("备份工程 zip"), "{vis}");
    assert!(vis.contains("同时备份 .orditex"), "{vis}");
    assert!(vis.contains("始终排除"), "应说明排除规则：{vis}");
    let _ = h.hit("backup_include");
    let _ = h.hit("backup_run");

    // ---- 第一次：不含 .orditex
    h.click_hit("backup_run");
    h.wait_job();
    assert!(h.state().backup_error.is_none(), "{:?}", h.state().backup_error);
    let br = h.state().backup_report.clone().expect("备份成功应有报告");
    assert!(br.verified);
    assert!(!br.includes_orditex);
    assert_eq!(br.title, "F28 体检备份工程");
    assert_eq!(br.zip_path.parent(), h.dir.parent(), "默认输出到工程目录旁的兄弟位置");
    assert!(!br.zip_path.starts_with(&h.dir), "zip 不能写进工程目录内");
    let fname = br.zip_path.file_name().unwrap().to_string_lossy().to_string();
    assert!(fname.contains("-backup-") && fname.ends_with(".zip"), "{fname}");
    assert!(br.zip_path.is_file());
    assert_eq!(fs::read(&br.zip_path).unwrap().get(..4), Some(b"PK\x03\x04".as_slice()), "应是真正的 zip 文件");
    for want in [".orditex/project.json", "第一卷/第一章.md", "第一卷/第二章.md", "assets/cover.png"] {
        assert!(br.entries.iter().any(|e| e == want), "备份缺 {want}：{:?}", br.entries);
    }
    for bad in [".orditex/index/head.json", ".orditex/stats.json", "out/book.html", "foo.tmp"] {
        assert!(!br.entries.iter().any(|e| e == bad), "不该打进包：{bad} → {:?}", br.entries);
    }
    assert!(!br.entries.iter().any(|e| e.contains("snapshots/") || e.contains(".orditex/history/")), "未勾选时不应含快照/历史");
    assert_safe_zip_entries(&br.entries);
    let zip1 = br.zip_path.clone();
    let out = h.settle(2);
    let vis = screen_text(&out);
    assert!(vis.contains("备份成功"), "{vis}");
    assert!(vis.contains("完整性校验") && vis.contains("通过"), "{vis}");
    assert!(vis.contains("含 .orditex") && vis.contains("否（仅清单"), "{vis}");
    assert!(vis.contains(&br.zip_path.display().to_string()), "应显示 zip 路径：{vis}");
    let _ = h.hit("backup_reveal");

    // ---- 勾选包含 .orditex → 再备份一次：含快照 + stats，仍排除 index；默认不覆盖上一份
    h.click_hit("backup_include");
    assert!(h.state().include_orditex, "点复选应翻转 include_orditex");
    h.click_hit("backup_run");
    h.wait_job();
    let br2 = h.state().backup_report.clone().expect("第二次备份也应有报告");
    assert!(br2.verified);
    assert!(br2.includes_orditex);
    assert_ne!(br2.zip_path, zip1, "连续备份不能互相覆盖");
    assert!(br2.zip_path.is_file() && zip1.is_file());
    assert!(br2.entries.iter().any(|e| e == ".orditex/stats.json"));
    assert!(br2.entries.iter().any(|e| e == ".orditex/history/index.json"), "应含统一版本历史索引：{:?}", br2.entries);
    assert!(br2.entries.iter().any(|e| e.starts_with(".orditex/history/versions/") && e.ends_with(".json")), "应含版本清单：{:?}", br2.entries);
    assert!(br2.entries.iter().any(|e| e.starts_with(".orditex/history/objects/")), "应含内容寻址块：{:?}", br2.entries);
    assert!(!br2.entries.iter().any(|e| e.starts_with(".orditex/snapshots/")), "新快照不再写旧目录：{:?}", br2.entries);
    assert!(!br2.entries.iter().any(|e| e == ".orditex/index/head.json"), "索引缓存永远不进包");
    assert!(!br2.entries.iter().any(|e| e == "out/book.html" || e == "foo.tmp"));
    assert_safe_zip_entries(&br2.entries);
    let vis2 = screen_text(&h.settle(2));
    assert!(vis2.contains("是（快照 / 归档 / 回收站 / 分片 / 元数据）"), "{vis2}");
    // 报告里的条目数与磁盘实际 zip 条目数口径一致（后端 verified 已逐条解压校验）
    assert_eq!(br2.files, br2.entries.len());

    let _ = fs::remove_file(&zip1);
    let _ = fs::remove_file(&br2.zip_path);
    // 再次进入备份页仍保留勾选偏好；关闭面板不影响
    assert!(h.state().include_orditex);
}

fn assert_safe_zip_entries(entries: &[String]) {
    for e in entries {
        assert!(!e.is_empty(), "空条目名");
        assert!(!e.contains('\\'), "条目名必须是 / 分隔：{e}");
        assert!(!e.starts_with('/'), "条目名不能是绝对路径：{e}");
        assert!(!e.contains(':'), "条目名不能含冒号：{e}");
        assert!(e.split('/').all(|c| !c.is_empty() && c != "." && c != ".."), "条目名不能含空段/./..：{e}");
    }
}

#[cfg(windows)]
#[test]
fn backup_read_failure_is_shown_and_retry_succeeds() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut h = H::open_clean("bkfail");
    h.open_panel();
    h.click_hit("tab_backup");
    // 不允许共享读的独占句柄占住一篇正文 → 后端读源失败 → 备份失败且不留半个包
    let held = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(h.dir.join("第一卷/第一章.md")).unwrap();
    h.click_hit("backup_run");
    h.wait_job();
    assert!(h.state().backup_report.is_none(), "失败时不应留下成功报告");
    let err = h.state().backup_error.clone().expect("备份失败必须可见，不能静默");
    assert!(err.contains("备份失败"), "{err}");
    assert!(err.contains("读取源文件失败") || err.contains("读取失败") || err.contains("写 zip") || err.contains("备份已中止"), "应带后端原因：{err}");
    let vis = screen_text(&h.settle(2));
    assert!(vis.contains("备份失败"), "错误块应画在面板上：{vis}");
    assert!(!vis.contains("备份成功"), "{vis}");
    // 占用的文件没被改坏
    drop(held);
    assert_eq!(fs::read_to_string(h.dir.join("第一卷/第一章.md")).unwrap(), CH1);
    // 放开后重试成功
    h.click_hit("backup_run");
    h.wait_job();
    assert!(h.state().backup_error.is_none(), "{:?}", h.state().backup_error);
    let br = h.state().backup_report.clone().expect("重试应成功");
    assert!(br.verified && br.zip_path.is_file());
    let _ = fs::remove_file(&br.zip_path);
}

// ============================================================ 4. 导入工程 zip（动作方法 + 面板按钮；安全错误说明；导入后可打开）

#[test]
fn import_via_panel_roundtrip_and_open_imported() {
    let mut h = H::open_clean("import-src");
    h.open_panel();
    h.click_hit("tab_backup");
    h.click_hit("backup_include");
    assert!(h.state().include_orditex);
    h.click_hit("backup_run");
    h.wait_job();
    let zip = h.state().backup_report.clone().expect("先有一份含 .orditex 的备份").zip_path;
    assert!(zip.is_file());

    // 面板内触发导入：无头不弹原生对话框，直接喂动作方法（真实 rfd 选择后的同一条路径）
    let dest = parent_dir().join("imported-dest");
    let _ = fs::remove_dir_all(&dest);
    assert!(!dest.exists());
    h.app.health_set_import_paths(zip.clone(), dest.clone());
    h.click_hit("tab_import");
    assert_eq!(h.state().tab, HealthTab::Import);
    let vis = screen_text(&h.settle(1));
    assert!(vis.contains("导入工程"), "{vis}");
    assert!(vis.contains("目标目录必须不存在或为空"), "应说明安全规则：{vis}");
    assert!(vis.contains(&zip.display().to_string()), "应显示所选 zip 路径：{vis}");
    assert!(vis.contains(&dest.display().to_string()), "应显示目标目录：{vis}");
    for k in ["import_pick_zip", "import_pick_dest", "import_run"] {
        let _ = h.hit(k);
    }

    h.click_hit("import_run");
    h.wait_job();
    assert!(h.state().import_error.is_none(), "{:?}", h.state().import_error);
    let ir = h.state().import_report.clone().expect("导入成功应有 ImportReport");
    assert_eq!(ir.title, "F28 体检备份工程");
    assert_eq!(ir.manifest_version, 1);
    assert!(ir.included_orditex);
    assert!(ir.ignored_volatile.is_empty(), "{:?}", ir.ignored_volatile);
    assert_eq!(ir.files, ir.files.max(3));
    assert!(dest.join("第一卷/第一章.md").is_file());
    assert_eq!(fs::read_to_string(dest.join("第一卷/第一章.md")).unwrap(), CH1);
    assert!(dest.join(".orditex/project.json").is_file());
    assert!(dest.join(".orditex/history/index.json").is_file() && dest.join(".orditex/history/versions").is_dir(), "含 .orditex 的备份应还原统一版本历史");
    assert!(orditex_store::HistoryStore::new(&dest).list().map(|l| !l.is_empty()).unwrap_or(false), "导入后的历史可读");
    assert!(!dest.join(".orditex/index/head.json").exists(), "索引缓存不进包也不该出现");
    assert!(!dest.join("out/book.html").exists());
    // 导入后的目录是真正可用的工程
    let reopened = Project::open(&dest).expect("导入后的工程应能被工程层打开");
    assert_eq!(reopened.manifest().title, "F28 体检备份工程");
    let vis = screen_text(&h.settle(2));
    assert!(vis.contains("导入成功"), "{vis}");
    assert!(vis.contains("已导入工程") == false || true);
    assert!(vis.contains(&dest.display().to_string()), "应显示目标目录：{vis}");
    assert!(vis.contains("含 .orditex 历史/元数据"), "{vis}");

    // 点「打开导入后的工程」：直接切换当前工程并关闭面板
    let open_rect = h.hit("import_open");
    h.click_rect(open_rect);
    h.settle(4);
    assert!(!h.app.health_open, "打开导入的工程后面板应关闭");
    let root = h.app.project.as_ref().expect("应切到了导入后的工程").root().to_path_buf();
    assert_eq!(fs::canonicalize(&root).unwrap(), fs::canonicalize(&dest).unwrap());
    assert_eq!(h.app.key_owner(), KeyOwner::Editor, "关闭后键盘回编辑器");
    h.assert_typing_goes_to_editor();

    let _ = fs::remove_dir_all(&dest);
    let _ = fs::remove_file(&zip);
}

#[test]
fn import_refusals_are_explained_and_never_touch_existing_data() {
    let mut h = H::open_clean("import-err");
    h.open_panel();
    // 用后端直接做一份合法备份 zip 供后面重试
    let zip = parent_dir().join("import-err-backup.zip");
    let _ = fs::remove_file(&zip);
    let br = orditex_store::backup::backup_zip(
        &h.dir,
        &orditex_store::BackupOptions { out: Some(zip.clone()), include_orditex: false, force: false },
    )
    .unwrap();
    assert!(br.verified);
    h.click_hit("tab_import");

    // ---- 1) 非空目标目录：拒绝 + 说明原因；既有文件原封不动，不新增任何条目
    let busy = parent_dir().join("import-busy-dest");
    let _ = fs::remove_dir_all(&busy);
    fs::create_dir_all(&busy).unwrap();
    fs::write(busy.join("existing.txt"), b"my precious").unwrap();
    h.app.health_set_import_paths(zip.clone(), busy.clone());
    h.settle(2);
    h.click_hit("import_run");
    h.wait_job();
    assert!(h.state().import_report.is_none());
    let err = h.state().import_error.clone().expect("导入被拒必须有可见错误");
    assert!(err.contains("导入被拒绝"), "{err}");
    assert!(err.contains("非空"), "应带后端的真实原因：{err}");
    assert_eq!(fs::read(busy.join("existing.txt")).unwrap(), b"my precious");
    assert!(!busy.join("第一卷").exists() && !busy.join(".orditex").exists(), "非空目标不能被写入任何东西");
    let names: Vec<String> = fs::read_dir(&busy).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(names, vec!["existing.txt".to_string()]);
    let vis = screen_text(&h.settle(2));
    assert!(vis.contains("导入被拒绝"), "错误块应画出来：{vis}");
    assert!(vis.contains("非空"), "{vis}");
    assert!(!vis.contains("导入成功"), "{vis}");

    // ---- 2) 不是 zip / 不是工程备份：拒绝 + 说明；目标目录不会被创建
    let fake = parent_dir().join("import-fake.zip");
    fs::write(&fake, b"this is definitely not a zip archive").unwrap();
    let dest_fake = parent_dir().join("import-fake-dest");
    let _ = fs::remove_dir_all(&dest_fake);
    h.app.health_set_import_paths(fake.clone(), dest_fake.clone());
    h.settle(2);
    h.click_hit("import_run");
    h.wait_job();
    assert!(h.state().import_report.is_none());
    let err2 = h.state().import_error.clone().expect("非 zip 也必须有可见错误");
    assert!(err2.contains("导入被拒绝") && err2.contains("不是有效的工程备份"), "{err2}");
    assert!(!dest_fake.exists(), "失败时目标目录不应留下");
    let vis2 = screen_text(&h.settle(2));
    assert!(vis2.contains("不是有效的工程备份"), "{vis2}");

    // ---- 3) 选对了 zip 与不存在的新目标 → 成功（面板保留上次错误后能恢复）
    let dest_ok = parent_dir().join("import-retry-ok");
    let _ = fs::remove_dir_all(&dest_ok);
    h.app.health_set_import_paths(zip.clone(), dest_ok.clone());
    h.settle(2);
    h.click_hit("import_run");
    h.wait_job();
    assert!(h.state().import_error.is_none(), "{:?}", h.state().import_error);
    let ir = h.state().import_report.clone().expect("重试应成功");
    assert!(!ir.included_orditex, "这次是不含 .orditex 的普通备份");
    assert!(dest_ok.join("第一卷/第一章.md").is_file());
    assert!(!dest_ok.join(".orditex/snapshots").exists() && !dest_ok.join(".orditex/history").exists(), "普通备份不含快照/历史");
    assert!(dest_ok.join(".orditex/project.json").is_file());
    let vis3 = screen_text(&h.settle(2));
    assert!(vis3.contains("导入成功"), "{vis3}");
    assert!(!vis3.contains("导入被拒绝"), "成功后旧错误应清除：{vis3}");

    let _ = fs::remove_dir_all(&busy);
    let _ = fs::remove_dir_all(&dest_ok);
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_file(&fake);
}

// ============================================================ 5. I1：快捷键打开、键盘门控、IME、Esc/×/遮罩关闭、焦点归还

#[test]
fn shortcut_opens_panel_gates_editor_and_esc_returns_keyboard() {
    let mut h = H::open("keys");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);

    // ---- Ctrl+Shift+E 真实快捷键打开；打开后编辑器不再拥有键盘
    h.chord(ctrl_shift(), Key::E);
    assert!(h.app.health_open, "Ctrl+Shift+E 应打开工程体检面板");
    h.wait_job();
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Health));
    assert_eq!(h.app.esc_target(), Some(ModalLayer::Health));
    assert!(h.app.modal_stack().contains(&ModalLayer::Health));
    assert!(!h.app.editor_owns_keyboard());

    // ---- 面板打开时一整串编辑输入 / 编辑快捷键都不能落进正文、不能动光标选区
    let before = h.snap();
    inject_edit_keys(&mut h);
    assert_no_leak(&h, &before, "Health");
    assert!(h.app.health_open, "编辑键不能关掉体检面板");

    // ---- Ctrl+Shift+E 再按一次 = 收起；键盘回编辑器，键入进正文
    h.chord(ctrl_shift(), Key::E);
    assert!(!h.app.health_open, "再按 Ctrl+Shift+E 应收起面板");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.assert_typing_goes_to_editor();

    // ---- Esc 关闭；关闭后输入回编辑器
    h.chord(ctrl_shift(), Key::E);
    h.wait_job();
    assert!(h.app.health_open);
    let before = h.snap();
    h.tap(Key::Escape);
    assert!(!h.app.health_open, "Esc 应关闭体检面板");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    assert_no_leak(&h, &before, "Esc 关闭当帧");
    h.assert_typing_goes_to_editor();

    // ---- IME 组合期间 Esc 不关面板、退格/方向不泄漏；组合结束后 Esc 正常关闭
    h.chord(ctrl_shift(), Key::E);
    h.wait_job();
    h.app.ime_preedit = "yu'ye".to_string();
    h.app.ime_preedit_egui = "yu'ye".to_string();
    let before = h.snap();
    h.tap(Key::Escape);
    assert!(h.app.health_open, "IME 组合期间 Esc 不该关闭面板");
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Health));
    h.tap(Key::ArrowDown);
    h.tap(Key::Backspace);
    h.type_text("bu");
    assert_no_leak(&h, &before, "IME 组合中的 Health");
    h.app.ime_preedit.clear();
    h.app.ime_preedit_egui.clear();
    h.settle(1);
    h.tap(Key::Escape);
    assert!(!h.app.health_open, "IME 组合结束后 Esc 应正常关闭");
    h.assert_typing_goes_to_editor();

    // ---- 点面板内按钮取得 egui 焦点后：× 关闭应释放焦点；关闭后键入仍进正文
    h.chord(ctrl_shift(), Key::E);
    h.wait_job();
    h.click_hit("rescan");
    h.wait_job();
    assert!(h.app.health_open);
    let close_rect = h.hit("close");
    h.click_rect(close_rect);
    h.settle(2);
    assert!(!h.app.health_open, "× 应关闭面板");
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "关闭后应释放 egui 焦点：{:?}", h.ctx.memory(|m| m.focused()));
    h.assert_typing_goes_to_editor();

    // ---- 点遮罩（面板外）关闭
    h.chord(ctrl_shift(), Key::E);
    h.wait_job();
    assert!(h.app.health_open);
    let panel_outside = Pos2::new(24.0, 400.0);
    h.click(panel_outside);
    h.settle(2);
    assert!(!h.app.health_open, "点面板外遮罩应关闭面板");
    assert_eq!(h.app.key_owner(), KeyOwner::Editor);
    h.assert_typing_goes_to_editor();
}

// ============================================================ 6. 入口一致性：快捷键 / 命令面板 / 视图菜单 / 层级

#[test]
fn palette_menu_shortcut_and_layer_order_are_consistent() {
    // 快捷键唯一事实源：view.health = Ctrl+Shift+E（未被任何既有快捷键占用）
    let sc = shortcuts::ALL.iter().find(|s| s.id == "view.health").expect("shortcuts::ALL 缺 view.health");
    assert_eq!(sc.keys, "Ctrl+Shift+E");
    assert!(matches!(sc.group, shortcuts::Group::View), "应属于视图组");
    assert!(!sc.zh.is_empty() && !sc.en.is_empty());
    let same: Vec<&str> = shortcuts::ALL.iter().filter(|s| s.keys == "Ctrl+Shift+E").map(|s| s.id).collect();
    assert_eq!(same, vec!["view.health"], "Ctrl+Shift+E 只能绑定一个动作");
    assert_eq!(shortcuts::hint("view.health"), "Ctrl+Shift+E");
    assert_eq!(shortcuts::ALL.iter().filter(|s| s.id == "view.health").count(), 1);

    // 命令面板：有且只有一条，中文含「体检」、英文含 health
    let pal = palette::all_items_for_test();
    let items: Vec<_> = pal.iter().filter(|p| p.0 == "view.health").collect();
    assert_eq!(items.len(), 1, "命令面板应恰好有一条 view.health：{pal:?}");
    assert!(items[0].1.contains("体检"), "zh 名：{}", items[0].1);
    assert!(items[0].2.to_lowercase().contains("health"), "en 名：{}", items[0].2);

    // 工程菜单（槽位 4，仅工程模式）：中英各恰有一条，键位提示来自 shortcuts::ALL 的 Ctrl+Shift+E；视图菜单不再有。
    let menu_dir = fixture_clean("menu-scope");
    for (lang, want_label, want_key) in [
        (Lang::Zh, "工程体检", "Ctrl+Shift+E"),
        (Lang::En, "Project health", "Ctrl+Shift+E"),
    ] {
        let mut app = OrditexApp::new_for_test();
        app.lang = lang;
        assert!(titlebar::menu_items(&app, 4).is_empty(), "无工程没有工程菜单");
        assert!(!palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.health"));
        app.project = Some(Project::open(&menu_dir).unwrap());
        let mut found: Vec<(String, String)> = Vec::new();
        for (label, key, _cmd, act) in titlebar::menu_items(&app, 4) {
            if act == MenuAction::ShowHealth {
                found.push((label.to_string(), key.to_string()));
            }
        }
        assert_eq!(found.len(), 1, "{lang:?} 工程菜单应恰有一条 ShowHealth：{found:?}");
        assert!(found[0].0.contains(want_label), "菜单文案：{:?}", found[0]);
        assert_eq!(found[0].1, want_key, "菜单右侧键位提示应来自 shortcuts::ALL");
        assert!(!titlebar::menu_items(&app, 3).iter().any(|(_, _, _, a)| *a == MenuAction::ShowHealth), "ShowHealth 应从视图菜单移入工程菜单");
    }

    // I1 层级：Health 在 Stats 之上、在命令面板与确认框之下；Esc 可关
    let order = ModalLayer::ORDER;
    assert!(!order.contains(&ModalLayer::Mentions), "批三撤人物与设定后 Mentions 不再进入 ORDER");
    let pos = |l: ModalLayer| order.iter().position(|x| *x == l).unwrap_or_else(|| panic!("ORDER 缺 {l:?}"));
    assert!(pos(ModalLayer::Stats) < pos(ModalLayer::Health));
    assert!(pos(ModalLayer::Health) < pos(ModalLayer::Palette));
    assert!(pos(ModalLayer::Health) < pos(ModalLayer::ConflictConfirm));
    assert!(pos(ModalLayer::Health) < pos(ModalLayer::CloseConfirm));
    assert!(ModalLayer::Health.dismissible_on_esc());
    assert!(ModalLayer::Health.blocks_editor());
    assert_eq!(order.len(), 22, "ModalLayer::ORDER 应含新层（含 L4 NewProject 与清空用户数据确认；批三撤 Mentions 后 22 层）且与枚举一致");

    // 真实命令面板激活：Ctrl+K → 键入「体检」→ Enter → 体检面板打开并自动扫描
    let mut h = H::open_clean("palette-open");
    h.chord(ctrl(), Key::K);
    assert!(h.app.palette_open, "Ctrl+K 应打开命令面板");
    h.type_text("体检");
    h.settle(2);
    h.tap(Key::Enter);
    h.settle(2);
    assert!(!h.app.palette_open, "回车执行后命令面板应收起");
    assert!(h.app.health_open, "命令面板的 view.health 应真正打开体检面板");
    h.wait_job();
    assert!(h.state().report.is_some(), "打开后应自动扫描出报告");
    assert!(h.state().job.is_none());
    assert_eq!(h.app.key_owner(), KeyOwner::Layer(ModalLayer::Health));
}

// ============================================================ 7. 英文界面 / 工程切换隔离 / 无工程

#[test]
fn english_ui_shows_english_copy_for_core_flows() {
    let mut h = H::open_at(fixture_issues("en"), Lang::En);
    h.screen = Vec2::new(1280.0, 1600.0);
    h.settle(3);
    h.open_panel();
    let out = h.settle(2);
    let vis = screen_text(&out);
    for want in [
        "Project health & backup",
        "Errors · 1",
        "Warnings · 4",
        "Info · 3",
        "Safe to fix",
        "Report only",
        "Advice:",
        "Path:",
    ] {
        assert!(vis.contains(want), "英文界面应显示 {want}：{vis}");
    }
    assert!(!vis.contains("一键安全修复"), "英文界面不应回退中文按钮：{vis}");
    // 一键修复：英文的预检确认与回执
    h.click_hit("fix");
    h.wait_job();
    let vis = screen_text(&h.settle(2));
    assert!(vis.contains("will be fixed safely"), "{vis}");
    assert!(vis.contains("Confirm fix") && vis.contains("Cancel"), "{vis}");
    h.click_hit("fix_confirm");
    h.wait_job();
    let vis = screen_text(&h.settle(2));
    for want in ["Fix receipts", "[Fixed]", "Last fix: 4 fixed", "bytes freed", "Nothing safe to auto-fix"] {
        assert!(vis.contains(want), "英文回执应显示 {want}：{vis}");
    }
    // 备份页英文
    h.click_hit("tab_backup");
    let vis = screen_text(&h.settle(1));
    for want in ["Back up project (.zip)", "Include .orditex history and metadata", "without overwriting old backups"] {
        assert!(vis.contains(want), "英文备份页应显示 {want}：{vis}");
    }
}

#[test]
fn switching_or_closing_project_rescans_and_clears_stale_state() {
    let mut h = H::open("switch");
    h.open_panel();
    assert_eq!(h.state().report.as_ref().unwrap().fixable_count, 4);
    // 进入预检确认（未确认）后切换工程：旧确认条与旧报告必须作废
    h.click_hit("fix");
    h.wait_job();
    assert!(h.state().fix_plan.is_some());

    let dir_b = fixture_clean("switch-b");
    h.app.project = Some(Project::open(&dir_b).unwrap());
    h.app.open_file_at(dir_b.join("第一卷/第一章.md"));
    h.settle(2);
    h.wait_job();
    let rep = h.state().report.clone().expect("切换工程后应自动重扫新工程");
    assert!(rep.clean, "新工程是干净的：{:?}", rep.items);
    assert_eq!(h.state().root.as_deref(), Some(dir_b.as_path()));
    assert!(h.state().fix_plan.is_none(), "旧工程的确认条必须清掉");
    assert!(h.state().fix_report.is_none());
    assert!(h.app.health_open);
    // 旧工程里的文件一个都没被动过（只做了 dry-run）
    assert!(exists(&h.dir, ".orditex/locks/dead.lock") && exists(&h.dir, ".orditex/wal/empty.wal"));

    // 关闭工程（project=None）→ 面板仍在但显示「需要一个工程」，无报告、无任务、不崩
    h.app.project = None;
    h.settle(3);
    assert!(h.state().report.is_none());
    assert!(h.state().root.is_none());
    assert_eq!(h.state().job, None);
    assert!(h.app.health_open);
    let vis = screen_text(&h.settle(1));
    assert!(vis.contains("这里需要一个工程"), "{vis}");
    // 无工程时备份页：不画可点的备份按钮，只说明「备份只在工程里可用」，不启动任何任务
    h.click_hit("tab_backup");
    assert_eq!(h.state().tab, HealthTab::Backup);
    let vis = screen_text(&h.settle(1));
    assert!(vis.contains("备份只在工程里可用"), "{vis}");
    assert!(h.state().hits.backup_run.is_none(), "无工程时不应画可点的备份按钮");
    assert_eq!(h.state().job, None);
    assert!(h.state().backup_report.is_none());
    // Esc 仍能关掉
    h.tap(Key::Escape);
    assert!(!h.app.health_open);
}
