#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
use anyhow::Result;
use codex_workbench::{
    Workbench,
    policy::Progress,
    ptc,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

fn fixture(permission: &str) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    let app = Workbench::open(data, root)?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","thread_id":"fixture","permission_mode":permission,"execution_mode":"native"}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let capabilities = codex_workbench::integrations::snapshot(&app, "default")?;
    let model = app.model.try_lock().unwrap().clone();
    let ctx = Arc::new(RunContext {
        root: app.default_workspace.clone(),
        model,
        app,
        rid,
        request,
        cancel: tokio_util::sync::CancellationToken::new(),
        started: Instant::now(),
        progress: Mutex::new(Progress::default()),
        observed: Mutex::new(HashMap::new()),
        grants: Mutex::new(HashSet::new()),
        criteria: Mutex::new(Vec::new()),
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Mutex::new(None),
        used_tokens: std::sync::atomic::AtomicU64::new(0),
        capabilities,
    });
    Ok((temp, ctx))
}
#[tokio::test]
async fn ptc_short_circuits_and_retains_python_shapes() -> Result<()> {
    let (_temp, ctx) = fixture("read-only")?;
    let result=ptc::run(ctx,"a = False and call_tool('read_file', {'path': 'missing'})\nb = True or call_tool('read_file', {'path': 'missing'})\nresult = {'a': a, 'b': b, 'sum': sum([1, 2, 3]), 'tail': 'abcd'[1:3]}","outer").await?;
    assert_eq!(result, json!({"a":false,"b":true,"sum":6,"tail":"bc"}));
    Ok(())
}
#[tokio::test]
async fn ptc_rejects_mutation_in_parallel_before_effects() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write")?;
    assert!(ptc::run(ctx.clone(),"result = parallel([tool_call('apply_patch', {'path':'a','old_text':'','new_text':'bad'})])","outer").await.is_err());
    assert!(!ctx.root.join("a").exists());
    Ok(())
}
#[tokio::test]
async fn observed_versions_and_restore_protect_user_edits() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write")?;
    std::fs::write(ctx.root.join("a.txt"), "first\r\n")?;
    tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"a.txt"}),
        "read",
        None,
    )
    .await?;
    ctx.grants.lock().await.insert("apply_patch".into());
    ctx.grants.lock().await.insert("edit_restore".into());
    let edit = tools::dispatch(
        ctx.clone(),
        "apply_patch",
        json!({"path":"a.txt","old_text":"first","new_text":"second"}),
        "edit",
        None,
    )
    .await?;
    assert_eq!(edit["ok"], true);
    assert_eq!(std::fs::read(ctx.root.join("a.txt"))?, b"second\r\n");
    std::fs::write(ctx.root.join("a.txt"), "user modification")?;
    let result = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":edit["result"]["edit_id"]}),
        "restore",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false);
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("a.txt"))?,
        "user modification"
    );
    Ok(())
}
#[tokio::test]
async fn read_only_rejects_writes_but_allows_todos() -> Result<()> {
    let (_temp, ctx) = fixture("read-only")?;
    assert!(
        tools::dispatch(
            ctx.clone(),
            "apply_patch",
            json!({"path":"a","old_text":"","new_text":"x"}),
            "write",
            None
        )
        .await
        .is_err()
    );
    let plan = tools::dispatch(
        ctx,
        "todo_write",
        json!({"items":[{"content":"read","status":"pending"}]}),
        "todo",
        None,
    )
    .await?;
    assert_eq!(plan["ok"], true);
    Ok(())
}
#[tokio::test]
async fn approval_rejection_cannot_execute_an_edit() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write")?;
    let app = ctx.app.clone();
    let rid = ctx.rid.clone();
    let actor = tokio::spawn(tools::dispatch(
        ctx.clone(),
        "apply_patch",
        json!({"path":"a","old_text":"","new_text":"x"}),
        "write",
        None,
    ));
    let id = loop {
        let interaction = app
            .store
            .entities("interaction")?
            .into_iter()
            .find(|i| i["run_id"] == rid && i["status"] == "pending");
        if let Some(i) = interaction {
            break i["id"].as_str().unwrap().to_string();
        }
        tokio::task::yield_now().await;
    };
    app.runtime
        .interactions
        .lock()
        .await
        .remove(&id)
        .unwrap()
        .send(json!({"approved":false}))
        .unwrap();
    let result = actor.await??;
    assert_eq!(result["ok"], false);
    assert!(!ctx.root.join("a").exists());
    Ok(())
}
#[test]
fn final_result_and_terminal_event_commit_together() -> Result<()> {
    let (_temp, ctx) = fixture("read-only")?;
    ctx.app.store.finalize(
        &ctx.rid,
        "completed",
        "answer",
        json!({"thread_id":"fixture"}),
    )?;
    assert_eq!(ctx.app.store.run(&ctx.rid)?["status"], "completed");
    assert_eq!(
        ctx.app.store.events(&ctx.rid, -1)?.last().unwrap()["kind"],
        "run_complete"
    );
    assert_eq!(ctx.app.store.messages("fixture")?.len(), 2);
    Ok(())
}
#[test]
fn child_scopes_cannot_execute_or_delegate() {
    assert!(!tools::child_allowed("run_command", "research"));
    assert!(!tools::child_allowed("subagent", "research"));
    assert!(!tools::child_allowed("web_fetch", "review"));
    assert!(tools::child_allowed("read_file", "review"));
}
#[tokio::test]
async fn ptc_cannot_reset_its_limits_by_nesting_the_interpreter() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write")?;
    assert!(
        ptc::run(
            ctx,
            "result = call_tool('run_code', {'code': 'result = 1'})",
            "outer"
        )
        .await
        .is_err()
    );
    Ok(())
}
#[test]
fn repeated_ptc_errors_without_inner_calls_trigger_stall_detection() {
    let mut progress = Progress::default();
    for _ in 0..5 {
        progress.effect(
            "run_code",
            &json!({"code":"import os"}),
            &json!({"ok":false,"error":"forbidden"}),
        );
        progress.next_round();
    }
    assert_eq!(progress.stalled_rounds, 4);
}
#[test]
fn malformed_or_truncated_provider_results_are_not_successful() {
    assert!(
        codex_workbench::gateway::response_events(
            &json!({"choices":[{"finish_reason":"length","message":{"content":"partial"}}]})
        )
        .is_err()
    );
    assert!(codex_workbench::gateway::response_events(&Value::Null).is_err());
}

#[tokio::test]
async fn literal_search_globs_and_line_ranges_preserve_the_tool_contract() -> Result<()> {
    let (_temp, ctx) = fixture("read-only")?;
    std::fs::create_dir(ctx.root.join("src"))?;
    std::fs::write(ctx.root.join("AGENTS.md"), "root rule")?;
    std::fs::write(ctx.root.join("src/AGENTS.md"), "closer rule")?;
    std::fs::write(
        ctx.root.join("src/a.rs"),
        "One\r\nLiteral [token]\r\nthree\r\n",
    )?;
    let read = tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"src/a.rs","start_line":2,"end_line":2}),
        "read",
        None,
    )
    .await?;
    assert_eq!(read["result"]["content"], "Literal [token]\r\n");
    assert_eq!(read["result"]["total_lines"], 3);
    assert!(
        read["result"]["project_rules"]
            .as_str()
            .unwrap()
            .contains("closer rule")
    );
    let glob = tools::dispatch(
        ctx.clone(),
        "glob",
        json!({"pattern":"**/*.rs"}),
        "glob",
        None,
    )
    .await?;
    assert_eq!(glob["result"]["matches"], json!(["src/a.rs"]));
    let search = tools::dispatch(
        ctx,
        "search_files",
        json!({"query":"[TOKEN]","max_results":1}),
        "search",
        None,
    )
    .await?;
    assert_eq!(search["result"]["matches"].as_array().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn move_history_restores_only_the_unchanged_moved_file() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write")?;
    std::fs::write(ctx.root.join("a"), "contents")?;
    tools::dispatch(ctx.clone(), "read_file", json!({"path":"a"}), "read", None).await?;
    ctx.grants.lock().await.insert("move_file".into());
    ctx.grants.lock().await.insert("edit_restore".into());
    let moved = tools::dispatch(
        ctx.clone(),
        "move_file",
        json!({"source":"a","destination":"b"}),
        "move",
        None,
    )
    .await?;
    assert_eq!(moved["ok"], true);
    assert!(!ctx.root.join("a").exists());
    let restored = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":moved["result"]["edit_id"]}),
        "restore",
        None,
    )
    .await?;
    assert_eq!(restored["ok"], true);
    assert_eq!(std::fs::read_to_string(ctx.root.join("a"))?, "contents");
    assert!(!ctx.root.join("b").exists());
    Ok(())
}

struct McpFixture {
    calls: std::sync::atomic::AtomicUsize,
    fail: bool,
}
async fn mcp_endpoint(
    axum::extract::State(state): axum::extract::State<Arc<McpFixture>>,
    headers: axum::http::HeaderMap,
    axum::Json(request): axum::Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    assert_eq!(headers["authorization"], "Bearer fixture-secret");
    let result = match request["method"].as_str().unwrap_or("") {
        "initialize" => {
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
        }
        "notifications/initialized" => return axum::http::StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            json!({"tools":[{"name":"read","description":"read fixture","inputSchema":{"type":"object","properties":{"value":{"$ref":"#/$defs/text"}},"$defs":{"text":{"type":"string"}}}}]})
        }
        "tools/call" => {
            state
                .calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if state.fail {
                return axum::http::StatusCode::BAD_GATEWAY.into_response();
            }
            json!({"content":[{"type":"text","text":"MCP fixture result"}]})
        }
        _ => panic!("unknown MCP request"),
    };
    (
        [
            ("content-type", "text/event-stream"),
            ("Mcp-Session-Id", "fixture-session"),
        ],
        format!(
            "data: {}\n\ndata: {}\n\n",
            json!({"jsonrpc":"2.0","method":"notifications/progress","params":{}}),
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
        ),
    )
        .into_response()
}
async fn mcp_fixture(
    ctx: &mut Arc<RunContext>,
    fail: bool,
    policy: &str,
) -> Result<(
    tokio::task::JoinHandle<std::io::Result<()>>,
    Arc<McpFixture>,
    String,
)> {
    let state = Arc::new(McpFixture {
        calls: std::sync::atomic::AtomicUsize::new(0),
        fail,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    let router = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::post(mcp_endpoint)
                .delete(|| async { axum::http::StatusCode::NO_CONTENT }),
        )
        .with_state(state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await });
    ctx.app.store.put("connector","fixture",json!({"id":"fixture","name":"fixture","url":url,"token":"fixture-secret","tools":[],"connected":false}))?;
    ctx.app.store.put(
        "plugin",
        "fixture",
        json!({"id":"fixture","global_enabled":true,"connector":true,"connector_id":"fixture"}),
    )?;
    codex_workbench::integrations::connect(&ctx.app, "fixture").await?;
    let mut c = ctx.app.store.entity("connector", "fixture")?.unwrap();
    c["tools"][0]["policy"] = json!(policy);
    ctx.app.store.put("connector", "fixture", c)?;
    let captured = codex_workbench::integrations::snapshot(&ctx.app, "default")?;
    let name = captured["tools"][0]["name"].as_str().unwrap().to_string();
    Arc::get_mut(ctx).unwrap().capabilities = captured;
    Ok((server, state, name))
}
#[tokio::test]
async fn mcp_read_tools_respect_frozen_authority_and_sse_response_identity() -> Result<()> {
    let (_temp, mut ctx) = fixture("read-only")?;
    let (server, state, name) = mcp_fixture(&mut ctx, false, "read").await?;
    let value = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp1", None).await?;
    assert_eq!(value["ok"], true);
    assert!(value.to_string().contains("MCP fixture result"));
    ctx.app.store.put(
        "plugin",
        "fixture",
        json!({"id":"fixture","global_enabled":false,"connector":true,"connector_id":"fixture"}),
    )?;
    let blocked = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp2", None).await?;
    assert_eq!(blocked["ok"], false);
    assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    Ok(())
}
#[tokio::test]
async fn mcp_unknown_effects_block_replay_and_completion() -> Result<()> {
    let (_temp, mut ctx) = fixture("workspace-write")?;
    let (server, state, name) = mcp_fixture(&mut ctx, true, "approval").await?;
    ctx.grants
        .lock()
        .await
        .insert(format!("{name}:{}", json!({"value":"x"})));
    let value = tools::dispatch(ctx.clone(), &name, json!({"value":"x"}), "mcp1", None).await?;
    assert_eq!(value["outcome_unknown"], true);
    assert!(ctx.progress.lock().await.blocked());
    assert!(
        tools::dispatch(ctx, &name, json!({"value":"x"}), "mcp2", None)
            .await
            .is_err()
    );
    assert_eq!(state.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    Ok(())
}
