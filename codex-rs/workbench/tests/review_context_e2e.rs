#![cfg(all(feature = "app-server", unix))]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{future::IntoFuture, sync::Arc};
use tokio::io::{AsyncBufReadExt, BufReader};
#[derive(Default)]
struct Model {
    terminal: tokio::sync::Mutex<String>,
    source: tokio::sync::Mutex<String>,
    seen: tokio::sync::Mutex<Vec<Value>>,
}
async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Json<Value> {
    let messages = request["messages"].as_array().unwrap();
    let last = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(0);
    let verify = messages[last]["content"]
        .as_str()
        .unwrap_or("")
        .contains("VERIFY_CONTEXT");
    let done = messages[last + 1..].iter().any(|m| m["role"] == "tool");
    let message = if verify && !done {
        let terminal = state.terminal.lock().await.clone();
        let source = state.source.lock().await.clone();
        let ptc = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "wb_run_code");
        if ptc {
            json!({"role":"assistant","tool_calls":[{"id":"ptc-read","type":"function","function":{"name":"wb_run_code","arguments":json!({"code":format!("result = parallel([tool_call('read_user_terminal', {{'terminal_id': '{terminal}'}}), tool_call('read_git_review', {{'source_id': '{source}', 'path': 'file.txt'}})])")}).to_string()}}]})
        } else {
            for name in [
                "wb_list_user_terminals",
                "wb_read_user_terminal",
                "wb_read_git_review",
            ] {
                assert!(
                    request["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["function"]["name"] == name)
                );
            }
            json!({"role":"assistant","tool_calls":[{"id":"pty-read","type":"function","function":{"name":"wb_read_user_terminal","arguments":json!({"terminal_id":terminal}).to_string()}},{"id":"review-read","type":"function","function":{"name":"wb_read_git_review","arguments":json!({"source_id":source,"path":"file.txt"}).to_string()}}]})
        }
    } else {
        if verify {
            let results = messages[last + 1..]
                .iter()
                .filter(|m| m["role"] == "tool")
                .map(|m| m["content"].to_string())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(results.contains("AGENT_PTY_REAL"), "{results}");
            assert!(results.contains("+committed_context"), "{results}");
            state.seen.lock().await.push(request.clone());
        }
        json!({"role":"assistant","content":if verify{"VERIFIED_REAL_CONTEXT"}else{"Ready"}})
    };
    Json(
        json!({"id":"fixture","choices":[{"index":0,"message":message,"finish_reason":if verify&&!done{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":10,"total_tokens":20}}),
    )
}
async fn api(
    client: &reqwest::Client,
    base: &str,
    method: &str,
    path: &str,
    body: Value,
) -> Result<Value> {
    let response = client
        .request(method.parse()?, format!("{base}/api/{path}"))
        .json(&body)
        .send()
        .await?;
    let status = response.status();
    let value = response.json::<Value>().await?;
    ensure!(status.is_success(), "{status}: {value}");
    Ok(value)
}
async fn run(client: &reqwest::Client, base: &str, mode: &str, prompt: &str) -> Result<Value> {
    let response=client.post(format!("{base}/api/runs/stream")).json(&json!({"prompt":prompt,"thread_id":"context-owner","permission_mode":"read-only","execution_mode":mode})).send().await?;
    ensure!(response.status().is_success());
    let id = response.headers()["x-workbench-run-id"]
        .to_str()?
        .to_string();
    for _ in 0..300 {
        let value = api(client, base, "GET", &format!("runs/{id}"), Value::Null).await?;
        if !matches!(value["status"].as_str(), Some("running" | "waiting")) {
            ensure!(value["status"] == "completed", "{value}");
            return Ok(value);
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    anyhow::bail!("run timed out")
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_native_and_ptc_receive_real_user_pty_and_git_review_evidence() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    std::fs::create_dir(&root)?;
    let root = root.canonicalize()?;
    for args in [
        &["init"][..],
        &["config", "user.name", "Fixture"],
        &["config", "user.email", "fixture@example.invalid"],
    ] {
        codex_workbench::worktrees::git(&root, args, None).await?;
    }
    std::fs::write(root.join("file.txt"), "before\n")?;
    codex_workbench::worktrees::git(&root, &["add", "."], None).await?;
    codex_workbench::worktrees::git(&root, &["commit", "-m", "base"], None).await?;
    codex_workbench::worktrees::git(&root, &["branch", "baseline"], None).await?;
    std::fs::write(root.join("file.txt"), "committed_context\n")?;
    codex_workbench::worktrees::git(&root, &["commit", "-am", "change"], None).await?;
    let state = Arc::new(Model::default());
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
    let mut host = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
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
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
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
    api(&client,&base,"PUT","model-settings",json!({"provider":"fixture","model":"fixture-model","protocol":"chat","base_url":format!("{model_base}/v1"),"context_tokens":32000,"output_tokens":8192})).await?;
    run(&client, &base, "native", "warmup").await?;
    let dev = "runtime/projects/default/dev";
    let terminal = api(
        &client,
        &base,
        "POST",
        &format!("{dev}/terminals"),
        json!({"root":root,"thread_id":"context-owner","request_id":"actual-shell"}),
    )
    .await?;
    let id = terminal["id"].as_str().unwrap();
    *state.terminal.lock().await = id.into();
    api(&client,&base,"POST",&format!("{dev}/terminals/{id}/input"),json!({"root":root,"thread_id":"context-owner","input_id":"actual-print","data":STANDARD.encode("printf '%s%s\\n' 'AGENT_' 'PTY_REAL'\n")})).await?;
    let source=api(&client,&base,"POST",&format!("{dev}/git/sources"),json!({"root":root,"thread_id":"context-owner","kind":"branch","base_ref":"baseline","head_ref":"HEAD"})).await?;
    *state.source.lock().await = source["id"].as_str().unwrap().into();
    for _ in 0..100 {
        let context = api(
            &client,
            &base,
            "GET",
            &format!("{dev}/terminals/{id}/context?thread_id=context-owner"),
            Value::Null,
        )
        .await?;
        if context["text"].as_str().unwrap().contains("AGENT_PTY_REAL") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    for mode in ["native", "ptc"] {
        run(&client, &base, mode, &format!("VERIFY_CONTEXT_{mode}")).await?;
    }
    assert_eq!(state.seen.lock().await.len(), 2);
    api(
        &client,
        &base,
        "DELETE",
        &format!("{dev}/terminals/{id}?thread_id=context-owner"),
        Value::Null,
    )
    .await?;
    host.kill().await?;
    server.abort();
    Ok(())
}
