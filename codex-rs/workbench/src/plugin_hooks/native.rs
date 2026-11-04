//! Explicit native event delegation; execution remains in the existing host adapters.
use super::*;
use codex_hooks::HookMcpExecutor;

pub fn is_native(event: &str) -> bool {
    codex_hooks::HOOK_EVENT_NAMES.contains(&event)
        && !matches!(
            event,
            "PreToolUse" | "PostToolUse" | "UserPromptSubmit" | "Stop" | "PermissionRequest"
        )
}
fn event_timeout(event: &str, definition: &Value) -> u64 {
    let terminal = matches!(event, "SessionEnd" | "Interrupt");
    definition["timeout"]
        .as_u64()
        .unwrap_or(if terminal { 1 } else { 30 })
        .min(if terminal { 3 } else { 30 })
}
pub fn snapshot(ctx: &RunContext) -> Vec<Value> {
    if models::is_scope(ctx) {
        return vec![];
    }
    ctx.capabilities["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| {
            h["trusted"] == true
                && h["enabled"] == true
                && h["hooks"]
                    .as_object()
                    .is_some_and(|o| o.keys().any(|k| is_native(k)))
        })
        .cloned()
        .collect()
}
pub fn sources(
    entries: &[Value],
    root: &std::path::Path,
) -> Result<Vec<codex_plugin::PluginHookSource>> {
    let mut sources = vec![];
    for entry in entries {
        validate(&entry["hooks"])?;
        let plugin = entry["plugin_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Hook plugin identity missing"))?;
        let mut adapted = json!({});
        for (event, groups) in entry["hooks"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(e, _)| is_native(e))
        {
            let mut groups = groups.clone();
            for (g, group) in groups.as_array_mut().into_iter().flatten().enumerate() {
                for (h, handler) in group["hooks"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let timeout = event_timeout(event, handler);
                    let input = if handler["type"] == "mcp_tool" {
                        handler["input"].as_object().cloned().unwrap_or_default()
                    } else {
                        Default::default()
                    };
                    *handler = json!({"type":"mcp_tool","server":plugin,"tool":format!("{event}:{g}:{h}"),"input":input,"timeout":timeout});
                }
            }
            adapted[event] = groups;
        }
        if adapted.as_object().is_none_or(serde_json::Map::is_empty) {
            continue;
        }
        sources.push(codex_plugin::PluginHookSource {
            plugin_id: codex_plugin::PluginId::parse(&format!("{plugin}@workbench"))
                .map_err(anyhow::Error::msg)?,
            plugin_root: codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(root)?,
            plugin_data_root: codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(
                root.join(".native-hook-data"),
            )?,
            source_path: codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(
                root.join(".native-hooks.json"),
            )?,
            source_relative_path: ".native-hooks.json".into(),
            hooks: serde_json::from_value(adapted)?,
        });
    }
    Ok(sources)
}

pub async fn execute(owner: &Arc<RunContext>, body: &Value) -> Result<Value> {
    ensure!(!models::is_scope(owner), "检查agent不能触发原生hooks");
    let thread = body["thread_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("原生Hook缺少会话身份"))?;
    let event = body["event"]["hook_event_name"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("原生Hook缺少事件"))?;
    ensure!(is_native(event), "事件不属于原生转接器");
    let identity = owner
        .app
        .store
        .entity("kernel_hook_thread", &format!("{}:{thread}", owner.rid))?;
    let family = identity
        .as_ref()
        .and_then(|i| i["session_id"].as_str())
        .unwrap_or(thread);
    ensure!(
        body["event"]["session_id"] == family,
        "原生Hook会话族身份不符"
    );
    let plugin = body["plugin_id"].as_str().unwrap_or("");
    let entry = owner.capabilities["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| h["plugin_id"] == plugin && h["trusted"] == true && h["enabled"] == true)
        .ok_or_else(|| anyhow::anyhow!("Hook不在审核快照中"))?;
    let parts = body["handler"]
        .as_str()
        .unwrap_or("")
        .split(':')
        .collect::<Vec<_>>();
    ensure!(parts.len() == 3 && parts[0] == event, "Hook处理器身份不符");
    let group = parts[1].parse::<usize>()?;
    let index = parts[2].parse::<usize>()?;
    let definition = entry["hooks"][event][group]["hooks"][index].clone();
    ensure!(definition.is_object(), "Hook处理器不存在");
    let mut ctx = owner.for_kernel_scope(owner.agent_id.clone(), owner.cancel.clone());
    if !matches!(event, "SessionStart" | "SubagentStart" | "SubagentStop") {
        Arc::get_mut(&mut ctx)
            .ok_or_else(|| anyhow::anyhow!("invalid native hook scope"))?
            .capabilities["hook_native_no_context"] = json!(true);
    }
    let invocation = body["invocation"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("原生Hook缺少调用身份"))?;
    let key = format!(
        "hook-native-{}",
        crate::types::sha(
            json!([
                ctx.rid,
                thread,
                plugin,
                entry["digest"],
                body["handler"],
                invocation,
                body["instance"],
                body["event"],
                body["input"]
            ])
            .to_string()
            .as_bytes()
        )
    );
    if let Some(prior) = ctx.app.store.entity("plugin_hook_phase", &key)? {
        ensure!(
            prior["status"] == "completed",
            "原生Hook已有未确认回执，禁止重放"
        );
        return Ok(prior["result"].clone());
    }
    let mut phase = lifecycle::Phase::claim(&ctx, event, 0, key.clone(), body.clone())?;
    let outcome = async {
        ensure!(!ctx.cancel.is_cancelled(), "原生Hook所属运行已取消");
        let proof = Proof {
            project: ctx.request.workspace_id.clone(),
            plugin: plugin.into(),
            digest: entry["digest"].as_str().unwrap_or("").into(),
        };
        proof.verify(&ctx.app)?;
        let mut executor = Executor {
            ctx: ctx.clone(),
            proof,
            parent: key.clone(),
            command_server: "native-host-adapter".into(),
            commands: HashMap::new(),
            models: HashMap::new(),
            mcps: HashMap::new(),
        };
        let tool = format!("native-{event}-{group}-{index}");
        let input = if definition["type"] == "mcp_tool" {
            executor.mcps.insert(
                tool.clone(),
                Mcp {
                    server: definition["server"].as_str().unwrap_or("").into(),
                    tool: definition["tool"].as_str().unwrap_or("").into(),
                    event: event.into(),
                },
            );
            body["input"].as_object().cloned().unwrap_or_default()
        } else if definition["type"] == "command" {
            executor.commands.insert(
                tool.clone(),
                Command {
                    text: definition["command"].as_str().unwrap_or("").into(),
                    asynchronous: definition["async"] == true,
                },
            );
            json!({"payload":body["event"]})
                .as_object()
                .cloned()
                .unwrap_or_default()
        } else {
            executor.models.insert(tool.clone(), definition.clone());
            json!({"payload":body["event"]})
                .as_object()
                .cloned()
                .unwrap_or_default()
        };
        let call = codex_hooks::HookMcpCall {
            server: executor.command_server.clone(),
            tool,
            environment_id: None,
            metadata: None,
            input,
            timeout: Duration::from_secs(event_timeout(event, &definition)),
        };
        let output = if definition["type"] == "mcp_tool" && definition["async"] == true {
            asynchronous::schedule(executor, call).await?
        } else if definition["type"] == "mcp_tool" {
            executor.mcp(call, None).await?
        } else {
            executor.execute(call).await?
        };
        if definition["type"] == "command" && definition["async"] != true && event != "SubagentStop"
        {
            ensure!(
                ctx.app
                    .store
                    .calls(&ctx.rid)?
                    .iter()
                    .filter(|c| c["parent_call_id"] == key && c["name"] == "plugin_hook_command")
                    .all(|c| c["result"]["result"]["exit_code"] == 0),
                "Native command hook exited unsuccessfully"
            );
        }
        Ok(json!({"text":output.text,"source_tool_namespace":output.source_tool_namespace}))
    }
    .await;
    phase.finish(&outcome)?;
    let control_denied = definition["async"] != true
        && outcome
            .as_ref()
            .ok()
            .and_then(|v| v["text"].as_str())
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .is_some_and(|v| match event {
                "SessionStart" | "PreCompact" | "PostCompact" => v["continue"] == false,
                "SubagentStop" => v["continue"] == false || v["decision"] == "block",
                _ => false,
            });
    let negative = ctx
        .app
        .store
        .entities("plugin_hook_model")?
        .iter()
        .any(|m| m["parent_call_id"] == key && m["decision"]["ok"] == false);
    let check = format!(
        "plugin_hook_native:{plugin}:{}:{}:{}",
        entry["digest"],
        ctx.agent_id.as_deref().unwrap_or("main"),
        body["handler"]
    );
    let mut progress = ctx.progress.lock().await;
    if outcome.is_err() || negative || control_denied {
        progress.failures.insert(check);
    } else {
        progress.failures.remove(&check);
    }
    outcome
}

pub async fn permission(ctx: &Arc<RunContext>, tool: &str, args: &Value, call: &str) -> Result<()> {
    if in_hook() || models::is_scope(ctx) {
        return Ok(());
    }
    for entry in ctx.capabilities["hooks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            e["trusted"] == true
                && e["enabled"] == true
                && e["hooks"]["PermissionRequest"].is_array()
        })
    {
        let phase_id = format!(
            "hook-permission-{}",
            crate::types::sha(
                json!([
                    ctx.rid,
                    ctx.agent_id,
                    call,
                    tool,
                    args,
                    entry["plugin_id"],
                    entry["digest"]
                ])
                .to_string()
                .as_bytes()
            )
        );
        if let Some(prior) = ctx.app.store.entity("plugin_hook_phase", &phase_id)? {
            ensure!(
                prior["status"] == "completed",
                "权限Hook已有未确认回执，禁止重放"
            );
            ensure!(prior["result"]["allowed"] == true, "权限Hook已拒绝该调用");
            continue;
        }
        let mut phase = lifecycle::Phase::claim(
            ctx,
            "PermissionRequest",
            0,
            phase_id.clone(),
            json!({"tool_name":tool,"tool_input":args,"call_id":call}),
        )?;
        let outcome = async {
            let hooks = engine(ctx, entry, &phase_id).await?;
            let result = hooks
                .run_permission_request(codex_hooks::PermissionRequestRequest {
                    session_id: session_id(ctx)?,
                    turn_id: ctx.rid.clone(),
                    subagent: None,
                    cwd: ctx.root.clone(),
                    transcript_path: None,
                    model: ctx.model.model.clone(),
                    permission_mode: format!("{:?}", ctx.request.permission_mode),
                    tool_name: tool.into(),
                    matcher_aliases: vec![format!("wb_{tool}")],
                    run_id_suffix: call.into(),
                    tool_input: args.clone(),
                })
                .await;
            hooks.shutdown().await;
            lifecycle::events(ctx, entry, &result.hook_events)?;
            ensure!(!ctx.cancel.is_cancelled(), "权限Hook已取消");
            Ok(match result.decision {
                Some(codex_hooks::PermissionRequestDecision::Deny { message }) => {
                    json!({"allowed":false,"reason":message})
                }
                _ => json!({"allowed":true}),
            })
        }
        .await;
        phase.finish(&outcome)?;
        let decision = outcome?;
        ensure!(
            decision["allowed"] == true,
            "权限Hook拒绝：{}",
            decision["reason"]
        );
        // Allow means the hook does not veto; the existing human approval still follows.
    }
    Ok(())
}
