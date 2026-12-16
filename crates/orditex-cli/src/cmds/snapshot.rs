//! 快照组（4 条）：create / list / diff / restore。
//!
//! 快照的创建、列表、恢复全部在 `orditex_store::SnapshotStore`；CLI 只做 diff 展示。

use orditex_core::CommandId;
use orditex_store::SnapshotStore;
use serde_json::json;

use crate::args::Args;
use crate::audit::AuditRec;
use crate::cmds::session_for_path;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

pub fn create(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let text = s.read_text(&d)?;
    let label = args.get("label").map(|s| s.to_string());
    let store = SnapshotStore::new(&s.root);
    let meta = store.create(&d.rel, &text, label.as_deref())?;
    let h = ctx::hash_text(&text);
    s.record_raw(
        AuditRec::new(id.spec().id, &d.label())
            .hashes(h, h)
            .snapshot(Some(meta.id.clone()))
            .range(label.as_deref()),
    );
    let data = json!({
        "id": meta.id,
        "path": d.label(),
        "ts": meta.ts,
        "bytes": meta.bytes,
        "hash": ctx::hex(meta.hash),
        "label": meta.label,
    });
    Ok(Outcome::new(data).human(format!(
        "snapshot.create  {}  {}  {} 字节  hash={}\n",
        d.label(),
        meta.id,
        meta.bytes,
        ctx::hex(meta.hash)
    )))
}

pub fn list(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let store = SnapshotStore::new(&s.root);
    let metas = store.list(&d.rel)?;
    let items: Vec<serde_json::Value> = metas
        .iter()
        .map(|m| {
            json!({
                "id": m.id,
                "doc": m.doc,
                "ts": m.ts,
                "label": m.label,
                "bytes": m.bytes,
                "hash": ctx::hex(m.hash),
            })
        })
        .collect();
    let data = json!({ "path": d.label(), "count": items.len(), "snapshots": items });
    let mut human = format!("{}  共 {} 个快照：\n", d.label(), items.len());
    for it in &items {
        human.push_str(&format!(
            "  {}  {}  {} 字节  {}\n",
            it["id"].as_str().unwrap_or("-"),
            it["ts"].as_str().unwrap_or("-"),
            it["bytes"],
            it["label"].as_str().unwrap_or("-")
        ));
    }
    Ok(Outcome::new(data).human(human))
}

pub fn diff(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let snap_id = args
        .positional(1)
        .or_else(|| args.get("id"))
        .ok_or_else(|| Fail::general("缺少快照 <id>（`snapshot.list` 拿）"))?
        .to_string();
    let store = SnapshotStore::new(&s.root);
    let meta = store.read_meta(&d.rel, &snap_id)?;
    let old = store.read_body(&meta)?;
    let new = s.read_text(&d)?;
    let diff = diff_lines(&old, &new);
    let data = json!({
        "path": d.label(),
        "id": meta.id,
        "snapshot_ts": meta.ts,
        "identical": old == new,
        "added": diff.added,
        "removed": diff.removed,
        "hunks": diff.hunks,
        "hash_snapshot": ctx::hex(ctx::hash_text(&old)),
        "hash_current": ctx::hex(ctx::hash_text(&new)),
    });
    let mut human = format!(
        "snapshot.diff  {}  {}  +{} -{}\n",
        d.label(),
        meta.id,
        diff.added,
        diff.removed
    );
    for h in &data["hunks"].as_array().cloned().unwrap_or_default() {
        for line in h["removed"].as_array().cloned().unwrap_or_default() {
            human.push_str(&format!("- {}\n", line.as_str().unwrap_or("")));
        }
        for line in h["added"].as_array().cloned().unwrap_or_default() {
            human.push_str(&format!("+ {}\n", line.as_str().unwrap_or("")));
        }
    }
    Ok(Outcome::new(data).human(human))
}

pub fn restore(id: CommandId, args: &Args) -> Res<Outcome> {
    let (s, d) = session_for_path(id, args)?;
    let snap_id = args
        .positional(1)
        .or_else(|| args.get("id"))
        .ok_or_else(|| Fail::general("缺少快照 <id>（`snapshot.list` 拿）"))?
        .to_string();
    let current = s.read_for_write(&d)?;
    s.check_expect(ctx::hash_text(&current))?;
    if s.dry_run {
        let store = SnapshotStore::new(&s.root);
        let meta = store.read_meta(&d.rel, &snap_id)?;
        let body = store.read_body(&meta)?;
        let data = json!({
            "path": d.label(),
            "id": meta.id,
            "dry_run": true,
            "hash_before": ctx::hex(ctx::hash_text(&current)),
            "hash_after": ctx::hex(ctx::hash_text(&body)),
        });
        return Ok(Outcome::new(data).human(format!(
            "[dry-run] snapshot.restore  {}  {}\n",
            d.label(),
            snap_id
        )));
    }
    // 写之前必须抢锁：以前 restore 全程不加锁，别人（GUI）持有该文档时 `doc.patch` 被拒，
    // `snapshot.restore` 却照样覆盖正文（DS-09）。锁内重读一次，别拿锁外那份旧底稿算 hash。
    let _lock = s.lock(&d)?;
    let current = s.read_for_write(&d)?;
    s.check_expect(ctx::hash_text(&current))?;
    let store = SnapshotStore::new(&s.root);
    let outcome = store.restore(&d.rel, &snap_id)?;
    let before = ctx::hash_text(&current);
    let after = ctx::hash_text(&outcome.text);
    s.record_raw(
        AuditRec::new(id.spec().id, &d.label())
            .hashes(before, after)
            .snapshot(Some(outcome.safety.id.clone()))
            .range(Some(&snap_id)),
    );
    let data = json!({
        "path": d.label(),
        "id": outcome.restored.id,
        "restored_ts": outcome.restored.ts,
        "safety_snapshot": outcome.safety.id,
        "hash_before": ctx::hex(before),
        "hash_after": ctx::hex(after),
        "bytes": outcome.text.len(),
        "encoding": outcome.encoding.name(),
        "newline": outcome.newline.name(),
    });
    Ok(Outcome::new(data).human(format!(
        "snapshot.restore  {}  {}  {}→{}  恢复前快照={}\n",
        d.label(),
        outcome.restored.id,
        ctx::hex(before),
        ctx::hex(after),
        outcome.safety.id
    )))
}

struct Diff {
    added: usize,
    removed: usize,
    hunks: Vec<serde_json::Value>,
}

/// 行级 diff：去掉公共前后缀后，把中间块前后对照列出来（不是最小编辑脚本，够看）。
fn diff_lines(old: &str, new: &str) -> Diff {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let removed: Vec<String> = a[pre..a.len() - suf].iter().map(|s| s.to_string()).collect();
    let added: Vec<String> = b[pre..b.len() - suf].iter().map(|s| s.to_string()).collect();
    let hunks = if removed.is_empty() && added.is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "line": pre + 1,
            "removed": removed.iter().take(200).cloned().collect::<Vec<_>>(),
            "added": added.iter().take(200).cloned().collect::<Vec<_>>(),
        })]
    };
    Diff { added: added.len(), removed: removed.len(), hunks }
}