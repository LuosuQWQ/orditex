//! F-04 中文排版整理：保守的纯文本规范化（手动触发、一次撤销可回退）。
//!
//! 只做低争议的几件事：
//! 1. 去行尾空白；
//! 2. 连续 3 个以上换行折叠成一个空行（保留 CRLF/LF）；
//! 3. 夹在中文语境里的半角 , . ; : ! ? 换全角；
//! 4. 中文行里的成对半角双引号配对成中文引号；
//! 5. 中文语境里的 `...` 换成省略号。
//!
//! 不碰：缩进、列表标记、英文句子、单引号（撇号风险）、中英文之间加空格（太主观）。

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

fn is_cjk_punct(c: char) -> bool {
    matches!(
        c,
        '，' | '。' | '；' | '：' | '！' | '？' | '、'
            | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}'
            | '（' | '）' | '《' | '》' | '「' | '」' | '『' | '』' | '【' | '】' | '…' | '—'
    )
}

fn cjk_context(c: char) -> bool {
    is_cjk(c) || is_cjk_punct(c)
}

fn split_term(seg: &str) -> (&str, &str) {
    if let Some(body) = seg.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = seg.strip_suffix('\n') {
        (body, "\n")
    } else {
        (seg, "")
    }
}

/// 连续 3+ 个换行（可混合 CRLF / LF）折叠成 2 个（= 一个空行）。
fn collapse_newlines(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut changes = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let crlf = bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n';
        if bytes[i] == b'\n' || crlf {
            let mut j = i;
            let mut count = 0usize;
            while j < bytes.len() {
                if bytes[j] == b'\r' && j + 1 < bytes.len() && bytes[j + 1] == b'\n' {
                    j += 2;
                    count += 1;
                } else if bytes[j] == b'\n' {
                    j += 1;
                    count += 1;
                } else {
                    break;
                }
            }
            if count >= 3 {
                changes += 1;
                for _ in 0..2 {
                    out.push_str(if crlf { "\r\n" } else { "\n" });
                }
            } else {
                out.push_str(&text[i..j]);
            }
            i = j;
        } else {
            let ch = text[i..].chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    (out, changes)
}

fn tidy_line(body: &str) -> (String, usize) {
    let chars: Vec<char> = body.chars().collect();
    let mut changes = 0usize;
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        // `...` → 省略号：只要挨着中文语境
        if c == '.' && i + 2 < chars.len() && chars[i + 1] == '.' && chars[i + 2] == '.' {
            let prev = if i > 0 { chars[i - 1] } else { '\n' };
            let next = chars.get(i + 3).copied().unwrap_or('\n');
            if cjk_context(prev) || cjk_context(next) {
                out.push('…');
                out.push('…');
                changes += 1;
                i += 3;
                continue;
            }
        }
        let mapped = match c {
            ',' => Some('，'),
            '.' => Some('。'),
            ';' => Some('；'),
            ':' => Some('：'),
            '!' => Some('！'),
            '?' => Some('？'),
            _ => None,
        };
        if let Some(m) = mapped {
            let prev = if i > 0 { chars[i - 1] } else { '\n' };
            let next = chars.get(i + 1).copied().unwrap_or('\n');
            let boundary = cjk_context(next) || next == '\n' || next == ' ';
            if cjk_context(prev) && boundary {
                out.push(m);
                changes += 1;
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    // 中文行里的成对半角双引号 → 中文引号
    if chars.iter().any(|&c| is_cjk(c)) {
        let n = out.iter().filter(|&&c| c == '"').count();
        if n >= 2 && n % 2 == 0 {
            let mut open = true;
            for ch in out.iter_mut() {
                if *ch == '"' {
                    *ch = if open { '\u{201c}' } else { '\u{201d}' };
                    open = !open;
                    changes += 1;
                }
            }
        }
    }
    (out.into_iter().collect(), changes)
}

/// 返回 `(整理后的文本, 改动处数)`。
pub fn normalize(text: &str) -> (String, usize) {
    let mut changes = 0usize;
    // 1) 去行尾空白（保留换行）
    let mut stage = String::with_capacity(text.len());
    for seg in text.split_inclusive('\n') {
        let (body, term) = split_term(seg);
        let trimmed = body.trim_end_matches([' ', '\t']);
        if trimmed.len() != body.len() {
            changes += 1;
        }
        stage.push_str(trimmed);
        stage.push_str(term);
    }
    // 2) 折叠多余空行
    let (collapsed, n) = collapse_newlines(&stage);
    changes += n;
    // 3) 逐行整理标点/引号
    let mut out = String::with_capacity(collapsed.len());
    for seg in collapsed.split_inclusive('\n') {
        let (body, term) = split_term(seg);
        let (tidy, k) = tidy_line(body);
        changes += k;
        out.push_str(&tidy);
        out.push_str(term);
    }
    (out, changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_trailing_spaces_but_keeps_newlines() {
        let (out, n) = normalize("a  \nb\t\nc\n");
        assert_eq!(out, "a\nb\nc\n");
        assert_eq!(n, 2);
    }

    #[test]
    fn collapses_extra_blank_lines_lf_and_crlf() {
        assert_eq!(normalize("a\n\n\n\nb\n").0, "a\n\nb\n");
        assert_eq!(normalize("a\r\n\r\n\r\n\r\nb\r\n").0, "a\r\n\r\nb\r\n");
        assert_eq!(normalize("a\n\nb").0, "a\n\nb");
    }

    #[test]
    fn only_converts_punctuation_next_to_chinese() {
        assert_eq!(normalize("你好,世界").0, "你好，世界");
        assert_eq!(normalize("Hello, world.").0, "Hello, world.");
        assert_eq!(normalize("版本 1,2 与 3.5").0, "版本 1,2 与 3.5");
        assert_eq!(normalize("注意: 别动").0, "注意： 别动");
        assert_eq!(normalize("真的吗?").0, "真的吗？");
    }

    #[test]
    fn pairs_quotes_only_in_chinese_lines() {
        assert_eq!(
            normalize("他说\"你好\"然后走了").0,
            format!("他说{}你好{}然后走了", '\u{201c}', '\u{201d}')
        );
        assert_eq!(normalize("He said \"hi\"").0, "He said \"hi\"");
        assert_eq!(normalize("他说\"你好").0, "他说\"你好");
    }

    #[test]
    fn ellipsis_in_chinese_context() {
        assert_eq!(normalize("然后...").0, "然后……");
        assert_eq!(normalize("wait...").0, "wait...");
    }

    #[test]
    fn no_change_is_zero() {
        let (out, n) = normalize("你好，世界。\n\n第二段。\n");
        assert_eq!(out, "你好，世界。\n\n第二段。\n");
        assert_eq!(n, 0);
    }
}
