# 契约变更日志

> 规则：任何 breaking change 都要在这里记一行，并把 `CONTRACT_VERSION` +1。
> 格式：`v<版本> · <日期> · <改了什么> · <影响哪些包>`

## v1 · 2026-12-10 · 契约首次冻结 · 影响 P1–P10

- 建立 `orditex-core`：`TextBuffer` / `Doc` / `Selection` / `Anchor` / `CommandId` / 磁盘格式 / 错误码
- 15 个单测覆盖：锚点解析、区间解析、命令 id 唯一性、不可逆命令必须要求 hash、manifest 往返、slug 稳定、WAL 往返、缓冲区替换与边界、锚点解析到字节
- `StringBuffer` 作为测试替身提供（非生产实现）
