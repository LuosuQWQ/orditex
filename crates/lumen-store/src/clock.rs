//! 时间工具（UTC，无第三方日期库）。
//!
//! 只依赖 `std::time`，实现：
//! - RFC3339（秒精度，`...Z`）格式化 / 解析，用于 WAL / 锁 / manifest；
//! - 快照 id 格式 `YYYYMMDD-HHmmss`（契约 03 §4）；
//! - 公历日与 unix 天数互转（Howard Hinnant 的 civil_from_days 算法），用于保留策略。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SECS_PER_DAY: i64 = 86_400;

pub fn now() -> SystemTime {
    SystemTime::now()
}

/// unix 秒；1970 之前返回负数。
pub fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

pub fn from_unix_secs(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs((-secs) as u64)
    }
}

pub fn add_days(t: SystemTime, days: i64) -> SystemTime {
    from_unix_secs(unix_secs(t) + days * SECS_PER_DAY)
}

/// 公历日序号（1970-01-01 == 0）。
pub fn day_index(t: SystemTime) -> i64 {
    unix_secs(t).div_euclid(SECS_PER_DAY)
}

fn split(t: SystemTime) -> (i64, (i64, i64, i64), i64) {
    let secs = unix_secs(t);
    let days = secs.div_euclid(SECS_PER_DAY);
    let sod = secs.rem_euclid(SECS_PER_DAY);
    let (y, m, d) = civil_from_days(days);
    (days, (y, m, d), sod)
}

pub fn rfc3339(t: SystemTime) -> String {
    let (_, (y, m, d), sod) = split(t);
    let (hh, mm, ss) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// 给定时刻的 UTC 日期 `YYYY-MM-DD`。
pub fn utc_day(t: SystemTime) -> String {
    let (_, (y, m, d), _) = split(t);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 本机本地日期 `YYYY-MM-DD`（F-25：写作统计的「今天」）。
///
/// Windows 走 `GetLocalTime`（尊重系统时区 / 夏令时）；其它平台退回 UTC 日期。
/// 测试不要依赖它：统计相关接口都接受调用方注入的 `day`。
#[cfg(windows)]
pub fn local_day() -> String {
    #[repr(C)]
    struct SystemTimeW {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(out: *mut SystemTimeW);
    }
    let mut st = SystemTimeW { year: 0, month: 0, day_of_week: 0, day: 0, hour: 0, minute: 0, second: 0, milliseconds: 0 };
    // SAFETY: GetLocalTime 只写调用方提供的 SYSTEMTIME，不保留指针。
    unsafe { GetLocalTime(&mut st) };
    if (1970..=9999).contains(&st.year) && (1..=12).contains(&st.month) && (1..=31).contains(&st.day) {
        format!("{:04}-{:02}-{:02}", st.year, st.month, st.day)
    } else {
        utc_day(now())
    }
}

#[cfg(not(windows))]
pub fn local_day() -> String {
    utc_day(now())
}

/// `YYYY-MM-DD` 是否是日历上真实存在的一天（CLI `--day` / 目标日期校验用）。
pub fn is_day_key(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else { return false };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return false;
    }
    civil_from_days(days_from_civil(y, m, d)) == (y, m, d)
}

/// 快照 id：`YYYYMMDD-HHmmss`（契约 03 §4）。
pub fn snapshot_id(t: SystemTime) -> String {
    let (_, (y, m, d), sod) = split(t);
    let (hh, mm, ss) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

/// 从快照 id 取日期（`YYYYMMDD` → 公历日序号）。
pub fn snapshot_day(id: &str) -> Option<i64> {
    let date = id.get(0..8)?;
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y: i64 = date[0..4].parse().ok()?;
    let m: i64 = date[4..6].parse().ok()?;
    let d: i64 = date[6..8].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// 从快照 id 取时间戳（秒精度）；格式非法返回 None。
pub fn parse_snapshot_id(id: &str) -> Option<SystemTime> {
    let day = snapshot_day(id)?;
    let rest = id.get(9..15)?;
    if !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh: i64 = rest[0..2].parse().ok()?;
    let mm: i64 = rest[2..4].parse().ok()?;
    let ss: i64 = rest[4..6].parse().ok()?;
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    Some(from_unix_secs(day * SECS_PER_DAY + hh * 3600 + mm * 60 + ss))
}

/// 解析本 crate 生成的 RFC3339（`YYYY-MM-DDTHH:MM:SSZ`，允许小数秒）。
pub fn parse_rfc3339(s: &str) -> Option<SystemTime> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let y = num(0..4)?;
    let mo = num(5..7)?;
    let d = num(8..10)?;
    let hh = num(11..13)?;
    let mi = num(14..16)?;
    let ss = num(17..19)?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || hh > 23 || mi > 59 || ss > 60 {
        return None;
    }
    // 允许 `Z` / `+00:00` / 小数秒；本项目只生成 Z。
    let tail = &s[19..];
    let zulu = tail == "Z" || tail == "z" || tail == "+00:00" || tail == "+0000";
    if !zulu {
        let frac_ok = tail.starts_with('.')
            && tail
                .trim_start_matches('.')
                .trim_end_matches(['Z', 'z'])
                .bytes()
                .all(|c| c.is_ascii_digit());
        if !frac_ok {
            return None;
        }
    }
    Some(from_unix_secs(days_from_civil(y, mo, d) * SECS_PER_DAY + hh * 3600 + mi * 60 + ss))
}

/// 公历 → 1970-01-01 起的天数。
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 1970-01-01 起的天数 → 公历 (y, m, d)。
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip() {
        for days in [-10_000, -1, 0, 1, 20_000, 21_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn rfc3339_roundtrip() {
        let t = from_unix_secs(1_800_000_000);
        let s = rfc3339(t);
        assert_eq!(s, "2027-01-15T08:00:00Z");
        assert_eq!(parse_rfc3339(&s), Some(t));
    }

    #[test]
    fn snapshot_id_roundtrip() {
        let t = from_unix_secs(1_800_000_000);
        let id = snapshot_id(t);
        assert_eq!(id, "20270115-080000");
        assert_eq!(parse_snapshot_id(&id), Some(t));
        assert_eq!(snapshot_day(&id), Some(days_from_civil(2027, 1, 15)));
    }
}
