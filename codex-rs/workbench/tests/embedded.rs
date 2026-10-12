#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
#![cfg(feature = "embedded")]
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::io::{AsyncBufReadExt, BufReader};

#[test]
fn production_binary_reports_embedded_kernel_before_startup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path().join("untouched");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .arg("--data")
        .arg(&data)
        .arg("--build-info")
        .output()?;
    ensure!(output.status.success(), "build information failed");
    let value: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["embedded"], true);
    assert!(!data.exists());
    Ok(())
}

struct FakeModel {
    counter: AtomicUsize,
    mode: &'static str,
}
async fn model(
    State(state): State<Arc<FakeModel>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer fixture-model-key");
    let index = state.counter.fetch_add(1, Ordering::SeqCst);
    assert_eq!(request["model"], "fixture-model");
    if state.mode.starts_with("review") && request["tools"].is_null() {
        return Json(json!({"id":"review","choices":[{"index":0,"message":{"role":"assistant","content":"{\"verdict\":\"satisfied\",\"feedback\":\"checked\"}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
    }
    if state.mode == "child" {
        let parent = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "wb_subagent");
        let first = !request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool");
        let message = if first {
            let (name, args, id) = if parent {
                (
                    "wb_subagent",
                    json!({"prompt":"Read sample.txt and give evidence."}),
                    "parent-call",
                )
            } else {
                assert!(
                    !request["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|t| t["function"]["name"] == "wb_run_command")
                );
                ("wb_read_file", json!({"path":"sample.txt"}), "child-call")
            };
            json!({"role":"assistant","content":null,"tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
        } else {
            assert!(request["messages"].as_array().unwrap().iter().any(|m| {
                m["role"] == "tool"
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("fixture-content"))
            }));
            json!({"role":"assistant","content":"verified fixture-content"})
        };
        return Json(json!({"id":format!("chat-{index}"),"choices":[{"index":0,"message":message,"finish_reason":if first{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
    }
    let message = if index == 0 {
        assert!(
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"]
                    == if state.mode == "ptc" {
                        "wb_run_code"
                    } else if state.mode == "edit" {
                        "wb_apply_patch"
                    } else if state.mode == "sandbox" {
                        "wb_run_command"
                    } else {
                        "wb_read_file"
                    })
        );
        let (name, args) = match state.mode {
            "ptc" => (
                "wb_run_code",
                json!({"code":"result = call_tool('read_file', {'path': 'sample.txt'})"}),
            ),
            "edit" => (
                "wb_apply_patch",
                json!({"path":"created.txt","old_text":"","new_text":"fixture-content"}),
            ),
            "sandbox" => (
                "wb_run_command",
                json!({"command":"/bin/cat ../outside.txt .env.fixture","timeout":5}),
            ),
            _ => ("wb_read_file", json!({"path":"sample.txt"})),
        };
        json!({"role":"assistant","content":"Checking the workspace.","reasoning_content":"fixture-reasoning","tool_calls":[{"id":"fixture-call","type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    } else {
        assert!(
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "assistant" && m["reasoning_content"] == "fixture-reasoning")
        );
        assert!(request["messages"].as_array().unwrap().iter().any(|m| {
            m["role"] == "tool"
                && m["content"].as_str().is_some_and(|s| {
                    if state.mode == "edit" {
                        s.contains("edit_id")
                    } else if state.mode == "sandbox" {
                        !s.contains("outside-secret")
                            && !s.contains("env-secret")
                            && s.contains("false")
                    } else {
                        s.contains("fixture-content")
                    }
                })
        }));
        json!({"role":"assistant","content":"verified fixture-content"})
    };
    if request["stream"] == true {
        let delta = if index == 0 {
            let mut call = message["tool_calls"][0].clone();
            call["index"] = json!(0);
            json!({"role":"assistant","reasoning_content":"fixture-reasoning","tool_calls":[call]})
        } else {
            json!({"content":message["content"]})
        };
        let values = [
            json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":if index==0{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}}),
        ];
        return (
            [("content-type", "text/event-stream")],
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                values[0], values[1]
            ),
        )
            .into_response();
    }
    Json(
        json!({"id":format!("chat-{index}"),"object":"chat.completion","choices":[{"index":0,"message":message,"finish_reason":if index==0{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}}),
    ).into_response()
}
async fn responses_model(
    State(state): State<Arc<FakeModel>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer fixture-model-key");
    let index = state.counter.fetch_add(1, Ordering::SeqCst);
    assert_eq!(request["stream"], true);
    let message = if index == 0 {
        assert!(
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "wb_read_file")
        );
        json!({"tool_calls":[{"id":"fixture-call","function":{"name":"wb_read_file","arguments":"{\"path\":\"sample.txt\"}"}}]})
    } else {
        assert!(
            request["input"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["type"] == "function_call_output"
                    && i["output"].to_string().contains("fixture-content"))
        );
        json!({"content":"verified fixture-content"})
    };
    let events=codex_workbench::gateway::response_events(&json!({"choices":[{"message":message,"finish_reason":if index==0{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).unwrap();
    (
        [("content-type", "text/event-stream")],
        events
            .iter()
            .map(|e| format!("event: {}\ndata: {}\n\n", e["type"].as_str().unwrap(), e))
            .collect::<String>(),
    )
        .into_response()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_kernel_calls_real_workspace_bridge_without_an_account() -> Result<()> {
    scenario("native", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ptc_runs_inside_rust_and_reuses_the_workspace_policy() -> Result<()> {
    scenario("ptc", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_chat_drives_the_real_kernel() -> Result<()> {
    scenario("native", true).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_real_kernel_waits_for_user_approval_before_editing() -> Result<()> {
    scenario("edit", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_commands_cannot_read_outside_the_workspace_or_environment_secrets() -> Result<()> {
    scenario("sandbox", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn delegated_research_uses_the_embedded_kernel_and_shared_budget() -> Result<()> {
    scenario("child", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_responses_providers_drive_the_real_kernel() -> Result<()> {
    scenario("responses", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn independent_review_uses_the_own_provider() -> Result<()> {
    scenario("review", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review_cannot_override_a_failed_objective_check() -> Result<()> {
    scenario("review-failed", false).await
}
async fn scenario(mode: &'static str, streaming: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("sample.txt"), "fixture-content")?;
    std::fs::write(temp.path().join("outside.txt"), "outside-secret")?;
    std::fs::write(root.join(".env.fixture"), "env-secret")?;
    let state = Arc::new(FakeModel {
        counter: AtomicUsize::new(0),
        mode,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_url = format!("http://{}/v1", listener.local_addr()?);
    let service = Router::new()
        .route("/v1/chat/completions", post(model))
        .route("/v1/responses", post(responses_model))
        .with_state(state.clone());
    let fake = tokio::spawn(async move { axum::serve(listener, service).await });
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(&data)
        .arg("--web")
        .arg(temp.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let line = tokio::time::timeout(std::time::Duration::from_secs(15), lines.next_line())
        .await??
        .ok_or_else(|| anyhow::anyhow!("服务器未启动"))?;
    let address = line
        .split('：')
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("启动地址无效：{line}"))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let settings=client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture-model","base_url":model_url,"api_key":"fixture-model-key","protocol":if mode=="responses"{"responses"}else{"chat"},"streaming":streaming,"stream_usage":streaming,"context_tokens":32000,"output_tokens":8192})).send().await?;
    ensure!(
        settings.status().is_success(),
        "模型设置失败：{}",
        settings.text().await?
    );
    let response=client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"Read sample.txt and report its contents.","thread_id":"fixture-thread","permission_mode":if matches!(mode,"edit"|"sandbox"){"workspace-write"}else{"read-only"},"execution_mode":if mode=="ptc"{"ptc"}else{"native"},"review":mode.starts_with("review"),"acceptance":if mode=="review-failed"{json!([{"kind":"file_contains","path":"sample.txt","expected":"wrong-content","description":"objective"}])}else{json!([])}})).send().await?;
    ensure!(
        response.status().is_success(),
        "运行启动失败：{}",
        response.text().await?
    );
    use futures::StreamExt;
    let mut stream = response.bytes_stream();
    let mut raw = String::new();
    let mut pending = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        raw.push_str(&String::from_utf8_lossy(&chunk));
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line = pending.drain(..=end).collect::<Vec<_>>();
            let event: Value = serde_json::from_slice(&line)?;
            if event["kind"] == "approval_required" {
                assert!(!root.join("created.txt").exists());
                let response = client
                    .post(format!(
                        "{address}/api/approvals/{}",
                        event["approval_id"].as_str().unwrap()
                    ))
                    .json(&json!({"approved":true,"scope":"once"}))
                    .send()
                    .await?;
                ensure!(response.status().is_success(), "审批失败");
            }
        }
    }
    let events: Vec<Value> = raw
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    let last = events
        .last()
        .ok_or_else(|| anyhow::anyhow!("运行没有事件"))?;
    ensure!(
        last["kind"] == "run_complete"
            && last["status"]
                == if matches!(mode, "sandbox" | "review-failed") {
                    "needs_attention"
                } else {
                    "completed"
                },
        "内核未完成：{raw}"
    );
    assert!(last["result"].as_str().unwrap().contains("fixture-content"));
    assert!(
        !last["result"]
            .as_str()
            .unwrap()
            .contains("Checking the workspace.")
    );
    assert!(events.iter().any(|e| e["kind"] == "tool_call"
        && e["tool"]
            == if mode == "edit" {
                "apply_patch"
            } else if mode == "sandbox" {
                "run_command"
            } else if mode == "child" {
                "subagent"
            } else {
                "read_file"
            }));
    assert!(
        events
            .windows(2)
            .all(|w| w[0]["seq"].as_i64() < w[1]["seq"].as_i64())
    );
    assert_eq!(
        state.counter.load(Ordering::SeqCst),
        if mode == "child" {
            4
        } else if mode.starts_with("review") {
            3
        } else {
            2
        }
    );
    if mode == "child" {
        let (_, base) = address.split_once("://").unwrap();
        let run: Value = client
            .get(format!(
                "http://{base}/api/runs/{}",
                last["run_id"].as_str().unwrap()
            ))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(run["usage"]["total_tokens"], 26);
        assert_eq!(run["usage"]["budget_used_tokens"], 52);
        let threads: Value = client
            .get(format!("{address}/api/threads"))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(threads["threads"].as_array().unwrap().len(), 1);
    }
    if mode == "edit" {
        assert_eq!(
            std::fs::read_to_string(root.join("created.txt"))?,
            "fixture-content"
        );
    }
    let rid = last["run_id"].as_str().unwrap();
    let after = events[0]["seq"].as_i64().unwrap();
    let replay = client
        .get(format!("{address}/api/runs/{rid}/events?after={after}"))
        .send()
        .await?
        .text()
        .await?;
    let replay: Vec<Value> = replay
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<_>>()?;
    assert!(replay.iter().all(|e| e["seq"].as_i64().unwrap() > after));
    assert_eq!(replay.last().unwrap()["status"], last["status"]);
    assert!(!data.join("kernel-home/auth.json").exists());
    let settings: Value = client
        .get(format!("{address}/api/model-settings"))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(settings["has_api_key"], true);
    assert!(settings.get("api_key").is_none());
    assert!(!settings.to_string().contains("fixture-model-key"));
    child.kill().await?;
    fake.abort();
    Ok(())
}
