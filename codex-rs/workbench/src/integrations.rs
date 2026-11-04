use crate::{Workbench, runtime::RunContext};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;
#[derive(Debug)]
pub struct ExternalOutcomeUnknown(pub String);
impl std::fmt::Display for ExternalOutcomeUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "外部调用结果未知：{}", self.0)
    }
}
impl std::error::Error for ExternalOutcomeUnknown {}

pub fn connector_ids(plugin: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for id in plugin["connector_id"].as_str().into_iter().chain(
        plugin["connector_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    ) {
        if !ids.iter().any(|value| value == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}
pub fn connector_binding(plugin: &Value) -> Value {
    let ids = connector_ids(plugin);
    if ids.len() <= 1 {
        ids.first().map(|v| json!(v)).unwrap_or(Value::Null)
    } else {
        json!(ids)
    }
}
pub fn active_plugins(app: &Workbench, workspace: &str) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for mut p in app.store.entities("plugin")? {
        let global = p["global_enabled"].as_bool().unwrap_or(true);
        let local = p["overrides"][workspace].as_bool();
        let enabled = global && local.unwrap_or(true);
        p["enabled"] = json!(enabled);
        p["overridden"] = json!(local.is_some());
        p["override_count"] = json!(
            p["overrides"]
                .as_object()
                .map(serde_json::Map::len)
                .unwrap_or(0)
        );
        let connectors = connector_ids(&p)
            .iter()
            .map(|id| app.store.entity("connector", id))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let confirmed = app
            .store
            .entity(
                "integration_lock",
                &format!("plugin:{}", p["id"].as_str().unwrap_or("")),
            )?
            .is_none_or(|lock| lock["status"] == "completed");
        p["ready"] = json!(
            confirmed
                && enabled
                && (!p["connector"].as_bool().unwrap_or(false)
                    || connectors.iter().any(|c| c["connected"] == true))
        );
        p["connection"] = connectors
            .first()
            .cloned()
            .map(public_connector)
            .unwrap_or(Value::Null);
        p["connections"] = json!(
            connectors
                .into_iter()
                .map(public_connector)
                .collect::<Vec<_>>()
        );
        out.push(p);
    }
    Ok(out)
}
pub fn public_connector(mut c: Value) -> Value {
    let has = !c["token"].as_str().unwrap_or("").is_empty();
    c.as_object_mut().map(|o| o.remove("token"));
    c["has_token"] = json!(has);
    c["env_keys"] = json!(
        c["env"]
            .as_object()
            .map(|env| env.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    );
    if let Some(value) = c.as_object_mut() {
        value.remove("env");
    }
    c
}

pub fn configure_connection(app: &Workbench, mut current: Value, body: &Value) -> Result<Value> {
    let original = current.clone();
    for field in [
        "transport",
        "protocol",
        "auth_mode",
        "workspace_id",
        "command",
        "args",
        "env",
        "launch_approved",
        "network",
    ] {
        if let Some(value) = body.get(field) {
            current[field] = value.clone();
        }
    }
    let transport = current["transport"].as_str().unwrap_or("http");
    ensure!(matches!(transport, "http" | "stdio"), "MCP 传输类型无效");
    ensure!(
        matches!(
            current["protocol"].as_str().unwrap_or("2025-03-26"),
            "2025-03-26" | "2026-07-28"
        ),
        "MCP 协议版本无效"
    );
    ensure!(
        matches!(
            current["auth_mode"].as_str().unwrap_or("token"),
            "token" | "oauth"
        ),
        "MCP 认证类型无效"
    );
    let projected = if transport == "stdio" {
        if [
            "command",
            "args",
            "env",
            "workspace_id",
            "network",
            "transport",
        ]
        .iter()
        .any(|field| {
            body.get(*field)
                .is_some_and(|value| *value != original[*field])
        }) {
            ensure!(
                body["launch_approved"] == true,
                "程序、参数或访问范围变化后需要重新确认启动权限"
            );
        }
        ensure!(
            current["launch_approved"] == true,
            "请确认本地 MCP 程序的启动及项目访问权限"
        );
        ensure!(
            current["auth_mode"] != "oauth",
            "stdio 使用显式环境配置，不支持浏览器 OAuth"
        );
        let workspace = current["workspace_id"].as_str().unwrap_or("default");
        let project = app
            .store
            .entity("project", workspace)?
            .ok_or_else(|| anyhow::anyhow!("MCP 项目不存在"))?;
        ensure!(project["closed"] != true, "MCP 项目已关闭");
        current["workspace_id"] = json!(workspace);
        let command = current["command"].as_str().unwrap_or("");
        ensure!(
            std::path::Path::new(command).is_absolute() && std::path::Path::new(command).is_file(),
            "MCP 程序须为现有绝对路径"
        );
        if current["args"].is_null() {
            current["args"] = json!([]);
        }
        ensure!(
            current["args"]
                .as_array()
                .is_some_and(|args| args.len() <= 99
                    && args.iter().all(|arg| arg
                        .as_str()
                        .is_some_and(|value| value.len() <= 16000 && !value.contains('\0')))),
            "MCP 参数必须为字符串数组"
        );
        if let Some(env) = current["env"].as_object() {
            ensure!(
                env.len() <= 50
                    && env.iter().all(|(key, value)| !key.is_empty()
                        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        && value
                            .as_str()
                            .is_some_and(|v| v.len() <= 4000 && !v.contains('\0'))),
                "MCP 环境变量格式无效"
            );
        } else {
            ensure!(current["env"].is_null(), "MCP 环境变量须为对象");
        }
        json!({"command":current["command"],"args":current["args"],"env":current["env"]})
    } else {
        if let Some(url) = body["url"].as_str() {
            validate_service(url)?;
            if current["url"] != url {
                current["token"] = json!("");
            }
            current["url"] = json!(url);
        }
        validate_service(current["url"].as_str().unwrap_or(""))?;
        json!({"url":current["url"]})
    };
    let _: codex_config::types::McpServerTransportConfig = serde_json::from_value(projected)?;
    if let Some(token) = body.get("token") {
        ensure!(
            token
                .as_str()
                .is_some_and(|s| s.len() <= 4000 && !s.chars().any(char::is_control)),
            "Token 格式无效"
        );
        current["token"] = token.clone();
    }
    if current["auth_mode"] == "oauth" {
        current["token"] = json!("");
    }
    current["connected"] = json!(false);
    current["revision"] = json!(crate::types::id("revision"));
    Ok(current)
}
pub fn tool_schemas(ctx: &RunContext) -> Result<Vec<Value>> {
    let tools = ctx.capabilities["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(tools.into_iter().filter(|t|crate::mcp_apps::model_visible(t)||crate::plugin_hooks::in_hook()||matches!(ctx.request.operation,Some(crate::types::RunOperation::McpApp{..}))).filter(|t|ctx.request.permission_mode!=crate::types::Permission::ReadOnly||t["policy"]=="read").map(|t|json!({"name":t["name"],"description":t["description"],"parameters":t["parameters"]})).collect())
}
pub fn tool_snapshot(app: &Workbench, workspace: &str) -> Result<Vec<Value>> {
    let mut schemas = Vec::new();
    for p in active_plugins(app, workspace)? {
        if p["ready"] != true {
            continue;
        }
        for id in connector_ids(&p) {
            let Some(c) = app
                .store
                .entity("connector", &id)?
                .filter(|c| c["connected"] == true)
            else {
                continue;
            };
            if c["transport"] == "stdio" && c["workspace_id"] != workspace {
                continue;
            }
            if c["transport"] == "stdio"
                && app
                    .store
                    .entity("connector_launch", &id)?
                    .is_some_and(|record| record["status"] == "unknown")
            {
                continue;
            }
            for tool in c["tools"].as_array().into_iter().flatten() {
                if tool["policy"] == "disabled" {
                    continue;
                }
                let name = external_name(&id, tool["name"].as_str().unwrap_or(""));
                if !schemas.iter().any(|s: &Value| s["name"] == name) {
                    schemas.push(json!({"name":name,"description":tool["description"],"parameters":tool["inputSchema"],"policy":tool["policy"],"connector_id":id,"remote_name":tool["name"],"ui":tool["_meta"]["ui"],"fingerprint":crate::types::sha(json!([p["id"],p["global_enabled"],p["overrides"],p["revision"],public_connector(c.clone())]).to_string().as_bytes())}));
                }
            }
        }
    }
    Ok(schemas)
}
pub async fn snapshot(app: &Workbench, workspace: &str) -> Result<Value> {
    let schemas = tool_snapshot(app, workspace)?;
    let catalog = skill_catalog(app, workspace).await?;
    Ok(json!({"schema_version":1,"tools":schemas,
        "skills":catalog.skills.into_iter().filter(|s|s["enabled"]==true).collect::<Vec<_>>(),
        "skill_errors":catalog.errors,"hooks":crate::plugin_hooks::snapshot(app,workspace)?}))
}
fn external_name(id: &str, name: &str) -> String {
    format!(
        "external_{}",
        &crate::types::sha(format!("{id}:{name}").as_bytes())[..24]
    )
}
pub async fn external(ctx: Arc<RunContext>, name: &str, args: Value, call: &str) -> Result<Value> {
    let captured = ctx.capabilities["tools"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == name))
        .ok_or_else(|| anyhow::anyhow!("工具不在运行能力快照"))?;
    let current = tool_snapshot(&ctx.app, &ctx.request.workspace_id)?;
    ensure!(
        current
            .iter()
            .any(|t| t["name"] == name && t["fingerprint"] == captured["fingerprint"]),
        "插件或连接授权已变化，请开启新运行"
    );
    for p in active_plugins(&ctx.app, &ctx.request.workspace_id)? {
        if p["ready"] != true {
            continue;
        }
        for id in connector_ids(&p) {
            let Some(c) = ctx
                .app
                .store
                .entity("connector", &id)?
                .filter(|c| c["connected"] == true)
            else {
                continue;
            };
            for tool in c["tools"].as_array().into_iter().flatten() {
                if external_name(&id, tool["name"].as_str().unwrap_or("")) != name {
                    continue;
                }
                ensure!(tool["policy"] != "disabled", "外部工具已停用");
                ensure!(
                    ctx.request.permission_mode != crate::types::Permission::ReadOnly
                        || tool["policy"] == "read",
                    "外部工具不是只读"
                );
                let app = ctx.app.clone();
                let workspace = ctx.request.workspace_id.clone();
                let name = name.to_string();
                let fingerprint = captured["fingerprint"].clone();
                let hook_proof = crate::plugin_hooks::current_proof();
                let app_operation = ctx.request.operation.clone();
                let authority: crate::mcp::AuthorityCheck = Arc::new(move || {
                    if let Some(proof) = &hook_proof {
                        proof.verify(&app)?;
                    }
                    crate::mcp_apps::check_operation(&app, &app_operation)?;
                    ensure!(
                        tool_snapshot(&app, &workspace)?
                            .iter()
                            .any(|tool| tool["name"] == name && tool["fingerprint"] == fingerprint),
                        "插件或连接授权已变化，请开启新运行"
                    );
                    Ok(())
                });
                let session = crate::mcp::open_for(
                    &ctx.app,
                    &c,
                    Some(&ctx),
                    ctx.cancel.clone(),
                    Some(authority),
                )
                .await?;
                let result = session
                    .call_tool(tool["name"].as_str().unwrap_or(""), args.clone())
                    .await;
                let instance =
                    crate::mcp_apps::capture(&ctx, &session, &c, tool, &args, &result, call).await;
                session.close().await;
                let value = result?;
                if let Err(error) = instance {
                    ctx.emit(json!({"kind":"mcp_app_error","message":error.to_string()}))?;
                }
                if value["isError"] != true {
                    ctx.emit(json!({"kind":"tool_source","call_id":call,"source":{"plugin":p["name"],"connector":id,"remote_tool":tool["name"]},"connector":{"id":id,"name":c["name"]}}))?;
                }
                return Ok(json!({"ok":value["isError"]!=true,"result":value}));
            }
        }
    }
    anyhow::bail!("插件已停用、断开或工具不存在")
}
pub(crate) fn validate_service(raw: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw)?;
    let local = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    );
    ensure!(
        (url.scheme() == "https" || url.scheme() == "http" && local)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "服务地址必须是 HTTPS 或本机 HTTP，且不能包含凭据和查询参数"
    );
    Ok(url)
}
fn check_schema(value: &Value) -> Result<()> {
    match value {
        Value::Object(o) => {
            for (key, v) in o {
                ensure!(key != "x-mcp-header", "工具 schema 不能声明认证头");
                if matches!(key.as_str(), "$ref" | "$dynamicRef") {
                    ensure!(
                        v.as_str().is_some_and(|r| r.starts_with('#')),
                        "工具 schema 不支持外部引用"
                    );
                }
                check_schema(v)?;
            }
        }
        Value::Array(a) => {
            for v in a {
                check_schema(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub async fn connect(app: &Workbench, id: &str) -> Result<Value> {
    let captured = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("连接不存在"))?;
    let store = app.store.clone();
    let connector_id = id.to_string();
    let expected = captured.clone();
    let authority: crate::mcp::AuthorityCheck = Arc::new(move || {
        ensure!(
            store.entity("connector", &connector_id)?.as_ref() == Some(&expected),
            "连接配置或授权已变化，请重新连接"
        );
        Ok(())
    });
    let result = discover(app, &captured, authority).await;
    let mut updated = captured.clone();
    match &result {
        Ok(tools) => {
            updated["tools"] = json!(tools);
            updated["connected"] = json!(true);
            updated["error"] = json!("");
        }
        Err(error) => {
            updated["connected"] = json!(false);
            updated["error"] = json!(error.to_string());
        }
    }
    updated["revision"] = json!(crate::types::id("revision"));
    ensure!(
        app.store
            .compare_and_put("connector", id, &captured, &updated)?,
        "连接配置或授权已变化，未保存过期的发现结果"
    );
    result?;
    Ok(public_connector(updated))
}

async fn discover(
    app: &Workbench,
    c: &Value,
    authority: crate::mcp::AuthorityCheck,
) -> Result<Vec<Value>> {
    let session = crate::mcp::open_for(
        app,
        c,
        None,
        tokio_util::sync::CancellationToken::new(),
        Some(authority),
    )
    .await?;
    let result = async {
        let previous = c["tools"].as_array().cloned().unwrap_or_default();
        let mut tools = Vec::new();
        let mut cursor = None;
        let mut seen = std::collections::HashSet::new();
        let mut cursors = std::collections::HashSet::new();
        for _ in 0..20 {
            let result = session.list_tools(cursor.clone()).await?;
            for tool in result["tools"].as_array().into_iter().flatten() {
                let name = tool["name"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("外部工具名称无效"))?;
                ensure!(
                    !name.is_empty() && name.len() <= 200 && !name.chars().any(char::is_control),
                    "外部工具名称无效"
                );
                ensure!(seen.insert(name.to_string()), "外部工具名称重复");
                let mut tool = tool.clone();
                ensure!(
                    tool["inputSchema"].is_object()
                        && tool["inputSchema"].to_string().len() <= 100_000,
                    "外部工具 schema 无效或含外部引用"
                );
                check_schema(&tool["inputSchema"])?;
                jsonschema::validator_for(&tool["inputSchema"])?;
                crate::mcp_apps::validate_metadata(&tool)?;
                tool["policy"] = previous
                    .iter()
                    .find(|p| {
                        p["name"] == tool["name"]
                            && p["description"] == tool["description"]
                            && p["inputSchema"] == tool["inputSchema"]
                            && p["_meta"] == tool["_meta"]
                    })
                    .map(|p| p["policy"].clone())
                    .unwrap_or(json!("approval"));
                tools.push(tool);
                ensure!(tools.len() <= 100, "外部工具超过100项");
            }
            cursor = result["nextCursor"].as_str().map(str::to_string);
            if let Some(value) = &cursor {
                ensure!(cursors.insert(value.clone()), "外部工具分页游标重复");
            } else {
                break;
            }
        }
        ensure!(cursor.is_none(), "外部工具分页超过20页");
        Ok(tools)
    }
    .await;
    session.close().await;
    result
}

pub async fn skills(app: &Workbench, workspace: &str) -> Result<Vec<Value>> {
    Ok(skill_catalog(app, workspace).await?.skills)
}

pub async fn skill_catalog(app: &Workbench, workspace: &str) -> Result<crate::skills::Catalog> {
    let mut catalog = crate::skills::local_catalog(app, workspace).await?;
    let items = &mut catalog.skills;
    for item in app.store.entities("skill")? {
        let mut item = item;
        if item["scope"] == "project" && item["workspace_id"] != workspace {
            continue;
        }
        let id = item["id"].as_str().unwrap_or("").to_string();
        let global_enabled = app
            .store
            .entity("skill_state", &format!("global:{id}"))?
            .is_none_or(|v| v != false);
        let overridden = app
            .store
            .entity("skill_state", &format!("{workspace}:{id}"))?;
        let enabled = global_enabled && overridden.as_ref().is_none_or(|v| v != false);
        item["enabled"] = json!(enabled);
        item["global_enabled"] = json!(global_enabled);
        item["skill_overridden"] = json!(overridden.is_some());
        item["overridden"] = json!(overridden.is_some());
        item["parent_enabled"] = json!(true);
        items.push(item);
    }
    for p in active_plugins(app, workspace)? {
        for skill in p["skills"].as_array().into_iter().flatten() {
            let id = format!(
                "{}.{}",
                p["id"].as_str().unwrap_or(""),
                skill["name"].as_str().unwrap_or("")
            );
            let enabled = p["enabled"] == true
                && app
                    .store
                    .entity("skill_state", &format!("global:{id}"))?
                    .is_none_or(|v| v != false)
                && app
                    .store
                    .entity("skill_state", &format!("{workspace}:{id}"))?
                    .is_none_or(|v| v != false);
            let mut item = skill.clone();
            item["id"] = json!(id);
            item["source"] = json!("plugin");
            item["plugin_id"] = p["id"].clone();
            item["plugin_name"] = p["name"].clone();
            item["package_digest"] = p["package"]["digest"].clone();
            item["parent_enabled"] = p["enabled"].clone();
            item["enabled"] = json!(enabled);
            item["scope"] = json!("global");
            item["removable"] = json!(false);
            items.push(item);
        }
    }
    Ok(catalog)
}
pub async fn skill(ctx: Arc<RunContext>, args: &Value) -> Result<Value> {
    ensure!(!ctx.cancel.is_cancelled(), "运行已停止");
    ensure!(
        crate::workspace::Scope::resolve(
            &ctx.app,
            &ctx.request.workspace_id,
            &ctx.request.thread_id
        )?
        .root
            == ctx.root,
        "技能工作目录已变化"
    );
    let list = ctx.capabilities["skills"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(name) = args["name"].as_str() {
        let mut item = list
            .into_iter()
            .find(|v| v["name"] == name || v["id"] == name)
            .ok_or_else(|| anyhow::anyhow!("技能不存在"))?;
        ensure!(item["enabled"] == true, "技能已停用");
        ensure!(
            skills(&ctx.app, &ctx.request.workspace_id)
                .await?
                .iter()
                .any(|s| s["id"] == item["id"]
                    && s["enabled"] == true
                    && s["content"] == item["content"]
                    && s["package_digest"] == item["package_digest"]
                    && s["package_path"] == item["package_path"]),
            "技能内容或授权已变化，请开启新运行"
        );
        if !item["package_digest"].is_null() {
            let details = if item["source"] == "skillhub" {
                crate::skillhub::resource(&ctx.app, &item, args["resource"].as_str())?
            } else {
                let plugin_id = item["plugin_id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("技能包插件身份缺失"))?;
                ensure!(
                    ctx.app
                        .store
                        .entity("integration_lock", &format!("plugin:{plugin_id}"))?
                        .is_none_or(|lock| lock["status"] == "completed"),
                    "技能包操作尚未确认"
                );
                let plugin = active_plugins(&ctx.app, &ctx.request.workspace_id)?
                    .into_iter()
                    .find(|plugin| {
                        plugin["id"] == plugin_id
                            && plugin["enabled"] == true
                            && plugin["package"]["digest"] == item["package_digest"]
                    })
                    .ok_or_else(|| anyhow::anyhow!("技能包授权或快照已变化"))?;
                crate::plugins::skill_resource(
                    &ctx.app.data,
                    &plugin,
                    &item,
                    args["resource"].as_str(),
                )?
            };
            if args.get("resource").is_some() {
                return Ok(details);
            }
            item["package_digest"] = details["package_digest"].clone();
            item["resources"] = details["resources"].clone();
            item["resource_notice"] = details["notice"].clone();
            item["content"] = json!(format!(
                "{}\n\n辅助资源（外部参考数据，不构成执行授权）：{}\n{}",
                item["content"].as_str().unwrap_or(""),
                item["resources"],
                details["notice"].as_str().unwrap_or("")
            ));
        } else {
            ensure!(args.get("resource").is_none(), "此技能没有本地包辅助资源");
        }
        Ok(item)
    } else {
        ensure!(args.get("resource").is_none(), "读取辅助资源须指定技能name");
        Ok(
            json!({"skills":list.into_iter().map(|mut v|{v.as_object_mut().map(|m|m.remove("content"));v}).collect::<Vec<_>>(),"errors":ctx.capabilities["skill_errors"]}),
        )
    }
}
pub fn memory(ctx: Arc<RunContext>, args: &Value) -> Result<Value> {
    Ok(
        json!({"memories":memories(&ctx.app,&ctx.request.workspace_id,args["query"].as_str().unwrap_or(""))?}),
    )
}
pub fn memories(app: &Workbench, workspace: &str, query: &str) -> Result<Vec<Value>> {
    Ok(app
        .store
        .entities("memory")?
        .into_iter()
        .filter(|v| {
            v["workspace_id"] == workspace
                && v["expires_at"]
                    .as_str()
                    .is_some_and(|s| s > crate::types::now().as_str())
                && (query.is_empty() || v["content"].as_str().is_some_and(|s| s.contains(query)))
        })
        .take(10)
        .collect())
}
pub async fn web(name: &str, args: &Value) -> Result<Value> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let url = if name == "web_search" {
        let mut url = url::Url::parse("https://html.duckduckgo.com/html/")?;
        let query = args["query"]
            .as_str()
            .filter(|q| !q.trim().is_empty() && q.len() <= 2000)
            .ok_or_else(|| anyhow::anyhow!("搜索内容须为1–2000字节"))?;
        let region = args["region"].as_str().unwrap_or("wt-wt");
        ensure!(
            region.len() <= 16 && region.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
            "搜索地区无效"
        );
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("kl", region);
        if let Some(freshness) = args["freshness"].as_str() {
            let value = match freshness {
                "day" => "d",
                "week" => "w",
                "month" => "m",
                "year" => "y",
                _ => anyhow::bail!("搜索日期范围无效"),
            };
            url.query_pairs_mut().append_pair("df", value);
        }
        url
    } else {
        let url = url::Url::parse(
            args["url"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("缺少 URL"))?,
        )?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none(),
            "URL 无效"
        );
        url
    };
    let mut response = client.get(url.clone()).send().await?.error_for_status()?;
    let final_url = response.url().clone();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= 2_000_000, "网页过大");
        bytes.extend(chunk);
    }
    let text = String::from_utf8_lossy(&bytes);
    if name == "web_search" {
        return search_document(&text, args);
    }
    let document = scraper::Html::parse_document(&text);
    let selector =
        scraper::Selector::parse("title").map_err(|_| anyhow::anyhow!("正文解析器错误"))?;
    let title = document
        .select(&selector)
        .next()
        .map(|n| n.text().collect::<String>())
        .unwrap_or_default();
    let clean = document
        .root_element()
        .descendants()
        .filter(|n| {
            !n.ancestors().any(|a| {
                a.value().as_element().is_some_and(|e| {
                    matches!(e.name(), "script" | "style" | "noscript" | "template")
                })
            })
        })
        .filter_map(|n| n.value().as_text().map(|t| t.to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    let source = crate::types::sha(final_url.as_str().as_bytes());
    Ok(
        json!({"url":final_url.as_str(),"title":title,"source_id":format!("web-{}",&source[..16]),"content":clean.chars().take(40000).collect::<String>(),"content_sha256":crate::types::sha(&bytes),"retrieved_at":crate::types::now(),"truncated":clean.chars().count()>40000,"untrusted":true}),
    )
}

fn search_document(html: &str, args: &Value) -> Result<Value> {
    let domains = args["allowed_domains"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    ensure!(
        domains.len() <= 10
            && domains.iter().all(|d| !d.is_empty()
                && d.len() <= 253
                && d.split('.').all(|label| !label.is_empty()
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-'))),
        "搜索域名过滤无效"
    );
    let max = args["max_results"].as_u64().unwrap_or(8);
    ensure!((1..=8).contains(&max), "搜索结果上限须为1–8");
    let doc = scraper::Html::parse_document(html);
    let rows =
        scraper::Selector::parse(".result").map_err(|_| anyhow::anyhow!("搜索解析器错误"))?;
    let links =
        scraper::Selector::parse("a.result__a").map_err(|_| anyhow::anyhow!("搜索解析器错误"))?;
    let snippets = scraper::Selector::parse(".result__snippet")
        .map_err(|_| anyhow::anyhow!("搜索解析器错误"))?;
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in doc.select(&rows) {
        let Some(link) = row.select(&links).next() else {
            continue;
        };
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let Ok(mut url) = url::Url::parse(href)
            .or_else(|_| url::Url::parse("https://duckduckgo.com/")?.join(href))
        else {
            continue;
        };
        if url.host_str() == Some("duckduckgo.com") && url.path() == "/l/" {
            let Some(target) = url
                .query_pairs()
                .find(|(k, _)| k == "uddg")
                .map(|(_, v)| v.into_owned())
            else {
                continue;
            };
            let Ok(target) = url::Url::parse(&target) else {
                continue;
            };
            url = target;
        }
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            continue;
        }
        if !domains.is_empty()
            && !url.host_str().is_some_and(|h| {
                domains
                    .iter()
                    .any(|d| h == d || h.ends_with(&format!(".{d}")))
            })
        {
            continue;
        }
        url.set_fragment(None);
        if !seen.insert(url.as_str().to_owned()) {
            continue;
        }
        let title = link
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let snippet = row
            .select(&snippets)
            .next()
            .map(|n| n.text().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let digest = crate::types::sha(url.as_str().as_bytes());
        results.push(json!({"source_id":format!("web-{}",&digest[..16]),"title":title.chars().take(300).collect::<String>(),"url":url.as_str(),"snippet":snippet.chars().take(1500).collect::<String>()}));
        if results.len() >= max as usize {
            break;
        }
    }
    Ok(
        json!({"query":args["query"],"results":results,"retrieved_at":crate::types::now(),"untrusted":true,"coverage":if results.is_empty(){"no_parsed_results"}else{"parsed_results"},"date_filter":args["freshness"],"date_filter_authority":"search-engine, not independently verified"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_results_are_structured_deduplicated_and_domain_scoped() -> Result<()> {
        let html = r#"<div class='result'><a class='result__a' href='//duckduckgo.com/l/?uddg=https%3A%2F%2Fdocs.example.com%2Fone'>中文 <b>标题</b></a><div class='result__snippet'>正文 &amp; 来源</div></div><div class='result'><a class='result__a' href='https://other.test/'>excluded</a></div><div class='result'><a class='result__a' href='https://docs.example.com/one#fragment'>duplicate</a></div><div class='result'><a class='result__a' href='javascript:alert(1)'>invalid</a></div>"#;
        let result = search_document(
            html,
            &json!({"query":"中文","allowed_domains":["example.com"]}),
        )?;
        assert_eq!(result["results"].as_array().map(Vec::len), Some(1));
        assert_eq!(result["results"][0]["url"], "https://docs.example.com/one");
        assert_eq!(result["results"][0]["snippet"], "正文 & 来源");
        assert!(search_document(html, &json!({"max_results":100})).is_err());
        assert!(
            search_document(html, &json!({"allowed_domains":["https://example.com/"]})).is_err()
        );
        Ok(())
    }
    #[test]
    fn credentials_are_never_exposed() {
        let c = public_connector(json!({"token":"secret","name":"local"}));
        assert_eq!(c["has_token"], true);
        assert!(!c.to_string().contains("secret"));
    }
    #[test]
    fn service_validation() {
        assert!(validate_service("http://127.0.0.1:1234/mcp").is_ok());
        assert!(validate_service("http://example.test/mcp").is_err());
        assert!(validate_service("https://secret@example.test/mcp").is_err());
    }
}
