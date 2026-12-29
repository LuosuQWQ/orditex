//! F-14 图片导出共用逻辑：md 图片地址拆解、本地图片读取与尺寸探测、显示宽度计算。
//!
//! 只内嵌本地 PNG / JPEG / GIF；远程地址、data:、缺失、损坏、超大文件一律返回
//! [`ImageIssue`]，由各导出器转成文本占位，绝不产生悬空关系或坏媒体条目。

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// 正文列宽上限的默认值（逻辑 px / pt），没有图片上下文或调用方没给合法上限时用它。
pub const DEFAULT_MAX_WIDTH: f32 = 640.0;

/// 单张图片允许嵌入的最大字节数；超过则降级为文本占位。
pub(crate) const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// 最终显示高度的病态保护（逻辑 px）：正常图片碰不到，只防 1 x 10^9 这种长图撑爆 EMU / CSS。
const MAX_DISPLAY_HEIGHT_PX: f64 = 9600.0;

/// F-14 图片导出上下文：docx / html 共用；plain 不需要它也会按 `[图: p]` 输出。
#[derive(Debug, Clone)]
pub struct ImageExport {
    /// 解析 md 相对路径的基准目录（通常为文档所在目录）。空路径等价于当前工作目录。
    pub base_dir: PathBuf,
    /// 显示宽度覆盖，单位逻辑 px/pt。key 为 md 图片的 src（去掉尖括号与 title 后的路径），
    /// 与 `.orditex/images.json` / GUI 的 `image_widths` 一致；value 非正数或 NaN 会被忽略。
    pub widths: HashMap<String, f32>,
    /// 正文列宽上限（逻辑 px/pt）：自然宽和覆盖宽都不会超过它；<=0 或非有限值回退到 640。
    pub max_width: f32,
    /// 导出中间解析路径 → 源 md 里的原始路径，只用于降级文案/warning 显示；为空时原样显示。
    pub source_names: HashMap<String, String>,
}

impl Default for ImageExport {
    fn default() -> Self {
        Self { base_dir: PathBuf::new(), widths: HashMap::new(), max_width: DEFAULT_MAX_WIDTH, source_names: HashMap::new() }
    }
}

impl ImageExport {
    /// 以基准目录新建：无宽度覆盖、上限 640。
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self { base_dir: base_dir.into(), ..Self::default() }
    }

    /// 设置宽度覆盖表（一般来自工程 `.orditex/images.json`，由调用方读好传入）。
    pub fn with_widths(mut self, widths: HashMap<String, f32>) -> Self {
        self.widths = widths;
        self
    }

    /// 设置正文列宽上限（调用方给的「内容宽度 pt」）。
    pub fn with_max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    /// 生效的列宽上限：非正 / NaN / 无穷大回退默认 640。
    pub fn effective_max_width(&self) -> f32 {
        if self.max_width.is_finite() && self.max_width > 0.0 {
            self.max_width
        } else {
            DEFAULT_MAX_WIDTH
        }
    }

    /// 降级显示/warning 用的原始 src 路径；没有别名时就是当前路径。
    pub(crate) fn source_label(&self, path: &str) -> String {
        self.source_names.get(path).cloned().unwrap_or_else(|| path.to_string())
    }

    /// 最终显示尺寸（逻辑 px/pt）：先取宽度覆盖（key 依次尝试规范 src、md 里的原始 src），
    /// 没有合法覆盖就用自然像素宽；两者都夹到列宽上限，高度按自然宽高比等比计算。
    pub(crate) fn display_size(&self, src: &str, raw: &str, pixel_w: u32, pixel_h: u32) -> (f64, f64) {
        let natural_w = pixel_w.max(1) as f64;
        let natural_h = pixel_h.max(1) as f64;
        let override_w = self.widths.get(src).or_else(|| self.widths.get(raw.trim())).copied();
        let want = match override_w {
            Some(w) if w.is_finite() && w > 0.0 => w as f64,
            _ => natural_w,
        };
        let mut width = want.min(self.effective_max_width() as f64);
        let mut height = width * natural_h / natural_w;
        if height > MAX_DISPLAY_HEIGHT_PX {
            let k = MAX_DISPLAY_HEIGHT_PX / height;
            width *= k;
            height = MAX_DISPLAY_HEIGHT_PX;
        }
        (width, height)
    }
}

/// 把 md 图片圆括号里的原始内容拆成（路径, 可选 title）。
///
/// - `a.png` → (`a.png`, None)
/// - `a.png "标题"` → (`a.png`, Some(`标题`))；单引号 / 圆括号包住的 title 同样认
/// - `<my pic.png>` → (`my pic.png`, None)；尖括号里可以有空格，后面还能跟 title
///
/// 返回的路径与 GUI `parse_image_line` 的 `src` 一致，也是 `.orditex/images.json` 的 key。
pub(crate) fn split_image_dest(raw: &str) -> (String, Option<String>) {
    let s = raw.trim();
    let (path, tail) = if let Some(rest) = s.strip_prefix('<') {
        match rest.find('>') {
            Some(end) => (rest[..end].trim().to_string(), rest[end + 1..].trim()),
            None => split_first_token(s),
        }
    } else {
        split_first_token(s)
    };
    (path, parse_title(tail))
}

fn split_first_token(s: &str) -> (String, &str) {
    match s.find(char::is_whitespace) {
        Some(i) => (s[..i].to_string(), s[i..].trim()),
        None => (s.to_string(), ""),
    }
}

fn parse_title(tail: &str) -> Option<String> {
    let t = tail.trim();
    let bytes = t.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    let close = match bytes[0] {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        _ => return None,
    };
    if bytes[bytes.len() - 1] != close {
        return None;
    }
    Some(t[1..t.len() - 1].to_string())
}

/// 支持的图片格式（按文件内容嗅探，不看扩展名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageFormat {
    Png,
    Jpeg,
    Gif,
}

impl ImageFormat {
    /// docx 媒体文件扩展名。
    pub(crate) fn ext(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Gif => "gif",
        }
    }

    /// html data URI 的 MIME。
    pub(crate) fn mime(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
        }
    }
}

/// 图片没能嵌入的原因；`reason()` 直接进 HTML 降级说明和 docx warnings。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageIssue {
    Remote,
    DataUri,
    Unsupported,
    Missing,
    Unreadable,
    TooLarge,
    BadImage,
}

impl ImageIssue {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            ImageIssue::Remote => "远程图片未下载",
            ImageIssue::DataUri => "不支持 data: 内联图片",
            ImageIssue::Unsupported => "不支持的图片地址",
            ImageIssue::Missing => "找不到图片文件",
            ImageIssue::Unreadable => "图片文件读取失败",
            ImageIssue::TooLarge => "图片超过 20MB 上限",
            ImageIssue::BadImage => "图片已损坏或格式不支持（仅 PNG/JPEG/GIF）",
        }
    }
}

/// 已校验可嵌入的本地图片。
pub(crate) struct LoadedImage {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
    pub pixel_w: u32,
    pub pixel_h: u32,
}

/// 按 `base_dir` 解析并读取本地图片，探测格式与像素尺寸。
pub(crate) fn load_image(base_dir: &Path, path: &str) -> Result<LoadedImage, ImageIssue> {
    let s = path.trim();
    if s.is_empty() {
        return Err(ImageIssue::Missing);
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Err(ImageIssue::Remote);
    }
    if lower.starts_with("data:") {
        return Err(ImageIssue::DataUri);
    }
    if has_url_scheme(&lower) {
        return Err(ImageIssue::Unsupported);
    }
    let p = Path::new(s);
    let full: PathBuf = if p.is_absolute() { p.to_path_buf() } else { base_dir.join(p) };
    let meta = std::fs::metadata(&full).map_err(|_| ImageIssue::Missing)?;
    if !meta.is_file() {
        return Err(ImageIssue::Missing);
    }
    if meta.len() > MAX_IMAGE_BYTES as u64 {
        return Err(ImageIssue::TooLarge);
    }
    let bytes = std::fs::read(&full).map_err(|_| ImageIssue::Unreadable)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageIssue::TooLarge);
    }
    let format = detect_format(&bytes).ok_or(ImageIssue::BadImage)?;
    let (w, h) = probe_dimensions(&bytes, format).ok_or(ImageIssue::BadImage)?;
    if w == 0 || h == 0 {
        return Err(ImageIssue::BadImage);
    }
    Ok(LoadedImage { bytes, format, pixel_w: w, pixel_h: h })
}

/// 是否是可由目录基准解析的本地相对路径（绝对路径 / 远程 / data / 其它 scheme 均不参与章节前缀解析）。
pub(crate) fn is_local_relative_dest(path: &str) -> bool {
    let s = path.trim();
    if s.is_empty() { return false; }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") || has_url_scheme(&lower) {
        return false;
    }
    !Path::new(s).is_absolute()
}

/// 形如 `scheme://` 的其它协议（ftp / file 等）；Windows 盘符 `C:\` / `C:/` 不会命中。
fn has_url_scheme(lower: &str) -> bool {
    match lower.find("://") {
        Some(pos) if pos > 0 => lower[..pos]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')),
        _ => false,
    }
}

fn detect_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else {
        None
    }
}

fn probe_dimensions(bytes: &[u8], format: ImageFormat) -> Option<(u32, u32)> {
    match format {
        // image crate 没开 gif feature：GIF 只读逻辑屏幕描述符里的宽高（之后仅原样搬运字节）。
        ImageFormat::Gif => {
            if bytes.len() < 10 {
                return None;
            }
            let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
            let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
            Some((w, h))
        }
        ImageFormat::Png | ImageFormat::Jpeg => {
            let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
            match reader.format() {
                Some(image::ImageFormat::Png) | Some(image::ImageFormat::Jpeg) => reader.into_dimensions().ok(),
                _ => None,
            }
        }
    }
}

/// 标准 Base64（带 `=` 填充），给 HTML data URI 用。
pub(crate) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize]);
        out.push(TABLE[((n >> 12) & 63) as usize]);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] } else { b'=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] } else { b'=' });
    }
    String::from_utf8(out).expect("base64 字母表是 ASCII")
}

/// 逻辑 px 的 CSS 数值：整数直接写整数，否则最多两位小数并去掉尾零。
pub(crate) fn format_px(px: f64) -> String {
    let rounded = (px * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_plain_angle_and_titled_destinations() {
        assert_eq!(split_image_dest("images/a.png"), ("images/a.png".into(), None));
        assert_eq!(split_image_dest("a.png \"标题\""), ("a.png".into(), Some("标题".into())));
        assert_eq!(split_image_dest("a.png 'title'"), ("a.png".into(), Some("title".into())));
        assert_eq!(split_image_dest("a.png (title)"), ("a.png".into(), Some("title".into())));
        assert_eq!(split_image_dest("<my pic.png>"), ("my pic.png".into(), None));
        assert_eq!(split_image_dest("<my pic.png> \"说明\""), ("my pic.png".into(), Some("说明".into())));
        assert_eq!(split_image_dest("  <a b.png>  "), ("a b.png".into(), None));
        // 只有空白分隔、引号不闭合：路径仍取第一段，title 不认。
        assert_eq!(split_image_dest("a.png \"未闭合"), ("a.png".into(), None));
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(&[0xFF, 0xFE, 0xFD]), "//79");
        assert_eq!(base64_encode(&[0x00, 0x10, 0x83]), "ABCD");
    }

    #[test]
    fn px_formatting_is_compact() {
        assert_eq!(format_px(320.0), "320");
        assert_eq!(format_px(333.5), "333.5");
        assert_eq!(format_px(1000.0 / 3.0), "333.33");
        assert_eq!(format_px(0.004), "0");
    }

    #[test]
    fn display_size_prefers_override_then_caps() {
        let mut widths = HashMap::new();
        widths.insert("a.png".to_string(), 320.0f32);
        widths.insert("bad.png".to_string(), f32::NAN);
        widths.insert("neg.png".to_string(), -5.0);
        let ctx = ImageExport::new(".").with_widths(widths).with_max_width(500.0);
        assert_eq!(ctx.display_size("a.png", "a.png", 640, 480), (320.0, 240.0));
        // 自然宽 640 超过列宽 500 → 500，高等比 375。
        assert_eq!(ctx.display_size("nat.png", "nat.png", 640, 480), (500.0, 375.0));
        // 小图不放大。
        assert_eq!(ctx.display_size("small.png", "small.png", 100, 50), (100.0, 50.0));
        // 覆盖值非法 → 当没写。
        assert_eq!(ctx.display_size("bad.png", "bad.png", 200, 100), (200.0, 100.0));
        assert_eq!(ctx.display_size("neg.png", "neg.png", 200, 100), (200.0, 100.0));
        // 原始 key（带尖括号）也能命中覆盖。
        assert_eq!(ctx.display_size("a.png", "<a.png>", 640, 480), (320.0, 240.0));
    }

    #[test]
    fn max_width_falls_back_to_default() {
        assert_eq!(ImageExport::default().effective_max_width(), DEFAULT_MAX_WIDTH);
        assert_eq!(ImageExport::new(".").with_max_width(0.0).effective_max_width(), DEFAULT_MAX_WIDTH);
        assert_eq!(ImageExport::new(".").with_max_width(f32::NAN).effective_max_width(), DEFAULT_MAX_WIDTH);
        assert_eq!(ImageExport::new(".").with_max_width(f32::INFINITY).effective_max_width(), DEFAULT_MAX_WIDTH);
        assert_eq!(ImageExport::new(".").with_max_width(720.0).effective_max_width(), 720.0);
    }

    #[test]
    fn detects_remote_and_missing_without_touching_disk() {
        let ctx = std::env::temp_dir();
        assert_eq!(load_image(&ctx, "https://example.com/a.png").err(), Some(ImageIssue::Remote));
        assert_eq!(load_image(&ctx, "HTTP://example.com/a.png").err(), Some(ImageIssue::Remote));
        assert_eq!(load_image(&ctx, "data:image/png;base64,AAAA").err(), Some(ImageIssue::DataUri));
        assert_eq!(load_image(&ctx, "ftp://example.com/a.png").err(), Some(ImageIssue::Unsupported));
        assert_eq!(load_image(&ctx, "orditex-no-such-file-xyz.png").err(), Some(ImageIssue::Missing));
        assert_eq!(load_image(&ctx, "").err(), Some(ImageIssue::Missing));
    }
}
