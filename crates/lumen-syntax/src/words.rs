//! 中文词边界（启发式）。
//!
//! 用户验收 R08："双击没有语义识别，选取点击位置前方的几个汉字"。
//!
//! 之前用「字母/数字/汉字连续」算一个词 —— 中文整句都是连续的，等于选了半行。
//! 现在按**汉字词长分布**取：绝大多数中文词是 2 个字，所以双击取点击处起 2 个字；
//! 英文/数字仍按连续字母数字算。
//!
//! 为什么不用 jieba：它的 `default-dict` 特性会拉 `zstd-sys`（C 工具链），
//! 这台机器编不了。真要语义分词，得改成运行时加载外部词表（`Jieba::with_dict`），
//! 那是后话。

/// 中文词的常见长度（取 2 —— 双字词占绝对多数）
const CJK_WORD_LEN: usize = 2;

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// `line` 里 `byte_in_line` 处的"词"，返回**行内字节区间**。
pub fn word_bounds(line: &str, byte_in_line: usize) -> Option<(usize, usize)> {
    if line.is_empty() || byte_in_line > line.len() {
        return None;
    }
    let byte = line
        .char_indices()
        .map(|(i, _)| i)
        .take_while(|&i| i <= byte_in_line)
        .last()?;

    // 英文/数字：连续的字母数字（含下划线）
    let ch = line[byte..].chars().next()?;
    if ch.is_alphanumeric() && !is_cjk(ch) {
        let mut a = byte;
        while a > 0 {
            let prev = line[..a].chars().next_back()?;
            if prev.is_alphanumeric() && !is_cjk(prev) || prev == '_' {
                a -= prev.len_utf8();
            } else {
                break;
            }
        }
        let mut b = byte;
        for c in line[byte..].chars() {
            if c.is_alphanumeric() && !is_cjk(c) || c == '_' {
                b += c.len_utf8();
            } else {
                break;
            }
        }
        return Some((a, b));
    }

    // 中文：从点击处起取 CJK_WORD_LEN 个字（到标点/行尾为止）
    let mut b = byte;
    let mut n = 0;
    for c in line[byte..].chars() {
        if is_cjk(c) && n < CJK_WORD_LEN {
            b += c.len_utf8();
            n += 1;
        } else {
            break;
        }
    }
    if n == 0 {
        // 点在标点/空白上：只选这一个字符
        return Some((byte, byte + ch.len_utf8()));
    }
    Some((byte, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_selects_about_two_chars() {
        let line = "候选窗要贴光标，拼音要有下划线。";
        let (a, b) = word_bounds(line, 0).expect("应命中");
        assert_eq!(&line[a..b], "候选", "不该选半行");
    }

    #[test]
    fn ascii_words_still_work() {
        let line = "alpha beta gamma";
        let (a, b) = word_bounds(line, 7).expect("应命中");
        assert_eq!(&line[a..b], "beta");
    }

    #[test]
    fn punctuation_selects_itself() {
        let line = "你好，世界";
        let idx = line.find('，').unwrap();
        let (a, b) = word_bounds(line, idx).expect("应命中");
        assert_eq!(&line[a..b], "，");
    }
}
