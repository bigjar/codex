pub mod api;
pub mod artifacts;
pub mod attachments;
pub mod browser;
pub mod browser_media;
pub mod composer_predictions;
pub mod computer;
pub mod computer_history;
pub mod config;
pub mod deliveries;
pub mod drafts;
mod execution;
pub mod external_editor;
mod file_tools;
pub mod forge;
pub mod gateway;
pub mod git_delivery;
pub mod git_review;
pub mod image_search;
pub mod integrations;
mod interaction_tools;
pub mod jsexec;
pub mod local_memory;
pub mod mcp;
pub mod mcp_apps;
pub mod mcp_elicitation;
pub mod media;
#[cfg(feature = "app-server")]
pub mod memory_worker;
pub mod messaging;
pub mod model_capabilities;
pub mod navigation;
pub mod node_repl;
pub mod oauth_callback;
pub mod permissions;
pub mod plugin_git;
pub mod plugin_hooks;
pub mod plugin_sources;
pub mod plugins;
pub mod policy;
pub mod processes;
pub mod ptc;
pub mod remote_hosts;
pub mod runtime;
pub mod schedules;
pub mod skillhub;
pub mod skills;
pub mod store;
pub mod terminals;
pub mod tools;
pub mod types;
pub mod workspace;
pub mod worktree_snapshots;
pub mod worktrees;

use crate::config::ModelSettings;
use crate::runtime::Runtime;
use crate::store::Store;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct Workbench {
    /// Trusted host-selected executable; never configurable by an API/model request.
    pub app_server_executable: PathBuf,
    pub desktop_token: std::sync::OnceLock<String>,
    pub public_origin: Option<url::Url>,
    pub browser: browser::BrowserService,
    pub computer: computer::ComputerService,
    pub computer_history: computer_history::Service,
    pub terminals: terminals::Terminals,
    pub store: Store,
    pub skillhub: skillhub::Service,
    pub model: Mutex<ModelSettings>,
    pub configuration_gate: tokio::sync::Semaphore,
    pub message_gate: tokio::sync::Semaphore,
    pub mcp_startups: Mutex<std::collections::HashMap<String, Arc<tokio::sync::Semaphore>>>,
    #[cfg(feature = "app-server")]
    pub memory_worker: memory_worker::Service,
    pub runtime: Runtime,
    pub data: PathBuf,
    pub default_workspace: PathBuf,
}

impl Workbench {
    pub fn open(data: PathBuf, workspace: PathBuf) -> Result<Arc<Self>> {
        Self::open_with_app_server(data, workspace, std::env::current_exe()?)
    }
    pub fn open_with_app_server(
        data: PathBuf,
        workspace: PathBuf,
        app_server_executable: PathBuf,
    ) -> Result<Arc<Self>> {
        anyhow::ensure!(
            app_server_executable.is_absolute() && app_server_executable.is_file(),
            "官方服务程序路径无效"
        );
        std::fs::create_dir_all(&data)?;
        let data = data.canonicalize()?;
        let workspace = workspace.canonicalize()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700))?;
        }
        let store = Store::open(&data.join("workbench.sqlite"))?;
        let model = ModelSettings::load(&data)?;
        for mut operation in store.entities("integration_operation")? {
            if operation["status"] == "executing"
                && matches!(
                    operation["action"].as_str(),
                    Some("install" | "configure" | "uninstall")
                )
            {
                operation["status"] = serde_json::json!("unknown");
                operation["error"] =
                    serde_json::json!("宿主已重启，官方插件效果需只读核对，禁止自动重放");
                let oid = operation["id"].as_str().unwrap_or("").to_string();
                let key = format!("plugin:{}", operation["plugin_id"].as_str().unwrap_or(""));
                let mut changes = vec![(
                    "integration_operation".into(),
                    oid.clone(),
                    operation.clone(),
                )];
                if let Some(mut lock) = store.entity("integration_lock", &key)?
                    && lock["operation_id"] == oid
                {
                    lock["status"] = serde_json::json!("unknown");
                    changes.push(("integration_lock".into(), key, lock));
                }
                store.put_entities(&changes)?;
            }
        }
        for mut operation in store.entities("package_source_operation")? {
            if operation["status"] == "executing" {
                operation["status"] = serde_json::json!("unknown");
                operation["error"] = serde_json::json!("宿主已重启，安装结果需核对；禁止自动重放");
                store.put(
                    "package_source_operation",
                    operation["id"].as_str().unwrap_or(""),
                    operation.clone(),
                )?;
            }
        }
        for mut operation in store.entities("media_operation")? {
            if operation["status"] == "sent" {
                operation["status"] = serde_json::json!("unknown");
                operation["outcome_unknown"] = serde_json::json!(true);
                operation["error"] = serde_json::json!(
                    "宿主已重启；媒体服务是否完成或计费未知，请先核对，禁止自动重发"
                );
                let id = operation["id"].as_str().unwrap_or("").to_owned();
                store.put("media_operation", &id, operation)?;
            }
        }
        for mut operation in store.entities("connector_launch")? {
            if operation["status"] == "executing" {
                operation["status"] = serde_json::json!("unknown");
                let id = operation["id"].as_str().unwrap_or("").to_owned();
                store.put("connector_launch", &id, operation)?;
            }
        }
        for mut operation in store.entities("connector_oauth")? {
            if matches!(
                operation["status"].as_str(),
                Some("starting" | "waiting" | "clearing")
            ) {
                operation["status"] = serde_json::json!("unknown");
                operation
                    .as_object_mut()
                    .map(|value| value.remove("authorization_url"));
                let id = operation["id"].as_str().unwrap_or("").to_owned();
                store.put("connector_oauth", &id, operation)?;
            }
        }
        for kind in ["connector_oauth_relay", "remote_oauth_callback"] {
            for mut operation in store.entities(kind)? {
                if operation["status"] == "claimed" {
                    operation["status"] = serde_json::json!("unknown");
                    operation["finished_at"] = serde_json::json!(crate::types::now());
                    let id = operation["id"].as_str().unwrap_or("").to_owned();
                    store.put(kind, &id, operation)?;
                }
            }
        }
        for mut owner in store.entities("remote_nested_owner")? {
            if owner["status"] == "active" {
                owner["status"] = serde_json::json!("unknown");
                owner["updated_at"] = serde_json::json!(crate::types::now());
                owner["error"] = serde_json::json!(
                    "本机重启，未确认远端连接是否仍存活；请在远端核对，不自动重放关闭操作"
                );
                let id = owner["id"].as_str().unwrap_or("").to_owned();
                store.put("remote_nested_owner", &id, owner)?;
            }
        }
        for mut item in store.entities("plugin_hook_model")? {
            if matches!(item["status"].as_str(), Some("pending" | "running")) {
                item["status"] = serde_json::json!("interrupted");
                item["closed_at"] = serde_json::json!(crate::types::now());
                item["error"] = serde_json::json!("宿主重启，禁止自动重复检查模型调用");
                let id = item["id"].as_str().unwrap_or("").to_owned();
                store.put("plugin_hook_model", &id, item)?;
            }
        }
        for mut item in store.entities("plugin_hook_async")? {
            if matches!(item["status"].as_str(), Some("scheduled" | "running")) {
                let evidence = store
                    .calls(item["run_id"].as_str().unwrap_or(""))?
                    .into_iter()
                    .find(|c| c["call_id"] == item["call_id"])
                    .unwrap_or(serde_json::Value::Null);
                item["status"] = serde_json::json!("interrupted");
                item["outcome_unknown"] = serde_json::json!(
                    crate::plugin_hooks::asynchronous::can_have_unknown_effects(&item)
                        && (evidence["phase"] == "executing"
                            || evidence["result"]["outcome_unknown"] == true)
                );
                item["closed_at"] = serde_json::json!(crate::types::now());
                item["result"] =
                    serde_json::json!({"error":"宿主重启，后台检查已中断，禁止自动重放"});
                let id = item["id"].as_str().unwrap_or("").to_owned();
                store.put("plugin_hook_async", &id, item)?;
            }
        }
        for kind in ["mcp_app", "mcp_app_action", "plugin_hook_phase"] {
            for mut item in store.entities(kind)? {
                if matches!(item["status"].as_str(), Some("loading" | "running")) {
                    item["status"] = serde_json::json!(if kind == "mcp_app_action" {
                        "unknown"
                    } else {
                        "interrupted"
                    });
                    if kind == "plugin_hook_phase" {
                        item["closed_at"] = serde_json::json!(crate::types::now());
                        item["result"] =
                            serde_json::json!({"error":"宿主重启，阶段已中断，禁止重放"});
                    }
                    let id = item["id"].as_str().unwrap_or("").to_owned();
                    store.put(kind, &id, item)?;
                }
            }
        }
        for kind in ["job", "memory_job", "schedule"] {
            for mut item in store.entities(kind)? {
                let field = if kind != "schedule" {
                    "status"
                } else {
                    "last_status"
                };
                if item[field] == "running" {
                    item[field] = serde_json::json!("interrupted");
                    let id = item["id"].as_str().unwrap_or("").to_string();
                    store.put(kind, &id, item)?;
                }
            }
        }
        for mut item in store.entities("interaction")? {
            if matches!(item["status"].as_str(), Some("pending" | "responding")) {
                item["status"] = serde_json::json!("interrupted");
                let id = item["id"].as_str().unwrap_or("").to_string();
                store.put("interaction", &id, item)?;
            }
        }
        for mut input in store.entities("user_input")? {
            if input["status"] == "pending" && input["request"]["permission_mode"] == "full-access"
            {
                input["request"]["permission_mode"] = serde_json::json!("workspace-write");
                input["request"]["full_access_approved"] = serde_json::json!(false);
                let key = input["id"].as_str().unwrap_or("").to_string();
                store.put("user_input", &key, input.clone())?;
            }
            if matches!(input["status"].as_str(), Some("sending" | "delivering")) {
                input["status"] = serde_json::json!("unknown");
                let key = input["id"].as_str().unwrap_or("").to_string();
                store.put("user_input", &key, input.clone())?;
            }
            if matches!(
                input["status"].as_str(),
                Some("pending" | "unknown" | "sent")
            ) {
                store.put("queue_control",input["thread_id"].as_str().unwrap_or(""),serde_json::json!({"paused":true,"reason":"应用已重启，请核对运行与队列后恢复"}))?;
            }
        }
        if store.entities("project")?.is_empty() {
            store.put("project", "default", serde_json::json!({"id":"default","path":workspace,"name":workspace.file_name().unwrap_or_default().to_string_lossy(),"pinned":false,"closed":false,"available":true,"section":"","description":""}))?;
        }
        let computer = computer::ComputerService::restore(
            store.entities("computer_pending")?,
            store.entities("computer_app_grant")?,
        );
        let app = Arc::new(Self {
            app_server_executable,
            desktop_token: std::sync::OnceLock::new(),
            public_origin: std::env::var("WORKBENCH_PUBLIC_ORIGIN")
                .ok()
                .map(|v| -> Result<url::Url> {
                    let u = url::Url::parse(&v)?;
                    anyhow::ensure!(
                        u.scheme() == "https"
                            && u.host_str().is_some()
                            && u.username().is_empty()
                            && u.password().is_none()
                            && u.path() == "/"
                            && u.query().is_none()
                            && u.fragment().is_none(),
                        "WORKBENCH_PUBLIC_ORIGIN 必须是纯HTTPS源"
                    );
                    Ok(u)
                })
                .transpose()?,
            browser: browser::BrowserService::with_data_dir(data.join("browser")),
            computer,
            computer_history: computer_history::Service::default(),
            terminals: terminals::Terminals::new(data.clone()),
            store,
            skillhub: skillhub::Service::new(
                &std::env::var("WORKBENCH_SKILLHUB_ORIGIN")
                    .unwrap_or_else(|_| "https://api.skillhub.cn".into()),
            )?,
            model: Mutex::new(model),
            configuration_gate: tokio::sync::Semaphore::new(1),
            message_gate: tokio::sync::Semaphore::new(1),
            mcp_startups: Default::default(),
            #[cfg(feature = "app-server")]
            memory_worker: memory_worker::Service::default(),
            runtime: Runtime::default(),
            data,
            default_workspace: workspace,
        });
        schedules::recover(&app)?;
        computer_history::recover(&app)?;
        Ok(app)
    }
}
