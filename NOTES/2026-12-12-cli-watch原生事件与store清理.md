# F1 / E1 / E3：watch 走原生事件、撤销回干净态复查、快照目录级清理

日期：2026-12-12 · 范围：只动 `crates/orditex-cli`、`crates/orditex-store`

## F1 `watch` 从轮询换成 ReadDirectoryChangesW

- 文件：`crates/orditex-cli/src/cmds/watch.rs`（整体重写，旧轮询逻辑保留成 `run_poll`）
- 手写 FFI：`CreateFileW`(FILE_LIST_DIRECTORY + FILE_FLAG_BACKUP_SEMANTICS + OVERLAPPED)
  → `ReadDirectoryChangesW` → `WaitForSingleObject` → `GetOverlappedResult` → `CloseHandle`，
  另加 `CreateEventW` / `ResetEvent` / `CancelIo`。`#[link(name="kernel32")]`，没加任何 crate。
- 为什么用 overlapped：同步版 RDCW 会一直阻塞，没法同时做「等事件」和「到点兜底重扫」。
  挂完成事件后就能 `WaitForSingleObject(interval)`，超时也醒。
- 通知只当「该扫了」的信号，created/changed/removed 仍由**扫描差异**判定：
  重命名、一次保存写两次、批量替换都不会变成重复或丢失事件，JSONL 契约不变。
- `--settle-ms` 保留，实现成 `Batch`：同一路径去重、距最后一条事件满 settle 才算一批；
  另有 8 个窗口的上限，持续写入时不至于一条都发不出去。
- 兜底节拍：主路径靠通知即时醒，空闲**不扫盘**；只有连续超时才按 10×interval（≥2s）慢速重扫，\r\n  应付网络盘/挂载点吃掉通知。RDCW 缓冲区溢出（0 字节）会立刻触发一次全量扫。\r\n- 非 Windows：`#[cfg(windows)]` 圈住 FFI 与 `run_native`，`run_poll` 才是默认路径；
  Windows 上拿不到目录句柄（网络盘/被拦）也自动退回轮询。

实测（真跑二进制，非单测）：空闲 1.5s → 0 条输出；连写两次同一文件 → 只出 1 条 `changed`；
新建→删除各自 1 条；`stderr` 显示 `ReadDirectoryChangesW`，退出码 0。

## E1 撤销回干净态要重新比磁盘

- 新文件：`crates/orditex-store/src/external.rs`，`needs_recheck(...) -> bool`。
- 语义：只在 `was_dirty && !now_dirty` 那一瞬返回 `saved_stamp != disk_stamp`。
  一直脏、刚变脏都不查（界面本来就写着"有改动"，不存在静默覆盖）。
  `Option` 缺失按保守方向走（宁可多读一次盘）。
- 6 个单测：磁盘变了→true、没变→false、一直脏→false、刚变脏→false、
  时间戳缺失保守→true、文件消失→true。
- 接线位置说明：CLI 每次调用都是新进程，没有会话内的 `dirty`，所以这里交付的是可被
  GUI（`orditex-core::Doc`）直接调用的纯判据，没有硬塞进 `doc.save`。

## E3 快照目录级清理

- `crates/orditex-store/src/snapshot.rs`：新增自由函数 `prune(dir, keep_days, keep_count) -> io::Result<usize>`。
- 规则：新→旧保留 `keep_count` 个 ∪ 未过 `keep_days` 的；**永远至少留 1 个**；返回删掉的文件数。
- 按快照 id 分组：`<id>.json` + `<id>.md.lz4` 同生共死，避免"元数据还在、正文没了"的坏快照。
- 5 个单测（`File::set_modified` 造 mtime，不引 crate）：近期+数量、全过期按数量、
  至少留一份、配对一起删、目录不存在/都还年轻。

## 结果

- `cargo test -p orditex-cli -p orditex-store`：cli **106 通过**（+7，另 +1 ignored 真实事件测试）、
  store **97 通过**（+11），合计 203 通过 / 8 ignored，0 失败。
- 未跑 `cargo build --release`（会锁 exe）。
- 顺带观察：本会话期间 `orditex-convert` / `orditex-gui` 有别的写入（另一个 agent 并行），
  本次任务没有碰它们。
