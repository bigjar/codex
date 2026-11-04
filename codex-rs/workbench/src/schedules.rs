//! Durable local schedules reuse ordinary run authority and cleanup.
use crate::{
    Workbench,
    runtime::RunContext,
    types::{RunRequest, now},
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;

const FIELDS: &[&str] = &[
    "name",
    "prompt",
    "kind",
    "target_thread_id",
    "workspace_id",
    "schedule_type",
    "run_at",
    "cron",
    "timezone",
    "permission_mode",
    "budget_seconds",
    "budget_tokens",
    "notification_policy",
    "stop_on_success",
    "monitor_state_enabled",
    "enabled",
    "revision",
    "request_id",
];
fn get(app: &Workbench, id: &str) -> Result<Value> {
    app.store
        .entity("schedule", id)?
        .ok_or_else(|| anyhow::anyhow!("定时任务不存在"))
}
fn scope_check(task: &Value, origin: Option<&RunContext>) -> Result<()> {
    if let Some(ctx) = origin {
        ensure!(
            task["workspace_binding"]["workspace_id"] == ctx.request.workspace_id,
            "定时任务不属于当前项目"
        );
        ensure!(
            ctx.request.permission_mode != crate::types::Permission::ReadOnly
                || task["permission_mode"].as_str().unwrap_or("read-only") == "read-only",
            "不能扩大定时任务权限"
        );
    }
    Ok(())
}
pub async fn save(
    app: &Arc<Workbench>,
    id: Option<&str>,
    body: &Value,
    origin: Option<&RunContext>,
) -> Result<Value> {
    let _gate = app.runtime.schedule_gate.acquire().await?;
    ensure!(
        body.as_object()
            .is_some_and(|o| !o.is_empty() && o.keys().all(|k| FIELDS.contains(&k.as_str()))),
        "定时任务字段无效"
    );
    for key in [
        "kind",
        "timezone",
        "schedule_type",
        "permission_mode",
        "notification_policy",
        "workspace_id",
    ] {
        ensure!(
            body.get(key).is_none_or(Value::is_string),
            "计划选项需为文本"
        );
    }
    for key in ["enabled", "stop_on_success", "monitor_state_enabled"] {
        ensure!(
            body.get(key).is_none_or(Value::is_boolean),
            "计划开关需为布尔值"
        );
    }
    for key in ["budget_seconds", "budget_tokens", "revision"] {
        ensure!(
            body.get(key).is_none_or(|v| v.as_u64().is_some()),
            "计划预算或修订号无效"
        );
    }
    let request_key = body["request_id"].as_str();
    ensure!(
        body.get("request_id")
            .is_none_or(|v| v.as_str().is_some_and(crate::types::valid_id))
            && (id.is_none() || request_key.is_none()),
        "计划创建标识无效"
    );
    let fingerprint = crate::types::sha(body.to_string().as_bytes());
    if let Some(key) = request_key
        && let Some(saved) = app.store.entity("schedule_request", key)?
    {
        ensure!(
            saved["fingerprint"] == fingerprint,
            "相同计划创建标识的内容不一致"
        );
        let existing = get(app, saved["schedule_id"].as_str().unwrap_or(""))?;
        scope_check(&existing, origin)?;
        return Ok(existing);
    }
    let prior = id.map(|id| get(app, id)).transpose()?;
    if let Some(prior) = &prior {
        scope_check(prior, origin)?;
        ensure!(
            body.get("revision")
                .is_none_or(|v| *v == json!(prior["revision"].as_u64().unwrap_or(0))),
            "计划已变化，请刷新后重试"
        );
        ensure!(
            prior["last_status"] != "running"
                || body.as_object().is_some_and(|o| o
                    .keys()
                    .all(|k| matches!(k.as_str(), "enabled" | "revision"))),
            "运行中只能暂停后续调度；请先停止本次运行再编辑"
        );
    }
    if let Some(prior) = &prior
        && body["enabled"] == false
        && body.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "enabled" | "revision"))
        })
    {
        let mut value = prior.clone();
        value["enabled"] = json!(false);
        value["updated_at"] = json!(now());
        value["revision"] = json!(prior["revision"].as_u64().unwrap_or(0) + 1);
        app.store.put("schedule", id.unwrap_or(""), value.clone())?;
        return Ok(value);
    }
    let mut value = prior.clone().unwrap_or_else(|| json!({"id":crate::types::id("schedule"),"created_at":now(),"last_status":"pending","last_result":null,"last_thread_id":null,"last_run_id":null}));
    for (key, field) in body.as_object().into_iter().flatten() {
        if key != "revision" {
            value[key] = field.clone();
        }
    }
    for key in ["name", "prompt"] {
        ensure!(
            value[key].as_str().is_some_and(
                |s| !s.trim().is_empty() && s.len() <= if key == "name" { 200 } else { 24000 }
            ),
            "任务名称或内容无效"
        );
    }
    let kind = value["kind"]
        .as_str()
        .unwrap_or(if value["target_thread_id"].is_string() {
            "heartbeat"
        } else {
            "cron"
        })
        .to_owned();
    ensure!(
        matches!(kind.as_str(), "heartbeat" | "cron"),
        "计划类型无效"
    );
    value["kind"] = json!(kind);
    let target = if kind == "heartbeat" {
        value["target_thread_id"]
            .as_str()
            .or_else(|| origin.map(|c| c.request.thread_id.as_str()))
            .ok_or_else(|| anyhow::anyhow!("续办计划需要目标聊天"))?
            .to_owned()
    } else {
        ensure!(
            value["target_thread_id"].is_null(),
            "独立计划不能绑定目标聊天"
        );
        String::new()
    };
    ensure!(
        kind != "heartbeat" || crate::types::valid_id(&target),
        "续办目标聊天身份无效"
    );
    let project = body["workspace_id"]
        .as_str()
        .or_else(|| origin.map(|c| c.request.workspace_id.as_str()))
        .or(value["workspace_binding"]["workspace_id"].as_str())
        .unwrap_or("default")
        .to_owned();
    if let Some(ctx) = origin {
        ensure!(project == ctx.request.workspace_id, "不能跨项目创建计划");
    }
    let scope = if !target.is_empty() || origin.is_none() || prior.is_some() {
        let thread = if target.is_empty() { "" } else { &target };
        crate::workspace::Scope::resolve(app, &project, thread)?
    } else {
        let ctx = origin.ok_or_else(|| anyhow::anyhow!("缺少项目来源"))?;
        crate::workspace::Scope {
            project: project.clone(),
            thread: String::new(),
            root: ctx.root.clone(),
        }
    };
    let binding = if target.is_empty()
        && prior.as_ref().is_some_and(|p| {
            p["target_thread_id"].is_null() && p["workspace_binding"]["workspace_id"] == project
        }) {
        value["workspace_binding"].clone()
    } else {
        let thread = if target.is_empty() {
            None
        } else {
            app.store.entity("thread", &target)?
        };
        json!({"workspace_id":project,"workspace":scope.root,"isolation":thread.as_ref().and_then(|t|t["isolation"].as_str()).or_else(||origin.map(|c|c.request.isolation.as_str())).unwrap_or("shared"),"workspace_source":origin.map(|c|c.request.workspace_source.clone())})
    };
    value["workspace_binding"] = binding;
    value["target_thread_id"] = if target.is_empty() {
        Value::Null
    } else {
        json!(target)
    };
    let permission = value["permission_mode"]
        .as_str()
        .unwrap_or("read-only")
        .to_owned();
    ensure!(
        matches!(permission.as_str(), "read-only" | "workspace-write")
            && (kind != "cron" || permission == "read-only"),
        "独立计划仅只读，续办计划最多工作区写入权限"
    );
    value["permission_mode"] = json!(permission);
    scope_check(&value, origin)?;
    for (key, default) in [("budget_seconds", 300), ("budget_tokens", 64000)] {
        if value[key].is_null() {
            value[key] = json!(default);
        }
        ensure!(
            value[key]
                .as_u64()
                .is_some_and(|n| if key == "budget_seconds" {
                    (1..=86400).contains(&n)
                } else {
                    (1000..=1_000_000).contains(&n)
                }),
            "计划预算无效"
        );
    }
    if value["enabled"].is_null() {
        value["enabled"] = json!(true);
    }
    if value["stop_on_success"].is_null() {
        value["stop_on_success"] = json!(false);
    }
    if value["monitor_state_enabled"].is_null() {
        value["monitor_state_enabled"] = json!(false)
    }
    if prior.as_ref().is_some_and(|old| {
        old["monitor_state_enabled"] != value["monitor_state_enabled"]
            || old["prompt"] != value["prompt"]
    }) {
        value["last_monitor_state"] = Value::Null;
        value["last_fingerprint"] = Value::Null;
        value["last_monitor_error"] = Value::Null;
    }
    ensure!(
        value["enabled"].is_boolean() && value["stop_on_success"].is_boolean(),
        "计划开关需为布尔值"
    );
    let policy = value["notification_policy"]
        .as_str()
        .unwrap_or(if kind == "heartbeat" {
            "changes"
        } else {
            "all"
        })
        .to_owned();
    ensure!(
        matches!(policy.as_str(), "changes" | "failed_runs_only" | "all"),
        "通知策略无效"
    );
    value["notification_policy"] = json!(policy);
    let timezone = value["timezone"]
        .as_str()
        .unwrap_or("Asia/Shanghai")
        .to_owned();
    let _: chrono_tz::Tz = timezone.parse()?;
    value["timezone"] = json!(timezone);
    if value["schedule_type"].is_null() {
        value["schedule_type"] = json!(if value["cron"].is_string() {
            "cron"
        } else {
            "once"
        });
    }
    let changed = prior.as_ref().is_none_or(|p| {
        ["schedule_type", "run_at", "cron", "timezone"]
            .iter()
            .any(|k| p[*k] != value[*k])
            || p["enabled"] != true && value["enabled"] == true
    });
    if changed {
        value["next_run_at"] = json!(crate::api::next_schedule(
            value["schedule_type"].as_str().unwrap_or(""),
            &value,
            &timezone
        )?);
    }
    value["revision"] = json!(
        prior
            .as_ref()
            .and_then(|p| p["revision"].as_u64())
            .unwrap_or(0)
            + 1
    );
    value["updated_at"] = json!(now());
    let id = value["id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("计划身份缺失"))?
        .to_owned();
    let mut records = vec![("schedule".into(), id.clone(), value.clone())];
    if let Some(key) = request_key {
        records.push((
            "schedule_request".into(),
            key.into(),
            json!({"id":key,"schedule_id":id,"fingerprint":fingerprint}),
        ));
    }
    app.store.put_entities(&records)?;
    Ok(value)
}

pub async fn remove(app: &Arc<Workbench>, id: &str, origin: Option<&RunContext>) -> Result<()> {
    let _gate = app.runtime.schedule_gate.acquire().await?;
    let task = get(app, id)?;
    scope_check(&task, origin)?;
    ensure!(
        task["last_status"] != "running",
        "请先停止本次计划运行再删除"
    );
    ensure!(app.store.delete("schedule", id)?, "定时任务不存在");
    Ok(())
}
pub async fn cancel(app: &Arc<Workbench>, id: &str) -> Result<Value> {
    let rid = {
        let _gate = app.runtime.schedule_gate.acquire().await?;
        let mut task = get(app, id)?;
        task["enabled"] = json!(false);
        task["revision"] = json!(task["revision"].as_u64().unwrap_or(0) + 1);
        task["updated_at"] = json!(now());
        let rid = (task["last_status"] == "running")
            .then(|| task["last_run_id"].as_str().map(str::to_owned))
            .flatten();
        app.store.put("schedule", id, task)?;
        rid
    };
    if let Some(rid) = rid {
        app.cancel_run(&rid).await?;
    }
    get(app, id)
}
fn notice(
    task: &Value,
    occurrence: &str,
    reason: &str,
    status: &str,
    result: &Value,
    tid: &str,
    rid: Option<&str>,
) -> Value {
    let id = format!("{occurrence}-{reason}");
    json!({"id":id,"schedule_id":task["id"],"name":task["name"],"occurrence_id":occurrence,"thread_id":tid,"run_id":rid,"reason":reason,"status":status,"result":result,"created_at":now(),"read":false})
}
pub async fn acknowledge(app: &Arc<Workbench>, id: &str) -> Result<Value> {
    let _gate = app.runtime.schedule_gate.acquire().await?;
    let mut n = app
        .store
        .entity("schedule_notice", id)?
        .ok_or_else(|| anyhow::anyhow!("通知不存在"))?;
    n["read"] = json!(true);
    app.store.put("schedule_notice", id, n.clone())?;
    Ok(n)
}
fn active(status: &Value) -> bool {
    matches!(status.as_str(), Some("running" | "waiting"))
}
async fn busy(app: &Workbench, task: &Value, tid: &str) -> Result<bool> {
    if app.store.thread_busy(tid)?
        || app
            .runtime
            .active
            .lock()
            .await
            .values()
            .any(|c| c.request.thread_id == tid)
    {
        return Ok(true);
    }
    if app.store.entities("user_input")?.iter().any(|m| {
        m["thread_id"] == tid
            && matches!(
                m["status"].as_str(),
                Some("pending" | "delivering" | "sending")
            )
    }) {
        return Ok(true);
    }
    let root = task["workspace_binding"]["workspace"]
        .as_str()
        .unwrap_or("");
    Ok(task["permission_mode"] == "workspace-write"
        && app.runtime.active.lock().await.values().any(|c| {
            c.root.to_str() == Some(root)
                && c.request.permission_mode != crate::types::Permission::ReadOnly
        }))
}

/// One scheduler pass; claims are serialized with API/model edits and cancellation.
pub async fn tick(app: &Arc<Workbench>) -> Result<()> {
    for prior in app.store.entities("schedule")? {
        let _gate = app.runtime.schedule_gate.acquire().await?;
        let id = prior["id"].as_str().unwrap_or("");
        let Some(mut task) = app.store.entity("schedule", id)? else {
            continue;
        };
        if task["last_status"] == "running" {
            let occurrence = task["occurrence_id"].as_str().unwrap_or("").to_owned();
            let saved = app.store.entity("run_request", &occurrence)?;
            let rid = task["last_run_id"]
                .as_str()
                .or_else(|| saved.as_ref().and_then(|s| s["run_id"].as_str()))
                .map(str::to_owned);
            let tid = task["last_thread_id"].as_str().unwrap_or("").to_owned();
            if let Some(rid) = rid {
                let run = app.store.run(&rid)?;
                if !active(&run["status"]) && !app.runtime.active.lock().await.contains_key(&rid) {
                    finish(
                        app,
                        &task,
                        &occurrence,
                        &tid,
                        Some(&rid),
                        run["status"].as_str().unwrap_or("failed"),
                        run["result"].clone(),
                    )
                    .await?;
                }
            } else {
                finish(
                    app,
                    &task,
                    &occurrence,
                    &tid,
                    None,
                    "interrupted",
                    json!("未确认的派发已暂停，禁止自动重放"),
                )
                .await?;
            }
            continue;
        }
        if task["enabled"] != true {
            continue;
        }
        if task["next_run_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_none_or(|d| d > chrono::Utc::now())
        {
            continue;
        }
        let tid = task["target_thread_id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| crate::types::id("scheduled"));
        if busy(app, &task, &tid).await? {
            task["last_status"] = json!("deferred");
            app.store.put("schedule", id, task)?;
            continue;
        }
        let due_at = task["next_run_at"].clone();
        let occurrence = crate::types::id("schedule-run");
        task["last_status"] = json!("running");
        task["recovered_at"] = Value::Null;
        task["occurrence_id"] = json!(occurrence);
        task["last_thread_id"] = json!(tid);
        task["last_run_id"] = Value::Null;
        task["last_run_at"] = json!(now());
        task["next_run_at"] = if task["schedule_type"] == "cron" {
            crate::api::next_schedule(
                "cron",
                &task,
                task["timezone"].as_str().unwrap_or("Asia/Shanghai"),
            )
            .map(Value::from)
            .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let record = json!({"id":occurrence,"schedule_id":id,"thread_id":tid,"status":"starting","created_at":now(),"request":task});
        app.store.put_entities(&[
            ("schedule".into(), id.into(), task.clone()),
            ("schedule_occurrence".into(), occurrence.clone(), record),
        ])?;
        let started = start(app, &task, &tid, &occurrence).await;
        match started {
            Ok(rid) => {
                task["last_run_id"] = json!(rid);
                let record = json!({"id":occurrence,"schedule_id":id,"thread_id":tid,"run_id":rid,"status":"running","created_at":task["last_run_at"]});
                app.store.put_entities(&[
                    ("schedule".into(), id.into(), task.clone()),
                    ("schedule_occurrence".into(), occurrence.clone(), record),
                ])?;
                let app = app.clone();
                tokio::spawn(async move {
                    let _ = monitor(app, task, occurrence, tid, rid).await;
                });
            }
            Err(error) => {
                if app.store.entity("run_request", &occurrence)?.is_none()
                    && busy(app, &task, &tid).await?
                {
                    task["last_status"] = json!("deferred");
                    task["next_run_at"] = due_at;
                    let record = json!({"id":occurrence,"schedule_id":id,"thread_id":tid,"status":"deferred","result":error.to_string(),"closed_at":now()});
                    app.store.put_entities(&[
                        ("schedule".into(), id.into(), task),
                        ("schedule_occurrence".into(), occurrence, record),
                    ])?;
                    continue;
                }
                finish(
                    app,
                    &task,
                    &occurrence,
                    &tid,
                    None,
                    "failed",
                    json!(error.to_string()),
                )
                .await?;
            }
        }
    }
    Ok(())
}
async fn start(app: &Arc<Workbench>, task: &Value, tid: &str, occurrence: &str) -> Result<String> {
    let binding = &task["workspace_binding"];
    let project = binding["workspace_id"].as_str().unwrap_or("default");
    if task["target_thread_id"].is_string() {
        let scope = crate::workspace::Scope::resolve(app, project, tid)?;
        ensure!(
            scope.root.to_str() == binding["workspace"].as_str(),
            "目标聊天工作目录已变化，请重新编辑计划"
        );
    } else if binding["isolation"] == "worktree" {
        let original = app
            .store
            .entities("worktree_binding")?
            .into_iter()
            .find(|w| w["root"] == binding["workspace"] && w["status"] != "removed")
            .ok_or_else(|| anyhow::anyhow!("调度工作目录登记已失效"))?;
        let key = format!("{project}:{tid}");
        let mut adopted = original;
        adopted["id"] = json!(key);
        app.store.put("worktree_binding", &key, adopted)?;
    } else {
        let scope = crate::workspace::Scope::resolve(app, project, "")?;
        ensure!(
            scope.root.to_str() == binding["workspace"].as_str(),
            "调度项目目录已变化，请重新编辑计划"
        );
    }
    let mut prompt = task["prompt"].as_str().unwrap_or("").to_string();
    if task["monitor_state_enabled"] == true {
        prompt.push_str("\n\n本计划启用了结构化业务监控。遵守本次原有权限和预算，最终回复必须是单个JSON对象，不含Markdown或其他文字：{\"monitor_state\":{\"key\":\"稳定业务状态标识\",\"status\":\"watching\",\"summary\":\"本次证据和说明\"}}。status仅可为watching、completed、error、action_required。key表示实际业务状态，业务状态不变时保持完全一致，不使用措辞、时间戳或summary的哈希。completed仅表示用户监控目标已真正完成；error表示无法可靠检查；action_required表示用户必须采取行动。不得把成功执行检查误判为目标完成。summary可随措辞变化，key/status用于去重。无法确认时返回error并说明原因。");
    }
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":prompt,"thread_id":tid,"client_request_id":occurrence,"permission_mode":task["permission_mode"].as_str().unwrap_or("read-only"),"execution_mode":"native","workspace_id":project,"isolation":binding["isolation"].as_str().filter(|s|!s.is_empty()).unwrap_or("shared"),"budget_seconds":task["budget_seconds"].as_u64().unwrap_or(1800),"budget_tokens":task["budget_tokens"].as_u64()}),
    )?;
    app.start_run(request, None).await
}
async fn monitor(
    app: Arc<Workbench>,
    task: Value,
    occurrence: String,
    tid: String,
    rid: String,
) -> Result<()> {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let run = app.store.run(&rid)?;
        if active(&run["status"]) {
            if run["status"] == "waiting" {
                let n = notice(
                    &task,
                    &occurrence,
                    "attention",
                    "waiting",
                    &json!("计划需要审批或回复"),
                    &tid,
                    Some(&rid),
                );
                let key = n["id"].as_str().unwrap_or("");
                app.store.insert_if_absent("schedule_notice", key, &n)?;
            }
            continue;
        }
        if app.runtime.active.lock().await.contains_key(&rid) {
            continue;
        }
        let _gate = app.runtime.schedule_gate.acquire().await?;
        return finish(
            &app,
            &task,
            &occurrence,
            &tid,
            Some(&rid),
            run["status"].as_str().unwrap_or("failed"),
            run["result"].clone(),
        )
        .await;
    }
}
async fn finish(
    app: &Workbench,
    snapshot: &Value,
    occurrence: &str,
    tid: &str,
    rid: Option<&str>,
    status: &str,
    result: Value,
) -> Result<()> {
    let Some(mut task) = app
        .store
        .entity("schedule", snapshot["id"].as_str().unwrap_or(""))?
    else {
        return Ok(());
    };
    if task["occurrence_id"] != occurrence || task["last_status"] != "running" {
        return Ok(());
    }
    let expected = task.clone();
    let success = status == "completed";
    let monitored = task["monitor_state_enabled"] == true && success;
    let monitor = if monitored {
        Some(parse_monitor_state(&result))
    } else {
        None
    };
    let monitor_state = monitor.as_ref().and_then(|value| value.as_ref().ok());
    let invalid = monitor.as_ref().is_some_and(Result::is_err);
    let business_status = monitor_state.map(|state| state["status"].as_str().unwrap_or("error"));
    let fingerprint = if let Some(state) = monitor_state {
        crate::types::sha(
            json!([state["key"], state["status"]])
                .to_string()
                .as_bytes(),
        )
    } else {
        crate::types::sha(json!([status, result]).to_string().as_bytes())
    };
    let baseline = task["last_monitor_state"].is_object();
    let changed = task["last_fingerprint"] != fingerprint;
    let policy = task["notification_policy"].as_str().unwrap_or("all");
    let actionable = matches!(business_status, Some("error" | "action_required"));
    let complete = business_status == Some("completed");
    let stop_after_run = task["monitor_state_enabled"] != true && task["stop_on_success"] == true;
    let publish = !success
        || invalid
        || actionable && changed
        || policy == "all"
        || policy == "changes"
            && (if monitored {
                changed && baseline || complete
            } else {
                changed
            } || stop_after_run);
    task["last_status"] = json!(if invalid || business_status == Some("error") {
        "error"
    } else if success {
        "success"
    } else if status == "cancelled" {
        "cancelled"
    } else if status == "paused" {
        "paused"
    } else {
        "error"
    });
    task["last_run_id"] = json!(rid);
    task["last_run_status"] = json!(status);
    task["last_result"] = result.clone();
    if let Some(state) = monitor_state {
        task["last_monitor_state"] = state.clone();
        task["last_monitor_error"] = Value::Null;
    }
    if let Some(Err(error)) = &monitor {
        task["last_monitor_error"] = json!(error.to_string())
    }
    task["last_fingerprint"] = json!(fingerprint);
    if !success
        || invalid
        || business_status == Some("error")
        || complete
        || stop_after_run
        || task["schedule_type"] == "once"
    {
        task["enabled"] = json!(false);
    }
    let record = json!({"id":occurrence,"schedule_id":task["id"],"thread_id":tid,"run_id":rid,"status":status,"result":result,"closed_at":now()});
    let mut changes = vec![
        (
            "schedule".into(),
            task["id"].as_str().unwrap_or("").into(),
            task.clone(),
        ),
        ("schedule_occurrence".into(), occurrence.into(), record),
    ];
    let attention_id = format!("{occurrence}-attention");
    if let Some(mut attention) = app.store.entity("schedule_notice", &attention_id)? {
        attention["resolved"] = json!(true);
        changes.push(("schedule_notice".into(), attention_id, attention));
    }
    if publish {
        let summary = if let Some(state) = monitor_state {
            state["summary"].clone()
        } else if let Some(Err(error)) = &monitor {
            json!(format!("结构化监控结果无效，后续调度已暂停：{error}"))
        } else {
            result
        };
        let notice_status = if invalid {
            "monitor_error"
        } else {
            match business_status {
                Some("completed") => "monitor_completed",
                Some("error") => "monitor_error",
                Some("action_required") => "action_required",
                Some("watching") => {
                    if changed && baseline {
                        "changed"
                    } else {
                        "monitor_observation"
                    }
                }
                _ => status,
            }
        };
        let n = notice(
            &task,
            occurrence,
            "result",
            notice_status,
            &summary,
            tid,
            rid,
        );
        changes.push((
            "schedule_notice".into(),
            n["id"].as_str().unwrap_or("").into(),
            n,
        ));
    }
    app.store.compare_and_put_entities(
        "schedule",
        snapshot["id"].as_str().unwrap_or(""),
        &expected,
        &changes,
    )?;
    Ok(())
}
fn parse_monitor_state(result: &Value) -> Result<Value> {
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        monitor_state: BusinessState,
    }
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(deny_unknown_fields)]
    struct BusinessState {
        key: String,
        status: String,
        summary: String,
    }
    let value = if let Some(text) = result.as_str() {
        serde_json::from_str(text).map_err(|_| anyhow::anyhow!("最终回复必须为完整JSON对象"))?
    } else {
        result.clone()
    };
    let envelope: Envelope = serde_json::from_value(value)
        .map_err(|_| anyhow::anyhow!("监控状态仅允许key、status与summary字段"))?;
    let state = envelope.monitor_state;
    ensure!(
        !state.key.trim().is_empty()
            && state.key.len() <= 512
            && !state.key.chars().any(char::is_control),
        "监控业务标识无效"
    );
    ensure!(
        matches!(
            state.status.as_str(),
            "watching" | "completed" | "error" | "action_required"
        ),
        "监控业务状态无效"
    );
    ensure!(
        !state.summary.trim().is_empty() && state.summary.len() <= 8000,
        "监控摘要无效"
    );
    Ok(serde_json::to_value(state)?)
}
pub fn recover(app: &Workbench) -> Result<()> {
    for mut task in app.store.entities("schedule")? {
        if task["last_status"] != "interrupted" || task["recovered_at"].is_string() {
            continue;
        }
        task["enabled"] = json!(false);
        task["recovered_at"] = json!(now());
        if let Some(key) = task["occurrence_id"].as_str() {
            let saved = app.store.entity("run_request", key)?;
            let rid = saved
                .as_ref()
                .and_then(|s| s["run_id"].as_str())
                .or(task["last_run_id"].as_str());
            let n = notice(
                &task,
                key,
                "interrupted",
                "interrupted",
                &json!("宿主重启，未确认的计划不会自动重放"),
                task["last_thread_id"].as_str().unwrap_or(""),
                rid,
            );
            let record = json!({"id":key,"schedule_id":task["id"],"thread_id":task["last_thread_id"],"run_id":rid,"status":"interrupted","closed_at":now()});
            app.store.put("schedule_occurrence", key, record)?;
            app.store
                .insert_if_absent("schedule_notice", n["id"].as_str().unwrap_or(""), &n)?;
            if let Some(rid) = rid {
                task["last_run_id"] = json!(rid);
            }
        }
        let id = task["id"].as_str().unwrap_or("").to_owned();
        app.store.put("schedule", &id, task)?;
    }
    Ok(())
}

#[cfg(test)]
mod monitor_state_tests {
    use super::*;
    #[tokio::test]
    async fn structured_state_is_opt_in_summary_independent_and_fails_closed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let app = Workbench::open(temp.path().join("data"), temp.path().to_owned())?;
        let mut task = json!({"id":"monitor-test","name":"Test","monitor_state_enabled":true,"stop_on_success":true,"enabled":true,"schedule_type":"cron","notification_policy":"changes"});
        for (index, (key, state, summary, expected_notices)) in [
            ("running", "watching", "等待", 0),
            ("running", "watching", "另外一种说法", 0),
            ("review", "action_required", "需要确认", 1),
            ("review", "action_required", "继续等待确认", 1),
            ("done", "completed", "目标完成", 2),
        ]
        .iter()
        .enumerate()
        {
            let occurrence = format!("occurrence-{index}");
            task["occurrence_id"] = json!(occurrence);
            task["last_status"] = json!("running");
            app.store.put("schedule", "monitor-test", task.clone())?;
            finish(
                &app,
                &task,
                &occurrence,
                "thread",
                Some("run"),
                "completed",
                json!(
                    json!({"monitor_state":{"key":key,"status":state,"summary":summary}})
                        .to_string()
                ),
            )
            .await?;
            task = app.store.entity("schedule", "monitor-test")?.unwrap();
            assert_eq!(
                app.store.entities("schedule_notice")?.len(),
                *expected_notices
            );
            assert_eq!(task["enabled"], *state != "completed");
        }
        task["enabled"] = json!(true);
        task["occurrence_id"] = json!("invalid");
        task["last_status"] = json!("running");
        app.store.put("schedule", "monitor-test", task.clone())?;
        finish(
            &app,
            &task,
            "invalid",
            "thread",
            Some("run"),
            "completed",
            json!("unstructured text"),
        )
        .await?;
        let invalid = app.store.entity("schedule", "monitor-test")?.unwrap();
        assert_eq!(invalid["enabled"], false);
        assert_eq!(invalid["last_status"], "error");
        task["monitor_state_enabled"] = json!(false);
        task["stop_on_success"] = json!(false);
        task["enabled"] = json!(true);
        task["occurrence_id"] = json!("legacy");
        task["last_status"] = json!("running");
        app.store.put("schedule", "monitor-test", task.clone())?;
        finish(
            &app,
            &task,
            "legacy",
            "thread",
            Some("run"),
            "completed",
            json!("unstructured text"),
        )
        .await?;
        let legacy = app.store.entity("schedule", "monitor-test")?.unwrap();
        assert_eq!(legacy["enabled"], true);
        assert_eq!(legacy["last_status"], "success");
        assert!(
            parse_monitor_state(&json!(
                r#"{"monitor_state":{"key":"a","status":"watching","summary":"ok","extra":true}}"#
            ))
            .is_err()
        );
        assert!(
            parse_monitor_state(&json!(
                r#"{"monitor_state":{"key":"a","status":"success","summary":"ok"}}"#
            ))
            .is_err()
        );
        Ok(())
    }
}
