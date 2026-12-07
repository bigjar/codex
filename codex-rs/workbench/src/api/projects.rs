//! Project, workspace dev panel, artifact preview, and worktree HTTP routes.

use super::extract::{OptionalJson, decode_tail, no_store, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{Method, header},
    response::{IntoResponse, Response},
    routing::{any, get, patch, post},
};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

const AUDIO_UPLOAD_BODY_LIMIT: usize = 14_000_000;

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/runtime/projects", get(list_projects).post(create_project))
        .route("/runtime/projects/projectless", post(projectless))
        .route("/runtime/projects/pick", post(pick_project))
        .route(
            "/runtime/projects/{id}",
            patch(update_project).delete(delete_project),
        )
        .route(
            "/runtime/projects/{id}/permissions",
            patch(save_permissions),
        )
        .route("/runtime/projects/{id}/archive", post(archive_project))
        .route("/runtime/projects/{id}/reveal", post(reveal_project))
        .route("/runtime/projects/{id}/files", get(project_files))
        .route(
            "/runtime/projects/{id}/dev/artifacts/html-preview",
            get(artifact_html_preview),
        )
        .route(
            "/runtime/projects/{id}/dev/media/transcribe",
            any(dev_media_transcribe).layer(DefaultBodyLimit::max(AUDIO_UPLOAD_BODY_LIMIT)),
        )
        .route(
            "/runtime/projects/{id}/dev/dictation",
            any(dev_dictation).layer(DefaultBodyLimit::max(AUDIO_UPLOAD_BODY_LIMIT)),
        )
        .route("/runtime/projects/{id}/dev", any(project_dev_root))
        .route("/runtime/projects/{id}/dev/{*rest}", any(project_dev_tail))
        .route("/runtime/worktrees", any(worktrees_root))
        .route("/runtime/worktrees/{*rest}", any(worktrees_tail))
}

async fn list_projects(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    let threads = app.store.entities("thread")?;
    let projects = app
        .store
        .entities("project")?
        .into_iter()
        .map(|mut p| {
            p["permission_preset"] = crate::workspace::project_permissions::read(&p);
            if !p["folders"].is_array() {
                p["folders"] = json!([{"id": "primary", "path": p["path"]}]);
                p["primary_folder_id"] = json!("primary");
            }
            p["archived_count"] = json!(
                threads
                    .iter()
                    .filter(|t| t["workspace_id"] == p["id"] && t["archived"] == true)
                    .count()
            );
            p["available"] = json!(
                p["path"]
                    .as_str()
                    .is_some_and(|s| std::path::Path::new(s).is_dir())
            );
            p
        })
        .collect::<Vec<_>>();
    Ok(reply(json!({"projects": projects})))
}

async fn projectless(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let value = crate::workspace::projectless(&app)?;
    app.runtime.events.publish_domain("projects_changed", None);
    Ok(reply(value))
}

async fn save_permissions(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let value = crate::workspace::project_permissions::save(&app, &id, &body)?;
    app.runtime
        .events
        .publish_domain("projects_changed", Some(&id));
    Ok(reply(value))
}

async fn create_project(
    State(app): State<Arc<Workbench>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let raw = body["path"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("请输入项目路径"))?;
    if !std::path::Path::new(raw).is_absolute() {
        return Err(AppError::bad_request("项目路径必须是绝对路径"));
    }
    let root = std::fs::canonicalize(raw)?;
    if !root.is_dir() {
        return Err(AppError::bad_request("项目必须是文件夹"));
    }
    if root.starts_with(&app.data) {
        return Err(AppError::bad_request("不能将运行数据作为项目目录"));
    }
    let existing = app
        .store
        .entities("project")?
        .into_iter()
        .find(|v| v["path"].as_str() == root.to_str());
    let mut item = existing.unwrap_or_else(|| {
        json!({
            "id": crate::types::id("project"),
            "name": root.file_name().unwrap_or_default().to_string_lossy(),
            "path": root,
            "description": "",
            "pinned": false,
            "section": "",
            "available": true
        })
    });
    crate::workspace::project_roots::configure(&app, &mut item, &body).await?;
    item["closed"] = json!(false);
    let id = item["id"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("项目标识无效"))?
        .to_string();
    app.store.put("project", &id, item.clone())?;
    app.runtime
        .events
        .publish_domain("projects_changed", Some(&id));
    Ok(reply(item))
}

async fn pick_project() -> AppResult<Response> {
    #[cfg(target_os = "macos")]
    {
        let result = tokio::process::Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"选择 Agent 项目文件夹\")",
            ])
            .output()
            .await?;
        Ok(reply(if result.status.success() {
            json!({"path": String::from_utf8_lossy(&result.stdout).trim()})
        } else {
            json!({"cancelled": true})
        }))
    }
    #[cfg(not(target_os = "macos"))]
    Err(AppError::bad_request("请手动输入项目目录"))
}

async fn update_project(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let mut item = app
        .store
        .entity("project", &id)?
        .ok_or_else(|| AppError::not_found("项目不存在"))?;
    crate::workspace::project_roots::configure(&app, &mut item, &body).await?;
    for key in ["name", "description", "pinned", "section"] {
        if let Some(value) = body.get(key) {
            item[key] = value.clone();
        }
    }
    if item["name"].as_str().is_none_or(|s| s.trim().is_empty()) {
        return Err(AppError::bad_request("项目名不能为空"));
    }
    app.store.put("project", &id, item)?;
    app.runtime
        .events
        .publish_domain("projects_changed", Some(&id));
    Ok(reply(json!({"saved": true})))
}

async fn delete_project(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    let mut p = app
        .store
        .entity("project", &id)?
        .ok_or_else(|| AppError::not_found("项目不存在"))?;
    p["closed"] = json!(true);
    app.terminals.close_project(&id).await;
    app.store.put("project", &id, p)?;
    app.runtime
        .events
        .publish_domain("projects_changed", Some(&id));
    Ok(reply(json!({"closed": true})))
}

async fn archive_project(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if app.store.runs(None)?.iter().any(|r| {
        matches!(r["status"].as_str(), Some("running" | "waiting"))
            && r["request"]["workspace_id"] == id
    }) {
        return Err(AppError::conflict("请等待项目运行结束"));
    }
    let restore = body["restore"] == true;
    let mut count = 0;
    for t in app.store.entities("thread")? {
        if t["workspace_id"] == id {
            let tid = t["id"]
                .as_str()
                .ok_or_else(|| AppError::bad_request("会话标识无效"))?
                .to_string();
            #[cfg(feature = "app-server")]
            crate::runtime::app_server::lifecycle::update(
                app.clone(),
                &tid,
                json!({"archived": !restore}),
            )
            .await?;
            #[cfg(not(feature = "app-server"))]
            {
                let mut t = t;
                t["archived"] = json!(!restore);
                app.store.put("thread", &tid, t)?;
            }
            count += 1;
        }
    }
    app.runtime
        .events
        .publish_domain("projects_changed", Some(&id));
    app.runtime.events.publish_domain("threads_changed", None);
    Ok(reply(json!({"restored": restore, "count": count})))
}

async fn reveal_project(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let p = app
        .store
        .entity("project", &id)?
        .ok_or_else(|| AppError::not_found("项目不存在"))?;
    #[cfg(target_os = "macos")]
    {
        if !tokio::process::Command::new("open")
            .arg(p["path"].as_str().unwrap_or(""))
            .status()
            .await?
            .success()
        {
            return Err(AppError::bad_request("打开目录失败"));
        }
        Ok(reply(json!({"opened": true})))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = p;
        Err(AppError::bad_request("此入口仅支持 macOS"))
    }
}

async fn project_files(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let scope = crate::workspace::Scope::resolve(
        &app,
        &id,
        query.get("thread_id").map(String::as_str).unwrap_or(""),
    )?;
    Ok(reply(crate::workspace::file_view(
        &app,
        &scope,
        query.get("path").map(String::as_str).unwrap_or("."),
    )?))
}

async fn artifact_html_preview(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let scope = crate::workspace::Scope::resolve(
        &app,
        &id,
        query.get("thread_id").map(String::as_str).unwrap_or(""),
    )?;
    let (html, csp) = crate::artifacts::html_preview(&app, &scope, &serde_json::to_value(&query)?)?;
    let mut response = html.into_response();
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_str(&csp)?,
    );
    h.insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

async fn dev_media_transcribe(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let value = crate::workspace::handle(
        app,
        method.as_str(),
        &id,
        &["media", "transcribe"],
        &query,
        body,
    )
    .await?;
    Ok(no_store(reply(value)))
}

async fn dev_dictation(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let value =
        crate::workspace::handle(app, method.as_str(), &id, &["dictation"], &query, body).await?;
    Ok(no_store(reply(value)))
}

async fn project_dev_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let value = crate::workspace::handle(app, method.as_str(), &id, &[], &query, body).await?;
    Ok(no_store(reply(value)))
}

async fn project_dev_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    let value = crate::workspace::handle(app, method.as_str(), &id, &refs, &query, body).await?;
    Ok(no_store(reply(value)))
}

async fn worktrees_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::worktrees::handle(app, method.as_str(), &[], body).await?,
    ))
}

async fn worktrees_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::worktrees::handle(app, method.as_str(), &refs, body).await?,
    ))
}
