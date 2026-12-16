# 输入法候选窗（第二轮）：找到了漏掉的通道，位置还差最后一步

日期：2026-12-12 · 范围：`candwnd.rs`（重写为 IME 定位层）、`ime.rs`、`ui/editor.rs`、`docs/24`

用户提示"这种问题别的项目一定遇到过，去搜"。搜到了，而且**推翻了我上一轮的结论**。

## 调研结论（带链接）

- **`WM_IME_REQUEST` / `IMR_QUERYCHARPOSITION`**：输入法问宿主"组字串第 N 个字在哪"，
  宿主填 `IMECHARPOSITION`（`pt` / `cLineHeight` / `rcDocument`）返回非 0。
  [MSDN](https://learn.microsoft.com/zh-cn/windows/win32/intl/imr-querycharposition)
- 优先级：[Wine imm32 的补丁](https://list.winehq.org/hyperkitty/list/wine-gitlab@list.winehq.org/message/Y7QGMGUREZXCCUGBVI3HHWYKEB3UXXCM/)
  写得很直白——**先看这个回答，其次才是组合窗位置**。
- 同类项目做法：[rune 的 changelog](https://github.com/anomalyco/rune/blob/4d7651723c60927125dbf3a86956901d1052e569/changelog/unreleased/2026-12-10-windows-ime-candidate-placement.md)
  三条一起上：回答 `IMR_QUERYCHARPOSITION` + `dwIndex` 0..=3 + 在 `IMN_OPENCANDIDATE`/
  `IMN_CHANGECANDIDATE` 里抢在 `DefWindowProcW` 之前重设候选窗。

## 实测：我上一轮的"TSF 结论"是错的

- 真机日志里一次组字出现 **58 条 `WM_IME_REQUEST wp=0x0006`** —— 搜狗**确实在问**。
  所以"搜狗只走 TSF、IMM32 全是空转"这个判断不成立，`docs/24` 已更正。
- 第一版代码把 `IMR_QUERYCHARPOSITION` 写成 `0x000A`（凭记忆），58 条全被无视；
  正确值是 **0x0006**（imm.h）。改完立刻能看到回答日志。
- 坐标空间也踩了一次：真机上 egui 视口是 1280×800 点，而 `GetClientRect` 报 1920×1200
  （截图工具报 1280×800，因为工具自己是 DPI-unaware）。现在改成在钩子里按
  `GetClientRect / 视口` 的比例换算，不再假设 1:1。

## 现在做了什么

- 给**我们自己的**主窗口装子类化过程（链回原过程；最坏情况是没效果，不会像上次那样把输入法弄哑）：
  - 答 `IMR_QUERYCHARPOSITION`（`pt` 用光标底边、`cLineHeight`、`rcDocument`=客户区屏幕矩形）
  - `IMN_OPENCANDIDATE` / `IMN_CHANGECANDIDATE` / `WM_IME_STARTCOMPOSITION` 时按 `CFS_EXCLUDE`
    把候选窗位置重设一遍（`dwIndex` 0..=3 全设）
- `ime.rs` 的 `set_position` 也从"只设 index 0 + CFS_CANDIDATEPOS"改成"0..=3 + CFS_EXCLUDE（底边）"
- 开关：`ORDITEX_IME_POS=0` 整个关掉、`ORDITEX_IME_NOCOMP=1` 不设组合窗、`ORDITEX_IME_LOG=1` 出日志
- 6 个纯逻辑单测（`tests/candwnd.rs`）：客户区→屏幕换算、`rcDocument`、行高兜底、
  负尺寸不倒置、点↔像素倍率、倍率的除零兜底

## 还没对上的地方（下一步就三条实验）

回了答案，候选窗仍在答案左上方 150–280px；`ORDITEX_IME_NOCOMP=1` 也一样。
按成本排序，下一步依次试：

1. 记下 `dwCharPos`（输入法问的下标），看是不是 0；
2. `pt` 改填字符**左上角**（rune 用底边，但那是给 Chromium 的）；
3. `rcDocument` 改填**窗口**矩形（不是客户区）；
4. `CFS_EXCLUDE` 换 `CFS_RECT`。

每条只改几行 + 一次真机观测；工具都在 `work/env/laptop/Probe.cs`。

## 数字

- `cargo test --workspace`：**672 通过**
- 真机回归：搜狗文字上屏、组合窗显示都正常（没有被这次的钩子影响）
