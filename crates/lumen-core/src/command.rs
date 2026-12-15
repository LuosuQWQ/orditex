//! 命令表：GUI 命令面板 / 快捷键 / CLI / MCP 的唯一动作定义
//! 契约：docs/contracts/01-命令表.md
use std::ops::Range;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Danger {
    /// 只读，无副作用
    Read,
    /// 可逆：有自动快照
    Reversible,
    /// 不可逆：必须 --expect-hash + 快照 + --yes
    Irreversible,
}

impl Danger {
    pub fn label(self) -> &'static str {
        match self {
            Danger::Read => "L0 只读",
            Danger::Reversible => "L1 可逆",
            Danger::Irreversible => "L2 不可逆",
        }
    }
    pub fn requires_expect_hash(self) -> bool {
        matches!(self, Danger::Irreversible)
    }
    pub fn requires_snapshot(self) -> bool {
        !matches!(self, Danger::Read)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: &'static str,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub danger: Danger,
    /// 参数 schema（JSON 片段，MCP 时直接复用）
    pub params_schema: &'static str,
}

macro_rules! command_table {
    ($( $variant:ident => $id:literal, $zh:literal, $en:literal, $danger:ident, $schema:literal );* $(;)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum CommandId { $( $variant ),* }

        impl CommandId {
            pub const ALL: &'static [CommandId] = &[ $( CommandId::$variant ),* ];

            pub fn spec(self) -> CommandSpec {
                match self {
                    $( CommandId::$variant => CommandSpec {
                        id: $id,
                        title_zh: $zh,
                        title_en: $en,
                        danger: Danger::$danger,
                        params_schema: $schema,
                    } ),*
                }
            }
        }
    };
}

command_table! {
    DocRead        => "doc.read",          "读取内容",     "Read document",      Read,         r#"{"path":"string","range":"string?","context":"int?"}"#;
    DocStat        => "doc.stat",          "文档状态",     "Stat document",      Read,         r#"{"path":"string"}"#;
    DocPatch       => "doc.patch",         "定点修改",     "Patch range",        Reversible,   r#"{"path":"string","range":"string","text":"string","expect_hash":"string?"}"#;
    DocInsert      => "doc.insert",        "插入",         "Insert text",        Reversible,   r#"{"path":"string","at":"string","text":"string"}"#;
    DocDelete      => "doc.delete",        "删除片段",     "Delete range",       Reversible,   r#"{"path":"string","range":"string"}"#;
    DocWrite       => "doc.write",         "整篇覆盖",     "Overwrite document", Irreversible, r#"{"path":"string","from":"string","expect_hash":"string"}"#;
    DocSave        => "doc.save",          "保存",         "Save",               Reversible,   r#"{"path":"string?"}"#;
    DocSaveAs      => "doc.save_as",       "另存为",       "Save as",            Reversible,   r#"{"path":"string","to":"string"}"#;
    DocClose       => "doc.close",         "关闭标签",     "Close document",     Reversible,   r#"{"path":"string"}"#;

    FmtBold        => "fmt.bold",          "粗体",         "Bold",               Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtItalic      => "fmt.italic",        "斜体",         "Italic",             Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtStrike      => "fmt.strike",        "删除线",       "Strikethrough",      Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtInlineCode  => "fmt.inline_code",   "行内代码",     "Inline code",        Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtHeading     => "fmt.heading",       "标题层级",     "Heading",            Reversible,   r#"{"path":"string?","level":"1..6","range":"string?"}"#;
    FmtListBullet  => "fmt.list_bullet",   "无序列表",     "Bullet list",        Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtListOrdered => "fmt.list_ordered",  "有序列表",     "Ordered list",       Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtQuote       => "fmt.quote",         "引用",         "Blockquote",         Reversible,   r#"{"path":"string?","range":"string?"}"#;
    FmtCodeBlock   => "fmt.code_block",    "代码块",       "Code block",         Reversible,   r#"{"path":"string?","range":"string?","lang":"string?"}"#;
    FmtLink        => "fmt.link",          "链接",         "Link",               Reversible,   r#"{"path":"string?","range":"string?","url":"string"}"#;
    FmtTable       => "fmt.table",         "插入表格",     "Insert table",       Reversible,   r#"{"path":"string?","at":"string","rows":"int","cols":"int"}"#;
    FmtClear       => "fmt.clear",         "清除格式",     "Clear formatting",   Reversible,   r#"{"path":"string?","range":"string?"}"#;

    ProjNew        => "proj.new",          "新建项目",     "New project",        Reversible,   r#"{"dir":"string","title":"string"}"#;
    ProjOpen       => "proj.open",         "打开项目",     "Open project",       Read,         r#"{"dir":"string"}"#;
    ProjInfo       => "proj.info",         "项目信息",     "Project info",       Read,         r#"{"dir":"string?"}"#;
    NodeCreate     => "node.create",       "新建节点",     "Create node",        Reversible,   r#"{"parent":"string","title":"string","kind":"doc|folder"}"#;
    NodeRename     => "node.rename",       "重命名",       "Rename node",        Reversible,   r#"{"path":"string","title":"string"}"#;
    NodeMove       => "node.move",         "移动",         "Move node",          Reversible,   r#"{"path":"string","to":"string"}"#;
    NodeReorder    => "node.reorder",      "调整顺序",     "Reorder node",       Reversible,   r#"{"path":"string","index":"int"}"#;
    NodeDelete     => "node.delete",       "删除节点",     "Delete node",        Irreversible, r#"{"path":"string"}"#;
    NodeMetaGet    => "node.meta.get",     "读取元数据",   "Get metadata",       Read,         r#"{"path":"string"}"#;
    NodeMetaSet    => "node.meta.set",     "设置元数据",   "Set metadata",       Reversible,   r#"{"path":"string","label":"string?","status":"string?","synopsis":"string?","keywords":"string?"}"#;
    NodeFavorite   => "node.favorite",     "收藏",         "Toggle favorite",    Reversible,   r#"{"path":"string","on":"bool"}"#;

    Search         => "search",            "全库搜索",     "Search",             Read,         r#"{"query":"string","root":"string?","regex":"bool?","context":"int?","limit":"int?"}"#;
    Replace        => "replace",           "批量替换",     "Replace",            Irreversible, r#"{"query":"string","text":"string","root":"string?","dry_run":"bool"}"#;

    SnapshotCreate => "snapshot.create",   "创建快照",     "Create snapshot",    Reversible,   r#"{"path":"string","label":"string?"}"#;
    SnapshotList   => "snapshot.list",     "列出快照",     "List snapshots",     Read,         r#"{"path":"string"}"#;
    SnapshotDiff   => "snapshot.diff",     "快照对比",     "Diff snapshot",      Read,         r#"{"path":"string","id":"string"}"#;
    SnapshotRestore=> "snapshot.restore",  "恢复快照",     "Restore snapshot",   Irreversible, r#"{"path":"string","id":"string","expect_hash":"string"}"#;

    Export         => "export",            "导出",         "Export",             Reversible,   r#"{"path":"string?","target":"md|docx|html|plain","out":"string","preset":"string?"}"#;

    GuiOpen        => "gui.open",          "在窗口中打开", "Open in window",     Read,         r#"{"path":"string","at":"string?"}"#;
    GuiStatus      => "gui.status",        "窗口状态",     "Window status",      Read,         r#"{}"#;
    Watch          => "watch",             "监听变更",     "Watch changes",      Read,         r#"{"root":"string?","json_lines":"bool","interval_ms":"int?","settle_ms":"int?","once":"bool","limit":"int?"}"#;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CommandArgs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<Range<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect_hash: Option<u64>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub yes: bool,
}

impl CommandId {
    pub fn danger(self) -> Danger {
        self.spec().danger
    }
    pub fn search_text(self) -> String {
        let s = self.spec();
        format!("{} {} {}", s.id, s.title_zh, s.title_en).to_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_commands_have_unique_ids() {
        let mut ids: Vec<&str> = CommandId::ALL.iter().map(|c| c.spec().id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "命令 id 必须唯一");
    }

    #[test]
    fn irreversible_commands_require_hash() {
        for c in CommandId::ALL {
            let d = c.danger();
            if d == Danger::Irreversible {
                assert!(d.requires_expect_hash(), "{} 是不可逆命令，必须要求 expect-hash", c.spec().id);
            }
        }
    }

    #[test]
    fn bilingual_search_text() {
        assert!(CommandId::DocSave.search_text().contains("保存"));
        assert!(CommandId::DocSave.search_text().contains("save"));
    }
}
