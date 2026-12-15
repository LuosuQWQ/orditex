//! 云端占位符 / 分层存储文件的识别。
//!
//! OneDrive「按需文件」、Windows 分层存储（HFS）这类文件在磁盘上只有 ~1KB 元数据，
//! 读内容会触发联网下载。断网或同步端没跑时读出来是 0 字节——
//! 编辑器若把它当"空文件"，用户一保存就把云端那份真内容覆盖成空。

const ATTR_OFFLINE: u32 = 0x0000_1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// 是不是「内容还没到本地」的文件。
pub fn is_placeholder(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        match std::fs::metadata(path) {
            Ok(m) => {
                let a = m.file_attributes();
                (a & (ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS)) != 0
            }
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}
