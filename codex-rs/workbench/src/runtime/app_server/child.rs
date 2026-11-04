//! Host extension installation for the real official stdio app-server child.
use super::{Startup, client::frame};
use anyhow::{Result, ensure};
use codex_core::config::{ConfigBuilder, ConfigOverrides};
use codex_extension_api::{
    ContentItemKind, ContextContributor, ExtensionFuture, ExtensionRegistryBuilder, PromptFragment,
    ThreadLifecycleContributor, ThreadStartInput, ToolCallOutcome, ToolFinishInput,
    ToolLifecycleContributor, ToolLifecycleFuture, ToolPolicy, ToolStartInput,
};
use codex_protocol::ToolName;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone)]
pub(super) struct Callback {
    client: reqwest::Client,
    url: String,
    token: String,
}
impl Callback {
    pub(super) async fn request(&self, action: &str, body: Value) -> anyhow::Result<Value> {
        self.request_for(action, body, std::time::Duration::from_secs(10))
            .await
    }
    async fn request_for(
        &self,
        action: &str,
        mut body: Value,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Value> {
        body["action"] = json!(action);
        let response = self
            .client
            .post(&self.url)
            .bearer_auth(&self.token)
            .json(&body)
            .timeout(timeout)
            .send()
            .await?;
        ensure!(response.status().is_success(), "宿主回调被拒绝");
        let value: Value = response.json().await?;
        ensure!(value["accepted"] == true, "宿主拒绝资源访问");
        Ok(value["result"].clone())
    }
    async fn call(&self, action: &str, mut body: Value) {
        body["action"] = json!(action);
        let result = async {
            let response = self
                .client
                .post(&self.url)
                .bearer_auth(&self.token)
                .json(&body)
                .send()
                .await?;
            ensure!(response.status().is_success(), "宿主回调被拒绝");
            Ok::<_, anyhow::Error>(())
        }
        .await;
        if result.is_err() {
            // This process has no independent product authority if its host is gone.
            eprintln!("Workbench app-server host callback unavailable");
            std::process::exit(70);
        }
    }
}

struct Identity(Option<String>);
struct Host {
    callback: Callback,
    main: String,
    agent: String,
}
impl ThreadLifecycleContributor<codex_core_api::Config> for Host {
    fn on_thread_start<'a>(
        &'a self,
        input: ThreadStartInput<'a, codex_core_api::Config>,
    ) -> ExtensionFuture<'a, ()> {
        Box::pin(async move {
            let child = matches!(
                input.session_source,
                codex_protocol::protocol::SessionSource::SubAgent(
                    codex_protocol::protocol::SubAgentSource::ThreadSpawn { .. }
                )
            );
            let id = input.thread_store.level_id();
            input
                .thread_store
                .insert(Identity(child.then(|| id.to_owned())));
            self.callback.call("thread_start",json!({"thread_id":id,"agent_id":child.then_some(id),"source":input.session_source,"session_id":input.session_store.level_id(),"native_hooks":input.thread_store.get::<codex_hooks::HostedHooks>().is_some()})).await;
        })
    }
}
impl ContextContributor for Host {
    fn contribute_turn_context<'a>(
        &'a self,
        input: codex_extension_api::TurnContextContributionInput<'a>,
    ) -> ExtensionFuture<'a, Vec<PromptFragment>> {
        Box::pin(async move {
            vec![PromptFragment::developer_policy(
                if input
                    .thread_store
                    .get::<Identity>()
                    .is_some_and(|id| id.0.is_some())
                {
                    self.agent.clone()
                } else {
                    self.main.clone()
                },
                ContentItemKind("workbench.current_capabilities".into()),
            )]
        })
    }
}
impl codex_extension_api::TurnLifecycleContributor for Host {
    fn on_turn_start<'a>(
        &'a self,
        input: codex_extension_api::TurnStartInput<'a>,
    ) -> ExtensionFuture<'a, ()> {
        Box::pin(async move {
            self.callback.call("skill_turn",json!({"thread_id":input.thread_store.level_id(),"turn_id":input.turn_id,"agent_id":input.thread_store.get::<Identity>().and_then(|id|id.0.clone())})).await;
        })
    }
}
impl ToolLifecycleContributor for Host {
    fn on_tool_start<'a>(&'a self, input: ToolStartInput<'a>) -> ToolLifecycleFuture<'a> {
        Box::pin(async move {
            if !observed(input.tool_name) {
                return;
            }
            self.callback.call("tool_start",json!({"thread_id":input.thread_store.level_id(),"agent_id":input.thread_store.get::<Identity>().and_then(|id|id.0.clone()),"call_id":input.call_id,"tool":name(input.tool_name),"arguments":serde_json::from_str::<Value>(&input.payload.log_payload()).unwrap_or(Value::Null)})).await;
        })
    }
    fn on_tool_finish<'a>(&'a self, input: ToolFinishInput<'a>) -> ToolLifecycleFuture<'a> {
        Box::pin(async move {
            if input.tool_name.name.starts_with("wb_") {
                if input.outcome == ToolCallOutcome::Aborted {
                    self.callback.call("dynamic_abort",json!({"thread_id":input.thread_store.level_id(),"turn_id":input.turn_id})).await;
                }
                return;
            }
            if !observed(input.tool_name) {
                return;
            }
            let (success, outcome) = match input.outcome {
                ToolCallOutcome::Completed { success } => (success, "completed"),
                ToolCallOutcome::Blocked => (false, "blocked"),
                ToolCallOutcome::Failed { .. } => (false, "failed"),
                ToolCallOutcome::Aborted => (false, "aborted"),
            };
            self.callback.call("tool_finish",json!({"thread_id":input.thread_store.level_id(),"agent_id":input.thread_store.get::<Identity>().and_then(|id|id.0.clone()),"call_id":input.call_id,"tool":name(input.tool_name),"success":success,"outcome":outcome})).await;
        })
    }
}
fn observed(tool: &codex_protocol::ToolName) -> bool {
    tool.namespace.as_deref() == Some("memories")
        || matches!(
            tool.name.as_str(),
            "update_plan"
                | "request_user_input"
                | "spawn_agent"
                | "send_message"
                | "followup_task"
                | "list_agents"
                | "wait_agent"
                | "interrupt_agent"
        )
}
fn name(tool: &codex_protocol::ToolName) -> String {
    if tool.namespace.as_deref() == Some("memories") {
        format!("memories.{}", tool.name)
    } else {
        tool.name.clone()
    }
}

pub(crate) async fn run() -> Result<()> {
    let mut stdin = tokio::io::BufReader::new(tokio::io::stdin());
    let startup: Startup = serde_json::from_value(
        frame(&mut stdin)
            .await?
            .ok_or_else(|| anyhow::anyhow!("app-server 缺少宿主初始化"))?,
    )?;
    drop(stdin); // The host waits for ready before writing any protocol request.
    let mut boot = match startup {
        Startup::Conversation(boot) => *boot,
        Startup::Inspect(boot) => return super::sessions::run_child(boot, false).await,
        Startup::Prepare(boot) => return super::sessions::run_child(boot, true).await,
        Startup::Credentials(boot) => return super::connector_auth::credentials_child(boot).await,
    };
    for feature in [
        "plugins",
        "plugin_hooks",
        "remote_plugin",
        "recommended_plugins",
    ] {
        boot.overrides
            .push((format!("features.{feature}"), toml::Value::Boolean(false)));
    }
    ensure!(
        boot.callback.starts_with("http://127.0.0.1:") && boot.token.len() == 64,
        "无效宿主绑定"
    );
    let mut config = ConfigBuilder::default()
        .loader_overrides(super::config::loader_overrides())
        .codex_home(boot.home.clone())
        .cli_overrides(boot.overrides.clone())
        .harness_overrides(ConfigOverrides {
            cwd: Some(boot.root.clone()),
            permission_profile: Some(boot.permission.clone()),
            approval_policy: Some(codex_core_api::AskForApproval::Never),
            ..Default::default()
        })
        .build()
        .await?;
    config.multi_agent_v2.tool_namespace = Some("collaboration".into());
    config.multi_agent_v2.expose_spawn_agent_model_overrides = boot.agent_model_selection;
    let expected = boot.memory.clone();
    let expected_version = match expected.version {
        crate::local_memory::MemoryVersion::V1 => codex_protocol::MemoryVersion::V1,
        crate::local_memory::MemoryVersion::V2 => codex_protocol::MemoryVersion::V2,
    };
    ensure!(
        config.codex_home.as_path() == boot.home && config.sqlite.home() == boot.home,
        "内核数据目录与 NEXUS 隔离配置不一致"
    );
    ensure!(
        config.features.enabled(codex_core_api::Feature::MemoryTool) == expected.enabled
            && config.memories.version == expected_version
            && config.memories.use_memories == expected.use_memories
            && config.memories.generate_memories == expected.generate_memories
            && config.memories.dedicated_tools == expected.dedicated_tools
            && !config.memories.dual_write,
        "内核有效记忆配置与 NEXUS 配置不一致"
    );
    ensure!(
        !config.model_provider.requires_openai_auth,
        "工作台提供商不得要求 OpenAI 账户"
    );
    let callback = Callback {
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()?,
        url: boot.callback,
        token: boot.token,
    };
    callback.call("configured",json!({"effective":expected,"home":config.codex_home,"sqlite_home":config.sqlite.home()})).await;
    let mut extensions = ExtensionRegistryBuilder::<codex_core_api::Config>::new();
    super::native_skills::install(&mut extensions, callback.clone());
    install_memory_reader(&mut extensions, callback.clone());
    let hosted_hooks = crate::plugin_hooks::native::sources(&boot.native_hooks, &boot.root)?;
    let hosted_hooks = (!hosted_hooks.is_empty()).then(|| codex_hooks::HostedHooks {
        config: codex_hooks::HooksConfig {
            feature_enabled: true,
            bypass_hook_trust: true,
            plugin_hook_sources: hosted_hooks,
            ..Default::default()
        },
        executor: Arc::new(NativeHooks {
            callback: callback.clone(),
            sequence: Default::default(),
            instance: uuid::Uuid::new_v4().to_string(),
        }),
    });
    let drain_callback = hosted_hooks.as_ref().map(|_| callback.clone());
    let host = Arc::new(Host {
        callback,
        main: boot.main,
        agent: boot.agent,
    });
    extensions.thread_lifecycle_contributor(host.clone());
    extensions.prompt_contributor(host.clone());
    extensions.turn_lifecycle_contributor(host.clone());
    extensions.tool_lifecycle_contributor(host);
    let permissions = config.permissions.clone();
    let agent_model_selection = boot.agent_model_selection;
    let catalog = config.model_catalog.clone();
    let policy = ToolPolicy {
        allowed_tools: Some(boot.allowed),
        expose_additional_permissions: false,
        ..Default::default()
    };
    let tools = boot.tools;
    codex_app_server::host_runtime::install(codex_app_server::host_runtime::HostRuntime {
        extensions: Arc::new(extensions.build()),
        initialize_thread: Arc::new(move |options| {
            let spawned = matches!(
                options.session_source.as_ref(),
                Some(codex_protocol::protocol::SessionSource::SubAgent(
                    codex_protocol::protocol::SubAgentSource::ThreadSpawn { .. }
                ))
            );
            if spawned && let Some(hooks) = &hosted_hooks {
                options.thread_extension_init.insert(hooks.clone());
            }
            if options
                .thread_extension_init
                .get::<codex_extension_api::SessionIsolation>()
                .is_some_and(|isolation| {
                    *isolation == codex_extension_api::SessionIsolation::Isolated
                })
                || options.session_source.as_ref().is_some_and(|source| {
                    source.is_non_root_agent()
                        && !matches!(
                            source,
                            codex_protocol::protocol::SessionSource::SubAgent(
                                codex_protocol::protocol::SubAgentSource::ThreadSpawn { .. }
                            )
                        )
                })
            {
                return Ok(());
            }
            if let Some(hooks) = &hosted_hooks {
                options.thread_extension_init.insert(hooks.clone());
            }
            let mut ceiling = options
                .thread_extension_init
                .get::<ToolPolicy>()
                .map(|p| p.as_ref().clone())
                .unwrap_or_default();
            ceiling.allowed_tools = Some(
                policy
                    .allowed_tools
                    .as_ref()
                    .into_iter()
                    .flatten()
                    .filter(|name| ceiling.allows(name))
                    .cloned()
                    .collect(),
            );
            ceiling.expose_additional_permissions = false;
            options.thread_extension_init.insert(ceiling);
            options.dynamic_tools = tools.clone();
            options
                .config
                .mcp_servers
                .set(std::collections::HashMap::new())
                .map_err(|error| {
                    codex_protocol::error::CodexErr::InvalidRequest(error.to_string())
                })?;
            if !options.config.mcp_servers.is_empty() {
                return Err(codex_protocol::error::CodexErr::InvalidRequest(
                    "宿主未授权原生 MCP 自动启动".into(),
                ));
            }
            options.config.permissions = permissions.clone();
            options.config.model_catalog = catalog.clone();
            options.config.multi_agent_v2.tool_namespace = Some("collaboration".into());
            options
                .config
                .multi_agent_v2
                .expose_spawn_agent_model_overrides = agent_model_selection;
            Ok(())
        }),
    })
    .map_err(anyhow::Error::msg)?;
    if let Some(callback) = drain_callback {
        tokio::spawn(async move {
            let result = async {
                loop {
                    let reply = callback.request("native_shutdown", json!({})).await?;
                    if reply["close"] == true {
                        break;
                    }
                }
                let result = codex_app_server::host_runtime::shutdown_owned_threads(
                    std::time::Duration::from_secs(10),
                )
                .await;
                callback
                    .request(
                        "native_shutdown_done",
                        json!({"error":result.err().map(|e|e.to_string())}),
                    )
                    .await?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(error) = result {
                eprintln!("host shutdown callback failed: {error}");
                std::process::exit(70);
            }
        });
    }
    serve(boot.overrides).await
}

pub(super) async fn serve(overrides: Vec<(String, toml::Value)>) -> Result<()> {
    println!(
        "{}",
        json!({"method":"workbench/ready","params":{"engine":"app-server","pid":std::process::id()}})
    );
    let exit = codex_app_server::run_main_with_transport_options(
        codex_arg0::Arg0DispatchPaths {
            codex_self_exe: Some(std::env::current_exe()?),
            codex_linux_sandbox_exe: None,
            main_execve_wrapper_exe: None,
        },
        codex_utils_cli::CliConfigOverrides {
            raw_overrides: overrides
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect(),
        },
        super::config::loader_overrides(),
        true,
        false,
        codex_app_server::AppServerTransport::Stdio,
        codex_protocol::protocol::SessionSource::Custom("nexus".into()),
        codex_websocket_auth::WebsocketAuthSettings::default(),
        codex_app_server::AppServerRuntimeOptions {
            plugin_startup_tasks: codex_app_server::PluginStartupTasks::Skip,
            remote_control_startup_mode:
                codex_app_server::RemoteControlStartupMode::DisabledEphemeral,
            ..Default::default()
        },
    )
    .await?;
    if exit == codex_app_server::AppServerExit::Forced {
        std::process::exit(0);
    }
    Ok(())
}

struct MemoryTools {
    official: Arc<codex_extension_api::ExtensionRegistry<codex_core_api::Config>>,
    callback: Callback,
}
impl codex_extension_api::ToolContributor for MemoryTools {
    fn tools(
        &self,
        session: &codex_extension_api::ExtensionData,
        thread: &codex_extension_api::ExtensionData,
    ) -> Vec<
        Arc<dyn for<'call> codex_extension_api::ToolExecutor<codex_extension_api::ToolCall<'call>>>,
    > {
        self.official
            .tool_contributors()
            .iter()
            .flat_map(|contributor| contributor.tools(session, thread))
            .filter(|tool| {
                let name = tool.tool_name();
                name.namespace.as_deref() == Some("memories")
                    && matches!(name.name.as_str(), "list" | "read" | "search")
            })
            .map(|inner| {
                Arc::new(MemoryReadTool {
                    inner,
                    callback: self.callback.clone(),
                })
                    as Arc<
                        dyn for<'call> codex_extension_api::ToolExecutor<
                                codex_extension_api::ToolCall<'call>,
                            >,
                    >
            })
            .collect()
    }
}
struct MemoryReadTool {
    inner:
        Arc<dyn for<'call> codex_extension_api::ToolExecutor<codex_extension_api::ToolCall<'call>>>,
    callback: Callback,
}
impl<'call> codex_extension_api::ToolExecutor<codex_extension_api::ToolCall<'call>>
    for MemoryReadTool
{
    fn tool_name(&self) -> ToolName {
        self.inner.tool_name()
    }
    fn spec(&self) -> codex_extension_api::ToolSpec {
        self.inner.spec()
    }
    fn supports_parallel_tool_calls(&self) -> bool {
        self.inner.supports_parallel_tool_calls()
    }
    fn handle<'a>(
        &'a self,
        call: codex_extension_api::ToolCall<'call>,
    ) -> codex_extension_api::ToolExecutorFuture<'a>
    where
        'call: 'a,
    {
        Box::pin(async move {
            let result = self.inner.handle(call).await;
            // Preserve all normal/error outputs. Only fatal handler I/O needs a
            // separate host signal: core's debug turn task can panic while draining it.
            if let Err(codex_extension_api::FunctionCallError::Fatal(error)) = &result {
                self.callback
                    .call(
                        "fatal",
                        json!({"error":format!("本地记忆读取失败：{error}")}),
                    )
                    .await;
            }
            result
        })
    }
}

fn install_memory_reader(
    registry: &mut ExtensionRegistryBuilder<codex_core_api::Config>,
    callback: Callback,
) {
    let mut official = ExtensionRegistryBuilder::<codex_core_api::Config>::new();
    codex_memories_extension::install(&mut official, None);
    let official = Arc::new(official.build());
    // Forward the official state/config/prompt contributors unchanged. The tool
    // adapter only restricts writes and propagates fatal errors; it never rewrites
    // memory content, retrieval behavior, schemas, or post-hook model output.
    for contributor in official.thread_lifecycle_contributors() {
        registry.thread_lifecycle_contributor(contributor.clone());
    }
    for contributor in official.config_contributors() {
        registry.config_contributor(contributor.clone());
    }
    for contributor in official.context_contributors() {
        registry.prompt_contributor(contributor.clone());
    }
    registry.tool_contributor(Arc::new(MemoryTools { official, callback }));
}

struct NativeHooks {
    callback: Callback,
    sequence: std::sync::atomic::AtomicU64,
    instance: String,
}
impl codex_hooks::HookMcpExecutor for NativeHooks {
    fn execute(
        &self,
        _call: codex_hooks::HookMcpCall,
    ) -> futures::future::BoxFuture<'_, Result<codex_hooks::HookMcpOutput>> {
        Box::pin(async { anyhow::bail!("Native hook event input is required") })
    }
    fn execute_event(
        &self,
        call: codex_hooks::HookMcpCall,
        event: Value,
    ) -> futures::future::BoxFuture<'_, Result<codex_hooks::HookMcpOutput>> {
        Box::pin(async move {
            let invocation = self
                .sequence
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let result = self.callback.request_for("native_hook", json!({"thread_id":call.metadata.as_ref().and_then(|m|m.get("host_thread_id")),"plugin_id":call.server,"handler":call.tool,"input":call.input,"event":event,"invocation":invocation,"instance":self.instance}), call.timeout + std::time::Duration::from_secs(3)).await?;
            ensure!(result["error"].is_null(), "{}", result["error"]);
            Ok(codex_hooks::HookMcpOutput {
                text: result["text"].as_str().unwrap_or("{}").into(),
                source_tool_namespace: result["source_tool_namespace"].as_str().map(str::to_owned),
            })
        })
    }
}
