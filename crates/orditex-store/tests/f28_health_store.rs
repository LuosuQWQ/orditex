//! F-28 存储层验收（一）：工程体检 `check_project` 与安全修复 `fix_project(_with)`。
//! 覆盖：缺失文档、冲突副本、未登记文档、manifest 缺失/损坏/不安全路径、WAL 各状态、锁各状态、
//! 快照各状态、临时文件、缓存损坏、只读扫描不改盘、修复回执、幂等、部分失败如实返回。

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use orditex_store::locks::{LockInfo, LockManager};
use orditex_store::{
    check_project, fix_project, fix_project_with, FixOptions, FixStatus, HealthReport,
    Project, SnapshotStore,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn tmp(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("orditex-f28h-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(root: &Path, rel: &str, body: &[u8]) {
    let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(p, body).unwrap();
}

fn dead_pid() -> u32 {
    let mut c = Command::new("cmd").args(["/C", "exit"]).spawn().unwrap();
    let pid = c.id();
    let _ = c.wait();
    for _ in 0..50 {
        if !orditex_store::pid_alive(pid) {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("子进程 pid {pid} 一直活着，测试环境异常");
}

fn new_project(tag: &str, docs: &[(&str, &str)]) -> PathBuf {
    let root = tmp(tag);
    let _ = Project::create(&root, "F28 体检测试工程").unwrap();
    for (rel, body) in docs {
        write(&root, rel, body.as_bytes());
    }
    let (_p, _) = Project::open_and_sync(&root).unwrap();
    root
}

fn codes(r: &HealthReport) -> Vec<&'static str> {
    r.items.iter().map(|i| i.code).collect()
}

fn find<'a>(r: &'a HealthReport, code: &str) -> Vec<&'a orditex_store::HealthItem> {
    r.items.iter().filter(|i| i.code == code).collect()
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)).exists()
}

fn snapshot_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, fs::read(&p).unwrap()));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn clear_ro(p: &Path) {
    if let Ok(m) = fs::metadata(p) {
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(p) {
                for e in rd.flatten() {
                    clear_ro(&e.path());
                }
            }
        }
        let mut perms = m.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(p, perms);
        }
    }
}

fn cleanup(root: &Path) {
    clear_ro(root);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn clean_project_is_clean_and_fix_is_noop() {
    let root = new_project("clean", &[("第一章.md", "# 第一章\n\n正文。\n"), ("第一卷/序.md", "序言\n")]);
    let r = check_project(&root).unwrap();
    assert!(r.clean, "干净工程不应有发现：{:?}", r.items);
    assert!(r.healthy);
    assert_eq!((r.error_count, r.warning_count, r.info_count, r.fixable_count), (0, 0, 0, 0));
    assert_eq!(codes(&r), Vec::<&str>::new());

    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty());
    assert_eq!((f.applied, f.failed, f.skipped, f.would_apply), (0, 0, 0, 0));
    assert!(f.all_fixable_done);
    assert_eq!(f.bytes_freed, 0);
    cleanup(&root);
}

#[test]
fn missing_doc_conflict_copy_and_unregistered_are_report_only() {
    let root = new_project("missing", &[("第一章.md", "# 第一章\n\n原文。\n"), ("第二章.md", "第二章原文\n")]);
    // 删掉一篇 manifest 登记过的正文；写一个冲突副本；再写一篇未登记的新稿
    fs::remove_file(root.join("第二章.md")).unwrap();
    write(&root, "第一章 (1).md", "冲突副本里的内容\n".as_bytes());
    write(&root, "新稿.md", "未登记的新稿\n".as_bytes());
    let before = snapshot_tree(&root);

    let r = check_project(&root).unwrap();
    assert!(!r.healthy);
    assert!(!r.clean);
    let missing = find(&r, "doc.missing");
    assert_eq!(missing.len(), 1, "{:?}", r.items);
    assert_eq!(missing[0].path, "第二章.md");
    assert_eq!(missing[0].doc.as_deref(), Some("第二章.md"));
    assert_eq!(missing[0].severity, orditex_store::Severity::Error);
    assert!(!missing[0].fixable);
    assert!(missing[0].fix_action.is_none());

    let conflicts = find(&r, "conflict.copy");
    assert_eq!(conflicts.len(), 1, "{:?}", r.items);
    assert_eq!(conflicts[0].path, "第一章 (1).md");
    assert_eq!(conflicts[0].doc.as_deref(), Some("第一章.md"));
    assert_eq!(conflicts[0].severity, orditex_store::Severity::Warning);
    assert!(!conflicts[0].fixable);

    let unreg = find(&r, "doc.unregistered");
    assert!(unreg.iter().any(|i| i.path == "新稿.md"), "{:?}", r.items);
    assert!(unreg.iter().all(|i| !i.fixable));

    // 扫描只读：磁盘一个字节都不变
    assert_eq!(snapshot_tree(&root), before);

    // 一键修复不碰稿件 / 不碰冲突副本 / 不碰 manifest
    let manifest_before = fs::read(root.join(".orditex/project.json")).unwrap();
    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty(), "只报告项不该产生修复回执：{:?}", f.receipts);
    assert!(exists(&root, "第二章.md") == false);
    assert_eq!(fs::read(root.join("第一章 (1).md")).unwrap(), "冲突副本里的内容\n".as_bytes());
    assert_eq!(fs::read(root.join("新稿.md")).unwrap(), "未登记的新稿\n".as_bytes());
    assert_eq!(fs::read(root.join(".orditex/project.json")).unwrap(), manifest_before);
    assert_eq!(snapshot_tree(&root), before);
    // 修复后这些问题仍在报告里
    assert_eq!(f.after.error_count, 1);
    assert_eq!(f.after.fixable_count, 0);
    assert!(f.all_fixable_done);
    cleanup(&root);
}

#[test]
fn manifest_missing_corrupt_unsafe_and_root_missing() {
    // 根目录不存在 → Err NotFound
    let ghost = std::env::temp_dir().join(format!("orditex-f28h-ghost-{}", std::process::id()));
    let _ = fs::remove_dir_all(&ghost);
    let e = check_project(&ghost).unwrap_err();
    assert_eq!(e.code, orditex_core::ErrCode::NotFound);

    // 有目录没清单 → manifest.missing（error，不可修，不造文件）
    let empty = tmp("nomanifest");
    let r = check_project(&empty).unwrap();
    let m = find(&r, "manifest.missing");
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].severity, orditex_store::Severity::Error);
    assert!(!m[0].fixable);
    assert!(!m[0].advice.is_empty());
    let f = fix_project(&empty).unwrap();
    assert!(f.receipts.is_empty());
    assert!(!exists(&empty, ".orditex/project.json"));
    assert!(f.after.items.iter().any(|i| i.code == "manifest.missing"));
    cleanup(&empty);

    // 清单损坏 → manifest.corrupt，不自动重写
    let root = new_project("corrupt", &[("第一章.md", "正文\n")]);
    write(&root, ".orditex/project.json", b"{ this is not json");
    let r = check_project(&root).unwrap();
    assert!(codes(&r).contains(&"manifest.corrupt"), "{:?}", r.items);
    assert!(find(&r, "manifest.corrupt")[0].severity == orditex_store::Severity::Error);
    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty());
    assert_eq!(fs::read(root.join(".orditex/project.json")).unwrap(), b"{ this is not json");
    cleanup(&root);

    // 清单里塞入越界路径 → manifest.unsafe_path，且不会按它去读/删工程外的文件
    let root = new_project("unsafe", &[("第一章.md", "正文\n")]);
    let outside = root.parent().unwrap().join(format!("f28-escape-{}.md", std::process::id()));
    fs::write(&outside, b"outside").unwrap();
    let mut mf: serde_json::Value = serde_json::from_slice(&fs::read(root.join(".orditex/project.json")).unwrap()).unwrap();
    mf["roots"].as_array_mut().unwrap().push(serde_json::json!({
        "path": "../f28-escape.md", "title": "越界", "kind": "doc"
    }));
    fs::write(root.join(".orditex/project.json"), serde_json::to_vec_pretty(&mf).unwrap()).unwrap();
    let r = check_project(&root).unwrap();
    let unsafe_items = find(&r, "manifest.unsafe_path");
    assert!(!unsafe_items.is_empty(), "应报 manifest.unsafe_path：{:?}", r.items);
    assert!(unsafe_items.iter().all(|i| !i.fixable && i.severity == orditex_store::Severity::Error));
    assert!(!r.items.iter().any(|i| i.code == "doc.missing" && i.path.contains("escape")), "越界路径不应被拿去查磁盘：{:?}", r.items);
    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty());
    assert!(outside.is_file(), "工程外的文件不得被触碰");
    fs::remove_file(&outside).unwrap();
    cleanup(&root);
}

fn wal_line(seq: u64, doc: &str, text: &str) -> String {
    format!("{{\"seq\":{seq},\"doc\":{},\"start\":0,\"end\":0,\"text\":{},\"ts\":\"2026-12-15T00:00:00Z\"}}\n", serde_json::to_string(doc).unwrap(), serde_json::to_string(text).unwrap())
}

#[test]
fn wal_states_report_and_fix_only_safe_ones() {
    let root = new_project("wal", &[("第一章.md", "第一章正文\n")]);
    let wal = root.join(".orditex/wal");
    fs::create_dir_all(&wal).unwrap();
    // 对应现存文档的 WAL：有待重放编辑 → wal.pending（info，只报告）
    write(&root, ".orditex/wal/第一章.wal", format!("{}{}", wal_line(1, "第一章.md", "甲"), wal_line(2, "第一章.md", "乙")).as_bytes());
    write(&root, ".orditex/wal/第一章.applied", b"{\"hash\":1,\"seq\":2}");
    // 孤儿 WAL：文档不存在也不在 manifest → wal.orphan（warning，只报告）
    write(&root, ".orditex/wal/旧稿.wal", wal_line(1, "旧稿.md", "旧稿的未落盘内容").as_bytes());
    // 空 WAL → wal.empty（可安全清理）
    write(&root, ".orditex/wal/空.wal", b"");
    // 只有空白也算空
    write(&root, ".orditex/wal/空白.wal", b"  \r\n\t\n");
    // 解析不出记录的残尾 → wal.unreadable（只报告）
    write(&root, ".orditex/wal/残尾.wal", "{\"seq\":1,\"doc\":\"第一章.md\"".as_bytes());
    // 没有对应 WAL 的水印 → wal.applied_orphan（可安全清理）
    write(&root, ".orditex/wal/孤.applied", b"{\"hash\":1,\"seq\":1}");
    // 非 WAL 文件不认
    write(&root, ".orditex/wal/notes.txt", b"user note");

    let r = check_project(&root).unwrap();
    let pending = find(&r, "wal.pending");
    assert_eq!(pending.len(), 1, "{:?}", r.items);
    assert_eq!(pending[0].severity, orditex_store::Severity::Info);
    assert!(!pending[0].fixable);
    let orphan = find(&r, "wal.orphan");
    assert_eq!(orphan.len(), 1, "{:?}", r.items);
    assert_eq!(orphan[0].doc.as_deref(), Some("旧稿.md"));
    assert_eq!(orphan[0].severity, orditex_store::Severity::Warning);
    assert!(!orphan[0].fixable);
    let empty_wal: Vec<_> = find(&r, "wal.empty").iter().map(|i| i.path.clone()).collect();
    assert_eq!(empty_wal, vec![".orditex/wal/空.wal".to_string(), ".orditex/wal/空白.wal".to_string()]);
    assert!(find(&r, "wal.empty").iter().all(|i| i.fixable));
    let unreadable = find(&r, "wal.unreadable");
    assert_eq!(unreadable.len(), 1, "{:?}", r.items);
    assert_eq!(unreadable[0].path, ".orditex/wal/残尾.wal");
    assert!(!unreadable[0].fixable);
    let orphan_mark: Vec<_> = find(&r, "wal.applied_orphan").iter().map(|i| i.path.clone()).collect();
    assert_eq!(orphan_mark, vec![".orditex/wal/孤.applied".to_string()]);
    assert!(find(&r, "wal.applied_orphan")[0].fixable);
    // 第一章的 WAL 有对应水印，不应被当孤儿水印
    assert!(!r.items.iter().any(|i| i.code == "wal.applied_orphan" && i.path.contains("第一章")));
    assert!(r.fixable_count == 3, "fixable = 两个空 WAL + 一个孤儿水印：{:?}", r.items.iter().filter(|i| i.fixable).collect::<Vec<_>>());

    // 预演：不删任何东西
    let dry = fix_project_with(&root, &FixOptions { dry_run: true }).unwrap();
    assert_eq!((dry.applied, dry.would_apply, dry.failed, dry.skipped), (0, 3, 0, 0));
    assert_eq!(dry.bytes_freed, 0);
    assert!(exists(&root, ".orditex/wal/空.wal") && exists(&root, ".orditex/wal/孤.applied"));
    assert_eq!(dry.after.fixable_count, 3);

    // 真修：只删两个空 WAL 与孤儿水印
    let orphan_wal_before = fs::read(root.join(".orditex/wal/旧稿.wal")).unwrap();
    let pending_before = fs::read(root.join(".orditex/wal/第一章.wal")).unwrap();
    let f = fix_project(&root).unwrap();
    assert_eq!((f.applied, f.failed, f.skipped, f.would_apply), (3, 0, 0, 0), "{:?}", f.receipts);
    assert!(f.receipts.iter().all(|x| x.status == FixStatus::Applied && x.action == match x.code {
        "wal.empty" => "delete_empty_wal",
        "wal.applied_orphan" => "delete_orphan_watermark",
        other => panic!("unexpected code {other}"),
    }));
    assert!(!exists(&root, ".orditex/wal/空.wal"));
    assert!(!exists(&root, ".orditex/wal/空白.wal"));
    assert!(!exists(&root, ".orditex/wal/孤.applied"));
    assert_eq!(fs::read(root.join(".orditex/wal/旧稿.wal")).unwrap(), orphan_wal_before, "孤儿 WAL 含稿件内容，不能被删/改");
    assert_eq!(fs::read(root.join(".orditex/wal/第一章.wal")).unwrap(), pending_before);
    assert!(exists(&root, ".orditex/wal/第一章.applied"));
    assert!(exists(&root, ".orditex/wal/残尾.wal"));
    assert!(exists(&root, ".orditex/wal/notes.txt"));
    assert_eq!(f.after.fixable_count, 0);
    assert!(f.all_fixable_done);
    // 幂等：再修一次没有任何动作
    let again = fix_project(&root).unwrap();
    assert!(again.receipts.is_empty());
    assert_eq!(again.after.items.len(), f.after.items.len());
    cleanup(&root);
}

#[test]
fn lock_states_active_is_left_alone_overdue_reported_stale_fixed() {
    let root = new_project("locks", &[("第一章.md", "正文\n")]);
    let locks_dir = root.join(".orditex/locks");
    fs::create_dir_all(&locks_dir).unwrap();
    let mgr = LockManager::new(&root);

    // 1) 真持有（当前进程活着）→ 不算问题，修复不碰
    let guard = mgr.try_lock("第一章.md").unwrap();
    let held_path = mgr.path_for("第一章.md");
    assert!(held_path.is_file());
    let r = check_project(&root).unwrap();
    assert!(!r.items.iter().any(|i| i.path.starts_with(".orditex/locks/") && i.code.starts_with("lock.")), "活锁不应被报告：{:?}", r.items);
    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty());
    assert!(held_path.is_file(), "活锁不能被删");
    drop(guard);
    assert!(!held_path.exists());
    fs::create_dir_all(&locks_dir).unwrap();

    // 2) 超时但仍由活进程持有 → lock.overdue，只报告
    let old = SystemTime::now() - Duration::from_secs(7 * 3600);
    let overdue = LockInfo::new("第一章.md", std::process::id(), old);
    fs::write(&held_path, serde_json::to_vec(&overdue).unwrap()).unwrap();
    // 3) 持有者已死 → lock.stale，可修
    let dead = dead_pid();
    let stale = LockInfo::new("第二章.md", dead, SystemTime::now());
    let stale_path = mgr.path_for("第二章.md");
    fs::write(&stale_path, serde_json::to_vec(&stale).unwrap()).unwrap();
    // 4) 锁文件内容损坏（pid 视为 0）→ lock.stale，可修
    let broken = locks_dir.join("broken.lock");
    fs::write(&broken, b"not-a-lock-json").unwrap();
    // 5) 过期的接管令牌 → lock.claim_stale，可修
    let old_claim = locks_dir.join("old.claim");
    fs::write(&old_claim, b"").unwrap();
    OpenOptions::new().write(true).open(&old_claim).unwrap().set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
    // 6) 新鲜的接管令牌 → 不报告，不删
    let fresh_claim = locks_dir.join("fresh.claim");
    fs::write(&fresh_claim, b"").unwrap();

    let r = check_project(&root).unwrap();
    let stale_items: Vec<_> = find(&r, "lock.stale").iter().map(|i| i.path.clone()).collect();
    assert_eq!(stale_items.len(), 2, "{:?}", r.items);
    assert!(stale_items.contains(&".orditex/locks/broken.lock".to_string()));
    assert!(stale_items.iter().any(|p| p.ends_with(".lock") && p != ".orditex/locks/broken.lock"));
    assert!(find(&r, "lock.stale").iter().all(|i| i.fixable && i.fix_action == Some("delete_stale_lock")));
    let over: Vec<_> = find(&r, "lock.overdue").iter().map(|i| i.path.clone()).collect();
    assert_eq!(over.len(), 1, "{:?}", r.items);
    assert!(over[0].ends_with(".lock"));
    assert!(!find(&r, "lock.overdue")[0].fixable);
    let claim_stale: Vec<_> = find(&r, "lock.claim_stale").iter().map(|i| i.path.clone()).collect();
    assert_eq!(claim_stale, vec![".orditex/locks/old.claim".to_string()]);
    assert!(find(&r, "lock.claim_stale")[0].fixable);
    assert!(!r.items.iter().any(|i| i.path.contains("fresh.claim")));

    let before_overdue = fs::read(&held_path).unwrap();
    let f = fix_project(&root).unwrap();
    assert_eq!((f.applied, f.failed, f.skipped), (3, 0, 0), "{:?}", f.receipts);
    assert!(!stale_path.exists(), "死进程的锁应被清理");
    assert!(!broken.exists(), "损坏的锁应被清理");
    assert!(!old_claim.exists(), "过期接管令牌应被清理");
    assert!(held_path.is_file(), "活进程持有的超时锁不能被删");
    assert_eq!(fs::read(&held_path).unwrap(), before_overdue);
    assert!(fresh_claim.is_file(), "新鲜接管令牌不能被删");
    assert_eq!(f.after.fixable_count, 0);
    assert_eq!(find(&f.after, "lock.overdue").len(), 1, "超时活锁仍在报告里");
    // 幂等
    let again = fix_project(&root).unwrap();
    assert!(again.receipts.is_empty());
    clear_ro(&root);
    // 清掉剩下的锁文件再删目录
    let _ = fs::remove_file(&held_path);
    cleanup(&root);
}

#[test]
fn snapshot_states_are_all_report_only() {
    let root = new_project("snap", &[("第一章.md", "第一章当前正文\n"), ("第二章.md", "第二章当前正文\n")]);
    let store = SnapshotStore::new(&root);
    // 好快照（第二章）→ 不应有发现
    let _good = store.create("第二章.md", "第二章旧稿", Some("手动好快照")).unwrap();
    // 损坏内容块（第一章）：新快照写入统一内容库，不再有整篇 .md.lz4 文件
    let corrupt = store.create("第一章.md", "会坏掉的快照正文", Some("会坏")).unwrap();
    let hy = orditex_store::HistoryStore::new(&root);
    let corrupt_obj = hy.doc_blob(&corrupt.id, "第一章.md").unwrap().unwrap().chunks[0].clone();
    let corrupt_path = root.join(".orditex/history/objects").join(&corrupt_obj.hash[..2]).join(&corrupt_obj.hash);
    fs::write(&corrupt_path, b"this is not lz4").unwrap();
    // 缺内容块（第一章）
    let missing = store.create("第一章.md", "缺正文的快照", Some("会缺")).unwrap();
    let missing_obj = hy.doc_blob(&missing.id, "第一章.md").unwrap().unwrap().chunks[0].clone();
    let missing_path = root.join(".orditex/history/objects").join(&missing_obj.hash[..2]).join(&missing_obj.hash);
    fs::remove_file(&missing_path).unwrap();
    assert!(!store.body_path("第一章.md", &missing.id).exists(), "unified history must not write legacy whole-doc bodies");
    // 孤儿快照：文档不在工程里
    let orphan_dir = root.join(".orditex/snapshots/已删旧稿");
    fs::create_dir_all(&orphan_dir).unwrap();
    let orphan_meta = serde_json::json!({"id":"20260101-000000","doc":"已删旧稿.md","ts":"2026-01-01T00:00:00Z","bytes":3,"hash":1});
    fs::write(orphan_dir.join("20260101-000000.json"), serde_json::to_vec(&orphan_meta).unwrap()).unwrap();
    fs::write(orphan_dir.join("20260101-000000.md.lz4"), b"whatever").unwrap();
    // 归属不符：第一章的快照被放进别的目录
    let foreign_dir = root.join(".orditex/snapshots/错目录");
    fs::create_dir_all(&foreign_dir).unwrap();
    let foreign_meta = serde_json::json!({"id":"20260101-000001","doc":"第一章.md","ts":"2026-01-01T00:00:00Z","bytes":3,"hash":1});
    fs::write(foreign_dir.join("20260101-000001.json"), serde_json::to_vec(&foreign_meta).unwrap()).unwrap();
    // 元数据损坏（旧格式遗留目录；新快照本身不再写这里）
    fs::create_dir_all(root.join(".orditex/snapshots/第一章")).unwrap();
    fs::write(root.join(".orditex/snapshots/第一章/20260101-000002.json"), b"{not json").unwrap();
    // 只有正文没有清单
    fs::write(root.join(".orditex/snapshots/第一章/20990101-000000.md.lz4"), b"orphan body").unwrap();

    let tree = snapshot_tree(&root);
    let r = check_project(&root).unwrap();
    let corrupt_items = find(&r, "history.object_corrupt");
    assert_eq!(corrupt_items.len(), 1, "{:?}", r.items);
    assert_eq!(corrupt_items[0].doc.as_deref(), Some("第一章.md"));
    assert!(corrupt_items[0].message.contains(&corrupt_obj.hash));
    let missing_items = find(&r, "history.object_missing");
    assert_eq!(missing_items.len(), 1, "{:?}", r.items);
    assert!(missing_items[0].message.contains(&missing_obj.hash));
    assert!(missing_items[0].message.contains(&missing.id), "reports the affected version");
    let orphan_items = find(&r, "snapshot.orphan");
    assert_eq!(orphan_items.len(), 1, "{:?}", r.items);
    assert_eq!(orphan_items[0].doc.as_deref(), Some("已删旧稿.md"));
    let foreign_items = find(&r, "snapshot.foreign");
    assert_eq!(foreign_items.len(), 1, "{:?}", r.items);
    assert_eq!(foreign_items[0].doc.as_deref(), Some("第一章.md"));
    let bad_meta = find(&r, "snapshot.meta_corrupt");
    assert_eq!(bad_meta.len(), 1, "{:?}", r.items);
    let orphan_body = find(&r, "snapshot.orphan_body");
    assert_eq!(orphan_body.len(), 1, "{:?}", r.items);
    assert!(orphan_body[0].path.ends_with("20990101-000000.md.lz4"));
    // 好快照不被报告
    assert!(!r.items.iter().any(|i| i.path.contains("/第二章/") || i.doc.as_deref() == Some("第二章.md")), "好快照不应被报告：{:?}", r.items);
    // 快照类全部只报告，不可自动修复
    for it in &r.items {
        if it.code.starts_with("snapshot.") || it.code.starts_with("history.") {
            assert!(!it.fixable, "快照/历史项不应可自动修复：{it:?}");
            assert!(it.severity == orditex_store::Severity::Warning);
        }
    }
    assert_eq!(r.fixable_count, 0);
    let f = fix_project(&root).unwrap();
    assert!(f.receipts.is_empty());
    assert_eq!(snapshot_tree(&root), tree, "体检/修复不得改动任何快照文件");
    cleanup(&root);
}

#[test]
fn temp_residue_and_corrupt_cache() {
    let root = new_project("temp", &[("第一章.md", "正文\n")]);
    let dead = dead_pid();
    let live = std::process::id();
    fs::create_dir_all(root.join(".orditex")).unwrap();
    // .orditex 里的死进程临时文件 → 可安全清理
    let meta_tmp = format!(".orditex/.stats.json.{dead}.0.tmp");
    write(&root, &meta_tmp, b"{\"half\":");
    // 稿件目录里的死进程临时文件 → 只报告（可能是更新的未提交内容）
    let doc_tmp = format!(".第一章.md.{dead}.1.tmp");
    write(&root, &doc_tmp, "比正文更新的内容".as_bytes());
    // 活进程的临时文件 → 正在进行中，不报告、不删
    let live_tmp = format!(".第一章.md.{live}.0.tmp");
    write(&root, &live_tmp, b"in progress");
    // 普通隐藏文件 / 非临时名不误报
    write(&root, ".DS_Store", b"junk");
    write(&root, ".something.tmp", b"not atomic pattern");
    // 辅助缓存损坏
    write(&root, ".orditex/stats.json", b"{broken");
    write(&root, ".orditex/mentions.json", "{\"terms\":[\"甲\"]}".as_bytes());

    let r = check_project(&root).unwrap();
    let meta_items = find(&r, "temp.meta");
    assert_eq!(meta_items.len(), 1, "{:?}", r.items);
    assert_eq!(meta_items[0].path, format!(".orditex/.stats.json.{dead}.0.tmp"));
    assert!(meta_items[0].fixable);
    assert_eq!(meta_items[0].fix_action, Some("delete_stale_temp"));
    assert_eq!(meta_items[0].severity, orditex_store::Severity::Info);
    let doc_items = find(&r, "temp.manuscript");
    assert_eq!(doc_items.len(), 1, "{:?}", r.items);
    assert_eq!(doc_items[0].path, doc_tmp);
    assert!(!doc_items[0].fixable);
    assert_eq!(doc_items[0].severity, orditex_store::Severity::Warning);
    assert!(!r.items.iter().any(|i| i.path.contains(&live_tmp) || i.path == ".DS_Store" || i.path == ".something.tmp"), "{:?}", r.items);
    let cache = find(&r, "cache.corrupt");
    assert_eq!(cache.len(), 1, "{:?}", r.items);
    assert_eq!(cache[0].path, ".orditex/stats.json");
    assert!(!cache[0].fixable);

    let f = fix_project(&root).unwrap();
    assert_eq!((f.applied, f.failed, f.skipped), (1, 0, 0), "{:?}", f.receipts);
    assert!(!exists(&root, &meta_tmp));
    assert!(exists(&root, &doc_tmp), "稿件旁的临时文件不能被自动删");
    assert_eq!(fs::read(root.join(&doc_tmp)).unwrap(), "比正文更新的内容".as_bytes());
    assert!(exists(&root, &live_tmp));
    assert!(exists(&root, ".DS_Store"));
    assert_eq!(fs::read(root.join(".orditex/stats.json")).unwrap(), b"{broken");
    assert_eq!(fs::read(root.join(".orditex/mentions.json")).unwrap(), "{\"terms\":[\"甲\"]}".as_bytes());
    assert_eq!(f.after.fixable_count, 0);
    let again = fix_project(&root).unwrap();
    assert!(again.receipts.is_empty());
    cleanup(&root);
}

#[cfg(windows)]
#[test]
fn partial_failure_is_reported_and_retry_succeeds() {
    let root = new_project("partial", &[("第一章.md", "正文\n")]);
    let locks = root.join(".orditex/locks");
    fs::create_dir_all(&locks).unwrap();
    let dead = dead_pid();
    let bad = locks.join("bad.lock");
    let good = locks.join("good.lock");
    fs::write(&bad, serde_json::to_vec(&LockInfo::new("甲.md", dead, SystemTime::now())).unwrap()).unwrap();
    fs::write(&good, serde_json::to_vec(&LockInfo::new("乙.md", dead, SystemTime::now())).unwrap()).unwrap();
    // 用一个只允许共享读、不允许删除的句柄占住 bad.lock：
    // apply_fix 能重新读取并判定它失效，但删除时会被系统拒绝 → 制造一个真实失败
    use std::os::windows::fs::OpenOptionsExt;
    let held_file = OpenOptions::new().read(true).write(true).share_mode(1).open(&bad).unwrap();

    let f = fix_project(&root).unwrap();
    assert_eq!(f.failed, 1, "{:?}", f.receipts);
    assert_eq!(f.applied, 1, "{:?}", f.receipts);
    let failed = f.receipts.iter().find(|r| r.status == FixStatus::Failed).unwrap();
    assert_eq!(failed.path, ".orditex/locks/bad.lock");
    assert!(failed.message.contains("删除失败"), "失败原因不能为空：{}", failed.message);
    assert!(bad.is_file(), "失败项文件仍在原处");
    assert!(!good.exists());
    assert_eq!(f.after.fixable_count, 1, "失败项应仍在修复后的体检里");
    assert!(!f.all_fixable_done);
    assert!(f.summary.contains("失败 1 项"));

    // 放开占用后重试 → 修好
    drop(held_file);
    let again = fix_project(&root).unwrap();
    assert_eq!((again.applied, again.failed), (1, 0), "{:?}", again.receipts);
    assert!(!bad.exists());
    assert!(again.all_fixable_done);
    cleanup(&root);
}
