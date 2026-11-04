use crate::ensure_layout;
use crate::extensions::seed_extension_instructions;
use crate::guard;
use crate::metrics::MEMORY_STARTUP;
use crate::phase1;
use crate::phase2;
use crate::runtime::MemoryStartupContext;
use codex_core::CodexThread;
use codex_core::ThreadManager;
use codex_core::config::Config;
use codex_features::Feature;
use codex_login::AuthManager;
use codex_protocol::MemoryVersion;
use codex_protocol::ThreadId;
use codex_protocol::models::PermissionProfile;
use codex_protocol::protocol::SessionSource;
use codex_rollout::INTERACTIVE_SESSION_SOURCES;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tracing::warn;

/// Cooperative cancellation for a startup pipeline.
///
/// Cancellation stops before the next phase. An already-running phase is allowed
/// to finish its normal lease and worker cleanup. Callers must keep awaiting the
/// pipeline after cancelling; dropping or aborting its future is not graceful
/// cancellation and can leave jobs leased until their normal expiry.
#[derive(Clone, Debug, Default)]
pub struct MemoryStartupCancellationToken(Arc<AtomicBool>);

impl MemoryStartupCancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Host-specific startup policy. This changes candidate eligibility without
/// changing the persisted source of any conversation.
#[derive(Clone, Debug)]
pub struct MemoryStartupOptions {
    pub allowed_sources: Vec<SessionSource>,
    /// Optional restricted, managed permissions for the consolidation worker.
    /// `None` retains the original parent-profile behavior. Disabled, external,
    /// unrestricted-filesystem, and network-enabled overrides are rejected.
    pub consolidation_permission_profile: Option<PermissionProfile>,
    pub cancellation: MemoryStartupCancellationToken,
}

impl Default for MemoryStartupOptions {
    fn default() -> Self {
        Self {
            allowed_sources: INTERACTIVE_SESSION_SOURCES.clone(),
            consolidation_permission_profile: None,
            cancellation: MemoryStartupCancellationToken::default(),
        }
    }
}

/// Starts the asynchronous startup memory pipeline for an eligible root session.
///
/// The pipeline is skipped for ephemeral sessions, disabled feature flags, and
/// subagent sessions. Existing hosts retain the interactive-source policy.
pub fn start_memories_startup_task(
    thread_manager: Arc<ThreadManager>,
    auth_manager: Arc<AuthManager>,
    thread_id: ThreadId,
    thread: Arc<CodexThread>,
    config: Arc<Config>,
    parent_permission_profile: PermissionProfile,
    source: &SessionSource,
) {
    if config.ephemeral
        || !config.features.enabled(Feature::MemoryTool)
        || source.is_non_root_agent()
    {
        return;
    }
    let source = source.clone();
    tokio::spawn(run_memories_startup_task_with_options(
        thread_manager,
        auth_manager,
        thread_id,
        thread,
        config,
        parent_permission_profile,
        source,
        MemoryStartupOptions::default(),
    ));
}

/// Runs a single startup pipeline through extraction and consolidation cleanup.
///
/// Unlike the detached startup entry point, this future waits for the
/// consolidation monitor, including its worker shutdown and lease handling.
/// If worker shutdown times out, the original lease is retained until expiry.
/// The source describes this session
/// truthfully; `options.allowed_sources` only controls eligible stored inputs.
/// An empty list allows no extraction sources. Existing retention, idle-age,
/// memory-mode, lease, retry, and quota checks still apply.
///
/// Use the options' cancellation token and continue awaiting this future for
/// graceful shutdown. Cancellation is observed at phase boundaries, not by
/// aborting in-flight model requests or consolidation cleanup.
#[allow(clippy::too_many_arguments)]
pub async fn run_memories_startup_task_with_options(
    thread_manager: Arc<ThreadManager>,
    auth_manager: Arc<AuthManager>,
    thread_id: ThreadId,
    thread: Arc<CodexThread>,
    config: Arc<Config>,
    parent_permission_profile: PermissionProfile,
    source: SessionSource,
    options: MemoryStartupOptions,
) {
    if config.ephemeral
        || !config.features.enabled(Feature::MemoryTool)
        || source.is_non_root_agent()
        || options.cancellation.is_cancelled()
    {
        return;
    }

    // Dual-write warms v2 while v1 is selected; it is no longer needed after cutover.
    let versions = if config.memories.dual_write && config.memories.version == MemoryVersion::V1 {
        vec![MemoryVersion::V1, MemoryVersion::V2]
    } else {
        vec![config.memories.version]
    };
    let pipelines = versions.into_iter().map(|version| {
        let mut pipeline_config = config.as_ref().clone();
        pipeline_config.memories.version = version;
        let config = Arc::new(pipeline_config);
        let auth_manager = Arc::clone(&auth_manager);
        let parent_permission_profile = parent_permission_profile.clone();
        let context = Arc::new(MemoryStartupContext::new_with_allowed_sources(
            Arc::clone(&thread_manager),
            Arc::clone(&auth_manager),
            thread_id,
            Arc::clone(&thread),
            config.as_ref(),
            source.clone(),
            options.allowed_sources.clone(),
            options.consolidation_permission_profile.clone(),
        ));
        let cancellation = options.cancellation.clone();
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return;
            }
            if context.memory_store().await.is_none() {
                warn!("state db unavailable for memories startup pipeline; skipping");
                return;
            }
            let root = config
                .codex_home
                .join(config.memories.version.directory_name());
            if let Err(err) = ensure_layout(&root).await {
                warn!("failed preparing memories root: {err}");
                return;
            }
            if let Err(err) = seed_extension_instructions(&root).await {
                warn!("failed seeding memory extension instructions: {err}");
            }

            // Pruning does not consume tokens and retains its original quota ordering.
            phase1::prune(context.as_ref(), &config).await;
            if cancellation.is_cancelled() {
                return;
            }
            if !guard::rate_limits_ok(&auth_manager, &config).await {
                context.counter(
                    MEMORY_STARTUP,
                    /*inc*/ 1,
                    &[("status", "skipped_rate_limit")],
                );
                return;
            }
            if cancellation.is_cancelled() {
                return;
            }
            Box::pin(phase1::run(Arc::clone(&context), Arc::clone(&config))).await;
            if cancellation.is_cancelled() {
                return;
            }
            Box::pin(phase2::run_and_wait(
                context,
                config,
                parent_permission_profile,
            ))
            .await;
        })
    });
    futures::future::join_all(pipelines).await;
}
