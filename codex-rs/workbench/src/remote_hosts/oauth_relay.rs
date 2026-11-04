//! A short-lived local endpoint for one native remote connector OAuth callback.
//! It is not a localhost proxy: the remote destination is a fixed authenticated
//! connector callback API, and the provider's registered redirect URI is intact.
use super::{Connection, peer_request};
use crate::{
    oauth_callback::Callback,
    types::{sha, valid_id},
};
use anyhow::{Result, ensure};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{Request, Response, StatusCode, header},
    response::IntoResponse,
};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;
const TTL: Duration = Duration::from_secs(180);
const BODY_LIMIT: usize = 128_000;
#[derive(Clone)]
struct Outcome {
    digest: String,
    status: String,
}
struct Relay {
    connection: Arc<Connection>,
    callback: Callback,
    connector: String,
    operation: String,
    revision: String,
    created: Instant,
    cancel: CancellationToken,
    outcome: Mutex<Option<Outcome>>,
}
fn claim_key(connection: &Connection, connector: &str, operation: &str, revision: &str) -> String {
    sha(
        serde_json::json!([connection.host_id, connector, operation, revision])
            .to_string()
            .as_bytes(),
    )
}
struct LocalClaim {
    store: crate::store::Store,
    key: String,
    active: bool,
}
impl Drop for LocalClaim {
    fn drop(&mut self) {
        if self.active
            && let Ok(Some(mut record)) = self.store.entity("remote_oauth_callback", &self.key)
            && record["status"] == "claimed"
        {
            record["status"] = json!("unknown");
            record["finished_at"] = json!(crate::types::now());
            let _ = self.store.put("remote_oauth_callback", &self.key, record);
        }
    }
}
fn claim_gate() -> &'static Semaphore {
    static GATE: OnceLock<Semaphore> = OnceLock::new();
    GATE.get_or_init(|| Semaphore::new(1))
}
fn registry() -> &'static Mutex<HashMap<String, Arc<Relay>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<Relay>>>> = OnceLock::new();
    REGISTRY.get_or_init(Default::default)
}
fn relay_key(connection: &Connection, connector: &str, operation: &str) -> String {
    sha(format!(
        "{}:{}:{}:{connector}:{operation}",
        connection.data.display(),
        connection.generation,
        connection.host_id
    )
    .as_bytes())
}
pub(super) fn is_candidate(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or("");
    path.starts_with("/api/integrations/")
        && (path.contains("/connectors/")
            || path.contains("/connections/")
            || path.contains("/connection/"))
        && (path.ends_with("/oauth")
            || path.ends_with("/oauth/start")
            || path.ends_with("/oauth/clear"))
}
fn path_connector(path: &str) -> Option<&str> {
    let parts = path.split('?').next()?.split('/').collect::<Vec<_>>();
    parts.iter().enumerate().find_map(|(at, part)| {
        if !matches!(*part, "connectors" | "connections")
            || parts.get(at + 2) != Some(&"oauth")
            || !(parts.len() == at + 3
                || parts.len() == at + 4
                    && matches!(parts.get(at + 3).copied(), Some("start" | "clear")))
        {
            return None;
        }
        parts.get(at + 1).copied().filter(|id| valid_id(id))
    })
}
fn json_response(
    connection: &Connection,
    status: StatusCode,
    value: Value,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header("referrer-policy", "no-referrer")
        .header("origin-agent-cluster", "?1")
        .header("x-content-type-options", "nosniff")
        .header("x-nexus-remote-host", &connection.host_id)
        .header("x-nexus-remote-generation", &connection.generation)
        .body(Body::from(value.to_string()))
        .map_err(|_| (StatusCode::BAD_GATEWAY, "远程OAuth响应构造失败".into()))
}
async fn prepare(connection: Arc<Connection>, value: &Value) -> Result<Arc<Relay>> {
    ensure!(!connection.cancel.is_cancelled(), "远程连接已断开");
    let connector = value["connector_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("远端OAuth缺少连接身份"))?;
    let operation = value["operation_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("远端OAuth操作身份无效"))?;
    let revision = value["connector_revision"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| anyhow::anyhow!("远端OAuth连接修订无效"))?;
    let callback = Callback::from_authorization(
        value["authorization_url"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("远端OAuth授权地址缺失"))?,
    )?;
    let issued = value["authorization_issued_at"]
        .as_str()
        .or_else(|| value["created_at"].as_str())
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .ok_or_else(|| anyhow::anyhow!("远端OAuth操作时效无效"))?;
    let age = chrono::Utc::now().signed_duration_since(issued);
    ensure!(
        age >= chrono::Duration::zero() && age < chrono::Duration::seconds(TTL.as_secs() as i64),
        "远端OAuth操作已过期"
    );
    let created = Instant::now()
        .checked_sub(age.to_std()?)
        .ok_or_else(|| anyhow::anyhow!("远端OAuth操作时效无效"))?;
    let key = relay_key(&connection, connector, operation);
    let (listener, relay) = {
        let mut entries = registry().lock().await;
        entries.retain(|_, relay| !relay.cancel.is_cancelled() && relay.created.elapsed() < TTL);
        if let Some(existing) = entries.get(&key) {
            ensure!(
                existing.revision == revision
                    && existing.callback.authorization_digest == callback.authorization_digest,
                "同一远端OAuth操作的内容已变化"
            );
            return Ok(existing.clone());
        }
        ensure!(
            entries
                .values()
                .filter(|relay| relay.connection.data == connection.data)
                .count()
                < 8,
            "本地主机同时最多8个远程OAuth回调"
        );
        let port = callback
            .target
            .port()
            .ok_or_else(|| anyhow::anyhow!("远端OAuth回调端口缺失"))?;
        let ip = match callback.target.host() {
            Some(url::Host::Ipv4(ip)) => std::net::IpAddr::V4(ip),
            Some(url::Host::Ipv6(ip)) => std::net::IpAddr::V6(ip),
            _ => anyhow::bail!("OAuth回调不是字面loopback"),
        };
        // The destination is a validated literal loopback SocketAddr, so binding is
        // a local syscall without DNS or asynchronous IO. Keep the original atomic
        // registry claim/bind order rather than racing a second operation's port.
        let listener = std::net::TcpListener::bind(std::net::SocketAddr::new(ip, port))
            .map_err(|_| anyhow::anyhow!("本机OAuth回调端口不可用；未占用或停止其他服务"))?;
        listener.set_nonblocking(true)?;
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let relay = Arc::new(Relay {
            connection: connection.clone(),
            callback,
            connector: connector.into(),
            operation: operation.into(),
            revision: revision.into(),
            created,
            cancel: connection.cancel.child_token(),
            outcome: Mutex::new(None),
        });
        entries.insert(key.clone(), relay.clone());
        (listener, relay)
    };
    let owned = relay.clone();
    tokio::spawn(async move {
        let shutdown = owned.cancel.clone();
        let remaining = TTL.saturating_sub(owned.created.elapsed());
        let router = Router::new().fallback(receive).with_state(owned.clone());
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                tokio::select! {_=shutdown.cancelled()=>{},_=tokio::time::sleep(remaining)=>{}}
            })
            .await;
        owned.cancel.cancel();
        let mut entries = registry().lock().await;
        if entries
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, &owned))
        {
            entries.remove(&key);
        }
    });
    Ok(relay)
}
pub(super) async fn intercept(
    connection: Arc<Connection>,
    path: &str,
    response: reqwest::Response,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    let status = response.status();
    let bytes=tokio::select!{biased;_=connection.cancel.cancelled()=>return Err((StatusCode::GONE,"远程连接已断开".into())),bytes=tokio::time::timeout(Duration::from_secs(10),async{
  let mut stream=response.bytes_stream();let mut bytes=Vec::new();while let Some(chunk)=stream.next().await{let chunk=chunk.map_err(|_|())?;if bytes.len()+chunk.len()>BODY_LIMIT{return Err(())}bytes.extend_from_slice(&chunk);}Ok::<_,()>(bytes)
 })=>bytes}.map_err(|_|(StatusCode::GATEWAY_TIMEOUT,"远程OAuth响应超时".into()))?.map_err(|_|(StatusCode::BAD_GATEWAY,"远程OAuth响应过大或中断".into()))?;
    let mut value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| (StatusCode::BAD_GATEWAY, "远程OAuth响应不是有效JSON".into()))?;
    if !value.is_object() {
        return Err((StatusCode::BAD_GATEWAY, "远程OAuth响应不是对象".into()));
    }
    let connector = path_connector(path)
        .or_else(|| {
            let parts = path.split('?').next()?.split('/').collect::<Vec<_>>();
            if parts.len() >= 7
                && parts.get(3) == Some(&"plugins")
                && parts.get(5) == Some(&"connection")
                && parts.get(6) == Some(&"oauth")
            {
                value["connector_id"].as_str().filter(|id| valid_id(id))
            } else {
                None
            }
        })
        .ok_or_else(|| (StatusCode::BAD_GATEWAY, "远程OAuth连接路径无效".into()))?
        .to_owned();
    if status.is_success()
        && matches!(
            value["status"].as_str(),
            Some("authorized" | "unknown" | "cleared" | "none")
        )
    {
        for relay in registry().lock().await.values() {
            if relay.connection.generation == connection.generation && relay.connector == connector
            {
                relay.cancel.cancel();
            }
        }
    }
    if value["status"] == "waiting" && value["connector_id"] != connector {
        value
            .as_object_mut()
            .map(|object| object.remove("authorization_url"));
        value["remote_callback_error"] = json!("远端OAuth连接身份不匹配，未开放授权链接。");
        return json_response(&connection, status, value);
    }
    if let (Some(connector), Some(operation), Some(revision)) = (
        value["connector_id"].as_str(),
        value["operation_id"].as_str(),
        value["connector_revision"].as_str(),
    ) && let Some(record) = connection
        .store
        .entity(
            "remote_oauth_callback",
            &claim_key(&connection, connector, operation, revision),
        )
        .map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "无法核对本机OAuth认领回执，未开放授权链接".into(),
            )
        })?
    {
        let phase = if value["status"] == "authorized" {
            "authorized"
        } else {
            record["status"].as_str().unwrap_or("unknown")
        }
        .to_owned();
        value["remote_callback"] = json!({"status":phase,"expires_in_seconds":0,"operation_id":operation,"connector_id":connector,"no_replay":true});
        value
            .as_object_mut()
            .map(|object| object.remove("authorization_url"));
        if phase == "unknown" || phase == "claimed" {
            value["remote_callback_error"] = json!(
                "此回调已在本机持久认领，只能核对远端OAuth状态；未重新开放授权链接或重复投递。"
            );
        }
        return json_response(&connection, status, value);
    }
    if value["callback_relay"].is_object() {
        let phase = value["callback_relay"]["status"]
            .as_str()
            .unwrap_or("unknown")
            .to_owned();
        value["remote_callback"] = json!({"status":phase,"expires_in_seconds":0,"operation_id":value["operation_id"],"connector_id":value["connector_id"]});
        value
            .as_object_mut()
            .map(|object| object.remove("authorization_url"));
        if phase == "unknown" {
            value["remote_callback_error"] = json!(
                "上一次回调投递结果未知，只能核对远端OAuth状态，未重新开放授权链接或重投回调。"
            );
        }
        return json_response(&connection, status, value);
    }
    if status.is_success() && value["status"] == "waiting" && value["authorization_url"].is_string()
    {
        match prepare(connection.clone(), &value).await {
            Ok(relay) => {
                let outcome = relay.outcome.lock().await.clone();
                let phase = outcome
                    .as_ref()
                    .map(|value| value.status.as_str())
                    .unwrap_or("ready");
                value["remote_callback"] = json!({"status":phase,"connector_id":relay.connector,"operation_id":relay.operation,"expires_in_seconds":TTL.saturating_sub(relay.created.elapsed()).as_secs()});
                if outcome.is_some() {
                    value
                        .as_object_mut()
                        .map(|object| object.remove("authorization_url"));
                    if phase == "unknown" {
                        value["remote_callback_error"] =
                            json!("回调结果未知；请回远端核对当前OAuth操作，未自动重投。");
                    }
                }
            }
            Err(_) => {
                value
                    .as_object_mut()
                    .map(|object| object.remove("authorization_url"));
                value["remote_callback_error"] = json!(
                    "无法建立本机远程OAuth回调：连接/回调协议无效、端口被占用或达到上限。请先清除原授权，再核对目标；未改写授权地址或停止其他服务。"
                );
            }
        }
    } else {
        value
            .as_object_mut()
            .map(|object| object.remove("authorization_url"));
    }
    json_response(&connection, status, value)
}
fn html(status: StatusCode, message: &str) -> axum::response::Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
            ),
            (
                header::HeaderName::from_static("referrer-policy"),
                "no-referrer",
            ),
            (
                header::HeaderName::from_static("origin-agent-cluster"),
                "?1",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        format!("<!doctype html><meta charset=utf-8><title>远程OAuth回调</title><p>{message}</p>"),
    )
        .into_response()
}
async fn receive(
    State(relay): State<Arc<Relay>>,
    request: Request<Body>,
) -> axum::response::Response {
    if relay.cancel.is_cancelled() || relay.created.elapsed() >= TTL {
        return html(
            StatusCode::GONE,
            "此远程OAuth回调已过期，请返回工作台核对。",
        );
    }
    if request.method() != reqwest::Method::GET {
        return html(StatusCode::METHOD_NOT_ALLOWED, "仅接受OAuth浏览器回调。");
    }
    if request.headers().get_all(header::HOST).iter().count() != 1
        || request
            .headers()
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            != Some(relay.callback.authority())
        || request.headers().get_all(header::ORIGIN).iter().count() > 1
        || request.headers().get(header::ORIGIN).is_some_and(|value| {
            value.to_str().map_or(true, |value| {
                value != relay.callback.target.origin().ascii_serialization()
            })
        })
    {
        return html(StatusCode::FORBIDDEN, "回调来源不匹配。");
    }
    if request.uri().path() != relay.callback.target.path() {
        return html(StatusCode::NOT_FOUND, "没有此授权回调。");
    }
    let raw = request.uri().query().unwrap_or("");
    let digest = match relay.callback.query_digest(raw) {
        Ok(value) => value,
        Err(_) => return html(StatusCode::BAD_REQUEST, "授权回调参数不匹配或重复。"),
    };
    let journal_key = claim_key(
        &relay.connection,
        &relay.connector,
        &relay.operation,
        &relay.revision,
    );
    {
        // Serialize the durable claim before taking the short-lived outcome
        // cache lock. Neither guard survives the synchronous claim scope.
        let Ok(_gate) = claim_gate().acquire().await else {
            return html(StatusCode::SERVICE_UNAVAILABLE, "无法认领回调，未发送。");
        };
        let mut outcome = relay.outcome.lock().await;
        if let Some(prior) = outcome.as_ref() {
            return if prior.digest == digest {
                html(
                    StatusCode::OK,
                    "回调已被认领，未重复发送。请返回远端工作台核对授权状态。",
                )
            } else {
                html(
                    StatusCode::CONFLICT,
                    "此授权回调已被其他内容认领，未重复发送。",
                )
            };
        }
        if relay.cancel.is_cancelled() || relay.created.elapsed() >= TTL {
            return html(
                StatusCode::GONE,
                "此远程OAuth回调已过期，请返回工作台核对。",
            );
        }
        match relay
            .connection
            .store
            .entity("remote_oauth_callback", &journal_key)
        {
            Ok(Some(record)) => {
                return if record["query_digest"] == digest {
                    html(
                        StatusCode::OK,
                        "回调已有持久回执，未重复发送。请返回远端核对。",
                    )
                } else {
                    html(
                        StatusCode::CONFLICT,
                        "回调已被其他内容持久认领，未重复发送。",
                    )
                };
            }
            Ok(None) => {}
            Err(_) => {
                return html(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "无法保存回调回执，未发送。",
                );
            }
        }
        let record = json!({"id":journal_key,"host_id":relay.connection.host_id,"generation":relay.connection.generation,"connector_id":relay.connector,"operation_id":relay.operation,"connector_revision":relay.revision,"query_digest":digest,"authorization_digest":relay.callback.authorization_digest,"status":"claimed","claimed_at":crate::types::now()});
        if relay
            .connection
            .store
            .put("remote_oauth_callback", &journal_key, record)
            .is_err()
        {
            return html(
                StatusCode::SERVICE_UNAVAILABLE,
                "无法保存回调回执，未发送。",
            );
        }
        *outcome = Some(Outcome {
            digest: digest.clone(),
            status: "claimed".into(),
        });
    }
    let mut claim = LocalClaim {
        store: relay.connection.store.clone(),
        key: journal_key.clone(),
        active: true,
    };
    let path = format!(
        "/api/integrations/connectors/{}/oauth/callback",
        relay.connector
    );
    let response = async {
        let request=peer_request(&relay.connection,reqwest::Method::POST,&path).map_err(|_|())?.json(&json!({"operation_id":relay.operation,"connector_revision":relay.revision,"query":raw}));
        let response = tokio::time::timeout(Duration::from_secs(15), request.send())
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let bytes = tokio::time::timeout(Duration::from_secs(10), async {
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|_| ())?;
                if bytes.len() + chunk.len() > 16_384 {
                    return Err(());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok::<_, ()>(bytes)
        })
        .await
        .map_err(|_| ())??;
        let receipt: Value = serde_json::from_slice(&bytes).map_err(|_| ())?;
        if receipt["operation_id"] != relay.operation
            || receipt["connector_id"] != relay.connector
            || receipt["connector_revision"] != relay.revision
            || receipt["query_digest"] != digest
        {
            return Err(());
        }
        let status = receipt["status"].as_str().unwrap_or("unknown");
        if !matches!(status, "claimed" | "delivered" | "unknown") {
            return Err(());
        }
        Ok::<_, ()>(status.to_owned())
    };
    let status = tokio::select! {biased;_=relay.cancel.cancelled()=>"unknown".to_owned(),value=response=>value.unwrap_or_else(|_|"unknown".into())};
    if let Some(outcome) = relay.outcome.lock().await.as_mut() {
        outcome.status = status.clone()
    }
    if let Ok(Some(mut record)) = relay
        .connection
        .store
        .entity("remote_oauth_callback", &journal_key)
    {
        record["status"] = json!(status);
        record["finished_at"] = json!(crate::types::now());
        if relay
            .connection
            .store
            .put("remote_oauth_callback", &journal_key, record)
            .is_ok()
        {
            claim.active = false
        }
    }
    if status == "delivered" {
        html(
            StatusCode::OK,
            "回调已转交远端原生OAuth。请返回远程工作台核对最终授权状态。",
        )
    } else {
        html(
            StatusCode::OK,
            "回调结果尚未确认，已暂停且不会重投。请返回远端工作台核对当前授权操作。",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oauth_adapter_only_handles_connector_owned_operations_and_preserves_literal_connector_ids() {
        for path in [
            "/api/integrations/connectors/owned/oauth",
            "/api/integrations/connectors/owned/oauth/start",
            "/api/integrations/connectors/owned/oauth/clear",
            "/api/integrations/plugins/plugin/connections/owned/oauth?workspace=one",
        ] {
            assert!(is_candidate(path));
            assert_eq!(path_connector(path), Some("owned"));
        }
        assert_eq!(
            path_connector("/api/integrations/connectors/connections/oauth"),
            Some("connections")
        );
        for path in [
            "/api/integrations/connectors/owned/oauth/callback",
            "/api/remote-hosts/owned/oauth/start",
            "/oauth/start",
        ] {
            assert!(!is_candidate(path));
        }
    }
}
