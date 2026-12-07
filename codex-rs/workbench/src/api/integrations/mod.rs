//! Plugins, skills, hooks, connectors, OAuth, SkillHub, package sources, and MCP Apps HTTP routes.

mod mcp;
mod plugins;
mod skills;

use super::extract::{OptionalJson, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, State},
    response::Response,
    routing::{get, post},
};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

pub(super) fn router() -> Router<Arc<Workbench>> {
    let mut integrations = Router::new()
        .route("/operations", get(list_operations))
        .merge(mcp::connectors_router())
        .merge(plugins::router())
        .merge(skills::router());

    #[cfg(feature = "app-server")]
    {
        integrations = integrations
            .route("/reconcile", post(reconcile_integrations))
            .route("/operations/{id}/{action}", post(recover_operation));
    }

    Router::new()
        .merge(mcp::mcp_apps_router())
        .nest("/integrations", integrations)
}

pub(super) fn workspace_scope(query: &HashMap<String, String>) -> &str {
    query
        .get("workspace_id")
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("default")
}

#[cfg(feature = "app-server")]
async fn reconcile_integrations(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(
        crate::runtime::app_server::native_plugins::reconcile(&app).await?,
    ))
}

async fn list_operations(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    let mut operations = app.store.entities("integration_operation")?;
    #[cfg(feature = "app-server")]
    {
        operations = operations
            .iter()
            .map(crate::runtime::app_server::native_plugins::public_operation)
            .collect();
    }
    for operation in &mut operations {
        if let Some(object) = operation.as_object_mut() {
            object.remove("desired_snapshot");
            object.remove("previous_snapshot");
        }
    }
    Ok(reply(json!({"operations": operations})))
}

#[cfg(feature = "app-server")]
async fn recover_operation(
    State(app): State<Arc<Workbench>>,
    Path((id, action)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if !matches!(action.as_str(), "inspect" | "resolve" | "repair") {
        return Err(AppError::not_found("插件接口不存在"));
    }
    Ok(reply(
        crate::runtime::app_server::native_plugins::recover_operation(app, &id, &action, body)
            .await?,
    ))
}
