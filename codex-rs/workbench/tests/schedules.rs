#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use codex_workbench::{Workbench, schedules, types::RunRequest};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
#[derive(Clone, Default)]
struct Provider {
    seen: Arc<Mutex<Vec<Value>>>,
    mode: Arc<Mutex<String>>,
}
struct Fixture {
    _temp: tempfile::TempDir,
    app: Arc<Workbench>,
    provider: Provider,
    host: tokio::task::JoinHandle<()>,
    model: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.abort();
        self.model.abort();
    }
}
impl Fixture {
    async fn new() -> Result<Self> {
        async fn respond(State(state): State<Provider>, Json(request): Json<Value>) -> Json<Value> {
            state.seen.lock().await.push(request.clone());
            let mode = state.mode.lock().await.clone();
            if mode == "hold" {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            let at = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .rposition(|m| m["role"] == "user")
                .unwrap();
            let done = request["messages"].as_array().unwrap()[at + 1..]
                .iter()
                .any(|m| m["role"] == "tool");
            let message = if mode == "write" && !done {
                json!({"role":"assistant","tool_calls":[{"id":"scheduled-write","type":"function","function":{"name":"wb_run_command","arguments":json!({"command":"touch scheduled-effect","sandbox_permissions":"require_escalated","justification":"fixture scheduled command requires explicit approval"}).to_string()}}]})
            } else {
                let content = if mode.starts_with("monitor:") {
                    let fields = mode.splitn(4, ':').collect::<Vec<_>>();
                    json!({"monitor_state":{"key":fields[1],"status":fields[2],"summary":fields[3]}}).to_string()
                } else if mode == "changed" {
                    "CHANGED_HEARTBEAT_RESULT".into()
                } else {
                    "STABLE_HEARTBEAT_RESULT".into()
                };
                json!({"role":"assistant","content":content})
            };
            Json(
                json!({"id":"heartbeat","choices":[{"index":0,"finish_reason":if message["tool_calls"].is_array(){"tool_calls"}else{"stop"},"message":message}],"usage":{"prompt_tokens":20,"completion_tokens":10,"total_tokens":30}}),
            )
        }
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("root");
        std::fs::create_dir(&root)?;
        let app = Workbench::open_with_app_server(
            temp.path().join("data"),
            root,
            env!("CARGO_BIN_EXE_codex-workbench").into(),
        )?;
        app.store.put("thread","target",json!({"id":"target","title":"Original target","workspace_id":"default","isolation":"shared"}))?;
        let provider = Provider::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let routes = Router::new()
            .route("/v1/chat/completions", post(respond))
            .with_state(provider.clone());
        let model = tokio::spawn(async move {
            axum::serve(listener, routes).await.unwrap();
        });
        {
            let mut m = app.model.lock().await;
            m.provider = "fixture".into();
            m.model = "fixture".into();
            m.base_url = Some(url);
            m.protocol = "chat".into();
            m.streaming = false;
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        *app.runtime.address.lock().await = listener.local_addr()?.to_string();
        let routes = codex_workbench::api::router(app.clone(), "missing".into());
        let host = tokio::spawn(async move {
            axum::serve(listener, routes).await.unwrap();
        });
        Ok(Self {
            _temp: temp,
            app,
            provider,
            host,
            model,
        })
    }
    fn definition(&self) -> Value {
        json!({"name":"Target heartbeat","prompt":"HEARTBEAT_CONTINUE","kind":"heartbeat","target_thread_id":"target","schedule_type":"cron","cron":"0 9 * * *","timezone":"Asia/Shanghai","budget_seconds":20,"budget_tokens":64000})
    }
    async fn save(&self, body: Value) -> Result<Value> {
        schedules::save(&self.app, None, &body, None).await
    }
    async fn trigger(&self, id: &str) -> Result<()> {
        let mut t = self.app.store.entity("schedule", id)?.unwrap();
        t["next_run_at"] = json!((chrono::Utc::now() - chrono::Duration::seconds(1)).to_rfc3339());
        self.app.store.put("schedule", id, t)?;
        schedules::tick(&self.app).await
    }
    async fn done(&self, id: &str) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(25), async {
            loop {
                let t = self.app.store.entity("schedule", id)?.unwrap();
                if t["last_status"] != "running" {
                    return Ok::<_, anyhow::Error>(t);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?
    }
    async fn mode(&self, m: &str) {
        *self.provider.mode.lock().await = m.into();
    }
}
#[tokio::test]
async fn structured_monitor_real_runs_compare_business_state_and_stop_at_completion() -> Result<()>
{
    let f = Fixture::new().await?;
    let mut definition = f.definition();
    definition["monitor_state_enabled"] = json!(true);
    definition["stop_on_success"] = json!(true);
    let task = f.save(definition).await?;
    let id = task["id"].as_str().unwrap();
    f.mode("monitor:build-running:watching:构建仍在进行").await;
    f.trigger(id).await?;
    let first = f.done(id).await?;
    assert_eq!(first["last_status"], "success");
    assert_eq!(first["enabled"], true);
    assert_eq!(first["last_monitor_state"]["key"], "build-running");
    assert!(f.app.store.entities("schedule_notice")?.is_empty());
    let request = f.provider.seen.lock().await.last().unwrap().to_string();
    assert!(request.contains("稳定业务状态标识"));
    assert_eq!(
        f.app.store.run(first["last_run_id"].as_str().unwrap())?["request"]["permission_mode"],
        "read-only"
    );
    f.mode("monitor:build-running:watching:目前没有新的进展，请继续等待")
        .await;
    f.trigger(id).await?;
    let next = f.done(id).await?;
    assert_eq!(next["last_fingerprint"], first["last_fingerprint"]);
    assert!(f.app.store.entities("schedule_notice")?.is_empty());
    f.mode("monitor:build-tests:watching:进入测试阶段").await;
    f.trigger(id).await?;
    f.done(id).await?;
    let notices = f.app.store.entities("schedule_notice")?;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0]["result"], "进入测试阶段");
    assert_eq!(notices[0]["status"], "changed");
    f.mode("monitor:build-approval:action_required:需要你确认部署")
        .await;
    f.trigger(id).await?;
    f.done(id).await?;
    assert_eq!(f.app.store.entities("schedule_notice")?.len(), 2);
    f.mode("monitor:build-approval:action_required:部署还在等待确认")
        .await;
    f.trigger(id).await?;
    f.done(id).await?;
    assert_eq!(f.app.store.entities("schedule_notice")?.len(), 2);
    f.mode("monitor:build-done:completed:监控目标已经完成")
        .await;
    f.trigger(id).await?;
    let completed = f.done(id).await?;
    assert_eq!(completed["enabled"], false);
    assert_eq!(completed["last_monitor_state"]["status"], "completed");
    assert_eq!(f.app.store.entities("schedule_notice")?.len(), 3);
    let calls = f.provider.seen.lock().await.len();
    schedules::tick(&f.app).await?;
    assert_eq!(f.provider.seen.lock().await.len(), calls);
    let mut definition = f.definition();
    definition["monitor_state_enabled"] = json!(true);
    let task = f.save(definition).await?;
    let id = task["id"].as_str().unwrap();
    f.mode("monitor:unreachable:error:无法可靠检查业务状态")
        .await;
    f.trigger(id).await?;
    let done = f.done(id).await?;
    assert_eq!(done["enabled"], false);
    assert_eq!(done["last_status"], "error");
    let mut definition = f.definition();
    definition["monitor_state_enabled"] = json!(true);
    let task = f.save(definition).await?;
    let id = task["id"].as_str().unwrap();
    f.mode("stable").await;
    f.trigger(id).await?;
    let invalid = f.done(id).await?;
    assert_eq!(invalid["enabled"], false);
    assert!(invalid["last_monitor_error"].is_string());
    Ok(())
}
#[tokio::test]
async fn heartbeat_real_same_thread_context_policy_dedup_and_legacy() -> Result<()> {
    let f = Fixture::new().await?;
    let first: RunRequest = serde_json::from_value(
        json!({"prompt":"ORIGINAL_THREAD_CONTEXT_KEPT","thread_id":"target","permission_mode":"read-only","execution_mode":"native","budget_seconds":20}),
    )?;
    let rid = f.app.start_run(first, None).await?;
    tokio::time::timeout(Duration::from_secs(20), async {
        while f.app.runtime.active.lock().await.contains_key(&rid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    let t = f.save(f.definition()).await?;
    let id = t["id"].as_str().unwrap();
    f.trigger(id).await?;
    let done = f.done(id).await?;
    assert_eq!(done["last_status"], "success", "{done}");
    assert_eq!(done["last_thread_id"], "target");
    assert_eq!(f.app.store.entities("thread")?.len(), 1);
    let wire = f.provider.seen.lock().await.last().unwrap().to_string();
    assert!(wire.contains("ORIGINAL_THREAD_CONTEXT_KEPT"));
    assert!(wire.contains("HEARTBEAT_CONTINUE"));
    assert_eq!(f.app.store.entities("schedule_notice")?.len(), 1);
    let before = f.provider.seen.lock().await.len();
    schedules::tick(&f.app).await?;
    assert_eq!(f.provider.seen.lock().await.len(), before);
    f.trigger(id).await?;
    f.done(id).await?;
    assert_eq!(
        f.app.store.entities("schedule_notice")?.len(),
        1,
        "same result remains quiet"
    );
    f.mode("changed").await;
    f.trigger(id).await?;
    f.done(id).await?;
    assert_eq!(f.app.store.entities("schedule_notice")?.len(), 2);
    let n = f.app.store.entities("schedule_notice")?.remove(0);
    schedules::acknowledge(&f.app, n["id"].as_str().unwrap()).await?;
    assert_eq!(
        f.app
            .store
            .entities("schedule_notice")?
            .iter()
            .filter(|n| n["read"] == false)
            .count(),
        1
    );
    let mut legacy = f.definition();
    legacy.as_object_mut().unwrap().remove("kind");
    legacy.as_object_mut().unwrap().remove("target_thread_id");
    let legacy = f.save(legacy).await?;
    let key = legacy["id"].as_str().unwrap();
    f.trigger(key).await?;
    let done = f.done(key).await?;
    assert_ne!(done["last_thread_id"], "target");
    assert_eq!(
        f.app.store.run(done["last_run_id"].as_str().unwrap())?["request"]["permission_mode"],
        "read-only"
    );
    Ok(())
}
#[tokio::test]
async fn heartbeat_busy_queue_revision_full_edit_and_single_claim() -> Result<()> {
    let f = Fixture::new().await?;
    let t = f.save(f.definition()).await?;
    let id = t["id"].as_str().unwrap();
    let request: RunRequest =
        serde_json::from_value(json!({"prompt":"busy fixture","thread_id":"target"}))?;
    let busy = f.app.store.create_run(&request, None)?;
    f.trigger(id).await?;
    assert_eq!(
        f.app.store.entity("schedule", id)?.unwrap()["last_status"],
        "deferred"
    );
    assert!(f.app.store.entities("schedule_occurrence")?.is_empty());
    f.app.store.finish(&busy, "completed", "done")?;
    f.app.store.put(
        "user_input",
        "queued",
        json!({"id":"queued","thread_id":"target","status":"pending","mode":"queue"}),
    )?;
    schedules::tick(&f.app).await?;
    assert!(f.app.store.entities("schedule_occurrence")?.is_empty());
    f.app.store.delete("user_input", "queued")?;
    let edited=schedules::save(&f.app,Some(id),&json!({"name":"edited","prompt":"new instructions","budget_tokens":20000,"notification_policy":"failed_runs_only","stop_on_success":true,"revision":t["revision"]}),None).await?;
    assert!(
        schedules::save(
            &f.app,
            Some(id),
            &json!({"enabled":false,"revision":t["revision"]}),
            None
        )
        .await
        .is_err()
    );
    assert_eq!(edited["budget_tokens"], 20000);
    // A user wins the chat after the scheduler's preflight but before start_run.
    let permit = f.app.configuration_gate.acquire().await?;
    let app = f.app.clone();
    let dispatch = tokio::spawn(async move { schedules::tick(&app).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.app.store.entity("schedule", id)?.unwrap()["last_status"] != "running" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let raced = f.app.store.create_run(&request, None)?;
    drop(permit);
    dispatch.await??;
    let deferred = f.app.store.entity("schedule", id)?.unwrap();
    assert_eq!(deferred["last_status"], "deferred");
    assert_eq!(deferred["enabled"], true);
    assert_eq!(deferred["next_run_at"], edited["next_run_at"]);
    f.app.store.finish(&raced, "completed", "user wins")?;
    let claims = f.app.store.entities("schedule_occurrence")?.len();
    f.mode("hold").await;
    let a = f.app.clone();
    let b = f.app.clone();
    let (x, y) = tokio::join!(schedules::tick(&a), schedules::tick(&b));
    x?;
    y?;
    assert_eq!(
        f.app.store.entities("schedule_occurrence")?.len(),
        claims + 1
    );
    assert!(
        schedules::save(&f.app, Some(id), &json!({"prompt":"racy edit"}), None)
            .await
            .is_err()
    );
    assert!(schedules::remove(&f.app, id, None).await.is_err());
    schedules::cancel(&f.app, id).await?;
    assert_eq!(f.done(id).await?["last_status"], "cancelled");
    assert!(f.app.runtime.active.lock().await.is_empty());
    assert!(f.app.runtime.interactions.lock().await.is_empty());
    schedules::remove(&f.app, id, None).await?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(f.app.store.entity("schedule", id)?.is_none());
    Ok(())
}
#[tokio::test]
async fn heartbeat_write_approval_attention_cancel_timeout_and_stop() -> Result<()> {
    for mode in [
        "approve",
        "deny",
        "cancel",
        "timeout",
        "token-budget",
        "stop",
    ] {
        let f = Fixture::new().await?;
        f.mode(if matches!(mode, "approve" | "deny" | "cancel") {
            "write"
        } else if mode == "timeout" {
            "hold"
        } else {
            ""
        })
        .await;
        let mut body = f.definition();
        body["permission_mode"] = json!("workspace-write");
        body["stop_on_success"] = json!(mode == "stop");
        if mode == "timeout" {
            body["budget_seconds"] = json!(2);
        }
        if mode == "token-budget" {
            body["budget_tokens"] = json!(1000);
        }
        let t = f.save(body).await?;
        let id = t["id"].as_str().unwrap();
        f.trigger(id).await?;
        if matches!(mode, "approve" | "deny" | "cancel") {
            let approval = tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    if let Some(a) = f
                        .app
                        .store
                        .entities("interaction")
                        .unwrap()
                        .into_iter()
                        .find(|i| i["status"] == "pending")
                    {
                        break a;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await?;
            assert!(!f.app.default_workspace.join("scheduled-effect").exists());
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert!(
                f.app
                    .store
                    .entities("schedule_notice")?
                    .iter()
                    .any(|n| n["reason"] == "attention")
            );
            if mode == "cancel" {
                schedules::cancel(&f.app, id).await?;
            } else {
                let client = reqwest::Client::new();
                let r = client
                    .post(format!(
                        "http://{}/api/approvals/{}",
                        f.app.runtime.address.lock().await,
                        approval["id"].as_str().unwrap()
                    ))
                    .json(&json!({"approved":mode=="approve"}))
                    .send()
                    .await?;
                ensure!(r.status().is_success(), "approval: {}", r.text().await?);
            }
        }
        let done = f.done(id).await?;
        assert_eq!(
            f.app.default_workspace.join("scheduled-effect").exists(),
            mode == "approve"
        );
        if mode == "stop" {
            assert_eq!(done["last_status"], "success", "{done}");
            assert_eq!(done["enabled"], false);
        } else if matches!(mode, "timeout" | "token-budget") {
            assert_eq!(done["last_run_status"], "paused");
            if mode == "token-budget" {
                assert!(f.provider.seen.lock().await.is_empty());
            }
            assert_eq!(done["enabled"], false);
        } else if mode == "cancel" {
            assert_eq!(done["last_run_status"], "cancelled");
        } else if mode == "deny" {
            assert_ne!(done["last_status"], "success");
            assert_eq!(done["enabled"], false);
        }
        assert!(
            f.app
                .store
                .entities("schedule_notice")?
                .iter()
                .filter(|n| n["reason"] == "attention")
                .all(|n| n["resolved"] == true)
        );
        assert!(f.app.runtime.interactions.lock().await.is_empty());
        assert!(f.app.runtime.active.lock().await.is_empty());
    }
    Ok(())
}
#[tokio::test]
async fn heartbeat_cold_occurrence_recovery_never_replays_or_accepts_late_completion() -> Result<()>
{
    let f = Fixture::new().await?;
    f.mode("hold").await;
    let t = f.save(f.definition()).await?;
    let id = t["id"].as_str().unwrap();
    f.trigger(id).await?;
    // Measure an in-flight cold recovery after the existing core readiness boundary.
    // This preserves the product's 20s child startup deadline and the 10s model wait.
    let rid = f.app.store.entity("schedule", id)?.unwrap()["last_run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if f.app
                .store
                .events(&rid, -1)?
                .iter()
                .any(|e| e["kind"] == "kernel_process_started")
            {
                return Ok::<_, anyhow::Error>(());
            }
            ensure!(
                f.app.store.run(&rid)?["status"] == "running",
                "kernel startup failed: {:?}",
                f.app.store.run(&rid)
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    tokio::time::timeout(Duration::from_secs(10), async {
        while f.provider.seen.lock().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|e| {
        anyhow::anyhow!(
            "{e}; task={:?}; runs={:?}",
            f.app.store.entity("schedule", id),
            f.app.store.runs(Some("target"))
        )
    })?;
    let before = f.provider.seen.lock().await.len();
    let recovered = Workbench::open_with_app_server(
        f.app.data.clone(),
        f.app.default_workspace.clone(),
        f.app.app_server_executable.clone(),
    )?;
    let t = recovered.store.entity("schedule", id)?.unwrap();
    assert_eq!(t["last_status"], "interrupted");
    assert_eq!(t["enabled"], false);
    assert!(t["last_run_id"].is_string());
    let occurrence = recovered.store.entities("schedule_occurrence")?.remove(0);
    assert_eq!(occurrence["status"], "interrupted");
    schedules::tick(&recovered).await?;
    assert_eq!(f.provider.seen.lock().await.len(), before);
    let rid = t["last_run_id"].as_str().unwrap();
    f.app.cancel_run(rid).await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(recovered.store.entity("schedule", id)?.unwrap(), t);
    assert_eq!(
        recovered
            .store
            .entity("schedule_occurrence", occurrence["id"].as_str().unwrap())?,
        Some(occurrence)
    );
    // Crash between durable claim and start_run has no confirmed run to resend.
    let mut t = t;
    t["last_status"] = json!("running");
    t["recovered_at"] = Value::Null;
    t["occurrence_id"] = json!("schedule-run-unstarted");
    t["last_run_id"] = Value::Null;
    f.app.store.put("schedule", id, t)?;
    let cold = Workbench::open_with_app_server(
        f.app.data.clone(),
        f.app.default_workspace.clone(),
        f.app.app_server_executable.clone(),
    )?;
    assert_eq!(
        cold.store.entity("schedule", id)?.unwrap()["enabled"],
        false
    );
    schedules::tick(&cold).await?;
    assert_eq!(f.provider.seen.lock().await.len(), before);
    Ok(())
}
#[tokio::test]
async fn heartbeat_api_validation_binding_and_cold_read_ack() -> Result<()> {
    let f = Fixture::new().await?;
    for patch in [
        json!({"permission_mode":"full-access"}),
        json!({"budget_tokens":null}),
        json!({"budget_seconds":0}),
        json!({"kind":"heartbeat","target_thread_id":""}),
        json!({"notification_policy":"none"}),
        json!({"enabled":"true"}),
        json!({"timezone":"invalid"}),
        json!({"kind":"cron","permission_mode":"workspace-write","target_thread_id":null}),
    ] {
        let mut b = f.definition();
        for (k, v) in patch.as_object().unwrap() {
            b[k] = v.clone();
        }
        assert!(f.save(b).await.is_err(), "{patch}");
    }
    assert!(f.app.store.entities("schedule")?.is_empty());
    let mut request = f.definition();
    request["request_id"] = json!("stable-create-request");
    let first = f.save(request.clone()).await?;
    let again = f.save(request.clone()).await?;
    assert_eq!(first, again);
    request["prompt"] = json!("changed uncertain creation");
    assert!(f.save(request).await.is_err());
    schedules::remove(&f.app, first["id"].as_str().unwrap(), None).await?;
    let mut legacy = f.definition();
    legacy["kind"] = json!("cron");
    legacy["target_thread_id"] = Value::Null;
    let mut legacy = f.save(legacy).await?;
    let legacy_id = legacy["id"].as_str().unwrap().to_owned();
    let root = f.app.default_workspace.join("preserved-worktree");
    std::fs::create_dir(&root)?;
    legacy["workspace_binding"]["workspace"] = json!(root);
    legacy["workspace_binding"]["isolation"] = json!("worktree");
    f.app.store.put("schedule", &legacy_id, legacy.clone())?;
    let edited = schedules::save(
        &f.app,
        Some(&legacy_id),
        &json!({"name":"edited worktree plan","kind":"cron","workspace_id":"default"}),
        None,
    )
    .await?;
    assert_eq!(edited["workspace_binding"], legacy["workspace_binding"]);
    let base = format!("http://{}", f.app.runtime.address.lock().await);
    let c = reqwest::Client::new();
    let r = c
        .post(format!("{base}/api/scheduled-tasks"))
        .json(&f.definition())
        .send()
        .await?;
    assert!(r.status().is_success());
    let task = r.json::<Value>().await?["task"].clone();
    let id = task["id"].as_str().unwrap();
    let r = c
        .patch(format!("{base}/api/scheduled-tasks/{id}"))
        .json(&json!({"enabled":false}))
        .send()
        .await?;
    assert!(r.status().is_success());
    let mut thread = f.app.store.entity("thread", "target")?.unwrap();
    thread["archived"] = json!(true);
    f.app.store.put("thread", "target", thread)?;
    assert!(
        schedules::save(&f.app, Some(id), &json!({"enabled":true}), None)
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn heartbeat_reconciles_claim_without_monitor_and_never_restarts_unknown_dispatch()
-> Result<()> {
    let f = Fixture::new().await?;
    let mut task = f.save(f.definition()).await?;
    let id = task["id"].as_str().unwrap().to_owned();
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"completed durable fixture","thread_id":"target","client_request_id":"schedule-run-reconcile"}),
    )?;
    let rid = f
        .app
        .store
        .create_run_idempotent(&request, None, Some("fixture-fingerprint"))?;
    f.app.store.finish(&rid, "completed", "confirmed result")?;
    task["last_status"] = json!("running");
    task["occurrence_id"] = json!("schedule-run-reconcile");
    task["last_run_id"] = Value::Null;
    task["last_thread_id"] = json!("target");
    f.app.store.put("schedule", &id, task)?;
    schedules::tick(&f.app).await?;
    let mut task = f.app.store.entity("schedule", &id)?.unwrap();
    assert_eq!(task["last_status"], "success");
    assert_eq!(task["last_run_id"], rid);
    assert!(f.provider.seen.lock().await.is_empty());
    task["last_status"] = json!("running");
    task["occurrence_id"] = json!("schedule-run-unknown");
    task["last_run_id"] = Value::Null;
    f.app.store.put("schedule", &id, task)?;
    schedules::tick(&f.app).await?;
    let task = f.app.store.entity("schedule", &id)?.unwrap();
    assert_eq!(task["enabled"], false);
    assert_eq!(task["last_run_status"], "interrupted");
    assert_eq!(f.app.store.runs(Some("target"))?.len(), 1);
    Ok(())
}
