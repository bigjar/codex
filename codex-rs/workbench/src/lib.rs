pub mod api;
pub mod artifacts;
pub mod attachments;
pub mod browser;
pub mod browser_media;
pub mod composer_predictions;
pub mod computer;
pub mod computer_history;
pub use codex_workbench_config as config;
pub mod deliveries;
pub mod drafts;
pub use codex_workbench_error as error;
pub use codex_workbench_events as events;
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
pub use codex_workbench_receipts as receipts;
pub mod recovery;
pub mod remote_hosts;
pub mod runtime;
pub mod schedules;
pub mod skillhub;
pub mod skills;
pub use codex_workbench_store as store;
pub mod terminals;
pub mod tools;
pub use codex_workbench_types as types;
pub mod workspace;
pub mod worktree_snapshots;
pub mod worktrees;

use crate::config::ModelSettings;
use crate::runtime::Runtime;
use crate::store::Store;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;
use tokio::sync::Mutex;

static BOOT_STAGES_ENABLED: AtomicBool = AtomicBool::new(false);
static BOOT_ORIGIN: OnceLock<Instant> = OnceLock::new();

/// Enable structured `WORKBENCH_BOOT_STAGE={...}` stderr progress lines for
/// process startup supervision and latency diagnostics.
pub fn enable_boot_stage_reporting() {
    let _ = BOOT_ORIGIN.set(Instant::now());
    BOOT_STAGES_ENABLED.store(true, Ordering::SeqCst);
}

pub fn emit_boot_stage(stage: &str) {
    if !BOOT_STAGES_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let elapsed_ms = BOOT_ORIGIN
        .get()
        .map(|origin| origin.elapsed().as_millis() as u64)
        .unwrap_or(0);
    eprintln!(
        "WORKBENCH_BOOT_STAGE={}",
        serde_json::json!({"stage": stage, "elapsed_ms": elapsed_ms})
    );
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BootTimings {
    pub sqlite_ms: u64,
    pub recovery_ms: u64,
    pub subsystems_ms: u64,
    pub total_open_ms: u64,
}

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
    pub started_at: std::time::Instant,
    pub boot_generation: String,
    pub boot_timings: BootTimings,
}

impl Workbench {
    pub fn receipt_ledger(&self, domain: &str) -> receipts::ReceiptLedger {
        receipts::ReceiptLedger::new(self.store.clone(), domain, self.boot_generation.clone())
    }

    pub fn open(data: PathBuf, workspace: PathBuf) -> Result<Arc<Self>> {
        Self::open_with_app_server(data, workspace, std::env::current_exe()?)
    }
    pub fn open_with_app_server(
        data: PathBuf,
        workspace: PathBuf,
        app_server_executable: PathBuf,
    ) -> Result<Arc<Self>> {
        let open_started = Instant::now();
        anyhow::ensure!(
            app_server_executable.is_absolute() && app_server_executable.is_file(),
            "官方服务程序路径无效"
        );
        emit_boot_stage("data");
        std::fs::create_dir_all(&data)?;
        let data = data.canonicalize()?;
        emit_boot_stage("workspace");
        let workspace = workspace.canonicalize()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700))?;
        }
        emit_boot_stage("sqlite");
        let sqlite_started = Instant::now();
        let store = Store::open(&data.join("workbench.sqlite"))?;
        let sqlite_ms = sqlite_started.elapsed().as_millis() as u64;
        let model = ModelSettings::load(&data)?;
        emit_boot_stage("recovery");
        let recovery_started = Instant::now();
        let _recovery = recovery::recover_store(&store, &workspace)?;
        let recovery_ms = recovery_started.elapsed().as_millis() as u64;
        emit_boot_stage("subsystems");
        let subsystems_started = Instant::now();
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
            started_at: std::time::Instant::now(),
            boot_generation: uuid::Uuid::new_v4().to_string(),
            boot_timings: BootTimings {
                sqlite_ms,
                recovery_ms,
                subsystems_ms: 0,
                total_open_ms: 0,
            },
        });
        schedules::recover(&app)?;
        computer_history::recover(&app)?;
        let subsystems_ms = subsystems_started.elapsed().as_millis() as u64;
        let total_open_ms = open_started.elapsed().as_millis() as u64;
        let mut app = app;
        if let Some(inner) = Arc::get_mut(&mut app) {
            inner.boot_timings = BootTimings {
                sqlite_ms,
                recovery_ms,
                subsystems_ms,
                total_open_ms,
            };
        }
        Ok(app)
    }
}
