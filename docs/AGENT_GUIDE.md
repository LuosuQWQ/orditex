# Orditex Agent / CLI 指南

本文给 AI Agent、自动化脚本和希望把 Orditex 接入工作流的开发者。目标不是列举全部旗标，而是说明：**怎样安全、可验证地让机器读写一部长篇工程，而不破坏人的文稿。**

> 适用版本：Orditex `0.2.2`，可执行文件 `orditex-cli.exe`（随发布 zip 提供，无外部依赖）。界面截图、功能总览与下载见 [项目 README](../README.md)。历史设计与交接记录见 [PLAN.md](../PLAN.md)。

## 1. 给 Agent 的三十秒结论

- Orditex 是本地纯文本写作工作台。工程是一个目录，正文是普通 `.md` 文件，`.orditex/` 保存清单、快照、归档、索引和锁等元数据。
- `orditex-cli.exe` 是独立控制台程序；调用它不需要先启动 GUI。它是普通进程，不提供网络服务、MCP server 或后台 daemon。
- **先读后写**：`proj.info` / `doc.read --json` 获取事实和内容哈希；小改优先 `doc.patch` 等 L1 操作，不直接覆盖整个文件。
- **尊重内容哈希**：`--expect-hash` 不匹配返回退出码 `3`。这不是重试信号，而是并发修改信号：重新读取、重新基于最新内容生成补丁。
- **尊重锁**：退出码 `4` 表示 GUI 或其他进程持有写锁。等待、告知用户或改为只读，不要删除 `.orditex/locks` 绕过。
- **默认不破坏**：L1 写入自动快照；L2 除多目标 `replace` 外必须 `--expect-hash`、`--yes` 且先强制快照（`replace` 例外见第 4 节）。不要把 `--yes` 当作绕过校验的开关。
- 面向程序解析时始终加 `--json`；批量输出可用 `--dry-run` 预演。失败必查 `ok`、`code`、`error`，不要只看进程有没有启动。

## 2. 获取与调用

发布 zip 解压后包含两个文件：

```text
orditex.exe       # GUI，普通用户双击
orditex-cli.exe   # 本指南的对象；可将所在目录加入 PATH
```

PowerShell 中直接调用：

```powershell
.\orditex-cli.exe --help                     # 总览与退出码
.\orditex-cli.exe commands --json            # 机器可读命令表
.\orditex-cli.exe doc.patch --help           # 单条命令的参数与危险级
.\orditex-cli.exe proj.info .\小说.orditex --json
```

项目内文档路径通常相对当前工程根目录，或相对于当前工作目录（把 CLI 的当前目录切到工程根最省心）。含空格、中文或点号的路径按 PowerShell 规则加引号。Windows 控制台默认编码可能不是 UTF-8；需要管道处理中文 JSON 时建议 `chcp 65001` 或使用支持 UTF-8 的终端。

## 3. JSON 信封与退出码

加 `--json` 后，CLI 输出单个 JSON 对象，适合 `ConvertFrom-Json`、`jq` 或任意语言解析。成功响应形状：

```json
{
  "audit": null,
  "code": 0,
  "data": { "title": "山海邮局", "docs": 8, "missing": [], "conflicts": 0 },
  "ok": true
}
```

`data` 的具体字段随命令变化。例如 `doc.read --json` 会给出 `text`、`lines`、`chars`、`words`、`bytes`、`encoding`、`newline`、`hash`、`start`、`end`；`search --json` 给出 `hits[]`，每条含 `path`、`line`、`col`、`byte`、`len`、`match`、上下文字段。不要依赖可能演进的额外字段；先以 `ok` 判断成败。

错误时 `ok=false`、`code` 非零，`error` / `message` / `slug` 描述类别。还可能带 `audit`。进程退出码更有语义：

| 退出码 | 含义 | Agent 应做什么 |
|---:|---|---|
| `0` | `ok` 成功 | 读取 `data`，必要时回读验证 |
| `1` | `general` 参数错或内部错误 | 查 `message`，查 `--help`；不要盲目重试同一命令 |
| `2` | `not_found` 路径、锚点或命令不存在 | 用搜索/列目录核对路径与标题，不要猜文件名 |
| `3` | `hash_mismatch` 内容哈希不符，或 L2 未给哈希 | 重新 `doc.read`；基于最新内容重做编辑计划，绝不覆盖他人修改 |
| `4` | `locked` GUI 或另一进程持有写锁 | 等待、读取 `gui.status` 或请用户处理，不删锁文件 |
| `5` | `permission_denied` 只读文件或无权限 | 检查文件属性/ACL；不要擅自提权 |
| `6` | `unsupported_format` 扩展名不支持 | 选择支持的目标格式或走导入/转换路径 |
| `7` | `conflict` 无法自动解决，如目标已存在 | 改用新名称或询问用户，不强行覆盖 |
| `8` | `out_of_range` 偏移/行列越界 | 重新读取真实行号、字节偏移或范围 |
| `9` | `read_only` 文档被只读打开 | 停止写该文档，或明确由用户解除只读 |

## 4. 风险分级与通用旗标

| 级别 | 含义 | 典型命令 |
|---|---|---|
| **L0 只读** | 无副作用，用于观察 | `doc.read`、`doc.stat`、`proj.info`、`proj.open`、`search`、`gui.status`、`watch`、`snapshot.list/diff` |
| **L1 可逆** | 修改前自动快照，可回退 | `doc.patch`、`doc.insert`、`doc.delete`、`doc.save`、`doc.save_as`、格式化、`node.*`、`snapshot.create`、`export` |
| **L2 不可逆** | 高风险，必须确认并留快照；单目标 L2 还须哈希校验 | `doc.write`、`node.delete`、`replace`、`snapshot.restore` 等；以 `--help` 的危险级为准 |

通用旗标：

- `--json`：机器可读信封。
- `--dry-run`：只报告计划与影响，尽量不落盘；用于预演高风险操作。
- `--yes`：显式确认。L2 命令缺它应被拒绝，而不是自动补。
- `--expect-hash <FNV-1a 16位十六进制>`：乐观并发校验。L1 可选但推荐；L2 除多目标 `replace` 外必填（`replace` 没有单一哈希，只要求 `--yes` 并建议先 `--dry-run`；以 `replace --help` 的守卫为准）。哈希可从最近一次 `doc.read --json` 的 `data.hash` 取得。

> L2 的唯一例外：`replace` 是多目标批量替换，没有单一文档哈希可声明，CLI 守卫只要求 `--yes` 并建议先 `--dry-run`；其它 L2（如 `doc.write`、`node.delete`、`snapshot.restore`）仍要求 `--expect-hash` + `--yes`。以 `<命令> --help` 的实际守卫为准。

`--dry-run` 与 `--json` 都不等于授权写入。Agent 做批量改动前应先确认用户意图、目标目录与可恢复点。

## 5. 命令地图

运行 `orditex-cli.exe --help` 可看到核心 42 条动作；另有一组表外命令。不要从本文猜旗标，以实际的 `<命令> --help` 为唯一事实源。

### 工程与导航

| 命令 | 作用 |
|---|---|
| `proj.new <dir> --title <名称>` | 新建原生工程 |
| `proj.open [<dir>] --json` | 打开并核对清单、缺失项、冲突；报告 `docs` / `folders` / `missing` / `conflicts` |
| `proj.info [<dir>] --json` | 工程标题、版本、目录树、设置；只读概况首选 |
| `node.create <parent> --title <标题> --kind <doc/folder>` | 新建节点；父路径空串表示根 |
| `node.rename` / `node.move` / `node.reorder` / `node.delete` | 结构化树操作 |
| `node.meta.get` / `node.meta.set` | 读取/设置标签、状态（草稿/修订/定稿）、摘要、关键词 |
| `saved.favorite.*` | 收藏清单/增删切换；与 GUI 卡片星标读取同一 `.orditex/favorites.json` |
| `search <query> [--root <dir>]` | 全库搜索；支持 `--regex`、`--context`、`--limit` |
| `watch [<root>] --json-lines` | 轮询监听变更；支持 `--interval-ms`、`--settle-ms`、`--once`、`--limit` |

### 读取与编辑

| 命令 | 作用与要点 |
|---|---|
| `doc.read <path> [--range 锚点] [--context N] --json` | L0；返回正文、统计、编码、换行、哈希和绝对路径（`abs`） |
| `doc.stat <path>` | L0；仅状态与统计 |
| `doc.patch <path> --range <锚点> --text <文本>` | L1；定点替换。`--text -` 从 stdin 读，避免 shell 转义长文 |
| `doc.insert` / `doc.delete` | L1；插入或删除片段；使用真实锚点/偏移并带哈希 |
| `doc.write <path> --from <文件或-> --expect-hash <hash> --yes` | L2；整篇覆盖，仅在确实需要重写全文时使用 |
| `doc.save` / `doc.save_as` | 保存或另存副本；冲突时遵守退出码，不覆盖同名 |
| `fmt.bold` / `italic` / `strike` / `inline_code` | L1；行内格式 |
| `fmt.heading` / `list_bullet` / `list_ordered` / `quote` / `code_block` / `link` / `table` / `clear` | L1；块级格式与清理 |

### 版本、成稿与统计

- `snapshot.create <path> [--label <标签>]` / `snapshot.list` / `snapshot.diff`：创建、列出、比较版本快照。`snapshot.restore` 属 L2，需哈希与确认。
- `replace`：项目内批量替换，L2；先 `search --json` 核对命中，再考虑范围与哈希。
- `export [<path>] <out> --target md/docx/html/plain [--preset <名称>]`：导出单篇或成稿；`--dry-run` 先看计划。
- `compile`：按 Binder 顺序合成成稿（Markdown / docx / HTML）并返回字数汇总。参数见 `compile --help`。
- `stats.show` / `stats.goal` / `stats.record`：今日已写、目标与逐章统计；普通审阅无需写统计记录。
- `saved.list/add/remove/rename/run`：保存的搜索；`saved.favorite.list/add/remove/toggle`：收藏文档。
- `trash.list/restore/delete/empty` 与 `archive.list/restore <path>`：旧回收站与归档区扩展命令；永久删除必须 `--yes`。归档还原先 `archive.list` 核对路径。
- `audit`：读取操作审计记录；需要追溯自动快照与修改时使用。
- `gui.open` / `gui.status`：请求 GUI 打开，或读取窗口当前文档、光标、行列等状态。`gui.status` 适合回答用户现在写到哪；没有运行中的 GUI 时不要假设一定有数据。

> 相对图片解析（v0.2.1 起）：整书 `compile` 的 docx/html 图片按工程根优先，根目录没有该文件时回退章节目录；Markdown 合成结果保留原相对引用。

## 6. 推荐的 Agent 工作流

以下 PowerShell 示例假设当前目录已是 Orditex 工程根：

```powershell
# 1. 了解工程与确认目标存在
.\orditex-cli.exe proj.open --json
$doc = ".\orditex-cli.exe"   # 实际建议写成可执行文件绝对路径
& $doc search "旧称呼" --root . --json

# 2. 读取目标，保存原文与当前哈希作为编辑基线
$read = & $doc doc.read "第一卷/第一章.md" --json | ConvertFrom-Json
if (-not $read.ok) { throw "read failed: $($read.message)" }
$hash = $read.data.hash

# 3. 小范围定点修改，附带 expect-hash；修改会触发自动快照
& $doc doc.patch "第一卷/第一章.md" --range "L12:3-L12:18" --text "新的句子" --expect-hash $hash --json

# 4. 回读验证实际结果与字数/哈希变化；失败则检查退出码
& $doc doc.read "第一卷/第一章.md" --json
```

工具调用可以接受的是退出码而不只是 stdout。若退出码为 `3`，重新读取后重新定位范围；若为 `4`，告诉用户文件正被编辑器占用；若为 `8`，不要重试同一越界偏移。

**批量修改之前**

1. 先 `snapshot.create` 给要动的文档留可读标签，或使用 `export`/工程备份保留副本。
2. `--dry-run` 预演范围；小批量先做一篇并回读验证，再扩展。
3. 不要把 Markdown 当 HTML 整体重排；目标是最小 diff，保留原文用词、换行风格、BOM、行尾和编码。注意 `doc.patch` 行列为 1 起算，字节偏移与字符列可能是不同单位；范围不确定先用 `doc.read --range` 验证锚点。
4. 不直接编辑 `.orditex/project.json`、`.orditex/wal`、`.orditex/history`（统一版本历史与内容块）、`.orditex/snapshots`（旧快照兼容区）、`.orditex/index`、锁或归档 JSON；通过 CLI/GUI 修改。直接写 `.md` 绕过 WAL/快照会丢失审计与并发保护。

## 7. 工程在磁盘上的样子

```text
我的小说.orditex/
├─ .orditex/
│  ├─ project.json        # 工程清单根，不应当手改
│  ├─ favorites.json      # 每工程独立的卡片收藏
│  ├─ wal/ chunks/        # 编辑日志与恢复数据
│  ├─ history/            # 统一版本历史与内容块（当前写入）
│  ├─ snapshots/          # 旧快照兼容区
│  ├─ archive/            # 归档区（归档文档实际存放处）
│  ├─ saved-searches.json # 保存的搜索
│  └─ locks/              # 并发写锁
├─ 第一卷 · 潮汐来信/
│  ├─ 第一章 灯塔下的邮差.md
│  └─ 第二章 寄往北方的信.md
└─ 设定集/
   ├─ 世界观.md
   └─ 人物表.md
```

- 标题与文件名可以不同；CLI 的路径以实际相对文件路径为准。用 `proj.info --json` 的 `tree[].path/title` 对照，不要靠标题猜路径。
- 归档文档存放在 `.orditex/` 内，不在普通目录；移动或还原归档通过 `archive.restore` 或 GUI。
- 普通文件模式（不在工程内的 `.md`/`.txt`）由 GUI 直接编辑；CLI 多数工程命令需要工程根或当前目录上下文。批处理应明确使用原生工程，不要把任意目录当成工程。纯文件模式的写锁与崩溃恢复 WAL 存放在 `%LOCALAPPDATA%\orditex\standalone\`（按文件路径隔离），不在文稿目录生成 `.orditex`；`doc.stat` 对独立文件会读取该锁状态，独立文件仍不允许 CLI 写入。
- 上表只列常见成员，实际还有索引、元数据等由软件管理的内容；目录组织可能随版本演进，不要写代码硬依赖内部布局，除只读核对和备份外一律走 CLI/GUI。

## 8. 绝对不要做的事

- **不要**为追求「清空残留」而删除 `%LOCALAPPDATA%\orditex` 或工程的 `.orditex/`。那会一并删掉版本历史、归档、回收站和未保存草稿。GUI 的「清空用户数据…」是需要弹窗确认的强操作，不是 Agent 日常清理步骤；没有用户明确指令绝不可触发。
- **不要**调用 `orditex.exe --uninstall` 当普通清理；它只移除文件关联注册表项。`--install/--uninstall` 不应由 Agent 自动执行。
- **不要**绕过退出码 `3`/`4`/`5`/`9`：不要改写哈希、删除锁、清除只读位或提权来让写入成功。
- **不要**运行 `cargo clean` 或删除项目 `target/` 作为清理手段；那是开发构建缓存，不是产品残留。
- **不要**把用户未公开的文稿、路径、最近记录或 token 写进日志、提交、issue 或第三方服务。调用第三方模型或云服务前遵循用户的数据授权。
- GUI 使用 `%LOCALAPPDATA%\orditex` 保存界面状态；CLI 本身无遥测。诊断日志环境变量是开发用途，生产自动化不需要开启。

## 9. 限制与集成建议

- 版本 `0.2.1` 的 CLI 是本地一次性命令模型，不是常驻 API。需要持续监听时用 `watch --json-lines`，按 `--settle-ms` 合并一次保存的多次写入，并设置合理的 `--interval-ms` 与 `--limit`，避免忙轮询。
- 命令与输出字段可能随版本增加；用 `commands --json`、`<命令> --help` 和真实 `--json` 响应探测能力，不要用正则解析面向人的帮助文本。
- 没有内置网络接口、账户系统或云端同步。若接入自有 Agent 框架，由宿主负责权限、超时、审计与用户确认；模型只拿完成任务所需的最小文稿片段。
- 没有通用 Scrivener 导入器；转换其他软件工程属于独立迁移任务，需保留源只读与备份，不应当当作常规 CLI 写入反复试验。
- 当前可执行文件未签名；下载和部署时核对 Release 校验值。Windows 路径不区分大小写但归档/收藏路径以清单保存的相对路径为准。

### Agent 操作核对清单

- [ ] 已确认用户要改的工程与文件名，并读取过最新内容与哈希。
- [ ] 变更范围最小；文本从文件/stdin 传递时注意 UTF-8。
- [ ] 写前有可回退点；L2 操作已完成 `--dry-run` 审核并得到明确授权。
- [ ] 检查退出码与 `ok`；写后回读验证并报告实际改动，而不是假设成功。
- [ ] 未触碰用户文稿之外的数据，未清理 `.orditex`、appdata、注册表或构建缓存。

---

相关文档：[项目 README](../README.md) · [用户使用指南](USER_GUIDE.md) · [文档索引](README.md)
