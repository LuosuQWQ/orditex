//! F-10..F-13 图片块：独占一行的 `![alt](path)` 在隐藏/当前行档下渲染成图片。
//!
//! - 纯文本仍是唯一真相：md 里只有相对路径；宽度进 `.orditex/images.json`（可选）。
//! - 只解可见图片（由编辑器按可见行调用）；全局纹理 LRU 有字节预算（32MB）。
//! - 只支持本地 png/jpeg（image crate 只开了这两个 feature）。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const IMG_PAD: f32 = 10.0;
pub const IMG_MIN_W: f32 = 48.0;
pub const IMG_BUDGET_BYTES: usize = 32 * 1024 * 1024;
const MAX_TEX_PIXELS: usize = 6_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedImage {
    pub alt: String,
    pub src: String,
}

/// 整行就是一个图片引用：`![alt](path)`，可带 `"title"` 或 `<path with space>`。
pub fn parse_image_line(line: &str) -> Option<ParsedImage> {
    let t = line.trim();
    if !t.starts_with("![") || !t.ends_with(')') {
        return None;
    }
    let close = t.find("](")?;
    if close < 2 {
        return None;
    }
    let alt = t[2..close].to_string();
    if alt.contains('\n') || alt.contains('[') || alt.contains(']') {
        return None;
    }
    let inner = t[close + 2..t.len() - 1].trim();
    if inner.is_empty() {
        return None;
    }
    let src = if let Some(stripped) = inner.strip_prefix('<') {
        let end = stripped.find('>')?;
        &stripped[..end]
    } else if let Some(i) = inner.find(|c: char| c.is_whitespace()) {
        &inner[..i]
    } else {
        inner
    };
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    Some(ParsedImage { alt, src: src.to_string() })
}

/// 图片行是不是「块」：全显示档一律显示源码；光标所在的那一行显示源码（方便改路径）。
pub fn is_block_image(mode: orditex_syntax::RenderMode, line: &str, li: usize, edit_line: usize) -> bool {
    if matches!(mode, orditex_syntax::RenderMode::All) || li == edit_line {
        return false;
    }
    parse_image_line(line).is_some()
}

fn clean_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// md 里的 src -> 本机绝对路径（只支持本地文件；http/https/data 返回 None）。
pub fn resolve_src(base_dir: &Path, src: &str) -> Option<PathBuf> {
    let s = src.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("file://")
    {
        return None;
    }
    let p = Path::new(s);
    if p.is_absolute() {
        Some(clean_path(p))
    } else {
        Some(clean_path(&base_dir.join(p)))
    }
}

type DimKey = (PathBuf, u64, u64);
fn dims_cache() -> &'static Mutex<HashMap<DimKey, Option<(u32, u32)>>> {
    static C: OnceLock<Mutex<HashMap<DimKey, Option<(u32, u32)>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_stamp(meta: &std::fs::Metadata) -> (u64, u64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    (mtime, meta.len())
}

/// 只读文件头拿宽高（按 path+mtime+len 缓存；文件换了会自动重读）。
pub fn image_dims(path: &Path) -> Option<(u32, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let (mtime, len) = file_stamp(&meta);
    let key = (path.to_path_buf(), mtime, len);
    if let Ok(g) = dims_cache().lock() {
        if let Some(v) = g.get(&key) {
            return *v;
        }
    }
    let dims = image::image_dimensions(path).ok().filter(|(w, h)| *w > 0 && *h > 0);
    if let Ok(mut g) = dims_cache().lock() {
        g.insert(key, dims);
    }
    dims
}

#[derive(Debug, Clone)]
pub struct BlockMetrics {
    pub parsed: ParsedImage,
    /// 文件存在且能读出宽高
    pub ok: bool,
    /// 显示尺寸（pt）
    pub width: f32,
    pub height: f32,
    pub path: Option<PathBuf>,
}

/// 一行图片块的显示尺寸。`widths` 是 `.orditex/images.json` 里的宽度覆盖（按 src 原文做 key）。
pub fn block_metrics(
    line: &str,
    base_dir: &Path,
    content_w: f32,
    widths: &HashMap<String, f32>,
) -> Option<BlockMetrics> {
    let parsed = parse_image_line(line)?;
    let content_w = content_w.max(120.0);
    let path = resolve_src(base_dir, &parsed.src);
    let dims = path.as_deref().and_then(image_dims);
    match dims {
        Some((nw, nh)) => {
            let want = widths.get(&parsed.src).copied().unwrap_or(nw as f32);
            let width = want.clamp(IMG_MIN_W.min(content_w), content_w);
            let height = (width * nh as f32 / nw as f32).max(24.0);
            Some(BlockMetrics { parsed, ok: true, width, height, path })
        }
        None => {
            let width = content_w.min(420.0);
            Some(BlockMetrics { parsed, ok: false, width, height: 44.0, path })
        }
    }
}

/// 块在行表里占的总高度（图片 + 上下留白）。
pub fn block_total_height(m: &BlockMetrics) -> f32 {
    m.height + IMG_PAD * 2.0
}

struct CacheEntry {
    key: (PathBuf, u64, u64, u32),
    tex: egui::TextureHandle,
    bytes: usize,
    last: u64,
}

/// 每个 App 一份的图片纹理缓存（TextureHandle 绑定到各自的 egui Context，不能做成进程级）。
pub struct ImageCache {
    entries: Vec<CacheEntry>,
    tick: u64,
    pub loads: u64,
    pub evictions: u64,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self { entries: Vec::new(), tick: 0, loads: 0, evictions: 0 }
    }
}

impl ImageCache {
    pub fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 取（或解码并上传）一张图。`target_w_px` 是显示宽度乘 ppp（按显示尺寸降采样）。
    pub fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        target_w_px: u32,
    ) -> Result<egui::TextureId, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("找不到图片（{e}）"))?;
        let (mtime, len) = file_stamp(&meta);
        let tw = target_w_px.clamp(32, 3800);
        let key = (path.to_path_buf(), mtime, len, tw);
        self.tick += 1;
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == key) {
            e.last = self.tick;
            return Ok(e.tex.id());
        }
        let decoded = image::open(path).map_err(|e| format!("解码失败（{e}）"))?;
        let mut img = if decoded.width() > tw {
            let nh = ((decoded.height() as f32) * (tw as f32) / (decoded.width() as f32)).round().max(1.0);
            decoded.resize_exact(tw, nh.max(1.0) as u32, image::imageops::FilterType::Triangle)
        } else {
            decoded
        };
        let px = img.width() as usize * img.height() as usize;
        if px > MAX_TEX_PIXELS {
            let scale = (MAX_TEX_PIXELS as f32 / px as f32).sqrt();
            let nw = ((img.width() as f32 * scale).round() as u32).max(1);
            let nh = ((img.height() as f32 * scale).round() as u32).max(1);
            img = img.resize_exact(nw, nh, image::imageops::FilterType::Triangle);
        }
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width() as usize, rgba.height() as usize);
        let color = egui::ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw());
        self.loads += 1;
        let tex = ctx.load_texture(
            format!("orditex-img-{}-{tw}", self.loads),
            color,
            egui::TextureOptions::LINEAR,
        );
        self.entries.push(CacheEntry { key, tex, bytes: w * h * 4, last: self.tick });
        self.evict_if_needed();
        Ok(self.entries.iter().max_by_key(|e| e.last).map(|e| e.tex.id()).unwrap())
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > 1 && self.bytes() > IMG_BUDGET_BYTES {
            let Some((idx, _)) = self.entries.iter().enumerate().min_by_key(|(_, e)| e.last) else {
                break;
            };
            self.entries.remove(idx);
            self.evictions += 1;
        }
    }
}

/// `from_dir` 下的 markdown 要引用 `to` 时写的相对路径（正斜杠）。
pub fn relative_path(from_dir: &Path, to: &Path) -> String {
    let from: Vec<Component> = from_dir.components().collect();
    let to_c: Vec<Component> = to.components().collect();
    let mut i = 0;
    while i < from.len() && i < to_c.len() && from[i] == to_c[i] {
        i += 1;
    }
    // 盘符不一样 / 无公共前缀：退回绝对路径
    if i == 0 {
        return to.to_string_lossy().replace('\\', "/");
    }
    let mut out = PathBuf::new();
    for _ in i..from.len() {
        out.push("..");
    }
    for c in &to_c[i..] {
        out.push(c.as_os_str());
    }
    out.to_string_lossy().replace('\\', "/")
}

/// 把一张内存里的 RGBA 图编码成 PNG（剪贴板 DIB 转过来的用）。
pub fn encode_png_rgba(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur = std::io::Cursor::new(&mut out);
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut cur, image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// 从 DIB（CF_DIB / CF_DIBV5）字节转 RGBA 图。支持 24/32bpp 的 BI_RGB 与 32bpp BI_BITFIELDS。
#[cfg(windows)]
pub fn dib_to_rgba(dib: &[u8]) -> Option<image::RgbaImage> {
    if dib.len() < 40 {
        return None;
    }
    let u32_at = |o: usize| -> Option<u32> { dib.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())) };
    let u16_at = |o: usize| -> Option<u16> { dib.get(o..o + 2).map(|b| u16::from_le_bytes(b.try_into().unwrap())) };
    let hdr = u32_at(0)? as usize;
    let width_i = u32_at(4)? as i32;
    let height_i = u32_at(8)? as i32;
    let bpp = u16_at(14)?;
    let comp = u32_at(16)?;
    if width_i <= 0 || height_i == 0 || width_i > 20000 || height_i.abs() > 20000 {
        return None;
    }
    let w = width_i as usize;
    let h = height_i.unsigned_abs() as usize;
    let top_down = height_i < 0;
    let bytes_off = match (comp, bpp) {
        (0, 24) | (0, 32) => hdr + if bpp <= 8 { 1024 } else { 0 },
        (3, 32) if hdr >= 108 => hdr,
        (3, 32) => hdr + 12,
        _ => return None,
    };
    let stride = ((w * bpp as usize + 31) / 32) * 4;
    if bytes_off + stride * h > dib.len() {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let row = &dib[bytes_off + src_row * stride..bytes_off + src_row * stride + stride];
        for x in 0..w {
            let (r, g, b) = if bpp == 32 {
                let i = x * 4;
                (row[i + 2], row[i + 1], row[i])
            } else {
                let i = x * 3;
                (row[i + 2], row[i + 1], row[i])
            };
            let o = (y * w + x) * 4;
            rgba[o] = r;
            rgba[o + 1] = g;
            rgba[o + 2] = b;
            rgba[o + 3] = 255;
        }
    }
    image::RgbaImage::from_raw(w as u32, h as u32, rgba)
}

#[cfg(windows)]
mod clip {
    unsafe extern "system" {
        fn OpenClipboard(hwnd: isize) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> isize;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
        fn GlobalLock(hmem: isize) -> *mut u8;
        fn GlobalUnlock(hmem: isize) -> i32;
        fn GlobalSize(hmem: isize) -> usize;
    }

    unsafe fn read_format(fmt: u32) -> Option<Vec<u8>> {
        let h = unsafe { GetClipboardData(fmt) };
        if h == 0 {
            return None;
        }
        let size = unsafe { GlobalSize(h) };
        if size == 0 {
            return None;
        }
        let ptr = unsafe { GlobalLock(h) };
        if ptr.is_null() {
            return None;
        }
        let out = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
        unsafe { GlobalUnlock(h) };
        Some(out)
    }

    /// 从剪贴板拿位图：先试 "PNG" 注册格式（多数现代应用会放），再试 CF_DIBV5 / CF_DIB。
    pub fn read_clipboard_image() -> Option<(Vec<u8>, &'static str)> {
        unsafe {
            if OpenClipboard(0) == 0 {
                return None;
            }
            let result = (|| {
                let name: Vec<u16> = "PNG\0".encode_utf16().collect();
                let png_fmt = RegisterClipboardFormatW(name.as_ptr());
                if png_fmt != 0 && IsClipboardFormatAvailable(png_fmt) != 0 {
                    if let Some(bytes) = read_format(png_fmt) {
                        if image::load_from_memory(&bytes).is_ok() {
                            return Some((bytes, "png"));
                        }
                    }
                }
                for fmt in [17u32, 8u32] {
                    if IsClipboardFormatAvailable(fmt) != 0 {
                        if let Some(dib) = read_format(fmt) {
                            if let Some(img) = super::dib_to_rgba(&dib) {
                                if let Some(png) = super::encode_png_rgba(&img) {
                                    return Some((png, "png"));
                                }
                            }
                        }
                    }
                }
                None
            })();
            CloseClipboard();
            result
        }
    }
}

/// 剪贴板里有没有图片（有就返回编码后的字节 + 扩展名）。非 Windows 恒 None。
pub fn clipboard_image() -> Option<(Vec<u8>, &'static str)> {
    #[cfg(windows)]
    {
        clip::read_clipboard_image()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 拖进来的文件 / 对话框选的文件：扩展名像不像图片。
pub fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("png") | Some("jpg") | Some("jpeg") | Some("webp") | Some("gif") | Some("bmp")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_block_image_lines() {
        let p = parse_image_line("![封面](images/cover.png)").unwrap();
        assert_eq!(p.alt, "封面");
        assert_eq!(p.src, "images/cover.png");
        let p = parse_image_line("  ![](a.png \"t\")  ").unwrap();
        assert_eq!(p.src, "a.png");
        let p = parse_image_line("![x](<my pic.png>)").unwrap();
        assert_eq!(p.src, "my pic.png");
        assert!(parse_image_line("text ![a](b.png)").is_none());
        assert!(parse_image_line("![a](b.png) tail").is_none());
        assert!(parse_image_line("![a]()").is_none());
        assert!(parse_image_line("普通的一行").is_none());
    }

    #[test]
    fn resolves_relative_and_rejects_urls() {
        let base = Path::new("C:/proj/卷");
        let p = resolve_src(base, "../assets/a.png").unwrap();
        assert!(p.ends_with("assets/a.png") || p.ends_with("assets\\a.png"));
        assert!(resolve_src(base, "https://x/y.png").is_none());
        assert!(resolve_src(base, "data:image/png;base64,xxx").is_none());
    }

    #[test]
    fn relative_path_uses_dotdot() {
        let r = relative_path(Path::new("C:/proj/卷"), Path::new("C:/proj/assets/images/a.png"));
        assert_eq!(r, "../assets/images/a.png");
        let r = relative_path(Path::new("C:/proj"), Path::new("C:/proj/images/a.png"));
        assert_eq!(r, "images/a.png");
    }

    #[test]
    fn block_metrics_fits_or_reports_missing() {
        // 不用 %TEMP%：本机工作区进程在低完整性级别下写不了它（os error 5）
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("imgblock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("tiny.png");
        let mut img = image::RgbaImage::new(400, 200);
        for px in img.pixels_mut() {
            *px = image::Rgba([10, 20, 30, 255]);
        }
        img.save(&p).unwrap();
        let widths = HashMap::new();
        let line = format!("![t]({})", p.to_string_lossy());
        let m = block_metrics(&line, &dir, 600.0, &widths).unwrap();
        assert!(m.ok);
        assert_eq!(m.width, 400.0);
        assert_eq!(m.height, 200.0);
        assert_eq!(block_total_height(&m), 220.0);
        // 宽度覆盖（放大到 600 上限）
        let mut w2 = HashMap::new();
        w2.insert(p.to_string_lossy().to_string(), 800.0_f32);
        let m2 = block_metrics(&line, &dir, 600.0, &w2).unwrap();
        assert_eq!(m2.width, 600.0);
        assert_eq!(m2.height, 300.0);
        // 缺失文件：ok=false 占位
        let m3 = block_metrics("![x](nope.png)", &dir, 600.0, &widths).unwrap();
        assert!(!m3.ok);
        assert!(block_total_height(&m3) >= 60.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn block_only_when_not_editing_and_not_all_mode() {
        use orditex_syntax::RenderMode;
        let line = "![a](a.png)";
        assert!(is_block_image(RenderMode::Hidden, line, 3, usize::MAX));
        assert!(!is_block_image(RenderMode::Hidden, line, 3, 3));
        assert!(!is_block_image(RenderMode::All, line, 3, usize::MAX));
        assert!(is_block_image(RenderMode::CursorLine, line, 3, usize::MAX));
        assert!(!is_block_image(RenderMode::CursorLine, "普通", 3, usize::MAX));
    }
}
