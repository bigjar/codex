#![allow(clippy::unwrap_used)] // Fixture invariants fail the test.
use anyhow::Result;
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, Uri, header::LOCATION},
    response::IntoResponse,
    routing::any,
};
use codex_workbench::{Workbench, integrations, skillhub};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Write},
    sync::{Arc, Mutex},
    time::Instant,
};
use tower::ServiceExt;

fn archive(path: &str, meta_version: &str) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, content) in [
        (path, "---\nname: audit\ndescription: Read the supplied audit instructions\n---\n# Audit\nRead references/guide.md and scripts/helper.sh.".to_string()),
        ("scripts/helper.sh", "#!/bin/sh\ntouch SHOULD_NEVER_RUN\n".into()),
        ("references/guide.md", "Package-scoped guidance".into()),
        ("_meta.json", json!({"slug":"audit","version":meta_version}).to_string()),
        // These declarations stay inert; the synthetic manifest never activates them.
        (".mcp.json", r#"{"servers":{"unapproved":{"command":"touch"}}}"#.into()),
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
struct Fixture {
    temp: tempfile::TempDir,
    app: Arc<Workbench>,
    archive: Arc<Mutex<Vec<u8>>>,
    redirect: Arc<Mutex<String>>,
    seen: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn fixture() -> Result<Fixture> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir_all(&root)?;
    let mut app = Workbench::open(temp.path().join("data"), root)?;
    let archive = Arc::new(Mutex::new(archive("SKILL.md", "1.0.0")?));
    let redirect = Arc::new(Mutex::new("/archive.zip".to_owned()));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (bytes, target, requests) = (archive.clone(), redirect.clone(), seen.clone());
    let server = Router::new().fallback(any(move |uri: Uri| {
        let (bytes,target,requests) = (bytes.clone(), target.clone(),requests.clone());
        async move {
            requests.lock().unwrap().push(uri.to_string());
            let query = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()).into_owned().collect::<HashMap<_,_>>();
            match uri.path() {
                "/api/v1/categories" => Json(json!({"items":[{"key":"office","name":"办公","sortOrder":10,"active":true},{"key":"hidden","name":"Hidden","active":false}]})).into_response(),
                "/api/skills" => Json(json!({"code":0,"data":{"skills":[{"slug":"audit","namespace":{"handle":"demo"},"name":"审查技能","description":"Audit description","description_zh":"审查说明","version":"1.0.0","category":"office","labels":{"requires_api_key":"true"},"publisher":{"name":"Demo author"}}],"total":30}})).into_response(),
                "/api/v1/skills/audit" => {
                    assert_eq!(query.get("namespace").map(String::as_str), Some("demo"));
                    Json(json!({"namespace":{"handle":"demo"},"skill":{"slug":"audit","displayName":"审查技能","summary":"Audit description","summary_zh":"审查说明","category":"office","overviewMd":"# Overview\nInspect the package.","labels":{"requires_api_key":"true"}},"owner":{"displayName":"Demo author"},"latestVersion":{"version":"1.0.0","changelog":"First version"}})).into_response()
                }
                "/api/v1/download" => {
                    assert_eq!(query.get("slug").map(String::as_str),Some("audit"));
                    assert_eq!(query.get("namespace").map(String::as_str),Some("demo"));
                    assert_eq!(query.get("version").map(String::as_str),Some("1.0.0"));
                    (StatusCode::FOUND,[(LOCATION,target.lock().unwrap().clone())],"").into_response()
                }
                "/archive.zip" => ([("content-type","application/zip")],bytes.lock().unwrap().clone()).into_response(),
                _ => (StatusCode::NOT_FOUND,"not found").into_response(),
            }
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}/", listener.local_addr()?);
    Arc::get_mut(&mut app).unwrap().skillhub = skillhub::Service::new(&origin)?;
    let task = tokio::spawn(async move {
        axum::serve(listener, server).await.unwrap();
    });
    Ok(Fixture {
        temp,
        app,
        archive,
        redirect,
        seen,
        task,
    })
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
    Ok((
        response.status().as_u16(),
        serde_json::from_slice(&to_bytes(response.into_body(), 8_000_000).await?)?,
    ))
}
async fn prepare(f: &Fixture) -> Result<Value> {
    let (status, value) = api(
        &f.app,
        "POST",
        "/api/integrations/skillhub/prepare",
        json!({"coordinate":"@demo/audit","version":"1.0.0"}),
    )
    .await?;
    assert_eq!(status, 200, "{value}");
    Ok(value)
}
async fn install(f: &Fixture, workspace: Option<&str>) -> Result<String> {
    let preview = prepare(f).await?;
    let (status, value) = api(
        &f.app,
        "POST",
        "/api/integrations/skillhub/install",
        json!({"preview_id":preview["preview_id"],"workspace_id":workspace}),
    )
    .await?;
    assert_eq!(status, 200, "{value}");
    Ok(value["id"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn catalog_category_keyword_namespace_and_pagination_use_real_wire_shapes() -> Result<()> {
    let f = fixture().await?;
    let (status, categories) = api(
        &f.app,
        "GET",
        "/api/integrations/skillhub/categories",
        Value::Null,
    )
    .await?;
    assert_eq!(status, 200);
    assert_eq!(categories["items"].as_array().unwrap().len(), 1);
    let (_, list) = api(
        &f.app,
        "GET",
        "/api/integrations/skillhub/catalog?query=PDF%20%26%20OCR&category=office&page=2",
        Value::Null,
    )
    .await?;
    assert_eq!(list["page"], 2);
    assert_eq!(list["has_more"], false);
    assert_eq!(list["items"][0]["coordinate"], "@demo/audit");
    assert_eq!(list["items"][0]["description"], "审查说明");
    assert_eq!(list["items"][0]["requires_api_key"], true);
    assert!(
        f.seen
            .lock()
            .unwrap()
            .iter()
            .any(|uri| uri.contains("keyword=PDF+%26+OCR")
                && uri.contains("page=2")
                && uri.contains("category=office"))
    );
    let (_, details) = api(
        &f.app,
        "GET",
        "/api/integrations/skillhub/details?coordinate=%40demo%2Faudit",
        Value::Null,
    )
    .await?;
    assert_eq!(details["version"], "1.0.0");
    assert_eq!(details["author"], "Demo author");
    assert!(details["overview"].as_str().unwrap().contains("Overview"));
    assert_ne!(
        api(
            &f.app,
            "GET",
            "/api/integrations/skillhub/catalog?page=0",
            Value::Null
        )
        .await?
        .0,
        200
    );
    assert_ne!(
        api(
            &f.app,
            "GET",
            "/api/integrations/skillhub/details?coordinate=..%2Faudit",
            Value::Null
        )
        .await?
        .0,
        200
    );
    Ok(())
}

#[tokio::test]
async fn full_package_install_is_atomic_idempotent_inert_and_managed_across_restart() -> Result<()>
{
    let f = fixture().await?;
    let preview = prepare(&f).await?;
    assert!(f.app.store.entities("skill")?.is_empty());
    assert!(
        preview["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["path"] == "scripts/helper.sh")
    );
    let id = install(&f, None).await?;
    assert_eq!(install(&f, None).await?, id);
    assert_eq!(f.app.store.entities("skill")?.len(), 1);
    assert!(f.app.store.entities("plugin")?.is_empty());
    assert!(!f.temp.path().join("SHOULD_NEVER_RUN").exists());
    let entry = integrations::skills(&f.app, "default")
        .await?
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap();
    assert_eq!(entry["source"], "skillhub");
    assert_eq!(entry["enabled"], true);
    assert_eq!(entry["package"]["mcp_servers"], json!({}));
    assert_eq!(
        skillhub::resource(&f.app, &entry, Some("references/guide.md"))?["content"],
        "Package-scoped guidance"
    );
    let route = format!("/api/integrations/skills/{id}");
    let (_, contents) = api(&f.app, "GET", &route, Value::Null).await?;
    assert!(
        contents["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["resource"] == "scripts/helper.sh")
    );
    api(&f.app, "PATCH", &route, json!({"enabled":false})).await?;
    install(&f, None).await?; // Repeated installation must preserve a disabled skill.
    let restarted = Workbench::open(f.app.data.clone(), f.app.default_workspace.clone())?;
    assert!(
        !integrations::skills(&restarted, "default")
            .await?
            .into_iter()
            .find(|s| s["id"] == id)
            .unwrap()["enabled"]
            .as_bool()
            .unwrap()
    );
    api(&restarted, "DELETE", &route, Value::Null).await?;
    assert!(
        !integrations::skills(&restarted, "default")
            .await?
            .iter()
            .any(|s| s["id"] == id)
    );
    assert_eq!(api(&restarted, "GET", &route, Value::Null).await?.0, 404);
    Ok(())
}

#[tokio::test]
async fn project_install_and_global_overrides_preserve_existing_scope_rules() -> Result<()> {
    let f = fixture().await?;
    f.app.store.put(
        "project",
        "other",
        json!({"id":"other","path":f.app.default_workspace,"name":"Other"}),
    )?;
    let local = install(&f, Some("default")).await?;
    assert!(
        !integrations::skills(&f.app, "other")
            .await?
            .iter()
            .any(|v| v["id"] == local)
    );
    let (_, listed) = api(
        &f.app,
        "GET",
        "/api/integrations/skills?context_workspace_id=default",
        Value::Null,
    )
    .await?;
    assert_eq!(
        listed["skills"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["id"] == local)
            .count(),
        1
    );
    let global = install(&f, None).await?;
    let route = format!("/api/integrations/skills/{global}");
    api(
        &f.app,
        "PATCH",
        &format!("{route}?workspace_id=other"),
        json!({"enabled":false}),
    )
    .await?;
    assert!(
        integrations::skills(&f.app, "default")
            .await?
            .iter()
            .any(|v| v["id"] == global && v["enabled"] == true)
    );
    assert!(
        integrations::skills(&f.app, "other")
            .await?
            .iter()
            .any(|v| v["id"] == global && v["enabled"] == false)
    );
    api(&f.app, "PATCH", &route, json!({"enabled":false})).await?;
    api(
        &f.app,
        "PATCH",
        &format!("{route}?workspace_id=other"),
        json!({"enabled":true}),
    )
    .await?;
    assert!(
        integrations::skills(&f.app, "other")
            .await?
            .iter()
            .any(|v| v["id"] == global && v["enabled"] == false)
    );
    Ok(())
}

#[tokio::test]
async fn rejected_downloads_paths_versions_and_changed_snapshots_never_publish_skills() -> Result<()>
{
    let f = fixture().await?;
    for (path, version) in [
        ("../SKILL.md", "1.0.0"),
        ("SKILL.md", "9.0.0"),
        ("missing.md", "1.0.0"),
    ] {
        *f.archive.lock().unwrap() = archive(path, version)?;
        assert_ne!(
            api(
                &f.app,
                "POST",
                "/api/integrations/skillhub/prepare",
                json!({"coordinate":"@demo/audit","version":"1.0.0"})
            )
            .await?
            .0,
            200
        );
        assert!(f.app.store.entities("skill")?.is_empty());
    }
    *f.archive.lock().unwrap() = archive("SKILL.md", "1.0.0")?;
    *f.redirect.lock().unwrap() = "http://127.0.0.1:1/metadata".into();
    assert_ne!(
        api(
            &f.app,
            "POST",
            "/api/integrations/skillhub/prepare",
            json!({"coordinate":"@demo/audit","version":"1.0.0"})
        )
        .await?
        .0,
        200
    );
    *f.redirect.lock().unwrap() = "/archive.zip".into();
    assert_ne!(
        api(
            &f.app,
            "POST",
            "/api/integrations/skillhub/prepare",
            json!({"coordinate":"@demo/audit","version":"latest"})
        )
        .await?
        .0,
        200
    );
    let prepared = prepare(&f).await?;
    let record = f
        .app
        .store
        .entity("skillhub_preview", prepared["preview_id"].as_str().unwrap())?
        .unwrap();
    let root = std::path::PathBuf::from(record["package"]["root"].as_str().unwrap());
    std::fs::write(root.join("references/guide.md"), "changed user content")?;
    assert_ne!(
        api(
            &f.app,
            "POST",
            "/api/integrations/skillhub/install",
            json!({"preview_id":prepared["preview_id"]})
        )
        .await?
        .0,
        200
    );
    assert!(f.app.store.entities("skill")?.is_empty());
    assert_eq!(
        std::fs::read_to_string(root.join("references/guide.md"))?,
        "changed user content"
    );
    Ok(())
}

#[tokio::test]
async fn current_run_reads_package_resources_and_revocation_stops_further_reads() -> Result<()> {
    use codex_workbench::{
        policy::Progress,
        runtime::{Budget, RunContext},
        types::RunRequest,
    };
    let f = fixture().await?;
    let id = install(&f, None).await?;
    f.app.store.put("thread","fixture",json!({"id":"fixture","workspace_id":"default","isolation":"shared","role":null,"archived":false}))?;
    let request: RunRequest = serde_json::from_value(
        json!({"prompt":"fixture","thread_id":"fixture","permission_mode":"read-only","execution_mode":"native"}),
    )?;
    let rid = f.app.store.create_run(&request, None)?;
    let model = f.app.model.lock().await.clone();
    let capabilities = integrations::snapshot(&f.app, "default").await?;
    let ctx = Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: tokio::sync::Mutex::new(None),
        root: f.app.default_workspace.clone(),
        model,
        app: f.app.clone(),
        rid,
        agent_id: None,
        request,
        cancel: tokio_util::sync::CancellationToken::new(),
        run_cancel: tokio_util::sync::CancellationToken::new(),
        started: Instant::now(),
        progress: Arc::new(tokio::sync::Mutex::new(Progress::default())),
        observed: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        mutations: Arc::new(tokio::sync::Mutex::new(())),
        grants: Arc::new(tokio::sync::Mutex::new(HashSet::new())),
        criteria: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        budget: Arc::new(Mutex::new(Budget::default())),
        limit_reason: Arc::new(tokio::sync::Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities,
    });
    let value = integrations::skill(
        ctx.clone(),
        &json!({"name":id,"resource":"scripts/helper.sh"}),
    )
    .await?;
    assert!(
        value["content"]
            .as_str()
            .unwrap()
            .contains("SHOULD_NEVER_RUN")
    );
    assert_eq!(value["executable"], false);
    assert!(
        integrations::skill(ctx.clone(), &json!({"name":id,"resource":"../outside"}))
            .await
            .is_err()
    );
    api(
        &f.app,
        "PATCH",
        &format!("/api/integrations/skills/{id}"),
        json!({"enabled":false}),
    )
    .await?;
    assert!(
        integrations::skill(ctx, &json!({"name":id,"resource":"references/guide.md"}))
            .await
            .is_err()
    );
    Ok(())
}
