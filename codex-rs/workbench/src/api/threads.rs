//! Thread CRUD, search, sessions, read-state, move/delete workflows, permissions, and queued inputs.

use super::extract::{OptionalJson, decode_tail, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::Method,
    response::Response,
    routing::{any, get, patch, post},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

const HANDOFF_BODY_LIMIT: usize = 16_000_000;

pub(super) fn router() -> Router<Arc<Workbench>> {
    let r = Router::new()
        .route("/threads", get(list_threads).post(create_thread))
        .route("/threads/search", get(search_threads))
        .route("/threads/{id}", get(get_thread).delete(delete_thread))
        .route(
            "/threads/{id}/permissions",
            get(thread_permissions).delete(thread_permissions),
        )
        .route("/threads/{id}/inputs", any(thread_inputs_root))
        .route("/threads/{id}/inputs/{*rest}", any(thread_inputs_tail))
        .route("/runtime/threads/{id}", patch(patch_runtime_thread));

    #[cfg(feature = "app-server")]
    let r = r
        .route("/runtime/sessions", get(list_sessions))
        .route("/threads/{id}/session", get(read_session))
        .route(
            "/threads/{id}/read-state",
            get(get_read_state).post(update_read_state),
        )
        .route("/threads/{id}/project/preview", post(move_preview))
        .route("/threads/{id}/project", post(move_project))
        .route("/threads/{id}/project/operations/{op}", get(move_operation))
        .route("/threads/{id}/delete/preview", post(delete_preview))
        .route(
            "/threads/{id}/delete/operations/{operation}",
            get(delete_operation),
        )
        .route("/threads/{id}/workflow", any(thread_workflow_root))
        .route("/threads/{id}/workflow/{*rest}", any(thread_workflow_tail))
        .route(
            "/threads/{id}/remote-handoff",
            any(thread_remote_handoff_root).layer(DefaultBodyLimit::max(HANDOFF_BODY_LIMIT)),
        )
        .route(
            "/threads/{id}/remote-handoff/{*rest}",
            any(thread_remote_handoff_tail).layer(DefaultBodyLimit::max(HANDOFF_BODY_LIMIT)),
        );

    r
}

async fn create_thread(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let project = body["workspace_id"].as_str().unwrap_or("default");
    let scope = crate::workspace::Scope::resolve(&app, project, "")?;
    crate::workspace::project_roots::check_reviewed_scope(&app, &scope, &body)?;
    let id = body["id"]
        .as_str()
        .filter(|id| crate::types::valid_id(id))
        .ok_or_else(|| AppError::bad_request("聊天标识无效"))?;
    if app.store.entity("deleted_thread", id)?.is_some() {
        return Err(AppError::not_found("聊天已永久删除，不存在可恢复的会话"));
    }
    if let Some(thread) = app.store.entity("thread", id)? {
        if thread["workspace_id"] != project {
            return Err(AppError::bad_request("聊天已绑定其他项目"));
        }
        return Ok(reply(thread));
    }
    let thread = json!({
        "id": id,
        "title": "新聊天",
        "pending_title": true,
        "workspace_id": scope.project,
        "isolation": "shared",
        "created_at": crate::types::now(),
        "updated_at": crate::types::now(),
        "pinned": false,
        "archived": false
    });
    app.store.put("thread", id, thread.clone())?;
    app.runtime
        .events
        .publish_domain("threads_changed", Some(id));
    Ok(reply(thread))
}

async fn search_threads(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let limit = query
        .get("limit")
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(50);
    Ok(reply(crate::navigation::search(
        &app,
        query.get("q").map(String::as_str).unwrap_or(""),
        limit,
    )?))
}

async fn list_threads(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    #[cfg(feature = "app-server")]
    let _gate = app.configuration_gate.acquire().await?;
    let mut threads = app
        .store
        .entities("thread")?
        .into_iter()
        .filter(|t| t["role"].is_null())
        .collect::<Vec<_>>();
    threads.sort_by(|a, b| {
        b["updated_at"]
            .as_str()
            .unwrap_or("")
            .cmp(a["updated_at"].as_str().unwrap_or(""))
    });
    let runs = app.store.active_runs()?;
    #[cfg(feature = "app-server")]
    crate::runtime::app_server::lifecycle::refresh_read_states(
        &app,
        &threads
            .iter()
            .filter_map(|t| t["id"].as_str().map(str::to_owned))
            .collect::<Vec<_>>(),
        false,
    )
    .await?;
    for thread in &mut threads {
        #[cfg(feature = "app-server")]
        {
            thread["read_state"] = crate::runtime::app_server::lifecycle::read_state(
                &app,
                thread["id"].as_str().unwrap_or(""),
            )?["read_state"]
                .clone();
            thread["kernel_session"] = crate::runtime::app_server::sessions::cached(
                &app,
                thread["id"].as_str().unwrap_or(""),
            )?;
        }
        if let Some(run) = runs.iter().find(|run| {
            run["thread_id"] == thread["id"]
                && matches!(run["status"].as_str(), Some("running" | "waiting"))
        }) {
            thread["active_run"] = json!({"id": run["id"], "status": run["status"]});
        }
    }
    Ok(reply(json!({"threads": threads})))
}

async fn get_thread(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    #[cfg(feature = "app-server")]
    let thread = {
        let _gate = app.configuration_gate.acquire().await?;
        let mut thread = app
            .store
            .entity("thread", &id)?
            .ok_or_else(|| AppError::not_found("会话不存在"))?;
        crate::runtime::app_server::lifecycle::refresh_read_states(
            &app,
            std::slice::from_ref(&id),
            false,
        )
        .await?;
        thread["read_state"] =
            crate::runtime::app_server::lifecycle::read_state(&app, &id)?["read_state"].clone();
        thread
    };
    #[cfg(not(feature = "app-server"))]
    let thread = app
        .store
        .entity("thread", &id)?
        .ok_or_else(|| AppError::not_found("会话不存在"))?;

    let mut messages = app.store.conversation_messages(&id)?;
    let run_ids: Vec<String> = {
        let mut seen = std::collections::HashSet::new();
        messages
            .iter()
            .filter_map(|m| m["run_id"].as_str())
            .filter(|rid| !rid.is_empty() && seen.insert((*rid).to_owned()))
            .map(str::to_owned)
            .collect()
    };
    let assistant_run_ids: Vec<String> = {
        let mut seen = std::collections::HashSet::new();
        messages
            .iter()
            .filter(|m| m["role"] == "assistant")
            .filter_map(|m| m["run_id"].as_str())
            .filter(|rid| !rid.is_empty() && seen.insert((*rid).to_owned()))
            .map(str::to_owned)
            .collect()
    };
    let runs_map = app.store.runs_by_ids(&run_ids)?;
    let deliveries_map = app
        .store
        .entities_by_ids("run_delivery", &assistant_run_ids)?;
    let events_map = app.store.events_by_run_ids(&assistant_run_ids)?;

    for message in &mut messages {
        let rid = message["run_id"].as_str().unwrap_or("").to_owned();
        if message["role"] == "user" {
            let run = runs_map
                .get(&rid)
                .ok_or_else(|| AppError::not_found("运行记录不存在"))?;
            message["attachments"] = run["request"]["attachments"].clone();
        } else if message["role"] == "assistant" {
            let run = runs_map
                .get(&rid)
                .ok_or_else(|| AppError::not_found("运行记录不存在"))?;
            let elapsed =
                chrono::DateTime::parse_from_rfc3339(run["updated_at"].as_str().unwrap_or(""))
                    .map_err(|e| AppError::internal(e.to_string()))?
                    - chrono::DateTime::parse_from_rfc3339(
                        run["created_at"].as_str().unwrap_or(""),
                    )
                    .map_err(|e| AppError::internal(e.to_string()))?;
            let delivery = deliveries_map.get(&rid).cloned().unwrap_or(Value::Null);
            let run_events = events_map.get(&rid).cloned().unwrap_or_default();
            message["elapsed_ms"] = json!(elapsed.num_milliseconds().max(0));
            message["delivery"] = delivery;
            message["run_trace"] = json!({
                "events": run_events,
                "notes": [],
                "tools": [],
                "outputs": []
            });
        }
    }
    if let Some(imported) = app.store.entity("imported_transcript", &id)? {
        let mut prefix = imported["messages"].as_array().cloned().unwrap_or_default();
        for (index, message) in prefix.iter_mut().enumerate() {
            message["id"] = json!(-1 - (index as i64));
            message["run_id"] = Value::Null;
            message["imported"] = json!(true);
        }
        prefix.append(&mut messages);
        messages = prefix;
    }
    let latest = app.store.runs(Some(&id))?.into_iter().next();
    let active = latest
        .as_ref()
        .filter(|run| matches!(run["status"].as_str(), Some("running" | "waiting")))
        .cloned();
    if let Some(run) = &active {
        messages.retain(|message| message["run_id"] != run["id"] || message["role"] != "assistant");
    }
    #[cfg(feature = "app-server")]
    let native = crate::runtime::app_server::sessions::cached(&app, &id)?;
    #[cfg(feature = "app-server")]
    let mut options = crate::runtime::app_server::workflows::options(&app, &id, latest.as_ref())?;
    #[cfg(not(feature = "app-server"))]
    let native = Value::Null;
    #[cfg(not(feature = "app-server"))]
    let mut options = latest
        .as_ref()
        .map(|r| r["request"].clone())
        .unwrap_or(Value::Null);
    if let Some(options) = options.as_object_mut() {
        options.remove("operation");
        // A reviewed directory fence belongs to one submission, not
        // reusable chat defaults after a handoff or directory change.
        options.remove("expected_workspace");
        options.remove("expected_project_fingerprint");
    }
    Ok(reply(json!({
        "kernel_session": native,
        "thread": thread,
        "messages": messages,
        "active_run": active,
        "run_options": options,
        "memory": {
            "summary_count": 0,
            "context_messages": messages.len()
        }
    })))
}

async fn delete_thread(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    #[cfg(feature = "app-server")]
    {
        let value =
            crate::runtime::app_server::lifecycle::delete_thread(app.clone(), &id, body).await?;
        app.runtime
            .events
            .publish_domain("threads_changed", Some(&id));
        Ok(reply(value))
    }
    #[cfg(not(feature = "app-server"))]
    {
        let _ = (app, id, body);
        Err(AppError::not_found("接口不存在"))
    }
}

async fn thread_permissions(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
) -> AppResult<Response> {
    app.store
        .entity("thread", &id)?
        .ok_or_else(|| AppError::not_found("聊天不存在"))?;
    if method == Method::DELETE {
        app.runtime.permissions.revoke(&id)?;
        app.store.put(
            "permission_revocation",
            &crate::types::id("revocation"),
            json!({"thread_id": id, "at": crate::types::now()}),
        )?;
        app.runtime
            .events
            .publish_domain("attention_changed", Some(&id));
    }
    Ok(reply(app.runtime.permissions.list(&id)?))
}

async fn thread_inputs_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::messaging::handle(app, &id, method.as_str(), &[], body).await?,
    ))
}

async fn thread_inputs_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::messaging::handle(app, &id, method.as_str(), &refs, body).await?,
    ))
}

async fn patch_runtime_thread(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    #[cfg(feature = "app-server")]
    {
        let value = crate::runtime::app_server::lifecycle::update(app.clone(), &id, body).await?;
        app.runtime
            .events
            .publish_domain("threads_changed", Some(&id));
        Ok(reply(value))
    }
    #[cfg(not(feature = "app-server"))]
    {
        let mut t = app
            .store
            .entity("thread", &id)?
            .ok_or_else(|| AppError::not_found("会话不存在"))?;
        if app
            .store
            .runs(Some(&id))?
            .iter()
            .any(|r| matches!(r["status"].as_str(), Some("running" | "waiting")))
        {
            return Err(AppError::conflict("请等待会话运行结束"));
        }
        for key in ["pinned", "archived"] {
            if let Some(v) = body.get(key) {
                t[key] = v.clone();
            }
        }
        app.store.put("thread", &id, t)?;
        app.runtime
            .events
            .publish_domain("threads_changed", Some(&id));
        Ok(reply(json!({"saved": true})))
    }
}

#[cfg(feature = "app-server")]
async fn list_sessions(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let limit = query
        .get("limit")
        .map(|v| v.parse::<u32>())
        .transpose()?
        .unwrap_or(50);
    Ok(reply(
        crate::runtime::app_server::sessions::list(
            &app,
            query.get("cursor").cloned(),
            limit,
            query.get("archived").is_some_and(|v| v == "true"),
        )
        .await?,
    ))
}

#[cfg(feature = "app-server")]
async fn read_session(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let limit = query
        .get("limit")
        .map(|v| v.parse::<u32>())
        .transpose()?
        .unwrap_or(20);
    Ok(reply(
        crate::runtime::app_server::sessions::read(&app, &id, query.get("cursor").cloned(), limit)
            .await?,
    ))
}

#[cfg(feature = "app-server")]
async fn get_read_state(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if app.store.entity("thread", &id)?.is_none() {
        return Err(AppError::not_found("聊天不存在"));
    }
    crate::runtime::app_server::lifecycle::refresh_read_states(
        &app,
        std::slice::from_ref(&id),
        true,
    )
    .await?;
    Ok(reply(crate::runtime::app_server::lifecycle::read_state(
        &app, &id,
    )?))
}

#[cfg(feature = "app-server")]
async fn update_read_state(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let value =
        crate::runtime::app_server::lifecycle::update_read_state(app.clone(), &id, body).await?;
    app.runtime
        .events
        .publish_domain("threads_changed", Some(&id));
    Ok(reply(value))
}

#[cfg(feature = "app-server")]
async fn move_preview(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::lifecycle::move_preview(app, &id, body).await?,
    ))
}

#[cfg(feature = "app-server")]
async fn move_project(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let value = crate::runtime::app_server::lifecycle::move_project(app.clone(), &id, body).await?;
    app.runtime
        .events
        .publish_domain("threads_changed", Some(&id));
    Ok(reply(value))
}

#[cfg(feature = "app-server")]
async fn move_operation(
    State(app): State<Arc<Workbench>>,
    Path((id, op)): Path<(String, String)>,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::lifecycle::move_operation(&app, &id, &op)?,
    ))
}

#[cfg(feature = "app-server")]
async fn delete_preview(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::lifecycle::delete_preview(app, &id).await?,
    ))
}

#[cfg(feature = "app-server")]
async fn delete_operation(
    State(app): State<Arc<Workbench>>,
    Path((id, operation)): Path<(String, String)>,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::lifecycle::delete_operation(&app, &id, &operation)?,
    ))
}

#[cfg(feature = "app-server")]
async fn thread_workflow_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::workflows::handle(app, &id, method.as_str(), &[], body).await?,
    ))
}

#[cfg(feature = "app-server")]
async fn thread_workflow_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::runtime::app_server::workflows::handle(app, &id, method.as_str(), &refs, body)
            .await?,
    ))
}

#[cfg(feature = "app-server")]
async fn thread_remote_handoff_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::workflows::remote::handle(app, &id, method.as_str(), &[], body)
            .await?,
    ))
}

#[cfg(feature = "app-server")]
async fn thread_remote_handoff_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::runtime::app_server::workflows::remote::handle(
            app,
            &id,
            method.as_str(),
            &refs,
            body,
        )
        .await?,
    ))
}
