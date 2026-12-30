<div align="center">
<img src="assets/orditex-icon-256.png" width="108" alt="Orditex 图标">

<h1>Orditex</h1>

<p><strong>把灵感写成书，把书当成工程。</strong></p>
<p>面向中文长文与小说创作的本地优先写作工作台。<br>
Rust + egui 原生 Windows 桌面应用，不依赖 Electron / WebView。</p>

<p>
<a href="https://github.com/LuosuQWQ/orditex/releases/tag/v0.2.2"><img src="https://img.shields.io/badge/下载-v0.2.2-2b2a28?style=for-the-badge&logo=windows&logoColor=white" alt="下载 Orditex v0.2.2"></a>
<a href="docs/SCREENSHOTS.md"><img src="https://img.shields.io/badge/界面画廊-实拍截图-cb815f?style=for-the-badge&logo=googlephotos&logoColor=white" alt="查看实际界面截图"></a>
<a href="docs/USER_GUIDE.md"><img src="https://img.shields.io/badge/文档-使用指南-6f8f72?style=for-the-badge&logo=readthedocs&logoColor=white" alt="阅读使用指南"></a>
<a href="docs/AGENT_GUIDE.md"><img src="https://img.shields.io/badge/CLI-Agent%20指南-b05a3c?style=for-the-badge&logo=gnometerminal&logoColor=white" alt="阅读 Agent 与 CLI 文档"></a>
</p>

<p>
<img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows11&logoColor=white" alt="Windows 10 / 11 x64">
<img src="https://img.shields.io/badge/Markdown-纯文本原稿-4d6b57?style=flat-square&logo=markdown&logoColor=white" alt="Markdown 纯文本原稿">
<img src="https://img.shields.io/badge/本地优先-无需账户·无遥测-8d6e63?style=flat-square&logo=shieldcheck&logoColor=white" alt="本地优先，无需账户，无遥测">
</p>
</div>

<a href="docs/SCREENSHOTS.md"><img src="docs/images/hero-banner.png" width="100%" alt="Orditex 界面主视觉：暖纸工程编辑器、墨色主题与卡片视图。点击查看完整实拍画廊"></a>

<p align="center"><sub>☝️ 主视觉里的窗口都来自实际运行的 Orditex · <a href="docs/SCREENSHOTS.md">进入界面画廊看原始截图 →</a></sub></p>

## ✨ 一眼看懂

| 📝 写得舒服 | 📚 当成工程 | 🗂️ 组织长篇 |
| --- | --- | --- |
| 暖纸与墨色主题、中英字体细调。隐藏标记 / 当前行 / 全量三档切换，行内只呈现你需要的 Markdown 标记。 | Binder 管理卷、章、设定与资料；归档、版本历史、全库搜索与替换、工程体检、备份都在同一个工作台。 | 卡片是正文同级的视图：平铺或按文件夹钻取，收藏星标、拖拽调序；长篇结构一眼可见。 |
| **纯文件模式**：打开 `.md` / `.txt` 就是一页安静的手稿，纵向小窗，零配置开写，不在文稿目录留下 `.orditex`。 | **工程模式**：纯文本原稿留在原处，历史、归档、草稿放进工程自己的 `.orditex/`，不锁进专有数据库。 | **恢复现场**：标签、光标位置、Binder 展开与侧栏宽度随工程记忆，下次坐回原处。 |
| **原生输入**：中文输入法组合、查找替换、命令面板、可配置快捷键与打字机模式。 | **多格式**：导入导出 Word / HTML / Markdown / 纯文本，支持成稿拼接预览与按来源写回。 | **Agent 友好**：`orditex-cli.exe` 提供 42 条分级命令与 JSON 输出，写操作带哈希校验与快照。 |

> **文件模式是纸，工程模式是书桌。** 需要安静时就打开一张纸，需要经营三十万字时就把书当成工程来管理。

---

> **版本口径（2026-12-30）**：本页下载链接、SHA-256 与功能说明对应正式发布 **v0.2.2**。界面画廊截图拍摄于 v0.2.0，部分面板界面已在后续版本精修，后续补新图；行为细节见 [用户指南](docs/USER_GUIDE.md) 与 [Agent / CLI 指南](docs/AGENT_GUIDE.md)，第三方依赖见 [第三方说明](docs/THIRD_PARTY.md)。

## 下载

**最新正式版：[v0.2.2 · orditex-0.2.2-win64.zip](https://github.com/LuosuQWQ/orditex/releases/download/v0.2.2/orditex-0.2.2-win64.zip)**（约 5.47 MB）

| 平台 | 运行要求 | 包内容 |
|---|---|---|
| Windows 10 / 11 x64 | 支持 DirectX 12 的显卡与驱动；无需管理员权限 | `orditex.exe`、`orditex-cli.exe` |

压缩包只含两个 exe：**没有安装器，不携带外部词表、脚本或资源文件**。界面使用 DirectX 12（wgpu）渲染；系统需要已安装 Microsoft Visual C++ 2015–2022 x64 运行库（`VCRUNTIME140.dll`，多数电脑随其他软件已有）。

1. 下载并解压到普通可写目录，例如 `D:\Apps\Orditex`。
2. 双击 `orditex.exe`。
3. 可选：把 `orditex-cli.exe` 所在目录加入 `PATH`，供终端或 AI Agent 使用。

校验（SHA-256）：

- `orditex-0.2.2-win64.zip`：`7851E025591941C313CE59288046F7771524BF20F6794C1F7BA6671DCE6C8211`
- `orditex.exe`: `BDE9E3593BF3135E3DD94DA6A2CA8CABE03FB55DA2E9D6A884283AD6194B627C`
- `orditex-cli.exe`: `AA47A6E2E33C9AE55EE8D27CD4EC9D0A95BDC3DCED6A7040E952C4C847F61104`

当前构建**没有代码签名**。从网络下载后 Windows SmartScreen 可能提示未知发布者；确认来源与哈希后选择「更多信息 - 仍要运行」。仓库 Release 附件是官方来源。

## 能做什么

### 写得舒服

- 原生 egui 自绘正文，暖纸与墨色两套基调。**字体**：中文角色与英文角色共用同一字体库、各自独立选择；**单击**选择框即可直接进入输入筛选，按名称、文件名、无声调全拼或拼音首字母实时筛选（如 `weiruanyahei` / `wryh` 找微软雅黑，`hyqh` 找汉仪旗黑），每个可见选项以该字体自身渲染名称和适配样例。**排版**：基础字重像字号一样是连续数值（400–900，400 为常规），行距 1.0–2.6 倍；**中文字距、英文字距、英文词距三套独立**——调中文字距不会拆散英文单词，调英文字距只动单词内部字母，英文词距只增减英文单词间空格，中文没有词距概念；均独立于 Markdown 的粗体与标题，实时作用于编辑器和页内预览。行号在左页边距内并与该行文字垂直居中对齐；`Ctrl+1`–`Ctrl+6` 快速设置/切换标题 1–6（同键切回正文），每次变更 `Ctrl+Z` 可撤。
- 隐藏标记 / 当前行显示 / 全部显示三档即时切换；粗体、斜体、删除线、引用、列表、表格、链接、图片等 Markdown 排版。
- 命令面板、可配置快捷键、打字机模式、查找替换、按词/行选择、段落移动。
- 三档动效偏好（关闭 / 轻柔 / 跟随系统），只动绘制层，不改变行高、列宽、光标和选区。
- **页边距、自动居中与页边轮廓**：默认正文版心自动居中（目标正文宽随窗口分档 800/964/1140 pt，左右留白对称且最低各 30 pt；上边距随编辑区宽度自动取值：小窗（编辑区宽 <1200 pt，如默认 720 窗、内宽 1044 的日常非最大化窗）0 pt，大窗（编辑区宽 ≥1200 pt，如 1280 宽窗、最大化/全屏）35 pt，下 100 pt），行号在左页边距内并与该行文字垂直居中。`视图 → 页边轮廓` 开启后可手拉四边轮廓实时调边距（数值气泡、不动光标、松手落盘、全局记忆，轮廓开关随文件/工程模式各记一套）；手动改左/右边距后进入固定数值边距，手动改上边距后固定为手调值（下边距手调不冻结上边距），窗口变窄放不下时优先保住正文版心大小、边距向内挤压并保留最低边距（回大窗/全屏恢复原设定）。首选项「字体与字号 → 页边距」独立卡片提供自动居中开关、四边滑条和本卡专属「默认」按钮（只复位页边距，不动字号/行距）；卡片「默认」、首选项底栏「恢复本页默认」与 `视图 → 重置页边距` 都按**当前编辑区尺寸**恢复该档整套默认（小窗得小窗数据 top 0 / 大窗得大窗数据 top 35），不会把小窗写成大窗默认。标题栏双击最大化/还原、拖动移动窗口均走系统原生行为。
- 独立文件模式与工程模式，各自记住工具栏、行号、页边轮廓开关、显示档位、打字机与拼写检查等视图偏好。

### 像工程一样管理长篇

- **Binder**：卷、章、设定、资料按真实目录与 Markdown 文件落地；支持拖拽排序、重命名、移动、归档。
- **归档**：文档与文件夹可拖入归档区；归档文档可拖回任意普通文件夹或根目录还原，可查看、搜索而不混入成稿。
- **版本历史**：按单个文件保存快照。工程文档保存时内容有变化自动记录一条自动快照，`工程 → 为当前文件建立快照` 可随时手动固定当前内容（含未保存修改）。`工程 → 版本历史…` 打开固定双栏视图：左栏按文件夹层级展开工程文档，右栏列出所选文件的快照（最新在上）；顶部可跨文件搜索文件名、文件夹、快照时间与修改内容。单击快照内联查看相对上一快照的改动块，双击看完整修订：块头写明原/现行号范围；被替换的行合成一行显示，删掉的片段红底红字加删除线、新增片段绿底绿字，上下文只显示有内容的行，不连续块之间标注未改动行数。恢复可选「另存为新文件」（原文件不动）或「覆盖原文件…」（二次确认并先留保护快照；未保存标签会阻止恢复）。快照行、文档行和空白处都有右键菜单。历史内容按 SHA-256 寻址、内容定义分块、LZ4 压缩并逐块校验；首选项可调快照容量上限、快照保留时间与保留数量，自动快照超过保留时间且已有保留数量的更新自动快照时清理，手动快照与保护点永不自动清理。
- **全库搜索与项目内替换**：跨章节定位，结果带路径、行列、上下文。
- **导入导出**：Markdown / Word `.docx` / HTML / 纯文本；支持从 Word 导入并集成为工程文档。
- **工程体检与备份**：检查缺失、冲突与引用问题，导出工程备份。
- **拼接预览**：`Ctrl` 多选文稿，按点击顺序拼在一起预览或润色；只改其中一篇就只写回那一篇，原始 Markdown 不被拼接视图污染。
- **本地优先**：无需账户、无需联网、没有遥测。
- **工程工作现场**：自动把打开的标签、当前稿与光标/滚动位置、Binder 展开状态和侧栏宽度保存在工程自己的 `.orditex/workspace.json`，下次打开该工程恢复上次位置。右键任一标签或标签栏空白可「清空标签栏」；清空后仍是工程模式，显示带 `+` 的空白工作区，隐藏格式工具栏并在中央提示「双击创建文字」，不会退回欢迎页。工程模式的 `+`、双击空白编辑区、菜单新建等均与文件模式一致：先创建内存临时稿，关闭时询问是否保存；保存时不再选择位置，而是直接落盘到工程根目录的唯一 `未命名*.md`。只有侧栏底部的新建文件图标和右键「新建文件」仍立即在所选 Binder 位置落盘。窗口大小、位置与最大化状态也按工程记住；文件模式则全局记住一份自己的窗口几何，打开任意文件都按它恢复。两者只在首选项「关闭时 → 保存会话和窗口布局」开启时保存与恢复。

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

设置、最近记录和纯文件模式的临时锁/恢复日志保存在 `%LOCALAPPDATA%\orditex`；工程元数据、历史与会话草稿在对应工程的 `.orditex/` 中，会话恢复因此可靠。

准备彻底移除时，在 Orditex 应用菜单选择 **「清空用户数据…」**：

- 弹窗确认后，清除应用数据、最近记录、界面缓存、已知工程/文稿旁的 `.orditex` 目录与诊断日志，并退出程序。
- **会永久删除这些 `.orditex` 中的版本历史、归档、回收站和未保存草稿，以及应用数据中的纯文件模式临时锁/恢复日志**；你保存的原始 `.md` / `.txt` / `.docx` 文稿不会被删除。需要保留时可先使用备份功能。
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

命令分三级：**L0 只读**、**L1 可逆**（写前自动快照）、**L2 不可逆**（通常必须 `--expect-hash`、`--yes` 与强制快照；多目标批量 `replace` 没有单一哈希，按 CLI 帮助只要求 `--yes` 并建议先 `--dry-run`，具体以各命令 `--help` 为准）。完整工作流、退出码和 Agent 安全约定见 **[Agent / CLI 文档](docs/AGENT_GUIDE.md)**。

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
.\scripts\package.ps1       # 生成 out\orditex-0.2.2-win64.zip（只含两个 exe）
```

当前构建配置为 release 小体积优化：`opt-level = "z"`、fat LTO、单 codegen unit、`panic = "abort"`、strip symbols。主程序约 8.26 MiB（含 wgpu/DirectX 12 图形栈），已内嵌词典。

> **构建与发布**：上面的构建/打包命令操作当前源码；`scripts/package.ps1` 会写入隔离 target 并生成 `out/orditex-<Cargo版本>-win64.zip`。当前正式版为 v0.2.2；若继续开发新改动，请另存正式包，避免同名 zip 被后续开发版覆盖。

## 仓库结构

| 路径 | 内容 |
|---|---|
| `crates/orditex-core` | 文本缓冲、光标、选区、编辑事务等不依赖 UI 的核心 |
| `crates/orditex-syntax` | Markdown 解析、渲染模式与高亮 |
| `crates/orditex-store` | 工程、文件格式、WAL、统一版本历史/快照、锁、归档与体检 |
| `crates/orditex-index` | 搜索索引、保存的搜索与收藏 |
| `crates/orditex-convert` | docx / HTML / EPUB / 图片等转换 |
| `crates/orditex-spell` | 拼写检查与内嵌词表 |
| `crates/orditex-cli` | `orditex-cli.exe`，机器可调用的命令面 |
| `crates/orditex-gui` | `orditex.exe`，egui 桌面界面、输入法、主题与卡片 |
| `docs/` | 用户指南、Agent 文档与设计记录 |
| `assets/` | 应用图标源文件；运行时资源已编入 exe |
| `scripts/` | 打包、检查与无头截图工具 |

## 文档

- **[界面画廊](docs/SCREENSHOTS.md)** - 实际运行的暖纸编辑器、卡片工作流与墨色主题原始截图。
- **[用户使用指南](docs/USER_GUIDE.md)** - 安装、两种模式、卡片、收藏、视图记忆、清空数据、常见问题。
- **[Agent / CLI 文档](docs/AGENT_GUIDE.md)** - 给 AI Agent 和自动化脚本的命令、风险分级、JSON、校验、锁定、工作流程。
- **[CHANGELOG.md](CHANGELOG.md)** - 各正式版的变化、修复与升级提示。
- **[docs/THIRD_PARTY.md](docs/THIRD_PARTY.md)** - 第三方 Rust 依赖、锁定版本、内嵌字体/词表与 `vendor/wgpu` 补丁范围的核对说明。
- **[docs/README.md](docs/README.md)** - 文档地图与设计记录说明。

## 行为说明（v0.2.1 起）

以下语义自 v0.2.1 起生效：

- **自动保存范围**：计时自动保存只写**主窗当前活动文稿**；主窗后台标签和拆出的独立窗口不按计时自动保存，依靠 WAL 保护（工程模式另有会话草稿）；未命名稿不会因自动保存生成文件。
- **文件模式不污染文稿目录**：独立文件仅把写锁与崩溃恢复日志放在 `%LOCALAPPDATA%\orditex\standalone\`，保存、放弃或正常关闭后自动清理；文稿目录不再生成 `.orditex`，也不再写文件模式会话草稿。工程模式仍在工程根 `.orditex`。
- **整书相对图片路径**：`compile` 的 Word / HTML 整书导出对相对图片采用**工程根优先，根目录没有时回退章节目录**；Markdown 合成结果保留原相对引用，不改写源稿。
- **保存保护**：未解决冲突的持久保护会阻止自动/普通写回；另存为绑定发起时的文档身份；撤销/重做、明确放弃与 WAL/会话草稿保持一致；拼接预览无法可靠归属时整批拒绝写回。

## 当前边界

- 仅支持 Windows 10/11 x64。项目处于 `0.2.2`，接口与工程格式仍可能演进。
- 未提供代码签名；SmartScreen 可能提示。没有静默自动更新：可在 Orditex 菜单手动「检查更新…」，有新版本时可更新 exe（下载校验后由助手在退出时替换）、获取完整包或到项目地址下载。
- 工程模式是 Orditex 自己的原生格式；其他写作软件（如 Scrivener）的工程需要先转换为 Orditex 工程。
- 文档卡可拖到另一张同文件夹文档卡调整顺序，也可拖到文件夹卡或侧栏文件夹移入该文件夹；跨工程移动仍请使用资源管理器。
- 「清空用户数据」是强操作，只清理当前程序已知的位置，不扫描全盘孤立工程；执行前请备份。
- v0.2.1 在上述可靠性整改基础上，补齐了拼接写回的章节归属、另存为目标绑定、撤销/放弃与恢复一致性、冲突草稿写回保护、只读/锁定写入保护等；测试覆盖 1833 项通过。跨多个来源文件或归档删除中途断电/强杀仍不保证全局事务；可编辑的脏拼接预览不自动持久化，请及时 Ctrl+S，重要工程先备份。
- 历史 `.lumen` 数据目录和旧格式工程不会自动迁移。

## 许可

本项目采用 [MIT License](LICENSE)，版权归 LuosuQWQ（2026）。

---

<p align="center"><sub>Orditex · 本地优先的中文写作工作台 · <a href="https://github.com/LuosuQWQ/orditex">github.com/LuosuQWQ/orditex</a></sub></p>
