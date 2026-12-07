//! System health, host identity, model settings, runtime status, global event stream,
//! composer predictions, and remote host/handoff HTTP routes.

use super::{
    extract::{OptionalJson, decode_tail, reply},
    stream::global_stream,
};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::Method,
    response::Response,
    routing::{any, get, put},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

const HANDOFF_BODY_LIMIT: usize = 16_000_000;

pub(super) fn router() -> Router<Arc<Workbench>> {
    let r = Router::new()
        .route("/health", get(health))
        .route("/diagnostics", get(diagnostics))
        .route("/host-identity", get(host_identity))
        .route("/events/stream", get(events_stream))
        .route(
            "/model-settings",
            get(get_model_settings).put(put_model_settings),
        )
        .route("/model-capabilities", any(model_capabilities_root))
        .route("/model-capabilities/{*rest}", any(model_capabilities_tail))
        .route("/composer-predictions", any(composer_predictions_root))
        .route(
            "/composer-predictions/{*rest}",
            any(composer_predictions_tail),
        )
        .route("/remote-hosts", any(remote_hosts_root))
        .route("/remote-hosts/{*rest}", any(remote_hosts_tail))
        .route(
            "/remote-bootstrap/model-settings",
            get(remote_bootstrap_model_settings).post(remote_bootstrap_model_settings),
        )
        .route("/runtime/sidebar", get(get_sidebar).put(put_sidebar))
        .route("/runtime/attention", get(get_attention))
        .route(
            "/runtime/media-settings",
            get(media_settings).put(media_settings),
        )
        .route("/runtime/options", get(runtime_options))
        .route("/runtime/activity", get(runtime_activity))
        .route("/runtime/voice-targets", get(voice_targets))
        .route("/runtime/voice-lease", get(voice_lease).post(voice_lease))
        .route("/runtime/profiles", put(put_profiles));

    #[cfg(feature = "app-server")]
    let r = r
        .route(
            "/remote-handoff",
            any(remote_handoff_root).layer(DefaultBodyLimit::max(HANDOFF_BODY_LIMIT)),
        )
        .route(
            "/remote-handoff/{*rest}",
            any(remote_handoff_tail).layer(DefaultBodyLimit::max(HANDOFF_BODY_LIMIT)),
        );

    r
}

async fn health(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(json!({
        "status": "ok",
        "graph": "codex_app_server",
        "kernel": {
            "embedded": false,
            "app_server": cfg!(feature = "app-server"),
            "transport": "stdio"
        },
        "model": app.model.lock().await.public(),
        "js_runtime": app.runtime.js.status(),
        "node_repl": app.runtime.node_repl.status(),
        "execution_modes": ["native", "ptc"],
        "permissions": ["read-only", "workspace-write", "full-access"],
        "memory": {
            "configured": true,
            "checkpointer": "Codex + SQLite"
        }
    })))
}

async fn diagnostics(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    use codex_workbench_types::contracts::{
        DiagnosticsResponseDto, EventBusDiagnosticsDto, InspectPoolDiagnosticsDto,
        StoreDiagnosticsDto,
    };

    let active_runs = app.runtime.active.lock().await.len();
    let event_bus = app.runtime.events.metrics();
    let store_metrics = app.store.metrics();
    let schema_version = app.store.schema_version()?;
    #[cfg(feature = "app-server")]
    let inspect_pool = {
        let m = app.runtime.inspect_pool.metrics();
        Some(InspectPoolDiagnosticsDto {
            hits: m.hits,
            misses: m.misses,
            invalidations: m.invalidations,
            warm: m.warm,
        })
    };
    #[cfg(not(feature = "app-server"))]
    let inspect_pool = None;

    let payload = DiagnosticsResponseDto {
        uptime_secs: app.started_at.elapsed().as_secs(),
        active_runs,
        event_bus: EventBusDiagnosticsDto {
            published_global_events: event_bus.published_global_events,
            published_run_events: event_bus.published_run_events,
            active_run_channels: event_bus.active_run_channels,
            global_subscribers: event_bus.global_subscribers,
        },
        store: StoreDiagnosticsDto {
            schema_version,
            reader_pool_size: store_metrics.reader_pool_size,
            read_ops: store_metrics.read_ops,
            write_ops: store_metrics.write_ops,
            slow_writes: store_metrics.slow_writes,
        },
        inspect_pool,
    };
    Ok(reply(serde_json::to_value(payload)?))
}

async fn host_identity(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(crate::navigation::host_identity(&app)?))
}

async fn events_stream(State(app): State<Arc<Workbench>>) -> Response {
    global_stream(app)
}

async fn get_model_settings(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(app.model.lock().await.public()))
}

async fn put_model_settings(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if app.store.busy()? {
        return Err(AppError::conflict("请等待运行结束后修改模型配置"));
    }
    #[cfg(feature = "app-server")]
    {
        app.memory_worker.stop("修改模型配置").await?;
        app.runtime.inspect_pool.invalidate();
    }
    let mut current = app.model.lock().await;
    let next = current.updated(body)?;
    next.save(&app.data)?;
    *current = next;
    Ok(reply(current.public()))
}

async fn model_capabilities_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::model_capabilities::handle(app, method.as_str(), &[], body).await?,
    ))
}

async fn model_capabilities_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::model_capabilities::handle(app, method.as_str(), &refs, body).await?,
    ))
}

async fn composer_predictions_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let payload = if method == Method::GET {
        serde_json::to_value(&query)?
    } else {
        body
    };
    Ok(reply(
        crate::composer_predictions::handle(app, method.as_str(), &[], payload).await?,
    ))
}

async fn composer_predictions_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    let payload = if method == Method::GET {
        serde_json::to_value(&query)?
    } else {
        body
    };
    Ok(reply(
        crate::composer_predictions::handle(app, method.as_str(), &refs, payload).await?,
    ))
}

async fn remote_hosts_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::remote_hosts::handle(app, method.as_str(), &[], body).await?,
    ))
}

async fn remote_hosts_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::remote_hosts::handle(app, method.as_str(), &refs, body).await?,
    ))
}

async fn remote_bootstrap_model_settings(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::remote_hosts::bootstrap_model_settings(app, method.as_str(), &body).await?,
    ))
}

#[cfg(feature = "app-server")]
async fn remote_handoff_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::workflows::remote::receive(app, method.as_str(), &[], body)
            .await?,
    ))
}

#[cfg(feature = "app-server")]
async fn remote_handoff_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::runtime::app_server::workflows::remote::receive(app, method.as_str(), &refs, body)
            .await?,
    ))
}

async fn get_sidebar(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(crate::navigation::sidebar(&app)?))
}

async fn put_sidebar(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    Ok(reply(crate::navigation::save_sidebar(&app, &body)?))
}

async fn get_attention(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(crate::navigation::attention(&app)?))
}

async fn media_settings(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::media::settings(&app, method.as_str(), &body).await?,
    ))
}

async fn runtime_options(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    let catalog = app
        .model
        .lock()
        .await
        .catalog()?
        .iter()
        .map(crate::config::ModelSettings::public)
        .collect::<Vec<_>>();
    let model = app.model.lock().await.public();
    let mut profiles = app.store.entity("config", "profiles")?.unwrap_or(json!({}));
    if let Some(profiles) = profiles.as_object_mut() {
        profiles.retain(|role, _| matches!(role.as_str(), "main" | "review"));
    }
    let roles: Value = ["main", "review"]
        .into_iter()
        .map(|role| {
            (
                role.to_string(),
                json!({
                    "model": profiles[role]["model"]
                        .as_str()
                        .unwrap_or(model["model"].as_str().unwrap_or(""))
                }),
            )
        })
        .collect();
    Ok(reply(json!({
        "workspaces": app
            .store
            .entities("project")?
            .iter()
            .map(|p| json!({"id": p["id"], "path": p["path"]}))
            .collect::<Vec<_>>(),
        "profiles": profiles,
        "models": {"roles": roles, "catalog": catalog}
    })))
}

async fn runtime_activity(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(app.store.activity()?))
}

async fn voice_targets(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(
        crate::media::voice_targets::read(&app, &query).await?,
    ))
}

async fn voice_lease(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::media::voice_lease::handle(&app, method.as_str(), &body).await?,
    ))
}

async fn put_profiles(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if app.store.busy()? {
        return Err(AppError::conflict("请等待运行结束"));
    }
    let Some(obj) = body.as_object() else {
        return Err(AppError::bad_request("配置必须为对象"));
    };
    if !obj.keys().all(|k| matches!(k.as_str(), "main" | "review")) {
        return Err(AppError::bad_request("角色配置无效"));
    }
    if !obj.values().all(|v| {
        v.as_object()
            .is_some_and(|o| o.keys().all(|k| k == "model"))
            && v.get("model").is_none_or(|m| {
                m.as_str()
                    .is_some_and(|s| s.len() <= 200 && !s.chars().any(char::is_control))
            })
    }) {
        return Err(AppError::bad_request("角色模型配置无效"));
    }
    app.store.put("config", "profiles", body)?;
    Ok(reply(json!({"saved": true})))
}
