//! Local origin, desktop token, and remote host identity security middleware.

use crate::{Workbench, error::AppError};
use axum::{
    body::{Body, HttpBody},
    extract::State,
    http::{HeaderName, HeaderValue, Request, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{sync::Arc, time::Instant};
use tracing::Instrument;
use uuid::Uuid;

const SLOW_REQUEST_MS: u128 = 1_000;
const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

pub(crate) async fn request_tracing(request: Request<Body>, next: Next) -> Response {
    let request_id = request
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && s.is_ascii())
        .map(str::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let method = request.method().to_string();
    let path = request.uri().path().to_owned();
    let is_stream = path.ends_with("/stream");
    let started = Instant::now();
    let span = tracing::info_span!(
        "http_request",
        request_id = %request_id,
        method = %method,
        path = %path
    );
    let mut response = next.run(request).instrument(span).await;
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        response.headers_mut().insert(REQUEST_ID_HEADER, value);
    }
    let status = response.status().as_u16();
    let elapsed_ms = started.elapsed().as_millis();
    if status >= 500 {
        tracing::error!(request_id = %request_id, method = %method, path = %path, status, elapsed_ms, "http request failed");
    } else if !is_stream && elapsed_ms >= SLOW_REQUEST_MS {
        tracing::warn!(request_id = %request_id, method = %method, path = %path, status, elapsed_ms, "slow http request");
    } else {
        tracing::debug!(request_id = %request_id, method = %method, path = %path, status, elapsed_ms, "http request completed");
    }
    response
}

fn api_body_limit(path: &str) -> Option<usize> {
    let sub = path.strip_prefix("/api/")?.trim_end_matches('/');
    if sub.starts_with("remote-relay/") || sub == "remote-relay" {
        return None;
    }
    if sub.starts_with("remote-handoff/") || sub.contains("/remote-handoff/") {
        Some(16_000_000)
    } else if sub.ends_with("/dev/media/transcribe") || sub.ends_with("/dev/dictation") {
        Some(14_000_000)
    } else {
        Some(8_000_000)
    }
}

pub(crate) async fn local_origin(
    State(app): State<Arc<Workbench>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if let Some(expected) = request.headers().get("x-workbench-expected-host-id") {
        match crate::navigation::host_identity(&app) {
            Ok(identity) if expected.to_str().ok() == identity["host_id"].as_str() => {}
            _ => {
                return (
                    StatusCode::CONFLICT,
                    axum::Json(json!({"detail":"远端主机身份变化，请重新核对连接"})),
                )
                    .into_response();
            }
        }
    }
    if request.uri().path().starts_with("/api/")
        && let Some(expected) = app.desktop_token.get()
    {
        let provided = request
            .headers()
            .get("x-workbench-desktop-token")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        let matches = provided.len() == expected.len()
            && provided
                .bytes()
                .zip(expected.bytes())
                .fold(0u8, |difference, (a, b)| difference | (a ^ b))
                == 0;
        if !matches {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(json!({"detail":"请从桌面客户端访问"})),
            )
                .into_response();
        }
    }
    let address = app.runtime.address.lock().await.clone();
    if !address.is_empty() {
        let port = address.rsplit(':').next().unwrap_or("");
        let mut allowed = vec![
            address.clone(),
            format!("localhost:{port}"),
            "127.0.0.1:5175".into(),
            "localhost:5175".into(),
        ];
        if app.desktop_token.get().is_some()
            && let Some(origin) = &app.public_origin
        {
            let authority = origin[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
            allowed.push(authority);
        }
        let host = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok());
        let origin = request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok());
        if host.is_some_and(|h| !allowed.iter().any(|a| a == h))
            || origin.is_some_and(|o| {
                !allowed.iter().any(|a| o == format!("http://{a}"))
                    && !app.public_origin.as_ref().is_some_and(|u| {
                        app.desktop_token.get().is_some() && o == u.as_str().trim_end_matches('/')
                    })
            })
        {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(json!({"detail":"请从本机工作台页面访问"})),
            )
                .into_response();
        }
    }
    if let Some(limit) = api_body_limit(request.uri().path()) {
        let declared_len = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok());
        let hint_len = usize::try_from(request.body().size_hint().lower()).unwrap_or(usize::MAX);
        if declared_len.is_some_and(|n| n > limit) || hint_len > limit {
            return AppError::bad_request("length limit exceeded").into_response();
        }
    }
    next.run(request).await
}
