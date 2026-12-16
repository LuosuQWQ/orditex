//! 对抗性检验：专挑 P3 自己测试没覆盖的角落。
//! 目标不是"再跑一遍正常路径"，而是"能不能把存储层弄坏"。
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use orditex_store::{
    atomic, encoding, locks, newline, snapshot::SnapshotStore, wal::Wal, TextEncoding,
};

fn workdir(tag: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("store-adversarial")
        .join(tag);
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

// ---------- WAL ----------

#[test]
fn wal_replay_twice_is_idempotent() {
    let dir = workdir("wal-idem");
    let wal = Wal::new(&dir);
    wal.append("a.md", 0, 0, "你好").unwrap();
    // "你好" 占 6 字节，追加必须落在字边界上
    wal.append("a.md", 6, 6, "世界").unwrap();

    let base = String::new();
    let r1 = wal.replay("a.md", &base).unwrap();
    assert_eq!(r1.text, "你好世界");
    // 再重放一次应得到同样结果（不能把补丁叠加两遍）
    let r2 = wal.replay("a.md", &base).unwrap();
    assert_eq!(r2.text, "你好世界", "重放两次结果必须一致");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn wal_tolerates_torn_tail() {
    let dir = workdir("wal-torn");
    let wal = Wal::new(&dir);
    wal.append("b.md", 0, 0, "完整一条").unwrap();
    let path = wal.path_for("b.md");
    // 手工追加半条（模拟进程在写一半时被杀）
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"{\"start\":0,\"end\":0,\"te");
    fs::write(&path, &bytes).unwrap();

    // WAL-M01 新契约：半条记录必须显式报损坏并保留原 WAL，停止不确定重放（不再静默忽略成功）。
    let e = wal.replay("b.md", "").unwrap_err();
    assert_eq!(e.code, orditex_core::ErrCode::HashMismatch, "{e}");
    assert!(e.message.contains("corrupt") && e.message.contains("needs recovery"), "{e}");
    assert_eq!(fs::read(&path).unwrap(), bytes, "原始 WAL（含好前缀+半条）完整保留");
    fs::remove_dir_all(&dir).ok();
}

// ---------- 原子写 ----------

#[test]
fn readonly_target_keeps_original_and_reports_5() {
    let dir = workdir("ro");
    let p = dir.join("a.md");
    fs::write(&p, "原始内容").unwrap();
    let mut perm = fs::metadata(&p).unwrap().permissions();
    perm.set_readonly(true);
    fs::set_permissions(&p, perm).unwrap();

    let err = atomic::write_atomic(&p, "新内容".as_bytes()).unwrap_err();
    assert_eq!(err.code, orditex_core::ErrCode::PermissionDenied, "只读必须返回 5");
    assert_eq!(fs::read_to_string(&p).unwrap(), "原始内容", "原文件不能被破坏");

    let mut perm = fs::metadata(&p).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    fs::set_permissions(&p, perm).unwrap();
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn atomic_write_leaves_no_tmp_garbage() {
    let dir = workdir("tmp-clean");
    let p = dir.join("b.md");
    atomic::write_atomic(&p, "x".as_bytes()).unwrap();
    atomic::write_atomic(&p, "y".as_bytes()).unwrap();
    let leftovers: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "b.md")
        .collect();
    assert!(leftovers.is_empty(), "目录里留下了临时文件: {leftovers:?}");
    fs::remove_dir_all(&dir).ok();
}

// ---------- 编码 ----------

#[test]
fn gbk_roundtrip_and_unsupported_chars_do_not_panic() {
    let text = "中文标点，。！？ABC123";
    let bytes = encoding::encode(text, TextEncoding::Gbk, false).unwrap();
    let back = encoding::decode(&bytes);
    assert_eq!(back.text, text);
    assert_eq!(back.encoding, TextEncoding::Gbk);

    // GBK 表示不了的字符：允许有损或报错，但绝不能 panic
    let emoji = "😀中文";
    match encoding::encode(emoji, TextEncoding::Gbk, false) {
        Ok(b) => {
            let back = encoding::decode(&b);
            assert!(back.text.contains("中文"), "可表示的部分要保住");
        }
        Err(_) => {}
    }
}

#[test]
fn utf16_le_be_roundtrip() {
    for enc in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
        let text = "中文 abc 😀";
        let bytes = encoding::encode(text, enc, true).unwrap();
        let back = encoding::decode(&bytes);
        assert_eq!(back.text, text, "{enc:?} 往返失败");
    }
}

// ---------- 换行 ----------

#[test]
fn crlf_stays_crlf_after_edit() {
    let dir = workdir("newline");
    let p = dir.join("a.md");
    fs::write(&p, "第一行\r\n第二行\r\n").unwrap();
    let det = newline::detect(&fs::read_to_string(&p).unwrap());
    assert_eq!(det.style, newline::NewlineStyle::Crlf);

    let edited = "第一行\r\n第二行\n第三行\n"; // 新加了 LF
    let fixed = newline::apply_if_needed(edited, det.style);
    assert!(!fixed.contains("\n\n"));
    let lf_only: Vec<&str> = fixed.split("\r\n").collect();
    assert!(lf_only.len() >= 3, "应统一成 CRLF: {fixed:?}");
    assert!(!fixed.replace("\r\n", "").contains('\n'), "不能残留裸 LF: {fixed:?}");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn bare_cr_is_detected_as_something_sane() {
    // 只有 \r 的老式 Mac 文件：不能崩，且要给出一个明确结论
    let det = newline::detect("a\rb\rc\r");
    assert!(matches!(
        det.style,
        newline::NewlineStyle::Crlf | newline::NewlineStyle::Lf
    ));
}

// ---------- 快照 ----------

#[test]
fn snapshot_keeps_manual_and_prunes_old_auto() {
    let dir = workdir("snap");
    let store = SnapshotStore::new(&dir);
    let doc = "a.md";

    let manual = store.create(doc, "手动一版", Some("修订")).unwrap();
    let body = store.read_body(&manual).unwrap();
    assert_eq!(body, "手动一版");

    let auto = store.create(doc, "自动一版", None).unwrap();
    assert!(store.read_body(&auto).unwrap() == "自动一版");

    let report = store.prune(doc, SystemTime::now()).unwrap();
    assert!(report.manual_kept >= 1, "手动快照必须保留");
    // 手动快照不在被清理列表里
    assert!(
        !report.removed.iter().any(|id| id == &manual.id),
        "手动快照被误删: {:?}",
        report.removed
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn snapshot_restore_takes_safety_copy_first() {
    let dir = workdir("snap-restore");
    let store = SnapshotStore::new(&dir);
    let doc = "b.md";
    let first = store.create(doc, "第一版", Some("甲")).unwrap();
    let _second = store.create(doc, "第二版", Some("乙")).unwrap();

    let before = store.list(doc).unwrap().len();
    let outcome = store.restore(doc, &first.id).unwrap();
    assert_eq!(outcome.text, "第一版");
    let after = store.list(doc).unwrap().len();
    assert_eq!(after, before + 1, "恢复前必须自动多拍一份当前状态");
    fs::remove_dir_all(&dir).ok();
}
// ---------- 锁 ----------

#[test]
fn lock_released_on_drop_then_reacquirable() {
    let dir = workdir("lock");
    let mgr = locks::LockManager::new(&dir);
    {
        let _l = mgr.try_lock("a.md").unwrap();
    } // drop
    let again = mgr.try_lock("a.md");
    assert!(again.is_ok(), "drop 之后应能重新加锁");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn stale_lock_from_dead_pid_can_be_stolen() {
    let dir = workdir("lock-stale");
    let mgr = locks::LockManager::new(&dir);
    fs::create_dir_all(mgr.dir()).unwrap();
    // 造一个不存在的 pid
    let info = locks::LockInfo::new("a.md", 4294967290u32, std::time::SystemTime::now());
    fs::write(mgr.path_for("a.md"), serde_json::to_vec(&info).unwrap()).unwrap();
    let got = mgr.steal_if_stale("a.md", Duration::from_secs(0));
    assert!(got.is_ok(), "死 pid 的锁应该能抢");
    fs::remove_dir_all(&dir).ok();
}


