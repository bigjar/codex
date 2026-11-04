#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    future::IntoFuture,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};
struct Model {
    seen: tokio::sync::Mutex<Vec<Value>>,
    release: tokio::sync::Notify,
    released: AtomicBool,
    responses: bool,
    ptc: bool,
}
async fn model(State(s): State<Arc<Model>>, Json(request): Json<Value>) -> Response {
    let round = {
        let mut seen = s.seen.lock().await;
        let round = seen.len();
        seen.push(request.clone());
        round
    };
    if round == 0 {
        let notified = s.release.notified();
        if !s.released.load(Ordering::SeqCst) {
            notified.await;
        }
    }
    let tool = round == 0;
    let name = if s.ptc { "wb_run_code" } else { "wb_read_file" };
    let args = if s.ptc {
        json!({"code":"result = call_tool('read_file', {'path':'sample.txt'})"})
    } else {
        json!({"path":"sample.txt"})
    };
    if !s.responses {
        return Json(json!({"id":format!("chat-{round}"),"choices":[{"index":0,"message":if tool{json!({"role":"assistant","tool_calls":[{"id":"read","type":"function","function":{"name":name,"arguments":args.to_string()}}]})}else{json!({"role":"assistant","content":"ATTACH_DONE"})},"finish_reason":if tool{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}})).into_response();
    }
    let id = format!("response-{round}");
    let item = if tool {
        json!({"id":"fc-read","call_id":"read","type":"function_call","name":name,"arguments":args.to_string(),"status":"completed"})
    } else {
        json!({"id":format!("msg-{round}"),"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":"ATTACH_DONE","annotations":[]}]})
    };
    let events = [
        json!({"type":"response.created","response":{"id":id,"status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.added","output_index":0,"item":item}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":id,"status":"completed","output":[item],"usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}}),
    ];
    (
        [("content-type", "text/event-stream")],
        events
            .iter()
            .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
            .collect::<String>(),
    )
        .into_response()
}
async fn api(
    c: &reqwest::Client,
    base: &str,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Value> {
    let r = c
        .request(method.parse()?, format!("{base}/api/{path}"))
        .json(&body)
        .send()
        .await?;
    let status = r.status();
    let v = r.json::<Value>().await?;
    ensure!(status.is_success(), "{status}: {v}");
    Ok(v)
}
async fn wait_run(c: &reqwest::Client, base: &str, rid: &str) -> Result<Value> {
    for _ in 0..500 {
        let v = api(c, base, "GET", &format!("runs/{rid}"), Value::Null).await?;
        if !matches!(v["status"].as_str(), Some("running" | "waiting")) {
            return Ok(v);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("run did not finish")
}
async fn scenario(responses: bool) -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("root");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("sample.txt"), "fixture")?;
    std::fs::write(root.join("context.txt"), "SNAPSHOT_INITIAL_中文")?;
    let state = Arc::new(Model {
        seen: tokio::sync::Mutex::new(Vec::new()),
        release: tokio::sync::Notify::new(),
        released: AtomicBool::new(false),
        responses,
        ptc: responses,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_url = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .route("/v1/responses", post(model))
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let mut host = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(t.path().join("data"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
        .await??
        .unwrap();
    let base = line.split('：').nth(1).unwrap();
    let c = reqwest::Client::new();
    api(&c,base,"PUT","model-settings",json!({"provider":"fixture","model":"fixture","protocol":if responses{"responses"}else{"chat"},"base_url":format!("{model_url}/v1"),"supports_images":true,"context_tokens":64000,"output_tokens":8192})).await?;
    let dev = "runtime/projects/default/dev";
    let text = api(
        &c,
        base,
        "POST",
        &format!("{dev}/attachments"),
        json!({"paths":["context.txt"]}),
    )
    .await?["attachments"][0]
        .clone();
    let mut data = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut data, image::ImageFormat::Png)?;
    let data = STANDARD.encode(data.into_inner());
    let image = api(
        &c,
        base,
        "POST",
        &format!("{dev}/attachments"),
        json!({"files":[{"name":"pixel.png","data":data}]}),
    )
    .await?["attachments"][0]
        .clone();
    let initial = json!([{"id":text["id"]},{"id":image["id"]}]);
    std::fs::write(root.join("context.txt"), "SOURCE_CHANGED")?;
    let request = json!({"prompt":if responses{""}else{"ATTACH_INITIAL"},"thread_id":"attachments","permission_mode":"read-only","execution_mode":if responses{"ptc"}else{"native"},"client_request_id":"initial","attachments":initial});
    let start = c
        .post(format!("{base}/api/runs/stream"))
        .json(&request)
        .send()
        .await?;
    ensure!(start.status().is_success(), "{}", start.text().await?);
    let rid = start.headers()["x-workbench-run-id"].to_str()?.to_string();
    let retry = c
        .post(format!("{base}/api/runs/stream"))
        .json(&request)
        .send()
        .await?;
    assert_eq!(retry.headers()["x-workbench-run-id"], rid);
    for _ in 0..500 {
        if !state.seen.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!state.seen.lock().await.is_empty());
    let follow=api(&c,base,"POST",&format!("{dev}/attachments"),json!({"thread_id":"attachments","files":[{"name":"steer.txt","data":STANDARD.encode("SNAPSHOT_STEER")},{"name":"steer.png","data":data}]})).await?["attachments"].clone();
    let follow_refs = json!([{"id":follow[0]["id"]},{"id":follow[1]["id"]}]);
    let steer = json!({"input_id":"steer","run_id":rid,"mode":"steer","text":"ATTACH_STEER","attachments":follow_refs});
    let steered = api(
        &c,
        base,
        "POST",
        "threads/attachments/inputs",
        steer.clone(),
    )
    .await?;
    assert_eq!(steered["status"], "accepted", "{steered}");
    assert_eq!(
        api(&c, base, "POST", "threads/attachments/inputs", steer).await?["status"],
        "accepted"
    );
    let queue=api(&c,base,"POST",&format!("{dev}/attachments"),json!({"thread_id":"attachments","files":[{"name":"queue.txt","data":STANDARD.encode("SNAPSHOT_QUEUE")}]})).await?["attachments"][0].clone();
    let queue_refs = json!([{"id":queue["id"]}]);
    api(&c,base,"POST","threads/attachments/inputs",json!({"input_id":"queue","run_id":rid,"mode":"queue","text":"ATTACH_QUEUE","attachments":queue_refs})).await?;
    api(
        &c,
        base,
        "POST",
        "threads/attachments/inputs",
        json!({"input_id":"plain","run_id":rid,"mode":"queue","text":"ATTACH_PLAIN"}),
    )
    .await?;
    state.released.store(true, Ordering::SeqCst);
    state.release.notify_waiters();
    let result = wait_run(&c, base, &rid).await?;
    assert_eq!(result["status"], "completed", "{result}");
    let mut queue_rid = String::new();
    let mut plain_rid = String::new();
    for _ in 0..500 {
        let v = api(&c, base, "GET", "threads/attachments/inputs", Value::Null).await?;
        for item in v["messages"].as_array().unwrap() {
            if item["id"] == "queue" {
                queue_rid = item["run_id"].as_str().unwrap_or("").into()
            }
            if item["id"] == "plain" {
                plain_rid = item["run_id"].as_str().unwrap_or("").into()
            }
        }
        if !plain_rid.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!queue_rid.is_empty());
    assert!(!plain_rid.is_empty());
    assert_eq!(
        wait_run(&c, base, &queue_rid).await?["request"]["attachments"],
        queue_refs
    );
    let plain = wait_run(&c, base, &plain_rid).await?;
    assert_eq!(plain["status"], "completed", "{plain}");
    assert!(plain["request"]["attachments"].is_null());
    {
        let seen = state.seen.lock().await;
        let first = seen[0].to_string();
        assert!(first.contains("SNAPSHOT_INITIAL_中文"));
        assert!(!first.contains("SOURCE_CHANGED"));
        assert!(first.contains(&format!("data:image/png;base64,{data}")));
        assert!(
            seen.iter()
                .any(|r| r.to_string().contains("SNAPSHOT_STEER"))
        );
        assert!(
            seen.iter()
                .any(|r| r.to_string().contains("SNAPSHOT_QUEUE"))
        );
        assert!(seen.iter().skip(1).any(|r| {
            let wire = r.to_string();
            wire.contains("SNAPSHOT_STEER")
                && wire
                    .matches(&format!("data:image/png;base64,{data}"))
                    .count()
                    >= 2
        }));
    }
    let history = api(&c, base, "GET", "threads/attachments", Value::Null).await?;
    let user = history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap();
    assert_eq!(user["attachments"], initial);
    assert!(result["request"]["attachments"] == initial);
    assert!(
        api(
            &c,
            base,
            "GET",
            &format!(
                "{dev}/attachments/{}?thread_id=attachments",
                text["id"].as_str().unwrap()
            ),
            Value::Null
        )
        .await?["content"]
            .as_str()
            .unwrap()
            .contains("SNAPSHOT_INITIAL")
    );
    host.kill().await?;
    host.wait().await?;
    server.abort();
    Ok(())
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chat_native_attachments_initial_steer_queue() -> Result<()> {
    scenario(false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn responses_ptc_attachments_initial_steer_queue() -> Result<()> {
    scenario(true).await
}
