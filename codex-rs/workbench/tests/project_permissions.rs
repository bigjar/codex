#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use codex_workbench::{Workbench, api, workspace::project_permissions};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(router: Router, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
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
async fn project_presets_survive_cold_open_and_keep_projects_and_temporary_grants_separate()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let data = temp.path().join("data");
    let app = Workbench::open(data.clone(), root.clone())?;
    let mut other = app.store.entity("project", "default")?.unwrap();
    other["id"] = json!("other");
    other["name"] = json!("other");
    app.store.put("project", "other", other)?;
    let router = api::router(app.clone(), temp.path().join("web"));
    let full = json!({"permission_mode":"full-access","full_access_approved":true});
    let readonly = json!({"permission_mode":"read-only","full_access_approved":false});
    let baseline = json!({"permission_mode":"workspace-write","full_access_approved":false});
    let (status, _) = request(router.clone(), "GET", "/api/runtime/projects", Value::Null).await?;
    assert_eq!(status, 200);
    assert_eq!(
        project_permissions::read(&app.store.entity("project", "default")?.unwrap()),
        baseline
    );
    let original = app.store.entity("project", "default")?.unwrap();
    assert_eq!(
        request(
            router.clone(),
            "PATCH",
            "/api/runtime/projects/default/permissions",
            full.clone()
        )
        .await?,
        (200, full.clone())
    );
    assert_eq!(
        project_permissions::read(&app.store.entity("project", "other")?.unwrap()),
        baseline
    );
    assert_eq!(
        request(
            router.clone(),
            "PATCH",
            "/api/runtime/projects/other/permissions",
            readonly.clone()
        )
        .await?,
        (200, readonly.clone())
    );
    // Ordinary project edits neither clear nor replace the saved permission.
    assert_eq!(
        request(
            router.clone(),
            "PATCH",
            "/api/runtime/projects/default",
            json!({"description":"updated"})
        )
        .await?
        .0,
        200
    );
    let project = app.store.entity("project", "default")?.unwrap();
    assert_eq!(project["path"], original["path"]);
    assert_eq!(project["permission_preset"], full);
    assert!(app.store.entities("interaction")?.is_empty());
    drop(router);
    drop(app);
    let reopened = Workbench::open(data, root)?;
    let router = api::router(reopened.clone(), temp.path().join("web"));
    let (_, list) = request(router.clone(), "GET", "/api/runtime/projects", Value::Null).await?;
    for (id, expected) in [("default", full), ("other", readonly.clone())] {
        let project = list["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap();
        assert_eq!(project["permission_preset"], expected);
    }
    assert_eq!(
        request(
            router,
            "PATCH",
            "/api/runtime/projects/default/permissions",
            baseline.clone()
        )
        .await?,
        (200, baseline.clone())
    );
    assert_eq!(
        project_permissions::read(&reopened.store.entity("project", "other")?.unwrap()),
        readonly
    );
    Ok(())
}

#[tokio::test]
async fn project_permissions_require_confirmation_and_reject_invalid_or_unavailable_projects()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let original = app.store.entity("project", "default")?.unwrap();
    let router = api::router(app.clone(), temp.path().join("web"));
    for body in [
        json!({"permission_mode":"full-access","full_access_approved":false}),
        json!({"permission_mode":"full-access"}),
        json!({"permission_mode":"invalid","full_access_approved":true}),
        json!({"permission_mode":"full-access","full_access_approved":"true"}),
        json!({"permission_mode":"read-only","full_access_approved":false,"project_id":"other"}),
    ] {
        assert_eq!(
            request(
                router.clone(),
                "PATCH",
                "/api/runtime/projects/default/permissions",
                body
            )
            .await?
            .0,
            400
        );
        assert_eq!(app.store.entity("project", "default")?.unwrap(), original);
    }
    let full = json!({"permission_mode":"full-access","full_access_approved":true});
    assert_eq!(
        request(
            router.clone(),
            "PATCH",
            "/api/runtime/projects/missing/permissions",
            full.clone()
        )
        .await?
        .0,
        404
    );
    codex_workbench::workspace::projectless(&app)?;
    assert_eq!(
        request(
            router.clone(),
            "PATCH",
            "/api/runtime/projects/projectless/permissions",
            full.clone()
        )
        .await?
        .0,
        400
    );
    let mut closed = original.clone();
    closed["closed"] = json!(true);
    app.store.put("project", "default", closed)?;
    assert_eq!(
        request(
            router,
            "PATCH",
            "/api/runtime/projects/default/permissions",
            full
        )
        .await?
        .0,
        400
    );
    let mut corrupt = original;
    corrupt["permission_preset"] =
        json!({"permission_mode":"full-access","full_access_approved":false});
    assert_eq!(
        project_permissions::read(&corrupt)["permission_mode"],
        "workspace-write"
    );
    Ok(())
}
