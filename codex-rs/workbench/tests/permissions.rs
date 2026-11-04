#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{
    Workbench,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, atomic::AtomicU64},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

fn context(app: Arc<Workbench>, mode: &str, thread: &str) -> Result<Arc<RunContext>> {
    app.store.put(
        "thread",
        thread,
        json!({"id":thread,"workspace_id":"default","isolation":"shared","archived":false}),
    )?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"permission fixture","thread_id":thread,"permission_mode":mode,"full_access_approved":mode=="full-access","execution_mode":"native","budget_seconds":60}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        root: app.default_workspace.clone(),
        app,
        rid,
        request,
        agent_id: None,
        cancel: Default::default(),
        run_cancel: Default::default(),
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Default::default(),
        mutations: Default::default(),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Default::default(),
        model: Default::default(),
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Default::default(),
        used_tokens: Arc::new(AtomicU64::new(0)),
        capabilities: json!({}),
    }))
}
fn fixture(mode: &str) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("inside"), "inside")?;
    let extra = temp.path().join("extra");
    std::fs::create_dir(&extra)?;
    std::fs::write(extra.join("sample"), "outside")?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    Ok((temp, context(app, mode, "fixture")?))
}
async fn call(ctx: Arc<RunContext>, name: &str, args: Value) -> Result<Value> {
    tools::dispatch(ctx, name, args, &codex_workbench::types::id("call"), None).await
}
async fn answer(ctx: &RunContext, approved: bool, scope: &str) -> Result<()> {
    let id = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let Some(item) = ctx
                .app
                .store
                .entities("interaction")
                .unwrap()
                .into_iter()
                .find(|i| i["run_id"] == ctx.rid && i["status"] == "pending")
            {
                break item["id"].as_str().unwrap().to_owned();
            }
            tokio::task::yield_now().await;
        }
    })
    .await?;
    let body = json!({"approved":approved,"scope":scope});
    codex_workbench::permissions::validate_response(
        &ctx.app.store.entity("interaction", &id)?.unwrap(),
        &body,
    )?;
    ctx.app
        .runtime
        .interactions
        .lock()
        .await
        .remove(&id)
        .unwrap()
        .send(body)
        .unwrap();
    Ok(())
}
async fn grant(
    ctx: Arc<RunContext>,
    permission: Value,
    approved: bool,
    scope: &str,
) -> Result<Value> {
    let owner = ctx.clone();
    let task = tokio::spawn(async move {
        call(
            owner,
            "request_permissions",
            json!({"reason":"fixture directory","permissions":permission}),
        )
        .await
    });
    answer(&ctx, approved, scope).await?;
    task.await?
}
async fn command(ctx: Arc<RunContext>, cmd: String) -> Result<Value> {
    call(ctx, "run_command", json!({"command":cmd,"timeout":5})).await
}
fn no_approval(ctx: &RunContext) -> Result<()> {
    assert!(ctx.app.store.entities("interaction")?.is_empty());
    Ok(())
}

#[cfg(feature = "app-server")]
#[tokio::test]
async fn full_access_and_workspace_local_operations_do_not_prompt() -> Result<()> {
    for mode in ["workspace-write", "full-access"] {
        let (_temp, ctx) = fixture(mode)?;
        assert_eq!(
            command(
                ctx.clone(),
                "printf local | /usr/bin/tr a-z A-Z > generated; /bin/cat generated".into()
            )
            .await?["ok"],
            true
        );
        assert_eq!(
            std::fs::read_to_string(ctx.root.join("generated"))?,
            "LOCAL"
        );
        assert_eq!(
            call(ctx.clone(), "read_file", json!({"path":"inside"})).await?["ok"],
            true
        );
        assert_eq!(
            call(
                ctx.clone(),
                "apply_patch",
                json!({"path":"inside","old_text":"inside","new_text":"edited"})
            )
            .await?["ok"],
            true
        );
        no_approval(&ctx)?;
        if mode == "full-access" {
            let outside = ctx.root.parent().unwrap().join("extra/sample");
            assert_eq!(
                command(ctx.clone(), format!("/bin/cat '{}'", outside.display())).await?["ok"],
                true
            );
            no_approval(&ctx)?;
        }
    }
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn turn_read_grant_reaches_files_commands_agents_but_cannot_write_or_escape() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write")?;
    let extra = temp.path().join("extra");
    let read = json!({"path":extra.join("sample")});
    assert_eq!(
        call(ctx.clone(), "read_file", read.clone()).await?["ok"],
        false
    );
    let result = grant(
        ctx.clone(),
        json!({"file_system":{"read":[extra]}}),
        true,
        "turn",
    )
    .await?;
    assert_eq!(result["result"]["granted"], true);
    let opened = call(ctx.clone(), "read_file", read.clone()).await?;
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(
        call(
            ctx.for_agent("child".into(), ctx.cancel.child_token()),
            "read_file",
            read.clone()
        )
        .await?["ok"],
        true
    );
    let result = command(
        ctx.clone(),
        format!("/bin/cat '{}'", extra.join("sample").display()),
    )
    .await?;
    assert_eq!(result["ok"], true, "{result}");
    assert!(result.to_string().contains("outside"));
    let denied = command(
        ctx.clone(),
        format!("printf forbidden > '{}'", extra.join("forbidden").display()),
    )
    .await?;
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(!extra.join("forbidden").exists());
    assert_eq!(
        call(
            ctx.clone(),
            "apply_patch",
            json!({"path":extra.join("sample"),"old_text":"outside","new_text":"bad"})
        )
        .await?["ok"],
        false
    );
    assert_eq!(std::fs::read_to_string(extra.join("sample"))?, "outside");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(ctx.app.data.join("workbench.sqlite"), extra.join("escape"))?;
        assert_eq!(
            call(
                ctx.clone(),
                "read_file",
                json!({"path":extra.join("escape")})
            )
            .await?["ok"],
            false
        );
    }
    ctx.app.runtime.permissions.finish_turn(&ctx.rid);
    assert_eq!(call(ctx.clone(), "read_file", read).await?["ok"], false);
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn session_write_grants_survive_next_turn_but_not_other_chats_revoke_or_restart() -> Result<()>
{
    let (temp, ctx) = fixture("workspace-write")?;
    let extra = temp.path().join("extra");
    grant(
        ctx.clone(),
        json!({"file_system":{"write":[extra]}}),
        true,
        "session",
    )
    .await?;
    ctx.app.runtime.permissions.finish_turn(&ctx.rid);
    ctx.app.store.finalize(
        &ctx.rid,
        "completed",
        "fixture",
        json!({"thread_id":"fixture"}),
    )?;
    let next = context(ctx.app.clone(), "workspace-write", "fixture")?;
    let outcome = command(
        next.clone(),
        format!("printf actual > '{}'", extra.join("created").display()),
    )
    .await?;
    assert_eq!(outcome["ok"], true, "{outcome}");
    assert_eq!(std::fs::read_to_string(extra.join("created"))?, "actual");
    let mut ptc = next.for_agent("child".into(), next.cancel.child_token());
    Arc::get_mut(&mut ptc).unwrap().request.execution_mode =
        codex_workbench::types::ExecutionMode::Ptc;
    assert_eq!(call(ptc,"run_code",json!({"code":format!("result = call_tool('read_file', {{'path': '{}'}})",extra.join("created").display())})).await?["ok"],true);
    let other = context(ctx.app.clone(), "workspace-write", "other")?;
    assert_eq!(
        call(other, "read_file", json!({"path":extra.join("sample")})).await?["ok"],
        false
    );
    let mut readonly = next.for_agent("readonly".into(), next.cancel.child_token());
    Arc::get_mut(&mut readonly).unwrap().request.permission_mode =
        codex_workbench::types::Permission::ReadOnly;
    assert!(
        codex_workbench::workspace::project_roots::tool_path_for(
            &readonly,
            extra.join("created").to_str().unwrap(),
            true
        )
        .is_err()
    );
    ctx.app.runtime.permissions.revoke("fixture")?;
    assert_eq!(
        call(next, "read_file", json!({"path":extra.join("sample")})).await?["ok"],
        false
    );
    let reloaded = Workbench::open(temp.path().join("data"), ctx.root.clone())?;
    let cold = context(reloaded, "workspace-write", "fixture")?;
    assert_eq!(
        call(cold, "read_file", json!({"path":extra.join("sample")})).await?["ok"],
        false
    );
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn permission_denial_cancellation_and_path_replacement_never_grant_access() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write")?;
    let extra = temp.path().join("extra");
    let rejected = grant(
        ctx.clone(),
        json!({"file_system":{"write":[extra]}}),
        false,
        "turn",
    )
    .await?;
    assert_eq!(rejected["result"]["granted"], false);
    assert_eq!(
        call(
            ctx.clone(),
            "read_file",
            json!({"path":extra.join("sample")})
        )
        .await?["ok"],
        false
    );
    grant(
        ctx.clone(),
        json!({"file_system":{"read":[extra]}}),
        true,
        "session",
    )
    .await?;
    std::fs::rename(&extra, temp.path().join("old-extra"))?;
    std::fs::create_dir(&extra)?;
    std::fs::write(extra.join("sample"), "replacement")?;
    assert_eq!(
        call(
            ctx.clone(),
            "read_file",
            json!({"path":extra.join("sample")})
        )
        .await?["ok"],
        false
    );
    ctx.app.runtime.permissions.revoke("fixture")?;
    let owner = ctx.clone();
    let task = tokio::spawn(async move {
        call(
            owner,
            "request_permissions",
            json!({"permissions":{"file_system":{"read":[extra]}}}),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while ctx.app.runtime.interactions.lock().await.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    ctx.cancel.cancel();
    assert_eq!(task.await??["ok"], false);
    assert_eq!(
        ctx.app.runtime.permissions.list("fixture")?["grants"],
        json!([])
    );
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn explicit_command_escalation_requires_approval_and_does_not_change_next_command()
-> Result<()> {
    let (temp, ctx) = fixture("workspace-write")?;
    let file = temp.path().join("extra/sample");
    for approved in [false, true] {
        let owner = ctx.clone();
        let args = json!({"command":format!("/bin/cat '{}'",file.display()),"timeout":5,"sandbox_permissions":"require_escalated","justification":"Read the reviewed fixture outside the workspace"});
        let task = tokio::spawn(async move { call(owner, "run_command", args).await });
        answer(&ctx, approved, "once").await?;
        assert_eq!(task.await??["ok"], approved);
    }
    assert_eq!(
        command(ctx, format!("/bin/cat '{}'", file.display())).await?["ok"],
        false
    );
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn revoking_a_grant_stops_dependent_background_commands() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write")?;
    let extra = temp.path().join("extra");
    grant(
        ctx.clone(),
        json!({"file_system":{"write":[extra]}}),
        true,
        "session",
    )
    .await?;
    let started = extra.join("started");
    let late = extra.join("late");
    let outcome=call(ctx.clone(),"run_command",json!({"command":format!("printf started > '{}'; /bin/sleep 10; printf late > '{}'",started.display(),late.display()),"run_in_background":true,"timeout":20})).await?;
    assert_eq!(outcome["ok"], true, "{outcome}");
    tokio::time::timeout(Duration::from_secs(4), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    ctx.app.runtime.permissions.revoke("fixture")?;
    let id = outcome["result"]["job_id"].as_str().unwrap();
    let job = ctx.app.runtime.jobs.lock().await.get(id).unwrap().clone();
    tokio::time::timeout(Duration::from_secs(4), async {
        while job.result.lock().await.is_none() {
            job.finished.notified().await;
        }
    })
    .await?;
    assert!(!late.exists());
    assert_ne!(job.result.lock().await.as_ref().unwrap()["exit_code"], 0);
    Ok(())
}

#[test]
fn approval_response_cannot_confuse_tool_scope_and_permission_scope() {
    let permission = json!({"payload":{"permission_request":true}});
    assert!(
        codex_workbench::permissions::validate_response(
            &permission,
            &json!({"approved":true,"scope":"session"})
        )
        .is_ok()
    );
    assert!(
        codex_workbench::permissions::validate_response(
            &permission,
            &json!({"approved":true,"scope":"run"})
        )
        .is_err()
    );
    assert!(
        codex_workbench::permissions::validate_response(
            &json!({}),
            &json!({"approved":true,"scope":"session"})
        )
        .is_err()
    );
}

#[cfg(feature = "app-server")]
#[tokio::test]
async fn network_grants_change_the_real_command_sandbox_and_revoke() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_temp, ctx) = fixture("workspace-write")?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0; 2048];
            let _ = stream.read(&mut request).await;
            let _ = stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nPERMITTED",
                )
                .await;
        }
    });
    let cmd = format!(
        "/usr/bin/curl --disable --noproxy '*' --silent --max-time 2 http://127.0.0.1:{port}/"
    );
    let before = command(ctx.clone(), cmd.clone()).await?;
    assert_eq!(before["ok"], false, "{before}");
    grant(
        ctx.clone(),
        json!({"network":{"enabled":true}}),
        true,
        "session",
    )
    .await?;
    let allowed = command(ctx.clone(), cmd.clone()).await?;
    assert_eq!(allowed["ok"], true, "{allowed}");
    assert!(allowed.to_string().contains("PERMITTED"));
    ctx.app.runtime.permissions.revoke("fixture")?;
    assert_eq!(command(ctx, cmd).await?["ok"], false);
    server.abort();
    Ok(())
}

#[cfg(feature = "app-server")]
#[tokio::test]
async fn a_pending_permission_cannot_survive_revoke_or_project_scope_change() -> Result<()> {
    for revoke in [false, true] {
        let (temp, ctx) = fixture("workspace-write")?;
        let extra = temp.path().join("extra");
        let owner = ctx.clone();
        let task = tokio::spawn(async move {
            call(
                owner,
                "request_permissions",
                json!({"permissions":{"file_system":{"write":[extra]}}}),
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(4), async {
            while ctx.app.runtime.interactions.lock().await.is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await?;
        if revoke {
            ctx.app.runtime.permissions.revoke("fixture")?;
        } else {
            let mut project = ctx.app.store.entity("project", "default")?.unwrap();
            std::fs::create_dir(temp.path().join("other"))?;
            project["folders"] = json!([{"id":"primary","path":ctx.root},{"id":"other","path":temp.path().join("other")}]);
            project["primary_folder_id"] = json!("primary");
            ctx.app.store.put("project", "default", project)?;
        }
        answer(&ctx, true, "session").await?;
        assert_eq!(task.await??["ok"], false);
        assert_eq!(
            ctx.app.runtime.permissions.list("fixture")?["grants"],
            json!([])
        );
    }
    Ok(())
}
