//! 索引与搜索的行为测试（P4 验收的可执行版本）。

mod support;

use std::time::SystemTime;

use orditex_core::{ChangeSet, StringBuffer, TextBuffer};
use orditex_index::{ApplyOutcome, IndexOptions, RebuildReason, SearchQuery, SyncMode};
use support::{index_path, write};

fn hit_text(h: &orditex_index::SearchHit) -> String {
    let r = h.ranges.first().cloned().unwrap();
    h.preview[r].to_string()
}

#[test]
fn builds_and_finds_cjk_with_line_and_col() {
    let root = support::fresh("t-basic");
    write(&root, "第一卷/第一章.md", "# 第一章\n\n他说他最讨厌谜语人了。\n后来呢\n");
    write(&root, "第一卷/第二章.md", "# 第二章\n海风。\n");
    let idx = support::open(&root);
    assert!(idx.report().rebuilt, "首次打开应建库");

    let out = idx.search(&SearchQuery::project("最讨厌谜语人")).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(out.hits[0].path, "第一卷/第一章.md");
    assert_eq!(out.hits[0].line, 3);
    assert_eq!(out.hits[0].col, 4); // 「他说他」= 3 个字符 → 第 4 列
    assert_eq!(hit_text(&out.hits[0]), "最讨厌谜语人");
    assert_eq!(out.hits[0].location(), "第一卷/第一章.md:3:4");
}

#[test]
fn mixed_cjk_ascii_substring_hits() {
    let root = support::fresh("t-mixed");
    write(&root, "a.md", "中文abc中文\none more line\n");
    let idx = support::open(&root);

    let out = idx.search(&SearchQuery::project("bc中")).unwrap();
    assert_eq!(out.hits.len(), 1, "中文abc中文 搜 bc中 必须命中");
    assert_eq!(out.hits[0].line, 1);
    assert_eq!(out.hits[0].col, 4);
    assert_eq!(hit_text(&out.hits[0]), "bc中");

    // 反方向的跨界子串、跨行不命中
    assert_eq!(idx.search(&SearchQuery::project("文ab")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("中文abc中文")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("中文one")).unwrap().hits.len(), 0);
}

#[test]
fn english_case_and_whole_word() {
    let root = support::fresh("t-eng");
    write(&root, "a.md", "He said QUICK, then quicksilver, then quick.\n");
    let idx = support::open(&root);

    let out = idx.search(&SearchQuery::project("quick")).unwrap();
    assert_eq!(out.hits.len(), 1, "同一行的多处命中聚合成一条");
    assert_eq!(out.hits[0].ranges.len(), 3);

    let out = idx.search(&SearchQuery::project("quick").with_case_sensitive(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 2);

    // 全词：QUICK, 与 quick. 两侧都不是词字符 → 2 处；quicksilver 不算
    let out = idx.search(&SearchQuery::project("quick").with_whole_word(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 2);

    // 默认不区分大小写：QUICK 也能匹配 quick
    let out = idx.search(&SearchQuery::project("QUICK").with_whole_word(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 2);
    assert_eq!(hit_text(&out.hits[0]), "QUICK");
}

#[test]
fn scope_file_limits_to_one_doc() {
    let root = support::fresh("t-scope");
    write(&root, "a.md", "海风\n");
    write(&root, "b.md", "海风又起\n");
    let idx = support::open(&root);

    assert_eq!(idx.search(&SearchQuery::project("海风")).unwrap().hits.len(), 2);
    let one = idx.search(&SearchQuery::in_file("海风", "a.md")).unwrap();
    assert_eq!(one.hits.len(), 1);
    assert_eq!(one.hits[0].path, "a.md");
    // 不存在的文件 → 空结果，不是错误
    assert!(idx.search(&SearchQuery::in_file("海风", "nope.md")).unwrap().hits.is_empty());
    // 空查询 → 空结果
    assert!(idx.search(&SearchQuery::project("")).unwrap().hits.is_empty());
}

#[test]
fn limit_truncates_and_zero_means_unlimited() {
    let root = support::fresh("t-limit");
    let text: String = (0..50).map(|i| format!("第{i}行 海风\n")).collect();
    write(&root, "a.md", &text);
    let idx = support::open(&root);

    let out = idx.search(&SearchQuery::project("海风").with_limit(10)).unwrap();
    assert_eq!(out.hits.len(), 10);
    assert!(out.truncated);

    let out = idx.search(&SearchQuery::project("海风").with_limit(0)).unwrap();
    assert_eq!(out.hits.len(), 50);
    assert!(!out.truncated);
}

#[test]
fn incremental_apply_text_touches_only_that_doc() {
    let root = support::fresh("t-inc");
    write(&root, "a.md", "海风\n");
    write(&root, "b.md", "谜语人\n");
    let mut idx = support::open(&root);
    let docs_before = idx.stats().docs;

    assert_eq!(idx.apply_text("a.md", "海风里没有谜语人\n").unwrap(), ApplyOutcome::Updated);
    let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(out.hits.len(), 2);
    assert!(out.hits.iter().any(|h| h.path == "a.md"));

    // 内容没变 → 不做工作
    assert_eq!(idx.apply_text("a.md", "海风里没有谜语人\n").unwrap(), ApplyOutcome::Unchanged);
    assert_eq!(idx.stats().docs, docs_before, "增量不该新增文档");
    assert_eq!(idx.doc_text("b.md").unwrap(), "谜语人\n", "别的文档原样");
}

#[test]
fn incremental_apply_change_with_buffer() {
    let root = support::fresh("t-buf");
    let original = "他说他最讨厌谜语人了。\n";
    write(&root, "a.md", original);
    let mut idx = support::open(&root);

    let mut buf = StringBuffer::new(original.to_string());
    // 在「最」之后插入，把「最讨厌」打断
    let at = original.find('最').unwrap() + '最'.len_utf8();
    let cs: ChangeSet = buf.replace(at..at, "（真的）").unwrap();

    assert_eq!(idx.apply_change_with_buffer("a.md", &cs, &buf).unwrap(), ApplyOutcome::Updated);
    assert_eq!(idx.search(&SearchQuery::project("最讨厌谜语人")).unwrap().hits.len(), 0);
    assert_eq!(idx.search(&SearchQuery::project("最（真的）讨厌")).unwrap().hits.len(), 1);

    // 同一个 ChangeSet 再来一次 → 版本号挡住，不重复计算
    assert_eq!(idx.apply_change_with_buffer("a.md", &cs, &buf).unwrap(), ApplyOutcome::Unchanged);

    // 越过文本末尾的脏区间 → 视为异常，不污染索引
    let bad = ChangeSet { dirty: 0..(buf.len_bytes() + 100), removed_bytes: 1, inserted_bytes: 0, version_before: 5, version_after: 6 };
    assert_eq!(idx.apply_change_with_buffer("a.md", &bad, &buf).unwrap(), ApplyOutcome::Unchanged);
}

#[test]
fn incremental_apply_change_falls_back_to_disk() {
    let root = support::fresh("t-disk");
    write(&root, "a.md", "第一版 海风\n");
    let mut idx = support::open(&root);
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 0);

    // 自动保存已经落盘，然后才把 ChangeSet 交给索引
    write(&root, "a.md", "第二版 海风里有谜语人\n");
    let cs = ChangeSet { dirty: 0..3, removed_bytes: 0, inserted_bytes: 3, version_before: 0, version_after: 1 };
    assert_eq!(idx.apply_change("a.md", &cs).unwrap(), ApplyOutcome::Updated);
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);

    // 磁盘上的文件被删掉 → apply_change 把它从索引里摘掉（不静默留脏数据）
    std::fs::remove_file(index_path(&root, "a.md")).unwrap();
    let cs2 = ChangeSet { version_before: 1, version_after: 2, ..cs };
    assert_eq!(idx.apply_change("a.md", &cs2).unwrap(), ApplyOutcome::Removed);
    assert_eq!(idx.doc_count(), 0);
}

#[test]
fn persists_and_reloads() {
    let root = support::fresh("t-persist");
    write(&root, "a.md", "中文abc中文\n");
    write(&root, "b.md", "海风里的谜语人\n");
    write(&root, "c.md", "后来他也成了谜语人\n");
    {
        let mut idx = support::open(&root);
        assert_eq!(idx.apply_text("c.md", "后来他也成了谜语人，真的\n").unwrap(), ApplyOutcome::Updated);
        idx.save().unwrap();
        assert!(root.join(".orditex/index/head.json").exists());
    }
    let idx = support::open(&root);
    assert!(!idx.report().rebuilt, "应当直接加载而不是重建");
    assert_eq!(idx.report().reason, RebuildReason::Loaded);
    assert!(idx.report().is_clean());

    let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(out.hits.len(), 2);
    assert!(out.hits.iter().any(|h| h.path == "c.md"));
    assert_eq!(idx.search(&SearchQuery::project("bc中")).unwrap().hits.len(), 1);

    // 增量段也要能被重放（不 checkpoint，只 flush）
    {
        let mut idx = support::open(&root);
        idx.apply_text("c.md", "后来他也成了谜语人，确实\n").unwrap();
        idx.flush().unwrap();
    }
    let idx = support::open(&root);
    assert!(idx.search(&SearchQuery::project("确实")).unwrap().hits.len() == 1);
}

#[test]
fn corrupt_base_segment_rebuilds() {
    let root = support::fresh("t-corrupt-base");
    write(&root, "a.md", "中文abc中文\n");
    write(&root, "b.md", "海风里的谜语人\n");
    {
        let mut idx = support::open(&root);
        idx.save().unwrap();
    }
    let base = find_file(&root, "base-");
    let mut bytes = std::fs::read(&base).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::remove_file(&base).unwrap();
    std::fs::write(&base, &bytes).unwrap();

    let idx = support::open(&root);
    assert!(idx.report().rebuilt);
    assert!(matches!(idx.report().reason, RebuildReason::Damaged(_)));
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("bc中")).unwrap().hits.len(), 1);
}

#[test]
fn corrupt_head_rebuilds() {
    let root = support::fresh("t-corrupt-head");
    write(&root, "a.md", "海风里的谜语人\n");
    {
        let mut idx = support::open(&root);
        idx.save().unwrap();
    }
    std::fs::write(root.join(".orditex/index/head.json"), b"{ this is not json").unwrap();
    let idx = support::open(&root);
    assert!(idx.report().rebuilt);
    assert!(matches!(idx.report().reason, RebuildReason::Damaged(_)));
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);
}

#[test]
fn deleting_index_dir_rebuilds_identically() {
    let root = support::fresh("t-rebuild");
    write(&root, "a.md", "中文abc中文\n");
    write(&root, "b.md", "海风里的谜语人\n");
    write(&root, "第一卷/第二篇.md", "时间又过去了很久\n");
    let before = {
        let mut idx = support::open(&root);
        idx.save().unwrap();
        let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
        let other = idx.search(&SearchQuery::project("时间")).unwrap();
        (out.hits.clone(), other.hits.clone(), idx.stats().docs)
    };
    std::fs::remove_dir_all(root.join(".orditex/index")).unwrap();
    let idx = support::open(&root);
    assert_eq!(idx.report().reason, RebuildReason::Missing);
    let after = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(after.hits, before.0);
    assert_eq!(idx.search(&SearchQuery::project("时间")).unwrap().hits, before.1);
    assert_eq!(idx.stats().docs, before.2);
}

#[test]
fn torn_delta_tail_is_discarded_not_rebuilt() {
    use std::io::Write;
    let root = support::fresh("t-torn");
    write(&root, "a.md", "海风\n");
    write(&root, "b.md", "谜语人\n");
    {
        let mut idx = support::open(&root);
        idx.apply_text("b.md", "他也成了谜语人\n").unwrap();
        idx.flush().unwrap();
        let delta = find_file(&root, "delta-");
        let mut f = std::fs::OpenOptions::new().append(true).open(delta).unwrap();
        f.write_all(&[0x30, 0x00, 0x00, 0x00, 0x01]).unwrap(); // 半条记录
    }
    let idx = support::open(&root);
    assert!(idx.report().torn_delta);
    assert!(!idx.report().rebuilt, "撕裂只需对齐磁盘，不必重建");
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);
}

#[test]
fn external_edit_and_delete_are_detected_and_repaired() {
    let root = support::fresh("t-sync");
    write(&root, "a.md", "海风\n");
    write(&root, "b.md", "谜语人\n");
    {
        let mut idx = support::open(&root);
        idx.save().unwrap();
    }
    // 外部改一篇 + 外部删一篇
    write(&root, "a.md", "海风里有谜语人\n");
    std::fs::remove_file(index_path(&root, "b.md")).unwrap();

    let idx = support::open(&root);
    assert!(!idx.report().rebuilt);
    assert_eq!(idx.report().docs_updated, 1);
    assert_eq!(idx.report().docs_removed, 1);

    let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(out.hits[0].path, "a.md");
    assert_eq!(idx.doc_count(), 1);
}

#[test]
fn deep_sync_catches_same_size_same_mtime_edit() {
    let root = support::fresh("t-deep");
    write(&root, "a.md", "海风吹过\n"); // 13 字节
    {
        let mut idx = support::open(&root);
        idx.save().unwrap();
    }
    let p = index_path(&root, "a.md");
    let mtime: SystemTime = std::fs::metadata(&p).unwrap().modified().unwrap();
    std::fs::write(&p, "谜语人来\n").unwrap(); // 同样 13 字节
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(mtime).unwrap();

    // Fast：只比 size + mtime，看不出来（文档化的局限）
    let fast = support::open(&root);
    assert_eq!(fast.report().docs_updated, 0);
    assert_eq!(fast.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 0);

    // Deep：逐篇比内容 hash，抓得到
    let deep = support::open_with(&root, IndexOptions { deep_sync: true, ..Default::default() });
    assert_eq!(deep.report().docs_updated, 1);
    assert_eq!(deep.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);
}

#[test]
fn every_short_substring_is_found() {
    let root = support::fresh("t-sound");
    let text = "中文abc中文混排测试，abcXABC大小写，扩展汉字𠀀也在，English words here.\n第二行：海风又起，时间过去。\n";
    write(&root, "a.md", text);
    let idx = support::open(&root);

    let chars: Vec<char> = text.chars().collect();
    let mut checked = 0;
    for i in 0..chars.len() {
        for n in [1usize, 2, 3, 4] {
            if i + n > chars.len() {
                continue;
            }
            let q: String = chars[i..i + n].iter().collect();
            if q.trim().is_empty() || q.contains('\n') {
                continue;
            }
            let out = idx.search(&SearchQuery::project(&q)).unwrap();
            assert!(!out.hits.is_empty(), "漏命中: {q:?}");
            checked += 1;
        }
    }
    assert!(checked > 100, "测了 {checked} 个子串");
}

#[test]
fn gbk_file_is_indexed_as_utf8() {
    let root = support::fresh("t-gbk");
    // GBK：「中文,海风」
    std::fs::write(root.join("gbk.md"), [0xD6, 0xD0, 0xCE, 0xC4, 0x2C, 0xBA, 0xA3, 0xB7, 0xE7]).unwrap();
    let idx = support::open(&root);
    assert_eq!(idx.search(&SearchQuery::project("海风")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("中文")).unwrap().hits.len(), 1);
}

#[test]
fn oversize_and_conflict_copies_are_skipped() {
    let root = support::fresh("t-skip");
    write(&root, "ok.md", "海风\n");
    write(&root, "big.md", &"a".repeat(2048));
    write(&root, "ok (1).md", "海风的冲突副本\n");
    let opts = IndexOptions { max_doc_bytes: 1024, ..Default::default() };
    let idx = support::open_with(&root, opts);
    assert_eq!(idx.doc_count(), 1);
    assert_eq!(idx.report().docs_skipped, 1);
    assert_eq!(idx.report().conflicts, 1);
    assert_eq!(idx.paths(), vec!["ok.md".to_string()]);
}

#[test]
fn sync_report_and_stats_are_available() {
    let root = support::fresh("t-stats");
    write(&root, "a.md", "海风\n");
    write(&root, "b.md", "谜语人\n");
    let mut idx = support::open(&root);
    let rep = idx.sync_from_disk(SyncMode::Fast).unwrap();
    assert!(!rep.changed());
    assert_eq!(rep.docs, 2);

    write(&root, "c.md", "新的一篇\n");
    let rep = idx.sync_from_disk(SyncMode::Fast).unwrap();
    assert_eq!(rep.added, 1);
    idx.save().unwrap();

    let st = idx.stats();
    assert_eq!(st.docs, 3);
    assert!(st.chars >= 9);
    assert!(st.pairs > 0);
    assert!(st.postings > 0);
    assert!(st.disk_bytes > 0);
    assert!(st.source_bytes > 0);
}

fn find_file(root: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    std::fs::read_dir(root.join(".orditex/index"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .expect("找不到索引段文件")
}


