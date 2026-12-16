//! F-30 表外 CLI 命令：保存的搜索 / 收藏文档（`saved.*` / `saved.favorite.*`）。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`），与 `trash.*` / `stats.*` / `replace.*` / `mentions.*` /
//! `health.*` 一样由 `lib::run_inner` 直接路由。**业务与校验全部在 `orditex_index::saved`**：
//! 这里只做「参数 → `SavedStore` 调用 → JSON/人读输出」，不复制名称/路径/条件/冲突校验。
//!
//! 存储：`<工程>/.orditex/saved-searches.json` + `<工程>/.orditex/favorites.json`（与 GUI 同一份文件、
//! 同一套语义：坏文件先回退为空并告警，下一次写入先原样备份为 `*.json.bak` 再原子重建）。
//!
//! 命令（规范名）：
//! - `saved.list` / `saved.add` / `saved.remove` / `saved.rename` / `saved.run`：保存的搜索；
//! - `saved.favorite.list` / `.add` / `.remove` / `.toggle`：收藏文档；
//! - `saved`（或 `saved --help`）：本组帮助。
//! 别名：`saved.search.*` / `saved.searches.*`、`saved.favorites.*` / `saved.fav.*`、
//! `favorite.*` / `favorites.*`，以及下划线写法（`saved_add`、`saved_favorite_toggle`）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use orditex_core::ErrCode;
use orditex_index::saved::{
    resolve_favorite, FavoriteDoc, FavoriteState, SavedError, SavedQuery, SavedSearch, SavedSort, SavedStore,
    FAVORITES_FILE, SAVED_SEARCHES_FILE,
};
use orditex_index::{Index, Scope};
use serde_json::{json, Value};

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名；`saved` 是本组帮助入口）。
pub const EXTRA_COMMANDS: &[&str] = &[
    "saved",
    "saved.list",
    "saved.add",
    "saved.remove",
    "saved.rename",
    "saved.run",
    "saved.favorite.list",
    "saved.favorite.add",
    "saved.favorite.remove",
    "saved.favorite.toggle",
];

/// 规范名（允许下划线与常见别名）；不是本组命令返回 None。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    let mapped: &str = match dotted.as_str() {
        "saved.search.list" | "saved.searches.list" => "saved.list",
        "saved.search.add" | "saved.searches.add" => "saved.add",
        "saved.search.remove" | "saved.searches.remove" | "saved.search.delete" | "saved.delete" => "saved.remove",
        "saved.search.rename" | "saved.searches.rename" => "saved.rename",
        "saved.search.run" | "saved.searches.run" | "saved.exec" => "saved.run",
        "saved.favorites.list" | "saved.fav.list" | "favorite.list" | "favorites.list" => "saved.favorite.list",
        "saved.favorites.add" | "saved.fav.add" | "favorite.add" | "favorites.add" => "saved.favorite.add",
        "saved.favorites.remove" | "saved.fav.remove" | "favorite.remove" | "favorites.remove"
        | "saved.favorites.delete" | "saved.fav.delete" | "favorites.delete" => "saved.favorite.remove",
        "saved.favorites.toggle" | "saved.fav.toggle" | "favorite.toggle" | "favorites.toggle" => "saved.favorite.toggle",
        "saved.search" | "saved.searches" => "saved",
        other => other,
    };
    EXTRA_COMMANDS.iter().copied().find(|c| *c == mapped)
}

// ---------------------------------------------------------------- 工程定位 / 载入 / 错误

/// `--dir <工程目录>` 或当前目录往上找 `.orditex/project.json`；必须真有工程（否则退出码 2）。
fn project_root(args: &Args) -> Res<PathBuf> {
    let root = match args.get("dir") {
        Some(d) => ctx::find_root(&ctx::absolute(Path::new(d))),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json）；先用 `orditex-cli proj.new --dir <目录>` 建工程，或用 --dir 指定",
            root.display()
        )));
    }
    Ok(root)
}

struct Loaded {
    root: PathBuf,
    store: SavedStore,
    /// 载入时的全部警告（人话，中文）。坏文件回退/语义清洗都会在这里。
    warnings: Vec<String>,
    /// 载入时是否有文件处于「坏了，下次写该文件会先备份再重建」状态。
    damaged: bool,
}

fn load(args: &Args) -> Res<Loaded> {
    let root = project_root(args)?;
    let store = SavedStore::load(&root);
    let warnings: Vec<String> = store.warnings().iter().map(|w| w.describe(true)).collect();
    let damaged = store.is_damaged();
    Ok(Loaded { root, store, warnings, damaged })
}

/// 把 `SavedError` 映射成 CLI 失败：NotFound→2；重名/重复条件→7（conflict）；超限→8；其余→1。
fn attach_warnings(mut f: Fail, warnings: &[String]) -> Fail {
    if !warnings.is_empty() {
        f.message = format!("{}；加载时警告：{}", f.message, warnings.join("；"));
        if let Some(obj) = f.data.as_object_mut() {
            obj.insert("warnings".into(), json!(warnings));
        }
    }
    f
}

fn fail_saved(e: SavedError, warnings: &[String]) -> Fail {
    let code = match &e {
        SavedError::NotFound { .. } | SavedError::TargetMissing { .. } => ErrCode::NotFound,
        SavedError::DuplicateName { .. } | SavedError::DuplicateQuery { .. } => ErrCode::Conflict,
        SavedError::TooMany { .. } => ErrCode::OutOfRange,
        _ => ErrCode::General,
    };
    attach_warnings(Fail::new(code, e.explain(true)), warnings)
}

fn missing_arg(cmd: &str, what: &str) -> Fail {
    Fail::general(format!("缺少 {what}（{cmd} --help 看用法）"))
}

fn rel(name: &str) -> String {
    format!(".orditex/{name}")
}

fn backup_rel(name: &str) -> String {
    format!(".orditex/{name}.bak")
}

/// 用户给的路径：如果是工程内的绝对路径，换成工程内相对路径（只是便利；合法性仍由领域层校验）。
fn project_rel(root: &Path, raw: &str) -> String {
    let p = Path::new(raw);
    if p.is_absolute() {
        let abs = ctx::absolute(p);
        if let Some(r) = ctx::rel_of(root, &abs) {
            return r;
        }
    }
    raw.to_string()
}

fn parse_sort(args: &Args) -> Res<SavedSort> {
    match args.get("sort").unwrap_or("created") {
        "created" | "added" | "time" => Ok(SavedSort::Created),
        "name" => Ok(SavedSort::Name),
        other => Err(Fail::general(format!("--sort 只支持 created 或 name，收到 {other:?}"))),
    }
}

fn sort_name(s: SavedSort) -> &'static str {
    match s {
        SavedSort::Created => "created",
        SavedSort::Name => "name",
    }
}

/// 人读的条件摘要（与 GUI 行 tooltip 同口径）。
fn describe_query(q: &SavedQuery) -> String {
    let mut bits: Vec<String> = Vec::new();
    bits.push(if q.case_sensitive { "区分大小写".into() } else { "不区分大小写".into() });
    if q.whole_word {
        bits.push("全词".into());
    }
    match &q.scope {
        Scope::Project => bits.push("全库".into()),
        Scope::File(p) => bits.push(format!("单篇：{p}")),
    }
    bits.push(format!("上限={}", q.limit));
    bits.join(" · ")
}

fn print_warnings(human: &mut String, warnings: &[String]) {
    for w in warnings {
        human.push_str(&format!("注意：{w}\n"));
    }
}

fn repair_note(human: &mut String, repaired: bool, file: &str) {
    if repaired {
        human.push_str(&format!("（原 {file} 损坏，已备份到 {} 后重建）\n", backup_rel(file)));
    }
}

// ---------------------------------------------------------------- 分发

pub fn dispatch(cmd: &str, args: &Args) -> Res<Outcome> {
    match cmd {
        "saved" => Ok(Outcome::new(json!({
            "group": "saved",
            "commands": EXTRA_COMMANDS.iter().copied().filter(|c| *c != "saved").collect::<Vec<_>>(),
        }))
        .human(help("saved"))),
        "saved.list" => list_searches(args),
        "saved.add" => add_search(args),
        "saved.remove" => remove_search(args),
        "saved.rename" => rename_search(args),
        "saved.run" => run_search(args),
        "saved.favorite.list" => list_favorites(args),
        "saved.favorite.add" => add_favorite(args),
        "saved.favorite.remove" => remove_favorite(args),
        "saved.favorite.toggle" => toggle_favorite(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

// ---------------------------------------------------------------- 保存的搜索：list / add / remove / rename

fn list_searches(args: &Args) -> Res<Outcome> {
    let Loaded { root, store, warnings, damaged } = load(args)?;
    let sort = parse_sort(args)?;
    let rows: Vec<&SavedSearch> = store.list_searches(sort);
    let searches: Vec<SavedSearch> = rows.iter().map(|s| (*s).clone()).collect();
    let count = searches.len();
    let next_id = store.searches().next_id;
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(SAVED_SEARCHES_FILE),
        "sort": sort_name(sort),
        "count": count,
        "next_id": next_id,
        "searches": searches,
        "damaged": damaged,
        "warnings": warnings.clone(),
    });
    let mut human = format!("保存的搜索  共 {count} 条\n");
    if rows.is_empty() {
        human.push_str("  （空）用 `orditex-cli saved.add <name> <query>` 添加第一条\n");
    }
    for s in &rows {
        human.push_str(&format!("  {}  {}  「{}」  {}\n", s.id, s.name, s.query.text, describe_query(&s.query)));
    }
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn add_search(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let cmd = "saved.add";
    // 位置参数：<name> <query>；也可用 --name / --query。只给 --name 时第一个位置参数当 query。
    let (name, text) = match args.get("name") {
        Some(n) => {
            let q = args.get("query").or_else(|| args.positional(0));
            let Some(q) = q else {
                return Err(missing_arg(cmd, "<query> 参数或 --query"));
            };
            (n.to_string(), q.to_string())
        }
        None => {
            let Some(n) = args.positional(0) else {
                return Err(missing_arg(cmd, "<name> 参数"));
            };
            let q = args.get("query").or_else(|| args.positional(1));
            let Some(q) = q else {
                return Err(missing_arg(cmd, "<query> 参数"));
            };
            (n.to_string(), q.to_string())
        }
    };
    let mut sq = SavedQuery::new(text);
    sq.case_sensitive = args.bool_of("case-sensitive").unwrap_or(false);
    sq.whole_word = args.bool_of("whole-word").unwrap_or(false);
    sq.limit = args.usize_of("limit")?.unwrap_or(orditex_index::DEFAULT_LIMIT);
    if let Some(raw) = args.get("file") {
        if raw.trim().is_empty() {
            return Err(Fail::general("--file 需要工程内相对路径（不能为空）"));
        }
        sq.scope = Scope::File(project_rel(&root, raw));
    }
    let damaged_before = store.searches_damaged();
    let added = store.add_search(&name, &sq).map_err(|e| fail_saved(e, &warnings))?;
    let repaired = damaged_before && !store.searches_damaged();
    let count = store.searches().len();
    let backup = if repaired { Some(backup_rel(SAVED_SEARCHES_FILE)) } else { None };
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(SAVED_SEARCHES_FILE),
        "id": added.id.clone(),
        "name": added.name.clone(),
        "search": added.clone(),
        "query": added.query.clone(),
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": backup,
        "warnings": warnings.clone(),
    });
    let mut human = format!(
        "已保存搜索：{}  {}  「{}」  {}\n",
        data["search"]["id"].as_str().unwrap_or("?"),
        data["search"]["name"].as_str().unwrap_or("?"),
        data["search"]["query"]["text"].as_str().unwrap_or("?"),
        describe_query(&sq)
    );
    repair_note(&mut human, repaired, SAVED_SEARCHES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn remove_search(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let id = args
        .positional(0)
        .or_else(|| args.get("id"))
        .ok_or_else(|| missing_arg("saved.remove", "<id> 参数（如 ss-0001）"))?
        .to_string();
    let damaged_before = store.searches_damaged();
    let removed = store.remove_search(&id).map_err(|e| fail_saved(e, &warnings))?;
    let repaired = damaged_before && !store.searches_damaged();
    let count = store.searches().len();
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(SAVED_SEARCHES_FILE),
        "id": removed.id.clone(),
        "name": removed.name.clone(),
        "removed": removed.clone(),
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": if repaired { Some(backup_rel(SAVED_SEARCHES_FILE)) } else { None },
        "warnings": warnings.clone(),
    });
    let mut human = format!("已删除保存的搜索：{}  {}\n", removed.id, removed.name);
    repair_note(&mut human, repaired, SAVED_SEARCHES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn rename_search(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let cmd = "saved.rename";
    // `saved.rename <id> <new-name>`；也认 `--id <id> <new-name>` / `--id <id> --name <new-name>`。
    let (id, new_name) = if let Some(id) = args.get("id") {
        let Some(n) = args.positional(0).or_else(|| args.get("name")) else {
            return Err(missing_arg(cmd, "<new-name> 参数或 --name"));
        };
        (id.to_string(), n.to_string())
    } else {
        let Some(id) = args.positional(0) else {
            return Err(missing_arg(cmd, "<id> 参数（如 ss-0001）"));
        };
        let Some(n) = args.positional(1).or_else(|| args.get("name")) else {
            return Err(missing_arg(cmd, "<new-name> 参数"));
        };
        (id.to_string(), n.to_string())
    };
    let damaged_before = store.searches_damaged();
    let updated = store.rename_search(&id, &new_name).map_err(|e| fail_saved(e, &warnings))?;
    let repaired = damaged_before && !store.searches_damaged();
    let count = store.searches().len();
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(SAVED_SEARCHES_FILE),
        "id": updated.id.clone(),
        "name": updated.name.clone(),
        "search": updated.clone(),
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": if repaired { Some(backup_rel(SAVED_SEARCHES_FILE)) } else { None },
        "warnings": warnings.clone(),
    });
    let mut human = format!("已重命名：{} → {}\n", updated.id, updated.name);
    repair_note(&mut human, repaired, SAVED_SEARCHES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- 保存的搜索：run（Index::search）

fn make_hit(rel: &str, line: usize, col: usize, off: usize, len: usize, text: &str, shown_line: &str) -> Value {
    let end = off.saturating_add(len).min(text.len());
    let m = if off <= end { &text[off..end] } else { "" };
    json!({
        "path": rel,
        "line": line,
        "col": col,
        "byte": off,
        "len": len,
        "text": shown_line,
        "match": m,
    })
}

/// `SearchOutcome` → 与既有 `search` 命令同字段的命中列表：每处命中一条
/// `{path,line,col,byte,len,text,match}`（path 为工程内相对路径、`/` 分隔；byte 为文件 UTF-8 字节偏移）。
fn collect_hits(root: &Path, outcome: &orditex_index::SearchOutcome) -> Vec<Value> {
    let mut cache: HashMap<String, Option<(String, Vec<usize>)>> = HashMap::new();
    let mut rows: Vec<(String, usize, Value)> = Vec::new();
    for h in &outcome.hits {
        let relp = h.path.replace('\\', "/");
        let entry = cache.entry(relp.clone()).or_insert_with(|| {
            let abs = root.join(relp.replace('/', std::path::MAIN_SEPARATOR_STR));
            let (text, _) = orditex_index::scan::read_text(&abs, 4 << 20)?;
            let mut line_starts = vec![0usize];
            for (i, b) in text.bytes().enumerate() {
                if b == b'\n' {
                    line_starts.push(i + 1);
                }
            }
            Some((text, line_starts))
        });
        let Some((text, line_starts)) = entry.as_ref() else {
            continue; // 命中之后文件被删/读不出：跳过这一条，不挡其余结果
        };
        let Some(line_idx) = h.line.checked_sub(1) else { continue };
        let Some(&ls) = line_starts.get(line_idx) else { continue };
        let le = text[ls..].find('\n').map(|i| ls + i).unwrap_or(text.len());
        let raw_line = &text[ls..le];
        let shown = raw_line.trim_end_matches('\r');
        let col0 = h.col.saturating_sub(1);
        let byte_in = raw_line.char_indices().nth(col0).map(|(i, _)| i).unwrap_or(raw_line.len());
        let first = ls + byte_in;
        if first > text.len() {
            continue;
        }
        if h.ranges.is_empty() {
            rows.push((relp.clone(), first, make_hit(&relp, h.line, h.col, first, 0, text, shown)));
            continue;
        }
        // preview 可能去掉了行首空白或开了窗口；ranges 相对 preview，用第一处命中的文件偏移反推 preview 起点。
        let base = first.saturating_sub(h.ranges[0].start);
        for r in &h.ranges {
            if r.is_empty() {
                continue;
            }
            let off = base.saturating_add(r.start);
            if off < ls || off + r.len() > le {
                continue; // 不把越界偏移交给调用方
            }
            let col = text[ls..off].chars().count() + 1;
            rows.push((relp.clone(), off, make_hit(&relp, h.line, col, off, r.len(), text, shown)));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

fn run_search(args: &Args) -> Res<Outcome> {
    let Loaded { root, store, warnings, damaged } = load(args)?;
    let id = args
        .positional(0)
        .or_else(|| args.get("id"))
        .ok_or_else(|| missing_arg("saved.run", "<id> 参数（如 ss-0001）"))?
        .to_string();
    let Some(search) = store.get_search(&id).cloned() else {
        return Err(fail_saved(SavedError::NotFound { id }, &warnings));
    };
    let idx = Index::open(&root).map_err(Fail::from)?;
    let outcome = idx.search(&search.query.to_search_query()).map_err(Fail::from)?;
    let hits = collect_hits(&root, &outcome);
    let mut files: Vec<&str> = Vec::new();
    for h in &hits {
        if let Some(p) = h["path"].as_str() {
            if !files.contains(&p) {
                files.push(p);
            }
        }
    }
    let count = hits.len();
    let file_count = files.len();
    let data = json!({
        "root": root.display().to_string(),
        "id": search.id,
        "name": search.name,
        "query": search.query.text,
        "saved_query": search.query,
        "regex": false,
        "files": file_count,
        "count": count,
        "truncated": outcome.truncated,
        "docs_scanned": outcome.docs_scanned,
        "total_docs": outcome.total_docs,
        "candidate_docs": outcome.candidate_docs,
        "elapsed_us": outcome.elapsed_us,
        "hits": hits,
        "damaged": damaged,
        "warnings": warnings.clone(),
    });
    let mut human = format!(
        "saved.run  {}  {}  「{}」  {}\n",
        search.id, search.name, search.query.text, describe_query(&search.query)
    );
    if count == 0 {
        human.push_str(&format!("（没有命中「{}」）\n", search.query.text));
    } else {
        for h in data["hits"].as_array().cloned().unwrap_or_default() {
            human.push_str(&format!(
                "{}:{}:{}: {}\n",
                h["path"].as_str().unwrap_or("?"),
                h["line"],
                h["col"],
                h["text"].as_str().unwrap_or("")
            ));
        }
        human.push_str(&format!(
            "共 {} 处 / {} 个文件 · 扫了 {} 篇 · 用时 {:.1} ms{}\n",
            count,
            file_count,
            outcome.docs_scanned,
            outcome.elapsed_us as f64 / 1000.0,
            if outcome.truncated { " · 已截断" } else { "" }
        ));
    }
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- 收藏：list / add / remove / toggle

/// 一条收藏的 CLI JSON：领域 `FavoriteDoc` + `resolve_favorite` 的只读解析态。
fn favorite_row(root: &Path, f: &FavoriteDoc) -> Value {
    let r = resolve_favorite(root, f);
    let (state, archived_rel, reason) = match &r.state {
        FavoriteState::Ok => ("ok", None, None),
        FavoriteState::Dangling => ("dangling", None, None),
        FavoriteState::Archived { archived_rel } => ("archived", Some(archived_rel.clone()), None),
        FavoriteState::Invalid { reason } => ("invalid", None, Some(reason.clone())),
    };
    json!({
        "id": f.id,
        "path": f.path,
        "alias": f.alias,
        "display_name": r.display_name,
        "state": state,
        "archived_rel": archived_rel,
        "reason": reason,
        "added_at_ms": f.added_at_ms,
        "abs_path": r.abs_path.as_ref().map(|p| p.display().to_string()),
    })
}

fn favorite_state_text(row: &Value) -> String {
    match row["state"].as_str().unwrap_or("") {
        "ok" => "可打开".to_string(),
        "dangling" => "文档缺失（条目保留，可显式移除）".to_string(),
        "archived" => format!("已归档：{}", row["archived_rel"].as_str().unwrap_or("?")),
        "invalid" => format!("失效：{}", row["reason"].as_str().unwrap_or("?")),
        other => other.to_string(),
    }
}

fn list_favorites(args: &Args) -> Res<Outcome> {
    let Loaded { root, store, warnings, damaged } = load(args)?;
    let sort = parse_sort(args)?;
    let docs: Vec<&FavoriteDoc> = store.list_favorites(sort);
    let favorites: Vec<Value> = docs.iter().map(|f| favorite_row(&root, f)).collect();
    let count = favorites.len();
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(FAVORITES_FILE),
        "sort": sort_name(sort),
        "count": count,
        "favorites": favorites.clone(),
        "damaged": damaged,
        "warnings": warnings.clone(),
    });
    let mut human = format!("收藏文档  共 {count} 条\n");
    if count == 0 {
        human.push_str("  （空）用 `orditex-cli saved.favorite.add <工程内相对路径>` 添加第一条\n");
    }
    for f in &favorites {
        human.push_str(&format!(
            "  {}  {}  →  {}  [{}]\n",
            f["id"].as_str().unwrap_or("?"),
            f["display_name"].as_str().unwrap_or("?"),
            f["path"].as_str().unwrap_or("?"),
            favorite_state_text(f)
        ));
    }
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn add_favorite(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let raw = args
        .positional(0)
        .or_else(|| args.get("path"))
        .ok_or_else(|| missing_arg("saved.favorite.add", "<path> 参数（工程内相对路径）"))?;
    let relp = project_rel(&root, raw);
    let alias = args.get("alias");
    let damaged_before = store.favorites_damaged();
    let add = store.add_favorite(&relp, alias).map_err(|e| fail_saved(e, &warnings))?;
    let repaired = damaged_before && !store.favorites_damaged();
    let count = store.favorites().len();
    let row = favorite_row(&root, &add.favorite);
    let fav_id = add.favorite.id.clone();
    let fav_path = add.favorite.path.clone();
    let display = row["display_name"].as_str().unwrap_or("?").to_string();
    let state = row["state"].as_str().unwrap_or("?").to_string();
    let created = add.created;
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(FAVORITES_FILE),
        "id": fav_id,
        "favorite": add.favorite,
        "resolved": row,
        "created": created,
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": if repaired { Some(backup_rel(FAVORITES_FILE)) } else { None },
        "warnings": warnings.clone(),
    });
    let mut human = if created {
        format!("已收藏：{display}（{fav_id}） → {fav_path}  [{state}]\n")
    } else {
        format!("「{display}」已经在收藏里了（{fav_id}） → {fav_path}\n")
    };
    repair_note(&mut human, repaired, FAVORITES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn remove_favorite(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let damaged_before = store.favorites_damaged();
    let removed: FavoriteDoc = if let Some(raw) = args.get("path") {
        let relp = project_rel(&root, raw);
        match store.remove_favorite_by_path(&relp).map_err(|e| fail_saved(e, &warnings))? {
            Some(d) => d,
            None => {
                return Err(attach_warnings(
                    Fail::not_found(format!("没有收藏这个路径：{relp}")),
                    &warnings,
                ))
            }
        }
    } else {
        let arg = args
            .positional(0)
            .or_else(|| args.get("id"))
            .ok_or_else(|| missing_arg("saved.favorite.remove", "<id> 参数（如 fav-0001）或工程内相对路径"))?
            .to_string();
        // fav-… 前缀或现存 ID → 按 ID 删；否则当工程内相对路径处理（与 GUI 的按路径取消一致）。
        if arg.starts_with("fav-") || store.get_favorite(&arg).is_some() {
            store.remove_favorite(&arg).map_err(|e| fail_saved(e, &warnings))?
        } else {
            let relp = project_rel(&root, &arg);
            match store.remove_favorite_by_path(&relp).map_err(|e| fail_saved(e, &warnings))? {
                Some(d) => d,
                None => {
                    return Err(attach_warnings(
                        Fail::not_found(format!("找不到收藏：{arg}（既不是收藏 ID，也不是已收藏的路径）")),
                        &warnings,
                    ))
                }
            }
        }
    };
    let repaired = damaged_before && !store.favorites_damaged();
    let count = store.favorites().len();
    let row = favorite_row(&root, &removed);
    let display = row["display_name"].as_str().unwrap_or("?").to_string();
    let fav_id = removed.id.clone();
    let fav_path = removed.path.clone();
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(FAVORITES_FILE),
        "id": fav_id,
        "removed": removed,
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": if repaired { Some(backup_rel(FAVORITES_FILE)) } else { None },
        "warnings": warnings.clone(),
    });
    let mut human = format!("已取消收藏：{display}（{fav_id}） → {fav_path}\n");
    repair_note(&mut human, repaired, FAVORITES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

fn toggle_favorite(args: &Args) -> Res<Outcome> {
    let Loaded { root, mut store, warnings, damaged } = load(args)?;
    let raw = args
        .positional(0)
        .or_else(|| args.get("path"))
        .ok_or_else(|| missing_arg("saved.favorite.toggle", "<path> 参数（工程内相对路径）"))?;
    let relp = project_rel(&root, raw);
    let alias = args.get("alias");
    let damaged_before = store.favorites_damaged();
    let toggled = store.toggle_favorite(&relp, alias).map_err(|e| fail_saved(e, &warnings))?;
    let repaired = damaged_before && !store.favorites_damaged();
    let count = store.favorites().len();
    let favorite: Option<Value> = toggled
        .id
        .as_ref()
        .and_then(|id| store.get_favorite(id))
        .map(|f| favorite_row(&root, f));
    let display = favorite
        .as_ref()
        .and_then(|f| f["display_name"].as_str())
        .unwrap_or(&toggled.path)
        .to_string();
    let data = json!({
        "root": root.display().to_string(),
        "path": rel(FAVORITES_FILE),
        "favorited": toggled.favorited,
        "id": toggled.id,
        "target": toggled.path,
        "favorite": favorite,
        "count": count,
        "damaged_at_load": damaged,
        "damaged": store.is_damaged(),
        "repaired": repaired,
        "backup": if repaired { Some(backup_rel(FAVORITES_FILE)) } else { None },
        "warnings": warnings.clone(),
    });
    let mut human = if toggled.favorited {
        format!(
            "已收藏：{display}（{}） → {}\n",
            toggled.id.as_deref().unwrap_or("?"),
            toggled.path
        )
    } else {
        format!("已取消收藏：{}（{}）\n", toggled.path, toggled.id.as_deref().unwrap_or("?"))
    };
    repair_note(&mut human, repaired, FAVORITES_FILE);
    print_warnings(&mut human, &warnings);
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- 帮助

pub fn help(cmd: &str) -> String {
    let common = concat!(
        "通用旗标：--json 机器可读（成功信封 {\"ok\":true,\"code\":0,\"data\":…}） / --dir <工程目录> 指定工程（缺省从当前目录往上找 .orditex/project.json）\n",
        "存储：<工程>/.orditex/saved-searches.json（保存的搜索）与 <工程>/.orditex/favorites.json（收藏），与 GUI 同一份文件、同一套语义。\n",
        "      文件缺失 = 空；坏 JSON / 版本不认识 / 语义坏条目：回退为空 + warnings（退出码仍按操作结果）；\n",
        "      之后第一次写该文件会先把坏文件原样备份为 *.json.bak 再原子重建（JSON 里 repaired/backup 标明）。\n",
        "退出码：0 成功；1 参数/校验错（名称、条件、路径、别名不合法，或写盘失败）；\n",
        "        2 不是 orditex 工程，或找不到条目（保存搜索 ID / 收藏 ID / 收藏目标缺失）；\n",
        "        7 重名或搜索条件重复（conflict）；8 超出条数/数值上限（out-of-range）。\n",
    );
    let body = match cmd {
        "saved" => concat!(
            "saved.*  保存的搜索与收藏文档 / Saved searches & favorite documents\n",
            "用法：orditex-cli saved.<命令> [参数...] [--dir <工程目录>] [--json]\n",
            "       orditex-cli saved           显示本组帮助；orditex-cli saved.<命令> --help 看单条用法\n",
            "保存的搜索（保存在 .orditex/saved-searches.json，稳定 ID 形如 ss-0001）：\n",
            "  saved.list     列出保存的搜索（--sort created|name）\n",
            "  saved.add      新建：saved.add <name> <query> [--case-sensitive] [--whole-word] [--file <工程内相对路径>] [--limit <n>]\n",
            "  saved.remove   按 ID 删除：saved.remove <id>（next_id 不回退，旧 ID 不复用）\n",
            "  saved.rename   改名：saved.rename <id> <new-name>\n",
            "  saved.run      运行：saved.run <id>；用 orditex-index 的 Index::search 按保存的条件搜索并输出命中\n",
            "收藏文档（保存在 .orditex/favorites.json，稳定 ID 形如 fav-0001）：\n",
            "  saved.favorite.list    列出收藏及解析状态（ok / dangling / archived / invalid）\n",
            "  saved.favorite.add     收藏文件：saved.favorite.add <工程内相对路径> [--alias <显示名>]（已收藏则幂等，不改别名）\n",
            "  saved.favorite.remove  取消收藏：saved.favorite.remove <fav-id | 工程内相对路径>（或 --path <相对路径>）\n",
            "  saved.favorite.toggle  切换收藏：saved.favorite.toggle <工程内相对路径> [--alias <显示名>]\n",
            "别名：saved.search.* / saved.searches.* = saved.list/add/remove/rename/run；\n",
            "      saved.favorites.* / saved.fav.* / favorite.* / favorites.* = saved.favorite.*；下划线写法同样认（saved_add）。\n",
            "示例：orditex-cli saved.add 旧桥伏笔 旧桥 --whole-word --json\n",
            "      orditex-cli saved.list\n",
            "      orditex-cli saved.run ss-0001\n",
            "      orditex-cli saved.favorite.add 第一卷/第一章.md --alias 开头\n",
            "      orditex-cli saved.favorite.toggle notes.md --json\n",
        ),
        "saved.list" => concat!(
            "saved.list  列出保存的搜索 / List saved searches\n",
            "用法：orditex-cli saved.list [--sort created|name] [--dir <工程目录>] [--json]\n",
            "说明：不写盘。默认 --sort created（按创建时间升序，同时间按 ID）；--sort name 按名称（trim+小写）再按 ID。\n",
            "      --json 的 data：{root, path, sort, count, next_id, damaged, warnings:[人话…],\n",
            "        searches:[{id, name, query:{text, case_sensitive, whole_word, scope, limit}, created_at_ms, updated_at_ms}]}\n",
            "      坏文件：searches 为空 + damaged=true + warnings 说明原因（原文件不改）。\n",
        ),
        "saved.add" => concat!(
            "saved.add  新建保存的搜索 / Add a saved search\n",
            "用法：orditex-cli saved.add <name> <query> [--case-sensitive] [--whole-word] [--file <工程内相对路径>] [--limit <n>] [--dir <工程目录>] [--json]\n",
            "      orditex-cli saved.add --name <name> --query <query> [同上旗标]（只给 --name 时第一个位置参数当 query）\n",
            "说明：条件只覆盖现有检索能力：字面子串 + 大小写 + 全词 + 范围（缺省全库；--file 限定单篇）+ 结果上限（缺省 10000，0=不限）。\n",
            "      不存正则：query 原样当字面量；首尾空白保留（但不允许纯空白/换行等控制字符/超过 256 字符）。\n",
            "      校验/冲突全部由 orditex_index::saved 负责：名称 trim 后非空、≤80 字符、无控制字符；同名（trim+小写）或条件完全相同\n",
            "      → 退出码 7；不合法 → 1；不写盘。成功写 .orditex/saved-searches.json（原子写）。\n",
            "      --case-sensitive 区分大小写；--whole-word 整词匹配；--file 的绝对路径若在工程内会换成工程内相对路径。\n",
            "      --json 的 data：{root, path, id, name, search, query, count, damaged_at_load, damaged, repaired, backup, warnings}\n",
            "      损坏文件上的第一次成功写入：原坏文件备份为 .orditex/saved-searches.json.bak，repaired=true、backup 指向它。\n",
        ),
        "saved.remove" => concat!(
            "saved.remove  删除保存的搜索 / Remove a saved search\n",
            "用法：orditex-cli saved.remove <id> [--dir <工程目录>] [--json]\n",
            "说明：按稳定 ID（如 ss-0001）删除并即时落盘；不存在 → 退出码 2。只删保存的条件，不动任何稿件。\n",
            "      next_id 不回退，旧 ID 不复用。--json 的 data：{root, path, id, name, removed, count, damaged_at_load, damaged, repaired, backup, warnings}。\n",
        ),
        "saved.rename" => concat!(
            "saved.rename  重命名保存的搜索 / Rename a saved search\n",
            "用法：orditex-cli saved.rename <id> <new-name> [--dir <工程目录>] [--json]\n",
            "      orditex-cli saved.rename --id <id> --name <new-name>\n",
            "说明：名称校验与重名规则同 saved.add（trim、≤80 字符、无控制字符；trim+小写后与别的条目重名 → 退出码 7）；\n",
            "      改成自己当前的名字是无操作；找不到 ID → 退出码 2；失败不改盘。成功更新 updated_at_ms。\n",
            "      --json 的 data：{root, path, id, name, search, count, damaged_at_load, damaged, repaired, backup, warnings}。\n",
        ),
        "saved.run" => concat!(
            "saved.run  运行保存的搜索 / Run a saved search\n",
            "用法：orditex-cli saved.run <id> [--dir <工程目录>] [--json]\n",
            "说明：按保存的条件原样执行（文本、大小写、全词、单篇范围、limit），不区分大小写开关等不在此覆盖。\n",
            "      搜索后端是 orditex-index 的 Index::open(root).search(SearchQuery)：归档区不参与；Index 缓存缺失时自动重建 .orditex/index。\n",
            "      命中按「每处命中一条」输出，字段与 `orditex-cli search` 对齐：path（工程内相对路径/）、line（1 基）、col（字符 1 基）、\n",
            "      byte（文件 UTF-8 字节偏移）、len、text（整行原文，去行尾 \\r）、match（命中的原文片段）。\n",
            "      --json 的 data：{root, id, name, query, saved_query, regex:false, files, count, truncated, docs_scanned, total_docs,\n",
            "        candidate_docs, elapsed_us, hits:[…], damaged, warnings}。没有命中退出码 0（count=0）；找不到 ID → 2；\n",
            "      限定的单篇文件缺失/已归档时 Index 返回 0 命中（可用 saved.list 或工程体检查看条目）。\n",
        ),
        "saved.favorite.list" => concat!(
            "saved.favorite.list  列出收藏文档 / List favorite documents\n",
            "用法：orditex-cli saved.favorite.list [--sort created|name] [--dir <工程目录>] [--json]\n",
            "说明：默认 --sort created（按添加时间再 ID）；--sort name 按显示名（别名优先，否则文件名去扩展名；trim+小写）再 ID。\n",
            "      每条都按当前磁盘解析：state = ok（可打开）/ dangling（原位置缺失且不在归档区）/ archived（已归档，archived_rel 给归档路径）/\n",
            "      invalid（路径失效等，reason 说明）；缺失/归档只报告，不自动删条目。\n",
            "      --json 的 data：{root, path, sort, count, damaged, warnings, favorites:[{id, path, alias, display_name, state,\n",
            "        archived_rel, reason, added_at_ms, abs_path}]}（abs_path 仅 ok 时非空）。\n",
        ),
        "saved.favorite.add" => concat!(
            "saved.favorite.add  收藏文档 / Add a favorite document\n",
            "用法：orditex-cli saved.favorite.add <path> [--alias <显示名>] [--dir <工程目录>] [--json]\n",
            "说明：<path> 是工程内相对路径（/ 或 \\ 均可、./ 会规范化；工程内的绝对路径会换成相对路径）。\n",
            "      目标必须是工程内已存在的普通文件（不是目录；.orditex/、.git/ 内文件不可收藏）——由领域层校验，缺失 → 退出码 2，\n",
            "      目录/越界/路径非法 → 1。同一文件（路径写法/大小写/符号链接解析后相同）已收藏 → 幂等返回原条目且 created=false，\n",
            "      不改别名、不分配新 ID、不写盘。--alias 去首尾空白，纯空白视为无别名，≤80 字符、无控制字符。\n",
            "      --json 的 data：{root, path, id, favorite, resolved, created, count, damaged_at_load, damaged, repaired, backup, warnings}。\n",
        ),
        "saved.favorite.remove" => concat!(
            "saved.favorite.remove  取消收藏 / Remove a favorite\n",
            "用法：orditex-cli saved.favorite.remove <fav-id | 工程内相对路径> [--dir <工程目录>] [--json]\n",
            "      orditex-cli saved.favorite.remove --id <fav-id> / --path <工程内相对路径>\n",
            "说明：以 fav- 开头或现存的 ID → 按 ID 删；其余当工程内相对路径按路径删（文件此刻不存在也可以取消悬空收藏）。\n",
            "      找不到 → 退出码 2；只删收藏条目，不动用户文档；next_id 不复用。\n",
            "      --json 的 data：{root, path, id, removed, count, damaged_at_load, damaged, repaired, backup, warnings}。\n",
        ),
        "saved.favorite.toggle" => concat!(
            "saved.favorite.toggle  切换收藏状态 / Toggle a favorite\n",
            "用法：orditex-cli saved.favorite.toggle <工程内相对路径> [--alias <显示名>] [--dir <工程目录>] [--json]\n",
            "说明：已收藏（含悬空/归档，按规范化路径命中）→ 取消并 favorited=false；未收藏 → 目标必须存在，添加并 favorited=true。\n",
            "      --alias 只在新增时生效；错误码/校验同 saved.favorite.add。\n",
            "      --json 的 data：{root, path, favorited, id, target, favorite, count, damaged_at_load, damaged, repaired, backup, warnings}。\n",
        ),
        _ => "",
    };
    format!("{body}{common}")
}
