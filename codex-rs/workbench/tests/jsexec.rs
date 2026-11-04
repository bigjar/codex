#![cfg(feature = "js-runtime")]
#![allow(clippy::unwrap_used)]
use anyhow::{Context, Result};
use codex_workbench::{
    Workbench, jsexec,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("fixture.txt"), "before")?;
    let mut app = Workbench::open(temporary.path().join("data"), root)?;
    let host = std::env::var_os("WORKBENCH_JS_TEST_HOST")
        .map(std::path::PathBuf::from)
        .or({
            #[cfg(feature = "bundled-js-host")]
            {
                option_env!("CARGO_BIN_EXE_codex-workbench-js-host").map(Into::into)
            }
            #[cfg(not(feature = "bundled-js-host"))]
            {
                None
            }
        })
        .unwrap_or_else(|| {
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex-code-mode-host".into()
        });
    let service = if let Ok(digest) = std::env::var("WORKBENCH_JS_TEST_HOST_SHA256") {
        jsexec::Service::with_trusted_host(host, digest)
    } else {
        jsexec::Service::with_host_program(host)
    };
    anyhow::ensure!(
        service.available(),
        "trusted JS test host unavailable: {}",
        service.status()
    );
    Arc::get_mut(&mut app).unwrap().runtime.js = service;
    Ok((temporary, app))
}
async fn context(app: Arc<Workbench>, thread: &str) -> Result<Arc<RunContext>> {
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":thread,"prompt":"synthetic JS fixture","workspace":app.default_workspace,"workspace_source":app.default_workspace,"permission_mode":"workspace-write","execution_mode":"native","budget_seconds":60,"budget_tokens":20000}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    app.store.put(
        "thread",
        thread,
        json!({"id":thread,"workspace_id":"default"}),
    )?;
    let model = app.model.lock().await.clone();
    let cancel = CancellationToken::new();
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        root: app.default_workspace.clone(),
        app,
        rid,
        agent_id: None,
        request,
        cancel: cancel.child_token(),
        run_cancel: cancel,
        started: Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        model,
        budget: Arc::new(std::sync::Mutex::new(Budget {
            limit: Some(20000),
            ..Budget::default()
        })),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({"tools":[]}),
    }))
}
async fn exec(ctx: Arc<RunContext>, code: &str, call: &str) -> Result<Value> {
    tools::dispatch(ctx.clone(), "run_js", json!({"code":code}), call, None)
        .await
        .with_context(|| {
            format!(
                "JS stage {call}; host status: {}",
                ctx.app.runtime.js.status()
            )
        })
}
fn text(value: &Value) -> String {
    value["result"]["content"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(|item| item["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
#[tokio::test]
#[ignore = "requires a verified official installed host or explicitly pinned selfbuilt host; run --include-ignored"]
async fn official_store_load_scope_isolation_and_automatic_tool_dispatch() -> Result<()> {
    let (_temporary, app) = fixture()?;
    let ctx = context(app.clone(), "js-a").await?;
    assert!(
        tools::catalog(&ctx)
            .await?
            .iter()
            .any(|tool| tool["name"] == "run_js")
    );
    let first = exec(
        ctx.clone(),
        "store('counter',{n:41}); text(typeof process); text(typeof require); text(typeof fetch);",
        "js-first",
    )
    .await?;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(text(&first), "undefined\nundefined\nundefined");
    app.store
        .finish(&ctx.rid, "completed", "fixture cell completed")?;
    let next = context(app.clone(), "js-a").await?;
    let output=exec(next.clone(),"const saved=load('counter'); text(saved.n+1); text(await tools.read_file({path:'fixture.txt'}));","js-next").await?;
    assert_eq!(output["ok"], true, "{output}");
    assert!(text(&output).contains("42"));
    assert!(text(&output).contains("before"));
    let foreign = context(app.clone(), "js-b").await?;
    assert!(
        text(&exec(foreign.clone(), "text(load('counter'));", "js-other").await?)
            .contains("undefined")
    );
    let child = next.for_agent("child".into(), next.cancel.child_token());
    assert!(text(&exec(child, "text(load('counter'));", "js-child").await?).contains("undefined"));
    for (call, accepted) in [("js-denied", false), ("js-write", true)] {
        let clone = next.clone();
        let pending = tokio::spawn(async move {
            let code = if accepted {
                "text(await tools.apply_patch({path:'fixture.txt',old_text:'before',new_text:'after'}));"
            } else {
                "text(await tools.apply_patch({path:'fixture.txt',old_text:'not-the-observed-text',new_text:'after'}));"
            };
            exec(clone, code, call).await
        });
        let result = pending.await??;
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(
            std::fs::read_to_string(next.root.join("fixture.txt"))?,
            if accepted { "after" } else { "before" }
        );
    }
    assert!(
        app.store
            .calls(&next.rid)?
            .iter()
            .any(|call| call["name"] == "apply_patch"
                && call["parent_call_id"].as_str() == Some("js-write"))
    );
    for (source, call) in [
        ("await import('node:fs');", "js-import"),
        ("store('opaque',()=>1);", "js-opaque"),
        ("await tools.run_js({code:'text(1)'});", "js-recursion"),
    ] {
        let output = exec(next.clone(), source, call).await?;
        assert_eq!(output["ok"], false, "{output}");
    }
    let reset = tools::dispatch(
        next.clone(),
        "run_js",
        json!({"code":"text(load('counter'));","reset":true}),
        "js-reset",
        None,
    )
    .await?;
    assert_eq!(reset["ok"], true, "{reset}");
    assert!(text(&reset).contains("undefined"));
    app.runtime.js.shutdown().await;
    Ok(())
}
#[tokio::test]
#[ignore = "requires a verified official installed host; owned-process resource failure fixture"]
async fn timeout_root_cancel_and_bounded_memory_reclaim_only_owned_host() -> Result<()> {
    let (_temporary, app) = fixture()?;
    let a = context(app.clone(), "js-timeout").await?;
    let b = context(app.clone(), "js-survivor").await?;
    exec(b.clone(), "store('survivor',73);", "js-survivor-store").await?;
    let before = Instant::now();
    let result = tools::dispatch(
        a.clone(),
        "run_js",
        json!({"code":"while(true){}","timeout_seconds":1}),
        "js-loop",
        None,
    )
    .await?;
    assert_eq!(result["ok"], false, "{result}");
    assert!(before.elapsed() < Duration::from_secs(6));
    assert!(
        app.runtime.js.available(),
        "post-timeout host status {}, result {result}",
        app.runtime.js.status()
    );
    assert_eq!(
        text(&exec(a.clone(), "text(6*7);", "js-after-timeout").await?),
        "42"
    );
    let cpu = tools::dispatch(
        a.clone(),
        "run_js",
        json!({"code":"while(true){}","timeout_seconds":1}),
        "js-warm-cpu",
        None,
    )
    .await?;
    assert_eq!(cpu["ok"], false, "{cpu}");
    assert!(app.runtime.js.available());
    assert_eq!(
        text(&exec(a.clone(), "text(42);", "js-after-warm-cpu").await?),
        "42"
    );
    let clone = a.clone();
    let pending = tokio::spawn(async move {
        exec(
            clone,
            "await new Promise(resolve=>setTimeout(resolve,60000)); store('late',true);",
            "js-cancel",
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    a.cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), pending).await???;
    assert_eq!(result["ok"], false, "{result}");
    app.store.finish(&a.rid, "cancelled", "fixture cancelled")?;
    let fresh = context(app.clone(), "js-timeout").await?;
    assert!(
        text(&exec(fresh.clone(), "text(load('late'));", "js-no-late").await?)
            .contains("undefined")
    );
    let result=tools::dispatch(fresh.clone(),"run_js",json!({"code":"const retained=[]; for(let i=0;i<16;i++)retained.push(Array(1000000).fill(1)); while(true){}","timeout_seconds":2}),"js-oom",None).await?;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(
        text(&exec(fresh, "text(21*2);", "js-after-oom").await?),
        "42"
    );
    assert_eq!(
        text(&exec(b, "text(load('survivor'));", "js-survived").await?),
        "73"
    );
    app.runtime.js.shutdown().await;
    Ok(())
}

#[test]
fn host_identity_rejects_unpinned_changed_writable_and_symlinked_executables() -> Result<()> {
    use sha2::{Digest, Sha256};
    let temporary = tempfile::tempdir()?;
    let root = temporary.path().canonicalize()?;
    let host = root.join("fixture-host");
    std::fs::write(&host, b"\x7fELFsynthetic fixture, never executed")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755))?;
    }
    let digest = format!("{:x}", Sha256::digest(std::fs::read(&host)?));
    assert!(!jsexec::Service::with_host_program(host.clone()).available());
    assert!(jsexec::Service::with_trusted_host(host.clone(), digest.clone()).available());
    assert!(!jsexec::Service::with_trusted_host(host.clone(), "0".repeat(64)).available());
    assert!(!jsexec::Service::with_trusted_host("fixture-host".into(), digest.clone()).available());
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let link = root.join("link");
        symlink(&host, &link)?;
        assert!(!jsexec::Service::with_trusted_host(link, digest.clone()).available());
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o777))?;
        assert!(!jsexec::Service::with_trusted_host(host.clone(), digest).available());
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::write(&host, b"#!/bin/sh\nexit 0\n")?;
    let script_digest = format!("{:x}", Sha256::digest(std::fs::read(&host)?));
    assert!(!jsexec::Service::with_trusted_host(host, script_digest).available());
    Ok(())
}
