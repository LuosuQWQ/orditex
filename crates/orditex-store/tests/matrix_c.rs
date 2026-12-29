//! C 组验收（存储，27 条）：`docs/16-验收清单-超级列表.md` C-01 … C-27 的可执行版本。
//!
//! - 每条一个 `#[test]`，函数名带 ID；失败 = 发现了真问题，**不放宽断言凑绿**。
//! - C-01 用子进程 + `exit(7)` 模拟「编辑已 fsync 进 WAL、正文还没落盘就被 kill」
//!   （做法同 `crates/orditex-store/tests/acceptance.rs`）。
//! - C-19（两个进程同时写）/ C-25（超长路径）/ C-26（网络盘）/ C-27（文件被独占）
//!   在清单里标了 **S**（需要特殊环境），这里用 `#[ignore]` 占位，理由写在 ignore 文案里。
//! - 临时目录一律落在 `work/matrix-cd/<id>/`。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use orditex_core::ErrCode;
use orditex_store::encoding::{self, TextEncoding};
use orditex_store::newline::{self, NewlineStyle};
use orditex_store::{
    clock, onedrive, remove_dir_all_force, write_atomic, DocLock, LockInfo, LockManager, Project,
    SnapshotStore, Wal, WalAppend, RESTORE_LABEL,
};

// ------------------------------------------------------------------ 脚手架

/// `work/matrix-cd/<id>/`（每次清空重建；不使用 %TEMP%）。
fn wd(id: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/matrix-cd")
        .join(id);
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn raw(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

fn read_text(path: &Path) -> String {
    encoding::decode(&raw(path)).text
}

/// 递归找临时文件残留（原子写的 tmp 是 `.<name>.<pid>.<n>.tmp`）。
fn find_tmp(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if e.file_name().to_string_lossy().ends_with(".tmp") {
                out.push(p.display().to_string());
            }
        }
    }
    out.sort();
    out
}

fn write_lock_file(lm: &LockManager, doc: &str, pid: u32) {
    std::fs::create_dir_all(lm.dir()).unwrap();
    let info = LockInfo::new(doc, pid, SystemTime::now());
    std::fs::write(lm.path_for(doc), serde_json::to_vec(&info).unwrap()).unwrap();
}

// ------------------------------------------------------------------ C-01

const CHILD_DIR_ENV: &str = "ORDITEX_MATRIX_C01_DIR";

/// C-01 改一字 → 杀进程 → 重开：内容不丢（WAL 重放）。
#[test]
fn c01_wal_crash_recovery() {
    // 子进程分支：正文已经在磁盘上，只把一次编辑 fsync 进 WAL，然后硬退出（等价于被 kill）。
    if let Some(dir) = std::env::var_os(CHILD_DIR_ENV) {
        let dir = PathBuf::from(dir);
        let wal = Wal::new(&dir);
        wal.record_base_hash("第一卷/第一章.md", orditex_store::fnv1a64("海风很咸".as_bytes())).unwrap();
        let appended = wal
            .append("第一卷/第一章.md", 12, 12, "，海风停了")
            .expect("写 WAL 失败");
        assert!(matches!(appended, WalAppend::Recorded(_)));
        std::process::exit(7);
    }

    let dir = wd("c01");
    let project = Project::create(&dir, "C-01").unwrap();
    project.save_doc("第一卷/第一章.md", "海风很咸").unwrap();
    let path = dir.join("第一卷").join("第一章.md");
    assert_eq!(read_text(&path), "海风很咸");

    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args(["--exact", "c01_wal_crash_recovery", "--nocapture", "--test-threads=1"])
        .env(CHILD_DIR_ENV, dir.to_string_lossy().to_string())
        .output()
        .expect("子进程启动失败");
    assert_eq!(out.status.code(), Some(7), "子进程应硬退出(7)：{out:?}");

    let wal = Wal::new(&dir);
    let wal_file = wal.path_for("第一卷/第一章.md");
    assert!(wal_file.exists(), "编辑应已 fsync 进 WAL：{wal_file:?}");
    assert_eq!(read_text(&path), "海风很咸", "崩溃后磁盘正文还是旧的");
    assert_eq!(wal.pending("第一卷/第一章.md").unwrap(), 1, "WAL 里应有一条未落盘的编辑");

    // 「重开」= 重放 WAL
    let rec = wal.replay_all().unwrap();
    assert_eq!(rec.len(), 1, "应有一条恢复记录：{rec:?}");
    assert_eq!((rec[0].applied, rec[0].skipped), (1, 0));
    assert_eq!(read_text(&path), "海风很咸，海风停了", "WAL 重放后内容不丢");
    assert_eq!(wal.pending("第一卷/第一章.md").unwrap(), 0);
    assert!(!wal_file.exists(), "落盘成功后 WAL 文件应被删除");

    // 干净重开一次，内容仍在
    let project = Project::open(&dir).unwrap();
    assert_eq!(project.read_doc("第一卷/第一章.md").unwrap().text, "海风很咸，海风停了");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-02

/// C-02 WAL 重放两次：结果一致（幂等）。
#[test]
fn c02_wal_replay_is_idempotent() {
    let dir = wd("c02");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    let path = dir.join("第一卷").join("第一章.md");
    std::fs::write(&path, "一二三").unwrap();

    let wal = Wal::new(&dir);
    let doc = "第一卷/第一章.md";
    wal.record_base_hash(doc, orditex_store::fnv1a64("一二三".as_bytes())).unwrap();
    assert!(matches!(wal.append(doc, 3, 3, "四").unwrap(), WalAppend::Recorded(_)));
    assert!(matches!(wal.append(doc, 0, 0, "零").unwrap(), WalAppend::Recorded(_)));

    // 纯内存重放（不落盘）连做两次
    let a = wal.replay(doc, "一二三").unwrap();
    let b = wal.replay(doc, "一二三").unwrap();
    // 「一」= 0..3，「二」= 3..6：先在第 3 字节插「四」，再在行首插「零」
    assert_eq!(a.text, "零一四二三");
    assert_eq!((a.applied, a.skipped.len()), (2, 0));
    assert_eq!(a, b, "同一份 WAL 重放两次结果必须逐字一致");
    assert_eq!(read_text(&path), "一二三", "预演不得改盘");

    // 落盘重放两次：第二次是空操作，内容不变
    let first = wal.replay_all().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!((first[0].applied, first[0].skipped), (2, 0));
    let after_first = read_text(&path);
    assert_eq!(after_first, "零一四二三");
    let second = wal.replay_all().unwrap();
    assert!(second.is_empty(), "WAL 已清，第二次重放应无事可做：{second:?}");
    assert_eq!(read_text(&path), after_first, "第二次重放不得改动内容");
    assert_eq!(wal.replay(doc, &after_first).unwrap().text, after_first);
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-03

/// C-03 WAL 尾部半条记录：跳过不崩。
#[test]
fn c03_wal_torn_tail_is_skipped() {
    use std::io::Write;

    let dir = wd("c03");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.md");
    std::fs::write(&path, "文").unwrap();

    let wal = Wal::new(&dir);
    assert!(matches!(wal.append("a.md", 0, 0, "甲").unwrap(), WalAppend::Recorded(_)));

    // 追加一条只为写了一半的记录（进程被杀）
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(wal.path_for("a.md")).unwrap();
        f.write_all(b"{\"seq\":2,\"doc\":\"a.md\",\"start\":0,\"e").unwrap();
        f.flush().unwrap();
    }
    // 再加一行垃圾 + 没有结尾换行
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(wal.path_for("a.md")).unwrap();
        f.write_all(b"\n\xff\xfe not json at all").unwrap();
        f.flush().unwrap();
    }

    // WAL-M01 新契约：撕尾/垃圾行不再静默跳过；明确 Corrupt/NeedsRecovery，停止重放，保留原始 WAL 字节。
    let torn = std::fs::read(wal.path_for("a.md")).unwrap();
    let e = wal.read("a.md").unwrap_err();
    assert_eq!(e.code, orditex_core::ErrCode::HashMismatch, "{e}");
    assert!(e.message.contains("corrupt") && e.message.contains("原始 WAL 完整保留"), "{e}");
    let e = wal.replay("a.md", "文").unwrap_err();
    assert_eq!(e.code, orditex_core::ErrCode::HashMismatch);
    assert!(wal.replay_all().is_err());
    assert_eq!(std::fs::read(wal.path_for("a.md")).unwrap(), torn, "损坏/残尾 WAL 必须原样保留供恢复，不得删除或截断");
    assert_eq!(read_text(&path), "文", "未通过校验时不写正文，旧正文保持原文件字节");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-04

/// C-04 WAL 非法字边界的处理。
///
/// 结论（2026-12-11 复查）：`append` 只拿得到偏移、拿不到基准文本，**无法在写入阶段判断字边界**，
/// 所以"写入时拒绝"做不到；真正要守的是"重放时不能静默丢"。
/// 现在的约定：
///   1. `append` 只挡 `end < start`；
///   2. `replay` 把非法记录放进 `skipped` 并说明原因；
///   3. `replay_all` 把没能重放的条数以 `dropped` 报出来，并且**保留 WAL**（下次还能再试）。
/// 只要第 3 条成立，"一次编辑无声消失"就不会发生。
#[test]
fn c04_wal_non_char_boundary_is_not_silent() {
    let dir = wd("c04");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.md");
    let base = "你好世界";
    std::fs::write(&path, base).unwrap();

    let wal = Wal::new(&dir);
    wal.record_base_hash("a.md", orditex_store::fnv1a64(base.as_bytes())).unwrap();
    // end = 1 落在「你」的字节中间
    let appended = wal.append("a.md", 0, 1, "改");
    assert!(appended.is_ok(), "append 只校验 end>=start，字边界交给重放阶段");

    let replay = wal.replay("a.md", base).unwrap();
    assert_eq!(replay.applied, 0);
    assert_eq!(replay.skipped.len(), 1, "非法记录必须进 skipped 并带原因");
    assert_eq!(replay.text, base, "拒绝后正文不变");

    // 关键：replay_all 不能装作没事
    let recovery = wal.replay_all().unwrap();
    assert!(!recovery.is_empty(), "replay_all 不能静默返回空");
    assert_eq!(recovery[0].dropped, 1, "必须报出丢了 1 条");
    assert_eq!(read_text(&path), base, "盘上正文不能被改坏");
    assert!(wal.path_for("a.md").exists(), "没重放成功就不能删 WAL");

    remove_dir_all_force(&dir);
}


// ------------------------------------------------------------------ I-01 回归

/// Binder 顺序必须活过一次重新打开（P9 拖拽排序依赖它）。
/// 早期 `rescan` 会对所有节点 `sort_by(path)`，把用户拖出来的顺序抹平。
#[test]
fn c28_manifest_order_survives_reopen() {
    let dir = wd("order-reopen");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    // 手动写一个"z 在 a 前面"的 manifest
    std::fs::write(
        dir.join(".orditex").join("project.json"),
        br#"{"version":1,"title":"t","roots":[
            {"path":"z.md","title":"Z","kind":"doc","meta":{},"children":[]},
            {"path":"a.md","title":"A","kind":"doc","meta":{},"children":[]}
        ]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("z.md"), "z").unwrap();
    std::fs::write(dir.join("a.md"), "a").unwrap();

    let p1 = Project::open(&dir).unwrap();
    assert_eq!(p1.manifest().roots[0].path, "z.md", "打开后顺序就被抹平了");

    // 再开一次也不能变
    let p2 = Project::open(&dir).unwrap();
    assert_eq!(p2.manifest().roots[0].path, "z.md", "第二次打开又变了");

    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-05

/// C-05 只读文件保存：code 5，原文件不变。
#[test]
fn c05_readonly_save_is_code_5() {
    let dir = wd("c05");
    let project = Project::create(&dir, "C-05").unwrap();
    project.save_doc("只读.md", "原文").unwrap();
    let path = dir.join("只读.md");
    let before = raw(&path);

    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&path, perms.clone()).unwrap();

    let err = project.save_doc("只读.md", "不该写进去").unwrap_err();
    assert_eq!(err.code, ErrCode::PermissionDenied, "{}", err.message);
    assert_eq!(err.exit_code(), 5, "只读必须映射到退出码 5");
    assert_eq!(raw(&path), before, "只读文件内容不能被改（也不能半截写）");
    assert!(find_tmp(&dir).is_empty(), "失败的写不得留下 tmp: {:?}", find_tmp(&dir));

    perms.set_readonly(false);
    std::fs::set_permissions(&path, perms).unwrap();
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-06

/// C-06 原子写不留 tmp：目录干净。
#[test]
fn c06_atomic_write_leaves_no_tmp() {
    let dir = wd("c06");
    let project = Project::create(&dir, "C-06").unwrap();
    for i in 0..5 {
        project.save_doc(&format!("第{i}章.md"), &format!("第 {i} 稿\r\n")).unwrap();
    }
    // 覆盖同一个文件多次
    let p = dir.join("原子.md");
    for i in 0..3 {
        write_atomic(&p, format!("内容{i}").as_bytes()).unwrap();
    }
    assert_eq!(raw(&p), "内容2".as_bytes());
    assert!(find_tmp(&dir).is_empty(), "目录里不该有 tmp 残留: {:?}", find_tmp(&dir));

    // 隐藏的中间文件（`.<name>.<pid>.<n>.tmp`）也不许留下
    let hidden: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with('.') && n != ".gitignore" && n != ".orditex")
        .collect();
    assert!(hidden.is_empty(), "不该有隐藏中间文件: {hidden:?}");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-07

/// C-07 UTF-8 BOM 往返：BOM 保留，且只有一个。
#[test]
fn c07_utf8_bom_roundtrip() {
    let dir = wd("c07");
    let project = Project::create(&dir, "C-07").unwrap();
    let path = dir.join("bom.md");
    let body = "第一行\r\n第二行\r\n";
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(body.as_bytes());
    std::fs::write(&path, &bytes).unwrap();

    let doc = project.read_doc("bom.md").unwrap();
    assert_eq!(doc.encoding, TextEncoding::Utf8Bom);
    assert!(doc.had_bom);
    assert_eq!(doc.text, body, "BOM 必须被剥离后再交给缓冲区");
    assert_eq!(doc.newline, NewlineStyle::Crlf);
    assert!(matches!(
        encoding::detect_file(&path).unwrap().action,
        encoding::EncodingAction::StripBom
    ));

    let edited = "第一行\r\n改过的第二行\r\n";
    project.save_doc("bom.md", edited).unwrap();
    let after = raw(&path);
    assert_eq!(&after[..3], &[0xEF, 0xBB, 0xBF], "保存后 BOM 必须保留");
    assert_eq!(&after[3..], edited.as_bytes(), "BOM 之后就是正文，不得叠加第二个 BOM");
    assert!(!after[3..].starts_with(&[0xEF, 0xBB, 0xBF]), "不得写入两个 BOM");

    let again = project.read_doc("bom.md").unwrap();
    assert_eq!(again.encoding, TextEncoding::Utf8Bom);
    assert!(again.had_bom);
    assert_eq!(again.text, edited);
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-08

/// C-08 UTF-16 LE / BE 往返：内容一致，编码不变。
#[test]
fn c08_utf16_le_be_roundtrip() {
    let dir = wd("c08");
    let project = Project::create(&dir, "C-08").unwrap();
    let body = "第一章\r\n海风很咸，潮水退了。\r\n";
    let edited = "第一章\r\n海风停了。\r\n";

    for enc in [TextEncoding::Utf16Le, TextEncoding::Utf16Be] {
        let rel = format!("{}.md", enc.name().replace(' ', "-"));
        let path = dir.join(&rel);
        std::fs::write(&path, encoding::encode(body, enc, true).unwrap()).unwrap();

        let doc = project.read_doc(&rel).unwrap();
        assert_eq!(doc.encoding, enc, "{} 检测错", enc.name());
        assert!(doc.had_bom);
        assert_eq!(doc.text, body, "{} 读出来内容必须一致", enc.name());
        assert_eq!(doc.newline, NewlineStyle::Crlf);
        assert!(!doc.had_errors);

        let saved = project.save_doc(&rel, edited).unwrap();
        assert_eq!(saved.encoding, enc, "{} 保存后不得偷偷换编码", enc.name());
        let after = raw(&path);
        assert_eq!(after, encoding::encode(edited, enc, true).unwrap(), "{} 字节应等于原编码重编码结果", enc.name());
        assert_eq!(encoding::decode(&after).text, edited);
        assert_eq!(encoding::detect_file(&path).unwrap().encoding, enc);
        assert_eq!(project.read_doc(&rel).unwrap().text, edited, "{} 往返后内容一致", enc.name());
    }
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-09

/// C-09 GBK 文件编辑保存：仍是 GBK。
#[test]
fn c09_gbk_edit_save_stays_gbk() {
    let dir = wd("c09");
    let project = Project::create(&dir, "C-09").unwrap();
    let path = dir.join("gbk.md");
    let original = "第一章\r\n海风很咸。\r\n";
    std::fs::write(&path, encoding::encode(original, TextEncoding::Gbk, false).unwrap()).unwrap();

    let doc = project.read_doc("gbk.md").unwrap();
    assert_eq!(doc.encoding, TextEncoding::Gbk);
    assert_eq!(doc.text, original);

    let edited = "第一章\r\n海风停了。\r\n";
    project.save_doc("gbk.md", edited).unwrap();
    let after = raw(&path);
    assert_eq!(after, encoding::encode(edited, TextEncoding::Gbk, false).unwrap(), "必须按 GBK 写回");
    assert!(std::str::from_utf8(&after).is_err(), "GBK 文件保存后不能变成 UTF-8");
    assert_eq!(encoding::detect_file(&path).unwrap().encoding, TextEncoding::Gbk);
    assert_eq!(project.read_doc("gbk.md").unwrap().text, edited);
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-10

/// C-10 GBK 文件含 emoji：不 panic（GBK 表示不了就必须明确报错，且不写半截）。
#[test]
fn c10_gbk_with_emoji_does_not_panic() {
    let dir = wd("c10");
    let project = Project::create(&dir, "C-10").unwrap();
    let path = dir.join("gbk.md");
    std::fs::write(&path, encoding::encode("中文\r\n", TextEncoding::Gbk, false).unwrap()).unwrap();
    let before = raw(&path);

    let doc = project.read_doc("gbk.md").unwrap();
    assert_eq!(doc.encoding, TextEncoding::Gbk);
    assert_eq!(doc.text, "中文\r\n");

    // 编辑区插入 emoji 后保存：GBK 无法表示 → 必须返回错误，不能 panic、不能写坏文件
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        project.save_doc("gbk.md", "中文😀\r\n")
    }));
    let outcome = result.expect("save_doc 遇到 GBK 表示不了的字符时不得 panic");
    let err = outcome.expect_err("GBK 表示不了 emoji，保存必须明确报错");
    assert!(
        err.message.contains("GBK") || err.message.contains("UTF-8"),
        "错误信息应说明编码问题，实际：{}",
        err.message
    );
    assert_eq!(raw(&path), before, "报错时不得改动原文件");
    assert_eq!(project.read_doc("gbk.md").unwrap().text, "中文\r\n");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-11

/// C-11 CRLF 文件保存：不混入 LF。
#[test]
fn c11_crlf_save_has_no_lone_lf() {
    let dir = wd("c11");
    let project = Project::create(&dir, "C-11").unwrap();
    let path = dir.join("crlf.md");
    std::fs::write(&path, b"a\r\nb\r\nc\r\n").unwrap();

    let doc = project.read_doc("crlf.md").unwrap();
    assert_eq!(doc.newline, NewlineStyle::Crlf);
    assert_eq!(newline::detect(&doc.text).lf, 0);

    // 编辑区一律用 \n，保存时必须转成文件本来的 CRLF
    project.save_doc("crlf.md", "a\nb\nc\nd\n").unwrap();
    let text = read_text(&path);
    assert_eq!(text, "a\r\nb\r\nc\r\nd\r\n");
    let report = newline::detect(&text);
    assert_eq!((report.crlf, report.lf, report.lone_cr), (4, 0, 0), "{text:?}");

    let bytes = raw(&path);
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            assert!(i > 0 && bytes[i - 1] == b'\r', "第 {i} 字节的 \\n 前面不是 \\r（混入 LF）");
        }
    }
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-12

/// C-12 只有 `\r` 的老 Mac 文件：不崩。
#[test]
fn c12_lone_cr_mac_file_survives() {
    let dir = wd("c12");
    let project = Project::create(&dir, "C-12").unwrap();
    let path = dir.join("mac.md");
    std::fs::write(&path, b"a\rb\rc\r").unwrap();

    // 读：不崩，内容原样交给缓冲区
    let doc = project.read_doc("mac.md").unwrap();
    assert_eq!(doc.text, "a\rb\rc\r");
    let report = newline::detect(&doc.text);
    assert_eq!((report.crlf, report.lf, report.lone_cr), (0, 0, 3));

    // 存：不崩，裸 CR 必须被规整成文件的换行风格（不能原样写回半换行文件）
    project.save_doc("mac.md", "a\rb\rc\r").unwrap();
    let text = read_text(&path);
    let report = newline::detect(&text);
    assert_eq!(report.lone_cr, 0, "保存后不该再有裸 CR：{text:?}");
    assert_eq!(report.crlf, 3, "{text:?}");
    assert_eq!(text.lines().count(), 3);
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-13

/// C-13 快照 3 份 → 恢复第 2 份：恢复前自动多拍一份。
#[test]
fn c13_restore_second_of_three_adds_safety_snapshot() {
    let dir = wd("c13");
    let project = Project::create(&dir, "C-13").unwrap();
    let doc = "第一卷/第一章.md";
    project.save_doc(doc, "第一版\r\n").unwrap();
    let path = dir.join("第一卷").join("第一章.md");

    let store = SnapshotStore::new(&dir);
    let t0 = clock::from_unix_secs(1_800_000_000);
    let s1 = store.create_at(doc, "第一版\r\n", None, t0).unwrap();
    let s2 = store.create_at(doc, "第二版\r\n", None, t0 + Duration::from_secs(60)).unwrap();
    let s3 = store.create_at(doc, "第三版\r\n", None, t0 + Duration::from_secs(120)).unwrap();
    let ids: Vec<String> = store.list(doc).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, vec![s1.id.clone(), s2.id.clone(), s3.id.clone()], "三份快照按 id 升序");

    // 磁盘上是「第三版」
    project.save_doc(doc, "第三版\r\n").unwrap();

    let before = store.list(doc).unwrap().len();
    let out = store.restore(doc, &s2.id).unwrap();
    assert_eq!(out.restored.id, s2.id);
    assert_eq!(out.text, "第二版\r\n");
    assert_eq!(read_text(&path), "第二版\r\n", "恢复必须写回磁盘");
    assert_eq!(out.encoding, TextEncoding::Utf8);
    assert_eq!(out.newline, NewlineStyle::Crlf);

    // 恢复前自动拍的是「当前（第三版）」
    assert_eq!(out.safety.label.as_deref(), Some(RESTORE_LABEL), "恢复前必须自动多拍一份");
    assert_eq!(store.read_body(&out.safety).unwrap(), "第三版\r\n");
    let after = store.list(doc).unwrap();
    assert_eq!(after.len(), before + 1, "快照数应 +1：{after:?}");
    assert!(after.iter().any(|m| m.id == s1.id), "第 1 份不该被动");
    assert!(after.iter().any(|m| m.id == s3.id), "第 3 份不该被动");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-14

/// C-14 手动快照永不清理：prune 后仍在。
#[test]
fn c14_manual_snapshot_never_pruned() {
    let dir = wd("c14");
    Project::create(&dir, "C-14").unwrap();
    let store = SnapshotStore::new(&dir);
    let doc = "第一卷/第一章.md";
    let now = clock::from_unix_secs(1_800_000_000);

    // 手动快照放在 100 天前（远早于保留窗口），照样不能清
    let manual = store
        .create_at(doc, "手动留档\r\n", Some("投稿前"), clock::add_days(now, -100))
        .unwrap();
    let old_auto = store.create_at(doc, "自动旧档\r\n", None, clock::add_days(now, -100)).unwrap();
    let recent = store.create_at(doc, "今天\r\n", None, now).unwrap();

    let report = store.prune(doc, now).unwrap();
    let left: Vec<String> = store.list(doc).unwrap().into_iter().map(|m| m.id).collect();
    assert!(left.contains(&manual.id), "手动快照必须保留：{left:?}");
    assert!(left.contains(&recent.id), "30 天内的自动快照必须保留：{left:?}");
    assert!(!left.contains(&old_auto.id), "100 天前的自动快照应被清理：{left:?}");
    assert!(report.removed.contains(&old_auto.id), "{report:?}");
    assert!(report.manual_kept >= 1, "{report:?}");
    assert_eq!(store.read_body(&manual).unwrap(), "手动留档\r\n", "手动快照内容仍可读");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-15

/// C-15 30 天前的自动快照：被清理。
#[test]
fn c15_auto_snapshot_older_than_30_days_pruned() {
    let dir = wd("c15");
    Project::create(&dir, "C-15").unwrap();
    let store = SnapshotStore::new(&dir);
    let doc = "第一卷/第一章.md";
    let now = clock::from_unix_secs(1_800_000_000);

    let old = store.create_at(doc, "31 天前\r\n", None, clock::add_days(now, -31)).unwrap();
    let edge = store.create_at(doc, "30 天前\r\n", None, clock::add_days(now, -30)).unwrap();
    let fresh = store.create_at(doc, "昨天\r\n", None, clock::add_days(now, -1)).unwrap();

    let report = store.prune(doc, now).unwrap();
    let left: Vec<String> = store.list(doc).unwrap().into_iter().map(|m| m.id).collect();
    assert!(!left.contains(&old.id), "31 天前的自动快照应被清理：{left:?}");
    assert!(report.removed.contains(&old.id), "{report:?}");
    assert!(left.contains(&fresh.id), "保留窗口内的快照不能清：{left:?}");
    if left.contains(&edge.id) {
        assert!(report.kept >= 1);
    }
    assert!(!store.body_path(doc, &old.id).exists(), "正文文件也要一起删");
    assert_eq!(store.read_body(&fresh).unwrap(), "昨天\r\n");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-16

/// C-16 锁：Drop 后可重取。
#[test]
fn c16_lock_reacquired_after_drop() {
    let dir = wd("c16");
    let lm = LockManager::new(&dir);
    let doc = "第一卷/第一章.md";

    let lock: DocLock = lm.try_lock(doc).unwrap();
    assert_eq!(lock.info().pid, std::process::id());
    assert!(lm.is_held(doc).unwrap());
    assert_eq!(lm.read(doc).unwrap().unwrap().doc, doc);

    drop(lock);
    assert!(!lm.is_held(doc).unwrap(), "Drop 必须还锁");
    assert!(!lm.path_for(doc).exists(), "Drop 必须删掉锁文件");

    let again = lm.try_lock(doc).unwrap();
    again.release().unwrap();
    assert!(!lm.is_held(doc).unwrap());

    // release 之后、Drop 之后都能重取，且不残留
    let third = lm.try_lock(doc).unwrap();
    assert_eq!(third.info().pid, std::process::id());
    drop(third);
    let fourth = lm.try_lock(doc).unwrap();
    fourth.release().unwrap();
    assert!(!lm.is_held(doc).unwrap());
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-17

/// C-17 锁：死 pid 可抢。
#[test]
fn c17_lock_from_dead_pid_can_be_stolen() {
    let dir = wd("c17");
    let lm = LockManager::new(&dir);
    let doc = "第一卷/第一章.md";

    // 对照组：当前进程是活的
    assert!(orditex_store::pid_alive(std::process::id()));
    let dead = 0xFFFF_FF00u32;
    assert!(!orditex_store::pid_alive(dead), "测试用的 pid 必须是死的");

    write_lock_file(&lm, doc, dead);
    assert!(lm.is_held(doc).unwrap(), "锁文件在就算被持有");
    assert!(lm.read(doc).unwrap().unwrap().pid == dead);

    // ts 是刚刚（没过期），但 pid 死了 → 仍算陈旧，可抢
    assert!(
        lm.steal_if_stale(doc, Duration::from_secs(3600)).unwrap(),
        "死进程留下的锁必须能抢（否则崩溃残留永远挡路）"
    );
    let info = lm.read(doc).unwrap().unwrap();
    assert_eq!(info.pid, std::process::id(), "抢占后锁归我");

    // 抢到之后能走正常流程还锁、重取
    lm.release(doc).unwrap();
    assert!(!lm.is_held(doc).unwrap());
    let lock = lm.try_lock(doc).unwrap();
    lock.release().unwrap();
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-18

/// C-18 锁：活 pid 抢不到（code 4）。
#[test]
fn c18_live_pid_lock_is_code_4() {
    let dir = wd("c18");
    let lm = LockManager::new(&dir);
    let doc = "第一卷/第一章.md";

    // 活着的 pid（当前进程）持有锁
    write_lock_file(&lm, doc, std::process::id());

    let err = lm.try_lock(doc).unwrap_err();
    assert_eq!(err.code, ErrCode::Locked, "{}", err.message);
    assert_eq!(err.exit_code(), 4, "冲突必须映射到退出码 4");
    assert!(err.message.contains(&std::process::id().to_string()), "报错应带上持锁 pid：{}", err.message);

    assert!(
        !lm.steal_if_stale(doc, Duration::from_secs(3600)).unwrap(),
        "活 pid 的锁不能抢"
    );
    assert_eq!(lm.read(doc).unwrap().unwrap().pid, std::process::id(), "抢失败不得改写锁文件");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-19

/// C-19 两个进程同时写同一文件：一个拿锁一个 4（**S**：需要两个真实进程）。
#[test]
#[ignore = "C-19 标记 S：需要两个真实 orditex 进程并发写同一文件（真 GUI/CLI 进程），测试框架内无法构造"]
fn c19_two_processes_same_file() {}

// ------------------------------------------------------------------ C-20

/// C-20 OneDrive 冲突 `xxx (1).md`：汇总提示，不当普通文件。
#[test]
fn c20_onedrive_paren_copy_summary() {
    let dir = wd("c20");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "正文").unwrap();
    std::fs::write(dir.join("第一卷/第一章 (1).md"), "副本一").unwrap();
    std::fs::write(dir.join("第一卷/第一章 (2).md"), "副本二").unwrap();

    let project = Project::create(&dir, "C-20").unwrap();
    assert_eq!(
        project.docs(),
        vec!["第一卷/第一章.md".to_string()],
        "冲突副本不得登记成普通文档"
    );
    assert_eq!(project.report().conflict_count(), 2, "两个副本都要汇总");
    let summary = project.report().conflict_summary().expect("必须有汇总提示");
    assert!(summary.contains("冲突副本"), "{summary}");
    assert!(summary.contains("第一章 (1).md"), "{summary}");
    assert!(summary.contains("第一章 (2).md"), "{summary}");
    assert!(project.report().summary().contains("冲突副本"), "{}", project.report().summary());
    assert_eq!(
        onedrive::original_path("第一卷/第一章 (1).md").as_deref(),
        Some("第一卷/第一章.md")
    );
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-21

/// C-21 `xxx-副本.md`：同上。
#[test]
fn c21_onedrive_dash_copy_summary() {
    let dir = wd("c21");
    std::fs::create_dir_all(dir.join("第二卷")).unwrap();
    std::fs::write(dir.join("第二卷/第二章.md"), "正文").unwrap();
    std::fs::write(dir.join("第二卷/第二章-副本.md"), "副本一").unwrap();
    std::fs::write(dir.join("第二卷/第二章 - 副本.md"), "副本二").unwrap();

    let project = Project::create(&dir, "C-21").unwrap();
    assert_eq!(project.docs(), vec!["第二卷/第二章.md".to_string()]);
    assert_eq!(project.report().conflict_count(), 2);
    let summary = project.report().conflict_summary().expect("必须有汇总提示");
    assert!(summary.contains("第二章-副本.md"), "{summary}");
    assert!(summary.contains("第二章 - 副本.md"), "{summary}");
    assert!(onedrive::is_conflict("第二卷/第二章-副本.md"));
    assert!(!onedrive::is_conflict("第二卷/第二章.md"));
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-22

/// C-22 工程目录被外部删文件：manifest 保留 + 缺失标记。
#[test]
fn c22_external_delete_keeps_manifest_node() {
    let dir = wd("c22");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "一").unwrap();
    std::fs::write(dir.join("第一卷/第二章.md"), "二").unwrap();
    Project::create(&dir, "C-22").unwrap();

    std::fs::remove_file(dir.join("第一卷/第一章.md")).unwrap();
    let mut project = Project::open(&dir).unwrap();
    assert_eq!(project.report().missing, vec!["第一卷/第一章.md".to_string()]);
    assert!(project.node("第一卷/第一章.md").is_some(), "缺失节点必须留在大纲里");
    assert!(project.docs().contains(&"第一卷/第一章.md".to_string()), "docs() 也要还在");
    assert!(project.report().summary().contains("缺失"), "{}", project.report().summary());

    // 一旦落盘，manifest 里仍保留该节点（不静默删除）
    project.save().unwrap();
    let json = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    assert!(json.contains("第一章.md"), "manifest 不该丢弃缺失节点：{json}");
    let reopened = Project::open(&dir).unwrap();
    assert!(reopened.node("第一卷/第一章.md").is_some());
    assert!(reopened.report().missing.contains(&"第一卷/第一章.md".to_string()));
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-23

/// C-23 工程目录新增文件：补登记。
#[test]
fn c23_external_new_file_is_registered() {
    let dir = wd("c23");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一卷/第一章.md"), "一").unwrap();
    let mut project = Project::create(&dir, "C-23").unwrap();
    // 新建工程时首次登记的那一篇本身也算新增（added 里同时会有目录节点）
    assert!(
        project.report().added.contains(&"第一卷/第一章.md".to_string()),
        "{:?}",
        project.report().added
    );

    std::fs::write(dir.join("第一卷/第二章.md"), "二").unwrap();
    std::fs::create_dir_all(dir.join("第二卷")).unwrap();
    std::fs::write(dir.join("第二卷/第三章.md"), "三").unwrap();

    project.rescan().unwrap();
    // added 里既有正文也有新建的目录节点；正文部分必须补齐
    let mut added: Vec<String> = project
        .report()
        .added
        .iter()
        .filter(|p| p.ends_with(".md"))
        .cloned()
        .collect();
    added.sort();
    assert_eq!(
        added,
        vec!["第一卷/第二章.md".to_string(), "第二卷/第三章.md".to_string()],
        "磁盘新增必须补登记：{:?}",
        project.report().added
    );
    assert!(
        project.report().added.contains(&"第二卷".to_string()),
        "新建目录也要补登记：{:?}",
        project.report().added
    );
    assert!(project.node("第二卷/第三章.md").is_some());
    assert_eq!(project.docs().len(), 3);

    assert!(project.save_if_dirty().unwrap(), "补登记后应落盘");
    let json = std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap();
    assert!(json.contains("第三章.md"), "{json}");
    let again = Project::open(&dir).unwrap();
    assert!(again.report().added.is_empty(), "第二次打开不该重复报新增");
    assert_eq!(again.docs().len(), 3);
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-24

/// C-24 `project.json` 语法错误：明确报错，不静默重建。
#[test]
fn c24_broken_manifest_reports_error() {
    let dir = wd("c24");
    std::fs::write(dir.join("a.md"), "正文").unwrap();
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    let manifest = dir.join(".orditex").join("project.json");
    let broken = "{ \"title\": \"坏掉的\", \"roots\": [";
    std::fs::write(&manifest, broken).unwrap();

    let err = Project::open(&dir).unwrap_err();
    assert!(
        err.message.contains("project.json") || err.message.contains("解析失败"),
        "报错必须指明是 project.json：{}",
        err.message
    );
    assert_eq!(err.code, ErrCode::General, "{}", err.message);
    assert_eq!(
        std::fs::read_to_string(&manifest).unwrap(),
        broken,
        "不能静默重建 / 覆盖坏掉的 project.json"
    );
    assert!(manifest.exists());
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ C-25 … C-27（S）

/// C-25 超长路径（>260 字符）：不崩（Windows 长路径，**S**）。
#[test]
#[ignore = "C-25 标记 S：需要开 Windows 长路径策略 + \\\\?\\ 前缀的真实环境，不能只靠测试进程假定"]
fn c25_long_path() {}

/// C-26 网络盘 / 慢盘：不卡死 UI（**S**）。
#[test]
#[ignore = "C-26 标记 S：需要网络盘 / 限速盘环境，测试内无法构造真实 IO 延迟"]
fn c26_slow_disk() {}

/// C-27 文件被别的程序占用：明确报错（**S**）。
#[test]
#[ignore = "C-27 标记 S：需要在测试进程外以独占方式持有文件句柄（另一个进程 / 外部程序）"]
fn c27_file_in_use() {}

// ------------------------------------------------------------------ DS-02

/// DS-02：正文已经落盘、WAL 却没删掉（保存时 cleanup 失败）——重放不许再来一遍。
///
/// 复现 `ds-08` 的真实状态：磁盘 `XHEAD`，WAL 里还留着「在 0 处插 X」那条记录。
/// 修法是保存成功时先写 `.applied` 水印（内容 hash + seq），重放前比对磁盘文本的 hash。
#[test]
fn ds02_wal_already_applied_on_disk_is_not_replayed_again() {
    let dir = wd("ds02-applied");
    let path = dir.join("d.md");
    std::fs::write(&path, "HEAD").unwrap();

    let wal = Wal::new(&dir);
    assert!(matches!(wal.append("d.md", 0, 0, "X").unwrap(), WalAppend::Recorded(_)));

    // 正常情况：重放一次 → XHEAD
    let rep = wal.replay("d.md", "HEAD").unwrap();
    assert_eq!(rep.text, "XHEAD");
    assert_eq!((rep.applied, rep.already_applied), (1, 0));

    // 模拟「正文写成功了，但删 WAL 失败」：正文已是 XHEAD，水印记下 hash 与 seq
    std::fs::write(&path, "XHEAD").unwrap();
    let seq = wal.last_seq("d.md");
    assert_eq!(seq, 1);
    wal.mark_applied("d.md", orditex_store::fnv1a64(b"XHEAD"), seq).unwrap();

    let again = wal.replay("d.md", &read_text(&path)).unwrap();
    assert_eq!(again.text, "XHEAD", "已经落盘的编辑不能再放一遍（ds-08 的 XXHEAD）");
    assert_eq!(again.applied, 0, "一条都不该再应用");
    assert_eq!(again.already_applied, 1, "要认出来这一条已经落盘");

    // 水印只在 hash 对得上时作数：正文被外部改过就当没写过，宁可再放一遍也别假装已应用
    let changed = wal.replay("d.md", "XHEADD").unwrap();
    assert_eq!(changed.applied, 1, "hash 不符时水印不能乱认");

    // cleanup 连水印一起清，别把旧 seq 留给下一份 WAL
    wal.cleanup("d.md").unwrap();
    assert!(!wal.applied_path("d.md").exists(), "cleanup 必须把水印一起删掉");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ DS-07

/// DS-07：锁按**文件**算，不按路径字符串算。
///
/// 经目录联接（junction）写同一份文档必须被同一把锁拦住；以前 `link/a.md` 与 `sub/a.md`
/// 会算成两把锁，单写者互斥形同虚设（实测 `exit=0` 写进去）。
///
/// junction 不需要管理员权限（符号链接才需要），所以这条能在本机跑。
#[test]
fn ds07_junction_alias_shares_the_same_lock() {
    // 用 %TEMP% 下的绝对目录：mklink 不吃带 `..` 的路径，而 `wd()` 是从 CARGO_MANIFEST_DIR 拼出来的
    let dir = std::env::temp_dir().join(format!("orditex-ds07-{}", std::process::id()));
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("a.md"), "x").unwrap();
    let link = dir.join("link");
    // 用 PowerShell 建联接：`cmd /C mklink` 从 Rust 传参时会被 cmd 的引号规则搅乱（报文件名语法错），
    // 而 `New-Item -ItemType Junction` 走的是同一套 API、参数最简单
    let script = format!("New-Item -ItemType Junction -Path '{}' -Target '{}' | Out-Null", link.display(), sub.display());
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .expect("跑不了 powershell");
    if !out.status.success() {
        eprintln!("跳过：本机不能建 junction：{}", String::from_utf8_lossy(&out.stderr));
        return;
    }

    let lm = LockManager::new(&dir);
    assert_eq!(
        lm.path_for("sub/a.md"),
        lm.path_for("link/a.md"),
        "两条路径必须落到同一个锁文件（DS-07）"
    );
    let held = lm.try_lock("sub/a.md").expect("先拿真实路径的锁");
    let err = lm.try_lock("link/a.md").expect_err("别名路径必须被同一把锁拦住");
    assert_eq!(err.code, ErrCode::Locked, "应当是 Locked(4)：{err:?}");
    drop(held);

    // 先拆联接再删目录，别顺着联接删到别处
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &format!("Remove-Item -Force '{}'", link.display())])
        .output();
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ ST-09

/// ST-09：`snapshot.list` 只列**本文档**的快照。
///
/// `doc_slug` 会把 `第一章 上.md` 和 `第一章_上.md` 折成同一个目录；`restore` 已经校验归属，
/// 但 `list` 一直只按目录读 → 甲的快照清单里混着乙的（用户拿乙的 id 恢复，正文被写坏）。
#[test]
fn st09_snapshot_list_does_not_mix_sibling_docs() {
    let dir = wd("st09-list");
    std::fs::write(dir.join("第一章 上.md"), "甲的内容\n").unwrap();
    std::fs::write(dir.join("第一章_上.md"), "乙的内容\n").unwrap();

    let store = SnapshotStore::new(&dir);
    let a = store.create("第一章 上.md", "甲的内容\n", Some("甲")).unwrap();
    let b = store.create("第一章_上.md", "乙的内容\n", Some("乙")).unwrap();
    assert_eq!(a.doc, "第一章 上.md");
    assert_eq!(b.doc, "第一章_上.md");

    let list_a = store.list("第一章 上.md").unwrap();
    assert!(
        list_a.iter().all(|m| m.doc == "第一章 上.md"),
        "甲的清单里混进了别人的快照：{:?}",
        list_a.iter().map(|m| (&m.id, &m.doc)).collect::<Vec<_>>()
    );
    assert!(
        list_a.iter().any(|m| m.id == a.id),
        "自己的快照反而没列出来"
    );
    // 乙的清单同理
    let list_b = store.list("第一章_上.md").unwrap();
    assert!(list_b.iter().all(|m| m.doc == "第一章_上.md"), "乙的清单混进了别人的");
    assert!(list_b.iter().any(|m| m.id == b.id));
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ ST-16

/// ST-16：两个人同时接管一把「持有者已死」的锁，只能有一个成功。
///
/// 以前是「读旧锁 → `write_atomic` 覆盖」：A 写 A 的、B 写 B 的，随后各自 `remove_file` + `create_new`
/// 能互相删掉对方的锁，最后两边都以为自己持锁（双写者）。现在接管前先原子 `rename` 挪走旧锁，
/// 同一时刻只有一个能成功。
#[test]
fn st16_only_one_takeover_wins() {
    use std::sync::{Arc, Barrier};
    for round in 0..10 {
        let dir = wd(&format!("st16-{round}"));
        let lm = LockManager::new(&dir);
        std::fs::create_dir_all(lm.dir()).unwrap();
        // 造一把「持有者已死」的锁：pid 用一个不可能存在的号
        let stale = LockInfo::new("a.md", 999_999, clock::now());
        std::fs::write(lm.path_for("a.md"), serde_json::to_vec(&stale).unwrap()).unwrap();

        let barrier = Arc::new(Barrier::new(8));
        let mut hs = Vec::new();
        for _ in 0..8 {
            let lm = lm.clone();
            let b = barrier.clone();
            hs.push(std::thread::spawn(move || {
                b.wait();
                // stale_after 要给一个**正常**值：传 0 的话「抢到手的锁」本身也算过期，
                // 后面的人还能再抢一次（那是测试的错，不是实现的错）。
                lm.steal_if_stale("a.md", Duration::from_secs(3600)).unwrap_or(false)
            }));
        }
        let mut wins = 0usize;
        for h in hs {
            if h.join().unwrap_or(false) {
                wins += 1;
            }
        }
        assert_eq!(wins, 1, "第 {round} 轮有 {wins} 个线程都认为自己接管成功（双写者）");
        remove_dir_all_force(&dir);
    }
}

// ------------------------------------------------------------------ ST-10

/// ST-10：`doc_slug` 撞名（`a/b.md` 与 `a-b.md`）时，第二篇文档以前**永远拿不到写通道**。
///
/// `open_channel` 发现 WAL 文件里是别人的记录就报 `Conflict`，调用方 `let _ =` 吞掉 →
/// 那篇文档零 WAL、零提示，崩溃必丢。现在退到带哈希的备用文件，两篇各自有自己的 WAL。
#[test]
fn st10_slug_collision_does_not_kill_the_second_docs_wal() {
    let dir = wd("st10-wal");
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::write(dir.join("a-b.md"), "ONE\n").unwrap();
    std::fs::write(dir.join("a").join("b.md"), "TWO\n").unwrap();

    let wal = Wal::new(&dir);
    // 两篇的 slug 都是 a-b：先让「a-b.md」占住 <slug>.wal
    assert!(matches!(wal.append("a-b.md", 0, 0, "X").unwrap(), WalAppend::Recorded(_)));
    // 第二篇以前会拿到 Conflict（等于没有 WAL）
    let second = wal.append("a/b.md", 0, 0, "Y");
    assert!(second.is_ok(), "slug 撞名不该让第二篇文档失去 WAL：{second:?}");

    assert_eq!(wal.read("a-b.md").unwrap().len(), 1, "第一篇的记录要还在");
    assert_eq!(wal.read("a/b.md").unwrap().len(), 1, "第二篇也要有自己的记录");
    let rep = wal.replay("a/b.md", "TWO\n").unwrap();
    assert_eq!(rep.text, "YTWO\n", "第二篇的编辑要能重放出来");
    let rep1 = wal.replay("a-b.md", "ONE\n").unwrap();
    assert_eq!(rep1.text, "XONE\n", "第一篇的重放不能被串台");
    remove_dir_all_force(&dir);
}

// ------------------------------------------------------------------ ST-25

/// ST-25：快照 id 只允许「数字 + 连字符」，不能从 CLI 参数拼到快照目录外面去。
///
/// 以前 `meta_path` 直接 `format!("{id}.json")`：`snapshot.restore 甲 ../../../secret`
/// 会去读工程根下的文件（够得着就返回别人的内容）。
#[test]
fn st25_snapshot_id_cannot_escape_the_directory() {
    let root = wd("st25-traversal");
    let store = SnapshotStore::new(&root);
    std::fs::create_dir_all(store.dir_for("d.md")).unwrap();
    // 在快照目录**外面**放一份合法的元数据：能沿 `..` 走过去就会被读出来
    let secret = serde_json::json!({
        "id": "secret",
        "doc": "d.md",
        "ts": "2026-12-14T00:00:00Z",
        "bytes": 0u64,
        "hash": 0u64
    });
    std::fs::write(root.join("secret.json"), serde_json::to_vec(&secret).unwrap()).unwrap();

    let out = store.read_meta("d.md", "../../../secret");
    assert!(out.is_err(), "带 `..` 的 id 必须被拒，实际读到了：{out:?}");
    let code = out.unwrap_err().code;
    assert_eq!(code, orditex_core::ErrCode::OutOfRange, "应当是 2 out_of_range");

    // 手改过的 JSON 里塞一个带 `..` 的 id，读正文时也要拒
    let evil = orditex_core::layout::SnapshotMeta {
        id: "../../../secret".into(),
        doc: "d.md".into(),
        ts: "2026-12-14T00:00:00Z".into(),
        label: None,
        bytes: 0,
        hash: 0,
    };
    assert!(store.read_body(&evil).is_err(), "正文路径同样要校验 id");

    // 合法 id 照常能读
    let meta = store.create("d.md", "内容\n", Some("ok")).unwrap();
    assert!(store.read_meta("d.md", &meta.id).is_ok(), "正常 id 不该被误伤");
    remove_dir_all_force(&root);
}
