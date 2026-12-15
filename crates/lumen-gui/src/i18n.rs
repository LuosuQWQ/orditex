//! 中英双语（A6）。命令面板同时匹配中英，文案集中在这张表里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn toggled(self) -> Self {
        match self {
            Lang::Zh => Lang::En,
            Lang::En => Lang::Zh,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh-CN",
            Lang::En => "en-US",
        }
    }

    /// 配置里的写法（`config.json` 的 `lang`）：`zh` / `en`，也认 `zh-CN` / `en-US`。
    pub fn from_config(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" => Some(Lang::Zh),
            "en" | "en-us" | "en_us" => Some(Lang::En),
            _ => None,
        }
    }

    /// 写回配置用的值。
    pub fn as_config(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    File,
    Edit,
    View,
    Help,
    NewFile,
    NewProject,
    OpenFile,
    OpenFolder,
    Save,
    SaveAs,
    Close,
    Quit,
    Untitled,
    Modified,
    ReadOnly,
    Words,
    Chars,
    Zoom,
    LineCol,
    Encoding,
    LineEnding,
    Format,
    SelectionCount,
    ToggleSidebar,
    ToggleLang,
    CommandPalette,
    CommandHint,
    NoResults,
    SidebarEmpty,
    Welcome,
    RenderMode,
    RenderHidden,
    RenderAll,
}

pub fn t(lang: Lang, key: Key) -> &'static str {
    use Key::*;
    match (lang, key) {
        (Lang::Zh, File) => "文件",
        (Lang::En, File) => "File",
        (Lang::Zh, Edit) => "编辑",
        (Lang::En, Edit) => "Edit",
        (Lang::Zh, View) => "视图",
        (Lang::En, View) => "View",
        (Lang::Zh, Help) => "帮助",
        (Lang::En, Help) => "Help",
        (Lang::Zh, NewFile) => "新建文本文件",
        (Lang::En, NewFile) => "New Text File",
        (Lang::Zh, NewProject) => "新建项目",
        (Lang::En, NewProject) => "New Project",
        (Lang::Zh, OpenFile) => "打开文件",
        (Lang::En, OpenFile) => "Open File",
        (Lang::Zh, OpenFolder) => "打开文件夹",
        (Lang::En, OpenFolder) => "Open Folder",
        (Lang::Zh, Save) => "保存",
        (Lang::En, Save) => "Save",
        (Lang::Zh, SaveAs) => "另存为",
        (Lang::En, SaveAs) => "Save As",
        (Lang::Zh, Close) => "关闭",
        (Lang::En, Close) => "Close",
        (Lang::Zh, Quit) => "退出",
        (Lang::En, Quit) => "Quit",
        (Lang::Zh, Untitled) => "未命名",
        (Lang::En, Untitled) => "Untitled",
        (Lang::Zh, Modified) => "已修改",
        (Lang::En, Modified) => "Modified",
        (Lang::Zh, ReadOnly) => "只读",
        (Lang::En, ReadOnly) => "Read-only",
        (Lang::Zh, Words) => "字",
        (Lang::En, Words) => "words",
        (Lang::Zh, Chars) => "字符",
        (Lang::En, Chars) => "chars",
        (Lang::Zh, Zoom) => "缩放",
        (Lang::En, Zoom) => "Zoom",
        (Lang::Zh, LineCol) => "行",
        (Lang::En, LineCol) => "Ln",
        (Lang::Zh, Encoding) => "编码",
        (Lang::En, Encoding) => "Encoding",
        (Lang::Zh, LineEnding) => "换行",
        (Lang::En, LineEnding) => "EOL",
        (Lang::Zh, Format) => "格式",
        (Lang::En, Format) => "Format",
        (Lang::Zh, SelectionCount) => "处选区",
        (Lang::En, SelectionCount) => "selections",
        (Lang::Zh, ToggleSidebar) => "切换侧栏",
        (Lang::En, ToggleSidebar) => "Toggle Sidebar",
        (Lang::Zh, ToggleLang) => "切换语言",
        (Lang::En, ToggleLang) => "Toggle Language",
        (Lang::Zh, CommandPalette) => "命令面板",
        (Lang::En, CommandPalette) => "Command Palette",
        (Lang::Zh, CommandHint) => "输入命令名或快捷键…",
        (Lang::En, CommandHint) => "Type a command…",
        (Lang::Zh, NoResults) => "没有匹配的命令",
        (Lang::En, NoResults) => "No matching command",
        (Lang::Zh, SidebarEmpty) => "未命名文件",
        (Lang::En, SidebarEmpty) => "Untitled file",
        (Lang::Zh, Welcome) => "开始写点什么",
        (Lang::En, Welcome) => "Start typing",
        (Lang::Zh, RenderMode) => "显示档位",
        (Lang::En, RenderMode) => "Render mode",
        (Lang::Zh, RenderHidden) => "不显示标记",
        (Lang::En, RenderHidden) => "Hide markers",
                (Lang::Zh, RenderAll) => "全部显示",
        (Lang::En, RenderAll) => "Show all markers",
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    /// G-27/G-30：首选项选 English 要能写进 config.json，重启要能读回来。
    #[test]
    fn lang_config_round_trips() {
        for (s, l) in [
            ("zh", Lang::Zh),
            ("en", Lang::En),
            ("zh-CN", Lang::Zh),
            ("en-US", Lang::En),
            (" EN ", Lang::En),
        ] {
            assert_eq!(Lang::from_config(s), Some(l), "from_config({s:?})");
        }
        assert_eq!(Lang::from_config(""), None);
        assert_eq!(Lang::from_config("fr"), None);
        assert_eq!(Lang::Zh.as_config(), "zh");
        assert_eq!(Lang::En.as_config(), "en");
    }
}
