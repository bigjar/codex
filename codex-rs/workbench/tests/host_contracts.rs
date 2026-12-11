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
    #[cfg(feature = "app-server")]
    let app = Workbench::open_with_app_server(
        t.path().join("data"),
        root,
        env!("CARGO_BIN_EXE_codex-workbench").into(),
    )?;
    #[cfg(not(feature = "app-server"))]
    let app = Workbench::open(t.path().join("data"), root)?;
    Ok((t, app))
}
#[tokio::test]
async fn reviewed_run_root_changes_are_rejected_before_a_run_or_provider_request() -> Result<()> {
    let (temp, app) = fixture()?;
    *app.model.lock().await = codex_workbench::config::ModelSettings::default().updated(
        json!({"provider":"fixture","model":"fixture","base_url":"http://127.0.0.1:9/v1"}),
    )?;
    app.store.put(
        "thread",
        "reviewed-voice",
        json!({"id":"reviewed-voice","workspace_id":"default","isolation":"shared"}),
    )?;
    let reviewed = app.default_workspace.to_string_lossy().into_owned();
    let moved = temp.path().join("changed-project");
    std::fs::create_dir(&moved)?;
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["path"] = json!(moved);
    app.store.put("project", "default", project)?;
    let request = serde_json::from_value(
        json!({"prompt":"reviewed voice","thread_id":"reviewed-voice","workspace_id":"default","permission_mode":"read-only","expected_workspace":reviewed}),
    )?;
    let error = app.start_run(request, None).await.unwrap_err();
    assert!(error.to_string().contains("审核时不一致"), "{error}");
    assert!(app.store.runs(None)?.is_empty());
    let historical = serde_json::from_value(
        json!({"prompt":"old reviewed input","thread_id":"reviewed-voice","workspace_id":"default","expected_workspace":reviewed}),
    )?;
    let rid = app.store.create_run(&historical, None)?;
    app.store.finish(&rid, "completed", "saved evidence")?;
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .uri("/api/threads/reviewed-voice")
                .header("host", "127.0.0.1:8123")
                .body(Body::empty())?,
        )
        .await?;
    assert!(response.status().is_success());
    let detail: Value = serde_json::from_slice(&to_bytes(response.into_body(), 200000).await?)?;
    assert!(detail["run_options"].get("expected_workspace").is_none());
    assert_eq!(
        app.store.run(&rid)?["request"]["expected_workspace"],
        reviewed
    );
    Ok(())
}
#[tokio::test]
async fn persistent_computer_access_is_scoped_to_the_host_and_revocable() -> Result<()> {
    let (_temp, app) = fixture()?;
    for (id, project, role) in [
        ("a", "default", Value::Null),
        ("b", "default", Value::Null),
        ("child", "default", json!("research")),
    ] {
        app.store.put(
            "thread",
            id,
            json!({"id":id,"workspace_id":project,"role":role,"archived":false}),
        )?;
    }
    let router = codex_workbench::api::router(app.clone(), "missing".into());
    let post = |thread: &str, body: Value| {
        Request::builder()
            .method("POST")
            .uri(format!("/api/computer/{thread}/allow"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
    };
    for (thread, project, scope) in [
        ("a", "other", "always"),
        ("child", "default", "always"),
        ("a", "default", "all"),
    ] {
        assert!(!router.clone().oneshot(post(thread,json!({"workspace_id":project,"app_id":"fixture.app","scope":scope,"enabled":true}))?).await?.status().is_success());
    }
    assert!(app.store.entities("computer_app_grant")?.is_empty());
    assert!(router.clone().oneshot(post("a",json!({"workspace_id":"default","app_id":"fixture.app","scope":"always","enabled":true}))?).await?.status().is_success());
    assert!(app.computer.has_access("b", "fixture.app").await);
    let restarted = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    assert!(restarted.computer.has_access("b", "fixture.app").await);
    assert!(router.oneshot(post("b",json!({"workspace_id":"default","app_id":"fixture.app","scope":"always","enabled":false}))?).await?.status().is_success());
    assert!(!app.computer.has_access("a", "fixture.app").await);
    assert!(app.store.entities("computer_app_grant")?.is_empty());
    Ok(())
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
#[tokio::test]
async fn desktop_api_requires_its_private_header_and_keeps_origin_checks() -> Result<()> {
    let (_t, app) = fixture()?;
    *app.runtime.address.lock().await = "127.0.0.1:8123".into();
    let token = "desktop-test-private-token-not-a-real-credential";
    app.desktop_token.set(token.into()).unwrap();
    let router = codex_workbench::api::router(app, std::path::PathBuf::from("missing"));
    for (provided, origin, status) in [
        ("", None, 403),
        ("wrong", None, 403),
        (token, None, 200),
        (token, Some("https://foreign.example"), 403),
    ] {
        let mut request = Request::builder()
            .uri("/api/health")
            .header("host", "127.0.0.1:8123")
            .header("x-workbench-desktop-token", provided);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response = router.clone().oneshot(request.body(Body::empty())?).await?;
        assert_eq!(response.status().as_u16(), status);
        assert!(
            !String::from_utf8_lossy(&to_bytes(response.into_body(), 1_000_000).await?)
                .contains(token)
        );
    }
    Ok(())
}

#[tokio::test]
async fn browser_panel_binds_project_and_rejects_input_during_a_model_run() -> Result<()> {
    let (_t, app) = fixture()?;
    *app.runtime.address.lock().await = "127.0.0.1:8123".into();
    app.store.put(
        "thread",
        "browser-api",
        json!({"id":"browser-api","workspace_id":"default"}),
    )?;
    app.store.put(
        "thread",
        "browser-child",
        json!({"id":"browser-child","workspace_id":"default","role":"research"}),
    )?;
    let router = codex_workbench::api::router(app.clone(), std::path::PathBuf::from("missing"));
    for (path, status) in [
        ("/api/browser/browser-api?workspace_id=default", 200),
        ("/api/browser/browser-api?workspace_id=wrong", 400),
        ("/api/browser/browser-child?workspace_id=default", 400),
        ("/api/browser/missing?workspace_id=default", 404),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("host", "127.0.0.1:8123")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status().as_u16(), status);
        if status == 200 {
            let payload: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await?)?;
            assert_eq!(payload["result"]["open"], false);
        }
    }
    let request = serde_json::from_value(json!({"prompt":"fixture","thread_id":"browser-api"}))?;
    let rid = app.store.create_run(&request, None)?;
    let input = json!({"workspace_id":"default","input_id":"human-input","action":"navigate","url":"https://example.com"});
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/browser/browser-api/input")
                .header("host", "127.0.0.1:8123")
                .header("content-type", "application/json")
                .body(Body::from(input.to_string()))?,
        )
        .await?;
    assert_eq!(response.status().as_u16(), 409);
    assert!(app.store.entities("browser_input")?.is_empty());
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/browser/browser-api/input")
                .header("host", "127.0.0.1:8123")
                .header("origin", "https://foreign.example")
                .body(Body::from(input.to_string()))?,
        )
        .await?;
    assert_eq!(response.status().as_u16(), 403);
    app.store.finalize(
        &rid,
        "completed",
        "fixture",
        json!({"thread_id":"browser-api"}),
    )?;
    let unknown_id = codex_workbench::types::sha(b"browser-api:human-input");
    app.store
        .put("browser_input", &unknown_id, json!({"status":"unknown"}))?;
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/browser/browser-api/input")
                .header("host", "127.0.0.1:8123")
                .body(Body::from(input.to_string()))?,
        )
        .await?;
    assert_eq!(response.status().as_u16(), 400);
    Ok(())
}
#[cfg(not(feature = "app-server"))]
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

#[cfg(feature = "app-server")]
#[tokio::test]
async fn official_plugin_reconcile_configure_and_uninstall_preserve_legacy_identity_and_overrides()
-> Result<()> {
    let (_temp, app) = fixture()?;
    let mut legacy = codex_workbench::plugins::prepare_manifest(
        json!({"id":"legacy-fixture","name":"Legacy fixture","description":"retained","version":"1.0.0","skills":[{"name":"review","content":"original legacy body"}]}),
        &app.data,
    )?;
    legacy["global_enabled"] = json!(false);
    legacy["overrides"] = json!({"default":false});
    app.store.put("plugin", "legacy-fixture", legacy.clone())?;
    let (status, result) = api(
        app.clone(),
        "POST",
        "/api/integrations/reconcile",
        json!({}),
    )
    .await?;
    assert_eq!(status, 200, "{result}");
    let mut migrated = app.store.entity("plugin", "legacy-fixture")?.unwrap();
    let native = migrated.as_object_mut().unwrap().remove("native").unwrap();
    assert_eq!(legacy, migrated);
    let config: toml::Value = toml::from_str(&std::fs::read_to_string(
        app.data.join("native-integrations/plugins/config.toml"),
    )?)?;
    assert_eq!(
        config["plugins"][native["plugin_id"].as_str().unwrap()]["enabled"].as_bool(),
        Some(false)
    );
    let operations = app.store.entities("integration_operation")?.len();
    let (status, repeated) = api(
        app.clone(),
        "POST",
        "/api/integrations/reconcile",
        json!({}),
    )
    .await?;
    assert_eq!(status, 200);
    assert!(repeated["migrated"].as_array().unwrap().is_empty());
    assert_eq!(
        operations,
        app.store.entities("integration_operation")?.len()
    );
    let (status, result) = api(
        app.clone(),
        "DELETE",
        "/api/integrations/plugins/legacy-fixture",
        json!({}),
    )
    .await?;
    assert_eq!(status, 200, "{result}");
    assert!(app.store.entity("plugin", "legacy-fixture")?.is_none());
    assert!(
        app.store
            .entities("integration_operation")?
            .iter()
            .any(|operation| operation["action"] == "uninstall"
                && operation["status"] == "completed")
    );
    Ok(())
}

#[cfg(all(unix, feature = "app-server"))]
#[tokio::test]
async fn native_plugin_projection_rejects_redirected_sources_and_retains_unknown_receipt()
-> Result<()> {
    let (temp, app) = fixture()?;
    let home = app.data.join("native-integrations/plugins");
    std::fs::create_dir_all(&home)?;
    let foreign = temp.path().join("foreign");
    std::fs::create_dir(&foreign)?;
    std::os::unix::fs::symlink(&foreign, home.join("sources"))?;
    for _ in 0..2 {
        let (status, _) = api(
            app.clone(),
            "POST",
            "/api/integrations/plugins",
            json!({"catalog_id":"code-review"}),
        )
        .await?;
        assert_eq!(status, 400);
        assert_eq!(std::fs::read_dir(&foreign)?.count(), 0);
    }
    assert!(app.store.entity("plugin", "code-review")?.is_none());
    assert_eq!(app.store.entities("integration_operation")?.len(), 1);
    assert_eq!(
        app.store
            .entity("integration_lock", "plugin:code-review")?
            .unwrap()["status"],
        "unknown"
    );
    Ok(())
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
    assert_eq!(
        api(
            app.clone(),
            "PUT",
            "/api/runtime/profiles",
            json!({"research":{"model":"legacy-child"}})
        )
        .await?
        .0,
        400
    );
    let options = api(app.clone(), "GET", "/api/runtime/options", Value::Null)
        .await?
        .1;
    assert!(options["models"]["roles"].get("research").is_none());
    assert!(options["models"]["roles"].get("main").is_some());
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

#[tokio::test]
async fn only_internal_gateway_allows_bounded_image_history_payloads() -> Result<()> {
    let (_temp, app) = fixture()?;
    let router = codex_workbench::api::router(app, std::path::PathBuf::from("missing"));
    for (path, size, expected) in [
        ("/gateway/missing/responses", 9_000_000, 400),
        ("/gateway/missing/responses", 32_000_100, 413),
        ("/api/model-settings", 9_000_000, 400),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        "{{\"payload\":\"{}\"}}",
                        "x".repeat(size)
                    )))?,
            )
            .await?;
        assert_eq!(response.status().as_u16(), expected, "{path}");
        if path.starts_with("/api/") {
            let body = to_bytes(response.into_body(), 10000).await?;
            assert!(String::from_utf8_lossy(&body).contains("length limit"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn settings_deep_links_reload_the_application_without_shadowing_api() -> Result<()> {
    let (temp, app) = fixture()?;
    let web = temp.path().join("web");
    std::fs::create_dir(&web)?;
    std::fs::write(
        web.join("index.html"),
        "<!doctype html><title>NEXUS settings fixture</title>",
    )?;
    let router = codex_workbench::api::router(app, web);
    for path in [
        "/settings",
        "/settings/general-settings",
        "/settings/personalization",
    ] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty())?)
            .await?;
        assert_eq!(response.status(), 200, "{path}");
        let body = to_bytes(response.into_body(), 1024).await?;
        assert!(std::str::from_utf8(&body)?.contains("NEXUS settings fixture"));
    }
    let response = router
        .oneshot(
            Request::builder()
                .uri("/api/missing-settings-fixture")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 404);
    assert!(
        !std::str::from_utf8(&to_bytes(response.into_body(), 1024).await?)?
            .contains("NEXUS settings fixture")
    );
    Ok(())
}

#[tokio::test]
async fn multi_provider_discover_test_and_save_contracts() -> Result<()> {
    use axum::{Json, Router, http::HeaderMap, routing};
    use std::sync::Mutex;

    let seen_auth = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let auth_models = seen_auth.clone();
    let auth_chat = seen_auth.clone();
    let mock = Router::new()
        .route(
            "/v1/models",
            routing::get(move |headers: HeaderMap| {
                let auth_models = auth_models.clone();
                async move {
                    auth_models.lock().unwrap().push(
                        headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from),
                    );
                    Json(json!({
                        "data": [
                            {"id": "alpha-2", "owned_by": "mock"},
                            {"id": "alpha-1", "owned_by": "mock"}
                        ]
                    }))
                }
            }),
        )
        .route(
            "/v1/chat/completions",
            routing::post(move |headers: HeaderMap| {
                let auth_chat = auth_chat.clone();
                async move {
                    auth_chat.lock().unwrap().push(
                        headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from),
                    );
                    Json(json!({
                        "id": "chatcmpl-test",
                        "choices": [{"message": {"role": "assistant", "content": "ok"}}]
                    }))
                }
            }),
        )
        .route(
            "/v1/responses",
            routing::post(|| async {
                Json(json!({"id": "resp-test", "output": []}))
            }),
        )
        .route(
            "/other/models",
            routing::get(move |headers: HeaderMap| async move {
                Json(json!({
                    "models": [{
                        "name": if headers.contains_key("authorization") { "leaked-key" } else { "qwen3:8b" }
                    }]
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, mock).await;
    });
    let base_v1 = format!("http://{addr}/v1");
    let other_base = format!("http://{addr}/other");

    let (_temp, app) = fixture()?;
    let router = codex_workbench::api::router(app.clone(), "missing".into());
    let send = |method: &str, uri: &str, body: Value| {
        router.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
    };

    // Invalid URL rejected before network I/O.
    let bad = send(
        "POST",
        "/api/model-settings/discover",
        json!({"base_url": "ftp://invalid.example/v1"}),
    )
    .await?;
    assert_eq!(bad.status(), 400);

    // Pre-save discover with explicit API key.
    let disc = send(
        "POST",
        "/api/model-settings/discover",
        json!({"base_url": base_v1, "api_key": "secret-discover-key"}),
    )
    .await?;
    assert_eq!(disc.status(), 200);
    let disc_body: Value = serde_json::from_slice(&to_bytes(disc.into_body(), 100_000).await?)?;
    assert_eq!(disc_body["models"][0]["id"], "alpha-1");
    assert_eq!(disc_body["models"][1]["id"], "alpha-2");
    assert!(!disc_body.to_string().contains("secret-discover-key"));

    // Pre-save test connection for chat and responses.
    for protocol in ["chat", "responses"] {
        let tested = send(
            "POST",
            "/api/model-settings/test",
            json!({
                "base_url": base_v1,
                "api_key": "secret-test-key",
                "model": "alpha-1",
                "protocol": protocol
            }),
        )
        .await?;
        assert_eq!(tested.status(), 200, "{protocol}");
        let body: Value = serde_json::from_slice(&to_bytes(tested.into_body(), 100_000).await?)?;
        assert_eq!(body["ok"], true, "{body}");
        assert!(!body.to_string().contains("secret-test-key"));
    }

    // Save two providers via multi_provider payload.
    let saved = send(
        "PUT",
        "/api/model-settings",
        json!({
            "multi_provider": true,
            "default_provider_id": "p-alpha",
            "model": "alpha-1",
            "agent_model_selection": true,
            "providers": [
                {
                    "id": "p-alpha",
                    "name": "Alpha",
                    "base_url": base_v1,
                    "api_key": "stored-alpha-secret",
                    "protocol": "chat",
                    "models": [{"model": "alpha-1"}, {"model": "alpha-2"}]
                },
                {
                    "id": "p-beta",
                    "name": "Beta",
                    "base_url": other_base,
                    "api_key": "stored-beta-secret",
                    "protocol": "responses",
                    "models": [{"model": "qwen3:8b"}]
                }
            ]
        }),
    )
    .await?;
    assert_eq!(saved.status(), 200);
    let saved_body: Value = serde_json::from_slice(&to_bytes(saved.into_body(), 100_000).await?)?;
    let serialized = saved_body.to_string();
    assert!(!serialized.contains("stored-alpha-secret"));
    assert!(!serialized.contains("stored-beta-secret"));
    assert_eq!(saved_body["providers"].as_array().unwrap().len(), 2);
    assert_eq!(saved_body["default_provider_id"], "p-alpha");

    // Stored key is reused on exact (provider_id, base_url) match...
    seen_auth.lock().unwrap().clear();
    let reuse = send(
        "POST",
        "/api/model-settings/discover",
        json!({"provider_id": "p-alpha", "base_url": base_v1}),
    )
    .await?;
    assert_eq!(reuse.status(), 200);
    assert_eq!(
        seen_auth
            .lock()
            .unwrap()
            .last()
            .cloned()
            .flatten()
            .as_deref(),
        Some("Bearer stored-alpha-secret")
    );

    // ...and NEVER reused when base_url points to a different endpoint.
    let diff = send(
        "POST",
        "/api/model-settings/discover",
        json!({"provider_id": "p-alpha", "base_url": other_base}),
    )
    .await?;
    assert_eq!(diff.status(), 200);
    let diff_body: Value = serde_json::from_slice(&to_bytes(diff.into_body(), 100_000).await?)?;
    assert_eq!(diff_body["models"][0]["id"], "qwen3:8b");

    server.abort();
    Ok(())
}
