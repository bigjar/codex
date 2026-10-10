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
use tokio::sync::{Mutex, Notify, oneshot};
use tokio_util::sync::CancellationToken;
#[cfg(feature = "embedded")]
mod embedded;

#[derive(Default)]
pub struct Runtime {
    pub active: Mutex<HashMap<String, Arc<RunContext>>>,
    pub interactions: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    pub changed: Notify,
    pub address: Mutex<String>,
    pub jobs: Mutex<HashMap<String, Arc<crate::processes::Job>>>,
}
pub struct RunContext {
    pub app: Arc<Workbench>,
    pub rid: String,
    pub request: RunRequest,
    pub root: PathBuf,
    pub cancel: CancellationToken,
    pub started: Instant,
    pub progress: Mutex<Progress>,
    pub observed: Mutex<HashMap<String, String>>,
    pub grants: Mutex<HashSet<String>>,
    pub criteria: Mutex<Vec<Value>>,
    pub model: crate::config::ModelSettings,
    pub budget: Arc<std::sync::Mutex<Budget>>,
    pub limit_reason: Mutex<Option<String>>,
    pub used_tokens: std::sync::atomic::AtomicU64,
    pub capabilities: Value,
}
#[derive(Default)]
pub struct Budget {
    pub used: u64,
    pub reserved: u64,
    pub limit: Option<u64>,
}
impl RunContext {
    pub fn emit(&self, event: Value) -> Result<Value> {
        let value = self.app.store.event(&self.rid, event)?;
        self.app.runtime.changed.notify_waiters();
        Ok(value)
    }
    pub async fn checkpoint(&self) -> Result<()> {
        let p = self.progress.lock().await.clone();
        self.app.store.snapshot(
            &self.rid,
            &json!({"schema_version":1,"progress":p,"acceptance":*self.criteria.lock().await}),
        )
    }
    pub async fn interact(&self, kind: &str, mut payload: Value) -> Result<Value> {
        let id = crate::types::id(kind);
        let (tx, rx) = oneshot::channel();
        self.app
            .runtime
            .interactions
            .lock()
            .await
            .insert(id.clone(), tx);
        payload["kind"] = json!(if kind == "approval_request" {
            "approval_required"
        } else {
            "user_question_required"
        });
        payload[if kind == "approval_request" {
            "approval_id"
        } else {
            "question_request_id"
        }] = json!(id);
        self.app.store.put(
            "interaction",
            &id,
            json!({"id":id,"run_id":self.rid,"kind":kind,"payload":payload,"status":"pending"}),
        )?;
        self.app.store.waiting(&self.rid, true)?;
        self.emit(payload)?;
        let result = tokio::select! {v=rx=>v.map_err(|_|anyhow::anyhow!("交互已结束")),_=self.cancel.cancelled()=>Err(anyhow::anyhow!("任务已取消"))};
        self.app.runtime.interactions.lock().await.remove(&id);
        self.app.store.waiting(&self.rid, false)?;
        let mut entity = self
            .app
            .store
            .entity("interaction", &id)?
            .unwrap_or(Value::Null);
        entity["status"] = json!(if result.is_ok() {
            "answered"
        } else {
            "interrupted"
        });
        if let Ok(v) = &result {
            entity["response"] = v.clone();
        }
        self.app.store.put("interaction", &id, entity)?;
        result
    }
    pub async fn approve(
        &self,
        tool: &str,
        args: &Value,
        call: &str,
        diff: Option<String>,
    ) -> Result<bool> {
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

impl Workbench {
    pub async fn start_run(
        self: &Arc<Self>,
        mut request: RunRequest,
        parent: Option<&str>,
    ) -> Result<String> {
        let configuration_guard = self.configuration_gate.acquire().await?;
        request.validate()?;
        let continuation = if parent.is_none() && request.role.is_none() {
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
        let parent = parent.or(continuation.as_deref());
        if request.role.is_some() {
            let active = self.runtime.active.lock().await;
            ensure!(
                active
                    .values()
                    .filter(|c| c.request.role.is_some()
                        && c.request.workspace_id == request.workspace_id)
                    .count()
                    < 4,
                "只读子任务并发上限为4"
            );
        }
        let model = self.model.lock().await.clone();
        ensure!(model.configured(), "请先设置模型提供商");
        let project = self
            .store
            .entity("project", &request.workspace_id)?
            .ok_or_else(|| anyhow::anyhow!("项目不存在"))?;
        ensure!(project["closed"] != true, "项目已关闭");
        let source = PathBuf::from(
            project["path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("项目目录无效"))?,
        )
        .canonicalize()?;
        let mut root = source.clone();
        if request.role.is_some() {
            let parent = parent.ok_or_else(|| anyhow::anyhow!("子任务必须绑定主任务"))?;
            let owner = self.store.run(parent)?;
            root = PathBuf::from(owner["request"]["workspace"].as_str().unwrap_or(""));
            ensure!(root.is_dir(), "父任务工作区不存在");
        } else if request.isolation == "worktree" {
            let key = format!("{}:{}", request.workspace_id, request.thread_id);
            if let Some(item) = self.store.entity("worktree_binding", &key)? {
                root = PathBuf::from(item["root"].as_str().unwrap_or(""));
                ensure!(root.is_dir(), "worktree 已不存在");
            } else {
                root = self.data.join("worktrees").join(crate::types::id("tree"));
                std::fs::create_dir_all(
                    root.parent()
                        .ok_or_else(|| anyhow::anyhow!("工作目录路径无效"))?,
                )?;
                let output = tokio::process::Command::new("git")
                    .args([
                        "-c",
                        "core.hooksPath=/dev/null",
                        "-c",
                        "core.fsmonitor=false",
                    ])
                    .args(["worktree", "add", "--detach"])
                    .arg(&root)
                    .arg("HEAD")
                    .current_dir(&source)
                    .output()
                    .await?;
                ensure!(
                    output.status.success(),
                    "创建 worktree 失败：{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let base = crate::worktrees::git(&source, &["rev-parse", "HEAD"], None).await?;
                self.store.put(
                    "worktree_binding",
                    &key,
                    json!({"id":key,"root":root,"source":source,"base":String::from_utf8(base)?.trim(),"status":"active"}),
                )?;
            }
        }
        request.workspace = root.to_string_lossy().into();
        request.workspace_source = source.to_string_lossy().into();
        if let Some(thread) = self.store.entity("thread", &request.thread_id)? {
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
        let mut progress = Progress::default();
        if let Some(parent) = parent.filter(|_| request.role.is_none()) {
            let prior = self.store.run(parent)?;
            if let Some(saved) = prior["runtime_snapshot"]["acceptance"].as_array() {
                request.acceptance = saved.clone();
            }
            if self.store.entity("review_enabled", parent)? == Some(json!(true)) {
                request.review = true;
            }
            if let Ok(saved) =
                serde_json::from_value::<Progress>(prior["runtime_snapshot"]["progress"].clone())
            {
                progress = saved;
                progress.stalled_rounds = 0;
                progress.passed_checks.clear();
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
        let budget = if let Some(parent) = parent.filter(|_| request.role.is_some()) {
            self.runtime
                .active
                .lock()
                .await
                .get(parent)
                .map(|ctx| ctx.budget.clone())
                .ok_or_else(|| anyhow::anyhow!("父任务已经结束"))?
        } else {
            Arc::new(std::sync::Mutex::new(Budget {
                limit: request.budget_tokens,
                ..Default::default()
            }))
        };
        let mut capabilities = crate::integrations::snapshot(self, &request.workspace_id)?;
        capabilities["profiles"] = self
            .store
            .entity("config", "profiles")?
            .unwrap_or(json!({}));
        let cancel = if let Some(parent) = parent.filter(|_| request.role.is_some()) {
            self.runtime
                .active
                .lock()
                .await
                .get(parent)
                .ok_or_else(|| anyhow::anyhow!("父任务已经结束"))?
                .cancel
                .child_token()
        } else {
            CancellationToken::new()
        };
        let rid = self.store.create_run(&request, parent)?;
        self.store
            .put("run_capabilities", &rid, capabilities.clone())?;
        if self.store.entity("thread", &request.thread_id)?.is_none() {
            self.store.put("thread",&request.thread_id,json!({"id":request.thread_id,"title":request.prompt.chars().take(40).collect::<String>(),"workspace_id":request.workspace_id,"isolation":if request.isolation.is_empty(){"shared"}else{&request.isolation},"created_at":crate::types::now(),"updated_at":crate::types::now(),"pinned":false,"archived":false}))?;
        }
        if let Some(role) = &request.role {
            let mut thread = self
                .store
                .entity("thread", &request.thread_id)?
                .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
            thread["role"] = json!(role);
            self.store.put("thread", &request.thread_id, thread)?;
        }
        let mut thread = self
            .store
            .entity("thread", &request.thread_id)?
            .ok_or_else(|| anyhow::anyhow!("会话不存在"))?;
        thread["updated_at"] = json!(crate::types::now());
        self.store.put("thread", &request.thread_id, thread)?;
        let ctx = Arc::new(RunContext {
            app: Arc::clone(self),
            rid: rid.clone(),
            criteria: Mutex::new(request.acceptance.clone()),
            request,
            root,
            cancel,
            started: Instant::now(),
            progress: Mutex::new(progress),
            observed: Mutex::new(HashMap::new()),
            grants: Mutex::new(HashSet::new()),
            model,
            budget,
            limit_reason: Mutex::new(None),
            used_tokens: std::sync::atomic::AtomicU64::new(0),
            capabilities,
        });
        ctx.emit(json!({"kind":"run_started","thread_id":ctx.request.thread_id,"permission_mode":ctx.request.permission_mode,"execution_mode":ctx.request.execution_mode,"workspace":ctx.root}))?;
        self.runtime
            .active
            .lock()
            .await
            .insert(rid.clone(), ctx.clone());
        drop(configuration_guard);
        tokio::spawn(async move {
            let timer_ctx = ctx.clone();
            let timer = tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(
                    timer_ctx.request.budget_seconds,
                ))
                .await;
                *timer_ctx.limit_reason.lock().await = Some("运行时间预算已用完".into());
                timer_ctx.cancel.cancel();
            });
            let result = run(ctx.clone()).await;
            timer.abort();
            if let Err(error) = result {
                let reason = ctx.limit_reason.lock().await.clone();
                let cancelled = ctx.cancel.is_cancelled();
                let text = reason.clone().unwrap_or_else(|| {
                    if cancelled {
                        "任务已取消".to_string()
                    } else {
                        format!("运行失败：{error}")
                    }
                });
                let status = if reason.is_some() || text.contains("预算") {
                    "paused"
                } else if cancelled {
                    "cancelled"
                } else {
                    "failed"
                };
                let _ = ctx.emit(json!({"kind":"error","message":text}));
                let _ = ctx.checkpoint().await;
                let _ = ctx.app.store.finalize(
                    &ctx.rid,
                    status,
                    &text,
                    json!({"thread_id":ctx.request.thread_id}),
                );
            }
            ctx.app.runtime.active.lock().await.remove(&ctx.rid);
            ctx.app.runtime.changed.notify_waiters();
        });
        Ok(rid)
    }
    pub async fn cancel_run(&self, rid: &str) -> Result<()> {
        if let Some(ctx) = self.runtime.active.lock().await.get(rid).cloned() {
            ctx.cancel.cancel();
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
        if request.permission_mode == Permission::FullAccess {
            request.permission_mode = Permission::WorkspaceWrite;
            request.full_access_approved = false;
        }
        self.start_run(request, Some(rid)).await
    }
}

async fn run(ctx: Arc<RunContext>) -> Result<()> {
    #[cfg(feature = "embedded")]
    let mut text = embedded::run(ctx.clone(), None).await?;
    #[cfg(not(feature = "embedded"))]
    let text = missing_kernel().await?;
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
            if review["verdict"] != "needs_revision" || attempt == 1 {
                break;
            }
            #[cfg(feature = "embedded")]
            {
                text = embedded::run(
                    ctx.clone(),
                    Some(format!(
                        "独立审查要求修订，不扩大授权：{}",
                        review["feedback"]
                    )),
                )
                .await?;
                let criteria = ctx.criteria.lock().await.clone();
                let progress = ctx.progress.lock().await.clone();
                verification = acceptance(&ctx.root, &ctx.app.data, &criteria, &progress);
            }
        }
    }
    let todos = ctx
        .app
        .store
        .entity("todo", &ctx.request.thread_id)?
        .unwrap_or(json!({"items":[]}));
    let unfinished = todos["items"]
        .as_array()
        .is_some_and(|items| items.iter().any(|i| i["status"] != "completed"));
    let progress = ctx.progress.lock().await.clone();
    let goal = ctx.app.store.entity("goal", &ctx.request.thread_id)?;
    let status = if progress.blocked()
        || unfinished
        || goal
            .as_ref()
            .is_some_and(|g| matches!(g["status"].as_str(), Some("active" | "blocked" | "paused")))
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
    };
    ctx.emit(json!({"kind":"verification","status":verification["status"],"criteria":verification["criteria"],"review":verification["review"]}))?;
    let mut usage = ctx.app.store.run(&ctx.rid)?["usage"].clone();
    if let Ok(budget) = ctx.budget.lock() {
        usage["budget_used_tokens"] = json!(budget.used);
    }
    ctx.app.store.usage(&ctx.rid, &usage)?;
    ctx.checkpoint().await?;
    ctx.app.store.finalize(&ctx.rid,status,&text,json!({"files":progress.files,"checks":progress.passed_checks,"thread_id":ctx.request.thread_id,"elapsed_ms":ctx.started.elapsed().as_millis(),"run_trace":{"events":ctx.app.store.events(&ctx.rid,-1)?,"notes":[],"tools":[],"outputs":[]}}))?;
    ctx.app.runtime.changed.notify_waiters();
    Ok(())
}
#[cfg(not(feature = "embedded"))]
async fn missing_kernel() -> Result<String> {
    anyhow::bail!("此构建未包含 Codex 内核，请使用默认 embedded 构建")
}
