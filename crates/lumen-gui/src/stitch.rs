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
use lumen_core::{DocBuffer, TextBuffer, UndoStack};

use crate::app::{CloseIntent, Document, LumenApp};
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
    let hair = egui::Color32::from_rgba_unmultiplied(theme::ink_faint().r(), theme::ink_faint().g(), theme::ink_faint().b(), 118);
    let label_col = egui::Color32::from_rgba_unmultiplied(theme::ink_faint().r(), theme::ink_faint().g(), theme::ink_faint().b(), 205);
    let font = egui::FontId::new((11.0 * zoom).clamp(9.0, 16.0), egui::FontFamily::Proportional);
    for d in dividers {
        painter.line_segment(
            [egui::pos2(d.line_x0, d.line_y), egui::pos2(d.line_x1, d.line_y)],
            egui::Stroke::new(1.0, hair),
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

/// 字符级最短编辑脚本（Myers O((N+M)D)）。返回按旧文本位置升序排列、互不重叠的替换区间。
fn diff_chars(old: &[char], new: &[char]) -> Vec<(usize, usize, String)> {
    let n = old.len();
    let m = new.len();
    if n == 0 && m == 0 {
        return Vec::new();
    }
    if n == 0 {
        return vec![(0, 0, new.iter().collect())];
    }
    if m == 0 {
        return vec![(0, n, String::new())];
    }
    let max = n + m;
    let offset = max as isize;
    let mut v = vec![0isize; 2 * max + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut final_d = max;
    'outer: for d in 0..=max {
        trace.push(v.clone());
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
                final_d = d;
                break 'outer;
            }
            k += 2;
        }
    }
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
    raw.into_iter()
        .map(|(os, oe, ns, ne)| (os, oe, new[ns..ne].iter().collect::<String>()))
        .collect()
}

/// 旧/新拼接文本 → 带字节区间的编辑列表。
pub fn diff_edits(old: &str, new: &str) -> Vec<Edit> {
    let oc: Vec<char> = old.chars().collect();
    let nc: Vec<char> = new.chars().collect();
    let mut old_offsets: Vec<usize> = old.char_indices().map(|(i, _)| i).collect();
    old_offsets.push(old.len());
    diff_chars(&oc, &nc)
        .into_iter()
        .map(|(os, oe, insert)| Edit { start: old_offsets[os], end: old_offsets[oe], insert })
        .collect()
}

// ============================================================ 分摊：基线拼接 → 各来源新正文

/// 纯插入位置归谁：优先前一来源末尾（`pos == source.end`），其次下一个来源起点（`pos == source.start`），
/// 来源内部归该来源；落在合成分隔符上的插入归前一篇末尾（若没有前一篇则下一篇开头）。
fn insert_owner(pos: usize, sources: &[StitchSource]) -> Option<usize> {
    for (i, s) in sources.iter().enumerate() {
        if pos == s.start {
            return Some(i);
        }
        if pos > s.start && pos < s.end {
            return Some(i);
        }
        if pos == s.end {
            return Some(i);
        }
    }
    // pos 在某个分隔符内部（当前固定 1 字节分隔，只会是边界；留作稳健兜底）→ 前一个已结束的来源。
    let mut prev: Option<usize> = None;
    for (i, s) in sources.iter().enumerate() {
        if pos < s.start {
            return Some(i);
        }
        if pos >= s.end {
            prev = Some(i);
        }
    }
    prev
}

/// 把 `current` 相对 `meta.baseline` 的改动分摊回各来源，返回与 `meta.sources` 同序的新正文。
/// 未涉及改动的来源返回原快照（逐字节不变）。
pub fn distribute_text(meta: &StitchMeta, current: &str) -> Vec<String> {
    let edits = diff_edits(&meta.baseline, current);
    let n = meta.sources.len();
    let mut ops: Vec<Vec<(usize, usize, String)>> = vec![Vec::new(); n];
    for e in &edits {
        if e.start == e.end {
            // 纯插入
            if e.insert.is_empty() {
                continue;
            }
            if let Some(i) = insert_owner(e.start, &meta.sources) {
                let s = &meta.sources[i];
                let rel = e.start.saturating_sub(s.start).min(s.original.len());
                ops[i].push((rel, rel, e.insert.clone()));
            }
            continue;
        }
        let owner = if e.insert.is_empty() { None } else { insert_owner(e.start, &meta.sources) };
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
        // 替换起点在分隔符/前一篇末尾但删除范围只覆盖后面的来源：插入文字仍归起点所属来源（追加到它末尾）。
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
    out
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

// ============================================================ LumenApp：多选 / 刷新 / 离开提示 / 保存

impl LumenApp {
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
        if md.len() > lumen_core::CHUNK_THRESHOLD {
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
        let hash = lumen_store::fnv1a64(baseline.as_bytes());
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
        let new_texts = distribute_text(&meta, &current);
        let located = relocate_sources(&current, &new_texts);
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

impl LumenApp {
    /// Ctrl+S 在拼接预览上：把编辑分摊回来源文档并写盘。
    /// - 只写有实际变化的来源；其它来源磁盘/内存/脏标志一概不动；
    /// - 来源若还开在普通标签里：必须仍干净且内容等于快照，写盘成功后同步其缓冲并清脏；
    /// - 任一来源失败：已写的按原始字节回滚，预览保持 dirty，返回 false 并留下可见错误。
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
        let new_texts = distribute_text(&meta, &current);
        let changed: Vec<usize> = (0..meta.sources.len()).filter(|&i| new_texts[i] != meta.sources[i].original).collect();
        let mut written: Vec<(PathBuf, Vec<u8>, Option<usize>)> = Vec::new();
        let mut open_updates: Vec<(usize, String)> = Vec::new();
        let mut error: Option<String> = None;
        for &i in &changed {
            let src = &meta.sources[i];
            let new_text = &new_texts[i];
            let orig_bytes = match std::fs::read(&src.abs) {
                Ok(b) => b,
                Err(e) => {
                    error = Some(if zh {
                        format!("保存拼接预览失败：读不到来源「{}」的原始文件（{e}）；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: cannot read the original of {} ({e}); nothing was written.", src.title)
                    });
                    break;
                }
            };
            let open_idx = self.docs.iter().enumerate().position(|(j, d)| {
                j != idx && d.stitch.is_none() && d.path.as_deref() == Some(src.abs.as_path())
            });
            if let Some(oi) = open_idx {
                let cur = {
                    let d = &self.docs[oi];
                    if d.locked || d.readonly || d.io.lock_err.is_some() {
                        error = Some(if zh {
                            format!("保存拼接预览失败：「{}」现在是只读或已锁定；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: {} is read-only or locked; nothing was written.", src.title)
                        });
                        break;
                    }
                    if d.dirty {
                        error = Some(if zh {
                            format!("保存拼接预览失败：「{}」在标签里有其它未保存修改，请先保存或撤销它，再重试。没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: {} has other unsaved changes in its tab. Save or undo them, then retry. Nothing was written.", src.title)
                        });
                        break;
                    }
                    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
                };
                if cur != src.original {
                    error = Some(if zh {
                        format!("保存拼接预览失败：「{}」在该预览打开后被改过，内容与快照不一致；没有写入任何来源。请先关闭预览再重新选择。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} changed after this preview was built; nothing was written. Close and rebuild the preview first.", src.title)
                    });
                    break;
                }
                match self.docs[oi].io.save(&src.abs, new_text) {
                    Ok(_) => {
                        written.push((src.abs.clone(), orig_bytes, Some(oi)));
                        open_updates.push((oi, new_text.clone()));
                    }
                    Err(e) => {
                        error = Some(if zh {
                            format!("保存拼接预览失败：「{}」写盘失败（{e}）；已回滚本次写入，预览仍是未保存状态。", src.title)
                        } else {
                            format!("Could not save stitched preview: writing {} failed ({e}); this save was rolled back and the preview remains unsaved.", src.title)
                        });
                        break;
                    }
                }
            } else {
                let mut tmp = match Document::from_path(src.abs.clone()) {
                    Some(d) => d,
                    None => {
                        error = Some(if zh {
                            format!("保存拼接预览失败：无法打开来源「{}」写回；没有写入任何来源。", src.title)
                        } else {
                            format!("Could not save stitched preview: cannot reopen {} for writing; nothing was written.", src.title)
                        });
                        break;
                    }
                };
                let cur = tmp.buffer.slice(0..tmp.buffer.len_bytes()).to_string();
                if tmp.locked || tmp.readonly || tmp.io.lock_err.is_some() || cur != src.original {
                    error = Some(if zh {
                        format!("保存拼接预览失败：「{}」现在被占用、只读或内容已变化，与快照不一致；没有写入任何来源。", src.title)
                    } else {
                        format!("Could not save stitched preview: {} is now locked, read-only, or changed since the snapshot; nothing was written.", src.title)
                    });
                    break;
                }
                tmp.buffer = DocBuffer::from_text(new_text.clone());
                tmp.cursor = tmp.cursor.min(tmp.buffer.len_bytes());
                tmp.anchor = None;
                tmp.dirty = true;
                tmp.undo = UndoStack::default();
                if tmp.save() {
                    written.push((src.abs.clone(), orig_bytes, None));
                } else {
                    let why = tmp.save_error.clone().unwrap_or_else(|| "write failed".into());
                    error = Some(if zh {
                        format!("保存拼接预览失败：「{}」写盘失败（{why}）；已回滚本次写入，预览仍是未保存状态。", src.title)
                    } else {
                        format!("Could not save stitched preview: writing {} failed ({why}); this save was rolled back and the preview remains unsaved.", src.title)
                    });
                    break;
                }
            }
        }
        if let Some(msg) = error {
            for (path, bytes, oi) in written.iter().rev() {
                let _ = lumen_store::write_atomic(path, bytes);
                if let Some(oi) = oi {
                    self.docs[*oi].io.refresh_stamp(path);
                }
            }
            self.stitch_warn(msg);
            return false;
        }
        // 写盘全部成功：同步还开着的来源标签（它们此前确认是干净的）。
        for (oi, text) in open_updates {
            let d = &mut self.docs[oi];
            d.buffer = DocBuffer::from_text(text.clone());
            d.cursor = d.cursor.min(d.buffer.len_bytes());
            d.anchor = None;
            d.dirty = false;
            d.disk_hash = lumen_store::fnv1a64(text.as_bytes());
            d.undo = UndoStack::default();
            d.spell_hits.clear();
            d.save_error = None;
            d.conflict = false;
        }
        // 更新预览基线：保持当前可见文本，重新定位各来源；定位不了才退回规范拼接。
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
        d.disk_hash = lumen_store::fnv1a64(baseline.as_bytes());
        d.save_error = None;
        d.conflict = false;
        self.sidebar.stitch_notice = None;
        true
    }
}

// ============================================================ 专用保存提示（复用 CloseConfirm 模态层）

/// 画「拼接预览有未保存修改」确认框：保存 / 不保存 / 取消 + 右上角 ×；Esc=取消，IME 组合期间 Esc 不生效。
pub fn draw_confirm(ctx: &egui::Context, app: &mut LumenApp) {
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
            p.rect_filled(rect, egui::Rounding::same(12.0), theme::surface());
            p.text(egui::pos2(rect.left() + pad, rect.top() + 30.0), Align2::LEFT_CENTER, heading, egui::FontId::new(15.5, egui::FontFamily::Proportional), theme::ink());
            // × 等同于取消
            let close_box = Rect::from_center_size(egui::pos2(rect.right() - 26.0, rect.top() + 30.0), Vec2::new(24.0, 24.0));
            hits.close = close_box;
            let close_name = if zh { "取消并留在预览" } else { "Cancel and stay in preview" };
            let close_resp = crate::ui::a11y::interact(ui, close_box, egui::Id::new("stitch_confirm_x"), egui::Sense::click(), egui::accesskit::Role::Button, close_name);
            p.text(close_box.center(), Align2::CENTER_CENTER, "×", egui::FontId::new(17.0, egui::FontFamily::Proportional), if close_resp.hovered() { theme::ink() } else { theme::ink_faint() });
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
