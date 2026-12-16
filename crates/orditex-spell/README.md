# orditex-spell

> 分类：项目（crate） · 状态：active

- **一句话**：给中英混排文本做拼写检查，汉字一个不碰，只标英文片段。

## 用法（调用方接法）

```rust
use orditex_spell::SpellChecker;

let sc = SpellChecker::load(&data_dir.join("dict"));   // dict/ 里放 *.dic，一行一个词
let hits = sc.check(&text);                             // Vec<Misspelling>，start/end 是字节偏移
for m in &hits {
    painter.highlight(text[m.start..m.end]);            // 直接拿字节区间切片
}
```

`check` 是纯函数、无状态、可随时重入：一次调用扫一遍文本，O(文本长度)。
1 MB 中英混排 release 下约 4.7 ms，可以每帧或每次停顿后跑一遍。

## 规则（详见 `src/lib.rs` 顶部表格）

- 汉字/日文/韩文只当分隔符，不检查 → `使用Rust写` 里只查 `Rust`
- 只认 ASCII 字母 + 撇号（`don't` 是一个词，弯撇号 `’` 也认）
- 跳过：含数字（`h264` `2024`）、≥2 字母全大写（`API`）、词内出现第二个大写（`spellCheck`）、
  URL/邮箱、路径/标识符（`a/b`、`foo_bar`、`lib.rs`）、行内代码、围栏代码块
- 词表大小写不敏感；`'s`、`-s`、`-es`、`-ies`、`-ed`、`-ing`、`-ly` 靠规则还原，词表只存原形
- 返回的偏移一定落在 UTF-8 字符边界上

已知取舍：`tHe` 这种全词大小写错位会被放过（不叫拼写错误）；未闭合的反引号会吞掉该行剩余部分。

## 词表

`dict/en_common.dic`：3634 词 / 约 25 KB，一行一个、全小写、无变形。

重新生成（离线、不联网）：

```text
python scripts/gen-dict.py     # 词源写在脚本里的 SECTIONS，去重排序后覆盖写 .dic
```

## 测试 / 基准

```text
cargo test -p orditex-spell                                          # 20 个用例 + 1 个 doctest
cargo test -p orditex-spell --release -- --ignored --nocapture        # 1MB 基准
```
