//! Conversation facade over an owned official app-server stdio process.
mod child;
mod client;
mod config;
pub(crate) mod connector_auth;
mod evaluator;
mod host;
pub(crate) mod lifecycle;
pub(crate) mod native_plugins;
mod native_skills;
mod protocol;
pub(crate) mod sessions;
pub(crate) mod workflows;
use super::RunContext;
use anyhow::{Result, ensure};
use codex_app_server_protocol::*;
use codex_app_server_protocol::{ClientRequest, RequestId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Serialize, Deserialize)]
struct Bootstrap {
    home: PathBuf,
    root: PathBuf,
    overrides: Vec<(String, toml::Value)>,
    permission: codex_core_api::PermissionProfile,
    memory: crate::local_memory::EffectiveMemory,
    callback: String,
    token: String,
    main: String,
    agent: String,
    allowed: Vec<codex_protocol::ToolName>,
    tools: Vec<codex_protocol::dynamic_tools::DynamicToolSpec>,
    #[serde(default)]
    native_hooks: Vec<Value>,
    #[serde(default)]
    agent_model_selection: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "purpose", content = "config", rename_all = "snake_case")]
enum Startup {
    Conversation(Box<Bootstrap>),
    Inspect(sessions::InspectBootstrap),
    Prepare(sessions::InspectBootstrap),
    Credentials(connector_auth::CredentialsBootstrap),
}

struct NativeCall {
    args: Value,
    response: Option<Value>,
}
pub struct Control {
    rpc: Arc<client::Rpc>,
    child: Mutex<Option<tokio::process::Child>>,
    root: Mutex<String>,
    turn: Mutex<String>,
    token: String,
    native_hooks: bool,
    shutdown_requested: CancellationToken,
    shutdown_finished: CancellationToken,
    shutdown_error: Mutex<Option<String>>,
    scopes: Mutex<HashMap<(String, String), CancellationToken>>,
    native: Mutex<HashMap<String, NativeCall>>,
    failures: tokio::sync::mpsc::UnboundedSender<String>,
}
impl Control {
    async fn scope(&self, ctx: &Arc<RunContext>, thread: &str, turn: &str) -> Arc<RunContext> {
        let token = self
            .scopes
            .lock()
            .await
            .entry((thread.into(), turn.into()))
            .or_insert_with(|| ctx.cancel.child_token())
            .clone();
        let root = self.root.lock().await.clone();
        ctx.for_kernel_scope(
            if crate::plugin_hooks::models::is_scope(ctx) {
                ctx.agent_id.clone()
            } else {
                (root != thread).then(|| thread.to_owned())
            },
            token,
        )
    }
    async fn stop_scopes(&self, all: bool) {
        let root = self.root.lock().await.clone();
        for ((thread, _), token) in self.scopes.lock().await.iter() {
            if all || thread != &root {
                token.cancel();
            }
        }
    }
    async fn close(&self) -> Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        let mut shutdown_error = None;
        if self.native_hooks {
            self.shutdown_requested.cancel();
            if tokio::time::timeout_at(deadline, self.shutdown_finished.cancelled())
                .await
                .is_err()
            {
                shutdown_error = Some("原生hook会话关闭未按时收束".to_owned());
            } else {
                shutdown_error = self.shutdown_error.lock().await.clone();
            }
        }
        self.rpc.close().await;
        let child = self.child.lock().await.take();
        let Some(mut child) = child else {
            return Ok(());
        };
        let remaining = if self.native_hooks {
            deadline.saturating_duration_since(tokio::time::Instant::now())
        } else {
            Duration::from_secs(12)
        };
        let status = match tokio::time::timeout(remaining, child.wait()).await {
            Ok(result) => result?,
            Err(_) => {
                child.start_kill()?;
                child.wait().await?;
                anyhow::bail!("app-server 未按时退出，已强制回收");
            }
        };
        ensure!(status.success(), "app-server 非正常退出：{status}");
        ensure!(
            shutdown_error.is_none(),
            "原生会话关闭失败：{shutdown_error:?}"
        );
        Ok(())
    }
}

pub(crate) async fn evaluate(ctx: Arc<RunContext>, prompt: String) -> Result<String> {
    evaluator::run(ctx, prompt).await
}
pub(crate) async fn cleanup_evaluation(ctx: &RunContext, terminate: bool) -> Result<()> {
    evaluator::cleanup(ctx, terminate).await
}

pub(crate) async fn run_child() -> Result<()> {
    child::run().await
}
pub(super) async fn set_memory_mode(
    control: &Control,
    mode: codex_protocol::protocol::ThreadMemoryMode,
) -> Result<()> {
    let root = control.root.lock().await.clone();
    let _: ThreadMemoryModeSetResponse = control
        .rpc
        .call(ClientRequest::ThreadMemoryModeSet {
            request_id: RequestId::Integer(0),
            params: ThreadMemoryModeSetParams {
                thread_id: root,
                mode: match mode {
                    codex_protocol::protocol::ThreadMemoryMode::Enabled => {
                        ThreadMemoryMode::Enabled
                    }
                    codex_protocol::protocol::ThreadMemoryMode::Disabled => {
                        ThreadMemoryMode::Disabled
                    }
                },
            },
        })
        .await?;
    Ok(())
}
pub(super) async fn steer(
    ctx: &RunContext,
    text: &str,
    attachments: &[crate::attachments::AttachmentRef],
) -> Result<bool> {
    if crate::computer_history::has_external_context(&ctx.app, &ctx.request, attachments)? {
        super::memory::history_context(ctx).await?;
    }
    let control = ctx
        .control
        .lock()
        .await
        .clone()
        .ok_or_else(|| anyhow::anyhow!("app-server 尚未就绪"))?;
    let thread = control.root.lock().await.clone();
    let turn = control.turn.lock().await.clone();
    let _: TurnSteerResponse = control
        .rpc
        .call(ClientRequest::TurnSteer {
            request_id: RequestId::Integer(0),
            params: TurnSteerParams {
                thread_id: thread,
                expected_turn_id: turn,
                input: crate::attachments::input(
                    &ctx.app,
                    &ctx.request,
                    text.to_owned(),
                    attachments,
                    ctx.model.supports_images,
                )?,
                ..Default::default()
            },
        })
        .await?;
    Ok(true)
}

pub async fn run(ctx: Arc<RunContext>, feedback: Option<String>) -> Result<String> {
    ensure!(!ctx.cancel.is_cancelled(), "运行已取消");
    let memory: crate::local_memory::EffectiveMemory =
        serde_json::from_value(ctx.capabilities["local_memory"].clone())?;
    let home = crate::local_memory::read_home(&ctx.app, &memory)?;
    let address = ctx.app.runtime.address.lock().await.clone();
    let directory = ctx
        .app
        .data
        .join("app-server-runtime")
        .join(crate::types::id("session"));
    std::fs::create_dir_all(&directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    let catalog = directory.join("models.json");
    crate::config::atomic_write(
        &catalog,
        serde_json::to_vec(&json!({"models":ctx.model.catalog()?.iter().map(config::model_info).collect::<Result<Vec<_>>>()?}))?.as_slice(),
        true,
    )?;
    let mut overrides = config::overrides(&ctx.model, &memory, &home, &address, &ctx.rid);
    overrides.push(("model".into(), toml::Value::String(ctx.model.model.clone())));
    overrides.push((
        "model_catalog_json".into(),
        toml::Value::String(catalog.to_string_lossy().into_owned()),
    ));
    overrides.push((
        "approval_policy".into(),
        toml::Value::String("never".into()),
    ));
    let schemas = crate::tools::schemas(&ctx)
        .await?
        .into_iter()
        .filter(|s| s["name"] != "todo_write")
        .collect::<Vec<_>>();
    let mut allowed = schemas
        .iter()
        .map(|s| {
            codex_protocol::ToolName::plain(format!("wb_{}", s["name"].as_str().unwrap_or("")))
        })
        .collect::<Vec<_>>();
    allowed.extend(["update_plan", "request_user_input"].map(codex_protocol::ToolName::plain));
    allowed.extend(
        [
            "spawn_agent",
            "send_message",
            "followup_task",
            "list_agents",
            "wait_agent",
            "interrupt_agent",
        ]
        .map(|name| codex_protocol::ToolName::namespaced("collaboration", name)),
    );
    if memory.use_memories && memory.dedicated_tools {
        allowed.extend(
            ["list", "read", "search"]
                .map(|name| codex_protocol::ToolName::namespaced("memories", name)),
        );
    }
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let agent = ctx.for_agent("kernel-agent-profile".into(), ctx.cancel.child_token());
    let prefix =
        "当前运行能力与规则：以本条说明及本次提供的工具为准，历史工具或权限判断可能已经过时。\n";
    let tools: Vec<codex_protocol::dynamic_tools::DynamicToolSpec> = schemas
        .iter()
        .map(|s| {
            codex_protocol::dynamic_tools::DynamicToolSpec::Function(
                codex_protocol::dynamic_tools::DynamicToolFunctionSpec {
                    name: format!("wb_{}", s["name"].as_str().unwrap_or("")),
                    description: s["description"].as_str().unwrap_or("").to_owned(),
                    input_schema: s["parameters"].clone(),
                    defer_loading: false,
                },
            )
        })
        .collect();
    let boot_tools = tools.clone();
    let boot = Bootstrap {
        agent_model_selection: ctx.model.agent_model_selection,
        home: home.clone(),
        root: ctx.root.clone(),
        overrides,
        permission: crate::tools::kernel_permissions(&ctx)?,
        memory: memory.clone(),
        callback: format!("http://{address}/kernel-callback/{}", ctx.rid),
        token: token.clone(),
        main: format!("{prefix}{}", crate::tools::instructions(&ctx).await?),
        agent: format!("{prefix}{}", crate::tools::instructions(&agent).await?),
        allowed,
        tools,
        native_hooks: crate::plugin_hooks::native::snapshot(&ctx),
    };
    let native_hooks = !boot.native_hooks.is_empty();
    let mut command = command(&ctx.app.app_server_executable, &home, &ctx.root)?;
    let (rpc, child, mut events) = client::Rpc::new(command.spawn()?)?;
    let pid = child.id();
    let (failures, mut failure_rx) = tokio::sync::mpsc::unbounded_channel();
    let control = Arc::new(Control {
        rpc,
        child: Mutex::new(Some(child)),
        root: Mutex::new(String::new()),
        turn: Mutex::new(String::new()),
        token,
        native_hooks,
        shutdown_requested: CancellationToken::new(),
        shutdown_finished: CancellationToken::new(),
        shutdown_error: Mutex::new(None),
        scopes: Mutex::new(HashMap::new()),
        native: Mutex::new(HashMap::new()),
        failures,
    });
    *ctx.control.lock().await = Some(control.clone());
    let mut pending = tokio::task::JoinSet::new();
    let result = {
        let session = async {
            control
                .rpc
                .send(serde_json::to_value(Startup::Conversation(Box::new(boot)))?)
                .await?;
            let ready = tokio::time::timeout(Duration::from_secs(20), events.recv())
                .await?
                .ok_or_else(|| anyhow::anyhow!("app-server 启动已结束"))?;
            ensure!(
                ready["method"] == "workbench/ready",
                "app-server 未就绪：{ready}"
            );
            let receipt = protocol::initialize(&control.rpc, &home).await?;
            ctx.emit(json!({"kind":"kernel_process_started","engine":"app-server","pid":pid}))?;
            let mapping = ctx
                .app
                .store
                .entity("kernel_thread", &ctx.request.thread_id)?;
            let fresh = mapping.is_none();
            let thread = if let Some(mapping) = mapping {
                let existing = sessions::read_bound(&control.rpc, &home, &mapping).await?;
                let response: ThreadResumeResponse = control
                    .rpc
                    .call(ClientRequest::ThreadResume {
                        request_id: RequestId::Integer(0),
                        params: ThreadResumeParams {
                            thread_id: existing.id,
                            model: Some(ctx.model.model.clone()),
                            model_provider: Some("workbench".into()),
                            cwd: Some(ctx.root.to_string_lossy().into_owned()),
                            exclude_turns: true,
                            ..Default::default()
                        },
                    })
                    .await?;
                sessions::validate(&home, &mapping, &response.thread)?;
                response.thread
            } else {
                let response: ThreadStartResponse = control
                    .rpc
                    .call(ClientRequest::ThreadStart {
                        request_id: RequestId::Integer(0),
                        params: ThreadStartParams {
                            model: Some(ctx.model.model.clone()),
                            model_provider: Some("workbench".into()),
                            cwd: Some(ctx.root.to_string_lossy().into_owned()),
                            dynamic_tools: Some(boot_tools.clone()),
                            history_mode: Some(ThreadHistoryMode::Legacy),
                            ..Default::default()
                        },
                    })
                    .await?;
                response.thread
            };
            let root = thread.id.clone();
            *control.root.lock().await = root.clone();
            let mapping = json!({"id":root,"rollout":thread.path,"workspace":ctx.root});
            if fresh {
                sessions::validate_new(&home, &thread)?;
            } else {
                sessions::validate(&home, &mapping, &thread)?;
            }
            ctx.app
                .store
                .put("kernel_thread", &ctx.request.thread_id, mapping)?;
            sessions::save(
                &ctx.app,
                &ctx.request.thread_id,
                &thread,
                Some(&ctx.rid),
                Some(receipt),
            )?;
            let binding = crate::local_memory::binding(&ctx.app, &ctx.request.thread_id)?;
            // Core preserves polluted eligibility on ordinary resumes. Only
            // apply an explicit preference change that raced with startup.
            if binding.generate_memories != memory.generate_memories {
                set_memory_mode(
                    &control,
                    if binding.generate_memories {
                        codex_protocol::protocol::ThreadMemoryMode::Enabled
                    } else {
                        codex_protocol::protocol::ThreadMemoryMode::Disabled
                    },
                )
                .await?;
            }
            let initial_submission = feedback.is_none()
                || matches!(&ctx.request.operation,Some(crate::types::RunOperation::McpAppContext { method, .. }) if method=="ui/message");
            let mut text = feedback.unwrap_or_else(|| ctx.request.prompt.clone());
            if initial_submission
                && !matches!(
                    ctx.request.operation,
                    Some(crate::types::RunOperation::Compact)
                )
            {
                let context = crate::plugin_hooks::lifecycle::prompt(&ctx, &text).await?;
                text.push_str(&context);
            }
            if crate::computer_history::has_external_context(
                &ctx.app,
                &ctx.request,
                &ctx.request.attachments,
            )? {
                super::memory::history_context(&ctx).await?;
            }
            let app_context = crate::mcp_apps::context::for_turn(&ctx)?;
            let hook_context = crate::plugin_hooks::asynchronous::for_turn(&ctx)?;
            if !app_context.is_empty()
                || !hook_context.is_empty()
                || matches!(
                    ctx.request.operation,
                    Some(crate::types::RunOperation::McpAppContext { .. })
                )
            {
                super::memory::external_context(&ctx).await?;
            }
            text.push_str(&app_context);
            text.push_str(&hook_context);
            if !ctx.progress.lock().await.unknown.is_empty() {
                text.push_str(&format!(
                    "\n待核对调用：{:?}",
                    ctx.progress.lock().await.unknown
                ));
            }
            let compact = matches!(
                ctx.request.operation,
                Some(crate::types::RunOperation::Compact)
            );
            if compact {
                ctx.app.store.put_entities(&[("session_operation".into(),ctx.rid.clone(),json!({"id":ctx.rid,"thread_id":ctx.request.thread_id,"action":"compact","status":"executing","created_at":crate::types::now()})),("workflow_lock".into(),ctx.request.thread_id.clone(),json!({"operation_id":ctx.rid,"status":"executing"}))])?;
                let _: ThreadCompactStartResponse = control
                    .rpc
                    .call(ClientRequest::ThreadCompactStart {
                        request_id: RequestId::Integer(0),
                        params: ThreadCompactStartParams {
                            thread_id: root.clone(),
                        },
                    })
                    .await?;
            } else {
                submit(&control, &ctx, text).await?;
            }
            let mut final_text = if compact {
                "已完成官方上下文压缩，原始运行与工具证据保留。".into()
            } else {
                String::new()
            };
            loop {
                let event = tokio::select! {
                    value=events.recv()=>value.ok_or_else(||anyhow::anyhow!("app-server 事件流已结束"))?,
                    Some(error)=failure_rx.recv()=>anyhow::bail!(error),
                    result=pending.join_next(),if !pending.is_empty()=>{result.ok_or_else(||anyhow::anyhow!("app-server 工具通道已结束"))???;continue;},
                    _=ctx.cancel.cancelled()=>{let _=interrupt(&control).await;anyhow::bail!("任务已取消");},
                };
                let method = event["method"].as_str().unwrap_or("");
                let p = &event["params"];
                if method == "workbench/transportClosed" {
                    anyhow::bail!("app-server 连接中断，不自动重放已发送操作：{}", p["error"]);
                }
                if event.get("id").is_some() {
                    let ctx = ctx.clone();
                    let control = control.clone();
                    pending.spawn(async move { host::server_request(ctx, control, event).await });
                    continue;
                }
                let thread = p["threadId"].as_str().unwrap_or(&root);
                if thread != root {
                    if method == "turn/completed" && p["turn"]["status"] != "completed" {
                        host::abort_turn(&control, thread, p["turn"]["id"].as_str().unwrap_or(""))
                            .await;
                    }
                    ctx.emit(json!({"kind":"kernel_agent_event","agent_id":thread,"event":{"type":method,"params":p}}))?;
                    continue;
                }
                match method {
                    "thread/status/changed" => {
                        sessions::status(&ctx.app, &ctx.request.thread_id, p["status"].clone())?
                    }
                    "turn/started" => {
                        if compact {
                            *control.turn.lock().await =
                                p["turn"]["id"].as_str().unwrap_or("").into();
                            ctx.app.store.put("kernel_turn",&ctx.rid,json!({"thread_id":root,"turn_ids":[p["turn"]["id"]],"last_turn_id":p["turn"]["id"],"status":p["turn"]["status"]}))?;
                        }
                        ctx.emit(json!({"kind":"status","label":"Codex 开始执行"}))?;
                    }
                    "item/started" | "item/completed" if p["item"]["type"] == "agentMessage" => {
                        let item = &p["item"];
                        let done = method == "item/completed";
                        ctx.emit(json!({"kind":if done{"assistant_message_completed"}else{"assistant_message_started"},"item_id":item["id"],"turn_id":p["turnId"],"phase":item["phase"],"text":item["text"],"memory_citation":item["memoryCitation"]}))?;
                        if done && (item["phase"] == "final_answer" || item["phase"].is_null()) {
                            final_text = item["text"].as_str().unwrap_or("").to_owned();
                            ctx.emit(json!({"kind":"model_token","text":final_text}))?;
                        }
                    }
                    "item/agentMessage/delta" => {
                        ctx.emit(json!({"kind":"assistant_message_delta","item_id":p["itemId"],"turn_id":p["turnId"],"text":p["delta"]}))?;
                        ctx.emit(
                            json!({"kind":"model_delta","item_id":p["itemId"],"text":p["delta"]}),
                        )?;
                    }
                    "turn/completed" => {
                        if let Some(mut receipt) = ctx.app.store.entity("kernel_turn", &ctx.rid)? {
                            receipt["status"] = p["turn"]["status"].clone();
                            receipt["last_turn_id"] = p["turn"]["id"].clone();
                            ctx.app.store.put("kernel_turn", &ctx.rid, receipt)?;
                        }
                        let status = p["turn"]["status"].as_str().unwrap_or("");
                        ensure!(
                            status == "completed",
                            "app-server 回合未完成：{}",
                            p["turn"]
                        );
                        let goal = ctx.app.store.entity("goal", &ctx.request.thread_id)?;
                        if !compact && goal.is_some_and(|g| g["status"] == "active") {
                            submit(
                                &control,
                                &ctx,
                                "明确目标仍为 active，请继续工作。失败检查与未知副作用不能忽略。"
                                    .into(),
                            )
                            .await?;
                            continue;
                        }
                        break;
                    }
                    "error" if p["willRetry"] != true => {
                        let info = serde_json::from_value::<CodexErrorInfo>(
                            p["error"]["codexErrorInfo"].clone(),
                        )
                        .ok();
                        anyhow::bail!(
                            "{}",
                            kernel_error_message(
                                p["error"]["message"]
                                    .as_str()
                                    .unwrap_or("app-server 内核失败"),
                                info.as_ref()
                            )
                        );
                    }
                    _ => {}
                }
            }
            Ok::<_, anyhow::Error>(final_text)
        };
        tokio::pin!(session);
        tokio::select! {result=&mut session=>result,_=ctx.cancel.cancelled()=>Err(anyhow::anyhow!("任务已取消"))}
    };
    control.stop_scopes(result.is_err()).await;
    let mut cleanup = Ok(());
    while let Some(result) = pending.join_next().await {
        if let Err(error) = result.map_err(anyhow::Error::from).and_then(|r| r) {
            cleanup = Err(error);
        }
    }
    let stopped = control.close().await;
    let observation = sessions::status(
        &ctx.app,
        &ctx.request.thread_id,
        json!({"type":"notLoaded"}),
    );
    *ctx.control.lock().await = None;
    let _ = std::fs::remove_dir_all(&directory);
    let result = result.and_then(|text| {
        stopped?;
        observation?;
        cleanup.map(|_| text)
    });
    if ctx.request.operation.is_some()
        && let Some(mut record) = ctx.app.store.entity("session_operation", &ctx.rid)?
    {
        let status = if result.is_ok() {
            "completed"
        } else {
            "unknown"
        };
        record["status"] = json!(status);
        record["result"] =
            json!({"thread_id":ctx.request.thread_id,"operation_id":ctx.rid,"status":status});
        if let Err(error) = &result {
            record["error"] = json!(error.to_string());
        }
        ctx.app.store.put_entities(&[
            ("session_operation".into(), ctx.rid.clone(), record),
            (
                "workflow_lock".into(),
                ctx.request.thread_id.clone(),
                json!({"operation_id":ctx.rid,"status":status}),
            ),
        ])?;
    }
    result
}

async fn submit(control: &Control, ctx: &RunContext, text: String) -> Result<()> {
    ensure!(!ctx.cancel.is_cancelled(), "输入提交前运行已取消");
    crate::mcp_apps::check_operation(&ctx.app, &ctx.request.operation)?;
    let root = control.root.lock().await.clone();
    let response: TurnStartResponse = control
        .rpc
        .call(ClientRequest::TurnStart {
            request_id: RequestId::Integer(0),
            params: TurnStartParams {
                thread_id: root.clone(),
                input: crate::attachments::input(
                    &ctx.app,
                    &ctx.request,
                    text,
                    &ctx.request.attachments,
                    ctx.model.supports_images,
                )?,
                ..Default::default()
            },
        })
        .await?;
    *control.turn.lock().await = response.turn.id.clone();
    let mut receipt = ctx
        .app
        .store
        .entity("kernel_turn", &ctx.rid)?
        .unwrap_or(json!({"thread_id":root,"turn_ids":[]}));
    receipt["turn_ids"]
        .as_array_mut()
        .ok_or_else(|| anyhow::anyhow!("内核回合记录无效"))?
        .push(json!(response.turn.id));
    receipt["last_turn_id"] = json!(response.turn.id);
    receipt["status"] = json!(response.turn.status);
    ctx.app.store.put("kernel_turn", &ctx.rid, receipt)?;
    Ok(())
}
async fn interrupt(control: &Control) -> Result<()> {
    let thread_id = control.root.lock().await.clone();
    let turn_id = control.turn.lock().await.clone();
    let _: TurnInterruptResponse = control
        .rpc
        .call(ClientRequest::TurnInterrupt {
            request_id: RequestId::Integer(0),
            params: TurnInterruptParams { thread_id, turn_id },
        })
        .await?;
    Ok(())
}

pub(crate) use host::callback;

use codex_protocol::protocol::CodexErrorInfo;
fn kernel_error_message(message: &str, info: Option<&CodexErrorInfo>) -> String {
    let limited = matches!(
        info,
        Some(CodexErrorInfo::RateLimitExceeded)
            | Some(CodexErrorInfo::ResponseTooManyFailedAttempts {
                http_status_code: Some(429)
            })
            | Some(CodexErrorInfo::HttpConnectionFailed {
                http_status_code: Some(429)
            })
            | Some(CodexErrorInfo::ResponseStreamConnectionFailed {
                http_status_code: Some(429)
            })
    ) || (info.is_none() && message.contains("last status: 429"));
    if limited {
        "模型接口持续限流（HTTP 429），内核重试后仍未恢复。本轮已执行操作与详情保留；等待提供商限流解除后再继续，避免重复已成功操作。".into()
    } else {
        message.into()
    }
}

fn command(
    executable: &std::path::Path,
    home: &std::path::Path,
    root: &std::path::Path,
) -> Result<tokio::process::Command> {
    let mut command = tokio::process::Command::new(executable);
    command.arg("app-server").current_dir(root).env_clear();
    for name in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "TEMP",
        "SystemRoot",
        "WINDIR",
        "LANG",
        "LC_ALL",
        "NODE_EXTRA_CA_CERTS",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("CODEX_HOME", home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    Ok(command)
}

#[cfg(test)]
mod error_tests {
    use super::*;
    #[test]
    fn rate_limit_is_distinct_from_tool_failure_and_other_provider_errors() {
        let info = CodexErrorInfo::ResponseTooManyFailedAttempts {
            http_status_code: Some(429),
        };
        assert!(kernel_error_message("retry exhausted", Some(&info)).contains("模型接口持续限流"));
        assert!(
            kernel_error_message(
                "exceeded retry limit, last status: 429 Too Many Requests",
                None
            )
            .contains("详情保留")
        );
        assert_eq!(
            kernel_error_message("Snapshot expired; read a new snapshot", None),
            "Snapshot expired; read a new snapshot"
        );
        assert_eq!(
            kernel_error_message("503 unavailable", Some(&CodexErrorInfo::ServerOverloaded)),
            "503 unavailable"
        );
    }
}
