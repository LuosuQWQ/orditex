# 2026-12-11 · e2e-c 手工验收 41–57 + U 盘三测

> 分类：工作记录
> 状态：done

- **一句话**：在 hds 私有桌面 e2e-c 上把 41–57 跑完，9 过 / 5 未过 / 3 不可测；U 盘便携通过、只读盘 ACL 已还原、20 次原子写在 U 盘上被本机写策略挡住（D: 等价条件 0 失败）。

## 本轮结论
详见 `work/e2e-c/REPORT.md`。关键新发现（都可复现）：
1. 菜单「文件→导出为 Word…」点了没反应（4 个实例复现，同实例另存为/导出 HTML 正常）——`app.rs::export_as` 仍在 UI 线程直调 `rfd::save_file()`，没接上 `dialog.rs` 的后台线程实现。
2. `save_error` / `last_error` 在 GUI 里只有赋值没有渲染；保存失败只弹一个「另存为」兜底。
3. GUI 把文件锁的 Err 用 `.ok()` 吞掉，两实例同开同写、互相覆盖（CLI 侧同场景 exit 4 locked）。
4. 标签栏无横向滚动，>13 个标签直接不画。
5. 排序无自然序（第10章 在 第2章 前）；导入 docx 静默丢列表符号且不报告降级。

## 工具侧经验（下轮直接用）
- `hd_type` 的 WM_CHAR 到不了 egui（`--debug-keys` 无记录），打字只能 `hd_key <单字符>`。
- 点菜单后必须等 ~900 ms 再点条目，否则条目点击落空（egui 按需重绘）。
- `hd_screenshot --flags 0` 对 Win32 #32770 对话框有效（Word 报错框拍到了），对 GPU 窗口空白。
- 私有桌面上的窗口若同一桌面已有别的窗口，新窗口拿不到键盘焦点 → 按键无效；保持"一桌面一窗口"。
- 本机拒绝未签名 exe 写可移动盘：现编的 rust 程序对 F: 写就是 os error 5，PowerShell/cmd 同一路径正常。

## 残留
- U 盘：`F:\orditex-portable\`、`F:\orditex-save-test\`、`F:\p2`、`F:\p2u`、`F:\rs-probe`（可直接删）。
- `work/e2e-c/t41…t57` 各目录 + 报告 + word-error.png。
