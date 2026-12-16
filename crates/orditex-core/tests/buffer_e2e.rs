//! P1 端到端：DocBuffer（rope / 分片）打开 → 编辑 → 保存，全程 headless。
use std::fs;
use std::path::{Path, PathBuf};

use orditex_core::{DocBuffer, TextBuffer};

fn workdir(tag: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("work")
        .join("e2e");
    let p = root.join(tag);
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn big_text(lines: usize) -> String {
    let mut s = String::with_capacity(lines * 64);
    for i in 0..lines {
        s.push_str(&format!("第 {i} 行：用于端到端测试的中文内容 with english mixed\n"));
    }
    s
}

#[test]
fn small_file_uses_rope_and_saves() {
    let dir = workdir("small");
    let path = dir.join("a.md");
    fs::write(&path, "alpha\nbeta\n").unwrap();

    let (mut buf, recovered) = DocBuffer::open(&path).unwrap();
    assert!(!recovered);
    assert!(!buf.is_chunked(), "小文件应走 rope");

    buf.replace(0..0, "Z").unwrap();
    assert_eq!(&*buf.line(1), "Zalpha");
    buf.save_to(&path).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "Zalpha\nbeta\n");
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn large_file_uses_chunks_and_round_trips() {
    let dir = workdir("large");
    let path = dir.join("big.md");
    let text = big_text(120_000); // ~6MB，超过 5MB 阈值
    fs::write(&path, &text).unwrap();

    let (mut buf, recovered) = DocBuffer::open(&path).unwrap();
    assert!(!recovered);
    assert!(buf.is_chunked(), "大文件应走分片");

    let expect_len = text.len();
    assert_eq!(buf.len_bytes(), expect_len);

    // 头部插入 + 尾部追加 + 中间删除
    buf.replace(0..0, "头").unwrap();
    let tail = buf.len_bytes();
    buf.replace(tail..tail, "尾").unwrap();
    let mid = buf.line_to_byte(1000).unwrap();
    buf.replace(mid..mid + 3, "").unwrap();

    buf.save_to(&path).unwrap();

    let on_disk = fs::read(&path).unwrap();
    assert_eq!(on_disk.len(), buf.len_bytes(), "落盘长度应与缓冲区一致");
    let s = String::from_utf8(on_disk).unwrap();
    assert!(s.starts_with('头'), "头部插入应生效");
    assert!(s.ends_with('尾'), "尾部追加应生效");
    assert_eq!(
        s,
        buf.slice(0..buf.len_bytes()).to_string(),
        "落盘内容应与缓冲区逐字节一致"
    );
    // 合并后分片目录应被清空
    let chunks = orditex_core::chunks_dir_for(&path);
    assert!(!chunks.exists() || fs::read_dir(&chunks).map(|d| d.count()).unwrap_or(0) == 0);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn undo_stack_replays_typing_then_restores() {
    let dir = workdir("undo");
    let path = dir.join("u.md");
    fs::write(&path, "").unwrap();
    let (mut buf, _) = DocBuffer::open(&path).unwrap();
    let mut st = orditex_core::UndoStack::new(200, 500);

    let t0 = std::time::Instant::now();
    for (i, ch) in "hello 世界".chars().enumerate() {
        let at = buf.len_bytes();
        let s = ch.to_string();
        buf.replace(at..at, &s).unwrap();
        st.record_at(at, "", &s, t0 + std::time::Duration::from_millis(20 * i as u64));
        if i > 0 && i % 5 == 0 {
            // 制造时间断点，避免全部合并成一步
        }
    }
    assert_eq!(&*buf.slice(0..buf.len_bytes()), "hello 世界");

    while st.undo(&mut buf).unwrap().is_some() {}
    assert_eq!(&*buf.slice(0..buf.len_bytes()), "");
    fs::remove_dir_all(&dir).ok();
}


// ---------------------------------------------------------------- 字节边界（ST-02）

/// 中文/emoji 文档里，落在字符中间的字节偏移不能 panic。
#[test]
fn byte_offsets_in_the_middle_of_a_char_do_not_panic() {
    use orditex_core::{TextBuffer, DocBuffer};
    let buf = DocBuffer::from_text("中文😀abc".to_string());
    let len = buf.len_bytes();
    // 任意 start/end 组合都不能 panic（以前 `&text[start..end]` 直接崩）
    for a in 0..=len {
        for b in a..=len {
            let _ = buf.slice(a..b);
        }
    }
}

/// `--at byte:1` 这种"切在第一个汉字中间"的锚点必须**报错**，而不是让后面 replace 崩掉。
#[test]
fn anchor_byte_inside_a_char_is_rejected() {
    use orditex_core::{TextBuffer, DocBuffer};
    let buf = DocBuffer::from_text("中文".to_string());
    let inside = orditex_core::Anchor::parse("byte:1").expect("能解析");
    let err = inside.resolve(&buf);
    assert!(err.is_err(), "byte:1 落在「中」字中间，应当报错，实际 {err:?}");
    // 边界上的要能过
    assert!(orditex_core::Anchor::parse("byte:3").unwrap().resolve(&buf).is_ok());
}
