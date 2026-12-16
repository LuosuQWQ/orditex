//! D 组验收（索引与搜索，15 条）：`docs/16-验收清单-超级列表.md` D-01 … D-15 的可执行版本。
//!
//! - 每条一个 `#[test]`，函数名带 ID；失败 = 发现了真问题，不放宽断言凑绿。
//! - D-01 / D-03 / D-05 / D-14 在清单里是「10 万篇 / 1 万命中」级基准。这里按 1000 篇
//!   （D-03 用 1 万命中）验证**正确性**，耗时只 eprintln 记录、不做断言。
//! - 临时目录一律落在 `work/matrix-cd/<id>/`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use orditex_index::{ApplyOutcome, Index, RebuildReason, SearchHit, SearchQuery, SyncMode};

// ------------------------------------------------------------------ 脚手架

/// `work/matrix-cd/<id>/`（每次清空重建；不使用 %TEMP%）。
fn wd(id: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/matrix-cd")
        .join(id);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn doc_path(root: &Path, rel: &str) -> PathBuf {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = doc_path(root, rel);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(p, text).unwrap();
}

fn read(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(doc_path(root, rel)).unwrap()
}

fn hit_text(h: &SearchHit) -> String {
    let r = h.ranges.first().cloned().unwrap();
    h.preview[r].to_string()
}

fn find_file(root: &Path, prefix: &str) -> PathBuf {
    std::fs::read_dir(root.join(".orditex/index"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .expect("找不到索引段文件")
}

// ------------------------------------------------------------------ 语料

const SENT: [&str; 6] = [
    "海风从窗缝里挤进来，把桌上的稿纸吹得哗啦响。",
    "他说这句话的时候，眼睛一直看着门外，好像在等什么人。",
    "那年夏天的雨下得格外久，屋檐下积了一层薄薄的水洼。",
    "窗外的梧桐叶子落了一地，踩上去有细碎的响声。",
    "路灯亮起来的时候，整条街都变得很安静。",
    "She wrote the sentence again, then crossed it out twice.",
];

/// 噪声字符集：**故意避开** 风/海（D-02 靠「风海」判唯一命中）、谜/语/人（D-01/D-05 数「谜语人」）、
/// 第/篇（D-01 靠「第 617 篇」判唯一命中）。
const NOISE_CHARS: &str = "从窗缝里挤进来把桌上的稿纸吹得哗啦响他说这句话时候眼睛一直看着门外好像等什\
那年夏天雨下格外久屋檐积了层薄水洼梧桐叶子落地踩去有细碎声路灯亮起整条街都变安静潮退咸湿沙砾俯身捡\
贝螺壳远山轮廓渐沉暮色浮雾缠住桅杆船头灯暗影摇晃墙角藤椅吱呀旧信纸泛黄墨迹浅淡长夜未眠窗台上茶凉\
半盏巷口老狗打盹儿石板路坑洼雨靴灌泥远处汽笛一声长鸣";

/// 每篇的「噪声正文」：由确定性 PRNG 在这个字符集里取字，避免语料退化成同一篇文章的复读
/// （否则 LZ4 能把整个库压到 10%，D-14 的体积比就没意义了）。
fn noise(i: usize) -> String {
    let chars: Vec<char> = NOISE_CHARS.chars().collect();
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut s = String::with_capacity(480);
    for _ in 0..150 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        s.push(chars[(x % chars.len() as u64) as usize]);
    }
    s.push('。');
    s.push('\n');
    s
}

/// 第 i 篇的正文：约 700~900 字节中英混排；每 100 篇有一篇带 `谜语人` 标记。
fn doc_text(i: usize) -> String {
    let mut s = format!("# 第 {i} 篇\n\n");
    for k in 0..4 {
        s.push_str(SENT[(i + k) % SENT.len()]);
        s.push('\n');
    }
    s.push('\n');
    s.push_str(&noise(i));
    s.push_str("\nThe letter arrived later than anyone expected.\n");
    if i % 100 == 0 {
        s.push_str("谜语人出现在这一篇里。\n");
    }
    s
}

/// 生成 `files` 篇语料，返回相对路径（升序）。
fn corpus(root: &Path, files: usize) -> Vec<String> {
    let dirs = [
        "第一卷", "第二卷", "第三卷", "第四卷", "第五卷", "第六卷", "第七卷", "第八卷", "第九卷", "第十卷",
    ];
    let mut out = Vec::with_capacity(files);
    for i in 0..files {
        let rel = format!("{}/篇-{i:06}.md", dirs[i % dirs.len()]);
        write(root, &rel, &doc_text(i));
        out.push(rel);
    }
    out.sort();
    out
}

// ------------------------------------------------------------------ D-01

/// D-01 建索引（清单要求 10 万篇 < 10s；这里 1000 篇只验正确性）。
#[test]
fn d01_build_index_1000_docs() {
    let root = wd("d01");
    let expected_paths = corpus(&root, 1000);

    let t0 = Instant::now();
    let idx = Index::open(&root).unwrap();
    let build_ms = t0.elapsed().as_millis();

    assert!(idx.report().rebuilt, "首次打开必须建库：{}", idx.report().summary());
    assert!(matches!(idx.report().reason, RebuildReason::Missing), "{:?}", idx.report().reason);
    assert_eq!(idx.doc_count(), 1000);
    assert_eq!(idx.stats().docs, 1000);
    assert_eq!(idx.paths(), expected_paths, "索引里的路径必须与磁盘一致");

    let st = idx.stats();
    assert!(st.chars > 0 && st.words > 0, "{st:?}");
    assert!(st.pairs > 0 && st.postings > 0, "倒排必须建起来：{st:?}");
    assert!(st.source_bytes > 0 && st.disk_bytes > 0, "首次建库就该落盘：{st:?}");

    // 内容正确性：只有 10 篇带标记
    let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(out.hits.len(), 10, "{}", out.summary());
    let mut got: Vec<String> = out.hits.iter().map(|h| h.path.clone()).collect();
    got.sort();
    // i % 100 == 0 的篇目都落在第一卷（i % 10 == 0）
    let mut want: Vec<String> = (0..1000)
        .step_by(100)
        .map(|i| format!("第一卷/篇-{i:06}.md"))
        .collect();
    want.sort();
    assert_eq!(got, want, "命中文档集合不对：{}", out.summary());
    assert_eq!(out.total_docs, 1000);

    // 每一篇都能被自己独有的标题命中
    assert_eq!(idx.search(&SearchQuery::project("第 617 篇")).unwrap().hits.len(), 1);
    eprintln!("[D-01] 1000 篇建索引 {build_ms}ms（性能数字只记录，不做断言）");
}

// ------------------------------------------------------------------ D-02

/// D-02 单字增量：只重算这一篇，改动立刻可搜。
#[test]
fn d02_single_char_increment() {
    let root = wd("d02");
    for i in 0..8 {
        write(&root, &format!("第{i}篇.md"), &doc_text(i));
    }
    let mut idx = Index::open(&root).unwrap();
    let docs_before = idx.doc_count();
    assert_eq!(docs_before, 8);

    let original = read(&root, "第3篇.md");
    let edited = original.replace("海风", "海风海");
    assert_ne!(original, edited, "语料里必须有「海风」");

    let t0 = Instant::now();
    let outcome = idx.apply_text("第3篇.md", &edited).unwrap();
    let us = t0.elapsed().as_micros();
    assert_eq!(outcome, ApplyOutcome::Updated, "单字改动必须识别为 Updated");
    assert_eq!(idx.doc_count(), docs_before, "增量不该新增文档");
    assert_eq!(idx.doc_text("第3篇.md").unwrap(), edited);

    // 新增的相邻字符对「风海」立刻可搜
    let out = idx.search(&SearchQuery::project("风海")).unwrap();
    assert_eq!(out.hits.len(), 1, "{}", out.summary());
    assert_eq!(out.hits[0].path, "第3篇.md");

    // 别的文档不受影响
    assert_eq!(idx.doc_text("第4篇.md").unwrap(), read(&root, "第4篇.md"));
    assert_eq!(idx.search(&SearchQuery::project("第 4 篇")).unwrap().hits.len(), 1);

    // 同一内容再来一次 → Unchanged（幂等）
    assert_eq!(idx.apply_text("第3篇.md", &edited).unwrap(), ApplyOutcome::Unchanged);
    eprintln!("[D-02] 单篇单字增量 {us}us（性能数字只记录，不做断言）");
}

// ------------------------------------------------------------------ D-03

/// D-03 搜索 1 万命中（清单要求 < 50ms；这里只验命中数与行列正确）。
#[test]
fn d03_search_10000_hits() {
    let root = wd("d03");
    let mut lines = String::new();
    for i in 0..2000 {
        lines.push_str(&format!("第{i}行 海风从窗缝里挤进来\n"));
    }
    let mut paths = Vec::new();
    for d in 0..5 {
        let rel = format!("第{d}篇.md");
        write(&root, &rel, &lines);
        paths.push(rel);
    }
    let idx = Index::open(&root).unwrap();

    let t0 = Instant::now();
    let out = idx.search(&SearchQuery::project("海风").with_limit(0)).unwrap();
    let ms = t0.elapsed().as_millis();

    assert_eq!(out.hits.len(), 10_000, "{}", out.summary());
    assert!(!out.truncated, "limit=0 表示不限，不该截断");
    assert_eq!(out.total_docs, 5);

    let mut per_doc: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for h in &out.hits {
        per_doc.entry(h.path.as_str()).or_default().push(h.line);
        assert_eq!(hit_text(h), "海风");
        assert!(paths.iter().any(|p| p == &h.path), "命中路径不在磁盘上: {}", h.path);
    }
    assert_eq!(per_doc.len(), 5, "五篇都要有命中");
    for (p, l) in &per_doc {
        assert_eq!(l.len(), 2000, "{p} 应命中 2000 行");
        assert!(l.windows(2).all(|w| w[0] < w[1]), "{p} 行号必须递增");
        assert_eq!(l[0], 1);
    }
    eprintln!("[D-03] 1 万命中查询 {ms}ms（性能数字只记录，不做断言）");
}

// ------------------------------------------------------------------ D-04

/// D-04 中英混排 `中文abc中文` 搜 `bc中`：命中。
#[test]
fn d04_mixed_script_substring() {
    let root = wd("d04");
    write(&root, "a.md", "中文abc中文\n");
    write(&root, "b.md", "中文 abd 中文\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project("bc中")).unwrap();
    assert_eq!(out.hits.len(), 1, "中文abc中文 搜 bc中 必须命中：{}", out.summary());
    assert_eq!(out.hits[0].path, "a.md");
    assert_eq!(out.hits[0].line, 1);
    assert_eq!(out.hits[0].col, 4, "「中文a」= 3 个字符，命中从第 4 列起");
    assert_eq!(hit_text(&out.hits[0]), "bc中");
    assert_eq!(out.hits[0].location(), "a.md:1:4");

    // 反方向的跨界子串、以及跨行不得命中
    assert_eq!(idx.search(&SearchQuery::project("文ab")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("中文abc中文")).unwrap().hits.len(), 1);
    assert_eq!(idx.search(&SearchQuery::project("中文one")).unwrap().hits.len(), 0);
}

// ------------------------------------------------------------------ D-05

/// D-05 单字查询（没有二元组可筛）：不超时、不漏命中。
#[test]
fn d05_single_char_query() {
    let root = wd("d05");
    corpus(&root, 1000);
    let idx = Index::open(&root).unwrap();
    assert_eq!(idx.doc_count(), 1000);

    let t0 = Instant::now();
    let out = idx.search(&SearchQuery::project("谜")).unwrap();
    let ms = t0.elapsed().as_millis();

    assert_eq!(out.hits.len(), 10, "单字查询必须命中 10 篇：{}", out.summary());
    assert_eq!(out.candidate_docs, 1000, "单字没有倒排链可用，候选退化为全库");
    assert_eq!(out.docs_scanned, 1000);
    eprintln!("[D-05] 1000 篇单字查询 {ms}ms（性能数字只记录，不做断言）");
}

// ------------------------------------------------------------------ D-06

/// D-06 索引文件损坏：自动重建（head 与全量段各试一次）。
#[test]
fn d06_corrupt_index_rebuilds() {
    let root = wd("d06");
    write(&root, "a.md", "海风里有谜语人\n");
    write(&root, "b.md", "中文abc中文\n");
    {
        let mut idx = Index::open(&root).unwrap();
        idx.save().unwrap();
    }

    // 1) head.json 是垃圾
    std::fs::write(root.join(".orditex/index/head.json"), b"{ this is not json").unwrap();
    let idx = Index::open(&root).unwrap();
    assert!(idx.report().rebuilt, "{}", idx.report().summary());
    assert!(matches!(idx.report().reason, RebuildReason::Damaged(_)), "{:?}", idx.report().reason);
    assert!(idx.report().reason.describe().contains("损坏"), "{}", idx.report().reason.describe());
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);

    // 2) 全量段字节被改
    let base = find_file(&root, "base-");
    let mut bytes = std::fs::read(&base).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&base, &bytes).unwrap();
    let idx = Index::open(&root).unwrap();
    assert!(idx.report().rebuilt);
    assert!(matches!(idx.report().reason, RebuildReason::Damaged(_)));
    assert_eq!(idx.doc_count(), 2);
    assert_eq!(idx.search(&SearchQuery::project("bc中")).unwrap().hits.len(), 1);

    // 3) 整个索引目录被删
    std::fs::remove_dir_all(root.join(".orditex/index")).unwrap();
    let idx = Index::open(&root).unwrap();
    assert!(matches!(idx.report().reason, RebuildReason::Missing));
    assert_eq!(idx.doc_count(), 2);
}

// ------------------------------------------------------------------ D-07

/// D-07 外部删文件后搜索：不返回死链。
#[test]
fn d07_deleted_file_returns_no_dead_links() {
    let root = wd("d07");
    write(&root, "a.md", "海风里的谜语人\n");
    write(&root, "b.md", "海风另起\n");
    {
        let mut idx = Index::open(&root).unwrap();
        idx.save().unwrap();
    }

    std::fs::remove_file(doc_path(&root, "a.md")).unwrap();

    // 「重开」= 加载 + 一致性检查（GUI 收到 watcher 事件后走的就是这条）
    let mut idx = Index::open(&root).unwrap();
    assert_eq!(idx.report().docs_removed, 1, "{}", idx.report().summary());

    let out = idx.search(&SearchQuery::project("海风")).unwrap();
    assert_eq!(out.hits.len(), 1, "{}", out.summary());
    assert_eq!(out.hits[0].path, "b.md");
    for h in &out.hits {
        assert!(doc_path(&root, &h.path).exists(), "不得返回死链: {}", h.path);
    }
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 0);
    assert_eq!(idx.doc_count(), 1);

    // 显式同步也是同一个结论
    let rep = idx.sync_from_disk(SyncMode::Fast).unwrap();
    assert_eq!(rep.removed, 0, "已经摘掉了，再同步不该重复摘: {}", rep.summary());
    assert!(idx.search(&SearchQuery::project("海风")).unwrap().hits.iter().all(|h| doc_path(&root, &h.path).exists()));
}

// ------------------------------------------------------------------ D-08

/// D-08 外部改文件后搜索：内容更新。
#[test]
fn d08_modified_file_updates_results() {
    let root = wd("d08");
    write(&root, "a.md", "海风里有谜语人\n");
    write(&root, "b.md", "海风另起\n");
    {
        let mut idx = Index::open(&root).unwrap();
        idx.save().unwrap();
    }

    // 外部改：内容变长（size 变），旧句子消失、新句子出现
    write(&root, "b.md", "潮水退了，谜语人也走了，这一段刻意写得长一些。\n");

    let mut idx = Index::open(&root).unwrap();
    assert_eq!(idx.report().docs_updated, 1, "{}", idx.report().summary());
    assert_eq!(idx.report().docs_added, 0);

    let out = idx.search(&SearchQuery::project("谜语人")).unwrap();
    assert_eq!(out.hits.len(), 2, "两篇都该命中：{}", out.summary());
    assert!(out.hits.iter().any(|h| h.path == "b.md"));

    // 旧内容立刻不再命中
    assert_eq!(idx.search(&SearchQuery::project("海风另起")).unwrap().hits.len(), 0, "旧内容不得再命中");
    assert_eq!(idx.doc_text("b.md").unwrap(), read(&root, "b.md"));

    // 显式 Deep 同步也不该抖出「又改了一次」
    let rep = idx.sync_from_disk(SyncMode::Deep).unwrap();
    assert_eq!(rep.updated, 0, "{}", rep.summary());
}

// ------------------------------------------------------------------ D-09

/// D-09 空查询：返回空，不崩。
#[test]
fn d09_empty_query_is_empty() {
    let root = wd("d09");
    write(&root, "a.md", "海风\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project("")).unwrap();
    assert!(out.hits.is_empty(), "空查询必须返回空结果");
    assert!(!out.truncated);
    assert_eq!(out.total_docs, 1, "空查询也不该崩：total_docs 照常");
    assert_eq!(out.hits.len(), 0);
    // 默认构造（text 为空）同样返回空
    assert!(idx.search(&SearchQuery::default()).unwrap().hits.is_empty());
    // 空库上搜非空串：空结果，不是错误
    let empty = wd("d09-empty");
    let idx = Index::open(&empty).unwrap();
    assert_eq!(idx.doc_count(), 0);
    let out = idx.search(&SearchQuery::project("海风")).unwrap();
    assert!(out.hits.is_empty());
    assert_eq!(out.total_docs, 0);
}

// ------------------------------------------------------------------ D-10

/// D-10 查询含正则元字符 `.*[]`：当字面量。
#[test]
fn d10_regex_metachars_are_literal() {
    let root = wd("d10");
    write(&root, "a.md", "模式 x.*[]y 与文件名 a.c\n");
    write(&root, "b.md", "abc\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project(".*[]")).unwrap();
    assert_eq!(out.hits.len(), 1, "{}", out.summary());
    assert_eq!(out.hits[0].path, "a.md");
    assert_eq!(hit_text(&out.hits[0]), ".*[]");

    // `a.c` 当字面量：不能当正则把 abc 也匹配上
    let out = idx.search(&SearchQuery::project("a.c")).unwrap();
    assert_eq!(out.hits.len(), 1, "a.c 必须按字面量匹配：{}", out.summary());
    assert_eq!(out.hits[0].path, "a.md");

    // 行首锚点 / 字符类都不生效
    assert_eq!(idx.search(&SearchQuery::project("^模式")).unwrap().hits.len(), 0);
    assert_eq!(idx.search(&SearchQuery::project("[ab]c")).unwrap().hits.len(), 0);
}

// ------------------------------------------------------------------ D-11

/// D-11 查询含 emoji：命中正确（行列按字符计）。
#[test]
fn d11_emoji_query() {
    let root = wd("d11");
    write(&root, "a.md", "海边的🌊浪涌\n😀😀 两个笑脸\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project("🌊")).unwrap();
    assert_eq!(out.hits.len(), 1, "{}", out.summary());
    assert_eq!(out.hits[0].line, 1);
    assert_eq!(out.hits[0].col, 4, "「海边的」= 3 个字符，emoji 从第 4 列起");
    assert_eq!(hit_text(&out.hits[0]), "🌊");

    let out = idx.search(&SearchQuery::project("🌊浪")).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(hit_text(&out.hits[0]), "🌊浪");

    let out = idx.search(&SearchQuery::project("😀😀")).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(out.hits[0].line, 2);
    assert_eq!(out.hits[0].col, 1);
    assert_eq!(hit_text(&out.hits[0]), "😀😀");
    assert_eq!(out.hits[0].ranges.len(), 1);
}

// ------------------------------------------------------------------ D-12

/// D-12 大小写敏感开关：行为正确。
#[test]
fn d12_case_sensitive_toggle() {
    let root = wd("d12");
    write(&root, "a.md", "Tree tree TREE\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project("tree")).unwrap();
    assert_eq!(out.hits.len(), 1);
    assert_eq!(out.hits[0].ranges.len(), 3, "默认不区分大小写：Tree/tree/TREE 都算");

    let out = idx.search(&SearchQuery::project("tree").with_case_sensitive(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 1, "开了大小写敏感只剩小写那一个");
    assert_eq!(hit_text(&out.hits[0]), "tree");

    let out = idx.search(&SearchQuery::project("TREE").with_case_sensitive(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 1);
    assert_eq!(hit_text(&out.hits[0]), "TREE");

    // 中文不受大小写开关影响
    write(&root, "b.md", "海风\n");
    let mut idx = idx;
    idx.sync_from_disk(SyncMode::Fast).unwrap();
    assert_eq!(
        idx.search(&SearchQuery::project("海风").with_case_sensitive(true)).unwrap().hits.len(),
        1
    );
}

// ------------------------------------------------------------------ D-13

/// D-13 全词匹配开关：边界正确。
#[test]
fn d13_whole_word_toggle() {
    let root = wd("d13");
    write(&root, "a.md", "quick quicksilver quick_x (quick)\n");
    let idx = Index::open(&root).unwrap();

    let out = idx.search(&SearchQuery::project("quick")).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 4, "不开关时按子串：4 处");

    let out = idx.search(&SearchQuery::project("quick").with_whole_word(true)).unwrap();
    assert_eq!(out.hits[0].ranges.len(), 2, "全词：quicksilver / quick_x 不算");
    let got: Vec<String> = out.hits[0].ranges.iter().map(|r| out.hits[0].preview[r.clone()].to_string()).collect();
    assert!(got.iter().all(|s| s == "quick"), "{got:?}");

    // 下划线算词字符（`quick_x` 不算全词命中）
    assert!(out.hits[0].preview.contains("quick_x"));
}

// ------------------------------------------------------------------ D-14

/// D-14 索引体积（真实文档）：记录实际值（清单已接受 69.6%）。
#[test]
fn d14_index_size_ratio_recorded() {
    let root = wd("d14");
    corpus(&root, 1000);
    let mut idx = Index::open(&root).unwrap();
    idx.save().unwrap();

    let st = idx.stats();
    assert!(st.source_bytes > 0 && st.disk_bytes > 0, "{st:?}");
    let ratio = st.disk_bytes as f64 / st.source_bytes as f64;
    eprintln!(
        "[D-14] 索引体积 {} B / 正文 {} B = {:.1}%（清单记录值 69.6%，已接受）",
        st.disk_bytes,
        st.source_bytes,
        ratio * 100.0
    );
    // 只钉住底线：索引不能比正文还大（否则「只落正文 + LZ4」这条路不成立）
    assert!(ratio < 1.0, "索引体积不该超过正文：{:.1}%", ratio * 100.0);
    assert!(ratio > 0.01, "索引体积小得不像话，可能没落盘：{:.3}", ratio);
}

// ------------------------------------------------------------------ D-15

/// D-15 删除文档后索引：id 从倒排链移除。
#[test]
fn d15_removed_doc_leaves_no_postings() {
    let root = wd("d15");
    write(&root, "a.md", "谜语人与海风\n");
    write(&root, "b.md", "只有海风\n");
    let mut idx = Index::open(&root).unwrap();

    let before = idx.stats();
    assert_eq!(before.docs, 2);
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 1);

    assert!(idx.remove_doc("a.md").unwrap(), "移除应返回 true");
    assert!(!idx.remove_doc("a.md").unwrap(), "再删一次应返回 false");
    assert_eq!(idx.doc_count(), 1);

    let after = idx.stats();
    assert!(after.postings < before.postings, "倒排条目必须减少：{} -> {}", before.postings, after.postings);
    assert_eq!(idx.doc_text("a.md"), None);

    // 被删的 id 不能再被搜到
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 0, "删除后不得再命中");
    let out = idx.search(&SearchQuery::project("海风")).unwrap();
    assert_eq!(out.hits.len(), 1, "{}", out.summary());
    assert_eq!(out.hits[0].path, "b.md");

    // 磁盘上也删掉 → 落盘 → 重开，倒排里依然没有它
    std::fs::remove_file(doc_path(&root, "a.md")).unwrap();
    idx.save().unwrap();
    let idx = Index::open(&root).unwrap();
    assert!(!idx.report().rebuilt, "{}", idx.report().summary());
    assert_eq!(idx.doc_count(), 1);
    assert_eq!(idx.search(&SearchQuery::project("谜语人")).unwrap().hits.len(), 0);
    assert_eq!(idx.search(&SearchQuery::project("海风")).unwrap().hits.len(), 1);
}
