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

/// Windows 注册表字体显示名 → 文件路径（`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`）。
/// 下拉框给用户看标准字体名（Arial Narrow / 微软雅黑），而不是 arialn.ttf / ARIALNB.TTF 这类内部文件名。
#[cfg(windows)]
fn registry_font_entries() -> Vec<(String, PathBuf)> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(key: isize, subkey: *const u16, options: u32, sam: u32, result: *mut isize) -> i32;
        fn RegEnumValueW(key: isize, index: u32, name: *mut u16, name_len: *mut u32, reserved: *mut u32, typ: *mut u32, data: *mut u8, data_len: *mut u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }
    const HKLM: isize = 0x8000_0002_u32 as i32 as isize;
    const HKCU: isize = 0x8000_0001_u32 as i32 as isize;
    const KEY_READ: u32 = 0x20019;
    const KEY_WOW64_64KEY: u32 = 0x0100;
    let sub: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts\0".encode_utf16().collect();
    let mut out = Vec::new();
    // Windows 10 1809+ lets a normal user install fonts without elevation. Those entries live in
    // HKCU and the files under %LOCALAPPDATA%\Microsoft\Windows\Fonts; reading only HKLM hid them.
    for root in [HKLM, HKCU] {
        let mut hkey: isize = 0;
        let rc = unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut hkey) };
        if rc != 0 { continue; }
        let mut index: u32 = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let mut data = [0u8; 2048];
            let mut dlen = data.len() as u32;
            let mut typ: u32 = 0;
            let r = unsafe { RegEnumValueW(hkey, index, name.as_mut_ptr(), &mut nlen, std::ptr::null_mut(), &mut typ, data.as_mut_ptr(), &mut dlen) };
            if r != 0 { break; }
            index += 1;
            if typ != 1 && typ != 2 { continue; }
            let wide_name = &name[..(nlen as usize).min(name.len())];
            let display = String::from_utf16_lossy(wide_name).trim_matches('\0').trim().to_string();
            if display.is_empty() || dlen < 2 { continue; }
            let wide_data: Vec<u16> = data[..dlen as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let raw_path = String::from_utf16_lossy(&wide_data).trim_matches('\0').trim().to_string();
            if raw_path.is_empty() { continue; }
            // 显示名去掉 "(TrueType)" / "(OpenType)" 等注册表后缀；保留族名与 Bold/Italic 等字重以区分变体。
            let label = match display.rfind(" (") {
                Some(pos) if display.ends_with(')') => display[..pos].trim().to_string(),
                _ => display.clone(),
            };
            if label.is_empty() { continue; }
            let mut p = PathBuf::from(raw_path.replace("\\", "/"));
            if !p.is_absolute() { p = PathBuf::from(r"C:\Windows\Fonts").join(p); }
            if p.is_file() { out.push((label, p)); }
        }
        unsafe { RegCloseKey(hkey); }
    }
    out
}
#[cfg(not(windows))] fn registry_font_entries() -> Vec<(String, PathBuf)> { Vec::new() }

/// 全部字体选项（友好名称 + 路径），注册表优先、未注册文件用去扩展名文件名补足；按路径去重，按显示名排序。
/// 不再把 ariali.ttf / ARIALN.TTF 之类内部文件名直接显示给用户。
pub fn system_font_files() -> Vec<(String, PathBuf)> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for (label, path) in registry_font_entries() {
        let key = path.to_string_lossy().to_lowercase();
        if seen.insert(key) { out.push((label, path)); }
    }
    let mut font_dirs = vec![PathBuf::from(r"C:\Windows\Fonts")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        font_dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }
    for dir in font_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue; };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !matches!(ext.as_str(), "ttf" | "ttc" | "otf") { continue; }
            let key = p.to_string_lossy().to_lowercase();
            if seen.contains(&key) { continue; }
            let stem = p.file_stem().and_then(|x| x.to_str()).unwrap_or("").trim().to_string();
            if stem.is_empty() { continue; }
            // 未注册文件极少；至少去掉扩展名，避免把 .TTF 当字体名。
            let label = stem.replace('_', " ");
            if seen.insert(key) { out.push((label, p)); }
        }
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then(a.1.cmp(&b.1)));
    out
}

/// 常见东亚/中日韩字体族判断（显示名或文件名）。无字体解析依赖，覆盖系统自带与常见开源 CJK 字体。
pub fn is_cjk_font(label: &str, path: &std::path::Path) -> bool {
    let hay = format!("{} {}", label.to_lowercase(), path.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase());
    const KEYS: &[&str] = &["hanyi", "han yi", "qihei", "汉仪", "旗黑", "yahei", "雅黑", "simsun", "宋体", "nsimsun", "simhei", "黑体", "kaiti", "楷体", "fangsong", "仿宋", "dengxian", "等线", "jhenghei", "正黑", "mingliu", "细明体", "meiryo", "メイリオ", "yu gothic", "游ゴシック", "yu mincho", "游明朝", "ms gothic", "ms mincho", "msgothic", "msmincho", "malgun", "맑은", "batang", "gulim", "gungsuh", "noto sans cjk", "noto serif cjk", "source han", "思源", "pingfang", "苹方", "heiti", "songti", "hiragino", "wenquanyi", "sarasa", "lxgw", "霞鹜", "harmonyos", "鸿蒙", "华文", "方正", "stxihei", "stkaiti", "stheiti", "stsong", "stfangsong", "simsunb", "mingliub", "deng"];
    KEYS.iter().any(|k| hay.contains(k))
}

/// 英文字体下拉：排除纯 CJK 字体与符号/图标字体，只列可用于拉丁正文的字体（友好显示名）。
pub fn latin_font_files() -> Vec<(String, PathBuf)> {
    // A role selects the first glyph source, not a separate font library. CJK typefaces
    // (including Hanyi Qihei / YaHei) also carry Latin glyphs and are valid choices here.
    selectable_font_files()
}

/// One shared, selectable library for both typography roles. Only symbol/icon faces are hidden.
pub fn selectable_font_files() -> Vec<(String, PathBuf)> {
    system_font_files().into_iter().filter(|(label, _path)| {
        let l = label.to_lowercase();
        const ICON: &[&str] = &["wingding", "webding", "marlett", "segment mdl2", "segmdl2", "holomdl2", "fabric", "awesome", "symbola", "emoji", "icon", "braille", "music", "mdl2 assets"];
        !ICON.iter().any(|k| l.contains(k))
    }).collect()
}

/// 中文字体下拉：只列真正可用的 CJK 字体；若启发式没有命中，退回全列表（Auto 之外仍有选择）。
pub fn cjk_font_files() -> Vec<(String, PathBuf)> {
    let picked: Vec<(String, PathBuf)> = system_font_files().into_iter().filter(|(label, path)| is_cjk_font(label, path)).collect();
    if picked.is_empty() { system_font_files() } else { picked }
}

/// 配置里存的是文件路径；在下拉选项里找回其友好名称；若文件未列出，回退去扩展名文件名（绝不显示 .ttf/.ttc 原始后缀）。
pub fn font_display_name(path: &std::path::Path, options: &[(String, PathBuf)]) -> String {
    if let Some((label, _)) = options.iter().find(|(_, p)| p == path || p.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) { return label.clone(); }
    let stem = path.file_stem().and_then(|x| x.to_str()).unwrap_or("").trim().replace('_', " ");
    if stem.is_empty() { path.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default() } else { stem }
}

/// 一个真实存在的字重面：字体文件 + 集合（.ttc/.otc）内的 face 下标 + OS/2 `usWeightClass`。
///
/// 字重只来自字体本身：不合成中间值，不对位图做膨胀，也不假装支持字体没有的档位。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightFace {
    pub weight: u16,
    pub path: PathBuf,
    pub index: u32,
}

fn face_name(face: &ttf_parser::Face<'_>, ids: &[u16]) -> Option<String> {
    for &id in ids {
        let mut fallback: Option<String> = None;
        for n in face.names() {
            if n.name_id != id { continue; }
            let Some(raw) = n.to_string() else { continue };
            let text = raw.trim().to_string();
            if text.is_empty() { continue; }
            if n.platform_id == ttf_parser::PlatformId::Windows && (n.language_id == 0x0409 || n.language_id == 0) {
                return Some(text);
            }
            if fallback.is_none() { fallback = Some(text); }
        }
        if fallback.is_some() { return fallback; }
    }
    None
}

/// 字体的排版家族名（name ID 16），没有则退回传统家族名（ID 1）。
fn face_family_name(face: &ttf_parser::Face<'_>) -> Option<String> { face_name(face, &[16, 1]) }
fn family_key(name: &str) -> String { name.trim().to_lowercase() }
fn face_is_upright(face: &ttf_parser::Face<'_>) -> bool { !face.is_italic() && !face.is_oblique() }

/// 一个字体文件中所有直立的 face：(字重, face 下标, 规范化家族名)。
fn upright_faces_in_file(path: &std::path::Path) -> Vec<(u16, u32, String)> {
    let Some(bytes) = font_bytes(path) else { return Vec::new(); };
    let count = ttf_parser::fonts_in_collection(bytes).unwrap_or(1);
    let mut out = Vec::new();
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(bytes, index) else { continue; };
        if !face_is_upright(&face) { continue; }
        let Some(family) = face_family_name(&face) else { continue; };
        let weight = face.weight().to_number().clamp(100, 900);
        out.push((weight, index, family_key(&family)));
    }
    out
}

type FaceCache = std::sync::Mutex<std::collections::HashMap<String, Vec<WeightFace>>>;
type DirFace = (String, u16, u32, PathBuf);
type DirFaceCache = std::sync::Mutex<std::collections::HashMap<String, Vec<DirFace>>>;

fn weight_face_cache() -> &'static FaceCache {
    static CACHE: OnceLock<FaceCache> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}
fn dir_face_cache() -> &'static DirFaceCache {
    static CACHE: OnceLock<DirFaceCache> = OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 同一目录下的字体目录扫描（只在按文件名找不到同族其它字重时做一次，之后走缓存）。
fn installed_faces_in_dir(dir: &std::path::Path) -> Vec<DirFace> {
    let key = dir.to_string_lossy().to_lowercase();
    if let Some(hit) = weight_face_cache_dir_get(&key) { return hit; }
    let mut faces: Vec<DirFace> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if !matches!(ext.as_str(), "ttf" | "ttc" | "otf" | "otc") { continue; }
            for (weight, index, family) in upright_faces_in_file(&p) {
                faces.push((family, weight, index, p.clone()));
            }
        }
    }
    if let Ok(mut c) = dir_face_cache().lock() { c.insert(key, faces.clone()); }
    faces
}
fn weight_face_cache_dir_get(key: &str) -> Option<Vec<DirFace>> {
    dir_face_cache().lock().ok().and_then(|c| c.get(key).cloned())
}

/// 从该文件字体表读出家族名与自身字重，再在同目录中收集所有同家族、直立的真实字重面
/// （目录扫描结果按目录缓存，只在第一次用到时解析一次；每个字重取一个 face，按字重升序）。
/// 不用文件名前缀猜测——文件名既不可靠（`seguisb` vs `segoeui`），也不能区分同前缀不同族。
fn weight_faces(base: &std::path::Path) -> Vec<WeightFace> {
    let key = base.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(hit) = weight_face_cache().lock().ok().and_then(|c| c.get(&key).cloned()) { return hit; }

    let dir = base.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let base_face = font_bytes(base).and_then(|bytes| ttf_parser::Face::parse(bytes, 0).ok());
    let base_weight = base_face.as_ref().map(|f| f.weight().to_number().clamp(100, 900)).unwrap_or(400);
    let root_family = base_face.as_ref().and_then(face_family_name).map(|s| family_key(&s));

    let mut by_weight: std::collections::BTreeMap<u16, WeightFace> = std::collections::BTreeMap::new();
    by_weight.insert(base_weight, WeightFace { weight: base_weight, path: base.to_path_buf(), index: 0 });

    if let Some(root_family) = root_family.as_deref() {
        for (family, weight, index, path) in installed_faces_in_dir(&dir) {
            if family != root_family { continue; }
            by_weight.entry(weight).or_insert(WeightFace { weight, path, index });
        }
    }

    let mut out: Vec<WeightFace> = by_weight.into_values().collect();
    if out.is_empty() { out.push(WeightFace { weight: 400, path: base.to_path_buf(), index: 0 }); }
    if let Ok(mut c) = weight_face_cache().lock() { c.insert(key, out.clone()); }
    out
}

/// 当前字体族可用的真实字重档位（升序去重）。默认字体找不到时至少返回 `[400]`。
pub fn available_weights(cjk: Option<&std::path::Path>) -> Vec<u16> {
    let base: Option<PathBuf> = match cjk { Some(p) => Some(p.to_path_buf()), None => system_fonts().ui_path.clone() };
    let Some(base) = base else { return vec![400]; };
    let faces = weight_faces(&base);
    let mut weights: Vec<u16> = faces.iter().map(|f| f.weight).collect();
    weights.sort_unstable();
    weights.dedup();
    if weights.is_empty() { vec![400] } else { weights }
}

/// 请求字重吸附到最近的真实档位；等距时取较重的一档。
pub fn nearest_weight(weights: &[u16], requested: u16) -> u16 {
    weights.iter().copied().min_by(|&a, &b| {
        a.abs_diff(requested).cmp(&b.abs_diff(requested)).then_with(|| b.cmp(&a))
    }).unwrap_or_else(|| requested.clamp(100, 900))
}

/// Markdown 粗体在同一字体族里选真实档位：优先标准粗体档（≥700）中第一个比基础档重的；
/// 没有 700+ 时取已有的最重档；基础档已是全族最重时保持同档（不再合成）。
pub fn strong_weight_for(weights: &[u16], base: u16) -> u16 {
    weights.iter().copied().filter(|&w| w > base).find(|&w| w >= 700)
        .or_else(|| weights.iter().copied().rev().find(|&w| w > base))
        .unwrap_or(base)
}

/// 把选中的真实 face 登记进 `FontDefinitions`；同一个 (路径, 下标) 复用已有的数据名，避免重复 atlas。
fn load_face_into(
    fonts: &mut egui::FontDefinitions,
    loaded: &mut Vec<(String, WeightFace)>,
    preferred: &str,
    face: &WeightFace,
    owned: bool,
) -> Option<String> {
    if let Some((name, _)) = loaded.iter().find(|(_, f)| f == face) { return Some(name.clone()); }
    let bytes: Option<&'static [u8]> = if owned {
        std::fs::read(&face.path).ok().map(|v| Box::leak(v.into_boxed_slice()) as &'static [u8])
    } else {
        font_bytes(&face.path)
    };
    let bytes = bytes?;
    let mut data = egui::FontData::from_static(bytes);
    data.index = face.index;
    fonts.font_data.insert(preferred.to_owned(), data.into());
    loaded.push((preferred.to_owned(), face.clone()));
    Some(preferred.to_owned())
}
/// 装进 egui：CJK 字体插到 Proportional 首位，等宽族把 CJK 追加为回退
pub fn install(ctx: &egui::Context) {
    install_with(ctx, None, None, true);
}

/// 装字体的口味：`cjk`/`latin` 是用户指定路径（`None` = 自动挑）。
///
/// 字重只使用字体族里真实存在的 face（`body` 用请求吸附后的真实字重，`body-bold` 用同族真实粗体），不做描边或位图膨胀。
pub fn install_tuned(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
) {
    let _ = want_bold;
    install_with_weight(ctx, cjk, latin, true, 400);
}

/// 带用户选择：`cjk` / `latin` 是字体文件的绝对路径（`None` = 自动挑）。
pub fn install_with(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
) { install_with_weight(ctx, cjk, latin, want_bold, 400); }

/// 安装正文/UI 字体，并仅为当前字体下拉可见行注册至多 8 个样例字体族（mmap 文件页，滚动时替换）。
pub fn install_tuned_with_previews(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    previews: &[PathBuf],
) { install_with_previews(ctx, cjk, latin, true, previews, 400); }

/// 正文按数值字重安装：同一份字体字节登记成带不同轮廓加粗量的 `body` / `body-bold` 字族。
pub fn install_tuned_weighted_with_previews(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    previews: &[PathBuf],
    weight: u16,
) { install_with_previews(ctx, cjk, latin, true, previews, weight); }

/// 启动路径：与 install_tuned 相同，但带上配置的字重。
pub fn install_tuned_weighted(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
    weight: u16,
) { install_with_weight(ctx, cjk, latin, want_bold, weight); }

fn install_with_weight(ctx: &egui::Context, cjk: Option<&std::path::Path>, latin: Option<&std::path::Path>, want_bold: bool, weight: u16) {
    install_with_previews(ctx, cjk, latin, want_bold, &[], weight);
}

fn install_with_previews(
    ctx: &egui::Context,
    cjk: Option<&std::path::Path>,
    latin: Option<&std::path::Path>,
    want_bold: bool,
    previews: &[PathBuf],
    weight: u16,
) {
    let _ = want_bold;
    let mut fonts = egui::FontDefinitions::default();
    let sys = system_fonts();
    let owned = std::env::var("ORDITEX_FONT_OWNED").is_ok();

    // 字重只从字体真实存在的数据里选：主字体族（CJK；Auto 时是系统正文字体）提供可用档位，
    // 基础字重与 Markdown 粗体都只是在该字族已有 face 之间切换，不做任何位图膨胀/描边合成。
    let primary_base: Option<PathBuf> = match cjk { Some(p) => Some(p.to_path_buf()), None => sys.ui_path.clone() };
    let faces: Vec<WeightFace> = primary_base.as_deref().map(weight_faces).unwrap_or_default();
    let mut weights: Vec<u16> = faces.iter().map(|f| f.weight).collect();
    weights.sort_unstable();
    weights.dedup();
    if weights.is_empty() { weights.push(400); }
    let ui_weight = nearest_weight(&weights, 400);
    let body_weight = nearest_weight(&weights, weight);
    let strong_weight = strong_weight_for(&weights, body_weight);
    let face_for = |w: u16| -> Option<WeightFace> { faces.iter().find(|f| f.weight == w).cloned() };
    let ui_face = face_for(ui_weight);
    let body_face = face_for(body_weight).or_else(|| ui_face.clone());
    let strong_face = face_for(strong_weight).or_else(|| body_face.clone()).or_else(|| ui_face.clone());
    let mut loaded: Vec<(String, WeightFace)> = Vec::new();

    // UI chrome/回退用常规面（族里最接近 400 的真实档位）。
    let ui_name = ui_face.as_ref().and_then(|f| load_face_into(&mut fonts, &mut loaded, "orditex-cjk", f, owned));
    if let Some(name) = &ui_name {
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) { list.insert(0, name.clone()); }
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) { list.push(name.clone()); }
    }

    // 英文字体如果单独指定，保持它作为拉丁字形来源；其真实字重面同样由同一档位吸附（见下）。
    let mono_bytes = match latin { Some(p) => font_bytes(p), None => sys.mono_path.as_deref().and_then(font_bytes) };
    let latin_faces: Vec<WeightFace> = latin.map(weight_faces).unwrap_or_default();
    let latin_weights: Vec<u16> = {
        let mut w: Vec<u16> = latin_faces.iter().map(|f| f.weight).collect();
        w.sort_unstable(); w.dedup(); w
    };
    let latin_body_name = if let Some(_) = latin {
        if latin_weights.is_empty() {
            if let Some(bytes) = mono_bytes {
                fonts.font_data.insert("orditex-latin-body".to_owned(), egui::FontData::from_static(bytes).into());
                Some("orditex-latin-body".to_owned())
            } else { None }
        } else {
            let lw = nearest_weight(&latin_weights, body_weight);
            let lface = latin_faces.iter().find(|f| f.weight == lw).cloned();
            lface.as_ref().and_then(|f| load_face_into(&mut fonts, &mut loaded, "orditex-latin-body", f, owned))
        }
    } else { None };
    let latin_strong_name = if let Some(_) = latin {
        if latin_weights.is_empty() {
            latin_body_name.clone()
        } else {
            let sw = strong_weight_for(&latin_weights, nearest_weight(&latin_weights, body_weight));
            let sface = latin_faces.iter().find(|f| f.weight == sw).cloned();
            sface.as_ref().and_then(|f| load_face_into(&mut fonts, &mut loaded, "orditex-latin-bold", f, owned))
        }
    } else { None };
    if let Some(bytes) = mono_bytes {
        fonts.font_data.insert("orditex-mono".to_owned(), egui::FontData::from_static(bytes).into());
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) { list.insert(0, "orditex-mono".to_owned()); }
    }

    // 正文字重面与 Markdown 粗体面：都是字族里真实存在的 face；若字族只有一档，两者就是同一档。
    let body_name = body_face.as_ref().and_then(|f| load_face_into(&mut fonts, &mut loaded, "orditex-body", f, owned));
    let strong_name = strong_face.as_ref().and_then(|f| load_face_into(&mut fonts, &mut loaded, "orditex-bold", f, owned));
    BOLD_LOADED.store(strong_name.is_some(), std::sync::atomic::Ordering::Relaxed);

    let explicit_latin = latin.is_some();
    let mut plain: Vec<String> = Vec::new();
    if let Some(n) = &ui_name { plain.push(n.clone()); }
    plain.push("Hack".to_owned());

    let mut body: Vec<String> = Vec::new();
    if explicit_latin { if let Some(n) = &latin_body_name { body.push(n.clone()); } }
    if let Some(n) = &body_name { body.push(n.clone()); }
    for n in &plain { if !body.contains(n) { body.push(n.clone()); } }

    let mut body_bold: Vec<String> = Vec::new();
    if explicit_latin { if let Some(n) = &latin_strong_name { body_bold.push(n.clone()); } }
    if let Some(n) = &strong_name { body_bold.push(n.clone()); }
    for n in &body { if !body_bold.contains(n) { body_bold.push(n.clone()); } }

    fonts.families.insert(egui::FontFamily::Name("body".into()), body.clone());
    fonts.families.insert(egui::FontFamily::Name("body-bold".into()), body_bold);

    let mut bold_list: Vec<String> = Vec::new();
    if explicit_latin { if let Some(n) = &latin_strong_name { bold_list.push(n.clone()); } }
    if let Some(n) = &strong_name { bold_list.push(n.clone()); }
    for n in &body { if !bold_list.contains(n) { bold_list.push(n.clone()); } }
    if bold_list.is_empty() { bold_list.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default()); }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_list);

    // Preview faces: register only the rows currently visible in the open font dropdown.
    // Owned bytes + content-addressed names: previews are swapped on scroll / dropdown switch,
    // so never recycle a font name for different bytes or rely on a borrowed mapping lifetime.
    // Validate with ab_glyph first; a broken / unsupported system entry is skipped, never allowed
    // to panic epaint's lazy font parser while the user opens the dropdown.
    let mut registered: Vec<PathBuf> = Vec::new();
    for path in previews.iter().take(8) {
        let Ok(bytes) = std::fs::read(path) else { continue; };
        if ab_glyph::FontRef::try_from_slice(&bytes).is_err() { continue; }
        let id = preview_font_key(path);
        let key = format!("orditex-preview-data-{id}");
        fonts.font_data.insert(key.clone(), egui::FontData::from_owned(bytes).into());
        fonts.families.insert(egui::FontFamily::Name(format!("orditex-preview-{id}").into()), vec![key]);
        registered.push(path.clone());
    }
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("orditex_preview_paths"), registered));

    ctx.set_fonts(fonts);
}
/// 当前 Context 中已注册的字体样例族（仅可见行）。未注册时返回 None，调用方回退到 UI 字体。
pub fn preview_family_for(ctx: &egui::Context, path: &std::path::Path) -> Option<egui::FontFamily> {
    let paths = ctx.data(|d| d.get_temp::<Vec<PathBuf>>(egui::Id::new("orditex_preview_paths")))?;
    if !paths.iter().any(|p| p == path || p.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())) { return None; }
    Some(egui::FontFamily::Name(format!("orditex-preview-{}", preview_font_key(path)).into()))
}

/// Cache identity for a preview font: normalized path hash. Different files never share a name.
fn preview_font_key(path: &std::path::Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.to_string_lossy().replace('/', "\\").to_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// 是否有真正的粗体字体可用（决定用字体族还是描边模拟）
/// 当前进程有没有装粗体字体（没有就退化成描边加粗）
pub fn has_bold() -> bool {
    BOLD_LOADED.load(std::sync::atomic::Ordering::Relaxed)
}


#[cfg(test)]
mod font_discovery_tests {
    use super::*;

    #[test]
    fn chinese_font_heuristics_include_hanyi_qihei_and_not_latin_ui_fonts() {
        assert!(is_cjk_font("汉仪旗黑 35简", std::path::Path::new("HanYiQiHei-35Jian-Regular-2.ttf")));
        assert!(is_cjk_font("HYQiHei-60S", std::path::Path::new("x.ttf")));
        assert!(is_cjk_font("微软雅黑", std::path::Path::new("msyh.ttc")));
        assert!(!is_cjk_font("Segoe UI", std::path::Path::new("segoeui.ttf")));
        assert_eq!(nearest_weight(&[290, 400, 700], 345), 400, "tie between 290 and 400 prefers heavier");
        assert_eq!(nearest_weight(&[290, 400, 700], 345 - 1), 290);
        let yahei = std::path::Path::new(r"C:\Windows\Fonts\msyh.ttc");
        if yahei.is_file() {
            let w = available_weights(None);
            assert_eq!(w, vec![290, 400, 700], "Microsoft YaHei real weights are Light(290)/Regular(400)/Bold(700): {w:?}");
        }
        let segui_sb = std::path::Path::new(r"C:\Windows\Fonts\seguisb.ttf");
        if segui_sb.is_file() {
            let w = available_weights(Some(segui_sb));
            assert!(w.contains(&400) && w.contains(&600) && w.contains(&900), "Segoe UI siblings discovered via name table despite file prefix mismatch: {w:?}");
            assert!(!w.contains(&500) && !w.contains(&800), "Segoe UI static family has no fake 500/800 stops");
        }
    }
}

#[cfg(all(test, windows))]
mod per_user_font_integration {
    use super::*;
    #[test]
    fn installed_per_user_hanyi_font_is_in_cjk_dropdown_options() {
        let Some(local) = std::env::var_os("LOCALAPPDATA") else { return; };
        let dir = PathBuf::from(local).join(r"Microsoft\Windows\Fonts");
        let Ok(rd) = std::fs::read_dir(&dir) else { return; };
        let installed: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| {
            let n = p.file_name().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            (n.contains("hanyi") || n.contains("qihei")) && matches!(p.extension().and_then(|x| x.to_str()), Some("ttf" | "ttc" | "otf"))
        }).collect();
        if installed.is_empty() { return; }
        let options = cjk_font_files();
        let shared_latin = latin_font_files();
        for path in &installed {
            assert!(shared_latin.iter().any(|(_, p)| p.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())), "CJK font must be selectable in shared Latin role");
            let hit = options.iter().any(|(_, p)| p.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy()));
            assert!(hit, "per-user installed font {:?} missing from CJK options: {:?}", path, options.iter().map(|x| &x.0).collect::<Vec<_>>());
        }
    }
}
