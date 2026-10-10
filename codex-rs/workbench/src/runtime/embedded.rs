//! The only module that knows official kernel startup and event API details.
use super::RunContext;
use anyhow::{Result, ensure};
use codex_core::config::{ConfigBuilder, ConfigOverrides};
use codex_core_api::{
    AuthManager, EnvironmentManager, EventMsg, ExecServerRuntimeOptions, InitialHistory, Op,
    SessionSource, StartThreadOptions, ThreadManager, UserInput,
};
use codex_extension_api::{ExtensionRegistryBuilder, ToolPolicy};
use codex_protocol::ToolName;
use codex_protocol::dynamic_tools::{
    DynamicToolCallOutputContentItem, DynamicToolFunctionSpec, DynamicToolResponse, DynamicToolSpec,
};
use serde_json::json;
use std::sync::Arc;

pub async fn run(ctx: Arc<RunContext>, feedback: Option<String>) -> Result<String> {
    let model = ctx.model.clone();
    let address = ctx.app.runtime.address.lock().await.clone();
    let mut overrides = vec![
        (
            "model_provider".into(),
            toml::Value::String("workbench".into()),
        ),
        (
            "model_providers.workbench.name".into(),
            toml::Value::String("Workbench own provider".into()),
        ),
        (
            "model_providers.workbench.base_url".into(),
            toml::Value::String(format!("http://{address}/gateway/{}/", ctx.rid)),
        ),
        (
            "model_providers.workbench.requires_openai_auth".into(),
            toml::Value::Boolean(false),
        ),
        (
            "model_providers.workbench.wire_api".into(),
            toml::Value::String("responses".into()),
        ),
        (
            "model_providers.workbench.supports_websockets".into(),
            toml::Value::Boolean(false),
        ),
        (
            "model_providers.workbench.capabilities.remote_compaction".into(),
            toml::Value::String("unsupported".into()),
        ),
        ("web_search".into(), toml::Value::String("disabled".into())),
        ("analytics.enabled".into(), toml::Value::Boolean(false)),
        (
            "model_context_window".into(),
            toml::Value::Integer(model.context_tokens as i64),
        ),
    ];
    // The product never loads account credentials or provider config from the user's Codex home.
    let home = ctx.app.data.join("kernel-home");
    std::fs::create_dir_all(&home)?;
    let home = codex_core_api::AbsolutePathBuf::from_absolute_path(home)?;
    let mut config = ConfigBuilder::default()
        .codex_home(home.to_path_buf())
        .cli_overrides(std::mem::take(&mut overrides))
        .harness_overrides(ConfigOverrides {
            model: Some(model.model.clone()),
            model_provider: Some("workbench".into()),
            cwd: Some(ctx.root.clone()),
            approval_policy: Some(codex_core_api::AskForApproval::Never),
            permission_profile: Some(crate::tools::kernel_permissions(&ctx)?),
            developer_instructions: Some(crate::tools::instructions(&ctx).await?),
            ..Default::default()
        })
        .build()
        .await?;
    // Use an explicit truthful tool profile even when an alias matches a bundled model.
    let mut info = serde_json::to_value(codex_models_manager::model_info::model_info_from_slug(
        &model.model,
    ))?;
    info["context_window"] = json!(model.context_tokens);
    info["max_context_window"] = json!(model.context_tokens);
    info["tool_mode"] = json!("direct");
    info["use_responses_lite"] = json!(false);
    info["input_modalities"] = json!(["text"]);
    info["supports_search_tool"] = json!(false);
    info["supports_reasoning_summary_parameter"] = json!(false);
    info["used_fallback_model_metadata"] = json!(false);
    info["upgrade"] = serde_json::Value::Null;
    config.model_catalog = Some(serde_json::from_value(json!({"models":[info]}))?);
    ensure!(
        !config.model_provider.requires_openai_auth,
        "工作台提供商不得要求 OpenAI 账户"
    );
    let auth = AuthManager::shared_from_config(&config, false).await?;
    let paths =
        ExecServerRuntimeOptions::from_optional_paths(Some(std::env::current_exe()?), None)?;
    let environments = Arc::new(
        EnvironmentManager::from_codex_home(&home, Some(paths), config.http_client_factory())
            .await?,
    );
    let state_db = codex_core::init_state_db(&config).await;
    let manager = ThreadManager::new(
        &config,
        auth.clone(),
        codex_core::build_models_manager(&config, auth),
        codex_core::CodexAppsToolsCache::default(),
        SessionSource::Exec,
        environments,
        Arc::new(ExtensionRegistryBuilder::<codex_core_api::Config>::new().build()),
        Arc::new(codex_home::CodexHomeUserInstructionsProvider::new(home)),
        None,
        codex_core::passthrough_image_store(),
        codex_core::thread_store_from_config(&config, state_db.clone()),
        codex_core::local_agent_graph_store_from_state_db(state_db.as_ref()),
        "workbench-local".into(),
        None,
        None,
    );
    let schemas = crate::tools::schemas(&ctx).await?;
    let mut options = StartThreadOptions::new(config);
    options.dynamic_tools = schemas
        .iter()
        .map(|s| {
            DynamicToolSpec::Function(DynamicToolFunctionSpec {
                name: format!("wb_{}", s["name"].as_str().unwrap_or("")),
                description: s["description"].as_str().unwrap_or("").into(),
                input_schema: s["parameters"].clone(),
                defer_loading: false,
            })
        })
        .collect();
    let policy = ToolPolicy {
        allowed_tools: Some(
            schemas
                .iter()
                .map(|s| ToolName::plain(format!("wb_{}", s["name"].as_str().unwrap_or(""))))
                .collect(),
        ),
        ..Default::default()
    };
    options.thread_extension_init.insert(policy);
    if let Some(mapping) = ctx
        .app
        .store
        .entity("kernel_thread", &ctx.request.thread_id)?
    {
        if let Some(path) = mapping["rollout"].as_str() {
            let history =
                codex_core::RolloutRecorder::get_rollout_history(std::path::Path::new(path))
                    .await?;
            options.initial_history = history;
        }
    } else {
        options.initial_history = InitialHistory::New;
    }
    let created = manager.start_thread(options).await?;
    let thread = created.thread;
    if let Some(path) = thread.rollout_path() {
        ctx.app.store.put(
            "kernel_thread",
            &ctx.request.thread_id,
            json!({"id":created.thread_id.to_string(),"rollout":path,"workspace":ctx.root}),
        )?;
    }
    let mut message = feedback.unwrap_or_else(|| ctx.request.prompt.clone());
    if !ctx.progress.lock().await.unknown.is_empty() {
        message.push_str(&format!(
            "\n待核对调用：{:?}",
            ctx.progress.lock().await.unknown
        ));
    }
    let mut final_text = String::new();
    let mut goal_continuations = 0;
    let mut pending = tokio::task::JoinSet::new();
    thread
        .start_or_steer_turn(codex_core::TurnInputRequest::user_input(vec![
            UserInput::Text {
                text: message,
                text_elements: Vec::new(),
            },
        ]))
        .await?;
    let outcome=async {
  loop {
   let event=tokio::select!{
    result=pending.join_next(),if !pending.is_empty()=>{
     let (id,output):(String,serde_json::Value)=result.ok_or_else(||anyhow::anyhow!("并发工具已结束"))??;
     let projected=crate::tools::model_projection(&ctx.rid,&id,&output);
     thread.submit(Op::DynamicToolResponse{id,response:DynamicToolResponse{success:output["ok"]!=false,content_items:vec![DynamicToolCallOutputContentItem::InputText{text:projected.to_string()}]}}).await?;continue;
    },
    e=thread.next_event()=>e?,_=ctx.cancel.cancelled()=>{thread.submit(Op::Interrupt).await?;anyhow::bail!("任务已取消")},_=tokio::time::sleep(std::time::Duration::from_secs(ctx.request.budget_seconds.saturating_sub(ctx.started.elapsed().as_secs()).max(1)))=>{thread.submit(Op::Interrupt).await?;anyhow::bail!("运行时间预算已用完")}};
   match event.msg{
    EventMsg::DynamicToolCallRequest(call)=>{
     if crate::tools::concurrent_in(&ctx,call.tool.strip_prefix("wb_").unwrap_or(&call.tool)) && pending.len()<8 {
      let ctx=ctx.clone();pending.spawn(async move {let result=crate::tools::dispatch(ctx,&call.tool,call.arguments,&call.call_id,None).await;let output=match result{Ok(v)=>v,Err(e)=>json!({"ok":false,"error":e.to_string()})};(call.call_id,output)});continue;
     }
     while let Some(result)=pending.join_next().await {
      let (id,output)=result?;let projected=crate::tools::model_projection(&ctx.rid,&id,&output);
      thread.submit(Op::DynamicToolResponse{id,response:DynamicToolResponse{success:output["ok"]!=false,content_items:vec![DynamicToolCallOutputContentItem::InputText{text:projected.to_string()}]}}).await?;
     }
     let result=crate::tools::dispatch(ctx.clone(),&call.tool,call.arguments,&call.call_id,None).await;
     let output=match result{Ok(v)=>v,Err(e)=>json!({"ok":false,"error":e.to_string()})};
     let projected=crate::tools::model_projection(&ctx.rid,&call.call_id,&output);
     thread.submit(Op::DynamicToolResponse{id:call.call_id,response:DynamicToolResponse{success:output["ok"]!=false,content_items:vec![DynamicToolCallOutputContentItem::InputText{text:projected.to_string()}]}}).await?;
    },
    EventMsg::AgentMessage(message)=>{if message.phase==Some(codex_protocol::models::MessagePhase::FinalAnswer) || message.phase.is_none() {final_text=message.message;ctx.emit(json!({"kind":"model_token","text":final_text}))?;}else{ctx.emit(json!({"kind":"status","label":message.message}))?;}},
    EventMsg::TurnComplete(_)=>{
     let children=crate::api::collect_children(ctx.clone()).await?;
     if !children.is_empty(){thread.start_or_steer_turn(codex_core::TurnInputRequest::user_input(vec![UserInput::Text{text:format!("异步只读子任务结果已收集，请结合证据完成主任务：{}",serde_json::to_string(&children)?),text_elements:Vec::new()}])).await?;continue;}
     let goal=ctx.app.store.entity("goal",&ctx.request.thread_id)?;
     if goal.as_ref().is_some_and(|v|v["status"]=="active")&&goal_continuations<64 {goal_continuations+=1;thread.start_or_steer_turn(codex_core::TurnInputRequest::user_input(vec![UserInput::Text{text:"明确目标仍为 active，请继续工作。已完成时更新目标，失败检查与未知副作用不能忽略。".into(),text_elements:Vec::new()}])).await?;continue;}
     break;
    },
    EventMsg::Error(error)=>anyhow::bail!("{}",error.message),
    other=>{
     let value=serde_json::to_value(other)?;let kind=value["type"].as_str().unwrap_or("");
     if matches!(kind,"agent_message_delta"|"agent_message_content_delta"){if let Some(text)=value["delta"].as_str(){ctx.emit(json!({"kind":"model_delta","text":text}))?;}}
     else if kind=="task_started"{ctx.emit(json!({"kind":"status","label":"Codex 开始执行"}))?;}
     else if kind=="context_compacted"{ctx.emit(json!({"kind":"status","label":"Codex 已压缩上下文"}))?;}
    }
   }
  }Ok::<_,anyhow::Error>(final_text)
 }.await;
    pending.abort_all();
    manager
        .shutdown_all_threads_bounded(std::time::Duration::from_secs(5))
        .await;
    outcome
}
