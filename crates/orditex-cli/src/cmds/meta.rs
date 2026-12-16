//! 表外 CLI 专用命令：`commands`（列命令）与 `audit`（读审计）。
//!
//! 这两条不属于契约里的 42 条动作，是 CLI 自己的元操作。

use serde_json::json;

use crate::args::Args;
use crate::audit;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};
use crate::spec;
use orditex_core::CommandId;

pub fn run_commands(args: &Args) -> Res<i32> {
    let mut rows = Vec::new();
    for id in CommandId::ALL {
        let spec0 = id.spec();
        let ps = spec::params(*id);
        let need: Vec<String> = ps
            .iter()
            .filter(|p| !p.optional)
            .map(|p| p.name.clone())
            .collect();
        rows.push(json!({
            "id": spec0.id,
            "title_zh": spec0.title_zh,
            "title_en": spec0.title_en,
            "danger": match spec0.danger {
                orditex_core::Danger::Read => "L0",
                orditex_core::Danger::Reversible => "L1",
                orditex_core::Danger::Irreversible => "L2",
            },
            "danger_label": spec0.danger.label(),
            "requires_expect_hash": spec::requires_hash(*id),
            "required": need,
            "params": ps.iter().map(|p| json!({
                "name": p.name, "type": p.ty, "optional": p.optional, "desc": p.desc
            })).collect::<Vec<_>>(),
        }));
    }
    if args.json {
        let data = json!({ "count": rows.len(), "commands": rows });
        let outcome = Outcome::new(data).human(spec::global_help());
        // 走统一 emit：这里直接打印，避免重复实现
        crate::out::out(&format!(
            "{}\n",
            serde_json::to_string(&crate::out::ok_envelope(outcome.data, serde_json::Value::Null))
                .map_err(|e| Fail::general(e.to_string()))?
        ));
        return Ok(0);
    }
    let mut s = String::new();
    s.push_str(&format!("{:16}  {:4}  {}\n", "命令", "级", "标题"));
    for id in CommandId::ALL {
        let spec0 = id.spec();
        s.push_str(&format!(
            "{:16}  {:4}  {}\n",
            spec0.id,
            match spec0.danger {
                orditex_core::Danger::Read => "L0",
                orditex_core::Danger::Reversible => "L1",
                orditex_core::Danger::Irreversible => "L2",
            },
            spec0.title_zh
        ));
    }
    s.push_str(&format!("\n共 {} 条；`orditex-cli <命令> --help` 看参数\n", CommandId::ALL.len()));
    crate::out::out(&s);
    Ok(0)
}

pub fn run_audit(args: &Args) -> Res<i32> {
    let root = match args.positional(0).or_else(|| args.get("root")) {
        Some(r) => ctx::absolute(std::path::Path::new(r)),
        None => ctx::find_root(&ctx::cwd()),
    };
    let day = args.get("date").map(|s| s.to_string());
    let limit = args.usize_of("limit")?;
    let recs = audit::read(&root, day.as_deref(), limit)?;
    if args.json {
        let data = json!({
            "root": root.display().to_string(),
            "day": day,
            "count": recs.len(),
            "records": recs,
        });
        crate::out::out(&format!(
            "{}\n",
            serde_json::to_string(&crate::out::ok_envelope(data, serde_json::Value::Null))
                .map_err(|e| Fail::general(e.to_string()))?
        ));
        return Ok(0);
    }
    let mut s = String::new();
    if recs.is_empty() {
        s.push_str(&format!("（{} 下没有审计记录）\n", root.display()));
    }
    for r in &recs {
        s.push_str(&format!(
            "{}  {}  {}  {}  {}→{}  snapshot={}\n",
            r["ts"].as_str().unwrap_or("-"),
            r["cmd"].as_str().unwrap_or("-"),
            r["path"].as_str().unwrap_or("-"),
            r["range"].as_str().unwrap_or("-"),
            r["hash_before"].as_str().unwrap_or("-"),
            r["hash_after"].as_str().unwrap_or("-"),
            r["snapshot"].as_str().unwrap_or("-"),
        ));
    }
    crate::out::out(&s);
    Ok(0)
}