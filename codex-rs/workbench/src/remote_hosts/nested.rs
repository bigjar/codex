//! Registry-owned multi-hop transport. Only the outer browser proxy adapts
//! metadata; intermediate peers transport bytes over already pinned sessions.
use super::*;
use axum::extract::Path as RoutePath;
#[path = "nested_cleanup.rs"]
mod cleanup;
const MAX_HOSTS: usize = 5; // local host plus four remote hops
#[derive(Clone)]
pub(super) struct Nested {
    pub parent_profile: String,
    pub parent_generation: String,
    pub remote_profile: String,
    pub remote_generation: String,
    pub name: String,
    pub owned: Arc<std::sync::atomic::AtomicBool>,
    pub owner_key: String,
}
pub(super) fn safe_path(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 16384 && !path.contains('#'),
        "中继路径过长或含片段"
    );
    let mut decoded = path.split('?').next().unwrap_or("").to_owned();
    for depth in 0..16 {
        let lower = decoded.to_ascii_lowercase();
        ensure!(
            !lower.contains("%2f") && !lower.contains("%5c"),
            "中继路径不能编码目录分隔符"
        );
        ensure!(
            decoded.starts_with('/')
                && !decoded.starts_with("//")
                && !decoded.contains(['\\', '\0'])
                && !decoded.split('/').any(|s| matches!(s, "." | "..")),
            "中继路径无效"
        );
        let next = percent_encoding::percent_decode_str(&decoded)
            .decode_utf8()?
            .into_owned();
        if next == decoded {
            let raw = path.split('?').next().unwrap_or("");
            let segments = decoded.trim_matches('/').split('/').collect::<Vec<_>>();
            let controls = segments.starts_with(&["api", "remote-hosts"])
                || segments.contains(&"remote-handoff")
                || (segments.starts_with(&["api", "integrations"]) && segments.contains(&"oauth"))
                || segments.first() == Some(&"__remote");
            if controls {
                ensure!(
                    raw == decoded && !raw.ends_with('/'),
                    "控制API路径必须采用无编码、无尾斜杠的标准形式"
                );
            }
            return Ok(());
        }
        ensure!(depth < 15, "中继路径编码层级过多");
        decoded = next;
    }
    anyhow::bail!("中继路径无效")
}
async fn read_json(mut response: reqwest::Response, limit: usize) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::time::timeout_at(deadline, response.chunk())
        .await
        .context("中继元数据读取超时")??
    {
        ensure!(bytes.len() + chunk.len() <= limit, "中继元数据响应过大");
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn registry_key(data: &Path, id: &str) -> String {
    format!("{}:{id}", data.display())
}
fn public(connection: &Connection, url: Option<&str>) -> Value {
    let n = connection.nested.as_ref();
    json!({"id":connection.profile_id,"name":n.map(|n|n.name.as_str()).unwrap_or("中继主机"),"expected_host_id":connection.host_id,"connection":{"profile_id":connection.profile_id,"host_id":connection.host_id,"generation":connection.generation,"origin":connection.local,"url":url.unwrap_or(&connection.local),"lineage":connection.lineage,"parent_profile_id":n.map(|n|n.parent_profile.as_str()),"parent_generation":n.map(|n|n.parent_generation.as_str()),"scope":"whole-remote-workbench"}})
}
pub(super) fn public_locked(
    registry: &HashMap<String, Arc<Connection>>,
    data: &Path,
) -> Vec<Value> {
    registry
        .values()
        .filter(|c| c.data == data && c.nested.is_some() && !c.cancel.is_cancelled())
        .map(|c| public(c, None))
        .collect()
}
fn ancestry(value: &str) -> Result<Vec<String>> {
    let chain = value.split(',').map(str::to_owned).collect::<Vec<_>>();
    ensure!((2..=MAX_HOSTS).contains(&chain.len()), "中继最多四跳");
    let mut set = std::collections::HashSet::new();
    for host in &chain {
        let canonical = uuid::Uuid::parse_str(host)?;
        ensure!(host == &canonical.to_string(), "中继主机UUID必须规范化");
        ensure!(set.insert(host), "中继不能形成主机回环");
    }
    Ok(chain)
}
async fn capability(parent: &Connection) -> Result<()> {
    parent
        .relay_capabilities
        .get_or_try_init(|| async {
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                peer_request(
                    parent,
                    reqwest::Method::GET,
                    "/api/remote-hosts/relay-capabilities",
                )?
                .send(),
            )
            .await
            .context("中继能力检查超时")??;
            ensure!(
                response.status().is_success(),
                "父主机不支持安全中继，请升级该主机Workbench"
            );
            let value = read_json(response, 16000).await?;
            ensure!(
                value["relay_protocol"] == 1 && value["host_id"] == parent.host_id,
                "父中继协议或身份不符"
            );
            Ok::<_, anyhow::Error>(())
        })
        .await?;
    Ok(())
}
fn child_chain(parent: &Connection, metadata: &Value) -> Result<Vec<String>> {
    let host = metadata["host_id"].as_str().context("下级主机身份缺失")?;
    uuid::Uuid::parse_str(host)?;
    let suffix = if let Some(chain) = metadata["lineage"].as_array() {
        let values = chain
            .iter()
            .map(|v| v.as_str().map(str::to_owned).context("下级祖先链无效"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            values.first() == Some(&parent.host_id)
                && values.last().map(String::as_str) == Some(host),
            "下级中继链没有绑定当前父主机"
        );
        values.into_iter().skip(1).collect::<Vec<_>>()
    } else {
        vec![host.into()]
    };
    let mut chain = parent.lineage.clone();
    chain.extend(suffix);
    ancestry(&chain.join(","))?;
    Ok(chain)
}
async fn wrap(
    parent: &Arc<Connection>,
    source_profile: &str,
    metadata: &Value,
    label: &str,
    owned: bool,
) -> Result<Value> {
    ensure!(valid_id(source_profile), "下级连接标识无效");
    capability(parent).await?;
    let chain = child_chain(parent, metadata)?;
    let remote_generation = metadata["generation"]
        .as_str()
        .filter(|s| valid_id(s))
        .context("下级代次无效")?;
    let host = metadata["host_id"].as_str().context("下级身份无效")?;
    let id = format!(
        "nested-{}",
        &sha(format!("{}:{source_profile}:{remote_generation}", parent.generation).as_bytes())
            [..32]
    );
    let reg_key = registry_key(&parent.data, &id);
    let existing = registry().lock().await.get(&reg_key).cloned();
    if let Some(existing) = existing.filter(|c| !c.cancel.is_cancelled()) {
        if owned && let Some(n) = &existing.nested {
            n.owned.store(true, std::sync::atomic::Ordering::Release);
            cleanup::register(&existing)?;
        }
        if !metadata["url"]
            .as_str()
            .is_some_and(|u| u.contains("ticket="))
        {
            return Ok(public(&existing, None)["connection"].clone());
        }
        let ticket = crate::types::id("ticket");
        *existing.ticket.lock().await = Some((ticket.clone(), std::time::Instant::now()));
        let mut url = format!("{}/?ticket={ticket}", existing.local);
        if let Some(thread) = metadata["url"]
            .as_str()
            .and_then(|u| url::Url::parse(u).ok())
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "thread")
                    .map(|(_, v)| v.into_owned())
            })
            .filter(|s| valid_id(s))
        {
            url.push_str(&format!("&thread={thread}"));
        }
        return Ok(public(&existing, Some(&url))["connection"].clone());
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let generation = crate::types::id("remote-session");
    let local = format!(
        "http://nexus-remote-{}.localhost:{}",
        &sha(generation.as_bytes())[..32],
        listener.local_addr()?.port()
    );
    let ticket = crate::types::id("ticket");
    let connection = Arc::new(Connection {
        generation: generation.clone(),
        profile_id: id.clone(),
        profile_digest: parent.profile_digest.clone(),
        data: parent.data.clone(),
        store: parent.store.clone(),
        local: local.clone(),
        upstream_url: format!(
            "{}/api/remote-relay/{source_profile}/{remote_generation}/{host}",
            parent.upstream_url
        ),
        upstream_host: parent.upstream_host.clone(),
        upstream_origin: parent.upstream_origin.clone(),
        host_id: host.into(),
        peer_host_id: parent.peer_host_id.clone(),
        lineage: chain,
        nested: Some(Nested {
            parent_profile: parent.profile_id.clone(),
            parent_generation: parent.generation.clone(),
            remote_profile: source_profile.into(),
            remote_generation: remote_generation.into(),
            name: label.chars().take(80).collect(),
            owned: Arc::new(std::sync::atomic::AtomicBool::new(owned)),
            owner_key: sha(
                json!([parent.generation, source_profile, remote_generation])
                    .to_string()
                    .as_bytes(),
            ),
        }),
        relay_capabilities: tokio::sync::OnceCell::new(),
        token: parent.token.clone(),
        cookie_name: format!("nexus_remote_{}", sha(generation.as_bytes())),
        cookie_value: format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
        ticket: Mutex::new(Some((ticket.clone(), std::time::Instant::now()))),
        bootstrap: Mutex::new(None),
        cancel: parent.cancel.child_token(),
        ssh: Mutex::new(None),
    });
    if owned {
        cleanup::register(&connection)?;
    }
    let stale = {
        let mut registry = registry().lock().await;
        registry.retain(|_, c| !(c.nested.is_some() && c.cancel.is_cancelled()));
        ensure!(!parent.cancel.is_cancelled(), "父连接已断开");
        ensure!(
            registry
                .values()
                .filter(|c| c.data == parent.data && c.nested.is_some() && !c.cancel.is_cancelled())
                .count()
                < 24,
            "下级连接数量超过24"
        );
        let mut stale = Vec::new();
        registry.retain(|_, connection| {
            let remove = connection.data == parent.data
                && connection.nested.as_ref().is_some_and(|n| {
                    n.parent_profile == parent.profile_id
                        && n.parent_generation == parent.generation
                        && n.remote_profile == source_profile
                });
            if remove {
                stale.push(connection.clone());
            }
            !remove
        });
        registry.insert(reg_key, connection.clone());
        stale
    };
    for c in stale {
        stop(c).await;
    }
    let cancel = connection.cancel.clone();
    let app = Router::new().fallback(proxy).with_state(connection.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(cancel.cancelled_owned())
            .await;
    });
    let mut url = format!("{local}/?ticket={ticket}");
    if let Some(thread) = metadata["url"]
        .as_str()
        .and_then(|u| url::Url::parse(u).ok())
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "thread")
                .map(|(_, v)| v.into_owned())
        })
        .filter(|s| valid_id(s))
    {
        url.push_str(&format!("&thread={thread}"));
    }
    Ok(public(&connection, Some(&url))["connection"].clone())
}
pub(super) fn candidate(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or("");
    path == "/api/remote-hosts" || path.starts_with("/api/remote-hosts/")
}
pub(super) async fn before(
    connection: &Arc<Connection>,
    method: &reqwest::Method,
    path: &str,
    body: axum::body::Bytes,
) -> std::result::Result<axum::body::Bytes, (StatusCode, String)> {
    let result = async {
        let route = path.split('?').next().unwrap_or("");
        let parts = route.trim_start_matches('/').split('/').collect::<Vec<_>>();
        let is_hosts = parts.starts_with(&["api", "remote-hosts"]);
        let is_handoff = route.contains("/remote-handoff/");
        if method == reqwest::Method::GET && route == "/api/remote-hosts" {
            capability(connection).await?;
        }
        if method != reqwest::Method::POST || (!is_hosts && !is_handoff) || body.is_empty() {
            return Ok(body);
        }
        let mut value: Value = serde_json::from_slice(&body)?;
        if is_hosts && parts.len() == 4 && parts[3] == "connect" {
            capability(connection).await?;
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                peer_request(connection, reqwest::Method::GET, "/api/remote-hosts")?.send(),
            )
            .await??;
            ensure!(response.status().is_success(), "无法核对下级主机配置");
            let profiles = read_json(response, 1_000_000).await?;
            ensure!(profiles["revision"] == value["revision"], "下级设置已变化");
            let target = profiles["profiles"]
                .as_array()
                .and_then(|v| v.iter().find(|p| p["id"] == parts[2]))
                .context("下级主机不存在")?;
            let target = target["expected_host_id"]
                .as_str()
                .context("请先信任下级主机")?;
            ensure!(
                !connection.lineage.iter().any(|id| id == target)
                    && connection.lineage.len() < MAX_HOSTS,
                "下级连接形成回环或超过四跳"
            );
        }
        let source_profile =
            if is_hosts && parts.len() == 4 && matches!(parts[3], "open" | "disconnect") {
                Some(parts[2])
            } else if is_handoff {
                value["profile_id"].as_str()
            } else {
                None
            };
        if let (Some(profile), Some(generation)) = (source_profile, value["generation"].as_str()) {
            let child = registry()
                .lock()
                .await
                .values()
                .find(|c| {
                    c.data == connection.data
                        && !c.cancel.is_cancelled()
                        && c.generation == generation
                        && c.nested.as_ref().is_some_and(|n| {
                            n.parent_profile == connection.profile_id
                                && n.parent_generation == connection.generation
                                && n.remote_profile == profile
                        })
                })
                .cloned()
                .context("下级本机连接代次失效，请刷新");
            match child {
                Ok(child) => {
                    value["generation"] = json!(
                        child
                            .nested
                            .as_ref()
                            .context("下级映射缺失")?
                            .remote_generation
                    );
                }
                Err(error) => anyhow::bail!(error),
            }
        }
        Ok(axum::body::Bytes::from(serde_json::to_vec(&value)?))
    }
    .await;
    result.map_err(|e| (StatusCode::CONFLICT, e.to_string()))
}
pub(super) async fn adapt_response(
    parent: Arc<Connection>,
    path: &str,
    response: reqwest::Response,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    let result = async {
        let status = response.status();
        let mut value = read_json(response, 2_000_000).await?;
        ensure!(!parent.cancel.is_cancelled(), "父连接已断开");
        if status.is_success() {
            let route = path.split('?').next().unwrap_or("");
            if route == "/api/remote-hosts" {
                for key in ["profiles", "nested_connections"] {
                    if let Some(profiles) = value[key].as_array_mut() {
                        for profile in profiles {
                            if profile["connection"].is_object() {
                                let raw = profile["connection"].clone();
                                let id = profile["id"].as_str().context("下级标识缺失")?.to_owned();
                                let label =
                                    profile["name"].as_str().unwrap_or("中继主机").to_owned();
                                match wrap(&parent, &id, &raw, &label, false).await {
                                    Ok(connection) => profile["connection"] = connection,
                                    Err(error) => {
                                        profile["connection"] = Value::Null;
                                        profile["connection_error"] = json!(error.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            } else if value["profile_id"].is_string()
                && value["generation"].is_string()
                && value["host_id"].is_string()
                && value["origin"].is_string()
            {
                let raw = value.clone();
                let id = raw["profile_id"].as_str().context("下级标识缺失")?;
                value = wrap(
                    &parent,
                    id,
                    &raw,
                    "下级远程工作区",
                    route.ends_with("/connect"),
                )
                .await?;
            }
        }
        Ok::<_, anyhow::Error>((status, axum::Json(value)).into_response())
    }
    .await;
    result.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))
}

pub(super) fn relay_view(connection: &Connection, lineage: Vec<String>) -> Arc<Connection> {
    Arc::new(Connection {
        generation: connection.generation.clone(),
        profile_id: connection.profile_id.clone(),
        profile_digest: connection.profile_digest.clone(),
        data: connection.data.clone(),
        store: connection.store.clone(),
        local: connection.local.clone(),
        upstream_url: connection.upstream_url.clone(),
        upstream_host: connection.upstream_host.clone(),
        upstream_origin: connection.upstream_origin.clone(),
        host_id: connection.host_id.clone(),
        peer_host_id: connection.peer_host_id.clone(),
        lineage,
        nested: connection.nested.clone(),
        relay_capabilities: tokio::sync::OnceCell::new(),
        token: connection.token.clone(),
        cookie_name: connection.cookie_name.clone(),
        cookie_value: connection.cookie_value.clone(),
        ticket: Mutex::new(None),
        bootstrap: Mutex::new(None),
        cancel: connection.cancel.clone(),
        ssh: Mutex::new(None),
    })
}
pub(crate) async fn relay(
    State(app): State<Arc<Workbench>>,
    RoutePath(params): RoutePath<HashMap<String, String>>,
    mut request: Request<Body>,
) -> axum::response::Response {
    let result = async {
        let expected = app.desktop_token.get().context("中继须配置私有宿主认证")?;
        let provided = request
            .headers()
            .get("x-workbench-desktop-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        ensure!(
            provided.len() == expected.len()
                && provided
                    .bytes()
                    .zip(expected.bytes())
                    .fold(0u8, |n, (a, b)| n | (a ^ b))
                    == 0,
            "中继认证失败"
        );
        let host = crate::navigation::host_identity(&app)?["host_id"]
            .as_str()
            .context("本机身份缺失")?
            .to_owned();
        ensure!(
            request
                .headers()
                .get("x-workbench-expected-host-id")
                .and_then(|v| v.to_str().ok())
                == Some(host.as_str()),
            "中继入口宿主身份不符"
        );
        let profile = params
            .get("profile")
            .filter(|v| valid_id(v))
            .context("中继连接标识无效")?;
        let generation = params
            .get("generation")
            .filter(|v| valid_id(v))
            .context("中继代次无效")?;
        let target = params.get("host").context("中继目标缺失")?;
        uuid::Uuid::parse_str(target)?;
        let lineage = ancestry(
            request
                .headers()
                .get("x-nexus-relay-ancestors")
                .and_then(|v| v.to_str().ok())
                .context("中继祖先身份缺失")?,
        )?;
        let at = lineage
            .iter()
            .position(|id| id == &host)
            .context("中继链没有当前主机")?;
        let connection = registry()
            .lock()
            .await
            .get(&key(&app, profile))
            .cloned()
            .context("中继连接不存在")?;
        ensure!(
            !connection.cancel.is_cancelled()
                && connection.generation == *generation
                && connection.host_id == *target,
            "中继目标/代次已变化"
        );
        let own = connection
            .lineage
            .iter()
            .position(|id| id == &host)
            .context("连接链不属于当前主机")?;
        let expected_chain = &connection.lineage[own..];
        ensure!(
            lineage.get(at..at + expected_chain.len()) == Some(expected_chain),
            "中继祖先路径与目标连接不符"
        );
        let prefix = format!("/api/remote-relay/{profile}/{generation}/{target}");
        let path = request
            .uri()
            .path()
            .strip_prefix(&prefix)
            .context("中继路径不符")?;
        let path = if path.is_empty() { "/" } else { path };
        safe_path(path)?;
        let path = format!(
            "{path}{}",
            request
                .uri()
                .query()
                .map(|q| format!("?{q}"))
                .unwrap_or_default()
        );
        *request.uri_mut() = path.parse()?;
        let response = forward_upstream(relay_view(&connection, lineage), request, false)
            .await
            .map_err(|(_, text)| anyhow::anyhow!(text))?;
        Ok::<_, anyhow::Error>(response)
    }
    .await;
    match result {
        Ok(mut response) => {
            response.headers_mut().insert(
                "referrer-policy",
                header::HeaderValue::from_static("no-referrer"),
            );
            response
        }
        Err(error) => (
            StatusCode::CONFLICT,
            axum::Json(json!({"detail":error.to_string()})),
        )
            .into_response(),
    }
}
pub(super) async fn local_action(
    app: &Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: &Value,
) -> Result<Option<Value>> {
    if method == "GET" && parts == ["relay-capabilities"] {
        return Ok(Some(
            json!({"relay_protocol":1,"host_id":crate::navigation::host_identity(app)?["host_id"],"max_remote_hops":4}),
        ));
    }
    if method == "GET" && parts == ["nested-connections"] {
        return Ok(Some(
            json!({"profiles":public_locked(&*registry().lock().await,&app.data)}),
        ));
    }
    if method == "POST" && parts == ["nested-open"] {
        let parent = body["parent_profile_id"]
            .as_str()
            .filter(|s| valid_id(s))
            .context("父连接无效")?;
        let generation = body["parent_generation"].as_str().context("父代次缺失")?;
        let raw = body["url"]
            .as_str()
            .filter(|s| s.len() <= 4096)
            .context("下级地址无效")?;
        let url = url::Url::parse(raw)?;
        ensure!(
            url.scheme() == "http"
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.fragment().is_none()
                && url
                    .query_pairs()
                    .all(|(k, _)| matches!(k.as_ref(), "ticket" | "thread"))
                && url.query_pairs().filter(|(k, _)| k == "ticket").count() == 1
                && url.query_pairs().filter(|(k, _)| k == "thread").count() <= 1,
            "下级地址必须绑定已登记会话"
        );
        let origin = url.origin().ascii_serialization();
        let (parent, child) = {
            let all = registry().lock().await;
            let parent = all
                .get(&key(app, parent))
                .filter(|c| c.generation == generation && !c.cancel.is_cancelled())
                .cloned()
                .context("父连接已更新")?;
            let child = all
                .values()
                .find(|c| {
                    c.data == app.data
                        && c.local == origin
                        && !c.cancel.is_cancelled()
                        && c.nested.as_ref().is_some_and(|n| {
                            n.parent_profile == parent.profile_id
                                && n.parent_generation == parent.generation
                        })
                })
                .cloned()
                .context("下级不属于此父窗口的当前连接")?;
            (parent, child)
        };
        ensure!(
            child.lineage.starts_with(&parent.lineage)
                && child.lineage.len() > parent.lineage.len(),
            "下级祖先路径不符"
        );
        let ticket = url
            .query_pairs()
            .find(|(k, _)| k == "ticket")
            .map(|(_, v)| v.into_owned())
            .context("下级票据缺失")?;
        ensure!(
            child
                .ticket
                .lock()
                .await
                .as_ref()
                .is_some_and(|(t, issued)| t == &ticket
                    && issued.elapsed() < std::time::Duration::from_secs(120)),
            "下级票据已使用或过期"
        );
        return Ok(Some(public(&child, Some(raw))["connection"].clone()));
    }
    let Some(profile) = parts.first() else {
        return Ok(None);
    };
    if !profile.starts_with("nested-") {
        return Ok(None);
    }
    let child = registry()
        .lock()
        .await
        .get(&key(app, profile))
        .filter(|c| c.nested.is_some())
        .cloned();
    let Some(child) = child else { return Ok(None) };
    match (method, parts) {
        ("POST", [_, "open"]) => {
            ensure!(
                body["generation"] == child.generation && !child.cancel.is_cancelled(),
                "下级连接已变化"
            );
            let thread = body["thread_id"].as_str();
            ensure!(thread.is_none_or(valid_id), "目标聊天无效");
            let ticket = crate::types::id("ticket");
            *child.ticket.lock().await = Some((ticket.clone(), std::time::Instant::now()));
            let url = format!(
                "{}/?ticket={ticket}{}",
                child.local,
                thread.map(|s| format!("&thread={s}")).unwrap_or_default()
            );
            Ok(Some(public(&child, Some(&url))["connection"].clone()))
        }
        ("POST", [_, "disconnect"]) => {
            ensure!(
                body["generation"] == child.generation,
                "旧页面不能关闭新的下级连接"
            );
            let n = child.nested.as_ref().context("下级记录缺失")?.clone();
            let parent = registry()
                .lock()
                .await
                .get(&registry_key(&child.data, &n.parent_profile))
                .filter(|p| p.generation == n.parent_generation && !p.cancel.is_cancelled())
                .cloned();
            stop(child.clone()).await;
            {
                let mut all = registry().lock().await;
                all.retain(|_, c| {
                    !(c.data == app.data && c.nested.is_some() && c.cancel.is_cancelled())
                });
            }
            n.owned.store(false, std::sync::atomic::Ordering::Release);
            let receipt = cleanup::one(
                child.clone(),
                parent,
                tokio::time::Instant::now() + std::time::Duration::from_secs(4),
            )
            .await?;
            let op = receipt["id"].clone();
            Ok(Some(
                json!({"disconnected":child.profile_id,"upstream_status":receipt["status"],"operation_id":op}),
            ))
        }
        _ => Ok(None),
    }
}

pub(super) async fn release_owned(parent: &Arc<Connection>) {
    let mut all = registry()
        .lock()
        .await
        .values()
        .filter(|c| c.data == parent.data)
        .cloned()
        .collect::<Vec<_>>();
    all.push(parent.clone());
    cleanup::many(&all, Some(parent)).await;
}
pub(super) async fn release_all(all: &[Arc<Connection>]) {
    cleanup::many(all, None).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    struct Host {
        _temp: tempfile::TempDir,
        app: Arc<Workbench>,
        url: String,
        host: String,
        token: String,
        server: tokio::task::JoinHandle<std::io::Result<()>>,
        sensitive: Arc<AtomicUsize>,
    }
    impl Host {
        async fn new() -> Result<Self> {
            let temp = tempfile::tempdir()?;
            let root = temp.path().join("project");
            let web = temp.path().join("web");
            std::fs::create_dir(&root)?;
            std::fs::create_dir(&web)?;
            std::fs::write(web.join("index.html"), "<html>leaf-owned-content</html>")?;
            let app = Workbench::open(temp.path().join("data"), root)?;
            let token = format!("synthetic-{}", uuid::Uuid::new_v4());
            app.desktop_token.set(token.clone()).unwrap();
            let host = crate::navigation::host_identity(&app)?["host_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let address = listener.local_addr()?;
            *app.runtime.address.lock().await = address.to_string();
            let sensitive = Arc::new(AtomicUsize::new(0));
            let counter = sensitive.clone();
            let expected = token.clone();
            let expected_host = host.clone();
            let router = crate::api::router(app.clone(), web)
                .route(
                    "/api/sensitive",
                    axum::routing::any(move || {
                        let counter = counter.clone();
                        async move {
                            counter.fetch_add(1, Ordering::SeqCst);
                            "ancestor-private"
                        }
                    }),
                )
                .route(
                    "/api/tool",
                    axum::routing::post(move |request: Request<Body>| {
                        let token = expected.clone();
                        let host = expected_host.clone();
                        async move {
                            assert_eq!(request.headers()["x-workbench-desktop-token"], token);
                            assert_eq!(request.headers()["x-workbench-expected-host-id"], host);
                            assert!(request.headers().get("cookie").is_none());
                            assert!(request.headers().get("authorization").is_none());
                            request.into_body()
                        }
                    }),
                )
                .route(
                    "/events",
                    axum::routing::get(|| async {
                        Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Body::from("id: leaf\ndata: leaf-event\n\n"))
                            .unwrap()
                    }),
                )
                .route(
                    "/ws",
                    axum::routing::get(|ws: axum::extract::WebSocketUpgrade| async {
                        ws.on_upgrade(|mut socket| async move {
                            while let Some(Ok(message)) = socket.next().await {
                                if socket.send(message).await.is_err() {
                                    break;
                                }
                            }
                        })
                    }),
                );
            let server = tokio::spawn(async move { axum::serve(listener, router).await });
            Ok(Self {
                _temp: temp,
                app,
                url: format!("http://{address}"),
                host,
                token,
                server,
                sensitive,
            })
        }
        async fn add(&self, to: &Self) -> Result<(String, Value)> {
            let revision =
                handle(self.app.clone(), "GET", &[], Value::Null).await?["revision"].clone();
            let value=handle(self.app.clone(),"POST",&[],json!({"revision":revision,"profile":{"name":"nested fixture","transport":"https","url":to.url,"expected_host_id":to.host,"token":to.token,"ssh_host":"","ssh_user":""}})).await?;
            Ok((
                value["profile"]["id"].as_str().unwrap().into(),
                value["revision"].clone(),
            ))
        }
        async fn close(&self) {
            shutdown(&self.app).await;
            self.server.abort();
        }
    }
    fn client(values: &[&Value]) -> Result<reqwest::Client> {
        let mut b = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        for value in values {
            let u = url::Url::parse(value["origin"].as_str().unwrap())?;
            b = b.resolve(
                u.host_str().unwrap(),
                std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, u.port().unwrap())),
            );
        }
        Ok(b.build()?)
    }
    async fn auth(http: &reqwest::Client, value: &Value) -> Result<String> {
        let response = http.get(value["url"].as_str().unwrap()).send().await?;
        assert_eq!(response.status(), 200);
        let html = response.text().await?;
        let token = html
            .split("const bootstrapToken=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let token: String = serde_json::from_str(token)?;
        let response = http
            .post(format!(
                "{}/__remote/ready",
                value["origin"].as_str().unwrap()
            ))
            .header("origin", value["origin"].as_str().unwrap())
            .header("x-nexus-bootstrap", token)
            .send()
            .await?;
        assert_eq!(response.status(), 204);
        Ok(response.headers()["set-cookie"]
            .to_str()?
            .split(';')
            .next()
            .unwrap()
            .into())
    }
    async fn raw(origin: &str, cookie: &str, path: &str, upgrade: bool) -> Result<String> {
        let url = url::Url::parse(origin)?;
        let mut socket =
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, url.port().unwrap()))
                .await?;
        let upgrade = if upgrade {
            "Upgrade: websocket\r\nConnection: upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
        } else {
            "Connection: close\r\n"
        };
        socket.write_all(format!("GET {path} HTTP/1.1\r\nHost: {}:{}\r\nOrigin: {origin}\r\nCookie: {cookie}\r\n{upgrade}\r\n",url.host_str().unwrap(),url.port().unwrap()).as_bytes()).await?;
        let mut bytes = vec![0; 8192];
        let read = tokio::time::timeout(std::time::Duration::from_secs(3), socket.read(&mut bytes))
            .await??;
        Ok(String::from_utf8_lossy(&bytes[..read]).into())
    }
    #[tokio::test]
    async fn four_hosts_keep_transports_scope_and_cleanup_owned_descendants_before_ancestors()
    -> Result<()> {
        let root = Host::new().await?;
        let a = Host::new().await?;
        let b = Host::new().await?;
        let c = Host::new().await?;
        let (bc, br) = b.add(&c).await?;
        let (preexisting, pre_rev) = a.add(&b).await?;
        handle(
            a.app.clone(),
            "POST",
            &[&preexisting, "connect"],
            json!({"revision":pre_rev,"reviewed":true}),
        )
        .await?;
        let (ab, _) = a.add(&b).await?;
        let (cycle, ar) = a.add(&root).await?;
        let (ra, rr) = root.add(&a).await?;
        let parent = handle(
            root.app.clone(),
            "POST",
            &[&ra, "connect"],
            json!({"revision":rr,"reviewed":true}),
        )
        .await?;
        let hp = client(&[&parent])?;
        let pc = auth(&hp, &parent).await?;
        let origin = parent["origin"].as_str().unwrap();
        let before: Value = hp
            .get(format!("{origin}/api/remote-hosts"))
            .header("cookie", &pc)
            .send()
            .await?
            .json()
            .await?;
        assert!(
            before["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == preexisting && p["connection"].is_object())
        );
        let denied = hp
            .post(format!("{origin}/api/remote-hosts/{cycle}/connect"))
            .header("origin", origin)
            .header("cookie", &pc)
            .json(&json!({"revision":ar,"reviewed":true}))
            .send()
            .await?;
        assert_eq!(denied.status(), 409);
        assert!(!registry().lock().await.contains_key(&key(&a.app, &cycle)));
        for action in ["%63onnect", "%2563onnect", "connect/"] {
            let rejected = hp
                .post(format!("{origin}/api/remote-hosts/{cycle}/{action}"))
                .header("origin", origin)
                .header("cookie", &pc)
                .json(&json!({"revision":ar,"reviewed":true}))
                .send()
                .await?;
            assert!(rejected.status().is_client_error());
            assert!(!registry().lock().await.contains_key(&key(&a.app, &cycle)));
        }
        let response = hp
            .post(format!("{origin}/api/remote-hosts/{ab}/connect"))
            .header("origin", origin)
            .header("cookie", &pc)
            .json(&json!({"revision":ar,"reviewed":true}))
            .send()
            .await?;
        assert!(response.status().is_success(), "{}", response.text().await?);
        let leaf: Value = response.json().await?;
        assert_eq!(leaf["host_id"], b.host);
        assert_ne!(leaf["profile_id"], ab);
        assert_eq!(leaf["lineage"], json!([root.host, a.host, b.host]));
        let source = registry()
            .lock()
            .await
            .get(&key(&a.app, &ab))
            .unwrap()
            .clone();
        assert_ne!(leaf["origin"], source.local);
        assert!(!leaf.to_string().contains(&a.token));
        assert!(!leaf.to_string().contains(&b.token));
        let bad = local_action(
            &root.app,
            "POST",
            &["nested-open"],
            &json!({"parent_profile_id":ra,"parent_generation":"stale","url":leaf["url"]}),
        )
        .await;
        assert!(bad.is_err());
        assert!(local_action(&root.app,"POST",&["nested-open"],&json!({"parent_profile_id":ra,"parent_generation":parent["generation"],"url":leaf["url"]})).await?.is_some());
        let metadata: Value = hp
            .get(format!("{origin}/api/remote-hosts"))
            .header("cookie", &pc)
            .send()
            .await?
            .json()
            .await?;
        assert!(
            metadata["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["connection"]["generation"] == leaf["generation"])
        );
        let hl = client(&[&leaf])?;
        let lc = auth(&hl, &leaf).await?;
        let lo = leaf["origin"].as_str().unwrap();
        assert_eq!(hl.get(lo).header("cookie", &pc).send().await?.status(), 401);
        let response = hl
            .post(format!("{lo}/api/tool"))
            .header("origin", lo)
            .header("cookie", &lc)
            .header("authorization", "Bearer renderer-never-forward")
            .body(vec![0, 1, 2, 255])
            .send()
            .await?;
        assert_eq!(response.bytes().await?.as_ref(), &[0, 1, 2, 255]);
        assert_eq!(
            hl.get(format!("{lo}/events"))
                .header("cookie", &lc)
                .send()
                .await?
                .text()
                .await?,
            "id: leaf\ndata: leaf-event\n\n"
        );
        let response = hl
            .post(format!("{lo}/api/remote-hosts/{bc}/connect"))
            .header("origin", lo)
            .header("cookie", &lc)
            .json(&json!({"revision":br,"reviewed":true}))
            .send()
            .await?;
        assert!(response.status().is_success(), "{}", response.text().await?);
        let deepest: Value = response.json().await?;
        assert_eq!(
            deepest["lineage"],
            json!([root.host, a.host, b.host, c.host])
        );
        for path in [
            "/../../api/sensitive",
            "/%2e%2e/%2e%2e/api/sensitive",
            "/%252e%252e/api/sensitive",
            "/%2f..%2fapi/sensitive",
            "/..\\api/sensitive",
        ] {
            for upgrade in [false, true] {
                let response = raw(lo, &lc, path, upgrade).await?;
                assert!(
                    response.starts_with("HTTP/1.1 400") || response.starts_with("HTTP/1.1 403"),
                    "{path} {response}"
                );
            }
        }
        assert_eq!(a.sensitive.load(Ordering::SeqCst), 0);
        assert_eq!(b.sensitive.load(Ordering::SeqCst), 0);
        use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
        let mut request = (lo.replacen("http://", "ws://", 1) + "/ws").into_client_request()?;
        request.headers_mut().insert("origin", lo.parse()?);
        request.headers_mut().insert("cookie", lc.parse()?);
        let port = url::Url::parse(lo)?.port().unwrap();
        let (mut ws, _) = tokio_tungstenite::client_async(
            request,
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).await?,
        )
        .await?;
        ws.send(Message::Binary(vec![1, 3, 5].into())).await?;
        assert_eq!(
            ws.next().await.transpose()?,
            Some(Message::Binary(vec![1, 3, 5].into()))
        );
        handle(
            root.app.clone(),
            "POST",
            &[&ra, "disconnect"],
            json!({"generation":parent["generation"]}),
        )
        .await?;
        let end = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next()).await?;
        assert!(
            end.is_none() || end.is_some_and(|m| m.is_err() || matches!(m, Ok(Message::Close(_))))
        );
        assert!(public_locked(&*registry().lock().await, &root.app.data).is_empty());
        assert!(!registry().lock().await.contains_key(&key(&a.app, &ab)));
        assert!(!registry().lock().await.contains_key(&key(&b.app, &bc)));
        assert!(
            registry()
                .lock()
                .await
                .contains_key(&key(&a.app, &preexisting))
        );
        let receipts = root.app.store.entities("remote_nested_disconnect")?;
        assert_eq!(receipts.len(), 2);
        assert_eq!(receipts[0]["status"], "completed");
        let owners = root.app.store.entities("remote_nested_owner")?;
        assert_eq!(owners.len(), 2);
        assert_eq!(owners[0]["status"], "closed");
        // A newly created upstream generation must survive cleanup from its old
        // parent. The exact-generation request is rejected and remains unknown.
        let parent2 = handle(
            root.app.clone(),
            "POST",
            &[&ra, "connect"],
            json!({"revision":rr,"reviewed":true}),
        )
        .await?;
        let hp2 = client(&[&parent2])?;
        let pc2 = auth(&hp2, &parent2).await?;
        let origin2 = parent2["origin"].as_str().unwrap();
        let response = hp2
            .post(format!("{origin2}/api/remote-hosts/{ab}/connect"))
            .header("origin", origin2)
            .header("cookie", &pc2)
            .json(&json!({"revision":ar,"reviewed":true}))
            .send()
            .await?;
        assert!(response.status().is_success());
        let replacement = handle(
            a.app.clone(),
            "POST",
            &[&ab, "connect"],
            json!({"revision":ar,"reviewed":true}),
        )
        .await?;
        handle(
            root.app.clone(),
            "POST",
            &[&ra, "disconnect"],
            json!({"generation":parent2["generation"]}),
        )
        .await?;
        assert_eq!(
            registry()
                .lock()
                .await
                .get(&key(&a.app, &ab))
                .unwrap()
                .generation,
            replacement["generation"].as_str().unwrap()
        );
        let receipts = root.app.store.entities("remote_nested_disconnect")?;
        assert_eq!(receipts.len(), 3);
        assert_eq!(
            receipts.iter().filter(|r| r["status"] == "unknown").count(),
            1
        );
        assert!(
            registry()
                .lock()
                .await
                .contains_key(&key(&a.app, &preexisting))
        );

        root.close().await;
        a.close().await;
        b.close().await;
        c.close().await;
        Ok(())
    }
    #[test]
    fn normalized_relay_paths_reject_encoded_separators_dots_and_ancestor_cycles() {
        for path in [
            "//api/private",
            "/../api/private",
            "/%2e%2e/api/private",
            "/%252e%252e/api/private",
            "/%2fapi/private",
            "/x%5c../private",
            "/x#fragment",
        ] {
            assert!(safe_path(path).is_err(), "{path}");
        }
        assert!(safe_path("/assets/%E6%96%87%E4%BB%B6?line=1").is_ok());
        assert!(
            safe_path("/api/integrations/skills/local%3Askill-name?workspace_id=default").is_ok()
        );
        assert!(
            ancestry("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa,aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
                .is_err()
        );
    }
    #[tokio::test]
    async fn cold_owned_generation_becomes_unknown_without_network_or_replay() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let data = temp.path().join("data");
        {
            let app = Workbench::open(data.clone(), root.clone())?;
            app.store.put("remote_nested_owner","owned-cold",json!({"id":"owned-cold","host_id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","remote_profile_id":"remote-owned","remote_generation":"original","status":"active","automatic_retry":false}))?;
        }
        let app = Workbench::open(data, root)?;
        let record = app
            .store
            .entity("remote_nested_owner", "owned-cold")?
            .unwrap();
        assert_eq!(record["status"], "unknown");
        assert_eq!(record["automatic_retry"], false);
        assert!(registry().lock().await.values().all(|c| c.data != app.data));
        Ok(())
    }
}
