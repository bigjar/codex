#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use codex_workbench::{Workbench, types::RunRequest};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    Ok((temp, app))
}
async fn api(app: &Arc<Workbench>, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/{path}"))
                .header("content-type", "application/json")
                .body(if body.is_null() {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })?,
        )
        .await?;
    Ok((
        response.status().as_u16(),
        serde_json::from_slice(&to_bytes(response.into_body(), 8_000_000).await?)?,
    ))
}
fn setup_thread(app: &Workbench, id: &str) -> Result<String> {
    app.store.put(
        "thread",
        id,
        json!({"id":id,"workspace_id":"default","isolation":"shared"}),
    )?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"initial","thread_id":id,"workspace":app.default_workspace,"workspace_source":app.default_workspace,"permission_mode":"read-only"}),
    )?;
    app.store.create_run(&request, None)
}
#[tokio::test]
async fn queue_revisions_reorder_dedup_and_foreign_thread_are_enforced() -> Result<()> {
    let (_temp, app) = fixture()?;
    let rid = setup_thread(&app, "one")?;
    setup_thread(&app, "two")?;
    let mut queued = Vec::new();
    for id in ["first", "second"] {
        let body = json!({"input_id":id,"run_id":rid,"mode":"queue","text":id});
        let (status, item) = api(&app, "POST", "threads/one/inputs", body.clone()).await?;
        assert_eq!(status, 200, "{item}");
        assert_eq!(api(&app, "POST", "threads/one/inputs", body).await?.1, item);
        queued.push(item);
    }
    let (status, _) = api(
        &app,
        "POST",
        "threads/two/inputs",
        json!({"input_id":"foreign","run_id":rid,"text":"no"}),
    )
    .await?;
    assert_eq!(status, 400);
    assert_eq!(
        api(
            &app,
            "POST",
            "threads/one/inputs",
            json!({"input_id":"first","run_id":rid,"text":"different"})
        )
        .await?
        .0,
        400
    );
    let order = json!({"items":[{"id":"second","revision":0},{"id":"first","revision":0}]});
    assert_eq!(
        api(&app, "POST", "threads/one/inputs/reorder", order)
            .await?
            .0,
        200
    );
    assert_eq!(
        api(
            &app,
            "PATCH",
            "threads/one/inputs/first",
            json!({"revision":0,"text":"stale"})
        )
        .await?
        .0,
        409
    );
    assert_eq!(
        api(
            &app,
            "PATCH",
            "threads/one/inputs/first",
            json!({"revision":1,"text":"updated"})
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        api(
            &app,
            "DELETE",
            "threads/one/inputs/second",
            json!({"revision":1})
        )
        .await?
        .0,
        200
    );
    let items = api(&app, "GET", "threads/one/inputs", Value::Null).await?.1;
    assert_eq!(items["messages"][0]["text"], "updated");
    assert_eq!(items["messages"][1]["status"], "deleted");
    Ok(())
}
#[tokio::test]
async fn drafts_are_versioned_scoped_protected_and_survive_reopening() -> Result<()> {
    let (temp, app) = fixture()?;
    setup_thread(&app, "one")?;
    setup_thread(&app, "two")?;
    let path = "runtime/projects/default/dev/drafts/composer?thread_id=one";
    let (status, empty) = api(&app, "GET", path, Value::Null).await?;
    assert_eq!(status, 200);
    assert!(empty["revision"].is_null());
    let body = json!({"root":app.default_workspace,"thread_id":"one","revision":null,"data":{"text":"未发送的内容","plugins":[]}});
    let (status, saved) = api(&app, "PUT", path, body.clone()).await?;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(api(&app, "PUT", path, body).await?.0, 409);
    assert!(
        api(
            &app,
            "GET",
            "runtime/projects/default/dev/drafts/composer?thread_id=two",
            Value::Null
        )
        .await?
        .1["data"]
            .is_null()
    );
    let bad =
        json!({"root":app.default_workspace,"revision":null,"data":{"text":"ok","plugins":[null]}});
    assert_eq!(
        api(
            &app,
            "PUT",
            "runtime/projects/default/dev/drafts/composer",
            bad
        )
        .await?
        .0,
        400
    );
    let editor = json!({"root":app.default_workspace,"revision":null,"data":[{"path":".env","root":app.default_workspace,"content":"secret","saved":"","version":null}]});
    assert_eq!(
        api(
            &app,
            "PUT",
            "runtime/projects/default/dev/drafts/editor",
            editor
        )
        .await?
        .0,
        400
    );
    let root = app.default_workspace.clone();
    drop(app);
    let reopened = Workbench::open(temp.path().join("data"), root)?;
    let restored = api(&reopened, "GET", path, Value::Null).await?.1;
    assert_eq!(restored["data"]["text"], "未发送的内容");
    assert_eq!(restored["revision"], saved["revision"]);
    Ok(())
}
#[tokio::test]
async fn restart_pauses_queue_and_marks_delivery_unknown_without_replay() -> Result<()> {
    let (temp, app) = fixture()?;
    let rid = setup_thread(&app, "one")?;
    api(
        &app,
        "POST",
        "threads/one/inputs",
        json!({"input_id":"pending","run_id":rid,"mode":"queue","text":"later"}),
    )
    .await?;
    app.store.put("user_input","delivering",json!({"id":"delivering","thread_id":"one","status":"delivering","mode":"steer","text":"uncertain"}))?;
    let root = app.default_workspace.clone();
    drop(app);
    let reopened = Workbench::open(temp.path().join("data"), root)?;
    let listing = api(&reopened, "GET", "threads/one/inputs", Value::Null)
        .await?
        .1;
    assert_eq!(listing["control"]["paused"], true);
    assert_eq!(
        reopened.store.entity("user_input", "delivering")?.unwrap()["status"],
        "unknown"
    );
    codex_workbench::messaging::dispatch(&reopened).await?;
    assert_eq!(reopened.store.runs(Some("one"))?.len(), 1);
    assert_eq!(
        api(
            &reopened,
            "DELETE",
            "threads/one/inputs/delivering",
            json!({"revision":0})
        )
        .await?
        .0,
        400
    );
    Ok(())
}
#[tokio::test]
async fn start_request_identity_is_atomic_with_run_and_rejects_reuse() -> Result<()> {
    let (_temp, app) = fixture()?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"one","thread_id":"once","client_request_id":"unique"}),
    )?;
    let hash = codex_workbench::types::sha(&serde_json::to_vec(&request)?);
    let rid = app
        .store
        .create_run_idempotent(&request, None, Some(&hash))?;
    assert_eq!(app.start_run(request.clone(), None).await?, rid);
    let mut other = request;
    other.prompt = "changed".into();
    assert!(app.start_run(other, None).await.is_err());
    assert_eq!(app.store.runs(Some("once"))?.len(), 1);
    Ok(())
}
