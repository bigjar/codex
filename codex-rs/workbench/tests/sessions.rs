#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use codex_workbench::store::Store;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Child,
    sync::Notify,
};

#[derive(Default)]
struct Model {
    calls: AtomicUsize,
    hold: std::sync::atomic::AtomicBool,
    release: Notify,
}
async fn model(State(state): State<Arc<Model>>, Json(_request): Json<Value>) -> Json<Value> {
    let index = state.calls.fetch_add(1, Ordering::SeqCst);
    if state.hold.load(Ordering::SeqCst) {
        state.release.notified().await;
    }
    Json(
        json!({"id":"session-fixture","choices":[{"index":0,"message":{"role":"assistant","content":format!("answer-{index}")},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    )
}
async fn start(root: &Path, data: &Path) -> Result<(Child, String)> {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(root)
        .arg("--data")
        .arg(data)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let line = tokio::time::timeout(
        Duration::from_secs(15),
        BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next_line(),
    )
    .await??
    .unwrap();
    Ok((child, line.split('：').nth(1).unwrap().to_owned()))
}
async fn stop(child: &mut Child) -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::kill(child.id().unwrap() as i32, libc::SIGINT);
    }
    #[cfg(not(unix))]
    child.start_kill()?;
    tokio::time::timeout(Duration::from_secs(15), child.wait()).await??;
    Ok(())
}
async fn get(client: &reqwest::Client, address: &str, route: &str) -> Result<Value> {
    let response = client.get(format!("{address}/api/{route}")).send().await?;
    let status = response.status();
    let value: Value = response.json().await?;
    ensure!(status.is_success(), "{route}: {status} {value}");
    Ok(value)
}
async fn run(client: &reqwest::Client, address: &str, thread: &str) -> Result<Vec<Value>> {
    let response=client.post(format!("{address}/api/runs/stream")).json(&json!({"thread_id":thread,"prompt":"session protocol fixture","permission_mode":"read-only","budget_seconds":30})).send().await?;
    ensure!(response.status().is_success(), "run rejected");
    let text = response.text().await?;
    let events: Vec<Value> = text
        .lines()
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()?;
    ensure!(
        events
            .iter()
            .any(|e| e["kind"] == "run_complete" && e["status"] == "completed"),
        "{text}"
    );
    Ok(events)
}
fn audit(data: &Path) -> Result<Value> {
    let c = rusqlite::Connection::open(data.join("workbench.sqlite"))?;
    let mut result = json!({});
    for table in ["messages", "runs", "calls", "events"] {
        let mut stmt = c.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
        let count = stmt.column_count();
        let rows = stmt
            .query_map([], |row| {
                (0..count)
                    .map(|i| row.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        result[table] = json!(rows);
    }
    Ok(result)
}

#[tokio::test]
async fn official_session_reads_live_cold_paginated_history_without_inference_or_audit_changes()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let data = temp.path().join("data");
    std::fs::create_dir(&root)?;
    let state = Arc::new(Model::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let fake = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .with_state(state.clone()),
        )
        .into_future(),
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(40))
        .build()?;
    let (mut child, address) = start(&root, &data).await?;
    ensure!(client.put(format!("{address}/api/model-settings")).json(&json!({"model":"fixture","provider":"fixture","base_url":url,"protocol":"chat","output_tokens":4096,"context_tokens":32000})).send().await?.status().is_success(), "settings rejected");
    let first = run(&client, &address, "history").await?;
    let process = first
        .iter()
        .find(|e| e["kind"] == "kernel_process_started")
        .unwrap()["pid"]
        .as_u64()
        .unwrap();
    #[cfg(unix)]
    assert_eq!(unsafe { libc::kill(process as i32, 0) }, -1);
    state.hold.store(true, Ordering::SeqCst);
    let (c, a) = (client.clone(), address.clone());
    let pending = tokio::spawn(async move { run(&c, &a, "history").await });
    for _ in 0..200 {
        if state.calls.load(Ordering::SeqCst) == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state.calls.load(Ordering::SeqCst), 2);
    let live = get(&client, &address, "threads/history/session?limit=1").await?;
    assert_eq!(live["thread"]["status"]["type"], "active");
    let live_list = get(&client, &address, "runtime/sessions?limit=1").await?;
    assert_eq!(live_list["sessions"][0]["host_thread_id"], "history");
    let active = get(&client, &address, "threads/history").await?;
    assert!(!active["active_run"].is_null());
    assert_eq!(
        active["kernel_session"]["thread"]["status"]["type"],
        "active"
    );
    assert_eq!(state.calls.load(Ordering::SeqCst), 2);
    state.hold.store(false, Ordering::SeqCst);
    state.release.notify_one();
    pending.await??;
    stop(&mut child).await?;
    let (mut child, address) = start(&root, &data).await?;
    let before = audit(&data)?;
    let original = get(&client, &address, "threads/history").await?;
    let page = get(&client, &address, "threads/history/session?limit=1").await?;
    assert_eq!(page["source"], "app-server");
    assert_eq!(page["turns"].as_array().unwrap().len(), 1);
    assert!(!page["next_cursor"].is_null());
    assert_eq!(page["thread"]["status"]["type"], "notLoaded");
    let second = get(
        &client,
        &address,
        &format!(
            "threads/history/session?limit=1&cursor={}",
            page["next_cursor"].as_str().unwrap()
        ),
    )
    .await?;
    assert_ne!(page["turns"][0]["id"], second["turns"][0]["id"]);
    assert!(second["next_cursor"].is_null());
    let list = get(&client, &address, "runtime/sessions?limit=100").await?;
    assert_eq!(list["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(list["sessions"][0]["host_thread_id"], "history");
    let after = get(&client, &address, "threads/history").await?;
    assert_eq!(original["messages"], after["messages"]);
    assert_eq!(before, audit(&data)?);
    assert_eq!(state.calls.load(Ordering::SeqCst), 2);
    assert_eq!(after["kernel_session"]["source"], "app-server");
    assert_eq!(after["kernel_session"]["observation_only"], true);
    let store = Store::open(&data.join("workbench.sqlite"))?;
    store.put(
        "thread",
        "legacy",
        json!({"id":"legacy","title":"old data","archived":true}),
    )?;
    assert_eq!(
        get(&client, &address, "threads/legacy/session").await?["source"],
        "host-legacy"
    );
    let invalid = client
        .get(format!("{address}/api/threads/history/session?limit=101"))
        .send()
        .await?;
    assert!(!invalid.status().is_success());
    run(&client, &address, "orphan").await?;
    let other = store.entity("kernel_thread", "orphan")?.unwrap();
    store.delete("thread", "orphan")?;
    assert_eq!(
        get(&client, &address, "runtime/sessions?limit=100").await?["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "native records without a product binding must not be imported"
    );
    let mut route = "runtime/sessions?limit=1".to_owned();
    let mut listed = Vec::new();
    let mut observed = Vec::new();
    let mut pages = 0;
    loop {
        let page = get(&client, &address, &route).await?;
        observed.push(page.clone());
        pages += 1;
        assert!(pages <= 3, "listing cursor must make progress");
        listed.extend(page["sessions"].as_array().unwrap().iter().cloned());
        let Some(cursor) = page["next_cursor"].as_str() else {
            break;
        };
        route = format!("runtime/sessions?limit=1&cursor={cursor}");
    }
    assert!(
        pages >= 2,
        "native pagination must include the filtered orphan page"
    );
    assert_eq!(
        listed.len(),
        1,
        "native history mapping: {:?}; pages: {observed:?}",
        store.entity("kernel_thread", "history")?
    );
    assert_eq!(listed[0]["host_thread_id"], "history");
    let saved = store.entity("kernel_thread", "history")?.unwrap();
    let mut wrong_id = saved.clone();
    wrong_id["id"] = other["id"].clone();
    store.put("kernel_thread", "history", wrong_id)?;
    assert!(
        !client
            .get(format!("{address}/api/threads/history/session"))
            .send()
            .await?
            .status()
            .is_success()
    );
    let rejected=client.post(format!("{address}/api/runs/stream")).json(&json!({"thread_id":"history","prompt":"must not enter the other valid conversation","permission_mode":"read-only"})).send().await?.text().await?;
    assert!(rejected.contains("failed"), "{rejected}");
    assert_eq!(state.calls.load(Ordering::SeqCst), 3);
    let mut mapping = saved.clone();
    mapping["rollout"] = json!(root.join("foreign.jsonl"));
    std::fs::write(root.join("foreign.jsonl"), "not a rollout")?;
    store.put("kernel_thread", "history", mapping)?;
    assert!(
        !client
            .get(format!("{address}/api/threads/history/session"))
            .send()
            .await?
            .status()
            .is_success()
    );
    let rejected=client.post(format!("{address}/api/runs/stream")).json(&json!({"thread_id":"history","prompt":"must not reach the model","permission_mode":"read-only"})).send().await?.text().await?;
    assert!(rejected.contains("failed"), "{rejected}");
    assert_eq!(state.calls.load(Ordering::SeqCst), 3);
    store.put("kernel_thread", "history", saved)?;
    stop(&mut child).await?;
    fake.abort();
    Ok(())
}

#[tokio::test]
async fn inspection_bootstrap_refuses_inference_start_and_reaps_on_eof() -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let temp = tempfile::tempdir()?;
    let home = temp.path().join("kernel-home");
    let root = temp.path().join("workspace");
    std::fs::create_dir(&home)?;
    std::fs::create_dir(&root)?;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .arg("app-server")
        .env("CODEX_HOME", &home)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let pid = child.id().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n",json!({"purpose":"inspect","config":{"home":home.canonicalize()?,"root":root.canonicalize()?}})).as_bytes()).await?;
    let ready: Value = serde_json::from_str(
        &tokio::time::timeout(Duration::from_secs(20), output.next_line())
            .await??
            .unwrap(),
    )?;
    assert_eq!(ready["method"], "workbench/ready");
    input.write_all(b"{\"id\":\"init\",\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"nexus-test\",\"version\":\"1\"},\"capabilities\":{\"experimentalApi\":true}}}\n").await?;
    loop {
        let value: Value = serde_json::from_str(
            &tokio::time::timeout(Duration::from_secs(20), output.next_line())
                .await??
                .unwrap(),
        )?;
        if value["id"] == "init" {
            assert!(value.get("error").is_none(), "{value}");
            break;
        }
    }
    input.write_all(b"{\"method\":\"initialized\"}\n{\"id\":\"deny\",\"method\":\"thread/start\",\"params\":{}}\n").await?;
    loop {
        let value: Value = serde_json::from_str(
            &tokio::time::timeout(Duration::from_secs(20), output.next_line())
                .await??
                .unwrap(),
        )?;
        if value["id"] == "deny" {
            assert!(value["error"].to_string().contains("禁止启动"), "{value}");
            break;
        }
    }
    assert!(
        !walkdir::WalkDir::new(&home)
            .into_iter()
            .filter_map(std::result::Result::ok)
            .any(|e| e.path().extension().is_some_and(|ext| ext == "jsonl"))
    );
    drop(input);
    assert!(
        tokio::time::timeout(Duration::from_secs(15), child.wait())
            .await??
            .success()
    );
    #[cfg(unix)]
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
    Ok(())
}
