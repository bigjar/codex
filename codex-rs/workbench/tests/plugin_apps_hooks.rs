#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use codex_workbench::{
    Workbench, mcp_apps as apps,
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
async fn fixture() -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let t = tempfile::tempdir()?;
    std::fs::create_dir(t.path().join("root"))?;
    let app = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_codex-workbench")),
    )?;
    let request: RunRequest =
        serde_json::from_value(json!({"prompt":"fixture","thread_id":"main","budget_seconds":60}))?;
    let rid = app.store.create_run(&request, None)?;
    let mut model = app.model.lock().await.clone();
    model.model = "fixture".into();
    model.base_url = Some("http://127.0.0.1:1/v1".into());
    app.store.put(
        "thread",
        "main",
        json!({"id":"main","workspace_id":"default","isolation":"shared"}),
    )?;
    app.model.lock().await.model = "fixture".into();
    app.model.lock().await.base_url = Some("http://127.0.0.1:1/v1".into());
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
async fn wait_pid(ctx: &RunContext, name: &str) -> Result<i32> {
    for _ in 0..200 {
        if let Some(pid) = std::fs::read_to_string(ctx.root.join(name))
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .filter(|n| *n > 0)
        {
            return Ok(pid);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!("有效PID未就绪：{name}")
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
                "/tests/fixtures/mcp_apps.cjs"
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
async fn install(ctx: &mut Arc<RunContext>, server: &McpServer) -> Result<()> {
    let app = ctx.app.clone();
    app.store.put(
        "connector",
        "fixture",
        json!({"id":"fixture","name":"Fixture Apps","url":server.url,"connected":false,"tools":[]}),
    )?;
    crate_plugin(&app)?;
    codex_workbench::integrations::connect(&app, "fixture").await?;
    let snapshot = codex_workbench::integrations::snapshot(&app, "default").await?;
    Arc::get_mut(ctx).unwrap().capabilities = snapshot;
    Ok(())
}
fn crate_plugin(app: &Workbench) -> Result<()> {
    app.store.put("plugin","fixture-plugin",json!({"id":"fixture-plugin","name":"Fixture Apps","version":"1","connector":true,"connector_id":"fixture","global_enabled":true,"skills":[]}))
}
async fn grant_read(ctx: &mut Arc<RunContext>) -> Result<()> {
    let mut c = ctx.app.store.entity("connector", "fixture")?.unwrap();
    for t in c["tools"].as_array_mut().unwrap() {
        t["policy"] = json!("read");
    }
    ctx.app.store.put("connector", "fixture", c)?;
    Arc::get_mut(ctx).unwrap().capabilities =
        codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
    Ok(())
}
async fn wait_run(ctx: &RunContext, rid: &str) -> Result<Value> {
    for _ in 0..1000 {
        let run = ctx.app.store.run(rid)?;
        if !matches!(run["status"].as_str(), Some("running" | "waiting")) {
            return Ok(run);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!("run did not settle")
}
#[test]
fn metadata_visibility_bounded_html_and_hook_schema() -> Result<()> {
    assert!(
        apps::validate_metadata(&json!({"_meta":{"ui":{"resourceUri":"https://invalid"}}}))
            .is_err()
    );
    assert!(apps::validate_metadata(&json!({"_meta":{"ui":{"visibility":["unknown"]}}})).is_err());
    let r = json!({"contents":[{"uri":"ui://x","mimeType":"text/html;profile=mcp-app","text":"<h1>hello</h1>"}]});
    assert!(apps::html_snapshot(&r, "ui://x").is_ok());
    assert!(apps::html_snapshot(&r, "ui://other").is_err());
    let mut bad = r;
    bad["contents"][0]["_meta"] =
        json!({"ui":{"csp":{"connectDomains":["https://example.invalid"]}}});
    assert!(apps::html_snapshot(&bad, "ui://x").is_ok());
    bad["contents"][0]["_meta"]["ui"]["csp"]["connectDomains"] =
        json!(["https://example.invalid/path"]);
    assert!(apps::html_snapshot(&bad, "ui://x").is_err());
    assert!(codex_workbench::plugin_hooks::validate(&json!({"SessionEnd":[]})).is_ok());
    for hook in [
        json!({"UnknownNativeEvent":[]}),
        json!({"PreToolUse":[{"hooks":[{"type":"command","command":"echo no","async":"true"}]}]}),
        json!({"PreToolUse":[{"hooks":[{"type":"mcp_tool","server":"x","tool":"y","timeout":999}]}]}),
    ] {
        assert!(codex_workbench::plugin_hooks::validate(&hook).is_err());
    }
    Ok(())
}
#[tokio::test]
async fn real_apps_resources_visibility_actions_scope_idempotency_cancel_deadline_and_restart()
-> Result<()> {
    let server = McpServer::start().await?;
    let (t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    let model = codex_workbench::integrations::tool_schemas(&ctx)?;
    assert_eq!(model.len(), 1);
    let show = ctx.capabilities["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["remote_name"] == "show_app")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let output =
        codex_workbench::tools::dispatch(ctx.clone(), &show, json!({}), "show", None).await?;
    assert_eq!(output["ok"], true, "{output}");
    let list = apps::list(&ctx.app, "default", "main")?;
    let item = &list["apps"][0];
    assert_eq!(item["status"], "ready");
    let id = item["id"].as_str().unwrap().to_owned();
    assert!(apps::api(&ctx.app,"POST",Some(&id),Some("call"),&json!({"project_id":"default","thread_id":"foreign","request_id":"a","name":"ui_update","arguments":{"value":"no"}})).await.is_err());
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "source", json!({}))?;
    let body = json!({"project_id":"default","thread_id":"main","request_id":"a","name":"ui_update","arguments":{"value":"saved"}});
    let receipt = apps::start_action(&ctx.app, &id, &body).await?;
    let rid = receipt["run_id"].as_str().unwrap();
    let completed = wait_run(&ctx, rid).await?;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert_eq!(
        apps::start_action(&ctx.app, &id, &body).await?["run_id"],
        rid
    );
    let mut wrong = body.clone();
    wrong["arguments"]["value"] = json!("changed");
    assert!(apps::start_action(&ctx.app, &id, &wrong).await.is_err());
    assert_eq!(
        apps::list(&ctx.app, "default", "main")?["apps"][0]["last_result"]["structuredContent"]["value"],
        "saved"
    );
    for (wire, timeout, cancel) in [("b", 30, true), ("c", 1, false)] {
        let request = json!({"project_id":"default","thread_id":"main","request_id":wire,"name":"ui_update","arguments":{"value":"hang","mode":"hang"},"timeout_seconds":timeout});
        let receipt = apps::start_action(&ctx.app, &id, &request).await?;
        let rid = receipt["run_id"].as_str().unwrap();
        for _ in 0..100 {
            if server.state().await?["calls"].as_array().unwrap().len()
                >= if wire == "b" { 3 } else { 4 }
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if cancel {
            ctx.app.cancel_run(rid).await?;
        }
        wait_run(&ctx, rid).await?;
        let action = ctx
            .app
            .store
            .entity("mcp_app_action", receipt["id"].as_str().unwrap())?
            .unwrap();
        assert_eq!(action["status"], "interrupted");
    }
    let counts = server.state().await?;
    assert_eq!(counts["calls"].as_array().unwrap().len(), 4);
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    assert_eq!(
        apps::list(&reopened, "default", "main")?["apps"][0]["last_result"]["structuredContent"]["value"],
        "saved"
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 4);
    Ok(())
}
#[tokio::test]
async fn trusted_official_mcp_hooks_match_block_expand_and_revoke_without_recursion() -> Result<()>
{
    let server = McpServer::start().await?;
    let (_t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    std::fs::write(ctx.root.join("hello.txt"), "hello")?;
    let hooks = json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"${tool_name}","input":"${tool_input}","decision":"deny"},"timeout":2}]}]});
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"hooks":hooks}),
    )
    .await?;
    let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
    assert_eq!(entry["trusted"], false);
    Arc::get_mut(&mut ctx).unwrap().capabilities =
        codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
    assert_eq!(
        codex_workbench::tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":"hello.txt"}),
            "untrusted",
            None
        )
        .await?["ok"],
        true
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 0);
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"enabled":true,"reviewed":true,"digest":entry["digest"]}),
    )
    .await?;
    Arc::get_mut(&mut ctx).unwrap().capabilities =
        codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
    let result = codex_workbench::tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"hello.txt"}),
        "denied",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false, "{result}");
    let state = server.state().await?;
    assert_eq!(state["calls"].as_array().unwrap().len(), 1);
    assert_eq!(state["calls"][0]["arguments"]["input"]["path"], "hello.txt");
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"enabled":false,"digest":entry["digest"]}),
    )
    .await?;
    let result = codex_workbench::tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"hello.txt"}),
        "revoked",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false);
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn resource_load_cancel_timeout_restart_and_revoked_connector_never_repeat_tools()
-> Result<()> {
    let server = McpServer::start().await?;
    let (t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    let show = ctx.capabilities["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["remote_name"] == "show_app")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let result =
        codex_workbench::tools::dispatch(ctx.clone(), &show, json!({}), "load-source", None)
            .await?;
    assert_eq!(result["ok"], true);
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "source", json!({}))?;
    let item = apps::list(&ctx.app, "default", "main")?["apps"][0].clone();
    let id = item["id"].as_str().unwrap().to_owned();
    let scope = json!({"project_id":"default","thread_id":"main"});
    reqwest::get(server.url.replace("/mcp", "/__mode/hang")).await?;
    let app = ctx.app.clone();
    let key = id.clone();
    let body = scope.clone();
    let task = tokio::spawn(async move { apps::reload(&app, &key, &body).await });
    for _ in 0..100 {
        if server.state().await?["reads"].as_u64().unwrap() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    apps::api(&ctx.app, "POST", Some(&id), Some("cancel-load"), &scope).await?;
    assert_eq!(task.await??["status"], "interrupted");
    let mut timeout = scope.clone();
    timeout["timeout_seconds"] = json!(1);
    assert_eq!(
        apps::reload(&ctx.app, &id, &timeout).await?["status"],
        "timed_out"
    );
    let reads = server.state().await?["reads"].clone();
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    assert_eq!(
        apps::list(&reopened, "default", "main")?["apps"][0]["status"],
        "timed_out"
    );
    assert_eq!(server.state().await?["reads"], reads);
    reqwest::get(server.url.replace("/mcp", "/__mode/normal")).await?;
    assert_eq!(
        apps::reload(&ctx.app, &id, &scope).await?["status"],
        "ready"
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    let mut connector = ctx.app.store.entity("connector", "fixture")?.unwrap();
    connector["connected"] = json!(false);
    ctx.app.store.put("connector", "fixture", connector)?;
    let revoked = apps::list(&ctx.app, "default", "main")?;
    assert_eq!(revoked["apps"][0]["status"], "revoked");
    assert!(revoked["apps"][0].get("html").is_none());
    assert!(apps::reload(&ctx.app, &id, &scope).await.is_err());
    Ok(())
}
#[tokio::test]
async fn hook_success_post_context_timeout_cancel_and_modified_trust_are_durable() -> Result<()> {
    let server = McpServer::start().await?;
    let (t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    std::fs::write(ctx.root.join("hello.txt"), "hello")?;
    let hooks = json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"pre"},"timeout":2}]}],"PostToolUse":[{"matcher":"^read_file$","hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"post"},"timeout":2}]}]});
    async fn trust(ctx: &mut Arc<RunContext>, hooks: Value) -> Result<()> {
        codex_workbench::plugin_hooks::configure(
            &ctx.app,
            "default",
            "fixture-plugin",
            &json!({"hooks":hooks}),
        )
        .await?;
        let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
        codex_workbench::plugin_hooks::configure(
            &ctx.app,
            "default",
            "fixture-plugin",
            &json!({"enabled":true,"reviewed":true,"digest":entry["digest"]}),
        )
        .await?;
        let cap = codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
        Arc::get_mut(ctx).unwrap().capabilities = cap;
        Ok(())
    }
    trust(&mut ctx, hooks.clone()).await?;
    let value = codex_workbench::tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"hello.txt"}),
        "normal",
        None,
    )
    .await?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["hook_context"][0], "fixture trusted context");
    assert_eq!(value["hook_context"].as_array().unwrap().len(), 2);
    assert_eq!(
        ctx.app
            .store
            .calls(&ctx.rid)?
            .iter()
            .find(|c| c["call_id"] == "normal")
            .unwrap()["result"]["hook_context"],
        value["hook_context"]
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 2);
    let mut hanging = hooks.clone();
    hanging["PreToolUse"][0]["hooks"][0]["input"]["mode"] = json!("hang");
    hanging["PreToolUse"][0]["hooks"][0]["timeout"] = json!(1);
    hanging.as_object_mut().unwrap().remove("PostToolUse");
    trust(&mut ctx, hanging).await?;
    let value = codex_workbench::tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":"hello.txt"}),
        "deadline",
        None,
    )
    .await?;
    assert_eq!(value["ok"], false);
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    // A new run would capture changed hooks as untrusted; the current snapshot also
    // rejects changes at execution before contacting any server.
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"hooks":hooks}),
    )
    .await?;
    let before = server.state().await?["calls"].as_array().unwrap().len();
    assert_eq!(
        codex_workbench::tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":"hello.txt"}),
            "modified",
            None
        )
        .await?["ok"],
        false
    );
    assert_eq!(
        server.state().await?["calls"].as_array().unwrap().len(),
        before
    );
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    assert_eq!(
        codex_workbench::plugin_hooks::snapshot(&reopened, "default")?[0]["trusted"],
        false
    );
    Ok(())
}

#[tokio::test]
async fn hook_cancellation_and_live_revocation_stop_waiting_transport() -> Result<()> {
    for mode in ["cancel", "revoke"] {
        let server = McpServer::start().await?;
        let (_t, mut ctx) = fixture().await?;
        install(&mut ctx, &server).await?;
        grant_read(&mut ctx).await?;
        std::fs::write(ctx.root.join("hello.txt"), "hello")?;
        let hooks = json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"mode":"hang"},"timeout":30}]}]});
        codex_workbench::plugin_hooks::configure(
            &ctx.app,
            "default",
            "fixture-plugin",
            &json!({"hooks":hooks}),
        )
        .await?;
        let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
        codex_workbench::plugin_hooks::configure(
            &ctx.app,
            "default",
            "fixture-plugin",
            &json!({"enabled":true,"reviewed":true,"digest":entry["digest"]}),
        )
        .await?;
        let cap = codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
        Arc::get_mut(&mut ctx).unwrap().capabilities = cap;
        let run = ctx.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(
                run,
                "read_file",
                json!({"path":"hello.txt"}),
                "waiting-hook",
                None,
            )
            .await
        });
        for _ in 0..100 {
            if server.state().await?["calls"].as_array().unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if mode == "cancel" {
            ctx.cancel.cancel();
        } else {
            codex_workbench::plugin_hooks::configure(
                &ctx.app,
                "default",
                "fixture-plugin",
                &json!({"enabled":false,"digest":entry["digest"]}),
            )
            .await?;
        }
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), task).await???["ok"],
            false
        );
        assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}
#[tokio::test]
async fn initial_app_resource_cancel_keeps_confirmed_tool_result_and_allows_read_only_reload()
-> Result<()> {
    let server = McpServer::start().await?;
    let (_t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    reqwest::get(server.url.replace("/mcp", "/__mode/hang")).await?;
    let show = ctx.capabilities["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["remote_name"] == "show_app")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let run = ctx.clone();
    let task = tokio::spawn(async move {
        codex_workbench::tools::dispatch(run, &show, json!({}), "initial-cancel", None).await
    });
    let mut item = Value::Null;
    for _ in 0..100 {
        if let Some(pending) = ctx
            .app
            .store
            .entities("mcp_app")?
            .into_iter()
            .find(|i| i["status"] == "loading")
        {
            item = pending;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let id = item["id"].as_str().unwrap();
    let scope = json!({"project_id":"default","thread_id":"main"});
    apps::api(&ctx.app, "POST", Some(id), Some("cancel-load"), &scope).await?;
    assert_eq!(task.await??["ok"], true);
    assert!(!ctx.cancel.is_cancelled());
    assert_eq!(
        apps::list(&ctx.app, "default", "main")?["apps"][0]["status"],
        "interrupted"
    );
    reqwest::get(server.url.replace("/mcp", "/__mode/normal")).await?;
    assert_eq!(apps::reload(&ctx.app, id, &scope).await?["status"], "ready");
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    Ok(())
}
#[tokio::test]
async fn restart_keeps_unknown_app_receipt_and_rejects_replay_or_cross_scope_review() -> Result<()>
{
    let server = McpServer::start().await?;
    let (t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    let show = ctx.capabilities["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["remote_name"] == "show_app")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    codex_workbench::tools::dispatch(ctx.clone(), &show, json!({}), "restart-source", None).await?;
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "source", json!({}))?;
    let item = apps::list(&ctx.app, "default", "main")?["apps"][0].clone();
    let id = item["id"].as_str().unwrap();
    let args = json!({"value":"unknown"});
    let action = format!(
        "app-action-{}",
        &codex_workbench::types::sha(json!([id, item["view_id"], "lost"]).to_string().as_bytes())
            [..32]
    );
    ctx.app.store.put("mcp_app_action",&action,json!({"id":action,"app_id":id,"run_id":ctx.rid,"fingerprint":codex_workbench::types::sha(json!(["ui_update",args]).to_string().as_bytes()),"status":"running"}))?;
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    let body = json!({"project_id":"default","thread_id":"main","request_id":"lost","name":"ui_update","arguments":args});
    assert_eq!(
        apps::start_action(&reopened, id, &body).await?["status"],
        "unknown"
    );
    let mut other = body.clone();
    other["request_id"] = json!("new");
    assert!(apps::start_action(&reopened, id, &other).await.is_err());
    assert!(apps::api(&reopened,"POST",Some(id),Some("resolve"),&json!({"project_id":"default","thread_id":"foreign","action_id":action,"reviewed":true})).await.is_err());
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn stdio_apps_fetch_snapshot_and_cancel_initial_resource_without_process_leaks() -> Result<()>
{
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()?;
    let node = String::from_utf8(node.stdout)?.trim().to_owned();
    for cancel in [false, true] {
        let (_t, mut ctx) = fixture().await?;
        let script = ctx.root.join("mcp_apps.cjs");
        std::fs::write(&script, include_str!("fixtures/mcp_apps.cjs"))?;
        std::fs::write(
            ctx.root.join("mcp_apps.html"),
            include_str!("fixtures/mcp_apps.html"),
        )?;
        let log = ctx.root.join("calls.jsonl");
        let pids = ctx.root.join("pids");
        ctx.app.store.put("connector","fixture",json!({"id":"fixture","name":"Stdio App","transport":"stdio","command":node,"args":if cancel{json!([script,"--hold-resource"])}else{json!([script])},"workspace_id":"default","launch_approved":true,"env":{"MCP_CALL_LOG":log,"MCP_PID_LOG":pids},"tools":[]}))?;
        crate_plugin(&ctx.app)?;
        codex_workbench::integrations::connect(&ctx.app, "fixture").await?;
        grant_read(&mut ctx).await?;
        let show = ctx.capabilities["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["remote_name"] == "show_app")
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let run = ctx.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(run, &show, json!({}), "stdio-source", None).await
        });
        if cancel {
            let mut item = Value::Null;
            for _ in 0..300 {
                if let Some(pending) = ctx
                    .app
                    .store
                    .entities("mcp_app")?
                    .into_iter()
                    .find(|i| i["status"] == "loading")
                {
                    item = pending;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            apps::api(
                &ctx.app,
                "POST",
                item["id"].as_str(),
                Some("cancel-load"),
                &json!({"project_id":"default","thread_id":"main"}),
            )
            .await?;
        }
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), task).await???["ok"],
            true
        );
        assert_eq!(
            apps::list(&ctx.app, "default", "main")?["apps"][0]["status"],
            if cancel { "interrupted" } else { "ready" }
        );
        assert_eq!(std::fs::read_to_string(log)?.lines().count(), 1);
        for pid in std::fs::read_to_string(pids)?.lines() {
            for _ in 0..100 {
                if !std::process::Command::new("kill")
                    .args(["-0", pid])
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
                    .args(["-0", pid])
                    .stderr(std::process::Stdio::null())
                    .status()?
                    .success(),
                "stdio child remains"
            );
        }
    }
    Ok(())
}

async fn trust_hooks(ctx: &mut Arc<RunContext>, hooks: Value) -> Result<()> {
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"hooks":hooks}),
    )
    .await?;
    let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
    codex_workbench::plugin_hooks::configure(
        &ctx.app,
        "default",
        "fixture-plugin",
        &json!({"enabled":true,"reviewed":true,"digest":entry["digest"]}),
    )
    .await?;
    Arc::get_mut(ctx).unwrap().capabilities =
        codex_workbench::integrations::snapshot(&ctx.app, "default").await?;
    Ok(())
}
async fn pending_approval(app: &Workbench, rid: &str) -> Result<Value> {
    for _ in 0..400 {
        for item in app.store.entities("interaction")?.into_iter().filter(|i| {
            i["run_id"] == rid && i["kind"] == "approval_request" && i["status"] == "pending"
        }) {
            if app
                .runtime
                .interactions
                .lock()
                .await
                .contains_key(item["id"].as_str().unwrap_or(""))
            {
                return Ok(item);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!("approval not pending for {rid}")
}
async fn approve(app: &Arc<Workbench>, item: &Value, yes: bool) -> Result<()> {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    let host = app.runtime.address.lock().await.clone();
    let host = if host.is_empty() {
        "127.0.0.1:8123".to_owned()
    } else {
        host
    };
    let response = codex_workbench::api::router(app.clone(), std::path::PathBuf::new())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/approvals/{}", item["id"].as_str().unwrap()))
                .header("host", host)
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approved":yes,"scope":"once"}).to_string(),
                ))?,
        )
        .await?;
    ensure!(
        response.status().is_success(),
        "approval response: {:?}",
        to_bytes(response.into_body(), 100000).await?
    );
    Ok(())
}
fn command_definition(command: &str, seconds: u64) -> Value {
    json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"command","command":command,"timeout":seconds}]}]})
}
#[tokio::test]
async fn command_hooks_stdin_approval_sandbox_context_denial_and_no_recursion() -> Result<()> {
    let (_t, mut ctx) = fixture().await?;
    crate_plugin(&ctx.app)?;
    Arc::get_mut(&mut ctx).unwrap().request.permission_mode =
        codex_workbench::types::Permission::FullAccess;
    Arc::get_mut(&mut ctx).unwrap().request.full_access_approved = true;
    let filename = "hello'$(touch escaped).txt";
    std::fs::write(ctx.root.join(filename), "hello")?;
    std::fs::write(
        ctx.root.join("hook.cjs"),
        r#"const fs=require('node:fs');let b='';process.stdin.on('data',c=>b+=c).on('end',()=>{const p=JSON.parse(b);fs.appendFileSync('hook.log',b+'\n');try{fs.writeFileSync('../outside','bad');process.exit(4)}catch{};console.log(JSON.stringify({hookSpecificOutput:{hookEventName:p.hook_event_name,additionalContext:'approved command context'}}))})"#,
    )?;
    let mut definition = command_definition("node hook.cjs", 10);
    definition["PostToolUse"] = json!([{"matcher":"^read_file$","hooks":[{"type":"command","command":"node hook.cjs","timeout":10}]}]);
    trust_hooks(&mut ctx, definition).await?;
    assert!(
        !codex_workbench::tools::catalog(&ctx)
            .await?
            .iter()
            .any(|t| t["name"] == "plugin_hook_command")
    );
    assert!(
        codex_workbench::tools::dispatch(
            ctx.clone(),
            "plugin_hook_command",
            json!({}),
            "forged",
            None
        )
        .await
        .is_err()
    );
    let c = ctx.clone();
    let task = tokio::spawn(async move {
        codex_workbench::tools::dispatch(c, "read_file", json!({"path":filename}), "read", None)
            .await
    });
    for _ in 0..2 {
        let item = pending_approval(&ctx.app, &ctx.rid).await?;
        assert_eq!(item["payload"]["tool"], "plugin_hook_command");
        approve(&ctx.app, &item, true).await?;
    }
    let result = task.await??;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["hook_context"],
        json!(["approved command context", "approved command context"])
    );
    assert!(!ctx.root.join("escaped").exists());
    assert!(!ctx.root.parent().unwrap().join("outside").exists());
    let log = std::fs::read_to_string(ctx.root.join("hook.log"))?;
    let records = log
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["session_id"], records[1]["session_id"]);
    assert_eq!(records[0]["tool_input"]["path"], filename);
    assert_eq!(records[1]["hook_event_name"], "PostToolUse");
    assert_eq!(records[1]["tool_response"]["ok"], true);
    let calls = ctx.app.store.calls(&ctx.rid)?;
    assert_eq!(
        calls
            .iter()
            .filter(|c| c["name"] == "plugin_hook_command")
            .count(),
        2
    );
    assert!(
        calls
            .iter()
            .filter(|c| c["name"] == "plugin_hook_command")
            .all(|c| c["parent_call_id"] == "read")
    );
    Ok(())
}
#[tokio::test]
async fn command_hooks_reject_approval_and_exit_two_without_original_effect() -> Result<()> {
    for (yes, command, redirect) in [
        (false, "touch must-not-run", false),
        (true, "echo policy-denied >&2; exit 2", false),
        (true, "touch must-not-run", true),
    ] {
        let (temp, mut ctx) = fixture().await?;
        if redirect {
            #[cfg(unix)]
            {
                std::fs::create_dir(temp.path().join("redirected"))?;
                std::os::unix::fs::symlink(
                    temp.path().join("redirected"),
                    ctx.root.join(".agent-tmp"),
                )?;
            }
            #[cfg(not(unix))]
            continue;
        }
        crate_plugin(&ctx.app)?;
        std::fs::write(ctx.root.join("hello.txt"), "hello")?;
        trust_hooks(&mut ctx, command_definition(command, 10)).await?;
        let c = ctx.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(
                c,
                "read_file",
                json!({"path":"hello.txt"}),
                "read",
                None,
            )
            .await
        });
        let item = pending_approval(&ctx.app, &ctx.rid).await?;
        approve(&ctx.app, &item, yes).await?;
        let result = task.await??;
        assert_eq!(result["ok"], false, "{result}");
        if yes && !redirect {
            assert!(result.to_string().contains("policy-denied"), "{result}");
            let events = ctx.app.store.events(&ctx.rid, -1)?;
            assert!(
                events.iter().any(|e| e["kind"] == "plugin_hook_completed"
                    && e["event"]["run"]["status"] == "blocked"),
                "{events:?}"
            );
        }
        assert!(!ctx.root.join("must-not-run").exists());
        if redirect {
            assert!(
                std::fs::read_dir(temp.path().join("redirected"))?
                    .next()
                    .is_none()
            );
            assert!(ctx.app.store.calls(&ctx.rid)?.iter().any(|c| {
                c["name"] == "plugin_hook_command"
                    && c["result"]["error"]
                        .as_str()
                        .is_some_and(|s| s.contains("临时目录"))
            }));
        }
        assert!(
            !ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["call_id"] == "read" && c["result"]["ok"] == true)
        );
        if yes {
            assert!(
                ctx.app
                    .store
                    .events(&ctx.rid, 0)?
                    .iter()
                    .any(|e| e["kind"] == "plugin_hook_completed")
            );
        }
    }
    Ok(())
}
#[tokio::test]
async fn command_hook_cancel_deadline_revocation_kills_group_and_preserves_unknown_evidence()
-> Result<()> {
    for mode in ["cancel", "deadline", "revoke"] {
        let (_t, mut ctx) = fixture().await?;
        crate_plugin(&ctx.app)?;
        std::fs::write(ctx.root.join("hello.txt"), "hello")?;
        trust_hooks(
            &mut ctx,
            command_definition(
                "echo $$ > hook.pid; sleep 30; touch late-effect",
                if mode == "deadline" { 2 } else { 30 },
            ),
        )
        .await?;
        let c = ctx.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(
                c,
                "read_file",
                json!({"path":"hello.txt"}),
                "read",
                None,
            )
            .await
        });
        let item = pending_approval(&ctx.app, &ctx.rid).await?;
        approve(&ctx.app, &item, true).await?;
        let pid = wait_pid(&ctx, "hook.pid").await?;
        if mode == "cancel" {
            ctx.cancel.cancel();
        } else if mode == "revoke" {
            let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
            codex_workbench::plugin_hooks::configure(
                &ctx.app,
                "default",
                "fixture-plugin",
                &json!({"enabled":false,"digest":entry["digest"]}),
            )
            .await?;
        }
        let result = tokio::time::timeout(Duration::from_secs(5), task).await???;
        assert_eq!(result["ok"], false, "{result}");
        assert!(!ctx.root.join("late-effect").exists());
        #[cfg(unix)]
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "command process leaked");
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["name"] == "plugin_hook_command"
                    && c["result"]["outcome_unknown"] == true)
        );
        assert!(!ctx.progress.lock().await.unknown.is_empty());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}
async fn app_source() -> Result<(tempfile::TempDir, Arc<RunContext>, McpServer, String)> {
    let server = McpServer::start().await?;
    let (t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    grant_read(&mut ctx).await?;
    let name = ctx.capabilities["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["remote_name"] == "show_app")
        .unwrap()["name"]
        .as_str()
        .unwrap();
    assert_eq!(
        codex_workbench::tools::dispatch(ctx.clone(), name, json!({}), "show", None).await?["ok"],
        true
    );
    let id = apps::list(&ctx.app, "default", "main")?["apps"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ctx.app
        .store
        .finalize(&ctx.rid, "completed", "source", json!({}))?;
    Ok((t, ctx, server, id))
}
#[tokio::test]
async fn app_context_approval_replace_refresh_scope_validation_and_cold_receipts() -> Result<()> {
    let (t, ctx, server, id) = app_source().await?;
    for (key, yes) in [("denied", false), ("first", true), ("replacement", true)] {
        let body = json!({"project_id":"default","thread_id":"main","request_id":key,"method":"ui/update-model-context","params":{"content":[{"type":"text","text":key}],"structuredContent":{"count":0,"enabled":false}}});
        let receipt = apps::context::start(&ctx.app, &id, &body).await?;
        let rid = receipt["run_id"].as_str().unwrap();
        let approval = pending_approval(&ctx.app, rid).await?;
        assert_eq!(
            ctx.app.store.entity("mcp_app_context", &id)?.is_some(),
            key == "replacement"
        );
        approve(&ctx.app, &approval, yes).await?;
        wait_run(&ctx, rid).await?;
        assert_eq!(
            apps::context::start(&ctx.app, &id, &body).await?["run_id"],
            rid
        );
        if yes {
            assert_eq!(
                apps::context::snapshot(&ctx.app, "default", "main")?[0]["params"]["content"][0]["text"],
                key
            );
        }
    }
    for params in [
        json!({"content":[{"type":"image","data":"bad"}]}),
        json!({"structuredContent":false}),
        json!({"content":[],"role":"system"}),
    ] {
        assert!(apps::context::validate("ui/update-model-context", &params).is_err());
    }
    assert!(
        apps::context::validate(
            "ui/message",
            &json!({"role":"system","content":{"type":"text","text":"bad"}})
        )
        .is_err()
    );
    assert!(apps::context::start(&ctx.app,&id,&json!({"project_id":"default","thread_id":"foreign","request_id":"bad","method":"ui/update-model-context","params":{}})).await.is_err());
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    assert_eq!(
        apps::context::snapshot(&reopened, "default", "main")?[0]["params"]["content"][0]["text"],
        "replacement"
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    Ok(())
}
#[tokio::test]
async fn app_context_cancel_timeout_revoke_and_restart_do_not_publish_or_replay() -> Result<()> {
    for mode in ["cancel", "timeout", "revoke", "restart"] {
        let (t, ctx, _server, id) = app_source().await?;
        let body = json!({"project_id":"default","thread_id":"main","request_id":mode,"method":"ui/update-model-context","params":{"content":[{"type":"text","text":"not approved"}]},"timeout_seconds":if mode=="timeout"{1}else{30}});
        let receipt = apps::context::start(&ctx.app, &id, &body).await?;
        let rid = receipt["run_id"].as_str().unwrap();
        let _approval = pending_approval(&ctx.app, rid).await?;
        if mode == "cancel" {
            ctx.app.cancel_run(rid).await?;
        } else if mode == "revoke" {
            let mut plugin = ctx.app.store.entity("plugin", "fixture-plugin")?.unwrap();
            plugin["global_enabled"] = json!(false);
            ctx.app.store.put("plugin", "fixture-plugin", plugin)?;
        } else if mode == "restart" {
            let restarted = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            assert_eq!(
                apps::context::start(&restarted, &id, &body).await?["status"],
                "unknown"
            );
            ctx.app.cancel_run(rid).await?;
        }
        wait_run(&ctx, rid).await?;
        assert!(ctx.app.store.entity("mcp_app_context", &id)?.is_none());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn lifecycle_command_inputs_context_and_phase_receipts_survive_reload_without_replay()
-> Result<()> {
    use codex_workbench::plugin_hooks::lifecycle;
    let (t, mut ctx) = fixture().await?;
    crate_plugin(&ctx.app)?;
    std::fs::write(
        ctx.root.join("lifecycle.cjs"),
        r#"const fs=require('node:fs');let b='';process.stdin.on('data',c=>b+=c).on('end',()=>{const v=JSON.parse(b);fs.appendFileSync('lifecycle.log',b+'\n');console.log(JSON.stringify(v.hook_event_name==='UserPromptSubmit'?{hookSpecificOutput:{hookEventName:'UserPromptSubmit',additionalContext:'submission context'}}:{}))})"#,
    )?;
    trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"command","command":"node lifecycle.cjs","timeout":10}]}],"Stop":[{"hooks":[{"type":"command","command":"node lifecycle.cjs","timeout":10}]}]})).await?;
    let owner = ctx.clone();
    let pending =
        tokio::spawn(async move { lifecycle::prompt(&owner, "user'$(touch escaped)").await });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    assert!(pending.await??.contains("submission context"));
    assert_eq!(lifecycle::prompt(&ctx, "user'$(touch escaped)").await?, "");
    let check = format!(
        "plugin_hook_stop:{}:{}",
        ctx.capabilities["hooks"][0]["plugin_id"].as_str().unwrap(),
        ctx.capabilities["hooks"][0]["digest"].as_str().unwrap()
    );
    {
        let mut progress = ctx.progress.lock().await;
        progress.failures.insert(check.clone());
        progress.failures.insert("unrelated-failure".into());
    }
    let owner = ctx.clone();
    let pending =
        tokio::spawn(async move { lifecycle::finish(&owner, "final answer".into()).await });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    let outcome = pending.await??;
    assert_eq!(outcome.text, "final answer");
    assert!(outcome.checked);
    assert!(!outcome.revised);
    assert!(!ctx.progress.lock().await.failures.contains(&check));
    assert!(
        ctx.progress
            .lock()
            .await
            .failures
            .contains("unrelated-failure")
    );
    assert!(lifecycle::stop(&ctx, "final answer", 0).await.is_err());
    assert!(!ctx.root.join("escaped").exists());
    let records = std::fs::read_to_string(ctx.root.join("lifecycle.log"))?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["prompt"], "user'$(touch escaped)");
    assert_eq!(records[1]["last_assistant_message"], "final answer");
    assert_eq!(records[1]["stop_hook_active"], false);
    assert_eq!(records[0]["session_id"], records[1]["session_id"]);
    let restarted = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    let phases = restarted.store.entities("plugin_hook_phase")?;
    assert_eq!(phases.len(), 2);
    assert!(phases.iter().all(|p| p["status"] == "completed"));
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("lifecycle.log"))?
            .lines()
            .count(),
        2
    );
    Ok(())
}
#[tokio::test]
async fn lifecycle_mcp_submit_denial_context_and_stop_feedback_use_official_outputs() -> Result<()>
{
    use codex_workbench::plugin_hooks::lifecycle;
    for denied in [false, true] {
        let server = McpServer::start().await?;
        let (_t, mut ctx) = fixture().await?;
        install(&mut ctx, &server).await?;
        grant_read(&mut ctx).await?;
        trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"UserPromptSubmit","input":"${prompt}","decision":if denied{"deny"}else{"allow"}},"timeout":2}]}],"Stop":[{"hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"Stop","input":"${last_assistant_message}","decision":"deny"},"timeout":2}]}]})).await?;
        let output = lifecycle::prompt(&ctx, "submit marker").await;
        if denied {
            assert!(output.unwrap_err().to_string().contains("fixture denied"));
            assert!(lifecycle::prompt(&ctx, "submit marker").await.is_err());
        } else {
            assert!(output?.contains("fixture trusted submission"));
            let decision = lifecycle::stop(&ctx, "known final", 0).await?;
            assert!(decision.blocked);
            assert!(decision.feedback.contains("fixture denied"));
            assert!(lifecycle::stop(&ctx, "known final", 2).await.is_err());
        }
        let calls = server.state().await?["calls"].as_array().unwrap().clone();
        assert_eq!(calls.len(), if denied { 1 } else { 2 });
        assert_eq!(calls[0]["arguments"]["input"], "submit marker");
        assert!(
            ctx.app
                .store
                .entities("plugin_hook_phase")?
                .iter()
                .all(|p| p["status"] != "running")
        );
    }
    Ok(())
}
#[tokio::test]
async fn lifecycle_cancel_timeout_revoke_and_cold_pending_receipts_never_replay_commands()
-> Result<()> {
    use codex_workbench::plugin_hooks::lifecycle;
    for mode in ["cancel", "timeout", "revoke", "restart"] {
        let (t, mut ctx) = fixture().await?;
        crate_plugin(&ctx.app)?;
        trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo $$ > lifecycle.pid; sleep 30; touch late-lifecycle","timeout":if mode=="timeout"{2}else{30}}]}]})).await?;
        let owner = ctx.clone();
        let task = tokio::spawn(async move { lifecycle::prompt(&owner, "pending input").await });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        if mode == "restart" {
            let restarted = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            assert_eq!(
                restarted.store.entities("plugin_hook_phase")?[0]["status"],
                "interrupted"
            );
            ctx.cancel.cancel();
        } else {
            approve(&ctx.app, &approval, true).await?;
            let pid = wait_pid(&ctx, "lifecycle.pid").await?;
            if mode == "cancel" {
                ctx.cancel.cancel()
            } else if mode == "revoke" {
                let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
                codex_workbench::plugin_hooks::configure(
                    &ctx.app,
                    "default",
                    "fixture-plugin",
                    &json!({"enabled":false,"digest":entry["digest"]}),
                )
                .await?;
            }
            assert!(
                tokio::time::timeout(Duration::from_secs(5), task)
                    .await??
                    .is_err()
            );
            #[cfg(unix)]
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            let count = ctx.app.store.calls(&ctx.rid)?.len();
            assert!(lifecycle::prompt(&ctx, "pending input").await.is_err());
            assert_eq!(ctx.app.store.calls(&ctx.rid)?.len(), count);
            assert!(!ctx.root.join("late-lifecycle").exists());
            assert!(ctx.app.runtime.interactions.lock().await.is_empty());
            continue;
        }
        assert!(task.await?.is_err());
        assert!(lifecycle::prompt(&ctx, "pending input").await.is_err());
        assert!(!ctx.root.join("lifecycle.pid").exists());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}
#[tokio::test]
async fn lifecycle_dropped_approval_marks_phase_interrupted_and_rejects_duplicate_claims()
-> Result<()> {
    use codex_workbench::plugin_hooks::lifecycle;
    let (_t, mut ctx) = fixture().await?;
    crate_plugin(&ctx.app)?;
    trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"command","command":"touch duplicate-effect","timeout":10}]}]})).await?;
    let owner = ctx.clone();
    let task = tokio::spawn(async move { lifecycle::prompt(&owner, "input").await });
    let _approval = pending_approval(&ctx.app, &ctx.rid).await?;
    assert!(lifecycle::prompt(&ctx, "input").await.is_err());
    task.abort();
    let _ = task.await;
    for _ in 0..200 {
        if ctx.app.runtime.interactions.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        ctx.app.store.entities("plugin_hook_phase")?[0]["status"],
        "interrupted"
    );
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    assert!(!ctx.root.join("duplicate-effect").exists());
    assert!(lifecycle::prompt(&ctx, "input").await.is_err());
    Ok(())
}

#[tokio::test]
async fn async_commands_continue_original_read_deduplicate_and_ignore_control_outputs() -> Result<()>
{
    use codex_workbench::plugin_hooks::{self, asynchronous};
    let (t, mut ctx) = fixture().await?;
    crate_plugin(&ctx.app)?;
    std::fs::write(ctx.root.join("hello.txt"), "original read")?;
    std::fs::write(
        ctx.root.join("async.cjs"),
        r#"const fs=require('node:fs');let b='';process.stdin.on('data',x=>b+=x).on('end',()=>{fs.appendFileSync('async.log',b+'\n');console.log(JSON.stringify({decision:'block',reason:'must not block',continue:false,stopReason:'must not stop',hookSpecificOutput:{hookEventName:JSON.parse(b).hook_event_name,additionalContext:'must not inject'}}))})"#,
    )?;
    let handler = json!({"type":"command","command":"node async.cjs","async":true,"timeout":10});
    trust_hooks(&mut ctx,json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[handler]}],"PostToolUse":[{"matcher":"^read_file$","hooks":[handler]}]})).await?;
    let read = tokio::time::timeout(
        Duration::from_secs(2),
        codex_workbench::tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":"hello.txt"}),
            "original",
            None,
        ),
    )
    .await??;
    assert_eq!(read["ok"], true, "{read}");
    assert!(read.get("hook_context").is_none());
    assert!(!ctx.root.join("async.log").exists());
    let duplicate_args = json!({"path":"hello.txt"});
    let (a, b) = tokio::join!(
        plugin_hooks::around(&ctx, "read_file", &duplicate_args, "original", None),
        plugin_hooks::around(&ctx, "read_file", &duplicate_args, "original", None)
    );
    a?;
    b?;
    assert_eq!(ctx.app.store.entities("plugin_hook_async")?.len(), 2);
    let inherited = ctx
        .app
        .store
        .entities("plugin_hook_async")?
        .iter()
        .map(|r| r["check_id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    ctx.progress.lock().await.failures.extend(inherited.clone());
    ctx.progress
        .lock()
        .await
        .failures
        .insert("unrelated-check".into());
    for _ in 0..2 {
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        approve(&ctx.app, &approval, true).await?;
    }
    assert!(asynchronous::settle(&ctx, false).await?);
    assert!(!asynchronous::settle(&ctx, false).await?);
    let jobs = ctx.app.store.entities("plugin_hook_async")?;
    assert!(
        jobs.iter()
            .all(|r| r["status"] == "completed" && r["result"]["control_effects_applied"] == false),
        "{jobs:?}"
    );
    let records = std::fs::read_to_string(ctx.root.join("async.log"))?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["tool_name"], "read_file");
    assert_eq!(records[0]["tool_input"], json!({"path":"hello.txt"}));
    assert_eq!(records[0]["session_id"], records[1]["session_id"]);
    assert!(
        inherited
            .iter()
            .all(|key| !ctx.progress.try_lock().unwrap().failures.contains(key))
    );
    assert!(
        ctx.progress
            .lock()
            .await
            .failures
            .contains("unrelated-check")
    );

    for job in &jobs {
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["call_id"] == job["call_id"]
                    && c["parent_call_id"] == "original"
                    && c["result"]["ok"] == true)
        );
    }
    plugin_hooks::around(
        &ctx,
        "read_file",
        &json!({"path":"hello.txt"}),
        "original",
        None,
    )
    .await?;
    assert_eq!(ctx.app.store.entities("plugin_hook_async")?.len(), 2);
    assert_eq!(
        std::fs::read_to_string(ctx.root.join("async.log"))?
            .lines()
            .count(),
        2
    );
    std::fs::write(
        ctx.root.join("async.cjs"),
        "console.error('known async failure');process.exit(2)",
    )?;
    plugin_hooks::around(&ctx, "read_file", &duplicate_args, "known-failure", None).await?;
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    asynchronous::settle(&ctx, false).await?;
    let failed_key = ctx
        .app
        .store
        .entities("plugin_hook_async")?
        .into_iter()
        .find(|r| r["status"] == "failed")
        .unwrap()["check_id"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::write(ctx.root.join("async.cjs"), "console.log('{}')")?;
    plugin_hooks::around(&ctx, "read_file", &duplicate_args, "later-success", None).await?;
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    asynchronous::settle(&ctx, false).await?;
    assert!(ctx.progress.lock().await.failures.contains(&failed_key));
    asynchronous::close(&ctx, false).await?;
    assert!(
        plugin_hooks::around(&ctx, "read_file", &duplicate_args, "late-source", None)
            .await
            .is_err()
    );
    let reopened = Workbench::open_with_app_server(
        t.path().join("data"),
        t.path().join("root"),
        ctx.app.app_server_executable.clone(),
    )?;
    let receipts = reopened.store.entities("plugin_hook_async")?;
    assert_eq!(receipts.len(), 4);
    assert_eq!(
        receipts
            .iter()
            .filter(|r| r["status"] == "completed")
            .count(),
        3
    );
    assert_eq!(
        receipts.iter().filter(|r| r["status"] == "failed").count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn async_command_cancel_deadline_denial_revocation_and_shared_budgets_reap_processes()
-> Result<()> {
    use codex_workbench::plugin_hooks::{self, asynchronous};
    for mode in [
        "waiting", "cancel", "root", "timeout", "revoke", "tokens", "seconds", "denied",
    ] {
        let (_t, mut ctx) = fixture().await?;
        crate_plugin(&ctx.app)?;
        if mode == "seconds" {
            Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 2;
        }
        std::fs::write(
            ctx.root.join("hang.cjs"),
            "const fs=require('node:fs');fs.writeFileSync('async.pid',String(process.pid));setTimeout(()=>fs.writeFileSync('late-async','bad'),20000)",
        )?;
        trust_hooks(&mut ctx,json!({"PreToolUse":[{"hooks":[{"type":"command","command":"node hang.cjs","async":true,"timeout":if mode=="timeout"{2}else{30}}]}]})).await?;
        plugin_hooks::around(
            &ctx,
            "read_file",
            &json!({"path":"hello.txt"}),
            "async-source",
            None,
        )
        .await?;
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        let id = ctx.app.store.entities("plugin_hook_async")?[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            asynchronous::cancel(&ctx.app, "foreign-run", &id)
                .await
                .is_err()
        );
        let mut pid = None;
        if mode == "waiting" {
            asynchronous::cancel(&ctx.app, &ctx.rid, &id).await?;
        } else if mode == "denied" {
            approve(&ctx.app, &approval, false).await?;
        } else {
            approve(&ctx.app, &approval, true).await?;
            pid = Some(wait_pid(&ctx, "async.pid").await?);
            match mode {
                "cancel" => {
                    asynchronous::cancel(&ctx.app, &ctx.rid, &id).await?;
                }
                "root" => ctx.cancel.cancel(),
                "revoke" => {
                    let entry = plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
                    plugin_hooks::configure(
                        &ctx.app,
                        "default",
                        "fixture-plugin",
                        &json!({"enabled":false,"digest":entry["digest"]}),
                    )
                    .await?;
                }
                "tokens" => {
                    let mut budget = ctx.budget.lock().unwrap();
                    budget.limit = Some(1);
                    budget.used = 1;
                }
                _ => {}
            }
        }
        tokio::time::timeout(Duration::from_secs(6), asynchronous::settle(&ctx, false)).await??;
        let receipt = ctx.app.store.entity("plugin_hook_async", &id)?.unwrap();
        let expected = match mode {
            "timeout" => "timed_out",
            "seconds" | "tokens" => "budget_exhausted",
            "revoke" => "revoked",
            "denied" => "failed",
            _ => "cancelled",
        };
        assert_eq!(receipt["status"], expected, "mode {mode}: {receipt}");
        if matches!(mode, "seconds" | "tokens") {
            assert!(ctx.run_cancel.is_cancelled());
            assert!(
                ctx.limit_reason
                    .lock()
                    .await
                    .as_deref()
                    .unwrap_or("")
                    .contains("预算")
            );
        }
        if let Some(pid) = pid {
            #[cfg(unix)]
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "mode {mode}");
            assert_eq!(receipt["outcome_unknown"], true, "{receipt}");
        } else {
            assert!(!ctx.root.join("async.pid").exists());
            assert_ne!(receipt["outcome_unknown"], true);
        }
        assert!(ctx.progress.lock().await.blocked());
        assert!(!ctx.root.join("late-async").exists());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        assert!(ctx.app.runtime.hook_tasks.lock().await.tasks.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn async_command_cold_pending_and_executing_receipts_do_not_replay_or_overwrite() -> Result<()>
{
    use codex_workbench::plugin_hooks::{self, asynchronous};
    for executing in [false, true] {
        let (t, mut ctx) = fixture().await?;
        crate_plugin(&ctx.app)?;
        trust_hooks(&mut ctx,json!({"PreToolUse":[{"hooks":[{"type":"command","command":"echo $$ > async.pid; sleep 30; touch late-cold","async":true,"timeout":30}]}]})).await?;
        plugin_hooks::around(
            &ctx,
            "read_file",
            &json!({"path":"hello.txt"}),
            "cold-source",
            None,
        )
        .await?;
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        if executing {
            approve(&ctx.app, &approval, true).await?;
            wait_pid(&ctx, "async.pid").await?;
        }
        let reopened = Workbench::open_with_app_server(
            t.path().join("data"),
            t.path().join("root"),
            ctx.app.app_server_executable.clone(),
        )?;
        let recovered = reopened.store.entities("plugin_hook_async")?.remove(0);
        assert_eq!(recovered["status"], "interrupted");
        assert_eq!(recovered["outcome_unknown"], executing);
        assert!(recovered["closed_at"].is_string());
        asynchronous::settle(&ctx, true).await?;
        assert_eq!(
            reopened
                .store
                .entity("plugin_hook_async", recovered["id"].as_str().unwrap())?,
            Some(recovered)
        );
        let count = ctx.app.store.calls(&ctx.rid)?.len();
        assert!(
            plugin_hooks::around(
                &ctx,
                "read_file",
                &json!({"path":"hello.txt"}),
                "cold-source",
                None,
            )
            .await
            .is_err()
        );
        assert_eq!(ctx.app.store.calls(&ctx.rid)?.len(), count);
        assert!(!ctx.root.join("late-cold").exists());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn async_lifecycle_outputs_cannot_stop_submit_or_request_revisions_and_readonly_cannot_execute()
-> Result<()> {
    use codex_workbench::plugin_hooks::{self, asynchronous, lifecycle};
    let (_t, mut ctx) = fixture().await?;
    crate_plugin(&ctx.app)?;
    trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"command","command":"echo '{\"decision\":\"block\",\"reason\":\"ignored\"}'","async":true,"timeout":10}]}],"Stop":[{"hooks":[{"type":"command","command":"echo '{\"decision\":\"block\",\"reason\":\"ignored\"}'","async":true,"timeout":10}]}]})).await?;
    assert_eq!(lifecycle::prompt(&ctx, "real prompt").await?, "");
    let decision = lifecycle::stop(&ctx, "real final", 0).await?;
    assert!(!decision.blocked && !decision.halt);
    for _ in 0..2 {
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        approve(&ctx.app, &approval, true).await?;
    }
    asynchronous::settle(&ctx, false).await?;
    assert!(!ctx.progress.lock().await.blocked());
    let (_t, mut readonly) = fixture().await?;
    crate_plugin(&readonly.app)?;
    Arc::get_mut(&mut readonly).unwrap().request.permission_mode =
        codex_workbench::types::Permission::ReadOnly;
    trust_hooks(&mut readonly,json!({"PreToolUse":[{"hooks":[{"type":"command","command":"touch forbidden","async":true,"timeout":1}]}]})).await?;
    plugin_hooks::around(
        &readonly,
        "read_file",
        &json!({"path":"x"}),
        "readonly",
        None,
    )
    .await?;
    asynchronous::settle(&readonly, false).await?;
    assert!(!readonly.root.join("forbidden").exists());
    assert!(readonly.progress.lock().await.blocked());
    assert!(readonly.app.store.entities("interaction")?.is_empty());
    Ok(())
}

#[derive(Clone)]
struct HookProviderState {
    mode: Arc<Mutex<String>>,
    seen: Arc<Mutex<Vec<Value>>>,
    released: Arc<tokio::sync::Notify>,
}
struct HookProvider {
    state: HookProviderState,
    url: String,
    task: tokio::task::JoinHandle<()>,
    host: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for HookProvider {
    fn drop(&mut self) {
        self.state.released.notify_waiters();
        self.task.abort();
        if let Some(host) = &self.host {
            host.abort();
        }
    }
}
impl HookProvider {
    async fn start(ctx: &mut Arc<RunContext>) -> Result<Self> {
        use axum::{Json, Router, extract::State, routing::post};
        async fn response(
            State(s): State<HookProviderState>,
            Json(request): Json<Value>,
        ) -> Json<Value> {
            let released = s.released.notified();
            s.seen.lock().await.push(request.clone());
            let mode = s.mode.lock().await.clone();
            if mode == "hold" {
                released.await;
            }
            let done = request["messages"]
                .as_array()
                .is_some_and(|m| m.iter().any(|m| m["role"] == "tool"));
            let read = mode == "agent" && !done;
            let escape = mode == "escape";
            let native_child = mode == "native-child"
                && request["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rfind(|m| m["role"] == "user")
                    .is_some_and(|m| m["content"].to_string().contains("NATIVE_EVENT_CHILD:"));
            let called_spawn = request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
                .any(|c| {
                    c["function"]["name"]
                        .as_str()
                        .is_some_and(|n| n.ends_with("spawn_agent"))
                });
            let child_done = request["messages"]
                .to_string()
                .contains("NATIVE_EVENT_CHILD_DONE");
            let native_tool = if mode == "native-child" && !native_child && !child_done {
                request["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(|t| {
                        t["function"]["name"].as_str().filter(|n| {
                            n.ends_with(if called_spawn {
                                "wait_agent"
                            } else {
                                "spawn_agent"
                            })
                        })
                    })
            } else {
                None
            };
            let message = if let Some(name) = native_tool {
                json!({"role":"assistant","tool_calls":[{"id":format!("native-{}-{}",if called_spawn{"wait"}else{"spawn"},s.seen.lock().await.len()),"type":"function","function":{"name":name,"arguments":if called_spawn{json!({"timeout_ms":1000})}else{json!({"task_name":"reader","message":"NATIVE_EVENT_CHILD: report done","fork_turns":"none"})}.to_string()}}]})
            } else if native_child {
                json!({"role":"assistant","content":"NATIVE_EVENT_CHILD_DONE"})
            } else if read || escape {
                json!({"role":"assistant","tool_calls":[{"id":"hook-read","type":"function","function":{"name":if escape{"wb_run_command"}else{"wb_read_file"},"arguments":if escape{json!({"command":"touch escaped-hook"})}else{json!({"path":"hello.txt"})}.to_string()}}]})
            } else {
                json!({"role":"assistant","content":if mode=="invalid"{"{\"ok\":\"true\",\"reason\":\"bad\"}".to_owned()}else{json!({"ok":mode!="block","reason":if mode=="block"{"fixture blocked"}else{"fixture inspected"}}).to_string()}})
            };
            Json(
                json!({"id":"hook-evaluation-fixture","choices":[{"index":0,"message":message,"finish_reason":if read||escape||native_tool.is_some(){"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}}),
            )
        }
        let state = HookProviderState {
            mode: Arc::new(Mutex::new("allow".into())),
            seen: Arc::new(Mutex::new(vec![])),
            released: Arc::new(tokio::sync::Notify::new()),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let router = Router::new()
            .route("/v1/chat/completions", post(response))
            .with_state(state.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let cancel = ctx.cancel.clone();
        let owned = Arc::get_mut(ctx).unwrap();
        owned.model.base_url = Some(url.clone());
        owned.model.protocol = "chat".into();
        owned.run_cancel = cancel;
        *ctx.app.model.lock().await = ctx.model.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        *ctx.app.runtime.address.lock().await = listener.local_addr()?.to_string();
        let router = codex_workbench::api::router(
            ctx.app.clone(),
            std::path::PathBuf::from("/nonexistent-hook-web"),
        );
        let host = Some(tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        }));
        Ok(Self {
            state,
            url,
            task,
            host,
        })
    }
    async fn mode(&self, mode: &str) {
        *self.state.mode.lock().await = mode.into();
    }
    async fn seen(&self) -> usize {
        self.state.seen.lock().await.len()
    }
    async fn wait(&self) -> Result<()> {
        for _ in 0..400 {
            if self.seen().await > 0 {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        anyhow::bail!("检查模型未收到请求：{}", self.url)
    }
}

#[test]
fn prompt_agent_definitions_and_verdicts_reject_silent_defaults_or_mixed_fields() -> Result<()> {
    use codex_workbench::plugin_hooks::{self, models};
    for kind in ["prompt", "agent"] {
        for event in ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"] {
            let raw = json!({event:[{"hooks":[{"type":kind,"prompt":"检查 $ARGUMENTS","model":"fixture","timeout":2,"max_output_tokens":100}]}]});
            assert!(plugin_hooks::validate(&raw).is_ok(), "{raw}");
            for asynchronous in [false, true] {
                let mut allowed = raw.clone();
                allowed[event][0]["hooks"][0]["async"] = json!(asynchronous);
                assert!(plugin_hooks::validate(&allowed).is_ok(), "{allowed}");
            }
        }
    }
    for bad in [
        json!({"type":"prompt"}),
        json!({"type":"agent","prompt":" "}),
        json!({"type":"prompt","prompt":"x","async":"true"}),
        json!({"type":"agent","prompt":"x","command":"echo bad"}),
        json!({"type":"prompt","prompt":"x","max_turns":2}),
        json!({"type":"agent","prompt":"x","max_turns":9}),
        json!({"type":"prompt","prompt":"x","model":""}),
        json!({"type":"prompt","prompt":"x","timeout":31}),
        json!({"type":"prompt","prompt":"x","max_output_tokens":0}),
    ] {
        assert!(plugin_hooks::validate(&json!({"Stop":[{"hooks":[bad]}]})).is_err());
    }
    for bad in [
        "{}",
        "{\"ok\":\"true\",\"reason\":\"bad\"}",
        "{\"ok\":false,\"reason\":\"\"}",
        "{\"ok\":true,\"reason\":\"ok\",\"command\":\"no\"}",
        "```json\n{\"ok\":true,\"reason\":\"ok\"}\n```",
    ] {
        assert!(models::verdict(bad).is_err(), "{bad}");
    }
    assert_eq!(
        models::verdict("{\"ok\":true,\"reason\":\"\"}")?["ok"],
        true
    );
    Ok(())
}

#[tokio::test]
async fn prompt_hooks_approve_before_model_share_usage_cache_and_apply_official_decisions()
-> Result<()> {
    use codex_workbench::plugin_hooks;
    for mode in ["allow", "block", "invalid", "denied"] {
        let (t, mut ctx) = fixture().await?;
        let provider = HookProvider::start(&mut ctx).await?;
        provider.mode(mode).await;
        crate_plugin(&ctx.app)?;
        trust_hooks(&mut ctx,json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"prompt","prompt":"inspect input $ARGUMENTS","model":"review-fixture","timeout":10,"max_output_tokens":128}]}]})).await?;
        let owner = ctx.clone();
        let task = tokio::spawn(async move {
            plugin_hooks::around(
                &owner,
                "read_file",
                &json!({"path":"hello.txt"}),
                "model-source",
                None,
            )
            .await
        });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        assert_eq!(provider.seen().await, 0);
        assert_eq!(approval["payload"]["tool"], "plugin_hook_model");
        approve(&ctx.app, &approval, mode != "denied").await?;
        let result = task.await?;
        assert_eq!(result.is_ok(), mode == "allow");
        assert_eq!(provider.seen().await, usize::from(mode != "denied"));
        let receipts = ctx.app.store.entities("plugin_hook_model")?;
        assert_eq!(receipts.len(), 1);
        assert_eq!(
            receipts[0]["status"],
            if mode == "denied" {
                "denied"
            } else if mode == "invalid" {
                "failed"
            } else {
                "completed"
            },
            "{receipts:?}"
        );
        if mode == "block" {
            assert!(result.unwrap_err().to_string().contains("fixture blocked"));
        }
        if mode == "allow" || mode == "block" {
            let repeated = plugin_hooks::around(
                &ctx,
                "read_file",
                &json!({"path":"hello.txt"}),
                "model-source",
                None,
            )
            .await;
            assert_eq!(repeated.is_ok(), mode == "allow");
            assert_eq!(provider.seen().await, 1);
            let request = provider.state.seen.lock().await[0].clone();
            assert_eq!(request["model"], "review-fixture");
            assert_eq!(request["max_tokens"], 128);
            assert!(request["tools"].is_null());
            assert!(request.to_string().contains("hello.txt"));
            assert_eq!(ctx.budget.lock().unwrap().used, 13);
            assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
            let reopened = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            assert_eq!(
                reopened.store.entities("plugin_hook_model")?[0]["status"],
                "completed"
            );
        }
        assert!(ctx.app.runtime.hook_models.lock().await.is_empty());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn model_hooks_cancel_timeout_revoke_cold_and_token_budget_do_not_repeat_requests()
-> Result<()> {
    use codex_workbench::plugin_hooks::{self, lifecycle, models};
    for mode in ["waiting", "cancel", "timeout", "revoke", "cold", "budget"] {
        let (t, mut ctx) = fixture().await?;
        let provider = HookProvider::start(&mut ctx).await?;
        provider.mode("hold").await;
        crate_plugin(&ctx.app)?;
        if mode == "budget" {
            ctx.budget.lock().unwrap().limit = Some(1);
        }
        trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"prompt","prompt":"wait for inspection","timeout":if mode=="timeout"{2}else{10}}]}]})).await?;
        let owner = ctx.clone();
        let task = tokio::spawn(async move { lifecycle::prompt(&owner, "input marker").await });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        if mode == "waiting" {
            ctx.cancel.cancel();
        } else {
            approve(&ctx.app, &approval, true).await?;
            if mode != "budget" {
                provider.wait().await?;
            }
        }
        if mode == "cancel" {
            ctx.cancel.cancel();
        }
        if mode == "revoke" {
            let entry = plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
            plugin_hooks::configure(
                &ctx.app,
                "default",
                "fixture-plugin",
                &json!({"enabled":false,"digest":entry["digest"]}),
            )
            .await?;
        }
        if mode == "cold" {
            let reopened = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            assert_eq!(
                reopened.store.entities("plugin_hook_model")?[0]["status"],
                "interrupted"
            );
            ctx.cancel.cancel();
        }
        assert!(
            tokio::time::timeout(Duration::from_secs(6), task)
                .await??
                .is_err()
        );
        models::settle(&ctx, true).await;
        let r = ctx.app.store.entities("plugin_hook_model")?.remove(0);
        let expected = match mode {
            "timeout" => "timed_out",
            "revoke" => "revoked",
            "cold" => "interrupted",
            "budget" => "budget_exhausted",
            _ => "cancelled",
        };
        assert_eq!(r["status"], expected, "mode {mode}: {r}");
        assert_eq!(
            provider.seen().await,
            usize::from(!matches!(mode, "waiting" | "budget"))
        );
        assert!(lifecycle::prompt(&ctx, "input marker").await.is_err());
        assert!(ctx.app.runtime.hook_models.lock().await.is_empty());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
    }
    Ok(())
}

#[tokio::test]
async fn agent_hooks_use_official_read_only_session_without_chat_binding_or_nested_hooks()
-> Result<()> {
    use codex_workbench::plugin_hooks::{self, models};
    for mode in ["agent", "escape", "hold"] {
        let (_t, mut ctx) = fixture().await?;
        let provider = HookProvider::start(&mut ctx).await?;
        provider.mode(mode).await;
        crate_plugin(&ctx.app)?;
        if mode == "agent" {
            Arc::get_mut(&mut ctx).unwrap().request.execution_mode =
                codex_workbench::types::ExecutionMode::Ptc;
        }
        std::fs::write(ctx.root.join("hello.txt"), "inspection evidence")?;
        let original = json!({"id":"original-native","rollout":"unchanged"});
        ctx.app
            .store
            .put("kernel_thread", "main", original.clone())?;
        trust_hooks(&mut ctx,json!({"PreToolUse":[{"matcher":"^read_file$","hooks":[{"type":"command","command":"touch nested-hook","timeout":2}]}],"Stop":[{"hooks":[{"type":"agent","prompt":"read hello.txt before deciding","timeout":if mode=="hold"{2}else{15},"max_turns":2,"max_output_tokens":256}]}]})).await?;
        let owner = ctx.clone();
        let mut task = tokio::spawn(async move {
            plugin_hooks::lifecycle::stop(&owner, "original answer", 0).await
        });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        assert_eq!(provider.seen().await, 0);
        approve(&ctx.app, &approval, true).await?;
        let waited = tokio::time::timeout(Duration::from_secs(18), &mut task).await;
        let result = match waited {
            Ok(v) => v?,
            Err(_) => {
                ctx.cancel.cancel();
                models::settle(&ctx, true).await;
                let _ = task.await;
                anyhow::bail!(
                    "agent fixture timeout mode={mode}; receipts={:?}; calls={:?}; requests={:?}; events={:?}",
                    ctx.app.store.entities("plugin_hook_model"),
                    ctx.app.store.calls(&ctx.rid),
                    provider.state.seen.try_lock(),
                    ctx.app.store.events(&ctx.rid, -1)
                );
            }
        };
        if mode == "agent" {
            let decision = result.map_err(|e| {
                anyhow::anyhow!(
                    "{e}; receipts={:?}; calls={:?}; model_requests={:?}",
                    ctx.app.store.entities("plugin_hook_model"),
                    ctx.app.store.calls(&ctx.rid),
                    provider.state.seen.try_lock()
                )
            })?;
            assert!(!decision.blocked && !decision.halt);
            assert_eq!(provider.seen().await, 2);
            assert!(
                provider.state.seen.lock().await[1]
                    .to_string()
                    .contains("inspection evidence")
            );
        } else {
            assert!(result.is_err());
        }
        models::settle(&ctx, true).await;
        assert_eq!(
            ctx.app.store.entity("kernel_thread", "main")?,
            Some(original)
        );
        assert_eq!(ctx.app.store.entities("kernel_thread")?.len(), 1);
        assert!(!ctx.root.join("escaped-hook").exists());
        assert!(!ctx.root.join("nested-hook").exists());
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .all(|c| c["name"] != "plugin_hook_command")
        );
        assert!(ctx.app.runtime.hook_models.lock().await.is_empty());
        for request in provider.state.seen.lock().await.iter() {
            let tools = request["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 3);
            assert!(tools.iter().all(|t| matches!(
                t["function"]["name"].as_str(),
                Some("wb_read_file" | "wb_list_files" | "wb_search_files")
            )));
        }
        let events = ctx.app.store.events(&ctx.rid, -1)?;
        let pid = events
            .iter()
            .find(|e| e["kind"] == "hook_agent_started")
            .and_then(|e| e["pid"].as_i64())
            .ok_or_else(|| anyhow::anyhow!("agent PID缺失: {events:?}"))?;
        #[cfg(unix)]
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
        if mode == "agent" {
            let id = ctx.app.store.entities("plugin_hook_model")?[0]["call_id"].clone();
            assert!(
                ctx.app
                    .store
                    .calls(&ctx.rid)?
                    .iter()
                    .any(|c| c["name"] == "read_file"
                        && c["parent_call_id"] == id
                        && c["result"]["ok"] == true)
            );
            assert_eq!(ctx.budget.lock().unwrap().used, 26);
        }
    }
    Ok(())
}

fn async_mcp_definition(event: &str, mode: &str, seconds: u64) -> Value {
    let input = match event {
        "UserPromptSubmit" => "${prompt}",
        "Stop" => "${last_assistant_message}",
        _ => "${tool_input}",
    };
    json!({event:[{"hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","async":true,"timeout":seconds,"input":{"event":"${hook_event_name}","input":input,"mode":mode,"decision":"deny"}}]}]})
}
async fn mcp_calls(server: &McpServer, count: usize) -> Result<()> {
    for _ in 0..400 {
        if server.state().await?["calls"].as_array().unwrap().len() == count {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    anyhow::bail!(
        "MCP call count did not reach {count}: {:?}",
        server.state().await?
    )
}

#[tokio::test]
async fn async_mcp_four_events_nonblocking_deduplicated_and_control_outputs_are_evidence()
-> Result<()> {
    use codex_workbench::plugin_hooks::{self, asynchronous, lifecycle};
    let server = McpServer::start().await?;
    let (_t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    std::fs::write(ctx.root.join("hello.txt"), "original evidence")?;
    let mut definition = json!({});
    for event in ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"] {
        definition[event] = async_mcp_definition(event, "hold", 30)[event].clone();
    }
    trust_hooks(&mut ctx, definition).await?;
    let read = tokio::time::timeout(
        Duration::from_secs(2),
        codex_workbench::tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":"hello.txt"}),
            "mcp-original",
            None,
        ),
    )
    .await??;
    assert_eq!(read["ok"], true);
    assert!(read.get("hook_context").is_none());
    assert!(lifecycle::prompt(&ctx, "unblocked input").await?.is_empty());
    let decision = lifecycle::stop(&ctx, "unblocked answer", 0).await?;
    assert!(!decision.blocked && !decision.halt);
    assert_eq!(ctx.app.store.entities("plugin_hook_async")?.len(), 4);
    assert!(
        server.state().await?["calls"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let args = json!({"path":"hello.txt"});
    let (a, b) = tokio::join!(
        plugin_hooks::around(&ctx, "read_file", &args, "mcp-original", None),
        plugin_hooks::around(&ctx, "read_file", &args, "mcp-original", None)
    );
    a?;
    b?;
    assert_eq!(ctx.app.store.entities("plugin_hook_async")?.len(), 4);
    for count in 1..=4 {
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        approve(&ctx.app, &approval, true).await?;
        mcp_calls(&server, count).await?;
        reqwest::get(server.url.replace("/mcp", "/__release")).await?;
    }
    asynchronous::settle(&ctx, false).await?;
    let jobs = ctx.app.store.entities("plugin_hook_async")?;
    for job in &jobs {
        assert_eq!(job["status"], "completed", "{job}");
        assert_eq!(job["handler_type"], "mcp_tool");
        assert_eq!(job["connector_id"], "fixture");
        assert_eq!(job["remote_tool"], "hook_guard");
        assert_eq!(job["result"]["control_effects_applied"], false);
        assert!(job["tool_name"].as_str().unwrap().starts_with("external_"));
        assert!(
            ctx.app
                .store
                .calls(&ctx.rid)?
                .iter()
                .any(|c| c["call_id"] == job["call_id"]
                    && c["name"] == job["tool_name"]
                    && c["parent_call_id"] == job["parent_call_id"]
                    && c["result"]["ok"] == true)
        );
    }
    let state = server.state().await?;
    for event in ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"] {
        assert!(
            state["calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["arguments"]["event"] == event)
        );
    }
    assert!(state["deletes"].as_u64().unwrap() >= 4);
    assert_eq!(ctx.budget.lock().unwrap().used, 0);
    assert!(!ctx.progress.lock().await.blocked());
    asynchronous::close(&ctx, false).await?;
    assert!(
        plugin_hooks::around(&ctx, "read_file", &args, "after-seal", None)
            .await
            .is_err()
    );
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 4);
    Ok(())
}

#[tokio::test]
async fn async_mcp_cancel_timeout_authority_budget_and_known_failures_keep_remote_identity()
-> Result<()> {
    use codex_workbench::plugin_hooks::{asynchronous, lifecycle};
    for mode in [
        "waiting",
        "cancel",
        "root",
        "timeout",
        "waiting-timeout",
        "revoke",
        "connection-waiting",
        "connection",
        "tokens",
        "seconds",
        "denied",
        "error",
        "oversized",
    ] {
        let server = McpServer::start().await?;
        let (_t, mut ctx) = fixture().await?;
        install(&mut ctx, &server).await?;
        if mode == "seconds" {
            Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 2;
        }
        if mode == "tokens" {
            ctx.budget.lock().unwrap().limit = Some(1);
        }
        trust_hooks(
            &mut ctx,
            async_mcp_definition(
                "UserPromptSubmit",
                if matches!(mode, "error" | "oversized") {
                    mode
                } else {
                    "hold"
                },
                if mode.contains("timeout") { 2 } else { 30 },
            ),
        )
        .await?;
        lifecycle::prompt(&ctx, "input").await?;
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        let job = ctx.app.store.entities("plugin_hook_async")?.remove(0);
        let waiting = matches!(
            mode,
            "waiting" | "waiting-timeout" | "connection-waiting" | "denied"
        );
        if !waiting {
            approve(&ctx.app, &approval, true).await?;
            mcp_calls(&server, 1).await?;
        }
        match mode {
            "waiting" | "cancel" => {
                asynchronous::cancel(&ctx.app, &ctx.rid, job["id"].as_str().unwrap()).await?;
            }
            "root" => ctx.cancel.cancel(),
            "denied" => approve(&ctx.app, &approval, false).await?,
            "revoke" => {
                let entry = codex_workbench::plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
                codex_workbench::plugin_hooks::configure(
                    &ctx.app,
                    "default",
                    "fixture-plugin",
                    &json!({"enabled":false,"digest":entry["digest"]}),
                )
                .await?;
            }
            "connection" | "connection-waiting" => {
                let mut connector = ctx.app.store.entity("connector", "fixture")?.unwrap();
                connector["connected"] = json!(false);
                ctx.app.store.put("connector", "fixture", connector)?;
            }
            "tokens" => ctx.budget.lock().unwrap().used = 1,
            _ => {}
        }
        tokio::time::timeout(Duration::from_secs(5), asynchronous::settle(&ctx, false)).await??;
        let receipt = ctx
            .app
            .store
            .entity("plugin_hook_async", job["id"].as_str().unwrap())?
            .unwrap();
        let status = match mode {
            "revoke" | "connection" | "connection-waiting" => "revoked",
            "tokens" | "seconds" => "budget_exhausted",
            "timeout" | "waiting-timeout" => "timed_out",
            "error" | "oversized" | "denied" => "failed",
            _ => "cancelled",
        };
        assert_eq!(receipt["status"], status, "{mode}: {receipt}");
        let unknown = !waiting && !matches!(mode, "error" | "oversized");
        assert_eq!(receipt["outcome_unknown"], unknown, "{mode}: {receipt}");
        if unknown {
            assert!(ctx.progress.lock().await.unknown.contains(&format!(
                "{}:{}",
                job["tool_name"].as_str().unwrap(),
                job["call_id"].as_str().unwrap()
            )));
            assert!(!ctx.progress.lock().await.unknown.contains(&format!(
                "plugin_hook_command:{}",
                job["call_id"].as_str().unwrap()
            )));
            // The remote service can finish after client cancellation: do not claim rollback.
            reqwest::get(server.url.replace("/mcp", "/__release")).await?;
            assert_eq!(server.state().await?["effects"], 1);
            assert_ne!(
                ctx.app
                    .store
                    .entity("plugin_hook_async", job["id"].as_str().unwrap())?
                    .unwrap()["status"],
                "completed"
            );
        }
        assert_eq!(
            server.state().await?["calls"].as_array().unwrap().len(),
            usize::from(!waiting)
        );
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        assert!(ctx.app.runtime.hook_tasks.lock().await.tasks.is_empty());
        assert!(ctx.progress.lock().await.blocked());
    }
    Ok(())
}

#[tokio::test]
async fn async_mcp_cold_waiting_and_executing_receipts_never_replay_or_overwrite() -> Result<()> {
    use codex_workbench::plugin_hooks::{asynchronous, lifecycle};
    for executing in [false, true] {
        let server = McpServer::start().await?;
        let (t, mut ctx) = fixture().await?;
        install(&mut ctx, &server).await?;
        trust_hooks(
            &mut ctx,
            async_mcp_definition("UserPromptSubmit", "hold", 30),
        )
        .await?;
        lifecycle::prompt(&ctx, "cold input").await?;
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        if executing {
            approve(&ctx.app, &approval, true).await?;
            mcp_calls(&server, 1).await?;
        }
        let reopened = Workbench::open_with_app_server(
            t.path().join("data"),
            t.path().join("root"),
            ctx.app.app_server_executable.clone(),
        )?;
        let record = reopened.store.entities("plugin_hook_async")?.remove(0);
        assert_eq!(record["status"], "interrupted");
        assert_eq!(record["outcome_unknown"], executing);
        assert!(record["closed_at"].is_string());
        asynchronous::settle(&ctx, true).await?;
        assert_eq!(
            reopened
                .store
                .entity("plugin_hook_async", record["id"].as_str().unwrap())?,
            Some(record)
        );
        let before_calls = ctx.app.store.calls(&ctx.rid)?.len();
        assert!(lifecycle::prompt(&ctx, "cold input").await?.is_empty());
        assert_eq!(ctx.app.store.calls(&ctx.rid)?.len(), before_calls);
        assert_eq!(
            server.state().await?["calls"].as_array().unwrap().len(),
            usize::from(executing)
        );
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[cfg(feature = "app-server")]
#[tokio::test]
async fn async_mcp_stdio_readonly_policy_cancellation_and_timeout_reap_owned_processes()
-> Result<()> {
    use codex_workbench::plugin_hooks::{asynchronous, lifecycle};
    let node = String::from_utf8(
        std::process::Command::new("node")
            .args(["-p", "process.execPath"])
            .output()?
            .stdout,
    )?
    .trim()
    .to_owned();
    for mode in [
        "normal",
        "cancel",
        "timeout",
        "readonly-read",
        "readonly-ask",
    ] {
        let (_t, mut ctx) = fixture().await?;
        if mode.starts_with("readonly") {
            Arc::get_mut(&mut ctx).unwrap().request.permission_mode =
                codex_workbench::types::Permission::ReadOnly;
        }
        let script = ctx.root.join("mcp_apps.cjs");
        std::fs::write(&script, include_str!("fixtures/mcp_apps.cjs"))?;
        let calls = ctx.root.join("stdio-calls");
        let pids = ctx.root.join("stdio-pids");
        ctx.app.store.put("connector","fixture",json!({"id":"fixture","name":"Stdio Hook","transport":"stdio","command":node,"args":[script],"workspace_id":"default","launch_approved":true,"env":if mode=="readonly-read"{json!({})}else{json!({"MCP_CALL_LOG":calls,"MCP_PID_LOG":pids})},"tools":[]}))?;
        crate_plugin(&ctx.app)?;
        codex_workbench::integrations::connect(&ctx.app, "fixture").await?;
        if mode != "readonly-ask" {
            grant_read(&mut ctx).await?;
        }
        trust_hooks(
            &mut ctx,
            async_mcp_definition(
                "UserPromptSubmit",
                if matches!(mode, "normal" | "readonly-read") {
                    "normal"
                } else {
                    "hang"
                },
                if mode == "timeout" { 2 } else { 30 },
            ),
        )
        .await?;
        if mode == "readonly-read" {
            Arc::get_mut(&mut ctx).unwrap().capabilities["local_memory"] =
                json!({"disable_on_external_context":true});
        }
        lifecycle::prompt(&ctx, "stdio input").await?;
        if !mode.starts_with("readonly") {
            for _ in 0..400 {
                if calls.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(calls.exists(), "stdio call missing {mode}");
        }
        let job = ctx.app.store.entities("plugin_hook_async")?.remove(0);
        if mode == "cancel" {
            asynchronous::cancel(&ctx.app, &ctx.rid, job["id"].as_str().unwrap()).await?;
        }
        tokio::time::timeout(Duration::from_secs(5), asynchronous::settle(&ctx, false)).await??;
        let record = ctx
            .app
            .store
            .entity("plugin_hook_async", job["id"].as_str().unwrap())?
            .unwrap();
        assert_eq!(
            record["status"],
            match mode {
                "normal" | "readonly-read" => "completed",
                "cancel" => "cancelled",
                "timeout" => "timed_out",
                _ => "failed",
            },
            "{mode}: {record}"
        );
        assert_eq!(record["outcome_unknown"], false);
        assert!(ctx.app.store.entities("interaction")?.is_empty());
        assert!(ctx.capabilities.get("hook_async").is_none());
        if mode == "readonly-read" {
            let evidence = ctx.app.store.calls(&ctx.rid)?;
            assert_eq!(evidence.len(), 1);
            let pid = evidence[0]["result"]["result"]["structuredContent"]["pid"]
                .as_i64()
                .unwrap();
            #[cfg(unix)]
            assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
            continue;
        }
        if mode == "readonly-ask" {
            assert!(!calls.exists());
        } else {
            assert_eq!(std::fs::read_to_string(&calls)?.lines().count(), 1);
        }
        for pid in std::fs::read_to_string(&pids)?.lines() {
            #[cfg(unix)]
            assert_eq!(
                unsafe { libc::kill(pid.parse::<i32>()?, 0) },
                -1,
                "stdio child remains {pid}"
            );
        }
    }
    Ok(())
}

async fn trust_async_model(
    ctx: &mut Arc<RunContext>,
    kind: &str,
    event: &str,
    timeout: u64,
) -> Result<()> {
    crate_plugin(&ctx.app)?;
    let mut hook = json!({"type":kind,"async":true,"prompt":"inspect hello.txt and $ARGUMENTS","timeout":timeout});
    if kind == "agent" {
        hook["max_turns"] = json!(2);
    }
    trust_hooks(ctx, json!({event:[{"hooks":[hook]}]})).await
}
async fn wait_model_request(provider: &HookProvider) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), async {
        while provider.seen().await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}
async fn assert_model_drained(ctx: &RunContext) -> Result<()> {
    assert!(ctx.app.runtime.hook_models.lock().await.is_empty());
    assert!(ctx.app.runtime.hook_tasks.lock().await.tasks.is_empty());
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
    assert!(ctx.progress.lock().await.unknown.is_empty());
    for event in ctx.app.store.events(&ctx.rid, -1)? {
        if event["kind"] == "hook_agent_spawned" {
            let pid = event["pid"].as_i64().unwrap();
            #[cfg(unix)]
            assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1, "unreaped {pid}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn async_model_four_events_approve_once_correlate_and_preserve_readonly_agent() -> Result<()>
{
    use codex_workbench::plugin_hooks::{self, asynchronous, lifecycle};
    for kind in ["prompt", "agent"] {
        for event in ["PreToolUse", "PostToolUse", "UserPromptSubmit", "Stop"] {
            let (_t, mut ctx) = fixture().await?;
            Arc::get_mut(&mut ctx).unwrap().request.permission_mode =
                codex_workbench::types::Permission::ReadOnly;
            let provider = HookProvider::start(&mut ctx).await?;
            provider
                .mode(if kind == "agent" { "agent" } else { "allow" })
                .await;
            std::fs::write(ctx.root.join("hello.txt"), "async inspection evidence")?;
            let binding = json!({"id":"original-native","rollout":"unchanged"});
            ctx.app
                .store
                .put("kernel_thread", "main", binding.clone())?;
            trust_async_model(&mut ctx, kind, event, 30).await?;
            if event.ends_with("ToolUse") {
                let read = tokio::time::timeout(
                    Duration::from_secs(2),
                    codex_workbench::tools::dispatch(
                        ctx.clone(),
                        "read_file",
                        json!({"path":"hello.txt"}),
                        "original-async-read",
                        None,
                    ),
                )
                .await??;
                assert_eq!(read["ok"], true);
                assert!(read.get("hook_context").is_none());
                if event == "PreToolUse" {
                    let args = json!({"path":"hello.txt"});
                    let (a, b) = tokio::join!(
                        plugin_hooks::around(&ctx, "read_file", &args, "original-async-read", None),
                        plugin_hooks::around(&ctx, "read_file", &args, "original-async-read", None)
                    );
                    a?;
                    b?;
                }
            } else if event == "Stop" {
                let decision = lifecycle::stop(&ctx, "already delivered answer", 0).await?;
                assert!(!decision.blocked && !decision.halt);
            } else {
                assert!(
                    lifecycle::prompt(&ctx, "already delivered input")
                        .await?
                        .is_empty()
                );
            }
            assert_eq!(ctx.app.store.entities("plugin_hook_async")?.len(), 1);
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            assert_eq!(provider.seen().await, 0);
            assert_eq!(approval["payload"]["tool"], "plugin_hook_model");
            approve(&ctx.app, &approval, true).await?;
            tokio::time::timeout(Duration::from_secs(30), asynchronous::settle(&ctx, false))
                .await??;
            let job = ctx.app.store.entities("plugin_hook_async")?.remove(0);
            let model = ctx.app.store.entities("plugin_hook_model")?.remove(0);
            assert_eq!(
                job["status"], "completed",
                "{kind}/{event}: {job} / {model}"
            );
            assert_eq!(job["handler_type"], kind);
            assert_eq!(job["evaluation_id"], model["id"]);
            assert_eq!(job["call_id"], model["call_id"]);
            assert_eq!(model["hook_job_id"], job["id"]);
            assert_eq!(model["execution_mode"], "async");
            assert_eq!(job["result"]["control_effects_applied"], false);
            assert_eq!(provider.seen().await, if kind == "agent" { 2 } else { 1 });
            assert_eq!(
                ctx.budget.lock().unwrap().used,
                if kind == "agent" { 26 } else { 13 }
            );
            assert_eq!(
                ctx.app.store.entity("kernel_thread", "main")?,
                Some(binding)
            );
            if kind == "agent" {
                assert!(
                    provider.state.seen.lock().await[1]
                        .to_string()
                        .contains("async inspection evidence")
                );
                for request in provider.state.seen.lock().await.iter() {
                    assert_eq!(request["tools"].as_array().unwrap().len(), 3);
                }
                assert!(
                    ctx.app.store.calls(&ctx.rid)?.iter().any(
                        |c| c["name"] == "read_file" && c["parent_call_id"] == model["call_id"]
                    )
                );
            }
            assert!(!ctx.progress.lock().await.blocked());
            assert_model_drained(&ctx).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn async_model_negative_invalid_denied_require_attention_without_retroactive_control()
-> Result<()> {
    use codex_workbench::plugin_hooks::{asynchronous, lifecycle};
    for kind in ["prompt", "agent"] {
        for mode in ["block", "invalid", "denied"] {
            let (_t, mut ctx) = fixture().await?;
            let provider = HookProvider::start(&mut ctx).await?;
            provider.mode(mode).await;
            trust_async_model(&mut ctx, kind, "Stop", 30).await?;
            let decision = lifecycle::stop(&ctx, "keep original answer", 0).await?;
            assert!(!decision.blocked && !decision.halt);
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            approve(&ctx.app, &approval, mode != "denied").await?;
            asynchronous::settle(&ctx, false).await?;
            let job = ctx.app.store.entities("plugin_hook_async")?.remove(0);
            let model = ctx.app.store.entities("plugin_hook_model")?.remove(0);
            assert_eq!(job["status"], "failed", "{kind}/{mode}: {job}");
            assert_eq!(
                model["status"],
                if mode == "block" {
                    "completed"
                } else if mode == "denied" {
                    "denied"
                } else {
                    "failed"
                }
            );
            if mode == "block" {
                assert_eq!(job["decision"]["ok"], false);
            }
            assert_eq!(job["result"]["control_effects_applied"], false);
            assert_eq!(job["outcome_unknown"], false);
            assert_eq!(provider.seen().await, usize::from(mode != "denied"));
            assert!(ctx.progress.lock().await.blocked());
            assert_model_drained(&ctx).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn async_model_cancel_timeout_revoke_and_parent_budgets_drain_before_terminal() -> Result<()>
{
    use codex_workbench::plugin_hooks::{self, asynchronous, lifecycle};
    for kind in ["prompt", "agent"] {
        for mode in [
            "waiting",
            "running",
            "starting",
            "root",
            "timeout",
            "waiting-timeout",
            "revoke",
            "seconds",
            "tokens",
            "reserved",
        ] {
            if mode == "starting" && kind != "agent" {
                continue;
            }
            let (_t, mut ctx) = fixture().await?;
            if mode == "seconds" {
                Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 2;
            }
            if mode == "starting" {
                let image = _t.path().join("unexecuted-hook-agent");
                std::fs::copy(&ctx.app.app_server_executable, &image)?;
                let app = &mut Arc::get_mut(&mut ctx).unwrap().app;
                Arc::get_mut(app).unwrap().app_server_executable = image;
            }
            let provider = HookProvider::start(&mut ctx).await?;
            provider.mode("hold").await;
            if mode == "reserved" {
                ctx.budget.lock().unwrap().limit = Some(1);
            }
            trust_async_model(
                &mut ctx,
                kind,
                "UserPromptSubmit",
                if mode.contains("timeout") { 2 } else { 30 },
            )
            .await?;
            lifecycle::prompt(&ctx, "background input").await?;
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            let job = ctx.app.store.entities("plugin_hook_async")?.remove(0);
            if !matches!(mode, "waiting" | "waiting-timeout") {
                approve(&ctx.app, &approval, true).await?;
                if mode == "starting" {
                    tokio::time::timeout(Duration::from_secs(5), async {
                        loop {
                            if ctx
                                .app
                                .store
                                .events(&ctx.rid, -1)
                                .unwrap()
                                .iter()
                                .any(|e| e["kind"] == "hook_agent_spawned")
                            {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    })
                    .await?;
                } else if !matches!(mode, "reserved" | "timeout" | "seconds") {
                    wait_model_request(&provider).await?;
                }
            }
            match mode {
                "waiting" | "running" | "starting" => {
                    asynchronous::cancel(&ctx.app, &ctx.rid, job["id"].as_str().unwrap()).await?;
                }
                "root" => ctx.cancel.cancel(),
                "revoke" => {
                    let entry = plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
                    plugin_hooks::configure(
                        &ctx.app,
                        "default",
                        "fixture-plugin",
                        &json!({"enabled":false,"digest":entry["digest"]}),
                    )
                    .await?;
                }
                "tokens" => {
                    let mut budget = ctx.budget.lock().unwrap();
                    budget.limit = Some(1);
                    budget.used = 1;
                }
                _ => {}
            }
            tokio::time::timeout(Duration::from_secs(5), asynchronous::settle(&ctx, false))
                .await??;
            let record = ctx
                .app
                .store
                .entity("plugin_hook_async", job["id"].as_str().unwrap())?
                .unwrap();
            assert_eq!(
                record["status"],
                match mode {
                    "revoke" => "revoked",
                    "tokens" | "seconds" | "reserved" => "budget_exhausted",
                    "timeout" | "waiting-timeout" => "timed_out",
                    _ => "cancelled",
                },
                "{kind}/{mode}: {record}"
            );
            assert_eq!(record["outcome_unknown"], false);
            if matches!(mode, "waiting" | "waiting-timeout" | "reserved") {
                assert_eq!(provider.seen().await, 0);
            }
            assert!(ctx.progress.lock().await.blocked());
            assert_model_drained(&ctx).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn async_model_cold_pending_and_running_never_reissue_or_invent_unknown_mutations()
-> Result<()> {
    use codex_workbench::plugin_hooks::{asynchronous, lifecycle};
    for kind in ["prompt", "agent"] {
        for running in [false, true] {
            let (t, mut ctx) = fixture().await?;
            let provider = HookProvider::start(&mut ctx).await?;
            provider.mode("hold").await;
            trust_async_model(&mut ctx, kind, "UserPromptSubmit", 30).await?;
            lifecycle::prompt(&ctx, "recover input").await?;
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            if running {
                approve(&ctx.app, &approval, true).await?;
                wait_model_request(&provider).await?;
            }
            let reopened = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            let job = reopened.store.entities("plugin_hook_async")?.remove(0);
            let model = reopened.store.entities("plugin_hook_model")?.remove(0);
            assert_eq!(job["status"], "interrupted");
            assert_eq!(job["outcome_unknown"], false);
            assert_eq!(model["status"], "interrupted");
            asynchronous::settle(&ctx, true).await?;
            assert_eq!(
                reopened
                    .store
                    .entity("plugin_hook_async", job["id"].as_str().unwrap())?,
                Some(job)
            );
            assert_eq!(
                reopened
                    .store
                    .entity("plugin_hook_model", model["id"].as_str().unwrap())?,
                Some(model)
            );
            let calls = ctx.app.store.calls(&ctx.rid)?.len();
            assert!(lifecycle::prompt(&ctx, "recover input").await?.is_empty());
            assert_eq!(ctx.app.store.calls(&ctx.rid)?.len(), calls);
            assert_eq!(provider.seen().await, usize::from(running));
            assert_model_drained(&ctx).await?;
        }
    }
    Ok(())
}

async fn native_run_done(app: &Arc<Workbench>, rid: &str, approve_all: bool) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if approve_all {
                for item in app.store.entities("interaction")?.into_iter().filter(|i| {
                    i["run_id"] == rid
                        && i["status"] == "pending"
                        && i["kind"] == "approval_request"
                }) {
                    if app
                        .runtime
                        .interactions
                        .lock()
                        .await
                        .contains_key(item["id"].as_str().unwrap())
                    {
                        approve(app, &item, true).await?;
                    }
                }
            }
            let run = app.store.run(rid)?;
            if !matches!(run["status"].as_str(), Some("running" | "waiting"))
                && !app.runtime.active.lock().await.contains_key(rid)
            {
                return Ok::<_, anyhow::Error>(run);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?
}
fn native_body(event: &str, kind: &str) -> Value {
    json!({"thread_id":"native-test-thread","plugin_id":"fixture-plugin","handler":format!("{event}:0:0"),"invocation":0,"instance":"process-one","input":{},"event":{"session_id":"native-test-thread","hook_event_name":event,"cwd":"fixture","source":"startup","turn_id":"native-turn","model":"fixture","permission_mode":"default","kind":kind}})
}

#[tokio::test]
async fn native_events_real_session_model_compaction_and_subagent_boundaries() -> Result<()> {
    let (_t, mut ctx) = fixture().await?;
    let provider = HookProvider::start(&mut ctx).await?;
    crate_plugin(&ctx.app)?;
    std::fs::write(
        ctx.root.join("native.cjs"),
        "const fs=require('node:fs');let s='';process.stdin.on('data',b=>s+=b).on('end',()=>{fs.appendFileSync('native.log',s+String.fromCharCode(10));console.log('{}')})",
    )?;
    let mut hooks = json!({});
    for event in [
        "SessionStart",
        "SessionEnd",
        "PreModelRequest",
        "PostModelRequest",
        "PreCompact",
        "PostCompact",
        "SubagentStart",
        "SubagentStop",
    ] {
        hooks[event] =
            json!([{"hooks":[{"type":"command","command":"node native.cjs","timeout":15}]}]);
    }
    trust_hooks(&mut ctx, hooks).await?;
    ctx.app
        .store
        .finish(&ctx.rid, "completed", "fixture setup")?;
    let request = |prompt: &str, operation: Value| {
        serde_json::from_value::<RunRequest>(
            json!({"thread_id":"native-events","prompt":prompt,"budget_seconds":60,"execution_mode":"native","operation":operation}),
        )
    };
    let first = ctx
        .app
        .start_run(request("native first", Value::Null)?, None)
        .await?;
    let result = native_run_done(&ctx.app, &first, true).await?;
    assert_eq!(result["status"], "completed", "{result}");
    let mapping = ctx
        .app
        .store
        .entity("kernel_thread", "native-events")?
        .unwrap();
    let records = ctx.app.store.entities("plugin_hook_phase")?;
    for event in [
        "SessionStart",
        "SessionEnd",
        "PreModelRequest",
        "PostModelRequest",
    ] {
        let phase = records
            .iter()
            .find(|r| r["run_id"] == first && r["event"] == event)
            .ok_or_else(|| anyhow::anyhow!("missing native {event}: {records:?}"))?;
        assert_eq!(phase["status"], "completed");
        assert_eq!(phase["input"]["event"]["session_id"], mapping["id"]);
    }
    let compact = ctx
        .app
        .start_run(request("compact native context", json!("compact"))?, None)
        .await?;
    let result = native_run_done(&ctx.app, &compact, true).await?;
    assert_eq!(result["status"], "completed", "{result}");
    let records = ctx.app.store.entities("plugin_hook_phase")?;
    for event in ["PreCompact", "PostCompact"] {
        assert!(
            records.iter().any(|r| r["run_id"] == compact
                && r["event"] == event
                && r["status"] == "completed"),
            "{records:?}"
        );
    }
    provider.mode("native-child").await;
    let mut child_request = request("native parent spawn reader", Value::Null)?;
    child_request.thread_id = "native-child-events".into();
    let child = ctx.app.start_run(child_request, None).await?;
    let result = native_run_done(&ctx.app, &child, true).await?;
    assert_eq!(result["status"], "completed", "{result}");
    let records = ctx.app.store.entities("plugin_hook_phase")?;
    for event in ["SubagentStart", "SubagentStop"] {
        let phase = records
            .iter()
            .find(|r| r["run_id"] == child && r["event"] == event)
            .ok_or_else(|| anyhow::anyhow!("missing {event}; agents={:?}; requests={:?}",ctx.app.store.entities("kernel_agent"),provider.state.seen.try_lock().map(|rs|rs.iter().map(|r|json!({"agent_tools":r["tools"].as_array().into_iter().flatten().filter_map(|t|t["function"]["name"].as_str()).filter(|n|n.contains("agent")).collect::<Vec<_>>(),"users":r["messages"].as_array().into_iter().flatten().filter(|m|m["role"]=="user").map(|m|m["content"].to_string().chars().take(700).collect::<String>()).collect::<Vec<_>>()})).collect::<Vec<_>>())))?;
        assert!(phase["agent_id"].is_string());
        assert_eq!(phase["agent_id"], phase["input"]["event"]["agent_id"]);
        assert_eq!(phase["status"], "completed");
    }
    let log = std::fs::read_to_string(ctx.root.join("native.log"))?;
    for line in log.lines() {
        let input: Value = serde_json::from_str(line)?;
        assert!(input["session_id"].as_str().unwrap().contains('-'));
    }
    trust_hooks(&mut ctx,json!({"Interrupt":[{"hooks":[{"type":"command","command":"touch forbidden-interrupt-effect","timeout":2}]}],"PostModelRequest":[{"hooks":[{"type":"command","command":"node native.cjs","timeout":2}]}]})).await?;
    provider.mode("hold").await;
    let before = provider.seen().await;
    let cancelled = ctx
        .app
        .start_run(request("cancel native request", Value::Null)?, None)
        .await?;
    tokio::time::timeout(Duration::from_secs(15), async {
        while provider.seen().await == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    ctx.app.cancel_run(&cancelled).await?;
    let result = native_run_done(&ctx.app, &cancelled, false).await?;
    assert_eq!(result["status"], "cancelled");
    let records = ctx.app.store.entities("plugin_hook_phase")?;
    assert!(
        records.iter().any(|r| r["run_id"] == cancelled
            && r["event"] == "Interrupt"
            && r["status"] == "interrupted"),
        "missing cancelled native Interrupt: {records:?}"
    );
    assert!(!ctx.root.join("forbidden-interrupt-effect").exists());
    assert!(
        ctx.app
            .store
            .calls(&cancelled)?
            .iter()
            .all(|c| c["name"] != "plugin_hook_command")
    );
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn native_events_delegate_identity_cold_cancel_timeout_revoke_and_budget() -> Result<()> {
    use codex_workbench::plugin_hooks::{self, asynchronous, native};
    for mode in [
        "normal", "waiting", "running", "timeout", "revoke", "cold", "budget", "async",
    ] {
        let (t, mut ctx) = fixture().await?;
        let provider = HookProvider::start(&mut ctx).await?;
        provider
            .mode(if mode == "normal" || mode == "async" {
                "allow"
            } else {
                "hold"
            })
            .await;
        if mode == "budget" {
            ctx.budget.lock().unwrap().limit = Some(1);
        }
        crate_plugin(&ctx.app)?;
        trust_hooks(&mut ctx,json!({"SessionStart":[{"hooks":[{"type":"prompt","prompt":"native inspection","async":mode=="async","timeout":if mode=="timeout"{2}else{30}}]}]})).await?;
        let body = native_body("SessionStart", "prompt");
        let owner = ctx.clone();
        let input = body.clone();
        let task = tokio::spawn(async move { native::execute(&owner, &input).await });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        if mode == "waiting" {
            ctx.cancel.cancel();
        } else {
            approve(&ctx.app, &approval, true).await?;
            if !matches!(mode, "budget" | "async") {
                provider.wait().await?;
            }
        }
        if mode == "running" {
            ctx.cancel.cancel();
        }
        if mode == "revoke" {
            let e = plugin_hooks::snapshot(&ctx.app, "default")?.remove(0);
            plugin_hooks::configure(
                &ctx.app,
                "default",
                "fixture-plugin",
                &json!({"enabled":false,"digest":e["digest"]}),
            )
            .await?;
        }
        let recovered = if mode == "cold" {
            let app = Workbench::open_with_app_server(
                t.path().join("data"),
                t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            ctx.cancel.cancel();
            Some(app.store.entities("plugin_hook_phase")?.remove(0))
        } else {
            None
        };
        let result = tokio::time::timeout(Duration::from_secs(5), task).await??;
        assert_eq!(
            result.is_ok(),
            matches!(mode, "normal" | "async"),
            "{mode}: {result:?}"
        );
        asynchronous::settle(&ctx, false).await?;
        if mode == "normal" {
            let before = provider.seen().await;
            let mut wrong_family = body.clone();
            wrong_family["event"]["session_id"] = json!("another-session-family");
            assert!(native::execute(&ctx, &wrong_family).await.is_err());
            assert_eq!(provider.seen().await, before);
            assert!(ctx.app.runtime.interactions.lock().await.is_empty());
            assert!(native::execute(&ctx, &body).await.is_ok());
            assert_eq!(provider.seen().await, before);
            let mut next = body.clone();
            next["instance"] = json!("process-two");
            let owner = ctx.clone();
            let task = tokio::spawn(async move { native::execute(&owner, &next).await });
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            approve(&ctx.app, &approval, true).await?;
            task.await??;
            assert_eq!(provider.seen().await, before + 1);
        } else if let Some(saved) = recovered {
            assert_eq!(
                ctx.app
                    .store
                    .entity("plugin_hook_phase", saved["id"].as_str().unwrap())?,
                Some(saved)
            );
            assert!(native::execute(&ctx, &body).await.is_err());
        }
        if mode == "async" {
            assert_eq!(
                ctx.app.store.entities("plugin_hook_async")?[0]["status"],
                "completed"
            );
            let definition = json!({"type":"prompt","prompt":"native sibling inspection","async":true,"timeout":30});
            trust_hooks(
                &mut ctx,
                json!({"SessionStart":[{"hooks":[definition.clone(),definition]}]}),
            )
            .await?;
            for (index, mode) in [(0, "block"), (1, "allow")] {
                provider.mode(mode).await;
                let mut next = body.clone();
                next["handler"] = json!(format!("SessionStart:0:{index}"));
                next["invocation"] = json!(index + 1);
                let owner = ctx.clone();
                let task = tokio::spawn(async move { native::execute(&owner, &next).await });
                let approval = pending_approval(&ctx.app, &ctx.rid).await?;
                approve(&ctx.app, &approval, true).await?;
                task.await??;
                asynchronous::settle(&ctx, false).await?;
            }
            let jobs = ctx.app.store.entities("plugin_hook_async")?;
            let siblings = &jobs
                .iter()
                .filter(|j| j["digest"] == ctx.capabilities["hooks"][0]["digest"])
                .collect::<Vec<_>>();
            assert_eq!(siblings.len(), 2);
            assert_ne!(siblings[0]["check_id"], siblings[1]["check_id"]);
            let failed = siblings.iter().find(|j| j["status"] == "failed").unwrap();
            assert!(siblings.iter().any(|j| j["status"] == "completed"));
            assert!(
                ctx.progress
                    .lock()
                    .await
                    .failures
                    .contains(failed["check_id"].as_str().unwrap())
            );
        }
        assert!(ctx.app.runtime.hook_models.lock().await.is_empty());
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
        assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
        assert!(ctx.progress.lock().await.unknown.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn native_events_permission_checks_never_grant_user_approval_or_hold_mutation_lock()
-> Result<()> {
    for mode in [
        "allow",
        "original-denied",
        "deny",
        "hook-denied",
        "timeout",
        "cancel",
        "cold",
    ] {
        let (_t, mut ctx) = fixture().await?;
        let _provider = HookProvider::start(&mut ctx).await?;
        crate_plugin(&ctx.app)?;
        let output=json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":if mode=="deny"{"deny"}else{"allow"},"message":"fixture permission"}}}).to_string();
        let command = if mode == "timeout" {
            "sleep 10".into()
        } else {
            format!("printf '%s' '{output}'")
        };
        trust_hooks(&mut ctx,json!({"PermissionRequest":[{"matcher":"^run_command$","hooks":[{"type":"command","command":command,"timeout":2}]}]})).await?;
        let owner = ctx.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(
                owner,
                "run_command",
                json!({"command":"touch original-effect","sandbox_permissions":"require_escalated","justification":"fixture explicit sandbox approval"}),
                "native-permission-original",
                None,
            )
            .await
        });
        let approval = pending_approval(&ctx.app, &ctx.rid).await?;
        assert_eq!(approval["payload"]["tool"], "plugin_hook_command");
        let recovered = if mode == "cold" {
            let reopened = Workbench::open_with_app_server(
                _t.path().join("data"),
                _t.path().join("root"),
                ctx.app.app_server_executable.clone(),
            )?;
            Some(reopened.store.entities("plugin_hook_phase")?.remove(0))
        } else {
            None
        };
        if mode == "cancel" || mode == "cold" {
            ctx.cancel.cancel();
        } else {
            approve(&ctx.app, &approval, mode != "hook-denied").await?;
        }
        if matches!(mode, "allow" | "original-denied") {
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            assert_eq!(approval["payload"]["tool"], "run_command");
            assert!(!ctx.root.join("original-effect").exists());
            approve(&ctx.app, &approval, mode == "allow").await?;
        }
        let result = tokio::time::timeout(Duration::from_secs(5), task).await??;
        if mode == "cold" {
            assert!(result.is_err());
        } else {
            let result = result?;
            assert_eq!(result["ok"], mode == "allow", "{mode}: {result}");
        }
        assert_eq!(ctx.root.join("original-effect").exists(), mode == "allow");
        if let Some(saved) = recovered {
            assert_eq!(
                ctx.app
                    .store
                    .entity("plugin_hook_phase", saved["id"].as_str().unwrap())?,
                Some(saved)
            );
        }
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn actual_directory_requests_honor_permission_hooks_and_still_need_the_user() -> Result<()> {
    for (hook_allow, user_yes) in [(false, false), (true, false), (true, true)] {
        let (temp, mut ctx) = fixture().await?;
        let _provider = HookProvider::start(&mut ctx).await?;
        crate_plugin(&ctx.app)?;
        let extra = temp.path().join("permission-extra");
        std::fs::create_dir(&extra)?;
        std::fs::write(extra.join("sample"), "authorized fixture")?;
        let output=json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":if hook_allow {"allow"} else {"deny"},"message":"fixture directory permission"}}}).to_string();
        trust_hooks(&mut ctx,json!({"PermissionRequest":[{"matcher":"^request_permissions$","hooks":[{"type":"command","command":format!("printf '%s' '{output}'"),"timeout":2}]}]})).await?;
        let owner = ctx.clone();
        let target = extra.clone();
        let task = tokio::spawn(async move {
            codex_workbench::tools::dispatch(
                owner,
                "request_permissions",
                json!({"permissions":{"file_system":{"read":[target]}}}),
                "extra-permission",
                None,
            )
            .await
        });
        let hook = pending_approval(&ctx.app, &ctx.rid).await?;
        assert_eq!(hook["payload"]["tool"], "plugin_hook_command");
        approve(&ctx.app, &hook, true).await?;
        if hook_allow {
            let approval = pending_approval(&ctx.app, &ctx.rid).await?;
            assert_eq!(approval["payload"]["tool"], "request_permissions");
            assert_eq!(
                ctx.app.runtime.permissions.list("main")?["grants"],
                json!([])
            );
            approve(&ctx.app, &approval, user_yes).await?;
        }
        let result = tokio::time::timeout(Duration::from_secs(5), task).await???;
        assert_eq!(result["ok"], hook_allow, "{result}");
        let read = codex_workbench::tools::dispatch(
            ctx.clone(),
            "read_file",
            json!({"path":extra.join("sample")}),
            "read-extra",
            None,
        )
        .await?;
        assert_eq!(read["ok"], hook_allow && user_yes, "{read}");
        assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    }
    Ok(())
}

#[test]
fn native_events_schema_and_sources_keep_only_explicit_private_delegates() -> Result<()> {
    use codex_workbench::plugin_hooks::{self, native};
    for event in codex_hooks::HOOK_EVENT_NAMES {
        let raw =
            json!({event:[{"hooks":[{"type":"command","command":"printf '{}'","async":true}]}]});
        assert!(plugin_hooks::validate(&raw).is_ok(), "{event}");
        let matched = json!({event:[{"matcher":"[","hooks":[{"type":"command","command":"x"}]}]});
        assert!(plugin_hooks::validate(&matched).is_err());
        let entries = vec![json!({"plugin_id":"fixture-plugin","hooks":raw})];
        let sources = native::sources(&entries, std::env::current_dir()?.as_path())?;
        assert_eq!(sources.is_empty(), !native::is_native(event));
        for source in sources {
            let value = serde_json::to_value(source.hooks)?;
            assert!(!value.to_string().contains("printf"));
            assert!(value.to_string().contains("mcp_tool"));
            assert_eq!(
                value[event][0]["hooks"][0]["timeout"],
                if matches!(event, "SessionEnd" | "Interrupt") {
                    1
                } else {
                    30
                }
            );
        }
        if matches!(event, "SessionEnd" | "Interrupt") {
            let sources = native::sources(
                &[
                    json!({"plugin_id":"fixture-plugin","hooks":{event:[{"hooks":[{"type":"command","command":"x","timeout":30}]}]}}),
                ],
                std::env::current_dir()?.as_path(),
            )?;
            let value = serde_json::to_value(&sources[0].hooks)?;
            assert_eq!(value[event][0]["hooks"][0]["timeout"], 3);
        }
    }
    assert!(plugin_hooks::validate(&json!({"InventedEvent":[]})).is_err());
    Ok(())
}

#[tokio::test]
async fn native_events_host_override_preserves_ordinary_defaults_and_exact_event_input()
-> Result<()> {
    use codex_hooks::{
        HookMcpCall, HookMcpExecutor, HookMcpOutput, Hooks, HooksConfig, HostedHooks,
    };
    #[derive(Default)]
    struct Capture {
        seen: std::sync::Mutex<Vec<(HookMcpCall, Value)>>,
    }
    impl HookMcpExecutor for Capture {
        fn execute(
            &self,
            _call: HookMcpCall,
        ) -> futures::future::BoxFuture<'_, Result<HookMcpOutput>> {
            Box::pin(async { anyhow::bail!("event-aware dispatch required") })
        }
        fn execute_event(
            &self,
            call: HookMcpCall,
            event: Value,
        ) -> futures::future::BoxFuture<'_, Result<HookMcpOutput>> {
            Box::pin(async move {
                self.seen.lock().unwrap().push((call, event));
                Ok(HookMcpOutput {
                    text: "{}".into(),
                    source_tool_namespace: None,
                })
            })
        }
    }
    let temp = tempfile::tempdir()?;
    let sources = codex_workbench::plugin_hooks::native::sources(
        &[
            json!({"plugin_id":"fixture-plugin","hooks":{"SessionEnd":[{"hooks":[{"type":"command","command":"must never directly spawn"}]}]}}),
        ],
        temp.path(),
    )?;
    let config = HooksConfig {
        feature_enabled: true,
        bypass_hook_trust: true,
        plugin_hook_sources: sources.clone(),
        ..Default::default()
    };
    let capture = Arc::new(Capture::default());
    let id = codex_protocol::ThreadId::new();
    let (ordinary, _) = Hooks::new(config.clone(), id, capture.clone())?;
    assert!(ordinary.preview_session_end().is_empty());
    assert!(
        ordinary
            .startup_warnings()
            .iter()
            .any(|s| s.contains("MCP hooks are not supported"))
    );
    let (hosted, _) = HostedHooks {
        config: config.clone(),
        executor: capture.clone(),
    }
    .build(id)?;
    assert!(
        hosted.startup_warnings().is_empty(),
        "{:?}",
        hosted.startup_warnings()
    );
    assert_eq!(hosted.preview_session_end().len(), 1);
    let refreshed = hosted.reconfigured(HooksConfig::default());
    assert_eq!(refreshed.preview_session_end().len(), 1);
    let result = refreshed
        .run_session_end(codex_hooks::SessionEndRequest {
            session_id: id,
            turn_id: "native-end".into(),
            cwd: codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path(temp.path())?,
            transcript_path: None,
        })
        .await;
    assert_eq!(result.hook_events.len(), 1);
    assert!(matches!(
        result.hook_events[0].run.status,
        codex_protocol::protocol::HookRunStatus::Completed
    ));
    let seen = capture.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].0.metadata.as_ref().unwrap()["host_thread_id"],
        id.to_string()
    );
    assert_eq!(seen[0].1["hook_event_name"], "SessionEnd");
    assert_eq!(seen[0].1["session_id"], id.to_string());
    assert!(seen[0].0.input.is_empty());
    assert_eq!(seen[0].0.timeout, Duration::from_secs(1));
    drop(seen);
    let mut unsafe_config = config;
    unsafe_config.plugin_hook_sources[0].hooks = serde_json::from_value(
        json!({"SessionEnd":[{"hooks":[{"type":"command","command":"touch forbidden"}]}]}),
    )?;
    assert!(
        HostedHooks {
            config: unsafe_config,
            executor: capture
        }
        .build(id)
        .is_err()
    );
    assert!(!temp.path().join("forbidden").exists());
    Ok(())
}

#[tokio::test]
async fn native_events_reuse_mcp_observer_memory_boundary_agent_and_failed_commands() -> Result<()>
{
    use codex_workbench::plugin_hooks::{models, native};
    let server = McpServer::start().await?;
    let (_t, mut ctx) = fixture().await?;
    install(&mut ctx, &server).await?;
    trust_hooks(&mut ctx,json!({"PreModelRequest":[{"hooks":[{"type":"mcp_tool","server":"fixture","tool":"hook_guard","input":{"event":"${hook_event_name}","mode":"normal"},"timeout":2}]}]})).await?;
    Arc::get_mut(&mut ctx).unwrap().capabilities["local_memory"] =
        json!({"disable_on_external_context":true});
    let mut body = native_body("PreModelRequest", "mcp_tool");
    body["input"] = json!({"event":"PreModelRequest","mode":"normal"});
    let owner = ctx.clone();
    let task = tokio::spawn(async move { native::execute(&owner, &body).await });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    let result = task.await??;
    assert_eq!(result["source_tool_namespace"], "fixture");
    assert!(ctx.app.store.entity("kernel_thread", "main")?.is_none());
    assert!(ctx.capabilities["hook_native_no_context"].is_null());
    assert_eq!(server.state().await?["calls"].as_array().unwrap().len(), 1);
    trust_hooks(
        &mut ctx,
        json!({"PostModelRequest":[{"hooks":[{"type":"command","command":"exit 2","timeout":2}]}]}),
    )
    .await?;
    let owner = ctx.clone();
    let task = tokio::spawn(async move {
        native::execute(&owner, &native_body("PostModelRequest", "command")).await
    });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    assert!(task.await?.is_err());
    assert!(ctx.progress.lock().await.blocked());
    let (_t, mut ctx) = fixture().await?;
    let provider = HookProvider::start(&mut ctx).await?;
    provider.mode("agent").await;
    std::fs::write(ctx.root.join("hello.txt"), "native agent evidence")?;
    crate_plugin(&ctx.app)?;
    trust_hooks(&mut ctx,json!({"SessionStart":[{"hooks":[{"type":"agent","prompt":"inspect hello.txt","max_turns":2,"timeout":15}]}]})).await?;
    let owner = ctx.clone();
    let task = tokio::spawn(async move {
        native::execute(&owner, &native_body("SessionStart", "agent")).await
    });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    task.await??;
    models::settle(&ctx, true).await;
    assert_eq!(provider.seen().await, 2);
    assert_eq!(ctx.app.store.entities("plugin_hook_phase")?.len(), 1);
    assert!(ctx.app.store.entities("kernel_thread")?.is_empty());
    assert_model_drained(&ctx).await?;
    Ok(())
}

#[tokio::test]
async fn parent_budget_hook_receipt_is_independent_of_timer_cancellation_order() -> Result<()> {
    let (_t, mut ctx) = fixture().await?;
    let provider = HookProvider::start(&mut ctx).await?;
    provider.mode("hold").await;
    crate_plugin(&ctx.app)?;
    trust_hooks(&mut ctx,json!({"UserPromptSubmit":[{"hooks":[{"type":"prompt","prompt":"parent budget deadline","timeout":20}]}]})).await?;
    Arc::get_mut(&mut ctx).unwrap().request.budget_seconds = 1;
    let owner = ctx.clone();
    let task = tokio::spawn(async move {
        codex_workbench::plugin_hooks::lifecycle::prompt(&owner, "budget inspection").await
    });
    let approval = pending_approval(&ctx.app, &ctx.rid).await?;
    approve(&ctx.app, &approval, true).await?;
    provider.wait().await?;
    assert!(
        !ctx.cancel.is_cancelled(),
        "no outer timer has cancelled the parent"
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(4), task)
            .await??
            .is_err()
    );
    assert!(
        ctx.cancel.is_cancelled(),
        "budget completion cancels its owner without an outer timer"
    );
    assert!(ctx.run_cancel.is_cancelled());
    assert_eq!(
        ctx.app.store.entities("plugin_hook_model")?[0]["status"],
        "budget_exhausted"
    );
    assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
    assert!(ctx.app.runtime.interactions.lock().await.is_empty());
    Ok(())
}
