//! ST-06：WAL fsync 失败时，保存必须中止（不能写出「正文改了、WAL 没落盘」的状态）。
//!
//! 单独一个测试二进制：要用 `ORDITEX_TEST_WAL_SYNC_FAIL` 这个测试钩子（进程级环境变量）。
#![cfg(windows)]

use orditex_gui::io::DocIo;

#[test]
fn st06_save_aborts_when_wal_fsync_fails() {
    let dir = std::env::temp_dir().join(format!("orditex-st06-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("d.md");
    std::fs::write(&file, "原文\n").unwrap();

    let (_text, mut io) = DocIo::load_text_anchored(&file, Some(&dir));
    io.append_wal(0, 0, "改"); // 先建一条 WAL 通道

    // 让 fsync 稳定失败
    unsafe { std::env::set_var("ORDITEX_TEST_WAL_SYNC_FAIL", "1") };
    let r = io.save(&file, "新内容\n");
    unsafe { std::env::remove_var("ORDITEX_TEST_WAL_SYNC_FAIL") };

    assert!(r.is_err(), "WAL 没落盘就必须中止保存，实际却写成功了");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "原文\n",
        "中止时正文不能被动过"
    );

    // 恢复之后能正常保存
    io.save(&file, "新内容\n").expect("钩子拿掉后应当能存");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "新内容\n");

    let _ = std::fs::remove_dir_all(&dir);
}
