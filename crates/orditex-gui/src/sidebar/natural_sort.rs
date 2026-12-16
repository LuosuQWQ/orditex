//! Natural filename sort shared by Binder name ascending/descending.
//! A name is scanned into text and number tokens; numbers may appear anywhere, so
//! `第3章`, `第三章`, `Chapter 3`, `Chapter three`, `clip3` compare as text-prefix + numeric value.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok { Text(String), Num(u64) }

fn is_cjk_num(c: char) -> bool { matches!(c, '〇'|'零'|'一'|'二'|'三'|'四'|'五'|'六'|'七'|'八'|'九'|'十'|'百'|'千'|'万'|'亿'|'两') }
fn cjk_digit(c: char) -> Option<u64> { match c { '〇'|'零' => Some(0), '一' => Some(1), '二'|'两' => Some(2), '三' => Some(3), '四' => Some(4), '五' => Some(5), '六' => Some(6), '七' => Some(7), '八' => Some(8), '九' => Some(9), _ => None } }

/// Parse Chinese numerals with units: 十一=11, 二十一=21, 一百零二=102, 两千零五=2005, 一万二千=12000.
fn parse_cjk(s: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut number: u64 = 0;
    let mut saw = false;
    for c in s.chars() {
        if let Some(d) = cjk_digit(c) { number = d; saw = true; continue; }
        let unit = match c { '十' => 10, '百' => 100, '千' => 1000, '万' => 10_000, '亿' => 100_000_000, _ => return None };
        saw = true;
        if unit >= 10_000 {
            section = section.saturating_add(number);
            if section == 0 { section = 1; }
            total = total.saturating_add(section.saturating_mul(unit));
            section = 0; number = 0;
        } else {
            if number == 0 { number = 1; }
            section = section.saturating_add(number.saturating_mul(unit));
            number = 0;
        }
    }
    if saw { Some(total.saturating_add(section).saturating_add(number)) } else { None }
}

fn en_word(w: &str) -> Option<(u64, bool)> {
    // bool = multiplicative unit (hundred/thousand/...), otherwise additive value.
    Some(match w {
        "zero"|"oh"|"nought" => (0, false), "one"|"first" => (1, false), "two"|"second" => (2, false),
        "three"|"third" => (3, false), "four"|"fourth" => (4, false), "five"|"fifth" => (5, false),
        "six"|"sixth" => (6, false), "seven"|"seventh" => (7, false), "eight"|"eighth" => (8, false),
        "nine"|"ninth" => (9, false), "ten"|"tenth" => (10, false), "eleven"|"eleventh" => (11, false),
        "twelve"|"twelfth" => (12, false), "thirteen"|"thirteenth" => (13, false), "fourteen"|"fourteenth" => (14, false),
        "fifteen"|"fifteenth" => (15, false), "sixteen"|"sixteenth" => (16, false), "seventeen"|"seventeenth" => (17, false),
        "eighteen"|"eighteenth" => (18, false), "nineteen"|"nineteenth" => (19, false),
        "twenty"|"twentieth" => (20, false), "thirty"|"thirtieth" => (30, false), "forty"|"fortieth" => (40, false),
        "fifty"|"fiftieth" => (50, false), "sixty"|"sixtieth" => (60, false), "seventy"|"seventieth" => (70, false),
        "eighty"|"eightieth" => (80, false), "ninety"|"ninetieth" => (90, false),
        "hundred" => (100, true), "thousand" => (1000, true), "million" => (1_000_000, true), "billion" => (1_000_000_000, true),
        _ => return None,
    })
}

fn fold_char(c: char) -> char {
    match c {
        '\u{ff10}'..='\u{ff19}' => char::from_u32(c as u32 - 0xff10 + '0' as u32).unwrap_or(c),
        '\u{ff21}'..='\u{ff3a}' => char::from_u32(c as u32 - 0xff21 + 'a' as u32).unwrap_or(c),
        '\u{ff41}'..='\u{ff5a}' => char::from_u32(c as u32 - 0xff41 + 'a' as u32).unwrap_or(c),
        _ => c.to_ascii_lowercase(),
    }
}

fn tokenize(raw: &str) -> Vec<Tok> {
    let chars: Vec<char> = raw.chars().map(fold_char).collect();
    let n = chars.len();
    let mut out: Vec<Tok> = Vec::new();
    let mut i = 0usize;
    // Pending English additive numeral phrase across spaces / hyphens.
    let mut en: Option<(u64, u64)> = None; // (total, current additive part)
    let push_text = |out: &mut Vec<Tok>, buf: &mut String| {
        if !buf.is_empty() { out.push(Tok::Text(std::mem::take(buf))); }
    };
    let flush_en = |en: &mut Option<(u64, u64)>| {
        if let Some((t, c)) = en.take() { let _ = (t, c); }
    };
    let mut text = String::new();
    while i < n {
        let c = chars[i];
        let prev_join = i > 0 && matches!(chars[i - 1], ' ' | '\t' | '-');
        if c.is_ascii_digit() {
            push_text(&mut out, &mut text); flush_en(&mut en);
            let mut v: u64 = 0;
            while i < n && chars[i].is_ascii_digit() { v = v.saturating_mul(10).saturating_add(chars[i] as u64 - '0' as u64); i += 1; }
            // Ordinal suffix after a number is noise for sorting: 1st / 2nd / 3rd / 4th.
            let rest: String = chars[i..n.min(i + 2)].iter().collect();
            if rest.starts_with("st") || rest.starts_with("nd") || rest.starts_with("rd") || rest.starts_with("th") { i += 2; }
            out.push(Tok::Num(v)); continue;
        }
        if is_cjk_num(c) {
            push_text(&mut out, &mut text); flush_en(&mut en);
            let start = i;
            while i < n && is_cjk_num(chars[i]) { i += 1; }
            let run: String = chars[start..i].iter().collect();
            match parse_cjk(&run) { Some(v) => out.push(Tok::Num(v)), None => out.push(Tok::Text(run)) }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < n && chars[i].is_ascii_alphabetic() { i += 1; }
            let word: String = chars[start..i].iter().collect();
            if let Some((v, mult)) = en_word(&word) {
                push_text(&mut out, &mut text);
                // An English number phrase may continue only across whitespace/hyphen and only if the
                // previous token was itself an English number word (not digits/CJK).
                let can_join = en.is_some() && (start == 0 || prev_join);
                let (mut total, mut current) = if can_join { en.unwrap() } else { (0, 0) };
                if mult {
                    if current == 0 { current = 1; }
                    if v >= 1000 { total = total.saturating_add(current.saturating_mul(v)); current = 0; }
                    else { current = current.saturating_mul(v); }
                } else { current = current.saturating_add(v); }
                let value = total.saturating_add(current);
                if can_join { if let Some(Tok::Num(last)) = out.last_mut() { *last = value; } else { out.push(Tok::Num(value)); } }
                else { out.push(Tok::Num(value)); }
                en = Some((total, current));
                continue;
            }
            flush_en(&mut en);
            text.push_str(&word);
            continue;
        }
        if c.is_whitespace() || matches!(c, '_' | '-' | '·' | '—' | '–') {
            // Keep phrase separators out of text so "chapter one" == "chapter-one" == "chapter 1".
            if !text.is_empty() { out.push(Tok::Text(std::mem::take(&mut text))); }
            i += 1; continue;
        }
        flush_en(&mut en);
        text.push(c); i += 1;
    }
    push_text(&mut out, &mut text);
    out
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ta, tb) = (tokenize(a), tokenize(b));
    for (x, y) in ta.iter().zip(tb.iter()) {
        let o = match (x, y) {
            (Tok::Num(x), Tok::Num(y)) => x.cmp(y),
            (Tok::Text(x), Tok::Text(y)) => x.cmp(y),
            (Tok::Num(_), Tok::Text(_)) => Ordering::Less,
            (Tok::Text(_), Tok::Num(_)) => Ordering::Greater,
        };
        if o != Ordering::Equal { return o; }
    }
    ta.len().cmp(&tb.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sorted(v: &[&str]) -> Vec<String> { let mut x: Vec<String> = v.iter().map(|s| s.to_string()).collect(); x.sort_by(|a,b| natural_cmp(a,b).then_with(|| a.cmp(b))); x }
    #[test] fn numbers_inside_names_and_scripts() {
        assert_eq!(sorted(&["clip10","clip2","clip1"]), vec!["clip1","clip2","clip10"]);
        assert_eq!(sorted(&["第3章","第二十一章","第一章","第1章","第十一章","第二章"]), vec!["第1章","第一章","第二章","第3章","第十一章","第二十一章"]);
        assert_eq!(sorted(&["Chapter twenty-one","chapter 2","Chapter 1","chapter one","chapter three"]), vec!["Chapter 1","chapter one","chapter 2","chapter three","Chapter twenty-one"]);
        assert_eq!(sorted(&["第１０章","第9章","第九十九章","第一百零二章"]), vec!["第9章","第１０章","第九十九章","第一百零二章"]);
        assert_eq!(parse_cjk("两千零五"), Some(2005));
        assert_eq!(parse_cjk("一万二千"), Some(12000));
    }
}
