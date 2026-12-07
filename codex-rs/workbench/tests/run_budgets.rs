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
    workspace: std::path::PathBuf,
    guidance_seen: std::sync::Mutex<Vec<(bool, bool)>>,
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
    let delivery_args = if prompt.contains("FILE_DELIVERY") {
        match index {
            0 => Some(json!({"command":"exit 2","probe":!prompt.contains("REQUIRED")})),
            1 if prompt.contains("DRIVER") => Some(
                json!({"command":"printf '42\\n' > answer.txt && printf 'cat answer.txt\\n' > check.sh"}),
            ),
            1 => Some(json!({"command":"printf '42\\n' > answer.txt"})),
            2 if prompt.contains("EXACT_CONTRACT") => Some(json!({"command":"cat answer.txt"})),
            2 if prompt.contains("DRIVER") => Some(
                json!({"command":"sh check.sh","delivery_check":{"paths":["answer.txt"],"expected_last_line":"42"}}),
            ),
            2 if prompt.contains("INCLUDE_INPUT") => Some(json!({
                "command":"cat sample.txt && cat answer.txt",
                "delivery_check":{"paths":["sample.txt","answer.txt"],"expected_stdout":"unchanged fixture42"}
            })),
            2 if prompt.contains("VERBOSE") => Some(json!({
                "command": if prompt.contains("EXIT_ERROR") { "echo inspecting && cat answer.txt && exit 1" } else { "echo inspecting && cat answer.txt" },
                "delivery_check":{"paths":["answer.txt"],"expected_last_line": if prompt.contains("WRONG") {"41"} else {"42"}}
            })),
            2 => Some(
                json!({"command":"cat answer.txt","delivery_check":{"paths":["answer.txt"],"expected_stdout":if prompt.contains("WRONG") {"41"} else {"42"}}}),
            ),
            3 if prompt.contains("STALE") => Some(json!({"command":"printf 'other' > answer.txt"})),
            3 if prompt.contains("DRIVER") => Some(
                json!({"command": if prompt.contains("UNRELATED") {"rm sample.txt"} else {"rm check.sh"}}),
            ),
            _ => None,
        }
    } else {
        None
    };
    let office_tool = if prompt.contains("OFFICE_CLEANUP") {
        match index {
            0 => Some((
                "wb_create_presentation",
                json!({"path":"report.pptx","slides":[{"title":"Dispatch","body":"Serial 0017"}]}),
            )),
            1 => Some((
                "wb_apply_patch",
                json!({"path":"scratch.py","old_text":"","new_text":"# scratch"}),
            )),
            2 if prompt.contains("SHELL_RECEIPT") => Some((
                "wb_run_command",
                json!({"command":"unzip -Z1 report.pptx | grep '^ppt/presentation.xml$'",
                    "delivery_check":{"paths":["report.pptx"],"expected_stdout":"ppt/presentation.xml"}}),
            )),
            2 => Some((
                "wb_artifact_open",
                json!({"path":"report.pptx","delivery_check":{"contains":["Serial 0017"]}}),
            )),
            3 if prompt.contains("ORIGINAL") => Some((
                "wb_run_command",
                json!({"command":"rm scratch.py sample.txt"}),
            )),
            3 if prompt.contains("CORRUPT") => Some((
                "wb_run_command",
                json!({"command":"printf changed > report.pptx && rm scratch.py"}),
            )),
            3 => Some(("wb_delete_file", json!({"path":"scratch.py"}))),
            _ => None,
        }
    } else {
        None
    };
    let npm_tool = if prompt.contains("NPM_RECEIPT") {
        let root = shell_words::quote(state.workspace.to_str().unwrap());
        let with_argument = prompt.contains("HIDDEN_DRIVER");
        let driver_path = if with_argument {
            "scripts/.verify.mjs"
        } else {
            "verify_pack.mjs"
        };
        let mut driver = String::from(
            "import {execFileSync} from 'node:child_process';\n\
             import {readFileSync} from 'node:fs';\n\
             import assert from 'node:assert/strict';\n\
             const pack = JSON.parse(execFileSync('npm', ['pack','--dry-run','--json','--offline','--ignore-scripts','--cache',process.env.TMPDIR]));\n\
             assert(pack[0].files.some(f => f.path === 'answer.txt'));\n\
             console.log(readFileSync(process.argv[2] ?? 'answer.txt', 'utf8').trim());\n",
        );
        if prompt.contains("FAILED_ASSERTION") {
            driver.push_str(
                "try { assert.fail('required check failed'); } catch { process.exitCode = 1; }\n",
            );
        }
        let self_rewriting = prompt.contains("DRIVER_REWRITES_SELF");
        if self_rewriting {
            driver.push_str(
                "import {appendFileSync} from 'node:fs'; appendFileSync(new URL(import.meta.url), '\\n// changed during verification\\n');\n",
            );
        }
        match index {
            0 => Some((
                "wb_run_command",
                json!({"command": if prompt.contains("OUT_OF_SCOPE") {
                    "printf '42\\n' > answer.txt && touch extra.txt"
                } else {
                    "printf '42\\n' > answer.txt"
                }}),
            )),
            1 if prompt.contains("PREEXISTING") => {
                Some(("wb_read_file", json!({"path":driver_path})))
            }
            1 => Some((
                "wb_apply_patch",
                json!({"path":driver_path,"old_text":"","new_text":driver}),
            )),
            2 => Some((
                "wb_run_command",
                json!({"command": if with_argument {
                    format!("node {driver_path} \"$PWD/answer.txt\"")
                } else {
                    format!("cd {root} && node {driver_path} 2>&1 | grep -v \"git/ignore\" | tail -1")
                }, "delivery_check":{"paths":["answer.txt"],"expected_last_line":"42"}}),
            )),
            3 if self_rewriting => Some(("wb_read_file", json!({"path":driver_path}))),
            n if n == 3 + usize::from(self_rewriting) => {
                Some(("wb_delete_file", json!({"path":driver_path})))
            }
            n if n == 4 + usize::from(self_rewriting) => {
                let mut command = format!(
                    "cd {root} && git status --porcelain 2>/dev/null; echo \"---DIFF---\"; git diff --stat 2>/dev/null"
                );
                if prompt.contains("SAME_BYTES_WRITE") {
                    command.push_str("; printf '42\\n' > answer.txt");
                }
                Some(("wb_run_command", json!({"command":command})))
            }
            _ => None,
        }
    } else {
        None
    };
    let guidance_tool = if prompt.contains("PTC_GUIDANCE") {
        let received = |hint: &str| {
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| {
                    message["role"] == "system"
                        && message["content"]
                            .as_str()
                            .is_some_and(|text| text.contains(hint))
                })
        };
        state
            .guidance_seen
            .lock()
            .unwrap()
            .push((received("已连续四轮"), received("刚才有命令非零退出")));
        match index {
            0..=3 => Some(
                "result = parallel([tool_call('read_file', {'path':'sample.txt'}), tool_call('list_files', {})])",
            ),
            4 => Some(
                "result = call_tool('run_command', {'command':'nexus_fixture_missing_executable'})",
            ),
            5 => Some("result = call_tool('run_command', {'command':'cat sample.txt'})"),
            _ => None,
        }
    } else {
        None
    };
    let closure_fixture = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|m| {
            let value = m["content"].to_string();
            (m["role"] == "user" && value.contains("CLOSURE_FOLLOWUP")).then_some(value)
        });
    let closure_tool = closure_fixture.as_deref().and_then(|scenario| {
        let verification = || json!({"command":"sh answer.sh","delivery_check":{"paths":["answer.sh"],"expected_stdout":"42"}});
        if prompt.contains("宿主请求一次最终代码验收") {
            let submit = if scenario.contains("SHELL") { 4 } else { 3 };
            return (index == submit && !scenario.contains("UNRESOLVED"))
                .then(|| ("wb_run_command", verification()));
        }
        if scenario.contains("SHELL") {
            return match index {
                0 => Some(("wb_run_command", json!({"command":"printf 'echo 42\\n' > answer.sh"}))),
                1 => Some(("wb_run_command", verification())),
                2 => Some(("wb_run_command", json!({"command":"printf 'echo 42\\n# final\\n' > answer.sh"}))),
                _ => None,
            };
        }
        match index {
            0 if scenario.contains("HEALTHY") => Some(("wb_list_files", json!({}))),
            0 => Some(("wb_run_command", json!({"command":"exit 7","probe":true}))),
            1 => Some(("wb_apply_patch", json!({"path":"answer.sh","old_text":"","new_text":"echo 42\n"}))),
            2 if scenario.contains("COVERED") => Some(("wb_run_command", verification())),
            _ => None,
        }
    });
    let message = if let Some(code) = guidance_tool {
        json!({"role":"assistant","tool_calls":[{"id":format!("guided-{index}"),"type":"function","function":{"name":"wb_run_code","arguments":json!({"code":code}).to_string()}}]})
    } else if let Some((name, args)) = office_tool.or(npm_tool).or(closure_tool) {
        json!({"role":"assistant","tool_calls":[{"id":format!("office-{index}"),"type":"function","function":{"name":name,"arguments":args.to_string()}}]})
    } else if let Some(args) = delivery_args {
        json!({"role":"assistant","tool_calls":[{"id":format!("delivery-{index}"),"type":"function","function":{"name":"wb_run_command","arguments":args.to_string()}}]})
    } else if repeated_tool {
        json!({"role":"assistant","tool_calls":[{"id":format!("read-{index}"),"type":"function","function":{"name":"wb_read_file","arguments":"{\"path\":\"sample.txt\"}"}}]})
    } else {
        json!({"role":"assistant","content":"BUDGET_FIXTURE_COMPLETED"})
    };
    // Exhaust the budget only after the response requesting the final on-disk check.
    let used = if prompt.contains("TAIL_BUDGET") && index == 2 {
        200_000
    } else {
        10
    };
    Json(
        json!({"id":format!("model-{index}"),"choices":[{"index":0,"finish_reason":if message.get("tool_calls").is_some() {"tool_calls"} else {"stop"},
        "message":message}],"usage":{"prompt_tokens":used,"completion_tokens":5,"total_tokens":used+5}}),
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
        let state = Arc::new(Model {
            workspace: root.canonicalize()?,
            ..Default::default()
        });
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
async fn delivery_followup_uses_one_official_turn_and_requires_final_evidence() -> Result<()> {
    for (scenario, expected, model_calls, asked_again, verified) in [
        ("PROBE", "completed", 5, true, true),
        ("SHELL", "completed", 6, true, true),
        ("UNRESOLVED", "needs_attention", 4, true, false),
        ("HEALTHY", "completed", 3, false, false),
        ("COVERED", "completed", 4, false, true),
    ] {
        let host = Host::start().await?;
        let events = host
            .run(
                &format!("CLOSURE_FOLLOWUP {scenario}"),
                json!({"permission_mode":"workspace-write"}),
            )
            .await?;
        let run = host.record(&events).await?;
        assert_eq!(run["status"], expected, "{scenario}: {events:?}");
        assert_eq!(
            host.model.calls.load(Ordering::SeqCst),
            model_calls,
            "{scenario}"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e["kind"] == "delivery_verification_requested")
                .count(),
            usize::from(asked_again)
        );
        let final_event = events.iter().find(|e| e["kind"] == "run_complete").unwrap();
        assert_eq!(
            final_event["delivery"]["verification"]["covers_changes"] == true,
            verified
        );
        host.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn ptc_guidance_reaches_only_the_matching_round_and_keeps_the_failure() -> Result<()> {
    let host = Host::start().await?;
    let events = host
        .run(
            "PTC_GUIDANCE",
            json!({"execution_mode":"ptc","permission_mode":"workspace-write"}),
        )
        .await?;
    let run = host.record(&events).await?;
    {
        let hints = host.model.guidance_seen.lock().unwrap();
        assert_eq!(hints.len(), 7);
        for (index, flags) in hints.iter().enumerate() {
            assert_eq!(*flags, (index == 4, index == 5));
        }
    }
    assert!(
        run["runtime_snapshot"]["progress"]["failures"]
            .as_array()
            .unwrap()
            .iter()
            .any(|failure| failure == "run_command:nexus_fixture_missing_executable")
    );
    assert_ne!(run["status"], "completed");
    host.stop().await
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

#[tokio::test]
async fn verified_file_delivery_and_late_budget_use_the_same_evidence() -> Result<()> {
    for (scenario, expected) in [
        ("NORMAL", "completed"),
        ("TAIL_BUDGET", "completed"),
        ("TAIL_BUDGET INCLUDE_INPUT", "completed"),
        ("TAIL_BUDGET EXACT_CONTRACT", "completed"),
        ("VERBOSE", "completed"),
        ("VERBOSE WRONG", "needs_attention"),
        ("VERBOSE EXIT_ERROR", "needs_attention"),
        ("DRIVER", "completed"),
        ("DRIVER UNRELATED", "needs_attention"),
        ("TAIL_BUDGET MANUAL", "paused"),
        ("TAIL_BUDGET WRONG", "paused"),
        ("REQUIRED", "needs_attention"),
        ("STALE", "needs_attention"),
    ] {
        let host = Host::start().await?;
        let mut args = json!({"budget_tokens":200000,"permission_mode":"workspace-write"});
        if scenario.contains("MANUAL") {
            args["acceptance"] = json!([{"kind":"manual","description":"签收"}]);
        }
        if scenario.contains("EXACT_CONTRACT") {
            args["acceptance"] =
                json!([{"kind":"file_equals","path":"answer.txt","expected":"42\n"}]);
        }
        let events = host.run(&format!("FILE_DELIVERY {scenario}"), args).await?;
        let terminal = events.last().unwrap();
        assert_eq!(
            terminal["status"],
            expected,
            "{scenario}: {} {:?}",
            terminal["result"],
            events
                .iter()
                .filter(|e| e["kind"] == "tool_output_delta")
                .collect::<Vec<_>>()
        );
        if scenario == "REQUIRED" {
            assert!(
                terminal["result"]
                    .as_str()
                    .unwrap()
                    .contains("另有 1 项检查或操作仍未通过")
            );
        }
        if expected == "completed" {
            assert_eq!(terminal["delivery"]["verification"]["covers_changes"], true);
            assert_eq!(
                std::fs::read_to_string(host.temp.path().join("workspace/answer.txt"))?,
                "42\n"
            );
            if scenario == "TAIL_BUDGET" {
                assert_eq!(terminal["stop_reason"], "模型请求预算不足");
                assert!(!events.iter().any(|e| e["kind"] == "error"));
            }
            if scenario.contains("INCLUDE_INPUT") {
                let delivery = &terminal["delivery"];
                assert_eq!(
                    delivery["verification"]["versions"]
                        .as_object()
                        .unwrap()
                        .len(),
                    2
                );
                assert_eq!(delivery["changes"].as_array().unwrap().len(), 1);
                assert_eq!(delivery["changes"][0]["path"], "answer.txt");
            }
        }
        host.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn npm_driver_cleanup_and_git_inspection_preserve_only_a_valid_complete_receipt() -> Result<()>
{
    for (case, expected) in [
        ("CLEAN", "completed"),
        ("HIDDEN_DRIVER", "completed"),
        ("PREEXISTING_HIDDEN_DRIVER", "needs_attention"),
        ("SAME_BYTES_WRITE", "needs_attention"),
        ("FAILED_ASSERTION", "needs_attention"),
        ("DRIVER_REWRITES_SELF", "needs_attention"),
        ("OUT_OF_SCOPE", "needs_attention"),
    ] {
        let host = Host::start().await?;
        let root = &host.model.workspace;
        std::fs::create_dir(root.join("scripts"))?;
        if case == "PREEXISTING_HIDDEN_DRIVER" {
            std::fs::write(
                root.join("scripts/.verify.mjs"),
                "import fs from 'node:fs'; console.log(fs.readFileSync(process.argv[2], 'utf8').trim());",
            )?;
        }
        std::fs::write(
            root.join("package.json"),
            r#"{"name":"receipt-fixture","version":"1.0.0","files":["answer.txt"]}"#,
        )?;
        ensure!(
            std::process::Command::new("git")
                .args(["init", "--quiet"])
                .current_dir(root)
                .status()?
                .success(),
            "fixture Git initialization failed"
        );
        let events = host
            .run(
                &format!("NPM_RECEIPT {case}"),
                json!({"permission_mode":"workspace-write"}),
            )
            .await?;
        let terminal = events.last().unwrap();
        assert_eq!(
            terminal["status"],
            expected,
            "{case}: {}",
            json!(
                events
                    .iter()
                    .filter(|e| e["kind"] == "tool_output_delta" || e["kind"] == "run_complete")
                    .collect::<Vec<_>>()
            )
        );
        let verification = &terminal["delivery"]["verification"];
        assert_eq!(
            verification["covers_changes"],
            matches!(case, "CLEAN" | "HIDDEN_DRIVER"),
            "{case}: {verification}"
        );
        assert_eq!(
            verification["status"],
            if matches!(
                case,
                "CLEAN" | "HIDDEN_DRIVER" | "PREEXISTING_HIDDEN_DRIVER" | "OUT_OF_SCOPE"
            ) {
                "verified"
            } else {
                "unverified"
            }
        );
        if case == "DRIVER_REWRITES_SELF" {
            assert!(
                serde_json::to_string(&events)?.contains("无法确认验证脚本在检查前后的版本一致")
            );
        }
        assert!(!root.join("verify_pack.mjs").exists(), "{case}");
        assert!(!root.join("scripts/.verify.mjs").exists());
        assert_eq!(std::fs::read_to_string(root.join("answer.txt"))?, "42\n");
        host.stop().await?;
    }
    Ok(())
}

#[test]
fn git_inspection_requires_an_unambiguous_foreground_result() {
    use codex_workbench::policy::Progress;
    let command = "git status --porcelain; echo '---DIFF---'; git diff --stat";
    for (args, result) in [
        (
            json!({"command":command}),
            json!({"ok":true,"outcome_unknown":true}),
        ),
        (
            json!({"command":command}),
            json!({"ok":true,"_approval_required":true}),
        ),
        (
            json!({"command":command}),
            json!({"ok":true,"hook_error":"failed"}),
        ),
        (json!({"command":command}), json!({"ok":false})),
        (
            json!({"command":command,"run_in_background":true}),
            json!({"ok":true}),
        ),
        (
            json!({"command":command,"sandbox_permissions":"require_escalated"}),
            json!({"ok":true}),
        ),
        (
            json!({"command":"git status --porcelain; git diff --stat --output=foo"}),
            json!({"ok":true}),
        ),
        (
            json!({"command":"git status --porcelain > foo"}),
            json!({"ok":true}),
        ),
        (
            json!({"command":"git status --porcelain; echo \"$(touch foo)\""}),
            json!({"ok":true}),
        ),
    ] {
        let mut progress = Progress::default();
        progress.effect(
            "run_command",
            &json!({"delivery_check":{"paths":["answer.txt"]}}),
            &json!({"ok":true,"verified_files":{"answer.txt":"abc"}}),
        );
        progress.effect("run_command", &args, &result);
        assert!(
            progress.delivery_check.unwrap().is_empty(),
            "{args} {result}"
        );
    }
}

#[tokio::test]
async fn office_receipt_survives_only_cleanup_that_preserves_the_delivery_scope() -> Result<()> {
    for (case, status) in [
        ("TEMP", "completed"),
        ("SHELL_RECEIPT", "completed"),
        ("ORIGINAL", "needs_attention"),
        ("CORRUPT", "needs_attention"),
    ] {
        let host = Host::start().await?;
        let events = host
            .run(
                &format!("OFFICE_CLEANUP {case}"),
                json!({"permission_mode":"workspace-write"}),
            )
            .await?;
        let terminal = events.last().unwrap();
        assert_eq!(terminal["status"], status, "{case}: {}", terminal["result"]);
        assert_eq!(
            terminal["delivery"]["verification"]["covers_changes"],
            status == "completed"
        );
        assert_eq!(
            terminal["delivery"]["verification"]["status"],
            if case == "CORRUPT" {
                "unverified"
            } else {
                "verified"
            }
        );
        host.stop().await?;
    }
    Ok(())
}
