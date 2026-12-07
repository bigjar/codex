//! Modular Axum HTTP router for the workbench backend.
//!
//! Routes are split by domain into dedicated sub-routers instead of a single
//! manual path-matching function, with structured [`crate::error::AppError`]
//! responses and push-based event streaming via [`crate::events::EventBus`].

mod browser_computer;
mod extract;
mod integrations;
mod memory;
mod middleware;
mod projects;
mod runs;
mod schedules;
mod stream;
mod system;
mod threads;

use crate::Workbench;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{any, post},
};
use std::sync::Arc;

pub use crate::error::AppError as ApiError;
pub(crate) use schedules::next_schedule;
pub use schedules::{schedule_tool, scheduler};
pub use stream::{global_stream, stream};

const DEFAULT_API_BODY_LIMIT: usize = 8_000_000;
const GATEWAY_BODY_LIMIT: usize = 32_000_000;

pub fn router(app: Arc<Workbench>, web: std::path::PathBuf) -> Router {
    let api_routes = Router::new()
        .merge(system::router())
        .merge(threads::router())
        .merge(runs::router())
        .merge(projects::router())
        .merge(browser_computer::router())
        .merge(memory::router())
        .merge(schedules::router())
        .merge(integrations::router())
        .fallback(extract::api_not_found);

    let router = Router::new();
    #[cfg(feature = "app-server")]
    let router = router.route(
        "/kernel-callback/{id}",
        post(crate::runtime::app_server::callback),
    );
    #[cfg(feature = "app-server")]
    let router = router.route(
        "/memory-gateway/{id}/responses",
        post(crate::memory_worker::responses).layer(DefaultBodyLimit::max(GATEWAY_BODY_LIMIT)),
    );

    router
        .route_service(
            "/settings",
            tower_http::services::ServeFile::new(web.join("index.html")),
        )
        .route_service(
            "/settings/{*path}",
            tower_http::services::ServeFile::new(web.join("index.html")),
        )
        .route(
            "/api/remote-relay/{profile}/{generation}/{host}",
            any(crate::remote_hosts::nested::relay),
        )
        .route(
            "/api/remote-relay/{profile}/{generation}/{host}/{*tail}",
            any(crate::remote_hosts::nested::relay),
        )
        .nest("/api", api_routes)
        .route(
            "/gateway/{role}/responses",
            post(crate::gateway::responses).layer(DefaultBodyLimit::max(GATEWAY_BODY_LIMIT)),
        )
        .fallback_service(
            tower_http::services::ServeDir::new(web).append_index_html_on_directories(true),
        )
        .layer(DefaultBodyLimit::max(DEFAULT_API_BODY_LIMIT))
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            middleware::local_origin,
        ))
        .layer(axum::middleware::from_fn(middleware::request_tracing))
        .with_state(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::Value;
    use tower::ServiceExt;

    #[tokio::test]
    async fn api_router_serves_health_global_events_and_structured_errors() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let data = dir.path().join("data");
        let workspace = dir.path().join("workspace");
        let web = dir.path().join("web");
        std::fs::create_dir_all(&workspace)?;
        std::fs::create_dir_all(&web)?;
        let app = Workbench::open(data, workspace)?;
        let router = router(app.clone(), web);

        // Health route works and carries an x-request-id tracing header.
        let res = router
            .clone()
            .oneshot(Request::builder().uri("/api/health").body(Body::empty())?)
            .await?;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().contains_key("x-request-id"));
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 64).await?)?;
        assert_eq!(body["status"], "ok");

        // Diagnostics route exposes live runtime telemetry and echoes custom x-request-id.
        let res = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/diagnostics")
                    .header("x-request-id", "diag-req-001")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers().get("x-request-id").unwrap(), "diag-req-001");
        let diag: Value = serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 64).await?)?;
        assert!(diag["store"]["schema_version"].as_i64().unwrap_or(0) >= 1);
        assert!(diag["store"]["read_ops"].as_u64().unwrap_or(0) >= 1);
        assert_eq!(diag["active_runs"], 0);

        // Unknown route returns structured 404 JSON with `code` and `detail`.
        let res = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/nonexistent-endpoint")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body: Value = serde_json::from_slice(&to_bytes(res.into_body(), 1024 * 64).await?)?;
        assert_eq!(body["code"], "not_found");
        assert!(body["detail"].as_str().unwrap().contains("接口不存在"));

        // Global event push stream emits connected handshake + live domain notice.
        let res = router
            .oneshot(
                Request::builder()
                    .uri("/api/events/stream")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(res.status(), StatusCode::OK);
        app.runtime
            .events
            .publish_domain("threads_changed", Some("t-test"));

        use futures::StreamExt;
        let mut data_stream = res.into_body().into_data_stream();
        let first = data_stream.next().await.unwrap()?;
        let first_json: Value = serde_json::from_slice(&first)?;
        assert_eq!(first_json["kind"], "connected");

        let second = data_stream.next().await.unwrap()?;
        let second_json: Value = serde_json::from_slice(&second)?;
        assert_eq!(second_json["kind"], "threads_changed");
        assert_eq!(second_json["entity_id"], "t-test");
        Ok(())
    }
}
