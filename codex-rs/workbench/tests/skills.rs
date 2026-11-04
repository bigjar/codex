#![allow(clippy::unwrap_used)] // Fixture invariants should fail the test.
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use codex_workbench::{Workbench, integrations, skills};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tower::ServiceExt;

fn write_skill(root: &Path, directory: &str, content: &str) -> Result<()> {
    let path = root.join(directory);
    std::fs::create_dir_all(&path)?;
    std::fs::write(path.join("SKILL.md"), content)?;
    Ok(())
}

async fn api(app: &Arc<Workbench>, method: &str, uri: &str, body: Value) -> Result<(u16, Value)> {
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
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
async fn official_discovery_keeps_project_roots_precedence_and_reports_invalid_skills() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    write_skill(
        &root,
        ".agents/skills/audit",
        "---\r\nname: audit\r\ndescription: Build for AWS: ECS\r\n---\r\nprimary",
    )?;
    write_skill(
        &root,
        ".codex/skills/audit",
        "---\nname: audit\ndescription: secondary\n---\nsecondary",
    )?;
    write_skill(
        &root,
        "skills/audit",
        "---\nname: audit\ndescription: third\n---\nthird",
    )?;
    write_skill(
        &root,
        "skills/group/nested",
        "---\ndescription: nested skill\n---\nbody",
    )?;
    write_skill(
        &root,
        "skills/bad",
        "---\nname: bad\n---\ninvalid-description",
    )?;
    write_skill(
        &root,
        "skills/huge",
        &format!(
            "---\nname: huge\ndescription: huge\n---\n{}",
            "x".repeat(skills::MAX_CONTENT_BYTES)
        ),
    )?;
    write_skill(
        &root,
        "skills/.hidden",
        "---\nname: hidden\ndescription: hidden\n---\nsecret",
    )?;
    // Neither ancestor roots nor the isolated kernel home's roots are implicit inputs.
    write_skill(
        temp.path(),
        ".agents/skills/ancestor",
        "---\nname: ancestor\ndescription: outside\n---\noutside",
    )?;
    let app = Workbench::open(temp.path().join("data"), root.clone())?;
    write_skill(
        &app.data,
        "kernel-home/skills/private",
        "---\nname: private\ndescription: private\n---\nprivate",
    )?;
    let catalog = integrations::skill_catalog(&app, "default").await?;
    assert_eq!(
        catalog
            .skills
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["local:audit", "local:nested"]
    );
    assert_eq!(catalog.skills[0]["description"], "Build for AWS: ECS");
    assert!(
        catalog.skills[0]["content"]
            .as_str()
            .unwrap()
            .ends_with("primary")
    );
    assert_eq!(catalog.errors.len(), 2, "{:?}", catalog.errors);
    assert!(
        catalog
            .errors
            .iter()
            .any(|e| e["error"].as_str().unwrap().contains("description"))
    );
    assert!(!app.data.join("kernel-home/skills/.system").exists());
    // No service-lifetime cache: edits are visible on the next snapshot.
    write_skill(
        &root,
        ".agents/skills/audit",
        "---\nname: audit\ndescription: changed\n---\nchanged",
    )?;
    assert_eq!(
        integrations::skills(&app, "default").await?[0]["description"],
        "changed"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn project_boundary_rejects_external_skill_and_metadata_links() -> Result<()> {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    write_skill(
        &root,
        "skills/good",
        "---\nname: good\ndescription: good\n---\nbody",
    )?;
    write_skill(
        temp.path(),
        "outside",
        "---\nname: leaked\ndescription: outside-secret\n---\nsecret",
    )?;
    symlink(temp.path().join("outside"), root.join("skills/escape"))?;
    std::fs::create_dir_all(root.join("skills/file-link"))?;
    symlink(
        temp.path().join("outside/SKILL.md"),
        root.join("skills/file-link/SKILL.md"),
    )?;
    std::fs::create_dir_all(root.join("skills/good/agents"))?;
    std::fs::write(
        temp.path().join("outside/openai.yaml"),
        "interface:\n  display_name: outside-secret",
    )?;
    symlink(
        temp.path().join("outside/openai.yaml"),
        root.join("skills/good/agents/openai.yaml"),
    )?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let catalog = integrations::skill_catalog(&app, "default").await?;
    assert_eq!(catalog.skills.len(), 1);
    assert_eq!(catalog.skills[0]["id"], "local:good");
    assert!(
        !json!({"skills":catalog.skills,"errors":catalog.errors})
            .to_string()
            .contains("outside-secret")
    );
    Ok(())
}

#[tokio::test]
async fn import_api_uses_official_metadata_and_retains_saved_ids_and_overrides() -> Result<()> {
    assert_eq!(
        skills::metadata(
            &format!(
                "---\nname: long\ndescription: {}\n---\nbody",
                "玉".repeat(800)
            ),
            "imported"
        )?
        .1
        .chars()
        .count(),
        500
    );
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    write_skill(&root, "skills/bad", "---\nname: bad\n---\nbody")?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let content = "---\r\nname:  weekly-report\r\ndescription: Build for AWS: ECS\r\n---\r\nbody";
    let (status, imported) = api(
        &app,
        "POST",
        "/api/integrations/skills",
        json!({"content":content}),
    )
    .await?;
    assert_eq!(status, 200, "{imported}");
    let id = imported["id"].as_str().unwrap();
    let before = app.store.entities("skill")?.len();
    for invalid in [
        "---\nname: invalid\n---\nbody".into(),
        format!("---\nname: {}\ndescription: d\n---\nbody", "a".repeat(65)),
    ] {
        assert_ne!(
            api(
                &app,
                "POST",
                "/api/integrations/skills",
                json!({"content":invalid})
            )
            .await?
            .0,
            200
        );
    }
    assert_eq!(app.store.entities("skill")?.len(), before);
    let (_, list) = api(&app, "GET", "/api/integrations/skills", Value::Null).await?;
    assert_eq!(list["errors"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("\"content\""));
    let item = list["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap();
    assert_eq!(item["name"], "weekly-report");
    assert_eq!(item["description"], "Build for AWS: ECS");
    let route = format!("/api/integrations/skills/{id}");
    api(&app, "PATCH", &route, json!({"enabled":false})).await?;
    api(
        &app,
        "PATCH",
        &format!("{route}?workspace_id=default"),
        json!({"enabled":true}),
    )
    .await?;
    assert_eq!(
        integrations::skills(&app, "default")
            .await?
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["enabled"],
        false
    );
    api(&app, "PATCH", &route, json!({"enabled":true})).await?;
    api(
        &app,
        "PATCH",
        &format!("{route}?workspace_id=default"),
        json!({"enabled":false}),
    )
    .await?;
    let restarted = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    assert_eq!(
        integrations::skills(&restarted, "default")
            .await?
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["enabled"],
        false
    );
    api(
        &restarted,
        "PATCH",
        &format!("{route}?workspace_id=default"),
        json!({"enabled":null}),
    )
    .await?;
    assert_eq!(
        integrations::skills(&restarted, "default")
            .await?
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()["enabled"],
        true
    );
    assert_eq!(
        api(&restarted, "GET", &route, Value::Null).await?.1["content"],
        content
    );
    // Preserve already-stored plain Markdown; no destructive data migration.
    app.store.put("skill", "legacy", json!({"id":"legacy","name":"legacy","description":"legacy","content":"# legacy","source":"imported"}))?;
    assert!(
        integrations::skills(&app, "default")
            .await?
            .iter()
            .any(|s| s["id"] == "legacy")
    );
    Ok(())
}
