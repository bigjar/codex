//! Product run lifecycle. A Codex turn is not an objective acceptance verdict.
use crate::{
    Workbench,
    policy::{Progress, acceptance},
    types::{Permission, RunRequest},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};
use tokio::sync::{Mutex, oneshot};
use tokio_util::sync::CancellationToken;
#[cfg(feature = "app-server")]
pub(crate) mod app_server;
#[cfg(feature = "app-server")]
mod delivery_followup;
#[cfg(feature = "app-server")]
pub(crate) mod memory;
#[cfg(feature = "app-server")]
pub use app_server::Control;
#[cfg(feature = "app-server")]
pub async fn run_app_server_child() -> Result<()> {
    app_server::run_child().await
}
#[cfg(feature = "app-server")]
pub async fn reconcile_integrations(app: &Workbench) -> Result<Value> {
    app_server::native_plugins::reconcile(app).await
}

pub struct Runtime {
    pub permissions: crate::permissions::Registry,
    pub js: crate::jsexec::Service,
    pub node_repl: crate::node_repl::Service,
    pub schedule_gate: tokio::sync::Semaphore,
    pub active: Mutex<HashMap<String, Arc<RunContext>>>,
    pub app_loads: Mutex<HashMap<String, CancellationToken>>,
    pub interactions: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    pub events: crate::events::EventBus,
    pub address: Mutex<String>,
    pub session_queries: tokio::sync::Semaphore,
    #[cfg(feature = "app-server")]
    pub inspect_pool: app_server::sessions::InspectPool,
    pub jobs: Mutex<HashMap<String, Arc<crate::processes::Job>>>,
    pub hook_tasks: Mutex<crate::plugin_hooks::asynchronous::Registry>,
    pub hook_models: Mutex<HashMap<String, Arc<crate::plugin_hooks::models::Scope>>>,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            permissions: Default::default(),
            js: Default::default(),
            node_repl: Default::default(),
            schedule_gate: tokio::sync::Semaphore::new(1),
            active: Default::default(),
            app_loads: Default::default(),
            interactions: Default::default(),
            events: Default::default(),
            address: Default::default(),
            session_queries: tokio::sync::Semaphore::new(1),
            #[cfg(feature = "app-server")]
            inspect_pool: Default::default(),
            jobs: Default::default(),
            hook_tasks: Default::default(),
            hook_models: Default::default(),
        }
    }
}
pub struct RunContext {
    #[cfg(feature = "app-server")]
    pub control: Mutex<Option<Arc<app_server::Control>>>,
    pub app: Arc<Workbench>,
    pub rid: String,
    /// Kernel-owned child identity; all children retain the owning workbench run.
    pub agent_id: Option<String>,
    pub request: RunRequest,
    pub root: PathBuf,
    pub cancel: CancellationToken,
    pub run_cancel: CancellationToken,
    pub started: Instant,
    pub progress: Arc<Mutex<Progress>>,
    pub observed: Arc<Mutex<HashMap<String, String>>>,
    pub mutations: Arc<Mutex<()>>,
    pub grants: Arc<Mutex<HashSet<String>>>,
    pub criteria: Arc<Mutex<Vec<Value>>>,
    pub model: crate::config::ModelSettings,
    pub budget: Arc<std::sync::Mutex<Budget>>,
    pub limit_reason: Arc<Mutex<Option<String>>>,
    pub used_tokens: Arc<std::sync::atomic::AtomicU64>,
    pub capabilities: Value,
}
#[derive(Default)]
pub struct Budget {
    pub used: u64,
    pub reserved: u64,
    pub limit: Option<u64>,
    pub main_request_denied: bool,
    pub user_cancelled: bool,
}
pub fn is_native_agent_tool(name: &str) -> bool {
    matches!(
        name,
        "spawn_agent"
            | "send_message"
            | "followup_task"
            | "list_agents"
            | "wait_agent"
            | "interrupt_agent"
    )
}

impl RunContext {
    /// An omitted/zero run duration delegates completion to the official kernel.
    /// Explicit caller durations still bound this run and its children.
    pub(crate) fn remaining_time(&self) -> Option<std::time::Duration> {
        (self.request.budget_seconds != 0).then(|| {
            std::time::Duration::from_secs(self.request.budget_seconds)
                .saturating_sub(self.started.elapsed())
        })
    }
    pub(crate) async fn time_limit_reached(&self) {
        if let Some(remaining) = self.remaining_time() {
            tokio::time::sleep(remaining).await;
        } else {
            std::future::pending::<()>().await;
        }
    }
    /// A tool host view, not another scheduled workbench run. Codex owns the agent.
    pub fn for_agent(&self, agent_id: String, cancel: CancellationToken) -> Arc<Self> {
        self.for_kernel_scope(Some(agent_id), cancel)
    }
    pub(crate) fn for_kernel_scope(
        &self,
        agent_id: Option<String>,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            #[cfg(feature = "app-server")]
            control: Mutex::new(None),
            app: self.app.clone(),
            rid: self.rid.clone(),
            agent_id,
            request: self.request.clone(),
            root: self.root.clone(),
            cancel,
            run_cancel: self.run_cancel.clone(),
            started: self.started,
            progress: self.progress.clone(),
            observed: self.observed.clone(),
            mutations: self.mutations.clone(),
            grants: self.grants.clone(),
            criteria: self.criteria.clone(),
            model: self.model.clone(),
            budget: self.budget.clone(),
            limit_reason: self.limit_reason.clone(),
            used_tokens: self.used_tokens.clone(),
            capabilities: self.capabilities.clone(),
        })
    }

    pub fn observed_key(&self, path: &std::path::Path) -> String {
        self.agent_id.as_ref().map_or_else(
            || path.to_string_lossy().into_owned(),
            |id| format!("agent:{id}:{}", path.display()),
        )
    }

    pub fn emit(&self, mut event: Value) -> Result<Value> {
        if let Some(agent) = &self.agent_id {
            event["agent_id"] = json!(agent);
        }
        let value = self.app.store.event(&self.rid, event)?;
        self.app
            .runtime
            .events
            .publish_run_event(&self.rid, value.clone());
        Ok(value)
    }
    pub async fn checkpoint(&self) -> Result<()> {
        let p = self.progress.lock().await.clone();
        self.app.store.snapshot(
            &self.rid,
            &json!({"schema_version":1,"progress":p,"acceptance":*self.criteria.lock().await}),
        )
    }
    pub async fn interact(&self, kind: &str, payload: Value) -> Result<Value> {
        self.interact_for(kind, payload, None).await
    }
    pub async fn interact_for(
        &self,
        kind: &str,
        mut payload: Value,
        timeout: Option<std::time::Duration>,
    ) -> Result<Value> {
        let id = crate::types::id(kind);
        let (tx, rx) = oneshot::channel();
        self.app
            .runtime
            .interactions
            .lock()
            .await
            .insert(id.clone(), tx);
        let mut cleanup = InteractionCleanup {
            app: self.app.clone(),
            id: id.clone(),
            rid: self.rid.clone(),
            kind: kind.into(),
            armed: true,
        };
        let (event, id_field) = match kind {
            "approval_request" => ("approval_required", "approval_id"),
            "mcp_elicitation" => ("mcp_elicitation_required", "elicitation_id"),
            _ => ("user_question_required", "question_request_id"),
        };
        payload["kind"] = json!(event);
        payload[id_field] = json!(id);
        let wait = match (timeout, self.remaining_time()) {
            (Some(limit), Some(remaining)) => Some(limit.min(remaining)),
            (limit, remaining) => limit.or(remaining),
        };
        let expires = wait
            .map(|duration| {
                chrono::Duration::from_std(duration)
                    .map(|duration| (chrono::Utc::now() + duration).to_rfc3339())
            })
            .transpose()?;
        if let Some(expires) = &expires {
            payload["expires_at"] = json!(expires);
        }
        self.app.store.put(
            "interaction",
            &id,
            json!({"id":id,"run_id":self.rid,"kind":kind,"payload":payload,"status":"pending","revision":0,"draft":{},"expires_at":expires}),
        )?;
        self.app.store.waiting(&self.rid, true)?;
        self.emit(payload)?;
        let (result, status) = tokio::select! {
            biased;
            _=self.cancel.cancelled()=>(Err(anyhow::anyhow!("任务已取消")),"interrupted"),
            _=async {if let Some(wait)=wait {tokio::time::sleep(wait).await} else {std::future::pending::<()>().await}}=>if kind=="mcp_elicitation"{(Ok(json!({"action":"cancel","content":null})),"timed_out")}else{(Err(anyhow::anyhow!("运行时间预算已用完")),"interrupted")},
            v=rx=>(v.map_err(|_|anyhow::anyhow!("交互已结束")),"answered"),
        };
        cleanup
            .finish(
                if result.is_ok() {
                    status
                } else {
                    "interrupted"
                },
                result.as_ref().ok(),
            )
            .await?;
        result
    }
    pub async fn approve(
        &self,
        tool: &str,
        args: &Value,
        call: &str,
        diff: Option<String>,
    ) -> Result<bool> {
        if self.request.permission_mode == Permission::FullAccess
            && (crate::permissions::local_tool(tool) || tool == "plugin_hook_command")
        {
            return Ok(true);
        }
        let key = if matches!(
            tool,
            "apply_patch" | "move_file" | "delete_file" | "edit_restore"
        ) {
            tool.into()
        } else {
            format!("{tool}:{args}")
        };
        if self.request.permission_mode != Permission::FullAccess
            && self.grants.lock().await.contains(&key)
        {
            return Ok(true);
        }
        let response=self.interact("approval_request",json!({"call_id":call,"tool":tool,"summary":format!("{tool} {args}"),"risk":if matches!(tool,"apply_patch"|"move_file"|"delete_file"|"edit_restore"){"write"}else{"command"},"diff":diff})).await?;
        let approved = response["approved"] == true;
        if approved
            && response["scope"] == "run"
            && self.request.permission_mode != Permission::FullAccess
        {
            self.grants.lock().await.insert(key);
        }
        self.emit(json!({"kind":"approval_resolved","call_id":call,"approved":approved}))?;
        Ok(approved)
    }
}

/// RMCP can drop a callback on server cancellation/EOF. Never leave a live UI route.
struct InteractionCleanup {
    app: Arc<Workbench>,
    id: String,
    rid: String,
    kind: String,
    armed: bool,
}
impl InteractionCleanup {
    async fn finish(&mut self, status: &str, response: Option<&Value>) -> Result<()> {
        self.app.runtime.interactions.lock().await.remove(&self.id);
        let mut saved = false;
        for _ in 0..4 {
            let prior = self
                .app
                .store
                .entity("interaction", &self.id)?
                .ok_or_else(|| anyhow::anyhow!("交互记录缺失"))?;
            let mut next = prior.clone();
            next["status"] = json!(status);
            next["closed_at"] = json!(crate::types::now());
            if let Some(response) = response {
                next["response"] = response.clone();
            }
            if self
                .app
                .store
                .compare_and_put("interaction", &self.id, &prior, &next)?
            {
                saved = true;
                break;
            }
        }
        ensure!(saved, "交互记录并发更新未完成");
        self.app.store.waiting(&self.rid, false)?;
        if self.kind == "mcp_elicitation"
            && self.app.store.run(&self.rid)?["status"]
                .as_str()
                .is_some_and(|s| matches!(s, "running" | "waiting"))
        {
            let event = self.app.store.event(
                &self.rid,
                json!({"kind":"mcp_elicitation_resolved","elicitation_id":self.id,"status":status}),
            )?;
            self.app.runtime.events.publish_run_event(&self.rid, event);
        }
        self.armed = false;
        Ok(())
    }
}
impl Drop for InteractionCleanup {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let mut cleanup = Self {
                app: self.app.clone(),
                id: self.id.clone(),
                rid: self.rid.clone(),
                kind: self.kind.clone(),
                armed: false,
            };
            runtime.spawn(async move {
                let _ = cleanup.finish("interrupted", None).await;
            });
        }
    }
}

impl Workbench {
    pub async fn start_run(
        self: &Arc<Self>,
        mut request: RunRequest,
        parent: Option<&str>,
    ) -> Result<String> {
        let configuration_guard = self.configuration_gate.acquire().await?;
        request.validate()?;
        ensure!(
            self.store
                .entity("deleted_thread", &request.thread_id)?
                .is_none(),
            "聊天已永久删除，不存在可恢复的会话"
        );
        crate::mcp_apps::validate_run(self, &request)?;
        let fingerprint = crate::types::sha(&serde_json::to_vec(&request)?);
        if let Some(key) = &request.client_request_id
            && let Some(saved) = self.store.entity("run_request", key)?
        {
            ensure!(
                saved["fingerprint"] == fingerprint,
                "相同请求标识的内容不一致"
            );
            return Ok(saved["run_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("运行记录无效"))?
                .into());
        }
        #[cfg(feature = "app-server")]
        app_server::workflows::ensure_ready(self, &request.thread_id)?;
        if let Some(explicit) = parent
            && self
                .store
                .entity("thread_history", &request.thread_id)?
                .is_some()
        {
            ensure!(
                self.store
                    .visible_run_ids(&request.thread_id)?
                    .iter()
                    .any(|rid| rid == explicit),
                "该运行已不在当前上下文；可查看原证据，请发送新的明确任务"
            );
        }
        #[cfg(feature = "app-server")]
        let workflow_parent = app_server::workflows::parent(self, &request.thread_id)?;
        #[cfg(not(feature = "app-server"))]
        let workflow_parent: Option<String> = None;
        let continuation = if parent.is_none() {
            self.store
                .runs(Some(&request.thread_id))?
                .first()
                .filter(|r| {
                    matches!(
                        r["status"].as_str(),
                        Some("interrupted" | "cancelled" | "paused" | "failed" | "needs_attention")
                    )
                })
                .and_then(|r| r["id"].as_str().map(str::to_string))
        } else {
            None
        };
        let parent = parent
            .or(continuation.as_deref())
            .or(workflow_parent.as_deref());
        let model = self.model.lock().await.select(request.model.as_deref())?;
        #[cfg(feature = "app-server")]
        if matches!(request.operation, Some(crate::types::RunOperation::Compact)) {
            app_server::workflows::validate_compaction(self, &request.thread_id).await?;
        }
        ensure!(model.configured(), "请先设置模型提供商");
        #[cfg(feature = "app-server")]
        self.memory_worker.stop("前台开始运行").await?;
        let project = self
            .store
            .entity("project", &request.workspace_id)?
            .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
        ensure!(project["closed"] != true, "项目已关闭");
        if project["projectless"] == true {
            ensure!(
                request.permission_mode != Permission::FullAccess
                    && request.isolation != "worktree",
                "无项目聊天仅使用私有草稿目录，不支持全盘权限或Git工作树；请显式打开项目"
            );
        }
        let source = PathBuf::from(
            project["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("项目目录无效"))?,
        )
        .canonicalize()?;
        if let Some(expected) = request.expected_project_fingerprint.as_deref() {
            let reviewed = crate::workspace::Scope::resolve(
                self,
                &request.workspace_id,
                if self.store.entity("thread", &request.thread_id)?.is_some() {
                    &request.thread_id
                } else {
                    ""
                },
            )?;
            ensure!(
                crate::workspace::project_roots::fingerprint(
                    self,
                    &request.workspace_id,
                    &reviewed.root
                )? == expected,
                "项目目录授权或身份与审核时不一致，请重新核对语音或任务目标"
            );
        }
        if let Some(expected) = request.expected_workspace.as_deref() {
            let reviewed =
                crate::workspace::Scope::resolve(self, &request.workspace_id, &request.thread_id)?;
            ensure!(
                reviewed.root == std::path::Path::new(expected),
                "工作目录与审核时不一致，请重新核对语音或任务目标"
            );
        }
        if let Some(thread) = self.store.entity("thread", &request.thread_id)? {
            ensure!(
                thread["role"].is_null() && thread["archived"] != true,
                "请恢复主聊天后启动任务"
            );
            ensure!(
                thread["workspace_id"] == request.workspace_id
                    && thread["isolation"].as_str().unwrap_or("shared")
                        == if request.isolation.is_empty() {
                            "shared"
                        } else {
                            &request.isolation
                        },
                "会话已绑定其他项目或隔离模式"
            );
        }
        let mut root = source.clone();
        crate::workspace::environments::ensure_ready(self, &request.workspace_id)?;
        if request.isolation == "worktree" {
            let key = format!("{}:{}", request.workspace_id, request.thread_id);
            let fresh = self.store.entity("worktree_binding", &key)?.is_none();
            root = crate::worktrees::ensure_binding(self, &source, &key).await?;
            if fresh {
                crate::workspace::environments::auto_initialize(
                    self.clone(),
                    &request.workspace_id,
                    &request.thread_id,
                    &root,
                )
                .await?;
            }
        }
        if request.permission_mode != Permission::ReadOnly {
            let requested_roots =
                crate::workspace::project_roots::scoped(self, &request.workspace_id, &root)?;
            ensure!(
                !self.runtime.active.lock().await.values().any(|other| other
                    .request
                    .permission_mode
                    != Permission::ReadOnly
                    && crate::workspace::project_roots::scoped(
                        self,
                        &other.request.workspace_id,
                        &other.root
                    )
                    .map_or(true, |folders| folders.iter().any(|a| {
                        requested_roots
                            .iter()
                            .any(|b| crate::workspace::paths_overlap(&a.path, &b.path))
                    }))),
                "同一目录已有写入任务，请使用独立 worktree 或只读模式并行执行"
            );
        }
        {
            crate::drafts::ensure_clean(
                self,
                &crate::workspace::Scope {
                    project: request.workspace_id.clone(),
                    thread: request.thread_id.clone(),
                    root: root.clone(),
                },
            )?;
        }
        request.workspace = root.to_string_lossy().into();
        request.workspace_source = source.to_string_lossy().into();
        crate::attachments::for_run(self, &request, &request.attachments, model.supports_images)?;
        let mut progress = Progress::default();
        if let Some(parent) = parent {
            let prior = self.store.run(parent)?;
            if let Some(saved) = prior["runtime_snapshot"]["acceptance"].as_array() {
                request.acceptance = saved.clone();
            }
            if prior["request"]["review"] == true
                || self.store.entity("review_enabled", parent)? == Some(json!(true))
            {
                request.review = true;
            }
            if let Ok(saved) =
                serde_json::from_value::<Progress>(prior["runtime_snapshot"]["progress"].clone())
            {
                progress = saved;
                progress.round = 0;
                progress.stalled_rounds = 0;
                progress.round_has_tools = false;
                progress.round_has_progress = false;
                progress.passed_checks.clear();
                progress.delivery_check = None;
                progress.office_delivery = false;
                progress.verification_script = None;
                progress.changed_after_delivery_check = false;
                crate::deliveries::legacy_command_checks::on_resume(
                    self,
                    &mut progress,
                    parent,
                    &prior,
                )?;
            }
            for call in self.store.calls(parent)? {
                if call["phase"] == "executing"
                    && !crate::tools::read_only(call["name"].as_str().unwrap_or(""))
                {
                    progress.unknown.insert(format!(
                        "{}:{}",
                        call["name"].as_str().unwrap_or(""),
                        call["call_id"].as_str().unwrap_or("")
                    ));
                }
            }
        }
        crate::mcp_apps::apply_reviewed(self, &request, &mut progress)?;
        let budget = Arc::new(std::sync::Mutex::new(Budget {
            limit: request.budget_tokens,
            ..Default::default()
        }));
        let mut capabilities = crate::integrations::snapshot(self, &request.workspace_id).await?;
        let memory_binding = crate::local_memory::binding(self, &request.thread_id)?;
        let memory = crate::local_memory::effective(self, &memory_binding)?;
        crate::local_memory::read_home(self, &memory)?;
        capabilities["local_memory"] = serde_json::to_value(memory)?;
        capabilities["app_context"] =
            crate::mcp_apps::context::snapshot(self, &request.workspace_id, &request.thread_id)?;
        capabilities["profiles"] = self
            .store
            .entity("config", "profiles")?
            .unwrap_or(json!({}));
        let cancel = CancellationToken::new();
        let rid = self
            .store
            .create_run_idempotent(&request, parent, Some(&fingerprint))?;
        if let Some((app_id, action_id, fingerprint)) =
            crate::mcp_apps::action_binding(&request.operation)
        {
            self.store.put("mcp_app_action",action_id,json!({"id":action_id,"app_id":app_id,"run_id":rid,"status":"running","fingerprint":fingerprint,"created_at":crate::types::now()}))?;
        }
        self.store.put(
            "local_memory_binding",
            &request.thread_id,
            serde_json::to_value(memory_binding)?,
        )?;
        self.store
            .put("run_capabilities", &rid, capabilities.clone())?;
        if self.store.entity("thread", &request.thread_id)?.is_none() {
            self.store.put("thread",&request.thread_id,json!({"id":request.thread_id,"title":if request.prompt.trim().is_empty(){"附件".to_owned()}else{request.prompt.chars().take(40).collect::<String>()},"workspace_id":request.workspace_id,"isolation":if request.isolation.is_empty(){"shared"}else{&request.isolation},"created_at":crate::types::now(),"updated_at":crate::types::now(),"pinned":false,"archived":false}))?;
        }
        let mut thread = self
            .store
            .entity("thread", &request.thread_id)?
            .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
        if thread["pending_title"] == true {
            thread["title"] = json!(request.prompt.chars().take(40).collect::<String>());
            thread["pending_title"] = json!(false);
        }
        thread["updated_at"] = json!(crate::types::now());
        self.store.put("thread", &request.thread_id, thread)?;
        let ctx = Arc::new(RunContext {
            #[cfg(feature = "app-server")]
            control: Mutex::new(None),
            app: Arc::clone(self),
            rid: rid.clone(),
            agent_id: None,
            criteria: Arc::new(Mutex::new(request.acceptance.clone())),
            request,
            root,
            cancel: cancel.clone(),
            run_cancel: cancel,
            started: Instant::now(),
            progress: Arc::new(Mutex::new(progress)),
            observed: Arc::new(Mutex::new(HashMap::new())),
            mutations: Arc::new(Mutex::new(())),
            grants: Arc::new(Mutex::new(HashSet::new())),
            model,
            budget,
            limit_reason: Arc::new(Mutex::new(None)),
            used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            capabilities,
        });
        ctx.emit(json!({"kind":"run_started","thread_id":ctx.request.thread_id,"permission_mode":ctx.request.permission_mode,"execution_mode":ctx.request.execution_mode,"workspace":ctx.root}))?;
        self.runtime
            .active
            .lock()
            .await
            .insert(rid.clone(), ctx.clone());
        drop(configuration_guard);
        let run_span = tracing::info_span!(
            "run_lifecycle",
            run_id = %ctx.rid,
            thread_id = %ctx.request.thread_id,
            workspace_id = %ctx.request.workspace_id
        );
        tracing::info!(
            parent: &run_span,
            execution_mode = ?ctx.request.execution_mode,
            permission_mode = ?ctx.request.permission_mode,
            "starting workbench run"
        );
        tokio::spawn(tracing::Instrument::instrument(
            async move {
                let timer_ctx = ctx.clone();
                let timer = tokio::spawn(async move {
                    timer_ctx.time_limit_reached().await;
                    *timer_ctx.limit_reason.lock().await = Some("运行时间预算已用完".into());
                    timer_ctx.cancel.cancel();
                });
                let result = async {
                    crate::deliveries::begin(&ctx).await?;
                    run(ctx.clone()).await
                }
                .await;
                crate::plugin_hooks::models::settle(&ctx, result.is_err()).await;
                if result.is_err()
                    && let Err(error) = crate::plugin_hooks::asynchronous::close(&ctx, true).await
                {
                    let _ = ctx.emit(
                        json!({"kind":"error","message":format!("后台检查收束失败：{error}")}),
                    );
                }
                let _ = crate::mcp_apps::finish_action(&ctx).await;
                timer.abort();
                ctx.app.runtime.node_repl.shutdown_run(&ctx.rid).await;
                ctx.app.computer.release(&ctx.rid).await;
                let mut browser_preserved = false;
                if ctx.cancel.is_cancelled() {
                    ctx.app.browser.cancel(&ctx.rid).await;
                } else if result.is_err() {
                    browser_preserved = ctx.app.browser.finish(&ctx.rid).await;
                }
                if let Err(error) = result {
                    let reason = ctx.limit_reason.lock().await.clone();
                    let cancelled = ctx.cancel.is_cancelled();
                    let text = reason.clone().unwrap_or_else(|| {
                        if cancelled {
                            "任务已取消".to_string()
                        } else {
                            let raw = error.to_string();
                            let message = serde_json::from_str::<Value>(&raw)
                                .ok()
                                .and_then(|value| {
                                    value["detail"]
                                        .as_str()
                                        .or(value["error"]["message"].as_str())
                                        .or(value["message"].as_str())
                                        .map(str::to_string)
                                })
                                .unwrap_or(raw);
                            format!(
                                "运行失败：{message}{}",
                                if browser_preserved {
                                    "\n\n浏览器页面已保留，可在右侧人工接管或继续任务。"
                                } else {
                                    ""
                                }
                            )
                        }
                    });
                    let status = if reason.is_some() || text.contains("预算") {
                        "paused"
                    } else if cancelled {
                        "cancelled"
                    } else {
                        "failed"
                    };
                    let _ = ctx.checkpoint().await;
                    let _ = finalize_with_delivery(
                        &ctx,
                        status,
                        &text,
                        json!({"thread_id":ctx.request.thread_id,"stop_reason":text}),
                    )
                    .await;
                }
                let _ = crate::messaging::finished(&ctx).await;
                ctx.app.runtime.permissions.finish_turn(&ctx.rid);
                ctx.app.runtime.active.lock().await.remove(&ctx.rid);
                ctx.app
                    .runtime
                    .hook_tasks
                    .lock()
                    .await
                    .closed
                    .remove(&ctx.rid);
                ctx.app.runtime.events.close_run(&ctx.rid);
                tracing::info!(
                    elapsed_ms = ctx.started.elapsed().as_millis() as u64,
                    "workbench run lifecycle finished"
                );
            },
            run_span,
        ));
        Ok(rid)
    }
    pub async fn cancel_run(&self, rid: &str) -> Result<()> {
        let ctx = self.runtime.active.lock().await.get(rid).cloned();
        if let Some(ctx) = ctx {
            if let Ok(mut budget) = ctx.budget.lock() {
                budget.user_cancelled = true;
            }
            ctx.cancel.cancel();
            self.browser.cancel(rid).await;
        }
        for job in self.runtime.jobs.lock().await.values() {
            if job.ctx.rid == rid {
                job.cancel.cancel();
            }
        }
        for _ in 0..100 {
            if !self.runtime.active.lock().await.contains_key(rid) {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        anyhow::bail!("取消已请求，执行尚未收束")
    }
    pub async fn resume_run(self: &Arc<Self>, rid: &str, budget: Option<u64>) -> Result<String> {
        let prior = self.store.run(rid)?;
        ensure!(
            prior["runtime_snapshot"]["schema_version"].is_null()
                || prior["runtime_snapshot"]["schema_version"] == 1,
            "未知恢复快照版本，拒绝继续"
        );
        ensure!(
            !matches!(prior["status"].as_str(), Some("running" | "waiting")),
            "任务仍在运行"
        );
        let mut request: RunRequest = serde_json::from_value(prior["request"].clone())?;
        if prior["status"] == "completed" {
            return Ok(rid.into());
        }
        request.prompt = format!(
            "继续当前任务，先核对未知副作用，不能盲目重放。\n任务目标：{}",
            request.prompt
        );
        request.budget_tokens = budget;
        request.client_request_id = None;
        ensure!(
            request.operation.is_none(),
            "上下文维护结果未确认，禁止恢复重放；请核对操作记录"
        );
        if request.permission_mode == Permission::FullAccess {
            request.permission_mode = Permission::WorkspaceWrite;
            request.full_access_approved = false;
        }
        self.start_run(request, Some(rid)).await
    }
}

async fn run(ctx: Arc<RunContext>) -> Result<()> {
    #[cfg(feature = "app-server")]
    let mut text = if matches!(
        ctx.request.operation,
        Some(crate::types::RunOperation::McpAppContext { .. })
    ) {
        crate::mcp_apps::context::execute(ctx.clone()).await?
    } else if matches!(
        ctx.request.operation,
        Some(crate::types::RunOperation::McpApp { .. })
    ) {
        crate::mcp_apps::execute(ctx.clone()).await?
    } else {
        app_server::run(ctx.clone(), None).await?
    };
    #[cfg(not(feature = "app-server"))]
    let text = missing_kernel().await?;
    crate::plugin_hooks::asynchronous::settle(&ctx, false).await?;
    ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    if crate::mcp_apps::action_binding(&ctx.request.operation).is_some() {
        crate::plugin_hooks::asynchronous::close(&ctx, false).await?;
        ctx.checkpoint().await?;
        ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
        let status = if ctx.progress.lock().await.blocked() {
            "needs_attention"
        } else {
            "completed"
        };
        finalize_with_delivery(
            &ctx,
            status,
            &text,
            json!({"thread_id":ctx.request.thread_id,"operation":"mcp_app"}),
        )
        .await?;
        return Ok(());
    }
    #[cfg(feature = "app-server")]
    if let Some(feedback) = delivery_followup::feedback(&ctx).await {
        ctx.emit(
            json!({"kind":"delivery_verification_requested","message":"正在补充最终代码验收"}),
        )?;
        text = app_server::run(ctx.clone(), Some(feedback)).await?;
        crate::plugin_hooks::asynchronous::settle(&ctx, false).await?;
        ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    }
    let progress = ctx.progress.lock().await.clone();
    let mut verification = acceptance(
        &ctx.root,
        &ctx.app.data,
        &ctx.criteria.lock().await,
        &progress,
    );
    if ctx.request.review || ctx.app.store.entity("review_enabled", &ctx.rid)? == Some(json!(true))
    {
        for attempt in 0..2 {
            let review = match crate::gateway::review(ctx.clone(), &verification, &text).await {
                Ok(v) => v,
                Err(e) => json!({"verdict":"unverified","feedback":e.to_string()}),
            };
            verification["review"] = review.clone();
            if review["verdict"] != "needs_revision"
                || attempt == 1
                || ctx.request.operation.is_some()
            {
                break;
            }
            #[cfg(feature = "app-server")]
            {
                text = app_server::run(
                    ctx.clone(),
                    Some(format!(
                        "独立审查要求修订，不扩大授权：{}",
                        review["feedback"]
                    )),
                )
                .await?;
                crate::plugin_hooks::asynchronous::settle(&ctx, false).await?;
                let criteria = ctx.criteria.lock().await.clone();
                let progress = ctx.progress.lock().await.clone();
                verification = acceptance(&ctx.root, &ctx.app.data, &criteria, &progress);
            }
        }
    }
    #[cfg(feature = "app-server")]
    let stop_checked = if ctx.request.operation.is_none() {
        let stopped = crate::plugin_hooks::lifecycle::finish(&ctx, text.clone()).await?;
        text = stopped.text;
        stopped.checked
    } else {
        false
    };
    #[cfg(not(feature = "app-server"))]
    let stop_checked = false;
    let async_checked = crate::plugin_hooks::asynchronous::close(&ctx, false).await?;
    ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    if stop_checked || async_checked {
        let criteria = ctx.criteria.lock().await.clone();
        let progress = ctx.progress.lock().await.clone();
        verification = acceptance(&ctx.root, &ctx.app.data, &criteria, &progress);
        if ctx.request.review
            || ctx.app.store.entity("review_enabled", &ctx.rid)? == Some(json!(true))
        {
            verification["review"] = crate::gateway::review(ctx.clone(), &verification, &text)
                .await
                .unwrap_or_else(|e| json!({"verdict":"unverified","feedback":e.to_string()}));
        }
    }
    let progress = ctx.progress.lock().await.clone();
    let status = status_before_delivery(&ctx, &progress, &verification)?;
    let mut usage = ctx.app.store.run(&ctx.rid)?["usage"].clone();
    if let Ok(budget) = ctx.budget.lock() {
        usage["budget_used_tokens"] = json!(budget.used);
    }
    ctx.app.store.usage(&ctx.rid, &usage)?;
    ctx.checkpoint().await?;
    ensure!(!ctx.cancel.is_cancelled(), "任务已取消");
    finalize_with_delivery(&ctx,status,&text,json!({"verification":verification,"checks":progress.passed_checks,"thread_id":ctx.request.thread_id,"elapsed_ms":ctx.started.elapsed().as_millis()})).await?;
    Ok(())
}

fn status_before_delivery(
    ctx: &RunContext,
    progress: &Progress,
    verification: &Value,
) -> Result<&'static str> {
    Ok(
        if !progress.unknown.is_empty()
            || unfinished_work(ctx)?
            || matches!(
                verification["status"].as_str(),
                Some("failed" | "unverified")
            )
            || verification
                .get("review")
                .is_some_and(|r| r["verdict"] != "satisfied")
        {
            "needs_attention"
        } else {
            "completed"
        },
    )
}

fn unfinished_work(ctx: &RunContext) -> Result<bool> {
    let todos = ctx
        .app
        .store
        .entity("todo", &ctx.request.thread_id)?
        .unwrap_or(json!({"items":[]}));
    let unfinished = todos["items"]
        .as_array()
        .is_some_and(|items| items.iter().any(|i| i["status"] != "completed"));
    let goal = ctx.app.store.entity("goal", &ctx.request.thread_id)?;
    Ok(unfinished
        || goal
            .as_ref()
            .is_some_and(|g| matches!(g["status"].as_str(), Some("active" | "blocked" | "paused"))))
}

fn budget_can_close(ctx: &RunContext) -> Result<bool> {
    if !ctx
        .budget
        .lock()
        .is_ok_and(|b| b.main_request_denied && !b.user_cancelled)
        || ctx.request.operation.is_some()
        || ctx.request.review
        || unfinished_work(ctx)?
        || ctx.app.store.entity("review_enabled", &ctx.rid)? == Some(json!(true))
        || ctx.capabilities["hooks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|h| h["enabled"] == true && h["trusted"] == true)
    {
        return Ok(false);
    }
    let calls = ctx.app.store.calls(&ctx.rid)?;
    Ok(calls.iter().all(|c| {
        c["phase"] == "finished"
            && c["arguments"]["run_in_background"] != true
            && c["result"]["_approval_required"] != true
            && matches!(
                c["name"].as_str(),
                Some(
                    "run_code"
                        | "run_js"
                        | "list_files"
                        | "read_file"
                        | "glob"
                        | "grep"
                        | "search_files"
                        | "artifact_open"
                        | "artifact_edit"
                        | "create_presentation"
                        | "apply_patch"
                        | "move_file"
                        | "delete_file"
                        | "run_command"
                        | "run_tests"
                        | "run_diagnostics"
                        | "set_acceptance"
                        | "todo_read"
                        | "todo_write"
                        | "update_plan"
                        | "git_status"
                        | "git_diff"
                        | "git_log"
                        | "read_run_evidence"
                        | "skill"
                )
            )
    }) && !ctx
        .app
        .store
        .entities("user_input")?
        .iter()
        .any(|i| i["base_run_id"] == ctx.rid && i["mode"] != "queue" && i["status"] != "rejected"))
}
pub(super) fn unresolved_required<'a>(progress: &'a Progress, delivery: &Value) -> Vec<&'a str> {
    let complete = delivery["verification"]["covers_changes"] == true;
    let recovered = delivery["verification"]["superseded_failures"].as_array();
    progress
        .failures
        .difference(&progress.probe_failures)
        .map(String::as_str)
        .filter(|key| !complete || !recovered.is_some_and(|rows| rows.iter().any(|v| v == *key)))
        .collect()
}

async fn finalize_with_delivery(
    ctx: &Arc<RunContext>,
    status: &str,
    text: &str,
    mut event: Value,
) -> Result<Value> {
    let mut delivery = crate::deliveries::finish(ctx).await;
    let progress = ctx.progress.lock().await.clone();
    if delivery["verification"]["source"] == "tool"
        && json!(progress.delivery_check) != delivery["verification"]["versions"]
    {
        delivery["verification"]["status"] = json!("unverified");
        delivery["verification"]["covers_changes"] = json!(false);
        ctx.app
            .store
            .put("run_delivery", &ctx.rid, delivery.clone())?;
    }
    let complete_scope = delivery["verification"]["covers_changes"] == true;
    let required_failures = unresolved_required(&progress, &delivery).len();
    let mut status = status;
    let mut text = text.to_owned();
    if status == "completed"
        && (required_failures > 0
            || ((progress.blocked() || progress.changed_after_delivery_check) && !complete_scope)
            || (progress.delivery_check.is_some()
                && delivery["verification"]["status"] != "verified"))
    {
        status = "needs_attention";
        if complete_scope && required_failures > 0 {
            text.push_str(&format!("\n\n交付文件的校验已通过。另有 {required_failures} 项检查或操作仍未通过，请在运行记录中核对。"));
        } else {
            text.push_str(if required_failures > 0 {
                "\n\n尚有未通过的检查或操作，请核对运行记录。"
            } else if progress.delivery_check.is_some()
                && delivery["verification"]["status"] != "verified"
            {
                "\n\n交付文件的最终校验未通过或版本已改变，需要重新校验。"
            } else {
                "\n\n现有交付校验未覆盖本轮的全部文件变更或待核对操作。"
            });
        }
    }
    if status == "paused"
        && text == crate::gateway::MODEL_BUDGET_EXHAUSTED
        && complete_scope
        && progress.unknown.is_empty()
        && required_failures == 0
        && budget_can_close(ctx).unwrap_or(false)
    {
        let verified = acceptance(
            &ctx.root,
            &ctx.app.data,
            &ctx.criteria.lock().await,
            &progress,
        );
        if matches!(
            verified["status"].as_str(),
            Some("verified" | "not_requested")
        ) {
            status = "completed";
            let paths = delivery["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f["path"].as_str())
                .collect::<Vec<_>>();
            text = format!(
                "已完成并校验交付文件：{}。校验后的模型总结因预算结束。",
                paths.join("、")
            );
            event["verification"] = verified;
        }
    }
    if let Some(mut verification) = event.get("verification").cloned() {
        if delivery["verification"]["status"] == "verified"
            && verification["status"] == "not_requested"
        {
            verification["status"] = json!("verified");
        } else if progress.delivery_check.is_some()
            && delivery["verification"]["status"] != "verified"
            && verification["status"] != "failed"
        {
            verification["status"] = json!("unverified");
        }
        verification["kind"] = json!("verification");
        verification["delivery"] = delivery["verification"].clone();
        ctx.emit(verification.clone())?;
        event["verification"] = verification;
    }
    if event.get("stop_reason").is_some() && status != "completed" {
        let _ = ctx.emit(json!({"kind":"error","message":text}));
    }
    event["files"] = json!(
        delivery["files"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .filter_map(|f| f["path"].as_str())
            .collect::<Vec<_>>()
    );
    event["delivery"] = delivery;
    let terminal = ctx.app.store.finalize(&ctx.rid, status, &text, event)?;
    ctx.app
        .runtime
        .events
        .publish_run_event(&ctx.rid, terminal.clone());
    Ok(terminal)
}
#[cfg(not(feature = "app-server"))]
async fn missing_kernel() -> Result<String> {
    anyhow::bail!("此构建未包含 Codex app-server，请使用默认 app-server 构建")
}

#[cfg(feature = "app-server")]
pub(crate) async fn steer(
    ctx: &Arc<RunContext>,
    text: &str,
    attachments: &[crate::attachments::AttachmentRef],
) -> Result<bool> {
    app_server::steer(ctx, text, attachments).await
}

#[cfg(test)]
mod closure_replay;
