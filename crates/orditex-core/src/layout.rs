//! 磁盘格式（契约：docs/contracts/03-磁盘格式.md）
//! 这些类型是 P3 存储层、P4 索引、P6 CLI、P9 侧栏共同读写的唯一表示。
use serde::{Deserialize, Serialize};

/// 磁盘格式版本。改动需 +1 并同步 docs/contracts/03。
pub const LAYOUT_VERSION: u32 = 1;

/// `.orditex/project.json`
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectManifest {
    pub version: u32,
    pub title: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub roots: Vec<ManifestNode>,
    #[serde(default)]
    pub presets: Vec<CompilePreset>,
    #[serde(default)]
    pub settings: ProjectSettings,
}

impl ProjectManifest {
    pub fn new(title: impl Into<String>, created: impl Into<String>) -> Self {
        Self {
            version: LAYOUT_VERSION,
            title: title.into(),
            created: created.into(),
            roots: Vec::new(),
            presets: Vec::new(),
            settings: ProjectSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestNode {
    /// 相对工程根的路径，用 `/` 分隔（Windows 上也统一写 `/`）
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub kind: NodeKind,
    #[serde(default)]
    pub meta: NodeMeta,
    #[serde(default)]
    pub children: Vec<ManifestNode>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    #[default]
    Doc,
    Folder,
    /// 外部资源：pdf / epub / 图片，交系统程序
    External,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct NodeMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synopsis: Option<String>,
    /// F-22：关键词（自由词）。`serde(default)` + 空表不写：旧 manifest 没有这个键照常读，
    /// 没打过关键词的文档存回去和原来一字不差。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default = "default_true")]
    pub include_in_export: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub words: u32,
    /// 这份文档在**归档区**里（物理文件在 `.orditex/archive/` 下）。
    ///
    /// `serde(default)`：老 manifest 没有这个键 → false，行为和升级前一模一样。
    /// 只有真的被归档过才会写进 JSON（见 `skip_serializing_if`），
    /// 于是"没碰过归档的工程"存回去和原来一字不差。
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    /// 用户**主动**锁了这份文档：禁止编辑、禁止归档（docs/32 §四）。
    ///
    /// 和 `Document::readonly` 不是一回事：readonly 是外部原因（大文件闸/只读格式/被占用），
    /// locked 是用户自己上的一把锁，落在 manifest 里，重开工程仍然锁着。
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

/// F-22：文档在写作流程里的阶段。
///
/// **存储形态**：写在 `NodeMeta.status` 这个字符串里（`"draft"` / `"revising"` / `"final"`），
/// 不另起字段名 —— 旧 manifest 里本来就有 `status`，回收站 / 归档快照也直接读写
/// `meta.status: Option<String>`。保持 `Option<String>` 不动，旧工程和旧调用方零改动；
/// 这里给出强类型视图：解析宽松（也认旧稿里手写的 草稿 / 修订 / 定稿），写出稳定小写。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DocStatus {
    /// 草稿：还在写
    #[default]
    Draft,
    /// 修订：初稿有了，在改
    Revising,
    /// 定稿：不改了
    Final,
}

impl DocStatus {
    /// 三态，按写作流程的顺序。
    pub const ALL: [DocStatus; 3] = [DocStatus::Draft, DocStatus::Revising, DocStatus::Final];

    /// 写进 manifest 的稳定小写串。
    pub fn as_str(self) -> &'static str {
        match self {
            DocStatus::Draft => "draft",
            DocStatus::Revising => "revising",
            DocStatus::Final => "final",
        }
    }

    /// 宽松解析：英文不分大小写、两边空白忽略；中文别名 草稿 / 修订 / 定稿 也认。
    /// 其余一律 `None` —— 认不出的旧自由文本不当成三态之一（侧栏不画圆点，保存时也不改写它）。
    pub fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim();
        if t.is_empty() {
            return None;
        }
        match t.to_ascii_lowercase().as_str() {
            "draft" => Some(DocStatus::Draft),
            "revising" => Some(DocStatus::Revising),
            "final" => Some(DocStatus::Final),
            _ => match t {
                "草稿" => Some(DocStatus::Draft),
                "修订" => Some(DocStatus::Revising),
                "定稿" => Some(DocStatus::Final),
                _ => None,
            },
        }
    }

    /// 给人看的名字（界面 / CLI / 读屏共用）。中文无大小写，英文只首字母大写。
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (DocStatus::Draft, true) => "草稿",
            (DocStatus::Revising, true) => "修订",
            (DocStatus::Final, true) => "定稿",
            (DocStatus::Draft, false) => "Draft",
            (DocStatus::Revising, false) => "Revising",
            (DocStatus::Final, false) => "Final",
        }
    }
}

impl std::fmt::Display for DocStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for DocStatus {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        DocStatus::parse(s).ok_or_else(|| {
            format!("未知的文档状态 {s:?}（可用：draft / revising / final，或 草稿 / 修订 / 定稿）")
        })
    }
}

/// 关键词输入串 → 规范列表：逗号（半角 / 全角）、顿号、分号、换行、空白都算分隔；
/// 去首尾空白、丢空项、去重（保序，以第一次出现的位置为准）。
pub fn parse_keywords(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| {
        matches!(c, ',' | '，' | '、' | ';' | '；') || c.is_whitespace()
    }) {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        if !out.iter().any(|k| k == t) {
            out.push(t.to_string());
        }
    }
    out
}

impl NodeMeta {
    /// F-22：文档阶段。`status` 没写、或是认不出的旧自由文本 → `None`。
    pub fn doc_status(&self) -> Option<DocStatus> {
        self.status.as_deref().and_then(DocStatus::parse)
    }

    /// 写入规范小写串（`draft` / `revising` / `final`）。
    pub fn set_doc_status(&mut self, s: DocStatus) {
        self.status = Some(s.as_str().to_string());
    }

    /// 清空状态（回到「没有标记」）。
    pub fn clear_doc_status(&mut self) {
        self.status = None;
    }

    /// 摘要文本；没设过 = 空串（旧 manifest 无 synopsis 键时读出来就是空）。
    pub fn synopsis_text(&self) -> &str {
        self.synopsis.as_deref().unwrap_or("")
    }

    /// 写摘要；全是空白等于清空。原文照存（保留换行）。
    pub fn set_synopsis(&mut self, text: &str) {
        self.synopsis = if text.trim().is_empty() { None } else { Some(text.to_string()) };
    }

    /// 卷 / 线标签文本；没设过 = 空串。
    pub fn label_text(&self) -> &str {
        self.label.as_deref().unwrap_or("")
    }

    /// 写标签；全是空白等于清空，首尾空白去掉。
    pub fn set_label(&mut self, text: &str) {
        let t = text.trim();
        self.label = if t.is_empty() { None } else { Some(t.to_string()) };
    }

    /// 关键词列表（可能是空表）。
    pub fn keywords_list(&self) -> &[String] {
        &self.keywords
    }

    /// 写关键词：规范化（去空白、去重、保序）；空表 = 清空。
    pub fn set_keywords(&mut self, list: &[String]) {
        let mut out: Vec<String> = Vec::new();
        for k in list {
            let t = k.trim();
            if !t.is_empty() && !out.iter().any(|x| x == t) {
                out.push(t.to_string());
            }
        }
        self.keywords = out;
    }

    /// 关键词一行展示：`a, b, c`（空表 → 空串）。
    pub fn keywords_text(&self) -> String {
        self.keywords.join(", ")
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompilePreset {
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub options: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectSettings {
    /// 偏好里可改：空闲 / 固定间隔 / 关闭
    #[serde(default)]
    pub autosave: AutosaveMode,
    #[serde(default = "default_render_mode")]
    pub render_mode: u8,
    #[serde(default = "default_true")]
    pub strip_bom: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self { autosave: AutosaveMode::default(), render_mode: default_render_mode(), strip_bom: true }
    }
}

fn default_render_mode() -> u8 {
    3
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AutosaveMode {
    /// 关闭
    Off,
    /// 空闲 N 秒（默认 2 秒）
    Idle { seconds: u32 },
    /// 固定间隔 N 秒
    Interval { seconds: u32 },
}

impl Default for AutosaveMode {
    fn default() -> Self {
        AutosaveMode::Idle { seconds: 2 }
    }
}

/// `.orditex/wal/<doc-slug>.wal` 的一行（JSON Lines）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WalRecord {
    pub seq: u64,
    pub doc: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub ts: String,
}

/// `.orditex/snapshots/<doc-slug>/<id>.json` 的元数据（正文另存 `.md.zst`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotMeta {
    pub id: String,
    pub doc: String,
    pub ts: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub bytes: u64,
    pub hash: u64,
}

/// `.orditex/chunks/<doc-slug>/index.json`
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkIndex {
    pub doc: String,
    pub source_len: u64,
    pub source_hash: u64,
    pub chunk_size: u64,
    pub chunks: Vec<ChunkSpan>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkSpan {
    pub start: u64,
    pub len: u64,
    /// 脏块：内容已改，合并时用 `<n>.chunk` 覆盖源文件对应区间
    #[serde(default)]
    pub dirty: bool,
}

/// 相对路径 → 稳定的目录 slug（用于快照/分片目录名）
pub fn doc_slug(rel_path: &str) -> String {
    let mut out = String::with_capacity(rel_path.len());
    for ch in rel_path.chars() {
        match ch {
            '/' | '\\' => out.push('-'),
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
            c if c.is_whitespace() => out.push('_'),
            c => out.push(c),
        }
    }
    // 去掉 .md/.txt 后缀，避免出现 "第一章.md" 这样的目录名
    for ext in [".md", ".markdown", ".txt"] {
        if let Some(stripped) = out.strip_suffix(ext) {
            return stripped.to_string();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip() {
        let mut m = ProjectManifest::new("我的小说", "2026-12-10T19:00:00Z");
        m.roots.push(ManifestNode {
            path: "第一卷".into(),
            title: "第一卷".into(),
            kind: NodeKind::Folder,
            meta: NodeMeta::default(),
            children: vec![ManifestNode {
                path: "第一卷/第一章.md".into(),
                title: "第一章".into(),
                kind: NodeKind::Doc,
                meta: NodeMeta::default(),
                children: vec![],
            }],
        });
        let s = serde_json::to_string_pretty(&m).unwrap();
        let back: ProjectManifest = serde_json::from_str(&s).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn slug_is_stable_and_readable() {
        assert_eq!(doc_slug("第一卷/第一章.md"), "第一卷-第一章");
        assert_eq!(doc_slug("a b:c.txt"), "a_b_c");
    }

    #[test]
    fn wal_record_roundtrip() {
        let w = WalRecord { seq: 7, doc: "第一章.md".into(), start: 10, end: 12, text: "你好".into(), ts: "t".into() };
        let s = serde_json::to_string(&w).unwrap();
        assert_eq!(serde_json::from_str::<WalRecord>(&s).unwrap(), w);
    }

    // ---------------------------------------------------------- F-22 文档元数据

    #[test]
    fn doc_status_serializes_as_stable_lowercase() {
        for (s, want) in [(DocStatus::Draft, "\"draft\""), (DocStatus::Revising, "\"revising\""), (DocStatus::Final, "\"final\"")] {
            assert_eq!(serde_json::to_string(&s).unwrap(), want);
            assert_eq!(serde_json::from_str::<DocStatus>(want).unwrap(), s);
            assert_eq!(s.as_str(), want.trim_matches('"'));
            assert_eq!(s.to_string(), s.as_str());
            assert_eq!(s.to_string().parse::<DocStatus>().unwrap(), s);
        }
        assert_eq!(DocStatus::default(), DocStatus::Draft);
        assert_eq!(DocStatus::ALL.len(), 3);
    }

    #[test]
    fn doc_status_parse_is_lenient_but_rejects_garbage() {
        assert_eq!(DocStatus::parse("draft"), Some(DocStatus::Draft));
        assert_eq!(DocStatus::parse(" Draft "), Some(DocStatus::Draft));
        assert_eq!(DocStatus::parse("REVISING"), Some(DocStatus::Revising));
        assert_eq!(DocStatus::parse("final"), Some(DocStatus::Final));
        // 旧稿里手写的中文别名
        assert_eq!(DocStatus::parse("草稿"), Some(DocStatus::Draft));
        assert_eq!(DocStatus::parse("修订"), Some(DocStatus::Revising));
        assert_eq!(DocStatus::parse("定稿"), Some(DocStatus::Final));
        for bad in ["", "  ", "done", "drafting", "初稿", "草稿纸"] {
            assert_eq!(DocStatus::parse(bad), None, "{bad:?} 不该被认成三态之一");
        }
        assert!("nope".parse::<DocStatus>().is_err());
        // 双语标签
        assert_eq!((DocStatus::Draft.label(true), DocStatus::Draft.label(false)), ("草稿", "Draft"));
        assert_eq!((DocStatus::Revising.label(true), DocStatus::Revising.label(false)), ("修订", "Revising"));
        assert_eq!((DocStatus::Final.label(true), DocStatus::Final.label(false)), ("定稿", "Final"));
    }

    #[test]
    fn node_meta_f22_defaults_and_setters() {
        let mut m = NodeMeta::default();
        // 默认：没状态、摘要空、标签空、关键词空
        assert_eq!(m.doc_status(), None);
        assert_eq!(m.synopsis_text(), "");
        assert_eq!(m.label_text(), "");
        assert!(m.keywords_list().is_empty());
        assert_eq!(m.keywords_text(), "");

        m.set_doc_status(DocStatus::Revising);
        assert_eq!(m.status.as_deref(), Some("revising"));
        assert_eq!(m.doc_status(), Some(DocStatus::Revising));
        m.set_synopsis("第一稿\n雨夜相逢");
        assert_eq!(m.synopsis_text(), "第一稿\n雨夜相逢");
        m.set_label("  第一卷 · 主线  ");
        assert_eq!(m.label_text(), "第一卷 · 主线");
        m.set_keywords(&[" 伏笔 ".into(), "".into(), "雨夜".into(), "伏笔".into(), "重逢".into()]);
        assert_eq!(m.keywords, vec!["伏笔".to_string(), "雨夜".into(), "重逢".into()]);
        assert_eq!(m.keywords_text(), "伏笔, 雨夜, 重逢");

        // 空白 = 清空
        m.set_synopsis("  \n\t ");
        m.set_label("   ");
        m.set_keywords(&[]);
        m.clear_doc_status();
        assert_eq!(m.synopsis_text(), "");
        assert_eq!(m.label_text(), "");
        assert!(m.keywords.is_empty());
        assert_eq!(m.doc_status(), None);
        assert_eq!(m.status, None);
    }

    #[test]
    fn parse_keywords_splits_on_commas_and_spaces() {
        assert_eq!(parse_keywords("伏笔, 雨夜,重逢"), vec!["伏笔".to_string(), "雨夜".into(), "重逢".into()]);
        assert_eq!(parse_keywords("伏笔，雨夜、重逢; 暗线；尾声"), vec!["伏笔".to_string(), "雨夜".into(), "重逢".into(), "暗线".into(), "尾声".into()]);
        assert_eq!(parse_keywords("one two\nthree\tfour"), vec!["one".to_string(), "two".into(), "three".into(), "four".into()]);
        assert_eq!(parse_keywords("a, a, A, a"), vec!["a".to_string(), "A".into()], "去重区分大小写、保序");
        assert!(parse_keywords("  ,，、 ; ").is_empty());
        assert!(parse_keywords("").is_empty());
    }

    #[test]
    fn old_manifest_without_f22_fields_gets_defaults_and_roundtrips_clean() {
        // 升级前的 project.json：doc 节点只有 path/title/kind/meta{include_in_export,words}
        let old = r#"{
          "version": 1,
          "title": "旧工程",
          "created": "2026-01-01T00:00:00Z",
          "roots": [
            { "path": "第一章.md", "title": "第一章", "kind": "doc",
              "meta": { "include_in_export": true, "words": 12 } }
          ]
        }"#;
        let m: ProjectManifest = serde_json::from_str(old).unwrap();
        let meta = &m.roots[0].meta;
        assert_eq!(meta.doc_status(), None, "旧文档没有状态：不画圆点");
        assert_eq!(meta.synopsis_text(), "");
        assert_eq!(meta.label_text(), "");
        assert!(meta.keywords.is_empty());
        assert!(meta.favorite == false && meta.locked == false && meta.archived == false);
        // 原样存回：旧文档不会凭空多出 keywords / status / synopsis 键
        let out = serde_json::to_string_pretty(&m).unwrap();
        assert!(!out.contains("keywords"), "旧文档存回去不该多出 keywords 键：{out}");
        assert!(!out.contains("\"status\""));
        assert!(!out.contains("\"synopsis\""));
        // 再次读入相等
        let back: ProjectManifest = serde_json::from_str(&out).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn f22_meta_roundtrips_and_unknown_status_is_preserved() {
        let mut m = ProjectManifest::new("新工程", "2026-12-15T00:00:00Z");
        let mut meta = NodeMeta::default();
        meta.set_doc_status(DocStatus::Final);
        meta.set_synopsis("定稿了。\n第二行");
        meta.set_label("卷三 · B 线");
        meta.set_keywords(&["雨夜".into(), "重逢".into()]);
        let mut legacy = NodeMeta::default();
        legacy.status = Some("进行中".into());
        m.roots.push(ManifestNode { path: "定稿.md".into(), title: "定稿".into(), kind: NodeKind::Doc, meta, children: vec![] });
        m.roots.push(ManifestNode { path: "旧.md".into(), title: "旧".into(), kind: NodeKind::Doc, meta: legacy, children: vec![] });
        let s = serde_json::to_string(&m).unwrap();
        let back: ProjectManifest = serde_json::from_str(&s).unwrap();
        assert_eq!(m, back);
        assert!(s.contains("\"status\":\"final\""), "{s}");
        assert!(s.contains("\"keywords\":[\"雨夜\",\"重逢\"]"), "{s}");
        // 认不出的旧自由文本原样保留，不强改
        assert_eq!(back.roots[1].meta.status.as_deref(), Some("进行中"));
        assert_eq!(back.roots[1].meta.doc_status(), None);
        assert!(!s.contains("\"keywords\":[]"), "空关键词表不写进 JSON");
    }
}

