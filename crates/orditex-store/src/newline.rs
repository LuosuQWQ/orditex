//! 换行符检测与保持：CRLF / LF 多数派；新文件用 CRLF（契约 & P3 任务 7）。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewlineStyle {
    Crlf,
    Lf,
}

impl NewlineStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            NewlineStyle::Crlf => "\r\n",
            NewlineStyle::Lf => "\n",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            NewlineStyle::Crlf => "CRLF",
            NewlineStyle::Lf => "LF",
        }
    }
}

/// 新文件默认：Windows 记事本 / 契约要求 CRLF。
pub const DEFAULT_NEWLINE: NewlineStyle = NewlineStyle::Crlf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewlineReport {
    pub style: NewlineStyle,
    pub crlf: usize,
    pub lf: usize,
    pub lone_cr: usize,
    pub mixed: bool,
}

impl NewlineReport {
    /// 没有换行时按默认 CRLF。
    pub fn detect_default(self) -> NewlineStyle {
        self.style
    }
}

/// 统计：`\r\n` 记 CRLF，裸 `\n` 记 LF，裸 `\r` 单独记。
pub fn detect(text: &str) -> NewlineReport {
    let b = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut lone_cr = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        match b[i] {
            b'\r' => {
                if i + 1 < b.len() && b[i + 1] == b'\n' {
                    crlf += 1;
                    i += 2;
                } else {
                    lone_cr += 1;
                    i += 1;
                }
            }
            b'\n' => {
                lf += 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    let (style, mixed) = if crlf == 0 && lf == 0 {
        (DEFAULT_NEWLINE, false)
    } else if crlf >= lf {
        (NewlineStyle::Crlf, lf > 0)
    } else {
        (NewlineStyle::Lf, crlf > 0)
    };
    NewlineReport { style, crlf, lf, lone_cr, mixed }
}

/// 统一为指定换行（保存时保持原文件风格）。
pub fn apply(text: &str, style: NewlineStyle) -> String {
    let mut normalized = String::with_capacity(text.len() + text.len() / 16);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                normalized.push('\n');
            }
            _ => normalized.push(c),
        }
    }
    match style {
        NewlineStyle::Lf => normalized,
        NewlineStyle::Crlf => normalized.replace('\n', "\r\n"),
    }
}

/// 原文已经是该风格时原样返回（避免无意义地重写整个字符串）。
pub fn apply_if_needed(text: &str, style: NewlineStyle) -> String {
    let report = detect(text);
    if !report.mixed && report.lone_cr == 0 && report.style == style {
        text.to_string()
    } else {
        apply(text, style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_majority() {
        let r = detect("a\r\nb\r\nc\n");
        assert_eq!(r.style, NewlineStyle::Crlf);
        assert!(r.mixed);
        assert_eq!(r.crlf, 2);
        assert_eq!(r.lf, 1);

        let r = detect("a\nb\nc\r\n");
        assert_eq!(r.style, NewlineStyle::Lf);
        assert_eq!(r.lf, 2);
        assert_eq!(r.crlf, 1);
    }

    #[test]
    fn defaults_to_crlf_for_new_text() {
        assert_eq!(detect("no newline").style, NewlineStyle::Crlf);
        assert_eq!(apply("a\nb", NewlineStyle::Crlf), "a\r\nb");
        assert_eq!(apply("a\r\nb", NewlineStyle::Lf), "a\nb");
        assert_eq!(apply("a\rb", NewlineStyle::Crlf), "a\r\nb");
    }

    #[test]
    fn preserves_when_clean() {
        assert_eq!(apply_if_needed("a\r\nb", NewlineStyle::Crlf), "a\r\nb");
        assert_eq!(apply_if_needed("a\r\nb", NewlineStyle::Lf), "a\nb");
    }
}
