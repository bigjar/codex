//! Whole-Workbench remote sessions. No remote conversation is bound to local tools.
use crate::{
    Workbench,
    config::atomic_write,
    types::{id, sha, valid_id},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, Response, StatusCode, header},
    response::IntoResponse,
};
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock},
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

mod bootstrap;
#[cfg(test)]
mod editor_tests;
pub(crate) mod nested;
mod oauth_relay;

const REQUEST_LIMIT: usize = 16_000_000;
#[derive(Clone, Serialize, Deserialize)]
struct Profile {
    id: String,
    name: String,
    transport: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    expected_host_id: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    ssh_host: String,
    #[serde(default)]
    ssh_user: String,
    #[serde(default = "ssh_port")]
    ssh_port: u16,
    #[serde(default = "remote_port")]
    remote_port: u16,
    #[serde(default)]
    identity_file: String,
    #[serde(default)]
    use_ssh_config: bool,
    #[serde(default)]
    proxy_jump: String,
}
fn ssh_port() -> u16 {
    22
}
fn remote_port() -> u16 {
    8774
}
fn file(app: &Workbench) -> PathBuf {
    app.data.join("remote-hosts.json")
}
fn load(app: &Workbench) -> Result<(Vec<Profile>, Value)> {
    let path = file(app);
    if !path.exists() {
        return Ok((Vec::new(), Value::Null));
    }
    ensure!(
        !std::fs::symlink_metadata(&path)?.is_symlink(),
        "远程连接设置不能重定向"
    );
    let bytes = std::fs::read(path)?;
    ensure!(bytes.len() <= 1_000_000, "远程连接配置过大");
    Ok((serde_json::from_slice(&bytes)?, json!(sha(&bytes))))
}
fn validate(profile: &Profile) -> Result<()> {
    ensure!(
        valid_id(&profile.id)
            && !profile.name.trim().is_empty()
            && profile.name.chars().count() <= 80
            && !profile.name.chars().any(char::is_control),
        "远程连接名称或标识无效"
    );
    ensure!(
        matches!(profile.transport.as_str(), "https" | "ssh"),
        "远程连接类型无效"
    );
    ensure!(
        profile.token.len() <= 4000
            && !profile
                .token
                .chars()
                .any(|c| c.is_whitespace() || c.is_control()),
        "远端私有Token无效"
    );
    ensure!(
        profile.expected_host_id.is_empty()
            || uuid::Uuid::parse_str(&profile.expected_host_id).is_ok(),
        "远端主机身份须为UUID"
    );
    if profile.transport == "https" {
        let url = url::Url::parse(&profile.url)?;
        let loopback = url
            .host_str()
            .is_some_and(|host| matches!(host, "127.0.0.1" | "[::1]"));
        ensure!(
            (url.scheme() == "https" || loopback && url.scheme() == "http")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && matches!(url.path(), "" | "/"),
            "远程Workbench须为HTTPS根地址，不能包含凭据、路径或查询"
        );
    } else {
        ensure!(
            !profile.ssh_host.is_empty()
                && !profile.ssh_host.starts_with('-')
                && profile.ssh_host.len() <= 240
                && profile
                    .ssh_host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b)),
            "SSH主机名无效"
        );
        ensure!(
            !profile.ssh_user.is_empty()
                && !profile.ssh_user.starts_with('-')
                && profile.ssh_user.len() <= 80
                && profile
                    .ssh_user
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "SSH用户名无效"
        );
        ensure!(
            profile.ssh_port > 0 && profile.remote_port > 0,
            "SSH端口无效"
        );
        ensure!(
            profile.identity_file.is_empty()
                || Path::new(&profile.identity_file).is_absolute()
                    && !profile.identity_file.chars().any(char::is_control),
            "SSH身份文件须为绝对路径"
        );
        ensure!(
            profile.proxy_jump.len() <= 600
                && !profile.proxy_jump.starts_with('-')
                && profile
                    .proxy_jump
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_:@[],".contains(&b)),
            "SSH跳板地址无效"
        );
    }
    Ok(())
}
fn public(profile: &Profile) -> Value {
    let mut value = serde_json::to_value(profile).unwrap_or(Value::Null);
    value.as_object_mut().map(|v| v.remove("token"));
    value["has_token"] = json!(!profile.token.is_empty());
    value
}
struct Upstream {
    url: String,
    host: String,
    origin: String,
    ssh: Option<Child>,
}
async fn stop_child(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.start_kill();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), child.wait()).await;
    }
}
async fn upstream(profile: &Profile, ssh_program: &Path) -> Result<Upstream> {
    validate(profile)?;
    ensure!(
        !profile.token.is_empty(),
        "请先配置远端Workbench的私有Token"
    );
    if profile.transport == "https" {
        let url = url::Url::parse(&profile.url)?;
        return Ok(Upstream {
            url: profile.url.trim_end_matches('/').into(),
            host: url[url::Position::BeforeHost..url::Position::AfterPort].into(),
            origin: url.origin().ascii_serialization(),
            ssh: None,
        });
    }
    // Reserve then relinquish a loopback port; ExitOnForwardFailure rejects a race.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    drop(listener);
    let mut command = Command::new(ssh_program);
    if !profile.use_ssh_config {
        command.args(["-F", "/dev/null"]);
    }
    command.args([
        "-T",
        "-N",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-p",
        &profile.ssh_port.to_string(),
        "-L",
        &format!("127.0.0.1:{port}:127.0.0.1:{}", profile.remote_port),
    ]);
    if !profile.identity_file.is_empty() {
        command.args(["-i", &profile.identity_file]);
    }
    if !profile.proxy_jump.is_empty() {
        command.args(["-J", &profile.proxy_jump]);
    }
    command
        .arg(format!("{}@{}", profile.ssh_user, profile.ssh_host))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|_| anyhow::anyhow!("无法启动SSH，请检查已安装客户端与显式连接配置"))?;
    let url = format!("http://127.0.0.1:{port}");
    Ok(Upstream {
        url,
        host: format!("127.0.0.1:{}", profile.remote_port),
        origin: format!("http://127.0.0.1:{}", profile.remote_port),
        ssh: Some(child),
    })
}
fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .build()?)
}
async fn identity(profile: &Profile, upstream: &mut Upstream) -> Result<Value> {
    let client = client()?;
    let mut attempts = if upstream.ssh.is_some() { 30 } else { 1 };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let request = client
            .get(format!("{}/api/host-identity", upstream.url))
            .header("Host", &upstream.host)
            .header("Origin", &upstream.origin)
            .header("x-workbench-desktop-token", &profile.token);
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            anyhow::bail!("远端身份验证超时")
        }
        let response =
            tokio::time::timeout(remaining.min(std::time::Duration::from_secs(8)), async {
                let mut response = match request.send().await {
                    Ok(value) => value,
                    Err(_) => return Ok::<_, anyhow::Error>(None),
                };
                ensure!(
                    response.status().is_success(),
                    "远端拒绝身份验证，请核对Token与public-origin部署"
                );
                let mut bytes = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| anyhow::anyhow!("远端身份接收中断"))?
                {
                    ensure!(bytes.len() + chunk.len() <= 16000, "远端身份响应过大");
                    bytes.extend(chunk)
                }
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| anyhow::anyhow!("远端不是兼容的Workbench服务"))?;
                ensure!(
                    value["protocol"] == 1
                        && value["host_id"]
                            .as_str()
                            .is_some_and(|v| uuid::Uuid::parse_str(v).is_ok()),
                    "远端身份协议不兼容"
                );
                Ok(Some(value))
            })
            .await;
        match response {
            Ok(Ok(Some(value))) => return Ok(value),
            Ok(Err(error)) => return Err(error),
            _ => {}
        }
        attempts -= 1;
        if attempts == 0 {
            anyhow::bail!("远程Workbench未就绪；SSH需已有可信host key及运行中的远端服务")
        }
        if let Some(child) = upstream.ssh.as_mut() {
            ensure!(
                child.try_wait()?.is_none(),
                "SSH已退出，请先在本机终端核对主机信任与身份授权"
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}
struct Connection {
    generation: String,
    profile_id: String,
    profile_digest: String,
    data: PathBuf,
    store: crate::store::Store,
    local: String,
    upstream_url: String,
    upstream_host: String,
    upstream_origin: String,
    host_id: String,
    peer_host_id: String,
    lineage: Vec<String>,
    nested: Option<nested::Nested>,
    relay_capabilities: tokio::sync::OnceCell<()>,
    token: String,
    cookie_name: String,
    cookie_value: String,
    ticket: Mutex<Option<(String, std::time::Instant)>>,
    bootstrap: Mutex<Option<String>>,
    cancel: CancellationToken,
    ssh: Mutex<Option<Child>>,
}
type Registry = Mutex<HashMap<String, Arc<Connection>>>;
fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}
fn key(app: &Workbench, id: &str) -> String {
    format!("{}:{id}", app.data.display())
}
// Verify the normalized URL still names the exact fixed relay. A leaf must
// never carry a first-hop private token to its ancestor API through dot escapes.
fn peer_url(connection: &Connection, path: &str) -> Result<url::Url> {
    nested::safe_path(path)?;
    let base = url::Url::parse(&connection.upstream_url)?;
    ensure!(
        base.query().is_none() && base.fragment().is_none(),
        "中继基址无效"
    );
    let prefix = base.path().trim_end_matches('/');
    let (raw_path, query) = path
        .split_once('?')
        .map_or((path, None), |(p, q)| (p, Some(q)));
    let target = url::Url::parse(&format!("{}{path}", connection.upstream_url))?;
    ensure!(
        target.origin() == base.origin()
            && target.path() == format!("{prefix}{raw_path}")
            && target.query() == query
            && target.fragment().is_none(),
        "中继路径不能跨越固定目标前缀"
    );
    Ok(target)
}
fn peer_request(
    connection: &Connection,
    method: reqwest::Method,
    path: &str,
) -> Result<reqwest::RequestBuilder> {
    Ok(client()?
        .request(method, peer_url(connection, path)?)
        .header("Host", &connection.upstream_host)
        .header("Origin", &connection.upstream_origin)
        .header("x-workbench-desktop-token", &connection.token)
        .header("x-workbench-expected-host-id", &connection.peer_host_id)
        .header("x-nexus-relay-ancestors", connection.lineage.join(",")))
}

async fn stop(connection: Arc<Connection>) {
    connection.cancel.cancel();
    nested::release_owned(&connection).await;
    let mut child = connection.ssh.lock().await.take();
    stop_child(&mut child).await;
}
pub async fn shutdown(app: &Workbench) {
    let connections = {
        let mut registry = registry().lock().await;
        let ids: Vec<_> = registry
            .iter()
            .filter(|(_, value)| value.data == app.data)
            .map(|(key, _)| key.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| registry.remove(&id))
            .collect::<Vec<_>>()
    };
    for connection in &connections {
        connection.cancel.cancel();
    }
    nested::release_all(&connections).await;
    for connection in connections {
        stop(connection).await
    }
}
async fn invalidate(app: &Workbench, id: &str) {
    let connection = registry().lock().await.remove(&key(app, id));
    if let Some(connection) = connection {
        stop(connection).await
    }
}
/// A host-owned peer RPC over the already pinned SSH/HTTPS connection. Renderer
/// cookies, credentials and arbitrary URLs never enter this path; no retry.
#[cfg(feature = "app-server")]
pub(crate) async fn handoff_call(
    app: &Workbench,
    profile: &str,
    generation: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value> {
    ensure!(
        path.starts_with("/api/remote-handoff/") && !path.contains('?') && !path.contains('#'),
        "远程交接路径无效"
    );
    let connection = registry()
        .lock()
        .await
        .get(&key(app, profile))
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("请先连接远程主机"))?;
    ensure!(
        connection.generation == generation && !connection.cancel.is_cancelled(),
        "远程连接已更新或断开"
    );
    ensure!(
        crate::navigation::host_identity(app)?["host_id"] != connection.host_id,
        "交接目标不能是本机"
    );
    let mut request = peer_request(&connection, method, path)?;
    if let Some(body) = body {
        ensure!(body.to_string().len() <= REQUEST_LIMIT, "交接数据超过16 MB");
        request = request.json(body)
    }
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(180);
    let response = tokio::select! {_ = connection.cancel.cancelled()=>anyhow::bail!("远程连接已断开；交接结果未确认，禁止自动重放"),value=tokio::time::timeout_at(deadline,request.send())=>value.map_err(|_|anyhow::anyhow!("远程交接超时；请核对原操作ID，禁止自动重放"))??};
    let status = response.status();
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::select! {_ = connection.cancel.cancelled()=>anyhow::bail!("远程响应中断；交接结果未知"),chunk=tokio::time::timeout_at(deadline,stream.next())=>chunk.map_err(|_|anyhow::anyhow!("远程交接响应超时；结果未知，禁止自动重放"))?}
    {
        let chunk = chunk?;
        ensure!(
            bytes.len() + chunk.len() <= REQUEST_LIMIT,
            "远程交接响应过大"
        );
        bytes.extend_from_slice(&chunk)
    }
    let value: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        status.is_success(),
        "远端交接拒绝：{}",
        value["detail"]
            .as_str()
            .unwrap_or("请检查操作回执与协议版本")
    );
    Ok(value)
}
fn proxy(
    State(connection): State<Arc<Connection>>,
    request: Request<Body>,
) -> futures::future::BoxFuture<'static, axum::response::Response> {
    Box::pin(async move {
        let mut response = match forward(connection, request).await {
            Ok(response) => response,
            Err((status, message)) => {
                (status, axum::Json(json!({"detail":message}))).into_response()
            }
        };
        response.headers_mut().insert(
            "referrer-policy",
            header::HeaderValue::from_static("no-referrer"),
        );
        response.headers_mut().insert(
            "origin-agent-cluster",
            header::HeaderValue::from_static("?1"),
        );
        response
    })
}
async fn forward(
    connection: Arc<Connection>,
    request: Request<Body>,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    let fail = |status, message: &str| (status, message.to_string());
    if connection.cancel.is_cancelled() {
        return Err(fail(
            StatusCode::GONE,
            "远程连接已断开，旧页面不会切换到其他主机",
        ));
    }
    let _url = url::Url::parse(&connection.local)
        .map_err(|_| fail(StatusCode::BAD_GATEWAY, "连接地址无效"))?;
    let authority = &connection.local["http://".len()..];
    if request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        != Some(authority)
    {
        return Err(fail(StatusCode::FORBIDDEN, "远程代理Host不匹配"));
    }
    if request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|origin| origin != connection.local)
    {
        return Err(fail(StatusCode::FORBIDDEN, "远程代理拒绝跨来源请求"));
    }
    if request.headers().contains_key("service-worker") {
        return Err(fail(
            StatusCode::FORBIDDEN,
            "远程会话不允许安装持久Service Worker",
        ));
    }
    if request.uri().path() == "/__remote/ready" {
        let mut expected = connection.bootstrap.lock().await;
        let provided = request
            .headers()
            .get("x-nexus-bootstrap")
            .and_then(|v| v.to_str().ok());
        if request.method() != reqwest::Method::POST
            || request
                .headers()
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
                != Some(connection.local.as_str())
            || provided.is_none()
            || provided != expected.as_deref()
        {
            return Err(fail(StatusCode::UNAUTHORIZED, "远程会话初始化无效"));
        }
        *expected = None;
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(
                header::SET_COOKIE,
                format!(
                    "{}={}; HttpOnly; SameSite=Strict; Path=/",
                    connection.cookie_name, connection.cookie_value
                ),
            )
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::empty())
            .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "远程会话初始化失败"));
    }
    let ticket = url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .find(|(key, _)| key == "ticket")
        .map(|(_, value)| value.into_owned());
    if request.method() == reqwest::Method::GET
        && request.uri().path() == "/"
        && let Some(ticket) = ticket
    {
        let accepted = {
            let mut expected = connection.ticket.lock().await;
            if expected.as_ref().is_some_and(|(expected, issued)| {
                expected == &ticket && issued.elapsed() < std::time::Duration::from_secs(120)
            }) {
                *expected = None;
                true
            } else {
                false
            }
        };
        if accepted {
            let bootstrap = id("bootstrap");
            *connection.bootstrap.lock().await = Some(bootstrap.clone());
            let nonce = id("script");
            let next_thread =
                url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
                    .find(|(key, _)| key == "thread")
                    .map(|(_, value)| value.into_owned());
            let next = next_thread
                .filter(|thread| valid_id(thread))
                .map(|thread| format!("/?thread={thread}"))
                .unwrap_or_else(|| "/".into());
            let script = format!(
                r#"const bootstrapToken={};(async()=>{{try{{localStorage.clear();sessionStorage.clear();if('serviceWorker'in navigator)for(const registration of await navigator.serviceWorker.getRegistrations())await registration.unregister();if('caches'in window)for(const key of await caches.keys())await caches.delete(key);if('indexedDB'in window){{if(!indexedDB.databases)throw Error('浏览器无法枚举旧草稿存储，请改用独立桌面窗口');for(const db of await indexedDB.databases())if(db.name)await new Promise((resolve,reject)=>{{const request=indexedDB.deleteDatabase(db.name);request.onsuccess=resolve;request.onerror=()=>reject(Error('无法清除旧存储'));request.onblocked=()=>reject(Error('请关闭其他旧远程页面，再重新建立连接'));}})}}const response=await fetch('/__remote/ready',{{method:'POST',headers:{{'x-nexus-bootstrap':bootstrapToken}}}});if(!response.ok)throw Error('远程会话已失效，请重新连接');location.replace('/');}}catch(error){{document.getElementById('state').textContent=String(error)}}}})();"#,
                serde_json::to_string(&bootstrap)
                    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "远程初始化编码失败"))?
            ).replace("location.replace('/');",&format!("location.replace({});",serde_json::to_string(&next).map_err(|_|fail(StatusCode::INTERNAL_SERVER_ERROR,"远程聊天编码失败"))?));
            let html = format!(
                "<!doctype html><meta charset=utf-8><title>初始化远程工作区</title><p id=state>正在隔离远程工作区存储…</p><script nonce=\"{nonce}\">{script}</script>"
            );
            return Response::builder()
                    .header(header::CONTENT_TYPE,"text/html; charset=utf-8")
                    .header(header::CONTENT_SECURITY_POLICY,format!("default-src 'none'; script-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'"))
                    .header(header::CACHE_CONTROL, "no-store")
                    .header("referrer-policy", "no-referrer")
                    .body(Body::from(html))
                    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "远程会话建立失败"));
        }
        return Err(fail(StatusCode::UNAUTHORIZED, "连接票据无效或已使用"));
    }
    let authenticated = request
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|cookies| {
            cookies.split(';').any(|cookie| {
                cookie.trim() == format!("{}={}", connection.cookie_name, connection.cookie_value)
            })
        });
    if !authenticated {
        return Err(fail(
            StatusCode::UNAUTHORIZED,
            "请从远程连接设置重新打开此会话",
        ));
    }
    forward_upstream(connection, request, true).await
}
async fn forward_upstream(
    connection: Arc<Connection>,
    mut request: Request<Body>,
    adapt: bool,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    let fail = |status, message: &str| (status, message.to_string());
    if request.headers().contains_key(header::UPGRADE) {
        if !adapt {
            request.headers_mut().insert(
                header::ORIGIN,
                connection
                    .local
                    .parse()
                    .map_err(|_| fail(StatusCode::BAD_GATEWAY, "中继来源无效"))?,
            );
        }
        return websocket(connection, request).await;
    }
    let (parts, body) = request.into_parts();
    let body = tokio::select! {_=connection.cancel.cancelled()=>return Err(fail(StatusCode::GONE,"远程连接已断开")),value=tokio::time::timeout(std::time::Duration::from_secs(30),to_bytes(body,REQUEST_LIMIT))=>value.map_err(|_|fail(StatusCode::REQUEST_TIMEOUT,"远程请求接收超时"))?.map_err(|_|fail(StatusCode::PAYLOAD_TOO_LARGE,"远程请求超过16MB"))?};
    let path = parts
        .uri
        .path_and_query()
        .map(axum::http::uri::PathAndQuery::as_str)
        .unwrap_or("/");
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(fail(StatusCode::BAD_REQUEST, "远程路径无效"));
    }
    nested::safe_path(path)
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "中继路径不能跨越固定目标前缀"))?;
    let remote_url =
        peer_url(&connection, path).map_err(|_| fail(StatusCode::BAD_REQUEST, "远程路径无效"))?;
    let body = if adapt {
        nested::before(&connection, &parts.method, path, body).await?
    } else {
        body
    };
    let mut remote = peer_request(&connection, parts.method, path)
        .map_err(|error| fail(StatusCode::BAD_GATEWAY, &error.to_string()))?
        .header("Accept-Encoding", "identity");
    for name in [
        header::CONTENT_TYPE,
        header::ACCEPT,
        header::RANGE,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
        header::HeaderName::from_static("last-event-id"),
    ] {
        if let Some(value) = parts.headers.get(&name) {
            remote = remote.header(name, value)
        }
    }
    let response = tokio::select! {_=connection.cancel.cancelled()=>return Err(fail(StatusCode::GONE,"远程连接已断开")),response=tokio::time::timeout(std::time::Duration::from_secs(60),remote.body(body).send())=>response.map_err(|_|fail(StatusCode::GATEWAY_TIMEOUT,"远程响应超时；写入结果未知时请回远端核对"))?.map_err(|_|fail(StatusCode::BAD_GATEWAY,"远程请求中断；不会转发到本地主机或自动重发"))?};
    if adapt && nested::candidate(path) {
        return nested::adapt_response(connection, path, response).await;
    }
    if adapt && oauth_relay::is_candidate(path) {
        return oauth_relay::intercept(connection, path, response).await;
    }
    let mut builder = Response::builder().status(response.status());
    for name in [
        "content-type",
        "content-encoding",
        "content-disposition",
        "cache-control",
        "etag",
        "last-modified",
        "accept-ranges",
        "content-range",
        "content-security-policy",
        "x-content-type-options",
        "x-workbench-run-id",
        "x-workbench-client-request-id",
    ] {
        if let Some(value) = response.headers().get(name) {
            builder = builder.header(name, value)
        }
    }
    if let Some(location) = response
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
    {
        if location.starts_with('/') && !location.starts_with("//") {
            builder = builder.header(header::LOCATION, location)
        } else if let Ok(target) = url::Url::parse(location) {
            if target.origin().ascii_serialization() == connection.upstream_origin {
                builder = builder.header(
                    header::LOCATION,
                    format!(
                        "{}{}{}",
                        if adapt { connection.local.as_str() } else { "" },
                        target.path(),
                        target.query().map(|q| format!("?{q}")).unwrap_or_default()
                    ),
                )
            } else {
                return Err(fail(
                    StatusCode::BAD_GATEWAY,
                    "远端重定向离开已绑定主机，请显式在浏览器打开外部链接",
                ));
            }
        } else {
            return Err(fail(StatusCode::BAD_GATEWAY, "远端重定向无效"));
        }
    }
    builder = builder
        .header(header::CACHE_CONTROL, "no-store")
        .header("referrer-policy", "no-referrer")
        .header("x-nexus-remote-host", &connection.host_id)
        .header("x-nexus-remote-generation", &connection.generation);
    let cancel = connection.cancel.clone();
    let stream = futures::stream::unfold(response.bytes_stream(), move |mut stream| {
        let cancel = cancel.clone();
        async move {
            tokio::select! {_=cancel.cancelled()=>None,value=stream.next()=>value.map(|value|(value.map_err(|_|std::io::Error::other("远程流中断；不自动重放")),stream))}
        }
    });
    let _ = remote_url;
    builder
        .body(Body::from_stream(stream))
        .map_err(|_| fail(StatusCode::BAD_GATEWAY, "远程响应构造失败"))
}
async fn connect(
    app: &Workbench,
    profile: &Profile,
    probe: bool,
    ssh_program: &Path,
) -> Result<Value> {
    let mut upstream = upstream(profile, ssh_program).await?;
    let observed = match identity(profile, &mut upstream).await {
        Ok(value) => value,
        Err(error) => {
            stop_child(&mut upstream.ssh).await;
            return Err(error);
        }
    };
    if probe {
        stop_child(&mut upstream.ssh).await;
        return Ok(
            json!({"identity":observed,"transport":profile.transport,"scope":"whole-remote-workbench"}),
        );
    }
    if observed["host_id"] != profile.expected_host_id {
        stop_child(&mut upstream.ssh).await;
        anyhow::bail!("远端主机身份与已信任UUID不符，未建立会话")
    }
    let local_host = crate::navigation::host_identity(app)?["host_id"]
        .as_str()
        .context("本机身份缺失")?
        .to_owned();
    if local_host == profile.expected_host_id {
        stop_child(&mut upstream.ssh).await;
        anyhow::bail!("远程连接不能回到本机形成回环");
    }
    let listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
        Ok(value) => value,
        Err(error) => {
            stop_child(&mut upstream.ssh).await;
            return Err(error.into());
        }
    };
    let generation = id("remote-session");
    let ticket = id("ticket");
    let local = format!(
        "http://nexus-remote-{}.localhost:{}",
        &sha(generation.as_bytes())[..32],
        listener.local_addr()?.port()
    );
    let connection = Arc::new(Connection {
        generation: generation.clone(),
        profile_id: profile.id.clone(),
        profile_digest: sha(&serde_json::to_vec(profile)?),
        data: app.data.clone(),
        store: app.store.clone(),
        local: local.clone(),
        upstream_url: upstream.url,
        upstream_host: upstream.host,
        upstream_origin: upstream.origin,
        host_id: profile.expected_host_id.clone(),
        peer_host_id: profile.expected_host_id.clone(),
        lineage: vec![local_host, profile.expected_host_id.clone()],
        nested: None,
        relay_capabilities: tokio::sync::OnceCell::new(),
        token: profile.token.clone(),
        cookie_name: format!("nexus_remote_{}", sha(generation.as_bytes())),
        cookie_value: format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        ),
        ticket: Mutex::new(Some((ticket.clone(), std::time::Instant::now()))),
        bootstrap: Mutex::new(None),
        cancel: CancellationToken::new(),
        ssh: Mutex::new(upstream.ssh),
    });
    let router = Router::new().fallback(proxy).with_state(connection.clone());
    let cancel = connection.cancel.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(cancel.cancelled_owned())
            .await;
    });
    let previous = registry()
        .lock()
        .await
        .insert(key(app, &profile.id), connection.clone());
    if let Some(previous) = previous {
        stop(previous).await
    }
    Ok(
        json!({"profile_id":profile.id,"host_id":profile.expected_host_id,"generation":generation,"url":format!("{local}/?ticket={ticket}"),"origin":local,"scope":"whole-remote-workbench","lineage":connection.lineage}),
    )
}
pub async fn bootstrap_model_settings(
    app: Arc<Workbench>,
    method: &str,
    body: &Value,
) -> Result<Value> {
    bootstrap::model_transfer(app, method, body).await
}

pub async fn handle(
    app: Arc<Workbench>,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if let Some(value) = nested::local_action(&app, method, parts, &body).await? {
        return Ok(value);
    }
    if method == "POST"
        && let [profile, "editor-target"] = parts
    {
        return editor_target(app, profile, &body).await;
    }
    if method == "POST"
        && let [profile, "editor-targets"] = parts
    {
        return editor_targets(app, profile, &body).await;
    }
    let _gate = if method != "GET" {
        Some(app.configuration_gate.acquire().await?)
    } else {
        None
    };
    let (mut profiles, revision) = load(&app)?;
    if method == "GET" && parts.is_empty() {
        let registry = registry().lock().await;
        let values=profiles.iter().map(|profile|{let mut value=public(profile);if let Some(connection)=registry.get(&key(&app,&profile.id)){value["connection"]=json!({"host_id":connection.host_id,"generation":connection.generation,"origin":connection.local,"profile_id":connection.profile_id,"lineage":connection.lineage})}value}).collect::<Vec<_>>();
        return Ok(
            json!({"profiles":values,"nested_connections":nested::public_locked(&registry,&app.data),"nested_cleanup":app.store.entities("remote_nested_disconnect")?.into_iter().rev().take(50).collect::<Vec<_>>(),"nested_owners":app.store.entities("remote_nested_owner")?.into_iter().filter(|v|v["status"]=="unknown").rev().take(50).collect::<Vec<_>>(),"revision":revision}),
        );
    }
    if method == "POST" && parts.is_empty() || method == "PUT" && parts.len() == 1 {
        ensure!(body.get("revision").is_some(), "远程连接缺少配置版本");
        ensure!(body["revision"] == revision, "远程连接配置版本冲突，请刷新");
        let old = parts
            .first()
            .and_then(|id| profiles.iter().find(|profile| profile.id == *id))
            .cloned();
        if method == "PUT" {
            ensure!(old.is_some(), "远程连接不存在")
        }
        let mut value = body["profile"].clone();
        value["id"] = json!(
            old.as_ref()
                .map(|v| v.id.clone())
                .unwrap_or_else(|| id("remote"))
        );
        value["token"] = json!(value["token"].as_str().unwrap_or(""));
        let mut profile: Profile = serde_json::from_value(value)?;
        if let Some(old) = old.as_ref() {
            let mut before = old.clone();
            let mut next = profile.clone();
            before.token.clear();
            next.token.clear();
            before.name.clear();
            next.name.clear();
            before.expected_host_id.clear();
            next.expected_host_id.clear();
            if profile.token.is_empty()
                && body["clear_token"] != true
                && serde_json::to_value(before)? == serde_json::to_value(next)?
            {
                profile.token = old.token.clone()
            }
        }
        profile.name = profile.name.trim().into();
        validate(&profile)?;
        if let Some(old) = old.as_ref() {
            bootstrap::guard_profile_change(&app, old, Some(&profile))?;
        }
        ensure!(
            profiles.len() < 100 || method == "PUT",
            "远程连接数量超过100"
        );
        profiles.retain(|v| v.id != profile.id);
        profiles.push(profile.clone());
        atomic_write(&file(&app), &serde_json::to_vec_pretty(&profiles)?, true)?;
        invalidate(&app, &profile.id).await;
        let (_, revision) = load(&app)?;
        return Ok(json!({"profile":public(&profile),"revision":revision}));
    }
    let id = parts
        .first()
        .ok_or_else(|| anyhow::anyhow!("远程连接缺少标识"))?;
    let profile = profiles
        .iter()
        .find(|profile| profile.id == *id)
        .ok_or_else(|| anyhow::anyhow!("远程连接不存在"))?;
    match (method, parts) {
        (_, [_, "bootstrap", rest @ ..]) => {
            if method != "GET" {
                ensure!(body["revision"] == revision, "远程连接设置已变化，请刷新");
            }
            bootstrap::handle(app.clone(), profile, method, rest, &body).await
        }
        ("DELETE", [_]) => {
            ensure!(body["revision"] == revision, "远程连接配置版本冲突");
            bootstrap::guard_profile_change(&app, profile, None)?;
            invalidate(&app, id).await;
            profiles.retain(|v| v.id != *id);
            atomic_write(&file(&app), &serde_json::to_vec_pretty(&profiles)?, true)?;
            Ok(json!({"deleted":id}))
        }
        ("POST", [_, "probe"]) | ("POST", [_, "connect"]) => {
            ensure!(body["revision"] == revision, "远程连接设置已变化，请刷新");
            let probe = parts[1] == "probe";
            if !probe {
                ensure!(
                    body["reviewed"] == true && !profile.expected_host_id.is_empty(),
                    "请先探测并信任远端主机UUID"
                )
            };
            connect(
                &app,
                profile,
                probe,
                Path::new(if cfg!(windows) {
                    "ssh.exe"
                } else {
                    "/usr/bin/ssh"
                }),
            )
            .await
        }
        ("POST", [_, "disconnect"]) => {
            let current = registry().lock().await.get(&key(&app, id)).cloned();
            if let Some(current) = current {
                ensure!(
                    body["generation"] == current.generation,
                    "连接已更新，旧页面不能关闭新会话"
                );
                invalidate(&app, id).await;
            }
            Ok(json!({"disconnected":id}))
        }
        ("POST", [_, "open"]) => {
            let current = registry()
                .lock()
                .await
                .get(&key(&app, id))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("请先连接远程主机"))?;
            ensure!(
                body["generation"] == current.generation && !current.cancel.is_cancelled(),
                "远程连接已变化"
            );
            let thread = body["thread_id"].as_str();
            ensure!(thread.is_none_or(valid_id), "远程聊天标识无效");
            let ticket = crate::types::id("ticket");
            *current.ticket.lock().await = Some((ticket.clone(), std::time::Instant::now()));
            Ok(
                json!({"profile_id":profile.id,"host_id":current.host_id,"generation":current.generation,"origin":current.local,"lineage":current.lineage,"url":format!("{}/?ticket={ticket}{}",current.local,thread.map(|thread|format!("&thread={thread}")).unwrap_or_default())}),
            )
        }
        _ => anyhow::bail!("远程连接操作不存在"),
    }
}

/// Prepare a file on the pinned SSH host for an operator-configured external
/// editor. Only the fixed peer endpoint is callable; remote paths are never
/// interpreted as local filesystem authority or as an arbitrary network URL.
pub async fn editor_target(app: Arc<Workbench>, profile_id: &str, body: &Value) -> Result<Value> {
    let gate = app.configuration_gate.acquire().await?;
    let (profiles, revision) = load(&app)?;
    ensure!(
        body.get("revision").is_some() && body["revision"] == revision,
        "远程设置已变化，请刷新后重新选择文件"
    );
    let profile = profiles
        .into_iter()
        .find(|p| p.id == profile_id)
        .context("SSH连接不存在")?;
    ensure!(
        profile.transport == "ssh",
        "外部编辑器远程目标仅支持已连接SSH主机"
    );
    let connection = registry()
        .lock()
        .await
        .get(&key(&app, profile_id))
        .cloned()
        .context("SSH主机尚未连接")?;
    ensure!(
        connection.profile_digest == sha(&serde_json::to_vec(&profile)?),
        "SSH配置已变化，请重新连接"
    );
    ensure!(
        body["generation"] == connection.generation
            && body["host_id"] == connection.host_id
            && profile.expected_host_id == connection.host_id
            && !connection.cancel.is_cancelled(),
        "SSH主机身份或连接代次不符"
    );
    let project = body["project_id"]
        .as_str()
        .filter(|id| valid_id(id))
        .context("远端项目标识无效")?;
    let thread = body["thread_id"].as_str().unwrap_or("");
    ensure!(thread.is_empty() || valid_id(thread), "远端聊天标识无效");
    let path = body["path"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 8192 && !s.contains('\0'))
        .context("远端文件路径无效")?;
    let expected_root = body["expected_root"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 8192 && !v.contains('\0'))
        .context("请选择并审核远端目录")?;
    let expected_fingerprint = body["expected_project_fingerprint"]
        .as_str()
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("远端项目审核版本缺失")?;
    let query = {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("thread_id", thread)
            .append_pair("path", path)
            .append_pair("expected_root", expected_root)
            .append_pair("expected_project_fingerprint", expected_fingerprint);
        for key in ["line", "column"] {
            if let Some(value) = body.get(key).or_else(|| body["location"].get(key)) {
                let value = value
                    .as_u64()
                    .filter(|n| *n > 0 && *n <= 10_000_000)
                    .context("编辑器行列位置无效")?;
                query.append_pair(key, &value.to_string());
            }
        }
        query.finish()
    };
    let endpoint = format!(
        "{}/api/runtime/projects/{project}/dev/editor-target?{query}",
        connection.upstream_url
    );
    drop(gate);
    let fetched = async {
        let mut response = client()?
            .get(endpoint)
            .header("Host", &connection.upstream_host)
            .header("Origin", &connection.upstream_origin)
            .header("x-workbench-desktop-token", &connection.token)
            .header("x-workbench-expected-host-id", &connection.host_id)
            .send()
            .await?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= 64_000, "远端文件描述过大");
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            status.is_success(),
            "远端文件目标拒绝：{}",
            value["detail"].as_str().unwrap_or("请重新选择文件")
        );
        Ok::<_, anyhow::Error>(value)
    };
    let value = tokio::select! {_ = connection.cancel.cancelled()=>anyhow::bail!("SSH连接已断开，未启动编辑器"), result=tokio::time::timeout(std::time::Duration::from_secs(15),fetched)=>result.context("远端文件准备超时")??};
    let _gate = app.configuration_gate.acquire().await?;
    let (_, current_revision) = load(&app)?;
    let current = registry()
        .lock()
        .await
        .get(&key(&app, profile_id))
        .cloned()
        .context("SSH连接已关闭")?;
    ensure!(
        current_revision == revision
            && current.generation == connection.generation
            && current.host_id == connection.host_id
            && !current.cancel.is_cancelled(),
        "文件准备期间SSH设置或连接已变化"
    );
    ensure!(
        value["project_id"] == project
            && value["thread_id"] == thread
            && value["root"] == expected_root
            && value["project_fingerprint"] == expected_fingerprint
            && value["path"].as_str().is_some_and(|s| !s.is_empty())
            && value["relative_path"] == path,
        "远端文件描述的项目/聊天/目录/路径不符"
    );
    for key in ["line", "column"] {
        let requested = body
            .get(key)
            .or_else(|| body["location"].get(key))
            .and_then(Value::as_u64)
            .unwrap_or(1);
        ensure!(
            value["location"][key].as_u64() == Some(requested),
            "远端文件描述的行列位置不符"
        );
    }
    let mut result = json!({"remote":true,"profile_id":profile_id,"host_id":connection.host_id,"generation":connection.generation,"project_id":project,"thread_id":thread,"ssh":{"host":profile.ssh_host,"user":profile.ssh_user,"port":profile.ssh_port}});
    for key in [
        "root",
        "project_fingerprint",
        "path",
        "target",
        "identity",
        "directory",
        "file_id",
        "version",
        "digest",
        "kind",
        "location",
        "relative_path",
        "editor_target_id",
    ] {
        if let Some(field) = value.get(key) {
            result[key] = field.clone();
        }
    }
    Ok(result)
}

/// Bounded metadata discovery, using the same canonical-scope discovery as
/// voice. No remote task request, transcript or arbitrary endpoint is exposed.
pub async fn editor_targets(app: Arc<Workbench>, profile_id: &str, body: &Value) -> Result<Value> {
    let kind = body["kind"].as_str().context("请选择项目或聊天列表")?;
    ensure!(
        matches!(kind, "projects" | "threads" | "target"),
        "编辑器目标列表类型无效"
    );
    let project = body["project_id"].as_str().unwrap_or("");
    ensure!(kind == "projects" || valid_id(project), "远端项目标识无效");
    let thread = body["thread_id"].as_str().unwrap_or("");
    ensure!(thread.is_empty() || valid_id(thread), "远端聊天标识无效");
    let offset = body["offset"].as_u64().unwrap_or(0);
    ensure!(offset <= 1_000_000, "远端列表分页位置无效");
    let gate = app.configuration_gate.acquire().await?;
    let (profiles, revision) = load(&app)?;
    ensure!(
        body.get("revision").is_some() && body["revision"] == revision,
        "远程设置已变化，请刷新"
    );
    let profile = profiles
        .into_iter()
        .find(|p| p.id == profile_id)
        .context("SSH连接不存在")?;
    ensure!(profile.transport == "ssh", "目标发现仅支持已连接SSH主机");
    let connection = registry()
        .lock()
        .await
        .get(&key(&app, profile_id))
        .cloned()
        .context("SSH尚未连接")?;
    ensure!(
        connection.profile_digest == sha(&serde_json::to_vec(&profile)?),
        "SSH配置已变化，请重新连接"
    );
    ensure!(
        body["host_id"] == connection.host_id
            && body["generation"] == connection.generation
            && profile.expected_host_id == connection.host_id
            && !connection.cancel.is_cancelled(),
        "SSH主机身份或连接代次不符"
    );
    let endpoint = format!(
        "{}/api/runtime/voice-targets?kind={}&project_id={project}&thread_id={thread}&offset={offset}",
        connection.upstream_url,
        if kind == "projects" {
            "projects"
        } else if kind == "threads" {
            "tasks"
        } else {
            "target"
        }
    );
    drop(gate);
    let read = async {
        let mut response = client()?
            .get(endpoint)
            .header("Host", &connection.upstream_host)
            .header("Origin", &connection.upstream_origin)
            .header("x-workbench-desktop-token", &connection.token)
            .header("x-workbench-expected-host-id", &connection.host_id)
            .send()
            .await?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(bytes.len() + chunk.len() <= 64_000, "远端目标分页过大");
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            status.is_success(),
            "远端目标发现拒绝：{}",
            value["detail"].as_str().unwrap_or("请刷新项目")
        );
        Ok::<_, anyhow::Error>(value)
    };
    let value = tokio::select! {_=connection.cancel.cancelled()=>anyhow::bail!("SSH连接已断开"),result=tokio::time::timeout(std::time::Duration::from_secs(15),read)=>result.context("远端目标发现超时")??};
    let _gate = app.configuration_gate.acquire().await?;
    let (_, current_revision) = load(&app)?;
    let current = registry()
        .lock()
        .await
        .get(&key(&app, profile_id))
        .cloned()
        .context("SSH连接已关闭")?;
    ensure!(
        current_revision == revision
            && current.generation == connection.generation
            && current.host_id == connection.host_id
            && !current.cancel.is_cancelled(),
        "目标发现期间SSH身份/设置已变化"
    );
    if kind == "target" {
        let target = &value;
        ensure!(
            (target["project_id"] == project || target["id"] == project)
                && target["thread_id"] == thread
                && target["root"]
                    .as_str()
                    .is_some_and(|v| !v.is_empty() && v.len() <= 8192 && !v.contains('\0'))
                && target["project_fingerprint"]
                    .as_str()
                    .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())),
            "远端审核目标范围不符"
        );
        return Ok(
            json!({"host_id":connection.host_id,"generation":connection.generation,"target":{"project_id":project,"id":project,"thread_id":thread,"root":target["root"],"project_fingerprint":target["project_fingerprint"]}}),
        );
    }
    let key = if kind == "projects" {
        "projects"
    } else {
        "tasks"
    };
    let entries = value[key].as_array().context("远端目标分页格式无效")?;
    ensure!(entries.len() <= 50, "远端目标分页越界");
    let entries=entries.iter().map(|item|{let id=item["id"].as_str().filter(|id|valid_id(id)).context("远端目标标识无效")?;Ok(if kind=="projects"{json!({"id":id,"name":item["name"].as_str().unwrap_or(id).chars().take(160).collect::<String>()})}else{ensure!(item["project_id"]==project,"远端聊天项目不符");json!({"id":id,"title":item["title"].as_str().unwrap_or(id).chars().take(160).collect::<String>()})})}).collect::<Result<Vec<Value>>>()?;
    ensure!(
        value["next_offset"].is_null()
            || value["next_offset"]
                .as_u64()
                .is_some_and(|next| next > offset && next <= 1_000_000),
        "远端分页游标无效"
    );
    let mut result = json!({"host_id":connection.host_id,"generation":connection.generation,"offset":offset,"next_offset":value["next_offset"]});
    result[kind] = json!(entries);
    Ok(result)
}

// Upgrades cross the exact same Host/Origin/cookie/generation gates as HTTP.
// Open a direct upstream socket so process HTTP_PROXY cannot acquire the private
// remote token. No renderer Authorization/Cookie header is forwarded.
async fn websocket(
    connection: Arc<Connection>,
    request: Request<Body>,
) -> std::result::Result<axum::response::Response, (StatusCode, String)> {
    use axum::extract::{FromRequestParts, WebSocketUpgrade, ws::Message as LocalMessage};
    use tokio_tungstenite::tungstenite::{
        Message as PeerMessage, client::IntoClientRequest, protocol::WebSocketConfig,
    };
    let fail = |status, message: &str| (status, message.to_owned());
    if request.method() != reqwest::Method::GET
        || request
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
            != Some(connection.local.as_str())
        || request
            .headers()
            .get(header::UPGRADE)
            .and_then(|v| v.to_str().ok())
            .is_none_or(|value| !value.eq_ignore_ascii_case("websocket"))
    {
        return Err(fail(StatusCode::FORBIDDEN, "WebSocket需要精确的会话来源"));
    }
    let path = request
        .uri()
        .path_and_query()
        .map(axum::http::uri::PathAndQuery::as_str)
        .unwrap_or("/");
    if nested::safe_path(path).is_err() {
        return Err(fail(
            StatusCode::FORBIDDEN,
            "WebSocket路径不能跨越固定目标前缀",
        ));
    }
    let mut target = peer_url(&connection, path)
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket地址无效"))?;
    let scheme = if target.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    target
        .set_scheme(scheme)
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket协议无效"))?;
    let mut upstream = target
        .as_str()
        .into_client_request()
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket请求无效"))?;
    for (name, value) in [
        ("host", &connection.upstream_host),
        ("origin", &connection.upstream_origin),
        ("x-workbench-desktop-token", &connection.token),
        ("x-workbench-expected-host-id", &connection.peer_host_id),
    ] {
        upstream.headers_mut().insert(
            header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket头无效"))?,
            value
                .parse()
                .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket头无效"))?,
        );
    }
    upstream.headers_mut().insert(
        header::HeaderName::from_static("x-nexus-relay-ancestors"),
        connection
            .lineage
            .join(",")
            .parse()
            .map_err(|_| fail(StatusCode::BAD_REQUEST, "中继祖先链无效"))?,
    );
    let protocols = request
        .headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if protocols.len() > 1000 {
        return Err(fail(StatusCode::BAD_REQUEST, "WebSocket子协议过长"));
    }
    if !protocols.is_empty() {
        upstream.headers_mut().insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            protocols
                .parse()
                .map_err(|_| fail(StatusCode::BAD_REQUEST, "WebSocket子协议无效"))?,
        );
    }
    let offered: Vec<String> = protocols
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let (mut parts, _) = request.into_parts();
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "无效WebSocket升级"))?
        .max_message_size(REQUEST_LIMIT)
        .max_frame_size(REQUEST_LIMIT);
    let port = target
        .port_or_known_default()
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "WebSocket端口无效"))?;
    let connect = async {
        let stream = tokio::net::TcpStream::connect((
            target
                .host_str()
                .ok_or_else(|| anyhow::anyhow!("缺少主机"))?
                .trim_start_matches('[')
                .trim_end_matches(']'),
            port,
        ))
        .await?;
        stream.set_nodelay(true)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(REQUEST_LIMIT))
            .max_frame_size(Some(REQUEST_LIMIT));
        Ok::<_, anyhow::Error>(
            tokio_tungstenite::client_async_tls_with_config(upstream, stream, Some(config), None)
                .await?,
        )
    };
    let (peer, response) = tokio::select! {_ = connection.cancel.cancelled()=>return Err(fail(StatusCode::GONE,"远程会话已断开")),value=tokio::time::timeout(std::time::Duration::from_secs(15),connect)=>value.map_err(|_|fail(StatusCode::GATEWAY_TIMEOUT,"远程WebSocket连接超时"))?.map_err(|_|fail(StatusCode::BAD_GATEWAY,"远端WebSocket拒绝连接"))?};
    let negotiated = response
        .headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if negotiated
        .as_ref()
        .is_some_and(|protocol| !offered.contains(protocol))
    {
        return Err(fail(StatusCode::BAD_GATEWAY, "远端WebSocket子协议不符"));
    }
    let upgrade = if let Some(protocol) = negotiated {
        upgrade.protocols([protocol])
    } else {
        upgrade
    };
    Ok(upgrade.on_upgrade(move|socket|async move{
        let(mut local_out,mut local_in)=socket.split();let(mut peer_out,mut peer_in)=peer.split();
        {
            let outgoing=async{while let Some(message)=local_in.next().await{let message=match message.map_err(std::io::Error::other)?{LocalMessage::Text(v)=>PeerMessage::Text(v.to_string().into()),LocalMessage::Binary(v)=>PeerMessage::Binary(v),LocalMessage::Ping(v)=>PeerMessage::Ping(v),LocalMessage::Pong(v)=>PeerMessage::Pong(v),LocalMessage::Close(v)=>PeerMessage::Close(v.map(|v|tokio_tungstenite::tungstenite::protocol::CloseFrame{code:v.code.into(),reason:v.reason.to_string().into()}))};peer_out.send(message).await.map_err(std::io::Error::other)?;}Ok::<_,std::io::Error>(())};
            let incoming=async{while let Some(message)=peer_in.next().await{let message=match message.map_err(std::io::Error::other)?{PeerMessage::Text(v)=>LocalMessage::Text(v.to_string().into()),PeerMessage::Binary(v)=>LocalMessage::Binary(v),PeerMessage::Ping(v)=>LocalMessage::Ping(v),PeerMessage::Pong(v)=>LocalMessage::Pong(v),PeerMessage::Close(v)=>LocalMessage::Close(v.map(|v|axum::extract::ws::CloseFrame{code:v.code.into(),reason:v.reason.to_string().into()})),PeerMessage::Frame(_)=>continue};local_out.send(message).await.map_err(std::io::Error::other)?;}Ok::<_,std::io::Error>(())};
            tokio::select!{_ = connection.cancel.cancelled()=>{},_ = outgoing=>{},_ = incoming=>{}}
        }
        let _=tokio::time::timeout(std::time::Duration::from_secs(2),async{let _=tokio::join!(local_out.close(),peer_out.close());}).await;
    }).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Fake {
        host: std::sync::Mutex<String>,
        writes: AtomicUsize,
    }
    async fn fake(
        State(state): State<Arc<Fake>>,
        request: Request<Body>,
    ) -> axum::response::Response {
        assert_eq!(
            request.headers().get("x-workbench-desktop-token").unwrap(),
            "synthetic-remote-token"
        );
        assert!(request.headers().get(header::AUTHORIZATION).is_none());
        assert!(request.headers().get(header::COOKIE).is_none());
        let host = state.host.lock().unwrap().clone();
        if request.uri().path() == "/api/host-identity" {
            return axum::Json(json!({"host_id":host,"protocol":1})).into_response();
        }
        if request
            .headers()
            .get("x-workbench-expected-host-id")
            .and_then(|v| v.to_str().ok())
            != Some(&host)
        {
            return StatusCode::CONFLICT.into_response();
        }
        if request.uri().path() == "/api/tool" {
            state.writes.fetch_add(1, Ordering::SeqCst);
            return Body::new(request.into_body()).into_response();
        }
        if request.uri().path() == "/events" {
            return Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from("id: 1\ndata: remote-only\n\n"))
                .unwrap();
        }
        if request.uri().path() == "/events/live" {
            let stream = futures::stream::once(async {
                Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"data: connected\n\n"))
            })
            .chain(futures::stream::pending());
            return Response::builder()
                .header("content-type", "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap();
        }
        if request.uri().path() == "/ws" {
            use axum::extract::FromRequestParts;
            let (mut parts, _) = request.into_parts();
            return axum::extract::WebSocketUpgrade::from_request_parts(&mut parts, &())
                .await
                .unwrap()
                .protocols(["fixture-v1"])
                .on_upgrade(|mut socket| async move {
                    while let Some(Ok(message)) = socket.next().await {
                        if socket.send(message).await.is_err() {
                            break;
                        }
                    }
                })
                .into_response();
        }
        if request.uri().path() == "/redirect" {
            return Response::builder()
                .status(302)
                .header(header::LOCATION, "https://untrusted.invalid/steal")
                .body(Body::empty())
                .unwrap();
        }
        Response::builder()
            .header("content-type", "text/html")
            .header(header::SET_COOKIE, "remote-private=never-forward")
            .body(Body::from("<html>remote-only</html>"))
            .unwrap()
    }
    fn profile(url: String) -> Profile {
        Profile {
            id: "remote-fixture".into(),
            name: "Fixture".into(),
            transport: "https".into(),
            url,
            expected_host_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            token: "synthetic-remote-token".into(),
            ssh_host: String::new(),
            ssh_user: String::new(),
            ssh_port: 22,
            remote_port: 8774,
            identity_file: String::new(),
            use_ssh_config: false,
            proxy_jump: String::new(),
        }
    }
    async fn fixture() -> Result<(
        tempfile::TempDir,
        Arc<Workbench>,
        Profile,
        Arc<Fake>,
        tokio::task::JoinHandle<()>,
    )> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let state = Arc::new(Fake {
            host: std::sync::Mutex::new("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            writes: AtomicUsize::new(0),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let task = tokio::spawn({
            let state = state.clone();
            async move {
                axum::serve(listener, Router::new().fallback(fake).with_state(state))
                    .await
                    .unwrap()
            }
        });
        Ok((temp, app, profile(url), state, task))
    }
    fn proxy_client(values: &[&Value]) -> Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        for value in values {
            let url = url::Url::parse(value["origin"].as_str().unwrap())?;
            builder = builder.resolve(
                url.host_str().unwrap(),
                std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, url.port().unwrap())),
            );
        }
        Ok(builder.build()?)
    }
    async fn authorized(client: &reqwest::Client, value: &Value) -> Result<String> {
        let response = client.get(value["url"].as_str().unwrap()).send().await?;
        assert_eq!(response.status(), 200);
        assert!(response.headers().get(header::SET_COOKIE).is_none());
        let html = response.text().await?;
        assert!(html.contains("localStorage.clear();sessionStorage.clear()"));
        assert!(html.contains("indexedDB.deleteDatabase"));
        let token = html
            .split("const bootstrapToken=")
            .nth(1)
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let token: String = serde_json::from_str(token)?;
        assert_eq!(
            client
                .get(value["origin"].as_str().unwrap())
                .send()
                .await?
                .status(),
            401
        );
        let response = client
            .post(format!(
                "{}/__remote/ready",
                value["origin"].as_str().unwrap()
            ))
            .header(header::ORIGIN, value["origin"].as_str().unwrap())
            .header("x-nexus-bootstrap", token)
            .send()
            .await?;
        assert_eq!(response.status(), 204);
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()?
            .split(';')
            .next()
            .unwrap()
            .to_string();
        assert!(
            response.headers()[header::SET_COOKIE]
                .to_str()?
                .contains("HttpOnly; SameSite=Strict")
        );
        Ok(cookie)
    }

    #[tokio::test]
    async fn authenticated_websocket_proxy_forwards_frames_and_generation_disconnect_closes_both_peers()
    -> Result<()> {
        use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
        let (_temp, app, profile, _state, server) = fixture().await?;
        let value = connect(&app, &profile, false, Path::new("/usr/bin/ssh")).await?;
        let client = proxy_client(&[&value])?;
        let cookie = authorized(&client, &value).await?;
        let origin = value["origin"].as_str().unwrap();
        let url = origin.replacen("http://", "ws://", 1) + "/ws";
        let request = |with_cookie: bool, origin: &str| -> Result<_> {
            let mut request = url.as_str().into_client_request()?;
            request.headers_mut().insert("origin", origin.parse()?);
            request
                .headers_mut()
                .insert("sec-websocket-protocol", "fixture-v1".parse()?);
            request.headers_mut().insert(
                "authorization",
                "Bearer never-forward-renderer-credential".parse()?,
            );
            if with_cookie {
                request.headers_mut().insert("cookie", cookie.parse()?);
            }
            Ok(request)
        };
        let address = (
            std::net::Ipv4Addr::LOCALHOST,
            url::Url::parse(origin)?.port().unwrap(),
        );
        let denied = tokio_tungstenite::client_async(
            request(false, origin)?,
            tokio::net::TcpStream::connect(address).await?,
        )
        .await;
        assert!(denied.is_err());
        let cross = tokio_tungstenite::client_async(
            request(true, "https://evil.invalid")?,
            tokio::net::TcpStream::connect(address).await?,
        )
        .await;
        assert!(cross.is_err());
        let (mut socket, response) = tokio_tungstenite::client_async(
            request(true, origin)?,
            tokio::net::TcpStream::connect(address).await?,
        )
        .await?;
        assert_eq!(
            response.headers().get("sec-websocket-protocol").unwrap(),
            "fixture-v1"
        );
        socket
            .send(Message::Text("isolated remote text".into()))
            .await?;
        assert_eq!(
            socket.next().await.transpose()?,
            Some(Message::Text("isolated remote text".into()))
        );
        socket
            .send(Message::Binary(vec![1, 2, 3, 4].into()))
            .await?;
        assert_eq!(
            socket.next().await.transpose()?,
            Some(Message::Binary(vec![1, 2, 3, 4].into()))
        );
        invalidate(&app, &profile.id).await;
        let closed = tokio::time::timeout(std::time::Duration::from_secs(4), socket.next()).await?;
        assert!(
            closed.is_none()
                || closed.is_some_and(
                    |message| message.is_err() || matches!(message, Ok(Message::Close(_)))
                )
        );
        server.abort();
        Ok(())
    }
    #[tokio::test]
    async fn whole_remote_generation_origin_identity_and_disconnect() -> Result<()> {
        let (_temp, app, mut profile, state, task) = fixture().await?;
        profile.expected_host_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into();
        assert!(
            connect(&app, &profile, false, Path::new("unused"))
                .await
                .is_err()
        );
        profile.expected_host_id = state.host.lock().unwrap().clone();
        let value = connect(&app, &profile, false, Path::new("unused")).await?;
        let origin = value["origin"].as_str().unwrap();
        let http = proxy_client(&[&value])?;
        let cookie = authorized(&http, &value).await?;
        assert_eq!(
            http.get(value["url"].as_str().unwrap())
                .send()
                .await?
                .status(),
            401
        );
        assert_eq!(http.get(origin).send().await?.status(), 401);
        assert_eq!(
            http.get(origin).send().await?.headers()["referrer-policy"],
            "no-referrer"
        );
        let parsed = url::Url::parse(origin)?;
        assert_eq!(
            parsed.host_str(),
            Some(
                format!(
                    "nexus-remote-{}.localhost",
                    &sha(value["generation"].as_str().unwrap().as_bytes())[..32]
                )
                .as_str()
            )
        );
        for wrong_host in [
            format!("127.0.0.1:{}", parsed.port().unwrap()),
            format!(
                "{}:{}",
                parsed.host_str().unwrap(),
                parsed.port().unwrap().saturating_sub(1)
            ),
        ] {
            let denied = http
                .get(origin)
                .header(header::HOST, wrong_host)
                .header(header::COOKIE, &cookie)
                .send()
                .await?;
            assert_eq!(denied.status(), 403);
            assert_eq!(denied.headers()["referrer-policy"], "no-referrer");
        }

        let page = http
            .get(format!("{origin}/assets/app.js"))
            .header(header::COOKIE, &cookie)
            .send()
            .await?;
        assert!(page.headers().get(header::SET_COOKIE).is_none());
        assert_eq!(
            page.headers()["x-nexus-remote-host"],
            profile.expected_host_id
        );
        assert_eq!(page.text().await?, "<html>remote-only</html>");
        assert_eq!(
            http.post(format!("{origin}/api/tool"))
                .header(header::COOKIE, &cookie)
                .header(header::ORIGIN, "https://foreign.invalid")
                .body("rejected")
                .send()
                .await?
                .status(),
            403
        );
        assert_eq!(
            http.post(format!("{origin}/api/tool"))
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "localhost:9999")
                .body("rejected")
                .send()
                .await?
                .status(),
            403
        );
        let response = http
            .post(format!("{origin}/api/tool"))
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, origin)
            .header(header::AUTHORIZATION, "local-secret-never-forward")
            .body("remote-tool-body")
            .send()
            .await?;
        assert_eq!(response.text().await?, "remote-tool-body");
        assert_eq!(state.writes.load(Ordering::SeqCst), 1);
        assert_eq!(
            http.get(format!("{origin}/events"))
                .header(header::COOKIE, &cookie)
                .send()
                .await?
                .text()
                .await?,
            "id: 1\ndata: remote-only\n\n"
        );
        assert_eq!(
            http.get(format!("{origin}/redirect"))
                .header(header::COOKIE, &cookie)
                .send()
                .await?
                .status(),
            502
        );
        assert_eq!(
            http.get(format!("{origin}/api/remote-hosts"))
                .header(header::COOKIE, &cookie)
                .send()
                .await?
                .status(),
            409
        );
        *state.host.lock().unwrap() = "cccccccc-cccc-4ccc-8ccc-cccccccccccc".into();
        assert_eq!(
            http.post(format!("{origin}/api/tool"))
                .header(header::COOKIE, &cookie)
                .body("must-not-write")
                .send()
                .await?
                .status(),
            409
        );
        assert_eq!(state.writes.load(Ordering::SeqCst), 1);
        *state.host.lock().unwrap() = profile.expected_host_id.clone();
        let second = connect(&app, &profile, false, Path::new("unused")).await?;
        assert_ne!(second["origin"], value["origin"]);
        assert_ne!(second["generation"], value["generation"]);
        let http = proxy_client(&[&value, &second])?;
        let stale = http
            .get(origin)
            .header(header::COOKIE, &cookie)
            .send()
            .await;
        assert!(stale.is_err() || stale.unwrap().status() == StatusCode::GONE);
        let next_cookie = authorized(&http, &second).await?;
        assert_ne!(cookie, next_cookie);
        assert_eq!(
            http.get(second["origin"].as_str().unwrap())
                .header(header::COOKIE, &cookie)
                .send()
                .await?
                .status(),
            401
        );
        let mut events = http
            .get(format!(
                "{}/events/live",
                second["origin"].as_str().unwrap()
            ))
            .header(header::COOKIE, &next_cookie)
            .send()
            .await?;
        assert_eq!(events.chunk().await?.unwrap(), "data: connected\n\n");
        shutdown(&app).await;
        let ended = tokio::time::timeout(std::time::Duration::from_secs(2), events.chunk()).await?;
        assert!(ended.is_err() || ended.unwrap().is_none());
        assert!(
            registry()
                .lock()
                .await
                .get(&key(&app, &profile.id))
                .is_none()
        );
        task.abort();
        Ok(())
    }
    #[tokio::test]
    async fn revision_secrets_invalidation_and_input_validation() -> Result<()> {
        let (_temp, app, profile, _state, task) = fixture().await?;
        let public = handle(
            app.clone(),
            "POST",
            &[],
            json!({"revision":null,"profile":profile}),
        )
        .await?;
        assert_eq!(public["profile"]["has_token"], true);
        assert!(public["profile"].get("token").is_none());
        let id = public["profile"]["id"].as_str().unwrap();
        assert!(
            handle(
                app.clone(),
                "PUT",
                &[id],
                json!({"revision":"stale","profile":profile})
            )
            .await
            .is_err()
        );
        let connected = handle(
            app.clone(),
            "POST",
            &[id, "connect"],
            json!({"revision":public["revision"],"reviewed":true}),
        )
        .await?;
        let listing = handle(app.clone(), "GET", &[], Value::Null).await?;
        assert_eq!(
            listing["profiles"][0]["connection"]["generation"],
            connected["generation"]
        );
        assert!(listing.to_string().find("synthetic-remote-token").is_none());
        assert!(
            handle(
                app.clone(),
                "POST",
                &[id, "disconnect"],
                json!({"generation":"stale"})
            )
            .await
            .is_err()
        );
        assert!(registry().lock().await.get(&key(&app, id)).is_some());
        let mut update = public["profile"].clone();
        update["name"] = json!("Renamed");
        let result = handle(
            app.clone(),
            "PUT",
            &[id],
            json!({"revision":public["revision"],"profile":update}),
        )
        .await?;
        assert_eq!(result["profile"]["has_token"], true);
        assert!(registry().lock().await.get(&key(&app, id)).is_none());
        update["url"] = json!("https://other.invalid");
        let result = handle(
            app.clone(),
            "PUT",
            &[id],
            json!({"revision":result["revision"],"profile":update}),
        )
        .await?;
        assert_eq!(result["profile"]["has_token"], false);
        let mut invalid = profile.clone();
        invalid.url = "https://user:password@example.invalid".into();
        assert!(validate(&invalid).is_err());
        invalid.transport = "ssh".into();
        invalid.ssh_host = "-oProxyCommand=bad".into();
        invalid.ssh_user = "fixture".into();
        assert!(validate(&invalid).is_err());
        task.abort();
        Ok(())
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn fake_ssh_is_reaped_without_network_or_user_credentials() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let script = temp.path().join("ssh-fixture");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 60\n")?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        let mut profile = profile(String::new());
        profile.transport = "ssh".into();
        profile.ssh_host = "fixture.invalid".into();
        profile.ssh_user = "fixture".into();
        let mut upstream = upstream(&profile, &script).await?;
        let pid = upstream.ssh.as_ref().unwrap().id().unwrap();
        stop_child(&mut upstream.ssh).await;
        assert!(upstream.ssh.is_none());
        assert!(
            !std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
        );
        Ok(())
    }
}
