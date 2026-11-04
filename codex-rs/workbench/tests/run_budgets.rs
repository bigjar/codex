#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]
use anyhow::{Result, ensure};
use axum::{Json, Router, extract::State, routing::post};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Default)]
struct Model {
    calls: AtomicUsize,
}
async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Json<Value> {
    let index = state.calls.fetch_add(1, Ordering::SeqCst);
    let prompt = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|m| m["role"] == "user")
        .unwrap()["content"]
        .to_string();
    if prompt.contains("TIME_LIMIT") {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let repeated_tool = prompt.contains("LONG_LOOP") && index < 66;
    let message = if repeated_tool {
        json!({"role":"assistant","tool_calls":[{"id":format!("read-{index}"),"type":"function","function":{"name":"wb_read_file","arguments":"{\"path\":\"sample.txt\"}"}}]})
    } else {
        json!({"role":"assistant","content":"BUDGET_FIXTURE_COMPLETED"})
    };
    Json(
        json!({"id":format!("model-{index}"),"choices":[{"index":0,"message":message,"finish_reason":if repeated_tool{"tool_calls"}else{"stop"}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    )
}
struct Host {
    child: tokio::process::Child,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    temp: tempfile::TempDir,
    address: String,
    client: reqwest::Client,
    model: Arc<Model>,
}
impl Host {
    async fn start() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("workspace");
        std::fs::create_dir(&root)?;
        std::fs::write(root.join("sample.txt"), "unchanged fixture")?;
        let state = Arc::new(Model::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1", listener.local_addr()?);
        let router = Router::new()
            .route("/v1/chat/completions", post(model))
            .with_state(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let binary = std::env::var_os("WORKBENCH_BUDGET_TEST_BIN")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_codex-workbench").into());
        let mut child = tokio::process::Command::new(binary)
            .args(["--port", "0", "--workspace"])
            .arg(&root)
            .arg("--data")
            .arg(temp.path().join("data"))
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
        let address = line.split('：').nth(1).unwrap().to_owned();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(60))
            .build()?;
        let response=client.put(format!("{address}/api/model-settings")).json(&json!({"provider":"fixture","model":"fixture","base_url":url,"protocol":"chat","context_tokens":32000,"output_tokens":8192})).send().await?;
        ensure!(response.status().is_success(), "model configuration failed");
        Ok(Self {
            child,
            server,
            temp,
            address,
            client,
            model: state,
        })
    }
    async fn run(&self, prompt: &str, extra: Value) -> Result<Vec<Value>> {
        let mut request = json!({"thread_id":"budget-thread","prompt":prompt,"execution_mode":"native","permission_mode":"read-only"});
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        let response = self
            .client
            .post(format!("{}/api/runs/stream", self.address))
            .json(&request)
            .send()
            .await?;
        ensure!(
            response.status().is_success(),
            "request failed: {}",
            response.text().await?
        );
        response
            .text()
            .await?
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_str(line).map_err(Into::into))
            .collect()
    }
    async fn record(&self, events: &[Value]) -> Result<Value> {
        let id = events
            .iter()
            .find_map(|event| event["run_id"].as_str())
            .unwrap();
        Ok(self
            .client
            .get(format!("{}/api/runs/{id}", self.address))
            .send()
            .await?
            .json()
            .await?)
    }
    async fn stop(mut self) -> Result<()> {
        #[cfg(unix)]
        unsafe {
            libc::kill(self.child.id().unwrap() as i32, libc::SIGINT);
        }
        #[cfg(not(unix))]
        self.child.start_kill()?;
        tokio::time::timeout(Duration::from_secs(15), self.child.wait()).await??;
        self.server.abort();
        Ok(())
    }
}
#[tokio::test]
async fn repeated_tools_can_pass_64_requests_and_a_new_run_resets_only_run_counters() -> Result<()>
{
    let host = Host::start().await?;
    let events = host.run("LONG_LOOP", json!({})).await?;
    assert!(
        events
            .iter()
            .any(|e| e["kind"] == "run_complete" && e["status"] == "completed"),
        "{events:?}"
    );
    let rounds = events
        .iter()
        .filter(|e| e["kind"] == "agent_round_started")
        .map(|e| e["round"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rounds, (1..=67).collect::<Vec<_>>());
    assert_eq!(host.model.calls.load(Ordering::SeqCst), 67);
    let prior = host.record(&events).await?;
    assert_eq!(prior["usage"]["model_calls"], 67);
    assert_eq!(prior["request"]["budget_seconds"], 0);
    let connection = rusqlite::Connection::open(host.temp.path().join("data/workbench.sqlite"))?;
    let mut snapshot = prior["runtime_snapshot"].clone();
    snapshot["progress"]["round"] = json!(650);
    snapshot["progress"]["stalled_rounds"] = json!(4);
    snapshot["progress"]["round_has_tools"] = json!(true);
    snapshot["progress"]["round_has_progress"] = json!(false);
    snapshot["progress"]["unknown"] = json!(["run_command:uncertain-prior-effect"]);
    snapshot["progress"]["passed_checks"] = json!(["stale-check"]);
    connection.execute(
        "UPDATE runs SET status='paused',snapshot=? WHERE id=?",
        rusqlite::params![snapshot.to_string(), prior["id"].as_str().unwrap()],
    )?;
    let next_events = host.run("FOLLOWUP", json!({})).await?;
    assert_eq!(
        next_events
            .iter()
            .find(|e| e["kind"] == "agent_round_started")
            .unwrap()["round"],
        1
    );
    let next = host.record(&next_events).await?;
    assert_eq!(
        next["parent_run_id"]
            .as_str()
            .or_else(|| next["parent_id"].as_str()),
        prior["id"].as_str()
    );
    assert_eq!(next["usage"]["model_calls"], 1);
    assert_eq!(next["usage"]["total_tokens"], 15);
    assert_eq!(next["runtime_snapshot"]["progress"]["stalled_rounds"], 0);
    assert!(
        next["runtime_snapshot"]["progress"]["unknown"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "run_command:uncertain-prior-effect")
    );
    assert!(
        next["runtime_snapshot"]["progress"]["passed_checks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let old = host.record(&events).await?;
    assert_eq!(old["usage"], prior["usage"]);
    let response = host
        .client
        .post(format!(
            "{}/api/runs/{}/resume",
            host.address,
            next["id"].as_str().unwrap()
        ))
        .json(&json!({"budget_tokens":200000}))
        .send()
        .await?;
    ensure!(
        response.status().is_success(),
        "resume rejected: {}",
        response.text().await?
    );
    let resumed: Value = response.json().await?;
    let resumed_id = resumed["run_id"].as_str().unwrap();
    let resumed = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let run: Value = host
                .client
                .get(format!("{}/api/runs/{resumed_id}", host.address))
                .send()
                .await?
                .json()
                .await?;
            if !matches!(run["status"].as_str(), Some("running" | "waiting")) {
                break Ok::<Value, anyhow::Error>(run);
            }
            tokio::time::sleep(Duration::from_millis(20)).await
        }
    })
    .await??;
    assert_eq!(resumed["runtime_snapshot"]["progress"]["round"], 1);
    assert_eq!(resumed["usage"]["model_calls"], 1);
    assert_eq!(resumed["usage"]["total_tokens"], 15);
    assert!(
        resumed["runtime_snapshot"]["progress"]["unknown"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "run_command:uncertain-prior-effect")
    );
    host.stop().await
}
#[tokio::test]
async fn explicit_token_and_time_budgets_still_pause_runs() -> Result<()> {
    let host = Host::start().await?;
    let token_events = host
        .run("TOKEN_LIMIT", json!({"budget_tokens":1000}))
        .await?;
    assert!(token_events.iter().any(|e| {
        e["kind"] == "error"
            && e["message"]
                .as_str()
                .is_some_and(|s| s.contains("预算不足"))
    }));
    assert_eq!(host.model.calls.load(Ordering::SeqCst), 0);
    let time_events = host.run("TIME_LIMIT", json!({"budget_seconds":1})).await?;
    assert!(
        time_events
            .iter()
            .any(|e| e["kind"] == "run_complete" && e["status"] == "paused")
    );
    let run = host.record(&time_events).await?;
    assert_eq!(run["request"]["budget_seconds"], 1);
    assert!(run["result"].as_str().unwrap().contains("时间预算"));
    host.stop().await
}
