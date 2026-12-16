> 归档（2026-12-15）：历史资料，**默认不读**；当前入口见 [docs/40-最终交接.md](../40-最终交接.md)。
>
# 10 · CLI 设计（agent 能力 = 用户能力）

> 2026-12-10 · 用户定调：「我能做什么，agent 就能做什么」
> 落实为：**一张命令表** 同时驱动 命令面板 / 快捷键 / CLI /（未来）MCP

## 1. 五条原则

1. **一张命令表**。GUI 命令面板、快捷键、CLI 全部从同一张表取命令，不存在"GUI 有、CLI 没有"的能力缺口。
2. **能力对等**。除纯界面项（窗口、主题、快捷键绑定、偏好设置）之外，agent 能做你做的一切。
3. **危险分级**：L0 只读 / L1 可逆（自动快照）/ L2 不可逆（必须 `--yes` + 强制快照）。
4. **一切 `--json`**，默认给人看、`--json` 给程序看。
5. **原子**：一次写要么全成功要么全失败，不留半成品。

## 2. 命令表（按 GUI 能力分组）

### 2.1 文档读写

| 命令 | 对应 GUI 动作 | 级 |
|---|---|---|
| `orditex doc read <path>` | 打开并查看 | L0 |
| `orditex doc stat <path>` | 状态栏（字数/行数/编码/换行符） | L0 |
| `orditex doc patch <path> --range <anchor> --text <s>` | 改一小段 | L1 |
| `orditex doc insert / delete` | 插入 / 删除 | L1 |
| `orditex doc write <path> --from <f\|->` | 整篇覆盖 | **L2** |
| `orditex doc save / save-as / close` | Ctrl+S / 另存为 / 关标签 | L1 |

**anchor 三种写法**：
```
L12:3            行:列
byte:1024        字节偏移
"after:第一句话"  文本锚点（最稳，agent 首选）
```

### 2.2 格式（就是 GUI 的快捷键）

| 命令 | 对应 GUI |
|---|---|
| `orditex fmt bold/italic/strike/code` | Ctrl+B / I / Shift+X / E |
| `orditex fmt heading --level 1..6` | Ctrl+1..6 |
| `orditex fmt list --ordered/--bullet` | Ctrl+Shift+7 / 8 |
| `orditex fmt quote / codeblock / hr` | Ctrl+Shift+. / C |
| `orditex fmt link --text --url` | Ctrl+K |
| `orditex fmt table` | Ctrl+T 浮层（CLI 用 `--rows/--cols` 直接生成） |
| `orditex fmt clear` | Ctrl+\ |

这些命令实现的就是"改文本"（插 `**`、加 `# `），和用户按快捷键**走同一条代码路径**。

### 2.3 工程与结构

| 命令 | 对应 GUI 动作 | 级 |
|---|---|---|
| `orditex proj new <dir> --name` | 文件 → 新建项目 | L1 |
| `orditex proj open <dir>` | 打开项目 | L0 |
| `orditex proj info` | 工程树 + 元数据（`--json`） | L0 |
| `orditex node create <parent> --title --type doc\|folder` | 侧栏右键 → 新建 | L1 |
| `orditex node rename / move / reorder` | 内联重命名 / 拖拽 | L1 |
| `orditex node delete <path>` | 删除（进回收站） | **L2** |
| `orditex node meta get/set --label --status --synopsis` | 检查器面板 | L1 |
| `orditex node favorite add/remove` | 收藏 | L1 |

### 2.4 检索与替换

| 命令 | 对应 GUI | 级 |
|---|---|---|
| `orditex search <q> [--root] [--regex] [--context N]` | Ctrl+Shift+F 全库搜索 | L0 |
| `orditex replace <q> <s> [--dry-run] [--limit]` | Ctrl+H 替换 | **L2**（默认 dry-run） |

### 2.5 快照

| 命令 | 对应 GUI | 级 |
|---|---|---|
| `orditex snapshot create <path> [--label]` | 手动创建快照 | L1 |
| `orditex snapshot list <path>` | 快照面板 | L0 |
| `orditex snapshot diff <path> <id>` | 对比视图 | L0 |
| `orditex snapshot restore <path> <id>` | 恢复 | **L2** |

### 2.6 导出

| 命令 | 对应 GUI | 级 |
|---|---|---|
| `orditex export <path\|proj> --to md\|docx\|html\|plain --out <f>` | 文件 → 导出 | L1 |
| `orditex export --preset <name>` | 编译预设 | L1 |

### 2.7 与运行中的 GUI 联动

| 命令 | 作用 |
|---|---|
| `orditex gui open <path> [--at <anchor>]` | 让已运行的窗口打开该篇并定位到锚点 |
| `orditex gui status --json` | 当前打开了什么、光标在哪、有没有脏改动 |
| `orditex watch [--root]` | JSON Lines 流：`{event:"changed", path, hash, ts}` |

`watch` 是 agent 做"等你改完再继续"的关键——不用轮询。

## 3. 危险分级与守卫

| 级 | 例子 | 守卫 |
|---|---|---|
| **L0 只读** | read / search / list / status | 无 |
| **L1 可逆** | patch / insert / fmt / rename | 自动快照；`--expect-hash` 可选 |
| **L2 不可逆** | write 整篇 / delete / restore 快照 / replace 批量 | **必须 `--expect-hash`**；强制快照；需要 `--yes` 或交互确认 |

`--expect-hash` = 调用方声明"我认为这个文件现在是这个 hash"，不匹配就返回退出码 3，**绝不覆盖**。

## 4. 输出格式

```json
{ "ok": true, "code": 0, "data": { ... }, "audit": { "snapshot": "2026-12-10T19:30:12", "hash_before": "a3f2c1d8", "hash_after": "9b7e2f01" } }
```

失败：
```json
{ "ok": false, "code": 3, "error": "hash mismatch", "data": { "expected": "a3f2c1d8", "actual": "77fe2a19" } }
```

## 5. 退出码

| 码 | 含义 | agent 该做什么 |
|---|---|---|
| 0 | 成功 | 继续 |
| 2 | 路径/锚点找不到 | 重读、换锚点 |
| 3 | **hash 不匹配** | 重读文件再决定 |
| 4 | 被锁（GUI 持有写锁） | 等待或请求让出 |
| 5 | 权限拒绝 | 放弃 |
| 6 | 不支持的格式 | 换路径（如 docx 走搬运） |

## 6. 不暴露给 CLI 的东西

| 项 | 原因 |
|---|---|
| 窗口/布局/主题/快捷键绑定 | 纯界面，agent 改了只会让用户困惑 |
| 偏好设置的写 | 同上；只提供 `orditex config get --json` 只读 |
| 焦点、滚动位置、选区 | UI 状态，不是文档状态 |

## 7. 审计

每次 L1/L2 写操作追加一行到 `.orditex/agent.log`：

```
2026-12-10T19:30:12Z  patch  docs/第一卷/第一章.md  L12:3-L12:18  a3f2c1d8→9b7e2f01  snapshot=2026-12-10T19:30:12
```

进 git（可追溯谁改的），但不含正文内容（只记范围与 hash）。

## 8. 待定

- `orditex gui open` 需要 GUI 监听本地端口还是命名管道？建议**命名管道**（Windows 原生，不占端口、不留防火墙提示）。
