# 2026-12-11 · GUI 交互复验（hds 私有桌面 recheck-a）

## 一句话

在独立桌面 `recheck-a` 上复验 R1–R7：R1/R2/R3/R4/R7 窗口级真跑通，R5 只有"逻辑级已开 + 没崩"，R6（侧栏重命名）没过；`hd_click` 仍然驱动不了 egui，根因是 `WM_MOUSELEAVE` 清指针状态，本轮改自建注入器完成验收。

## 关键点

1. **hd_click 仍不可用（工具级）**：私有桌面真实光标钉在 (0,0)，`SetCursorPos` 连桌面内进程都返回 err 5；每条 `WM_MOUSEMOVE` 之后系统立刻回 `WM_MOUSELEAVE` → egui-winit 把 `pointer_pos_in_points` 置 None → `WM_LBUTTONDOWN` 被丢。
   `hds.cs:377` 的 `Thread.Sleep(10)` 正好把这 10 ms 让给 `WM_MOUSELEAVE`。
   修法已实证：move/down/up 一次性连发不 sleep + 每次点击把 move 坐标抖 1~2 px（winit 用 `last_position` 去重同坐标 move）。
2. **自建注入器**：`work/recheck/inject2.exe`（源码 `inject.cs`），私有桌面内跑、命令文件驱动（`click x y 次数 间隔`、`hwnd N`）。
   连击 = `click ... 2|3 80`，间隔 80 ms 让每批点击各占一帧，落在 `ui/editor.rs:812` 的 0.35 s 连击窗口里。
3. **验证靠副作用**：WAL（`start/end/text`）、文档字节、窗口标题、磁盘文件名。截图对本程序始终空白。
4. **新缺陷**：D2 命令面板从菜单打开同帧被自己的点击关掉（`ui/palette.rs:182` + 首帧 `area_rect=None`）；
   D3 侧栏内联重命名收不到键盘（`sidebar/view.rs:189`，`hd_key`/`hd_type` 都进不去，回车不提交）；
   D4 编辑器不理会遮挡（`ui/editor.rs:751` 直读 pointer，浮层开着照样点到正文）；
   D5 保存把末尾唯一 CRLF 归一化成 LF（961→934 而不是 935）。

## 数字

样本 961 B / 31 行；行首 L3=29、L7=272、L12=542。
R1 `start=272`；R2 `29..56`→934 B；R3 `29..147`→843 B；R4 标题→`orditex`；R6 `a.md` 未改名。

## 交付

`work/recheck/REPORT.md`（逐条做了什么→观察到什么→过没过 + 缺陷清单）。
源码已还原：`app.rs` 临时插桩、`headless.rs` 临时测试都清了（原件留在 `work/recheck/*.orig`）。构建只进 `target\recheck`。