use crate::runtime::RunContext;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

pub struct Job {
    pub(crate) elevated: bool,
    pub id: String,
    pub ctx: Arc<RunContext>,
    pub command: String,
    pub cancel: CancellationToken,
    pub output: Mutex<String>,
    pub result: Mutex<Option<Value>>,
    pub finished: Notify,
    pub port: Option<u16>,
}
pub async fn start(ctx: Arc<RunContext>, args: &Value) -> Result<Value> {
    start_authorized(ctx, args, false).await
}
pub(crate) async fn start_authorized(
    ctx: Arc<RunContext>,
    args: &Value,
    elevated: bool,
) -> Result<Value> {
    let command = args["command"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("缺少 command"))?
        .to_string();
    ensure!(!command.trim().is_empty(), "命令为空");
    let id = crate::types::id("job");
    let job = Arc::new(Job {
        elevated,
        id: id.clone(),
        command: command.clone(),
        cancel: ctx.cancel.child_token(),
        output: Mutex::new(String::new()),
        result: Mutex::new(None),
        finished: Notify::new(),
        ctx: ctx.clone(),
        port: args["port"].as_u64().map(|n| n as u16),
    });
    ctx.app.store.put("job",&id,json!({"id":id,"job_id":id,"process_id":id,"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"workspace":ctx.root,"command":command,"status":"running"}))?;
    ctx.app
        .runtime
        .jobs
        .lock()
        .await
        .insert(id.clone(), job.clone());
    let seconds = args["timeout"].as_u64().unwrap_or(1800).min(1800);
    tokio::spawn(async move {
        let result = crate::tools::execute_command_options(
            ctx.clone(),
            &job.command,
            seconds,
            job.cancel.clone(),
            Some(job.clone()),
        )
        .await;
        let value = match result {
            Ok(v) => v,
            Err(e) => {
                json!({"ok":false,"error":e.to_string(),"outcome_unknown":e.downcast_ref::<crate::execution::commands::CommandOutcomeUnknown>().is_some()})
            }
        };
        if value["exit_code"].as_i64().is_some_and(|n| n != 0) || value["ok"] == false {
            ctx.progress
                .lock()
                .await
                .failures
                .insert(format!("job:{}", job.id));
        }
        *job.result.lock().await = Some(value.clone());
        if let Ok(Some(mut record)) = ctx.app.store.entity("job", &job.id) {
            record["status"] = json!(if job.cancel.is_cancelled() {
                "cancelled"
            } else if value["exit_code"] == 0 {
                "completed"
            } else {
                "failed"
            });
            record["result"] = value;
            let _ = ctx.app.store.put("job", &job.id, record);
        }
        job.finished.notify_waiters();
    });
    Ok(json!({"job_id":id,"process_id":id,"status":"running"}))
}
pub async fn tool(ctx: Arc<RunContext>, name: &str, args: &Value) -> Result<Value> {
    if matches!(name, "start_process") {
        let service = args["service"].as_str().unwrap_or("backend");
        let port = args["port"]
            .as_u64()
            .unwrap_or(if service == "frontend" { 5175 } else { 8002 });
        ensure!((1024..=65535).contains(&port), "端口范围无效");
        let config = std::fs::read(ctx.root.join(".agent-project.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or(Value::Null);
        let argv = if let Some(command) = config["services"][service].as_array() {
            command
                .iter()
                .map(|v| {
                    v.as_str()
                        .ok_or_else(|| anyhow::anyhow!("服务必须是 argv 数组"))
                        .map(|s| s.replace("{port}", &port.to_string()))
                })
                .collect::<Result<Vec<_>>>()?
        } else if service == "frontend" {
            let root = if ctx.root.join("web/package.json").exists() {
                ctx.root.join("web")
            } else if ctx.root.join("workbench/web/package.json").exists() {
                ctx.root.join("workbench/web")
            } else {
                ctx.root.clone()
            };
            ensure!(root.join("package.json").is_file(), "未发现前端服务");
            vec![
                "npm".into(),
                "--prefix".into(),
                root.to_string_lossy().into(),
                "run".into(),
                "dev".into(),
                "--".into(),
                "--host".into(),
                "127.0.0.1".into(),
                "--port".into(),
                port.to_string(),
            ]
        } else {
            anyhow::bail!("请在 .agent-project.json 的 services.backend 配置服务命令")
        };
        let command = argv
            .iter()
            .map(|s| shell_words::quote(s).into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        return start(ctx, &json!({"command":command,"port":port})).await;
    }
    if matches!(name, "job_list" | "list_processes") {
        let jobs = ctx
            .app
            .store
            .entities("job")?
            .into_iter()
            .filter(|j| j["thread_id"] == ctx.request.thread_id)
            .collect::<Vec<_>>();
        return Ok(json!({"jobs":jobs,"processes":jobs}));
    }
    let id = args["job_id"]
        .as_str()
        .or(args["process_id"].as_str())
        .ok_or_else(|| anyhow::anyhow!("缺少进程标识"))?;
    let record = ctx
        .app
        .store
        .entity("job", id)?
        .ok_or_else(|| anyhow::anyhow!("后台任务不存在"))?;
    ensure!(
        record["thread_id"] == ctx.request.thread_id,
        "后台任务不属于当前会话"
    );
    let job = ctx.app.runtime.jobs.lock().await.get(id).cloned();
    if matches!(name, "job_kill" | "stop_process") {
        if let Some(job) = job {
            job.cancel.cancel();
            let done = job.finished.notified();
            if job.result.lock().await.is_none() {
                tokio::time::timeout(std::time::Duration::from_secs(5), done).await?;
            }
        }
        return Ok(json!({"stopped":true,"job_id":id}));
    }
    if let Some(job) = job {
        let output = job.output.lock().await.clone();
        let result = job.result.lock().await.clone();
        let offset = args["offset"]
            .as_u64()
            .or(args["cursor"].as_u64())
            .unwrap_or(0) as usize;
        let chars: Vec<char> = output.chars().collect();
        ensure!(offset <= chars.len(), "offset 无效");
        let end = (offset + 40000).min(chars.len());
        Ok(
            json!({"job_id":id,"output":chars[offset..end].iter().collect::<String>(),"next_offset":end,"cursor":end,"status":record["status"],"result":result}),
        )
    } else {
        Ok(record)
    }
}
