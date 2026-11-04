//! Host-scheduled official background writer; conversations use the app-server facade.
use crate::{
    Workbench,
    local_memory::{MemorySettings, MemoryVersion},
    memory_worker::ModelJob,
};
use anyhow::{Result, ensure};
use codex_core::config::{Config, ConfigBuilder, ConfigOverrides};
use codex_core_api::{
    AbsolutePathBuf, AuthManager, EnvironmentManager, ExecServerRuntimeOptions, SessionSource,
    StartThreadOptions, ThreadManager,
};
use codex_extension_api::{ExtensionRegistryBuilder, ToolPolicy};
use codex_protocol::{
    models::PermissionProfile,
    permissions::{
        FileSystemAccessMode, FileSystemPath, FileSystemSandboxEntry, FileSystemSandboxPolicy,
        FileSystemSpecialPath, NetworkSandboxPolicy,
    },
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};

fn permissions(root: &Path) -> Result<PermissionProfile> {
    let mut entries = vec![FileSystemSandboxEntry::new(
        FileSystemPath::Special {
            value: FileSystemSpecialPath::Minimal,
        },
        FileSystemAccessMode::Read,
    )];
    for path in [
        "/System",
        "/usr",
        "/bin",
        "/sbin",
        "/Library",
        "/dev",
        "/private/var/db",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/ld.so.conf",
        "/etc/nsswitch.conf",
        "/etc/passwd",
        "/etc/group",
    ] {
        if Path::new(path).exists() {
            entries.push(FileSystemSandboxEntry::new(
                FileSystemPath::Path {
                    path: AbsolutePathBuf::from_absolute_path(path)?.into(),
                },
                FileSystemAccessMode::Read,
            ));
        }
    }
    entries.push(FileSystemSandboxEntry::new(
        FileSystemPath::Path {
            path: AbsolutePathBuf::from_absolute_path(root)?.into(),
        },
        FileSystemAccessMode::Write,
    ));
    Ok(PermissionProfile::from_runtime_permissions(
        &FileSystemSandboxPolicy::restricted(entries),
        NetworkSandboxPolicy::Restricted,
    ))
}

async fn database_config(app: &Workbench) -> Result<Config> {
    let settings = crate::local_memory::settings(app)?;
    let home = crate::local_memory::isolated_home(app, settings.version)?;
    let config = ConfigBuilder::default()
        .codex_home(home.clone())
        .cli_overrides(vec![
            (
                "sqlite_home".into(),
                toml::Value::String(home.to_string_lossy().into()),
            ),
            ("analytics.enabled".into(), toml::Value::Boolean(false)),
        ])
        .harness_overrides(ConfigOverrides {
            cwd: Some(home.clone()),
            ..Default::default()
        })
        .build()
        .await?;
    ensure!(
        config.codex_home.as_path() == home && config.sqlite.home() == home,
        "记忆数据库目录越界"
    );
    Ok(config)
}

pub async fn with_generation_state(
    app: &Workbench,
    thread: &str,
    mut view: Value,
) -> Result<Value> {
    let Some(mapping) = app.store.entity("kernel_thread", thread)? else {
        return Ok(view);
    };
    let config = database_config(app).await?;
    if !config.sqlite.state_db_path().is_file() {
        return Ok(view);
    }
    let connection = rusqlite::Connection::open_with_flags(
        config.sqlite.state_db_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    use rusqlite::OptionalExtension;
    let mode: Option<String> = connection
        .query_row(
            "SELECT memory_mode FROM threads WHERE id=?",
            [mapping["id"].as_str().unwrap_or("")],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(mode) = mode {
        view["chat"]["memory_mode"] = json!(mode);
        view["chat"]["generate_memories"] = json!(mode == "enabled");
    }
    Ok(view)
}

pub async fn set_generation(app: &Workbench, thread: &str, enabled: bool) -> Result<()> {
    let Some(mapping) = app.store.entity("kernel_thread", thread)? else {
        return Ok(());
    };
    let mode = if enabled {
        codex_protocol::protocol::ThreadMemoryMode::Enabled
    } else {
        codex_protocol::protocol::ThreadMemoryMode::Disabled
    };
    let active: Vec<_> = app.runtime.active.lock().await.values().cloned().collect();
    for ctx in active {
        if ctx.request.thread_id == thread {
            let control = ctx.control.lock().await.clone();
            if let Some(control) = control {
                return super::app_server::set_memory_mode(&control, mode).await;
            }
        }
    }
    let config = database_config(app).await?;
    let path = Path::new(
        mapping["rollout"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("聊天记录路径缺失"))?,
    );
    ensure!(
        path.canonicalize()?
            .starts_with(config.codex_home.as_path()),
        "聊天记录不属于 NEXUS 内核目录"
    );
    let db = codex_core::init_state_db(&config)
        .await
        .ok_or_else(|| anyhow::anyhow!("记忆状态数据库不可用"))?;
    codex_core::thread_store_from_config(&config, Some(db))
        .update_thread_metadata(codex_thread_store::UpdateThreadMetadataParams {
            thread_id: codex_protocol::ThreadId::from_string(mapping["id"].as_str().unwrap_or(""))?,
            patch: codex_thread_store::ThreadMetadataPatch {
                memory_mode: Some(mode),
                ..Default::default()
            },
            include_archived: false,
        })
        .await?;
    Ok(())
}

/// NEXUS tools are dynamic tools, so the core cannot infer their provenance.
/// Apply the same official pollution transition for actual remote context reads.
pub async fn external_context(ctx: &super::RunContext) -> Result<()> {
    external_context_impl(ctx, false).await
}
/// Explicit history use never grants automatic learning, even when generic external exclusion is off.
pub async fn history_context(ctx: &super::RunContext) -> Result<()> {
    external_context_impl(ctx, true).await
}
async fn external_context_impl(ctx: &super::RunContext, force: bool) -> Result<()> {
    // Background hook results stay in host evidence, never in the native turn.
    // In particular, a submit hook may finish before the chat has a native binding.
    if crate::plugin_hooks::asynchronous::is_scope(ctx)
        || ctx.capabilities["hook_native_no_context"] == true
        || (!force && ctx.capabilities["local_memory"]["disable_on_external_context"] != true)
    {
        return Ok(());
    }
    let Some(mapping) = ctx
        .app
        .store
        .entity("kernel_thread", &ctx.request.thread_id)?
    else {
        // UI-only App operations create no native conversation or memory rollout.
        if matches!(
            ctx.request.operation,
            Some(crate::types::RunOperation::McpApp { .. })
        ) {
            return Ok(());
        }
        anyhow::bail!("外部上下文读取前缺少内核聊天标识");
    };
    let config = database_config(&ctx.app).await?;
    let db = codex_core::init_state_db(&config)
        .await
        .ok_or_else(|| anyhow::anyhow!("记忆状态数据库不可用"))?;
    let id = codex_protocol::ThreadId::from_string(mapping["id"].as_str().unwrap_or(""))?;
    // Core state belongs to the shared source catalog; both memory versions can
    // hold selected outputs and must enqueue forgetting when necessary.
    for version in [
        codex_protocol::MemoryVersion::V1,
        codex_protocol::MemoryVersion::V2,
    ] {
        db.memories_for_version(version)
            .await?
            .mark_thread_memory_mode_polluted(id)
            .await?;
    }
    Ok(())
}

pub async fn reset(app: &Workbench) -> Result<()> {
    let config = database_config(app).await?;
    let db = codex_core::init_state_db(&config)
        .await
        .ok_or_else(|| anyhow::anyhow!("记忆数据库不可用"))?;
    db.clear_all_memory_data().await?;
    codex_memories_write::clear_memory_roots_contents(config.codex_home.as_path()).await?;
    Ok(())
}

fn sources_are_owned(config: &Config) -> Result<()> {
    let database = config.sqlite.state_db_path();
    if !database.exists() {
        return Ok(());
    }
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut statement=connection.prepare("SELECT rollout_path FROM threads WHERE source IN ('nexus', '{\"custom\":\"nexus\"}') AND memory_mode='enabled' AND archived_at IS NULL")?;
    for item in statement.query_map([], |row| row.get::<_, String>(0))? {
        let path = std::path::PathBuf::from(item?);
        ensure!(
            path.starts_with(config.codex_home.as_path()),
            "记忆候选不属于 NEXUS 内核目录"
        );
        {
            ensure!(
                path.canonicalize()?
                    .starts_with(config.codex_home.as_path()),
                "记忆候选链接越界"
            );
        }
    }
    Ok(())
}

fn outcomes(config: &Config, version: MemoryVersion, started: i64) -> Result<Value> {
    let database = match version {
        MemoryVersion::V1 => config.sqlite.memories_db_path(),
        MemoryVersion::V2 => config.codex_home.join("memories_v2_1.sqlite").to_path_buf(),
    };
    if !database.exists() {
        return Ok(json!({"outputs":0,"selected":0,"errors":[],"jobs_running":0}));
    }
    let connection = rusqlite::Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let (outputs, selected): (i64, i64) = connection.query_row(
        "SELECT count(*),COALESCE(sum(selected_for_phase2),0) FROM stage1_outputs",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut statement = connection
        .prepare("SELECT last_error FROM jobs WHERE status='error' AND finished_at >= ?")?;
    let errors = statement
        .query_map([started], |row| row.get::<_, Option<String>>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let running: i64 = connection.query_row(
        "SELECT count(*) FROM jobs WHERE status='running'",
        [],
        |row| row.get(0),
    )?;
    Ok(json!({"outputs":outputs,"selected":selected,"errors":errors,"jobs_running":running}))
}

pub async fn run(
    app: &Arc<Workbench>,
    job: Arc<ModelJob>,
    settings: &MemorySettings,
) -> Result<()> {
    let home = crate::local_memory::isolated_home(app, settings.version)?;
    let root = home.join(settings.version.directory());
    std::fs::create_dir_all(&root)?;
    let permission = permissions(&root)?;
    let address = app.runtime.address.lock().await.clone();
    let mut config = ConfigBuilder::default()
        .codex_home(home.clone())
        .cli_overrides(vec![
            (
                "sqlite_home".into(),
                toml::Value::String(home.to_string_lossy().into()),
            ),
            (
                "model_provider".into(),
                toml::Value::String("workbench".into()),
            ),
            (
                "model_providers.workbench.name".into(),
                toml::Value::String("NEXUS memory provider".into()),
            ),
            (
                "model_providers.workbench.base_url".into(),
                toml::Value::String(format!("http://{address}/memory-gateway/{}/", job.id)),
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
            ("features.memories".into(), toml::Value::Boolean(true)),
            ("memories.use_memories".into(), toml::Value::Boolean(false)),
            (
                "memories.generate_memories".into(),
                toml::Value::Boolean(false),
            ),
            ("memories.dual_write".into(), toml::Value::Boolean(false)),
            (
                "memories.version".into(),
                toml::Value::String(
                    match settings.version {
                        MemoryVersion::V1 => "v1",
                        MemoryVersion::V2 => "v2",
                    }
                    .into(),
                ),
            ),
            (
                "memories.extract_model".into(),
                toml::Value::String(job.extract_model.clone()),
            ),
            (
                "memories.consolidation_model".into(),
                toml::Value::String(job.consolidation_model.clone()),
            ),
            (
                "memories.disable_on_external_context".into(),
                toml::Value::Boolean(settings.disable_on_external_context),
            ),
            (
                "model_context_window".into(),
                toml::Value::Integer(job.model.context_tokens as i64),
            ),
            (
                "shell_environment_policy.inherit".into(),
                toml::Value::String("none".into()),
            ),
            (
                "shell_environment_policy.set.PATH".into(),
                toml::Value::String("/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ),
        ])
        .harness_overrides(ConfigOverrides {
            model: Some(job.consolidation_model.clone()),
            model_provider: Some("workbench".into()),
            cwd: Some(root.clone()),
            approval_policy: Some(codex_core_api::AskForApproval::Never),
            permission_profile: Some(permission.clone()),
            ..Default::default()
        })
        .build()
        .await?;
    ensure!(
        config.codex_home.as_path() == home && config.sqlite.home() == home,
        "记忆内核目录越界"
    );
    ensure!(
        config.features.enabled(codex_core_api::Feature::MemoryTool)
            && !config.model_provider.requires_openai_auth,
        "记忆内核配置未生效"
    );
    let _ = config
        .features
        .disable(codex_core_api::Feature::EnableRequestCompression);
    let mut models = Vec::new();
    for name in [&job.extract_model, &job.consolidation_model] {
        if models.iter().any(|model: &Value| model["slug"] == *name) {
            continue;
        }
        let mut model =
            serde_json::to_value(codex_models_manager::model_info::model_info_from_slug(name))?;
        model["context_window"] = json!(job.model.context_tokens);
        model["max_context_window"] = json!(job.model.context_tokens);
        model["tool_mode"] = json!("direct");
        model["use_responses_lite"] = json!(false);
        model["input_modalities"] = json!(["text"]);
        model["supports_search_tool"] = json!(false);
        model["supports_reasoning_summary_parameter"] = json!(false);
        model["used_fallback_model_metadata"] = json!(false);
        model["upgrade"] = Value::Null;
        models.push(model);
    }
    config.model_catalog = Some(serde_json::from_value(json!({"models":models}))?);
    sources_are_owned(&config)?;
    if job.cancel.is_cancelled() {
        return Ok(());
    }
    let auth = AuthManager::shared_from_config(&config, false).await?;
    let absolute = AbsolutePathBuf::from_absolute_path(home)?;
    let paths =
        ExecServerRuntimeOptions::from_optional_paths(Some(std::env::current_exe()?), None)?;
    let environments = Arc::new(
        EnvironmentManager::from_codex_home(&absolute, Some(paths), config.http_client_factory())
            .await?,
    );
    let db = codex_core::init_state_db(&config)
        .await
        .ok_or_else(|| anyhow::anyhow!("记忆状态数据库不可用"))?;
    let manager = Arc::new(ThreadManager::new(
        &config,
        auth.clone(),
        codex_core::build_models_manager(&config, auth.clone()),
        codex_core::CodexAppsToolsCache::default(),
        SessionSource::Custom("nexus-memory-worker".into()),
        environments,
        Arc::new(ExtensionRegistryBuilder::<Config>::new().build()),
        Arc::new(codex_home::CodexHomeUserInstructionsProvider::new(absolute)),
        None,
        codex_core::passthrough_image_store(),
        codex_core::thread_store_from_config(&config, Some(db.clone())),
        codex_core::local_agent_graph_store_from_state_db(Some(&db)),
        "nexus-memory".into(),
        None,
        None,
    ));
    *job.manager.lock().await = Some(manager.clone());
    let result=async {
        let mut options=StartThreadOptions::new(config.clone());
        // This controller never submits a turn. Official consolidation starts
        // its own internal thread with the explicit restricted profile above.
        options.thread_extension_init.insert(ToolPolicy{allowed_tools:Some(vec![]),..Default::default()});
        let controller=manager.start_thread(options).await?;
        let started=chrono::Utc::now().timestamp();
        let pipeline=codex_memories_write::run_memories_startup_task_with_options(manager.clone(),auth,controller.thread_id,controller.thread,Arc::new(config.clone()),permission.clone(),SessionSource::Custom("nexus-memory-worker".into()),codex_memories_write::MemoryStartupOptions{
            allowed_sources:vec![SessionSource::Custom("nexus".into())],cancellation:job.pipeline_cancel.clone(),consolidation_permission_profile:Some(permission),
        });
        tokio::pin!(pipeline);
        tokio::select! {
            _=&mut pipeline=>{},
            _=job.cancel.cancelled()=>{
                job.pipeline_cancel.cancel();
                for id in manager.list_thread_ids().await {if let Ok(thread)=manager.get_thread(id).await {let _=thread.submit(codex_core_api::Op::Interrupt).await;}}
                let _ = manager.shutdown_all_threads_bounded(Duration::from_secs(8)).await;
                pipeline.await;
            }
        }
        let outcome=outcomes(&config,settings.version,started)?;
        for error in outcome["errors"].as_array().into_iter().flatten(){job.fail(error.as_str().unwrap_or("记忆流水线失败"));}
        if outcome["jobs_running"].as_u64().unwrap_or(0)>0 { job.fail("官方记忆任务仍持有运行租约，本轮未完成"); }
        let summary=std::fs::read_to_string(root.join("memory_summary.md")).unwrap_or_default();
        let ready=summary.lines().next()==Some("v1")&&match settings.version{MemoryVersion::V1=>root.join("MEMORY.md").is_file(),MemoryVersion::V2=>codex_memories_write::workspace::is_valid_v2_summary(&summary)};
        job.update(|record|{record["pipeline"]=outcome;record["artifact_ready"]=json!(ready);})?;
        Ok::<_,anyhow::Error>(())
    }.await;
    let report = manager
        .shutdown_all_threads_bounded(Duration::from_secs(8))
        .await;
    let stopped = report.timed_out.is_empty() && report.submit_failed.is_empty();
    job.update(|record| record["threads_stopped"] = json!(stopped))?;
    ensure!(stopped, "记忆内核线程未完全停止");
    result
}
