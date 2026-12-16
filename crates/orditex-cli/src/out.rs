//! 输出与失败：`--json` 信封、人读一行、控制台编码。
//!
//! 约定（契约 01 §5 / 契约 04）：
//! - stdout 只放结果；诊断走 stderr；
//! - 失败信封 `{"ok":false,"code":N,"error":...}`，退出码 = `code`；
//! - Windows 控制台（GBK 代码页）下用 `WriteConsoleW` 直接写 UTF-16，绕开代码页。

use std::io::Write;

use orditex_core::{ErrCode, OrditexError};
use serde_json::{json, Value};

/// CLI 的失败类型：错误码 + 人话 + 结构化细节（进 `data`）。
#[derive(Debug, Clone)]
pub struct Fail {
    pub code: ErrCode,
    pub message: String,
    pub data: Value,
}

pub type Res<T> = Result<T, Fail>;

impl Fail {
    pub fn new(code: ErrCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: Value::Object(Default::default()) }
    }
    pub fn with_data(code: ErrCode, message: impl Into<String>, data: Value) -> Self {
        Self { code, message: message.into(), data }
    }
    pub fn general(m: impl Into<String>) -> Self { Self::new(ErrCode::General, m) }
    pub fn not_found(m: impl Into<String>) -> Self { Self::new(ErrCode::NotFound, m) }
    pub fn locked(m: impl Into<String>) -> Self { Self::new(ErrCode::Locked, m) }
    pub fn permission(m: impl Into<String>) -> Self { Self::new(ErrCode::PermissionDenied, m) }
    pub fn unsupported(m: impl Into<String>) -> Self { Self::new(ErrCode::UnsupportedFormat, m) }
    pub fn conflict(m: impl Into<String>) -> Self { Self::new(ErrCode::Conflict, m) }
    pub fn out_of_range(m: impl Into<String>) -> Self { Self::new(ErrCode::OutOfRange, m) }
    pub fn read_only(m: impl Into<String>) -> Self { Self::new(ErrCode::ReadOnly, m) }
    pub fn hash_mismatch(expected: &str, actual: &str, what: &str) -> Self {
        Self::with_data(
            ErrCode::HashMismatch,
            format!("{what}：期望 hash {expected}，实际 {actual}；重读文件后再决定"),
            json!({ "expected": expected, "actual": actual }),
        )
    }
    pub fn exit_code(&self) -> i32 { self.code.exit_code() }
    pub fn slug(&self) -> &'static str { self.code.slug() }
}

impl From<OrditexError> for Fail {
    fn from(e: OrditexError) -> Self {
        Self::new(e.code, e.message)
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::PermissionDenied => Self::permission(e.to_string()),
            std::io::ErrorKind::NotFound => Self::not_found(e.to_string()),
            _ => Self::general(e.to_string()),
        }
    }
}

/// 错误码 → 英文短句（信封里的 `error` 字段）。
pub fn code_phrase(code: ErrCode) -> &'static str {
    match code {
        ErrCode::Ok => "ok",
        ErrCode::General => "general error",
        ErrCode::NotFound => "not found",
        ErrCode::HashMismatch => "hash mismatch",
        ErrCode::Locked => "locked",
        ErrCode::PermissionDenied => "permission denied",
        ErrCode::UnsupportedFormat => "unsupported format",
        ErrCode::Conflict => "conflict",
        ErrCode::OutOfRange => "out of range",
        ErrCode::ReadOnly => "read only",
    }
}

// ---------------------------------------------------------------- 写流

#[cfg(windows)]
mod con {
    use core::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn WriteConsoleW(
            handle: *mut c_void,
            buf: *const u16,
            len: u32,
            written: *mut u32,
            reserved: *mut c_void,
        ) -> i32;
    }

    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5; // -11
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // -12

    /// 直接写控制台宽字符（不受 chcp 影响）。
    pub fn write_console(is_stdout: bool, text: &str) -> bool {
        let handle = unsafe {
            GetStdHandle(if is_stdout { STD_OUTPUT_HANDLE } else { STD_ERROR_HANDLE })
        };
        if handle.is_null() {
            return false;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut written: u32 = 0;
        let ok = unsafe {
            WriteConsoleW(handle, wide.as_ptr(), wide.len() as u32, &mut written, core::ptr::null_mut())
        };
        ok != 0 && written as usize == wide.len()
    }
}

fn raw_write(is_stdout: bool, text: &str) -> std::io::Result<()> {
    if is_stdout {
        let mut o = std::io::stdout().lock();
        o.write_all(text.as_bytes())?;
        o.flush()
    } else {
        let mut e = std::io::stderr().lock();
        e.write_all(text.as_bytes())?;
        e.flush()
    }
}

/// 写一段文本到 stdout/stderr；控制台用宽字符通道，重定向走 UTF-8 字节。
///
/// 返回 `Err` 只在流本身坏了（例如管道对端关闭）时发生，`watch` 靠它干净退出。
pub fn write_stream_res(is_stdout: bool, text: &str) -> std::io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        let is_console = if is_stdout {
            std::io::stdout().is_terminal()
        } else {
            std::io::stderr().is_terminal()
        };
        if is_console {
            // 控制台：分块写，超长文本按 8192 字符切（WriteConsoleW 有长度上限）
            let mut rest = text;
            while !rest.is_empty() {
                let cut = rest
                    .char_indices()
                    .nth(8192)
                    .map(|(i, _)| i)
                    .unwrap_or(rest.len());
                if con::write_console(is_stdout, &rest[..cut]) {
                    rest = &rest[cut..];
                    continue;
                }
                break;
            }
            if rest.is_empty() {
                return Ok(());
            }
            return raw_write(is_stdout, rest);
        }
    }
    raw_write(is_stdout, text)
}

/// 写一段文本到 stdout/stderr（忽略写失败）。
pub fn write_stream(is_stdout: bool, text: &str) {
    let _ = write_stream_res(is_stdout, text);
}

/// 写一行到 stdout；返回 false 表示 stdout 已关闭（管道断开）。
pub fn out_line(text: &str) -> bool {
    write_stream_res(true, text).is_ok()
}

/// 结果一行 → stdout。
pub fn out(text: &str) {
    write_stream(true, text);
}

/// 诊断一行 → stderr。
pub fn diag(text: &str) {
    write_stream(false, text);
}

// ---------------------------------------------------------------- 信封

/// 一次成功执行的产物。
#[derive(Debug, Clone)]
pub struct Outcome {
    pub data: Value,
    /// 人读模式下的 stdin/stdout 原文（`doc.read` 用）。
    pub raw: Option<String>,
    /// 人读模式下的一行摘要。
    pub human: String,
    /// 审计字段（`null` 表示这次没有写盘）。
    pub audit: Value,
}

impl Outcome {
    pub fn new(data: Value) -> Self {
        Self { data, raw: None, human: String::new(), audit: Value::Null }
    }
    pub fn human(mut self, line: impl Into<String>) -> Self {
        self.human = line.into();
        self
    }
    pub fn raw(mut self, text: impl Into<String>) -> Self {
        self.raw = Some(text.into());
        self
    }
    pub fn audit(mut self, audit: Value) -> Self {
        self.audit = audit;
        self
    }
}

/// 成功信封。
pub fn ok_envelope(data: Value, audit: Value) -> Value {
    json!({ "ok": true, "code": 0, "data": data, "audit": audit })
}

/// 失败信封。
pub fn err_envelope(f: &Fail) -> Value {
    json!({
        "ok": false,
        "code": f.exit_code(),
        "error": code_phrase(f.code),
        "slug": f.slug(),
        "message": f.message,
        "data": f.data,
    })
}

/// 人读失败一行。
pub fn human_error(f: &Fail) -> String {
    let mut s = format!("错误[{} {}] {}\n", f.exit_code(), f.slug(), f.message);
    if let Value::Object(m) = &f.data {
        if !m.is_empty() {
            s.push_str(&format!("  {}\n", Value::Object(m.clone())));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_carries_exit_code() {
        let f = Fail::hash_mismatch("a3f2", "9b7e", "内容不符");
        let v = err_envelope(&f);
        assert_eq!(v["ok"], Value::Bool(false));
        assert_eq!(v["code"], json!(3));
        assert_eq!(v["data"]["expected"], json!("a3f2"));
        assert_eq!(f.exit_code(), 3);
    }

    #[test]
    fn success_envelope_shape() {
        let v = ok_envelope(json!({"n": 1}), Value::Null);
        assert_eq!(v["ok"], Value::Bool(true));
        assert_eq!(v["code"], json!(0));
        assert_eq!(v["data"]["n"], json!(1));
    }

    #[test]
    fn orditex_error_maps_to_same_code() {
        let f: Fail = OrditexError::locked("被占用").into();
        assert_eq!(f.exit_code(), 4);
        assert_eq!(f.slug(), "locked");
    }
}