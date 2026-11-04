#![allow(clippy::unwrap_used)] // Fixture invariants should fail the test.
#![cfg(feature = "app-server")]
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    extract::{Query, State},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

struct Fixture {
    model_calls: AtomicUsize,
    submits: AtomicUsize,
    base: String,
    ptc: bool,
    cancel: bool,
    resumed: bool,
    provider_failed: bool,
}
async fn form(State(state): State<Arc<Fixture>>) -> Html<String> {
    Html(if state.cancel {
        "<title>Waiting</title><button disabled onclick=\"fetch('/submit?name=late')\">Submit</button><script>setTimeout(()=>document.querySelector('button').disabled=false,4000)</script>".into()
    } else {
        // Large real page: navigation links must not crowd actionable controls
        // or the revision out of the model's projected tool result.
        (0..90)
            .map(|index| format!("<a href='#nav{index}'>Navigation {index}</a>"))
            .collect::<String>()
            + "<title>Form</title><form action='/submit'><label>Name<input name='name'></label><button>Save</button></form><p>"
            + &"玉观音搜索结果及页面正文 ".repeat(1600)
            + "</p>"
    })
}
async fn submit(
    State(state): State<Arc<Fixture>>,
    Query(query): Query<HashMap<String, String>>,
) -> Html<String> {
    state.submits.fetch_add(1, Ordering::SeqCst);
    Html(format!(
        "<title>Result</title><h1>Saved {}</h1>",
        query.get("name").unwrap()
    ))
}
async fn model(State(state): State<Arc<Fixture>>, Json(input): Json<Value>) -> Response {
    let messages = input["messages"].as_array().unwrap();
    let prompt = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "user")
        .unwrap()["content"]
        .as_str()
        .unwrap();
    if prompt == "legacy-seed" {
        return Json(
            json!({"choices":[{"message":{"role":"assistant","content":"Legacy conversation has no browser tools."},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
        ).into_response();
    }
    if state.resumed {
        assert!(messages.iter().any(|message| {
            message["role"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains("legacy-tool-catalog"))
        }));
        let current = messages
            .iter()
            .rev()
            .filter(|message| message["role"] == "system")
            .filter_map(|message| message["content"].as_str())
            .find(|text| text.contains("当前运行能力与规则"));
        assert!(
            current.is_some(),
            "resumed model request must receive the current capability snapshot"
        );
        let current = current.unwrap();
        let catalog_line = current
            .lines()
            .find(|line| line.contains("工具目录："))
            .unwrap();
        let catalog: Vec<Value> =
            serde_json::from_str(catalog_line.split_once("工具目录：").unwrap().1).unwrap();
        assert!(
            catalog
                .iter()
                .any(|tool| tool["name"] == "browser_snapshot")
        );
        let can_navigate = catalog
            .iter()
            .any(|tool| tool["name"] == "browser_navigate");
        if prompt == "readonly-probe" {
            assert!(
                !can_navigate,
                "permission downgrade must remove navigation from the current PTC catalog"
            );
            assert!(!catalog.iter().any(|tool| tool["name"] == "browser_fill"));
            return Json(
                json!({"choices":[{"message":{"role":"assistant","content":"Current browser capability is read-only."},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
            ).into_response();
        }
        assert!(
            can_navigate,
            "old conversation must gain the installed browser tool"
        );
    }
    let round = state.model_calls.fetch_add(1, Ordering::SeqCst);
    let latest = input["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "tool")
        .map(|message| {
            serde_json::from_str::<Value>(message["content"].as_str().unwrap()).unwrap()
        });
    let snapshot = latest.as_ref().map(|value| {
        assert_ne!(value["ok"], false, "{value}");
        let mut result = &value["result"];
        while result["revision"].is_null() && !result["result"].is_null() {
            result = &result["result"];
        }
        result
    });
    if round == 1 && !state.cancel {
        assert_eq!(
            latest.as_ref().unwrap()["offloaded"],
            true,
            "large browser snapshot must exercise projection"
        );
        assert!(latest.as_ref().unwrap().to_string().len() <= 8000);
        assert!(snapshot.unwrap()["revision"].is_string());
    }
    let next = match round {
        0 => Some((
            "browser_navigate",
            json!({"url":format!("{}/form",state.base)}),
        )),
        1 if state.cancel => {
            let snapshot = snapshot.unwrap();
            Some((
                "browser_click",
                json!({"revision":snapshot["revision"],"target":snapshot["elements"][0]["target"]}),
            ))
        }
        1 | 2 => {
            let snapshot = snapshot.unwrap();
            let tag = if round == 1 { "input" } else { "button" };
            let target = &snapshot["elements"]
                .as_array()
                .unwrap()
                .iter()
                .find(|element| element["tag"] == tag)
                .unwrap()["target"];
            let mut args = json!({"revision":snapshot["revision"],"target":target});
            if round == 1 {
                args["value"] = json!("Alice");
            }
            Some((
                if round == 1 {
                    "browser_fill"
                } else {
                    "browser_click"
                },
                args,
            ))
        }
        3 => {
            assert!(
                snapshot.unwrap()["tree"]
                    .as_str()
                    .unwrap()
                    .contains("Saved Alice")
            );
            Some(("browser_snapshot", json!({})))
        }
        _ => {
            assert!(
                snapshot.unwrap()["tree"]
                    .as_str()
                    .unwrap()
                    .contains("Saved Alice")
            );
            None
        }
    };
    let has_tools = next.is_some();
    if state.provider_failed && !has_tools {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Json(json!({"error":{"message":"fixture model failure after browser submit"}})),
        )
            .into_response();
    }
    let message = if let Some((tool, args)) = next {
        let (name, args) = if state.ptc {
            (
                "wb_run_code".to_string(),
                json!({"code":format!("result = call_tool('{tool}', {args})")}),
            )
        } else {
            (format!("wb_{tool}"), args)
        };
        assert!(
            input["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == name)
        );
        json!({"role":"assistant","tool_calls":[{"id":format!("browser-call-{round}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    } else {
        json!({"role":"assistant","content":"Observed Saved Alice on the result page."})
    };
    Json(
        json!({"id":format!("fixture-{round}"),"choices":[{"index":0,"message":message,"finish_reason":if has_tools{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    ).into_response()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_kernel_completes_a_real_browser_form_and_records_evidence() -> Result<()> {
    scenario(false, false, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ptc_reuses_the_same_browser_approval_and_execution_boundary() -> Result<()> {
    scenario(true, false, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_ptc_chat_receives_browser_tools_and_refreshes_permissions_on_resume() -> Result<()> {
    scenario(true, false, true).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_a_browser_action_stops_late_submission_and_preserves_unknown_outcome()
-> Result<()> {
    scenario(false, true, false).await
}
async fn scenario(ptc: bool, cancel: bool, resumed: bool) -> Result<()> {
    scenario_with_failure(ptc, cancel, resumed, false).await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn provider_failure_preserves_completed_browser_page_for_preview_and_takeover() -> Result<()>
{
    scenario_with_failure(true, false, false, true).await
}
async fn scenario_with_failure(
    ptc: bool,
    cancel: bool,
    resumed: bool,
    provider_failed: bool,
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    std::fs::create_dir(&root)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let state = Arc::new(Fixture {
        model_calls: AtomicUsize::new(0),
        submits: AtomicUsize::new(0),
        base: format!("http://{}", listener.local_addr()?),
        ptc,
        cancel,
        resumed,
        provider_failed,
    });
    let routes = Router::new()
        .route("/form", get(form))
        .route("/submit", get(submit))
        .route("/v1/chat/completions", post(model))
        .with_state(state.clone());
    let fixture = tokio::spawn(async move { axum::serve(listener, routes).await });
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"));
    command
        .args(["--port", "0", "--workspace"])
        .arg(&root)
        .arg("--data")
        .arg(temp.path().join("data"))
        .arg("--web")
        .arg(temp.path())
        .env("WORKBENCH_BROWSER_HEADLESS", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    let mac_chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    if std::env::var_os("WORKBENCH_BROWSER_EXECUTABLE_PATH").is_none()
        && std::path::Path::new(mac_chrome).is_file()
    {
        command.env("WORKBENCH_BROWSER_EXECUTABLE_PATH", mac_chrome);
    }
    let mut child = command.spawn()?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
        .await??
        .unwrap();
    let address = line.split('：').nth(1).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(45))
        .build()?;
    let response = client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture-browser","base_url":format!("{}/v1",state.base),"protocol":"chat","context_tokens":64000,"output_tokens":8192})).send().await?;
    ensure!(response.status().is_success(), "{}", response.text().await?);
    if resumed {
        let response = client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"legacy-seed","thread_id":"browser-fixture","permission_mode":"workspace-write","execution_mode":"ptc"})).send().await?;
        ensure!(response.status().is_success(), "{}", response.text().await?);
        let raw = response.text().await?;
        assert!(raw.contains("\"status\":\"completed\""), "{raw}");
        // Simulate history written before the browser feature shipped. Preserve
        // the real rollout/turn baseline so this exercises the cold-resume path.
        let database = rusqlite::Connection::open_with_flags(
            temp.path().join("data/workbench.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let path: String = database.query_row(
            "SELECT json_extract(value,'$.rollout') FROM entities WHERE kind='kernel_thread' AND id='browser-fixture'",
            [], |row| row.get(0),
        )?;
        let mut replaced = false;
        let history = std::fs::read_to_string(&path)?.lines().map(|line| {
            let mut item: Value = serde_json::from_str(line).unwrap();
            if item["type"] == "response_item" && item["payload"]["role"] == "developer"
                && item["payload"]["content"].to_string().contains("当前运行能力与规则") {
                item["payload"]["content"] = json!([{"type":"input_text","text":"legacy-tool-catalog: PTC only supports read_file and run_command. No browser tools exist."}]);
                replaced = true;
            }
            item.to_string()
        }).collect::<Vec<_>>().join("\n") + "\n";
        assert!(replaced, "seed must persist the real developer context");
        std::fs::write(path, history)?;
    }
    let response = client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"Open the form, enter Alice, save, then inspect and report the result.","thread_id":"browser-fixture","permission_mode":"workspace-write","execution_mode":if ptc{"ptc"}else{"native"}})).send().await?;
    ensure!(response.status().is_success(), "{}", response.text().await?);
    let mut stream = response.bytes_stream();
    let mut pending = Vec::new();
    let mut events = Vec::<Value>::new();
    let mut approvals = 0;
    let mut cancel_sent = false;
    while let Some(chunk) = stream.next().await {
        pending.extend_from_slice(&chunk?);
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let event: Value = serde_json::from_slice(&pending.drain(..=end).collect::<Vec<_>>())?;
            if event["kind"] == "approval_required" {
                approvals += 1;
                assert_eq!(state.submits.load(Ordering::SeqCst), 0);
                let response = client
                    .post(format!(
                        "{address}/api/approvals/{}",
                        event["approval_id"].as_str().unwrap()
                    ))
                    .json(&json!({"approved":true,"scope":"once"}))
                    .send()
                    .await?;
                ensure!(response.status().is_success(), "approval failed");
                if cancel && event["tool"] == "browser_click" {
                    // The service is already warm. Give the disabled-button
                    // action time to enter Playwright's actionability wait.
                    let run = event["run_id"].as_str().unwrap().to_string();
                    let client = client.clone();
                    let address = address.to_string();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        client
                            .post(format!("{address}/api/runs/{run}/cancel"))
                            .send()
                            .await
                            .unwrap();
                    });
                    cancel_sent = true;
                }
            }
            events.push(event);
        }
    }
    let last = events.last().unwrap();
    assert_eq!(last["kind"], "run_complete", "{events:?}");
    let rid = last["run_id"].as_str().unwrap();
    if cancel {
        assert!(cancel_sent);
        assert_eq!(last["status"], "cancelled", "{events:?}");
        let run: Value = client
            .get(format!("{address}/api/runs/{rid}"))
            .send()
            .await?
            .json()
            .await?;
        assert!(
            !run["runtime_snapshot"]["progress"]["unknown"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{run}"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(state.submits.load(Ordering::SeqCst), 0);
    } else {
        assert_eq!(
            last["status"],
            if provider_failed {
                "failed"
            } else {
                "completed"
            },
            "{events:?}"
        );
        assert_eq!(approvals, 3);
        assert_eq!(state.model_calls.load(Ordering::SeqCst), 5);
        assert_eq!(state.submits.load(Ordering::SeqCst), 1);
        assert!(
            events
                .iter()
                .any(|event| event["kind"] == "tool_output_delta"
                    && event["tool"] == "browser_snapshot"
                    && event["text"].as_str().unwrap().contains("Saved Alice"))
        );
        let replay = client
            .get(format!("{address}/api/runs/{rid}/events"))
            .send()
            .await?
            .text()
            .await?;
        assert!(replay.contains("Saved Alice"));
        if ptc {
            assert!(
                events
                    .iter()
                    .any(|event| event["kind"] == "tool_output_delta"
                        && event["tool"] == "run_code"
                        && event["text"]
                            .as_str()
                            .is_some_and(|text| text.len() > 40_000)),
                "PTC must preserve full large UTF-8 tool results"
            );
        }
        let view: Value = client
            .get(format!(
                "{address}/api/browser/browser-fixture?workspace_id=default"
            ))
            .send()
            .await?
            .json()
            .await?;
        assert_eq!(view["result"]["open"], true, "{view}");
        assert_eq!(view["result"]["busy"], false);
        assert!(
            view["result"]["image"]
                .as_str()
                .is_some_and(|image| image.starts_with("/9j/"))
        );
        if provider_failed {
            assert!(
                last["result"]
                    .as_str()
                    .unwrap()
                    .contains("浏览器页面已保留")
            );
            let response:Value=client.post(format!("{address}/api/browser/browser-fixture/input")).json(&json!({"workspace_id":"default","input_id":"takeover","action":"navigate","url":format!("{}/form",state.base)})).send().await?.json().await?;
            assert_eq!(response["ok"], true, "{response}");
        }
        if resumed {
            let response = client.post(format!("{address}/api/runs/stream")).json(&json!({"prompt":"readonly-probe","thread_id":"browser-fixture","permission_mode":"read-only","execution_mode":"ptc"})).send().await?;
            ensure!(response.status().is_success(), "{}", response.text().await?);
            let raw = response.text().await?;
            assert!(raw.contains("\"status\":\"completed\""), "{raw}");
            assert!(
                raw.contains("Current browser capability is read-only."),
                "{raw}"
            );
        }
    }
    // SIGINT verifies that Rust also shuts down its browser child.
    let status = tokio::process::Command::new("kill")
        .args(["-INT", &child.id().unwrap().to_string()])
        .status()
        .await?;
    ensure!(status.success(), "signal failed");
    tokio::time::timeout(Duration::from_secs(10), child.wait()).await??;
    fixture.abort();
    Ok(())
}
