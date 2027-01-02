# PLAN · orditex

> 一句话：本地优先的中文长文与小说写作工作台——Markdown 原稿 + 工程化管理 + 可脚本化 CLI。
>
> **当前正式版（v0.2.2，2026-12-30）**：标题栏双击最大化/还原修复、默认版心自动居中与可拖页边轮廓（小窗挤压保正文、回大窗恢复设定）、首选项「页边距」独立卡（自动居中开关/滑条/局部默认）、行号垂直居中、工具栏改标题可撤销与 `Ctrl+1`–`Ctrl+6` 标题快捷键。全工作区 `--locked` 测试 **1854 passed / 0 failed**，`orditex-gui` **992 passed / 0 failed**；GitHub Release v0.2.2 含 zip 与独立 orditex.exe 更新资产，哈希与下载见 [README](README.md#下载)。详见 [CHANGELOG.md](CHANGELOG.md) 与 [NOTES/2026-12-30-标题撤销与Ctrl快捷键及v0.2.2发布.md](NOTES/2026-12-30-标题撤销与Ctrl快捷键及v0.2.2发布.md)。
>
> **master 未发布后续（2026-12-30，本地提交，未推送/未发新版）**：默认上边距改为响应式——小窗（编辑区宽 <1200 pt，含 720 与 1044 日常窗）默认 0 pt，大窗（≥1200 pt，如 1280 窗/最大化/全屏）默认 35 pt，下边距仍 100 pt；`PageMargins.auto_top` 默认开启，手调上边距/上滑条后固定，只调下边距不冻结上边距。**重置按当前窗格取档**：`reset_page_margins` 在重置当下用当前编辑区尺寸计算整套该档默认并立即同步运行时与 config（小窗 top 0 / 大窗 top 35），修复「小窗点重置却写入/显示大窗 35」；`视图 → 重置页边距`、页边距卡「默认」、首选项底栏「恢复本页默认」三处统一。定向测试 `f57` 15 passed、`f51` 27 passed（合计 42，按要求未跑全量）。GitHub Release v0.2.2 与 `out/orditex-0.2.2-win64.zip` 仍是旧默认（上 44）的已发布资产，未覆盖；桌面 `D:\Desktop\orditex.exe` 已更新为本地新构建（8,723,968 B，SHA-256 `B9EE783D3A228FD54A94DC3A8B1E863E403301498C09CCAE8A92AF33C8DB309E`）。详见 `NOTES/2026-12-30-响应式默认上边距.md` 与 `NOTES/2026-12-30-重置页边距按窗格取档.md`。
>
> **同日随后修复当前行背景条**：普通编辑路径当前行高亮原用 `text_right - rect.left()`，随窗口变宽只铺到正文列右缘、右侧页边距露白；改为 `rect.width()` 横铺整个编辑区（与大文件路径一致），f57 新增 2560/1044/720 三档全宽回归测试，详见 `NOTES/2026-12-30-当前行背景条铺满.md`。
>
> **2026-12-31 搜狗输入法偶发卡顿缓解**：识别搜狗 16.x 的「只发 PROCESSKEY、无原生 IMM 组合」纯 TSF 模式后，停止每帧 `ImmGetCompositionString*` 轮询与光标移动时的 `ImmSet*Window` 调用（不再从 UI 线程反复进入搜狗进程内 DLL）；微软拼音等见过原生 `WM_IME_*` 的输入法保持原轮询路径。`update()` 增加 ≥300ms 异常帧日志 `%LOCALAPPDATA%\orditex\stall.log`。旧构建活跃输入 8 分钟外部采样未复现 UI 线程停顿，修复为消除风险点并留痕，需真机继续观察；release `2831DC80…` 已写到桌面，运行中的旧进程关闭重开才生效。详见 `NOTES/2026-12-31-搜狗TSF输入偶发卡顿.md`。
>
> **2026-12-31 微软拼音预编辑串行内占位**：用户换微软拼音后反馈行中间输入时拼音与后续文字重叠（截图）；普通/软换行行绘制把整行拆为「光标前正文原位＋预编辑串占宽虚线＋后续正文右移预编辑宽度」，光标放到拼音后，原始 galley/RowPaint 映射不变；新增 `f60_ime_preedit_inline` 形状位置回归（f44 24+f60 1=25 passed）。新增输入链路滚动诊断 `ime-input.log`（不记正文）。release `74EAE09C…` 写到桌面，运行中的旧进程关闭重开生效。详见 `NOTES/2026-12-31-微软拼音预编辑行内占位.md`。
>
> **2027-01-01 修复重命名/移动打开文档后的 WAL 基准冲突**：`retarget_open_docs` 改为经 `save_as_commit(新路径)` 把脏稿写到新路径并重新绑定新相对路径的 WAL key/锁；旧 io 有 `replay_err` 时把旧键 WAL 隔离到 `.orditex/wal/quarantine/`。新增 `f61_wal_retarget`（1 passed）、既有 `product_file_nav`+`product_archive_drag` 28 passed、`orditex-store wal::` 12 passed。用户真实草稿「临江市…」已从 session 快照恢复写入 `地点/临江市.md`（59 B，SHA-256 `D81287EA…`），新构建 `B9B82977…` 已上桌面并重新打开工程。详见 `NOTES/2027-01-01-重命名移动文档WAL改键与保存失败恢复.md`。
>
> **2027-01-01 Binder 文件夹拖拽**：文件夹可为拖动源——行中间放进目标文件夹、上/下边缘同级插前/后、空白根区移出、归档箱归档；禁止移入自身/子孙。`apply_drop` 移动整棵目录时同步 manifest 子树路径并 `retarget_open_docs` 迁移已打开文档/WAL/锁。新增 `f62_folder_drag` 真实拖拽回归（1 passed），同批定向 41 passed。release `CD76DE44…` 已写到桌面，旧运行进程关闭重开生效。详见 `NOTES/2027-01-01-文件夹拖拽移动与排序.md`。
>
> **2027-01-02 侧栏高亮跟随活动文档 + 重命名输入框 IME 退格守卫**：Binder 文档行/祖先文件夹/归档箱高亮由活动文档相对路径推导（`sidebar_row_selected`），单击文件夹只展开收起；新建未落盘临时标签清空选中且无残留高亮；切回已落盘标签恢复。非编辑器层统一在 `key_frame_begin` 前过滤 IME 组合/PROCESSKEY 接管的按键，搜狗拼音在侧栏重命名中按 Backspace 不再删除已提交文字，普通 Backspace 照常。新增 `f63_sidebar_selection_ime` 2 passed；定向批次 95 passed。release `43DF7AEF…` 已写到桌面，旧运行进程关闭重开生效。详见 `NOTES/2027-01-02-侧栏选中跟随活动文档与重命名IME退格守卫.md`。
>
> **v0.2.1（2026-12-30）** 为上一正式版：可靠性/性能整改与 UI 精修，全量测试 1833 passed / 0 failed / 46 ignored，详见 CHANGELOG 与 `NOTES/2026-12-30-UI精修与版本历史统一.md`。
>
> **v0.2.0（2026-12-29）** 为上一正式版：1739 passed / 0 failed / 42 ignored（144 组），记录保留于 CHANGELOG。
>
> 入口：产品与下载看 [README.md](README.md)；用户看 [docs/USER_GUIDE.md](docs/USER_GUIDE.md)；CLI/Agent 看 [docs/AGENT_GUIDE.md](docs/AGENT_GUIDE.md)；版本变化看 [CHANGELOG.md](CHANGELOG.md)；设计总览看 [docs/README.md](docs/README.md)；第三方依赖与补丁看 [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md)。过程流水在 [NOTES/](NOTES/README.md)，旧版清单/蓝图/交接已移入 [docs/archive/](docs/archive/README.md)，不再代表当前状态。


> **2026-12-30 交接（未完成，待 Kimi Code 接手）**：用户报告「双击标题栏无法最大化」，并要求正文默认页边距 + 视图菜单「页边距轮廓」开关（开启后可拖轮廓调四边边距）。上一轮只做了调查与交接，**未改任何源码/测试**（HEAD `8520ac8`）；根因、修复方案、涉及代码与验收见 [NOTES/2026-12-30-handoff-双击最大化与页边距.md](NOTES/2026-12-30-handoff-双击最大化与页边距.md)。接手请从该文档开始；完成后补本文件与 NOTES。

下方里程碑与逐轮记录越靠后越新，保留为流水账。

> **2026-12-30 Kimi Code 实现完成，转 DSH 做真机 GUI 验收**：已完成标题栏「点击与拖拽分离 + `ViewportCommand::StartDrag`」修复（双击不再被原生模态循环吞 release）与默认四边页边距（88/80/36/32 pt、行号入左页边）+ `视图 → 页边轮廓 / 重置页边距` 可拖轮廓调节。`orditex-gui` 全量测试绿、不变量脚本过；私有桌面 `PostMessage` 因 `TrackMouseEvent`/`WM_MOUSELEAVE` 清空 `hover_pos` 不适合做真实双击验收，已转交 DSH 用其 GUI 测试插件在真实输入桌面验收并更新 `D:\Desktop\orditex.exe`。详见 [NOTES/2026-12-30-handoff2-DSH-GUI插件验收.md](NOTES/2026-12-30-handoff2-DSH-GUI插件验收.md)。

> **2026-12-30 DSH 二轮（页边距模型重写 + 行号居中）已完成代码与测试，待用户决定是否替换桌面 exe**：拆解 Typora 1.14 版心 CSS 并用本机实测像素验证后，用 Rust 重写为「默认正文自动居中（目标正文宽 800/964/1140 断点、最低侧留白 30、上 44/下 100）+ 手动固定边距空间不足才向内挤压保正文版心并保留最低边距（配置设定不被小窗覆盖、回大窗自动恢复）」；行号改为与该行可见字形墨迹中心垂直居中；首选项「字体与字号 → 页边距」新增独立设置卡（自动居中开关 + 四边滑条 + 本卡专属「默认」局部复位）；界面无任何 `Typora` 字样。`orditex-gui` **986 passed / 0 failed**、不变量全过，release 已构建（SHA-256 `f02368b9…`）并同步 `out/orditex-margin-titlebar-test/`；**`D:\Desktop\orditex.exe` 仍为官方 v0.2.1 未替换**，版本号仍 0.2.1、未 push。详见 [NOTES/2026-12-30-页边距版心模型与行号居中.md](NOTES/2026-12-30-页边距版心模型与行号居中.md)。

> 历史 WIP 标注（2026-12-29 补注）：里程碑表中的 WIP/待做标记是当时（主要是 2026-12-15）的状态快照，已经过时，不应当作当前待办。旧表提到的大纲入口已按作者决定撤下，当前顶栏是「正文｜卡片」；不要依据旧表恢复已撤功能。历史流水保留，不删除。

## 里程碑

| 阶段 | 内容 | 状态 |
|---|---|---|
| 基础 P0–P10 | 契约 / 缓冲区 / 语法 / 存储（WAL·快照·锁·编码·冲突）/ 索引 / 转换器 / CLI 42 命令 / 外壳 / 编辑区 / 侧栏 / 打包 | ✅ 完成 |
| UI 验收轮 UI-01..57 | 控件逐项真机验收 + 界面修复（明细：`docs/archive/25-总待办与分工-历史台账-2026-12-15.md`） | ✅ 完成（12-14 / 12-15） |
| 文档精简 + 蓝图 | 文档归档；`00`/`25`/`40` 精简重写；新建 41 功能蓝图、42 UI 设计系统；refs 收 ui-ux-pro-max-skill | ✅ 完成（12-15） |
| **阶段 1** | 写作手感 + 图片闭环（F-01..F-15） | ✅ 完成（12-15）：F-01..F-06、F-10..F-15（小尾巴见 25：F-04 无 diff 预览/自动快照、F-05 无开关等） |
| **阶段 2** | 工程模式专属（F-20..F-31） | ✅ **12/12 完成**：F-20 版本历史 ✅、F-21 成稿 Compile 引擎+CLI ✅（**GUI「成稿」入口待接**）、F-22 元数据/检查器 ✅、F-23 卡片与大纲 ✅（P3c 已归位中栏）、F-24 回收站+归档还原 ✅（P3b 回收站已归位左栏）、F-25 写作目标与统计 ✅（P3a 底栏正中可点 + 详情弹窗）、F-26 全库替换 ✅、F-27 提及表 ✅、**F-28 工程体检/修复/备份/导入 ✅**（后端/CLI `e044825` + GUI `9a08186`）、F-29 合集连续预览 ✅（仍浮层，待 P3 归位中栏通读）、**F-30 保存搜索/收藏 ✅**（领域/GUI/CLI 全链）、F-31 模板欢迎页 ✅ |
| **阶段 3** | 泛用文档 + 差异化（F-40..F-46） | 🚧 部分：**F-41 断链体检后端 ✅**（`ba8af2b`，`link.broken` 只报告）；**F-41 GUI Ctrl+点击在途**（i1-focus，未完成）；F-40 脚注、F-43 全库查找增强、F-44 TSF 输入法、F-46 打印未开工；F-42 引用/分隔线、F-45 EPUB 导出待拍板 |
| 贯穿 | 轻量 / 内存预算 / 自动化 / git（F-50..F-56） | 🚧 **F-55 git 化起步 ✅**（基线 `0ba3738`，此后每批单独提交）；F-50 内存预算不变式、F-51 懒加载收口、F-52 冷读回归、F-53 键盘无障碍完整、F-54 真机自动化、F-56 STATUS 自动生成未做 |
| **设计语言（docs/43）** | 两态归位 + 四原色换肤 + 六条公理 + 自定义主题 | 🚧 **P0 方案 ✅、P1 四原色 ✅（默认宣纸·蓝黑，6 预设）**；**P2 墨色 kit ✅**（`ui/kit.rs` + 新四面板 + 旧四浮层全部迁移）；**P5 外观页 ✅**（`c4189f3`，`f43_appearance` 12）；**P3 归位部分完成**：✅ P3a 底栏统计正中常显可点（`756c2da`，`f43_statusbar` 11）、✅ P3b 回收站左栏 Binder 文件夹节点（`41ff389`，`f24_trash_ui` 33）、✅ P3c 卡片/大纲中栏 L2 视图 + 顶栏「正文\|卡片\|大纲」可见切换（`b5c7c90`，`f23_board` 19）；⬜ 余：F-20 历史/F-22 检查器→右侧 Inspector 分页、F-29 合集→中栏通读、稿纸态调家具收尾；**P4 无线条清扫 + 接触几何 ⬜ 待做** |
| **交互设计（docs/44）** | 焦点只有一个主人 + Esc 栈 + 三处可达 + 动作有回音 + 可撤销优先；I1 焦点与键盘门控 / I2 两态总开关 / I3 自绘面板键盘可达 / I4 反馈防错 / I5 快捷键三入口治理 | 🚧 **I1 ✅**（`ca32d02`，`KeyOwner`/`ModalLayer` 栈、帧级暂存仅主人回放、Esc 栈、IME 守卫、关闭归还焦点；`f44_focus` 10 条）；**I2–I5 ⬜ 待做**（I2 依赖 P3 余项；I3 复用 P2 kit 但面板级 Tab/方向键/焦点环未统一；I4/I5 未做） |

## v0.2.0 正式发布记录（2026-12-29；以下数字只对应发布基线）

- `cargo test --workspace` = **1739 passed / 0 failed / 42 ignored**（144 组）；`scripts/check-invariants.ps1` exit 0。
- release：`orditex.exe` 8,660,480 B SHA-256 `ECEC8F5683A45D4CC3F0545BBF96A45168AEC5DDEA8E757100D1586B56047691`；`orditex-cli.exe` 3,097,600 B SHA-256 `EA866446DAA3502E6BE46B5EC1066A20F37B8F6AB02EA9CCF44A64C50CD4A0AD`。
- 交付包：`out/orditex-0.2.0-win64.zip` 5,845,787 B SHA-256 `817D4C77C1B785EF115674608220BAA7035C867D2E1DAE1AE8E1E139C894BD8E`；GitHub Release `v0.2.0` 同时上传 zip 与独立 `orditex.exe` 供应用内更新。
- 本轮已交付：按文件快照时间轴（文件夹层级、全库搜索、行内字/词级红绿差异、非空上下文、另存新文件/覆盖两种恢复、右键菜单）；手动检查更新与独立 exe 自替换；工程级与文件模式窗口几何；关于对话框改为读取真实版本/构建信息；版本号 0.1.2 → 0.2.0。

## v0.2.0 发布时的下一步 / 已知边界（历史记录）

- 等用户真机反馈：重点看时间轴右键菜单与行内差异渲染、另存为新文件后的标签与工程树、工程/文件模式窗口大小与最大化在真实桌面、多显示器下的恢复。
- 没有代码签名；更新为手动「检查更新…」，无静默自动更新。窗口布局只在「关闭时 → 保存会话和窗口布局」开启时恢复。
- 更多用户可见规则与边界以 [README.md](README.md)、[docs/USER_GUIDE.md](docs/USER_GUIDE.md) 为准；工程缓存、旧轮次中间产物已在 2026-12-29 清理，能重建的不再入库。

## 验收规矩（简版）

- `cargo test --workspace` 必须全绿；不放宽断言掩盖回归；发版前跑全量 + `scripts/check-invariants.ps1` + `scripts/package.ps1`，并在 NOTES/CHANGELOG/README 记录哈希。
- 纯逻辑进单元测试，UI 交互进 `tests/headless.rs` 或 harness 回归；真机只留无头测不了的。
- 每轮写 `NOTES/YYYY-MM-DD-<主题>.md`、更新本文件与相关文档；每批可验证改动单独提交，不 reset/revert 别人改动。


## 2026-12-25 · v0.1.1（前端：浮层层级）

- 合入 `projects/orditex-ui-refresh`：浮层统一投影、设置/关于/版本历史补模态遮罩、深色下遮罩/影子改黑、标题栏菜单换 surface 底 + 投影、侧栏标题省略号、滚动条静置变细、工具栏去装饰线。明细：`NOTES/2026-12-25-浮层层级与v0.1.1.md`、`docs/ui-refresh/REPORT.md`。
- 版本 0.1.0 → 0.1.1；`cargo test -p orditex-gui` 846 passed / 0 failed / 21 ignored；`scripts/package.ps1` → `out/orditex-0.1.1-win64.zip`（5.21 MB）。
- 已知既有问题（非本轮引入）：`orditex-cli` 的 `f25_stats_cli::empty_project_then_records_then_show_json_and_human` 失败。

---

## 2026-12-25 · v0.1.2（修复：自定义 / 用户预设的深色模式无效）

- 根因：自定义四色只存一组 spec、`Pal::derive` 不读 mode → 深浅两套色板相同。修复：`theme::custom_for_mode` 按四色朝向在反向模式下派生（纸墨互换、强调/警示提到 ≥4.5:1）；`refresh()` 对 custom 使用；`current_spec()` 仍原样。
- 规格变更：自定义四色不再浅深共用一组原色；`tests/f43_theme.rs` 两处断言同步改写。记录：`NOTES/2026-12-25-v0.1.2-自定义预设深色模式修复.md`。
- `cargo test -p orditex-gui`：847 passed / 0 failed / 21 ignored。

## 2026-12-29 续作落地（时间轴统一 + 排版）

- **统一版本库**：`orditex_core::blocks` 提供 SHA-256 / LZ4 / CDC 分块原语；`orditex-store` 的 `ContentStore` + `HistoryStore` 负责工程级版本。自动保存写修订点，默认 5 分钟窗口（可配 1–1440 分钟）后首次保存升为自动大版本；手动快照总是新的大版本并重置计时；清理策略（容量、天数、最近 N 个自动版本、手动保护）可配置，字节计数为真实前后差值。
- **快照统一**：`SnapshotStore` 变为兼容门面，新写入全部进 `.orditex/history`（文档作用域版本，标签/ID/文本不变）；旧 `.orditex/snapshots` 在读取时校验迁移，损坏遗留原样保留；旧历史面板、CLI `snapshot.*`、替换/回滚、备份、体检继续工作；体检新增 `history.*` 只读检查；完整备份包含 `history/`。
- **分块收口**：删除未使用的 `orditex-store::chunk`；活跃大文件 `ChunkBuffer` 的脏分片改用共享 `pack_verified/unpack_verified`（魔数 + SHA-256 + LZ4，旧原始分片仍可读），其可变脏块仍不入 CAS。
- **快照时间轴 UI**：文件 → 快照时间轴；三栏（文档 / 列表或图形 / 与当前稿差异）、右键菜单、建快照、还原工程与覆盖当前稿及删除均二次确认；还原拒绝未保存工程修改并重载干净标签、关闭失效标签；覆盖写入内存稿且 Ctrl+Z 可撤销。
- **排版**：基础字重六档合成加粗、行距、字距实时作用于编辑器常规/硬切/大文件路径与页内预览；Markdown 粗体叠加在基础字重上；行号与正文按同一字形基线对齐。字体页中英角色共享可选库，键入即筛。
- **验证**：`cargo test -q --workspace --offline --no-fail-fast` → 143 个测试结果汇总 **1702 passed / 0 failed / 40 ignored**，日志 `work/verify/testrun-20261229-workspace.log`。新增 `f51_typography_timeline.rs` 6 条无头验收；store 快照迁移/回溯/损坏测试与 core blocks 测试通过。
- **构建**：`cargo build --release -p orditex-gui -p orditex-cli --offline` 成功；`target/release/orditex.exe` 8,320,512 B SHA-256 `4297AF4F645F72397E6647470DF98A6FD9FEBF292CB875A7809833EC4E42FD6D`；`orditex-cli.exe` 3,089,408 B SHA-256 `A26B39173E5EA1C279DA50EF771333AF9335F09662A450710B96B70FC225DBC4`。正式 Release 仍是 v0.1.2；本轮未改版本号、未打 tag、未覆盖 `out` 正式包（发布待确认）。详录见 `NOTES/2026-12-29-时间轴统一与排版.md`。

## 2026-12-29 · 第二轮：量化字重、中英间距分离、设置分块与并行查找

- **字重连续数值化**：`font_weight` 400–900 整数连续可调（默认 400），首选项改为数值滑杆；`Typography` 在六档锚点间线性插值合成半径，中间值不再吸附整百。Markdown 粗体仍在其上叠加。
- **字距/词距按语言分离**：新增 `cjk_letter_spacing`（旧 `letter_spacing` serde 别名迁移）、`latin_letter_spacing`、`latin_word_spacing`。编辑器按脚本分类拆 LayoutJob 段：汉字/全角只吃中文字距；英文单词内部只吃英文字距；英文词间空格用 `[空格, U+200B]` 独立段只吃词距（零宽哨兵仅渲染层，源稿/复制不变）。绘制、逐字测量换行、光标/选区/查找命中/上下行/大文件与硬切路径同源；预览框复用同一 `layout_plain_text`。
- **字体下拉**：单击仅开列表并显示「双击输入」提示；**双击字段**进入输入筛选态，键入/粘贴/Backspace 实时过滤，Enter 采用。引入 `pinyin 0.11`（仅 plain 特性）：中文标签支持无声调全拼与拼音首字母，查询忽略空格/撇号，并为 Microsoft YaHei / SimSun / Source Han / Noto SC / Hanyi QiHei 等英文族名补常见拼音别名。纯拉丁字体在共享库预览中显示英文样例，不再显示缺字方框。中文与英文角色仍共用 `selectable_font_files()`。
- **首选项分块与默认**：`prefs_block` 圆角卡片（surface_2 + line_soft + RADIUS_CARD）用于字体页（字体 / 正文排版）、语言页（界面语言 / 启动与欢迎页 / 界面动效）、保存页（会话与自动保存 / 快照时间轴 · 仅工程）。每卡右上「默认」只复位本块；底栏「恢复默认」改为「恢复本页默认」（English: Reset page），只复位当前页全部参数并同步运行时（zoom/theme/motion/hot_exit）。移除全局一键清空式底栏复位；外观页只复位主题字段，不删除用户自存预设。
- **说明收敛与问号气泡**：时间轴的间隔/保护/清理长段落从界面移除，改入标题尾圆圈 `?` 的说明气泡；字重、英文字距、英文词距也各有 `?`。帮助按钮 22×22 圆圈六态（hover/pressed 淡墨、focus accent_wash+accent+focus bar、open accent_sel、TICK 动效、a11y「…说明」）；气泡与设置同纸面/圆角/描边/浮层阴影，QUICK 淡入+落位；点外/Esc 只关气泡，再 Esc 才关设置；中英文案分开。
- **并行查找**：`orditex-index::matcher::find_all` 对 ≥256 KiB 正文按 UTF-8 字符边界切块（每块≥64 KiB，最多16线程），每块只收起点属于自己区间的命中，跨块词由完整正文边界判断保证不漏不重，结果按块序合并与单线程逐元素一致。`Index::search` 对多候选、总字节≥256 KiB 的工程搜索按文档分片并行（内部单线程，避免嵌套过订阅），按候选原序合并与截断；单篇大文档走块级并行。索引批量读盘 `read_many` 原本已有线程池。替换写回仍保持逐文件原子提交/回滚顺序，不并行破坏事务性。
- **验证**：全量 `cargo test -q --workspace --offline --no-fail-fast` exit 0，143 测试结果合计 **1708 passed / 0 failed / 40 ignored**（日志 `work/verify/testrun-20261229-r2-workspace.log`）；`scripts/check-invariants.ps1` 全部通过（`work/verify/invariants-20261229-r2.log`）。f51 新增/更新覆盖：三套间距独立与词距哨兵、437/451/600 连续字重、serde 旧键迁移与清洗、双击才筛选、全拼 huawen 与首字母 hyqh 实机字体列表、分块默认互不牵连、页默认、气泡点外/Esc/英文、时间轴回归仍绿。matcher 实测（debug，本机多核）：`边界` 23.2ms→3.85ms，`alpha` 48.3ms→6.16ms；第二次 21.2→3.56ms、45.3→10.9ms。
- **构建**：release 重建成功，`orditex.exe` 8,576,000 B SHA-256 `8C391D6B3716BEE168BA98762072B352C27EA77BE26FEB7A62EDE842EA1505AC`；`orditex-cli.exe` 3,097,088 B SHA-256 `4A944AEF1CA15AE0CCC020E8B22538E6C34229CD5922DE26C9001666D2E8BFC0`。版本号仍 0.1.2，未打 tag/未覆盖正式发布包。
- **边界**：字重仍是合成描边且只支持 400–900（更细需真实 Light 字体面）；英文词距是「在原有空格宽度上额外增减 pt」，负值过大会受实际空格宽度限制；拼音取常用读音+常见别名，生僻多音字可能需改输汉字/文件名；并行阈值以下的小文档维持单线程以避免调度成本。
- 交付包：``out/orditex-20261229-r2-win64.zip` 5,799,913 B，SHA-256 `CAB96352B45E120AF7E3684393C1ABC17F63546716E6BFEF0A82B5098E2BE8FA`（只含两个 exe）。

## 2026-12-29 · 第三轮：界面收窄、真实输入框与轮廓级字重

- **分块只留两处**：只有「正文排版」与「快照时间轴 · 仅工程」使用设置卡；字体选择、界面语言/启动欢迎/动效、会话与自动保存全部恢复普通页面排布。只有这两块有各自的「默认」；底栏「恢复本页默认 / Reset page」仍整页恢复（含块内参数），外观页同样只复位本页主题参数。
- **滑条可见性**：根因是卡底 `surface_2` 与 egui 滑条轨道 `widgets.inactive.bg_fill` 同色。`prefs_block` 内部把静止控件底色按主题向墨色混合（bg_fill 24%、weak_bg_fill 8%、line_strong 描边），轨道/按钮/勾选框在深浅主题下均清晰；非块页面维持原主题色。
- **问号**：改成无圆圈的普通 `?`，静止仅 ink_faint；hover/pressed 淡墨底、focus accent_wash+accent+左缘条、open accent 字色，仍保留 TICK 过渡/可点手型/a11y。字重、英文字距、英文词距的问号移到滑条及数值之后；时间轴问号仍在块标题尾部。气泡样式/点外关闭/Esc 行为不变。
- **字体筛选真正可输入**：双击后在字段内部放真正 `egui::TextEdit`（id `font_filter_input`）并 `request_focus`，`ctx.wants_keyboard_input()` 为真，winit 才会送字符/粘贴/输入法与 IME 组合；不再手工猜 `ctx.input.events`。关闭/采用时主动归还焦点。拼音筛选仍支持全拼/首字母；另把中文输入法上屏的汉字（如「微软」）也转拼音匹配英文注册族名 Microsoft YaHei。
- **字重渲染重做（解决糊成一坨）**：根因是旧算法叠画 4 遍亚像素字形、重复抗锯齿 alpha 累加。调研上游 [emilk/egui#9012](https://github.com/emilk/egui/issues/9012) 与 epaint 0.38 的轮廓描边方案后，将 epaint 0.29.1 本地 vendor 到 `vendor/epaint`（`vendor/epaint/ORDITEX-PATCH.md`（该本地 vendor 与补丁已在第五轮移除））：`FontData::embolden` 控制字形覆盖位图做一次形态学圆盘膨胀（多圈 16 方向亚像素采样取 max），生成单一干净抗锯齿 mask 再写入 atlas；单次采样、无重复 overdraw，advance/行高不变；400 走原始栅格路径。`fonts.rs` 按数值插值 `weight_embolden` 登记 `body` 与 `body-bold`（基础+粗体叠加封顶），字重改变时重建字体；Markdown 粗体切 `body-bold`，正文入口只画一遍 galley。编辑器/预览/硬切/大文件均走新字重。
- **验证**：全量 workspace exit 0，143 结果合计 **1708 passed / 0 failed / 40 ignored**（`work/verify/testrun-20261229-r3-workspace.log`）；invariants 全过（`work/verify/invariants-20261229-r3.log`）。f51 新测试断言：粗体仅 1 个 Text 绘制且族为 `body-bold`；对 48px「重」字统计 atlas 覆盖量，400<437<451<600<700<900 连续增长；body-bold 墨量明显高于 body；覆盖值不超 1、边缘保留柔和抗锯齿梯度；双击后 `wants_keyboard_input()` 为真且真实 TextEdit 接收合成文本/退格。修复了 f51 测试因 help a11y 回调重入 data 锁造成的卡死。
- **产物**：release `orditex.exe` 8,574,464 B SHA-256 `6BF635AFFDFD2263E5E328D80F868754FAA2C3547D91C4D37CA79F2236EEB553`；`orditex-cli.exe` 3,097,088 B SHA-256 `4A944AEF1CA15AE0CCC020E8B22538E6C34229CD5922DE26C9001666D2E8BFC0`。交付包 `out/orditex-20261229-r3-win64.zip` 5,800,745 B SHA-256 `DE754090F229B2929CD212468843BDDABDF5CC9EA773FDE76569AD796D4BDC9F`。

## 2026-12-29 · 第四轮：真实粗体面、浮层置顶与方形滑条

- **字重改用真实粗体面（解决小字号汉字发糊）**：默认 Auto 字体在 `fonts.rs` 里把系统粗体面（Windows `msyhbd.ttc`）登记为 `orditex-bold`，`body-bold` 在基础 400 时直接首选真实粗体、无任何合成膨胀，一次 galley 绘制；基础字重 400–699 用常规面叠加极轻的平滑轮廓增量（上限 0.018em），700–900 切到真实粗体面并随数值略增轮廓；用户显式选择只有常规面的字体文件时才完全退回 vendor epaint 的单次平滑膨胀。预览、正文、硬切/大文件同源；MARKDOWN 粗体不再用旧的多遍叠画或小字号重膨胀。
- **字体筛选下拉真实可见（关键根因）**：设置面板本身是 `Order::Tooltip` 的 Area，而字体下拉此前同样是 Tooltip 层。egui 在同一 order 内按 Area 首次创建/置顶顺序绘制，面板经常压在子浮层上：无头测试 `all_text(out)` 能看到列表文字，但真实窗口里列表被设置卡完全盖住（用户「输入后没有下拉框」的真正原因）。诊断用 `ctx.layer_id_at(row.center())` 证明点击后顶层仍是 `prefs`；将 `font_menu_popup`、帮助气泡、外观拾色盘这些嵌套于设置面板的浮层改到 `Order::Debug`（高于父面板的 Tooltip）。修复后同一诊断在双击后与输入后都返回 popup 自己的层；f51 新增回归断言 `layer_at(center)==font_menu_popup`、过滤后 `华文中宋` 仍在最上层且 `Arial`/`Bookshelf` 实时消失。真实窗口截图为 `work/verify/r4-real-font-dropdown.png`。
- **方形滑条（kit::slider）**：自绘 6pt 高轨道 + 12×12 圆角 2 的方形手柄，**不画任何描边/阴影**；颜色与 `kit::switch` 同角色：未走过轨道取 `widgets.inactive.bg_fill`（普通页 `surface_2`，卡片内沿用向墨 24% 的可见令牌），已走过轨道 `accent`，手柄 `paper`；hover 只让空轨中性加深 7%，按下 accent 向 ink 混 12%，键盘焦点在轨道外垫 `accent_wash` 色块，禁用时轨道/强调色向纸退 55%、手柄向墨退 38%。交互支持点击轨道定位、按住拖动、步长量化、←/↓/→/↑/Home/End（指针按下即显式请求焦点），a11y `Role::Slider` 写 NumericValue/Min/Max/Step/Orientation。首选项 11 条 egui 原生滑杆全部替换：正文字号、基础字重、行距、中文字距、英文字距、英文词距、自动保存间隔、时间轴自动大版本间隔/容量上限/保留天数/最近版本数；`prefs.rs` 中不再有 `egui::Slider::new`。
- **文档**：`docs/USER_GUIDE.md` 更新分块/问号/方形滑条/真实粗体优先说明；`vendor/epaint/ORDITEX-PATCH.md` 曾标注为无粗体面时的退化路径（该目录已在第五轮移除）。
- **验证**：全量 `cargo test -q --workspace --offline --no-fail-fast` exit 0，143 个结果合计 **1711 passed / 0 failed / 40 ignored**（`work/verify/testrun-20261229-r4-workspace.log`）；`scripts/check-invariants.ps1` 全过（`work/verify/invariants-20261229-r4.log`）。f43_kit 新增 `square_slider_...`：断言静止/悬停/禁用配色、12×12 圆角 2 的 paper 方形手柄、区域内所有 RectShape stroke 宽度为 0、点击 42%→40、拖动 26%→30、方向键/Home/End、点击后确实获得键盘焦点、accesskit 数值/范围/步长；f51 新增顶层浮层回归与方形滑条外观断言，并更新字重帮助文案断言为真实粗体优先/轮廓回退的新机制。真实窗口（release exe）截图 `work/verify/r4-real-typography.png` 确认方形无描边滑条、主题 accent/纸色与清晰的真实粗体预览；`r4-real-font-dropdown.png` 确认点击后字体列表显示在设置面板上方（此前被面板遮住）。
- **产物**：release `orditex.exe` 8,570,368 B SHA-256 `ECF56855E164587BBA82A8199F753F5049FA90C31C3EC61B44EDF4AFA40BC6A4`；`orditex-cli.exe` 3,097,088 B SHA-256 `4A944AEF1CA15AE0CCC020E8B22538E6C34229CD5922DE26C9001666D2E8BFC0`。交付包 `out/orditex-20261229-r4-win64.zip` 5,798,530 B，SHA-256 `726B7D900EDCC4773B9266F5ECBBF6A398436CC649758E45E4A7EDAEBCF7AA73`（只含两个 exe）。
## 2026-12-29 · 第五轮：真实字重档位与输入法回车守卫
- 移除 vendor/epaint 与 epaint patch（回到官方 0.29.1），彻底去掉位图膨胀；用 ttf-parser 读取真实家族字重面（默认雅黑 290/400/700），body / body-bold / bold 只切换真实 face；新增 kit::stepped_slider 多档滑条（无描边方钮、刻度、只在真实档位间移动），配置 font_weight 吸附最近真实档（100..900）。
- 非编辑器 Layer 在 key_frame_begin 前统一剔除输入法提交期的 Enter（覆盖 Commit/Text/VK_PROCESSKEY 三路径，一次性消费，下一次真实 Enter 正常）；组合期 Esc 同样防误关（组合结束后第一下 Esc 不吞）。全量 1716 passed / 0 failed / 40 ignored，invariants 全过。
- 包 out/orditex-20261229-r5-win64.zip（5,808,324 B，SHA-256 C8F53D56C819EE5AE487E8AD094218B86159E8DFE3AE6096DBC755F5C2240C8F）；详见 NOTES/2026-12-29-第五轮-真实字重档位与输入法回车守卫.md。

## 2026-12-29 · 第六轮：检查更新（手动、无自动更新）与侧栏目录修复
- 新增「检查更新…」（Orditex 菜单 + 命令面板 Ctrl+K）：模态弹窗显示当前版本 v0.1.2 与查询状态；WinINet 后台查询 GitHub releases/latest（严格手动触发、启动不检查、无自动下载/安装/替换）。有新版本时「下载更新包」（另存为→.part 完整下载→原子改名 zip，不解压不运行）与「到项目地址下载」（ShellExecuteW 打开 Releases 页）；失败可重读、可重新检查。
- 文件模式侧栏页签改为「文件 | 目录」（目录在右，仅当前文档有标题时显示；工程模式保持「工程 | 文件」）；Document::from_path 两个分支都填 toc；新增 sync_active_toc 用 DocBuffer::version() 在切标签/编辑后实时同步目录。
- 全量 1723 passed / 0 failed / 42 ignored，invariants 全过；真机验证弹窗与联网状态（work/verify/r6-real-update-*.png）。包 out/orditex-20261229-r6-win64.zip 5826039 B SHA-256 8B2DFA0AAFC81F12F474D5768D2D3031E0821F2313134D0F7DF33B5ED3660FEC。

## 2026-12-29 · 第七轮：更新 exe 独立通道
- 检查更新三选项：更新 exe（下载 release 独立上传的 orditex.exe → PE/大小校验 → .new 暂存 → 临时助手等退出后 MoveFileExW 替换并重启）、获取完整包（ZIP 另存为）、到项目地址下载。zip-only 版本隐藏更新 exe 并提示；有未保存修改时禁用。
- 全量 1725 passed / 0 failed / 42 ignored，invariants 全过；orditex.exe SHA-256 557CBA0B8A84B1C348518A809839DE7CB82E0ABD77B8D090CF40DAE86CBEF355；包 out/orditex-20261229-r7-win64.zip 5,833,230 B SHA-256 0FC89535DB9C7C2A3EA1DB92AF4A5E5B8BF4010AAC13903BE3C65AC0CEC1D7FD。

## 2026-12-29 · 第八轮：按文件快照时间轴（双栏、无大版本、层级树、全库搜索）
- 存储：file_snapshots/create_file_snapshot/restore_file/managed_docs；按文件内容寻址快照，自动去重，手动拍当前内存稿，新快照不再设 major；恢复只写该文件并先留保护快照。保存钩子改用按文件自动快照。
- 界面重写：ModalLayer::Timeline、固定居中不可拖弹窗、双栏、左栏文件夹层级全部展开；单击内联改动块（截断 …、不连续标注未改动行数）、双击完整详情；全局搜索文件名/文件夹/时间/修改内容并缓存。入口移到工程菜单，命令面板登记；移除自动大版本间隔设置。
- 全量 1732 passed / 0 failed / 42 ignored，invariants 全过；包 out/orditex-20261229-r8-win64.zip 5,832,954 B SHA-256 92BC071467F00372FC3AE13AB576726E6539C4697038C22B7D1A41B27C8A1E05；orditex.exe SHA-256 1582617EF86B47F488AAAB16AE723913A1DA1305CD5C9194F0E397257BCEBA05。

## 2026-12-29 · 第九轮：时间轴反馈修复与工程窗口几何
- 时间轴：改动块带旧/新行号、块范围与上下文；恢复支持另存为新文件/覆盖原文件；快照行、文档行、空白区右键菜单；文案按 docs/42 收敛；首选项改名快照容量上限/保留时间/保留数量。
- 工程级主窗口几何随 workspace.json 保存，在「保存会话和窗口布局」下打开工程时恢复；文件模式不保存不恢复。
- 验证：1736 passed / 0 failed / 42 ignored，invariants 全过；out/orditex-20261229-r9-win64.zip 5,843,416 B SHA-256 4EC9A36B05F4BC7F981157DCED7FCC24AEA21C7002A1977CC988D1EFDCE9890D。

## 2026-12-29 · 第十轮：行内字级差异与上下文去空行
- 替换行合成一行：红底红字删除线显示删掉的片段、绿底绿字显示新增片段；上下文只显示非空行；单测+界面回归同步；1739 passed；交付 r10 包。

## 2026-12-29 · v0.2.0：关于页、文件模式窗口几何、项目整理与发布
- 关于页读取真实版本/rustc/target；版本升至 0.2.0；文件模式全局窗口几何写入 config.json（与工程各自 workspace.json 分离）；CHANGELOG 与文档归档重排；缓存与旧中间产物清理；全量 1739 通过；GitHub 推送与 Release v0.2.0。
