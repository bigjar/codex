//! Explicit process-local host integration. Ordinary app-server startup is unchanged.
use codex_core::{StartThreadOptions, ThreadManager, config::Config};
use codex_extension_api::ExtensionRegistry;
use std::sync::{Arc, OnceLock};

/// Replaces inherited extensions and delegates background memory lifecycle to
/// the host. This is an explicit startup choice, never an RPC/client setting.
pub struct HostRuntime {
    pub extensions: Arc<ExtensionRegistry<Config>>,
    pub initialize_thread:
        Arc<dyn Fn(&mut StartThreadOptions) -> codex_protocol::error::Result<()> + Send + Sync>,
}

static HOST: OnceLock<HostRuntime> = OnceLock::new();
static OWNED_MANAGER: OnceLock<Arc<ThreadManager>> = OnceLock::new();

/// Must be called once, before serving any clients. Not configurable over RPC.
pub fn install(runtime: HostRuntime) -> Result<(), &'static str> {
    HOST.set(runtime)
        .map_err(|_| "app-server host runtime already installed")
}

pub(crate) fn is_hosted() -> bool {
    HOST.get().is_some()
}

pub(crate) fn extensions_or_else(
    ordinary: impl FnOnce() -> Arc<ExtensionRegistry<Config>>,
) -> Arc<ExtensionRegistry<Config>> {
    HOST.get()
        .map(|host| host.extensions.clone())
        .unwrap_or_else(ordinary)
}

pub(crate) fn configure(manager: ThreadManager) -> ThreadManager {
    match HOST.get() {
        Some(host) => {
            let manager = manager.with_start_initializer(host.initialize_thread.clone());
            manager
        }
        None => manager,
    }
}

/// Drain actual core session shutdown hooks while the explicit host transport is available.
/// Ordinary app-server callers never invoke this process-local lifecycle boundary.
pub async fn shutdown_owned_threads(timeout: std::time::Duration) -> anyhow::Result<()> {
    if let Some(manager) = OWNED_MANAGER.get() {
        let report = manager.shutdown_all_threads_bounded(timeout).await;
        anyhow::ensure!(
            report.timed_out.is_empty() && report.submit_failed.is_empty(),
            "hosted thread shutdown incomplete: {report:?}"
        );
    }
    Ok(())
}

pub(crate) fn bind_manager(manager: &Arc<ThreadManager>) {
    if HOST.get().is_some() {
        let _ = OWNED_MANAGER.set(manager.clone());
    }
}
