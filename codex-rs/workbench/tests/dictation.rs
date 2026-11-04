#![allow(clippy::unwrap_used)]
//! Real HTTP adapter and local provider; no microphone, live key or user data.
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, StatusCode},
    response::Response,
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{Workbench, types::RunRequest, workspace::project_roots};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Mutex, Notify};
use tower::ServiceExt;

#[derive(Default)]
struct Provider {
    requests: Mutex<Vec<(String, String, Vec<u8>)>>,
    hold: AtomicBool,
    started: Notify,
    release: Notify,
}

async fn transcribe(State(provider): State<Arc<Provider>>, request: Request<Body>) -> Response {
    let path = request.uri().path().to_owned();
    let key = request
        .headers()
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = to_bytes(request.into_body(), 14_000_000)
        .await
        .unwrap()
        .to_vec();
    provider.requests.lock().await.push((path, key, bytes));
    provider.started.notify_one();
    if provider.hold.load(Ordering::Relaxed) {
        provider.release.notified().await;
    }
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(json!({"text":"听写结果 中文"}).to_string()))
        .unwrap()
}

struct Fixture {
    temporary: tempfile::TempDir,
    app: Arc<Workbench>,
    provider: Arc<Provider>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.provider.release.notify_waiters();
        self.server.abort();
    }
}

async fn fixture() -> Result<Fixture> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("unchanged.txt"), "original fixture")?;
    let app = Workbench::open(temp.path().join("data"), root)?;
    let provider = Arc::new(Provider::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    app.model.lock().await.base_url = Some(format!("http://{}/v1", listener.local_addr()?));
    app.model.lock().await.api_key = "fixture-dictation-key".into();
    let router = Router::new()
        .route("/v1/audio/transcriptions", post(transcribe))
        .with_state(provider.clone());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(Fixture {
        temporary: temp,
        app,
        provider,
        server,
    })
}

async fn http(
    app: &Arc<Workbench>,
    method: &str,
    path: &str,
    body: Value,
) -> Result<(StatusCode, Value)> {
    let response = codex_workbench::api::router(app.clone(), "missing".into())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(if method == "GET" {
                    Body::empty()
                } else {
                    Body::from(body.to_string())
                })?,
        )
        .await?;
    let status = response.status();
    let value = serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await?)?;
    Ok((status, value))
}

async fn enable(app: &Arc<Workbench>) -> Result<()> {
    let (status, _) = http(
        app,
        "PUT",
        "/api/runtime/media-settings",
        json!({"transcription_enabled":true,"transcription_model":"fixture-transcribe"}),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    Ok(())
}

fn wav() -> Vec<u8> {
    let samples = 1600_u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + samples).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&8000_u32.to_le_bytes());
    out.extend_from_slice(&16000_u32.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&samples.to_le_bytes());
    out.resize(44 + samples as usize, 0);
    out
}

fn input(app: &Arc<Workbench>, id: &str) -> Result<Value> {
    let root = app.default_workspace.canonicalize()?;
    Ok(
        json!({"thread_id":null,"root":root,"expected_project_fingerprint":project_roots::fingerprint(app,"default",&root)?,"request_id":id,"confirmed":true,"data":STANDARD.encode(wav()),"mime_type":"audio/wav","duration_seconds":0.1}),
    )
}

const DICTATION: &str = "/api/runtime/projects/default/dev/dictation";
const MEDIA: &str = "/api/runtime/projects/default/dev/media";

#[tokio::test]
async fn threadless_dictation_uses_current_provider_without_chat_run_or_project_mutation()
-> Result<()> {
    let f = fixture().await?;
    enable(&f.app).await?;
    let body = input(&f.app, "dictation-once")?;
    let threads = f.app.store.entities("thread")?;
    let runs = f.app.store.runs(None)?;
    let (status, result) = http(&f.app, "POST", DICTATION, body.clone()).await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["kind"], "transcribe");
    assert_eq!(result["purpose"], "dictation");
    assert_eq!(result["thread"], "");
    assert_eq!(result["status"], "completed");
    assert_eq!(result["result"]["text"], "听写结果 中文");
    assert_eq!(f.app.store.entities("thread")?, threads);
    assert_eq!(f.app.store.runs(None)?, runs);
    assert_eq!(
        std::fs::read_to_string(f.app.default_workspace.join("unchanged.txt"))?,
        "original fixture"
    );
    assert_eq!(std::fs::read_dir(&f.app.default_workspace)?.count(), 1);
    assert!(!result.to_string().contains("fixture-dictation-key"));
    assert!(result.get("lease_token").is_none());
    let requests = f.provider.requests.lock().await.clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "/v1/audio/transcriptions");
    assert_eq!(requests[0].1, "Bearer fixture-dictation-key");
    assert!(
        String::from_utf8_lossy(&requests[0].2)
            .contains("name=\"file\"; filename=\"recording.wav\"")
    );
    drop(requests);
    let (_, replay) = http(&f.app, "POST", DICTATION, body.clone()).await?;
    assert_eq!(replay, result);
    assert_eq!(f.provider.requests.lock().await.len(), 1);
    let (_, list) = http(&f.app, "GET", MEDIA, json!({})).await?;
    assert_eq!(list["operations"].as_array().unwrap().len(), 1);
    assert!(list["operations"][0].get("result").is_none());
    let (_, read) = http(
        &f.app,
        "GET",
        &format!("{MEDIA}/{}", result["id"].as_str().unwrap()),
        json!({}),
    )
    .await?;
    assert_eq!(read, result);
    // The same request identifier cannot be reused for another audio operation.
    let mut changed = body;
    changed["duration_seconds"] = json!(0.2);
    assert_eq!(
        http(&f.app, "POST", DICTATION, changed).await?.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(f.provider.requests.lock().await.len(), 1);
    Ok(())
}

#[tokio::test]
async fn dictation_rejects_disabled_unreviewed_root_and_stale_grants_before_provider() -> Result<()>
{
    let f = fixture().await?;
    let body = input(&f.app, "rejected")?;
    assert_eq!(
        http(&f.app, "POST", DICTATION, body.clone()).await?.0,
        StatusCode::BAD_REQUEST
    );
    enable(&f.app).await?;
    for key in ["root", "expected_project_fingerprint", "confirmed"] {
        let mut missing = body.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert_eq!(
            http(&f.app, "POST", DICTATION, missing).await?.0,
            StatusCode::BAD_REQUEST,
            "missing {key}"
        );
    }
    let mut stale = body.clone();
    stale["expected_project_fingerprint"] = json!("0".repeat(64));
    assert_eq!(
        http(&f.app, "POST", DICTATION, stale).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut wrong_root = body.clone();
    wrong_root["root"] = json!(f.app.data);
    assert_eq!(
        http(&f.app, "POST", DICTATION, wrong_root).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut ordinary = body.clone();
    ordinary["dictation"] = json!(true);
    assert_eq!(
        http(&f.app, "POST", &format!("{MEDIA}/transcribe"), ordinary)
            .await?
            .0,
        StatusCode::BAD_REQUEST,
        "body flag must not bypass ordinary thread requirement"
    );
    let extra = f.temporary.path().join("extra");
    std::fs::create_dir(&extra)?;
    let mut project = f.app.store.entity("project", "default")?.unwrap();
    project["folders"] =
        json!([{"id":"primary","path":f.app.default_workspace},{"id":"extra","path":extra}]);
    project["primary_folder_id"] = json!("primary");
    f.app.store.put("project", "default", project)?;
    assert_eq!(
        http(&f.app, "POST", DICTATION, body).await?.0,
        StatusCode::BAD_REQUEST,
        "changed secondary grant must invalidate recorded scope"
    );
    assert!(f.provider.requests.lock().await.is_empty());
    assert!(f.app.store.entities("media_operation")?.is_empty());
    Ok(())
}

#[tokio::test]
async fn dictation_can_compose_during_a_run_but_ordinary_media_keeps_busy_gate() -> Result<()> {
    let f = fixture().await?;
    enable(&f.app).await?;
    f.app.store.put(
        "thread",
        "active-chat",
        json!({"id":"active-chat","workspace_id":"default"}),
    )?;
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":"active-chat","prompt":"held fixture","workspace":f.app.default_workspace,"workspace_source":f.app.default_workspace}),
    )?;
    let run = f.app.store.create_run(&request, None)?;
    let before = f.app.store.run(&run)?;
    let body = input(&f.app, "while-running")?;
    let (status, result) = http(&f.app, "POST", DICTATION, body.clone()).await?;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["result"]["text"], "听写结果 中文");
    let mut existing = body.clone();
    existing["thread_id"] = json!("active-chat");
    existing["request_id"] = json!("existing-thread");
    assert_eq!(
        http(&f.app, "POST", DICTATION, existing.clone()).await?.0,
        StatusCode::OK
    );
    existing["request_id"] = json!("ordinary-busy");
    let (status, error) = http(&f.app, "POST", &format!("{MEDIA}/transcribe"), existing).await?;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error["detail"].as_str().unwrap().contains("模型正在运行"));
    assert_eq!(f.provider.requests.lock().await.len(), 2);
    assert_eq!(f.app.store.run(&run)?, before);
    assert_eq!(f.app.store.runs(None)?.len(), 1);
    assert_eq!(f.app.store.entities("thread")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn cancelled_threadless_transcription_retains_unknown_receipt_and_never_reposts() -> Result<()>
{
    let f = fixture().await?;
    enable(&f.app).await?;
    f.provider.hold.store(true, Ordering::Relaxed);
    let body = input(&f.app, "cancelled-dictation")?;
    let app = f.app.clone();
    let request = body.clone();
    let running = tokio::spawn(async move { http(&app, "POST", DICTATION, request).await });
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        f.provider.started.notified(),
    )
    .await?;
    let (_, list) = http(&f.app, "GET", MEDIA, json!({})).await?;
    let id = list["operations"][0]["id"].as_str().unwrap();
    assert_eq!(list["operations"][0]["status"], "sent");
    assert_eq!(
        http(&f.app, "POST", &format!("{MEDIA}/{id}/cancel"), json!({}))
            .await?
            .0,
        StatusCode::OK
    );
    let (_, stopped) = tokio::time::timeout(std::time::Duration::from_secs(5), running).await???;
    assert_eq!(stopped["status"], "unknown");
    assert_eq!(stopped["outcome_unknown"], true);
    assert_eq!(
        http(&f.app, "POST", DICTATION, body).await?.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(f.provider.requests.lock().await.len(), 1);
    let (_, read) = http(&f.app, "GET", &format!("{MEDIA}/{id}"), json!({})).await?;
    assert_eq!(read["status"], "unknown");
    assert!(f.app.store.entities("thread")?.is_empty());
    Ok(())
}

#[tokio::test]
async fn dictation_lease_is_purpose_bound_and_exclusive_with_conversation_voice() -> Result<()> {
    let f = fixture().await?;
    let body = input(&f.app, "lease-context")?;
    let acquire = json!({"action":"acquire","instance_id":"dictation-window","purpose":"dictation","project_id":"default","thread_id":null,"root":body["root"],"expected_project_fingerprint":body["expected_project_fingerprint"]});
    let path = "/api/runtime/voice-lease";
    let mut missing = acquire.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("expected_project_fingerprint");
    assert_eq!(
        http(&f.app, "POST", path, missing).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut old_voice = acquire.clone();
    old_voice.as_object_mut().unwrap().remove("purpose");
    assert_eq!(
        http(&f.app, "POST", path, old_voice).await?.0,
        StatusCode::BAD_REQUEST
    );
    let (status, granted) = http(&f.app, "POST", path, acquire.clone()).await?;
    assert_eq!(status, StatusCode::OK, "{granted}");
    assert_eq!(granted["acquired"], true);
    let lease = &granted["lease"];
    assert_eq!(lease["thread_id"], "");
    assert_eq!(lease["purpose"], "dictation");
    assert!(lease["lease_token"].is_string());
    let (_, public) = http(&f.app, "GET", path, json!({})).await?;
    assert!(public["lease"].get("lease_token").is_none());
    f.app.store.put(
        "thread",
        "voice-chat",
        json!({"id":"voice-chat","workspace_id":"default"}),
    )?;
    let conversation = json!({"action":"acquire","instance_id":"voice-window","project_id":"default","thread_id":"voice-chat","root":body["root"]});
    assert_eq!(
        http(&f.app, "POST", path, conversation.clone()).await?.1["acquired"],
        false
    );
    let mut transfer = lease.clone();
    transfer["action"] = json!("transfer");
    transfer["reviewed"] = json!(true);
    transfer["thread_id"] = json!("voice-chat");
    assert_eq!(
        http(&f.app, "POST", path, transfer.clone()).await?.0,
        StatusCode::BAD_REQUEST
    );
    transfer["purpose"] = json!("voice");
    assert_eq!(
        http(&f.app, "POST", path, transfer).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut verify = lease.clone();
    verify["action"] = json!("verify");
    assert_eq!(
        http(&f.app, "POST", path, verify.clone()).await?.0,
        StatusCode::OK
    );
    verify["lease_token"] = json!("wrong-token");
    assert_eq!(
        http(&f.app, "POST", path, verify).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut expired = lease.clone();
    expired["expires_at"] = json!("2000-01-01T00:00:00Z");
    f.app.store.put("voice_lease", "current", expired)?;
    assert_eq!(
        http(&f.app, "POST", path, conversation.clone()).await?.1["acquired"],
        false
    );
    let mut release = lease.clone();
    release["action"] = json!("release");
    assert_eq!(
        http(&f.app, "POST", path, release.clone()).await?.0,
        StatusCode::OK
    );
    let (_, voice) = http(&f.app, "POST", path, conversation).await?;
    assert_eq!(voice["acquired"], true);
    assert_eq!(voice["lease"]["purpose"], "voice");
    assert_ne!(voice["lease"]["generation"], lease["generation"]);
    assert_eq!(
        http(&f.app, "POST", path, acquire).await?.1["acquired"],
        false
    );
    assert_eq!(
        http(&f.app, "POST", path, release).await?.0,
        StatusCode::BAD_REQUEST
    );
    let mut voice_transfer = voice["lease"].clone();
    voice_transfer["action"] = json!("transfer");
    voice_transfer["reviewed"] = json!(true);
    voice_transfer["thread_id"] = json!("");
    assert_eq!(
        http(&f.app, "POST", path, voice_transfer).await?.0,
        StatusCode::BAD_REQUEST
    );
    assert!(f.provider.requests.lock().await.is_empty());
    Ok(())
}
