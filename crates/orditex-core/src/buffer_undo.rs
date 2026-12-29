//! 撤销栈：反向补丁栈。连续输入在 `merge_ms` 内合并为一步。
//! 契约见 docs/contracts/02-缓冲区接口.md §5：所有变更都从 ChangeSet 进来。
use std::time::{Duration, Instant};

use crate::buffer::TextBuffer;
use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Insert,
    Delete,
    Other,
}

#[derive(Debug, Clone)]
struct Step {
    /// 编辑发生的位置（对 undo 而言：先把这里的 inserted 删掉，再插回 removed）
    byte: usize,
    removed: String,
    inserted: String,
    kind: Kind,
    at: Instant,
}

impl Step {
    fn span_after(&self) -> std::ops::Range<usize> {
        self.byte..self.byte + self.inserted.len()
    }
    fn span_before(&self) -> std::ops::Range<usize> {
        self.byte..self.byte + self.removed.len()
    }
}

/// 一次成功撤销/重做实际应用到缓冲区的补丁。
///
/// `byte..byte + removed_len` 是改动前缓冲区里被替换掉的区间，`text` 是替换进去的新文字。
/// 调用方据此把同一次状态变更同步追加到 WAL（撤销/重做不能只改内存）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoApplied {
    pub byte: usize,
    pub removed_len: usize,
    pub text: String,
}

#[derive(Debug)]
pub struct UndoStack {
    undo: Vec<Step>,
    redo: Vec<Step>,
    max_steps: usize,
    merge_window: Duration,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), max_steps: 200, merge_window: Duration::from_millis(500) }
    }
}

impl UndoStack {
    pub fn new(max_steps: usize, merge_ms: u64) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), max_steps, merge_window: Duration::from_millis(merge_ms) }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn depth(&self) -> usize {
        self.undo.len()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// 记录一次编辑。`removed` 是被删掉的原文，`inserted` 是新插入的文本。
    pub fn record(&mut self, byte: usize, removed: &str, inserted: &str) {
        self.record_at(byte, removed, inserted, Instant::now());
    }

    pub fn record_at(&mut self, byte: usize, removed: &str, inserted: &str, now: Instant) {
        if removed.is_empty() && inserted.is_empty() {
            return;
        }
        let kind = match (removed.is_empty(), inserted.is_empty()) {
            (true, false) => Kind::Insert,
            (false, true) => Kind::Delete,
            _ => Kind::Other,
        };
        self.redo.clear();

        if let Some(last) = self.undo.last_mut() {
            let fresh = now.duration_since(last.at) <= self.merge_window;
            let mergeable = match (last.kind, kind) {
                // 连续输入：新字符紧跟在旧字符后面
                (Kind::Insert, Kind::Insert) => byte == last.byte + last.inserted.len(),
                // 连续退格：新删除紧挨在旧删除之前
                (Kind::Delete, Kind::Delete) => !removed.is_empty() && byte + removed.len() == last.byte,
                _ => false,
            };
            // 组太大就断：用户实测"一次撤销吃掉五个字"太粗。
            // 规则：单组超过 MAX_GROUP_CHARS 个字符，或这次输入的是空白/标点，就另起一组。
            const MAX_GROUP_CHARS: usize = 8;
            let too_big = match kind {
                Kind::Insert => last.inserted.chars().count() + inserted.chars().count() > MAX_GROUP_CHARS,
                Kind::Delete => last.removed.chars().count() + removed.chars().count() > MAX_GROUP_CHARS,
                Kind::Other => false,
            };
            let breaks_word = inserted.chars().any(|c| c.is_whitespace() || c.is_ascii_punctuation())
                || removed.chars().any(|c| c.is_whitespace() || c.is_ascii_punctuation());
            if fresh && mergeable && !too_big && !breaks_word {
                match kind {
                    Kind::Insert => {
                        last.inserted.push_str(inserted);
                        last.at = now;
                        return;
                    }
                    Kind::Delete => {
                        last.removed.insert_str(0, removed);
                        last.byte = byte;
                        last.at = now;
                        return;
                    }
                    Kind::Other => {}
                }
            }
        }

        self.undo.push(Step {
            byte,
            removed: removed.to_string(),
            inserted: inserted.to_string(),
            kind,
            at: now,
        });
        if self.undo.len() > self.max_steps {
            self.undo.remove(0);
        }
    }

    /// 撤销一步；返回改动发生的位置（供 UI 还原光标）。
    pub fn undo(&mut self, buf: &mut dyn TextBuffer) -> Result<Option<usize>> {
        Ok(self.undo_with_edit(buf)?.map(|e| e.byte))
    }

    /// 撤销一步，并返回实际应用到缓冲区的逆补丁（供 WAL 同步）。
    pub fn undo_with_edit(&mut self, buf: &mut dyn TextBuffer) -> Result<Option<UndoApplied>> {
        let Some(step) = self.undo.pop() else { return Ok(None) };
        buf.replace(step.span_after(), &step.removed)?;
        let at = step.byte;
        let applied = UndoApplied { byte: at, removed_len: step.inserted.len(), text: step.removed.clone() };
        self.redo.push(step);
        Ok(Some(applied))
    }

    pub fn redo(&mut self, buf: &mut dyn TextBuffer) -> Result<Option<usize>> {
        Ok(self.redo_with_edit(buf)?.map(|e| e.byte))
    }

    /// 重做一步，并返回实际应用到缓冲区的补丁（供 WAL 同步）。
    pub fn redo_with_edit(&mut self, buf: &mut dyn TextBuffer) -> Result<Option<UndoApplied>> {
        let Some(step) = self.redo.pop() else { return Ok(None) };
        buf.replace(step.span_before(), &step.inserted)?;
        let at = step.byte;
        let applied = UndoApplied { byte: at, removed_len: step.removed.len(), text: step.inserted.clone() };
        self.undo.push(step);
        Ok(Some(applied))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer_rope::RopeBuffer;

    #[test]
    fn undo_redo_with_edit_reports_the_applied_patch_for_wal() {
        let mut buf = RopeBuffer::new("甲");
        let mut st = UndoStack::default();
        let at = "甲".len();
        buf.replace(at..at, "乙").unwrap();
        st.record(at, "", "乙");
        let undone = st.undo_with_edit(&mut buf).unwrap().unwrap();
        assert_eq!(&*buf.slice(0..buf.len_bytes()), "甲");
        assert_eq!(undone, UndoApplied { byte: at, removed_len: "乙".len(), text: String::new() });
        let redone = st.redo_with_edit(&mut buf).unwrap().unwrap();
        assert_eq!(&*buf.slice(0..buf.len_bytes()), "甲乙");
        assert_eq!(redone, UndoApplied { byte: at, removed_len: 0, text: "乙".into() });
        assert!(st.undo_with_edit(&mut buf).unwrap().is_some());
        assert!(st.redo_with_edit(&mut buf).unwrap().is_some());
    }

    #[test]
    fn typing_merges_into_word_sized_groups() {
        // 契约变更（2026-12-11 用户验收）：一次撤销不能吃掉一整段。
        // 现在按"组内 ≤8 字符、遇空白/标点断开"合并——宁可撤得多一点，也不能撤太粗。
        let mut u = UndoStack::default();
        let t0 = Instant::now();
        let text = "abcdefghijklmnop"; // 16 个字符连续输入
        for (i, _) in text.char_indices() {
            u.record_at(i, "", &text[i..i + 1], t0);
        }
        let steps = u.depth();
        assert!(steps >= 2, "16 个字符至少应分成 2 组（实际 {steps}）");
        assert!(steps <= 3, "不应碎成太多步（实际 {steps}）");
    }

    #[test]
    fn typing_breaks_on_space_and_punctuation() {
        let mut u = UndoStack::default();
        let t0 = Instant::now();
        // "ab cd" —— 空格前一组、空格后一组
        for (i, ch) in "ab cd".char_indices() {
            let mut b = [0u8; 4];
            let piece = ch.encode_utf8(&mut b).to_string();
            u.record_at(i, "", &piece, t0);
        }
        assert!(u.depth() >= 2, "空格应断组，实际 {} 步", u.depth());
    }

    #[test]
    fn slow_input_does_not_merge() {
        let mut buf = RopeBuffer::new("");
        let mut st = UndoStack::new(200, 500);
        let t0 = Instant::now();
        buf.replace(0..0, "a").unwrap();
        st.record_at(0, "", "a", t0);
        buf.replace(1..1, "b").unwrap();
        st.record_at(1, "", "b", t0 + Duration::from_millis(900));
        assert_eq!(st.depth(), 2);
    }

    #[test]
    fn backspace_runs_merge_and_undo_restores() {
        let mut buf = RopeBuffer::new("abcd");
        let mut st = UndoStack::new(200, 500);
        let t0 = Instant::now();

        // 删 d，再删 c
        buf.replace(3..4, "").unwrap();
        st.record_at(3, "d", "", t0);
        buf.replace(2..3, "").unwrap();
        st.record_at(2, "c", "", t0 + Duration::from_millis(50));

        assert_eq!(&*buf.slice(0..buf.len_bytes()), "ab");
        assert_eq!(st.depth(), 1, "连续退格应合并");

        st.undo(&mut buf).unwrap();
        assert_eq!(&*buf.slice(0..buf.len_bytes()), "abcd");
    }

    #[test]
    fn undo_redo_walk_is_consistent() {
        let mut buf = RopeBuffer::new("x");
        let mut st = UndoStack::new(200, 500);
        let t0 = Instant::now();
        let mut expect = String::from("x");

        for i in 0..20 {
            let at = buf.len_bytes();
            let s = format!("{i}");
            let before = String::from(buf.slice(0..buf.len_bytes()).as_ref());
            buf.replace(at..at, &s).unwrap();
            expect.push_str(&s);
            st.record_at(at, "", &s, t0 + Duration::from_millis(1000 * (i as u64 + 1)));
            let _ = before;
        }
        assert_eq!(&*buf.slice(0..buf.len_bytes()), expect);

        for _ in 0..20 {
            st.undo(&mut buf).unwrap();
        }
        assert_eq!(&*buf.slice(0..buf.len_bytes()), "x");

        for _ in 0..20 {
            st.redo(&mut buf).unwrap();
        }
        assert_eq!(&*buf.slice(0..buf.len_bytes()), expect);
    }
}


