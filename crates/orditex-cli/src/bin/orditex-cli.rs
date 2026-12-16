//! `orditex-cli` 入口：只做 argv → lib::run → 退出码。
//! 退出码 = 错误码（docs/contracts/04-错误码.md），见 orditex-cli/src/out.rs。
fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = orditex_cli::run(argv);
    std::process::exit(code);
}