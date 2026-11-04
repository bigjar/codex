//! Explicit product workflows over official history and checkout operations.
//! A context rewind never undoes filesystem effects or deletes run evidence.
use super::sessions::{self, Connection};
use crate::{Workbench, policy::Progress, workspace::Scope};
use anyhow::{Result, ensure};
use codex_app_server_protocol::{ClientRequest, RequestId, ThreadForkParams, ThreadForkResponse};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
pub(crate) mod remote;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    isolation: String,
    #[serde(default)]
    before_run_id: Option<String>,
    #[serde(default)]
    transfer_changes: bool,
}

pub(crate) fn ensure_ready(app: &Workbench, id: &str) -> Result<()> {
    if let Some(lock) = app.store.entity("remote_handoff_lock", id)? {
        ensure!(
            lock["status"] == "completed",
            "跨主机交接结果尚未确认，请先核对操作 {}",
            lock["operation_id"]
        );
    }
    if let Some(lock) = app.store.entity("workflow_lock", id)? {
        ensure!(
            lock["status"] == "completed",
            "会话工作流结果未确认，禁止启动或重放；请核对操作记录 {}",
            lock["operation_id"]
        );
    }
    Ok(())
}

pub(crate) fn parent(app: &Workbench, id: &str) -> Result<Option<String>> {
    let Some(saved) = app.store.entity("workflow_parent", id)? else {
        return Ok(None);
    };
    let latest = app.store.runs(Some(id))?.into_iter().next();
    if latest
        .as_ref()
        .map(|r| r["id"].clone())
        .unwrap_or(Value::Null)
        == saved["since_run_id"]
    {
        return Ok(saved["run_id"].as_str().map(str::to_owned));
    }
    Ok(None)
}

pub(crate) fn options(app: &Workbench, id: &str, latest: Option<&Value>) -> Result<Value> {
    let Some(saved) = app.store.entity("workflow_options", id)? else {
        return Ok(latest
            .map(|run| run["request"].clone())
            .unwrap_or(Value::Null));
    };
    let mut options = latest
        .map(|run| run["request"].clone())
        .unwrap_or_else(|| saved.clone());
    // Older audit requests keep their original cwd. Only the current UI binding moves.
    for field in [
        "thread_id",
        "workspace_id",
        "workspace",
        "workspace_source",
        "isolation",
    ] {
        options[field] = saved[field].clone();
    }
    if let Some(permission) = saved["permission_mode"].as_str()
        && saved
            .get("permission_reset_after_run_id")
            .is_some_and(|after| *after == latest.map(|r| r["id"].clone()).unwrap_or(Value::Null))
    {
        options["permission_mode"] = json!(permission);
    }
    if let Some(options) = options.as_object_mut() {
        options.remove("permission_reset_after_run_id");
    }
    options["full_access_approved"] = json!(false);
    Ok(options)
}

pub(super) async fn idle(
    app: &Workbench,
    id: &str,
    scope: &Scope,
    source: &std::path::Path,
) -> Result<()> {
    ensure_ready(app, id)?;
    ensure!(
        !app.store
            .active_runs()?
            .iter()
            .any(|run| run["thread_id"] == id),
        "聊天正在运行或等待输入"
    );
    let active: Vec<_> = app.runtime.active.lock().await.values().cloned().collect();
    ensure!(
        !active
            .iter()
            .any(|ctx| ctx.request.thread_id == id || ctx.root == scope.root || ctx.root == source),
        "相关工作区仍在运行或收尾"
    );
    let jobs: Vec<_> = app.runtime.jobs.lock().await.values().cloned().collect();
    for job in jobs {
        if job.ctx.root == scope.root || job.ctx.root == source {
            ensure!(
                job.result.lock().await.is_some(),
                "相关工作区仍有后台命令或服务，请先停止"
            );
        }
    }
    ensure!(
        !app.terminals.has_root(&scope.root).await && !app.terminals.has_root(source).await,
        "请先结束相关工作目录的交互终端"
    );
    crate::drafts::ensure_clean(app, scope)?;
    ensure!(
        !app.store
            .entities("user_input")?
            .iter()
            .any(|input| input["thread_id"] == id
                && matches!(
                    input["status"].as_str(),
                    Some("pending" | "delivering" | "sending" | "sent" | "unknown")
                )),
        "聊天还有待处理或未确认的补充输入"
    );
    Ok(())
}

fn latest(app: &Workbench, id: &str) -> Result<Option<Value>> {
    if let Some(run) = app.store.runs(Some(id))?.into_iter().next() {
        return Ok(Some(run));
    }
    parent(app, id)?.map(|rid| app.store.run(&rid)).transpose()
}

pub(super) fn safe_progress(app: &Workbench, prior: Option<&Value>) -> Result<()> {
    if let Some(prior) = prior {
        let progress: Progress = if prior["runtime_snapshot"]["progress"].is_null() {
            Progress::default()
        } else {
            serde_json::from_value(prior["runtime_snapshot"]["progress"].clone())?
        };
        ensure!(
            progress.unknown.is_empty(),
            "存在未知副作用，先在原聊天核对现场，禁止通过分叉或回退绕过"
        );
        for call in app.store.calls(prior["id"].as_str().unwrap_or(""))? {
            if (call["phase"] == "executing"
                && !crate::tools::read_only(call["name"].as_str().unwrap_or("")))
                || call["result"]["outcome_unknown"] == true
            {
                let key = format!(
                    "{}:{}",
                    prior["id"].as_str().unwrap_or(""),
                    call["call_id"].as_str().unwrap_or("")
                );
                ensure!(
                    app.store.entity("resolution", &key)?.is_some(),
                    "调用结果尚未核对，禁止切换会话上下文"
                );
            }
        }
    }
    Ok(())
}

pub(crate) async fn validate_compaction(app: &Workbench, id: &str) -> Result<()> {
    let thread = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("请先建立官方会话"))?;
    let project = thread["workspace_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("项目身份缺失"))?;
    let scope = Scope::resolve(app, project, id)?;
    let source = PathBuf::from(
        app.store
            .entity("project", project)?
            .ok_or_else(|| anyhow::anyhow!("项目不存在"))?["path"]
            .as_str()
            .unwrap_or(""),
    )
    .canonicalize()?;
    idle(app, id, &scope, &source).await?;
    safe_progress(app, latest(app, id)?.as_ref())?;
    ensure!(
        app.store.entity("kernel_thread", id)?.is_some(),
        "旧聊天没有官方上下文，不能伪造压缩"
    );
    Ok(())
}

async fn preview_locked(app: &Workbench, id: &str, request: &Request) -> Result<Value> {
    ensure!(
        matches!(request.action.as_str(), "fork" | "revert" | "handoff"),
        "工作流动作无效"
    );
    ensure!(
        matches!(request.isolation.as_str(), "shared" | "worktree"),
        "工作目录模式无效"
    );
    let thread = app
        .store
        .entity("thread", id)?
        .ok_or_else(|| anyhow::anyhow!("聊天不存在"))?;
    let project = thread["workspace_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("聊天缺少项目绑定"))?;
    let scope = Scope::resolve(app, project, id)?;
    let source = PathBuf::from(
        app.store
            .entity("project", project)?
            .ok_or_else(|| anyhow::anyhow!("项目不存在"))?["path"]
            .as_str()
            .unwrap_or(""),
    )
    .canonicalize()?;
    idle(app, id, &scope, &source).await?;
    let prior = latest(app, id)?;
    safe_progress(app, prior.as_ref())?;
    let mapping = app
        .store
        .entity("kernel_thread", id)?
        .ok_or_else(|| anyhow::anyhow!("旧聊天未绑定官方会话，保留原数据；不能伪造原生分叉"))?;
    let native = sessions::snapshot(app, &mapping).await?;
    ensure!(
        native["turns"]
            .as_array()
            .is_some_and(|turns| turns.iter().all(|turn| turn["status"] != "inProgress")),
        "原生会话仍有未结束回合"
    );
    let visible = app.store.visible_run_ids(id)?;
    let mut prefix = visible.clone();
    let mut before_turn = Value::Null;
    if request.action == "revert" || request.before_run_id.is_some() {
        ensure!(request.action != "handoff", "工作目录衔接不能截断历史");
        let run = request
            .before_run_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("请选择回退前的运行"))?;
        let index = visible
            .iter()
            .position(|value| value == run)
            .ok_or_else(|| anyhow::anyhow!("检查点已不在当前会话视图"))?;
        let receipt = app
            .store
            .entity("kernel_turn", run)?
            .ok_or_else(|| anyhow::anyhow!("该旧运行没有官方回合边界，不能猜测截断位置"))?;
        before_turn = receipt["turn_ids"][0].clone();
        ensure!(
            before_turn.is_string()
                && native["turns"]
                    .as_array()
                    .is_some_and(|turns| turns.iter().any(|turn| turn["id"] == before_turn)),
            "官方回合边界与当前历史不符"
        );
        prefix.truncate(index);
    }
    let current_isolation = thread["isolation"].as_str().unwrap_or("shared");
    if request.action == "revert" {
        ensure!(
            request.isolation == current_isolation,
            "回退保留当前工作目录"
        );
    }
    if request.action == "handoff" {
        ensure!(
            request.isolation != current_isolation,
            "聊天已经在所选目录模式"
        );
    }
    ensure!(
        !request.transfer_changes || request.action == "handoff",
        "只有目录衔接可以转移未提交内容"
    );
    let mut git = Value::Null;
    if request.isolation == "worktree" || request.action == "handoff" {
        let execution_head =
            crate::worktrees::git(&scope.root, &["rev-parse", "HEAD"], None).await?;
        let source_head = crate::worktrees::git(&source, &["rev-parse", "HEAD"], None).await?;
        let execution_status = crate::worktrees::git(
            &scope.root,
            &["status", "--porcelain", "--untracked-files=all"],
            None,
        )
        .await?;
        let source_status = crate::worktrees::git(
            &source,
            &["status", "--porcelain", "--untracked-files=all"],
            None,
        )
        .await?;
        git = json!({"base":String::from_utf8(execution_head)?.trim(),"source_head":String::from_utf8(source_head)?.trim(),"execution_dirty":!execution_status.is_empty(),"source_dirty":!source_status.is_empty(),"status_digest":crate::types::sha(&[execution_status,source_status].concat())});
        if request.transfer_changes {
            let execution_top = PathBuf::from(
                String::from_utf8(
                    crate::worktrees::git(&scope.root, &["rev-parse", "--show-toplevel"], None)
                        .await?,
                )?
                .trim(),
            )
            .canonicalize()?;
            let source_top = PathBuf::from(
                String::from_utf8(
                    crate::worktrees::git(&source, &["rev-parse", "--show-toplevel"], None).await?,
                )?
                .trim(),
            )
            .canonicalize()?;
            crate::workspace::ensure_idle_paths(app, &[&execution_top, &source_top]).await?;
            crate::workspace::ensure_settled_git(app, &[&execution_top, &source_top])?;
            if request.isolation == "shared" {
                ensure!(git["source_dirty"] == false, "源项目目录已有修改，拒绝覆盖");
            }
            git["transfer"] =
                crate::worktree_snapshots::transfer_snapshot(app, &scope.root).await?;
            let key = format!("{project}:{id}");
            if request.isolation == "worktree"
                && let Some(binding) = app.store.entity("worktree_binding", &key)?
                && binding["status"] != "removed"
                && binding["status"] != "archived"
            {
                let target = crate::worktrees::bound_root(app, &binding, &source)?;
                crate::workspace::ensure_idle_paths(app, &[&target]).await?;
                let captured = crate::worktree_snapshots::transfer_snapshot(app, &target).await?;
                ensure!(
                    captured["staged_patch"] == "" && captured["unstaged_patch"] == "",
                    "已关联独立目录仍有修改，请先保存或归档"
                );
                git["target_binding"] = binding;
                git["target_state"] = captured;
            }
        }
    }
    let memory = serde_json::to_value(crate::local_memory::binding(app, id)?)?;
    let basis = json!({"thread":thread,"mapping":mapping,"view":visible,"prior":prior,"native":native,"git":git,"request":request,"root":scope.root,"source":source,"memory":memory,"memory_preferences":app.store.entity("local_memory_preferences",id)?});
    let digest = crate::types::sha(basis.to_string().as_bytes());
    let effect = if request.transfer_changes {
        "转移整个仓库的暂存和未暂存变更（含非忽略新文件）；目标使用当前提交，返回项目时可能切换为detached HEAD。成功后源目录恢复到该提交，忽略文件保留原处。任一步失败保留目录与回执，不自动重放。"
    } else {
        "保留现有文件；新 worktree 只取已确认提交，不复制未提交修改，不合入、不初始化、不自动清理。"
    };
    Ok(
        json!({"digest":digest,"request":request,"basis":basis,"prefix_runs":prefix,"before_turn_id":before_turn,"from":scope.root,"project_source":source,"target_isolation":request.isolation,"retained_runs":prefix.len(),"visible_runs":visible.len(),"git":git,"file_effect":effect,"history_effect":"官方分叉保留所选上下文；原始消息、运行、工具证据、预算和验收记录保留。回退不撤销文件或外部副作用。"}),
    )
}

pub(crate) async fn handle(
    app: Arc<Workbench>,
    id: &str,
    method: &str,
    parts: &[&str],
    body: Value,
) -> Result<Value> {
    if method == "GET" && parts.is_empty() {
        ensure!(app.store.entity("thread", id)?.is_some(), "聊天不存在");
        let mut checkpoints = Vec::new();
        for rid in app.store.visible_run_ids(id)? {
            let run = app.store.run(&rid)?;
            if app.store.entity("kernel_turn", &rid)?.is_some() {
                checkpoints.push(json!({"run_id":rid,"prompt":run["request"]["prompt"].as_str().unwrap_or("").chars().take(80).collect::<String>(),"created_at":run["created_at"]}));
            }
        }
        let mut operations: Vec<_> = app
            .store
            .entities("workflow_operation")?
            .into_iter()
            .filter(|op| op["source_thread_id"] == id || op["target_thread_id"] == id)
            .collect();
        operations.extend(
            app.store
                .entities("session_operation")?
                .into_iter()
                .filter(|op| op["thread_id"] == id),
        );
        for kind in ["project_move_operation", "thread_delete_operation"] {
            operations.extend(
                app.store
                    .entities(kind)?
                    .into_iter()
                    .filter(|op| op["thread_id"] == id),
            );
        }
        return Ok(
            json!({"checkpoints":checkpoints,"operations":operations,"lock":app.store.entity("workflow_lock",id)?,"history":app.store.entity("thread_history",id)?}),
        );
    }
    ensure!(method == "POST", "工作流请求无效");
    let request: Request = serde_json::from_value(body["request"].clone())?;
    let _gate = app.configuration_gate.acquire().await?;
    if parts == ["preview"] {
        return preview_locked(&app, id, &request).await;
    }
    ensure!(
        parts.is_empty() && body["reviewed"] == true,
        "请先预览并明确确认操作影响"
    );
    let op = body["operation_id"]
        .as_str()
        .filter(|s| crate::types::valid_id(s))
        .ok_or_else(|| anyhow::anyhow!("缺少有效操作标识"))?;
    let fingerprint =
        crate::types::sha(json!([id, request, body["digest"]]).to_string().as_bytes());
    if let Some(saved) = app.store.entity("workflow_operation", op)? {
        ensure!(
            saved["fingerprint"] == fingerprint,
            "操作标识不能用于不同请求"
        );
        ensure!(
            saved["status"] == "completed",
            "操作结果未确认，禁止自动重放；请核对记录 {op}"
        );
        return Ok(saved["result"].clone());
    }
    let preview = preview_locked(&app, id, &request).await?;
    ensure!(
        body["digest"] == preview["digest"],
        "会话、检查点或工作目录已变化，请重新预览"
    );
    app.memory_worker.stop("会话开发工作流").await?;
    let target = if request.action == "fork" {
        crate::types::id("thread")
    } else {
        id.into()
    };
    let mut record = json!({"id":op,"source_thread_id":id,"target_thread_id":target,"fingerprint":fingerprint,"request":request,"preview":preview,"status":"executing","created_at":crate::types::now()});
    let mut journal = vec![("workflow_operation".into(), op.into(), record.clone())];
    for host in [id, target.as_str()] {
        journal.push((
            "workflow_lock".into(),
            host.into(),
            json!({"operation_id":op,"status":"executing"}),
        ));
    }
    app.store.put_entities(&journal)?;
    let result = perform(&app, id, &target, &request, &preview, &mut record).await;
    if let Err(error) = &result {
        record["status"] = json!("unknown");
        record["error"] = json!(error.to_string());
        let mut journal = vec![("workflow_operation".into(), op.into(), record)];
        for host in [id, target.as_str()] {
            journal.push((
                "workflow_lock".into(),
                host.into(),
                json!({"operation_id":op,"status":"unknown"}),
            ));
        }
        app.store.put_entities(&journal)?;
    }
    result
}

async fn perform(
    app: &Workbench,
    id: &str,
    target: &str,
    request: &Request,
    preview: &Value,
    record: &mut Value,
) -> Result<Value> {
    let op = record["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("工作流记录无效"))?
        .to_owned();
    let basis = &preview["basis"];
    let project = basis["thread"]["workspace_id"].as_str().unwrap_or("");
    let source = PathBuf::from(preview["project_source"].as_str().unwrap_or(""));
    let key = format!("{project}:{target}");
    let mut binding = None;
    if request.transfer_changes {
        record["transfer_backup"] = crate::worktree_snapshots::save_transfer_backup(
            &PathBuf::from(preview["from"].as_str().unwrap_or("")),
            &preview["git"]["transfer"],
            &op,
        )
        .await?;
        app.store.put("workflow_operation", &op, record.clone())?;
    }
    let root = if request.action == "revert" {
        PathBuf::from(preview["from"].as_str().unwrap_or(""))
    } else if request.isolation == "worktree" {
        let item = if request.transfer_changes && preview["git"]["target_binding"].is_object() {
            preview["git"]["target_binding"].clone()
        } else {
            crate::worktrees::create_binding(
                app,
                &source,
                &key,
                preview["git"]["base"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("缺少已确认提交"))?,
            )
            .await?
        };
        let root = crate::worktrees::bound_root(app, &item, &source)?;
        record["worktree"] = item.clone();
        app.store.put("workflow_operation", &op, record.clone())?;
        binding = Some(item);
        root
    } else {
        source.clone()
    };
    if request.transfer_changes {
        let snapshot = &preview["git"]["transfer"];
        let head = snapshot["head"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("衔接提交缺失"))?;
        let current =
            String::from_utf8(crate::worktrees::git(&root, &["rev-parse", "HEAD"], None).await?)?;
        if current.trim() != head {
            crate::worktrees::git(&root, &["switch", "--detach", head], None).await?;
        }
        record["phase"] = json!("transferring_files");
        app.store.put("workflow_operation", &op, record.clone())?;
        crate::worktree_snapshots::apply_transfer(app, &root, snapshot, false).await?;
    }
    let _query = app.runtime.session_queries.acquire().await?;
    let home = sessions::home(app)?;
    let mut connection = Connection::prepare(app, &home).await?;
    let native = async {
        let original = sessions::read_bound(&connection.rpc, &home, &basis["mapping"]).await?;
        record["phase"] = json!("native_requested");
        app.store.put("workflow_operation", &op, record.clone())?;
        let fork: ThreadForkResponse = connection
            .rpc
            .call(ClientRequest::ThreadFork {
                request_id: RequestId::Integer(0),
                params: ThreadForkParams {
                    thread_id: original.id.clone(),
                    before_turn_id: preview["before_turn_id"].as_str().map(str::to_owned),
                    cwd: Some(root.to_string_lossy().into_owned()),
                    model_provider: Some("workbench".into()),
                    exclude_turns: true,
                    ..Default::default()
                },
            })
            .await?;
        ensure!(
            fork.thread.id != original.id
                && fork.thread.forked_from_id.as_deref() == Some(original.id.as_str()),
            "官方分叉返回了不符的父子身份"
        );
        sessions::validate_new(&home, &fork.thread)?;
        ensure!(
            fork.thread.cwd.as_path().canonicalize()? == root.canonicalize()?,
            "官方分叉工作目录不符"
        );
        record["native_result"] = serde_json::to_value(&fork.thread)?;
        app.store.put("workflow_operation", &op, record.clone())?;
        Ok::<_, anyhow::Error>(fork.thread)
    }
    .await;
    let closed = connection.close().await;
    let mut thread = native?;
    closed?;
    if request.transfer_changes {
        record["phase"] = json!("cleaning_source_after_transfer");
        app.store.put("workflow_operation", &op, record.clone())?;
        let target = crate::worktree_snapshots::transfer_snapshot(app, &root).await?;
        for field in ["head", "index_tree", "working_tree"] {
            ensure!(
                target[field] == preview["git"]["transfer"][field],
                "目标目录在衔接期间变化，保留源目录，请核对操作回执"
            );
        }
        crate::worktree_snapshots::apply_transfer(
            app,
            &PathBuf::from(preview["from"].as_str().unwrap_or("")),
            &preview["git"]["transfer"],
            true,
        )
        .await?;
    }
    thread.status = codex_app_server_protocol::ThreadStatus::NotLoaded;
    let mut host = basis["thread"].clone();
    host["id"] = json!(target);
    host["updated_at"] = json!(crate::types::now());
    host["isolation"] = json!(request.isolation);
    host["workflow_revision"] = json!(op);
    if request.action == "fork" {
        host["title"] = json!(format!(
            "{}（分叉）",
            host["title"].as_str().unwrap_or("聊天")
        ));
        host["created_at"] = json!(crate::types::now());
        host["pinned"] = json!(false);
        host["archived"] = json!(false);
    }
    let prior = &basis["prior"];
    let old_latest = app.store.runs(Some(target))?.into_iter().next();
    let mut options = if prior.is_object() {
        prior["request"].clone()
    } else {
        json!({"review":false,"acceptance":[]})
    };
    if prior["runtime_snapshot"]["acceptance"].is_array() {
        options["acceptance"] = prior["runtime_snapshot"]["acceptance"].clone();
    }
    if prior["request"]["review"] == true
        || app
            .store
            .entity("review_enabled", prior["id"].as_str().unwrap_or(""))?
            == Some(json!(true))
    {
        options["review"] = json!(true);
    }
    for (field, value) in [
        ("thread_id", json!(target)),
        ("workspace_id", json!(project)),
        ("workspace", json!(root)),
        ("workspace_source", json!(source)),
        ("isolation", json!(request.isolation)),
        ("full_access_approved", json!(false)),
    ] {
        options[field] = value;
    }
    let result = json!({"operation_id":op,"thread_id":target,"action":request.action,"status":"completed","workspace":root,"kernel_thread_id":thread.id});
    record["status"] = json!("completed");
    record["result"] = result.clone();
    record["completed_at"] = json!(crate::types::now());
    let mut changes = vec![
        ("thread".into(), target.into(), host),
        (
            "kernel_thread".into(),
            target.into(),
            json!({"id":thread.id,"rollout":thread.path,"workspace":root}),
        ),
        (
            "kernel_session".into(),
            target.into(),
            json!({"source":"app-server","thread":thread,"observed_at":crate::types::now(),"protocol":connection.receipt,"operation_id":op}),
        ),
        ("workflow_options".into(), target.into(), options),
        ("workflow_operation".into(), op.clone(), record.clone()),
    ];
    if !prior.is_null() {
        changes.push(("workflow_parent".into(),target.into(),json!({"operation_id":op,"run_id":prior["id"],"since_run_id":old_latest.as_ref().map(|run|run["id"].clone())})));
    }
    if request.action != "handoff" {
        changes.push(("thread_history".into(),target.into(),json!({"operation_id":op,"source_thread_id":id,"prefix_runs":preview["prefix_runs"],"after_run_id":old_latest.as_ref().map(|run|run["id"].clone())})));
    }
    if request.action == "fork" {
        changes.push((
            "local_memory_binding".into(),
            target.into(),
            basis["memory"].clone(),
        ));
        if !basis["memory_preferences"].is_null() {
            changes.push((
                "local_memory_preferences".into(),
                target.into(),
                basis["memory_preferences"].clone(),
            ));
        }
    }
    if request.action == "handoff" || binding.is_some() {
        if let Some(mut old) = app.store.entity("worktree_binding", &key)? {
            old["status"] = json!("retained");
            if binding.is_some() {
                let retained = format!("{key}:retained:{op}");
                old["id"] = json!(retained);
                changes.push(("worktree_binding".into(), retained, old));
            } else {
                changes.push(("worktree_binding".into(), key.clone(), old));
            }
        }
        if let Some(item) = binding {
            changes.push(("worktree_binding".into(), key, item));
        }
    }
    for host in [id, target] {
        changes.push((
            "workflow_lock".into(),
            host.into(),
            json!({"operation_id":op,"status":"completed"}),
        ));
    }
    app.store.put_entities(&changes)?;
    Ok(result)
}
