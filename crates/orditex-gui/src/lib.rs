//! orditex 图形前端的库入口。
//!
//! 拆成 lib + bin 是为了让**纯逻辑**（侧栏行构建、重命名校验、i18n 完整性、主题 token）
//! 能进自动化测试——这些不该靠人眼看截图。
//!
//! 有 UI 依赖的部分（app / editor）也在库里，只是测试不碰它们。

pub mod app;
pub mod associate;
pub mod cjkfmt;
pub mod config;
pub mod dialog;
pub mod findscan;
pub mod fonts;
pub mod i18n;
pub mod ime;
pub mod io;
pub mod recent_files;
pub mod ipc;
pub mod mdmark;
pub mod session;
pub mod single;
pub mod shortcuts;
pub mod sidebar;
pub mod stitch;
pub mod templates;
pub mod theme;
pub mod ui;
pub mod win;
