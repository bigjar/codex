//! Skills and SkillHub HTTP routes.

use super::super::extract::{OptionalJson, decode_tail, reply};
use super::workspace_scope;
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::Method,
    response::Response,
    routing::{any, get},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/skillhub", any(skillhub_root))
        .route("/skillhub/{*rest}", any(skillhub_tail))
        .route("/skills", get(list_skills).post(import_skill))
        .route(
            "/skills/{id}",
            get(get_skill).patch(update_skill).delete(delete_skill),
        )
}

async fn skillhub_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::skillhub::handle(&app, method.as_str(), &[], &query, body).await?,
    ))
}

async fn skillhub_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    Ok(reply(
        crate::skillhub::handle(&app, method.as_str(), &refs, &query, body).await?,
    ))
}

async fn list_skills(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let workspace = workspace_scope(&query);
    let mut catalog = crate::integrations::skill_catalog(&app, workspace).await?;
    let listed = &mut catalog.skills;
    if !query.contains_key("workspace_id") {
        listed.retain(|s| s["source"] == "local" || s["scope"] == "project");
        listed.extend(
            crate::integrations::skills(&app, "__global__")
                .await?
                .into_iter()
                .filter(|s| s["source"] != "local" && s["scope"] != "project"),
        );
    }
    let skills = catalog
        .skills
        .into_iter()
        .map(|mut v| {
            if let Some(m) = v.as_object_mut() {
                m.remove("content");
            }
            v
        })
        .collect::<Vec<_>>();
    Ok(reply(json!({"skills": skills, "errors": catalog.errors})))
}

async fn import_skill(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("请在全局范围导入技能"));
    }
    let content = body["content"].as_str().unwrap_or("");
    if content.trim().is_empty() || content.len() > 240000 {
        return Err(AppError::bad_request("技能正文为空或过大"));
    }
    let (name, description) = crate::skills::metadata(content, "imported")?;
    let id = crate::types::id("skill");
    app.store.put(
        "skill",
        &id,
        json!({
            "id": id,
            "name": name,
            "description": description,
            "content": content,
            "source": "imported",
            "scope": "global",
            "removable": true
        }),
    )?;
    Ok(reply(json!({"id": id})))
}

async fn get_skill(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let workspace = workspace_scope(&query);
    let skill = crate::integrations::skills(&app, workspace)
        .await?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| AppError::not_found("技能不存在"))?;
    let package = if skill["source"] == "skillhub" {
        crate::skillhub::resource(&app, &skill, None)?
    } else {
        Value::Null
    };
    Ok(reply(json!({
        "content": skill["content"],
        "resources": package["resources"],
        "version": skill["version"],
        "coordinate": skill["coordinate"]
    })))
}

async fn update_skill(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let scope = query
        .get("workspace_id")
        .map(String::as_str)
        .unwrap_or("global");
    let key = format!("{scope}:{id}");
    if body["enabled"].is_null() {
        app.store.delete("skill_state", &key)?;
    } else {
        app.store
            .put("skill_state", &key, body["enabled"].clone())?;
    }
    Ok(reply(json!({"saved": true})))
}

async fn delete_skill(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let _gate = app.configuration_gate.acquire().await?;
    if app.store.entity("skill", &id)?.is_none() {
        return Err(AppError::bad_request("只能移除独立导入的技能"));
    }
    app.store.delete("skill", &id)?;
    Ok(reply(json!({"deleted": true})))
}
