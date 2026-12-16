//! PF-09 的护栏：字体集合必须**有界**（不是「把系统全部 CJK 字体塞进 atlas」）。
#![cfg(windows)]

#[test]
fn pf09_only_a_handful_of_font_files_are_mapped() {
    let files = orditex_gui::fonts::loaded_font_files();
    assert!(!files.is_empty(), "至少要装一个正文字体");
    assert!(
        files.len() <= 3,
        "只该装 ui/bold/mono 三个文件，实际 {} 个：{:?}",
        files.len(),
        files.iter().map(|(p, _)| p.display().to_string()).collect::<Vec<_>>()
    );
    let total: u64 = files.iter().map(|(_, len)| *len).sum();
    assert!(
        total < 60 * 1024 * 1024,
        "字体字节合计 {} MB，超过 60MB 说明装了不该装的东西（系统 CJK 全家桶约 500MB）",
        total / (1024 * 1024)
    );
}
