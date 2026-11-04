#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode},
    response::IntoResponse,
};
use codex_workbench::Workbench;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Notify;
use tower::ServiceExt;
#[derive(Default)]
struct Native {
    calls: AtomicUsize,
    queries: Mutex<Vec<String>>,
    hold: std::sync::atomic::AtomicBool,
    entered: Notify,
    release: Notify,
}
async fn native(
    State(state): State<Arc<Native>>,
    request: Request<Body>,
) -> axum::response::Response {
    assert_eq!(request.uri().path(), "/callback/owned-token");
    state.calls.fetch_add(1, Ordering::SeqCst);
    state
        .queries
        .lock()
        .unwrap()
        .push(request.uri().query().unwrap_or("").into());
    state.entered.notify_one();
    if state.hold.load(Ordering::SeqCst) {
        state.release.notified().await;
    }
    "native callback received".into_response()
}
async fn fixture() -> Result<(
    tempfile::TempDir,
    Arc<Workbench>,
    Arc<Native>,
    String,
    tokio::task::JoinHandle<std::io::Result<()>>,
)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir(&root)?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let target = format!("http://{}/callback/owned-token", listener.local_addr()?);
    let state = Arc::new(Native::default());
    let owned = state.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(native).with_state(owned)).await
    });
    Ok((temp, app, state, target, server))
}
fn seed(app: &Workbench, target: &str, operation: &str, revision: &str) -> Result<()> {
    let mut auth = url::Url::parse("https://provider.invalid/authorize")?;
    auth.query_pairs_mut()
        .append_pair("redirect_uri", target)
        .append_pair("state", "owned-state");
    app.store.put("connector","owned",json!({"id":"owned","revision":revision,"auth_mode":"oauth","transport":"http","url":"https://provider.invalid/mcp"}))?;
    app.store.put("connector_oauth","owned",json!({"id":"owned","connector_id":"owned","connector_revision":revision,"operation_id":operation,"status":"waiting","authorization_url":auth.as_str(),"created_at":codex_workbench::types::now(),"authorization_issued_at":codex_workbench::types::now()}))?;
    Ok(())
}
fn payload(operation: &str, revision: &str, query: &str) -> Value {
    json!({"operation_id":operation,"connector_revision":revision,"query":query})
}
async fn api(
    app: Arc<Workbench>,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value)> {
    let response = codex_workbench::api::router(app, "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", "127.0.0.1:8123")
                .header("content-type", "application/json")
                .body(Body::from(
                    body.map(|body| body.to_string()).unwrap_or_default(),
                ))?,
        )
        .await?;
    let status = response.status();
    Ok((
        status,
        serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await?)?,
    ))
}
const CALLBACK: &str = "/api/integrations/connectors/owned/oauth/callback";
#[tokio::test]
async fn native_callback_claim_is_fixed_scope_single_delivery_redacted_and_inspectable()
-> Result<()> {
    let (_temp, app, state, target, server) = fixture().await?;
    seed(&app, &target, "oauth-once", "revision-once")?;
    let body = payload(
        "oauth-once",
        "revision-once",
        "code=SECRET_CODE_MUST_NOT_PERSIST&state=owned-state",
    );
    let (status, receipt) = api(app.clone(), "POST", CALLBACK, Some(body.clone())).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["status"], "delivered");
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        state.queries.lock().unwrap()[0],
        body["query"].as_str().unwrap()
    );
    let (status, repeated) = api(
        app.clone(),
        "POST",
        CALLBACK,
        Some(payload(
            "oauth-once",
            "revision-once",
            "state=owned-state&code=SECRET_CODE_MUST_NOT_PERSIST",
        )),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(repeated["id"], receipt["id"]);
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    let (status, _) = api(
        app.clone(),
        "POST",
        CALLBACK,
        Some(payload(
            "oauth-once",
            "revision-once",
            "state=owned-state&code=DIFFERENT_CODE",
        )),
    )
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    let records = app.store.entities("connector_oauth_relay")?;
    assert_eq!(records.len(), 1);
    let serialized = serde_json::to_string(&records)?;
    assert!(!serialized.contains("SECRET_CODE_MUST_NOT_PERSIST"));
    assert!(!serialized.contains("owned-state"));
    assert!(!serialized.contains("query\":"));
    let (_, status) = api(
        app.clone(),
        "GET",
        "/api/integrations/connectors/owned/oauth",
        None,
    )
    .await?;
    assert!(status.get("authorization_url").is_none());
    assert_eq!(status["callback_relay"]["status"], "delivered");
    server.abort();
    Ok(())
}
#[tokio::test]
async fn invalid_state_revision_ttl_and_redirect_never_reach_native_callback() -> Result<()> {
    let (_temp, app, state, target, server) = fixture().await?;
    seed(&app, &target, "oauth-guard", "revision-guard")?;
    for query in [
        "code=secret&state=wrong",
        "state=owned-state&code=one&code=two",
        "state=owned-state&code=one&error=denied",
    ] {
        assert_eq!(
            api(
                app.clone(),
                "POST",
                CALLBACK,
                Some(payload("oauth-guard", "revision-guard", query))
            )
            .await?
            .0,
            StatusCode::BAD_REQUEST
        )
    }
    assert_eq!(
        api(
            app.clone(),
            "POST",
            CALLBACK,
            Some(payload(
                "oauth-guard",
                "revision-other",
                "state=owned-state&code=secret"
            ))
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut record = app.store.entity("connector_oauth", "owned")?.unwrap();
    record["authorization_issued_at"] =
        json!((chrono::Utc::now() - chrono::Duration::seconds(181)).to_rfc3339());
    app.store.put("connector_oauth", "owned", record)?;
    assert_eq!(
        api(
            app.clone(),
            "POST",
            CALLBACK,
            Some(payload(
                "oauth-guard",
                "revision-guard",
                "state=owned-state&code=secret"
            ))
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    seed(
        &app,
        &target.replace("/callback/owned-token", "/arbitrary-localhost-service"),
        "oauth-invalid",
        "revision-guard",
    )?;
    assert_eq!(
        api(
            app.clone(),
            "POST",
            CALLBACK,
            Some(payload(
                "oauth-invalid",
                "revision-guard",
                "state=owned-state&code=secret"
            ))
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(state.calls.load(Ordering::SeqCst), 0);
    assert!(app.store.entities("connector_oauth_relay")?.is_empty());
    server.abort();
    Ok(())
}
#[tokio::test]
async fn interrupted_or_cold_claims_are_unknown_and_can_never_replay_the_secret_callback()
-> Result<()> {
    let (_temp, app, state, target, server) = fixture().await?;
    seed(&app, &target, "oauth-lost", "revision-lost")?;
    state.hold.store(true, Ordering::SeqCst);
    let body = payload(
        "oauth-lost",
        "revision-lost",
        "state=owned-state&code=UNKNOWN_SECRET_CODE",
    );
    let owned = app.clone();
    let sent = body.clone();
    let request = tokio::spawn(async move { api(owned, "POST", CALLBACK, Some(sent)).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), state.entered.notified()).await?;
    request.abort();
    let _ = request.await;
    let (status, receipt) = api(app.clone(), "POST", CALLBACK, Some(body.clone())).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["status"], "unknown");
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    let mut cold = app.store.entities("connector_oauth_relay")?[0].clone();
    cold["id"] = json!("cold-claim");
    cold["status"] = json!("claimed");
    app.store
        .put("connector_oauth_relay", "cold-claim", cold.clone())?;
    app.store.put(
        "remote_oauth_callback",
        "cold-local",
        json!({"id":"cold-local","status":"claimed","query_digest":"digest-only"}),
    )?;
    let data = app.data.clone();
    let root = app.default_workspace.clone();
    drop(app);
    let reopened = Workbench::open(data, root)?;
    assert_eq!(
        reopened
            .store
            .entity("connector_oauth_relay", "cold-claim")?
            .unwrap()["status"],
        "unknown"
    );
    assert_eq!(
        reopened
            .store
            .entity("remote_oauth_callback", "cold-local")?
            .unwrap()["status"],
        "unknown"
    );
    assert_eq!(
        api(reopened, "POST", CALLBACK, Some(body)).await?.1["status"],
        "unknown"
    );
    assert_eq!(state.calls.load(Ordering::SeqCst), 1);
    state.release.notify_waiters();
    server.abort();
    Ok(())
}
