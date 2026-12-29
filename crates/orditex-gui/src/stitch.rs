//! 连续预览的新路径：侧栏 Ctrl+左键多选 → 可编辑的拼接预览标签，Ctrl+S 写回各来源文档。
//!
//! 设计要点：
//! - 预览是一份**真正的临时 Document**（`Document.stitch: Some(StitchMeta)`），没有磁盘路径，
//!   走原有编辑器/撤销栈/查找替换/IME，不新增编辑器分支；
//! - 拼接 = 选中文档正文按 Binder 顺序用固定的单个 `\n` 分隔（只存在于合成缓冲，不写进来源）；
//! - 保存 = 对基线拼接文本与当前文本做字符级最短编辑脚本（Myers），把每个编辑按字符区间分回来源；
//!   只写有实际变化的来源，其它来源一个字节都不动；
//! - 分隔换行是合成字符、不属于任何来源：删除/修改分隔符本身不会写进来源；跨篇替换插入的文字归编辑起点所在来源；
//! - 离开预览（普通点侧栏文档/空白/折叠/切模式/关标签/关窗）若有未保存编辑先弹确认：保存 / 不保存 / 取消。

use std::path::PathBuf;

use eframe::egui::{self, Align2, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer, UndoStack};

use crate::app::{CloseIntent, Document, OrditexApp};
use crate::sidebar::{Mode, Row, RowKind};
use crate::theme;

/// 相邻来源文档之间的标准合成分隔（上一篇已以 `\n` 结尾时）：再补两个换行，
/// 在预览里形成**两行空白**给分界线/上下篇名留位置；合成字符不属于任何来源，不写回文件。
pub const STITCH_SEP: &str = "\n\n";
/// 上一篇没有以换行结尾时，需要三个换行才能同样形成两行空白（第一个只结束上一篇末行）。
pub const STITCH_SEP_NO_EOL: &str = "\n\n\n";
/// 至少选两篇才生成拼接预览；只选一篇时保留多选高亮、等待第二篇。
pub const STITCH_MIN_DOCS: usize = 2;

/// 上一篇正文后面该补的合成换行（只取决于上一篇是否已换行；永远保证下一篇前有两行空白）。
pub fn stitch_sep_for(prev: &str) -> &'static str {
    if prev.ends_with('\n') { STITCH_SEP } else { STITCH_SEP_NO_EOL }
}

/// 规范拼接（仅用于重建预览/空篇等回退）：每篇之间按 `stitch_sep_for` 补合成换行。
pub fn stitch_join(texts: &[String]) -> String {
    let mut out = String::new();
    for (i, t) in texts.iter().enumerate() {
        if i > 0 {
            out.push_str(stitch_sep_for(&texts[i - 1]));
        }
        out.push_str(t);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StitchSource {
    /// 工程相对路径（`/` 分隔），稳定顺序按 Binder 行顺序。
    pub rel: String,
    /// 绝对路径（保存时写回这里）。
    pub abs: PathBuf,
    pub title: String,
    /// 上一次同步/保存时的来源正文快照。
    pub original: String,
    /// 该来源在拼接基线中的字节区间 `[start, end)`（不含合成分隔符）。
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StitchMeta {
    pub sources: Vec<StitchSource>,
    /// 上次同步/保存时的完整拼接文本；diff 的旧侧。
    pub baseline: String,
    /// 当前可见缓冲里各来源正文的字节区间（只给绘制分界/探针用；保存分摊仍用 `sources.start/end` 基线区间）。
    pub live_ranges: Vec<(usize, usize)>,
    /// `live_ranges` 对应的缓冲 version（编辑器每帧只在版本变了时重算）。
    pub live_version: u64,
}

impl StitchMeta {
    pub fn count(&self) -> usize {
        self.sources.len()
    }
}

/// 未保存提示后要执行的离开动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StitchPending {
    /// 只是关闭预览 / 点空白：关掉预览、清多选，不打开别的。
    Dismiss,
    /// 普通点击了侧栏某一行：处理完预览后打开它。
    OpenRow(String),
    /// 折叠/展开文件夹：处理完预览后切换展开态。
    ToggleFolder(String),
    /// 切换侧栏模式（工程 ↔ 文件等）。
    SetMode(Mode),
    /// 关闭预览的同时还要关闭其它普通标签（serial 列表，不含预览自己）。
    CloseDocs(Vec<u64>),
    /// 关闭整个窗口（后面可能还有其它脏的普通文档，沿用旧关闭确认）。
    Quit,
}

/// R3：侧栏行尾顺序数字尾标的实际绘制只读探针（纯视觉，不是正文/不是文件内容）。
#[derive(Clone, Debug, PartialEq)]
pub struct StitchBadge {
    /// 工程 Binder 行 key（相对路径）。
    pub key: String,
    /// 当前拼接顺序，1-based；与 `text` 数值一致。
    pub order: usize,
    pub text: String,
    /// 尾标胶囊/小圆的实际几何（在侧栏行右端 tail 区，右对齐留内边距）。
    pub rect: egui::Rect,
    /// 数字文字实际占用的小矩形（居中在 rect 内）。
    pub text_rect: egui::Rect,
    pub fill: egui::Color32,
    pub border: egui::Color32,
    pub text_color: egui::Color32,
    pub font_size: f32,
    /// 标题绘制时实际使用的裁剪右界（< rect.left()，证明标题布局为尾标预留了空间、不会画到数字下面）。
    pub title_clip_right: f32,
}

/// 保存提示的三个按钮热区（用例/截图脚本按它点）。
#[derive(Clone, Copy, Debug)]
pub struct StitchConfirmHits {
    pub panel: Rect,
    pub save: Rect,
    pub discard: Rect,
    pub cancel: Rect,
    pub close: Rect,
}

impl Default for StitchConfirmHits {
    fn default() -> Self {
        Self { panel: Rect::NOTHING, save: Rect::NOTHING, discard: Rect::NOTHING, cancel: Rect::NOTHING, close: Rect::NOTHING }
    }
}

pub fn stitch_title(n: usize, zh: bool) -> String {
    if zh {
        format!("拼接预览（{n} 篇）")
    } else {
        format!("Stitched preview ({n})")
    }
}

/// 编辑器绘制层喂给分界计算的「本帧已画出的可见行段」只读度量（不是 Document 内容）。
#[derive(Clone, Copy, Debug)]
pub struct StitchRowMetrics {
    pub line: usize,
    pub row_start: usize,
    pub row_end: usize,
    pub row_top: f32,
    pub row_h: f32,
}

/// 一处分界装饰的实际绘制探针：纯视觉，不参与 buffer/diff/保存/复制/搜索。
#[derive(Clone, Debug, PartialEq)]
pub struct StitchDividerPaint {
    /// 第 index 条边界：上篇 = sources[index]，下篇 = sources[index+1]。
    pub index: usize,
    pub upper_title: String,
    pub lower_title: String,
    /// 实际画给用户/探针可读的装饰文字（只画在 painter 上，不进缓冲）。
    pub upper_label: String,
    pub lower_label: String,
    /// 细线：从 (line_x0, line_y) 到 (line_x1, line_y)，正文列内缩、不贯穿整窗。
    pub line_x0: f32,
    pub line_x1: f32,
    pub line_y: f32,
    /// 上篇名右对齐锚点（在线的上方空白行），下篇名左对齐锚点（在线下方空白行）。
    pub upper_anchor: egui::Pos2,
    pub lower_anchor: egui::Pos2,
    pub upper_label_right_aligned: bool,
    pub lower_label_left_aligned: bool,
    /// 两篇之间可见空白行的上下边界（断言分界线落在两段正文之间）。
    pub gap_top: f32,
    pub gap_bottom: f32,
}

/// 在完整文本行起点表 `starts` 里，用当前 live ranges 找到每处相邻来源之间的空白行，
/// 返回该画的分界装饰几何。找不到可见空白（如边界换行被删/来源为空/滚出视口）就安全跳过这一条。
/// 纯函数：不改任何状态、不读输入、不注册交互控件。
pub fn stitch_editor_dividers(
    meta: &StitchMeta,
    rows: &[StitchRowMetrics],
    starts: &[usize],
    rect: egui::Rect,
    text_x: f32,
    content_w: f32,
    zoom: f32,
    zh: bool,
) -> Vec<StitchDividerPaint> {
    let n = meta.sources.len();
    if n < 2 || meta.live_ranges.len() != n {
        return Vec::new();
    }
    let font_size = (11.0 * zoom).clamp(9.0, 16.0);
    let x0 = text_x + 4.0;
    let x1 = (text_x + content_w - 8.0).max(x0 + 24.0);
    let mut out = Vec::new();
    for i in 0..n - 1 {
        let gap_start = meta.live_ranges[i].1;
        let gap_end = meta.live_ranges[i + 1].0;
        if gap_end <= gap_start {
            continue;
        }
        // 本帧画出的、完全落在合成空白区里的空行（全局行起点在 [gap_start, gap_end) 且该行正文为空）。
        let mut gap_rows: Vec<&StitchRowMetrics> = rows
            .iter()
            .filter(|r| {
                r.row_start == 0
                    && r.row_end == 0
                    && starts.get(r.line).map(|&st| st >= gap_start && st < gap_end).unwrap_or(false)
            })
            .collect();
        if gap_rows.is_empty() {
            continue;
        }
        gap_rows.sort_by(|a, b| a.row_top.partial_cmp(&b.row_top).unwrap_or(std::cmp::Ordering::Equal));
        let top = gap_rows[0].row_top;
        let bottom = gap_rows[gap_rows.len() - 1].row_top + gap_rows[gap_rows.len() - 1].row_h;
        if bottom <= top {
            continue;
        }
        let mid = (top + bottom) * 0.5;
        if mid < rect.top() || mid > rect.bottom() {
            continue;
        }
        let (upper_y, lower_y) = if gap_rows.len() >= 2 {
            ((top + mid) * 0.5, (mid + bottom) * 0.5)
        } else {
            (top + (mid - top) * 0.5, mid + (bottom - mid) * 0.5)
        };
        // 标签只放得下一行字体高度：极端缩放/极小行高时仍保持居中不越出空白块。
        let half = font_size * 0.5 + 1.0;
        let upper_y = upper_y.clamp(top + half, mid - half * 0.5);
        let lower_y = lower_y.clamp(mid + half * 0.5, bottom - half);
        let upper = &meta.sources[i];
        let lower = &meta.sources[i + 1];
        let (upper_label, lower_label) = if zh {
            (format!("↑ 上篇：{}", upper.title), format!("↓ 下篇：{}", lower.title))
        } else {
            (format!("↑ Above: {}", upper.title), format!("↓ Below: {}", lower.title))
        };
        out.push(StitchDividerPaint {
            index: i,
            upper_title: upper.title.clone(),
            lower_title: lower.title.clone(),
            upper_label,
            lower_label,
            line_x0: x0,
            line_x1: x1,
            line_y: mid,
            upper_anchor: egui::pos2(x1, upper_y),
            lower_anchor: egui::pos2(x0, lower_y),
            upper_label_right_aligned: true,
            lower_label_left_aligned: true,
            gap_top: top,
            gap_bottom: bottom,
        });
    }
    out
}

/// 把已算好的分界装饰画到编辑器 painter 上：1px 低对比 hairline + 极小低对比上下篇名。
/// 只画形状和文字，不注册任何 Sense/命中区，因此点击、拖动选区、滚轮全部落到原编辑器路径。
pub fn paint_editor_dividers(painter: &egui::Painter, dividers: &[StitchDividerPaint], zoom: f32) {
    let hair = theme::alpha(theme::ink_faint(), 118);
    let label_col = theme::alpha(theme::ink_faint(), 205);
    let font = egui::FontId::new((11.0 * zoom).clamp(9.0, 16.0), egui::FontFamily::Proportional);
    for d in dividers {
        painter.line_segment(
            [egui::pos2(d.line_x0, d.line_y), egui::pos2(d.line_x1, d.line_y)],
            egui::Stroke::new(1.0_f32, hair),
        );
        painter.text(d.upper_anchor, egui::Align2::RIGHT_CENTER, &d.upper_label, font.clone(), label_col);
        painter.text(d.lower_anchor, egui::Align2::LEFT_CENTER, &d.lower_label, font.clone(), label_col);
    }
}

// ============================================================ 字符级 Myers diff → 替换区间

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// 旧文本中的字节区间 `[start, end)`。
    pub start: usize,
    pub end: usize,
    /// 新插入的文本（纯删除为空）。
    pub insert: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal,
    Del,
    Ins,
}

/// diff trace 的内存上限（字节）：Myers 每步保存一整行 `v`，老实现按 D 步无界克隆，
/// N=10 万字符、未保存段 1000 字时可达数 GB（审计 STITCH-M05）。现在超过预算就停止细粒度
/// Myers，保守退化为「把不同的中段整体当成一次替换」——结果仍精确等于 new，但只保证内容正确，
/// 细粒度归属（多个相距很远的编辑各自落点）会合并到中段起点所在来源。
const DIFF_TRACE_BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// 单次 Myers 最多走这么多编辑步（再大就时间也不划算；退化同上）。
const DIFF_MAX_D: usize = 4096;

/// `diff_chars` 的结果：`degraded=true` 表示触到 [`DIFF_TRACE_BUDGET_BYTES`] 或 [`DIFF_MAX_D`]，
/// `edits` 是覆盖整段不同中区的保守替换，调用方不得把它当作可细粒度归属的最短编辑脚本。
struct CharDiff {
    edits: Vec<(usize, usize, String)>,
    degraded: bool,
}

/// 字符级最短编辑脚本（Myers O((N+M)D)），**有界内存/有界步数**：
/// trace 总字节不超过 [`DIFF_TRACE_BUDGET_BYTES`]、D 不超过 [`DIFF_MAX_D`]；超限时返回整段替换
/// `(0, n, new)` 并把 `degraded` 置真（不分配无界 trace）。小输入与旧实现逐步一致（同 tie-break）。
/// 返回按旧文本位置升序排列、互不重叠的替换区间。
fn diff_chars(old: &[char], new: &[char]) -> CharDiff {
    let n = old.len();
    let m = new.len();
    if n == 0 && m == 0 {
        return CharDiff { edits: Vec::new(), degraded: false };
    }
    if n == 0 {
        return CharDiff { edits: vec![(0, 0, new.iter().collect())], degraded: false };
    }
    if m == 0 {
        return CharDiff { edits: vec![(0, n, String::new())], degraded: false };
    }
    let max = n + m;
    let row_len = 2 * max + 1;
    let row_bytes = row_len.saturating_mul(std::mem::size_of::<isize>());
    // 连一行 v 都超过预算：直接保守退化，绝不先分配再失败。
    if row_bytes > DIFF_TRACE_BUDGET_BYTES {
        return CharDiff { edits: vec![(0, n, new.iter().collect())], degraded: true };
    }
    let offset = max as isize;
    let mut v = vec![0isize; row_len];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut trace_bytes: usize = 0;
    let mut final_d: Option<usize> = None;
    'outer: for d in 0..=max {
        if d > DIFF_MAX_D || trace_bytes.saturating_add(row_bytes) > DIFF_TRACE_BUDGET_BYTES {
            // 限额取消：不记录更多 trace，退化为整段替换（仍能精确得到 new），并显式报告退化。
            return CharDiff { edits: vec![(0, n, new.iter().collect())], degraded: true };
        }
        trace.push(v.clone());
        trace_bytes += row_bytes;
        let di = d as isize;
        let mut k = -di;
        while k <= di {
            let ki = (k + offset) as usize;
            let mut x = if k == -di || (k != di && v[ki - 1] < v[ki + 1]) {
                v[ki + 1]
            } else {
                v[ki - 1] + 1
            };
            let mut y = x - k;
            while x < n as isize && y < m as isize && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            v[ki] = x;
            if x >= n as isize && y >= m as isize {
                final_d = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }
    let Some(final_d) = final_d else {
        return CharDiff { edits: vec![(0, n, new.iter().collect())], degraded: true };
    };
    // 回溯出编辑序列（反向），只记 Equal/Del/Ins 的类型。
    let mut ops_rev: Vec<Op> = Vec::new();
    let mut x = n as isize;
    let mut y = m as isize;
    for d in (0..=final_d).rev() {
        let vv = &trace[d];
        let di = d as isize;
        let k = x - y;
        let ki = (k + offset) as usize;
        let prev_k = if k == -di || (k != di && vv[ki - 1] < vv[ki + 1]) { k + 1 } else { k - 1 };
        let prev_x = vv[(prev_k + offset) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops_rev.push(Op::Equal);
        }
        if d > 0 {
            if x == prev_x {
                y -= 1;
                ops_rev.push(Op::Ins);
            } else {
                x -= 1;
                ops_rev.push(Op::Del);
            }
        }
    }
    ops_rev.reverse();
    // 把连续的非 Equal 归并成一个 Edit：(旧 char 起点, 旧 char 终点, 新 char 起点, 新 char 终点)。
    let mut raw: Vec<(usize, usize, usize, usize)> = Vec::new();
    let (mut oi, mut ni) = (0usize, 0usize);
    let mut cur: Option<(usize, usize, usize)> = None; // (old_start, new_start, new_end)
    for op in ops_rev {
        match op {
            Op::Equal => {
                if let Some((os, ns, ne)) = cur.take() {
                    raw.push((os, oi, ns, ne));
                }
                oi += 1;
                ni += 1;
            }
            Op::Del => {
                if cur.is_none() {
                    cur = Some((oi, ni, ni));
                }
                oi += 1;
            }
            Op::Ins => {
                if cur.is_none() {
                    cur = Some((oi, ni, ni));
                }
                ni += 1;
                if let Some(c) = cur.as_mut() {
                    c.2 = ni;
                }
            }
        }
    }
    if let Some((os, ns, ne)) = cur {
        raw.push((os, oi, ns, ne));
    }
    let edits = raw
        .into_iter()
        .map(|(os, oe, ns, ne)| (os, oe, new[ns..ne].iter().collect::<String>()))
        .collect();
    CharDiff { edits, degraded: false }
}

/// [`diff_edits_checked`] 的结果：`degraded=true` 时 `edits` 只是能精确重建 new 的保守整段替换，
/// 不能用来证明多来源之间的细粒度归属。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffOutcome {
    pub edits: Vec<Edit>,
    pub degraded: bool,
}

/// 旧/新拼接文本 → 带字节区间的编辑列表，并显式报告预算/步数耗尽后的退化。
///
/// 先裁掉公共前缀/后缀（按字节比较，只保留字符边界），只对中间真正不同的片段做有界 Myers：
/// - 在固定基线末尾/一处连续键入 k 个字：中段旧侧为空，O(k) 直接得到一条插入（不再 O(N·k)）；
/// - 大段全选替换/相距很远的多次修改超过预算：退化为一整段替换，内存有界、时间有界，`degraded=true`；
/// - 任意情况下编辑应用回 old 都精确等于 new（正确性不因限额而丢失）。
pub fn diff_edits_checked(old: &str, new: &str) -> DiffOutcome {
    if old == new {
        return DiffOutcome { edits: Vec::new(), degraded: false };
    }
    // 字节级公共前缀（回退到 char 边界）
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut pre = 0usize;
    let lim = ob.len().min(nb.len());
    while pre < lim && ob[pre] == nb[pre] {
        pre += 1;
    }
    while pre > 0 && (!old.is_char_boundary(pre) || !new.is_char_boundary(pre)) {
        pre -= 1;
    }
    // 字节级公共后缀（不与前缀重叠，回退到 char 边界）
    let mut suf = 0usize;
    let max_suf = (ob.len() - pre).min(nb.len() - pre);
    while suf < max_suf && ob[ob.len() - 1 - suf] == nb[nb.len() - 1 - suf] {
        suf += 1;
    }
    while suf > 0
        && (!old.is_char_boundary(old.len() - suf) || !new.is_char_boundary(new.len() - suf))
    {
        suf -= 1;
    }
    let old_mid = &old[pre..old.len() - suf];
    let new_mid = &new[pre..new.len() - suf];
    if old_mid.is_empty() && new_mid.is_empty() {
        return DiffOutcome { edits: Vec::new(), degraded: false };
    }
    let oc: Vec<char> = old_mid.chars().collect();
    let nc: Vec<char> = new_mid.chars().collect();
    let mut mid_offsets: Vec<usize> = old_mid.char_indices().map(|(i, _)| i).collect();
    mid_offsets.push(old_mid.len());
    let diff = diff_chars(&oc, &nc);
    let edits = diff
        .edits
        .into_iter()
        .map(|(os, oe, insert)| Edit {
            start: pre + mid_offsets[os],
            end: pre + mid_offsets[oe],
            insert,
        })
        .collect();
    DiffOutcome { edits, degraded: diff.degraded }
}

/// 兼容只需要编辑列表的调用方；需要判断预算退化时使用 [`diff_edits_checked`]。
pub fn diff_edits(old: &str, new: &str) -> Vec<Edit> {
    diff_edits_checked(old, new).edits
}

// ============================================================ 分摊：基线拼接 → 各来源新正文

/// 位置归哪个来源：只认落在真实来源区间 `[start, end]` 内的位置（含首尾边界——在来源开头/末尾
/// 紧贴处插入仍归该来源，保持既有合同）。合成分隔符内部（`prev.end < pos < next.start`）不属于任何来源。
fn source_owner(pos: usize, sources: &[StitchSource]) -> Option<usize> {
    for (i, s) in sources.iter().enumerate() {
        if pos >= s.start && pos <= s.end {
            return Some(i);
        }
    }
    None
}

/// 这条编辑是否只在动合成区（分隔符内部换行）而不属于任何来源：
/// - 纯插入：起点不属于任何来源（分隔符内部/界外）→ 合成区；
/// - 纯删除 / 替换：起点不在任何来源内 → 合成区；或者虽然起点恰在来源边界（如上一篇末尾、
///   下一篇开头），但删除范围与所有来源区间都没有重叠（例如删掉紧贴上一篇末尾的那枚合成换行）→ 合成区。
/// 合成区的修改不能映射到任意来源（审计 STITCH-M02：旧 fallback 会把插在分隔中间的字符归给后一篇末尾）。
fn edit_is_separator_only(e: &Edit, sources: &[StitchSource]) -> bool {
    if e.start == e.end {
        return source_owner(e.start, sources).is_none();
    }
    if source_owner(e.start, sources).is_none() {
        return true;
    }
    !sources.iter().any(|s| e.start < s.end && e.end > s.start)
}

/// 预算退化后的整段替换只有在旧区间完整落在某一个来源内时，才能确定归属；
/// 越过来源边界（触及合成分隔或其他来源）则不能证明插入文字属于谁。
fn edit_fits_one_source(e: &Edit, sources: &[StitchSource]) -> bool {
    sources.iter().any(|s| e.start >= s.start && e.end <= s.end)
}

/// 一次分摊的完整结果：各来源新正文 + 是否动了合成区区段 + 归属是否不可证。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StitchDistribution {
    /// 与 `meta.sources` 同序的新正文。归属不可证的编辑不写入任何来源，对应来源保持原文本。
    pub texts: Vec<String>,
    /// 编辑里出现了只动合成分隔符的改动（插在分隔内部 / 改/删分隔换行等）。
    /// 这些改动**不会**归给任何来源；保存入口据此拒绝整次保存并给出可见提示，保持来源与预览不变。
    pub separator_touched: bool,
    /// diff 触到 32 MiB/4096 步上限而退化为整段替换，且该替换不能完整落在单一来源内。
    /// 此时无法证明细粒度归属；保存入口必须在任何规范化、预检、写入前整批拒绝。
    pub attribution_uncertain: bool,
}

/// 同 [`distribute_text`]，但额外报告是否动了合成分隔符以及预算退化后的跨来源归属是否不可证。
pub fn plan_distribution(meta: &StitchMeta, current: &str) -> StitchDistribution {
    let diff = diff_edits_checked(&meta.baseline, current);
    let n = meta.sources.len();
    let mut ops: Vec<Vec<(usize, usize, String)>> = vec![Vec::new(); n];
    let mut separator_touched = false;
    let mut attribution_uncertain = false;
    for e in &diff.edits {
        if edit_is_separator_only(e, &meta.sources) {
            separator_touched = true;
            // 合成区不属于任何来源：整条编辑忽略，两篇来源都不写。
            continue;
        }
        if diff.degraded && !edit_fits_one_source(e, &meta.sources) {
            attribution_uncertain = true;
            // 退化后的整段替换越过了来源边界：不能证明文字属于哪一篇，不归给任何来源；
            // 保存入口看到 attribution_uncertain 会整批拒绝，预览正文仍由调用方保留。
            continue;
        }
        if e.start == e.end {
            // 纯插入：只落在真实来源区间内的起点才有主人；分隔符内部已在上面忽略。
            if e.insert.is_empty() {
                continue;
            }
            if let Some(i) = source_owner(e.start, &meta.sources) {
                let s = &meta.sources[i];
                let rel = e.start.saturating_sub(s.start).min(s.original.len());
                ops[i].push((rel, rel, e.insert.clone()));
            }
            continue;
        }
        // 删除 / 替换：起点必在某个真实来源内（否则 edit_is_separator_only 已拦）。
        let owner = if e.insert.is_empty() { None } else { source_owner(e.start, &meta.sources) };
        let mut owner_placed = false;
        for (i, s) in meta.sources.iter().enumerate() {
            let a = e.start.max(s.start);
            let b = e.end.min(s.end);
            if a < b {
                let at = a - s.start;
                let del_to = b - s.start;
                let ins = if owner == Some(i) {
                    owner_placed = true;
                    e.insert.clone()
                } else {
                    String::new()
                };
                ops[i].push((at, del_to, ins));
            }
        }
        // 替换起点在来源末尾边界（如上一篇末尾）但删除范围只覆盖后面的来源/分隔：插入文字归起点所属来源末尾。
        if let Some(i) = owner {
            if !owner_placed && !e.insert.is_empty() {
                let len = meta.sources[i].original.len();
                ops[i].push((len, len, e.insert.clone()));
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    for (i, s) in meta.sources.iter().enumerate() {
        if ops[i].is_empty() {
            out.push(s.original.clone());
            continue;
        }
        let mut list = std::mem::take(&mut ops[i]);
        list.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        let orig = &s.original;
        let mut result = String::with_capacity(orig.len());
        let mut cursor = 0usize;
        for (at, del_to, ins) in list {
            let at = at.min(orig.len());
            let del_to = del_to.min(orig.len()).max(at);
            if at < cursor {
                // 理论上不会发生（编辑区间互不重叠）；保守跳过重叠部分，绝不切坏 UTF-8。
                continue;
            }
            result.push_str(&orig[cursor..at]);
            result.push_str(&ins);
            cursor = del_to;
        }
        result.push_str(&orig[cursor..]);
        out.push(result);
    }
    StitchDistribution { texts: out, separator_touched, attribution_uncertain }
}

/// 把 `current` 相对 `meta.baseline` 的改动分摊回各来源，返回与 `meta.sources` 同序的新正文。
/// 未涉及改动的来源返回原快照（逐字节不变）。只动合成分隔符或预算退化后归属不可证的编辑不归任何来源；
/// 保存入口请用 [`plan_distribution`] 检查 `separator_touched` 与 `attribution_uncertain` 并拒绝保存。
pub fn distribute_text(meta: &StitchMeta, current: &str) -> Vec<String> {
    plan_distribution(meta, current).texts
}

/// 保存成功后：在保持当前可见文本不变的前提下，重新定位各来源在其间的位置（合成分隔可能被用户改过）。
/// 任一来来源为空或无法按序定位时返回 None，调用方退回规范拼接文本。
fn relocate_sources(current: &str, texts: &[String]) -> Option<Vec<(usize, usize)>> {
    if texts.iter().any(|t| t.is_empty()) {
        return None;
    }
    let mut out = Vec::with_capacity(texts.len());
    let mut pos = 0usize;
    for t in texts {
        if pos > current.len() || !current.is_char_boundary(pos) {
            return None;
        }
        let found = current[pos..].find(t.as_str())?;
        let start = pos + found;
        let end = start + t.len();
        out.push((start, end));
        pos = end;
    }
    Some(out)
}

/// 来源正文的换行策略：与 `Document::from_path` / `Document::save` 的 `detect_crlf` 完全同口径
/// （CRLF 数量严格过半才算 CRLF；无换行按 LF——scratch/新稿在 Document::save 里也是 eol_crlf=false）。
fn source_prefers_crlf(original: &str) -> bool {
    let crlf = original.matches("\r\n").count();
    let lf = original.matches('\n').count();
    crlf * 2 > lf
}

/// 保存前按该来源的换行策略规范化新正文（STITCH-M01）：磁盘解码永远是统一风格（全 CRLF 或全 LF），
/// 若 `original`/baseline 里存的是未规范化的混合文本（CRLF 来源里按 Enter 插入了裸 LF），
/// 首次保存后第二次保存就会把「磁盘规范化了」误判成外部冲突。写回、内存基线、已打开标签统一用这一份。
fn normalize_source_text(original: &str, text: &str) -> String {
    let style = if source_prefers_crlf(original) {
        orditex_store::NewlineStyle::Crlf
    } else {
        orditex_store::NewlineStyle::Lf
    };
    orditex_store::newline::apply_if_needed(text, style)
}

// ============================================================ OrditexApp：多选 / 刷新 / 离开提示 / 保存

impl OrditexApp {
    pub fn stitch_index(&self) -> Option<usize> {
        self.docs.iter().position(|d| d.stitch.is_some())
    }

    pub fn stitch_dirty(&self) -> bool {
        self.stitch_index().map(|i| self.docs[i].dirty).unwrap_or(false)
    }

    /// 每帧随界面语言同步拼接预览标签标题（「拼接预览（N 篇）」/「Stitched preview (N)」）。
    pub fn stitch_sync_title(&mut self) {
        let zh = self.lang == crate::i18n::Lang::Zh;
        for d in self.docs.iter_mut() {
            if let Some(m) = d.stitch.as_ref() {
                let t = stitch_title(m.count(), zh);
                if d.title != t {
                    d.title = t;
                }
            }
        }
    }

    fn stitch_warn(&mut self, msg: String) {
        self.sidebar.stitch_notice = Some(msg.clone());
        self.last_error = Some(msg);
    }

    /// 取一篇来源的当前可编辑正文快照（只读、未锁、未脏、未分片）。顺序：若已在标签里打开就用内存；
    /// 否则临时按正常打开路径读盘（含编码/换行识别），读完即释放。
    fn stitch_snapshot(&self, rel: &str) -> Result<(PathBuf, String, String), String> {
        let zh = self.lang == crate::i18n::Lang::Zh;
        let Some(project) = self.project.as_ref() else {
            return Err(if zh { "拼接预览只能在工程里使用".into() } else { "Stitched preview only works inside a project".into() });
        };
        let abs = project.root().join(rel);
        let Some(row) = self.sidebar.rows.iter().find(|r| r.key == rel).cloned() else {
            return Err(if zh { format!("侧栏里找不到这一行：{rel}") } else { format!("Row not found in the sidebar: {rel}") });
        };
        let title = row.title.clone();
        let refuse = |what: &str| -> String {
            if zh {
                format!("「{title}」不能加入拼接预览：{what}")
            } else {
                format!("{title} can't be stitched: {what}")
            }
        };
        if row.kind != RowKind::Doc || row.locked || row.archived {
            return Err(refuse(if zh { "只支持工程 Binder 里普通、未锁定的文本稿" } else { "only ordinary, unlocked Binder documents" }));
        }
        let md = match std::fs::metadata(&abs) {
            Ok(m) if m.is_file() => m,
            _ => return Err(refuse(if zh { "文件不在磁盘上" } else { "file is missing on disk" })),
        };
        if md.len() > orditex_core::CHUNK_THRESHOLD {
            return Err(refuse(if zh { "文件过大，暂不支持拼接" } else { "file is too large to stitch" }));
        }
        if let Some(d) = self.docs.iter().find(|d| d.stitch.is_none() && d.path.as_deref() == Some(abs.as_path())) {
            if d.locked || d.readonly {
                return Err(refuse(if zh { "文档是只读或已锁定" } else { "document is read-only or locked" }));
            }
            if d.dirty {
                return Err(refuse(if zh { "它有未保存的修改，请先保存该文档" } else { "it has unsaved changes; save it first" }));
            }
            if d.buffer.is_chunked() {
                return Err(refuse(if zh { "分片大文件暂不支持拼接" } else { "chunked large files can't be stitched" }));
            }
            let text = { let d = d; d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
            return Ok((abs, title, text));
        }
        match Document::from_path(abs.clone()) {
            Some(d) => {
                if d.locked || d.readonly || d.io.lock_err.is_some() {
                    return Err(refuse(if zh { "文档是只读、已锁定或被其它程序占用" } else { "document is read-only, locked, or in use" }));
                }
                if d.buffer.is_chunked() {
                    return Err(refuse(if zh { "分片大文件暂不支持拼接" } else { "chunked large files can't be stitched" }));
                }
                let text = { let d = &d; d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
                Ok((abs, title, text))
            }
            None => Err(refuse(if zh { "无法以文本方式读取" } else { "could not be read as text" })),
        }
    }

    /// 按有效选择（隐式当前稿 + 显式追加）重建/刷新预览。只应在预览不脏（或不存在）时调用。
    fn stitch_refresh(&mut self) -> Result<(), String> {
        let selected = self.stitch_effective_selection();
        if selected.len() < STITCH_MIN_DOCS {
            return Err("need at least two documents".into());
        }
        let mut snaps = Vec::new();
        for rel in &selected {
            snaps.push(self.stitch_snapshot(rel)?);
        }
        let mut baseline = String::new();
        let mut sources = Vec::new();
        for (i, (rel, (abs, title, text))) in selected.iter().zip(snaps.into_iter()).enumerate() {
            if i > 0 {
                let prev = sources.last().map(|s: &StitchSource| s.original.as_str()).unwrap_or("");
                baseline.push_str(stitch_sep_for(prev));
            }
            let start = baseline.len();
            baseline.push_str(&text);
            let end = baseline.len();
            sources.push(StitchSource { rel: rel.clone(), abs, title, original: text, start, end });
        }
        let n = sources.len();
        let title = stitch_title(n, self.lang == crate::i18n::Lang::Zh);
        let hash = orditex_store::fnv1a64(baseline.as_bytes());
        let live_ranges: Vec<(usize, usize)> = sources.iter().map(|s| (s.start, s.end)).collect();
        let mut meta = StitchMeta { sources, baseline: baseline.clone(), live_ranges, live_version: 0 };
        if let Some(idx) = self.stitch_index() {
            let d = &mut self.docs[idx];
            d.title = title;
            d.buffer = DocBuffer::from_text(baseline);
            meta.live_version = d.buffer.version();
            d.dirty = false;
            d.disk_hash = hash;
            d.cursor = d.cursor.min(d.buffer.len_bytes());
            d.anchor = None;
            d.scroll = 0.0;
            d.undo = UndoStack::default();
            d.spell_hits.clear();
            d.save_error = None;
            d.conflict = false;
            d.write_conflict = false;
            d.stitch = Some(meta);
            self.active = idx;
        } else {
            let mut d = Document::untitled(self.lang);
            d.title = title;
            d.show_welcome = false;
            d.buffer = DocBuffer::from_text(baseline);
            meta.live_version = d.buffer.version();
            d.dirty = false;
            d.disk_hash = hash;
            d.cursor = 0;
            d.anchor = None;
            d.scroll = 0.0;
            d.undo = UndoStack::default();
            d.stitch = Some(meta);
            self.docs.push(d);
            self.active = self.docs.len() - 1;
        }
        Ok(())
    }

    /// 清空整个选择状态（显式追加、隐式基础、基础被排除标记）。离开预览上下文/重置时调用。
    pub(crate) fn stitch_clear_choice_state(&mut self) {
        self.sidebar.stitch_selected.clear();
        self.sidebar.stitch_base = None;
        self.sidebar.stitch_base_excluded = false;
    }

    /// R2 自动基础：若当前 active 是**工程 Binder 里的普通、未锁、非归档、未缺失**文档，返回其相对路径。
    /// active 是拼接预览自身 / 欢迎稿 / 无路径草稿 / 文件模式 / 非普通行时返回 None（维持纯显式 Ctrl 多选）。
    pub fn stitch_active_project_doc_key(&self) -> Option<String> {
        if !(self.sidebar.mode() == Mode::Binder && self.project.is_some()) {
            return None;
        }
        let d = self.docs.get(self.active)?;
        if d.stitch.is_some() || d.show_welcome || d.path.is_none() {
            return None;
        }
        let root = self.project.as_ref()?.root();
        let rel = d.path.as_ref()?.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
        let row = self.sidebar.rows.iter().find(|r| r.key == rel)?;
        if row.kind != RowKind::Doc || row.locked || row.archived {
            return None;
        }
        Some(rel)
    }

    /// 只改状态：把隐式基础与当前普通工程稿对齐。当前 active 仍是普通稿且换了人 → 新当前稿作为基础（旧基础若只是隐式则退出）；
    /// 同一个当前稿则保留「已被 Ctrl 排除」标记，绝不自动加回；active 是预览/非普通稿时保持既有基础。
    fn stitch_sync_base_with_active(&mut self) {
        if let Some(k) = self.stitch_active_project_doc_key() {
            if self.sidebar.stitch_base.as_deref() != Some(k.as_str()) {
                self.sidebar.stitch_base = Some(k);
                self.sidebar.stitch_base_excluded = false;
            }
        }
    }

    /// R3 唯一有效选择口径（Ctrl 处理 / 生成刷新 / 顺序尾标 / 测试共用）：**点击顺序，不按 Binder 重排**。
    /// = 隐式基础第 1 篇（若未排除）+ 显式 Ctrl 追加序列（`stitch_selected` 本身保持每次新增 push 到末尾的点击顺序）。
    /// - 正常自动基础：基础在最前，显式追加按 Ctrl 点击先后排在其后。
    /// - 先排除基础再重新 Ctrl 加入：`base_excluded` 保持 true，它作为显式项按那次点击时刻排在末尾。
    /// - 取消中间某篇：仅从显式序列 retain 移除，其余相对点击顺序不变；重新加回 push 到末尾。
    /// - active 是预览/非普通稿时沿用上次捕获的基础与排除状态；只有 1 篇时不会生成预览。
    pub fn stitch_effective_selection(&self) -> Vec<String> {
        // 隐式基础：active 还是普通工程稿时以它为准（同一篇才沿用排除标记；换到别篇则是新基础、不继承旧排除）；
        // active 是拼接预览/非普通稿时沿用上次捕获的基础与排除状态。这与 Ctrl 处理前的 sync 规则一致。
        let active_key = self.stitch_active_project_doc_key();
        let (base, suppressed) = match active_key {
            Some(k) if self.sidebar.stitch_base.as_deref() == Some(k.as_str()) => (Some(k), self.sidebar.stitch_base_excluded),
            Some(k) => (Some(k), false),
            None => (self.sidebar.stitch_base.clone(), self.sidebar.stitch_base_excluded),
        };
        let mut keys: Vec<String> = Vec::with_capacity(self.sidebar.stitch_selected.len() + 1);
        if let Some(base) = base {
            if !suppressed {
                keys.push(base);
            }
        }
        for k in &self.sidebar.stitch_selected {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        keys
    }

    /// R3 只读查询：某侧栏行当前应显示的顺序数字（1-based），未纳入或尚未进入拼接状态时 None。
    /// 「进入拼接」= 已生成预览，或用户已做过 Ctrl 选择/排除（有显式项或基础排除标记）；
    /// 只有普通 active 当前稿、从未 Ctrl 触发时不显示数字尾标。预览/保存/取消重排期间只要状态还在就返回当前位置。
    pub fn stitch_badge_for(&self, key: &str) -> Option<usize> {
        let engaged = self.stitch_index().is_some()
            || !self.sidebar.stitch_selected.is_empty()
            || self.sidebar.stitch_base_excluded;
        if !engaged {
            return None;
        }
        self.stitch_effective_selection().iter().position(|k| k == key).map(|i| i + 1)
    }

    /// 当前处于拼接流程时把包含隐式基础在内的完整状态存档，失败时原样恢复（不留下半次 toggle）。
    fn stitch_choice_snapshot(&self) -> (Vec<String>, Option<String>, bool) {
        (self.sidebar.stitch_selected.clone(), self.sidebar.stitch_base.clone(), self.sidebar.stitch_base_excluded)
    }
    fn stitch_restore_choice(&mut self, snap: (Vec<String>, Option<String>, bool)) {
        self.sidebar.stitch_selected = snap.0;
        self.sidebar.stitch_base = snap.1;
        self.sidebar.stitch_base_excluded = snap.2;
    }
    /// 侧栏 Binder 行被 Ctrl+左键点击：对**有效选择** toggle。
    /// - 当前 active 是普通工程稿时自动作为隐式基础第一篇（用户不必再 Ctrl 它一次）；只 Ctrl 另一篇即可拼成两篇。
    /// - Ctrl 点已纳入的当前基础：仅排除它（记 `stitch_base_excluded`），不加入显式；之后不会自动加回，除非用户再次 Ctrl 加入。
    /// - Ctrl 点显式追加篇：从显式集合移除；若它恰是当前基础也同时标记排除，确保「再点一次就移除」。
    /// - 有效选择 ≥2 创建/更新预览；<2 撤预览但保留状态（隐式基础可仍是单篇候选，不给预览）。
    /// 预览有未保存编辑时拒绝改选并给可见提示（不静默覆盖）。不打开、不重命名、不改 activity。
    pub fn stitch_ctrl_click_row(&mut self, row: &Row) {
        if !(self.sidebar.mode() == Mode::Binder && self.project.is_some()) {
            return;
        }
        let zh = self.lang == crate::i18n::Lang::Zh;
        if self.stitch_dirty() {
            self.stitch_warn(if zh {
                "拼接预览有未保存修改：请先保存（Ctrl+S），或关闭预览后再改选。".into()
            } else {
                "The stitched preview has unsaved changes. Save (Ctrl+S) or close the preview before changing the selection.".into()
            });
            return;
        }
        let prev = self.stitch_choice_snapshot();
        // 自动纳入当前普通工程稿（若 active 已是预览/非普通稿则不改既有基础）。
        self.stitch_sync_base_with_active();
        let effective = self.stitch_effective_selection();
        let included = effective.iter().any(|k| k == &row.key);
        if included {
            let was_explicit = self.sidebar.stitch_selected.iter().any(|k| k == &row.key);
            if was_explicit {
                self.sidebar.stitch_selected.retain(|k| k != &row.key);
            }
            if self.sidebar.stitch_base.as_deref() == Some(row.key.as_str()) {
                // 不管它之前只是隐式，还是既显式又重新加入过：一次 Ctrl 点已纳入项就排除它。
                self.sidebar.stitch_base_excluded = true;
            }        } else {
            if let Err(msg) = self.stitch_snapshot(&row.key) {
                self.stitch_restore_choice(prev);
                self.stitch_warn(msg);
                return;
            }
            if !self.sidebar.stitch_selected.iter().any(|k| k == &row.key) {
                self.sidebar.stitch_selected.push(row.key.clone());
            }
            // 若用户重新 Ctrl 加入被排除的基础：它现在是显式追加项（显示多选 accent），
            // 但 base_excluded 保持为真——以后再 Ctrl 移除它不会又自动变回隐式基础。
        }
        // R3：显式追加序列就是 Ctrl 点击先后（新增 push 到末尾、取消 retain 保序、重新加入再 push 到末尾）；绝不按 Binder 重排。
        if self.stitch_effective_selection().len() >= STITCH_MIN_DOCS {
            if let Err(msg) = self.stitch_refresh() {
                self.stitch_restore_choice(prev);
                self.stitch_warn(msg);
                return;
            }
            self.sidebar.stitch_notice = None;
        } else {
            // 有效选择只剩 0/1 篇：关闭预览（若有）但保留显式/基础状态（单个候选不高亮成多选）。
            self.stitch_remove_doc();
            // 若刚移除的是预览且当前基础对应标签还开着，回到它，让「当前标签」语义连续。
            if let Some(base) = self.sidebar.stitch_base.clone() {
                if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
                    let abs = root.join(&base);
                    if let Some(i) = self.docs.iter().position(|d| d.stitch.is_none() && d.path.as_deref() == Some(abs.as_path())) {
                        self.active = i;
                        self.sidebar.selected = Some(base);
                    }
                }
            }
            self.sidebar.stitch_notice = None;
        }
    }

    /// R2 编辑后实时映射：缓冲 version 变了才用同一套分摊把各来源在**当前可见缓冲**里的区间重新定位，
    /// 只更新 `live_ranges`（给分界装饰）；`sources.start/end` 仍是基线坐标，供保存 diff 使用，互不混淆。
    /// 来源为空/定位不到时清空 live_ranges（装饰安全跳过），下个版本再试；绝不影响保存。
    pub fn stitch_sync_live_ranges(&mut self) {
        let Some(idx) = self.stitch_index() else { return };
        let version = self.docs[idx].buffer.version();
        let stale = self.docs[idx].stitch.as_ref().map(|m| m.live_version != version).unwrap_or(false);
        if !stale {
            return;
        }
        let (meta, current) = {
            let d = &self.docs[idx];
            (d.stitch.clone().expect("stitch meta"), d.buffer.slice(0..d.buffer.len_bytes()).to_string())
        };
        let plan = plan_distribution(&meta, &current);
        // 只读装饰范围：按分摊后的来源正文在当前可见文本里定位；分隔符被删/改时对应区间自然收缩/跳过，
        // 其余来源仍能定位（保存入口对 separator_touched 另行拒绝，绝不静默挪字）。
        let located = relocate_sources(&current, &plan.texts);
        let d = &mut self.docs[idx];
        if let Some(m) = d.stitch.as_mut() {
            m.live_version = version;
            match located {
                Some(ranges) if ranges.len() == m.sources.len() => m.live_ranges = ranges,
                _ => m.live_ranges.clear(),
            }
        }
    }
    /// 只摘掉预览文档本身（不碰选择集合）。预览此时必不脏。
    pub(crate) fn stitch_remove_doc(&mut self) {
        let Some(idx) = self.stitch_index() else { return };
        self.clear_ime();
        self.docs.remove(idx);
        if self.active > idx {
            self.active -= 1;
        } else if self.active == idx {
            self.active = self.active.min(self.docs.len().saturating_sub(1));
        }
        if self.docs.is_empty() {
            self.docs.push(Document::untitled(self.lang));
            self.active = 0;
        }
    }

    /// 非交互地清掉多选与预览文档（仅用于预览不脏的场景，如切换工程前）。
    pub fn stitch_reset_soft(&mut self) {
        if self.stitch_index().is_some() && !self.stitch_dirty() {
            self.stitch_remove_doc();
        }
        self.stitch_clear_choice_state();
        self.sidebar.stitch_notice = None;
    }

    /// 离开预览前的闸门：没有预览/预览不脏 → 直接关闭预览、清多选并返回 true（调用方继续原动作）；
    /// 预览脏 → 记下待办并弹专用保存提示，返回 false（调用方不得继续，取消则留在预览）。
    pub fn stitch_try_leave(&mut self, pending: StitchPending) -> bool {
        match self.stitch_index() {
            None => {
                self.stitch_clear_choice_state();
                true
            }
            Some(idx) => {
                if self.docs[idx].dirty {
                    self.stitch_pending = Some(pending);
                    self.close_confirm = Some(CloseIntent::StitchLeave);
                    self.stitch_confirm_hits = StitchConfirmHits::default();
                    false
                } else {
                    self.stitch_remove_doc();
                    self.stitch_clear_choice_state();
                    true
                }
            }
        }
    }

    /// 侧栏空白左键：有预览先走离开闸门；没有预览就只清多选高亮。
    pub fn stitch_on_blank_click(&mut self) {
        let _ = self.stitch_try_leave(StitchPending::Dismiss);
    }

    /// 取消离开（Esc/×/取消按钮）：清提示，预览、编辑、选择集合全部原样。
    pub fn stitch_prompt_cancel(&mut self) {
        self.close_confirm = None;
        self.stitch_pending = None;
        self.stitch_confirm_hits = StitchConfirmHits::default();
    }

    /// 提示里选「不保存」：只丢弃合成预览缓冲里的编辑；来源文档的磁盘与内存一概不动。
    pub fn stitch_prompt_discard(&mut self, ctx: &egui::Context) {
        let pending = self.stitch_pending.take().unwrap_or(StitchPending::Dismiss);
        self.close_confirm = None;
        self.stitch_confirm_hits = StitchConfirmHits::default();
        self.stitch_remove_doc();
        self.stitch_clear_choice_state();
        self.stitch_finish_pending(pending, ctx);
    }

    /// 提示里选「保存」：先写回来源文档；只有成功才关闭预览并继续离开动作，失败则留在预览且可见报错。
    pub fn stitch_prompt_save(&mut self, ctx: &egui::Context) {
        let pending = self.stitch_pending.clone().unwrap_or(StitchPending::Dismiss);
        if !self.stitch_save_to_sources() {
            // 保存失败：保留预览和编辑（dirty 仍在），给出行内/提示可见错误。
            self.close_confirm = None;
            self.stitch_pending = None;
            self.stitch_confirm_hits = StitchConfirmHits::default();
            if self.last_error.is_none() {
                let zh = self.lang == crate::i18n::Lang::Zh;
                self.stitch_warn(if zh { "保存拼接预览失败，仍停留在预览；请检查来源文档后重试。".into() } else { "Saving the stitched preview failed; staying in the preview. Check the source documents and retry.".into() });
            }
            return;
        }
        self.close_confirm = None;
        self.stitch_pending = None;
        self.stitch_confirm_hits = StitchConfirmHits::default();
        self.stitch_remove_doc();
        self.stitch_clear_choice_state();
        self.stitch_finish_pending(pending, ctx);
    }

    fn stitch_finish_pending(&mut self, pending: StitchPending, ctx: &egui::Context) {
        match pending {
            StitchPending::Dismiss => {}
            StitchPending::OpenRow(k) => {
                if self.sidebar.rows.iter().any(|r| r.key == k) {
                    self.sidebar.selected = Some(k.clone());
                    crate::sidebar::view::open_row(self, &k);
                }
            }
            StitchPending::ToggleFolder(k) => {
                if self.sidebar.rows.iter().any(|r| r.key == k) {
                    self.sidebar.toggle(&k);
                }
            }
            StitchPending::SetMode(m) => {
                self.sidebar.mode = Some(m);
                self.sidebar.invalidate();
            }
            StitchPending::CloseDocs(serials) => {
                let victims: Vec<usize> = serials
                    .iter()
                    .filter_map(|s| self.docs.iter().position(|d| d.serial == *s))
                    .collect();
                if !victims.is_empty() {
                    self.close_tab_indices(&victims);
                }
            }
            StitchPending::Quit => {
                let dirty: Vec<usize> = self
                    .docs
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.dirty && !d.readonly)
                    .map(|(i, _)| i)
                    .collect();
                if dirty.is_empty() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.close_victims = dirty;
                    self.close_confirm = Some(CloseIntent::Quit);
                    self.pending_intent = None;
                    self.awaiting_save = None;
                }
            }
        }
    }
}

impl OrditexApp {
    /// 拼接预览的通用持久化闸门：所有「把当前 Document 写盘/另存/拆窗」的入口在动手前应先问它。
    ///
    /// 返回 `true` 表示当前文档是拼接预览、**绝不能走普通保存/另存/保存为项目/拆窗另存**：
    /// 这里会给出可见提示且不写任何文件。调用方随后应 `return`。
    /// 接线建议（app.rs 只读，本任务不碰）：`save_as` / `save_as_to` / `save_into_project` /
    /// `detach_tab_ex` 入口第一行 `if self.stitch_refuse_foreign_save("另存为") { return ...; }`。
    pub fn stitch_refuse_foreign_save(&mut self, what: &str) -> bool {
        let Some(idx) = self.stitch_index() else { return false };
        let _ = idx;
        let zh = self.lang == crate::i18n::Lang::Zh;
        let msg = if zh {
            format!(
                "「{what}」不能用于拼接预览：预览是多篇来源的合成缓冲，请用 Ctrl+S 写回各来源（或先关闭预览）。没有写入任何文件。"
            )
        } else {
            format!(
                "\"{what}\" is not available for a stitched preview: it is a composite of several sources. Use Ctrl+S to write back to the sources (or close the preview first). Nothing was written."
            )
        };
        self.stitch_warn(msg);
        // 额外清掉可能被普通入口设上的「看起来保存成功」痕迹：预览必须保持无路径、仍脏。
        if let Some(d) = self.docs.get_mut(idx) {
            if d.stitch.is_some() {
                d.path = None;
                d.save_error = None;
            }
        }
        true
    }

    /// Ctrl+S 在拼接预览上：把编辑分摊回来源文档并写盘。
    ///
    /// 顺序（STITCH-M01/M02/M04/M06）：
    /// 1. 合成区分隔符被改动（`plan_distribution.separator_touched`）→ 拒绝整次保存、可见提示、预览仍脏；
    /// 2. 按来源换行策略规范化**有改动**的新正文（未改来源保持原字节原封不动）；
    /// 3. **全量预检**所有 changed 来源（无任何写入）：当前工程 manifest/侧栏锁定与归档、路径归属、
    ///    打开标签的只读/锁/其它未保存修改/快照一致性、磁盘原始字节仍等于快照、编码可表示且非空保护；
    /// 4. 逐个写盘（沿用 DocIo::save / Document::save：编码、BOM、WAL、原子替换）；任一失败逆序回滚已写来源，
    ///    回滚失败不吞掉——明确列出未恢复文件，绝不再假称「已全部回滚」；
    /// 5. 全部成功：同步仍打开的来源标签（用规范化后的同一份文本）、更新 `original`/baseline/ranges 并清脏。
    ///
    /// 只写有实际变化的来源；其它来源磁盘/内存/脏标志一概不动。
    pub fn stitch_save_to_sources(&mut self) -> bool {
        let Some(idx) = self.stitch_index() else { return false };
        let zh = self.lang == crate::i18n::Lang::Zh;
        if !self.docs[idx].dirty {
            return true;
        }
        let (meta, current) = {
            let d = &self.docs[idx];
            (d.stitch.clone().expect("stitch meta"), d.buffer.slice(0..d.buffer.len_bytes()).to_string())
        };
        let plan = plan_distribution(&meta, &current);
        if plan.attribution_uncertain {
            // P0-01：预算/步数耗尽后退化为跨来源整段替换，无法证明各段文字应写回哪一篇；
            // 在任何规范化、预检、写入前整批拒绝，保留预览正文、撤销栈与脏态。
            self.stitch_warn(if zh {
                "保存拼接预览失败：这次修改范围过大，无法确认各段文字应写回哪一篇文章；没有写入任何来源，预览仍是未保存状态。请分批修改（每次只改一篇或较小范围）后再保存，或选择「不保存」丢弃本次编辑。".into()
            } else {
                "Could not save stitched preview: this change is too broad to tell which text belongs to which source. Nothing was written and the preview remains unsaved. Edit one document or a smaller range at a time, then save again, or discard this edit.".into()
            });
            return false;
        }
        if plan.separator_touched {
            // STITCH-M02：合成分隔符内部换行被改/删/插——不归任何来源；拒绝保存，保持合成与来源不变并明说。
            self.stitch_warn(if zh {
                "保存拼接预览失败：分界处的合成换行被改动了。分隔换行不属于任何来源，不能写回；没有写入任何来源，预览仍是未保存状态。请撤销对分隔符的修改（Ctrl+Z）后再保存，或选择「不保存」丢弃本次编辑。".into()
            } else {
                "Could not save stitched preview: the synthetic separator newlines were modified. They belong to no source and cannot be written back; nothing was written and the preview remains unsaved. Undo the separator change (Ctrl+Z) and save again, or discard this edit.".into()
            });
            return false;
        }
        let raw_texts = plan.texts;
        let n = meta.sources.len();
        // 只对真正改动的来源按换行策略规范化；未改来源保持原样（字节逐字节不动，M01）。
        let mut new_texts = raw_texts.clone();
        for i in 0..n {
            if raw_texts[i] != meta.sources[i].original {
                new_texts[i] = normalize_source_text(&meta.sources[i].original, &raw_texts[i]);
            }
        }
        let changed: Vec<usize> = (0..n).filter(|&i| new_texts[i] != meta.sources[i].original).collect();

        enum Target {
            Open(usize),
            Temp(Box<Document>),
        }
        struct Planned {
            i: usize,
            abs: PathBuf,
            orig_bytes: Vec<u8>,
            new_text: String,
            #[allow(dead_code)]
            new_bytes: Vec<u8>,
            style: orditex_store::NewlineStyle,
            target: Target,
        }
        let mut fail_preflight: Option<String> = None;
        let mut plans: Vec<Planned> = Vec::new();
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        for &i in &changed {
            let src = &meta.sources[i];
            let new_text = &new_texts[i];
            let fail = |msg: String| -> Option<String> { Some(msg) };
            let mut problem: Option<String> = None;
            // ---- 预检 A：当前工程 manifest / 侧栏（动态锁、归档、路径归属）----
            let Some(root) = root.as_ref() else {
                fail_preflight = Some(if zh { "保存拼接预览失败：工程已关闭；没有写入任何来源。".into() } else { "Could not save stitched preview: the project is closed; nothing was written.".into() });
                break;
            };
            let expected_abs = src.rel.split('/').fold(root.clone(), |p, seg| p.join(seg));
            if expected_abs != src.abs || !src.abs.starts_with(root) {
                fail_preflight = Some(if zh {
                    format!("保存拼接预览失败：来源「{}」的路径已不在当前工程根内；没有写入任何来源。", src.title)
                } else {
                    format!("Could not save stitched preview: {} is no longer under the current project root; nothing was written.", src.title)
                });
                break;
            }
            if let Some(project) = self.project.as_ref() {
                let node_locked = project.is_locked(&src.rel)
                    || project.node(&src.rel).map(|nd| nd.meta.locked || nd.meta.archived).unwrap_or(false);
                if node_locked {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」现在已锁定或已归档；没有写入任何来源。请先解锁/还原它，或撤销这次编辑。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is now locked or archived; nothing was written. Unlock/restore it first or discard this edit.", src.title)
                    });
                    break;
                }
            }
            if let Some(row) = self.sidebar.rows.iter().find(|r| r.key == src.rel) {
                if row.locked || row.archived || row.kind != RowKind::Doc {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」现在已锁定、已归档或不再是普通文本稿；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is now locked, archived, or not a plain document; nothing was written.", src.title)
                    });
                    break;
                }
            }
            // ---- 预检 B：磁盘原始字节仍等于快照（外部改动在第一次写之前就发现）----
            let orig_bytes = match std::fs::read(&src.abs) {
                Ok(b) => b,
                Err(e) => {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：读不到来源「{}」的原始文件（{e}）；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: cannot read the original of {} ({e}); nothing was written.", src.title)
                    });
                    break;
                }
            };
            let disk_text = orditex_store::encoding::decode(&orig_bytes).text;
            if disk_text != src.original {
                fail_preflight = Some(if zh {
                    format!("保存拼接预览失败：「{}」在该预览打开后被改过，内容与快照不一致；没有写入任何来源。请先关闭预览再重新选择。", src.title)
                } else {
                    format!("Could not save stitched preview: {} changed after this preview was built; nothing was written. Close and rebuild the preview first.", src.title)
                });
                break;
            }
            let style = if source_prefers_crlf(&src.original) {
                orditex_store::NewlineStyle::Crlf
            } else {
                orditex_store::NewlineStyle::Lf
            };
            // ---- 预检 C：打开标签 / 临时 Document 的只读、锁、脏、快照、编码 ---
            let open_idx = self.docs.iter().enumerate().position(|(j, d)| {
                j != idx && d.stitch.is_none() && d.path.as_deref() == Some(src.abs.as_path())
            });
            if let Some(oi) = open_idx {
                let d = &self.docs[oi];
                if d.locked || d.readonly || d.io.lock_err.is_some() {
                    problem = fail(if zh {
                        format!("保存拼接预览失败：「{}」现在是只读或已锁定；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is read-only or locked; nothing was written.", src.title)
                    });
                } else if d.dirty {
                    problem = fail(if zh {
                        format!("保存拼接预览失败：「{}」在标签里有其它未保存修改，请先保存或撤销它，再重试。没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} has other unsaved changes in its tab. Save or undo them, then retry. Nothing was written.", src.title)
                    });
                } else {
                    let cur = d.buffer.slice(0..d.buffer.len_bytes()).to_string();
                    if cur != src.original {
                        problem = fail(if zh {
                            format!("保存拼接预览失败：「{}」在预览打开后被改过，内容与快照不一致；没有写入任何来源。请先关闭预览再重新选择。", src.title)
                        } else {
                            format!("Could not save stitched preview: {} changed after this preview was built; nothing was written. Close and rebuild the preview first.", src.title)
                        });
                    } else if d.io.encoding_err.is_some()
                        || d.io.encoding == orditex_store::TextEncoding::Unknown
                        || d.io.had_errors
                    {
                        problem = fail(if zh {
                            format!("保存拼接预览失败：「{}」的原始编码未知或有损，不能安全写回；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: the original encoding of {} is unknown/lossy; nothing was written.", src.title)
                        });
                    }
                }
                if let Some(msg) = problem {
                    fail_preflight = Some(msg);
                    break;
                }
                // 编码预检：在第一次写盘前确认新正文可按原编码+BOM 表示（GBK 不可表示字符等）。
                let encoded = match orditex_store::encoding::encode(new_text, d.io.encoding, d.io.had_bom) {
                    Ok(b) => b,
                    Err(e) => {
                        fail_preflight = Some(if zh {
                            format!("保存拼接预览失败：「{}」的新内容无法用原编码写回（{e}）；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: the new content of {} cannot be encoded in its original encoding ({e}); nothing was written.", src.title)
                        });
                        break;
                    }
                };
                if !orig_bytes.is_empty() && encoded.is_empty() {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」写回结果为空，已阻止覆盖非空来源；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: writing {} would replace a non-empty file with empty content; nothing was written.", src.title)
                    });
                    break;
                }
                plans.push(Planned { i, abs: src.abs.clone(), orig_bytes, new_text: new_text.clone(), new_bytes: encoded, style, target: Target::Open(oi) });
            } else {
                let mut tmp = match Document::from_path(src.abs.clone()) {
                    Some(d) => d,
                    None => {
                        fail_preflight = Some(if zh {
                            format!("保存拼接预览失败：无法打开来源「{}」写回；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: cannot reopen {} for writing; nothing was written.", src.title)
                        });
                        break;
                    }
                };
                let cur = tmp.buffer.slice(0..tmp.buffer.len_bytes()).to_string();
                if tmp.locked || tmp.readonly || tmp.io.lock_err.is_some() || tmp.io.encoding_err.is_some() {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」现在是只读、已锁定或被其它程序占用；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is now read-only, locked, or in use; nothing was written.", src.title)
                    });
                    break;
                }
                if cur != src.original || tmp.buffer.is_chunked() {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」现在被占用、只读或内容已变化，与快照不一致；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is now locked, read-only, or changed since the snapshot; nothing was written.", src.title)
                    });
                    break;
                }
                if tmp.io.encoding == orditex_store::TextEncoding::Unknown || tmp.io.had_errors {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」的原始编码未知或有损，不能安全写回；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: the original encoding of {} is unknown/lossy; nothing was written.", src.title)
                    });
                    break;
                }
                let encoded = match orditex_store::encoding::encode(new_text, tmp.io.encoding, tmp.io.had_bom) {
                    Ok(b) => b,
                    Err(e) => {
                        fail_preflight = Some(if zh {
                            format!("保存拼接预览失败：「{}」的新内容无法用原编码写回（{e}）；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: the new content of {} cannot be encoded in its original encoding ({e}); nothing was written.", src.title)
                        });
                        break;
                    }
                };
                if !orig_bytes.is_empty() && encoded.is_empty() {
                    fail_preflight = Some(if zh {
                        format!("保存拼接预览失败：「{}」写回结果为空，已阻止覆盖非空来源；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: writing {} would replace a non-empty file with empty content; nothing was written.", src.title)
                    });
                    break;
                }
                tmp.eol_crlf = style == orditex_store::NewlineStyle::Crlf;
                plans.push(Planned { i, abs: src.abs.clone(), orig_bytes, new_text: new_text.clone(), new_bytes: encoded, style, target: Target::Temp(Box::new(tmp)) });
            }
        }
        if let Some(msg) = fail_preflight {
            self.stitch_warn(msg);
            return false;
        }

        // ---- 写盘阶段：此刻全部 changed 来源已预检通过；任何一项写失败都逆序回滚已写项 ----
        let mut written: Vec<(PathBuf, Vec<u8>, Option<usize>)> = Vec::new();
        let mut open_updates: Vec<(usize, String)> = Vec::new();
        let mut error: Option<String> = None;
        let mut failed_title: Option<String> = None;
        for p in plans {
            let write_res: Result<(), String> = match p.target {
                Target::Open(oi) => {
                    self.docs[oi].io.newline = p.style;
                    match self.docs[oi].io.save(&p.abs, &p.new_text) {
                        Ok(_) => {
                            written.push((p.abs.clone(), p.orig_bytes.clone(), Some(oi)));
                            open_updates.push((oi, p.new_text.clone()));
                            Ok(())
                        }
                        Err(e) => Err(format!("{e}")),
                    }
                }
                Target::Temp(mut tmp) => {
                    tmp.eol_crlf = p.style == orditex_store::NewlineStyle::Crlf;
                    tmp.buffer = DocBuffer::from_text(p.new_text.clone());
                    tmp.cursor = tmp.cursor.min(tmp.buffer.len_bytes());
                    tmp.anchor = None;
                    tmp.dirty = true;
                    tmp.undo = UndoStack::default();
                    if tmp.save() {
                        written.push((p.abs.clone(), p.orig_bytes.clone(), None));
                        Ok(())
                    } else {
                        Err(tmp.save_error.clone().unwrap_or_else(|| "write failed".into()))
                    }
                }
            };
            if let Err(why) = write_res {
                failed_title = Some(meta.sources[p.i].title.clone());
                error = Some(why);
                break;
            }
        }
        if let Some(why) = error {
            // 逆序恢复已写来源的原始字节；逐项记录恢复结果，失败不再被吞掉（M06）。
            let mut rollback_failed: Vec<String> = Vec::new();
            for (path, bytes, oi) in written.iter().rev() {
                match orditex_store::write_atomic(path, bytes) {
                    Ok(_) => {
                        if let Some(oi) = oi {
                            self.docs[*oi].io.refresh_stamp(path);
                        }
                    }
                    Err(e) => {
                        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
                        rollback_failed.push(format!("{name}（{e}）"));
                    }
                }
            }
            let title = failed_title.unwrap_or_default();
            let msg = if rollback_failed.is_empty() {
                if zh {
                    format!("保存拼接预览失败：「{title}」写盘失败（{why}）；已回滚本次写入，预览仍是未保存状态。")
                } else {
                    format!("Could not save stitched preview: writing {title} failed ({why}); this save was rolled back and the preview remains unsaved.")
                }
            } else if zh {
                format!(
                    "保存拼接预览失败：「{title}」写盘失败（{why}）；回滚未能恢复以下已写来源：{}。这些来源可能停留在新内容，请立即从备份恢复并检查；预览仍保留未保存状态。",
                    rollback_failed.join("、")
                )
            } else {
                format!(
                    "Could not save stitched preview: writing {title} failed ({why}); rollback could NOT restore: {}. Those sources may contain the new content; restore them from backup and check. The preview remains unsaved.",
                    rollback_failed.join(", ")
                )
            };
            self.stitch_warn(msg);
            return false;
        }

        // 写盘全部成功：同步还开着的来源标签（用规范化后的同一份文本，它们此前确认是干净的）。
        for (oi, text) in open_updates {
            let d = &mut self.docs[oi];
            d.buffer = DocBuffer::from_text(text.clone());
            d.cursor = d.cursor.min(d.buffer.len_bytes());
            d.anchor = None;
            d.dirty = false;
            d.disk_hash = orditex_store::fnv1a64(text.as_bytes());
            d.undo = UndoStack::default();
            d.spell_hits.clear();
            d.save_error = None;
            d.conflict = false;
            d.write_conflict = false;
        }
        // 更新预览基线：original / baseline / 已打开标签全部使用规范化文本（M01：第二次保存不再误报外部修改）。
        let d = &mut self.docs[idx];
        let mut meta = meta;
        for (i, s) in meta.sources.iter_mut().enumerate() {
            s.original = new_texts[i].clone();
        }
        let baseline = if let Some(ranges) = relocate_sources(&current, &new_texts) {
            for (s, (a, b)) in meta.sources.iter_mut().zip(ranges.iter().copied()) {
                s.start = a;
                s.end = b;
            }
            meta.live_ranges = ranges;
            current.clone()
        } else {
            // 行尾规范化或规范化拼接让可见文本不再逐字可定位：用规范化后的规范拼接重建（并同步缓冲）。
            let canon = stitch_join(&new_texts);
            let mut mb = 0usize;
            let mut live = Vec::with_capacity(new_texts.len());
            for (i, s) in meta.sources.iter_mut().enumerate() {
                if i > 0 {
                    mb += stitch_sep_for(&new_texts[i - 1]).len();
                }
                s.start = mb;
                mb += new_texts[i].len();
                s.end = mb;
                live.push((s.start, s.end));
            }
            meta.live_ranges = live;
            d.buffer = DocBuffer::from_text(canon.clone());
            d.cursor = d.cursor.min(d.buffer.len_bytes());
            d.anchor = None;
            canon
        };
        meta.baseline = baseline.clone();
        meta.live_version = d.buffer.version();
        d.stitch = Some(meta);
        d.dirty = false;
        d.disk_hash = orditex_store::fnv1a64(baseline.as_bytes());
        d.save_error = None;
        d.conflict = false;
            d.write_conflict = false;
        self.sidebar.stitch_notice = None;
        true
    }
}

// ============================================================ 专用保存提示（复用 CloseConfirm 模态层）

/// 画「拼接预览有未保存修改」确认框：保存 / 不保存 / 取消 + 右上角 ×；Esc=取消，IME 组合期间 Esc 不生效。
pub fn draw_confirm(ctx: &egui::Context, app: &mut OrditexApp) {
    if app.close_confirm != Some(CloseIntent::StitchLeave) {
        return;
    }
    let zh = app.lang == crate::i18n::Lang::Zh;
    let titles: Vec<String> = app
        .stitch_index()
        .and_then(|i| app.docs[i].stitch.as_ref())
        .map(|m| m.sources.iter().map(|s| s.title.clone()).collect())
        .unwrap_or_default();
    let Some(idx) = app.stitch_index() else {
        // 预览已不在（外部状态变化）：直接收掉提示，绝不留下悬空模态。
        app.stitch_prompt_cancel();
        return;
    };
    let _ = idx;
    let mut action: Option<u8> = None; // 1 保存 / 2 不保存 / 3 取消
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && app.ime_preedit.is_empty() {
        action = Some(3);
    }
    let screen = ctx.screen_rect();
    let shown_lines = titles.len().min(3) + usize::from(titles.len() > 3);
    let h = 62.0 + 24.0 + shown_lines as f32 * 20.0 + 22.0 + 44.0;
    let size = Vec2::new(500.0, h.max(190.0));
    let rect = Rect::from_center_size(screen.center(), size);
    let pad = 26.0;
    let mut hits = StitchConfirmHits::default();
    hits.panel = rect;
    let heading = if zh { "保存拼接预览的修改？" } else { "Save changes to the stitched preview?" };
    egui::Area::new(egui::Id::new("stitch_leave_confirm"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let _ = ui.interact(rect, egui::Id::new("stitch_leave_confirm_panel"), egui::Sense::click());
            if ui.ctx().input(|i| i.pointer.hover_pos()).map(|p| rect.contains(p)).unwrap_or(false) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            crate::ui::a11y::region(ui, rect, egui::Id::new("stitch_leave_confirm_dialog"), egui::accesskit::Role::Dialog, heading);
            let p = ui.painter();
            crate::ui::kit::paint_shadow(&p, rect, 12.0, false);
            p.rect_filled(rect, egui::Rounding::same(12.0), theme::surface());
            p.text(egui::pos2(rect.left() + pad, rect.top() + 30.0), Align2::LEFT_CENTER, heading, egui::FontId::new(15.5, egui::FontFamily::Proportional), theme::ink());
            // × 等同于取消
            let close_box = Rect::from_center_size(egui::pos2(rect.right() - 26.0, rect.top() + 30.0), Vec2::new(24.0, 24.0));
            hits.close = close_box;
            let close_name = if zh { "取消并留在预览" } else { "Cancel and stay in preview" };
            let close_resp = crate::ui::a11y::interact(ui, close_box, egui::Id::new("stitch_confirm_x"), egui::Sense::click(), egui::accesskit::Role::Button, close_name);
            crate::ui::kit::paint_close_x(p, close_box.center(), 4.8, egui::Stroke::new(1.5_f32, if close_resp.hovered() { theme::ink() } else { theme::ink_faint() }));
            if close_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if close_resp.clicked() {
                action = Some(3);
            }
            let mut y = rect.top() + 62.0;
            let intro = if zh {
                format!("「{}」有未保存的修改。保存会把改动写回这些来源文档：", stitch_title(titles.len(), true))
            } else {
                format!("\"{}\" has unsaved changes. Saving writes them back to these source documents:", stitch_title(titles.len(), false))
            };
            p.text(egui::pos2(rect.left() + pad, y), Align2::LEFT_CENTER, intro, egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink_dim());
            y += 24.0;
            for t in titles.iter().take(3) {
                p.text(egui::pos2(rect.left() + pad + 10.0, y), Align2::LEFT_CENTER, format!("· {t}"), egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink_dim());
                y += 20.0;
            }
            if titles.len() > 3 {
                p.text(egui::pos2(rect.left() + pad + 10.0, y), Align2::LEFT_CENTER, if zh { format!("… 还有 {} 个", titles.len() - 3) } else { format!("… and {} more", titles.len() - 3) }, egui::FontId::new(12.5, egui::FontFamily::Proportional), theme::ink_faint());
            }
            let font = egui::FontId::new(13.5, egui::FontFamily::Proportional);
            let by = rect.bottom() - 32.0;
            let gap = if zh { 34.0 } else { 28.0 };
            let labels = if zh {
                [(1u8, "保存"), (2, "不保存"), (3, "取消")]
            } else {
                [(1u8, "Save"), (2, "Don't save"), (3, "Cancel")]
            };
            let widths: Vec<f32> = labels.iter().map(|(_, l)| ui.ctx().fonts(|f| f.layout_no_wrap((*l).to_string(), font.clone(), theme::ink_dim())).size().x).collect();
            let total: f32 = widths.iter().sum::<f32>() + gap * (labels.len() as f32 - 1.0);
            let mut x = rect.center().x - total * 0.5;
            for (k, (idx, label)) in labels.iter().enumerate() {
                let text = (*label).to_string();
                let galley = ui.ctx().fonts(|f| f.layout_no_wrap(text.clone(), font.clone(), theme::ink_dim()));
                let w = widths[k];
                let hit = Rect::from_min_size(egui::pos2(x - 6.0, by - 13.0), Vec2::new(w + 12.0, 30.0));
                let resp = crate::ui::a11y::interact(ui, hit, egui::Id::new(("stitch_confirm_btn", *idx)), egui::Sense::click(), egui::accesskit::Role::Button, text.clone());
                match *idx {
                    1 => hits.save = hit,
                    2 => hits.discard = hit,
                    _ => hits.cancel = hit,
                }
                let color = if resp.hovered() { theme::ink() } else { theme::ink_dim() };
                p.galley(egui::pos2(x, by - galley.size().y * 0.5), galley.clone(), color);
                let bar_w = w.max(28.0);
                let bar_y = by + galley.size().y * 0.5 + 6.0;
                p.rect_filled(Rect::from_min_size(egui::pos2(x, bar_y), Vec2::new(bar_w, 3.0)), egui::Rounding::same(1.5), if resp.hovered() { theme::ink_dim() } else { theme::morandi(0) });
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    action = Some(*idx);
                }
                x += w + gap;
            }
        });
    app.stitch_confirm_hits = hits;
    match action {
        Some(1) => app.stitch_prompt_save(ctx),
        Some(2) => app.stitch_prompt_discard(ctx),
        Some(3) => app.stitch_prompt_cancel(),
        _ => {}
    }
}
