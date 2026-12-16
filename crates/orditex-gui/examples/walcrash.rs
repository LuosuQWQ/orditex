//! 造一个"正打字时进程被硬杀"的现场，用来验证 S9（写盘前落 WAL + 启动检测）。
//!
//! 用法（`scripts\crash-test.ps1` 会串起来）：
//! ```text
//! cargo run --release --example walcrash -- <文档路径> <编辑条数>
//! ```
//!
//! 它走的是**和 GUI 完全一样的路径**：`Document::from_path`（含工程根锚定 + 锁 + WAL 重放）
//! → `insert_text`（每次都 `append_wal`）→ `std::process::abort()`。
//! abort 不跑析构、不 flush，等价于被 `taskkill /F` 或断电。
//!
//! 为什么放在 example 而不是产品里：`orditex.exe` 里不该有"能主动 abort 进程"的分支。
//! 这个场景又必须跨进程才测得出来（断言得由另一个进程做），所以做成独立例子。

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().unwrap_or_else(|| {
        eprintln!("用法: walcrash <文档路径> <编辑条数>");
        std::process::exit(2);
    }));
    let n: usize = args
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            eprintln!("用法: walcrash <文档路径> <编辑条数>");
            std::process::exit(2);
        });

    let Some(mut doc) = orditex_gui::app::Document::from_path(path.clone()) else {
        eprintln!("打不开: {}", path.display());
        std::process::exit(3);
    };
    if doc.readonly {
        eprintln!("只读（拿不到锁？）：{}", path.display());
        std::process::exit(4);
    }
    for i in 0..n {
        doc.insert_text(&format!("{i} "));
        doc.dirty = true;
    }
    eprintln!("walcrash: 已插入 {n} 条编辑，现在 abort（不 flush、不析构）");
    // 等价于页面崩溃 / taskkill /F：WAL 里的记录必须已经在盘上
    std::process::abort();
}
