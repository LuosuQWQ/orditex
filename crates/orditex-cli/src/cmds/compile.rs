//! F-21 表外 CLI 命令：成稿 Compile（`compile`，别名 `book.compile`）。
//!
//! 不属于契约里的 42 条动作（不改 `CommandId`）；和 `trash.*` 一样由 `lib::run_inner`
//! 直接路由。职责只有三件：按 manifest/Binder 顺序收集章节、调 `orditex_convert::compile_book`
//! 合成、把产物原子写到 `out/`（或 `--out` 指定处）。
//!
//! 安全约定：
//! - 只读工程：`Project::open` 只在内存里合并磁盘变化，本命令从不 `save()` manifest、不写任何源文档；
//!   唯一可能写的工程状态文件是下面说的 `.orditex/compile.json`（仅自定义工程内产物目录时）；
//! - 归档（`.orditex/archive` / `meta.archived`）、产物目录里的旧文件不进成稿；
//!   缺失/读不出的文件只进 warnings 并跳过，不崩；
//! - 只看 `--include` / `--skip`（与路径/标题匹配），不看 manifest 的 `include_in_export`：
//!   现存 store 扫描把该字段默认写成 false（NodeMeta::default），拿它当排除信号会吞掉所有章节。
//! - 输出路径在写盘前逐个过 [`guard_outputs`]：绝不写进 `.orditex/`，绝不覆盖工程源文档
//!   （`out/` 之外的已有文件 / 清单节点一律拒绝，退出码 7 = Conflict）；
//! - `out/` 是约定的产物目录：里面同名的旧产物可以覆盖，但它不参与成稿（哪怕被登记进 manifest）。
//! - `--out` 指到工程内的其它目录：该目录里若已有任何工程节点（源稿区）→ 拒绝；是干净目录/新目录
//!   则允许写，成功后把目录登记进 `.orditex/compile.json`（本命令唯一会写的工程状态文件，且只在
//!   自定义工程内产物目录时写）——之后它和 `out/` 一样可重复覆盖、不会被当成章节回灌。
//!   工程外的 `--out` 是显式目标：允许写/覆盖已有文件，不登记。

use std::path::{Path, PathBuf};

use orditex_convert::{
    compile_book, CompileChapter, CompileFormats, CompileOptions, ImageExport, DEFAULT_HEADING_LEVEL,
};
use orditex_core::layout::{ManifestNode, NodeKind};
use orditex_store::Project;
use serde_json::{json, Value};

use crate::args::Args;
use crate::ctx;
use crate::out::{Fail, Outcome, Res};

/// 表外命令规范名。
pub const CMD: &str = "compile";

/// 默认产物目录（工程根下）。
pub const OUT_DIR: &str = "out";

/// 把 `<cmd>`（`compile` / `book.compile` / 下划线写法 `book_compile`）映射到规范名。
pub fn canonical(raw: &str) -> Option<&'static str> {
    let dotted = raw.trim().replace('_', ".");
    if dotted == "compile" || dotted == "book.compile" {
        Some(CMD)
    } else {
        None
    }
}

// ---------------------------------------------------------------- 入口

pub fn run(args: &Args) -> Res<Outcome> {
    let root = project_root(args)?;
    // 只在内存里读：开放工程时的 rescan 不落盘；本命令全程不 save()。
    let project = Project::open(&root)?;
    let manifest_title = project.manifest().title.clone();

    let formats = parse_formats(args)?;
    let title = args
        .get("title")
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| manifest_title.clone());
    let author = args.get("author").map(|s| s.to_string()).unwrap_or_default();
    let heading_level = parse_heading_level(args)?;
    let front_matter = !args.bool_of("no-front-matter").unwrap_or(false)
        && !args.bool_of("front-matter").map(|v| !v).unwrap_or(false);
    let include_subheadings = !args.bool_of("no-subheadings").unwrap_or(false)
        && !args.bool_of("include-subheadings").map(|v| !v).unwrap_or(false)
        && !args.bool_of("subheadings").map(|v| !v).unwrap_or(false);
    let dry_run = args.bool_of("dry-run").unwrap_or(false);

    let plan = plan_outputs(&root, &title, args.get("out"), &formats)?;
    // 产物目录（小写、带 / 前缀）：out/ 永远算；加上历史登记过的工程内自定义产物目录。
    let recorded = load_artifact_dirs(&root);
    let mut artifact_prefixes = vec![format!("{}/", OUT_DIR.to_lowercase())];
    for d in &recorded {
        if !artifact_prefixes.contains(d) {
            artifact_prefixes.push(d.clone());
        }
    }
    // 工程内 --out 目录：源稿区拒绝；干净的新目录/空目录允许并记下来（new_artifact_dir）。
    let new_artifact_dir = check_output_dir(&root, &project, &plan.out_dir, &plan.files, &mut artifact_prefixes)?;
    // 先过输出守卫（不写盘）：目标撞源文档 / .orditex / 已有文件时在编译前就报错。
    guard_outputs(&root, &project, &plan.files, &artifact_prefixes)?;

    let include_pats = parse_patterns(&root, args.flags.get("include"));
    let skip_pats = parse_patterns(&root, args.flags.get("skip"));
    let mut collected = collect_chapters(&project, &artifact_prefixes, include_pats, skip_pats);

    let opts = CompileOptions {
        book_title: title.clone(),
        author: author.clone(),
        heading_level,
        front_matter,
        include_subheadings,
        formats,
        docx: Default::default(),
        // 与既有 `export` 一致：图片按工程根解析（单章 md 里保持原相对路径不重写；多级目录
        // 里的相对图片路径暂以工程根为基准，见 help 的已知限制）。
        images: Some(ImageExport::new(&root)),
    };
    let book = compile_book(&collected.chapters, &opts)?;
    collected.warnings.extend(book.warnings.iter().cloned());
    let warnings = collected.warnings;

    // ---- 写产物（原子写；dry-run 只算字节不落盘）----
    let mut outputs_json: Vec<Value> = Vec::new();
    for (fmt, path) in &plan.files {
        let bytes: &[u8] = match fmt {
            OutputFormat::Markdown => book.markdown.as_bytes(),
            OutputFormat::Docx => book
                .docx
                .as_deref()
                .ok_or_else(|| Fail::general("内部错误：已请求 docx 但没有生成"))?,
            OutputFormat::Html => book
                .html
                .as_deref()
                .ok_or_else(|| Fail::general("内部错误：已请求 html 但没有生成"))?
                .as_bytes(),
        };
        let mut written = false;
        if !dry_run {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    orditex_store::util::ensure_dir(parent)?;
                }
            }
            orditex_store::write_atomic(path, bytes)?;
            written = true;
        }
        outputs_json.push(json!({
            "format": fmt.key(),
            "path": path.display().to_string(),
            "bytes": bytes.len(),
            "written": written,
        }));
    }
    // 工程内自定义产物目录：成功写盘后登记到 .orditex/compile.json（out/ 与工程外目标不登记）。
    if !dry_run {
        if let Some(new_dir) = &new_artifact_dir {
            let mut dirs = recorded.clone();
            if !dirs.contains(new_dir) {
                dirs.push(new_dir.clone());
                dirs.sort();
                dirs.dedup();
                save_artifact_dirs(&root, &dirs)?;
            }
        }
    }

    let stats = serde_json::to_value(&book.stats).map_err(|e| Fail::general(e.to_string()))?;
    let data = json!({
        "root": root.display().to_string(),
        "book_title": title,
        "author": author,
        "heading_level": heading_level,
        "front_matter": front_matter,
        "subheadings": include_subheadings,
        "formats": format_names(&formats),
        "prefix": plan.prefix,
        "out_dir": plan.out_dir.display().to_string(),
        "dry_run": dry_run,
        "outputs": outputs_json,
        "stats": stats,
        "skipped": collected.skipped,
        "warnings": warnings,
    });
    let human = human_summary(&root, &title, &author, &opts, &book, &outputs_json, &collected.skipped, &warnings, dry_run);
    Ok(Outcome::new(data).human(human))
}

/// 定位工程根：`--dir` 或当前目录往上找 `.orditex/project.json`；必须真有工程。
fn project_root(args: &Args) -> Res<PathBuf> {
    let root = match args.get("dir") {
        Some(d) => ctx::find_root(&ctx::absolute(Path::new(d))),
        None => ctx::find_root(&ctx::cwd()),
    };
    if !root.join(".orditex").join("project.json").is_file() {
        return Err(Fail::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json）；先用 `orditex-cli proj.new --dir <目录>` 建工程，或用 --dir 指定",
            root.display()
        )));
    }
    Ok(root)
}

// ---------------------------------------------------------------- 参数

fn parse_formats(args: &Args) -> Res<CompileFormats> {
    let mut raws: Vec<String> = Vec::new();
    for name in ["formats", "format"] {
        if let Some(vals) = args.flags.get(name) {
            for v in vals {
                for piece in v.split([',', ';', ' ', '\t']) {
                    let t = piece.trim();
                    if !t.is_empty() {
                        raws.push(t.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    if raws.is_empty() {
        return Ok(CompileFormats::ALL);
    }
    let mut f = CompileFormats::none();
    for r in &raws {
        match r.as_str() {
            "md" | "markdown" => f.markdown = true,
            "docx" => f.docx = true,
            "html" | "htm" => f.html = true,
            other => {
                return Err(Fail::unsupported(format!(
                    "--formats 不支持 {other:?}；可选 md / docx / html（逗号分隔，可重复）"
                )));
            }
        }
    }
    Ok(f)
}

fn format_names(f: &CompileFormats) -> Vec<&'static str> {
    let mut v = Vec::new();
    if f.markdown {
        v.push("md");
    }
    if f.docx {
        v.push("docx");
    }
    if f.html {
        v.push("html");
    }
    v
}

fn parse_heading_level(args: &Args) -> Res<u8> {
    let Some(raw) = args.get("heading-level") else {
        return Ok(DEFAULT_HEADING_LEVEL);
    };
    let lvl: u8 = raw
        .trim()
        .parse()
        .map_err(|_| Fail::general(format!("--heading-level 需要 1..=3 的整数，收到 {raw:?}")))?;
    if !(orditex_convert::MIN_HEADING_LEVEL..=orditex_convert::MAX_HEADING_LEVEL).contains(&lvl) {
        return Err(Fail::general(format!(
            "--heading-level 只能是 1 / 2 / 3（章标题级别），收到 {lvl}"
        )));
    }
    Ok(lvl)
}

// ---------------------------------------------------------------- 输出计划 / 安全守卫

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Markdown,
    Docx,
    Html,
}

impl OutputFormat {
    fn key(self) -> &'static str {
        match self {
            OutputFormat::Markdown => "md",
            OutputFormat::Docx => "docx",
            OutputFormat::Html => "html",
        }
    }
}

struct OutputPlan {
    out_dir: PathBuf,
    prefix: String,
    files: Vec<(OutputFormat, PathBuf)>,
}

/// 书名 → 安全的文件名前缀：Windows 非法字符换 `_`，去首尾空白/末尾点，限 80 字符；
/// 空串退回 `成稿`；Windows 保留设备名（CON / NUL / COM1…）前加 `_`。
pub fn sanitize_file_prefix(raw: &str) -> String {
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
        "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let mut s = String::new();
    for c in raw.trim().chars() {
        if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            s.push('_');
        } else {
            s.push(c);
        }
    }
    let taken: String = s.chars().take(80).collect();
    let s = taken.trim().trim_end_matches('.').trim().to_string();
    if s.is_empty() {
        return "成稿".to_string();
    }
    let stem = s.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        format!("_{s}")
    } else {
        s
    }
}

/// `--out` 语义：
/// - 以 `/` 或 `\` 结尾、已是目录、或不带 `.md/.docx/.html` 这类已知扩展名 → 当输出目录，
///   文件名用书名（清洗后）作前缀；
/// - 带已知扩展名（如 `D:\交付\终稿.docx`）→ 当文件前缀：去掉该扩展名，按请求的格式换扩展名。
fn plan_outputs(root: &Path, title: &str, out_raw: Option<&str>, formats: &CompileFormats) -> Res<OutputPlan> {
    let default_prefix = sanitize_file_prefix(title);
    let raw = out_raw.map(str::trim).filter(|s| !s.is_empty());
    let (out_dir, prefix) = match raw {
        None => (root.join(OUT_DIR), default_prefix),
        Some(v) => {
            let abs = ctx::absolute(Path::new(v));
            let ends_sep = v.ends_with('/') || v.ends_with('\\');
            let ext = abs.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase());
            let known_ext = matches!(
                ext.as_deref(),
                Some("md") | Some("markdown") | Some("docx") | Some("html") | Some("htm")
            );
            if ends_sep || abs.is_dir() || !known_ext {
                (abs, default_prefix)
            } else {
                let parent = abs.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| root.to_path_buf());
                let stem = abs.file_stem().map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default();
                let stem = if stem.is_empty() { default_prefix } else { sanitize_file_prefix(&stem) };
                (parent, stem)
            }
        }
    };
    let mut files = Vec::new();
    if formats.markdown {
        files.push((OutputFormat::Markdown, out_dir.join(format!("{prefix}.md"))));
    }
    if formats.docx {
        files.push((OutputFormat::Docx, out_dir.join(format!("{prefix}.docx"))));
    }
    if formats.html {
        files.push((OutputFormat::Html, out_dir.join(format!("{prefix}.html"))));
    }
    Ok(OutputPlan { out_dir, prefix, files })
}

fn collect_node_keys(nodes: &[ManifestNode], out: &mut Vec<String>) {
    for n in nodes {
        out.push(path_key(&n.path));
        collect_node_keys(&n.children, out);
    }
}

/// 工程内自定义产物目录登记文件（相对 `.orditex/`）。只在 `--out` 指到工程内、`out/` 之外的
/// 干净目录并成功写盘后才创建/更新；默认 `out/` 与工程外目标不写这个文件。
pub const REGISTRY_FILE: &str = "compile.json";
const REGISTRY_VERSION: u32 = 1;

fn registry_path(root: &Path) -> PathBuf {
    root.join(".orditex").join(REGISTRY_FILE)
}

/// 读已登记的产物目录（小写、带尾 `/`）。文件不存在 / 解析失败 / 条目非法一律忽略（不挡编译）。
fn load_artifact_dirs(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(registry_path(root)) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    if let Some(arr) = v.get("artifact_dirs").and_then(|a| a.as_array()) {
        for item in arr {
            let Some(raw) = item.as_str() else { continue };
            let k = path_key(raw);
            if k.is_empty()
                || k == ".orditex"
                || k.starts_with(".orditex/")
                || k.split('/').any(|seg| seg == ".." || seg.is_empty())
                || k == "out"
                || k.starts_with("out/")
            {
                continue;
            }
            let d = format!("{k}/");
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out.sort();
    out
}

fn save_artifact_dirs(root: &Path, dirs: &[String]) -> Res<()> {
    let path = registry_path(root);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            orditex_store::util::ensure_dir(parent)?;
        }
    }
    let v = json!({ "version": REGISTRY_VERSION, "artifact_dirs": dirs });
    let mut text = serde_json::to_string_pretty(&v).map_err(|e| Fail::general(e.to_string()))?;
    text.push('\n');
    orditex_store::write_atomic(&path, text.as_bytes())?;
    Ok(())
}

/// 解析出的产物目录在工程内时：必须是 `out/`、已登记的产物目录、或一个不含任何工程节点的
/// 干净目录（新目录/空目录）——后者返回 `Some("dir/")` 由调用方在写盘成功后登记。
/// 工程根自身、源稿区目录（含任一 manifest 节点）、`.orditex` 一律拒绝（退出码 7）。
fn check_output_dir(
    root: &Path,
    project: &Project,
    out_dir: &Path,
    files: &[(OutputFormat, PathBuf)],
    prefixes: &mut Vec<String>,
) -> Res<Option<String>> {
    let root_abs = ctx::absolute(root);
    let abs = ctx::absolute(out_dir);
    if abs == root_abs {
        return Err(Fail::conflict(format!(
            "拒绝把产物直接写到工程根目录 {}：会与源文档混放；请用默认 out/，或 --out 指到 out/ 下的子目录 / 工程外目录",
            abs.display()
        )));
    }
    let Some(rel) = ctx::rel_of(&root_abs, &abs) else {
        return Ok(None); // 工程外：显式目标，写入规则由 guard_outputs 管
    };
    let key = path_key(&rel);
    if key == ".orditex" || key.starts_with(".orditex/") {
        return Err(Fail::conflict(format!(
            "拒绝写入 {}：路径位于工程的 .orditex 数据区内（manifest / 快照 / 回收站所在），绝不覆盖",
            abs.display()
        )));
    }
    if prefixes.iter().any(|p| key == p.trim_end_matches('/') || key.starts_with(p.as_str())) {
        return Ok(None); // out/ 下或已登记的产物目录：可重复覆盖
    }
    // 目录自身若是已存在的空目录，扫描会给它一个 folder 节点（key == key）——那只是目录本身，
    // 不算源稿；只要它下面没有任何工程节点（源文档 / 子文件夹 / 外部资源）就允许当产物目录。
    let mut node_keys: Vec<String> = Vec::new();
    collect_node_keys(&project.manifest().roots, &mut node_keys);
    let dir_prefix = format!("{key}/");
    if let Some(hit) = node_keys.iter().find(|k| k.starts_with(&dir_prefix)) {
        return Err(Fail::conflict(format!(
            "拒绝覆盖源：工程内自定义输出目录 {} 里已有工程节点（{}）——不能把产物写进源稿区；请把 --out 指到 out/ 或工程外的目录（亦可是不含工程节点的新目录/空目录，首次写盘后会登记为产物目录，可重复覆盖）",
            abs.display(),
            hit
        )));
    }
    // 这个目录还没登记过：首次只允许写新文件，不覆盖其中已有的任何内容。
    for (_, path) in files {
        let abs_f = ctx::absolute(path);
        let Some(frel) = ctx::rel_of(&root_abs, &abs_f) else { continue };
        let fkey = path_key(&frel);
        if fkey.starts_with(&dir_prefix) && abs_f.exists() {
            return Err(Fail::conflict(format!(
                "拒绝覆盖工程内已有文件 {}：工程内产物目录 {} 尚未登记，首次只能写新文件；旧产物请放 out/ 或已登记的产物目录，或用 --out 指到工程外",
                abs_f.display(),
                abs.display()
            )));
        }
    }
    prefixes.push(dir_prefix.clone());
    Ok(Some(dir_prefix))
}

/// 写盘前的输出守卫（纯检查，不碰磁盘内容）：
/// - 任何产物路径里出现 `.orditex` 目录分量（本工程或别的工程）→ 拒绝；
/// - 产物在本工程内：产物目录（`out/` 或已登记/本次登记的工程内产物目录）下允许覆盖旧产物
///   （但不能是已存在的目录）；其余位置等于任一 manifest 节点（源文档 / 外部资源 / 文件夹 /
///   manifest 本身）→ 拒绝；已存在的工程内文件（产物目录之外）→ 拒绝（只允许写新文件）；
/// - 产物在工程外（显式 `--out`）：允许写/覆盖，但不能命中已存在的目录。
fn guard_outputs(
    root: &Path,
    project: &Project,
    files: &[(OutputFormat, PathBuf)],
    artifact_prefixes: &[String],
) -> Res<()> {
    let mut node_keys: Vec<String> = Vec::new();
    collect_node_keys(&project.manifest().roots, &mut node_keys);
    let root_abs = ctx::absolute(root);
    for (_, path) in files {
        let abs = ctx::absolute(path);
        if abs.components().any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(".orditex")) {
            return Err(Fail::conflict(format!(
                "拒绝写入 {}：路径位于 .orditex 数据区内（manifest / 快照 / 回收站所在），绝不覆盖",
                abs.display()
            )));
        }
        match ctx::rel_of(&root_abs, &abs) {
            Some(rel) => {
                let key = path_key(&rel);
                if key == ".orditex" || key.starts_with(".orditex/") {
                    return Err(Fail::conflict(format!(
                        "拒绝写入 {}：路径位于工程的 .orditex 数据区内，绝不覆盖",
                        abs.display()
                    )));
                }
                if artifact_prefixes.iter().any(|p| key.starts_with(p.as_str())) {
                    if abs.is_dir() {
                        return Err(Fail::conflict(format!(
                            "输出路径 {} 是已存在的目录，不能当成文件写",
                            abs.display()
                        )));
                    }
                    continue;
                }
                if let Some(i) = node_keys.iter().position(|k| *k == key) {
                    return Err(Fail::conflict(format!(
                        "拒绝覆盖源：输出路径 {} 与工程里的清单节点（第 {} 个）冲突；请换书名或 --out 目录；源文件与 manifest 未被改动",
                        abs.display(),
                        i + 1
                    )));
                }
                if abs.exists() {
                    return Err(Fail::conflict(format!(
                        "拒绝覆盖工程内已有文件 {}：产物目录（out/ / 已登记的产物目录）之外只允许写新文件；旧产物请放 out/，或用 --out 指到工程外",
                        abs.display()
                    )));
                }
            }
            None => {
                if abs.is_dir() {
                    return Err(Fail::conflict(format!(
                        "输出路径 {} 是已存在的目录，不能当成文件写",
                        abs.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 章节收集（Binder 顺序）

#[derive(Debug, Clone)]
struct Pattern {
    raw: String,
    key: String,
}

struct Matcher {
    include: Vec<(Pattern, bool)>,
    skip: Vec<(Pattern, bool)>,
}

fn path_key(s: &str) -> String {
    let mut t = s.trim().replace('\\', "/");
    while let Some(rest) = t.strip_prefix("./") {
        t = rest.to_string();
    }
    t.trim_matches('/').to_lowercase()
}

fn pattern_key(root: &Path, raw: &str) -> String {
    let mut t = raw.trim().to_string();
    let p = Path::new(&t);
    if p.is_absolute() {
        if let Some(rel) = ctx::rel_of(root, &ctx::absolute(p)) {
            t = rel;
        }
    }
    path_key(&t)
}

fn parse_patterns(root: &Path, vals: Option<&Vec<String>>) -> Vec<Pattern> {
    let mut out: Vec<Pattern> = Vec::new();
    if let Some(vs) = vals {
        for v in vs {
            let key = pattern_key(root, v);
            if key.is_empty() || out.iter().any(|p| p.key == key) {
                continue;
            }
            out.push(Pattern { raw: v.trim().to_string(), key });
        }
    }
    out
}

/// 去掉路径最后一段的扩展名：`第一卷/第一章.md` → `第一卷/第一章`。
fn strip_ext(path: &str) -> Option<&str> {
    let base_start = path.rfind('/').map(|i| i + 1).unwrap_or(0);
    let base = &path[base_start..];
    base.rfind('.').filter(|i| *i > 0).map(|i| &path[..base_start + i])
}

/// 节点是否被这个匹配串命中（全部小写比较）：
/// 工程相对路径精确相等、去扩展名相等、文件名（带/不带扩展名）相等、节点显示标题相等。
/// 文件夹同理；文件夹命中会向下继承给它的所有后代（`--skip 第一卷` 跳过整卷）。
fn node_matches(node: &ManifestNode, key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let path = path_key(&node.path);
    if path == key {
        return true;
    }
    if let Some(stem) = strip_ext(&path) {
        if stem == key {
            return true;
        }
    }
    let base = path.rsplit('/').next().unwrap_or(&path);
    if base == key {
        return true;
    }
    if let Some(stem) = strip_ext(base) {
        if stem == key {
            return true;
        }
    }
    let title = node.title.trim().to_lowercase();
    !title.is_empty() && title == key
}

struct Collected {
    chapters: Vec<CompileChapter>,
    skipped: Vec<Value>,
    warnings: Vec<String>,
}

fn skipped_entry(node: &ManifestNode, reason: &str) -> Value {
    json!({ "path": node.path, "title": node.title, "reason": reason })
}

/// 按 manifest 的 Binder 顺序（先序：文件夹先于其子项、同级按 manifest 数组顺序）收集章节。
/// 顶层文件夹 = 一卷（卷名取该文件夹的显示标题）；更深层的子文件夹只影响顺序、不再单独出卷标题。
#[allow(clippy::too_many_arguments)]
fn walk_nodes(
    nodes: &[ManifestNode],
    volume: Option<&str>,
    top_level: bool,
    inherited_include: bool,
    inherited_skip: bool,
    artifact_prefixes: &[String],
    project: &Project,
    m: &mut Matcher,
    out: &mut Collected,
) {
    for node in nodes {
        let key = path_key(&node.path);
        if key.is_empty() {
            continue;
        }
        // .orditex 数据区（manifest / 归档区 / 快照 / 回收站…）完全不看：归档文档不进成稿，
        // 也不进 skipped（它不是被筛选掉的候选章节）。
        if key == ".orditex" || key.starts_with(".orditex/") {
            continue;
        }
        let in_artifact = artifact_prefixes.iter().any(|p| key.starts_with(p));

        // 先记「这个匹配串命中过任何节点」——归档/产物里的节点也算命中，免得误报未匹配。
        let inc_direct: Vec<bool> = m.include.iter().map(|(p, _)| node_matches(node, &p.key)).collect();
        for (i, hit) in inc_direct.iter().enumerate() {
            if *hit {
                m.include[i].1 = true;
            }
        }
        let skip_direct: Vec<bool> = m.skip.iter().map(|(p, _)| node_matches(node, &p.key)).collect();
        for (i, hit) in skip_direct.iter().enumerate() {
            if *hit {
                m.skip[i].1 = true;
            }
        }
        let inc_any = inherited_include || inc_direct.iter().any(|b| *b);
        let skip_any = inherited_skip || skip_direct.iter().any(|b| *b);

        match node.kind {
            NodeKind::Folder => {
                if in_artifact {
                    continue; // 产物目录里的东西（及其子树）不进成稿
                }
                let own_title = node.title.split_whitespace().collect::<Vec<_>>().join(" ");
                let child_volume: Option<String> = if top_level {
                    let v = if own_title.is_empty() {
                        node.path.rsplit('/').next().unwrap_or("").to_string()
                    } else {
                        own_title
                    };
                    Some(v)
                } else {
                    volume.map(|v| v.to_string())
                };
                walk_nodes(
                    &node.children,
                    child_volume.as_deref(),
                    false,
                    inc_any,
                    skip_any,
                    artifact_prefixes,
                    project,
                    m,
                    out,
                );
            }
            NodeKind::Doc => {
                // 产物目录里的旧产物、归档标记的节点：不是候选章节，静默跳过（不进 skipped）。
                if in_artifact || node.meta.archived {
                    continue;
                }
                // 优先级：--skip > --include（给了 --include 就是白名单；两者都没给 = 全收）。
                if skip_any {
                    out.skipped.push(skipped_entry(node, "skip"));
                    continue;
                }
                if !m.include.is_empty() && !inc_any {
                    out.skipped.push(skipped_entry(node, "not_included"));
                    continue;
                }
                match project.read_doc(&node.path) {
                    Ok(dt) => out.chapters.push(CompileChapter {
                        title: node.title.clone(),
                        markdown: dt.text,
                        volume: volume.map(|v| v.to_string()),
                        path: Some(node.path.clone()),
                    }),
                    Err(e) => {
                        out.warnings.push(format!("读取失败，已跳过：{}（{}）", node.path, e.message));
                        out.skipped.push(skipped_entry(node, "read_failed"));
                    }
                }
            }
            NodeKind::External => {}
        }
    }
}

fn collect_chapters(
    project: &Project,
    artifact_prefixes: &[String],
    include: Vec<Pattern>,
    skip: Vec<Pattern>,
) -> Collected {
    let mut m = Matcher {
        include: include.into_iter().map(|p| (p, false)).collect(),
        skip: skip.into_iter().map(|p| (p, false)).collect(),
    };
    let mut out = Collected { chapters: Vec::new(), skipped: Vec::new(), warnings: Vec::new() };
    walk_nodes(
        &project.manifest().roots,
        None,
        true,
        false,
        false,
        artifact_prefixes,
        project,
        &mut m,
        &mut out,
    );
    for (p, hit) in &m.include {
        if !hit {
            out.warnings.push(format!("--include 没有匹配到任何章节或文件夹：{}", p.raw));
        }
    }
    for (p, hit) in &m.skip {
        if !hit {
            out.warnings.push(format!("--skip 没有匹配到任何章节或文件夹：{}", p.raw));
        }
    }
    out
}

// ---------------------------------------------------------------- 人读输出

fn skip_reason_label(reason: &str) -> &'static str {
    match reason {
        "skip" => "--skip",
        "not_included" => "不在 --include 列表",
        "read_failed" => "读取失败",
        _ => "未纳入",
    }
}

#[allow(clippy::too_many_arguments)]
fn human_summary(
    root: &Path,
    title: &str,
    author: &str,
    opts: &CompileOptions,
    book: &orditex_convert::CompiledBook,
    outputs: &[Value],
    skipped: &[Value],
    warnings: &[String],
    dry_run: bool,
) -> String {
    let mut s = String::new();
    if dry_run {
        s.push_str("[dry-run] ");
    }
    let author_part = if author.trim().is_empty() {
        String::new()
    } else {
        format!("  作者：{}", author.trim())
    };
    let shown_title = if title.trim().is_empty() { "未命名" } else { title.trim() };
    s.push_str(&format!(
        "compile  成稿「{}」{}  {} 章 / {} 卷  总字数 {}（字符 {}）  H{}\n",
        shown_title, author_part, book.stats.chapters, book.stats.volumes, book.stats.total_words, book.stats.total_chars, opts.heading_level
    ));
    s.push_str(&format!("  工程：{}\n", root.display()));
    if book.stats.per_chapter.is_empty() {
        s.push_str("  （没有纳入任何章节）\n");
    }
    let mut last_vol: Option<&str> = None;
    for (i, c) in book.stats.per_chapter.iter().enumerate() {
        let vol = c.volume.as_deref();
        if vol != last_vol {
            if let Some(v) = vol {
                s.push_str(&format!("  [卷] {v}\n"));
            }
            last_vol = vol;
        }
        s.push_str(&format!(
            "    {:>2}. {}  {} 字 / {} 字符  {}\n",
            i + 1,
            c.title,
            c.words,
            c.chars,
            c.path.as_deref().unwrap_or("-")
        ));
    }
    if !skipped.is_empty() {
        s.push_str(&format!("  未纳入 {} 章：\n", skipped.len()));
        for e in skipped {
            let path = e["path"].as_str().unwrap_or("-");
            let title = e["title"].as_str().unwrap_or("");
            let reason = e["reason"].as_str().unwrap_or("");
            s.push_str(&format!("    - {}「{}」（{}）\n", path, title, skip_reason_label(reason)));
        }
    }
    s.push_str(&format!(
        "  输出（{} 个文件{}）：\n",
        outputs.len(),
        if dry_run { "，dry-run 未写盘" } else { "" }
    ));
    for o in outputs {
        s.push_str(&format!(
            "    {:<4}  {}  {} 字节{}\n",
            o["format"].as_str().unwrap_or(""),
            o["path"].as_str().unwrap_or(""),
            o["bytes"],
            if dry_run { "  [未写入]" } else { "" }
        ));
    }
    if !warnings.is_empty() {
        s.push_str(&format!("  警告 {} 条：\n", warnings.len()));
        for w in warnings {
            s.push_str(&format!("    - {w}\n"));
        }
    }
    s
}

// ---------------------------------------------------------------- help

pub fn help() -> String {
    [
        "compile  成稿 Compile：按 Binder/manifest 顺序把章节合成一本书（md / docx / html） / Compile manuscript",
        "用法：orditex-cli compile [--dir <工程目录>] [--out <输出目录或文件前缀>] [--formats md,docx,html]",
        "                          [--title <书名>] [--author <作者>] [--heading-level 1|2|3]",
        "                          [--include <路径|标题>]... [--skip <路径|标题>]...",
        "                          [--no-front-matter] [--no-subheadings] [--json] [--dry-run]",
        "",
        "说明：只读工程、不写任何源文档；产物原子写到 <工程>/out/ 或 --out 指定处。",
        "  顺序      manifest 的 Binder 顺序（先序：文件夹先于子项，同级按 manifest 顺序）；",
        "            顶层文件夹 = 一卷（卷名取文件夹标题），更深层文件夹只影响顺序。",
        "            归档区（.orditex/archive，含 meta.archived）、回收站、out/ 里的旧产物不进成稿，也不列入 skipped。",
        "            缺失/读不出的章节：进 warnings 并跳过，不崩。",
        "  前置页    默认输出书名 `# 书名`（恒为 H1；--title 缺省用工程标题）与 `*作者：…*`（--author 缺省空则省略）。",
        "            --no-front-matter（或 --front-matter false）关掉整页。",
        "  标题级别  --heading-level 决定章标题 `#` 个数：1（默认）/ 2 / 3。",
        "            卷标题比章高一级：章 H1→卷 H1（不降）；章 H2→卷 H1；章 H3→卷 H2。",
        "            章正文里已有的 ATX 标题整体顺移同样级数（H1→H(1+L)…封顶 H6，相对层级保持）；",
        "            围栏代码块（``` / ~~~，含引用块里的围栏）里的 # 一律不动。",
        "            --no-subheadings（或 --include-subheadings false）删掉章内标题行（只影响产物，不改源）。",
        "  筛选      --include / --skip 可多次（每次一个值；标题/路径里有空格或逗号照写）；匹配：工程相对路径精确相等（如 第一卷/第一章.md）、",
        "            去扩展名路径（第一卷/第一章）、文件名/去扩展名文件名（第一章.md / 第一章）、节点显示标题；",
        "            命中文件夹则其下全部章节一起算（--skip 第一卷 跳过整卷）。",
        "            给了 --include 就是白名单；--skip 永远优先；被排除的章不计字数。未匹配任何节点的写法进 warnings。",
        "  字数      words：CJK 逐字 + 连续拉丁字母/数字串按词（与 orditex 既有 count_words 同口径）；",
        "            chars：Unicode 标量数（与 doc.stat 的 chars 同口径）。只统计纳入成稿的各章正文，",
        "            不含自动生成的书名/作者/卷名/章标题行；全书 = 各章之和。",
        "  产物      --formats 默认 md,docx,html（可写 --format，可重复）。文件名前缀 = 清洗后的书名",
        "            （非法字符换 _，空则 成稿）：<out>/<书名>.md / .docx / .html。",
        "            --out <目录>（以分隔符结尾、已存在、或不带已知扩展名）→ 目录 + 书名前缀；",
        "            --out <文件前缀>.md|.docx|.html → 去掉该扩展名当目录+前缀（如 --out D:\\交付\\终稿.docx）。",
        "            --out 相对路径相对当前目录（不是 --dir）。",
        "  docx/html 合成后的整本 md 走既有导出管线：docx 用 DocxOptions::default()（reference None，正文图片真内嵌）；",
        "            html 自包含（独占行图片 base64 data URI）。图片以工程根为基准目录解析（与 export 一致），",
        "            宽度覆盖未读 .orditex/images.json（上限默认 640）；docx 缺图等降级进 warnings。",
        "            已知限制：相对图片路径统一按工程根解析，不按各章所在目录重定位，也不重写 md 里的路径；",
        "            子目录章节若写的是相对自身目录的图片路径会解析不到（进 warnings / html 降级占位）。",
        "  安全      out/ 里同名旧产物可覆盖；绝不写进 .orditex/，绝不覆盖工程源文档或 manifest：",
        "            输出路径撞上清单节点 / 产物目录之外的工程内已有文件 → 拒绝（退出码 7），一个文件都不写。",
        "            --out 指到工程外：显式目标，允许写/覆盖已有文件（已存在目录除外），不登记。",
        "            --out 指到工程内 out/ 之外的目录：里面已有任何工程节点（源稿区）或就是工程根 → 拒绝；",
        "            干净的新目录/空目录 → 允许写，成功后登记进 .orditex/compile.json（本命令唯一会写的状态文件，",
        "            仅在自定义工程内产物目录时创建）：之后该目录可重复覆盖，且其中的旧产物永不进成稿。",
        "  --dry-run 照常合成并报告字数/字节/计划路径，但不写任何文件（JSON 里 written=false）。",
        "  --json    统一信封 {ok,code,data,audit}；data 含 root/book_title/author/heading_level/formats/",
        "            prefix/out_dir/outputs[{format,path,bytes,written}]/stats{chapters,volumes,total_words,",
        "            total_chars,per_chapter[{title,volume,path,words,chars}]}/skipped[{path,title,reason}]/warnings。",
        "",
        "示例：",
        "  orditex-cli compile --dir .                       # 产物：./out/<书名>.md / .docx / .html",
        "  orditex-cli compile --formats md --skip 第一卷/番外.md --skip 序章",
        "  orditex-cli compile --title \"海风\" --author \"张三\" --heading-level 2 --formats md,html",
        "  orditex-cli compile --include 第一卷 --include 第二卷 --out D:\\交付\\海风.docx --json",
        "  orditex-cli compile --dir . --dry-run --json",
        "",
        "通用旗标：--json 机器可读 / --dry-run 只报告不写盘",
        "",
    ]
    .join("\n")
}
