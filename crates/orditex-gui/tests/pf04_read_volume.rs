//! PF-04：打开大文件不该把整篇读进内存。
//!
//! 取证办法：`GetProcessIoCounters` 读**本进程**的累计读盘字节数，
//! 前后一减就是 `DocIo::open` 实际读了多少——比测时间稳，也比测内存准。
#![cfg(windows)]

use std::time::Instant;

#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operations: u64,
    write_operations: u64,
    other_operations: u64,
    read_bytes: u64,
    write_bytes: u64,
    other_bytes: u64,
}

unsafe extern "system" {
    fn GetCurrentProcess() -> *mut std::ffi::c_void;
    fn GetProcessIoCounters(handle: *mut std::ffi::c_void, counters: *mut IoCounters) -> i32;
}

fn read_bytes_total() -> u64 {
    let mut c = IoCounters::default();
    let ok = unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut c) };
    assert!(ok != 0, "GetProcessIoCounters 失败");
    c.read_bytes
}

fn write_big(path: &std::path::Path, total_mb: usize) {
    use std::io::Write;
    let block = "第一章 测试行 abc\r\nabcdefghijklmnopqrstuvwxyz 0123456789\r\n".repeat(2000); // ≈ 106 KB
    let mut f = std::fs::File::create(path).unwrap();
    let mut written = 0usize;
    let target = total_mb * 1024 * 1024;
    while written < target {
        f.write_all(block.as_bytes()).unwrap();
        written += block.len();
    }
    f.flush().unwrap();
}

/// 打开 32MB 文件：只许读头尾取样（几十 KB），不许把整篇读一遍。
#[test]
fn pf04_opening_a_big_file_does_not_read_it_whole() {
    let dir = std::env::temp_dir().join(format!("orditex-pf04-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("big.md");
    // 32MB 就够拉开差距（整篇读 vs 只取样），也别把并行跑的其它用例的磁盘挤爆
    write_big(&file, 32);
    let size = std::fs::metadata(&file).unwrap().len();
    assert!(size > 5 << 20, "必须超过分片阈值才走大文件分支");

    let before = read_bytes_total();
    let t0 = Instant::now();
    let io = orditex_gui::io::DocIo::open(&file);
    let dt = t0.elapsed();
    let delta = read_bytes_total().saturating_sub(before);

    assert_eq!(io.encoding, orditex_store::TextEncoding::Utf8, "取样也要认出 UTF-8");
    assert_eq!(io.newline, orditex_store::NewlineStyle::Crlf, "取样也要认出 CRLF");
    assert!(
        delta < 8 << 20,
        "打开 {} MB 的文件读了 {} MB（{} ms）：应当只取样头尾，别整篇读（PF-04）",
        size / 1024 / 1024,
        delta / 1024 / 1024,
        dt.as_millis()
    );
    drop(io);
    let _ = std::fs::remove_dir_all(&dir);
}
