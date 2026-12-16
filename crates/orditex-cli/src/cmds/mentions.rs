//! F-27 表外 CLI 命令：人物与设定提及表（`mentions.terms` / `mentions.find`）。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`），和 `trash.*` / `stats.*` / `replace.*` 一样
//! 由 `lib::run_inner` 直接路由。业务（字面量统计 / 词表落盘）全部在 `orditex-index::mentions`：
//! - `mentions.terms`：查看 / 增 / 删 / 整表替换 `<工程>/.orditex/mentions.json`（UTF-8、去重保序、trim）；
//! - `mentions.find`：扫一次 manifest 里未归档的文档、一次统计多个词；不传 `--term` 用工程词表；
//! - 退出码：0 成功；1 参数错（空词 / 超长 / 含换行等）；2 不是工程（与既有退出码表一致）。

use std::path::{Path, PathBuf};

use orditex_index::mentions::{self, MentionOptions, TermError, MAX_TERMS};
use serde_json::json;

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令清单（点分规范名）。
pub const EXTRA_COMMANDS: &[&str] = &["mentions.terms", "mentions.find"];

/// 人读模式下每篇文件最多打印几条带上下文的命中（其余提示看 --json）。
const CLI_SHOWN: usize = 3;

/// 把 `<cmd>`（允许 `mentions_find` 写法）映射到规范名；不是表外命令返回 None。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    EXTRA_COMMANDS.iter().copied().find(|c| *c == dotted)
}

/// 定位工程根：`--dir` 或当前目录往上找 `.orditex/project.json`；必须真有工程（否则退出码 2）。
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

fn all_values(args: &Args, name: &str) -> Vec<String> {
    args.flags.get(name).cloned().unwrap_or_default()
}

fn bad_term(flag: &str, e: &TermError) -> Fail {
    Fail::general(format!("--{flag} 里有不合法的词：{}", e.explain(true)))
}

fn split_set(raw: &str) -> Vec<&str> {
    raw.split(|c| matches!(c, ',' | '，' | '、' | ';' | '；')).map(|s| s.trim()).filter(|s| !s.is_empty()).collect()
}

pub fn dispatch(cmd: &str, args: &Args) -> Res<Outcome> {
    match cmd {
        "mentions.terms" => terms_cmd(args),
        "mentions.find" => find_cmd(args),
        other => Err(Fail::not_found(format!("命令不存在: {other}"))),
    }
}

// ---------------------------------------------------------------- mentions.terms

fn terms_cmd(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let loaded = mentions::load_terms(&root);
    let warnings: Vec<String> = loaded.warnings.iter().map(|w| w.describe(true)).collect();
    let original = loaded.terms.clone();
    let mut working = loaded.terms.clone();

    let add_vals = all_values(args, "add");
    let remove_vals = all_values(args, "remove");
    let set_vals = all_values(args, "set");
    let mutating = !add_vals.is_empty() || !remove_vals.is_empty() || args.has("set");

    // 1) --set 先把整张表换成指定集合（逗号 / 顿号 / 分号分隔；空串 = 清空）
    if args.has("set") {
        let mut next: Vec<String> = Vec::new();
        for raw in &set_vals {
            for piece in split_set(raw) {
                let t = mentions::validate_term(piece).map_err(|e| bad_term("set", &e))?;
                if !next.contains(&t) {
                    next.push(t);
                }
            }
        }
        if next.len() > MAX_TERMS {
            return Err(Fail::general(TermError::TooMany { max: MAX_TERMS }.explain(true)));
        }
        working = next;
    }
    // 2) --remove（按出现顺序；本来就不在词表里的不报错，只在人读里说明）
    let mut absent: Vec<String> = Vec::new();
    for raw in &remove_vals {
        let t = mentions::validate_term(raw).map_err(|e| bad_term("remove", &e))?;
        if let Some(pos) = working.iter().position(|x| x == &t) {
            working.remove(pos);
        } else if !absent.contains(&t) {
            absent.push(t);
        }
    }
    // 3) --add（重复的跳过，不重复加；超出上限报错）
    let mut already: Vec<String> = Vec::new();
    for raw in &add_vals {
        let t = mentions::validate_term(raw).map_err(|e| bad_term("add", &e))?;
        if working.iter().any(|x| x == &t) {
            if !already.contains(&t) {
                already.push(t);
            }
        } else {
            if working.len() >= MAX_TERMS {
                return Err(Fail::general(TermError::TooMany { max: MAX_TERMS }.explain(true)));
            }
            working.push(t);
        }
    }

    let added: Vec<String> = working.iter().filter(|t| !original.contains(t)).cloned().collect();
    let removed: Vec<String> = original.iter().filter(|t| !working.contains(t)).cloned().collect();
    let mut changed = working != original;
    if changed {
        // 严格保存：非法 / 超限直接报错，一个字节都不写
        working = mentions::save_terms(&root, &working).map_err(Fail::from)?;
        changed = working != original;
    }
    let warnings_json = warnings.clone();
    let data = json!({
        "root": root.display().to_string(),
        "path": format!(".orditex/{}", mentions::MENTIONS_FILE),
        "terms": &working,
        "count": working.len(),
        "changed": changed,
        "added": &added,
        "removed": &removed,
        "warnings": warnings_json,
    });

    let mut human = String::new();
    if changed {
        for t in &added {
            human.push_str(&format!("已添加：{t}\n"));
        }
        for t in &removed {
            human.push_str(&format!("已移除：{t}\n"));
        }
        human.push_str(&format!(
            "已保存词表：{}（{} 个词）\n",
            mentions::mentions_path(&root).display(),
            working.len()
        ));
    } else if mutating {
        human.push_str("词表没有变化\n");
        for t in &already {
            human.push_str(&format!("  「{t}」已经在词表里了\n"));
        }
        for t in &absent {
            human.push_str(&format!("  词表里本来就没有「{t}」\n"));
        }
    }
    human.push_str(&format!("人物与设定词表  共 {} 个\n", working.len()));
    if working.is_empty() {
        human.push_str("  （空）用 `orditex-cli mentions.terms --add <词>` 添加第一个词\n");
    } else {
        for t in &working {
            human.push_str(&format!("  {t}\n"));
        }
    }
    for w in &warnings {
        human.push_str(&format!("注意：{w}\n"));
    }
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- mentions.find

fn find_cmd(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    let mut term_warnings: Vec<String> = Vec::new();
    let explicit = args.has("term");
    let terms: Vec<String> = if explicit {
        let mut out: Vec<String> = Vec::new();
        for raw in all_values(args, "term") {
            let t = mentions::validate_term(&raw).map_err(|e| bad_term("term", &e))?;
            if !out.contains(&t) {
                out.push(t);
            }
        }
        out
    } else {
        let loaded = mentions::load_terms(&root);
        for w in &loaded.warnings {
            term_warnings.push(w.describe(true));
        }
        loaded.terms
    };
    let project = orditex_store::Project::open(&root).map_err(Fail::from)?;
    let opts = MentionOptions {
        ignore_case: args.bool_of("ignore-case").unwrap_or(false),
        ..MentionOptions::default()
    };
    // 一次扫描：读每篇一次、扫每篇一次，多个词一起统计
    let count_only = args.bool_of("count-only").unwrap_or(false);
    let scan = mentions::scan_project_mentions(&project, &terms, &opts);
    let warnings_json = serde_json::to_value(&scan.warnings).unwrap_or_else(|_| json!([]));
    let data = if count_only {
        let rows: Vec<serde_json::Value> = scan
            .index
            .terms
            .iter()
            .map(|t| json!({ "term": t.term, "total": t.total, "files": t.files.len() }))
            .collect();
        json!({
            "root": root.display().to_string(),
            "terms_source": if explicit { "flag" } else { "project" },
            "ignore_case": opts.ignore_case,
            "count_only": true,
            "total": scan.index.total(),
            "terms": rows,
            "docs_scanned": scan.docs_scanned,
            "docs_skipped": scan.docs_skipped,
            "elapsed_us": scan.elapsed_us,
            "warnings": warnings_json,
            "term_warnings": &term_warnings,
        })
    } else {
        json!({
            "root": root.display().to_string(),
            "terms_source": if explicit { "flag" } else { "project" },
            "ignore_case": opts.ignore_case,
            "count_only": false,
            "total": scan.index.total(),
            "terms": &scan.index.terms,
            "docs_scanned": scan.docs_scanned,
            "docs_skipped": scan.docs_skipped,
            "elapsed_us": scan.elapsed_us,
            "warnings": warnings_json,
            "term_warnings": &term_warnings,
        })
    };

    let mut human = String::new();
    if terms.is_empty() {
        human.push_str("人物与设定：词表是空的。先用 `orditex-cli mentions.terms --add <词>` 添加要统计的名字或词。\n");
    } else if count_only {
        for t in &scan.index.terms {
            human.push_str(&format!("{}  {} 处\n", t.term, t.total));
        }
        human.push_str(&format!(
            "合计 {} 处 · 扫了 {} 篇 · 用时 {:.1} ms\n",
            scan.index.total(),
            scan.docs_scanned,
            scan.elapsed_us as f64 / 1000.0
        ));
    } else {
        for t in &scan.index.terms {
            human.push_str(&format!("{}  共 {} 处（{} 篇）\n", t.term, t.total, t.files.len()));
            if t.files.is_empty() {
                human.push_str("  （没有命中）\n");
                continue;
            }
            for f in &t.files {
                let title = if f.title.is_empty() { "-" } else { f.title.as_str() };
                human.push_str(&format!("  {}  {}  {} 处\n", f.rel, title, f.count));
                let mut shown = 0usize;
                for o in &f.occurrences {
                    if shown >= CLI_SHOWN {
                        break;
                    }
                    let ctx_text = o.snippet.as_ref().map(|s| s.text.as_str()).unwrap_or("");
                    human.push_str(&format!("    第 {} 行第 {} 列  {}\n", o.line, o.col, ctx_text));
                    shown += 1;
                }
                let rest = f.count.saturating_sub(shown);
                if rest > 0 {
                    human.push_str(&format!("    还有 {} 处（--json 看全部位置）\n", rest));
                }
            }
        }
        human.push_str(&format!(
            "合计 {} 处 · 扫了 {} 篇 · 用时 {:.1} ms\n",
            scan.index.total(),
            scan.docs_scanned,
            scan.elapsed_us as f64 / 1000.0
        ));
    }
    if scan.docs_skipped > 0 {
        human.push_str(&format!("跳过 {} 篇：\n", scan.docs_skipped));
    }
    for w in &scan.warnings {
        human.push_str(&format!("注意：{}\n", w.describe(true)));
    }
    for w in &term_warnings {
        human.push_str(&format!("注意：{w}\n"));
    }
    Ok(Outcome::new(data).human(human))
}

// ---------------------------------------------------------------- help

pub fn help(cmd: &str) -> String {
    let common = "通用旗标：--json 机器可读（成功信封 {\"ok\":true,\"code\":0,\"data\":…}） / --dir <工程目录> 指定工程（缺省从当前目录往上找）\n退出码：0 成功；1 参数错（空词 / 超长 / 含换行等控制字符）；2 不是工程（缺 .orditex/project.json）\n";
    let body = match cmd {
        "mentions.terms" => concat!(
            "mentions.terms  人物与设定词表 / Mention terms\n",
            "用法：orditex-cli mentions.terms [--add <词>]... [--remove <词>]... [--set <a,b>] [--dir <工程目录>] [--json]\n",
            "说明：查看或修改 <工程>/.orditex/mentions.json（{\"version\":1,\"terms\":[...]}）。\n",
            "      词表完全由你指定：这里放人名、地名、设定里的物什；正文保持纯文本，不需要 [[ ]] 之类的标记。\n",
            "      不加增删旗标：显示当前词表。\n",
            "      --add <词>     添加一个词（可重复；已在表里不重复加；首尾空白去掉）。\n",
            "      --remove <词>  移除一个词（可重复；本来就不在表里不报错）。\n",
            "      --set <a,b>    把整张表换成这一组（逗号 / 顿号 / 分号分隔；--set \"\" 清空）。\n",
            "      处理顺序：先 --set，再 --remove，再 --add；有变化才写盘（UTF-8、去重保序、trim、原子写）。\n",
            "      词法：trim 后 1–64 个字符，不能含换行、制表符等控制字符；一个工程最多 200 个词。\n",
            "      坏 JSON / 版本不认识的词表文件：按空词表处理并在 warnings 里说明，下次保存时重建。\n",
            "      示例：orditex-cli mentions.terms --add 沈青禾 --add 旧桥\n",
            "            orditex-cli mentions.terms --remove 旧桥 --json\n",
        ),
        "mentions.find" => concat!(
            "mentions.find  统计人物与设定提及 / Find mentions\n",
            "用法：orditex-cli mentions.find [--term <词>]... [--count-only] [--ignore-case] [--dir <工程目录>] [--json]\n",
            "说明：扫一遍工程里 manifest 登记的未归档文档（跳过 .orditex/、out/、归档件、外部资源），\n",
            "      每个词给出总次数 + 按文件的次数与每一处位置（byte UTF-8 字节偏移、line 1 基、col 按字符数 1 基）+ 上下文片段。\n",
            "      不传 --term：用工程词表 .orditex/mentions.json 里的全部词；传了 --term：只临时统计这些词，不改词表。\n",
            "      匹配是纯字面量子串：不解析正则、不分词、不认 wiki 语法；同一位置不重复计（aaaa 里 aa 算 2 处）；\n",
            "      中文原样；拉丁词默认区分大小写，加 --ignore-case 只折叠 ASCII 大小写。\n",
            "      一次读每篇正文、一次扫出所有词的命中；读失败或编码损坏的文档跳过并在 warnings 里列出。\n",
            "      --count-only   只输出每词总数（JSON 里 terms 只含 term/total/files 计数）。\n",
            "      --json 的 data：{terms:[{term,total,files:[{rel,title,count,occurrences:[{byte,line,col,snippet?}]}]}],\n",
            "                    total, docs_scanned, docs_skipped, warnings, term_warnings, ignore_case, elapsed_us, count_only}\n",
            "      示例：orditex-cli mentions.find --json\n",
            "            orditex-cli mentions.find --term 沈青禾 --term 旧桥 --count-only\n",
        ),
        _ => "",
    };
    format!("{body}{common}")
}