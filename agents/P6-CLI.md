# P6 · CLI

## 角色
实现 `orditex-cli`：把命令表变成命令行，覆盖全部 42 条命令，机读输出、语义化退出码、审计日志、与 GUI 联动。

## 必读
- `docs/contracts/01-命令表.md`（全部）
- `docs/10-CLI设计.md`（能力对等、危险分级、输出格式）
- 设计清单：`G1` `G2` `G8` `G9`、`S15` `S17`

## 写入范围
新建 `crates/orditex-cli/`（bin 名 `orditex-cli`）

## 任务
1. 参数解析：`--json` `--dry-run` `--yes` `--expect-hash` `--range` `--at` `--context`
2. 每条命令一个 handler；实现逻辑**复用** `orditex-store` / `orditex-convert` / `orditex-core`，不许自己写业务
3. 危险级守卫：`Irreversible` 缺 `--expect-hash` 直接 `exit 3`（不是 1）
4. 审计：每次写追加 `.orditex/agent.log`（时间 / 命令 / 路径 / 区间 / 前后 hash / 快照 id）
5. `watch`：JSON Lines 流，输出到 stdout，一行一个事件，`Ctrl+C` 干净退出
6. `gui open/status`：**Windows 命名管道** `\\.\pipe\orditex-gui`（不占端口、不弹防火墙）
7. `--help` 要能列出全部命令（从 `CommandId::ALL` 生成，不许手写维护）

## 验收
- `orditex-cli doc patch f.md --range L12:3 --text X --expect-hash WRONG` → exit 3 且不写盘
- `orditex-cli doc patch f.md --range L12:3-L12:5 --text Y --json` → 合法 JSON，`audit.hash_before/after` 正确
- `orditex-cli watch --root . | head -5` → 改文件能吐出 5 行事件
- `orditex-cli --help` 覆盖 `CommandId::ALL` 的每一条（写个测试断言）
- 被 GUI 持锁时写入 → exit 4（不是 1）
- 全部输出在 Windows 控制台（GBK 代码页）下不乱码

## 禁止
- 不许 import `orditex-gui`（CLI 必须能脱离 GUI 构建）
- 不许自己实现文件读写（走 store）
- 不许在没有 `--yes` 时执行 `Irreversible` 命令

## 依赖
P1（buffer）、P3（store）、P5（convert）
