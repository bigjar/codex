#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use serde_json::{Value, json};
use std::future::IntoFuture;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::io::{AsyncBufReadExt, BufReader};
struct Model {
    seen: tokio::sync::Mutex<Vec<Value>>,
    blocked: AtomicUsize,
    released: AtomicBool,
    release: tokio::sync::Notify,
}
async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Json<Value> {
    let messages = request["messages"].as_array().unwrap();
    let label = if messages
        .iter()
        .any(|m| m["content"].as_str().is_some_and(|t| t.contains("TASK_A")))
    {
        "A"
    } else if messages
        .iter()
        .any(|m| m["content"].as_str().is_some_and(|t| t.contains("TASK_B")))
    {
        "B"
    } else {
        "Q"
    };
    if messages.iter().any(|m| {
        m["role"] == "user"
            && m["content"]
                .as_str()
                .is_some_and(|s| s.contains("TASK_CANCEL") || s.contains("TASK_WRITE"))
    }) {
        state.blocked.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
    }
    let done = messages.iter().any(|m| m["role"] == "tool");
    state.seen.lock().await.push(request.clone());
    if label == "A" && !done {
        state.blocked.fetch_add(1, Ordering::SeqCst);
        let notified = state.release.notified();
        if !state.released.load(Ordering::SeqCst) {
            notified.await;
        }
    }
    let message = if !done {
        json!({"role":"assistant","content":"读取工作区","tool_calls":[{"id":format!("read-{label}"),"type":"function","function":{"name":"wb_read_file","arguments":"{\"path\":\"sample.txt\"}"}}]})
    } else {
        json!({"role":"assistant","content":format!("DONE_{label}")})
    };
    Json(
        json!({"id":"fixture","choices":[{"index":0,"message":message,"finish_reason":if done{"stop"}else{"tool_calls"}}],"usage":{"prompt_tokens":10,"completion_tokens":10,"total_tokens":20}}),
    )
}
async fn request(
    client: &reqwest::Client,
    base: &str,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Value> {
    let result = client
        .request(method.parse()?, format!("{base}/api/{path}"))
        .json(&body)
        .send()
        .await?;
    let status = result.status();
    let value = result.json::<Value>().await?;
    ensure!(status.is_success(), "{status}: {value}");
    Ok(value)
}
async fn completed(client: &reqwest::Client, base: &str, rid: &str) -> Result<Value> {
    for _ in 0..200 {
        let result = request(client, base, "GET", &format!("runs/{rid}"), Value::Null).await?;
        if !matches!(result["status"].as_str(), Some("running" | "waiting")) {
            return Ok(result);
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    anyhow::bail!(
        "run timeout {rid}: {}",
        request(client, base, "GET", &format!("runs/{rid}"), Value::Null).await?
    )
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn real_kernel_steering_parallel_threads_and_durable_queue() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("sample.txt"), "fixture")?;
    let state = Arc::new(Model {
        seen: tokio::sync::Mutex::new(Vec::new()),
        blocked: AtomicUsize::new(0),
        released: AtomicBool::new(false),
        release: tokio::sync::Notify::new(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_base = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args([
            "--port",
            "0",
            "--workspace",
            root.to_str().unwrap(),
            "--data",
            temp.path().join("data").to_str().unwrap(),
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let base = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let line = lines
                .next_line()
                .await?
                .ok_or_else(|| anyhow::anyhow!("host exited"))?;
            if let Some((_, url)) = line.split_once("http://") {
                return Ok::<_, anyhow::Error>(format!("http://{}", url.trim()));
            }
        }
    })
    .await??;
    let client = reqwest::Client::new();
    request(&client,&base,"PUT","model-settings",json!({"provider":"fixture","model":"fixture-model","protocol":"chat","base_url":format!("{model_base}/v1"),"context_tokens":32000,"output_tokens":8192})).await?;
    let start = |thread: &str, prompt: &str| {
        client.post(format!("{base}/api/runs/stream")).json(&json!({"thread_id":thread,"prompt":prompt,"permission_mode":"read-only","execution_mode":"native","client_request_id":format!("start-{thread}")}))
    };
    let a = start("a", "TASK_A").send().await?;
    ensure!(a.status().is_success());
    let a_id = a.headers()["x-workbench-run-id"].to_str()?.to_string();
    for _ in 0..200 {
        if state.blocked.load(Ordering::SeqCst) > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(state.blocked.load(Ordering::SeqCst) > 0);
    let b = start("b", "TASK_B").send().await?;
    let b_id = b.headers()["x-workbench-run-id"].to_str()?.to_string();
    assert_eq!(
        completed(&client, &base, &b_id).await?["status"],
        "completed"
    );
    assert_eq!(
        request(&client, &base, "GET", &format!("runs/{a_id}"), Value::Null).await?["status"],
        "running"
    );
    let steer =
        json!({"input_id":"steer-one","run_id":a_id,"mode":"steer","text":"STEERING_NOTE_A"});
    let accepted = request(&client, &base, "POST", "threads/a/inputs", steer.clone()).await?;
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    assert_eq!(
        request(&client, &base, "POST", "threads/a/inputs", steer).await?["status"],
        "accepted"
    );
    for key in ["q1", "q2"] {
        request(
            &client,
            &base,
            "POST",
            "threads/a/inputs",
            json!({"input_id":key,"run_id":a_id,"mode":"queue","text":format!("QUEUED_{key}")}),
        )
        .await?;
    }
    request(
        &client,
        &base,
        "PATCH",
        "threads/a/inputs/q1",
        json!({"revision":0,"text":"QUEUED_EDITED"}),
    )
    .await?;
    request(
        &client,
        &base,
        "POST",
        "threads/a/inputs/reorder",
        json!({"items":[{"id":"q2","revision":0},{"id":"q1","revision":1}]}),
    )
    .await?;
    state.released.store(true, Ordering::SeqCst);
    state.release.notify_waiters();
    assert_eq!(
        completed(&client, &base, &a_id).await?["status"],
        "completed"
    );
    let mut finished = false;
    for _ in 0..200 {
        let inputs = request(&client, &base, "GET", "threads/a/inputs", Value::Null).await?;
        if inputs["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["mode"] == "queue")
            .all(|i| i["status"] == "finished")
        {
            finished = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    assert!(finished);
    let seen = state.seen.lock().await.clone();
    assert!(
        seen.iter().any(|r| r["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"]
                .as_str()
                .is_some_and(|s| s.contains("STEERING_NOTE_A"))))
    );
    let detail = request(&client, &base, "GET", "threads/a", Value::Null).await?;
    let users = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(users, vec!["TASK_A", "QUEUED_q2", "QUEUED_EDITED"]);
    let replay = client
        .get(format!("{base}/api/runs/{a_id}/events"))
        .send()
        .await?
        .text()
        .await?;
    assert_eq!(
        replay
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).unwrap()["kind"] == "user_input")
            .count(),
        1
    );
    let c = start("c", "TASK_CANCEL").send().await?;
    let c_id = c.headers()["x-workbench-run-id"].to_str()?.to_string();
    request(
        &client,
        &base,
        "POST",
        "threads/c/inputs",
        json!({"input_id":"cancel-queue","run_id":c_id,"text":"MUST_NOT_RUN","mode":"queue"}),
    )
    .await?;
    request(
        &client,
        &base,
        "POST",
        &format!("runs/{c_id}/cancel"),
        json!({}),
    )
    .await?;
    let listing = request(&client, &base, "GET", "threads/c/inputs", Value::Null).await?;
    assert_eq!(listing["control"]["paused"], true);
    assert_eq!(listing["messages"][0]["status"], "pending");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let runs = request(&client, &base, "GET", "runs?thread_id=c", Value::Null).await?;
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    drop(c);
    let write=client.post(format!("{base}/api/runs/stream")).json(&json!({"thread_id":"writer","prompt":"TASK_WRITE","permission_mode":"workspace-write","execution_mode":"native"})).send().await?;
    let write_id = write.headers()["x-workbench-run-id"].to_str()?.to_string();
    let blocked=client.post(format!("{base}/api/runs/stream")).json(&json!({"thread_id":"writer-two","prompt":"second writer","permission_mode":"workspace-write","execution_mode":"native"})).send().await?;
    assert_eq!(blocked.status().as_u16(), 400);
    assert!(blocked.text().await?.contains("同一目录已有写入任务"));
    request(
        &client,
        &base,
        "POST",
        &format!("runs/{write_id}/cancel"),
        json!({}),
    )
    .await?;
    drop(write);
    drop(a);
    drop(b);
    child.kill().await?;
    server.abort();
    Ok(())
}
