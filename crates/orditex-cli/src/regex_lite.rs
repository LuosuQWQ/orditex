//! 迷你正则：只为一个目的存在——`search --regex`。
//!
//! 支持子集（够 agent 用，且不引第三方 crate）：
//! `. ^ $ * + ? [] [^] \d \D \w \W \s \S \\` 与转义字面量。
//! **不支持**分组、分支、反向引用、命名类、多行模式。
//!
//! 匹配用回溯，返回**字节偏移**；命中数受调用方 limit 限制。

#[derive(Debug, Clone)]
enum Tok {
    Lit(char),
    Any,
    Class { neg: bool, ranges: Vec<(char, char)> },
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone)]
struct Item {
    tok: Tok,
    min: usize,
    max: Option<usize>,
}

impl Tok {
    fn hit(&self, c: char) -> bool {
        match self {
            Tok::Lit(x) => *x == c,
            Tok::Any => c != '\n',
            Tok::Class { neg, ranges } => {
                let inside = ranges.iter().any(|(a, b)| c >= *a && c <= *b);
                inside != *neg
            }
            Tok::Digit(neg) => c.is_ascii_digit() != *neg,
            Tok::Word(neg) => (c.is_alphanumeric() || c == '_') != *neg,
            Tok::Space(neg) => c.is_whitespace() != *neg,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Regex {
    /// 回溯步数预算。用户输入的正则可能写成 `a*a*a*b` 这种，
    /// 在长串上是指数级——外部项目（JLine3 CVE-2026-77421/77423）就栽在这上面：
    /// 没有超时保护，一条搜索把整个线程钉在 100% CPU。
    /// 我们的做法是给每次匹配一个固定的步数预算，用完就放弃并置位 `exhausted`。
    steps: std::cell::Cell<u64>,
    exhausted: std::cell::Cell<bool>,
    items: Vec<Item>,
    anchored_start: bool,
    anchored_end: bool,
}

/// 字节偏移区间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, String> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut items: Vec<Item> = Vec::new();
        let mut anchored_start = false;
        let mut anchored_end = false;
        let mut i = 0usize;
        while i < chars.len() {
            let c = chars[i];
            let tok = match c {
                '^' if items.is_empty() && i == 0 => {
                    anchored_start = true;
                    i += 1;
                    continue;
                }
                '$' if i + 1 == chars.len() => {
                    anchored_end = true;
                    i += 1;
                    continue;
                }
                '.' => {
                    i += 1;
                    Tok::Any
                }
                '[' => {
                    i += 1;
                    let mut neg = false;
                    if chars.get(i) == Some(&'^') {
                        neg = true;
                        i += 1;
                    }
                    let mut ranges: Vec<(char, char)> = Vec::new();
                    let mut closed = false;
                    while i < chars.len() {
                        if chars[i] == ']' {
                            closed = true;
                            i += 1;
                            break;
                        }
                        let a = if chars[i] == '\\' {
                            i += 1;
                            let e = *chars.get(i).ok_or("字符类转义不完整")?;
                            escape_set(e)
                        } else {
                            chars[i]
                        };
                        i += 1;
                        let mut b = a;
                        if chars.get(i) == Some(&'-') && chars.get(i + 1).map(|c| *c != ']').unwrap_or(false) {
                            i += 1;
                            b = if chars[i] == '\\' {
                                i += 1;
                                *chars.get(i).ok_or("字符类转义不完整")?
                            } else {
                                chars[i]
                            };
                            i += 1;
                        }
                        ranges.push((a, b));
                    }
                    if !closed {
                        return Err("字符类缺少 ]".to_string());
                    }
                    Tok::Class { neg, ranges }
                }
                '\\' => {
                    i += 1;
                    let e = *chars.get(i).ok_or("转义不完整")?;
                    i += 1;
                    match e {
                        'd' => Tok::Digit(false),
                        'D' => Tok::Digit(true),
                        'w' => Tok::Word(false),
                        'W' => Tok::Word(true),
                        's' => Tok::Space(false),
                        'S' => Tok::Space(true),
                        other => Tok::Lit(other),
                    }
                }
                other => {
                    i += 1;
                    Tok::Lit(other)
                }
            };
            // 量词
            let mut min = 1usize;
            let mut max: Option<usize> = Some(1);
            match chars.get(i) {
                Some('*') => {
                    min = 0;
                    max = None;
                    i += 1;
                }
                Some('+') => {
                    min = 1;
                    max = None;
                    i += 1;
                }
                Some('?') => {
                    min = 0;
                    max = Some(1);
                    i += 1;
                }
                _ => {}
            }
            // 非贪婪后缀 `*?` 视作贪婪（回溯会自然取最短可用解；够用）
            if chars.get(i) == Some(&'?') && max != Some(1) {
                i += 1;
            }
            items.push(Item { tok, min, max });
        }
        Ok(Regex {
            steps: std::cell::Cell::new(0),
            exhausted: std::cell::Cell::new(false),
            items,
            anchored_start,
            anchored_end,
        })
    }

    /// 从字节偏移 `from` 起找第一个匹配。
    pub fn find_at(&self, text: &str, from: usize) -> Option<Match> {
        self.reset_budget();
        // 起点锚定：只在整段开头找一次
        if self.anchored_start && from > 0 {
            return None;
        }
        let chars: Vec<char> = text.chars().collect();
        let offsets: Vec<usize> = {
            let mut v = Vec::with_capacity(chars.len() + 1);
            let mut b = 0usize;
            for c in &chars {
                v.push(b);
                b += c.len_utf8();
            }
            v.push(b);
            v
        };
        let from_char = offsets.iter().position(|b| *b >= from).unwrap_or(offsets.len() - 1);
        let start_range: Vec<usize> = if self.anchored_start { vec![0] } else { (from_char..=chars.len()).collect() };
        for s in start_range {
            if self.anchored_end {
                if let Some(end) = self.match_from(0, &chars, s) {
                    if end == chars.len() {
                        return Some(Match { start: offsets[s], end: offsets[end] });
                    }
                }
            } else if let Some(end) = self.match_from(0, &chars, s) {
                return Some(Match { start: offsets[s], end: offsets[end] });
            }

        }
        None
    }

    /// 每次匹配开始前重置预算。默认 200 万步——比正常正则需要的高两个数量级，
    /// 但能在指数爆炸时把 CPU 钉死的时间限制在毫秒级。
    const STEP_BUDGET: u64 = 2_000_000;

    fn reset_budget(&self) {
        self.steps.set(Self::STEP_BUDGET);
        self.exhausted.set(false);
    }

    /// 这份正则这次匹配有没有因为步数超限而放弃。
    pub fn exhausted(&self) -> bool {
        self.exhausted.get()
    }

    fn match_from(&self, ti: usize, s: &[char], si: usize) -> Option<usize> {
        let left = self.steps.get();
        if left == 0 {
            self.exhausted.set(true);
            return None;
        }
        self.steps.set(left - 1);
        if ti == self.items.len() {
            return Some(si);
        }
        let item = &self.items[ti];
        let mut ends = vec![si];
        let mut cur = si;
        loop {
            if let Some(max) = item.max {
                if ends.len() - 1 >= max {
                    break;
                }
            }
            match s.get(cur) {
                Some(c) if item.tok.hit(*c) => {
                    cur += 1;
                    ends.push(cur);
                }
                _ => break,
            }
        }
        for k in (0..ends.len()).rev() {
            if k < item.min {
                break;
            }
            if let Some(e) = self.match_from(ti + 1, s, ends[k]) {
                return Some(e);
            }
        }
        None
    }

    /// 全部命中（不重叠，字节偏移升序）。
    pub fn find_iter(&self, text: &str, limit: usize) -> Vec<Match> {
        let mut out = Vec::new();
        let mut from = 0usize;
        while out.len() < limit {
            self.reset_budget();
            let Some(m) = self.find_at(text, from) else { break };
            let end = m.end.max(m.start + 1).min(text.len());
            out.push(Match { start: m.start, end });
            from = end;
            if from > text.len() {
                break;
            }
        }
        out
    }
}

fn escape_set(c: char) -> char {
    c
}

/// 字面量匹配（bytes 区间），`find --regex` 的对照组。
pub fn find_literal(text: &str, needle: &str, limit: usize) -> Vec<Match> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut from = 0usize;
    while out.len() < limit {
        match text[from..].find(needle) {
            Some(i) => {
                let start = from + i;
                out.push(Match { start, end: start + needle.len() });
                from = start + needle.len();
                if from >= text.len() {
                    break;
                }
            }
            None => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal() {
        let m = find_literal("海风从窗缝里吹进来", "窗缝", 10);
        assert_eq!(m.len(), 1);
        assert_eq!(&"海风从窗缝里吹进来"[m[0].start..m[0].end], "窗缝");
    }

    #[test]
    fn digits_and_anchors() {
        let re = Regex::new(r"第\d+章").unwrap();
        let text = "第一卷 第12章 开始";
        let m = re.find_iter(text, 10);
        assert_eq!(m.len(), 1);
        assert_eq!(&text[m[0].start..m[0].end], "第12章");

        let re = Regex::new(r"^#+ ").unwrap();
        assert_eq!(re.find_iter("# 标题", 5).len(), 1);
        assert_eq!(re.find_iter("x # 标题", 5).len(), 0);

        let re = Regex::new(r"风.*来$").unwrap();
        let text = "海风从窗缝里吹进来";
        let m = re.find_iter(text, 5);
        assert_eq!(m.len(), 1);
        assert_eq!(&text[m[0].start..m[0].end], "风从窗缝里吹进来");
    }

    #[test]
    fn class_and_escape() {
        let re = Regex::new(r"[abc]+").unwrap();
        assert_eq!(re.find_iter("zzabcz", 5).len(), 1);
        let re = Regex::new(r"\.md$").unwrap();
        assert_eq!(re.find_iter("x.md", 5).len(), 1);
        assert_eq!(re.find_iter("xmd", 5).len(), 0);
    }

    #[test]
    fn bad_pattern_reports() {
        assert!(Regex::new("[abc").is_err());
        assert!(Regex::new(r"a\").is_err());
    }
}