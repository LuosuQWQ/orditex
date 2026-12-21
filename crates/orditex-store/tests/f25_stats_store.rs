//! F-25 存储层验收：`.orditex/stats.json` 的增量口径 / 目标 / 容错 / 可重建 / 不碰别人的文件。

use std::path::PathBuf;
use std::sync::Mutex;

use orditex_store::{count_words, Project, StatsGoals, StatsStore, STATS_FILE_REL};

static SEQ: Mutex<u64> = Mutex::new(0);

fn tmpdir(tag: &str) -> PathBuf {
    let n = {
        let mut g = SEQ.lock().unwrap_or_else(|e| e.into_inner());
        *g += 1;
        *g
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("orditex-f25store-{tag}-{stamp}-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 造一个真工程：两章正文。
fn fixture(tag: &str) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    std::fs::write(dir.join("第一章.md"), "# 第一章\n\n雨夜重逢。\n").unwrap();
    std::fs::write(dir.join("第二章.md"), "# 第二章\n\n她没认出他。\n").unwrap();
    let project = Project::create(&dir, "F-25").unwrap();
    (dir, project)
}

const D1: &str = "2026-12-15";
const D2: &str = "2026-12-16";

#[test]
fn first_sighting_is_only_a_baseline_and_growth_counts_positive_deltas() {
    let dir = tmpdir("delta");
    let mut s = StatsStore::new(&dir);
    assert_eq!(s.record_words("第一章.md", 100, D1), 0, "第一次见只立基线，不算今天写的");
    let sum = s.summary(D1);
    assert_eq!(sum.today_words, 0);
    assert_eq!(sum.session_words, 0);
    assert_eq!(s.doc_words("第一章.md"), Some(100));
    let updated = s.data().docs["第一章.md"].updated.clone();
    assert!(updated.ends_with('Z') && updated.len() >= 20, "updated 应是 UTC RFC3339：{updated}");
    assert!(s.needs_save(), "基线也要落盘（下次开工程不用重新认）");

    assert_eq!(s.record_words("第一章.md", 130, D1), 30);
    assert_eq!(s.today_words(D1), 30);
    assert_eq!(s.session_words(), 30);
    let sum = s.summary(D1);
    assert_eq!((sum.today_words, sum.session_words, sum.current_chapter_words), (30, 30, 130));
    assert_eq!(sum.current_rel.as_deref(), Some("第一章.md"));

    // 同样字数再来一次：不重复计
    assert_eq!(s.record_words("第一章.md", 130, D1), 0);
    assert_eq!(s.today_words(D1), 30);
    assert_eq!(s.session_words(), 30);

    assert_eq!(s.record_words("第一章.md", 150, D1), 20);
    assert_eq!(s.today_words(D1), 50);
    assert_eq!(s.session_words(), 50);
    assert_eq!(s.summary(D1).current_chapter_words, 150);
}

#[test]
fn deleting_subtracts_net_daily_and_session_but_lowers_baseline() {
    let dir = tmpdir("delete");
    let mut s = StatsStore::new(&dir);
    assert_eq!(s.record_words("a.md", 100, D1), 0);
    assert_eq!(s.record_words("a.md", 150, D1), 50);
    // 删掉 30 个词：今日净增与本次会话都扣回 30。
    assert_eq!(s.record_words("a.md", 120, D1), -30);
    assert_eq!(s.today_words(D1), 20, "删字从今日字数扣除");
    assert_eq!(s.session_words(), 20);
    assert_eq!(s.doc_words("a.md"), Some(120));
    assert_eq!(s.summary(D1).current_chapter_words, 120);
    // 再从新基线写 20：重新加到今日净增。
    assert_eq!(s.record_words("a.md", 140, D1), 20);
    assert_eq!(s.today_words(D1), 40);
    assert_eq!(s.session_words(), 40);
    // 再删到 0：今日与会话最多扣到 0，不出现负数。
    assert_eq!(s.record_words("a.md", 0, D1), -140);
    assert_eq!(s.today_words(D1), 0);
    assert_eq!(s.session_words(), 0);
    assert_eq!(s.doc_words("a.md"), Some(0));
    // 删字后的净额写盘，重读保持。
    s.save().unwrap();
    let back = StatsStore::load(&dir);
    assert_eq!(back.today_words(D1), 0);
    assert_eq!(back.doc_words("a.md"), Some(0));
    assert_eq!(back.summary(D1).session_words, 0, "会话不落盘：重开从 0 起算");
}

#[test]
fn cross_day_buckets_are_separate_and_session_restarts_on_the_new_day() {
    let dir = tmpdir("days");
    let mut s = StatsStore::new(&dir);
    assert_eq!(s.record_words("a.md", 100, D1), 0);
    assert_eq!(s.record_words("a.md", 150, D1), 50);
    assert_eq!(s.record_words("b.md", 40, D1), 0, "第二篇第一次见同样是基线");
    // 同一天换文档：当前章跟着走，会话继续累计
    assert_eq!(s.summary(D1).current_rel.as_deref(), Some("b.md"));
    assert_eq!(s.summary(D1).session_words, 50);
    // 第二天：同一篇继续写 70 → 只进第二天的桶，会话重新起算
    assert_eq!(s.record_words("a.md", 220, D2), 70);
    assert_eq!(s.today_words(D2), 70);
    assert_eq!(s.today_words(D1), 50, "昨天的桶不动");
    let s2 = s.summary(D2);
    assert_eq!((s2.today_words, s2.session_words), (70, 70));
    let s1 = s.summary(D1);
    assert_eq!((s1.today_words, s1.session_words), (50, 0), "会话已属于新的一天");
    // 第二天删除：只扣第二天的净增与会话，昨天的桶不动。
    assert_eq!(s.record_words("a.md", 200, D2), -20);
    assert_eq!(s.today_words(D2), 50);
    assert_eq!(s.summary(D2).session_words, 50);
    assert_eq!(s.today_words(D1), 50);
    // 第三天又回到旧文档：没有新写入 → 0
    assert_eq!(s.today_words("2026-12-17"), 0);
    assert_eq!(s.summary("2026-12-17").session_words, 0);
}

#[test]
fn goals_save_load_zero_clears_and_unchanged_is_not_dirty() {
    let dir = tmpdir("goals");
    let mut s = StatsStore::new(&dir);
    assert!(!s.needs_save());
    s.set_goals(StatsGoals::new(1000, 200, 3000));
    assert!(s.needs_save());
    assert_eq!(s.goals(), StatsGoals::new(1000, 200, 3000));
    s.save().unwrap();
    assert!(!s.needs_save());
    assert!(StatsStore::new(&dir).path().is_file());

    let mut back = StatsStore::load(&dir);
    assert!(!back.damaged_on_load());
    assert_eq!(back.goals(), StatsGoals::new(1000, 200, 3000));
    let sum = back.summary(D1);
    assert_eq!((sum.daily_goal, sum.session_goal, sum.chapter_goal), (1000, 200, 3000));
    // 设成一样的值：不算改动、不标脏
    back.set_goals(StatsGoals::new(1000, 200, 3000));
    assert!(!back.needs_save(), "目标没变不该标脏");

    // 0 = 清除
    back.set_goals(StatsGoals::new(0, 200, 0));
    assert!(back.needs_save());
    back.save().unwrap();
    let again = StatsStore::load(&dir);
    assert_eq!(again.goals(), StatsGoals::new(0, 200, 0));
    let sum = again.summary(D1);
    assert_eq!((sum.daily_goal, sum.session_goal, sum.chapter_goal), (0, 200, 0));
    assert!(!sum.daily_met(), "没设目标不算达成");
    assert_eq!(sum.daily_ratio(), 0.0);

    // 全部清零
    back.set_goals(StatsGoals::default());
    back.save().unwrap();
    assert_eq!(StatsStore::load(&dir).goals(), StatsGoals::default());
    assert!(!StatsGoals::default().any());
}

#[test]
fn progress_helpers_cover_met_unmet_and_over_goal() {
    let dir = tmpdir("ratio");
    let mut s = StatsStore::new(&dir);
    s.set_goals(StatsGoals::new(100, 50, 200));
    s.record_words("a.md", 10, D1);
    s.record_words("a.md", 60, D1);
    s.record_words("a.md", 120, D1);
    let sum = s.summary(D1);
    assert_eq!((sum.today_words, sum.session_words, sum.current_chapter_words), (110, 110, 120));
    assert!(sum.daily_met() && sum.session_met());
    assert!(!sum.chapter_met(), "章节 120 < 200");
    assert_eq!(sum.daily_ratio(), 1.0, "超额也只画满");
    assert_eq!(sum.daily_remaining(), 0);
    assert_eq!(sum.session_ratio(), 1.0);
    assert!((sum.chapter_ratio() - 0.6).abs() < 1e-5, "{}", sum.chapter_ratio());
    // 章节达成
    s.record_words("a.md", 200, D1);
    let sum = s.summary(D1);
    assert!(sum.chapter_met());
    assert_eq!(sum.daily_remaining(), 0);
    // 未达成的一天
    let other = s.summary(D2);
    assert!(!other.daily_met());
    assert_eq!(other.daily_ratio(), 0.0);
}

#[test]
fn bad_json_falls_back_to_empty_and_next_save_rebuilds() {
    for (i, garbage) in [
        "{ this is not json".to_string(),
        "[1,2,3]".to_string(),
        "{\"goals\":{\"daily\":\"lots\"}}".to_string(),
        "{\"version\":999,\"goals\":{\"daily\":5}}".to_string(),
        "".to_string(),
    ]
    .iter()
    .enumerate()
    {
        let dir = tmpdir(&format!("bad{i}"));
        std::fs::create_dir_all(dir.join(".orditex")).unwrap();
        std::fs::write(dir.join(STATS_FILE_REL), garbage).unwrap();
        let mut s = StatsStore::load(&dir);
        assert!(s.damaged_on_load(), "坏文件要标出来：{garbage:?}");
        let sum = s.summary(D1);
        assert_eq!((sum.today_words, sum.daily_goal, sum.session_words, sum.chapter_goal), (0, 0, 0, 0));
        assert!(!s.needs_save(), "只读不写：load 自己不落盘");
        // 回退成空统计后照常可用
        assert_eq!(s.record_words("a.md", 10, D1), 0);
        assert_eq!(s.record_words("a.md", 25, D1), 15);
        s.set_goals(StatsGoals::new(500, 0, 0));
        s.save().unwrap();
        assert!(!s.damaged_on_load());
        let back = StatsStore::load(&dir);
        assert!(!back.damaged_on_load());
        assert_eq!(back.today_words(D1), 15);
        assert_eq!(back.goals().daily, 500);
        assert_eq!(back.doc_words("a.md"), Some(25));
    }
}

#[test]
fn missing_file_is_not_damage_and_missing_optional_fields_get_defaults() {
    let dir = tmpdir("partial");
    let s = StatsStore::load(&dir);
    assert!(!s.damaged_on_load(), "没有文件不是损坏");
    assert!(!s.path().exists(), "load 不该创建文件");

    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    // 旧版 / 手写的最小文件：缺 version、缺 session、docs 里缺 updated
    std::fs::write(
        dir.join(STATS_FILE_REL),
        "{\"goals\":{\"daily\":800},\"days\":{\"2026-12-15\":{\"words\":42}},\"docs\":{\"第一章.md\":{\"words\":7}}}",
    )
    .unwrap();
    let s = StatsStore::load(&dir);
    assert!(!s.damaged_on_load(), "缺可选字段要能读");
    assert_eq!(s.goals(), StatsGoals::new(800, 0, 0));
    assert_eq!(s.today_words(D1), 42);
    assert_eq!(s.doc_words("第一章.md"), Some(7));
    assert_eq!(s.data().version, 1);
}

#[test]
fn deleting_stats_json_is_a_clean_rebuild() {
    let (dir, project) = fixture("rebuild");
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    let mut s = project.stats();
    s.set_goals(StatsGoals::new(1000, 0, 0));
    assert_eq!(s.record_words("第一章.md", 50, D1), 0);
    assert_eq!(s.record_words("第一章.md", 90, D1), 40);
    s.save().unwrap();
    assert_eq!(StatsStore::load(&dir).today_words(D1), 40);

    // 用户把 stats.json 删了：统计回到零，不崩、不报错，其它文件都在
    std::fs::remove_file(dir.join(STATS_FILE_REL)).unwrap();
    let mut back = StatsStore::load(&dir);
    assert!(!back.damaged_on_load());
    assert_eq!(back.summary(D1).today_words, 0);
    assert_eq!(back.goals(), StatsGoals::default(), "目标与统计同在一个文件，删了就一起重来");
    assert!(dir.join("第一章.md").is_file() && dir.join(".orditex/project.json").is_file());

    // 重建：第一次上报又是基线，此后正常计数
    assert_eq!(back.record_words("第一章.md", 90, D1), 0, "缓存没了，当前字数成为新基线");
    assert_eq!(back.record_words("第一章.md", 110, D1), 20);
    back.set_goals(StatsGoals::new(500, 0, 0));
    back.save().unwrap();
    let final_store = StatsStore::load(&dir);
    assert_eq!(final_store.today_words(D1), 20);
    assert_eq!(final_store.goals().daily, 500);
    assert_eq!(final_store.doc_words("第一章.md"), Some(110));
}

#[test]
fn writing_stats_never_touches_sources_or_manifest() {
    let (dir, project) = fixture("noread");
    let a = dir.join("第一章.md");
    let b = dir.join("第二章.md");
    let m = dir.join(".orditex").join("project.json");
    let before = (
        std::fs::read(&a).unwrap(),
        std::fs::read(&b).unwrap(),
        std::fs::read(&m).unwrap(),
        std::fs::metadata(&a).unwrap().modified().ok(),
    );
    // 走 Project 的便捷入口：立基线 → 增长
    assert_eq!(project.record_stats_words("第一章.md", 6, D1).unwrap(), 0);
    assert_eq!(project.record_stats_words("第一章.md", 26, D1).unwrap(), 20);
    assert_eq!(project.record_stats_words("第二章.md", 7, D1).unwrap(), 0);
    let mut store = project.stats();
    store.set_goals(StatsGoals::new(1200, 300, 1800));
    store.save().unwrap();

    let after = (
        std::fs::read(&a).unwrap(),
        std::fs::read(&b).unwrap(),
        std::fs::read(&m).unwrap(),
        std::fs::metadata(&a).unwrap().modified().ok(),
    );
    assert_eq!(before.0, after.0, "源稿正文一个字节都不该变");
    assert_eq!(before.1, after.1);
    assert_eq!(before.2, after.2, "manifest 不该被统计改动");
    assert_eq!(before.3, after.3, "源稿的修改时间也不该动");

    let sum = store.summary(D1);
    assert_eq!((sum.today_words, sum.session_words), (20, 0), "读回来的 store 没有内存会话");
    assert_eq!(sum.daily_goal, 1200);
    assert_eq!(sum.current_chapter_words, 7, "没指定当前章时取最近更新的那篇（第二章基线 7；同一秒内按路径定序）");
    assert_eq!(sum.chapter_goal, 1800);
    // 显式指定当前章
    store.set_current(Some("第一章.md"));
    let sum = store.summary(D1);
    assert_eq!(sum.current_rel.as_deref(), Some("第一章.md"));
    assert_eq!(sum.current_chapter_words, 26);

    // 只有 .orditex/stats.json 这一份新文件；没有 tmp 残留
    let left: Vec<String> = std::fs::read_dir(dir.join(".orditex"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.contains("tmp"))
        .collect();
    assert!(left.is_empty(), "不该留下临时文件：{left:?}");
}

#[test]
fn rel_paths_are_normalized_and_empty_rel_is_ignored() {
    let dir = tmpdir("rel");
    let mut s = StatsStore::new(&dir);
    assert_eq!(s.record_words("", 10, D1), 0);
    assert_eq!(s.record_words("   ", 10, D1), 0);
    assert!(s.data().docs.is_empty());
    assert_eq!(s.record_words(".\\第一卷\\第一章.md", 10, D1), 0);
    assert_eq!(s.record_words("第一卷/./第一章.md", 20, D1), 10, "反斜杠 / ./ 指向同一篇");
    assert_eq!(s.data().docs.len(), 1);
    assert_eq!(s.doc_words("第一卷/第一章.md"), Some(20));
    assert_eq!(s.chapter_words("第一卷/第一章.md"), Some(20));
    assert_eq!(s.chapter_words("不存在.md"), None);
    assert_eq!(s.record_words("第一卷/第一章.md", 20, D1), 0);
}

#[test]
fn counted_words_follow_the_shared_count_words_rule() {
    let dir = tmpdir("rule");
    let mut s = StatsStore::new(&dir);
    let t0 = "# 第一章\n\n雨夜重逢。\n";
    let t1 = "# 第一章\n\n雨夜重逢。hello world 2026\n";
    let w0 = count_words(t0);
    let w1 = count_words(t1);
    assert!(w1 > w0);
    assert_eq!(s.record_words("章.md", w0, D1), 0);
    assert_eq!(s.record_words("章.md", w1, D1), (w1 - w0) as i64);
    assert_eq!(s.today_words(D1), w1 - w0);
}

#[test]
fn save_creates_missing_orditex_dir_and_is_pretty_valid_json() {
    let dir = tmpdir("mkdir");
    let mut s = StatsStore::new(&dir);
    s.set_goals(StatsGoals::new(1, 2, 3));
    assert_eq!(s.record_words("a.md", 5, D1), 0);
    s.save().unwrap();
    let p = dir.join(".orditex").join("stats.json");
    assert!(p.is_file());
    let text = std::fs::read_to_string(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["version"], 1);
    assert_eq!(v["goals"]["daily"], 1);
    assert_eq!(v["goals"]["session"], 2);
    assert_eq!(v["goals"]["chapter"], 3);
    assert_eq!(v["docs"]["a.md"]["words"], 5);
    assert!(v["docs"]["a.md"]["updated"].as_str().unwrap().ends_with('Z'));
    assert!(v["days"].as_object().unwrap().is_empty(), "基线不算今日已写");
    assert!(text.contains("\n  \"goals\""), "给人看的 pretty JSON：\n{text}");
    assert!(!s.needs_save());
}

#[test]
fn summary_without_current_falls_back_to_most_recently_updated_doc() {
    let dir = tmpdir("latest");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    std::fs::write(
        dir.join(STATS_FILE_REL),
        r#"{
  "version": 1,
  "goals": { "daily": 0, "session": 0, "chapter": 900 },
  "days": { "2026-12-15": { "words": 12 } },
  "docs": {
    "a.md": { "words": 100, "updated": "2026-12-15T08:00:00Z" },
    "b.md": { "words": 55, "updated": "2026-12-15T09:30:00Z" },
    "c.md": { "words": 77, "updated": "2026-12-15T08:00:00Z" }
  }
}"#,
    )
    .unwrap();
    let mut s = StatsStore::load(&dir);
    // CLI 直接读文件：没有「活动文档」，当前章 = updated 最新的 b.md
    let sum = s.summary(D1);
    assert_eq!(sum.current_rel.as_deref(), Some("b.md"));
    assert_eq!(sum.current_chapter_words, 55);
    assert_eq!(sum.chapter_goal, 900);
    // 显式指定当前章（编辑器每次上报都会设）
    s.set_current(Some("./a.md"));
    let sum = s.summary(D1);
    assert_eq!(sum.current_rel.as_deref(), Some("a.md"));
    assert_eq!(sum.current_chapter_words, 100);
    s.set_current(None);
    assert_eq!(s.summary(D1).current_rel.as_deref(), Some("b.md"));
}
