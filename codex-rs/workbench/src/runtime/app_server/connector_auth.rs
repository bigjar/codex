//! OAuth is explicit and isolated from the user's CLI credential namespace.
use super::{Startup, native_plugins::private_home, sessions::Connection};
use crate::Workbench;
use anyhow::{Result, ensure};
use codex_app_server_protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CredentialsBootstrap {
    home: PathBuf,
    url: String,
    action: String,
}
fn save_record(store: &crate::store::Store, id: &str, record: Value) -> Result<()> {
    let mut changes = vec![("connector_oauth".into(), id.into(), record.clone())];
    if let Some(operation) = record["operation_id"].as_str() {
        changes.push(("integration_operation".into(), operation.into(), record));
    }
    store.put_entities(&changes)
}

pub(crate) async fn start(app: &Workbench, id: &str) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let mut captured = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("连接不存在"))?;
    ensure!(
        captured["auth_mode"] == "oauth" && captured["transport"] != "stdio",
        "请先保存 HTTP OAuth 配置"
    );
    crate::integrations::validate_service(captured["url"].as_str().unwrap_or(""))?;
    if let Some(previous) = app.store.entity("connector_oauth", id)? {
        ensure!(
            !matches!(
                previous["status"].as_str(),
                Some("starting" | "waiting" | "clearing" | "unknown")
            ),
            "授权结果未确认；请先核对或明确清除本机授权记录"
        );
    }
    let operation = crate::types::id("oauth");
    let mut record = json!({"id":id,"connector_id":id,"action":"oauth-login","url":captured["url"],"operation_id":operation,"status":"starting","created_at":crate::types::now()});
    captured["connected"] = json!(false);
    captured["revision"] = json!(crate::types::id("revision"));
    record["connector_revision"] = captured["revision"].clone();
    app.store.put_entities(&[
        ("connector".into(), id.into(), captured.clone()),
        ("connector_oauth".into(), id.into(), record.clone()),
        (
            "integration_operation".into(),
            operation.clone(),
            record.clone(),
        ),
    ])?;
    let prepared = async {
        let home = private_home(app, &format!("oauth-{id}"))?;
        let connection = Connection::open(app, &home, None).await?;
        Ok::<_, anyhow::Error>((home, connection))
    }
    .await;
    let (home, mut connection) = match prepared {
        Ok(value) => value,
        Err(error) => {
            record["status"] = json!("unknown");
            save_record(&app.store, id, record)?;
            return Err(error);
        }
    };
    let result = async {
        let _: ConfigWriteResponse = connection
            .rpc
            .call(ClientRequest::ConfigValueWrite {
                request_id: RequestId::Integer(0),
                params: ConfigValueWriteParams {
                    key_path: "mcp_oauth_credentials_store".into(),
                    value: json!("file"),
                    merge_strategy: MergeStrategy::Replace,
                    file_path: Some(home.join("config.toml").to_string_lossy().into()),
                    expected_version: None,
                },
            })
            .await?;
        let _: ConfigWriteResponse = connection
            .rpc
            .call(ClientRequest::ConfigValueWrite {
                request_id: RequestId::Integer(0),
                params: ConfigValueWriteParams {
                    key_path: "mcp_servers.connector".into(),
                    value: json!({"url":captured["url"]}),
                    merge_strategy: MergeStrategy::Replace,
                    file_path: Some(home.join("config.toml").to_string_lossy().into()),
                    expected_version: None,
                },
            })
            .await?;
        let response: McpServerOauthLoginResponse = connection
            .rpc
            .call(ClientRequest::McpServerOauthLogin {
                request_id: RequestId::Integer(0),
                params: McpServerOauthLoginParams {
                    name: "connector".into(),
                    thread_id: None,
                    client_registration: Some(McpServerOauthClientRegistration::Auto),
                    scopes: None,
                    timeout_secs: Some(180),
                },
            })
            .await?;
        let url = url::Url::parse(&response.authorization_url)?;
        ensure!(
            (url.scheme() == "https"
                || url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
                && url.username().is_empty()
                && url.password().is_none(),
            "授权地址不符合要求"
        );
        Ok::<_, anyhow::Error>(response)
    }
    .await;
    let response = match result {
        Ok(response) => response,
        Err(error) => {
            let _ = connection.close().await;
            record["status"] = json!("unknown");
            save_record(&app.store, id, record)?;
            return Err(error);
        }
    };
    record["status"] = json!("waiting");
    record["authorization_issued_at"] = json!(crate::types::now());
    record["authorization_url"] = json!(response.authorization_url);
    record["login_id"] = json!(response.login_id);
    save_record(&app.store, id, record.clone())?;
    let public = json!({"id":id,"connector_id":id,"connector_revision":record["connector_revision"],"authorization_url":response.authorization_url,"authorization_issued_at":record["authorization_issued_at"],"status":"waiting","operation_id":operation});
    let store = app.store.clone();
    let id = id.to_owned();
    tokio::spawn(async move {
        let result = tokio::time::timeout(Duration::from_secs(190), async {
            loop {
                ensure!(
                    store.entity("connector", &id)?.as_ref() == Some(&captured),
                    "连接配置或授权已变化"
                );
                ensure!(
                    store
                        .entity("connector_oauth", &id)?
                        .is_some_and(|now| now["operation_id"] == record["operation_id"]
                            && now["status"] == "waiting"),
                    "授权等待已取消"
                );
                let event = {
                    let mut events = connection
                        .notifications
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    events.pop()
                };
                if let Some(event) = event {
                    if event["method"] == "workbench/transportClosed" {
                        anyhow::bail!("授权连接中断");
                    }
                    if event["params"]["loginId"] == record["login_id"] {
                        ensure!(event["params"]["success"] == true, "授权未完成");
                        ensure!(
                            store.entity("connector", &id)?.as_ref() == Some(&captured),
                            "连接配置或授权已变化"
                        );
                        return Ok::<_, anyhow::Error>(());
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        let closed = connection.close().await;
        record["status"] = json!(if matches!(result, Ok(Ok(()))) && closed.is_ok() {
            "authorized"
        } else {
            "unknown"
        });
        record
            .as_object_mut()
            .map(|object| object.remove("authorization_url"));
        if store
            .entity("connector_oauth", &id)
            .ok()
            .flatten()
            .is_some_and(|now| now["operation_id"] == record["operation_id"])
            && let Ok(Some(mut now)) = store.entity("connector_oauth", &id)
        {
            if now["status"] == "clearing" {
                now["stage"] = json!("stopped");
                let _ = save_record(&store, &id, now);
            } else {
                let _ = save_record(&store, &id, record);
            }
        }
    });
    Ok(public)
}

pub(crate) async fn credentials(app: &Workbench, connector: &Value, action: &str) -> Result<Value> {
    let id = connector["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("连接身份缺失"))?;
    let home = private_home(app, &format!("oauth-{id}"))?;
    let mut command = super::command(&app.app_server_executable, &home, &app.default_workspace)?;
    command.stderr(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    let boot = Startup::Credentials(CredentialsBootstrap {
        home,
        url: connector["url"].as_str().unwrap_or("").into(),
        action: action.into(),
    });
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("授权子进程不可用"))?;
    stdin
        .write_all(format!("{}\n", serde_json::to_string(&boot)?).as_bytes())
        .await?;
    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(45), child.wait_with_output()).await??;
    ensure!(
        output.status.success() && output.stdout.len() <= 1_000_000,
        "OAuth 凭据不可用或已过期，请重新授权"
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}
pub(crate) async fn logout(app: &Workbench, id: &str) -> Result<Value> {
    let _gate = app.configuration_gate.acquire().await?;
    let connector = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("连接不存在"))?;
    let mut disconnected = connector.clone();
    disconnected["connected"] = json!(false);
    disconnected["revision"] = json!(crate::types::id("revision"));
    app.store.put("connector", id, disconnected)?;
    if let Some(mut operation) = app.store.entity("connector_oauth", id)?
        && matches!(operation["status"].as_str(), Some("waiting" | "clearing"))
    {
        operation["status"] = json!("clearing");
        app.store.put("connector_oauth", id, operation)?;
        tokio::time::timeout(Duration::from_secs(16), async {
            loop {
                if app
                    .store
                    .entity("connector_oauth", id)?
                    .is_some_and(|now| now["stage"] == "stopped")
                {
                    return Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await??;
    }
    let mut urls = std::collections::HashSet::new();
    if let Some(url) = connector["url"].as_str().filter(|url| !url.is_empty()) {
        urls.insert(url.to_owned());
    }
    for record in app.store.entities("integration_operation")? {
        if record["connector_id"] == id
            && let Some(url) = record["url"].as_str()
        {
            urls.insert(url.into());
        }
    }
    for url in &urls {
        let mut scoped = connector.clone();
        scoped["url"] = json!(url);
        credentials(app, &scoped, "logout").await?;
    }
    let operation = crate::types::id("oauth-clear");
    save_record(
        &app.store,
        id,
        json!({"id":id,"connector_id":id,"operation_id":operation,"action":"oauth-clear","status":"cleared","urls":urls,"created_at":crate::types::now()}),
    )?;
    Ok(json!({"connector_id":id,"cleared":true,"status":"cleared","operation_id":operation}))
}
pub(super) async fn credentials_child(boot: CredentialsBootstrap) -> Result<()> {
    ensure!(
        std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .is_some_and(|path| path == boot.home)
            && !std::fs::symlink_metadata(&boot.home)?
                .file_type()
                .is_symlink(),
        "OAuth 隔离目录不符"
    );
    use codex_config::types::{AuthKeyringBackendKind, OAuthCredentialsStoreMode};
    let value = if boot.action == "logout" {
        codex_rmcp_client::delete_oauth_tokens(
            "connector",
            &boot.url,
            OAuthCredentialsStoreMode::File,
            AuthKeyringBackendKind::default(),
        )
        .await?;
        json!({"cleared":true})
    } else {
        ensure!(boot.action == "token", "不支持的凭据操作");
        let http = Arc::new(OAuthHttp::new()?);
        let client=codex_rmcp_client::RmcpClient::new_streamable_http_client_with_protocol_mode_and_redirect_mode("connector",&boot.url,None,None,None,None,OAuthCredentialsStoreMode::File,AuthKeyringBackendKind::default(),http,None,codex_rmcp_client::McpProtocolMode::Legacy,codex_rmcp_client::StreamableHttpRedirectMode::AgentPluginV1,codex_rmcp_client::McpOAuthRefreshMode::Coordinated).await?;
        use futures::FutureExt;
        client
            .initialize(
                rmcp::model::InitializeRequestParams::new(
                    rmcp::model::ClientCapabilities::default(),
                    rmcp::model::Implementation::new("codex-workbench", "0.1.0"),
                ),
                Some(Duration::from_secs(30)),
                Box::new(|_, _| {
                    async {
                        Ok(codex_rmcp_client::ElicitationResponse {
                            action: codex_rmcp_client::ElicitationAction::Cancel,
                            content: None,
                            meta: None,
                        })
                    }
                    .boxed()
                }),
            )
            .await?;
        // Public readonly operation performs the official refresh/persistence path.
        // No tools/call is sent while obtaining the current access token.
        client
            .list_tools(None, Some(Duration::from_secs(30)))
            .await?;
        let credentials = client
            .managed_oauth_credentials()
            .await
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("OAuth 需要重新授权"))?;
        client.shutdown().await;
        let stored = serde_json::to_value(credentials)?;
        let token = stored["token_response"]["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("OAuth 没有访问令牌"))?;
        json!({"token":token})
    };
    println!("{value}");
    Ok(())
}

struct OAuthHttp(reqwest::Client);
impl OAuthHttp {
    fn new() -> Result<Self> {
        Ok(Self(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()?,
        ))
    }
}
impl codex_exec_server::HttpClient for OAuthHttp {
    fn http_request(
        &self,
        params: codex_exec_server::HttpRequestParams,
    ) -> futures::future::BoxFuture<
        '_,
        Result<codex_exec_server::HttpRequestResponse, codex_exec_server::ExecServerError>,
    > {
        use futures::{FutureExt, StreamExt};
        async move {
            let url = url::Url::parse(&params.url).map_err(|_| {
                codex_exec_server::ExecServerError::Protocol("OAuth URL 无效".into())
            })?;
            if !(url.scheme() == "https"
                || url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(codex_exec_server::ExecServerError::Protocol(
                    "OAuth URL 未获准".into(),
                ));
            }
            let mut request = self.0.request(
                reqwest::Method::from_bytes(params.method.as_bytes()).map_err(|_| {
                    codex_exec_server::ExecServerError::Protocol("OAuth 方法无效".into())
                })?,
                url,
            );
            for header in params.headers {
                if header.value_env_var.is_some() {
                    return Err(codex_exec_server::ExecServerError::Protocol(
                        "OAuth 禁止读取环境凭据".into(),
                    ));
                }
                request = request.header(header.name, header.value);
            }
            if let Some(body) = params.body {
                request = request.body(body.into_inner());
            }
            let response = request.send().await.map_err(|_| {
                codex_exec_server::ExecServerError::HttpRequest("OAuth HTTP 请求失败".into())
            })?;
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    value
                        .to_str()
                        .ok()
                        .map(|value| codex_exec_server::HttpHeader {
                            name: name.as_str().into(),
                            value: value.into(),
                            value_env_var: None,
                        })
                })
                .collect();
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|_| {
                    codex_exec_server::ExecServerError::Protocol("OAuth 响应读取失败".into())
                })?;
                if bytes.len() + chunk.len() > 8_000_000 {
                    return Err(codex_exec_server::ExecServerError::Protocol(
                        "OAuth 响应过大".into(),
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(codex_exec_server::HttpRequestResponse {
                status,
                headers,
                body: bytes.into(),
            })
        }
        .boxed()
    }
    fn http_request_stream(
        &self,
        params: codex_exec_server::HttpRequestParams,
    ) -> futures::future::BoxFuture<
        '_,
        Result<
            (
                codex_exec_server::HttpRequestResponse,
                codex_exec_server::HttpResponseBodyStream,
            ),
            codex_exec_server::ExecServerError,
        >,
    > {
        use futures::FutureExt;
        async move {
            let mut response = self.http_request(params).await?;
            let bytes = std::mem::replace(&mut response.body, Vec::new().into()).into_inner();
            let stream = codex_exec_server::HttpResponseBodyStream::from_chunks(vec![bytes]);
            Ok((response, stream))
        }
        .boxed()
    }
}

fn relay_receipt(record: &Value) -> Value {
    json!({"id":record["id"],"connector_id":record["connector_id"],"operation_id":record["operation_id"],"connector_revision":record["connector_revision"],"status":record["status"],"query_digest":record["query_digest"],"claimed_at":record["claimed_at"],"finished_at":record["finished_at"],"no_replay":true})
}
pub(crate) fn status(app: &Workbench, id: &str) -> Result<Value> {
    let mut status = app
        .store
        .entity("connector_oauth", id)?
        .unwrap_or(json!({"status":"none"}));
    status["connector_id"] = json!(id);
    if let Some(operation) = status["operation_id"].as_str() {
        let key = crate::types::sha(json!([id, operation]).to_string().as_bytes());
        if let Some(record) = app.store.entity("connector_oauth_relay", &key)? {
            status["callback_relay"] = relay_receipt(&record);
            status
                .as_object_mut()
                .map(|value| value.remove("authorization_url"));
        }
    }
    Ok(status)
}
struct CallbackClaim {
    store: crate::store::Store,
    key: String,
    active: bool,
}
impl Drop for CallbackClaim {
    fn drop(&mut self) {
        if self.active
            && let Ok(Some(mut record)) = self.store.entity("connector_oauth_relay", &self.key)
            && record["status"] == "claimed"
        {
            record["status"] = json!("unknown");
            record["finished_at"] = json!(crate::types::now());
            let _ = self.store.put("connector_oauth_relay", &self.key, record);
        }
    }
}
/// A fixed connector-owned delivery endpoint, not a general localhost proxy.
/// A claim is durable before the only outbound GET; unknown calls are inspected,
/// never resent. Only digests are stored, never code/state/query request bodies.
pub(crate) async fn callback(app: &Workbench, id: &str, body: &Value) -> Result<Value> {
    ensure!(crate::types::valid_id(id), "OAuth连接标识无效");
    let operation = body["operation_id"]
        .as_str()
        .filter(|value| crate::types::valid_id(value))
        .ok_or_else(|| anyhow::anyhow!("OAuth操作标识无效"))?;
    let revision = body["connector_revision"]
        .as_str()
        .filter(|value| crate::types::valid_id(value))
        .ok_or_else(|| anyhow::anyhow!("OAuth连接修订无效"))?;
    let raw = body["query"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("OAuth回调查询缺失"))?;
    let digest = crate::oauth_callback::query_digest(raw)?;
    let key = crate::types::sha(json!([id, operation]).to_string().as_bytes());
    let gate = app.configuration_gate.acquire().await?;
    if let Some(record) = app.store.entity("connector_oauth_relay", &key)? {
        ensure!(
            record["query_digest"] == digest && record["connector_revision"] == revision,
            "OAuth回调已被其他内容认领，拒绝重复投递"
        );
        return Ok(relay_receipt(&record));
    }
    let connector = app
        .store
        .entity("connector", id)?
        .ok_or_else(|| anyhow::anyhow!("OAuth连接不存在"))?;
    let oauth = app
        .store
        .entity("connector_oauth", id)?
        .ok_or_else(|| anyhow::anyhow!("OAuth操作不存在"))?;
    ensure!(
        connector["auth_mode"] == "oauth"
            && connector["transport"] != "stdio"
            && connector["revision"] == revision
            && oauth["connector_revision"] == revision
            && oauth["operation_id"] == operation
            && oauth["status"] == "waiting",
        "OAuth操作或连接身份已变化，拒绝回调"
    );
    let issued = oauth["authorization_issued_at"]
        .as_str()
        .or_else(|| oauth["created_at"].as_str())
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .ok_or_else(|| anyhow::anyhow!("OAuth操作时效无效"))?;
    ensure!(
        (0..=180).contains(
            &chrono::Utc::now()
                .signed_duration_since(issued)
                .num_seconds()
        ),
        "OAuth回调已过期"
    );
    let authorization = oauth["authorization_url"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("OAuth授权地址已失效"))?;
    let callback = crate::oauth_callback::Callback::from_authorization(authorization)?;
    ensure!(callback.query_digest(raw)? == digest, "OAuth回调指纹无效");
    let target = callback.with_query(raw)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .build()?;
    let mut record = json!({"id":key,"connector_id":id,"operation_id":operation,"connector_revision":revision,"status":"claimed","query_digest":digest,"authorization_digest":callback.authorization_digest,"redirect_digest":crate::types::sha(callback.target.as_str().as_bytes()),"claimed_at":crate::types::now()});
    app.store
        .put("connector_oauth_relay", &key, record.clone())?;
    let mut claim = CallbackClaim {
        store: app.store.clone(),
        key: key.clone(),
        active: true,
    };
    drop(gate);
    let response = tokio::time::timeout(
        Duration::from_secs(10),
        client.get(target).header("accept", "text/html").send(),
    )
    .await;
    // Do not format reqwest errors: they may contain the callback's secret query.
    record["status"] = json!(
        if matches!(response,Ok(Ok(ref response)) if response.status().is_success()) {
            "delivered"
        } else {
            "unknown"
        }
    );
    record["finished_at"] = json!(crate::types::now());
    app.store
        .put("connector_oauth_relay", &key, record.clone())?;
    claim.active = false;
    Ok(relay_receipt(&record))
}
