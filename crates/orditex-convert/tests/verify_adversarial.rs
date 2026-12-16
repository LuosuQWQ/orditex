//! 对抗性检验：专挑 P5 自己测试没覆盖的角落。
use std::fs;
use std::path::{Path, PathBuf};

use orditex_convert::{docx, DocxOptions, Exported, Opened, Target};

fn workdir(tag: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("convert-adversarial")
        .join(tag);
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn sample_docx() -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("data").join("ref-sample.docx");
    fs::read(&p).expect("需要 data/ref-sample.docx 作为真样本")
}

fn to_md(bytes: &[u8]) -> String {
    // open() 只接受路径，先写临时文件。
    //
    // 文件名必须**进程内唯一**：以前只有 `SystemTime::now().as_nanos()`，Windows 上时间戳
    // 只有 100ns 粒度，同一时刻两个并行用例会拿到同一个名字 → 一个把另一个的样张覆盖掉，
    // 读回来的是别人的内容（这条 flaky 真撞到过两次：`unicode_edges_roundtrip` 说 emoji 丢了，
    // `degenerate_documents_do_not_crash` 说空文档读回来非空）。
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("work").join("convert-adversarial").join("_tmp");
    let _ = fs::create_dir_all(&dir);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = dir.join(format!("t{}-{}-{}.docx", std::process::id(), nanos, seq));
    fs::write(&p, bytes).unwrap();
    let out = match orditex_convert::open(&p).expect("docx 应能导入") {
        Opened::Markdown(r) => r.markdown,
        Opened::Readonly(_) => panic!("不该是只读格式"),
    };
    let _ = fs::remove_file(&p);
    out
}

// 1) 补丁幂等：同一处改两次，第二次应没有可改的东西
#[test]
fn patch_same_word_twice_is_stable() {
    let src = sample_docx();
    let (once, r1) = docx::patch_docx_text_bytes(&src, "长夜将尽", "长夜已尽").unwrap();
    assert_eq!(r1.replacements, 1);
    let (twice, r2) = docx::patch_docx_text_bytes(&once, "长夜已尽", "长夜已尽").unwrap();
    assert_eq!(r2.replacements, 1, "同文替换仍应命中 1 处");
    assert_eq!(twice, once, "替换成自身不应改变任何字节");
}

// 2) XML 特殊字符必须转义，不能把 docx 弄坏
#[test]
fn patch_escapes_xml_specials() {
    let src = sample_docx();
    let (out, rep) = docx::patch_docx_text_bytes(&src, "长夜将尽", "a < b & c > d").unwrap();
    assert!(rep.replacements >= 1);
    // 输出仍必须是合法 docx（能被自己重新读出来）
    let text = docx::extract_text_layer(&out).unwrap();
    assert!(text.contains("a < b & c > d"), "特殊字符应原样回到文本层");
    // 原始字节里不能出现裸的 & 或 < 破坏 XML
    let xml = String::from_utf8_lossy(&out);
    assert!(xml.contains("&lt;") || !xml.contains("a < b"), "应做 XML 转义");
}

// 3) 双次往返：md→docx→md→docx→md，第二次 md 必须等于第一次
#[test]
fn double_roundtrip_is_stable() {
    let md = "# 标题\n\n**粗**与*斜*与`code`\n\n- 一\n- 二\n\n> 引用\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let opts = DocxOptions::default();
    let d1 = match orditex_convert::export(md, Target::Docx, &opts).unwrap() {
        Exported::Docx(d) => d.bytes,
        _ => panic!(),
    };
    let m1 = to_md(&d1);
    let d2 = match orditex_convert::export(&m1, Target::Docx, &opts).unwrap() {
        Exported::Docx(d) => d.bytes,
        _ => panic!(),
    };
    let m2 = to_md(&d2);
    assert_eq!(m1, m2, "第二次往返结果应与第一次一致（幂等）");
}

// 4) 空文档 / 只有空白 / 只有换行
#[test]
fn degenerate_documents_do_not_crash() {
    let opts = DocxOptions::default();
    for src in ["", "   ", "\n\n\n", "\t\n \n"] {
        let out = orditex_convert::export(src, Target::Docx, &opts);
        assert!(out.is_ok(), "空文档导出不该失败: {src:?} -> {:?}", out.err());
        if let Ok(Exported::Docx(d)) = out {
            let back = to_md(&d.bytes);
            assert!(back.trim().is_empty(), "空文档回读应还是空: {back:?}");
        }
    }
}

// 5) Unicode 边界：emoji / 组合字符 / 中日韩混排
#[test]
fn unicode_edges_roundtrip() {
    let md = "# 😀 表情\n\n组合字 a\u{0301} 与 中文，JP カタカナ，한국어\n";
    let opts = DocxOptions::default();
    let d = match orditex_convert::export(md, Target::Docx, &opts).unwrap() {
        Exported::Docx(d) => d.bytes,
        _ => panic!(),
    };
    let back = to_md(&d);
    assert!(back.contains("😀"), "emoji 丢了");
    assert!(back.contains("カタカナ"), "日文丢了");
    assert!(back.contains("한국어"), "韩文丢了");
}

// 6) 大文档：5000 段，时间与内容都要过
#[test]
fn large_document_roundtrip() {
    let mut md = String::new();
    for i in 0..5000 {
        md.push_str(&format!("第 {i} 段：这段文字用于验证大文档往返是否稳定。\n\n"));
    }
    let opts = DocxOptions::default();
    let t = std::time::Instant::now();
    let d = match orditex_convert::export(&md, Target::Docx, &opts).unwrap() {
        Exported::Docx(d) => d.bytes,
        _ => panic!(),
    };
    let export_ms = t.elapsed().as_millis();

    let t = std::time::Instant::now();
    let back = to_md(&d);
    let import_ms = t.elapsed().as_millis();
    eprintln!("[bench] 5000 段 md→docx {export_ms}ms，docx→md {import_ms}ms，docx {} KB", d.len() / 1024);

    assert!(back.contains("第 4999 段"), "最后一段丢了");
    assert!(export_ms < 5000 && import_ms < 5000, "大文档往返超时：{export_ms}ms / {import_ms}ms");
}

// 7) 补丁后 zip 条目名与顺序不变、无重复条目
#[test]
fn patch_keeps_entry_list_identical() {
    let src = sample_docx();
    let names = |b: &[u8]| -> Vec<String> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(b.to_vec())).unwrap();
        let mut v = Vec::new();
        for i in 0..z.len() {
            let f = z.by_index(i).unwrap();
            let n: String = f.name().map(|c| c.to_string()).unwrap_or_default();
            v.push(n);
        }
        v
    };
    let before = names(&src);
    let (after_bytes, _) = docx::patch_docx_text_bytes(&src, "长夜将尽", "长夜已尽").unwrap();
    let after = names(&after_bytes);
    assert_eq!(before, after, "条目名或顺序变了");
    let mut sorted = after.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), after.len(), "出现了重复条目");
}


