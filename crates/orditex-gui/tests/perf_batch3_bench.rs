use std::time::{Duration, Instant};
use egui::{Pos2, RawInput, Rect, Vec2};
use orditex_core::TextBuffer;

use orditex_gui::app::{Document, OrditexApp};
use orditex_gui::sidebar::Mode;
use orditex_store::Project;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("perf-batch3").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn ctx() -> egui::Context { let c = egui::Context::default(); orditex_gui::fonts::install(&c); c }
fn frame_at(ctx: &egui::Context, app: &mut OrditexApp, t: f64) {
    let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))), time: Some(t), predicted_dt: 1.0/60.0, focused: true, ..Default::default() };
    let _ = ctx.run(raw, |c| app.ui(c));
}
fn pct(v: &mut [Duration], p: f64) -> u64 {
    v.sort(); let idx = (((v.len()-1) as f64) * p).round() as usize; v[idx].as_micros() as u64
}
fn stat(name: &str, v: &mut [Duration]) -> String {
    let med = pct(v, 0.5); let p95 = pct(v, 0.95); let max = pct(v, 1.0);
    let sum: u128 = v.iter().map(|d| d.as_micros()).sum();
    format!("{name} n={} median_us={} p95_us={} max_us={} mean_us={}", v.len(), med, p95, max, sum / v.len().max(1) as u128)
}

#[test]
#[ignore]
fn bench_perf01_toc_typing() {
    let c = ctx();
    for size in [3_000usize, 20_000, 100_000] {
        for mode in ["binder", "files", "closed"] {
            let dir = tmpdir(&format!("toc-{size}-{mode}"));
            let a = dir.join("a.md");
            std::fs::write(&a, format!("# 标题\n{}", "甲".repeat(size))).unwrap();
            let _p = Project::create(&dir, "t").unwrap();
            let mut app = OrditexApp::new_for_test();
            app.persist_to_disk = false;
            assert!(app.open_existing_project_at(&dir), "{:?}", app.last_error);
            app.sidebar_open = mode != "closed";
            app.sidebar.mode = Some(if mode == "binder" { Mode::Binder } else { Mode::Files });
            if mode == "files" { app.sidebar.browse = Some(dir.clone()); }
            app.sidebar.invalidate();
            app.toc_scan_count = 0; app.toc_scan_bytes = 0; app.sidebar.invalidation_count = 0;
            let mut t = 10.0;
            let mut insert = Duration::ZERO;
            app.doc_mut().cursor = app.doc().buffer.len_bytes();
            for _ in 0..100 {
                let t0 = Instant::now();
                let d = app.doc_mut(); d.cursor = d.buffer.len_bytes(); d.insert_text("字");
                insert += t0.elapsed();
                frame_at(&c, &mut app, t); t += 1.0/60.0;
            }
            let during = (app.toc_scan_count, app.toc_scan_bytes, app.sidebar.invalidation_count);
            for _ in 0..30 { frame_at(&c, &mut app, t); t += 1.0/60.0; }
            println!("TOC size={size} mode={mode} during_scans={} during_bytes={} during_invalidations={} final_scans={} final_bytes={} final_invalidations={} insert_total_us={}",
                during.0, during.1, during.2, app.toc_scan_count, app.toc_scan_bytes, app.sidebar.invalidation_count, insert.as_micros());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[test]
#[ignore]
fn bench_perf02_file_list_10k() {
    let dir = tmpdir("files-10k");
    for i in 0..10_000 {
        let _ = std::fs::File::create(dir.join(format!("f{i:05}.md"))).unwrap();
    }
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.sidebar.mode = Some(Mode::Files);
    app.sidebar.browse = Some(dir.clone());
    app.sidebar_open = true;
    let c = ctx();
    let t0 = Instant::now();
    let first = orditex_gui::sidebar::build::rows_async(&mut app, &c);
    let first_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = Instant::now();
    let mut got = first.is_some();
    let mut frames = 0usize;
    while !got && frames < 1000 {
        frames += 1;
        let r = orditex_gui::sidebar::build::rows_async(&mut app, &c);
        got = r.is_some();
        if !got { std::thread::sleep(Duration::from_millis(1)); }
    }
    let wait_ms = t1.elapsed().as_secs_f64() * 1000.0;
    println!("FILELIST entries=10000 first_call_ms={first_ms:.3} got_first_frame={} eventual_wait_ms={wait_ms:.3} frames={frames}", first.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn bench_perf03_save_breakdown() {
    for chapters in [100usize, 500, 2000] {
        for timeline in [true, false] {
            let tag = format!("save-{chapters}-{timeline}");
            let dir = tmpdir(&tag);
            for i in 0..chapters {
                std::fs::write(dir.join(format!("ch{i:04}.md")), "内容\n").unwrap();
            }
            let _p = Project::create(&dir, "t").unwrap();
            let mut app = OrditexApp::new_for_test();
            app.persist_to_disk = false;
            app.config.timeline_enabled = timeline;
            app.project = Some(Project::open(&dir).unwrap());
            app.docs.clear();
            app.docs.push(Document::from_path(dir.join("ch0000.md")).unwrap());
            app.active = 0;
            let reps = 5usize;
            let mut body = Vec::with_capacity(reps);
            let mut maint = Vec::with_capacity(reps);
            for _ in 0..reps {
                {
                    let d = &mut app.docs[0];
                    d.cursor = d.buffer.len_bytes();
                    d.insert_text("x");
                }
                let t0 = Instant::now();
                let ok = app.docs[0].save();
                let t1 = Instant::now();
                assert!(ok, "body save failed: {:?}", app.docs[0].save_error);
                app.sync_saved_doc_word_count();
                let t2 = Instant::now();
                body.push(t1 - t0);
                maint.push(t2 - t1);
            }
            println!("SAVE chapters={chapters} timeline={timeline} {} | {}", stat("body", &mut body), stat("post_save", &mut maint));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[test]
#[ignore]
fn bench_perf03_history_parts() {
    use orditex_store::timeline::{HistoryStore, TimelinePolicy};
    let dir = tmpdir("history-parts");
    let a = dir.join("ch0000.md");
    std::fs::write(&a, "内容\n").unwrap();
    let _p = Project::create(&dir, "t").unwrap();
    let history = HistoryStore::new(&dir);
    let policy = TimelinePolicy { max_bytes: 256 * 1024 * 1024, keep_days: 30, keep_recent: 100, protect_manual: true };
    let mut snap = Vec::new();
    let mut prune = Vec::new();
    let mut body = String::from("内容\n");
    for _ in 0..8 {
        body.push('x');
        std::fs::write(&a, &body).unwrap();
        let bytes = std::fs::read(&a).unwrap();
        let t0 = Instant::now();
        history.create_file_snapshot("ch0000.md", &bytes, false, None).unwrap();
        let t1 = Instant::now();
        history.prune(&policy).unwrap();
        let t2 = Instant::now();
        snap.push(t1 - t0);
        prune.push(t2 - t1);
    }
    println!("HISTORY {}", stat("snapshot", &mut snap));
    println!("HISTORY {}", stat("prune", &mut prune));
    let _ = std::fs::remove_dir_all(&dir);
}
