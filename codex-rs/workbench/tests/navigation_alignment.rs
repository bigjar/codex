#![allow(clippy::unwrap_used)]
use anyhow::Result;
use codex_workbench::{Workbench, navigation, types::RunRequest};
use serde_json::{Value, json};

#[test]
fn sidebar_project_assignment_is_revisioned_and_never_changes_execution_scope() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let data = temp.path().join("data");
    let app = Workbench::open(data.clone(), root.clone())?;
    app.store.put(
        "project",
        "collection",
        json!({"id":"collection","path":"/not-an-execution-root","name":"归类"}),
    )?;
    app.store.put(
        "thread",
        "chat",
        json!({"id":"chat","title":"原目录聊天","workspace_id":"default"}),
    )?;
    let original = app.store.entity("thread", "chat")?.unwrap();
    let mut preferences = navigation::sidebar(&app)?;
    preferences["thread_projects"] = json!({"chat":"collection"});
    let saved = navigation::save_sidebar(&app, &preferences)?;
    assert_eq!(saved["thread_projects"]["chat"], "collection");
    assert_eq!(app.store.entity("thread", "chat")?.unwrap(), original);
    assert!(navigation::save_sidebar(&app, &preferences).is_err());
    let mut old_client = saved;
    old_client
        .as_object_mut()
        .unwrap()
        .remove("thread_projects");
    let saved = navigation::save_sidebar(&app, &old_client)?;
    assert_eq!(saved["thread_projects"]["chat"], "collection");
    let mut invalid = saved.clone();
    invalid["thread_projects"] = json!({"chat":"missing"});
    assert!(navigation::save_sidebar(&app, &invalid).is_err());
    invalid = saved.clone();
    invalid["sections"] = json!(["项目"]);
    assert!(navigation::save_sidebar(&app, &invalid).is_err());
    let mut removed = saved;
    removed["thread_projects"] = json!({"chat":""});
    navigation::save_sidebar(&app, &removed)?;
    let reopened = Workbench::open(data, root)?;
    assert_eq!(
        navigation::sidebar(&reopened)?["thread_projects"]["chat"],
        ""
    );
    assert_eq!(reopened.store.entity("thread", "chat")?.unwrap(), original);
    Ok(())
}

#[tokio::test]
async fn pinned_host_identity_guards_static_and_api_and_is_atomically_stable() -> Result<()> {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let data = temp.path().join("data");
    let app = Workbench::open(data.clone(), root.clone())?;
    let handles = (0..8)
        .map(|_| {
            let app = app.clone();
            std::thread::spawn(move || navigation::host_identity(&app))
        })
        .collect::<Vec<_>>();
    let identity = navigation::host_identity(&app)?;
    for handle in handles {
        assert_eq!(handle.join().unwrap()?, identity);
    }
    let web = temp.path().join("web");
    std::fs::create_dir(&web)?;
    std::fs::write(web.join("index.html"), "fixture static")?;
    std::fs::write(web.join("app.js"), "window.fixture=true")?;
    let router = codex_workbench::api::router(app, web);
    for path in ["/", "/app.js", "/settings", "/api/health"] {
        for (expected, status) in [
            ("00000000-0000-0000-0000-000000000000", 409),
            (identity["host_id"].as_str().unwrap(), 200),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("x-workbench-expected-host-id", expected)
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(response.status().as_u16(), status, "{path}");
        }
    }
    let reopened = Workbench::open(data, root)?;
    assert_eq!(navigation::host_identity(&reopened)?, identity);
    Ok(())
}

#[test]
fn search_obeys_fork_and_rewind_views_and_sidebar_updates_are_revisioned() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("project");
    std::fs::create_dir(&source)?;
    let app = Workbench::open(temp.path().join("data"), source)?;
    for id in ["original", "fork"] {
        app.store.put(
            "thread",
            id,
            json!({"id":id,"title":id,"workspace_id":"default"}),
        )?;
    }
    let mut runs = Vec::new();
    for prompt in ["visible 中文正文", "hidden history secret"] {
        let request: RunRequest =
            serde_json::from_value(json!({"thread_id":"original","prompt":prompt}))?;
        let run = app.store.create_run(&request, None)?;
        app.store.finish(&run, "completed", "reply")?;
        runs.push(run);
    }
    app.store.put(
        "thread_history",
        "fork",
        json!({"prefix_runs":[runs[0]],"after_run_id":Value::Null}),
    )?;
    app.store.put(
        "thread_history",
        "original",
        json!({"prefix_runs":[runs[0]],"after_run_id":runs[1]}),
    )?;
    assert_eq!(
        navigation::search(&app, "中文正文", 50)?["matches"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        navigation::search(&app, "secret", 50)?["matches"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(navigation::search(&app, "中文正文", 1)?["truncated"], true);
    let mut prefs = navigation::sidebar(&app)?;
    prefs["sort"] = json!("manual");
    prefs["pinned_order"] = json!(["thread:fork", "project:default"]);
    prefs["sections"] = json!(["工作"]);
    prefs["thread_sections"] = json!({"fork":"工作"});
    let saved = navigation::save_sidebar(&app, &prefs)?;
    assert_eq!(saved["revision"], 1);
    assert!(navigation::save_sidebar(&app, &prefs).is_err());
    let mut project = app.store.entity("project", "default")?.unwrap();
    project["section"] = json!("工作");
    app.store.put("project", "default", project)?;
    let mut rename = saved;
    rename["sections"] = json!(["归档"]);
    rename["thread_sections"] = json!({"fork":"归档"});
    rename["rename_section"] = json!({"from":"工作","to":"归档"});
    let saved = navigation::save_sidebar(&app, &rename)?;
    assert_eq!(saved["revision"], 2);
    assert!(saved.get("rename_section").is_none());
    assert_eq!(
        app.store.entity("project", "default")?.unwrap()["section"],
        "归档"
    );
    Ok(())
}
