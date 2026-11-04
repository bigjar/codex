//! Official hook schema/matching/outputs with host-owned trust and tool execution.
pub mod asynchronous;
pub mod lifecycle;
pub mod models;
pub mod native;
use crate::{Workbench, runtime::RunContext};
use anyhow::{Result, ensure};
use futures::FutureExt;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};

#[derive(Clone)]
pub struct Proof {
    pub project: String,
    pub plugin: String,
    pub digest: String,
}
tokio::task_local! {static PROOF:Proof;}
pub fn current_proof() -> Option<Proof> {
    PROOF.try_with(Clone::clone).ok()
}
pub fn in_hook() -> bool {
    current_proof().is_some()
}
pub fn validate(raw: &Value) -> Result<codex_config::HookEventsToml> {
    ensure!(
        raw.is_object() && raw.to_string().len() <= 32000,
        "Hook配置必须是32 KB以内的对象"
    );
    for (event, groups) in raw.as_object().into_iter().flatten() {
        ensure!(
            codex_hooks::HOOK_EVENT_NAMES.contains(&event.as_str()),
            "未知原生Hook事件"
        );
        let groups = groups
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("Hook匹配组无效"))?;
        for group in groups {
            ensure!(
                codex_hooks::HOOK_EVENT_NAMES_WITH_MATCHERS.contains(&event.as_str())
                    || group.get("matcher").is_none(),
                "该Hook事件不支持matcher"
            );
            ensure!(
                group
                    .as_object()
                    .is_some_and(|g| g.keys().all(|k| matches!(k.as_str(), "matcher" | "hooks"))),
                "Hook匹配字段无效"
            );
            if let Some(matcher) = group["matcher"].as_str() {
                ensure!(matcher.len() <= 200, "Hook匹配表达式过长");
                regex::Regex::new(matcher)?;
            }
            let handlers = group["hooks"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("Hook处理器无效"))?;
            for h in handlers {
                ensure!(
                    matches!(
                        h["type"].as_str(),
                        Some("mcp_tool" | "command" | "prompt" | "agent")
                    ) && h.as_object().is_some_and(|o| o.keys().all(|k| matches!(
                        k.as_str(),
                        "type"
                            | "server"
                            | "tool"
                            | "input"
                            | "command"
                            | "timeout"
                            | "statusMessage"
                            | "async"
                            | "prompt"
                            | "model"
                            | "max_turns"
                            | "max_output_tokens"
                    ))),
                    "仅支持MCP、命令或模型型hook"
                );
                if matches!(h["type"].as_str(), Some("prompt" | "agent")) {
                    models::validate(h)?;
                    continue;
                }
                ensure!(
                    ["prompt", "model", "max_turns", "max_output_tokens"]
                        .iter()
                        .all(|k| h.get(*k).is_none()),
                    "非模型hook不能携带模型字段"
                );
                ensure!(
                    h["type"] == "command"
                        || ["server", "tool"].iter().all(|k| h[*k]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()
                                && s.len() <= 200
                                && !s.chars().any(char::is_control))),
                    "Hook目标无效"
                );
                ensure!(
                    h.get("async").is_none_or(Value::is_boolean),
                    "async需为布尔值"
                );
                if h["type"] == "command" {
                    ensure!(
                        h["command"].as_str().is_some_and(|s| !s.trim().is_empty()
                            && s.len() <= 8000
                            && !s.contains('\0')),
                        "Hook命令无效或超过8 KB"
                    );
                    ensure!(
                        ["server", "tool", "input"]
                            .iter()
                            .all(|k| h.get(*k).is_none()),
                        "命令型hook不能混用MCP字段"
                    );
                } else {
                    ensure!(h.get("command").is_none(), "MCP hook不能携带命令");
                }
                ensure!(
                    h.get("timeout")
                        .is_none_or(|v| v.as_u64().is_some_and(|n| (1..=30).contains(&n))),
                    "Hook截止需在1至30秒内"
                );
            }
        }
    }
    let hooks: codex_config::HookEventsToml = serde_json::from_value(raw.clone())?;
    ensure!(hooks.handler_count() <= 8, "每插件最多8个hook");
    Ok(hooks)
}
pub fn snapshot(app: &Workbench, project: &str) -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    for plugin in crate::integrations::active_plugins(app, project)? {
        if plugin["hooks"].is_null() || plugin["hooks"] == json!({}) {
            continue;
        }
        validate(&plugin["hooks"])?;
        let id = plugin["id"].as_str().unwrap_or("");
        let digest = crate::types::sha(
            json!([
                project,
                plugin["id"],
                plugin["version"],
                plugin["name"],
                plugin["description"],
                plugin["skills"],
                plugin["hooks"],
                crate::integrations::connector_binding(&plugin)
            ])
            .to_string()
            .as_bytes(),
        );
        let trust = app
            .store
            .entity("plugin_hook_trust", &format!("{project}:{id}"))?;
        let trusted = trust
            .as_ref()
            .is_some_and(|t| t["enabled"] == true && t["digest"] == digest);
        entries.push(json!({"plugin_id":id,"name":plugin["name"],"project_id":project,"hooks":plugin["hooks"],"digest":digest,"enabled":plugin["enabled"],"trusted":trusted,"trust_status":if trusted{"trusted"}else if trust.is_some(){"modified"}else{"untrusted"}}));
    }
    Ok(entries)
}
impl Proof {
    pub fn verify(&self, app: &Workbench) -> Result<()> {
        ensure!(
            snapshot(app, &self.project)?
                .iter()
                .any(|h| h["plugin_id"] == self.plugin
                    && h["digest"] == self.digest
                    && h["trusted"] == true
                    && h["enabled"] == true),
            "Hook内容或信任已变化"
        );
        Ok(())
    }
}
pub async fn configure(
    app: &Arc<Workbench>,
    project: &str,
    plugin: &str,
    body: &Value,
) -> Result<Value> {
    let _configuration = if body.get("hooks").is_some() || body["enabled"] == true {
        Some(app.configuration_gate.acquire().await?)
    } else {
        None
    };
    ensure!(
        app.store.entity("project", project)?.is_some(),
        "项目不存在"
    );
    if let Some(raw) = body.get("hooks") {
        ensure!(
            app.runtime.active.lock().await.is_empty(),
            "请等待运行结束后修改hook"
        );
        validate(raw)?;
        let mut p = app
            .store
            .entity("plugin", plugin)?
            .ok_or_else(|| anyhow::anyhow!("插件不存在"))?;
        ensure!(body["hooks"].to_string().len() <= 32000, "Hook配置过大");
        p["hooks"] = raw.clone();
        app.store.put("plugin", plugin, p)?;
    }
    let item = snapshot(app, project)?
        .into_iter()
        .find(|h| h["plugin_id"] == plugin)
        .ok_or_else(|| anyhow::anyhow!("插件没有hook"))?;
    if let Some(enabled) = body["enabled"].as_bool() {
        ensure!(
            body["digest"] == item["digest"],
            "Hook内容已变化，请重新核对"
        );
        ensure!(
            !enabled || body["reviewed"] == true,
            "请核对hook事件、目标和输入后明确信任"
        );
        app.store.put(
            "plugin_hook_trust",
            &format!("{project}:{plugin}"),
            json!({"enabled":enabled,"digest":item["digest"],"at":crate::types::now()}),
        )?;
    }
    Ok(json!({"hooks":snapshot(app,project)?}))
}
#[derive(Clone)]
struct Executor {
    ctx: Arc<RunContext>,
    proof: Proof,
    parent: String,
    command_server: String,
    commands: HashMap<String, Command>,
    models: HashMap<String, Value>,
    mcps: HashMap<String, Mcp>,
}
#[derive(Clone)]
struct Mcp {
    server: String,
    tool: String,
    event: String,
}
#[derive(Clone)]
struct Command {
    text: String,
    asynchronous: bool,
}
fn invocation_key(executor: &Executor, tool: &str, input: &Value) -> String {
    crate::types::sha(
        json!([
            executor.ctx.rid,
            executor.ctx.agent_id,
            executor.parent,
            executor.proof.plugin,
            executor.proof.digest,
            tool,
            input
        ])
        .to_string()
        .as_bytes(),
    )
}
impl codex_hooks::HookMcpExecutor for Executor {
    fn execute(
        &self,
        call: codex_hooks::HookMcpCall,
    ) -> futures::future::BoxFuture<'_, Result<codex_hooks::HookMcpOutput>> {
        async move {
            self.proof.verify(&self.ctx.app)?;
            if call.server == self.command_server && self.models.contains_key(&call.tool) {
                if self.models[&call.tool]["async"] == true {
                    return asynchronous::schedule(self.clone(), call).await;
                }
                return models::evaluate(self, call).await;
            }
            if call.server == self.command_server && self.mcps.contains_key(&call.tool) {
                return asynchronous::schedule(self.clone(), call).await;
            }
            if call.server == self.command_server {
                if self
                    .commands
                    .get(&call.tool)
                    .is_some_and(|c| c.asynchronous)
                {
                    return asynchronous::schedule(self.clone(), call).await;
                }
                return self.command(call, None).await;
            }
            self.mcp(call, None).await
        }
        .boxed()
    }
}
impl Executor {
    fn mcp_tool(&self, call: &codex_hooks::HookMcpCall) -> Result<&Value> {
        let target = self
            .mcps
            .get(&call.tool)
            .filter(|_| call.server == self.command_server);
        let (server, tool) = target.map_or((call.server.as_str(), call.tool.as_str()), |t| {
            (t.server.as_str(), t.tool.as_str())
        });
        self.ctx.capabilities["tools"]
            .as_array()
            .and_then(|ts| {
                ts.iter()
                    .find(|t| t["connector_id"] == server && t["remote_name"] == tool)
            })
            .ok_or_else(|| anyhow::anyhow!("Hook工具不在本次连接能力中"))
    }
    async fn mcp(
        &self,
        call: codex_hooks::HookMcpCall,
        call_id: Option<&str>,
    ) -> Result<codex_hooks::HookMcpOutput> {
        let tool = self.mcp_tool(&call)?;
        let server = tool["connector_id"].as_str().unwrap_or("").to_owned();
        let cancel = self.ctx.cancel.child_token();
        let ctx = self
            .ctx
            .for_kernel_scope(self.ctx.agent_id.clone(), cancel.clone());
        let timer = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            tokio::time::sleep(call.timeout.min(Duration::from_secs(30))).await;
            cancel.cancel();
        }));
        let name = tool["name"].as_str().unwrap_or("").to_owned();
        let id = call_id
            .map(str::to_owned)
            .unwrap_or_else(|| crate::types::id("hook-call"));
        let result = PROOF
            .scope(
                self.proof.clone(),
                crate::tools::dispatch(
                    ctx.clone(),
                    &name,
                    Value::Object(call.input),
                    &id,
                    Some(&self.parent),
                ),
            )
            .await;
        timer.abort();
        self.proof.verify(&self.ctx.app)?;
        ensure!(!ctx.cancel.is_cancelled(), "Hook取消或超时");
        let result = result?;
        ensure!(result["ok"] == true, "Hook工具执行失败：{result}");
        let text = result["result"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        ensure!(text.len() <= 4000, "Hook输出超过4000字节");
        Ok(codex_hooks::HookMcpOutput {
            text,
            source_tool_namespace: Some(server),
        })
    }
    async fn command(
        &self,
        call: codex_hooks::HookMcpCall,
        call_id: Option<&str>,
    ) -> Result<codex_hooks::HookMcpOutput> {
        let command = self
            .commands
            .get(&call.tool)
            .ok_or_else(|| anyhow::anyhow!("Hook命令身份无效"))?;
        let cancel = self.ctx.cancel.child_token();
        let mut ctx = self
            .ctx
            .for_kernel_scope(self.ctx.agent_id.clone(), cancel.clone());
        let owned = Arc::get_mut(&mut ctx).ok_or_else(|| anyhow::anyhow!("Hook执行作用域无效"))?;
        if owned.request.permission_mode == crate::types::Permission::FullAccess {
            owned.request.permission_mode = crate::types::Permission::WorkspaceWrite;
            owned.request.full_access_approved = false;
        }
        let proof = self.proof.clone();
        let app = ctx.app.clone();
        let timeout = call.timeout.min(Duration::from_secs(30));
        let deadline = tokio::time::Instant::now()
            + ctx
                .remaining_time()
                .map_or(timeout, |remaining| timeout.min(remaining));
        let monitor = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            loop {
                if tokio::time::Instant::now() >= deadline || proof.verify(&app).is_err() {
                    cancel.cancel();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }));
        let args = json!({"command":command.text,"stdin":call.input["payload"],"timeout":call.timeout.as_secs().clamp(1,30),"plugin_id":self.proof.plugin});
        let call_id = call_id
            .map(str::to_owned)
            .unwrap_or_else(|| crate::types::id("hook-command"));
        let result = PROOF
            .scope(
                self.proof.clone(),
                crate::tools::dispatch(
                    ctx.clone(),
                    "plugin_hook_command",
                    args,
                    &call_id,
                    Some(&self.parent),
                ),
            )
            .await;
        monitor.abort();
        self.proof.verify(&ctx.app)?;
        ensure!(!ctx.cancel.is_cancelled(), "Hook命令取消或超时");
        let result = result?;
        ensure!(
            result["outcome_unknown"] != true,
            "Hook命令结果未知，请核对证据"
        );
        let output = &result["result"];
        let stdout = output["stdout"].as_str().unwrap_or("");
        let stderr = output["stderr"].as_str().unwrap_or("");
        ensure!(
            stdout.len() <= 4000 && stderr.len() <= 4000,
            "Hook输出超过4000字节"
        );
        let text = match output["exit_code"].as_i64() {
            Some(0) => stdout.to_owned(),
            Some(2) => json!({"decision":"block","reason":if stderr.trim().is_empty(){"Hook命令拒绝了操作"}else{stderr}}).to_string(),
            _ => anyhow::bail!("Hook命令失败：{result}"),
        };
        Ok(codex_hooks::HookMcpOutput {
            text,
            source_tool_namespace: None,
        })
    }
}

/// This internal tool is available only inside a verified hook task-local scope.
pub async fn execute_command(ctx: Arc<RunContext>, args: &Value) -> Result<Value> {
    let proof = current_proof().ok_or_else(|| anyhow::anyhow!("缺少Hook执行来源"))?;
    proof.verify(&ctx.app)?;
    ensure!(args["plugin_id"] == proof.plugin, "Hook插件身份不匹配");
    // The executor provides a bounded scratch stdin file; event data is never code.
    let result = crate::execution::commands::execute_command_input(
        ctx.clone(),
        args["command"].as_str().unwrap_or(""),
        args["timeout"].as_u64().unwrap_or(30),
        ctx.cancel.clone(),
        None,
        Some(&args["stdin"].to_string()),
    )
    .await?;
    Ok(
        json!({"ok":matches!(result["exit_code"].as_i64(),Some(0|2)),"outcome_unknown":result["outcome_unknown"],"result":result}),
    )
}

async fn engine(ctx: &Arc<RunContext>, entry: &Value, parent: &str) -> Result<codex_hooks::Hooks> {
    let proof = Proof {
        project: ctx.request.workspace_id.clone(),
        plugin: entry["plugin_id"].as_str().unwrap_or("").into(),
        digest: entry["digest"].as_str().unwrap_or("").into(),
    };
    proof.verify(&ctx.app)?;
    let root = codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(
        ctx.app
            .data
            .join("native-integrations/hooks")
            .join(&proof.plugin),
    )?;
    let mut adapted = entry["hooks"].clone();
    if let Some(events) = adapted.as_object_mut() {
        events.retain(|event, _| !native::is_native(event));
    }
    let command_server = crate::types::id("hook-command-adapter");
    let mut commands = HashMap::new();
    let mut models = HashMap::new();
    let mut mcps = HashMap::new();
    for (event, groups) in adapted.as_object_mut().into_iter().flatten() {
        for group in groups.as_array_mut().into_iter().flatten() {
            for handler in group["hooks"].as_array_mut().into_iter().flatten() {
                if handler["type"] == "mcp_tool" && handler["async"] == true {
                    let key = format!("mcp-{}", mcps.len());
                    mcps.insert(
                        key.clone(),
                        Mcp {
                            server: handler["server"].as_str().unwrap_or("").into(),
                            tool: handler["tool"].as_str().unwrap_or("").into(),
                            event: event.clone(),
                        },
                    );
                    handler["server"] = json!(command_server);
                    handler["tool"] = json!(key);
                    handler.as_object_mut().map(|h| h.remove("async"));
                    continue;
                }
                let modeled = matches!(handler["type"].as_str(), Some("prompt" | "agent"));
                if handler["type"] != "command" && !modeled {
                    continue;
                }
                let key = if modeled {
                    format!("model-{}", models.len())
                } else {
                    format!("command-{}", commands.len())
                };
                if modeled {
                    models.insert(key.clone(), handler.clone());
                } else {
                    commands.insert(
                        key.clone(),
                        Command {
                            text: handler["command"].as_str().unwrap_or("").to_owned(),
                            asynchronous: handler["async"] == true,
                        },
                    );
                }
                let mut payload = json!({});
                for field in [
                    "session_id",
                    "turn_id",
                    "transcript_path",
                    "cwd",
                    "hook_event_name",
                    "model",
                    "permission_mode",
                ] {
                    payload[field] = json!(format!("${{{field}}}"));
                }
                let fields: &[&str] = match event.as_str() {
                    "UserPromptSubmit" => &["prompt"],
                    "Stop" => &["stop_hook_active", "last_assistant_message"],
                    "PermissionRequest" => &["tool_name", "tool_input"],
                    _ => &["tool_name", "tool_input", "tool_use_id"],
                };
                for field in fields {
                    payload[*field] = json!(format!("${{{field}}}"));
                }
                if event == "PostToolUse" {
                    payload["tool_response"] = json!("${tool_response}");
                }
                let status_message = handler.get("statusMessage").cloned();
                *handler = json!({"type":"mcp_tool","server":command_server,"tool":key,"input":{"payload":payload},"timeout":handler["timeout"].as_u64().unwrap_or(30)});
                if let Some(status) = status_message {
                    handler["statusMessage"] = status;
                }
            }
        }
    }
    let source = codex_plugin::PluginHookSource {
        plugin_id: codex_plugin::PluginId::parse(&format!("{}@workbench", proof.plugin))
            .map_err(anyhow::Error::msg)?,
        plugin_root: root.clone(),
        plugin_data_root: root.join("data"),
        source_path: root.join("hooks.json"),
        source_relative_path: "hooks.json".into(),
        hooks: serde_json::from_value(adapted)?,
    };
    // Adapt command handlers to the host executor; never enable direct engine spawn.
    let (config, _events) = codex_hooks::Hooks::new(
        codex_hooks::HooksConfig {
            feature_enabled: true,
            bypass_hook_trust: true,
            plugin_hook_sources: vec![source],
            ..Default::default()
        },
        codex_protocol::ThreadId::new(),
        Arc::new(Executor {
            ctx: ctx.clone(),
            proof,
            parent: parent.into(),
            command_server,
            commands,
            models,
            mcps,
        }),
    )?;
    ensure!(
        config.startup_warnings().is_empty(),
        "Hook加载失败：{:?}",
        config.startup_warnings()
    );
    Ok(config)
}
pub async fn around(
    ctx: &Arc<RunContext>,
    name: &str,
    args: &Value,
    call: &str,
    result: Option<&Value>,
) -> Result<Vec<String>> {
    if in_hook() || name == "run_code" {
        return Ok(vec![]);
    }
    let mut contexts = Vec::new();
    for entry in ctx.capabilities["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| h["trusted"] == true && h["enabled"] == true)
    {
        let hooks = engine(ctx, entry, call).await?;
        let cwd = codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(&ctx.root)?;
        let session = session_id(ctx)?;
        let (events, blocked, reason, added) = if let Some(result) = result {
            let r = hooks
                .run_post_tool_use(codex_hooks::PostToolUseRequest {
                    session_id: session,
                    turn_id: ctx.rid.clone(),
                    subagent: None,
                    cwd,
                    transcript_path: None,
                    model: ctx.model.model.clone(),
                    permission_mode: format!("{:?}", ctx.request.permission_mode),
                    tool_name: name.into(),
                    matcher_aliases: vec![format!("wb_{name}")],
                    tool_use_id: call.into(),
                    tool_input: args.clone(),
                    tool_response: result.clone(),
                })
                .await;
            (
                r.hook_events,
                r.should_block,
                r.feedback_message,
                r.additional_contexts,
            )
        } else {
            let r = hooks
                .run_pre_tool_use(codex_hooks::PreToolUseRequest {
                    session_id: session,
                    turn_id: ctx.rid.clone(),
                    subagent: None,
                    cwd,
                    transcript_path: None,
                    model: ctx.model.model.clone(),
                    permission_mode: format!("{:?}", ctx.request.permission_mode),
                    tool_name: name.into(),
                    matcher_aliases: vec![format!("wb_{name}")],
                    tool_use_id: call.into(),
                    tool_input: args.clone(),
                })
                .await;
            ensure!(r.updated_input.is_none(), "当前hook不支持改写工具参数");
            (
                r.hook_events,
                r.should_block,
                r.block_reason,
                r.additional_contexts,
            )
        };
        hooks.shutdown().await;
        for event in &events {
            ctx.emit(json!({"kind":"plugin_hook_completed","plugin_id":entry["plugin_id"],"event":event}))?;
        }
        ensure!(
            events.iter().all(|e| matches!(
                e.run.status,
                codex_protocol::protocol::HookRunStatus::Completed
                    | codex_protocol::protocol::HookRunStatus::Blocked
            )),
            "Hook未正常完成，原操作暂停"
        );
        ensure!(!blocked, "Hook阻止了操作：{}", reason.unwrap_or_default());
        contexts.extend(added.into_iter().map(|c| c.text));
    }
    Ok(contexts)
}
fn session_id(ctx: &RunContext) -> Result<codex_protocol::ThreadId> {
    let identity = crate::types::sha(
        json!([
            ctx.request.workspace_id,
            ctx.request.thread_id,
            ctx.agent_id
        ])
        .to_string()
        .as_bytes(),
    );
    codex_protocol::ThreadId::from_string(&format!(
        "{}-{}-{}-{}-{}",
        &identity[..8],
        &identity[8..12],
        &identity[12..16],
        &identity[16..20],
        &identity[20..32]
    ))
    .map_err(Into::into)
}
