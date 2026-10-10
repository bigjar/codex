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
        let connector = if let Some(id) = p["connector_id"].as_str() {
            app.store.entity("connector", id)?
        } else {
            None
        };
        p["ready"] = json!(
            enabled
                && (!p["connector"].as_bool().unwrap_or(false)
                    || connector.as_ref().is_some_and(|c| c["connected"] == true))
        );
        p["connection"] = connector.map(public_connector).unwrap_or(Value::Null);
        out.push(p);
    }
    Ok(out)
}
pub fn public_connector(mut c: Value) -> Value {
    let has = !c["token"].as_str().unwrap_or("").is_empty();
    c.as_object_mut().map(|o| o.remove("token"));
    c["has_token"] = json!(has);
    c
}
pub fn tool_schemas(ctx: &RunContext) -> Result<Vec<Value>> {
    let tools = ctx.capabilities["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(tools.into_iter().filter(|t|ctx.request.permission_mode!=crate::types::Permission::ReadOnly||t["policy"]=="read").map(|t|json!({"name":t["name"],"description":t["description"],"parameters":t["parameters"]})).collect())
}
pub fn snapshot(app: &Workbench, workspace: &str) -> Result<Value> {
    let mut schemas = Vec::new();
    for p in active_plugins(app, workspace)? {
        if p["ready"] != true {
            continue;
        }
        let Some(id) = p["connector_id"].as_str() else {
            continue;
        };
        let Some(c) = app.store.entity("connector", id)? else {
            continue;
        };
        for tool in c["tools"].as_array().into_iter().flatten() {
            if tool["policy"] == "disabled" {
                continue;
            }
            schemas.push(json!({"name":external_name(id,tool["name"].as_str().unwrap_or("")),"description":tool["description"],"parameters":tool["inputSchema"],"policy":tool["policy"],"connector_id":id,"remote_name":tool["name"],"fingerprint":crate::types::sha(json!([p["id"],p["global_enabled"],p["overrides"],p["revision"],public_connector(c.clone())]).to_string().as_bytes())}));
        }
    }
    Ok(
        json!({"schema_version":1,"tools":schemas,"skills":skills(app,workspace)?.into_iter().filter(|s|s["enabled"]==true).collect::<Vec<_>>()}),
    )
}
fn external_name(id: &str, name: &str) -> String {
    format!(
        "external_{}",
        &crate::types::sha(format!("{id}:{name}").as_bytes())[..24]
    )
}
pub async fn external(ctx: Arc<RunContext>, name: &str, args: Value) -> Result<Value> {
    let captured = ctx.capabilities["tools"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == name))
        .ok_or_else(|| anyhow::anyhow!("工具不在运行能力快照"))?;
    let current = snapshot(&ctx.app, &ctx.request.workspace_id)?;
    ensure!(
        current["tools"].as_array().is_some_and(|a| a
            .iter()
            .any(|t| t["name"] == name && t["fingerprint"] == captured["fingerprint"])),
        "插件或连接授权已变化，请开启新运行"
    );
    for p in active_plugins(&ctx.app, &ctx.request.workspace_id)? {
        if p["ready"] != true {
            continue;
        }
        let Some(id) = p["connector_id"].as_str() else {
            continue;
        };
        let Some(c) = ctx.app.store.entity("connector", id)? else {
            continue;
        };
        for tool in c["tools"].as_array().into_iter().flatten() {
            if external_name(id, tool["name"].as_str().unwrap_or("")) != name {
                continue;
            }
            ensure!(tool["policy"] != "disabled", "外部工具已停用");
            ensure!(
                ctx.request.permission_mode != crate::types::Permission::ReadOnly
                    || tool["policy"] == "read",
                "外部工具不是只读"
            );
            let value = mcp(
                &c,
                "tools/call",
                json!({"name":tool["name"],"arguments":args}),
            )
            .await?;
            return Ok(json!({"ok":value["isError"]!=true,"result":value}));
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
async fn parse_response(mut response: reqwest::Response, expected_id: u64) -> Result<Value> {
    ensure!(
        response.status().is_success(),
        "MCP 服务返回 {}",
        response.status()
    );
    let sse = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("text/event-stream"));
    let mut bytes = Vec::new();
    let mut total = 0;
    while let Some(chunk) = response.chunk().await? {
        total += chunk.len();
        ensure!(total <= 8_000_000, "MCP响应过大");
        bytes.extend_from_slice(&chunk);
        if sse {
            while let Some(end) = bytes.iter().position(|b| *b == b'\n') {
                let line = bytes.drain(..=end).collect::<Vec<_>>();
                if let Some(raw) = line.strip_prefix(b"data:")
                    && let Ok(value) = serde_json::from_slice::<Value>(raw)
                    && value["id"] == expected_id
                {
                    return rpc_result(value, expected_id);
                }
            }
        }
    }
    ensure!(!sse, "MCP 服务没有返回匹配的结果");
    rpc_result(serde_json::from_slice(&bytes)?, expected_id)
}
fn rpc_result(value: Value, expected_id: u64) -> Result<Value> {
    ensure!(
        value["jsonrpc"] == "2.0" && value["id"] == expected_id,
        "MCP 响应身份无效"
    );
    ensure!(value.get("error").is_none(), "MCP 协议调用失败");
    value
        .get("result")
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("MCP 缺少结果"))
}
pub async fn mcp(c: &Value, method: &str, params: Value) -> Result<Value> {
    let url = validate_service(c["url"].as_str().unwrap_or(""))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let send = |body: Value, session: Option<String>| {
        let mut r = client
            .post(url.clone())
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-03-26")
            .json(&body);
        if let Some(token) = c["token"].as_str().filter(|s| !s.is_empty()) {
            r = r.bearer_auth(token);
        }
        if let Some(session) = session {
            r = r.header("Mcp-Session-Id", session);
        }
        r
    };
    let initialized=send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"codex-workbench","version":"0.1.0"}}}),None).send().await?;
    let session = initialized
        .headers()
        .get("Mcp-Session-Id")
        .and_then(|s| s.to_str().ok())
        .map(str::to_string);
    parse_response(initialized, 0).await?;
    let acknowledged = send(
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        session.clone(),
    )
    .send()
    .await?;
    ensure!(acknowledged.status().is_success(), "MCP 初始化通知失败");
    let result = async {
        parse_response(
            send(
                json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
                session.clone(),
            )
            .send()
            .await?,
            1,
        )
        .await
    }
    .await;
    if let Some(session) = session {
        let mut close = client
            .delete(url)
            .header("Mcp-Session-Id", session)
            .header("MCP-Protocol-Version", "2025-03-26");
        if let Some(token) = c["token"].as_str().filter(|s| !s.is_empty()) {
            close = close.bearer_auth(token);
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), close.send()).await;
    }
    result.map_err(|e| {
        if method == "tools/call" {
            anyhow::Error::new(ExternalOutcomeUnknown(e.to_string()))
        } else {
            e
        }
    })
}
pub async fn connect(app: &Workbench, id: &str) -> Result<Value> {
    let result = connect_inner(app, id).await;
    if let Err(e) = &result
        && let Some(mut c) = app.store.entity("connector", id)?
    {
        c["connected"] = json!(false);
        c["error"] = json!(e.to_string());
        c["revision"] = json!(crate::types::id("revision"));
        app.store.put("connector", id, c)?;
    }
    result
}
async fn connect_inner(app: &Workbench, id: &str) -> Result<Value> {
    let mut c = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("连接不存在"))?;
    let previous = c["tools"].as_array().cloned().unwrap_or_default();
    let mut tools = Vec::new();
    let mut cursor = None;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..20 {
        let result = mcp(&c, "tools/list", json!({"cursor":cursor})).await?;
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
                tool["inputSchema"].is_object() && tool["inputSchema"].to_string().len() <= 100_000,
                "外部工具 schema 无效或含外部引用"
            );
            check_schema(&tool["inputSchema"])?;
            jsonschema::validator_for(&tool["inputSchema"])?;
            let policy = previous
                .iter()
                .find(|p| {
                    p["name"] == tool["name"]
                        && p["description"] == tool["description"]
                        && p["inputSchema"] == tool["inputSchema"]
                })
                .map(|p| p["policy"].clone())
                .unwrap_or(json!("approval"));
            tool["policy"] = policy;
            tools.push(tool);
            ensure!(tools.len() <= 100, "外部工具超过100项");
        }
        cursor = result["nextCursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    ensure!(cursor.is_none(), "外部工具分页超过20页");
    c["tools"] = json!(tools);
    c["connected"] = json!(true);
    c["error"] = json!("");
    c["revision"] = json!(crate::types::id("revision"));
    app.store.put("connector", id, c.clone())?;
    Ok(public_connector(c))
}

pub fn skills(app: &Workbench, workspace: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let root = app
        .store
        .entity("project", workspace)?
        .and_then(|p| p["path"].as_str().map(std::path::PathBuf::from))
        .unwrap_or_else(|| app.default_workspace.clone());
    for directory in [".agents/skills", ".codex/skills", "skills"] {
        let path = root.join(directory);
        if !path.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(path)?.take(100) {
            let e = entry?;
            let file = e.path().join("SKILL.md");
            if !file.is_file() {
                continue;
            }
            let resolved = file.canonicalize()?;
            if !resolved.starts_with(&root) {
                continue;
            }
            let content = std::fs::read_to_string(&resolved)?;
            if content.len() > 240_000 {
                continue;
            }
            let (name, description) = metadata(&content, e.file_name().to_str().unwrap_or("skill"));
            let id = format!("local:{name}");
            if items.iter().any(|v: &Value| v["id"] == id) {
                continue;
            }
            let enabled = app
                .store
                .entity("skill_state", &format!("{workspace}:{id}"))?
                .is_none_or(|v| v != false);
            items.push(json!({"id":id,"name":name,"description":description,"path":resolved,"source":"local","scope":"project","workspace_id":workspace,"enabled":enabled,"parent_enabled":true,"removable":false,"content":content}));
        }
    }
    for item in app.store.entities("skill")? {
        let mut item = item;
        let id = item["id"].as_str().unwrap_or("").to_string();
        let enabled = app
            .store
            .entity("skill_state", &format!("global:{id}"))?
            .is_none_or(|v| v != false)
            && app
                .store
                .entity("skill_state", &format!("{workspace}:{id}"))?
                .is_none_or(|v| v != false);
        item["enabled"] = json!(enabled);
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
            item["parent_enabled"] = p["enabled"].clone();
            item["enabled"] = json!(enabled);
            item["scope"] = json!("global");
            item["removable"] = json!(false);
            items.push(item);
        }
    }
    Ok(items)
}
pub fn metadata(content: &str, fallback: &str) -> (String, String) {
    let front = content
        .strip_prefix("---\n")
        .and_then(|v| v.split_once("\n---").map(|p| p.0))
        .and_then(|v| serde_yaml::from_str::<Value>(v).ok())
        .unwrap_or(Value::Null);
    (
        front["name"].as_str().unwrap_or(fallback).to_string(),
        front["description"]
            .as_str()
            .unwrap_or(content.lines().find(|s| !s.is_empty()).unwrap_or(""))
            .chars()
            .take(500)
            .collect(),
    )
}
pub fn skill(ctx: Arc<RunContext>, args: &Value) -> Result<Value> {
    let list = ctx.capabilities["skills"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(name) = args["name"].as_str() {
        let item = list
            .into_iter()
            .find(|v| v["name"] == name || v["id"] == name)
            .ok_or_else(|| anyhow::anyhow!("技能不存在"))?;
        ensure!(item["enabled"] == true, "技能已停用");
        ensure!(
            skills(&ctx.app, &ctx.request.workspace_id)?
                .iter()
                .any(|s| s["id"] == item["id"]
                    && s["enabled"] == true
                    && s["content"] == item["content"]),
            "技能内容或授权已变化，请开启新运行"
        );
        Ok(item)
    } else {
        Ok(
            json!({"skills":list.into_iter().map(|mut v|{v.as_object_mut().map(|m|m.remove("content"));v}).collect::<Vec<_>>(),"errors":[]}),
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
        url.query_pairs_mut()
            .append_pair("q", args["query"].as_str().unwrap_or(""));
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
    let response = client.get(url.clone()).send().await?.error_for_status()?;
    let bytes = response.bytes().await?;
    ensure!(bytes.len() <= 2_000_000, "网页过大");
    let text = String::from_utf8_lossy(&bytes);
    let clean = regex::Regex::new("(?s)<[^>]+>")?
        .replace_all(&text, " ")
        .chars()
        .take(40000)
        .collect::<String>();
    Ok(json!({"url":url.as_str(),"content":clean}))
}

#[cfg(test)]
mod tests {
    use super::*;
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
