#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{
    Workbench,
    attachments::{self, AttachmentRef},
    types::RunRequest,
    workspace::Scope,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
fn fixture() -> Result<(tempfile::TempDir, Arc<Workbench>, Scope)> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(t.path().join("data"), root)?;
    let scope = Scope::resolve(&app, "default", "")?;
    Ok((t, app, scope))
}
async fn upload(app: &Workbench, scope: &Scope, name: &str, data: &[u8]) -> Result<Value> {
    Ok(attachments::create(
        app,
        scope,
        &json!({"files":[{"name":name,"data":STANDARD.encode(data)}]}),
    )
    .await?["attachments"][0]
        .clone())
}
#[tokio::test]
async fn snapshots_survive_project_changes_restart_and_enforce_scope_and_digest() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    std::fs::write(scope.root.join("context.txt"), "原始内容\r\n")?;
    let result = attachments::create(&app, &scope, &json!({"paths":["context.txt"]})).await?;
    let item = &result["attachments"][0];
    let id = item["id"].as_str().unwrap();
    std::fs::write(scope.root.join("context.txt"), "later")?;
    assert_eq!(
        attachments::preview(&app, &scope, id)?["content"],
        "原始内容\r\n"
    );
    let restarted = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    assert_eq!(
        attachments::preview(&restarted, &scope, id)?["content"],
        "原始内容\r\n"
    );
    let other = Scope {
        project: "foreign".into(),
        ..scope.clone()
    };
    assert!(attachments::preview(&app, &other, id).is_err());
    let wrong = Scope {
        root: scope.root.join("other"),
        ..scope.clone()
    };
    assert!(attachments::preview(&app, &wrong, id).is_err());
    std::fs::write(
        app.data.join("attachments").join(format!("{id}.data")),
        "tampered",
    )?;
    assert!(attachments::preview(&app, &scope, id).is_err());
    Ok(())
}
#[tokio::test]
async fn draft_claim_is_atomic_with_run_and_foreign_chat_cannot_reuse() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let item = upload(&app, &scope, "a.txt", b"reference").await?;
    let refs = vec![AttachmentRef {
        id: item["id"].as_str().unwrap().into(),
    }];
    let mut request: RunRequest = serde_json::from_value(
        json!({"prompt":"","attachments":refs,"thread_id":"one","workspace":scope.root,"workspace_source":scope.root}),
    )?;
    request.validate()?;
    attachments::for_run(&app, &request, &refs, true)?;
    app.store.create_run(&request, None)?;
    let owned = Scope {
        thread: "one".into(),
        ..scope.clone()
    };
    assert!(attachments::preview(&app, &owned, &refs[0].id).is_ok());
    assert!(attachments::preview(&app, &scope, &refs[0].id).is_err());
    request.thread_id = "two".into();
    assert!(attachments::for_run(&app, &request, &refs, true).is_err());
    assert!(app.store.create_run(&request, None).is_err());
    let other = upload(&app, &scope, "b.txt", b"retry").await?;
    request.thread_id = "one".into();
    request.attachments = attachments::refs(&json!([{"id":other["id"]}]))?;
    assert!(app.store.create_run(&request, None).is_err());
    assert!(
        app.store
            .entity("attachment_claim", other["id"].as_str().unwrap())?
            .is_none()
    );
    Ok(())
}
#[tokio::test]
async fn unsupported_binary_invalid_image_and_sensitive_paths_have_no_records() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    for (name, data) in [
        ("a.pdf", b"%PDF".as_slice()),
        ("a.txt", b"bad\0text"),
        ("a.png", b"not png"),
        ("../a.txt", b"escape"),
    ] {
        assert!(upload(&app, &scope, name, data).await.is_err());
    }
    std::fs::write(scope.root.join(".env"), "secret fixture")?;
    assert!(
        attachments::create(&app, &scope, &json!({"paths":[".env"]}))
            .await
            .is_err()
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scope.root.join(".env"), scope.root.join("link.txt"))?;
        assert!(
            attachments::create(&app, &scope, &json!({"paths":["link.txt"]}))
                .await
                .is_err()
        );
    }
    assert!(app.store.entities("attachment")?.is_empty());
    Ok(())
}
#[tokio::test]
async fn image_modality_draft_refs_and_queue_identity_are_validated() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png)?;
    let image = upload(&app, &scope, "pixel.png", &png.into_inner()).await?;
    let refs = attachments::refs(&json!([{"id":image["id"]}]))?;
    assert!(attachments::validate(&app, &scope, &refs, false).is_err());
    assert!(attachments::validate(&app, &scope, &refs, true).is_ok());
    assert!(attachments::refs(&json!([{"id":image["id"],"path":"override"}])).is_err());
    assert!(attachments::refs(&json!([refs[0], refs[0]])).is_err());
    let draft = json!({"root":scope.root,"revision":null,"data":{"text":"","plugins":[],"attachments":refs}});
    let saved = codex_workbench::drafts::handle(&app, &scope, "PUT", "composer", &draft)?;
    assert_eq!(saved["data"]["attachments"], json!(refs));
    let original = upload(&app, &scope, "a.txt", b"first").await?;
    app.store.put(
        "thread",
        "one",
        json!({"id":"one","workspace_id":"default","isolation":"shared"}),
    )?;
    let run: RunRequest = serde_json::from_value(
        json!({"prompt":"initial","thread_id":"one","workspace":scope.root,"workspace_source":scope.root,"attachments":[{"id":original["id"]}]}),
    )?;
    let rid = app.store.create_run(&run, None)?;
    let send = |input: Value| {
        Request::builder()
            .method("POST")
            .uri("/api/threads/one/inputs")
            .header("content-type", "application/json")
            .body(Body::from(input.to_string()))
    };
    let router = codex_workbench::api::router(app.clone(), "missing".into());
    let body = json!({"input_id":"queued","run_id":rid,"text":"next"});
    let response = router.clone().oneshot(send(body.clone())?).await?;
    assert_eq!(response.status(), 200);
    let value: Value = serde_json::from_slice(&to_bytes(response.into_body(), 100000).await?)?;
    assert_eq!(value["attachments"], json!([]));
    let mut changed = body;
    changed["attachments"] = json!([{"id":original["id"]}]);
    assert_eq!(router.oneshot(send(changed)?).await?.status(), 400);
    Ok(())
}

#[tokio::test]
async fn inherited_history_can_preview_but_cannot_resubmit_another_chats_snapshot() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let item = upload(&app, &scope, "original.txt", b"historical reference").await?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"first","thread_id":"source","workspace":scope.root,"workspace_source":scope.root,"attachments":[{"id":item["id"]}]}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let child = Scope {
        thread: "fork".into(),
        ..scope.clone()
    };
    let id = item["id"].as_str().unwrap();
    assert!(attachments::preview(&app, &child, id).is_err());
    app.store
        .put("thread_history", "fork", json!({"prefix_runs":[rid]}))?;
    assert_eq!(
        attachments::preview(&app, &child, id)?["content"],
        "historical reference"
    );
    let mut other = request;
    other.thread_id = "fork".into();
    assert!(attachments::for_run(&app, &other, &other.attachments, true).is_err());
    app.store
        .put("thread_history", "fork", json!({"prefix_runs":[]}))?;
    assert!(attachments::preview(&app, &child, id).is_err());
    Ok(())
}
#[tokio::test]
async fn limits_and_existing_chat_draft_transfer_are_enforced() -> Result<()> {
    let (_t, app, scope) = fixture()?;
    let source = upload(
        &app,
        &scope,
        "source.html",
        b"<script>throw 'do not execute'</script>",
    )
    .await?;
    assert_eq!(
        attachments::preview(&app, &scope, source["id"].as_str().unwrap())?["content"],
        "<script>throw 'do not execute'</script>"
    );
    let large = vec![b'x'; crate_limit() + 1];
    assert!(upload(&app, &scope, "large.txt", &large).await.is_err());
    let files = vec![json!({"name":"a.txt","data":STANDARD.encode("fixture")}); 6];
    assert!(
        attachments::create(&app, &scope, &json!({"files":files}))
            .await
            .is_err()
    );
    app.store.create_run(
        &serde_json::from_value(json!({"prompt":"existing","thread_id":"existing"}))?,
        None,
    )?;
    let draft = upload(&app, &scope, "new-draft.txt", b"welcome draft").await?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"steer","thread_id":"existing","workspace":scope.root,"workspace_source":scope.root,"attachments":[{"id":draft["id"]}]}),
    )?;
    assert!(attachments::for_run(&app, &request, &request.attachments, true).is_err());
    Ok(())
}
fn crate_limit() -> usize {
    codex_workbench::workspace::TEXT_LIMIT
}
