# orditex — 轻量写作编辑器（Rust + egui）

> 分类：项目
> 状态：active
> 更新：2026-12-15

- **一句话**：Rust + egui 写的极简写作编辑器：Scrivener 式工程库、Markdown 纯文本、超大文件、全库搜索、agent CLI。

## 新会话从这里开始（按顺序，别通读 docs/）

1. [docs/40-最终交接.md](docs/40-最终交接.md) — 现状 / 命令 / 约定 / 坑 / 下一步
2. [docs/41-功能蓝图.md](docs/41-功能蓝图.md) — 接下来做什么（F-01..F-56，分三个阶段）
3. [docs/25-总待办与分工.md](docs/25-总待办与分工.md) — 当前未完成项（唯一总账）
4. 做界面时读 [docs/42-UI设计系统.md](docs/42-UI设计系统.md)；颜色契约 [docs/31-配色令牌与主题契约.md](docs/31-配色令牌与主题契约.md)

`docs/README.md` 是文档地图；`docs/archive/` 是历史资料（默认不读）；`NOTES/` 是会话流水（按需搜）。

## 是什么

Windows 上的纯文本写作编辑器 + Scrivener 式工程库；主要写中文小说与文档，不是 IDE、不是 Word。
目标：「打开就有感觉」——启动快、字好看、动效克制、键盘优先；**md/txt 是唯一真相**，工程能力做在 `.orditex/` 旁挂元数据里（WAL / 快照 / 锁 / 索引）。
- 仅 Windows；8 个 crate；单 exe（便携 zip）；不做 WebView / Electron。
- 文件模式（普通 md/txt）+ 工程模式（Binder 树 + 归档/锁定 + 全库搜索 + agent CLI + docx/HTML 导入导出 + epub 只读）。

## 状态（2026-12-15，round9 L2 发版门快照）

- **可用、可打包（L2 已过）**：`cargo test --workspace` = **1486 通过 / 0 失败 / 27 忽略**（114 个测试二进制）；`check-invariants.ps1` exit 0。release `orditex.exe` 13,688,320 B = **13.05 MB**、`orditex-cli.exe` 6,053,376 B = **5.77 MB**、便携包 `out/orditex-0.1.0-win64.zip` 8,201,052 B = **7.82 MB**；SHA256 前缀 orditex `95DC002CC907158F` / cli `B6C9CE47254EFDB4` / zip `FFF53355C45D3FD0`；冷启动 **110 ms**（debug）；源码 HEAD `b5c7c90`（之后只有 NOTES 提交）。日志：`work/verify/testrun-20261215-round9.log`、`invariants-round9.log`、`package-round9.log`。
- **已完成**：阶段 1 写作手感 + 图片闭环；阶段 2 工程模式 12/12（F-20..F-31，含 F-28 体检/修复/备份/导入、F-30 收藏/保存搜索；F-21 引擎+CLI，GUI 成稿入口待接）；I1 统一键盘门控（`f44_focus` 10 条）；设计语言 P2 墨色 kit 全面迁移、P5 外观页、P3a 底栏正中写作统计、P3b 回收站归位左栏文件夹节点、P3c 卡片/大纲归位中栏视图 + 顶栏可见切换；F-41 断链体检后端（`link.broken` 只报告）。
- **在途 / 未完成**：真机抽检 `work/verify/p3-real.md` 在途待回填（不算已通过）；F-41 GUI Ctrl+点击在途；P3 余项（历史/检查器 → 右侧 Inspector 分页、合集 → 中栏通读）、I2–I5、P4 无线条清扫、F-21 GUI 入口、阶段 3 其余（F-40 脚注 / F-43 全库查找增强 / F-44 TSF / F-46 打印；F-42 引用分隔线 / F-45 EPUB 导出待拍板）→ 唯一总账 [docs/25-总待办与分工.md](docs/25-总待办与分工.md)。
- **已知硬伤**：TSF 输入法（搜狗/QQ 候选窗）未做，只有微软拼音完整；拆窗为同进程多视口（子窗不能接管主窗，已确认本轮不做）。git 已有版本历史（基线 `0ba3738`，此后每批可验证改动单独提交）。

## 常用命令

```powershell
cargo test --workspace
cargo build --release -p orditex-gui      # target\release\orditex.exe
cargo build --release -p orditex-cli      # orditex-cli.exe
.\scripts\package.ps1                   # out\orditex-0.1.0-win64.zip
.\scripts\check-invariants.ps1          # 颜色 / i18n / 体积 / 冷启动
.\scripts\shot.ps1 -File tests\snapshots\fixture-glyph.md -Out work\a.png -Render all
```

快捷键的唯一事实源是 `crates/orditex-gui/src/shortcuts.rs`（菜单键位也读它）。

## 目录

- `crates/` — 8 个 crate：core / syntax / store / convert / index / spell / cli / gui
- `docs/` — 文档（入口 [docs/README.md](docs/README.md)）；`docs/archive/` 历史
- `scripts/`、`tests/`、`assets/`、`data/`、`NOTES/`、`out/`、`work/`、`refs/`

## 规矩

- 颜色只在 `theme.rs`（四原色 + 派生角色，见 docs/31/43）；界面规范见 docs/42；产品边界见 docs/00。
- 改完必跑 `cargo test --workspace`；**不许改断言放宽**；每项做完写 `NOTES/` 并更新 `docs/25` / `PLAN.md`。
- 真机驱动 `work/verify/gui.ps1` 会抢前台（先看 docs/40 的坑表）。
- 详细规范：`docs/40` §四；工作区规则见 `D:\DeepSeekHarnessWork\WORKSPACE-RULES.md`。
