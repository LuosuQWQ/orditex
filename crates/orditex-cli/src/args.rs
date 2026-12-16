//! 手写参数解析（不引 clap：依赖链短、编译快、错误信息可控）。
//!
//! 支持 `--flag value`、`--flag=value`、`--bool`、`--bool false`、`-h`、`-V`。
//! 位置参数按 `spec::positionals` 绑定到命令 schema 里的参数名。

use std::collections::BTreeMap;

use crate::out::{Fail, Res};

/// 无值布尔旗标（出现即为 true）。
pub const BOOL_FLAGS: &[&str] = &[
    "json",
    "yes",
    "dry-run",
    "regex",
    "pretty",
    "quiet",
    "once",
    "allow-large",
    "version",
    "force",
    "as-new-name",
    "no-front-matter",
    "no-subheadings",
    "all",
    "ignore-case",
    "count-only",
    "include-orditex",
    "strict",
    // F-30 saved.add：保存搜索的可选布尔旗标（出现即 true；--flag=false 也认）
    "case-sensitive",
    "whole-word",
];

/// 可带显式 `true|false` 的布尔参数（schema 里 kind=bool）。
pub const VALUE_BOOL_FLAGS: &[&str] = &["on"];

fn normalize(name: &str) -> String {
    name.trim_start_matches('-').replace('_', "-").to_ascii_lowercase()
}

fn is_boolish(v: &str) -> bool {
    matches!(
        v.to_ascii_lowercase().as_str(),
        "true" | "false" | "1" | "0" | "yes" | "no" | "on" | "off"
    )
}

fn truthy(v: &str) -> bool {
    !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no" | "off")
}

#[derive(Debug, Clone, Default)]
pub struct Args {
    /// 命令 id（`doc.patch` 这样的小写点分串）；空串表示只给了全局旗标。
    pub cmd: String,
    pub flags: BTreeMap<String, Vec<String>>,
    pub positionals: Vec<String>,
    pub help: bool,
    pub version: bool,
    pub json: bool,
}

impl Args {
    pub fn parse(argv: &[String]) -> Res<Args> {
        let mut a = Args::default();
        let mut i = 0usize;
        while i < argv.len() {
            let tok = argv[i].clone();
            i += 1;
            if tok == "--" {
                // 之后全是位置参数
                while i < argv.len() {
                    a.positionals.push(argv[i].clone());
                    i += 1;
                }
                break;
            }
            if tok == "-" {
                a.positionals.push(tok);
                continue;
            }
            if let Some(rest) = tok.strip_prefix("--") {
                let (raw_name, inline) = match rest.split_once('=') {
                    Some((n, v)) => (n.to_string(), Some(v.to_string())),
                    None => (rest.to_string(), None),
                };
                let name = normalize(&raw_name);
                if name.is_empty() {
                    return Err(Fail::general("空旗标 `--`"));
                }
                let value = if let Some(v) = inline {
                    v
                } else if BOOL_FLAGS.contains(&name.as_str()) || name == "help" {
                    "true".to_string()
                } else if VALUE_BOOL_FLAGS.contains(&name.as_str()) {
                    match argv.get(i) {
                        Some(n) if is_boolish(n) => {
                            i += 1;
                            n.clone()
                        }
                        _ => "true".to_string(),
                    }
                } else {
                    let Some(n) = argv.get(i) else {
                        return Err(Fail::general(format!("--{name} 缺少值")));
                    };
                    if n.starts_with("--") {
                        return Err(Fail::general(format!("--{name} 缺少值")));
                    }
                    i += 1;
                    n.clone()
                };
                if name == "help" {
                    a.help = true;
                }
                if name == "version" {
                    a.version = true;
                }
                if name == "json" {
                    a.json = truthy(&value);
                }
                a.flags.entry(name).or_default().push(value);
                continue;
            }
            if tok.starts_with('-') && tok.len() > 1 {
                match tok.as_str() {
                    "-h" => a.help = true,
                    "-V" => a.version = true,
                    other => return Err(Fail::general(format!("未知短旗标 {other}"))),
                }
                continue;
            }
            if a.cmd.is_empty() {
                a.cmd = tok;
            } else {
                a.positionals.push(tok);
            }
        }
        Ok(a)
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.contains_key(&normalize(name))
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(&normalize(name)).and_then(|v| v.last()).map(|s| s.as_str())
    }

    pub fn bool_of(&self, name: &str) -> Option<bool> {
        self.get(name).map(truthy)
    }

    pub fn usize_of(&self, name: &str) -> Res<Option<usize>> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v
                .trim()
                .parse::<usize>()
                .map(Some)
                .map_err(|_| Fail::general(format!("--{} 需要整数，收到 {v:?}", normalize(name)))),
        }
    }

    pub fn require_usize(&self, name: &str) -> Res<usize> {
        match self.usize_of(name)? {
            Some(v) => Ok(v),
            None => Err(Fail::general(format!("缺少 --{}", normalize(name)))),
        }
    }

    pub fn require(&self, name: &str) -> Res<&str> {
        self.get(name)
            .ok_or_else(|| Fail::general(format!("缺少参数 --{}", normalize(name))))
    }

    pub fn positional(&self, i: usize) -> Option<&str> {
        self.positionals.get(i).map(|s| s.as_str())
    }

    /// 取文本参数；值为 `-` 时从 stdin 读入（管道友好）。
    pub fn text_of(&self, name: &str) -> Res<Option<String>> {
        match self.get(name) {
            None => Ok(None),
            Some("-") => Ok(Some(read_stdin()?)),
            Some(v) => Ok(Some(v.to_string())),
        }
    }

    pub fn require_text(&self, name: &str) -> Res<String> {
        match self.text_of(name)? {
            Some(v) => Ok(v),
            None => Err(Fail::general(format!("缺少参数 --{}", normalize(name)))),
        }
    }
}

/// 从 stdin 读全量文本（`-` 语义）。
pub fn read_stdin() -> Res<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::io::stdin()
        .read_to_end(&mut buf)
        .map_err(|e| Fail::general(format!("读 stdin 失败: {e}")))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_flags_and_positionals() {
        let a = Args::parse(&v(&["doc.patch", "f.md", "--range", "L1:1-L1:2", "--text=X", "--yes"]))
            .unwrap();
        assert_eq!(a.cmd, "doc.patch");
        assert_eq!(a.positional(0), Some("f.md"));
        assert_eq!(a.get("range"), Some("L1:1-L1:2"));
        assert_eq!(a.get("text"), Some("X"));
        assert!(a.has("yes"));
        assert!(a.bool_of("yes").unwrap());
    }

    #[test]
    fn underscore_equals_dash() {
        let a = Args::parse(&v(&["doc.write", "f.md", "--expect_hash", "abcd"])).unwrap();
        assert_eq!(a.get("expect-hash"), Some("abcd"));
    }

    #[test]
    fn unknown_short_flag_is_error() {
        assert!(Args::parse(&v(&["doc.read", "-x"])).is_err());
    }

    #[test]
    fn missing_value_is_error() {
        assert!(Args::parse(&v(&["doc.read", "--range"])).is_err());
    }

    #[test]
    fn bool_flag_does_not_swallow_positional() {
        let a = Args::parse(&v(&["node.favorite", "f.md", "--on", "false"])).unwrap();
        assert_eq!(a.get("on"), Some("false"));
        assert_eq!(a.positional(0), Some("f.md"));
    }
}