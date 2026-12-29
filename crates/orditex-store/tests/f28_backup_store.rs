//! F-28 存储层验收（二）：备份 zip `backup_zip` 与导入 `import_project`。
//! 覆盖：默认输出位置/不覆盖、包含与排除规则、--include-orditex、路径规范、读取失败清理、
//! 导入 round-trip、非空目标拒绝、Zip Slip 各变体、符号链接、重复/冲突路径、炸弹上限、
//! 非工程 / 不安全清单回滚、CRC 损坏回滚、易变条目忽略。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_core::ErrCode;
use orditex_store::locks::LockManager;
use orditex_store::{
    backup_zip, check_project, import_project, BackupOptions, ImportOptions, Project, SnapshotStore,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn tmp(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("orditex-f28b-{tag}-{}-{n}", std::process::id()));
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

fn read(root: &Path, rel: &str) -> Vec<u8> {
    fs::read(root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap()
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)).exists()
}

fn cleanup(root: &Path) {
    let _ = fs::remove_dir_all(root);
}

/// 带各种应排除 / 应包含文件的标准工程（不含 .orditex 历史数据）。
fn fixture(tag: &str) -> PathBuf {
    let root = tmp(tag);
    Project::create(&root, "F28 备份工程").unwrap();
    write(&root, "第一章.md", "# 第一章\n\n雨夜重逢。\n".as_bytes());
    write(&root, "第一卷/序.md", "# 序\n\n海风很咸。\n".as_bytes());
    write(&root, "第一卷/out/keep.md", "嵌套 out 是普通稿件目录\n".as_bytes());
    write(&root, "notes.txt", b"notes\n");
    write(&root, "assets/cover.png", &[0x89, b'P', b'N', b'G', 0, 1, 2, 255]);
    write(&root, "sub/dist/keep.md", "子目录 dist 是普通稿件\n".as_bytes());
    write(&root, ".orditex/compile.json", br#"{"artifact_dirs":["dist/"],"entries":[]}"#);
    let (_p, _) = Project::open_and_sync(&root).unwrap();

    // 以下都不应进入备份
    write(&root, "out/book.html", b"<html>compiled</html>");
    write(&root, "dist/book.css", b"body{}");
    write(&root, "node_modules/pkg/index.js", b"module.exports=1;");
    write(&root, "target/junk.bin", &[0u8; 16]);
    write(&root, ".orditex/index/head.json", br#"{"big":"cache"}"#);
    write(&root, ".orditex/audit/a.jsonl", b"{\"event\":\"x\"}\n");
    write(&root, ".orditex/locks/stale.lock", b"{}");
    write(&root, ".orditex/wal/old.wal", b"{\"seq\":1}\n");
    write(&root, "foo.tmp", b"tmp");
    write(&root, "~$lock.docx", b"office lock");
    write(&root, ".hidden.md", b"hidden");
    write(&root, "Thumbs.db", b"junk");
    write(&root, "src/bar.lock", b"lock");
    write(&root, ".git/config", b"[core]");
    root
}

const BASE_NAMES: &[&str] = &[
    ".gitignore",
    ".orditex/project.json",
    "assets/cover.png",
    "notes.txt",
    "sub/dist/keep.md",
    "第一卷/out/keep.md",
    "第一卷/序.md",
    "第一章.md",
];

fn zip_names(path: &Path) -> Vec<String> {
    let mut za = ZipArchive::new(File::open(path).unwrap()).unwrap();
    (0..za.len()).map(|i| za.by_index(i).unwrap().name().unwrap().to_string()).collect()
}

fn zip_read(path: &Path, name: &str) -> Vec<u8> {
    let mut za = ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut f = za.by_name(name).unwrap();
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).unwrap();
    buf
}

fn part_leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".part"))
        .collect()
}

fn assert_safe_entry_names(names: &[String]) {
    for n in names {
        assert!(!n.is_empty(), "空条目名");
        assert!(!n.contains('\\'), "条目名必须用 / 分隔：{n}");
        assert!(!n.starts_with('/'), "条目名不能是绝对路径：{n}");
        assert!(!n.contains(':'), "条目名不能含冒号：{n}");
        assert!(n.split('/').all(|c| !c.is_empty() && c != "." && c != ".."), "条目名不能含空段/./..：{n}");
    }
}

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let f = File::create(path).unwrap();
    let mut zw = ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        if name.ends_with('/') {
            zw.add_directory(*name, opts).unwrap();
        } else {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
    }
    zw.finish().unwrap();
}

fn real_manifest(tag: &str) -> Vec<u8> {
    let root = tmp(tag);
    Project::create(&root, "F28 手工包工程").unwrap();
    let bytes = fs::read(root.join(".orditex/project.json")).unwrap();
    cleanup(&root);
    bytes
}

fn names_set(v: &[String]) -> BTreeSet<String> {
    v.iter().cloned().collect()
}

fn expect_set(want: &[&str]) -> BTreeSet<String> {
    want.iter().map(|s| s.to_string()).collect()
}

// ================================================================ 备份

#[test]
fn backup_default_location_and_entry_rules() {
    let root = fixture("bk");
    let outdir = tmp("bk-out");
    let opts = BackupOptions { out: Some(outdir.join("plain.zip")), include_orditex: false, force: false };
    let r = backup_zip(&root, &opts).unwrap();
    assert_eq!(r.title, "F28 备份工程");
    assert!(r.verified);
    assert!(!r.includes_orditex);
    assert_eq!(r.zip_path, outdir.join("plain.zip"));
    assert_eq!(r.files, BASE_NAMES.len());
    assert_eq!(names_set(&r.entries), expect_set(BASE_NAMES), "实际条目：{:?}", r.entries);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_safe_entry_names(&r.entries);

    // 真正打开 zip 核对：条目名集合、内容一致、没有排除项
    let names = zip_names(&r.zip_path);
    assert_eq!(names_set(&names), expect_set(BASE_NAMES));
    assert_eq!(zip_read(&r.zip_path, "第一章.md"), "# 第一章\n\n雨夜重逢。\n".as_bytes());
    assert_eq!(zip_read(&r.zip_path, "assets/cover.png"), vec![0x89, b'P', b'N', b'G', 0, 1, 2, 255]);
    assert_eq!(zip_read(&r.zip_path, "sub/dist/keep.md"), "子目录 dist 是普通稿件\n".as_bytes());
    assert_eq!(zip_read(&r.zip_path, ".orditex/project.json"), read(&root, ".orditex/project.json"));
    for n in &names {
        assert!(!n.starts_with("out/"), "顶层 out 不应打包：{n}");
        assert!(!n.starts_with("dist/"), "成稿产物目录不应打包：{n}");
        assert!(!n.starts_with("node_modules/") && !n.starts_with("target/"), "{n}");
        assert!(!n.contains("locks/") && !n.contains("wal/") && !n.contains("index/") && !n.contains("audit/"), "{n}");
        assert!(!n.ends_with(".tmp") && !n.ends_with(".lock") && !n.ends_with(".docx"), "{n}");
        assert_ne!(n, "Thumbs.db");
        assert_ne!(n, ".hidden.md");
    }
    let total: u64 = names.iter().map(|n| zip_read(&r.zip_path, n).len() as u64).sum();
    assert_eq!(r.bytes_uncompressed, total);
    assert_eq!(r.bytes_zip, fs::metadata(&r.zip_path).unwrap().len());
    assert!(part_leftovers(&outdir).is_empty(), "不应留下 .part 临时文件");
    cleanup(&root);
    cleanup(&outdir);
}

#[test]
fn backup_include_orditex_whitelists_history_and_still_excludes_volatile() {
    let root = fixture("bklum");
    let store = SnapshotStore::new(&root);
    let snap = store.create("第一章.md", "第一章旧稿", Some("手动快照")).unwrap();
    write(&root, ".orditex/trash/t1/payload/x.txt", b"trashed content");
    write(&root, ".orditex/chunks/第一章/0.chunk", b"dirty chunk");
    write(&root, ".orditex/stats.json", b"{\"version\":1}");
    write(&root, ".orditex/mentions.json", "{\"terms\":[\"甲\"]}".as_bytes());
    write(&root, ".orditex/archive-origins.json", b"{\"origins\":[]}");
    write(&root, ".orditex/archive/旧章.md", "归档的旧章\n".as_bytes());
    write(&root, ".orditex/README.md", b"orditex dir readme");
    // 不在白名单里的 .orditex 内容不应进入
    write(&root, ".orditex/unknown-cache.bin", b"should not pack");
    write(&root, ".orditex/snapshots/第一章/.leftover.pid.0.tmp", b"tmp");
    write(&root, ".orditex/trash/t1/.lock", b"tmp");

    let outdir = tmp("bklum-out");
    let opts = BackupOptions { out: Some(outdir.join("full.zip")), include_orditex: true, force: false };
    let r = backup_zip(&root, &opts).unwrap();
    assert!(r.includes_orditex);
    assert!(r.verified);
    let mut want: Vec<String> = BASE_NAMES.iter().map(|s| s.to_string()).collect();
    for extra in [
        ".orditex/README.md",
        ".orditex/archive-origins.json",
        ".orditex/archive/旧章.md",
        ".orditex/chunks/第一章/0.chunk",
        ".orditex/compile.json",
        ".orditex/mentions.json",
        ".orditex/stats.json",
        ".orditex/trash/t1/payload/x.txt",
        ".orditex/history/index.json",
    ] {
        want.push(extra.to_string());
    }
    want.push(format!(".orditex/history/versions/{}.json", snap.id));
    // Unified history objects are content-addressed: include exactly the object files present on disk.
    for e in walkdir::WalkDir::new(root.join(".orditex/history/objects")).into_iter().flatten() {
        if e.file_type().is_file() {
            let rel = e.path().strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            want.push(rel);
        }
    }
    let want_set: BTreeSet<String> = want.into_iter().collect();
    assert_eq!(names_set(&r.entries), want_set, "实际：{:?}", r.entries);
    assert_safe_entry_names(&r.entries);
    for n in &r.entries {
        assert!(!n.contains("/locks/") && !n.contains("/wal/") && !n.contains("/index/") && !n.contains("/audit/"), "易变/缓存目录不应进包：{n}");
        assert!(!n.ends_with(".tmp") && !n.ends_with(".lock"), "{n}");
    }
    assert!(!r.entries.iter().any(|n| n.contains("unknown-cache")), "{:?}", r.entries);
    // 统一版本库进了包：版本清单记录了文档路径，内容对象与磁盘上的内容块逐字节一致。
    let meta_bytes = zip_read(&r.zip_path, &format!(".orditex/history/versions/{}.json", snap.id));
    let meta: serde_json::Value = serde_json::from_slice(&meta_bytes).unwrap();
    assert_eq!(meta["docs"][0]["path"], "第一章.md");
    assert_eq!(meta["meta"]["snapshot_doc"], "第一章.md");
    let chunk_hash = meta["docs"][0]["chunks"][0]["hash"].as_str().unwrap();
    let obj_name = format!(".orditex/history/objects/{}/{}", &chunk_hash[..2], chunk_hash);
    assert_eq!(zip_read(&r.zip_path, &obj_name), read(&root, &obj_name));
    assert!(!r.entries.iter().any(|n| n.starts_with(".orditex/snapshots/")), "new snapshots no longer write the legacy directory");
    assert_eq!(zip_read(&r.zip_path, ".orditex/archive/旧章.md"), "归档的旧章\n".as_bytes());
    cleanup(&root);
    cleanup(&outdir);
}

#[test]
fn backup_default_paths_are_outside_project_and_unique() {
    let root = fixture("bkdefault");
    let r1 = backup_zip(&root, &BackupOptions::default()).unwrap();
    let r2 = backup_zip(&root, &BackupOptions::default()).unwrap();
    assert_ne!(r1.zip_path, r2.zip_path, "连续备份不能互相覆盖");
    assert!(r1.zip_path.is_file() && r2.zip_path.is_file());
    assert_eq!(r1.zip_path.parent(), root.parent());
    let dirname = root.file_name().unwrap().to_string_lossy().to_string();
    let fname = r1.zip_path.file_name().unwrap().to_string_lossy().to_string();
    assert!(fname.starts_with(&format!("{dirname}-backup-")) && fname.ends_with(".zip"), "{fname}");
    assert!(!r1.zip_path.starts_with(&root), "备份 zip 必须在工程目录之外");
    // 工程目录里没有多出 zip
    assert!(!exists(&root, &fname));
    assert!(r1.verified && r2.verified);
    let _ = fs::remove_file(&r1.zip_path);
    let _ = fs::remove_file(&r2.zip_path);
    cleanup(&root);
}

#[test]
fn backup_refuses_overwrite_unsafe_out_and_bad_targets() {
    let root = fixture("bkrefuse");
    let outdir = tmp("bkrefuse-out");
    let out = outdir.join("bk.zip");

    // 1) 输出进工程目录内部 → 拒绝（不写任何东西）
    let inside = root.join("backup.zip");
    let e = backup_zip(&root, &BackupOptions { out: Some(inside.clone()), ..Default::default() }).unwrap_err();
    assert_eq!(e.code, ErrCode::General, "{}", e.message);
    assert!(e.message.contains("不能写进工程目录内部"), "{}", e.message);
    assert!(!inside.exists());
    let inside_orditex = root.join(".orditex/backup.zip");
    let e = backup_zip(&root, &BackupOptions { out: Some(inside_orditex.clone()), ..Default::default() }).unwrap_err();
    assert_eq!(e.code, ErrCode::General);
    assert!(!inside_orditex.exists());

    // 2) 第一次成功；第二次默认拒绝覆盖，原文件一字节不变
    let r1 = backup_zip(&root, &BackupOptions { out: Some(out.clone()), include_orditex: false, force: false }).unwrap();
    let first_bytes = fs::read(&out).unwrap();
    // 改一下工程，让第二次内容必然不同
    write(&root, "新增.md", "新加的一章\n".as_bytes());
    let e = backup_zip(&root, &BackupOptions { out: Some(out.clone()), include_orditex: true, force: false }).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("已存在"), "{}", e.message);
    assert_eq!(fs::read(&out).unwrap(), first_bytes, "被拒绝时既有备份必须原封不动");
    assert_eq!(r1.zip_path, out);
    assert!(part_leftovers(&outdir).is_empty());

    // 3) 明确 force 才覆盖，且覆盖后是完整可校验的新包（包含新增文档与 .orditex）
    let r2 = backup_zip(&root, &BackupOptions { out: Some(out.clone()), include_orditex: true, force: true }).unwrap();
    assert!(r2.verified && r2.includes_orditex);
    assert!(r2.entries.contains(&"新增.md".to_string()));
    assert!(r2.entries.contains(&".orditex/compile.json".to_string()));
    assert_eq!(fs::metadata(&out).unwrap().len(), r2.bytes_zip);
    let mut za = ZipArchive::new(File::open(&out).unwrap()).unwrap();
    for i in 0..za.len() {
        let mut f = za.by_index(i).unwrap();
        let mut sink = std::io::sink();
        std::io::copy(&mut f, &mut sink).unwrap();
    }
    assert!(part_leftovers(&outdir).is_empty());

    // 4) 输出目标是已存在的目录 → 拒绝
    let d = outdir.join("adir.zip");
    fs::create_dir_all(&d).unwrap();
    let e = backup_zip(&root, &BackupOptions { out: Some(d.clone()), ..Default::default() }).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(d.is_dir());

    // 5) 源文件读不了 → 报错且不留下半个 zip / .part
    let blocked = fixture("bkreadfail");
    let out2 = outdir.join("will-fail.zip");
    // Windows：用不允许共享读的独占句柄占住源文档，读取必然失败
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(blocked.join("第一章.md")).unwrap();
        let e = backup_zip(&blocked, &BackupOptions { out: Some(out2.clone()), ..Default::default() }).unwrap_err();
        assert!(e.message.contains("读取源文件失败") || e.message.contains("读源 / 写 zip"), "{}", e.message);
        drop(held);
        assert!(!out2.exists(), "失败时不能在目标位置留下半个 zip");
        assert!(part_leftovers(&outdir).is_empty(), "失败时必须清理 .part 临时文件：{:?}", part_leftovers(&outdir));
    }
    cleanup(&blocked);
    // 6) 输出父目录不存在 → 自动创建并成功
    let nested = outdir.join("a/b/c.zip");
    let r3 = backup_zip(&root, &BackupOptions { out: Some(nested.clone()), ..Default::default() }).unwrap();
    assert!(nested.is_file() && r3.verified);
    cleanup(&root);
    cleanup(&outdir);
}

// ================================================================ 导入

#[test]
fn import_roundtrip_full_and_plain() {
    // --- 带 .orditex 的完整备份 → 导入 → 工程可打开、体检查无错误、快照可读
    let src = fixture("imp-src");
    let store = SnapshotStore::new(&src);
    let snap = store.create("第一卷/序.md", "序的旧稿", Some("手动")).unwrap();
    write(&src, ".orditex/trash/t1/payload/x.txt", b"trashed");
    write(&src, ".orditex/chrome-cache.bin", b"not in whitelist");
    let outdir = tmp("imp-zip");
    let zip = outdir.join("full.zip");
    let bk = backup_zip(&src, &BackupOptions { out: Some(zip.clone()), include_orditex: true, force: false }).unwrap();
    let dest = tmp("imp-dst").join("restored");
    let r = import_project(&zip, &dest, &ImportOptions::default()).unwrap();
    assert_eq!(r.title, "F28 备份工程");
    assert_eq!(r.files, bk.entries.len());
    assert_eq!(r.bytes, bk.bytes_uncompressed);
    assert!(r.included_orditex);
    assert!(r.ignored_volatile.is_empty(), "{:?}", r.ignored_volatile);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(r.docs >= 5, "docs={}", r.docs);
    for name in &bk.entries {
        assert!(exists(&dest, name), "导入后缺 {name}");
    }
    assert_eq!(read(&dest, "第一章.md"), "# 第一章\n\n雨夜重逢。\n".as_bytes());
    assert_eq!(read(&dest, "第一卷/out/keep.md"), "嵌套 out 是普通稿件目录\n".as_bytes());
    assert_eq!(read(&dest, "assets/cover.png"), vec![0x89, b'P', b'N', b'G', 0, 1, 2, 255]);
    assert!(!exists(&dest, ".orditex/chrome-cache.bin"));
    assert!(!exists(&dest, ".orditex/locks/stale.lock"));
    assert!(!exists(&dest, ".orditex/wal/old.wal"));
    assert!(!exists(&dest, ".orditex/index/head.json"));
    // 导入后可用：工程层能打开；快照列表/正文可读；体检无错误
    let p = Project::open(&dest).unwrap();
    assert_eq!(p.manifest().title, "F28 备份工程");
    let dst_store = SnapshotStore::new(&dest);
    let listed = dst_store.list("第一卷/序.md").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, snap.id);
    assert_eq!(dst_store.read_body(&listed[0]).unwrap(), "序的旧稿");
    let h = check_project(&dest).unwrap();
    assert!(h.healthy, "导入后不应有 error：{:?}", h.items);
    assert!(h.clean, "完整备份导入后体检应干净：{:?}", h.items);
    cleanup(&dest);
    cleanup(&outdir);

    // --- 不含 .orditex 的普通备份 → 导入后只有清单 + 稿件/附件
    let zip2 = tmp("imp-zip2").join("plain.zip");
    let bk2 = backup_zip(&src, &BackupOptions { out: Some(zip2.clone()), include_orditex: false, force: false }).unwrap();
    let dest2 = tmp("imp-dst2").join("restored");
    let r2 = import_project(&zip2, &dest2, &ImportOptions::default()).unwrap();
    assert_eq!(r2.files, bk2.entries.len());
    assert!(!r2.included_orditex);
    assert_eq!(r2.title, "F28 备份工程");
    assert!(!exists(&dest2, ".orditex/snapshots"));
    assert!(exists(&dest2, ".orditex/project.json"));
    assert!(Project::open(&dest2).is_ok());
    let h2 = check_project(&dest2).unwrap();
    assert!(h2.clean, "普通备份（本 fixture 没有真正归档稿件）导入后应干净：{:?}", h2.items);
    cleanup(&dest2);
    cleanup(&src);
}

#[test]
fn import_target_must_be_absent_or_empty_and_never_overwrites() {
    let manifest = real_manifest("imp-manifest");
    let zip = tmp("imp-tgt-zip").join("ok.zip");
    make_zip(&zip, &[(".orditex/project.json", &manifest), ("a.md", b"imported a\n")]);

    // 1) 既有空目录 → 允许
    let empty = tmp("imp-empty");
    let r = import_project(&zip, &empty, &ImportOptions::default()).unwrap();
    assert_eq!(r.files, 2);
    assert_eq!(read(&empty, "a.md"), b"imported a\n");
    cleanup(&empty);

    // 2) 非空目录 → Conflict，既有文件原封不动、不新增任何条目
    let busy = tmp("imp-busy");
    write(&busy, "keep.txt", b"my precious");
    let before: Vec<_> = fs::read_dir(&busy).unwrap().flatten().map(|e| e.file_name()).collect();
    let e = import_project(&zip, &busy, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("非空"), "{}", e.message);
    assert_eq!(read(&busy, "keep.txt"), b"my precious");
    assert!(!exists(&busy, "a.md") && !exists(&busy, ".orditex"));
    let after: Vec<_> = fs::read_dir(&busy).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(before.len(), after.len());
    cleanup(&busy);

    // 3) 目标是已存在的文件 → Conflict，不改它
    let parent = tmp("imp-file");
    let file_target = parent.join("iamafile");
    fs::write(&file_target, b"file content").unwrap();
    let e = import_project(&zip, &file_target, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict);
    assert_eq!(fs::read(&file_target).unwrap(), b"file content");

    // 4) zip 不存在 → NotFound
    let nope = tmp("imp-nope").join("nope.zip");
    let e = import_project(&nope, &tmp("imp-nope-dst").join("x"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::NotFound);
    cleanup(&parent);
}

#[test]
fn import_rejects_zip_slip_variants_without_touching_outside() {
    let manifest = real_manifest("imp-slip-manifest");
    let base = tmp("imp-slip");
    let bad_names: &[&str] = &[
        "../evil.md",
        "..\\evil.md",
        "/abs.md",
        "C:/win.md",
        "c:/win.md",
        "a/../../evil.md",
        "a//b.md",
        "./a.md",
        "a/./b.md",
        "a.md.",
        "dir /b.md",
        "CON.md",
        "nul",
        "sub/CON.txt",
        "a:b.md",
        "a\u{7f}b.md",
        "..",
    ];
    for (i, bad) in bad_names.iter().enumerate() {
        let zip = base.join(format!("slip-{i}.zip"));
        make_zip(&zip, &[(".orditex/project.json", &manifest), (bad, b"pwn")]);
        let dest = base.join(format!("dst-{i}")).join("out");
        let e = import_project(&zip, &dest, &ImportOptions::default()).unwrap_err();
        assert_eq!(e.code, ErrCode::Conflict, "坏条目 {bad:?} 应被拒绝为冲突/不安全：{}", e.message);
        assert!(!dest.exists(), "坏条目 {bad:?} 被拒后不应留下目标目录");
        assert!(!base.join("evil.md").exists(), "不得写到目标目录之外（{bad:?}）");
        assert!(!base.join("abs.md").exists() && !base.join("win.md").exists());
        assert!(!base.join("dst-0").join("evil.md").exists());
    }
    // 反向对照：同样的打包方式，普通相对路径可以正常导入
    let good = base.join("good.zip");
    make_zip(&good, &[(".orditex/project.json", &manifest), ("dir/good.md", b"ok")]);
    let dest = base.join("good-dst");
    let r = import_project(&good, &dest, &ImportOptions::default()).unwrap();
    assert_eq!(r.files, 2);
    assert_eq!(read(&dest, "dir/good.md"), b"ok");
    cleanup(&base);
}

#[test]
fn import_rejects_symlinks_duplicates_and_path_conflicts() {
    let manifest = real_manifest("imp-dup-manifest");
    let base = tmp("imp-dup");

    // 1) 符号链接条目（unix mode 0o120777）
    let link_zip = base.join("link.zip");
    {
        let f = File::create(&link_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let def = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(".orditex/project.json", def).unwrap();
        zw.write_all(&manifest).unwrap();
        // 真正的符号链接条目（外部属性带 S_IFLNK）
        zw.add_symlink("link.md", "/etc/passwd", def).unwrap();
        zw.finish().unwrap();
    }
    let dest = base.join("link-dst");
    let e = import_project(&link_zip, &dest, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("符号链接"), "{}", e.message);
    assert!(!dest.exists());

    // 2) 压缩包里的符号链接即使不指向外部也一律拒收
    // 3) 重复路径
    // ZipWriter 本身拒绝写重名，这里写两个不同名再把其中一个的文件名改成和另一个相同，
    // 手工制造「重复路径」的恶意包（本地头 + 中央目录里的名字都替换）。
    let dup_zip = base.join("dup.zip");
    {
        let f = File::create(&dup_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let def = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(".orditex/project.json", def).unwrap();
        zw.write_all(&manifest).unwrap();
        zw.start_file("a.md", def).unwrap();
        zw.write_all(b"first").unwrap();
        zw.start_file("b.md", def).unwrap();
        zw.write_all(b"second").unwrap();
        zw.finish().unwrap();
    }
    let mut raw = fs::read(&dup_zip).unwrap();
    let hits = find_subslice(&raw, b"b.md").unwrap();
    raw[hits..hits + 4].copy_from_slice(b"a.md");
    assert!(find_subslice(&raw[hits + 4..], b"b.md").is_some(), "中央目录里的名字也应被替换");
    for i in (0..raw.len()).rev() {
        if raw[i..].starts_with(b"b.md") {
            raw[i..i + 4].copy_from_slice(b"a.md");
        }
    }
    assert!(find_subslice(&raw, b"b.md").is_none());
    fs::write(&dup_zip, &raw).unwrap();
    let dest = base.join("dup-dst");
    let e = import_project(&dup_zip, &dest, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("重复路径"), "{}", e.message);
    assert!(!dest.exists());

    // 4) 仅大小写不同的路径（Windows 上会互相覆盖）
    let case_zip = base.join("case.zip");
    make_zip(&case_zip, &[(".orditex/project.json", &manifest), ("A.md", b"upper"), ("a.md", b"lower")]);
    let e = import_project(&case_zip, &base.join("case-dst"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("重复路径"), "{}", e.message);
    assert!(!base.join("case-dst").exists());

    // 5) 文件与目录同名冲突（隐式父目录）
    let fd_zip = base.join("fd.zip");
    make_zip(&fd_zip, &[(".orditex/project.json", &manifest), ("x", b"file"), ("x/y.md", b"child")]);
    let e = import_project(&fd_zip, &base.join("fd-dst"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(!base.join("fd-dst").exists());

    // 6) 显式目录条目与同名文件冲突
    let fd2_zip = base.join("fd2.zip");
    {
        let f = File::create(&fd2_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let def = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(".orditex/project.json", def).unwrap();
        zw.write_all(&manifest).unwrap();
        zw.add_directory("z/", def).unwrap();
        zw.start_file("z", def).unwrap();
        zw.write_all(b"file z").unwrap();
        zw.finish().unwrap();
    }
    let e = import_project(&fd2_zip, &base.join("fd2-dst"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(!base.join("fd2-dst").exists());
    cleanup(&base);
}

#[test]
fn import_rejects_bombs_and_enforces_limits() {
    let manifest = real_manifest("imp-bomb-manifest");
    let base = tmp("imp-bomb");

    // 1) 单条超限
    let big = vec![b'a'; 4096];
    let z1 = base.join("big.zip");
    make_zip(&z1, &[(".orditex/project.json", &manifest), ("big.md", &big)]);
    let opts = ImportOptions { max_entry_bytes: 1024, ..Default::default() };
    let e = import_project(&z1, &base.join("dst1"), &opts).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("单条上限"), "{}", e.message);
    assert!(!base.join("dst1").exists());

    // 2) 总大小超限（声明大小在解压前就累计拒绝）
    let chunk = vec![b'b'; 800];
    let z2 = base.join("total.zip");
    make_zip(&z2, &[(".orditex/project.json", &manifest), ("a.md", &chunk), ("b.md", &chunk)]);
    let opts = ImportOptions { max_total_bytes: manifest.len() as u64 + 1000, ..Default::default() };
    let e = import_project(&z2, &base.join("dst2"), &opts).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("总大小"), "{}", e.message);
    assert!(!base.join("dst2").exists());

    // 3) 压缩比异常（高压缩内容）
    let zeros = vec![b'0'; 300 * 1024];
    let z3 = base.join("ratio.zip");
    make_zip(&z3, &[(".orditex/project.json", &manifest), ("zeros.md", &zeros)]);
    let opts = ImportOptions { max_ratio: 10, ..Default::default() };
    let e = import_project(&z3, &base.join("dst3"), &opts).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("压缩比"), "{}", e.message);
    assert!(!base.join("dst3").exists());

    // 4) 条目数超限
    let many: Vec<(String, Vec<u8>)> = (0..8).map(|i| (format!("f{i}.md"), b"x".to_vec())).collect();
    let z4 = base.join("many.zip");
    {
        let f = File::create(&z4).unwrap();
        let mut zw = ZipWriter::new(f);
        let def = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(".orditex/project.json", def).unwrap();
        zw.write_all(&manifest).unwrap();
        for (n, d) in &many {
            zw.start_file(n.as_str(), def).unwrap();
            zw.write_all(d).unwrap();
        }
        zw.finish().unwrap();
    }
    let opts = ImportOptions { max_entries: 4, ..Default::default() };
    let e = import_project(&z4, &base.join("dst4"), &opts).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("条目过多"), "{}", e.message);
    assert!(!base.join("dst4").exists());

    // 5) 默认上限下，一个正常的小包可以导入
    let ok = base.join("ok.zip");
    make_zip(&ok, &[(".orditex/project.json", &manifest), ("a.md", b"hello")]);
    let r = import_project(&ok, &base.join("dst-ok"), &ImportOptions::default()).unwrap();
    assert_eq!(r.files, 2);
    cleanup(&base);
}

#[test]
fn import_rejects_non_projects_and_rolls_back_on_unsafe_manifest() {
    let base = tmp("imp-rollback");
    // 1) 不是 zip
    let notzip = base.join("notzip.zip");
    fs::write(&notzip, b"this is definitely not a zip archive").unwrap();
    let e = import_project(&notzip, &base.join("d0"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(!base.join("d0").exists());

    // 2) 空 zip
    let empty_zip = base.join("empty.zip");
    ZipWriter::new(File::create(&empty_zip).unwrap()).finish().unwrap();
    let e = import_project(&empty_zip, &base.join("d1"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(!base.join("d1").exists());

    // 3) 没有 .orditex/project.json 的普通 zip → 拒绝且不建目标目录
    let plain = base.join("plain.zip");
    make_zip(&plain, &[("a.md", b"just a doc")]);
    let e = import_project(&plain, &base.join("d2"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("project.json"), "{}", e.message);
    assert!(!base.join("d2").exists());

    // 4) 清单是坏 JSON → 解压后校验失败 → 回滚（目标目录不存在则整个删掉）
    let badjson = base.join("badjson.zip");
    make_zip(&badjson, &[(".orditex/project.json", b"{not json"), ("a.md", b"a"), ("dir/b.md", b"b")]);
    let dest = base.join("d3");
    let e = import_project(&badjson, &dest, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("回滚"), "{}", e.message);
    assert!(!dest.exists(), "回滚必须清掉已解出的全部内容（含子目录）");

    // 5) 清单版本过高 → 拒绝并回滚
    let mut mf: serde_json::Value = serde_json::from_slice(&real_manifest("imp-ver")).unwrap();
    mf["version"] = serde_json::json!(999);
    let high = base.join("high.zip");
    make_zip(&high, &[(".orditex/project.json", serde_json::to_vec(&mf).unwrap().as_slice()), ("a.md", b"a")]);
    let e = import_project(&high, &base.join("d4"), &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::UnsupportedFormat, "{}", e.message);
    assert!(e.message.contains("版本"), "{}", e.message);
    assert!(!base.join("d4").exists());

    // 6) 清单节点路径越界（../）→ 校验失败并回滚；原本存在的空目录保持存在且为空
    let evil_manifest = br#"{"version":1,"title":"evil","roots":[{"path":"../escape.md","title":"x","kind":"doc"},{"path":"C:/abs.md","title":"y","kind":"doc"}]}"#;
    let evil = base.join("evil.zip");
    make_zip(&evil, &[(".orditex/project.json", evil_manifest), ("a.md", b"a"), ("sub/b.md", b"b")]);
    let dest_existing = base.join("d5");
    fs::create_dir_all(&dest_existing).unwrap();
    let e = import_project(&evil, &dest_existing, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::Conflict, "{}", e.message);
    assert!(e.message.contains("回滚") && e.message.contains("不安全"), "{}", e.message);
    assert!(dest_existing.is_dir(), "原本存在的空目录应保留");
    assert_eq!(fs::read_dir(&dest_existing).unwrap().count(), 0, "回滚后必须为空");
    assert!(!base.join("escape.md").exists());

    // 7) 对照：合法的最小清单可以导入
    let ok_manifest = br#"{"version":1,"title":"minimal","roots":[]}"#;
    let ok = base.join("ok.zip");
    make_zip(&ok, &[(".orditex/project.json", ok_manifest), ("a.md", b"a")]);
    let r = import_project(&ok, &base.join("d-ok"), &ImportOptions::default()).unwrap();
    assert_eq!(r.title, "minimal");
    assert_eq!(r.docs, 0);
    cleanup(&base);
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn import_rolls_back_when_entry_data_is_corrupt() {
    let base = tmp("imp-crc");
    let manifest = real_manifest("imp-crc-manifest");
    let payload = b"HELLO_UNIQUE_PAYLOAD_FOR_CRC_FAILURE_0123456789";
    let zip = base.join("crc.zip");
    {
        let f = File::create(&zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let def = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file(".orditex/project.json", def).unwrap();
        zw.write_all(&manifest).unwrap();
        zw.start_file("a.md", stored).unwrap();
        zw.write_all(payload).unwrap();
        zw.finish().unwrap();
    }
    // 篡改第一份正文的原始数据（Stored 不压缩）→ 读取时 CRC 校验失败
    let mut bytes = fs::read(&zip).unwrap();
    let pos = find_subslice(&bytes, payload).expect("zip 里应能找到 Stored 的正文原文");
    bytes[pos] = b'X';
    fs::write(&zip, &bytes).unwrap();

    // 目标不存在 → 失败后整个目录被清掉
    let dest = base.join("newdst");
    let e = import_project(&zip, &dest, &ImportOptions::default()).unwrap_err();
    assert_eq!(e.code, ErrCode::General, "{}", e.message);
    assert!(e.message.contains("回滚"), "{}", e.message);
    assert!(!dest.exists(), "CRC 失败后必须回滚已解出的清单等文件");

    // 目标是既有空目录 → 失败后仍存在且为空
    let dest2 = base.join("emptydst");
    fs::create_dir_all(&dest2).unwrap();
    let e = import_project(&zip, &dest2, &ImportOptions::default()).unwrap_err();
    assert!(e.message.contains("回滚"), "{}", e.message);
    assert!(dest2.is_dir());
    assert_eq!(fs::read_dir(&dest2).unwrap().count(), 0);
    cleanup(&base);
}

#[test]
fn import_ignores_volatile_entries_but_keeps_legit_orditex_data() {
    let base = tmp("imp-vol");
    let manifest = real_manifest("imp-vol-manifest");
    let zip = base.join("vol.zip");
    make_zip(
        &zip,
        &[
            (".orditex/project.json", &manifest),
            ("ok.md", b"ok"),
            (".orditex/stats.json", br#"{"version":1}"#),
            (".orditex/locks/x.lock", b"{}"),
            (".orditex/wal/a.wal", b"{}"),
            (".orditex/wal/a.applied", b"{}"),
            (".orditex/index/head.json", b"{}"),
            (".orditex/audit/audit.jsonl", b"{}\n"),
            (".orditex/.evil.123.0.tmp", b"tmp"),
            (".DS_Store", b"junk"),
            ("Thumbs.db", b"junk"),
            ("sub/~$draft.docx", b"office lock"),
            ("sub/foo.tmp", b"tmp"),
            (".git/hooks/post-checkout", b"#!/bin/sh"),
            ("node_modules/p/i.js", b"x"),
            ("target/out.bin", b"x"),
        ],
    );
    let dest = base.join("dst");
    let r = import_project(&zip, &dest, &ImportOptions::default()).unwrap();
    assert_eq!(r.title, "F28 手工包工程");
    assert!(r.included_orditex, "stats.json 属于正当 .orditex 数据");
    let ignored = names_set(&r.ignored_volatile);
    let want_ignored = expect_set(&[
        ".DS_Store",
        ".git/hooks/post-checkout",
        ".orditex/.evil.123.0.tmp",
        ".orditex/audit/audit.jsonl",
        ".orditex/index/head.json",
        ".orditex/locks/x.lock",
        ".orditex/wal/a.applied",
        ".orditex/wal/a.wal",
        "Thumbs.db",
        "node_modules/p/i.js",
        "sub/~$draft.docx",
        "sub/foo.tmp",
        "target/out.bin",
    ]);
    assert_eq!(ignored, want_ignored);
    assert!(r.warnings.iter().any(|w| w.contains("易变条目")), "{:?}", r.warnings);
    assert_eq!(r.files, 3, "只解出清单 + ok.md + stats.json");
    assert_eq!(read(&dest, "ok.md"), b"ok");
    assert_eq!(read(&dest, ".orditex/stats.json"), br#"{"version":1}"#);
    for gone in [
        ".orditex/locks",
        ".orditex/wal",
        ".orditex/index",
        ".orditex/audit",
        ".git",
        "node_modules",
        "target",
        ".DS_Store",
        "Thumbs.db",
        "sub/~$draft.docx",
        "sub/foo.tmp",
        ".orditex/.evil.123.0.tmp",
    ] {
        assert!(!exists(&dest, gone), "易变/危险条目不应被解压：{gone}");
    }
    assert!(Project::open(&dest).is_ok());
    cleanup(&base);
}

#[test]
fn import_report_and_health_are_clean_for_minimal_project() {
    // 额外冒烟：导入后的工程能继续当正常工程用（写文档 + 保存 + 再体检）
    let base = tmp("imp-use");
    let manifest = real_manifest("imp-use-manifest");
    let zip = base.join("p.zip");
    make_zip(&zip, &[(".orditex/project.json", &manifest), ("新章.md", b"# new\n")]);
    let dest = base.join("dest");
    let r = import_project(&zip, &dest, &ImportOptions::default()).unwrap();
    assert!(r.ignored_volatile.is_empty());
    let (_p, wrote) = Project::open_and_sync(&dest).unwrap();
    assert!(wrote, "导入的工程打开时应补登记新章.md");
    let p = Project::open(&dest).unwrap();
    assert!(p.docs().contains(&"新章.md".to_string()));
    let h = check_project(&dest).unwrap();
    assert!(h.healthy && h.clean, "{:?}", h.items);
    // 锁管理器在导入后的工程上照常工作
    let mgr = LockManager::new(&dest);
    let guard = mgr.try_lock("新章.md").unwrap();
    assert!(mgr.exists("新章.md"));
    drop(guard);
    assert!(!mgr.exists("新章.md"));
    cleanup(&base);
}
