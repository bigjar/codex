//! Local memory settings, jobs, per-thread preferences, and sourced project memories routes.

use super::extract::{OptionalJson, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, Query, State},
    response::Response,
    routing::{delete, get, post},
};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

pub(super) fn router() -> Router<Arc<Workbench>> {
    let r = Router::new()
        .route(
            "/runtime/local-memory",
            get(get_local_memory).put(put_local_memory),
        )
        .route(
            "/threads/{thread}/local-memory",
            get(get_thread_local_memory).put(put_thread_local_memory),
        )
        .route("/runtime/memories", get(list_memories).post(create_memory))
        .route("/runtime/memories/{id}", delete(delete_memory));

    #[cfg(feature = "app-server")]
    let r = r
        .route("/runtime/local-memory/jobs", get(list_memory_jobs))
        .route("/runtime/local-memory/run", post(trigger_memory_run))
        .route("/runtime/local-memory/cancel", post(cancel_memory_run))
        .route("/runtime/local-memory/reset", post(reset_memory));

    r
}

async fn get_local_memory(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(crate::local_memory::view(&app, None)?))
}

async fn put_local_memory(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if app.store.busy()? {
        return Err(AppError::conflict("请等待运行结束"));
    }
    let settings: crate::local_memory::MemorySettings = serde_json::from_value(body)?;
    settings.validate()?;
    #[cfg(feature = "app-server")]
    {
        app.memory_worker.stop("修改记忆设置").await?;
        app.runtime.inspect_pool.invalidate();
    }
    let value = crate::local_memory::save_settings(&app, settings)?;
    #[cfg(feature = "app-server")]
    app.memory_worker.changed.notify_one();
    Ok(reply(value))
}

#[cfg(feature = "app-server")]
async fn list_memory_jobs(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(json!({"jobs": app.store.entities("memory_job")?})))
}

#[cfg(feature = "app-server")]
async fn trigger_memory_run(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(
        json!({"id": crate::memory_worker::trigger(&app).await?}),
    ))
}

#[cfg(feature = "app-server")]
async fn cancel_memory_run(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    app.memory_worker.stop("用户取消").await?;
    Ok(reply(json!({"cancelled": true})))
}

#[cfg(feature = "app-server")]
async fn reset_memory(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if body["confirmed"] != true {
        return Err(AppError::bad_request("请先确认删除记忆"));
    }
    app.runtime.inspect_pool.invalidate();
    crate::memory_worker::reset(&app).await?;
    Ok(reply(json!({"deleted": true})))
}

async fn get_thread_local_memory(
    State(app): State<Arc<Workbench>>,
    Path(thread): Path<String>,
) -> AppResult<Response> {
    if !crate::types::valid_id(&thread) {
        return Err(AppError::bad_request("聊天标识无效"));
    }
    Ok(reply(
        crate::local_memory::current_view(&app, &thread).await?,
    ))
}

async fn put_thread_local_memory(
    State(app): State<Arc<Workbench>>,
    Path(thread): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if !crate::types::valid_id(&thread) {
        return Err(AppError::bad_request("聊天标识无效"));
    }
    let locked = app.store.entity("local_memory_binding", &thread)?.is_some()
        || !app.store.runs(Some(&thread))?.is_empty();
    if locked && body.get("use_memories").is_some() {
        return Err(AppError::bad_request("对话开始后无法更改使用记忆选项"));
    }
    if !body.is_object() {
        return Err(AppError::bad_request("记忆偏好必须为对象"));
    }
    let mut patch = body.clone();
    if !locked {
        let saved = app
            .store
            .entity("local_memory_preferences", &thread)?
            .unwrap_or(json!({}));
        for key in ["use_memories", "generate_memories"] {
            if body.get(key).is_none()
                && let Some(value) = saved.get(key)
            {
                patch[key] = value.clone();
            }
        }
    }
    let preferences: crate::local_memory::ChatPreferences = serde_json::from_value(patch)?;
    if locked {
        let mut binding = crate::local_memory::binding(&app, &thread)?;
        if let Some(generate) = preferences.generate_memories {
            #[cfg(feature = "app-server")]
            {
                app.memory_worker.stop("修改聊天记忆资格").await?;
                crate::runtime::memory::set_generation(&app, &thread, generate).await?;
            }
            binding.generate_memories = generate;
            app.store.put(
                "local_memory_binding",
                &thread,
                serde_json::to_value(binding)?,
            )?;
        }
        Ok(reply(
            crate::local_memory::current_view(&app, &thread).await?,
        ))
    } else {
        Ok(reply(crate::local_memory::save_preferences(
            &app,
            &thread,
            preferences,
        )?))
    }
}

async fn list_memories(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(json!({
        "memories": crate::integrations::memories(
            &app,
            query.get("workspace_id").map(String::as_str).unwrap_or("default"),
            query.get("query").map(String::as_str).unwrap_or(""),
        )?
    })))
}

async fn create_memory(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let content = body["content"].as_str().unwrap_or("");
    if content.trim().is_empty()
        || content.len() > 12000
        || body["reference"].as_str().is_none_or(str::is_empty)
    {
        return Err(AppError::bad_request("记忆需要内容与来源"));
    }
    let id = crate::types::id("memory");
    app.store.put(
        "memory",
        &id,
        json!({
            "id": id,
            "workspace_id": body["workspace_id"].as_str().unwrap_or("default"),
            "content": content,
            "source": {"kind": "user", "reference": body["reference"]},
            "expires_at": (chrono::Utc::now() + chrono::Duration::days(body["days"].as_i64().unwrap_or(30).clamp(1, 365))).to_rfc3339()
        }),
    )?;
    Ok(reply(json!({"id": id})))
}

async fn delete_memory(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let m = app
        .store
        .entity("memory", &id)?
        .ok_or_else(|| AppError::not_found("记忆不存在"))?;
    if m["workspace_id"].as_str()
        != Some(
            query
                .get("workspace_id")
                .map(String::as_str)
                .unwrap_or("default"),
        )
    {
        return Err(AppError::bad_request("记忆不属于当前项目"));
    }
    app.store.delete("memory", &id)?;
    Ok(reply(json!({"deleted": true})))
}
