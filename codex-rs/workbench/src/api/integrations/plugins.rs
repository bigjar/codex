//! Plugins, plugin hooks, package sources, and plugin connection HTTP routes.

use super::super::extract::{OptionalJson, decode_tail, reply};
use super::mcp::connector_api;
use crate::{
    Workbench,
    error::{AppError, AppResult},
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::Method,
    response::Response,
    routing::{any, get, patch, post, put},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};

const PLUGIN_CATALOG_JSON: &str = include_str!("../../plugin_catalog.json");

pub(super) fn router() -> Router<Arc<Workbench>> {
    Router::new()
        .route("/package-sources", any(package_sources_root))
        .route("/package-sources/{*rest}", any(package_sources_tail))
        .route("/hooks", get(list_hooks))
        .route("/plugins/{id}/hooks", put(configure_plugin_hooks))
        .route("/plugins", get(list_plugins).post(install_plugin))
        .route("/plugins/mcp", post(install_mcp_plugin))
        .route(
            "/plugins/{id}",
            patch(update_plugin).delete(uninstall_plugin),
        )
        .route(
            "/plugins/{id}/connections",
            post(manage_plugin_connections).delete(manage_plugin_connections),
        )
        .route(
            "/plugins/{id}/connections/{cid}",
            any(plugin_connection_by_id_root),
        )
        .route(
            "/plugins/{id}/connections/{cid}/{*rest}",
            any(plugin_connection_by_id_tail),
        )
        .route(
            "/plugins/{id}/connection",
            any(plugin_default_connection_root),
        )
        .route(
            "/plugins/{id}/connection/{*rest}",
            any(plugin_default_connection_tail),
        )
}

async fn package_sources_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    handle_package_sources(app, method.as_str(), &[], &query, body).await
}

async fn package_sources_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(rest): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    handle_package_sources(app, method.as_str(), &refs, &query, body).await
}

async fn handle_package_sources(
    app: Arc<Workbench>,
    method: &str,
    rest: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("插件来源请在全局范围管理"));
    }
    let payload = if method == "GET" {
        serde_json::to_value(query)?
    } else {
        body
    };
    Ok(reply(
        crate::plugin_sources::handle(app, method, rest, payload).await?,
    ))
}

async fn list_hooks(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(json!({
        "hooks": crate::plugin_hooks::snapshot(
            &app,
            query.get("workspace_id").map(String::as_str).unwrap_or("default")
        )?
    })))
}

async fn configure_plugin_hooks(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    Ok(reply(
        crate::plugin_hooks::configure(
            &app,
            body["project_id"].as_str().unwrap_or("default"),
            &id,
            &body,
        )
        .await?,
    ))
}

async fn list_plugins(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Response> {
    Ok(reply(json!({
        "installed": crate::integrations::active_plugins(
            &app,
            query.get("workspace_id").map(String::as_str).unwrap_or("__global__")
        )?,
        "catalog": serde_json::from_str::<Value>(PLUGIN_CATALOG_JSON)?,
        "errors": []
    })))
}

async fn install_mcp_plugin(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("请在全局范围添加插件"));
    }
    if !body["name"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 200)
    {
        return Err(AppError::bad_request("插件名称无效"));
    }
    let id = crate::types::id("plugin");
    let cid = if let Some(cid) = body["connector_id"].as_str() {
        if app.store.entity("connector", cid)?.is_none() {
            return Err(AppError::not_found("连接不存在"));
        }
        cid.to_string()
    } else {
        let cid = crate::types::id("connector");
        let connector = crate::integrations::configure_connection(
            &app,
            json!({"id": cid, "name": body["name"], "tools": [], "error": ""}),
            &body,
        )?;
        app.store.put("connector", &cid, connector)?;
        cid
    };
    let plugin = json!({
        "id": id,
        "name": body["name"],
        "description": "MCP 工具插件",
        "version": "1.0.0",
        "kind": "tools",
        "connector": true,
        "connector_id": cid,
        "global_enabled": true,
        "skills": [],
        "overrides": {}
    });
    #[cfg(feature = "app-server")]
    {
        crate::runtime::app_server::native_plugins::transition_owned(
            app.clone(),
            "install".into(),
            plugin,
            Some(Value::Null),
        )
        .await?;
    }
    #[cfg(not(feature = "app-server"))]
    app.store.put("plugin", &id, plugin)?;
    if app
        .store
        .entity("connector", &cid)?
        .is_some_and(|c| c["auth_mode"] == "oauth")
    {
        return Ok(reply(json!({
            "id": id,
            "connection": crate::integrations::public_connector(
                app.store.entity("connector", &cid)?.unwrap_or(Value::Null)
            )
        })));
    }
    let connection = crate::integrations::connect(&app, &cid).await?;
    app.runtime
        .events
        .publish_domain("integrations_changed", Some(&id));
    Ok(reply(json!({"id": id, "connection": connection})))
}

async fn install_plugin(
    State(app): State<Arc<Workbench>>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let gate = app.configuration_gate.acquire().await?;
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("请在全局范围安装插件"));
    }
    let item = if let Some(package) = body.get("package") {
        crate::plugins::prepare_package(package, &app.data)?
    } else {
        let manifest = if let Some(id) = body["catalog_id"].as_str() {
            serde_json::from_str::<Vec<Value>>(PLUGIN_CATALOG_JSON)?
                .into_iter()
                .find(|p| p["id"] == id)
                .ok_or_else(|| AppError::not_found("目录插件不存在"))?
        } else {
            body.get("manifest")
                .cloned()
                .ok_or_else(|| AppError::bad_request("请提供声明式 manifest"))?
        };
        crate::plugins::prepare_manifest(manifest, &app.data)?
    };
    let id = item["id"]
        .as_str()
        .ok_or_else(|| AppError::bad_request("插件缺少 id"))?
        .to_string();
    if app.store.entity("plugin", &id)?.is_some() {
        return Err(AppError::bad_request("插件已安装"));
    }
    if app
        .store
        .entities("package_source_operation")?
        .iter()
        .any(|operation| {
            operation["plugin_id"] == id
                && matches!(operation["status"].as_str(), Some("executing" | "unknown"))
        })
    {
        return Err(AppError::bad_request(
            "插件来源操作未确认，请先核对回执，不能通过重新导入覆盖",
        ));
    }
    #[cfg(feature = "app-server")]
    {
        drop(gate);
        crate::runtime::app_server::native_plugins::transition_owned(
            app.clone(),
            "install".into(),
            item,
            Some(Value::Null),
        )
        .await?;
    }
    #[cfg(not(feature = "app-server"))]
    {
        app.store.put("plugin", &id, item)?;
        drop(gate);
    }
    app.runtime
        .events
        .publish_domain("integrations_changed", Some(&id));
    Ok(reply(json!({"id": id})))
}

async fn update_plugin(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let gate = app.configuration_gate.acquire().await?;
    let previous = app
        .store
        .entity("plugin", &id)?
        .ok_or_else(|| AppError::not_found("插件不存在"))?;
    if !app
        .store
        .entity("integration_lock", &format!("plugin:{id}"))?
        .is_none_or(|lock| lock["status"] == "completed")
    {
        return Err(AppError::bad_request(
            "插件操作结果未确认，请先核对操作回执",
        ));
    }
    if app
        .store
        .entities("package_source_operation")?
        .iter()
        .any(|operation| {
            operation["plugin_id"] == id
                && matches!(operation["status"].as_str(), Some("executing" | "unknown"))
        })
    {
        return Err(AppError::bad_request(
            "插件来源操作未确认，请先核对来源与官方操作回执",
        ));
    }
    let mut p = previous.clone();
    if let Some(cid) = body["connector_id"].as_str() {
        if query.contains_key("workspace_id") {
            return Err(AppError::bad_request("服务配置请在全局范围修改"));
        }
        if app.store.entity("connector", cid)?.is_none() {
            return Err(AppError::not_found("连接不存在"));
        }
        p["connector_id"] = json!(cid);
    }
    if let Some(scope) = query.get("workspace_id") {
        if p["overrides"].is_null() {
            p["overrides"] = json!({});
        }
        if body["enabled"].is_null() {
            p["overrides"]
                .as_object_mut()
                .ok_or_else(|| AppError::bad_request("插件覆盖配置无效"))?
                .remove(scope);
        } else {
            p["overrides"][scope] = body["enabled"].clone();
        }
    } else {
        p["global_enabled"] = body["enabled"].clone();
    }
    p["revision"] = json!(crate::types::id("revision"));
    #[cfg(feature = "app-server")]
    if !query.contains_key("workspace_id") && body.get("enabled").is_some() {
        drop(gate);
        crate::runtime::app_server::native_plugins::transition_owned(
            app.clone(),
            "configure".into(),
            p,
            Some(previous),
        )
        .await?;
        app.runtime
            .events
            .publish_domain("integrations_changed", Some(&id));
        return Ok(reply(json!({"saved": true})));
    }
    app.store.put("plugin", &id, p)?;
    drop(gate);
    app.runtime
        .events
        .publish_domain("integrations_changed", Some(&id));
    Ok(reply(json!({"saved": true})))
}

async fn uninstall_plugin(
    State(app): State<Arc<Workbench>>,
    Path(id): Path<String>,
) -> AppResult<Response> {
    let gate = app.configuration_gate.acquire().await?;
    if !app
        .store
        .entity("integration_lock", &format!("plugin:{id}"))?
        .is_none_or(|lock| lock["status"] == "completed")
    {
        return Err(AppError::bad_request("插件操作未确认，请先核对操作回执"));
    }
    if app
        .store
        .entities("package_source_operation")?
        .iter()
        .any(|operation| {
            operation["plugin_id"] == id
                && matches!(operation["status"].as_str(), Some("executing" | "unknown"))
        })
    {
        return Err(AppError::bad_request("插件来源操作未确认，请先核对回执"));
    }
    #[cfg(feature = "app-server")]
    if let Some(item) = app.store.entity("plugin", &id)?
        && !item["native"].is_null()
    {
        let previous = item.clone();
        drop(gate);
        crate::runtime::app_server::native_plugins::transition_owned(
            app.clone(),
            "uninstall".into(),
            item,
            Some(previous),
        )
        .await?;
        app.runtime
            .events
            .publish_domain("integrations_changed", Some(&id));
        return Ok(reply(json!({"deleted": true})));
    }
    if !app.store.delete("plugin", &id)? {
        return Err(AppError::not_found("插件不存在"));
    }
    drop(gate);
    app.runtime
        .events
        .publish_domain("integrations_changed", Some(&id));
    Ok(reply(json!({"deleted": true})))
}

async fn manage_plugin_connections(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("服务配置请在全局范围修改"));
    }
    let _gate = app.configuration_gate.acquire().await?;
    if body["reviewed"] != true {
        return Err(AppError::bad_request("请审核要关联或移除的服务配置"));
    }
    if !app
        .store
        .entity("integration_lock", &format!("plugin:{id}"))?
        .is_none_or(|r| r["status"] == "completed")
    {
        return Err(AppError::bad_request("插件存在未确认操作"));
    }
    if app
        .store
        .entities("package_source_operation")?
        .iter()
        .any(|r| {
            r["plugin_id"] == id && matches!(r["status"].as_str(), Some("executing" | "unknown"))
        })
    {
        return Err(AppError::bad_request("插件来源存在未确认操作"));
    }
    let mut plugin = app
        .store
        .entity("plugin", &id)?
        .ok_or_else(|| AppError::not_found("插件不存在"))?;
    let mut ids = crate::integrations::connector_ids(&plugin);
    let cid = body["connector_id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| crate::types::id("connector"));
    let mut changes = Vec::new();
    if method == Method::DELETE {
        if !ids.contains(&cid) {
            return Err(AppError::bad_request("服务不属于此插件"));
        }
        ids.retain(|existing| existing != &cid);
    } else {
        if ids.contains(&cid) || ids.len() >= 16 {
            return Err(AppError::bad_request("服务已关联或超过16项"));
        }
        if body["connector_id"].is_string() {
            if app.store.entity("connector", &cid)?.is_none() {
                return Err(AppError::not_found("服务配置不存在"));
            }
        } else {
            let c = crate::integrations::configure_connection(
                &app,
                json!({"id": cid, "name": body["name"].as_str().unwrap_or(plugin["name"].as_str().unwrap_or("MCP")), "tools": [], "error": ""}),
                &body,
            )?;
            changes.push(("connector".into(), cid.clone(), c));
        }
        ids.push(cid.clone());
    }
    plugin["connector_ids"] = json!(ids);
    plugin["connector_id"] = ids.first().map(|s| json!(s)).unwrap_or(Value::Null);
    plugin["connector"] = json!(!ids.is_empty());
    plugin["revision"] = json!(crate::types::id("revision"));
    changes.push(("plugin".into(), id, plugin));
    app.store.put_entities(&changes)?;
    Ok(reply(json!({"saved": true, "connector_id": cid})))
}

async fn plugin_connection_by_id_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, cid)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    dispatch_plugin_connection(&app, method.as_str(), &id, &cid, &[], &query, body).await
}

async fn plugin_connection_by_id_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, cid, rest)): Path<(String, String, String)>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    dispatch_plugin_connection(&app, method.as_str(), &id, &cid, &refs, &query, body).await
}

async fn dispatch_plugin_connection(
    app: &Workbench,
    method: &str,
    id: &str,
    cid: &str,
    rest: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("服务配置请在全局范围修改"));
    }
    let plugin = app
        .store
        .entity("plugin", id)?
        .ok_or_else(|| AppError::not_found("插件不存在"))?;
    if !crate::integrations::connector_ids(&plugin)
        .iter()
        .any(|existing| existing == cid)
    {
        return Err(AppError::bad_request("服务不属于此插件"));
    }
    connector_api(app, method, cid, rest, body).await
}

async fn plugin_default_connection_root(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    dispatch_plugin_default_connection(&app, method.as_str(), &id, &[], &query, body).await
}

async fn plugin_default_connection_tail(
    State(app): State<Arc<Workbench>>,
    method: Method,
    Path((id, rest)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    OptionalJson(body): OptionalJson,
) -> AppResult<Response> {
    let segments = decode_tail(Some(&rest))?;
    let refs: Vec<&str> = segments.iter().map(String::as_str).collect();
    dispatch_plugin_default_connection(&app, method.as_str(), &id, &refs, &query, body).await
}

async fn dispatch_plugin_default_connection(
    app: &Workbench,
    method: &str,
    id: &str,
    rest: &[&str],
    query: &HashMap<String, String>,
    body: Value,
) -> AppResult<Response> {
    if query.contains_key("workspace_id") {
        return Err(AppError::bad_request("服务配置请在全局范围修改"));
    }
    let mut plugin = app
        .store
        .entity("plugin", id)?
        .ok_or_else(|| AppError::not_found("插件不存在"))?;
    let cid = if let Some(cid) = plugin["connector_id"].as_str() {
        cid.to_string()
    } else {
        if !(method == "PUT" && rest.is_empty() && plugin["connector"] == true) {
            return Err(AppError::bad_request("插件没有连接"));
        }
        let cid = crate::types::id("connector");
        let connector = crate::integrations::configure_connection(
            app,
            json!({"id": cid, "name": plugin["name"], "tools": [], "error": ""}),
            &body,
        )?;
        app.store.put("connector", &cid, connector)?;
        plugin["connector_id"] = json!(cid);
        plugin["revision"] = json!(crate::types::id("revision"));
        app.store.put("plugin", id, plugin)?;
        cid
    };
    connector_api(app, method, &cid, rest, body).await
}
