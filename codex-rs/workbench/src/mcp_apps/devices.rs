//! Per-view loopback origins: no host API, credentials or shared origin storage.
use super::*;
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
type Key = (PathBuf, String, String);
struct Lease {
    metadata: Value,
    cancel: CancellationToken,
    done: CancellationToken,
}
fn leases() -> &'static Mutex<HashMap<Key, Lease>> {
    static L: OnceLock<Mutex<HashMap<Key, Lease>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}
fn fresh(meta: &Value) -> bool {
    meta["expires_at"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .is_some_and(|t| t > chrono::Utc::now())
}
pub fn invalidate(app: &Workbench, id: &str) {
    if let Ok(mut all) = leases().lock() {
        let keys = all
            .keys()
            .filter(|(data, app_id, _)| data == &app.data && app_id == id)
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(lease) = all.remove(&key) {
                lease.cancel.cancel();
            }
        }
    }
}
pub async fn shutdown(app: &Workbench) {
    let mut pending = Vec::new();
    if let Ok(mut all) = leases().lock() {
        let keys = all
            .keys()
            .filter(|(data, _, _)| data == &app.data)
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(lease) = all.remove(&key) {
                lease.cancel.cancel();
                pending.push(lease.done);
            }
        }
    }
    futures::future::join_all(pending.into_iter().map(|done| async move {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), done.cancelled()).await;
    }))
    .await;
}
fn checked(app: &Workbench, id: &str, body: &Value) -> Result<(Value, Vec<String>)> {
    let item = bound(
        app,
        id,
        body["project_id"].as_str().unwrap_or(""),
        body["thread_id"].as_str().unwrap_or(""),
    )?;
    authority(app, &item)?;
    ensure!(
        item["status"] == "ready"
            && body["view_id"] == item["view_id"]
            && body["policy_digest"] == network::digest(&item),
        "设备视图或声明已变化"
    );
    let approval = &item["device_approval"];
    ensure!(
        approval["view_id"] == item["view_id"] && approval["digest"] == network::digest(&item),
        "设备能力尚未审核"
    );
    let permissions = approval["permissions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("设备授权无效"))?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ensure!(
        !permissions.is_empty()
            && permissions.iter().all(|p| item["device_permissions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == p))),
        "设备授权已撤销"
    );
    Ok((item, permissions))
}
pub async fn approve(app: Arc<Workbench>, id: &str, body: &Value) -> Result<Value> {
    let mut item = bound(
        &app,
        id,
        body["project_id"].as_str().unwrap_or(""),
        body["thread_id"].as_str().unwrap_or(""),
    )?;
    authority(&app, &item)?;
    ensure!(
        body["view_id"] == item["view_id"] && body["policy_digest"] == network::digest(&item),
        "设备内容或声明已变化，请重新审核"
    );
    let mut selected = body["permissions"]
        .as_array()
        .filter(|a| a.len() <= 4)
        .ok_or_else(|| anyhow::anyhow!("设备能力须为数组"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("设备能力无效"))
        })
        .collect::<Result<Vec<_>>>()?;
    selected.sort();
    selected.dedup();
    ensure!(
        selected.is_empty() || body["reviewed"] == true,
        "请逐项审核设备权限"
    );
    for name in &selected {
        ensure!(
            matches!(
                name.as_str(),
                "camera" | "microphone" | "geolocation" | "clipboardWrite"
            ) && item["device_permissions"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == name)),
            "只能授予App声明的标准设备能力"
        );
    }
    let expected = item.clone();
    item["device_approval"] = json!({"view_id":item["view_id"],"digest":network::digest(&item),"permissions":selected,"at":crate::types::now()});
    ensure!(
        app.store.compare_and_put("mcp_app", id, &expected, &item)?,
        "App状态已变化，请重新审核"
    );
    invalidate(&app, id);
    Ok(
        json!({"view_id":item["view_id"],"policy_digest":network::digest(&item),"permissions":selected}),
    )
}
pub async fn status(app: &Workbench, id: &str, body: &Value) -> Result<Value> {
    let (item, permissions) = checked(app, id, body)?;
    let generation = body["generation"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("设备视图generation缺失"))?;
    let mut all = leases()
        .lock()
        .map_err(|_| anyhow::anyhow!("设备视图注册表不可用"))?;
    let key = (app.data.clone(), id.into(), generation.into());
    let valid = all.get(&key).is_some_and(|lease| {
        fresh(&lease.metadata)
            && lease.metadata["view_id"] == item["view_id"]
            && lease.metadata["policy_digest"] == network::digest(&item)
            && lease.metadata["permissions"] == json!(permissions)
            && lease.metadata["network_enabled"] == network::approved(&item)
    });
    if !valid {
        if let Some(lease) = all.remove(&key) {
            lease.cancel.cancel();
        }
        anyhow::bail!("设备视图已过期、关闭或权限已变化")
    }
    Ok(all
        .get(&key)
        .ok_or_else(|| anyhow::anyhow!("设备视图已关闭"))?
        .metadata
        .clone())
}
fn json_script(value: &Value) -> Result<String> {
    Ok(serde_json::to_string(value)?
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026"))
}
pub async fn create(app: Arc<Workbench>, id: &str, body: &Value) -> Result<Value> {
    if body["close"] == true {
        let generation = body["generation"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("设备视图generation缺失"))?;
        let mut all = leases()
            .lock()
            .map_err(|_| anyhow::anyhow!("设备视图注册表不可用"))?;
        let key = (app.data.clone(), id.into(), generation.into());
        if let Some(lease) = all.get(&key) {
            ensure!(
                lease.metadata["project_id"] == body["project_id"]
                    && lease.metadata["thread_id"] == body["thread_id"]
                    && lease.metadata["view_id"] == body["view_id"],
                "设备视图不属于当前聊天"
            );
        }
        if let Some(lease) = all.remove(&key) {
            lease.cancel.cancel();
        }
        return Ok(json!({"closed":true}));
    }
    let (item, permissions) = checked(&app, id, body)?;
    let instance = body["instance"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("设备视图实例无效"))?;
    let backend = app.runtime.address.lock().await.clone();
    let parent_origins = backend
        .parse::<std::net::SocketAddr>()
        .ok()
        .map(|address| {
            format!(
                "http://127.0.0.1:{} http://localhost:{}",
                address.port(),
                address.port()
            )
        })
        .unwrap_or_default();
    let mut all = leases()
        .lock()
        .map_err(|_| anyhow::anyhow!("设备视图注册表不可用"))?;
    if let Some((_, lease)) = all.iter().find(|((data, _, _), l)| {
        data == &app.data
            && l.metadata["id"] == id
            && l.metadata["instance"] == instance
            && l.metadata["view_id"] == item["view_id"]
            && l.metadata["permissions"] == json!(permissions)
            && l.metadata["policy_digest"] == network::digest(&item)
            && l.metadata["network_enabled"] == network::approved(&item)
            && fresh(&l.metadata)
    }) {
        return Ok(lease.metadata.clone());
    }
    let stale = all
        .iter()
        .filter(|((data, app_id, _), l)| {
            data == &app.data
                && (!fresh(&l.metadata) || app_id == id && l.metadata["instance"] == instance)
        })
        .map(|(k, _)| k.clone())
        .collect::<Vec<_>>();
    for key in stale {
        if let Some(lease) = all.remove(&key) {
            lease.cancel.cancel();
        }
    }
    ensure!(
        all.keys().filter(|(data, _, _)| data == &app.data).count() < 8,
        "设备视图最多8个，请关闭不再使用的视图"
    );
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let generation = uuid::Uuid::new_v4().to_string();
    let nonce = uuid::Uuid::new_v4().to_string();
    let origin = format!("http://nexus-mcp-{generation}.localhost:{}", address.port());
    let route = format!("/view/{nonce}");
    let expires = chrono::Utc::now() + chrono::Duration::minutes(5);
    let metadata = json!({"id":id,"view_id":item["view_id"],"policy_digest":network::digest(&item),"project_id":item["project_id"],"thread_id":item["thread_id"],"generation":generation,"instance":instance,"origin":origin,"url":format!("{origin}{route}"),"permissions":permissions,"expires_at":expires.to_rfc3339(),"network_enabled":network::approved(&item)});
    let policy = network::policy(&item)?;
    let html = include_str!("network-proxy.html")
        .replace("__NEXUS_POLICY_JSON__", &json_script(&json!(policy))?)
        .replace("__NEXUS_META_POLICY__", &policy.replace('"', "&quot;"))
        .replace(
            "__NEXUS_PERMISSIONS_JSON__",
            &json_script(&json!(permissions))?,
        )
        .replace(
            "__NEXUS_DEVICE_ORIGIN_JSON__",
            &json_script(&json!(origin))?,
        )
        .replace("__NEXUS_FROZEN_HTML_JSON__", &json_script(&item["html"])?);
    let capability = |name: &str| {
        if permissions.iter().any(|p| p == name) {
            "(self)"
        } else {
            "()"
        }
    };
    let permission_policy = format!(
        "camera={}, microphone={}, geolocation={}, clipboard-write={}",
        capability("camera"),
        capability("microphone"),
        capability("geolocation"),
        capability("clipboardWrite")
    );
    let server_app = app.clone();
    let server_id = id.to_owned();
    let server_meta = metadata.clone();
    let host = format!("nexus-mcp-{generation}.localhost:{}", address.port());
    let csp = format!("{policy}; frame-ancestors 'self' app://workbench {parent_origins}");
    let router = Router::new().fallback(any(move |request: Request<Body>| {
        let app = server_app.clone();
        let id = server_id.clone();
        let meta = server_meta.clone();
        let html = html.clone();
        let host = host.clone();
        let csp = csp.clone();
        let path = route.clone();
        let permission_policy = permission_policy.clone();
        async move {
            if request.method() != axum::http::Method::GET
                || request.uri().path() != path
                || request.uri().query().is_some()
                || request
                    .headers()
                    .get(header::HOST)
                    .and_then(|v| v.to_str().ok())
                    != Some(host.as_str())
                || status(&app, &id, &meta).await.is_err()
            {
                return StatusCode::FORBIDDEN.into_response();
            }
            Response::builder()
                .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-content-type-options", "nosniff")
                .header("referrer-policy", "no-referrer")
                .header("origin-agent-cluster", "?1")
                .header("permissions-policy", permission_policy)
                .header("content-security-policy", csp)
                .body(Body::from(html))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let done = CancellationToken::new();
    let finished = done.clone();
    let key = (app.data.clone(), id.into(), generation);
    all.insert(
        key.clone(),
        Lease {
            metadata: metadata.clone(),
            cancel,
            done,
        },
    );
    drop(all);
    let monitor_app = app.clone();
    let monitor_id = id.to_owned();
    let monitor_meta = metadata.clone();
    tokio::spawn(async move {
        let expiration = async move {
            loop {
                tokio::select! {_=stop.cancelled()=>break,_=tokio::time::sleep(std::time::Duration::from_millis(250))=>{if status(&monitor_app,&monitor_id,&monitor_meta).await.is_err(){break}}}
            }
        };
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(expiration)
            .await;
        if let Ok(mut all) = leases().lock() {
            all.remove(&key);
        }
        finished.cancel();
    });
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn device_origins_are_separate_scoped_revocable_and_have_no_host_api() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        app.store.put("thread","chat",json!({"id":"chat","workspace_id":"default","isolation":"shared","role":null,"archived":false}))?;
        app.store.put("connector","connector",json!({"id":"connector","connected":true,"transport":"http","url":"http://127.0.0.1:1/mcp","tools":[{"name":"show","policy":"read","inputSchema":{"type":"object"}}]}))?;
        app.store.put("plugin","plugin",json!({"id":"plugin","global_enabled":true,"connector":true,"connector_id":"connector"}))?;
        let source = crate::integrations::tool_snapshot(&app, "default")?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("tool missing"))?;
        let item = json!({"id":"device-app","project_id":"default","thread_id":"chat","root":app.default_workspace,"status":"ready","view_id":"device-view","connector_id":"connector","source_tool":"show","fingerprint":source["fingerprint"],"html":"<!doctype html><p>approved-device</p>","device_permissions":["microphone"],"network_policy":{"connectDomains":["wss://stream.example.com"],"resourceDomains":["https://*.example.com"],"frameDomains":[]}});
        app.store.put("mcp_app", "device-app", item)?;
        let scope = json!({"project_id":"default","thread_id":"chat"});
        let review = network::network_policy(&app, "device-app", &scope)?;
        let mut body = json!({"project_id":"default","thread_id":"chat","view_id":review["view_id"],"policy_digest":review["policy_digest"],"instance":"first-instance"});
        assert!(create(app.clone(), "device-app", &body).await.is_err());
        body["permissions"] = json!(["camera"]);
        body["reviewed"] = json!(true);
        assert!(approve(app.clone(), "device-app", &body).await.is_err());
        body["permissions"] = json!(["microphone"]);
        approve(app.clone(), "device-app", &body).await?;
        let first = create(app.clone(), "device-app", &body).await?;
        assert_eq!(first["permissions"], json!(["microphone"]));
        assert_eq!(
            create(app.clone(), "device-app", &body).await?["generation"],
            first["generation"]
        );
        let url = url::Url::parse(first["url"].as_str().unwrap())?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .resolve(
                url.host_str().unwrap(),
                std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, url.port().unwrap())),
            )
            .build()?;
        let response = client.get(first["url"].as_str().unwrap()).send().await?;
        assert!(response.status().is_success());
        assert_eq!(response.headers()["origin-agent-cluster"], "?1");
        assert!(
            response.headers()["permissions-policy"]
                .to_str()?
                .contains("camera=()")
        );
        let html = response.text().await?;
        assert!(html.contains("approved-device"));
        assert!(html.contains("allow-scripts allow-same-origin"));
        let other = client
            .get(format!(
                "{}/api/model-settings",
                first["origin"].as_str().unwrap()
            ))
            .send()
            .await?;
        assert_eq!(other.status().as_u16(), 403);
        let forged = client
            .get(first["url"].as_str().unwrap())
            .header("host", "attacker.example")
            .send()
            .await?;
        assert_eq!(forged.status().as_u16(), 403);
        body["instance"] = json!("second-instance");
        let second = create(app.clone(), "device-app", &body).await?;
        assert_ne!(first["origin"], second["origin"]);
        assert_ne!(first["generation"], second["generation"]);
        let mut query = first.clone();
        assert!(status(&app, "device-app", &query).await.is_ok());
        query["thread_id"] = json!("other");
        assert!(status(&app, "device-app", &query).await.is_err());
        let mut close = first.clone();
        close["close"] = json!(true);
        create(app.clone(), "device-app", &close).await?;
        assert!(status(&app, "device-app", &first).await.is_err());
        assert!(status(&app, "device-app", &second).await.is_ok());
        {
            let mut all = leases().lock().unwrap();
            let key = (
                app.data.clone(),
                "device-app".into(),
                second["generation"].as_str().unwrap().to_owned(),
            );
            all.get_mut(&key).unwrap().metadata["expires_at"] =
                json!((chrono::Utc::now() - chrono::Duration::seconds(1)).to_rfc3339());
        }
        assert!(
            status(&app, "device-app", &second).await.is_err(),
            "expired device origin cannot be reused"
        );
        body["permissions"] = json!([]);
        body["reviewed"] = json!(false);
        approve(app.clone(), "device-app", &body).await?;
        assert!(status(&app, "device-app", &second).await.is_err());
        assert!(create(app.clone(), "device-app", &body).await.is_err());
        shutdown(&app).await;
        Ok(())
    }
}
