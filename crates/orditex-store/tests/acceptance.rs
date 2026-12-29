//! P3 验收：逐条对着 `agents/P3-存储层.md` 的验收清单打勾。
//!
//! 1. 改一个字 → 杀进程 → 重开：内容不丢（WAL 重放）——真起子进程然后 `exit`，
//!    模拟「编辑已进 WAL、正文还没落盘就被 kill」；
//! 2. 编码检测：UTF-8 / UTF-8 BOM / UTF-16 LE+BE / GBK，GBK 转 UTF-8 后内容一致；
//! 3. 换行符：CRLF / LF 多数派检测，保存时保持；
//! 4. 快照：创建 3 份 → 恢复第 2 份 → 恢复前自动多存一份当前状态；
//! 5. 只读文件写入返回 `PermissionDenied(5)`；
//! 6. 文件锁：`try_lock` / `release` / `steal_if_stale`。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use orditex_core::ErrCode;
use orditex_store::encoding::{self, TextEncoding};
use orditex_store::newline::{self, NewlineStyle};
use orditex_store::{
    clock, fnv1a64, remove_dir_all_force, DocLock, LockInfo, LockManager, Project, SnapshotStore,
    Wal, WalAppend, DEFAULT_NEWLINE,
};

/// 沙箱内的工作目录（不许用 %TEMP%）。
fn workdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../work/store-test");
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("accept-{tag}-{}", std::process::id()));
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_text(path: &Path) -> String {
    encoding::decode(&std::fs::read(path).unwrap()).text
}

// ------------------------------------------------------------ 1. WAL 崩溃重放

const CHILD_ENV: &str = "ORDITEX_ACCEPT_WAL_CRASH_DIR";

#[test]
fn acc1_wal_survives_process_kill() {
    // 子进程分支：正文已经在磁盘上，只把一次编辑追加进 WAL，然后立刻硬退出。
    if let Some(dir) = std::env::var_os(CHILD_ENV) {
        let dir = PathBuf::from(dir);
        let wal = Wal::new(&dir);
        wal.record_base_hash("第一卷/第一章.md", fnv1a64("你好世界".as_bytes())).unwrap();
        let appended = wal.append("第一卷/第一章.md", 6, 6, "改一").expect("写 WAL 失败");
        assert!(matches!(appended, WalAppend::Recorded(_)));
        // 不落盘正文、不清理 WAL、不跑析构：等价于被 kill。
        std::process::exit(7);
    }

    let dir = workdir("wal-crash");
    let project = Project::create(&dir, "崩溃测试").unwrap();
    project.save_doc("第一卷/第一章.md", "你好世界").unwrap();
    let path = dir.join("第一卷").join("第一章.md");
    assert_eq!(read_text(&path), "你好世界");

    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .args(["--exact", "acc1_wal_survives_process_kill", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, dir.to_string_lossy().to_string())
        .output()
        .expect("子进程启动失败");
    assert_eq!(output.status.code(), Some(7), "子进程应崩溃退出（模拟被 kill）：{output:?}");
    // 子进程在测试函数中途 exit(7) 了，测试框架的 "ok" 打不出来，只能靠退出码和 WAL 文件做证据。
    let wal_file = Wal::new(&dir).path_for("第一卷/第一章.md");
    assert!(wal_file.exists(), "子进程应该已经把编辑 fsync 进 WAL：{wal_file:?}");

    // 崩溃之后：磁盘正文还是旧的，WAL 里有一条未落盘的编辑
    assert_eq!(read_text(&path), "你好世界");
    let wal = Wal::new(&dir);
    assert_eq!(wal.pending("第一卷/第一章.md").unwrap(), 1);

    // 「重开」：重放 WAL → 内容不丢
    let recoveries = wal.replay_all().unwrap();
    assert_eq!(recoveries.len(), 1);
    assert_eq!(recoveries[0].applied, 1);
    assert_eq!(recoveries[0].skipped, 0);
    assert_eq!(read_text(&path), "你好改一世界");
    // 落盘成功后 WAL 整个文件被删掉（不是截断）
    assert_eq!(wal.pending("第一卷/第一章.md").unwrap(), 0);
    assert!(!wal.path_for("第一卷/第一章.md").exists());

    // 干净重开一次，内容仍在
    let project = Project::open(&dir).unwrap();
    assert_eq!(project.read_doc("第一卷/第一章.md").unwrap().text, "你好改一世界");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 2. 编码检测

#[test]
fn acc2_encoding_detection_and_gbk_conversion() {
    let dir = workdir("encoding");
    let project = Project::create(&dir, "编码").unwrap();
    std::fs::create_dir_all(dir.join("编码")).unwrap();
    let body = "第一章\r\n海风很咸，潮水退了。\r\n";

    // UTF-8
    let utf8 = body.as_bytes().to_vec();
    std::fs::write(dir.join("编码/utf8.md"), &utf8).unwrap();
    let r = encoding::detect_file(&dir.join("编码/utf8.md")).unwrap();
    assert_eq!(r.encoding, TextEncoding::Utf8);
    assert_eq!(encoding::decode(&utf8).text, body);

    // UTF-8 BOM
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice(utf8.as_slice());
    std::fs::write(dir.join("编码/utf8bom.md"), &bom).unwrap();
    let r = encoding::detect_file(&dir.join("编码/utf8bom.md")).unwrap();
    assert_eq!(r.encoding, TextEncoding::Utf8Bom);
    assert_eq!(r.action, encoding::EncodingAction::StripBom);
    let decoded = encoding::decode(&bom);
    assert_eq!(decoded.text, body, "BOM 必须被剥离");
    assert!(decoded.had_bom);

    // UTF-16 LE / BE（带 BOM）
    for enc in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
        let bytes = encoding::encode(body, enc, true).unwrap();
        assert_eq!(&bytes[..2], enc.bom());
        let path = dir.join(format!("编码/{}.md", enc.name().replace(' ', "")));
        std::fs::write(&path, &bytes).unwrap();
        let r = encoding::detect_file(&path).unwrap();
        assert_eq!(r.encoding, enc, "{} 检测错", enc.name());
        assert!(matches!(
            r.action,
            encoding::EncodingAction::ConvertToUtf8 { snapshot_first: true }
        ));
        assert_eq!(encoding::decode(&bytes).text, body, "{} 解码错", enc.name());
        // 转 UTF-8 后内容一致（含 CRLF）
        let converted = encoding::convert_to_utf8(&bytes, false).unwrap();
        assert_eq!(std::str::from_utf8(&converted).unwrap(), body);
        assert_eq!(newline::detect(std::str::from_utf8(&converted).unwrap()).crlf, 2);
    }

    // GBK
    let gbk = encoding::encode(body, TextEncoding::Gbk, false).unwrap();
    assert_ne!(gbk, utf8, "GBK 与 UTF-8 字节不该相同");
    let gbk_path = dir.join("编码/gbk.md");
    std::fs::write(&gbk_path, &gbk).unwrap();
    let r = encoding::detect_file(&gbk_path).unwrap();
    assert_eq!(r.encoding, TextEncoding::Gbk);
    assert!(matches!(
        r.action,
        encoding::EncodingAction::ConvertToUtf8 { snapshot_first: true }
    ));
    assert_eq!(encoding::decode(&gbk).text, body);

    // GBK → UTF-8：内容一致（含换行符），落盘后 read_doc 也一样
    let converted = encoding::convert_to_utf8(&gbk, false).unwrap();
    assert_eq!(std::str::from_utf8(&converted).unwrap(), body);
    std::fs::write(dir.join("编码/gbk-utf8.md"), &converted).unwrap();
    let doc = project.read_doc("编码/gbk-utf8.md").unwrap();
    assert_eq!(doc.text, body);
    assert_eq!(doc.encoding, TextEncoding::Utf8);
    assert_eq!(doc.newline, NewlineStyle::Crlf);
    assert_eq!(newline::detect(&doc.text).crlf, 2);
    assert_eq!(newline::detect(&doc.text).lf, 0);

    // 保存 GBK 文件时保持 GBK（不偷偷改编码）
    let gbk_doc = project.read_doc("编码/gbk.md").unwrap();
    assert_eq!(gbk_doc.encoding, TextEncoding::Gbk);
    project.save_doc("编码/gbk.md", "第一章\r\n海风更咸了。\r\n").unwrap();
    let raw = std::fs::read(&gbk_path).unwrap();
    assert_eq!(raw, encoding::encode("第一章\r\n海风更咸了。\r\n", TextEncoding::Gbk, false).unwrap());
    assert_eq!(encoding::decode(&raw).text, "第一章\r\n海风更咸了。\r\n");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 3. 换行符

#[test]
fn acc3_newline_majority_detected_and_preserved_on_save() {
    let dir = workdir("newline");
    let project = Project::create(&dir, "换行").unwrap();
    std::fs::create_dir_all(&dir).unwrap();

    // CRLF 多数派（2 CRLF : 1 LF）
    std::fs::write(dir.join("crlf.md"), b"a\r\nb\r\nc\n").unwrap();
    let report = newline::detect("a\r\nb\r\nc\n");
    assert_eq!(report.style, NewlineStyle::Crlf);
    assert_eq!((report.crlf, report.lf), (2, 1));
    assert!(report.mixed);

    let doc = project.read_doc("crlf.md").unwrap();
    assert_eq!(doc.newline, NewlineStyle::Crlf);
    project.save_doc("crlf.md", "a\nb\nc\n").unwrap();
    assert_eq!(std::fs::read(dir.join("crlf.md")).unwrap(), b"a\r\nb\r\nc\r\n");

    // LF 多数派（2 LF : 1 CRLF）→ 保存后是纯 LF
    std::fs::write(dir.join("lf.md"), b"a\nb\nc\r\n").unwrap();
    assert_eq!(newline::detect("a\nb\nc\r\n").style, NewlineStyle::Lf);
    let doc = project.read_doc("lf.md").unwrap();
    assert_eq!(doc.newline, NewlineStyle::Lf);
    project.save_doc("lf.md", &doc.text).unwrap();
    assert_eq!(std::fs::read(dir.join("lf.md")).unwrap(), b"a\nb\nc\n");

    // 新文件：CRLF
    project.save_doc("新章.md", "第一行\n第二行\n").unwrap();
    assert_eq!(std::fs::read(dir.join("新章.md")).unwrap(), "第一行\r\n第二行\r\n".as_bytes());
    assert_eq!(DEFAULT_NEWLINE, NewlineStyle::Crlf);
    // 干净文件不做无意义重写
    assert_eq!(newline::apply_if_needed("a\r\nb", NewlineStyle::Crlf), "a\r\nb");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 4. 快照

#[test]
fn acc4_three_snapshots_restore_second_adds_safety_snapshot() {
    let dir = workdir("snapshot");
    let project = Project::create(&dir, "快照").unwrap();
    project.save_doc("第一卷/第一章.md", "第一版\r\n").unwrap();
    let path = dir.join("第一卷").join("第一章.md");

    let store = SnapshotStore::new(&dir);
    let doc = "第一卷/第一章.md";
    let t0 = clock::from_unix_secs(1_800_000_000);
    let s1 = store.create_at(doc, "第一版\r\n", None, t0).unwrap();
    let s2 = store.create_at(doc, "第二版\r\n", None, t0 + Duration::from_secs(60)).unwrap();
    let s3 = store.create_at(doc, "第三版\r\n", None, t0 + Duration::from_secs(120)).unwrap();
    assert_eq!(store.list(doc).unwrap().len(), 3, "应有三份快照");
    let ids: Vec<_> = store.list(doc).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, vec![s1.id.clone(), s2.id.clone(), s3.id.clone()]);

    // 正文此时是「第三版」（磁盘上是第一版也无所谓，恢复前拍的是磁盘当前状态）
    project.save_doc(doc, "第三版\r\n").unwrap();

    // 恢复第 2 份
    let outcome = store.restore(doc, &s2.id).unwrap();
    assert_eq!(outcome.restored.id, s2.id);
    assert_eq!(outcome.text, "第二版\r\n");
    assert_eq!(read_text(&path), "第二版\r\n");

    // 恢复前自动多存了一份「当前状态」= 第三版
    assert_eq!(outcome.safety.label.as_deref(), Some(orditex_store::RESTORE_LABEL));
    assert_eq!(store.read_body(&outcome.safety).unwrap(), "第三版\r\n");
    let after = store.list(doc).unwrap();
    assert_eq!(after.len(), 4, "恢复前应自动多拍一份，实际: {after:?}");
    assert!(after.iter().any(|m| m.id == s1.id));
    assert!(after.iter().any(|m| m.id == s3.id));

    // 恢复写回保持原换行 / 编码
    assert_eq!(outcome.newline, NewlineStyle::Crlf);
    assert_eq!(outcome.encoding, TextEncoding::Utf8);

    // 保留策略：手动快照永不清
    let manual = store.create(doc, "手动留档", Some("投稿前")).unwrap();
    let prune = store.prune(doc, t0 + Duration::from_secs(400 * 86_400)).unwrap();
    assert_eq!(prune.manual_kept, 1);
    assert!(store.list(doc).unwrap().iter().any(|m| m.id == manual.id));
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 5. 只读

#[test]
fn acc5_readonly_write_is_permission_denied_5() {
    let dir = workdir("readonly");
    let project = Project::create(&dir, "只读").unwrap();
    project.save_doc("只读.md", "原文\r\n").unwrap();
    let path = dir.join("只读.md");

    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&path, perms.clone()).unwrap();

    let err = project.save_doc("只读.md", "不该写进去\r\n").unwrap_err();
    assert_eq!(err.code, ErrCode::PermissionDenied);
    assert_eq!(err.exit_code(), 5);
    assert!(err.message.contains("只读"), "{}", err.message);
    // 内容没被改（不静默失败、也不半截写入）
    assert_eq!(read_text(&path), "原文\r\n");

    // manifest 只读同理
    let manifest = dir.join(".orditex").join("project.json");
    let mut mperms = std::fs::metadata(&manifest).unwrap().permissions();
    mperms.set_readonly(true);
    std::fs::set_permissions(&manifest, mperms.clone()).unwrap();
    let mut project = project;
    project.manifest_mut().title = "改标题".into();
    assert_eq!(project.save().unwrap_err().code, ErrCode::PermissionDenied);

    mperms.set_readonly(false);
    std::fs::set_permissions(&manifest, mperms).unwrap();
    perms.set_readonly(false);
    std::fs::set_permissions(&path, perms).unwrap();
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 6. 文件锁

#[test]
fn acc6_lock_try_release_steal() {
    let dir = workdir("locks");
    let lm = LockManager::new(&dir);
    let doc = "第一卷/第一章.md";

    // try_lock
    let lock: DocLock = lm.try_lock(doc).unwrap();
    assert_eq!(lock.info().pid, std::process::id());
    assert!(lm.is_held(doc).unwrap());
    let conflict = lm.try_lock(doc).unwrap_err();
    assert_eq!(conflict.code, ErrCode::Locked);
    assert_eq!(conflict.exit_code(), 4);

    // release
    lock.release().unwrap();
    assert!(!lm.is_held(doc).unwrap());
    let again = lm.try_lock(doc).unwrap();
    drop(again); // Drop 也要还锁
    assert!(!lm.is_held(doc).unwrap());

    // steal_if_stale：死进程留下的锁
    let dead = LockInfo { pid: 0xFFFF_FF00, ts: clock::rfc3339(SystemTime::now()), doc: doc.into(), pid_start: None };
    std::fs::write(lm.path_for(doc), serde_json::to_vec(&dead).unwrap()).unwrap();
    // 活着的锁抢不走（自己刚写的）
    let alive = LockInfo { pid: std::process::id(), ts: clock::rfc3339(SystemTime::now()), doc: doc.into(), pid_start: None };
    std::fs::write(lm.path_for(doc), serde_json::to_vec(&alive).unwrap()).unwrap();
    assert!(!lm.steal_if_stale(doc, Duration::from_secs(3600)).unwrap());
    // 换回死锁 → 抢得到
    std::fs::write(lm.path_for(doc), serde_json::to_vec(&dead).unwrap()).unwrap();
    assert!(lm.steal_if_stale(doc, Duration::from_secs(3600)).unwrap());
    assert_eq!(lm.read(doc).unwrap().unwrap().pid, std::process::id());
    lm.release(doc).unwrap();
    assert!(!lm.is_held(doc).unwrap());
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------ 附加：结构一致性

#[test]
fn acc7_manifest_merge_and_hash_stability() {
    let dir = workdir("manifest");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "海风\r\n").unwrap();
    std::fs::write(dir.join("第一卷/第一章 (1).md"), "OneDrive 副本").unwrap();

    let project = Project::create(&dir, "合并").unwrap();
    assert_eq!(project.docs(), vec!["第一卷/第一章.md"]);
    assert_eq!(project.report().conflict_count(), 1, "冲突副本不该登记");
    assert!(project.report().conflict_summary().unwrap().contains("冲突副本"));

    // 磁盘新增 + 磁盘丢失 → 补登记 / 保留提示
    std::fs::write(dir.join("第一卷/第二章.md"), "潮水\r\n").unwrap();
    std::fs::remove_file(dir.join("第一卷/第一章.md")).unwrap();
    let project = Project::open(&dir).unwrap();
    assert_eq!(project.report().added, vec!["第一卷/第二章.md"]);
    assert_eq!(project.report().missing, vec!["第一卷/第一章.md"]);
    assert!(project.node("第一卷/第一章.md").is_some(), "缺失节点保留在大纲里");

    // 哈希口径稳定（跨进程 / 跨版本）
    assert_eq!(fnv1a64("海风".as_bytes()), fnv1a64("海风".as_bytes()));
    assert_eq!(orditex_store::fnv1a64_update(fnv1a64("海".as_bytes()), "风".as_bytes()), fnv1a64("海风".as_bytes()));

    // .gitignore 有契约要求的六行
    let gitignore = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
    for line in orditex_store::GITIGNORE_LINES {
        assert!(gitignore.contains(line), ".gitignore 缺 {line}");
    }
    remove_dir_all_force(&dir);
}
