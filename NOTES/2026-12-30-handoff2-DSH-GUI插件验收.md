# Handoff2 → DSH：Orditex 双击最大化 + 页边轮廓 真机 GUI 插件验收与桌面 exe 更新

> 交接日期：2026-12-30。交接人：Kimi Code。接收人：DSH 会话（用户已明确说「移交 dsh，它有我写的 gui 测试插件」）。
> 实现与无头测试已完成并提交本地 git（**未 push**）。请你用 **DSH 的 GUI 测试插件在真实输入桌面**完成真机鼠标与视觉验收；通过后按第 4 节安全替换 `D:\Desktop\orditex.exe`。

---

## 0. 30 秒速览

- **两个需求都已实现**：
  1. 标题栏双击最大化 / 再双击还原修复：根因是旧代码在按下沿绕过 winit 手动 `ReleaseCapture` + `PostMessage(WM_NCLBUTTONDOWN)`，吞掉第一击 `WM_LBUTTONUP`，egui 永远收不到双击所需的 release。现改为「按下不动、拖动超阈值（`max_click_dist`，默认 6pt）才发一次 `ViewportCommand::StartDrag`」，双击干净走 egui `double_clicked`；全屏也要拖超阈值才退出全屏，单击/双击不误退全屏。
  2. 默认页边距 + 可拖轮廓：默认四边 `left=88 / right=80 / top=36 / bottom=32` pt（逻辑点、不随 zoom 缩放），行号画在左页边距内；`视图 → 页边轮廓` 开关（带勾选，随文件/工程 `ViewPrefs` 分组记忆）开启后显示四边虚线页框 + 四边中点握把，拖动实时调对应边距（数值气泡、不改文本光标、避开滚动条），松手一次性原子写 `config.json`；`视图 → 重置页边距` 恢复默认。
- **已通过**：`cargo test -p orditex-gui` 全量绿（含新增 `f57_page_margins.rs`、`f58_titlebar_drag.rs` 与改写的旧标题栏/边距断言）；`scripts/check-invariants.ps1` 全过。全工作区测试除 1 条 `orditex-cli` 的 ACL 权限拒绝测试在**提权 Administrator** shell 下固有失败外其余全绿（`orditex-cli` 源码未改，详见第 3 节）。
- **不要在私有桌面用裸 `PostMessage` 验收双击/拖拽**：已实测私有桌面非输入桌面会不断收到 `TrackMouseEvent` 触发的 `WM_MOUSELEAVE`，把 egui `hover_pos()` 清成 `None`，导致 `p_dbl=true` 但 `resp.double_clicked()=false`、拖动判定异常。请直接用你的 GUI 测试插件在真实输入桌面驱动硬件级鼠标（或 `gui_test_run` 的交互会话）验收。
- **用户当前旧实例已自行关闭**（原 PID 6188 不再运行，最后心跳 `dirty:false`，文档 `D:\Desktop\故事策略.md` 完好）。当前没有运行中的 `orditex` 进程占锁；`D:\Desktop\orditex.exe` 仍是官方 v0.2.1，尚未替换。

---

## 1. 测试用二进制位置

- 仓库根：`D:\DeepSeekHarnessWork\projects\orditex`（本身就是 git 仓库）。
- release 二进制（由 Kimi Code 构建，干净源码无调试残留）：
  - `projects/orditex/out/orditex-margin-titlebar-test/orditex.exe`
  - `projects/orditex/out/orditex-margin-titlebar-test/orditex-cli.exe`
  - 同目录 `SHA256SUMS.txt`（精确哈希见文件与第 3 节）。
- 测试样张：`projects/orditex/work/margin-titlebar-lab/in/sample.md`（中文多级标题+长段落，仿用户稿；**请复制副本到测试目录后打开副本，不要改原样张或用户桌面文件**）。
- 启动隔离参数（**必须做，避免单实例转发或污染用户真实配置**）：
  - 环境变量 `ORDITEX_ALLOW_MULTI=1`
  - 环境变量 `LOCALAPPDATA=<独立测试目录>`（例如 `D:\DeepSeekHarnessWork\projects\orditex\work\gui-accept\appdata`）
  - **不要**设 `ORDITEX_NO_CONFIG_WRITE`（验收第 4 步要验证松手写盘与重启保留，让它正常写隔离目录的 `config.json`）。
  - 命令行直接传样张副本路径打开进入正文编辑（窗口标题应为 `sample.md — Orditex`）。

---

## 2. 真机验收清单（建议全部在 GUI 测试插件下留截图/断言证据）

### A. 标题栏双击与拖拽（默认 DPI 与最大化都测）
注意：默认小窗宽 720 时，最小化按钮在 client x≈`582..628`，最大化按钮在 `628..674`，关闭按钮在 `674..720`。**标题栏空白测试点请取 `client_width - 300` 左右（且确认在视图切换托盘之外）**，别写死 `x=600` 去点标题栏。

1. **普通窗口单击标题栏空白**：窗口位置/尺寸不变，不最大化、不最小化。
2. **普通窗口双击标题栏空白**：
   - 变成系统最大化（`IsZoomed(hwnd) == true` / `GetWindowLong(GWL_STYLE)` 有 `WS_MAXIMIZE`），窗口位置只在最大化前后自然变化。
   - 再双击：**还原为非最大化**，`IsZoomed == false` 且恢复 1280×900（或原窗口尺寸）。
   - 连续多组双击切换稳定，不需要「多点一次」。
3. **项目模式（有「正文｜卡片」分段托盘）**：托盘左侧与右侧两段空白各自双击都能最大化/还原；从左段按下拖过托盘到右段能正常移动窗口且松手不卡左键。
4. **普通窗口按住拖动**：按下移动约 20–60px 后窗口平滑跟手移动；松手后 egui 不残留鼠标按下状态（紧接着点正文/按钮正常响应）。
5. **最大化窗口拖动标题栏**：由 OS 原生还原小窗跟随鼠标（或正常拖动），松手后状态正常；拖到屏幕顶/边缘 Aero Snap 正常（走系统 `StartDrag`）。
6. **F11 全屏**：单击/双击标题栏**不退出全屏**；拖动标题栏才退出全屏并恢复窗口跟随。

### B. 默认页边距与「页边轮廓」
1. **默认观感（开关默认关闭）**：未改过配置时，正文左缘距编辑区左缘约 88pt（行号位于左页边距内、不挤占正文）、顶部距工具栏/标签栏约 36pt、右边距约 80pt（明显大于旧 18px，正文不顶边）。截图与 Typora 留白观感对比（用户原始诉求）。
2. **视图菜单开关**：打开 `视图` 菜单，能看到带勾选状态的「页边轮廓」（无勾 → 开启后打勾）和「重置页边距」，分组分隔线位置正常（菜单共 11 项，分隔线在下标 4/6/8/9 之后）。
3. **开启「页边轮廓」后视觉**（截图检查）：
   - 编辑器内出现克制的四边虚线框与四边中点小握把；左线贴正文左缘（首行左缘）、右线贴正文右缘、上线贴首行上方（`rect.top()+36`）、下线在底部留白内。
   - 行号仍清晰显示在左边距内，不被轮廓/裁剪盖掉；滚动条正常显示在右侧。
4. **拖拽四边轮廓**：
   - 悬停左/右线显示横向缩放手标（`ResizeHorizontal`）且线高亮为 accent 色；悬停上/下线显示 `ResizeVertical`。
   - 拖左线向右 +30px：左边距 +30，右/上/下边距不变，文字实时重排不抖动、**文本光标/选区位置不变**，拖动中显示如「左边距 118 pt · 正文宽 … pt」数值气泡。
   - 同理测右线（向左拖 30px 则右边距 +30）、上线、下线。
   - 松手后读取隔离 `config.json`：确认 `"page_margins": { "left": ..., "right": ..., "top": ..., "bottom": ... }` 写入且与屏幕一致；**拖动过程中磁盘 `config.json` 不应每帧重写**（松手才写）。
5. **持久化与分组**：关闭该测试实例后用同一隔离 `LOCALAPPDATA` 重开，自定义页边距保留，轮廓开关仍按上次记忆（文件模式 `view_file.margin_guides`）；重置页边距按钮点击后四值回到 88/80/36/32。
6. **边界与滚动条**：
   - 把右轮廓往右猛拖到极窄（右边距往 0 靠）：正文右缘仍不压 16px 滚动条命中带（`text_right` 距 pane 右至少 24px），且拖动右边线时滚动条手势不被抢。
   - 关软换行或长英文行：文字在 `text_right` 处裁剪，不画进右边距。
   - 关闭「页边轮廓」开关：虚线框、握把、缩放手标与热区完全消失，原轮廓线位置点击恢复普通文本光标定位。
7. **大文件路径**：可造一个 >5MB 的 md 副本打开（或 `tests/f57` 已覆盖逻辑），开启轮廓同样可拖。

### C. 拆窗子窗口（可选抽查）
从标签拖出或右键拆出一个子窗口：子窗口标题栏（显示 `文档名 — orditex`）双击最大化/还原子窗口自身、拖动移动子窗口（`set_maximized` 与 `StartDrag` 均作用于子视口 `cctx`，代码已核实链路 `draw_detached_windows → draw_detached_doc(cctx) → draw_window → titlebar::draw`）。

---

## 3. 自动化测试现状与 DSH 复跑命令

DSH 环境非提权 shell 下复跑（Kimi 的 Bash 是提权 Administrator，会导致 `icacls` 权限拒绝测试被绕过）：

```powershell
cd D:\DeepSeekHarnessWork
# 用 DSH 的 gui_test_run 或普通 pwsh（非管理员提权更佳）：
cargo test --workspace --offline --no-fail-fast
powershell -NoProfile -ExecutionPolicy Bypass -File projects/orditex/scripts/check-invariants.ps1
```

Kimi Code 侧实测结果：

- `cargo test -p orditex-gui --offline --no-fail-fast`（干净源码最终复跑）：**980 passed / 0 failed / 27 ignored**（exit 0）。
- `cargo test --workspace --offline --no-fail-fast`：1841 passed / 1 failed（仅上述管理员 ACL 用例）/ 46 ignored。
- `scripts/check-invariants.ps1`：全项通过（含 `-SkipGui -ReleaseDir target/release` 对最终 release 二进制的 J-03 复查）。
- 交付 release（`out/orditex-margin-titlebar-test/`，与 `target/release/` 一致）：
  - `orditex.exe`：8,711,680 B，SHA-256 `6e23ee708f7a7c025cfde9c82296932a1701a66b6970a12646ddba9ce28339b4`
  - `orditex-cli.exe`：3,111,424 B，SHA-256 `467883e54b43fdb2b5c575af7736a013f8aecb8c8f44a508606c00ceca984ace`

- 工作区唯一失败项：`orditex-cli` 集成测试 `lb04_unreadable_project_dir_is_permission_denied`（`crates/orditex-cli/tests/cli.rs:949`）。它用 `icacls` 给目录加拒绝读 ACL 后期望退出码 5；当前会话为**提权 Administrator**，管理员绕过 deny ACL 读到文件返回 0。`orditex-cli` 源码本次零改动，与本需求无关；非提权用户态下应恢复通过。
- 新增/更新测试文件索引：
  - 新：`crates/orditex-gui/tests/f57_page_margins.rs`、`crates/orditex-gui/tests/f58_titlebar_drag.rs`
  - 改：`titlebar.rs`、`app.rs`、`editor.rs`、`config.rs`、`win.rs`、`ui/snap_drag.rs`，以及 `product_batch1/A/D`、`product_audit_regressions`、`headless`、`f41_links_ui`、`product_view_prefs`。

---

## 4. 验收通过后的交付动作（请 DSH 完成）

1. 复跑 release 构建确保与最终源码一致（增量很快）：
   ```powershell
   cd D:\DeepSeekHarnessWork\projects\orditex
   cargo build --release -p orditex-gui -p orditex-cli --offline
   ```
   并将 `target\release\orditex.exe` 与 `orditex-cli.exe` 同步覆盖到 `out\orditex-margin-titlebar-test\`（更新 `SHA256SUMS.txt`）。
2. 备份并替换 `D:\Desktop\orditex.exe`（当前无运行实例占锁；若届时用户又开了旧 exe，用「先 `Move-Item` 改名备份、再复制新 exe」的方式，NTFS 允许重命名正在运行的 exe，**不要强杀用户进程**）：
   ```powershell
   # 若存在运行实例也只改名不强杀；不存在则直接复制备份
   Copy-Item D:\Desktop\orditex.exe D:\Desktop\orditex-v0.2.1-backup.exe -Force   # 或 Move-Item
   Copy-Item D:\DeepSeekHarnessWork\projects\orditex\target\release\orditex.exe D:\Desktop\orditex.exe -Force
   ```
   注意：如果重命名正在运行的 exe 用了 `Move-Item`，就别再 `Copy` 覆盖旧路径前误删备份；保留一份 `orditex-v0.2.1-backup.exe` 在桌面或 `projects/orditex/backups/`。
3. 明确告诉用户：**若之后还开着旧窗口进程需关掉重开**（双击 `D:\Desktop\orditex.exe`）才运行新版本，并告诉用户备份 exe 位置。
4. 把真机 GUI 截图与验收结论补记到 `NOTES/2026-12-30-双击最大化与页边距.md` 与 `PLAN.md`，按仓库习惯 commit（**不 push、不打 tag、不发 Release**）。

---

## 5. Git 状态说明（Kimi Code 离开时）

- 代码 + 测试 + README/USER_GUIDE 已提交为 commit **`6fe0e8e`**（`feat: fix titlebar double-click maximize and add draggable page margin guides`）。文档与本交接文件在紧随其后的 docs commit 中，**未 push**。DSH 验收后如需再改源码，请在 `6fe0e8e` 之上追加 commit 并重新构建 release。

- 工作区临时探针源码与测试日志均在 `projects/orditex/work/` 下（`work/` 已 gitignore），不会污染仓库提交。用户的真实配置、文稿与 `D:\Desktop\orditex.exe` 均未被改动。
