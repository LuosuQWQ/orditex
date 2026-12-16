<div align="center">
<img src="assets/orditex-icon-256.png" width="112" alt="Orditex 图标">
<h1>Orditex</h1>
<p><strong>把灵感写成书，把书当成工程。</strong><br>
面向中文长文与小说创作的本地优先写作工作台。Rust + egui 原生 Windows 桌面应用，不依赖 Electron / WebView。</p>
<p>
<a href="#下载"><b>下载 v0.1.0</b></a> ·
<a href="docs/USER_GUIDE.md">使用指南</a> ·
<a href="docs/AGENT_GUIDE.md">Agent / CLI 文档</a> ·
<a href="https://github.com/LuosuQWQ/orditex/releases">发布记录</a>
</p>
</div>

---

## 为什么是 Orditex

大多数笔记软件适合记下三行灵感，却不擅长陪着你把三十万字写完。Orditex 把两种工作状态分开，又让它们共享同一套干净的纯文本：

- **文件模式**：打开一篇普通 `.md` / `.txt`，就是纸和笔。默认是一扇 `720 × 900` 的纵向窗口，像一页竖放的手稿，而不是一张横向便签。
- **工程模式**：长篇创作需要书的结构。Binder 树管理卷、章、设定与资料，归档、版本快照、全库搜索、成稿编译和工程体检都在这里。

你的原稿始终是可读的 Markdown 纯文本；工程能力放在工程自己的 `.orditex/` 元数据目录里，不锁进专有数据库。

## 界面一览

### 工程写作 · 暖纸主题

Binder、正文、原生标题栏与底栏统计在同一张纸上。行内标记只在你需要时露出。

![Orditex 工程模式暖纸编辑器：左侧 Binder、顶部正文与卡片切换、正文显示第一章标题和段落](docs/images/editor-light.png)

### 卡片视图 · 平铺、收藏与星标

卡片和正文编辑器同级：切到卡片后不再占据一层弹窗，没有多余的关闭 × 与标签栏。可以平铺全部文档，也可以按文件夹逐级进入；右键收藏或取消，`Alt + 左键` 一键切换，右上角星标标记收藏。

![Orditex 卡片视图：顶部平铺与文件夹、全部与仅收藏胶囊，8张章节卡片；第一章与第五章右上角有星标](docs/images/cards-light.png)

### 墨色主题

想要夜里写稿，可以在暖纸与墨色之间切换，也可以保存自己的四色主题预设。

![Orditex 深色墨色主题的工程编辑器，正文为第四章 纸飞机](docs/images/editor-dark.png)

> 截图来自实际运行的 Orditex，示例小说《山海邮局》为演示虚构内容。

## 下载

**最新正式版：[v0.1.0 · orditex-0.1.0-win64.zip](https://github.com/LuosuQWQ/orditex/releases/download/v0.1.0/orditex-0.1.0-win64.zip)**（约 4.58 MB）

| 平台 | 运行要求 | 包内容 |
|---|---|---|
| Windows 10 / 11 x64 | 普通桌面会话；无需管理员权限 | `orditex.exe`、`orditex-cli.exe` |

压缩包就是程序全体：**没有安装器，没有外部词表、脚本或运行库要带**。

1. 下载并解压到普通可写目录，例如 `D:\Apps\Orditex`。
2. 双击 `orditex.exe`。
3. 可选：把 `orditex-cli.exe` 所在目录加入 `PATH`，供终端或 AI Agent 使用。

校验（SHA-256）：

- `orditex-0.1.0-win64.zip`：`B3117853203E8D0188A13A9F48621CA28CB507158F855D0FBC6E9C98CFD8AE2A`
- `orditex.exe`: `CEE5366DB0C15F2745F00C10ED879197AF74E925426E98AF0B1ED9CC4DD650E3`
- `orditex-cli.exe`: `5E47306848A584C2444401D1BEB34432EA111B535ABD24673424984294BA6779`

当前构建**没有代码签名**。从网络下载后 Windows SmartScreen 可能提示未知发布者；确认来源与哈希后选择「更多信息 - 仍要运行」。仓库 Release 附件是官方来源。

## 能做什么

### 写得舒服

- 原生 egui 自绘正文，暖纸与墨色两套基调，中文字体与英文等宽字体调校；字体下拉的每个可见选项都以该字体自身渲染名称和中英文样例，正文选择即时生效。
- 隐藏标记 / 当前行显示 / 全部显示三档即时切换；粗体、斜体、删除线、引用、列表、表格、链接、图片等 Markdown 排版。
- 命令面板、可配置快捷键、打字机模式、查找替换、按词/行选择、段落移动。
- 三档动效偏好（关闭 / 轻柔 / 跟随系统），只动绘制层，不改变行高、列宽、光标和选区。
- 独立文件模式与工程模式，各自记住工具栏、行号、显示档位、打字机与拼写检查等视图偏好。

### 像工程一样管理长篇

- **Binder**：卷、章、设定、资料按真实目录与 Markdown 文件落地；支持拖拽排序、重命名、移动、归档。
- **归档**：文档与文件夹可拖入归档区；归档文档可拖回任意普通文件夹或根目录还原，可查看、搜索而不混入成稿。
- **版本历史**：写作自动留下快照，可按需创建、查看差异、恢复；写入前有校验，失败不静默吞稿。
- **全库搜索与项目内替换**：跨章节定位，结果带路径、行列、上下文。
- **导入导出**：Markdown / Word `.docx` / HTML / 纯文本；支持从 Word 导入并集成为工程文档。
- **工程体检与备份**：检查缺失、冲突与引用问题，导出工程备份。
- **拼接预览**：`Ctrl` 多选文稿，按点击顺序拼在一起预览或润色；只改其中一篇就只写回那一篇，原始 Markdown 不被拼接视图污染。
- **本地优先**：无需账户、无需联网、没有遥测。
- **工程工作现场**：自动把打开的标签、当前稿与光标/滚动位置、Binder 展开状态和侧栏宽度保存在工程自己的 `.orditex/workspace.json`，下次打开该工程恢复上次位置。右键任一标签或标签栏空白可「清空标签栏」；清空后仍是工程模式，显示带 `+` 的空白工作区，隐藏格式工具栏并在中央提示「双击创建文字」，不会退回欢迎页。工程模式的 `+`、双击空白编辑区、菜单新建等均与文件模式一致：先创建内存临时稿，关闭时询问是否保存；保存时不再选择位置，而是直接落盘到工程根目录的唯一 `未命名*.md`。只有侧栏底部的新建文件图标和右键「新建文件」仍立即在所选 Binder 位置落盘。

### 卡片工作流

- 卡片是正文同级的 L2 主视图，顶部「正文｜卡片」切换，不占独立弹窗，不显示标签栏。
- **平铺｜文件夹**：全部文档平铺，或把文件夹显示为卡片；单击文件夹进入下一级，面包屑与返回上级导航，支持多级目录、空文件夹。
- **全部｜仅收藏**：只留下收藏的文档；文件夹模式下只显示含收藏后代的文件夹。
- **收藏**：右键文档卡选择收藏 / 取消收藏；`Alt + 左键` 来回切换，不打开正文。星标绘于卡片右上角，收藏按工程保存在 `.orditex/favorites.json`，重命名或移动后自动跟随。
- 同目录卡片可拖拽调序、前移、后移、撤销；双击或 Enter 打开文档。

### 外观与输入

- 主题预设库：内置预设可隐藏与恢复；自定义四色可保存为命名预设；活动预设删除后自动回退。
- 支持输入法组合输入、候选窗定位、中文界面与英文界面切换。
- 原生标题栏拖动、最大化、全屏与 Windows Snap。

### 不想要痕迹时

设置会保存在 `%LOCALAPPDATA%\orditex`，项目元数据、历史和草稿在对应 `.orditex/` 中，会话恢复因此可靠。

准备彻底移除时，在 Orditex 应用菜单选择 **「清空用户数据…」**：

- 弹窗确认后，清除应用数据、最近记录、界面缓存、已知工程/文稿旁的 `.orditex` 目录与诊断日志，并退出程序。
- **会永久删除这些 `.orditex` 中的版本历史、归档、回收站和未保存草稿**；你保存的原始 `.md` / `.txt` / `.docx` 文稿不会被删除。需要保留时可先使用备份功能。
- 清空完成后删除两个 exe 即完全移除；程序不写系统服务，不留下后台进程。

## 命令行与文件关联

`orditex-cli.exe` 是给终端和 AI Agent 的入口。它直接操作文稿与工程，共 42 条分级命令：

```powershell
# 查看工程概况（JSON 适合程序/Agent 读取）
.\orditex-cli.exe proj.info .\我的小说.orditex --json

# 读取一篇正文与当前内容哈希
.\orditex-cli.exe doc.read "第一卷/第一章.md" --json

# 搜索全库
.\orditex-cli.exe search "灯塔" --root .\我的小说.orditex --json

# 列出命令与危险级别
.\orditex-cli.exe --help
```

命令分三级：**L0 只读**、**L1 可逆**（写前自动快照）、**L2 不可逆**（必须 `--expect-hash`、`--yes` 与强制快照）。完整工作流、退出码和 Agent 安全约定见 **[Agent / CLI 文档](docs/AGENT_GUIDE.md)**。

不需要安装器。若想让 Orditex 出现在 `.md` / `.markdown` 的「打开方式」里，使用主程序自带的当前用户注册：

```powershell
.\orditex.exe --install      # 等同 --register，仅写 HKCU，无需管理员
.\orditex.exe --uninstall    # 等同 --unregister，只移除本产品的关联项
```

## 从源码构建

需要 Windows、Rust 工具链与 Git。首次构建会从 crates.io 获取依赖。

```powershell
git clone https://github.com/LuosuQWQ/orditex.git
cd orditex
cargo test --workspace
cargo build --release -p orditex-gui -p orditex-cli
.\scripts\package.ps1       # 生成 out\orditex-0.1.0-win64.zip（只含两个 exe）
```

当前构建配置为 release 小体积优化：`opt-level = "z"`、fat LTO、单 codegen unit、`panic = "abort"`、strip symbols。主程序约 6.38 MiB，已内嵌词典。

## 仓库结构

| 路径 | 内容 |
|---|---|
| `crates/orditex-core` | 文本缓冲、光标、选区、编辑事务等不依赖 UI 的核心 |
| `crates/orditex-syntax` | Markdown 解析、渲染模式与高亮 |
| `crates/orditex-store` | 工程、文件格式、WAL、快照、锁、归档与体检 |
| `crates/orditex-index` | 搜索索引、保存的搜索与收藏 |
| `crates/orditex-convert` | docx / HTML / EPUB / 图片等转换 |
| `crates/orditex-spell` | 拼写检查与内嵌词表 |
| `crates/orditex-cli` | `orditex-cli.exe`，机器可调用的命令面 |
| `crates/orditex-gui` | `orditex.exe`，egui 桌面界面、输入法、主题与卡片 |
| `docs/` | 用户指南、Agent 文档与设计记录 |
| `assets/` | 应用图标源文件；运行时资源已编入 exe |
| `scripts/` | 打包、检查与无头截图工具 |

## 文档

- **[用户使用指南](docs/USER_GUIDE.md)** - 安装、两种模式、卡片、收藏、视图记忆、清空数据、常见问题。
- **[Agent / CLI 文档](docs/AGENT_GUIDE.md)** - 给 AI Agent 和自动化脚本的命令、风险分级、JSON、校验、锁定、工作流程。
- **[docs/README.md](docs/README.md)** - 文档地图与设计记录说明。

## 当前边界

- 仅支持 Windows 10/11 x64。项目处于 `0.1.0`，接口与工程格式仍可能演进。
- 未提供代码签名；SmartScreen 可能提示。没有自动更新器。
- 工程模式是 Orditex 自己的原生格式；其他写作软件（如 Scrivener）的工程需要先转换为 Orditex 工程。
- 文件夹模式的卡片只支持进入浏览，不支持把文档拖到文件夹卡上移动；跨目录移动请用侧栏。
- 「清空用户数据」是强操作，只清理当前程序已知的位置，不扫描全盘孤立工程；执行前请备份。
- 审计整改版修复了清空数据的重解析点越界删除、失败状态保留、WAL 损坏/空恢复/编码保护、退出确认、拼接保存与部分窗口和输入边界。跨多个来源文件或归档删除中途断电/强杀仍不保证全局事务；可编辑的脏拼接预览不自动持久化，请及时 Ctrl+S，重要工程先备份。
- 历史 `.lumen` 数据目录和旧格式工程不会自动迁移。

---

<p align="center"><sub>Orditex · 本地优先的中文写作工作台 · <a href="https://github.com/LuosuQWQ/orditex">github.com/LuosuQWQ/orditex</a></sub></p>
