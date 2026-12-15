//! 归一化与 bigram 采样倒排的键（自研倒排，不引分词库 / tantivy / lucene）。
//!
//! 设计要点：
//! - **中文按二元组**：`中文abc中文` 的相邻字符对是 `中文 / 文a / ab / bc / c中 / 中文`，
//!   跨中英边界的对（`文a`、`c中`）同样入索引，所以 `bc中` 这种混排子串也能被过滤。
//! - **英文按词 / 子串都能命中**：查询进入匹配阶段后一律按「子串」验证（见 [`crate::matcher`]），
//!   二元组只用来**筛出候选文档**，因此不存在分词错误导致的漏命中。
//! - **采样**：只把 `is_indexed` 为真的二元组写进倒排（默认 1/2）。采样对命中率无影响——
//!   命中查询的文档必然同时含有查询的全部相邻字符对，因而必然出现在它命中的每一条采样倒排链里。
//!   采样只是让「候选集」变大、验证阶段的扫描变多。

use std::borrow::Cow;

/// 默认采样掩码：`mix64(key) & SAMPLE_MASK == 0` 才入倒排（1/2）。
pub const SAMPLE_MASK: u64 = 0b1;

/// 只折 ASCII 大小写（CJK 不受影响），保证「索引时归一化」与「查询时归一化」完全一致。
#[inline]
pub fn norm_char(c: char) -> char {
    if c.is_ascii_uppercase() {
        c.to_ascii_lowercase()
    } else {
        c
    }
}

/// 需要时把整串折成 ASCII 小写；不需要时零拷贝。
#[inline]
pub fn ascii_lower(s: &str) -> Cow<'_, str> {
    if s.as_bytes().iter().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

/// 相邻字符对 → 倒排键。两个字符都在 `0..=0x10FFFF`，各占 21 bit，可无损装进 u64。
#[inline]
pub fn pair_key(a: char, b: char) -> u64 {
    ((norm_char(a) as u64) << 32) | (norm_char(b) as u64)
}

/// 来自「已归一化文本」的键（文本本身已是小写，省一次判断）。
#[inline]
pub fn pair_key_norm(a: char, b: char) -> u64 {
    ((a as u64) << 32) | (b as u64)
}

/// splitmix64 末混（稳定、无随机种子，跨进程/跨版本一致）。
#[inline]
pub fn mix64(x: u64) -> u64 {
    let mut x = x;
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x
}

/// 该二元组是否进倒排。
#[inline]
pub fn is_indexed(key: u64, mask: u64) -> bool {
    (mix64(key) & mask) == 0
}

/// 文本里所有相邻字符对（已归一化、升序去重）。`n` 个字符最多 `n-1` 个键。
pub fn pairs(text: &str) -> Vec<u64> {
    let mut out = Vec::with_capacity(text.len() / 2 + 1);
    let mut prev: Option<char> = None;
    for c in text.chars() {
        let c = norm_char(c);
        if let Some(p) = prev {
            out.push(pair_key_norm(p, c));
        }
        prev = Some(c);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// 文本里所有「被采样到」的相邻字符对（升序去重）——就是这篇文档真正写进倒排的键。
pub fn sampled_pairs(text: &str, mask: u64) -> Vec<u64> {
    let mut out = pairs(text);
    out.retain(|k| is_indexed(*k, mask));
    out
}

/// 查询串的候选过滤键：相邻字符对里被采样的那些（升序去重）。
///
/// 调用方必须传入 **ASCII 小写化后的查询**（与倒排的归一化口径一致）。
pub fn query_pairs(lowered: &str, mask: u64) -> Vec<u64> {
    if lowered.chars().count() < 2 {
        return Vec::new();
    }
    sampled_pairs(lowered, mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_cover_mixed_scripts() {
        let ps = pairs("中文abc中文");
        assert!(ps.contains(&pair_key('中', '文')));
        assert!(ps.contains(&pair_key('文', 'a')));
        assert!(ps.contains(&pair_key('c', '中')));
        assert!(ps.contains(&pair_key('b', 'c')));
        // 大小写归一化
        assert_eq!(pairs("AB"), pairs("ab"));
    }

    #[test]
    fn norm_only_ascii() {
        assert_eq!(norm_char('A'), 'a');
        assert_eq!(norm_char('中'), '中');
        assert_eq!(ascii_lower("AbC中"), "abc中");
    }

    #[test]
    fn sampling_is_stable_and_partial() {
        let keys: Vec<u64> = pairs("中文abc中文随便写点什么内容");
        let sampled: Vec<u64> = keys.iter().copied().filter(|k| is_indexed(*k, SAMPLE_MASK)).collect();
        assert!(!sampled.is_empty());
        assert!(sampled.len() < keys.len());
        for k in &sampled {
            assert!(sampled_pairs("中文abc中文随便写点什么内容", SAMPLE_MASK).contains(k));
        }
    }
}
