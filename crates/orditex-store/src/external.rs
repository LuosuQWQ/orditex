//! 外部改动复查判据（E1）：**从脏变干净的那一刻**要重新比一次磁盘。
//!
//! 场景（这是真实会吞稿的路径）：
//! 1. 用户在编辑器里改了一堆，文档变脏；
//! 2. 用户觉得不对，一路撤销，缓冲区内容回到上次落盘的样子，`dirty` 变回 `false`；
//! 3. 界面显示"未修改"，用户安心关掉；
//! 4. 但这期间磁盘上的文件可能已经被**别的程序**改过（同步盘回写、`git checkout`、
//!    另一个编辑器、脚本批量替换）。
//!
//! 如果第 3 步只看 `dirty == false` 就认定"安全"，那么下一次保存会把缓冲区内容
//! 直接写回去，别人的改动被静默覆盖，而且没有任何提示——这比覆盖前的报错糟得多。
//!
//! 所以判据不落在"是否干净"上，而落在**状态翻转的那一瞬间**：
//! `was_dirty && !now_dirty` 时，只有磁盘时间戳与我们保存时记录的一致，才允许相信
//! "未修改"；对不上就必须重新读盘比对（可能在界面上提示"磁盘已变，是否重载"）。
//!
//! 只在翻转那一刻检查，是为了不把这条开销放进每次编辑：
//! 一直脏的时候屏幕状态本来就是"有改动"，不存在静默覆盖问题，无需复查。
//!
//! `saved_stamp` / `disk_stamp` 都用 `Option`：`None` 表示"不知道"（从未落盘、
//! 文件不存在、或取 mtime 失败）。信息不足时按保守方向走——宁可多读一次盘。

/// 撤销回干净态时，是否需要重新比对磁盘。
///
/// - `was_dirty` / `now_dirty`：本次编辑前后文档的脏标记；
/// - `saved_stamp`：上次落盘时记下的磁盘时间戳（`None` = 没有记录）；
/// - `disk_stamp`：现在磁盘上的时间戳（`None` = 文件不在 / 取不到）。
///
/// 返回 `true` 表示"必须重新读盘比对，别直接当干净处理"。
pub fn needs_recheck(
    was_dirty: bool,
    now_dirty: bool,
    saved_stamp: Option<u64>,
    disk_stamp: Option<u64>,
) -> bool {
    // 不是"从脏变干净"这一步：一直脏、一直干净、或者刚刚变脏，都不做额外检查。
    // 变脏之后界面本来就显示"有改动"，用户不会以为可以安全覆盖。
    if !(was_dirty && !now_dirty) {
        return false;
    }
    // 翻转瞬间比对时间戳：一致才算真干净；不一致（含一边缺失）都要复查。
    saved_stamp != disk_stamp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_to_clean_with_changed_disk_needs_recheck() {
        // 用户改完又撤销回原样，但磁盘被别的程序动过：必须复查，否则下次保存静默覆盖。
        assert!(needs_recheck(true, false, Some(1_000), Some(2_000)));
    }

    #[test]
    fn dirty_to_clean_with_same_stamp_is_trusted() {
        // 磁盘自我们落盘后没动过：干净就是干净，不用再读一遍。
        assert!(!needs_recheck(true, false, Some(1_000), Some(1_000)));
    }

    #[test]
    fn still_dirty_never_needs_recheck() {
        // 一直脏：界面明明写着"有改动"，不存在"以为干净"的问题。
        assert!(!needs_recheck(true, true, Some(1_000), Some(2_000)));
        assert!(!needs_recheck(true, true, None, Some(2_000)));
    }

    #[test]
    fn becoming_dirty_does_not_need_recheck() {
        // 刚变脏：接下来要走的是保存流程，不是"当干净处理"。
        assert!(!needs_recheck(false, true, Some(1_000), Some(2_000)));
    }

    #[test]
    fn unknown_saved_stamp_is_conservative() {
        // 没有保存记录（例如从未落盘就撤销干净了）：没法证明磁盘没变，按需要复查处理。
        assert!(needs_recheck(true, false, None, Some(2_000)));
        assert!(!needs_recheck(true, false, None, None));
    }

    #[test]
    fn vanished_disk_file_counts_as_changed() {
        // 保存时文件在，现在磁盘上没了（被删 / 被改名）：同样算磁盘变了。
        assert!(needs_recheck(true, false, Some(1_000), None));
    }
}
