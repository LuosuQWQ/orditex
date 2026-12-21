//! 写作目标与统计（F-25）：`<工程>/.orditex/stats.json`。
//!
//! # 定位
//! - **派生数据，可删可重建**：文件缺失、读不出来、JSON 坏了或缺字段，一律退回空统计，
//!   不报错、不崩溃；下一次 [`StatsStore::save`] 把整份重新写出来。
//! - **不扫全文**：字数由调用方（编辑器）按当前活动文档的实时字数喂进来
//!   （[`StatsStore::record_words`]）。本模块从不读源稿、不碰 manifest / 快照，
//!   只认 `.orditex/stats.json` 这一份自己的文件。
//! - 字数口径与 [`crate::util::count_words`] 相同（CJK 一字一词，拉丁字母/数字连续串一词）。
//!
//! # 字数怎么记（增量口径）
//! `docs[rel].words` 是这篇文档**上一次上报时**的字数（基线）。每次上报：
//!
//! | 情况 | 返回的 `delta` | 日累计 | 基线 |
//! |---|---|---|---|
//! | 第一次见到这篇文档 | `0` | 不变 | 记为本次字数（只立基线，不算今天写的） |
//! | 比上次多 | `> 0` | `days[day].words += delta`，本次会话 `+= delta` | 抬到新字数 |
//! | 与上次一样 | `0` | 不变 | 不变 |
//! | 比上次少（删字 / 撤销） | `< 0` | `days[day].words -= |delta|`，本次会话同样扣除 | 降到新字数 |
//!
//! 也就是说「今日已写」（`days[day].words`）记的是**当天净增字数**：加字增加，删字/撤销扣除，
//! 扣到 0 为止（不会出现负数）；删掉再重写会按新的净增量重新计入。这样输入后马上删除会
//! 回到输入前的今日字数。
//!
//! 「本次会话」（`session_words`）不落盘：`StatsStore` 新建 / 载入时从 0 起算，
//! 跨日（`day` 变了）也重新起算；`summary(day)` 只在会话属于 `day` 时返回它。
//!
//! # 文件长相（version = 1）
//! ```json
//! {
//!   "version": 1,
//!   "goals": { "daily": 1000, "session": 0, "chapter": 2500 },
//!   "days": { "2026-12-15": { "words": 320 } },
//!   "docs": { "第一卷/第一章.md": { "words": 820, "updated": "2026-12-15T08:00:00Z" } }
//! }
//! ```
//! - `goals`：日 / 本次 / 章节目标，单位词；`0` = 未设。
//! - `days`：按调用方给的日期串分桶（约定 `YYYY-MM-DD`，本地日期由调用方决定）。
//! - `docs`：每篇文档最近一次上报的字数，以及字数最近一次变化时的 UTC 时间
//!   （`updated` 只在字数变了才刷新）。
//!
//! 文件里**没有**「本次会话」：那是编辑器进程里的内存计数，重开应用 / CLI 单次调用都是 0。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orditex_core::{OrditexError, Result};
use serde::{Deserialize, Serialize};

use crate::atomic::write_atomic_str;
use crate::clock;
use crate::project::Project;
use crate::util::{ensure_dir, normalize_rel};

/// 统计文件相对工程根的路径。
pub const STATS_FILE_REL: &str = ".orditex/stats.json";
/// 统计文件格式版本。
pub const STATS_VERSION: u32 = 1;

/// 三个目标（单位：词；与 [`crate::count_words`] 同一口径）。`0` = 未设。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsGoals {
    /// 日目标：今天写多少。
    pub daily: u32,
    /// 本次目标：这一次打开编辑器（当天）写多少。
    pub session: u32,
    /// 章节目标：当前这一章写到多少字。
    pub chapter: u32,
}

impl StatsGoals {
    pub fn new(daily: u32, session: u32, chapter: u32) -> Self {
        Self { daily, session, chapter }
    }
    /// 有没有设过任何一个目标。
    pub fn any(&self) -> bool {
        self.daily > 0 || self.session > 0 || self.chapter > 0
    }
}

/// 某一天净增了多少字（加字累加，删字扣除，最低为 0）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayStat {
    pub words: u32,
}

/// 某一篇文档上次上报时的字数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocStat {
    pub words: u32,
    /// 字数最近一次变化时的 UTC 时间（RFC3339）。只作记录，不参与计算。
    pub updated: String,
}

/// `stats.json` 的全部内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatsData {
    pub version: u32,
    pub goals: StatsGoals,
    pub days: BTreeMap<String, DayStat>,
    /// 键是相对工程根、`/` 分隔的路径（与 manifest 的 `path` 一致）。
    pub docs: BTreeMap<String, DocStat>,
}

impl Default for StatsData {
    fn default() -> Self {
        Self { version: STATS_VERSION, goals: StatsGoals::default(), days: BTreeMap::new(), docs: BTreeMap::new() }
    }
}

/// 某一时刻的统计快照（面板 / 状态栏 / CLI 读它，不直接翻内部表）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatsSummary {
    /// 查询的日期串。
    pub day: String,
    /// 今天已写（`days[day].words`；没有记录 = 0）。
    pub today_words: u32,
    pub daily_goal: u32,
    /// 本次会话已写（只在会话属于 `day` 时非零）。
    pub session_words: u32,
    pub session_goal: u32,
    /// 当前章：最近一次上报的文档（没有就取 `docs` 里 `updated` 最新的那一篇）。
    pub current_rel: Option<String>,
    /// 当前章字数（直接读 `docs` 缓存，不读源稿）。
    pub current_chapter_words: u32,
    pub chapter_goal: u32,
}

fn ratio(value: u32, goal: u32) -> f32 {
    if goal == 0 {
        0.0
    } else {
        (value as f32 / goal as f32).clamp(0.0, 1.0)
    }
}

impl StatsSummary {
    /// 日目标已达成（没设目标永远不算达成）。
    pub fn daily_met(&self) -> bool {
        self.daily_goal > 0 && self.today_words >= self.daily_goal
    }
    pub fn session_met(&self) -> bool {
        self.session_goal > 0 && self.session_words >= self.session_goal
    }
    pub fn chapter_met(&self) -> bool {
        self.chapter_goal > 0 && self.current_chapter_words >= self.chapter_goal
    }
    /// 进度比例 `0.0..=1.0`；没设目标 = 0。
    pub fn daily_ratio(&self) -> f32 {
        ratio(self.today_words, self.daily_goal)
    }
    pub fn session_ratio(&self) -> f32 {
        ratio(self.session_words, self.session_goal)
    }
    pub fn chapter_ratio(&self) -> f32 {
        ratio(self.current_chapter_words, self.chapter_goal)
    }
    /// 日目标还差多少字（已达成 / 未设 = 0）。
    pub fn daily_remaining(&self) -> u32 {
        if self.daily_goal == 0 {
            0
        } else {
            self.daily_goal.saturating_sub(self.today_words)
        }
    }
}

/// 写作统计存储：直接面向工程根目录，只读写 `<root>/.orditex/stats.json`。
#[derive(Debug, Clone)]
pub struct StatsStore {
    root: PathBuf,
    data: StatsData,
    /// 本次会话（内存，不落盘）：已写的正向增量。
    session_words: u32,
    /// 本次会话属于哪一天；`None` = 还没写过。
    session_day: Option<String>,
    /// 最近一次 `record_words` / `set_current` 的文档（summary 的「当前章」）。
    current: Option<String>,
    /// 内存里有还没落盘的改动。
    dirty: bool,
    /// 载入时发现文件坏了（读不出来 / JSON 不合法 / 版本太新），已回退为空统计。
    damaged: bool,
}

impl StatsStore {
    /// 空统计（不读盘）。根目录只用来决定 `save` 写到哪里。
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            data: StatsData::default(),
            session_words: 0,
            session_day: None,
            current: None,
            dirty: false,
            damaged: false,
        }
    }

    /// 从磁盘读：文件缺失 / 读不出来 / JSON 坏了 / 版本比本程序新 → 空统计，不报错。
    pub fn load(root: impl AsRef<Path>) -> Self {
        let mut store = Self::new(root);
        let path = store.path();
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<StatsData>(&bytes) {
                Ok(mut data) if data.version <= STATS_VERSION => {
                    data.version = STATS_VERSION;
                    // 手改过的文件可能带反斜杠 / `./` / 空段：键统一规范成 `/` 分隔，去重保序。
                    if !data.docs.is_empty() {
                        let mut clean: BTreeMap<String, DocStat> = BTreeMap::new();
                        for (k, v) in std::mem::take(&mut data.docs) {
                            let k = normalize_rel(&k);
                            if !k.is_empty() {
                                clean.insert(k, v);
                            }
                        }
                        data.docs = clean;
                    }
                    store.data = data;
                }
                _ => store.damaged = true,
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => store.damaged = true,
        }
        store
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/.orditex/stats.json`
    pub fn path(&self) -> PathBuf {
        self.root.join(".orditex").join("stats.json")
    }

    pub fn data(&self) -> &StatsData {
        &self.data
    }

    pub fn goals(&self) -> StatsGoals {
        self.data.goals
    }

    /// 载入时文件是不是坏的（坏了 → 已按空统计处理；下一次 `save` 会重建）。
    pub fn damaged_on_load(&self) -> bool {
        self.damaged
    }

    /// 有没有还没写盘的改动。
    pub fn needs_save(&self) -> bool {
        self.dirty
    }

    /// 本次会话已写（当天的正向增量；不落盘）。
    pub fn session_words(&self) -> u32 {
        self.session_words
    }

    /// 最近一次上报的文档（当前章）。
    pub fn current_rel(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// 今天（`day`）已写。
    pub fn today_words(&self, day: &str) -> u32 {
        self.data.days.get(day.trim()).map(|d| d.words).unwrap_or(0)
    }

    /// 某篇文档上次上报的字数（不读源稿）。
    pub fn doc_words(&self, rel: &str) -> Option<u32> {
        self.data.docs.get(&normalize_rel(rel)).map(|d| d.words)
    }

    /// 某篇文档最近字数（`docs` 缓存）；没记录过返回 `None`。
    pub fn chapter_words(&self, rel: &str) -> Option<u32> {
        self.doc_words(rel)
    }

    /// 设定当前章（只影响 `summary` 的「当前章」指向，不改数据、不标脏）。
    pub fn set_current(&mut self, rel: Option<&str>) {
        self.current = rel.map(normalize_rel).filter(|r| !r.is_empty());
    }

    /// 设目标（`0` = 清除）。值没变不算改动；变了标脏，等 `save` 落盘。
    pub fn set_goals(&mut self, goals: StatsGoals) {
        if self.data.goals != goals {
            self.data.goals = goals;
            self.dirty = true;
        }
    }

    /// 上报一篇文档的最新字数，返回与上次基线的差（`delta`）。
    ///
    /// - 第一次见到这篇文档：只记基线（`docs[rel] = new_words`），返回 `0`，不计入任何累计；
    /// - 之后：`delta = new_words - 上次字数`；
    ///   - `delta > 0`：计入 `days[day].words` 与本次会话；
    ///   - `delta < 0`：从日累计与本次会话扣除 `|delta|`（各自 saturating 到 0），基线降到 `new_words`；
    ///   - `delta == 0`：什么都不记。
    ///
    /// `rel` 会规范成 `/` 分隔；空路径直接返回 0（不记）。`day` 约定 `YYYY-MM-DD`，
    /// 这里当不透明键用（首尾空白去掉）；空串也接受（只影响分桶名）。
    pub fn record_words(&mut self, rel: &str, new_words: u32, day: &str) -> i64 {
        let rel = normalize_rel(rel);
        if rel.trim().is_empty() {
            return 0;
        }
        let day = day.trim();
        let Some(old) = self.data.docs.get(&rel).map(|d| d.words) else {
            // 第一次见：立基线，不算今天写的。
            self.data.docs.insert(
                rel.clone(),
                DocStat { words: new_words, updated: clock::rfc3339(clock::now()) },
            );
            self.current = Some(rel);
            self.dirty = true;
            return 0;
        };
        self.current = Some(rel.clone());
        let delta = new_words as i64 - old as i64;
        if delta == 0 {
            return 0;
        }
        if let Some(doc) = self.data.docs.get_mut(&rel) {
            doc.words = new_words;
            doc.updated = clock::rfc3339(clock::now());
        }
        if self.session_day.as_deref() != Some(day) {
            self.session_day = Some(day.to_string());
            self.session_words = 0;
        }
        let amount = delta.unsigned_abs().min(u32::MAX as u64) as u32;
        if delta > 0 {
            let entry = self.data.days.entry(day.to_string()).or_default();
            entry.words = entry.words.saturating_add(amount);
            self.session_words = self.session_words.saturating_add(amount);
        } else if let Some(entry) = self.data.days.get_mut(day) {
            // Net daily progress: deleting text typed today takes it back out, floored at zero.
            entry.words = entry.words.saturating_sub(amount);
            self.session_words = self.session_words.saturating_sub(amount);
        } else {
            self.session_words = self.session_words.saturating_sub(amount);
        }
        self.dirty = true;
        delta
    }

    /// 当前时刻的统计快照（纯内存读，不碰磁盘）。
    ///
    /// 「当前章」= 最近一次 `record_words` / `set_current` 指定的文档；
    /// 没有指定的（例如 CLI 直接读文件）取 `docs` 里 `updated` 最新的那一篇。
    pub fn summary(&self, day: &str) -> StatsSummary {
        let day = day.trim();
        let today_words = self.data.days.get(day).map(|d| d.words).unwrap_or(0);
        let session_words = if self.session_day.as_deref() == Some(day) { self.session_words } else { 0 };
        let current_rel = self.current.clone().or_else(|| self.latest_doc_rel());
        let current_chapter_words =
            current_rel.as_deref().and_then(|r| self.data.docs.get(r)).map(|d| d.words).unwrap_or(0);
        StatsSummary {
            day: day.to_string(),
            today_words,
            daily_goal: self.data.goals.daily,
            session_words,
            session_goal: self.data.goals.session,
            current_rel,
            current_chapter_words,
            chapter_goal: self.data.goals.chapter,
        }
    }

    fn latest_doc_rel(&self) -> Option<String> {
        self.data
            .docs
            .iter()
            .max_by(|(ra, a), (rb, b)| a.updated.cmp(&b.updated).then_with(|| ra.cmp(rb)))
            .map(|(rel, _)| rel.clone())
    }

    /// 原子写入 `<root>/.orditex/stats.json`（`.orditex/` 不在就建）。写成功清掉脏标记与损坏标记。
    pub fn save(&mut self) -> Result<()> {
        let dir = self.root.join(".orditex");
        ensure_dir(&dir)?;
        self.data.version = STATS_VERSION;
        let text = serde_json::to_string_pretty(&self.data)
            .map_err(|e| OrditexError::general(format!("stats.json 序列化失败: {e}")))?;
        write_atomic_str(&self.path(), &format!("{text}\n"))?;
        self.dirty = false;
        self.damaged = false;
        Ok(())
    }
}

/// 工程上的便捷入口：读统计 / 记一次字数并落盘。不改变 `Project` 的既有行为。
impl Project {
    /// 这个工程的写作统计（缺失 / 损坏 → 空统计，不报错）。
    pub fn stats(&self) -> StatsStore {
        StatsStore::load(self.root())
    }

    /// 上报一篇文档的字数并立刻保存（有改动才写盘）。返回值同 [`StatsStore::record_words`]：
    /// 首次立基线返回 0，增长返回正增量，减少返回负值（不减日累计）。
    pub fn record_stats_words(&self, rel: &str, new_words: u32, day: &str) -> Result<i64> {
        let mut store = self.stats();
        let delta = store.record_words(rel, new_words, day);
        if store.needs_save() {
            store.save()?;
        }
        Ok(delta)
    }
}