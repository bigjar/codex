//! MCP Apps and MCP connector HTTP routes.

use super::super::extract::{OptionalJson, decode_tail, reply};
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::{Method, header},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

pub(super) fn mcp_apps_router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/mcp-apps", get(list_mcp_apps))
        .route(
            "/mcp-apps/{id}/network-policy",
            get(get_network_policy).post(approve_network_policy),
        )
        .route(
            "/mcp-apps/{id}/device-permissions",
            post(approve_device_permissions),
        )
        .route("/mcp-apps/{id}/device-view", post(create_device_view))
        .route("/mcp-apps/{id}/device-status", get(device_status))
        .route("/mcp-apps/{id}/proxy", get(mcp_app_proxy))
        .route("/mcp-apps/{id}/{action}", post(mcp_app_action))
}

pub(super) fn connectors_router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/connectors", get(list_connectors))
        .route("/connectors/{id}", any(connector_root))
        .route("/connectors/{id}/{*rest}", any(connector_tail))
}

// --- MCP Apps handlers ---

async fn list_mcp_apps(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(
        crate::mcp_apps::api(
            &app,
            "GET",
            None,
            None,
            &json!({"project_id": query.get("project_id"), "thread_id": query.get("thread_id")}),
        )
        .await?,
    ))
}

async fn get_network_policy(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(crate::mcp_apps::network_policy(
        &app,
        &id,
        &serde_json::to_value(&query)?,
    )?))
}

async fn approve_network_policy(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(crate::mcp_apps::approve_network(&app, &id, &body)?))
}

async fn approve_device_permissions(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::mcp_apps::approve_device_permissions(app, &id, &body).await?,
    ))
}

async fn create_device_view(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::mcp_apps::create_device_view(app, &id, &body).await?,
    ))
}

async fn device_status(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(
        crate::mcp_apps::device_status(&app, &id, &serde_json::to_value(&query)?).await?,
    ))
}

async fn mcp_app_proxy(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    let (html, csp) = crate::mcp_apps::proxy_html(&app, &id, &serde_json::to_value(&query)?)?;
    let mut response = html.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_str(&csp)?,
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}

async fn mcp_app_action(
    State(app): State<Arc<Workbench>>,
    Path((id, action)): Path<(String, String)>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::mcp_apps::api(&app, "POST", Some(&id), Some(&action), &body).await?,
    ))
}

async fn list_connectors(State(app): State<Arc<Workbench>>) -> AppResult<Response> {
    Ok(reply(json!({
        "connectors": app
            .store
            .entities("connector")?
            .into_iter()
            .map(crate::integrations::public_connector)
            .collect::<Vec<_>>()
    })))
}

async fn connector_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("服务配置请在全局范围修改"));
    }
    connector_api(&app, method.as_str(), &id, &[], body).await
}

async fn connector_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("服务配置请在全局范围修改"));
    }
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    connector_api(&app, method.as_str(), &id, &refs, body).await
}

pub(super) async fn connector_api(
    app: &Workbench,
    method: &str,
    id: &str,
    parts: &[&str],
    body: Value,
) -> AppResult<Response> {
    let mut c = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| AppError::not_found("连接不存在"))?;
    match (method, parts) {
        ("GET", ["launch"]) => Ok(reply(
            app.store
                .entity("connector_launch", id)?
                .unwrap_or(json!({"status": "none"})),
        )),
        ("POST", ["launch", "resolve"]) => {
            Ok(reply(crate::mcp::resolve_launch(app, id, &body).await?))
        }
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "start"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::start(app, id).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "callback"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::callback(app, id, &body).await?,
        )),
        #[cfg(feature = "app-server")]
        ("POST", ["oauth", "clear"]) => Ok(reply(
            crate::runtime::app_server::connector_auth::logout(app, id).await?,
        )),
        #[cfg(feature = "app-server")]
        ("GET", ["oauth"]) => Ok(reply(crate::runtime::app_server::connector_auth::status(
            app, id,
        )?)),
        ("PUT", []) | ("PATCH", []) => {
            let _gate = app.configuration_gate.acquire().await?;
            let previous = c.clone();
            c = crate::integrations::configure_connection(app, c, &body)?;
            let mut changes = vec![("connector".into(), id.into(), c.clone())];
            if (c["url"] != previous["url"]
                || c["auth_mode"] != previous["auth_mode"]
                || c["transport"] != previous["transport"])
                && let Some(mut operation) = app.store.entity("connector_oauth", id)?
            {
                let active = matches!(operation["status"].as_str(), Some("waiting" | "starting"));
                operation["status"] = json!(if active { "clearing" } else { "cleared" });
                operation["configuration_changed"] = json!(true);
                if !active {
                    operation["stage"] = json!("stopped");
                }
                if let Some(key) = operation["operation_id"].as_str() {
                    changes.push((
                        "integration_operation".into(),
                        key.into(),
                        operation.clone(),
                    ));
                }
                changes.push(("connector_oauth".into(), id.into(), operation));
            }
            app.store.put_entities(&changes)?;
            Ok(reply(crate::integrations::public_connector(c)))
        }
        ("POST", ["test"]) => Ok(reply(crate::integrations::connect(app, id).await?)),
        ("POST", ["disconnect"]) => {
            c["connected"] = json!(false);
            c["revision"] = json!(crate::types::id("revision"));
            app.store.put("connector", id, c)?;
            Ok(reply(json!({"disconnected": true})))
        }
        ("PATCH", ["tools", _]) | ("PUT", ["tools"]) => {
            let tool = parts
                .get(1)
                .copied()
                .or(body["name"].as_str())
                .ok_or_else(|| AppError::bad_request("缺少工具名称"))?;
            if !matches!(
                body["policy"].as_str(),
                Some("read" | "approval" | "disabled")
            ) {
                return Err(AppError::bad_request("策略无效"));
            }
            let t = c["tools"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|t| t["name"] == tool))
                .ok_or_else(|| AppError::not_found("工具不存在"))?;
            t["policy"] = body["policy"].clone();
            c["revision"] = json!(crate::types::id("revision"));
            app.store.put("connector", id, c)?;
            Ok(reply(json!({"saved": true})))
        }
        _ => Err(AppError::not_found("连接接口不存在")),
    }
}
