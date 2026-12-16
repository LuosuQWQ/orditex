//! F-21 成稿 Compile：合成规则 / 标题顺移 / 分卷 / 字数 / docx+html+图片 / 空书与缺作者。

use std::io::Cursor;
use std::path::{Path, PathBuf};

use orditex_convert::{
    compile_book, compile_markdown, count_words, transform_body, volume_level, CompileChapter, CompileFormats,
    CompileOptions, ImageExport, DEFAULT_HEADING_LEVEL, MAX_HEADING_LEVEL, MIN_HEADING_LEVEL,
};

fn md_opts(title: &str, author: &str, level: u8) -> CompileOptions {
    CompileOptions {
        book_title: title.to_string(),
        author: author.to_string(),
        heading_level: level,
        formats: CompileFormats::only_markdown(),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// md：顺序 / 空行 / 分卷 / 前置页 / 标题顺移 / 围栏不动
// ---------------------------------------------------------------------------

#[test]
fn full_book_markdown_order_volumes_front_matter_and_heading_shift() {
    let chapters = vec![
        CompileChapter::new("第一章 起风", "# 小节\n\n海风很咸。\n\n## 子节\n\n- 列表项\n")
            .with_volume("第一卷 风起")
            .with_path("第一卷/第一章.md"),
        CompileChapter::new("第二章 潮落", "正文段落。\r\n\r\n\r\n")
            .with_volume("第一卷 风起")
            .with_path("第一卷/第二章.md"),
        CompileChapter::new(
            "第三章 归途",
            "```rust\n# 注释不是标题\n## 也不是\n```\n\n~~~\n# tilde 围栏里的\n~~~\n\n# 真正的标题\n",
        )
        .with_volume("第二卷 归途"),
        CompileChapter::new("番外", "\n\n无卷章节。\n\n"),
    ];
    let opts = md_opts("海风", "张三", 1);
    let book = compile_book(&chapters, &opts).expect("compile");

    let expected = r##"# 海风

*作者：张三*

# 第一卷 风起

# 第一章 起风

## 小节

海风很咸。

### 子节

- 列表项

# 第二章 潮落

正文段落。

# 第二卷 归途

# 第三章 归途

```rust
# 注释不是标题
## 也不是
```

~~~
# tilde 围栏里的
~~~

## 真正的标题

# 番外

无卷章节。
"##;
    assert_eq!(book.markdown, expected, "整本 md 的顺序/空行/标题顺移不符合预期");
    // 中间空行规范：没有连续 3 个换行（即没有空两行），末尾恰好一个换行。
    assert!(!book.markdown.contains("\n\n\n"), "块之间只能有一个空行");
    assert!(book.markdown.ends_with("。\n") && !book.markdown.ends_with("\n\n"));

    // 字数：只算章正文（不含自动生成的标题/作者行）。
    let s = &book.stats;
    assert_eq!(s.chapters, 4);
    assert_eq!(s.volumes, 2, "连续同卷只出一次卷标题；两卷两次");
    assert_eq!(s.per_chapter.len(), 4);
    assert_eq!(s.per_chapter[0].words, 11, "小节(2)+海风很咸(4)+子节(2)+列表项(3)");
    assert_eq!(s.per_chapter[1].words, 4);
    assert_eq!(s.per_chapter[2].words, 20);
    assert_eq!(s.per_chapter[3].words, 4);
    assert_eq!(s.total_words, 39);
    let chars: usize = chapters.iter().map(|c| c.markdown.chars().count()).sum();
    assert_eq!(s.total_chars, chars);
    assert_eq!(s.per_chapter.iter().map(|c| c.words).sum::<usize>(), s.total_words);
    assert_eq!(s.per_chapter.iter().map(|c| c.chars).sum::<usize>(), s.total_chars);
    assert_eq!(s.per_chapter[0].title, "第一章 起风");
    assert_eq!(s.per_chapter[0].volume.as_deref(), Some("第一卷 风起"));
    assert_eq!(s.per_chapter[0].path.as_deref(), Some("第一卷/第一章.md"));
    assert_eq!(s.per_chapter[3].volume, None);
    assert!(book.warnings.is_empty(), "md-only 且无输入问题不应有警告: {:?}", book.warnings);
    assert!(book.docx.is_none() && book.html.is_none(), "未请求的产物不应生成");

    // 源章节对象保持原样（只读，不改源）。
    assert_eq!(chapters[0].markdown, "# 小节\n\n海风很咸。\n\n## 子节\n\n- 列表项\n");
    assert_eq!(chapters[1].markdown, "正文段落。\r\n\r\n\r\n");
}

#[test]
fn volume_heading_is_reemitted_after_an_unvolumed_chapter() {
    let chapters = vec![
        CompileChapter::new("甲", "一").with_volume("第一卷"),
        CompileChapter::new("中间", "二"),
        CompileChapter::new("乙", "三").with_volume("第一卷"),
    ];
    let (md, stats) = compile_markdown(&chapters, &md_opts("", "", 1)).unwrap();
    assert_eq!(md, "# 第一卷\n\n# 甲\n\n一\n\n# 中间\n\n二\n\n# 第一卷\n\n# 乙\n\n三\n");
    assert_eq!(stats.volumes, 2, "同卷名被无卷章节隔开算两段");
    assert_eq!(stats.chapters, 3);
}

#[test]
fn heading_levels_1_2_3_and_cap_at_six() {
    assert_eq!(DEFAULT_HEADING_LEVEL, 1);
    assert_eq!((MIN_HEADING_LEVEL, MAX_HEADING_LEVEL), (1, 3));
    assert_eq!(volume_level(1), 1, "章 H1 时卷不降，同为 H1");
    assert_eq!(volume_level(2), 1);
    assert_eq!(volume_level(3), 2);

    let body = "# 一\n\n## 二\n\n### 三\n\n#### 四\n\n##### 五\n\n###### 六\n\n正文\n\n```\n# code\n```\n";
    let chapters = vec![CompileChapter::new("章", body).with_volume("卷")];

    // 级别 1：书名 H1 / 卷 H1 / 章 H1 / 正文 H1→H2、H2→H3…H5→H6、H6→H6（封顶）。
    let (md, _) = compile_markdown(&chapters, &md_opts("书", "", 1)).unwrap();
    let expected = r##"# 书

# 卷

# 章

## 一

### 二

#### 三

##### 四

###### 五

###### 六

正文

```
# code
```
"##;
    assert_eq!(md, expected, "heading_level=1");

    // 级别 2：书名 H1 / 卷 H1 / 章 H2 / 正文整体再降一级。
    let (md, _) = compile_markdown(&chapters, &md_opts("书", "", 2)).unwrap();
    let expected = r##"# 书

# 卷

## 章

### 一

#### 二

##### 三

###### 四

###### 五

###### 六

正文

```
# code
```
"##;
    assert_eq!(md, expected, "heading_level=2");

    // 级别 3：书名 H1 / 卷 H2 / 章 H3 / 正文 H1→H4、H2→H5、H3..H6→H6。
    let (md, _) = compile_markdown(&chapters, &md_opts("书", "", 3)).unwrap();
    let expected = r##"# 书

## 卷

### 章

#### 一

##### 二

###### 三

###### 四

###### 五

###### 六

正文

```
# code
```
"##;
    assert_eq!(md, expected, "heading_level=3");
}

#[test]
fn invalid_heading_level_is_rejected() {
    let chapters = vec![CompileChapter::new("章", "正文")];
    for bad in [0u8, 4, 7, 255] {
        let opts = md_opts("书", "", bad);
        let err = compile_book(&chapters, &opts).expect_err("非法级别必须报错");
        assert!(err.message.contains("1..=3"), "错误信息应说明合法范围: {}", err.message);
        assert!(compile_markdown(&chapters, &opts).is_err());
    }
}

#[test]
fn include_subheadings_false_drops_heading_lines_but_keeps_fences_and_text() {
    let body = "# 甲\n\n正文一\n\n```\n# 代码里的保留\n```\n\n> # 引用里的标题\n>\n> 引用正文\n\n## 乙\n\n正文二\n";
    let chapters = vec![CompileChapter::new("章", body)];
    let mut opts = md_opts("", "", 1);
    opts.include_subheadings = false;
    let (md, stats) = compile_markdown(&chapters, &opts).unwrap();
    let expected = r##"# 章

正文一

```
# 代码里的保留
```

>
> 引用正文

正文二
"##;
    assert_eq!(md, expected);
    assert!(!md.contains("# 甲") && !md.contains("## 乙") && !md.contains("引用里的标题"));
    // 章节标题仍按级别输出；字数仍按源正文统计（不因删标题行而变）。
    assert!(md.starts_with("# 章\n\n"));
    assert_eq!(stats.per_chapter[0].words, count_words(body) as usize);
    assert_eq!(stats.per_chapter[0].chars, body.chars().count());
    // 默认 true 时同样的输入会保留并顺移标题。
    let (md_default, _) = compile_markdown(&chapters, &md_opts("", "", 1)).unwrap();
    assert!(md_default.contains("## 甲") && md_default.contains("### 乙"));
}

#[test]
fn atx_heading_edge_cases_follow_md_parser_rules() {
    let body = "####### 七个井号\n\n#没有空格\n\n   ## 缩进标题\n\n\t### 制表符缩进\n\n#\n\n # 尾巴井号 #\n";
    let shifted = transform_body(body, 1, true);
    let expected = "####### 七个井号\n\n#没有空格\n\n   ### 缩进标题\n\n\t#### 制表符缩进\n\n#\n\n ## 尾巴井号 #\n";
    assert_eq!(shifted, expected);
    // 七个井号 / 无空格 / 单独 # 不是标题：不会被删。
    let dropped = transform_body(body, 1, false);
    assert!(dropped.contains("####### 七个井号"));
    assert!(dropped.contains("#没有空格"));
    assert!(dropped.contains("\n#\n"), "单独一个 # 不是标题，保留");
    // ` # 尾巴井号 #` 是合法 ATX 标题：include_subheadings=false 时整行去掉。
    assert!(!dropped.contains("尾巴井号"));
    assert!(!dropped.contains("缩进标题") && !dropped.contains("制表符缩进"));
}

#[test]
fn headings_inside_blockquotes_shift_and_quote_fences_stay_untouched() {
    let body = "> # 引用标题\n>\n> 正文\n\n> > ## 外层里层\n\n> ```\n> # 围栏里的不动\n> ```\n\n> ### 围栏之后的引用标题\n";
    let shifted = transform_body(body, 2, true);
    let expected = "> ### 引用标题\n>\n> 正文\n\n> > #### 外层里层\n\n> ```\n> # 围栏里的不动\n> ```\n\n> ##### 围栏之后的引用标题\n";
    assert_eq!(shifted, expected);
    // 顶层围栏里的引用样式行也不动。
    let top = "```\n> # 不动\n# 也不动\n```\n# 动\n";
    assert_eq!(transform_body(top, 1, true), "```\n> # 不动\n# 也不动\n```\n## 动\n");
}

// ---------------------------------------------------------------------------
// 前置页 / 空书 / 缺作者
// ---------------------------------------------------------------------------

#[test]
fn front_matter_author_and_title_rules() {
    let chapters = vec![CompileChapter::new("第一章", "正文。\n")];
    // 有书名有作者：两行。
    let (md, _) = compile_markdown(&chapters, &md_opts("海风", "李四", 1)).unwrap();
    assert!(md.starts_with("# 海风\n\n*作者：李四*\n\n# 第一章\n\n正文。\n"));
    // 有书名无作者：省略作者行，不留空占位。
    let (md, _) = compile_markdown(&chapters, &md_opts("海风", "  ", 1)).unwrap();
    assert_eq!(md, "# 海风\n\n# 第一章\n\n正文。\n");
    // 无书名有作者：只出作者行（书名行省略）。
    let (md, _) = compile_markdown(&chapters, &md_opts("", "李四", 1)).unwrap();
    assert_eq!(md, "*作者：李四*\n\n# 第一章\n\n正文。\n");
    // 书名/作者里的空白与换行折成单行，不能把标题行拆坏。
    let (md, _) = compile_markdown(&chapters, &md_opts("  海\n风  ", "李 四", 1)).unwrap();
    assert!(md.starts_with("# 海 风\n\n*作者：李 四*\n\n# 第一章\n"), "{md}");
    // front_matter=false：不出一本前置页，章标题起头。
    let mut opts = md_opts("海风", "李四", 1);
    opts.front_matter = false;
    let (md, _) = compile_markdown(&chapters, &opts).unwrap();
    assert_eq!(md, "# 第一章\n\n正文。\n");
}

#[test]
fn empty_book_and_empty_chapters_do_not_panic() {
    // 默认选项（空书名/空作者）+ 空章列表 → 空 md；docx/html 仍能生成。
    let book = compile_book(&[], &CompileOptions::default()).expect("empty book");
    assert_eq!(book.markdown, "");
    assert_eq!(book.stats, orditex_convert::CompileStats::default());
    assert_eq!((book.stats.chapters, book.stats.volumes, book.stats.total_words, book.stats.total_chars), (0, 0, 0, 0));
    let docx = book.docx.as_ref().expect("默认格式包含 docx");
    let names = orditex_convert::docx::pkg::entry_names(docx).expect("空书 docx 也应是合法 zip");
    assert!(names.iter().any(|n| n == "word/document.xml"));
    let html = book.html.as_ref().expect("默认格式包含 html");
    assert!(html.starts_with("<!DOCTYPE html>") && html.contains("</html>"));
    assert!(book.warnings.is_empty(), "{:?}", book.warnings);

    // 只有书名 + 空章列表 → 只有前置页书名一行。
    let opts = CompileOptions::new("空书");
    let book = compile_book(&[], &opts).unwrap();
    assert_eq!(book.markdown, "# 空书\n");
    assert_eq!(book.stats.chapters, 0);
    assert!(book.html.as_ref().unwrap().contains("<h1>空书</h1>"));

    // 空正文章节：只出标题；空标题 + 空正文：整章不产生内容也不崩。
    let chapters = vec![CompileChapter::new("第一章", ""), CompileChapter::new("", "  \n\n ")];
    let (md, stats) = compile_markdown(&chapters, &md_opts("", "", 1)).unwrap();
    assert_eq!(md, "# 第一章\n");
    assert_eq!(stats.chapters, 2);
    assert_eq!(stats.total_words, 0);
    assert_eq!(stats.total_chars, 5, "空章也按输入统计 chars：两个空格+两个换行+一个空格");

    // 没有作者、没有卷的普通书。
    let chapters = vec![CompileChapter::new("第一章", "你好，world。")];
    let book = compile_book(&chapters, &CompileOptions::new("书")).unwrap();
    assert_eq!(book.markdown, "# 书\n\n# 第一章\n\n你好，world。\n");
    assert_eq!(book.stats.total_words, 3, "你好(2) + world(1)；全角标点只作分隔");
}

// ---------------------------------------------------------------------------
// 字数口径
// ---------------------------------------------------------------------------

#[test]
fn word_count_matches_orditex_convention() {
    // CJK 逐字；连续拉丁字母/数字串按词；标点与空白只作分隔。
    assert_eq!(count_words(""), 0);
    assert_eq!(count_words("你好世界"), 4);
    assert_eq!(count_words("你好，world 2026!\n\nhello-world"), 6, "你好(2)+world(1)+2026(1)+hello(1)+world(1)");
    assert_eq!(count_words("abc中文123"), 4, "abc(1)+中(1)+文(1)+123(1)");
    assert_eq!(count_words("# 标题\n\n*作者：张三*"), 6, "标点/井号只作分隔：标题(2)+作者(2)+张三(2)");
}

// ---------------------------------------------------------------------------
// docx / html / 图片
// ---------------------------------------------------------------------------

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("compile-test").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("建测试临时目录");
    dir
}

fn write_file(dir: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(rel);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).expect("建父目录");
    }
    std::fs::write(&p, bytes).expect("写测试文件");
    p
}

/// 真 PNG 字节（image crate 编码）。
fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png).expect("编码 PNG");
    out.into_inner()
}

fn base64_decode(s: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in s.bytes() {
        if b == b'=' {
            break;
        }
        let v = T.iter().position(|&c| c == b).unwrap_or_else(|| panic!("base64 非法字符 {:?}", b as char)) as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits).wrapping_sub(1);
        }
    }
    out
}

fn zip_text(docx: &[u8], name: &str) -> String {
    let bytes = orditex_convert::docx::pkg::read_entry(docx, name)
        .expect("读 zip 条目")
        .unwrap_or_else(|| panic!("docx 缺条目 {name}"));
    String::from_utf8(bytes).unwrap_or_else(|_| panic!("{name} 不是 UTF-8"))
}

fn count_of(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

#[test]
fn compile_book_docx_and_html_carry_headings_text_and_embedded_image() {
    let dir = scratch("docx-html-image");
    let img = png(60, 40, [0x12, 0x34, 0x56]);
    write_file(&dir, "images/sea.png", &img);
    let chapters = vec![CompileChapter::new(
        "第一章 海",
        "# 小节\n\n海风很咸。\n\n![海图](images/sea.png)\n\n正文收尾。\n",
    )
    .with_volume("第一卷")];
    let opts = CompileOptions {
        book_title: "海风".into(),
        author: "张三".into(),
        heading_level: 2,
        images: Some(ImageExport::new(&dir)),
        ..Default::default()
    };
    let book = compile_book(&chapters, &opts).expect("compile");

    // md：书名 H1 / 卷 H1（max(1, 2-1)）/ 章 H2 / 正文 H1→H3。
    assert!(book.markdown.starts_with("# 海风\n\n*作者：张三*\n\n# 第一卷\n\n## 第一章 海\n\n### 小节\n\n海风很咸。\n\n![海图](images/sea.png)\n"), "{}", book.markdown);
    assert!(book.warnings.is_empty(), "图片存在且合法不应降级: {:?}", book.warnings);

    // ---- docx ----
    let docx = book.docx.as_ref().expect("docx 应生成");
    let names = orditex_convert::docx::pkg::entry_names(docx).expect("docx 应是合法 zip");
    assert!(names.iter().any(|n| n == "word/document.xml"));
    assert!(names.iter().any(|n| n == "word/media/image1.png"), "媒体条目缺失: {names:?}");
    let media = orditex_convert::docx::pkg::read_entry(docx, "word/media/image1.png").unwrap().unwrap();
    assert_eq!(media, img, "嵌入的图片应与源文件逐字节一致");
    let document = zip_text(docx, "word/document.xml");
    orditex_convert::xml::parse(&document).expect("document.xml 应是合法 XML");
    // 标题层级落到 Heading 样式：H1 = 书名 + 卷；H2 = 章；H3 = 章内小节。
    assert_eq!(count_of(&document, "w:val=\"Heading1\""), 2, "书名与卷应是 Heading1");
    assert_eq!(count_of(&document, "w:val=\"Heading2\""), 1, "章标题应是 Heading2");
    assert_eq!(count_of(&document, "w:val=\"Heading3\""), 1, "顺移后的章内小节应是 Heading3");
    for needle in ["海风", "张三", "第一卷", "第一章 海", "小节", "海风很咸。", "正文收尾。"] {
        assert!(document.contains(needle), "document.xml 里找不到正文文本 {needle:?}");
    }
    assert!(document.contains("<w:drawing>") && document.contains("<pic:pic>"), "图片应内嵌成 drawing");
    let rels = zip_text(docx, "word/_rels/document.xml.rels");
    assert!(rels.contains("media/image1.png"), "关系里应指向 media/image1.png");
    let core = zip_text(docx, "docProps/core.xml");
    assert!(core.contains("海风") && core.contains("张三"), "core.xml 应带书名/作者: {core}");

    // ---- html ----
    let html = book.html.as_ref().expect("html 应生成");
    assert!(html.contains("<h1>海风</h1>"), "书名应落成 h1");
    assert!(html.contains("<h1>第一卷</h1>"), "卷标题应落成 h1（level 2 时卷级 = max(1,1)）");
    assert!(html.contains("<h2>第一章 海</h2>"), "章标题应落成 h2");
    assert!(html.contains("<h3>小节</h3>"), "章内 H1 应顺移成 h3");
    assert!(html.contains("<p>海风很咸。</p>") && html.contains("<p>正文收尾。</p>"));
    let needle = "src=\"data:image/png;base64,";
    let start = html.find(needle).unwrap_or_else(|| panic!("html 里没有内嵌 png data URI: {html}")) + needle.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("data URI 未闭合");
    assert_eq!(base64_decode(&rest[..end]), img, "html data URI 解码后应与源图逐字节一致");
    assert!(html.contains("alt=\"海图\""), "html 应保留 alt");
    assert!(!html.contains("src=\"images/sea.png\""), "内嵌后不应再引用相对路径");
}

#[test]
fn missing_image_degrades_with_warning_and_other_formats_still_work() {
    let dir = scratch("missing-image");
    let chapters = vec![CompileChapter::new("缺图章", "正文。\n\n![不存在的图](images/nope.png)\n")];
    let opts = CompileOptions {
        book_title: "缺图".into(),
        images: Some(ImageExport::new(&dir)),
        ..Default::default()
    };
    let book = compile_book(&chapters, &opts).expect("缺图不应让编译失败");
    assert!(book.docx.is_some() && book.html.is_some());
    assert!(
        book.warnings.iter().any(|w| w.contains("nope.png")),
        "缺图应进 warnings: {:?}",
        book.warnings
    );
    let html = book.html.as_ref().unwrap();
    assert!(!html.contains("data:image/png;base64,"), "缺图不应产生坏的内嵌图");
    assert!(html.contains("正文。") && html.contains("<h1>缺图章</h1>"));
    let document = zip_text(book.docx.as_ref().unwrap(), "word/document.xml");
    assert!(document.contains("nope.png"), "docx 正文应保留降级占位");
}

#[test]
fn formats_gate_docx_and_html_but_markdown_always_available() {
    let chapters = vec![CompileChapter::new("章", "正文。")];
    let mut opts = CompileOptions::new("书");
    opts.formats = CompileFormats::ALL;
    let all = compile_book(&chapters, &opts).unwrap();
    assert!(all.docx.is_some() && all.html.is_some());

    opts.formats = CompileFormats::only_markdown();
    let md = compile_book(&chapters, &opts).unwrap();
    assert!(md.docx.is_none() && md.html.is_none());
    assert_eq!(md.markdown, all.markdown, "md 输出与是否生成 docx/html 无关");

    opts.formats = CompileFormats::only_docx();
    let d = compile_book(&chapters, &opts).unwrap();
    assert!(d.docx.is_some() && d.html.is_none());
    assert_eq!(d.markdown, all.markdown);

    opts.formats = CompileFormats::only_html();
    let h = compile_book(&chapters, &opts).unwrap();
    assert!(h.docx.is_none() && h.html.is_some());
    assert_eq!(h.html, all.html, "html 与一起生成 docx 时逐字节一致");

    opts.formats = CompileFormats::none();
    let n = compile_book(&chapters, &opts).unwrap();
    assert!(n.docx.is_none() && n.html.is_none() && n.markdown == all.markdown);

    // 文档给出的辅助构造与字段一致。
    assert!(CompileFormats::all() == CompileFormats::ALL && CompileFormats::only_markdown().markdown);
    assert!(!CompileFormats::only_markdown().docx && !CompileFormats::only_markdown().html);
    assert!(CompileFormats::none().is_empty());
}

#[test]
fn md_only_default_export_path_is_untouched_by_compile() {
    // 旧 export 管线不回归：compile 不改变 md_to_docx / md_to_html 的旧行为（无图文档逐字节一致）。
    let md = "# 旧导出\n\n正文。\n";
    let legacy = orditex_convert::export_with_images(md, orditex_convert::Target::Html, &Default::default(), None).unwrap();
    match legacy {
        orditex_convert::Exported::Text(t) => assert_eq!(t, orditex_convert::md_to_html(md)),
        _ => panic!("html 应返回文本"),
    }
    assert_eq!(orditex_convert::md_to_docx(md).unwrap(), orditex_convert::md_to_docx_with(md, &Default::default()).unwrap().bytes);
}
