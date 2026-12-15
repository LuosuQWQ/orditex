//! F-20：版本历史（快照）浮层。
//!
//! 工程模式专属：列出当前文档的快照（时间 / 标签 / 大小），选中后看行级 diff
//! （快照 → 当前内容），可以拍一份当前内容（含未保存改动），也可以恢复到选中的快照。
//! 存储全走 `lumen_store::SnapshotStore`（和 CLI `snapshot.*` 同一套）；这里只做 UI 与 diff。
//!
//! 数据安全：`SnapshotStore::restore` 的「恢复前自动」快照拍的是**磁盘上**的状态。
//! 编辑器里有未保存改动时，本面板在调 `restore` 之前会先把当前 buffer 另拍一份
//! （[`UNSAVED_SAFETY_LABEL`]），两份都在列表里看得到，不会因为恢复而丢字。

use std::path::{Path, PathBuf};

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Align2};
use lumen_core::layout::SnapshotMeta;
use lumen_core::TextBuffer;
use lumen_store::{NewlineStyle, RestoreOutcome, SnapshotStore, RESTORE_LABEL};

use crate::app::LumenApp;
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;

/// 手动快照的标签（和 CLI 的 `snapshot.create --label` 是同一个字段，落盘原样保存）。
pub const MANUAL_LABEL: &str = "手动";
/// 恢复前为「编辑器里还没落盘的改动」补拍的那一份的标签。
///
/// 故意和 [`RESTORE_LABEL`] 不同：store 自己拍的是磁盘状态，这一份是 buffer；
/// 两者内容可能不同，分开命名用户才分得清。带标签的快照按 store 的保留策略永不被清。
pub const UNSAVED_SAFETY_LABEL: &str = "恢复前自动（未保存改动）";

/// 超过这个行数就不跑 O(n·m) 的 LCS，退化为整块替换（前后各列若干行）。
pub const DIFF_LCS_MAX_LINES: usize = 4000;
/// 退化模式下新旧两侧各最多列多少行（总行数 ≤ 2×）。
pub const DIFF_BLOCK_LIMIT_PER_SIDE: usize = 2000;
/// 面板里 diff 最多画多少行（展示行，含折叠提示行），超出提示「还有 N 行未显示」。
pub const DIFF_SHOW_ROWS: usize = 800;
/// 每组改动前后保留的上下文行数。
pub const DIFF_CONTEXT_LINES: usize = 2;

const PANEL_ID: &str = "history";
const PAD: f32 = 14.0;

// ---- 面板里的字阶与节奏（字号取 docs/42 的档：14 标题 / 12 辅 / 11.5 弱；面板内统一比例字体）----
/// 左列快照行高：两行（时间 + 标签），比单行列表（26–34）高一点。
const ROW_H: f32 = 40.0;
/// 时间行中心距行顶。
const ROW_PRIMARY_CY: f32 = 13.0;
/// 标签行中心距行顶。
const ROW_LABEL_CY: f32 = 28.5;
/// 行内左内边距（选中竖标 3pt 之后留 9pt）。
const ROW_PAD_L: f32 = 12.0;
/// 行内右内边距。
const ROW_PAD_R: f32 = 8.0;
/// 时间与大小之间至少留的空。
const ROW_META_GAP: f32 = 6.0;
const ROW_TIME_PX: f32 = 12.0;
const ROW_LABEL_PX: f32 = 11.5;
const ROW_META_PX: f32 = 11.5;

/// 左右两栏间距（靠留白分栏，不画分隔线）。
const COL_GAP: f32 = 18.0;

/// diff 正文字号：和编辑器正文同一族的比例字体（docs/42：面板内统一比例字体），
/// 快照里的稿子读起来还是稿子，不像终端输出。
const DIFF_PX: f32 = 12.5;
/// diff 单行行高。
const DIFF_ROW_H: f32 = 20.0;
/// diff 行左侧的校样边栏：改动行的批注线画在这里，正文让开它。
const DIFF_GUTTER: f32 = 12.0;
/// 批注线宽与上下缩进（每个改动行一小段竖线）。
const DIFF_MARK_W: f32 = 2.0;
const DIFF_MARK_INSET: f32 = 3.5;

/// 底部动作按钮：高 28（和「关于」的 pill 一致），左右内边距与最小宽。
const BTN_H: f32 = 28.0;
const BTN_PAD_X: f32 = 14.0;
const BTN_MIN_W: f32 = 88.0;
const BTN_PX: f32 = 12.5;
/// 底部动作行上方留白 / 按钮与说明行之间留白。
const FOOTER_TOP: f32 = 8.0;
const NOTE_GAP: f32 = 6.0;
/// 弱说明字号。
const NOTE_PX: f32 = 11.5;

/// egui 0.29 浮动滚动条宽约 10pt、不占布局，行宽自己让出来。
const SCROLL_RESERVE: f32 = 12.0;

// ============================================================ 行级 diff（纯函数）

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    /// 两边都有、内容相同。
    Same,
    /// 当前内容里有、快照里没有（前缀 `+`）。
    Add,
    /// 快照里有、当前内容里没有（前缀 `-`）。
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffKind,
    pub text: String,
}

impl DiffRow {
    /// 面板里实际画出来的一行：`+新增` / `-删除` / ` 相同`（前缀一个字符，不额外加空格，
    /// 这样 `+新第二行`、`-第二行` 是连续文本，也方便用例断言）。
    pub fn marked(&self) -> String {
        let p = match self.kind {
            DiffKind::Same => ' ',
            DiffKind::Add => '+',
            DiffKind::Del => '-',
        };
        format!("{p}{}", self.text)
    }
}

/// 把文本切成行：空串 = 0 行；`split('\n')` 保留末尾空行（尾部换行的差异看得见）；
/// 每行去掉 CRLF 的 `\r`（CRLF 与 LF 的同内容行算相同）。
fn split_lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// 行级 diff：以快照（`old`）为基准，对照当前内容（`new`）。
///
/// - 相同行 → [`DiffKind::Same`]；`new` 多出来的行 → `Add`；`old` 独有的行 → `Del`；
/// - 正常规模用 LCS（最长公共子序列）回溯，输出顺序对替换是「先删后增」；
/// - 任一侧超过 [`DIFF_LCS_MAX_LINES`] 行时不做 LCS，退化为整块替换：
///   先列旧的前 [`DIFF_BLOCK_LIMIT_PER_SIDE`] 行（Del），再列新的前同样多行（Add）；
/// - 返回的行数有上界（≤ 8000），任何输入都不会 panic。
pub fn line_diff(old: &str, new: &str) -> Vec<DiffRow> {
    if old == new {
        return Vec::new();
    }
    let a = split_lines(old);
    let b = split_lines(new);
    if a.len() > DIFF_LCS_MAX_LINES || b.len() > DIFF_LCS_MAX_LINES {
        let mut rows = Vec::with_capacity(2 * DIFF_BLOCK_LIMIT_PER_SIDE);
        for l in a.iter().take(DIFF_BLOCK_LIMIT_PER_SIDE) {
            rows.push(DiffRow { kind: DiffKind::Del, text: (*l).to_string() });
        }
        for l in b.iter().take(DIFF_BLOCK_LIMIT_PER_SIDE) {
            rows.push(DiffRow { kind: DiffKind::Add, text: (*l).to_string() });
        }
        return rows;
    }

    // 公共前后缀先剥掉：典型的小改动只对中间那一小段做 DP。
    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }

    let mut rows: Vec<DiffRow> = Vec::with_capacity(a.len() + b.len());
    for l in &a[..pre] {
        rows.push(DiffRow { kind: DiffKind::Same, text: (*l).to_string() });
    }
    let am = &a[pre..a.len() - suf];
    let bm = &b[pre..b.len() - suf];
    rows.extend(lcs_rows(am, bm));
    for l in &a[a.len() - suf..] {
        rows.push(DiffRow { kind: DiffKind::Same, text: (*l).to_string() });
    }
    rows
}

/// 中间段的标准 LCS 回溯。`a`/`b` 行数受 [`DIFF_LCS_MAX_LINES`] 约束，DP 表最大 4001²。
fn lcs_rows(a: &[&str], b: &[&str]) -> Vec<DiffRow> {
    let n = a.len();
    let m = b.len();
    if n == 0 {
        return b.iter().map(|l| DiffRow { kind: DiffKind::Add, text: (*l).to_string() }).collect();
    }
    if m == 0 {
        return a.iter().map(|l| DiffRow { kind: DiffKind::Del, text: (*l).to_string() }).collect();
    }
    // dp[i][j] = a[i..] 与 b[j..] 的 LCS 长度。u16 足够（行数 ≤ 4000）。
    let stride = m + 1;
    let mut dp = vec![0u16; (n + 1) * stride];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * stride + j] = if a[i] == b[j] {
                dp[(i + 1) * stride + j + 1] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
            };
        }
    }
    let mut rows = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if a[i] == b[j] {
            rows.push(DiffRow { kind: DiffKind::Same, text: a[i].to_string() });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
            rows.push(DiffRow { kind: DiffKind::Del, text: a[i].to_string() });
            i += 1;
        } else {
            rows.push(DiffRow { kind: DiffKind::Add, text: b[j].to_string() });
            j += 1;
        }
    }
    while i < n {
        rows.push(DiffRow { kind: DiffKind::Del, text: a[i].to_string() });
        i += 1;
    }
    while j < m {
        rows.push(DiffRow { kind: DiffKind::Add, text: b[j].to_string() });
        j += 1;
    }
    rows
}

/// 给界面看的展示行：把离改动太远的大段相同行折成一行「… N 行未改动」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Row(DiffRow),
    /// 折叠了多少行相同内容。
    Gap(usize),
}

/// 每组改动（Add/Del 连续段）前后各保留 `context` 行 Same，其余 Same 折成 [`DiffLine::Gap`]。
/// 没有任何改动时返回空（界面据此显示「完全相同」）。
pub fn collapse_context(rows: &[DiffRow], context: usize) -> Vec<DiffLine> {
    let changed: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind != DiffKind::Same)
        .map(|(i, _)| i)
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    let mut keep = vec![false; rows.len()];
    for &c in &changed {
        let lo = c.saturating_sub(context);
        let hi = (c + context).min(rows.len() - 1);
        for k in lo..=hi {
            keep[k] = true;
        }
    }
    let mut out = Vec::new();
    let mut gap = 0usize;
    for (i, r) in rows.iter().enumerate() {
        if keep[i] {
            if gap > 0 {
                out.push(DiffLine::Gap(gap));
                gap = 0;
            }
            out.push(DiffLine::Row(r.clone()));
        } else {
            gap += 1;
        }
    }
    if gap > 0 {
        out.push(DiffLine::Gap(gap));
    }
    out
}

// ============================================================ 展示辅助（纯函数）

/// 快照时间 → `YYYY-MM-DD HH:MM`。
///
/// 快照 id 与 `meta.ts` 都是 UTC（`lumen_store::clock` 不认时区）；这里沿用例
/// `session::fmt_local_minute` 的约定按 UTC+8 近似本地时间，国内用户看到的分钟数是对的，
/// 跨日自动进位。不引时区库。id 解析不了就退到 `ts`，都不行原样返回 `ts`。
pub fn format_snapshot_time(meta: &SnapshotMeta) -> String {
    if let Some(s) = from_snapshot_id(&meta.id) {
        return s;
    }
    if let Some(s) = from_rfc3339(&meta.ts) {
        return s;
    }
    meta.ts.clone()
}

const LOCAL_OFFSET_SECS: i64 = 8 * 3600;

fn fmt_local(y: i64, mo: i64, d: i64, hh: i64, mi: i64, ss: i64) -> String {
    let days = lumen_store::clock::days_from_civil(y, mo, d);
    let local = days * 86_400 + hh * 3600 + mi * 60 + ss + LOCAL_OFFSET_SECS;
    let ld = local.div_euclid(86_400);
    let sod = local.rem_euclid(86_400);
    let (yy, mm, dd) = lumen_store::clock::civil_from_days(ld);
    format!("{yy:04}-{mm:02}-{dd:02} {:02}:{:02}", sod / 3600, (sod % 3600) / 60)
}

fn from_snapshot_id(id: &str) -> Option<String> {
    if !id.is_ascii() || id.len() < 15 {
        return None;
    }
    let b = id.as_bytes();
    if b[8] != b'-' {
        return None;
    }
    if !b[..8].iter().all(|c| c.is_ascii_digit()) || !b[9..15].iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // 同一秒内重复创建的后缀：`-2`、`-3`…
    let tail = &id[15..];
    if !tail.is_empty() {
        if !tail.starts_with('-') || tail.len() < 2 || !tail[1..].bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    let num = |s: &str| s.parse::<i64>().ok();
    let y = num(&id[0..4])?;
    let mo = num(&id[4..6])?;
    let d = num(&id[6..8])?;
    let hh = num(&id[9..11])?;
    let mi = num(&id[11..13])?;
    let ss = num(&id[13..15])?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || hh > 23 || mi > 59 || ss > 59 {
        return None;
    }
    Some(fmt_local(y, mo, d, hh, mi, ss))
}

fn from_rfc3339(ts: &str) -> Option<String> {
    if !ts.is_ascii() || ts.len() < 20 {
        return None;
    }
    let b = ts.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |s: &str| s.parse::<i64>().ok();
    let y = num(&ts[0..4])?;
    let mo = num(&ts[5..7])?;
    let d = num(&ts[8..10])?;
    let hh = num(&ts[11..13])?;
    let mi = num(&ts[14..16])?;
    let ss = num(&ts[17..19])?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || hh > 23 || mi > 59 || ss > 59 {
        return None;
    }
    Some(fmt_local(y, mo, d, hh, mi, ss))
}

/// 大小统一用 KB（1 位小数），从 `meta.bytes` 来。
pub fn format_size_kb(bytes: u64) -> String {
    format!("{:.1} KB", bytes as f64 / 1024.0)
}

/// 快照标签的展示文案。
///
/// 空标签 = 自动快照；本程序写的三个已知标签按界面语言显示（英文界面不夹中文）；
/// 其余标签（用户自定义、CLI 写的 `cli:doc.save` 之类）原样显示。
pub fn snapshot_label(label: Option<&str>, zh: bool) -> String {
    match label.map(str::trim) {
        None | Some("") => {
            if zh {
                "自动".to_string()
            } else {
                "Auto".to_string()
            }
        }
        Some(s) if s == MANUAL_LABEL => {
            if zh {
                MANUAL_LABEL.to_string()
            } else {
                "Manual".to_string()
            }
        }
        Some(s) if s == RESTORE_LABEL => {
            if zh {
                RESTORE_LABEL.to_string()
            } else {
                "Auto before restore".to_string()
            }
        }
        Some(s) if s == UNSAVED_SAFETY_LABEL => {
            if zh {
                UNSAVED_SAFETY_LABEL.to_string()
            } else {
                "Auto before restore (unsaved edits)".to_string()
            }
        }
        Some(s) => s.to_string(),
    }
}

/// 拍完快照后留在面板里的那条回执。按钮叫「拍一份快照」，回执用同一个词；
/// 元数据用句读分开，不用中圆点串。只有真有未保存改动时才提这一句。
fn snapshot_saved_message(time: &str, size: &str, dirty: bool, zh: bool) -> String {
    match (zh, dirty) {
        (true, true) => format!("已拍快照：{time}，{size}（含未保存的改动）。"),
        (true, false) => format!("已拍快照：{time}，{size}。"),
        (false, true) => format!("Snapshot taken: {time}, {size} (includes unsaved edits)."),
        (false, false) => format!("Snapshot taken: {time}, {size}."),
    }
}

// ============================================================ 面板状态

/// 当前活动文档能不能用快照（有工程 + 文档在工程根之下）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryGate {
    Ready { root: PathBuf, doc: String },
    NoProject,
    NoPath,
    OutsideProject,
}

/// 列表是按哪份文档、哪个工程根载入的。变了就重新拉列表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryKey {
    pub root: PathBuf,
    pub doc: String,
    pub serial: u64,
}

/// 面板里的一行操作结果（成功/失败都留在面板里，不自动消失）。
#[derive(Debug, Clone)]
pub struct HistoryStatus {
    pub text: String,
    pub error: bool,
}

/// 选中快照与当前内容的 diff。
#[derive(Debug, Clone)]
pub struct HistoryDiff {
    pub rows: Vec<DiffRow>,
    pub added: usize,
    pub removed: usize,
    /// 行数超过 LCS 上限，走了整块替换。
    pub degraded: bool,
}

/// 版本历史面板的全部缓存状态。挂在 `LumenApp::history` 上。
#[derive(Debug, Default)]
pub struct HistoryState {
    pub key: Option<HistoryKey>,
    /// 当前文档的快照，**新的在前**。
    pub metas: Vec<SnapshotMeta>,
    /// 选中的快照 id。
    pub selected: Option<String>,
    pub diff: Option<HistoryDiff>,
    pub diff_error: Option<String>,
    /// 上次算 diff 时的 (快照 id, buffer 版本)；相同就不重读正文。
    pub diff_stamp: Option<(String, u64)>,
    pub status: Option<HistoryStatus>,
    /// 上一帧面板是否开着（用来识别外部直接改 `history_open` 的打开动作）。
    pub was_open: bool,
    /// 本帧画出去的列表行热区：(快照 id, 矩形)。用例/真机自检用。
    pub row_rects: Vec<(String, egui::Rect)>,
    pub take_rect: Option<egui::Rect>,
    pub restore_rect: Option<egui::Rect>,
    pub close_rect: Option<egui::Rect>,
    /// docs/44 I1：刚发生过一次快照恢复 → 历史层自己的 Ctrl+Z（撤销这次恢复）才可用。
    /// 没有恢复时 Ctrl+Z 不归历史层，也不会漏给编辑器。撤销/重做后清零。
    pub undo_restore_armed: bool,
}

fn normalize_path(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    if let Some(parent) = p.parent() {
        if let Ok(pc) = std::fs::canonicalize(parent) {
            if let Some(name) = p.file_name() {
                return pc.join(name);
            }
        }
    }
    p.to_path_buf()
}

fn gate_message(gate: &HistoryGate, zh: bool) -> String {
    match gate {
        HistoryGate::Ready { .. } => String::new(),
        HistoryGate::NoProject => {
            if zh {
                "版本历史只在工程里可用。先打开或新建一个工程，快照会保存在工程的 .lumen/snapshots 文件夹里。"
                    .to_string()
            } else {
                "Version history is available in projects only. Open or create a project first; snapshots are kept in its .lumen/snapshots folder."
                    .to_string()
            }
        }
        HistoryGate::NoPath => {
            if zh {
                "当前文档还没有保存到工程里。先把它保存进工程，就能为它拍快照。".to_string()
            } else {
                "This document has not been saved into a project yet. Save it inside a project to use snapshots."
                    .to_string()
            }
        }
        HistoryGate::OutsideProject => {
            if zh {
                "当前文档不在打开的工程里，快照只适用于工程内的文档。".to_string()
            } else {
                "This document is outside the open project. Snapshots are only available for documents inside the project."
                    .to_string()
            }
        }
    }
}

// ============================================================ LumenApp 上的入口与动作

impl LumenApp {
    /// 当前活动文档是否可用快照：有工程，且 `doc.path` 在 `project.root()` 之下。
    pub fn history_gate(&self) -> HistoryGate {
        let Some(p) = self.project.as_ref() else {
            return HistoryGate::NoProject;
        };
        let Some(path) = self.doc().path.as_ref() else {
            return HistoryGate::NoPath;
        };
        let root_abs = normalize_path(p.root());
        let path_abs = normalize_path(path);
        match path_abs.strip_prefix(&root_abs) {
            Ok(rel) => {
                let rel = rel.to_string_lossy().replace('\\', "/");
                let rel = lumen_store::normalize_rel(&rel);
                if rel.is_empty() || rel.split('/').any(|c| c == "..") {
                    HistoryGate::OutsideProject
                } else {
                    HistoryGate::Ready { root: p.root().to_path_buf(), doc: rel }
                }
            }
            Err(_) => HistoryGate::OutsideProject,
        }
    }

    /// 打开版本历史面板并立刻载入列表（菜单 / 命令面板 / 快捷键 / 用例都走这里）。
    pub fn history_open_panel(&mut self) {
        self.history_open = true;
        self.history.was_open = true;
        self.history = HistoryState { was_open: true, ..HistoryState::default() };
        self.history_sync();
    }

    /// 收起面板并清掉缓存。
    pub fn history_close(&mut self) {
        self.history_open = false;
        self.history = HistoryState::default();
    }

    /// 开 ↔ 关（Ctrl+Shift+H）。
    pub fn history_toggle(&mut self) {
        if self.history_open {
            self.history_close();
        } else {
            self.history_open_panel();
        }
    }

    fn history_current_text(&self) -> String {
        let d = self.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }

    fn history_set_status(&mut self, text: impl Into<String>, error: bool) {
        self.history.status = Some(HistoryStatus { text: text.into(), error });
    }

    /// 工程根 / 活动文档变了就重新拉列表并清掉选中与 diff。
    /// 每帧调也便宜：key 没变时只做一次路径比较。
    pub fn history_sync(&mut self) {
        let key = match self.history_gate() {
            HistoryGate::Ready { root, doc } => {
                Some(HistoryKey { root, doc, serial: self.doc().serial })
            }
            _ => None,
        };
        if key == self.history.key {
            return;
        }
        self.history.key = key;
        self.history.metas.clear();
        self.history.selected = None;
        self.history.diff = None;
        self.history.diff_error = None;
        self.history.diff_stamp = None;
        self.history.status = None;
        if self.history.key.is_some() {
            self.history_reload();
        }
    }

    /// 按当前 `history.key` 重新读快照列表（新的在前）；选中项若已不存在就清掉。
    fn history_reload(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(k) = self.history.key.clone() else {
            self.history.metas.clear();
            return;
        };
        let store = SnapshotStore::new(&k.root);
        match store.list(&k.doc) {
            Ok(mut list) => {
                list.reverse();
                self.history.metas = list;
            }
            Err(e) => {
                self.history.metas.clear();
                let msg = if zh {
                    format!("读取快照列表失败：{e}")
                } else {
                    format!("Could not list snapshots: {e}")
                };
                self.history_set_status(msg, true);
            }
        }
        if let Some(sel) = self.history.selected.clone() {
            if !self.history.metas.iter().any(|m| m.id == sel) {
                self.history.selected = None;
                self.history.diff = None;
                self.history.diff_error = None;
                self.history.diff_stamp = None;
            }
        }
    }

    /// 选中第 `index` 条（`history.metas` 的下标，0 = 最新），读正文并算与当前 buffer 的 diff。
    pub fn history_select(&mut self, index: usize) -> bool {
        self.history_sync();
        let Some(m) = self.history.metas.get(index).cloned() else {
            return false;
        };
        self.history.selected = Some(m.id);
        self.history.diff = None;
        self.history.diff_error = None;
        self.history.diff_stamp = None;
        self.history.status = None;
        self.history_refresh_diff(true);
        // 选中本身成功；读正文失败记在 diff_error 里（界面据此禁用恢复并显示原因）。
        true
    }

    /// 按 id 选中；找不到返回 false。
    pub fn history_select_by_id(&mut self, id: &str) -> bool {
        let Some(index) = self.history.metas.iter().position(|m| m.id == id) else {
            return false;
        };
        self.history_select(index)
    }

    /// 为选中的快照（重新）计算 diff。`force=false` 时同一个 (id, buffer 版本) 不重复解压。
    /// 返回是否拿到了可显示的 diff。
    pub fn history_refresh_diff(&mut self, force: bool) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some(sel) = self.history.selected.clone() else {
            self.history.diff = None;
            self.history.diff_error = None;
            self.history.diff_stamp = None;
            return false;
        };
        let version = self.doc().buffer.version();
        let stamp = (sel.clone(), version);
        if !force && self.history.diff_stamp.as_ref() == Some(&stamp) {
            return self.history.diff.is_some();
        }
        self.history.diff_stamp = Some(stamp);
        self.history.diff = None;
        self.history.diff_error = None;
        let Some(k) = self.history.key.clone() else {
            return false;
        };
        let Some(meta) = self.history.metas.iter().find(|m| m.id == sel).cloned() else {
            return false;
        };
        let store = SnapshotStore::new(&k.root);
        let body = match store.read_body(&meta) {
            Ok(b) => b,
            Err(e) => {
                let msg = if zh {
                    format!("读取快照失败：{e}。这份快照暂时不能查看或恢复，请换一份试试。")
                } else {
                    format!("Could not read the snapshot: {e}. It cannot be viewed or restored right now; try another snapshot.")
                };
                self.history.diff_error = Some(msg);
                return false;
            }
        };
        let text = self.history_current_text();
        let old_lines = split_lines(&body).len();
        let new_lines = split_lines(&text).len();
        let degraded = old_lines > DIFF_LCS_MAX_LINES || new_lines > DIFF_LCS_MAX_LINES;
        let rows = line_diff(&body, &text);
        let added = rows.iter().filter(|r| r.kind == DiffKind::Add).count();
        let removed = rows.iter().filter(|r| r.kind == DiffKind::Del).count();
        self.history.diff = Some(HistoryDiff { rows, added, removed, degraded });
        true
    }

    /// 只读 / 锁定（以及恢复时的 Word 导入文档）时给一句人话；可用返回 None。
    fn history_block_reason(&self, zh: bool, restore: bool) -> Option<String> {
        let d = self.doc();
        if d.locked {
            return Some(if restore {
                if zh {
                    "这份文档已锁定，先解锁才能恢复快照。".to_string()
                } else {
                    "This document is locked. Unlock it before restoring a snapshot.".to_string()
                }
            } else if zh {
                "这份文档已锁定，先解锁才能拍快照。".to_string()
            } else {
                "This document is locked. Unlock it before taking a snapshot.".to_string()
            });
        }
        if d.readonly {
            return Some(if restore {
                if zh {
                    "这份文档是只读的，不能恢复快照。".to_string()
                } else {
                    "This document is read-only. Snapshots cannot be restored into it.".to_string()
                }
            } else if zh {
                "这份文档是只读的，不能拍快照。".to_string()
            } else {
                "This document is read-only. Snapshots cannot be taken for it.".to_string()
            });
        }
        if restore && d.docx_source.is_some() {
            return Some(if zh {
                "从 Word 导入的文档暂不支持恢复快照。".to_string()
            } else {
                "Restoring snapshots is not supported for documents imported from Word yet.".to_string()
            });
        }
        None
    }

    /// 拍一份快照：把当前 buffer 全文（含未保存改动）写成 `label = "手动"` 的快照。
    /// 成功后刷新列表并选中这份新快照。返回是否成功（失败原因在 `history.status`）。
    pub fn history_take_snapshot(&mut self) -> bool {
        let zh = self.lang == Lang::Zh;
        self.history_sync();
        let (root, doc) = match self.history_gate() {
            HistoryGate::Ready { root, doc } => (root, doc),
            other => {
                let msg = gate_message(&other, zh);
                self.history_set_status(msg, true);
                return false;
            }
        };
        if let Some(reason) = self.history_block_reason(zh, false) {
            self.history_set_status(reason, true);
            return false;
        }
        let dirty = self.doc().dirty;
        let text = self.history_current_text();
        let store = SnapshotStore::new(&root);
        match store.create(&doc, &text, Some(MANUAL_LABEL)) {
            Ok(meta) => {
                self.history_reload();
                self.history.selected = Some(meta.id.clone());
                self.history.diff = None;
                self.history.diff_error = None;
                self.history.diff_stamp = None;
                self.history_refresh_diff(true);
                let time = format_snapshot_time(&meta);
                let size = format_size_kb(meta.bytes);
                let msg = snapshot_saved_message(&time, &size, dirty, zh);
                self.history_set_status(msg, false);
                true
            }
            Err(e) => {
                let msg = if zh {
                    format!("拍快照失败：{e}")
                } else {
                    format!("Could not take a snapshot: {e}")
                };
                self.history_set_status(msg, true);
                self.history_reload();
                false
            }
        }
    }

    /// 恢复选中的快照（没有选中 → 提示并返回 false）。
    pub fn history_restore_selected(&mut self) -> bool {
        let zh = self.lang == Lang::Zh;
        let Some(id) = self.history.selected.clone() else {
            let msg = if zh {
                "先在左侧选择一份要恢复的快照。".to_string()
            } else {
                "Select a snapshot on the left to restore it.".to_string()
            };
            self.history_set_status(msg, true);
            return false;
        };
        self.history_restore(&id)
    }

    /// 把当前活动文档恢复到 `id` 这份快照。
    ///
    /// 流程：校验 →（若有未保存改动）先把 buffer 拍成 [`UNSAVED_SAFETY_LABEL`] 快照 →
    /// `SnapshotStore::restore`（它先拍磁盘状态为 [`RESTORE_LABEL`] 再写回磁盘）→
    /// 把 `outcome.text` 整篇换进 buffer（记一步撤销、清脏、对齐磁盘指纹、回顶）。
    /// 失败时 buffer 一个字节都不动，错误留在 `history.status`。
    pub fn history_restore(&mut self, id: &str) -> bool {
        let zh = self.lang == Lang::Zh;
        self.history_sync();
        let (root, doc) = match self.history_gate() {
            HistoryGate::Ready { root, doc } => (root, doc),
            other => {
                let msg = gate_message(&other, zh);
                self.history_set_status(msg, true);
                return false;
            }
        };
        if let Some(reason) = self.history_block_reason(zh, true) {
            self.history_set_status(reason, true);
            return false;
        }
        let store = SnapshotStore::new(&root);

        // store 的「恢复前自动」拍的是磁盘；编辑器里未保存的改动它看不到。
        // 先把当前 buffer 自己存一份，存不下就取消恢复（宁可不动，也不能丢字）。
        let dirty = self.doc().dirty;
        let mut unsaved_safety: Option<SnapshotMeta> = None;
        if dirty {
            let text = self.history_current_text();
            match store.create(&doc, &text, Some(UNSAVED_SAFETY_LABEL)) {
                Ok(m) => unsaved_safety = Some(m),
                Err(e) => {
                    let msg = if zh {
                        format!("未保存的改动没能先存成快照，已取消恢复：{e}")
                    } else {
                        format!("Could not save the unsaved edits as a snapshot; restore cancelled: {e}")
                    };
                    self.history_set_status(msg, true);
                    return false;
                }
            }
        }

        match store.restore(&doc, id) {
            Ok(outcome) => {
                self.history_apply_restored(&outcome);
                self.history_reload();
                self.history.selected = Some(outcome.restored.id.clone());
                self.history.diff = None;
                self.history.diff_error = None;
                self.history.diff_stamp = None;
                self.history_refresh_diff(true);
                let t = format_snapshot_time(&outcome.restored);
                let st = format_snapshot_time(&outcome.safety);
                let mut msg = if zh {
                    format!("已恢复到 {t} 的快照。恢复前的内容已自动存为「恢复前自动」快照（{st}）。")
                } else {
                    format!("Restored the snapshot from {t}. The previous state was saved automatically as an \"Auto before restore\" snapshot ({st}).")
                };
                if let Some(m) = &unsaved_safety {
                    let ut = format_snapshot_time(m);
                    msg.push_str(&if zh {
                        format!("恢复前未保存的改动也单独存成了一份快照（{ut}）。")
                    } else {
                        format!(" Unsaved edits were also saved as a separate snapshot ({ut}).")
                    });
                }
                msg.push_str(if zh {
                    "按 Ctrl+Z 可以撤销这次恢复。"
                } else {
                    " Press Ctrl+Z to undo the restore."
                });
                self.history_set_status(msg, false);
                true
            }
            Err(e) => {
                // 失败：buffer 不动。store 可能在失败前已拍过安全快照，刷新列表让用户看到真实情况。
                self.history_reload();
                let msg = if zh {
                    format!("恢复失败：{e}。当前文档没有改动。")
                } else {
                    format!("Restore failed: {e}. The current document was left unchanged.")
                };
                self.history_set_status(msg, true);
                false
            }
        }
    }

    /// 恢复成功后把文本装回编辑器并让「文档状态」和磁盘一致。
    fn history_apply_restored(&mut self, outcome: &RestoreOutcome) {
        let new = outcome.text.clone();
        let old = {
            let d = self.doc();
            let len = d.buffer.len_bytes();
            d.buffer.slice(0..len).to_string()
        };
        // 只有真的换掉了正文，这一步撤销才存在；历史层的 Ctrl+Z 仅在这之后武装。
        self.history.undo_restore_armed = old != new;
        let d = self.doc_mut();
        let len = d.buffer.len_bytes();
        if old != new {
            match d.buffer.replace(0..len, &new) {
                Ok(_) => {
                    d.undo.record(0, &old, &new);
                }
                Err(_) => {
                    // 兜底：整块重建（正常 buffer 走不到这里）。撤销栈清空，但内容一定对齐磁盘。
                    d.buffer = lumen_core::DocBuffer::from_text(new.clone());
                    d.undo = lumen_core::UndoStack::default();
                }
            }
        }
        // 视口回顶、光标归零（旧偏移在新正文里没有意义）。
        d.cursor = 0;
        d.anchor = None;
        d.scroll = 0.0;
        // 正文已由 store.restore 写回磁盘：和「刚保存过」同状态。
        d.dirty = false;
        let h = lumen_store::fnv1a64(new.as_bytes());
        d.disk_hash = h;
        d.disk_text_hash = Some(h);
        d.save_error = None;
        d.conflict = false;
        d.io.encoding = outcome.encoding;
        d.io.newline = outcome.newline;
        d.eol_crlf = outcome.newline == NewlineStyle::Crlf;
        d.io.flush_required = false;
        // 磁盘戳对齐刚写回的文件；WAL 该记的水印记上并清掉旧通道（和保存后的收尾一致）。
        d.io.refresh_stamp(&outcome.path);
        d.io.mark_saved(&outcome.path);
        self.scroll_anchor = None;
        self.visible_first_line = None;
        self.refresh_toc();
    }
}

// ============================================================ 绘制

/// 底部说明：恢复前 store 会先替磁盘状态拍一份（编辑器里未保存的另有安全快照）。
fn footer_note(zh: bool) -> &'static str {
    if zh {
        "恢复前会自动再拍一份当前状态。"
    } else {
        "Restore first saves the current state as a snapshot."
    }
}

/// 左右两栏的宽度。左列只放时间 + 标签 + 大小（最窄要容得下 16 位时间与大小同行），
/// 封顶 230，余下都给 diff；窄窗（screen 640 → 面板 592 → 内宽 564）右列仍有 350+。
fn column_widths(inner_w: f32) -> (f32, f32) {
    let left_w = (inner_w * 0.34).clamp(184.0, 230.0);
    let right_w = (inner_w - left_w - COL_GAP).max(120.0);
    (left_w, right_w)
}

/// 对比栏的增删计数：只报非零的那一侧；用词（新增 / 删去）而不是光秃秃的符号，
/// 颜色和 diff 行一致（新增 ink、删去 danger）。方向是「从这份快照到现在」。
/// `right_aligned`：宽栏时靠右、先排「删去」再排「新增」（右到左布局）；
/// 窄栏时另起一行、从左到右排「新增」「删去」。
fn paint_diff_counts(ui: &mut egui::Ui, d: &HistoryDiff, zh: bool, right_aligned: bool) {
    if d.added == 0 && d.removed == 0 {
        return;
    }
    let added = |ui: &mut egui::Ui| {
        if d.added > 0 {
            ui.label(
                egui::RichText::new(if zh { format!("新增 {} 行", d.added) } else { format!("Added {}", d.added) })
                    .size(12.0)
                    .color(theme::ink()),
            );
        }
    };
    let removed = |ui: &mut egui::Ui| {
        if d.removed > 0 {
            ui.label(
                egui::RichText::new(if zh { format!("删去 {} 行", d.removed) } else { format!("Removed {}", d.removed) })
                    .size(12.0)
                    .color(theme::danger()),
            );
        }
    };
    if right_aligned {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            removed(ui);
            added(ui);
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            added(ui);
            removed(ui);
        });
    }
}

/// 单行、不换行的 layout job：超过 `max_w` 就省略并打上 `elided`，不会画出自己的格子。
fn one_line(text: String, font: egui::FontId, color: egui::Color32, max_w: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    job
}

fn x_button(ui: &mut egui::Ui, name: &str) -> (bool, egui::Rect) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, name, a11y::clickable);
    let color = if resp.hovered() { theme::ink() } else { theme::ink_faint() };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        "×",
        egui::FontId::new(17.0, egui::FontFamily::Proportional),
        color,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (resp.clicked(), rect)
}

/// 底部动作的两种分量：`Primary` 是这一步真正要承担后果的动作（恢复），
/// `Secondary` 是随时可做、不改正文的留档（拍快照）。同一套自绘外壳，只换填色与字色。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonTone {
    Primary,
    Secondary,
}

/// 自绘动作按钮（不用 `egui::Button`：它的 `.fill()` 会连 hover 底色一起覆盖掉，
/// 拍快照按钮原来就因此没有悬停反馈）。四态：常态 / 悬停 / 按下 / 禁用，另画键盘焦点环。
///
/// - Primary：`ink` 底 + `surface` 字（纸白主题像一枚墨印，深色主题自动反过来），
///   悬停向 `surface` 调 14% 变柔，按下换 `ink_dim`，禁用退回 `surface_2` + `ink_faint`。
/// - Secondary：`surface_2` 底 + `ink` 字，悬停换成和「关于」的 pill 一样的
///   `surface` 底 + `line_soft` 细描边（否则和面板同色会消失），按下用 `accent_sel`。
///
/// 颜色全部来自 `theme` 令牌（`mix` 也是令牌派生）；a11y 名字就是按钮上的字。
fn action_button(ui: &mut egui::Ui, label: &str, tone: ButtonTone, enabled: bool) -> (bool, egui::Rect) {
    let font = egui::FontId::new(BTN_PX, egui::FontFamily::Proportional);
    // 先用占位色量宽度，真正的字色在确定状态后用 fallback 填。
    let measured = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::PLACEHOLDER);
    let w = (measured.size().x + BTN_PAD_X * 2.0).max(BTN_MIN_W);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, BTN_H), egui::Sense::click());
    a11y::region_with(ui, rect, resp.id, Role::Button, label, |b| {
        a11y::clickable(b);
        if !enabled {
            b.set_disabled();
        }
    });
    let hovered = enabled && resp.hovered();
    let pressed = hovered && resp.is_pointer_button_down_on();
    let rounding = egui::Rounding::same(theme::RADIUS_SMALL);
    let none = egui::Stroke::NONE;
    let (fill, stroke, text_color) = match (tone, enabled) {
        (ButtonTone::Primary, true) => {
            if pressed {
                (theme::ink_dim(), none, theme::surface())
            } else if hovered {
                (theme::mix(theme::ink(), theme::surface(), 0.14), none, theme::surface())
            } else {
                (theme::ink(), none, theme::surface())
            }
        }
        (ButtonTone::Primary, false) => (theme::surface_2(), none, theme::ink_faint()),
        (ButtonTone::Secondary, true) => {
            if pressed {
                (theme::accent_sel(), egui::Stroke::new(1.0_f32, theme::accent_sel()), theme::ink())
            } else if hovered {
                (theme::surface(), egui::Stroke::new(1.0_f32, theme::line_soft()), theme::ink())
            } else {
                (theme::surface_2(), egui::Stroke::new(1.0_f32, theme::surface_2()), theme::ink())
            }
        }
        (ButtonTone::Secondary, false) => (theme::surface(), none, theme::ink_faint()),
    };
    let p = ui.painter();
    p.rect(rect, rounding, fill, stroke);
    if resp.has_focus() {
        p.rect_stroke(rect.expand(1.0), rounding, egui::Stroke::new(1.0_f32, theme::accent()));
    }
    let galley = p.layout_no_wrap(label.to_owned(), font, egui::Color32::PLACEHOLDER);
    p.galley(rect.center() - galley.size() * 0.5, galley, text_color);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (enabled && resp.clicked(), rect)
}

#[derive(Default)]
struct PanelHits {
    rows: Vec<(String, egui::Rect)>,
    take: Option<egui::Rect>,
    restore: Option<egui::Rect>,
    close: Option<egui::Rect>,
}

#[derive(Default)]
struct PanelActions {
    close: bool,
    row: Option<usize>,
    take: bool,
    restore: bool,
}

/// 在浮层里画面板内容。只读 `app`；点了什么记在 `acts` 里，由 [`draw`] 在 Area 结束后执行。
fn panel_ui(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    app: &LumenApp,
    gate: &HistoryGate,
    zh: bool,
    w: f32,
    inner_max_h: f32,
    hits: &mut PanelHits,
    acts: &mut PanelActions,
) {
    ui.set_style(crate::ui::prefs::themed_style(ctx));
    ui.set_width(w - PAD * 2.0);
    ui.set_max_height(inner_max_h);
    let start_y = ui.cursor().top();

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(if zh { "版本历史" } else { "Version history" })
                .size(14.0)
                .color(theme::ink()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (clicked, rect) = x_button(ui, if zh { "关闭版本历史" } else { "Close version history" });
            hits.close = Some(rect);
            if clicked {
                acts.close = true;
            }
        });
    });
    ui.add_space(4.0);

    let (root, doc) = match gate {
        HistoryGate::Ready { root, doc } => (root, doc),
        other => {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(gate_message(other, zh))
                    .size(13.0)
                    .color(theme::ink_dim()),
            );
            return;
        }
    };
    let _ = (root, doc);

    ui.label(
        egui::RichText::new(if zh {
            "快照会连同未保存的改动一起保存。"
        } else {
            "Snapshots include unsaved edits."
        })
        .size(NOTE_PX)
        .color(theme::ink_faint()),
    );
    ui.add_space(8.0);

    if let Some(st) = &app.history.status {
        ui.label(
            egui::RichText::new(&st.text)
                .size(12.0)
                .color(if st.error { theme::danger() } else { theme::ink_dim() }),
        );
        ui.add_space(6.0);
    }

    // 下半部分（列表 + diff + 动作行 + 说明）吃满剩余高度，矮窗自动变矮、内部滚动。
    let used = (ui.cursor().top() - start_y).max(0.0);
    let inner_w = w - PAD * 2.0;
    // 底部说明退到按钮下一行独占一行：先按内宽排好、量出高度再预留，窄窗不会和按钮互相挤。
    let note_galley = ui.painter().layout(
        footer_note(zh).to_owned(),
        egui::FontId::new(NOTE_PX, egui::FontFamily::Proportional),
        theme::ink_faint(),
        inner_w,
    );
    let footer_h = FOOTER_TOP + BTN_H + NOTE_GAP + note_galley.size().y;
    let body_h = (inner_max_h - used - footer_h).max(110.0);
    let (left_w, right_w) = column_widths(inner_w);
    let gap = COL_GAP;
    // egui 在相邻控件之间已经自动留了 item_spacing：add_space 只补足到我们想要的间距，
    // 否则两栏合计会多出一个 spacing（面板会比 w 宽出 6pt）、底部会多出两个（高 8pt）。
    let gap_extra = (gap - ui.spacing().item_spacing.x).max(0.0);
    let footer_gap = (FOOTER_TOP - ui.spacing().item_spacing.y).max(0.0);
    let note_gap = (NOTE_GAP - ui.spacing().item_spacing.y).max(0.0);
    let selected = app.history.selected.clone();
    let metas = &app.history.metas;

    ui.horizontal_top(|ui| {
        // ---------------- 左列：快照列表（新的在上）
        ui.allocate_ui_with_layout(
            egui::vec2(left_w, body_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_size(egui::vec2(left_w, body_h));
                if metas.is_empty() {
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(if zh { "还没有快照" } else { "No snapshots yet" })
                            .size(13.0)
                            .color(theme::ink()),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(if zh {
                            "点下面的「拍一份快照」，把此刻的稿子存一份。"
                        } else {
                            "Click \"Take snapshot\" below to save the draft as it is now."
                        })
                        .size(12.0)
                        .color(theme::ink_dim()),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("f20_history_list")
                        .auto_shrink([false, false])
                        .max_height(body_h)
                        .show(ui, |ui| {
                            ui.set_min_width(left_w);
                            let row_w = (ui.available_width() - SCROLL_RESERVE).max(120.0);
                            let time_font = egui::FontId::new(ROW_TIME_PX, egui::FontFamily::Proportional);
                            let label_font = egui::FontId::new(ROW_LABEL_PX, egui::FontFamily::Proportional);
                            let meta_font = egui::FontId::new(ROW_META_PX, egui::FontFamily::Proportional);
                            for (idx, m) in metas.iter().enumerate() {
                                let sel = selected.as_deref() == Some(m.id.as_str());
                                let (rect, resp) =
                                    ui.allocate_exact_size(egui::vec2(row_w, ROW_H), egui::Sense::click());
                                let time = format_snapshot_time(m);
                                let label = snapshot_label(m.label.as_deref(), zh);
                                let size = format_size_kb(m.bytes);
                                // 读屏名字永远是完整的（截断只发生在画面层）。
                                let name = format!("{time} · {label} · {size}");
                                a11y::region_with(ui, rect, resp.id, Role::ListItem, name, |b| {
                                    b.set_selected(sel);
                                    a11y::clickable(b);
                                });
                                let hovered = resp.hovered();
                                // 选中/悬停时底色变深，ink_faint 在浅色主题的这两块底上只有 ~4.3:1：
                                // 次要信息这时升一档到 ink_dim（>=5.2:1），正文时间始终 ink。
                                let meta_color = if sel || hovered { theme::ink_dim() } else { theme::ink_faint() };
                                let label_color = theme::ink_dim();
                                let time_color = theme::ink();
                                let p = ui.painter();
                                if sel {
                                    p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::accent_sel());
                                    // 选中不只靠底色：左侧再加一条竖标（只在当前正在看的这一版上）。
                                    p.rect_filled(
                                        egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
                                        egui::Rounding::same(1.5),
                                        theme::accent(),
                                    );
                                } else if hovered {
                                    p.rect_filled(rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                                }
                                // 行宽是硬的：长标签（用户自定义 / CLI 标签、英文安全快照名）截断加省略号，
                                // 不越过行右缘；被截了才挂悬停提示给完整值。
                                let inner_row = (row_w - ROW_PAD_L - ROW_PAD_R).max(24.0);
                                let size_g = p.layout_job(one_line(size.clone(), meta_font.clone(), meta_color, inner_row));
                                let time_max = (inner_row - size_g.size().x - ROW_META_GAP).max(24.0);
                                let time_g = p.layout_job(one_line(time.clone(), time_font.clone(), time_color, time_max));
                                let label_g = p.layout_job(one_line(label.clone(), label_font.clone(), label_color, inner_row));
                                let time_elided = time_g.elided;
                                let label_elided = label_g.elided;
                                let primary_y = rect.top() + ROW_PRIMARY_CY;
                                let label_y = rect.top() + ROW_LABEL_CY;
                                p.galley(
                                    egui::pos2(rect.left() + ROW_PAD_L, primary_y - time_g.size().y * 0.5),
                                    time_g,
                                    time_color,
                                );
                                p.galley(
                                    egui::pos2(rect.right() - ROW_PAD_R - size_g.size().x, primary_y - size_g.size().y * 0.5),
                                    size_g,
                                    meta_color,
                                );
                                p.galley(
                                    egui::pos2(rect.left() + ROW_PAD_L, label_y - label_g.size().y * 0.5),
                                    label_g,
                                    label_color,
                                );
                                let resp = if time_elided || label_elided {
                                    let mut tip = String::new();
                                    if time_elided {
                                        tip.push_str(&time);
                                    }
                                    if label_elided {
                                        if !tip.is_empty() {
                                            tip.push('\n');
                                        }
                                        tip.push_str(&label);
                                    }
                                    resp.on_hover_text(tip)
                                } else {
                                    resp
                                };
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if resp.clicked() {
                                    acts.row = Some(idx);
                                }
                                hits.rows.push((m.id.clone(), rect));
                                ui.add_space(2.0);
                            }
                        });
                }
            },
        );
        ui.add_space(gap_extra);
        // ---------------- 右列：diff（校样）
        ui.allocate_ui_with_layout(
            egui::vec2(right_w, body_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_size(egui::vec2(right_w, body_h));
                let diff = app.history.diff.as_ref();
                let header_top = ui.cursor().top();
                let caption = if zh { "与当前内容对比" } else { "Compared with current text" };
                // 右列够宽（640 窗的右列约 354pt）时标题与计数同一行、计数靠右；
                // 再窄（<320pt）就把计数另起一行，英文的长标题和两个词不会叠在一起。
                if right_w >= 320.0 {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(caption).size(12.0).color(theme::ink_dim()));
                        if let Some(d) = diff {
                            paint_diff_counts(ui, d, zh, true);
                        }
                    });
                } else {
                    ui.label(egui::RichText::new(caption).size(12.0).color(theme::ink_dim()));
                    if let Some(d) = diff {
                        paint_diff_counts(ui, d, zh, false);
                    }
                }
                ui.add_space(4.0);

                // 实际用掉多少就扣多少（窄栏另起一行的计数、换行的标题都算在内）。
                let header_used = (ui.cursor().top() - header_top).max(0.0);
                let avail_h = (body_h - header_used).max(40.0);
                if let Some(err) = &app.history.diff_error {
                    ui.label(egui::RichText::new(err).size(12.0).color(theme::danger()));
                    return;
                }
                if selected.is_none() {
                    let hint = if metas.is_empty() {
                        if zh {
                            "拍了第一份快照后，选中它，这里会显示它和当前内容的逐行差异。"
                        } else {
                            "Once you take a snapshot, select it to see its line-by-line differences from the current text here."
                        }
                    } else if zh {
                        "在左侧选一份快照，看看它和当前内容差在哪。"
                    } else {
                        "Select a snapshot on the left to see how it differs from the current text."
                    };
                    ui.label(egui::RichText::new(hint).size(12.0).color(theme::ink_faint()));
                    return;
                }
                let Some(d) = diff else {
                    return;
                };
                if d.added == 0 && d.removed == 0 {
                    ui.label(
                        egui::RichText::new(if zh {
                            "这份快照与当前内容完全相同，没有差异。"
                        } else {
                            "This snapshot is identical to the current text - no differences."
                        })
                        .size(12.0)
                        .color(theme::ink_dim()),
                    );
                    return;
                }

                let display = collapse_context(&d.rows, DIFF_CONTEXT_LINES);
                let show = display.len().min(DIFF_SHOW_ROWS);
                let hidden = display.len().saturating_sub(show);
                let notes = usize::from(hidden > 0) + usize::from(d.degraded);
                let scroll_h = (avail_h - notes as f32 * 20.0).max(40.0);
                // 稿子还是用比例字体读：不把中文正文塞进等宽格子。
                let font = egui::FontId::new(DIFF_PX, egui::FontFamily::Proportional);
                let row_h = DIFF_ROW_H;
                let galleys: Vec<std::sync::Arc<egui::Galley>> = display[..show]
                    .iter()
                    .map(|line| match line {
                        DiffLine::Row(r) => {
                            let color = match r.kind {
                                DiffKind::Same => theme::ink_dim(),
                                DiffKind::Add => theme::ink(),
                                DiffKind::Del => theme::danger(),
                            };
                            ui.painter().layout_no_wrap(r.marked(), font.clone(), color)
                        }
                        DiffLine::Gap(n) => {
                            let text = if zh {
                                format!("… {n} 行未改动")
                            } else {
                                format!("… {n} unchanged lines")
                            };
                            ui.painter().layout_no_wrap(text, font.clone(), theme::ink_faint())
                        }
                    })
                    .collect();
                let max_w = galleys.iter().map(|g| g.size().x).fold(0.0_f32, f32::max);
                let total_h = (show as f32 * row_h).max(1.0);
                egui::ScrollArea::both()
                    .id_salt("f20_history_diff")
                    .auto_shrink([false, false])
                    .max_height(scroll_h)
                    .show(ui, |ui| {
                        let w_use = (max_w + DIFF_GUTTER).max(ui.available_width());
                        let (rect, _resp) =
                            ui.allocate_exact_size(egui::vec2(w_use, total_h), egui::Sense::hover());
                        let p = ui.painter();
                        for (i, g) in galleys.iter().enumerate() {
                            let row_top = rect.top() + i as f32 * row_h;
                            if let DiffLine::Row(r) = &display[i] {
                                // 记得这一笔：改动行在左缘留一道校样竖线——新增用 accent、删去用 danger；
                                // 相同行、折叠行什么都不画。整块 diff 只此一个记号，其余交给字色。
                                let mark = match r.kind {
                                    DiffKind::Add => Some(theme::accent()),
                                    DiffKind::Del => Some(theme::danger()),
                                    DiffKind::Same => None,
                                };
                                if let Some(color) = mark {
                                    let mark_rect = egui::Rect::from_min_size(
                                        egui::pos2(rect.left() + 2.0, row_top + DIFF_MARK_INSET),
                                        egui::vec2(DIFF_MARK_W, row_h - DIFF_MARK_INSET * 2.0),
                                    );
                                    p.rect_filled(mark_rect, egui::Rounding::same(1.0), color);
                                }
                            }
                            let y = row_top + ((row_h - g.size().y) * 0.5).max(0.0);
                            p.galley(egui::pos2(rect.left() + DIFF_GUTTER, y), g.clone(), theme::ink());
                        }
                    });
                if hidden > 0 {
                    ui.label(
                        egui::RichText::new(if zh {
                            format!("还有 {hidden} 行未显示")
                        } else {
                            format!("{hidden} more lines not shown")
                        })
                        .size(NOTE_PX)
                        .color(theme::ink_faint()),
                    );
                }
                if d.degraded {
                    ui.label(
                        egui::RichText::new(if zh {
                            format!("文件较大：已按整块替换对比，只列出新旧各前 {DIFF_BLOCK_LIMIT_PER_SIDE} 行。")
                        } else {
                            format!("Large file: compared as a block replacement, limited to the first {DIFF_BLOCK_LIMIT_PER_SIDE} lines of each side.")
                        })
                        .size(NOTE_PX)
                        .color(theme::ink_faint()),
                    );
                }
            },
        );
    });

    ui.add_space(footer_gap);
    // ---------------- 底部动作行：左次（留档，不改正文）右主（恢复）；说明退到下一行，窄窗不挤。
    ui.horizontal(|ui| {
        let (take_clicked, take_rect) = action_button(
            ui,
            if zh { "拍一份快照" } else { "Take snapshot" },
            ButtonTone::Secondary,
            true,
        );
        hits.take = Some(take_rect);
        if take_clicked {
            acts.take = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let can_restore = selected.is_some() && app.history.diff_error.is_none();
            let (restore_clicked, restore_rect) = action_button(
                ui,
                if zh { "恢复此快照" } else { "Restore this snapshot" },
                ButtonTone::Primary,
                can_restore,
            );
            hits.restore = Some(restore_rect);
            if restore_clicked {
                acts.restore = true;
            }
        });
    });
    ui.add_space(note_gap);
    let (note_rect, _) = ui.allocate_exact_size(note_galley.size(), egui::Sense::hover());
    ui.painter().galley(note_rect.min, note_galley, theme::ink_faint());
}

/// 画版本历史浮层（由 `LumenApp::ui` 在浮层区每帧调用）。面板关着时立刻返回。
pub fn draw(ctx: &egui::Context, app: &mut LumenApp) {
    if !app.history_open {
        app.history.was_open = false;
        return;
    }
    if !app.history.was_open {
        // 外部（菜单/用例）直接把 history_open 置真：当作刚打开，清缓存后载入。
        app.history = HistoryState { was_open: true, ..HistoryState::default() };
        app.history_sync();
    } else {
        app.history_sync();
    }
    app.history_refresh_diff(false);

    // docs/44 I1：本帧键盘事件暂存在键盘主人那里，只有最上层（这里是它）才在这里取回。
    app.replay_keys_for(crate::app::ModalLayer::History, ctx);
    let zh = app.lang == Lang::Zh;
    let mut open = true;
    // Esc = 关闭（和首选项/关于/命令面板一致）；输入法组合期间不抢 Esc。
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        open = false;
    }

    let gate = app.history_gate();
    let screen = ctx.screen_rect();
    let w = (screen.width() - 48.0).clamp(360.0, 720.0);
    let top = (screen.height() * 0.08).clamp(16.0, 72.0);
    let max_h = (screen.height() - top - 16.0).max(180.0);
    let inner_max_h = (max_h - PAD * 2.0).max(120.0);

    let mut hits = PanelHits::default();
    let mut acts = PanelActions::default();
    if open {
        egui::Area::new(egui::Id::new(PANEL_ID))
            .order(egui::Order::Tooltip)
            .fixed_pos(egui::pos2(screen.center().x - w * 0.5, screen.top() + top))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme::surface())
                    .rounding(egui::Rounding::same(theme::RADIUS_CARD))
                    .inner_margin(egui::Margin::same(PAD))
                    .show(ui, |ui| {
                        panel_ui(ui, ctx, app, &gate, zh, w, inner_max_h, &mut hits, &mut acts);
                    });
            });
    }

    app.history.row_rects = hits.rows;
    app.history.take_rect = hits.take;
    app.history.restore_rect = hits.restore;
    app.history.close_rect = hits.close;

    if acts.close || !open {
        app.history_close();
        return;
    }
    if let Some(idx) = acts.row {
        app.history_select(idx);
    }
    if acts.restore {
        app.history_restore_selected();
    }
    if acts.take {
        app.history_take_snapshot();
    }
}

// ============================================================ 单测（纯函数）

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(rows: &[DiffRow]) -> Vec<DiffKind> {
        rows.iter().map(|r| r.kind).collect()
    }

    fn texts(rows: &[DiffRow]) -> Vec<&str> {
        rows.iter().map(|r| r.text.as_str()).collect()
    }

    fn marked(rows: &[DiffRow]) -> Vec<String> {
        rows.iter().map(|r| r.marked()).collect()
    }

    fn meta(id: &str, ts: &str, label: Option<&str>, bytes: u64) -> SnapshotMeta {
        SnapshotMeta { id: id.into(), doc: "章.md".into(), ts: ts.into(), label: label.map(|s| s.into()), bytes, hash: 0 }
    }

    #[test]
    fn diff_pure_addition() {
        let rows = line_diff("a\nb", "a\nb\nc");
        assert_eq!(kinds(&rows), vec![DiffKind::Same, DiffKind::Same, DiffKind::Add]);
        assert_eq!(texts(&rows), vec!["a", "b", "c"]);
        assert_eq!(marked(&rows), vec![" a", " b", "+c"]);
    }

    #[test]
    fn diff_pure_deletion() {
        let rows = line_diff("a\nb\nc", "a\nc");
        assert_eq!(kinds(&rows), vec![DiffKind::Same, DiffKind::Del, DiffKind::Same]);
        assert_eq!(texts(&rows), vec!["a", "b", "c"]);
        assert_eq!(marked(&rows), vec![" a", "-b", " c"]);
    }

    #[test]
    fn diff_replacement_is_del_then_add() {
        let rows = line_diff("旧文本\n第二行\n", "旧文本\n新第二行\n");
        assert_eq!(
            kinds(&rows),
            vec![DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Same]
        );
        assert_eq!(texts(&rows), vec!["旧文本", "第二行", "新第二行", ""]);
        let m = marked(&rows);
        assert!(m.contains(&"-第二行".to_string()));
        assert!(m.contains(&"+新第二行".to_string()));
    }

    #[test]
    fn diff_empty_to_nonempty_and_back() {
        let rows = line_diff("", "甲\n乙");
        assert_eq!(kinds(&rows), vec![DiffKind::Add, DiffKind::Add]);
        assert_eq!(texts(&rows), vec!["甲", "乙"]);
        let back = line_diff("甲\n乙", "");
        assert_eq!(kinds(&back), vec![DiffKind::Del, DiffKind::Del]);
        assert_eq!(texts(&back), vec!["甲", "乙"]);
        assert!(line_diff("", "").is_empty());
    }

    #[test]
    fn diff_identical_or_only_line_endings_is_empty_change() {
        assert!(line_diff("一样\n两行\n", "一样\n两行\n").is_empty());
        // CRLF 与 LF 的同内容行算相同：没有增删（全是 Same）。
        let rows = line_diff("a\r\nb\r\n", "a\nb\n");
        assert_eq!(rows.iter().filter(|r| r.kind != DiffKind::Same).count(), 0);
        assert_eq!(texts(&rows), vec!["a", "b", ""]);
    }

    #[test]
    fn diff_chinese_lines_and_trailing_newline() {
        let rows = line_diff("第一行\n第二行", "第一行\n第二行改\n第三行");
        assert_eq!(
            kinds(&rows),
            vec![DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Add]
        );
        assert_eq!(texts(&rows), vec!["第一行", "第二行", "第二行改", "第三行"]);
        // 只差末尾换行：多出来的空行显示为一条新增。
        let tail = line_diff("正文", "正文\n");
        assert_eq!(kinds(&tail), vec![DiffKind::Same, DiffKind::Add]);
        assert_eq!(texts(&tail), vec!["正文", ""]);
    }

    #[test]
    fn diff_large_input_degrades_without_panic() {
        let old: String = (0..6000).map(|i| format!("旧行 {i}\n")).collect();
        let new: String = (0..6000).map(|i| format!("新行 {i}\n")).collect();
        let rows = line_diff(&old, &new);
        assert!(rows.len() <= 2 * DIFF_BLOCK_LIMIT_PER_SIDE, "退化输出要有上界：{}", rows.len());
        assert_eq!(rows.iter().filter(|r| r.kind == DiffKind::Del).count(), DIFF_BLOCK_LIMIT_PER_SIDE);
        assert_eq!(rows.iter().filter(|r| r.kind == DiffKind::Add).count(), DIFF_BLOCK_LIMIT_PER_SIDE);
        assert_eq!(rows[0].text, "旧行 0");
        assert_eq!(rows[DIFF_BLOCK_LIMIT_PER_SIDE].text, "新行 0");
        // 超大且完全相同：直接空（不干活）。
        assert!(line_diff(&old, &old).is_empty());
        // 只有一侧超大：同样走退化，不分配 6000×3 的 DP 表。
        let small = "旧行 0\n旧行 1\n";
        let one_sided = line_diff(&old, small);
        assert!(one_sided.len() <= 2 * DIFF_BLOCK_LIMIT_PER_SIDE);
        // 刚好在上限内仍走 LCS。
        let a: String = (0..4000).map(|i| format!("a{i}\n")).collect();
        let b: String = (0..4000).map(|i| format!("a{i}\n")).collect::<String>() + "尾巴\n";
        let rows = line_diff(&a, &b);
        assert_eq!(kinds(&rows).last(), Some(&DiffKind::Add));
    }

    #[test]
    fn context_collapse_keeps_changes_and_short_context() {
        let old: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 25\n", "line 25 changed\n");
        let rows = line_diff(&old, &new);
        let display = collapse_context(&rows, DIFF_CONTEXT_LINES);
        assert!(display.iter().any(|d| matches!(d, DiffLine::Row(r) if r.kind == DiffKind::Del && r.text == "line 25")));
        assert!(display.iter().any(|d| matches!(d, DiffLine::Row(r) if r.kind == DiffKind::Add && r.text == "line 25 changed")));
        assert!(display.len() < 20, "大片未改动应折叠：{}", display.len());
        assert!(matches!(display.first(), Some(DiffLine::Gap(n)) if *n == 23));
        assert!(matches!(display.last(), Some(DiffLine::Gap(n)) if *n == 23));
        // 没有改动 → 空（界面显示「完全相同」）。
        assert!(collapse_context(&line_diff("x\ny", "x\ny"), DIFF_CONTEXT_LINES).is_empty());
    }

    #[test]
    fn snapshot_time_is_local_plus_eight() {
        let m = meta("20261215-063000", "2026-12-15T06:30:00Z", Some("手动"), 10);
        assert_eq!(format_snapshot_time(&m), "2026-12-15 14:30");
        // 同一秒的重复创建后缀、跨日进位。
        let m = meta("20261215-235000-2", "2026-12-15T23:50:00Z", None, 10);
        assert_eq!(format_snapshot_time(&m), "2026-12-16 07:50");
        // id 坏了退到 ts。
        let m = meta("not-an-id", "2026-01-02T03:04:59Z", None, 0);
        assert_eq!(format_snapshot_time(&m), "2026-01-02 11:04");
        // 都坏了原样返回 ts，不 panic。
        let m = meta("坏", "也坏", None, 0);
        assert_eq!(format_snapshot_time(&m), "也坏");
        let m = meta("20261215-063000", "x", None, 0);
        assert_eq!(format_snapshot_time(&m), "2026-12-15 14:30");
    }

    #[test]
    fn labels_and_sizes() {
        assert_eq!(snapshot_label(Some("手动"), true), "手动");
        assert_eq!(snapshot_label(Some("手动"), false), "Manual");
        assert_eq!(snapshot_label(None, true), "自动");
        assert_eq!(snapshot_label(Some("  "), false), "Auto");
        assert_eq!(snapshot_label(Some(RESTORE_LABEL), true), "恢复前自动");
        assert_eq!(snapshot_label(Some(RESTORE_LABEL), false), "Auto before restore");
        assert_eq!(snapshot_label(Some(UNSAVED_SAFETY_LABEL), false), "Auto before restore (unsaved edits)");
        assert_eq!(snapshot_label(Some("cli:doc.save"), true), "cli:doc.save");
        assert_eq!(format_size_kb(0), "0.0 KB");
        assert_eq!(format_size_kb(1024), "1.0 KB");
        assert_eq!(format_size_kb(1536), "1.5 KB");
    }

    // ---- 呈现层（F-20 打磨）：回执用词、分栏宽度、单行截断 ----

    #[test]
    fn saved_message_reuses_button_word_and_only_mentions_unsaved_when_dirty() {
        let messy = snapshot_saved_message("2026-12-15 14:30", "1.5 KB", true, true);
        assert!(messy.starts_with("已拍快照"), "{messy}");
        assert!(messy.contains("2026-12-15 14:30") && messy.contains("1.5 KB"), "{messy}");
        assert!(messy.contains("含未保存的改动"), "{messy}");
        assert!(!messy.contains(" · "), "回执不再用中圆点串元数据：{messy}");
        let clean = snapshot_saved_message("2026-12-15 14:30", "1.5 KB", false, true);
        assert!(clean.contains("已拍快照") && clean.contains("1.5 KB"), "{clean}");
        assert!(!clean.contains("未保存"), "没有未保存改动时不该提这一句：{clean}");
        let en_dirty = snapshot_saved_message("2026-12-15 14:30", "1.5 KB", true, false);
        assert!(en_dirty.starts_with("Snapshot taken") && en_dirty.contains("unsaved edits"), "{en_dirty}");
        let en_clean = snapshot_saved_message("2026-12-15 14:30", "1.5 KB", false, false);
        assert!(en_clean.starts_with("Snapshot taken") && !en_clean.contains("unsaved"), "{en_clean}");
    }

    #[test]
    fn columns_fit_every_supported_panel_width() {
        // 最窄面板（360 宽 - 两侧 14 内边距 = 332）：左列 184，右列仍 >= 130，合计不越界。
        let (l, r) = column_widths(332.0);
        assert_eq!(l, 184.0);
        assert!(r >= 130.0, "窄窗右列太窄：{r}");
        assert!(l + COL_GAP + r <= 332.0 + 0.01);
        // 640 宽窗口：面板 592 → 内宽 564，右列要放得下标题 + 「新增/删去」两个计数。
        let (l, r) = column_widths(564.0);
        assert!(l < 200.0 && r > 350.0, "640 窗分栏：{l} / {r}");
        assert!(l + COL_GAP + r <= 564.0 + 0.01);
        // 面板到顶 720：左列封顶 230，其余给 diff。
        let (l, r) = column_widths(692.0);
        assert_eq!(l, 230.0);
        assert!((r - 444.0).abs() < 0.01, "{r}");
        assert_eq!(column_widths(1200.0).0, 230.0);
    }

    #[test]
    fn one_line_elides_instead_of_painting_outside_its_row() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let font = egui::FontId::new(ROW_LABEL_PX, egui::FontFamily::Proportional);
            let long = "恢复前自动（未保存改动）".repeat(4);
            let g = ctx.fonts(|f| f.layout_job(one_line(long.clone(), font.clone(), theme::ink_dim(), 120.0)));
            assert!(g.elided, "超宽标签应被省略");
            assert!(g.size().x <= 120.0 + 0.5, "省略后宽度仍越界：{}", g.size().x);
            // 整串仍在 galley 的 job 里（读屏/用例拿到的是完整值），只是画面截短。
            let short = ctx.fonts(|f| f.layout_job(one_line("恢复前自动".to_owned(), font.clone(), theme::ink_dim(), 120.0)));
            assert!(!short.elided, "放得下的标签不应被截");
            // 英文安全快照名在最窄行（172 - 左右内边距 = 152）里会被截，不会压到行外。
            let en = ctx.fonts(|f| f.layout_job(one_line("Auto before restore (unsaved edits)".to_owned(), font, theme::ink_dim(), 152.0)));
            assert!(en.elided && en.size().x <= 152.0 + 0.5, "英文长标签：elided={} w={}", en.elided, en.size().x);
        });
    }
}
