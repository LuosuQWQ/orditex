//! # orditex-spell — 中英混排拼写检查
//!
//! 只做一件事：给一段 Markdown / 纯文本，标出**可疑英文词**的字节区间。
//! 中文用户的正文里九成是汉字，所以拼写检查必须对汉字完全无感，只在英文片段上工作。
//!
//! ## 规则为什么长这样
//!
//! | 规则 | 为什么 |
//! |---|---|
//! | 汉字只当分隔符，不当词字符 | 汉字没有"英文拼写"这回事。反过来把汉字算进词里，`使用Rust写` 会粘成一个词、整段漏检 |
//! | 词字符只有 ASCII 字母 + 撇号 | 词表是英文词表；带重音的拉丁词（`café`）不在表里，硬查纯属误报。所以只认 ASCII，并豁免紧邻重音字母的片段 |
//! | 数字附着在字母段上时整段跳过 | `h264` / `mp3` / `utf8` / `2024` 是型号年份版本号，在中文技术文本里密集出现，查了全是假阳性 |
//! | 两个以上全大写 = 缩写，不查 | `API` / `HTTP` / `CPU` 永远不在 4k 常见词表里；单个大写字母（`I`、`A`）是正常词，照查 |
//! | 词内出现第二个大写字母 = 驼峰/标识符，不查 | `spellCheck` / `iPhone` / `PDFFile` 都不是拼写错误。代价是 `tHe` 这种全词错位大小写也放过——可接受，因为那不叫拼写错误 |
//! | 变形（`-s` / `-ies` / `-ed` / `-ing` / `'s`）靠规则还原，不塞进词表 | 4 千词塞进变形会膨胀三倍；而这些后缀的还原是确定性的（`running`→`run`、`boxes`→`box`），体积和召回都更划算 |
//! | 行内代码与围栏代码块整段不看 | 代码里全是标识符，查了必假阳性；这是编辑器拼写检查最常见的翻车点 |
//! | URL / 邮箱 / 路径片段不看 | `https://a.b/c` 会切出 `https` `a` `b` `c`；`crates/orditex-spell` 会切出三个"错词"。这些都不是自然语言 |
//!
//! ## 边界
//!
//! * 不认 Markdown 链接文字（`[text](url)` 里的 `text` 照常查）。
//! * 行内代码按行配对：一行里没闭合的反引号会吞掉该行剩余部分（宁可漏检，不可假阳性）。
//! * 缩进式代码块不作为代码块——Markdown 里四空格缩进既可能是代码也可能是缩进段落，判不清就不判。
//!
//! 用法：
//!
//! ```
//! use orditex_spell::SpellChecker;
//!
//! let mut sc = SpellChecker::empty();
//! sc.add_word("orditex");
//! let hits = sc.check("用 orditex 写 helo 会报错");
//! assert_eq!(hits.len(), 1);
//! assert_eq!(hits[0].word, "helo");
//! assert_eq!(&"用 orditex 写 helo 会报错"[hits[0].start..hits[0].end], "helo");
//! ```

use std::collections::HashSet;
use std::path::Path;

/// 一个可疑词。
///
/// `start` / `end` 是**原文本的字节偏移**（左闭右开），保证落在 UTF-8 字符边界上，
/// 可以直接拿去切片或喂给高亮层。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelling {
    /// 起始字节偏移
    pub start: usize,
    /// 结束字节偏移（不含）
    pub end: usize,
    /// 原文里的写法（保留大小写与撇号写法，方便调用方原样显示）
    pub word: String,
}

/// 拼写检查器。词表小写存储，匹配时也不区分大小写。
#[derive(Debug, Clone, Default)]
pub struct SpellChecker {
    words: HashSet<Box<str>>,
}

impl SpellChecker {
    /// 从词表目录加载：目录下的每份 `.dic` 都读，一行一个词（`#` 开头是注释，空行忽略）。
    ///
    /// 目录不存在、文件读不出来都不报错——降级成"没加载到词"，而不是让编辑器起不来。
    pub fn load(dir: &Path) -> Self {
        let mut sc = Self::default();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return sc;
        };
        for ent in entries.flatten() {
            let path = ent.path();
            let is_dic = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dic"));
            if !is_dic {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                // 词表里允许出现 `don't` 这种带撇号的词，统一成 ASCII 撇号
                sc.insert_word(line);
            }
        }
        sc
    }

    /// 空词表。测试和"词表没装上"的降级路径用；对任何文本都返回空结果（不会把满屏都标红）。
    pub fn empty() -> Self {
        Self::default()
    }
    /// 编入二进制的内置常用英文词表（`dict/en_common.dic`，约 25KB）；发布只有 orditex.exe 也能拼写检查。
    pub fn from_embedded() -> Self {
        const EMBEDDED_EN_COMMON: &str = include_str!("../dict/en_common.dic");
        Self::from_dic_text(EMBEDDED_EN_COMMON)
    }
    fn from_dic_text(text: &str) -> Self {
        let mut sc = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            sc.insert_word(line);
        }
        sc
    }

    /// 往词表里加一个词（大小写不敏感，内部存小写）。运行时"忽略此词"就靠它。
    pub fn add_word(&mut self, w: &str) {
        self.insert_word(w);
    }

    /// 词是否已知：大小写不敏感，且认 `'s` / 复数 / `-ed` / `-ing` 这类派生形式。
    ///
    /// 和 [`SpellChecker::check`] 用同一套判定，所以 `is_known` 为真的词不会被 `check` 报出来。
    pub fn is_known(&self, w: &str) -> bool {
        self.lookup(&normalize(w))
    }

    /// 当前词表里的词条数（不含派生形式）。给调用方做健康检查 / 测试断言用。
    pub fn word_count(&self) -> usize {
        self.words.len()
    }
    /// 检查一段文本，返回所有可疑词的字节区间（按出现顺序）。
    ///
    /// 空词表时直接返回空：这是"没有词表就别乱标红"的兜底。
    pub fn check(&self, text: &str) -> Vec<Misspelling> {
        let mut out = Vec::new();
        if self.words.is_empty() || text.is_empty() {
            return out;
        }
        let bytes = text.as_bytes();
        let mut fence: Option<u8> = None; // 当前是否在围栏代码块里，以及是 ` 还是 ~
        let mut line_start = 0usize;
        loop {
            let line_end = bytes[line_start..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(text.len(), |i| line_start + i);
            let line = &text[line_start..line_end];

            // 围栏：行首（允许缩进）连续 3 个以上 ` 或 ~。同一字符才算闭合，
            // 这样 ``` 里的 ~~~ 不会误闭合。
            let head = line.trim_start_matches([' ', '\t']).as_bytes();
            let fence_run = head.len() >= 3
                && (head[0] == b'`' || head[0] == b'~')
                && head[1] == head[0]
                && head[2] == head[0];
            if fence_run {
                let ch = head[0];
                match fence {
                    Some(open) if open == ch => fence = None,
                    None => fence = Some(ch),
                    _ => {}
                }
            } else if fence.is_none() {
                self.check_line(line, line_start, &mut out);
            }

            if line_end >= text.len() {
                break;
            }
            line_start = line_end + 1;
        }
        out
    }

    // ---------------------------------------------------------------- 内部

    fn insert_word(&mut self, w: &str) {
        let norm = normalize(w);
        if norm.is_empty() {
            return;
        }
        self.words.insert(norm.into_boxed_str());
    }

    /// 一行文本的检查：先切掉行内代码，再逐段切词。
    ///
    /// 反引号按行配对（Markdown 的行内代码本来也不跨行）；一段没闭合就让这一行剩下的部分
    /// 当代码跳过——宁可漏检，也不要把代码标识符标成错词。
    fn check_line(&self, line: &str, line_off: usize, out: &mut Vec<Misspelling>) {
        let b = line.as_bytes();
        // URL / 邮箱区间只在行里出现疑似记号时才扫，普通中文行不付这个成本
        let skips = if line.contains("://") || line.contains('@') || line.contains("www.") {
            url_spans(line)
        } else {
            Vec::new()
        };

        let mut seg_start = 0usize;
        let mut in_code = false;
        let mut i = 0usize;
        while i < b.len() {
            if b[i] == b'`' {
                let run_start = i;
                while i < b.len() && b[i] == b'`' {
                    i += 1;
                }
                if in_code {
                    in_code = false; // 代码段结束，内容已跳过
                } else {
                    self.scan(line, seg_start, run_start, line_off, &skips, out);
                    in_code = true;
                }
                seg_start = i;
            } else {
                i += 1;
            }
        }
        if !in_code {
            self.scan(line, seg_start, b.len(), line_off, &skips, out);
        }
    }

    /// 在 `line[from..to]` 里切词。切词的边界只会落在 ASCII 字节上，所以切出来的都是合法 UTF-8 边界。
    fn scan(
        &self,
        line: &str,
        from: usize,
        to: usize,
        line_off: usize,
        skips: &[(usize, usize)],
        out: &mut Vec<Misspelling>,
    ) {
        let b = line.as_bytes();
        let mut i = from;
        while i < to {
            // 词只能从字母或撇号开始：这样 "2024" 根本不会成词，"h264" 从 h 起头、含数字后被整段丢弃
            if is_word_start(b, i, to) {
                let start = i;
                i += char_len(b, i);
                while i < to && is_word_byte(b, i, to) {
                    i += char_len(b, i);
                }
                self.check_token(line, start, i, line_off, skips, out);
            } else {
                i += char_len(b, i);
            }
        }
    }

    fn check_token(
        &self,
        line: &str,
        start: usize,
        end: usize,
        line_off: usize,
        skips: &[(usize, usize)],
        out: &mut Vec<Misspelling>,
    ) {
        let raw = &line[start..end];
        // 引号贴着单词（'hello'）时先剥掉，剥完的偏移要跟着挪，否则区间会偏
        let trimmed = raw.trim_matches(|c: char| c == '\'' || c == '\u{2019}');
        if trimmed.is_empty() {
            return;
        }
        let lead = raw.len() - raw.trim_start_matches(|c: char| c == '\'' || c == '\u{2019}').len();
        let t_start = start + lead;
        let t_end = t_start + trimmed.len();

        // 1) 含数字：h264 / mp3 / utf8 / 2024 —— 型号、编码、年份，不是拼写
        if trimmed.bytes().any(|c| c.is_ascii_digit()) {
            return;
        }

        // 2) 大写判定：全大写（≥2 字母）是缩写；词内再出现大写就是驼峰/标识符
        let mut alpha = 0usize;
        let mut upper = 0usize;
        let mut inner_upper = false;
        for (idx, c) in trimmed.chars().enumerate() {
            if !c.is_ascii_alphabetic() {
                continue;
            }
            alpha += 1;
            if c.is_ascii_uppercase() {
                upper += 1;
                if idx > 0 {
                    inner_upper = true;
                }
            }
        }
        if alpha >= 2 && upper == alpha {
            return;
        }
        if inner_upper {
            return;
        }

        // 3) 紧贴路径分隔符 / 标识符符号：crates/orditex-spell、foo_bar、a@b、<tag>、x=1
        let prev = line[..t_start].chars().next_back();
        let next = line[t_end..].chars().next();
        if prev.is_some_and(is_ident_neighbor) || next.is_some_and(is_ident_neighbor) {
            return;
        }
        // 3b) 紧贴重音拉丁字母（café 被切成 caf）：不是英文词，不判
        if prev.is_some_and(is_latin_ext) || next.is_some_and(is_latin_ext) {
            return;
        }
        // 3c) 句点连成的一串（lib.rs / e.g / www.a.b）：两侧都是字母数字才算，
        //     所以 `smaple.` 这种句末点号不会把 s·ma·ple 之外的东西也放过
        if is_dot_chain(line, t_start, t_end) {
            return;
        }

        // 4) 落在 URL / 邮箱区间里
        if !skips.is_empty() && skips.iter().any(|&(a, b)| t_start < b && a < t_end) {
            return;
        }

        if self.lookup(&normalize(trimmed)) {
            return;
        }
        out.push(Misspelling {
            start: line_off + t_start,
            end: line_off + t_end,
            word: trimmed.to_string(),
        });
    }

    fn lookup(&self, w: &str) -> bool {
        self.words.contains(w) || self.lookup_derived(w)
    }

    /// 派生还原。顺序按后缀长度降序（`-ies` 先于 `-s`，`-ing` 先于 `-ing` 自带的子串），
    /// 每个还原结果都要真的在词表里才算数——所以不会把 `kittens` 当成已知词（词表里没有 `kitten`）。
    fn lookup_derived(&self, w: &str) -> bool {
        if w.len() < 4 {
            return false; // 太短的词做派生只会造假阴性（`as` 剥 s → `a`）
        }
        if let Some(b) = w.strip_suffix("'s") {
            if self.words.contains(b) {
                return true;
            }
        }
        if let Some(b) = w.strip_suffix("ies") {
            if self.words.contains(format!("{b}y").as_str()) {
                return true;
            }
        }
        if let Some(b) = w.strip_suffix("es") {
            if self.words.contains(b) {
                return true;
            }
        }
        if let Some(b) = w.strip_suffix('s') {
            if self.words.contains(b) {
                return true;
            }
        }
        if let Some(b) = w.strip_suffix("ed") {
            if self.words.contains(b) || self.words.contains(format!("{b}e").as_str()) {
                return true;
            }
            if let Some(d) = undouble(b) {
                if self.words.contains(d) {
                    return true;
                }
            }
        }
        if let Some(b) = w.strip_suffix("ing") {
            // walking → walk / making → make / running → run
            if self.words.contains(b) || self.words.contains(format!("{b}e").as_str()) {
                return true;
            }
            if let Some(d) = undouble(b) {
                if self.words.contains(d) {
                    return true;
                }
            }
        }
        if let Some(b) = w.strip_suffix('d') {
            if self.words.contains(b) {
                return true;
            }
        }
        if let Some(b) = w.strip_suffix("ly") {
            if self.words.contains(b) {
                return true;
            }
        }
        false
    }
}

/// 统一成词表里的形态：小写 + ASCII 撇号（用户可能打出 U+2019 的 ’）。
fn normalize(w: &str) -> String {
    let mut s = String::with_capacity(w.len());
    for c in w.chars() {
        match c {
            '\u{2018}' | '\u{2019}' => s.push('\''),
            c => s.extend(c.to_lowercase()),
        }
    }
    s
}

/// 去掉双写辅音：`runn` → `run`、`stopp` → `stop`（`-ing` / `-ed` 还原用）。
fn undouble(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let n = b.len();
    if n < 3 {
        return None;
    }
    let last = b[n - 1];
    if last == b[n - 2] && last.is_ascii_alphabetic() && !matches!(last, b'a' | b'e' | b'i' | b'o' | b'u') {
        Some(&s[..n - 1])
    } else {
        None
    }
}

/// 判断这个词是不是"点号串"的一段（`lib.rs`、`e.g`、`a.b.c`）。
///
/// 只有点号两侧都是字母数字才算——句末的 `.`（`smaple.`）后面是空白或行尾，不参与。
fn is_dot_chain(line: &str, start: usize, end: usize) -> bool {
    let prev_is_dot = line[..start]
        .strip_suffix('.')
        .and_then(|s| s.chars().next_back())
        .is_some_and(|c| c.is_ascii_alphanumeric());
    let next_is_dot = line[end..]
        .strip_prefix('.')
        .and_then(|s| s.chars().next())
        .is_some_and(|c| c.is_ascii_alphanumeric());
    prev_is_dot || next_is_dot
}

fn char_len(b: &[u8], i: usize) -> usize {
    let c = b[i];
    if c < 0x80 {
        1
    } else if c < 0xE0 {
        2
    } else if c < 0xF0 {
        3
    } else {
        4
    }
}

/// 撇号既可能是 ASCII 的 ' 也可能是排版用的 ’（U+2019，三字节）。
fn is_curly_apostrophe(b: &[u8], i: usize, to: usize) -> bool {
    i + 2 < to && b[i] == 0xE2 && b[i + 1] == 0x80 && b[i + 2] == 0x99
}

fn is_word_start(b: &[u8], i: usize, to: usize) -> bool {
    b[i].is_ascii_alphabetic() || b[i] == b'\'' || is_curly_apostrophe(b, i, to)
}

fn is_word_byte(b: &[u8], i: usize, to: usize) -> bool {
    b[i].is_ascii_alphanumeric() || b[i] == b'\'' || is_curly_apostrophe(b, i, to)
}

/// 贴着这些符号的词是路径 / 标识符 / URL 片段，不是自然语言。
fn is_ident_neighbor(c: char) -> bool {
    matches!(c, '/' | '\\' | '_' | '@' | '<' | '>' | '&' | '#' | '$' | '%' | '=' | '|')
}

/// 重音拉丁字母（Latin-1 补充 + 扩展 A/B + 扩展附加）：`café` 里的 `é`。
fn is_latin_ext(c: char) -> bool {
    matches!(c, '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}')
}

/// 扫出一行里的 URL / 邮箱区间（字节，左闭右开）。
///
/// 只认三种形态：`scheme://...`、`www....`、`local@domain`。够用了——这三种覆盖了正文里
/// 99% 的非自然语言片段，而更复杂的通用 URL 解析既没必要也容易切错。
fn url_spans(line: &str) -> Vec<(usize, usize)> {
    let b = line.as_bytes();
    let n = b.len();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        if b[i] == b':' && i + 2 < n && b[i + 1] == b'/' && b[i + 2] == b'/' {
            let mut s = i;
            while s > 0 && is_scheme_byte(b[s - 1]) {
                s -= 1;
            }
            let mut e = i + 3;
            while e < n && is_url_tail(b[e]) {
                e += 1;
            }
            if e > i + 3 {
                out.push((s, e));
            }
            i = e;
            continue;
        }
        if b[i] == b'w' && i + 4 <= n && &b[i..i + 4] == b"www." {
            let mut e = i + 4;
            while e < n && is_url_tail(b[e]) {
                e += 1;
            }
            out.push((i, e));
            i = e;
            continue;
        }
        if b[i] == b'@' {
            let mut s = i;
            while s > 0 && is_email_local(b[s - 1]) {
                s -= 1;
            }
            let mut e = i + 1;
            while e < n && is_email_domain(b[e]) {
                e += 1;
            }
            if s < i && e > i + 1 {
                out.push((s, e));
            }
            i = e.max(i + 1);
            continue;
        }
        i += 1;
    }
    out
}

fn is_scheme_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')
}

fn is_email_local(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-')
}

/// URL 尾部到空白或引号/括号为止（`(见 https://a.b/c)` 里的右括号不算 URL 的一部分）。
fn is_url_tail(c: u8) -> bool {
    !(c.is_ascii_whitespace()
        || matches!(c, b'"' | b'\'' | b'`' | b'<' | b'>' | b'(' | b')' | b'[' | b']' | b'{' | b'}'))
}


