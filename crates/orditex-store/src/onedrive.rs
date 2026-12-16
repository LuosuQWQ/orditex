//! OneDrive 冲突副本识别：`xxx (1).md`、`xxx-副本.md`。
//!
//! 这些文件不应当作普通文档登记，而是汇总成一条提示，交给用户决定保留哪一份。

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneDriveConflict {
    /// 推测的原文件相对路径（`/` 分隔）。
    pub original: String,
    /// 冲突副本相对路径。
    pub copies: Vec<String>,
}

impl OneDriveConflict {
    pub fn message(&self) -> String {
        format!(
            "{} 有 {} 个 OneDrive 冲突副本（{}），未登记为普通文档，请确认保留哪一份",
            self.original,
            self.copies.len(),
            self.copies.join("、")
        )
    }
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

fn digits_inside(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 从文件名（不含目录）推断原文件名；不是冲突副本返回 None。
pub fn original_file_name(name: &str) -> Option<String> {
    let (stem, ext) = split_ext(name);

    // `xxx (1).md` / `xxx（1）.md`
    if let Some(close) = stem.strip_suffix(')') {
        if let Some(open) = close.rfind('(') {
            if digits_inside(&close[open + 1..]) {
                let base = close[..open].trim_end();
                if !base.is_empty() {
                    return Some(format!("{base}{ext}"));
                }
            }
        }
    }
    if let Some(close) = stem.strip_suffix('）') {
        if let Some(open) = close.rfind('（') {
            if digits_inside(&close[open + '（'.len_utf8()..]) {
                let base = close[..open].trim_end();
                if !base.is_empty() {
                    return Some(format!("{base}{ext}"));
                }
            }
        }
    }

    // `xxx-副本.md` / `xxx - 副本.md`
    for suffix in ["-副本", " - 副本", "－副本", "_副本"] {
        if let Some(base) = stem.strip_suffix(suffix) {
            let base = base.trim_end();
            if !base.is_empty() {
                return Some(format!("{base}{ext}"));
            }
        }
    }
    None
}

/// 相对路径 → 推测原路径（保留目录）。
pub fn original_path(rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel.as_str()),
    };
    let original = original_file_name(name)?;
    Some(match dir {
        Some(d) if !d.is_empty() => format!("{d}/{original}"),
        _ => original,
    })
}

pub fn is_conflict(rel: &str) -> bool {
    original_path(rel).is_some()
}

/// 按原文件分组；`paths` 可为磁盘扫描到的全部相对路径。
pub fn group_conflicts(paths: &[String]) -> Vec<OneDriveConflict> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in paths {
        if let Some(original) = original_path(p) {
            map.entry(original).or_default().push(p.clone());
        }
    }
    map.into_iter()
        .map(|(original, mut copies)| {
            copies.sort();
            OneDriveConflict { original, copies }
        })
        .collect()
}

/// 汇总为一条提示（无冲突返回 None）。
pub fn summary(conflicts: &[OneDriveConflict]) -> Option<String> {
    if conflicts.is_empty() {
        return None;
    }
    let copies: usize = conflicts.iter().map(|c| c.copies.len()).sum();
    Some(format!(
        "发现 {} 个 OneDrive 冲突副本（涉及 {} 个文档），已跳过未登记：{}",
        copies,
        conflicts.len(),
        conflicts
            .iter()
            .map(|c| c.copies.join("、"))
            .collect::<Vec<_>>()
            .join("；")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_onedrive_names() {
        assert_eq!(original_file_name("第一章 (1).md").as_deref(), Some("第一章.md"));
        assert_eq!(original_file_name("第一章 (23).txt").as_deref(), Some("第一章.txt"));
        assert_eq!(original_file_name("第一章-副本.md").as_deref(), Some("第一章.md"));
        assert_eq!(original_file_name("第一章 - 副本.md").as_deref(), Some("第一章.md"));
        assert_eq!(original_file_name("第一章（2）.md").as_deref(), Some("第一章.md"));
        assert_eq!(original_file_name("第一章.md"), None);
        assert_eq!(original_file_name("(1).md"), None);
        assert_eq!(original_file_name("笔记 (final).md"), None);
    }

    #[test]
    fn groups_with_directory() {
        let paths = vec![
            "第一卷/第一章 (1).md".to_string(),
            "第一卷/第一章-副本.md".to_string(),
            "第一卷/第一章.md".to_string(),
            "第一卷/第二章.md".to_string(),
        ];
        let groups = group_conflicts(&paths);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].original, "第一卷/第一章.md");
        assert_eq!(groups[0].copies.len(), 2);
        let s = summary(&groups).unwrap();
        assert!(s.contains("2 个 OneDrive 冲突副本"));
    }
}

// ------------------------------------------------------------------ 云端占位符

/// 转调 `orditex_core::cloud`——判定只能有一份实现。
pub fn is_cloud_placeholder(path: &std::path::Path) -> bool {
    orditex_core::cloud::is_placeholder(path)
}
