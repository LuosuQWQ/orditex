//! 构建脚本：把图标和版本信息嵌进 exe。
//! winres 是纯 Rust 的，不需要 rc.exe，CI 上也能跑。
//!
//! 坑：`set_icon` 的相对路径是相对**构建脚本所在目录**解析的，
//! 直接用 "../assets/orditex.ico" 会报 "Could not compile resource file"。用绝对路径。
fn main() {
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
        res.set("ProductName", "orditex");
        res.set("FileDescription", "orditex 文本编辑器");
        res.set("LegalCopyright", "MIT");
        res.set("OriginalFilename", "orditex.exe");
        if let Err(e) = res.compile() {
            println!("cargo:warning=嵌入图标失败：{e}");
        }
    }
}
