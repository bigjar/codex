//! Durable, scoped MCP App snapshots and ordinary-run UI actions.
pub mod context;
mod devices;
mod network;
use crate::{
    Workbench,
    runtime::RunContext,
    types::{Permission, RunOperation, RunRequest},
};
use anyhow::{Result, ensure};
pub use devices::{
    approve as approve_device_permissions, create as create_device_view,
    shutdown as shutdown_devices, status as device_status,
};
pub use network::{approve_network, network_policy, proxy_html};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub fn model_visible(t: &Value) -> bool {
    t["ui"]["visibility"]
        .as_array()
        .is_none_or(|a| a.iter().any(|v| v == "model"))
}
pub fn app_visible(t: &Value) -> bool {
    t["ui"]["visibility"]
        .as_array()
        .is_none_or(|a| a.iter().any(|v| v == "app"))
}
pub fn resource_uri(tool: &Value) -> Option<&str> {
    tool["_meta"]["ui"]["resourceUri"]
        .as_str()
        .or_else(|| tool["_meta"]["openai/outputTemplate"].as_str())
}
fn valid_uri(uri: &str) -> bool {
    uri.starts_with("ui://") && uri.len() <= 2000 && !uri.chars().any(char::is_control)
}
pub fn validate_metadata(tool: &Value) -> Result<()> {
    if let Some(uri) = resource_uri(tool) {
        ensure!(valid_uri(uri), "MCP App资源必须是有界ui://地址");
    }
    if let Some(v) = tool["_meta"]["ui"].get("visibility") {
        ensure!(
            v.as_array().is_some_and(|a| !a.is_empty()
                && a.len() <= 2
                && a.iter().all(|v| v == "model" || v == "app")),
            "MCP App可见性无效"
        );
    }
    Ok(())
}
pub fn html_snapshot(resource: &Value, uri: &str) -> Result<String> {
    let contents = resource["contents"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("MCP App资源没有内容"))?;
    ensure!(contents.len() == 1, "MCP App资源必须只包含一个HTML文档");
    let item = &contents[0];
    ensure!(
        item["uri"] == uri
            && matches!(
                item["mimeType"].as_str(),
                Some("text/html;profile=mcp-app" | "text/html")
            ),
        "MCP App资源身份或类型不匹配"
    );
    let html = item["text"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 1_000_000)
        .ok_or_else(|| anyhow::anyhow!("MCP App HTML为空或超过1 MB"))?;
    network::declaration(resource)?;
    Ok(html.into())
}
fn bound(app: &Workbench, id: &str, project: &str, thread: &str) -> Result<Value> {
    let item = app
        .store
        .entity("mcp_app", id)?
        .ok_or_else(|| anyhow::anyhow!("MCP App不存在"))?;
    ensure!(
        item["project_id"] == project && item["thread_id"] == thread,
        "MCP App不属于此项目或聊天"
    );
    let scope = crate::workspace::Scope::resolve(app, project, thread)?;
    ensure!(item["root"] == json!(scope.root), "App工作目录已变化");
    Ok(item)
}
fn authority(app: &Workbench, item: &Value) -> Result<Value> {
    let project = item["project_id"].as_str().unwrap_or("");
    let _source = crate::integrations::tool_snapshot(app, project)?
        .into_iter()
        .find(|t| {
            t["connector_id"] == item["connector_id"]
                && t["remote_name"] == item["source_tool"]
                && t["fingerprint"] == item["fingerprint"]
        })
        .ok_or_else(|| anyhow::anyhow!("App插件或连接授权已变化，请重新调用原工具"))?;
    app.store
        .entity("connector", item["connector_id"].as_str().unwrap_or(""))
        .and_then(|c| c.ok_or_else(|| anyhow::anyhow!("App连接不存在")))
}
pub fn check_operation(app: &Workbench, operation: &Option<RunOperation>) -> Result<()> {
    if let Some((app_id, _, _)) = action_binding(operation) {
        let item = app
            .store
            .entity("mcp_app", app_id)?
            .ok_or_else(|| anyhow::anyhow!("App不存在"))?;
        authority(app, &item)?;
    }
    Ok(())
}
pub fn action_binding(operation: &Option<RunOperation>) -> Option<(&str, &str, &str)> {
    match operation {
        Some(
            RunOperation::McpApp {
                app_id,
                action_id,
                fingerprint,
                ..
            }
            | RunOperation::McpAppContext {
                app_id,
                action_id,
                fingerprint,
                ..
            },
        ) => Some((app_id, action_id, fingerprint)),
        _ => None,
    }
}
pub async fn capture(
    ctx: &Arc<RunContext>,
    session: &crate::mcp::Session,
    connector: &Value,
    tool: &Value,
    args: &Value,
    result: &Result<Value>,
    call: &str,
) -> Result<()> {
    if matches!(
        ctx.request.operation,
        Some(RunOperation::Compact | RunOperation::McpApp { .. })
    ) || crate::plugin_hooks::in_hook()
    {
        return Ok(());
    }
    let Some(uri) = resource_uri(tool) else {
        return Ok(());
    };
    let source = ctx.capabilities["tools"]
        .as_array()
        .and_then(|ts| {
            ts.iter()
                .find(|t| t["connector_id"] == connector["id"] && t["remote_name"] == tool["name"])
        })
        .ok_or_else(|| anyhow::anyhow!("App工具身份缺失"))?;
    let id = format!(
        "mcp-app-{}",
        &crate::types::sha(json!([ctx.rid, ctx.agent_id, call]).to_string().as_bytes())[..32]
    );
    let mut item = json!({"id":id,"project_id":ctx.request.workspace_id,"thread_id":ctx.request.thread_id,"root":ctx.root,"run_id":ctx.rid,"agent_id":ctx.agent_id,"call_id":call,"connector_id":connector["id"],"name":connector["name"],"source_tool":tool["name"],"fingerprint":source["fingerprint"],"uri":uri,"arguments":args,"result":result.as_ref().ok(),"status":"loading","confirmed":result.as_ref().is_ok_and(|r|r["isError"]!=true),"created_at":crate::types::now(),"view_id":crate::types::id("view")});
    item["load_id"] = json!(crate::types::id("app-load"));
    ctx.app
        .runtime
        .app_loads
        .lock()
        .await
        .insert(id.clone(), session.cancellation());
    let mut guard = LoadGuard {
        app: ctx.app.clone(),
        id: id.clone(),
        load_id: item["load_id"].clone(),
        armed: true,
    };
    ctx.app.store.put("mcp_app", &id, item.clone())?;
    ctx.emit(json!({"kind":"mcp_app_created","app_id":id}))?;
    let loaded = if result.as_ref().is_ok_and(|r| r["isError"] != true) {
        session.read_resource(uri).await.and_then(|r| {
            Ok((
                html_snapshot(&r, uri)?,
                network::declaration(&r)?,
                network::permissions(&r)?,
            ))
        })
    } else {
        Err(anyhow::anyhow!("工具未正常完成，未加载App"))
    };
    ctx.app.runtime.app_loads.lock().await.remove(&id);
    match loaded {
        Ok((html, policy, permissions)) => {
            item["network_policy"] = policy;
            item["device_permissions"] = json!(permissions);
            item["status"] = json!("ready");
            item["html"] = json!(html);
        }
        Err(e) => {
            item["status"] = json!(if ctx.cancel.is_cancelled()
                || session.cancellation().is_cancelled()
            {
                "interrupted"
            } else {
                "failed"
            });
            item["error"] = json!(e.to_string());
        }
    }
    ctx.app.store.put("mcp_app", &id, item)?;
    guard.armed = false;
    if !ctx.cancel.is_cancelled() {
        ctx.emit(json!({"kind":"mcp_app_updated","app_id":id}))?;
    }
    Ok(())
}
pub async fn reload(app: &Arc<Workbench>, id: &str, body: &Value) -> Result<Value> {
    let project = body["project_id"].as_str().unwrap_or("");
    let thread = body["thread_id"].as_str().unwrap_or("");
    let mut item = bound(app, id, project, thread)?;
    ensure!(
        !app.runtime
            .active
            .lock()
            .await
            .values()
            .any(|c| c.request.thread_id == thread),
        "请等待当前运行结束后重新加载App"
    );
    let connector = authority(app, &item)?;
    let cancel = CancellationToken::new();
    {
        let mut loads = app.runtime.app_loads.lock().await;
        ensure!(!loads.contains_key(id), "App正在加载");
        loads.insert(id.into(), cancel.clone());
    }
    item["status"] = json!("loading");
    devices::invalidate(app, id);
    item["load_id"] = json!(crate::types::id("app-load"));
    let mut guard = LoadGuard {
        app: app.clone(),
        id: id.into(),
        load_id: item["load_id"].clone(),
        armed: true,
    };
    app.store.put("mcp_app", id, item.clone())?;
    let owner = app.clone();
    let expected = item.clone();
    let check: crate::mcp::AuthorityCheck = Arc::new(move || {
        authority(&owner, &expected)?;
        Ok(())
    });
    let load = async {
        let session =
            crate::mcp::open_for(app, &connector, None, cancel.clone(), Some(check)).await?;
        let result = session
            .read_resource(item["uri"].as_str().unwrap_or(""))
            .await;
        session.close().await;
        let resource = result?;
        Ok::<_, anyhow::Error>((
            html_snapshot(&resource, item["uri"].as_str().unwrap_or(""))?,
            network::declaration(&resource)?,
            network::permissions(&resource)?,
        ))
    };
    let result = match tokio::time::timeout(
        std::time::Duration::from_secs(body["timeout_seconds"].as_u64().unwrap_or(30).clamp(1, 30)),
        load,
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            cancel.cancel();
            Err(anyhow::anyhow!("App资源加载超时"))
        }
    };
    app.runtime.app_loads.lock().await.remove(id);
    match result {
        Ok((html, policy, permissions)) => {
            item["network_policy"] = policy;
            item["device_permissions"] = json!(permissions);
            item["device_approval"] = Value::Null;
            devices::invalidate(app, id);
            item["network_approval"] = Value::Null;
            item["html"] = json!(html);
            item["view_id"] = json!(crate::types::id("view"));
            item["status"] = json!("ready");
            item["error"] = Value::Null;
        }
        Err(error) => {
            item["status"] = json!(if error.to_string().contains("超时") {
                "timed_out"
            } else if cancel.is_cancelled() {
                "interrupted"
            } else {
                "failed"
            });
            item["error"] = json!(error.to_string());
        }
    }
    app.store.put("mcp_app", id, item.clone())?;
    guard.armed = false;
    Ok(item)
}
struct LoadGuard {
    app: Arc<Workbench>,
    id: String,
    load_id: Value,
    armed: bool,
}
impl Drop for LoadGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let app = self.app.clone();
        let id = self.id.clone();
        let load_id = self.load_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Some(cancel) = app.runtime.app_loads.lock().await.remove(&id) {
                    cancel.cancel();
                }
                if let Ok(Some(mut item)) = app.store.entity("mcp_app", &id)
                    && item["load_id"] == load_id
                    && item["status"] == "loading"
                {
                    item["status"] = json!("interrupted");
                    let _ = app.store.put("mcp_app", &id, item);
                }
            });
        }
    }
}
pub fn list(app: &Workbench, project: &str, thread: &str) -> Result<Value> {
    let scope = crate::workspace::Scope::resolve(app, project, thread)?;
    let mut items = app
        .store
        .entities("mcp_app")?
        .into_iter()
        .filter(|i| i["project_id"] == project && i["thread_id"] == thread)
        .collect::<Vec<_>>();
    items.sort_by_key(|i| i["created_at"].as_str().unwrap_or("").to_owned());
    items.reverse();
    items.truncate(20);
    for item in &mut items {
        item["policy_digest"] = json!(network::digest(item));
        item["context"] = app
            .store
            .entity("mcp_app_context", item["id"].as_str().unwrap_or(""))?
            .unwrap_or(Value::Null);
        if item["root"] != json!(scope.root) {
            devices::invalidate(app, item["id"].as_str().unwrap_or(""));
            item["status"] = json!("stale");
            item["error"] = json!("工作目录已变化，请重新调用原工具");
            item.as_object_mut().map(|o| o.remove("html"));
        } else if authority(app, item).is_err() {
            devices::invalidate(app, item["id"].as_str().unwrap_or(""));
            item["status"] = json!("revoked");
            item.as_object_mut().map(|o| o.remove("html"));
        }
        item["actions"] = json!(
            app.store
                .entities("mcp_app_action")?
                .into_iter()
                .filter(|a| a["app_id"] == item["id"])
                .collect::<Vec<_>>()
        );
    }
    Ok(json!({"apps":items}))
}
pub async fn start_action(app: &Arc<Workbench>, id: &str, body: &Value) -> Result<Value> {
    let project = body["project_id"].as_str().unwrap_or("");
    let thread = body["thread_id"].as_str().unwrap_or("");
    let item = bound(app, id, project, thread)?;
    authority(app, &item)?;
    ensure!(
        item["status"] == "ready" && item["confirmed"] == true,
        "App或源工具尚未正常完成"
    );
    let wire = body["request_id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 200)
        .ok_or_else(|| anyhow::anyhow!("App请求标识无效"))?;
    let action_id = format!(
        "app-action-{}",
        &crate::types::sha(json!([id, item["view_id"], wire]).to_string().as_bytes())[..32]
    );
    let tool = body["name"].as_str().unwrap_or("");
    let args = body.get("arguments").cloned().unwrap_or(json!({}));
    let fingerprint = crate::types::sha(json!([tool, args]).to_string().as_bytes());
    if let Some(prior) = app.store.entity("mcp_app_action", &action_id)? {
        ensure!(
            prior["fingerprint"] == fingerprint,
            "App请求标识被不同内容复用"
        );
        return Ok(prior);
    }
    ensure!(
        !app.store
            .entities("mcp_app_action")?
            .iter()
            .any(|a| a["app_id"] == id && a["status"] == "unknown"),
        "App操作结果未知，请核对后解除暂停"
    );
    let target = crate::integrations::tool_snapshot(app, project)?
        .into_iter()
        .find(|t| {
            t["connector_id"] == item["connector_id"] && t["remote_name"] == tool && app_visible(t)
        })
        .ok_or_else(|| anyhow::anyhow!("此工具未向App开放"))?;
    jsonschema::validator_for(&target["parameters"])?
        .validate(&args)
        .map_err(|_| anyhow::anyhow!("App工具参数无效"))?;
    let prior = app.store.run(item["run_id"].as_str().unwrap_or(""))?;
    let mut request: RunRequest = serde_json::from_value(prior["request"].clone())?;
    request.operation = Some(RunOperation::McpApp {
        app_id: id.into(),
        action_id: action_id.clone(),
        name: target["name"].as_str().unwrap_or("").into(),
        arguments: args,
        fingerprint: fingerprint.clone(),
    });
    request.prompt = format!(
        "{} · App操作 {tool}",
        item["name"].as_str().unwrap_or("MCP")
    );
    request.attachments.clear();
    request.client_request_id = Some(action_id.clone());
    request.review = false;
    request.acceptance.clear();
    request.role = None;
    request.full_access_approved = false;
    if request.permission_mode == Permission::FullAccess {
        request.permission_mode = Permission::WorkspaceWrite;
    }
    request.budget_seconds = body["timeout_seconds"]
        .as_u64()
        .unwrap_or(120)
        .clamp(1, 120);
    let rid = app.start_run(request, None).await?;
    let record = json!({"id":action_id,"app_id":id,"run_id":rid,"status":if matches!(app.store.run(&rid)?["status"].as_str(),Some("running"|"waiting")){"running"}else{"unknown"},"fingerprint":fingerprint,"created_at":crate::types::now()});
    // Runtime may finish immediately. Keep a completed record if it won the race.
    if app.store.entity("mcp_app_action", &action_id)?.is_none() {
        app.store
            .put("mcp_app_action", &action_id, record.clone())?;
    }
    Ok(app
        .store
        .entity("mcp_app_action", &action_id)?
        .unwrap_or(record))
}
pub async fn execute(ctx: Arc<RunContext>) -> Result<String> {
    let Some(RunOperation::McpApp {
        app_id,
        action_id,
        name,
        arguments,
        ..
    }) = &ctx.request.operation
    else {
        anyhow::bail!("不是App操作");
    };
    let mut record = ctx
        .app
        .store
        .entity("mcp_app_action", action_id)?
        .unwrap_or(json!({"id":action_id,"app_id":app_id,"run_id":ctx.rid}));
    check_operation(&ctx.app, &ctx.request.operation)?;
    let call = crate::types::id("app-call");
    let result = crate::tools::dispatch(ctx.clone(), name, arguments.clone(), &call, None).await;
    let unknown = result.as_ref().is_ok_and(|v| v["outcome_unknown"] == true)
        || ctx
            .app
            .store
            .calls(&ctx.rid)?
            .iter()
            .any(|c| c["result"]["outcome_unknown"] == true || c["phase"] == "executing");
    record["status"] = json!(if unknown {
        "unknown"
    } else if ctx.cancel.is_cancelled() {
        "interrupted"
    } else if result.as_ref().is_ok_and(|v| v["ok"] == true) {
        "completed"
    } else {
        "failed"
    });
    record["result"] = result.as_ref().ok().cloned().unwrap_or(Value::Null);
    record["closed_at"] = json!(crate::types::now());
    ctx.app.store.put("mcp_app_action", action_id, record)?;
    let result = result?;
    ensure!(result["ok"] == true, "App操作未完成：{result}");
    let mut item = ctx
        .app
        .store
        .entity("mcp_app", app_id)?
        .ok_or_else(|| anyhow::anyhow!("App不存在"))?;
    item["last_result"] = result["result"].clone();
    ctx.app.store.put("mcp_app", app_id, item)?;
    Ok(format!("App操作已完成：{}", result["result"]))
}
pub async fn api(
    app: &Arc<Workbench>,
    method: &str,
    id: Option<&str>,
    action: Option<&str>,
    body: &Value,
) -> Result<Value> {
    let project = body["project_id"].as_str().unwrap_or("");
    let thread = body["thread_id"].as_str().unwrap_or("");
    if method == "GET" {
        return list(app, project, thread);
    }
    let id = id.ok_or_else(|| anyhow::anyhow!("App标识缺失"))?;
    bound(app, id, project, thread)?;
    match action {
        Some("reload") => reload(app, id, body).await,
        Some("call") => start_action(app, id, body).await,
        Some("context") => context::start(app, id, body).await,
        Some("cancel-load") => {
            if let Some(token) = app.runtime.app_loads.lock().await.get(id) {
                token.cancel();
            }
            Ok(json!({"cancelled":true}))
        }
        Some("resolve") => {
            ensure!(body["reviewed"] == true, "请核对远端操作结果");
            let key = body["action_id"].as_str().unwrap_or("");
            let mut receipt = app
                .store
                .entity("mcp_app_action", key)?
                .ok_or_else(|| anyhow::anyhow!("操作不存在"))?;
            ensure!(
                receipt["app_id"] == id && receipt["status"] == "unknown",
                "操作范围或状态无效"
            );
            ensure!(
                !app.runtime
                    .active
                    .lock()
                    .await
                    .contains_key(receipt["run_id"].as_str().unwrap_or("")),
                "请等待操作收束后核对"
            );
            receipt["status"] = json!("reviewed");
            app.store.put("mcp_app_action", key, receipt)?;
            Ok(json!({"reviewed":true}))
        }
        _ => anyhow::bail!("App接口不存在"),
    }
}

pub fn validate_run(app: &Workbench, request: &RunRequest) -> Result<()> {
    context::validate_run(app, request)?;
    let Some(RunOperation::McpApp {
        app_id,
        action_id,
        name,
        arguments,
        fingerprint,
    }) = &request.operation
    else {
        return Ok(());
    };
    let item = bound(app, app_id, &request.workspace_id, &request.thread_id)?;
    authority(app, &item)?;
    ensure!(
        item["status"] == "ready"
            && item["confirmed"] == true
            && request.client_request_id.as_ref() == Some(action_id)
            && crate::types::valid_id(action_id),
        "App操作身份或状态无效"
    );
    let target = crate::integrations::tool_snapshot(app, &request.workspace_id)?
        .into_iter()
        .find(|t| t["name"] == *name && t["connector_id"] == item["connector_id"] && app_visible(t))
        .ok_or_else(|| anyhow::anyhow!("App工具未授权"))?;
    ensure!(
        *fingerprint
            == crate::types::sha(
                json!([target["remote_name"], arguments])
                    .to_string()
                    .as_bytes()
            ),
        "App操作内容不匹配"
    );
    ensure!(
        !app.store
            .entities("mcp_app_action")?
            .iter()
            .any(|a| a["app_id"] == *app_id && a["status"] == "unknown" && a["id"] != *action_id),
        "App操作结果未知，请先核对"
    );
    jsonschema::validator_for(&target["parameters"])?
        .validate(arguments)
        .map_err(|_| anyhow::anyhow!("App参数无效"))?;
    Ok(())
}
pub async fn finish_action(ctx: &RunContext) -> Result<()> {
    if let Some((_, action_id, _)) = action_binding(&ctx.request.operation)
        && let Some(mut item) = ctx.app.store.entity("mcp_app_action", action_id)?
        && item["status"] == "running"
    {
        let calls = ctx.app.store.calls(&ctx.rid)?;
        item["status"] = json!(if item["delivery_started"] == true
            || calls
                .iter()
                .any(|c| c["phase"] == "executing" || c["result"]["outcome_unknown"] == true)
        {
            "unknown"
        } else {
            "interrupted"
        });
        item["closed_at"] = json!(crate::types::now());
        ctx.app.store.put("mcp_app_action", action_id, item)?;
    }
    Ok(())
}

/// Human review acknowledges delivery uncertainty; preserve historical snapshots
/// and failures, and never treat acknowledgment as proof of task success.
pub fn apply_reviewed(
    app: &Workbench,
    request: &RunRequest,
    progress: &mut crate::policy::Progress,
) -> Result<()> {
    for receipt in app
        .store
        .entities("mcp_app_action")?
        .iter()
        .filter(|r| r["status"] == "reviewed")
    {
        let Some(item) = app
            .store
            .entity("mcp_app", receipt["app_id"].as_str().unwrap_or(""))?
        else {
            continue;
        };
        if item["thread_id"] != request.thread_id || item["project_id"] != request.workspace_id {
            continue;
        }
        let rid = receipt["run_id"].as_str().unwrap_or("");
        for call in app.store.calls(rid)? {
            if call["result"]["outcome_unknown"] == true || call["phase"] == "executing" {
                progress.unknown.remove(&format!(
                    "{}:{}",
                    call["name"].as_str().unwrap_or(""),
                    call["call_id"].as_str().unwrap_or("")
                ));
            }
        }
    }
    Ok(())
}
