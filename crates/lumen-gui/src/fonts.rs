//! 系统字体探测：不打包字体，运行时从 Windows 目录加载（U3 决策）
use std::path::PathBuf;
use std::sync::OnceLock;

/// 探测到的系统字体**只记路径**，不缓存字节。
///
/// 以前这里存 `Vec<u8>`：msyh.ttc + msyhbd.ttc 各约 19 MB，缓存一份、再 clone 一份进 egui，
/// 一个窗口里光字体就常驻 ~76 MB（真机实测：空窗口 252 MB 工作集）。现在每条路径只读一次、
/// 直接把所有权交给 egui，副本从 2 份降到 1 份；小窗（Compact）还干脆不装粗体。
pub struct LoadedFonts {
    pub ui_path: Option<PathBuf>,
    pub bold_path: Option<PathBuf>,
    pub mono_path: Option<PathBuf>,
}

static CACHE: OnceLock<LoadedFonts> = OnceLock::new();

// 首选**微软雅黑**：等线（Deng）在 12–15pt 下笔画太细，真机上"文件"两个字一半糊一半清楚。
// 雅黑的拉丁字形也够用，正文用它可以让中英混排落在同一条基线上（用户反馈"英文飞到天上"）。
const UI_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\NotoSansSC-VF.ttf",
];

/// 粗体（正文字体的 bold 版本；找不到就退化成"描边加粗"）
const BOLD_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\Dengb.ttf",
    r"C:\Windows\Fonts\simhei.ttf",
    r"C:\Windows\Fonts\seguisb.ttf",
];

const MONO_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\consola.ttf",
    r"C:\Windows\Fonts\CascadiaMono.ttf",
    r"C:\Windows\Fonts\lucon.ttf",
];

// ---- 字体字节：mmap 进来，不当 Vec 读 ----
//
// 为什么（2026-12-14 量出来的）：`FontData::from_owned(Vec)` 在 egui 里会被**复制两次**
// （`Context::font_definitions` 存一份、`ab_glyph::FontVec::try_from_vec` 再存一份），
// 于是 19 MB 的中文字体一装进去就是 3 份 ≈ 57 MB，粗体再来一遍 —— 实测「第一帧就涨了
// 71.6 MB」，跟窗口、GL 一点关系都没有。
//
// 改用 `FontData::from_static`：Cow::Borrowed 的 clone 是免费的，ab_glyph 也直接借用切片，
// 一份都不多。再把这唯一的字节用 mmap 变成**文件页**：多开的窗口共享同一份物理页，
// 系统吃紧时还能被回收（私有提交几乎为 0）。

use std::os::windows::ffi::OsStrExt;

#[repr(C)]
struct SecAttr {
    len: u32,
    sd: *const core::ffi::c_void,
    inherit: i32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        sa: *const SecAttr,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn CreateFileMappingW(
        file: isize,
        sa: *const SecAttr,
        protect: u32,
        hi: u32,
        lo: u32,
        name: *const u16,
    ) -> isize;
    fn MapViewOfFile(map: isize, access: u32, hi: u32, lo: u32, len: usize) -> *const core::ffi::c_void;
    fn GetFileSizeEx(h: isize, size: *mut i64) -> i32;
    fn CloseHandle(h: isize) -> i32;
}

const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0080;
const PAGE_READONLY: u32 = 0x02;
const FILE_MAP_READ: u32 = 0x04;

/// 把字体文件映射成 `&'static [u8]`（视图泄漏到进程结束——窗口就活这么久，值）。
///
/// 映射失败就退回 `fs::read` + 泄漏（还是 1 份，比 3 份强）。返回 None 表示这个路径用不了。
pub fn font_bytes(path: &std::path::Path) -> Option<&'static [u8]> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let f = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            core::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            0,
        );
        if f == -1 || f == 0 {
            return read_leak(path);
        }
        let mut size: i64 = 0;
        let _ = GetFileSizeEx(f, &mut size);
        let map = CreateFileMappingW(f, core::ptr::null(), PAGE_READONLY, 0, 0, core::ptr::null());
        let view = if map != 0 {
            MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0)
        } else {
            core::ptr::null()
        };
        // 视图活着就够了：mapping 和文件句柄都可以关，页照样在
        if map != 0 {
            let _ = CloseHandle(map);
        }
        let _ = CloseHandle(f);
        if view.is_null() || size <= 0 {
            return read_leak(path);
        }
        Some(std::slice::from_raw_parts(view as *const u8, size as usize))
    }
}

fn read_leak(path: &std::path::Path) -> Option<&'static [u8]> {
    let v = std::fs::read(path).ok()?;
    Some(Box::leak(v.into_boxed_slice()))
}

fn first_existing(cands: &[&str]) -> Option<(Vec<u8>, PathBuf)> {
    for c in cands {
        let p = PathBuf::from(c);
        if p.exists() {
            if let Ok(bytes) = std::fs::read(&p) {
                return Some((bytes, p));
            }
        }
    }
    None
}

pub fn system_fonts() -> &'static LoadedFonts {
    CACHE.get_or_init(|| LoadedFonts {
        ui_path: first_existing(UI_CANDIDATES).map(|(_, p)| p),
        bold_path: first_existing(BOLD_CANDIDATES).map(|(_, p)| p),
        mono_path: first_existing(MONO_CANDIDATES).map(|(_, p)| p),
    })
}

/// 这次运行会映射进来的字体文件（**用来给「别把系统里的 CJK 字体全塞进去」立个护栏**）。
///
/// 台账 PF-09 怀疑 209MB 基线内存是「字体集合太大」。实测这里**只装 3 个文件**
/// （ui / bold / mono 各一），而且是 mmap 的文件页、多窗口共享 —— 字体这一项解释不了 209MB。
/// 这个探针让「有人以后改成遍历全目录」这种回归能被用例挡住。
pub fn loaded_font_files() -> Vec<(PathBuf, u64)> {
    let f = system_fonts();
    [&f.ui_path, &f.bold_path, &f.mono_path]
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let len = std::fs::metadata(p).ok()?.len();
            Some((p.clone(), len))
        })
        .collect()
}

/// 这次运行到底装没装粗体字体（小窗不装，编辑区会退化成"描边加粗"）
static BOLD_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 列出 `C:\Windows\Fonts` 里可用的字体文件（首选项的字体下拉用）。
pub fn system_font_files() -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(r"C:\Windows\Fonts") {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if matches!(ext.as_str(), "ttf" | "ttc" | "otf") {
                if let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_string()) {
                    out.push((name, p));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

/// 装进 egui：CJK 字体插到 Proportional 首位，等宽族把 CJK 追加为回退
pub fn install(ctx: &egui::Context) {
    install_with(ctx, None, None, true);
}

/// 装字体的三种口味：`cjk`/`latin` 是用户指定路径（`None` = 自动挑），
/// `want_bold` = 要不要装粗体字体。
///
/// **`want_bold` 现在是摆设，粗体一律装**（2026-12-14）：以前小窗（单开的 md/txt）不装粗体，
/// 想靠 editor 里那条「描边模拟」兜底 —— 但那条兜底其实只加了 0.35pt 字距，
/// 粗体看起来和正文一模一样（用户当场反馈「粗体不渲染」）。
/// 粗体是**文件页**（mmap），不是私有内存，省下来的那点不值得让粗体失效。
pub fn install_tuned(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
) {
    let _ = want_bold;
    install_with(ctx, cjk, latin, true);
}

/// 带用户选择：`cjk` / `latin` 是字体文件的绝对路径（`None` = 自动挑）。
pub fn install_with(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
) {
    let mut fonts = egui::FontDefinitions::default();
    let sys = system_fonts();
    // 每条路径只读一次，读到的 Vec 直接交给 egui（`from_owned` 拿走所有权，不再 clone）
    // 对比测量用：`LUMEN_FONT_OWNED=1` 退回"读成 Vec 再交给 egui"的老路子，
    // 好让同一个 exe 上量出 mmap + from_static 到底省了多少。
    let owned = std::env::var("LUMEN_FONT_OWNED").is_ok();
    let ui_owned = match cjk {
        Some(p) => std::fs::read(p).ok(),
        None => sys.ui_path.as_deref().and_then(|p| std::fs::read(p).ok()),
    };
    let ui_bytes = match (owned, ui_owned) {
        (true, v) => v.map(|b| Box::leak(b.into_boxed_slice()) as &'static [u8]),
        (false, _) => match cjk {
            Some(p) => font_bytes(p),
            None => sys.ui_path.as_deref().and_then(font_bytes),
        },
    };
    let bold_bytes = if want_bold {
        match cjk {
            Some(p) => font_bytes(p),
            None => sys.bold_path.as_deref().and_then(font_bytes),
        }
    } else {
        None
    };
    let mono_bytes = match latin {
        Some(p) => font_bytes(p),
        None => sys.mono_path.as_deref().and_then(font_bytes),
    };
    BOLD_LOADED.store(bold_bytes.is_some(), std::sync::atomic::Ordering::Relaxed);

    if let Some(bytes) = ui_bytes {
        fonts
            .font_data
            .insert("lumen-cjk".to_owned(), egui::FontData::from_static(bytes).into());
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            list.insert(0, "lumen-cjk".to_owned());
        }
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            list.push("lumen-cjk".to_owned());
        }
    }

    if let Some(bytes) = mono_bytes {
        fonts
            .font_data
            .insert("lumen-mono".to_owned(), egui::FontData::from_static(bytes).into());
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            list.insert(0, "lumen-mono".to_owned());
        }
    }

    // 粗体族：**这个族必须永远存在**——工具栏的 B 按钮、标签栏都会无条件用
    // `FontFamily::Name("bold")`，族没注册的话 epaint 直接 panic
    // （"FontFamily::... is not bound to any fonts"，真机上启动即退）。
    // 小窗为了省内存不装粗体字体：那就把正文族挂上去，视觉不加粗（编辑区用描边模拟）。
    let body_list = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut bold_list: Vec<String> = Vec::new();
    if let Some(bytes) = bold_bytes {
        fonts
            .font_data
            .insert("lumen-bold".to_owned(), egui::FontData::from_static(bytes).into());
        bold_list.push("lumen-bold".to_owned());
    }
    bold_list.extend(body_list);
    fonts
        .families
        .insert(egui::FontFamily::Name("bold".into()), bold_list);

    // 正文族：**CJK 字体在前**。正文里中英混排时，若等宽英文字体在前，
    // 拉丁字母用 Consolas 的度量、汉字回退到雅黑，两条基线差一点点，
    // 视觉上就是"英文飘在上面"（用户反馈）。让雅黑（自带拉丁字形）做主导，
    // 中英就同族同基线；等宽仍留给代码块这类场景。
    if fonts.font_data.contains_key("lumen-cjk") {
        let mut body = vec!["lumen-cjk".to_owned()];
        body.push("Hack".to_owned()); // egui 自带等宽，做拉丁补充
        fonts
            .families
            .insert(egui::FontFamily::Name("body".into()), body);
    }

    ctx.set_fonts(fonts);
}

/// 是否有真正的粗体字体可用（决定用字体族还是描边模拟）
/// 当前进程有没有装粗体字体（没有就退化成描边加粗）
pub fn has_bold() -> bool {
    BOLD_LOADED.load(std::sync::atomic::Ordering::Relaxed)
}
