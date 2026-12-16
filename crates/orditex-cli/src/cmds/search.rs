//! 检索组（2 条）：search（L0）/ replace（L2，默认先 dry-run）。
//!
//! 只读文件、不做索引（索引是 P4 的事）；`--regex` 用本 crate 的 `regex_lite`。

use std::path::Path;

use orditex_core::CommandId;
use orditex_store::encoding;
use serde_json::json;

use crate::args::Args;
use crate::ctx::{self, Session};
use crate::out::{Fail, Outcome, Res};
use crate::regex_lite::{find_literal, Match, Regex};

/// 打开一篇正文（按工程里的编码检测解码）。
fn read_text(abs: &Path) -> Option<String> {
    if let Ok(md) = std::fs::metadata(abs) {
        if md.len() > ctx::CHUNK_THRESHOLD {
            return None;
        }
    }
    let bytes = orditex_store::util::read_bytes(abs).ok()?;
    Some(encoding::decode(&bytes).text)
}

pub fn search(_id: CommandId, args: &Args) -> Res<Outcome> {
    let query = args
        .positional(0)
        .or_else(|| args.get("query"))
        .ok_or_else(|| Fail::general("缺少 <query> 参数"))?
        .to_string();
    if query.is_empty() {
        return Err(Fail::general("查询串不能为空"));
    }
    let root = match args.get("root") {
        Some(r) => ctx::absolute(Path::new(r)),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.is_dir() {
        return Err(Fail::not_found(format!("搜索根目录不存在: {}", root.display())));
    }
    let limit = args.usize_of("limit")?.unwrap_or(200);
    let context = args.usize_of("context")?.unwrap_or(0);
    let use_regex = args.bool_of("regex").unwrap_or(false);
    let re = if use_regex {
        Some(Regex::new(&query).map_err(|e| Fail::general(format!("--regex 不合法: {e}")))?)
    } else {
        None
    };

    let mut hits: Vec<serde_json::Value> = Vec::new();
    let mut files = 0usize;
    let mut skipped = 0usize;
    'outer: for (path, _) in ctx::walk_docs(&root) {
        let Some(text) = read_text(&path) else {
            skipped += 1;
            continue;
        };
        let ms: Vec<Match> = match &re {
            Some(r) => {
            let hits = r.find_iter(&text, limit);
            // 步数预算用完 = 这份正则在这段文本上回溯爆炸，结果**不可信**。
            // 必须报到 stderr，不能当成"没命中"。
            if r.exhausted() {
                crate::out::diag(&format!(
                    "警告：正则在这段文本上回溯过多（已放弃）。请改用更具体的模式或 --literal。\n"
                ));
            }
            hits
        }
            None => find_literal(&text, &query, limit),
        };
        if ms.is_empty() {
            continue;
        }
        files += 1;
        let rel = ctx::rel_of(&root, &path).unwrap_or_else(|| path.display().to_string());
        for m in ms {
            let (line, col) = line_col(&text, m.start);
            let line_text = line_at(&text, line);
            let mut hit = json!({
                "path": rel,
                "line": line,
                "col": col,
                "byte": m.start,
                "len": m.end.saturating_sub(m.start),
                "text": line_text,
                "match": text[m.start..m.end.min(text.len())].to_string(),
            });
            if context > 0 {
                let before: Vec<&str> = lines_around(&text, line, context, true);
                let after: Vec<&str> = lines_around(&text, line, context, false);
                hit["before"] = json!(before);
                hit["after"] = json!(after);
            }
            hits.push(hit);
            if hits.len() >= limit {
                break 'outer;
            }
        }
    }

    let data = json!({
        "query": query,
        "root": root.display().to_string(),
        "regex": use_regex,
        "files": files,
        "count": hits.len(),
        "skipped_large": skipped,
        "hits": hits,
    });
    let mut human = String::new();
    for h in data["hits"].as_array().cloned().unwrap_or_default() {
        human.push_str(&format!(
            "{}:{}:{}: {}\n",
            h["path"].as_str().unwrap_or("?"),
            h["line"],
            h["col"],
            h["text"].as_str().unwrap_or("")
        ));
    }
    if human.is_empty() {
        human.push_str(&format!("（没有命中 {}）\n", query));
    }
    Ok(Outcome::new(data).human(human))
}

pub fn replace(id: CommandId, args: &Args) -> Res<Outcome> {
    let query = args
        .positional(0)
        .or_else(|| args.get("query"))
        .ok_or_else(|| Fail::general("缺少 <query> 参数"))?
        .to_string();
    if query.is_empty() {
        return Err(Fail::general("查询串不能为空"));
    }
    let new_text = args.require_text("text")?;
    let root = match args.get("root") {
        Some(r) => ctx::absolute(Path::new(r)),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.is_dir() {
        return Err(Fail::not_found(format!("搜索根目录不存在: {}", root.display())));
    }
    let dry = args.bool_of("dry-run").unwrap_or(false);
    if !dry && !args.bool_of("yes").unwrap_or(false) {
        return Err(Fail::general(
            "replace 是不可逆命令（L2）：先 --dry-run 看范围，确认后加 --yes 再执行",
        ));
    }
    let s = Session::new(root.clone(), id, args)?;
    let mut changes: Vec<serde_json::Value> = Vec::new();
    let mut total = 0usize;
    for (path, _) in ctx::walk_docs(&root) {
        let Some(text) = read_text(&path) else { continue };
        let count = text.matches(&query).count();
        if count == 0 {
            continue;
        }
        let replaced = text.replace(&query, &new_text);
        let d = s.doc_abs(path.clone())?;
        let report = s.apply(&d, &replaced, Some(&query))?;
        total += count;
        changes.push(json!({
            "path": d.label(),
            "count": count,
            "hash_before": ctx::hex(report.before),
            "hash_after": ctx::hex(report.after),
            "snapshot": report.snapshot,
        }));
    }
    let data = json!({
        "query": query,
        "replacement": new_text,
        "root": root.display().to_string(),
        "dry_run": dry,
        "files": changes.len(),
        "matches": total,
        "changes": changes,
    });
    let human = if changes.is_empty() {
        format!("（没有命中 {}，未改动）\n", data["query"])
    } else {
        format!(
            "replace  {}{}  {} 个文件 / {} 处\n",
            if dry { "[dry-run] " } else { "" },
            data["query"],
            changes.len(),
            total
        )
    };
    Ok(Outcome::new(data).human(human))
}

fn line_col(text: &str, byte: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for (i, ch) in text.char_indices() {
        if i >= byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn line_at(text: &str, line: usize) -> String {
    text.lines()
        .nth(line.saturating_sub(1))
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

fn lines_around(text: &str, line: usize, n: usize, before: bool) -> Vec<&str> {
    let all: Vec<&str> = text.lines().collect();
    if before {
        let from = line.saturating_sub(n + 1);
        let to = line.saturating_sub(1).min(all.len());
        all.get(from..to).map(|s| s.to_vec()).unwrap_or_default()
    } else {
        let from = line.min(all.len());
        let to = (line + n).min(all.len());
        all.get(from..to).map(|s| s.to_vec()).unwrap_or_default()
    }
}