#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)] // Fixture invariants fail the test.
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use codex_workbench::store::Store;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};

struct Model {
    mode: &'static str,
    requests: Mutex<Vec<Value>>,
}

async fn model(State(state): State<Arc<Model>>, Json(mut request): Json<Value>) -> Response {
    let responses = request.get("input").is_some();
    if responses {
        request = codex_workbench::gateway::chat_request(&request, "fixture").unwrap();
    }
    let index = {
        let mut requests = state.requests.lock().unwrap();
        let index = requests.len();
        requests.push(request.clone());
        index
    };
    let ptc = state.mode == "ptc";
    if index == 0 {
        let tools = request["tools"].as_array().unwrap();
        for native in ["update_plan", "request_user_input"] {
            assert!(
                tools.iter().any(|t| t["function"]["name"] == native),
                "missing {native}"
            );
        }
        assert!(!tools.iter().any(|t| matches!(
            t["function"]["name"].as_str(),
            Some("wb_todo_write" | "exec_command" | "apply_patch" | "shell")
        )));
    }
    let (name, args) = if state.mode == "transport-effect" && index == 1 {
        (
            "wb_run_command",
            json!({"command":"/bin/sh effect.sh","timeout":30}),
        )
    } else {
        match index {
            0 | 2 => {
                let status = if index == 0 { "pending" } else { "completed" };
                let step = if state.mode == "invalid-plan" {
                    "x".repeat(1501)
                } else {
                    "确认方案".into()
                };
                if ptc {
                    (
                        "wb_run_code",
                        json!({"code":format!("result = call_tool('todo_write', {{'items':[{{'content':'确认方案','status':'{status}'}}]}})")}),
                    )
                } else {
                    (
                        "update_plan",
                        json!({"explanation":"fixture plan","plan":[{"step":step,"status":status}]}),
                    )
                }
            }
            1 => {
                if ptc {
                    (
                        "wb_run_code",
                        json!({"code":"result = call_tool('ask_user_question', {'questions':[{'id':'choice','question':'请选择方案'}]})"}),
                    )
                } else {
                    let q = json!({"id":"choice","header":"方案","question":"请选择方案","options":[{"label":"A","description":"方案A"},{"label":"B","description":"方案B"}]});
                    let questions = if state.mode == "invalid-question" {
                        json!([q.clone(), q])
                    } else {
                        json!([q])
                    };
                    ("request_user_input", json!({"questions":questions}))
                }
            }
            3 => {
                let text = request["messages"].to_string();
                assert!(text.contains("自定义方案"));
                if !ptc {
                    assert!(text.contains("answers"));
                }
                if ptc {
                    (
                        "wb_run_code",
                        json!({"code":"result = call_tool('run_command', {'command':'touch created.txt','sandbox_permissions':'require_escalated','justification':'fixture must require separate approval'})"}),
                    )
                } else {
                    (
                        "wb_run_command",
                        json!({"command":"touch created.txt","sandbox_permissions":"require_escalated","justification":"fixture must require separate approval"}),
                    )
                }
            }
            _ => ("", Value::Null),
        }
    };
    let message = if name.is_empty()
        || state.mode == "unfinished" && index == 2
        || state.mode == "readonly" && index == 3
    {
        json!({"role":"assistant","content":"fixture completed"})
    } else {
        json!({"role":"assistant","tool_calls":[{"id":format!("control-{index}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    };
    let chat = json!({"id":"fixture","choices":[{"index":0,"message":message,"finish_reason":if message.get("tool_calls").is_some(){"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}});
    if responses {
        let events = codex_workbench::gateway::response_events(&chat).unwrap();
        (
            [("content-type", "text/event-stream")],
            events
                .iter()
                .map(|e| format!("data: {e}\n\n"))
                .collect::<String>(),
        )
            .into_response()
    } else {
        Json(chat).into_response()
    }
}

async fn scenario(mode: &'static str) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let data = temp.path().join("data");
    std::fs::create_dir_all(&root)?;
    std::fs::write(
        root.join("effect.sh"),
        "/bin/sleep 30 &\nsleep_pid=$!\nprintf '%s %s' \"$$\" \"$sleep_pid\" > effect-started\nwait \"$sleep_pid\"\nprintf late > effect-late\n",
    )?;
    let state = Arc::new(Model {
        mode,
        requests: Mutex::new(Vec::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let model_url = format!("http://{}/v1", listener.local_addr()?);
    let fake = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .route("/v1/responses", post(model))
                .with_state(state.clone()),
        )
        .into_future(),
    );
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
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(std::time::Duration::from_secs(15), stdout.next_line())
        .await??
        .unwrap();
    let address = line.split('：').nth(1).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let settings = client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture","base_url":model_url,"protocol":if mode=="responses"{"responses"}else{"chat"},"context_tokens":32000,"output_tokens":8192})).send().await?;
    ensure!(settings.status().is_success(), "{}", settings.text().await?);
    let stream = client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"Use the control tools.","thread_id":"controls","permission_mode":if mode=="readonly"{"read-only"}else if mode=="transport-effect"{"full-access"}else{"workspace-write"},"full_access_approved":mode=="transport-effect","execution_mode":if mode=="ptc"{"ptc"}else{"native"},"budget_seconds":if mode=="deadline"{2}else{30},"budget_tokens":100000})).send().await?;
    ensure!(stream.status().is_success(), "{}", stream.status());
    use futures::StreamExt;
    let mut stream = stream.bytes_stream();
    let mut pending = Vec::new();
    let mut events: Vec<Value> = Vec::new();
    let mut rid = String::new();
    let mut question_id = None;
    let mut rejected_approval = false;
    let mut restarted = false;
    'stream: while let Some(chunk) =
        tokio::time::timeout(std::time::Duration::from_secs(40), stream.next()).await?
    {
        pending.extend_from_slice(&chunk?);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line = pending.drain(..=end).collect::<Vec<_>>();
            let event: Value = serde_json::from_slice(&line)?;
            if let Some(id) = event["run_id"].as_str() {
                rid = id.into();
            }
            if event["kind"] == "user_question_required" {
                let id = event["question_request_id"].as_str().unwrap();
                question_id = Some(id.to_owned());
                let reloaded: Value = client
                    .get(format!("{address}/api/runs/{rid}"))
                    .send()
                    .await?
                    .json()
                    .await?;
                assert_eq!(reloaded["status"], "waiting");
                assert!(
                    reloaded["interactions"][0]["payload"]["questions"][0]["options"].is_array()
                );
                let forged=client.post(format!("{address}/kernel-callback/{rid}")).json(&json!({"action":"tool_start","call_id":"forged","tool":"update_plan","arguments":{"plan":[]}})).send().await?;
                assert!(
                    !forged.status().is_success(),
                    "unsigned callback must not change host state"
                );
                if mode == "transport-loss" {
                    let pid = events
                        .iter()
                        .find(|e| e["kind"] == "kernel_process_started")
                        .and_then(|e| e["pid"].as_u64())
                        .unwrap();
                    #[cfg(unix)]
                    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
                    continue;
                }
                if mode == "restart" {
                    child.kill().await?;
                    child.wait().await?;
                    restarted = true;
                    break 'stream;
                }
                let wrong = client
                    .post(format!("{address}/api/approvals/{id}"))
                    .json(&json!({"approved":true}))
                    .send()
                    .await?;
                assert!(!wrong.status().is_success());
                let incomplete = client
                    .post(format!("{address}/api/questions/{id}"))
                    .json(&json!({"answers":{}}))
                    .send()
                    .await?;
                assert!(!incomplete.status().is_success());
                if mode == "cancel" {
                    ensure!(
                        client
                            .post(format!("{address}/api/runs/{rid}/cancel"))
                            .send()
                            .await?
                            .status()
                            .is_success()
                    );
                } else if mode != "deadline" {
                    let answer = client
                        .post(format!("{address}/api/questions/{id}"))
                        .json(&json!({"answers":{"choice":"自定义方案"}}))
                        .send()
                        .await?;
                    ensure!(answer.status().is_success(), "{}", answer.text().await?);
                }
            }
            if mode == "transport-effect"
                && event["kind"] == "tool_call"
                && event["tool"] == "run_command"
            {
                tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    while !root.join("effect-started").exists() {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await?;
                let pid = events
                    .iter()
                    .find(|e| e["kind"] == "kernel_process_started")
                    .and_then(|e| e["pid"].as_u64())
                    .unwrap();
                #[cfg(unix)]
                assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGKILL) }, 0);
            }
            if event["kind"] == "approval_required" {
                assert_ne!(
                    mode, "transport-effect",
                    "full access must not request command approval"
                );
                rejected_approval = true;
                assert!(!root.join("created.txt").exists());
                let id = event["approval_id"].as_str().unwrap();
                let wrong = client
                    .post(format!("{address}/api/questions/{id}"))
                    .json(&json!({"answers":{"choice":"yes"}}))
                    .send()
                    .await?;
                assert!(!wrong.status().is_success());
                ensure!(
                    client
                        .post(format!("{address}/api/approvals/{id}"))
                        .json(&json!({"approved":false}))
                        .send()
                        .await?
                        .status()
                        .is_success()
                );
            }
            events.push(event);
        }
    }
    ensure!(!rid.is_empty(), "no run: {events:?}");
    if restarted {
        let app = codex_workbench::Workbench::open(data, root)?;
        assert_eq!(app.store.run(&rid)?["status"], "interrupted");
        assert_eq!(
            app.store
                .entity("interaction", &question_id.unwrap())?
                .unwrap()["status"],
            "interrupted"
        );
        assert_eq!(
            app.store.entity("todo", "controls")?.unwrap()["items"][0]["status"],
            "pending"
        );
        let calls = app.store.calls(&rid)?;
        assert!(
            calls
                .iter()
                .any(|c| c["name"] == "request_user_input" && c["phase"] == "executing")
        );
        assert!(
            calls
                .iter()
                .all(|c| codex_workbench::tools::read_only(c["name"].as_str().unwrap()))
        );
        assert_eq!(
            state.requests.lock().unwrap().len(),
            2,
            "no automatic replay after restart"
        );
        fake.abort();
        return Ok(());
    }
    let store = Store::open(&data.join("workbench.sqlite"))?;
    let calls = store.calls(&rid)?;
    assert!(!calls.is_empty(), "{events:?}");
    assert!(
        calls.iter().all(|c| c["phase"] == "finished"
            || mode == "transport-loss" && c["name"] == "request_user_input"),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c["call_id"] == "forged"));
    let kernel = events
        .iter()
        .find(|e| e["kind"] == "kernel_process_started")
        .unwrap();
    assert_eq!(kernel["engine"], "app-server");
    #[cfg(unix)]
    assert_ne!(
        unsafe { libc::kill(kernel["pid"].as_u64().unwrap() as i32, 0) },
        0,
        "owned app-server must be reaped before terminal result"
    );
    assert!(!root.join("created.txt").exists());
    let run = store.run(&rid)?;
    let requests = state.requests.lock().unwrap().len();
    assert_eq!(run["usage"]["total_tokens"], requests as u64 * 13);
    if matches!(
        mode,
        "cancel"
            | "deadline"
            | "invalid-plan"
            | "invalid-question"
            | "transport-loss"
            | "transport-effect"
    ) {
        assert_ne!(run["status"], "completed");
        assert!(requests <= 2);
        if matches!(mode, "transport-loss" | "transport-effect") {
            assert_eq!(run["status"], "failed");
        }
        if mode == "transport-effect" {
            let before = store.run(&rid)?;
            let history = client
                .get(format!("{address}/api/threads/controls/session"))
                .send()
                .await?;
            ensure!(history.status().is_success(), "{}", history.text().await?);
            assert_eq!(
                store.run(&rid)?,
                before,
                "reading native history cannot resolve unknown effects or change budgets/verdicts"
            );
            assert_eq!(store.calls(&rid)?, calls);
            let command = calls
                .iter()
                .find(|call| call["name"] == "run_command")
                .unwrap();
            assert_eq!(command["result"]["outcome_unknown"], true);
            assert!(
                !run["runtime_snapshot"]["progress"]["unknown"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            assert!(!root.join("effect-late").exists());
            #[cfg(unix)]
            for pid in std::fs::read_to_string(root.join("effect-started"))?.split_whitespace() {
                let pid = pid.parse::<i32>()?;
                tokio::time::timeout(std::time::Duration::from_secs(3), async {
                    while unsafe { libc::kill(pid, 0) } == 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await?;
            }
        }
        if mode == "invalid-plan" {
            assert!(store.entity("todo", "controls")?.is_none());
        }
        if mode.starts_with("invalid-") {
            assert!(store.entities("interaction")?.is_empty());
        }
    } else if mode == "unfinished" {
        assert_eq!(run["status"], "needs_attention");
        assert_eq!(
            store.entity("todo", "controls")?.unwrap()["items"][0]["status"],
            "pending"
        );
    } else {
        assert_eq!(
            rejected_approval,
            mode != "readonly",
            "{mode}: question answer must not bypass explicit sandbox approval"
        );
        if mode == "readonly" {
            assert_eq!(run["status"], "completed");
        }
        assert_eq!(
            store.entity("todo", "controls")?.unwrap()["items"][0]["status"],
            "completed"
        );
        if mode != "ptc" {
            let answer = calls
                .iter()
                .find(|c| c["name"] == "request_user_input")
                .unwrap();
            assert_eq!(
                answer["result"]["result"]["answers"]["choice"]["answers"][0],
                "自定义方案"
            );
            assert!(
                events
                    .iter()
                    .any(|e| e["kind"] == "tool_output_delta" && e["tool"] == "update_plan")
            );
        }
    }
    if let Some(id) = question_id {
        let interaction = store.entity("interaction", &id)?.unwrap();
        assert_eq!(
            interaction["status"],
            if matches!(mode, "cancel" | "deadline" | "transport-loss") {
                "interrupted"
            } else {
                "answered"
            }
        );
        assert!(
            !client
                .post(format!("{address}/api/questions/{id}"))
                .json(&json!({"answers":{"choice":"late"}}))
                .send()
                .await?
                .status()
                .is_success()
        );
    }
    child.kill().await?;
    child.wait().await?;
    drop(store);
    let reopened = codex_workbench::Workbench::open(data, root)?;
    assert!(
        reopened
            .store
            .entities("interaction")?
            .iter()
            .all(|i| i["status"] != "pending")
    );
    fake.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_controls_preserve_chat_responses_ptc_persistence_evidence_and_approval()
-> Result<()> {
    for mode in ["native", "responses", "ptc", "unfinished", "readonly"] {
        scenario(mode).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_questions_cancel_and_expire_without_late_answers() -> Result<()> {
    for mode in ["cancel", "deadline", "restart", "transport-loss"] {
        scenario(mode).await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_controls_reject_host_limit_and_ambiguous_question_ids() -> Result<()> {
    for mode in ["invalid-plan", "invalid-question"] {
        scenario(mode).await?;
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn app_server_loss_during_a_mutable_command_stops_descendants_and_keeps_unknown_evidence()
-> Result<()> {
    scenario("transport-effect").await
}
