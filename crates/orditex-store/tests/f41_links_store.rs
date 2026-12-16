//! F-41 后端铺垫：工程体检 `check_project` 的相对 Markdown 断链检查（`link.broken`，只报告、不改稿）。
//! 覆盖：正常相对链接 / 缺失 / 中文路径 / 空格 / 百分号编码 / 反斜杠转义与 Windows 分隔符 / 锚点与查询 /
//! 外链与其它 scheme / 绝对路径 / 越界 / 代码块与行内代码 / HTML 注释 / 转义链接 / 引用式定义 /
//! 去重与计数 / 嵌套图片 / 列表与引用里的真实链接 / 归档策略 / UTF-16 稿件 / 与 fix 的隔离。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use orditex_store::health::{check_project, fix_project, HealthItem, HealthReport, Severity};
use orditex_store::Project;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn tmp(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("orditex-f41-links-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(p, bytes).unwrap();
}

fn write_str(root: &Path, rel: &str, body: &str) {
    write(root, rel, body.as_bytes());
}

/// 建一个真工程：先把所有文件（稿件 / 外部资源）写好，再 `Project::create` 登记 manifest。
fn fixture_text(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = tmp(tag);
    for (rel, body) in files {
        write_str(&dir, rel, body);
    }
    Project::create(&dir, "F41 链接体检测试").unwrap();
    dir
}

fn links(r: &HealthReport) -> Vec<&HealthItem> {
    r.items.iter().filter(|i| i.code == "link.broken").collect()
}

fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, fs::read(&p).unwrap()));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

fn assert_item_shape(it: &HealthItem, src: &str) {
    assert_eq!(it.code, "link.broken");
    assert_eq!(it.severity, Severity::Warning, "断链是 warning：{it:?}");
    assert_eq!(it.path, src, "path 应是来源稿：{it:?}");
    assert_eq!(it.doc.as_deref(), Some(src), "doc 应是来源稿：{it:?}");
    assert!(!it.fixable, "断链只报告、不可自动修复：{it:?}");
    assert!(it.fix_action.is_none());
    assert!(!it.advice.is_empty(), "必须给出建议：{it:?}");
    assert!(!it.message.is_empty());
}

// ============================================================ 1. 正常链接 / 非工程目标 / 各种合法写法都不误报

#[test]
fn valid_links_and_non_project_targets_are_not_reported() {
    let src = r##"# 第一章

[同目录](第二章.md)
[点斜杠](./第二章.md)
[上级](../笔记.md)
[上级锚点](../笔记.md#小节)
[查询](../笔记.md?raw=1#x)
[查询锚点](../笔记.md?raw=1#x#y)
[编码上级](../%E7%AC%94%E8%AE%B0.md)
[编码同目录](%E7%AC%AC%E4%BA%8C%E7%AB%A0.md)
![图](../图片/封面.png)
[带空格编码](../notes%20with%20space.md)
[尖括号空格](<../notes with space.md> "空格标题")
[转义下划线](../下划线\_文件.md)
[转义空格](../notes\ with\ space.md)
[括号文件](括号(x).md)
[标题双引号](第二章.md "第二章")
[标题单引号](第二章.md 'single title')
[标题括号](第二章.md (paren title))
[目录](../图片)
[目录斜杠](../图片/)
[自己](第一章.md#top)
[当前目录](./)
[上级目录](../)
[尖括号目标](<第二章.md>)
[百分比字面](../%E7%AC%94%E8%AE%B0.md#%E5%AE%89%E5%85%A8)
![带标题图](../图片/封面.png "封面")

外链与其它 scheme（都不是工程内相对目标）：
[HTTP](http://example.com/缺失.md) [HTTPS](https://example.com/a%20b.md) [mailto](mailto:someone@example.com)
[FTP](ftp://host/x.md) [tel](tel:+8612345) [data](data:image/png;base64,AAAA) [file](file:///C:/x.md)
[自定义 scheme](obsidian://open?vault=x&file=缺失) [JavaScript](javascript:void(0)) [大写HTTP](HTTP://example.com/x.md)

绝对 / 越界 / 空 / 纯锚点：
[绝对](/etc/passwd) [绝对根](/缺失.md) [盘符](C:/Users/x/缺失.md) [反斜杠盘符](C:\Users\x\缺失.md)
[UNC](\\server\share\缺失.md) [协议相对](//example.com/缺失.md) [越界](../../外面.md) [编码越界](..%2F..%2F%E5%A4%96%E9%9D%A2.md)
[纯锚点](#section) [纯锚点井号](#) [纯查询](?raw=1) [空]() [空尖括号](<>) [空白](   ) [空白尖括号](< >)
[空格隔开] (缺失.md) [无定义引用][没有定义的标签] [快捷引用] [[维基链接]] ![只有alt]

行内代码里的不算：`[行内代码](缺失示例.md)`；旧式转义不算：\[转义](缺失示例2.md)、[文字]\(缺失示例3.md)。
"##;
    let dir = fixture_text(
        "valid",
        &[
            ("笔记.md", "# 笔记\n"),
            ("notes with space.md", "space\n"),
            ("下划线_文件.md", "u\n"),
            ("第一卷/括号(x).md", "paren\n"),
            ("图片/封面.png", "pngdata\n"),
            ("第一卷/第一章.md", src),
            ("第一卷/第二章.md", "## 小节\n\n[回第一章](第一章.md)\n"),
            ("普通文本.txt", "[txt 里的方括号不是链接](不存在.md)\n"),
        ],
    );
    let r = check_project(&dir).unwrap();
    assert!(links(&r).is_empty(), "合法/非工程目标不应报断链：{:?}", links(&r));
    assert!(r.clean, "这个工程不该有任何发现：{:?}", r.items);
    cleanup(&dir);
}

// ============================================================ 2. 缺失链接：行内 / 图片 / 引用式 / 嵌套 / 列表引用 / 去重 / 只报告

#[test]
fn broken_links_are_reported_deduped_and_never_modified() {
    let src = r##"# 第一章

[缺失同目录](缺失.md)
[再写一次](./缺失.md)
[带空格](<缺失 文件.md>)
[图片缺失](../图片/不存在.png)
[引用缺失][参考缺失]
![图](缺失图片.png)
[嵌套图片链接 ![内层缺图](../图片/缺图.png)](第二章.md)
[外层缺链接 ![内层好图](../图片/存在.png)](缺失外层.md)
- 列表里的断链：[列表缺](列表缺失.md)
> 引用块里的断链：[引用缺](引用缺失.md)
- 列表项
    [缩进续行链接](续行缺失.md)
[标题](缺失标题.md "title (x)")

[参考缺失]: 参考目标缺失.md "ref title"
[没被引用的定义]: 不该报.md
[^1]: 脚注内容不是链接

脚注引用[^1]。
"##;
    let dir = fixture_text(
        "broken",
        &[
            ("图片/存在.png", "pngdata\n"),
            ("第一卷/第二章.md", "## 小节\n"),
            ("第一卷/第一章.md", src),
        ],
    );
    let before = tree(&dir);
    let r = check_project(&dir).unwrap();
    let items = links(&r);
    let mut targets: Vec<String> = Vec::new();
    for it in &items {
        assert_item_shape(it, "第一卷/第一章.md");
        targets.push(it.message.clone());
    }
    // 11 个不同的缺失目标；同一目标（缺失.md / ./缺失.md）只报一条并写明次数
    assert_eq!(items.len(), 11, "实际：{:#?}", items.iter().map(|i| &i.message).collect::<Vec<_>>());
    let joined = items.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("\n");
    let expect: &[(&str, &str)] = &[
        ("缺失.md", "第一卷/缺失.md"),
        ("缺失 文件.md", "第一卷/缺失 文件.md"),
        ("../图片/不存在.png", "图片/不存在.png"),
        ("参考目标缺失.md", "第一卷/参考目标缺失.md"),
        ("缺失图片.png", "第一卷/缺失图片.png"),
        ("../图片/缺图.png", "图片/缺图.png"),
        ("缺失外层.md", "第一卷/缺失外层.md"),
        ("列表缺失.md", "第一卷/列表缺失.md"),
        ("引用缺失.md", "第一卷/引用缺失.md"),
        ("续行缺失.md", "第一卷/续行缺失.md"),
        ("缺失标题.md", "第一卷/缺失标题.md"),
    ];
    for (raw, resolved) in expect {
        assert!(
            items.iter().any(|i| i.message.contains(raw) && i.message.contains(resolved)),
            "缺少指向 {raw} → {resolved} 的断链条目；实际：\n{joined}"
        );
    }
    let dedup = items.iter().find(|i| i.message.contains("第一卷/缺失.md")).unwrap();
    assert!(dedup.message.contains("2 处"), "同一目标两次引用应合并并注明次数：{}", dedup.message);
    assert_eq!(items.iter().filter(|i| i.message.contains("第一卷/缺失.md")).count(), 1, "同一目标只报一条");
    // 没被引用的引用式定义、脚注、存在的目标都不报
    assert!(!joined.contains("不该报"), "没被引用的定义不该被当链接：{joined}");
    assert!(!joined.contains("脚注内容"), "脚注定义不是链接：{joined}");
    assert!(!joined.contains("内层好图") && !joined.contains("图片/存在.png"), "{joined}");
    assert!(!joined.contains("第二章.md"), "存在的链接不该报：{joined}");
    // 汇总：全是 warning、0 可修；healthy 仍为 true（error 为 0）；fix 不碰它们
    assert_eq!(r.error_count, 0);
    assert_eq!(r.warning_count, 11);
    assert_eq!(r.fixable_count, 0);
    assert!(r.healthy && !r.clean);
    let f = fix_project(&dir).unwrap();
    assert!(f.receipts.is_empty(), "断链不参与自动修复：{:?}", f.receipts);
    assert_eq!(links(&f.after).len(), 11, "修复后断链仍在报告里");
    assert_eq!(fs::read_to_string(dir.join("第一卷/第一章.md")).unwrap(), src, "稿件一个字节都不能变");
    assert_eq!(tree(&dir), before, "体检 + 修复不得改动任何文件");
    cleanup(&dir);
}

// ============================================================ 3. 代码块 / 行内代码 / 注释 / 转义里的示例不误报

#[test]
fn code_blocks_inline_code_comments_and_escapes_are_skipped() {
    let src = r##"# 代码区

```
[围栏](缺失1.md)
![图](缺失2.png)
[围栏里的定义]: 缺失3.md
```

~~~markdown
[波浪围栏](缺失4.md)
~~~

  ```text
[两空格缩进围栏](缺失5.md)
  ```

````
[长围栏](缺失6.md)
```
[长围栏里的内层](缺失7.md)
```
````

行内代码：`[行内](缺失8.md)` 与 `` [双反引号里的 ` 内容](缺失9.md) `` 结束。

    [缩进代码块](缺失10.md)
    [缩进代码块第二行](缺失11.md)

<!-- [HTML 注释里的链接](缺失12.md) -->

转义写法：\[转义方括号\](缺失13.md) 与 [文字]\(缺失14.md) 不是链接。

## 真正要报的

[代码区之后的真实断链](真实缺失.md)
见[文字][真引用]，还有[真引用][]。
[真引用]: 真引用缺失.md "title"
[从未用到的定义]: 永远不报.md
[^n]: 脚注文字(缺失).md

脚注[^n]。
"##;
    let dir = fixture_text("code", &[("稿.md", src)]);
    let before = tree(&dir);
    let r = check_project(&dir).unwrap();
    let items = links(&r);
    let joined = items.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("\n");
    assert_eq!(items.len(), 2, "只应报代码区外两条真正被引用的缺失目标：\n{joined}");
    assert!(joined.contains("真实缺失.md") && joined.contains("稿/") == false);
    assert!(joined.contains("真引用缺失.md"), "{joined}");
    for it in &items {
        assert_item_shape(it, "稿.md");
    }
    for n in 1..=14 {
        let needle = format!("缺失{n}.md");
        assert!(!joined.contains(&needle), "代码/注释/转义里的 {needle} 不应被报：\n{joined}");
    }
    assert!(!joined.contains("永远不报") && !joined.contains("脚注文字"), "{joined}");
    // 真引用被引用两次（[文字][真引用]、[真引用][]）+ 定义行 → 两个断链目标各自出现次数按引用计
    let ref_item = items.iter().find(|i| i.message.contains("真引用缺失.md")).unwrap();
    assert!(ref_item.message.contains("2 处"), "引用式链接两次引用应计数：{}", ref_item.message);
    assert_eq!(tree(&dir), before, "只读扫描");
    cleanup(&dir);
}

// ============================================================ 4. 转义 / 百分号 / 空格 / 括号 / Windows 分隔符

#[test]
fn escapes_percent_spaces_parens_and_windows_separators_resolve() {
    let src = r##"# 转义与编码

[好1](<带 空格 的文件.md>)
[好2](带%20空格%20的文件.md)
[好3](%E5%B8%A6%20%E7%A9%BA%E6%A0%BC%20%E7%9A%84%E6%96%87%E4%BB%B6.md)
[好4](下划线\_文件.md)
[好5](括号(x).md)
[好6](sub/子目录/深层.md#anchor "标题")
[好7](sub/子目录/深层.md 'single title')
[好8](sub/子目录/深层.md (paren title))
[好9](<sub/子目录/深层.md>)
[好10](sub\子目录\深层.md)
![好11](<sub/子目录/深层.md> "图")

[坏1](缺失\ 文件.md)
[坏2](不存在%20的.md)
[坏3](<带空格 也不存在.md>)
[坏4](sub\子目录\不存在.md)
[坏5](括号(2).md "t")
[坏6](%E4%B8%8D%E5%AD%98%E5%9C%A8%E7%9A%84.md)
"##;
    let dir = fixture_text(
        "escapes",
        &[
            ("第一卷/带 空格 的文件.md", "a\n"),
            ("第一卷/下划线_文件.md", "b\n"),
            ("第一卷/括号(x).md", "c\n"),
            ("第一卷/sub/子目录/深层.md", "d\n"),
            ("第一卷/第一章.md", src),
        ],
    );
    let r = check_project(&dir).unwrap();
    let items = links(&r);
    let joined = items.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("\n");
    let expect: &[(&str, &str)] = &[
        ("缺失\\ 文件.md", "第一卷/缺失 文件.md"),
        ("不存在%20的.md", "第一卷/不存在 的.md"),
        ("带空格 也不存在.md", "第一卷/带空格 也不存在.md"),
        ("sub\\子目录\\不存在.md", "第一卷/sub/子目录/不存在.md"),
        ("括号(2).md", "第一卷/括号(2).md"),
        ("%E4%B8%8D%E5%AD%98%E5%9C%A8%E7%9A%84.md", "第一卷/不存在的.md"),
    ];
    assert_eq!(items.len(), expect.len(), "实际：\n{joined}");
    for (raw, resolved) in expect {
        let hit = items.iter().find(|i| i.message.contains(resolved));
        let Some(hit) = hit else { panic!("缺少解析到 {resolved} 的条目：\n{joined}") };
        assert_item_shape(hit, "第一卷/第一章.md");
        assert!(hit.message.contains(raw), "message 应显示原始目标 {raw}：{}", hit.message);
    }
    // 所有「好」链接都不报
    for good in ["好1", "好2", "好3", "好4", "好5", "好6", "好7", "好8", "好9", "好10"] {
        assert!(!joined.contains(good), "{good} 存在不该报：\n{joined}");
    }
    for ok_target in ["带 空格 的文件.md", "下划线_文件.md", "括号(x).md", "深层.md"] {
        assert!(!joined.contains(&format!("路径 第一卷/{ok_target}")), "{ok_target} 存在不该报：\n{joined}");
    }
    assert_eq!(r.fixable_count, 0);
    cleanup(&dir);
}

// ============================================================ 5. 归档策略

#[test]
fn archived_docs_are_not_sources_and_targets_to_archived_originals_explain_archive() {
    let dir = fixture_text(
        "archive",
        &[
            ("第一卷/旧章.md", "[归档文档里的断链](不存在.md)\n[归档文档里的普通链接](第一章.md)\n"),
            ("第一卷/第一章.md", "占位\n"),
            ("第二卷/其他.md", "其他\n"),
        ],
    );
    // 归档旧章：磁盘移到 .orditex/archive/第一卷/旧章.md，manifest 节点标 archived
    let mut p = Project::open(&dir).unwrap();
    let archived_rel = p.archive("第一卷/旧章.md").unwrap();
    p.save().unwrap();
    assert_eq!(archived_rel, ".orditex/archive/第一卷/旧章.md");
    // 活动稿件随后写上三种链接：归档原路径（缺）、归档实际路径（存在）、普通缺失
    let active = r##"# 第一章

[指向已归档文档的原路径](旧章.md)
[指向归档区的实际文件](../.orditex/archive/第一卷/旧章.md)
[普通缺失](真缺失.md)
"##;
    write_str(&dir, "第一卷/第一章.md", active);
    let archived_bytes = fs::read(dir.join(".orditex/archive/第一卷/旧章.md")).unwrap();
    let before = tree(&dir);

    let r = check_project(&dir).unwrap();
    let items = links(&r);
    let joined = items.iter().map(|i| i.message.as_str()).collect::<Vec<_>>().join("\n");
    // 归档文档自身不作为来源扫描（否则「不存在.md」会被误报）
    assert!(!items.iter().any(|i| i.path.contains(".orditex/archive") || i.doc.as_deref().map(|d| d.contains(".orditex/archive")).unwrap_or(false)),
        "归档文档不应作为断链来源：\n{joined}");
    assert!(!joined.contains("不存在.md"), "归档文档内部的链接不扫描：\n{joined}");
    assert_eq!(items.len(), 2, "活动稿件应报两条：{}\n{joined}", items.len());
    let to_archived = items.iter().find(|i| i.message.contains("第一卷/旧章.md")).expect("指向归档原路径应报");
    assert_item_shape(to_archived, "第一卷/第一章.md");
    assert!(to_archived.message.contains("已归档"), "应指明目标已归档：{}", to_archived.message);
    assert!(to_archived.advice.contains("归档"), "建议应提到可从归档区还原：{}", to_archived.advice);
    let plain = items.iter().find(|i| i.message.contains("第一卷/真缺失.md")).expect("普通缺失应报");
    assert_item_shape(plain, "第一卷/第一章.md");
    assert!(!plain.message.contains("已归档"), "普通缺失不应乱说已归档：{}", plain.message);
    // 指向归档区实际文件存在 → 不报
    assert!(!joined.contains("archive/第一卷/旧章.md") || joined.matches("archive/第一卷/旧章.md").count() == 0,
        "指向归档区实际文件的链接存在，不应报：\n{joined}");
    // 只读：归档文件、manifest、活动稿件都没变；修复不动
    let f = fix_project(&dir).unwrap();
    assert!(f.receipts.is_empty());
    assert_eq!(links(&f.after).len(), 2);
    assert_eq!(fs::read(dir.join(".orditex/archive/第一卷/旧章.md")).unwrap(), archived_bytes);
    assert_eq!(tree(&dir), before, "归档策略检查不得改动任何文件");
    cleanup(&dir);
}

// ============================================================ 6. 多来源稿 / UTF-16 稿件 / 与可修项共存

#[test]
fn multiple_sources_utf16_docs_and_coexist_with_fixable_items() {
    let dir = fixture_text(
        "multi",
        &[
            ("甲.md", "[共享缺失](共享缺失.md)\n[好链](乙.md)\n"),
            ("乙.md", "见[甲](甲.md) 与 [共享缺失](./共享缺失.md)。\n"),
            ("乙.txt", "[txt 不扫](txt缺失.md)\n"),
        ],
    );
    // UTF-16 LE（带 BOM）稿件：体检按 encoding::decode 解码后照样能找到链接
    let utf16_body = "# 丙\n\n[编码稿断链](编码缺失.md)\n";
    let mut bytes = vec![0xFF, 0xFE];
    for u in utf16_body.encode_utf16() {
        bytes.extend(u.to_le_bytes());
    }
    write(&dir, "丙.md", &bytes);
    let (_p, _) = Project::open_and_sync(&dir).unwrap();

    // 同时放一个可修项（失效锁）验证 link.broken 与既有体检/修复共存
    write_str(&dir, ".orditex/locks/dead.lock", "{\"pid\":0,\"ts\":\"\",\"doc\":\"甲.md\"}");

    let r = check_project(&dir).unwrap();
    let items = links(&r);
    let mut pairs: Vec<(String, String)> = items.iter().map(|i| (i.path.clone(), i.message.clone())).collect();
    pairs.sort();
    assert_eq!(items.len(), 3, "应报 3 条（甲 / 乙 / 丙各一，共享缺失按来源各报）：{:#?}", pairs);
    let find_src = |src: &str| items.iter().find(|i| i.path == src).unwrap_or_else(|| panic!("缺来源 {src} 的条目：{pairs:?}"));
    assert_item_shape(find_src("甲.md"), "甲.md");
    assert!(find_src("甲.md").message.contains("共享缺失.md") && find_src("甲.md").message.contains("甲/共享缺失.md") == false);
    assert_item_shape(find_src("乙.md"), "乙.md");
    assert!(find_src("乙.md").message.contains("共享缺失.md"));
    assert_item_shape(find_src("丙.md"), "丙.md");
    assert!(find_src("丙.md").message.contains("编码缺失.md"));
    assert!(!items.iter().any(|i| i.path == "乙.txt" || i.message.contains("txt缺失")), "txt 不做来源：{pairs:?}");
    // 好链不报（乙→甲 存在）；共享缺失在不同来源各报一次，各自计数 1
    assert!(items.iter().all(|i| i.message.contains("共享缺失.md") || i.message.contains("编码缺失.md")), "只应报两个缺失目标：{pairs:?}");
    assert!(items.iter().all(|i| !i.message.contains("2 处")), "不同来源各自计数 1：{pairs:?}");
    assert_eq!(r.error_count, 0);
    assert_eq!(r.warning_count, 4, "3 条断链 + 1 条 lock.stale：{:?}", r.items.iter().map(|i| (i.code, &i.path)).collect::<Vec<_>>());
    assert_eq!(r.fixable_count, 1);

    // fix 只清失效锁；断链仍在、稿件未变（含 UTF-16 字节）
    let before_docs: Vec<Vec<u8>> = ["甲.md", "乙.md", "丙.md"].iter().map(|f| fs::read(dir.join(f)).unwrap()).collect();
    let f = fix_project(&dir).unwrap();
    assert_eq!((f.applied, f.failed, f.skipped), (1, 0, 0), "{:?}", f.receipts);
    assert_eq!(f.receipts[0].code, "lock.stale");
    assert_eq!(links(&f.after).len(), 3, "修复后断链不应消失（它们是只报告项）");
    assert_eq!(f.after.fixable_count, 0);
    let after_docs: Vec<Vec<u8>> = ["甲.md", "乙.md", "丙.md"].iter().map(|f| fs::read(dir.join(f)).unwrap()).collect();
    assert_eq!(after_docs, before_docs, "修复不得改任何稿件（含 UTF-16）");
    cleanup(&dir);
}

// ============================================================ 7. 磁盘上新增但尚未登记的稿件也会检查（只读、不替它登记）

#[test]
fn unregistered_new_markdown_on_disk_is_scanned_without_being_registered() {
    let dir = fixture_text("unregistered", &[("甲.md", "[好](乙.md)\n")]);
    // 不调用 open_and_sync：磁盘上多出两篇 manifest 还没登记的新稿
    write_str(&dir, "乙.md", "新稿乙\n");
    write_str(&dir, "丙.md", "新稿丙：[还没建的章节](丁.md)\n[外链](https://example.com/丁.md) [锚点](#x)\n");
    let manifest_before = fs::read(dir.join(".orditex/project.json")).unwrap();
    let r = check_project(&dir).unwrap();
    let items = links(&r);
    assert_eq!(items.len(), 1, "只应报丙里的真断链：{:?}", items.iter().map(|i| &i.message).collect::<Vec<_>>());
    assert_item_shape(&items[0], "丙.md");
    assert!(items[0].message.contains("丁.md") && items[0].message.contains("丙/丁.md") == false);
    // 甲→乙 存在，乙/丙自身没有其它断链
    assert!(r.items.iter().any(|i| i.code == "doc.unregistered" && i.path == "丙.md"), "新增稿本来会被提示尚未登记");
    assert_eq!(r.error_count, 0, "未登记只是 info；断链是 warning");
    assert!(!r.items.iter().any(|i| i.code == "doc.missing"));
    // 体检不替它登记、不改 manifest 或稿件
    let f = fix_project(&dir).unwrap();
    assert!(f.receipts.is_empty());
    assert_eq!(fs::read(dir.join(".orditex/project.json")).unwrap(), manifest_before, "体检/修复不得改 manifest");
    assert_eq!(fs::read_to_string(dir.join("丙.md")).unwrap(), "新稿丙：[还没建的章节](丁.md)\n[外链](https://example.com/丁.md) [锚点](#x)\n");
    cleanup(&dir);
}
