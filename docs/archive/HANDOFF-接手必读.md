> 归档（2026-12-15）：历史资料，**默认不读**；当前入口见 [docs/40-最终交接.md](../40-最终交接.md)。
>
# 交接：给下一个会话（2026-12-13 收尾）

> 先读这份，再看 `docs/25-总待办与分工.md`（唯一总账）。**不要去翻 NOTES 找状态**，状态只认 25。
>
> **2026-12-14 更新**：§十 那 68 条已经 **全部修完（68/68）**；
> 每条的用例名见 `NOTES/2026-12-14-用例映射表.md`，真机项的操作步骤见 `NOTES/2026-12-14-真机待验清单.md`。

## 0. 一句话现状

Windows 单机 Markdown 写作器，8 个 crate、约 4 万行 Rust、**835 个测试全绿**、
`out\orditex-0.1.0-win64.zip` **4.88 MB**（GUI exe 8.01 MB + CLI 1.97 MB）。

> **产品边界（2026-12-14 用户拍板）**：只做**纯文本编辑器**。代码块 / 表格 / 公式这三样
> 富渲染块已经**整体撤掉**（代码、依赖、用例一起删），细节见 `docs/25` 第九节。
> 别再自作主张加回来。

## 1. 怎么跑

```powershell
cd C:\Users\26811\orditex            # 本机当前路径（旧机器上是 D:\DeepSeekHarnessWork\projects\orditex）
cargo build --release -p orditex-gui        # exe：target\release\orditex.exe
cargo test --workspace                    # 835 项 / 69 个测试二进制，约 60–90 秒
powershell -ExecutionPolicy Bypass -File scripts\check-invariants.ps1
.\scripts\package.ps1                     # → out\orditex-0.1.0-win64.zip
.\out\orditex-0.1.0\orditex.exe --prefs       # 直接开首选项
```

**改一处不要立刻跑全套测试 + 打包**（用户明确要求）：攒一批再跑。

## 2. 下一件事（2026-12-13 第二轮交付后）

新一轮做完并归档在 `docs/25` **第八节**（C19 公式、小窗/大窗、真表格、多开内存第一刀）。
**下一轮按这个顺序**：

1. **多开窗口内存第二刀**：`SpellChecker` 惰性化、小窗跳过工程索引/目录扫描、CJK 字形按需。
   现状与实测数字见 `docs/25` 8.4（单窗 168 MB / 三窗 504 MB；改前是 252 / 751）。
2. **C18 PDF 页面位图**：调研已完（`work/pdf-proto/REPORT.md`），实现未做。照报告搬
   `windows 0.58` + `Data_Pdf`，`LoadFromStreamAsync` + `SHCreateMemStream` 路线，BMP 编码、3 页 LRU、
   单渲染线程；`orditex-convert` 里「没有文字层就报错」要改成「能看不能选」。
3. **表格打磨**：列宽自动重排（B14）、列宽拖拽。
4. 其余见 `docs/25` 的待办表。

## 3. 上一轮做完的（都在 `docs/25` 标了 ✅；本轮见第八节）

菜单重组（`orditex | 文件 | 编辑 | 视图`，删帮助、去中英徽章、语言进首选项）、
弹层统一风格（无框线 / surface 底 / 右上角 × / 动作是文字+莫兰迪下横条）、
工具栏（单行，标签栏下方、不越过侧栏；视图可开关；按钮有 tooltip；`←/→` 撤销重做）、
欢迎页（不显示标签栏与工具栏；可在首选项开关）、
侧栏（可拖宽、悬浮把手、返回上级/下级、只显示文档类文件、目录跟着标签页）、
输入法（微软拼音组合串可读并自绘；搜狗由它自己画）、
只读打开 pdf/epub（分页、PgUp/PgDn、状态栏「只读 第 x/y 页」、无文本层明确拒绝 OCR）、
docx（导入为 md 可编辑、保存/导出用原 docx 当 reference 模板）、
标签拖出窗口（轻量方案：存盘/草稿 + 新进程 `--allow-multi`）、
字体（首选项可选系统字体，CJK 优先微软雅黑）、
panic 落盘（`%LOCALAPPDATA%\orditex\panic.log`）、
换主题不再把窗口缩成 16×16（`set_theme` 只改 DWM 边框色，不重设窗口样式）。

## 4. 踩过的坑（照着躲）

1. **不要主动调 `ImmAssociateContextEx`**：会把 winit 建好的 IME 上下文重置，拼音永远读不到。
2. **不要在运行中调 `win::polish()`**：重设 `GWL_STYLE` 会把窗口缩成 16×16（切主题"崩溃"的真相）。
3. **不要用 `SidePanel::resizable(true)` 做侧栏宽度**：`available_width()` 会扣边距，正文 x 漂几像素，
   headless 的点击用例会点到隔壁字符。自己用 6px 抓条改 `sidebar_w`。
4. **侧栏把手在 Tooltip 层**：下拉菜单/确认窗打开时必须不画，否则盖住菜单右半边。
5. **按钮图标别用少见字形**（`↶ ↷ ▾ 🔗 ▤ ❝`）—— 微软雅黑没有，真机上是方框。用矢量画或 `← →`。
6. **自动配对/自绘预编辑串/工具栏这类"帮系统一个忙"的改动**都要真机验，别信单元测试。
7. 中文文本写文件时注意 **BOM 与 GBK**：PowerShell 5 的 `Set-Content -Encoding UTF8` 会带 BOM，
   配置读入要吞 BOM（已有处理）；Python 读写一律 `encoding="utf-8"`。

## 5. 工具与配方

- laptop（真机验收）：`C:\Temp\orditex-test\`，配方在 `work/env/laptop/README.md`；
  本机起 HTTP：`python -m http.server 8931 --bind 0.0.0.0 --directory <abs target\release>`，
  laptop：`Invoke-WebRequest http://192.168.5.14:8931/orditex.exe -OutFile ...`。
- **所有需要键鼠/抢焦点的验证都在 laptop 上做**，不要动用户的桌面。
- laptop 上 egui 空闲不重绘，hover 截图不可靠；点击用 `mcp__laptop__hd_click`（会先激活窗口）。
- DPI：窗口 1280×800 物理、DPI 144（150%）；截图里的坐标 ≈ 物理客户区坐标。

## 6. 还没做（按优先级，详见 docs/25 第八节 + 待办表）

C17 标签拖动动画（无限横拖 + 挤让）｜C19 公式渲染（上面）｜C18 PDF 页面位图（`Windows.Data.Pdf`，零依赖，不做 OCR）
｜链接点击跳浏览器｜表格网格插入器 + 真实表格渲染｜列表回车续写不跳出｜"插入"菜单（代码块/公式块）
｜标签栏开关（关掉→开新窗口，建议走同进程 viewport 而不是新进程）
