#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
use anyhow::Result;
use codex_workbench::{
    Workbench, deliveries,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
    workspace::Scope,
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

async fn fixture(permission: &str) -> Result<(tempfile::TempDir, Arc<RunContext>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    let app = Workbench::open(data, root)?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","thread_id":"fixture","permission_mode":permission,"execution_mode":"native","workspace":app.default_workspace,"workspace_source":app.default_workspace}),
    )?;
    app.store.put(
        "thread",
        "fixture",
        json!({"id":"fixture","workspace_id":"default"}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let capabilities = codex_workbench::integrations::snapshot(&app, "default").await?;
    let model = app.model.try_lock().unwrap().clone();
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
        capabilities,
    });
    Ok((temp, ctx))
}

fn query(path: &str, ctx: &RunContext) -> HashMap<String, String> {
    HashMap::from([
        ("path".into(), path.into()),
        ("run_id".into(), ctx.rid.clone()),
    ])
}
fn scope(ctx: &RunContext) -> Scope {
    Scope {
        project: "default".into(),
        thread: "fixture".into(),
        root: ctx.root.clone(),
    }
}
#[tokio::test]
async fn command_outputs_are_discovered_and_deleted_files_are_not_delivered() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    std::fs::write(ctx.root.join("seed.bin"), b"PK\0binary fixture")?;
    std::fs::write(ctx.root.join("before.rs"), "old line\n")?;
    std::fs::write(ctx.root.join("removed.txt"), "remove me\n")?;
    std::fs::write(ctx.root.join("unchanged.txt"), "user work\n")?;
    deliveries::begin(&ctx).await?;
    let output=tools::dispatch(ctx.clone(),"run_command",json!({"command":"cp seed.bin 'AI 行业趋势.pptx' && printf 'new line\\n' > before.rs && rm removed.txt && touch verify.tmp && rm verify.tmp","timeout":10}),"create-output",None).await?;
    assert_eq!(output["ok"], true, "{output}");
    let delivery = deliveries::finish(&ctx).await;
    assert_eq!(delivery["limited"], false, "{delivery}");
    let paths = delivery["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(paths, vec!["AI 行业趋势.pptx", "before.rs"]);
    let changes = delivery["changes"].as_array().unwrap();
    let modified = changes.iter().find(|c| c["path"] == "before.rs").unwrap();
    assert_eq!(modified["additions"], 1);
    assert_eq!(modified["deletions"], 1);
    assert!(modified["diff"].as_str().unwrap().contains("-old line"));
    assert!(
        changes
            .iter()
            .any(|c| c["path"] == "removed.txt" && c["kind"] == "deleted")
    );
    assert!(!changes.iter().any(|c| c["path"] == "verify.tmp"));
    assert!(
        ctx.app
            .store
            .entity("delivery_baseline", &ctx.rid)?
            .is_none()
    );
    ctx.app.store.finalize(
        &ctx.rid,
        "completed",
        "`AI 行业趋势.pptx`",
        json!({"delivery":delivery,"thread_id":"fixture"}),
    )?;
    let saved = ctx.app.store.entity("run_delivery", &ctx.rid)?.unwrap();
    assert_eq!(saved, delivery);
    let target = deliveries::target(
        &ctx.app,
        &scope(&ctx),
        &query("AI 行业趋势.pptx", &ctx),
        false,
    )?;
    assert_eq!(target["kind"], "artifact");
    let mut q = query("AI 行业趋势.pptx", &ctx);
    q.insert("version".into(), target["version"].as_str().unwrap().into());
    let downloaded = deliveries::target(&ctx.app, &scope(&ctx), &q, true)?;
    assert!(downloaded["data"].as_str().is_some());
    // A fresh host sees the same persisted delivery and resolves the same file.
    let reopened = Workbench::open(ctx.app.data.clone(), ctx.root.clone())?;
    assert_eq!(
        reopened.store.entity("run_delivery", &ctx.rid)?,
        Some(delivery)
    );
    assert_eq!(
        deliveries::target(
            &reopened,
            &scope(&ctx),
            &query("AI 行业趋势.pptx", &ctx),
            false
        )?["path"],
        "AI 行业趋势.pptx"
    );
    Ok(())
}
#[tokio::test]
async fn delivery_clicks_revalidate_scope_links_file_identity_and_download_version() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    std::fs::write(ctx.root.join("report.txt"), "first")?;
    deliveries::finish(&ctx).await;
    let q = query("report.txt", &ctx);
    let target = deliveries::target(&ctx.app, &scope(&ctx), &q, false)?;
    let absolute = ctx.root.join("report.txt");
    assert_eq!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query(absolute.to_str().unwrap(), &ctx),
            false
        )?["path"],
        "report.txt"
    );
    let outside = temp.path().join("outside.txt");
    std::fs::write(&outside, "private")?;
    for raw in [
        outside.to_str().unwrap(),
        "../outside.txt",
        ".env",
        ".git/config",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "https://example.com",
    ] {
        assert!(
            deliveries::target(&ctx.app, &scope(&ctx), &query(raw, &ctx), false).is_err(),
            "accepted {raw}"
        );
    }
    let mut foreign = scope(&ctx);
    let saved_delivery = ctx.app.store.entity("run_delivery", &ctx.rid)?.unwrap();
    ctx.app.store.put(
        "run_delivery",
        &ctx.rid,
        json!({"version":1,"files":[],"changes":[],"limited":true}),
    )?;
    assert!(
        deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err(),
        "an unavailable original directory identity must not authorize a click"
    );
    ctx.app
        .store
        .put("run_delivery", &ctx.rid, saved_delivery)?;
    foreign.thread = "other".into();
    assert!(deliveries::target(&ctx.app, &foreign, &q, false).is_err());
    let mut versioned = q.clone();
    versioned.insert("version".into(), target["version"].as_str().unwrap().into());
    std::fs::write(&absolute, "second")?;
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &versioned, true).is_err());
    std::fs::remove_file(&absolute)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, &absolute)?;
        assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
        std::fs::remove_file(&absolute)?;
    }
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
    std::fs::write(&absolute, "again")?;
    let original = ctx.root.with_extension("old");
    std::fs::rename(&ctx.root, &original)?;
    std::fs::create_dir(&ctx.root)?;
    std::fs::write(ctx.root.join("report.txt"), "wrong directory")?;
    assert!(deliveries::target(&ctx.app, &scope(&ctx), &q, false).is_err());
    Ok(())
}
#[tokio::test]
async fn secondary_roots_and_non_git_files_keep_their_scope_and_saved_diff() -> Result<()> {
    let (temp, ctx) = fixture("workspace-write").await?;
    let extra = temp.path().join("extra");
    std::fs::create_dir(&extra)?;
    let extra = extra.canonicalize()?;
    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":ctx.root},{"id":"extra","path":extra}]);
    project["primary_folder_id"] = json!("primary");
    ctx.app.store.put("project", "default", project)?;
    std::fs::write(extra.join("source.py"), "before\n")?;
    deliveries::begin(&ctx).await?;
    std::fs::write(extra.join("source.py"), "after\n")?;
    std::fs::write(extra.join("中文 空格.txt"), "new\n")?;
    std::fs::create_dir(ctx.root.join("node_modules"))?;
    std::fs::write(ctx.root.join("node_modules/ignored.txt"), "ignore")?;
    std::fs::write(ctx.root.join(".env"), "secret")?;
    let d = deliveries::finish(&ctx).await;
    assert_eq!(d["files"].as_array().unwrap().len(), 2, "{d}");
    assert!(
        d["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"].as_str().unwrap().starts_with("@root/extra/"))
    );
    assert_eq!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query("@root/extra/中文 空格.txt", &ctx),
            false
        )?["kind"],
        "text"
    );
    let mut project = ctx.app.store.entity("project", "default")?.unwrap();
    project["folders"] = json!([{"id":"primary","path":ctx.root}]);
    ctx.app.store.put("project", "default", project)?;
    assert!(
        deliveries::target(
            &ctx.app,
            &scope(&ctx),
            &query("@root/extra/中文 空格.txt", &ctx),
            false
        )
        .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn limited_scan_never_invents_old_files_as_new_deliverables() -> Result<()> {
    let (_temp, ctx) = fixture("workspace-write").await?;
    deliveries::begin(&ctx).await?;
    let mut baseline = ctx
        .app
        .store
        .entity("delivery_baseline", &ctx.rid)?
        .unwrap();
    baseline["limited"] = json!(true);
    ctx.app.store.put("delivery_baseline", &ctx.rid, baseline)?;
    std::fs::write(ctx.root.join("unobserved.txt"), "cannot prove this is new")?;
    let value = deliveries::finish(&ctx).await;
    assert_eq!(value["limited"], true);
    assert!(value["files"].as_array().unwrap().is_empty());
    Ok(())
}
