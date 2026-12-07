//! Structured HTTP and domain error types for the workbench backend.
//!
//! Handlers and domain modules should prefer returning [`AppError`] directly (or
//! wrapping it inside `anyhow::Error` via `.into()`) instead of relying on prose
//! matching. Unmigrated `anyhow::Error` values from legacy submodules are mapped
//! through a single explicit compatibility boundary in [`AppError::from_anyhow`].

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::fmt;

pub type AppResult<T> = std::result::Result<T, AppError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    PayloadTooLarge(String),
    Internal(String),
}

impl AppError {
    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::BadRequest(detail.into())
    }

    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::Unauthorized(detail.into())
    }

    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::Forbidden(detail.into())
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::NotFound(detail.into())
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::Conflict(detail.into())
    }

    pub fn payload_too_large(detail: impl Into<String>) -> Self {
        Self::PayloadTooLarge(detail.into())
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::Internal(detail.into())
    }

    pub fn status(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Self::Forbidden(_) => StatusCode::FORBIDDEN,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::PayloadTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "bad_request",
            Self::Unauthorized(_) => "unauthorized",
            Self::Forbidden(_) => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::PayloadTooLarge(_) => "payload_too_large",
            Self::Internal(_) => "internal_error",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            Self::BadRequest(msg)
            | Self::Unauthorized(msg)
            | Self::Forbidden(msg)
            | Self::NotFound(msg)
            | Self::Conflict(msg)
            | Self::PayloadTooLarge(msg)
            | Self::Internal(msg) => msg,
        }
    }

    /// Convert an `anyhow::Error` into a structured [`AppError`].
    ///
    /// 1. If any error in the cause chain is already a typed [`AppError`], preserve it.
    /// 2. Otherwise fall back to the legacy compatibility classifier for unmigrated
    ///    submodules that still return untyped `anyhow` messages.
    pub fn from_anyhow(error: anyhow::Error) -> Self {
        for cause in error.chain() {
            if let Some(app_error) = cause.downcast_ref::<Self>() {
                return app_error.clone();
            }
        }
        classify_legacy_anyhow(&error)
    }
}

/// Legacy compatibility bridge for submodules not yet migrated to typed [`AppError`].
fn classify_legacy_anyhow(error: &anyhow::Error) -> AppError {
    let text = error.to_string();
    if text.contains("正在运行")
        || text.contains("已有运行")
        || text.contains("请等待")
        || text.contains("草稿版本冲突")
        || text.contains("队列版本")
        || text.contains("侧栏版本冲突")
        || text.contains("读态版本冲突")
        || text.contains("删除预览已变化")
        || text.contains("项目移动预览已变化")
    {
        AppError::Conflict(text)
    } else if text.contains("不存在") {
        AppError::NotFound(text)
    } else {
        AppError::BadRequest(text)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.detail())
    }
}

impl std::error::Error for AppError {}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (
            self.status(),
            axum::Json(json!({
                "detail": self.detail(),
                "code": self.code(),
            })),
        )
            .into_response()
    }
}

impl From<anyhow::Error> for AppError {
    fn from(error: anyhow::Error) -> Self {
        Self::from_anyhow(error)
    }
}

impl From<reqwest::Error> for AppError {
    fn from(error: reqwest::Error) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<axum::Error> for AppError {
    fn from(error: axum::Error) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<std::num::ParseIntError> for AppError {
    fn from(error: std::num::ParseIntError) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<std::str::Utf8Error> for AppError {
    fn from(error: std::str::Utf8Error) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<tokio::sync::AcquireError> for AppError {
    fn from(error: tokio::sync::AcquireError) -> Self {
        Self::Internal(error.to_string())
    }
}

impl From<axum::http::header::InvalidHeaderValue> for AppError {
    fn from(error: axum::http::header::InvalidHeaderValue) -> Self {
        Self::Internal(error.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self::BadRequest(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_app_error_survives_anyhow_context_chain() {
        let err: anyhow::Error = AppError::conflict("custom lock held").into();
        let wrapped = err.context("outer operation failed");
        let converted = AppError::from(wrapped);
        assert_eq!(converted.status(), StatusCode::CONFLICT);
        assert_eq!(converted.code(), "conflict");
        assert_eq!(converted.detail(), "custom lock held");
    }

    #[test]
    fn typed_not_found_does_not_require_chinese_prose() {
        let err: anyhow::Error = AppError::not_found("missing resource").into();
        let converted = AppError::from(err);
        assert_eq!(converted.status(), StatusCode::NOT_FOUND);
        assert_eq!(converted.code(), "not_found");
    }

    #[test]
    fn legacy_anyhow_compatibility_preserved() {
        assert_eq!(
            AppError::from(anyhow::anyhow!("草稿版本冲突")).status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            AppError::from(anyhow::anyhow!("会话不存在")).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            AppError::from(anyhow::anyhow!("参数无效")).status(),
            StatusCode::BAD_REQUEST
        );
    }
}
