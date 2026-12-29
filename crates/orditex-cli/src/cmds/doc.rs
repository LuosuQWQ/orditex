//! 文档组（9 条）：read / stat / patch / insert / delete / write / save / save_as / close。
//!
//! 所有文本修改都经过 `orditex_core::TextBuffer::replace`，落盘都经过
//! `orditex_store::Project::save_doc`（保持编码/BOM/换行）或 `atomic`。

use std::path::Path;

use orditex_core::{CommandId, TextBuffer};
use orditex_store::locks::LockManager;
use orditex_store::{encoding, SnapshotStore, Wal};
use serde_json::json;

use crate::args::{self, Args};
use crate::cmds::{range_of, session_for_path};

/// `--range` 必填：区间锚点取精确字节区间；单锚点取该行整行。
fn require_range(args: &Args, buf: &orditex_core::StringBuffer) -> Res<(usize, usize)> {
    range_of(args, buf)?.ok_or_else(|| Fail::general("缺少 --range 参数"))
}
use crate::ctx::{self, Doc, Session, WriteReport};
use crate::out::{Fail, Outcome, Res};

/// WriteReport → 统一输出（data + 人读一行 + audit 字段）。
pub fn outcome_from_report(
    cmd: &str,
    report: &WriteReport,
    d: &Doc,
    range: Option<&str>,
) -> Outcome {
    let rec = report.audit_rec(cmd, d).range(range);
    let mut human = String::new();
    if report.dry_run {
        human.push_str("[dry-run] ");
    }
    if !report.changed {
        human.push_str(&format!("{}  {}  未改动  hash={}\n", cmd, d.label(), ctx::hex(report.after)));
    } else {
        human.push_str(&format!(
            "{}  {}  {}  {}→{}  snapshot={}  {} 字节\n",
            cmd,
            d.label(),
            range.unwrap_or("-"),
            ctx::hex(report.before),
            ctx::hex(report.after),
            report.snapshot.as_deref().unwrap_or("-"),
            report.bytes
        ));
    }
    Outcome::new(report.to_json(d)).human(human).audit(rec.to_envelope())
}

pub fn read(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let dt = s.read_doc(&d)?;
    let text = dt.text;
    let buf = Session::buffer(&text);
    let (mut start, mut end) = (0usize, text.len());
    let mut range_desc: Option<String> = None;
    if let Some((a, b)) = range_of(args, &buf)? {
        // 区间**左闭右开、按字节精确**：`L1:1-L1:3` 只取「海风」。
        // 要整行用 `L<行>`（range_of 对单锚点已取整行）或 `--context`。
        start = a.min(text.len());
        end = b.min(text.len());
        range_desc = args.get("range").map(|s| s.to_string());
    }
    if let Some(n) = args.usize_of("context")? {
        let l1 = buf.byte_to_line_col(start).map(|(l, _)| l).unwrap_or(1);
        let probe = if end > start { end - 1 } else { start };
        let l2 = buf.byte_to_line_col(probe).map(|(l, _)| l).unwrap_or(l1);
        let first = l1.saturating_sub(n).max(1);
        let last = (l2 + n).min(buf.line_count());
        start = buf.line_to_byte(first).unwrap_or(start);
        end = match buf.line_to_byte(last + 1) {
            Some(p) => p,
            None => text.len(),
        };
    }
    let slice = buf.slice(start..end).to_string();
    let stats = ctx::text_stats(&text);
    let data = json!({
        "path": d.label(),
        "rel": d.rel,
        "abs": d.abs.display().to_string(),
        "range": range_desc,
        "start": start,
        "end": end,
        "hash": ctx::hex(ctx::hash_text(&text)),
        "bytes": stats["bytes"],
        "lines": stats["lines"],
        "chars": stats["chars"],
        "words": stats["words"],
        "encoding": dt.encoding.name(),
        "bom": dt.had_bom,
        "newline": dt.newline.name(),
        "had_errors": dt.had_errors,
        "text": slice,
    });
    let human = format!("{}（{} 字节，hash {}）\n", d.label(), text.len(), ctx::hex(ctx::hash_text(&text)));
    Ok(Outcome::new(data).raw(slice).human(human))
}

pub fn stat(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let dt = s.read_doc(&d)?;
    let stats = ctx::text_stats(&dt.text);
    let md = std::fs::metadata(&d.abs)?;
    let modified = md.modified().ok().map(orditex_store::rfc3339);
    let snapshots = SnapshotStore::new(&s.root).list(&d.rel).map(|v| v.len()).unwrap_or(0);
    // Pure standalone files are locked by the GUI in the per-file appdata state root;
    // project files keep their project-root lock. Read-only query: never creates state dirs.
    let project_has_manifest = s.root.join(".orditex").join("project.json").is_file();
    let locked = if project_has_manifest {
        LockManager::new(&s.root).is_held(&d.rel).unwrap_or(false)
    } else {
        let key = d.abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| d.rel.clone());
        let state_root = orditex_store::standalone::state_root_for(&d.abs);
        LockManager::new(&state_root).is_held(&key).unwrap_or(false)
    };
    let data = json!({
        "path": d.label(),
        "rel": d.rel,
        "abs": d.abs.display().to_string(),
        "hash": ctx::hex(ctx::hash_text(&dt.text)),
        "bytes": stats["bytes"],
        "disk_bytes": md.len(),
        "chars": stats["chars"],
        "lines": stats["lines"],
        "words": stats["words"],
        "encoding": dt.encoding.name(),
        "bom": dt.had_bom,
        "newline": dt.newline.name(),
        "had_errors": dt.had_errors,
        "readonly": md.permissions().readonly(),
        "locked": locked,
        "snapshots": snapshots,
        "modified": modified,
    });
    let human = format!(
        "{}  {} 字节  {} 行  {} 字  {}/{}  hash={}  快照 {} 个{}\n",
        d.label(),
        stats["bytes"],
        stats["lines"],
        stats["words"],
        dt.encoding.name(),
        dt.newline.name(),
        ctx::hex(ctx::hash_text(&dt.text)),
        snapshots,
        if locked { "  [被锁]" } else { "" }
    );
    Ok(Outcome::new(data).human(human))
}

pub fn patch(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let text = s.read_for_write(&d)?;
    let mut buf = Session::buffer(&text);
    let range_raw = args.require("range")?.to_string();
    let (a, b) = require_range(args, &buf)?;
    let new_piece = args.require_text("text")?;
    buf.replace(a..b, &new_piece)
        .map_err(|e| Fail::out_of_range(format!("{}（区间 {range_raw}）", e.message)))?;
    let new_full = buf.as_str().to_string();
    let report = s.apply(&d, &new_full, Some(&range_raw))?;
    Ok(outcome_from_report(id.spec().id, &report, &d, Some(&range_raw)))
}

pub fn insert(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let text = s.read_for_write(&d)?;
    let mut buf = Session::buffer(&text);
    let at_raw = args.require("at")?.to_string();
    let at = ctx::resolve_anchor(&buf, &at_raw)?;
    let new_piece = args.require_text("text")?;
    buf.replace(at..at, &new_piece)
        .map_err(|e| Fail::out_of_range(format!("{}（锚点 {at_raw}）", e.message)))?;
    let new_full = buf.as_str().to_string();
    let report = s.apply(&d, &new_full, Some(&at_raw))?;
    Ok(outcome_from_report(id.spec().id, &report, &d, Some(&at_raw)))
}

pub fn delete(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let text = s.read_for_write(&d)?;
    let mut buf = Session::buffer(&text);
    let range_raw = args.require("range")?.to_string();
    let (a, b) = require_range(args, &buf)?;
    buf.replace(a..b, "")
        .map_err(|e| Fail::out_of_range(format!("{}（区间 {range_raw}）", e.message)))?;
    let new_full = buf.as_str().to_string();
    let report = s.apply(&d, &new_full, Some(&range_raw))?;
    Ok(outcome_from_report(id.spec().id, &report, &d, Some(&range_raw)))
}

pub fn write(id: CommandId, args: &Args) -> Res<Outcome> {
    let src = args.require("from")?.to_string();
    let new_text = if src == "-" {
        args::read_stdin()?
    } else {
        let p = ctx::absolute(Path::new(&src));
        if !p.is_file() {
            return Err(Fail::not_found(format!("来源文件不存在: {}", p.display())));
        }
        encoding::decode(&orditex_store::util::read_bytes(&p)?).text
    };
    let (s, d) = session_for_path(id, args)?;
    if !d.abs.is_file() {
        // 新建整篇：expect-hash 必须显式声明 `absent`（否则视为哈希不符）
        if let Some(exp) = s.expect {
            if exp != ctx::ABSENT_HASH {
                return Err(Fail::hash_mismatch(
                    &ctx::hex(exp),
                    "absent",
                    "目标文件不存在，与 --expect-hash 声明不符",
                ));
            }
        }
        let after = ctx::hash_text(&new_text);
        if !s.dry_run {
            s.write_new(&d.abs, &new_text)?;
        }
        let report = WriteReport {
            before: 0,
            after,
            snapshot: None,
            changed: true,
            dry_run: s.dry_run,
            bytes: new_text.len(),
        };
        s.record(&report, &d, None);
        return Ok(outcome_from_report(id.spec().id, &report, &d, None));
    }
    let report = s.apply(&d, &new_text, None)?;
    Ok(outcome_from_report(id.spec().id, &report, &d, None))
}

pub fn save(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    if !d.abs.is_file() {
        return Err(Fail::not_found(format!("文件不存在: {}", d.abs.display())));
    }
    let wal = Wal::new(&s.root);
    let pending = wal.pending(&d.rel)?;
    if pending == 0 {
        let data = json!({
            "path": d.label(),
            "saved": false,
            "pending": 0,
            "reason": "没有待落盘的 WAL 记录（CLI 每次写入都已原子落盘）",
        });
        return Ok(Outcome::new(data)
            .human(format!("{}  无待落盘改动\n", d.label())));
    }
    let base = s.read_for_write(&d)?;
    // 生产恢复同样要求 .base 基准；旧版缺基准 WAL 不再自动重放。
    let replay = wal.replay_checked(&d.rel, &base)?;
    let report = s.apply(&d, &replay.text, Some("wal-replay"))?;
    let skipped: Vec<u64> = replay.skipped.iter().map(|r| r.seq).collect();
    if skipped.is_empty() {
        // 正文已落盘 → 先写水印，再删 WAL。删 WAL 会失败（杀毒 / OneDrive 占着句柄），
        // 没有水印时下次打开会把同一批编辑再放一遍（DS-02）。
        let seq = wal.last_seq(&d.rel);
        if seq > 0 {
            if let Ok(bytes) = orditex_store::util::read_bytes(&d.abs) {
                let hash = orditex_store::fnv1a64(encoding::decode(&bytes).text.as_bytes());
                let _ = wal.mark_applied(&d.rel, hash, seq);
            }
        }
        wal.cleanup(&d.rel)?;
    }
    // **有被跳过的记录就不能删 WAL**：那是用户崩溃前唯一的一份数据，删了就永久没了（ST-20）。
    // 以前照样 cleanup，只在人读那行里写一句「跳过 N 条」，JSON 里什么都没有。
    let mut outcome = outcome_from_report(id.spec().id, &report, &d, Some("wal-replay"));
    if !skipped.is_empty() {
        if let Some(obj) = outcome.data.as_object_mut() {
            obj.insert("skipped".into(), json!(skipped));
            obj.insert("wal_kept".into(), json!(true));
        }
    }
    outcome.human = if skipped.is_empty() {
        format!(
            "doc.save  {}  重放 {} 条 WAL（跳过 0 条，待落盘 {}）  {}→{}\n",
            d.label(),
            replay.applied,
            pending,
            ctx::hex(report.before),
            ctx::hex(report.after)
        )
    } else {
        format!(
            "doc.save  {}  重放 {} 条（跳过 {} 条：seq {:?}，WAL 已保留）  {}→{}\n",
            d.label(),
            replay.applied,
            skipped.len(),
            skipped,
            ctx::hex(report.before),
            ctx::hex(report.after)
        )
    };
    Ok(outcome)
}

pub fn save_as(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let to_raw = args.require("to")?.to_string();
    let text = s.read_text(&d)?;
    let target = s.doc_abs(ctx::absolute(Path::new(&to_raw)))?;
    let mut before = 0u64;
    if target.abs.is_file() {
        let existing = s.read_text(&target)?;
        before = ctx::hash_text(&existing);
        s.check_expect(before)?;
    }
    let after = ctx::hash_text(&text);
    if !s.dry_run {
        s.write_new(&target.abs, &text)?;
    }
    let report = WriteReport {
        before,
        after,
        snapshot: None,
        changed: true,
        dry_run: s.dry_run,
        bytes: text.len(),
    };
    s.record(&report, &target, None);
    Ok(outcome_from_report(id.spec().id, &report, &target, None))
}

pub fn close(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let lm = LockManager::new(&s.root);
    let released = lm.release(&d.rel)?;
    let data = json!({
        "path": d.label(),
        "closed": true,
        "lock_released": released,
    });
    Ok(Outcome::new(data).human(format!(
        "doc.close  {}  锁{}。\n",
        d.label(),
        if released { "已释放" } else { "本来就没有" }
    )))
}
