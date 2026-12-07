//! Official RMCP client behind Workbench's HTTP authority and effect boundary.
use anyhow::{Result, ensure};
use codex_config::types::{AuthKeyringBackendKind, OAuthCredentialsStoreMode};
use codex_exec_server::{
    ExecServerError, HttpClient, HttpHeader, HttpRequestParams, HttpRequestResponse,
    HttpResponseBodyStream,
};
use codex_rmcp_client::{
    McpOAuthRefreshMode, McpProtocolMode, RmcpClient, StreamableHttpBearerToken,
    StreamableHttpRedirectMode,
};
use futures::{FutureExt, future::BoxFuture};
use rmcp::model::{
    ClientCapabilities, Implementation, InitializeRequestParams, PaginatedRequestParams,
};
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU16, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_RESPONSE_BYTES: usize = 8_000_000;
pub type AuthorityCheck = Arc<dyn Fn() -> Result<()> + Send + Sync>;
fn capabilities(interactive: bool) -> ClientCapabilities {
    let mut caps = ClientCapabilities::default();
    caps.extensions = Some(std::collections::BTreeMap::from([(
        "io.modelcontextprotocol/ui".into(),
        serde_json::Map::from_iter([(
            "mimeTypes".into(),
            serde_json::json!(["text/html;profile=mcp-app"]),
        )]),
    )]));
    if interactive {
        caps.elicitation = Some(
            rmcp::model::ElicitationCapability::new()
                .with_form(rmcp::model::FormElicitationCapability::new())
                .with_url(rmcp::model::UrlElicitationCapability::new()),
        );
    }
    caps
}

pub struct Session {
    elicitation: Option<Arc<crate::mcp_elicitation::Handler>>,
    client: Arc<RmcpClient>,
    http: Option<Arc<PolicyHttp>>,
    cancel: CancellationToken,
    authority: Option<AuthorityCheck>,
    attempted: AtomicBool,
}

impl Session {
    pub async fn open(
        connector: &Value,
        cancel: CancellationToken,
        authority: Option<AuthorityCheck>,
    ) -> Result<Self> {
        Self::open_with_elicitation(connector, cancel, authority, None).await
    }
    async fn open_with_elicitation(
        connector: &Value,
        cancel: CancellationToken,
        authority: Option<AuthorityCheck>,
        elicitation: Option<Arc<crate::mcp_elicitation::Handler>>,
    ) -> Result<Self> {
        let cancel = cancel.child_token();
        let http = Arc::new(PolicyHttp::new(
            connector,
            cancel.child_token(),
            authority.clone(),
        )?);
        http.interactive
            .store(elicitation.is_some(), Ordering::SeqCst);
        // ProvidedByHttpClient also prevents OAuth/keyring fallback for anonymous
        // connectors. Only the captured Workbench token may leave this boundary.
        let client = Arc::new(
            RmcpClient::new_streamable_http_client_with_protocol_mode_and_redirect_mode(
                "workbench",
                http.url.as_str(),
                Some(StreamableHttpBearerToken::ProvidedByHttpClient),
                None,
                None,
                None,
                OAuthCredentialsStoreMode::File,
                AuthKeyringBackendKind::default(),
                http.clone(),
                None,
                protocol_mode(connector)?,
                StreamableHttpRedirectMode::AgentPluginV1,
                McpOAuthRefreshMode::Legacy,
            )
            .await?,
        );
        let session = Self {
            elicitation,
            client,
            http: Some(http.clone()),
            cancel: cancel.clone(),
            authority,
            attempted: AtomicBool::new(false),
        };
        let params = InitializeRequestParams::new(
            capabilities(session.elicitation.is_some()),
            Implementation::new("codex-workbench", "0.1.0"),
        )
        .with_protocol_version(protocol_mode(connector)?.preferred_protocol_version());
        let initialized = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(anyhow::anyhow!("MCP 初始化已取消")),
            result = session.client.initialize(params, Some(REQUEST_TIMEOUT), crate::mcp_elicitation::Handler::callback(session.elicitation.clone())) => result.map(|_| ()),
        };
        if let Err(error) = initialized {
            session.close().await;
            return Err(session.public_error(error));
        }
        Ok(session)
    }

    pub async fn list_tools(&self, cursor: Option<String>) -> Result<Value> {
        self.check_authority()?;
        let params = cursor.map(|cursor| {
            let mut params = PaginatedRequestParams::default();
            params.cursor = Some(cursor);
            params
        });
        let result = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => anyhow::bail!("MCP 工具发现已取消"),
            result = self.client.list_tools(params, Some(REQUEST_TIMEOUT)) => result,
        }
        .map_err(|e| self.public_error(e))?;
        bounded_result(result)
    }

    async fn revoked(&self) -> anyhow::Error {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Err(error) = self.check_authority() {
                return error;
            }
        }
    }
    pub fn cancellation(&self) -> CancellationToken {
        self.cancel.clone()
    }
    pub async fn read_resource(&self, uri: &str) -> Result<Value> {
        self.check_authority()?;
        let result = tokio::select! {biased;_=self.cancel.cancelled()=>anyhow::bail!("MCP App加载已取消"),error=self.revoked()=>return Err(error),result=self.client.read_resource(rmcp::model::ReadResourceRequestParams::new(uri),Some(REQUEST_TIMEOUT))=>result};
        self.check_authority()?;
        bounded_result(result?)
    }
    pub async fn call_tool(&self, name: &str, args: Value) -> Result<Value> {
        ensure!(args.is_object(), "MCP 工具参数必须是对象");
        self.check_authority()?;
        ensure!(
            !self.attempted.swap(true, Ordering::SeqCst),
            "MCP 禁止重复工具调用"
        );
        if let Some(handler) = &self.elicitation {
            handler.active.store(true, Ordering::SeqCst);
        }
        let result = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(anyhow::anyhow!("MCP 工具调用已取消")),
            error = self.revoked()=>Err(error),
            result = tokio::time::timeout(crate::mcp_elicitation::CALL_WALL_TIMEOUT,self.client.call_tool(name.into(), Some(args), None, Some(REQUEST_TIMEOUT))) => result.unwrap_or_else(|_|Err(anyhow::anyhow!("MCP调用超过总时间上限"))),
        };
        if let Some(handler) = &self.elicitation {
            handler.active.store(false, Ordering::SeqCst);
        }
        result
            .and_then(|r| {
                // RMCP can convert an HTTP auth failure into isError content.
                // Preserve the host's existing unknown-effect rule for failed
                // HTTP responses after a mutable request was attempted.
                let status = self
                    .http
                    .as_ref()
                    .map(|http| http.call_status.load(Ordering::SeqCst))
                    .unwrap_or(0);
                ensure!(
                    status == 0 || (200..300).contains(&status),
                    "MCP 工具 HTTP 响应失败：{status}"
                );
                bounded_result(r)
            })
            .map_err(|error| {
                let error = self.public_error(error);
                if self
                    .http
                    .as_ref()
                    .map(|http| http.call_attempted.load(Ordering::SeqCst))
                    .unwrap_or(true)
                {
                    anyhow::Error::new(crate::integrations::ExternalOutcomeUnknown(
                        error.to_string(),
                    ))
                } else {
                    error
                }
            })
    }

    pub async fn close(&self) {
        self.cancel.cancel();
        self.client.shutdown().await;
        if let Some(http) = &self.http {
            http.cancel.cancel();
            http.close().await;
        }
    }
    fn check_authority(&self) -> Result<()> {
        ensure!(!self.cancel.is_cancelled(), "MCP 调用已取消");
        if let Some(check) = &self.authority {
            check()?;
        }
        Ok(())
    }
    fn public_error(&self, error: anyhow::Error) -> anyhow::Error {
        self.http.as_ref().map_or_else(
            || anyhow::anyhow!(error.to_string()),
            |http| http.public_error(anyhow::anyhow!(error.to_string())),
        )
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.cancel();
        let client = self.client.clone();
        let http = self.http.clone();
        // Also runs if the owning kernel task is aborted while a request awaits.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                client.shutdown().await;
                if let Some(http) = http {
                    http.cancel.cancel();
                    http.close().await;
                }
            });
        }
    }
}

fn protocol_mode(connector: &Value) -> Result<McpProtocolMode> {
    match connector["protocol"].as_str().unwrap_or("2025-03-26") {
        "2025-03-26" => Ok(McpProtocolMode::Legacy),
        "2026-07-28" => Ok(McpProtocolMode::V20260728),
        _ => anyhow::bail!("不支持的 MCP 协议版本"),
    }
}
fn bounded_result(result: impl serde::Serialize) -> Result<Value> {
    let result = serde_json::to_value(result)?;
    ensure!(
        result.to_string().len() <= MAX_RESPONSE_BYTES,
        "MCP 响应超过8000000字节"
    );
    Ok(result)
}

pub async fn open_for(
    app: &crate::Workbench,
    connector: &Value,
    ctx: Option<&crate::runtime::RunContext>,
    cancel: CancellationToken,
    authority: Option<AuthorityCheck>,
) -> Result<Session> {
    let cancel = cancel.child_token();
    let elicitation = ctx.map(|ctx| {
        crate::mcp_elicitation::Handler::new(ctx, connector, cancel.clone(), authority.clone())
    });
    if connector["transport"] != "stdio" {
        #[cfg_attr(not(feature = "app-server"), allow(unused_mut))]
        let mut configured = connector.clone();
        #[cfg(feature = "app-server")]
        if connector["auth_mode"] == "oauth" {
            ensure!(
                app.store
                    .entity("connector_oauth", connector["id"].as_str().unwrap_or(""))?
                    .is_some_and(|state| state["status"] == "authorized"),
                "请先完成 OAuth 授权"
            );
            if let Some(check) = &authority {
                check()?;
            }
            let credentials = tokio::select! {biased;_=cancel.cancelled()=>anyhow::bail!("MCP 调用已取消"),value=crate::runtime::app_server::connector_auth::credentials(app,connector,"token")=>value?};
            configured["token"] = credentials["token"].clone();
            if let Some(check) = &authority {
                check()?;
            }
        }
        return Session::open_with_elicitation(&configured, cancel, authority, elicitation).await;
    }
    #[cfg(not(feature = "app-server"))]
    {
        let _ = (app, ctx);
        anyhow::bail!("此构建未包含 stdio 沙箱执行器");
    }
    #[cfg(feature = "app-server")]
    {
        let connector_id = connector["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("连接身份缺失"))?;
        let semaphore = app
            .mcp_startups
            .lock()
            .await
            .entry(connector_id.into())
            .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
            .clone();
        let _startup = tokio::select! {biased;_=cancel.cancelled()=>anyhow::bail!("MCP 初始化已取消"),permit=semaphore.acquire()=>permit?};
        ensure!(
            app.store
                .entity("connector_launch", connector_id)?
                .is_none_or(|record| record["status"] == "completed"),
            "本地 MCP 启动结果未确认，请先核对现场并明确解除暂停"
        );
        ensure!(
            connector["launch_approved"] == true,
            "请明确确认本地 MCP 程序的启动权限"
        );
        if let Some(check) = &authority {
            check()?;
        }
        let workspace = connector["workspace_id"].as_str().unwrap_or("default");
        if let Some(ctx) = ctx {
            ensure!(
                ctx.request.workspace_id == workspace,
                "本地 MCP 未授权当前项目"
            );
        }
        let project = app
            .store
            .entity("project", workspace)?
            .ok_or_else(|| anyhow::anyhow!("MCP 项目不存在"))?;
        let source =
            std::path::PathBuf::from(project["path"].as_str().unwrap_or("")).canonicalize()?;
        let root = ctx
            .map(|ctx| ctx.root.clone())
            .unwrap_or_else(|| source.clone());
        let command = connector["command"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("缺少 MCP 程序路径"))?;
        ensure!(
            std::path::Path::new(command).is_absolute() && std::path::Path::new(command).is_file(),
            "MCP 程序必须为现有绝对路径"
        );
        let mut argv = vec![command.to_owned()];
        for arg in connector["args"].as_array().into_iter().flatten() {
            argv.push(
                arg.as_str()
                    .ok_or_else(|| anyhow::anyhow!("MCP 参数必须为字符串"))?
                    .into(),
            );
        }
        ensure!(
            argv.len() <= 100
                && argv
                    .iter()
                    .all(|arg| !arg.contains('\0') && arg.len() <= 16000),
            "MCP 参数过多或过长"
        );
        let mode = ctx
            .map(|ctx| ctx.request.permission_mode)
            .unwrap_or(crate::types::Permission::WorkspaceWrite);
        let mut permission =
            crate::execution::commands::scoped_permissions(&root, &app.data, &source, mode)?;
        if connector["network"] == true && mode != crate::types::Permission::FullAccess {
            permission = codex_core_api::PermissionProfile::from_runtime_permissions(
                &permission.file_system_sandbox_policy(),
                codex_protocol::permissions::NetworkSandboxPolicy::Enabled,
            );
        }
        let mut env = std::collections::HashMap::new();
        for name in [
            "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "TMPDIR", "TEMP",
        ] {
            if let Ok(value) = std::env::var(name) {
                env.insert(name.to_string(), value);
            }
        }
        if let Some(values) = connector["env"].as_object() {
            for (name, value) in values {
                env.insert(
                    name.clone(),
                    value
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("MCP 环境变量无效"))?
                        .into(),
                );
            }
        }
        let cwd = codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(&root)?;
        let params = codex_core::exec::ExecParams {
            command: argv,
            cwd: cwd.clone(),
            expiration: codex_core::exec::ExecExpiration::TimeoutOrCancellation {
                timeout: REQUEST_TIMEOUT,
                cancellation: cancel.clone(),
            },
            capture_policy: codex_core::exec::ExecCapturePolicy::ShellTool,
            env,
            network: None,
            network_environment_id: None,
            sandbox_permissions: codex_core::sandboxing::SandboxPermissions::UseDefault,
            windows_sandbox_level:
                codex_protocol::config_types::WindowsSandboxLevel::RestrictedToken,
            justification: None,
            arg0: None,
        };
        let mut request = codex_core::exec::build_exec_request(
            params,
            &permission,
            &cwd,
            &[cwd.clone().into()],
            &None,
            &Some(app.app_server_executable.clone()),
            codex_sandboxing::SandboxType::WindowsRestrictedToken,
            false,
        )
        .await?;
        #[cfg(target_os = "macos")]
        if mode != crate::types::Permission::FullAccess {
            crate::execution::commands::macos_profile(
                &mut request.command,
                &root,
                &permission,
                None,
            )?;
        }
        let (program, args) = request
            .command
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("MCP 启动命令为空"))?;
        let operation = crate::types::id("mcp-launch");
        let mut record = json_value_launch(connector_id, &operation, &root);
        app.store.put_entities(&[
            (
                "connector_launch".into(),
                connector_id.into(),
                record.clone(),
            ),
            (
                "integration_operation".into(),
                operation.clone(),
                record.clone(),
            ),
        ])?;
        let result=async {
        let client = Arc::new(
            RmcpClient::new_stdio_client_with_protocol_mode(
                program.into(),
                args.iter().map(Into::into).collect(),
                Some(
                    request
                        .env
                        .into_iter()
                        .map(|(k, v)| (k.into(), v.into()))
                        .collect(),
                ),
                &[],
                Some(root.to_string_lossy().into()),
                Arc::new(codex_rmcp_client::LocalStdioServerLauncher::new(root)),
                protocol_mode(connector)?,
            )
            .await?,
        );
        let session = Session {
            elicitation,
            client,
            http: None,
            cancel: cancel.clone(),
            authority,
            attempted: AtomicBool::new(false),
        };
        let params = InitializeRequestParams::new(
            capabilities(session.elicitation.is_some()),
            Implementation::new("codex-workbench", "0.1.0"),
        )
        .with_protocol_version(protocol_mode(connector)?.preferred_protocol_version());
        let result = tokio::select! {biased;_=cancel.cancelled()=>Err(anyhow::anyhow!("MCP 初始化已取消")),result=session.client.initialize(params,Some(REQUEST_TIMEOUT),crate::mcp_elicitation::Handler::callback(session.elicitation.clone()))=>result.map(|_|())};
        if let Err(error) = result {
            session.close().await;
            return Err(error);
        }
        session.check_authority()?;
        Ok::<_,anyhow::Error>(session)
        }.await;
        record["status"] = serde_json::json!(if result.is_ok() {
            "completed"
        } else {
            "unknown"
        });
        if result.is_err() {
            record["error"] = serde_json::json!("本地 MCP 启动未确认，请核对项目文件和程序状态");
        }
        app.store.put_entities(&[
            (
                "connector_launch".into(),
                connector_id.into(),
                record.clone(),
            ),
            ("integration_operation".into(), operation.clone(), record),
        ])?;
        result.map_err(|error| {
            anyhow::Error::new(crate::integrations::ExternalOutcomeUnknown(
                error.to_string(),
            ))
        })
    }
}

#[cfg(feature = "app-server")]
fn json_value_launch(connector: &str, operation: &str, root: &std::path::Path) -> Value {
    serde_json::json!({"id":connector,"operation_id":operation,"status":"executing","workspace":root,"created_at":crate::types::now()})
}

pub async fn resolve_launch(app: &crate::Workbench, id: &str, body: &Value) -> Result<Value> {
    ensure!(body["reviewed"] == true, "请先核对本地 MCP 程序和项目文件");
    let semaphore = app
        .mcp_startups
        .lock()
        .await
        .entry(id.into())
        .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone();
    let _guard = semaphore.acquire().await?;
    ensure!(
        !app.runtime
            .active
            .lock()
            .await
            .values()
            .any(|ctx| ctx.capabilities["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|tool| tool["connector_id"] == id)),
        "请先结束使用该连接的运行"
    );
    let mut record = app
        .store
        .entity("connector_launch", id)?
        .ok_or_else(|| anyhow::anyhow!("没有待核对的启动记录"))?;
    ensure!(
        body["operation_id"] == record["operation_id"],
        "启动记录已变化，请刷新后核对"
    );
    ensure!(record["status"] != "completed", "启动记录已经确认");
    record["status"] = serde_json::json!("completed");
    record["resolution"] = serde_json::json!({"reviewed":true,"at":crate::types::now(),"meaning":"现场已核对；不重放原调用"});
    app.store.put_entities(&[
        ("connector_launch".into(), id.into(), record.clone()),
        (
            "integration_operation".into(),
            record["operation_id"].as_str().unwrap_or("").into(),
            record.clone(),
        ),
    ])?;
    Ok(record)
}

/// A server-issued input round is a one-use continuation, never a retry of the
/// original operation. Consume admission before sending, including on failure.
#[derive(Default)]
struct ToolContinuations {
    original: Option<Value>,
    expected: Option<(Value, Vec<String>)>,
}
impl ToolContinuations {
    fn admit(&mut self, request: &Value, repeated: bool) -> Result<()> {
        let mut core = request["params"].clone();
        let params = core
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("缺少工具参数"))?;
        let responses = params.remove("inputResponses");
        let state = params.remove("requestState").unwrap_or(Value::Null);
        // RMCP allocates a fresh progress token for each wire request.
        if let Some(meta) = params.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.remove("progressToken");
        }
        if !repeated {
            ensure!(
                responses.is_none() && state.is_null(),
                "禁止首发携带续传状态"
            );
            self.original = Some(core);
            return Ok(());
        }
        let (expected_state, keys) = self
            .expected
            .take()
            .ok_or_else(|| anyhow::anyhow!("没有待回复的输入请求"))?;
        ensure!(
            self.original.as_ref() == Some(&core) && state == expected_state,
            "续传不属于原工具调用"
        );
        if keys.is_empty() {
            ensure!(responses.is_none(), "无输入请求的续传不能携带回复");
        } else {
            let responses = responses
                .as_ref()
                .and_then(Value::as_object)
                .ok_or_else(|| anyhow::anyhow!("缺少输入回复"))?;
            ensure!(
                responses.len() == keys.len()
                    && keys
                        .iter()
                        .all(|key| responses.get(key).is_some_and(|v| matches!(
                            v["action"].as_str(),
                            Some("accept" | "decline" | "cancel")
                        ))),
                "输入回复不匹配"
            );
        }
        Ok(())
    }
    fn observe(&mut self, result: &Value) {
        if result["resultType"] != "input_required" {
            return;
        }
        let requests = result["inputRequests"].as_object();
        if requests.is_some_and(|requests| {
            requests.len() > 16
                || requests.values().any(|v| {
                    !matches!(
                        v["method"].as_str(),
                        Some("elicitation/create" | "openai/elicitation/create")
                    )
                })
        }) {
            return;
        }
        let state = result.get("requestState").cloned().unwrap_or(Value::Null);
        let keys = requests
            .map(|r| r.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        if !keys.is_empty() || state.is_string() {
            self.expected = Some((state, keys));
        }
    }
}
struct CallObserver {
    ledger: Arc<Mutex<ToolContinuations>>,
    id: Option<Value>,
    bytes: Vec<u8>,
    sse: bool,
}
impl CallObserver {
    fn message(&mut self, message: &[u8]) {
        if let Ok(value) = serde_json::from_slice::<Value>(message)
            && self.id.as_ref() == Some(&value["id"])
        {
            self.ledger
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .observe(&value["result"]);
            self.id = None;
        }
    }
    fn observe(&mut self, bytes: &[u8]) {
        if self.id.is_none() {
            return;
        }
        self.bytes.extend_from_slice(bytes);
        if !self.sse {
            let message = self.bytes.clone();
            self.message(&message);
        } else {
            // Decode only complete SSE events; arbitrary network chunk boundaries
            // must not authorize an incomplete continuation.
            loop {
                let end = self
                    .bytes
                    .windows(2)
                    .position(|w| w == b"\n\n")
                    .map(|i| (i, 2))
                    .or_else(|| {
                        self.bytes
                            .windows(4)
                            .position(|w| w == b"\r\n\r\n")
                            .map(|i| (i, 4))
                    });
                let Some((end, width)) = end else { break };
                let event = String::from_utf8_lossy(&self.bytes[..end]);
                let data = event
                    .lines()
                    .filter_map(|line| {
                        line.strip_prefix("data:")
                            .map(|s| s.strip_prefix(' ').unwrap_or(s))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                self.message(data.as_bytes());
                self.bytes.drain(..end + width);
            }
        }
    }
}

struct PolicyHttp {
    continuations: Arc<Mutex<ToolContinuations>>,
    modern: bool,
    interactive: AtomicBool,
    client: reqwest::Client,
    url: url::Url,
    token: Option<String>,
    cancel: CancellationToken,
    authority: Option<AuthorityCheck>,
    call_attempted: AtomicBool,
    call_status: AtomicU16,
    cleaned: AtomicBool,
    session: Mutex<Option<String>>,
}

impl PolicyHttp {
    fn new(
        c: &Value,
        cancel: CancellationToken,
        authority: Option<AuthorityCheck>,
    ) -> Result<Self> {
        Ok(Self {
            continuations: Arc::new(Mutex::new(ToolContinuations::default())),
            modern: c["protocol"] == "2026-07-28",
            interactive: AtomicBool::new(false),
            url: crate::integrations::validate_service(c["url"].as_str().unwrap_or(""))?,
            token: c["token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .connect_timeout(REQUEST_TIMEOUT)
                .build()?,
            cancel,
            authority,
            call_attempted: AtomicBool::new(false),
            call_status: AtomicU16::new(0),
            cleaned: AtomicBool::new(false),
            session: Mutex::new(None),
        })
    }

    fn public_error(&self, error: anyhow::Error) -> anyhow::Error {
        let message = error.to_string();
        anyhow::anyhow!(self.token.as_ref().map_or(message.clone(), |token| {
            message.replace(token, "[redacted]")
        }))
    }

    async fn response(
        &self,
        params: HttpRequestParams,
    ) -> Result<reqwest::Response, ExecServerError> {
        if url::Url::parse(&params.url).ok().as_ref() != Some(&self.url)
            || !matches!(params.method.as_str(), "POST" | "GET" | "DELETE")
        {
            return Err(ExecServerError::Protocol("MCP 请求超出已授权地址".into()));
        }
        let cleanup = params.method == "DELETE";
        let mut request = self.client.request(
            reqwest::Method::from_bytes(params.method.as_bytes())
                .map_err(|_| ExecServerError::Protocol("MCP HTTP 方法无效".into()))?,
            self.url.clone(),
        );
        for header in params.headers {
            if header.value_env_var.is_some() {
                return Err(ExecServerError::Protocol("MCP 禁止读取环境凭据".into()));
            }
            if !header.name.eq_ignore_ascii_case("authorization") {
                request = request.header(header.name, header.value);
            }
        }
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let body = params
            .body
            .as_ref()
            .and_then(|body| serde_json::from_slice::<Value>(&body.0).ok());
        let method = body
            .as_ref()
            .and_then(|body| body["method"].as_str().map(str::to_string));
        if let Some(body) = params.body {
            request = request.body(body.into_inner());
        }
        request = request.timeout(if cleanup {
            CLEANUP_TIMEOUT
        } else if self.interactive.load(Ordering::SeqCst) {
            crate::mcp_elicitation::CALL_WALL_TIMEOUT
        } else {
            Duration::from_millis(params.timeout_ms.unwrap_or(30_000).min(30_000))
        });
        // Validate the complete HTTP request before classifying any side effect.
        let request = request
            .build()
            .map_err(|_| ExecServerError::Protocol("MCP HTTP 请求无效".into()))?;
        if !cleanup && self.cancel.is_cancelled() {
            return Err(ExecServerError::Protocol("MCP 调用已取消".into()));
        }
        if !cleanup && let Some(check) = &self.authority {
            check().map_err(|e| ExecServerError::Protocol(e.to_string()))?;
        }
        if method.as_deref() == Some("tools/call") {
            let repeated = self.call_attempted.swap(true, Ordering::SeqCst);
            if !self.modern && repeated {
                return Err(ExecServerError::Protocol("MCP 禁止自动重放工具调用".into()));
            }
            self.continuations
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .admit(body.as_ref().unwrap_or(&Value::Null), repeated)
                .map_err(|error| {
                    ExecServerError::Protocol(format!("MCP 禁止自动重放工具调用：{error}"))
                })?;
        }
        let send = self.client.execute(request);
        let response = if cleanup { send.await } else {
            tokio::select! { biased; _ = self.cancel.cancelled() => return Err(ExecServerError::Protocol("MCP 调用已取消".into())), result = send => result }
        }.map_err(|e| ExecServerError::HttpRequest(e.without_url().to_string()))?;
        if method.as_deref() == Some("tools/call") {
            self.call_status
                .store(response.status().as_u16(), Ordering::SeqCst);
        }
        if let Some(session) = response
            .headers()
            .get("Mcp-Session-Id")
            .and_then(|v| v.to_str().ok())
        {
            *self
                .session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session.into());
        }
        Ok(response)
    }

    async fn close(&self) {
        let session = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(session) = session
            && !self.cleaned.swap(true, Ordering::SeqCst)
        {
            let mut request = self
                .client
                .delete(self.url.clone())
                .header("Mcp-Session-Id", session)
                .header("MCP-Protocol-Version", "2025-03-26")
                .timeout(CLEANUP_TIMEOUT);
            if let Some(token) = &self.token {
                request = request.bearer_auth(token);
            }
            let _ = request.send().await;
        }
    }
}

impl HttpClient for PolicyHttp {
    fn http_request(
        &self,
        params: HttpRequestParams,
    ) -> BoxFuture<'_, Result<HttpRequestResponse, ExecServerError>> {
        async move {
            let (mut response, mut body) = self.http_request_stream(params).await?;
            let mut bytes = Vec::new();
            while let Some(chunk) = body.recv().await? {
                bytes.extend_from_slice(&chunk);
            }
            response.body = bytes.into();
            Ok(response)
        }
        .boxed()
    }

    fn http_request_stream(
        &self,
        params: HttpRequestParams,
    ) -> BoxFuture<'_, Result<(HttpRequestResponse, HttpResponseBodyStream), ExecServerError>> {
        async move {
            let cleanup = params.method == "DELETE";
            let call_id = params.body.as_ref().and_then(|body| serde_json::from_slice::<Value>(&body.0).ok()).filter(|v|v["method"]=="tools/call").map(|v|v["id"].clone());
            let response = self.response(params).await?;
            let observer = CallObserver { ledger:self.continuations.clone(), id:call_id.filter(|_|self.modern), bytes:Vec::new(), sse:response.headers().get("content-type").is_some_and(|v|v.as_bytes().starts_with(b"text/event-stream")) };
            let headers = response.headers().iter().map(|(name, value)| Ok(HttpHeader { name: name.as_str().into(), value: value.to_str().map_err(|_| ExecServerError::Protocol("MCP 响应头无效".into()))?.into(), value_env_var: None })).collect::<Result<Vec<_>, ExecServerError>>()?;
            let envelope = HttpRequestResponse { status: response.status().as_u16(), headers, body: Vec::new().into() };
            let cancel = if cleanup { CancellationToken::new() } else { self.cancel.clone() };
            let stream = futures::stream::try_unfold((response, 0usize, cancel, observer), |(mut response, total, cancel, mut observer)| async move {
                let error = |message: &str| codex_http_client::HttpError::Build(message.into());
                let chunk = tokio::select! { biased; _ = cancel.cancelled() => return Err(error("MCP 调用已取消")), result = response.chunk() => result.map_err(|_| error("MCP 响应流中断"))? };
                match chunk {
                    Some(chunk) if chunk.len() <= MAX_RESPONSE_BYTES - total => {
                        let total = total + chunk.len();
                        observer.observe(&chunk);
                        Ok(Some((chunk, (response, total, cancel, observer))))
                    }
                    Some(_) => Err(error("MCP 响应超过8000000字节")),
                    None => Ok(None),
                }
            });
            Ok((envelope, HttpResponseBodyStream::from_stream(stream)))
        }.boxed()
    }
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn server_input_round_is_one_use_and_cannot_change_or_restart_the_operation() -> Result<()> {
        let original = json!({"id":1,"params":{"name":"write","arguments":{"value":1}}});
        let required = json!({"resultType":"input_required","inputRequests":{"form":{"method":"elicitation/create"}},"requestState":"state"});
        let continuation = json!({"id":2,"params":{"name":"write","arguments":{"value":1},"inputResponses":{"form":{"action":"accept","content":{"ok":true}}},"requestState":"state"}});
        let mut ledger = ToolContinuations::default();
        ledger.admit(&original, false)?;
        assert!(ledger.admit(&original, true).is_err());
        ledger.observe(&required);
        let mut wrong = continuation.clone();
        wrong["params"]["arguments"]["value"] = json!(2);
        assert!(ledger.admit(&wrong, true).is_err());
        assert!(ledger.admit(&continuation, true).is_err());
        ledger.observe(&required);
        ledger.admit(&continuation, true)?;
        assert!(ledger.admit(&continuation, true).is_err());
        ledger.observe(&json!({"resultType":"input_required","inputRequests":{"sample":{"method":"sampling/createMessage"}},"requestState":"state"}));
        assert!(ledger.admit(&continuation, true).is_err());
        Ok(())
    }
    #[test]
    fn incomplete_or_unmatched_sse_cannot_authorize_a_continuation() {
        let ledger = Arc::new(Mutex::new(ToolContinuations::default()));
        let mut observer = CallObserver {
            ledger: ledger.clone(),
            id: Some(json!(2)),
            bytes: Vec::new(),
            sse: true,
        };
        observer.observe(b"data: {\"id\":1,\"result\":{\"resultType\":\"input_required\",\"requestState\":\"wrong\"}}\n\n");
        observer.observe(b"event: message\r\ndata: {\"id\":2,\"result\":{\"resultType\":\"input_required\",\"requestState\":\"ok\"}}\r\n");
        assert!(ledger.lock().expect("ledger").expected.is_none());
        observer.observe(b"\r\n");
        assert_eq!(
            ledger
                .lock()
                .expect("ledger")
                .expected
                .as_ref()
                .map(|(state, _)| state),
            Some(&json!("ok"))
        );
    }
}
