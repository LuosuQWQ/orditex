> 归档（2026-12-15）：历史资料，**默认不读**；当前入口见 [docs/40-最终交接.md](../40-最终交接.md)。
>
# 05 · Word（.docx）兼容方案

> 2026-12-10 · 需求重新界定：「富文本不是本质，本质是**需要的时候能兼容 Word 格式**」
> 本文件含 4 组实测证据（本机 Word 16.0.20326.20440 + WordCraft 0.21.0 双向验证）

## 1. 需求重新界定

| | 富文本（原 R6） | Word 兼容（新 R6） |
|---|---|---|
| 是什么 | 产品的主编辑模型 | **旁路能力**，需要时才用 |
| 谁在写 | orditex 内的排版引擎 | 外部工具（Word / WPS / WordCraft） |
| 数据在哪 | 我们自己的格式 | `.docx` 文件本身 |
| 成本 | +8 周，且反噬 R3 / R5 | **+4.5 周，主链路不受影响** |

**结论**：把它当**格式通道**而不是编辑模型。主链路仍是明文（agent / rg / git 可用），docx 是一条进出口。

## 2. 兼容的四个等级

| 等级 | 能力 | 用户感受 | 成本 | 做不做 |
|---|---|---|---|---|
| L0 导出 | md → docx，样式来自模板 | 「能交出去」 | 1 周 | ✅ |
| L1 导入 | docx → md，标题/列表/表格/图片保留 | 「能看能改」 | 1.5 周 | ✅ |
| **L2 外科式编辑** | 打开 docx 改字，保存回 docx，其余原样 | 「像改 txt 一样改 docx」 | 2 周 | ✅ |
| L3 原生富文本 | 在 orditex 里排版 / 样式 / 修订 / 批注 | 等于重写 Word | +8–12 周 | ❌ |

## 3. 证据链（全部本机实测）

### E1 · Word 自己保存时会把句子切碎
用 Word COM 生成一句「普通 + **加粗** + 普通 + *斜体* + 普通」，保存后解析 `word/document.xml`：

```
[p0] runs=5
    '这是一段普通文字，其中包含'      props=['rFonts']
    '加粗片段'                    props=['rFonts','b']
    '，然后恢复正常。第二句有一个'    props=['rFonts']
    '斜体词'                      props=['rFonts','i']
    '结束。'                      props=['rFonts']
```
→ **一句话不是一段文本，是 5 个 run**。任何"按整段替换"的实现都会把用户的粗体吃掉。

### E2 · 不同工具的产出复杂度不同（但都可补丁）
| 文件 | 来源 | 段落 | 每段 run 数 | document.xml |
|---|---|---|---|---|
| `data/ref-sample.docx` | python-docx | 8 | 1 | 3.8KB |
| `work/word-test/word-authored.docx` | **Word 16** | 2 | 1–5 | 3.8KB |
| `D:\Desktop\新建 WordCraft 文件.docx` | **WordCraft** | 1（空） | 0 | 2.5KB |

### E3 · 别相信解析器的输出格式
lxml `pretty_print` 把空段落打印成 `<w:p/>`，**原始字节其实是 `<w:p></w:p>`**。
→ 补丁必须按**原始字节**匹配，不能在序列化结果上做字符串替换。

### E4 · 双向验证（关键）
- PoC-1 `work/poc-docx-patch.py`：在 Word 生成的文档里只改 1 个粗体 run 的文本 → **Word 正常打开、段落数不变、粗体保持、无「需要修复」提示**
- PoC-2 `work/poc-docx-insert.py`：往 **WordCraft 写的空 docx** 里插入两段（一段普通、一段加粗），其余 zip 条目逐字节照抄 →
  - **Word 打开**：2 段，`bold=0 / bold=-1`，文本正确
  - **WordCraft 打开**：正常渲染，粗体正确（截图 `out/refs/wordcraft-crosscheck.png`）

→ 说明「就地打补丁」这条路在两个不同实现的 docx 上都成立。

## 4. 两条实现路线

| 路线 | 依赖 | 保真度 | 代价 | 结论 |
|---|---|---|---|---|
| pandoc 子进程 | 外部二进制 ~150MB | 导入导出高 | 破坏单 exe；本机**未安装** | 作为可选增强（检测到就用） |
| **原生 Rust**：`zip` + `quick-xml` 读，`docx-rs` 写 | 纯 Rust，+1–2MB | 导出好 / 导入中 / 补丁高 | 自研 | **主选** |
| Word COM 自动化 | 必须装 Word | 最高 | Windows only | 只用于测试对拍 |

crate 现状（2026-12-10 查 crates.io）：`docx-rs` 0.4.22（4.17M 下载，2026-07 更新）、`quick-xml` 0.42、`zip` 9.9、`roxmltree` 0.21。`dotext` 已死（2017）。

## 5. L2 外科式编辑的设计

**两层模型**：

| 层 | 内容 | 谁用 |
|---|---|---|
| 文本层 | 段落可见文本序列（跨 run 拼接） | 编辑器、agent、搜索 |
| 结构层 | `document.xml` 原始 DOM/字节（保留一切未知内容） | 保存时才动 |

**保存流程**（只对改动过的段落做）：
1. 变更落在单个 run 内 → 直接改该 `<w:t>`（并补 `xml:space="preserve"`）
2. 变更跨 run → 定位受影响 run 区间，新文本写进第一个 run，其余 run 抹掉对应文本（**保留其 rPr 与非文本子元素**）
3. 新增段落 → 复制相邻段落的 `<w:pPr>`，保证样式一致
4. 其余 zip 条目逐字节照抄（含 `[trash]/0000.dat` 这类 STORE 条目）

**必须处理的坑**：
- `xml:space="preserve"`：不设会吃掉首尾空格
- Word 的 rsid 会把 run 切碎 → 匹配必须跨 run
- 书签 / 批注 / 域（`w:fldChar`）夹在 run 之间 → 替换不能越过这些边界
- WPS / WordCraft 产出的 docx 结构略异 → 「未知内容不动」策略天然兼容
- 加密 / 只读建议 / IRM → 直接拒绝并给出明确提示
- 图片：`word/media/*` 只做搬移，不解码

## 6. 与既有需求的关系

| 需求 | 影响 |
|---|---|
| R5 agent CLI | docx 也能被 agent 改：走文本层寻址 + 同一条命令总线；但**只允许文本级修改**，禁止样式/结构变更 |
| R3 大文件 | docx 不进大文件通道；`word/document.xml` 解压后 >5MB 直接拒绝，提示「另存为 md」 |
| 主链路 | 不变：`.md` / `.txt` 仍是唯一真相源 |
| R1 外观 | 不变：不做工具栏。docx 打开时状态栏显示 `DOCX · 可编辑文本` 徽章 |

## 7. 成本与排期

L0 1 周 + L1 1.5 周 + L2 2 周 = **4.5 周**（原 M6 只排了 1 周，需扩）。
项目总工期从 14.5 周 → **17.5 周**。

## 8. 待确认

1. 要不要 L2（原位改 docx），还是只做 L0+L1（改 docx 必须先转 md）？**建议要 L2**——这是「至少在我需要的时候」的实质。
2. docx 导出用哪个样式模板：内置一份 `reference.docx`，还是让用户指定？建议内置 + 可覆盖。
3. 是否支持 `.doc`（Word 97-2003 二进制）？**建议不支持**，提示用 Word 另存为 docx。二进制格式是另一个量级的工程。

## 9. 证据文件

- PoC：`work/poc-docx-patch.py`、`work/poc-docx-insert.py`、`work/inspect-word-run.py`、`work/check-raw.py`
- 产物：`work/word-test/{word-authored,word-patched,wordcraft-filled}.docx`
- 截图：`out/refs/wordcraft-crosscheck.png`
- 设计图：`out/design/07-docx方案.png`
