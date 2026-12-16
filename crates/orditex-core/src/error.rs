//! 错误码与统一错误类型（契约：退出码即错误码，见 docs/contracts/04-错误码.md）
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ErrCode {
    Ok = 0,
    General = 1,
    NotFound = 2,
    HashMismatch = 3,
    Locked = 4,
    PermissionDenied = 5,
    UnsupportedFormat = 6,
    Conflict = 7,
    OutOfRange = 8,
    ReadOnly = 9,
}

impl ErrCode {
    pub fn exit_code(self) -> i32 { self as i32 }

    pub fn slug(self) -> &'static str {
        match self {
            ErrCode::Ok => "ok",
            ErrCode::General => "general",
            ErrCode::NotFound => "not_found",
            ErrCode::HashMismatch => "hash_mismatch",
            ErrCode::Locked => "locked",
            ErrCode::PermissionDenied => "permission_denied",
            ErrCode::UnsupportedFormat => "unsupported_format",
            ErrCode::Conflict => "conflict",
            ErrCode::OutOfRange => "out_of_range",
            ErrCode::ReadOnly => "read_only",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OrditexError {
    pub code: ErrCode,
    pub message: String,
}

impl OrditexError {
    pub fn new(code: ErrCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn general(m: impl Into<String>) -> Self { Self::new(ErrCode::General, m) }
    pub fn not_found(m: impl Into<String>) -> Self { Self::new(ErrCode::NotFound, m) }
    pub fn hash_mismatch(m: impl Into<String>) -> Self { Self::new(ErrCode::HashMismatch, m) }
    pub fn locked(m: impl Into<String>) -> Self { Self::new(ErrCode::Locked, m) }
    pub fn permission(m: impl Into<String>) -> Self { Self::new(ErrCode::PermissionDenied, m) }
    pub fn unsupported(m: impl Into<String>) -> Self { Self::new(ErrCode::UnsupportedFormat, m) }
    pub fn conflict(m: impl Into<String>) -> Self { Self::new(ErrCode::Conflict, m) }
    pub fn out_of_range(m: impl Into<String>) -> Self { Self::new(ErrCode::OutOfRange, m) }
    pub fn read_only(m: impl Into<String>) -> Self { Self::new(ErrCode::ReadOnly, m) }
    pub fn exit_code(&self) -> i32 { self.code.exit_code() }
}

impl fmt::Display for OrditexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code.slug(), self.message)
    }
}

impl std::error::Error for OrditexError {}

pub type Result<T> = std::result::Result<T, OrditexError>;
