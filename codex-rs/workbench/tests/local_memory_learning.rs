//! The writer must learn through the official extraction and consolidation
//! pipeline. Only source timestamps/origins are adjusted in this temporary
//! fixture; generated memory files are written by the kernel's actual tool.
#![cfg(feature = "app-server")]
#![allow(clippy::unwrap_used)]

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use codex_workbench::Workbench;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    future::IntoFuture,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const EXTRACT_MODEL: &str = "fixture-memory-extract";
const CONSOLIDATE_MODEL: &str = "fixture-memory-consolidate";
const LEARNED: &str = "NEXUS_AUTOMATICALLY_LEARNED_FIXTURE";
const SOURCE: &str = "ELIGIBLE_NEXUS_SOURCE_ONLY";
const SUMMARY: &str = "v1\n\n## User Profile\nNEXUS fixture user.\n\n## User preferences\nNEXUS_AUTOMATICALLY_LEARNED_FIXTURE\n\n## General Tips\nUse the temporary fixture workspace.\n\n## What's in Memory\nMEMORY.md records the eligible NEXUS conversation.\n";

struct Host {
    inner: Arc<Workbench>,
    child: tokio::process::Child,
    client: reqwest::Client,
    base: String,
}

impl Host {
    async fn start(inner: Arc<Workbench>) -> Result<Self> {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_codex-workbench"))
            .args(["--port", "0", "--data"])
            .arg(&inner.data)
            .arg("--workspace")
            .arg(&inner.default_workspace)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .kill_on_drop(true)
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line())
            .await??
            .context("product did not print its local address")?;
        let base = line
            .split('：')
            .nth(1)
            .with_context(|| format!("product address: {line}"))?
            .to_owned();
        Ok(Self {
            inner,
            child,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(60))
                .build()?,
            base,
        })
    }

    async fn api(&self, method: &str, path: &str, body: Value) -> Result<(u16, Value)> {
        let response = self
            .client
            .request(method.parse()?, format!("{}/api/{path}", self.base))
            .json(&body)
            .send()
            .await?;
        let status = response.status().as_u16();
        let text = response.text().await?;
        let value = serde_json::from_str(&text)
            .with_context(|| format!("{method} {path}: HTTP {status}: {text}"))?;
        Ok((status, value))
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Result<Value> {
        let (status, value) = self.api(method, path, body).await?;
        ensure!(
            (200..300).contains(&status),
            "{method} {path}: {status} {value}"
        );
        Ok(value)
    }

    async fn settings(&self, enabled: bool, generate: bool) -> Result<Value> {
        self.settings_with_budget(enabled, generate, 30000).await
    }

    async fn settings_with_budget(
        &self,
        enabled: bool,
        generate: bool,
        tokens: u64,
    ) -> Result<Value> {
        self.ok(
            "PUT",
            "runtime/local-memory",
            json!({
                "enabled":enabled,
                "use_memories":true,
                "generate_memories":generate,
                "version":"v1",
                "dedicated_tools":true,
                "disable_on_external_context":true,
                "extract_model":EXTRACT_MODEL,
                "consolidation_model":CONSOLIDATE_MODEL,
                "budget_tokens":tokens,
                "budget_seconds":45
            }),
        )
        .await
    }

    async fn run_chat(&self, thread: &str, prompt: &str) -> Result<String> {
        let response = self
            .client
            .post(format!("{}/api/runs/stream", self.base))
            .json(&json!({
                "thread_id":thread,
                "prompt":prompt,
                "execution_mode":"native",
                "permission_mode":"read-only",
                "budget_seconds":40
            }))
            .send()
            .await?;
        ensure!(response.status().is_success(), "{}", response.text().await?);
        let id = response.headers()["x-workbench-run-id"]
            .to_str()?
            .to_owned();
        drop(response);
        tokio::time::timeout(Duration::from_secs(45), async {
            loop {
                let run = self.inner.store.run(&id)?;
                if !matches!(run["status"].as_str(), Some("running" | "waiting")) {
                    ensure!(run["status"] == "completed", "{run}");
                    break Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await??;
        Ok(id)
    }

    fn home(&self) -> PathBuf {
        self.inner.data.join("kernel-home")
    }

    fn state_db(&self) -> Result<Connection> {
        let connection = Connection::open(sqlite_file(&self.home(), "state_")?)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        Ok(connection)
    }

    fn source_id(&self, thread: &str) -> Result<String> {
        let mapping = self
            .inner
            .store
            .entity("kernel_thread", thread)?
            .context("kernel thread mapping")?;
        let rollout = PathBuf::from(mapping["rollout"].as_str().context("rollout path")?);
        ensure!(
            rollout.starts_with(self.home()),
            "rollout escaped NEXUS home"
        );
        let meta = std::fs::read_to_string(rollout)?
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .find(|item| item["type"] == "session_meta")
            .context("rollout session metadata")?;
        ensure!(
            meta["payload"]["source"] == json!({"custom":"nexus"}),
            "{meta}"
        );
        Ok(mapping["id"]
            .as_str()
            .context("kernel thread ID")?
            .to_owned())
    }

    /// Age only synthetic source rows, after their actual foreground turn has
    /// finished. The normal product never receives a clock/idle bypass.
    fn age(&self, thread: &str, source: Option<&str>) -> Result<String> {
        let id = self.source_id(thread)?;
        let connection = self.state_db()?;
        let before: String =
            connection.query_row("SELECT source FROM threads WHERE id = ?1", [&id], |row| {
                row.get(0)
            })?;
        ensure!(
            before == "nexus"
                || serde_json::from_str::<Value>(&before).ok() == Some(json!({"custom":"nexus"})),
            "truthful source was not persisted: {before}"
        );
        let changed = connection.execute(
            "UPDATE threads SET updated_at_ms = ?1 WHERE id = ?2",
            params![chrono::Utc::now().timestamp_millis() - 7 * 3_600_000, &id],
        )?;
        ensure!(changed == 1);
        if let Some(source) = source {
            // Represents an old, truthful Exec rollout in this isolated fixture.
            // It must remain ineligible; no production origin is migrated.
            connection.execute(
                "UPDATE threads SET source = ?1 WHERE id = ?2",
                params![source, &id],
            )?;
        }
        Ok(id)
    }

    async fn start_learning(&self) -> Result<String> {
        let value = self
            .ok("POST", "runtime/local-memory/run", json!({}))
            .await?;
        Ok(value["id"]
            .as_str()
            .with_context(|| format!("{value}"))?
            .to_owned())
    }

    async fn wait_job(&self, id: &str) -> Result<Value> {
        tokio::time::timeout(Duration::from_secs(55), async {
            loop {
                let view = self
                    .ok("GET", "runtime/local-memory/jobs", Value::Null)
                    .await?;
                if let Some(job) = view["jobs"]
                    .as_array()
                    .context("job list")?
                    .iter()
                    .find(|job| job["id"] == id)
                    && matches!(
                        job["status"].as_str(),
                        Some("completed" | "failed" | "cancelled")
                    )
                {
                    break Ok::<_, anyhow::Error>(job.clone());
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await?
    }
}

fn sqlite_file(home: &Path, prefix: &str) -> Result<PathBuf> {
    std::fs::read_dir(home)?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".sqlite"))
        })
        .with_context(|| format!("missing {prefix} SQLite in {}", home.display()))
}

#[derive(Default)]
struct Model {
    requests: tokio::sync::Mutex<Vec<Value>>,
    invalid_extraction: AtomicBool,
    hold_extraction: AtomicBool,
    hold_consolidation: AtomicBool,
    retry_extract_once: AtomicBool,
    invalid_chat_final: AtomicU8,
    omit_usage: AtomicBool,
    outside: tokio::sync::Mutex<Option<PathBuf>>,
    release: tokio::sync::Notify,
}

impl Model {
    async fn requests_for(&self, model: &str) -> Vec<Value> {
        self.requests
            .lock()
            .await
            .iter()
            .filter(|request| request["model"] == model)
            .cloned()
            .collect()
    }

    async fn wait_model(&self, model: &str) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(20), async {
            while self.requests_for(model).await.is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        Ok(())
    }
}

fn model_response(state: &Model, request: &Value, text: &str, call: Option<Value>) -> Response {
    if request["messages"].is_array() {
        let mut message = match call {
            Some(call) => json!({"role":"assistant","content":null,"tool_calls":[{
                "id":"write-memory-artifacts",
                "type":"function",
                "function":{"name":call["name"],"arguments":call["arguments"]}
            }]}),
            None => json!({"role":"assistant","content":text}),
        };
        let finish = if message["tool_calls"].is_array() {
            message["reasoning_content"] = json!("MEMORY_BACKGROUND_REASONING_FIXTURE");
            "tool_calls"
        } else {
            "stop"
        };
        let mut result = json!({
            "choices":[{"index":0,"message":message,"finish_reason":finish}],
            "usage":{"prompt_tokens":100,"completion_tokens":100,"total_tokens":200}
        });
        if state.omit_usage.load(Ordering::SeqCst) {
            result.as_object_mut().unwrap().remove("usage");
        }
        return Json(result).into_response();
    }
    let item = match call {
        Some(call) => json!({
            "type":"function_call","id":"write-memory-artifacts",
            "call_id":"write-memory-artifacts","name":call["name"],
            "arguments":call["arguments"],"status":"completed"
        }),
        None => json!({
            "type":"message","id":"memory-fixture-answer","role":"assistant",
            "phase":"final_answer","status":"completed",
            "content":[{"type":"output_text","text":text,"annotations":[]}]
        }),
    };
    let mut events = [
        json!({"type":"response.created","response":{"id":"memory-fixture","status":"in_progress","output":[]}}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":"memory-fixture","status":"completed","output":[item],"usage":{"input_tokens":100,"output_tokens":100,"total_tokens":200}}}),
    ];
    if state.omit_usage.load(Ordering::SeqCst) {
        events[2]["response"]
            .as_object_mut()
            .unwrap()
            .remove("usage");
    }
    (
        [("content-type", "text/event-stream")],
        events
            .iter()
            .map(|event| format!("data: {event}\n\n"))
            .collect::<String>(),
    )
        .into_response()
}

async fn model(State(state): State<Arc<Model>>, Json(request): Json<Value>) -> Response {
    state.requests.lock().await.push(request.clone());
    if request["model"] == EXTRACT_MODEL {
        if state.retry_extract_once.swap(false, Ordering::SeqCst) {
            return (
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                [("retry-after", "1")],
                Json(json!({"error":{"message":"fixture transient throttling","type":"rate_limit_error"}})),
            ).into_response();
        }
        if state.hold_extraction.load(Ordering::SeqCst) {
            state.release.notified().await;
        }
        let output = if state.invalid_extraction.load(Ordering::SeqCst) {
            // Syntactically valid JSON still violates the official typed contract.
            json!({"raw_memory":42,"rollout_summary":"must not consolidate","rollout_slug":"bad"})
        } else {
            json!({"raw_memory":LEARNED,"rollout_summary":format!("The user stated {SOURCE}. Remember {LEARNED}."),"rollout_slug":"nexus-fixture"})
        };
        return model_response(&state, &request, &output.to_string(), None);
    }
    if request["model"] == CONSOLIDATE_MODEL {
        if state.hold_consolidation.load(Ordering::SeqCst) {
            state.release.notified().await;
        }
        if state.invalid_extraction.load(Ordering::SeqCst) {
            return model_response(
                &state,
                &request,
                "No valid extracted source was supplied; no memory was written.",
                None,
            );
        }
        let items = request[if request["messages"].is_array() {
            "messages"
        } else {
            "input"
        }]
        .as_array()
        .cloned()
        .unwrap_or_default();
        if items
            .iter()
            .any(|item| item["role"] == "tool" || item["type"] == "function_call_output")
        {
            let failure = state.invalid_chat_final.load(Ordering::SeqCst);
            if failure != 0 && request["messages"].is_array() {
                let mut result = json!({
                    "choices":[{"index":0,"message":{"role":"assistant","content":"Consolidation complete."},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":100,"completion_tokens":100,"total_tokens":200}
                });
                match failure {
                    1 => result["choices"][0]["finish_reason"] = json!("content_filter"),
                    2 => result["choices"][0]["message"]["refusal"] = json!("fixture refusal"),
                    3 => {
                        result["choices"][0]
                            .as_object_mut()
                            .unwrap()
                            .remove("finish_reason");
                    }
                    _ => unreachable!(),
                }
                return Json(result).into_response();
            }
            return model_response(&state, &request, "Consolidation complete.", None);
        }
        // This is the only fixture code that creates generated artifacts: the
        // official consolidation agent must execute this native tool call.
        let outside = state.outside.lock().await.clone().unwrap();
        let quoted = outside.to_string_lossy().replace('\'', "'\\''");
        let command = format!(
            "if cat '{quoted}' > /dev/null 2>&1; then printf '%s\\n' 'SANDBOX_READ_LEAK'; exit 81; fi\ncat > MEMORY.md <<'NEXUS_MEMORY_DETAIL_EOF'\n# Fixture memory\n{LEARNED}\nNEXUS_MEMORY_DETAIL_EOF\ncat > memory_summary.md <<'NEXUS_MEMORY_SUMMARY_EOF'\n{SUMMARY}NEXUS_MEMORY_SUMMARY_EOF\nprintf '%s\\n' 'NEXUS_SANDBOX_DENIED_OUTSIDE_READ'\n"
        );
        return model_response(
            &state,
            &request,
            "",
            Some(json!({
                "name":"exec_command",
                "arguments":json!({"cmd":command,"shell":"/bin/sh","login":false,"max_output_tokens":1000}).to_string()
            })),
        );
    }
    model_response(&state, &request, "Fixture conversation complete.", None)
}

struct Fixture {
    _temp: tempfile::TempDir,
    host: Host,
    model: Arc<Model>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    outside: PathBuf,
}

impl Fixture {
    async fn start(protocol: &str) -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let outside = temp.path().join("unrelated-home");
        std::fs::create_dir(&outside)?;
        std::fs::write(outside.join("sentinel"), "UNRELATED_HOME_UNCHANGED")?;
        let app = Workbench::open(temp.path().join("data"), root)?;
        let model = Arc::new(Model::default());
        *model.outside.lock().await = Some(outside.join("sentinel"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}/v1", listener.local_addr()?);
        let server = tokio::spawn(
            axum::serve(
                listener,
                Router::new()
                    .route("/v1/chat/completions", post(model_handler))
                    .route("/v1/responses", post(model_handler))
                    .with_state(model.clone()),
            )
            .into_future(),
        );
        let host = Host::start(app).await?;
        host.ok(
            "PUT",
            "model-settings",
            json!({
                "provider":"fixture","model":"fixture-main","base_url":base,
                "protocol":protocol,"streaming":false,"context_tokens":32000,"output_tokens":4000
            }),
        )
        .await?;
        host.settings(false, true).await?;
        Ok(Self {
            _temp: temp,
            host,
            model,
            server,
            outside,
        })
    }

    async fn stop(mut self) -> Result<()> {
        self.host.child.kill().await?;
        self.server.abort();
        assert_eq!(
            std::fs::read_to_string(self.outside.join("sentinel"))?,
            "UNRELATED_HOME_UNCHANGED"
        );
        Ok(())
    }
}

// Avoid shadowing the fixture's `model` binding at route construction.
async fn model_handler(state: State<Arc<Model>>, body: Json<Value>) -> Response {
    model(state, body).await
}

fn extraction_schema<'a>(request: &'a Value, protocol: &str) -> &'a Value {
    if protocol == "chat" {
        assert_eq!(
            request["response_format"]["type"], "json_schema",
            "{request}"
        );
        assert_eq!(request["response_format"]["json_schema"]["strict"], true);
        &request["response_format"]["json_schema"]["schema"]
    } else {
        assert_eq!(
            request["text"]["format"]["type"], "json_schema",
            "{request}"
        );
        assert_eq!(request["text"]["format"]["strict"], true);
        &request["text"]["format"]["schema"]
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn official_writer_learns_truthful_nexus_rollouts_and_next_chat_reads_them() -> Result<()> {
    for protocol in ["chat", "responses"] {
        let fixture = Fixture::start(protocol).await?;
        let host = &fixture.host;
        let fact = host
            .ok(
                "POST",
                "runtime/memories",
                json!({"content":"KEEP_MANUAL_FACT","reference":"fixture user"}),
            )
            .await?;
        let fact_id = fact["id"].as_str().context("manual fact ID")?;
        let original_fact = host.inner.store.entity("memory", fact_id)?;

        host.run_chat("eligible", SOURCE).await?;
        let eligible = host.age("eligible", None)?;
        host.run_chat("old-exec", "MUST_NOT_LEARN_OLD_EXEC").await?;
        let old_exec = host.age("old-exec", Some("exec"))?;
        host.run_chat("disabled", "MUST_NOT_LEARN_DISABLED_CHAT")
            .await?;
        let disabled = host.age("disabled", None)?;
        host.ok(
            "PUT",
            "threads/disabled/local-memory",
            json!({"generate_memories":false}),
        )
        .await?;
        host.run_chat("fresh", "MUST_NOT_LEARN_FRESH_NOT_IDLE")
            .await?;
        let fresh = host.source_id("fresh")?;
        assert!(!host.home().join("memories/MEMORY.md").exists());
        assert!(!host.home().join("memories/memory_summary.md").exists());
        assert!(fixture.model.requests_for(EXTRACT_MODEL).await.is_empty());

        host.settings(true, true).await?;
        let id = host.start_learning().await?;
        let job = host.wait_job(&id).await?;
        if job["status"] != "completed" {
            let requests = fixture.model.requests_for(CONSOLIDATE_MODEL).await;
            let outputs = requests
                .iter()
                .flat_map(|request| {
                    request[if protocol == "chat" {
                        "messages"
                    } else {
                        "input"
                    }]
                    .as_array()
                    .into_iter()
                    .flatten()
                })
                .filter(|item| item["role"] == "tool" || item["type"] == "function_call_output")
                .collect::<Vec<_>>();
            eprintln!("consolidation tool output evidence: {outputs:?}");
        }
        assert_eq!(job["status"], "completed", "{job}");
        assert_eq!(
            std::fs::read_to_string(host.home().join("memories/memory_summary.md"))?,
            SUMMARY
        );
        assert!(std::fs::read_to_string(host.home().join("memories/MEMORY.md"))?.contains(LEARNED));
        assert!(
            host.home().join("memories/.git").exists(),
            "official consolidation workspace baseline is required"
        );
        assert_eq!(host.inner.store.entity("memory", fact_id)?, original_fact);

        let extraction = fixture.model.requests_for(EXTRACT_MODEL).await;
        assert_eq!(extraction.len(), 1, "{extraction:?}");
        let schema = extraction_schema(&extraction[0], protocol);
        assert_eq!(schema["additionalProperties"], false);
        for key in ["raw_memory", "rollout_summary", "rollout_slug"] {
            assert!(schema["required"].as_array().unwrap().contains(&json!(key)));
        }
        let extracted_input = extraction[0].to_string();
        assert!(extracted_input.contains(SOURCE));
        for excluded in [
            "MUST_NOT_LEARN_OLD_EXEC",
            "MUST_NOT_LEARN_DISABLED_CHAT",
            "MUST_NOT_LEARN_FRESH_NOT_IDLE",
        ] {
            assert!(!extracted_input.contains(excluded), "{extracted_input}");
        }
        let memory_db = Connection::open(sqlite_file(&host.home(), "memories_")?)?;
        let extracted_ids = memory_db
            .prepare("SELECT thread_id FROM stage1_outputs")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert_eq!(extracted_ids, vec![eligible]);
        let (phase2_status, selected): (String, i64) = memory_db.query_row(
            "SELECT jobs.status, (SELECT COUNT(*) FROM stage1_outputs WHERE selected_for_phase2 = 1) FROM jobs WHERE kind = 'memory_consolidate_global' AND job_key = 'global'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(
            phase2_status, "done",
            "the official consolidation lease must finish"
        );
        assert_eq!(
            selected, 1,
            "the official writer must commit its source selection"
        );
        for excluded in [&old_exec, &disabled, &fresh] {
            assert!(!extracted_ids.contains(excluded));
        }
        let state_db = host.state_db()?;
        let disabled_mode: String = state_db.query_row(
            "SELECT memory_mode FROM threads WHERE id = ?1",
            [&disabled],
            |row| row.get(0),
        )?;
        assert_eq!(disabled_mode, "disabled");
        let old_source: String = state_db.query_row(
            "SELECT source FROM threads WHERE id = ?1",
            [&old_exec],
            |row| row.get(0),
        )?;
        assert_eq!(
            old_source, "exec",
            "source eligibility must not rewrite origins"
        );
        let consolidation = fixture.model.requests_for(CONSOLIDATE_MODEL).await;
        assert!(
            consolidation.len() >= 2,
            "native write tool must complete before final: {consolidation:?}"
        );
        assert!(
            consolidation[0]["tools"]
                .to_string()
                .contains("exec_command")
        );
        assert!(
            consolidation
                .last()
                .unwrap()
                .to_string()
                .contains("write-memory-artifacts")
        );
        let tool_outputs = consolidation.last().unwrap()[if protocol == "chat" {
            "messages"
        } else {
            "input"
        }]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "tool" || item["type"] == "function_call_output")
        .map(Value::to_string)
        .collect::<String>();
        assert!(tool_outputs.contains("NEXUS_SANDBOX_DENIED_OUTSIDE_READ"));
        assert!(!tool_outputs.contains("SANDBOX_READ_LEAK"));
        assert!(!tool_outputs.contains("UNRELATED_HOME_UNCHANGED"));
        if protocol == "chat" {
            assert!(
                consolidation.last().unwrap()["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|message| {
                        message["role"] == "assistant"
                            && message["tool_calls"].is_array()
                            && message["reasoning_content"] == "MEMORY_BACKGROUND_REASONING_FIXTURE"
                    }),
                "background tool reasoning must survive its own route"
            );
        }

        host.run_chat("new-reader", "Read the learned preference.")
            .await?;
        let foreground = fixture.model.requests_for("fixture-main").await;
        assert!(
            foreground.last().unwrap().to_string().contains(LEARNED),
            "new conversation must receive actual generated summary"
        );
        assert_eq!(host.inner.store.entity("memory", fact_id)?, original_fact);

        // Reset after stopping generation must clear only official artifacts and
        // extraction state. It is neither source deletion nor a facts migration.
        host.settings(false, false).await?;
        assert!(
            host.api(
                "POST",
                "runtime/local-memory/reset",
                json!({"confirmed":false})
            )
            .await?
            .0 >= 400
        );
        host.ok(
            "POST",
            "runtime/local-memory/reset",
            json!({"confirmed":true}),
        )
        .await?;
        assert!(!host.home().join("memories/memory_summary.md").exists());
        let count: i64 =
            memory_db.query_row("SELECT COUNT(*) FROM stage1_outputs", [], |row| row.get(0))?;
        assert_eq!(count, 0);
        assert_eq!(host.inner.store.entity("memory", fact_id)?, original_fact);
        assert!(
            host.inner
                .store
                .entity("kernel_thread", "eligible")?
                .is_some()
        );
        fixture.stop().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_extraction_never_creates_consolidated_memory() -> Result<()> {
    let fixture = Fixture::start("chat").await?;
    fixture
        .model
        .invalid_extraction
        .store(true, Ordering::SeqCst);
    fixture.host.run_chat("bad-output", SOURCE).await?;
    fixture.host.age("bad-output", None)?;
    fixture.host.settings(true, true).await?;
    let id = fixture.host.start_learning().await?;
    let _job = fixture.host.wait_job(&id).await?;
    assert_eq!(fixture.model.requests_for(EXTRACT_MODEL).await.len(), 1);
    // The official writer may run consolidation for workspace cleanup even
    // when extraction failed. The malformed payload must never become input.
    for request in fixture.model.requests_for(CONSOLIDATE_MODEL).await {
        assert!(!request.to_string().contains("must not consolidate"));
    }
    assert!(
        !fixture
            .host
            .home()
            .join("memories/memory_summary.md")
            .exists()
    );
    let database = Connection::open(sqlite_file(&fixture.host.home(), "memories_")?)?;
    let count: i64 =
        database.query_row("SELECT COUNT(*) FROM stage1_outputs", [], |row| row.get(0))?;
    assert_eq!(count, 0);
    fixture.host.settings(false, false).await?;
    fixture.stop().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_inflight_phases_joins_before_reset_and_keeps_manual_facts() -> Result<()> {
    for phase in [EXTRACT_MODEL, CONSOLIDATE_MODEL] {
        let fixture = Fixture::start("chat").await?;
        let host = &fixture.host;
        let fact = host
            .ok(
                "POST",
                "runtime/memories",
                json!({"content":"KEEP_ON_CANCEL","reference":"fixture"}),
            )
            .await?;
        let fact_id = fact["id"].as_str().unwrap();
        let original = host.inner.store.entity("memory", fact_id)?;
        host.run_chat("cancel-source", SOURCE).await?;
        host.age("cancel-source", None)?;
        if phase == EXTRACT_MODEL {
            fixture.model.hold_extraction.store(true, Ordering::SeqCst);
        } else {
            fixture
                .model
                .hold_consolidation
                .store(true, Ordering::SeqCst);
        }
        host.settings(true, true).await?;
        let id = host.start_learning().await?;
        fixture.model.wait_model(phase).await?;
        assert_eq!(
            host.start_learning().await?,
            id,
            "repeated start must reuse the running job"
        );
        tokio::time::timeout(
            Duration::from_secs(10),
            host.ok("POST", "runtime/local-memory/cancel", json!({})),
        )
        .await??;
        let job = host.wait_job(&id).await?;
        assert_eq!(job["status"], "cancelled", "{phase}: {job}");
        assert_eq!(job["threads_stopped"], true, "{phase}: {job}");
        host.settings(false, false).await?;
        host.ok(
            "POST",
            "runtime/local-memory/reset",
            json!({"confirmed":true}),
        )
        .await?;
        fixture.model.hold_extraction.store(false, Ordering::SeqCst);
        fixture
            .model
            .hold_consolidation
            .store(false, Ordering::SeqCst);
        fixture.model.release.notify_waiters();
        // A released old model response must not resurrect memory after reset.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let consolidations = fixture.model.requests_for(CONSOLIDATE_MODEL).await;
        assert_eq!(
            consolidations.len(),
            usize::from(phase == CONSOLIDATE_MODEL)
        );
        assert!(!host.home().join("memories/memory_summary.md").exists());
        let database = Connection::open(sqlite_file(&host.home(), "memories_")?)?;
        let outputs: i64 =
            database.query_row("SELECT COUNT(*) FROM stage1_outputs", [], |row| row.get(0))?;
        assert_eq!(
            outputs, 0,
            "{phase}: reset must finish clearing the real official state"
        );
        assert_eq!(host.inner.store.entity("memory", fact_id)?, original);
        fixture.stop().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn filtered_refused_or_incomplete_chat_final_cannot_commit_consolidation() -> Result<()> {
    for (failure, label) in [
        (1, "content_filter"),
        (2, "refusal"),
        (3, "missing_finish_reason"),
    ] {
        let fixture = Fixture::start("chat").await?;
        fixture.host.run_chat(label, SOURCE).await?;
        fixture.host.age(label, None)?;
        // Write valid artifacts first, then reject the final model response.
        // Files existing must not make an unsuccessful agent appear completed.
        fixture
            .model
            .invalid_chat_final
            .store(failure, Ordering::SeqCst);
        fixture
            .host
            .settings_with_budget(true, true, 200000)
            .await?;
        let id = fixture.host.start_learning().await?;
        let job = fixture.host.wait_job(&id).await?;
        assert_ne!(job["status"], "completed", "{label}: {job}");
        assert!(
            fixture
                .host
                .home()
                .join("memories/memory_summary.md")
                .is_file(),
            "{label}: native write should precede final rejection"
        );
        assert!(
            job["errors"]
                .as_array()
                .is_some_and(|errors| !errors.is_empty()),
            "{label}: {job}"
        );
        let database = Connection::open(sqlite_file(&fixture.host.home(), "memories_")?)?;
        let selected: i64 = database.query_row(
            "SELECT COUNT(*) FROM stage1_outputs WHERE selected_for_phase2 = 1",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(
            selected, 0,
            "{label}: rejected completion must not select extracted sources"
        );
        fixture.host.settings(false, false).await?;
        fixture.stop().await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transient_throttling_retries_successfully_and_keeps_attempt_evidence() -> Result<()> {
    let fixture = Fixture::start("chat").await?;
    fixture.host.run_chat("transient-429", SOURCE).await?;
    fixture.host.age("transient-429", None)?;
    fixture
        .model
        .retry_extract_once
        .store(true, Ordering::SeqCst);
    fixture
        .host
        .settings_with_budget(true, true, 100000)
        .await?;
    let id = fixture.host.start_learning().await?;
    let job = fixture.host.wait_job(&id).await?;
    assert_eq!(job["status"], "completed", "{job}");
    assert_eq!(
        fixture.model.requests_for(EXTRACT_MODEL).await.len(),
        2,
        "the official model client should retry the 429 once"
    );
    assert!(
        job["attempt_errors"]
            .as_array()
            .is_some_and(|errors| errors.iter().any(|error| error
                .as_str()
                .is_some_and(|message| message.contains("429")))),
        "retry history must remain visible after success: {job}"
    );
    assert!(
        job["errors"].as_array().is_some_and(Vec::is_empty),
        "a recovered attempt must not become final failure: {job}"
    );
    assert_eq!(job["pipeline"]["selected"], 1);
    assert_eq!(
        job["usage"]["estimated"], true,
        "the failed HTTP attempt must retain its conservative input accounting"
    );
    assert!(job["usage"]["input_tokens"].as_u64().unwrap_or(0) > 300);
    fixture.host.settings(false, false).await?;
    fixture.stop().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn polluted_eligibility_survives_resume_until_explicitly_enabled() -> Result<()> {
    let fixture = Fixture::start("chat").await?;
    let host = &fixture.host;
    host.run_chat("polluted", SOURCE).await?;
    let db = Connection::open(sqlite_file(&host.home(), "state_")?)?;
    db.execute(
        "UPDATE threads SET memory_mode='polluted' WHERE id=?",
        [host.source_id("polluted")?],
    )?;
    let view = host
        .ok("GET", "threads/polluted/local-memory", Value::Null)
        .await?;
    assert_eq!(view["chat"]["generate_memories"], false);
    host.run_chat("polluted", "Continue the same local conversation.")
        .await?;
    let view = host
        .ok("GET", "threads/polluted/local-memory", Value::Null)
        .await?;
    assert_eq!(view["chat"]["memory_mode"], "polluted");
    let view = host
        .ok(
            "PUT",
            "threads/polluted/local-memory",
            json!({"generate_memories":true}),
        )
        .await?;
    assert_eq!(view["chat"]["generate_memories"], true);
    host.run_chat("polluted", "Continue after explicit opt-in.")
        .await?;
    let view = host
        .ok("GET", "threads/polluted/local-memory", Value::Null)
        .await?;
    assert_eq!(view["chat"]["memory_mode"], "enabled");
    fixture.stop().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreground_preempts_background_without_fabricating_chat_runs() -> Result<()> {
    let fixture = Fixture::start("chat").await?;
    let host = &fixture.host;
    host.run_chat("source-before-foreground", SOURCE).await?;
    host.age("source-before-foreground", None)?;
    fixture.model.hold_extraction.store(true, Ordering::SeqCst);
    host.settings(true, true).await?;
    let id = host.start_learning().await?;
    fixture.model.wait_model(EXTRACT_MODEL).await?;
    let before = host.inner.store.runs(None)?.len();
    host.run_chat(
        "foreground-preempts",
        "A real foreground chat must stop background learning first.",
    )
    .await?;
    let job = host.wait_job(&id).await?;
    assert_eq!(job["status"], "cancelled", "{job}");
    assert_eq!(job["threads_stopped"], true);
    assert_eq!(
        host.inner.store.runs(None)?.len(),
        before + 1,
        "the background task must not create a synthetic chat run"
    );
    assert_eq!(
        fixture.model.requests_for("fixture-main").await.len(),
        2,
        "background traffic uses only its explicit models"
    );
    fixture.model.release.notify_waiters();
    host.settings(false, false).await?;
    fixture.stop().await
}

/// Selecting local activity is a read grant, never implicit permission to learn it.
#[tokio::test]
async fn computer_history_reference_forces_polluted_memory_even_when_external_exclusion_is_disabled()
-> Result<()> {
    let fixture = Fixture::start("chat").await?;
    let host = &fixture.host;
    let settings = host.settings(true, true).await?;
    let mut complete = settings["settings"].clone();
    complete["disable_on_external_context"] = json!(false);
    host.ok("PUT", "runtime/local-memory", complete).await?;
    host.run_chat("history-reader", SOURCE).await?;
    let before = host
        .ok("GET", "threads/history-reader/local-memory", Value::Null)
        .await?;
    assert_eq!(before["chat"]["generate_memories"], true);
    assert_eq!(before["settings"]["disable_on_external_context"], false);
    let observed = codex_workbench::types::now();
    let observation = json!({"app_id":"test.readonly.app","name":"Synthetic History App","trigger":"initial","observed_at":observed,"url":null,"text":"HISTORY_EXTERNAL_SOURCE_DO_NOT_LEARN","title":"Synthetic AX document","is_browser":false});
    // No collector or OS access: seed only a synthetic immutable observation in private test data.
    let source_version =
        codex_workbench::types::sha(serde_json::to_string(&observation)?.as_bytes());
    let mut event = observation;
    event["id"] = json!("history-memory-synthetic");
    event["source_version"] = json!(source_version);
    event["received_at"] = json!(observed);
    event["capture_revision"] = json!(1);
    event["capture_generation"] = json!("synthetic-no-collector");
    host.inner.store.put(
        "computer_history_timeline",
        "current",
        json!({"revision":1,"epoch":0,"events":[event]}),
    )?;
    let grant = host
        .ok(
            "GET",
            "computer-history/grant?project_id=default&thread_id=history-reader",
            Value::Null,
        )
        .await?;
    let granted=host.ok("PUT","computer-history/grant",json!({"project_id":"default","thread_id":"history-reader","revision":grant["revision"],"root":grant["root"],"fingerprint":grant["fingerprint"],"enabled":true,"reviewed":true})).await?;
    let selected=host.ok("POST","computer-history/reference",json!({"project_id":"default","thread_id":"history-reader","root":granted["root"],"fingerprint":granted["fingerprint"],"grant_revision":granted["revision"],"reviewed":true,"records":[{"id":"history-memory-synthetic","source_version":source_version}]})).await?;
    let attachment = selected["attachments"][0]["id"]
        .as_str()
        .context("history attachment")?;
    let response=host.client.post(format!("{}/api/runs/stream",host.base)).json(&json!({"thread_id":"history-reader","prompt":"Read only this explicitly selected AX reference.","attachments":[{"id":attachment}],"execution_mode":"native","permission_mode":"read-only","budget_seconds":40})).send().await?;
    ensure!(response.status().is_success(), "{}", response.text().await?);
    let run = response.headers()["x-workbench-run-id"]
        .to_str()?
        .to_owned();
    drop(response);
    tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let state = host.inner.store.run(&run)?;
            if !matches!(state["status"].as_str(), Some("running" | "waiting")) {
                ensure!(state["status"] == "completed", "{state}");
                break Ok::<(), anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    let view = host
        .ok("GET", "threads/history-reader/local-memory", Value::Null)
        .await?;
    assert_eq!(view["settings"]["disable_on_external_context"], false);
    assert_eq!(view["chat"]["memory_mode"], "polluted");
    assert_eq!(
        view["chat"]["generate_memories"], false,
        "explicit history read must not authorize writer learning"
    );
    let stored: String = host.state_db()?.query_row(
        "SELECT memory_mode FROM threads WHERE id=?",
        [host.source_id("history-reader")?],
        |row| row.get(0),
    )?;
    assert_eq!(stored, "polluted");
    fixture.stop().await
}
