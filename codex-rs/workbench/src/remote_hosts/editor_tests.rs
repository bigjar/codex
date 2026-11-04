//! Real authenticated peer HTTP behind a synthetic already-connected SSH registry
//! view. This fixture never starts SSH, a network account, or an editor process.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
#[tokio::test]
async fn ssh_editor_targets_bind_reviewed_scope_generation_profile_and_public_metadata()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let host = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let fingerprint = "f".repeat(64);
    let reply_fpr = fingerprint.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        axum::serve(listener,Router::new().fallback(move|request:Request<Body>|{let count=counted.clone();let fpr=reply_fpr.clone();async move{
  assert_eq!(request.headers()["x-workbench-desktop-token"],"synthetic-editor-token");assert!(request.headers().get("cookie").is_none());if request.uri().path()=="/api/host-identity"{return axum::Json(json!({"host_id":host,"protocol":1})).into_response()}
  assert_eq!(request.headers()["x-workbench-expected-host-id"],host);count.fetch_add(1,Ordering::SeqCst);let q=url::form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes()).into_owned().collect::<HashMap<_,_>>();
  if request.uri().path()=="/api/runtime/voice-targets"{return axum::Json(match q["kind"].as_str(){"projects"=>json!({"projects":[{"id":"default","name":"remote","secret":"no"}],"next_offset":null}),"tasks"=>json!({"tasks":[{"id":"chat","project_id":"default","title":"remote task","request":"no"}],"next_offset":null}),"target"=>json!({"id":"default","thread_id":"chat","root":"/remote/reviewed","project_fingerprint":fpr,"secret":"no"}),_=>panic!("unexpected kind")}).into_response()}
  assert_eq!(request.uri().path(),"/api/runtime/projects/default/dev/editor-target");assert_eq!(q["expected_root"],"/remote/reviewed");assert_eq!(q["expected_project_fingerprint"],fpr);assert_eq!(q["thread_id"],"chat");assert_eq!(q["path"],"src/file.txt");assert_eq!(q["line"],"3");assert_eq!(q["column"],"2");axum::Json(json!({"project_id":"default","thread_id":"chat","root":"/remote/reviewed","path":"/remote/reviewed/src/file.txt","target":"/remote/reviewed/src/file.txt","project_fingerprint":fpr,"file_id":"owned-file","relative_path":"src/file.txt","location":{"line":3,"column":2},"token":"never-copy-peer-token"})).into_response()
 }})).await
    });
    let mut p = Profile {
        id: "ssh-editor".into(),
        name: "fixture".into(),
        transport: "https".into(),
        url: origin,
        expected_host_id: host.into(),
        token: "synthetic-editor-token".into(),
        ssh_host: "fixture.invalid".into(),
        ssh_user: "fixture".into(),
        ssh_port: 2222,
        remote_port: 8774,
        identity_file: "/private/never-return-key".into(),
        use_ssh_config: false,
        proxy_jump: "never-return-jump".into(),
    };
    let connected = connect(&app, &p, false, Path::new("unused")).await?;
    p.transport = "ssh".into();
    p.url.clear();
    atomic_write(&file(&app), &serde_json::to_vec(&vec![p.clone()])?, true)?;
    let (_, revision) = load(&app)?;
    let existing = registry()
        .lock()
        .await
        .get(&key(&app, &p.id))
        .cloned()
        .unwrap();
    let mut view = nested::relay_view(&existing, existing.lineage.clone());
    Arc::get_mut(&mut view).unwrap().profile_digest = sha(&serde_json::to_vec(&p)?);
    registry().lock().await.insert(key(&app, &p.id), view);
    let base = json!({"revision":revision,"generation":connected["generation"],"host_id":host,"project_id":"default","thread_id":"chat"});
    for (kind, key) in [
        ("projects", "projects"),
        ("threads", "threads"),
        ("target", "target"),
    ] {
        let mut body = base.clone();
        body["kind"] = json!(kind);
        let result = editor_targets(app.clone(), &p.id, &body).await?;
        assert!(result.get(key).is_some());
        assert!(!result.to_string().contains("secret"));
        if kind == "target" {
            assert_eq!(result["target"]["root"], "/remote/reviewed");
            assert_eq!(result["target"]["project_fingerprint"], fingerprint);
        }
    }
    let mut body = base;
    body["path"] = json!("src/file.txt");
    body["expected_root"] = json!("/remote/reviewed");
    body["expected_project_fingerprint"] = json!(fingerprint);
    body["location"] = json!({"line":3,"column":2});
    let result = editor_target(app.clone(), &p.id, &body).await?;
    assert_eq!(
        result["ssh"],
        json!({"host":"fixture.invalid","user":"fixture","port":2222})
    );
    assert_eq!(result["location"], json!({"line":3,"column":2}));
    assert!(!result.to_string().contains("never-"));
    let calls = count.load(Ordering::SeqCst);
    for key in ["expected_root", "expected_project_fingerprint"] {
        let mut invalid = body.clone();
        invalid.as_object_mut().unwrap().remove(key);
        assert!(editor_target(app.clone(), &p.id, &invalid).await.is_err());
    }
    let mut stale = body.clone();
    stale["generation"] = json!("stale");
    assert!(editor_target(app.clone(), &p.id, &stale).await.is_err());
    assert_eq!(calls, count.load(Ordering::SeqCst));
    p.ssh_host = "changed.invalid".into();
    atomic_write(&file(&app), &serde_json::to_vec(&vec![p])?, true)?;
    body["revision"] = load(&app)?.1;
    assert!(
        editor_target(app.clone(), "ssh-editor", &body)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("配置已变化")
    );
    assert_eq!(calls, count.load(Ordering::SeqCst));
    shutdown(&app).await;
    server.abort();
    Ok(())
}
