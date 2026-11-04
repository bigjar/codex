#![allow(clippy::unwrap_used)]
use anyhow::{Context, Result, ensure};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use codex_workbench::{
    Workbench, mcp_elicitation as elicitation,
    policy::Progress,
    runtime::{Budget, RunContext},
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tower::ServiceExt;
fn form() -> Value {
    json!({"mode":"form","message":"Fixture form","connector":{"id":"fixture","name":"Local MCP"},"schema":elicitation::schema(&json!({"type":"object","properties":{"name":{"type":"string","minLength":2},"count":{"type":"integer","minimum":0,"maximum":10},"confirm":{"type":"boolean"},"tags":{"type":"array","items":{"enum":["a","b"]},"minItems":1}},"required":["name","count","confirm"]})).unwrap()})
}
async fn fixture() -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let t = tempfile::tempdir()?;
    std::fs::create_dir(t.path().join("root"))?;
    let app = Workbench::open(t.path().join("data"), t.path().join("root"))?;
    let request: RunRequest =
        serde_json::from_value(json!({"prompt":"fixture","thread_id":"main","budget_seconds":60}))?;
    let rid = app.store.create_run(&request, None)?;
    let model = app.model.lock().await.clone();
    let ctx = Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        root: app.default_workspace.clone(),
        model,
        app,
        rid,
        agent_id: None,
        request,
        cancel: tokio_util::sync::CancellationToken::new(),
        run_cancel: tokio_util::sync::CancellationToken::new(),
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({}),
    });
    Ok((t, ctx))
}
fn start(ctx: &Arc<RunContext>, timeout: Duration) -> tokio::task::JoinHandle<Result<Value>> {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let mut payload = form();
        payload["run_id"] = json!(ctx.rid);
        payload["thread_id"] = json!(ctx.request.thread_id);
        ctx.interact_for("mcp_elicitation", payload, Some(timeout))
            .await
    })
}
async fn pending(ctx: &RunContext) -> Result<Value> {
    for _ in 0..100 {
        if let Some(record) = ctx
            .app
            .store
            .entities("interaction")?
            .into_iter()
            .find(|v| v["status"] == "pending")
        {
            return Ok(record);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    anyhow::bail!("no pending interaction")
}
async fn api(ctx: &RunContext, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    let response = codex_workbench::api::router(ctx.app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/{path}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    Ok((
        response.status().as_u16(),
        serde_json::from_slice(&to_bytes(response.into_body(), 100000).await?)?,
    ))
}
#[test]
fn typed_flat_forms_reject_unsupported_schemas_and_validate_replies() -> Result<()> {
    let payload = form();
    for content in [
        json!({"name":"ok","count":0,"confirm":false}),
        json!({"name":"ok","count":1,"confirm":true,"tags":["a"]}),
    ] {
        assert_eq!(
            elicitation::response(&payload, &json!({"action":"accept","content":content}))?["content"],
            content
        )
    }
    for content in [
        json!({"name":"x","count":1,"confirm":true}),
        json!({"name":"ok","count":"1","confirm":true}),
        json!({"name":"ok","count":1}),
        json!({"name":"ok","count":1,"confirm":false,"unknown":"no"}),
        json!({"name":"ok","count":1,"confirm":false,"tags":["a","a"]}),
    ] {
        assert!(
            elicitation::response(&payload, &json!({"action":"accept","content":content})).is_err()
        )
    }
    for schema in [
        json!({"type":"object","properties":{"secret":{"type":"string","format":"password"}}}),
        json!({"type":"object","properties":{"x":{"$ref":"https://invalid.example/schema"}}}),
        json!({"type":"object","properties":{"nested":{"type":"object"}}}),
        json!({"type":"object","properties":{"a":{"type":"array","items":{"enumNames":[{}],"enum":["a"]}}}}),
    ] {
        assert!(elicitation::schema(&schema).is_err())
    }
    assert!(
        elicitation::response(
            &payload,
            &json!({"action":"cancel","content":{"secret":"no"}})
        )
        .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn form_draft_response_scope_idempotency_and_approval_isolation() -> Result<()> {
    let (_t, ctx) = fixture().await?;
    let task = start(&ctx, Duration::from_secs(10));
    let item = pending(&ctx).await?;
    let id = item["id"].as_str().unwrap();
    let path = format!("elicitations/{id}");
    let scope = json!({"run_id":ctx.rid,"thread_id":"main"});
    let wrong = json!({"run_id":"other","thread_id":"main","action":"cancel"});
    assert_eq!(api(&ctx, "POST", &path, wrong).await?.0, 400);
    for prefix in ["approvals", "questions"] {
        assert_eq!(
            api(
                &ctx,
                "POST",
                &format!("{prefix}/{id}"),
                json!({"approved":true,"answers":{}})
            )
            .await?
            .0,
            400
        )
    }
    let invalid =
        json!({"run_id":ctx.rid,"thread_id":"main","action":"accept","content":{"name":"x"}});
    assert_eq!(api(&ctx, "POST", &path, invalid).await?.0, 400);
    assert!(ctx.app.runtime.interactions.lock().await.contains_key(id));
    let patch = json!({"run_id":ctx.rid,"thread_id":"main","revision":0,"data":{"name":"pa","count":"0","confirm":false}});
    let saved = api(&ctx, "PATCH", &path, patch.clone()).await?;
    assert_eq!(saved.0, 200, "{}", saved.1);
    assert_eq!(saved.1["revision"], 1);
    assert_eq!(api(&ctx, "PATCH", &path, patch).await?.0, 409);
    let get = format!("{path}?run_id={}&thread_id=main", ctx.rid);
    let reloaded = api(&ctx, "GET", &get, Value::Null).await?.1;
    assert_eq!(reloaded["draft"], saved.1["draft"]);
    let body = json!({"run_id":scope["run_id"],"thread_id":"main","action":"accept","content":{"name":"passed","count":0,"confirm":false}});
    assert_eq!(api(&ctx, "POST", &path, body.clone()).await?.0, 200);
    assert_eq!(task.await??["content"], body["content"]);
    assert_eq!(api(&ctx, "POST", &path, body).await?.0, 200);
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "running");
    Ok(())
}
#[tokio::test]
async fn timeout_cancel_drop_and_parallel_waiters_do_not_leave_routes() -> Result<()> {
    let (_t, ctx) = fixture().await?;
    let timeout = start(&ctx, Duration::from_millis(50));
    let id = pending(&ctx).await?["id"].as_str().unwrap().to_owned();
    assert_eq!(timeout.await??["action"], "cancel");
    assert_eq!(
        ctx.app.store.entity("interaction", &id)?.unwrap()["status"],
        "timed_out"
    );
    let one = start(&ctx, Duration::from_secs(10));
    let item = pending(&ctx).await?;
    let id = item["id"].as_str().unwrap().to_owned();
    let two = start(&ctx, Duration::from_secs(10));
    for _ in 0..100 {
        if ctx.app.runtime.interactions.lock().await.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    one.abort();
    let _ = one.await;
    for _ in 0..100 {
        if ctx.app.store.entity("interaction", &id)?.unwrap()["status"] == "interrupted" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "waiting");
    assert_eq!(ctx.app.runtime.interactions.lock().await.len(), 1);
    ctx.cancel.cancel();
    assert!(two.await?.is_err());
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "running");
    let old = api(
        &ctx,
        "POST",
        &format!("elicitations/{id}"),
        json!({"run_id":ctx.rid,"thread_id":"main","action":"cancel"}),
    )
    .await?;
    assert_eq!(old.0, 400);
    Ok(())
}
#[tokio::test]
async fn restart_marks_pending_as_interrupted_and_does_not_replay() -> Result<()> {
    let (_t, ctx) = fixture().await?;
    let task = start(&ctx, Duration::from_secs(10));
    let item = pending(&ctx).await?;
    let restarted = Workbench::open(ctx.app.data.clone(), ctx.root.clone())?;
    let stored = restarted
        .store
        .entity("interaction", item["id"].as_str().unwrap())?
        .unwrap();
    assert_eq!(stored["status"], "interrupted");
    ensure!(restarted.runtime.interactions.lock().await.is_empty());
    task.abort();
    let _ = task.await;
    Ok(())
}

struct McpServer {
    child: tokio::process::Child,
    url: String,
}
impl Drop for McpServer {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}
impl McpServer {
    async fn start() -> Result<Self> {
        use tokio::io::AsyncBufReadExt;
        let mut child = tokio::process::Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/mcp_elicitation.cjs"
            ))
            .arg("--http")
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut line = String::new();
        tokio::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .await?;
        ensure!(
            line.starts_with("http://127.0.0.1:"),
            "fixture startup: {line}"
        );
        Ok(Self {
            child,
            url: line.trim().into(),
        })
    }
    async fn state(&self) -> Result<Value> {
        Ok(reqwest::get(self.url.replace("/mcp", "/__state"))
            .await?
            .json()
            .await?)
    }
}
async fn answer(ctx: &RunContext, action: &str) -> Result<Value> {
    let item = pending(ctx).await?;
    let mut body = json!({"run_id":ctx.rid,"thread_id":ctx.request.thread_id,"action":action});
    if action == "accept" && item["payload"]["mode"] == "form" {
        body["content"] = json!({"name":"passed","count":0,"confirm":false,"tags":["b"]});
    }
    let response = api(
        ctx,
        "POST",
        &format!("elicitations/{}", item["id"].as_str().unwrap()),
        body,
    )
    .await?;
    ensure!(response.0 == 200, "{}", response.1);
    Ok(item)
}
#[tokio::test]
async fn real_http_forms_modern_continuation_url_decline_cancel_and_active_timeout() -> Result<()> {
    let server = McpServer::start().await?;
    for (scenario, action) in [
        ("form", "accept"),
        ("modern", "accept"),
        ("url", "decline"),
        ("form", "cancel"),
    ] {
        let (_t, ctx) = fixture().await?;
        let connector = json!({"id":"fixture","name":"Local MCP","url":server.url,"protocol":if scenario=="modern"{"2026-07-28"}else{"2025-03-26"}});
        let session = Arc::new(
            codex_workbench::mcp::open_for(
                &ctx.app,
                &connector,
                Some(&ctx),
                ctx.cancel.clone(),
                None,
            )
            .await?,
        );
        let call = session.clone();
        let task = tokio::spawn(async move {
            call.call_tool("form_fixture", json!({"scenario":scenario}))
                .await
        });
        let item = pending(&ctx).await?;
        assert_eq!(item["payload"]["mcp_request_id"], "form");
        if scenario == "form" && action == "accept" {
            tokio::time::sleep(Duration::from_secs(31)).await;
            ensure!(
                !task.is_finished(),
                "human wait consumed active tool timeout"
            );
        }
        answer(&ctx, action).await?;
        let result = task
            .await?
            .with_context(|| format!("scenario {scenario}: {}", server.url))?;
        let reply: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(reply["action"], action);
        if action == "accept" {
            assert_eq!(reply["content"]["count"], 0);
            assert_eq!(reply["content"]["confirm"], false);
        }
        assert!(
            session
                .call_tool("form_fixture", json!({"scenario":"form"}))
                .await
                .is_err()
        );
        session.close().await;
        ensure!(
            ctx.app.runtime.interactions.lock().await.is_empty(),
            "dangling interaction"
        );
    }
    let state = server.state().await?;
    assert_eq!(state["calls"].as_array().unwrap().len(), 5);
    assert_eq!(state["replies"].as_array().unwrap().len(), 4);
    assert!(state["capabilities"][0]["elicitation"]["form"].is_object());
    Ok(())
}
#[tokio::test]
async fn real_http_server_cancellation_authority_revocation_and_invalid_form_cleanup() -> Result<()>
{
    use std::sync::atomic::{AtomicBool, Ordering};
    for mode in ["server", "authority", "invalid"] {
        let server = McpServer::start().await?;
        let (_t, ctx) = fixture().await?;
        let allowed = Arc::new(AtomicBool::new(true));
        let check = allowed.clone();
        let session = Arc::new(
            codex_workbench::mcp::open_for(
                &ctx.app,
                &json!({"id":"fixture","url":server.url}),
                Some(&ctx),
                ctx.cancel.clone(),
                Some(Arc::new(move || {
                    ensure!(check.load(Ordering::SeqCst), "revoked");
                    Ok(())
                })),
            )
            .await?,
        );
        let call = session.clone();
        let task = tokio::spawn(async move {
            call.call_tool(
                "form_fixture",
                json!({"scenario":if mode=="invalid"{"invalid"}else{"form"}}),
            )
            .await
        });
        if mode != "invalid" {
            let item = pending(&ctx).await?;
            if mode == "server" {
                reqwest::get(server.url.replace("/mcp", "/__cancel")).await?;
            } else {
                allowed.store(false, Ordering::SeqCst);
            }
            for _ in 0..200 {
                if ctx
                    .app
                    .store
                    .entity("interaction", item["id"].as_str().unwrap())?
                    .unwrap()["status"]
                    != "pending"
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .with_context(|| format!("mode {mode}"))??;
        session.close().await;
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    }
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn real_stdio_form_reply_and_session_cancellation() -> Result<()> {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()?;
    let node = String::from_utf8(node.stdout)?.trim().to_owned();
    for action in ["accept", "cancel-session"] {
        let (_t, ctx) = fixture().await?;
        let script = ctx.root.join("mcp.cjs");
        std::fs::write(&script, include_str!("fixtures/mcp_elicitation.cjs"))?;
        let pid = ctx.root.join("pid");
        let connector = json!({"id":"stdio","name":"Stdio MCP","transport":"stdio","command":node,"args":[script],"workspace_id":"default","launch_approved":true,"env":{"FIXTURE_PID":pid}});
        let session = Arc::new(
            codex_workbench::mcp::open_for(
                &ctx.app,
                &connector,
                Some(&ctx),
                ctx.cancel.clone(),
                None,
            )
            .await?,
        );
        let call = session.clone();
        let task = tokio::spawn(async move {
            call.call_tool("form_fixture", json!({"scenario":"form"}))
                .await
        });
        pending(&ctx).await?;
        if action == "accept" {
            answer(&ctx, "accept").await?;
            assert!(task.await?.is_ok());
        } else {
            session.close().await;
            assert!(task.await?.is_err());
        }
        session.close().await;
        for _ in 0..100 {
            if ctx.app.runtime.interactions.lock().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        let process = std::fs::read_to_string(pid)?;
        for _ in 0..100 {
            if !std::process::Command::new("kill")
                .args(["-0", process.trim()])
                .stderr(std::process::Stdio::null())
                .status()?
                .success()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !std::process::Command::new("kill")
                .args(["-0", process.trim()])
                .stderr(std::process::Stdio::null())
                .status()?
                .success(),
            "stdio process remains"
        );
    }
    Ok(())
}

#[tokio::test]
async fn parallel_sessions_reusing_wire_ids_keep_independent_form_ownership() -> Result<()> {
    let server = McpServer::start().await?;
    let (_t, ctx) = fixture().await?;
    let connector = json!({"id":"fixture","name":"Same connector","url":server.url});
    let mut sessions = Vec::new();
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let session = Arc::new(
            codex_workbench::mcp::open_for(
                &ctx.app,
                &connector,
                Some(&ctx),
                ctx.cancel.clone(),
                None,
            )
            .await?,
        );
        let call = session.clone();
        tasks.push(tokio::spawn(async move {
            call.call_tool("form_fixture", json!({"scenario":"form"}))
                .await
        }));
        sessions.push(session);
    }
    let mut items = Vec::new();
    for _ in 0..200 {
        items = ctx
            .app
            .store
            .entities("interaction")?
            .into_iter()
            .filter(|i| i["status"] == "pending")
            .collect::<Vec<_>>();
        if items.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(items.len(), 2);
    assert_ne!(items[0]["id"], items[1]["id"]);
    assert_eq!(
        items[0]["payload"]["mcp_request_id"],
        items[1]["payload"]["mcp_request_id"]
    );
    answer(&ctx, "cancel").await?;
    for _ in 0..100 {
        if ctx.app.runtime.interactions.lock().await.len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "waiting");
    answer(&ctx, "accept").await?;
    for task in tasks {
        task.await??;
    }
    for session in sessions {
        session.close().await;
    }
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "running");
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 2);
    Ok(())
}

#[tokio::test]
async fn real_deadline_returns_cancel_and_failed_continuation_cannot_restart_tool() -> Result<()> {
    for scenario in ["deadline", "modern-failure"] {
        let server = McpServer::start().await?;
        let (_t, mut ctx) = fixture().await?;
        if scenario == "deadline" {
            Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 1;
        }
        let session=Arc::new(codex_workbench::mcp::open_for(&ctx.app,&json!({"id":"fixture","url":server.url,"protocol":if scenario=="modern-failure"{"2026-07-28"}else{"2025-03-26"}}),Some(&ctx),ctx.cancel.clone(),None).await?);
        let call = session.clone();
        let task = tokio::spawn(async move {
            call.call_tool("form_fixture", json!({"scenario":scenario}))
                .await
        });
        let item = pending(&ctx).await?;
        if scenario == "modern-failure" {
            answer(&ctx, "accept").await?;
            let result = tokio::time::timeout(Duration::from_secs(5), task).await??;
            assert!(result.is_err());
            assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 2);
        } else {
            let result = tokio::time::timeout(Duration::from_secs(5), task).await???;
            let reply: Value =
                serde_json::from_str(result["content"][0]["text"].as_str().unwrap())?;
            assert_eq!(reply["action"], "cancel");
            assert_eq!(
                ctx.app
                    .store
                    .entity("interaction", item["id"].as_str().unwrap())?
                    .unwrap()["status"],
                "timed_out"
            );
            assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
        }
        session.close().await;
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}
