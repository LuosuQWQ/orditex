//! 执行上下文：工程根解析、锚点解析、锁、快照、原子写、审计。
//!
//! **CLI 不写业务逻辑**：文本读写全走 `orditex-store`（`Project::save_doc` / `atomic` /
//! `encoding` / `newline`），位置解析全走 `orditex-core::Anchor`，命令元数据全走 `CommandId`。

use std::path::{Component, Path, PathBuf};

use orditex_core::{Anchor, CommandId, StringBuffer, TextBuffer};
use orditex_store::locks::{DocLock, LockManager};
use orditex_store::{
    encoding, newline, write_atomic, DocText, Project, SnapshotStore, TextEncoding,
};

use crate::args::Args;
use crate::audit::{self, AuditRec};
use crate::out::{Fail, Res};

/// 文档大小上限：超过即视为「大文件只读」（`orditex_core::buffer_auto::CHUNK_THRESHOLD`）。
pub use orditex_core::buffer_auto::CHUNK_THRESHOLD;

/// 「文件不存在」这个状态的 hash 哨兵：`--expect-hash absent` 表示「我声明它现在不存在」。
pub const ABSENT_HASH: u64 = u64::MAX;

/// CLI 用的 `TextBuffer` 实现（core 的参考实现；P6 指定用它，不自造缓冲区）。
pub type SessionBuffer = StringBuffer;

/// hash 的统一表示（FNV-1a 64 位，16 位小写十六进制）。
pub fn hex(h: u64) -> String {
    format!("{h:016x}")
}

/// 内容 hash，与 `TextBuffer::hash()` 同一算法（FNV-1a 64）。
pub fn hash_text(text: &str) -> u64 {
    orditex_store::fnv1a64(text.as_bytes())
}

/// `a3f2c1d8` / `0x...` / 十进制 都能认。
pub fn parse_hash(raw: &str) -> Res<u64> {
    let t = raw.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    if t.is_empty() {
        return Err(Fail::general("--expect-hash 为空"));
    }
    if matches!(t.to_ascii_lowercase().as_str(), "absent" | "none" | "missing") {
        return Ok(ABSENT_HASH);
    }
    let all_hex = t.chars().all(|c| c.is_ascii_hexdigit());
    if all_hex && (t.len() == 16 || t.chars().any(|c| c.is_ascii_alphabetic())) {
        return u64::from_str_radix(t, 16)
            .map_err(|_| Fail::general(format!("--expect-hash 不是合法 hash: {raw}")));
    }
    if let Ok(v) = t.parse::<u64>() {
        return Ok(v);
    }
    if all_hex {
        return u64::from_str_radix(t, 16)
            .map_err(|_| Fail::general(format!("--expect-hash 不是合法 hash: {raw}")));
    }
    Err(Fail::general(format!("--expect-hash 不是合法 hash: {raw}")))
}

// ---------------------------------------------------------------- 路径

pub fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 词法规整（不碰磁盘：不解析符号链接，避免 `\\?\` 前缀进日志）。
pub fn lexical(p: &Path) -> PathBuf {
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

pub fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        lexical(p)
    } else {
        lexical(&cwd().join(p))
    }
}

/// 从 `start` 往上找工程根：优先 `.orditex/project.json`，退而求其次认 `.orditex/`。
/// 都没有时用 `start` 自身（文档所在目录），保证 `--json` 输出与审计落在用户看得到的地方。
pub fn find_root(start: &Path) -> PathBuf {
    let start = if start.is_dir() { start.to_path_buf() } else {
        start.parent().map(|p| p.to_path_buf()).unwrap_or_else(cwd)
    };
    let start = absolute(&start);
    let mut cur: Option<&Path> = Some(&start);
    while let Some(d) = cur {
        if d.join(".orditex").join("project.json").is_file() {
            return d.to_path_buf();
        }
        cur = d.parent();
    }
    // 只认「有 .orditex/project.json」的目录为工程根。
    // 之前把「有 .orditex/ 目录」也算根，结果上层任意残留的 .orditex 会把审计/快照劫持到别处。
    start
}

/// `abs` 相对 `root` 的 `/` 分隔相对路径；不在 root 之下返回 `None`。
pub fn rel_of(root: &Path, abs: &Path) -> Option<String> {
    let r = root.to_string_lossy().replace('\\', "/");
    let a = abs.to_string_lossy().replace('\\', "/");
    let r = r.trim_end_matches('/').to_string();
    let n = r.chars().count();
    let head: String = a.chars().take(n).collect();
    if !head.eq_ignore_ascii_case(&r) {
        return None;
    }
    let rest: String = a.chars().skip(n).collect();
    let rest = rest.trim_start_matches('/').to_string();
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

/// 一份待处理的文档。
#[derive(Debug, Clone)]
pub struct Doc {
    pub abs: PathBuf,
    /// 相对工程根（`/` 分隔）；不在工程内时退化成文件名。
    pub rel: String,
    pub in_root: bool,
}

impl Doc {
    /// 人读路径：工程内用相对路径，工程外用绝对路径。
    pub fn label(&self) -> String {
        if self.in_root {
            self.rel.clone()
        } else {
            self.abs.display().to_string()
        }
    }
}

/// 支持编辑的扩展名（与 `orditex_store::project::DOC_EXTS` 一致）。
pub const DOC_EXT_LIST: &[&str] = &["md", "markdown", "txt"];

pub fn check_ext(abs: &Path) -> Res<()> {
    let ext = abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if DOC_EXT_LIST.contains(&ext.as_str()) {
        Ok(())
    } else {
        Err(Fail::unsupported(format!(
            "{} 的扩展名 .{} 不受支持（只处理 {}）；docx/pdf/epub 请走 export / orditex-convert",
            abs.display(),
            if ext.is_empty() { "(无)".to_string() } else { ext },
            "md / markdown / txt"
        )))
    }
}

// ---------------------------------------------------------------- 行/区间

/// 某字节所在行的 (行首, 行内容末)。
pub fn line_bounds(buf: &StringBuffer, byte: usize) -> Res<(usize, usize)> {
    let byte = byte.min(buf.len_bytes());
    let (line, _) = buf
        .byte_to_line_col(byte)
        .ok_or_else(|| Fail::out_of_range(format!("偏移 {byte} 无法定位行")))?;
    let start = buf
        .line_to_byte(line)
        .ok_or_else(|| Fail::out_of_range(format!("第 {line} 行不存在")))?;
    let content = buf.line(line);
    Ok((start, start + content.len()))
}

/// 把 `[start, end)` 扩到整行（可选含末行换行符）。
pub fn expand_lines(buf: &StringBuffer, start: usize, end: usize, keep_newline: bool) -> Res<(usize, usize)> {
    let (ls, _) = line_bounds(buf, start)?;
    let end = end.max(start);
    let probe = if end > start { end - 1 } else { end };
    let (_, le) = line_bounds(buf, probe)?;
    let mut out_end = le;
    if keep_newline && out_end < buf.len_bytes() {
        let slice = buf.slice(out_end..(out_end + 1).min(buf.len_bytes()));
        if slice.starts_with('\n') {
            out_end += 1;
        } else if slice.starts_with('\r') {
            out_end += 1;
        }
    }
    Ok((ls, out_end.max(ls)))
}

/// `L12:3` / `byte:1024` / `after:文本` / `end` → 字节偏移。
pub fn resolve_anchor(buf: &StringBuffer, raw: &str) -> Res<usize> {
    let a = Anchor::parse(raw)?;
    Ok(a.resolve(buf)?)
}

/// `A-B` → `[start, end)`，起点不能大于终点。
pub fn resolve_range(buf: &StringBuffer, raw: &str) -> Res<(usize, usize)> {
    let (a, b) = Anchor::parse_range(raw)?;
    let start = a.resolve(buf)?;
    let end = b.resolve(buf)?;
    if end < start {
        return Err(Fail::out_of_range(format!(
            "区间起点 {start} 大于终点 {end}（{raw}）"
        )));
    }
    Ok((start, end))
}

// ---------------------------------------------------------------- 写报告

#[derive(Debug, Clone)]
pub struct WriteReport {
    pub before: u64,
    pub after: u64,
    pub snapshot: Option<String>,
    pub changed: bool,
    pub dry_run: bool,
    pub bytes: usize,
}

impl WriteReport {
    pub fn to_json(&self, doc: &Doc) -> serde_json::Value {
        serde_json::json!({
            "path": doc.label(),
            "rel": doc.rel,
            "changed": self.changed,
            "dry_run": self.dry_run,
            "hash_before": hex(self.before),
            "hash_after": hex(self.after),
            "snapshot": self.snapshot,
            "bytes": self.bytes,
        })
    }

    pub fn audit_rec(&self, cmd: &str, doc: &Doc) -> AuditRec {
        AuditRec::new(cmd, &doc.label())
            .hashes(self.before, self.after)
            .snapshot(self.snapshot.clone())
            .dry_run(self.dry_run)
    }
}

// ---------------------------------------------------------------- 会话

pub struct Session {
    pub root: PathBuf,
    pub cmd: &'static str,
    pub expect: Option<u64>,
    pub yes: bool,
    pub dry_run: bool,
    pub allow_large: bool,
}

impl Session {
    pub fn new(root: PathBuf, id: CommandId, args: &Args) -> Res<Self> {
        let expect = match args.get("expect-hash") {
            Some(raw) => Some(parse_hash(raw)?),
            None => None,
        };
        Ok(Self {
            root,
            cmd: id.spec().id,
            expect,
            yes: args.bool_of("yes").unwrap_or(false),
            dry_run: args.bool_of("dry-run").unwrap_or(false),
            allow_large: args.bool_of("allow-large").unwrap_or(false),
        })
    }

    /// 由命令行给出的路径定位文档（相对路径按当前目录解释）。
    pub fn doc_from(&self, raw: &str) -> Res<Doc> {
        let abs = absolute(Path::new(raw));
        self.doc_abs(abs)
    }

    pub fn doc_abs(&self, abs: PathBuf) -> Res<Doc> {
        let rel = rel_of(&self.root, &abs);
        let (rel, in_root) = match rel {
            Some(r) => (r, true),
            None => (
                abs.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "untitled.md".to_string()),
                false,
            ),
        };
        Ok(Doc { abs, rel, in_root })
    }

    pub fn project(&self) -> Res<Project> {
        Ok(Project::open(&self.root)?)
    }

    /// 读正文（解码后的文本 + 元信息）。
    pub fn read_doc(&self, doc: &Doc) -> Res<DocText> {
        check_ext(&doc.abs)?;
        if !doc.abs.is_file() {
            return Err(Fail::not_found(format!("文件不存在: {}", doc.abs.display())));
        }
        let bytes = orditex_store::util::read_bytes(&doc.abs)?;
        let decoded = encoding::decode(&bytes);
        let nl = newline::detect(&decoded.text).style;
        Ok(DocText {
            rel: doc.rel.clone(),
            path: doc.abs.clone(),
            text: decoded.text,
            encoding: decoded.encoding,
            had_bom: decoded.had_bom,
            newline: nl,
            had_errors: decoded.had_errors,
        })
    }

    /// 读正文（只要文本）。
    pub fn read_text(&self, doc: &Doc) -> Res<String> {
        Ok(self.read_doc(doc)?.text)
    }

    /// 写入前读取：额外拦「大文件只读」与扩展名。
    pub fn read_for_write(&self, doc: &Doc) -> Res<String> {
        let dt = self.read_doc(doc)?;
        self.guard_large(&doc.abs)?;
        Ok(dt.text)
    }

    pub fn guard_large(&self, abs: &Path) -> Res<()> {
        let Ok(md) = std::fs::metadata(abs) else { return Ok(()) };
        if md.len() > CHUNK_THRESHOLD && !self.allow_large {
            return Err(Fail::read_only(format!(
                "{} 是 {} 字节的大文件（> {} 字节），默认只读；确认要整篇载入请加 --allow-large",
                abs.display(),
                md.len(),
                CHUNK_THRESHOLD
            )));
        }
        Ok(())
    }

    pub fn check_expect(&self, actual: u64) -> Res<()> {
        if let Some(exp) = self.expect {
            if exp != actual {
                return Err(Fail::hash_mismatch(
                    &hex(exp),
                    &hex(actual),
                    &format!("{} 的内容与 --expect-hash 不符", self.cmd),
                ));
            }
        }
        Ok(())
    }

    /// 抢写锁；已有僵死锁则抢占一次。
    pub fn lock(&self, doc: &Doc) -> Res<Option<DocLock>> {
        if !doc.in_root {
            return Ok(None);
        }
        let lm = LockManager::new(&self.root);
        // 接管逻辑只在 `try_lock` 里做（持有者已死 / pid 被复用 → 自动接管）。
        // 以前这里还抄了一份 `is_stale` 判断，两套规则会打架：CLI 判"不算死"、
        // try_lock 判"可以接管"，结果崩溃遗留的锁谁也解不开（2026-12-14 真机踩到）。
        match lm.try_lock(&doc.rel) {
            Ok(l) => Ok(Some(l)),
            Err(e) => Err(Fail::locked(e.message)),
        }
    }

    /// 写前快照（L1/L2 都拍；Read 命令不走这条路径）。
    ///
    /// **快照失败 = 这次写入不做**（DS-11）：L1 命令对调用方的承诺是「可回滚」，
    /// 以前这里只打一条警告就继续写，结果里 `snapshot:null`、exit 0 —— 用户以为能回滚，其实没有。
    pub fn snapshot(&self, rel: &str, text: &str, label: &str) -> Res<Option<String>> {
        let store = SnapshotStore::new(&self.root);
        match store.create(rel, text, Some(label)) {
            Ok(meta) => Ok(Some(meta.id)),
            Err(e) => Err(Fail::with_data(
                e.code,
                format!("快照失败，这次没有写入（{}）；处理掉快照目录的问题后重试", e.message),
                serde_json::json!({ "snapshot_failed": true, "reason": e.message }),
            )),
        }
    }

    /// 落盘：工程内走 `Project::save_doc`（保持编码/BOM/换行），工程外走 `atomic`。
    pub fn write_text(&self, doc: &Doc, text: &str) -> Res<()> {
        if doc.in_root {
            let mut project = Project::open(&self.root)?;
            let saved = project.save_doc(&doc.rel, text)?;
            // CLI 是另一个真实保存入口：正文落盘后同步 manifest 字数，避免侧栏/统计读到旧缓存。
            let words = orditex_store::count_words(&saved.text);
            if project.set_word_count(&doc.rel, words) {
                project.save_if_dirty()?;
            }
            return Ok(());
        }
        let (enc, bom, nl) = if doc.abs.is_file() {
            let decoded = encoding::decode(&orditex_store::util::read_bytes(&doc.abs)?);
            (decoded.encoding, decoded.had_bom, newline::detect(&decoded.text).style)
        } else {
            (TextEncoding::Utf8, false, newline::DEFAULT_NEWLINE)
        };
        let text = newline::apply_if_needed(text, nl);
        let bytes = encoding::encode(&text, enc, bom)?;
        write_atomic(&doc.abs, &bytes)?;
        Ok(())
    }

    /// 主写路径：校验 → 快照 → 抢锁 → 落盘 → 审计。
    pub fn apply(&self, doc: &Doc, new_text: &str, range_desc: Option<&str>) -> Res<WriteReport> {
        // **先抢锁，再读底稿**（顺序反了就会丢改动，DS-01）：
        // 以前是先 `read_for_write` 读底稿、`check_expect`、然后才 `lock()`——
        // 两个 CLI 并发时，后到的那位拿的是**别人改之前**的底稿，
        // 算出来的 `after` 也是基于旧内容，落盘就把先到者的改动盖掉，
        // 而两边 exit code 都是 0、审计都记"成功"（16 路并发实测丢了两条改动）。
        let lock = self.lock(doc)?;
        let before_text = self.read_for_write(doc)?;
        let before = hash_text(&before_text);
        self.check_expect(before)?;
        let after = hash_text(new_text);
        let changed = before_text.as_bytes() != new_text.as_bytes();
        let mut report = WriteReport {
            before,
            after,
            snapshot: None,
            changed,
            dry_run: self.dry_run,
            bytes: 0,
        };
        if !changed {
            return Ok(report);
        }
        if self.dry_run {
            self.record(&report, doc, range_desc);
            return Ok(report);
        }
        let _ = &lock; // 锁在函数开头就拿到了（见上），这里只是为了保持作用域到写盘之后
        report.snapshot = self.snapshot(&doc.rel, &before_text, &format!("cli:{}", self.cmd))?;
        self.write_text(doc, new_text)?;
        // 回报**盘上真实字节数**：写回会按文档的换行风格转换（LF→CRLF 每行多 1 字节），
        // 用 `new_text.len()` 会让调用方按 bytes 做的校验对不上（LB-06）。
        report.bytes = std::fs::metadata(&doc.abs)
            .map(|m| m.len() as usize)
            .unwrap_or(new_text.len());
        self.record(&report, doc, range_desc);
        Ok(report)
    }

    /// 写一份新文件（`doc.save_as` / 模板文件 / 导出）。
    pub fn write_new(&self, abs: &Path, text: &str) -> Res<()> {
        if abs.is_file() {
            let decoded = encoding::decode(&orditex_store::util::read_bytes(abs)?);
            let t = newline::apply_if_needed(text, newline::detect(&decoded.text).style);
            let bytes = encoding::encode(&t, decoded.encoding, decoded.had_bom)?;
            return Ok(write_atomic(abs, &bytes)?);
        }
        if let Some(parent) = abs.parent() {
            if !parent.as_os_str().is_empty() {
                orditex_store::util::ensure_dir(parent)?;
            }
        }
        Ok(write_atomic(abs, text.as_bytes())?)
    }

    /// 追加审计；失败只警告，不否定已经落盘的写。
    pub fn record(&self, report: &WriteReport, doc: &Doc, range_desc: Option<&str>) {
        let rec = report.audit_rec(self.cmd, doc).range(range_desc);
        if let Err(e) = audit::append(&self.root, &rec) {
            crate::out::diag(&format!("警告：审计写入失败（{}）\n", e.message));
        }
    }

    /// 任意写操作补一条审计（rename / delete / restore 这类不走 `apply` 的）。
    pub fn record_raw(&self, rec: AuditRec) {
        if let Err(e) = audit::append(&self.root, &rec) {
            crate::out::diag(&format!("警告：审计写入失败（{}）\n", e.message));
        }
    }

    pub fn buffer(text: &str) -> StringBuffer {
        StringBuffer::new(text)
    }
}

/// 工程内文档清单（搜索 / watch 用）。
pub fn project_docs(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for (path, _) in walk_docs(root) {
        if let Some(rel) = rel_of(root, &path) {
            out.push(rel);
        }
    }
    out.sort();
    out
}

/// 递归列出 root 下的正文文件（跳过 `.orditex` / `.git` / 隐藏目录）。
pub fn walk_docs(root: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name == "node_modules" || name == "target" || name == "assets" {
                continue;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !DOC_EXT_LIST.contains(&ext.as_str()) {
                continue;
            }
            let ts = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            out.push((lexical(&path), ts));
        }
    }
    out.sort();
    out
}

/// `doc.stat` 用的统计。
pub fn text_stats(text: &str) -> serde_json::Value {
    serde_json::json!({
        "bytes": text.len(),
        "chars": text.chars().count(),
        "lines": text.lines().count(),
        "words": orditex_store::count_words(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_roundtrip() {
        let h = hash_text("你好");
        assert_eq!(parse_hash(&hex(h)).unwrap(), h);
        assert_eq!(parse_hash(&format!("0x{}", hex(h))).unwrap(), h);
        assert_eq!(parse_hash(&h.to_string()).unwrap(), h);
    }

    #[test]
    fn range_and_lines() {
        let buf = Session::buffer("第一行\n第二行\n第三行");
        let (s, e) = resolve_range(&buf, "L2:1-L2:7").unwrap();
        assert_eq!(&*buf.slice(s..e), "第二行");
        let (ls, le) = expand_lines(&buf, s, e, false).unwrap();
        assert_eq!(&*buf.slice(ls..le), "第二行");
    }

    #[test]
    fn bad_anchor_is_not_found() {
        let buf = Session::buffer("abc");
        let e = resolve_anchor(&buf, "after:不存在").unwrap_err();
        assert_eq!(e.exit_code(), 2);
        let e = resolve_anchor(&buf, "byte:999").unwrap_err();
        assert_eq!(e.exit_code(), 8);
    }

    #[test]
    fn rel_of_is_case_insensitive() {
        let root = Path::new("C:/Work/Proj");
        let abs = Path::new("c:/work/proj/第一卷/一.md");
        assert_eq!(rel_of(root, abs).unwrap(), "第一卷/一.md");
    }

    #[test]
    fn unsupported_extension() {
        assert_eq!(check_ext(Path::new("a.docx")).unwrap_err().exit_code(), 6);
        assert!(check_ext(Path::new("a.md")).is_ok());
    }
}