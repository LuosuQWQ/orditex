//! F-28 备份工程 zip / 导入工程 zip。
//!
//! ## 备份（[`backup_zip`]）
//! - 包内路径 = 相对工程根的 `/` 分隔路径（`.orditex/project.json`、`第一卷/序.md` …），解压即工程；
//! - 默认输出到工程目录**之外**的兄弟位置：`<父目录>/<工程目录名>-backup-<UTC时间>.zip`，
//!   重名自动加 `-2` / `-3`，默认绝不覆盖既有备份（`--out` 指定 + `force` 时才允许覆盖）；
//! - 先写同目录 `.part` 临时文件 → 关闭 → 重新打开逐条解压校验 CRC/清单 → 再改名到位；
//!   任何一步失败都删掉临时文件，目标位置不会出现半个 zip；
//! - 始终包含：`project.json` 清单 + 工程内所有普通用户文件（md/txt 稿件、图片等附件、`.gitignore`）；
//! - 可选 `include_orditex`：额外包含 `.orditex` 里**已提交的数据**：`history/`（统一版本库与内容块）、`snapshots/`（旧快照兼容）、`archive/`、`trash/`、
//!   `chunks/`（大文件分片，属于稿件状态）以及 `stats.json` / `mentions.json` / `compile.json` /
//!   `archive-origins.json` / `README.md`；
//! - 始终排除：`.orditex/locks/`、`.orditex/wal/`（含 `.applied` 水印，属于活会话的未落盘状态）、
//!   `.orditex/index/`（可重建的全文索引缓存，可能几百 MB）、`.orditex/audit/`、`.git/`、`node_modules/`、
//!   `target/`、其它点开头目录、顶层 `out/` 与 `compile.json` 登记的成稿产物目录（可重新 Compile 生成）、
//!   原子写临时文件（`.<name>.<pid>.<n>.tmp`）、`*.tmp` / `*.lock` / `*.part`、`~$*`、`.DS_Store`、
//!   `Thumbs.db`、`desktop.ini`；符号链接一律不跟随、不打包（记入 `skipped`），防止把工程外内容或环带进来。
//!
//! ## 导入（[`import_project`]）
//! - 目标目录必须不存在或为空；不覆盖任何既有数据；
//! - 第一遍只读校验全部条目，第二遍才解压：拒绝符号链接、加密条目、绝对路径、`..`、`.`、空段、
//!   反斜杠、盘符/ADS 冒号、Windows 保留设备名、尾随点/空格、重复（含大小写冲突）路径、
//!   文件/目录同名冲突、条目数/单条大小/总大小/压缩比超限的异常炸弹；
//! - 易变条目即使出现在包里也不解压（计入 `ignored_volatile`）：`.orditex/locks|wal|index|audit/**`、
//!   `.git/**`、`node_modules/**`、`target/**` 以及临时/锁文件名；
//! - 解压后校验 `.orditex/project.json` 存在、可解析、版本受支持、所有节点路径安全，并用
//!   `Project::open` 实际打开一次；任何失败都会回滚（删除本次解出的全部内容），绝不留下半成品。
//!
//! 不引入新依赖：复用工作区已有的纯 Rust `zip`（仅 DEFLATE 后端）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use orditex_core::layout::{ManifestNode, ProjectManifest, LAYOUT_VERSION};
use orditex_core::{OrditexError, Result};
use serde::Serialize;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::clock;
use crate::project::{self, Project};
use crate::util::{ensure_dir, io_error, join_rel, normalize_rel};

/// 导入时最多接受的条目数（目录 + 文件）。
pub const MAX_IMPORT_ENTRIES: usize = 50_000;
/// 导入时所有条目解压后总字节数上限（4 GiB）。
pub const MAX_IMPORT_TOTAL_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// 导入时单个条目解压后的字节数上限（1 GiB）。
pub const MAX_IMPORT_ENTRY_BYTES: u64 = 1024 * 1024 * 1024;
/// 大条目的最大压缩比（解压后 / 压缩后）；超过视为异常炸弹。
pub const MAX_IMPORT_RATIO: u64 = 200;
/// 压缩比只在条目解压后不小于此值时检查，避免把很小的文本误判成炸弹。
const RATIO_MIN_BYTES: u64 = 256 * 1024;

/// 可选进备份的 `.orditex` 顶层目录（白名单；`locks` / `wal` / `index` / `audit` 永不进入）。
const ORDITEX_BACKUP_DIRS: &[&str] = &["history", "snapshots", "archive", "trash", "chunks"];
/// 可选进备份的 `.orditex` 顶层文件（白名单）。
const ORDITEX_BACKUP_FILES: &[&str] = &[
    "project.json",
    "stats.json",
    "mentions.json",
    "compile.json",
    "archive-origins.json",
    "README.md",
];

// ================================================================ 备份

#[derive(Debug, Clone, Default)]
pub struct BackupOptions {
    /// 指定输出 zip 路径（缺省 = 工程目录旁的 `<工程名>-backup-<UTC时间>.zip`）。
    /// 不允许落在工程目录内部；相对路径相对当前工作目录。
    pub out: Option<PathBuf>,
    /// 额外打包 `.orditex` 中的快照 / 归档 / 回收站 / 大文件分片 / 元数据（默认不含）。
    pub include_orditex: bool,
    /// 允许覆盖 `out` 已存在的文件（默认拒绝覆盖既有备份）。
    pub force: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupReport {
    pub root: PathBuf,
    pub zip_path: PathBuf,
    pub title: String,
    /// 包内全部条目（相对路径、`/` 分隔、已排序）。
    pub entries: Vec<String>,
    /// 文件条目数（= entries.len()，保留字段便于 GUI 直接显示）。
    pub files: usize,
    pub bytes_uncompressed: u64,
    pub bytes_zip: u64,
    pub includes_orditex: bool,
    /// 写出后重新打开逐条解压校验通过。
    pub verified: bool,
    /// 被排除的易变文件 / 符号链接等的说明（不阻断备份）。
    pub skipped: Vec<String>,
    pub warnings: Vec<String>,
    pub created_at: String,
    pub summary: String,
}

struct SrcEntry {
    name: String,
    abs: PathBuf,
    size: u64,
}

fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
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

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        lexical(p)
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        lexical(&cwd.join(p))
    }
}

fn rel_under(base: &Path, abs: &Path) -> String {
    let rel = abs.strip_prefix(base).unwrap_or(abs);
    normalize_rel(&rel.to_string_lossy())
}

fn under_any(dir: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|d| dir == d.as_str() || dir.strip_prefix(d.as_str()).map_or(false, |r| r.starts_with('/')))
}

/// 不该进备份 / 不该当作工程数据的文件名。
fn volatile_file_name(name: &str) -> bool {
    if name.starts_with("~$") {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".tmp") || lower.ends_with(".lock") || lower.ends_with(".part") {
        return true;
    }
    matches!(lower.as_str(), ".ds_store" | "thumbs.db" | "desktop.ini")
}

fn default_out_path(root: &Path) -> PathBuf {
    let parent = root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::env::temp_dir());
    let name = root.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "orditex-project".to_string());
    let stamp = clock::snapshot_id(clock::now());
    let base = format!("{name}-backup-{stamp}");
    let first = parent.join(format!("{base}.zip"));
    if !first.exists() {
        return first;
    }
    for n in 2..100_000u32 {
        let candidate = parent.join(format!("{base}-{n}.zip"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{base}-{}.zip", std::process::id()))
}

fn collect_backup_entries(root: &Path, include_orditex: bool) -> Result<(Vec<SrcEntry>, Vec<String>, Vec<String>)> {
    let mut entries: Vec<SrcEntry> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let artifact_dirs = project::load_artifact_dirs(root);

    // 1) .orditex 部分（白名单）
    let orditex_abs = root.join(project::ORDITEX_DIR);
    if include_orditex {
        let walker = WalkDir::new(&orditex_abs).follow_links(false).sort_by_file_name().into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_dir() {
                if e.depth() == 1 {
                    return ORDITEX_BACKUP_DIRS.contains(&name.as_str());
                }
                return !name.starts_with('.');
            }
            true
        });
        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    warnings.push(format!("遍历 .orditex 时有条目读不了，已跳过：{e}"));
                    continue;
                }
            };
            if entry.depth() == 0 {
                continue;
            }
            let ft = entry.file_type();
            let name = entry.file_name().to_string_lossy().to_string();
            let rel = rel_under(&orditex_abs, entry.path());
            if ft.is_dir() {
                continue;
            }
            if ft.is_symlink() {
                skipped.push(format!("符号链接（不打包）: .orditex/{rel}"));
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            if entry.depth() == 1 {
                if !ORDITEX_BACKUP_FILES.contains(&name.as_str()) {
                    continue;
                }
            } else if name.starts_with('.') || volatile_file_name(&name) {
                skipped.push(format!("易变/临时文件（不打包）: .orditex/{rel}"));
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            entries.push(SrcEntry { name: format!(".orditex/{rel}"), abs: entry.path().to_path_buf(), size });
        }
    } else {
        let mf = project::manifest_path(root);
        if mf.is_file() {
            let size = std::fs::metadata(&mf).map(|m| m.len()).unwrap_or(0);
            entries.push(SrcEntry { name: ".orditex/project.json".to_string(), abs: mf, size });
        }
    }

    // 2) 工程其余文件
    let walker = WalkDir::new(root).follow_links(false).sort_by_file_name().into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if e.file_type().is_dir() {
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                return false;
            }
            let rel_lower = rel_under(root, e.path()).to_lowercase();
            if rel_lower == project::OUT_DIR || under_any(&rel_lower, &artifact_dirs) {
                return false;
            }
        }
        true
    });
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warnings.push(format!("遍历工程时有条目读不了，已跳过：{e}"));
                continue;
            }
        };
        if entry.depth() == 0 {
            continue;
        }
        let ft = entry.file_type();
        let name = entry.file_name().to_string_lossy().to_string();
        let rel = rel_under(root, entry.path());
        if ft.is_dir() {
            continue;
        }
        if ft.is_symlink() {
            skipped.push(format!("符号链接（不打包）: {rel}"));
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        if name.starts_with('.') && name != project::GITIGNORE_FILE {
            continue;
        }
        if volatile_file_name(&name) {
            skipped.push(format!("易变/临时文件（不打包）: {rel}"));
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        entries.push(SrcEntry { name: rel, abs: entry.path().to_path_buf(), size });
    }

    entries.sort_by(|a, b| a.name.cmp(&b.name));
    // 大小写不敏感重名（Windows/macOS 解压会撞）直接拒绝，避免产出无法还原的包
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for e in &entries {
        let key = e.name.to_lowercase();
        if !seen.insert(key) {
            return Err(OrditexError::conflict(format!("备份条目路径冲突（仅大小写不同）：{}", e.name)));
        }
    }
    skipped.sort();
    warnings.sort();
    Ok((entries, skipped, warnings))
}

/// 打包工程为 zip。成功返回时 `zip_path` 已通过重新打开逐条解压校验。
pub fn backup_zip(root: impl AsRef<Path>, opts: &BackupOptions) -> Result<BackupReport> {
    let raw = root.as_ref();
    if !raw.is_dir() {
        return Err(OrditexError::not_found(format!("工程目录不存在: {}", raw.display())));
    }
    let root_abs = absolute(raw);
    let manifest_file = project::manifest_path(&root_abs);
    if !manifest_file.is_file() {
        return Err(OrditexError::not_found(format!(
            "{} 不是 orditex 工程（缺 .orditex/project.json），无法备份",
            root_abs.display()
        )));
    }
    let now = clock::now();

    let out = match &opts.out {
        Some(p) => absolute(p),
        None => default_out_path(&root_abs),
    };
    if out.starts_with(&root_abs) {
        return Err(OrditexError::general(format!(
            "备份 zip 不能写进工程目录内部（{} 在 {} 里）：请输出到工程目录之外，例如默认位置或 --out <其它目录>/备份.zip",
            out.display(),
            root_abs.display()
        )));
    }
    if out.is_dir() {
        return Err(OrditexError::conflict(format!("备份目标是目录，请给出 .zip 文件路径：{}", out.display())));
    }
    if out.exists() && !opts.force {
        return Err(OrditexError::conflict(format!(
            "备份目标已存在，默认不覆盖既有备份：{}（换一个 --out，或明确加 --force 覆盖）",
            out.display()
        )));
    }

    let (entries, skipped, mut warnings) = collect_backup_entries(&root_abs, opts.include_orditex)?;
    let title = match std::fs::read(&manifest_file)
        .ok()
        .and_then(|b| serde_json::from_slice::<ProjectManifest>(&b).ok())
    {
        Some(m) => m.title,
        None => {
            warnings.push("project.json 解析失败：已原样打包清单，但该备份导入时会被校验拒绝，请先修复原工程".to_string());
            root_abs.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "未命名工程".to_string())
        }
    };
    warnings.sort();

    let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    ensure_dir(&parent)?;
    // 同目录 .part 临时文件（create_new 防撞）
    let out_name = out.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "backup.zip".to_string());
    let mut tmp: Option<PathBuf> = None;
    for n in 0..10_000u32 {
        let cand = parent.join(format!(".{out_name}.{}.{}.part", std::process::id(), n));
        match OpenOptions::new().write(true).create_new(true).open(&cand) {
            Ok(f) => {
                drop(f);
                tmp = Some(cand);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(&cand, e)),
        }
    }
    let tmp = tmp.ok_or_else(|| OrditexError::general(format!("无法在 {} 创建临时备份文件", parent.display())))?;

    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    let write_res = write_archive(&tmp, &entries);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let bytes_uncompressed: u64 = entries.iter().map(|e| e.size).sum();
    if let Err(e) = verify_archive(&tmp, &names) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = place_archive(&tmp, &out, opts.force) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let bytes_zip = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let summary = format!(
        "已备份工程「{title}」：{} 个文件，原始 {} 字节 → 压缩包 {} 字节；校验通过；{}",
        entries.len(),
        bytes_uncompressed,
        bytes_zip,
        if opts.include_orditex { "含 .orditex（快照/归档/回收站等）" } else { "不含 .orditex（归档/回收站/快照不在包内，如需完整备份加 --include-orditex）" }
    );
    Ok(BackupReport {
        root: root_abs.clone(),
        zip_path: out,
        title,
        files: entries.len(),
        entries: names,
        bytes_uncompressed,
        bytes_zip,
        includes_orditex: opts.include_orditex,
        verified: true,
        skipped,
        warnings,
        created_at: clock::rfc3339(now),
        summary,
    })
}

fn write_archive(tmp: &Path, entries: &[SrcEntry]) -> Result<()> {
    let file = OpenOptions::new().write(true).open(tmp).map_err(|e| io_error(tmp, e))?;
    let mut zw = ZipWriter::new(BufWriter::new(file));
    for e in entries {
        let mut src = File::open(&e.abs).map_err(|err| {
            OrditexError::general(format!("读取源文件失败，备份已中止（未生成 zip）：{}：{err}", e.abs.display()))
        })?;
        let large = e.size >= 0xFFFF_FFFF;
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(large);
        zw.start_file(e.name.as_str(), options)
            .map_err(|err| OrditexError::general(format!("写 zip 条目 {} 失败：{err}", e.name)))?;
        std::io::copy(&mut src, &mut zw)
            .map_err(|err| OrditexError::general(format!("读源 / 写 zip 条目 {} 失败：{err}", e.name)))?;
    }
    let mut w = zw.finish().map_err(|err| OrditexError::general(format!("完成 zip 失败：{err}")))?;
    w.flush().map_err(|err| OrditexError::general(format!("刷新 zip 失败：{err}")))?;
    let file = w.into_inner().map_err(|err| OrditexError::general(format!("刷新 zip 失败：{err}")))?;
    file.sync_all().map_err(|err| OrditexError::general(format!("落盘 zip 失败：{err}")))?;
    Ok(())
}

/// 重新打开 zip：条目数、条目名集合、逐条解压到 EOF（校验 DEFLATE 流与 CRC）。
fn verify_archive(path: &Path, expected_names: &[String]) -> Result<()> {
    let file = File::open(path).map_err(|e| io_error(path, e))?;
    let mut za = ZipArchive::new(file)
        .map_err(|e| OrditexError::general(format!("备份校验失败：zip 无法重新打开：{e}")))?;
    if za.len() != expected_names.len() {
        return Err(OrditexError::general(format!(
            "备份校验失败：zip 里有 {} 个条目，应为 {} 个",
            za.len(),
            expected_names.len()
        )));
    }
    let mut names: Vec<String> = Vec::with_capacity(za.len());
    for i in 0..za.len() {
        let mut f = za
            .by_index(i)
            .map_err(|e| OrditexError::general(format!("备份校验失败：读第 {i} 个条目失败：{e}")))?;
        let name = f
            .name()
            .map_err(|e| OrditexError::general(format!("备份校验失败：第 {i} 个条目名不合法：{e}")))?
            .to_string();
        let mut sink = std::io::sink();
        std::io::copy(&mut f, &mut sink)
            .map_err(|e| OrditexError::general(format!("备份校验失败：条目「{name}」解压/CRC 校验出错：{e}")))?;
        names.push(name);
    }
    names.sort();
    let mut want: Vec<String> = expected_names.to_vec();
    want.sort();
    if names != want {
        return Err(OrditexError::general("备份校验失败：zip 条目清单与预期不一致".to_string()));
    }
    Ok(())
}

/// 把校验过的临时包改名到位。默认不覆盖；`force` 时才替换已有文件。
fn place_archive(tmp: &Path, out: &Path, force: bool) -> Result<()> {
    if out.is_dir() {
        return Err(OrditexError::conflict(format!("备份目标是目录：{}", out.display())));
    }
    if out.exists() && !force {
        return Err(OrditexError::conflict(format!(
            "备份目标已存在，默认不覆盖既有备份：{}（换一个 --out，或明确加 --force 覆盖）",
            out.display()
        )));
    }
    match std::fs::rename(tmp, out) {
        Ok(()) => Ok(()),
        Err(first) => {
            // 某些文件系统上 rename 不能替换既有文件：force 时改用原子替换（临时已 fsync），
            // 先把新包原子换上再删临时文件；失败旧备份仍在，绝不再「先删旧、rename 失败两版都失」。
            if out.exists() && force && out.is_file() {
                let bytes = std::fs::read(tmp)
                    .map_err(|e| OrditexError::general(format!("备份写到位失败（读取校验过的临时包 {}）：{e}；旧备份未动", tmp.display())))?;
                crate::atomic::write_atomic(out, &bytes)?;
                let _ = std::fs::remove_file(tmp);
                Ok(())
            } else {
                Err(OrditexError::general(format!("备份写到位失败（{}）：{first}", out.display())))
            }
        }
    }
}

// ================================================================ 导入

#[derive(Debug, Clone)]
pub struct ImportOptions {
    pub max_entries: usize,
    pub max_total_bytes: u64,
    pub max_entry_bytes: u64,
    pub max_ratio: u64,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            max_entries: MAX_IMPORT_ENTRIES,
            max_total_bytes: MAX_IMPORT_TOTAL_BYTES,
            max_entry_bytes: MAX_IMPORT_ENTRY_BYTES,
            max_ratio: MAX_IMPORT_RATIO,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub zip_path: PathBuf,
    pub dest: PathBuf,
    pub title: String,
    pub manifest_version: u32,
    /// 实际解压出的文件数（不含目录）。
    pub files: usize,
    /// 实际解压出的字节数。
    pub bytes: u64,
    pub docs: usize,
    /// 包里是否带了 `.orditex` 里除 project.json 之外的数据（快照/归档/回收站等）。
    pub included_orditex: bool,
    /// 被有意忽略、未解压的易变条目（锁 / WAL / 索引 / 审计 / 临时文件等）。
    pub ignored_volatile: Vec<String>,
    pub warnings: Vec<String>,
    pub summary: String,
}

struct PlanEntry {
    index: usize,
    rel: String,
    is_dir: bool,
    skip_volatile: bool,
    size: u64,
}

fn reserved_device(comp: &str) -> bool {
    let stem = comp.split('.').next().unwrap_or(comp).trim_end_matches(' ');
    let up = stem.to_ascii_uppercase();
    matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((up.starts_with("COM") || up.starts_with("LPT"))
            && up.len() == 4
            && up.as_bytes()[3].is_ascii_digit()
            && up.as_bytes()[3] != b'0')
}

/// 严格校验并规范化 zip 条目名。返回 `(规范相对路径, 是否目录条目)`。
fn validate_entry_name(raw: &str) -> std::result::Result<(String, bool), String> {
    if raw.is_empty() {
        return Err("条目名为空".to_string());
    }
    if raw.len() > 4096 {
        return Err(format!("条目名过长（{} 字节）", raw.len()));
    }
    if raw.contains('\0') || raw.contains('\\') {
        return Err(format!("条目名包含反斜杠或 NUL：{raw:?}"));
    }
    if raw.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}') {
        return Err(format!("条目名包含控制字符：{raw:?}"));
    }
    if raw.starts_with('/') {
        return Err(format!("条目名是绝对路径：{raw:?}"));
    }
    if raw.contains(':') {
        return Err(format!("条目名包含盘符或 NTFS 冒号：{raw:?}"));
    }
    let (body, is_dir) = match raw.strip_suffix('/') {
        Some(b) => (b, true),
        None => (raw, false),
    };
    if body.is_empty() || body.ends_with('/') {
        return Err(format!("条目名含空路径段：{raw:?}"));
    }
    let mut comps: Vec<&str> = Vec::new();
    for comp in body.split('/') {
        if comp.is_empty() {
            return Err(format!("条目名含空路径段：{raw:?}"));
        }
        if comp == "." || comp == ".." {
            return Err(format!("条目名含 . 或 .. 路径段（路径穿越）：{raw:?}"));
        }
        if comp.ends_with('.') || comp.ends_with(' ') {
            return Err(format!("条目名路径段以点/空格结尾（Windows 会截断，可能造成冲突或越界）：{raw:?}"));
        }
        if comp.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*')) {
            return Err(format!("条目名含 Windows 非法字符：{raw:?}"));
        }
        if reserved_device(comp) {
            return Err(format!("条目名含 Windows 保留设备名：{raw:?}"));
        }
        comps.push(comp);
    }
    Ok((comps.join("/"), is_dir))
}

/// 导入时永远不解压的易变/危险路径。
fn import_volatile(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower == ".git" || lower.starts_with(".git/") || lower == "node_modules" || lower.starts_with("node_modules/") || lower == "target" || lower.starts_with("target/") {
        return true;
    }
    for dir in ["locks", "wal", "index", "audit"] {
        let p = format!(".orditex/{dir}");
        if lower == p || lower.starts_with(&format!("{p}/")) {
            return true;
        }
    }
    let name = rel.rsplit('/').next().unwrap_or(rel);
    volatile_file_name(name)
}

/// 导入工程 zip 到 `dest`（必须不存在或为空目录）。失败时回滚本次解出的全部内容，不覆盖既有数据。
pub fn import_project(zip_path: impl AsRef<Path>, dest: impl AsRef<Path>, opts: &ImportOptions) -> Result<ImportReport> {
    let zip_path = absolute(zip_path.as_ref());
    let dest = absolute(dest.as_ref());
    if !zip_path.is_file() {
        return Err(OrditexError::not_found(format!("备份 zip 不存在: {}", zip_path.display())));
    }
    // 目标目录前置检查：存在必须是空目录；不存在则稍后新建
    let dest_existed = dest.exists();
    if dest_existed {
        if !dest.is_dir() {
            return Err(OrditexError::conflict(format!("导入目标不是目录，拒绝导入：{}", dest.display())));
        }
        let empty = std::fs::read_dir(&dest)
            .map_err(|e| io_error(&dest, e))?
            .next()
            .is_none();
        if !empty {
            return Err(OrditexError::conflict(format!(
                "导入目标目录非空，拒绝导入（不覆盖既有数据）：{}；请换一个空目录或不存在的新目录",
                dest.display()
            )));
        }
    }

    let file = File::open(&zip_path).map_err(|e| io_error(&zip_path, e))?;
    let mut za = ZipArchive::new(file)
        .map_err(|e| OrditexError::unsupported(format!("不是有效的 zip 包：{}（{e}）", zip_path.display())))?;
    // zip 库解析时会按名字去重：先单独识别中央目录里的重名条目（重复路径攻击 / 覆盖）
    if za.has_duplicate_names() {
        return Err(OrditexError::conflict("拒绝导入：压缩包内有重复路径（中央目录含重名条目）"));
    }
    let total_entries = za.len();
    if total_entries == 0 {
        return Err(OrditexError::unsupported("压缩包是空的，没有可导入的内容".to_string()));
    }
    if total_entries > opts.max_entries {
        return Err(OrditexError::unsupported(format!(
            "压缩包条目过多（{total_entries} > 上限 {}），拒绝导入（异常炸弹？）",
            opts.max_entries
        )));
    }

    // ---------- 第一遍：只读校验全部条目，建立解压计划
    let mut plan: Vec<PlanEntry> = Vec::with_capacity(total_entries);
    let mut seen_files: BTreeMap<String, String> = BTreeMap::new(); // lower -> 原始 rel
    let mut seen_dirs: BTreeSet<String> = BTreeSet::new(); // 所有目录（含文件路径的隐式父目录），小写
    let mut declared_total: u64 = 0;
    for i in 0..total_entries {
        let f = za
            .by_index(i)
            .map_err(|e| OrditexError::unsupported(format!("读取 zip 第 {i} 个条目失败：{e}")))?;
        let raw_name = f
            .name()
            .map_err(|e| OrditexError::unsupported(format!("zip 第 {i} 个条目名不是合法 UTF-8：{e}")))?
            .to_string();
        let (rel, is_dir) = validate_entry_name(&raw_name)
            .map_err(|why| OrditexError::conflict(format!("拒绝导入：压缩包条目路径不安全：{why}")))?;
        if f.enclosed_name().is_none() {
            return Err(OrditexError::conflict(format!("拒绝导入：条目路径越出解压目录：{raw_name:?}")));
        }
        if f.is_symlink() || f.unix_mode().map(|m| (m & 0o170000) == 0o120000).unwrap_or(false) {
            return Err(OrditexError::conflict(format!("拒绝导入：压缩包含符号链接条目「{rel}」")));
        }
        if f.encrypted() {
            return Err(OrditexError::unsupported(format!("拒绝导入：压缩包条目「{rel}」已加密，本工具不支持解密")));
        }
        let mode_kind = f.unix_mode().map(|m| m & 0o170000).unwrap_or(0);
        if !is_dir && mode_kind != 0 && mode_kind != 0o100000 && mode_kind != 0o170000 {
            // 非普通文件（FIFO / 设备 / socket 等）
            return Err(OrditexError::conflict(format!("拒绝导入：条目「{rel}」不是普通文件或目录（unix mode {:o}）", f.unix_mode().unwrap_or(0))));
        }
        let size = f.size();
        let compressed = f.compressed_size();
        let key = rel.to_lowercase();
        if is_dir {
            if seen_files.contains_key(&key) {
                return Err(OrditexError::conflict(format!("拒绝导入：压缩包内路径冲突（既是文件又是目录）：{rel}")));
            }
            seen_dirs.insert(key);
            plan.push(PlanEntry { index: i, rel, is_dir: true, skip_volatile: false, size: 0 });
            continue;
        }
        // 大小 / 炸弹上限（所有文件条目都记入，包括随后会被忽略的易变条目）
        if size > opts.max_entry_bytes {
            return Err(OrditexError::unsupported(format!(
                "拒绝导入：条目「{rel}」解压后 {} 字节，超过单条上限 {} 字节（异常炸弹？）",
                size, opts.max_entry_bytes
            )));
        }
        declared_total = declared_total.saturating_add(size);
        if declared_total > opts.max_total_bytes {
            return Err(OrditexError::unsupported(format!(
                "拒绝导入：压缩包解压后总大小超过上限 {} 字节（异常炸弹？）",
                opts.max_total_bytes
            )));
        }
        if size >= RATIO_MIN_BYTES {
            let ratio = if compressed == 0 { u64::MAX } else { size / compressed };
            if ratio > opts.max_ratio {
                return Err(OrditexError::unsupported(format!(
                    "拒绝导入：条目「{rel}」压缩比异常（{size} / {compressed} = {ratio}:1，超过上限 {}:1），疑似压缩炸弹",
                    opts.max_ratio
                )));
            }
        }
        // 重复 / 大小写冲突 / 文件与目录冲突
        if let Some(prev) = seen_files.insert(key.clone(), rel.clone()) {
            return Err(OrditexError::conflict(format!("拒绝导入：压缩包内有重复路径「{rel}」与「{prev}」")));
        }
        if seen_dirs.contains(&key) {
            return Err(OrditexError::conflict(format!("拒绝导入：压缩包内路径冲突（既是文件又是目录）：{rel}")));
        }
        let comps: Vec<&str> = rel.split('/').collect();
        for k in 1..comps.len() {
            let prefix = comps[..k].join("/").to_lowercase();
            if seen_files.contains_key(&prefix) {
                return Err(OrditexError::conflict(format!(
                    "拒绝导入：压缩包内路径冲突（「{}」既是文件又是目录）：{rel}",
                    comps[..k].join("/")
                )));
            }
            seen_dirs.insert(prefix);
        }
        let skip_volatile = import_volatile(&rel);
        plan.push(PlanEntry { index: i, rel, is_dir: false, skip_volatile, size });
    }
    // 必须带工程清单
    let has_manifest = plan.iter().any(|p| !p.is_dir && !p.skip_volatile && p.rel == ".orditex/project.json");
    if !has_manifest {
        return Err(OrditexError::unsupported(
            "压缩包里没有 .orditex/project.json，不是 orditex 工程备份，拒绝导入".to_string(),
        ));
    }
    // 目录条目也可能和之后的文件/父路径冲突：已在校验中按顺序处理；再补一遍「显式目录 == 已见文件」由上面覆盖。

    // ---------- 建目标目录（失败即回滚）
    if !dest_existed {
        ensure_dir(&dest)?;
        // 极小概率的竞态：创建/检查之间目录被别人放了东西 → 仍然拒绝，且此时还没写任何东西（不回滚别人的数据）
        let empty_now = std::fs::read_dir(&dest).map(|mut it| it.next().is_none()).unwrap_or(false);
        if !empty_now {
            return Err(OrditexError::conflict(format!(
                "导入目标目录在导入开始前被写入了内容，拒绝导入（不覆盖既有数据）：{}",
                dest.display()
            )));
        }
    }

    // ---------- 第二遍：解压
    let extract = (|| -> Result<(usize, u64, bool, Vec<String>)> {
        let mut files = 0usize;
        let mut bytes: u64 = 0;
        let mut included_orditex = false;
        let mut ignored: Vec<String> = Vec::new();
        for p in &plan {
            if p.is_dir {
                if !import_volatile(&p.rel) {
                    let dir = dest.join(p.rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                    ensure_dir(&dir)?;
                }
                continue;
            }
            if p.skip_volatile {
                ignored.push(p.rel.clone());
                continue;
            }
            let target = join_rel(&dest, &p.rel)?;
            if let Some(parent) = target.parent() {
                ensure_dir(parent)?;
            }
            let mut zf = za
                .by_index(p.index)
                .map_err(|e| OrditexError::general(format!("解压条目「{}」失败：{e}", p.rel)))?;
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|e| OrditexError::general(format!("创建文件「{}」失败（不覆盖）：{e}", p.rel)))?;
            let mut limited = (&mut zf).take(opts.max_entry_bytes.saturating_add(1));
            let written = std::io::copy(&mut limited, &mut out)
                .map_err(|e| OrditexError::general(format!("解压条目「{}」失败（可能损坏或超限）：{e}", p.rel)))?;
            if written > opts.max_entry_bytes {
                return Err(OrditexError::unsupported(format!(
                    "解压条目「{}」超过单条上限 {} 字节（声明大小与实际不符，疑似炸弹），已中止",
                    p.rel, opts.max_entry_bytes
                )));
            }
            if written != p.size {
                return Err(OrditexError::general(format!(
                    "解压条目「{}」实际写出 {} 字节，与 zip 声明的 {} 字节不符，已中止",
                    p.rel, written, p.size
                )));
            }
            out.flush().map_err(|e| OrditexError::general(format!("写入「{}」失败：{e}", p.rel)))?;
            drop(out);
            bytes = bytes.saturating_add(written);
            if bytes > opts.max_total_bytes {
                return Err(OrditexError::unsupported(format!(
                    "解压后总大小超过上限 {} 字节（疑似炸弹），已中止",
                    opts.max_total_bytes
                )));
            }
            files += 1;
            if p.rel.starts_with(".orditex/") && p.rel != ".orditex/project.json" {
                included_orditex = true;
            }
        }
        ignored.sort();
        Ok((files, bytes, included_orditex, ignored))
    })();
    let (files, bytes, included_orditex, ignored) = match extract {
        Ok(v) => v,
        Err(e) => {
            let note = rollback_import(&dest, dest_existed);
            return Err(OrditexError::new(e.code, format!("导入失败，已回滚（删除本次解出的内容）：{}{}", e.message, note)));
        }
    };

    // ---------- 解压后校验工程结构
    let validate = (|| -> Result<(String, u32, usize, Vec<String>)> {
        let mf = dest.join(project::ORDITEX_DIR).join(project::MANIFEST_FILE);
        if !mf.is_file() {
            return Err(OrditexError::unsupported("解压后找不到 .orditex/project.json：不是完整的 orditex 工程".to_string()));
        }
        let raw = std::fs::read(&mf).map_err(|e| io_error(&mf, e))?;
        let manifest: ProjectManifest = serde_json::from_slice(&raw).map_err(|e| {
            OrditexError::unsupported(format!("导入的工程清单 .orditex/project.json 解析失败：{e}"))
        })?;
        if manifest.version > LAYOUT_VERSION {
            return Err(OrditexError::unsupported(format!(
                "导入的工程清单版本 {} 高于本程序支持的 {}，请升级程序后再导入",
                manifest.version, LAYOUT_VERSION
            )));
        }
        let mut bad: Vec<String> = Vec::new();
        let mut docs = 0usize;
        fn walk(nodes: &[ManifestNode], dest: &Path, bad: &mut Vec<String>, docs: &mut usize) {
            for n in nodes {
                if join_rel(dest, &n.path).is_err() {
                    bad.push(n.path.clone());
                }
                if n.kind == orditex_core::layout::NodeKind::Doc {
                    *docs += 1;
                }
                walk(&n.children, dest, bad, docs);
            }
        }
        walk(&manifest.roots, &dest, &mut bad, &mut docs);
        if !bad.is_empty() {
            bad.sort();
            return Err(OrditexError::conflict(format!(
                "导入的工程清单里有不安全的节点路径（绝对路径 / .. / 盘符）：{}",
                bad.join("、")
            )));
        }
        // 真正用工程层打开一次，确认清单、别名、归档自愈等都能工作
        let project = Project::open(&dest)
            .map_err(|e| OrditexError::general(format!("解压后的工程无法打开：{}", e.message)))?;
        if project.manifest().version != manifest.version {
            return Err(OrditexError::general("解压后的工程清单版本与预期不一致".to_string()));
        }
        let mut warnings: Vec<String> = Vec::new();
        if !project.report().missing.is_empty() {
            warnings.push(format!(
                "导入的工程有 {} 篇 manifest 登记但包里缺文件的文档（原样保留大纲，可在体检里查看）",
                project.report().missing.len()
            ));
        }
        Ok((manifest.title, manifest.version, docs, warnings))
    })();
    let (title, manifest_version, docs, mut warnings) = match validate {
        Ok(v) => v,
        Err(e) => {
            let note = rollback_import(&dest, dest_existed);
            return Err(OrditexError::new(e.code, format!("导入校验失败，已回滚（删除本次解出的内容）：{}{}", e.message, note)));
        }
    };
    if !ignored.is_empty() {
        warnings.push(format!("压缩包内有 {} 个易变条目（锁 / WAL / 索引 / 临时文件等）已忽略、未解压", ignored.len()));
    }
    let summary = format!(
        "已导入工程「{title}」→ {}：{} 个文件，{} 字节，{} 篇文档{}",
        dest.display(),
        files,
        bytes,
        docs,
        if included_orditex { "（含 .orditex 元数据/历史）" } else { "" }
    );
    Ok(ImportReport {
        zip_path,
        dest,
        title,
        manifest_version,
        files,
        bytes,
        docs,
        included_orditex,
        ignored_volatile: ignored,
        warnings,
        summary,
    })
}

fn rollback_import(dest: &Path, existed: bool) -> String {
    let mut note = String::new();
    match std::fs::remove_dir_all(dest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            note = format!("；警告：回滚也未能完全清理 {}（{e}），请手动删除该目录", dest.display());
            return note;
        }
    }
    if existed {
        if let Err(e) = std::fs::create_dir_all(dest) {
            note = format!("；警告：回滚后未能重建空目录 {}（{e}）", dest.display());
        }
    }
    note
}
