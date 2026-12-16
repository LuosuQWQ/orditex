# 自绘 chrome 补上 accesskit 节点（A09）

> 分类：无障碍 / 实现记录　状态：完成（a09 已通过）

- **一句话**：所有自绘控件现在都在无障碍树里有了 role + 名字，读屏器能念出来、Tab 能聚焦。

## 做了什么

新建 `crates/orditex-gui/src/ui/a11y.rs` 作为唯一入口：

```rust
a11y::interact(ui, rect, id, sense, Role::Button, "粗体（Ctrl+B）")        // 自绘可点控件
a11y::interact_with(..., |b| b.set_selected(on))                          // 还要带状态
a11y::region_with(ui, rect, id, Role::MultilineTextInput, 首行, |b| ...)  // 不是控件的区域
a11y::clickable                                                            // Area 里 allocate 的控件补动作
```

`interact` 内部就是 `ui.interact` + `ctx.accesskit_node_builder(id, |b| ...)`（egui 0.29 的写法是
**闭包**，返回 `Option`；accesskit 0.16 里名字是 `set_name`，可点动作是 `Action::Default`，
没有 `Action::Click`——第一版就是踩这几个名字踩出来的）。

覆盖：标题栏三键 + 四个菜单、标签/关闭/新建、工具栏样式下拉 + 12 个按钮 + 撤销重做、
状态栏 CRLF/档位/未保存点/正文、侧栏行/展开三角/上级下级/模式页签/空态/把手/拖拽条、
两条滚动条。`#[ignore]` 那行已从 `tests/ui_audit.rs` 的 a09 上删掉。

## 现在的数字（1440×900、60 行、prefs 打开）

- 树里 100 个节点、80 个有名字（修之前 26 个），`role Unknown` 从 57 降到 6。
- a09 的两条判据：三条文字查找全命中；21 个自绘控件 vs 42 个有名字的可交互节点。
- `cargo test -p orditex-gui --test ui_audit` 11/11，`cargo test --workspace` 全绿。

## 留给下一轮

- **正文逐行文本**：编辑器是 `painter.text` 逐行画的，只有一块 MultilineTextInput，
  段内文字读屏器读不到。这段属于 `editor.rs`（本轮那文件在别人手上），
  连 `bounds` 也一起搬过去（现在是「状态栏以上整块」的近似）。
- **浮层**：命令面板 / 查找条 / 首选项 / 工程搜索 / 关闭确认 / Toast 内部还是空的。
- **键盘激活**：节点齐了、Tab 能聚焦，但 Enter/空格「按下」没接（自绘控件只认鼠标）。
- 装饰元素（品牌方块、莫兰迪圆点、图标、分隔线）**有意不给节点**。

## 踩到的一件事

跑 `cargo test --workspace` 时撞上 `os error 32（另一个程序正在使用此文件）`——同一台机器上
另一个 agent 正在跑 cargo、共用 `target/`。重跑就好，不是代码问题。同一时段
`ui_audit::a04` 也曾因为对方正在改 `ui/sidebar.rs`（拖拽条从 3px 放宽到 16px）短暂变红。
