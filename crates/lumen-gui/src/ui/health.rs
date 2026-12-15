//! F-28 GUI：工程体检 / 安全修复 / 备份 zip / 导入工程 zip（L3 浮层）。
//!
//! 领域层全部复用已提交的 `lumen_store::health` 与 `lumen_store::backup`（不另造检查/打包逻辑）：
//! - **体检**：打开面板自动在后台线程跑 `check_project`（`mpsc` 回传 + `request_repaint`，不冻结 UI）；
//!   `job` 防重入。结果按严重级（错误 / 警告 / 提示）分组显示 code、人话说明、路径、建议、
//!   可安全修复 / 只报告徽标；空态「体检通过」；扫描失败在摘要区红块提示且可重试，不静默。
//! - **一键安全修复**：先跑 `fix_project_with(root, dry_run=true)` 做预检，行内两段式确认
//!   「将修复 N 项 / 预计释放 B 字节 → 确认修复 / 取消」；确认后才真正执行。
//!   完成后展示 `applied / skipped / failed / bytes_freed` 与逐项回执，失败项用错误色显著提示并可重试
//!   （报告已用后端返回的 `after` 刷新，按钮重新可用）。没有可安全修复项时按钮禁用并写明原因。
//! - **备份 zip**：可勾选是否包含 `.lumen`；默认输出到工程目录旁的兄弟路径（`out: None`，后端保证
//!   不覆盖既有备份）；成功后显示 zip 路径、文件数、原始/压缩字节数、完整性校验结果与包含项，
//!   并给「在文件夹中显示」按钮。失败用错误块说明。
//! - **导入工程 zip**：用 rfd（复用 `dialog::file_dialog()` 的 owner 处理，放到后台线程不冻 UI）
//!   选 zip 与目标目录；选 zip 后自动建议一个不存在的兄弟目录 `<名称>-restored`（可再改选）。
//!   导入走 `import_project`（非空目标拒绝、路径穿越/炸弹/坏条目校验、失败后端自动回滚），
//!   成功后显示 `ImportReport`，给「打开导入后的工程」按钮直接切过去；失败按错误码给出安全说明。
//!   无头测试不触发原生对话框，直接调用 `health_set_import_paths` 动作方法再点「导入工程」。
//! - **I1**：`ModalLayer::Health`（比 `Stats` 高、比 `Palette` 与确认框低）；draw 开头
//!   `replay_keys_for(Health)`；Esc（IME 组合期间不响应）/ × / 点遮罩关闭；关闭时取消轮询并交还 egui 焦点。
//! - 视觉只用 `theme::*` 令牌与 `kit::{button, icon_button, capsule, checkbox, notice, solid_scroll}`，
//!   无硬编码色；中英双语按 `app.lang`；整张面板登记为有名字的 `Role::Dialog`，控件由 kit 挂 a11y。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::{self, Align, Layout, Rect, RichText, Sense, Vec2};
use egui::accesskit::Role;

use lumen_core::ErrCode;
use lumen_store::backup::{
    backup_zip, import_project, BackupOptions, BackupReport, ImportOptions, ImportReport,
};
use lumen_store::health::{
    check_project, fix_project_with, FixOptions, FixReport, FixStatus, HealthItem, HealthReport,
    Severity,
};

use crate::app::{LumenApp, ModalLayer};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::{a11y, kit};

const PANEL_W: f32 = 680.0;
const PAD: f32 = 18.0;
const SCRIM_ID: &str = "f28_health_scrim";
const PANEL_ID: &str = "f28_health_panel";
const SCROLL_ID: &str = "f28_health_scroll";
const DIALOG_ID: &str = "f28_health_dialog";

// ============================================================ 状态

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthTab {
    Issues,
    Backup,
    Import,
}

impl Default for HealthTab {
    fn default() -> Self {
        HealthTab::Issues
    }
}

/// 当前正在跑的后台任务（同一时刻至多一个；`Some` 期间所有动作按钮禁用 = 防重入）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthJob {
    Scan,
    FixDryRun,
    FixApply,
    Backup,
    Import,
}

#[derive(Clone, Debug)]
pub struct HealthErr {
    pub code: ErrCode,
    pub message: String,
}

enum HealthMsg {
    ScanDone(Result<HealthReport, HealthErr>),
    FixDone { dry_run: bool, result: Result<FixReport, HealthErr> },
    BackupDone(Result<BackupReport, HealthErr>),
    ImportDone(Result<ImportReport, HealthErr>),
}

struct PickMsg {
    want_zip: bool,
    path: Option<PathBuf>,
}

/// 面板内可点控件的热区（用例 / 截图脚本点击用；每帧重算）。
#[derive(Debug, Clone, Default)]
pub struct HealthHits {
    pub close: Option<Rect>,
    pub tab_issues: Option<Rect>,
    pub tab_backup: Option<Rect>,
    pub tab_import: Option<Rect>,
    pub rescan: Option<Rect>,
    pub fix: Option<Rect>,
    pub fix_confirm: Option<Rect>,
    pub fix_cancel: Option<Rect>,
    pub backup_include: Option<Rect>,
    pub backup_run: Option<Rect>,
    pub backup_reveal: Option<Rect>,
    pub import_pick_zip: Option<Rect>,
    pub import_pick_dest: Option<Rect>,
    pub import_run: Option<Rect>,
    pub import_open: Option<Rect>,
}

/// F-28 面板的全部 GUI 状态（挂在 `LumenApp::health_ui`）。
pub struct HealthUiState {
    /// 上一帧是否开着（外部直接把 `health_open` 置真时，draw 据此当作「刚打开」）。
    pub was_open: bool,
    pub tab: HealthTab,
    /// 当前报告 / 后台任务归属的工程根。
    pub root: Option<PathBuf>,
    pub report: Option<HealthReport>,
    pub scan_error: Option<String>,
    pub job: Option<HealthJob>,
    rx: Option<Receiver<HealthMsg>>,
    pick_rx: Option<Receiver<PickMsg>>,
    /// dry-run 预检结果（Some = 正在等用户确认）。
    pub fix_plan: Option<FixReport>,
    /// 最近一次真正执行的修复报告（含逐项回执与 after 报告）。
    pub fix_report: Option<FixReport>,
    pub fix_error: Option<String>,
    /// 备份是否包含 `.lumen`（跨打开保留偏好）。
    pub include_lumen: bool,
    pub backup_report: Option<BackupReport>,
    pub backup_error: Option<String>,
    pub import_zip: Option<PathBuf>,
    pub import_dest: Option<PathBuf>,
    pub import_dest_auto: bool,
    pub import_report: Option<ImportReport>,
    pub import_error: Option<String>,
    pub hits: HealthHits,
}

impl Default for HealthUiState {
    fn default() -> Self {
        Self {
            was_open: false,
            tab: HealthTab::Issues,
            root: None,
            report: None,
            scan_error: None,
            job: None,
            rx: None,
            pick_rx: None,
            fix_plan: None,
            fix_report: None,
            fix_error: None,
            include_lumen: false,
            backup_report: None,
            backup_error: None,
            import_zip: None,
            import_dest: None,
            import_dest_auto: false,
            import_report: None,
            import_error: None,
            hits: HealthHits::default(),
        }
    }
}

impl HealthUiState {
    fn cancel_jobs(&mut self) {
        self.job = None;
        self.rx = None;
        self.pick_rx = None;
    }

    /// 每次打开面板：清掉上一次会话的报告 / 回执 / 导入选择 / 对话框，保留「包含 .lumen」偏好。
    fn reset_on_open(&mut self) {
        self.cancel_jobs();
        self.tab = HealthTab::Issues;
        self.root = None;
        self.report = None;
        self.scan_error = None;
        self.fix_plan = None;
        self.fix_report = None;
        self.fix_error = None;
        self.backup_report = None;
        self.backup_error = None;
        self.import_zip = None;
        self.import_dest = None;
        self.import_dest_auto = false;
        self.import_report = None;
        self.import_error = None;
        self.hits = HealthHits::default();
    }

    /// 面板开着时切换 / 关闭工程：旧工程的报告与回执全部作废，重新扫描新工程。
    fn reset_for_project(&mut self, root: Option<PathBuf>) {
        self.cancel_jobs();
        self.root = root;
        self.report = None;
        self.scan_error = None;
        self.fix_plan = None;
        self.fix_report = None;
        self.fix_error = None;
        self.backup_report = None;
        self.backup_error = None;
        self.hits = HealthHits::default();
    }
}

// ============================================================ 文案（中英双语）

fn title(zh: bool) -> &'static str {
    if zh { "工程体检与备份" } else { "Project health & backup" }
}
fn close_a11y(zh: bool) -> &'static str {
    if zh { "关闭工程体检与备份" } else { "Close project health and backup" }
}
fn tab_label(tab: HealthTab, zh: bool) -> &'static str {
    match (tab, zh) {
        (HealthTab::Issues, true) => "体检问题",
        (HealthTab::Issues, false) => "Issues",
        (HealthTab::Backup, true) => "备份工程",
        (HealthTab::Backup, false) => "Backup",
        (HealthTab::Import, true) => "导入工程",
        (HealthTab::Import, false) => "Import",
    }
}
fn tab_a11y(tab: HealthTab, zh: bool) -> &'static str {
    match (tab, zh) {
        (HealthTab::Issues, true) => "体检问题页签",
        (HealthTab::Issues, false) => "Issues tab",
        (HealthTab::Backup, true) => "备份工程页签",
        (HealthTab::Backup, false) => "Backup tab",
        (HealthTab::Import, true) => "导入工程页签",
        (HealthTab::Import, false) => "Import tab",
    }
}
fn rescan_label(zh: bool) -> &'static str {
    if zh { "重新扫描" } else { "Rescan" }
}
fn rescan_a11y(zh: bool) -> &'static str {
    if zh { "重新扫描工程" } else { "Rescan project" }
}
fn scanning_label(zh: bool) -> &'static str {
    if zh { "正在扫描…" } else { "Scanning…" }
}
fn fix_label(zh: bool) -> &'static str {
    if zh { "一键安全修复" } else { "Fix safe items" }
}
fn retry_fix_label(zh: bool) -> &'static str {
    if zh { "重试安全修复" } else { "Retry safe fix" }
}
fn fix_a11y(zh: bool) -> &'static str {
    if zh { "一键安全修复所有可安全修复项" } else { "Fix all safe items automatically" }
}
fn fixing_label(zh: bool) -> &'static str {
    if zh { "正在修复…" } else { "Fixing…" }
}
fn checking_label(zh: bool) -> &'static str {
    if zh { "正在核对…" } else { "Checking…" }
}
fn confirm_fix_label(zh: bool) -> &'static str {
    if zh { "确认修复" } else { "Confirm fix" }
}
fn confirm_fix_a11y(zh: bool) -> &'static str {
    if zh { "确认执行安全修复" } else { "Confirm the safe fixes" }
}
fn cancel_label(zh: bool) -> &'static str {
    if zh { "取消" } else { "Cancel" }
}
fn cancel_fix_a11y(zh: bool) -> &'static str {
    if zh { "取消这次修复，不删除任何文件" } else { "Cancel this fix without deleting anything" }
}
fn clean_title(zh: bool) -> &'static str {
    if zh { "体检通过" } else { "All clear" }
}
fn clean_sub(zh: bool) -> &'static str {
    if zh {
        "没有发现缺失文档、冲突副本、孤立残留或损坏快照。"
    } else {
        "No missing documents, conflict copies, orphan residues, or damaged snapshots were found."
    }
}
fn scanning_body(zh: bool) -> &'static str {
    if zh { "正在扫描工程：缺失文档、冲突副本、WAL、锁、快照与临时残留…" } else { "Scanning the project: missing documents, conflict copies, WAL, locks, snapshots and temp residue…" }
}
fn no_project_head(zh: bool) -> &'static str {
    if zh { "这里需要一个工程" } else { "A project is needed here" }
}
fn no_project_body(zh: bool) -> &'static str {
    if zh {
        "工程体检与备份只在工程里可用。请先打开或新建一个工程；「导入工程」页仍可把备份 zip 还原到新目录。"
    } else {
        "Project health and backup work inside a project. Open or create one first; the Import tab can still restore a backup zip into a new folder."
    }
}
fn backup_no_project(zh: bool) -> &'static str {
    if zh { "备份只在工程里可用：请先打开或新建一个工程。" } else { "Backup is available in a project. Open or create one first." }
}

fn sev_label(sev: Severity, zh: bool) -> &'static str {
    match (sev, zh) {
        (Severity::Error, true) => "错误",
        (Severity::Error, false) => "Errors",
        (Severity::Warning, true) => "警告",
        (Severity::Warning, false) => "Warnings",
        (Severity::Info, true) => "提示",
        (Severity::Info, false) => "Info",
    }
}
fn sev_color(sev: Severity) -> egui::Color32 {
    match sev {
        Severity::Error => theme::alert(),
        Severity::Warning => theme::ink(),
        Severity::Info => theme::ink_dim(),
    }
}

fn summary_text(rep: &HealthReport, zh: bool) -> String {
    if zh {
        rep.summary.clone()
    } else {
        format!(
            "{} findings: {} errors · {} warnings · {} info ({} safe to fix)",
            rep.items.len(),
            rep.error_count,
            rep.warning_count,
            rep.info_count,
            rep.fixable_count
        )
    }
}

fn fix_plan_text(plan: &FixReport, zh: bool) -> String {
    let bytes: u64 = plan.receipts.iter().filter(|r| r.status == FixStatus::WouldApply).map(|r| r.bytes_freed).sum();
    if zh {
        format!(
            "将安全修复 {} 项，预计释放 {} 字节；跳过 {} 项。只清理失效文件锁、空 WAL、无主水印与已退出进程留下的元数据临时文件——不会动稿件、快照、冲突副本或含内容的 WAL。",
            plan.would_apply, bytes, plan.skipped
        )
    } else {
        format!(
            "{} item(s) will be fixed safely, freeing about {} bytes; {} skipped. Only stale file locks, empty WAL files, orphan watermarks and stale metadata temp files are removed — manuscripts, snapshots, conflict copies and non-empty WAL stay untouched.",
            plan.would_apply, bytes, plan.skipped
        )
    }
}

fn receipt_status_label(status: FixStatus, zh: bool) -> &'static str {
    match (status, zh) {
        (FixStatus::Applied, true) => "已修复",
        (FixStatus::Applied, false) => "Fixed",
        (FixStatus::WouldApply, true) => "将修复",
        (FixStatus::WouldApply, false) => "Would fix",
        (FixStatus::Skipped, true) => "已跳过",
        (FixStatus::Skipped, false) => "Skipped",
        (FixStatus::Failed, true) => "失败",
        (FixStatus::Failed, false) => "FAILED",
    }
}

fn fix_report_summary(fr: &FixReport, zh: bool) -> String {
    if zh {
        format!(
            "上次修复：已修复 {} 项，释放 {} 字节；跳过 {} 项；失败 {} 项。",
            fr.applied, fr.bytes_freed, fr.skipped, fr.failed
        )
    } else {
        format!(
            "Last fix: {} fixed, {} bytes freed; {} skipped; {} failed.",
            fr.applied, fr.bytes_freed, fr.skipped, fr.failed
        )
    }
}

fn fix_failed_notice(fr: &FixReport, zh: bool) -> String {
    if zh {
        format!(
            "有 {} 项修复失败，文件仍在原处。失败原因见下方回执；排除占用/权限问题后可点「{}」再试。",
            fr.failed,
            retry_fix_label(true)
        )
    } else {
        format!(
            "{} fix(es) failed; the files are still in place. See the receipts below, clear the lock/permission problem, then press \"{}\".",
            fr.failed,
            retry_fix_label(false)
        )
    }
}

fn backup_label(zh: bool) -> &'static str {
    if zh { "备份工程 zip" } else { "Back up project (.zip)" }
}
fn backup_a11y(zh: bool) -> &'static str {
    if zh { "把工程备份为 zip 文件" } else { "Back up the project as a zip file" }
}
fn backing_up_label(zh: bool) -> &'static str {
    if zh { "正在备份…" } else { "Backing up…" }
}
fn include_lumen_label(zh: bool) -> &'static str {
    if zh {
        "同时备份 .lumen（快照 / 归档 / 回收站 / 大文件分片 / 元数据）"
    } else {
        "Include .lumen (snapshots, archive, trash, large-file chunks, metadata)"
    }
}
fn include_lumen_a11y(zh: bool) -> &'static str {
    if zh { "备份时包含 .lumen 里的快照、归档、回收站与元数据" } else { "Include .lumen snapshots, archive, trash and metadata in the backup" }
}
fn backup_hint(zh: bool) -> &'static str {
    if zh {
        "备份会打包全部稿件与附件，并始终带上 .lumen/project.json 清单。\n勾选后另含 .lumen 的快照、归档、回收站、大文件分片与 stats / mentions / compile 等元数据。\n始终排除：锁、WAL、全文索引缓存、审计日志、.git、node_modules、target、成稿产物目录、临时文件与符号链接。\n输出到工程目录旁的 <工程名>-backup-<UTC时间>.zip；默认不覆盖既有备份。"
    } else {
        "The backup packs every manuscript and attachment, plus the .lumen/project.json manifest.\nWhen checked it also includes .lumen snapshots, archive, trash, large-file chunks and metadata such as stats / mentions / compile.\nAlways excluded: locks, WAL, full-text index cache, audit logs, .git, node_modules, target, compiled output folders, temp files and symlinks.\nWritten next to the project as <name>-backup-<UTC time>.zip; existing backups are never overwritten."
    }
}
fn backup_success_text(br: &BackupReport, zh: bool) -> String {
    if zh {
        format!(
            "备份成功：{} 个文件，原始 {} 字节 → zip {} 字节；完整性校验通过。",
            br.files, br.bytes_uncompressed, br.bytes_zip
        )
    } else {
        format!(
            "Backup succeeded: {} file(s), {} bytes → {} byte zip; integrity check passed.",
            br.files, br.bytes_uncompressed, br.bytes_zip
        )
    }
}
fn reveal_label(zh: bool) -> &'static str {
    if zh { "在文件夹中显示" } else { "Show in folder" }
}
fn reveal_a11y(zh: bool) -> &'static str {
    if zh { "在系统文件管理器中显示备份 zip" } else { "Show the backup zip in the system file manager" }
}

fn pick_zip_label(zh: bool) -> &'static str {
    if zh { "选择备份 zip…" } else { "Choose backup zip…" }
}
fn pick_zip_a11y(zh: bool) -> &'static str {
    if zh { "选择要导入的备份 zip 文件" } else { "Choose a backup zip file to import" }
}
fn pick_dest_label(zh: bool) -> &'static str {
    if zh { "选择目标目录…" } else { "Choose target folder…" }
}
fn pick_dest_a11y(zh: bool) -> &'static str {
    if zh { "选择导入工程的目标目录" } else { "Choose the destination folder for the imported project" }
}
fn none_selected(zh: bool) -> &'static str {
    if zh { "尚未选择" } else { "Not selected yet" }
}
fn picker_open_hint(zh: bool) -> &'static str {
    if zh { "选择对话框已打开…" } else { "A file dialog is open…" }
}
fn import_label(zh: bool) -> &'static str {
    if zh { "导入工程" } else { "Import project" }
}
fn import_a11y(zh: bool) -> &'static str {
    if zh { "把备份 zip 导入到目标目录" } else { "Import the backup zip into the destination folder" }
}
fn importing_label(zh: bool) -> &'static str {
    if zh { "正在导入…" } else { "Importing…" }
}
fn open_imported_label(zh: bool) -> &'static str {
    if zh { "打开导入后的工程" } else { "Open imported project" }
}
fn open_imported_a11y(zh: bool) -> &'static str {
    if zh { "打开刚导入的工程并切换过去" } else { "Open the imported project and switch to it" }
}
fn import_hint(zh: bool) -> &'static str {
    if zh {
        "目标目录必须不存在或为空，不覆盖任何既有工程；先选 zip 会自动建议一个同目录下的新文件夹（<名称>-restored），也可另选空目录。\n包内路径穿越、符号链接、重复路径、异常炸弹与损坏条目都会被拒绝；任何失败后端都会自动回滚已解出的内容。"
    } else {
        "The destination must be absent or empty; existing projects are never overwritten. Picking a zip first suggests a fresh sibling folder (<name>-restored); you can choose another empty folder.\nUnsafe archive paths, symlinks, duplicate entries, zip bombs and corrupt entries are rejected; any failure rolls back everything already extracted."
    }
}
fn import_success_text(ir: &ImportReport, zh: bool) -> String {
    if zh {
        format!(
            "导入成功：工程「{}」，{} 个文件，{} 字节，{} 篇文档。",
            ir.title, ir.files, ir.bytes, ir.docs
        )
    } else {
        format!(
            "Import succeeded: project \"{}\", {} file(s), {} bytes, {} document(s).",
            ir.title, ir.files, ir.bytes, ir.docs
        )
    }
}

fn explain_scan_err(msg: &str, zh: bool) -> String {
    if zh { format!("扫描失败：{msg}（可点「重新扫描」重试）") } else { format!("Scan failed: {msg} (press \"Rescan\" to retry)") }
}
fn explain_fix_err(msg: &str, zh: bool) -> String {
    if zh { format!("修复预检/执行失败：{msg}") } else { format!("Fix check/execution failed: {msg}") }
}
fn explain_backup_err(msg: &str, zh: bool) -> String {
    if zh { format!("备份失败：{msg}（工程未被改动，可换个时机重试）") } else { format!("Backup failed: {msg} (the project was not modified; try again)") }
}
fn explain_import_err(e: &HealthErr, zh: bool) -> String {
    let prefix = match (e.code, zh) {
        (ErrCode::Conflict, true) => "导入被拒绝（目标非空、路径冲突或包内路径不安全）",
        (ErrCode::Conflict, false) => "Import refused (destination not empty, path conflict, or unsafe archive paths)",
        (ErrCode::UnsupportedFormat, true) => "导入被拒绝（不是有效的工程备份，或被判定为异常压缩包）",
        (ErrCode::UnsupportedFormat, false) => "Import refused (not a valid project backup, or flagged as an abnormal archive)",
        (ErrCode::NotFound, true) => "找不到备份文件",
        (ErrCode::NotFound, false) => "Backup file not found",
        (ErrCode::PermissionDenied, true) => "没有权限读写目标位置",
        (ErrCode::PermissionDenied, false) => "No permission to read or write the destination",
        (_, true) => "导入失败（后端已回滚，不覆盖既有数据）",
        (_, false) => "Import failed (the backend rolled back; existing data was not overwritten)",
    };
    format!("{prefix}：{}", e.message)
}

// ============================================================ App 动作方法

impl LumenApp {
    fn health_root(&self) -> Option<PathBuf> {
        self.project.as_ref().map(|p| p.root().to_path_buf())
    }

    /// 打开面板并自动开始扫描（菜单 / 命令面板 / 快捷键 / 用例都走这里）。
    pub fn health_open_panel(&mut self, ctx: &egui::Context) {
        self.health_open = true;
        self.health_ui.was_open = true;
        self.health_ui.reset_on_open();
        self.health_start_scan(ctx);
    }

    /// 关闭面板：取消轮询、交还本面板控件可能持有的 egui 焦点（I1 键盘归还编辑器）。
    pub fn health_close_panel(&mut self, ctx: &egui::Context) {
        self.health_open = false;
        self.health_ui.was_open = false;
        self.health_ui.cancel_jobs();
        ctx.memory_mut(|m| {
            for id in [
                "health_close",
                "health_tab_issues",
                "health_tab_backup",
                "health_tab_import",
                "health_rescan",
                "health_fix",
                "health_fix_confirm",
                "health_fix_cancel",
                "health_bk_include",
                "health_bk_run",
                "health_bk_reveal",
                "health_import_pick_zip",
                "health_import_pick_dest",
                "health_import_run",
                "health_import_open",
            ] {
                m.surrender_focus(egui::Id::new(id));
            }
        });
    }

    /// 开 ↔ 关（Ctrl+Shift+E / 菜单 / 命令面板）。
    pub fn health_toggle(&mut self, ctx: &egui::Context) {
        if self.health_open {
            self.health_close_panel(ctx);
        } else {
            self.health_open_panel(ctx);
        }
    }

    /// 开始一次只读体检（后台线程）。已有任务在跑 → 直接忽略（防重入）。
    pub fn health_start_scan(&mut self, ctx: &egui::Context) {
        if self.health_ui.job.is_some() {
            return;
        }
        let Some(root) = self.health_root() else {
            self.health_ui.root = None;
            self.health_ui.report = None;
            self.health_ui.scan_error = None;
            return;
        };
        self.health_ui.root = Some(root.clone());
        self.health_ui.report = None;
        self.health_ui.scan_error = None;
        self.health_ui.fix_plan = None;
        self.health_ui.fix_error = None;
        let (tx, rx) = mpsc::channel();
        self.health_ui.rx = Some(rx);
        self.health_ui.job = Some(HealthJob::Scan);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let r = check_project(&root).map_err(|e| HealthErr { code: e.code, message: e.message });
            let _ = tx.send(HealthMsg::ScanDone(r));
            ctx2.request_repaint();
        });
    }

    /// 第一步：dry-run 预检（后台）。返回的 `would_apply` 显示在行内确认条里。
    pub fn health_start_fix_plan(&mut self, ctx: &egui::Context) {
        if self.health_ui.job.is_some() {
            return;
        }
        let Some(root) = self.health_root() else { return };
        let has_fixable = self.health_ui.report.as_ref().map(|r| r.fixable_count > 0).unwrap_or(false);
        if !has_fixable {
            return;
        }
        self.health_ui.fix_plan = None;
        self.health_ui.fix_error = None;
        let (tx, rx) = mpsc::channel();
        self.health_ui.rx = Some(rx);
        self.health_ui.job = Some(HealthJob::FixDryRun);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = fix_project_with(&root, &FixOptions { dry_run: true })
                .map_err(|e| HealthErr { code: e.code, message: e.message });
            let _ = tx.send(HealthMsg::FixDone { dry_run: true, result });
            ctx2.request_repaint();
        });
    }

    /// 取消行内确认（不删任何东西）。
    pub fn health_cancel_fix(&mut self) {
        self.health_ui.fix_plan = None;
        self.health_ui.fix_error = None;
    }

    /// 第二步：用户确认后真正执行安全修复（后台）。完成后用返回的 `after` 报告刷新。
    pub fn health_confirm_fix(&mut self, ctx: &egui::Context) {
        if self.health_ui.job.is_some() {
            return;
        }
        let Some(root) = self.health_root() else { return };
        let Some(plan) = self.health_ui.fix_plan.take() else { return };
        if plan.would_apply == 0 {
            // 预检之后没有可修项（理论上不会走到按钮这里）：直接用预检的 after 刷新
            self.health_ui.report = Some(plan.after);
            return;
        }
        self.health_ui.fix_error = None;
        let (tx, rx) = mpsc::channel();
        self.health_ui.rx = Some(rx);
        self.health_ui.job = Some(HealthJob::FixApply);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = fix_project_with(&root, &FixOptions { dry_run: false })
                .map_err(|e| HealthErr { code: e.code, message: e.message });
            let _ = tx.send(HealthMsg::FixDone { dry_run: false, result });
            ctx2.request_repaint();
        });
    }

    /// 备份当前工程（后台线程）。默认输出到工程目录旁的兄弟路径，不覆盖既有备份。
    pub fn health_start_backup(&mut self, ctx: &egui::Context) {
        if self.health_ui.job.is_some() {
            return;
        }
        let Some(root) = self.health_root() else { return };
        let include_lumen = self.health_ui.include_lumen;
        self.health_ui.backup_report = None;
        self.health_ui.backup_error = None;
        let (tx, rx) = mpsc::channel();
        self.health_ui.rx = Some(rx);
        self.health_ui.job = Some(HealthJob::Backup);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let opts = BackupOptions { out: None, include_lumen, force: false };
            let result = backup_zip(&root, &opts).map_err(|e| HealthErr { code: e.code, message: e.message });
            let _ = tx.send(HealthMsg::BackupDone(result));
            ctx2.request_repaint();
        });
    }

    /// 无头测试 / 对话框回填用：直接指定要导入的 zip 与目标目录。
    pub fn health_set_import_paths(&mut self, zip: PathBuf, dest: PathBuf) {
        self.health_ui.import_zip = Some(zip);
        self.health_ui.import_dest = Some(dest);
        self.health_ui.import_dest_auto = false;
        self.health_ui.import_report = None;
        self.health_ui.import_error = None;
    }

    /// 开始导入（后台线程；失败后端已回滚，UI 只展示报告或错误）。
    pub fn health_start_import(&mut self, ctx: &egui::Context) {
        if self.health_ui.job.is_some() {
            return;
        }
        let (Some(zip), Some(dest)) = (self.health_ui.import_zip.clone(), self.health_ui.import_dest.clone()) else {
            return;
        };
        self.health_ui.import_report = None;
        self.health_ui.import_error = None;
        let (tx, rx) = mpsc::channel();
        self.health_ui.rx = Some(rx);
        self.health_ui.job = Some(HealthJob::Import);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = import_project(&zip, &dest, &ImportOptions::default())
                .map_err(|e| HealthErr { code: e.code, message: e.message });
            let _ = tx.send(HealthMsg::ImportDone(result));
            ctx2.request_repaint();
        });
    }

    /// 打开刚导入的工程并切过去（刷新最近工程由 `open_folder_path` 内的 `touch_recent` 完成）。
    pub fn health_open_imported(&mut self, ctx: &egui::Context) {
        let Some(rep) = self.health_ui.import_report.as_ref() else { return };
        let dest = rep.dest.clone();
        self.health_close_panel(ctx);
        self.open_folder_path(&dest);
    }

    /// 后台线程弹 rfd 原生对话框（与 dialog.rs 同一套 owner 处理）。取消 = 什么都不改。
    fn health_spawn_pick(&mut self, ctx: &egui::Context, want_zip: bool) {
        if self.health_ui.pick_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.health_ui.pick_rx = Some(rx);
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let path = if want_zip {
                crate::dialog::file_dialog().add_filter("lumen backup", &["zip"]).pick_file()
            } else {
                crate::dialog::file_dialog().pick_folder()
            };
            let _ = tx.send(PickMsg { want_zip, path });
            ctx2.request_repaint();
        });
    }

    fn health_on_zip_picked(&mut self, path: PathBuf) {
        self.health_ui.import_zip = Some(path.clone());
        self.health_ui.import_report = None;
        self.health_ui.import_error = None;
        if self.health_ui.import_dest.is_none() || self.health_ui.import_dest_auto {
            self.health_ui.import_dest = Some(auto_import_dest(&path));
            self.health_ui.import_dest_auto = true;
        }
    }

    fn health_on_dest_picked(&mut self, path: PathBuf) {
        self.health_ui.import_dest = Some(path);
        self.health_ui.import_dest_auto = false;
        self.health_ui.import_error = None;
    }

    /// 每帧轮询后台任务与对话框结果（非阻塞）。断线/线程意外退出也会变成可见错误。
    pub fn health_poll(&mut self, ctx: &egui::Context) {
        // 原生对话框结果
        let mut picked: Option<PickMsg> = None;
        if let Some(rx) = &self.health_ui.pick_rx {
            match rx.try_recv() {
                Ok(m) => picked = Some(m),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.health_ui.pick_rx = None;
                }
            }
        }
        if let Some(m) = picked {
            self.health_ui.pick_rx = None;
            if let Some(path) = m.path {
                if m.want_zip {
                    self.health_on_zip_picked(path);
                } else {
                    self.health_on_dest_picked(path);
                }
            }
            // None = 用户取消：保留原选择、不报错
        }

        let mut msgs: Vec<HealthMsg> = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.health_ui.rx {
            loop {
                match rx.try_recv() {
                    Ok(m) => msgs.push(m),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for m in msgs {
            self.health_ui.rx = None;
            self.health_ui.job = None;
            self.health_handle_msg(ctx, m);
        }
        if disconnected && self.health_ui.job.is_some() {
            let job = self.health_ui.job.take().unwrap_or(HealthJob::Scan);
            self.health_ui.rx = None;
            let zh = self.lang == Lang::Zh;
            let msg = if zh {
                "后台任务意外中断（线程没有返回结果），请重试".to_string()
            } else {
                "Background task ended unexpectedly without a result; please retry".to_string()
            };
            match job {
                HealthJob::Scan => self.health_ui.scan_error = Some(msg),
                HealthJob::FixDryRun | HealthJob::FixApply => {
                    self.health_ui.fix_plan = None;
                    self.health_ui.fix_error = Some(msg);
                }
                HealthJob::Backup => self.health_ui.backup_error = Some(msg),
                HealthJob::Import => self.health_ui.import_error = Some(msg),
            }
        }
    }

    fn health_handle_msg(&mut self, _ctx: &egui::Context, m: HealthMsg) {
        match m {
            HealthMsg::ScanDone(Ok(rep)) => {
                self.health_ui.report = Some(rep);
                self.health_ui.scan_error = None;
            }
            HealthMsg::ScanDone(Err(e)) => {
                self.health_ui.report = None;
                self.health_ui.scan_error = Some(e.message);
            }
            HealthMsg::FixDone { dry_run: true, result: Ok(plan) } => {
                if plan.would_apply == 0 {
                    // 预检时已经没有可修项（状态在扫描后变了）：直接刷新报告，不进确认
                    self.health_ui.report = Some(plan.after.clone());
                    self.health_ui.fix_plan = None;
                    if plan.failed > 0 {
                        let zh = self.lang == Lang::Zh;
                        self.health_ui.fix_error = Some(if zh {
                            format!("有 {} 项预检失败，未改动任何文件；可重试", plan.failed)
                        } else {
                            format!("{} item(s) failed the dry run; nothing was changed; you can retry", plan.failed)
                        });
                    }
                } else {
                    self.health_ui.fix_plan = Some(plan);
                    self.health_ui.fix_error = None;
                }
            }
            HealthMsg::FixDone { dry_run: true, result: Err(e) } => {
                self.health_ui.fix_plan = None;
                self.health_ui.fix_error = Some(explain_fix_err(&e.message, self.lang == Lang::Zh));
            }
            HealthMsg::FixDone { dry_run: false, result: Ok(rep) } => {
                // 用后端返回的 after 报告刷新（不再多发一次扫描）；回执原样保留给 UI 展示
                self.health_ui.report = Some(rep.after.clone());
                self.health_ui.fix_report = Some(rep);
                self.health_ui.fix_plan = None;
                self.health_ui.fix_error = None;
            }
            HealthMsg::FixDone { dry_run: false, result: Err(e) } => {
                self.health_ui.fix_plan = None;
                let zh = self.lang == Lang::Zh;
                self.health_ui.fix_error = Some(format!(
                    "{}：{}",
                    if zh { "修复失败（未完成，可重试）" } else { "Fix failed (not completed; you can retry)" },
                    e.message
                ));
            }
            HealthMsg::BackupDone(Ok(rep)) => {
                self.health_ui.backup_report = Some(rep);
                self.health_ui.backup_error = None;
            }
            HealthMsg::BackupDone(Err(e)) => {
                self.health_ui.backup_report = None;
                self.health_ui.backup_error = Some(explain_backup_err(&e.message, self.lang == Lang::Zh));
            }
            HealthMsg::ImportDone(Ok(rep)) => {
                self.health_ui.import_report = Some(rep);
                self.health_ui.import_error = None;
            }
            HealthMsg::ImportDone(Err(e)) => {
                self.health_ui.import_report = None;
                self.health_ui.import_error = Some(explain_import_err(&e, self.lang == Lang::Zh));
            }
        }
    }
}

/// 选 zip 后自动建议的新目标目录：同目录下 `<zip 名>-restored`，重名加 `-2`、`-3`…直到不存在。
fn auto_import_dest(zip: &Path) -> PathBuf {
    let parent = zip.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = zip.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "backup".to_string());
    let base = format!("{stem}-restored");
    let first = parent.join(&base);
    if !first.exists() {
        return first;
    }
    for n in 2..100_000u32 {
        let c = parent.join(format!("{base}-{n}"));
        if !c.exists() {
            return c;
        }
    }
    parent.join(format!("{base}-{}", std::process::id()))
}

// ============================================================ 绘制小件

fn btn(
    ui: &mut egui::Ui,
    label: &str,
    a11y_name: &str,
    id: &str,
    kind: kit::ButtonKind,
    enabled: bool,
    busy: Option<&str>,
) -> (bool, Rect) {
    let font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
    let w_of = |ui: &egui::Ui, s: &str| ui.painter().layout_no_wrap(s.to_string(), font.clone(), theme::ink()).size().x;
    let mut w = w_of(ui, label);
    if let Some(b) = busy {
        w = w.max(w_of(ui, b));
    }
    let w = (w + 28.0).max(64.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
    let resp = kit::button(
        ui,
        rect,
        kit::Button { id: egui::Id::new(id), label, kind, on: theme::surface(), enabled, busy, a11y: a11y_name, font },
    );
    let live = enabled && busy.is_none();
    (live && kit::activated(ui, &resp), rect)
}

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, Rect) {
    let (rect, allocated) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::hover());
    let resp = kit::icon_button(
        ui,
        rect,
        allocated.id,
        "×",
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        theme::surface(),
        true,
        name,
    );
    (kit::activated(ui, &resp), rect)
}

fn tab_capsule(ui: &mut egui::Ui, label: &str, a11y_name: &str, id: &str, selected: bool) -> (bool, Rect) {
    let font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
    let tw = ui.painter().layout_no_wrap(label.to_string(), font, theme::ink()).size().x;
    let w = tw + kit::CAPSULE_DOT + kit::CAPSULE_DOT_GAP + 22.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
    let resp = kit::capsule(
        ui,
        rect,
        egui::Id::new(id),
        label,
        selected,
        theme::surface(),
        true,
        Role::Tab,
        a11y_name,
    );
    (kit::activated(ui, &resp), rect)
}

fn para(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
}

fn small_heading(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let (bar, _) = ui.allocate_exact_size(Vec2::new(3.0, 14.0), Sense::hover());
        ui.painter().rect_filled(bar, egui::Rounding::same(1.5), color);
        ui.label(RichText::new(text).size(12.5).color(color));
    });
    ui.add_space(2.0);
}

fn kv(ui: &mut egui::Ui, key: &str, value: &str) {
    ui.label(RichText::new(key).size(11.5).color(theme::ink_faint()));
    ui.add(egui::Label::new(RichText::new(value).size(12.5).color(theme::ink())).wrap());
    ui.add_space(4.0);
}

fn draw_receipts(ui: &mut egui::Ui, fr: &FixReport, cw: f32, zh: bool) {
    small_heading(ui, if zh { "修复回执" } else { "Fix receipts" }, theme::ink_dim());
    let tone = if fr.failed > 0 { kit::Tone::Error } else { kit::Tone::Success };
    kit::notice(ui, cw, &fix_report_summary(fr, zh), tone);
    ui.add_space(4.0);
    for r in &fr.receipts {
        let color = match r.status {
            FixStatus::Failed => theme::alert(),
            FixStatus::Applied => theme::ink(),
            FixStatus::Skipped | FixStatus::WouldApply => theme::ink_dim(),
        };
        let line = format!(
            "[{}] {}  {}  · {} 字节\n{}",
            receipt_status_label(r.status, zh),
            r.action,
            r.path,
            r.bytes_freed,
            r.message
        );
        ui.add(egui::Label::new(RichText::new(line).size(12.0).color(color)).wrap());
        ui.add_space(3.0);
        let (sep, _) = ui.allocate_exact_size(Vec2::new(cw, 1.0), Sense::hover());
        ui.painter().rect_filled(sep, egui::Rounding::ZERO, theme::line_soft());
    }
    ui.add_space(4.0);
}

fn draw_issue(ui: &mut egui::Ui, it: &HealthItem, zh: bool) {
    ui.add_space(6.0);
    // 第一行：严重级已由分组标题给出；这里放 code + 徽标
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(it.code).size(11.5).color(sev_color(it.severity)));
        let (badge, badge_color) = if it.fixable {
            (if zh { "可安全修复" } else { "Safe to fix" }, theme::accent())
        } else {
            (if zh { "只报告" } else { "Report only" }, theme::ink_faint())
        };
        ui.label(RichText::new(format!("· {badge}")).size(11.5).color(badge_color));
    });
    ui.add_space(1.0);
    para(ui, &it.message, 13.0, theme::ink());
    let colon = if zh { "：" } else { ": " };
    if !it.path.is_empty() {
        ui.add_space(1.0);
        para(ui, &format!("{}{}{}", if zh { "路径" } else { "Path" }, colon, it.path), 12.0, theme::ink_dim());
    }
    if !it.advice.is_empty() {
        ui.add_space(1.0);
        para(ui, &format!("{}{}{}", if zh { "建议" } else { "Advice" }, colon, it.advice), 12.0, theme::ink_dim());
    }
    ui.add_space(6.0);
    let (sep, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(40.0), 1.0), Sense::hover());
    ui.painter().rect_filled(sep, egui::Rounding::ZERO, theme::line_soft());
}

fn reveal_in_folder(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").args(["-R", &path.to_string_lossy()]).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(parent) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

// ============================================================ 绘制入口

#[derive(Default)]
struct Flags {
    close: bool,
    tab: Option<HealthTab>,
    rescan: bool,
    fix: bool,
    fix_confirm: bool,
    fix_cancel: bool,
    backup_toggle: bool,
    backup_run: bool,
    backup_reveal: bool,
    pick_zip: bool,
    pick_dest: bool,
    import_run: bool,
    import_open: bool,
}

pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.health_open {
        if app.health_ui.was_open {
            app.health_close_panel(ctx);
        }
        return;
    }
    // docs/44 I1：本帧键盘事件只在最上层（这里是它）取回；编辑区已先画完且被门控挡住。
    app.replay_keys_for(ModalLayer::Health, ctx);
    if !app.health_ui.was_open {
        // 外部（用例 / 菜单 / 快捷键）直接把 health_open 置真：当作刚打开，自动扫描
        app.health_open_panel(ctx);
    }
    app.health_poll(ctx);

    // 面板开着时工程换了 / 关了：旧报告作废，重新扫描（导入任务独立于当前工程，不清）。
    let cur_root = app.project.as_ref().map(|p| p.root().to_path_buf());
    if app.health_ui.root != cur_root {
        app.health_ui.reset_for_project(cur_root);
        if app.project.is_some() {
            app.health_start_scan(ctx);
        }
    }

    // Esc = 关（和首选项 / 版本历史 / 统计一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        app.health_close_panel(ctx);
        return;
    }

    let zh = app.lang == Lang::Zh;
    let has_project = app.project.is_some();
    let project_title = app.project.as_ref().map(|p| p.manifest().title.clone()).unwrap_or_default();
    let tab = app.health_ui.tab;
    let job = app.health_ui.job;
    let busy = job.is_some();
    let picker_open = app.health_ui.pick_rx.is_some();
    let scan_error = app.health_ui.scan_error.clone();
    let report = app.health_ui.report.clone();
    let fix_plan = app.health_ui.fix_plan.clone();
    let fix_report = app.health_ui.fix_report.clone();
    let fix_error = app.health_ui.fix_error.clone();
    let include_lumen = app.health_ui.include_lumen;
    let backup_report = app.health_ui.backup_report.clone();
    let backup_error = app.health_ui.backup_error.clone();
    let import_zip = app.health_ui.import_zip.clone();
    let import_dest = app.health_ui.import_dest.clone();
    let import_dest_auto = app.health_ui.import_dest_auto;
    let import_report = app.health_ui.import_report.clone();
    let import_error = app.health_ui.import_error.clone();

    let screen = ctx.screen_rect();
    let w = PANEL_W.min((screen.width() - 40.0).max(300.0));
    let top = (screen.height() * 0.06).clamp(12.0, 52.0);
    let max_h = (screen.height() - top - 14.0).max(220.0);
    let inner_w = w - PAD * 2.0;
    let cw = (inner_w - 10.0).max(120.0);

    // 遮罩：Foreground 一整块可点区域，挡住下面正文的指针；点面板外 = 关。
    let mut scrim_clicked = false;
    egui::Area::new(egui::Id::new(SCRIM_ID))
        .order(egui::Order::Foreground)
        .fade_in(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(rect, egui::Rounding::ZERO, theme::scrim());
            if resp.clicked() {
                scrim_clicked = true;
            }
        });

    let mut hits = HealthHits::default();
    let mut flags = Flags::default();

    egui::Area::new(egui::Id::new(PANEL_ID))
        .order(egui::Order::Tooltip)
        .fade_in(false)
        .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + top))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::surface())
                .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(PAD))
                .show(ui, |ui| {
                    ui.set_style(crate::ui::prefs::themed_style(ctx));
                    ui.set_width(inner_w);
                    ui.set_max_height(max_h - PAD * 2.0);
                    a11y::region(ui, ui.max_rect(), egui::Id::new(DIALOG_ID), Role::Dialog, title(zh));
                    let start_y = ui.cursor().top();

                    // ---- 标题行：面板名 + 右上角 ×
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title(zh)).size(15.0).color(theme::ink()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (clicked, rect) = x_button(ui, close_a11y(zh));
                            hits.close = Some(rect);
                            if clicked {
                                flags.close = true;
                            }
                        });
                    });
                    if has_project && !project_title.is_empty() {
                        ui.add_space(1.0);
                        para(ui, &format!("{}：{}", if zh { "工程" } else { "Project" }, project_title), 12.0, theme::ink_dim());
                    }
                    ui.add_space(5.0);

                    // ---- 摘要 / 扫描状态（固定区，不随列表滚走）
                    if let Some(err) = &scan_error {
                        kit::notice(ui, cw, &explain_scan_err(err, zh), kit::Tone::Error);
                    } else if let Some(rep) = &report {
                        para(ui, &summary_text(rep, zh), 12.5, theme::ink_dim());
                    } else if job == Some(HealthJob::Scan) {
                        para(ui, scanning_body(zh), 12.5, theme::ink_dim());
                    } else if has_project {
                        para(ui, if zh { "尚未扫描：点「重新扫描」开始。" } else { "Not scanned yet: press \"Rescan\"." }, 12.5, theme::ink_dim());
                    } else {
                        para(ui, no_project_body(zh), 12.5, theme::ink_dim());
                    }
                    ui.add_space(8.0);

                    // ---- 页签 + 重新扫描
                    ui.horizontal(|ui| {
                        let issues_label = match (report.as_ref(), zh) {
                            (Some(rep), true) => format!("{} {}", tab_label(HealthTab::Issues, true), rep.items.len()),
                            (Some(rep), false) => format!("{} {}", tab_label(HealthTab::Issues, false), rep.items.len()),
                            (None, _) => tab_label(HealthTab::Issues, zh).to_string(),
                        };
                        let (c1, r1) = tab_capsule(ui, &issues_label, tab_a11y(HealthTab::Issues, zh), "health_tab_issues", tab == HealthTab::Issues);
                        hits.tab_issues = Some(r1);
                        if c1 {
                            flags.tab = Some(HealthTab::Issues);
                        }
                        let (c2, r2) = tab_capsule(ui, tab_label(HealthTab::Backup, zh), tab_a11y(HealthTab::Backup, zh), "health_tab_backup", tab == HealthTab::Backup);
                        hits.tab_backup = Some(r2);
                        if c2 {
                            flags.tab = Some(HealthTab::Backup);
                        }
                        let (c3, r3) = tab_capsule(ui, tab_label(HealthTab::Import, zh), tab_a11y(HealthTab::Import, zh), "health_tab_import", tab == HealthTab::Import);
                        hits.tab_import = Some(r3);
                        if c3 {
                            flags.tab = Some(HealthTab::Import);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let rescan_busy = if job == Some(HealthJob::Scan) { Some(scanning_label(zh)) } else { None };
                            let (clicked, rect) = btn(ui, rescan_label(zh), rescan_a11y(zh), "health_rescan", kit::ButtonKind::Secondary, !busy && has_project, rescan_busy);
                            hits.rescan = Some(rect);
                            if clicked {
                                flags.rescan = true;
                            }
                        });
                    });

                    // ---- 体检页的修复条（固定在列表上方：确认 / 重试始终看得见）
                    if tab == HealthTab::Issues && has_project {
                        if let Some(plan) = &fix_plan {
                            ui.add_space(6.0);
                            kit::notice(ui, cw, &fix_plan_text(plan, zh), kit::Tone::Info);
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                let apply_busy = if job == Some(HealthJob::FixApply) { Some(fixing_label(zh)) } else { None };
                                let (c, r) = btn(ui, confirm_fix_label(zh), confirm_fix_a11y(zh), "health_fix_confirm", kit::ButtonKind::Primary, !busy, apply_busy);
                                hits.fix_confirm = Some(r);
                                if c {
                                    flags.fix_confirm = true;
                                }
                                let (c2, r2) = btn(ui, cancel_label(zh), cancel_fix_a11y(zh), "health_fix_cancel", kit::ButtonKind::Secondary, !busy, None);
                                hits.fix_cancel = Some(r2);
                                if c2 {
                                    flags.fix_cancel = true;
                                }
                                ui.add(egui::Label::new(RichText::new(if zh { "确认前不会删除任何文件" } else { "Nothing is deleted before you confirm" }).size(12.0).color(theme::ink_faint())).wrap());
                            });
                        } else {
                            ui.add_space(6.0);
                            let fixable = report.as_ref().map(|r| r.fixable_count).unwrap_or(0);
                            let last_failed = fix_report.as_ref().map(|r| r.failed > 0).unwrap_or(false);
                            let enabled = report.is_some() && scan_error.is_none() && fixable > 0 && !busy;
                            let label = if last_failed && fixable > 0 { retry_fix_label(zh) } else { fix_label(zh) };
                            let busy_lbl = if job == Some(HealthJob::FixDryRun) {
                                Some(checking_label(zh))
                            } else if job == Some(HealthJob::FixApply) {
                                Some(fixing_label(zh))
                            } else {
                                None
                            };
                            ui.horizontal(|ui| {
                                let (clicked, rect) = btn(ui, label, fix_a11y(zh), "health_fix", kit::ButtonKind::Primary, enabled, busy_lbl);
                                hits.fix = Some(rect);
                                if clicked {
                                    flags.fix = true;
                                }
                                let hint = if report.is_none() {
                                    if scan_error.is_some() {
                                        if zh { "扫描失败，无法修复".to_string() } else { "Scan failed; cannot fix".to_string() }
                                    } else if zh { "等待扫描完成…".to_string() } else { "Waiting for the scan…".to_string() }
                                } else if fixable == 0 {
                                    if zh { "没有可安全自动修复的项（其余问题只报告，不会自动删除）".to_string() } else { "Nothing safe to auto-fix (other findings are report-only)".to_string() }
                                } else if zh {
                                    format!("可安全修复 {} 项：只清理失效锁、空 WAL、无主水印与残留临时文件，不动稿件", fixable)
                                } else {
                                    format!("{} safe to fix: stale locks, empty WAL, orphan watermarks, stale temp files only; manuscripts untouched", fixable)
                                };
                                ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(if fixable == 0 && report.is_some() { theme::ink_faint() } else { theme::ink_dim() })).wrap());
                            });
                        }
                        if let Some(err) = &fix_error {
                            ui.add_space(6.0);
                            kit::notice(ui, cw, err, kit::Tone::Error);
                        }
                        if let Some(fr) = &fix_report {
                            if fr.failed > 0 {
                                ui.add_space(6.0);
                                kit::notice(ui, cw, &fix_failed_notice(fr, zh), kit::Tone::Error);
                            }
                        }
                    }

                    ui.add_space(8.0);
                    let used = (ui.cursor().top() - start_y).max(0.0);
                    let body_max = (max_h - PAD * 2.0 - used).max(120.0);

                    kit::solid_scroll(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(SCROLL_ID)
                            .auto_shrink([false, true])
                            .max_height(body_max)
                            .show(ui, |ui| {
                                ui.set_width(cw);
                                match tab {
                                    HealthTab::Issues => {
                                        if !has_project {
                                            ui.add_space(6.0);
                                            ui.label(RichText::new(no_project_head(zh)).size(14.5).color(theme::ink()));
                                            ui.add_space(4.0);
                                            para(ui, no_project_body(zh), 12.5, theme::ink_dim());
                                        } else if report.is_none() {
                                            if let Some(err) = &scan_error {
                                                kit::notice(ui, cw, &explain_scan_err(err, zh), kit::Tone::Error);
                                            } else if job == Some(HealthJob::Scan) {
                                                para(ui, scanning_body(zh), 12.5, theme::ink_dim());
                                            }
                                        } else if let Some(rep) = &report {
                                            if let Some(fr) = &fix_report {
                                                draw_receipts(ui, fr, cw, zh);
                                            }
                                            if rep.clean {
                                                ui.add_space(10.0);
                                                kit::notice(
                                                    ui,
                                                    cw,
                                                    &format!("✓ {}", clean_title(zh)),
                                                    kit::Tone::Success,
                                                );
                                                ui.add_space(8.0);
                                                ui.label(RichText::new(clean_title(zh)).size(16.0).color(theme::ink()));
                                                ui.add_space(4.0);
                                                para(ui, clean_sub(zh), 12.5, theme::ink_dim());
                                                ui.add_space(8.0);
                                            } else {
                                                for sev in [Severity::Error, Severity::Warning, Severity::Info] {
                                                    let group: Vec<&HealthItem> = rep.items.iter().filter(|i| i.severity == sev).collect();
                                                    if group.is_empty() {
                                                        continue;
                                                    }
                                                    small_heading(ui, &format!("{} · {}", sev_label(sev, zh), group.len()), sev_color(sev));
                                                    for it in group {
                                                        draw_issue(ui, it, zh);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    HealthTab::Backup => {
                                        ui.add_space(6.0);
                                        if !has_project {
                                            kit::notice(ui, cw, backup_no_project(zh), kit::Tone::Error);
                                        } else {
                                            let (row, _) = ui.allocate_exact_size(Vec2::new(cw, 30.0), Sense::hover());
                                            let checked = if include_lumen { kit::Check::On } else { kit::Check::Off };
                                            let toggled = kit::checkbox(
                                                ui,
                                                row,
                                                egui::Id::new("health_bk_include"),
                                                include_lumen_label(zh),
                                                checked,
                                                !busy,
                                                include_lumen_a11y(zh),
                                            );
                                            hits.backup_include = Some(row);
                                            if toggled {
                                                flags.backup_toggle = true;
                                            }
                                            ui.add_space(6.0);
                                            para(ui, backup_hint(zh), 12.0, theme::ink_dim());
                                            ui.add_space(10.0);
                                            let back_busy = if job == Some(HealthJob::Backup) { Some(backing_up_label(zh)) } else { None };
                                            let enabled = has_project && !busy;
                                            let (clicked, rect) = btn(ui, backup_label(zh), backup_a11y(zh), "health_bk_run", kit::ButtonKind::Primary, enabled, back_busy);
                                            hits.backup_run = Some(rect);
                                            if clicked {
                                                flags.backup_run = true;
                                            }
                                            if let Some(err) = &backup_error {
                                                ui.add_space(8.0);
                                                kit::notice(ui, cw, err, kit::Tone::Error);
                                            }
                                            if let Some(br) = &backup_report {
                                                ui.add_space(10.0);
                                                kit::notice(ui, cw, &backup_success_text(br, zh), kit::Tone::Success);
                                                ui.add_space(6.0);
                                                kv(ui, if zh { "归档路径" } else { "Archive path" }, &br.zip_path.display().to_string());
                                                kv(ui, if zh { "文件数" } else { "Files" }, &format!("{}", br.files));
                                                if zh {
                                                    kv(ui, "原始大小", &format!("{} 字节", br.bytes_uncompressed));
                                                    kv(ui, "zip 大小", &format!("{} 字节", br.bytes_zip));
                                                    kv(ui, "完整性校验", if br.verified { "通过（逐条解压并校验 CRC）" } else { "未通过" });
                                                    kv(ui, "含 .lumen", if br.includes_lumen { "是（快照 / 归档 / 回收站 / 分片 / 元数据）" } else { "否（仅清单；归档 / 回收站 / 快照不在包内）" });
                                                } else {
                                                    kv(ui, "Original size", &format!("{} bytes", br.bytes_uncompressed));
                                                    kv(ui, "Zip size", &format!("{} bytes", br.bytes_zip));
                                                    kv(ui, "Integrity check", if br.verified { "Passed (every entry extracted, CRC verified)" } else { "Failed" });
                                                    kv(ui, "Includes .lumen", if br.includes_lumen { "Yes (snapshots / archive / trash / chunks / metadata)" } else { "No (manifest only; archive / trash / snapshots not included)" });
                                                }
                                                for wmsg in &br.warnings {
                                                    kit::notice(ui, cw, wmsg, kit::Tone::Error);
                                                    ui.add_space(4.0);
                                                }
                                                if !br.skipped.is_empty() {
                                                    let txt = if zh {
                                                        format!("已跳过 {} 个易变/临时文件或符号链接（未进包）。", br.skipped.len())
                                                    } else {
                                                        format!("{} volatile/temp file(s) or symlinks were skipped (not packed).", br.skipped.len())
                                                    };
                                                    para(ui, &txt, 12.0, theme::ink_dim());
                                                    ui.add_space(4.0);
                                                }
                                                ui.add_space(6.0);
                                                let (rev, rr) = btn(ui, reveal_label(zh), reveal_a11y(zh), "health_bk_reveal", kit::ButtonKind::Secondary, true, None);
                                                hits.backup_reveal = Some(rr);
                                                if rev {
                                                    flags.backup_reveal = true;
                                                }
                                            }
                                        }
                                    }
                                    HealthTab::Import => {
                                        ui.add_space(6.0);
                                        para(ui, import_hint(zh), 12.0, theme::ink_dim());
                                        ui.add_space(8.0);
                                        // zip 选择
                                        ui.horizontal(|ui| {
                                            let (clicked, rect) = btn(ui, pick_zip_label(zh), pick_zip_a11y(zh), "health_import_pick_zip", kit::ButtonKind::Secondary, !picker_open && !busy, None);
                                            hits.import_pick_zip = Some(rect);
                                            if clicked {
                                                flags.pick_zip = true;
                                            }
                                            let (txt, col) = match &import_zip {
                                                Some(p) => (p.display().to_string(), theme::ink()),
                                                None => (none_selected(zh).to_string(), theme::ink_faint()),
                                            };
                                            ui.add(egui::Label::new(RichText::new(txt).size(12.0).color(col)).wrap());
                                        });
                                        ui.add_space(5.0);
                                        // 目标目录选择
                                        ui.horizontal(|ui| {
                                            let (clicked, rect) = btn(ui, pick_dest_label(zh), pick_dest_a11y(zh), "health_import_pick_dest", kit::ButtonKind::Secondary, !picker_open && !busy, None);
                                            hits.import_pick_dest = Some(rect);
                                            if clicked {
                                                flags.pick_dest = true;
                                            }
                                            let (txt, col) = match &import_dest {
                                                Some(p) => (p.display().to_string(), theme::ink()),
                                                None => (none_selected(zh).to_string(), theme::ink_faint()),
                                            };
                                            ui.add(egui::Label::new(RichText::new(txt).size(12.0).color(col)).wrap());
                                        });
                                        if import_dest_auto && import_dest.is_some() {
                                            ui.add_space(3.0);
                                            para(ui, if zh { "已自动建议一个同目录下的新文件夹，可点「选择目标目录…」更换。" } else { "A fresh sibling folder was suggested automatically; choose another folder if you prefer." }, 11.5, theme::ink_faint());
                                        }
                                        if picker_open {
                                            ui.add_space(4.0);
                                            para(ui, picker_open_hint(zh), 12.0, theme::ink_dim());
                                        }
                                        ui.add_space(10.0);
                                        let can_import = import_zip.is_some() && import_dest.is_some() && !busy && !picker_open;
                                        let imp_busy = if job == Some(HealthJob::Import) { Some(importing_label(zh)) } else { None };
                                        let (clicked, rect) = btn(ui, import_label(zh), import_a11y(zh), "health_import_run", kit::ButtonKind::Primary, can_import, imp_busy);
                                        hits.import_run = Some(rect);
                                        if clicked {
                                            flags.import_run = true;
                                        }
                                        if import_zip.is_none() || import_dest.is_none() {
                                            ui.add_space(4.0);
                                            para(ui, if zh { "先选好备份 zip 与目标目录，才能导入。" } else { "Choose both a backup zip and a destination folder before importing." }, 12.0, theme::ink_faint());
                                        }
                                        if let Some(err) = &import_error {
                                            ui.add_space(8.0);
                                            kit::notice(ui, cw, err, kit::Tone::Error);
                                        }
                                        if let Some(ir) = &import_report {
                                            ui.add_space(10.0);
                                            kit::notice(ui, cw, &import_success_text(ir, zh), kit::Tone::Success);
                                            ui.add_space(6.0);
                                            kv(ui, if zh { "目标目录" } else { "Destination folder" }, &ir.dest.display().to_string());
                                            kv(ui, if zh { "工程清单版本" } else { "Manifest version" }, &ir.manifest_version.to_string());
                                            kv(
                                                ui,
                                                if zh { "含 .lumen 历史/元数据" } else { "Includes .lumen history/metadata" },
                                                if ir.included_lumen {
                                                    if zh { "是（快照 / 归档 / 回收站 / 分片 / 元数据）" } else { "Yes (snapshots / archive / trash / chunks / metadata)" }
                                                } else if zh {
                                                    "否（仅清单；快照 / 归档 / 回收站不在包内）"
                                                } else {
                                                    "No (manifest only; snapshots / archive / trash not included)"
                                                },
                                            );
                                            if !ir.ignored_volatile.is_empty() {
                                                let txt = if zh {
                                                    format!("已忽略 {} 个易变条目（锁 / WAL / 索引 / 审计 / 临时文件），未解压。", ir.ignored_volatile.len())
                                                } else {
                                                    format!("{} volatile entr(ies) (locks / WAL / index / audit / temp files) were ignored and not extracted.", ir.ignored_volatile.len())
                                                };
                                                para(ui, &txt, 12.0, theme::ink_dim());
                                                ui.add_space(4.0);
                                            }
                                            for wmsg in &ir.warnings {
                                                kit::notice(ui, cw, wmsg, kit::Tone::Info);
                                                ui.add_space(4.0);
                                            }
                                            ui.add_space(6.0);
                                            let (open, ro) = btn(ui, open_imported_label(zh), open_imported_a11y(zh), "health_import_open", kit::ButtonKind::Secondary, !busy, None);
                                            hits.import_open = Some(ro);
                                            if open {
                                                flags.import_open = true;
                                            }
                                        }
                                    }
                                }
                            });
                    });
                });
        });

    // ---- 把本帧的交互结果写回 / 触发动作（在面板闭包之外，避免借用冲突）
    app.health_ui.hits = hits;
    if flags.backup_toggle {
        app.health_ui.include_lumen = !include_lumen;
    }
    if flags.tab.is_some() {
        if let Some(t) = flags.tab {
            app.health_ui.tab = t;
        }
    }
    if flags.close || scrim_clicked {
        app.health_close_panel(ctx);
        return;
    }
    if flags.rescan {
        app.health_start_scan(ctx);
    }
    if flags.fix {
        app.health_start_fix_plan(ctx);
    }
    if flags.fix_cancel {
        app.health_cancel_fix();
    }
    if flags.fix_confirm {
        app.health_confirm_fix(ctx);
    }
    if flags.backup_run {
        app.health_start_backup(ctx);
    }
    if flags.backup_reveal {
        if let Some(br) = app.health_ui.backup_report.as_ref() {
            reveal_in_folder(&br.zip_path);
        }
    }
    if flags.pick_zip {
        app.health_spawn_pick(ctx, true);
    }
    if flags.pick_dest {
        app.health_spawn_pick(ctx, false);
    }
    if flags.import_run {
        app.health_start_import(ctx);
    }
    if flags.import_open {
        app.health_open_imported(ctx);
    }
}
