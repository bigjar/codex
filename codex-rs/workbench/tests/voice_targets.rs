#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use codex_workbench::{
    Workbench,
    media::{voice_lease, voice_targets},
    types::RunRequest,
    workspace::{self, Scope, project_roots},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tower::ServiceExt;
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("primary");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    Ok((temp, app))
}
fn query(kind: &str, project: &str, thread: &str, offset: usize) -> HashMap<String, String> {
    [
        ("kind", kind.to_owned()),
        ("project_id", project.to_owned()),
        ("thread_id", thread.to_owned()),
        ("offset", offset.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}
fn project(app: &Workbench, temp: &std::path::Path, id: &str) -> Result<std::path::PathBuf> {
    let root = temp.join(id);
    std::fs::create_dir(&root)?;
    let root = root.canonicalize()?;
    app.store.put("project",id,json!({"id":id,"name":id,"path":root,"closed":false,"folders":[{"id":"primary","path":root}],"primary_folder_id":"primary"}))?;
    Ok(root)
}
async fn post(app: Arc<Workbench>, route: &str, body: Value) -> Result<(StatusCode, Value)> {
    let response = codex_workbench::api::router(app, "missing".into())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(route)
                .header("host", "127.0.0.1:8123")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = response.status();
    Ok((
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await?)?,
    ))
}
#[tokio::test]
async fn discovery_resolves_every_project_grant_and_chat_including_projectless_without_mutating()
-> Result<()> {
    let (temp, app) = fixture()?;
    project(&app, temp.path(), "other")?;
    let closed = project(&app, temp.path(), "closed")?;
    app.store.put(
        "project",
        "closed",
        json!({"id":"closed","path":closed,"closed":true}),
    )?;
    let missing = project(&app, temp.path(), "missing")?;
    std::fs::remove_dir(missing)?;
    let invalid = project(&app, temp.path(), "invalid-grants")?;
    app.store.put("project","invalid-grants",json!({"id":"invalid-grants","path":invalid,"folders":[{"id":"primary","path":invalid},{"id":"gone","path":temp.path().join("not-authorized")}]}))?;
    workspace::projectless(&app)?;
    for (id, p, role, archived) in [
        ("normal", "default", Value::Null, false),
        ("foreign", "other", Value::Null, false),
        ("private", "projectless", Value::Null, false),
        ("archived", "other", Value::Null, true),
        ("child", "other", json!("research"), false),
    ] {
        app.store.put("thread",id,json!({"id":id,"workspace_id":p,"title":id,"role":role,"archived":archived,"isolation":"shared"}))?;
    }
    let catalog = voice_targets::read(&app, &query("projects", "", "", 0)).await?;
    let ids = catalog["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["default", "other", "projectless"]);
    assert!(
        catalog["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p.get("root").is_none())
    );
    let foreign = voice_targets::read(&app, &query("tasks", "other", "", 0)).await?;
    assert_eq!(foreign["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(foreign["tasks"][0]["id"], "foreign");
    let target = voice_targets::read(&app, &query("target", "other", "foreign", 0)).await?;
    assert_eq!(target["id"], "other");
    assert_eq!(target["thread_id"], "foreign");
    assert_eq!(target["project_fingerprint"].as_str().unwrap().len(), 64);
    for (p, t) in [
        ("default", "foreign"),
        ("other", "archived"),
        ("other", "child"),
        ("closed", ""),
        ("missing", ""),
        ("invalid-grants", ""),
        ("not-registered", ""),
    ] {
        assert!(
            voice_targets::read(&app, &query("target", p, t, 0))
                .await
                .is_err(),
            "{p}/{t}"
        )
    }
    let private = voice_targets::read(&app, &query("target", "projectless", "private", 0)).await?;
    assert!(private["projectless"].as_bool().unwrap());
    assert!(app.store.runs(None)?.is_empty());
    Ok(())
}
#[tokio::test]
async fn project_and_task_discovery_paginate_past_first_fifty_authorized_targets() -> Result<()> {
    let (temp, app) = fixture()?;
    for n in 0..63 {
        let id = format!("p{n:03}");
        project(&app, temp.path(), &id)?;
        let tid = format!("task{n:03}");
        app.store.put("thread",&tid,json!({"id":tid,"workspace_id":"default","title":tid,"updated_at":"2026-01-01","isolation":"shared"}))?;
    }
    let first = voice_targets::read(&app, &query("projects", "", "", 0)).await?;
    let last = voice_targets::read(&app, &query("projects", "", "", 50)).await?;
    assert_eq!(first["projects"].as_array().unwrap().len(), 50);
    assert_eq!(first["next_offset"], 50);
    assert_eq!(last["projects"].as_array().unwrap().len(), 14);
    assert!(last["next_offset"].is_null());
    let tasks = voice_targets::read(&app, &query("tasks", "default", "", 50)).await?;
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 13);
    assert_eq!(tasks["tasks"][0]["id"], "task050");
    assert!(
        voice_targets::read(&app, &query("projects", "", "", 1_000_001))
            .await
            .is_err()
    );
    Ok(())
}
#[tokio::test]
async fn reviewed_project_fence_detects_secondary_grants_and_same_path_directory_replacement_before_run()
-> Result<()> {
    let (temp, app) = fixture()?;
    *app.model.lock().await = codex_workbench::config::ModelSettings::default().updated(
        json!({"provider":"fixture","model":"fixture","base_url":"http://127.0.0.1:9/v1"}),
    )?;
    app.store.put(
        "thread",
        "reviewed",
        json!({"id":"reviewed","workspace_id":"default","isolation":"shared"}),
    )?;
    let first = project_roots::fingerprint(&app, "default", &app.default_workspace)?;
    std::fs::write(
        app.default_workspace.join("ordinary-edit.txt"),
        "ordinary source change",
    )?;
    assert_eq!(
        first,
        project_roots::fingerprint(&app, "default", &app.default_workspace)?,
        "ordinary writes must not revoke identity"
    );
    let extra = temp.path().join("extra");
    std::fs::create_dir(&extra)?;
    let extra = extra.canonicalize()?;
    let mut p = app.store.entity("project", "default")?.unwrap();
    p["folders"] =
        json!([{"id":"primary","path":app.default_workspace},{"id":"secondary","path":extra}]);
    p["primary_folder_id"] = json!("primary");
    app.store.put("project", "default", p)?;
    let request = |fingerprint: &str| {
        serde_json::from_value::<RunRequest>(
            json!({"prompt":"reviewed work","thread_id":"reviewed","workspace_id":"default","permission_mode":"read-only","expected_workspace":app.default_workspace,"expected_project_fingerprint":fingerprint}),
        )
    };
    assert!(
        app.start_run(request(&first)?, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("授权或身份与审核时不一致")
    );
    assert!(app.store.runs(None)?.is_empty());
    let reviewed = project_roots::fingerprint(&app, "default", &app.default_workspace)?;
    std::fs::rename(&extra, temp.path().join("old-extra"))?;
    std::fs::create_dir(&extra)?;
    assert_ne!(
        reviewed,
        project_roots::fingerprint(&app, "default", &app.default_workspace)?
    );
    assert!(
        app.start_run(request(&reviewed)?, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("授权或身份与审核时不一致")
    );
    assert!(
        app.store.runs(None)?.is_empty(),
        "review failure occurs before run creation/provider dispatch"
    );
    let legacy: RunRequest =
        serde_json::from_value(json!({"prompt":"old request","thread_id":"legacy"}))?;
    assert!(
        serde_json::to_value(legacy)?
            .get("expected_project_fingerprint")
            .is_none()
    );
    let historical = request(&reviewed)?;
    let rid = app.store.create_run(&historical, None)?;
    app.store.finish(&rid, "completed", "historical proof")?;
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .uri("/api/threads/reviewed")
                .header("host", "127.0.0.1:8123")
                .body(Body::empty())?,
        )
        .await?;
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await?)?;
    assert!(
        body["run_options"]
            .get("expected_project_fingerprint")
            .is_none()
    );
    assert_eq!(
        app.store.run(&rid)?["request"]["expected_project_fingerprint"],
        reviewed
    );
    Ok(())
}
#[tokio::test]
async fn thread_creation_and_queued_followup_bind_their_own_review_and_pause_after_authority_changes()
-> Result<()> {
    let (temp, app) = fixture()?;
    *app.model.lock().await = codex_workbench::config::ModelSettings::default().updated(
        json!({"provider":"fixture","model":"fixture","base_url":"http://127.0.0.1:9/v1"}),
    )?;
    let fingerprint = project_roots::fingerprint(&app, "default", &app.default_workspace)?;
    let(created,_)=post(app.clone(),"/api/threads",json!({"id":"queued-voice","workspace_id":"default","expected_workspace":app.default_workspace,"expected_project_fingerprint":fingerprint})).await?;
    assert_eq!(created, StatusCode::OK);
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"original","thread_id":"queued-voice","workspace_id":"default","workspace":app.default_workspace,"workspace_source":app.default_workspace,"expected_workspace":app.default_workspace,"expected_project_fingerprint":fingerprint}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let(accepted,plain)=post(app.clone(),"/api/threads/queued-voice/inputs",json!({"input_id":"ordinary-input","run_id":rid,"text":"ordinary queue","mode":"queue","attachments":[]})).await?;
    assert_eq!(accepted, StatusCode::OK);
    assert!(
        plain["request"]
            .get("expected_project_fingerprint")
            .is_none()
    );
    assert!(plain["request"].get("expected_workspace").is_none());
    let mut deleted = plain;
    deleted["status"] = json!("deleted");
    app.store.put("user_input", "ordinary-input", deleted)?;
    let body = json!({"input_id":"reviewed-input","run_id":rid,"text":"cross-project reviewed queue","mode":"queue","attachments":[],"expected_workspace":app.default_workspace,"expected_project_fingerprint":fingerprint});
    let (accepted, queued) = post(app.clone(), "/api/threads/queued-voice/inputs", body).await?;
    assert_eq!(accepted, StatusCode::OK);
    assert_eq!(
        queued["request"]["expected_project_fingerprint"],
        fingerprint
    );
    app.store.finish(&rid, "completed", "finished base")?;
    let extra = temp.path().join("new-grant");
    std::fs::create_dir(&extra)?;
    let mut p = app.store.entity("project", "default")?.unwrap();
    p["folders"] = json!([{"id":"primary","path":app.default_workspace},{"id":"new-grant","path":extra.canonicalize()?}]);
    app.store.put("project", "default", p)?;
    let(rejected,_)=post(app.clone(),"/api/threads",json!({"id":"must-not-create","workspace_id":"default","expected_workspace":app.default_workspace,"expected_project_fingerprint":fingerprint})).await?;
    assert_eq!(rejected, StatusCode::BAD_REQUEST);
    assert!(app.store.entity("thread", "must-not-create")?.is_none());
    codex_workbench::messaging::dispatch(&app).await?;
    let waiting = app.store.entity("user_input", "reviewed-input")?.unwrap();
    assert_eq!(waiting["status"], "pending");
    assert!(waiting["run_id"].is_null());
    assert!(
        waiting["error"]
            .as_str()
            .unwrap()
            .contains("授权或身份与审核时不一致")
    );
    assert_eq!(
        app.store.entity("queue_control", "queued-voice")?.unwrap()["paused"],
        true
    );
    assert_eq!(app.store.runs(None)?.len(), 1);
    Ok(())
}
#[tokio::test]
async fn cross_project_lease_transfer_is_fenced_and_does_not_block_heartbeats_while_configuration_waits()
-> Result<()> {
    let (temp, app) = fixture()?;
    let other = project(&app, temp.path(), "other")?;
    for (id, p) in [("original", "default"), ("target", "other")] {
        app.store.put(
            "thread",
            id,
            json!({"id":id,"workspace_id":p,"isolation":"shared"}),
        )?;
    }
    let first=voice_lease::handle(&app,"POST",&json!({"action":"acquire","instance_id":"window-a","project_id":"default","thread_id":"original","root":app.default_workspace})).await?;
    let mut heartbeat = first["lease"].clone();
    heartbeat["action"] = json!("heartbeat");
    let configuration = app.configuration_gate.acquire().await?;
    let waiting = app.clone();
    let body = json!({"action":"acquire","instance_id":"window-b","project_id":"other","thread_id":"target","root":other});
    let blocked = tokio::spawn(async move { voice_lease::handle(&waiting, "POST", &body).await });
    tokio::task::yield_now().await;
    tokio::time::timeout(
        Duration::from_secs(1),
        voice_lease::handle(&app, "POST", &heartbeat),
    )
    .await??;
    blocked.abort();
    let _ = blocked.await;
    drop(configuration);
    let target = Scope::resolve(&app, "other", "target")?;
    let fingerprint = project_roots::fingerprint(&app, "other", &target.root)?;
    let mut transfer = first["lease"].clone();
    transfer["action"] = json!("transfer");
    transfer["project_id"] = json!("other");
    transfer["thread_id"] = json!("target");
    transfer["root"] = json!(target.root);
    transfer["reviewed"] = json!(true);
    transfer["expected_project_fingerprint"] = json!("0".repeat(64));
    assert!(voice_lease::handle(&app, "POST", &transfer).await.is_err());
    assert_eq!(
        voice_lease::handle(&app, "GET", &json!({})).await?["lease"]["project_id"],
        "default"
    );
    transfer["expected_project_fingerprint"] = json!(fingerprint);
    let moved = voice_lease::handle(&app, "POST", &transfer).await?;
    assert_eq!(moved["lease"]["project_id"], "other");
    assert_eq!(moved["lease"]["generation"], first["lease"]["generation"]);
    assert_eq!(moved["lease"]["project_fingerprint"], fingerprint);
    let mut recovery = moved["lease"].clone();
    recovery["lease_token"] = first["lease"]["lease_token"].clone();
    recovery["action"] = json!("recovery");
    recovery["recovery"] = json!({"text":"cross-project durable receipt","requestId":"task-proof","status":"task-started","at":1});
    voice_lease::handle(&app, "POST", &recovery).await?;
    assert_eq!(
        voice_lease::handle(
            &app,
            "POST",
            &json!({"action":"recovery-read","project_id":"other","thread_id":"target"})
        )
        .await?["recovery"]["text"],
        "cross-project durable receipt"
    );
    assert!(
        voice_lease::handle(
            &app,
            "POST",
            &json!({"action":"recovery-read","project_id":"default","thread_id":"original"})
        )
        .await?["recovery"]
            .is_null()
    );
    let mut release = moved["lease"].clone();
    release["lease_token"] = first["lease"]["lease_token"].clone();
    release["action"] = json!("release");
    voice_lease::handle(&app, "POST", &release).await?;
    let data = app.data.clone();
    let root = app.default_workspace.clone();
    drop(app);
    let reopened = Workbench::open(data, root)?;
    assert_eq!(
        voice_lease::handle(
            &reopened,
            "POST",
            &json!({"action":"recovery-read","project_id":"other","thread_id":"target"})
        )
        .await?["recovery"]["text"],
        "cross-project durable receipt"
    );
    Ok(())
}
