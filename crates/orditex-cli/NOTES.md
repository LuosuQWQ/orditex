# orditex-cli · 实现笔记（P6）

> 分类：实现说明 · 状态：已交付（task-12）

- **一句话**：把 `CommandId::ALL` 的 42 条命令变成 `orditex-cli` 子命令，输出机器可读、退出码=错误码、每次写盘留审计、watch 吐 JSON Lines。

## 1. 分层

| 文件 | 职责 |
|---|---|
| `src/lib.rs` | 入口、命令分发、危险级守卫、信封输出 |
| `src/args.rs` | 手写参数解析（不引 clap） |
| `src/spec.rs` | 位置参数表 + 从 `params_schema` 生成 `--help`（不手写命令清单） |
| `src/out.rs` | `Fail`（错误码+人话+data）、JSON 信封、控制台宽字符写 |
| `src/ctx.rs` | 工程根解析、锚点区间、锁、快照、原子写、审计（唯一写盘漏斗） |
| `src/audit.rs` | `.orditex/audit/YYYY-MM-DD.jsonl` + `.orditex/agent.log` |
| `src/regex_lite.rs` | `search --regex` 用的迷你正则（无第三方依赖） |
| `src/cmds/*` | 每组命令一个 handler，只做「参数 → 动作」翻译 |

## 2. 关键约定

- **错误码 = 退出码**：`Fail { code: ErrCode, message, data }` 一路带到 `std::process::exit`。
- **写盘唯一漏斗**：`Session::apply()` = 读 → 校验 `--expect-hash` → 快照 → 抢锁 → 落盘（`Project::save_doc` / `atomic`）→ 审计。
- **锚点**：全部走 `orditex_core::Anchor`；`--range A-B` 左闭右开按字节精确；单锚点（`L5`）取整行。
- **审计双写**：机读 `.orditex/audit/<日>.jsonl`（`orditex-cli audit` 读回），人读 `.orditex/agent.log`（docs/10 §7）。
- **控制台编码**：stdout/stderr 是控制台时用 `WriteConsoleW` 写 UTF-16，绕开 GBK 代码页；重定向/管道时写 UTF-8 字节。
- **工程根**：从目标路径往上找 `.orditex/project.json`；找不到时用文档所在目录（不污染无关目录）。结构类命令（`node.*`）要求工程存在，绝不凭空造 `project.json`。

## 3. 与契约的偏差（诚实清单）

1. `replace` 是 L2 但 schema 里没有 `expect_hash`（一次改多个文件，没有单一 hash 可声明）：CLI 只强制 `--yes`，并建议先 `--dry-run`。
2. `node.delete` 的 schema 也没写 `expect_hash`，但 CLI 仍然强制它（文件 hash 可算）。P0 契约可考虑补上。
3. `node.reorder` 只把顺序写进 manifest；`Project::rescan` 会按路径重排 children，所以顺序不持久——输出里 `persisted:false` 明示。要真持久化需要 store 提供 order 字段。
4. `doc.save` 在 CLI 无内存缓冲，语义收敛为「有 WAL 待落盘就重放，否则报无改动」。
5. `gui.open/status` 已从"命名管道（GUI 侧要挂服务端）"改成**状态文件 + 再起一个 exe**：`gui.status` 读 GUI 节流写出的 `%LOCALAPPDATA%\orditex\gui-status.json`（30 秒不更新即判死），`gui.open` 起 `orditex.exe <path>` 由单实例机制转交、自己不等子进程。这样 CLI 不需要 GUI 配合就能回答"窗口在不在、光标在哪"，也不再要求两侧同时升级。找 exe 的顺序：`ORDITEX_GUI_EXE` → 同目录 → PATH；设了 `ORDITEX_GUI_EXE` 而不存在时直接报 2，不静默回退。
6. 快照容器沿用 store 的 `.md.lz4`（zstd 需要 C 编译器，本机不可用）。
7. 大文件（> 5 MiB，`CHUNK_THRESHOLD`）默认只读 → `read_only(9)`；`--allow-large` 可强制整篇载入。
8. 表外 CLI 专用命令：`commands` / `audit` / `version` / `help`（不改契约的元操作）。