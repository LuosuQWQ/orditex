//! orditex-spell 的行为测试：规则表就是契约，每条规则一个用例。

use orditex_spell::{Misspelling, SpellChecker};
use std::path::{Path, PathBuf};

/// 用两个词建一个检查器——不依赖磁盘上的词表，规则测试才不会被词表内容牵着走。
fn checker(words: &[&str]) -> SpellChecker {
    let mut sc = SpellChecker::empty();
    for w in words {
        sc.add_word(w);
    }
    sc
}

fn words_of(hits: &[Misspelling]) -> Vec<&str> {
    hits.iter().map(|m| m.word.as_str()).collect()
}

fn dict_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("dict")
}

// ---------------------------------------------------------------- 规则

/// 纯中文：一个都不能报。这是中文用户的底线——满屏汉字不能飘红。
#[test]
fn chinese_text_is_never_flagged() {
    let sc = checker(&["hello"]);
    assert!(sc.check("这是一段中文，包含标点、数字 2024 和括号（全角）。").is_empty());
    // 汉字贴着英文也不影响切词：只把 English 当成词
    assert_eq!(words_of(&sc.check("中文English混排时要小心")), vec!["English"]);
}

/// 中英混排：只标英文片段，汉字一个不碰。
#[test]
fn mixed_text_flags_only_english_fragment() {
    let sc = checker(&["hello"]);
    let text = "这里写 hello 然后写 wrld 结束";
    let hits = sc.check(text);
    assert_eq!(words_of(&hits), vec!["wrld"]);
    assert_eq!(&text[hits[0].start..hits[0].end], "wrld");
}

/// 两个字母以上的全大写是缩写（API / HTTP），不在 4 千常见词表里也不许报。
#[test]
fn abbreviations_are_skipped() {
    let sc = checker(&["hello"]);
    assert!(sc.check("用 API 和 HTTP 调 XML，再加 CPU 和 GPU").is_empty());
    // 单个大写字母是正常词（首字母大写只有一位，不触发缩写豁免），要照常查
    let sc2 = checker(&["i", "hello"]);
    assert_eq!(words_of(&sc2.check("I am Q")), vec!["am", "Q"]);
}

/// 词内出现第二个大写字母 = 驼峰 / 标识符，不是拼写错误。
#[test]
fn camel_case_is_skipped() {
    let sc = checker(&["hello"]);
    assert!(sc.check("调用 spellCheck 与 iPhone 以及 PDFFile").is_empty());
}

/// 行内代码里的标识符不看。
#[test]
fn inline_code_is_skipped() {
    let sc = checker(&["hello"]);
    let text = "看 `sspell` 这个标识符，再写 helo";
    assert_eq!(words_of(&sc.check(text)), vec!["helo"]);
}

/// 一行里没闭合的反引号会吞掉该行剩下的部分——宁可漏检，也不标代码。
#[test]
fn unclosed_backtick_shields_rest_of_line() {
    let sc = checker(&["hello"]);
    assert!(sc.check("这里有 `未闭合的代码 wrld 和 helo").is_empty());
}

/// 围栏代码块整段跳过，出块之后恢复检查。
#[test]
fn fenced_code_block_is_skipped() {
    let sc = checker(&["hello"]);
    let text = "普通 helo 文本\n```rust\nlet sspell = wrld;\n```\n结束 helo\n";
    assert_eq!(words_of(&sc.check(text)), vec!["helo", "helo"]);
    // ~ 围栏同样算
    let text2 = "~~~\nzzz\n~~~\nhelo\n";
    assert_eq!(words_of(&sc.check(text2)), vec!["helo"]);
}

/// don't 是一个词（撇号在词内），不是 don + t。
#[test]
fn apostrophe_word_is_one_token() {
    let sc = checker(&["i", "don't", "know"]);
    assert!(sc.check("I don't know").is_empty());
    // 排版用的弯撇号（U+2019）也要认
    let sc2 = checker(&["i", "don't", "know"]);
    assert!(sc2.check("I don\u{2019}t know").is_empty());
}

/// 's 剥掉再查：cat's → cat。
#[test]
fn possessive_s_is_stripped() {
    let sc = checker(&["cat", "food"]);
    assert!(sc.check("cat's food").is_empty());
    assert!(sc.is_known("cat's"));
    assert!(sc.is_known("Cat's"));
    // 词表里没有 tail，所以 cat's tail 里只有 tail 报错，且报的是带 's 的原词吗？不是——tail 没有 's
    assert_eq!(words_of(&sc.check("cat's tail")), vec!["tail"]);
}

/// 大小写不敏感：Hello / HELLO / hello 都认（HELLO 走缩写豁免，Hello 走词表）。
#[test]
fn lookup_is_case_insensitive() {
    let sc = checker(&["hello"]);
    assert!(sc.check("hello").is_empty());
    assert!(sc.check("Hello").is_empty());
    assert!(sc.check("HELLO").is_empty());
    assert!(sc.is_known("HeLLo")); // HeLLo 有词内大写，check 会跳过，但 is_known 仍按小写查
}

/// URL / 邮箱片段不看：https 和 example 都不是自然语言。
#[test]
fn url_and_email_are_skipped() {
    let sc = checker(&["see", "and", "then", "hello"]);
    let text = "see https://example.com/sspell and wrld@example.com then helo";
    assert_eq!(words_of(&sc.check(text)), vec!["helo"]);
}

/// 路径 / 标识符片段不看：crates/orditex-spell/src/lib.rs。
#[test]
fn path_fragments_are_skipped() {
    let sc = checker(&["hello"]);
    assert!(sc.check("见 crates/orditex-spell/src/lib.rs 和 foo_bar 及 a=b").is_empty());
    assert!(sc.check("打开 lib.rs 和 e.g 和 www.a.b 都不该报").is_empty());
}

/// 带数字的词（型号 / 编码 / 年份）不看。
#[test]
fn words_with_digits_are_skipped() {
    let sc = checker(&["hello"]);
    assert!(sc.check("h264 与 utf8 与 mp4 与 R2D2 与 2024 年").is_empty());
}

/// 变形靠规则还原：-s / -es / -ies / -ed / -ing（含双写辅音、词尾 e）。
#[test]
fn derived_forms_are_known() {
    let sc = checker(&["cat", "run", "box", "city", "walk", "make", "stop"]);
    assert!(sc.check("cats running boxes cities walked making stopped").is_empty());
    // 不能还原的词照旧报错：词表里没有 kitten，kittens 不该被 -s 规则放过
    assert_eq!(words_of(&sc.check("kittens")), vec!["kittens"]);
}

/// 偏移必须是字节偏移，且落在 UTF-8 字符边界上（中文 3 字节，最容易算错）。
#[test]
fn offsets_are_utf8_byte_offsets() {
    let sc = checker(&["hello", "world"]);
    let text = "中文 hello ，世界 wrld ；结尾 helo";
    let hits = sc.check(text);
    assert_eq!(words_of(&hits), vec!["wrld", "helo"]);
    for m in &hits {
        assert!(text.is_char_boundary(m.start), "start 不在字符边界: {}", m.start);
        assert!(text.is_char_boundary(m.end), "end 不在字符边界: {}", m.end);
        assert_eq!(&text[m.start..m.end], m.word);
    }
    // "中文 " 7 + "hello " 6 + "，" 3 + "世界 " 7 = 23 → wrld 从 23 开始
    assert_eq!(hits[0].start, 23);
    assert_eq!(hits[0].end, 27);
}

/// add_word 之后立刻生效（运行时"忽略此词"就靠它）。
#[test]
fn add_word_takes_effect() {
    let mut sc = checker(&["hello"]);
    assert_eq!(words_of(&sc.check("hello orditex")), vec!["orditex"]);
    sc.add_word("Orditex");
    assert!(sc.check("hello orditex").is_empty());
    assert!(sc.is_known("ORDITEX"));
}

/// 空词表：一个都不报，也不能 panic（词表没装上时的降级路径）。
#[test]
fn empty_dictionary_returns_nothing() {
    let sc = SpellChecker::empty();
    let text = "wrld qqq 中文 `code` https://a.b/c";
    assert!(sc.check(text).is_empty());
    assert!(!sc.is_known("hello"));
    assert_eq!(sc.word_count(), 0);
}

/// load：目录里所有 .dic 都读，注释行 / 空行 / 非 .dic 文件都忽略。
#[test]
fn load_reads_every_dic_file() {
    // CARGO_TARGET_TMPDIR 是 cargo 为集成测试准备的专用可写目录，比系统 temp 稳
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("load-dic");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.dic"), "hello\n# 注释\n\nworld\n").unwrap();
    std::fs::write(dir.join("b.dic"), "orditex\nSpell\n").unwrap();
    std::fs::write(dir.join("ignored.txt"), "zzz\n").unwrap();

    let sc = SpellChecker::load(&dir);
    assert_eq!(sc.word_count(), 4); // 词表里存小写，Spell 也算
    assert!(sc.is_known("hello") && sc.is_known("spell") && sc.is_known("orditex"));
    assert!(!sc.is_known("zzz"));
    assert!(sc.check("hello world orditex spell").is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// 不存在的目录 → 空词表，不 panic。
#[test]
fn load_missing_dir_is_empty() {
    let sc = SpellChecker::load(Path::new(r"D:\definitely-not-here\orditex-spell"));
    assert_eq!(sc.word_count(), 0);
    assert!(sc.check("wrld").is_empty());
}

// ---------------------------------------------------------------- 随包词表

/// 随包的 en_common.dic 能装、够大、认常见词、也真的能抓错词。
#[test]
fn bundled_dictionary_works() {
    let sc = SpellChecker::load(&dict_dir());
    let n = sc.word_count();
    assert!((3000..=5000).contains(&n), "词条数 {n} 不在 3000-5000");

    for w in ["the", "and", "check", "spell", "language", "because", "people"] {
        assert!(sc.is_known(w), "常见词 {w} 不在词表里");
    }
    // 真实句子里只该报错词
    let text = "这是一段中英混排的文字，This is a smaple sentence about spelling.\n";
    assert_eq!(words_of(&sc.check(text)), vec!["smaple"]);
}

// ---------------------------------------------------------------- 性能

/// 1MB 中英混排文本的耗时基线（release 下应 < 100ms）。
///
/// 跑法：
/// ```text
/// cargo test -p orditex-spell --release -- --ignored --nocapture
/// ```
#[test]
#[ignore = "基准测试：cargo test -p orditex-spell --release -- --ignored --nocapture"]
fn bench_one_megabyte_mixed_text() {
    let sc = SpellChecker::load(&dict_dir());
    assert!(sc.word_count() >= 3000);

    // 一段典型中文写作里的混排段落：汉字为主 + 少量英文术语 + 代码 + 链接
    let para = "我们在 orditex 里检查这段文字：拼写错误会飘红，比如 smaple 和 recieve。\
                实现上只认 ASCII 字母，中文一律跳过，`inline_code` 不看，\
                https://example.com/docs 这种链接也不看。\n";
    let mut text = String::with_capacity(1_200_000);
    while text.len() < 1_048_576 {
        text.push_str(para);
    }
    let bytes = text.len();

    let mut best = u128::MAX;
    let mut hits = 0;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        hits = sc.check(&text).len();
        best = best.min(t.elapsed().as_micros());
    }
    println!("1MB 基准：{bytes} 字节，最快 {:.2} ms，命中 {hits} 处", best as f64 / 1000.0);
    assert!(hits > 0, "基准文本里应该有错词，否则测的不是检查路径");
    if !cfg!(debug_assertions) {
        assert!(best < 100_000, "1MB 检查耗时 {best}µs 超过 100ms");
    }
}

