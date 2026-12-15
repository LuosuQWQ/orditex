//! 快捷键的**唯一事实源**。
//!
//! 之前菜单右边挂着硬编码的 "Ctrl+Y"，而实际绑定早就改了（重做是 Ctrl+Shift+Z），
//! 用户看到的一览和真实行为对不上。现在菜单和一览窗口都从这里取。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    File,
    Edit,
    View,
    Nav,
}

impl Group {
    pub fn label(self, zh: bool) -> &'static str {
        match (self, zh) {
            (Group::File, true) => "文件",
            (Group::File, false) => "File",
            (Group::Edit, true) => "编辑",
            (Group::Edit, false) => "Edit",
            (Group::View, true) => "视图",
            (Group::View, false) => "View",
            (Group::Nav, true) => "查找与跳转",
            (Group::Nav, false) => "Find & go",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// 稳定 id，菜单/测试都靠它查
    pub id: &'static str,
    pub keys: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
    pub group: Group,
}

/// 全部快捷键。**改绑定必须同时改这里**，否则菜单会显示错的键。
pub const ALL: &[Shortcut] = &[
    Shortcut { id: "doc.new", keys: "Ctrl+N", zh: "新建文本文件", en: "New text file", group: Group::File },
    Shortcut { id: "doc.open", keys: "Ctrl+O", zh: "打开文件", en: "Open file", group: Group::File },
    Shortcut { id: "doc.save", keys: "Ctrl+S", zh: "保存", en: "Save", group: Group::File },
    Shortcut { id: "doc.close", keys: "Ctrl+W", zh: "关闭标签", en: "Close tab", group: Group::File },
    Shortcut { id: "edit.undo", keys: "Ctrl+Z", zh: "撤销", en: "Undo", group: Group::Edit },
    Shortcut { id: "edit.redo", keys: "Ctrl+Shift+Z", zh: "重做", en: "Redo", group: Group::Edit },
    Shortcut { id: "fmt.bold", keys: "Ctrl+Shift+B", zh: "粗体", en: "Bold", group: Group::Edit },
    Shortcut { id: "view.sidebar", keys: "Ctrl+B", zh: "折叠/展开侧栏", en: "Toggle sidebar", group: Group::View },
    Shortcut { id: "view.palette", keys: "Ctrl+K", zh: "命令面板", en: "Command palette", group: Group::View },
    Shortcut { id: "view.prefs", keys: "Ctrl+,", zh: "首选项", en: "Preferences", group: Group::View },
    Shortcut { id: "view.render_mode", keys: "Ctrl+M", zh: "切换显示档位", en: "Cycle render mode", group: Group::View },
    Shortcut { id: "view.theme", keys: "Ctrl+Shift+D", zh: "切换深浅主题", en: "Toggle light/dark theme", group: Group::View },
    Shortcut { id: "view.lang", keys: "Ctrl+Shift+L", zh: "切换界面语言", en: "Toggle language", group: Group::View },
    Shortcut { id: "view.typewriter", keys: "Ctrl+Shift+T", zh: "打字机模式（光标行居中）", en: "Typewriter mode", group: Group::View },
    Shortcut { id: "view.focus", keys: "Ctrl+Shift+G", zh: "专注模式（其余段落变淡）", en: "Focus mode", group: Group::View },
    Shortcut { id: "view.history", keys: "Ctrl+Shift+H", zh: "版本历史（快照）", en: "Version history (snapshots)", group: Group::View },
    Shortcut { id: "view.collection", keys: "Ctrl+Shift+P", zh: "合集连续预览（只读）", en: "Continuous preview (read-only)", group: Group::View },
    Shortcut { id: "view.inspector", keys: "Ctrl+Shift+I", zh: "检查器（摘要 / 状态 / 标签 / 关键词）", en: "Inspector (synopsis, status, label, keywords)", group: Group::View },
    Shortcut { id: "view.health", keys: "Ctrl+Shift+E", zh: "工程体检 / 备份", en: "Project health & backup", group: Group::View },
    Shortcut { id: "view.mentions", keys: "Ctrl+Shift+M", zh: "人物与设定（提及表）", en: "People & places (mentions)", group: Group::View },
    Shortcut { id: "view.board", keys: "Ctrl+Shift+O", zh: "卡片与大纲（卡片墙 / 大纲表）", en: "Corkboard & Outliner (cards / outline)", group: Group::View },
    Shortcut { id: "edit.dup_line", keys: "Ctrl+D", zh: "复制当前行/选中行", en: "Duplicate line(s)", group: Group::Edit },
    Shortcut { id: "edit.del_line", keys: "Ctrl+Shift+K", zh: "删除当前行/选中行", en: "Delete line(s)", group: Group::Edit },
    Shortcut { id: "edit.move_line", keys: "Alt+↑/↓", zh: "上移/下移当前段落", en: "Move paragraph up/down", group: Group::Edit },
    Shortcut { id: "edit.project_replace", keys: "Ctrl+Shift+R", zh: "项目内替换（全库替换）", en: "Replace in project", group: Group::Edit },
    Shortcut { id: "nav.find", keys: "Ctrl+F", zh: "查找", en: "Find", group: Group::Nav },
    Shortcut { id: "nav.replace", keys: "Ctrl+H", zh: "替换", en: "Replace", group: Group::Nav },
    Shortcut { id: "nav.project_search", keys: "Ctrl+Shift+F", zh: "在工程中查找", en: "Search in project", group: Group::Nav },
    Shortcut { id: "nav.next", keys: "Enter / Shift+Enter", zh: "查找中：下一个 / 上一个", en: "Find: next / previous", group: Group::Nav },
    Shortcut { id: "nav.close_find", keys: "Esc", zh: "关闭查找并回原位", en: "Close find, restore caret", group: Group::Nav },
    Shortcut { id: "nav.rename", keys: "F2", zh: "重命名侧栏选中项", en: "Rename in sidebar", group: Group::Nav },
    Shortcut { id: "nav.word", keys: "双击 / 三击", zh: "选词 / 选行", en: "Select word / line", group: Group::Nav },
];

/// 查某个动作的键位提示（菜单右侧显示用）。查不到返回空串——
/// **宁可什么都不显示，也不显示一个错的键位**。
pub fn hint(id: &str) -> &'static str {
    ALL.iter().find(|s| s.id == id).map(|s| s.keys).unwrap_or("")
}
