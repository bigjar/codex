#![allow(clippy::unwrap_used)]
use anyhow::Result;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::Request,
    response::Response,
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_workbench::{Workbench, attachments, media, types::RunRequest, workspace::Scope};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, Notify};

#[derive(Default)]
struct Service {
    requests: Mutex<Vec<(String, String, Vec<u8>)>>,
    release: Notify,
}

#[test]
fn cold_sent_media_is_unknown_without_resending_and_completed_evidence_is_preserved() -> Result<()>
{
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    std::fs::create_dir(&root)?;
    let data = temp.path().join("data");
    let app = Workbench::open(data.clone(), root.clone())?;
    app.store.put(
        "media_operation",
        "cold",
        json!({"id":"cold","status":"sent","request_id":"original"}),
    )?;
    let done = json!({"id":"done","status":"completed","result":{"fixture":true}});
    app.store.put("media_operation", "done", done.clone())?;
    drop(app);
    let app = Workbench::open(data, root)?;
    let cold = app.store.entity("media_operation", "cold")?.unwrap();
    assert_eq!(cold["status"], "unknown");
    assert_eq!(cold["outcome_unknown"], true);
    assert_eq!(cold["request_id"], "original");
    assert_eq!(app.store.entity("media_operation", "done")?.unwrap(), done);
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
fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}
async fn remote(State(service): State<Arc<Service>>, request: Request<Body>) -> Response {
    let path = request.uri().path().to_owned();
    let key = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    if path.ends_with("realtime/calls") {
        assert!(request.headers().get("openai-beta").is_none());
    }
    let bytes = to_bytes(request.into_body(), 14_000_000)
        .await
        .unwrap()
        .to_vec();
    service
        .requests
        .lock()
        .await
        .push((path.clone(), key, bytes.clone()));
    if path.ends_with("realtime/calls") {
        return Response::builder()
            .header("content-type", "application/sdp")
            .body(Body::from("v=0\r\nfixture-answer"))
            .unwrap();
    }
    if path.ends_with("speech") {
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        if value["input"] == "HOLD" {
            service.release.notified().await;
        }
        return Response::builder()
            .header("content-type", "audio/wav")
            .body(Body::from(wav()))
            .unwrap();
    }
    let value = if path.ends_with("transcriptions") {
        json!({"text":"合成音频转写 中文","usage":{"seconds":0.1}})
    } else {
        if path.ends_with("generations")
            && serde_json::from_slice::<Value>(&bytes).unwrap()["prompt"] == "HOLD"
        {
            service.release.notified().await;
        }
        json!({"data":[{"b64_json":STANDARD.encode(png())}],"usage":{"input_tokens":5,"output_tokens":7,"total_tokens":12}})
    };
    Response::builder()
        .header("content-type", "application/json")
        .body(Body::from(value.to_string()))
        .unwrap()
}
async fn fixture() -> Result<(
    tempfile::TempDir,
    Arc<Workbench>,
    Scope,
    Arc<Service>,
    tokio::task::JoinHandle<()>,
)> {
    let temporary = tempfile::tempdir()?;
    std::fs::create_dir(temporary.path().join("root"))?;
    let app = Workbench::open(temporary.path().join("data"), temporary.path().join("root"))?;
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":"media-chat","prompt":"fixture","workspace":app.default_workspace,"workspace_source":app.default_workspace}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    app.store.finish(&rid, "completed", "fixture")?;
    app.store.put(
        "thread",
        "media-chat",
        json!({"id":"media-chat","workspace_id":"default"}),
    )?;
    let scope = Scope::resolve(&app, "default", "media-chat")?;
    let service = Arc::new(Service::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let router = Router::new()
        .route("/v1/{*path}", post(remote))
        .with_state(service.clone());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    {
        let mut model = app.model.lock().await;
        model.base_url = Some(base);
        model.api_key = "fixture-main-key".into();
        model.model = "fixture-chat".into();
    }
    Ok((temporary, app, scope, service, task))
}
fn enabled() -> Value {
    json!({"transcription_enabled":true,"speech_enabled":true,"image_generation_enabled":true,"image_edit_enabled":true,"transcription_model":"fixture-transcribe","speech_model":"fixture-speech","image_model":"fixture-image","voice":"fixture-voice"})
}
fn request(scope: &Scope, id: &str) -> Value {
    json!({"root":scope.root,"request_id":id,"confirmed":true})
}
#[tokio::test]
async fn explicit_capabilities_multipart_scoped_results_idempotence_and_credentials() -> Result<()>
{
    let (_t, app, scope, service, task) = fixture().await?;
    let mut body = request(&scope, "audio-once");
    body["data"] = json!(STANDARD.encode(wav()));
    body["mime_type"] = json!("audio/wav");
    body["duration_seconds"] = json!(0.1);
    assert!(
        media::handle(&app, "POST", &scope, &["transcribe"], &body)
            .await
            .is_err()
    );
    assert!(service.requests.lock().await.is_empty());
    let settings = media::settings(&app, "PUT", &enabled()).await?;
    assert_eq!(settings["speech_enabled"], true);
    assert!(settings.get("api_key").is_none());
    let mut unconfirmed = body.clone();
    unconfirmed["confirmed"] = json!(false);
    assert!(
        media::handle(&app, "POST", &scope, &["transcribe"], &unconfirmed)
            .await
            .is_err()
    );
    let transcribed = media::handle(&app, "POST", &scope, &["transcribe"], &body).await?;
    assert_eq!(transcribed["status"], "completed");
    assert_eq!(transcribed["result"]["text"], "合成音频转写 中文");
    assert_eq!(
        media::handle(&app, "POST", &scope, &["transcribe"], &body).await?,
        transcribed
    );
    assert_eq!(service.requests.lock().await.len(), 1);
    {
        let requests = service.requests.lock().await;
        assert_eq!(requests[0].1, "Bearer fixture-main-key");
        assert!(
            String::from_utf8_lossy(&requests[0].2)
                .contains("name=\"file\"; filename=\"recording.wav\"")
        );
        assert!(requests[0].2.windows(4).any(|v| v == b"RIFF"));
    }
    let mut wrong = body.clone();
    wrong["duration_seconds"] = json!(2);
    assert!(
        media::handle(&app, "POST", &scope, &["transcribe"], &wrong)
            .await
            .is_err()
    );
    let mut speech = request(&scope, "speech-once");
    speech["text"] = json!("fixture speech");
    let audio = media::handle(&app, "POST", &scope, &["speech"], &speech).await?;
    assert_eq!(audio["status"], "completed");
    assert_eq!(
        STANDARD.decode(audio["result"]["data"].as_str().unwrap())?,
        wav()
    );
    let foreign = Scope {
        thread: "foreign".into(),
        ..scope.clone()
    };
    assert!(
        media::handle(
            &app,
            "GET",
            &foreign,
            &[audio["id"].as_str().unwrap()],
            &json!({})
        )
        .await
        .is_err()
    );
    let mut generation = request(&scope, "image-once");
    generation["prompt"] = json!("synthetic fixture pixels");
    let generated = media::handle(&app, "POST", &scope, &["generate"], &generation).await?;
    assert_eq!(generated["status"], "completed");
    let attachment = generated["result"]["attachment"]["id"].as_str().unwrap();
    assert!(
        attachments::preview(&app, &scope, attachment)?["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    let mut edit = request(&scope, "edit-once");
    edit["prompt"] = json!("fixture edit");
    edit["attachment_id"] = json!(attachment);
    let edited = media::handle(&app, "POST", &scope, &["edit"], &edit).await?;
    assert_eq!(edited["status"], "completed");
    let explicit = app.model.lock().await.base_url.clone().unwrap();
    let mut config = enabled();
    config["base_url"] = json!(explicit);
    media::settings(&app, "PUT", &config).await?;
    let mut no_forward = request(&scope, "own-endpoint");
    no_forward["text"] = json!("own endpoint has no inherited key");
    let own = media::handle(&app, "POST", &scope, &["speech"], &no_forward).await?;
    assert_eq!(own["status"], "completed");
    assert_eq!(service.requests.lock().await.last().unwrap().1, "");
    std::fs::write(
        app.data
            .join("media")
            .join(format!("{}.wav", audio["id"].as_str().unwrap())),
        b"tampered",
    )?;
    assert!(
        media::handle(
            &app,
            "GET",
            &scope,
            &[audio["id"].as_str().unwrap()],
            &json!({})
        )
        .await
        .is_err()
    );
    task.abort();
    Ok(())
}
#[tokio::test]
async fn cancellation_and_cold_unknown_never_replay_or_cancel_another_request() -> Result<()> {
    let (_t, app, scope, service, task) = fixture().await?;
    media::settings(&app, "PUT", &enabled()).await?;
    let mut body = request(&scope, "hold-once");
    body["text"] = json!("HOLD");
    let a = app.clone();
    let s = scope.clone();
    let b = body.clone();
    let operation =
        tokio::spawn(async move { media::handle(&a, "POST", &s, &["speech"], &b).await });
    for _ in 0..100 {
        if !service.requests.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pending =
        media::handle(&app, "GET", &scope, &[], &json!({})).await?["operations"][0].clone();
    assert_eq!(pending["status"], "sent");
    assert!(media::settings(&app, "PUT", &enabled()).await.is_err());
    let mut concurrent = request(&scope, "concurrent");
    concurrent["text"] = json!("another");
    assert!(
        media::handle(&app, "POST", &scope, &["speech"], &concurrent)
            .await
            .is_err()
    );
    app.store.put("media_operation","old-sent",json!({"id":"old-sent","project":scope.project,"thread":scope.thread,"root":scope.root,"kind":"speech","status":"sent"}))?;
    assert!(
        media::handle(&app, "POST", &scope, &["old-sent", "cancel"], &json!({}))
            .await
            .is_err(),
        "a stale receipt must not cancel the currently active request"
    );
    media::handle(
        &app,
        "POST",
        &scope,
        &[pending["id"].as_str().unwrap(), "cancel"],
        &json!({}),
    )
    .await?;
    let closed = operation.await??;
    assert_eq!(closed["status"], "unknown");
    assert_eq!(closed["outcome_unknown"], true);
    assert!(
        media::handle(&app, "POST", &scope, &["speech"], &body)
            .await
            .is_err()
    );
    assert_eq!(service.requests.lock().await.len(), 1);
    let restart = Workbench::open(app.data.clone(), app.default_workspace.clone())?;
    assert!(
        media::handle(&restart, "POST", &scope, &["speech"], &body)
            .await
            .is_err()
    );
    assert_eq!(service.requests.lock().await.len(), 1);
    service.release.notify_waiters();
    task.abort();
    Ok(())
}

async fn tool_context(
    app: Arc<Workbench>,
    scope: &Scope,
    ptc: bool,
    budget: Option<u64>,
) -> Result<Arc<codex_workbench::runtime::RunContext>> {
    use codex_workbench::{
        policy::Progress,
        runtime::{Budget, RunContext},
    };
    use std::collections::{HashMap, HashSet};
    let request: RunRequest = serde_json::from_value(
        json!({"thread_id":scope.thread,"prompt":"image tool fixture","workspace":scope.root,"workspace_source":scope.root,"permission_mode":"workspace-write","execution_mode":if ptc{"ptc"}else{"native"},"budget_seconds":30,"budget_tokens":budget}),
    )?;
    let rid = app.store.create_run(&request, None)?;
    let mut model = app.model.lock().await.clone();
    model.supports_images = true;
    let cancel = tokio_util::sync::CancellationToken::new();
    Ok(Arc::new(RunContext {
        #[cfg(feature = "app-server")]
        control: Mutex::new(None),
        app,
        rid,
        agent_id: None,
        request,
        root: scope.root.clone(),
        cancel: cancel.child_token(),
        run_cancel: cancel,
        started: std::time::Instant::now(),
        progress: Arc::new(Mutex::new(Progress::default())),
        observed: Arc::new(Mutex::new(HashMap::new())),
        mutations: Arc::new(Mutex::new(())),
        grants: Arc::new(Mutex::new(HashSet::new())),
        criteria: Arc::new(Mutex::new(Vec::new())),
        budget: Arc::new(std::sync::Mutex::new(Budget {
            limit: budget,
            ..Budget::default()
        })),
        limit_reason: Arc::new(Mutex::new(None)),
        used_tokens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        capabilities: json!({"tools":[]}),
        model,
    }))
}
async fn approval(ctx: &codex_workbench::runtime::RunContext, approved: bool) -> Result<()> {
    for _ in 0..500 {
        if let Some(record) = ctx
            .app
            .store
            .entities("interaction")?
            .into_iter()
            .find(|record| record["run_id"] == ctx.rid && record["status"] == "pending")
        {
            ctx.app
                .runtime
                .interactions
                .lock()
                .await
                .remove(record["id"].as_str().unwrap())
                .unwrap()
                .send(json!({"approved":approved}))
                .unwrap();
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    anyhow::bail!("imagegen approval missing")
}
#[tokio::test]
async fn imagegen_native_and_ptc_require_approval_and_deliver_typed_png_and_budget() -> Result<()> {
    use codex_workbench::{browser_media, tools};
    for ptc in [false, true] {
        let (_temporary, app, scope, service, task) = fixture().await?;
        let ctx = tool_context(app.clone(), &scope, ptc, Some(20000)).await?;
        assert!(
            !tools::catalog(&ctx)
                .await?
                .iter()
                .any(|tool| tool["name"] == "imagegen")
        );
        media::settings(&app, "PUT", &enabled()).await?;
        assert!(
            tools::catalog(&ctx)
                .await?
                .iter()
                .any(|tool| tool["name"] == "imagegen")
        );
        let child = ctx.for_agent("child-fixture".into(), ctx.cancel.child_token());
        assert!(
            !tools::catalog(&child)
                .await?
                .iter()
                .any(|tool| tool["name"] == "imagegen")
        );
        let invoke = |call: &'static str| {
            let ctx = ctx.clone();
            tokio::spawn(async move {
                if ptc {
                    tools::dispatch(ctx,"run_code",json!({"code":"result = call_tool('imagegen', {'action':'generate','prompt':'synthetic fixture'})"}),call,None).await
                } else {
                    tools::dispatch(
                        ctx,
                        "imagegen",
                        json!({"action":"generate","prompt":"synthetic fixture"}),
                        call,
                        None,
                    )
                    .await
                }
            })
        };
        let denied = invoke("image-denied");
        approval(&ctx, false).await?;
        let output = denied.await??;
        assert_eq!(output["ok"], false);
        assert!(service.requests.lock().await.is_empty());
        assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
        let accepted = invoke("image-accepted");
        approval(&ctx, true).await?;
        let output = accepted.await??;
        assert_eq!(output["ok"], true, "{output}");
        let images = browser_media::images(&ctx, &output)?;
        assert_eq!(images.len(), 1);
        assert_eq!(
            STANDARD.decode(images[0].strip_prefix("data:image/png;base64,").unwrap())?,
            png()
        );
        assert_eq!(service.requests.lock().await.len(), 1);
        assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
        assert_eq!(ctx.budget.lock().unwrap().used, 12);
        if !ptc {
            let attachment = output["result"]["attachment"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let clone = ctx.clone();
            let edited = tokio::spawn(async move {
                tools::dispatch(
                    clone,
                    "imagegen",
                    json!({"action":"edit","prompt":"fixture edit","attachment_id":attachment}),
                    "image-edit",
                    None,
                )
                .await
            });
            approval(&ctx, true).await?;
            let output = edited.await??;
            assert_eq!(output["ok"], true, "{output}");
            assert_eq!(browser_media::images(&ctx, &output)?.len(), 1);
            let requests = service.requests.lock().await;
            assert_eq!(requests.len(), 2);
            assert!(requests[1].0.ends_with("/images/edits"));
            assert!(
                requests[1]
                    .2
                    .windows(png().len())
                    .any(|bytes| bytes == png())
            );
            assert_eq!(ctx.budget.lock().unwrap().used, 24);
        }
        let projected = tools::model_projection(&ctx.rid, "image-accepted", &output);
        assert!(projected.to_string().contains("attachment"));
        assert!(!projected.to_string().contains(&STANDARD.encode(png())));
        assert!(
            app.store
                .calls(&ctx.rid)?
                .iter()
                .any(|call| call["name"] == "imagegen" && call["phase"] == "finished")
        );
        task.abort();
    }
    Ok(())
}
#[tokio::test]
async fn imagegen_root_cancellation_preserves_unknown_receipt_without_replay() -> Result<()> {
    use codex_workbench::tools;
    let (_temporary, app, scope, service, task) = fixture().await?;
    media::settings(&app, "PUT", &enabled()).await?;
    let ctx = tool_context(app.clone(), &scope, false, Some(20000)).await?;
    let clone = ctx.clone();
    let pending = tokio::spawn(async move {
        tools::dispatch(
            clone,
            "imagegen",
            json!({"action":"generate","prompt":"HOLD"}),
            "image-cancel",
            None,
        )
        .await
    });
    approval(&ctx, true).await?;
    for _ in 0..100 {
        if !service.requests.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.requests.lock().await.len(), 1);
    ctx.cancel.cancel();
    let output = tokio::time::timeout(Duration::from_secs(3), pending).await???;
    assert_eq!(output["ok"], false, "{output}");
    assert_eq!(output["outcome_unknown"], true, "{output}");
    assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
    assert!(ctx.budget.lock().unwrap().used >= 8192);
    let receipts = media::handle(&app, "GET", &scope, &[], &json!({})).await?;
    assert!(
        receipts["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["status"] == "unknown")
    );
    service.release.notify_waiters();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(service.requests.lock().await.len(), 1);
    task.abort();
    Ok(())
}
#[tokio::test]
async fn imagegen_budget_exhaustion_and_revocation_prevent_provider_calls() -> Result<()> {
    use codex_workbench::tools;
    for revoke in [false, true] {
        let (_temporary, app, scope, service, task) = fixture().await?;
        media::settings(&app, "PUT", &enabled()).await?;
        let ctx = tool_context(
            app.clone(),
            &scope,
            false,
            Some(if revoke { 20000 } else { 1000 }),
        )
        .await?;
        let clone = ctx.clone();
        let pending = tokio::spawn(async move {
            tools::dispatch(
                clone,
                "imagegen",
                json!({"action":"generate","prompt":"fixture"}),
                "bounded-image",
                None,
            )
            .await
        });
        for _ in 0..100 {
            if !app.runtime.interactions.lock().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if revoke {
            media::settings(&app, "PUT", &json!({})).await?;
        }
        approval(&ctx, true).await?;
        let result = pending.await??;
        assert_eq!(result["ok"], false);
        assert_eq!(result["outcome_unknown"], false);
        assert!(service.requests.lock().await.is_empty());
        assert_eq!(ctx.budget.lock().unwrap().reserved, 0);
        task.abort();
    }
    Ok(())
}

#[tokio::test]
async fn realtime_ga_sdp_exchange_keeps_credentials_server_side_and_never_replays_post()
-> Result<()> {
    let (_temp, app, scope, service, server) = fixture().await?;
    let mut config = enabled();
    config["realtime_enabled"] = json!(true);
    config["realtime_model"] = json!("fixture-realtime");
    config["realtime_max_seconds"] = json!(30);
    media::settings(&app, "PUT", &config).await?;
    let mut body = json!({"root":scope.root,"request_id":"rtc-once","sdp":"v=0\r\nfixture-offer","confirmed":true,"session":{"tools":[{"name":"must-not-forward"}]}});
    let receipt = media::handle(&app, "POST", &scope, &["realtime"], &body).await?;
    assert_eq!(receipt["status"], "completed");
    assert_eq!(receipt["result"]["sdp"], "v=0\r\nfixture-answer");
    assert_eq!(receipt["result"]["max_seconds"], 30);
    assert_eq!(receipt["result"]["usage_unverified"], true);
    assert!(!receipt.to_string().contains("fixture-main-key"));
    {
        let requests = service.requests.lock().await;
        assert_eq!(requests.len(), 1);
        assert!(requests[0].0.ends_with("/realtime/calls"));
        assert_eq!(requests[0].1, "Bearer fixture-main-key");
        let multipart = String::from_utf8_lossy(&requests[0].2);
        assert!(multipart.contains("name=\"sdp\""));
        assert!(multipart.contains("\"type\":\"realtime\""));
        assert!(multipart.contains("\"output\""));
        assert!(multipart.contains("\"run_task\""));
        for name in [
            "list_projects",
            "list_tasks",
            "read_task",
            "create_task",
            "followup_task",
            "switch_voice",
        ] {
            assert!(multipart.contains(name));
        }
        assert!(!multipart.contains("must-not-forward"));
    }
    let cached = media::handle(&app, "POST", &scope, &["realtime"], &body).await?;
    assert_eq!(cached["id"], receipt["id"]);
    assert_eq!(service.requests.lock().await.len(), 1);
    body["sdp"] = json!("v=0\r\ndifferent-offer");
    assert!(
        media::handle(&app, "POST", &scope, &["realtime"], &body)
            .await
            .is_err()
    );
    assert_eq!(service.requests.lock().await.len(), 1);
    config["realtime_max_seconds"] = json!(901);
    assert!(media::settings(&app, "PUT", &config).await.is_err());
    server.abort();
    Ok(())
}

#[tokio::test]
async fn host_voice_lease_excludes_other_windows_and_expiry_or_restart_never_steals_a_live_microphone()
-> Result<()> {
    let (_temp, app, scope, service, server) = fixture().await?;
    let request = |instance: &str| json!({"action":"acquire","instance_id":instance,"project_id":scope.project,"thread_id":scope.thread,"root":scope.root});
    let first = media::voice_lease::handle(&app, "POST", &request("window-a")).await?;
    assert_eq!(first["acquired"], true);
    let token = first["lease"]["lease_token"].as_str().unwrap().to_string();
    let view = media::voice_lease::handle(&app, "GET", &json!({})).await?;
    assert!(!view.to_string().contains(&token));
    let second = media::voice_lease::handle(&app, "POST", &request("window-b")).await?;
    assert_eq!(second["acquired"], false);
    assert!(!second.to_string().contains(&token));
    let target = "voice-other";
    app.store.put("thread",target,json!({"id":target,"workspace_id":scope.project,"isolation":"shared","title":"Second voice target"}))?;
    let mut transfer = first["lease"].clone();
    transfer["action"] = json!("transfer");
    transfer["thread_id"] = json!(target);
    transfer["reviewed"] = json!(false);
    assert!(
        media::voice_lease::handle(&app, "POST", &transfer)
            .await
            .is_err()
    );
    transfer["reviewed"] = json!(true);
    let moved = media::voice_lease::handle(&app, "POST", &transfer).await?;
    assert_eq!(moved["lease"]["thread_id"], target);
    assert_eq!(moved["lease"]["generation"], first["lease"]["generation"]);
    assert!(moved["lease"]["lease_token"].is_null());
    let mut recover = first["lease"].clone();
    recover["action"] = json!("recovery");
    recover["recovery"] = json!({"text":"portable voice draft","requestId":"recovery-1","status":"transcribed","at":0});
    assert!(
        media::voice_lease::handle(&app, "POST", &recover)
            .await
            .is_err(),
        "delayed old-scope recovery must not follow a same-generation transfer"
    );
    recover["thread_id"] = json!(target);
    media::voice_lease::handle(&app, "POST", &recover).await?;
    let read = |thread: &str| json!({"action":"recovery-read","project_id":scope.project,"thread_id":thread});
    assert!(
        media::voice_lease::handle(&app, "POST", &read(&scope.thread)).await?["recovery"].is_null()
    );
    assert_eq!(
        media::voice_lease::handle(&app, "POST", &read(target)).await?["recovery"]["text"],
        "portable voice draft"
    );
    transfer["thread_id"] = json!(scope.thread);
    media::voice_lease::handle(&app, "POST", &transfer).await?;
    let mut stale = first["lease"].clone();
    stale["expires_at"] = json!("2000-01-01T00:00:00Z");
    app.store.put("voice_lease", "current", stale)?;
    assert_eq!(
        media::voice_lease::handle(&app, "GET", &json!({})).await?["lease"]["status"],
        "expired"
    );
    assert_eq!(
        media::voice_lease::handle(&app, "POST", &request("window-b")).await?["acquired"],
        false
    );
    let mut wrong = first["lease"].clone();
    wrong["action"] = json!("release");
    wrong["generation"] = json!("other");
    assert!(
        media::voice_lease::handle(&app, "POST", &wrong)
            .await
            .is_err()
    );
    let mut release = first["lease"].clone();
    release["action"] = json!("release");
    media::voice_lease::handle(&app, "POST", &release).await?;
    let next = media::voice_lease::handle(&app, "POST", &request("window-b")).await?;
    assert_eq!(next["acquired"], true);
    assert_ne!(next["lease"]["generation"], first["lease"]["generation"]);
    assert!(
        media::voice_lease::handle(&app, "POST", &release)
            .await
            .is_err()
    );
    let mut cold = next["lease"].clone();
    cold["epoch"] = json!("old-host-epoch");
    app.store.put("voice_lease", "current", cold)?;
    assert_eq!(
        media::voice_lease::handle(&app, "GET", &json!({})).await?["lease"]["status"],
        "unknown"
    );
    assert_eq!(
        media::voice_lease::handle(&app, "POST", &request("window-c")).await?["acquired"],
        false
    );
    let mut resolve = json!({"action":"resolve","generation":next["lease"]["generation"],"reviewed":false,"note":"已关闭并核对所有原语音窗口与麦克风设备"});
    assert!(
        media::voice_lease::handle(&app, "POST", &resolve)
            .await
            .is_err()
    );
    resolve["reviewed"] = json!(true);
    media::voice_lease::handle(&app, "POST", &resolve).await?;
    assert_eq!(
        media::voice_lease::handle(&app, "POST", &request("window-c")).await?["acquired"],
        true
    );
    assert!(
        service.requests.lock().await.is_empty(),
        "lease control never calls a paid provider"
    );
    server.abort();
    Ok(())
}
