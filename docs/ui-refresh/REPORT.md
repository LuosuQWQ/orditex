# Orditex 前端审美与交互改进 · 报告

日期：2026-12-25　基线：上游 `projects/orditex` HEAD `9673e96`　工作副本：`work/orditex`

## 一句话

这一轮只做一件事：**把 Orditex 的浮层重新分出层级**。纯纸色、零投影、部分没有遮罩的弹窗/面板/菜单/toast，统一成「面板有轻投影、模态有遮罩、菜单和 toast 有更近的投影、深色下影子是黑不是亮墨」；顺手修了三处一眼可见的粗糙：侧栏标题硬裁、滚动条过重、工具栏装饰线。

## 交付物

| 文件 | 说明 |
|---|---|
| `out/orditex-ui-refresh.patch` | 补丁：28 个文件，+128 / −76 行；对上游 `git apply --check` 通过 |
| `out/sheets/compare-*.png` | 6 张前后对比 / 放大细节图 |
| `out/sheets/after-a..e.png` | 改后 20 个场景的联系表 |
| `out/screenshots/before|after/` | 20 个场景的原始截图（1280×800，1×） |
| `out/tools/ui_tour.rs` | 截图驱动（新增示例，不在补丁内，可选） |
| `out/tools/patch-01-layers.mjs` | 可重放的补丁脚本（dry-run 在干净树上 39 处全部匹配） |

## 改了什么

### 1. 主题层（`theme.rs`）

- `scrim()`：浅色仍是墨 35% 淡膜；**深色改为纯黑 43%**——深色下墨是亮的，原来的遮罩会把背景提亮，浮层反而更分不开。
- `shadow()`：浅色仍是墨 18%；**深色改为纯黑 38%**——原来的影子在深色下是一圈光晕。egui 原生弹窗/窗口的 `window_shadow` / `popup_shadow` 取自它，一并受益。
- 新增 `floating_shadow()`（面板/对话框：y 偏移 8、模糊 28）与 `popover_shadow()`（菜单/toast/拖拽纸片：y 偏移 4、模糊 14），参数取自 docs/43 §10。

### 2. 控件层（`ui/kit.rs`）

- `paint_shadow(painter, rect, rounding, popover)`：给**自绘**浮层垫一层真投影（`Shadow::as_shape` 带模糊）。
- `modal_scrim(ctx, id, alpha)`：Foreground 层一整块可点遮罩，挡住下面正文的指针事件（项目里检查器/统计/体检早就这么做，这次抽成公用）。

### 3. 逐处修补

| 位置 | 改前 | 改后 |
|---|---|---|
| 设置（`ui/prefs.rs` 主面板及导入报告/快捷键/崩溃日志） | 纸色面板、无投影、无遮罩 | `floating_shadow` + 遮罩（只挡不关，保护未提交的四色草稿） |
| 外观页字体下拉、拾色浮层 | 假阴影 + 1px 描边；拾色层在 Foreground | 真投影、去描边；拾色层提到 Tooltip（在设置遮罩之上，点得到） |
| 版本历史（`ui/history.rs`） | 无投影、无遮罩，和正文叠字 | `floating_shadow` + 遮罩（点面板外关闭，与检查器/统计一致） |
| 关于（`ui/about.rs`） | 无投影、无遮罩 | 同上；遮罩只挡不关 |
| 检查器 / 统计 / 体检 / 替换 / 提及 / 合集 | 已有遮罩、无投影 | 补 `floating_shadow` |
| 查找条（`ui/findbar.rs`）、新建工程、清空数据 | 无投影或假阴影 | `floating_shadow`（清空数据顺带去 1px 描边） |
| 命令面板、工程搜索 | 各自写死 `from_black_alpha(40)` | 统一走 `theme::floating_shadow()`（深色不再是黑硬编码） |
| 标题栏菜单（`ui/titlebar.rs`） | `paper` 底、无投影，像浮在正文上的字 | `surface` 底 + `popover_shadow` |
| 工具栏样式菜单、编辑器右键菜单 | 无投影 | `popover_shadow` |
| 卡片右键菜单、侧栏右键菜单/危险确认、关窗确认、拼接确认 | 硬边假阴影 + 描边 | `paint_shadow`，去描边 |
| toast（`ui/toast.rs`） | 硬边假阴影 + 1px 边 | `paint_shadow(popover)`；**保留** 1px 边（项目规格钉住错误态 alert 细边） |
| 拖拽中的标签 / 侧栏纸片 | 用 `scrim()` 当 2px 偏移影子 | `paint_shadow(popover)` |
| 侧栏行标题（`sidebar/view.rs`） | 硬裁到字数栏前，末字被劈半个 | `TextWrapping::truncate_at_width` → 省略号 |
| 滚动条（`ui/scroll.rs`） | 6pt 深色实心条 + 4pt 轨道，常驻醒目 | 静置 3pt `marker` 淡条、无轨道；悬停/拖动 6pt 加深；命中区不变 |
| 工具栏（`ui/toolbar.rs`） | 底部 1px 分隔线 + 组间竖线 | 只留白（组间距仍 14pt，几何不变） |

设计依据都来自项目自己的文档：docs/43 A1（四周留空 → 圆角 + 轻投影）、A2（顶栏/标签/工具栏/状态栏同块 chrome，不画分隔线）、A3（无线条）、A6（状态只由墨/纸/强调色混出，不新增色相）、docs/45（L3/L4 浮层 + scrim）。

## 证据

- `out/sheets/compare-modals.png`：设置（外观）与版本历史前后对比——改前与正文同纸同色、无边界；改后背景压暗、面板有轻投影。
- `out/sheets/compare-menus-toast.png`：视图菜单、toast 前后。
- `out/sheets/compare-find-inspector.png`：查找条、检查器前后。
- `out/sheets/compare-sidebar-rows.png`：侧栏 4 行标题放大 3×，「灰尘」不再被劈开。
- `out/sheets/compare-scrollbar.png`：浅/深两色的滚动条放大 3×。
- `out/sheets/compare-toolbar.png`：工具栏放大 2×，底部分隔线与组间竖线消失。
- 遮罩像素取样（设置-外观场景，侧栏空白处 (30,100)）：改前 `(202,196,195)` → 改后 `(154,146,141)`；改后数值与检查器/统计/命令面板一致。

## 验证

- 构建：`cargo build -p orditex-gui --features screenshot --example ui_tour --offline` 通过；`orditex-gui` 警告 47 条，与未改基线一致（新增的 `clip` 未使用警告已清掉）。
- `cargo test -p orditex-gui --offline --no-fail-fast`：**846 通过 / 0 失败 / 21 忽略**（80 个测试二进制 + doctest，97 s，退出码 0）。
  中途出现过两类失败，均已处理：
  1. `product_batchC::toast_theme_…` 断言错误 toast 必须有 1px alert 细边——这是项目有意钉住的规格，我最初把描边删了，已恢复描边、只换投影。
  2. `product_audit_regressions::nat_m03_…` 用 `include_str!("../src/win.rs")` 找 `\n}\n`——工作副本是 `core.autocrlf=true` 签出的 CRLF，上游工作树是 LF。已在本副本 `core.autocrlf false` 并把 704 个跟踪文件转回 LF，非代码问题。
- `cargo test --workspace --offline --no-fail-fast`：1678 通过 / 1 失败 / 41 忽略 / 134 个二进制。唯一失败 `orditex-cli` 的 `f25_stats_cli::empty_project_then_records_then_show_json_and_human`（「删字不扣今日已写」left 50 right 75）。用 `git stash` 暂存补丁后在同一副本复跑，**同样失败**——上游 HEAD `9673e96` 既有问题，与本次改动无关，未动它。
- `scripts/check-invariants.ps1`：G-12（ui/*.rs 无硬编码色）、G-09（英文文案无中文）、J-01（debug 冷启动 152 ms）全部通过；J-03 release 体积检查因未构建 release 而跳过。
- 补丁 `git apply --check` 对上游工作树通过（未实际写入上游）。

## 已知限制 / 未做

- **上游项目未被修改**：补丁与截图都在本项目目录，是否合入由你决定。
- 截图是 debug 构建、1280×800、100% 缩放；150% / 200% DPI、最大化和窄窗下的观感没有逐一截图（`narrow` 820×520 场景有拍，无异常）。
- 拖拽过程中的观感（拖动中的标签、侧栏拖拽纸片、侧栏行拖拽 ghost）只做了编译验证，截图场景没有覆盖「拖拽中的那一帧」。
- 深色主题的对比表里只有命令面板/滚动条等少数场景；推荐合入后用「夜读·灯下」「青瓷」「牛皮·铅笔」几个深/浅预设各扫一眼投影浓度。
- 设计取舍见 `PLAN.md` 待拍板：设置/关于的遮罩不响应点击、菜单底色由 paper 改 surface、toast 去描边已回滚为保留。
- 本轮没动：活动标签顶部 accent 条、欢迎页观感、命令面板内部排版、字体/字号体系、动效节奏。审计中记录过但没有纳入补丁。
- 补丁不含示例 `ui_tour.rs`（它在 `out/tools/`，要重拍截图就拷到 `crates/orditex-gui/examples/`）。

## 如何应用

```powershell
$p = 'D:\DeepSeekHarnessWork\projects\orditex-ui-refresh\out\orditex-ui-refresh.patch'
git -C D:\DeepSeekHarnessWork\projects\orditex apply --check $p   # 应无输出、退出码 0
git -C D:\DeepSeekHarnessWork\projects\orditex apply $p
```

合入后请重建并跑一遍上游自己的 `cargo test --workspace`；上游工作树的 `target` 是现成的。
