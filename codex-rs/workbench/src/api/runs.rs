//! Run lifecycle, event streams, async hook jobs, approvals, questions, and MCP elicitations.

use super::{
    extract::{OptionalJson, reply},
    stream::stream,
};
use crate::{
    Workbench,
    error::{AppError, AppResult},
    types::RunRequest,
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::Method,
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/runs/stream", post(start_run_stream))
        .route("/runs", get(list_runs))
        .route("/runs/{id}", get(get_run))
        .route("/runs/{id}/events", get(run_events))
        .route("/runs/{id}/hook-jobs/{job}/context", post(hook_job_context))
        .route("/runs/{id}/hook-jobs/{job}/cancel", post(hook_job_cancel))
        .route("/runs/{id}/cancel", post(cancel_run))
        .route("/runs/{id}/resume", post(resume_run))
        .route("/approvals/{id}", post(resolve_approval))
        .route("/questions/{id}", post(resolve_question))
        .route(
            "/elicitations/{id}",
            get(handle_elicitation)
                .post(handle_elicitation)
                .patch(handle_elicitation),
        )
}

async fn start_run_stream(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let request: RunRequest = serde_json::from_value(body)?;
    let rid = app.start_run(request, None).await?;
    app.runtime
        .events
        .publish_domain("runs_changed", Some(&rid));
    let mut response = stream(app, &rid, -1);
    response.headers_mut().insert(
        "x-workbench-run-id",
        axum::http::HeaderValue::from_str(&rid)?,
    );
    Ok(response)
}

async fn list_runs(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    if let Some(thread) = query.get("thread_id")
        && app.store.entity("thread", thread)?.is_none()
    {
        return Err(AppError::not_found("聊天不存在"));
    }
    let runs = app
        .store
        .runs(query.get("thread_id").map(String::as_str))?
        .into_iter()
        .map(|mut r| {
            r["usage"] = json!(r["usage"].to_string());
            r
        })
        .collect::<Vec<_>>();
    Ok(reply(json!({"runs": runs})))
}

async fn get_run(State(app): State<Arc<Workbench>>, Path(id): Path<String>) -> AppResult<Response> {
    let mut run = app.store.run(&id)?;
    run["hook_phases"] = json!(
        app.store
            .entities("plugin_hook_phase")?
            .into_iter()
            .filter(|p| p["run_id"] == id)
            .collect::<Vec<_>>()
    );
    run["model_hooks"] = json!(
        app.store
            .entities("plugin_hook_model")?
            .into_iter()
            .filter(|r| r["run_id"] == id)
            .collect::<Vec<_>>()
    );
    run["async_hooks"] = json!(
        app.store
            .entities("plugin_hook_async")?
            .into_iter()
            .filter(|p| p["run_id"] == id)
            .collect::<Vec<_>>()
    );
    run["interactions"] = json!(
        app.store
            .entities("interaction")?
            .into_iter()
            .filter(|i| i["run_id"] == id && i["status"] == "pending")
            .collect::<Vec<_>>()
    );
    Ok(reply(run))
}

async fn run_events(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    app.store.run(&id)?;
    let after = query
        .get("after")
        .and_then(|v| v.parse().ok())
        .unwrap_or(-1);
    Ok(stream(app, &id, after))
}

async fn hook_job_context(
    State(app): State<Arc<Workbench>>,
    Path((id, job)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(crate::plugin_hooks::asynchronous::prepare_context(
        &app, &id, &job, &body,
    )?))
}

async fn hook_job_cancel(
    State(app): State<Arc<Workbench>>,
    Path((id, job)): Path<(String, String)>,
) -> AppResult<Response> {
    app.store.run(&id)?;
    Ok(reply(
        crate::plugin_hooks::asynchronous::cancel(&app, &id, &job).await?,
    ))
}

async fn cancel_run(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    app.cancel_run(&id).await?;
    Ok(reply(json!({"cancelled": true})))
}

async fn resume_run(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let rid = app.resume_run(&id, body["budget_tokens"].as_u64()).await?;
    app.runtime
        .events
        .publish_domain("runs_changed", Some(&rid));
    Ok(reply(json!({"run_id": rid})))
}

async fn resolve_approval(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    resolve_interaction(app, &id, false, body).await
}

async fn resolve_question(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    resolve_interaction(app, &id, true, body).await
}

async fn resolve_interaction(
    app: Arc<Workbench>,
    id: &str,
    question: bool,
    body: Value,
) -> AppResult<Response> {
    let interaction = app
        .store
        .entity("interaction", id)?
        .filter(|v| v["status"] == "pending")
        .ok_or_else(|| AppError::not_found("交互不存在或已结束"))?;
    let expected_kind = if question {
        "user_question"
    } else {
        "approval_request"
    };
    if interaction["kind"] != expected_kind {
        return Err(AppError::bad_request("交互类型不匹配"));
    }
    if question {
        crate::interaction_tools::response(&interaction["payload"]["questions"], &body)?;
    } else {
        crate::permissions::validate_response(&interaction, &body)?;
    }
    let sender = app
        .runtime
        .interactions
        .lock()
        .await
        .remove(id)
        .ok_or_else(|| AppError::bad_request("交互已中断，请恢复任务"))?;
    sender
        .send(body)
        .map_err(|_| AppError::bad_request("交互已结束"))?;
    app.runtime
        .events
        .publish_domain("attention_changed", Some(id));
    Ok(reply(json!({"resolved": true})))
}

async fn handle_elicitation(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let method_str = method.as_str();
    let scope = if method_str == "GET" {
        json!({"run_id": query.get("run_id"), "thread_id": query.get("thread_id")})
    } else {
        body
    };
    Ok(reply(
        crate::mcp_elicitation::handle(&app, method_str, &id, &scope).await?,
    ))
}
