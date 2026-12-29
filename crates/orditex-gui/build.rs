//! 构建脚本：把图标和版本信息嵌进 exe。
//! winres 是纯 Rust 的，不需要 rc.exe，CI 上也能跑。
//!
//! 坑：`set_icon` 的相对路径是相对**构建脚本所在目录**解析的，
//! 直接用 "../assets/orditex.ico" 会报 "Could not compile resource file"。用绝对路径。
fn main() {
    // Compile-time toolchain used for the About dialog/update panel build stamp.
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let rustc_version = std::process::Command::new(&rustc).arg("--version").output().ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty()).unwrap_or_else(|| "rustc".to_string());
    println!("cargo:rustc-env=ORDITEX_BUILD_RUSTC={rustc_version}");
    println!("cargo:rustc-env=ORDITEX_BUILD_TARGET={}", std::env::var("TARGET").unwrap_or_default());
    #[cfg(windows)]
    {
        let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let ico = manifest.join("..").join("..").join("assets").join("orditex.ico");
        println!("cargo:rerun-if-changed={}", ico.display());
        if !ico.exists() {
            println!("cargo:warning=找不到图标：{}", ico.display());
            return;
        }
        let mut res = winres::WindowsResource::new();
        res.set_icon(ico.to_str().unwrap());
        res.set("ProductName", "Orditex");
        res.set("FileDescription", "Orditex - local-first Markdown writing studio");
        res.set("LegalCopyright", "Copyright (c) 2026 LuosuQWQ");
        res.set("OriginalFilename", "orditex.exe");
        if let Err(e) = res.compile() {
            println!("cargo:warning=嵌入图标失败：{e}");
        }
    }
}
