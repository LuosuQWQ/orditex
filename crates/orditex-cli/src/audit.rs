//! 审计日志：每次写盘追加一条。
//!
//! 两处同时写，各自服务不同读者：
//! - `.orditex/audit/YYYY-MM-DD.jsonl` —— 机读（`orditex-cli audit`、jq）；
//! - `.orditex/agent.log` —— 人读一行（docs/10-CLI设计.md §7）。
//!
//! 只记范围与 hash，**不记正文**。

use std::path::{Path, PathBuf};

use orditex_core::{OrditexError, Result};
use serde_json::{json, Value};

use crate::ctx::hex;

/// 一条审计记录。
#[derive(Debug, Clone, Default)]
pub struct AuditRec {
    pub cmd: String,
    pub path: String,
    pub range: Option<String>,
    pub hash_before: Option<u64>,
    pub hash_after: Option<u64>,
    pub snapshot: Option<String>,
    pub dry_run: bool,
}

impl AuditRec {
    pub fn new(cmd: &str, path: &str) -> Self {
        Self { cmd: cmd.to_string(), path: path.to_string(), ..Default::default() }
    }

    pub fn range(mut self, r: Option<&str>) -> Self {
        self.range = r.map(|s| s.to_string());
        self
    }

    pub fn hashes(mut self, before: u64, after: u64) -> Self {
        self.hash_before = Some(before);
        self.hash_after = Some(after);
        self
    }

    pub fn snapshot(mut self, id: Option<String>) -> Self {
        self.snapshot = id;
        self
    }

    pub fn dry_run(mut self, on: bool) -> Self {
        self.dry_run = on;
        self
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ts": orditex_store::rfc3339(orditex_store::clock::now()),
            "user": user(),
            "pid": std::process::id(),
            "cmd": self.cmd,
            "path": self.path,
            "range": self.range,
            "hash_before": self.hash_before.map(hex),
            "hash_after": self.hash_after.map(hex),
            "snapshot": self.snapshot,
            "dry_run": self.dry_run,
        })
    }

    /// 人读一行：`ts  cmd  path  range  a3f2→9b7e  snapshot=id`
    pub fn to_log_line(&self) -> String {
        let hb = self.hash_before.map(hex).unwrap_or_else(|| "-".to_string());
        let ha = self.hash_after.map(hex).unwrap_or_else(|| "-".to_string());
        format!(
            "{}  {}  {}  {}  {}→{}  snapshot={}\n",
            orditex_store::rfc3339(orditex_store::clock::now()),
            self.cmd,
            self.path,
            self.range.as_deref().unwrap_or("-"),
            hb,
            ha,
            self.snapshot.as_deref().unwrap_or("-"),
        )
    }

    /// 信封里的 `audit` 字段。
    pub fn to_envelope(&self) -> Value {
        json!({
            "snapshot": self.snapshot,
            "hash_before": self.hash_before.map(hex),
            "hash_after": self.hash_after.map(hex),
            "path": self.path,
            "range": self.range,
            "dry_run": self.dry_run,
        })
    }
}

fn user() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_else(|_| "unknown".to_string())
}

pub fn audit_dir(root: &Path) -> PathBuf {
    root.join(".orditex").join("audit")
}

pub fn day_of_now() -> String {
    orditex_store::rfc3339(orditex_store::clock::now())
        .chars()
        .take(10)
        .collect()
}

pub fn day_path(root: &Path, day: &str) -> PathBuf {
    audit_dir(root).join(format!("{day}.jsonl"))
}

/// 追加一条记录。返回写入的 jsonl 路径。
pub fn append(root: &Path, rec: &AuditRec) -> Result<PathBuf> {
    let dir = audit_dir(root);
    std::fs::create_dir_all(&dir)
        .map_err(|e| OrditexError::general(format!("{}: {e}", dir.display())))?;
    let day = day_of_now();
    let path = day_path(root, &day);
    let mut line = serde_json::to_string(&rec.to_json())
        .map_err(|e| OrditexError::general(format!("审计序列化失败: {e}")))?;
    line.push('\n');
    orditex_store::append_sync(&path, line.as_bytes())?;
    let log = root.join(".orditex").join("agent.log");
    orditex_store::append_sync(&log, rec.to_log_line().as_bytes())?;
    Ok(path)
}

/// 读审计记录；`day = None` 读全部（按文件名升序，即时间顺序）。
pub fn read(root: &Path, day: Option<&str>, limit: Option<usize>) -> Result<Vec<Value>> {
    let dir = audit_dir(root);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&dir)
        .map_err(|e| OrditexError::general(format!("{}: {e}", dir.display())))?
    {
        let entry = entry.map_err(|e| OrditexError::general(e.to_string()))?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        if let Some(d) = day {
            if p.file_stem().and_then(|s| s.to_str()) != Some(d) {
                continue;
            }
        }
        files.push(p);
    }
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let bytes = orditex_store::util::read_bytes(&f)?;
        for line in String::from_utf8_lossy(&bytes).lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(line) {
                Ok(v) => out.push(v),
                // 损坏的一行不挡整份日志
                Err(_) => continue,
            }
        }
    }
    if let Some(n) = limit {
        if out.len() > n {
            out = out.split_off(out.len() - n);
        }
    }
    Ok(out)
}