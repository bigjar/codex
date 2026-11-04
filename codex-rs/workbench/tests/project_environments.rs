#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use codex_workbench::{
    Workbench,
    policy::Progress,
    runtime::{Budget, RunContext},
    tools,
    types::RunRequest,
    workspace::{self, Scope, environments, project_roots},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tokio::sync::Mutex;

fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("primary");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    Ok((t, app))
}
async fn context(
    app: Arc<Workbench>,
    project: &str,
    root: std::path::PathBuf,
) -> Result<Arc<RunContext>> {
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","workspace_id":project,"thread_id":"fixture","workspace":root,"workspace_source":root,"permission_mode":"workspace-write","execution_mode":"native"}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let model = app.model.lock().await.clone();
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        app,
        rid,
        agent_id: None,
        request,
        root,
        cancel: tokio_util::sync::CancellationToken::new(),
        run_cancel: tokio_util::sync::CancellationToken::new(),
        started: std::time::Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        model,
        budget: Arc::new(std::sync::Mutex::new(Budget::default())),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({}),
    }))
}
#[tokio::test]
async fn project_roots_keep_primary_discovery_and_actual_secondary_tool_edits() -> Result<()> {
    let (t, app) = fixture()?;
    let extra = t.path().join("secondary");
    let outside = t.path().join("outside");
    std::fs::create_dir(&extra)?;
    std::fs::create_dir(&outside)?;
    std::fs::write(
        app.default_workspace.join("AGENTS.md"),
        "primary-instruction",
    )?;
    std::fs::write(app.default_workspace.join("main.txt"), "shared-marker main")?;
    std::fs::write(extra.join("AGENTS.md"), "SECONDARY_UNTRUSTED_INSTRUCTION")?;
    std::fs::write(extra.join("extra.txt"), "shared-marker extra")?;
    let mut project = app.store.entity("project", "default")?.unwrap();
    let body = json!({"reviewed":true,"folders":[{"path":app.default_workspace},{"path":extra}]});
    project_roots::configure(&app, &mut project, &body).await?;
    app.store.put("project", "default", project.clone())?;
    let folders = project_roots::folders(&app, &project)?;
    let alias = format!("@root/{}/extra.txt", folders[1].id);
    let scope = Scope::resolve(&app, "default", "")?;
    let listing = workspace::file_view(&app, &scope, ".")?;
    ensure!(
        listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["additional_root"] == true),
        "secondary root missing from explorer"
    );
    let ctx = context(app.clone(), "default", app.default_workspace.clone()).await?;
    let read = tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":alias}),
        "secondary-read",
        None,
    )
    .await?;
    assert_eq!(read["ok"], true);
    assert!(read["result"]["project_rules"].as_str().unwrap().is_empty());
    assert!(!read.to_string().contains("SECONDARY_UNTRUSTED_INSTRUCTION"));
    let search = tools::dispatch(
        ctx.clone(),
        "search_files",
        json!({"query":"shared-marker"}),
        "search-roots",
        None,
    )
    .await?;
    assert_eq!(search["result"]["matches"].as_array().unwrap().len(), 2);
    ctx.grants
        .lock()
        .await
        .extend(["apply_patch".into(), "edit_restore".into()]);
    let edit = tools::dispatch(
        ctx.clone(),
        "apply_patch",
        json!({"path":alias,"old_text":"shared-marker extra","new_text":"actual secondary edit"}),
        "secondary-write",
        None,
    )
    .await?;
    assert_eq!(edit["ok"], true, "{edit}");
    assert_eq!(
        std::fs::read_to_string(extra.join("extra.txt"))?,
        "actual secondary edit"
    );
    let restore = tools::dispatch(
        ctx.clone(),
        "edit_restore",
        json!({"edit_id":edit["result"]["edit_id"]}),
        "secondary-restore",
        None,
    )
    .await?;
    assert_eq!(restore["ok"], true);
    assert_eq!(
        std::fs::read_to_string(extra.join("extra.txt"))?,
        "shared-marker extra"
    );
    #[cfg(feature = "app-server")]
    {
        let command = format!(
            "/bin/sh -c {}",
            shell_words::quote(&format!(
                "printf sandbox-secondary > {}",
                shell_words::quote(folders[1].path.join("command.txt").to_str().unwrap())
            ))
        );
        ctx.grants
            .lock()
            .await
            .insert(format!("run_command:{}", json!({"command":command})));
        let result = tools::dispatch(
            ctx.clone(),
            "run_command",
            json!({"command":command}),
            "secondary-sandbox",
            None,
        )
        .await?;
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["result"]["commands"][0]["exit_code"], 0, "{result}");
        assert_eq!(
            std::fs::read_to_string(extra.join("command.txt"))?,
            "sandbox-secondary"
        );
    }
    std::fs::write(outside.join("secret.txt"), "outside")?;
    let denied = tools::dispatch(
        ctx.clone(),
        "read_file",
        json!({"path":outside.join("secret.txt")}),
        "outside",
        None,
    )
    .await?;
    assert_eq!(denied["ok"], false);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, extra.join("link"))?;
        assert!(
            scope
                .path(&app, &format!("@root/{}/link/secret.txt", folders[1].id))
                .is_err()
        );
    }
    assert!(
        project_roots::configure(
            &app,
            &mut project,
            &json!({"folders":[{"path":app.default_workspace}],"reviewed":true})
        )
        .await
        .is_err(),
        "active secondary grant cannot be revoked"
    );
    Ok(())
}
#[tokio::test]
async fn projectless_is_host_created_and_cannot_inherit_or_add_project_roots() -> Result<()> {
    let (_t, app) = fixture()?;
    std::fs::write(app.default_workspace.join("AGENTS.md"), "do-not-inherit")?;
    let scratch = workspace::projectless(&app)?;
    assert_eq!(workspace::projectless(&app)?["path"], scratch["path"]);
    let scope = Scope::resolve(&app, "projectless", "")?;
    assert!(
        scope
            .root
            .starts_with(app.data.join("worktrees/projectless"))
    );
    assert!(!scope.root.join("AGENTS.md").exists());
    assert!(
        project_roots::resolve(
            &app,
            "projectless",
            &scope.root,
            app.default_workspace.join("AGENTS.md").to_str().unwrap(),
            codex_workbench::types::Permission::WorkspaceWrite
        )
        .is_err()
    );
    let mut item = scratch.clone();
    assert!(
        project_roots::configure(
            &app,
            &mut item,
            &json!({"reviewed":true,"folders":[{"path":app.default_workspace}]})
        )
        .await
        .is_err()
    );
    let mut ordinary = app.store.entity("project", "default")?.unwrap();
    assert!(
        project_roots::configure(
            &app,
            &mut ordinary,
            &json!({"reviewed":true,"folders":[{"path":scope.root}]})
        )
        .await
        .is_err()
    );
    Ok(())
}
fn config() -> Value {
    json!({"version":1,"name":"项目环境","setup":{"script":"printf setup > setup.txt","darwin":{"script":"printf mac > setup.txt"}},"cleanup":{"script":"rm -f setup.txt"},"actions":[{"name":"检查","icon":"test","command":"printf environment-ok; printf changed > action.txt"}]})
}
#[tokio::test]
async fn environment_editor_is_versioned_repairs_parse_errors_and_trusts_exact_source() -> Result<()>
{
    let (_t, app) = fixture()?;
    let scope = Scope::resolve(&app, "default", "")?;
    let first = environments::handle(app.clone(), &scope, "GET", &[], &Value::Null).await?;
    assert_eq!(first["version"], "absent");
    let saved = environments::handle(
        app.clone(),
        &scope,
        "PUT",
        &[],
        &json!({"root":scope.root,"version":"absent","reviewed":true,"environment":config()}),
    )
    .await?;
    assert_eq!(saved["environment"]["name"], "项目环境");
    assert!(
        std::fs::read_to_string(scope.root.join(".codex/environments/environment.toml"))?
            .contains("[[actions]]")
    );
    assert!(
        scope
            .path(&app, ".codex/environments/environment.toml")
            .is_err()
    );
    assert!(
        environments::handle(
            app.clone(),
            &scope,
            "PUT",
            &[],
            &json!({"root":scope.root,"version":"absent","reviewed":true,"environment":config()})
        )
        .await
        .is_err()
    );
    let trusted=environments::handle(app.clone(),&scope,"POST",&["trust"],&json!({"root":scope.root,"version":saved["version"],"reviewed":true,"automatic_setup":true})).await?;
    assert_eq!(trusted["trusted_auto_initialize"], true);
    let file = scope.root.join(".codex/environments/environment.toml");
    std::fs::write(&file, "invalid=[[")?;
    let broken = environments::handle(app.clone(), &scope, "GET", &[], &Value::Null).await?;
    assert!(broken["parse_error"].is_string());
    assert_eq!(broken["trusted_auto_initialize"], false);
    let repaired=environments::handle(app.clone(),&scope,"PUT",&[],&json!({"root":scope.root,"version":broken["version"],"reviewed":true,"environment":config()})).await?;
    assert!(repaired["parse_error"].is_null());
    assert_eq!(repaired["trusted_auto_initialize"], false);
    let mut bad = config();
    bad["actions"] = json!([{"name":"same","command":"a"},{"name":"same","command":"b"}]);
    assert!(environments::handle(app.clone(),&scope,"PUT",&[],&json!({"root":scope.root,"version":repaired["version"],"reviewed":true,"environment":bad})).await.is_err());
    Ok(())
}
#[cfg(feature = "app-server")]
#[tokio::test]
async fn environment_actions_run_real_owned_commands_once_and_initialize_only_after_trust()
-> Result<()> {
    let (t, app) = fixture()?;
    let scope = Scope::resolve(&app, "default", "")?;
    let saved = environments::handle(
        app.clone(),
        &scope,
        "PUT",
        &[],
        &json!({"root":scope.root,"version":"absent","reviewed":true,"environment":config()}),
    )
    .await?;
    let body = json!({"root":scope.root,"version":saved["version"],"kind":"action","name":"检查","reviewed":true,"operation_id":"action-one"});
    let started = environments::handle(app.clone(), &scope, "POST", &["run"], &body).await?;
    let repeated = environments::handle(app.clone(), &scope, "POST", &["run"], &body).await?;
    assert_eq!(started["job_id"], repeated["job_id"]);
    let job = {
        app.runtime
            .jobs
            .lock()
            .await
            .get(started["job_id"].as_str().unwrap())
            .unwrap()
            .clone()
    };
    let notified = job.finished.notified();
    if job.result.lock().await.is_none() {
        tokio::time::timeout(std::time::Duration::from_secs(8), notified).await?;
    }
    let result = environments::handle(
        app.clone(),
        &scope,
        "GET",
        &["operations", "action-one"],
        &Value::Null,
    )
    .await?;
    assert_eq!(result["status"], "completed", "{result}");
    assert_eq!(
        std::fs::read_to_string(scope.root.join("action.txt"))?,
        "changed"
    );
    assert!(result.to_string().contains("environment-ok"));
    let checkout = scope.root.join("checkout");
    std::fs::create_dir(&checkout)?;
    environments::auto_initialize(app.clone(), "default", "new-worktree", &checkout).await?;
    assert!(!checkout.join("setup.txt").exists());
    environments::handle(app.clone(),&scope,"POST",&["trust"],&json!({"root":scope.root,"version":saved["version"],"reviewed":true,"automatic_setup":true})).await?;
    environments::auto_initialize(app.clone(), "default", "new-worktree", &checkout).await?;
    assert_eq!(
        std::fs::read_to_string(checkout.join("setup.txt"))?,
        if cfg!(target_os = "macos") {
            "mac"
        } else {
            "setup"
        }
    );
    std::fs::write(checkout.join("setup.txt"), "user change")?;
    environments::auto_initialize(app.clone(), "default", "new-worktree", &checkout).await?;
    assert_eq!(
        std::fs::read_to_string(checkout.join("setup.txt"))?,
        "user change",
        "same automatic request must not replay"
    );
    // A completed environment job remains available for output inspection.
    // Removing its old project must not prevent unrelated directory reviews.
    let next = t.path().join("next-project");
    let extra = t.path().join("next-extra");
    std::fs::create_dir(&next)?;
    std::fs::create_dir(&extra)?;
    let next = next.canonicalize()?;
    let mut project = json!({"id":"next-project","name":"Next","path":next});
    app.store.put("project", "next-project", project.clone())?;
    std::fs::remove_dir_all(&scope.root)?;
    project_roots::configure(
        &app,
        &mut project,
        &json!({"reviewed":true,"folders":[{"path":next},{"path":extra}]}),
    )
    .await?;
    assert_eq!(project_roots::folders(&app, &project)?.len(), 2);
    assert!(job.result.lock().await.is_some());
    Ok(())
}
