#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use codex_workbench::{Workbench, policy::safe_path, types::Permission, worktrees};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("project");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    Ok((t, app))
}
#[tokio::test]
async fn foreign_origins_cannot_control_the_local_agent() -> Result<()> {
    let (_t, app) = fixture()?;
    *app.runtime.address.lock().await = "127.0.0.1:8123".into();
    let router = codex_workbench::api::router(app.clone(), std::path::PathBuf::from("missing"));
    let response = router
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/model-settings")
                .header("host", "127.0.0.1:8123")
                .header("origin", "https://foreign.example")
                .header("content-type", "text/plain")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(response.status(), axum::http::StatusCode::FORBIDDEN);
    assert!(!app.model.lock().await.configured());
    Ok(())
}
#[cfg(not(feature = "embedded"))]
#[tokio::test]
async fn ordinary_followups_retain_unknown_effects_from_the_latest_unfinished_run() -> Result<()> {
    let (_t, app) = fixture()?;
    *app.model.lock().await = codex_workbench::config::ModelSettings::default().updated(
        json!({"provider":"fixture","model":"fixture","base_url":"http://127.0.0.1:9/v1"}),
    )?;
    let request =
        serde_json::from_value(json!({"prompt":"original objective","thread_id":"recovery"}))?;
    let source = app.store.create_run(&request, None)?;
    app.store.call_start(
        &source,
        "uncertain",
        "apply_patch",
        &json!({"path":"a"}),
        None,
    )?;
    app.store.call_phase(&source, "uncertain", "executing")?;
    app.store.finish(&source, "interrupted", "interrupted")?;
    let followup = serde_json::from_value(json!({"prompt":"continue","thread_id":"recovery"}))?;
    let id = app.start_run(followup, None).await?;
    for _ in 0..100 {
        if app.store.run(&id)?["status"] == "failed" {
            break;
        }
        tokio::task::yield_now().await;
    }
    let run = app.store.run(&id)?;
    assert_eq!(run["parent_id"], source);
    assert!(
        run["runtime_snapshot"]["progress"]["unknown"]
            .as_array()
            .unwrap()
            .contains(&json!("apply_patch:uncertain"))
    );
    assert!(!app.default_workspace.join("a").exists());
    Ok(())
}
async fn api(app: Arc<Workbench>, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    let router = codex_workbench::api::router(app, std::path::PathBuf::from("nonexistent"));
    let response = router
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = response.status().as_u16();
    Ok((
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await?)?,
    ))
}

#[tokio::test]
async fn plugin_catalog_and_encoded_skill_configuration_match_the_ui() -> Result<()> {
    let (_t, app) = fixture()?;
    let (status, plugins) =
        api(app.clone(), "GET", "/api/integrations/plugins", Value::Null).await?;
    assert_eq!(status, 200);
    assert_eq!(plugins["catalog"].as_array().unwrap().len(), 2);
    assert_eq!(
        api(
            app.clone(),
            "POST",
            "/api/integrations/plugins",
            json!({"catalog_id":"code-review"})
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        api(
            app.clone(),
            "PATCH",
            "/api/integrations/skills/code-review%2Ereview?workspace_id=default",
            json!({"enabled":false})
        )
        .await?
        .0,
        200
    );
    let (_, skills) = api(
        app.clone(),
        "GET",
        "/api/integrations/skills?workspace_id=default",
        Value::Null,
    )
    .await?;
    assert_eq!(skills["skills"][0]["enabled"], false);
    app.store.put(
        "connector",
        "c",
        json!({"id":"c","token":"private","tools":[{"name":"read","policy":"approval"}]}),
    )?;
    assert_eq!(
        api(
            app.clone(),
            "PUT",
            "/api/integrations/connectors/c/tools",
            json!({"name":"read","policy":"read"})
        )
        .await?
        .0,
        200
    );
    let (_, connectors) = api(
        app.clone(),
        "GET",
        "/api/integrations/connectors",
        Value::Null,
    )
    .await?;
    assert!(!connectors.to_string().contains("private"));
    assert_eq!(connectors["connectors"][0]["tools"][0]["policy"], "read");
    Ok(())
}

#[tokio::test]
async fn project_archive_counts_and_directory_flags_match_the_ui() -> Result<()> {
    let (_t, app) = fixture()?;
    std::fs::create_dir(app.default_workspace.join("folder"))?;
    app.store.put(
        "thread",
        "t",
        json!({"id":"t","workspace_id":"default","archived":true}),
    )?;
    let (_, p) = api(app.clone(), "GET", "/api/runtime/projects", Value::Null).await?;
    assert_eq!(p["projects"][0]["archived_count"], 1);
    let (_, files) = api(
        app,
        "GET",
        "/api/runtime/projects/default/files",
        Value::Null,
    )
    .await?;
    assert_eq!(files["entries"][0]["directory"], true);
    Ok(())
}

#[tokio::test]
async fn profile_mutations_reject_credential_fields_and_busy_runs() -> Result<()> {
    let (_t, app) = fixture()?;
    assert_eq!(
        api(
            app.clone(),
            "PUT",
            "/api/runtime/profiles",
            json!({"main":{"api_key":"forbidden"}})
        )
        .await?
        .0,
        400
    );
    assert_eq!(
        api(
            app.clone(),
            "PUT",
            "/api/runtime/profiles",
            json!({"main":{"model":"own-model"}})
        )
        .await?
        .0,
        200
    );
    let request = serde_json::from_value(json!({"prompt":"x","thread_id":"busy"}))?;
    app.store.create_run(&request, None)?;
    assert_eq!(
        api(
            app,
            "PUT",
            "/api/runtime/profiles",
            json!({"main":{"model":"other"}})
        )
        .await?
        .0,
        409
    );
    Ok(())
}

#[tokio::test]
async fn worktree_preview_includes_new_files_and_refuses_stale_source_versions() -> Result<()> {
    let (_t, app) = fixture()?;
    let source = &app.default_workspace;
    worktrees::git(source, &["init"], None).await?;
    std::fs::write(source.join("base.txt"), "base")?;
    worktrees::git(source, &["add", "base.txt"], None).await?;
    worktrees::git(
        source,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-m",
            "base",
        ],
        None,
    )
    .await?;
    let base = String::from_utf8(worktrees::git(source, &["rev-parse", "HEAD"], None).await?)?
        .trim()
        .to_string();
    let root = app.data.join("worktrees/tree");
    std::fs::create_dir_all(root.parent().unwrap())?;
    worktrees::git(
        source,
        &[
            "worktree",
            "add",
            "--detach",
            root.to_str().unwrap(),
            "HEAD",
        ],
        None,
    )
    .await?;
    app.store.put(
        "worktree_binding",
        "default:t",
        json!({"id":"default:t","root":root,"source":source,"base":base,"status":"active"}),
    )?;
    std::fs::write(root.join("new.txt"), "new contents")?;
    assert!(safe_path(&root, &app.data, "new.txt", Permission::ReadOnly).is_ok());
    assert!(
        safe_path(
            &root,
            &app.data,
            app.data.join("workbench.sqlite").to_str().unwrap(),
            Permission::FullAccess
        )
        .is_err()
    );
    let preview = worktrees::handle(app.clone(), "GET", &["default:t"], json!({})).await?;
    assert!(preview["diff"].as_str().unwrap().contains("new contents"));
    assert_eq!(preview["source_unchanged"], true);
    worktrees::git(
        source,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "new source version",
        ],
        None,
    )
    .await?;
    assert!(
        worktrees::handle(
            app.clone(),
            "POST",
            &["default:t"],
            json!({"action":"apply","digest":preview["digest"]})
        )
        .await
        .is_err()
    );
    let preview = worktrees::handle(app.clone(), "GET", &["default:t"], json!({})).await?;
    assert_eq!(preview["source_unchanged"], false);
    assert!(
        worktrees::handle(
            app.clone(),
            "POST",
            &["default:t"],
            json!({"action":"apply","digest":preview["digest"]})
        )
        .await
        .is_err()
    );
    assert!(!source.join("new.txt").exists());
    Ok(())
}

#[tokio::test]
async fn worktree_apply_moves_reviewed_new_files_without_touching_the_real_index() -> Result<()> {
    let (_t, app) = fixture()?;
    let source = &app.default_workspace;
    worktrees::git(source, &["init"], None).await?;
    worktrees::git(
        source,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
        None,
    )
    .await?;
    let base = String::from_utf8(worktrees::git(source, &["rev-parse", "HEAD"], None).await?)?
        .trim()
        .to_string();
    let root = app.data.join("worktrees/tree");
    std::fs::create_dir_all(root.parent().unwrap())?;
    worktrees::git(
        source,
        &[
            "worktree",
            "add",
            "--detach",
            root.to_str().unwrap(),
            "HEAD",
        ],
        None,
    )
    .await?;
    app.store.put(
        "worktree_binding",
        "tree",
        json!({"id":"tree","root":root,"source":source,"base":base,"status":"active"}),
    )?;
    std::fs::write(root.join("new.txt"), "new")?;
    let preview = worktrees::handle(app.clone(), "GET", &["tree"], json!({})).await?;
    assert!(
        worktrees::git(&root, &["diff", "--cached"], None)
            .await?
            .is_empty()
    );
    worktrees::handle(
        app.clone(),
        "POST",
        &["tree"],
        json!({"action":"apply","digest":preview["digest"]}),
    )
    .await?;
    assert_eq!(std::fs::read_to_string(source.join("new.txt"))?, "new");
    assert!(
        worktrees::git(source, &["diff", "--cached"], None)
            .await?
            .is_empty()
    );
    Ok(())
}
