//! 存储安全整改 GUI 接线回归：WAL 合法空恢复、未知/有损编码只读与写回拒绝。

use std::path::{Path, PathBuf};
use orditex_core::TextBuffer;
use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::io::DocIo;
use orditex_store::wal::ReplayOutcome;
use orditex_store::{TextEncoding, Wal};

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn standalone_base() -> PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("store-safety-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}
fn tmpdir(tag: &str) -> PathBuf {
    let _ = standalone_base();
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("orditex-gui-safe-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn rm(d: &Path) { let _ = std::fs::remove_dir_all(d); }

#[test]
fn wal_valid_delete_to_empty_recovers_empty_document_and_survives_save_reopen() {
    let dir = tmpdir("wal-empty");
    let path = dir.join("doc.md");
    std::fs::write(&path, b"abc").unwrap();
    let state_root = orditex_store::standalone::state_root_for(&path);
    let wal = Wal::new(&state_root);
    wal.record_base_hash("doc.md", orditex_store::fnv1a64(b"abc")).unwrap();
    // 用户全选删除后崩溃：WAL 唯一记录把 0..3 替换为空串。
    match wal.append_at("doc.md", 0, 3, "", "2026-12-16T00:00:00Z").unwrap() {
        orditex_store::wal::WalAppend::Recorded(_) => {}
        other => panic!("unexpected append: {other:?}"),
    }
    wal.close_channel("doc.md");
    let raw_rep = wal.replay("doc.md", "abc").unwrap();
    assert_eq!(raw_rep.outcome, ReplayOutcome::ReplayedEmpty);
    assert_eq!(raw_rep.text, "");
    assert_eq!(raw_rep.applied, 1);
    assert!(raw_rep.recovered() && raw_rep.recovered_empty());

    // IO 层：空重放结果必须被采用并计 applied，不能因 text.is_empty 被旧正文覆盖。
    let (text, io) = DocIo::load_text_anchored(&path, None);
    assert_eq!(text, "", "合法全删恢复后的正文就是空串");
    assert_eq!(io.replayed, 1, "必须记为已恢复，Document 才会 dirty/recovered");
    assert!(io.replay_err.is_none(), "{:?}", io.replay_err);

    // Document 层：真实打开最终 buffer 为空、replayed>0、dirty/recovered=true。
    let mut doc = Document::from_path(path.clone()).expect("打开文档");
    assert_eq!(doc.buffer.slice(0..doc.buffer.len_bytes()), "");
    assert_eq!(doc.buffer.len_bytes(), 0);
    assert_eq!(doc.io.replayed, 1);
    assert!(doc.dirty, "恢复结果相对磁盘旧正文是未保存修改");
    assert!(doc.recovered);
    assert!(!doc.editable() == false, "合法恢复的文档可正常保存");
    assert!(state_root.join(".orditex").join("wal").exists());

    // 用户 Ctrl+S：把恢复后的空正文真实写盘；旧正文 abc 不得回写，随后 WAL 被清理。
    assert!(doc.save(), "保存失败：{:?}", doc.save_error);
    assert_eq!(std::fs::read(&path).unwrap(), b"", "磁盘最终是空文件而不是旧 abc");
    assert!(!doc.dirty);
    assert!(wal.list_files().unwrap().is_empty(), "已保存后 WAL 清理，空结果不会被再次重放");

    // 重开：仍是空文件，无 WAL 重放，不出现旧正文幽灵。
    let reopened = Document::from_path(path.clone()).unwrap();
    assert_eq!(reopened.buffer.len_bytes(), 0);
    assert_eq!(reopened.io.replayed, 0);
    assert!(!reopened.dirty && !reopened.recovered);
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    rm(&dir);
}

fn assert_unsafe_encoding_is_readonly(path: &Path, want_unknown: bool, original: &[u8], label: &str) {
    let (text, io) = DocIo::load_text_anchored(path, None);
    assert!(text.contains('\u{FFFD}') || want_unknown, "{label}: lossy decode text expected");
    if want_unknown {
        assert_eq!(io.encoding, TextEncoding::Unknown, "{label}");
    }
    assert!(io.had_errors, "{label}: had_errors");
    assert!(io.encoding_err.is_some(), "{label}: explicit encoding safety reason");
    assert!(io.lock_err.is_some(), "{label}: existing GUI readonly gate sees unified reason");
    assert!(io.replay_err.is_none());

    // 真实 GUI 打开入口：Document 初始化即只读、不可编辑，错误可见（无需改 app.rs，走现有 lock_err 只读闸门）。
    let mut app = OrditexApp::new_for_test();
    app.open_file_at(path.to_path_buf());
    let d = app.doc();
    assert_eq!(d.path.as_deref(), Some(path), "{label}: opened");
    assert!(d.readonly, "{label}: 未知/有损编码打开即 readonly");
    assert!(!d.editable(), "{label}: Document 不可编辑");
    let err = app.last_error.clone().unwrap_or_default();
    assert!(err.contains("只读") || err.contains("编码"), "{label}: 可见只读原因：{err}");
    // 只读闸门：键入无效。
    let before_buf = { let d = app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    app.doc_mut().insert_text("改");
    let after_buf = { let d = app.doc(); d.buffer.slice(0..d.buffer.len_bytes()).to_string() };
    assert_eq!(after_buf, before_buf, "{label}: 不可编辑文档不接受输入");
    // 保存路径：Document::save 与直接 force_save 都必须拒绝且给明确错误，原字节不变。
    let ok = app.doc_mut().save();
    assert!(!ok, "{label}: 有损编码保存必须失败");
    let se = app.doc().save_error.clone().unwrap_or_default();
    assert!(se.contains("拒绝保存") || se.contains("编码") || se.contains("只读"), "{label}: save_error={se}");
    assert_eq!(std::fs::read(path).unwrap(), original, "{label}: Document::save 后原字节逐字节不变");
    let force = app.doc_mut().io.force_save(path, "强制覆盖");
    assert!(force.is_err(), "{label}: force_save 也不得绕过编码安全关卡");
    let fe = force.unwrap_err();
    assert_eq!(fe.code, orditex_core::ErrCode::ReadOnly, "{label}: {fe}");
    assert!(fe.message.contains("拒绝保存") || fe.message.contains("编码"), "{label}: {fe}");
    assert_eq!(std::fs::read(path).unwrap(), original, "{label}: force_save 失败后原字节仍不变");
    // 直接 DocIo::save 同样拒绝。
    let mut io2 = DocIo::open(path);
    assert!(io2.save(path, "覆盖").is_err());
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn gui_opens_unknown_and_lossy_encodings_readonly_and_refuses_all_writeback() {
    let dir = tmpdir("encoding");
    // 1) 审计报告未知二进制样本。
    let unknown = dir.join("unknown.bin.md");
    let raw_unknown = [0x00u8, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00];
    std::fs::write(&unknown, raw_unknown).unwrap();
    assert_unsafe_encoding_is_readonly(&unknown, true, &raw_unknown, "unknown binary");

    // 2) 已识别为 UTF-8 BOM 但正文含非法 0xFF：lossy 解码出 U+FFFD，同样不可编辑保存。
    let lossy = dir.join("lossy-bom.md");
    let mut raw_lossy = vec![0xEFu8, 0xBB, 0xBF];
    raw_lossy.extend_from_slice(b"good-");
    raw_lossy.push(0xFF);
    raw_lossy.extend_from_slice(b"-tail");
    std::fs::write(&lossy, &raw_lossy).unwrap();
    assert_unsafe_encoding_is_readonly(&lossy, false, &raw_lossy, "lossy utf8 bom");
    rm(&dir);
}
