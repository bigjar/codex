#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::{Request, State},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};
struct Fixture {
    base: String,
    round: AtomicUsize,
    uploads: tokio::sync::Mutex<Vec<Vec<u8>>>,
    images: tokio::sync::Mutex<Vec<Vec<u8>>>,
    ptc: bool,
    responses: bool,
    deny: bool,
}
async fn page() -> Html<String> {
    Html(
        "<title>Visual upload fixture</title><canvas id='graphic' width='300' height='100'></canvas><script>const c=graphic.getContext('2d');c.fillStyle='red';c.fillRect(0,0,300,100)</script><label>Evidence file<input type='file' id='file'></label><button onclick=\"const f=new FormData();f.append('evidence',file.files[0]);fetch('/uploaded',{method:'POST',body:f}).then(()=>document.getElementById('result').textContent='Uploaded verified')\">Send evidence</button><h1 id='result'>Waiting</h1>".to_string()+ &"页面视觉与上传证据 ".repeat(2000),
    )
}
async fn upload(State(state): State<Arc<Fixture>>, request: Request) -> &'static str {
    let bytes = axum::body::to_bytes(request.into_body(), 20000000)
        .await
        .unwrap();
    state.uploads.lock().await.push(bytes.to_vec());
    "accepted"
}
fn collect_images(value: &Value, images: &mut Vec<Vec<u8>>) {
    match value {
        Value::Object(o) => {
            if let Some(url) = o
                .get("image_url")
                .and_then(|v| v.as_str().or_else(|| v["url"].as_str()))
                && let Some(data) = url.strip_prefix("data:image/jpeg;base64,")
            {
                images.push(STANDARD.decode(data).unwrap());
            }
            for v in o.values() {
                collect_images(v, images)
            }
        }
        Value::Array(a) => {
            for v in a {
                collect_images(v, images)
            }
        }
        _ => {}
    }
}
async fn model(State(state): State<Arc<Fixture>>, Json(input): Json<Value>) -> Response {
    let round = state.round.fetch_add(1, Ordering::SeqCst);
    let mut images = Vec::new();
    collect_images(&input, &mut images);
    if !images.is_empty() {
        state.images.lock().await.extend(images.clone());
    }
    let results = if state.responses {
        input["input"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["type"] == "function_call_output")
            .map(|m| {
                if m["output"].is_array() {
                    m["output"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find_map(|p| p["text"].as_str())
                        .unwrap()
                        .to_string()
                } else {
                    m["output"].as_str().unwrap().to_string()
                }
            })
    } else {
        input["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_string())
    };
    let result = results.map(|v| serde_json::from_str::<Value>(&v).unwrap());
    let mut snapshot = result.as_ref().map(|v| &v["result"]);
    while snapshot.is_some_and(|s| s["revision"].is_null() && !s["result"].is_null()) {
        snapshot = snapshot.map(|s| &s["result"]);
    }
    let denied = result.as_ref().is_some_and(|v| v["ok"] == false);
    let next = if denied {
        assert!(state.deny);
        None
    } else {
        match round {
            0 | 1 => Some((
                "browser_tab_open",
                json!({"url":format!("{}/page",state.base)}),
            )),
            2 => {
                let s = snapshot.unwrap();
                assert_eq!(s["tabs"].as_array().unwrap().len(), 2);
                Some((
                    "browser_tab_select",
                    json!({"revision":s["revision"],"tab_id":s["tabs"][0]["tab_id"]}),
                ))
            }
            3 => {
                let s = snapshot.unwrap();
                Some((
                    "browser_upload",
                    json!({"revision":s["revision"],"target":s["elements"].as_array().unwrap().iter().find(|e|e["type"]=="file").unwrap()["target"],"paths":["evidence.txt"]}),
                ))
            }
            4 => {
                let s = snapshot.unwrap();
                Some((
                    "browser_click",
                    json!({"revision":s["revision"],"target":s["elements"].as_array().unwrap().iter().find(|e|e["tag"]=="button").unwrap()["target"]}),
                ))
            }
            5 => {
                assert!(
                    snapshot.unwrap()["tree"]
                        .as_str()
                        .unwrap()
                        .contains("Uploaded verified")
                );
                Some(("browser_screenshot", json!({})))
            }
            _ => {
                assert_eq!(
                    images.len(),
                    1,
                    "actual image must reach the provider request: {input}"
                );
                assert!(images[0].starts_with(&[255, 216, 255]));
                assert!(images[0].len() > 1000);
                None
            }
        }
    };
    let has_tools = next.is_some();
    let message = if let Some((tool, args)) = next {
        let (name, args) = if state.ptc {
            (
                "wb_run_code".into(),
                json!({"code":format!("result = call_tool('{tool}', {args})")}),
            )
        } else {
            (format!("wb_{tool}"), args)
        };
        if !state.responses {
            assert!(
                input["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["function"]["name"] == name)
            );
        }
        json!({"role":"assistant","tool_calls":[{"id":format!("media-call-{round}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    } else {
        json!({"role":"assistant","content":if denied{"Upload refused; stopped."}else{"Image and upload evidence received."}})
    };
    if !state.responses {
        return Json(json!({"id":format!("fixture-{round}"),"choices":[{"index":0,"message":message,"finish_reason":if has_tools{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}})).into_response();
    }
    let id = format!("resp-{round}");
    let item = if has_tools {
        let call = &message["tool_calls"][0];
        json!({"type":"function_call","id":format!("fc-{round}"),"call_id":call["id"],"name":call["function"]["name"],"arguments":call["function"]["arguments"],"status":"completed"})
    } else {
        json!({"id":format!("msg-{round}"),"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":message["content"],"annotations":[]}]})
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
async fn scenario(ptc: bool, responses: bool, deny: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    std::fs::write(
        root.join("evidence.txt"),
        "EXACT_IMAGE_UPLOAD_EVIDENCE_中文",
    )?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let state = Arc::new(Fixture {
        base: format!("http://{}", listener.local_addr()?),
        round: AtomicUsize::new(0),
        uploads: tokio::sync::Mutex::new(vec![]),
        images: tokio::sync::Mutex::new(vec![]),
        ptc,
        responses,
        deny,
    });
    let fixture = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/page", get(page))
                .route("/uploaded", post(upload))
                .route("/v1/chat/completions", post(model))
                .route("/v1/responses", post(model))
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"));
    command
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(temp.path().join("data"))
        .env("WORKBENCH_BROWSER_HEADLESS", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    let chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    if std::path::Path::new(chrome).is_file() {
        command.env("WORKBENCH_BROWSER_EXECUTABLE_PATH", chrome);
    }
    let mut host = command.spawn()?;
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
        .await??
        .unwrap();
    let address = line.split('：').nth(1).unwrap();
    let client = reqwest::Client::new();
    let settings=client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture-vision","base_url":format!("{}/v1",state.base),"protocol":if responses{"responses"}else{"chat"},"supports_images":true,"context_tokens":64000,"output_tokens":8192})).send().await?;
    ensure!(settings.status().is_success());
    let response=client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"Verify actual screenshot, tabs and project upload.","thread_id":"media-fixture","permission_mode":"workspace-write","execution_mode":if ptc{"ptc"}else{"native"}})).send().await?;
    ensure!(response.status().is_success());
    let mut stream = response.bytes_stream();
    let mut pending = vec![];
    let mut events = Vec::<Value>::new();
    let mut approvals = 0;
    while let Some(chunk) = stream.next().await {
        pending.extend(chunk?);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let event: Value = serde_json::from_slice(&pending.drain(..=end).collect::<Vec<_>>())?;
            if event["kind"] == "approval_required" {
                approvals += 1;
                let accept = !(deny && event["tool"] == "browser_upload");
                if event["tool"] == "browser_upload" {
                    assert!(state.uploads.lock().await.is_empty());
                    assert!(event["summary"].as_str().unwrap().contains("evidence.txt"));
                }
                let response = client
                    .post(format!(
                        "{address}/api/approvals/{}",
                        event["approval_id"].as_str().unwrap()
                    ))
                    .json(&json!({"approved":accept,"scope":"once"}))
                    .send()
                    .await?;
                ensure!(response.status().is_success());
            }
            events.push(event);
        }
    }
    let last = events.last().unwrap();
    assert_eq!(last["kind"], "run_complete", "{events:?}");
    if deny {
        assert!(state.uploads.lock().await.is_empty());
        assert!(state.images.lock().await.is_empty());
        assert_eq!(approvals, 4);
    } else {
        assert_eq!(last["status"], "completed", "{events:?}");
        assert_eq!(approvals, 5);
        let uploaded = state.uploads.lock().await.clone();
        assert_eq!(uploaded.len(), 1);
        assert!(String::from_utf8_lossy(&uploaded[0]).contains("EXACT_IMAGE_UPLOAD_EVIDENCE_中文"));
        let paths = std::fs::read_dir(temp.path().join("data/browser-images"))?
            .collect::<std::io::Result<Vec<_>>>()?;
        assert_eq!(paths.len(), 1);
        assert_eq!(
            std::fs::read(paths[0].path())?,
            state.images.lock().await[0]
        );
        assert!(
            !events
                .iter()
                .any(|e| e.to_string().contains("data:image/jpeg;base64,")),
            "UI events must not contain screenshot bytes"
        );
    }
    let rid = last["run_id"].as_str().unwrap();
    let database = rusqlite::Connection::open_with_flags(
        temp.path().join("data/workbench.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let snapshots:i64=database.query_row("SELECT count(*) FROM entities WHERE kind='browser_image' AND json_extract(value,'$.run_id')=?",[rid],|r|r.get(0))?;
    assert_eq!(snapshots, if deny { 0 } else { 1 });
    host.kill().await?;
    fixture.abort();
    Ok(())
}
use std::future::IntoFuture;
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_chat_receives_real_browser_image_and_upload() -> Result<()> {
    scenario(false, false, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ptc_chat_receives_typed_image_through_same_tool_boundary() -> Result<()> {
    scenario(true, false, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn responses_receives_native_image_items_without_text_flattening() -> Result<()> {
    scenario(false, true, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejected_upload_sends_no_file_bytes() -> Result<()> {
    scenario(false, false, true).await
}
