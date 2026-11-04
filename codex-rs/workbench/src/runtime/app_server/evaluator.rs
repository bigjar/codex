//! Dedicated official app-server evaluation; never binds/resumes a product conversation.
use super::*;

pub(crate) async fn cleanup(ctx: &RunContext, terminate: bool) -> Result<()> {
    let control = ctx.control.lock().await.take();
    if let Some(control) = control {
        control.stop_scopes(true).await;
        if terminate {
            // This isolated session has no mutations or durable chat binding to flush.
            // Do not spend the ordinary graceful-exit allowance after cancellation.
            control.rpc.close().await;
            let child = control.child.lock().await.take();
            if let Some(mut child) = child {
                child.start_kill()?;
                child.wait().await?;
            }
        } else {
            control.close().await?;
        }
    }
    Ok(())
}
pub(crate) async fn run(ctx: Arc<RunContext>, prompt: String) -> Result<String> {
    let id = ctx.capabilities["hook_evaluation"]["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("检查会话身份缺失"))?
        .to_owned();
    let home = ctx.app.data.join("hook-model-home").join(&id);
    std::fs::create_dir_all(&home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700))?;
    }
    let memory = crate::local_memory::EffectiveMemory {
        enabled: false,
        use_memories: false,
        generate_memories: false,
        version: crate::local_memory::MemoryVersion::V1,
        dedicated_tools: false,
        disable_on_external_context: true,
        dual_write: false,
    };
    let address = ctx.app.runtime.address.lock().await.clone();
    let mut overrides = config::overrides(&ctx.model, &memory, &home, &address, &id);
    let catalog = home.join("models.json");
    crate::config::atomic_write(
        &catalog,
        &serde_json::to_vec(&json!({"models":[config::model_info(&ctx.model)?]}))?,
        true,
    )?;
    overrides.extend([
        ("model".into(), toml::Value::String(ctx.model.model.clone())),
        (
            "model_catalog_json".into(),
            toml::Value::String(catalog.to_string_lossy().into_owned()),
        ),
        ("features.multi_agent".into(), toml::Value::Boolean(false)),
        (
            "features.multi_agent_v2".into(),
            toml::Value::Boolean(false),
        ),
    ]);
    let schemas = crate::tools::schemas(&ctx).await?;
    let tools = schemas
        .iter()
        .map(|s| {
            codex_protocol::dynamic_tools::DynamicToolSpec::Function(
                codex_protocol::dynamic_tools::DynamicToolFunctionSpec {
                    name: format!("wb_{}", s["name"].as_str().unwrap_or("")),
                    description: s["description"].as_str().unwrap_or("").into(),
                    input_schema: s["parameters"].clone(),
                    defer_loading: false,
                },
            )
        })
        .collect::<Vec<_>>();
    let allowed = schemas
        .iter()
        .map(|s| {
            codex_protocol::ToolName::plain(format!("wb_{}", s["name"].as_str().unwrap_or("")))
        })
        .collect();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let boot = Bootstrap {
        agent_model_selection: false,
        home: home.clone(),
        root: ctx.root.clone(),
        overrides,
        permission: crate::tools::kernel_permissions(&ctx)?,
        memory,
        callback: format!("http://{address}/kernel-callback/{id}"),
        token: token.clone(),
        main: prompt.clone(),
        agent: prompt.clone(),
        allowed,
        tools: tools.clone(),
        native_hooks: vec![],
    };
    let (rpc, child, mut events) =
        client::Rpc::new(command(&ctx.app.app_server_executable, &home, &ctx.root)?.spawn()?)?;
    let pid = child.id();
    let (failures, mut errors) = tokio::sync::mpsc::unbounded_channel();
    let control = Arc::new(Control {
        rpc,
        child: Mutex::new(Some(child)),
        root: Mutex::new(String::new()),
        turn: Mutex::new(String::new()),
        token,
        native_hooks: false,
        shutdown_requested: tokio_util::sync::CancellationToken::new(),
        shutdown_finished: tokio_util::sync::CancellationToken::new(),
        shutdown_error: Mutex::new(None),
        scopes: Mutex::new(HashMap::new()),
        native: Mutex::new(HashMap::new()),
        failures,
    });
    *ctx.control.lock().await = Some(control.clone());
    ctx.emit(json!({"kind":"hook_agent_spawned","evaluation_id":id,"pid":pid}))?;
    let mut pending = tokio::task::JoinSet::new();
    let result = {
        let session = async {
            control
                .rpc
                .send(serde_json::to_value(Startup::Conversation(Box::new(boot)))?)
                .await?;
            let ready = tokio::time::timeout(Duration::from_secs(20), events.recv())
                .await?
                .ok_or_else(|| anyhow::anyhow!("检查内核未就绪"))?;
            ensure!(
                ready["method"] == "workbench/ready",
                "检查内核未就绪：{ready}"
            );
            protocol::initialize(&control.rpc, &home).await?;
            ctx.emit(json!({"kind":"hook_agent_started","evaluation_id":id,"pid":pid}))?;
            let response: ThreadStartResponse = control
                .rpc
                .call(ClientRequest::ThreadStart {
                    request_id: RequestId::Integer(0),
                    params: ThreadStartParams {
                        model: Some(ctx.model.model.clone()),
                        model_provider: Some("workbench".into()),
                        cwd: Some(ctx.root.to_string_lossy().into_owned()),
                        ephemeral: Some(true),
                        dynamic_tools: Some(tools),
                        history_mode: Some(ThreadHistoryMode::Legacy),
                        ..Default::default()
                    },
                })
                .await?;
            let thread = response.thread.id;
            *control.root.lock().await = thread.clone();
            let started: TurnStartResponse = control
                .rpc
                .call(ClientRequest::TurnStart {
                    request_id: RequestId::Integer(0),
                    params: TurnStartParams {
                        thread_id: thread.clone(),
                        input: vec![
                            codex_protocol::user_input::UserInput::Text {
                                text: prompt,
                                text_elements: vec![],
                            }
                            .into(),
                        ],
                        ..Default::default()
                    },
                })
                .await?;
            *control.turn.lock().await = started.turn.id;
            let mut text = String::new();
            loop {
                let event = tokio::select! {v=events.recv()=>v.ok_or_else(||anyhow::anyhow!("检查内核事件流中断"))?,Some(e)=errors.recv()=>anyhow::bail!(e),v=pending.join_next(),if !pending.is_empty()=>{v.ok_or_else(||anyhow::anyhow!("检查工具通道中断"))???;continue;},_=ctx.cancel.cancelled()=>anyhow::bail!("模型检查已取消")};
                if event.get("id").is_some() {
                    let ctx = ctx.clone();
                    let control = control.clone();
                    pending.spawn(async move { host::server_request(ctx, control, event).await });
                    continue;
                }
                let method = event["method"].as_str().unwrap_or("");
                let params = &event["params"];
                ctx.emit(json!({"kind":"hook_agent_event","evaluation_id":id,"method":method,"event":params}))?;
                match method {
                    "item/completed"
                        if params["item"]["type"] == "agentMessage"
                            && (params["item"]["phase"] == "final_answer"
                                || params["item"]["phase"].is_null()) =>
                    {
                        text = params["item"]["text"].as_str().unwrap_or("").into();
                    }
                    "turn/completed" => {
                        ensure!(
                            params["turn"]["status"] == "completed",
                            "检查内核未完成：{}",
                            params["turn"]
                        );
                        break;
                    }
                    "error" if params["willRetry"] != true => {
                        anyhow::bail!("检查内核失败：{}", params["error"])
                    }
                    "workbench/transportClosed" => anyhow::bail!("检查内核连接中断"),
                    _ => {}
                }
            }
            Ok::<String, anyhow::Error>(text)
        };
        tokio::pin!(session);
        tokio::select! {v=&mut session=>v,_=ctx.cancel.cancelled()=>Err(anyhow::anyhow!("模型检查已取消"))}
    };
    control.stop_scopes(true).await;
    while let Some(result) = pending.join_next().await {
        result??;
    }
    // ExecutionGuard owns non-cancellable process cleanup, including early errors.
    result
}
