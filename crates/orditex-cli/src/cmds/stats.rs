//! 表外 CLI 命令：写作目标与统计（stats.*）—— F-25。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`）；和 `trash.*` / `compile` 一样由
//! `lib::run_inner` 直接路由。数据只有一份：`<工程>/.orditex/stats.json`（`orditex_store::StatsStore`）。
//!
//! - `stats.show [--dir D] [--day YYYY-MM-DD] [--json]`：今日已写 / 各目标 / 本次会话 / 当前章 / 逐章字数表；
//! - `stats.goal [--daily N] [--session N] [--chapter N] [--json]`：写目标（0 = 清除；没给的项保持原值；
//!   负数 / 非整数报错退出码 1，且一个字节都不写）；
//! - `stats.record --rel <相对路径> --words N [--day YYYY-MM-DD] [--json]`：工具 / 测试用的字数上报，
//!   与编辑器的增量口径完全一致（首次立基线返回 delta 0，删字返回负 delta 但不扣今日已写）。
//!
//! 「本次会话」只活在编辑器进程里，不落盘：命令行读到的 `session_words` 恒为 0，`stats.record` 也不累计它。

use std::path::{Path, PathBuf};

use orditex_core::layout::{ManifestNode, NodeKind};
use orditex_store::clock;
use orditex_store::{Project, StatsGoals, StatsStore};
use serde_json::json;

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名）。
pub const EXTRA_COMMANDS: &[&str] = &["stats.show", "stats.goal", "stats.record"];

/// 把 `<cmd>`（允许 `stats_show` 写法）映射到规范名；不是表外命令返回 None。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    EXTRA_COMMANDS.iter().copied().find(|c| *c == dotted)
}

/// 定位工程根：`--dir` 或当前目录往上找 `.orditex/project.json`；必须真有工程。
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

/// 日期参数：缺省 = 本机本地日期；给了就必须是 `YYYY-MM-DD` 且真实存在。
fn day_arg(args: &Args) -> Res<String> {
    match args.get("day") {
        None => Ok(clock::local_day()),
        Some(raw) => {
            let d = raw.trim();
            if clock::is_day_key(d) {
                Ok(d.to_string())
            } else {
                Err(Fail::general(format!(
                    "--day 要写成 YYYY-MM-DD 且要是真实存在的一天，收到 {raw:?}"
                )))
            }
        }
    }
}

/// 解析非负整数（目标是 u32；负数 / 小数 / 溢出一律报错，绝不落盘）。
fn parse_u32_flag(flag: &str, raw: &str) -> Res<u32> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(Fail::general(format!("--{flag} 需要一个不小于 0 的整数（0 = 清除）")));
    }
    let v: i64 = t.parse().map_err(|_| {
        Fail::general(format!("--{flag} 要填整数（0 = 清除），收到 {raw:?}"))
    })?;
    if v < 0 {
        return Err(Fail::general(format!("--{flag} 不能是负数（收到 {v}）：不想设目标请填 0 清除")));
    }
    u32::try_from(v).map_err(|_| Fail::general(format!("--{flag} 太大了：{v}（最大 {}）", u32::MAX)))
}

pub fn dispatch(cmd: &str, args: &Args) -> Res<Outcome> {
    match cmd {
        "stats.show" => stats_show(args),
        "stats.goal" => stats_goal(args),
        "stats.record" => stats_record(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

/// 逐章字数行（按 manifest 顺序；归档件不算正在写的稿子）。
fn walk_docs(nodes: &[ManifestNode], out: &mut Vec<(String, String, u32)>) {
    for n in nodes {
        if n.kind == NodeKind::Doc && !n.meta.archived {
            out.push((n.path.clone(), n.title.clone(), n.meta.words));
        }
        walk_docs(&n.children, out);
    }
}

fn goal_text(v: u32) -> String {
    if v == 0 {
        "未设".to_string()
    } else {
        format!("{v} 字")
    }
}

// ---------------------------------------------------------------- stats.show

fn stats_show(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let day = day_arg(args)?;
    let store = StatsStore::load(&root);
    let sum = store.summary(&day);
    let damaged = store.damaged_on_load();

    // 逐章表：manifest 顺序 + 标题；字数取 stats 缓存，没有就看 manifest 登记时的字数，再没有 = 未知。
    let project = Project::open(&root)?;
    let mut docs: Vec<(String, String, u32)> = Vec::new();
    walk_docs(project.manifest().roots.as_slice(), &mut docs);
    let mut chapters = Vec::new();
    for (rel, title, manifest_words) in &docs {
        let (words, source) = match store.doc_words(rel) {
            Some(w) => (Some(w), "stats"),
            None if *manifest_words > 0 => (Some(*manifest_words), "manifest"),
            None => (None, "none"),
        };
        chapters.push(json!({ "rel": rel, "title": title, "words": words, "source": source }));
    }

    let data = json!({
        "root": root.display().to_string(),
        "stats_file": store.path().display().to_string(),
        "day": day,
        "today_words": sum.today_words,
        "daily_goal": sum.daily_goal,
        "daily_met": sum.daily_met(),
        "daily_remaining": sum.daily_remaining(),
        "session_words": sum.session_words,
        "session_goal": sum.session_goal,
        "session_met": sum.session_met(),
        "current_rel": sum.current_rel,
        "current_chapter_words": sum.current_chapter_words,
        "chapter_goal": sum.chapter_goal,
        "chapter_met": sum.chapter_met(),
        "goals": { "daily": sum.daily_goal, "session": sum.session_goal, "chapter": sum.chapter_goal },
        "chapters": chapters,
        "damaged": damaged,
    });

    let mut h = String::new();
    h.push_str(&format!("写作统计  {day}\n"));
    if sum.daily_goal > 0 {
        let tail = if sum.daily_met() {
            "今日目标已达成".to_string()
        } else {
            format!("还差 {} 字", sum.daily_remaining())
        };
        h.push_str(&format!("  今日已写  {} / {} 字（{tail}）\n", sum.today_words, sum.daily_goal));
    } else {
        h.push_str(&format!("  今日已写  {} 字（未设日目标）\n", sum.today_words));
    }
    if sum.session_goal > 0 {
        h.push_str(&format!(
            "  本次会话  {} / {} 字（只记在编辑器里；命令行不累计）\n",
            sum.session_words, sum.session_goal
        ));
    } else {
        h.push_str(&format!(
            "  本次会话  {} 字（只记在编辑器里；命令行不累计）\n",
            sum.session_words
        ));
    }
    match &sum.current_rel {
        Some(rel) if sum.chapter_goal > 0 => {
            h.push_str(&format!(
                "  当前章节  {rel}  {} / {} 字{}\n",
                sum.current_chapter_words,
                sum.chapter_goal,
                if sum.chapter_met() { "（章节目标已达成）" } else { "" }
            ));
        }
        Some(rel) => {
            h.push_str(&format!("  当前章节  {rel}  {} 字（未设章节目标）\n", sum.current_chapter_words));
        }
        None => h.push_str("  当前章节  （还没有字数记录）\n"),
    }
    h.push_str(&format!(
        "  目标      日 {} · 本次 {} · 章节 {}\n",
        goal_text(sum.daily_goal),
        goal_text(sum.session_goal),
        goal_text(sum.chapter_goal)
    ));
    h.push_str(&format!("\n按章字数（{} 篇，manifest 顺序）\n", docs.len()));
    if docs.is_empty() {
        h.push_str("  （manifest 里还没有文档）\n");
    }
    for c in &chapters {
        let rel = c["rel"].as_str().unwrap_or("");
        let title = c["title"].as_str().unwrap_or(rel);
        let words = match c["words"].as_u64() {
            Some(w) => format!("{w} 字"),
            None => "—（还没记过字数）".to_string(),
        };
        let note = if c["source"] == "manifest" { "  · 登记时字数" } else { "" };
        let title_txt = if title == rel { rel.to_string() } else { format!("{title}（{rel}）") };
        h.push_str(&format!("  {title_txt}  {words}{note}\n"));
    }
    if !store.data().docs.is_empty() && docs.is_empty() {
        h.push_str("  （统计里记过字数，但 manifest 里已经找不到这些文档了）\n");
    }
    if damaged {
        h.push_str("\n注意：.orditex/stats.json 读不出来（内容损坏或版本太新），已按空统计显示；下一次保存会重建它。\n");
    }
    h.push_str(&format!("统计文件：{}\n", store.path().display()));
    Ok(Outcome::new(data).human(h))
}

// ---------------------------------------------------------------- stats.goal

fn stats_goal(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let raw_daily = args.get("daily");
    let raw_session = args.get("session");
    let raw_chapter = args.get("chapter");
    if raw_daily.is_none() && raw_session.is_none() && raw_chapter.is_none() {
        return Err(Fail::general(
            "stats.goal 至少要给一个目标：--daily N / --session N / --chapter N（0 = 清除；没给的项保持原值）",
        ));
    }
    // 先把三个值都校验完再动文件：任何一个非法 → 整体报错、一个字节都不写。
    let daily = match raw_daily {
        Some(v) => Some(parse_u32_flag("daily", v)?),
        None => None,
    };
    let session = match raw_session {
        Some(v) => Some(parse_u32_flag("session", v)?),
        None => None,
    };
    let chapter = match raw_chapter {
        Some(v) => Some(parse_u32_flag("chapter", v)?),
        None => None,
    };

    let mut store = StatsStore::load(&root);
    let before = store.goals();
    let after = StatsGoals {
        daily: daily.unwrap_or(before.daily),
        session: session.unwrap_or(before.session),
        chapter: chapter.unwrap_or(before.chapter),
    };
    store.set_goals(after);
    let changed = after != before;
    if changed {
        store.save()?;
    }
    let data = json!({
        "root": root.display().to_string(),
        "stats_file": store.path().display().to_string(),
        "changed": changed,
        "saved": changed,
        "goals": { "daily": after.daily, "session": after.session, "chapter": after.chapter },
        "before": { "daily": before.daily, "session": before.session, "chapter": before.chapter },
    });
    let h = if changed {
        format!(
            "已保存目标：日 {} · 本次 {} · 章节 {}（0 = 未设）\n统计文件：{}\n",
            goal_text(after.daily),
            goal_text(after.session),
            goal_text(after.chapter),
            store.path().display()
        )
    } else {
        format!("目标没有变化（未写盘）：日 {} · 本次 {} · 章节 {}\n", goal_text(after.daily), goal_text(after.session), goal_text(after.chapter))
    };
    Ok(Outcome::new(data).human(h))
}

// ---------------------------------------------------------------- stats.record

fn stats_record(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let rel_raw = args
        .get("rel")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Fail::general("缺少 --rel <文档相对路径>（如 第一卷/第一章.md）"))?;
    let rel = orditex_store::normalize_rel(&rel_raw);
    if rel.is_empty() || rel.split('/').any(|seg| seg == ".." || seg == ".") || rel.contains(':') {
        return Err(Fail::general(format!("--rel 要是工程内的相对路径，收到 {rel_raw:?}")));
    }
    let words_raw = args
        .get("words")
        .ok_or_else(|| Fail::general("缺少 --words <当前字数>（不小于 0 的整数）"))?;
    let words = parse_u32_flag("words", words_raw)?;
    let day = day_arg(args)?;

    let mut store = StatsStore::load(&root);
    let was_baseline = store.doc_words(&rel).is_none();
    let delta = store.record_words(&rel, words, &day);
    let saved = if store.needs_save() {
        store.save()?;
        true
    } else {
        false
    };
    let today = store.today_words(&day);
    let data = json!({
        "root": root.display().to_string(),
        "stats_file": store.path().display().to_string(),
        "rel": rel,
        "words": words,
        "day": day,
        "baseline": was_baseline,
        "delta": delta,
        "today_words": today,
        "session_words": store.session_words(),
        "saved": saved,
    });
    let h = if was_baseline {
        format!("stats.record  {rel}  基线记为 {words} 字（首次上报不计入今日已写）；今日已写 {today} 字\n")
    } else if delta > 0 {
        format!("stats.record  {rel}  {words} 字  delta +{delta}；今日已写 {today} 字（{day}）\n")
    } else if delta < 0 {
        format!("stats.record  {rel}  {words} 字  delta {delta}（删字不扣今日已写）；今日已写 {today} 字（{day}）\n")
    } else {
        format!("stats.record  {rel}  {words} 字  字数没变；今日已写 {today} 字（{day}）\n")
    };
    Ok(Outcome::new(data).human(h))
}

// ---------------------------------------------------------------- 帮助

pub fn help(cmd: &str) -> String {
    let common = "通用旗标：--json 机器可读 / --dir <工程目录> 指定工程（缺省从当前目录往上找）\n";
    let body = match cmd {
        "stats.show" => concat!(
            "stats.show  写作统计 / Writing stats\n",
            "用法：orditex-cli stats.show [--dir <工程目录>] [--day YYYY-MM-DD] [--json]\n",
            "说明：读 .orditex/stats.json，给出今日已写 / 日目标、本次会话、当前章字数 vs 章节目标、\n",
            "      以及按 manifest 顺序的逐章字数表。字数取 stats 里缓存的最近字数（没有就看 manifest\n",
            "      登记时的字数，再没有显示未知）；不读源稿、不扫全文。\n",
            "      stats.json 缺失 / 损坏 → 按空统计显示（退出码 0），下次保存会重建。\n",
            "      --day 缺省 = 本机本地日期。「本次会话」只在编辑器进程里累计，命令行读到的恒为 0。\n",
        ),
        "stats.goal" => concat!(
            "stats.goal  设写作目标 / Set writing goals\n",
            "用法：orditex-cli stats.goal [--daily N] [--session N] [--chapter N] [--dir <工程目录>] [--json]\n",
            "      例：orditex-cli stats.goal --daily 1000 --session 300 --chapter 2500\n",
            "说明：把 日 / 本次 / 章节 目标（单位：词）写进 .orditex/stats.json。0 = 清除该目标；\n",
            "      没给的项保持原值；至少要给一项。目标没变时不写盘，输出 changed=false（「目标没有变化」）。\n",
            "      负数 / 非整数 / 超出范围 → 报错退出码 1，且一个字节都不写。\n",
        ),
        "stats.record" => concat!(
            "stats.record  上报一次字数 / Record a word count\n",
            "用法：orditex-cli stats.record --rel <文档相对路径> --words <当前字数> [--day YYYY-MM-DD] [--dir <工程目录>] [--json]\n",
            "说明：工具 / 测试用：调 StatsStore::record_words，口径与编辑器完全一致——\n",
            "      第一次见这篇文档只立基线（delta 0，不计入今日）；之后增长计正增量并写进当天；\n",
            "      字数没变不计；变少返回负 delta 但不扣今日已写（基线降到当前字数）。\n",
            "      字数口径与 orditex_store::count_words 相同（CJK 一字一词，拉丁/数字连续串一词）。\n",
        ),
        _ => "",
    };
    format!("{body}{common}")
}