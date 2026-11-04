#![allow(clippy::unwrap_used)] // Failed fixture invariants should fail the test.
#![cfg(feature = "app-server")]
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
fn production_binary_reports_app_server_before_startup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path().join("untouched");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
        .arg("--data")
        .arg(&data)
        .arg("--build-info")
        .output()?;
    ensure!(output.status.success(), "build information failed");
    let value: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["app_server"], true);
    assert!(!data.exists());
    Ok(())
}

struct FakeModel {
    counter: AtomicUsize,
    mcp_calls: AtomicUsize,
    mode: &'static str,
    rate_limited_at: std::sync::Mutex<Option<std::time::Instant>>,
}
async fn model(
    State(state): State<Arc<FakeModel>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer fixture-model-key");
    let mut index = state.counter.fetch_add(1, Ordering::SeqCst);
    if state.mode == "provider-rate-limit-once" {
        if index == 0 {
            *state.rate_limited_at.lock().unwrap() = Some(std::time::Instant::now());
            return (
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                [("retry-after", "2")],
                Json(json!({"error":{"message":"fixture rate limit"}})),
            )
                .into_response();
        }
        if index == 1 {
            assert!(
                state.rate_limited_at.lock().unwrap().unwrap().elapsed()
                    >= std::time::Duration::from_millis(1800),
                "gateway dropped provider Retry-After"
            );
        }
        index -= 1;
    }
    if state.mode == "review-variant" && request["tools"].is_null() {
        assert_eq!(request["model"], "fixture-review");
        assert_eq!(request["reasoning_effort"], "low");
        assert!(
            request["max_tokens"]
                .as_u64()
                .is_some_and(|n| n > 0 && n <= 512)
        );
    } else if state.mode == "child-model" {
        assert!(matches!(
            request["model"].as_str(),
            Some("fixture-model" | "fixture-small")
        ));
    } else {
        assert_eq!(request["model"], "fixture-model");
    }
    if state.mode == "provider-failed" && index >= 1 {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error":{"message":"fixture provider disconnected"}})),
        )
            .into_response();
    }
    if state.mode.starts_with("mcp-") {
        let tool_turns = if state.mode == "mcp-multi" { 2 } else { 1 };
        let message = if index < tool_turns {
            let (name, args) = if state.mode == "mcp-ptc" {
                let text = request["messages"].to_string();
                let external = regex::Regex::new("external_[a-f0-9]{24}")
                    .unwrap()
                    .find(&text)
                    .unwrap()
                    .as_str()
                    .to_string();
                (
                    "wb_run_code".to_string(),
                    json!({"code":format!("result = call_tool('{external}', {{'value':'x'}})")}),
                )
            } else {
                let name = request["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|t| {
                        t["function"]["name"]
                            .as_str()
                            .filter(|name| name.starts_with("wb_external_"))
                    })
                    .nth(index)
                    .unwrap();
                (name.to_string(), json!({"value":"x"}))
            };
            json!({"role":"assistant","tool_calls":[{"id":format!("mcp-call-{index}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
        } else {
            assert!(request["messages"].as_array().unwrap().iter().any(
                |m| m["role"] == "tool" && m["content"].to_string().contains("fixture-content")
            ));
            json!({"role":"assistant","content":"verified fixture-content"})
        };
        return Json(json!({"id":"fixture-mcp-model","choices":[{"index":0,"message":message,"finish_reason":if index<tool_turns{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
    }
    if state.mode.starts_with("review") && request["tools"].is_null() {
        return Json(json!({"id":"review","choices":[{"index":0,"message":{"role":"assistant","content":"{\"verdict\":\"satisfied\",\"feedback\":\"checked\"}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
    }
    if state.mode.starts_with("child") {
        let tools = request["tools"].as_array().unwrap();
        assert!(!tools.iter().any(|t| {
            t["function"]["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("wb_subagent"))
        }));
        assert!(!tools.iter().any(|t| matches!(
            t["function"]["name"].as_str(),
            Some("exec_command" | "apply_patch" | "shell")
        )));
        let messages = request["messages"].as_array().unwrap();
        let child = messages
            .iter()
            .rfind(|m| m["role"] == "user")
            .is_some_and(|m| m["content"].to_string().contains("NATIVE_CHILD_TASK"));
        if child {
            if state.mode == "child-model" {
                assert_eq!(request["model"], "fixture-small");
                assert_eq!(request["reasoning_effort"], "low");
            }
            assert!(
                !tools
                    .iter()
                    .any(|tool| tool["function"]["name"]
                        .as_str()
                        .is_some_and(|name| name.starts_with("wb_browser_")
                            || name.starts_with("wb_computer_")
                            || name == "wb_read_user_terminal"))
            );
        }
        if !child {
            assert!(
                tools
                    .iter()
                    .any(|t| t["function"]["name"] == "nexus_agent_spawn_agent")
            );
        }
        let called = |name: &str| {
            messages
                .iter()
                .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
                .any(|call| call["function"]["name"] == name)
        };
        let tool_call = |name: &str, args: Value, id: &str| json!({"role":"assistant","content":null,"tool_calls":[{"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]});
        let message = if child {
            if state.mode == "child-cancel" && !called("wb_run_command") {
                tool_call(
                    "wb_run_command",
                    json!({"command":"/bin/sh agent-cancel.sh","timeout":60}),
                    "child-command",
                )
            } else if state.mode == "child-ptc" && !called("wb_run_code") {
                tool_call(
                    "wb_run_code",
                    json!({"code":"result = call_tool('read_file', {'path': 'sample.txt'})"}),
                    "child-call",
                )
            } else if state.mode != "child-ptc" && !called("wb_read_file") {
                tool_call("wb_read_file", json!({"path":"sample.txt"}), "child-call")
            } else if state.mode == "child-edit" && !called("wb_apply_patch") {
                tool_call(
                    "wb_apply_patch",
                    json!({"path":"created.txt","old_text":"","new_text":"fixture-content"}),
                    "child-edit",
                )
            } else {
                assert!(
                    messages.iter().any(|m| m["role"] == "tool"
                        && m["content"].to_string().contains("fixture-content"))
                );
                json!({"role":"assistant","content":"verified fixture-content"})
            }
        } else if !called("nexus_agent_spawn_agent") {
            tool_call(
                "nexus_agent_spawn_agent",
                {
                    let mut args = json!({"task_name":"reader","message":"NATIVE_CHILD_TASK: Read sample.txt and report fixture-content.","fork_turns":if state.mode=="child-fork"{"all"}else{"none"}});
                    if state.mode == "child-model" {
                        args["model"] = json!("fixture-small");
                        args["reasoning_effort"] = json!("low");
                    }
                    args
                },
                "parent-call",
            )
        } else if state.mode == "child-parallel"
            && messages
                .iter()
                .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
                .filter(|call| call["function"]["name"] == "nexus_agent_spawn_agent")
                .count()
                < 2
        {
            tool_call(
                "nexus_agent_spawn_agent",
                json!({"task_name":"reader_two","message":"NATIVE_CHILD_TASK: Read sample.txt and report fixture-content.","fork_turns":"none"}),
                "parent-second",
            )
        } else if messages
            .iter()
            .filter(|m| {
                m["role"] == "user"
                    && m["content"]
                        .to_string()
                        .contains("verified fixture-content")
            })
            .count()
            < if state.mode == "child-parallel" { 2 } else { 1 }
        {
            tool_call(
                "nexus_agent_wait_agent",
                json!({"timeout_ms":1000}),
                &format!("wait-{index}"),
            )
        } else {
            json!({"role":"assistant","content":"verified fixture-content"})
        };
        let calls = message["tool_calls"].is_array();
        return Json(json!({"id":format!("chat-{index}"),"choices":[{"index":0,"message":message,"finish_reason":if calls{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
    }
    let message = if index == 0 {
        assert!(
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"]
                    == if matches!(state.mode, "ptc" | "skill-ptc") {
                        "wb_run_code"
                    } else if matches!(state.mode, "skill-native" | "skill-selected") {
                        "wb_skill"
                    } else if state.mode == "edit" {
                        "wb_apply_patch"
                    } else if state.mode == "sandbox" {
                        "wb_run_command"
                    } else {
                        "wb_read_file"
                    })
        );
        if state.mode.starts_with("skill-") {
            assert!(request["messages"].to_string().contains("local:audit"));
            assert!(
                request["messages"]
                    .to_string()
                    .contains("Build for AWS: ECS")
            );
        }
        if state.mode == "skill-selected" {
            let context = request["messages"].to_string();
            assert!(
                context.contains("<skill>"),
                "official injection missing: {context}"
            );
            assert!(context.contains("OFFICIAL_SKILL_BODY"));
            return Json(json!({"id":"selected-skill","choices":[{"index":0,"message":{"role":"assistant","content":"verified fixture-content"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})).into_response();
        }
        let (name, args) = match state.mode {
            "skill-native" => ("wb_skill", json!({"name":"local:audit"})),
            "skill-ptc" => (
                "wb_run_code",
                json!({"code":"result = call_tool('skill', {'name':'local:audit'})"}),
            ),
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
            json!({"role":"assistant","content":message["content"],"reasoning_content":"fixture-reasoning","tool_calls":[call]})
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
async fn mcp_endpoint(
    State(state): State<Arc<FakeModel>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer fixture-mcp-key");
    let result = match request["method"].as_str().unwrap() {
        "initialize" => {
            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
        }
        "notifications/initialized" => return axum::http::StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            json!({"tools":[{"name":"fixture","description":"fixture","inputSchema":{"type":"object","properties":{"value":{"type":"string"}}}}]})
        }
        "tools/call" => {
            state.mcp_calls.fetch_add(1, Ordering::SeqCst);
            json!({"content":[{"type":"text","text":"fixture-content"}]})
        }
        _ => return axum::http::StatusCode::BAD_REQUEST.into_response(),
    };
    (
        [("Mcp-Session-Id", "fixture")],
        Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result})),
    )
        .into_response()
}

async fn responses_model(
    State(state): State<Arc<FakeModel>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    if state.mode == "child-responses" {
        let chat = codex_workbench::gateway::chat_request(&request, "fixture-model").unwrap();
        let response = model(State(state), headers, Json(chat)).await;
        let bytes = axum::body::to_bytes(response.into_body(), 1_000_000)
            .await
            .unwrap();
        let chat: Value = serde_json::from_slice(&bytes).unwrap();
        let mut events = codex_workbench::gateway::response_events(&chat).unwrap();
        fn without_plaintext_marker(value: &mut Value) {
            match value {
                Value::Object(object) => {
                    object.remove("encrypted_function_args");
                    for value in object.values_mut() {
                        without_plaintext_marker(value);
                    }
                }
                Value::Array(values) => values.iter_mut().for_each(without_plaintext_marker),
                _ => {}
            }
        }
        events.iter_mut().for_each(without_plaintext_marker);
        return (
            [("content-type", "text/event-stream")],
            events
                .iter()
                .map(|event| format!("data: {event}\n\n"))
                .collect::<String>(),
        )
            .into_response();
    }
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
async fn embedded_kernel_honors_provider_retry_after_without_replaying_tools() -> Result<()> {
    scenario("provider-rate-limit-once", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ptc_runs_inside_rust_and_reuses_the_workspace_policy() -> Result<()> {
    scenario("ptc", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_skills_load_through_native_and_ptc_kernel_tools() -> Result<()> {
    scenario("skill-native", false).await?;
    scenario("skill-ptc", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_skill_selection_injects_without_a_model_tool_call_and_keeps_host_evidence()
-> Result<()> {
    scenario("skill-selected", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_mcp_keeps_native_ptc_approval_evidence_and_model_budget() -> Result<()> {
    scenario("mcp-native", false).await?;
    scenario("mcp-ptc", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_plugin_routes_two_mcp_connections_with_independent_host_approvals() -> Result<()> {
    scenario("mcp-multi", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_chat_drives_the_real_kernel() -> Result<()> {
    scenario("native", true).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_real_kernel_edits_inside_the_workspace_without_extra_approval() -> Result<()> {
    scenario("edit", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_commands_cannot_read_outside_the_workspace_or_environment_secrets() -> Result<()> {
    scenario("sandbox", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_use_kernel_delegation_and_the_workbench_tool_host() -> Result<()> {
    scenario("child", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_use_only_configured_model_variants_with_shared_host_authority() -> Result<()>
{
    scenario("child-model", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_inherit_ptc_tools() -> Result<()> {
    scenario("child-ptc", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_edit_with_the_same_workspace_authority() -> Result<()> {
    scenario("child-edit", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_full_history_forks_keep_the_tool_ceiling() -> Result<()> {
    scenario("child-fork", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_parallel_tools_keep_distinct_evidence_and_accounting() -> Result<()> {
    scenario("child-parallel", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_cancel_inflight_host_commands_before_terminal_commit() -> Result<()> {
    scenario("child-cancel", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_agents_work_with_responses_plaintext_messages() -> Result<()> {
    scenario("child-responses", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_responses_providers_drive_the_real_kernel() -> Result<()> {
    scenario("responses", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn complete_chat_endpoint_is_not_appended_twice() -> Result<()> {
    scenario("chat-full", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn complete_responses_endpoint_is_not_appended_twice() -> Result<()> {
    scenario("responses-full", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review_reuses_the_complete_provider_endpoint() -> Result<()> {
    scenario("review-full", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn provider_failure_after_a_tool_keeps_live_and_reloaded_details() -> Result<()> {
    scenario("provider-failed", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn independent_review_uses_the_own_provider() -> Result<()> {
    scenario("review", false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn independent_review_uses_the_configured_variant_caps_and_reasoning() -> Result<()> {
    scenario("review-variant", false).await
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
    if mode.starts_with("skill-") {
        let skill_dir = root.join(".agents/skills/audit");
        std::fs::create_dir_all(&skill_dir)?;
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\r\nname: audit\r\ndescription: Build for AWS: ECS\r\n---\r\nfixture-content OFFICIAL_SKILL_BODY",
        )?;
    }
    std::fs::write(
        root.join("agent-cancel.sh"),
        "/bin/sleep 30 &\nsleep_pid=$!\nprintf '%s %s' \"$$\" \"$sleep_pid\" > agent-started\nwait \"$sleep_pid\"\nprintf late > agent-late\n",
    )?;
    std::fs::write(temp.path().join("outside.txt"), "outside-secret")?;
    std::fs::write(root.join(".env.fixture"), "env-secret")?;
    let state = Arc::new(FakeModel {
        counter: AtomicUsize::new(0),
        mcp_calls: AtomicUsize::new(0),
        mode,
        rate_limited_at: std::sync::Mutex::new(None),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_url = format!("http://{}/v1", listener.local_addr()?);
    let service = Router::new()
        .route("/v1/chat/completions", post(model))
        .route("/v1/responses", post(responses_model))
        .route(
            "/v1/mcp",
            post(mcp_endpoint)
                .get(|| async { axum::http::StatusCode::METHOD_NOT_ALLOWED })
                .delete(|| async { axum::http::StatusCode::NO_CONTENT }),
        )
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
    let protocol = if mode.starts_with("responses") || mode == "child-responses" {
        "responses"
    } else {
        "chat"
    };
    let model_url = if mode.ends_with("-full") {
        format!(
            "{model_url}/{}",
            if protocol == "chat" {
                "chat/completions"
            } else {
                "responses"
            }
        )
    } else {
        model_url
    };
    let settings=client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture-model","base_url":model_url,"api_key":"fixture-model-key","protocol":protocol,"streaming":streaming,"stream_usage":streaming,"context_tokens":32000,"output_tokens":8192,"agent_model_selection":mode=="child-model","variants":if mode=="child-model"{json!([{"model":"fixture-small","reasoning_effort":"low"}])}else if mode=="review-variant"{json!([{"model":"fixture-review","reasoning_effort":"low","output_tokens":512}])}else{json!([])}})).send().await?;
    ensure!(
        settings.status().is_success(),
        "模型设置失败：{}",
        settings.text().await?
    );
    if mode == "review-variant" {
        let response = client
            .put(format!("{address}/api/runtime/profiles"))
            .json(&json!({"review":{"model":"fixture-review"}}))
            .send()
            .await?;
        ensure!(
            response.status().is_success(),
            "review profile setup failed: {}",
            response.text().await?
        );
    }
    if mode.starts_with("mcp-") {
        let connected = client.post(format!("{address}/api/integrations/plugins/mcp"))
            .json(&json!({"name":"fixture","url":format!("{model_url}/mcp"),"token":"fixture-mcp-key"})).send().await?;
        ensure!(
            connected.status().is_success(),
            "MCP setup failed: {}",
            connected.text().await?
        );
        if mode == "mcp-multi" {
            let installed: Value = connected.json().await?;
            let plugin_id = installed["id"]
                .as_str()
                .or_else(|| installed["plugin"]["id"].as_str())
                .ok_or_else(|| anyhow::anyhow!("installed plugin id missing"))?;
            let added = client.post(format!("{address}/api/integrations/plugins/{plugin_id}/connections"))
                .json(&json!({"reviewed":true,"name":"fixture-second","url":format!("{model_url}/mcp"),"token":"fixture-mcp-key"})).send().await?;
            ensure!(
                added.status().is_success(),
                "second MCP setup failed: {}",
                added.text().await?
            );
            let added: Value = added.json().await?;
            let connector_id = added["connector_id"].as_str().unwrap();
            let tested = client
                .post(format!(
                    "{address}/api/integrations/plugins/{plugin_id}/connections/{connector_id}/test"
                ))
                .json(&json!({}))
                .send()
                .await?;
            ensure!(
                tested.status().is_success(),
                "second MCP discovery failed: {}",
                tested.text().await?
            );
        }
    }
    let response=client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":if mode=="skill-selected"{"$audit Read sample.txt and report its contents."}else{"Read sample.txt and report its contents."},"thread_id":"fixture-thread","permission_mode":if mode=="child-cancel"{"full-access"}else if mode.starts_with("mcp-") || matches!(mode,"edit"|"sandbox"|"child-edit"){"workspace-write"}else{"read-only"},"full_access_approved":mode=="child-cancel","execution_mode":if matches!(mode,"ptc"|"child-ptc"|"skill-ptc"|"mcp-ptc"){"ptc"}else{"native"},"review":mode.starts_with("review"),"acceptance":if mode=="review-failed"{json!([{"kind":"file_contains","path":"sample.txt","expected":"wrong-content","description":"objective"}])}else{json!([])}})).send().await?;
    ensure!(
        response.status().is_success(),
        "运行启动失败：{}",
        response.text().await?
    );
    use futures::StreamExt;
    let mut stream = response.bytes_stream();
    let mut raw = String::new();
    let mut pending = Vec::new();
    let mut mcp_approved = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        raw.push_str(&String::from_utf8_lossy(&chunk));
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line = pending.drain(..=end).collect::<Vec<_>>();
            let event: Value = serde_json::from_slice(&line)?;
            if event["kind"] == "approval_required" {
                if mode.starts_with("mcp-") {
                    assert_eq!(state.mcp_calls.load(Ordering::SeqCst), mcp_approved);
                }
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
                if mode.starts_with("mcp-") {
                    mcp_approved += 1;
                }
            }
            if mode == "child-cancel"
                && event["kind"] == "tool_call"
                && event["tool"] == "run_command"
            {
                if tokio::time::timeout(std::time::Duration::from_secs(10), async {
                    while !root.join("agent-started").exists() {
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                })
                .await
                .is_err()
                {
                    let database = rusqlite::Connection::open_with_flags(
                        data.join("workbench.sqlite"),
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                    )?;
                    let results = database
                        .prepare("SELECT name,phase,result FROM calls")?
                        .query_map([], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                            ))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    anyhow::bail!("child command did not start: {results:?}");
                }
                let cancelled = client
                    .post(format!(
                        "{address}/api/runs/{}/cancel",
                        event["run_id"].as_str().unwrap()
                    ))
                    .send()
                    .await?;
                ensure!(cancelled.status().is_success(), "cancel failed");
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
    if mode == "provider-rate-limit-once" {
        assert_eq!(state.counter.load(Ordering::SeqCst), 3);
        assert_eq!(
            events
                .iter()
                .filter(|event| event["kind"] == "tool_call" && event["tool"] == "read_file")
                .count(),
            1
        );
    }
    ensure!(
        last["kind"] == "run_complete"
            && last["status"]
                == if mode == "child-cancel" {
                    "cancelled"
                } else if mode == "provider-failed" {
                    "failed"
                } else if matches!(mode, "sandbox" | "review-failed") {
                    "needs_attention"
                } else {
                    "completed"
                },
        "内核未完成：{raw}"
    );
    if mode == "provider-failed" {
        assert!(last["elapsed_ms"].as_u64().is_some());
        let trace = last["run_trace"]["events"].as_array().unwrap();
        assert!(
            trace
                .iter()
                .any(|event| event["kind"] == "tool_output_delta"
                    && event["text"].as_str().unwrap().contains("fixture-content"))
        );
        assert!(trace.iter().any(|event| event["kind"] == "error"));
        let detail: Value = client
            .get(format!("{address}/api/threads/fixture-thread"))
            .send()
            .await?
            .json()
            .await?;
        assert!(
            detail["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["role"] == "assistant"
                    && message["run_trace"]["events"]
                        .as_array()
                        .is_some_and(|events| events
                            .iter()
                            .any(|event| event["kind"] == "tool_output_delta")))
        );
    } else if mode != "child-cancel" {
        assert!(last["result"].as_str().unwrap().contains("fixture-content"));
    }
    assert!(
        !last["result"]
            .as_str()
            .unwrap()
            .contains("Checking the workspace.")
    );
    if mode == "native" {
        let commentary = events
            .iter()
            .position(|event| {
                event["kind"] == "assistant_message_completed"
                    && event["phase"] == "commentary"
                    && event["text"] == "Checking the workspace."
            })
            .ok_or_else(|| anyhow::anyhow!("commentary must survive as an identified message"))?;
        let tool = events
            .iter()
            .position(|event| event["kind"] == "tool_call")
            .unwrap();
        let answer = events
            .iter()
            .position(|event| {
                event["kind"] == "assistant_message_completed"
                    && event["phase"] == "final_answer"
                    && event["text"] == "verified fixture-content"
            })
            .ok_or_else(|| anyhow::anyhow!("final answer must retain its phase"))?;
        assert!(commentary < tool && tool < answer);
        let item_id = &events[commentary]["item_id"];
        assert!(
            events
                .iter()
                .any(|event| event["kind"] == "assistant_message_started"
                    && &event["item_id"] == item_id)
        );
        assert!(
            events
                .iter()
                .any(|event| event["kind"] == "assistant_message_delta"
                    && &event["item_id"] == item_id
                    && event["text"] == "Checking the workspace.")
        );
        assert!(
            last["run_trace"]["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["kind"] == "assistant_message_completed"
                    && &event["item_id"] == item_id)
        );
    }
    assert!(events.iter().any(|e| e["kind"] == "tool_call"
        && e["tool"]
            == if mode.starts_with("mcp-") {
                // The connector identity is deliberately allocated by the host.
                events
                    .iter()
                    .find(|event| {
                        event["kind"] == "tool_call"
                            && event["tool"]
                                .as_str()
                                .is_some_and(|name| name.starts_with("external_"))
                    })
                    .unwrap()["tool"]
                    .as_str()
                    .unwrap()
            } else if mode.starts_with("skill-") {
                "skill"
            } else if mode == "edit" {
                "apply_patch"
            } else if mode == "sandbox" {
                "run_command"
            } else if mode.starts_with("child") {
                "spawn_agent"
            } else {
                "read_file"
            }));
    assert!(
        events
            .windows(2)
            .all(|w| w[0]["seq"].as_i64() < w[1]["seq"].as_i64())
    );
    if mode == "child-cancel" {
        assert!(root.join("agent-started").exists());
        assert!(!root.join("agent-late").exists());
        #[cfg(unix)]
        {
            let pids = std::fs::read_to_string(root.join("agent-started"))?
                .split_whitespace()
                .map(str::parse::<i32>)
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(pids.len(), 2);
            for pid in pids {
                ensure!(pid > 0, "invalid fixture process id");
                tokio::time::timeout(std::time::Duration::from_secs(3), async {
                    while unsafe { libc::kill(pid, 0) } == 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                })
                .await?;
            }
        }
        let run: Value = client
            .get(format!(
                "{address}/api/runs/{}",
                last["run_id"].as_str().unwrap()
            ))
            .send()
            .await?
            .json()
            .await?;
        assert!(
            !run["runtime_snapshot"]["progress"]["unknown"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        assert!(events.iter().any(|event| {
            event["kind"] == "tool_output_delta"
                && event["agent_id"].is_string()
                && event["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("\"outcome_unknown\":true"))
        }));
    } else if mode.starts_with("child") {
        let calls = state.counter.load(Ordering::SeqCst) as u64;
        assert!(calls >= 5);
        let run: Value = client
            .get(format!(
                "{address}/api/runs/{}",
                last["run_id"].as_str().unwrap()
            ))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(run["usage"]["total_tokens"], calls * 13);
        assert_eq!(run["usage"]["budget_used_tokens"], calls * 13);
        assert!(
            events
                .iter()
                .any(|event| event["kind"] == "tool_call" && event["agent_id"].is_string())
        );
        assert!(
            !events
                .iter()
                .any(|event| event["kind"] == "assistant_message_completed"
                    && event["agent_id"].is_string())
        );
        if mode == "child-edit" {
            assert!(
                !events
                    .iter()
                    .any(|event| event["kind"] == "approval_required"
                        && event["agent_id"].is_string())
            );
        }
        let database = rusqlite::Connection::open_with_flags(
            data.join("workbench.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let archived: i64 = database.query_row(
            "SELECT count(*) FROM entities WHERE kind='context_archive' AND id LIKE ?",
            [format!("{}:%", last["run_id"].as_str().unwrap())],
            |row| row.get(0),
        )?;
        assert_eq!(
            u64::try_from(archived)?,
            calls,
            "concurrent model requests overwrote context evidence"
        );
        if mode == "child-parallel" {
            let agents = events
                .iter()
                .filter(|event| event["kind"] == "tool_call" && event["tool"] == "read_file")
                .filter_map(|event| event["agent_id"].as_str())
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(agents.len(), 2);
        }
        let threads: Value = client
            .get(format!("{address}/api/threads"))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(threads["threads"].as_array().unwrap().len(), 1);
    } else {
        assert_eq!(
            state.counter.load(Ordering::SeqCst),
            if mode.starts_with("review")
                || matches!(mode, "provider-rate-limit-once" | "mcp-multi")
            {
                3
            } else if mode == "skill-selected" {
                1
            } else {
                2
            }
        );
    }
    if matches!(mode, "edit" | "child-edit") {
        assert_eq!(
            std::fs::read_to_string(root.join("created.txt"))?,
            "fixture-content"
        );
    }
    if mode.starts_with("mcp-") {
        let calls = if mode == "mcp-multi" { 2 } else { 1 };
        assert_eq!(state.mcp_calls.load(Ordering::SeqCst), calls);
        assert_eq!(
            events
                .iter()
                .filter(|event| event["kind"] == "approval_required")
                .count(),
            calls
        );
        assert!(!raw.contains("fixture-mcp-key"));
        let run: Value = client
            .get(format!(
                "{address}/api/runs/{}",
                last["run_id"].as_str().unwrap()
            ))
            .send()
            .await?
            .json()
            .await?;
        let tokens = if mode == "mcp-multi" { 39 } else { 26 };
        assert_eq!(run["usage"]["total_tokens"], tokens);
        assert_eq!(run["usage"]["budget_used_tokens"], tokens);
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
