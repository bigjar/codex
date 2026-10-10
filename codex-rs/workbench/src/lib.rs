pub mod api;
pub mod config;
pub mod gateway;
pub mod integrations;
pub mod policy;
pub mod processes;
pub mod ptc;
pub mod runtime;
pub mod store;
pub mod tools;
pub mod types;
pub mod worktrees;

use crate::config::ModelSettings;
use crate::runtime::Runtime;
use crate::store::Store;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct Workbench {
    pub store: Store,
    pub model: Mutex<ModelSettings>,
    pub configuration_gate: tokio::sync::Semaphore,
    pub runtime: Runtime,
    pub data: PathBuf,
    pub default_workspace: PathBuf,
}

impl Workbench {
    pub fn open(data: PathBuf, workspace: PathBuf) -> Result<Arc<Self>> {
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
        for kind in ["job", "schedule"] {
            for mut item in store.entities(kind)? {
                let field = if kind == "job" {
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
            if item["status"] == "pending" {
                item["status"] = serde_json::json!("interrupted");
                let id = item["id"].as_str().unwrap_or("").to_string();
                store.put("interaction", &id, item)?;
            }
        }
        if store.entities("project")?.is_empty() {
            store.put("project", "default", serde_json::json!({"id":"default","path":workspace,"name":workspace.file_name().unwrap_or_default().to_string_lossy(),"pinned":false,"closed":false,"available":true,"section":"","description":""}))?;
        }
        Ok(Arc::new(Self {
            store,
            model: Mutex::new(model),
            configuration_gate: tokio::sync::Semaphore::new(1),
            runtime: Runtime::default(),
            data,
            default_workspace: workspace,
        }))
    }
}
