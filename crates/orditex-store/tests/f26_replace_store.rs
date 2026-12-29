//! F-26 存储层验收：preview_replace / apply_replace / rollback_replace。
//! 全部真写临时工程、真走磁盘字节断言（编码 / BOM / 行尾 / manifest / 快照 / 回滚）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_store::encoding::{self, TextEncoding};
use orditex_store::replace::{
    apply_replace, preview_replace, rollback_replace, FileSelection, ReplaceQuery, REPLACE_LABEL,
    ROLLBACK_LABEL,
};
use orditex_store::{write_atomic, Project, SnapshotStore};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("orditex-f26-store-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_bytes(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&p, bytes).unwrap();
}

fn read_bytes(dir: &Path, rel: &str) -> Vec<u8> {
    std::fs::read(dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))).unwrap()
}

fn sel(rel: &str, hits: &[usize]) -> FileSelection {
    FileSelection { rel: rel.to_string(), hits: hits.to_vec(), expected_hash: None }
}

fn manifest_bytes(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(".orditex").join("project.json")).unwrap()
}

// ============================================================ 匹配语义

#[test]
fn literal_hits_are_grouped_per_file_with_context_and_delta() {
    let dir = tmpdir("preview");
    write_bytes(&dir, "第一卷/第一章.md", "老周推开门。\r\n老周说：老周来了。\r\n最后一行没有名字。\r\n".as_bytes());
    write_bytes(&dir, "第二章.md", "# 第二章\n\n只有老周一个人。\n".as_bytes());
    write_bytes(&dir, "空的.md", "没有命中。\n".as_bytes());
    Project::create(&dir, "预览").unwrap();
    let before = manifest_bytes(&dir);

    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.file_count, 2, "两个文件有命中，空文件不列入");
    assert_eq!(p.total_hits, 4);
    assert_eq!(p.scanned_files, 3);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let rels: Vec<&str> = p.files.iter().map(|f| f.rel.as_str()).collect();
    assert_eq!(rels, vec!["第一卷/第一章.md", "第二章.md"]);
    let f1 = &p.files[0];
    assert_eq!(f1.title, "第一章");
    assert_eq!(f1.hits.len(), 3);
    assert_eq!(f1.encoding, "UTF-8");
    assert_eq!(f1.newline, "CRLF");
    let h = &f1.hits[0];
    assert_eq!(h.index, 0);
    assert_eq!((h.line, h.col), (1, 1));
    assert_eq!((h.before.as_str(), h.matched.as_str(), h.after.as_str()), ("", "老周", "推开门。"));
    assert_eq!(h.delta_bytes, "林晚".len() as i64 - "老周".len() as i64);
    let h2 = &f1.hits[1];
    assert_eq!((h2.line, h2.col), (2, 1));
    assert_eq!((h2.before.as_str(), h2.matched.as_str(), h2.after.as_str()), ("", "老周", "说：老周来了。"));
    let h3 = &f1.hits[2];
    assert_eq!((h3.line, h3.col), (2, 5));
    assert_eq!((h3.before.as_str(), h3.matched.as_str(), h3.after.as_str()), ("老周说：", "老周", "来了。"));
    assert_eq!(h.byte, 0);
    assert_eq!(h.len, "老周".len());
    assert_eq!(h3.byte, "老周推开门。\r\n老周说：".len());
    let f2 = &p.files[1];
    assert_eq!(f2.newline, "LF");
    assert_eq!(f2.hits.len(), 1);
    assert_eq!((f2.hits[0].line, f2.hits[0].col), (3, 3));
    assert_eq!(manifest_bytes(&dir), before);
    assert!(!dir.join(".orditex").join("snapshots").exists(), "预览不应拍快照");
    assert_eq!(read_bytes(&dir, "第一卷/第一章.md"), "老周推开门。\r\n老周说：老周来了。\r\n最后一行没有名字。\r\n".as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn long_lines_are_truncated_in_display_only() {
    let dir = tmpdir("truncate");
    let before: String = "甲".repeat(40);
    let after: String = "乙".repeat(40);
    let matched: String = "老周".repeat(30);
    let body = format!("{before}{matched}{after}终\n");
    write_bytes(&dir, "长行.md", body.as_bytes());
    Project::create(&dir, "截断").unwrap();
    let p = preview_replace(&dir, &ReplaceQuery::literal(&matched, "x")).unwrap();
    assert_eq!(p.total_hits, 1);
    let h = &p.files[0].hits[0];
    assert!(h.truncated);
    assert!(h.before.starts_with('…') && h.before.chars().count() <= orditex_store::CONTEXT_SIDE_CHARS + 1);
    assert!(h.matched.ends_with('…') && h.matched.chars().count() <= orditex_store::MATCH_PREVIEW_CHARS + 1);
    assert!(h.after.ends_with('…') && h.after.chars().count() <= orditex_store::CONTEXT_SIDE_CHARS + 1);
    assert_eq!(h.len, matched.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn literal_mode_keeps_dollar_and_backslash_literal() {
    let dir = tmpdir("literal-dollar");
    write_bytes(&dir, "a.md", "价格是 $1 元，路径 C:\\tmp，名字 老周。\r\n".as_bytes());
    Project::create(&dir, "字面量").unwrap();
    let q = ReplaceQuery::literal("老周", "$1$$${name}\\n");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1);
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 1);
    assert_eq!(
        read_bytes(&dir, "a.md"),
        "价格是 $1 元，路径 C:\\tmp，名字 $1$$${name}\\n。\r\n".as_bytes()
    );
    let q2 = ReplaceQuery::literal("$1 元", "$2");
    let rep2 = apply_replace(&dir, &q2, &preview_replace(&dir, &q2).unwrap().select_all()).unwrap();
    assert_eq!(rep2.total_replaced, 1);
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), "价格是 $2，路径 C:\\tmp，名字 $1$$${name}\\n。\r\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regex_captures_expand_and_zero_length_matches_are_skipped() {
    let dir = tmpdir("regex");
    write_bytes(&dir, "卷/甲.md", "张老三写信给李四：张三，你好。\r\n".as_bytes());
    Project::create(&dir, "正则").unwrap();
    let q = ReplaceQuery::regex("(?P<sur>[张李])三", "${sur}先生");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1, "张老三 / 李四 都不该被 [张李]三 命中");
    assert_eq!(p.files[0].hits[0].matched, "张三");
    assert_eq!(p.files[0].hits[0].delta_bytes, "张先生".len() as i64 - "张三".len() as i64);
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 1);
    assert_eq!(String::from_utf8(read_bytes(&dir, "卷/甲.md")).unwrap(), "张老三写信给李四：张先生，你好。\r\n");
    // $1 数字分组也认
    let q = ReplaceQuery::regex("(张)(先生)", "$2$1!");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1);
    let _ = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(String::from_utf8(read_bytes(&dir, "卷/甲.md")).unwrap(), "张老三写信给李四：先生张!，你好。\r\n");

    write_bytes(&dir, "卷/甲.md", "ba\r\n".as_bytes());
    let q = ReplaceQuery::regex("a*", "X");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1, "空匹配不计入命中");
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 1);
    assert_eq!(read_bytes(&dir, "卷/甲.md"), "bX\r\n".as_bytes());
    let q = ReplaceQuery::regex("^|$", "X");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 0);
    let report = apply_replace(&dir, &q, &[]).unwrap();
    assert!(report.all_ok && report.total_replaced == 0 && report.files.is_empty());
    assert_eq!(read_bytes(&dir, "卷/甲.md"), "bX\r\n".as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regex_across_lines_and_invalid_regex_reports_error() {
    let dir = tmpdir("multiline");
    write_bytes(&dir, "a.md", "第一段结尾\n老周\r\n第二段开头\n".as_bytes());
    Project::create(&dir, "跨行").unwrap();
    let q = ReplaceQuery::regex("结尾\\n老周\\r?\\n第二段", "合并");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1);
    let h = &p.files[0].hits[0];
    assert_eq!(h.line, 1);
    assert_eq!(h.matched, "结尾↵老周↵第二段");
    assert_eq!(h.after, "开头");
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 1);
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), "第一段合并开头\n");

    let bad = ReplaceQuery::regex("(unclosed", "x");
    let e = preview_replace(&dir, &bad).unwrap_err();
    assert_eq!(e.code.exit_code(), 1);
    assert!(e.message.contains("正则表达式无效"), "{}", e.message);
    let e = apply_replace(&dir, &bad, &[]).unwrap_err();
    assert_eq!(e.code.exit_code(), 1);
    let e = preview_replace(&dir, &ReplaceQuery::literal("", "x")).unwrap_err();
    assert!(e.message.contains("不能为空"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn case_sensitive_default_and_ignore_case_unicode() {
    let dir = tmpdir("case");
    write_bytes(&dir, "a.md", "Hello hello HELLO\nÄpfel äpfel\n老周 老周\n".as_bytes());
    Project::create(&dir, "大小写").unwrap();
    let sensitive = preview_replace(&dir, &ReplaceQuery::literal("hello", "hi")).unwrap();
    assert_eq!(sensitive.total_hits, 1);
    let ignore = preview_replace(&dir, &ReplaceQuery::literal("hello", "hi").ignore_case()).unwrap();
    assert_eq!(ignore.total_hits, 3);
    let q = ReplaceQuery::literal("ÄPFEL", "Birnen").ignore_case();
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 2);
    let r = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(r.total_replaced, 2);
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), "Hello hello HELLO\nBirnen Birnen\n老周 老周\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replacement_newlines_follow_file_style_without_touching_existing_endings() {
    let dir = tmpdir("newline");
    write_bytes(&dir, "crlf.md", "老周。\r\n第二行\n第三行\r\n".as_bytes());
    write_bytes(&dir, "lf.md", "老周。\n第二行\n".as_bytes());
    Project::create(&dir, "行尾").unwrap();
    let q = ReplaceQuery::literal("老周。", "林晚。\n（改）");
    let p = preview_replace(&dir, &q).unwrap();
    let crlf_hit = p.files.iter().find(|f| f.rel == "crlf.md").unwrap().hits[0].clone();
    assert_eq!(crlf_hit.delta_bytes, "林晚。\r\n（改）".len() as i64 - "老周。".len() as i64);
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 2);
    assert_eq!(read_bytes(&dir, "crlf.md"), "林晚。\r\n（改）\r\n第二行\n第三行\r\n".as_bytes());
    assert_eq!(read_bytes(&dir, "lf.md"), "林晚。\n（改）\n第二行\n".as_bytes());
    for f in &report.files {
        let now = read_bytes(&dir, &f.rel).len() as i64;
        assert_eq!(now - f.old_bytes as i64, f.delta_bytes);
        assert_eq!(now as usize, f.new_bytes);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 选择 / 快照 / 事务

#[test]
fn apply_only_selected_hits_and_files_then_rollback_restores_bytes() {
    let dir = tmpdir("select");
    let a_orig = "老周推门。老周坐下。老周离开。\r\n".as_bytes().to_vec();
    let b_orig = "老周在第二章。\r\n".as_bytes().to_vec();
    let c_orig = "老周在第三章，不动。\r\n".as_bytes().to_vec();
    write_bytes(&dir, "a.md", &a_orig);
    write_bytes(&dir, "b.md", &b_orig);
    write_bytes(&dir, "c.md", &c_orig);
    Project::create(&dir, "选择").unwrap();
    let manifest = manifest_bytes(&dir);
    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 5);
    let fa = p.files.iter().find(|f| f.rel == "a.md").unwrap();
    assert_eq!(fa.hits.len(), 3);
    let selection = vec![
        FileSelection { rel: "a.md".into(), hits: vec![0, 2], expected_hash: Some(fa.text_hash.clone()) },
        p.select_file("b.md").unwrap(),
    ];
    let report = apply_replace(&dir, &q, &selection).unwrap();
    assert!(report.all_ok);
    assert_eq!(report.total_replaced, 3);
    assert_eq!(report.file_count, 2);
    assert_eq!(report.snapshot_count, 2);
    assert_eq!(read_bytes(&dir, "a.md"), "林晚推门。老周坐下。林晚离开。\r\n".as_bytes());
    assert_eq!(read_bytes(&dir, "b.md"), "林晚在第二章。\r\n".as_bytes());
    assert_eq!(read_bytes(&dir, "c.md"), c_orig, "没选的文件一字节不动");
    assert_eq!(manifest_bytes(&dir), manifest, "manifest 不增不删不改");
    let rf = report.files.iter().find(|f| f.rel == "a.md").unwrap();
    assert_eq!(rf.replaced, 2);
    assert_eq!(rf.hits, vec![0, 2]);
    assert_eq!(rf.old_bytes, a_orig.len());
    assert_eq!(rf.new_bytes, read_bytes(&dir, "a.md").len());
    assert_eq!(rf.delta_bytes, rf.new_bytes as i64 - rf.old_bytes as i64);
    assert_eq!(rf.encoding, "UTF-8");
    assert!(!rf.had_bom);
    let store = SnapshotStore::new(&dir);
    for (rel, orig) in [("a.md", &a_orig), ("b.md", &b_orig)] {
        let metas = store.list(rel).unwrap();
        assert_eq!(metas.len(), 1, "{rel} 应该恰好一份快照");
        let m = &metas[0];
        assert_eq!(m.label.as_deref(), Some(REPLACE_LABEL));
        assert_eq!(m.id, report.files.iter().find(|f| f.rel == rel).unwrap().snapshot_id);
        assert_eq!(store.read_body(m).unwrap().as_bytes(), orig.as_slice());
        let pruned = store.prune(rel, std::time::SystemTime::now()).unwrap();
        assert_eq!(pruned.removed.len(), 0);
    }
    assert!(store.list("c.md").unwrap().is_empty(), "没改的文件不拍快照");

    let rb = rollback_replace(&dir, &report).unwrap();
    assert!(rb.all_ok);
    assert_eq!(rb.restored, 2);
    assert!(rb.failed.is_empty());
    assert_eq!(read_bytes(&dir, "a.md"), a_orig);
    assert_eq!(read_bytes(&dir, "b.md"), b_orig);
    assert_eq!(read_bytes(&dir, "c.md"), c_orig);
    assert_eq!(manifest_bytes(&dir), manifest);
    let a_metas = store.list("a.md").unwrap();
    assert_eq!(a_metas.len(), 2);
    let safety = a_metas.iter().find(|m| m.label.as_deref() == Some(ROLLBACK_LABEL)).expect("回滚前安全快照");
    assert_eq!(store.read_body(safety).unwrap(), "林晚推门。老周坐下。林晚离开。\r\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn preview_hash_mismatch_and_bad_selection_refuse_without_writing() {
    let dir = tmpdir("stale");
    write_bytes(&dir, "a.md", "老周。\r\n".as_bytes());
    Project::create(&dir, "过期").unwrap();
    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    let mut selection = p.select_all();
    write_bytes(&dir, "a.md", "老周改了别处。\r\n".as_bytes());
    let e = apply_replace(&dir, &q, &selection).unwrap_err();
    assert_eq!(e.code.exit_code(), 7, "预览后改动应报冲突");
    assert!(e.message.contains("重新预览"));
    assert_eq!(read_bytes(&dir, "a.md"), "老周改了别处。\r\n".as_bytes());
    assert!(SnapshotStore::new(&dir).list("a.md").unwrap().is_empty(), "冲突时不应拍快照");
    selection[0].expected_hash = None;
    selection[0].hits = vec![9];
    let e = apply_replace(&dir, &q, &selection).unwrap_err();
    assert_eq!(e.code.exit_code(), 8);
    assert_eq!(read_bytes(&dir, "a.md"), "老周改了别处。\r\n".as_bytes());
    let e = apply_replace(&dir, &q, &[sel("不存在.md", &[0])]).unwrap_err();
    assert_eq!(e.code.exit_code(), 1);
    let e = apply_replace(&dir, &q, &[sel("a.md", &[0]), sel("a.md", &[1])]).unwrap_err();
    assert_eq!(e.code.exit_code(), 1);
    assert_eq!(read_bytes(&dir, "a.md"), "老周改了别处。\r\n".as_bytes());
    let stale = p.select_all();
    let e = apply_replace(&dir, &q, &stale).unwrap_err();
    assert_eq!(e.code.exit_code(), 7, "旧预览的哈希过期应报冲突: {}", e.message);
    assert!(e.message.contains("重新预览"));
    let p2 = preview_replace(&dir, &q).unwrap();
    let _ = apply_replace(&dir, &q, &p2.select_all()).unwrap();
    assert_eq!(read_bytes(&dir, "a.md"), "林晚改了别处。\r\n".as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write_failure_rolls_back_already_written_files_to_original_bytes() {
    let dir = tmpdir("rollback-io");
    let a_orig = "老周在甲。\r\n第二行\n".as_bytes().to_vec();
    let b_orig = "老周在乙。\r\n".as_bytes().to_vec();
    write_bytes(&dir, "a.md", &a_orig);
    write_bytes(&dir, "b.md", &b_orig);
    Project::create(&dir, "写失败").unwrap();
    let manifest = manifest_bytes(&dir);
    let q = ReplaceQuery::literal("老周", "林晚");
    let _p = preview_replace(&dir, &q).unwrap();
    let b_abs = dir.join("b.md");
    let mut perms = std::fs::metadata(&b_abs).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&b_abs, perms).unwrap();
    let selection = vec![sel("a.md", &[0]), sel("b.md", &[0])];
    let e = apply_replace(&dir, &q, &selection).unwrap_err();
    assert!(e.message.contains("写入 b.md 失败"), "{}", e.message);
    assert!(e.message.contains("已回滚 1 个已写文件"), "{}", e.message);
    assert!(e.message.contains("a.md"), "{}", e.message);
    assert_eq!(read_bytes(&dir, "a.md"), a_orig, "已写的 a.md 必须回滚为原始字节");
    assert_eq!(read_bytes(&dir, "b.md"), b_orig, "只读的 b.md 原样未动");
    assert_eq!(manifest_bytes(&dir), manifest);
    let store = SnapshotStore::new(&dir);
    assert_eq!(store.list("a.md").unwrap().len(), 1);
    assert_eq!(store.list("b.md").unwrap().len(), 1);
    let mut perms = std::fs::metadata(&b_abs).unwrap().permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&b_abs, perms).unwrap();
    let report = apply_replace(&dir, &q, &selection).unwrap();
    assert_eq!(report.total_replaced, 2);
    assert_eq!(String::from_utf8(read_bytes(&dir, "a.md")).unwrap(), "林晚在甲。\r\n第二行\n");
    assert_eq!(String::from_utf8(read_bytes(&dir, "b.md")).unwrap(), "林晚在乙。\r\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snapshot_failure_writes_no_document() {
    let dir = tmpdir("snap-fail");
    let a_orig = "老周在甲。\r\n".as_bytes().to_vec();
    write_bytes(&dir, "a.md", &a_orig);
    Project::create(&dir, "快照失败").unwrap();
    let manifest = manifest_bytes(&dir);
    // Snapshots now live in the unified history directory; occupying it makes snapshot creation fail.
    let snap_dir = dir.join(".orditex").join("history");
    assert!(!snap_dir.exists());
    std::fs::write(&snap_dir, b"occupied").unwrap();
    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    let e = apply_replace(&dir, &q, &p.select_all()).unwrap_err();
    assert!(e.message.contains("替换前快照失败"), "{}", e.message);
    assert!(e.message.contains("未写入任何文件"), "{}", e.message);
    assert_eq!(read_bytes(&dir, "a.md"), a_orig, "快照失败时文档一个字节都不能写");
    assert_eq!(manifest_bytes(&dir), manifest);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 编码 / BOM / 特殊文件

#[test]
fn apply_preserves_utf8_bom_utf16_gbk_and_crlf() {
    let dir = tmpdir("encoding");
    let bom_orig = {
        let mut v = vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice("老周\r\n第二行\r\n".as_bytes());
        v
    };
    let u16le_orig = encoding::encode("老周\r\n第二行\r\n", TextEncoding::Utf16Le, true).unwrap();
    let u16be_orig = encoding::encode("老周\n第二行\n", TextEncoding::Utf16Be, true).unwrap();
    let (gbk_body, _, bad) = encoding_rs::GBK.encode("老周\r\n第二行\r\n");
    assert!(!bad);
    let gbk_orig = gbk_body.into_owned();
    write_bytes(&dir, "bom.md", &bom_orig);
    write_bytes(&dir, "le.md", &u16le_orig);
    write_bytes(&dir, "be.md", &u16be_orig);
    write_bytes(&dir, "gbk.md", &gbk_orig);
    Project::create(&dir, "编码").unwrap();
    let manifest = manifest_bytes(&dir);
    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 4, "{:?}", p.warnings);
    let encs: Vec<&str> = p.files.iter().map(|f| f.encoding.as_str()).collect();
    assert!(encs.contains(&"UTF-8 BOM") && encs.contains(&"UTF-16 LE") && encs.contains(&"UTF-16 BE") && encs.contains(&"GBK"));
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(report.total_replaced, 4);
    let bom_now = read_bytes(&dir, "bom.md");
    assert_eq!(&bom_now[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(&bom_now[3..], "林晚\r\n第二行\r\n".as_bytes());
    assert_eq!(read_bytes(&dir, "le.md"), encoding::encode("林晚\r\n第二行\r\n", TextEncoding::Utf16Le, true).unwrap());
    assert_eq!(read_bytes(&dir, "be.md"), encoding::encode("林晚\n第二行\n", TextEncoding::Utf16Be, true).unwrap());
    let gbk_now = read_bytes(&dir, "gbk.md");
    let expect_gbk = encoding_rs::GBK.encode("林晚\r\n第二行\r\n").0.into_owned();
    assert_eq!(gbk_now, expect_gbk);
    assert_eq!(encoding::decode(&gbk_now).encoding, TextEncoding::Gbk);
    assert_eq!(manifest_bytes(&dir), manifest);
    let rb = rollback_replace(&dir, &report).unwrap();
    assert!(rb.all_ok, "{:?}", rb.failed);
    assert_eq!(rb.restored, 4);
    assert_eq!(read_bytes(&dir, "bom.md"), bom_orig);
    assert_eq!(read_bytes(&dir, "le.md"), u16le_orig);
    assert_eq!(read_bytes(&dir, "be.md"), u16be_orig);
    assert_eq!(read_bytes(&dir, "gbk.md"), gbk_orig);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gbk_unrepresentable_replacement_refuses_before_any_write() {
    let dir = tmpdir("gbk-fail");
    let (gbk_body, _, _) = encoding_rs::GBK.encode("老周\r\n");
    write_bytes(&dir, "a.md", &gbk_body);
    let bom_orig = {
        let mut v = vec![0xEF, 0xBB, 0xBF];
        v.extend_from_slice("老周\r\n".as_bytes());
        v
    };
    write_bytes(&dir, "b.md", &bom_orig);
    Project::create(&dir, "编码失败").unwrap();
    let q = ReplaceQuery::literal("老周", "林晚😀");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 2, "预览不因替换文本编不了码而崩");
    let rb = apply_replace(&dir, &q, &[p.select_file("b.md").unwrap()]).unwrap();
    assert_eq!(rb.total_replaced, 1);
    assert_eq!(&read_bytes(&dir, "b.md")[3..], "林晚😀\r\n".as_bytes());
    write_bytes(&dir, "c.md", "老周\r\n".as_bytes());
    let _p = preview_replace(&dir, &ReplaceQuery::literal("老周", "林晚😀")).unwrap();
    let before_a = read_bytes(&dir, "a.md");
    let before_c = read_bytes(&dir, "c.md");
    let snaps_before = SnapshotStore::new(&dir).list("c.md").unwrap().len();
    let e = apply_replace(&dir, &q, &[sel("a.md", &[0]), sel("c.md", &[0])]).unwrap_err();
    assert!(e.message.contains("无法按原编码 GBK 写回"), "{}", e.message);
    assert!(e.message.contains("未写入任何文件"), "{}", e.message);
    assert_eq!(read_bytes(&dir, "a.md"), before_a);
    assert_eq!(read_bytes(&dir, "c.md"), before_c);
    assert_eq!(SnapshotStore::new(&dir).list("c.md").unwrap().len(), snaps_before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn locked_archived_out_and_bad_encoding_are_skipped_or_excluded() {
    let dir = tmpdir("skip");
    write_bytes(&dir, "可改.md", "老周在这里。\n".as_bytes());
    write_bytes(&dir, "锁定.md", "老周被锁住了。\n".as_bytes());
    write_bytes(&dir, "out/成稿.md", "老周在成稿里。\n".as_bytes());
    write_bytes(&dir, "坏编码.md", &[0x00, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00]);
    let mut project = Project::create(&dir, "跳过").unwrap();
    project.set_locked("锁定.md", true).unwrap();
    project.save().unwrap();
    let manifest = manifest_bytes(&dir);
    let q = ReplaceQuery::literal("老周", "林晚");
    let p = preview_replace(&dir, &q).unwrap();
    assert_eq!(p.total_hits, 1, "只有可改.md 命中: {:?}", p.files.iter().map(|f| f.rel.clone()).collect::<Vec<_>>());
    assert_eq!(p.files[0].rel, "可改.md");
    assert_eq!(p.scanned_files, 1, "锁定 / 坏编码 / out 都不算扫描过");
    let kinds: Vec<(&str, &str)> = p.warnings.iter().map(|w| (w.rel.as_str(), w.kind.as_str())).collect();
    assert!(kinds.contains(&("锁定.md", "locked")), "{:?}", kinds);
    assert!(kinds.contains(&("坏编码.md", "encoding")), "{:?}", kinds);
    assert!(!p.files.iter().any(|f| f.rel == "out/成稿.md"), "out/ 产物目录永不参与替换");
    assert!(!kinds.iter().any(|(r, _)| *r == "out/成稿.md"));
    let e = apply_replace(&dir, &q, &[sel("锁定.md", &[0])]).unwrap_err();
    assert_eq!(e.code.exit_code(), 7, "{}", e.message);
    assert_eq!(read_bytes(&dir, "锁定.md"), "老周被锁住了。\n".as_bytes());
    let e = apply_replace(&dir, &q, &[sel("out/成稿.md", &[0])]).unwrap_err();
    assert_eq!(e.code.exit_code(), 1);
    assert_eq!(read_bytes(&dir, "out/成稿.md"), "老周在成稿里。\n".as_bytes());
    let r = apply_replace(&dir, &q, &p.select_all()).unwrap();
    assert_eq!(r.total_replaced, 1);
    assert_eq!(read_bytes(&dir, "可改.md"), "林晚在这里。\n".as_bytes());
    assert_eq!(read_bytes(&dir, "锁定.md"), "老周被锁住了。\n".as_bytes());
    assert_eq!(read_bytes(&dir, "out/成稿.md"), "老周在成稿里。\n".as_bytes());
    assert_eq!(read_bytes(&dir, "坏编码.md"), vec![0x00, 0xFF, 0xFE, 0x80, 0x81, 0x82, 0x00]);
    assert_eq!(manifest_bytes(&dir), manifest, "应用不碰 manifest");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn non_project_errors_with_not_found_and_rollback_tolerates_missing_snapshot() {
    let dir = tmpdir("nonproj");
    write_bytes(&dir, "a.md", "老周\n".as_bytes());
    let q = ReplaceQuery::literal("老周", "林晚");
    let e = preview_replace(&dir, &q).unwrap_err();
    assert_eq!(e.code.exit_code(), 2, "非工程应报 not_found(2): {}", e.message);
    let e = apply_replace(&dir, &q, &[sel("a.md", &[0])]).unwrap_err();
    assert_eq!(e.code.exit_code(), 2);
    assert_eq!(read_bytes(&dir, "a.md"), "老周\n".as_bytes());
    let _ = std::fs::remove_dir_all(&dir);

    let dir = tmpdir("rb-partial");
    write_bytes(&dir, "a.md", "老周甲\n".as_bytes());
    write_bytes(&dir, "b.md", "老周乙\n".as_bytes());
    Project::create(&dir, "回滚部分失败").unwrap();
    let p = preview_replace(&dir, &q).unwrap();
    let report = apply_replace(&dir, &q, &p.select_all()).unwrap();
    let store = SnapshotStore::new(&dir);
    let a_snap = report.files.iter().find(|f| f.rel == "a.md").unwrap().snapshot_id.clone();
    orditex_store::HistoryStore::new(&dir).delete_version(&a_snap).unwrap();
    let rb = rollback_replace(&dir, &report).unwrap();
    assert!(!rb.all_ok);
    assert_eq!(rb.restored, 1);
    assert_eq!(rb.files, vec!["b.md".to_string()]);
    assert_eq!(rb.failed.len(), 1);
    assert_eq!(rb.failed[0].rel, "a.md");
    assert_eq!(read_bytes(&dir, "b.md"), "老周乙\n".as_bytes());
    assert_eq!(read_bytes(&dir, "a.md"), "林晚甲\n".as_bytes());
    let json = serde_json::to_string(&report).unwrap();
    let parsed: orditex_store::ReplaceReport = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, report);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reexport_and_atomic_smoke() {
    let dir = tmpdir("api");
    write_bytes(&dir, "a.md", "abc\n".as_bytes());
    Project::create(&dir, "API").unwrap();
    write_atomic(&dir.join("x.txt"), b"x").unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
