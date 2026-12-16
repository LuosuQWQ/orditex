//! 导出（1 条）：md → md / html / plain / docx，转换逻辑在 `orditex-convert`。
//!
//! 落盘：文本走 `orditex_store::atomic`，docx 字节也走同一原子出口。

use std::path::Path;

use orditex_convert::{DocxOptions, Exported, Target};
use orditex_core::CommandId;
use serde_json::json;

use crate::args::Args;
use crate::cmds::session_for_path;
use crate::ctx;

use crate::out::{Fail, Outcome, Res};

pub fn export(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    // schema/帮助里写的是 `--target`，但实现一直读 `--to`（e2e-c 报的不一致）。
    // 两个都收，帮助以后以 `--target` 为准。
    let mut target_raw = args
        .get("target")
        .or_else(|| args.get("to"))
        .map(|s| s.to_string());
    let mut out_raw = args
        .positional(1)
        .or_else(|| args.get("out"))
        .map(|s| s.to_string());
    // 预设：project.json 的 presets 可以补 target / out
    if let Some(preset_name) = args.get("preset") {
        let project = s.project()?;
        let Some(preset) = project.manifest().presets.iter().find(|p| p.name == preset_name) else {
            return Err(Fail::not_found(format!(
                "预设不存在: {preset_name}（project.json 的 presets）"
            )));
        };
        if target_raw.is_none() {
            target_raw = Some(preset.target.clone());
        }
        if out_raw.is_none() {
            out_raw = preset
                .options
                .get("out")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
        }
    }
    let target_raw = target_raw.ok_or_else(|| {
        Fail::general("缺少 --target 目标格式（md / docx / html / plain），或用 --preset")
    })?;
    let target = match target_raw.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "md" | "markdown" => Target::Markdown,
        "html" | "htm" => Target::Html,
        "plain" | "txt" | "text" => Target::Plain,
        "docx" => Target::Docx,
        other => {
            return Err(Fail::unsupported(format!(
                "--to {other} 不支持；可选 md / docx / html / plain"
            )));
        }
    };
    let out_raw = out_raw.ok_or_else(|| Fail::general("缺少 --out 输出文件路径"))?;
    let out_abs = ctx::absolute(Path::new(&out_raw));

    let text = s.read_text(&d)?;
    let opts = DocxOptions {
        title: Some(d.rel.clone()),
        base_dir: Some(s.root.clone()),
        ..Default::default()
    };
    let exported = orditex_convert::export(&text, target, &opts)?;
    let bytes: usize;
    let mut warnings: Vec<String> = exported.warnings().to_vec();
    match &exported {
        Exported::Text(t) => {
            bytes = t.len();
            if !s.dry_run {
                s.write_new(&out_abs, t)?;
            }
        }
        Exported::Docx(e) => {
            bytes = e.bytes.len();
            if !s.dry_run {
                if let Some(parent) = out_abs.parent() {
                    if !parent.as_os_str().is_empty() {
                        orditex_store::util::ensure_dir(parent)?;
                    }
                }
                orditex_store::write_atomic(&out_abs, &e.bytes)?;
            }
        }
    }
    if warnings.is_empty() {
        warnings.push("无降级项".to_string());
    }
    let data = json!({
        "path": d.label(),
        "to": target_raw,
        "out": out_abs.display().to_string(),
        "bytes": bytes,
        "dry_run": s.dry_run,
        "warnings": warnings,
    });
    Ok(Outcome::new(data).human(format!(
        "export  {}  → {}  {} 字节{}\n",
        d.label(),
        out_abs.display(),
        bytes,
        if s.dry_run { "  [dry-run]" } else { "" }
    )))
}