//! Host-owned lifetime and provider accounting for the official memory pipeline.
use crate::{Workbench, config::ModelSettings, local_memory::MemoryVersion};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex as StdMutex, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

pub struct Service {
    operation: tokio::sync::Semaphore,
    active: Mutex<Option<Active>>,
    pub route: Mutex<Option<Arc<ModelJob>>>,
    pub changed: Notify,
    shutdown: CancellationToken,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            operation: tokio::sync::Semaphore::new(1),
            active: Mutex::new(None),
            route: Mutex::new(None),
            changed: Notify::new(),
            shutdown: CancellationToken::new(),
        }
    }
}

struct Active {
    job: Arc<ModelJob>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}
pub struct ModelJob {
    pub id: String,
    pub app: Weak<Workbench>,
    pub model: ModelSettings,
    pub extract_model: String,
    pub consolidation_model: String,
    pub cancel: CancellationToken,
    pub pipeline_cancel: codex_memories_write::MemoryStartupCancellationToken,
    pub manager: Mutex<Option<Arc<codex_core_api::ThreadManager>>>,
    reasoning: StdMutex<std::collections::HashMap<String, String>>,
    budget: StdMutex<crate::runtime::Budget>,
    record: StdMutex<Value>,
    reason: StdMutex<Option<String>>,
}
impl ModelJob {
    pub fn update(&self, update: impl FnOnce(&mut Value)) -> Result<()> {
        let mut record = self
            .record
            .lock()
            .map_err(|_| anyhow::anyhow!("记忆任务记录锁损坏"))?;
        update(&mut record);
        if let Some(app) = self.app.upgrade() {
            app.store.put("memory_job", &self.id, record.clone())?;
        }
        Ok(())
    }
    pub fn fail(&self, message: &str) {
        let _ = self.update(|record| {
            if let Some(errors) = record["errors"].as_array_mut() {
                errors.push(json!(message));
            }
        });
    }
    fn reasoning(&self, model: &str, body: &mut Value, response: bool) -> Result<()> {
        let mut cache = self
            .reasoning
            .lock()
            .map_err(|_| anyhow::anyhow!("后台模型推理缓存不可用"))?;
        if response {
            let message = &body["choices"][0]["message"];
            if let Some(text) = message["reasoning_content"]
                .as_str()
                .filter(|s| !s.is_empty())
            {
                ensure!(text.len() <= 240_000, "后台模型推理内容过大");
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    if let Some(id) = call["id"].as_str() {
                        cache.insert(format!("{model}:{id}"), text.into());
                    }
                }
            }
        } else {
            for message in body["messages"].as_array_mut().into_iter().flatten() {
                if message["role"] != "assistant" {
                    continue;
                }
                let reasoning = message["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|call| call["id"].as_str())
                    .find_map(|id| cache.get(&format!("{model}:{id}")))
                    .cloned();
                if let Some(text) = reasoning {
                    message["reasoning_content"] = json!(text);
                }
            }
        }
        Ok(())
    }
    pub fn attempt_error(&self, message: &str) {
        let _ = self.update(|record| {
            if !record["attempt_errors"].is_array() {
                record["attempt_errors"] = json!([]);
            }
            if let Some(errors) = record["attempt_errors"].as_array_mut() {
                errors.push(json!(message));
            }
        });
    }
    pub fn stop(&self, reason: &str) {
        if let Ok(mut current) = self.reason.lock()
            && current.is_none()
        {
            *current = Some(reason.into());
        }
        self.pipeline_cancel.cancel();
        self.cancel.cancel();
    }
    fn stopped_for(&self) -> Option<String> {
        self.reason.lock().ok().and_then(|reason| reason.clone())
    }
    pub fn reserve(self: &Arc<Self>, input: u64, output: u64) -> Result<(Reservation, u64)> {
        let mut budget = self
            .budget
            .lock()
            .map_err(|_| anyhow::anyhow!("记忆预算锁损坏"))?;
        let remaining = budget
            .limit
            .unwrap_or(0)
            .saturating_sub(budget.used.saturating_add(budget.reserved));
        let output = output.min(remaining.saturating_sub(input));
        if output == 0 {
            drop(budget);
            self.stop("记忆后台 token 预算已用完");
            anyhow::bail!("记忆后台 token 预算已用完");
        }
        let reserved = input + output;
        budget.reserved += reserved;
        Ok((
            Reservation {
                job: self.clone(),
                input,
                reserved,
                finished: false,
            },
            output,
        ))
    }
}
pub struct Reservation {
    job: Arc<ModelJob>,
    input: u64,
    reserved: u64,
    finished: bool,
}
impl Reservation {
    fn finish(&mut self, input: u64, output: u64, estimated: bool) {
        if self.finished {
            return;
        }
        self.finished = true;
        if let Ok(mut budget) = self.job.budget.lock() {
            budget.reserved = budget.reserved.saturating_sub(self.reserved);
            budget.used = budget.used.saturating_add(input.saturating_add(output));
        }
        let _ = self.job.update(|record| {
            for (key, count) in [
                ("input_tokens", input),
                ("output_tokens", output),
                ("total_tokens", input.saturating_add(output)),
                ("model_calls", 1),
            ] {
                record["usage"][key] = json!(
                    record["usage"][key]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_add(count)
                );
            }
            record["usage"]["estimated"] = json!(estimated || record["usage"]["estimated"] == true);
        });
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.finish(self.input, self.reserved.saturating_sub(self.input), true);
    }
}

impl Service {
    pub async fn stop(&self, reason: &str) -> Result<()> {
        let _operation = self.operation.acquire().await?;
        let Some(mut active) = self.active.lock().await.take() else {
            return Ok(());
        };
        active.job.stop(reason);
        if let Some(mut task) = active.task.take() {
            match tokio::time::timeout(Duration::from_secs(25), &mut task).await {
                Ok(result) => match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => active.job.fail(&error.to_string()),
                    Err(error) => {
                        active.job.fail(&error.to_string());
                        active.job.update(|record| {
                            record["status"] = json!("failed");
                            record["finished_at"] = json!(crate::types::now());
                        })?;
                    }
                },
                Err(_) => {
                    active.task = Some(task);
                    *self.active.lock().await = Some(active);
                    anyhow::bail!("记忆后台仍在停止，请稍后重试")
                }
            }
        }
        // A joined task may have failed to stop its kernel. Keep ownership until
        // a fresh shutdown confirms every thread is stopped, including retries.
        let manager = active.job.manager.lock().await.clone();
        if let Some(manager) = manager {
            let report = manager
                .shutdown_all_threads_bounded(Duration::from_secs(8))
                .await;
            if !report.timed_out.is_empty() || !report.submit_failed.is_empty() {
                *self.active.lock().await = Some(active);
                anyhow::bail!("记忆内核线程仍未完全停止")
            }
            active
                .job
                .update(|record| record["threads_stopped"] = json!(true))?;
        }
        let mut route = self.route.lock().await;
        if route.as_ref().is_some_and(|job| job.id == active.job.id) {
            *route = None;
        }
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown.cancel();
        self.stop("应用退出").await
    }
}

pub async fn worker(app: Weak<Workbench>) {
    loop {
        let Some(owner) = app.upgrade() else {
            return;
        };
        let shutdown = owner.memory_worker.shutdown.clone();
        tokio::select! {
            _=shutdown.cancelled()=>return,
            _=owner.memory_worker.changed.notified()=>{},
            _=tokio::time::sleep(Duration::from_secs(60))=>{},
        }
        if shutdown.is_cancelled() {
            return;
        }
        let _ = trigger(&owner).await;
    }
}

pub async fn trigger(app: &Arc<Workbench>) -> Result<String> {
    let _gate = app.configuration_gate.acquire().await?;
    ensure!(!app.memory_worker.shutdown.is_cancelled(), "记忆服务已退出");
    let previous_finished = app
        .memory_worker
        .active
        .lock()
        .await
        .as_ref()
        .is_some_and(|active| {
            active
                .task
                .as_ref()
                .is_none_or(tokio::task::JoinHandle::is_finished)
        });
    if previous_finished {
        app.memory_worker.stop("上一轮后台已结束").await?;
    }
    let _operation = app.memory_worker.operation.acquire().await?;
    ensure!(!app.memory_worker.shutdown.is_cancelled(), "记忆服务已退出");
    {
        let slot = app.memory_worker.active.lock().await;
        if let Some(active) = slot.as_ref()
            && active.task.as_ref().is_some_and(|task| !task.is_finished())
        {
            return Ok(active.job.id.clone());
        }
        ensure!(slot.is_none(), "记忆后台尚未安全停止");
    }
    ensure!(
        app.runtime.active.lock().await.is_empty() && !app.store.busy()?,
        "前台运行结束后才可整理记忆"
    );
    let settings = crate::local_memory::settings(app)?;
    let any_enabled = app
        .store
        .entities("local_memory_binding")?
        .iter()
        .any(|binding| binding["generate_memories"] == true);
    ensure!(
        settings.enabled && (settings.generate_memories || any_enabled),
        "本地记忆学习未启用"
    );
    let model = app.model.lock().await.clone();
    ensure!(model.configured(), "请先配置模型");
    crate::local_memory::isolated_home(app, settings.version)?;
    let id = crate::types::id("memory");
    let extract = settings
        .extract_model
        .clone()
        .unwrap_or_else(|| model.model.clone());
    let consolidate = settings
        .consolidation_model
        .clone()
        .unwrap_or_else(|| model.model.clone());
    let record = json!({"id":id,"status":"running","created_at":crate::types::now(),"version":settings.version,
        "source":"nexus","extract_model":extract,"consolidation_model":consolidate,
        "budget_tokens":settings.budget_tokens,"budget_seconds":settings.budget_seconds,
        "usage":{},"errors":[],"artifact_ready":false});
    app.store.put("memory_job", &id, record.clone())?;
    let job = Arc::new(ModelJob {
        id: id.clone(),
        app: Arc::downgrade(app),
        model,
        extract_model: extract,
        consolidation_model: consolidate,
        cancel: CancellationToken::new(),
        pipeline_cancel: Default::default(),
        manager: Mutex::new(None),
        reasoning: StdMutex::new(Default::default()),
        budget: StdMutex::new(crate::runtime::Budget {
            limit: Some(settings.budget_tokens),
            ..Default::default()
        }),
        record: StdMutex::new(record),
        reason: StdMutex::new(None),
    });
    *app.memory_worker.route.lock().await = Some(job.clone());
    let owned = app.clone();
    let run_job = job.clone();
    let task = tokio::spawn(async move {
        let clock_job = run_job.clone();
        let deadline = settings.budget_seconds;
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(deadline)).await;
            clock_job.stop("记忆后台时间预算已用完");
        });
        let result = crate::runtime::memory::run(&owned, run_job.clone(), &settings).await;
        timer.abort();
        if let Err(error) = &result {
            run_job.fail(&error.to_string());
        }
        let reason = run_job.stopped_for();
        run_job.update(|record| {
            record["finished_at"] = json!(crate::types::now());
            record["status"] = json!(if reason
                .as_ref()
                .is_some_and(|reason| !reason.contains("预算"))
            {
                "cancelled"
            } else if result.is_err()
                || reason.is_some()
                || record["errors"]
                    .as_array()
                    .is_some_and(|errors| !errors.is_empty())
            {
                "failed"
            } else {
                "completed"
            });
            record["stop_reason"] = json!(reason);
        })?;
        *owned.memory_worker.route.lock().await = None;
        // Initialization/model failures are recorded outcomes. An unsafe shutdown
        // is the only reason callers must remain blocked from reset/restart.
        ensure!(
            run_job
                .record
                .lock()
                .map_err(|_| anyhow::anyhow!("记忆记录锁损坏"))?["threads_stopped"]
                != false,
            "记忆内核线程未完全停止"
        );
        Ok(())
    });
    *app.memory_worker.active.lock().await = Some(Active {
        job,
        task: Some(task),
    });
    Ok(id)
}

pub async fn reset(app: &Arc<Workbench>) -> Result<()> {
    let _gate = app.configuration_gate.acquire().await?;
    ensure!(!app.store.busy()?, "请等待运行结束");
    app.memory_worker.stop("删除记忆").await?;
    for version in [MemoryVersion::V1, MemoryVersion::V2] {
        crate::local_memory::isolated_home(app, version)?;
    }
    crate::runtime::memory::reset(app).await
}

/// Provider transport is deliberately independent of foreground RunContext,
/// rounds, roles and budgets. Chat uses a complete JSON response then emits the
/// same Responses SSE contract; extraction's strict schema is preserved.
pub async fn responses(
    axum::extract::State(app): axum::extract::State<Arc<Workbench>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(input): axum::Json<Value>,
) -> Result<axum::response::Response, crate::api::ApiError> {
    responses_inner(app, id, input).await.map_err(Into::into)
}
async fn responses_inner(
    app: Arc<Workbench>,
    id: String,
    input: Value,
) -> Result<axum::response::Response> {
    use axum::response::IntoResponse;
    use futures::StreamExt;
    let job = app
        .memory_worker
        .route
        .lock()
        .await
        .clone()
        .filter(|job| job.id == id)
        .ok_or_else(|| anyhow::anyhow!("记忆后台请求已失效"))?;
    ensure!(!job.cancel.is_cancelled(), "记忆后台已取消");
    let requested = input["model"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("记忆模型缺失"))?;
    ensure!(
        requested == job.extract_model || requested == job.consolidation_model,
        "记忆模型不在本次配置中"
    );
    let mut model = job.model.clone();
    model.model = requested.into();
    let mut body = if model.protocol == "chat" {
        crate::gateway::chat_request(&input, &model.model)?
    } else {
        input
    };
    if model.protocol == "chat" {
        job.reasoning(&model.model, &mut body, false)?;
    }
    let estimate = (body.to_string().len() as u64).div_ceil(3);
    let (mut reservation, mut limit) = job.reserve(estimate, model.output_tokens)?;
    body[if model.protocol == "chat" {
        "max_tokens"
    } else {
        "max_output_tokens"
    }] = json!(limit);
    job.update(|record| {
        record["last_model"] = json!(model.model);
        record["last_phase"] = json!(if body["response_format"]["type"] == "json_schema"
            || body["text"]["format"]["type"] == "json_schema"
        {
            "extraction"
        } else {
            "consolidation"
        });
    })?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    let mut retries = 0u32;
    let response = loop {
        let mut request = client.post(model.endpoint()?).json(&body);
        if !model.api_key.is_empty() {
            request = request.bearer_auth(&model.api_key);
        }
        let response = tokio::select! {_=job.cancel.cancelled()=>anyhow::bail!("记忆后台已取消"),response=request.send()=>match response {
            Ok(response)=>response,
            Err(error)=> {
                job.attempt_error(if error.is_timeout() { "记忆模型请求超时" } else { "记忆模型连接失败" });
                return Ok((axum::http::StatusCode::BAD_GATEWAY,axum::Json(json!({"error":{"message":"记忆模型连接失败"}}))).into_response());
            }
        }};
        // Official custom providers intentionally do not retry HTTP 429. The
        // background adapter owns at most two retries under its own budgets.
        if response.status() != reqwest::StatusCode::TOO_MANY_REQUESTS || retries >= 2 {
            break response;
        }
        let advice = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok());
        let delay = advice
            .and_then(|value| value.parse::<u64>().ok().map(Duration::from_secs))
            .or_else(|| {
                advice
                    .and_then(|value| chrono::DateTime::parse_from_rfc2822(value).ok())
                    .map(|until| {
                        Duration::from_secs(
                            (until.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64,
                        )
                    })
            })
            .unwrap_or(Duration::from_millis(200 * (1 << retries)));
        if delay > Duration::from_secs(3600) {
            break response;
        }
        job.attempt_error("HTTP 429 Too Many Requests");
        reservation.finish(estimate, 0, true);
        tokio::select! { _=job.cancel.cancelled()=>anyhow::bail!("记忆后台已取消"), _=tokio::time::sleep(delay)=>{} }
        (reservation, limit) = job.reserve(estimate, model.output_tokens)?;
        body[if model.protocol == "chat" {
            "max_tokens"
        } else {
            "max_output_tokens"
        }] = json!(limit);
        retries += 1;
    };
    if !response.status().is_success() {
        let status = response.status();
        let advice = response.headers().get("retry-after").cloned();
        job.attempt_error(&format!("HTTP {status}"));
        reservation.finish(estimate, 0, true);
        let mut reply = (
            axum::http::StatusCode::from_u16(status.as_u16())
                .unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
            axum::Json(json!({"error":{"message":"记忆模型请求失败","type":"provider_error"}})),
        )
            .into_response();
        if let Some(advice) = advice {
            reply.headers_mut().insert("retry-after", advice);
        }
        return Ok(reply);
    }
    if model.protocol == "chat" {
        let mut result: Value = tokio::select! {_=job.cancel.cancelled()=>anyhow::bail!("记忆后台已取消"),value=response.json()=>match value {
            Ok(value)=>value,
            Err(_)=> { job.attempt_error("记忆模型响应传输失败"); return Ok((axum::http::StatusCode::BAD_GATEWAY,axum::Json(json!({"error":{"message":"记忆模型响应传输失败"}}))).into_response()); }
        }};
        let message = &result["choices"][0]["message"];
        ensure!(
            matches!(
                result["choices"][0]["finish_reason"].as_str(),
                Some("stop" | "tool_calls")
            ) && message["refusal"].as_str().is_none_or(str::is_empty)
                && (message["content"].is_string()
                    || message["tool_calls"]
                        .as_array()
                        .is_some_and(|calls| !calls.is_empty())),
            "记忆模型返回拒绝或不完整的响应"
        );
        let usage = &result["usage"];
        reservation.finish(
            usage["prompt_tokens"].as_u64().unwrap_or(estimate),
            usage["completion_tokens"].as_u64().unwrap_or(limit),
            usage["prompt_tokens"].as_u64().is_none()
                || usage["completion_tokens"].as_u64().is_none(),
        );
        job.reasoning(&model.model, &mut result, true)?;
        let events = crate::gateway::response_events(&result)?;
        return Ok((
            [("content-type", "text/event-stream")],
            events
                .iter()
                .map(|event| format!("data: {event}\n\n"))
                .collect::<String>(),
        )
            .into_response());
    }
    let stream = futures::stream::unfold(
        (response.bytes_stream(), reservation, String::new(), job),
        |(mut stream, mut reservation, mut pending, job)| async move {
            let chunk =
                tokio::select! {_=job.cancel.cancelled()=>return None,chunk=stream.next()=>chunk?}
                    .map_err(std::io::Error::other);
            if let Ok(bytes) = &chunk {
                pending.push_str(&String::from_utf8_lossy(bytes));
                if pending.len() > 8_000_000 {
                    job.fail("记忆模型流数据过大");
                    return Some((
                        Err(std::io::Error::other("记忆模型流数据过大")),
                        (stream, reservation, String::new(), job),
                    ));
                }
                while let Some(end) = pending.find('\n') {
                    let line = pending[..end].to_string();
                    pending.drain(..=end);
                    if let Some(raw) = line.strip_prefix("data:")
                        && let Ok(value) = serde_json::from_str::<Value>(raw.trim())
                    {
                        if value["type"] == "response.completed" {
                            let usage = &value["response"]["usage"];
                            reservation.finish(
                                usage["input_tokens"].as_u64().unwrap_or(reservation.input),
                                usage["output_tokens"].as_u64().unwrap_or(
                                    reservation.reserved.saturating_sub(reservation.input),
                                ),
                                usage["input_tokens"].as_u64().is_none()
                                    || usage["output_tokens"].as_u64().is_none(),
                            );
                        } else if matches!(
                            value["type"].as_str(),
                            Some("response.failed" | "error")
                        ) {
                            job.attempt_error("记忆模型流返回错误");
                        }
                    }
                }
            } else {
                job.attempt_error("记忆模型流已断开");
            }
            Some((chunk, (stream, reservation, pending, job)))
        },
    );
    Ok((
        [("content-type", "text/event-stream")],
        axum::body::Body::from_stream(stream),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(limit: u64) -> Arc<ModelJob> {
        Arc::new(ModelJob {
            id: "fixture-budget".into(),
            app: Weak::new(),
            model: ModelSettings::default(),
            extract_model: "extract".into(),
            consolidation_model: "consolidate".into(),
            cancel: CancellationToken::new(),
            pipeline_cancel: Default::default(),
            manager: Mutex::new(None),
            reasoning: StdMutex::new(Default::default()),
            budget: StdMutex::new(crate::runtime::Budget {
                limit: Some(limit),
                ..Default::default()
            }),
            record: StdMutex::new(json!({"usage":{},"errors":[]})),
            reason: StdMutex::new(None),
        })
    }

    #[test]
    fn missing_usage_or_interruption_cannot_recycle_output_budget() -> Result<()> {
        let job = job(1000);
        let (reservation, output) = job.reserve(100, 600)?;
        assert_eq!(output, 600);
        drop(reservation);
        let (_, next_output) = job.reserve(100, 600)?;
        assert_eq!(next_output, 200);
        assert!(job.reserve(1, 1).is_err());
        assert!(job.cancel.is_cancelled());
        Ok(())
    }

    #[test]
    fn reported_usage_overflow_is_saturating_and_settled_once() -> Result<()> {
        let job = job(1000);
        let (mut reservation, _) = job.reserve(100, 600)?;
        reservation.finish(u64::MAX, u64::MAX, false);
        reservation.finish(1, 1, false);
        drop(reservation);
        let record = job
            .record
            .lock()
            .map_err(|_| anyhow::anyhow!("fixture lock"))?;
        assert_eq!(record["usage"]["total_tokens"], u64::MAX);
        assert_eq!(record["usage"]["model_calls"], 1);
        Ok(())
    }
}
