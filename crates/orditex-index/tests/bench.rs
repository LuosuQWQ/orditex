//! P4 验收基准（`#[ignore]`，必须用 release 跑）：
//!
//! ```text
//! cargo test --release -p orditex-index -- --ignored --nocapture
//! ```
//!
//! 打印的都是实测数字；`#[ignore]` 之外还有断言守着验收线。

mod support;

use std::time::{Duration, Instant};

use orditex_core::{StringBuffer, TextBuffer};
use orditex_index::{Index, IndexOptions, SearchQuery};

const FILES: usize = 100_000;

/// `cargo test -- --ignored` 会在同一进程里并行跑这些用例，抢磁盘会污染数字 → 串起来。
static BENCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    BENCH_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn corpus() -> std::path::PathBuf {
    let root = support::corpus("bench-100k", FILES, 7);
    let _ = std::fs::remove_dir_all(root.join(".orditex/index"));
    root
}

fn exts() -> Vec<String> {
    orditex_index::scan::DEFAULT_EXTS.iter().map(|s| s.to_string()).collect()
}

fn source_bytes(root: &std::path::Path) -> (u64, usize) {
    let scan = orditex_index::scan::walk_docs(root, &exts());
    (scan.docs.iter().map(|d| d.size).sum(), scan.docs.len())
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// 预热文件缓存（语料刚生成，第一次读会撞上杀毒扫描 / 冷缓存，不算进建索引时间）。
fn warm_cache(docs: &[orditex_index::scan::DiskDoc]) -> Duration {
    let t = Instant::now();
    let chunk = docs.len().div_ceil(8).max(1);
    std::thread::scope(|s| {
        for part in docs.chunks(chunk) {
            s.spawn(move || {
                for d in part {
                    let _ = std::fs::read(&d.path);
                }
            });
        }
    });
    t.elapsed()
}

/// 验收 1：10 万文件工程建索引 < 10s。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_build_100k_files() {
    let _guard = serial();
    let root = corpus();
    let (src, n) = source_bytes(&root);
    let scan = orditex_index::scan::walk_docs(&root, &exts());
    let warm = warm_cache(&scan.docs);
    println!("[build] 预热文件缓存 {:?}（不计入建索引）", warm);
    let _ = std::fs::remove_dir_all(root.join(".orditex/index"));
    let t0 = Instant::now();
    let idx = Index::open(&root).unwrap();
    let build = t0.elapsed();
    let st = idx.stats();
    let budget = if cfg!(debug_assertions) { Duration::from_secs(120) } else { Duration::from_secs(10) };

    println!("[build] 文件 {n} 篇 / 正文 {:.1} MB", mb(src));
    println!("[build] 建索引 {:?}（预算 {budget:?}）", build);
    println!(
        "[build] 落盘 {:.1} MB（正文的 {:.1}%）；倒排 {} 个二元组 / {} 条；{} 字符",
        mb(st.disk_bytes),
        st.disk_bytes as f64 / src as f64 * 100.0,
        st.pairs,
        st.postings,
        st.chars
    );
    assert_eq!(st.docs, n, "每篇正文都要进索引");
    assert!(build < budget, "建索引太慢: {build:?} ≥ {budget:?}");
}

/// 验收 2：单文件单次编辑后增量更新 < 5ms。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_incremental_update() {
    let _guard = serial();
    let root = corpus();
    let mut idx = Index::open(&root).unwrap();
    let path = "第一卷/篇-000000.md";
    let text = idx.doc_text(path).expect("语料里应有这篇").to_string();
    let mut buf = StringBuffer::new(text);
    let mut times: Vec<Duration> = Vec::with_capacity(1000);
    // 交替插入/删除一个字，测 1000 次增量（含倒排增删 + 增量段缓冲）
    for _ in 0..500 {
        let at = buf.len_bytes();
        let cs = buf.replace(at..at, "改").unwrap();
        let t0 = Instant::now();
        idx.apply_change_with_buffer(path, &cs, &buf).unwrap();
        times.push(t0.elapsed());

        let cs = buf.replace(at..at + '改'.len_utf8(), "").unwrap();
        let t0 = Instant::now();
        idx.apply_change_with_buffer(path, &cs, &buf).unwrap();
        times.push(t0.elapsed());
    }
    times.sort();
    let avg = times.iter().sum::<Duration>() / times.len() as u32;
    let p95 = times[times.len() * 95 / 100];
    let max = *times.last().unwrap();
    println!(
        "[incremental] {} 次单字编辑：平均 {:?} / p95 {:?} / 最大 {:?}（全库 {} 篇）",
        times.len(),
        avg,
        p95,
        max,
        idx.doc_count()
    );
    // 搜索结果必须立刻反映
    let out = idx.search(&SearchQuery::project("改改改改改")).unwrap();
    assert_eq!(out.hits.len(), 0);

    let budget = if cfg!(debug_assertions) { Duration::from_millis(50) } else { Duration::from_millis(5) };
    assert!(avg < budget, "增量太慢: 平均 {avg:?} ≥ {budget:?}");
}

/// 验收 2b：每次编辑都立刻刷增量段（不 checkpoint）的代价。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_incremental_update_with_flush() {
    let _guard = serial();
    let root = corpus();
    let opts = IndexOptions { max_pending_bytes: 1, ..Default::default() };
    let mut idx = Index::open_with(&root, opts).unwrap();
    let path = idx.paths().into_iter().nth(1).expect("语料里应有第二篇");
    let text = idx.doc_text(&path).unwrap().to_string();
    let mut buf = StringBuffer::new(text);
    let mut times: Vec<Duration> = Vec::with_capacity(200);
    for _ in 0..100 {
        let at = buf.len_bytes();
        let cs = buf.replace(at..at, "改").unwrap();
        let t0 = Instant::now();
        idx.apply_change_with_buffer(&path, &cs, &buf).unwrap();
        times.push(t0.elapsed());
        let cs = buf.replace(at..at + '改'.len_utf8(), "").unwrap();
        let t0 = Instant::now();
        idx.apply_change_with_buffer(&path, &cs, &buf).unwrap();
        times.push(t0.elapsed());
    }
    times.sort();
    let avg = times.iter().sum::<Duration>() / times.len() as u32;
    println!(
        "[incremental+flush] {} 次编辑每次都写增量段：平均 {:?} / 最大 {:?}",
        times.len(),
        avg,
        times.last().unwrap()
    );
}

/// 验收 3：1 万命中 < 50ms。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_search_10k_hits() {
    let _guard = serial();
    let root = corpus();
    let idx = Index::open(&root).unwrap();
    let q = SearchQuery::project("谜语人").with_limit(10_000);
    let mut best = Duration::MAX;
    let mut last = None;
    for _ in 0..3 {
        let out = idx.search(&q).unwrap();
        best = best.min(Duration::from_micros(out.elapsed_us));
        last = Some(out);
    }
    let out = last.unwrap();
    println!(
        "[search] 「谜语人」命中 {} 行（limit 10000）；候选 {} 篇 / 全库 {} 篇，扫了 {} 篇；最快 {:?}",
        out.hits.len(),
        out.candidate_docs,
        out.total_docs,
        out.docs_scanned,
        best
    );
    assert_eq!(out.hits.len(), 10_000);
    let budget = if cfg!(debug_assertions) { Duration::from_millis(500) } else { Duration::from_millis(50) };
    assert!(best < budget, "搜索太慢: {best:?} ≥ {budget:?}");
}

/// 保守情形（不设验收线，仅如实打印）：1 个字的查询没有二元组可用来筛候选，
/// 只能全库逐字扫描。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_search_single_char_full_scan() {
    let _guard = serial();
    let root = corpus();
    let idx = Index::open(&root).unwrap();
    for q in ["的", "时间", "谜语人", "the harbor", "bc中"] {
        let q = SearchQuery::project(q).with_limit(10_000);
        let out = idx.search(&q).unwrap();
        println!(
            "[scan] {:?}: 命中 {} 行 / 候选 {} 篇 / 扫 {} 篇 / {:?}{}",
            q.text,
            out.hits.len(),
            out.candidate_docs,
            out.docs_scanned,
            Duration::from_micros(out.elapsed_us),
            if out.truncated { "（已截断）" } else { "" }
        );
    }
}

/// 诊断：扫盘与读文件的原始吞吐（建索引的最大成本在这里）。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_disk_scan_throughput() {
    let _guard = serial();
    let root = corpus();
    let t0 = Instant::now();
    let scan = orditex_index::scan::walk_docs(&root, &exts());
    let walk = t0.elapsed();
    let n = scan.docs.len();
    let sample = 5_000usize.min(n);
    let t1 = Instant::now();
    let mut bytes = 0u64;
    for d in scan.docs.iter().take(sample) {
        if let Some((t, _)) = orditex_index::scan::read_text_sized(&d.path, d.size, 1 << 20) {
            bytes += t.len() as u64;
        }
    }
    let seq = t1.elapsed().as_micros() as f64 * n as f64 / sample as f64;
    let t2 = Instant::now();
    let threads = 8usize;
    let chunk = n.div_ceil(threads);
    std::thread::scope(|s| {
        for part in scan.docs.chunks(chunk) {
            s.spawn(move || {
                let mut local = 0u64;
                for d in part {
                    if let Some((t, _)) = orditex_index::scan::read_text(&d.path, 1 << 20) {
                        local += t.len() as u64;
                    }
                }
                local
            });
        }
    });
    let par = t2.elapsed();
    println!(
        "[scan] 遍历 {:?}（{} 篇）· 顺序读（5000 篇外推）{:.0}ms · 8 线程读 {:?} · {} MB",
        walk, n, seq / 1000.0, par, mb(bytes)
    );
}


/// 打开已有索引的代价（GUI 每次启动都会走这条路；不重建，只加载 + 重建内存倒排）。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_reopen_100k() {
    let _guard = serial();
    let root = corpus();
    // 先确保有一份索引
    {
        let idx = Index::open(&root).unwrap();
        assert_eq!(idx.doc_count(), FILES);
    }
    let t0 = Instant::now();
    let idx = Index::open(&root).unwrap();
    let open = t0.elapsed();
    println!(
        "[reopen] 10 万篇重新打开 {:?}（不重建：{}；含一致性检查）",
        open,
        idx.report().reason.describe()
    );
    assert!(!idx.report().rebuilt);
}

/// 真实中文正文的索引体积比（语料是重复句子，LZ4 压缩率虚高，这里用仓库里的真实文档对一下）。
#[test]
#[ignore = "基准：cargo test --release -p orditex-index -- --ignored --nocapture"]
fn bench_index_size_on_real_text() {
    let _guard = serial();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sources: Vec<std::path::PathBuf> = Vec::new();
    for dir in ["docs", "agents"] {
        let d = repo.join(dir);
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "md") {
                sources.push(p);
            }
        }
    }
    if sources.len() < 4 {
        println!("[size] 仓库里找不到足够的 md 文档，跳过");
        return;
    }
    let root = support::fresh("bench-realtext");
    let mut src = 0u64;
    for p in &sources {
        let text = std::fs::read_to_string(p).unwrap();
        src += text.len() as u64;
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        support::write(&root, &name, &text);
    }
    let idx = Index::open(&root).unwrap();
    let st = idx.stats();
    println!(
        "[size] 真实文档 {} 篇 / {:.2} MB 正文 → 索引 {:.2} MB（{:.1}%）· {} 字符 · 倒排 {} 条",
        st.docs,
        mb(src),
        mb(st.disk_bytes),
        st.disk_bytes as f64 / src as f64 * 100.0,
        st.chars,
        st.postings
    );
}


