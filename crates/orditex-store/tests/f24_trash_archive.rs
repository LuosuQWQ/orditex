//! F-24 存储层验收：回收站（移动 / 列表 / 恢复 / 永久删除 / 清空 / 降级）+ 归档还原。
//!
//! 只用公开 API（Lead 接 GUI 时用的就是这些），临时目录在 crate 的 target 下。

use std::path::{Path, PathBuf};

use orditex_core::layout::NodeKind;
use orditex_core::ErrCode;
use orditex_store::{
    remove_dir_all_force, Project, RestoreOptions, SnapshotStore, TrashKind, TrashState, TrashStore,
    Wal,
};
use serde_json::json;

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f24-store-test");
    let _ = std::fs::create_dir_all(&base);
    let dir = base.join(format!("{tag}-{}", std::process::id()));
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(dir: &Path, rel: &str, bytes: &[u8]) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, bytes).unwrap();
}

/// 建工程 → 落盘若干文件 → 重新打开登记并保存。
fn project_with(tag: &str, files: &[(&str, &str)]) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    let _ = Project::create(&dir, "F24 测试工程").unwrap();
    for (rel, body) in files {
        write_file(&dir, rel, body.as_bytes());
    }
    let mut p = Project::open(&dir).unwrap();
    p.save_if_dirty().unwrap();
    (dir, p)
}

fn children_paths(p: &Project, parent: &str) -> Vec<String> {
    p.node(parent)
        .map(|n| n.children.iter().map(|c| c.path.clone()).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------- 删除进回收站

#[test]
fn trash_moves_original_lists_metadata_and_keeps_snapshots() {
    let (dir, mut p) = project_with(
        "move",
        &[("第一卷/第一章.md", "海风很咸。\r\n"), ("第一卷/第二章.md", "潮水退了。\r\n")],
    );
    {
        let m = p.manifest_mut();
        let vol = m.roots.iter_mut().find(|n| n.path == "第一卷").unwrap();
        let ch = vol.children.iter_mut().find(|n| n.path == "第一卷/第一章.md").unwrap();
        ch.title = "第一章·起风".into();
        ch.meta.label = Some("进行中".into());
        ch.meta.status = Some("草稿".into());
        ch.meta.favorite = true;
    }
    p.save().unwrap();

    let src = dir.join("第一卷").join("第一章.md");
    let original_bytes = std::fs::read(&src).unwrap();

    // 回收站之前已有快照 + 未清理的 WAL
    let snaps = SnapshotStore::new(&dir);
    let snap = snaps.create("第一卷/第一章.md", "旧版本正文", Some("手动")).unwrap();
    let wal = Wal::new(&dir);
    wal.append("第一卷/第一章.md", 0, 0, "临时输入").unwrap();
    let wal_path = wal.path_for("第一卷/第一章.md");
    assert!(wal_path.exists(), "WAL 应已写出: {}", wal_path.display());

    let store = TrashStore::new(&dir);
    let entry = p.move_to_trash("第一卷/第一章.md", Some("初稿废稿")).unwrap();

    // 原件不在原路径、已在回收站里且逐字节一致
    assert!(!src.exists(), "原路径不应再存在");
    let payload = store.payload_path(&entry.id, "第一卷/第一章.md").unwrap();
    assert!(payload.is_file(), "回收站 payload 应有原件: {}", payload.display());
    assert_eq!(std::fs::read(&payload).unwrap(), original_bytes);
    assert!(payload.starts_with(store.trash_dir()));

    // 条目元数据
    assert_eq!(entry.original_path, "第一卷/第一章.md");
    assert_eq!(entry.title, "第一章·起风");
    assert_eq!(entry.bytes, original_bytes.len() as u64);
    assert_eq!(entry.reason.as_deref(), Some("初稿废稿"));
    assert_eq!(entry.kind, TrashKind::Doc);
    assert_eq!(entry.state, TrashState::Ready);
    assert!(orditex_store::clock::parse_rfc3339(&entry.deleted_at).is_some(), "删除时间应是 RFC3339: {}", entry.deleted_at);
    assert!(entry.problem.is_none());

    // manifest 摘掉了节点
    assert!(p.node("第一卷/第一章.md").is_none());
    assert!(!p.docs().contains(&"第一卷/第一章.md".to_string()));
    assert!(p.docs().contains(&"第一卷/第二章.md".to_string()));
    assert!(p.is_dirty());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.node("第一卷/第一章.md").is_none());
    assert!(again.report().added.is_empty(), "回收站里的文件不该被补登记: {:?}", again.report().added);
    assert!(again.report().missing.is_empty(), "manifest 已摘节点，不该报缺失: {:?}", again.report().missing);

    // list / get
    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    let e = &list[0];
    assert_eq!(e.id, entry.id);
    assert_eq!(e.original_path, "第一卷/第一章.md");
    assert_eq!(e.title, "第一章·起风");
    assert_eq!(e.deleted_at, entry.deleted_at);
    assert_eq!(e.bytes, original_bytes.len() as u64);
    assert_eq!(e.reason.as_deref(), Some("初稿废稿"));
    assert_eq!(e.state, TrashState::Ready);
    assert_eq!(store.get(&entry.id).unwrap().as_ref(), Some(e));
    assert_eq!(store.get("20990101-000000").unwrap(), None);

    // 快照历史保留
    let kept = snaps.list("第一卷/第一章.md").unwrap();
    assert!(kept.iter().any(|s| s.id == snap.id), "回收站不该动快照历史");
    // WAL 清掉
    assert!(!wal_path.exists(), "删除时应清掉该文档的 WAL");

    remove_dir_all_force(&dir);
}

#[test]
fn trash_moves_and_restores_a_whole_folder() {
    let (dir, mut p) = project_with("folder", &[("资料/一.md", "甲"), ("资料/子/二.txt", "乙"), ("别处.md", "丙")]);
    let store = TrashStore::new(&dir);
    let entry = p.move_to_trash("资料", Some("整卷删除")).unwrap();
    assert_eq!(entry.kind, TrashKind::Folder);
    assert_eq!(entry.original_path, "资料");
    assert_eq!(entry.bytes, ("甲".len() + "乙".len()) as u64);
    assert!(!dir.join("资料").exists());
    assert!(p.node("资料").is_none());
    let payload = store.payload_path(&entry.id, "资料").unwrap();
    assert!(payload.is_dir());
    assert!(payload.join("子").join("二.txt").is_file());
    p.save().unwrap();

    let rep = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap();
    assert_eq!(rep.path, "资料");
    assert!(rep.applied && rep.manifest_registered && !rep.renamed);
    assert_eq!(std::fs::read_to_string(dir.join("资料").join("一.md")).unwrap(), "甲");
    assert_eq!(std::fs::read_to_string(dir.join("资料").join("子").join("二.txt")).unwrap(), "乙");
    let node = p.node("资料").unwrap();
    assert_eq!(node.kind, NodeKind::Folder);
    assert!(p.node("资料/子").is_some());
    assert!(p.docs().contains(&"资料/子/二.txt".to_string()));
    assert!(store.list().unwrap().is_empty());
    assert!(!payload.exists());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert_eq!(again.docs(), vec!["别处.md", "资料/一.md", "资料/子/二.txt"]);
    remove_dir_all_force(&dir);
}

#[test]
fn trash_refuses_locked_archived_and_missing_nodes_without_side_effects() {
    let (dir, mut p) = project_with("refuse", &[("锁.md", "锁住"), ("归档.md", "归档"), ("幽灵.md", "幽灵")]);
    p.set_locked("锁.md", true).unwrap();
    p.save().unwrap();
    let store = TrashStore::new(&dir);

    let err = p.move_to_trash("锁.md", None).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(err.message.contains("锁定"), "{}", err.message);
    assert!(dir.join("锁.md").is_file());
    assert!(p.node("锁.md").is_some());

    let archived = p.archive("归档.md").unwrap();
    let err = p.move_to_trash(&archived, None).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(dir.join(".orditex").join("archive").join("归档.md").is_file(), "归档件不该被挪走");
    assert!(p.node(&archived).is_some());

    assert_eq!(p.move_to_trash("不存在.md", None).unwrap_err().code, ErrCode::NotFound);

    // manifest 有、磁盘没有的幽灵节点：拒绝，不产生回收站条目
    std::fs::remove_file(dir.join("幽灵.md")).unwrap();
    let err = p.move_to_trash("幽灵.md", None).unwrap_err();
    assert_eq!(err.code, ErrCode::NotFound);
    assert!(p.node("幽灵.md").is_some());

    assert!(store.list().unwrap().is_empty(), "失败的操作不该留下回收站条目");
    assert!(!store.trash_dir().exists() || std::fs::read_dir(store.trash_dir()).unwrap().count() == 0);
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 恢复

#[test]
fn trash_restore_is_byte_identical_and_restores_position_and_metadata() {
    let (dir, mut p) = project_with(
        "restore",
        &[
            ("第一卷/A.md", "A\r\n"),
            ("第一卷/B.md", "B\r\n"),
            ("第一卷/C.md", "C\r\n"),
            ("附录/资料.md", "D"),
        ],
    );
    {
        let m = p.manifest_mut();
        let vol = m.roots.iter_mut().find(|n| n.path == "第一卷").unwrap();
        let n = vol.children.iter_mut().find(|n| n.path == "第一卷/B.md").unwrap();
        n.title = "B章·潮汐".into();
        n.meta.label = Some("修订".into());
        n.meta.status = Some("定稿".into());
        n.meta.favorite = true;
    }
    p.save().unwrap();
    let src = dir.join("第一卷").join("B.md");
    let raw = std::fs::read(&src).unwrap();
    let store = TrashStore::new(&dir);
    let entry = p.move_to_trash("第一卷/B.md", None).unwrap();
    p.save().unwrap();
    assert_eq!(children_paths(&p, "第一卷"), vec!["第一卷/A.md", "第一卷/C.md"]);

    let rep = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap();
    assert_eq!(rep.id, entry.id);
    assert_eq!(rep.path, "第一卷/B.md");
    assert_eq!(rep.original_path, "第一卷/B.md");
    assert_eq!(rep.title, "B章·潮汐");
    assert!(rep.applied);
    assert!(rep.manifest_registered);
    assert!(!rep.renamed);
    assert_eq!(rep.bytes, raw.len() as u64);

    assert_eq!(std::fs::read(&src).unwrap(), raw, "恢复后必须逐字节一致");
    assert!(!store.payload_path(&entry.id, "第一卷/B.md").unwrap().exists());
    assert!(store.list().unwrap().is_empty(), "恢复后条目应从回收站消失");

    let node = p.node("第一卷/B.md").unwrap();
    assert_eq!(node.title, "B章·潮汐");
    assert_eq!(node.meta.label.as_deref(), Some("修订"));
    assert_eq!(node.meta.status.as_deref(), Some("定稿"));
    assert!(node.meta.favorite);
    assert!(!node.meta.archived);
    assert_eq!(
        children_paths(&p, "第一卷"),
        vec!["第一卷/A.md", "第一卷/B.md", "第一卷/C.md"],
        "恢复后应回到原来的顺序位置"
    );
    assert!(p.docs().contains(&"第一卷/B.md".to_string()));
    assert!(p.docs().contains(&"附录/资料.md".to_string()));
    assert!(p.is_dirty());
    p.save().unwrap();

    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert_eq!(children_paths(&again, "第一卷"), vec!["第一卷/A.md", "第一卷/B.md", "第一卷/C.md"]);
    let node = again.node("第一卷/B.md").unwrap();
    assert_eq!(node.meta.label.as_deref(), Some("修订"));
    assert_eq!(std::fs::read(dir.join("第一卷").join("B.md")).unwrap(), raw);
    remove_dir_all_force(&dir);
}

#[test]
fn trash_restore_recreates_missing_parent_dirs_and_folder_nodes() {
    let (dir, mut p) = project_with("parents", &[("深/层/独苗.md", "独苗正文")]);
    let store = TrashStore::new(&dir);
    let entry = p.move_to_trash("深/层/独苗.md", None).unwrap();
    assert!(!dir.join("深").join("层").join("独苗.md").exists());
    // 把空掉的磁盘目录和 manifest 里的目录节点都拿掉
    std::fs::remove_dir_all(dir.join("深")).unwrap();
    let mut roots = p.manifest().roots.clone();
    roots.retain(|n| n.path != "深");
    p.manifest_mut().roots = roots;
    p.save().unwrap();
    let mut p = Project::open(&dir).unwrap();
    assert!(p.node("深").is_none());
    assert!(p.report().is_clean(), "{:?}", p.report());

    let rep = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap();
    assert_eq!(rep.path, "深/层/独苗.md");
    assert!(rep.applied && rep.manifest_registered);
    assert!(store.list().unwrap().is_empty(), "恢复后条目应从回收站消失");
    let dest = dir.join("深").join("层").join("独苗.md");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "独苗正文");
    assert_eq!(p.node("深").unwrap().kind, NodeKind::Folder);
    assert_eq!(p.node("深/层").unwrap().kind, NodeKind::Folder);
    assert!(p.node("深/层/独苗.md").is_some());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert!(again.docs().contains(&"深/层/独苗.md".to_string()));
    remove_dir_all_force(&dir);
}

#[test]
fn trash_restore_refuses_conflict_then_restores_as_new_name() {
    let (dir, mut p) = project_with("conflict", &[("第一卷/第一章.md", "原件内容\r\n"), ("另存.md", "另存正文")]);
    let original = std::fs::read(dir.join("第一卷").join("第一章.md")).unwrap();
    let store = TrashStore::new(&dir);
    let entry = p.move_to_trash("第一卷/第一章.md", None).unwrap();
    p.save().unwrap();
    // 原路径被新文件占用
    write_file(&dir, "第一卷/第一章.md", "新写的同名文件".as_bytes());

    let err = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrCode::Conflict, "冲突应返回 Conflict(7): {}", err.message);
    assert!(err.message.contains("拒绝覆盖"), "{}", err.message);
    assert_eq!(std::fs::read(dir.join("第一卷").join("第一章.md")).unwrap(), "新写的同名文件".as_bytes(), "绝不覆盖已有文件");
    assert_eq!(store.list().unwrap().len(), 1, "冲突后条目仍在回收站");
    assert!(store.payload_path(&entry.id, "第一卷/第一章.md").unwrap().is_file());
    assert!(p.node("第一卷/第一章.md").is_none(), "冲突不应改动 manifest");

    let rep = p.restore_trashed(&entry.id, &RestoreOptions { as_new_name: true }).unwrap();
    assert!(rep.renamed && rep.applied && rep.manifest_registered);
    assert_eq!(rep.path, "第一卷/第一章-2.md");
    assert_eq!(rep.original_path, "第一卷/第一章.md");
    assert_eq!(std::fs::read(dir.join("第一卷").join("第一章-2.md")).unwrap(), original);
    assert_eq!(std::fs::read(dir.join("第一卷").join("第一章.md")).unwrap(), "新写的同名文件".as_bytes());
    assert!(store.list().unwrap().is_empty());
    assert!(p.node("第一卷/第一章-2.md").is_some());
    assert_eq!(p.node("第一卷/第一章-2.md").unwrap().title, "第一章", "换名只改路径，manifest 里的原显示标题保留");
    // 与 GUI 的 rescan_project 一致：恢复后重新与磁盘合并，占着原路径的新文件被补登记
    p.rescan().unwrap();
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.docs().contains(&"第一卷/第一章-2.md".to_string()));
    assert!(again.docs().contains(&"第一卷/第一章.md".to_string()));
    assert!(again.report().is_clean(), "{:?}", again.report());

    // 没有冲突时即使选了 as_new_name 也保持原路径
    let mut p = again;
    let e2 = p.move_to_trash("另存.md", None).unwrap();
    let rep2 = p.restore_trashed(&e2.id, &RestoreOptions { as_new_name: true }).unwrap();
    assert_eq!(rep2.path, "另存.md");
    assert!(!rep2.renamed);
    p.save().unwrap();
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 永久删除 / 清空

#[test]
fn trash_purge_and_empty_require_explicit_confirmation() {
    let (dir, mut p) = project_with("purge", &[("a.md", "A"), ("b.md", "B")]);
    let store = TrashStore::new(&dir);
    let ea = p.move_to_trash("a.md", Some("r")).unwrap();
    let eb = p.move_to_trash("b.md", None).unwrap();
    p.save().unwrap();
    let pa = store.payload_path(&ea.id, "a.md").unwrap();
    let pb = store.payload_path(&eb.id, "b.md").unwrap();
    assert!(pa.is_file() && pb.is_file());

    // 不带确认：报错且文件原封不动
    let err = store.purge(&ea.id, false).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(pa.is_file(), "未确认的永久删除不能动文件");
    assert_eq!(store.list().unwrap().len(), 2);
    let err = store.empty(false).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(pa.is_file() && pb.is_file(), "未确认的清空不能动文件");
    assert_eq!(store.list().unwrap().len(), 2);

    // 确认后永久删除单条：只删这一条
    let removed = store.purge(&ea.id, true).unwrap();
    assert_eq!(removed.id, ea.id);
    assert_eq!(removed.state, TrashState::Ready);
    assert!(!pa.exists());
    assert!(!store.trash_dir().join(&ea.id).exists());
    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, eb.id);
    assert!(pb.is_file(), "删一条不该动另一条");

    // 未知 / 非法 id
    assert_eq!(store.purge("20990101-000000", true).unwrap_err().code, ErrCode::NotFound);
    assert_eq!(store.purge("../a.md", true).unwrap_err().code, ErrCode::OutOfRange);
    assert_eq!(store.purge("..", true).unwrap_err().code, ErrCode::OutOfRange);

    // 确认后清空
    let rep = store.empty(true).unwrap();
    assert_eq!(rep.removed, 1);
    assert_eq!(rep.bytes, 1);
    assert!(store.list().unwrap().is_empty());
    assert!(!pb.exists());
    assert!(!store.trash_dir().join(&eb.id).exists());
    assert!(store.trash_dir().is_dir(), "清空后保留空的回收站目录");
    assert!(!dir.join("a.md").exists() && !dir.join("b.md").exists(), "清空回收站不该影响工程里的其他文件");
    // 再清一次幂等
    let rep = store.empty(true).unwrap();
    assert_eq!(rep.removed, 0);
    assert_eq!(rep.bytes, 0);
    assert!(store.empty(false).is_err());
    remove_dir_all_force(&dir);
}

#[test]
fn empty_trash_lists_empty_without_trash_dir() {
    let dir = tmpdir("empty-trash");
    let _ = Project::create(&dir, "空工程").unwrap();
    let store = TrashStore::new(&dir);
    assert!(!store.trash_dir().exists());
    assert!(store.list().unwrap().is_empty());
    assert_eq!(store.get("20261215-000000").unwrap(), None);
    assert!(store.empty(false).is_err());
    let rep = store.empty(true).unwrap();
    assert_eq!(rep.removed, 0);
    assert_eq!(rep.bytes, 0);
    // 连工程目录都不存在：list 仍是空，不报错
    let ghost = TrashStore::new(dir.join("根本不存在的目录"));
    assert!(ghost.list().unwrap().is_empty());
    assert!(ghost.purge("20261215-000000", false).is_err());
    assert_eq!(ghost.purge("20261215-000000", true).unwrap_err().code, ErrCode::NotFound);
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 中途中断 / 坏 meta 降级

#[test]
fn interrupted_delete_before_move_completes_leaves_original_and_heals() {
    let (dir, mut p) = project_with("pending-ghost", &[("幽灵.md", "还在原处")]);
    let store = TrashStore::new(&dir);
    let id = "20261215-101010";
    let entry_dir = store.trash_dir().join(id);
    std::fs::create_dir_all(&entry_dir).unwrap();
    // 模拟：meta 已写 pending，进程在挪文件之前挂了
    std::fs::write(
        entry_dir.join("meta.json"),
        json!({
            "version": 1, "id": id, "original_path": "幽灵.md", "title": "幽灵",
            "deleted_at": "2026-12-15T10:10:10Z", "bytes": 12, "kind": "doc", "state": "pending"
        })
        .to_string(),
    )
    .unwrap();
    assert!(dir.join("幽灵.md").is_file());

    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].state, TrashState::Pending);
    assert!(list[0].problem.as_deref().unwrap().contains("删除未完成"));

    let rep = p.restore_trashed(id, &RestoreOptions::default()).unwrap();
    assert!(!rep.applied, "原件一直在原处，不需要搬");
    assert_eq!(rep.path, "幽灵.md");
    assert!(rep.manifest_registered);
    assert!(dir.join("幽灵.md").is_file());
    assert_eq!(std::fs::read_to_string(dir.join("幽灵.md")).unwrap(), "还在原处");
    assert!(store.list().unwrap().is_empty());
    assert!(!entry_dir.exists());
    // 走一遍 purge 的确认守卫也不会误删原位置的文件
    remove_dir_all_force(&dir);
}

#[test]
fn interrupted_delete_after_move_but_before_ready_is_treated_as_ready() {
    let (dir, mut p) = project_with("pending-ready", &[("中断.md", "半成品原件")]);
    let store = TrashStore::new(&dir);
    let id = "20261215-111111";
    let entry_dir = store.trash_dir().join(id);
    std::fs::create_dir_all(entry_dir.join("payload")).unwrap();
    // 模拟：文件已挪进 payload，状态还停在 pending
    std::fs::write(entry_dir.join("payload").join("中断.md"), "半成品原件").unwrap();
    std::fs::remove_file(dir.join("中断.md")).unwrap();
    std::fs::write(
        entry_dir.join("meta.json"),
        json!({
            "version": 1, "id": id, "original_path": "中断.md", "title": "中断",
            "deleted_at": "2026-12-15T11:11:11Z", "bytes": 15, "kind": "doc", "state": "pending"
        })
        .to_string(),
    )
    .unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].state, TrashState::Ready, "payload 已就位就应按就绪处理");
    assert!(list[0].problem.is_none());

    let rep = p.restore_trashed(id, &RestoreOptions::default()).unwrap();
    assert!(rep.applied && rep.manifest_registered);
    assert_eq!(rep.path, "中断.md");
    assert_eq!(std::fs::read_to_string(dir.join("中断.md")).unwrap(), "半成品原件");
    assert!(store.list().unwrap().is_empty());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert!(again.docs().contains(&"中断.md".to_string()));
    remove_dir_all_force(&dir);
}

#[test]
fn corrupted_meta_and_legacy_dirs_degrade_without_panic() {
    let (dir, mut p) = project_with("corrupt", &[("好文.md", "好文内容")]);
    let store = TrashStore::new(&dir);

    // 1) meta.json 是坏 JSON，但 payload 还在 → 列表降级展示，恢复给明确错误，文件不丢
    let id = "20261215-121212";
    let entry_dir = store.trash_dir().join(id);
    std::fs::create_dir_all(entry_dir.join("payload").join("卷")).unwrap();
    let payload_file = entry_dir.join("payload").join("卷").join("残稿.md");
    std::fs::write(&payload_file, "残稿内容").unwrap();
    std::fs::write(entry_dir.join("meta.json"), "{ 这不是合法 JSON").unwrap();

    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    let e = &list[0];
    assert_eq!(e.id, id);
    assert_eq!(e.state, TrashState::Damaged);
    assert_eq!(e.original_path, "卷/残稿.md");
    assert_eq!(e.kind, TrashKind::Doc);
    assert_eq!(e.title, "残稿");
    assert_eq!(e.bytes, "残稿内容".len() as u64);
    assert_eq!(e.deleted_at, "2026-12-15T12:12:12Z");
    assert!(e.problem.as_deref().unwrap().contains("meta.json"), "{:?}", e.problem);

    let err = p.restore_trashed(id, &RestoreOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(err.message.contains("无法自动恢复"), "{}", err.message);
    assert!(payload_file.is_file(), "恢复失败不能动文件");
    assert!(!dir.join("卷").exists(), "不能凭猜测把文件搬回工程");
    assert!(p.node("卷/残稿.md").is_none());

    let removed = store.purge(id, true).unwrap();
    assert_eq!(removed.state, TrashState::Damaged);
    assert!(!entry_dir.exists());
    assert!(store.list().unwrap().is_empty());

    // 2) 旧版 CLI 留下的无 meta 目录：列表降级识别，不自动恢复，清空能清掉
    let legacy_id = "20261215T131313Z";
    let legacy_file = store.trash_dir().join(legacy_id).join("旧章.md");
    std::fs::create_dir_all(legacy_file.parent().unwrap()).unwrap();
    std::fs::write(&legacy_file, "旧版回收站里的稿子").unwrap();
    // 回收站根下混进的杂项文件：忽略但清空时一并清掉
    std::fs::write(store.trash_dir().join("杂项.txt"), "x").unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    let e = &list[0];
    assert_eq!(e.id, legacy_id);
    assert_eq!(e.state, TrashState::Damaged);
    assert_eq!(e.original_path, "旧章.md");
    assert_eq!(e.kind, TrashKind::Doc);
    assert_eq!(e.deleted_at, "2026-12-15T13:13:13Z");
    assert_eq!(e.bytes, "旧版回收站里的稿子".len() as u64);
    assert!(e.problem.as_deref().unwrap().contains("meta.json"));
    let err = p.restore_trashed(legacy_id, &RestoreOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrCode::General);
    assert!(legacy_file.is_file());
    let rep = store.empty(true).unwrap();
    assert_eq!(rep.removed, 1);
    assert!(!legacy_file.exists());
    assert!(!store.trash_dir().join("杂项.txt").exists());
    assert!(store.list().unwrap().is_empty());

    // 3) meta 正常但 payload 不在了、原位置也没有 → 列表提示，恢复明确 NotFound
    let id3 = "20261215-141414";
    let dir3 = store.trash_dir().join(id3);
    std::fs::create_dir_all(&dir3).unwrap();
    std::fs::write(
        dir3.join("meta.json"),
        json!({
            "version": 1, "id": id3, "original_path": "丢失.md", "title": "丢失",
            "deleted_at": "2026-12-15T14:14:14Z", "bytes": 3, "kind": "doc", "state": "ready"
        })
        .to_string(),
    )
    .unwrap();
    let list = store.list().unwrap();
    assert_eq!(list[0].state, TrashState::Ready);
    assert!(list[0].problem.as_deref().unwrap().contains("不见了"));
    let err = p.restore_trashed(id3, &RestoreOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrCode::NotFound);
    assert!(err.message.contains("文件不在了"), "{}", err.message);

    // 4) 空目录（中断在创建目录之后）不算条目；坏 id 的查询被拒绝
    std::fs::create_dir_all(store.trash_dir().join("20261215-151515")).unwrap();
    assert!(store.list().unwrap().len() == 1, "只剩丢失那条");
    assert_eq!(p.restore_trashed("../x", &RestoreOptions::default()).unwrap_err().code, ErrCode::OutOfRange);
    assert_eq!(p.restore_trashed("20990101-000000", &RestoreOptions::default()).unwrap_err().code, ErrCode::NotFound);
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 归档还原

#[test]
fn archive_restore_moves_back_clears_flag_and_restores_metadata_and_order() {
    let (dir, mut p) = project_with(
        "archive-restore",
        &[("第一卷/A.md", "一\r\n"), ("第一卷/B.md", "二\r\n"), ("第一卷/C.md", "三\r\n")],
    );
    {
        let m = p.manifest_mut();
        let vol = m.roots.iter_mut().find(|n| n.path == "第一卷").unwrap();
        vol.title = "卷一·风起".into();
        let second = vol.children.iter_mut().find(|n| n.path == "第一卷/B.md").unwrap();
        second.title = "B章·潮".into();
        second.meta.label = Some("定稿".into());
        second.meta.favorite = true;
    }
    p.save().unwrap();
    let raw = std::fs::read(dir.join("第一卷").join("B.md")).unwrap();
    let archived = p.archive("第一卷/B.md").unwrap();
    assert_eq!(archived, ".orditex/archive/第一卷/B.md");
    assert!(!dir.join("第一卷/B.md").exists());
    let archived_abs = dir.join(".orditex").join("archive").join("第一卷").join("B.md");
    assert_eq!(std::fs::read(&archived_abs).unwrap(), raw);
    assert!(p.node(&archived).unwrap().meta.archived);
    assert!(!p.docs().contains(&"第一卷/B.md".to_string()));
    assert_eq!(p.archive_origin(&archived).as_deref(), Some("第一卷/B.md"));
    p.save().unwrap();

    let mut p = Project::open(&dir).unwrap();
    assert!(p.node(&archived).unwrap().meta.archived);
    assert_eq!(p.archived_docs(), vec![archived.clone()]);
    assert!(p.report().is_clean(), "{:?}", p.report());
    let manifest_text = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    assert!(manifest_text.contains("\"archived\": true"), "归档状态应写进 manifest");

    let rep = p.restore_archived(&archived).unwrap();
    assert_eq!(rep.from, archived);
    assert_eq!(rep.path, "第一卷/B.md");
    assert_eq!(rep.title, "B章·潮");
    assert!(!archived_abs.exists(), "归档区里的文件应已移走");
    assert_eq!(std::fs::read(dir.join("第一卷").join("B.md")).unwrap(), raw);
    assert!(p.archived_docs().is_empty());
    let node = p.node("第一卷/B.md").unwrap();
    assert!(!node.meta.archived, "archived 标记应清除");
    assert_eq!(node.title, "B章·潮");
    assert_eq!(node.meta.label.as_deref(), Some("定稿"));
    assert!(node.meta.favorite);
    assert!(node.meta.archived == false);
    assert!(p.docs().contains(&"第一卷/B.md".to_string()));
    assert!(p.is_dirty());
    assert_eq!(
        children_paths(&p, "第一卷"),
        vec!["第一卷/A.md", "第一卷/B.md", "第一卷/C.md"],
        "还原后应回到原顺序位置"
    );
    assert_eq!(p.manifest().roots.iter().find(|n| n.path == "第一卷").unwrap().title, "卷一·风起");
    p.save().unwrap();

    // 还原后写回的 manifest 里，这份文档不再带 archived 标记（归档区根节点自身的标记不算）
    let manifest_text = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
    fn find_node<'a>(v: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
        if v["path"] == path {
            return Some(v);
        }
        for r in v["roots"].as_array().into_iter().flatten() {
            if let Some(hit) = find_node(r, path) {
                return Some(hit);
            }
        }
        for c in v["children"].as_array().into_iter().flatten() {
            if let Some(hit) = find_node(c, path) {
                return Some(hit);
            }
        }
        None
    }
    let restored_json = find_node(&parsed, "第一卷/B.md").expect("manifest 里应有还原后的文档");
    assert_ne!(restored_json["meta"]["archived"], serde_json::Value::Bool(true), "还原后 manifest 不应再给这份文档写 archived: true");
    let again = Project::open(&dir).unwrap();
    assert!(again.archived_docs().is_empty());
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert_eq!(children_paths(&again, "第一卷"), vec!["第一卷/A.md", "第一卷/B.md", "第一卷/C.md"]);
    assert_eq!(again.node("第一卷/B.md").unwrap().title, "B章·潮");
    assert_eq!(std::fs::read(dir.join("第一卷").join("B.md")).unwrap(), raw);
    remove_dir_all_force(&dir);
}

#[test]
fn archive_restore_refuses_conflict_reports_missing_file_and_rejects_bad_targets() {
    let (dir, mut p) = project_with("archive-conflict", &[("卷/稿.md", "归档原件")]);
    let archived = p.archive("卷/稿.md").unwrap();
    p.save().unwrap();
    let archived_abs = dir.join(".orditex").join("archive").join("卷").join("稿.md");
    assert!(archived_abs.is_file());

    // 冲突：原路径又被新文件占用 → 拒绝，不覆盖，归档件和 manifest 都不动
    write_file(&dir, "卷/稿.md", "新稿".as_bytes());
    let err = p.restore_archived(&archived).unwrap_err();
    assert_eq!(err.code, ErrCode::Conflict);
    assert!(err.message.contains("拒绝覆盖"), "{}", err.message);
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "新稿".as_bytes());
    assert_eq!(std::fs::read(&archived_abs).unwrap(), "归档原件".as_bytes());
    assert!(p.node(&archived).unwrap().meta.archived);
    assert_eq!(p.archived_docs(), vec![archived.clone()]);

    // 占位的文件移走后，把归档文件手工挪到别处 → 报明确 NotFound，不静默丢节点
    std::fs::remove_file(dir.join("卷").join("稿.md")).unwrap();
    let elsewhere = dir.join("别处.md");
    std::fs::rename(&archived_abs, &elsewhere).unwrap();
    let err = p.restore_archived(&archived).unwrap_err();
    assert_eq!(err.code, ErrCode::NotFound);
    assert!(err.message.contains("归档文件不在了"), "{}", err.message);
    assert!(p.node(&archived).unwrap().meta.archived);
    assert!(!dir.join("卷").join("稿.md").exists());

    // 已被手工搬回原位置（归档区里没了、原位置有了）：给明确冲突，不覆盖、不改 manifest
    std::fs::rename(&elsewhere, dir.join("卷").join("稿.md")).unwrap();
    let err = p.restore_archived(&archived).unwrap_err();
    assert_eq!(err.code, ErrCode::Conflict);
    assert!(err.message.contains("还原目标已存在") && err.message.contains("归档文件也不在了"), "{}", err.message);
    assert!(p.node(&archived).unwrap().meta.archived);
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "归档原件".as_bytes());
    std::fs::rename(dir.join("卷").join("稿.md"), &archived_abs).unwrap();

    // 放回归档区 → 正常还原
    let rep = p.restore_archived(&archived).unwrap();
    assert_eq!(rep.path, "卷/稿.md");
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "归档原件".as_bytes());
    p.save().unwrap();

    // 非法目标
    assert_eq!(p.restore_archived("卷/稿.md").unwrap_err().code, ErrCode::General, "正文文档不在归档区");
    assert_eq!(p.restore_archived(".orditex/archive").unwrap_err().code, ErrCode::General, "归档区本身不能还原");
    assert_eq!(p.restore_archived(".orditex/archive/不存在.md").unwrap_err().code, ErrCode::NotFound);
    assert_eq!(p.restore_archived("../外面.md").unwrap_err().code, ErrCode::General);
    assert!(p.archived_docs().is_empty());
    remove_dir_all_force(&dir);
}

#[test]
fn archive_restore_uses_recorded_origin_for_renamed_archive_entries() {
    let (dir, mut p) = project_with("archive-collision", &[("卷/稿.md", "第一版")]);
    let first = p.archive("卷/稿.md").unwrap();
    assert_eq!(first, ".orditex/archive/卷/稿.md");
    p.save().unwrap();

    // 用户在原路径又写了一篇同名新稿并再次归档 → 归档区撞名，落到 稿-2.md
    write_file(&dir, "卷/稿.md", "第二版".as_bytes());
    let mut p = Project::open(&dir).unwrap();
    let second = p.archive("卷/稿.md").unwrap();
    assert_eq!(second, ".orditex/archive/卷/稿-2.md");
    assert_eq!(p.archive_origin(&second).as_deref(), Some("卷/稿.md"), "撞名归档也要记住原路径");
    assert_eq!(p.archive_origin(&first).as_deref(), Some("卷/稿.md"));
    p.save().unwrap();

    // 还原第二版：原路径空着 → 回到 卷/稿.md（不是 稿-2.md）
    let rep = p.restore_archived(&second).unwrap();
    assert_eq!(rep.path, "卷/稿.md");
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "第二版".as_bytes());
    assert!(!dir.join(".orditex").join("archive").join("卷").join("稿-2.md").exists());

    // 还原第一版：原路径被第二版占着 → 冲突不覆盖，归档里的仍在
    let err = p.restore_archived(&first).unwrap_err();
    assert_eq!(err.code, ErrCode::Conflict);
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "第二版".as_bytes());
    assert!(dir.join(".orditex").join("archive").join("卷").join("稿.md").is_file());
    assert_eq!(p.archived_docs(), vec![first.clone()]);
    p.save().unwrap();

    // 把第二版从原路径移走后再还原第一版 → 回到原路径，内容是第一版
    std::fs::remove_file(dir.join("卷").join("稿.md")).unwrap();
    let rep = p.restore_archived(&first).unwrap();
    assert_eq!(rep.path, "卷/稿.md");
    assert_eq!(std::fs::read(dir.join("卷").join("稿.md")).unwrap(), "第一版".as_bytes());
    assert!(p.archived_docs().is_empty());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert!(again.docs().contains(&"卷/稿.md".to_string()));
    remove_dir_all_force(&dir);
}

#[test]
fn archive_restore_falls_back_to_preserved_path_without_origins_record() {
    let (dir, mut p) = project_with("archive-fallback", &[("章节/手稿.md", "没有 origins 记录的归档件")]);
    let archived = p.archive("章节/手稿.md").unwrap();
    p.save().unwrap();
    // 模拟老版本归档：来源记录文件不存在
    let origins = dir.join(".orditex").join("archive-origins.json");
    assert!(origins.is_file());
    std::fs::remove_file(&origins).unwrap();

    let mut p = Project::open(&dir).unwrap();
    assert_eq!(p.archive_origin(&archived).as_deref(), Some("章节/手稿.md"));
    let rep = p.restore_archived(&archived).unwrap();
    assert_eq!(rep.path, "章节/手稿.md");
    assert_eq!(std::fs::read_to_string(dir.join("章节").join("手稿.md")).unwrap(), "没有 origins 记录的归档件");
    assert!(!p.node(&archived).is_some());
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());
    assert!(again.archived_docs().is_empty());
    assert!(again.docs().contains(&"章节/手稿.md".to_string()));
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 旧 manifest 兼容

#[test]
fn old_manifest_without_new_fields_still_works_for_trash_and_archive_restore() {
    let dir = tmpdir("old-manifest");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    write_file(&dir, "章节/旧稿.md", "旧稿正文".as_bytes());
    // 早期形状的 project.json：没有 settings / presets / meta / archived / locked 等字段
    let old = r#"{"version":1,"title":"旧工程","created":"2026-01-01T00:00:00Z","roots":[{"path":"章节","title":"章节","kind":"folder","children":[{"path":"章节/旧稿.md","title":"旧稿","kind":"doc"}]}]}"#;
    std::fs::write(dir.join(".orditex").join("project.json"), old).unwrap();

    let mut p = Project::open(&dir).unwrap();
    assert_eq!(p.manifest().title, "旧工程");
    assert_eq!(p.docs(), vec!["章节/旧稿.md"]);
    assert!(p.archived_docs().is_empty());
    let store = TrashStore::new(&dir);
    assert!(store.list().unwrap().is_empty());

    // 回收站照常工作
    let entry = p.move_to_trash("章节/旧稿.md", None).unwrap();
    assert_eq!(entry.title, "旧稿");
    p.save().unwrap();
    assert_eq!(store.list().unwrap().len(), 1);
    let rep = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap();
    assert_eq!(rep.path, "章节/旧稿.md");
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert!(again.report().is_clean(), "{:?}", again.report());

    // 老工程归档后还原：按保留路径推导
    let mut again = again;
    let archived = again.archive("章节/旧稿.md").unwrap();
    assert_eq!(archived, ".orditex/archive/章节/旧稿.md");
    again.save().unwrap();
    let mut again = Project::open(&dir).unwrap();
    let r = again.restore_archived(".orditex/archive/章节/旧稿.md").unwrap();
    assert_eq!(r.path, "章节/旧稿.md");
    assert!(!again.node("章节/旧稿.md").unwrap().meta.archived);
    again.save().unwrap();
    let final_p = Project::open(&dir).unwrap();
    assert!(final_p.report().is_clean(), "{:?}", final_p.report());
    assert!(final_p.docs().contains(&"章节/旧稿.md".to_string()));
    assert!(final_p.archived_docs().is_empty());
    remove_dir_all_force(&dir);
}
