//! 工程组（3 条）：proj.new / proj.open / proj.info。
//!
//! manifest 的读写、磁盘扫描合并全在 `orditex_store::Project`，CLI 只做参数翻译。

use serde_json::json;

use orditex_core::CommandId;
use orditex_store::Project;

use crate::args::Args;
use crate::audit::AuditRec;
use crate::cmds::{dir_arg, require_dir_arg};
use crate::ctx::{self, Session};
use crate::out::{Fail, Outcome, Res};

pub fn new(id: CommandId, args: &Args) -> Res<Outcome> {
    let dir = require_dir_arg(args)?;
    if dir.join(".orditex").join("project.json").is_file() {
        return Err(Fail::conflict(format!(
            "{} 已经是 orditex 工程（.orditex/project.json 已存在）",
            dir.display()
        )));
    }
    let title = args
        .get("title")
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            dir.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "未命名工程".to_string())
        });
    let project = Project::create(&dir, &title)?;
    let s = Session::new(ctx::find_root(&dir), id, args)?;
    s.record_raw(AuditRec::new(id.spec().id, &dir.display().to_string()));
    let report = project.report();
    let data = json!({
        "root": project.root().display().to_string(),
        "title": project.manifest().title,
        "version": project.manifest().version,
        "docs": report.docs,
        "folders": report.folders,
        "externals": report.externals,
        "summary": report.summary(),
        "gitignore": project.root().join(".gitignore").exists(),
    });
    Ok(Outcome::new(data).human(format!(
        "proj.new  {}  「{}」  {} 章 / {} 目录 / {} 外部资源\n",
        project.root().display(),
        project.manifest().title,
        report.docs,
        report.folders,
        report.externals
    )))
}

pub fn open(_id: CommandId, args: &Args) -> Res<Outcome> {
    let dir = require_dir_arg(args)?;
    let (project, wrote) = Project::open_and_sync(&dir)?;
    let report = project.report();
    let data = json!({
        "root": project.root().display().to_string(),
        "title": project.manifest().title,
        "version": project.manifest().version,
        "docs": report.docs,
        "folders": report.folders,
        "externals": report.externals,
        "added": report.added,
        "missing": report.missing,
        "conflicts": report.conflict_count(),
        "manifest_written": wrote,
        "summary": report.summary(),
    });
    Ok(Outcome::new(data).human(format!(
        "proj.open  {}  {}{}\n",
        project.root().display(),
        report.summary(),
        if wrote { "  （已更新 project.json）" } else { "" }
    )))
}

pub fn info(_id: CommandId, args: &Args) -> Res<Outcome> {
    let dir = dir_arg(args)?;
    let project = Project::open(&dir)?;
    let manifest = project.manifest();
    let report = project.report();
    let tree = serde_json::to_value(&manifest.roots).map_err(|e| Fail::general(e.to_string()))?;
    let presets = serde_json::to_value(&manifest.presets).map_err(|e| Fail::general(e.to_string()))?;
    let data = json!({
        "root": project.root().display().to_string(),
        "title": manifest.title,
        "created": manifest.created,
        "version": manifest.version,
        "docs": report.docs,
        "folders": report.folders,
        "externals": report.externals,
        "missing": report.missing,
        "conflicts": report.conflict_count(),
        "settings": manifest.settings,
        "presets": presets,
        "tree": tree,
    });
    Ok(Outcome::new(data).human(format!(
        "proj.info  {}  「{}」  {} 章 / {} 目录  v{}\n",
        project.root().display(),
        manifest.title,
        report.docs,
        report.folders,
        manifest.version
    )))
}