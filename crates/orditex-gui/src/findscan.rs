//! 大文件查找：**按窗口扫**，不再把整份正文复制成一个 `String`。
//!
//! ## 为什么
//!
//! 以前 `find_refresh` 是这么写的：
//!
//! ```ignore
//! let text = buffer.slice(0..buffer.len_bytes()).to_string();  // 200MB = 一次 200MB 分配
//! ```
//!
//! 20MB 的稿子每次改查询都要分配 20MB；200MB 的文件直接几个 GB/s 地抢内存，
//! 编辑器会卡到没法用。改成按 4MB 窗口扫：峰值内存只有一块窗口（+ 最多 4KB 重叠）。
//!
//! ## 两个容易踩的点
//!
//! 1. **窗口边界必须落在换行之后**。否则 `^`（多行模式）会在窗口起点伪造一个"行首"，
//!    凭空多出命中；跨窗口的匹配也会被切断。
//! 2. **重叠区要去重**。窗口尾部多扫 `OVERLAP` 字节是为了接住跨边界的匹配，
//!    但这条匹配的起点落在上一窗口负责的范围里，只能算一次。
use std::ops::Range;

use orditex_core::{DocBuffer, TextBuffer};

/// 一次扫描的窗口大小。4MB 是个折中：足够摊薄 `slice` 的复制成本，
/// 又不会让峰值内存难看到（原来是一整个文件）。
pub const WINDOW: usize = 4 << 20;

/// 窗口之间多扫的重叠字节。跨窗口的匹配（尤其正则里的 `\s*`、`.*`）靠它接住；
/// 真实稿件里跨 4KB 的匹配已经极罕见。
pub const OVERLAP: usize = 4 << 10;

/// 在缓冲区里按窗口找全部命中（不重叠，按字节升序）。
///
/// `scan` 是"在一段文本里找命中"的闭包（字面量/正则各一套），返回段内**相对**偏移。
/// 抽成闭包是为了让窗口切分这套逻辑能被单测覆盖，而不用去关心匹配引擎。
pub fn find_windowed(
    buf: &DocBuffer,
    mut scan: impl FnMut(&str) -> Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let len = buf.len_bytes();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos < len {
        // 窗口右边界：先按 WINDOW 取，再把它推到"该行之后"，保证不切断行内结构
        let mut hard_end = (pos + WINDOW).min(len);
        if hard_end < len {
            hard_end = line_end_after(buf, hard_end);
        }
        // 再往后多扫一段，接住跨边界的匹配
        let scan_end = (hard_end + OVERLAP).min(len);
        let text = buf.slice(pos..scan_end);
        for (a, b) in scan(&text) {
            let abs = pos + a;
            // 只收"起点属于本窗口责任范围"的命中，避免重叠区重复计数
            if a < hard_end - pos {
                out.push((abs, pos + b));
            }
        }
        if hard_end >= len {
            break;
        }
        pos = hard_end;
    }
    out
}

/// 从 `at`（含）往后找到第一个换行，返回它后面那个字节偏移；找不到就返回 `len`。
///
/// 用它把窗口边界对齐到行首：`^` 只在真正的行首命中。
fn line_end_after(buf: &DocBuffer, at: usize) -> usize {
    let len = buf.len_bytes();
    let probe_end = (at + OVERLAP).min(len);
    let tail = buf.slice(at..probe_end);
    match tail.find('\n') {
        Some(i) => (at + i + 1).min(len),
        None => probe_end,
    }
}

/// 字面量/正则之外的通用封装：`pattern` 走 `find_all`（字面量），`re` 有值就走正则。
pub fn scan_windows(
    buf: &DocBuffer,
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
    re: Option<&regex::Regex>,
) -> Vec<(usize, usize)> {
    find_windowed(buf, |text| match re {
        Some(r) => r.find_iter(text).map(|m| (m.start(), m.end())).collect(),
        None => crate::app::find_all(text, pattern, case_sensitive, whole_word),
    })
}

/// 取一个窗口范围（给测试和调试用）：调用方能在不构造大文本的情况下验证切分。
pub fn windows(len: usize, window: usize, overlap: usize, newline_at: impl Fn(usize) -> Option<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < len {
        let mut hard_end = (pos + window).min(len);
        if hard_end < len {
            // 与 line_end_after 同规矩：往后找换行（最多 overlap 字节）
            let probe = (hard_end + overlap).min(len);
            hard_end = match (hard_end..probe).find_map(|i| newline_at(i).map(|_| i + 1)) {
                Some(v) => v,
                None => probe,
            };
        }
        let scan_end = (hard_end + overlap).min(len);
        out.push(pos..scan_end);
        if hard_end >= len {
            break;
        }
        pos = hard_end;
    }
    out
}
