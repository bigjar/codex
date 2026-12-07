//! Shared Axum extractors, response builders, and path utilities for the API layer.

use crate::error::{AppError, AppResult};
use axum::{
    body::Bytes,
    extract::{FromRequest, Request},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub(crate) fn reply(value: Value) -> Response {
    axum::Json(value).into_response()
}

pub(crate) fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// JSON body extractor that accepts empty request bodies (defaulting to `{}`)
/// and does not require a `Content-Type: application/json` header, preserving
/// compatibility with existing desktop/web callers while still honoring Axum's
/// per-route `DefaultBodyLimit`.
pub(crate) struct OptionalJson(pub Value);

impl<S> FromRequest<S> for OptionalJson
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = Bytes::from_request(req, state).await.map_err(|rejection| {
            let status = rejection.status();
            let text = rejection.body_text();
            if status == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
                AppError::bad_request("length limit exceeded")
            } else {
                AppError::bad_request(text)
            }
        })?;
        if bytes.is_empty() {
            return Ok(Self(json!({})));
        }
        let value = serde_json::from_slice(&bytes)?;
        Ok(Self(value))
    }
}

/// Split and percent-decode a wildcard tail (`{*rest}`) into path segments.
pub(crate) fn decode_tail(rest: Option<&str>) -> AppResult<Vec<String>> {
    let Some(raw) = rest else {
        return Ok(Vec::new());
    };
    let trimmed = raw.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    trimmed
        .split('/')
        .map(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .map(std::borrow::Cow::into_owned)
                .map_err(AppError::from)
        })
        .collect()
}

pub(crate) async fn api_not_found(request: Request) -> AppError {
    let method = request.method().as_str();
    let path = request
        .uri()
        .path()
        .trim_start_matches("/api/")
        .trim_end_matches('/');
    AppError::not_found(format!("接口不存在：{method} {path}"))
}
