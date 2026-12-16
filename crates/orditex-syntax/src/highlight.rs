//! 5 语言词法着色（自研，B2.5：不引 syntect）。
//! 逐行扫描 + 携带跨行状态（块注释深度、多行字符串、raw string）。
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Markdown,
    Rust,
    Json,
    Toml,
    Python,
    Plain,
}

impl Lang {
    pub fn from_fence(tag: &str) -> Lang {
        match tag.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Lang::Rust,
            "json" => Lang::Json,
            "toml" => Lang::Toml,
            "python" | "py" => Lang::Python,
            "markdown" | "md" => Lang::Markdown,
            _ => Lang::Plain,
        }
    }

    pub fn from_path(path: &str) -> Lang {
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Lang::Rust,
            "json" => Lang::Json,
            "toml" => Lang::Toml,
            "py" => Lang::Python,
            "md" | "markdown" => Lang::Markdown,
            _ => Lang::Plain,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Keyword,
    Str,
    Num,
    Comment,
    Function,
    Type,
    Literal,
    Punct,
}

pub type TokenSpan = (Range<usize>, Token);

/// 跨行状态
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    /// 未闭合的块注释层数（rust 支持嵌套）
    pub block_comment: u32,
    /// 未闭合的字符串（python 的三引号用 `'''`/`"""` 表示，用 u8 存引号字符）
    pub triple_quote: Option<u8>,
    /// rust raw string 的 `#` 数量 + 1；0 表示不在 raw string 内
    pub raw_string: u32,
}

const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while", "yield",
];
const PY_KW: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while",
    "with", "yield",
];

fn push(out: &mut Vec<TokenSpan>, start: usize, end: usize, t: Token) {
    if end > start {
        out.push((start..end, t));
    }
}

pub fn lex_line(lang: Lang, line: &str, st: &mut State) -> Vec<TokenSpan> {
    match lang {
        Lang::Rust => lex_rust(line, st),
        Lang::Json => lex_json(line),
        Lang::Toml => lex_toml(line),
        Lang::Python => lex_python(line, st),
        Lang::Markdown => Vec::new(), // markdown 用 span.rs 的结构化结果
        Lang::Plain => Vec::new(),
    }
}

// ---------------- Rust ----------------
fn lex_rust(line: &str, st: &mut State) -> Vec<TokenSpan> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;

    // 延续上一行的块注释 / raw string
    while i < b.len() {
        if st.raw_string > 0 {
            // 找 "# * (n-1) 结尾
            let hashes = (st.raw_string - 1) as usize;
            let needle = format!("\"{}", "#".repeat(hashes));
            if let Some(p) = line[i..].find(&needle) {
                let end = i + p + needle.len();
                push(&mut out, i, end, Token::Str);
                i = end;
                st.raw_string = 0;
                continue;
            } else {
                push(&mut out, i, b.len(), Token::Str);
                return out;
            }
        }
        if st.block_comment > 0 {
            // 处理嵌套
            let rest = &line[i..];
            let open = rest.find("/*");
            let close = rest.find("*/");
            match (open, close) {
                (Some(o), Some(c)) if o < c => {
                    push(&mut out, i, i + o + 2, Token::Comment);
                    st.block_comment += 1;
                    i += o + 2;
                }
                (_, Some(c)) => {
                    push(&mut out, i, i + c + 2, Token::Comment);
                    st.block_comment -= 1;
                    i += c + 2;
                }
                _ => {
                    push(&mut out, i, b.len(), Token::Comment);
                    return out;
                }
            }
            continue;
        }

        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                push(&mut out, i, b.len(), Token::Comment);
                return out;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                push(&mut out, i, i + 2, Token::Comment);
                st.block_comment += 1;
                i += 2;
            }
            b'"' => {
                let mut j = i + 1;
                while j < b.len() {
                    if b[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if b[j] == b'"' {
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                push(&mut out, i, j.min(b.len()), Token::Str);
                i = j.min(b.len());
            }
            b'r' if b.get(i + 1) == Some(&b'"') || (b.get(i + 1) == Some(&b'#')) => {
                // r"..." 或 r#"..."#
                let mut h = 0usize;
                let mut j = i + 1;
                while b.get(j) == Some(&b'#') {
                    h += 1;
                    j += 1;
                }
                if b.get(j) == Some(&b'"') {
                    let needle = format!("\"{}", "#".repeat(h));
                    if let Some(p) = line[j + 1..].find(&needle) {
                        let end = j + 1 + p + needle.len();
                        push(&mut out, i, end, Token::Str);
                        i = end;
                    } else {
                        push(&mut out, i, b.len(), Token::Str);
                        st.raw_string = h as u32 + 1;
                        i = b.len();
                    }
                } else {
                    // 普通标识符 r
                    let ch_end = ident_end(line, i);
                    emit_ident(&mut out, line, i, ch_end);
                    i = ch_end;
                }
            }
            b'\'' => {
                // 字符字面量 'a' 或生命周期 'a
                let mut j = i + 1;
                if b.get(j) == Some(&b'\\') {
                    j += 2;
                } else if j < b.len() {
                    j += line[j..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                }
                if b.get(j) == Some(&b'\'') {
                    j += 1;
                    push(&mut out, i, j, Token::Str);
                } else {
                    push(&mut out, i, j, Token::Literal);
                }
                i = j;
            }
            c if c.is_ascii_digit() => {
                let mut j = i;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'.') {
                    j += 1;
                }
                push(&mut out, i, j, Token::Num);
                i = j;
            }
            c if c == b'_' || c.is_ascii_alphabetic() => {
                let j = ident_end(line, i);
                emit_ident(&mut out, line, i, j);
                i = j;
            }
            _ => {
                let ch = line[i..].chars().next().unwrap();
                i += ch.len_utf8();
            }
        }
    }
    out
}

fn ident_end(line: &str, from: usize) -> usize {
    let mut it = line[from..].char_indices();
    let mut end = line.len();
    for (off, ch) in it.by_ref() {
        if !(ch.is_alphanumeric() || ch == '_') {
            end = from + off;
            break;
        }
    }
    end
}

fn emit_ident(out: &mut Vec<TokenSpan>, line: &str, start: usize, end: usize) {
    let word = &line[start..end];
    if RUST_KW.contains(&word) || PY_KW.contains(&word) {
        push(out, start, end, Token::Keyword);
    } else if word.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
        push(out, start, end, Token::Type);
    } else if line[end..].trim_start().starts_with('(') {
        push(out, start, end, Token::Function);
    } else if word == "true" || word == "false" || word == "None" {
        push(out, start, end, Token::Literal);
    }
}

// ---------------- JSON ----------------
fn lex_json(line: &str) -> Vec<TokenSpan> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let mut j = i + 1;
                while j < b.len() {
                    if b[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if b[j] == b'"' {
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                // 后面跟冒号 → 键名
                let is_key = line[j.min(b.len())..].trim_start().starts_with(':');
                push(&mut out, i, j.min(b.len()), if is_key { Token::Function } else { Token::Str });
                i = j.min(b.len());
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                push(&mut out, i, b.len(), Token::Comment);
                return out;
            }
            c if c.is_ascii_digit() || c == b'-' => {
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.' || b[j] == b'e' || b[j] == b'E' || b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                push(&mut out, i, j, Token::Num);
                i = j;
            }
            _ => i += 1,
        }
    }
    out
}

// ---------------- TOML ----------------
fn lex_toml(line: &str) -> Vec<TokenSpan> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    if trimmed.starts_with('#') {
        push(&mut out, indent, line.len(), Token::Comment);
        return out;
    }
    if trimmed.starts_with('[') {
        push(&mut out, indent, line.len(), Token::Type);
        return out;
    }
    let mut i = 0usize;
    while i < b.len() {
        match b[i] {
            b'#' => {
                push(&mut out, i, b.len(), Token::Comment);
                return out;
            }
            b'"' => {
                let mut j = i + 1;
                while j < b.len() && b[j] != b'"' {
                    j += 1;
                }
                let end = (j + 1).min(b.len());
                push(&mut out, i, end, Token::Str);
                i = end;
            }
            c if c.is_ascii_digit() => {
                let mut j = i;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b':' || b[j] == b'-') {
                    j += 1;
                }
                push(&mut out, i, j, Token::Num);
                i = j;
            }
            c if c == b'_' || c.is_ascii_alphabetic() => {
                let j = ident_end(line, i);
                let after = line[j..].trim_start();
                if after.starts_with('=') && !after.starts_with("==") {
                    push(&mut out, i, j, Token::Function);
                }
                i = j;
            }
            _ => i += 1,
        }
    }
    out
}

// ---------------- Python ----------------
fn lex_python(line: &str, st: &mut State) -> Vec<TokenSpan> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;

    if let Some(q) = st.triple_quote {
        let needle = format!("{0}{0}{0}", q as char);
        if let Some(p) = line.find(&needle) {
            push(&mut out, 0, p + 3, Token::Str);
            i = p + 3;
            st.triple_quote = None;
        } else {
            push(&mut out, 0, b.len(), Token::Str);
            return out;
        }
    }

    while i < b.len() {
        match b[i] {
            b'#' => {
                push(&mut out, i, b.len(), Token::Comment);
                return out;
            }
            q @ (b'\'' | b'"') => {
                let triple = b.get(i + 1) == Some(&q) && b.get(i + 2) == Some(&q);
                if triple {
                    let needle = format!("{0}{0}{0}", q as char);
                    if let Some(p) = line[i + 3..].find(&needle) {
                        let end = i + 3 + p + 3;
                        push(&mut out, i, end, Token::Str);
                        i = end;
                    } else {
                        push(&mut out, i, b.len(), Token::Str);
                        st.triple_quote = Some(q);
                        return out;
                    }
                } else {
                    let mut j = i + 1;
                    while j < b.len() {
                        if b[j] == b'\\' {
                            j += 2;
                            continue;
                        }
                        if b[j] == q {
                            j += 1;
                            break;
                        }
                        j += 1;
                    }
                    push(&mut out, i, j.min(b.len()), Token::Str);
                    i = j.min(b.len());
                }
            }
            c if c.is_ascii_digit() => {
                let mut j = i;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b'_') {
                    j += 1;
                }
                push(&mut out, i, j, Token::Num);
                i = j;
            }
            c if c == b'_' || c.is_ascii_alphabetic() => {
                let j = ident_end(line, i);
                emit_ident(&mut out, line, i, j);
                i = j;
            }
            _ => {
                let ch = line[i..].chars().next().unwrap();
                i += ch.len_utf8();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &str, lang: Lang, st: &mut State) -> Vec<(String, Token)> {
        lex_line(lang, line, st)
            .into_iter()
            .map(|(r, t)| (line[r].to_string(), t))
            .collect()
    }

    #[test]
    fn rust_nested_block_comment() {
        let mut st = State::default();
        let a = lex_line(Lang::Rust, "/* 外层 /* 内层 */ 还在外层 */", &mut st);
        assert!(a.iter().all(|(_, t)| *t == Token::Comment), "整行都应是注释");
        assert_eq!(st.block_comment, 0, "嵌套应正确闭合");
        assert_eq!(a.last().unwrap().0.end, "/* 外层 /* 内层 */ 还在外层 */".len());
    }

    #[test]
    fn rust_block_comment_spans_lines() {
        let mut st = State::default();
        let a = lex_line(Lang::Rust, "let x = 1; /* 开始", &mut st);
        assert_eq!(st.block_comment, 1);
        assert!(a.iter().any(|(_, t)| *t == Token::Comment));
        let b = lex_line(Lang::Rust, "仍然是注释 */ let y = 2;", &mut st);
        assert_eq!(st.block_comment, 0);
        assert_eq!(b[0].1, Token::Comment);
    }

    #[test]
    fn rust_raw_string() {
        let mut st = State::default();
        let line = r####"let s = r#"原文 "带引号" 也行"#;"####;
        let a = texts(line, Lang::Rust, &mut st);
        assert!(a.iter().any(|(t, k)| k == &Token::Str && t.contains("原文")));
        assert_eq!(st.raw_string, 0, "raw string 应在本行闭合");
    }

    #[test]
    fn rust_raw_string_multiline() {
        let mut st = State::default();
        lex_line(Lang::Rust, r####"let s = r#"未闭合"####, &mut st);
        assert!(st.raw_string > 0);
        lex_line(Lang::Rust, r####"第二行 结束"#;"####, &mut st);
        assert_eq!(st.raw_string, 0);
    }

    #[test]
    fn python_triple_quote_spans_lines() {
        let mut st = State::default();
        let a = texts("s = \"\"\"第一行", Lang::Python, &mut st);
        assert_eq!(st.triple_quote, Some(b'"'));
        assert!(a.iter().any(|(_, k)| k == &Token::Str));
        lex_line(Lang::Python, "第二行\"\"\"", &mut st);
        assert_eq!(st.triple_quote, None);
    }

    #[test]
    fn json_key_vs_string() {
        let a = texts(r#"{"name": "值", "n": 12}"#, Lang::Json, &mut State::default());
        assert!(a.iter().any(|(t, k)| t == "\"name\"" && *k == Token::Function), "键名应单独着色");
        assert!(a.iter().any(|(t, k)| t == "\"值\"" && *k == Token::Str));
        assert!(a.iter().any(|(t, k)| t == "12" && *k == Token::Num));
    }

    #[test]
    fn toml_table_header_and_key() {
        let a = texts("[package]", Lang::Toml, &mut State::default());
        assert_eq!(a[0].1, Token::Type);
        let b = texts("name = \"orditex\" # 注释", Lang::Toml, &mut State::default());
        assert!(b.iter().any(|(t, k)| t == "name" && *k == Token::Function));
        assert!(b.iter().any(|(t, k)| *k == Token::Comment && t.contains("注释")));
    }

    #[test]
    fn rust_keyword_and_fn() {
        let a = texts("pub fn main() {", Lang::Rust, &mut State::default());
        assert!(a.iter().any(|(t, k)| t == "pub" && *k == Token::Keyword));
        assert!(a.iter().any(|(t, k)| t == "fn" && *k == Token::Keyword));
        assert!(a.iter().any(|(t, k)| t == "main" && *k == Token::Function));
    }

    #[test]
    fn fence_tag_maps_to_lang() {
        assert_eq!(Lang::from_fence("rust"), Lang::Rust);
        assert_eq!(Lang::from_fence("py"), Lang::Python);
        assert_eq!(Lang::from_fence("unknown"), Lang::Plain);
        assert_eq!(Lang::from_path("a.rs"), Lang::Rust);
        assert_eq!(Lang::from_path("a.md"), Lang::Markdown);
    }
}

