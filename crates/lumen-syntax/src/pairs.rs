//! 自动配对（B11）：输入 `*` 补成 `**|**`，输入右括号时若已存在则跳过。

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairAction {
    /// 不处理，原样插入
    None,
    /// 插入 (左, 右)，光标停在中间
    Insert(char, char),
    /// 光标下一个字符正是要输入的右括号 → 只移动光标
    Skip,
}

pub fn closing_for(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '\u{201c}' => Some('\u{201d}'),
        '\u{2018}' => Some('\u{2019}'),
        '「' => Some('」'),
        '『' => Some('』'),
        '`' => Some('`'),
        '*' => Some('*'),
        '_' => Some('_'),
        '~' => Some('~'),
        _ => None,
    }
}

/// 判断用户输入 `typed` 时该做什么。
/// `before` 是光标前文本（同行），`after` 是光标后文本（同行）。
pub fn decide(before: &str, after: &str, typed: char) -> PairAction {
    // 1) 右侧已是要输入的闭合符 → 跳过
    if let Some(next) = after.chars().next() {
        if next == typed
            && matches!(
                typed,
                ')' | ']' | '}' | '*' | '_' | '`' | '~' | '"' | '\''
                    | '\u{201d}' | '\u{2019}' | '」' | '』'
            )
        {
            return PairAction::Skip;
        }
    }

    // 2) 成对插入
    if let Some(close) = closing_for(typed) {
        // `**` 与 `*`：Markdown 里常用两个星号做粗体
        if typed == '*' {
            let prev = before.chars().last();
            if prev == Some('*') {
                return PairAction::None; // 已经在写 ** 的第二个，不再补
            }
            return PairAction::Insert('*', '*');
        }
        // 不要乱配 quote 以外的符号到单词中间
        return PairAction::Insert(typed, close);
    }

    PairAction::None
}

/// 破坏配对时给提示：`**粗体` 没有闭合
pub fn broken_pairs(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let doubled = ["**", "__", "~~"];
    for d in doubled {
        let n = line.matches(d).count();
        if n % 2 == 1 {
            out.push(format!("{d} 未闭合"));
        }
    }
    let ticks = line.matches('`').count();
    if ticks % 2 == 1 {
        out.push("` 未闭合".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_pair_inserts_centered() {
        assert_eq!(decide("", "", '*'), PairAction::Insert('*', '*'));
    }

    #[test]
    fn second_star_does_not_double_insert() {
        assert_eq!(decide("*", "", '*'), PairAction::None);
    }

    #[test]
    fn skip_over_existing_closer() {
        assert_eq!(decide("", ")", ')'), PairAction::Skip);
        assert_eq!(decide("**粗", "**", '*'), PairAction::Skip);
    }

    #[test]
    fn plain_char_is_none() {
        assert_eq!(decide("", "", 'a'), PairAction::None);
    }

    #[test]
    fn chinese_quotes_pair_and_skip() {
        assert_eq!(decide("", "", '\u{201c}'), PairAction::Insert('\u{201c}', '\u{201d}'));
        assert_eq!(decide("\u{201c}你好", "\u{201d}", '\u{201d}'), PairAction::Skip);
        assert_eq!(decide("", "", '「'), PairAction::Insert('「', '」'));
        assert_eq!(decide("「你好", "」", '」'), PairAction::Skip);
    }

    #[test]
    fn broken_pair_detection() {
        assert_eq!(broken_pairs("**未闭合"), vec!["** 未闭合"]);
        assert!(broken_pairs("**两边都有**").is_empty());
        assert_eq!(broken_pairs("`单个反引号"), vec!["` 未闭合"]);
    }
}
